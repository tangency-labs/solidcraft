//! How often the kernel's full check runs while a model is evaluated. An evaluation leaves the
//! checks of the sweeps, booleans and blends a feature runs to one check of each body the feature
//! keeps ([`Validation::EachFeature`], the default), can check every step's result as it is made
//! ([`Validation::EachStep`]), or skips them ([`Validation::Off`]). The check is the kernel's that
//! holds the body ([`solidcraft_kernel_api::HeldBody::check`]; scx's `scx_check::check`).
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

use serde::{Deserialize, Serialize};

use crate::body::Body;
use crate::{KernelError, Result};

/// When the kernel's full check of a result runs during a model evaluation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Validation {
    /// After every sweep, boolean and blend: a step whose result fails the check fails the
    /// feature there (how every evaluation checked before the mode existed).
    EachStep,
    /// Once per feature: the steps inside a feature are not checked, and each body the feature
    /// makes or changes is checked before it is kept, so a feature that makes a body the check
    /// refuses still fails, with the check's reason.
    #[default]
    EachFeature,
    /// Never (experimental): a body the check would refuse is kept.
    Off,
}

impl Validation {
    pub const ALL: [Validation; 3] = [Validation::EachStep, Validation::EachFeature, Validation::Off];

    /// The mode's name: `each_step`, `each_feature` or `off` (as it is saved and sent).
    pub fn id(self) -> &'static str {
        match self {
            Validation::EachStep => "each_step",
            Validation::EachFeature => "each_feature",
            Validation::Off => "off",
        }
    }

    /// The mode named `id` ([`Validation::id`]), `None` for anything else.
    pub fn parse(id: &str) -> Option<Validation> {
        Validation::ALL.into_iter().find(|v| v.id() == id)
    }
}

/// One feature's work under a mode, shared with the worker threads it starts.
#[derive(Debug)]
pub(crate) struct Scope {
    mode: Validation,
    /// A step's check was left for the end of the feature ([`Validation::EachFeature`]).
    deferred: AtomicBool,
    /// Under [`Validation::Off`]: each step's check is left as [`Validation::EachFeature`] leaves
    /// it, unchecked ([`validating_recorded`]).
    record: bool,
    /// Under a recording [`Validation::Off`]: the work is not the one [`Validation::EachFeature`]
    /// would have done ([`not_recordable`]).
    diverged: AtomicBool,
}

/// What work under a recording [`Validation::Off`] left ([`validating_recorded`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Recorded {
    /// A step left its check to the end of the feature: under [`Validation::EachFeature`] the
    /// bodies the feature keeps are checked ([`check_kept`]).
    pub deferred: bool,
    /// The work is not what [`Validation::EachFeature`] would have done: the caller said so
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

/// [`validating`], and with `record` under [`Validation::Off`], each step leaves its check as
/// under [`Validation::EachFeature`], unchecked: the bodies kept can be checked later
/// ([`check_kept`], [`detach_kept`]) with the verdict [`Validation::EachFeature`] gives, when
/// [`Recorded::diverged`] is not set. A live preview builds so, and OK takes its build and only
/// checks it. Outside [`Validation::Off`], `record` changes nothing. (The check here is of the
/// whole body a feature keeps, so a recorded build's bodies are checked exactly as
/// [`Validation::EachFeature`] checks its own.)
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

/// Whether [`check_kept`] of `body` would still judge it as the step that made it left it. The
/// check here is always of the whole body, which no earlier check takes, so it always would.
pub fn kept_check_intact(_body: &Body) -> bool {
    true
}

/// The scope this thread's work runs in, to hand to the worker threads it starts.
pub(crate) fn current() -> Option<Arc<Scope>> {
    CURRENT.with(|c| c.borrow().clone())
}

/// The mode this thread's work is checked under, `None` outside [`validating`].
pub(crate) fn current_mode() -> Option<Validation> {
    CURRENT.with(|c| c.borrow().as_deref().map(|s| s.mode))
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

/// What a step does with the check of its result ([`step`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// Check it now (under [`Validation::EachStep`]).
    Check,
    /// Leave it to the end of the feature (under [`Validation::EachFeature`]): the feature checks
    /// the bodies it keeps ([`check_kept`]).
    Defer,
    /// Don't check it (outside [`validating`], and under [`Validation::Off`]).
    Skip,
}

/// What the step about to check its result does. [`Step::Defer`] also tells the feature a check
/// was left for its end.
pub(crate) fn step() -> Step {
    CURRENT.with(|c| match c.borrow().as_deref() {
        Some(Scope { mode: Validation::EachStep, .. }) => Step::Check,
        Some(s @ Scope { mode: Validation::EachFeature, .. }) => {
            s.deferred.store(true, Ordering::Relaxed);
            Step::Defer
        }
        // A recording `Off` leaves the check as `EachFeature` does, and runs none.
        Some(s @ Scope { mode: Validation::Off, record: true, .. }) => {
            s.deferred.store(true, Ordering::Relaxed);
            Step::Skip
        }
        None | Some(Scope { mode: Validation::Off, .. }) => Step::Skip,
    })
}

/// What step `what` made, checked now when the evaluation checks each step ([`Step::Check`]):
/// the step's error with the check's reason unless it passes. Under [`Validation::EachFeature`]
/// the check is left to the end of the feature ([`check_kept`]), which [`step`] tells it. A mesh
/// body has nothing to check.
pub(crate) fn check_step(what: &str, made: Body) -> Result<Body> {
    if step() != Step::Check || made.is_mesh() {
        return Ok(made);
    }
    verdict(what, held_check(&made))?;
    Ok(made)
}

thread_local! {
    /// Whether this thread's checks run scx's full scope ([`with_full_check`]).
    static FULL_CHECK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// `f` with this thread's checks at scx's full scope, `Scope::Full`, which also asks whether
/// any two faces cross. Outside it a check is the per-feature one, `Scope::Feature`: every test
/// of the full scope but the face pairs (the owner's ruling of 2026-12-09). The full check runs
/// at save, at STEP export and in the kernel rig.
pub fn with_full_check<T>(f: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            FULL_CHECK.with(|c| c.set(self.0));
        }
    }
    let _restore = Restore(FULL_CHECK.with(|c| c.replace(true)));
    f()
}

/// Whether this thread's checks run at the full scope ([`with_full_check`]).
pub(crate) fn full_check() -> bool {
    FULL_CHECK.with(std::cell::Cell::get)
}

/// The full check of `body` ([`with_full_check`]): its findings, one per `Kind: detail` line,
/// or `None` when it passes or there is nothing to check (a mesh body). Save and STEP export
/// warn with this and carry on; they never refuse.
pub fn full_check_findings(body: &Body) -> Result<Option<String>> {
    if body.is_mesh() {
        return Ok(None);
    }
    with_full_check(|| {
        Ok(match held_check(body)? {
            Verdict::Valid => None,
            Verdict::Refused(detail, _) => Some(detail),
        })
    })
}

