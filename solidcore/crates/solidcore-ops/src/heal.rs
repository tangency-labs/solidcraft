//! Healing tolerance-scale defects of a body (an imported one, typically) that the kernel's full
//! check fails: edges shorter than their tolerance squeezed into a vertex, the edges that met
//! the removed vertex re-ended there exactly, and the sliver faces that leaves between two
//! coincident edges collapsed, and over-wide edge and vertex tolerances tightened to the gaps
//! they bound (`solidcore::heal::tolerance_defects`, where every edit is
//! decided on a certified bound and no tolerance grows).
//!
//! The recipe: the heal on a copy, then, only when it proved an edit, the full check of the body
//! and of the copy. The full check is the costliest step, and a heal that proves no edit leaves
//! nothing to compare, so the body comes back as it was without being checked. The copy is kept
//! only when no edge or vertex tolerance grew, its check fails fewer tests than the body's, and
//! it fails no kind of test (its owner's class and number) more often than the body's did; else
//! the body is given back as it was, with why. The re-check only ever refuses: each edit is
//! accepted on its own certificate, and the check guards against what the edits did not
//! foresee. It counts failures by kind, not by entity, so a new failure that
//! takes the place of one the heal removed, of the same kind, is not told apart.
//!
//! SMLib's own healer (`SmHealData`, `HealBrep`) is not used: on bodies whose edges are shorter
//! than their stated tolerance its tolerance step resets every tolerance from a model-size
//! bucket (the check then passes because the tolerances shrank, and fails on any real gap the
//! old tolerances covered), and its degenerate-edge step finds short edges against the
//! context's tolerance, not the edge's own.

use std::collections::BTreeMap;

use solidcore::heal::bad_gaps::{heal_bad_gaps, BadGapHealed, GapRefusal};
use solidcore::heal::periodic_seams::{
    heal_periodic_seams as core_heal_periodic_seams, PeriodicSeamHealed, SeamHealKind, SeamRefusal,
};
use solidcore::heal::seam_defects::{
    heal_seam_defects as kernel_heal_seam_defects, SeamDefectHealed, SeamDefectRefusal,
};
use solidcore::heal::tolerance_defects::{heal_short_edges_and_slivers, Healed, Refusal};
use solidcore::topology::brep::p3::{brep_copy_mapped, edit_brep};
use solidcore::topology::FaceId;
use solidcore::EntityRef;
use solidcore_record::brep::Brep as Record;

use crate::body::{finish, Body, Expect};
use crate::check::{CheckLevel, CheckReport};
use crate::order::Order;
use crate::session::run_on;
use crate::split::copies_of;
use crate::{Error, Result};

/// A healed body ([`heal_tolerance_defects`]).
#[derive(Debug)]
pub struct HealedBody {
    /// The healed body.
    pub body: Body,
    /// Its record, in canonical order.
    pub record: Record,
    /// For each face of [`HealedBody::record`], the index of the record face of the body as it
    /// came (in the order given) that it is: the heal only removes faces, never makes one.
    pub face_source: Vec<usize>,
}

/// What [`heal_tolerance_defects`] found and did.
#[derive(Clone, Debug, PartialEq)]
pub struct HealReport {
    /// The full check of the body as it came; `None` when the heal proved no edit (or could
    /// not run its edits), so there was nothing to compare and the body was not checked.
    pub before: Option<CheckReport>,
    /// The full check of the healed copy; `None` when no heal was tried (the body passed, or
    /// the heal changed nothing).
    pub after: Option<CheckReport>,
    /// Whether the healed copy is the result.
    pub kept: bool,
    /// Over-wide edge tolerances tightened to certified bounds.
    pub tightened_edges: usize,
    /// Over-wide vertex tolerances tightened to certified bounds.
    pub tightened_vertices: usize,
    /// Edges squeezed into a vertex.
    pub squeezed_edges: usize,
    /// Edges re-ended at a vertex a squeeze kept.
    pub re_ended_edges: usize,
    /// Sliver faces between two coincident edges collapsed.
    pub collapsed_faces: usize,
    /// Pieces of no length cut out of edge curves.
    pub cut_pieces: usize,
    /// The largest certified bound behind a squeeze or a collapse: how far the geometry each
    /// removed lay from what stands for it now, mm.
    pub largest_bound: f64,
    /// Short edges and sliver faces left as they were, each with why (no proof found).
    pub refused: Vec<String>,
    /// Why the healed copy was not kept, when it was not.
    pub why_not: Option<String>,
}

/// How many failures of each class (reporting type and number, `SmEdge::Test #7`) a check
/// reports.
fn classes(report: &CheckReport) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    for l in report.text.lines() {
        let Some((owner, rest)) = l.split_once("::Test #") else {
            continue;
        };
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        if !digits.is_empty() {
            *out.entry(format!("{owner}::Test #{digits}")).or_insert(0) += 1;
        }
    }
    out
}

