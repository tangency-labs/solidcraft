//! Healing a part's tolerance-scale defects, the ones SMLib's full check fails on an imported
//! part (edges shorter than their tolerance, the sliver faces between two edges that lie
//! within tolerance of each other, curve pieces of no length, or over-wide edge and vertex
//! tolerances): solidcore-ops' heal, which
//! decides every edit on a certified bound, grows no tolerance, and keeps its result only
//! when the check of it fails fewer tests and no new kind ([`solidcore_ops::heal`]). Run when
//! a STEP part is read and by Repair.
//!
//! solidcore-ops decides on its check of the healed body it holds; what the part becomes is
//! that body's record brought into SMLib ([`Body::from_record`]), which is not the same body
//! bit for bit. So the body kept is checked again as it is kept, by SMLib
//! ([`crate::validation::failing_check`]), and stands only when SMLib takes it, and its check
//! fails fewer tests than the check that decided the heal and no kind of test more often, and
//! the same against SMLib's own check of the body as it was (when the healed body still fails
//! some test: one that passes is better than any). An import has already run that check on the
//! part it heals, and hands it over ([`heal_given_check`]) rather than have it run again.
//!
//! Whether imports and Repair heal at all is the app's preference
//! ([`set_heals_tolerance_defects`]): on by default; off, an import keeps a part its check
//! fails as read (with the check's warning) and Repair starts from the part as it is, as
//! before the heal.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::marker::PhantomData;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::body::Body;
use crate::validation::CheckFailure;
use crate::{KernelError, Result};

/// Whether imports and Repair heal tolerance-scale defects ([`heals_tolerance_defects`]).
static HEALS: AtomicBool = AtomicBool::new(true);

thread_local! {
    /// The preference a test holds on this thread ([`heal_preference_for_tests`]), in place of
    /// [`HEALS`]: `None` unless one is held, so always in the app.
    static HELD: Cell<Option<bool>> = const { Cell::new(None) };
}

/// Whether a STEP read from now on heals the parts SMLib's check fails, and Repair heals a part
/// first (as the app sets [`crate::RepairOptions::heal_first`]): the preference
/// `heal_tolerance_defects`, on unless [`set_heals_tolerance_defects`] turned it off.
pub fn heals_tolerance_defects() -> bool {
    HELD.with(Cell::get).unwrap_or_else(|| HEALS.load(Ordering::Relaxed))
}

/// Heal (`true`, the default) or keep as read the parts of the STEP files read from now on, and
/// have Repair heal first or not ([`heals_tolerance_defects`]). A read already done keeps what it
/// was read with: the cache of recent reads keeps the two apart. On a thread where a test holds
/// the preference ([`heal_preference_for_tests`]) it turns that thread's alone.
pub fn set_heals_tolerance_defects(on: bool) {
    let held = HELD.with(|h| {
        let held = h.get().is_some();
        if held {
            h.set(Some(on));
        }
        held
    });
    if !held {
        HEALS.store(on, Ordering::Relaxed);
    }
}

/// Holds the tolerance heal preference for a test that turns it ([`heal_preference_for_tests`]),
/// on the test's own thread; the thread has the preference it had before when it drops.
#[doc(hidden)]
pub struct HealPreferenceForTests {
    before: Option<bool>,
    /// Held by the thread it turns.
    _thread: PhantomData<*const ()>,
}

impl Drop for HealPreferenceForTests {
    fn drop(&mut self) {
        HELD.with(|h| h.set(self.before));
    }
}

/// For tests that turn the preference: sets it to `on` for the calling thread alone (turn it
/// again with [`set_heals_tolerance_defects`] while held). Under `cargo test` a crate's tests
/// run on threads of one process, and a test turning the process's switch changed the
/// evaluations of the tests running beside it (their cost tests saw work no change asked
/// for). The kernel reads the preference on the thread a read or Repair starts on, and its
/// workers take it from there, so the whole of the test's work sees what it holds.
#[doc(hidden)]
pub fn heal_preference_for_tests(on: bool) -> HealPreferenceForTests {
    let before = HELD.with(|h| h.replace(Some(on)));
    HealPreferenceForTests { before, _thread: PhantomData }
}

/// The calling thread's held heal preference override (`None` outside tests that hold one),
/// so worker threads started by [`crate::par::map_on_threads`] inherit the same setting.
pub(crate) fn held_current() -> Option<bool> {
    HELD.with(Cell::get)
}

/// Run `f` with this thread's held heal preference set to `held`, restoring it on exit.
pub(crate) fn within_held<R>(held: Option<bool>, f: impl FnOnce() -> R) -> R {
    let before = HELD.with(|h| h.replace(held));
    struct Restore(Option<bool>);
    impl Drop for Restore {
        fn drop(&mut self) {
            HELD.with(|h| h.set(self.0));
        }
    }
    let _restore = Restore(before);
    f()
}

/// What [`heal_tolerance_defects`] did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ToleranceHeal {
    /// Edges whose tolerance tightened around their original curves.
    pub tightened_edges: usize,
    /// Vertices whose tolerance tightened around their original points.
    pub tightened_vertices: usize,
    /// Edges squeezed into one of their vertices.
    pub squeezed_edges: usize,
    /// Edges re-ended at a vertex a squeeze kept.
    pub re_ended_edges: usize,
    /// Sliver faces between two coincident edges removed.
    pub collapsed_faces: usize,
    /// Consecutive coincident edge hairpins folded.
    pub folded_hairpins: usize,
    /// Valid-length edges whose degenerate UV trims were rebuilt.
    pub rebuilt_trims: usize,
    /// Pieces of no length cut out of edge curves.
    pub cut_pieces: usize,
    /// The largest certified distance any of those edits moved the part's boundary, mm.
    pub largest_bound: f64,
    /// Failed tests of the check before (the one that decided the heal) and after (SMLib's
    /// check of the healed body as kept).
    pub failed: [usize; 2],
    /// For each face of the healed part, the face of the part it was.
    pub face_source: Vec<usize>,
    /// SMLib's check of the healed body as kept ([`crate::validation::failing_check`]): what
    /// it fails, `None` when it passes. A caller that checks the same body reads it here
    /// rather than checking again.
    pub check: Option<CheckFailure>,
}

impl ToleranceHeal {
    /// The heal in a line, for an import note or a repair report.
    pub fn summary(&self) -> String {
        let mut done = Vec::new();
        if self.tightened_edges > 0 {
            done.push(format!("tolerances tightened on {} edges and {} vertices", self.tightened_edges, self.tightened_vertices));
        }
        if self.squeezed_edges > 0 {
            done.push(format!("{} edges shorter than their tolerance collapsed into their vertices", self.squeezed_edges));
        }
        if self.collapsed_faces > 0 {
            done.push(format!("{} sliver faces between coincident edges removed", self.collapsed_faces));
        }
        if self.folded_hairpins > 0 {
            done.push(format!("{} coincident edge hairpins folded", self.folded_hairpins));
        }
        if self.rebuilt_trims > 0 {
            done.push(format!("{} degenerate UV trims rebuilt", self.rebuilt_trims));
        }
        if self.cut_pieces > 0 {
            done.push(format!("{} curve pieces of no length cut out", self.cut_pieces));
        }
        format!(
            "{} (nothing moved more than {:.2e} mm; no tolerance raised); SMLib's check fails {} tests, was {}",
            done.join(", "),
            self.largest_bound,
            self.failed[1],
            self.failed[0]
        )
    }
}