/// What the kernel's full check says of a body ([`full_check_report`]), each kind of answer on
/// its own: a question the check could not decide is no finding, and no pass either.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct FullCheckReport {
    /// What the check found wrong, one `Kind: detail` each, as [`full_check_findings`] gives them.
    pub findings: Vec<String>,
    /// What the check could not decide, one `Kind: detail` each. A check that ran out of work is
    /// one of these, and answered nothing else.
    pub undecided: Vec<String>,
    /// The vertices where the body is not manifold, one `Kind: detail` each. They fail no body.
    pub not_manifold: Vec<String>,
    /// The proofs the body still owes, each once, by scx's name for it (as
    /// [`crate::Body::sampled_not_proved`] names them): taken as recorded, not proved. A body made
    /// with Certify Geometry off may owe some and be right.
    pub not_proved: Vec<String>,
}

impl FullCheckReport {
    /// Whether the check proved the body: nothing found, undecided or owed. A vertex that is not
    /// manifold is passed.
    #[must_use]
    pub fn proves(&self) -> bool {
        self.findings.is_empty() && self.undecided.is_empty() && self.not_proved.is_empty()
    }
}

/// The full check of `body` at this thread's rigor, told apart as [`FullCheckReport`] does. A mesh
/// body has nothing to check: an empty report.
///
/// # Errors
///
/// The check was cancelled, or failed in the kernel.
pub fn full_check_report(body: &Body) -> Result<FullCheckReport> {
    if body.is_mesh() {
        return Ok(FullCheckReport::default());
    }
    let held = body.scx_held()?;
    crate::guard("body check", || crate::scx::queries::full_check_report(held).map_err(KernelError::from))
}

/// Outcome of the kernel's check of a body, as [`held_check`] reads it.
enum Verdict {
    /// The check accepted the body.
    Valid,
    /// The check refused the body: each finding, one per `Kind: detail` line, and where the
    /// first is, where the check names it (decision 86).
    Refused(String, Option<Box<crate::failure::location::Site>>),
}

/// The check of `body` by the kernel that holds it ([`solidcraft_kernel_api::HeldBody::check`]),
/// at the rigor the work runs at. A check that passes with a warning is kept for
/// [`take_check_warnings`]. A mesh body, or a kernel that gives no check, is valid. A check that
/// cannot run is the error why.
fn held_check(body: &Body) -> Result<Verdict> {
    held_check_since(body, None)
}

/// [`held_check`] of `body`, the result of a feature that started from `base`: where scx holds
/// both, its check of the edit (`scx_check::check_edit`), which asks the edge gaps only of the
/// edges the feature changed and every other question of the per-feature check as before; else,
/// and with no `base`, [`held_check`]'s.
fn held_check_since(body: &Body, base: Option<&Body>) -> Result<Verdict> {
    let Some(held) = body.held_body() else { return Ok(Verdict::Valid) };
    let rigor = crate::rigor::rigor();
    fn scx_of(h: &dyn solidcraft_kernel_api::HeldBody) -> Option<&crate::scx::ScxBody> {
        h.as_any().downcast_ref::<crate::scx::ScxBody>()
    }
    let edit = base.and_then(Body::held_body).and_then(scx_of).zip(scx_of(held));
    // The check, with where its first failing finding is where scx holds the body (decision 86).
    let given = match (edit, scx_of(held)) {
        (Some((before, after)), _) => crate::guard("body check", || crate::scx::check_edit(after, before).map(Some).map_err(KernelError::from))?,
        (None, Some(b)) => crate::guard("body check", || crate::scx::queries::check_located(b, None, rigor).transpose().map_err(KernelError::from))?,
        (None, None) => crate::guard("body check", || held.check(None, rigor).transpose().map_err(KernelError::from))?.map(|v| (v, None)),
    };
    Ok(match given {
        None | Some((solidcraft_kernel_api::Validity::Valid, _)) => Verdict::Valid,
        Some((solidcraft_kernel_api::Validity::Invalid(why), site)) => {
            Verdict::Refused(why, site.map(|site| Box::new(crate::failure::location::Site { body: Some(body.clone()), ..site })))
        }
        Some((solidcraft_kernel_api::Validity::Warned(why), _)) => {
            warn(why);
            Verdict::Valid
        }
    })
}

