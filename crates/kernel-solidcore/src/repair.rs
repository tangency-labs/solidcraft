//! Repair Part (#8371): a part SMLib refuses, or an open part that should be a solid, made into
//! one SMLib takes, saying what changed face by face. In order:
//!
//! 0. A part SMLib takes whose full check fails has its tolerance-scale defects healed first
//!    ([`crate::heal_tolerance_defects`]): edges shorter than their tolerance squeezed into one
//!    vertex, which moves (within the tolerances the part already states) to where its edges
//!    are re-ended exactly; sliver faces between coincident edges removed; curve pieces of no
//!    length cut out. Each edit is certified and grows no tolerance. The healed part is kept
//!    when its check fails fewer tests and no kind of test more often (not only when it
//!    passes); a heal that cannot run is skipped and the steps below go on.
//!    A closed one-shell solid whose faces all face inward (its volume proved negative) is
//!    then turned outward, its geometry unchanged (`reoriented` in the report).
//! 1. A face SMLib refuses on its own is rebuilt from its own surface, its geometry unchanged: a
//!    cylinder, cone, sphere or torus face on a NURBS form SMLib rejects goes as the analytic
//!    surface it is, which SMLib parameterises on its own form (the form's control net is the
//!    import's construction; the surface it stands for is the label's, exactly).
//! 2. Free edges that pair up within `gap` (a sliver between two faces that should meet) are sewn
//!    by SMLib's stitch, which gives each edge it glues its own tolerance from that pair's gap
//!    (`SmBrep::GlueEdgesGeneral`: at least twice the gap); the body's tolerance, and every other
//!    edge's, stays as it was.
//! 3. A loop of free edges no pair explains is a missing face: Patch on that loop is offered (and
//!    made, and sewn in, when asked), positional (G0 — the loop's plane when planar, else a height
//!    field over it) when every face around it is a plane, and tangent (G1) where any face around
//!    it is curved. Loops in one plane, one around the others,
//!    are the edges of one flat face with holes. A loose sheet of faces, which encloses no volume with
//!    its patches, is left out of the part and named ([`loose_sheets`]); a part of nothing else is
//!    refused, unchanged. Extending the neighbours is not done.
//!
//! Past step 0, nothing is moved: a face rebuilt keeps its surface, a sewn edge keeps its curve (SMLib keeps
//! one of the pair), a patch is a new face. What was done comes back in [`RepairReport`].
//!
//! When none of that applies, SMLib's full check (the one operations run on their results)
//! decides the answer: "nothing to repair" only when it passes, else the tests it fails.

use solidcore_ops::eval_curve::ExactCurve;
use solidcore_record::Vec3;
use solidcore_record::brep::{self as b, Brep};
use solidcraft_geom::Aabb3;
use solidcraft_geom::prelude::*;

use crate::body::{Body, surface_kind};
use crate::{Continuity, KernelError, Result};

/// Most free edges paired against each other (each against every other near it).
const MAX_FREE_EDGES: usize = 20_000;
/// Most faces sent into SMLib one by one to find the ones it refuses.
const MAX_FACE_PROBES: usize = 20_000;
/// Points along an edge where its distance to its partner is measured.
const GAP_SAMPLES: usize = 16;
/// SMLib's check tests that bound an item's tolerance by the body's (`SmBrep::AssertValid` #5,
/// #6: face; #59: edge, under 1000 times the body's; #82: vertex). An edge sewn across a gap
/// carries that gap; the body's tolerance is not raised to cover it, so these may fail on sewn
/// items, as they already fail on an import's edges that lie off their faces by more.
const TOLERANCE_BOUND_TESTS: [u32; 4] = [5, 6, 59, 82];

pub use solidcraft_kernel_api::op_values::{Hole, LooseFaces, RebuiltFace, RefusedFace, RepairOptions, RepairReport, SewnGap};

/// Why a repair that found nothing to do does nothing ([`KernelError::Repair`]): the interface's.
pub use solidcraft_kernel_api::RepairRefusal;

fn invalid(what: impl Into<String>) -> KernelError {
    KernelError::Invalid(what.into())
}

fn v3(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

/// The check of the part as the last heal so far left it, in the order the heals run: `None`
/// when no heal ran, `Some(None)` when it passes.
fn last_check(report: &RepairReport) -> Option<Option<&crate::CheckFailure>> {
    let loops = report.loop_healed.as_ref().map(|h| h.check.as_ref());
    loops
        .or_else(|| report.seam_healed.as_ref().map(|h| h.check.as_ref()))
        .or_else(|| report.edges_rebuilt.as_ref().map(|h| h.check.as_ref()))
        .or_else(|| report.cusp_healed.as_ref().map(|h| h.check.as_ref()))
        .or_else(|| report.gap_repaired.as_ref().map(|h| h.check.as_ref()))
        .or_else(|| report.healed.as_ref().map(|h| h.check.as_ref()))
        .or_else(|| report.slits_closed.as_ref().map(|h| h.check.as_ref()))
}

/// Whether the part as it stands may still fail SMLib's check: it does, or it was not run.
fn still_fails(report: &RepairReport) -> bool {
    last_check(report).is_none_or(|check| check.is_some())
}

/// A heal that failed: a stopped one stops the repair (the steps after it would stop too), a
/// panic it caught is reported, and any other leaves the part to the steps after it.
fn heal_error<T>(what: &str, e: KernelError, report: &mut RepairReport) -> Result<Option<T>> {
    match e {
        e @ KernelError::Heal(crate::HealFailure::Stopped) => return Err(e),
        KernelError::Internal(e) => {
            log::warn!(target: "repair", "{what} failed: kernel internal error: {e}");
            report.heal_failed.get_or_insert_with(|| format!("kernel internal error: {e}"));
        }
        e => log::debug!(target: "repair", "{what} could not run: {e}"),
    }
    Ok(None)
}

/// `body` repaired as the module says, with what was done. Refused (with why) when nothing
/// applies: SMLib takes it and it has no free edges, or its only free edges bound holes and
/// `patch_holes` is off (the report's holes are then in the message).
pub fn repair(body: &Body, opts: &RepairOptions) -> Result<(Body, RepairReport)> {
    repair_by(body, opts, crate::distance::surrounds)
}

/// Whether the shell of the second solid, on which the points lie, is in the material of the first
/// ([`crate::distance::surrounds`]).
type Surrounds = fn(&Body, &Body, &[Vec3]) -> Result<bool>;

/// [`repair`], asking `surrounds` which shells lie in the material of which.
fn repair_by(body: &Body, opts: &RepairOptions, surrounds: Surrounds) -> Result<(Body, RepairReport)> {
    let _span = solidcraft_profile::span("kernel", "repair");
    body.require_brep("repair")?;
    if !(opts.gap.is_finite() && opts.gap > 0.0 && opts.gap <= 1.0) {
        return Err(invalid("the gap to sew must be more than 0 and at most 1 mm"));
    }
    let mut report = RepairReport {
        faces: [body.record().faces.len(), 0],
        largest_edge_tolerance: [largest_tolerance(body.record()), 0.0],
        ..RepairReport::default()
    };
    // For each face of the part as it stands, the face of the part given it is: a heal can remove
    // faces and the stitch reorders them, and a refusal names faces the user can pick.
    let mut source: Vec<Option<usize>> = (0..body.record().faces.len()).map(Some).collect();

    // Before all of it, slits of no width closed: edges doubled on each other, with the walls and
    // slivers between them, are one edge. The steps below hold such edges apart instead.
    let closed = if opts.heal_first && body.smlib().is_ok() {
        crate::closed_slits::heal_closed_slits(body, None).map(Some).or_else(|e| heal_error("closing slits of no width", e, &mut report))?
    } else {
        None
    };
    let (closed, slits_left) = closed.unwrap_or_default();
    report.edges_left = slits_left;
    let body = match closed {
        Some((closed, slits)) => {
            source = carried_faces(&source, slits.face_source.iter().copied().map(Some));
            report.slits_closed = Some(slits);
            std::borrow::Cow::Owned(closed)
        }
        None => std::borrow::Cow::Borrowed(body),
    };
    let body: &Body = &body;

    // 0. A part SMLib takes whose check fails: its tolerance-scale defects healed first (on a
    // copy, kept only when SMLib takes the healed body and its check fails fewer tests and no
    // kind more often: [`crate::heal_tolerance_defects`] checks the body it gives back).
    // The heal runs the check itself and gives the part back when it passes. Not asked to
    // (`heal_first` off), the repair is the one before the heal.
    let healed = if opts.heal_first && body.smlib().is_ok() && still_fails(&report) {
        match crate::tolerance_heal::heal_tolerance_defects(body) {
            Ok(healed) => healed,
            // a stopped heal stops the repair: the steps below would stop too
            Err(e @ KernelError::Heal(crate::HealFailure::Stopped)) => return Err(e),
            // a panic in the heal is reported, and the repair goes on from the part as it was
            Err(KernelError::Internal(e)) => {
                log::warn!(target: "repair", "the tolerance heal failed: kernel internal error: {e}");
                report.heal_failed = Some(format!("kernel internal error: {e}"));
                None
            }
            // a heal that cannot run leaves the repair to the steps below
            Err(e) => {
                log::debug!(target: "repair", "the tolerance heal could not run: {e}");
                None
            }
        }
    } else {
        None
    };
    let body = match healed {
        Some((healed, heal)) => {
            source = carried_faces(&source, heal.face_source.iter().copied().map(Some));
            report.healed = Some(heal);
            std::borrow::Cow::Owned(healed)
        }
        None => std::borrow::Cow::Borrowed(body),
    };
    let body_step0: &Body = &body;

    // 0b. A part SMLib takes whose check still fails: certify and repair `SmBrep::Test #0–#4 Bad Gap`
    // defects within `opts.gap`, keeping the result only when SMLib takes it and its check strictly
    // improves with zero regressed test classes.
    let mut gap_refused = Vec::new();
    let mut gap_unchanged = false;
    let gap_repaired = if body_step0.smlib().is_ok() && still_fails(&report) {
        let own = last_check(&report).flatten();
        match crate::tolerance_heal::repair_bad_gaps(body_step0, opts.gap, own) {
            Ok(crate::tolerance_heal::GapRepairOutcome::Healed(repaired, gap_report, faces)) => Some((*repaired, gap_report, faces)),
            Ok(crate::tolerance_heal::GapRepairOutcome::Unchanged { refused }) => {
                gap_refused = refused;
                gap_unchanged = true;
                None
            }
            Err(e @ KernelError::Heal(crate::HealFailure::Stopped)) => return Err(e),
            Err(KernelError::Internal(e)) => {
                log::warn!(target: "repair", "the bad-gap repair failed: kernel internal error: {e}");
                if report.heal_failed.is_none() {
                    report.heal_failed = Some(format!("kernel internal error: {e}"));
                }
                None
            }
            Err(e) => {
                log::debug!(target: "repair", "the bad-gap repair could not run: {e}");
                None
            }
        }
    } else {
        None
    };
    let body = match gap_repaired {
        Some((repaired, gap_report, faces)) => {
            source = carried_faces(&source, faces.into_iter().map(Some));
            report.gap_repaired = Some(gap_report);
            std::borrow::Cow::Owned(repaired)
        }
        None => std::borrow::Cow::Borrowed(body_step0),
    };
    let body_step0b: &Body = &body;

    // 0c. A part SMLib takes whose check still fails: heal B-spline curve cusps (#13 and #14)
    // without raising any edge, vertex, or face tolerance.
    let cusp_healed = if opts.heal_first && body_step0b.smlib().is_ok() && still_fails(&report) {
        let own = last_check(&report).flatten();
        match crate::tolerance_heal::heal_curve_cusps_given_check(body_step0b, own) {
            Ok(healed) => healed,
            Err(e @ KernelError::Heal(crate::HealFailure::Stopped)) => return Err(e),
            Err(KernelError::Internal(e)) => {
                log::warn!(target: "repair", "the curve cusp heal failed: kernel internal error: {e}");
                if report.heal_failed.is_none() {
                    report.heal_failed = Some(format!("kernel internal error: {e}"));
                }
                None
            }
            Err(e) => {
                log::debug!(target: "repair", "the curve cusp heal could not run: {e}");
                None
            }
        }
    } else {
        None
    };
    let body = match cusp_healed {
        Some((repaired, cusp_report)) => {
            source = carried_faces(&source, cusp_report.face_source.iter().copied().map(Some));
            report.cusp_healed = Some(cusp_report);
            std::borrow::Cow::Owned(repaired)
        }
        None => std::borrow::Cow::Borrowed(body_step0b),
    };
    let body_step0c: &Body = &body;

    // 0c'. Edges whose own curve stops, turns back or lies off a face, given the curve their
    // faces meet in. Faces keep their places.
    let rebuilt = if opts.heal_first && body_step0c.smlib().is_ok() && still_fails(&report) {
        let own = last_check(&report).flatten().cloned();
        crate::meeting_edges::rebuild_edges(body_step0c, opts.gap, own.as_ref())
            .map(Some)
            .or_else(|e| heal_error("rebuilding edges where their faces meet", e, &mut report))?
    } else {
        None
    };
    let (rebuilt, edges_left) = rebuilt.unwrap_or_default();
    report.edges_left.extend(edges_left);
    for left in &report.edges_left {
        log::debug!(target: "repair", "left as it was: {left}");
    }
    let body = match rebuilt {
        Some((repaired, heal)) => {
            report.edges_rebuilt = Some(heal);
            std::borrow::Cow::Owned(repaired)
        }
        None => std::borrow::Cow::Borrowed(body_step0c),
    };
    let body_step0c: &Body = &body;

    // 0d. A part SMLib takes whose check still fails: heal near-miss, crossed, or missing
    // periodic surface seams (`SmFace::Test #36/#29/#31` and `SmVertexuse::Test #5`) without
    // growing tolerances.
    let seam_repaired = if opts.heal_first && body_step0c.smlib().is_ok() && still_fails(&report) {
        let own = last_check(&report).flatten();
        match crate::tolerance_heal::heal_periodic_seams(body_step0c, own) {
            Ok(crate::tolerance_heal::SeamHealOutcome::Healed(repaired, seam_report)) => Some((*repaired, seam_report)),
            Ok(crate::tolerance_heal::SeamHealOutcome::Unchanged) => None,
            Err(e @ KernelError::Heal(crate::HealFailure::Stopped)) => return Err(e),
            Err(KernelError::Internal(e)) => {
                log::warn!(target: "repair", "the periodic-seam heal failed: kernel internal error: {e}");
                if report.heal_failed.is_none() {
                    report.heal_failed = Some(format!("kernel internal error: {e}"));
                }
                None
            }
            Err(e) => {
                log::debug!(target: "repair", "the periodic-seam heal could not run: {e}");
                None
            }
        }
    } else {
        None
    };
    let body = match seam_repaired {
        Some((repaired, seam_report)) => {
            source = carried_faces(&source, seam_report.face_source.iter().copied().map(Some));
            report.seam_healed = Some(seam_report);
            std::borrow::Cow::Owned(repaired)
        }
        None => std::borrow::Cow::Borrowed(body_step0c),
    };
    let body_step0d: &Body = &body;

    // 0e. A part SMLib takes whose check still fails a face loop (`SmTrimmingTools::Test #3`
    // bad orientation, `#4` zero area): a slit loop removed, a face's one outer loop put first,
    // no geometry moved (#34348). Part of the repair itself, not of the heal `heal_first` asks
    // for: it runs either way.
    let own = last_check(&report);
    let loops_healed = if body_step0d.smlib().is_ok() && own.is_none_or(|c| c.is_some()) {
        match crate::tolerance_heal::heal_face_loops(body_step0d, own.flatten()) {
            Ok(healed) => healed,
            Err(e @ KernelError::Heal(crate::HealFailure::Stopped)) => return Err(e),
            Err(KernelError::Internal(e)) => {
                log::warn!(target: "repair", "the face loop heal failed: kernel internal error: {e}");
                if report.heal_failed.is_none() {
                    report.heal_failed = Some(format!("kernel internal error: {e}"));
                }
                None
            }
            Err(e) => {
                log::debug!(target: "repair", "the face loop heal could not run: {e}");
                None
            }
        }
    } else {
        None
    };
    let body = match loops_healed {
        Some((repaired, loop_report)) => {
            source = carried_faces(&source, loop_report.face_source.iter().copied().map(Some));
            report.loop_healed = Some(loop_report);
            std::borrow::Cow::Owned(repaired)
        }
        None => std::borrow::Cow::Borrowed(body_step0d),
    };
    let body: &Body = &body;

    // 0a. A closed solid proved inside out (a negative volume, #21738), healed as step 0 says,
    // is turned outward: SMLib takes it and its AssertValid passes, so nothing below would find it.
    // (Closed, it has no hole to patch: `source` is not read for it.)
    let turned = turned_outward(body);
    report.reoriented = turned.is_some();
    let body: &Body = turned.as_ref().unwrap_or(body);
    let before = body.record();

    // 1. Faces SMLib refuses on their own, rebuilt from their surfaces.
    let mut record = before.clone();
    if body.smlib().is_err() {
        rebuild_refused(&mut record, &mut report)?;
    }
    let mut current = if report.rebuilt.is_empty() { body.clone() } else { Body::from_record(record)?.with_color(body.color()) };
    if !report.refused.is_empty() && current.smlib().is_err() {
        // SMLib still refuses the part: nothing can be sewn or patched (both are SMLib's). The
        // faces rebuilt are kept, and the report names the ones left.
        let list: Vec<String> = report.refused.iter().map(|r| format!("face {} ({:?}): {}", r.face + 1, r.surface, r.why)).collect();
        if report.rebuilt.is_empty() {
            return Err(KernelError::Failed(format!("SMLib refuses faces the repair cannot rebuild: {}", list.join("; "))));
        }
        let r = current.record();
        report.holes = loops_of(r, &free_edges(r)?).iter().map(|l| hole(r, l)).collect();
        report.faces[1] = r.faces.len();
        report.largest_edge_tolerance[1] = largest_tolerance(r);
        report.closed = false;
        report.modelling = false;
        return Ok((current, report));
    }

    // 2. and 3. The free edges: pairs within the gap, sewn first, then loops of what remains.
    let free = free_edges(current.record())?;
    let pairs = pair_up(current.record(), &free, opts.gap);
    // Closed shells that may be the part's voids: nested again after sewing.
    let several = !free.is_empty() && current.record().shells.len() > 1;
    // The part before it is sewn, and for each face of the part as it stands the face of that it is.
    let unsewn = several.then(|| current.clone());
    let mut was: Vec<Option<usize>> = (0..current.record().faces.len()).map(Some).collect();
    for p in &pairs {
        report.sewn.push(SewnGap { faces: p.faces, gap: p.gap, at: p.at });
    }
    if !pairs.is_empty() {
        let widest = pairs.iter().map(|p| p.gap).fold(0.0, f64::max);
        // SMLib glues the lamina pairs within the stitch tolerance: just past the widest pair, so
        // each of them glues and nothing farther apart does.
        let tol = (widest * 1.05).max(current.tolerance() * 2.0);
        let (stitched, post_gap, from) = sewn(&current, &[], tol, opts.gap)?;
        current = stitched;
        source = carried_faces(&source, from.iter().copied());
        was = carried_faces(&was, from);
        merge_gap_report(&mut report.gap_repaired, post_gap);
    }
    // Compute holes from the post-stitch free edges: stitch_no_worse can close additional
    // unpaired free edges that lie within its stitch tolerance.
    let remaining = if pairs.is_empty() { free } else { free_edges(current.record())? };
    let loops = loops_of(current.record(), &remaining);
    for l in &loops {
        report.holes.push(hole(current.record(), l));
    }
    if opts.patch_holes && !report.holes.is_empty() {
        let (patched, post_gap, loose, from) = patch_holes(current, &loops, &mut report.holes, opts.gap, &source)?;
        current = patched;
        was = carried_faces(&was, from);
        report.loose_faces = loose;
        merge_gap_report(&mut report.gap_repaired, post_gap);
    }
    if !report.changed() {
        let holes = hole_descriptions(&report.holes, opts.patch_holes);
        if holes.is_empty() {
            // SMLib takes the part, and it is whole: its check says whether the operations on it
            // will take their results, so "nothing to repair" is said only when it passes.
            // A heal that failed inside the kernel might have fixed what the check fails: the
            // repair says that, not that it has nothing for the part.
            // "Nothing to repair" says the part is sound, so it is said only on a check that ran
            // and passed: a part SMLib refuses is not called sound (the check did not run).
            return Err(match (crate::validation::failing_check(&current)?, report.heal_failed.take()) {
                (crate::validation::Checked::Passed | crate::validation::Checked::NotChecked(crate::validation::NotChecked::Mesh), _) => {
                    RepairRefusal::NothingToRepair.into()
                }
                (crate::validation::Checked::NotChecked(crate::validation::NotChecked::Refused(why)), _) => {
                    KernelError::Failed(format!("the repair found nothing to change, but the part is not checked: SMLib refuses it ({why})"))
                }
                (crate::validation::Checked::Failed(_), Some(e)) => KernelError::Internal(format!("the tolerance heal failed: {e}")),
                (crate::validation::Checked::Failed(check), None) => {
                    if gap_unchanged
                        && gap_refused.is_empty()
                        && let Some(summary) = crate::tolerance_heal::gap_or_trim_failure_summary(&check)
                    {
                        gap_refused.push(summary);
                    }
                    if !gap_refused.is_empty() {
                        gap_refused.append(&mut report.edges_left);
                        RepairRefusal::GapRepairRefused { check, refused: gap_refused }.into()
                    } else if !report.edges_left.is_empty() {
                        RepairRefusal::EdgesLeft { check, left: std::mem::take(&mut report.edges_left) }.into()
                    } else if crate::tolerance_heal::only_loop_failures(&check) {
                        // what is left is face loops the loop heal could not fix: said so, with
                        // what to do (#34348)
                        RepairRefusal::LoopsLeft(check).into()
                    } else {
                        RepairRefusal::CheckFails(check).into()
                    }
                }
            });
        }
        if opts.patch_holes {
            return Err(invalid(format!("nothing sewn: the free edges bound holes, and patching them failed ({})", holes.join("; "))));
        }
        return Err(invalid(format!("nothing sewn: the free edges bound holes ({}); patch them to close the part", holes.join("; "))));
    }
    if let Some(unsewn) = unsewn
        && enclosed_shells(&current).is_none_or(|e| !e.is_empty())
    {
        let nested = shells_nested(&current, surrounds)?;
        current = nested.body;
        report.maybe_voids = nested.maybe_voids;
        for (shell, now) in nested.turned_in {
            // One that the repair closed faces out because the stitch makes each a solid.
            if was_solid(&unsewn, &carried_faces(&was, shell.into_iter().map(Some)))? {
                report.solids_made_voids.push(now);
            }
        }
    }
    let after = current.record();
    report.faces[1] = after.faces.len();
    report.largest_edge_tolerance[1] = largest_tolerance(after);
    report.closed = !after.faces.is_empty() && after.edges.iter().all(|e| e.uses.len() >= 2);
    report.modelling = current.smlib().is_ok();
    if report.modelling {
        let changed_after_heal = report.reoriented
            || !report.rebuilt.is_empty()
            || !report.sewn.is_empty()
            || !report.loose_faces.is_empty()
            || report.holes.iter().any(|h| h.patched);
        report.check = if !changed_after_heal {
            last_check(&report).flatten().cloned()
        } else {
            // SMLib takes the part here (`modelling`), so its check runs on it.
            crate::validation::failing_check(&current)?.into_failure()
        };
        if report.check.is_none() {
            report.edges_left.clear();
        }
    }
    Ok((current, report))
}

/// `body` with its one shell's faces turned over, when it is a closed solid inside out; `None` for
/// anything else (an open part, a mesh, several shells, a solid facing out, one failing another
/// test) and for any failure to turn it: that never stops the repair. A record whose closed shell
/// faces inward converts with the material on the outer side of every face, so `check_solid` stops
/// at `SolidTest::Invalid` (`SmBrep::AssertValid` #8: the region a ray from outside finds is the
/// bounded one) before its volume's sign. The turned body is the same geometry with every side
/// reversed, its volume the body's negated: it is kept only when it passes `check_solid` (valid,
/// its volume proved positive), which proves the body's volume negative. Known limit: a solid with
/// voids (several shells) is left as it is.
fn turned_outward(body: &Body) -> Option<Body> {
    // Tried on this record before and not turned: a function of the record alone
    // (`crate::validation::Known`).
    if crate::validation::tried(body).outward {
        return None;
    }
    let turned = turned_outward_of(body);
    if turned.is_none() && crate::validation::settled(body) {
        crate::validation::know(body, |k| k.tried.outward = true);
    }
    turned
}

/// [`turned_outward`], run.
fn turned_outward_of(body: &Body) -> Option<Body> {
    let r = body.record();
    if body.is_mesh() || body.is_surface() || r.shells.len() != 1 || r.faces.is_empty() || !r.edges.iter().all(|e| e.uses.len() >= 2) {
        return None;
    }
    let failed = body.ops_body()?.0.check_solid().err()?.not_solid_test()?;
    if !matches!(failed, solidcore_ops::SolidTest::Invalid | solidcore_ops::SolidTest::VolumeNegative) {
        return None;
    }
    let turned = turned_over(body).ok()?;
    turned.ops_body()?.0.check_solid().ok()?;
    Some(turned)
}

/// `body` with every face used on its other side, its volume negated.
pub(crate) fn turned_over(body: &Body) -> Result<Body> {
    let mut record = body.record().clone();
    for shell in &mut record.shells {
        if let b::Shell::Faces { faces, .. } = shell {
            for side in faces {
                side.forward = !side.forward;
            }
        }
    }
    // The edges' uses follow the faces' sides: canonical order walks them again.
    let record = record.canonical().map_err(|e| KernelError::Invalid(format!("turning a body over: {e}")))?.brep;
    Ok(Body::from_record(record)?.with_color(body.color()))
}

/// Whether each face of `r` has a free edge.
fn lamina_faces(r: &Brep) -> Vec<bool> {
    let mut lamina = vec![false; r.faces.len()];
    for u in r.edges.iter().filter(|e| e.uses.len() < 2).flat_map(|e| &e.uses) {
        if let Some(open) = lamina.get_mut(u.face as usize) {
            *open = true;
        }
    }
    lamina
}

/// The closed shells of `body`, in the record's order: each where it is in the record, its faces,
/// and a body of it alone, faced as it is in `body`.
fn closed_shells(body: &Body) -> Result<Vec<(usize, Vec<usize>, Body)>> {
    let r = body.record();
    let lamina = lamina_faces(r);
    let mut closed = Vec::new();
    for (shell, s) in r.shells.iter().enumerate() {
        let b::Shell::Faces { faces, .. } = s else { continue };
        let faces: Vec<usize> = faces.iter().map(|f| f.face as usize).collect();
        if faces.is_empty() || faces.iter().any(|&f| lamina.get(f).copied().unwrap_or(true)) {
            continue;
        }
        let own: Vec<(usize, bool)> = faces.iter().map(|&f| (f, false)).collect();
        let solid = crate::surfaces::taken(body, r, &own)?;
        closed.push((shell, faces, solid));
    }
    Ok(closed)
}

/// The solid a closed shell bounds on its own, and whether the shell faced inward, as a void's does.
struct Shut {
    solid: Body,
    volume: f64,
    inward: bool,
}

/// The [`Shut`] of `shell`, a closed shell on its own, or `None` where its volume can't be measured.
/// Errors only on a stop.
fn shut(shell: &Body) -> Result<Option<Shut>> {
    let measured = crate::distance::signed_volume(shell).and_then(|volume| {
        let inward = volume < 0.0;
        Ok(Shut { solid: if inward { turned_over(shell)? } else { shell.clone() }, volume: volume.abs(), inward })
    });
    told(measured, "a closed shell's volume")
}

/// `answer`, or `None` where there is none, with `what` and why in the log. Errors only on a stop.
fn told<T>(answer: Result<T>, what: &str) -> Result<Option<T>> {
    match answer {
        Ok(answer) => Ok(Some(answer)),
        Err(e) if crate::distance::stop(&e) => Err(e),
        Err(e) => {
            log::warn!(target: "repair", "{what} could not be told: {e}");
            Ok(None)
        }
    }
}

/// Whether `shell` (faces of `part`; `None` for one it has not) is a whole closed shell of `part`
/// that faces outward, as a solid's does; `false` where it can't be told. Errors only on a stop.
fn was_solid(part: &Body, shell: &[Option<usize>]) -> Result<bool> {
    let Some(mut shell) = shell.iter().copied().collect::<Option<Vec<usize>>>() else { return Ok(false) };
    shell.sort_unstable();
    for (_, mut faces, own) in told(closed_shells(part), "the closed shells of the part given")?.unwrap_or_default() {
        faces.sort_unstable();
        if faces == shell {
            return Ok(shut(&own)?.is_some_and(|own| !own.inward));
        }
    }
    Ok(false)
}

/// `body` with `regions` and the sides of the shells `turn` turned over, its faces and edges as
/// they were, and for each face of it the face of `body` it is.
fn with_regions(body: &Body, regions: Vec<b::Region>, turn: &[usize]) -> Result<(Body, Vec<u32>)> {
    let mut out = body.record().clone();
    out.regions = regions;
    for &shell in turn {
        if let Some(b::Shell::Faces { faces, .. }) = out.shells.get_mut(shell) {
            for f in faces {
                f.forward = !f.forward;
            }
        }
    }
    let part = out.canonical().map_err(|e| KernelError::Invalid(format!("nesting a part's shells: {e}")))?;
    let unproved = body.unchecked_faces();
    let unproved = part.faces.iter().enumerate().filter(|(_, was)| unproved.contains(&(**was as usize))).map(|(f, _)| f).collect();
    let nested = Body::from_smlib_record_unchecked(part.brep, unproved)?.with_color(body.color());
    Ok((nested.inherit_regularization_protection(body).inherit_split_lines(&[body]), part.faces))
}

fn shell_index(i: usize) -> Result<u32> {
    u32::try_from(i).map_err(|_| invalid("too many shells"))
}

/// `body` and `patches` sewn within `tol`, with the bad gaps that leaves repaired within `gap`, and
/// for each face the face of `body` it is.
///
/// A closed shell of `body` whose box lies in another shell's box may be a void of the part, or of
/// what the part is once it closes. It has nothing to sew, and SMLib's stitch takes no solid in the
/// material of another: it is set aside, and comes back as it was ([`shells_nested`] places it).
fn sewn(body: &Body, patches: &[Body], tol: f64, gap: f64) -> Result<(Body, Option<crate::GapRepair>, Vec<Option<usize>>)> {
    let aside = enclosed_shells(body).unwrap_or_default();
    let r = body.record();
    let rest: Vec<usize> = (0..r.faces.len()).filter(|f| !aside.contains(f)).collect();
    if aside.is_empty() || rest.is_empty() {
        let all: Vec<&Body> = std::iter::once(body).chain(patches).collect();
        let (sewn, gap) = crate::surfaces::stitch_no_worse(&all, tol, gap, &TOLERANCE_BOUND_TESTS)?;
        let from = faces_from(&sewn);
        return Ok((sewn, gap, from));
    }
    let part = |faces: &[usize]| crate::surfaces::taken(body, r, &faces.iter().map(|f| (*f, false)).collect::<Vec<_>>());
    let (open, shut) = (part(&rest)?, part(&aside.into_iter().collect::<Vec<_>>())?);
    let all: Vec<&Body> = std::iter::once(&open).chain(patches).collect();
    let (sewn, gap) = crate::surfaces::stitch_no_worse(&all, tol, gap, &TOLERANCE_BOUND_TESTS)?;
    let mut from = carried_faces(&faces_from(&open), faces_from(&sewn));
    from.resize(sewn.face_count(), None);
    from.extend(faces_from(&shut));
    let (joined, order) = crate::surfaces::unsewn(&[&sewn, &shut])?;
    let from = order.iter().map(|&f| from.get(f).copied().flatten()).collect();
    Ok((joined.with_color(body.color()), gap, from))
}

/// The faces of the closed shells of `body` whose box lies in another shell's box, ascending; `None`
/// where the kernel cannot box its faces.
fn enclosed_shells(body: &Body) -> Option<std::collections::BTreeSet<usize>> {
    let r = body.record();
    let mut aside = std::collections::BTreeSet::new();
    if r.shells.len() < 2 {
        return Some(aside);
    }
    let boxes = body.face_boxes()?;
    let lamina = lamina_faces(r);
    let shells: Vec<(Vec<usize>, Aabb3)> = r
        .shells
        .iter()
        .filter_map(|s| {
            let b::Shell::Faces { faces, .. } = s else { return None };
            let faces: Vec<usize> = faces.iter().map(|f| f.face as usize).collect();
            let around = faces.iter().filter_map(|&f| boxes.get(f).copied()).reduce(|a, b| a.union(&b))?;
            Some((faces, around))
        })
        .collect();
    for (k, (faces, own)) in shells.iter().enumerate() {
        let within = |(j, (_, other)): (usize, &(Vec<usize>, Aabb3))| j != k && other.contains(own.min) && other.contains(own.max);
        if faces.iter().all(|&f| lamina.get(f) == Some(&false)) && shells.iter().enumerate().any(within) {
            aside.extend(faces);
        }
    }
    Some(aside)
}

/// What [`shells_nested`] makes of a part.
struct Nested {
    body: Body,
    /// The closed shells, by their faces in it, for which it can't be told where they lie, or which
    /// lie in such a one: each is a solid of its own, as the stitch makes one.
    maybe_voids: Vec<Vec<usize>>,
    /// The voids whose shells faced outward: their faces in the part as it was, and in it now.
    turned_in: Vec<(Vec<usize>, Vec<usize>)>,
}

/// `body` with each closed shell that lies in the material of another (`surrounds`) a void of that
/// solid, and each in such a void a solid again; as it is when none lies in another. The open shells
/// stay as they are. Only a shell in the box of another is asked about, so what can't be measured of
/// the others doesn't matter.
fn shells_nested(body: &Body, surrounds: Surrounds) -> Result<Nested> {
    let closed = closed_shells(body)?;
    // For each shell those whose box it is in, or may be in.
    let mut near: Vec<Vec<usize>> = Vec::with_capacity(closed.len());
    for (k, (_, _, c)) in closed.iter().enumerate() {
        let mut around = Vec::new();
        for (j, (_, _, o)) in closed.iter().enumerate() {
            if j != k && told(crate::distance::boxed_in(o, c), "a closed shell's box")?.unwrap_or(true) {
                around.push(j);
            }
        }
        near.push(around);
    }
    if near.iter().all(Vec::is_empty) {
        return Ok(Nested { body: body.clone(), maybe_voids: Vec::new(), turned_in: Vec::new() });
    }
    let mut solids = Vec::with_capacity(closed.len());
    for (k, (_, _, c)) in closed.iter().enumerate() {
        let asked = !near.get(k).is_none_or(Vec::is_empty) || near.iter().any(|n| n.contains(&k));
        solids.push(if asked { shut(c)? } else { None });
    }
    let solid = |k: usize| solids.get(k).and_then(Option::as_ref);
    let volume = |k: &usize| solid(*k).map_or(0.0, |s| s.volume);
    let mut untold = std::collections::BTreeSet::new();
    // For each shell those around it, the nearest (the smallest) last.
    let mut around: Vec<Vec<usize>> = Vec::with_capacity(closed.len());
    for (k, ((_, _, c), near)) in closed.iter().zip(&near).enumerate() {
        let own = solid(k);
        let (mut outer, mut sure) = (Vec::new(), true);
        let mut points: Option<Vec<Vec3>> = None;
        for &j in near {
            let Some(o) = solid(j) else {
                sure = false;
                continue;
            };
            // Of two shells in each other's box only the larger can be around the other.
            if own.is_some_and(|own| (own.volume, k) > (o.volume, j)) {
                continue;
            }
            let c = own.map_or(c, |own| &own.solid);
            let inside = match &points {
                Some(points) => surrounds(&o.solid, c, points),
                None => crate::distance::points_on(c).and_then(|on| surrounds(&o.solid, c, points.insert(on))),
            };
            match told(inside, "whether a closed shell is a void")? {
                Some(true) => {
                    outer.push(j);
                    // Which way it faces is needed to make it a void.
                    sure &= own.is_some();
                }
                Some(false) => {}
                None => sure = false,
            }
        }
        if !sure {
            untold.insert(k);
        }
        outer.sort_by(|a, b| volume(b).total_cmp(&volume(a)));
        around.push(outer);
    }
    while let Some(k) = (0..around.len()).find(|k| !untold.contains(k) && around.get(*k).is_some_and(|o| o.iter().any(|j| untold.contains(j)))) {
        untold.insert(k);
    }
    for (_, outer) in around.iter_mut().enumerate().filter(|(k, _)| untold.contains(k)) {
        outer.clear();
    }
    if untold.is_empty() && around.iter().all(Vec::is_empty) {
        return Ok(Nested { body: body.clone(), maybe_voids: Vec::new(), turned_in: Vec::new() });
    }
    let shut_in: std::collections::HashSet<usize> = closed.iter().map(|(shell, _, _)| *shell).collect();
    let mut outside: Vec<usize> = (0..body.record().shells.len()).filter(|s| !shut_in.contains(s)).collect();
    let (mut inside, mut turn, mut turned_in) = (Vec::with_capacity(closed.len()), Vec::new(), Vec::new());
    for (k, ((shell, faces, c), outer)) in closed.iter().zip(&around).enumerate() {
        let void = outer.len() % 2 == 1;
        // The space inside the shell: the shell round it, then the nearest ones in it.
        let mut shells = vec![shell_index(*shell)?];
        for ((inner, _, _), o) in closed.iter().zip(&around) {
            if o.last() == Some(&k) {
                shells.push(shell_index(*inner)?);
            }
        }
        inside.push(b::Region { shells, void });
        if outer.is_empty() {
            outside.push(*shell);
        }
        let inward = match solid(k) {
            Some(own) => own.inward,
            None => shut(c)?.is_some_and(|own| own.inward),
        };
        if inward != void {
            turn.push(*shell);
            if void {
                turned_in.push(faces);
            }
        }
    }
    outside.sort_unstable();
    let mut regions = vec![b::Region { shells: outside.into_iter().map(shell_index).collect::<Result<_>>()?, void: false }];
    regions.append(&mut inside);
    let (nested, order) = with_regions(body, regions, &turn)?;
    let now =
        |faces: &[usize]| (0..order.len()).filter(|&f| order.get(f).is_some_and(|&was| faces.contains(&(was as usize)))).collect::<Vec<usize>>();
    Ok(Nested {
        maybe_voids: untold.iter().filter_map(|&k| closed.get(k)).map(|(_, faces, _)| now(faces)).collect(),
        turned_in: turned_in.into_iter().map(|faces| (faces.clone(), now(faces))).collect(),
        body: nested,
    })
}

fn largest_tolerance(r: &Brep) -> f64 {
    r.edges.iter().map(|e| e.tolerance).fold(r.tolerance, f64::max)
}

// ---- 1. Faces SMLib refuses -------------------------------------------------------------

/// Whether SMLib takes face `f` of `r` on its own; `Err` with SMLib's reason when it does not.
fn alone(r: &Brep, f: usize) -> Result<std::result::Result<(), String>> {
    let one = crate::surfaces::Parts::of(r, &[(f, false)])?.canonical()?;
    Ok(solidcraft_smlib::Brep::from_record(&one.brep, true).map(|_| ()).map_err(|e| e.to_string()))
}

/// Every face of `record` SMLib refuses on its own, rebuilt where its surface allows (into
/// `report.rebuilt`), else listed (`report.refused`).
fn rebuild_refused(record: &mut Brep, report: &mut RepairReport) -> Result<()> {
    if record.faces.len() > MAX_FACE_PROBES {
        return Err(KernelError::TooLarge(format!("a part of {} faces (the repair looks at most {MAX_FACE_PROBES})", record.faces.len())));
    }
    for f in 0..record.faces.len() {
        let Err(why) = alone(record, f)? else { continue };
        let Some(face) = record.faces.get(f) else { continue };
        let surface = surface_kind(&face.surface);
        match rebuilt_face(record, f) {
            Ok(Some(face)) => {
                let mut trial = record.clone();
                if let Some(slot) = trial.faces.get_mut(f) {
                    *slot = face;
                }
                match alone(&trial, f)? {
                    Ok(()) => {
                        *record = trial;
                        report.rebuilt.push(RebuiltFace { face: f, surface, why });
                    }
                    Err(still) => {
                        report.refused.push(RefusedFace { face: f, surface, why: format!("{why}; rebuilt on its own surface, still: {still}") })
                    }
                }
            }
            Ok(None) => report.refused.push(RefusedFace { face: f, surface, why }),
            Err(e) => report.refused.push(RefusedFace { face: f, surface, why: format!("{why}; not rebuilt: {e}") }),
        }
    }
    Ok(())
}

/// Face `f` of `r` rebuilt on its own surface: a cylinder, cone, sphere or torus face on a
/// NURBS form of the surface laid on arcs from where the face starts
/// ([`solidcraft_kernel_services::brep::form::surface_on_own_arcs`]) instead of its frame's quarter grid, the same surface
/// exactly, with SMLib's own trims of the face's edges on it (`SmlibTrims`, with #18166's proved
/// raise: a repair keeps it, unlike a file's translation, which samples it). The face's edges and
/// loops stay as they were. `None` for a face on another surface.
fn rebuilt_face(r: &Brep, f: usize) -> Result<Option<b::Face>> {
    use solidcore_ops::pcurve::{TrimEdge, TrimFace, TrimUse, Trims};
    let face = r.faces.get(f).ok_or_else(|| invalid(format!("no face {f}")))?;
    if !matches!(face.surface, b::Surface::Cylinder { .. } | b::Surface::Cone { .. } | b::Surface::Sphere { .. } | b::Surface::Torus { .. }) {
        return Ok(None);
    }
    // The face's edges and vertices, numbered here as the trim face takes them.
    let mut local: Vec<u32> = Vec::new();
    let mut vertices: Vec<u32> = Vec::new();
    let mut loops = Vec::with_capacity(face.loops.len());
    let mut boundary = Vec::with_capacity(face.loops.len());
    for l in &face.loops {
        let b::Loop::Edges { edges } = l else { return Ok(None) };
        let mut uses = Vec::with_capacity(edges.len());
        let mut lb = Vec::with_capacity(edges.len());
        for u in edges {
            let e = r.edges.get(u.edge as usize).ok_or_else(|| invalid(format!("no edge {}", u.edge)))?;
            let k = match local.iter().position(|&x| x == u.edge) {
                Some(k) => k,
                None => {
                    local.push(u.edge);
                    local.len() - 1
                }
            };
            uses.push(TrimUse { edge: u32::try_from(k).map_err(|_| invalid("too many edges"))?, forward: u.forward, pcurve: None });
            lb.push((&e.curve, e.interval, u.forward));
        }
        loops.push(uses);
        boundary.push(lb);
    }
    let mut edges = Vec::with_capacity(local.len());
    for &e in &local {
        let edge = r.edges.get(e as usize).ok_or_else(|| invalid(format!("no edge {e}")))?;
        let mut ends = [0u32; 2];
        for (end, v) in ends.iter_mut().zip(edge.vertices) {
            let k = match vertices.iter().position(|&x| x == v) {
                Some(k) => k,
                None => {
                    vertices.push(v);
                    vertices.len() - 1
                }
            };
            *end = u32::try_from(k).map_err(|_| invalid("too many vertices"))?;
        }
        edges.push(TrimEdge { curve: &edge.curve, nurbs: edge.nurbs.as_deref(), interval: edge.interval, vertices: ends, tolerance: edge.tolerance });
    }
    let points = vertices
        .iter()
        .map(|&v| r.vertices.get(v as usize).map(|v| v.point).ok_or_else(|| invalid(format!("no vertex {v}"))))
        .collect::<Result<Vec<_>>>()?;
    // The face's tolerance: its edges' and the record's.
    let reach = local.iter().filter_map(|&e| r.edges.get(e as usize)).map(|e| e.tolerance).fold(r.tolerance, f64::max);
    let extent = solidcore_ops::eval_surface::extent(&face.surface, &boundary, reach)
        .map_err(|e| invalid(e.to_string()))?
        .ok_or_else(|| invalid("its boundary does not lie on its surface"))?;
    let (form, domain) = solidcraft_kernel_services::brep::form::surface_on_own_arcs(&face.surface, extent, reach)
        .ok_or_else(|| invalid("no NURBS form of its surface over its boundary"))?;
    // No vertex reach: the repaired face keeps its edges' tolerances, so SMLib may not move an
    // edge's end farther than they cover.
    let trim = TrimFace {
        surface: &face.surface,
        nurbs: Some(&form),
        domain,
        edges,
        vertices: points,
        vertex_tolerances: Vec::new(),
        loops,
        tolerance: r.tolerance,
    };
    let pcurves = solidcraft_smlib::pcurves::SmlibTrims.trims(&trim).map_err(KernelError::Failed)?;
    let mut out = face.clone();
    out.nurbs = Some(form.into());
    out.domain = domain;
    let mut it = pcurves.into_iter();
    for l in &mut out.loops {
        let b::Loop::Edges { edges } = l else { continue };
        let pcs = it.next().ok_or_else(|| invalid("pcurves of a loop"))?;
        for (u, pc) in edges.iter_mut().zip(pcs) {
            u.pcurve = pc.into();
        }
    }
    Ok(Some(out))
}

// ---- 2. Gaps ----------------------------------------------------------------------------

/// The edges of `r` only one face uses.
fn free_edges(r: &Brep) -> Result<Vec<u32>> {
    let free: Vec<u32> =
        (0..r.edges.len()).filter(|&e| r.edges.get(e).is_some_and(|e| e.uses.len() == 1)).filter_map(|e| u32::try_from(e).ok()).collect();
    if free.len() > MAX_FREE_EDGES {
        return Err(KernelError::TooLarge(format!("a part with {} free edges (the repair pairs at most {MAX_FREE_EDGES})", free.len())));
    }
    Ok(free)
}

/// Two free edges within the gap of each other.
#[derive(Clone, Debug, PartialEq)]
struct Pair {
    #[cfg(test)]
    edges: [u32; 2],
    faces: [usize; 2],
    gap: f64,
    at: Vec3,
}

/// An edge's points, evenly in its parameter (ends included).
fn points(r: &Brep, e: u32, n: usize) -> Vec<Vec3> {
    let Some(edge) = r.edges.get(e as usize) else { return Vec::new() };
    let Ok(c) = ExactCurve::read(edge.parameters()) else { return Vec::new() };
    let [t0, t1] = edge.interval;
    (0..=n).filter_map(|k| c.point(t0 + (t1 - t0) * k as f64 / n as f64)).collect()
}

/// The widest distance from a point of edge `a` to edge `b` (each of `a`'s points to its nearest
/// point on `b`), `None` where `b` cannot be evaluated.
fn reach(r: &Brep, a: &[Vec3], b: u32) -> Option<f64> {
    let edge = r.edges.get(b as usize)?;
    let c = ExactCurve::read(edge.parameters()).ok()?;
    let ends = [c.point(edge.interval[0])?, c.point(edge.interval[1])?];
    a.iter()
        .map(|p| {
            let inside = crate::surfaces::nearest_parameter(&c, edge.interval, *p).map_or(f64::INFINITY, |(_, d)| d);
            inside.min(ends[0].dist(*p)).min(ends[1].dist(*p))
        })
        .try_fold(0.0f64, |m, d| d.is_finite().then_some(m.max(d)))
}

/// Coordinate axis selected for 1D sweep-and-prune over free-edge AABBs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SweepAxis {
    X,
    Y,
    Z,
}