/// Why [`heal_tolerance_defects`] gave no answer ([`KernelError::Heal`]): the interface's.
pub use solidcraft_kernel_api::HealFailure;

/// `body` healed of its tolerance-scale defects (module docs) and what was done, or `None`
/// when there is nothing the heal can prove or its result would not be better (the body as it
/// is then stands). A mesh body, or one solidcore cannot convert, is `None`. So is a healed
/// body SMLib refuses, or whose SMLib check (module docs) fails as many tests as the check
/// that decided the heal, or some kind of test more often.
///
/// The heal runs under the token over this thread's work ([`solidcraft_smlib::stop::token`]),
/// which solidcore-ops polls in its kernel's long loops, as SMLib's own calls do: work stopped
/// part way stops in the heal too.
///
/// # Errors
/// [`KernelError::Heal`]: [`HealFailure::Stopped`] when the token stops it,
/// [`HealFailure::CouldNotRun`] for the heal's other failures, and for SMLib's check of the
/// healed body that cannot run; [`KernelError::Internal`] for a panic in it; and the healed
/// record's. A failure met while the token is stopped is [`HealFailure::Stopped`], whatever
/// failed: as the import's check takes it.
pub fn heal_tolerance_defects(body: &Body) -> Result<Option<(Body, ToleranceHeal)>> {
    heal_given_check(body, None)
}

/// [`heal_tolerance_defects`], given SMLib's check of `body` when the caller has already run it
/// on this very body: `own` is what [`crate::validation::failing_check`] of `body` found failing
/// (`None`: not known, so it is run here when the heal needs it). A STEP import passes the
/// check it ran on the part, which would otherwise be run again here on the same body: the
/// heal decides the same either way, with one check fewer.
///
/// # Errors
/// As [`heal_tolerance_defects`].
pub(crate) fn heal_given_check(body: &Body, own: Option<&CheckFailure>) -> Result<Option<(Body, ToleranceHeal)>> {
    let Some(form) = body.ops_body() else {
        return Ok(None);
    };
    let (ops, order) = &*form;
    let heal = || solidcore_ops::heal::heal_tolerance_defects(ops, order);
    let healed = match solidcraft_smlib::stop::token() {
        Some(token) => solidcore_ops::cancel::within(&token, heal),
        None => heal(),
    };
    let (healed, report) = healed.map_err(|e| match e {
        solidcore_ops::Error::Cancelled => KernelError::Heal(HealFailure::Stopped),
        // a panic the session caught stays the kernel's internal error, as SMLib's do
        solidcore_ops::Error::Internal(m) => KernelError::Internal(format!("heal: {m}")),
        _ if stopped() => KernelError::Heal(HealFailure::Stopped),
        e => KernelError::Heal(HealFailure::CouldNotRun(e.to_string())),
    })?;
    let Some(healed) = healed else {
        log::debug!(target: "repair", "tolerance heal not kept: {:?} ({} refused: {:?})", report.why_not, report.refused.len(), report.refused);
        return Ok(None);
    };
    // A healed body comes with the check that decided it (solidcore-ops checks the body only
    // when its heal proved an edit, and always then).
    let Some(before) = report.before.as_ref() else {
        log::debug!(target: "repair", "tolerance heal not kept: no check of the body decided it");
        return Ok(None);
    };
    // the healed part keeps the part's sticky veto on regularizing its faces
    let out = Body::from_record(healed.record)?.with_color(body.color()).inherit_regularization_protection(body);
    // The body kept is SMLib's of the healed record, not the body solidcore-ops checked: it
    // stands only on its own check.
    if let Some(refused) = out.smlib_refusal() {
        log::debug!(target: "repair", "tolerance heal not kept: SMLib refuses the healed body: {}", refused.why);
        return Ok(None);
    }
    let check = crate::validation::failing_check(&out).map_err(|e| match e {
        e @ KernelError::Internal(_) => e,
        _ if stopped() => KernelError::Heal(HealFailure::Stopped),
        e => KernelError::Heal(HealFailure::CouldNotRun(format!("SMLib's check of the healed body: {e}"))),
    })?;
    if let Some(why) = worse(before, check.as_ref()) {
        log::debug!(target: "repair", "tolerance heal not kept: {why}");
        return Ok(None);
    }
    // The deciding check above is solidcore-ops' of the body it converted. SMLib's own check of
    // the body as it is must be bettered as well: a heal is kept only when both say so. A
    // caller that already checked the body gave that check (`own`); else it is run now.
    if check.is_some() {
        let checked;
        let own = match own {
            Some(own) => Some(own),
            None => {
                checked = crate::validation::failing_check(body).map_err(|e| match e {
                    e @ KernelError::Internal(_) => e,
                    _ if stopped() => KernelError::Heal(HealFailure::Stopped),
                    e => KernelError::Heal(HealFailure::CouldNotRun(format!("SMLib's check of the body: {e}"))),
                })?;
                checked.as_ref()
            }
        };
        if let Some(why) = own.map_or(Some("SMLib's check passes the body".to_string()), |own| worse_than(own, check.as_ref())) {
            log::debug!(target: "repair", "tolerance heal not kept: {why}");
            return Ok(None);
        }
    }
    let heal = ToleranceHeal {
        tightened_edges: report.tightened_edges,
        tightened_vertices: report.tightened_vertices,
        squeezed_edges: report.squeezed_edges,
        re_ended_edges: report.re_ended_edges,
        collapsed_faces: report.collapsed_faces,
        folded_hairpins: report.folded_hairpins,
        rebuilt_trims: report.rebuilt_trims,
        cut_pieces: report.cut_pieces,
        largest_bound: report.largest_bound,
        failed: [before.failures, check.as_ref().map_or(0, |c| c.failures)],
        face_source: healed.face_source,
        check,
    };
    Ok(Some((out, heal)))
}

/// What [`heal_curve_cusps`] did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CurveCuspHeal {
    /// 3D edge curves trimmed to their edge intervals.
    pub trimmed_edges: usize,
    /// Edges split at interior cusps or sharp ends.
    pub split_edges: usize,
    /// Edges whose 3D curves were smoothly refitted within tolerance.
    pub refit_edges: usize,
    /// 2D UV trim curves rebuilt smoothly within tolerance.
    pub healed_trims: usize,
    /// Largest certified gap between a rebuilt UV trim and its 3D edge curve, mm.
    pub largest_gap: f64,
    /// Failed tests before (the deciding check) and after (SMLib's check of the healed body).
    pub failed: [usize; 2],
    /// For each face of the healed part, the face of the part it was.
    pub face_source: Vec<usize>,
    /// SMLib's check of the healed body as kept (`None` when it passes).
    pub check: Option<CheckFailure>,
}

impl CurveCuspHeal {
    /// The curve-cusp heal in a line, for an import note or a repair report.
    pub fn summary(&self) -> String {
        let mut done = Vec::new();
        if self.trimmed_edges > 0 {
            done.push(format!("{} edge curves trimmed", self.trimmed_edges));
        }
        if self.split_edges > 0 {
            done.push(format!("{} cusp edges split", self.split_edges));
        }
        if self.refit_edges > 0 {
            done.push(format!("{} cusp edges refitted within tolerance", self.refit_edges));
        }
        if self.healed_trims > 0 {
            done.push(format!("{} UV trims rebuilt", self.healed_trims));
        }
        format!(
            "{} (max trim gap {:.2e} mm; no tolerance raised); SMLib's check fails {} tests, was {}",
            done.join(", "),
            self.largest_gap,
            self.failed[1],
            self.failed[0]
        )
    }
}