thread_local! {
    /// The warnings of the checks that passed with one on this thread ([`take_check_warnings`]).
    static WARNINGS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// A check passed with a warning (what it could not decide, a finding that fails no body).
fn warn(why: String) {
    log::warn!("check passes with a warning: {why}");
    WARNINGS.with(|w| w.borrow_mut().push(why));
}

/// The warnings of the checks on this thread that passed with one since the last call, taken:
/// for the feature that ran them to show.
pub fn take_check_warnings() -> Vec<String> {
    WARNINGS.with(|w| std::mem::take(&mut *w.borrow_mut()))
}

thread_local! {
    /// What the operations on this thread built differently from what was asked, to say on the
    /// feature ([`take_feature_notices`]).
    static NOTICES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// Where the feature's warnings on this thread are, in the order said ([`warning_at`]).
    static WARNING_PLACES: RefCell<Vec<crate::failure::location::FailureLocation>> = const { RefCell::new(Vec::new()) };
}

/// Something an operation built differently from what was asked, as data for the feature to
/// show (behaviour decision 95): the display says it in the user's language from its locale
/// key and arguments ([`FeatureNote::key`], [`FeatureNote::args`]); [`FeatureNote::words`] is
/// the plain English a command or the CLI gives. The kernel stays locale-free.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum FeatureNote {
    /// A face a draft of 0° stood upright (scx PF5888).
    DraftStraightened {
        /// The face, by its index (from 0; the words count from 1, decision 98) in the drafted
        /// body's face order (`None` where it is not
        /// known).
        face: Option<usize>,
        /// The draft it had, radians, signed: positive where its outward normal leaned toward
        /// the pull.
        tilt: f64,
        /// Several faces were picked: the words name this one.
        named: bool,
    },
    /// A shell whose walls just meet, its cavity flat, a set of no volume (behaviour decision
    /// 32, scx PF6010: `ShellWallsMeet` on each face asked open, `CavityGone` on the solid region
    /// of a closed shell): the cavity is gone and the body stays solid.
    ShellWallsMeet {
        /// The wall asked, millimetres.
        wall: f64,
        /// The faces asked open that stay closed, by index (from 0; the words count from 1,
        /// decision 98) in the shelled body's face order,
        /// ascending: none for a closed shell.
        openings: Vec<usize>,
        /// A face asked open that stays closed has no index in the shelled body (scx named a
        /// face the body does not hold): the words then name no face, saying every face asked
        /// open stays closed, which the body returned as it was makes true.
        unnumbered: bool,
    },
    /// A shell whose whole cavity is thinner than the resolution at every point (behaviour
    /// decision 32, scx PF3289: `ShellCavityGone` on each face asked open, `CavityGone` on the
    /// deciding wall of a closed shell): the cavity is gone and the body stays solid.
    ShellCavityGone {
        /// The wall asked, millimetres.
        wall: f64,
        /// The faces asked open that stay closed, by index (from 0; the words count from 1,
        /// decision 98) in the shelled body's face order,
        /// ascending: none for a closed shell.
        openings: Vec<usize>,
        /// A face asked open that stays closed has no index in the shelled body (scx named a
        /// face the body does not hold): the words then name no face, saying every face asked
        /// open stays closed, which the body returned as it was makes true.
        unnumbered: bool,
    },
    /// What a mutual trim kept of a surface hangs on the side a piece leaves a cut on, which was
    /// read at places along the cut and not proved (behaviour decision 110).
    TrimSideUnproved {
        /// The surface's name in the model.
        body: String,
        /// The middle of each stretch of a cut it is not proved along.
        near: Vec<solidcraft_values::Vec3>,
        /// Where the cut went through a neck of the surface, and what lies past it on the same side
        /// was not kept.
        necks: Vec<solidcraft_values::Vec3>,
    },
    /// Walls that lean together meet before the end asked for, so the extrusion, or a piece of it,
    /// ends there (behaviour decision 152, scx PF7500 `EndedShort`).
    EndedShort {
        /// Where the walls meet: the point, or the middle of the ridge.
        at: solidcraft_values::Vec3,
        /// How far along they meet, millimetres from where the extrusion starts (`None`: not known).
        reached: Option<f64>,
        /// How far it was asked to go, millimetres.
        asked: f64,
        /// What of it ends there.
        what: EndedWhat,
    },
    /// Drafted walls meet before they reach a face the body had at their end: the face is gone and
    /// the body ends lower (behaviour decision 152, scx PF7500 `EndedShort` with a lost face).
    DraftEndedShort {
        /// Where the walls meet: the point, or the middle of the ridge.
        at: solidcraft_values::Vec3,
        /// How far from the neutral plane they meet, millimetres (`None`: not known).
        reached: Option<f64>,
        /// How far from it the face lay, millimetres.
        asked: f64,
        /// The face, by its index (from 0; the words count from 1) in the drafted body's face order.
        face: usize,
    },
    /// A draft moved the faces beside a face until they meet over it: the face is gone and the body
    /// ends where it did (behaviour decision 152, scx PF7500 `FaceUsedUp`).
    FaceUsedUp {
        /// Where the body closes over the face.
        at: solidcraft_values::Vec3,
        /// The face, by its index (from 0; the words count from 1) in the drafted body's face order.
        face: usize,
        /// How many more faces went with it.
        others: usize,
    },
    /// Offset Face left nothing of a face, such as a round whose wall was moved away: the body
    /// closes without it (behaviour decision 172, scx PF7500 `FaceUsedUp`, Brett's D163).
    OffsetUsedUp {
        /// Where the body closes over the face.
        at: solidcraft_values::Vec3,
        /// The face, by its index (from 0; the words count from 1) in the face order of the body
        /// the feature took. `None`: it has no number there.
        face: Option<usize>,
        /// How many more faces went with it.
        others: usize,
    },
    /// A loft's end asks an angle that its walls are held to at some places only, because its
    /// section has a curve that is neither a line nor a circular arc, or the walls would need too
    /// high a degree (behaviour decision 159, scx PF8131 `LeaveAngleOff`).
    LoftAngleOff {
        /// Whether it is the last section, not the first.
        last: bool,
        /// The largest angle the walls were seen off the one asked for, radians.
        by: f64,
        /// Where that was, on the section.
        at: solidcraft_values::Vec3,
    },
}

/// What ends where the walls meet ([`FeatureNote::EndedShort`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndedWhat {
    /// All of the extrusion.
    Part,
    /// A piece of it, while the rest goes on.
    Arm,
    /// An opening in it, which closes there.
    Opening,
    /// An extrusion asked to run through everything, inside a body.
    Through,
}

impl FeatureNote {
    /// The faces the note names, by their indices in the face order of the body the operation
    /// took: the face a draft stood upright, the faces asked open a shell left closed.
    #[must_use]
    pub fn faces(&self) -> Vec<usize> {
        match self {
            Self::DraftStraightened { face, .. } | Self::OffsetUsedUp { face, .. } => face.iter().copied().collect(),
            Self::ShellWallsMeet { openings, .. } | Self::ShellCavityGone { openings, .. } => openings.clone(),
            Self::DraftEndedShort { face, .. } | Self::FaceUsedUp { face, .. } => vec![*face],
            Self::TrimSideUnproved { .. } | Self::EndedShort { .. } | Self::LoftAngleOff { .. } => Vec::new(),
        }
    }

