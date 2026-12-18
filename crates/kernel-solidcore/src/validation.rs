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

/// What work under a recording [`Validation::Off`] left ([`validating_recorded`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Recorded {
    /// A step left its check to the end of the feature: under [`Validation::EachFeature`] the
    /// bodies the feature keeps are checked ([`check_kept`]).
    pub deferred: bool,
    /// The work is not what [`Validation::EachFeature`] would have done: a step skipped a check
    /// it makes at once under the other modes ([`skipped`]), or the caller said so
    /// ([`not_recordable`]). Its bodies are not [`Validation::EachFeature`]'s, checked or not.
    pub diverged: bool,
}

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
    /// The bodies the step combined (to name one that already fails the check): let go once the
    /// check takes them.
    operands: std::sync::Mutex<Option<Vec<Operand>>>,
}

/// Whose check an [`Unchecked`] is: a record's, or a body another kernel holds (its record not
/// read to say so).
#[derive(Debug)]
enum Of {
    Record(std::sync::Weak<Record>),
    Held(std::sync::Weak<crate::held::HeldCell>),
}

/// An operand of a step left unchecked: its record, or the body another kernel holds, whose
/// record is read only should the step's result fail its check.
#[derive(Debug)]
enum Operand {
    Record(Arc<Record>),
    Held(Arc<crate::held::HeldCell>),
}

impl Operand {
    #[track_caller]
    fn record(&self) -> &Arc<Record> {
        match self {
            Operand::Record(r) => r,
            Operand::Held(h) => h.record(std::panic::Location::caller()),
        }
    }
}

impl Unchecked {
    pub(crate) fn new(record: &crate::body::RecordCell, what: &str, operands: &[&Body]) -> Unchecked {
        let operands = operands
            .iter()
            .map(|b| match &b.record {
                crate::body::RecordCell::Held(h) => Operand::Held(h.clone()),
                r => Operand::Record(r.arc().clone()),
            })
            .collect();
        let of = match record {
            crate::body::RecordCell::Held(h) => Of::Held(Arc::downgrade(h)),
            r => Of::Record(Arc::downgrade(r.arc())),
        };
        Unchecked { of, what: what.to_string(), cut_target: None, operands: std::sync::Mutex::new(Some(operands)) }
    }

    /// The step's operands, taken (once), when this is `record`'s.
    fn take(&self, record: &crate::body::RecordCell) -> Option<Vec<Operand>> {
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
    let check = if stitched { brep.check_stitched(CheckLevel::All) } else { brep.check_owned(CheckLevel::All) };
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
        Ok(copy) => copy.check_stitched(CheckLevel::All).map(DecodedCheck::of).map_err(|e| crate::smlib_error(format!("{what}: check"), e)),
        Err(_) => check_decoded_scoped(what, body.record(), true),
    }
}

/// [`check_decoded`] of `body`'s record, on the form [`Body::smlib`] keeps for the operations
/// after it: the same import (`Brep::from_record(record, true)`), made once for the check and those
/// operations rather than once each. Importing a record with blend faces certifies each face's net
/// against its definition again, which can cost as much as the blend that made it. The check owns
/// a copy of the form, so the token over this thread's work stops it. A record the import refuses
/// goes to [`check_decoded`], which says why.
fn check_imported(what: &str, body: &Body) -> Result<DecodedCheck> {
    if let Some(held) = held_check(body) {
        return held;
    }
    match body.smlib().and_then(|b| b.try_clone().map_err(|e| crate::smlib_error("SMLib copy", e))) {
        Ok(copy) => copy.check_owned(CheckLevel::All).map(DecodedCheck::of).map_err(|e| crate::smlib_error(format!("{what}: check"), e)),
        Err(_) => check_decoded(what, body.record()),
    }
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
    let operand_folds = checks.iter().any(|c| c.as_ref().is_ok_and(|c| c.text.contains(FOLD_TEST)));
    if !(detail.contains(FOLD_TEST) && operand_folds) {
        return detail.to_string();
    }
    format!(
        "{}\nAn operand folds through itself (a sweep whose profile reaches past the tightest bend of its path does) and the fold stays in the result: make the profile smaller than that bend. A cut whose fold lies outside the part, such as inside a hole, builds.",
        detail.trim_end()
    )
}