fn refusal_text(r: &Refusal) -> String {
    match r {
        Refusal::Closed => "the edge is closed".into(),
        Refusal::NotEnclosed => "no enclosure of the edge's curve".into(),
        Refusal::TooLong(d) => format!(
            "the edge reaches {d:e} mm from the midpoint of its vertices, past its tolerance"
        ),
        Refusal::Parallel(_) => "another edge joins the same two vertices".into(),
        Refusal::NeighbourClosed(_) => "an edge at one of its vertices is closed there".into(),
        Refusal::NeighbourKind(_) => {
            "an edge at one of its vertices has no curve that can be re-ended".into()
        }
        Refusal::NeighbourOffFace(_, _, Some(g)) => {
            format!(
                "an edge re-ended at the new vertex lies up to {g:e} mm off its face, past half its tolerance"
            )
        }
        Refusal::NeighbourOffFace(_, _, None) => {
            "an edge re-ended at the new vertex has no certified bound to its face".into()
        }
        Refusal::NotZeroArea => {
            "the collapse's area test did not find the face of zero area".into()
        }
        Refusal::VertexOffFace(_, g) => format!(
            "the new vertex would lie {g:e} mm off a face around it, past half its tolerance"
        ),
        Refusal::NeighbourEnd(_, d) => {
            format!("an edge re-ended at the new vertex ends {d:e} mm from it")
        }
        Refusal::NotCoincident(d) => {
            format!("the sliver's two edges are up to {d:e} mm apart, past the tolerance")
        }
        Refusal::KeptOffFace(_, Some(g)) => {
            format!("the sliver's kept edge lies up to {g:e} mm off the face across it")
        }
        Refusal::KeptOffFace(_, None) => {
            "the sliver's kept edge has no certified bound to the face across it".into()
        }
        Refusal::WouldGrow => "the sliver's kept edge has the smaller tolerance".into(),
        Refusal::PieceTooLong(d) => {
            format!("cutting a piece of no length out of the edge's curve moves it {d:e} mm")
        }
        Refusal::CutOffFace(_, Some(g)) => format!(
            "the edge's curve, a piece of no length cut out, lies up to {g:e} mm off its face"
        ),
        Refusal::CutEnd(d) => format!(
            "the edge's curve, a piece of no length cut out, ends {d:e} mm from its vertex, past its tolerance"
        ),
        Refusal::CutOffFace(_, None) => {
            "the edge's curve, a piece of no length cut out, has no certified bound to its face"
                .into()
        }
        Refusal::TrimFailed { cut } => {
            if *cut {
                "remaking a trim after cutting a piece of no length out of the edge's curve failed"
                    .into()
            } else {
                "remaking a trim after the edit failed".into()
            }
        }
        Refusal::TrimWouldGrow { cut } => {
            if *cut {
                "cutting a piece of no length out of the edge's curve would grow a tolerance"
                    .into()
            } else {
                "remaking a trim after the edit would grow a tolerance".into()
            }
        }
        Refusal::CheckRegressed { cut } => {
            if *cut {
                "cutting a piece of no length out of the edge's curve would fail an additional check"
                    .into()
            } else {
                "the edit would fail an additional check".into()
            }
        }
    }
}

fn summarise(healed: &Healed, report: &mut HealReport) {
    report.tightened_edges = healed.tightened_edges;
    report.tightened_vertices = healed.tightened_vertices;
    report.squeezed_edges = healed.squeezed.len();
    report.re_ended_edges = healed.squeezed.iter().map(|s| s.re_ended.len()).sum();
    report.collapsed_faces = healed.collapsed.len();
    report.cut_pieces = healed.cut_pieces.len();
    report.largest_bound = healed
        .squeezed
        .iter()
        .map(|s| s.bound)
        .chain(healed.collapsed.iter().map(|(_, d)| *d))
        .chain(healed.cut_pieces.iter().map(|(_, d)| *d))
        .fold(0.0, f64::max);
    report.refused = healed
        .refused_edges
        .iter()
        .map(|(_, r)| format!("short edge left: {}", refusal_text(r)))
        .chain(
            healed
                .refused_faces
                .iter()
                .map(|(_, r)| format!("sliver face left: {}", refusal_text(r))),
        )
        .collect();
}