    /// The locale key the display says it with.
    #[must_use]
    pub fn key(&self) -> &'static str {
        match self {
            Self::DraftStraightened { named: true, face: Some(_), .. } => "diagnostic.draft_straightened_face",
            Self::DraftStraightened { .. } => "diagnostic.draft_straightened",
            Self::ShellWallsMeet { unnumbered: true, .. } => "diagnostic.shell_walls_meet_open_unnumbered",
            Self::ShellCavityGone { unnumbered: true, .. } => "diagnostic.shell_cavity_gone_open_unnumbered",
            Self::ShellWallsMeet { openings, .. } => match openings.len() {
                0 => "diagnostic.shell_walls_meet",
                1 => "diagnostic.shell_walls_meet_open",
                _ => "diagnostic.shell_walls_meet_open_many",
            },
            Self::ShellCavityGone { openings, .. } => match openings.len() {
                0 => "diagnostic.shell_cavity_gone",
                1 => "diagnostic.shell_cavity_gone_open",
                _ => "diagnostic.shell_cavity_gone_open_many",
            },
            Self::TrimSideUnproved { necks, .. } if !necks.is_empty() => "diagnostic.trim_neck_lost",
            Self::TrimSideUnproved { .. } => "diagnostic.trim_side_unproved",
            Self::EndedShort { what: EndedWhat::Through, .. } => "diagnostic.ended_short_through",
            Self::EndedShort { reached: None, .. } => "diagnostic.ended_short_near",
            Self::EndedShort { what: EndedWhat::Part, .. } => "diagnostic.ended_short_part",
            Self::EndedShort { what: EndedWhat::Arm, .. } => "diagnostic.ended_short_arm",
            Self::EndedShort { what: EndedWhat::Opening, .. } => "diagnostic.ended_short_opening",
            Self::DraftEndedShort { reached: Some(_), .. } => "diagnostic.draft_ended_short",
            Self::DraftEndedShort { .. } | Self::FaceUsedUp { others: 0, .. } => "diagnostic.draft_face_used_up",
            Self::FaceUsedUp { .. } => "diagnostic.draft_faces_used_up",
            Self::OffsetUsedUp { face: None, .. } => "diagnostic.offset_used_up_unnumbered",
            Self::OffsetUsedUp { others: 0, .. } => "diagnostic.offset_face_used_up",
            Self::OffsetUsedUp { .. } => "diagnostic.offset_faces_used_up",
            Self::LoftAngleOff { last: false, .. } => "diagnostic.loft_angle_off_first",
            Self::LoftAngleOff { last: true, .. } => "diagnostic.loft_angle_off_last",
        }
    }

    /// The values of the key's placeholders, by name: numbers written as the English words
    /// write them (a tilt keeps its sign and enough digits, [`signed_degrees`]); a face by its
    /// number counted from 1 (behaviour decision 98), where the note's data keeps its index from 0.
    #[must_use]
    pub fn args(&self) -> Vec<(&'static str, String)> {
        match self {
            &Self::DraftStraightened { face, tilt, named } => {
                let mut out = vec![("tilt", signed_degrees(tilt * (180.0 / std::f64::consts::PI)))];
                if let (true, Some(face)) = (named, face) {
                    out.push(("face", solidcraft_values::numbering::shown(face).to_string()));
                }
                out
            }
            Self::ShellWallsMeet { wall, openings, unnumbered } | Self::ShellCavityGone { wall, openings, unnumbered } => {
                let mut out = vec![("wall", crate::blend::trimmed_mm(*wall))];
                if !openings.is_empty() && !unnumbered {
                    let shown = openings.iter().map(|&i| solidcraft_values::numbering::shown(i).to_string());
                    out.push(("faces", shown.collect::<Vec<_>>().join(", ")));
                }
                out
            }
            Self::TrimSideUnproved { body, near, necks } => {
                let list = |at: &[solidcraft_values::Vec3]| at.iter().map(|p| crate::text::point_text(*p)).collect::<Vec<_>>().join(", ");
                let mut out = vec![("body", body.clone()), ("places", list(near))];
                if !necks.is_empty() {
                    out.push(("necks", list(necks)));
                }
                out
            }
            Self::EndedShort { at, reached, asked, .. } => {
                let mut out = vec![("place", crate::text::point_text(*at)), ("asked", crate::blend::trimmed_mm(*asked))];
                out.extend(reached.map(|r| ("reached", crate::blend::trimmed_mm(r))));
                out
            }
            Self::DraftEndedShort { at, reached, asked, face } => {
                let face = solidcraft_values::numbering::shown(*face).to_string();
                let mut out = vec![("place", crate::text::point_text(*at)), ("asked", crate::blend::trimmed_mm(*asked)), ("face", face)];
                out.extend(reached.map(|r| ("reached", crate::blend::trimmed_mm(r))));
                out
            }
            Self::FaceUsedUp { at, face, others } => vec![
                ("place", crate::text::point_text(*at)),
                ("face", solidcraft_values::numbering::shown(*face).to_string()),
                ("others", others.to_string()),
            ],
            Self::OffsetUsedUp { at, face, others } => {
                let mut out = vec![("place", crate::text::point_text(*at))];
                if let Some(face) = face {
                    out.push(("face", solidcraft_values::numbering::shown(*face).to_string()));
                    out.push(("others", others.to_string()));
                }
                out
            }
            // Rounded up, as the words say "up to".
            Self::LoftAngleOff { by, .. } => {
                let tenths = (by * (180.0 / std::f64::consts::PI) * 10.0).ceil().max(1.0);
                vec![("angle", format!("{:.1}", tenths / 10.0))]
            }
        }
    }

    /// The note in plain English: the key's English text with its arguments.
    #[must_use]
    pub fn words(&self) -> String {
        let args = self.args();
        let arg = |name: &str| args.iter().find(|(n, _)| *n == name).map_or("", |(_, v)| v.as_str()).to_owned();
        match self.key() {
            "diagnostic.draft_straightened_face" => {
                format!("Face {} was drafted to 0°, so it now stands upright (it was {}°)", arg("face"), arg("tilt"))
            }
            "diagnostic.draft_straightened" => format!("The face was drafted to 0°, so it now stands upright (it was {}°)", arg("tilt")),
            "diagnostic.trim_side_unproved" => format!(
                "Which part of {} to keep was decided by checking a few places along the cut, not all of it. Check that the right part was kept near {}",
                arg("body"),
                arg("places")
            ),
            "diagnostic.trim_neck_lost" => format!(
                "Which part of {body} to keep was decided by checking a few places along the cut, not all of it. The cut goes through a neck of {body} near {}, and the part beyond it was not kept. Check that the right part was kept near {}",
                arg("necks"),
                arg("places"),
                body = arg("body"),
            ),
            "diagnostic.ended_short_part" => {
                format!("The walls meet {} mm along, near {}, so it ends there, short of the {} mm asked", arg("reached"), arg("place"), arg("asked"))
            }
            "diagnostic.ended_short_arm" => format!(
                "The walls of one piece meet {} mm along, near {}, so that piece ends there, short of the {} mm asked",
                arg("reached"),
                arg("place"),
                arg("asked")
            ),
            "diagnostic.ended_short_opening" => format!(
                "An opening closes {} mm along, near {}, short of the {} mm asked, so it does not go through",
                arg("reached"),
                arg("place"),
                arg("asked")
            ),
            "diagnostic.ended_short_near" => {
                format!("The walls meet near {}, so it ends there, short of the {} mm asked", arg("place"), arg("asked"))
            }
            "diagnostic.ended_short_through" => {
                format!("The walls meet inside the body, near {}, so it does not go all the way through", arg("place"))
            }
            "diagnostic.draft_ended_short" => format!(
                "The drafted walls meet {} mm from the neutral plane, near {}, before they reach face {}, {} mm from it: that face is gone and the body ends lower",
                arg("reached"),
                arg("place"),
                arg("face"),
                arg("asked")
            ),
            "diagnostic.draft_face_used_up" => {
                format!("The draft used up face {}: the faces beside it meet over it, near {}", arg("face"), arg("place"))
            }
            "diagnostic.draft_faces_used_up" => format!(
                "The draft used up face {} and {} more: the faces beside them meet over them, near {}",
                arg("face"),
                arg("others"),
                arg("place")
            ),
            "diagnostic.offset_face_used_up" => format!("The move used up face {}: nothing of it is left, near {}", arg("face"), arg("place")),
            "diagnostic.offset_faces_used_up" => {
                format!("The move used up face {} and {} more: nothing of them is left, near {}", arg("face"), arg("others"), arg("place"))
            }
            "diagnostic.offset_used_up_unnumbered" => format!("The move used up a face: nothing of it is left, near {}", arg("place")),
            "diagnostic.loft_angle_off_first" => format!("The angle at the first section is approximate: up to {}° off", arg("angle")),
            "diagnostic.loft_angle_off_last" => format!("The angle at the last section is approximate: up to {}° off", arg("angle")),
            "diagnostic.shell_walls_meet" => {
                format!("Walls of {} mm meet: the shell leaves no cavity, so the body stays solid", arg("wall"))
            }
            "diagnostic.shell_walls_meet_open" => format!(
                "Walls of {} mm meet: the shell leaves no cavity, so the body stays solid and face {} stays closed",
                arg("wall"),
                arg("faces")
            ),
            "diagnostic.shell_walls_meet_open_many" => format!(
                "Walls of {} mm meet: the shell leaves no cavity, so the body stays solid and faces {} stay closed",
                arg("wall"),
                arg("faces")
            ),
            "diagnostic.shell_walls_meet_open_unnumbered" => {
                format!("Walls of {} mm meet: the shell leaves no cavity, so the body stays solid and the faces asked open stay closed", arg("wall"))
            }
            "diagnostic.shell_cavity_gone_open_unnumbered" => format!(
                "Inside walls of {} mm the cavity would be thinner than the model's resolution everywhere: the shell leaves no cavity, so the body stays solid and the faces asked open stay closed",
                arg("wall")
            ),
            "diagnostic.shell_cavity_gone" => format!(
                "Inside walls of {} mm the cavity would be thinner than the model's resolution everywhere: the shell leaves no cavity, so the body stays solid",
                arg("wall")
            ),
            "diagnostic.shell_cavity_gone_open" => format!(
                "Inside walls of {} mm the cavity would be thinner than the model's resolution everywhere: the shell leaves no cavity, so the body stays solid and face {} stays closed",
                arg("wall"),
                arg("faces")
            ),
            _ => format!(
                "Inside walls of {} mm the cavity would be thinner than the model's resolution everywhere: the shell leaves no cavity, so the body stays solid and faces {} stay closed",
                arg("wall"),
                arg("faces")
            ),
        }
    }
}

