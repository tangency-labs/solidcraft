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

use std::collections::BTreeMap;

use crate::body::Body;
use crate::validation::CheckFailure;
use crate::{KernelError, Result};

/// The app's preference whether imports and Repair heal at all, kept by kernel-api (a value and a
/// switch, the same in every build).
pub use solidcraft_kernel_api::heal_preference::{
    HealPreferenceForTests, heal_preference_for_tests, heals_tolerance_defects, set_heals_tolerance_defects,
};
pub(crate) use solidcraft_kernel_api::heal_preference::{held_current, within_held};

/// Why [`heal_tolerance_defects`] gave no answer ([`KernelError::Heal`]): the interface's.
pub use solidcraft_kernel_api::HealFailure;

/// What each heal did: the interface's.
pub use solidcraft_kernel_api::op_values::{CurveCuspHeal, GapRepair, SeamHeal, ToleranceHeal};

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
    // Tried on this record before, deciding on the same check, and nothing kept: the heal is a
    // function of the record and that check (`crate::validation::Known`).
    if let Some(heal) = crate::validation::tried(body).tolerance.filter(|h| h.on == crate::validation::decided_on(body, own)) {
        return heal.untaken.again();
    }
    let mut ops_was_settled = false;
    let healed = tolerance_heal_of(body, own, &mut ops_was_settled);
    let settled = crate::validation::settled(body) || (ops_was_settled && !stopped() && !crate::watch::cancelled());
    if let Some(untaken) = crate::validation::Untaken::of(&healed).filter(|_| settled) {
        let on = crate::validation::decided_on(body, own);
        crate::validation::know(body, |k| k.tried.tolerance = Some(crate::validation::Heal { untaken, on }));
    }
    healed
}