/// `body` (its record faces in `order`, as [`Body::from_record`] gives it) healed of its
/// tolerance-scale defects (module docs), or `None` (keep `body`) when nothing could be healed,
/// when it passes the full check, or when the healed copy's check is not better (fewer failed
/// tests, no kind failed more often); the report says which and why. `body` is checked only
/// when the heal proved an edit. `body` is unchanged.
///
/// # Errors
/// [`Error::Argument`] for an `order` not of `body`; [`Error::Cancelled`] when the caller's
/// token stops it; those of the check ([`Body::check`]), of the copy and of the record
/// conversion. A heal edit that fails otherwise is not an error: the body is kept, with why.
/// An error from the heal's own run on a body the full check passes is not one either: that
/// body needs no heal, and is given back as it is.
pub fn heal_tolerance_defects(
    body: &Body,
    order: &Order,
) -> Result<(Option<HealedBody>, HealReport)> {
    let mut report = HealReport {
        before: None,
        after: None,
        kept: false,
        tightened_edges: 0,
        tightened_vertices: 0,
        squeezed_edges: 0,
        re_ended_edges: 0,
        collapsed_faces: 0,
        cut_pieces: 0,
        largest_bound: 0.0,
        refused: Vec::new(),
        why_not: None,
    };
    let made = run_on("heal_tolerance_defects", &[("brep", body)], |k| {
        let (mut a, mut expect_copy, copies, tolerances) = {
            let g = body.lock();
            if order.faces.iter().any(|&f| g.face(f).is_err()) {
                return Ok(Err(Error::Argument));
            }
            let (a, map) = brep_copy_mapped(k, &g)?;
            let (expect_copy, _) = brep_copy_mapped(k, &g)?;
            let Some(copies) = copies_of(&map, &order.faces, EntityRef::Face, |e| match e {
                EntityRef::Face(f) => Some(f),
                _ => None,
            }) else {
                return Ok(Err(Error::Exception));
            };
            // every edge's and vertex's tolerance, by its copy, to show none grew
            let mut tolerances = Vec::new();
            for &e in g.edge_list() {
                if let Ok(Some(EntityRef::Edge(c))) = map.get_at(Some(EntityRef::Edge(e))) {
                    tolerances.push((EntityRef::Edge(c), g.edge(e)?.tolerance));
                }
            }
            for &v in g.vertex_list() {
                if let Ok(Some(EntityRef::Vertex(c))) = map.get_at(Some(EntityRef::Vertex(v))) {
                    tolerances.push((EntityRef::Vertex(c), g.vertex(v)?.tolerance));
                }
            }
            (a, expect_copy, copies, tolerances)
        };
        let expect = Expect::of(k, &mut expect_copy)?;
        let healed = match edit_brep(k, &mut a, |k, b, scope| {
            heal_short_edges_and_slivers(k, b, scope.env)
        }) {
            Ok(h) => h,
            // a stopped heal is the caller's stop, never "not kept"
            Err(e) if e.is_cancelled() => return Err(e),
            Err(e) => return Ok(Ok(Err(format!("the heal failed: {e}")))),
        };
        // an entity the heal removed is gone from its arena: nothing to compare
        let mut grew = 0usize;
        for (x, before) in tolerances {
            let after = match x {
                EntityRef::Edge(e) => a.edge(e).ok().map(|r| r.tolerance),
                EntityRef::Vertex(v) => a.vertex(v).ok().map(|r| r.tolerance),
                _ => None,
            };
            if after.is_some_and(|t| t > before || t.is_nan()) {
                grew += 1;
            }
        }
        if grew > 0 {
            return Ok(Ok(Err(format!("the heal would grow {grew} tolerances"))));
        }
        Ok(Ok(match finish(k, a, expect)? {
            Ok(a) => Ok((a, healed, copies)),
            Err(e) => Err(format!("the healed copy fails the result contract: {e:?}")),
        }))
    });
    // An error from the run is an error only for a body the check fails: a body it passes needs
    // no heal, and is given back as it is.
    let made = match made.and_then(|r| r) {
        Ok(made) => made,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Err(e) => {
            let before = body.check(CheckLevel::All)?;
            if !before.is_valid() {
                return Err(e);
            }
            report.before = Some(before);
            report.why_not = Some("the body passes the check".into());
            return Ok((None, report));
        }
    };
    let (healed_brep, healed, copies) = match made {
        Ok(made) => made,
        Err(why) => {
            report.why_not = Some(why);
            return Ok((None, report));
        }
    };
    summarise(&healed, &mut report);
    if healed.tightened_edges == 0
        && healed.squeezed.is_empty()
        && healed.collapsed.is_empty()
        && healed.cut_pieces.is_empty()
    {
        report.why_not = Some("nothing the heal takes could be proved".into());
        return Ok((None, report));
    }
    // An edit was proved: the body's check decides whether the healed copy is better.
    let before = body.check(CheckLevel::All)?;
    report.before = Some(before.clone());
    if before.is_valid() {
        report.why_not = Some("the body passes the check".into());
        return Ok((None, report));
    }
    let candidate = Body::new(healed_brep);
    let after = candidate.check(CheckLevel::All)?;
    let was = classes(&before);
    let new: Vec<String> = classes(&after)
        .into_iter()
        .filter(|(class, n)| *n > was.get(class).copied().unwrap_or(0))
        .map(|(class, _)| class)
        .collect();
    report.after = Some(after.clone());
    if !new.is_empty() {
        report.why_not = Some(format!(
            "the healed body fails more tests of a kind than the body: {}",
            new.join(", ")
        ));
        return Ok((None, report));
    }
    if after.failures >= before.failures {
        report.why_not = Some(format!(
            "the healed body fails {} tests, the body {}",
            after.failures, before.failures
        ));
        return Ok((None, report));
    }
    // each face of the healed record by the record face of `body` it was
    let (record, healed_order) = candidate.to_record()?;
    let face_source = healed_order
        .faces
        .iter()
        .map(|f| copies.iter().position(|c| c == f))
        .collect::<Option<Vec<usize>>>()
        .ok_or(Error::Exception)?;
    report.kept = true;
    Ok((
        Some(HealedBody {
            body: candidate,
            record,
            face_source,
        }),
        report,
    ))
}

/// What [`repair_bad_gaps`] found and did.
#[derive(Clone, Debug, PartialEq)]
pub struct GapRepairReport {
    /// The full check of the body as it came; `None` when the repair changed nothing (or could
    /// not run).
    pub before: Option<CheckReport>,
    /// The full check of the repaired copy, or `None` if no repair was tried or checked.
    ///
    /// This can still be `Some` when `kept` is `false` (a candidate repair ran and was checked,
    /// then rejected). Check `kept` to know whether the body was replaced.
    pub after: Option<CheckReport>,
    /// Whether the repaired copy is the result.
    pub kept: bool,
    /// Vertices re-centered onto their incident curve ends.
    pub moved_vertices: usize,
    /// Edges whose tolerances were grown to a certified edge-to-face gap bound.
    pub grown_edges: usize,
    /// Vertices whose tolerances were grown to cover certified vertex gaps or incident edge
    /// tolerances.
    pub grown_vertices: usize,
    /// Largest certified gap covered (mm).
    pub largest_gap: f64,
    /// Largest entity zone tolerance set (mm).
    pub largest_tolerance: f64,
    /// Edges and vertices that failed `Bad Gap` but could not be repaired safely, each with why.
    pub refused: Vec<String>,
    /// Why the repaired copy was not kept, when it was not.
    pub why_not: Option<String>,
}