/// `x` with three decimals, or with four significant digits where that takes more (a small
/// value, at most 12 decimals), the sign kept: 5.000, 0.5000, -0.0001000.
#[must_use]
pub fn signed_degrees(x: f64) -> String {
    let (mut zeros, mut s) = (0usize, x.abs());
    while s != 0.0 && s < 0.1 && zeros < 8 {
        s *= 10.0;
        zeros += 1;
    }
    let decimals = if x == 0.0 || x.abs() >= 1.0 { 3 } else { (zeros + 4).max(3) };
    format!("{x:.decimals$}")
}

thread_local! {
    /// The typed notes of the operations on this thread ([`take_feature_notes`]).
    static FEATURE_NOTES: RefCell<Vec<FeatureNote>> = const { RefCell::new(Vec::new()) };
}

/// A typed note for the feature running on this thread: queue it only once the operation's
/// result is made.
pub(crate) fn feature_note(n: FeatureNote) {
    FEATURE_NOTES.with(|v| v.borrow_mut().push(n));
}

/// [`feature_note`] of a note on `b`, the body the operation took, with the place of each face
/// it names ([`FeatureNote::faces`]) kept as the warning's place ([`warning_at`]): the face of
/// `b`, by its index and with its outline, so the application shows where the note is without
/// reading its words (decision 86).
pub(crate) fn feature_note_on(b: &crate::Body, n: FeatureNote) {
    for face in n.faces() {
        warning_at(crate::failure::location::Site { face: Some(face), body: Some(b.clone()), ..Default::default() });
    }
    feature_note(n);
}

/// Runs `build`, giving each typed note it queues to `say`, which gives the note the feature shows
/// or none: for a caller that knows what the operation's length was asked for.
pub fn with_feature_notes<T>(build: impl FnOnce() -> T, say: impl FnMut(FeatureNote) -> Option<FeatureNote>) -> T {
    let before = take_feature_notes();
    let built = build();
    let new = take_feature_notes().into_iter().filter_map(say);
    FEATURE_NOTES.with(|v| *v.borrow_mut() = before.into_iter().chain(new).collect());
    built
}

/// A tapered extrusion's `EndedShort` warnings (scx PF7500) as typed notes, heights from its start.
pub(crate) fn ended_short(warnings: &[scx_brep::op::Warning]) {
    use scx_brep::op::{Ended, WarningKind};
    for w in warnings {
        let WarningKind::EndedShort { at: [x, y, z], reached, asked, what, .. } = w.kind else { continue };
        let what = match what {
            Ended::Arm => EndedWhat::Arm,
            Ended::Opening => EndedWhat::Opening,
            _ => EndedWhat::Part,
        };
        let at = solidcraft_values::Vec3::new(x.mm(), y.mm(), z.mm());
        feature_note(FeatureNote::EndedShort { at, reached: reached.map(|r| r.mm()), asked: asked.mm(), what });
    }
}

/// A loft's `LeaveAngleOff` warnings (scx PF8131) as typed notes, each with its place kept as the
/// warning's ([`warning_at`]): call it once the loft is made. scx gives one for every such end; one
/// off by less than its own zero for angles (a straight spline's, say) is not said. A loft that
/// narrows to a point between its sections says so too (scx PF7206), and what else scx warns of a
/// loft is said with it ([`crate::scx::warned`]).
pub(crate) fn loft_warnings(warnings: &[scx_brep::op::Warning]) {
    crate::scx::pinched_notice(warnings, "the loft narrows to a single point");
    for w in warnings {
        let scx_brep::op::WarningKind::LeaveAngleOff { last, by, at: [x, y, z] } = w.kind else { continue };
        if by.rad() <= scx_num::math::EFF_ZERO_RAD {
            continue;
        }
        let at = solidcraft_values::Vec3::new(x.mm(), y.mm(), z.mm());
        warning_at(crate::failure::location::Site::point(at));
        feature_note(FeatureNote::LoftAngleOff { last, by: by.rad(), at });
    }
    crate::scx::warned::say("loft", None, warnings, |k| {
        matches!(k, scx_brep::op::WarningKind::LeaveAngleOff { .. } | scx_brep::op::WarningKind::Pinched { .. })
    });
}

/// The typed notes of the operations on this thread since the last call, taken: the feature that
/// ran them shows them. A feature clears them before it starts.
pub fn take_feature_notes() -> Vec<FeatureNote> {
    FEATURE_NOTES.with(|v| std::mem::take(&mut *v.borrow_mut()))
}

/// An operation built a valid body but not all of its ask: a pick no geometry honours
/// (decision 29, scx PF3114). The feature that ran it shows `why`.
pub(crate) fn notice(why: String) {
    log::info!("feature notice: {why}");
    NOTICES.with(|n| n.borrow_mut().push(why));
}

/// [`notice`] with the places it names ([`warning_at`]), unless this feature said the same words
/// already: a feature of several steps can meet one warning at each.
pub(crate) fn notice_once(why: String, sites: Vec<crate::failure::location::Site>) {
    if NOTICES.with(|n| n.borrow().contains(&why)) {
        return;
    }
    sites.into_iter().for_each(warning_at);
    notice(why);
}

/// The notices of the operations on this thread since the last call, taken: for the feature
/// that ran them to show (decision 29). A feature clears them before it starts.
pub fn take_feature_notices() -> Vec<String> {
    NOTICES.with(|n| std::mem::take(&mut *n.borrow_mut()))
}

/// Where a warning the feature running on this thread says is (decision 86): the place of the
/// words it appends to its warning, said alongside them, as data. The feature takes them with
/// [`take_warning_places`]; nothing is matched by words.
pub fn warning_at(at: impl Into<crate::failure::location::FailureLocation>) {
    let at = at.into();
    if !at.is_empty() {
        WARNING_PLACES.with(|p| p.borrow_mut().push(at));
    }
}