/// The names of the tests a check text says failed (`SmEdge::Test #7 Bad Edge Length`), cut where
/// the values or the owner start; `None` when a line says something else than a test failed
/// (its `N failed tests:` header and "AssertValid skipped" lines apart).
fn test_names(text: &str) -> Option<Vec<&str>> {
    let mut names = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("AssertValid skipped")) {
        if line.ends_with("failed tests:") || line.ends_with("failed test:") {
            continue;
        }
        let end = [line.find(" ("), line.find(" [owner")].into_iter().flatten().min().unwrap_or(line.len());
        let name = line.get(..end)?.trim_end();
        name.contains("::Test #").then_some(())?;
        names.push(name);
    }
    Some(names)
}

/// The tests of how a curve is stored, not of what the solid is: a part from another system can carry
/// them as it is (repeated control points, polar angles that do not run one way) and no step on it makes or fixes them.
/// Whole test names: other tests of the same classes (a cusp, a kink) say something about the shape.
const STORAGE_TESTS: &[&str] = &["SmBSplineCurve::Test #15 Bad Repeated CPts", "SmPolarConversion::Test #3 Angles"];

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
    if !matches!(names.as_slice(), [name] if matches_named_test(name, &["SmBSplineCurve::Test #13 Bad CurveCusp"])) {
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
    matches!(failing_check_local(body, &changed_faces, &changed_edges), Ok(None))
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
/// failed. A cancellation comes out as `Err(Some(..))` so it reaches the caller as one
/// ([`solidcraft_smlib::Error::Cancelled`]); any other failure is `Err(None)`, a refusal rather
/// than a pass.
fn edge_fails_curve_shape_test(body: &Body, e: usize) -> std::result::Result<Option<bool>, Option<solidcraft_smlib::Error>> {
    let (brep, order) = crate::native::smlib_record_ordered(body.record()).map_err(|_| None)?;
    let at = smlib_edge_of(order.as_ref(), e).ok_or(None)?;
    match brep.check_local(&[], &[at], CheckLevel::All) {
        Ok(check) => Ok(has_curve_shape_failure(&check.text).then_some(true)),
        Err(e @ solidcraft_smlib::Error::Cancelled(_)) => Err(Some(e)),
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
/// check could not run: all refuse (`Ok(false)`); a cancelled local check is passed up as one.
pub(crate) fn carried_curve_faults_of_stitch(
    sewn: &Record,
    h: Option<&crate::history::History>,
    operands: &[&Record],
    detail: &str,
) -> std::result::Result<bool, solidcraft_smlib::Error> {
    let checks: Vec<solidcraft_smlib::Result<solidcraft_smlib::CheckReport>> =
        operands.iter().map(|r| solidcraft_smlib::Brep::from_record(r, true).and_then(|s| s.check_owned(CheckLevel::All))).collect();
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
            Err(Some(cancelled)) => return Err(cancelled),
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
                Err(Some(cancelled)) => return Err(cancelled),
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

/// SMLib's full check of a body a feature keeps, once a step of the feature left its check to
/// the end: an error with the check's reason unless it passes. Checked on the body's decoded
/// record as SMLib imports it for every later operation ([`check_imported`]); a body a stitch
/// made is checked at the stitch's scope ([`check_imported_stitched`]). A mesh body has
/// nothing to check.
pub fn check_kept(body: &Body) -> Result<()> {
    if body.is_mesh() {
        return Ok(());
    }
    match body.unchecked.as_deref().and_then(|u| u.take(&body.record).map(|o| (u, o))) {
        Some((u, operands)) => {
            // A stitch sets the tolerances of the edges it sewn: its kept body's check holds the
            // tolerance pass to the stitch's scope, as the stitch's own check did, so a gap the
            // stitch took is not refused only because its check moved to the feature's end.
            let check = if u.what == "SMLib stitch" { check_imported_stitched(&u.what, body) } else { check_imported(&u.what, body) };
            verdict(&u.what, Some(body), check, &operands, u.cut_target)
        }
        None if body.held_body().is_some() => verdict("SMLib", Some(body), check_imported("SMLib", body), &[], None),
        None => verdict(
            "SMLib",
            Some(body),
            body.smlib()?.check(CheckLevel::All).map(DecodedCheck::of).map_err(|e| crate::smlib_error("SMLib: check", e)),
            &[],
            None,
        ),
    }
}

/// Whether [`check_kept`] of `body` would still judge it as the step that made it left it: no
/// check took the step's operands yet ([`detach_kept`] takes them once). A body no step left
/// unchecked is checked whole either way.
pub fn kept_check_intact(body: &Body) -> bool {
    body.unchecked.as_deref().is_none_or(|u| u.operands.lock().is_ok_and(|o| o.is_some()))
}

/// What [`check_kept`] makes of SMLib's check of what step `what` made of `operands`.
fn verdict(what: &str, body: Option<&Body>, check: Result<DecodedCheck>, operands: &[Operand], cut_target: Option<usize>) -> Result<()> {
    match check? {
        DecodedCheck::Valid => Ok(()),
        DecodedCheck::Refused(detail) => {
            let checks: Vec<_> =
                operands.iter().map(|o| solidcraft_smlib::Brep::from_record(o.record(), true).and_then(|s| s.check_owned(CheckLevel::All))).collect();
            if inherited(&detail, &checks) || body.is_some_and(|b| inherited_untouched_curve_cusps(b, &detail, &checks)) {
                return Ok(());
            }
            // A stitch left its check here with the bodies it sewn: curve faults their own
            // curves carry in are the stitch's carried over, not its making, judged per curve
            // ([`carried_curve_faults_of_stitch`]). A stitch has no cut target, so this cannot
            // shadow a near-tangent cut's face naming below. A cancelled local check is a
            // cancellation, not a refusal.
            if what == "SMLib stitch"
                && let Some(b) = body
            {
                let recs: Vec<&Record> = operands.iter().map(|o| o.record().as_ref()).collect();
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
            let detail = with_fold_note(&detail, &checks);
            let detail = format!("{what}: {}: {detail}", refuses(checks.into_iter()));
            Err(cut_refusal(detail, face))
        }
    }
}

/// SMLib's check of a body as an operation on it takes it ([`Body::smlib`], at every test): what
/// it fails, or `None` when it passes or is not SMLib's to make (a mesh body, one SMLib refuses
/// outright: [`Body::smlib_refusal`] says why). A check that cannot run is the error why.
///
/// The check runs on a copy of the body's SMLib form, which it owns, so the token over this
/// thread's work stops it ([`solidcraft_smlib::Brep::check_owned`]), as it stops a feature's
/// detached check ([`KeptCheck`]): an import stopped part way stops in the check too.
pub fn failing_check(body: &Body) -> Result<Option<CheckFailure>> {
    if body.is_mesh() || body.smlib_refusal().is_some() {
        return Ok(None);
    }
    let copy = body.smlib()?.try_clone().map_err(|e| crate::smlib_error("SMLib copy", e))?;
    let check = copy.check_owned(solidcraft_smlib::CheckLevel::All).map_err(|e| crate::smlib_error("SMLib's check", e))?;
    Ok(check_failure_of(&check))
}

/// [`failing_check`] of only some of the body's entities (indices in its record): the faces
/// `faces` with their loops and the edges `edges` with the vertices at their ends; the tests the
/// whole check runs of those entities, and none of the rest of the body nor its body-wide passes
/// ([`solidcraft_smlib::Brep::check_local`]), so it takes the time of those entities, not the
/// body's. For an edit of a body that passed the check, with `faces` the faces it changed (and
/// those beside an edge it changed) and `edges` the edges it changed, it is the check's verdict
/// on what the edit made; it proves nothing of the rest. It runs on the SMLib form the body keeps.
/// `None` where they pass, or the body is not SMLib's to check; a check that cannot run is the
/// error why. Where SMLib numbers the body unlike its record, it is the whole check.
pub(crate) fn failing_check_local(body: &Body, faces: &[usize], edges: &[usize]) -> Result<Option<CheckFailure>> {
    if body.is_mesh() || body.smlib_refusal().is_some() {
        return Ok(None);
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
    Ok(check_failure_of(&check))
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
    for line in check.text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("AssertValid skipped")) {
        // The test's name ends where its values or its owner start.
        let name = [line.find(" ("), line.find(" [owner")].into_iter().flatten().min().map_or(line, |end| line.get(..end).unwrap_or(line)).trim_end();
        let owner = line.rsplit_once("[owner ").and_then(|(_, rest)| rest.strip_suffix(']')).map(str::trim).filter(|o| !o.is_empty());
        let i = match tests.iter().position(|t| t.name == name) {
            Some(i) => i,
            None => {
                let number = name.split_once("Test #").and_then(|(_, rest)| {
                    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
                    digits.parse().ok()
                });
                tests.push(FailedTest { name: name.to_string(), number, owners: Vec::new(), times: 0 });
                tests.len() - 1
            }
        };
        if let Some(t) = tests.get_mut(i) {
            t.times += 1;
            if let Some(owner) = owner.filter(|o| !t.owners.iter().any(|known| known == o)) {
                t.owners.push(owner.to_string());
            }
        }
    }
    Some(CheckFailure { failures: check.failures, tests })
}

/// [`check_kept`] of a body, ready to run on another thread ([`detach_kept`]), under the token
/// of the work that detached it: stopping that work stops the check too.
pub struct KeptCheck(Kept, Option<solidcraft_smlib::stop::Stop>);

enum Kept {
    /// A mesh body: nothing to check.
    Nothing,
    /// A step's result, taken with its operands: a clone of the body, which shares its record and
    /// the SMLib form made from it ([`check_imported`]).
    Step { what: String, body: Box<Body>, operands: Vec<Operand>, cut_target: Option<usize> },
    /// A copy of the body's SMLib form, made when the check was detached.
    Copy(Box<Result<solidcraft_smlib::Brep>>),
}

/// [`check_kept`] of `body`, detached from it: the step's result and operands are taken now, or
/// the body's SMLib form is copied now, so the check can run on another thread beside the
/// operations after it ([`KeptCheck::run`]). A step's check checks its own copy of the SMLib form
/// those operations share ([`check_imported`]): whichever asks first imports the record, once.
pub fn detach_kept(body: &Body) -> KeptCheck {
    let stop = solidcraft_smlib::stop::current();
    if body.is_mesh() {
        return KeptCheck(Kept::Nothing, stop);
    }
    if let Some((u, operands)) = body.unchecked.as_deref().and_then(|u| u.take(&body.record).map(|o| (u, o))) {
        return KeptCheck(Kept::Step { what: u.what.clone(), body: Box::new(body.clone()), operands, cut_target: u.cut_target }, stop);
    }
    // Another kernel's body does not change: its kernel checks it when the check runs.
    if body.held_body().is_some() {
        return KeptCheck(Kept::Step { what: "SMLib".to_string(), body: Box::new(body.clone()), operands: Vec::new(), cut_target: None }, stop);
    }
    KeptCheck(Kept::Copy(Box::new(body.smlib().and_then(|b| b.try_clone().map_err(|e| crate::smlib_error("SMLib copy", e))))), stop)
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
            Kept::Step { what, body, operands, cut_target } => verdict(&what, Some(&body), check_imported(&what, &body), &operands, cut_target),
            Kept::Copy(copy) => verdict(
                "SMLib",
                None,
                (*copy)?.check_owned(CheckLevel::All).map(DecodedCheck::of).map_err(|e| crate::smlib_error("SMLib: check", e)),
                &[],
                None,
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let failure = failing_check(&bad).unwrap().expect("the moved corner fails the check");
        let report = bad.smlib().unwrap().check(solidcraft_smlib::CheckLevel::All).unwrap();
        assert_eq!(failure.failures, report.failures);
        let lines: Vec<&str> = report.text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("AssertValid skipped")).collect();
        assert_eq!(failure.tests.iter().map(|t| t.times).sum::<usize>(), lines.len(), "{}", report.text);
        for t in &failure.tests {
            assert_eq!(lines.iter().filter(|l| l.starts_with(&t.name)).count(), t.times, "{t:?}");
            assert_eq!(
                t.number.map(|n| n.to_string()),
                t.name.split_once("Test #").map(|(_, r)| r.chars().take_while(char::is_ascii_digit).collect())
            );
            assert!(t.owners.iter().all(|o| lines.iter().any(|l| l.starts_with(&t.name) && l.ends_with(&format!("[owner {o}]")))), "{t:?}");
        }
        assert!(failure.to_string().starts_with(&format!("{} failed test", report.failures)), "{failure}");
        assert_eq!(failing_check(&good).unwrap(), None, "the box passes");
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

    #[test]
    fn the_mode_reaches_the_kernels_worker_threads() {
        let items = [0, 1, 2, 3];
        let (on_threads, deferred) = validating(Validation::EachFeature, || crate::par::map_on_threads(&items, 4, |_| step()));
        assert_eq!(on_threads, vec![Some(Step::Defer); 4]);
        assert!(deferred);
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
}