fn gap_refusal_text(r: &GapRefusal) -> String {
    match r {
        GapRefusal::ExceedsMaxGap { gap, max_gap } => {
            format!("gap {gap:e} mm exceeds repair limit {max_gap:e} mm")
        }
        GapRefusal::NotCertifiedWithinMaxGap { max_gap } => {
            format!("gap could not be certified within repair limit {max_gap:e} mm")
        }
        GapRefusal::ExceedsRatioLimit { needed, limit } => {
            format!("needed tolerance {needed:e} mm reaches ratio limit {limit:e} mm")
        }
        GapRefusal::ExceedsMaxZone { needed, limit } => {
            format!("needed tolerance {needed:e} mm exceeds max {limit:e} mm")
        }
        GapRefusal::ExceedsEdgeLength {
            needed,
            edge_length,
        } => {
            format!(
                "needed tolerance {needed:e} mm is not less than edge length {edge_length:e} mm"
            )
        }
        GapRefusal::TubeReachesOtherTopology => {
            "grown edge tolerance tube may reach non-incident topology".into()
        }
        GapRefusal::BallReachesOtherTopology => {
            "grown vertex tolerance ball may reach non-incident topology".into()
        }
        GapRefusal::UncertifiedCurve => "curve has no certified enclosure".into(),
        GapRefusal::UncertifiedSurface => "surface or gap has no certified enclosure".into(),
        GapRefusal::MissingGeometry => "missing geometry or invalid interval".into(),
    }
}

fn summarise_bad_gaps(healed: &BadGapHealed, report: &mut GapRepairReport) {
    report.moved_vertices = healed.moved_vertices.len();
    report.grown_edges = healed.grown_edges.len();
    report.grown_vertices = healed.grown_vertices.len();
    report.largest_gap = healed
        .grown_edges
        .iter()
        .map(|e| e.certified_gap)
        .chain(healed.grown_vertices.iter().map(|v| v.certified_gap))
        .fold(0.0, f64::max);
    report.largest_tolerance = healed
        .grown_edges
        .iter()
        .map(|e| e.new_tolerance)
        .chain(healed.grown_vertices.iter().map(|v| v.new_tolerance))
        .fold(0.0, f64::max);
    report.refused = healed
        .refused_edges
        .iter()
        .map(|(_, r)| format!("edge left: {}", gap_refusal_text(r)))
        .chain(
            healed
                .refused_vertices
                .iter()
                .map(|(_, r)| format!("vertex left: {}", gap_refusal_text(r))),
        )
        .collect();
}