/// `words`, a warning (or part of one) that says a place, with that place kept for the feature
/// running on this thread ([`warning_at`]): what a warning that names a point is made with.
#[must_use]
pub fn warned_at(words: String, at: impl Into<crate::failure::location::FailureLocation>) -> String {
    warning_at(at);
    words
}

/// The places of the warnings said on this thread since the last call ([`warning_at`]), taken:
/// a feature clears them before it starts, and its result takes the first.
pub fn take_warning_places() -> Vec<crate::failure::location::FailureLocation> {
    WARNING_PLACES.with(|p| std::mem::take(&mut *p.borrow_mut()))
}

/// What `f` notes on this thread ([`notice`], [`warning_at`]), taken from it and returned with
/// its result; what was noted before stays noted. For a feature that runs part of its work on
/// another thread ([`crate::map_on_threads`]): a notice there is noted on that thread, which the
/// feature never reads, so the part returns its notes and the feature notes them again
/// ([`renote`]) on its own.
pub fn noted<R>(f: impl FnOnce() -> R) -> (R, FeatureNotes) {
    let before = FeatureNotes { notices: take_feature_notices(), places: take_warning_places() };
    let r = f();
    let own = FeatureNotes { notices: take_feature_notices(), places: take_warning_places() };
    renote(before);
    (r, own)
}

/// Notices and warning places taken from a run ([`noted`]).
#[derive(Clone, Debug, Default)]
pub struct FeatureNotes {
    /// The notices' words ([`notice`]).
    pub notices: Vec<String>,
    /// The warnings' places ([`warning_at`]).
    pub places: Vec<crate::failure::location::FailureLocation>,
}

/// `notes` noted again on this thread, as said there.
pub fn renote(notes: FeatureNotes) {
    NOTICES.with(|n| n.borrow_mut().extend(notes.notices));
    WARNING_PLACES.with(|p| p.borrow_mut().extend(notes.places));
}

thread_local! {
    /// The `not certified` lines of the files the writers on this thread wrote
    /// ([`take_export_provenance`]).
    static EXPORT_PROVENANCE: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// A writer wrote a file that says what in it is not certified (scx's `Provenance`, its
/// `not certified: ..` lines; research 105 §5.3): kept for the export to report.
pub(crate) fn note_export_provenance(lines: Vec<String>) {
    if !lines.is_empty() {
        EXPORT_PROVENANCE.with(|p| p.borrow_mut().extend(lines));
    }
}

/// The `not certified` lines of the files written on this thread since the last call, taken:
/// empty when every body written was certified.
pub fn take_export_provenance() -> Vec<String> {
    EXPORT_PROVENANCE.with(|p| std::mem::take(&mut *p.borrow_mut()))
}

/// The words a step's refusal has when the check refuses its result.
const REFUSES_RESULT: &str = "the check refuses the result:";

/// Whether `err` is a step refusal caused solely by the check rejecting the result (the
/// operation itself succeeded).
pub fn is_result_only_check_refusal(err: &KernelError) -> bool {
    err.failed_words().is_some_and(|msg| msg.contains(REFUSES_RESULT))
}

/// The kernel's full check of a body a feature keeps, once a step of the feature left its check
/// to the end: an error with the check's reason unless it passes. A mesh body has nothing to
/// check.
pub fn check_kept(body: &Body) -> Result<()> {
    check_kept_since(body, None)
}

/// [`check_kept`] of `body`, which the feature made from `base` (its body of the same name before
/// the feature): the edge gaps are asked only of the edges the feature changed
/// ([`held_check_since`]). With no `base` (a body the feature made new) it is [`check_kept`].
pub fn check_kept_since(body: &Body, base: Option<&Body>) -> Result<()> {
    if body.is_mesh() {
        return Ok(());
    }
    verdict("check", held_check_since(body, base.filter(|b| !b.is_mesh())))
}

/// The check a feature runs at its end ([`check_kept_since`]), of `made`, which step `what` made from
/// `body`, run now.
pub(crate) fn check_made(what: &str, made: &Body, body: &Body) -> Result<()> {
    verdict(what, held_check_since(made, Some(body)))
}

/// What [`check_kept`] makes of the check of what step `what` made.
fn verdict(what: &str, check: Result<Verdict>) -> Result<()> {
    match check? {
        Verdict::Valid => Ok(()),
        // Where the check failed the body, as the refusal's place (decision 86).
        Verdict::Refused(detail, site) => {
            log::warn!("{what}: {REFUSES_RESULT} {detail}");
            let said = format!("{what}: {REFUSES_RESULT} {}", in_words(&detail));
            Err(match site {
                Some(site) => match site.point {
                    Some(p) => KernelError::Failed(format!("{said}, the first near {}", crate::text::point_text(p))).at(*site),
                    None => KernelError::Failed(said).at(*site),
                },
                None => KernelError::Failed(said),
            })
        }
    }
}

/// The findings of a check, one `Kind: detail` each a line, in a user's words: each sort of fault once,
/// in the order found. The kernel's own names and numbers go to the log.
fn in_words(findings: &str) -> String {
    let mut said: Vec<&str> = Vec::new();
    for line in findings.lines() {
        let words = match line.split([':', ' ', '{']).next().unwrap_or_default() {
            "FacesCross" => "two faces cross",
            "ShellsTouch" => "two parts of the boundary touch where no edge joins them",
            "LoopsCross" => "the edges round a face cross",
            "EdgesOverlap" | "EdgesWithinCoincidence" | "EdgeAlongChain" => "two edges lie on each other",
            "VerticesWithinCoincidence" => "two corners lie on each other",
            "FaceFolds" => "a face folds over itself",
            "FacePinched" => "a face is pinched to a point",
            "Slit" => "a face is cut open along an edge",
            "SurfaceFlaw" => "a face has a crease, a point or a cusp in it",
            "CurveShape" | "TrimShape" => "an edge has a kink in it",
            "EdgeOffFace" | "PcurveOffEdge" => "an edge doesn't lie on its face",
            "VertexOffEdge" => "an edge doesn't end at its corner",
            "DegenerateEdge" => "an edge is too short",
            "WideVertex" | "WideEdge" | "LooseEdge" | "TubeNotClear" => "an edge or corner doesn't fit closely enough",
            "NotSolid" | "InsideOut" | "ShellMisplaced" | "LoopNotNested" | "OddEuler" | "RadialOrder" => "its faces don't close into a solid",
            _ => "it isn't sound",
        };
        if !said.contains(&words) {
            said.push(words);
        }
    }
    said.join("; ")
}

#[cfg(test)]
mod words_tests {
    use super::in_words;

    /// A check's findings are said once each, without the kernel's names for them.
    #[test]
    fn findings_are_said_in_words_once_each() {
        let found = "SurfaceFlaw: SurfaceFlaw { face: FaceId(0), flaw: Crease { axis: U, knot: 1.0 } }\n\
                     CurveShape: CurveShape { edge: EdgeId(0), test: Kink, at: 1.0 }\n\
                     CurveShape: CurveShape { edge: EdgeId(1), test: Kink, at: 1.0 }";
        assert_eq!(in_words(found), "a face has a crease, a point or a cusp in it; an edge has a kink in it");
        assert_eq!(in_words("SomethingNew: SomethingNew { x: 1 }"), "it isn't sound");
    }
}

/// The sweeps among a feature's tools that fold through themselves at a bend of the path
/// ([`noted_folds`]), kept to say why an operation with them failed (main's #38767).
#[derive(Clone, Debug)]
pub struct NotedFolds {
    /// The first one's words and the place they name ([`crate::folded_sweep_said`]).
    folded: Option<(String, crate::failure::location::Placed)>,
}

impl NotedFolds {
    /// Why an operation with the tools failed, where one of them folds through itself
    /// ([`crate::folded_sweep_words`]); `None` where none does.
    #[must_use]
    pub fn refusal(&self) -> Option<KernelError> {
        self.folded.clone().map(|(why, at)| KernelError::Invalid(why).at(at))
    }
}

/// The sweeps of `bodies` that fold through themselves ([`Body::is_folded_sweep`]).
pub fn noted_folds<'a>(bodies: impl IntoIterator<Item = &'a Body>) -> NotedFolds {
    let words = |b: &Body| crate::folded_sweep_said(b).unwrap_or_else(|| (crate::FOLDED_SWEEP.into(), Default::default()));
    NotedFolds { folded: bodies.into_iter().find(|b| b.is_folded_sweep()).map(words) }
}

