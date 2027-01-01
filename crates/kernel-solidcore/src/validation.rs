//! How often SMLib's full check runs while a model is evaluated. An evaluation leaves the checks
//! of the sweeps, booleans and blends a feature runs to one check of each body the feature keeps
//! ([`Validation::EachFeature`], the default), can check every step's result as it is made
//! ([`Validation::EachStep`]), or skips them ([`Validation::Off`]). Every check runs once on the
//! body's decoded record as SMLib imports it (`Brep::from_record(record, true)`), the exact form
//! every later operation receives ([`Body::smlib`], #22138).
//!
//! The evaluation installs its mode around a feature with [`validating`], as [`crate::watch`]
//! installs a watch: the operations a feature runs are reached through hundreds of public kernel
//! functions, and the mode is the evaluation's, not each operation's. Outside [`validating`]
//! (the kernel called directly, a preview, a test) a step does not check its result: the check is
//! a test of the bodies an evaluation keeps, not part of each operation. A caller that wants every
//! step checked asks for it with `validating(Validation::EachStep, ..)`, and [`check_kept`] and
//! [`failing_check`] check a body on request. The worker threads the kernel starts for a step run
//! under the same mode ([`crate::par`]).

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use solidcore_record::brep::Brep as Record;
use solidcraft_smlib::CheckLevel;

use crate::body::Body;
use crate::{KernelError, Result};

/// When a kernel's full check of a result runs during a model evaluation: kernel-api's value.
pub use solidcraft_kernel_api::validation::Validation;

/// One feature's work under a mode, shared with the worker threads it starts.
#[derive(Debug)]
pub(crate) struct Scope {
    mode: Validation,
    /// A step's check was left for the end of the feature ([`Validation::EachFeature`]), or
    /// recorded for later under [`Validation::Off`] ([`validating_recorded`]).
    deferred: AtomicBool,
    /// Under [`Validation::Off`]: each step keeps what it combined with its result, as
    /// [`Validation::EachFeature`] keeps it ([`validating_recorded`]).
    record: bool,
    /// Under a recording [`Validation::Off`]: a step did something [`Validation::EachFeature`]
    /// does otherwise (skipped a check it makes at once), so the work is not the one
    /// [`Validation::EachFeature`] would have done.
    diverged: AtomicBool,
}

/// What work under a recording [`Validation::Off`] left: the interface's.
pub use solidcraft_kernel_api::validation::Recorded;

thread_local! {
    static CURRENT: RefCell<Option<Arc<Scope>>> = const { RefCell::new(None) };
}

/// Run `f` with `mode` deciding which checks the kernel work it does on this thread runs. Also
/// gives whether a step's check was left for later under [`Validation::EachFeature`]: the
/// caller then checks the bodies it keeps ([`check_kept`]).
pub fn validating<R>(mode: Validation, f: impl FnOnce() -> R) -> (R, bool) {
    let (r, recorded) = validating_recorded(mode, false, f);
    (r, recorded.deferred)
}

/// [`validating`], and with `record` under [`Validation::Off`], each step keeps what it combined
/// with its result ([`Body::left_unchecked`]) as under [`Validation::EachFeature`], unchecked:
/// the bodies kept can be checked later ([`check_kept`], [`detach_kept`]) with the verdict
/// [`Validation::EachFeature`] gives, when [`Recorded::diverged`] is not set. A live preview
/// builds so, and OK takes its build and only checks it. Outside [`Validation::Off`], `record`
/// changes nothing.
pub fn validating_recorded<R>(mode: Validation, record: bool, f: impl FnOnce() -> R) -> (R, Recorded) {
    let record = record && mode == Validation::Off;
    let scope = Arc::new(Scope { mode, deferred: AtomicBool::new(false), record, diverged: AtomicBool::new(false) });
    let r = within(Some(scope.clone()), f);
    (r, Recorded { deferred: scope.deferred.load(Ordering::Relaxed), diverged: scope.diverged.load(Ordering::Relaxed) })
}

/// The work under way does what [`Validation::EachFeature`] does otherwise: under a recording
/// [`Validation::Off`] ([`validating_recorded`]) its result is no longer
/// [`Validation::EachFeature`]'s ([`Recorded::diverged`]). For the caller's own decisions by the
/// mode (a refusal searched further, a check it makes itself only under one mode).
pub fn not_recordable() {
    CURRENT.with(|c| {
        if let Some(s) = c.borrow().as_deref().filter(|s| s.record) {
            s.diverged.store(true, Ordering::Relaxed);
        }
    });
}

/// The scope this thread's work runs in, to hand to the worker threads it starts.
pub(crate) fn current() -> Option<Arc<Scope>> {
    CURRENT.with(|c| c.borrow().clone())
}

/// Run `f` in `scope` (one [`current`] gave on another thread), restoring this thread's own
/// afterwards, also when `f` panics.
pub(crate) fn within<R>(scope: Option<Arc<Scope>>, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<Option<Arc<Scope>>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            if let Some(previous) = self.0.take() {
                CURRENT.with(|c| *c.borrow_mut() = previous);
            }
        }
    }
    let previous = CURRENT.with(|c| c.replace(scope));
    let _restore = Restore(Some(previous));
    f()
}

/// Run `f`, the read of a file, leaving no check of its bodies to the end of the feature that reads
/// it. A read is kept by its text alone (`crate::step_in`) and says itself what is wrong with a
/// part, so it has to come out the same for whoever reads the file first: the command that inserts
/// it, outside any feature, or the timeline in a later rebuild (#41932).
pub(crate) fn reading<R>(f: impl FnOnce() -> R) -> R {
    let leaves_checks = CURRENT.with(|c| c.borrow().as_deref().is_some_and(|s| s.record || s.mode == Validation::EachFeature));
    if leaves_checks { within(None, f) } else { f() }
}

/// What a step does with SMLib's check of its result ([`step`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// Check it now (under [`Validation::EachStep`]).
    Check,
    /// Leave it to the end of the feature (under [`Validation::EachFeature`], and recorded for
    /// later under a recording [`Validation::Off`]): the body decoded from the result keeps it
    /// ([`Body::left_unchecked`]) for [`check_kept`].
    Defer,
    /// Don't check it (outside [`validating`], and under [`Validation::Off`]).
    Skip,
}

/// What the step about to check its result does. [`Step::Defer`] also tells the feature a check
/// was left for its end.
pub(crate) fn step() -> Step {
    CURRENT.with(|c| match c.borrow().as_deref() {
        Some(Scope { mode: Validation::EachStep, .. }) => Step::Check,
        Some(s @ (Scope { mode: Validation::EachFeature, .. } | Scope { mode: Validation::Off, record: true, .. })) => {
            s.deferred.store(true, Ordering::Relaxed);
            Step::Defer
        }
        None | Some(Scope { mode: Validation::Off, .. }) => Step::Skip,
    })
}

/// Whether the evaluation skips SMLib's checks ([`Validation::Off`]), for a step that checks its
/// result at once under the other modes. Unlike [`step`], it never leaves a check for the end
/// of the feature.
pub(crate) fn skipped() -> bool {
    CURRENT.with(|c| match c.borrow().as_deref() {
        Some(s @ Scope { mode: Validation::Off, .. }) => {
            // Checked at once under the other modes: not their work.
            s.diverged.store(true, Ordering::Relaxed);
            true
        }
        _ => false,
    })
}

/// A step whose check was left to the end of its feature: kept with the body decoded from it (and
/// only for that body's record) until [`check_kept`] or [`detach_kept`] takes it, so the check at
/// the end names the step and any operand that already failed the check.
#[derive(Debug)]
pub(crate) struct Unchecked {
    of: Of,
    /// The step, as its own refusal names it (`SMLib fillet`).
    what: String,
    /// Exact identity of operand zero for a subtract, not an arbitrary Boolean.
    pub(crate) cut_target: Option<usize>,
    /// Which boolean the step was, where it was one.
    pub(crate) op: Option<crate::BoolOp>,
    /// The body is one of the separate pieces of the one operand ([`Body::parts`]): nothing was done
    /// to it, so a fault it has is the operand's, taken or refused as that was.
    pub(crate) piece: bool,
    /// The result is valid by construction (a straight prism over a region proven simple,
    /// `cad_geom::simple_region`): what the feature's end does for it is make its SMLib form, as
    /// the check would have made it, off the evaluation's thread where the check would have run
    /// ([`check_kept`], [`detach_kept`]); the check itself runs only where SMLib's import
    /// refuses its record, which then refuses it as for any result.
    pub(crate) proved: bool,
    /// The bodies the step combined (to name one that already fails the check): let go once the
    /// check takes them.
    operands: std::sync::Mutex<Option<Vec<Body>>>,
    /// Why the step's result folds back through itself, where it does: said with the check's
    /// refusal ([`folded`]).
    pub(crate) fold: Option<String>,
    /// The sweeps with a fold noted that went into the step, unchecked themselves: where the
    /// step's result is refused, the first of them its own check refuses is why.
    swept: Vec<Arc<Swept>>,
    /// How many booleans in a row, this one with them, keep their operands here ([`operand`]).
    depth: usize,
}

/// A sweep whose profile may fold back through itself ([`Unchecked::fold`]), used by a later step
/// of its feature before its own check ran.
#[derive(Debug)]
struct Swept {
    what: String,
    fold: String,
    body: Body,
}

impl Swept {
    /// The refusal the sweep would have as a body of its own, where its own check refuses it.
    fn refusal(&self) -> Option<KernelError> {
        let Ok(DecodedCheck::Refused(detail)) = check_decoded(&self.what, self.body.record()) else { return None };
        Some(folded(&self.fold, &format!("{}: {}: {}", self.what, refuses(std::iter::empty()), with_fold_note(&detail, &[]))))
    }
}

/// The sweeps with a fold noted that `body` is or was made from, while no check has judged it.
fn swept_in(body: &Body) -> Vec<Arc<Swept>> {
    let Some(u) = body.unchecked.as_deref().filter(|u| u.fold.is_some() || !u.swept.is_empty()) else { return Vec::new() };
    if !kept_check_intact(body) {
        return Vec::new();
    }
    let own = u.fold.as_ref().map(|fold| Arc::new(Swept { what: u.what.clone(), fold: fold.clone(), body: operand(body) }));
    own.into_iter().chain(u.swept.iter().cloned()).collect()
}

/// The sweeps among a feature's tools whose profile may fold back through itself at a bend of the
/// path ([`noted_folds`]), kept to say why an operation with them failed.
#[derive(Debug)]
pub struct NotedFolds(Vec<Arc<Swept>>);

impl NotedFolds {
    /// Why the first of the sweeps that its own check refuses is refused, in the words it has as
    /// a new body: the place, the path's radius there and how far the profile reaches. `None`
    /// where every one of them is sound. Runs the check, so ask only once an operation failed.
    #[must_use]
    pub fn refusal(&self) -> Option<KernelError> {
        self.0.iter().find_map(|s| s.refusal())
    }
}

/// The sweeps with a fold noted among `bodies`, whose check is still left to the feature's end.
pub fn noted_folds<'a>(bodies: impl IntoIterator<Item = &'a Body>) -> NotedFolds {
    NotedFolds(bodies.into_iter().flat_map(swept_in).collect())
}

/// Whose check an [`Unchecked`] is: a record's, or a body another kernel holds (its record not
/// read to say so).
#[derive(Debug)]
enum Of {
    Record(std::sync::Weak<Record>),
    Held(std::sync::Weak<crate::held::HeldCell>),
}

/// `body` as an operand of a step left unchecked: what it is, sharing what is known of it. Its
/// record is read (for a body another kernel holds, asked for) only should the step's result fail
/// its check. Where a boolean made it (or it is a piece of what one made) and no check has judged it, it keeps what it was made from:
/// a fault of its own is then told from one its parts came in with
/// ([`crate::untouched_faults::left_alone`]).
fn operand(body: &Body) -> Body {
    let bare = Body { unchecked: None, history: None, display_of: None, meshes: None, ..body.clone() };
    let Some(made) = unjudged(body) else { return bare };
    let kept = made.what == BOOLEAN || made.piece;
    if kept && made.depth < DEPTH {
        return Body { unchecked: body.unchecked.clone(), history: body.history.clone(), ..bare };
    }
    // Too long a chain of steps to keep: judged here, and let go.
    let judged = kept && matches!(how_kept_as_made(body), Ok(Keeps::Valid | Keeps::LeftAlone));
    Body { unchecked: (!judged).then(|| Arc::new(Unchecked::unjudged())), ..bare }
}

/// The most booleans in a row, each of the result before it, whose operands are kept for the
/// check at the end of their feature ([`operand`]).
const DEPTH: usize = 64;

/// The step that made `body`, where its check is still left to the feature's end: nothing says yet
/// that the body has no faults but those its parts came in with.
pub(crate) fn unjudged(body: &Body) -> Option<&Unchecked> {
    if left_alone_note(body).is_some() {
        return None;
    }
    body.unchecked.as_deref().filter(|u| u.operands.lock().is_ok_and(|o| o.is_some()))
}

/// Whether the pieces of `body` ([`Body::parts`]) have their faults judged as its own: a boolean
/// made it and no check has judged it yet, or its faults were left as they came in.
pub(crate) fn pieces_judged_so(body: &Body) -> bool {
    left_alone_note(body).is_some() || unjudged(body).is_some_and(|u| u.what == BOOLEAN || u.piece)
}

/// [`how_kept`] for a body a boolean left unchecked, or a piece of one, of what it was made from.
///
/// # Errors
/// Those of [`how_kept`].
pub(crate) fn how_kept_as_made(body: &Body) -> Result<Keeps> {
    let Some(made) = body.unchecked.as_deref().filter(|u| u.what == BOOLEAN || u.piece) else { return Ok(Keeps::Refused) };
    let operands = made.operands.lock().ok().and_then(|o| o.clone()).unwrap_or_default();
    how_kept(BOOLEAN, body, &operands.iter().collect::<Vec<_>>())
}

impl Unchecked {
    pub(crate) fn new(record: &crate::body::RecordCell, what: &str, operands: &[&Body]) -> Unchecked {
        let swept = operands.iter().flat_map(|b| swept_in(b)).collect();
        let operands: Vec<Body> = operands.iter().map(|b| operand(b)).collect();
        let depth = 1 + operands.iter().filter_map(|o| o.unchecked.as_deref()).map(|u| u.depth).max().unwrap_or(0);
        let of = match record {
            crate::body::RecordCell::Held(h) => Of::Held(Arc::downgrade(h)),
            r => Of::Record(Arc::downgrade(r.arc())),
        };
        Unchecked {
            of,
            what: what.to_string(),
            cut_target: None,
            op: None,
            piece: false,
            proved: false,
            operands: std::sync::Mutex::new(Some(operands)),
            fold: None,
            swept,
            depth,
        }
    }

    /// The sweeps with a fold noted in `body`, for a copy of it moved elsewhere, and that no check
    /// has judged it: no check of the copy's own is left, so it is checked whole. `None` where
    /// `body` has none and is judged.
    pub(crate) fn moved(body: &Body) -> Option<Unchecked> {
        let swept = swept_in(body);
        (!swept.is_empty() || unjudged(body).is_some()).then(|| Unchecked { swept, ..Unchecked::unjudged() })
    }

    /// What says no more than that no check has judged the body.
    fn unjudged() -> Unchecked {
        Unchecked {
            of: Of::Record(std::sync::Weak::new()),
            what: String::new(),
            cut_target: None,
            op: None,
            piece: false,
            proved: false,
            operands: std::sync::Mutex::new(Some(Vec::new())),
            fold: None,
            swept: Vec::new(),
            depth: 0,
        }
    }

    /// The step's operands, taken (once), when this is `record`'s.
    fn take(&self, record: &crate::body::RecordCell) -> Option<Vec<Body>> {
        let mine = match (&self.of, record) {
            (Of::Held(w), crate::body::RecordCell::Held(h)) => std::ptr::eq(w.as_ptr(), Arc::as_ptr(h)),
            (Of::Held(_), _) | (Of::Record(_), crate::body::RecordCell::Held(_)) => false,
            (Of::Record(w), r) => std::ptr::eq(w.as_ptr(), Arc::as_ptr(r.arc())),
        };
        if !mine {
            return None;
        }
        self.operands.lock().ok().and_then(|mut r| r.take())
    }
}

/// Outcome of checking a decoded record as [`Body::smlib`] imports it
/// (`Brep::from_record(record, true)`).
pub(crate) enum DecodedCheck {
    /// SMLib's full check accepted the body.
    Valid,
    /// SMLib refused the body — either its check failed or `Brep::from_record` rejected the
    /// record itself (for example a vertex or edge tolerance grown past 1 mm).
    Refused(String),
}

impl DecodedCheck {
    fn of(check: solidcraft_smlib::CheckReport) -> Self {
        if check.is_valid() { Self::Valid } else { Self::Refused(check.to_string()) }
    }
}

/// SMLib's full check of a decoded record as [`Body::smlib`] imports it for every later operation
/// (`Brep::from_record(record, true)`): the token over this thread's work stops it
/// ([`solidcraft_smlib::Brep::check_owned`]). Preserves [`KernelError::Internal`] when the
/// solidcore wrapper catches a panic.
pub(crate) fn check_decoded(what: &str, record: &Record) -> Result<DecodedCheck> {
    check_decoded_scoped(what, record, false)
}

/// [`check_decoded`] at the stitch's scope (`check_stitched`): the tolerance pass holds to
/// [`solidcore_ops::check::ValidityScope::Stitched`], as a stitch's own check does.
fn check_decoded_scoped(what: &str, record: &Record, stitched: bool) -> Result<DecodedCheck> {
    let brep = match solidcraft_smlib::Brep::from_record(record, true) {
        Ok(b) => b,
        Err(solidcraft_smlib::Error::Record(u)) => return Ok(DecodedCheck::Refused(u.to_string())),
        Err(e) => return Err(crate::smlib_error(format!("{what}: re-import"), e)),
    };
    let check = if stitched { brep.check_owned_stitched(CheckLevel::All) } else { brep.check_owned(CheckLevel::All) };
    check.map(DecodedCheck::of).map_err(|e| crate::smlib_error(format!("{what}: check"), e))
}

/// [`check_imported`] at the stitch's scope: a kept stitch's edges carry the tolerances the
/// stitch set, and its feature-end check holds the tolerance pass to them
/// ([`check_decoded_scoped`]) as the stitch's own check did, not to the rule for every body.
fn check_imported_stitched(what: &str, body: &Body) -> Result<DecodedCheck> {
    if let Some(held) = held_check(body) {
        return held;
    }
    match body.smlib().and_then(|b| b.try_clone().map_err(|e| crate::smlib_error("SMLib copy", e))) {
        Ok(copy) => copy.check_owned_stitched(CheckLevel::All).map(DecodedCheck::of).map_err(|e| crate::smlib_error(format!("{what}: check"), e)),
        Err(_) => check_decoded_scoped(what, body.record(), true),
    }
}

/// [`check_decoded`] of `body`'s record, on the form [`Body::smlib`] keeps for the operations
/// after it: the same import (`Brep::from_record(record, true)`), made once for the check and those
/// operations rather than once each. Importing a record with blend faces certifies each face's net
/// against its definition again, which can cost as much as the blend that made it. The check owns
/// a copy of the form, so the token over this thread's work stops it. A record the import refuses
/// goes to [`check_decoded`], which says why.
pub(crate) fn check_imported(what: &str, body: &Body) -> Result<DecodedCheck> {
    if let Some(held) = held_check(body) {
        return held;
    }
    // known already: no copy to check
    if let Some(known) = known_now(body) {
        return Ok(DecodedCheck::of(known));
    }
    match body.smlib().and_then(|b| b.try_clone().map_err(|e| crate::smlib_error("SMLib copy", e))) {
        Ok(copy) => known_or_checked(body, || copy.check_owned(CheckLevel::All).map_err(|e| crate::smlib_error(format!("{what}: check"), e))),
        Err(_) => check_decoded(what, body.record()),
    }
}

/// How the check of a feature's end would take a step's result ([`how_kept`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Keeps {
    /// It passes SMLib's full check.
    Valid,
    /// It fails only what [`accepts_inherited`] takes.
    Inherited,
    /// It fails only where the step left a part as it came in ([`untouched_faults::left_alone`]).
    LeftAlone,
    Refused,
}

/// How [`check_kept`] would take `body`, the result step `what` made of `operands` and left
/// unchecked. The checks made here are kept with their bodies.
///
/// # Errors
/// Stopped work; a check of `body` that could not run.
fn how_kept(what: &str, body: &Body, operands: &[&Body]) -> Result<Keeps> {
    let DecodedCheck::Refused(detail) = check_imported(what, body)? else { return Ok(Keeps::Valid) };
    let mut checks = Vec::with_capacity(operands.len());
    for o in operands {
        let check = match known_now(o) {
            Some(known) => Ok(known),
            None => solidcraft_smlib::Brep::from_record(o.record(), true).and_then(|s| s.check_owned(CheckLevel::All)),
        };
        match &check {
            Ok(c) => know(o, |k| k.check = Some(c.clone())),
            Err(e) if crate::smlib_stopped(e) => return Err(crate::smlib_error(format!("{what}: check"), e)),
            Err(_) => {}
        }
        checks.push(check);
    }
    let piece = body.unchecked.as_deref().is_some_and(|u| u.piece);
    Ok(if !piece && accepts_inherited(Some(body), &detail, &checks, operands) {
        Keeps::Inherited
    } else if combined_left_alone(body, &detail, &checks, operands) {
        Keeps::LeftAlone
    } else {
        not_stopped(what)?;
        Keeps::Refused
    })
}

/// That the work was not stopped: a stopped look at what a step left alone shows nothing, which
/// says nothing against the step.
fn not_stopped(what: &str) -> Result<()> {
    match solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped()) {
        true => Err(KernelError::Stopped(format!("{what}: check"))),
        false => Ok(()),
    }
}

/// [`crate::untouched_faults::left_alone`] for `body` where a boolean made it of `operands`, or it
/// is a piece of the one there is, and it was left unchecked.
fn combined_left_alone(body: &Body, detail: &str, checks: &[solidcraft_smlib::Result<solidcraft_smlib::CheckReport>], operands: &[&Body]) -> bool {
    use crate::untouched_faults::Did;
    let did = body.unchecked.as_deref().and_then(|u| if u.piece { Some(Did::Parted) } else { u.op.map(Did::Combined) });
    did.is_some_and(|did| crate::untouched_faults::left_alone(body, detail, checks, operands, did))
}

/// Whether [`check_kept`] would take `body`, the result step `what` made of `operands` and left
/// unchecked: it passes SMLib's full check, or fails only what its operands already fail
/// ([`accepts_inherited`]) or, for a boolean, what it left alone of them
/// ([`untouched_faults::left_alone`]). The checks made here are kept with their bodies.
///
/// # Errors
/// Stopped work; a check of `body` that could not run.
pub(crate) fn would_keep(what: &str, body: &Body, operands: &[&Body]) -> Result<bool> {
    Ok(how_kept(what, body, operands)? != Keeps::Refused)
}

/// Whether nothing a boolean of `operands` did is wrong in its result `body`: it passes SMLib's
/// full check, or fails it only where the operands came in so and were left alone. A result that
/// carries warnings in ([`accepts_inherited`]) is kept too, but not said to be sound here.
///
/// # Errors
/// Stopped work; a check of `body` that could not run.
pub(crate) fn boolean_did_no_wrong(body: &Body, operands: &[&Body]) -> Result<bool> {
    Ok(matches!(how_kept(BOOLEAN, body, operands)?, Keeps::Valid | Keeps::LeftAlone))
}

/// The name a boolean's check goes by.
pub(crate) const BOOLEAN: &str = "SMLib boolean";

/// The check known of `body`'s record ([`Known::check`]), unless the work is stopped: a blend
/// takes a pass of it for its input (`crate::blend_smlib`).
pub(crate) fn known_now(body: &Body) -> Option<solidcraft_smlib::CheckReport> {
    if solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped()) {
        return None;
    }
    known_check(body)
}

/// Whether `body`'s record is valid by construction ([`Known::constructed`]), unless the work is
/// stopped: a blend takes it as a pass for its input (`crate::blend_smlib`).
pub(crate) fn constructed_now(body: &Body) -> bool {
    !solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped()) && body.known.lock().is_ok_and(|k| k.constructed)
}

/// SMLib's whole check of `body`'s record as `check` makes it, made once ([`Known::check`]):
/// what [`failing_check`] or an earlier check of the body (or of a clone) found is taken unless
/// the work is stopped (a stopped check says so, as it always has), and a check made here is
/// kept for every later one. The checks it stands for are the same check of the same record.
fn known_or_checked(body: &Body, check: impl FnOnce() -> Result<solidcraft_smlib::CheckReport>) -> Result<DecodedCheck> {
    if let Some(known) = known_now(body) {
        return Ok(DecodedCheck::of(known));
    }
    let check = check()?;
    know(body, |k| k.check = Some(check.clone()));
    Ok(DecodedCheck::of(check))
}

/// All that SMLib's check finds in `body`, whose ordinary check ended early at edges or corners
/// held too wide for the part ([`is_width`]): made once ([`Known::past_widths`]). `None` where it
/// cannot be made, or the work is stopped.
pub(crate) fn check_past_widths(body: &Body) -> Option<Arc<str>> {
    if solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped()) {
        return None;
    }
    if let Some(known) = body.known.lock().ok()?.past_widths.clone() {
        return Some(known);
    }
    let copy = body.smlib().ok()?.try_clone().ok()?;
    let text: Arc<str> = copy.check_owned_past_tolerances(CheckLevel::All).ok()?.text.into();
    know(body, |k| k.past_widths = Some(text.clone()));
    Some(text)
}