/// Free-edge bounding box projected onto `(sweep, other_u, other_v)` for sweep-and-prune.
#[derive(Clone, Copy)]
struct SweepEntry {
    s_lo: f64,
    s_hi: f64,
    u_lo: f64,
    u_hi: f64,
    v_lo: f64,
    v_hi: f64,
    orig_idx: usize,
    face: usize,
    edge: u32,
}

impl SweepEntry {
    fn new(axis: SweepAxis, orig_idx: usize, edge: u32, face: usize, lo: Vec3, hi: Vec3) -> Self {
        let (s_lo, s_hi, u_lo, u_hi, v_lo, v_hi) = match axis {
            SweepAxis::X => (lo.x, hi.x, lo.y, hi.y, lo.z, hi.z),
            SweepAxis::Y => (lo.y, hi.y, lo.x, hi.x, lo.z, hi.z),
            SweepAxis::Z => (lo.z, hi.z, lo.x, hi.x, lo.y, hi.y),
        };
        Self { s_lo, s_hi, u_lo, u_hi, v_lo, v_hi, orig_idx, face, edge }
    }
}

/// Choose the coordinate axis with the widest spread of valid free-edge AABB lower bounds
/// (breaking ties by total span), returning the axis and count of valid entries.
fn choose_sweep_axis(boxes: &[Option<(Vec3, Vec3)>], face_of: &[Option<usize>]) -> (SweepAxis, usize) {
    let mut min_lo = Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
    let mut max_lo = Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    let mut max_hi = Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    let mut count = 0usize;
    for (bbox, face) in boxes.iter().zip(face_of.iter()) {
        let (Some((lo, hi)), Some(_)) = (bbox, face) else { continue };
        min_lo = min_lo.min(*lo);
        max_lo = max_lo.max(*lo);
        max_hi = max_hi.max(*hi);
        count += 1;
    }
    if count < 2 {
        return (SweepAxis::X, count);
    }
    // Scale by 0.5 before subtracting to avoid overflow on extreme finite coordinates.
    let sx = (0.5 * max_lo.x - 0.5 * min_lo.x, 0.5 * max_hi.x - 0.5 * min_lo.x);
    let sy = (0.5 * max_lo.y - 0.5 * min_lo.y, 0.5 * max_hi.y - 0.5 * min_lo.y);
    let sz = (0.5 * max_lo.z - 0.5 * min_lo.z, 0.5 * max_hi.z - 0.5 * min_lo.z);
    let cmp_spread = |a: (f64, f64), b: (f64, f64)| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1));
    let mut best_axis = SweepAxis::X;
    let mut best = sx;
    if cmp_spread(sy, best).is_gt() {
        best_axis = SweepAxis::Y;
        best = sy;
    }
    if cmp_spread(sz, best).is_gt() {
        best_axis = SweepAxis::Z;
    }
    (best_axis, count)
}

/// Exact O(F^2) linear candidate search fallback used when `gap` or any edge AABB is non-finite
/// (or `gap < 0.0`).
fn pair_up_linear(
    r: &Brep,
    free: &[u32],
    samples: &[Vec<Vec3>],
    boxes: &[Option<(Vec3, Vec3)>],
    face_of: &[Option<usize>],
    gap: f64,
) -> Vec<(f64, usize, usize, u32, u32)> {
    let mut candidates = Vec::new();
    for (i, &a) in free.iter().enumerate() {
        let (Some(Some((alo, ahi))), Some(&fa), Some(sa)) = (boxes.get(i), face_of.get(i), samples.get(i)) else {
            continue;
        };
        for (j_off, &b) in free.get(i + 1..).into_iter().flatten().enumerate() {
            let j = i + 1 + j_off;
            let (Some(Some((blo, bhi))), Some(&fb)) = (boxes.get(j), face_of.get(j)) else {
                continue;
            };
            let apart = (blo.x - ahi.x).max(alo.x - bhi.x).max(blo.y - ahi.y).max(alo.y - bhi.y).max(blo.z - ahi.z).max(alo.z - bhi.z);
            if apart > gap || fa == fb {
                continue;
            }
            let Some(sb) = samples.get(j) else { continue };
            let Some(d) = reach(r, sa, b).zip(reach(r, sb, a)).map(|(x, y)| x.max(y)) else { continue };
            if d <= gap {
                candidates.push((d, i, j, a, b));
            }
        }
    }
    candidates
}

/// The free edges that pair up within `gap`, both ways (each edge's every point near the other),
/// each edge in at most one pair: the closest pairs first. An edge of a face with itself is not
/// a gap.
fn pair_up(r: &Brep, free: &[u32], gap: f64) -> Vec<Pair> {
    if free.len() < 2 {
        return Vec::new();
    }
    let samples: Vec<Vec<Vec3>> = free.iter().map(|&e| points(r, e, GAP_SAMPLES)).collect();
    let boxes: Vec<Option<(Vec3, Vec3)>> = samples
        .iter()
        .map(|s| {
            let first = *s.first()?;
            Some(s.iter().fold((first, first), |(lo, hi), p| (lo.min(*p), hi.max(*p))))
        })
        .collect();
    let face_of: Vec<Option<usize>> = free.iter().map(|&e| r.edges.get(e as usize).and_then(|e| e.uses.first()).map(|u| u.face as usize)).collect();

    let all_boxes_finite =
        boxes.iter().all(|bbox| bbox.is_none_or(|(lo, hi)| lo.is_finite() && hi.is_finite() && lo.x <= hi.x && lo.y <= hi.y && lo.z <= hi.z));

    let mut candidates = if gap.is_finite() && gap >= 0.0 && all_boxes_finite {
        let (axis, valid_count) = choose_sweep_axis(&boxes, &face_of);
        if valid_count < 2 {
            return Vec::new();
        }
        let mut entries = Vec::with_capacity(valid_count);
        for (orig_idx, ((&edge, bbox), &face)) in free.iter().zip(boxes.iter()).zip(face_of.iter()).enumerate() {
            let (Some((lo, hi)), Some(face)) = (*bbox, face) else { continue };
            entries.push(SweepEntry::new(axis, orig_idx, edge, face, lo, hi));
        }
        entries.sort_unstable_by(|a, b| a.s_lo.total_cmp(&b.s_lo).then_with(|| a.orig_idx.cmp(&b.orig_idx)));

        let mut candidates = Vec::new();
        for (p, &ep) in entries.iter().enumerate() {
            for eq in entries.get(p + 1..).into_iter().flatten() {
                // IEEE-754 subtraction is monotone in `eq.s_lo` for finite coordinates, so once
                // `eq.s_lo - ep.s_hi > gap` holds, every subsequent entry also fails `apart > gap`.
                if eq.s_lo - ep.s_hi > gap {
                    break;
                }
                if ep.face == eq.face || eq.u_lo - ep.u_hi > gap || ep.u_lo - eq.u_hi > gap || eq.v_lo - ep.v_hi > gap || ep.v_lo - eq.v_hi > gap {
                    continue;
                }
                // Normalize to `(lo_idx, hi_idx)` so `reach` arguments and tie-breaking match the
                // original `for i in 0..free.len() { for j in i + 1..free.len() }` loop bit-for-bit.
                let (lo_idx, hi_idx, a, b) = if ep.orig_idx < eq.orig_idx {
                    (ep.orig_idx, eq.orig_idx, ep.edge, eq.edge)
                } else {
                    (eq.orig_idx, ep.orig_idx, eq.edge, ep.edge)
                };
                let (Some(sa), Some(sb)) = (samples.get(lo_idx), samples.get(hi_idx)) else { continue };
                let Some(d_ab) = reach(r, sa, b) else { continue };
                if d_ab > gap {
                    continue;
                }
                let Some(d_ba) = reach(r, sb, a) else { continue };
                let d = d_ab.max(d_ba);
                if d <= gap {
                    candidates.push((d, lo_idx, hi_idx, a, b));
                }
            }
        }
        candidates
    } else {
        pair_up_linear(r, free, &samples, &boxes, &face_of, gap)
    };

    // Sort by `(d, lo_idx, hi_idx)` so equal-distance ties match stable `sort_by(d)` on the
    // original lexicographic `(i, j)` iteration order.
    candidates.sort_unstable_by(|x, y| x.0.total_cmp(&y.0).then_with(|| (x.1, x.2).cmp(&(y.1, y.2))));

    let mut taken = std::collections::HashSet::new();
    let mut out = Vec::new();
    for (d, lo_idx, hi_idx, a, b) in candidates {
        if taken.contains(&a) || taken.contains(&b) {
            continue;
        }
        let (Some(fa), Some(fb)) = (face_of.get(lo_idx).copied().flatten(), face_of.get(hi_idx).copied().flatten()) else {
            continue;
        };
        taken.insert(a);
        taken.insert(b);
        let at = points(r, a, 2).get(1).copied().unwrap_or(Vec3::ZERO);
        out.push(Pair {
            #[cfg(test)]
            edges: [a, b],
            faces: [fa, fb],
            gap: d,
            at,
        });
    }
    out
}