/// The largest distance between two points of `body` that should coincide (an edge's end and
/// its vertex, a use's curve and its edge), as the shared check measures it
/// (`scx_check::largest_gap`, from a fixed set of samples: a lower bound on the true largest gap);
/// `None` for a body with no edge.
///
/// # Errors
/// A mesh body, which has no exact edges.
pub fn largest_gap(body: &Body) -> std::result::Result<Option<f64>, String> {
    let brep = body.scx().map_err(|e| e.to_string())?;
    Ok(scx_check::largest_gap(brep).map(|g| g.gap))
}

/// What the kernel's check of a body found ([`failing_check`]): it passed, it failed, or it did
/// not run on the body. A check that did not run did not pass.
#[derive(Clone, Debug, PartialEq)]
pub enum Checked {
    /// The check ran and passed.
    Passed,
    /// The check ran and failed: what it found.
    Failed(CheckFailure),
    /// The check did not run on the body: why.
    NotChecked(NotChecked),
}

/// Why the kernel's check did not run on a body ([`Checked::NotChecked`]).
#[derive(Clone, Debug, PartialEq)]
pub enum NotChecked {
    /// A mesh body: the check is of a B-rep, and does not apply.
    Mesh,
    /// The kernel refuses to check the body outright: why, as it words it.
    Refused(String),
}

impl std::fmt::Display for NotChecked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NotChecked::Mesh => write!(f, "not applicable: a mesh body has no B-rep for the kernel's check"),
            NotChecked::Refused(why) => write!(f, "not checked: the kernel refuses the body ({why})"),
        }
    }
}

impl std::fmt::Display for Checked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Checked::Passed => write!(f, "the kernel's check passes it"),
            Checked::Failed(failure) => write!(f, "the kernel's check fails it: {failure}"),
            Checked::NotChecked(why) => write!(f, "{why}"),
        }
    }
}

impl Checked {
    /// The check's failure, when it ran and failed.
    pub fn failure(&self) -> Option<&CheckFailure> {
        match self {
            Checked::Failed(failure) => Some(failure),
            Checked::Passed | Checked::NotChecked(_) => None,
        }
    }

    /// [`Checked::failure`], taken.
    pub fn into_failure(self) -> Option<CheckFailure> {
        match self {
            Checked::Failed(failure) => Some(failure),
            Checked::Passed | Checked::NotChecked(_) => None,
        }
    }

    /// Whether the check ran and passed. A check that did not run did not pass.
    pub fn passed(&self) -> bool {
        matches!(self, Checked::Passed)
    }

    /// The check as a step that keeps a result only once it passes reads it: `None` when it
    /// passed, the failure when it failed, and the error why when it did not run on a B-rep, so
    /// the step does not take an unchecked result as verified. A mesh body reads `None`: the
    /// check does not apply to it.
    ///
    /// # Errors
    /// [`KernelError::Failed`] when the check did not run on a B-rep.
    pub fn gate(self) -> Result<Option<CheckFailure>> {
        match self {
            Checked::Passed | Checked::NotChecked(NotChecked::Mesh) => Ok(None),
            Checked::Failed(failure) => Ok(Some(failure)),
            Checked::NotChecked(why @ NotChecked::Refused(_)) => Err(KernelError::Failed(format!("the kernel's check did not run: {why}"))),
        }
    }
}

/// The kernel's check of a body: [`Checked::Passed`], [`Checked::Failed`] with what it fails, or
/// [`Checked::NotChecked`] for a mesh body. A check that cannot run is the error why. The token
/// over this thread's work stops it.
pub fn failing_check(body: &Body) -> Result<Checked> {
    if body.is_mesh() {
        return Ok(Checked::NotChecked(NotChecked::Mesh));
    }
    Ok(match held_check(body)? {
        Verdict::Valid => Checked::Passed,
        Verdict::Refused(detail, _) => CheckFailure::of(&detail).map_or(Checked::Passed, Checked::Failed),
    })
}

/// What the check failed in a body: how many findings, and each kind of finding, with how many
/// times. Shown in a line ([`std::fmt::Display`]): `3 failed tests: FacesCross (×2); OpenEdge`,
/// in the order the check first reported them. Each finding's own values stay in the check's
/// text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckFailure {
    /// Findings, as the check counts them.
    pub failures: usize,
    /// The kinds of finding, each once, in the order the check first reported them.
    pub tests: Vec<FailedTest>,
}

/// One kind of finding the check made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FailedTest {
    /// The finding's kind as the check names it (`FacesCross`).
    pub name: String,
    /// The test's number, when the check gives one (scx's does not).
    pub number: Option<u32>,
    /// The kinds of entity it failed on, when the check names them (scx's does not).
    pub owners: Vec<String>,
    /// How many times it was found.
    pub times: usize,
}

impl CheckFailure {
    /// The failure a check's text reports (`Kind: detail` per line), `None` when it has none.
    pub fn of(detail: &str) -> Option<CheckFailure> {
        let mut tests: Vec<FailedTest> = Vec::new();
        let mut failures = 0;
        for line in detail.lines().map(str::trim).filter(|l| !l.is_empty()) {
            failures += 1;
            let name = line.split_once(':').map_or(line, |(k, _)| k.trim());
            match tests.iter_mut().find(|t| t.name == name) {
                Some(t) => t.times += 1,
                None => tests.push(FailedTest { name: name.to_string(), number: None, owners: Vec::new(), times: 1 }),
            }
        }
        (failures > 0).then_some(CheckFailure { failures, tests })
    }
}