/// The check of a body another kernel holds, by that kernel
/// ([`solidcraft_kernel_api::HeldBody::check`]), no record read; `None` when no other kernel holds
/// it or its kernel gives no check (the record is checked then). A check that cannot run is the
/// error why.
fn held_check(body: &Body) -> Option<Result<DecodedCheck>> {
    let held = body.held_body()?;
    // (the whole body, at the rigor the work runs at: the same check solidcore runs on its own)
    let rigor = crate::rigor::rigor();
    let given = crate::guard("held body check", || held.check(None, rigor).transpose().map_err(KernelError::from)).transpose()?;
    Some(given.map(|v| match v {
        solidcraft_kernel_api::Validity::Valid => DecodedCheck::Valid,
        solidcraft_kernel_api::Validity::Invalid(why) => DecodedCheck::Refused(why),
    }))
}

/// What `body`'s check says, as the loopback kernel answers its held bodies' checks: the check
/// [`check_kept`] runs, on solidcore's form of the body.
#[cfg(feature = "backend-loopback")]
pub(crate) fn validity(body: &Body) -> Result<solidcraft_kernel_api::Validity> {
    Ok(match check_imported("SMLib", body)? {
        DecodedCheck::Valid => solidcraft_kernel_api::Validity::Valid,
        DecodedCheck::Refused(why) => solidcraft_kernel_api::Validity::Invalid(why),
    })
}

/// What a step says of a result SMLib's check refuses, naming the operands (the input of a
/// blend) whose own check (`checks`, in order) fails or could not run: only when every operand
/// check succeeds and passes is the refusal reported as result-only.
pub(crate) fn refuses(checks: impl ExactSizeIterator<Item = solidcraft_smlib::Result<solidcraft_smlib::CheckReport>>) -> String {
    let n = checks.len();
    let name = |i: usize| match n {
        1 => "the input".to_string(),
        2 => ["the first operand", "the second operand"][i.min(1)].to_string(),
        _ => format!("operand {i}"),
    };
    let mut failing = Vec::new();
    let mut errored = Vec::new();
    for (i, check) in checks.enumerate() {
        match check {
            Ok(c) if c.is_valid() => {}
            Ok(_) | Err(solidcraft_smlib::Error::Record(_)) => failing.push(name(i)),
            Err(_) => errored.push(name(i)),
        }
    }
    let mut notes = Vec::new();
    if !failing.is_empty() {
        notes.push(format!("{} already fails it", failing.join(" and ")));
    }
    if !errored.is_empty() {
        notes.push(format!("{} could not be checked", errored.join(" and ")));
    }
    let whose = if notes.is_empty() { String::new() } else { format!(" ({})", notes.join("; ")) };
    format!("SMLib's check refuses the result{whose}")
}

/// SMLib's test of a surface with a row of its control net in one point away from its ends.
const POLE_TEST: &str = "SmBSplineSurface::Test #2 Bad Internal Pole";

/// Whether `err` is a step's refusal because its result, not an operand, has a surface with a pole
/// inside ([`POLE_TEST`]).
pub(crate) fn left_a_pole(err: &KernelError) -> bool {
    is_result_only_check_refusal(err) && err.failed_words().is_some_and(|msg| msg.contains(POLE_TEST))
}

/// SMLib's test of a surface whose control net doubles back on itself.
const FOLD_TEST: &str = "SmBSplineSurface::Test #5 Bad NonMonotonic CPts";

/// `detail`, the check of a step's result, with what it means when the result keeps a surface
/// that folds back on itself ([`FOLD_TEST`]) and an operand (`checks`, as [`refuses`] takes
/// them) already fails the same test: the operand folds through itself, as a sweep round a bend
/// tighter than its profile does, and the fold is in what the step kept. A fold that lies
/// outside the other body (inside a hole, or in open space) a cut leaves out, and the surface
/// it kept is trimmed back to its face before the check (`solidcore_ops::boolean`), so it never
/// comes here. Any other refusal is `detail` as it is.
pub(crate) fn with_fold_note(detail: &str, checks: &[solidcraft_smlib::Result<solidcraft_smlib::CheckReport>]) -> String {
    if !(detail.contains(FOLD_TEST) && checks.iter().any(folds)) {
        return detail.to_string();
    }
    format!("{}\n{FOLD_NOTE}", detail.trim_end())
}

/// Whether `check`, a body's, says that the body folds through itself ([`FOLD_TEST`]).
pub(crate) fn folds(check: &solidcraft_smlib::Result<solidcraft_smlib::CheckReport>) -> bool {
    check.as_ref().is_ok_and(|c| c.text.contains(FOLD_TEST))
}

/// What a refusal says of an operand that [`folds`], and what to change.
pub(crate) const FOLD_NOTE: &str = "An operand folds through itself (a sweep whose profile reaches past the tightest bend of its path does) and the fold stays in the result: make the profile smaller than that bend. A cut whose fold lies outside the part, such as inside a hole, builds.";

/// SMLib's test of an edge's tolerance against the body's.
const EDGE_TOLERANCE_TEST: &str = "SmBrep::Test #59 Tolerance";

/// How many times its body's tolerance an operand's edge has to be loose for a result refused by
/// [`EDGE_TOLERANCE_TEST`] to be put down to it ([`with_loose_edge_note`]): the test refuses 1000
/// times, and an edge a blend trims comes out up to four times looser than it went in.
const LOOSE_OPERAND_EDGE: f64 = 250.0;

/// `detail`, the check of a step's result, with the loosest imported edge an operand brought in
/// (`operands`: their records, and where their faces came from) where the check refuses an edge's
/// tolerance ([`EDGE_TOLERANCE_TEST`]) and that edge is loose enough to be behind it (#39712): an
/// import whose edge lies too far off its faces passes its own check, then a step raises the edge
/// past the limit. Any other refusal is `detail` as it is, and so is one of parts made here.
pub(crate) fn with_loose_edge_note<'a>(
    detail: String,
    operands: impl Iterator<Item = (&'a Record, Option<&'a [Option<crate::FaceSource>]>)>,
) -> String {
    if !detail.contains(EDGE_TOLERANCE_TEST) {
        return detail;
    }
    let loosest = operands
        .filter_map(|(r, sources)| {
            let (edge, tolerance) = crate::blend::loosest_imported_edge(r, sources?, LOOSE_OPERAND_EDGE * r.tolerance, |_, _| true)?;
            Some((r, edge, tolerance))
        })
        .max_by(|a, b| a.2.total_cmp(&b.2));
    let note = loosest.and_then(|(r, edge, tolerance)| {
        let at = crate::blend::edge_point(&Body::from_record(r.clone()).ok()?, edge)?;
        Some(crate::blend::loose_edge_note(at, tolerance, r.tolerance))
    });
    match note {
        Some(note) => format!("{}\n{note}", detail.trim_end()),
        None => detail,
    }
}

/// SMLib's tests of a face two of whose edges lie on each other, wholly or in part.
const COINCIDENT_EDGE_TESTS: &[&str] = &["SmFace::Test #33 Face has Coincident Edges", "SmFace::Test #34 Face has partially Coincident Edges"];

/// What a refusal of a boolean's result for [`COINCIDENT_EDGE_TESTS`] means, and what to change.
pub(crate) const COINCIDENT_EDGES_NOTE: &str =
    "two of its edges would lie on each other, where the bodies overlap or touch by very little: make them overlap more, or move them apart.";

/// `detail`, the check of a boolean's result, led by what it means in plain words when the
/// result has two edges lying on each other ([`COINCIDENT_EDGE_TESTS`]) and no operand (`checks`,
/// as [`refuses`] takes them) fails the same test, so the step made them; the check's own text
/// follows as the details. Any other refusal is `detail` as it is.
pub(crate) fn with_boolean_note(detail: &str, checks: &[solidcraft_smlib::Result<solidcraft_smlib::CheckReport>]) -> String {
    let coincident = |text: &str| COINCIDENT_EDGE_TESTS.iter().any(|test| text.contains(test));
    if !coincident(detail) || checks.iter().any(|c| c.as_ref().is_ok_and(|c| coincident(&c.text))) {
        return detail.to_string();
    }
    format!("{COINCIDENT_EDGES_NOTE}\n{}", detail.trim_start())
}

/// The names of the tests a check text says failed (`SmEdge::Test #7 Bad Edge Length`), cut where
/// the values or the owner start; `None` when a line says something else than a test failed
/// (its `N failed tests:` header and "AssertValid skipped" lines apart).
fn test_names(text: &str) -> Option<Vec<&str>> {
    let mut names = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !is_skipped(l)) {
        if is_header(line) {
            continue;
        }
        names.push(test_name(line)?);
    }
    Some(names)
}

/// Whether `line` says that the second half of the check did not run, as the first half failed.
pub(crate) fn is_skipped(line: &str) -> bool {
    line.starts_with("AssertValid skipped")
}

/// Whether the test `name` is of how wide an edge or a corner is held for the part's own
/// tolerance: all it takes to end a check with the rest of the body's faults unsaid.
pub(crate) fn is_width(name: &str) -> bool {
    matches_named_test(name, WIDTH_TESTS)
}

/// Whether `line` is the count a check text starts with (`2 failed tests:`).
pub(crate) fn is_header(line: &str) -> bool {
    line.ends_with("failed tests:") || line.ends_with("failed test:")
}

/// Where the name of the test ends in a check's line: where its values, its owner or its place start.
fn name_end(line: &str) -> usize {
    [" (", " [owner", " [face", " [edge", " [vertex"].iter().filter_map(|mark| line.find(mark)).min().unwrap_or(line.len())
}

/// The name of the test one line of a check text says failed ([`test_names`]).
pub(crate) fn test_name(line: &str) -> Option<&str> {
    let name = line.get(..name_end(line))?.trim_end();
    name.contains("::Test #").then_some(name)
}

/// Whether the test `name` only warns about a curve's shape ([`WARNING_TESTS`]).
pub(crate) fn is_warning(name: &str) -> bool {
    matches_named_test(name, WARNING_TESTS)
}

/// The tests of how a curve is stored, not of what the solid is: a part from another system can carry
/// them as it is (repeated control points, polar angles that do not run one way) and no step on it makes or fixes them.
/// Whole test names: other tests of the same classes (a cusp, a kink) say something about the shape.
const STORAGE_TESTS: &[&str] = &[REPEATED_CPTS_TEST, "SmPolarConversion::Test #3 Angles"];

/// Imported STEP/IGES solids frequently carry a tight fillet/trim spline that trips SMLib's
/// curvature-cusp warning (`Test #13` / `Test #14 Bad CurveCusp`) on untouched faces far from
/// the user's edit. Unlike [`STORAGE_TESTS`], these are NEVER waived by string match alone:
/// [`inherited_untouched_curve_cusps`] accepts them ONLY when (1) every operand's check succeeds,
/// (2) the result's cusp count does not exceed the operands' total cusp count, and (3)
/// [`failing_check_local`] proves zero failures on every face and edge created or modified by the
/// operation according to its [`crate::history::History`]. A stitch's waiver of them
/// ([`carried_curve_faults_of_stitch`]) is judged per curve instead: a result curve fails them
/// only where its history names an operand edge that fails the same test on its own curve.
const INHERITED_CURVE_CUSP_TESTS: &[&str] = &["SmBSplineCurve::Test #13 Bad CurveCusp", "SmBSplineCurve::Test #14 Bad CurveCusp"];

fn matches_named_test(name: &str, list: &[&str]) -> bool {
    list.iter().any(|t| name.strip_prefix(t).is_some_and(|rest| rest.is_empty() || rest.starts_with(':')))
}

/// The test of an edge's tolerance against the body's: it fails an edge that lies too far off its
/// faces for the part.
const EDGE_TOLERANCE_TESTS: &[&str] = &["SmBrep::Test #59 Tolerance"];

/// [`EDGE_TOLERANCE_TESTS`], and the same test of a vertex's tolerance ([`is_width`]).
const WIDTH_TESTS: &[&str] = &["SmBrep::Test #59 Tolerance", "SmBrep::Test #82 Tolerance"];

/// Whether `failure` refuses the body for the tolerance of an edge ([`EDGE_TOLERANCE_TESTS`]).
pub(crate) fn fails_edge_tolerance(failure: &CheckFailure) -> bool {
    failure.tests.iter().any(|t| matches_named_test(&t.name, EDGE_TOLERANCE_TESTS))
}

/// Whether `failure` fails a test that makes the body unusable: one that is neither a warning
/// about a curve's shape ([`WARNING_TESTS`]) nor about how a curve is stored ([`STORAGE_TESTS`]).
/// Those alone leave a valid edge (a boolean takes a part that comes in with them), so a body
/// that fails only them is kept; any other failed test (a face's edges coincide, an edge near a
/// seam) is one a modelling operation on the body is refused for.
pub(crate) fn fails_beyond_warnings(failure: &CheckFailure) -> bool {
    failure.tests.iter().any(|t| !matches_named_test(&t.name, WARNING_TESTS) && !matches_named_test(&t.name, STORAGE_TESTS))
}

/// SMLib's test of a curve or trim with a span whose control points coincide.
const REPEATED_CPTS_TEST: &str = "SmBSplineCurve::Test #15 Bad Repeated CPts";