/// [`heal_given_check`], run.
fn tolerance_heal_of(body: &Body, own: Option<&CheckFailure>, ops_was_settled: &mut bool) -> Result<Option<(Body, ToleranceHeal)>> {
    let before_forms = body.kernel_forms_snapshot();
    let Some(form) = body.ops_body() else {
        return Ok(None);
    };
    let (ops, order) = &*form;
    let heal = || solidcore_ops::heal::prepare_tolerance_heal(ops, order);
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
    let Some(solidcore_ops::heal::PreparedHeal { record, face_source }) = healed else {
        log::debug!(target: "repair", "tolerance heal not kept: {:?} ({} refused: {:?})", report.why_not, report.refused.len(), report.refused);
        return Ok(None);
    };
    // A healed body comes with the check that decided it (solidcore-ops checks the body only
    // when its heal proved an edit, and always then).
    let Some(before) = report.before.as_ref() else {
        log::debug!(target: "repair", "tolerance heal not kept: no check of the body decided it");
        return Ok(None);
    };
    // Remember that `body.ops` settled before releasing it so a rejected post-record check still
    // records `Known::tried.tolerance` identically while avoiding 3+ full B-reps live at once.
    *ops_was_settled = body.ops_settled();
    drop(form);
    body.release_kernel_forms_since(before_forms);
    // the healed part keeps the part's sticky veto on regularizing its faces
    let out = Body::from_record(record)?.with_color(body.color()).inherit_regularization_protection(body);
    // The body kept is SMLib's of the healed record, checked once on its own form.
    if let Some(refused) = out.smlib_refusal() {
        log::debug!(target: "repair", "tolerance heal not kept: SMLib refuses the healed body: {}", refused.why);
        return Ok(None);
    }
    let check = crate::validation::failing_check(&out).and_then(crate::validation::Checked::gate).map_err(|e| match e {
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
                // A body SMLib's check does not run on sets the strictest bar, no failures:
                // the heal is then kept only where its own result's check ran and passed.
                checked = crate::validation::failing_check(body).map(crate::validation::Checked::into_failure).map_err(|e| match e {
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
        face_source,
        check,
    };
    Ok(Some((out, heal)))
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
    // As [`heal_given_check`]: tried on this record and check before, and nothing kept.
    if let Some(heal) = crate::validation::tried(body).cusps.filter(|h| h.on == crate::validation::decided_on(body, own)) {
        return heal.untaken.again();
    }
    let skipped_by_check = own.is_some_and(|check| !has_curve_cusp_failure(check));
    let mut ops_was_settled = false;
    let healed = if skipped_by_check { Ok(None) } else { curve_cusp_heal_of(body, own, &mut ops_was_settled) };
    // A skip decided on the check given is not the heal's answer: a call given no check runs
    // the heal (whose key it would share when the check given is the body's own), so it is not
    // remembered.
    let settled = !skipped_by_check && (crate::validation::settled(body) || (ops_was_settled && !stopped() && !crate::watch::cancelled()));
    if let Some(untaken) = crate::validation::Untaken::of(&healed).filter(|_| settled) {
        let on = crate::validation::decided_on(body, own);
        crate::validation::know(body, |k| k.tried.cusps = Some(crate::validation::Heal { untaken, on }));
    }
    healed
}

/// Whether `check` reports any defect class that [`heal_curve_cusps`] detects and repairs
/// (`SmBSplineCurve::Test #13` for 2D UV trims or `SmBSplineCurve::Test #14` for 3D edge curves).
/// Unrecognized test names return `true` conservatively so the healer still inspects the body.
fn has_curve_cusp_failure(check: &CheckFailure) -> bool {
    check.tests.iter().any(|t| match kind(&t.name).as_deref() {
        Some("SmBSplineCurve::Test #13" | "SmBSplineCurve::Test #14") | None => true,
        Some(_) => false,
    })
}

/// [`heal_curve_cusps_given_check`], run.
fn curve_cusp_heal_of(body: &Body, own: Option<&CheckFailure>, ops_was_settled: &mut bool) -> Result<Option<(Body, CurveCuspHeal)>> {
    if let Some(check) = own
        && !has_curve_cusp_failure(check)
    {
        return Ok(None);
    }
    let before_forms = body.kernel_forms_snapshot();
    let Some(form) = body.ops_body() else {
        return Ok(None);
    };
    let (ops, order) = &*form;
    let heal = || solidcore_ops::heal::prepare_curve_cusp_heal(ops, order);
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
    let Some(solidcore_ops::heal::PreparedHeal { record, face_source }) = healed else {
        log::debug!(target: "repair", "curve cusp heal not kept: {:?}", report.why_not);
        return Ok(None);
    };
    let Some(before) = report.before.as_ref() else {
        log::debug!(target: "repair", "curve cusp heal not kept: no check decided it");
        return Ok(None);
    };
    *ops_was_settled = body.ops_settled();
    drop(form);
    body.release_kernel_forms_since(before_forms);
    let out = Body::from_record(record)?.with_color(body.color()).inherit_regularization_protection(body);
    if let Some(refused) = out.smlib_refusal() {
        log::debug!(target: "repair", "curve cusp heal not kept: SMLib refuses the healed body: {}", refused.why);
        return Ok(None);
    }
    let check = crate::validation::failing_check(&out).and_then(crate::validation::Checked::gate).map_err(|e| match e {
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
                // A body SMLib's check does not run on sets the strictest bar, no failures:
                // the heal is then kept only where its own result's check ran and passed.
                checked = crate::validation::failing_check(body).map(crate::validation::Checked::into_failure).map_err(|e| match e {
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
        face_source,
        check,
    };
    Ok(Some((out, cusp_heal)))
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
    // Tried on this record at this gap, deciding on the same check, and nothing kept: the repair
    // is a function of the three (`crate::validation::Known`), and says again what it refused.
    if let Some(tried) = crate::validation::tried_gap(body, max_gap, &crate::validation::decided_on(body, own)) {
        return tried.map(|refused| GapRepairOutcome::Unchanged { refused });
    }
    let mut ops_was_settled = false;
    let repaired = gap_repair_of(body, max_gap, own, &[], &mut ops_was_settled);
    let tried = match &repaired {
        Ok(GapRepairOutcome::Unchanged { refused }) => Some(Ok(refused.clone())),
        Ok(GapRepairOutcome::Healed(..)) | Err(KernelError::Heal(HealFailure::Stopped) | KernelError::Internal(_)) => None,
        Err(e) => Some(Err(e.clone())),
    };
    // As [`heal_given_check`]: the repair releases the solidcore-ops form it made, so whether
    // that form was settled is read before the release.
    let settled = crate::validation::settled(body) || (ops_was_settled && !stopped() && !crate::watch::cancelled());
    if let Some(tried) = tried.filter(|_| settled) {
        let on = crate::validation::decided_on(body, own);
        crate::validation::know(body, |k| k.gaps.push((max_gap.to_bits(), on, tried)));
    }
    repaired
}

/// [`repair_bad_gaps`], ignoring test numbers in `exempt` when judging SMLib's check of `body`
/// and the repaired result (used after sewing, where tolerance-bound tests are exempted).
pub(crate) fn repair_bad_gaps_exempt(body: &Body, max_gap: f64, own: Option<&CheckFailure>, exempt: &[u32]) -> Result<GapRepairOutcome> {
    gap_repair_of(body, max_gap, own, exempt, &mut false)
}

/// [`repair_bad_gaps_exempt`], run, telling whether `body`'s solidcore-ops form was settled before
/// the repair released it (`ops_was_settled`).
fn gap_repair_of(body: &Body, max_gap: f64, own: Option<&CheckFailure>, exempt: &[u32], ops_was_settled: &mut bool) -> Result<GapRepairOutcome> {
    let before_forms = body.kernel_forms_snapshot();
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
    let solidcore_ops::heal::HealedBody { body: repaired_ops, record, face_source } = repaired;
    drop(repaired_ops);
    *ops_was_settled = body.ops_settled();
    drop(form);
    body.release_kernel_forms_since(before_forms);
    let out = Body::from_record(record)?.with_color(body.color()).inherit_regularization_protection(body);
    if let Some(refused) = out.smlib_refusal() {
        log::debug!(target: "repair", "bad-gap repair not kept: SMLib refuses the repaired body: {}", refused.why);
        if report.refused.is_empty() {
            report.refused.push(format!("SMLib refuses the repaired body: {}", refused.why));
        }
        return Ok(GapRepairOutcome::Unchanged { refused: report.refused });
    }
    let raw_check = crate::validation::failing_check(&out).and_then(crate::validation::Checked::gate).map_err(|e| match e {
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
                // A body SMLib's check does not run on sets the strictest bar, no failures:
                // the heal is then kept only where its own result's check ran and passed.
                checked = crate::validation::failing_check(body).map(crate::validation::Checked::into_failure).map_err(|e| match e {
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
    Ok(GapRepairOutcome::Healed(Box::new(out), gap_repair, face_source))
}

pub(crate) enum SeamHealOutcome {
    Healed(Box<Body>, SeamHeal),
    Unchanged,
}

/// Whether `check` reports any defect class that [`heal_periodic_seams`] detects and repairs
/// (`SmFace::Test #29`, `#31`, `#36`, or `SmVertexuse::Test #5`). Unrecognized test names return
/// `true` conservatively so the healer still inspects the body.
fn has_periodic_seam_failure(check: &CheckFailure) -> bool {
    check.tests.iter().any(|t| match kind(&t.name).as_deref() {
        Some("SmFace::Test #29" | "SmFace::Test #31" | "SmFace::Test #36" | "SmVertexuse::Test #5") | None => true,
        Some(_) => false,
    })
}

/// Repairs periodic-surface seam defects (`SmFace::Test #36` near-miss, `#29` crossed, `#31`
/// missing, `SmVertexuse::Test #5`) on `body` without growing any vertex, edge, or face
/// tolerance, keeping the result only when SMLib takes it and its check strictly improves with
/// zero regressed test classes.
pub(crate) fn heal_periodic_seams(body: &Body, own: Option<&CheckFailure>) -> Result<SeamHealOutcome> {
    // As [`heal_given_check`]: tried on this record and check before, and nothing kept.
    if let Some(heal) = crate::validation::tried(body).seams.filter(|h| h.on == crate::validation::decided_on(body, own)) {
        return heal.untaken.again::<()>().map(|_| SeamHealOutcome::Unchanged);
    }
    let skipped_by_check = own.is_some_and(|check| !has_periodic_seam_failure(check));
    let mut ops_was_settled = false;
    let healed = if skipped_by_check { Ok(SeamHealOutcome::Unchanged) } else { periodic_seam_heal_of(body, own, &mut ops_was_settled) };
    let untaken = match &healed {
        Ok(SeamHealOutcome::Unchanged) => Some(crate::validation::Untaken::NotKept),
        Ok(SeamHealOutcome::Healed(..)) => None,
        Err(e) => crate::validation::Untaken::of::<()>(&Err(e.clone())),
    };
    // As [`heal_curve_cusps_given_check`]: a skip decided on the check given is not remembered.
    let settled = !skipped_by_check && (crate::validation::settled(body) || (ops_was_settled && !stopped() && !crate::watch::cancelled()));
    if let Some(untaken) = untaken.filter(|_| settled) {
        let on = crate::validation::decided_on(body, own);
        crate::validation::know(body, |k| k.tried.seams = Some(crate::validation::Heal { untaken, on }));
    }
    healed
}

/// [`heal_periodic_seams`], run.
fn periodic_seam_heal_of(body: &Body, own: Option<&CheckFailure>, ops_was_settled: &mut bool) -> Result<SeamHealOutcome> {
    if let Some(check) = own
        && !has_periodic_seam_failure(check)
    {
        return Ok(SeamHealOutcome::Unchanged);
    }
    let before_forms = body.kernel_forms_snapshot();
    let Some(form) = body.ops_body() else {
        return Ok(SeamHealOutcome::Unchanged);
    };
    let (ops, order) = &*form;
    let run = || solidcore_ops::heal::prepare_periodic_seam_heal(ops, order);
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
    let Some(solidcore_ops::heal::PreparedHeal { record, face_source }) = healed else {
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
    *ops_was_settled = body.ops_settled();
    drop(form);
    body.release_kernel_forms_since(before_forms);
    let out = Body::from_record(record)?.with_color(body.color()).inherit_regularization_protection(body);
    if let Some(refused) = out.smlib_refusal() {
        log::debug!(target: "repair", "periodic-seam heal not kept: SMLib refuses the healed body: {}", refused.why);
        return Ok(SeamHealOutcome::Unchanged);
    }
    let check = crate::validation::failing_check(&out).and_then(crate::validation::Checked::gate).map_err(|e| match e {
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
            // A body SMLib's check does not run on sets the strictest bar, no failures:
            // the heal is then kept only where its own result's check ran and passed.
            checked = crate::validation::failing_check(body).map(crate::validation::Checked::into_failure).map_err(|e| match e {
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
        face_source,
        check,
    };
    Ok(SeamHealOutcome::Healed(Box::new(out), seam_heal))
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
            tests: tests
                .iter()
                .map(|&(name, times)| FailedTest { name: name.into(), number: None, owners: Vec::new(), edges: Vec::new(), times })
                .collect(),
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

    #[test]
    fn has_periodic_seam_failure_matches_only_seam_tests_and_unknown_kinds() {
        for seam in [
            "SmFace::Test #29 Face OuterLoop crosses seam",
            "SmFace::Test #31 Face missing SeamEdge",
            "SmFace::Test #36 Face Near missing Seam",
            "SmVertexuse::Test #5 Vertexuse sector missing seam",
        ] {
            assert!(has_periodic_seam_failure(&failed(&[(seam, 1)])), "{seam}");
        }
        assert!(!has_periodic_seam_failure(&failed(&[
            ("SmEdge::Test #7 Bad Edge Length: less than edge tolerance", 3),
            ("SmFace::Test #34 Face has partially Coincident Edges", 1),
        ])));
        assert!(has_periodic_seam_failure(&failed(&[("unparsed check failure", 1)])));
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

    #[test]
    fn has_curve_cusp_failure_filters_only_non_cusp_known_tests() {
        assert!(!has_curve_cusp_failure(&failed(&[("SmBrep::Test #59 Tolerance", 4), ("SmEdge::Test #7", 2)])));
        assert!(has_curve_cusp_failure(&failed(&[("SmBSplineCurve::Test #13", 1)])));
        assert!(has_curve_cusp_failure(&failed(&[("SmBSplineCurve::Test #14", 3)])));
        assert!(has_curve_cusp_failure(&failed(&[("Unrecognized check line", 1)])));
    }

    #[test]
    fn tolerance_heal_reuses_smlib_form_and_known_check_identically() {
        let v = solidcore_record::Vec3::new;
        let b = crate::box_solid(v(0.0, 0.0, 0.0), v(10.0, 20.0, 30.0)).unwrap();
        let mut r = b.record().clone();
        // Inflate an edge's tolerance so the box fails tolerance-bound checks and is tightened.
        r.edges[0].tolerance = 0.25;
        let cold = Body::from_record(r.clone()).unwrap();
        let warm = Body::from_record(r).unwrap();
        let own = crate::validation::failing_check(&warm).unwrap().into_failure();
        assert!(own.is_some(), "expected inflated edge tolerance to fail check");
        assert!(warm.smlib_kept().is_some());
        assert!(crate::validation::known_check(&warm).is_some());
        let (out_cold, heal_cold) = heal_tolerance_defects(&cold).unwrap().expect("cold heal kept");
        let (out_warm, heal_warm) = heal_given_check(&warm, own.as_ref()).unwrap().expect("warm heal kept");
        assert_eq!(heal_cold, heal_warm);
        assert_eq!(out_cold.record(), out_warm.record());
    }

    /// A gap repair whose healed body's check cannot run is remembered as tried, as when its
    /// body's solidcore-ops form was settled before the repair released it: the release makes a
    /// cold body's form unsettled again, so settlement is read before it.
    #[test]
    fn a_gap_repair_refused_after_releasing_its_form_is_remembered() {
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
        let refused = crate::validation::with_check_refused(|| repair_bad_gaps(&bad, 0.2, None));
        assert!(matches!(refused, Err(KernelError::Heal(HealFailure::CouldNotRun(_)))), "{:?}", refused.as_ref().err());
        assert!(crate::validation::tried_gap(&bad, 0.2, &None).is_some(), "the refused repair is remembered");
    }

    /// The cusp and seam heals skipped because the check given has no failure of theirs are not
    /// remembered under the key of a call given no check, which runs the heal itself: the check
    /// given here is the body's own, so both keys are the same.
    #[test]
    fn a_heal_skipped_on_a_given_check_is_not_remembered_for_a_call_without_one() {
        let v = solidcore_record::Vec3::new;
        let b = crate::box_solid(v(0.0, 0.0, 0.0), v(10.0, 20.0, 30.0)).unwrap();
        let mut r = b.record().clone();
        r.edges[0].tolerance = 0.25;
        let body = Body::from_record(r).unwrap();
        let own = crate::validation::failing_check(&body).unwrap().into_failure().expect("the inflated tolerance fails the check");
        assert!(!has_curve_cusp_failure(&own) && !has_periodic_seam_failure(&own), "{own:?}");
        assert_eq!(crate::validation::decided_on(&body, Some(&own)), crate::validation::decided_on(&body, None));
        assert!(heal_curve_cusps_given_check(&body, Some(&own)).unwrap().is_none());
        assert!(matches!(heal_periodic_seams(&body, Some(&own)), Ok(SeamHealOutcome::Unchanged)));
        let unfiltered = crate::validation::decided_on(&body, None);
        let tried = crate::validation::tried(&body);
        assert!(tried.cusps.as_ref().is_none_or(|h| h.on != unfiltered), "{tried:?}");
        assert!(tried.seams.as_ref().is_none_or(|h| h.on != unfiltered), "{tried:?}");
    }
}