impl std::fmt::Display for CheckFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = if self.failures == 1 { "" } else { "s" };
        write!(f, "{} failed test{s}: ", self.failures)?;
        for (i, t) in self.tests.iter().enumerate() {
            let sep = if i == 0 { "" } else { "; " };
            if t.times > 1 { write!(f, "{sep}{} (×{})", t.name, t.times)? } else { write!(f, "{sep}{}", t.name)? }
        }
        Ok(())
    }
}

/// [`check_kept`] of a body, ready to run on another thread ([`detach_kept`]), under the token
/// of the work that detached it: stopping that work stops the check too.
pub struct KeptCheck(Option<Box<Body>>, Option<Box<Body>>, Option<crate::stop::Stop>);

/// [`check_kept`] of `body`, detached from it: a clone of the body (which shares the kernel's
/// body) is taken now, so the check can run on another thread beside the operations after it
/// ([`KeptCheck::run`]).
pub fn detach_kept(body: &Body) -> KeptCheck {
    detach_kept_since(body, None)
}

/// [`check_kept_since`] of `body` from `base`, detached as [`detach_kept`] detaches it: clones of
/// both (which share their kernel's bodies) are taken now.
pub fn detach_kept_since(body: &Body, base: Option<&Body>) -> KeptCheck {
    let stop = crate::stop::current();
    if body.is_mesh() {
        return KeptCheck(None, None, stop);
    }
    KeptCheck(Some(Box::new(body.clone())), base.map(|b| Box::new(b.clone())), stop)
}

impl KeptCheck {
    /// The check: [`check_kept`]'s result for the body it was detached from.
    pub fn run(self) -> Result<()> {
        let KeptCheck(kept, base, stop) = self;
        crate::stop::scoped(stop, || kept.map_or(Ok(()), |body| check_kept_since(&body, base.as_deref())))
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
    /// check beside the evaluation): stopping the work stops the check.
    #[test]
    fn a_detached_check_stops_with_the_work_that_detached_it() {
        let body = crate::cylinder(solidcraft_values::Vec3::new(0.0, 0.0, 0.0), solidcraft_values::Vec3::Z, 3.0, 10.0).unwrap();
        let stop = crate::stop::Stop::new();
        let detached = stop.within(|| detach_kept(&body));
        stop.stop();
        let r = crate::par::kernel_thread("check").spawn(move || detached.run()).unwrap().join().unwrap();
        assert!(r.as_ref().is_err_and(|e| e.to_string().contains("ancel")), "{r:?}");
        let free = crate::stop::Stop::new();
        let detached = free.within(|| detach_kept(&body));
        assert!(detached.run().is_ok(), "a token never stopped changes nothing");
    }

    #[test]
    fn the_mode_reaches_the_kernels_worker_threads() {
        let items = [0, 1, 2, 3];
        let (on_threads, deferred) = validating(Validation::EachFeature, || crate::par::map_on_threads(&items, 4, |_| step()));
        assert_eq!(on_threads, vec![Some(Step::Defer); 4]);
        assert!(deferred);
    }

    /// Valid cylinders far from the origin and across small, typical and large diameters joined
    /// onto a box pass the check under both `EachStep` and `EachFeature` (inline and detached).
    #[test]
    fn valid_cylinders_pass_the_check() {
        use solidcraft_values::Vec3;
        let far_base = Vec3::new(0.0, -1.0e6, 2.0e5);
        for mode in [Validation::EachStep, Validation::EachFeature] {
            let (cyl, _) = validating(mode, || crate::cylinder(far_base, Vec3::Z, 6.0, 25.0));
            let cyl = cyl.unwrap_or_else(|e| panic!("far cylinder under {mode:?}: {e}"));
            if mode == Validation::EachFeature {
                check_kept(&cyl).unwrap_or_else(|e| panic!("far cylinder check_kept: {e}"));
                detach_kept(&cyl).run().unwrap_or_else(|e| panic!("far cylinder detach_kept: {e}"));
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

    /// Valid spheres far from the origin across small, typical and large diameters pass the
    /// check under both `EachStep` and `EachFeature` (inline and detached).
    #[test]
    fn valid_spheres_pass_the_check() {
        use solidcraft_values::Vec3;
        let center = Vec3::new(0.0, 0.0, 6000.0);
        for diameter in [0.2_f64, 20.0, 5000.0] {
            let radius = diameter / 2.0;
            for mode in [Validation::EachStep, Validation::EachFeature] {
                let (ball, _) = validating(mode, || crate::sphere(center, radius));
                let ball = ball.unwrap_or_else(|e| panic!("sphere diameter {diameter} under {mode:?}: {e}"));
                if mode == Validation::EachFeature {
                    check_kept(&ball).unwrap_or_else(|e| panic!("sphere diameter {diameter} check_kept: {e}"));
                    detach_kept(&ball).run().unwrap_or_else(|e| panic!("sphere diameter {diameter} detach_kept: {e}"));
                }
            }
        }
    }

    /// A feature's result checked against the body it started from (`scx_check::check_edit`):
    /// a pin joined onto a plate passes, inline and detached; a body checked against itself
    /// (nothing changed) passes; and a detached check from its base still stops with its work.
    #[test]
    fn a_result_checked_against_its_start_passes_and_stops_with_its_work() {
        use solidcraft_values::Vec3;
        let plate = crate::box_solid(Vec3::ZERO, Vec3::new(80.0, 50.0, 10.0)).unwrap();
        let pin = crate::cylinder(Vec3::new(40.0, 25.0, 10.0), Vec3::Z, 6.0, 20.0).unwrap();
        let joined = crate::boolean(&plate, &pin, crate::BoolOp::Union).unwrap().unwrap();
        check_kept_since(&joined, Some(&plate)).unwrap_or_else(|e| panic!("join against its plate: {e}"));
        detach_kept_since(&joined, Some(&plate)).run().unwrap_or_else(|e| panic!("detached: {e}"));
        check_kept_since(&joined, Some(&joined)).unwrap_or_else(|e| panic!("unchanged: {e}"));
        let stop = crate::stop::Stop::new();
        let detached = stop.within(|| detach_kept_since(&joined, Some(&plate)));
        stop.stop();
        let r = detached.run();
        assert!(r.as_ref().is_err_and(|e| e.to_string().contains("ancel")), "{r:?}");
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
    fn a_failure_names_each_kind_once_with_its_count() {
        let f = CheckFailure::of("FacesCross: a\nOpenEdge: b\nFacesCross: c").unwrap();
        assert_eq!(f.failures, 3);
        assert_eq!(f.to_string(), "3 failed tests: FacesCross (×2); OpenEdge");
        assert!(CheckFailure::of("").is_none());
        let refusal = verdict("boolean", Ok(Verdict::Refused("FacesCross: a".into(), None))).unwrap_err();
        assert!(is_result_only_check_refusal(&refusal), "{refusal}");
        assert!(!is_result_only_check_refusal(&KernelError::Failed("boolean: operation failed".into())));
    }
}