/// Heals B-spline curve cusps (`SmBSplineCurve::Test #13` and `#14`) on `body` without raising any
/// edge, vertex, or face tolerance, returning `None` when nothing can be healed or SMLib's check
/// is not strictly improved.
///
/// # Errors
/// [`KernelError::Heal`], [`KernelError::Internal`], and body conversion errors.
pub fn heal_curve_cusps(body: &Body) -> Result<Option<(Body, CurveCuspHeal)>> {
    heal_curve_cusps_given_check(body, None)
}

/// [`heal_curve_cusps`], reusing `own` (`crate::validation::failing_check(body)`) when the
/// caller already ran SMLib's check.
///
/// # Errors
/// As [`heal_curve_cusps`].
pub(crate) fn heal_curve_cusps_given_check(body: &Body, own: Option<&CheckFailure>) -> Result<Option<(Body, CurveCuspHeal)>> {
    let Some(form) = body.ops_body() else {
        return Ok(None);
    };
    let (ops, order) = &*form;
    let heal = || solidcore_ops::heal::heal_curve_cusps(ops, order);
    let healed = match solidcraft_smlib::stop::token() {
        Some(token) => solidcore_ops::cancel::within(&token, heal),
        None => heal(),
    };
    let (healed, report) = healed.map_err(|e| match e {
        solidcore_ops::Error::Cancelled => KernelError::Heal(HealFailure::Stopped),
        solidcore_ops::Error::Internal(m) => KernelError::Internal(format!("curve cusp heal: {m}")),
        _ if stopped() => KernelError::Heal(HealFailure::Stopped),
        e => KernelError::Heal(HealFailure::CouldNotRun(e.to_string())),
    })?;
    let Some(healed) = healed else {
        log::debug!(target: "repair", "curve cusp heal not kept: {:?}", report.why_not);
        return Ok(None);
    };
    let Some(before) = report.before.as_ref() else {
        log::debug!(target: "repair", "curve cusp heal not kept: no check decided it");
        return Ok(None);
    };
    let out = Body::from_record(healed.record)?.with_color(body.color()).inherit_regularization_protection(body);
    if let Some(refused) = out.smlib_refusal() {
        log::debug!(target: "repair", "curve cusp heal not kept: SMLib refuses the healed body: {}", refused.why);
        return Ok(None);
    }
    let check = crate::validation::failing_check(&out).map_err(|e| match e {
        e @ KernelError::Internal(_) => e,
        _ if stopped() => KernelError::Heal(HealFailure::Stopped),
        e => KernelError::Heal(HealFailure::CouldNotRun(format!("SMLib's check of the cusp-healed body: {e}"))),
    })?;
    if let Some(why) = worse(before, check.as_ref()) {
        log::debug!(target: "repair", "curve cusp heal not kept: {why}");
        return Ok(None);
    }
    if check.is_some() {
        let checked;
        let own = match own {
            Some(own) => Some(own),
            None => {
                checked = crate::validation::failing_check(body).map_err(|e| match e {
                    e @ KernelError::Internal(_) => e,
                    _ if stopped() => KernelError::Heal(HealFailure::Stopped),
                    e => KernelError::Heal(HealFailure::CouldNotRun(format!("SMLib's check of the body: {e}"))),
                })?;
                checked.as_ref()
            }
        };
        if let Some(why) = own.map_or(Some("SMLib's check passes the body".to_string()), |own| worse_than(own, check.as_ref())) {
            log::debug!(target: "repair", "curve cusp heal not kept: {why}");
            return Ok(None);
        }
    }
    let cusp_heal = CurveCuspHeal {
        trimmed_edges: report.trimmed_edges,
        split_edges: report.split_edges,
        refit_edges: report.refit_edges,
        healed_trims: report.healed_trims,
        largest_gap: report.largest_gap,
        failed: [before.failures, check.as_ref().map_or(0, |c| c.failures)],
        face_source: healed.face_source,
        check,
    };
    Ok(Some((out, cusp_heal)))
}

/// What [`repair_bad_gaps`] did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GapRepair {
    /// Vertices moved onto the center of their incident curve ends.
    pub moved_vertices: usize,
    /// Edges whose tolerances were grown to a certified edge-to-face gap bound.
    pub grown_edges: usize,
    /// Vertices whose tolerances were grown to cover certified vertex gaps or incident edge
    /// tolerances.
    pub grown_vertices: usize,
    /// Edges whose 3D curve endpoints were snapped onto their vertices (with rebuilt UV trims).
    pub snapped_edges: usize,
    /// Edgeuses whose stale UV trim curves were rebuilt on failing loops.
    pub rebuilt_trims: usize,
    /// The largest certified gap covered, mm.
    pub largest_gap: f64,
    /// The largest entity record tolerance set, mm.
    pub largest_tolerance: f64,
    /// Failed tests of the check before (the one that decided the repair) and after (SMLib's
    /// check of the repaired body as kept).
    pub failed: [usize; 2],
    /// SMLib's check of the repaired body as kept ([`crate::validation::failing_check`]): what
    /// it fails, `None` when it passes.
    pub check: Option<CheckFailure>,
}

impl GapRepair {
    /// The bad-gap repair in a line, for a repair report.
    pub fn summary(&self) -> String {
        let mut done = Vec::new();
        if self.moved_vertices > 0 {
            done.push(format!("{} vertices re-centered", self.moved_vertices));
        }
        if self.grown_edges > 0 {
            done.push(format!("{} edges covered", self.grown_edges));
        }
        if self.grown_vertices > 0 {
            done.push(format!("{} vertices covered", self.grown_vertices));
        }
        if self.snapped_edges > 0 {
            done.push(format!("{} edges snapped", self.snapped_edges));
        }
        if self.rebuilt_trims > 0 {
            done.push(format!("{} trims rebuilt", self.rebuilt_trims));
        }
        format!(
            "{} (largest certified gap {:.2e} mm, largest tolerance {:.2e} mm); SMLib's check fails {} tests, was {}",
            done.join(", "),
            self.largest_gap,
            self.largest_tolerance,
            self.failed[1],
            self.failed[0]
        )
    }
}

/// Result of attempting `bad-gap` tolerance repair on a `Body`.
pub(crate) enum GapRepairOutcome {
    Healed(Box<Body>, GapRepair, Vec<usize>),
    Unchanged { refused: Vec<String> },
}

pub(crate) fn gap_or_trim_failure_summary(check: &CheckFailure) -> Option<String> {
    let tests: Vec<String> = check
        .tests
        .iter()
        .filter(|t| {
            (t.name.starts_with("SmBrep::Test #") && matches!(t.number, Some(0..=4 | 61)))
                || (t.name.starts_with("SmTrimmingTools::Test #") && matches!(t.number, Some(0..=2)))
        })
        .map(|t| format!("{} ({}x)", t.name, t.times))
        .collect();
    (!tests.is_empty()).then(|| format!("could not repair {}", tests.join("; ")))
}