/// Repairs `SmBrep::Test #0–#4 Bad Gap` defects on `body` (its record faces in `order`) up to
/// `max_gap`, using certified bounds and clearance proofs (`solidcore::heal::bad_gaps`). Returns
/// `None` (keep `body`) when nothing changed, when `body` already passes the full check, or when
/// the repaired copy is not strictly better with zero regressed test classes.
///
/// # Errors
/// [`Error::Argument`] for non-positive/non-finite `max_gap` or an `order` not of `body`;
/// [`Error::Cancelled`] when stopped; those of [`Body::check`], copy, or record conversion.
pub fn repair_bad_gaps(
    body: &Body,
    order: &Order,
    max_gap: f64,
) -> Result<(Option<HealedBody>, GapRepairReport)> {
    let mut report = GapRepairReport {
        before: None,
        after: None,
        kept: false,
        moved_vertices: 0,
        grown_edges: 0,
        grown_vertices: 0,
        largest_gap: 0.0,
        largest_tolerance: 0.0,
        refused: Vec::new(),
        why_not: None,
    };
    if !(max_gap.is_finite() && max_gap > 0.0) {
        return Err(Error::Argument);
    }
    {
        let g = body.lock();
        let unique: std::collections::BTreeSet<_> = order.faces.iter().copied().collect();
        if unique.len() != order.faces.len()
            || order.faces.len() != g.face_list().len()
            || order.faces.iter().any(|&f| g.face(f).is_err())
        {
            return Err(Error::Argument);
        }
    }
    let made = run_on("repair_bad_gaps", &[("brep", body)], |k| {
        let (mut a, mut expect_copy, copies) = {
            let g = body.lock();
            let (a, map) = brep_copy_mapped(k, &g)?;
            let (expect_copy, _) = brep_copy_mapped(k, &g)?;
            let Some(copies) = copies_of(&map, &order.faces, EntityRef::Face, |e| match e {
                EntityRef::Face(f) => Some(f),
                _ => None,
            }) else {
                return Ok(Err(Error::Exception));
            };
            (a, expect_copy, copies)
        };
        let expect = Expect::of(k, &mut expect_copy)?;
        let healed = match edit_brep(k, &mut a, |k, b, _| heal_bad_gaps(k, b, max_gap)) {
            Ok(h) => h,
            Err(e) if e.is_cancelled() => return Err(e),
            Err(e) => return Ok(Ok(Err(format!("the gap repair failed: {e}")))),
        };
        Ok(Ok(match finish(k, a, expect)? {
            Ok(a) => Ok((a, healed, copies)),
            Err(e) => Err(format!(
                "the repaired copy fails the result contract: {e:?}"
            )),
        }))
    });
    let made = match made.and_then(|r| r) {
        Ok(made) => made,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Err(e) => {
            let before = body.check(CheckLevel::All)?;
            if !before.is_valid() {
                return Err(e);
            }
            report.before = Some(before);
            report.why_not = Some("the body passes the check".into());
            return Ok((None, report));
        }
    };
    let (healed_brep, healed, copies) = match made {
        Ok(made) => made,
        Err(why) => {
            report.why_not = Some(why);
            return Ok((None, report));
        }
    };
    summarise_bad_gaps(&healed, &mut report);
    if healed.moved_vertices.is_empty()
        && healed.grown_edges.is_empty()
        && healed.grown_vertices.is_empty()
    {
        report.why_not = Some("no bad gap could be repaired".into());
        return Ok((None, report));
    }
    let before = body.check(CheckLevel::All)?;
    report.before = Some(before.clone());
    if before.is_valid() {
        report.why_not = Some("the body passes the check".into());
        return Ok((None, report));
    }
    let candidate = Body::new(healed_brep);
    let after = candidate.check(CheckLevel::All)?;
    report.after = Some(after.clone());
    let was = classes(&before);
    let new: Vec<String> = classes(&after)
        .into_iter()
        .filter(|(class, n)| *n > was.get(class).copied().unwrap_or(0))
        .map(|(class, _)| class)
        .collect();
    if !new.is_empty() {
        report.why_not = Some(format!(
            "the repaired body fails more tests of a kind than the body: {}",
            new.join(", ")
        ));
        return Ok((None, report));
    }
    if after.failures >= before.failures {
        report.why_not = Some(format!(
            "the repaired body fails {} tests, the body {}",
            after.failures, before.failures
        ));
        return Ok((None, report));
    }
    let (record, healed_order) = candidate.to_record()?;
    let face_source = healed_order
        .faces
        .iter()
        .map(|f| copies.iter().position(|c| c == f))
        .collect::<Option<Vec<usize>>>()
        .ok_or(Error::Exception)?;
    report.kept = true;
    Ok((
        Some(HealedBody {
            body: candidate,
            record,
            face_source,
        }),
        report,
    ))
}

/// What [`heal_periodic_seams`] found and did.
#[derive(Clone, Debug, PartialEq)]
pub struct PeriodicSeamReport {
    /// The full check of the body as it came; `None` when no edit was proved.
    pub before: Option<CheckReport>,
    /// The full check of the healed copy; `None` when no edit was kept.
    pub after: Option<CheckReport>,
    /// Whether the healed copy is the result.
    pub kept: bool,
    /// Periodic faces whose seam was rotated or reseamed clear of non-seam boundaries.
    pub moved_seams: usize,
    /// Partial analytic faces rebuilt on an open NURBS form with no seam.
    pub opened_analytics: usize,
    /// Periodic faces split cleanly at a new or relocated seam edge.
    pub split_seams: usize,
    /// Faces with periodic seam defects left as they were, each with why.
    pub refused: Vec<String>,
    /// Why the healed copy was not kept, when it was not.
    pub why_not: Option<String>,
}

fn seam_refusal_text(r: &SeamRefusal) -> String {
    match r {
        SeamRefusal::UnsupportedSurface => "the face surface kind cannot be reframed".into(),
        SeamRefusal::NoClearPlacement => {
            "no seam placement cleared boundary edges and vertices".into()
        }
        SeamRefusal::ValidationFailed(why) => why.clone(),
    }
}

fn summarise_periodic_seams(healed: &PeriodicSeamHealed, report: &mut PeriodicSeamReport) {
    for h in &healed.healed_faces {
        match h.kind {
            SeamHealKind::MovedSeam => report.moved_seams += 1,
            SeamHealKind::OpenedAnalytic => report.opened_analytics += 1,
            SeamHealKind::SplitAtSeam => report.split_seams += 1,
        }
    }
    report.refused = healed
        .refused_faces
        .iter()
        .map(|(_, r)| format!("face left: {}", seam_refusal_text(r)))
        .collect();
}