// ---- 3. Holes ---------------------------------------------------------------------------

/// The edges `rest` of `r` in chains joined at shared vertices: each a loop around a hole (or an
/// open run where the boundary does not close).
fn loops_of(r: &Brep, rest: &[u32]) -> Vec<Vec<u32>> {
    let mut by_vertex: std::collections::HashMap<u32, Vec<u32>> = std::collections::HashMap::new();
    for &e in rest {
        if let Some(edge) = r.edges.get(e as usize) {
            for v in edge.vertices {
                by_vertex.entry(v).or_default().push(e);
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for &start in rest {
        if !seen.insert(start) {
            continue;
        }
        let mut chain = vec![start];
        let mut stack = vec![start];
        while let Some(e) = stack.pop() {
            let Some(edge) = r.edges.get(e as usize) else { continue };
            for v in edge.vertices {
                for &n in by_vertex.get(&v).into_iter().flatten() {
                    if seen.insert(n) {
                        chain.push(n);
                        stack.push(n);
                    }
                }
            }
        }
        out.push(chain);
    }
    out
}

/// The hole a loop of free edges bounds, and how a patch would meet the faces around it:
/// positional (G0 — the loop's plane when planar, else a smooth height field over it) when every
/// face around it is a plane, else tangent (G1) to them. Forcing G1 along planar walls that meet
/// the opening at an angle turns a slightly bowed or twisted rim into a tall dome.
fn hole(r: &Brep, edges: &[u32]) -> Hole {
    let mut faces: Vec<usize> = edges.iter().filter_map(|&e| r.edges.get(e as usize)?.uses.first().map(|u| u.face as usize)).collect();
    faces.sort_unstable();
    faces.dedup();
    let at: Vec<Vec3> = edges.iter().filter_map(|&e| points(r, e, 2).get(1).copied()).collect();
    let planes = !faces.is_empty() && faces.iter().all(|&f| r.faces.get(f).is_some_and(|face| plane_of(&face.surface).is_some()));
    Hole { faces, edges: at, continuity: if planes { Continuity::G0 } else { Continuity::G1 }, patched: false, why: None }
}

/// A plane surface's point and unit normal.
fn plane_of(s: &b::Surface) -> Option<(Vec3, Vec3)> {
    let (o, u, v) = match s {
        b::Surface::Plane { origin, u_axis, v_axis } => (v3(*origin), v3(*u_axis), v3(*v_axis)),
        b::Surface::PlaneThrough { origin, u_point, v_point } => (v3(*origin), v3(*u_point) - v3(*origin), v3(*v_point) - v3(*origin)),
        _ => return None,
    };
    Some((o, u.cross(v).normalized()?))
}

/// Each hole as the refusal names it; with `patch_asked`, the reason its patch failed too.
fn hole_descriptions(holes: &[Hole], patch_asked: bool) -> Vec<String> {
    holes
        .iter()
        .map(|h| {
            let around = format!(
                "a loop of {} edges around faces {}",
                h.edges.len(),
                h.faces.iter().map(|f| (f + 1).to_string()).collect::<Vec<_>>().join(", ")
            );
            match (&h.why, patch_asked) {
                (Some(why), true) => format!("{around}: the patch failed: {why}"),
                _ => around,
            }
        })
        .collect()
}

/// Merge a post-stitch bad-gap repair summary into `slot`.
fn merge_gap_report(slot: &mut Option<crate::GapRepair>, next: Option<crate::GapRepair>) {
    let Some(next) = next else { return };
    match slot {
        None => *slot = Some(next),
        Some(prev) => {
            prev.moved_vertices += next.moved_vertices;
            prev.grown_edges += next.grown_edges;
            prev.grown_vertices += next.grown_vertices;
            prev.largest_gap = prev.largest_gap.max(next.largest_gap);
            prev.largest_tolerance = prev.largest_tolerance.max(next.largest_tolerance);
            prev.failed[1] = next.failed[1];
            prev.check = next.check;
        }
    }
}

/// `body` with each hole patched (Patch on its loop, at its continuity) and the patches sewn in
/// along the hole's own edges; a hole whose patch fails keeps why. `loops` are the holes' edges, one
/// for one. A flat loop around others in its plane bounds one face with them
/// ([`crate::fill::holed_loops`]): a patch on each loop alone would cover the inner ones twice.
/// Loose sheets of faces ([`loose_sheets`]) are left out with their patches, and their edges are no
/// holes of the part then; `source` is, for each face of `body`, the face of the part given to the
/// repair it is. Last of the answer: for each face of it, the face of `body` it is.
fn patch_holes(
    body: Body,
    loops: &[Vec<u32>],
    holes: &mut Vec<Hole>,
    repair_gap: f64,
    source: &[Option<usize>],
) -> Result<(Body, Option<crate::GapRepair>, Vec<LooseFaces>, Vec<Option<usize>>)> {
    let all: Vec<Option<usize>> = (0..body.record().faces.len()).map(Some).collect();
    let mut patches = Vec::new();
    // The body's edges each patch runs along, one for one with `patches`.
    let mut along: Vec<Vec<usize>> = Vec::new();
    let edges: Vec<Vec<usize>> = loops.iter().map(|l| l.iter().map(|&e| e as usize).collect()).collect();
    let mut together = std::collections::HashSet::new();
    for group in crate::fill::holed_loops(&body, &edges)? {
        let made = crate::fill::patch_holed_loop(&body, &group);
        for &k in &group.loops {
            together.insert(k);
            let Some(h) = holes.get_mut(k) else { continue };
            h.continuity = Continuity::G0;
            match &made {
                Ok(_) => h.patched = true,
                Err(e) => h.why = Some(e.to_string()),
            }
        }
        if let Ok(p) = made {
            patches.push(p);
            along.push(group.loops.iter().filter_map(|&k| edges.get(k)).flatten().copied().collect());
        }
    }
    for (k, h) in holes.iter_mut().enumerate() {
        if together.contains(&k) {
            continue;
        }
        let spec = crate::PatchSpec { continuity: h.continuity, ..crate::PatchSpec::default() };
        match crate::patch_edges_with(&body, &h.edges, &spec) {
            Ok(p) => {
                patches.push(p);
                along.push(edges.get(k).cloned().unwrap_or_default());
                h.patched = true;
            }
            // A cancel is no reason of the hole's: it ends the repair.
            Err(e @ KernelError::Stopped(_)) => return Err(e),
            Err(e) => h.why = Some(e.to_string()),
        }
    }
    let loose = loose_sheets(&body, &along, &patches, source)?;
    if patches.is_empty() && loose.is_empty() {
        return Ok((body, None, Vec::new(), all));
    }
    let out: std::collections::HashSet<usize> = loose.iter().flat_map(|l| l.faces.iter().copied()).collect();
    let left_out: std::collections::HashSet<usize> = loose.iter().flat_map(|l| l.patches.iter().copied()).collect();
    let patches: Vec<Body> = patches.into_iter().enumerate().filter(|(i, _)| !left_out.contains(i)).map(|(_, p)| p).collect();
    let named = loose.iter().map(|l| named_loose(&body, l, &out, source)).collect::<Result<Vec<_>>>()?;
    holes.retain(|h| h.faces.is_empty() || !h.faces.iter().all(|f| out.contains(f)));
    let (body, stay) = if out.is_empty() {
        (body, all)
    } else {
        let gone: Vec<usize> = out.into_iter().collect();
        let left = crate::surfaces::remove_faces(&body, &gone)?;
        let stay = faces_from(&left);
        (left.with_color(body.color()).inherit_regularization_protection(&body), stay)
    };
    let tol = patches.iter().map(|p| largest_tolerance(p.record())).fold(body.tolerance(), f64::max);
    if patches.is_empty() {
        // Only loose sheets went: the part left is as it was.
        return Ok((body, None, named, stay));
    }
    // A patch's edges are the hole's own: they meet within those edges' tolerances.
    let (closed, gap, from) = sewn(&body, &patches, tol * 2.0, repair_gap)?;
    Ok((closed, gap, named, carried_faces(&stay, from)))
}

/// A sheet of faces of a body that belongs to no shell of a solid.
struct LooseSheet {
    faces: Vec<usize>,
    /// The patches on its edges.
    patches: Vec<usize>,
}

/// The sheets of `body`'s faces that enclose no volume with `patches` sewn in (`along`: the edges of
/// `body` each runs along), read piece by piece, a piece being the faces that shared edges join
/// ([`solidcore_ops::record_check::patched_pieces`]):
///
/// - A flat sheet its patches only double. It is no part of a solid whatever the rest is.
/// - A sheet on one curved surface, where everything else closes. A tangent patch on it folds back
///   over it and is refused, or makes a lens of it that is in no part. One that comes round so far
///   that its flat view is no more than half of it (a tube, half a ball) is the wall of something
///   that is missing the rest: it stays, patched or with its holes named.
///
/// Asked before the patches are sewn in: SMLib cannot sew a sheet and a patch lying on it when they
/// are all there is, and beside another shell the closed pair hides behind that shell's volume.
/// Refused ([`RepairRefusal::LooseFaces`]) when flat sheets are all the repair would find to do:
/// the rest is not there, or has no patch and stays open.
fn loose_sheets(body: &Body, along: &[Vec<usize>], patches: &[Body], source: &[Option<usize>]) -> Result<Vec<LooseSheet>> {
    use solidcore_ops::record_check::{Shut, patched_pieces};
    let r = body.record();
    let at = body.outline_bounds();
    let (min, max) = ([at.min.x, at.min.y, at.min.z], [at.max.x, at.max.y, at.max.z]);
    let fills: Vec<_> = patches.iter().map(Body::record).collect();
    let pieces = patched_pieces(r, along, &fills, min, max).map_err(|e| crate::body::ops_failure("patch holes", e))?;
    let (mut flat, mut open, mut lens) = (Vec::new(), Vec::new(), Vec::new());
    let (mut kept, mut kept_patches) = (0, 0);
    for piece in pieces {
        let sheet = LooseSheet { faces: piece.faces, patches: piece.patches };
        match piece.shut {
            Shut::Doubled => flat.push(sheet),
            Shut::Open => open.push(sheet),
            Shut::Closed if !sheet.patches.is_empty() && is_part_of_one_side(body, &sheet.faces)? => lens.push(sheet),
            Shut::Closed => {
                kept += 1;
                kept_patches += sheet.patches.len();
            }
        }
    }
    if kept > 0 {
        let mut all_loose = true;
        for sheet in &open {
            all_loose = all_loose && is_part_of_one_side(body, &sheet.faces)?;
        }
        if all_loose {
            flat.append(&mut open);
            flat.append(&mut lens);
            return Ok(flat);
        }
    }
    kept_patches += open.iter().chain(&lens).map(|s| s.patches.len()).sum::<usize>();
    if flat.is_empty() || kept_patches > 0 {
        return Ok(flat);
    }
    let mut faces: Vec<usize> = flat.iter().flat_map(|s| &s.faces).filter_map(|&f| source.get(f).copied().flatten()).collect();
    faces.sort_unstable();
    faces.dedup();
    Err(RepairRefusal::LooseFaces { faces }.into())
}

/// Whether the sheet `faces` of `body` is on one surface and comes round less than a half ball does:
/// its flat view ([`solidcore_ops::record_check::sheet_view_area`]) is more than half its area.
/// `false` where that can't be told.
fn is_part_of_one_side(body: &Body, faces: &[usize]) -> Result<bool> {
    let Some((&first, rest)) = faces.split_first() else { return Ok(false) };
    if !rest.is_empty() {
        let Some(surface) = crate::face_surface(body, first) else { return Ok(false) };
        let region = body.outline_bounds();
        let same = |&f: &usize| crate::face_surface(body, f).is_some_and(|s| crate::same_surface(&surface, &s, body.tolerance(), &region));
        if !rest.iter().all(same) {
            return Ok(false);
        }
    }
    let Some(view) = solidcore_ops::record_check::sheet_view_area(body.record(), faces).map_err(|e| crate::body::ops_failure("patch holes", e))?
    else {
        return Ok(false);
    };
    let mut area = 0.0;
    for &f in faces {
        let Some(of) = body.face_area(f)? else { return Ok(false) };
        area += of;
    }
    Ok(area > 0.0 && view > 0.5 * area)
}

/// `sheet` of `body` as the report names it: its faces as the part given to the repair numbers them,
/// a point on it, and how far it is from the faces that stay (all but `out`).
fn named_loose(body: &Body, sheet: &LooseSheet, out: &std::collections::HashSet<usize>, source: &[Option<usize>]) -> Result<LooseFaces> {
    let stay: Vec<usize> = (0..body.face_count()).filter(|f| !out.contains(f)).collect();
    let near = crate::faces_closest(body, &sheet.faces, body, &stay)?.ok_or_else(|| invalid("a mesh body has no loose faces"))?;
    // The middle of a curved or holed face lies beside it: the point of the face nearest to it.
    let middle = match sheet.faces.first() {
        Some(&f) => body.face_centroid(f)?.map(|(_, middle)| (f, middle)),
        None => None,
    };
    let at = match middle {
        Some((f, middle)) => crate::point_closest(middle, body, crate::Members::Faces(&[f]))?.map(|found| found.to),
        None => None,
    };
    let mut faces: Vec<usize> = sheet.faces.iter().filter_map(|&f| source.get(f).copied().flatten()).collect();
    faces.sort_unstable();
    faces.dedup();
    Ok(LooseFaces { faces, at: at.unwrap_or(near.from), nearest_gap: near.distance })
}

/// `source` (for each face of a body, the face of the part given to the repair it is) carried over
/// a step whose result's faces were the faces `was` of that body; `None` where either is not known.
fn carried_faces(source: &[Option<usize>], was: impl IntoIterator<Item = Option<usize>>) -> Vec<Option<usize>> {
    was.into_iter().map(|f| source.get(f?).copied().flatten()).collect()
}

/// For each face of `body` the face of the first body it was made from that it is, as its history
/// says.
fn faces_from(body: &Body) -> Vec<Option<usize>> {
    body.history().map_or_else(Vec::new, |h| h.faces.iter().map(sewn_from).collect())
}

/// The face of the one body sewn that a sewn face is; `None` where the history does not name one.
fn sewn_from(face: &crate::history::FaceProv) -> Option<usize> {
    match face.origins.as_slice() {
        [crate::history::FaceOrigin::Face { operand: 0, face }] => Some(*face),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{box_solid, copy_faces, measure, stitch, transform};
    use cad_geom::det::DetMath;

    /// The six faces of a 10 × 20 × 30 box, each its own surface body: bottom, top, then the sides.
    fn box_faces() -> Vec<Body> {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        [[5.0, 10.0, 0.0], [5.0, 10.0, 30.0], [0.0, 10.0, 15.0], [10.0, 10.0, 15.0], [5.0, 0.0, 15.0], [5.0, 20.0, 15.0]]
            .iter()
            .map(|p| copy_faces(&b, &[v3(*p)]).unwrap())
            .collect()
    }

    /// The box without its top: an open part with a hole the four sides and their plane bound.
    fn open_box(faces: &[Body]) -> Body {
        stitch(&[&faces[0], &faces[2], &faces[3], &faces[4], &faces[5]], 0.0).unwrap()
    }

    #[test]
    fn a_gap_between_faces_is_sewn_each_sewn_edge_carrying_its_gap() {
        let faces = box_faces();
        let open = open_box(&faces);
        // The lid 0.05 mm above the walls: one part of six faces whose top edges pair up 0.05 apart.
        let lid = transform(&faces[1], Vec3::new(0.0, 0.0, 0.05), Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), 0.0).unwrap();
        let part = stitch(&[&open, &lid], 1e-6).unwrap();
        assert_eq!(part.record().edges.iter().filter(|e| e.uses.len() == 1).count(), 8, "the gap's edges are free");
        let opts = RepairOptions { gap: 0.1, patch_holes: false, heal_first: true };
        let (fixed, report) = repair(&part, &opts).unwrap();
        assert_eq!(report.sewn.len(), 4, "{report:?}");
        assert!(report.sewn.iter().all(|g| (g.gap - 0.05).abs() < 1e-6), "{report:?}");
        assert!(report.holes.is_empty() && report.rebuilt.is_empty());
        assert!(report.closed && report.modelling, "{report:?}");
        assert_eq!(report.faces, [6, 6]);
        let volume = measure(&fixed).unwrap().volume;
        assert!((6000.0..=6010.0).contains(&volume), "{volume}");
        // Only the four sewn edges carry the gap; the body's tolerance and every other edge's
        // stay SMLib's own.
        let r = fixed.record();
        assert_eq!(r.tolerance, part.tolerance());
        let loose: Vec<f64> = r.edges.iter().map(|e| e.tolerance).filter(|t| *t > 0.01).collect();
        assert_eq!(loose.len(), 4, "{loose:?}");
        assert!(loose.iter().all(|t| *t >= 0.05 && *t <= 0.25), "{loose:?}");
        // A gap wider than asked for is not sewn: the free edges then bound holes.
        let err = repair(&part, &RepairOptions { gap: 0.01, patch_holes: false, heal_first: true }).unwrap_err().to_string();
        assert!(err.contains("nothing sewn"), "{err}");
    }

    #[test]
    fn a_refusal_after_patching_says_why_each_patch_failed_not_to_patch() {
        let hole = |why: Option<&str>| Hole {
            faces: vec![0, 1, 2],
            edges: vec![Vec3::ZERO; 3],
            continuity: Continuity::G1,
            patched: false,
            why: why.map(str::to_string),
        };
        let asked = hole_descriptions(&[hole(Some("not supported yet: three corners"))], true);
        assert_eq!(asked, ["a loop of 3 edges around faces 1, 2, 3: the patch failed: not supported yet: three corners"]);
        // Patching not asked: the loop is only offered.
        assert_eq!(hole_descriptions(&[hole(None)], false), ["a loop of 3 edges around faces 1, 2, 3"]);
    }

    #[test]
    fn a_hole_is_offered_then_patched_flat_in_the_plane_around_it() {
        let open = open_box(&box_faces());
        let opts = RepairOptions { gap: 0.2, patch_holes: false, heal_first: true };
        let err = repair(&open, &opts).unwrap_err().to_string();
        assert!(err.contains("a loop of 4 edges"), "{err}");
        // Planar walls around a planar loop: the patch is the loop's plane.
        let (fixed, report) = repair(&open, &RepairOptions { patch_holes: true, ..opts }).unwrap();
        let [hole] = report.holes.as_slice() else { panic!("{report:?}") };
        assert_eq!((hole.faces.len(), hole.edges.len(), hole.continuity, hole.patched), (4, 4, Continuity::G0, true), "{hole:?}");
        assert!(report.closed && report.modelling, "{report:?}");
        assert_eq!(report.faces, [5, 6]);
        assert!((measure(&fixed).unwrap().volume - 6000.0).abs() < 1e-6);
    }

    /// `solid` without its faces at `gone`, repaired with its holes patched: the solid again, each
    /// missing face one face. The area is checked too: a face covered twice adds to it.
    #[track_caller]
    fn comes_back(solid: &Body, gone: &[[f64; 3]], holes: usize) {
        let want = measure(solid).unwrap();
        let gone: std::collections::BTreeSet<usize> = gone.iter().map(|p| crate::surfaces::nearest_face(solid, v3(*p)).unwrap()).collect();
        let kept: Vec<Vec3> = (0..solid.face_count()).filter(|f| !gone.contains(f)).map(|f| on_face(solid, f)).collect();
        let open = copy_faces(solid, &kept).unwrap();
        assert_eq!(open.face_count() + gone.len(), solid.face_count());
        let (fixed, report) = repair(&open, &RepairOptions { gap: 0.2, patch_holes: true, heal_first: true }).unwrap();
        assert_eq!(report.holes.len(), holes, "{report:?}");
        assert!(report.holes.iter().all(|h| h.patched && h.why.is_none() && h.continuity == Continuity::G0), "{report:?}");
        assert!(report.closed && report.modelling && report.check.is_none(), "{report:?}");
        assert_eq!(fixed.face_count(), solid.face_count());
        let got = measure(&fixed).unwrap();
        assert!((got.volume - want.volume).abs() < 1e-6 * want.volume, "volume {} against {}", got.volume, want.volume);
        assert!((got.area - want.area).abs() < 1e-6 * want.area, "area {} against {}", got.area, want.area);
    }

    /// A point inside face `f`, off its edges: the middle of its largest display triangle.
    fn on_face(body: &Body, f: usize) -> Vec3 {
        let m = body.mesh(&crate::MeshTolerance::chord(body.size() * 2e-4)).unwrap();
        let of = m.triangles.iter().zip(&m.tri_face).filter(|(_, g)| **g as usize == f).filter_map(|(t, _)| m.tri(t));
        let [a, b, c] = of.max_by(|x, y| (x[1] - x[0]).cross(x[2] - x[0]).len().total_cmp(&(y[1] - y[0]).cross(y[2] - y[0]).len())).unwrap();
        (a + b + c) / 3.0
    }

    fn cut(a: &Body, b: &Body) -> Body {
        crate::boolean(a, b, crate::BoolOp::Cut).unwrap().unwrap()
    }

    fn bore(x: f64, y: f64, z: f64, r: f64, h: f64) -> Body {
        crate::cylinder(Vec3::new(x, y, z), Vec3::Z, r, h).unwrap()
    }

    #[test]
    fn every_flat_side_is_repaired_in_its_own_plane() {
        // On the side walls the edges in discovery order used to cancel in the area vector.
        for size in [Vec3::new(20.0, 20.0, 10.0), Vec3::new(40.0, 24.0, 10.0)] {
            let block = box_solid(Vec3::ZERO, size).unwrap();
            let axis = Vec3::new(1.0, 2.0, 3.0).normalized().unwrap();
            let turned = transform(&block, Vec3::ZERO, Vec3::ZERO, axis, std::f64::consts::FRAC_PI_6).unwrap();
            for solid in [&block, &turned] {
                assert_eq!(solid.face_count(), 6);
                for face in 0..solid.face_count() {
                    let p = on_face(solid, face);
                    comes_back(solid, &[[p.x, p.y, p.z]], 1);
                }
            }
        }
        // A side with a bore needs one face with an inner loop, not two caps.
        let block = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 10.0)).unwrap();
        let drill = crate::cylinder(Vec3::new(-1.0, 10.0, 5.0), Vec3::X, 3.0, 22.0).unwrap();
        comes_back(&cut(&block, &drill), &[[20.0, 2.0, 5.0]], 2);
    }

    #[test]
    fn a_planar_rim_on_a_curved_wall_still_calls_for_a_tangent_patch() {
        let cylinder = bore(0.0, 0.0, 0.0, 5.0, 10.0);
        let top = crate::surfaces::nearest_face(&cylinder, Vec3::new(0.0, 0.0, 10.0)).unwrap();
        let kept: Vec<_> = (0..cylinder.face_count()).filter(|&f| f != top).map(|f| on_face(&cylinder, f)).collect();
        let open = copy_faces(&cylinder, &kept).unwrap();
        let record = open.record();
        let edges = free_edges(record).unwrap();
        assert!(!edges.is_empty());
        assert_eq!(hole(record, &edges).continuity, Continuity::G1);
    }

    /// #40418: a missing face bounded only by planar walls whose rim is slightly off flat (arched
    /// or twisted) must close smoothly near the rim, not bulge into a tall G1 dome.
    #[test]
    fn a_slightly_off_flat_rim_on_planar_walls_closes_without_a_dome() {
        use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
        let xz = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
        // Independently derived circular-arc fixtures for chord 40 (h = 20) over a 40 × 20 × 10 mm
        // block: `(rise, cy, radius, a_start, sweep, want_volume)` where
        // `r = (h^2 + rise^2) / (2 rise)`, `cy = 10 + rise - r`, and
        // `V = 8000 + 20 * (r^2 * asin(h / r) - h * (r - rise))`.
        let arches: [(f64, f64, f64, f64, f64, f64); 5] = [
            (0.000_01, -19_999_989.999_995, 20_000_000.000_005, 1.570_795_326_794_896_6, 2.000_000_000_057_511_3e-6, 8_000.005_334_615_707),
            (0.000_015, -13_333_323.333_325_833, 13_333_333.333_340_833, 1.570_794_826_794_896_6, 2.999_999_999_975_244_7e-6, 8_000.008_000_731_468),
            (0.001, -199_989.999_5, 200_000.000_5, 1.570_696_326_794_98, 0.000_199_999_999_833_222_47, 8_000.533_333_327_621),
            (0.01, -19_989.995, 20_000.004_999_999_997, 1.569_796_326_878_23, 0.001_999_999_833_333_321_3, 8_005.333_333_599_847),
            (0.5, -389.75, 400.25, 1.520_806_739_557_056_4, 0.099_979_174_475_680_61, 8_266.699_997_024_425),
        ];
        for (rise, cy, r, a_start, sweep, want) in arches {
            let region = Region2 {
                outer: Loop2 {
                    segs: vec![
                        Seg2::Line { a: Vec2::new(0.0, 10.0), b: Vec2::new(0.0, 0.0) },
                        Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(40.0, 0.0) },
                        Seg2::Line { a: Vec2::new(40.0, 0.0), b: Vec2::new(40.0, 10.0) },
                        Seg2::Arc { center: Vec2::new(20.0, cy), radius: r, start: a_start, sweep },
                    ],
                },
                holes: Vec::new(),
            };
            let solid = crate::extrude(&xz, &[region], -20.0, 0.0).unwrap().pop().unwrap();
            let top = crate::surfaces::nearest_face(&solid, Vec3::new(20.0, 10.0, 10.0 + rise)).unwrap();
            let kept: Vec<_> = (0..solid.face_count()).filter(|&f| f != top).map(|f| on_face(&solid, f)).collect();
            let open = copy_faces(&solid, &kept).unwrap();
            let (fixed, report) = repair(&open, &RepairOptions { gap: 0.2, patch_holes: true, heal_first: true }).unwrap();
            assert!(report.closed && report.modelling && report.check.is_none(), "rise={rise}: {report:?}");
            assert_eq!(report.holes.len(), 1, "rise={rise}: {report:?}");
            assert_eq!(report.holes[0].continuity, Continuity::G0, "rise={rise}: {report:?}");
            let got = measure(&fixed).unwrap().volume;
            assert!((got - want).abs() < 1e-3 * want, "rise={rise}: got {got:.6}, want {want:.6}");
            let m = fixed.mesh(&crate::MeshTolerance::chord(0.01)).unwrap();
            let mesh_z_max = m.positions.iter().map(|p| p.z).fold(f64::NEG_INFINITY, f64::max);
            assert!((mesh_z_max - (10.0 + rise)).abs() < 0.02, "rise={rise}: mesh z_max={mesh_z_max:.6}, expected ~{}", 10.0 + rise);
        }

        // Nonplanar twisted 25 × 18 × 10 block: 4 upright planar walls whose top corners form a
        // true saddle at z = (10.0, 10.001, 10.0, 10.001) (alternating sum -0.002 mm != 0, so the
        // four corners lie ±0.0005 mm off their mean plane z = 10.0005, well past edge tolerance).
        // Exact bilinear saddle volume: 25 * 18 * (10.0 + 10.001 + 10.0 + 10.001) / 4 = 4500.225.
        let base = Plane::XY;
        let front = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
        let back = Plane { origin: Vec3::new(0.0, 18.0, 0.0), x: Vec3::X, y: Vec3::Z };
        let left = Plane { origin: Vec3::ZERO, x: Vec3::Y, y: Vec3::Z };
        let right = Plane { origin: Vec3::new(25.0, 0.0, 0.0), x: Vec3::Y, y: Vec3::Z };
        let quad = |plane: &Plane, pts: [[f64; 2]; 4]| {
            let region = Region2 { outer: Loop2::polygon(&pts.map(|[u, v]| Vec2::new(u, v))), holes: Vec::new() };
            Body::from_record(crate::build::planar_face_record(plane, &region).unwrap()).unwrap()
        };
        let f_bot = quad(&base, [[0.0, 0.0], [25.0, 0.0], [25.0, 18.0], [0.0, 18.0]]);
        let f_front = quad(&front, [[0.0, 0.0], [25.0, 0.0], [25.0, 10.001], [0.0, 10.0]]);
        let f_back = quad(&back, [[0.0, 0.0], [25.0, 0.0], [25.0, 10.0], [0.0, 10.001]]);
        let f_left = quad(&left, [[0.0, 0.0], [18.0, 0.0], [18.0, 10.001], [0.0, 10.0]]);
        let f_right = quad(&right, [[0.0, 0.0], [18.0, 0.0], [18.0, 10.0], [0.0, 10.001]]);
        let open = stitch(&[&f_bot, &f_front, &f_back, &f_left, &f_right], 1e-6).unwrap();
        let (fixed, report) = repair(&open, &RepairOptions { gap: 0.2, patch_holes: true, heal_first: true }).unwrap();
        assert!(report.closed && report.modelling && report.check.is_none(), "twisted: {report:?}");
        assert_eq!(report.holes.len(), 1, "twisted: {report:?}");
        assert_eq!(report.holes[0].continuity, Continuity::G0, "twisted: {report:?}");
        // Verify the repaired top face is genuinely nonplanar (B-spline saddle, not a Plane).
        assert!(
            fixed.record().faces.iter().any(|f| !matches!(f.surface, b::Surface::Plane { .. } | b::Surface::PlaneThrough { .. })),
            "twisted rim must produce a nonplanar patch surface"
        );
        let want = 4_500.225_f64;
        let got = measure(&fixed).unwrap().volume;
        assert!((got - want).abs() < 1e-3 * want, "twisted: got {got:.6}, want {want:.6}");
        let m = fixed.mesh(&crate::MeshTolerance::chord(0.01)).unwrap();
        let mesh_z_max = m.positions.iter().map(|p| p.z).fold(f64::NEG_INFINITY, f64::max);
        assert!((mesh_z_max - 10.001).abs() < 0.01, "twisted: mesh z_max={mesh_z_max:.6}, expected ~10.001");
    }

    /// #37221: a plate with a hole and no bottom came back closed with the bottom drawn over the hole and
    /// a dome in it: 3689.35 mm³ instead of 20·20·10 − 9π·10 = 3717.26.
    #[test]
    fn a_missing_flat_face_with_holes_comes_back_as_one_face() {
        let block = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 10.0)).unwrap();
        let plate = cut(&block, &bore(10.0, 10.0, -1.0, 3.0, 12.0));
        let v = measure(&plate).unwrap().volume;
        assert!((v - (4000.0 - 90.0 * std::f64::consts::PI)).abs() < 1e-6, "{v}");
        comes_back(&plate, &[[1.0, 1.0, 0.0]], 2);
        // Both ends gone: the bore is a piece of its own.
        comes_back(&plate, &[[1.0, 1.0, 0.0], [1.0, 1.0, 10.0]], 4);
        // Two holes, one of them blind and square.
        let two = cut(&cut(&block, &bore(5.0, 5.0, -1.0, 2.0, 12.0)), &box_solid(Vec3::new(11.0, 11.0, -1.0), Vec3::new(16.0, 17.0, 6.0)).unwrap());
        comes_back(&two, &[[1.0, 1.0, 0.0]], 3);
        // A round tube, and a hole a hair from its outer rim.
        let tube = cut(&bore(0.0, 0.0, 0.0, 10.0, 10.0), &bore(0.0, 0.0, -1.0, 6.0, 12.0));
        comes_back(&tube, &[[8.0, 0.0, 0.0]], 2);
        comes_back(&cut(&bore(0.0, 0.0, 0.0, 10.0, 10.0), &bore(8.99, 0.0, -1.0, 1.0, 12.0)), &[[0.0, 0.0, 0.0]], 2);
        // Round tubes with thin walls, the bore's seam turned from the outside's: the bore was read as
        // outside the rim round it, and both were covered.
        for (wall, turn) in [(1.8, 0.19635), (1.0, 0.1), (0.5, 1.0)] {
            let core = transform(&bore(0.0, 0.0, -1.0, 100.0 - wall, 32.0), Vec3::ZERO, Vec3::ZERO, Vec3::Z, turn).unwrap();
            let tube = cut(&bore(0.0, 0.0, 0.0, 100.0, 30.0), &core);
            comes_back(&tube, &[[100.0 - wall / 2.0, 0.0, 0.0]], 2);
        }
        // Turned about x by the angle whose cosine is 0.8, and away from the origin.
        let turned = transform(&plate, Vec3::ZERO, Vec3::ZERO, Vec3::X, (0.6_f64).det_asin()).unwrap();
        let away = transform(&turned, Vec3::new(100.0, 200.0, 300.0), Vec3::ZERO, Vec3::Z, 0.0).unwrap();
        comes_back(&away, &[[101.0, 200.8, 300.6]], 2);
    }

    /// A missing flat face around a pin that stands in its bore: the pin's end is a face of its own.
    #[test]
    fn a_pin_in_a_missing_faces_bore_gets_its_own_end() {
        let plate = cut(&box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 10.0)).unwrap(), &bore(10.0, 10.0, -1.0, 6.0, 8.0));
        let pinned = crate::boolean(&plate, &bore(10.0, 10.0, 0.0, 3.0, 8.0), crate::BoolOp::Union).unwrap().unwrap();
        let v = measure(&pinned).unwrap().volume;
        assert!((v - (4000.0 - 7.0 * 27.0 * std::f64::consts::PI)).abs() < 1e-6, "{v}");
        comes_back(&pinned, &[[1.0, 1.0, 0.0]], 2);
        comes_back(&pinned, &[[1.0, 1.0, 0.0], [10.0, 10.0, 0.0]], 3);
    }

    /// Repair Part says "nothing to repair" only of a part SMLib's check ran on and passed: a
    /// part the check does not run on (SMLib refuses it) is said to be not checked instead, and
    /// is still left as it is.
    #[test]
    fn a_part_the_check_does_not_run_on_is_not_called_sound() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let opts = RepairOptions { gap: 0.2, patch_holes: true, heal_first: true };
        let err = crate::validation::with_check_refused(|| repair(&b, &opts)).unwrap_err();
        let why = err.to_string();
        assert!(!why.contains("nothing to repair"), "{why}");
        assert!(why.contains("the part is not checked: SMLib refuses it (refused for a test)"), "{why}");
    }

    #[test]
    fn a_part_with_nothing_to_repair_is_refused_with_why() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let err = repair(&b, &RepairOptions { gap: 0.2, patch_holes: true, heal_first: true }).unwrap_err().to_string();
        assert!(err.contains("nothing to repair"), "{err}");
        // #17689: typed, as the refusal when the check fails is.
        assert_eq!(
            repair(&b, &RepairOptions { gap: 0.2, patch_holes: true, heal_first: true }).unwrap_err(),
            KernelError::Repair(RepairRefusal::NothingToRepair)
        );
        for gap in [0.0, -1.0, 2.0, f64::NAN, f64::INFINITY] {
            assert!(repair(&b, &RepairOptions { gap, patch_holes: false, heal_first: true }).is_err(), "{gap}");
        }
    }

    /// #17689: a closed part SMLib takes, but whose check fails, was "nothing to repair". The
    /// repair runs the same check as the operations, and says what fails that it does not fix.
    #[test]
    fn a_part_whose_check_fails_is_not_called_nothing_to_repair() {
        // A box with one corner moved off its three edges: SMLib takes it, its check refuses it.
        let good = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let mut record = good.record().clone();
        record.vertices[0].point[2] += 0.5;
        let bad = Body::from_record(record).unwrap();
        assert!(bad.smlib_refusal().is_none(), "SMLib takes the part");
        assert!(bad.record().edges.iter().all(|e| e.uses.len() == 2), "it is closed");
        assert_eq!((bad.face_count(), bad.edge_count(), bad.vertex_count()), (6, 12, 8), "a box's topology");
        let check = bad.smlib().unwrap().check(solidcraft_smlib::CheckLevel::All).unwrap();
        let failure = crate::validation::check_failure_of(&check).expect("the check fails it");
        let err = repair(&bad, &RepairOptions { gap: 0.2, patch_holes: true, heal_first: true }).unwrap_err();
        let refused = match &err {
            KernelError::Repair(RepairRefusal::GapRepairRefused { check, refused }) => {
                assert_eq!(check, &failure);
                assert!(!refused.is_empty());
                refused.clone()
            }
            other => panic!("expected GapRepairRefused, got {other:?}"),
        };
        let text = err.to_string();
        assert!(!text.contains("nothing to repair"), "{text}");
        assert_eq!(
            text,
            format!(
                "the operation failed: SMLib's check fails the part ({failure}), and the bad-gap repair could not cover it: {}",
                refused.join("; ")
            )
        );
    }
    /// #21738: a closed solid inside out (every face turned over, its volume negative) was
    /// "nothing to repair". The repair turns it outward and says so; a solid facing out is not
    /// touched.
    #[test]
    fn an_inside_out_solid_is_turned_outward_not_called_nothing_to_repair() {
        let good = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let r = good.record();
        let all_turned: Vec<(usize, bool)> = (0..r.faces.len()).map(|f| (f, true)).collect();
        let inside_out = crate::surfaces::taken(&good, r, &all_turned).unwrap();
        let form = inside_out.ops_body().unwrap();
        // Built from a record, an inward shell fails SmBrep::AssertValid #8 (the region a ray from
        // outside finds is the bounded one) before its volume's sign is reached.
        assert_eq!(form.0.check_solid().err().and_then(|e| e.not_solid_test()), Some(solidcore_ops::SolidTest::Invalid));
        let opts = RepairOptions { gap: 0.2, patch_holes: false, heal_first: true };
        let (fixed, report) = repair(&inside_out, &opts).unwrap();
        assert!(report.reoriented && report.changed(), "{report:?}");
        assert!(report.closed && report.modelling && report.sewn.is_empty() && report.holes.is_empty(), "{report:?}");
        assert_eq!(report.faces, [6, 6]);
        assert!((measure(&fixed).unwrap().volume - 6000.0).abs() < 1e-6);
        assert_eq!(fixed.classify_point(Vec3::new(5.0, 10.0, 15.0)).unwrap(), crate::PointClass::Inside);
        assert_eq!(fixed.classify_point(Vec3::new(50.0, 10.0, 15.0)).unwrap(), crate::PointClass::Outside);
        // Repaired, it faces out: there is nothing left to repair.
        assert_eq!(repair(&fixed, &opts).unwrap_err(), KernelError::Repair(RepairRefusal::NothingToRepair));
    }

    #[test]
    fn repairs_bad_edge_and_vertex_gaps_to_zero_check_failures() {
        // 1. Edge curve lifted 3e-4 mm off its faces (fails SmBrep::Test #4 and #0/#2).
        let good = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let mut record = good.record().clone();
        if let solidcore_record::brep::Curve::Line { start, end } = &mut record.edges[0].curve {
            start[2] += 3.0e-4;
            end[2] += 3.0e-4;
        } else {
            panic!("expected box line edge");
        }
        let bad = Body::from_record(record).unwrap();
        assert!(crate::validation::failing_check(&bad).unwrap().failure().is_some(), "check fails before repair");

        let (repaired, report) = repair(&bad, &RepairOptions { gap: 0.2, patch_holes: false, heal_first: true }).unwrap();
        let gap_rep = report.gap_repaired.as_ref().expect("gap_repaired report populated");
        assert!(gap_rep.grown_edges >= 1, "{gap_rep:?}");
        assert_eq!(gap_rep.failed[1], 0, "{gap_rep:?}");
        assert!(report.closed && report.modelling, "{report:?}");
        assert!(crate::validation::failing_check(&repaired).unwrap().passed(), "check passes after repair");
        assert!((measure(&repaired).unwrap().volume - 1000.0).abs() < 1e-3);

        // 2. Displaced vertex (0.015 mm, fails check on main and after #19593, within gap = 0.2 mm)
        // is re-centered cleanly.
        let mut record2 = good.record().clone();
        record2.vertices[0].point[2] += 1.5e-2;
        let bad2 = Body::from_record(record2).unwrap();
        assert!(crate::validation::failing_check(&bad2).unwrap().failure().is_some(), "check fails before vertex repair");
        let (repaired2, report2) = repair(&bad2, &RepairOptions { gap: 0.2, patch_holes: false, heal_first: true }).unwrap();
        let gap_rep2 = report2.gap_repaired.as_ref().expect("gap_repaired report populated");
        assert!(gap_rep2.moved_vertices >= 1, "{gap_rep2:?}");
        assert!(report2.check.is_none(), "check passes after vertex repair: {:?}", report2.check);
        assert!(crate::validation::failing_check(&repaired2).unwrap().passed(), "check passes after vertex repair");
    }

    /// A slot 1 µm wide whose edges alone carry a 2 µm tolerance: they read as coincident, and the
    /// body's own tolerance is fine. Repair takes them to the widths they need, moving nothing.
    #[test]
    fn repairs_edges_looser_than_the_narrow_slot_they_bound() {
        for (z, volume) in [([1.0, 4.0], 3999.988), ([-1.0, 6.0], 3999.98)] {
            let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 20.0, 5.0)).unwrap();
            let slot = box_solid(Vec3::new(-1.0, 10.0, z[0]), Vec3::new(4.0, 10.001, z[1])).unwrap();
            let mut record = crate::boolean(&plate, &slot, crate::BoolOp::Cut).unwrap().unwrap().record().clone();
            let at_slot: Vec<bool> = record.vertices.iter().map(|v| v.point[0] < 5.0 && (v.point[1] - 10.0).abs() < 0.1).collect();
            for e in record.edges.iter_mut().filter(|e| e.vertices.iter().all(|&v| at_slot[v as usize])) {
                e.tolerance = 2.0e-3;
            }
            for (v, _) in record.vertices.iter_mut().zip(&at_slot).filter(|(_, at)| **at) {
                v.tolerance = 2.0e-3;
            }
            let bad = Body::from_record(record).unwrap();
            let failure = crate::validation::failing_check(&bad).unwrap().into_failure().expect("a fault").to_string();
            assert!(failure.contains("artially Coincident Edges"), "{failure}");

            let (repaired, report) = repair(&bad, &RepairOptions { gap: 0.2, patch_holes: false, heal_first: true }).unwrap();
            assert!(report.closed && report.modelling && report.check.is_none(), "{report:?}");
            assert!(crate::validation::failing_check(&repaired).unwrap().passed(), "check passes after repair");
            assert_eq!(repaired.face_count(), bad.face_count());
            assert!((measure(&repaired).unwrap().volume - volume).abs() < 1e-6);
        }
    }

    #[test]
    fn partial_repair_populates_remaining_check_failures_on_report() {
        let step = crate::STEP_BLOCK_EDGE_OFF_ITS_FACE
            .replace("LENGTH_MEASURE(1.E-6)", "LENGTH_MEASURE(1.E-5)")
            .replace(
                "#200=CARTESIAN_POINT('',(0.00000000000000000E0,0.00000000000000000E0,0.00000000000000000E0));",
                "#200=CARTESIAN_POINT('',(4.00000000000000019E-4,0.00000000000000000E0,0.00000000000000000E0));",
            )
            .replace(
                "#206=CARTESIAN_POINT('',(2.00000000000000000E1,3.00000000000000000E1,1.00000000000000000E1));",
                "#206=CARTESIAN_POINT('',(2.00000000000000000E1,3.00000000000000000E1,1.00080000000000000E1));",
            )
            .replace("2.00000000000000004E-3", "0.00000000000000000E0")
            .replace("#320=EDGE_CURVE('',#220,#228,#300,.T.);", "#320=EDGE_CURVE('',#220,#221,#300,.T.);")
            .replace("#403=ORIENTED_EDGE('',#332,.F.);", "")
            .replace(",#403,", ",")
            .replace("#403=ORIENTED_EDGE('',*,*,#332,.F.);", "")
            .replace("#441=ORIENTED_EDGE('',*,*,#332,.T.);", "")
            .replace(",#441,", ",");
        let imp = crate::step_import_shared(&step).unwrap();
        let bad = imp.bodies[0].body.clone();
        assert!(crate::validation::failing_check(&bad).unwrap().failure().is_some());

        // Partial repair: 0.002 mm fixes the 4e-4 mm vertex gap while leaving the 8e-3 mm corner gap.
        let (partial, report) = repair(&bad, &RepairOptions { gap: 0.002, patch_holes: false, heal_first: true }).unwrap();
        assert!(report.modelling);
        assert!(report.check.is_some(), "partial repair must preserve remaining check failure: {report:?}");
        assert_eq!(report.check, crate::validation::failing_check(&partial).unwrap().into_failure());

        // Full repair: 0.2 mm resolves the remaining 8e-3 mm corner gap.
        let (full, full_report) = repair(&partial, &RepairOptions { gap: 0.2, patch_holes: false, heal_first: true }).unwrap();
        assert!(full_report.modelling);
        assert!(full_report.check.is_none(), "full repair clears check failure: {:?}", full_report.check);
        assert!(crate::validation::failing_check(&full).unwrap().passed());
    }

    #[test]
    fn repair_reports_bad_gap_refusal_reason_when_gap_exceeds_limit() {
        let good = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let mut record = good.record().clone();
        if let solidcore_record::brep::Curve::Line { start, end } = &mut record.edges[0].curve {
            start[2] += 0.35;
            end[2] += 0.35;
        } else {
            panic!("expected box line edge");
        }
        let bad = Body::from_record(record).unwrap();
        let err = repair(&bad, &RepairOptions { gap: 0.2, patch_holes: false, heal_first: true }).unwrap_err();
        assert!(matches!(err, KernelError::Repair(RepairRefusal::GapRepairRefused { .. })), "expected typed GapRepairRefused, got {err:?}");
        let msg = err.to_string();
        assert!(msg.contains("could not be certified within repair limit"), "expected gap refusal reason in error: {msg}");
    }

    /// A flat-sided `body` with each corner moved to where `to` puts it, and every plane, line and
    /// trim made again to fit. Its tolerances stay.
    fn with_corners_moved(body: &Body, to: impl Fn([f64; 3]) -> [f64; 3]) -> b::Brep {
        let mut r = body.record().clone();
        for v in &mut r.vertices {
            v.point = to(v.point);
        }
        let at: Vec<Vec3> = r.vertices.iter().map(|v| v3(v.point)).collect();
        for e in &mut r.edges {
            let [start, end] = e.vertices.map(|v| at[v as usize].into());
            (e.curve, e.nurbs, e.interval) = (b::Curve::Line { start, end }, None, [0.0, 1.0]);
        }
        let ends: Vec<[Vec3; 2]> = r.edges.iter().map(|e| e.vertices.map(|v| at[v as usize])).collect();
        for face in &mut r.faces {
            face.nurbs = None;
            let b::Surface::Plane { origin, u_axis, v_axis } = &mut face.surface else { panic!("a flat face") };
            let ring: Vec<Vec3> = face
                .loops
                .iter()
                .take(1)
                .flat_map(|l| if let b::Loop::Edges { edges } = l { edges.iter() } else { panic!("edges") })
                .map(|u| ends[u.edge as usize][usize::from(!u.forward)])
                .collect();
            let n = v3(*u_axis).cross(v3(*v_axis));
            if ring.iter().any(|p| (*p - ring[0]).dot(n).abs() > 1e-9) {
                // the plane tilts: its normal from the area its corners go round
                let round: Vec3 = (1..ring.len() - 1).map(|k| (ring[k] - ring[0]).cross(ring[k + 1] - ring[0])).fold(Vec3::ZERO, |a, b| a + b);
                let n = (round * round.dot(n).signum()).normalized().unwrap();
                let u = (v3(*u_axis) - n * v3(*u_axis).dot(n)).normalized().unwrap();
                (*u_axis, *v_axis) = (u.into(), n.cross(u).into());
            }
            let mut uses: Vec<&mut b::OrientedEdge> =
                face.loops.iter_mut().flat_map(|l| if let b::Loop::Edges { edges } = l { edges.iter_mut() } else { panic!("edges") }).collect();
            let o = ends[uses[0].edge as usize][0];
            *origin = o.into();
            let uv = |p: Vec3| [(p - o).dot(v3(*u_axis)), (p - o).dot(v3(*v_axis))];
            let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
            for used in &mut uses {
                let points: Vec<[f64; 2]> = ends[used.edge as usize].iter().map(|&p| uv(p)).collect();
                for (k, c) in points.iter().flat_map(|p| p.iter().enumerate()) {
                    (lo[k], hi[k]) = (lo[k].min(*c), hi[k].max(*c));
                }
                used.pcurve = b::Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points }.into();
            }
            face.domain = [[lo[0], hi[0]], [lo[1], hi[1]]];
        }
        r
    }

    /// The 40 × 20 × 5 plate with the boxes `cuts` cut from it, every corner on `y = 11` then
    /// brought to `width` from `y = 10`.
    fn plate_with_a_slit(cuts: &[[[f64; 3]; 2]], width: f64) -> b::Brep {
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 20.0, 5.0)).unwrap();
        let part = cuts.iter().fold(plate, |part, [lo, hi]| cut(&part, &box_solid(v3(*lo), v3(*hi)).unwrap()));
        with_corners_moved(&part, |[x, y, z]| [x, if (y - 11.0).abs() < 1e-9 { 10.0 + width } else { y }, z])
    }

    const GAP: f64 = 0.2;

    /// `bad` repaired within [`GAP`]: it fails SMLib's check with a test named `fault`, and the
    /// repaired part passes it, is closed, and holds nothing more loosely than `bad` did.
    fn healed(name: &str, bad: b::Brep, fault: &str) -> (Body, RepairReport) {
        let bad = Body::from_record(bad).unwrap();
        let failure = crate::validation::failing_check(&bad).unwrap().into_failure().unwrap_or_else(|| panic!("{name}: no fault")).to_string();
        assert!(failure.contains(fault), "{name}: {failure}");
        let (fixed, report) =
            repair(&bad, &RepairOptions { gap: GAP, patch_holes: false, heal_first: true }).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(report.closed && report.modelling && report.check.is_none() && report.edges_left.is_empty(), "{name}: {report:?}");
        assert!(crate::validation::failing_check(&fixed).unwrap().passed(), "{name}");
        let loosest = |body: &Body| {
            let r = body.record();
            r.vertices.iter().map(|v| v.tolerance).chain(r.edges.iter().map(|e| e.tolerance)).fold(r.tolerance, f64::max)
        };
        assert!(loosest(&fixed) <= loosest(&bad), "{name}: {} was {}", loosest(&fixed), loosest(&bad));
        (fixed, report)
    }

    /// Edges doubled on each other along all or part of their length, with walls of no width
    /// between them, are made one; what the part encloses does not change by more than the slit did.
    #[test]
    fn edges_doubled_or_partly_on_each_other_are_made_one() {
        // the slit, 4 or 10 long: blind, through, a window, and with the mouth beside it wide
        let slit = [[-1.0, 10.0, -1.0], [4.0, 11.0, 6.0]];
        let cases: [(&str, &[[[f64; 3]; 2]], usize, f64); 6] = [
            ("blind", &[[[-1.0, 10.0, 1.0], [4.0, 11.0, 4.0]]], 6, 4000.0),
            // the face it ran through stays two, one each side of it
            ("through", &[slit], 7, 4000.0),
            ("window", &[[[10.0, 10.0, -1.0], [20.0, 11.0, 6.0]]], 6, 4000.0),
            // the mouth takes 2 × 2 × 5
            ("partly, wide mouth", &[slit, [[-1.0, 8.0, -1.0], [2.0, 11.0, 6.0]]], 10, 3980.0),
            // the mouth takes 2 × 5 × 5
            ("partly, mouth wide both ways", &[slit, [[-1.0, 8.0, -1.0], [2.0, 13.0, 6.0]]], 11, 3950.0),
            // a corner of 15 × 10 × 5 gone, with a hair's step along it at x = 7
            ("step", &[[[-1.0, 11.0, -1.0], [15.0, 21.0, 6.0]], [[-1.0, 10.0, -1.0], [7.0, 21.0, 6.0]]], 9, 3250.0),
        ];
        for (name, cuts, faces, volume) in cases {
            for width in [1e-6, 1e-5] {
                let name = format!("{name} {width}");
                let (fixed, report) = healed(&name, plate_with_a_slit(cuts, width), "Coincident Edges");
                let slits = report.slits_closed.as_ref().unwrap_or_else(|| panic!("{name}: {report:?}"));
                assert!(slits.joined_edges > 0 && slits.widest <= 2.0 * width, "{name}: {slits:?}");
                assert_eq!(fixed.face_count(), faces, "{name}");
                // the widest of them is 15 × 5
                let v = measure(&fixed).unwrap().volume;
                assert!((v - volume).abs() <= 75.0 * width + 1e-8, "{name}: {v}");
            }
        }
    }

    /// Two splines are one edge only where they are proved to be nowhere farther apart than the
    /// tolerance: how far apart weights and knots put them counts, not how small the numbers are.
    #[test]
    fn splines_lie_along_each_other_only_where_proved() {
        let model = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap().record().edges[0].clone();
        let long = 90_000.0;
        let edge = |scale: f64, knot: f64, weights: [f64; 4]| {
            let points = [[0.0, 0.0], [0.3, 0.2], [0.7, 0.1], [1.0, 0.0]].map(|p| p.map(|x| x * scale));
            let homogeneous = points.iter().zip(weights).map(|([x, y], w)| [x * w, y * w, 0.0, w]).collect();
            let curve = b::Curve::RationalSpline { knots: vec![0.0, 0.0, 0.0, knot, 1.0, 1.0, 1.0], homogeneous };
            b::Edge { curve, nurbs: None, interval: [0.0, 1.0], ..model.clone() }
        };
        let turned = |e: &b::Edge| {
            let b::Curve::RationalSpline { knots, homogeneous } = &e.curve else { panic!("a rational spline") };
            let (knots, homogeneous) = (knots.iter().rev().map(|k| 1.0 - k).collect(), homogeneous.iter().rev().copied().collect());
            b::Edge { curve: b::Curve::RationalSpline { knots, homogeneous }, ..e.clone() }
        };
        let along = |scale: f64, p: &b::Edge, q: &b::Edge| {
            let ends = [[0.0; 3], [scale, 0.0, 0.0]];
            crate::closed_slits::along(p, q, (ends, ends), false, 1e-5)
        };
        let one = [1.0; 4];
        // weights falling away along the curve: the last two hold its end, small as they are
        let falling = [1.0, 0.5, 1e-13, 1e-13];
        let p = edge(12.0, 0.5, falling);
        assert_eq!(along(12.0, &p, &p), Some(true));
        assert_eq!(along(12.0, &p, &edge(12.0, 0.5, falling.map(|w| 3.0 * w))), Some(true));
        assert_eq!(along(12.0, &p, &turned(&p)), Some(false));
        assert_eq!(along(12.0, &p, &edge(12.0, 0.5, [1.0, 0.5, 1e-13, 9e-13])), None);
        // a knot off by 8e-10 moves the curve of 12 mm by 4.5e-9 mm and that of 90 m by 3.4e-5 mm, past
        // the tolerance
        assert_eq!(along(12.0, &edge(12.0, 0.5, one), &edge(12.0, 0.5 + 8e-10, one)), Some(true));
        assert_eq!(along(long, &edge(long, 0.5, one), &edge(long, 0.5 + 8e-10, one)), None);
    }

    /// A real slot is never closed, however narrow: held to its own width it has nothing to
    /// repair, and where its edges or the whole part are held more loosely than it is wide, only
    /// those tolerances change.
    #[test]
    fn a_real_narrow_slot_is_kept() {
        let opts = RepairOptions { gap: GAP, patch_holes: false, heal_first: true };
        let mut loose = 0;
        for width in [1e-4, 3e-4, 5e-4, 1e-3] {
            for (z, deep) in [([1.0, 4.0], 3.0), ([-1.0, 6.0], 5.0)] {
                let slotted = plate_with_a_slit(&[[[-1.0, 10.0, z[0]], [4.0, 11.0, z[1]]]], width);
                let tight = Body::from_record(slotted.clone()).unwrap();
                assert_eq!(repair(&tight, &opts).unwrap_err(), KernelError::Repair(RepairRefusal::NothingToRepair), "{width}");
                if width < 3e-4 {
                    continue;
                }
                for (share, all) in [(2.0, false), (2.0, true), (5.0, false), (5.0, true), (10.0, false), (10.0, true)] {
                    let mut r = slotted.clone();
                    let at: Vec<bool> = r.vertices.iter().map(|v| all || (v.point[0] < 5.0 && (v.point[1] - 10.0).abs() < 0.5)).collect();
                    for e in r.edges.iter_mut().filter(|e| e.vertices.iter().all(|&v| at[v as usize])) {
                        e.tolerance = share * width;
                    }
                    for (v, _) in r.vertices.iter_mut().zip(&at).filter(|(_, at)| **at) {
                        v.tolerance = share * width;
                    }
                    if all {
                        r.tolerance = share * width;
                    }
                    let name = format!("{width} × {deep}, held to {share} times that (all: {all})");
                    let bad = Body::from_record(r.clone()).unwrap();
                    if crate::validation::failing_check(&bad).unwrap().passed() {
                        assert_eq!(repair(&bad, &opts).unwrap_err(), KernelError::Repair(RepairRefusal::NothingToRepair), "{name}");
                        continue;
                    }
                    let (fixed, report) = healed(&name, r, "oincident Edges");
                    assert!(report.slits_closed.is_none() && report.edges_rebuilt.is_none(), "{name}: {report:?}");
                    assert_eq!(
                        (fixed.face_count(), fixed.edge_count(), fixed.vertex_count()),
                        (tight.face_count(), tight.edge_count(), tight.vertex_count()),
                        "{name}: {report:?}"
                    );
                    let v = measure(&fixed).unwrap().volume;
                    assert!((v - (4000.0 - 4.0 * width * deep)).abs() < 1e-6, "{name}: {v}");
                    loose += 1;
                }
            }
        }
        assert_eq!(loose, 32, "of the 36, 4 pass the check as they are");
    }

    /// A 10 mm cube with one edge along x given a spline: `points` are how far along the edge each
    /// control point is (0 to 1) and how far above it.
    fn cube_with_an_edge(knots: &[f64], points: &[(f64, f64)]) -> b::Brep {
        let mut r = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap().record().clone();
        let along_x = |e: &&mut b::Edge| matches!(e.curve, b::Curve::Line { start, end } if (start[0] - end[0]).abs() > 5.0);
        let edge = r.edges.iter_mut().find(along_x).unwrap();
        let b::Curve::Line { start, end } = edge.curve else { panic!("a line") };
        let [t0, t1] = edge.interval;
        let points = points.iter().map(|&(s, up)| [start[0] + s * (end[0] - start[0]), start[1], start[2] + up]).collect();
        edge.curve = b::Curve::Spline { knots: knots.iter().map(|s| t0 + s * (t1 - t0)).collect(), points };
        edge.nurbs = None;
        r
    }

    /// An edge whose curve stops, turns back on itself or has a cusp gets the line its two faces
    /// meet in: the cube is exact again.
    #[test]
    fn an_edge_that_stops_turns_back_or_has_a_cusp_is_put_back_where_its_faces_meet() {
        let knots = [0.0, 0.0, 0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0, 1.0, 1.0];
        let cases: [(&str, [(f64, f64); 7], &str); 5] = [
            ("stops", [(0.0, 0.0), (0.2, 0.0), (0.5, 0.0), (0.5, 0.0), (0.5, 0.0), (0.8, 0.0), (1.0, 0.0)], "SmBSplineCurve::Test #1"),
            ("starts slowly", [(0.0, 0.0), (0.0, 0.0), (0.0, 0.0), (0.5, 0.0), (0.7, 0.0), (0.9, 0.0), (1.0, 0.0)], "SmBSplineCurve::Test #"),
            ("turns back 0.01", [(0.0, 0.0), (0.2, 0.0), (0.501, 0.0), (0.5, 0.0), (0.499, 0.0), (0.8, 0.0), (1.0, 0.0)], "SmBSplineCurve::Test #1"),
            ("turns back 1", [(0.0, 0.0), (0.2, 0.0), (0.6, 0.0), (0.5, 0.0), (0.4, 0.0), (0.8, 0.0), (1.0, 0.0)], "SmBSplineCurve::Test #1"),
            ("a spike 0.1 high", [(0.0, 0.0), (0.2, 0.0), (0.5, 0.0), (0.5, 0.1), (0.5, 0.0), (0.8, 0.0), (1.0, 0.0)], "Sm"),
        ];
        for (name, points, fault) in cases {
            let (fixed, report) = healed(name, cube_with_an_edge(&knots, &points), fault);
            let rebuilt = report.edges_rebuilt.as_ref().unwrap_or_else(|| panic!("{name}: {report:?}"));
            assert!(rebuilt.edges == 1 && rebuilt.farthest <= 0.1, "{name}: {rebuilt:?}");
            assert_eq!((fixed.face_count(), fixed.edge_count(), fixed.vertex_count()), (6, 12, 8), "{name}");
            assert!((measure(&fixed).unwrap().volume - 1000.0).abs() < 1e-9, "{name}");
        }
    }

    /// An edge that lies off its faces by less than the gap is put back where they meet, straight
    /// or round, with no tolerance raised to cover it; past the gap it is left, with why.
    #[test]
    fn an_edge_off_its_faces_is_put_back_where_they_meet() {
        let line = [0.0, 0.0, 1.0, 1.0];
        let parabola = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let bore = cut(&box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 10.0)).unwrap(), &bore(10.0, 10.0, -1.0, 4.0, 12.0));
        // the rim of the bore, each of its points moved by `to`
        let rim = |to: &dyn Fn(Vec3) -> Vec3| {
            let mut r = bore.record().clone();
            let edge = r.edges.iter_mut().find(|e| matches!(e.curve, b::Curve::Circle { .. })).unwrap();
            let b::Curve::Circle { frame, radius } = &mut edge.curve else { panic!("a circle") };
            let on = to(v3(frame.origin) + v3(frame.x_axis) * *radius);
            frame.origin = to(v3(frame.origin)).into();
            *radius = (on - v3(frame.origin)).length();
            let mut nurbs = b::Curve::clone(edge.nurbs.as_ref().unwrap());
            let b::Curve::RationalSpline { homogeneous, .. } = &mut nurbs else { panic!("a circle's NURBS form") };
            for h in homogeneous {
                let p = to(Vec3::new(h[0], h[1], h[2]) / h[3]) * h[3];
                *h = [p.x, p.y, p.z, h[3]];
            }
            edge.nurbs = Some(nurbs.into());
            r
        };
        let cube = 1000.0;
        let bored = 4000.0 - 160.0 * std::f64::consts::PI;
        for off in [1e-2, 0.1, 0.35] {
            let wider = |p: Vec3| Vec3::new(10.0 + (p.x - 10.0) * (4.0 + off) / 4.0, 10.0 + (p.y - 10.0) * (4.0 + off) / 4.0, p.z);
            let cases = [
                ("lifted", cube_with_an_edge(&line, &[(0.0, off), (1.0, off)]), cube),
                ("bowed", cube_with_an_edge(&parabola, &[(0.0, 0.0), (0.5, 2.0 * off), (1.0, 0.0)]), cube),
                ("rim up", rim(&|p| p + Vec3::Z * off), bored),
                ("rim aside", rim(&|p| p + Vec3::Y * off), bored),
                ("rim wider", rim(&wider), bored),
            ];
            for (name, bad, volume) in cases {
                let name = format!("{name} {off}");
                if off > GAP {
                    let bad = Body::from_record(bad).unwrap();
                    let left = repair(&bad, &RepairOptions { gap: GAP, patch_holes: false, heal_first: true }).unwrap_err();
                    assert!(matches!(left, KernelError::Repair(RepairRefusal::GapRepairRefused { .. })), "{name}: {left}");
                    continue;
                }
                let (fixed, report) = healed(&name, bad, "SmBrep::Test #");
                let rebuilt = report.edges_rebuilt.as_ref().unwrap_or_else(|| panic!("{name}: {report:?}"));
                assert!(rebuilt.edges == 1 && (rebuilt.farthest - off).abs() < 0.01 * off, "{name}: {rebuilt:?}");
                let v = measure(&fixed).unwrap().volume;
                assert!((v - volume).abs() < 1e-6, "{name}: {v}");
            }
        }
    }

    /// An edge split a hair from its corner and off its face, held loosely enough that the check
    /// refuses the tolerance itself: put back, and the tolerances brought down to what is needed.
    #[test]
    fn a_loosely_held_edge_off_its_face_is_put_back_and_held_tightly() {
        let imported = crate::step_import_shared(crate::STEP_BLOCK_EDGE_OFF_ITS_FACE).unwrap();
        let (fixed, report) = healed("off its face", imported.bodies[0].body.record().clone(), "SmBrep::Test #59");
        assert_eq!(report.edges_rebuilt.as_ref().map(|h| h.edges), Some(2), "{report:?}");
        // the block is 20 × 30 × 10
        assert!((measure(&fixed).unwrap().volume - 6000.0).abs() < 1e-9);
        let r = fixed.record();
        assert!(r.vertices.iter().map(|v| v.tolerance).chain(r.edges.iter().map(|e| e.tolerance)).all(|t| t <= 1e-5));
    }

    /// Where the two faces of an edge at fault touch along it instead of crossing, they do not say
    /// where it runs: the part is left, and the refusal says which edge and why.
    #[test]
    fn an_edge_at_fault_its_faces_do_not_place_is_left_with_why() {
        let step = include_str!("../../../tests/step-regressions/curve_warnings_block.step");
        let imported = crate::step_import_shared(step).unwrap();
        let left = repair(&imported.bodies[0].body, &RepairOptions { gap: GAP, patch_holes: false, heal_first: true }).unwrap_err();
        let KernelError::Repair(RepairRefusal::EdgesLeft { left: edges, .. }) = &left else { panic!("{left:?}") };
        let [why] = edges.as_slice() else { panic!("{edges:?}") };
        assert!(why.starts_with("the edge at (") && why.ends_with(" mm: its faces touch along it instead of crossing"), "{why}");
        assert!(left.to_string().ends_with(&format!("these faults could not be repaired: {why}")), "{left}");
    }

    /// `body` with a spline for each edge `pick` takes: `points` are how far along the edge each
    /// control point is (0 to 1) and how far aside of it by `aside`. Flat faces it lies in are
    /// trimmed along it.
    fn with_curves(
        body: &Body,
        pick: impl Fn([f64; 3], [f64; 3]) -> bool,
        knots: &[f64],
        points: &[(f64, f64)],
        aside: [f64; 3],
    ) -> (b::Brep, usize) {
        let mut r = body.record().clone();
        let mut changed = 0;
        for edge in &mut r.edges {
            let b::Curve::Line { start, end } = edge.curve else { continue };
            if !pick(start, end) {
                continue;
            }
            changed += 1;
            let points: Vec<[f64; 3]> =
                points.iter().map(|&(s, off)| std::array::from_fn(|k| start[k] + s * (end[k] - start[k]) + off * aside[k])).collect();
            let [t0, t1] = edge.interval;
            let knots: Vec<f64> = knots.iter().map(|s| t0 + s * (t1 - t0)).collect();
            for u in &edge.uses {
                let face = &mut r.faces[u.face as usize];
                let b::Surface::Plane { origin, u_axis, v_axis } = &face.surface else { continue };
                let (o, x, y) = (v3(*origin), v3(*u_axis), v3(*v_axis));
                if x.cross(y).dot(v3(aside)).abs() > 1e-9 {
                    continue;
                }
                let b::Loop::Edges { edges } = &mut face.loops[u.r#loop as usize] else { continue };
                let uv = points.iter().map(|&p| [(v3(p) - o).dot(x), (v3(p) - o).dot(y)]).collect();
                edges[u.position as usize].pcurve = b::Curve2::Spline { knots: knots.clone(), points: uv }.into();
            }
            edge.curve = b::Curve::Spline { knots, points };
            edge.nurbs = None;
        }
        (r, changed)
    }

    /// Two faces on one plane share every line of it, and the rim of a flat sheet has one face: a
    /// bow of an edge there may be the shape meant, so an edge at fault is left bowed, not made
    /// straight.
    #[test]
    fn a_bowed_edge_nothing_places_is_not_made_straight() {
        let cube = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let top = cube.nearest_face(Vec3::new(5.0, 5.0, 10.0)).unwrap().1;
        let across = crate::SplitTool::Plane(solidcore_record::Plane { origin: Vec3::new(0.0, 5.0, 0.0), x: Vec3::X, y: Vec3::Z });
        let split = crate::split_faces(&cube, &[top], &across).unwrap();
        let sheet = copy_faces(&cube, &[Vec3::new(5.0, 5.0, 10.0)]).unwrap();
        // bowed 0.15 aside, turning back on itself halfway
        let knots = [0.0, 0.0, 0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0, 1.0, 1.0];
        let bow = [(0.0, 0.0), (0.2, 0.15), (0.6, 0.15), (0.5, 0.15), (0.4, 0.15), (0.8, 0.15), (1.0, 0.0)];
        for (name, body, y, why) in [
            ("between two faces of a plane", split, 5.0, "its faces touch along it instead of crossing"),
            ("the rim of a sheet", sheet, 0.0, "only one face is at it, which does not say where it runs"),
        ] {
            let at = |p: [f64; 3]| (p[1] - y).abs() < 1e-9 && (p[2] - 10.0).abs() < 1e-9;
            let (bad, changed) = with_curves(&body, |p, q| at(p) && at(q), &knots, &bow, [0.0, 1.0, 0.0]);
            assert_eq!(changed, 1, "{name}");
            let bad = Body::from_record(bad).unwrap();
            assert!(!crate::validation::failing_check(&bad).unwrap().passed(), "{name}");
            let (healed, left) = crate::meeting_edges::rebuild_edges(&bad, GAP, None).unwrap();
            assert!(healed.is_none(), "{name}");
            assert_eq!(left, [format!("the edge at (5.000, {:.3}, 10.000) mm: {why}", y + 0.15)], "{name}");
        }
    }

    /// One edge at fault that nothing places does not keep the 26 others from being put back.
    #[test]
    fn an_edge_nothing_places_does_not_hold_up_the_others() {
        // six grooves 2 wide and 2 deep along y
        let grooved = (0..6).map(|k| 3.0 + 6.0 * f64::from(k)).fold(box_solid(Vec3::ZERO, Vec3::new(40.0, 20.0, 5.0)).unwrap(), |part, x| {
            cut(&part, &box_solid(Vec3::new(x, -1.0, 3.0), Vec3::new(x + 2.0, 21.0, 6.0)).unwrap())
        });
        let top = grooved.nearest_face(Vec3::new(7.0, 10.0, 5.0)).unwrap().1;
        let across = crate::SplitTool::Plane(solidcore_record::Plane { origin: Vec3::new(7.0, 0.0, 0.0), x: Vec3::Y, y: Vec3::Z });
        let part = crate::split_faces(&grooved, &[top], &across).unwrap();
        // each edge along y above the bottom lifted 0.01 at its middle
        let along_y = |p: [f64; 3], q: [f64; 3]| (p[1] - q[1]).abs() > 19.0 && p[2] > 1.0;
        let (bad, changed) = with_curves(&part, along_y, &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0], &[(0.0, 0.0), (0.5, 0.02), (1.0, 0.0)], [0.0, 0.0, 1.0]);
        // two at the outer top corners, four at each groove and the one splitting the top
        assert_eq!(changed, 2 + 6 * 4 + 1);
        let (healed, left) = crate::meeting_edges::rebuild_edges(&Body::from_record(bad).unwrap(), GAP, None).unwrap();
        assert_eq!(left, ["the edge at (7.000, 10.000, 5.010) mm: its faces touch along it instead of crossing"]);
        let (fixed, report) = healed.unwrap();
        assert_eq!(report.edges, changed - 1, "{report:?}");
        let v = measure(&fixed).unwrap().volume;
        assert!((v - (4000.0 - 6.0 * 2.0 * 20.0 * 2.0)).abs() < 1e-6, "{v}");
    }

    /// The parts of `bodies` as one record of so many solids, wherever they lie.
    fn side_by_side(bodies: &[b::Brep]) -> b::Brep {
        let (first, rest) = bodies.split_first().unwrap();
        let mut r = first.clone();
        for next in rest {
            let [v, e, f, s] = [r.vertices.len(), r.edges.len(), r.faces.len(), r.shells.len()].map(|n| u32::try_from(n).unwrap());
            r.vertices.extend(next.vertices.iter().cloned());
            r.edges.extend(next.edges.iter().cloned().map(|mut edge| {
                edge.vertices = edge.vertices.map(|k| k + v);
                edge.uses.iter_mut().for_each(|u| u.face += f);
                edge
            }));
            r.faces.extend(next.faces.iter().cloned().map(|mut face| {
                for l in &mut face.loops {
                    let b::Loop::Edges { edges } = l else { panic!("edges") };
                    edges.iter_mut().for_each(|u| u.edge += e);
                }
                face
            }));
            r.shells.extend(next.shells.iter().cloned().map(|mut shell| {
                let b::Shell::Faces { faces, wires } = &mut shell else { panic!("faces") };
                assert!(wires.is_empty());
                faces.iter_mut().for_each(|face| face.face += f);
                shell
            }));
            for (k, region) in next.regions.iter().enumerate() {
                let shells = region.shells.iter().map(|k| k + s);
                if k == 0 {
                    r.regions[0].shells.extend(shells);
                } else {
                    r.regions.push(b::Region { shells: shells.collect(), void: region.void });
                }
            }
        }
        r
    }

    const THROUGH: [[f64; 3]; 2] = [[-1.0, 10.0, -1.0], [4.0, 11.0, 6.0]];

    /// Two solids that touch along a face are not a slit: they stay two, with why, and a slit
    /// beside them is closed all the same.
    #[test]
    fn a_slit_that_cannot_be_closed_does_not_hold_up_the_others() {
        let cube = |x: f64| box_solid(Vec3::new(x, 0.0, 0.0), Vec3::new(x + 2.0, 2.0, 2.0)).unwrap().record().clone();
        let bad = side_by_side(&[plate_with_a_slit(&[THROUGH], 1e-6), cube(100.0), cube(102.0)]);
        let (healed, left) = crate::closed_slits::heal_closed_slits(&Body::from_record(bad).unwrap(), None).unwrap();
        let [why] = left.as_slice() else { panic!("{left:?}") };
        assert!(why.starts_with("the slit at (102.000, ") && why.contains("two solids that touch there"), "{why}");
        let (fixed, report) = healed.unwrap();
        // the plate's 7 and twice 6
        assert_eq!((fixed.face_count(), report.dropped_faces), (19, 3), "{report:?}");
        let v = measure(&fixed).unwrap().volume;
        assert!((v - 4016.0).abs() < 1e-4, "{v}");
    }

    /// How many edges a part has does not decide whether its slits are looked for.
    #[test]
    fn a_slit_in_a_part_of_many_edges_is_closed() {
        let mut parts = vec![plate_with_a_slit(&[THROUGH], 1e-6)];
        let cube = box_solid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0)).unwrap();
        for k in 0..1800 {
            let at = Vec3::new(100.0 + 2.0 * f64::from(k % 60), 2.0 * f64::from(k / 60), 0.0);
            parts.push(with_corners_moved(&cube, |p| (v3(p) + at).into()));
        }
        let many = side_by_side(&parts);
        assert!(many.edges.len() > 20_000);
        let closed = crate::closed_slits::close(&many, None).unwrap().unwrap();
        assert_eq!(closed.record.faces.len(), 7 + 6 * 1800);
    }

    /// A sheet folded back on itself has two faces on one place, as a slit has, and nothing
    /// between them: they are its shape and stay.
    #[test]
    fn a_folded_sheet_keeps_both_its_sides() {
        let plate = Body::from_record(plate_with_a_slit(&[THROUGH], 1e-3)).unwrap();
        // the walls of the slot and its end
        let sheet = copy_faces(&plate, &[Vec3::new(2.0, 10.0, 2.5), Vec3::new(2.0, 10.001, 2.5), Vec3::new(4.0, 10.0005, 2.5)]).unwrap();
        assert_eq!(sheet.face_count(), 3);
        let folded = with_corners_moved(&sheet, |[x, y, z]| [x, if y > 10.0005 { 10.0 + 1e-6 } else { 10.0 }, z]);
        let folded = Body::from_record(folded).unwrap();
        assert!(!crate::validation::failing_check(&folded).unwrap().passed());
        let area = measure(&folded).unwrap().area;
        assert!((area - 40.0).abs() < 1e-4, "{area}");
        let (healed, left) = crate::closed_slits::heal_closed_slits(&folded, None).unwrap();
        assert!(healed.is_none(), "{healed:?}");
        assert_eq!(left, ["the slit at (0.000, 10.000, 2.500) mm: nothing but faces of no width would be left"]);
    }

    /// A slot that narrows to nothing is joined at its end only: its walls stand apart.
    #[test]
    fn a_slot_narrowing_to_nothing_stays_open() {
        let straight = Body::from_record(plate_with_a_slit(&[THROUGH], 0.01)).unwrap();
        let bad = with_corners_moved(&straight, |[x, y, z]| [x, if y > 10.005 && y < 10.02 && x > 1.0 { 10.0 + 1e-6 } else { y }, z]);
        let (fixed, report) = healed("narrowing", bad, "oincident Edges");
        // the plate's six, one of them in two halves, and the walls
        assert_eq!(fixed.face_count(), 9, "{report:?}");
        let v = measure(&fixed).unwrap().volume;
        assert!((v - (4000.0 - 0.5 * 4.0 * 0.01 * 5.0)).abs() < 1e-4, "{v}");
    }

    /// Verbatim reference implementation of the original O(F^2) `pair_up` for bit-exact parity tests
    /// and A+B benchmarks.
    fn naive_pair_up(r: &Brep, free: &[u32], gap: f64) -> Vec<Pair> {
        let samples: Vec<Vec<Vec3>> = free.iter().map(|&e| points(r, e, GAP_SAMPLES)).collect();
        let boxes: Vec<Option<(Vec3, Vec3)>> = samples
            .iter()
            .map(|s| {
                let first = *s.first()?;
                Some(s.iter().fold((first, first), |(lo, hi), p| (lo.min(*p), hi.max(*p))))
            })
            .collect();
        let face = |e: u32| r.edges.get(e as usize).and_then(|e| e.uses.first()).map(|u| u.face as usize);
        let mut candidates = Vec::new();
        for i in 0..free.len() {
            for j in i + 1..free.len() {
                let (Some(&a), Some(&b)) = (free.get(i), free.get(j)) else { continue };
                let (Some(Some((alo, ahi))), Some(Some((blo, bhi)))) = (boxes.get(i), boxes.get(j)) else { continue };
                let apart = (blo.x - ahi.x).max(alo.x - bhi.x).max(blo.y - ahi.y).max(alo.y - bhi.y).max(blo.z - ahi.z).max(alo.z - bhi.z);
                if apart > gap || face(a) == face(b) {
                    continue;
                }
                let (Some(sa), Some(sb)) = (samples.get(i), samples.get(j)) else { continue };
                let Some(d) = reach(r, sa, b).zip(reach(r, sb, a)).map(|(x, y)| x.max(y)) else { continue };
                if d <= gap {
                    candidates.push((d, a, b));
                }
            }
        }
        candidates.sort_by(|x, y| x.0.total_cmp(&y.0));
        let mut taken = std::collections::HashSet::new();
        let mut out = Vec::new();
        for (d, a, b) in candidates {
            if taken.contains(&a) || taken.contains(&b) {
                continue;
            }
            let (Some(fa), Some(fb)) = (face(a), face(b)) else { continue };
            taken.insert(a);
            taken.insert(b);
            let at = points(r, a, 2).get(1).copied().unwrap_or(Vec3::ZERO);
            out.push(Pair { edges: [a, b], faces: [fa, fb], gap: d, at });
        }
        out
    }

    fn assert_pairs_bit_exact(got: &[Pair], expected: &[Pair], label: &str) {
        assert_eq!(got.len(), expected.len(), "{label}: pair count mismatch: got {got:?}, expected {expected:?}");
        for (idx, (g, e)) in got.iter().zip(expected.iter()).enumerate() {
            assert_eq!(g.edges, e.edges, "{label}[{idx}]: edges mismatch");
            assert_eq!(g.faces, e.faces, "{label}[{idx}]: faces mismatch");
            assert_eq!(g.gap.to_bits(), e.gap.to_bits(), "{label}[{idx}]: gap bits mismatch ({} vs {})", g.gap, e.gap);
            assert_eq!(g.at.x.to_bits(), e.at.x.to_bits(), "{label}[{idx}]: at.x bits mismatch");
            assert_eq!(g.at.y.to_bits(), e.at.y.to_bits(), "{label}[{idx}]: at.y bits mismatch");
            assert_eq!(g.at.z.to_bits(), e.at.z.to_bits(), "{label}[{idx}]: at.z bits mismatch");
        }
    }

    fn line_edge(start: [f64; 3], end: [f64; 3], face: Option<u32>) -> b::Edge {
        b::Edge {
            curve: b::Curve::Line { start, end },
            nurbs: None,
            interval: [0.0, 1.0],
            vertices: [0, 0],
            tolerance: 1e-6,
            uses: face.map(|f| b::EdgeUseRef { face: f, r#loop: 0, position: 0, upper: false }).into_iter().collect(),
        }
    }

    fn brep_from_edges(edges: Vec<b::Edge>) -> b::Brep {
        b::Brep { version: b::VERSION, tolerance: 1e-6, regions: Vec::new(), shells: Vec::new(), faces: Vec::new(), edges, vertices: Vec::new() }
    }

    #[test]
    fn pair_up_empty_and_single_free_edge() {
        let empty = brep_from_edges(Vec::new());
        assert_pairs_bit_exact(&pair_up(&empty, &[], 0.1), &naive_pair_up(&empty, &[], 0.1), "empty");

        let single = brep_from_edges(vec![line_edge([0.0, 0.0, 0.0], [10.0, 0.0, 0.0], Some(0))]);
        assert_pairs_bit_exact(&pair_up(&single, &[0], 0.1), &naive_pair_up(&single, &[0], 0.1), "single");

        let mut missing_a = line_edge([0.0, 0.0, 0.0], [10.0, 0.0, 0.0], Some(0));
        missing_a.interval = [f64::NAN, 1.0];
        let mut missing_b = line_edge([0.0, 0.0, 0.0], [10.0, 0.0, 0.0], Some(1));
        missing_b.interval = [f64::NAN, 1.0];
        let missing = brep_from_edges(vec![missing_a, missing_b]);
        assert_pairs_bit_exact(&pair_up(&missing, &[0, 1], 0.1), &naive_pair_up(&missing, &[0, 1], 0.1), "missing aabbs");
    }

    #[test]
    fn pair_up_skips_same_face_edges() {
        let same_only = brep_from_edges(vec![
            line_edge([0.0, 0.0, 0.0], [5.0, 0.0, 0.0], Some(0)),
            line_edge([0.0, 0.0, 0.0], [5.0, 0.0, 0.0], Some(0)),
            line_edge([0.0, 0.0, 0.02], [5.0, 0.0, 0.02], Some(0)),
        ]);
        let got_same = pair_up(&same_only, &[0, 1, 2], 0.1);
        assert!(got_same.is_empty());
        assert_pairs_bit_exact(&got_same, &naive_pair_up(&same_only, &[0, 1, 2], 0.1), "same face only");

        let mixed = brep_from_edges(vec![
            line_edge([0.0, 0.0, 0.0], [5.0, 0.0, 0.0], Some(0)),
            line_edge([0.0, 0.0, 0.0], [5.0, 0.0, 0.0], Some(0)),
            line_edge([0.0, 0.0, 0.0], [5.0, 0.0, 0.0], Some(1)),
            line_edge([0.0, 0.0, 0.0], [5.0, 0.0, 0.0], Some(1)),
        ]);
        for order in [[0u32, 1, 2, 3], [3, 2, 1, 0], [2, 0, 3, 1]] {
            let got = pair_up(&mixed, &order, 0.1);
            let exp = naive_pair_up(&mixed, &order, 0.1);
            assert_eq!(got.len(), 2);
            assert!(got.iter().all(|p| p.faces[0] != p.faces[1]));
            assert_pairs_bit_exact(&got, &exp, "mixed same/different faces");
        }
    }

    #[test]
    fn pair_up_exact_boundary_gap() {
        // Use exact binary-representable gaps (0.0, 0.125, 0.25) and large coordinate offsets to
        // ensure sweep early-break matches `apart > gap` without rounding drift.
        let mut edges = Vec::new();
        let mut face_id = 0u32;
        for base in [0.0, 1.0e6] {
            // Exact d == 0.125 (must be included at gap = 0.125)
            edges.push(line_edge([base, 0.0, 0.0], [base, 4.0, 0.0], Some(face_id)));
            edges.push(line_edge([base + 0.125, 0.0, 0.0], [base + 0.125, 4.0, 0.0], Some(face_id + 1)));
            face_id += 2;
            // Just above 0.125 (must be excluded at gap = 0.125, included at gap = 0.25)
            edges.push(line_edge([base + 20.0, 0.0, 0.0], [base + 20.0, 4.0, 0.0], Some(face_id)));
            edges.push(line_edge([base + 20.125 + 1e-9, 0.0, 0.0], [base + 20.125 + 1e-9, 4.0, 0.0], Some(face_id + 1)));
            face_id += 2;
            // Exact d == 0.0 (coincident zero-length edge so reach is identically 0.0)
            edges.push(line_edge([base + 40.0, 0.0, 0.0], [base + 40.0, 0.0, 0.0], Some(face_id)));
            edges.push(line_edge([base + 40.0, 0.0, 0.0], [base + 40.0, 0.0, 0.0], Some(face_id + 1)));
            face_id += 2;
        }
        let brep = brep_from_edges(edges);
        let n = brep.edges.len();
        let forward: Vec<u32> = (0..n).map(|i| i as u32).collect();
        let reversed: Vec<u32> = (0..n).rev().map(|i| i as u32).collect();

        for gap in [0.0, 0.125, 0.25] {
            let got_fwd = pair_up(&brep, &forward, gap);
            let exp_fwd = naive_pair_up(&brep, &forward, gap);
            assert_pairs_bit_exact(&got_fwd, &exp_fwd, "exact boundary forward");

            let got_rev = pair_up(&brep, &reversed, gap);
            let exp_rev = naive_pair_up(&brep, &reversed, gap);
            assert_pairs_bit_exact(&got_rev, &exp_rev, "exact boundary reversed");
        }
        let all_pairs = naive_pair_up(&brep, &forward, 0.25);
        assert_eq!(all_pairs.len(), 6);
        assert_eq!(pair_up(&brep, &forward, 0.0).len(), 2);
        assert_eq!(pair_up(&brep, &forward, 0.25).len(), 6);

        // Literal 1-ULP boundary tests on every distinct non-zero pair gap measured by `reach`.
        let mut distinct_gaps: Vec<f64> = all_pairs.iter().map(|p| p.gap).filter(|&g| g > 0.0).collect();
        distinct_gaps.sort_by(f64::total_cmp);
        distinct_gaps.dedup_by(|a, b| a.to_bits() == b.to_bits());
        assert!(!distinct_gaps.is_empty());
        for exact_gap in distinct_gaps {
            let below_1ulp = f64::from_bits(exact_gap.to_bits() - 1);
            let at_fwd = pair_up(&brep, &forward, exact_gap);
            let at_rev = pair_up(&brep, &reversed, exact_gap);
            let below_fwd = pair_up(&brep, &forward, below_1ulp);
            let below_rev = pair_up(&brep, &reversed, below_1ulp);
            assert_pairs_bit_exact(&at_fwd, &naive_pair_up(&brep, &forward, exact_gap), "1-ulp exact");
            assert_pairs_bit_exact(&at_rev, &naive_pair_up(&brep, &reversed, exact_gap), "1-ulp exact rev");
            assert_pairs_bit_exact(&below_fwd, &naive_pair_up(&brep, &forward, below_1ulp), "1-ulp below");
            assert_pairs_bit_exact(&below_rev, &naive_pair_up(&brep, &reversed, below_1ulp), "1-ulp below rev");
            assert!(below_fwd.len() < at_fwd.len(), "dropping 1 ULP below {exact_gap} must drop at least one pair");
        }
    }

    #[test]
    fn pair_up_tie_breaking_across_shuffled_positions() {
        // Several spatial clusters where competing edges sit at exact equal distances (0.125 and
        // 0.25), so greedy selection depends strictly on `(d, lo_idx, hi_idx)` tie-breaking.
        let mut edges = Vec::new();
        let mut face_id = 0u32;
        for cluster in 0usize..6 {
            let cx = cluster as f64 * 50.0;
            let cy = (cluster % 3) as f64 * 25.0;
            // Central edge + two equidistant partners at +/- 0.125 + fourth at +0.25.
            edges.push(line_edge([cx, cy, 0.0], [cx, cy + 5.0, 0.0], Some(face_id)));
            edges.push(line_edge([cx, cy, 0.125], [cx, cy + 5.0, 0.125], Some(face_id + 1)));
            edges.push(line_edge([cx, cy, -0.125], [cx, cy + 5.0, -0.125], Some(face_id + 2)));
            edges.push(line_edge([cx, cy, 0.25], [cx, cy + 5.0, 0.25], Some(face_id + 3)));
            face_id += 4;
        }
        let brep = brep_from_edges(edges);
        let n = brep.edges.len();
        let permutations: [Vec<u32>; 4] = [
            (0usize..n).map(|i| i as u32).collect(),
            (0usize..n).rev().map(|i| i as u32).collect(),
            (0usize..n).map(|i| ((i * 7 + 5) % n) as u32).collect(),
            (0usize..n).map(|i| ((i * 11 + 3) % n) as u32).collect(),
        ];
        for (pi, perm) in permutations.iter().enumerate() {
            let got = pair_up(&brep, perm, 0.3);
            let exp = naive_pair_up(&brep, perm, 0.3);
            assert!(!got.is_empty(), "perm {pi}: expected pairs");
            assert_pairs_bit_exact(&got, &exp, &format!("tie-breaking perm {pi}"));
        }
    }

    #[test]
    fn pair_up_clustered_and_coincident_edges() {
        // Dense cluster of coincident, offset, reversed, and slightly slanted edges at one spot.
        let mut edges = Vec::new();
        let offsets = [0.0, 0.03125, 0.0625, 0.125];
        for idx in 0usize..24 {
            let off = offsets[idx % offsets.len()];
            let face = (idx % 6) as u32;
            let slant = if idx.is_multiple_of(3) { 0.02 } else { 0.0 };
            let (s, e) = if idx.is_multiple_of(2) {
                ([10.0, 20.0 + off, 30.0], [15.0, 20.0 + off + slant, 30.0])
            } else {
                ([15.0, 20.0 + off + slant, 30.0], [10.0, 20.0 + off, 30.0])
            };
            edges.push(line_edge(s, e, Some(face)));
        }
        let brep = brep_from_edges(edges);
        let n = brep.edges.len();
        let shuffled: Vec<u32> = (0usize..n).map(|i| ((i * 17 + 9) % n) as u32).collect();
        let reversed: Vec<u32> = (0usize..n).rev().map(|i| i as u32).collect();

        for (label, order) in [("clustered shuffled", &shuffled), ("clustered reversed", &reversed)] {
            let got = pair_up(&brep, order, 0.15);
            let exp = naive_pair_up(&brep, order, 0.15);
            assert!(!got.is_empty(), "{label}: expected pairs");
            assert_pairs_bit_exact(&got, &exp, label);
        }
    }

    #[test]
    fn pair_up_multi_axis_spread_parity() {
        let build_axis_brep = |axis: SweepAxis| -> b::Brep {
            let mut edges = Vec::new();
            let mut face_id = 0u32;
            for k in 0usize..30 {
                let major = k as f64 * 40.0;
                let minor = (k % 5) as f64 * 1.5;
                let (s0, e0, s1, e1) = match axis {
                    SweepAxis::X => ([major, minor, 0.0], [major + 5.0, minor, 0.0], [major, minor, 0.05], [major + 5.0, minor, 0.05]),
                    SweepAxis::Y => ([minor, major, 0.0], [minor, major + 5.0, 0.0], [minor, major, 0.05], [minor, major + 5.0, 0.05]),
                    SweepAxis::Z => ([minor, 0.0, major], [minor, 0.0, major + 5.0], [minor + 0.05, 0.0, major], [minor + 0.05, 0.0, major + 5.0]),
                };
                edges.push(line_edge(s0, e0, Some(face_id)));
                edges.push(line_edge(s1, e1, Some(face_id + 1)));
                face_id += 2;
            }
            brep_from_edges(edges)
        };

        for expected_axis in [SweepAxis::X, SweepAxis::Y, SweepAxis::Z] {
            let brep = build_axis_brep(expected_axis);
            let n = brep.edges.len();
            let free: Vec<u32> = (0usize..n).map(|i| ((i * 19 + 7) % n) as u32).collect();
            let samples: Vec<Vec<Vec3>> = free.iter().map(|&e| points(&brep, e, GAP_SAMPLES)).collect();
            let boxes: Vec<Option<(Vec3, Vec3)>> = samples
                .iter()
                .map(|s| {
                    let first = *s.first()?;
                    Some(s.iter().fold((first, first), |(lo, hi), p| (lo.min(*p), hi.max(*p))))
                })
                .collect();
            let face_of: Vec<Option<usize>> =
                free.iter().map(|&e| brep.edges.get(e as usize).and_then(|e| e.uses.first()).map(|u| u.face as usize)).collect();
            assert_eq!(choose_sweep_axis(&boxes, &face_of).0, expected_axis);

            let got = pair_up(&brep, &free, 0.1);
            let exp = naive_pair_up(&brep, &free, 0.1);
            assert_eq!(got.len(), 30);
            assert_pairs_bit_exact(&got, &exp, &format!("multi-axis {expected_axis:?}"));
        }

        // Long parallel strips along X stacked along Y: all share lo.x = 0.0 so lower-bound spread
        // chooses Y even though total X span is larger.
        let mut strip_edges = Vec::new();
        for k in 0usize..16 {
            let y = k as f64 * 10.0;
            strip_edges.push(line_edge([0.0, y, 0.0], [500.0, y, 0.0], Some((2 * k) as u32)));
            strip_edges.push(line_edge([0.0, y, 0.04], [500.0, y, 0.04], Some((2 * k + 1) as u32)));
        }
        let strips = brep_from_edges(strip_edges);
        let free: Vec<u32> = (0usize..strips.edges.len()).rev().map(|i| i as u32).collect();
        let samples: Vec<Vec<Vec3>> = free.iter().map(|&e| points(&strips, e, GAP_SAMPLES)).collect();
        let boxes: Vec<Option<(Vec3, Vec3)>> = samples
            .iter()
            .map(|s| {
                let first = *s.first()?;
                Some(s.iter().fold((first, first), |(lo, hi), p| (lo.min(*p), hi.max(*p))))
            })
            .collect();
        let face_of: Vec<Option<usize>> =
            free.iter().map(|&e| strips.edges.get(e as usize).and_then(|e| e.uses.first()).map(|u| u.face as usize)).collect();
        assert_eq!(choose_sweep_axis(&boxes, &face_of).0, SweepAxis::Y);
        assert_pairs_bit_exact(&pair_up(&strips, &free, 0.1), &naive_pair_up(&strips, &free, 0.1), "stacked strips");
    }

    #[test]
    fn pair_up_non_finite_and_degenerate_fallback() {
        let mut missing = line_edge([0.0, 0.0, 0.0], [5.0, 0.0, 0.0], Some(10));
        missing.interval = [f64::NAN, 1.0];

        let edges = vec![
            line_edge([0.0, 0.0, 0.0], [5.0, 0.0, 0.0], Some(0)),                     // 0: valid pair A
            line_edge([0.0, 0.0, 0.05], [5.0, 0.0, 0.05], Some(1)),                   // 1: valid pair B
            line_edge([20.0, 0.0, 0.0], [25.0, 0.0, 0.0], Some(2)),                   // 2: valid pair C
            line_edge([20.0, 0.0, 0.02], [25.0, 0.0, 0.02], Some(3)),                 // 3: valid pair D
            line_edge([0.0, 0.0, 0.0], [5.0, 0.0, 0.0], None),                        // 4: wire edge (no face)
            missing,                                                                  // 5: missing AABB (empty samples)
            line_edge([f64::INFINITY, 0.0, 0.0], [f64::INFINITY, 1.0, 0.0], Some(6)), // 6: infinite AABB
            line_edge([f64::NAN, 0.0, 0.0], [1.0, 0.0, 0.0], Some(7)),                // 7: NaN AABB
        ];
        let brep = brep_from_edges(edges);

        // 1. Finite boxes + missing AABB + wire edge + out-of-range edge index (exercises sweep path)
        let finite_with_missing = [5u32, 4, 999_999, 3, 1, 2, 0];
        for gap in [0.25, 0.0, -0.1, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let got = pair_up(&brep, &finite_with_missing, gap);
            let exp = naive_pair_up(&brep, &finite_with_missing, gap);
            assert_pairs_bit_exact(&got, &exp, &format!("finite+missing gap={gap}"));
        }

        // 2. Including infinite and NaN AABBs (exercises exact linear fallback)
        let with_non_finite = [7u32, 6, 5, 4, 999_999, 3, 1, 2, 0];
        for gap in [0.25, 0.0, -0.1, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let got = pair_up(&brep, &with_non_finite, gap);
            let exp = naive_pair_up(&brep, &with_non_finite, gap);
            assert_pairs_bit_exact(&got, &exp, &format!("non-finite fallback gap={gap}"));
        }
    }

    #[test]
    #[ignore = "A+B micro-benchmark for repair::pair_up sweep-and-prune (#27241)"]
    fn bench_repair_pair_up_ab() {
        for n in [2000usize, 4000usize] {
            let cols: usize = 50;
            let mut edges = Vec::with_capacity(n);
            let mut k: usize = 0;
            while k < n {
                let ix = k % cols;
                let iy = k / cols;
                let x = ix as f64 * 10.0 + (iy % 5) as f64 * 0.3;
                let y = iy as f64 * 10.0 + (ix % 7) as f64 * 0.3;
                let z = 2.0 * (ix as f64 * 0.1).det_sin() + 1.5 * (iy as f64 * 0.1).det_cos();
                if k.is_multiple_of(16) && k + 1 < n {
                    // Genuine gap pair within 0.1 mm across two distinct faces.
                    edges.push(line_edge([x, y, z], [x + 6.0, y, z], Some(k as u32)));
                    edges.push(line_edge([x, y, z + 0.04], [x + 6.0, y, z + 0.04], Some((k + 1) as u32)));
                    k += 2;
                } else if k.is_multiple_of(20) && k + 1 < n {
                    // Close AABB near-miss whose reach exceeds 0.1 mm.
                    edges.push(line_edge([x, y, z], [x + 6.0, y, z], Some(k as u32)));
                    edges.push(line_edge([x, y, z + 0.04], [x + 6.0, y + 0.25, z + 0.04], Some((k + 1) as u32)));
                    k += 2;
                } else {
                    // Unpaired shell/hole boundary edge.
                    edges.push(line_edge([x, y, z], [x + 6.0, y, z], Some(k as u32)));
                    k += 1;
                }
            }
            let brep = brep_from_edges(edges);
            // Deterministic bijection over 0..n (gcd(997, 2000) == gcd(997, 4000) == 1).
            let free: Vec<u32> = (0usize..n).map(|i| ((i * 997 + 13) % n) as u32).collect();
            let gap = 0.1;

            // Warmup + bit-exact parity check before timing.
            let ref_pairs = naive_pair_up(&brep, &free, gap);
            let opt_pairs = pair_up(&brep, &free, gap);
            assert!(!opt_pairs.is_empty(), "F={n}: expected non-empty pairs");
            assert_pairs_bit_exact(&opt_pairs, &ref_pairs, &format!("bench F={n}"));

            let iters: u32 = 3;
            let t_before = std::time::Instant::now();
            for _ in 0..iters {
                let res = std::hint::black_box(naive_pair_up(&brep, &free, gap));
                assert_eq!(res.len(), ref_pairs.len());
            }
            let before_ms = t_before.elapsed().as_secs_f64() * 1000.0 / f64::from(iters);

            let t_after = std::time::Instant::now();
            for _ in 0..iters {
                let res = std::hint::black_box(pair_up(&brep, &free, gap));
                assert_eq!(res.len(), opt_pairs.len());
            }
            let after_ms = t_after.elapsed().as_secs_f64() * 1000.0 / f64::from(iters);

            let speedup = before_ms / after_ms.max(1e-9);
            println!(
                "bench_repair_pair_up_ab F={n}: pairs={} before_ms={before_ms:.3} after_ms={after_ms:.3} speedup={speedup:.2}x",
                opt_pairs.len()
            );
        }
    }

    #[test]
    fn patching_a_loose_lid_cannot_hide_behind_the_volume_of_the_box() {
        let solid = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 10.0)).unwrap();
        let open = crate::surfaces::remove_faces(&solid, &[face_at_height(solid.record(), 10.0)]).unwrap();
        let top = copy_faces(&solid, &[Vec3::new(10.0, 10.0, 10.0)]).unwrap();
        let lid = transform(&top, Vec3::new(0.0, 0.0, 0.5), Vec3::ZERO, Vec3::Z, 0.0).unwrap();
        let part = stitch(&[&open, &lid], 0.001).unwrap();
        let opts = RepairOptions { gap: 0.2, patch_holes: true, heal_first: true };
        // Alone there is no part to repair: refused, the sheet unchanged.
        let before = lid.record().clone();
        let err = repair(&lid, &opts).unwrap_err();
        assert!(err.to_string().contains("face 1 before patching"), "{err}");
        assert!(matches!(&err, KernelError::Repair(RepairRefusal::LooseFaces { faces }) if *faces == [0]), "{err}");
        assert_eq!(lid.record(), &before);
        // Beside the box it is left out and named, and the box closes with no doubled area, as it
        // does without the lid: 20 x 20 x 10 and 2 (400 + 200 + 200).
        let loose = face_at_height(part.record(), 10.5);
        for (input, left_out) in [(&part, true), (&open, false)] {
            let (fixed, report) = repair(input, &opts).unwrap();
            assert_box(&fixed, &report);
            // The box's own hole; the lid's outline is none of the part's.
            assert_eq!((report.holes.len(), report.loose_faces.len()), (1, usize::from(left_out)), "{report:?}");
            for l in &report.loose_faces {
                assert_eq!(l.faces, [loose]);
                assert!(l.at.dist(Vec3::new(10.0, 10.0, 10.5)) < 1e-6 && (l.nearest_gap - 0.5).abs() < 1e-9, "{l:?}");
            }
        }
    }

    /// The 20 x 20 x 10 mm box whole: one shell of six faces, with nothing doubled.
    fn assert_box(fixed: &Body, report: &RepairReport) {
        assert!(report.closed && report.modelling && report.check.is_none(), "{report:?}");
        assert!(!fixed.is_surface() && report.holes.iter().all(|h| h.patched), "{report:?}");
        assert_eq!((fixed.face_count(), fixed.record().shells.len()), (6, 1));
        let m = measure(fixed).unwrap();
        assert!((m.volume - 4000.0).abs() < 1e-6, "{}", m.volume);
        assert!((m.area - 1600.0).abs() < 1e-6, "{}", m.area);
    }

    /// The box's faces but its top, and the whole box.
    fn box_open_and_whole() -> [Body; 2] {
        let solid = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 10.0)).unwrap();
        let open = crate::surfaces::remove_faces(&solid, &[face_at_height(solid.record(), 10.0)]).unwrap();
        [open, solid]
    }

    /// The one face of `body` through `p`, on its own.
    fn only_face(body: &Body, p: Vec3) -> Body {
        let sheet = copy_faces(body, &[p]).unwrap();
        assert_eq!(sheet.face_count(), 1);
        sheet
    }

    /// Curved loose sheets over the open box and over the whole one: a strip of a cylinder of radius
    /// 30 from y = 3 to 17, one with a hole of radius 2 in it, the same strip in two faces, a quarter
    /// of a cylinder of radius 5, and a cap of a ball of radius 30. A tangent patch folds
    /// back over each strip, and makes a lens of the cap: they are left out, and the box closes. How far each is from the box is read off
    /// its lowest points, which are over the box's rim or inside it.
    #[test]
    fn a_curved_loose_sheet_is_left_out_and_the_box_closes() {
        let common = |a: &Body, b: &Body| crate::boolean(a, b, crate::BoolOp::Intersect).unwrap().unwrap();
        let lying = |r: f64, z: f64| crate::cylinder(Vec3::new(-10.0, 10.0, z), Vec3::X, r, 40.0).unwrap();
        // The strips' top is 5 mm over the box, at z = 15.
        let strip = |a: f64, b: f64| {
            let middle = (a + b) / 2.0;
            let top = -15.0 + (900.0 - (middle - 10.0) * (middle - 10.0)).sqrt();
            let slab = box_solid(Vec3::new(2.0, a, 11.0), Vec3::new(18.0, b, 20.0)).unwrap();
            only_face(&common(&lying(30.0, -15.0), &slab), Vec3::new(4.0, middle, top))
        };
        let whole = strip(3.0, 17.0);
        let holed = {
            let slab = box_solid(Vec3::new(2.0, 3.0, 11.0), Vec3::new(18.0, 17.0, 20.0)).unwrap();
            only_face(&cut(&common(&lying(30.0, -15.0), &slab), &bore(10.0, 10.0, 0.0, 2.0, 40.0)), Vec3::new(4.0, 10.0, 15.0))
        };
        let halves = stitch(&[&strip(3.0, 10.0), &strip(10.0, 17.0)], 1e-4).unwrap();
        assert_eq!(halves.face_count(), 2);
        let quarter = {
            let slab = box_solid(Vec3::new(2.0, 10.0, 12.0), Vec3::new(18.0, 20.0, 30.0)).unwrap();
            // The cylinder's seam cuts it in two.
            let picks = [10.0_f64, 80.0].map(|a| Vec3::new(10.0, 10.0 + 5.0 * a.to_radians().det_cos(), 12.0 + 5.0 * a.to_radians().det_sin()));
            copy_faces(&common(&lying(5.0, 12.0), &slab), &picks).unwrap()
        };
        let cap = {
            let ball = crate::sphere(Vec3::new(10.0, 10.0, -15.0), 30.0).unwrap();
            let slab = box_solid(Vec3::new(-20.0, -20.0, 14.0), Vec3::new(40.0, 40.0, 20.0)).unwrap();
            only_face(&common(&ball, &slab), Vec3::new(10.0, 10.0, 15.0))
        };
        // The strips' ends at y = 3 and 17, and the straight ends of the halves on y = 10.
        let end = (900.0_f64 - 49.0).sqrt() - 15.0;
        // From the strip's corner (2, 3, end) to the box's rim along x = 0, 2 mm aside.
        let strip_gap = (4.0 + (end - 10.0) * (end - 10.0)).sqrt();
        // The quarter's lower edge is at (y, z) = (15, 12), 2 mm from the rim's side x = 0.
        let quarter_gap = 8.0_f64.sqrt();
        // The cap's rim is a circle of radius sqrt(900 - 29^2) = 7.681 at z = 14, about the middle.
        let cap_gap = (175.0 - 20.0 * 59.0_f64.sqrt()).sqrt();
        let opts = RepairOptions { gap: 0.2, patch_holes: true, heal_first: true };
        let [open, solid] = box_open_and_whole();
        for (name, sheet, over_open, over_whole) in [
            ("strip", &whole, strip_gap, end - 10.0),
            ("holed", &holed, strip_gap, end - 10.0),
            ("halves", &halves, strip_gap, end - 10.0),
            ("quarter", &quarter, quarter_gap, 2.0),
            ("cap", &cap, cap_gap, 4.0),
        ] {
            for (under, gap) in [(&open, over_open), (&solid, over_whole)] {
                let part = stitch(&[under, sheet], 1e-6).unwrap();
                let (fixed, report) = repair(&part, &opts).unwrap_or_else(|e| panic!("{name}: {e}"));
                assert_box(&fixed, &report);
                let [l] = report.loose_faces.as_slice() else { panic!("{name}: {report:?}") };
                assert!((l.nearest_gap - gap).abs() < 1e-6, "{name}: {} against {gap}", l.nearest_gap);
                let all: Vec<usize> = (0..part.face_count()).filter(|&f| part.record().faces[f].surface == sheet.record().faces[0].surface).collect();
                assert_eq!(all.len(), sheet.face_count(), "{name}");
                assert_eq!(l.faces, all, "{name}");
                assert!(crate::point_closest(l.at, &part, crate::Members::Faces(&l.faces)).unwrap().unwrap().distance < 1e-6, "{name}: {l:?}");
            }
            // Alone it is no part with a loose face: its outline is named as before, and the cap's,
            // which a tangent patch does close, patched.
            match repair(sheet, &opts) {
                Ok((_, report)) => assert!(report.closed == (name == "cap") && report.loose_faces.is_empty(), "{name}: {report:?}"),
                Err(e) => assert!(name != "cap" && e.to_string().contains("nothing sewn: the free edges bound holes"), "{name}: {e}"),
            }
        }
    }

    /// Two loose lids over one box are two sheets, each named with its own gap; a lid that is not
    /// asked to be patched stays, its outline offered as a hole.
    #[test]
    fn each_loose_sheet_is_named_and_none_goes_unless_holes_are_patched() {
        let [open, solid] = box_open_and_whole();
        let top = only_face(&solid, Vec3::new(10.0, 10.0, 10.0));
        let up = |by: f64| transform(&top, Vec3::new(0.0, 0.0, by), Vec3::ZERO, Vec3::Z, 0.0).unwrap();
        for under in [&open, &solid] {
            let part = stitch(&[under, &up(0.5), &up(3.0)], 1e-6).unwrap();
            let opts = RepairOptions { gap: 0.2, patch_holes: true, heal_first: true };
            let (fixed, report) = repair(&part, &opts).unwrap();
            assert_box(&fixed, &report);
            let mut gaps: Vec<f64> = report.loose_faces.iter().map(|l| l.nearest_gap).collect();
            gaps.sort_by(f64::total_cmp);
            assert!(gaps.len() == 2 && (gaps[0] - 0.5).abs() < 1e-9 && (gaps[1] - 3.0).abs() < 1e-9, "{gaps:?}");
            for l in &report.loose_faces {
                assert_eq!(l.faces, [face_at_height(part.record(), 10.0 + l.nearest_gap)]);
            }
            let err = repair(&part, &RepairOptions { patch_holes: false, ..opts }).unwrap_err().to_string();
            assert!(err.contains("patch them to close the part") && !err.contains("loose"), "{err}");
        }
    }

    /// The wall of a tube is no loose sheet: its patches close it, a body of its own beside the box.
    /// Half a ball closes too. Nothing is left out of either.
    #[test]
    fn an_open_wall_that_closes_round_a_volume_stays() {
        let [open, _] = box_open_and_whole();
        let tube = only_face(&bore(50.0, 10.0, 0.0, 4.0, 8.0), Vec3::new(54.0, 10.0, 4.0));
        let ball = crate::sphere(Vec3::new(50.0, 10.0, 0.0), 5.0).unwrap();
        let above = box_solid(Vec3::new(40.0, 0.0, 0.0), Vec3::new(60.0, 20.0, 20.0)).unwrap();
        let dome = only_face(&crate::boolean(&ball, &above, crate::BoolOp::Intersect).unwrap().unwrap(), Vec3::new(50.0, 10.0, 5.0));
        for (wall, volume) in [(&tube, std::f64::consts::PI * 128.0), (&dome, std::f64::consts::PI * 250.0 / 3.0)] {
            let part = stitch(&[&open, wall], 1e-6).unwrap();
            let (fixed, report) = repair(&part, &RepairOptions { gap: 0.2, patch_holes: true, heal_first: true }).unwrap();
            assert!(report.closed && report.loose_faces.is_empty(), "{report:?}");
            // The tangent patches bulge out of the openings, so the wall holds at least what flat ones give.
            assert!(measure(&fixed).unwrap().volume >= 4000.0 + volume);
            // Were its holes not patched, it would still be the wall of something.
            let faces: Vec<usize> = (0..part.face_count()).filter(|f| !matches!(part.record().faces[*f].surface, b::Surface::Plane { .. })).collect();
            assert!(faces.len() == wall.face_count() && !is_part_of_one_side(&part, &faces).unwrap(), "{faces:?}");
        }
    }

    #[test]
    fn a_thin_box_and_a_real_inner_shell_are_not_loose_faces() {
        let sheet = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 0.05)).unwrap();
        let open = crate::surfaces::remove_faces(&sheet, &[face_at_height(sheet.record(), 0.05)]).unwrap();
        let (fixed, report) = repair(&open, &RepairOptions { gap: 0.2, patch_holes: true, heal_first: true }).unwrap();
        assert!(report.closed && report.modelling);
        assert_eq!(fixed.face_count(), 6);
        assert!((measure(&fixed).unwrap().volume - 20.0).abs() < 1e-6);

        let outer = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 10.0)).unwrap();
        let inner = box_solid(Vec3::new(5.0, 5.0, 2.0), Vec3::new(15.0, 15.0, 8.0)).unwrap();
        let hollow = cut(&outer, &inner);
        assert_eq!(hollow.record().shells.len(), 2);
        // The same void with its top missing: the patch closes round a volume.
        let open = crate::surfaces::remove_faces(&hollow, &[face_at_height(hollow.record(), 8.0)]).unwrap();
        let loops = free_loops(&open);
        assert_eq!(loops.len(), 1);
        assert!(loose_sheets(&open, &loops, &[], &[]).unwrap().is_empty());
        assert!((measure(&hollow).unwrap().volume - 3400.0).abs() < 1e-6);
        // Repaired, it keeps its void: 4000 - 10 x 10 x 6 mm³, and with a loose lid over it too.
        let top = copy_faces(&outer, &[Vec3::new(10.0, 10.0, 10.0)]).unwrap();
        let lid = transform(&top, Vec3::new(0.0, 0.0, 0.5), Vec3::ZERO, Vec3::Z, 0.0).unwrap();
        let no_top = crate::surfaces::remove_faces(&hollow, &[face_at_height(hollow.record(), 10.0)]).unwrap();
        let with_lid = |b: &Body| stitch(&[b, &lid], 1e-6).unwrap();
        // The part without its top, its void whole, and the lid: side by side, as an import has them.
        let with_no_top_lid = crate::surfaces::unsewn(&[&no_top, &lid]).unwrap().0;
        for (part, left_out) in [(open.clone(), 0), (with_lid(&open), 1), (no_top.clone(), 0), (with_no_top_lid, 1), (with_lid(&hollow), 1)] {
            let (fixed, report) = repair(&part, &RepairOptions { gap: 0.2, patch_holes: true, heal_first: true }).unwrap();
            assert!(report.closed && report.modelling && report.loose_faces.len() == left_out, "{report:?}");
            assert_eq!((fixed.face_count(), fixed.record().shells.len()), (12, 2));
            assert!((measure(&fixed).unwrap().volume - 3400.0).abs() < 1e-6);
        }
    }

    /// A box of 20 mm with an empty space of 10 mm in it, and a loose block of 4 mm in that space:
    /// 8000 - 1000 + 64 mm³, once its missing top is patched. The block, apart from it, is a second
    /// solid as well.
    #[test]
    fn a_solid_in_a_void_stays_a_solid() {
        let cube = |half: f64, z: f64| box_solid(Vec3::new(-half, -half, z - half), Vec3::new(half, half, z + half)).unwrap();
        let hollow = cut(&cube(10.0, 0.0), &cube(5.0, 0.0));
        let no_top = crate::surfaces::remove_faces(&hollow, &[face_at_height(hollow.record(), 10.0)]).unwrap();
        for (z, volume) in [(0.0, 7064.0), (30.0, 7064.0)] {
            let part = crate::surfaces::unsewn(&[&no_top, &cube(2.0, z)]).unwrap().0;
            let (fixed, report) = repair(&part, &RepairOptions { gap: 0.2, patch_holes: true, heal_first: true }).unwrap();
            assert!(report.closed && report.modelling && report.check.is_none() && report.loose_faces.is_empty(), "{report:?}");
            assert_eq!((fixed.face_count(), fixed.record().shells.len()), (18, 3));
            assert!((measure(&fixed).unwrap().volume - volume).abs() < 1e-6, "{z}: {}", measure(&fixed).unwrap().volume);
        }
    }

    /// Where the kernel can't say whether a closed shell in the part is a void, the report names its
    /// faces: the part then has it as a solid, and 4000 + 600 mm³ where it is a void. A block clear of
    /// the part is asked nothing about.
    #[test]
    fn a_shell_that_may_be_a_void_is_named() {
        let opts = RepairOptions { gap: 0.2, patch_holes: true, heal_first: true };
        let unknown: Surrounds = |_, _, _| Err(KernelError::Failed("no class".into()));
        let outer = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 10.0)).unwrap();
        let void = box_solid(Vec3::new(5.0, 5.0, 2.0), Vec3::new(15.0, 15.0, 8.0)).unwrap();
        let hollow = cut(&outer, &void);
        let without = |b: &Body, z: f64| crate::surfaces::remove_faces(b, &[face_at_height(b.record(), z)]).unwrap();
        for z in [8.0, 10.0] {
            let part = without(&hollow, z);
            let (fixed, report) = repair_by(&part, &opts, unknown).unwrap();
            assert!(report.closed && report.modelling, "{report:?}");
            let [shell] = report.maybe_voids.as_slice() else { panic!("{z}: {report:?}") };
            let on_void = |f: &usize| void.classify_point(fixed.face_centroid(*f).unwrap().unwrap().1).unwrap() == crate::PointClass::OnBoundary;
            let inner: Vec<usize> = (0..fixed.face_count()).filter(on_void).collect();
            assert!(*shell == inner && inner.len() == 6, "{z}: {shell:?} against {inner:?}");
            assert!((measure(&fixed).unwrap().volume - 4600.0).abs() < 1e-6, "{z}");
            let (fixed, report) = repair(&part, &opts).unwrap();
            assert!(report.maybe_voids.is_empty() && report.solids_made_voids.is_empty(), "{z}: {report:?}");
            assert!((measure(&fixed).unwrap().volume - 3400.0).abs() < 1e-6, "{z}");
            let stopped: Surrounds = |_, _, _| Err(KernelError::Stopped("by the test".into()));
            assert!(matches!(repair_by(&part, &opts, stopped), Err(KernelError::Stopped(_))), "{z}");
        }
        let apart =
            crate::surfaces::unsewn(&[&without(&outer, 10.0), &box_solid(Vec3::new(40.0, 0.0, 0.0), Vec3::new(45.0, 5.0, 5.0)).unwrap()]).unwrap().0;
        let (fixed, report) = repair_by(&apart, &opts, unknown).unwrap();
        assert!(report.maybe_voids.is_empty() && (measure(&fixed).unwrap().volume - 4125.0).abs() < 1e-6, "{report:?}");
    }

    /// A whole solid in an open box, its faces outward, is made a void as the part closes round it:
    /// 4000 - 600 mm³, and the report names its faces. A void that faced inward already, and one the
    /// repair closed, are no news.
    #[test]
    fn a_solid_made_a_void_is_named() {
        let opts = RepairOptions { gap: 0.2, patch_holes: true, heal_first: true };
        let outer = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 10.0)).unwrap();
        let inner = box_solid(Vec3::new(5.0, 5.0, 2.0), Vec3::new(15.0, 15.0, 8.0)).unwrap();
        let without = |b: &Body, z: f64| crate::surfaces::remove_faces(b, &[face_at_height(b.record(), z)]).unwrap();
        let open = without(&outer, 10.0);
        let lid =
            transform(&copy_faces(&outer, &[Vec3::new(10.0, 10.0, 10.0)]).unwrap(), Vec3::new(0.0, 0.0, 0.5), Vec3::ZERO, Vec3::Z, 0.0).unwrap();
        let side_by_side = |parts: &[&Body]| crate::surfaces::unsewn(parts).unwrap().0;
        for (name, part, made) in [
            ("solid", side_by_side(&[&open, &inner]), true),
            ("solid and a loose lid", side_by_side(&[&open, &inner, &lid]), true),
            ("facing in", side_by_side(&[&open, &turned_over(&inner).unwrap()]), false),
            ("void", without(&cut(&outer, &inner), 10.0), false),
            ("void without its top", without(&cut(&outer, &inner), 8.0), false),
            ("solid without its top", side_by_side(&[&open, &without(&inner, 8.0)]), false),
        ] {
            let (fixed, report) = repair(&part, &opts).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(report.closed && report.modelling && report.check.is_none() && report.maybe_voids.is_empty(), "{name}: {report:?}");
            assert!((measure(&fixed).unwrap().volume - 3400.0).abs() < 1e-6, "{name}");
            let on_void = |f: &usize| inner.classify_point(fixed.face_centroid(*f).unwrap().unwrap().1).unwrap() == crate::PointClass::OnBoundary;
            let faces: Vec<usize> = (0..fixed.face_count()).filter(on_void).collect();
            assert_eq!(faces.len(), 6, "{name}");
            assert_eq!(report.solids_made_voids, if made { vec![faces] } else { Vec::new() }, "{name}");
        }
    }

    /// One shell that can't be told leaves the others as they are: of two voids of 4 x 4 x 4 mm³ in the
    /// part the kernel only says where the one at x < 10 lies, 4000 - 64 + 64 mm³.
    #[test]
    fn a_shell_that_can_be_told_is_a_void_beside_one_that_cannot() {
        let block = |x: f64| box_solid(Vec3::new(x, 8.0, 3.0), Vec3::new(x + 4.0, 12.0, 7.0)).unwrap();
        let hollow = cut(&cut(&box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 10.0)).unwrap(), &block(3.0)), &block(13.0));
        let part = crate::surfaces::remove_faces(&hollow, &[face_at_height(hollow.record(), 10.0)]).unwrap();
        let half: Surrounds = |solid, void, points| {
            if points.iter().all(|p| p.x < 10.0) {
                crate::distance::surrounds(solid, void, points)
            } else {
                Err(KernelError::Failed("no class".into()))
            }
        };
        let (fixed, report) = repair_by(&part, &RepairOptions { gap: 0.2, patch_holes: true, heal_first: true }, half).unwrap();
        let [shell] = report.maybe_voids.as_slice() else { panic!("{report:?}") };
        assert!(shell.len() == 6 && shell.iter().all(|&f| fixed.face_centroid(f).unwrap().unwrap().1.x > 12.9), "{shell:?}");
        assert!((measure(&fixed).unwrap().volume - 4000.0).abs() < 1e-6);
    }

    /// The loops of `body`'s free edges.
    fn free_loops(body: &Body) -> Vec<Vec<usize>> {
        let r = body.record();
        loops_of(r, &free_edges(r).unwrap()).iter().map(|l| l.iter().map(|&e| e as usize).collect()).collect()
    }

    /// Converting the loose sheet to a spline keeps its two trims. Their common patch
    /// duplicates 10 × 10 − 4 × 4 mm² without enclosing any volume, even beside a real box.
    #[test]
    fn a_loose_spline_sheet_with_a_hole_is_not_its_own_lid() {
        let block = box_solid(Vec3::new(5.0, 5.0, 0.0), Vec3::new(15.0, 15.0, 10.5)).unwrap();
        let plate = cut(&block, &box_solid(Vec3::new(8.0, 8.0, -1.0), Vec3::new(12.0, 12.0, 11.0)).unwrap());
        let sheet = copy_faces(&plate, &[Vec3::new(6.0, 6.0, 10.5)]).unwrap();
        let solid = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 10.0)).unwrap();
        let open = crate::surfaces::remove_faces(&solid, &[face_at_height(solid.record(), 10.0)]).unwrap();
        let part = stitch(&[&open, &sheet], 0.001).unwrap();
        let opts = RepairOptions { gap: 0.2, patch_holes: true, heal_first: true };
        for (input, alone) in [(&sheet, true), (&part, false)] {
            let loose = face_at_height(input.record(), 10.5);
            let (record, _) = solidcore_ops::surface_cvs::convert_faces(input.record(), &[loose]).unwrap();
            assert!(matches!(record.faces[loose].surface, b::Surface::Spline { .. }));
            assert_eq!(record.faces[loose].loops.len(), 2);
            let converted = Body::from_record(record.clone()).unwrap();
            if alone {
                let err = repair(&converted, &opts).unwrap_err();
                assert!(matches!(&err, KernelError::Repair(RepairRefusal::LooseFaces { faces }) if *faces == [loose]), "{err}");
            } else {
                let (fixed, report) = repair(&converted, &opts).unwrap();
                assert_box(&fixed, &report);
                let [l] = report.loose_faces.as_slice() else { panic!("{report:?}") };
                assert_eq!(l.faces, [loose]);
                // The sheet's outline is 5 mm in from the box's rim, 0.5 mm up; the point is on the
                // sheet, at the edge of its 4 x 4 mm hole.
                assert!((l.nearest_gap - 25.25_f64.sqrt()).abs() < 1e-6, "{l:?}");
                assert!((l.at.z - 10.5).abs() < 1e-6 && (l.at - Vec3::new(10.0, 10.0, 10.5)).len() >= 2.0 - 1e-6, "{l:?}");
            }
            assert_eq!(converted.record(), &record);
        }
    }

    /// A loose sheet with a hole in it: patches that close both its loops only double it, a patch on
    /// one of them does not. In the box's opening it is part of the missing top, and the box closes.
    #[test]
    fn a_loose_sheet_with_a_hole_is_loose_only_when_patches_close_all_of_it() {
        let block = box_solid(Vec3::new(5.0, 5.0, 0.0), Vec3::new(15.0, 15.0, 10.0)).unwrap();
        let plate = cut(&block, &box_solid(Vec3::new(8.0, 8.0, -1.0), Vec3::new(12.0, 12.0, 11.0)).unwrap());
        let sheet = copy_faces(&plate, &[Vec3::new(6.0, 6.0, 10.0)]).unwrap();
        let loops = free_loops(&sheet);
        assert_eq!((sheet.face_count(), loops.len()), (1, 2));
        for alone in &loops {
            assert!(loose_sheets(&sheet, std::slice::from_ref(alone), &[], &[Some(0)]).unwrap().is_empty());
        }
        let opts = RepairOptions { gap: 0.2, patch_holes: true, heal_first: true };
        // A patch on each loop, and the one patch with the hole in it that the repair makes.
        for err in [loose_sheets(&sheet, &loops, &[], &[Some(0)]).map(|_| ()).unwrap_err(), repair(&sheet, &opts).unwrap_err()] {
            assert!(matches!(&err, KernelError::Repair(RepairRefusal::LooseFaces { faces }) if *faces == [0]), "{err}");
        }

        let solid = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 10.0)).unwrap();
        let open = crate::surfaces::remove_faces(&solid, &[face_at_height(solid.record(), 10.0)]).unwrap();
        let part = stitch(&[&open, &sheet], 0.001).unwrap();
        let (fixed, report) = repair(&part, &opts).unwrap();
        assert!(report.closed && report.modelling, "{report:?}");
        assert!(report.holes.len() == 3 && report.holes.iter().all(|h| h.patched), "{report:?}");
        // The box's five, the sheet, the patch round it and the one in its hole.
        assert_eq!((fixed.face_count(), fixed.record().shells.len()), (8, 1));
        let m = measure(&fixed).unwrap();
        assert!((m.volume - 4000.0).abs() < 1e-6, "{}", m.volume);
        assert!((m.area - 1600.0).abs() < 1e-6, "{}", m.area);
    }

    /// The report numbers a loose sheet as the part given does, not as the part sewn just before
    /// patching: between an open box and its lid 0.05 mm up, the sheet is face 6 of 7; with the lid
    /// sewn on, the box's six faces stand together, so the sheet is the first face or the last.
    #[test]
    fn a_loose_sheet_keeps_the_parts_own_face_number_when_a_gap_is_sewn_first() {
        let solid = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 10.0)).unwrap();
        let open = crate::surfaces::remove_faces(&solid, &[face_at_height(solid.record(), 10.0)]).unwrap();
        let top = copy_faces(&solid, &[Vec3::new(10.0, 10.0, 10.0)]).unwrap();
        let up = |by: f64| transform(&top, Vec3::new(0.0, 0.0, by), Vec3::ZERO, Vec3::Z, 0.0).unwrap();
        let mut record = stitch(&[&open, &up(0.5), &up(0.05)], 1e-6).unwrap().record().clone();
        let loose = face_at_height(&record, 10.5);
        // The open box's shell first, the loose sheet's second, the lid's last.
        let place = |s: &u32| match &record.shells[*s as usize] {
            b::Shell::Faces { faces, .. } if faces.len() == 5 => 0,
            b::Shell::Faces { faces, .. } if faces[0].face as usize == loose => 1,
            _ => 2,
        };
        let mut shells = record.regions[0].shells.clone();
        shells.sort_by_key(place);
        record.regions[0].shells = shells;
        let part = Body::from_record(record.canonical().unwrap().brep).unwrap();
        let loose = face_at_height(part.record(), 10.5);
        assert_eq!((part.face_count(), loose), (7, 5));

        let opts = RepairOptions { gap: 0.2, patch_holes: false, heal_first: true };
        let (sewn, report) = repair(&part, &opts).unwrap();
        assert_eq!((report.sewn.len(), sewn.face_count()), (4, 7), "{report:?}");
        assert_ne!(face_at_height(sewn.record(), 10.5), loose);

        let (fixed, report) = repair(&part, &RepairOptions { patch_holes: true, ..opts }).unwrap();
        assert!(report.closed && report.loose_faces.len() == 1, "{report:?}");
        assert_eq!((fixed.face_count(), fixed.record().shells.len()), (6, 1));
        assert_eq!(report.loose_faces[0].faces, [loose]);
        // From the sewn lid, 0.05 mm over the box.
        assert!((report.loose_faces[0].nearest_gap - 0.45).abs() < 1e-6, "{report:?}");
    }

    #[test]
    fn a_face_number_is_carried_over_each_step_or_not_known() {
        // A heal that removed face 1, then a stitch that listed the last face first.
        let healed = carried_faces(&[Some(0), Some(1), Some(2), Some(3)], [Some(0), Some(2), Some(3)]);
        assert_eq!(healed, [Some(0), Some(2), Some(3)]);
        assert_eq!(carried_faces(&healed, [Some(2), Some(0), None, Some(9)]), [Some(3), Some(0), None, None]);
    }

    #[test]
    fn stitching_that_closes_unpaired_free_edges_clears_holes_from_report() {
        let faces = box_faces();
        let open = open_box(&faces);
        // Lid lifted 0.049 mm at x = 0 and tilted up 0.0015 mm toward x = 10 (~0.0505 mm there).
        // With gap = 0.05, pair_up pairs only the x = 0 edge, leaving the other 3 edges unpaired,
        // yet stitch_no_worse uses tol = widest * 1.05 (~0.05145 mm) and closes the whole box.
        let lifted = transform(&faces[1], Vec3::new(0.0, 0.0, 0.049), Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), 0.0).unwrap();
        let lid = transform(&lifted, Vec3::ZERO, Vec3::new(0.0, 10.0, 30.049), Vec3::new(0.0, 1.0, 0.0), -0.00015).unwrap();
        let part = stitch(&[&open, &lid], 1e-6).unwrap();
        assert_eq!(part.record().edges.iter().filter(|e| e.uses.len() == 1).count(), 8);

        for patch_holes in [false, true] {
            let (fixed, report) = repair(&part, &RepairOptions { gap: 0.05, patch_holes, heal_first: true }).unwrap();
            assert!(report.closed && report.modelling, "{report:?}");
            assert!(report.holes.is_empty(), "closed body must not report stale holes: {report:?}");
            assert_eq!(report.faces, [6, 6]);
            assert!(!report.sewn.is_empty(), "{report:?}");
            let volume = measure(&fixed).unwrap().volume;
            assert!((6000.0..=6015.0).contains(&volume), "{volume}");
        }
    }

    #[test]
    fn repair_heals_2d_uv_trim_cusp_and_3d_bspline_cusp_without_raising_tolerances() {
        use solidcore_record::brep::{Curve, Curve2, Loop, Surface};

        let box_with_2d_cusp = || -> Body {
            let mut rec = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap().record().clone();
            rec.tolerance = 1e-4;
            for v in &mut rec.vertices {
                v.tolerance = 5e-3;
            }
            for e in &mut rec.edges {
                e.tolerance = 5e-3;
            }
            let (ei, a, b, ivl) = rec
                .edges
                .iter()
                .enumerate()
                .find_map(|(i, e)| match e.curve {
                    Curve::Line { start, end } if (start[0] - end[0]).abs() > 5.0 => Some((i as u32, start, end, e.interval)),
                    _ => None,
                })
                .expect("x-aligned box edge");
            let [t0, t1] = ivl;
            let tk = |s: f64| t0 + s * (t1 - t0);
            let target_face = rec.edges[ei as usize].uses[0].face as usize;
            {
                let vertices = &rec.vertices;
                let edges = &rec.edges;
                let face = &mut rec.faces[target_face];
                if let Surface::Plane { origin, u_axis, v_axis } = face.surface {
                    let project = |p: [f64; 3]| -> [f64; 2] {
                        let d = [p[0] - origin[0], p[1] - origin[1], p[2] - origin[2]];
                        [d[0] * u_axis[0] + d[1] * u_axis[1] + d[2] * u_axis[2], d[0] * v_axis[0] + d[1] * v_axis[1] + d[2] * v_axis[2]]
                    };
                    let (mut u0, mut u1) = (f64::INFINITY, f64::NEG_INFINITY);
                    let (mut v0, mut v1) = (f64::INFINITY, f64::NEG_INFINITY);
                    for l in &face.loops {
                        if let Loop::Edges { edges: loop_edges } = l {
                            for oe in loop_edges {
                                for vi in edges[oe.edge as usize].vertices {
                                    let [u, v] = project(vertices[vi as usize].point);
                                    u0 = u0.min(u);
                                    u1 = u1.max(u);
                                    v0 = v0.min(v);
                                    v1 = v1.max(v);
                                }
                            }
                        }
                    }
                    let pt_s = |u: f64, v: f64| -> [f64; 3] {
                        [
                            origin[0] + u * u_axis[0] + v * v_axis[0],
                            origin[1] + u * u_axis[1] + v * v_axis[1],
                            origin[2] + u * u_axis[2] + v * v_axis[2],
                        ]
                    };
                    face.surface = Surface::Spline {
                        u_knots: vec![u0, u0, u1, u1],
                        v_knots: vec![v0, v0, v1, v1],
                        points: vec![vec![pt_s(u0, v0), pt_s(u0, v1)], vec![pt_s(u1, v0), pt_s(u1, v1)]],
                    };
                    face.domain = [[u0, u1], [v0, v1]];
                    let uv0 = project(a);
                    let uv1 = project(b);
                    let len = ((uv1[0] - uv0[0]).det_powi(2) + (uv1[1] - uv0[1]).det_powi(2)).sqrt();
                    let nu = [-(uv1[1] - uv0[1]) / len, (uv1[0] - uv0[0]) / len];
                    let lerp = |s: f64| [uv0[0] + s * (uv1[0] - uv0[0]), uv0[1] + s * (uv1[1] - uv0[1])];
                    let spike = |s: f64, d: f64| {
                        let p = lerp(s);
                        [p[0] + d * nu[0], p[1] + d * nu[1]]
                    };
                    let knots = vec![
                        tk(0.0),
                        tk(0.0),
                        tk(0.0),
                        tk(0.0),
                        tk(0.25),
                        tk(0.4999),
                        tk(0.49998),
                        tk(0.5),
                        tk(0.50002),
                        tk(0.5001),
                        tk(0.75),
                        tk(1.0),
                        tk(1.0),
                        tk(1.0),
                        tk(1.0),
                    ];
                    let pts = vec![
                        lerp(0.0),
                        lerp(0.08),
                        lerp(0.20),
                        lerp(0.35),
                        spike(0.4999, 0.0),
                        spike(0.5, 2e-3),
                        spike(0.5001, 0.0),
                        lerp(0.65),
                        lerp(0.80),
                        lerp(0.92),
                        lerp(1.0),
                    ];
                    for l in &mut face.loops {
                        if let Loop::Edges { edges: loop_edges } = l {
                            for oe in loop_edges {
                                if oe.edge == ei {
                                    oe.pcurve = Curve2::Spline { knots: knots.clone(), points: pts.clone() }.into();
                                }
                            }
                        }
                    }
                }
            }
            Body::from_record(rec).unwrap()
        };

        let bad_2d = box_with_2d_cusp();
        let before_2d = crate::validation::failing_check(&bad_2d).unwrap().into_failure().expect("Test #13 fails before repair");
        assert!(before_2d.tests.iter().any(|t| t.number == Some(13)), "{before_2d:?}");

        // With `heal_first: false`, the cusp heal is skipped cleanly.
        let skipped = repair(&bad_2d, &RepairOptions { gap: 0.2, patch_holes: false, heal_first: false }).unwrap_err();
        assert!(matches!(skipped, KernelError::Repair(RepairRefusal::CheckFails(_))), "{skipped:?}");

        // With `heal_first: true`, #13 is healed with zero tolerance growth.
        let (healed_2d, rep_2d) = repair(&bad_2d, &RepairOptions { gap: 0.2, patch_holes: false, heal_first: true }).unwrap();
        let ch = rep_2d.cusp_healed.as_ref().expect("cusp_healed populated");
        assert!(ch.healed_trims >= 1, "{ch:?}");
        assert_eq!(rep_2d.largest_edge_tolerance[0], rep_2d.largest_edge_tolerance[1]);
        assert!(rep_2d.closed && rep_2d.modelling);
        assert_eq!(crate::validation::failing_check(&healed_2d).unwrap(), crate::validation::Checked::Passed);

        // 3D curve cusp (#14) healed cleanly through `repair`.
        let mut rec_3d = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap().record().clone();
        rec_3d.tolerance = 1e-4;
        for v in &mut rec_3d.vertices {
            v.tolerance = 5e-3;
        }
        for e in &mut rec_3d.edges {
            e.tolerance = 5e-3;
        }
        let (ei3, a3, b3, ivl3) = rec_3d
            .edges
            .iter()
            .enumerate()
            .find_map(|(i, e)| match e.curve {
                Curve::Line { start, end } if (start[0] - end[0]).abs() > 5.0 => Some((i as u32, start, end, e.interval)),
                _ => None,
            })
            .expect("x-aligned box edge");
        let [t30, t31] = ivl3;
        let tk3 = |s: f64| t30 + s * (t31 - t30);
        let lerp3 = |t: f64| [a3[0] + t * (b3[0] - a3[0]), a3[1] + t * (b3[1] - a3[1]), a3[2] + t * (b3[2] - a3[2])];
        let bump3 = |t: f64, dz: f64| {
            let p = lerp3(t);
            [p[0], p[1], p[2] + dz]
        };
        rec_3d.edges[ei3 as usize].curve = Curve::Spline {
            knots: vec![
                tk3(0.0),
                tk3(0.0),
                tk3(0.0),
                tk3(0.0),
                tk3(0.25),
                tk3(0.4999),
                tk3(0.49995),
                tk3(0.5),
                tk3(0.50005),
                tk3(0.5001),
                tk3(0.75),
                tk3(1.0),
                tk3(1.0),
                tk3(1.0),
                tk3(1.0),
            ],
            points: vec![
                lerp3(0.0),
                lerp3(0.08),
                lerp3(0.20),
                lerp3(0.35),
                bump3(0.4999, 0.45e-3),
                bump3(0.5, 1.5e-3),
                bump3(0.5001, 0.45e-3),
                lerp3(0.65),
                lerp3(0.80),
                lerp3(0.92),
                lerp3(1.0),
            ],
        };
        for face in &mut rec_3d.faces {
            if let Surface::Plane { origin, u_axis, v_axis } = &face.surface {
                let project = |p: [f64; 3]| -> [f64; 2] {
                    let d = [p[0] - origin[0], p[1] - origin[1], p[2] - origin[2]];
                    [d[0] * u_axis[0] + d[1] * u_axis[1] + d[2] * u_axis[2], d[0] * v_axis[0] + d[1] * v_axis[1] + d[2] * v_axis[2]]
                };
                for l in &mut face.loops {
                    if let Loop::Edges { edges } = l {
                        for oe in edges {
                            if oe.edge == ei3 {
                                oe.pcurve = Curve2::Spline { knots: vec![t30, t30, t31, t31], points: vec![project(a3), project(b3)] }.into();
                            }
                        }
                    }
                }
            }
        }
        let bad_3d = Body::from_record(rec_3d).unwrap();
        let before_3d = crate::validation::failing_check(&bad_3d).unwrap().into_failure().expect("Test #14 fails before repair");
        assert!(before_3d.tests.iter().any(|t| t.number == Some(14)), "{before_3d:?}");
        let (healed_3d, rep_3d) = repair(&bad_3d, &RepairOptions { gap: 0.2, patch_holes: false, heal_first: true }).unwrap();
        assert!(rep_3d.cusp_healed.is_some(), "{rep_3d:?}");
        assert_eq!(rep_3d.largest_edge_tolerance[0], rep_3d.largest_edge_tolerance[1]);
        assert!(rep_3d.closed && rep_3d.modelling);
        assert_eq!(crate::validation::failing_check(&healed_3d).unwrap(), crate::validation::Checked::Passed);
    }

    #[test]
    fn repairs_off_vertex_curve_endpoints_near_other_topology_and_stale_trims() {
        // 1. Notched block with a 0.004 mm slot so vertex tolerance growth reaches the far wall,
        // forcing curve-endpoint snapping and UV trim rebuilds.
        let base = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let slot = box_solid(Vec3::new(5.0, 2.0, -1.0), Vec3::new(5.004, 11.0, 11.0)).unwrap();
        let u = crate::boolean(&base, &slot, crate::BoolOp::Cut).unwrap().unwrap();
        let expected_vol = measure(&u).unwrap().volume;

        let mut rec = u.record().clone();
        let v_idx = rec
            .vertices
            .iter()
            .position(|v| (v.point[0] - 5.0).abs() < 1e-9 && (v.point[1] - 10.0).abs() < 1e-9 && (v.point[2] - 10.0).abs() < 1e-9)
            .expect("slot corner vertex") as u32;
        let mut pulled = 0;
        for e in &mut rec.edges {
            if let solidcore_record::brep::Curve::Line { start, end } = &mut e.curve {
                let touches_v = e.vertices[0] == v_idx || e.vertices[1] == v_idx;
                if !touches_v {
                    continue;
                }
                let other_pt = if e.vertices[0] == v_idx { *end } else { *start };
                let is_vertical = (other_pt[0] - 5.0).abs() < 1e-9 && (other_pt[1] - 10.0).abs() < 1e-9;
                let is_slot_top = (other_pt[0] - 5.0).abs() < 1e-9 && (other_pt[2] - 10.0).abs() < 1e-9;
                if is_vertical {
                    if e.vertices[0] == v_idx {
                        start[2] -= 0.02;
                    } else {
                        end[2] -= 0.02;
                    }
                    pulled += 1;
                } else if is_slot_top {
                    if e.vertices[0] == v_idx {
                        start[1] -= 0.02;
                    } else {
                        end[1] -= 0.02;
                    }
                    pulled += 1;
                }
            }
        }
        assert_eq!(pulled, 2);

        let bad = Body::from_record(rec).unwrap();
        assert!(crate::validation::failing_check(&bad).unwrap().failure().is_some(), "expected failures before repair");

        let (repaired, report) = repair(&bad, &RepairOptions { gap: 0.2, patch_holes: false, heal_first: true }).unwrap();
        let gap_rep = report.gap_repaired.as_ref().expect("gap_repaired report populated");
        assert!(gap_rep.snapped_edges >= 2, "{gap_rep:?}");
        assert_eq!(gap_rep.failed[1], 0, "{gap_rep:?}");
        assert!(report.closed && report.modelling, "{report:?}");
        assert!(crate::validation::failing_check(&repaired).unwrap().passed(), "expected 0 SMLib failures after repair");
        assert!((measure(&repaired).unwrap().volume - expected_vol).abs() < 1e-3);

        // 2. Cylinder with a stale UV trim endpoint failing SmTrimmingTools::Test #0/#1 while 3D edges meet.
        let cyl = crate::cylinder(Vec3::ZERO, Vec3::Z, 5.0, 10.0).unwrap();
        let cyl_vol = measure(&cyl).unwrap().volume;
        let mut stale_rec = cyl.record().clone();
        let wall_face =
            stale_rec.faces.iter_mut().find(|f| !matches!(f.surface, solidcore_record::brep::Surface::Plane { .. })).expect("cylindrical wall face");
        if let solidcore_record::brep::Loop::Edges { edges } = &mut wall_face.loops[0] {
            if let solidcore_record::brep::Curve2::Spline { points, .. } = &mut *edges[0].pcurve {
                points[0][0] += 0.25;
            } else {
                panic!("expected spline pcurve");
            }
        } else {
            panic!("expected edge loop");
        }
        let stale = Body::from_record(stale_rec).unwrap();
        assert!(crate::validation::failing_check(&stale).unwrap().failure().is_some(), "expected trimming failure before repair");
        let (repaired2, report2) = repair(&stale, &RepairOptions { gap: 0.2, patch_holes: false, heal_first: true }).unwrap();
        let gap_rep2 = report2.gap_repaired.as_ref().expect("gap_repaired report populated");
        assert!(gap_rep2.rebuilt_trims >= 1, "{gap_rep2:?}");
        assert!(report2.closed && report2.modelling, "{report2:?}");
        assert!(crate::validation::failing_check(&repaired2).unwrap().passed(), "expected 0 SMLib failures after trim rebuild");
        assert!((measure(&repaired2).unwrap().volume - cyl_vol).abs() < 1e-2);
    }

    #[test]
    fn repair_populates_refused_for_unrepairable_endpoint_and_trim_gap() {
        let good = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let mut record = good.record().clone();
        if let solidcore_record::brep::Curve::Line { start, end } = &mut record.edges[0].curve {
            for (s, e) in start.iter_mut().zip(end.iter()) {
                *s += 0.035 * (*e - *s);
            }
        } else {
            panic!("expected box line edge");
        }
        let bad = Body::from_record(record).unwrap();
        let err = repair(&bad, &RepairOptions { gap: 0.1, patch_holes: false, heal_first: true }).unwrap_err();
        match err {
            KernelError::Repair(RepairRefusal::GapRepairRefused { check, refused }) => {
                assert!(check.failures > 0);
                assert!(
                    refused.iter().any(|r| r.starts_with("edge left:") && r.contains("exceeds repair limit")),
                    "expected edge endpoint-limit refusal: {refused:?}"
                );
            }
            other => panic!("expected GapRepairRefused, got {other:?}"),
        }
    }

    #[test]
    fn repairs_near_miss_periodic_seams_to_zero_check_failures() {
        use solidcore_record::brep::{Curve2, Loop, Surface};

        let cyl = crate::cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap();
        let cyl_rec = cyl.record().clone();
        let cyl_side = cyl_rec.faces.iter().find(|f| matches!(f.surface, Surface::Cylinder { .. })).expect("cylinder side face").clone();

        let cutter = box_solid(Vec3::new(-15.0, -15.0, -1.0), Vec3::new(15.0, 0.0, 21.0)).unwrap();
        let half = crate::boolean(&cyl, &cutter, crate::BoolOp::Cut).unwrap().unwrap();
        let mut record = half.record().clone();
        record.tolerance = record.tolerance.max(0.02);
        for e in &mut record.edges {
            e.tolerance = e.tolerance.max(0.02);
        }
        for v in &mut record.vertices {
            v.tolerance = v.tolerance.max(0.02);
        }

        let shift_rad = -0.0005_f64;
        let (s, c) = shift_rad.det_sin_cos();
        for f in &mut record.faces {
            if !matches!(f.surface, Surface::Cylinder { .. }) {
                continue;
            }
            let mut surf = cyl_side.surface.clone();
            if let Surface::Cylinder { frame, .. } = &mut surf {
                let rot = |p: [f64; 3]| [p[0] * c - p[1] * s, p[0] * s + p[1] * c, p[2]];
                frame.x_axis = rot(frame.x_axis);
                frame.y_axis = rot(frame.y_axis);
            }
            let mut nurbs = cyl_side.nurbs.clone();
            let (u_min, u_period, v_min, v_period) = if let Some(Surface::RationalSpline { u_knots, v_knots, homogeneous }) = nurbs.as_deref_mut() {
                for row in homogeneous.iter_mut() {
                    for h in row.iter_mut() {
                        let nx = h[0] * c - h[1] * s;
                        let ny = h[0] * s + h[1] * c;
                        h[0] = nx;
                        h[1] = ny;
                    }
                }
                let du = u_knots.len().saturating_sub(homogeneous.len() + 1);
                let dv = v_knots.len().saturating_sub(homogeneous.first().map_or(0, Vec::len) + 1);
                let n_v = homogeneous.first().map_or(0, Vec::len);
                (u_knots[du], u_knots[homogeneous.len()] - u_knots[du], v_knots[dv], v_knots[n_v] - v_knots[dv])
            } else {
                (0.0, std::f64::consts::TAU, 0.0, 20.0)
            };
            let uv_of = |p: [f64; 3]| -> [f64; 2] {
                let a = (p[1].det_atan2(p[0]) - shift_rad).rem_euclid(std::f64::consts::TAU);
                [u_min + a * (u_period / std::f64::consts::TAU), v_min + (p[2] / 20.0) * v_period]
            };
            f.surface = surf;
            f.nurbs = nurbs;
            f.domain = [
                [u_min + 0.0005 * (u_period / std::f64::consts::TAU), u_min + (std::f64::consts::PI + 0.0005) * (u_period / std::f64::consts::TAU)],
                [v_min, v_min + v_period],
            ];
            for lp in &mut f.loops {
                let Loop::Edges { edges } = lp else { continue };
                for oe in edges {
                    let ed = &record.edges[oe.edge as usize];
                    let p0 = record.vertices[ed.vertices[0] as usize].point;
                    let p1 = record.vertices[ed.vertices[1] as usize].point;
                    let [t0, t1] = ed.interval;
                    oe.pcurve = Curve2::Spline { knots: vec![t0, t0, t1, t1], points: vec![uv_of(p0), uv_of(p1)] }.into();
                }
            }
        }

        let bad = Body::from_record(record).unwrap();
        assert!(crate::validation::failing_check(&bad).unwrap().failure().is_some(), "expected check failure before seam repair");
        let before_vol = measure(&bad).unwrap().volume;

        let (repaired, report) = repair(&bad, &RepairOptions { gap: 0.2, patch_holes: false, heal_first: true }).unwrap();
        let seam_rep = report.seam_healed.as_ref().expect("seam_healed report populated");
        assert!(seam_rep.moved_seams >= 1, "{seam_rep:?}");
        assert_eq!(seam_rep.failed[1], 0, "{seam_rep:?}");
        assert!(report.closed && report.modelling, "{report:?}");
        assert!(report.check.is_none(), "{:?}", report.check);
        assert!(report.largest_edge_tolerance[1] <= report.largest_edge_tolerance[0] + 1e-12);
        assert!(crate::validation::failing_check(&repaired).unwrap().passed(), "check passes after seam repair");
        assert!((measure(&repaired).unwrap().volume - before_vol).abs() < 1e-3);
    }

    #[test]
    fn post_stitch_gap_repair_merges_report_and_sews_cleanly() {
        let faces = box_faces();
        let open = open_box(&faces);
        let lid = transform(&faces[1], Vec3::new(0.0, 0.0, 0.03), Vec3::ZERO, Vec3::Z, 0.0).unwrap();
        let mut part_r = stitch(&[&open, &lid], 1e-6).unwrap().record().clone();
        // Introduce a small 3e-4 mm edge gap on the open shell (healed in step 0b) alongside
        // the 0.03 mm lid gap sewn by stitch_no_worse.
        let mut moved = false;
        for e in &mut part_r.edges {
            if let b::Curve::Line { start, end } = &mut e.curve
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
        let part = Body::from_record(part_r).unwrap();
        let (fixed, report) = repair(&part, &RepairOptions { gap: 0.2, patch_holes: false, heal_first: true }).unwrap();
        assert!(report.closed && report.modelling, "{report:?}");
        assert_eq!(report.sewn.len(), 4, "{report:?}");
        let gap_rep = report.gap_repaired.as_ref().expect("gap_repaired recorded");
        assert!(gap_rep.grown_edges >= 1, "{gap_rep:?}");
        // Only tolerance-bound tests (#59/#82 from the 0.03 mm sewn gap) may remain.
        if let Some(fail) = crate::validation::failing_check(&fixed).unwrap().into_failure() {
            assert!(
                fail.tests.iter().all(|t| t.number.is_some_and(|n| TOLERANCE_BOUND_TESTS.contains(&n))),
                "unexpected non-tolerance-bound failures: {fail:?}"
            );
        }
        assert!(fixed.history().is_some(), "repaired stitched body retains face history");
    }

    #[test]
    fn repair_heals_closed_circle_with_hair_fifth_quarter() {
        use solidcore_ops::boolean::{BooleanOp, boolean};
        use solidcore_ops::{make_cone, make_cylinder};
        use solidcore_record::brep::{Curve, Frame};

        let cyl = make_cylinder([0.0, 0.0, 0.0], 2.35, 10.0).unwrap();
        let cone = make_cone([0.0, 0.0, 10.0], 2.35, 1.0, 1.35).unwrap();
        let solid = boolean(cyl, cone, BooleanOp::Union).unwrap().unwrap();
        let want_vol = solid.volume(1e-9).unwrap();
        let (mut rec, _) = solid.to_record().unwrap();

        let (ei, frame, radius) = rec
            .edges
            .iter()
            .enumerate()
            .find_map(|(i, e)| match e.curve {
                Curve::Circle { ref frame, radius } if (radius - 2.35).abs() < 1e-6 && (frame.origin[2] - 10.0).abs() < 1e-6 => {
                    Some((i, frame.clone(), radius))
                }
                _ => None,
            })
            .expect("shared z=10 circle edge");
        let v_idx = rec.edges[ei].vertices[0] as usize;
        let vp = rec.vertices[v_idx].point;
        let d = [vp[0] - frame.origin[0], vp[1] - frame.origin[1], vp[2] - frame.origin[2]];
        let n = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        let x_rot = [-d[0] / n, -d[1] / n, -d[2] / n];
        let y_rot = [-x_rot[1], x_rot[0], 0.0];

        let pt_at = |ang: f64, w: f64| -> [f64; 4] {
            let (c, s) = (ang.det_cos(), ang.det_sin());
            let p = [
                frame.origin[0] + (radius / w) * (c * x_rot[0] + s * y_rot[0]),
                frame.origin[1] + (radius / w) * (c * x_rot[1] + s * y_rot[1]),
                frame.origin[2] + (radius / w) * (c * x_rot[2] + s * y_rot[2]),
            ];
            [w * p[0], w * p[1], w * p[2], w]
        };
        let delta_rad = 2.0e-11_f64;
        let q = std::f64::consts::FRAC_PI_2;
        let th = [
            std::f64::consts::PI + delta_rad,
            std::f64::consts::PI + q,
            2.0 * std::f64::consts::PI,
            2.0 * std::f64::consts::PI + q,
            3.0 * std::f64::consts::PI,
            3.0 * std::f64::consts::PI + delta_rad,
        ];
        let mut bad_h = vec![pt_at(th[0], 1.0)];
        for arc in th.windows(2) {
            let (a, b) = (arc[0], arc[1]);
            let mid = 0.5 * (a + b);
            let half = 0.5 * (b - a);
            bad_h.push(pt_at(mid, half.det_cos()));
            bad_h.push(pt_at(b, 1.0));
        }
        let [t0, t1] = rec.edges[ei].interval;
        let bad_knots: Vec<f64> = [0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0 - 1e-11, 1.0 - 1e-11, 1.0, 1.0, 1.0]
            .into_iter()
            .map(|u| t0 + u * (t1 - t0))
            .collect();
        rec.edges[ei].curve = Curve::Circle { frame: Frame { origin: frame.origin, x_axis: x_rot, y_axis: y_rot }, radius };
        rec.edges[ei].nurbs = Some(Curve::RationalSpline { knots: bad_knots, homogeneous: bad_h }.into());
        rec.edges[ei].tolerance = 1e-4;
        rec.vertices[v_idx].tolerance = 1e-4;

        let bad = Body::from_record(rec).unwrap();
        let pre_fail = crate::validation::failing_check(&bad).unwrap().into_failure().expect("expected check failure before repair");
        assert!(pre_fail.failures >= 3, "{pre_fail:?}");

        let (repaired, report) = repair(&bad, &RepairOptions { gap: 0.2, patch_holes: false, heal_first: true }).unwrap();
        assert!(report.closed && report.modelling, "{report:?}");
        let healed = report.healed.as_ref().expect("healed report populated");
        assert_eq!(healed.failed[1], 0, "{healed:?}");
        assert!(healed.cut_pieces >= 1, "{healed:?}");
        assert!(crate::validation::failing_check(&repaired).unwrap().passed(), "check passes after repair");
        let vol = measure(&repaired).unwrap().volume;
        assert!((vol - want_vol).abs() <= 1e-4 * want_vol, "{vol} vs {want_vol}");
    }

    /// The index of `r`'s face whose every edge lies at height `z`.
    fn face_at_height(r: &b::Brep, z: f64) -> usize {
        (0..r.faces.len())
            .find(|&f| {
                r.faces[f].loops.iter().all(|l| match l {
                    b::Loop::Edges { edges } => {
                        edges.iter().all(|u| r.edges[u.edge as usize].vertices.iter().all(|&v| (r.vertices[v as usize].point[2] - z).abs() < 1e-9))
                    }
                    b::Loop::Vertex { .. } => false,
                })
            })
            .expect("a face at that height")
    }

    /// #34348: a STEP part the import flagged for repair failed SMLib's check at face loops (test
    /// #3, bad orientation, and #4, zero area: a loop of no area fails both), and Repair Part
    /// refused it as nothing it fixes. A slit (a loop that runs along an edge and back, an edge
    /// no other face uses) encloses nothing: the repair removes it, the shape unchanged.
    #[test]
    fn a_face_loop_of_no_area_is_removed_and_the_part_passes_the_check() {
        let good = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let mut r = good.record().clone();
        let top = face_at_height(&r, 10.0);
        let b::Surface::Plane { origin, u_axis, v_axis } = r.faces[top].surface.clone() else { panic!("a box's top is a plane") };
        let uv = |p: [f64; 3]| {
            let d = [p[0] - origin[0], p[1] - origin[1], p[2] - origin[2]];
            let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
            [dot(d, u_axis) / dot(u_axis, u_axis), dot(d, v_axis) / dot(v_axis, v_axis)]
        };
        let tolerance = r.vertices[0].tolerance;
        let (a, c) = ([3.0, 5.0, 10.0], [7.0, 5.0, 10.0]);
        let first = u32::try_from(r.vertices.len()).unwrap();
        r.vertices.push(b::Vertex { point: a, tolerance });
        r.vertices.push(b::Vertex { point: c, tolerance });
        let edge = u32::try_from(r.edges.len()).unwrap();
        let slit = u32::try_from(r.faces[top].loops.len()).unwrap();
        let face = u32::try_from(top).unwrap();
        r.edges.push(b::Edge {
            curve: b::Curve::Line { start: a, end: c },
            nurbs: None,
            interval: [0.0, 1.0],
            vertices: [first, first + 1],
            tolerance: r.edges[0].tolerance,
            uses: vec![
                b::EdgeUseRef { face, r#loop: slit, position: 0, upper: false },
                b::EdgeUseRef { face, r#loop: slit, position: 1, upper: true },
            ],
        });
        let pcurve = b::Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![uv(a), uv(c)] };
        r.faces[top].loops.push(b::Loop::Edges {
            edges: vec![
                b::OrientedEdge { edge, forward: true, pcurve: pcurve.clone().into() },
                b::OrientedEdge { edge, forward: false, pcurve: pcurve.into() },
            ],
        });
        let bad = Body::from_record(r.canonical().unwrap().brep).unwrap();
        assert!(bad.smlib_refusal().is_none(), "SMLib takes the part");
        let before = crate::validation::failing_check(&bad).unwrap().into_failure().expect("the check fails the slit");
        assert!(
            before.tests.iter().all(|t| t.name.starts_with("SmTrimmingTools::Test #3") || t.name.starts_with("SmTrimmingTools::Test #4")),
            "{before}"
        );

        let (fixed, report) = repair(&bad, &RepairOptions { gap: 0.2, patch_holes: false, heal_first: true }).unwrap();
        let healed = report.loop_healed.as_ref().expect("the loop heal ran");
        assert_eq!((healed.dropped_loops, healed.reordered_faces), (1, 0), "{healed:?}");
        assert_eq!(healed.failed, [before.failures, 0], "{healed:?}");
        assert!(report.changed() && report.closed && report.modelling && report.check.is_none(), "{report:?}");
        assert_eq!((fixed.face_count(), fixed.edge_count(), fixed.vertex_count()), (6, 12, 8), "a box again");
        assert!((measure(&fixed).unwrap().volume - 1000.0).abs() < 1e-9);
        assert!(crate::validation::failing_check(&fixed).unwrap().passed());
        // Repaired, nothing is left to repair.
        let opts = RepairOptions { gap: 0.2, patch_holes: false, heal_first: true };
        assert_eq!(repair(&fixed, &opts).unwrap_err(), KernelError::Repair(RepairRefusal::NothingToRepair));
    }

    /// #34348: a vertex loop the face already had at a slit's end is not the slit's: removing
    /// the slit keeps it and its vertex, so the face is left failing the check, not emptied.
    #[test]
    fn a_slit_removed_keeps_a_vertex_loop_already_at_its_end() {
        let good = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let mut r = good.record().clone();
        let top = face_at_height(&r, 10.0);
        let b::Surface::Plane { origin, u_axis, v_axis } = r.faces[top].surface.clone() else { panic!("a box's top is a plane") };
        let uv = |p: [f64; 3]| {
            let d = [p[0] - origin[0], p[1] - origin[1], p[2] - origin[2]];
            let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
            [dot(d, u_axis) / dot(u_axis, u_axis), dot(d, v_axis) / dot(v_axis, v_axis)]
        };
        let tolerance = r.vertices[0].tolerance;
        let (a, c) = ([3.0, 5.0, 10.0], [7.0, 5.0, 10.0]);
        let first = u32::try_from(r.vertices.len()).unwrap();
        r.vertices.push(b::Vertex { point: a, tolerance });
        r.vertices.push(b::Vertex { point: c, tolerance });
        let edge = u32::try_from(r.edges.len()).unwrap();
        let slit = u32::try_from(r.faces[top].loops.len()).unwrap();
        let face = u32::try_from(top).unwrap();
        r.edges.push(b::Edge {
            curve: b::Curve::Line { start: a, end: c },
            nurbs: None,
            interval: [0.0, 1.0],
            vertices: [first, first + 1],
            tolerance: r.edges[0].tolerance,
            uses: vec![
                b::EdgeUseRef { face, r#loop: slit, position: 0, upper: false },
                b::EdgeUseRef { face, r#loop: slit, position: 1, upper: true },
            ],
        });
        let pcurve = b::Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![uv(a), uv(c)] };
        r.faces[top].loops.push(b::Loop::Edges {
            edges: vec![
                b::OrientedEdge { edge, forward: true, pcurve: pcurve.clone().into() },
                b::OrientedEdge { edge, forward: false, pcurve: pcurve.into() },
            ],
        });
        r.faces[top].loops.push(b::Loop::Vertex { vertex: first });
        let bad = Body::from_record(r.canonical().unwrap().brep).unwrap();
        let before = crate::validation::failing_check(&bad).unwrap().into_failure().expect("the check fails the slit");

        // The vertex loop is not the slit's: it stays, and the check still refuses it (a loop of no
        // area that is no slit is left as it was). Deleting it with the slit's ends passed the check.
        let left = repair(&bad, &RepairOptions { gap: 0.2, patch_holes: false, heal_first: true }).unwrap_err();
        let KernelError::Repair(RepairRefusal::LoopsLeft(after)) = left else { panic!("{left:?} {before}") };
        assert!(
            after.tests.iter().all(|t| t.name.starts_with("SmTrimmingTools::Test #3") || t.name.starts_with("SmTrimmingTools::Test #4")),
            "{after}"
        );
    }

    /// #34348: a face whose hole is listed before its outer loop fails SMLib's check (the first
    /// loop must be the outer one). The repair lists the outer loop first and changes nothing else.
    #[test]
    fn a_face_whose_outer_loop_is_not_first_has_it_put_first() {
        let block = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 10.0)).unwrap();
        let pin = crate::cylinder(Vec3::new(10.0, 10.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 12.0).unwrap();
        let plate = crate::boolean(&block, &pin, crate::BoolOp::Cut).unwrap().expect("a plate with a hole");
        let mut r = plate.record().clone();
        let top = face_at_height(&r, 10.0);
        assert_eq!(r.faces[top].loops.len(), 2, "the top has its edge and the hole");
        r.faces[top].loops.swap(0, 1);
        let face = u32::try_from(top).unwrap();
        for e in &mut r.edges {
            for u in &mut e.uses {
                if u.face == face {
                    u.r#loop = 1 - u.r#loop;
                }
            }
        }
        let want = measure(&plate).unwrap().volume;
        let bad = Body::from_record(r.canonical().unwrap().brep).unwrap();
        let before = crate::validation::failing_check(&bad).unwrap().into_failure().expect("the check fails the hole listed first");
        let (fixed, report) = repair(&bad, &RepairOptions { gap: 0.2, patch_holes: false, heal_first: true }).unwrap();
        let healed = report.loop_healed.as_ref().expect("the loop heal ran");
        assert_eq!((healed.dropped_loops, healed.reordered_faces), (0, 1), "{healed:?} {before}");
        assert!(report.check.is_none(), "{report:?}");
        assert_eq!((fixed.face_count(), fixed.edge_count()), (plate.face_count(), plate.edge_count()));
        assert!((measure(&fixed).unwrap().volume - want).abs() < 1e-9 * want);
    }
}