/// Repairs `SmBrep::Test #0–#4 Bad Gap`, `SmBrep::Test #61`, and `SmTrimmingTools::Test #0–#2`
/// defects on `body` up to `max_gap` (`opts.gap`), keeping the result only when SMLib takes it and
/// its SMLib check fails fewer tests than both the deciding solidcore check and SMLib's own check of
/// `body`, with zero regressed test classes.
pub(crate) fn repair_bad_gaps(body: &Body, max_gap: f64, own: Option<&CheckFailure>) -> Result<GapRepairOutcome> {
    repair_bad_gaps_exempt(body, max_gap, own, &[])
}

/// [`repair_bad_gaps`], ignoring test numbers in `exempt` when judging SMLib's check of `body`
/// and the repaired result (used after sewing, where tolerance-bound tests are exempted).
pub(crate) fn repair_bad_gaps_exempt(body: &Body, max_gap: f64, own: Option<&CheckFailure>, exempt: &[u32]) -> Result<GapRepairOutcome> {
    let Some(form) = body.ops_body() else {
        return Ok(GapRepairOutcome::Unchanged { refused: Vec::new() });
    };
    let (ops, order) = &*form;
    let repair = || solidcore_ops::heal::repair_bad_gaps(ops, order, max_gap);
    let repaired = match solidcraft_smlib::stop::token() {
        Some(token) => solidcore_ops::cancel::within(&token, repair),
        None => repair(),
    };
    let (repaired, mut report) = repaired.map_err(|e| match e {
        solidcore_ops::Error::Cancelled => KernelError::Heal(HealFailure::Stopped),
        solidcore_ops::Error::Internal(m) => KernelError::Internal(format!("gap repair: {m}")),
        _ if stopped() => KernelError::Heal(HealFailure::Stopped),
        e => KernelError::Heal(HealFailure::CouldNotRun(e.to_string())),
    })?;
    let Some(repaired) = repaired else {
        if report.refused.is_empty() {
            if let Some(why) = report.why_not.as_deref().filter(|w| !matches!(*w, "the body passes the check" | "no bad gap could be repaired")) {
                report.refused.push(why.to_string());
            } else if let Some(summary) = own.and_then(gap_or_trim_failure_summary) {
                report.refused.push(summary);
            }
        }
        log::debug!(
            target: "repair",
            "bad-gap repair not kept: {:?} ({} refused: {:?})",
            report.why_not,
            report.refused.len(),
            report.refused,
        );
        return Ok(GapRepairOutcome::Unchanged { refused: report.refused });
    };
    let Some(before) = report.before.as_ref() else {
        log::debug!(target: "repair", "bad-gap repair not kept: no check of the body decided it");
        return Ok(GapRepairOutcome::Unchanged { refused: report.refused });
    };
    let out = Body::from_record(repaired.record)?.with_color(body.color()).inherit_regularization_protection(body);
    if let Some(refused) = out.smlib_refusal() {
        log::debug!(target: "repair", "bad-gap repair not kept: SMLib refuses the repaired body: {}", refused.why);
        if report.refused.is_empty() {
            report.refused.push(format!("SMLib refuses the repaired body: {}", refused.why));
        }
        return Ok(GapRepairOutcome::Unchanged { refused: report.refused });
    }
    let raw_check = crate::validation::failing_check(&out).map_err(|e| match e {
        e @ KernelError::Internal(_) => e,
        _ if stopped() => KernelError::Heal(HealFailure::Stopped),
        e => KernelError::Heal(HealFailure::CouldNotRun(format!("SMLib's check of the repaired body: {e}"))),
    })?;
    let check = raw_check.clone().and_then(|c| without_exempt(c, exempt));
    if let Some(why) = worse(before, check.as_ref()) {
        if report.refused.is_empty() {
            log::debug!(target: "repair", "bad-gap repair not kept: {why}");
            report.refused.push(why);
        } else {
            log::debug!(
                target: "repair",
                "bad-gap repair not kept: {why} ({} refused: {:?})",
                report.refused.len(),
                report.refused,
            );
        }
        return Ok(GapRepairOutcome::Unchanged { refused: report.refused });
    }
    let checked;
    let raw_own = if check.is_some() || before.failures == 0 {
        match own {
            Some(own) => Some(own),
            None => {
                checked = crate::validation::failing_check(body).map_err(|e| match e {
                    e @ KernelError::Internal(_) => e,
                    _ if stopped() => KernelError::Heal(HealFailure::Stopped),
                    e => KernelError::Heal(HealFailure::CouldNotRun(format!("SMLib's check of the body: {e}"))),
                })?;
                checked.as_ref()
            }
        }
    } else {
        None
    };
    let own_filtered = raw_own.and_then(|o| without_exempt(o.clone(), exempt));
    let own = own_filtered.as_ref();
    if before.failures == 0 && own.is_none() {
        log::debug!(target: "repair", "bad-gap repair not kept: SMLib's check passes the body");
        return Ok(GapRepairOutcome::Unchanged { refused: report.refused });
    }
    if check.is_some()
        && let Some(why) = own.map_or(Some("SMLib's check passes the body".to_string()), |own| worse_than(own, check.as_ref()))
    {
        if report.refused.is_empty() {
            log::debug!(target: "repair", "bad-gap repair not kept: {why}");
            report.refused.push(why);
        } else {
            log::debug!(
                target: "repair",
                "bad-gap repair not kept: {why} ({} refused: {:?})",
                report.refused.len(),
                report.refused,
            );
        }
        return Ok(GapRepairOutcome::Unchanged { refused: report.refused });
    }
    if !report.refused.is_empty() {
        log::debug!(
            target: "repair",
            "bad-gap repair kept with {} refused: {:?}",
            report.refused.len(),
            report.refused,
        );
    }
    let before_failures = if before.failures > 0 { before.failures } else { raw_own.map_or(0, |o| o.failures) };
    let gap_repair = GapRepair {
        moved_vertices: report.moved_vertices,
        grown_edges: report.grown_edges,
        grown_vertices: report.grown_vertices,
        snapped_edges: report.snapped_edges,
        rebuilt_trims: report.rebuilt_trims,
        largest_gap: report.largest_gap,
        largest_tolerance: 2.0 * report.largest_tolerance,
        failed: [before_failures, raw_check.as_ref().map_or(0, |c| c.failures)],
        check: raw_check,
    };
    Ok(GapRepairOutcome::Healed(Box::new(out), gap_repair, repaired.face_source))
}

/// What [`heal_periodic_seams`] did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SeamHeal {
    /// Periodic faces whose seam was rotated or reseamed clear of non-seam boundaries.
    pub moved_seams: usize,
    /// Partial analytic faces rebuilt on an open NURBS form with no seam.
    pub opened_analytics: usize,
    /// Periodic faces split cleanly at a new or relocated seam edge.
    pub split_seams: usize,
    /// Failed tests of SMLib's check before and after the heal.
    pub failed: [usize; 2],
    /// For each face of the healed body, the face index of the input body it came from.
    pub face_source: Vec<usize>,
    /// SMLib's check of the healed body as kept ([`crate::validation::failing_check`]): what
    /// it fails, `None` when it passes.
    pub check: Option<CheckFailure>,
}