/// Repairs periodic-surface seam defects (`SmFace::Test #36` near-miss, `#29` crossed, `#31`
/// missing, and `SmVertexuse::Test #5`) on `body` (its record faces in `order`) without raising
/// any vertex, edge, or face tolerance.
///
/// Returns `None` when nothing changed, when `body` already passes the full check, or when the
/// repaired copy fails to reduce defects cleanly without regressed test classes.
///
/// # Errors
///
/// [`Error::Argument`] for an `order` not matching `body`; [`Error::Cancelled`] when stopped;
/// those of [`Body::check`], copy, or record conversion.
pub fn heal_periodic_seams(
    body: &Body,
    order: &Order,
) -> Result<(Option<HealedBody>, PeriodicSeamReport)> {
    let mut report = PeriodicSeamReport {
        before: None,
        after: None,
        kept: false,
        moved_seams: 0,
        opened_analytics: 0,
        split_seams: 0,
        refused: Vec::new(),
        why_not: None,
    };
    {
        let g = body.lock();
        let unique: std::collections::BTreeSet<_> = order.faces.iter().copied().collect();
        if unique.len() != order.faces.len()
            || order.faces.len() != g.face_list().len()
            || order.faces.iter().any(|&f| g.face(f).is_err())
        {
            return Err(Error::Argument);
        }
    }
    let made = run_on("heal_periodic_seams", &[("brep", body)], |k| {
        let (mut a, mut expect_copy, copies, tolerances, max_existing) = {
            let g = body.lock();
            let (a, map) = brep_copy_mapped(k, &g)?;
            let (expect_copy, _) = brep_copy_mapped(k, &g)?;
            let Some(copies) = copies_of(&map, &order.faces, EntityRef::Face, |e| match e {
                EntityRef::Face(f) => Some(f),
                _ => None,
            }) else {
                return Ok(Err(Error::Exception));
            };
            let mut tolerances = Vec::new();
            let mut max_existing = g.tolerance();
            for &f in g.face_list() {
                let t = g.face(f)?.tolerance;
                max_existing = max_existing.max(t);
                if let Ok(Some(EntityRef::Face(c))) = map.get_at(Some(EntityRef::Face(f))) {
                    tolerances.push((EntityRef::Face(c), t));
                }
            }
            for &e in g.edge_list() {
                let t = g.edge(e)?.tolerance;
                max_existing = max_existing.max(t);
                if let Ok(Some(EntityRef::Edge(c))) = map.get_at(Some(EntityRef::Edge(e))) {
                    tolerances.push((EntityRef::Edge(c), t));
                }
            }
            for &v in g.vertex_list() {
                let t = g.vertex(v)?.tolerance;
                max_existing = max_existing.max(t);
                if let Ok(Some(EntityRef::Vertex(c))) = map.get_at(Some(EntityRef::Vertex(v))) {
                    tolerances.push((EntityRef::Vertex(c), t));
                }
            }
            (a, expect_copy, copies, tolerances, max_existing)
        };
        let expect = Expect::of(k, &mut expect_copy)?;
        let healed = match core_heal_periodic_seams(k, &mut a) {
            Ok(h) => h,
            Err(e) if e.is_cancelled() => return Err(e),
            Err(e) => return Ok(Ok(Err(format!("the seam heal failed: {e}")))),
        };
        let mut grew = 0usize;
        let mut seen_faces = std::collections::BTreeSet::new();
        let mut seen_edges = std::collections::BTreeSet::new();
        let mut seen_vertices = std::collections::BTreeSet::new();
        for (x, before) in tolerances {
            let after = match x {
                EntityRef::Face(f) => {
                    seen_faces.insert(f);
                    a.face(f).ok().map(|r| r.tolerance)
                }
                EntityRef::Edge(e) => {
                    seen_edges.insert(e);
                    a.edge(e).ok().map(|r| r.tolerance)
                }
                EntityRef::Vertex(v) => {
                    seen_vertices.insert(v);
                    a.vertex(v).ok().map(|r| r.tolerance)
                }
                _ => None,
            };
            if after.is_some_and(|t| t > before || t.is_nan()) {
                grew += 1;
            }
        }
        for &f in a.face_list() {
            if !seen_faces.contains(&f)
                && a.face(f)
                    .is_ok_and(|r| r.tolerance > max_existing || r.tolerance.is_nan())
            {
                grew += 1;
            }
        }
        for &e in a.edge_list() {
            if !seen_edges.contains(&e)
                && a.edge(e)
                    .is_ok_and(|r| r.tolerance > max_existing || r.tolerance.is_nan())
            {
                grew += 1;
            }
        }
        for &v in a.vertex_list() {
            if !seen_vertices.contains(&v)
                && a.vertex(v)
                    .is_ok_and(|r| r.tolerance > max_existing || r.tolerance.is_nan())
            {
                grew += 1;
            }
        }
        if grew > 0 {
            return Ok(Ok(Err(format!(
                "the seam heal would grow {grew} tolerances"
            ))));
        }
        Ok(Ok(match finish(k, a, expect)? {
            Ok(a) => Ok((a, healed, copies)),
            Err(e) => Err(format!("the healed copy fails the result contract: {e:?}")),
        }))
    });
    let made = match made.and_then(|r| r) {
        Ok(made) => made,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Err(e) => {
            let before = body.check(CheckLevel::All)?;
            if !before.is_valid() {
                return Err(e);
            }
            report.before = Some(before);
            report.why_not = Some("the body passes the check".into());
            return Ok((None, report));
        }
    };
    let (healed_brep, healed, copies) = match made {
        Ok(made) => made,
        Err(why) => {
            report.why_not = Some(why);
            return Ok((None, report));
        }
    };
    summarise_periodic_seams(&healed, &mut report);
    if healed.healed_faces.is_empty() {
        report.why_not = Some("no periodic seam defect could be repaired".into());
        return Ok((None, report));
    }
    let before = body.check(CheckLevel::All)?;
    report.before = Some(before.clone());
    if before.is_valid() {
        report.why_not = Some("the body passes the check".into());
        return Ok((None, report));
    }
    let candidate = Body::new(healed_brep);
    let after = candidate.check(CheckLevel::All)?;
    report.after = Some(after.clone());
    let was = classes(&before);
    let new: Vec<String> = classes(&after)
        .into_iter()
        .filter(|(class, n)| *n > was.get(class).copied().unwrap_or(0))
        .map(|(class, _)| class)
        .collect();
    if !new.is_empty() {
        report.why_not = Some(format!(
            "the healed body fails more tests of a kind than the body: {}",
            new.join(", ")
        ));
        return Ok((None, report));
    }
    if after.failures >= before.failures {
        report.why_not = Some(format!(
            "the healed body fails {} tests, the body {}",
            after.failures, before.failures
        ));
        return Ok((None, report));
    }
    let parent_of: BTreeMap<_, _> = healed.created_faces.iter().copied().collect();
    let source_index = |mut f| -> Option<usize> {
        let mut hops = 0usize;
        while let Some(&parent) = parent_of.get(&f) {
            f = parent;
            hops += 1;
            if hops > healed.created_faces.len() {
                return None;
            }
        }
        copies.iter().position(|c| *c == f)
    };
    let (record, healed_order) = candidate.to_record()?;
    let face_source = healed_order
        .faces
        .iter()
        .map(|&f| source_index(f))
        .collect::<Option<Vec<usize>>>()
        .ok_or(Error::Exception)?;
    report.kept = true;
    Ok((
        Some(HealedBody {
            body: candidate,
            record,
            face_source,
        }),
        report,
    ))
}

