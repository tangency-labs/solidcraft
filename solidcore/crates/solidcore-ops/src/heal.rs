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
use solidcore::heal::curve_cusps::{
    has_any_curve_cusp, heal_curve_cusps as kernel_heal_curve_cusps, CurveCuspHealed, CuspRefusal,
};
use solidcore::heal::periodic_seams::{
    heal_periodic_seams as core_heal_periodic_seams, PeriodicSeamHealed, SeamHealKind, SeamRefusal,
};
use solidcore::heal::tolerance_defects::{heal_short_edges_and_slivers, Healed, Refusal};
use solidcore::topology::brep::p3::{brep_copy_mapped, edit_brep};
use solidcore::topology::Brep;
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
    /// Consecutive coincident edge hairpins folded.
    pub folded_hairpins: usize,
    /// Valid-length edges whose degenerate UV trims were rebuilt.
    pub rebuilt_trims: usize,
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

/// Whether the heal took nothing: no edge tightened, squeezed or cut, no face collapsed. Nothing
/// is then given back.
fn nothing_healed(healed: &Healed) -> bool {
    !healed.any_edit()
}

fn summarise(healed: &Healed, report: &mut HealReport) {
    report.tightened_edges = healed.tightened_edges;
    report.tightened_vertices = healed.tightened_vertices;
    report.squeezed_edges = healed.squeezed.len();
    report.re_ended_edges = healed.squeezed.iter().map(|s| s.re_ended.len()).sum();
    report.collapsed_faces = healed.collapsed.len();
    // (a pinched sliver vertex is merged only as part of a partial fold, counted there)
    report.folded_hairpins = healed.folded_hairpins.len() + healed.partial_folded_hairpins;
    report.rebuilt_trims = healed.rebuilt_trims.len() + healed.partial_rebuilt_trims;
    report.cut_pieces = healed.cut_pieces.len();
    report.largest_bound = healed
        .squeezed
        .iter()
        .map(|s| s.bound)
        .chain(healed.collapsed.iter().map(|(_, d)| *d))
        .chain(healed.folded_hairpins.iter().map(|(_, d)| *d))
        .chain(healed.cut_pieces.iter().map(|(_, d)| *d))
        .chain(std::iter::once(healed.largest_partial_bound))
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

fn count_grown_tolerances(
    b: &Brep,
    tolerances: &[(EntityRef, f64)],
    max_orig_tol: Option<f64>,
) -> usize {
    let mut grew = 0usize;
    for &(x, before) in tolerances {
        let after = match x {
            EntityRef::Edge(e) => b.edge(e).ok().map(|r| r.tolerance),
            EntityRef::Vertex(v) => b.vertex(v).ok().map(|r| r.tolerance),
            _ => None,
        };
        if after.is_some_and(|t| t > before || t.is_nan()) {
            grew += 1;
        }
    }
    if let Some(max_orig) = max_orig_tol {
        for &e in b.edge_list() {
            if b.edge(e)
                .is_ok_and(|r| r.tolerance > max_orig || r.tolerance.is_nan())
            {
                grew += 1;
            }
        }
        for &v in b.vertex_list() {
            if b.vertex(v)
                .is_ok_and(|r| r.tolerance > max_orig || r.tolerance.is_nan())
            {
                grew += 1;
            }
        }
    }
    grew
}

/// Whether `order` names each of `body`'s faces once, in any order: the record order of `body`
/// a heal takes, checked before the heal runs, so a heal on a body the check passes does not
/// take an argument error for its own.
fn is_face_order_of(body: &Body, order: &Order) -> bool {
    let g = body.lock();
    let unique: std::collections::BTreeSet<_> = order.faces.iter().copied().collect();
    unique.len() == order.faces.len()
        && order.faces.len() == g.face_list().len()
        && order.faces.iter().all(|&f| g.face(f).is_ok())
}

/// A healed candidate already converted to its canonical [`Record`] with its transient
/// `solidcore-ops` [`Body`] dropped, ready for the caller to release input kernel forms and
/// run the single authoritative check on the canonical imported body.
pub struct PreparedHeal {
    /// The healed body's canonical schema 4 record.
    pub record: Record,
    /// For each face of `record`, the index of the input face it came from.
    pub face_source: Vec<usize>,
}

/// `body` (its record faces in `order`, as [`Body::from_record`] gives it) healed of its
/// tolerance-scale defects (module docs), or `None` (keep `body`) when nothing could be healed,
/// when it passes the full check, or when the healed copy's check is not better (fewer failed
/// tests, no kind failed more often); the report says which and why. `body` is checked only
/// when the heal made an edit, and before either proof (its copy's, the healed copy's): a body
/// the check passes is given back without them. `body` is unchanged.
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
        folded_hairpins: 0,
        rebuilt_trims: 0,
        cut_pieces: 0,
        largest_bound: 0.0,
        refused: Vec::new(),
        why_not: None,
    };
    if !is_face_order_of(body, order) {
        return Err(Error::Argument);
    }
    let made = run_on("heal_tolerance_defects", &[("brep", body)], |k| {
        let (mut a, copies, tolerances, proof, seen) = {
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
            (a, copies, tolerances, g.proof(), g.edits())
        };
        let healed = match edit_brep(k, &mut a, |k, b, scope| {
            heal_short_edges_and_slivers(k, b, scope.env)
        }) {
            Ok(h) => h,
            Err(e) if e.is_cancelled() => return Err(e),
            Err(e) => return Ok(Ok(Err(format!("the heal failed: {e}")))),
        };
        Ok(Ok(Ok((a, proof, healed, copies, tolerances, seen))))
    });
    let made = match made.and_then(|r| r) {
        Ok(made) => made,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
            return Err(e)
        }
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
    let (a, proof, healed, copies, tolerances, seen) = match made {
        Ok(made) => made,
        Err(why) => {
            report.why_not = Some(why);
            return Ok((None, report));
        }
    };
    summarise(&healed, &mut report);
    if nothing_healed(&healed) {
        report.why_not = Some("nothing the heal takes could be proved".into());
        return Ok((None, report));
    }
    let before = body.check(CheckLevel::All)?;
    report.before = Some(before.clone());
    if before.is_valid() {
        report.why_not = Some("the body passes the check".into());
        return Ok((None, report));
    }
    let finished = run_on("heal_tolerance_defects", &[("brep", body)], |k| {
        let expect = Expect::of_readonly_unless_held(k, body, Some(&proof), seen)?;
        let Some(expect) = expect else {
            return Ok(Err(Error::ChangedMeanwhile));
        };
        Ok(Ok(match finish(k, a, expect)? {
            Ok(a) => Ok(a),
            Err(e) => Err(format!("the healed copy fails the result contract: {e:?}")),
        }))
    });
    let healed_brep = match finished.and_then(|r| r)? {
        Ok(a) => a,
        Err(why) => {
            report.why_not = Some(why);
            return Ok((None, report));
        }
    };
    {
        let grew = count_grown_tolerances(&healed_brep, &tolerances, None);
        if grew > 0 {
            report.why_not = Some(format!("the heal would grow {grew} tolerances"));
            return Ok((None, report));
        }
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
    let (record, healed_order) = candidate.to_record()?;
    let rec_grew = {
        let g = candidate.lock();
        count_grown_tolerances(&g, &tolerances, None)
    };
    if rec_grew > 0 {
        report.why_not = Some(format!("the heal would grow {rec_grew} tolerances"));
        return Ok((None, report));
    }
    let copy_index: std::collections::HashMap<_, _> =
        copies.iter().enumerate().map(|(i, &c)| (c, i)).collect();
    let face_source = healed_order
        .faces
        .iter()
        .map(|f| copy_index.get(f).copied())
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

/// Runs [`heal_tolerance_defects`] up through `to_record` and tolerance-growth verification,
/// dropping the transient candidate `Body` before returning [`PreparedHeal`] so the caller can
/// release its own input `Body` form and run one authoritative check on the canonical imported
/// record (avoiding a duplicate full check and keeping peak RSS lean).
///
/// # Errors
/// As [`heal_tolerance_defects`].
pub fn prepare_tolerance_heal(
    body: &Body,
    order: &Order,
) -> Result<(Option<PreparedHeal>, HealReport)> {
    let mut report = HealReport {
        before: None,
        after: None,
        kept: false,
        tightened_edges: 0,
        tightened_vertices: 0,
        squeezed_edges: 0,
        re_ended_edges: 0,
        collapsed_faces: 0,
        folded_hairpins: 0,
        rebuilt_trims: 0,
        cut_pieces: 0,
        largest_bound: 0.0,
        refused: Vec::new(),
        why_not: None,
    };
    if !is_face_order_of(body, order) {
        return Err(Error::Argument);
    }
    let made = run_on("heal_tolerance_defects", &[("brep", body)], |k| {
        let (mut a, copies, tolerances, proof, seen) = {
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
            (a, copies, tolerances, g.proof(), g.edits())
        };
        let healed = match edit_brep(k, &mut a, |k, b, scope| {
            heal_short_edges_and_slivers(k, b, scope.env)
        }) {
            Ok(h) => h,
            Err(e) if e.is_cancelled() => return Err(e),
            Err(e) => return Ok(Ok(Err(format!("the heal failed: {e}")))),
        };
        Ok(Ok(Ok((a, proof, healed, copies, tolerances, seen))))
    });
    let made = match made.and_then(|r| r) {
        Ok(made) => made,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
            return Err(e)
        }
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
    let (a, proof, healed, copies, tolerances, seen) = match made {
        Ok(made) => made,
        Err(why) => {
            report.why_not = Some(why);
            return Ok((None, report));
        }
    };
    summarise(&healed, &mut report);
    if nothing_healed(&healed) {
        report.why_not = Some("nothing the heal takes could be proved".into());
        return Ok((None, report));
    }
    let before = body.check(CheckLevel::All)?;
    report.before = Some(before.clone());
    if before.is_valid() {
        report.why_not = Some("the body passes the check".into());
        return Ok((None, report));
    }
    let finished = run_on("heal_tolerance_defects", &[("brep", body)], |k| {
        let expect = Expect::of_readonly_unless_held(k, body, Some(&proof), seen)?;
        let Some(expect) = expect else {
            return Ok(Err(Error::ChangedMeanwhile));
        };
        Ok(Ok(match finish(k, a, expect)? {
            Ok(a) => Ok(a),
            Err(e) => Err(format!("the healed copy fails the result contract: {e:?}")),
        }))
    });
    let healed_brep = match finished.and_then(|r| r)? {
        Ok(a) => a,
        Err(why) => {
            report.why_not = Some(why);
            return Ok((None, report));
        }
    };
    {
        let grew = count_grown_tolerances(&healed_brep, &tolerances, None);
        if grew > 0 {
            report.why_not = Some(format!("the heal would grow {grew} tolerances"));
            return Ok((None, report));
        }
    }
    let candidate = Body::new(healed_brep);
    let (record, healed_order) = candidate.to_record()?;
    let rec_grew = {
        let g = candidate.lock();
        count_grown_tolerances(&g, &tolerances, None)
    };
    drop(candidate);
    if rec_grew > 0 {
        report.why_not = Some(format!("the heal would grow {rec_grew} tolerances"));
        return Ok((None, report));
    }
    let copy_index: std::collections::HashMap<_, _> =
        copies.iter().enumerate().map(|(i, &c)| (c, i)).collect();
    let face_source = healed_order
        .faces
        .iter()
        .map(|f| copy_index.get(f).copied())
        .collect::<Option<Vec<usize>>>()
        .ok_or(Error::Exception)?;
    Ok((
        Some(PreparedHeal {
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
    /// Edges whose 3D curve endpoints were snapped onto their vertices (with rebuilt UV trims).
    pub snapped_edges: usize,
    /// Edgeuses whose stale UV trim curves were rebuilt on failing loops.
    pub rebuilt_trims: usize,
    /// Largest certified gap covered (mm).
    pub largest_gap: f64,
    /// Largest entity zone tolerance set (mm).
    pub largest_tolerance: f64,
    /// Edges, vertices, and loops that failed `Bad Gap` or trimming checks and could not be repaired safely.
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
        GapRefusal::EdgeEndOffVertex {
            distance,
            tolerance,
        } => {
            format!(
                "edge curve endpoint {distance:e} mm from vertex exceeds tolerance {tolerance:e} mm"
            )
        }
        GapRefusal::TrimmingGap { gap, tolerance } => {
            format!("loop UV trim gap {gap:e} exceeds tolerance {tolerance:e}")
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
    report.snapped_edges = healed.snapped_edges.len();
    report.rebuilt_trims = healed.rebuilt_trims;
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
        .chain(
            healed
                .refused_loops
                .iter()
                .map(|(_, r)| format!("loop left: {}", gap_refusal_text(r))),
        )
        .collect();
}

/// Repairs `SmBrep::Test #0–#4 Bad Gap`, `SmBrep::Test #61`, and `SmTrimmingTools::Test #0–#2`
/// defects on `body` (its record faces in `order`) up to `max_gap`, using certified bounds and
/// clearance proofs (`solidcore::heal::bad_gaps`). Returns `None` (keep `body`) when nothing
/// changed, when `body` already passes the full check, or when the repaired copy is not strictly
/// better with zero regressed test classes.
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
        snapped_edges: 0,
        rebuilt_trims: 0,
        largest_gap: 0.0,
        largest_tolerance: 0.0,
        refused: Vec::new(),
        why_not: None,
    };
    if !(max_gap.is_finite() && max_gap > 0.0) {
        return Err(Error::Argument);
    }
    if !is_face_order_of(body, order) {
        return Err(Error::Argument);
    }
    let made = run_on("repair_bad_gaps", &[("brep", body)], |k| {
        let seen = body.lock().edits();
        let expect = Expect::of_readonly_unless_held(k, body, None, seen)?;
        let Some(expect) = expect else {
            return Ok(Err(Error::ChangedMeanwhile));
        };
        let (mut a, copies) = {
            let g = body.lock();
            if g.edits() != seen {
                return Ok(Err(Error::ChangedMeanwhile));
            }
            let (a, map) = brep_copy_mapped(k, &g)?;
            let Some(copies) = copies_of(&map, &order.faces, EntityRef::Face, |e| match e {
                EntityRef::Face(f) => Some(f),
                _ => None,
            }) else {
                return Ok(Err(Error::Exception));
            };
            (a, copies)
        };
        let healed = match edit_brep(k, &mut a, |k, b, scope| {
            heal_bad_gaps(k, b, scope.env, max_gap)
        }) {
            Ok(h) => h,
            Err(e) if e.is_cancelled() => return Err(e),
            Err(e) => return Ok(Ok(Err(format!("the gap repair failed: {e}")))),
        };
        let finished = match finish(k, a, expect)? {
            Ok(a) => Ok(a),
            Err(e) => Err(format!(
                "the repaired copy fails the result contract: {e:?}"
            )),
        };
        Ok(Ok(Ok((healed, finished, copies))))
    });
    let made = match made.and_then(|r| r) {
        Ok(made) => made,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
            return Err(e)
        }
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
    let (healed, finished, copies) = match made {
        Ok(made) => made,
        Err(why) => {
            report.why_not = Some(why.clone());
            if report.refused.is_empty() {
                report.refused.push(why);
            }
            return Ok((None, report));
        }
    };
    summarise_bad_gaps(&healed, &mut report);
    let healed_brep = match finished {
        Ok(a) => a,
        Err(why) => {
            report.why_not = Some(why.clone());
            if report.refused.is_empty() {
                report.refused.push(why);
            }
            return Ok((None, report));
        }
    };
    if healed.moved_vertices.is_empty()
        && healed.grown_edges.is_empty()
        && healed.grown_vertices.is_empty()
        && healed.snapped_edges.is_empty()
        && healed.rebuilt_trims == 0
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
        let why = format!(
            "the repaired body fails more tests of a kind than the body: {}",
            new.join(", ")
        );
        report.why_not = Some(why.clone());
        if report.refused.is_empty() {
            report.refused.push(why);
        }
        return Ok((None, report));
    }
    if after.failures >= before.failures {
        let why = format!(
            "the repaired body fails {} tests, the body {}",
            after.failures, before.failures
        );
        report.why_not = Some(why.clone());
        if report.refused.is_empty() {
            report.refused.push(why);
        }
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

/// What [`heal_curve_cusps`] found and did.
#[derive(Clone, Debug, PartialEq)]
pub struct CurveCuspReport {
    /// The full check of the body as it came; `None` when nothing changed (or could not run).
    pub before: Option<CheckReport>,
    /// The full check of the healed copy, or `None` if no heal was tried or checked.
    pub after: Option<CheckReport>,
    /// Whether the healed copy is the result.
    pub kept: bool,
    /// 3D edge curves trimmed to `edge.interval`.
    pub trimmed_edges: usize,
    /// 3D edges split at cusps or sharp ends.
    pub split_edges: usize,
    /// 3D edge curves refitted within edge tolerance.
    pub refit_edges: usize,
    /// 2D UV trim curves smoothly rebuilt and certified within edge tolerance.
    pub healed_trims: usize,
    /// Largest certified gap after any refit or UV trim rebuild, mm.
    pub largest_gap: f64,
    /// Edges and UV trims that failed `Test #13/#14` and could not be healed safely, each with why.
    pub refused: Vec<String>,
    /// Why the healed copy was not kept, when it was not.
    pub why_not: Option<String>,
}

fn cusp_refusal_text(r: &CuspRefusal) -> &'static str {
    match r {
        CuspRefusal::MissingGeometry => "missing geometry or invalid interval",
        CuspRefusal::InvalidInterval => "interval could not be trimmed or matched",
        CuspRefusal::SplitTooShort => "split piece would be shorter than edge tolerance",
        CuspRefusal::NotCertifiedWithinTolerance => {
            "replacement could not be certified within tolerance"
        }
        CuspRefusal::StillFailsCheck => "replacement curve still fails curve check",
    }
}

fn summarise_curve_cusps(healed: &CurveCuspHealed, report: &mut CurveCuspReport) {
    report.trimmed_edges = healed.trimmed_edges.len();
    report.split_edges = healed.split_edges.len();
    report.refit_edges = healed.refit_edges.len();
    report.healed_trims = healed.healed_trims.len();
    report.largest_gap = healed
        .refit_edges
        .iter()
        .map(|e| e.certified_gap)
        .chain(healed.healed_trims.iter().map(|t| t.certified_gap))
        .fold(0.0, f64::max);
    report.refused = healed
        .refused_edges
        .iter()
        .map(|(_, r)| format!("3D edge curve left: {}", cusp_refusal_text(r)))
        .chain(
            healed
                .refused_trims
                .iter()
                .map(|(_, _, r)| format!("2D UV trim left: {}", cusp_refusal_text(r))),
        )
        .collect();
}

/// Heals `SmBSplineCurve::Test #13` (2D UV trim curves) and `SmBSplineCurve::Test #14` (3D edge
/// curves) on `body` (its record faces in `order`) without raising any edge, vertex, or face
/// tolerance (`solidcore::heal::curve_cusps`). Returns `None` (keep `body`) when nothing changed,
/// when `body` already passes the full check, or when the healed copy is not strictly better with
/// zero regressed test classes. `body` is checked only when the heal made an edit, and before
/// either proof (its copy's, the healed copy's): a body the check passes is given back without
/// them.
///
/// # Errors
/// [`Error::Argument`] for an `order` not of `body`; [`Error::Cancelled`] when stopped; those of
/// [`Body::check`], copy, or record conversion.
pub fn heal_curve_cusps(
    body: &Body,
    order: &Order,
) -> Result<(Option<HealedBody>, CurveCuspReport)> {
    let mut report = CurveCuspReport {
        before: None,
        after: None,
        kept: false,
        trimmed_edges: 0,
        split_edges: 0,
        refit_edges: 0,
        healed_trims: 0,
        largest_gap: 0.0,
        refused: Vec::new(),
        why_not: None,
    };
    if !is_face_order_of(body, order) {
        return Err(Error::Argument);
    }
    let made = run_on("heal_curve_cusps", &[("brep", body)], |k| {
        let Some((mut a, copies, tolerances, max_orig_tol, seen)) = ({
            let g = body.lock();
            if has_any_curve_cusp(k, &g)? {
                let (a, map) = brep_copy_mapped(k, &g)?;
                let Some(copies) = copies_of(&map, &order.faces, EntityRef::Face, |e| match e {
                    EntityRef::Face(f) => Some(f),
                    _ => None,
                }) else {
                    return Ok(Err(Error::Exception));
                };
                let mut tolerances = Vec::new();
                let mut max_orig_tol = g.tolerance();
                for &e in g.edge_list() {
                    let tol = g.edge(e)?.tolerance;
                    max_orig_tol = max_orig_tol.max(tol);
                    if let Ok(Some(EntityRef::Edge(c))) = map.get_at(Some(EntityRef::Edge(e))) {
                        tolerances.push((EntityRef::Edge(c), tol));
                    }
                }
                for &v in g.vertex_list() {
                    let tol = g.vertex(v)?.tolerance;
                    max_orig_tol = max_orig_tol.max(tol);
                    if let Ok(Some(EntityRef::Vertex(c))) = map.get_at(Some(EntityRef::Vertex(v))) {
                        tolerances.push((EntityRef::Vertex(c), tol));
                    }
                }
                Some((a, copies, tolerances, max_orig_tol, g.edits()))
            } else {
                None
            }
        }) else {
            return Ok(Ok(Ok(None)));
        };
        let healed = match edit_brep(k, &mut a, |k, b, scope| {
            kernel_heal_curve_cusps(k, b, scope.env)
        }) {
            Ok(h) => h,
            Err(e) if e.is_cancelled() => return Err(e),
            Err(e) => return Ok(Ok(Err(format!("the cusp heal failed: {e}")))),
        };
        Ok(Ok(Ok(Some((
            a,
            healed,
            copies,
            tolerances,
            max_orig_tol,
            seen,
        )))))
    });
    let made = match made.and_then(|r| r) {
        Ok(made) => made,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
            return Err(e)
        }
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
    let (a, healed, copies, tolerances, max_orig_tol, seen) = match made {
        Ok(Some(made)) => made,
        Ok(None) => {
            report.why_not = Some("no curve cusp could be healed".into());
            return Ok((None, report));
        }
        Err(why) => {
            report.why_not = Some(why);
            return Ok((None, report));
        }
    };
    if healed.any_changed() {
        let grew = count_grown_tolerances(&a, &tolerances, Some(max_orig_tol));
        if grew > 0 {
            report.why_not = Some(format!("the heal would grow {grew} tolerances"));
            return Ok((None, report));
        }
    }
    summarise_curve_cusps(&healed, &mut report);
    if !healed.any_changed() {
        report.why_not = Some("no curve cusp could be healed".into());
        return Ok((None, report));
    }
    let before = body.check(CheckLevel::All)?;
    report.before = Some(before.clone());
    if before.is_valid() {
        report.why_not = Some("the body passes the check".into());
        return Ok((None, report));
    }
    let finished = run_on("heal_curve_cusps", &[("brep", body)], |k| {
        let expect = Expect::of_readonly_unless_held(k, body, None, seen)?;
        let Some(expect) = expect else {
            return Ok(Err(Error::ChangedMeanwhile));
        };
        Ok(Ok(match finish(k, a, expect)? {
            Ok(a) => {
                let grew = count_grown_tolerances(&a, &tolerances, Some(max_orig_tol));
                if grew > 0 {
                    Err(format!("the heal would grow {grew} tolerances"))
                } else {
                    Ok(a)
                }
            }
            Err(e) => Err(format!("the healed copy fails the result contract: {e:?}")),
        }))
    });
    let healed_brep = match finished.and_then(|r| r)? {
        Ok(a) => a,
        Err(why) => {
            report.why_not = Some(why);
            return Ok((None, report));
        }
    };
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
    let (record, healed_order) = candidate.to_record()?;
    let rec_grew = {
        let g = candidate.lock();
        count_grown_tolerances(&g, &tolerances, Some(max_orig_tol))
    };
    if rec_grew > 0 {
        report.why_not = Some(format!("the heal would grow {rec_grew} tolerances"));
        return Ok((None, report));
    }
    let copy_index: std::collections::HashMap<_, _> =
        copies.iter().enumerate().map(|(i, &c)| (c, i)).collect();
    let face_source = healed_order
        .faces
        .iter()
        .map(|f| copy_index.get(f).copied())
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

/// Runs [`heal_curve_cusps`] up through `to_record` and tolerance-growth verification,
/// dropping the transient candidate `Body` before returning [`PreparedHeal`] (as
/// [`prepare_tolerance_heal`]).
///
/// # Errors
/// As [`heal_curve_cusps`].
pub fn prepare_curve_cusp_heal(
    body: &Body,
    order: &Order,
) -> Result<(Option<PreparedHeal>, CurveCuspReport)> {
    let mut report = CurveCuspReport {
        before: None,
        after: None,
        kept: false,
        trimmed_edges: 0,
        split_edges: 0,
        refit_edges: 0,
        healed_trims: 0,
        largest_gap: 0.0,
        refused: Vec::new(),
        why_not: None,
    };
    if !is_face_order_of(body, order) {
        return Err(Error::Argument);
    }
    let made = run_on("heal_curve_cusps", &[("brep", body)], |k| {
        let Some((mut a, copies, tolerances, max_orig_tol, seen)) = ({
            let g = body.lock();
            if has_any_curve_cusp(k, &g)? {
                let (a, map) = brep_copy_mapped(k, &g)?;
                let Some(copies) = copies_of(&map, &order.faces, EntityRef::Face, |e| match e {
                    EntityRef::Face(f) => Some(f),
                    _ => None,
                }) else {
                    return Ok(Err(Error::Exception));
                };
                let mut tolerances = Vec::new();
                let mut max_orig_tol = g.tolerance();
                for &e in g.edge_list() {
                    let tol = g.edge(e)?.tolerance;
                    max_orig_tol = max_orig_tol.max(tol);
                    if let Ok(Some(EntityRef::Edge(c))) = map.get_at(Some(EntityRef::Edge(e))) {
                        tolerances.push((EntityRef::Edge(c), tol));
                    }
                }
                for &v in g.vertex_list() {
                    let tol = g.vertex(v)?.tolerance;
                    max_orig_tol = max_orig_tol.max(tol);
                    if let Ok(Some(EntityRef::Vertex(c))) = map.get_at(Some(EntityRef::Vertex(v))) {
                        tolerances.push((EntityRef::Vertex(c), tol));
                    }
                }
                Some((a, copies, tolerances, max_orig_tol, g.edits()))
            } else {
                None
            }
        }) else {
            return Ok(Ok(Ok(None)));
        };
        let healed = match edit_brep(k, &mut a, |k, b, scope| {
            kernel_heal_curve_cusps(k, b, scope.env)
        }) {
            Ok(h) => h,
            Err(e) if e.is_cancelled() => return Err(e),
            Err(e) => return Ok(Ok(Err(format!("the cusp heal failed: {e}")))),
        };
        Ok(Ok(Ok(Some((
            a,
            healed,
            copies,
            tolerances,
            max_orig_tol,
            seen,
        )))))
    });
    let made = match made.and_then(|r| r) {
        Ok(made) => made,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
            return Err(e)
        }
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
    let (a, healed, copies, tolerances, max_orig_tol, seen) = match made {
        Ok(Some(made)) => made,
        Ok(None) => {
            report.why_not = Some("no curve cusp could be healed".into());
            return Ok((None, report));
        }
        Err(why) => {
            report.why_not = Some(why);
            return Ok((None, report));
        }
    };
    if healed.any_changed() {
        let grew = count_grown_tolerances(&a, &tolerances, Some(max_orig_tol));
        if grew > 0 {
            report.why_not = Some(format!("the heal would grow {grew} tolerances"));
            return Ok((None, report));
        }
    }
    summarise_curve_cusps(&healed, &mut report);
    if !healed.any_changed() {
        report.why_not = Some("no curve cusp could be healed".into());
        return Ok((None, report));
    }
    let before = body.check(CheckLevel::All)?;
    report.before = Some(before.clone());
    if before.is_valid() {
        report.why_not = Some("the body passes the check".into());
        return Ok((None, report));
    }
    let finished = run_on("heal_curve_cusps", &[("brep", body)], |k| {
        let expect = Expect::of_readonly_unless_held(k, body, None, seen)?;
        let Some(expect) = expect else {
            return Ok(Err(Error::ChangedMeanwhile));
        };
        Ok(Ok(match finish(k, a, expect)? {
            Ok(a) => {
                let grew = count_grown_tolerances(&a, &tolerances, Some(max_orig_tol));
                if grew > 0 {
                    Err(format!("the heal would grow {grew} tolerances"))
                } else {
                    Ok(a)
                }
            }
            Err(e) => Err(format!("the healed copy fails the result contract: {e:?}")),
        }))
    });
    let healed_brep = match finished.and_then(|r| r)? {
        Ok(a) => a,
        Err(why) => {
            report.why_not = Some(why);
            return Ok((None, report));
        }
    };
    let candidate = Body::new(healed_brep);
    let (record, healed_order) = candidate.to_record()?;
    let rec_grew = {
        let g = candidate.lock();
        count_grown_tolerances(&g, &tolerances, Some(max_orig_tol))
    };
    drop(candidate);
    if rec_grew > 0 {
        report.why_not = Some(format!("the heal would grow {rec_grew} tolerances"));
        return Ok((None, report));
    }
    let copy_index: std::collections::HashMap<_, _> =
        copies.iter().enumerate().map(|(i, &c)| (c, i)).collect();
    let face_source = healed_order
        .faces
        .iter()
        .map(|f| copy_index.get(f).copied())
        .collect::<Option<Vec<usize>>>()
        .ok_or(Error::Exception)?;
    Ok((
        Some(PreparedHeal {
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

fn count_grown_seam_tolerances(
    b: &Brep,
    tolerances: &[(EntityRef, f64)],
    max_existing: f64,
) -> usize {
    let mut grew = 0usize;
    let mut seen_faces = std::collections::BTreeSet::new();
    let mut seen_edges = std::collections::BTreeSet::new();
    let mut seen_vertices = std::collections::BTreeSet::new();
    for &(x, before) in tolerances {
        let after = match x {
            EntityRef::Face(f) => {
                seen_faces.insert(f);
                b.face(f).ok().map(|r| r.tolerance)
            }
            EntityRef::Edge(e) => {
                seen_edges.insert(e);
                b.edge(e).ok().map(|r| r.tolerance)
            }
            EntityRef::Vertex(v) => {
                seen_vertices.insert(v);
                b.vertex(v).ok().map(|r| r.tolerance)
            }
            _ => None,
        };
        if after.is_some_and(|t| t > before || t.is_nan()) {
            grew += 1;
        }
    }
    for &f in b.face_list() {
        if !seen_faces.contains(&f)
            && b.face(f)
                .is_ok_and(|r| r.tolerance > max_existing || r.tolerance.is_nan())
        {
            grew += 1;
        }
    }
    for &e in b.edge_list() {
        if !seen_edges.contains(&e)
            && b.edge(e)
                .is_ok_and(|r| r.tolerance > max_existing || r.tolerance.is_nan())
        {
            grew += 1;
        }
    }
    for &v in b.vertex_list() {
        if !seen_vertices.contains(&v)
            && b.vertex(v)
                .is_ok_and(|r| r.tolerance > max_existing || r.tolerance.is_nan())
        {
            grew += 1;
        }
    }
    grew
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
    if !is_face_order_of(body, order) {
        return Err(Error::Argument);
    }
    let made = run_on("heal_periodic_seams", &[("brep", body)], |k| {
        let (mut a, copies, tolerances, max_existing, seen) = {
            let g = body.lock();
            let (a, map) = brep_copy_mapped(k, &g)?;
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
            (a, copies, tolerances, max_existing, g.edits())
        };
        let healed = match core_heal_periodic_seams(k, &mut a) {
            Ok(h) => h,
            Err(e) if e.is_cancelled() => return Err(e),
            Err(e) => return Ok(Ok(Err(format!("the seam heal failed: {e}")))),
        };
        if healed.healed_faces.is_empty() {
            return Ok(Ok(Ok((a, healed, copies, tolerances, max_existing))));
        }
        let expect = Expect::of_readonly_unless_held(k, body, None, seen)?;
        let Some(expect) = expect else {
            return Ok(Err(Error::ChangedMeanwhile));
        };
        Ok(Ok(match finish(k, a, expect)? {
            Ok(a) => Ok((a, healed, copies, tolerances, max_existing)),
            Err(e) => Err(format!("the healed copy fails the result contract: {e:?}")),
        }))
    });
    let made = match made.and_then(|r| r) {
        Ok(made) => made,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
            return Err(e)
        }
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
    let (healed_brep, healed, copies, tolerances, max_existing) = match made {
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
    let grew = count_grown_seam_tolerances(&healed_brep, &tolerances, max_existing);
    if grew > 0 {
        report.why_not = Some(format!("the seam heal would grow {grew} tolerances"));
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
    let rec_grew = {
        let g = candidate.lock();
        count_grown_seam_tolerances(&g, &tolerances, max_existing)
    };
    if rec_grew > 0 {
        report.why_not = Some(format!("the seam heal would grow {rec_grew} tolerances"));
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

/// Runs [`heal_periodic_seams`] up through `to_record` and tolerance-growth verification,
/// dropping the transient candidate `Body` before returning [`PreparedHeal`] (as
/// [`prepare_tolerance_heal`]).
///
/// # Errors
/// As [`heal_periodic_seams`].
pub fn prepare_periodic_seam_heal(
    body: &Body,
    order: &Order,
) -> Result<(Option<PreparedHeal>, PeriodicSeamReport)> {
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
    if !is_face_order_of(body, order) {
        return Err(Error::Argument);
    }
    let made = run_on("heal_periodic_seams", &[("brep", body)], |k| {
        let (mut a, copies, tolerances, max_existing, seen) = {
            let g = body.lock();
            let (a, map) = brep_copy_mapped(k, &g)?;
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
            (a, copies, tolerances, max_existing, g.edits())
        };
        let healed = match core_heal_periodic_seams(k, &mut a) {
            Ok(h) => h,
            Err(e) if e.is_cancelled() => return Err(e),
            Err(e) => return Ok(Ok(Err(format!("the seam heal failed: {e}")))),
        };
        if healed.healed_faces.is_empty() {
            return Ok(Ok(Ok((a, healed, copies, tolerances, max_existing))));
        }
        let expect = Expect::of_readonly_unless_held(k, body, None, seen)?;
        let Some(expect) = expect else {
            return Ok(Err(Error::ChangedMeanwhile));
        };
        Ok(Ok(match finish(k, a, expect)? {
            Ok(a) => Ok((a, healed, copies, tolerances, max_existing)),
            Err(e) => Err(format!("the healed copy fails the result contract: {e:?}")),
        }))
    });
    let made = match made.and_then(|r| r) {
        Ok(made) => made,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
            return Err(e)
        }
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
    let (healed_brep, healed, copies, tolerances, max_existing) = match made {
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
    let grew = count_grown_seam_tolerances(&healed_brep, &tolerances, max_existing);
    if grew > 0 {
        report.why_not = Some(format!("the seam heal would grow {grew} tolerances"));
        return Ok((None, report));
    }
    let before = body.check(CheckLevel::All)?;
    report.before = Some(before.clone());
    if before.is_valid() {
        report.why_not = Some("the body passes the check".into());
        return Ok((None, report));
    }
    let candidate = Body::new(healed_brep);
    let (record, healed_order) = candidate.to_record()?;
    let rec_grew = {
        let g = candidate.lock();
        count_grown_seam_tolerances(&g, &tolerances, max_existing)
    };
    drop(candidate);
    if rec_grew > 0 {
        report.why_not = Some(format!("the seam heal would grow {rec_grew} tolerances"));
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
    let face_source = healed_order
        .faces
        .iter()
        .map(|&f| source_index(f))
        .collect::<Option<Vec<usize>>>()
        .ok_or(Error::Exception)?;
    Ok((
        Some(PreparedHeal {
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

    #[test]
    fn missing_trim_with_accepted_squeeze_checks_post_finish_and_to_record_tolerances() {
        use solidcore::topology::brep::p3::edit_brep;
        use solidcore::topology::brep::p9::{
            issue_curve_identity, make_vertex_split_edge_with_curve_identity, CurveIdentity,
        };
        use solidcore::topology::edge;

        let make_fixture = |shift_untouched: bool| {
            let mut k = Kernel::default();
            let mut b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
            let e_split = b.edge_list()[0];
            let ivl = edge::interval(&b, e_split).unwrap();
            let split_p = ivl.min() + 1.0e-5 * (ivl.max() - ivl.min());
            edit_brep(&mut k, &mut b, |k, b, scope| {
                let out = make_vertex_split_edge_with_curve_identity(
                    k,
                    b,
                    e_split,
                    split_p,
                    scope.env,
                    CurveIdentity::Actual(&issue_curve_identity),
                )?;
                assert!(out.split);
                Ok(())
            })
            .unwrap();
            // Pick an unrelated edge on the box (disjoint vertices from `e_split`).
            let (sv0, sv1) = edge::start_end_vertices(&b, e_split).unwrap();
            let e_untouched = b
                .edge_list()
                .iter()
                .copied()
                .find(|&e| {
                    edge::start_end_vertices(&b, e)
                        .is_ok_and(|(a, c)| a != sv0 && a != sv1 && c != sv0 && c != sv1)
                })
                .unwrap();
            for &e in &b.edge_list().to_vec() {
                b.edge_mut(e).unwrap().tolerance = if e == e_untouched { 1e-5 } else { 5e-4 };
            }
            for &v in &b.vertex_list().to_vec() {
                b.vertex_mut(v).unwrap().tolerance = 5e-4;
            }
            let eu_untouched = b.edge(e_untouched).unwrap().edgeuses[0];
            eu1::delete_uv_trim_curve(&mut b, eu_untouched).unwrap();
            if shift_untouched {
                let shift = Axis2Placement::new(
                    Point3::new(2.0e-4, 2.0e-4, 2.0e-4),
                    Vec3::new(1.0, 0.0, 0.0),
                    Vec3::new(0.0, 1.0, 0.0),
                );
                b.edge_mut(e_untouched)
                    .unwrap()
                    .curve
                    .as_mut()
                    .unwrap()
                    .transform(&k, &shift, None)
                    .unwrap();
            }
            let order = Order {
                faces: b.face_list().to_vec(),
                edges: b.edge_list().to_vec(),
                vertices: b.vertex_list().to_vec(),
                split_edges: 0,
            };
            let orig_edge_tols: Vec<(solidcore::topology::EdgeId, f64)> = b
                .edge_list()
                .iter()
                .map(|&e| (e, b.edge(e).unwrap().tolerance))
                .collect();
            let orig_vertex_tols: Vec<(solidcore::topology::VertexId, f64)> = b
                .vertex_list()
                .iter()
                .map(|&v| (v, b.vertex(v).unwrap().tolerance))
                .collect();
            (Body::new(b), order, orig_edge_tols, orig_vertex_tols)
        };

        // 1. Untouched edge with missing exact trim: squeeze + trim rebuild succeeds without growth.
        let (body_ok, order_ok, orig_et, orig_vt) = make_fixture(false);
        let max_et = orig_et.iter().map(|(_, t)| *t).fold(0.0_f64, f64::max);
        let max_vt = orig_vt.iter().map(|(_, t)| *t).fold(0.0_f64, f64::max);
        let (healed_ok, rep_ok) = heal_tolerance_defects(&body_ok, &order_ok).unwrap();
        let healed_ok = healed_ok.expect("squeeze with exact missing trim should be kept");
        assert!(rep_ok.kept && rep_ok.squeezed_edges >= 1, "{rep_ok:?}");
        {
            let g = healed_ok.body.lock();
            for &e in g.edge_list() {
                assert!(g.edge(e).unwrap().tolerance <= max_et);
            }
            for &v in g.vertex_list() {
                assert!(g.vertex(v).unwrap().tolerance <= max_vt);
            }
        }
        let (before_rec, _) = body_ok.to_record().unwrap();
        let max_rec_et = before_rec
            .edges
            .iter()
            .map(|e| e.tolerance)
            .fold(0.0_f64, f64::max);
        let max_rec_vt = before_rec
            .vertices
            .iter()
            .map(|v| v.tolerance)
            .fold(0.0_f64, f64::max);
        for e in &healed_ok.record.edges {
            assert!(e.tolerance <= max_rec_et);
        }
        for v in &healed_ok.record.vertices {
            assert!(v.tolerance <= max_rec_vt);
        }

        // 2. Untouched edge shifted off face + missing trim: finish raises tolerance -> refused!
        let (body_bad, order_bad, _, _) = make_fixture(true);
        let (healed_bad, rep_bad) = heal_tolerance_defects(&body_bad, &order_bad).unwrap();
        assert!(healed_bad.is_none(), "{rep_bad:?}");
        assert!(
            rep_bad
                .why_not
                .as_deref()
                .is_some_and(|w| w.contains("would grow")),
            "expected post-finish growth refusal, got: {:?}",
            rep_bad.why_not
        );
    }

    /// The squeeze fixture of
    /// `missing_trim_with_accepted_squeeze_checks_post_finish_and_to_record_tolerances`, whose
    /// tolerance heal is kept: a box with a short piece split off one edge, its record order.
    fn squeezable() -> (Body, Order) {
        use solidcore::topology::brep::p3::edit_brep;
        use solidcore::topology::brep::p9::{
            issue_curve_identity, make_vertex_split_edge_with_curve_identity, CurveIdentity,
        };
        use solidcore::topology::edge;

        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let e_split = b.edge_list()[0];
        let ivl = edge::interval(&b, e_split).unwrap();
        let split_p = ivl.min() + 1.0e-5 * (ivl.max() - ivl.min());
        edit_brep(&mut k, &mut b, |k, b, scope| {
            make_vertex_split_edge_with_curve_identity(
                k,
                b,
                e_split,
                split_p,
                scope.env,
                CurveIdentity::Actual(&issue_curve_identity),
            )
            .map(|_| ())
        })
        .unwrap();
        for &e in &b.edge_list().to_vec() {
            b.edge_mut(e).unwrap().tolerance = 5e-4;
        }
        for &v in &b.vertex_list().to_vec() {
            b.vertex_mut(v).unwrap().tolerance = 5e-4;
        }
        let order = Order {
            faces: b.face_list().to_vec(),
            edges: b.edge_list().to_vec(),
            vertices: b.vertex_list().to_vec(),
            split_edges: 0,
        };
        (Body::new(b), order)
    }

    /// Both tolerance heals take a face order only when it names each of the body's faces once:
    /// a repeated face, a face the body lacks or a face left out is an argument error, before
    /// the heal and whether or not the body passes the check; any complete permutation is taken,
    /// and its faces' sources follow it.
    #[test]
    fn a_tolerance_heal_takes_only_a_complete_face_order() {
        use super::prepare_tolerance_heal;
        use crate::Error;
        use solidcore::topology::FaceId;

        let (body, order) = squeezable();
        let (healed, report) = heal_tolerance_defects(&body, &order).unwrap();
        assert!(healed.is_some(), "{report:?}");
        let n = order.faces.len();
        let mut repeated = order.clone();
        repeated.faces.push(order.faces[1]);
        let mut foreign = order.clone();
        foreign.faces[0] = FaceId::from_index(999);
        let mut short = order.clone();
        short.faces.pop();
        for (name, bad) in [
            ("repeated", &repeated),
            ("foreign", &foreign),
            ("short", &short),
        ] {
            assert!(
                matches!(heal_tolerance_defects(&body, bad), Err(Error::Argument)),
                "{name}"
            );
            assert!(
                matches!(prepare_tolerance_heal(&body, bad), Err(Error::Argument)),
                "{name}, prepared"
            );
        }
        // a clean body: the order is refused before the heal could find nothing to do
        let mut k = Kernel::default();
        let clean = Body::new(create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0).unwrap());
        let mut order_clean = clean.own_order();
        order_clean.faces[2] = FaceId::from_index(999);
        assert!(matches!(
            heal_tolerance_defects(&clean, &order_clean),
            Err(Error::Argument)
        ));
        assert!(matches!(
            prepare_tolerance_heal(&clean, &order_clean),
            Err(Error::Argument)
        ));
        // a permutation is an order of the body: each face's source is its place in it
        let mut reversed = order.clone();
        reversed.faces.reverse();
        let (healed, _) = heal_tolerance_defects(&body, &reversed).unwrap();
        let sources = healed.unwrap().face_source;
        assert!(sources.iter().all(|&i| i < n), "{sources:?}");
        let (prepared, _) = prepare_tolerance_heal(&body, &reversed).unwrap();
        assert_eq!(prepared.unwrap().face_source, sources);
    }

    /// A heal holds its result to the contract of the body it copied: the expectation is taken
    /// only while the body has the edit count the copy was made at. A check in between is a
    /// read and leaves it; any other call that opens the body to change refuses it, so the
    /// heal is refused ([`crate::Error::ChangedMeanwhile`]) instead of finishing a candidate
    /// made from one B-rep against the contract of another.
    #[test]
    fn a_heal_expectation_is_of_the_body_as_it_was_copied() {
        use super::CheckLevel;
        use crate::body::Expect;

        let mut k = Kernel::default();
        let body = Body::new(create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0).unwrap());
        let seen = body.lock().edits();
        let expect = |k: &mut Kernel| {
            Expect::of_readonly_unless_held(k, &body, None, seen)
                .unwrap()
                .is_some()
        };
        assert!(expect(&mut k));
        assert!(body.check(CheckLevel::All).unwrap().is_valid());
        assert!(expect(&mut k), "a check refused the copy's expectation");
        {
            let mut g = body.lock();
            let _: &mut solidcore::Brep = &mut g;
        }
        assert!(
            !expect(&mut k),
            "the expectation of a changed body was taken"
        );
    }
}