/// An operand of a step as [`operand_check`] takes it.
pub(crate) enum Judged<'a> {
    /// The body: the check known of it is taken, and one made here is kept with it.
    Body(&'a Body),
    /// Open in SMLib. A check edits the body it is given, and this one may be shared with later
    /// operations, so a copy is checked.
    Open(&'a solidcraft_smlib::Brep),
    /// Its record, imported for the check.
    Record(&'a Record),
}

/// A check's line without the places it ends with (`[face 3]`): a number there is of the body checked.
fn unplaced(line: &str) -> &str {
    let end = [" [face ", " [edge ", " [vertex "].iter().filter_map(|mark| line.rfind(mark)).min();
    end.and_then(|end| line.get(..end)).unwrap_or(line)
}

/// The check of one operand of a step refused with `detail`, as [`inherited`] and the other
/// waivers read it.
///
/// (#37500) The check used to measure a UV trim's span by the surface's derivatives at the
/// middle of the whole trim, and now also asks that the span is one point on the surface. The
/// old reading is still counted for an operand: a result can keep a really short piece that only
/// an operand's trim, failing by that reading, excused (two walls whose breaks cross, cut).
/// Without it such a step is refused. So the operand is reported as failing the test too, with
/// the result's own line, without the face or edge of the result it names ([`unplaced`]).
pub(crate) fn operand_check(operand: Judged<'_>, detail: &str) -> solidcraft_smlib::Result<solidcraft_smlib::CheckReport> {
    let line = detail.lines().find(|l| l.contains(REPEATED_CPTS_TEST));
    let known = if let Judged::Body(body) = operand { known_now(body) } else { None };
    if let Some(known) = known.as_ref().filter(|k| line.is_none() || k.text.contains(REPEATED_CPTS_TEST)) {
        return Ok(known.clone());
    }
    let brep = match operand {
        Judged::Open(brep) => brep.try_clone()?,
        Judged::Record(record) => solidcraft_smlib::Brep::from_record(record, true)?,
        Judged::Body(body) => solidcraft_smlib::Brep::from_record(body.record(), true)?,
    };
    // (a reading that cannot be made excuses nothing)
    let line = line.filter(|_| matches!(brep.has_trim_pole_at_middle(), Ok(true)));
    let mut report = match known {
        Some(known) => known,
        None => brep.check_owned(CheckLevel::All)?,
    };
    if let Judged::Body(body) = operand {
        know(body, |k| k.check = Some(report.clone()));
    }
    if let Some(line) = line.filter(|_| !report.text.contains(REPEATED_CPTS_TEST)) {
        if !report.text.is_empty() && !report.text.ends_with('\n') {
            report.text.push('\n');
        }
        report.text.push_str(unplaced(line.trim()));
        report.text.push('\n');
        report.failures += 1;
    }
    Ok(report)
}

/// Whether `detail`, the check of a step's result, fails only [`STORAGE_TESTS`] an operand's check
/// (`operands`, as [`refuses`] takes them) fails too. A boolean, round or shell that carries
/// the curves of such a part over untouched makes a result that fails the same tests, which says
/// nothing against the step: it is accepted then (BUG-21). Any other test, a storage test the
/// operands pass, a check that says anything but failed tests, and an operand whose check could not
/// run all refuse the result.
pub(crate) fn inherited(detail: &str, operands: &[solidcraft_smlib::Result<solidcraft_smlib::CheckReport>]) -> bool {
    let Some(names) = test_names(detail).filter(|n| !n.is_empty()) else { return false };
    let Ok(checks) = operands.iter().map(|c| c.as_ref()).collect::<std::result::Result<Vec<_>, _>>() else { return false };
    let had: Vec<&str> = checks.iter().filter_map(|c| test_names(&c.text)).flatten().collect();
    names.iter().all(|n| matches_named_test(n, STORAGE_TESTS) && had.contains(n))
}

/// Whether `detail` fails only [`STORAGE_TESTS`] and [`INHERITED_CURVE_CUSP_TESTS`] with at least
/// one curve-cusp test, every operand check ran cleanly, and no curve-cusp test appears more times
/// in `detail` than across `operands` (i.e. zero new cusps were introduced).
pub(crate) fn inherited_curve_cusps_only(detail: &str, operands: &[solidcraft_smlib::Result<solidcraft_smlib::CheckReport>]) -> bool {
    let Some(names) = test_names(detail).filter(|n| !n.is_empty()) else { return false };
    let Ok(checks) = operands.iter().map(|c| c.as_ref()).collect::<std::result::Result<Vec<_>, _>>() else { return false };
    let had: Vec<&str> = checks.iter().filter_map(|c| test_names(&c.text)).flatten().collect();
    let mut saw_cusp = false;
    let mut result_cusp_counts: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for &n in &names {
        if matches_named_test(n, STORAGE_TESTS) {
            if !had.contains(&n) {
                return false;
            }
        } else if matches_named_test(n, INHERITED_CURVE_CUSP_TESTS) {
            saw_cusp = true;
            *result_cusp_counts.entry(n).or_insert(0) += 1;
        } else {
            return false;
        }
    }
    if !saw_cusp {
        return false;
    }
    for (cusp_name, count) in result_cusp_counts {
        let operand_count = had.iter().filter(|&&h| h == cusp_name).count();
        if count > operand_count {
            return false;
        }
    }
    true
}

/// Faces and edges created or modified by the operation that built `body`, from its
/// [`crate::history::History`]. Returns `None` when `body` carries no exact history.
fn changed_entities_from_history(body: &Body) -> Option<(Vec<usize>, Vec<usize>)> {
    use crate::history::{Change, EdgeOrigin};
    let h = body.history()?;
    let mut changed_faces = Vec::new();
    let mut changed_face_set = std::collections::HashSet::new();
    for (fi, f) in h.faces.iter().enumerate() {
        if f.change != Change::Kept {
            changed_faces.push(fi);
            changed_face_set.insert(fi);
        }
    }
    let mut changed_edges = Vec::new();
    for (ei, e) in h.edges.iter().enumerate() {
        let touches_changed_face = e.faces.iter().any(|f| changed_face_set.contains(f));
        let single_kept_edge = matches!(e.origins.as_slice(), [EdgeOrigin::Edge { .. }]);
        if touches_changed_face || !single_kept_edge {
            changed_edges.push(ei);
        }
    }
    Some((changed_faces, changed_edges))
}

/// The original target face at the failing UV trim. The message test is only
/// a cheap gate for the second check; edge identity never comes from its text.
pub(crate) fn grazing_cut_face(
    body: &Body,
    detail: &str,
    checks: &[solidcraft_smlib::Result<solidcraft_smlib::CheckReport>],
    target_faces: usize,
    tool_faces: usize,
) -> Option<usize> {
    use crate::history::{EdgeOrigin, FaceOrigin};
    let [a, b] = checks else { return None };
    if ![a, b].into_iter().all(|c| c.as_ref().is_ok_and(|r| r.is_valid())) {
        return None;
    }
    let names = test_names(detail)?;
    // The edge's trims on its two faces draw the same tip, so the check may refuse both.
    if names.is_empty() || !names.iter().all(|name| matches_named_test(name, &["SmBSplineCurve::Test #13 Bad CurveCusp"])) {
        return None;
    }
    let history = body.history()?;
    if history.operands != 2 {
        return None;
    }
    let (decoded, order) = solidcore_ops::Body::from_record(body.record(), true).ok()?;
    let edge = decoded.tight_uv_trim_edge(&order).ok()??;
    let [EdgeOrigin::Meet { a, b }] = history.edges.get(edge)?.origins.as_slice() else { return None };
    let (face, tool) = match (a.single()?, b.single()?) {
        (FaceOrigin::Face { operand: 0, face }, FaceOrigin::Face { operand: 1, face: tool })
        | (FaceOrigin::Face { operand: 1, face: tool }, FaceOrigin::Face { operand: 0, face }) => (face, tool),
        _ => return None,
    };
    (face < target_faces && tool < tool_faces).then_some(face)
}

pub(crate) fn cut_refusal(detail: String, face: Option<(usize, usize)>) -> KernelError {
    match face {
        Some((target_id, face)) => KernelError::GrazingCut { detail, target_id, face },
        None => KernelError::Failed(detail),
    }
}

/// Locality-verified waiver for pre-existing `Bad CurveCusp` warnings carried over on untouched
/// faces/edges of an imported operand: returns `true` only when [`inherited_curve_cusps_only`]
/// holds AND [`failing_check_local`] confirms zero check failures on every face and edge created
/// or modified by the operation.
pub(crate) fn inherited_untouched_curve_cusps(
    body: &Body,
    detail: &str,
    operands: &[solidcraft_smlib::Result<solidcraft_smlib::CheckReport>],
) -> bool {
    if !inherited_curve_cusps_only(detail, operands) {
        return false;
    }
    let Some((changed_faces, changed_edges)) = changed_entities_from_history(body) else {
        return false;
    };
    if changed_faces.is_empty() && changed_edges.is_empty() {
        return true;
    }
    // GATE: the waiver keeps the result only on a local check that ran and passed.
    matches!(failing_check_local(body, &changed_faces, &changed_edges), Ok(Checked::Passed))
}

/// Whether a cut whose result SMLib's check refuses with `detail` takes it anyway, because all it
/// fails is a fold the body cut came in with ([`FOLD_TEST`]): the test reads a surface's control
/// points, which can step back where the surface does not, so a file's part can fail it as it is
/// and every cut on it was refused, wherever the cut was. `checks` are those of the body cut and
/// of the tool, in that order.
///
/// `true` only where the result fails the test no more often than the body cut did, and nothing
/// else but [`STORAGE_TESTS`] that body fails too; the tool passes its check (a tool that folds is
/// a sweep wider than its bend, and stays refused); and every face and edge the cut made or
/// changed passes [`failing_check_local`], so the fold is on a face the cut left as it was.
pub(crate) fn cut_keeps_untouched_fold(body: &Body, detail: &str, checks: &[solidcraft_smlib::Result<solidcraft_smlib::CheckReport>]) -> bool {
    let [Ok(target), Ok(tool)] = checks else { return false };
    let (Some(names), Some(had)) = (test_names(detail), test_names(&target.text)) else { return false };
    let folds = |names: &[&str]| names.iter().filter(|n| matches_named_test(n, &[FOLD_TEST])).count();
    let carried = |n: &&str| matches_named_test(n, &[FOLD_TEST]) || matches_named_test(n, STORAGE_TESTS) && had.contains(n);
    if !tool.is_valid() || folds(&names) == 0 || folds(&names) > folds(&had) || !names.iter().all(carried) {
        return false;
    }
    let Some((faces, edges)) = changed_entities_from_history(body) else { return false };
    // GATE: the result is kept only on a local check that ran and passed.
    faces.is_empty() && edges.is_empty() || matches!(failing_check_local(body, &faces, &edges), Ok(Checked::Passed))
}

/// SMLib's warning-level tests of a B-spline curve: each is labelled a warning in SMLib's own
/// table (`SmBSplineCurve`'s "Warn …" and "… Warning: …" labels, `solidcore-kernel`
/// `geom/assert_array/labels.rs`), or says how the curve is stored ([`STORAGE_TESTS`]). They
/// say a curve has a near-kink, a slow or zero-speed point or repeated control points: its
/// shape is still a valid edge, as other kernels take it (solidcore#3653). Test #9 and #10
/// (`ERROR: Curve kinks back on itself`) are not here.
const WARNING_TESTS: &[&str] = &[
    "SmBSplineCurve::Test #3 Warn Coincident CPts",
    "SmBSplineCurve::Test #4 Warn Coincident CPts",
    "SmBSplineCurve::Test #5 Bad SpeedPt",
    "SmBSplineCurve::Test #6 Bad SpeedPt",
    "SmBSplineCurve::Test #7 Bad CurveKink",
    "SmBSplineCurve::Test #8 Bad CurveKink",
    "SmBSplineCurve::Test #11 Bad SpeedPt",
    "SmBSplineCurve::Test #12 Bad SpeedPt",
    "SmBSplineCurve::Test #13 Bad CurveCusp",
    "SmBSplineCurve::Test #14 Bad CurveCusp",
    "SmBSplineCurve::Test #15 Bad Repeated CPts",
    "SmPolarConversion::Test #3 Angles",
];

/// Whether `detail`, the check of a step's result, fails only [`WARNING_TESTS`], each of which
/// an operand's check (`operands`, as [`refuses`] takes them) already fails, and every operand
/// check ran. An operand that passes the check never gets here: the waiver only ever applies
/// to a part that came in with the warnings (an imported part), never to a valid one.
fn inherited_warnings_only(detail: &str, operands: &[solidcraft_smlib::Result<solidcraft_smlib::CheckReport>]) -> bool {
    let Some(names) = test_names(detail).filter(|n| !n.is_empty()) else { return false };
    let Ok(checks) = operands.iter().map(|c| c.as_ref()).collect::<std::result::Result<Vec<_>, _>>() else { return false };
    let had: Vec<&str> = checks.iter().filter_map(|c| test_names(&c.text)).flatten().collect();
    names.iter().all(|n| matches_named_test(n, WARNING_TESTS) && had.contains(n))
}

/// Waiver for warning-level curve tests ([`WARNING_TESTS`]) a part came in with (solidcore#3653):
/// `true` only when the result fails nothing but warnings its operands already fail
/// ([`inherited_warnings_only`]) AND the faces and edges the operation created or modified (its
/// [`crate::history::History`]) fail no warning more often than the faces and edges of the
/// operands (`operands`, in the history's operand order) they came from. A face trimmed beside a
/// warned edge keeps that edge's warnings, which it had; a curve the step made (where faces meet,
/// a round's rails, a curve it split in two) is held to the full check, as on a valid part.
/// Without exact history nothing is waived.
pub(crate) fn inherited_untouched_warnings(
    body: &Body,
    detail: &str,
    checks: &[solidcraft_smlib::Result<solidcraft_smlib::CheckReport>],
    operands: &[&Body],
) -> bool {
    use crate::history::{EdgeOrigin, FaceOrigin};
    if !inherited_warnings_only(detail, checks) {
        return false;
    }
    let (Some(history), Some((changed_faces, changed_edges))) = (body.history(), changed_entities_from_history(body)) else {
        return false;
    };
    // GATE: the waiver keeps the result only on a local check that ran; one that did not run
    // proves nothing of what the step made.
    let made = match failing_check_local(body, &changed_faces, &changed_edges) {
        Ok(Checked::Passed) => return true,
        Ok(Checked::Failed(made)) => made,
        Ok(Checked::NotChecked(_)) | Err(_) => return false,
    };
    // What the changed entities came from, operand by operand.
    let mut from: Vec<(Vec<usize>, Vec<usize>)> = vec![(Vec::new(), Vec::new()); operands.len()];
    for f in &changed_faces {
        for o in history.faces.get(*f).map(|f| f.origins.as_slice()).unwrap_or_default() {
            if let FaceOrigin::Face { operand, face } | FaceOrigin::Offset { operand, face } = *o
                && let Some((faces, _)) = from.get_mut(operand)
            {
                faces.push(face);
            }
        }
    }
    for e in &changed_edges {
        for o in history.edges.get(*e).map(|e| e.origins.as_slice()).unwrap_or_default() {
            if let EdgeOrigin::Edge { operand, edge } = *o
                && let Some((_, edges)) = from.get_mut(operand)
            {
                edges.push(edge);
            }
        }
    }
    let mut had: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for (operand, (mut faces, mut edges)) in operands.iter().zip(from) {
        faces.sort_unstable();
        faces.dedup();
        edges.sort_unstable();
        edges.dedup();
        if faces.is_empty() && edges.is_empty() {
            continue;
        }
        // An operand whose check did not run had warnings nobody counted: nothing is waived.
        match failing_check_local(operand, &faces, &edges) {
            Ok(Checked::Failed(f)) => f.tests.into_iter().for_each(|t| *had.entry(t.name).or_insert(0) += t.times),
            Ok(Checked::Passed) => {}
            Ok(Checked::NotChecked(_)) | Err(_) => return false,
        }
    }
    made.tests.iter().all(|t| matches_named_test(&t.name, WARNING_TESTS) && t.times <= had.get(&t.name).copied().unwrap_or(0))
}

/// Whether a step whose result SMLib's check refuses with `detail` takes it anyway: the result
/// fails only what its operands (`checks`, as [`refuses`] takes them) already fail and the step
/// did not make ([`inherited`], [`inherited_untouched_curve_cusps`],
/// [`inherited_untouched_warnings`]). `body` is the result with its history, when there is one,
/// and `operands` the bodies it was made from, in its history's order.
pub(crate) fn accepts_inherited(
    body: Option<&Body>,
    detail: &str,
    checks: &[solidcraft_smlib::Result<solidcraft_smlib::CheckReport>],
    operands: &[&Body],
) -> bool {
    inherited(detail, checks)
        || body.is_some_and(|b| inherited_untouched_curve_cusps(b, detail, checks) || inherited_untouched_warnings(b, detail, checks, operands))
}

/// The curve warnings a curve carries on itself (the degenerate-control-point, slow
/// first-derivative and curvature-cusp tests of `SmBSplineCurve`): a stitch's result fails them
/// only where the curves it sewn carried them in on, and the stitch's waiver of them is judged
/// per curve ([`carried_curve_faults_of_stitch`]). The coincident-control-points warning belongs
/// here because a sew's own pcurves can carry it where the curve they trim is the operands' own
/// near-kinked one: the trim of the merged edge is made by the stitch, and the near-degeneracy
/// it holds is the same fault the operands' curve carries, seen on the projection.
const CURVE_SHAPE_TESTS: &[&str] = &[
    "SmBSplineCurve::Test #4 Warn Coincident CPts",
    "SmBSplineCurve::Test #11 Bad SpeedPt",
    "SmBSplineCurve::Test #12 Bad SpeedPt",
    "SmBSplineCurve::Test #13 Bad CurveCusp",
    "SmBSplineCurve::Test #14 Bad CurveCusp",
];

/// Whether the check text `text` fails any of [`CURVE_SHAPE_TESTS`].
fn has_curve_shape_failure(text: &str) -> bool {
    test_names(text).is_some_and(|names| names.iter().any(|n| matches_named_test(n, CURVE_SHAPE_TESTS)))
}

/// Whether `detail`, the check of a step's result, fails only curve tests the bodies the step was
/// made from already fail (`operands`, their checks, as [`inherited`] takes them): the storage
/// tests ([`STORAGE_TESTS`]) the operands' checks fail too, and the curve warnings
/// ([`CURVE_SHAPE_TESTS`]) no more of in total than the operands' checks do — per curve, not per
/// test, because the merge of an operand's own near-kinked curve can surface the same fault as a
/// sibling warning of the family (a sew's new pcurve holds the near-degeneracy as coincident
/// control points where the operand's curve holds it as a cusp). Any other test, or a storage
/// test the operands pass, is the step's own and refuses; the curve warnings the gate leaves
/// through are attributed per curve by [`carried_curve_faults_of_stitch`].
pub(crate) fn carried_curve_faults(detail: &str, operands: &[solidcraft_smlib::Result<solidcraft_smlib::CheckReport>]) -> bool {
    let Some(names) = test_names(detail).filter(|n| !n.is_empty()) else { return false };
    let Ok(checks) = operands.iter().map(|c| c.as_ref()).collect::<std::result::Result<Vec<_>, _>>() else { return false };
    let had: Vec<&str> = checks.iter().filter_map(|c| test_names(&c.text)).flatten().collect();
    for n in &names {
        if matches_named_test(n, STORAGE_TESTS) {
            if !had.contains(n) {
                return false;
            }
        } else if !matches_named_test(n, CURVE_SHAPE_TESTS) {
            return false;
        }
    }
    let shape = |names: &[&str]| names.iter().filter(|n| matches_named_test(n, CURVE_SHAPE_TESTS)).count();
    shape(&names) <= shape(&had)
}

/// The SMLib index of record edge `e` (`SMLib`'s own order through `order`, as
/// [`failing_check_local`] maps them); `None` when the order does not cover it.
fn smlib_edge_of(order: Option<&solidcraft_smlib::history::Order>, e: usize) -> Option<usize> {
    match order {
        None => Some(e),
        Some(o) if o.pieces.is_empty() => o.edges.iter().position(|&c| c == e),
        Some(_) => None,
    }
}

/// The near-kink verdict on the curve of record edge `e` of `body`'s record, in SMLib's own view
/// of it: `Ok(Some(true))` when the curve fails one ([`CURVE_SHAPE_TESTS`]), `Ok(None)` when it
/// passes them all, `Err` when the verdict cannot be had — the record's edge order cannot be
/// proven ([`smlib_record_ordered`] failing, [`smlib_edge_of`] `None`), or the local check
/// failed. Stopped work comes out as `Err(Some(..))` so it reaches the caller as that
/// ([`crate::smlib_stopped`]); any other failure is `Err(None)`, a refusal rather than a pass.
fn edge_fails_curve_shape_test(body: &Body, e: usize) -> std::result::Result<Option<bool>, Option<solidcraft_smlib::Error>> {
    let (brep, order) = crate::native::smlib_record_ordered(body.record()).map_err(|_| None)?;
    let at = smlib_edge_of(order.as_ref(), e).ok_or(None)?;
    match brep.check_local(&[], &[at], CheckLevel::All) {
        Ok(check) => Ok(has_curve_shape_failure(&check.text).then_some(true)),
        Err(e) if crate::smlib_stopped(&e) => Err(Some(e)),
        Err(_) => Err(None),
    }
}

/// Whether `detail`, the check of the body a stitch made (`sewn`, its history `h` over
/// `operands`' records), fails only curve faults the bodies sewn carried in on, judged per curve:
/// [`carried_curve_faults`] takes the storage tests and the family total of the curve warnings, and
/// every result curve that fails a curve warning must be an operand's own curve — the edge it
/// fails on carries an operand edge in its history, and that operand edge fails a curve warning
/// of its own too (its own local check, which takes the edge's pcurves with it: the same
/// near-degeneracy can surface as a sibling warning of the family on the merge's projection).
/// Sewing merges the two copies of a shared edge into one curve, so the
/// operands' checks count a fault on it twice where the result counts it once; per curve, a
/// near-kink the stitch itself made cannot ride on the count the merge leaves spare. A history
/// the stitch could not prove, an edge whose near-kink verdict cannot be had, an operand whose
/// check could not run: all refuse (`Ok(false)`); a cancelled check is passed up as one.
pub(crate) fn carried_curve_faults_of_stitch(
    sewn: &Record,
    h: Option<&crate::history::History>,
    operands: &[&Record],
    detail: &str,
) -> std::result::Result<bool, solidcraft_smlib::Error> {
    let mut checks: Vec<solidcraft_smlib::Result<solidcraft_smlib::CheckReport>> = Vec::new();
    for r in operands {
        match operand_check(Judged::Record(r), detail) {
            Err(cancelled @ solidcraft_smlib::Error::Cancelled(_)) => return Err(cancelled),
            check => checks.push(check),
        }
    }
    if !carried_curve_faults(detail, &checks) {
        return Ok(false);
    }
    let Some(h) = h else { return Ok(false) };
    let sewn_body = match Body::from_record(sewn.clone()) {
        Ok(b) => b,
        Err(_) => return Ok(false),
    };
    let operand_bodies: Vec<Option<Body>> = operands.iter().map(|r| Body::from_record((*r).clone()).ok()).collect();
    for (e, edge) in h.edges.iter().enumerate() {
        match edge_fails_curve_shape_test(&sewn_body, e) {
            // a clean result edge has nothing to waive
            Ok(None) | Ok(Some(false)) => continue,
            Ok(Some(true)) => {}
            Err(Some(stopped)) => return Err(stopped),
            Err(None) => return Ok(false),
        }
        // The curve is the operands' own only where its history says an operand edge made it, and
        // that operand edge carries the same fault on its own curve.
        let mut carried = false;
        for o in &edge.origins {
            let crate::history::EdgeOrigin::Edge { operand, edge } = o else { continue };
            let Some(operand) = operand_bodies.get(*operand).and_then(|b| b.as_ref()) else { return Ok(false) };
            match edge_fails_curve_shape_test(operand, *edge) {
                Ok(Some(true)) => carried = true,
                Ok(None) | Ok(Some(false)) => {}
                Err(Some(stopped)) => return Err(stopped),
                Err(None) => return Ok(false),
            }
        }
        if !carried {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether `err` is a step refusal caused solely by SMLib's check rejecting the result while
/// every input operand passed SMLib's check (the operation itself succeeded).
pub fn is_result_only_check_refusal(err: &KernelError) -> bool {
    err.failed_words().is_some_and(|msg| msg.contains("SMLib's check refuses the result:"))
}

/// A mesh has no B-rep to check. A stitch that passed as made (#32959) has already had
/// its feature-end check, whether that check runs here or on another thread (#38599).
fn no_kept_check_needed(body: &Body) -> bool {
    body.is_mesh() || (body.unchecked.is_none() && body.known.lock().is_ok_and(|k| k.stitch_passed))
}

/// A stitch left for the end of the feature keeps its own tolerance rules on either thread.
fn check_kept_step(what: &str, body: &Body, operands: &[Body], cut_target: Option<usize>) -> Result<()> {
    let check = if what == "SMLib stitch" { check_imported_stitched(what, body) } else { check_imported(what, body) };
    verdict(what, Some(body), check, operands, cut_target)
}

/// Whether `err` is a refusal by SMLib's check that found a near-kink in a curve (a radius of
/// curvature near nothing) in the result, whatever else it found.
pub(crate) fn refused_for_a_kink(err: &KernelError) -> bool {
    err.failed_words().is_some_and(|msg| INHERITED_CURVE_CUSP_TESTS.iter().any(|test| msg.contains(test)))
}

/// SMLib's full check of a body a feature keeps, once a step of the feature left its check to
/// the end: an error with the check's reason unless it passes. Checked on the body's decoded
/// record as SMLib imports it for every later operation ([`check_imported`]); a body a stitch
/// made is checked at the stitch's scope ([`check_imported_stitched`]). A mesh body has
/// nothing to check.
pub fn check_kept(body: &Body) -> Result<()> {
    if no_kept_check_needed(body) {
        return Ok(());
    }
    // The step that made it, or an earlier check of it, showed its faults to be left as they were.
    if left_alone_note(body).is_some() {
        return Ok(());
    }
    match body.unchecked.as_deref().and_then(|u| u.take(&body.record).map(|o| (u, o))) {
        Some((u, _)) if u.proved && body.smlib().is_ok() => Ok(()),
        Some((u, operands)) => check_kept_step(&u.what, body, &operands, u.cut_target),
        None if body.held_body().is_some() => verdict("SMLib", Some(body), check_imported("SMLib", body), &[], None),
        None => verdict(
            "SMLib",
            Some(body),
            known_or_checked(body, || body.smlib()?.check(CheckLevel::All).map_err(|e| crate::smlib_error("SMLib: check", e))),
            &[],
            None,
        ),
    }
}

/// What to say of `body` where its check fails only at faces and edges a part came in with and the
/// step that made `body` left alone ([`untouched_faults::left_alone`]): how many faults, and where.
/// `None` for any other body, and before its check has run.
#[must_use]
pub fn left_alone_note(body: &Body) -> Option<Arc<str>> {
    body.known.lock().ok()?.left_alone.clone()
}

/// Whether [`check_kept`] of `body` would still judge it as the step that made it left it: no
/// check took the step's operands yet ([`detach_kept`] takes them once). A body no step left
/// unchecked is checked whole either way.
pub fn kept_check_intact(body: &Body) -> bool {
    body.unchecked.as_deref().is_none_or(|u| u.operands.lock().is_ok_and(|o| o.is_some()))
}

/// The refusal of a sweep that folds back through itself for the reason `fold`, keeping what the
/// sweep or its check said (`cause`): the fold may not be all that is wrong.
pub(crate) fn folded(fold: &str, cause: &str) -> KernelError {
    KernelError::Invalid(format!("{fold}; the sweep also failed: {cause}"))
}

/// What [`check_kept`] makes of SMLib's check of what step `what` made of `operands`.
fn verdict(what: &str, body: Option<&Body>, check: Result<DecodedCheck>, operands: &[Body], cut_target: Option<usize>) -> Result<()> {
    #[cfg(test)]
    VERDICTS.with(|v| v.set(v.get() + 1));
    match check? {
        DecodedCheck::Valid => Ok(()),
        DecodedCheck::Refused(detail) => {
            let checks: Vec<_> = operands.iter().map(|o| operand_check(Judged::Body(o), &detail)).collect();
            let bodies: Vec<&Body> = operands.iter().collect();
            if body.is_some_and(|b| b.unchecked.as_deref().is_some_and(|u| u.piece)) && !operands.is_empty() {
                if body.is_some_and(|b| combined_left_alone(b, &detail, &checks, &bodies)) {
                    return Ok(());
                }
                not_stopped(what)?;
                // A piece is refused for itself: what its whole fails says nothing more of it.
                return verdict(what, body, Ok(DecodedCheck::Refused(detail)), &[], None);
            }
            let accepted = accepts_inherited(body, &detail, &checks, &bodies)
                || cut_target.is_some() && body.is_some_and(|b| cut_keeps_untouched_fold(b, &detail, &checks));
            if accepted {
                return Ok(());
            }
            if body.is_some_and(|b| combined_left_alone(b, &detail, &checks, &bodies)) {
                return Ok(());
            }
            not_stopped(what)?;
            // A stitch left its check here with the bodies it sewn: curve faults their own
            // curves carry in are the stitch's carried over, not its making, judged per curve
            // ([`carried_curve_faults_of_stitch`]). A stitch has no cut target, so this cannot
            // shadow a near-tangent cut's face naming below. A cancelled local check is a
            // cancellation, not a refusal.
            if what == "SMLib stitch"
                && let Some(b) = body
            {
                let recs: Vec<&Record> = operands.iter().map(|o| o.record()).collect();
                match carried_curve_faults_of_stitch(b.record(), b.history(), &recs, &detail) {
                    Ok(true) => return Ok(()),
                    Ok(false) => {}
                    Err(cancelled) => return Err(crate::smlib_error("SMLib", cancelled)),
                }
            }
            let face = cut_target.and_then(|id| {
                let [target, tool] = operands else { return None };
                let body = body?;
                grazing_cut_face(body, &detail, &checks, target.record().faces.len(), tool.record().faces.len()).map(|face| (id, face))
            });
            let detail = body.map_or_else(|| detail.clone(), |b| crate::untouched_faults::placed(b, &detail));
            let detail = with_fold_note(&detail, &checks);
            let detail = if what == BOOLEAN { with_boolean_note(&detail, &checks) } else { detail };
            let detail = with_loose_edge_note(detail, operands.iter().map(|o| (o.record(), o.face_sources.as_deref().map(Vec::as_slice))));
            let detail = format!("{what}: {}: {detail}", refuses(checks.into_iter()));
            if let Some(fold) = body.and_then(|b| b.unchecked.as_deref()).and_then(|u| u.fold.as_deref()) {
                return Err(folded(fold, &detail));
            }
            let swept = body.and_then(|b| b.unchecked.as_deref()).map_or(&[][..], |u| &u.swept);
            if let Some(refusal) = swept.iter().find_map(|s| s.refusal()) {
                return Err(refusal);
            }
            Err(cut_refusal(detail, face))
        }
    }
}

/// What SMLib's check of a body found: kernel-api's [`Checked`], so the stub build names it too.
pub use solidcraft_kernel_api::{Checked, NotChecked};

/// The check of `body` that does not run: a mesh body, or one SMLib refuses outright.
fn not_run(body: &Body) -> Option<Checked> {
    if body.is_mesh() {
        return Some(Checked::NotChecked(NotChecked::Mesh));
    }
    #[cfg(test)]
    if FORCED_REFUSAL.get() {
        return Some(Checked::NotChecked(NotChecked::Refused("refused for a test".into())));
    }
    body.smlib_refusal().map(|r| Checked::NotChecked(NotChecked::Refused(r.why.clone())))
}

/// The check whose failure, if any, is `failure`: it ran.
fn ran(failure: Option<CheckFailure>) -> Checked {
    failure.map_or(Checked::Passed, Checked::Failed)
}

#[cfg(test)]
thread_local! {
    /// For tests: the checks [`check_kept`] and [`KeptCheck::run`] judged on this thread ([`verdict`]).
    static VERDICTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
thread_local! {
    /// For tests: every B-rep's check on this thread reads as one SMLib refuses ([`with_check_refused`]).
    static FORCED_REFUSAL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// For tests: `f` run with every B-rep's check on this thread ([`failing_check`],
/// [`failing_check_local`]) reading as [`NotChecked::Refused`], as for a body SMLib refuses.
#[cfg(test)]
pub(crate) fn with_check_refused<T>(f: impl FnOnce() -> T) -> T {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            FORCED_REFUSAL.set(false);
        }
    }
    FORCED_REFUSAL.set(true);
    let _reset = Reset;
    f()
}

/// SMLib's check of a body as an operation on it takes it ([`Body::smlib`], at every test): it
/// passes, what it fails, or that it did not run because it is not SMLib's to make (a mesh body,
/// one SMLib refuses outright: [`Body::smlib_refusal`] says why). A check that did not run is
/// never a pass ([`Checked`]). A check that cannot run on a body SMLib takes is the error why.
///
/// The check runs on a copy of the body's SMLib form, which it owns, so the token over this
/// thread's work stops it ([`solidcraft_smlib::Brep::check_owned`]), as it stops a feature's
/// detached check ([`KeptCheck`]): an import stopped part way stops in the check too.
///
/// A body its design's own kernel holds is checked by that kernel, where it has a check
/// ([`Body::its_kernels_alone`]).
pub fn failing_check(body: &Body) -> Result<Checked> {
    if body.its_kernels_alone()
        && let Some(given) = held_check(body)
    {
        return given.map(|check| match check {
            DecodedCheck::Refused(why) => {
                let test = FailedTest { name: why, number: None, owners: Vec::new(), edges: Vec::new(), times: 1 };
                Checked::Failed(CheckFailure { failures: 1, tests: vec![test] })
            }
            DecodedCheck::Valid => Checked::Passed,
        });
    }
    if let Some(not_run) = not_run(body) {
        return Ok(not_run);
    }
    // Known already, unless the work is stopped: a stopped check says so, as it always has.
    if !solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped())
        && let Some(known) = known_check(body)
    {
        return Ok(ran(check_failure_of(&known)));
    }
    let copy = body.smlib()?.try_clone().map_err(|e| crate::smlib_error("SMLib copy", e))?;
    let check = copy.check_owned(solidcraft_smlib::CheckLevel::All).map_err(|e| crate::smlib_error("SMLib's check", e))?;
    let failure = check_failure_of(&check);
    know(body, |k| k.check = Some(check));
    Ok(ran(failure))
}

/// What is known of a body's record, made once and shared by the body's clones
/// ([`Body::known`]): SMLib's whole check of it ([`failing_check`]) and the heals tried on it that
/// kept nothing (`crate::tolerance_heal`). The check is a function of the record, and each heal of
/// the record and the check it decides on ([`Heal::on`]), so what one caller found the next takes
/// instead of running it again: the import checks and heals a part, and Repair Part, which runs
/// the same heals on the same part, answers at once (solidcore#3653). A check or heal that was
/// stopped or failed inside the kernel leaves nothing known.
#[derive(Debug, Default)]
pub(crate) struct Known {
    /// SMLib's check of the body ([`failing_check`]).
    pub(crate) check: Option<solidcraft_smlib::CheckReport>,
    /// The stitch that made the body passed its own check of it (`Brep::check_stitched`, at the
    /// stitch's scope, on the body as the stitch made it, before its export): read only by
    /// [`check_kept`], the check of a body kept at a feature's end, which takes that verdict.
    /// Not [`Known::check`]: the body's own record may still fail its whole check (its gaps held
    /// to the body's tolerance, not to the zones the stitch sewed within), and every other reader
    /// of a pass (a later blend taking its input as checked) asks that check.
    pub(crate) stitch_passed: bool,
    /// The body is valid by construction: a straight prism over a region proven simple, whose
    /// step skips SMLib's check of it ([`Unchecked::proved`]; the rig's each-step mode keeps proving
    /// the construction). Read by a blend, which takes such an input as checked instead of
    /// checking it again (`crate::blend_smlib`), as it takes a pass of [`Known::check`].
    pub(crate) constructed: bool,
    /// The body fails its check only where the step that made it left a part as it came in: what to
    /// say of that ([`left_alone_note`]).
    pub(crate) left_alone: Option<Arc<str>>,
    /// The whole check of a body whose [`Known::check`] ended early at edges or corners held too
    /// wide ([`check_past_widths`]).
    pub(crate) past_widths: Option<Arc<str>>,
    /// Heals tried on this record that kept nothing.
    pub(crate) tried: Tried,
    /// Bad-gap repairs tried on this record that kept nothing: the gap (its bits), the check it
    /// decided on ([`decided_on`]), and what the repair refused, or the error it gave.
    pub(crate) gaps: Vec<(u64, Option<CheckFailure>, Result<Vec<String>>)>,
    /// Lids that could not close the holes in this body's faces for a round over them
    /// ([`solidcore_ops::CarryOnOps::closing`]): the lids, and the failure. A refused
    /// fillet is run up to four times, and each would take the seconds the lids' boolean takes to
    /// give up.
    pub(crate) unclosed: Vec<(Vec<solidcore_ops::Lids>, KernelError)>,
}

/// Heals tried on a record that kept nothing ([`Known::tried`]): each `None` when not tried,
/// else how it ended and the check it decided on, which a second try on that check gives again.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Tried {
    /// The tolerance heal (`crate::heal_tolerance_defects`).
    pub(crate) tolerance: Option<Heal>,
    /// The curve-cusp heal (`crate::heal_curve_cusps`).
    pub(crate) cusps: Option<Heal>,
    /// The periodic-seam heal.
    pub(crate) seams: Option<Heal>,
    /// The face-loop heal (`crate::tolerance_heal::heal_face_loops`).
    pub(crate) loops: Option<Heal>,
    /// Repair Part's turn of a closed solid that faces inward (it was not turned).
    pub(crate) outward: bool,
}

/// A heal tried on a record that kept nothing ([`Tried`]).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Heal {
    pub(crate) untaken: Untaken,
    /// The check it decided on ([`decided_on`]; `None`: the body's own): a heal decides by the
    /// check its caller gives, so it answers again only a caller deciding on the same one.
    pub(crate) on: Option<CheckFailure>,
}

/// How a heal that kept nothing ended ([`Tried`]): with nothing it could prove better, or with the
/// error it gave (it could not run on the record). A heal that was stopped, or failed inside the
/// kernel, is not known: it is run again.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Untaken {
    NotKept,
    Failed(KernelError),
}

impl Untaken {
    /// How the heal that gave `r` ended, when it kept nothing and a second try gives the same.
    pub(crate) fn of<T>(r: &Result<Option<T>>) -> Option<Untaken> {
        match r {
            Ok(None) => Some(Untaken::NotKept),
            Ok(Some(_)) | Err(KernelError::Heal(crate::HealFailure::Stopped) | KernelError::Internal(_)) => None,
            Err(e) => Some(Untaken::Failed(e.clone())),
        }
    }

    /// What the heal gave when it ended so.
    pub(crate) fn again<T>(&self) -> Result<Option<T>> {
        match self {
            Untaken::NotKept => Ok(None),
            Untaken::Failed(e) => Err(e.clone()),
        }
    }
}

/// The SMLib check of `body` already known ([`Known::check`]).
pub(crate) fn known_check(body: &Body) -> Option<solidcraft_smlib::CheckReport> {
    body.known.lock().ok().and_then(|k| k.check.clone())
}

/// The check a heal of `body` given `own` decides on, as [`Heal::on`] keeps it: `None` for the
/// body's own check (`own` not given, or the check known of its record), else `own`.
pub(crate) fn decided_on(body: &Body, own: Option<&CheckFailure>) -> Option<CheckFailure> {
    own.filter(|own| known_check(body).and_then(|k| check_failure_of(&k)).as_ref() != Some(*own)).cloned()
}

/// The heals already tried on `body`'s record that kept nothing ([`Known::tried`]).
pub(crate) fn tried(body: &Body) -> Tried {
    body.known.lock().map(|k| k.tried.clone()).unwrap_or_default()
}

/// What the bad-gap repair at `gap` deciding on `on` refused on `body`'s record (or why it
/// could not run), when it was tried so and kept nothing ([`Known::gaps`]).
pub(crate) fn tried_gap(body: &Body, gap: f64, on: &Option<CheckFailure>) -> Option<Result<Vec<String>>> {
    let known = body.known.lock().ok()?;
    known.gaps.iter().find(|(g, c, _)| *g == gap.to_bits() && c == on).map(|(_, _, refused)| refused.clone())
}

/// Whether what a heal of `body` just found is the record's for good, so it may be kept
/// ([`Known::tried`]): the work was not stopped or cancelled, and the body's solidcore-ops form,
/// which every heal starts from, was made or refused for good ([`Body::ops_settled`]), not left
/// unmade by a conversion stopped part way.
pub(crate) fn settled(body: &Body) -> bool {
    !solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped()) && !crate::watch::cancelled() && body.ops_settled()
}