/// What [`heal_seam_defects`] found and did.
#[derive(Clone, Debug, PartialEq)]
pub struct SeamHealReport {
    /// The full check of the body as it came; `None` when nothing changed or healing failed.
    pub before: Option<CheckReport>,
    /// The full check of the healed copy, or `None` when no edit was tried.
    pub after: Option<CheckReport>,
    /// Whether the healed copy was kept.
    pub kept: bool,
    /// Multi-turn wound faces whose unused domain end was extended off coincidence.
    pub extended_wound_faces: usize,
    /// Periodic faces whose seam was rotated into an uncovered boundary gap.
    pub rotated_faces: usize,
    /// Full-period or blocked faces split cleanly along a seam.
    pub split_faces: usize,
    /// Why each untouched problematic face could not be cleanly repaired.
    pub refused: Vec<String>,
    /// Why the healed copy was not kept when `kept` is false.
    pub why_not: Option<String>,
}

fn seam_defect_refusal_text(r: &SeamDefectRefusal) -> String {
    match r {
        SeamDefectRefusal::UnsupportedSurface => "surface kind not supported".into(),
        SeamDefectRefusal::NoCleanFix => "no clear seam placement or split fixed the defect".into(),
        SeamDefectRefusal::ValidationFailed(why) => format!("validation failed: {why}"),
    }
}

fn summarise_seams(healed: &SeamDefectHealed, report: &mut SeamHealReport) {
    report.extended_wound_faces = healed.extended_wound_faces.len();
    report.rotated_faces = healed.rotated_faces.len();
    report.split_faces = healed.split_faces.len();
    report.refused = healed
        .refused_faces
        .iter()
        .map(|(_, r)| format!("face left: {}", seam_defect_refusal_text(r)))
        .collect();
}