impl SeamHeal {
    /// The periodic-seam heal in a line, for a repair report or import note.
    pub fn summary(&self) -> String {
        let mut done = Vec::new();
        if self.moved_seams > 0 {
            done.push(format!("{} seams moved", self.moved_seams));
        }
        if self.opened_analytics > 0 {
            done.push(format!("{} partial faces opened", self.opened_analytics));
        }
        if self.split_seams > 0 {
            done.push(format!("{} faces split at seam", self.split_seams));
        }
        format!(
            "{} (check fails {} tests now, was {})",
            if done.is_empty() { "repaired".into() } else { done.join(", ") },
            self.failed[1],
            self.failed[0],
        )
    }
}

pub(crate) enum SeamHealOutcome {
    Healed(Box<Body>, SeamHeal),
    Unchanged,
}

/// Repairs periodic-surface seam defects (`SmFace::Test #36` near-miss, `#29` crossed, `#31`
/// missing, `SmVertexuse::Test #5`) on `body` without growing any vertex, edge, or face
/// tolerance, keeping the result only when SMLib takes it and its check strictly improves with
/// zero regressed test classes.
pub(crate) fn heal_periodic_seams(body: &Body, own: Option<&CheckFailure>) -> Result<SeamHealOutcome> {
    let Some(form) = body.ops_body() else {
        return Ok(SeamHealOutcome::Unchanged);
    };
    let (ops, order) = &*form;
    let run = || solidcore_ops::heal::heal_periodic_seams(ops, order);
    let healed = match solidcraft_smlib::stop::token() {
        Some(token) => solidcore_ops::cancel::within(&token, run),
        None => run(),
    };
    let (healed, report) = healed.map_err(|e| match e {
        solidcore_ops::Error::Cancelled => KernelError::Heal(HealFailure::Stopped),
        solidcore_ops::Error::Internal(m) => KernelError::Internal(format!("seam heal: {m}")),
        _ if stopped() => KernelError::Heal(HealFailure::Stopped),
        e => KernelError::Heal(HealFailure::CouldNotRun(e.to_string())),
    })?;
    let Some(healed) = healed else {
        log::debug!(
            target: "repair",
            "periodic-seam heal not kept: {:?} ({} refused: {:?})",
            report.why_not,
            report.refused.len(),
            report.refused,
        );
        return Ok(SeamHealOutcome::Unchanged);
    };
    let Some(before) = report.before.as_ref() else {
        log::debug!(target: "repair", "periodic-seam heal not kept: no check of the body decided it");
        return Ok(SeamHealOutcome::Unchanged);
    };
    let out = Body::from_record(healed.record)?.with_color(body.color()).inherit_regularization_protection(body);
    if let Some(refused) = out.smlib_refusal() {
        log::debug!(target: "repair", "periodic-seam heal not kept: SMLib refuses the healed body: {}", refused.why);
        return Ok(SeamHealOutcome::Unchanged);
    }
    let check = crate::validation::failing_check(&out).map_err(|e| match e {
        e @ KernelError::Internal(_) => e,
        _ if stopped() => KernelError::Heal(HealFailure::Stopped),
        e => KernelError::Heal(HealFailure::CouldNotRun(format!("SMLib's check of the healed body: {e}"))),
    })?;
    if let Some(why) = worse(before, check.as_ref()) {
        log::debug!(target: "repair", "periodic-seam heal not kept: {why}");
        return Ok(SeamHealOutcome::Unchanged);
    }
    let checked;
    let own = match own {
        Some(own) => Some(own),
        None => {
            checked = crate::validation::failing_check(body).map_err(|e| match e {
                e @ KernelError::Internal(_) => e,
                _ if stopped() => KernelError::Heal(HealFailure::Stopped),
                e => KernelError::Heal(HealFailure::CouldNotRun(format!("SMLib's check of the body: {e}"))),
            })?;
            checked.as_ref()
        }
    };
    if before.failures == 0 && own.is_none() {
        log::debug!(target: "repair", "periodic-seam heal not kept: SMLib's check passes the body");
        return Ok(SeamHealOutcome::Unchanged);
    }
    if check.is_some()
        && let Some(why) = own.map_or(Some("SMLib's check passes the body".to_string()), |own| worse_than(own, check.as_ref()))
    {
        log::debug!(target: "repair", "periodic-seam heal not kept: {why}");
        return Ok(SeamHealOutcome::Unchanged);
    }
    let before_failures = own.map_or(0, |o| o.failures);
    let seam_heal = SeamHeal {
        moved_seams: report.moved_seams,
        opened_analytics: report.opened_analytics,
        split_seams: report.split_seams,
        failed: [before_failures, check.as_ref().map_or(0, |c| c.failures)],
        face_source: healed.face_source,
        check,
    };
    Ok(SeamHealOutcome::Healed(Box::new(out), seam_heal))
}

/// What [`repair_seam_defects`] did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SeamDefectHeal {
    /// Multi-turn wound faces whose unused domain end was extended off coincidence.
    pub extended_wound_faces: usize,
    /// Open near-closed B-spline faces extended by ruled spans past a missing-seam vertex.
    pub extended_open_faces: usize,
    /// Periodic faces whose seam was rotated into an uncovered boundary gap.
    pub rotated_faces: usize,
    /// Full-period or blocked faces split cleanly along a seam.
    pub split_faces: usize,
    /// Failed tests before and after the seam heal.
    pub failed: [usize; 2],
    /// For each face of the healed part, the source face index before the edit.
    pub face_source: Vec<usize>,
    /// SMLib's check of the healed body (`None` when it passes).
    pub check: Option<CheckFailure>,
}

impl SeamDefectHeal {
    /// The seam-defect heal in a line, for a repair report.
    pub fn summary(&self) -> String {
        let mut done = Vec::new();
        if self.extended_wound_faces > 0 {
            done.push(format!("{} wound faces extended", self.extended_wound_faces));
        }
        if self.extended_open_faces > 0 {
            done.push(format!("{} open faces extended", self.extended_open_faces));
        }
        if self.rotated_faces > 0 {
            done.push(format!("{} seams rotated", self.rotated_faces));
        }
        if self.split_faces > 0 {
            done.push(format!("{} faces split at seam", self.split_faces));
        }
        format!(
            "{} (check fails {} tests now, was {})",
            if done.is_empty() { "repaired".into() } else { done.join(", ") },
            self.failed[1],
            self.failed[0],
        )
    }
}

/// Result of attempting periodic/multi-turn seam repair on a `Body`.
pub(crate) enum SeamRepairOutcome {
    Healed(Box<Body>, SeamDefectHeal),
    Unchanged,
}