/// Record what was found of `body`'s record ([`Known`]).
pub(crate) fn know(body: &Body, f: impl FnOnce(&mut Known)) {
    let _ = known_kept(body, f);
}

/// [`know`], and whether it is kept: not for a body another kernel holds.
#[must_use]
pub(crate) fn known_kept(body: &Body, f: impl FnOnce(&mut Known)) -> bool {
    if body.held_body().is_some() {
        return false;
    }
    body.known.lock().map(|mut k| f(&mut k)).is_ok()
}

/// [`failing_check`] of only some of the body's entities (indices in its record): the faces
/// `faces` with their loops and the edges `edges` with the vertices at their ends; the tests the
/// whole check runs of those entities, and none of the rest of the body nor its body-wide passes
/// ([`solidcraft_smlib::Brep::check_local`]), so it takes the time of those entities, not the
/// body's. For an edit of a body that passed the check, with `faces` the faces it changed (and
/// those beside an edge it changed) and `edges` the edges it changed, it is the check's verdict
/// on what the edit made; it proves nothing of the rest. It runs on the SMLib form the body keeps.
/// [`Checked::NotChecked`] where the body is not SMLib's to check, never a pass; a check that
/// cannot run on a body SMLib takes is the error why. Where SMLib numbers the body unlike its
/// record, it is the whole check.
pub(crate) fn failing_check_local(body: &Body, faces: &[usize], edges: &[usize]) -> Result<Checked> {
    if let Some(not_run) = not_run(body) {
        return Ok(not_run);
    }
    let (brep, order) = crate::native::smlib_operand_ordered(body)?;
    // the record's numbering in SMLib's: as it is, or through the order, one entity each
    let numbered = order.and_then(|o| {
        if !o.pieces.is_empty() {
            return None;
        }
        let at = |picked: &[usize], order: &[usize]| -> Option<Vec<usize>> {
            picked.iter().map(|i| if order.is_empty() { Some(*i) } else { order.iter().position(|c| c == i) }).collect()
        };
        Some((at(faces, &o.faces)?, at(edges, &o.edges)?))
    });
    let Some((faces, edges)) = numbered else { return failing_check(body) };
    let check = brep.check_local(&faces, &edges, CheckLevel::All).map_err(|e| crate::smlib_error("SMLib's check", e))?;
    Ok(ran(check_failure_of(&check)))
}

/// What SMLib's check failed in a body, shown in a line: the interface's.
pub use solidcraft_kernel_api::{CheckFailure, FailedTest};

/// The failure `check` reports, `None` when it passes.
pub fn check_failure_of(check: &solidcraft_smlib::CheckReport) -> Option<CheckFailure> {
    if check.is_valid() {
        return None;
    }
    let mut tests: Vec<FailedTest> = Vec::new();
    // "AssertValid skipped" says why the second half of the check did not run: not a test failed.
    for line in check.text.lines().map(str::trim).filter(|l| !l.is_empty() && !is_skipped(l)) {
        let name = line.get(..name_end(line)).unwrap_or(line).trim_end();
        let owner = line.rsplit_once("[owner ").and_then(|(_, rest)| rest.split_once(']')).map(|(owner, _)| owner.trim()).filter(|o| !o.is_empty());
        let edge = line.rsplit_once("[edge ").and_then(|(_, rest)| rest.split_once(']')).and_then(|(n, _)| n.trim().parse::<u32>().ok());
        let i = match tests.iter().position(|t| t.name == name) {
            Some(i) => i,
            None => {
                let number = name.split_once("Test #").and_then(|(_, rest)| {
                    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
                    digits.parse().ok()
                });
                tests.push(FailedTest { name: name.to_string(), number, owners: Vec::new(), edges: Vec::new(), times: 0 });
                tests.len() - 1
            }
        };
        if let Some(t) = tests.get_mut(i) {
            t.times += 1;
            if let Some(owner) = owner.filter(|o| !t.owners.iter().any(|known| known == o)) {
                t.owners.push(owner.to_string());
            }
            if let Some(edge) = edge.filter(|e| !t.edges.contains(e)) {
                t.edges.push(edge);
            }
        }
    }
    Some(CheckFailure { failures: check.failures, tests })
}

/// [`check_kept`] of a body, ready to run on another thread ([`detach_kept`]), under the token
/// of the work that detached it: stopping that work stops the check too.
pub struct KeptCheck(Kept, Option<solidcraft_smlib::stop::Stop>);

enum Kept {
    /// A mesh or a stitch that already passed ([`no_kept_check_needed`]).
    Nothing,
    /// A step's result, taken with its operands: a clone of the body, which shares its record and
    /// the SMLib form made from it ([`check_imported`]).
    Step { what: String, body: Box<Body>, operands: Vec<Body>, cut_target: Option<usize> },
    /// A native body without a pending step. Look up its report under the worker's stop token.
    Native(Box<Body>),
    /// A result valid by construction ([`Unchecked::proved`]): its SMLib form made, and the
    /// step's check ([`Kept::Step`]) run only where SMLib's import refuses its record.
    Proved(Box<Kept>),
}

/// Detach the body and any pending step's operands now. The worker shares the body's record
/// and check report with later operations, copying the SMLib form only if a check is needed.
pub fn detach_kept(body: &Body) -> KeptCheck {
    let stop = solidcraft_smlib::stop::current();
    if no_kept_check_needed(body) {
        return KeptCheck(Kept::Nothing, stop);
    }
    if let Some((u, operands)) = body.unchecked.as_deref().and_then(|u| u.take(&body.record).map(|o| (u, o))) {
        let step = Kept::Step { what: u.what.clone(), body: Box::new(body.clone()), operands, cut_target: u.cut_target };
        return KeptCheck(if u.proved { Kept::Proved(Box::new(step)) } else { step }, stop);
    }
    // Another kernel's body does not change: its kernel checks it when the check runs.
    if body.held_body().is_some() {
        return KeptCheck(Kept::Step { what: "SMLib".to_string(), body: Box::new(body.clone()), operands: Vec::new(), cut_target: None }, stop);
    }
    KeptCheck(Kept::Native(Box::new(body.clone())), stop)
}

impl KeptCheck {
    /// The check: [`check_kept`]'s result for the body it was detached from.
    pub fn run(self) -> Result<()> {
        let KeptCheck(kept, stop) = self;
        solidcraft_smlib::stop::scoped(stop, || kept.run())
    }
}