/// Heals periodic seam crossings (`SmFace::Test #29`), missing seam edges (`SmFace::Test #31`,
/// `SmVertexuse::Test #5`), near-miss seams (`SmFace::Test #36`), and coincident multi-turn
/// wound boundaries (`SmSurface::Test #6`) on `body` (its faces in `order`) without raising
/// tolerances. Keeps the result only when the full check fails fewer tests than `body` and no
/// test class regresses.
///
/// # Errors
/// [`Error::Argument`] when `order` is not of `body`; [`Error::Cancelled`] when stopped;
/// those of [`Body::check`], copy, or record conversion.
pub fn heal_seam_defects(
    body: &Body,
    order: &Order,
) -> Result<(Option<HealedBody>, SeamHealReport)> {
    let mut report = SeamHealReport {
        before: None,
        after: None,
        kept: false,
        extended_wound_faces: 0,
        rotated_faces: 0,
        split_faces: 0,
        refused: Vec::new(),
        why_not: None,
    };
    let made = run_on("heal_seam_defects", &[("brep", body)], |k| {
        let (mut a, copies, tolerances) = {
            let g = body.lock();
            if order.faces.iter().any(|&f| g.face(f).is_err()) {
                return Ok(Err(Error::Argument));
            }
            let (a, map) = brep_copy_mapped(k, &g)?;
            let Some(copies) = copies_of(&map, &order.faces, EntityRef::Face, |e| match e {
                EntityRef::Face(f) => Some(f),
                _ => None,
            }) else {
                return Ok(Err(Error::Exception));
            };
            let mut tolerances = Vec::new();
            for &f in g.face_list() {
                if let Ok(Some(EntityRef::Face(c))) = map.get_at(Some(EntityRef::Face(f))) {
                    tolerances.push((EntityRef::Face(c), g.face(f)?.tolerance));
                }
            }
            for &e in g.edge_list() {
                if let Ok(Some(EntityRef::Edge(c))) = map.get_at(Some(EntityRef::Edge(e))) {
                    tolerances.push((EntityRef::Edge(c), g.edge(e)?.tolerance));
                }
            }
            for &v in g.vertex_list() {
                if let Ok(Some(EntityRef::Vertex(c))) = map.get_at(Some(EntityRef::Vertex(v))) {
                    tolerances.push((EntityRef::Vertex(c), g.vertex(v)?.tolerance));
                }
            }
            (a, copies, tolerances)
        };
        let expect = Expect::of(k, &mut a)?;
        let healed = match kernel_heal_seam_defects(k, &mut a) {
            Ok(h) => h,
            Err(e) if e.is_cancelled() => return Err(e),
            Err(e) => return Ok(Ok(Err(format!("the seam heal failed: {e}")))),
        };
        let mut grew = 0usize;
        for (x, before) in tolerances {
            let after = match x {
                EntityRef::Face(f) => a.face(f).ok().map(|r| r.tolerance),
                EntityRef::Edge(e) => a.edge(e).ok().map(|r| r.tolerance),
                EntityRef::Vertex(v) => a.vertex(v).ok().map(|r| r.tolerance),
                _ => None,
            };
            if after.is_some_and(|t| t > before || t.is_nan()) {
                grew += 1;
            }
        }
        if grew > 0 {
            return Ok(Ok(Err(format!(
                "the seam heal would grow {grew} tolerances"
            ))));
        }
        Ok(Ok(match finish(k, a, expect)? {
            Ok(a) => Ok((a, healed, copies)),
            Err(e) => Err(format!("the healed copy fails the result contract: {e:?}")),
        }))
    });
    let made = match made.and_then(|r| r) {
        Ok(made) => made,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Err(e) => {
            let before = body.check(CheckLevel::All)?;
            if !before.is_valid() {
                return Err(e);
            }
            report.before = Some(before);
            report.why_not = Some("the body passes the check".into());
            return Ok((None, report));
        }
    };
    let (healed_brep, healed, copies) = match made {
        Ok(made) => made,
        Err(why) => {
            report.why_not = Some(why);
            return Ok((None, report));
        }
    };
    summarise_seams(&healed, &mut report);
    if !healed.any_changed() {
        report.why_not = Some("nothing the seam heal targets needed or accepted a fix".into());
        return Ok((None, report));
    }
    let before = body.check(CheckLevel::All)?;
    report.before = Some(before.clone());
    if before.is_valid() {
        report.why_not = Some("the body passes the check".into());
        return Ok((None, report));
    }
    let candidate = Body::new(healed_brep);
    let after = candidate.check(CheckLevel::All)?;
    report.after = Some(after.clone());
    let was = classes(&before);
    let new: Vec<String> = classes(&after)
        .into_iter()
        .filter(|(class, n)| *n > was.get(class).copied().unwrap_or(0))
        .map(|(class, _)| class)
        .collect();
    if !new.is_empty() {
        report.why_not = Some(format!(
            "the healed body fails more tests of a kind than the body: {}",
            new.join(", ")
        ));
        return Ok((None, report));
    }
    if after.failures >= before.failures {
        report.why_not = Some(format!(
            "the healed body fails {} tests, the body {}",
            after.failures, before.failures
        ));
        return Ok((None, report));
    }
    let (record, healed_order) = candidate.to_record()?;
    let mut parent_of: BTreeMap<FaceId, usize> = copies
        .iter()
        .enumerate()
        .map(|(idx, &f)| (f, idx))
        .collect();
    for &(nf, parent) in &healed.created_faces {
        if let Some(&src) = parent_of.get(&parent) {
            parent_of.insert(nf, src);
        }
    }
    let face_source = healed_order
        .faces
        .iter()
        .map(|f| parent_of.get(f).copied())
        .collect::<Option<Vec<usize>>>()
        .ok_or(Error::Exception)?;
    report.kept = true;
    Ok((
        Some(HealedBody {
            body: candidate,
            record,
            face_source,
        }),
        report,
    ))
}

#[cfg(test)]
#[allow(clippy::disallowed_methods)]
mod tests {
    use super::heal_tolerance_defects;
    use crate::{Body, Order};
    use solidcore::geom::axis2_placement::Axis2Placement;
    use solidcore::primitive::api_primitives::create_box;
    use solidcore::topology::edgeuse::p1 as eu1;
    use solidcore::{Kernel, Point3, Vec3};

    #[test]
    fn missing_trim_on_unrelated_edge_does_not_reject_heal_as_grown_tolerance() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let e0 = b.edge_list()[0];
        let eu0 = b.edge(e0).unwrap().edgeuses[0];
        eu1::delete_uv_trim_curve(&mut b, eu0).unwrap();
        let shift = Axis2Placement::new(
            Point3::new(2.0e-5, 2.0e-5, 2.0e-5),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        b.edge_mut(e0)
            .unwrap()
            .curve
            .as_mut()
            .unwrap()
            .transform(&k, &shift, None)
            .unwrap();
        b.edge_mut(e0).unwrap().tolerance = 1e-6;
        let order = Order {
            faces: b.face_list().to_vec(),
            edges: b.edge_list().to_vec(),
            vertices: b.vertex_list().to_vec(),
            split_edges: 0,
        };
        let body = Body::new(b);
        let (healed, report) = heal_tolerance_defects(&body, &order).unwrap();
        assert!(healed.is_none());
        assert_eq!(
            report.why_not.as_deref(),
            Some("nothing the heal takes could be proved")
        );
    }
}