/// Repairs periodic seam crossings, missing seam edges, near-miss seams, and coincident
/// multi-turn wound surface boundaries on `body` with zero tolerance growth.
pub(crate) fn repair_seam_defects(body: &Body, own: Option<&CheckFailure>) -> Result<SeamRepairOutcome> {
    let Some(form) = body.ops_body() else {
        return Ok(SeamRepairOutcome::Unchanged);
    };
    let (ops, order) = &*form;
    let heal = || solidcore_ops::heal::heal_seam_defects(ops, order);
    let healed = match solidcraft_smlib::stop::token() {
        Some(token) => solidcore_ops::cancel::within(&token, heal),
        None => heal(),
    };
    let (healed, report) = healed.map_err(|e| match e {
        solidcore_ops::Error::Cancelled => KernelError::Heal(HealFailure::Stopped),
        solidcore_ops::Error::Internal(m) => KernelError::Internal(format!("seam heal: {m}")),
        _ if stopped() => KernelError::Heal(HealFailure::Stopped),
        e => KernelError::Heal(HealFailure::CouldNotRun(e.to_string())),
    })?;
    let Some(healed) = healed else {
        log::debug!(
            target: "repair",
            "seam heal not kept: {:?} ({} refused: {:?})",
            report.why_not,
            report.refused.len(),
            report.refused,
        );
        return Ok(SeamRepairOutcome::Unchanged);
    };
    let Some(before) = report.before.as_ref() else {
        log::debug!(target: "repair", "seam heal not kept: no check of the body decided it");
        return Ok(SeamRepairOutcome::Unchanged);
    };
    let out = Body::from_record(healed.record)?.with_color(body.color()).inherit_regularization_protection(body);
    if let Some(refused) = out.smlib_refusal() {
        log::debug!(target: "repair", "seam heal not kept: SMLib refuses the healed body: {}", refused.why);
        return Ok(SeamRepairOutcome::Unchanged);
    }
    let check = crate::validation::failing_check(&out).map_err(|e| match e {
        e @ KernelError::Internal(_) => e,
        _ if stopped() => KernelError::Heal(HealFailure::Stopped),
        e => KernelError::Heal(HealFailure::CouldNotRun(format!("SMLib's check of the seam-healed body: {e}"))),
    })?;
    if let Some(why) = worse(before, check.as_ref()) {
        log::debug!(target: "repair", "seam heal not kept: {why}");
        return Ok(SeamRepairOutcome::Unchanged);
    }
    let checked;
    let own = if check.is_some() || before.failures == 0 {
        match own {
            Some(own) => Some(own),
            None => {
                checked = crate::validation::failing_check(body).map_err(|e| match e {
                    e @ KernelError::Internal(_) => e,
                    _ if stopped() => KernelError::Heal(HealFailure::Stopped),
                    e => KernelError::Heal(HealFailure::CouldNotRun(format!("SMLib's check of the body: {e}"))),
                })?;
                checked.as_ref()
            }
        }
    } else {
        None
    };
    if before.failures == 0 && own.is_none() {
        log::debug!(target: "repair", "seam heal not kept: SMLib's check passes the body");
        return Ok(SeamRepairOutcome::Unchanged);
    }
    if check.is_some()
        && let Some(why) = own.map_or(Some("SMLib's check passes the body".to_string()), |own| worse_than(own, check.as_ref()))
    {
        log::debug!(target: "repair", "seam heal not kept: {why}");
        return Ok(SeamRepairOutcome::Unchanged);
    }
    let before_failures = if before.failures > 0 { before.failures } else { own.map_or(0, |o| o.failures) };
    let seam_heal = SeamDefectHeal {
        extended_wound_faces: report.extended_wound_faces,
        extended_open_faces: report.extended_open_faces,
        rotated_faces: report.rotated_faces,
        split_faces: report.split_faces,
        failed: [before_failures, check.as_ref().map_or(0, |c| c.failures)],
        face_source: healed.face_source,
        check,
    };
    Ok(SeamRepairOutcome::Healed(Box::new(out), seam_heal))
}
/// Whether the token over this thread's work is stopped.
fn stopped() -> bool {
    solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped())
}

/// Why the check of the body kept (`after`, `None` when it passes) is not better than the
/// check that decided the heal (`before`), or `None` when it is: it fails fewer tests, and no
/// kind of test (its owner's class and number, `SmEdge::Test #7`) more often.
fn worse(before: &solidcore_ops::check::CheckReport, after: Option<&CheckFailure>) -> Option<String> {
    let mut was: BTreeMap<String, usize> = BTreeMap::new();
    for line in before.text.lines() {
        if let Some(k) = kind(line) {
            *was.entry(k).or_insert(0) += 1;
        }
    }
    worse_by_kind(&was, before.failures, after)
}

/// [`worse`], against SMLib's own check of the body (`before`).
fn worse_than(before: &CheckFailure, after: Option<&CheckFailure>) -> Option<String> {
    let mut was: BTreeMap<String, usize> = BTreeMap::new();
    for t in &before.tests {
        if let Some(k) = kind(&t.name) {
            *was.entry(k).or_insert(0) += t.times;
        }
    }
    worse_by_kind(&was, before.failures, after)
}

/// Whether `after` fails a kind of test more often than `was` counts, or as many tests as
/// `failures` or more.
fn worse_by_kind(was: &BTreeMap<String, usize>, failures: usize, after: Option<&CheckFailure>) -> Option<String> {
    let after = after?;
    let before_failures = failures;
    let mut now: BTreeMap<String, usize> = BTreeMap::new();
    for t in &after.tests {
        if let Some(k) = kind(&t.name) {
            *now.entry(k).or_insert(0) += t.times;
        }
    }
    let more: Vec<String> = now.into_iter().filter(|(k, n)| *n > was.get(k).copied().unwrap_or(0)).map(|(k, _)| k).collect();
    if !more.is_empty() {
        return Some(format!("SMLib's check of the healed body fails more tests of a kind than the body's: {}", more.join(", ")));
    }
    (after.failures >= before_failures)
        .then(|| format!("SMLib's check of the healed body fails {} tests, the body's {}", after.failures, before_failures))
}

/// Count of non-exempt failed tests reported by `check` (0 when `None` or all exempt).
pub(crate) fn non_exempt_failures(check: Option<&CheckFailure>, exempt: &[u32]) -> usize {
    check.and_then(|c| without_exempt(c.clone(), exempt)).map_or(0, |c| c.failures)
}

/// Drops any test in `exempt` from `failure`, returning `None` if nothing remains.
fn without_exempt(mut failure: CheckFailure, exempt: &[u32]) -> Option<CheckFailure> {
    if exempt.is_empty() {
        return Some(failure);
    }
    failure.tests.retain(|t| {
        let num = t.number.or_else(|| {
            t.name.split_once("::Test #").and_then(|(_, rest)| rest.chars().take_while(char::is_ascii_digit).collect::<String>().parse().ok())
        });
        !num.is_some_and(|n| exempt.contains(&n))
    });
    failure.failures = failure.tests.iter().map(|t| t.times).sum();
    (!failure.tests.is_empty()).then_some(failure)
}