impl Kept {
    fn run(self) -> Result<()> {
        match self {
            Kept::Nothing => Ok(()),
            // Both branches own the SMLib form they check: the work's token stops them.
            Kept::Step { what, body, operands, cut_target } => check_kept_step(&what, &body, &operands, cut_target),
            Kept::Proved(step) => match *step {
                Kept::Step { ref body, .. } if body.smlib().is_ok() => Ok(()),
                step => step.run(),
            },
            Kept::Native(body) if left_alone_note(&body).is_some() => Ok(()),
            Kept::Native(body) => {
                let check = known_or_checked(&body, || {
                    let copy = body.smlib()?.try_clone().map_err(|e| crate::smlib_error("SMLib copy", e))?;
                    copy.check_owned(CheckLevel::All).map_err(|e| crate::smlib_error("SMLib: check", e))
                });
                verdict("SMLib", None, check, &[], None)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A straight extrusion of a region proven simple (lines and whole circles, holes inside)
    /// is valid by construction: an evaluation checking each feature leaves only its SMLib form
    /// to make at its end, no check, the body is known so (a blend takes it as checked), and
    /// SMLib's full check passes on every such solid all the same, over polygons of 3 to 64
    /// sides, concave ones, ones with collinear runs, discs, and circular and square
    /// holes, small and large. Where every step is checked the extrusion is still checked. A
    /// region with a partial arc is not proven: its solid is checked at the feature's end.
    #[test]
    fn a_prism_over_a_proven_simple_region_is_valid_by_construction() {
        use cad_geom::det::DetMath;
        use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
        let gon = |n: u32, r: f64, c: Vec2, turn: f64| {
            let pts: Vec<Vec2> = (0..n)
                .map(|i| {
                    let t = turn + f64::from(i) * std::f64::consts::TAU / f64::from(n);
                    Vec2::new(c.x + r * t.det_cos(), c.y + r * t.det_sin())
                })
                .collect();
            Loop2::polygon(&pts)
        };
        let square = |x: f64, y: f64, s: f64| Loop2::polygon(&[Vec2::new(x, y), Vec2::new(x + s, y), Vec2::new(x + s, y + s), Vec2::new(x, y + s)]);
        let rev = |l: Loop2| Loop2 {
            segs: l
                .segs
                .iter()
                .rev()
                .map(|s| match *s {
                    Seg2::Line { a, b } => Seg2::Line { a: b, b: a },
                    Seg2::Arc { center, radius, start, sweep } => Seg2::Arc { center, radius, start: start + sweep, sweep: -sweep },
                    other => other,
                })
                .collect(),
        };
        let mut regions = Vec::new();
        for &scale in &[0.5, 20.0, 400.0] {
            let c = Vec2::new(scale * 0.3, -scale * 0.7);
            for n in [3, 4, 5, 8, 13, 32, 48, 64] {
                regions.push(Region2 { outer: gon(n, scale, c, 0.1), holes: vec![] });
            }
            regions.push(Region2 { outer: gon(48, scale, c, 0.0), holes: vec![rev(Loop2::circle(c, scale / 3.0))] });
            regions.push(Region2 { outer: Loop2::circle(c, scale), holes: vec![rev(square(c.x - scale / 4.0, c.y - scale / 4.0, scale / 2.0))] });
            regions.push(Region2 { outer: Loop2::circle(c, scale), holes: vec![] });
            // a five-pointed star: concave
            let star: Vec<Vec2> = (0..10)
                .map(|i| {
                    let r = if i % 2 == 0 { scale } else { scale * 0.4 };
                    let t = f64::from(i) * std::f64::consts::TAU / 10.0;
                    Vec2::new(c.x + r * t.det_cos(), c.y + r * t.det_sin())
                })
                .collect();
            regions.push(Region2 { outer: Loop2::polygon(&star), holes: vec![] });
            // a plate with two square holes and a round one, its bottom side drawn in three pieces
            let s = scale;
            let plate = Loop2::polygon(&[
                Vec2::new(0.0, 0.0),
                Vec2::new(s, 0.0),
                Vec2::new(2.0 * s, 0.0),
                Vec2::new(3.0 * s, 0.0),
                Vec2::new(3.0 * s, s),
                Vec2::new(0.0, s),
            ]);
            let holes = vec![
                rev(square(0.2 * s, 0.2 * s, 0.4 * s)),
                rev(square(1.2 * s, 0.2 * s, 0.4 * s)),
                rev(Loop2::circle(Vec2::new(2.5 * s, 0.5 * s), 0.3 * s)),
            ];
            regions.push(Region2 { outer: plate, holes });
        }
        for (i, r) in regions.iter().enumerate() {
            assert!(cad_geom::simple_region::prism_proven(r, 3.0), "region {i} is proven");
            let (bodies, deferred) = validating(Validation::EachFeature, || crate::extrude(&Plane::XY, std::slice::from_ref(r), 0.0, 3.0));
            let bodies = bodies.unwrap_or_else(|e| panic!("region {i}: {e}"));
            assert!(deferred, "region {i}: its form is left for the feature's end");
            for (j, b) in bodies.iter().enumerate() {
                assert!(!b.holds_kernel_form(), "region {i}: no SMLib form made on the evaluation's thread");
                assert!(constructed_now(b), "region {i}: known valid by construction, for a blend of it");
                let before = VERDICTS.get();
                // as the feature's end runs it beside the evaluation, and in line
                if j % 2 == 0 {
                    detach_kept(b).run().unwrap();
                } else {
                    check_kept(b).unwrap();
                }
                assert_eq!(VERDICTS.get(), before, "region {i}: no check at the feature's end");
                assert!(b.holds_kernel_form(), "region {i}: the SMLib form is made there, as the check made it");
                assert_eq!(failing_check(b).unwrap(), Checked::Passed, "region {i}");
            }
            let (checked, _) = validating(Validation::EachStep, || crate::extrude(&Plane::XY, std::slice::from_ref(r), 0.0, 3.0));
            assert!(checked.is_ok(), "region {i}: checked where every step is");
        }
        // a slot with a rounded end: a partial arc, so not proven, and its solid is checked
        let slot = Loop2 {
            segs: vec![
                Seg2::Line { a: Vec2::new(0.0, -1.0), b: Vec2::new(5.0, -1.0) },
                Seg2::Arc { center: Vec2::new(5.0, 0.0), radius: 1.0, start: -std::f64::consts::FRAC_PI_2, sweep: std::f64::consts::PI },
                Seg2::Line { a: Vec2::new(5.0, 1.0), b: Vec2::new(0.0, 1.0) },
                Seg2::Line { a: Vec2::new(0.0, 1.0), b: Vec2::new(0.0, -1.0) },
            ],
        };
        let r = Region2 { outer: slot, holes: vec![] };
        assert!(!cad_geom::simple_region::prism_proven(&r, 3.0));
        let (bodies, deferred) = validating(Validation::EachFeature, || crate::extrude(&Plane::XY, std::slice::from_ref(&r), 0.0, 3.0));
        assert!(deferred, "the slot's solid is left for the feature's check");
        let bodies = bodies.unwrap();
        assert!(bodies.iter().all(|b| !constructed_now(b)), "the slot is not known valid by construction");
        let before = VERDICTS.get();
        check_kept(&bodies[0]).unwrap();
        assert_eq!(VERDICTS.get(), before + 1, "the slot's solid is checked");
    }

    /// The check at a feature's end is the record's check ([`Known::check`]): kept for the body
    /// and its clones, so [`failing_check`] and a later end-of-feature check of the same record
    /// take it instead of checking again; a verdict known first is what the end-of-feature check
    /// gives.
    #[test]
    fn the_end_of_feature_check_is_known_to_later_checks() {
        use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
        let square = Loop2 {
            segs: vec![
                Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(4.0, 0.0) },
                Seg2::Line { a: Vec2::new(4.0, 0.0), b: Vec2::new(4.0, 4.0) },
                Seg2::Line { a: Vec2::new(4.0, 4.0), b: Vec2::new(0.0, 4.0) },
                Seg2::Line { a: Vec2::new(0.0, 4.0), b: Vec2::new(0.0, 0.0) },
            ],
        };
        let region = Region2 { outer: square, holes: vec![] };
        let body = crate::extrude(&Plane::XY, std::slice::from_ref(&region), 0.0, 2.0).unwrap().remove(0);
        assert!(known_check(&body).is_none());
        let clone = body.clone();
        check_kept(&clone).unwrap();
        let known = known_check(&body).expect("the check is known to the body its clone was checked as");
        assert!(known.is_valid());
        assert_eq!(failing_check(&body).unwrap(), Checked::Passed);
        // a verdict known first is the end-of-feature check's
        let other = crate::extrude(&Plane::XY, std::slice::from_ref(&region), 0.0, 3.0).unwrap().remove(0);
        know(&other, |k| {
            k.check = Some(solidcraft_smlib::CheckReport { failures: 1, text: "SmFace::Test #34 Face has partially Coincident Edges: known".into() })
        });
        assert!(matches!(check_imported("SMLib", &other), Ok(DecodedCheck::Refused(t)) if t.contains("known")));
    }

    #[test]
    fn detached_whole_body_checks_share_reports_with_clones_and_honor_cancellation() {
        let body = crate::cylinder(solidcore_record::Vec3::new(0.0, 0.0, 0.0), solidcore_record::Vec3::Z, 3.0, 10.0).unwrap();
        let body = Body::from_record(body.record().clone()).unwrap();
        let clone = body.clone();
        assert!(known_check(&body).is_none());
        detach_kept(&clone).run().unwrap();
        assert!(known_check(&body).is_some_and(|report| report.is_valid()));

        let stop = solidcraft_smlib::stop::Stop::new();
        let detached = stop.within(|| detach_kept(&body));
        stop.stop();
        assert!(detached.run().unwrap_err().to_string().contains("cancelled"));
        assert!(known_check(&body).is_some_and(|report| report.is_valid()));

        // A fresh check of this cylinder would pass. A refusal proves the worker read the shared report.
        know(&body, |k| {
            k.check = Some(solidcraft_smlib::CheckReport { failures: 1, text: "SmFace::Test #34 Face has partially Coincident Edges: known".into() })
        });
        assert!(detach_kept(&clone).run().unwrap_err().to_string().contains("known"));
    }

    /// A check that fails only warning tests of a curve keeps the body; a face test failed
    /// beside them, or alone, does not (#31225).
    #[test]
    fn only_a_failure_beyond_the_warning_tests_makes_a_body_unusable() {
        let test = |name: &str| FailedTest { name: name.into(), number: None, owners: Vec::new(), edges: Vec::new(), times: 1 };
        let failed = |names: &[&str]| CheckFailure { failures: names.len(), tests: names.iter().map(|n| test(n)).collect() };
        let kink = "SmBSplineCurve::Test #7 Bad CurveKink: 2D BSplineCurve Warning: Kink at interior knot";
        let coincident = "SmFace::Test #34 Face has partially Coincident Edges: Face has partially Coincident Edges.";
        let seam = "SmFace::Test #36 Face Near missing Seam: Face Surface Seam has suspicious Edge near seam";
        assert!(!fails_beyond_warnings(&failed(&[kink])));
        assert!(!fails_beyond_warnings(&failed(&[kink, "SmBSplineCurve::Test #15 Bad Repeated CPts"])));
        assert!(fails_beyond_warnings(&failed(&[kink, coincident])));
        assert!(fails_beyond_warnings(&failed(&[coincident, kink])));
        assert!(fails_beyond_warnings(&failed(&[seam])));
        // a curve test that is not a warning: the curve kinks back on itself
        assert!(fails_beyond_warnings(&failed(&["SmBSplineCurve::Test #9 ERROR: Curve kinks back on itself"])));
        assert!(!fails_beyond_warnings(&failed(&[])));
    }

    #[test]
    fn a_step_is_checked_only_under_each_step() {
        assert_eq!(step(), Step::Skip, "outside an evaluation a step does not check its result");
        assert_eq!(validating(Validation::EachStep, step), (Step::Check, false));
        assert_eq!(validating(Validation::EachFeature, step), (Step::Defer, true));
        assert_eq!(validating(Validation::Off, step), (Step::Skip, false));
        // The thread's own mode comes back, also after a nested scope.
        let ((inner, outer), deferred) = validating(Validation::Off, || (validating(Validation::EachStep, step).0, step()));
        assert!(inner == Step::Check && outer == Step::Skip && !deferred);
        assert_eq!(step(), Step::Skip);
    }

    /// A check detached under a token runs under it on whatever thread runs it (the feature
    /// check beside the evaluation): stopping the work stops the check (solidcore#3247).
    #[test]
    fn a_detached_check_stops_with_the_work_that_detached_it() {
        let body = crate::cylinder(solidcore_record::Vec3::new(0.0, 0.0, 0.0), solidcore_record::Vec3::Z, 3.0, 10.0).unwrap();
        let stop = solidcraft_smlib::stop::Stop::new();
        let detached = stop.within(|| detach_kept(&body));
        stop.stop();
        let r = crate::par::kernel_thread("check").spawn(move || detached.run()).unwrap().join().unwrap();
        assert!(r.as_ref().is_err_and(|e| e.to_string().contains("cancelled")), "{r:?}");
        let free = solidcraft_smlib::stop::Stop::new();
        let detached = free.within(|| detach_kept(&body));
        assert!(detached.run().is_ok(), "a token never stopped changes nothing");
    }

    /// A check that does not run on a body SMLib refuses is not a pass: it says why, a step that
    /// keeps a result only on a pass reads it as the error why ([`Checked::gate`]), and it words
    /// itself "not checked", never as valid. The same body checked for real passes.
    #[test]
    fn a_check_that_does_not_run_is_not_a_pass() {
        use solidcore_record::Vec3;
        let good = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap();
        assert_eq!(failing_check(&good).unwrap(), Checked::Passed);
        for check in [with_check_refused(|| failing_check(&good)).unwrap(), with_check_refused(|| failing_check_local(&good, &[0], &[0])).unwrap()] {
            assert_eq!(check, Checked::NotChecked(NotChecked::Refused("refused for a test".into())));
            assert!(!check.passed() && check.failure().is_none());
            assert_eq!(check.to_string(), "not checked: SMLib refuses the body (refused for a test)");
            let gate = check.gate().unwrap_err().to_string();
            assert!(gate.contains("SMLib's check did not run") && gate.contains("refused for a test"), "{gate}");
        }
    }

    /// A mesh body is as it was: SMLib's check does not apply, a gate reads it as it always has
    /// (nothing against it), and it words itself "not applicable", never as valid.
    #[test]
    fn a_mesh_is_not_applicable_and_gates_as_before() {
        use solidcore_record::Vec3;
        let tetra = crate::mesh_body(
            &[Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)],
            &[[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]],
        )
        .unwrap();
        let check = failing_check(&tetra).unwrap();
        assert_eq!(check, Checked::NotChecked(NotChecked::Mesh));
        assert!(!check.passed());
        assert!(check.to_string().starts_with("not applicable"), "{check}");
        assert_eq!(check.gate().unwrap(), None);
    }

    /// #17689: [`failing_check`] checks a copy it owns, so a stopped token stops it (an import
    /// stopped part way), and it names each test the check failed, at its site, once.
    #[test]
    fn a_failing_check_stops_with_the_work_and_names_each_failed_test() {
        use solidcore_record::Vec3;
        let good = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let mut record = good.record().clone();
        record.vertices[0].point[2] += 0.5;
        let bad = Body::from_record(record).unwrap();
        let stop = solidcraft_smlib::stop::Stop::new();
        stop.stop();
        let r = stop.within(|| failing_check(&bad));
        assert!(r.as_ref().is_err_and(|e| e.to_string().contains("cancelled")), "{r:?}");
        // Run again with no token: the body's own SMLib form was not touched by the stopped check.
        let failure = failing_check(&bad).unwrap().into_failure().expect("the moved corner fails the check");
        let report = bad.smlib().unwrap().check(solidcraft_smlib::CheckLevel::All).unwrap();
        assert_eq!(failure.failures, report.failures);
        let lines: Vec<&str> = report.text.lines().map(str::trim).filter(|l| !l.is_empty() && !is_skipped(l)).collect();
        assert_eq!(failure.tests.iter().map(|t| t.times).sum::<usize>(), lines.len(), "{}", report.text);
        for t in &failure.tests {
            assert_eq!(lines.iter().filter(|l| l.starts_with(&t.name)).count(), t.times, "{t:?}");
            assert_eq!(
                t.number.map(|n| n.to_string()),
                t.name.split_once("Test #").map(|(_, r)| r.chars().take_while(char::is_ascii_digit).collect())
            );
            assert!(t.owners.iter().all(|o| lines.iter().any(|l| l.starts_with(&t.name) && l.contains(&format!("[owner {o}]")))), "{t:?}");
        }
        assert!(failure.to_string().starts_with(&format!("{} failed test", report.failures)), "{failure}");
        assert_eq!(failing_check(&good).unwrap(), Checked::Passed, "the box passes");
    }

    /// BUG-21: a part SMLib's check fails as it is (a B-spline with repeated control points,
    /// polar angles that do not run one way) keeps failing it after a boolean that carries those
    /// curves over untouched, and the step accepts the result; any other test, or a storage
    /// test the operands pass, still refuses it.
    #[test]
    fn a_result_failing_only_storage_tests_its_operand_already_fails_is_accepted() {
        let report = |text: &str| solidcraft_smlib::CheckReport { failures: text.lines().count(), text: text.to_string() };
        let spline = "SmBSplineCurve::Test #15 Bad Repeated CPts: BSplineCurve has Internal Coincident ControlPoints (tolerance= 1e-06) [owner SmBSplineCurve]";
        let polar = "SmPolarConversion::Test #3 Angles: Stored Angles must increase or decrease monotonically [owner SmPolarConversion]";
        let edge = "SmEdge::Test #7 Bad Edge Length: less than edge tolerance (offset=0, tolerance=1e-6) [owner SmEdge]";
        let detail = |text: &str| format!("{} failed tests:\n{text}", text.lines().count());
        let operands = [Ok(report(&format!("{spline}\n{polar}"))), Ok(report(""))];
        assert!(inherited(&detail(&format!("{spline}\n{polar}\n{spline}")), &operands), "the same tests, repeated on more edges");
        assert!(inherited(&detail(spline), &operands), "fewer of them");
        assert!(
            !inherited(&detail(edge), &[Ok(report(edge))]),
            "only how a curve is stored is carried over, a part with a bad edge is still refused"
        );
        assert!(!inherited(&detail(&format!("{spline}\n{edge}")), &operands), "a test the operands pass is the result's own fault");
        assert!(!inherited(&detail(edge), &[Ok(report(spline))]), "a test the operand does not fail");
        assert!(!inherited(&detail(polar), &[Ok(report("")), Ok(report(""))]), "operands that pass");
        assert!(!inherited(&detail(polar), &[Err(solidcraft_smlib::Error::Argument)]), "an operand the check could not run");
        assert!(!inherited("record refused: vertex tolerance grown past 1 mm", &operands), "not a list of failed tests");
        assert!(!inherited(&detail(""), &operands), "nothing named");
    }

    /// BUG-21 review (#24039): only the two storage tests by their whole name are carried over,
    /// not every test of their classes, and an operand whose check could not run refuses the
    /// result even when another operand fails the same storage test.
    #[test]
    fn a_curve_shape_test_or_an_operand_check_error_refuses_an_inherited_result() {
        let report = |text: &str| solidcraft_smlib::CheckReport { failures: text.lines().count(), text: text.to_string() };
        let detail = |text: &str| format!("{} failed tests:\n{text}", text.lines().count());
        let spline = "SmBSplineCurve::Test #15 Bad Repeated CPts: BSplineCurve has Internal Coincident ControlPoints (tolerance= 1e-06) [owner SmBSplineCurve]";
        let cusp = "SmBSplineCurve::Test #13 Bad CurveCusp: 2D BSplineCurve Warning: Extremely small radius of curvature (radius= 1e-09) [owner SmBSplineCurve]";
        assert!(!inherited(&detail(cusp), &[Ok(report(cusp))]), "a cusp is the curve's shape, not how it is stored");
        assert!(!inherited(&detail(&format!("{spline}\n{cusp}")), &[Ok(report(&format!("{spline}\n{cusp}")))]), "a cusp beside a storage test");
        assert!(inherited(&detail(spline), &[Ok(report(spline))]), "the storage test alone is still carried over");
        assert!(
            !inherited(&detail(spline), &[Ok(report(spline)), Err(solidcraft_smlib::Error::Argument)]),
            "an operand whose check could not run refuses, whatever the other one fails"
        );
    }

    /// A check line that carries only an edge tag (no values, no owner) still gives the plain test name.
    #[test]
    fn a_line_tagged_with_an_edge_gives_the_plain_test_name() {
        let names = test_names("1 failed test:\nSmEdge::Test #61 Valid: Bad Edge [edge 7]").expect("a test line");
        assert_eq!(names, ["SmEdge::Test #61 Valid: Bad Edge"]);
    }

    #[test]
    fn a_failed_test_on_an_edge_keeps_its_owner_and_counts_with_the_others() {
        let line = |edge: u32| {
            format!(
                "SmEdge::Test #61 Valid: Bad Edge fails pE->ValidateGeometry(FALSE) check [owner SmEdge] [edge {edge}]
"
            )
        };
        let check = solidcraft_smlib::CheckReport { failures: 2, text: line(4) + &line(17) };
        let failure = check_failure_of(&check).unwrap();
        assert_eq!(failure.tests.len(), 1, "{failure:?}");
        let test = &failure.tests[0];
        assert_eq!((test.number, test.times, test.owners.as_slice()), (Some(61), 2, &["SmEdge".to_string()][..]));
        assert_eq!(test.name, "SmEdge::Test #61 Valid: Bad Edge fails pE->ValidateGeometry(FALSE) check");
        assert_eq!(test.edges, [4, 17]);
        assert!(failure.to_string().ends_with("(×2) on edges 4, 17"), "{failure}");
        let many = solidcraft_smlib::CheckReport { failures: 10, text: (0..10).map(line).collect() };
        assert!(check_failure_of(&many).unwrap().to_string().ends_with("(×10) on edges 0, 1, 2, 3, 4, 5, 6, 7 and 2 more"));
    }

    #[test]
    fn the_mode_reaches_the_kernels_worker_threads() {
        let items = [0, 1, 2, 3];
        let (on_threads, deferred) = validating(Validation::EachFeature, || crate::par::map_on_threads(&items, 4, |_| step()));
        assert_eq!(on_threads, vec![Some(Step::Defer); 4]);
        assert!(deferred);
    }

    /// A join whose result SMLib's check refuses for two edges lying on each other says so in
    /// plain words, with what to change, before the check's test names (#40925).
    #[test]
    fn a_join_refused_for_coincident_edges_says_why_in_plain_words_first() {
        use solidcore_record::Vec3;
        let a = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let b = crate::box_solid(Vec3::new(5.0, 5.0, 5.0), Vec3::new(20.0, 20.0, 20.0)).unwrap();
        let test = "SmFace::Test #34 Face has partially Coincident Edges: Face has partially Coincident Edges. [owner SmFace]";
        let (joined, deferred) = validating(Validation::EachFeature, || crate::boolean(&a, &b, crate::BoolOp::Union));
        assert!(deferred);
        let joined = joined.unwrap().unwrap();
        know(&joined, |k| k.check = Some(solidcraft_smlib::CheckReport { failures: 1, text: test.into() }));
        let e = check_kept(&joined).unwrap_err().to_string();
        let (plain, details) = e.split_once("failed test").expect("the check's own text follows");
        assert!(plain.contains("SMLib boolean: SMLib's check refuses the result: two of its edges would lie on each other"), "{e}");
        assert!(plain.contains("make them overlap more, or move them apart"), "{e}");
        assert!(details.contains(test), "{e}");
    }

    /// A box with one corner moved off its three edges: SMLib's check refuses it. Under each_step
    /// the boolean that takes it refuses its result there; under each_feature it is not checked,
    /// says the check was left for later, and the check of the body kept refuses it. Both name
    /// the operand that already fails the check (#17230), also when the check runs detached.
    #[test]
    fn a_body_the_check_refuses_is_refused_at_the_step_or_at_the_end() {
        use solidcore_record::Vec3;
        let good = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap();
        assert!(check_kept(&good).is_ok());
        let mut record = good.record().clone();
        record.vertices[0].point[2] += 0.5;
        let bad = Body::from_record(record).unwrap();
        let e = check_kept(&bad).unwrap_err().to_string();
        assert!(e.contains("SMLib's check refuses the result"), "{e}");
        let tool = crate::box_solid(Vec3::new(5.0, 5.0, 5.0), Vec3::new(20.0, 20.0, 20.0)).unwrap();
        let (step, deferred) = validating(Validation::EachStep, || crate::boolean(&bad, &tool, crate::BoolOp::Union));
        let e = step.unwrap_err().to_string();
        assert!(e.contains("SMLib's check refuses the result (the first operand already fails it)") && !deferred, "{e}");
        let (joined, deferred) = validating(Validation::EachFeature, || crate::boolean(&bad, &tool, crate::BoolOp::Union));
        assert!(deferred);
        let joined = joined.unwrap().unwrap();
        let detached = detach_kept(&joined).run().unwrap_err().to_string();
        assert!(detached.contains("SMLib boolean: SMLib's check refuses the result (the first operand already fails it)"), "{detached}");
        let (joined, _) = validating(Validation::EachFeature, || crate::boolean(&bad, &tool, crate::BoolOp::Union));
        let e = check_kept(&joined.unwrap().unwrap()).unwrap_err().to_string();
        assert!(e.contains("SMLib boolean: SMLib's check refuses the result (the first operand already fails it)"), "{e}");
        // Only the operand that fails is named.
        let (joined, _) = validating(Validation::EachFeature, || crate::boolean(&tool, &bad, crate::BoolOp::Union));
        let e = check_kept(&joined.unwrap().unwrap()).unwrap_err().to_string();
        assert!(e.contains("(the second operand already fails it)"), "{e}");
        // The checks took the operands' records with the results: the bodies kept don't hold them.
        assert_eq!(Arc::strong_count(bad.record.arc()), 1);
        // A round on an edge away from the moved corner: the blend names its input the same way.
        let edge = [Vec3::new(10.0, 5.0, 10.0)];
        let (step, _) = validating(Validation::EachStep, || crate::fillet(&bad, &edge, 1.0));
        let e = step.unwrap_err().to_string();
        assert!(e.contains("SMLib's check refuses the result (the input already fails it)"), "{e}");
        let (round, deferred) = validating(Validation::EachFeature, || crate::fillet(&bad, &edge, 1.0));
        let e = check_kept(&round.unwrap()).unwrap_err().to_string();
        assert!(deferred && e.contains("SMLib fillet: SMLib's check refuses the result (the input already fails it)"), "{e}");
        let (off, deferred) = validating(Validation::Off, || crate::boolean(&bad, &tool, crate::BoolOp::Union));
        assert!(off.is_ok_and(|b| b.is_some()) && !deferred);
    }

    /// Recorded under off ([`validating_recorded`]), a step keeps what it combined as under
    /// each_feature and checks nothing: checked afterwards, its result gets each_feature's
    /// verdict word for word, its input named as already failing. A step that would check at once
    /// under each_feature says its work is not each_feature's.
    #[test]
    fn work_recorded_under_off_is_checked_later_as_each_feature_checks_it() {
        use solidcore_record::Vec3;
        let good = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let mut record = good.record().clone();
        record.vertices[0].point[2] += 0.5;
        let bad = Body::from_record(record).unwrap();
        let edge = [Vec3::new(10.0, 5.0, 10.0)];
        let (round, deferred) = validating(Validation::EachFeature, || crate::fillet(&bad, &edge, 1.0));
        let each_feature = check_kept(&round.unwrap()).unwrap_err().to_string();
        assert!(deferred && each_feature.contains("SMLib fillet: SMLib's check refuses the result (the input already fails it)"), "{each_feature}");
        let (round, recorded) = validating_recorded(Validation::Off, true, || crate::fillet(&bad, &edge, 1.0));
        assert_eq!(recorded, Recorded { deferred: true, diverged: false });
        let round = round.unwrap();
        assert!(kept_check_intact(&round));
        let detached = detach_kept(&round);
        assert!(!kept_check_intact(&round), "the check took the step's operands");
        assert_eq!(detached.run().unwrap_err().to_string(), each_feature);
        // Not recording, off keeps nothing to check later, as before.
        let (round, recorded) = validating_recorded(Validation::Off, false, || crate::fillet(&bad, &edge, 1.0));
        assert_eq!(recorded, Recorded::default());
        let plain = check_kept(&round.unwrap()).unwrap_err().to_string();
        assert!(!plain.contains("SMLib fillet"), "{plain}");
        // A round of a body the check accepts passes, recorded or not.
        let (round, recorded) = validating_recorded(Validation::Off, true, || crate::fillet(&good, &edge, 1.0));
        assert!(recorded.deferred && !recorded.diverged);
        assert!(check_kept(&round.unwrap()).is_ok());
        // Surface Offset checks its face at once under each_feature: under off it does not.
        let face = good.record().edges[0].uses[0].face as usize;
        let (_, recorded) = validating_recorded(Validation::Off, true, || crate::offset_surface(&good, &[face], 1.0, 0.01));
        assert!(recorded.diverged, "{recorded:?}");
        // Recording means nothing under the other modes.
        assert_eq!(validating_recorded(Validation::EachStep, true, step).0, Step::Check);
        assert_eq!(
            validating_recorded(Validation::Off, true, || (not_recordable(), step()).1),
            (Step::Defer, Recorded { deferred: true, diverged: true })
        );
    }

    /// The SMLib steps of shell, offset faces, draft and thicken (`crate::offset_backend::run`)
    /// follow the mode as a boolean does (#17601). Offset Faces first heals the body through it:
    /// on a body SMLib's check already refuses, that step is refused there under each_step,
    /// saying the body failed it before; left to the end under each_feature, where the kept
    /// body's check refuses it; and built under off.
    #[test]
    fn the_offset_steps_on_a_body_the_check_refuses_follow_the_mode() {
        use solidcore_record::Vec3;
        let good = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let mut record = good.record().clone();
        record.vertices[0].point[2] += 0.05;
        // The side across the box from the moved corner, which stays flat.
        let far_x = if record.vertices[0].point[0] < 5.0 { 10.0 } else { 0.0 };
        let bad = Body::from_record(record).unwrap();
        assert!(check_kept(&bad).is_err());
        let heal = |b: &Body| crate::heal::heal(b, &[]);
        let (step, deferred) = validating(Validation::EachStep, || heal(&bad));
        let e = step.unwrap_err().to_string();
        assert!(e.contains("SMLib healing: SMLib's check refuses the result (the body already fails it)") && !deferred, "{e}");
        let (healed, deferred) = validating(Validation::EachFeature, || heal(&bad));
        assert!(deferred);
        let e = check_kept(&healed.unwrap()).unwrap_err().to_string();
        assert!(e.contains("SMLib healing: SMLib's check refuses the result"), "{e}");
        let (healed, deferred) = validating(Validation::Off, || heal(&bad));
        assert!(healed.is_ok() && !deferred, "{healed:?}");
        // Offset Faces under off is no longer refused by the check (SMLib's own operation may
        // still refuse a body this far off).
        let side = [Vec3::new(far_x, 5.0, 5.0)];
        let (off, _) = validating(Validation::Off, || crate::offset_faces(&bad, &side, 1.0));
        assert!(off.as_ref().err().is_none_or(|e| !e.to_string().contains("SMLib's check refuses")), "{off:?}");
        // A body the check accepts is moved under every mode, and passes the check kept.
        for mode in Validation::ALL {
            let (moved, _) = validating(mode, || crate::offset_faces(&good, &side, 1.0));
            assert!(moved.as_ref().is_ok_and(|m| check_kept(m).is_ok()), "{mode:?}: {moved:?}");
        }
    }

    /// Surface Offset skips SMLib's check of each offset face and of their stitch under off, as
    /// Offset Faces does (#17601). A box edge stored as a cubic that runs a, b, a, b along its
    /// line stops half way (zero speed there, as some imported trims nearly do): SMLib's check
    /// refuses the box, and the offset of a face beside that edge inherits the defect. The offset
    /// is refused under each_step and each_feature, which still check at the step, and made
    /// under off.
    #[test]
    fn surface_offset_of_a_face_the_check_refuses_is_made_under_off() {
        use solidcore_record::Vec3;
        use solidcore_record::brep::Curve;
        let good = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let mut record = good.record().clone();
        let edge = &mut record.edges[0];
        let Curve::Line { start, end } = edge.curve else { panic!("a box edge is a line: {:?}", edge.curve) };
        let at = |t: f64| std::array::from_fn::<f64, 3, _>(|i| start[i] + t * (end[i] - start[i]));
        let [t0, t1] = edge.interval;
        let (a, b) = (at(t0), at(t1));
        edge.curve = Curve::Spline { knots: vec![t0, t0, t0, t0, t1, t1, t1, t1], points: vec![a, b, a, b] };
        let face = edge.uses[0].face as usize;
        let bad = Body::from_record(record).unwrap();
        let e = check_kept(&bad).unwrap_err().to_string();
        assert!(e.contains("Bad SpeedPt"), "{e}");
        let offset = |b: &Body| crate::offset_surface(b, &[face], 1.0, 0.01);
        for mode in [Validation::EachStep, Validation::EachFeature] {
            let (refused, deferred) = validating(mode, || offset(&bad));
            let e = refused.unwrap_err().to_string();
            assert!(e.contains("SMLib offset: SMLib's check refuses the result") && e.contains("Bad SpeedPt") && !deferred, "{mode:?}: {e}");
        }
        let (off, deferred) = validating(Validation::Off, || offset(&bad));
        let off = off.unwrap();
        assert!(off.is_surface() && off.face_count() == 1 && !deferred, "{off:?}");
        let m = crate::measure(&off).unwrap();
        assert!((m.area - 100.0).abs() < 1e-6, "{m:?}");
        // A face the check accepts is offset under every mode.
        for mode in Validation::ALL {
            let (moved, _) = validating(mode, || offset(&good));
            assert!(moved.as_ref().is_ok_and(|m| m.face_count() == 1 && check_kept(m).is_ok()), "{mode:?}: {moved:?}");
        }
    }

    /// #22138: a step whose decoded record fails SMLib's check on re-import is refused by
    /// [`check_kept`] and [`detach_kept`] without blaming a valid operand, and stopping a detached
    /// step check cancels it.
    #[test]
    fn kept_check_refuses_a_steps_invalid_decoded_record() {
        use solidcore_record::Vec3;
        let good = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let mut record = good.record().clone();
        record.vertices[0].point[2] += 0.5;
        let bad = Body::from_record(record).unwrap();

        let bad_inline = bad.clone().left_unchecked("SMLib chamfer", &[&good]);
        let e = check_kept(&bad_inline).unwrap_err().to_string();
        assert!(e.contains("SMLib chamfer: SMLib's check refuses the result") && !e.contains("already fails it"), "{e}");

        let bad_detached = bad.clone().left_unchecked("SMLib chamfer", &[&good]);
        let e = detach_kept(&bad_detached).run().unwrap_err().to_string();
        assert!(e.contains("SMLib chamfer: SMLib's check refuses the result") && !e.contains("already fails it"), "{e}");

        // Stopping a detached step check cancels it.
        let stop = solidcraft_smlib::stop::Stop::new();
        let good_step = good.clone().left_unchecked("SMLib chamfer", &[]);
        let detached = stop.within(|| detach_kept(&good_step));
        stop.stop();
        let r = crate::par::kernel_thread("check").spawn(move || detached.run()).unwrap().join().unwrap();
        assert!(r.as_ref().is_err_and(|e| e.to_string().contains("cancelled")), "{r:?}");
    }

    /// Valid cylinders far from the origin and across small, typical and large diameters joined
    /// onto a box pass post-export decoded-record validation under both `EachStep` and
    /// `EachFeature` (inline and detached).
    #[test]
    fn valid_cylinders_pass_decoded_record_validation() {
        use solidcore_record::Vec3;
        let far_base = Vec3::new(0.0, -1.0e6, 2.0e5);
        for mode in [Validation::EachStep, Validation::EachFeature] {
            let (cyl, _) = validating(mode, || crate::cylinder(far_base, Vec3::Z, 6.0, 25.0));
            let cyl = cyl.unwrap_or_else(|e| panic!("far cylinder under {mode:?}: {e}"));
            if mode == Validation::EachFeature {
                check_kept(&cyl).unwrap_or_else(|e| panic!("far cylinder check_kept: {e}"));
                let (cyl2, _) = validating(mode, || crate::cylinder(far_base, Vec3::Z, 6.0, 25.0));
                detach_kept(&cyl2.unwrap()).run().unwrap_or_else(|e| panic!("far cylinder detach_kept: {e}"));
            }
        }

        let plate = crate::box_solid(Vec3::ZERO, Vec3::new(80.0, 50.0, 10.0)).unwrap();
        for diameter in [0.2_f64, 20.0, 5000.0] {
            let radius = diameter / 2.0;
            for mode in [Validation::EachStep, Validation::EachFeature] {
                let (joined, _) = validating(mode, || {
                    let pin = crate::cylinder(Vec3::new(40.0, 25.0, 10.0), Vec3::Z, radius, 20.0)?;
                    crate::boolean(&plate, &pin, crate::BoolOp::Union)
                });
                let joined = joined.unwrap_or_else(|e| panic!("diameter {diameter} under {mode:?}: {e}")).expect("non-empty join");
                if mode == Validation::EachFeature {
                    check_kept(&joined).unwrap_or_else(|e| panic!("diameter {diameter} check_kept: {e}"));
                }
            }
        }
    }

    /// Valid spheres far from the origin across small, typical and large diameters pass
    /// post-export decoded-record validation under both `EachStep` and `EachFeature` (inline and
    /// detached).
    #[test]
    fn valid_spheres_pass_decoded_record_validation() {
        use solidcore_record::Vec3;
        let center = Vec3::new(0.0, 0.0, 6000.0);
        for diameter in [0.2_f64, 20.0, 5000.0] {
            let radius = diameter / 2.0;
            for mode in [Validation::EachStep, Validation::EachFeature] {
                let (ball, _) = validating(mode, || crate::sphere(center, radius));
                let ball = ball.unwrap_or_else(|e| panic!("sphere diameter {diameter} under {mode:?}: {e}"));
                if mode == Validation::EachFeature {
                    check_kept(&ball).unwrap_or_else(|e| panic!("sphere diameter {diameter} check_kept: {e}"));
                    let (ball2, _) = validating(mode, || crate::sphere(center, radius));
                    detach_kept(&ball2.unwrap()).run().unwrap_or_else(|e| panic!("sphere diameter {diameter} detach_kept: {e}"));
                }
            }
        }
    }

    #[test]
    fn modes_are_named_as_they_are_saved() {
        for v in Validation::ALL {
            assert_eq!(Validation::parse(v.id()), Some(v));
            assert_eq!(serde_json::to_value(v).ok(), Some(serde_json::json!(v.id())));
        }
        assert_eq!(Validation::parse("each step"), None);
        assert_eq!(Validation::default(), Validation::EachFeature);
    }

    #[test]
    fn result_only_check_refusal_distinguishes_result_from_operand_and_operation_errors() {
        use solidcore_record::Vec3;

        let result_only = KernelError::Failed("SMLib boolean: SMLib's check refuses the result: 9 failed tests:\nSmFace::Test #33".into());
        assert!(is_result_only_check_refusal(&result_only));

        for non_result_only in [
            KernelError::Failed("SMLib boolean: SMLib's check refuses the result (the first operand already fails it): 1 failed test".into()),
            KernelError::Failed("SMLib boolean: SMLib's check refuses the result (the second operand already fails it): 1 failed test".into()),
            KernelError::Failed(
                "SMLib boolean: SMLib's check refuses the result (the first operand and the second operand already fails it): 1 failed test".into(),
            ),
            KernelError::Failed("SMLib boolean: operation: relate conflict".into()),
            KernelError::Failed("boolean cancelled".into()),
            KernelError::Invalid("SMLib's check refuses the result: bad input".into()),
            KernelError::Internal("SMLib boolean: SMLib's check refuses the result: panic".into()),
        ] {
            assert!(!is_result_only_check_refusal(&non_result_only), "{non_result_only:?}");
        }

        // A real boolean against an invalid operand names that operand, so it is not result-only.
        let good = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let mut record = good.record().clone();
        record.vertices[0].point[2] += 0.5;
        let bad = Body::from_record(record).unwrap();
        let tool = crate::box_solid(Vec3::new(5.0, 5.0, 5.0), Vec3::new(20.0, 20.0, 20.0)).unwrap();
        let err = validating(Validation::EachStep, || crate::boolean(&bad, &tool, crate::BoolOp::Union)).0.unwrap_err();
        assert!(!is_result_only_check_refusal(&err), "{err}");
    }

    #[test]
    fn refuses_marks_operand_check_errors_as_non_result_only() {
        let valid = || Ok(solidcraft_smlib::CheckReport { failures: 0, text: String::new() });
        let invalid = || Ok(solidcraft_smlib::CheckReport { failures: 1, text: "SmEdge::Test #1".into() });
        let check_err = || Err(solidcraft_smlib::Error::Cancelled("check"));
        let as_kernel_err = |msg: String| KernelError::Failed(format!("SMLib boolean: {msg}: 1 failed test"));

        // Both operands checked and valid -> result-only.
        let both_valid = refuses([valid(), valid()].into_iter());
        assert_eq!(both_valid, "SMLib's check refuses the result");
        assert!(is_result_only_check_refusal(&as_kernel_err(both_valid)));

        // First operand check errored -> NOT result-only.
        let first_err = refuses([check_err(), valid()].into_iter());
        assert_eq!(first_err, "SMLib's check refuses the result (the first operand could not be checked)");
        assert!(!is_result_only_check_refusal(&as_kernel_err(first_err)));

        // Second operand check errored -> NOT result-only.
        let second_err = refuses([valid(), check_err()].into_iter());
        assert_eq!(second_err, "SMLib's check refuses the result (the second operand could not be checked)");
        assert!(!is_result_only_check_refusal(&as_kernel_err(second_err)));

        // Both operand checks errored -> NOT result-only.
        let both_err = refuses([check_err(), check_err()].into_iter());
        assert_eq!(both_err, "SMLib's check refuses the result (the first operand and the second operand could not be checked)");
        assert!(!is_result_only_check_refusal(&as_kernel_err(both_err)));

        // One operand failed and the other errored -> both reported, NOT result-only.
        let mixed = refuses([invalid(), check_err()].into_iter());
        assert_eq!(mixed, "SMLib's check refuses the result (the first operand already fails it; the second operand could not be checked)");
        assert!(!is_result_only_check_refusal(&as_kernel_err(mixed)));

        // Single-input operation whose input check errored -> NOT result-only.
        let single_err = refuses([check_err()].into_iter());
        assert_eq!(single_err, "SMLib's check refuses the result (the input could not be checked)");
        assert!(!is_result_only_check_refusal(&as_kernel_err(single_err)));
    }

    #[test]
    fn carried_curve_faults_takes_only_what_the_body_sewn_already_failed() {
        let report = |text: &str| solidcraft_smlib::CheckReport { failures: text.lines().count(), text: text.to_string() };
        let detail = |text: &str| format!("{} failed tests:\n{text}", text.lines().count());
        let cusp14 = "SmBSplineCurve::Test #14 Bad CurveCusp: 3D BSplineCurve Warning: Extremely small radius of curvature (radius= 1e-09) [owner SmBSplineCurve]";
        let cusp13 = "SmBSplineCurve::Test #13 Bad CurveCusp: 2D BSplineCurve Warning: Extremely small radius of curvature (radius= 1e-09) [owner SmBSplineCurve]";
        let slow12 = "SmBSplineCurve::Test #12 Bad SpeedPt: 3D BSplineCurve Warning: Interior 1st Deriv too slow [owner SmBSplineCurve]";
        let spline = "SmBSplineCurve::Test #15 Bad Repeated CPts: BSplineCurve has Internal Coincident ControlPoints (tolerance= 1e-06) [owner SmBSplineCurve]";
        let edge = "SmEdge::Test #7 Bad Edge Length: less than edge tolerance (offset=0, tolerance=1e-6) [owner SmEdge]";

        // Storage tests the input fails too, and near-kink curve warnings count for count, are
        // carried over.
        assert!(carried_curve_faults(&detail(spline), &[Ok(report(spline))]));
        assert!(carried_curve_faults(&detail(&format!("{cusp14}\n{spline}")), &[Ok(report(&format!("{cusp14}\n{spline}"))), Ok(report(""))]));
        assert!(carried_curve_faults(&detail(cusp13), &[Ok(report(&format!("{cusp13}\n{cusp13}")))]));
        assert!(carried_curve_faults(&detail(slow12), &[Ok(report(&format!("{slow12}\n{slow12}")))]));
        // A curve warning the input does not fail, a storage test the input passes, any other
        // test, or an input whose check could not run: all refuse.
        assert!(!carried_curve_faults(&detail(cusp14), &[Ok(report(""))]));
        assert!(!carried_curve_faults(&detail(spline), &[Ok(report(""))]));
        assert!(!carried_curve_faults(&detail(slow12), &[Ok(report(""))]));
        assert!(!carried_curve_faults(&detail(edge), &[Ok(report(edge))]));
        assert!(!carried_curve_faults(&detail(&format!("{cusp14}\n{edge}")), &[Ok(report(&format!("{cusp14}\n{edge}")))]));
        assert!(!carried_curve_faults(&detail(cusp14), &[Ok(report(cusp14)), Err(solidcraft_smlib::Error::Cancelled("check"))]));
    }

    /// Two flat rectangles 60 mm high share one side when the stitch spans their gap.
    /// The feature's check gives the same verdict inline and detached (#38599).
    #[test]
    fn a_detached_check_keeps_the_stitchs_verdict_on_a_flat_gap() {
        use crate::surfaces::{patch_region, stitch_at_requested_tolerance};
        use solidcore_record::{Loop2, Plane, Region2, Vec2};
        let rectangle = |lo, hi| {
            let outer = Loop2::polygon(&[Vec2::new(lo, 0.0), Vec2::new(hi, 0.0), Vec2::new(hi, 60.0), Vec2::new(lo, 60.0)]);
            patch_region(&Plane::XY, &Region2 { outer, holes: vec![] }).unwrap()
        };
        for (gap, tol, joined) in [(0.02, 0.005, false), (0.0001, 0.0, true), (0.02, 0.05, true), (0.02, 0.1, true), (0.001, 0.0, false)] {
            let (a, b) = (rectangle(0.0, 100.0), rectangle(100.0 + gap, 200.0));
            let (made, deferred) = validating(Validation::EachFeature, || stitch_at_requested_tolerance(&[&a, &b], tol));
            assert!(deferred);
            let sewn = made.unwrap();
            let counts = (sewn.face_count(), sewn.shell_count(), sewn.edge_count(), sewn.open_edge_count().unwrap());
            assert_eq!(counts, if joined { (2, 1, 7, 6) } else { (2, 2, 8, 8) });
            check_kept(&sewn).unwrap();
            detach_kept(&sewn).run().unwrap();
            assert!(!known_now(&sewn).is_some_and(|c| c.is_valid()), "a stitch pass is local to the feature");

            // With no pass recorded, check the stitch's own tolerances. Moving a corner
            // 0.5 mm out of the plane exceeds even the largest gap the stitch could close.
            let pending = |record| Body::from_record(record).unwrap().left_unchecked("SMLib stitch", &[&a, &b]);
            check_kept(&pending(sewn.record().clone())).unwrap();
            detach_kept(&pending(sewn.record().clone())).run().unwrap();
            let stop = solidcraft_smlib::stop::Stop::new();
            let stopped = stop.within(|| detach_kept(&pending(sewn.record().clone())));
            stop.stop();
            assert!(matches!(stopped.run(), Err(KernelError::Stopped(_))));
            let mut bad = sewn.record().clone();
            bad.vertices[0].point[2] += 0.5;
            let error = detach_kept(&pending(bad)).run().unwrap_err();
            assert!(is_result_only_check_refusal(&error), "{error}");
        }
        // Two squares meeting only at a corner across a 4e-5 mm gap (#38599 follow-up):
        // their vertices merge into one shell with 8 open edges and pass both checks.
        let square = |x0, y0, x1, y1| {
            let outer = Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]);
            patch_region(&Plane::XY, &Region2 { outer, holes: vec![] }).unwrap()
        };
        let (sa, sb) = (square(0.0, 0.0, 20.0, 20.0), square(-20.0, -20.0, -4e-5, 0.0));
        for tol in [0.001, 0.05] {
            let (made, deferred) = validating(Validation::EachFeature, || stitch_at_requested_tolerance(&[&sa, &sb], tol));
            assert!(deferred);
            let sewn = made.unwrap();
            assert_eq!((sewn.face_count(), sewn.shell_count(), sewn.edge_count(), sewn.open_edge_count().unwrap()), (2, 1, 8, 8));
            check_kept(&sewn).unwrap();
            detach_kept(&sewn).run().unwrap();
            let pending = Body::from_record(sewn.record().clone()).unwrap().left_unchecked("SMLib stitch", &[&sa, &sb]);
            detach_kept(&pending).run().unwrap();
        }
    }

    #[test]
    fn the_kept_check_of_a_stitched_body_holds_the_stitchs_tolerances() {
        use crate::stitch;
        use crate::surfaces::patch_region;
        use solidcore_record::brep as b;
        use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
        use solidcraft_smlib::{Brep as SmBrep, CheckLevel};

        // Two square patches side by side on z = 0, sharing the edge x = 1: the stitch sews them
        // into one body with that edge shared.
        let square = |x0: f64| {
            patch_region(
                &Plane::XY,
                &Region2 {
                    outer: Loop2 {
                        segs: vec![
                            Seg2::Line { a: Vec2::new(x0, 0.0), b: Vec2::new(x0 + 1.0, 0.0) },
                            Seg2::Line { a: Vec2::new(x0 + 1.0, 0.0), b: Vec2::new(x0 + 1.0, 1.0) },
                            Seg2::Line { a: Vec2::new(x0 + 1.0, 1.0), b: Vec2::new(x0, 1.0) },
                            Seg2::Line { a: Vec2::new(x0, 1.0), b: Vec2::new(x0, 0.0) },
                        ],
                    },
                    holes: vec![],
                },
            )
            .unwrap()
        };
        let sewn = stitch(&[&square(0.0), &square(1.0)], 1e-6).unwrap();
        let mut r = sewn.record().clone();
        let shared = r.edges.iter().filter(|e| e.uses.len() == 2).count();
        assert_eq!(shared, 1, "the stitch sews the shared edge");
        // As issue_2975's lifted sheets do: the stored shared edge lifted 0.004 above the faces'
        // plane, its zone (0.02) covering the lift, and vertex tolerances of 0.006 that do not
        // cover half of it. The stitch sews the gap (its scope takes it); the rule for every
        // body refuses it (a vertex gap past half the vertex tolerance).
        let mut lifted = false;
        for e in &mut r.edges {
            if e.uses.len() == 2
                && let b::Curve::Line { start, end } = &mut e.curve
            {
                start[2] += 0.004;
                end[2] += 0.004;
                e.tolerance = 0.02;
                lifted = true;
            }
        }
        assert!(lifted);
        for v in &mut r.vertices {
            v.tolerance = 0.006;
        }
        r.tolerance = 1e-4;
        let body = crate::Body::from_record(r.clone()).unwrap();
        // The rule for every body refuses what the stitch took:
        let every = SmBrep::from_record(&r, true).unwrap().check(CheckLevel::All).unwrap();
        assert!(!every.is_valid(), "{every}");
        // so a kept stitch whose check moved to the feature's end must not gain that refusal:
        // its check holds the tolerance pass to the stitch's scope, as its inline check did.
        let kept = body.left_unchecked("SMLib stitch", &[]);
        validating(Validation::EachFeature, || check_kept(&kept)).0.unwrap();
    }

    #[test]
    fn a_cusp_the_stitch_makes_refuses_where_the_operands_counts_leave_slack() {
        use crate::stitch;
        use crate::surfaces::patch_region;
        use solidcore_record::brep as b;
        use solidcore_record::brep::history::{Change, EdgeOrigin, EdgeProv, FaceOrigin, FaceProv, History};
        use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
        use solidcraft_smlib::{Brep as SmBrep, CheckLevel};

        // The two patches of stitch_takes_its_operands_curve_faults: they share the near-kink
        // cubic, and each operand's check refuses its own copy of it.
        let bad_side = |plane: &Plane, up: bool| {
            let (start, cusp) = if up { (10.0, 10.0 + 1e-7) } else { (0.0, 1e-7) };
            let cubic = Seg2::Cubic { p0: Vec2::new(10.0, start), p1: Vec2::new(5.0, start), p2: Vec2::new(0.0, start), p3: Vec2::new(0.0, cusp) };
            let rest = if up {
                vec![
                    Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) },
                    Seg2::Line { a: Vec2::new(10.0, 0.0), b: Vec2::new(10.0, 10.0) },
                    cubic,
                    Seg2::Line { a: Vec2::new(0.0, cusp), b: Vec2::new(0.0, 0.0) },
                ]
            } else {
                vec![
                    cubic,
                    Seg2::Line { a: Vec2::new(0.0, cusp), b: Vec2::new(0.0, -10.0) },
                    Seg2::Line { a: Vec2::new(0.0, -10.0), b: Vec2::new(10.0, -10.0) },
                    Seg2::Line { a: Vec2::new(10.0, -10.0), b: Vec2::new(10.0, 0.0) },
                ]
            };
            patch_region(plane, &Region2 { outer: Loop2 { segs: rest }, holes: vec![] }).unwrap()
        };
        let bad = bad_side(&Plane::XY, true);
        let side = bad_side(&Plane { origin: Vec3::new(0.0, 10.0, 0.0), ..Plane::XZ }, false);
        let sewn = stitch(&[&bad, &side], 1e-6).unwrap();
        let detail_of = |r: &b::Brep| {
            let check = SmBrep::from_record(r, true).unwrap().check(CheckLevel::All).unwrap();
            assert!(!check.is_valid(), "{check}");
            check.to_string()
        };
        let check_of = |r: &b::Brep| SmBrep::from_record(r, true).and_then(|s| s.check_owned(CheckLevel::All));
        let spline_edge = |r: &b::Brep| r.edges.iter().position(|e| !matches!(e.curve, b::Curve::Line { .. })).unwrap();

        // The merged cubic counts once where the operands' checks count it twice; the family
        // total of the curve warnings alone takes a further near-kink the stitch made. The rule
        // for curves, not counts, is what refuses it: a curve the stitch made carries no operand
        // edge in its history, however spare the counts the merge left.
        let made = sewn.record().clone();
        let cubic_in_made = spline_edge(&made);
        let cubic_in_bad = spline_edge(bad.record());
        let cubic_in_side = spline_edge(side.record());
        let made_detail = detail_of(&made);
        let made_checks = vec![check_of(bad.record()), check_of(side.record())];
        assert!(crate::validation::carried_curve_faults(&made_detail, &made_checks), "{made_detail}");

        // The history: the merged cubic is the operands' own (both copies), or the stitch's own
        // (no operand edge made it).
        let history = |carried: bool| {
            let origins = |i: usize| -> Vec<EdgeOrigin> {
                if i == cubic_in_made && carried {
                    vec![EdgeOrigin::Edge { operand: 0, edge: cubic_in_bad }, EdgeOrigin::Edge { operand: 1, edge: cubic_in_side }]
                } else if i == cubic_in_made {
                    vec![]
                } else {
                    vec![EdgeOrigin::Edge { operand: 0, edge: 0 }]
                }
            };
            History {
                operands: 2,
                faces: made
                    .faces
                    .iter()
                    .enumerate()
                    .map(|(i, _)| FaceProv { origins: vec![FaceOrigin::Face { operand: i, face: 0 }], change: Change::Kept })
                    .collect(),
                edges: (0..made.edges.len()).map(|i| EdgeProv { faces: vec![], origins: origins(i) }).collect(),
            }
        };
        assert!(
            crate::validation::carried_curve_faults_of_stitch(&made, Some(&history(true)), &[bad.record(), side.record()], &made_detail).unwrap()
        );
        assert!(
            !crate::validation::carried_curve_faults_of_stitch(&made, Some(&history(false)), &[bad.record(), side.record()], &made_detail).unwrap()
        );

        // A verdict that cannot be had refuses rather than reading as a pass: a history over an
        // edge index past the record cannot be checked at all, so the waiver refuses even though
        // the merged cubic itself is the operands' own.
        let history_past = {
            let mut edges: Vec<_> = (0..made.edges.len())
                .map(|i| EdgeProv { faces: vec![], origins: vec![EdgeOrigin::Edge { operand: 0, edge: i.min(made.edges.len() - 1) }] })
                .collect();
            edges.push(EdgeProv { faces: vec![], origins: vec![EdgeOrigin::Edge { operand: 0, edge: 0 }] });
            History {
                operands: 2,
                faces: made
                    .faces
                    .iter()
                    .enumerate()
                    .map(|(i, _)| FaceProv { origins: vec![FaceOrigin::Face { operand: i, face: 0 }], change: Change::Kept })
                    .collect(),
                edges,
            }
        };
        assert!(
            !crate::validation::carried_curve_faults_of_stitch(&made, Some(&history_past), &[bad.record(), side.record()], &made_detail).unwrap()
        );
    }

    #[test]
    fn a_coincident_points_warning_on_a_carried_curve_gates_through_and_a_stitch_made_one_refuses() {
        // The sew of stitch_takes_its_operands_curve_faults on a platform whose check names the
        // edge: the merged cubic's warnings, plus the `Warn Coincident CPts` the stitch's own
        // pcurve for the second face carries (its last two control points coincide where the
        // operand's curve holds the near-kink as a cusp).
        let report = |text: &str| solidcraft_smlib::CheckReport { failures: text.lines().count(), text: text.to_string() };
        let cusp14 = "SmBSplineCurve::Test #14 Bad CurveCusp: 3D BSplineCurve Warning: Extremely small radius of curvature (radius= 1e-09) [owner SmBSplineCurve] [edge 2]";
        let cusp13 = "SmBSplineCurve::Test #13 Bad CurveCusp: 2D BSplineCurve Warning: Extremely small radius of curvature (radius= 1e-09) [owner SmBSplineCurve] [edge 2]";
        let coincident = "SmBSplineCurve::Test #4 Warn Coincident CPts: BSplineCurve's last two control points are coincident - not an error by itself, but copmmonly part of a problem. (offset=     0, tolerance= 1e-12) [owner SmBSplineCurve] [edge 2]";
        let operand = format!("{cusp14}\n{cusp13}");
        let operands = vec![Ok(report(&operand)), Ok(report(&operand))];

        // The sewn result's family total (3) is within the operands' (4): the gate takes it, the
        // per-curve rule deciding — including a lone curve warning the operands name none of
        // (a stitch-made one is refused there, on the edge's history). Curve warnings beyond the
        // family total the operands leave refuse here, as does any test outside the family the
        // operands do not name.
        let carried_result = format!("{cusp14}\n{cusp13}\n{coincident}");
        assert!(crate::validation::carried_curve_faults(&carried_result, &operands), "{carried_result}");
        let lone_coincident = "SmBSplineCurve::Test #4 Warn Coincident CPts: BSplineCurve's last two control points are coincident - not an error by itself, but copmmonly part of a problem. (offset=     0, tolerance= 1e-12) [owner SmBSplineCurve] [edge 7]";
        assert!(crate::validation::carried_curve_faults(lone_coincident, &operands), "{lone_coincident}");
        let made_cusp = |edge| {
            format!(
                "SmBSplineCurve::Test #13 Bad CurveCusp: 2D BSplineCurve Warning: Extremely small radius of curvature (radius= 1e-09) [owner SmBSplineCurve] [edge {edge}]"
            )
        };
        let stitch_made = format!("{carried_result}\n{}\n{}", made_cusp(5), made_cusp(7));
        assert!(!crate::validation::carried_curve_faults(&stitch_made, &operands), "{stitch_made}");
        let storage = "SmBSplineCurve::Test #15 Bad Repeated CPts: BSplineCurve has repeated control points (offset= 0, tolerance= 1e-12) [owner SmBSplineCurve] [edge 2]";
        assert!(!crate::validation::carried_curve_faults(storage, &operands), "{storage}");
    }

    #[test]
    fn inherited_curve_cusps_only_accepts_non_increasing_cusp_counts_and_refuses_new_or_other_defects() {
        let report = |text: &str| solidcraft_smlib::CheckReport { failures: text.lines().count(), text: text.to_string() };
        let detail = |text: &str| format!("{} failed tests:\n{text}", text.lines().count());
        let cusp14 = "SmBSplineCurve::Test #14 Bad CurveCusp: 3D BSplineCurve Warning: Extremely small radius of curvature (radius= 1e-09) [owner SmBSplineCurve]";
        let cusp13 = "SmBSplineCurve::Test #13 Bad CurveCusp: 2D BSplineCurve Warning: Extremely small radius of curvature (radius= 1e-09) [owner SmBSplineCurve]";
        let spline = "SmBSplineCurve::Test #15 Bad Repeated CPts: BSplineCurve has Internal Coincident ControlPoints (tolerance= 1e-06) [owner SmBSplineCurve]";
        let edge = "SmEdge::Test #7 Bad Edge Length: less than edge tolerance (offset=0, tolerance=1e-6) [owner SmEdge]";

        // Pre-existing cusp carried over with equal or lower count -> eligible for locality check.
        assert!(inherited_curve_cusps_only(&detail(cusp14), &[Ok(report(cusp14)), Ok(report(""))]));
        assert!(inherited_curve_cusps_only(&detail(&format!("{cusp14}\n{spline}")), &[Ok(report(&format!("{cusp14}\n{spline}"))), Ok(report(""))]));
        assert!(inherited_curve_cusps_only(&detail(cusp13), &[Ok(report(&format!("{cusp13}\n{cusp13}"))), Ok(report(""))]));

        // A NEW cusp (count 2 vs operand count 1, or 1 vs 0) -> strictly refused.
        assert!(!inherited_curve_cusps_only(&detail(&format!("{cusp14}\n{cusp14}")), &[Ok(report(cusp14)), Ok(report(""))]));
        assert!(!inherited_curve_cusps_only(&detail(cusp14), &[Ok(report("")), Ok(report(""))]));

        // Any structural/non-cusp defect alongside a cusp -> strictly refused.
        assert!(!inherited_curve_cusps_only(&detail(&format!("{cusp14}\n{edge}")), &[Ok(report(&format!("{cusp14}\n{edge}"))), Ok(report(""))]));

        // Storage test alone (no cusp) -> handled by `inherited`, not `inherited_curve_cusps_only`.
        assert!(!inherited_curve_cusps_only(&detail(spline), &[Ok(report(spline))]));

        // Operand check failure -> strictly refused.
        assert!(!inherited_curve_cusps_only(&detail(cusp14), &[Ok(report(cusp14)), Err(solidcraft_smlib::Error::Argument)]));
    }

    #[test]
    fn inherited_untouched_curve_cusps_requires_clean_local_check_on_modified_entities() {
        use solidcore_record::Vec3;
        let report = |text: &str| solidcraft_smlib::CheckReport { failures: text.lines().count(), text: text.to_string() };
        let detail = |text: &str| format!("{} failed tests:\n{text}", text.lines().count());
        let cusp14 = "SmBSplineCurve::Test #14 Bad CurveCusp: 3D BSplineCurve Warning: Extremely small radius of curvature (radius= 1e-09) [owner SmBSplineCurve]";

        // Clean boolean of two valid boxes: history marks the modified faces/edges and
        // `failing_check_local` passes with 0 failures on all modified entities.
        let a = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(20.0, 20.0, 20.0)).unwrap();
        let b = crate::box_solid(Vec3::new(15.0, 5.0, 5.0), Vec3::new(30.0, 15.0, 15.0)).unwrap();
        let joined = crate::boolean(&a, &b, crate::BoolOp::Union).unwrap().unwrap();
        assert!(
            inherited_untouched_curve_cusps(&joined, &detail(cusp14), &[Ok(report(cusp14)), Ok(report(""))]),
            "untouched pre-existing cusp with clean modified faces/edges must be accepted"
        );
        // Without history, locality cannot be proven -> refused.
        let no_hist = joined.clone().without_history();
        assert!(
            !inherited_untouched_curve_cusps(&no_hist, &detail(cusp14), &[Ok(report(cusp14)), Ok(report(""))]),
            "without exact history, inherited cusp must not be waived blindly"
        );
        // If a NEW cusp was introduced (operand had 0 cusps) -> refused even with clean history.
        assert!(
            !inherited_untouched_curve_cusps(&joined, &detail(cusp14), &[Ok(report("")), Ok(report(""))]),
            "new cusp not present on operands must be refused"
        );
    }

    /// A box whose edge along x runs on a B-spline that stops at its middle (a double interior
    /// knot with three equal control points there: zero speed, SMLib's warnings `#6 Bad SpeedPt`
    /// and `#15 Bad Repeated CPts`), its shape still the straight edge, as an imported part's
    /// curves come (solidcore#3653).
    fn box_with_a_slow_edge() -> Body {
        use solidcore_record::Vec3;
        let rec = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap().record().clone();
        let along_x = line_where(&rec, |a, b| (a[0] - b[0]).abs() > 5.0);
        Body::from_record(slowed(rec, along_x)).unwrap()
    }

    /// The first straight edge of `rec` whose ends `is` takes.
    fn line_where(rec: &solidcore_record::brep::Brep, is: impl Fn([f64; 3], [f64; 3]) -> bool) -> usize {
        use solidcore_record::brep::Curve;
        rec.edges.iter().position(|e| matches!(e.curve, Curve::Line { start, end } if is(start, end))).expect("such an edge")
    }

    /// `rec` with the straight edge `ei` between flat faces, and its trims, drawn as splines that
    /// stop at their middle.
    fn slowed(mut rec: solidcore_record::brep::Brep, ei: usize) -> solidcore_record::brep::Brep {
        use solidcore_record::brep::{Curve, Curve2, Loop, Surface};
        let (Curve::Line { start: a, end: b }, [t0, t1]) = (rec.edges[ei].curve.clone(), rec.edges[ei].interval) else { panic!("a line") };
        let at = |s: f64| [a[0] + s * (b[0] - a[0]), a[1] + s * (b[1] - a[1]), a[2] + s * (b[2] - a[2])];
        let tm = 0.5 * (t0 + t1);
        rec.edges[ei].curve =
            Curve::Spline { knots: vec![t0, t0, t0, tm, tm, t1, t1, t1], points: vec![at(0.0), at(0.5), at(0.5), at(0.5), at(1.0)] };
        for face in &mut rec.faces {
            let Surface::Plane { origin, u_axis, v_axis } = face.surface else { continue };
            let uv = |p: [f64; 3]| {
                let d = [p[0] - origin[0], p[1] - origin[1], p[2] - origin[2]];
                [d[0] * u_axis[0] + d[1] * u_axis[1] + d[2] * u_axis[2], d[0] * v_axis[0] + d[1] * v_axis[1] + d[2] * v_axis[2]]
            };
            for l in &mut face.loops {
                let Loop::Edges { edges } = l else { continue };
                for oe in edges.iter_mut().filter(|oe| oe.edge as usize == ei) {
                    oe.pcurve = Curve2::Spline {
                        knots: vec![t0, t0, t0, tm, tm, t1, t1, t1],
                        points: vec![uv(at(0.0)), uv(at(0.5)), uv(at(0.5)), uv(at(0.5)), uv(at(1.0))],
                    }
                    .into();
                }
            }
        }
        rec
    }

    /// solidcore#3653: a part that comes in failing only SMLib's warning-level curve tests can be
    /// cut where those curves are not: the cut's result keeps the warnings on the edge it never
    /// touched and is taken, under each mode that checks. A warning no operand had is the step's
    /// own and still refuses, so a valid part's refusals are unchanged (an operand that passes the
    /// check has no warnings to carry).
    #[test]
    fn a_part_failing_only_curve_warnings_can_be_cut_away_from_them() {
        use solidcore_record::Vec3;
        let part = box_with_a_slow_edge();
        let check = failing_check(&part).unwrap().into_failure().expect("the slow edge fails SMLib's check");
        assert!(check.tests.iter().all(|t| matches_named_test(&t.name, WARNING_TESTS)), "only warnings: {check}");
        assert!(check.tests.iter().any(|t| t.name.contains("SpeedPt")), "{check}");
        // The slow edge runs along x at one of the box's y/z extremes: cut the opposite corner.
        let slow = part.record().edges.iter().find(|e| matches!(e.curve, solidcore_record::brep::Curve::Spline { .. })).unwrap();
        let p = part.record().vertices[slow.vertices[0] as usize].point;
        let far = |c: f64| if c < 5.0 { 7.0 } else { -1.0 };
        let tool_min = Vec3::new(3.0, far(p[1]), far(p[2]));
        let tool = crate::box_solid(tool_min, tool_min + Vec3::new(4.0, 4.0, 4.0)).unwrap();
        for mode in [Validation::EachFeature, Validation::EachStep] {
            let (cut, deferred) = validating(mode, || crate::boolean(&part, &tool, crate::BoolOp::Cut));
            let cut = cut.unwrap_or_else(|e| panic!("{mode:?}: {e}")).expect("a body");
            if deferred {
                check_kept(&cut).unwrap_or_else(|e| panic!("{mode:?}: {e}"));
            }
            let kept = failing_check(&cut).unwrap().into_failure().expect("the untouched slow edge still warns");
            assert!(kept.tests.iter().all(|t| matches_named_test(&t.name, WARNING_TESTS)), "{kept}");
        }
        // A warning the operands never had is the step's own: not waived.
        let report = |text: &str| solidcraft_smlib::CheckReport { failures: text.lines().count(), text: text.to_string() };
        let speed = "SmBSplineCurve::Test #6 Bad SpeedPt: 3D BSplineCurve Warning: zero-length derivative at interior multiple knot (offset=     0, tolerance= 1e-12) [owner SmBSplineCurve]";
        let detail = format!("1 failed tests:\n{speed}");
        assert!(!inherited_warnings_only(&detail, &[Ok(report("")), Ok(report(""))]), "operands that pass the check");
        assert!(inherited_warnings_only(&detail, &[Ok(report(speed)), Ok(report(""))]));
        assert!(!inherited_warnings_only(&detail, &[Ok(report(speed)), Err(solidcraft_smlib::Error::Argument)]), "an operand not checked");
        let kink = "SmBSplineCurve::Test #9 Bad CurveCusp: 2D BSplineCurve ERROR: Curve kinks back on itself at interior knot [owner SmBSplineCurve]";
        assert!(!inherited_warnings_only(&format!("1 failed tests:\n{kink}"), &[Ok(report(kink))]), "a curve that kinks back is no warning");
        // Without the result's history nothing is waived.
        let cut = crate::boolean(&part, &tool, crate::BoolOp::Cut).unwrap().unwrap();
        let checks = [part.smlib().unwrap().check(CheckLevel::All), tool.smlib().unwrap().check(CheckLevel::All)];
        let detail = cut.smlib().unwrap().check(CheckLevel::All).unwrap().text;
        assert!(accepts_inherited(Some(&cut), &detail, &checks, &[&part, &tool]));
        assert!(!accepts_inherited(Some(&cut.clone().without_history()), &detail, &checks, &[&part, &tool]));
        assert!(!accepts_inherited(None, &detail, &checks, &[&part, &tool]));
    }

    /// A 10 mm box whose face at x = 0 is a bicubic surface. It is that square, and it runs one way
    /// all through (its rows' ends are evenly spaced, and the row points between them, at 0, 6, 4
    /// and 10, give a speed of at least 6 (1 - t)² - 4 t (1 - t) + 6 t² > 0), but those points
    /// step back, which is all SMLib's fold test reads. As a file's part can come.
    fn box_with_a_face_whose_points_step_back() -> Body {
        use solidcore_record::Vec3;
        use solidcore_record::brep::{Curve2, Loop, Surface};
        let mut rec = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap().record().clone();
        let ends = |e: u32| rec.edges[e as usize].vertices.map(|v| rec.vertices[v as usize].point);
        let of_face = |f: &solidcore_record::brep::Face| -> Vec<u32> {
            f.loops.iter().flat_map(|l| if let Loop::Edges { edges } = l { edges.iter().map(|e| e.edge).collect() } else { Vec::new() }).collect()
        };
        let at = rec.faces.iter().position(|f| of_face(f).iter().all(|e| ends(*e).iter().all(|p| p[0].abs() < 1e-9))).expect("the face at x = 0");
        let Surface::Plane { origin, u_axis, v_axis } = rec.faces[at].surface else { panic!("a flat face") };
        let uv = |p: [f64; 3]| {
            let d = [p[0] - origin[0], p[1] - origin[1], p[2] - origin[2]];
            [d[0] * u_axis[0] + d[1] * u_axis[1] + d[2] * u_axis[2], d[0] * v_axis[0] + d[1] * v_axis[1] + d[2] * v_axis[2]]
        };
        let corners: Vec<[f64; 2]> = of_face(&rec.faces[at]).iter().flat_map(|e| ends(*e)).map(uv).collect();
        let low = |i: usize| corners.iter().map(|c| c[i]).fold(f64::INFINITY, f64::min);
        let (u0, v0) = (low(0), low(1));
        let third = 10.0 / 3.0;
        let along = |row: usize| if row == 1 || row == 2 { [0.0, 6.0, 4.0, 10.0] } else { [0.0, third, 2.0 * third, 10.0] };
        let point = |i: usize, j: usize| -> [f64; 3] {
            let (u, v) = (u0 + along(j)[i], v0 + third * j as f64);
            std::array::from_fn(|k| origin[k] + u * u_axis[k] + v * v_axis[k])
        };
        let knots = |from: f64| [[from; 4], [from + 10.0; 4]].concat();
        let trims: std::collections::HashMap<u32, ([f64; 2], Vec<[f64; 2]>)> =
            of_face(&rec.faces[at]).iter().map(|e| (*e, (rec.edges[*e as usize].interval, ends(*e).map(uv).to_vec()))).collect();
        rec.faces[at].surface =
            Surface::Spline { u_knots: knots(u0), v_knots: knots(v0), points: (0..4).map(|i| (0..4).map(|j| point(i, j)).collect()).collect() };
        for l in &mut rec.faces[at].loops {
            let Loop::Edges { edges } = l else { continue };
            for oe in edges {
                let ([t0, t1], points) = trims[&oe.edge].clone();
                oe.pcurve = Curve2::Spline { knots: vec![t0, t0, t1, t1], points }.into();
            }
        }
        Body::from_record(rec).unwrap()
    }

    /// A part that comes in with a surface whose control points step back is cut
    /// where that surface is not, under each mode that checks, and the cut takes away what the tool
    /// overlaps: a corner of 3 mm, 1000 - 27 mm³. A cut through that face is still refused, and so
    /// is a cut with such a body as the tool.
    #[test]
    fn a_part_that_came_in_with_a_fold_can_be_cut_away_from_it() {
        use solidcore_record::Vec3;
        let part = box_with_a_face_whose_points_step_back();
        let came = failing_check(&part).unwrap().into_failure().expect("the points that step back fail SMLib's check");
        assert!(came.tests.iter().all(|t| matches_named_test(&t.name, &[FOLD_TEST])), "only the fold: {came}");
        let cut = |part: &Body, tool: &Body, mode: Validation| -> Result<Body> {
            let (cut, deferred) = validating(mode, || crate::boolean(part, tool, crate::BoolOp::Cut));
            let cut = cut?.expect("a body");
            if deferred {
                check_kept(&cut)?;
            }
            Ok(cut)
        };
        let cube = |min: Vec3, side: f64| crate::box_solid(min, min + Vec3::new(side, side, side)).unwrap();
        for mode in [Validation::EachFeature, Validation::EachStep] {
            let away = cut(&part, &cube(Vec3::new(7.0, 7.0, 7.0), 5.0), mode).unwrap_or_else(|e| panic!("{mode:?}: {e}"));
            let volume = crate::measure(&away).unwrap().volume;
            assert!((volume - 973.0).abs() < 1e-6, "{mode:?}: {volume}");
            let kept = failing_check(&away).unwrap().into_failure().expect("the face is as it came");
            assert!(kept.tests.iter().all(|t| matches_named_test(&t.name, &[FOLD_TEST])), "{kept}");
            // a second cut takes the first one's result as it is
            let again = cut(&away, &cube(Vec3::new(7.0, -2.0, -2.0), 5.0), mode).unwrap_or_else(|e| panic!("{mode:?}, again: {e}"));
            let volume = crate::measure(&again).unwrap().volume;
            assert!((volume - 946.0).abs() < 1e-6, "{mode:?}, again: {volume}");
            for (part, tool, what) in [
                (&part, &cube(Vec3::new(-2.0, 3.0, 3.0), 4.0), "through the face"),
                (&cube(Vec3::new(-5.0, -5.0, -5.0), 20.0), &part, "with the body as the tool"),
            ] {
                let refused = cut(part, tool, mode).map(|_| ()).expect_err(what).to_string();
                assert!(refused.contains("NonMonotonic"), "{mode:?}, {what}: {refused}");
            }
        }
        // More folds than the part came in with, another fault beside it, a tool that fails its
        // check, and a result without its history are each refused.
        let report = |text: &str| solidcraft_smlib::CheckReport { failures: text.lines().count(), text: text.to_string() };
        let detail = |text: &str| format!("{} failed tests:\n{text}", text.lines().count());
        let fold = "SmBSplineSurface::Test #5 Bad NonMonotonic CPts: SmBSplineSurface Control Net doubles back on itself probably making a self intersecting surface [owner SmBSplineSurface]";
        let edge = "SmEdge::Test #7 Bad Edge Length: less than edge tolerance (offset=0, tolerance=1e-6) [owner SmEdge]";
        let made = crate::boolean(&part, &cube(Vec3::new(7.0, 7.0, 7.0), 5.0), crate::BoolOp::Cut).unwrap().unwrap();
        let takes =
            |body: &Body, says: &str, part: &str, tool: &str| cut_keeps_untouched_fold(body, &detail(says), &[Ok(report(part)), Ok(report(tool))]);
        assert!(takes(&made, fold, fold, ""));
        assert!(!takes(&made, &format!("{fold}\n{fold}"), fold, ""), "one fold more");
        assert!(!takes(&made, &format!("{fold}\n{edge}"), &format!("{fold}\n{edge}"), ""), "another fault");
        assert!(!takes(&made, fold, "", fold), "the tool's fold");
        assert!(!takes(&made, fold, fold, fold), "both fold");
        assert!(!takes(&made.clone().without_history(), fold, fold, ""), "no history");
    }

    /// A 40 x 20 x 5 mm plate with a slot 1 µm wide and 4 mm deep in its side at x = 0, from
    /// `z.0` to `z.1`, whose edges carry a tolerance wider than the slot: the two walls' edges read
    /// as one on the faces they meet (`SmFace` tests 33 and 34), as a file's part with loose edges
    /// comes in.
    fn plate_with_a_slot_narrower_than_its_edges(z: (f64, f64)) -> Body {
        use solidcore_record::Vec3;
        let plate = crate::box_solid(Vec3::ZERO, Vec3::new(40.0, 20.0, 5.0)).unwrap();
        slotted_with_loose_edges(&plate, z)
    }

    /// `plate`, from x = 0 and z = 0 to 5 mm, with that slot in it.
    fn slotted_with_loose_edges(plate: &Body, z: (f64, f64)) -> Body {
        use solidcore_record::Vec3;
        let slot = crate::box_solid(Vec3::new(-1.0, 10.0, z.0), Vec3::new(4.0, 10.001, z.1)).unwrap();
        Body::from_record(loosened(crate::boolean(plate, &slot, crate::BoolOp::Cut).unwrap().unwrap().record().clone())).unwrap()
    }

    /// `rec` with the tolerance of the slot's edges wider than the slot.
    fn loosened(mut rec: solidcore_record::brep::Brep) -> solidcore_record::brep::Brep {
        let at = |v: u32| rec.vertices[v as usize].point;
        let wall = |p: [f64; 3]| p[0] < 4.0 + 1e-6 && (p[1] - 10.0005).abs() < 1e-3;
        let loose: Vec<usize> = (0..rec.edges.len()).filter(|e| rec.edges[*e].vertices.iter().all(|v| wall(at(*v)))).collect();
        assert!(!loose.is_empty());
        for e in loose {
            rec.edges[e].tolerance = 2e-3;
            for v in rec.edges[e].vertices {
                rec.vertices[v as usize].tolerance = 2e-3;
            }
        }
        rec
    }

    /// The plate with the slot, and with a pocket 4 mm deep in the same side whose edges have the
    /// two other kinds of fault a file's part comes in with: one edge 2.5 µm off its faces, it and
    /// its corners held as loosely as `loose`, and one that stops at its middle.
    fn plate_with_three_kinds_of_fault(loose: f64) -> Body {
        use solidcore_record::{Vec3, brep::Curve};
        let part = plate_with_a_slot_narrower_than_its_edges((1.0, 4.0));
        let pocket = crate::box_solid(Vec3::new(-1.0, 3.0, 1.0), Vec3::new(4.0, 7.0, 4.0)).unwrap();
        let (made, _) = validating(Validation::Off, || crate::boolean(&part, &pocket, crate::BoolOp::Cut));
        let mut rec = made.unwrap().unwrap().record().clone();
        let deep = |y: f64| move |a: [f64; 3], b: [f64; 3]| [a, b].iter().all(|p| (p[0] - 4.0).abs() < 1e-6 && (p[1] - y).abs() < 1e-6);
        let off = line_where(&rec, deep(3.0));
        let (Curve::Line { start, end }, [t0, t1]) = (rec.edges[off].curve.clone(), rec.edges[off].interval) else { panic!("a line") };
        // (twice the 2.5 µm: a parabola passes half way to its middle control point)
        let middle = [0, 1, 2].map(|i| 0.5 * (start[i] + end[i]) + if i < 2 { 5e-3 / 2f64.sqrt() } else { 0.0 });
        rec.edges[off].curve = Curve::Spline { knots: vec![t0, t0, t0, t1, t1, t1], points: vec![start, middle, end] };
        rec.edges[off].tolerance = loose;
        for v in rec.edges[off].vertices {
            rec.vertices[v as usize].tolerance = loose;
        }
        let slow = line_where(&rec, deep(7.0));
        Body::from_record(slowed(rec, slow)).unwrap()
    }

    /// A part with all the kinds of fault a file's part comes in with, two that end the check
    /// early among them, is cut, joined and split away from them, and says what it left. A step
    /// that trims a face with the faults, or passes nearer than they are loose, is refused.
    #[test]
    fn a_part_with_three_kinds_of_fault_is_cut_joined_and_split_away_from_them() {
        use crate::BoolOp::{Cut, Union};
        use solidcore_record::Vec3;
        let post = |x: f64, y: f64| crate::cylinder(Vec3::new(x, y, 2.0), Vec3::Z, 3.0, 8.0).unwrap();
        let notch = crate::box_solid(Vec3::new(-1.0, 14.0, 1.0), Vec3::new(2.0, 16.0, 4.0)).unwrap();
        let across = solidcore_record::Plane { origin: Vec3::new(25.0, 0.0, 0.0), x: Vec3::Y, y: Vec3::Z };
        let area = std::f64::consts::PI * 9.0;
        // (with 0.03 the widths of an edge and its two corners end the check: the others are behind them)
        for (loose, widths) in [(6e-3, 0), (0.03, 3)] {
            let part = plate_with_three_kinds_of_fault(loose);
            let first = full_check(&part).text;
            assert_eq!(first.lines().filter(|l| test_name(l).is_some_and(is_width)).count(), widths, "{first}");
            let all = if widths > 0 { check_past_widths(&part).unwrap().to_string() } else { first };
            for test in ["SmFace::Test #34 ", "SmBSplineCurve::Test #12 ", "SmEdgeuse::Test #11 "] {
                assert!(all.contains(test), "{loose}: {test} in {all}");
            }
            let whole = crate::measure(&part).unwrap().volume;
            for mode in [Validation::EachFeature, Validation::EachStep] {
                for (op, change) in [(Cut, -3.0 * area), (Union, 5.0 * area)] {
                    let made = made_and_kept(mode, &part, &post(30.0, 10.0), op).unwrap_or_else(|e| panic!("{loose} {mode:?} {op:?}: {e}"));
                    let volume = crate::measure(&made).unwrap().volume;
                    assert!((volume - whole - change).abs() < 1e-6, "{loose} {mode:?} {op:?}: {volume} from {whole}");
                    assert!(left_alone_note(&made).is_some_and(|n| n.contains("away from this step")), "{loose} {mode:?} {op:?}");
                    let e = made_and_kept(mode, &part, &notch, op).map(|_| ()).unwrap_err().to_string();
                    assert!(e.contains("SMLib's check refuses the result"), "{loose} {mode:?} {op:?}: {e}");
                }
                let (pieces, deferred) = validating(mode, || crate::split_body(&part, &crate::SplitTool::Plane(across)));
                let pieces = pieces.unwrap_or_else(|e| panic!("{loose} {mode:?}: {e}"));
                if deferred {
                    pieces.iter().for_each(|p| check_kept(p).unwrap());
                }
                let volumes: Vec<f64> = pieces.iter().map(|p| crate::measure(p).unwrap().volume).collect();
                assert_eq!(volumes.len(), 2, "{loose} {mode:?}");
                assert!((volumes.iter().sum::<f64>() - whole).abs() < 1e-6, "{loose} {mode:?}: {volumes:?} of {whole}");
                assert!(volumes.iter().any(|v| (v - 1500.0).abs() < 1e-6), "{loose} {mode:?}: {volumes:?}");
            }
        }
    }

    /// Faults a step makes in a part with too wide edges and corners are not hidden behind these:
    /// a result with one more fault than the part, or a corner that moved, is not taken.
    #[test]
    fn a_fault_behind_too_wide_edges_and_corners_is_not_taken_for_the_parts_own() {
        use solidcore_record::Vec3;
        let part = plate_with_three_kinds_of_fault(0.05);
        let post = crate::cylinder(Vec3::new(30.0, 10.0, 2.0), Vec3::Z, 3.0, 8.0).unwrap();
        let op = crate::BoolOp::Cut;
        let made = validating(Validation::Off, || crate::boolean(&part, &post, op)).0.unwrap().unwrap();
        assert!(taken_as(op, &made, &part, &post));
        let changed = |change: &dyn Fn(&mut solidcore_record::brep::Brep)| {
            let mut rec = made.record().clone();
            change(&mut rec);
            Body::from_record(rec).unwrap().with_history(made.history().unwrap().clone(), &[&part, &post]).unwrap()
        };
        assert!(taken_as(op, &changed(&|_| ()), &part, &post), "as it was made");
        // An edge of the plate's far side, away from every fault, gets a fault of its own.
        let slow = changed(&|rec| {
            let far = line_where(rec, |a, b| [a, b].iter().all(|p| p[0] > 39.0 && p[1] < 1.0));
            *rec = slowed(rec.clone(), far);
        });
        assert!(!taken_as(op, &slow, &part, &post), "a fault more");
        // The cut holds the two corners closer than the file did. As wide as the file's again, the
        // result fails there as the part did, which is still the part's fault; wider, it is not.
        let corners = |held: f64| {
            changed(&|rec| {
                let wide = rec.vertices.iter_mut().filter(|v| v.tolerance > 4e-3);
                assert_eq!(wide.map(|v| v.tolerance = held).count(), 2);
            })
        };
        let as_wide = corners(0.05);
        assert!(full_check(&as_wide).text.lines().any(|l| test_name(l).is_some_and(is_width)));
        assert!(taken_as(op, &as_wide, &part, &post), "corners as wide as the part's");
        assert!(left_alone_note(&as_wide).is_some_and(|n| n.contains("away from this step")));
        assert!(!taken_as(op, &corners(0.06), &part, &post), "corners held wider");
    }

    /// `op` of `part` and `tool` made and kept under `mode`.
    fn made_and_kept(mode: Validation, part: &Body, tool: &Body, op: crate::BoolOp) -> Result<Body> {
        let (made, deferred) = validating(mode, || crate::boolean(part, tool, op));
        let made = made?.expect("a body");
        if deferred {
            check_kept(&made)?;
        }
        Ok(made)
    }

    /// A refused step checks each body it was made of at most once: what the check of an imported
    /// part found is taken, and one made for the refusal is kept with the body, whose own form in
    /// SMLib the step used. On a part of many faces one check takes seconds.
    #[test]
    fn a_refused_step_keeps_the_checks_it_made_of_its_bodies() {
        use solidcore_record::Vec3;
        let part = plate_with_a_slot_narrower_than_its_edges((1.0, 4.0));
        let notch = crate::box_solid(Vec3::new(-1.0, 14.0, 1.0), Vec3::new(2.0, 16.0, 4.0)).unwrap();
        let notch = Body::from_record(notch.record().clone()).unwrap();
        for b in [&part, &notch] {
            b.smlib().unwrap();
            assert!(known_now(b).is_none());
        }
        let refused = validating(Validation::EachStep, || crate::boolean(&part, &notch, crate::BoolOp::Cut)).0;
        assert!(refused.map(|_| ()).unwrap_err().to_string().contains("SMLib's check refuses the result"));
        assert!(known_now(&part).is_some_and(|k| !k.text.is_empty()), "the part's check");
        assert!(known_now(&notch).is_some_and(|k| k.text.is_empty()), "the tool's check");
    }

    /// #17689: a part that comes in with faces SMLib's check refuses is cut and joined where those
    /// faces are not, under each mode that checks, with the volume the tool overlaps or adds.
    #[test]
    fn a_part_that_came_in_with_coincident_edges_is_cut_and_joined_away_from_them() {
        use solidcore_record::Vec3;
        let part = plate_with_a_slot_narrower_than_its_edges((1.0, 4.0));
        let came = failing_check(&part).unwrap().into_failure().expect("the slot fails SMLib's check");
        assert!(came.tests.iter().any(|t| matches_named_test(&t.name, COINCIDENT_EDGE_TESTS)), "{came}");
        let whole = crate::measure(&part).unwrap().volume;
        let post = crate::cylinder(Vec3::new(30.0, 10.0, 2.0), Vec3::Z, 3.0, 8.0).unwrap();
        let area = std::f64::consts::PI * 9.0;
        for mode in [Validation::EachFeature, Validation::EachStep] {
            for (op, change) in [(crate::BoolOp::Cut, -3.0 * area), (crate::BoolOp::Union, 5.0 * area)] {
                let made = made_and_kept(mode, &part, &post, op).unwrap_or_else(|e| panic!("{mode:?} {op:?}: {e}"));
                let volume = crate::measure(&made).unwrap().volume;
                assert!((volume - whole - change).abs() < 1e-6, "{mode:?} {op:?}: {volume} from {whole}");
            }
        }
    }

    /// The faults a part came in with are still refused where the step meets the faces that hold
    /// them: a slot through the plate leaves its coincident edges on the top face a post trims,
    /// and a tool that passes beside a slot's mouth trims the side face that holds it.
    #[test]
    fn a_step_that_trims_a_face_with_coincident_edges_is_still_refused() {
        use solidcore_record::Vec3;
        let through = plate_with_a_slot_narrower_than_its_edges((-1.0, 6.0));
        let post = crate::cylinder(Vec3::new(30.0, 10.0, 2.0), Vec3::Z, 3.0, 8.0).unwrap();
        let blind = plate_with_a_slot_narrower_than_its_edges((1.0, 4.0));
        let notch = crate::box_solid(Vec3::new(-1.0, 14.0, 1.0), Vec3::new(2.0, 16.0, 4.0)).unwrap();
        for mode in [Validation::EachFeature, Validation::EachStep] {
            for (part, tool) in [(&through, &post), (&blind, &notch)] {
                for op in [crate::BoolOp::Cut, crate::BoolOp::Union] {
                    let e = made_and_kept(mode, part, tool, op).map(|_| ()).unwrap_err().to_string();
                    assert!(e.contains("SMLib's check refuses the result"), "{mode:?} {op:?}: {e}");
                }
            }
        }
    }

    /// A plane splits such a part away from its faults into pieces that sum to it, and is refused
    /// where it crosses a face that holds them.
    #[test]
    fn a_part_with_coincident_edges_splits_by_a_plane_away_from_them() {
        use solidcore_record::Vec3;
        let part = plate_with_a_slot_narrower_than_its_edges((1.0, 4.0));
        let whole = crate::measure(&part).unwrap().volume;
        let split = |mode, plane| {
            let (made, deferred) = validating(mode, || crate::split_body(&part, &crate::SplitTool::Plane(plane)));
            made.and_then(|pieces| {
                if deferred {
                    pieces.iter().try_for_each(check_kept)?;
                }
                Ok(pieces)
            })
        };
        let across = solidcore_record::Plane { origin: Vec3::new(25.0, 0.0, 0.0), x: Vec3::Y, y: Vec3::Z };
        let along = solidcore_record::Plane { origin: Vec3::new(0.0, 15.0, 0.0), x: Vec3::Z, y: Vec3::X };
        for mode in [Validation::EachFeature, Validation::EachStep] {
            let pieces = split(mode, across).unwrap_or_else(|e| panic!("{mode:?}: {e}"));
            let mut volumes: Vec<f64> = pieces.iter().map(|p| crate::measure(p).unwrap().volume).collect();
            volumes.sort_by(f64::total_cmp);
            assert_eq!(volumes.len(), 2, "{mode:?}");
            assert!((volumes[0] - 1500.0).abs() < 1e-6 && (volumes.iter().sum::<f64>() - whole).abs() < 1e-6, "{mode:?}: {volumes:?} of {whole}");
            let e = split(mode, along).map(|_| ()).unwrap_err().to_string();
            assert!(e.contains("SMLib's check"), "{mode:?}: {e}");
        }
    }

    /// An intersection keeps a part's own faults where they lie well inside the other body, and is
    /// refused where the other body's faces meet the faces that hold them. One that is not the
    /// intersection asked for is not taken.
    #[test]
    fn an_intersection_keeps_the_faults_well_inside_the_other_body() {
        use crate::BoolOp::{Cut, Intersect, Union};
        use solidcore_record::Vec3;
        let part = plate_with_a_slot_narrower_than_its_edges((1.0, 4.0));
        let whole = crate::measure(&part).unwrap().volume;
        let block = |x: f64, y: f64| crate::box_solid(Vec3::new(-5.0, -5.0, -5.0), Vec3::new(x, y, 15.0)).unwrap();
        for mode in [Validation::EachFeature, Validation::EachStep] {
            let kept = made_and_kept(mode, &part, &block(25.0, 30.0), Intersect).unwrap_or_else(|e| panic!("{mode:?}: {e}"));
            assert!(left_alone_note(&kept).is_some(), "{mode:?}");
            let volume = crate::measure(&kept).unwrap().volume;
            assert!((volume - (whole - 1500.0)).abs() < 1e-6, "{mode:?}: {volume} from {whole}");
            let e = made_and_kept(mode, &part, &block(25.0, 15.0), Intersect).map(|_| ()).unwrap_err().to_string();
            assert!(e.contains("SMLib's check refuses the result"), "{mode:?}: {e}");
        }
        let tool = block(25.0, 30.0);
        let made = |op| validating(Validation::Off, || crate::boolean(&part, &tool, op)).0.unwrap().unwrap();
        assert!(taken_as(Intersect, &made(Intersect), &part, &tool));
        assert!(!taken_as(Intersect, &made(Union), &part, &tool));
        assert!(!taken_as(Cut, &made(Intersect), &part, &tool));
        let dropped = crate::boolean_record::operand(&part, 0, &crate::record::counts(&[&part, &tool]));
        assert!(!taken_as(Intersect, &dropped, &part, &tool));
    }

    /// Two tubes mitred meet along an ellipse whose crease turns over. solidcore cuts no edge of a
    /// body its own check refuses, so on a tube with faults the ellipse stays whole; the join is
    /// kept and says which faults it left, as any other does.
    #[test]
    fn a_mitred_join_says_which_faults_it_left_away_from_the_mitre() {
        use solidcore_record::Vec3;
        let off = |a: &Body, b: &Body, op| validating(Validation::Off, || crate::boolean(a, b, op)).0.unwrap().unwrap();
        // The two tubes (radius 40) cut by all that is past their mitre, x + z = 80.
        let upright = crate::cylinder(Vec3::ZERO, Vec3::Z, 40.0, 120.0).unwrap();
        let level = crate::cylinder(Vec3::new(80.0, 0.0, 80.0), -Vec3::X, 40.0, 120.0).unwrap();
        let beyond = crate::tests::beyond_the_mitre();
        let slot = crate::box_solid(Vec3::new(1.0, 10.0, -1.0), Vec3::new(4.0, 10.001, 4.0)).unwrap();
        let low = off(&off(&upright, &beyond, crate::BoolOp::Cut), &slot, crate::BoolOp::Cut);
        let low = Body::from_record(loosened(low.record().clone())).unwrap();
        let high = off(&level, &beyond, crate::BoolOp::Intersect);
        assert!(failing_check(&low).unwrap().into_failure().is_some(), "the slot fails SMLib's check");
        let volume = |b: &Body| crate::measure(b).unwrap().volume;
        let want = volume(&low) + volume(&high);
        for mode in [Validation::EachFeature, Validation::EachStep] {
            let joined = made_and_kept(mode, &low, &high, crate::BoolOp::Union).unwrap_or_else(|e| panic!("{mode:?}: {e}"));
            assert!(!crate::blend::crease_candidates(&joined).is_empty(), "{mode:?}: the mitre's crease can turn over");
            assert!(left_alone_note(&joined).is_some(), "{mode:?}");
            assert!((volume(&joined) - want).abs() < want * 1e-7, "{mode:?}: {}, not {want}", volume(&joined));
        }
    }

    /// A fault that a step before this one made, and that no check has judged, is not one the part
    /// came in with: a cut that leaves its own coincident edges is refused at the feature's end,
    /// whatever cuts follow it away from them.
    #[test]
    fn a_fault_an_earlier_unchecked_cut_made_is_not_taken_for_the_parts_own() {
        use solidcore_record::Vec3;
        let plate = crate::box_solid(Vec3::ZERO, Vec3::new(40.0, 20.0, 5.0)).unwrap();
        let slot = crate::box_solid(Vec3::new(-1.0, 10.0, 1.0), Vec3::new(4.0, 10.001, 4.0)).unwrap();
        let post = crate::cylinder(Vec3::new(30.0, 10.0, -1.0), Vec3::Z, 3.0, 8.0).unwrap();
        let (made, _) = validating(Validation::EachFeature, || {
            let cut = crate::boolean(&plate, &slot, crate::BoolOp::Cut).unwrap().unwrap();
            // The cut as if the kernel had left its edges loose: a fault of its own making.
            let loose = Body::from_record(loosened(cut.record().clone())).unwrap();
            let cut = Body { unchecked: cut.unchecked.clone(), history: cut.history.clone(), ..loose };
            assert!(unjudged(&cut).is_some(), "the cut's check is still to come");
            crate::boolean(&cut, &post, crate::BoolOp::Cut).unwrap().unwrap()
        });
        let e = check_kept(&made).unwrap_err().to_string();
        assert!(e.contains("SMLib's check refuses the result"), "{e}");
        assert!(left_alone_note(&made).is_none());
    }

    /// Several tools in one feature, one after another, on a part with its own faults: each is
    /// taken, and the result says once what was left alone.
    #[test]
    fn several_cuts_in_one_feature_leave_the_parts_own_faults_alone() {
        use solidcore_record::Vec3;
        let part = plate_with_a_slot_narrower_than_its_edges((1.0, 4.0));
        let whole = crate::measure(&part).unwrap().volume;
        let (made, _) = validating(Validation::EachFeature, || {
            [15.0, 22.0, 29.0, 36.0].iter().fold(part.clone(), |body, x| {
                let bore = crate::cylinder(Vec3::new(*x, 10.0, -1.0), Vec3::Z, 2.0, 8.0).unwrap();
                crate::boolean(&body, &bore, crate::BoolOp::Cut).unwrap().unwrap()
            })
        });
        check_kept(&made).unwrap();
        let note = left_alone_note(&made).expect("the faults left alone are told");
        assert!(note.contains("away from this step") && note.contains(" near ("), "{note}");
        let volume = crate::measure(&made).unwrap().volume;
        assert!((whole - volume - 4.0 * std::f64::consts::PI * 4.0 * 5.0).abs() < 1e-6, "{volume} from {whole}");
    }

    /// A cut that parts such a plate leaves two pieces, each kept, the one with the faults saying
    /// so, and that one is cut again in the same feature. A piece a cut made faulty is refused.
    #[test]
    fn the_pieces_of_a_part_with_coincident_edges_are_judged_as_the_part_is() {
        use solidcore_record::Vec3;
        let part = plate_with_a_slot_narrower_than_its_edges((1.0, 4.0));
        let whole = crate::measure(&part).unwrap().volume;
        let block = |x: f64, y: f64, l: f64| crate::box_solid(Vec3::new(x, y, -1.0), Vec3::new(x + l, y + 30.0, 6.0)).unwrap();
        let cut = |body: &Body, tool: &Body| crate::boolean(body, tool, crate::BoolOp::Cut).unwrap().unwrap();
        for mode in [Validation::EachFeature, Validation::EachStep] {
            let ((pieces, again), _) = validating(mode, || {
                let pieces = cut(&part, &block(20.0, -5.0, 5.0)).lumps().unwrap();
                let slotted = pieces.iter().find(|p| p.exact_bounds().unwrap().min.x < 1.0).unwrap();
                let again = cut(slotted, &block(15.0, -5.0, 2.0)).lumps().unwrap();
                (pieces, again)
            });
            for (pieces, volume) in [(&pieces, whole - 500.0), (&again, whole - 500.0 - 1500.0 - 200.0)] {
                assert_eq!(pieces.len(), 2, "{mode:?}");
                pieces.iter().for_each(|p| check_kept(p).unwrap());
                assert_eq!(pieces.iter().filter(|p| left_alone_note(p).is_some()).count(), 1, "{mode:?}");
                let sum: f64 = pieces.iter().map(|p| crate::measure(p).unwrap().volume).sum();
                assert!((sum - volume).abs() < 1e-6, "{mode:?}: {sum} for {volume}");
            }
        }
        // The slot runs to the top here, so the cut trims a face with the faults.
        let part = plate_with_a_slot_narrower_than_its_edges((1.0, 6.0));
        let (pieces, _) = validating(Validation::EachFeature, || cut(&part, &block(20.0, -5.0, 5.0)).lumps().unwrap());
        assert_eq!(pieces.len(), 2);
        assert_eq!(pieces.iter().filter(|p| check_kept(p).is_err()).count(), 1);
    }

    /// What the whole check says of `body`.
    fn full_check(body: &Body) -> solidcraft_smlib::CheckReport {
        body.smlib().unwrap().try_clone().unwrap().check_owned(CheckLevel::All).unwrap()
    }

    /// Whether `made` is taken as `op` of `part`, with its own faults, and `tool`.
    fn taken_as(op: crate::BoolOp, made: &Body, part: &Body, tool: &Body) -> bool {
        let checks = [Ok(full_check(part)), Ok(full_check(tool))];
        crate::untouched_faults::left_alone(made, &full_check(made).text, &checks, &[part, tool], crate::untouched_faults::Did::Combined(op))
    }

    /// A result that is not the step asked for is not taken: the tool joined for cut or cut for
    /// joined, and a tool dropped, also where no face of it is away from the part.
    #[test]
    fn a_result_that_is_not_the_boolean_asked_for_is_not_taken() {
        use crate::BoolOp::{Cut, Union};
        use solidcore_record::Vec3;
        let part = plate_with_a_slot_narrower_than_its_edges((1.0, 4.0));
        let made = |tool: &Body, op| validating(Validation::Off, || crate::boolean(&part, tool, op)).0.unwrap().unwrap();
        let dropped = |tool: &Body| crate::boolean_record::operand(&part, 0, &crate::record::counts(&[&part, tool]));
        let post = crate::cylinder(Vec3::new(30.0, 10.0, 2.0), Vec3::Z, 3.0, 8.0).unwrap();
        for (op, other) in [(Cut, Union), (Union, Cut)] {
            assert!(taken_as(op, &made(&post, op), &part, &post), "{op:?}");
            assert!(!taken_as(other, &made(&post, op), &part, &post), "{op:?} for {other:?}");
            assert!(!taken_as(op, &dropped(&post), &part, &post), "{op:?} without the tool");
        }
        // Flush with the plate's top: every face of the tool is near the plate.
        let flush = crate::box_solid(Vec3::new(28.0, 8.0, 2.0), Vec3::new(32.0, 12.0, 5.0)).unwrap();
        assert!(taken_as(Cut, &made(&flush, Cut), &part, &flush));
        assert!(!taken_as(Cut, &dropped(&flush), &part, &flush), "a pocket not cut");
        assert!(!taken_as(Union, &made(&flush, Cut), &part, &flush), "a pocket cut for a join");
        // Joined, a tool all inside the plate leaves the plate as it was.
        assert!(taken_as(Union, &dropped(&flush), &part, &flush));
    }

    /// A faulty face is left alone only further from the tool than its edges are loose.
    #[test]
    fn a_faulty_face_with_loose_edges_needs_that_much_more_room() {
        use solidcore_record::Vec3;
        let part = |loose: f64| {
            let mut rec = plate_with_a_slot_narrower_than_its_edges((1.0, 4.0)).record().clone();
            rec.edges.iter_mut().filter(|e| e.tolerance > 1e-3).for_each(|e| e.tolerance = loose);
            Body::from_record(rec).unwrap()
        };
        // 0.06 mm past the slot's end at x = 4.
        let post = crate::cylinder(Vec3::new(7.06, 10.0, -1.0), Vec3::Z, 3.0, 8.0).unwrap();
        let taken = |part: &Body| {
            let made = validating(Validation::Off, || crate::boolean(part, &post, crate::BoolOp::Cut)).0.unwrap().unwrap();
            // The same fault at the slot's end face, in the part and in the result.
            let fault = |b: &Body| {
                let line = |n: usize| format!("SmFace::Test #33 Coincident Edges: [owner SmFace] [face {n}]");
                let end = |n: &usize| crate::untouched_faults::placed(b, &line(*n)).contains(" near (4.000, 10.00");
                line((0..b.face_count()).find(end).expect("the slot's end face"))
            };
            let checks = [Ok(solidcraft_smlib::CheckReport { failures: 1, text: fault(part) }), Ok(full_check(&post))];
            let did = crate::untouched_faults::Did::Combined(crate::BoolOp::Cut);
            crate::untouched_faults::left_alone(&made, &fault(&made), &checks, &[part, &post], did)
        };
        assert!(taken(&part(2e-3)));
        assert!(!taken(&part(0.05)));
    }

    /// A line of the result's check counted for an operand names no face or edge of the operand.
    #[test]
    fn a_result_line_read_for_an_operand_loses_the_results_numbers() {
        let line = "SmBSplineCurve::Test #15 Bad Repeated CPts: x [owner SmEdge]";
        assert_eq!(unplaced(line), line);
        assert_eq!(unplaced(&format!("{line} [face 3]")), line);
        assert_eq!(unplaced(&format!("{line} [face 3] [edge 12]")), line);
    }

    /// A refusal over many failed tests gathers them by test, with where they are, and stays short.
    #[test]
    fn a_refusal_over_many_faults_groups_them_and_says_where() {
        use solidcore_record::Vec3;
        let part = plate_with_a_slot_narrower_than_its_edges((-1.0, 6.0));
        let detail = part.smlib().unwrap().try_clone().unwrap().check_owned(CheckLevel::All).unwrap().text;
        let line = detail.lines().find(|l| l.contains(" [face ")).expect("a fault at a face").to_string();
        let many = vec![line.as_str(); 37].join("\n");
        let told = crate::untouched_faults::placed(&part, &many);
        assert!(told.starts_with("37 failed tests:") && told.contains("37 times, at face ") && told.contains(" near ("), "{told}");
        assert!(told.len() < 400, "{told}");
        let post = crate::cylinder(Vec3::new(30.0, 10.0, 2.0), Vec3::Z, 3.0, 8.0).unwrap();
        let e = made_and_kept(Validation::EachStep, &part, &post, crate::BoolOp::Cut).map(|_| ()).unwrap_err().to_string();
        assert!(e.contains(" near ("), "{e}");
    }

    /// #38693: cuts of a ball made in turn leave what they leave one by one, to the bit, and run
    /// once each. From an answer that is refused on they are made again: with the second of five
    /// refused, the first stays and four run twice, and an error of a cut made on the refused one
    /// is not the answer. A cut that leaves nothing is the last.
    #[test]
    fn cuts_of_a_ball_in_turn_are_the_cuts_one_by_one() {
        use solidcore_record::Vec3;
        let bore = |at: Vec3| crate::cylinder(at * 7.0, at, 1.5, 10.0).unwrap();
        let ball = crate::sphere(Vec3::ZERO, 10.0).unwrap();
        let bores = [Vec3::X, Vec3::Y, Vec3::Z, -Vec3::X, -Vec3::Y].map(bore);
        let all = crate::sphere(Vec3::ZERO, 20.0).unwrap();
        let tools: Vec<&Body> = bores.iter().collect();
        let cut = |a: &Body, b: &Body| crate::boolean(a, b, crate::BoolOp::Cut);
        let ran = |tools: &[&Body], cut: &dyn Fn(&Body, &Body) -> Result<Option<Body>>| {
            let before = crate::smlib_boolean::tries();
            let (made, _) = validating(Validation::EachFeature, || crate::cut_in_turn(&ball, tools, cut).unwrap());
            (made, crate::smlib_boolean::tries() - before)
        };
        let (one_by_one, _) = validating(Validation::EachFeature, || {
            let mut left = vec![ball.clone()];
            for tool in &tools {
                let next = cut(left.last().unwrap(), tool).unwrap().unwrap();
                left.push(next);
            }
            left.split_off(1)
        });
        let same = |made: &[Option<Body>]| {
            assert_eq!(made.len(), one_by_one.len());
            for (i, (made, one)) in made.iter().zip(&one_by_one).enumerate() {
                let made = made.as_ref().expect("a body");
                assert_eq!(format!("{:?}", made.record()), format!("{:?}", one.record()), "cut {i}");
                assert_eq!(made.face_count(), 1 + 2 * (i + 1));
            }
        };

        let (made, tries) = ran(&tools, &cut);
        same(&made);
        assert_eq!(tries, 5);
        let last = made.last().unwrap().as_ref().unwrap();
        assert!(last.known.lock().unwrap().check.is_some(), "judged as it was made");
        check_kept(last).unwrap();

        crate::smlib_boolean::refuse_ahead(1);
        let (made, tries) = ran(&tools, &cut);
        same(&made);
        assert_eq!(tries, 5 + 4);

        let calls = std::cell::Cell::new(0);
        let fails_once = |a: &Body, b: &Body| {
            calls.set(calls.get() + 1);
            if calls.get() == 4 { Err(crate::KernelError::Failed("on a refused cut".into())) } else { cut(a, b) }
        };
        crate::smlib_boolean::refuse_ahead(1);
        same(&ran(&tools, &fails_once).0);
        calls.set(0);
        let (failed, _) = validating(Validation::EachFeature, || crate::cut_in_turn(&ball, &tools, &fails_once));
        assert!(failed.is_err_and(|e| e.to_string().contains("on a refused cut")), "no cut before it is refused");

        let [x, y, z, ..] = &bores;
        let (made, tries) = ran(&[x, y, &all, z], &cut);
        assert_eq!((made.len(), made.last().unwrap().is_none(), tries), (3, true, 3));
    }

    /// #37283: a boolean of a part with a ball face runs a second time only where the feature would
    /// refuse the first answer. A part that comes in with curve warnings fails the check before
    /// and after every cut, and the feature takes the cut, so each cut runs once.
    #[test]
    fn a_ball_faced_part_with_curve_warnings_is_cut_once() {
        use solidcore_record::Vec3;
        let part = box_with_a_slow_edge();
        let slow = part.record().edges.iter().find(|e| matches!(e.curve, solidcore_record::brep::Curve::Spline { .. })).unwrap();
        let p = part.record().vertices[slow.vertices[0] as usize].point;
        let far = |c: f64, inset: f64| if c < 5.0 { 10.0 - inset } else { inset };
        let ball = crate::sphere(Vec3::new(5.0, far(p[1], 0.0), far(p[2], 0.0)), 2.0).unwrap();
        let peg = |x: f64| {
            let at = Vec3::new(x, far(p[1], 1.0) - 0.5, far(p[2], 0.0) - 2.0);
            crate::box_solid(at, at + Vec3::new(1.0, 1.0, 4.0)).unwrap()
        };
        let ((), _) = validating(Validation::EachFeature, || {
            let mut body = part.clone();
            for tool in [ball, peg(0.5), peg(8.5)] {
                let before = crate::smlib_boolean::tries();
                body = crate::boolean(&body, &tool, crate::BoolOp::Cut).unwrap().expect("a body");
                assert_eq!(crate::smlib_boolean::tries() - before, 1);
                check_kept(&body).unwrap();
                let kept = failing_check(&body).unwrap().into_failure().expect("the untouched slow edge still warns");
                assert!(kept.tests.iter().all(|t| matches_named_test(&t.name, WARNING_TESTS)), "{kept}");
            }
            assert!(body.record().faces.iter().any(|f| matches!(f.surface, solidcore_record::brep::Surface::Sphere { .. })));
        });
    }

    /// solidcore#3653: Repair Part refused on a part keeps what it found of the part's record (its
    /// check, and each heal that kept nothing), so the same repair asked again, as the evaluation's
    /// certified run asks it, answers the same at once; a heal given another check than the part's
    /// own decides on that check, and none of it is taken or kept for it.
    #[test]
    fn a_refused_repair_is_answered_again_from_what_it_found() {
        let part = box_with_a_slow_edge();
        let opts = crate::RepairOptions { gap: 0.2, patch_holes: false, heal_first: true };
        let first = crate::repair(&part, &opts).expect_err("only warnings: nothing the repair fixes");
        let found = tried(&part);
        assert!(known_check(&part).is_some(), "the repair checked the part");
        assert!(found.tolerance.is_some() && found.cusps.is_some() && found.seams.is_some() && found.outward, "{found:?}");
        assert!(tried_gap(&part, 0.2, &None).is_some() && tried_gap(&part, 0.3, &None).is_none(), "{:?}", part.known);
        // A clone shares the record, and what is known of it.
        let again = crate::repair(&part.clone(), &opts).expect_err("refused again");
        assert_eq!(again, first);
        // A check given that is not the part's own is not the record's verdict.
        let other = CheckFailure {
            failures: 1,
            tests: vec![FailedTest { name: "other".into(), number: None, owners: Vec::new(), edges: Vec::new(), times: 1 }],
        };
        let fresh = box_with_a_slow_edge();
        let _ = crate::tolerance_heal::heal_given_check(&fresh, Some(&other));
        assert_eq!(tried(&fresh).tolerance.map(|h| h.on), Some(Some(other.clone())), "kept with the check it decided on");
        assert_ne!(decided_on(&fresh, None), Some(other), "the part's own check is another: a heal on it runs");
    }

    /// solidcore#3653, with a public part: `curve_warnings_block.step` is a 12-face block the
    /// kernel cut from the input of CADGenBench task 214 around one of its imported B-spline
    /// edges, which fails five of SMLib's warning-level tests (near-kinks, slow and zero-speed
    /// points, repeated control points) and nothing else, as the part does. A 1 mm slab cut off
    /// each of its six sides, clear of that edge and through the faces beside it, builds under
    /// each mode that checks, and the result fails no warning more often than the block.
    #[test]
    fn an_imported_part_failing_only_curve_warnings_is_cut_on_every_side() {
        let text = include_str!("../../../tests/step-regressions/curve_warnings_block.step");
        let part = crate::step_import(text).unwrap().bodies.remove(0).body;
        let had = failing_check(&part).unwrap().into_failure().expect("the block fails SMLib's check");
        assert!(had.tests.iter().all(|t| matches_named_test(&t.name, WARNING_TESTS)), "only warnings: {had}");
        assert_eq!(had.tests.len(), 5, "{had}");
        let b = part.exact_bounds().unwrap();
        let volume = crate::measure(&part).unwrap().volume;
        let (lo, hi) = ([b.min.x, b.min.y, b.min.z], [b.max.x, b.max.y, b.max.z]);
        for axis in 0..3 {
            for top in [false, true] {
                let (mut from, mut to) = (lo.map(|c| c - 1.0), hi.map(|c| c + 1.0));
                if top {
                    from[axis] = hi[axis] - 1.0;
                } else {
                    to[axis] = lo[axis] + 1.0;
                }
                let v = |p: [f64; 3]| solidcore_record::Vec3::new(p[0], p[1], p[2]);
                let slab = crate::box_solid(v(from), v(to)).unwrap();
                for mode in [Validation::EachFeature, Validation::EachStep] {
                    let (cut, deferred) = validating(mode, || crate::boolean(&part, &slab, crate::BoolOp::Cut));
                    let cut = cut.unwrap_or_else(|e| panic!("axis {axis} top {top} {mode:?}: {e}")).expect("a body");
                    if deferred {
                        check_kept(&cut).unwrap_or_else(|e| panic!("axis {axis} top {top} {mode:?}: {e}"));
                    }
                    let removed = volume - crate::measure(&cut).unwrap().volume;
                    assert!(removed > 0.0, "axis {axis} top {top}: the slab cuts the block ({removed})");
                    let left = failing_check(&cut).unwrap().into_failure().expect("the edge still warns");
                    for t in &left.tests {
                        let before = had.tests.iter().find(|h| h.name == t.name).map_or(0, |h| h.times);
                        assert!(matches_named_test(&t.name, WARNING_TESTS) && t.times <= before, "axis {axis} top {top}: {left}");
                    }
                }
            }
        }
    }
}