/// A failed test's kind, `SmEdge::Test #7`, from its line or its name.
fn kind(line: &str) -> Option<String> {
    let (owner, rest) = line.trim().split_once("::Test #")?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    (!digits.is_empty()).then(|| format!("{owner}::Test #{digits}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::validation::FailedTest;

    fn failed(tests: &[(&str, usize)]) -> CheckFailure {
        CheckFailure {
            failures: tests.iter().map(|t| t.1).sum(),
            tests: tests.iter().map(|&(name, times)| FailedTest { name: name.into(), number: None, owners: Vec::new(), times }).collect(),
        }
    }

    /// #17689: the body kept stands only when SMLib's check of it fails fewer tests than the
    /// check that decided the heal and no kind of test more often.
    #[test]
    fn a_healed_body_is_kept_only_when_its_check_is_better_at_every_kind() {
        let before = solidcore_ops::check::CheckReport {
            failures: 3,
            text: "SmEdge::Test #7 Bad Edge Length: less than edge tolerance (len=1e-4) [owner SmEdge]\n\
                   SmEdge::Test #7 Bad Edge Length: less than edge tolerance (len=2e-4) [owner SmEdge]\n\
                   SmFace::Test #34 Face has partially Coincident Edges [owner SmFace]\n"
                .into(),
        };
        assert_eq!(worse(&before, None), None, "a check that passes is better");
        assert_eq!(worse(&before, Some(&failed(&[("SmEdge::Test #7 Bad Edge Length: less than edge tolerance", 2)]))), None);
        let new_kind = worse(&before, Some(&failed(&[("SmLoop::Test #2 Bad Loop Orient", 1)])));
        assert!(new_kind.is_some_and(|w| w.contains("SmLoop::Test #2")), "a kind the body did not fail");
        let more = worse(&before, Some(&failed(&[("SmFace::Test #34 Face has partially Coincident Edges", 2)])));
        assert!(more.is_some_and(|w| w.contains("SmFace::Test #34")), "a kind failed more often");
        let as_many = worse(&before, Some(&failed(&[("SmEdge::Test #7 Bad Edge Length", 2), ("SmFace::Test #34 Face has", 1)])));
        assert!(as_many.is_some_and(|w| w.contains("fails 3 tests, the body's 3")), "as many failed tests");
    }

    /// A test that turns the preference turns it on its own thread alone. `cargo test` runs a
    /// crate's tests on threads of one process, and one test turning the process's switch off
    /// made every evaluation running beside it see another context: their cost tests counted a
    /// whole timeline evaluated again, or a STEP file read again, that no change asked for.
    #[test]
    fn a_test_turning_the_heal_preference_turns_it_for_its_own_thread_alone() {
        let off = heal_preference_for_tests(false);
        assert!(!heals_tolerance_defects(), "held off on this thread");
        set_heals_tolerance_defects(true);
        assert!(heals_tolerance_defects(), "turned again while held");
        set_heals_tolerance_defects(false);
        let beside = std::thread::spawn(heals_tolerance_defects).join().unwrap();
        assert!(beside, "a test running beside it keeps the preference on");
        drop(off);
        assert!(heals_tolerance_defects(), "on again once the hold drops");
    }

    /// #17708 review: the healed body is also compared with SMLib's own check of the body as
    /// it was, by the same rule.
    #[test]
    fn a_healed_body_is_kept_only_when_better_than_smlibs_own_check() {
        let own = failed(&[("SmEdge::Test #7 Bad Edge Length", 2), ("SmFace::Test #34 Face has", 1)]);
        assert_eq!(worse_than(&own, None), None);
        assert_eq!(worse_than(&own, Some(&failed(&[("SmEdge::Test #7 Bad Edge Length", 1)]))), None);
        assert!(worse_than(&own, Some(&failed(&[("SmLoop::Test #2 Bad Loop Orient", 1)]))).is_some_and(|w| w.contains("SmLoop::Test #2")));
        assert!(worse_than(&own, Some(&failed(&[("SmFace::Test #34 Face has", 2)]))).is_some_and(|w| w.contains("SmFace::Test #34")));
        assert!(worse_than(&own, Some(&failed(&[("SmEdge::Test #7 Bad Edge Length", 3)]))).is_some_and(|w| w.contains("SmEdge::Test #7")));
    }

    #[test]
    fn curve_cusp_heal_summary_mentions_actions_and_check_counts() {
        let heal = CurveCuspHeal {
            trimmed_edges: 1,
            split_edges: 2,
            refit_edges: 1,
            healed_trims: 3,
            largest_gap: 0.0025,
            failed: [4, 0],
            face_source: vec![0, 1],
            check: None,
        };
        let s = heal.summary();
        assert!(s.contains("1 edge curves trimmed"), "{s}");
        assert!(s.contains("2 cusp edges split"), "{s}");
        assert!(s.contains("1 cusp edges refitted within tolerance"), "{s}");
        assert!(s.contains("3 UV trims rebuilt"), "{s}");
        assert!(s.contains("no tolerance raised"), "{s}");
        assert!(s.contains("fails 0 tests, was 4"), "{s}");
    }

    #[test]
    fn repair_seam_defects_clears_near_miss_periodic_seam_on_repair() {
        use solidcore_record::brep::{
            Brep as Record, Curve, Curve2, Edge, EdgeUseRef, Face, Frame, Loop, OrientedEdge, OrientedFace, Region, Shell, Surface, Vertex,
        };
        use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, SQRT_2, TAU};

        let tol = 1e-4;
        let r = 4.0;
        let h = 5.0;
        let seam_angle = -1e-5_f64;
        let p_at = |a: f64, z: f64| [r * a.cos(), r * a.sin(), z];
        let (sa, ca) = seam_angle.sin_cos();
        let cyl_frame = Frame { origin: [0.0, 0.0, 0.0], x_axis: [ca, sa, 0.0], y_axis: [-sa, ca, 0.0] };
        let z_axis = [0.0, 0.0, 1.0];
        let ring = [
            ([r, 0.0], 1.0),
            ([r, r], FRAC_1_SQRT_2),
            ([0.0, r], 1.0),
            ([-r, r], FRAC_1_SQRT_2),
            ([-r, 0.0], 1.0),
            ([-r, -r], FRAC_1_SQRT_2),
            ([0.0, -r], 1.0),
            ([r, -r], FRAC_1_SQRT_2),
            ([r, 0.0], 1.0),
        ];
        let pt = |lx: f64, ly: f64, lz: f64, w: f64| -> [f64; 4] { [(lx * ca - ly * sa) * w, (lx * sa + ly * ca) * w, lz * w, w] };
        let _ = z_axis;
        let cyl_nurbs = Surface::RationalSpline {
            u_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0],
            v_knots: vec![0.0, 0.0, h, h],
            homogeneous: ring.into_iter().map(|([lx, ly], w)| vec![pt(lx, ly, 0.0, w), pt(lx, ly, h, w)]).collect(),
        };
        let quarter_u = |delta: f64| -> f64 {
            let wrapped = delta.rem_euclid(TAU);
            let q = (wrapped / FRAC_PI_2).floor().min(3.0);
            let phi = wrapped - q * FRAC_PI_2;
            if phi < 1e-12 {
                return q;
            }
            if (FRAC_PI_2 - phi) < 1e-12 {
                return q + 1.0;
            }
            let tan_phi = phi.tan();
            let b = SQRT_2 * (1.0 - tan_phi);
            let s = 0.5 * (-b + (b * b + 4.0 * tan_phi).sqrt());
            q + s / (1.0 + s)
        };
        let arc_nurbs = |z: f64| -> Curve {
            let half = 0.5 * FRAC_PI_2;
            let w1 = half.cos();
            let mid_r = r / w1;
            let mid_x = mid_r * half.cos();
            let mid_y = mid_r * half.sin();
            Curve::RationalSpline {
                knots: vec![0.0, 0.0, 0.0, FRAC_PI_2, FRAC_PI_2, FRAC_PI_2],
                homogeneous: vec![[r, 0.0, z, 1.0], [mid_x * w1, mid_y * w1, z * w1, w1], [0.0, r, z, 1.0]],
            }
        };
        let n_pc = 16usize;
        let arc_pcurve = |z: f64| -> Curve2 {
            let mut knots = vec![0.0, 0.0];
            for i in 1..n_pc {
                knots.push(FRAC_PI_2 * (i as f64 / n_pc as f64));
            }
            knots.extend([FRAC_PI_2, FRAC_PI_2]);
            let points = (0..=n_pc)
                .map(|i| {
                    let a = FRAC_PI_2 * (i as f64 / n_pc as f64);
                    [quarter_u(a - seam_angle), z]
                })
                .collect();
            Curve2::Spline { knots, points }
        };
        let u0 = quarter_u(0.0 - seam_angle);
        let u1 = quarter_u(FRAC_PI_2 - seam_angle);
        let line_pc = |p: [f64; 2], q: [f64; 2]| Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![p, q] };
        let rec = Record {
            version: solidcore_record::brep::VERSION,
            tolerance: tol,
            vertices: vec![
                Vertex { point: p_at(0.0, 0.0), tolerance: tol },
                Vertex { point: p_at(FRAC_PI_2, 0.0), tolerance: tol },
                Vertex { point: p_at(FRAC_PI_2, h), tolerance: tol },
                Vertex { point: p_at(0.0, h), tolerance: tol },
            ],
            edges: vec![
                Edge {
                    vertices: [0, 1],
                    interval: [0.0, FRAC_PI_2],
                    tolerance: tol,
                    curve: Curve::Circle { frame: Frame { origin: [0.0, 0.0, 0.0], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] }, radius: r },
                    nurbs: Some(arc_nurbs(0.0)),
                    uses: vec![EdgeUseRef { face: 0, r#loop: 0, position: 0, upper: false }],
                },
                Edge {
                    vertices: [1, 2],
                    interval: [0.0, 1.0],
                    tolerance: tol,
                    curve: Curve::Line { start: p_at(FRAC_PI_2, 0.0), end: p_at(FRAC_PI_2, h) },
                    nurbs: None,
                    uses: vec![EdgeUseRef { face: 0, r#loop: 0, position: 1, upper: false }],
                },
                Edge {
                    vertices: [3, 2],
                    interval: [0.0, FRAC_PI_2],
                    tolerance: tol,
                    curve: Curve::Circle { frame: Frame { origin: [0.0, 0.0, h], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] }, radius: r },
                    nurbs: Some(arc_nurbs(h)),
                    uses: vec![EdgeUseRef { face: 0, r#loop: 0, position: 2, upper: true }],
                },
                Edge {
                    vertices: [0, 3],
                    interval: [0.0, 1.0],
                    tolerance: tol,
                    curve: Curve::Line { start: p_at(0.0, 0.0), end: p_at(0.0, h) },
                    nurbs: None,
                    uses: vec![EdgeUseRef { face: 0, r#loop: 0, position: 3, upper: true }],
                },
            ],
            faces: vec![Face {
                surface: Surface::Cylinder { frame: cyl_frame, radius: r },
                nurbs: Some(cyl_nurbs),
                domain: [[0.0, 4.0], [0.0, h]],
                loops: vec![Loop::Edges {
                    edges: vec![
                        OrientedEdge { edge: 0, forward: true, pcurve: arc_pcurve(0.0) },
                        OrientedEdge { edge: 1, forward: true, pcurve: line_pc([u1, 0.0], [u1, h]) },
                        OrientedEdge { edge: 2, forward: false, pcurve: arc_pcurve(h) },
                        OrientedEdge { edge: 3, forward: false, pcurve: line_pc([u0, 0.0], [u0, h]) },
                    ],
                }],
            }],
            shells: vec![Shell::Faces { faces: vec![OrientedFace { face: 0, forward: true }], wires: Vec::new() }],
            regions: vec![Region { shells: vec![0], void: false }],
        };
        let body = Body::from_record(rec).unwrap();
        let before = crate::validation::failing_check(&body).unwrap().expect("expected seam failure");
        assert!(before.tests.iter().any(|t| t.name.contains("Test #36")));

        let outcome = repair_seam_defects(&body, Some(&before)).unwrap();
        let SeamRepairOutcome::Healed(repaired, seam_heal) = outcome else {
            panic!("expected seam defects repaired");
        };
        assert_eq!(seam_heal.rotated_faces, 1);
        assert_eq!(seam_heal.failed[1], 0);
        assert_eq!(crate::validation::failing_check(&repaired).unwrap(), None);
    }

    #[test]
    fn repair_bad_gaps_exempt_ignores_tolerance_bound_tests() {
        let v = solidcore_record::Vec3::new;
        let b = crate::box_solid(v(0.0, 0.0, 0.0), v(10.0, 20.0, 30.0)).unwrap();
        let faces: Vec<Body> = [[5.0, 10.0, 0.0], [5.0, 10.0, 30.0], [0.0, 10.0, 15.0], [10.0, 10.0, 15.0], [5.0, 0.0, 15.0], [5.0, 20.0, 15.0]]
            .iter()
            .map(|p| crate::copy_faces(&b, &[v(p[0], p[1], p[2])]).unwrap())
            .collect();
        let open = crate::stitch(&[&faces[0], &faces[2], &faces[3], &faces[4], &faces[5]], 0.0).unwrap();
        let lid = crate::transform(&faces[1], v(0.0, 0.0, 0.03), v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 0.0).unwrap();
        let part = crate::stitch(&[&open, &lid], 1e-6).unwrap();
        let (sewn, _) = crate::repair(&part, &crate::RepairOptions { gap: 0.2, patch_holes: false, heal_first: true }).unwrap();
        let mut r = sewn.record().clone();
        // Introduce a curable 3e-4 mm Bad Gap on a bottom edge alongside the sewn lid's #59/#82.
        let mut moved = false;
        for e in &mut r.edges {
            if let solidcore_record::brep::Curve::Line { start, end } = &mut e.curve
                && start[2].abs() < 1e-6
                && end[2].abs() < 1e-6
            {
                start[2] += 3.0e-4;
                end[2] += 3.0e-4;
                moved = true;
                break;
            }
        }
        assert!(moved);
        let bad = Body::from_record(r).unwrap();
        // Without exempting tolerance-bound tests (#59/#82), the remaining check still carries them.
        match repair_bad_gaps(&bad, 0.2, None).unwrap() {
            GapRepairOutcome::Healed(_, gap, _) => assert!(gap.check.is_some(), "{gap:?}"),
            GapRepairOutcome::Unchanged { refused } => panic!("expected Healed, got Unchanged({refused:?})"),
        }
        // Exempting [5, 6, 59, 82] (the post-stitch path) accepts the healed body while keeping the full check.
        match repair_bad_gaps_exempt(&bad, 0.2, None, &[5, 6, 59, 82]).unwrap() {
            GapRepairOutcome::Healed(repaired, gap, face_source) => {
                assert_eq!(face_source.len(), repaired.face_count());
                assert!(gap.grown_edges >= 1, "{gap:?}");
                let full_check = gap.check.as_ref().expect("full check preserved on report");
                assert_eq!(gap.failed[1], full_check.failures);
                assert!(without_exempt(full_check.clone(), &[5, 6, 59, 82]).is_none(), "{gap:?}");
                assert!(repaired.smlib().is_ok());
            }
            GapRepairOutcome::Unchanged { refused } => panic!("expected Healed, got Unchanged({refused:?})"),
        }
        let mixed = failed(&[("SmBrep::Test #1 Bad Gap", 1), ("SmBrep::Test #59 Tolerance", 2), ("SmBrep::Test #82 Tolerance", 3)]);
        let stripped = without_exempt(mixed, &[5, 6, 59, 82]).expect("non-exempt test kept");
        assert_eq!(stripped.failures, 1);
        assert_eq!(stripped.tests.len(), 1);
    }
}
