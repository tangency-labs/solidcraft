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
    heal_curve_cusps as kernel_heal_curve_cusps, CurveCuspHealed, CuspRefusal,
};
use solidcore::heal::face_loops::{heal_face_loops as core_heal_face_loops, LoopRefusal};
use solidcore::heal::periodic_seams::{
    heal_periodic_seams as core_heal_periodic_seams, PeriodicSeamHealed, SeamHealKind, SeamRefusal,
};
pub use solidcore::heal::tolerance_defects::Most;
use solidcore::heal::tolerance_defects::{heal_short_edges_and_slivers_within, Healed, Refusal};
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

/// Work a heal's caller runs beside the heal's own: this crate starts no threads (solidcore
/// AGENTS.md §4c), so a heal that has work to do beside its edit hands it to its caller, which
/// runs it on a thread it may start ([`heal_tolerance_defects_beside`]).
pub trait Join: Sync {
    /// Runs `here` on the calling thread and `there` together with it, returning once both are
    /// done (where `there` cannot be run together, after `here`).
    fn join(&self, here: &mut dyn FnMut(), there: &mut (dyn FnMut() + Send));
}

/// What a heal works out beside its edit ([`Ahead::of`]): the body's full check, and the proof
/// of what the heal's result must be, each taken once, where the heal would work it out.
#[derive(Default)]
struct Ahead {
    check: Option<Result<CheckReport>>,
    expect: Option<solidcore::Result<Expect>>,
}

impl Ahead {
    /// The body's full check and the proof of its result's expectation, each on a copy of
    /// `body` of its own, in calls of their own named `call`: as the heal makes them, on its
    /// copy of the body taken in its first call (by the body's held proof where `held`, as
    /// [`Expect::of_unless_held`]; else [`Expect::of`]). The proof only where the check came
    /// back and fails the body: the heal of a body it passes, or could not check, never asks for it.
    fn of(body: &Body, call: &'static str, held: bool) -> Self {
        let check = body.check(CheckLevel::All);
        if !check.as_ref().is_ok_and(|c| !c.is_valid()) {
            return Self {
                check: Some(check),
                expect: None,
            };
        }
        let expect = run_on(call, &[("brep", body)], |k| {
            let (mut copy, proof) = {
                let g = body.lock();
                let (copy, _) = brep_copy_mapped(k, &g)?;
                (copy, g.proof())
            };
            let expect = if held {
                Expect::of_unless_held(k, &mut copy, Some(&proof))
            } else {
                Expect::of(k, &mut copy)
            };
            Ok(Ok(expect))
        });
        // (a call that could not answer leaves the proof to the heal, which then meets the same)
        Self {
            check: Some(check),
            expect: expect.ok().and_then(Result::ok),
        }
    }

    /// The body's full check: as worked out ahead, else now.
    fn before(&mut self, body: &Body) -> Result<CheckReport> {
        self.check
            .take()
            .unwrap_or_else(|| body.check(CheckLevel::All))
    }
}

/// Whether a heal whose run met `e` answers without what is worked out ahead: it gives a stop and
/// a run out of fuel back at once, and inside another kernel call ([`Error::Reentered`]) its own
/// check of the body is refused as its run was, where one made on another thread is not.
fn answers_at_once(e: &Error) -> bool {
    matches!(
        e,
        Error::Cancelled | Error::OutOfFuel { .. } | Error::Reentered
    )
}

/// `edit()` of `body`, and `ahead()` beside it where `join` runs work beside the caller's, the
/// stop does not count its polls and the heal's calls (`call`) have no fuel limit (what is worked
/// out ahead would spend a tank of its own); else `edit()` alone, nothing worked out ahead. Where
/// the edit's answer does not need what is worked out ahead (`needs`), that work is stopped and
/// dropped. So is what was worked out while `body` was written to: it may not be of the body the
/// edit copied.
fn beside<T>(
    join: Option<&dyn Join>,
    call: &str,
    body: &Body,
    edit: impl FnOnce() -> Result<T>,
    needs: impl Fn(&Result<T>) -> bool,
    ahead: impl FnOnce() -> Ahead + Send,
) -> (Result<T>, Ahead) {
    let settings = crate::session::ThreadSettings::here();
    let alone = settings.counts_polls() || crate::fuel::limit(call).is_some();
    let Some(join) = join.filter(|_| !alone) else {
        return (edit(), Ahead::default());
    };
    let stamp = body.stamp();
    let unneeded = solidcore::kernel::CancelToken::new();
    let (mut edit, mut ahead) = (Some(edit), Some(ahead));
    let (mut made, mut worked) = (None, None);
    join.join(
        &mut || {
            made = edit.take().map(|edit| edit());
            if made.as_ref().is_some_and(|made| !needs(made)) {
                unneeded.cancel();
            }
        },
        &mut || {
            worked = ahead
                .take()
                .map(|ahead| settings.within_also(&unneeded, ahead));
        },
    );
    if unneeded.is_cancelled() || body.stamp() != stamp {
        worked = None;
    }
    // (a `join` that did not run `here` leaves the edit to run now)
    let made = match (made, edit.take()) {
        (Some(made), _) => made,
        (None, Some(edit)) => edit(),
        (None, None) => Err(Error::Exception),
    };
    (made, worked.unwrap_or_default())
}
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
    heal_tolerance_defects_beside(body, order, None)
}

/// [`heal_tolerance_defects`], the body's check and the proof of what its result must be worked
/// out beside the heal's own edit where the caller runs work beside it (`join`): each on its
/// own copy of the body, in a call of its own, and each taken where the heal would have worked
/// it out, so the heal decides and answers as it does without (and does so where the stop
/// counts its polls).
///
/// # Errors
/// As [`heal_tolerance_defects`].
pub fn heal_tolerance_defects_beside(
    body: &Body,
    order: &Order,
    join: Option<&dyn Join>,
) -> Result<(Option<HealedBody>, HealReport)> {
    tolerance_defects_healed(body, order, join, None)
}

/// [`heal_tolerance_defects`] for a caller that takes no result with more changes than `most`: the
/// heal stops at the step that makes more, and gives `None` without a check or a proof.
///
/// # Errors
/// As [`heal_tolerance_defects`].
pub fn heal_tolerance_defects_within(
    body: &Body,
    order: &Order,
    most: Most,
) -> Result<(Option<HealedBody>, HealReport)> {
    tolerance_defects_healed(body, order, None, Some(most))
}

fn tolerance_defects_healed(
    body: &Body,
    order: &Order,
    join: Option<&dyn Join>,
    most: Option<Most>,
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
    let edit = || {
        run_on("heal_tolerance_defects", &[("brep", body)], |k| {
            let (mut a, expect_copy, copies, tolerances, proof) = {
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
                (a, expect_copy, copies, tolerances, g.proof())
            };
            let healed = match edit_brep(k, &mut a, |k, b, scope| {
                heal_short_edges_and_slivers_within(k, b, scope.env, most)
            }) {
                Ok(h) => h,
                // a stopped heal is the caller's stop, never "not kept"
                Err(e) if e.is_cancelled() => return Err(e),
                Err(e) => return Ok(Ok(Err(format!("the heal failed: {e}")))),
            };
            Ok(Ok(Ok((a, expect_copy, proof, healed, copies, tolerances))))
        })
    };
    let needs = |made: &Result<Result<std::result::Result<_, String>>>| match made {
        Ok(Ok(Ok((_, _, _, healed, _, _)))) => !nothing_healed(healed),
        Ok(Ok(Err(_))) => false,
        Ok(Err(e)) | Err(e) => !answers_at_once(e),
    };
    let call = "heal_tolerance_defects";
    let (made, mut ahead) = beside(join, call, body, edit, needs, || {
        Ahead::of(body, call, true)
    });
    // An error from the run is an error only for a body the check fails: a body it passes needs
    // no heal, and is given back as it is.
    let made = match made.and_then(|r| r) {
        Ok(made) => made,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Err(e) => {
            let before = ahead.before(body)?;
            if !before.is_valid() {
                return Err(e);
            }
            report.before = Some(before);
            report.why_not = Some("the body passes the check".into());
            return Ok((None, report));
        }
    };
    let (a, mut expect_copy, proof, healed, copies, tolerances) = match made {
        Ok(made) => made,
        Err(why) => {
            report.why_not = Some(why);
            return Ok((None, report));
        }
    };
    summarise(&healed, &mut report);
    // check-once: a heal that took nothing gives back no body, so nothing is checked or proved.
    if nothing_healed(&healed) {
        report.why_not = Some("nothing the heal takes could be proved".into());
        return Ok((None, report));
    }
    if most.is_some_and(|most| most.passed_by(&healed)) {
        report.why_not = Some("the heal makes more changes than its caller takes".into());
        return Ok((None, report));
    }
    // The body's check decides whether the healed copy is kept at all, so it runs before either
    // proof: a body it passes is given back as it is, and neither the body's copy nor the healed
    // copy is proved (check-once). The verdicts are those the old order reached: a passing body
    // was never kept whatever the proofs said.
    let before = ahead.before(body)?;
    report.before = Some(before.clone());
    if before.is_valid() {
        report.why_not = Some("the body passes the check".into());
        return Ok((None, report));
    }
    // The body's own proof, where it holds one, stands for its copy's (the same content). The
    // proof runs on its own copy, so `a` is the same either way.
    let finished = run_on("heal_tolerance_defects", &[("brep", body)], |k| {
        let expect = match ahead.expect.take() {
            Some(expect) => expect?,
            None => Expect::of_unless_held(k, &mut expect_copy, Some(&proof))?,
        };
        Ok(Ok(match finish(k, a, expect)? {
            Ok(a) => Ok(a),
            Err(e) => Err(format!("the healed copy fails the result contract: {e:?}")),
        }))
    });
    // the body fails the check, so an error from the proofs is the caller's
    let healed_brep = match finished.and_then(|r| r)? {
        Ok(a) => a,
        Err(why) => {
            report.why_not = Some(why);
            return Ok((None, report));
        }
    };
    // Check tolerance growth after both `edit_brep` and `finish` (`give_missing_trims`).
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
    // each face of the healed record by the record face of `body` it was
    let (record, healed_order) = candidate.to_record()?;
    let rec_grew = {
        let g = candidate.lock();
        count_grown_tolerances(&g, &tolerances, None)
    };
    if rec_grew > 0 {
        report.why_not = Some(format!("the heal would grow {rec_grew} tolerances"));
        return Ok((None, report));
    }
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
    heal_curve_cusps_beside(body, order, None)
}

/// Whether the failure `e` of the cusp heal's edit is the caller's to know as it is: a stop, or a
/// fault of the kernel, which said in words alone read as a body that the heal could not better
/// (#39522 review). Pinned by `a_defect_of_the_cusp_heals_edit_goes_out`.
fn goes_out(e: &solidcore::SolidError) -> bool {
    e.is_cancelled() || e.is_defect()
}

/// The answer of the run for the failure `e` that [`goes_out`]: a fault of the kernel as the broken
/// invariant it is, in the words of the step that met it, with the kind and the operation the kernel
/// gave it, which its failure code keeps too. A typed failure of the topology came out as a bare
/// status, and the adapter took it for a heal that could not run (#39522 review).
///
/// # Errors
///
/// `e` itself where it is a stop.
fn as_it_goes_out(e: solidcore::SolidError) -> solidcore::Result<Error> {
    use solidcore::error::topology::TopologyFailure;
    if e.is_cancelled() {
        return Err(e);
    }
    if !e.is_defect() || matches!(e, solidcore::SolidError::PortInvariant { .. }) {
        return Ok(crate::error::status(e));
    }
    let reason =
        std::iter::successors(Some(&e), |e| e.cause()).find_map(|e| match e.topology_failure() {
            Some(TopologyFailure::Defect { why }) => Some(*why),
            _ => None,
        });
    let told = Error::Invariant {
        class: e.kind(),
        defect: true,
        operation: e.operation(),
        reason: reason.unwrap_or("the heal of a curve's cusps met a defect of the kernel"),
    };
    Ok(crate::session::noted(&e, told))
}

/// The run's answer for `edit`, the outcome of the cusp heal's edit: what it healed, the failure that
/// [`goes_out`] as it is, or any other one in words, as a heal that could not run. It is one function
/// so that a test takes the heal's own branch: no body is known whose edit meets a defect (#40645
/// review). Pinned by `a_defect_is_the_answer_of_the_cusp_heals_run`.
///
/// # Errors
///
/// A stop, as it is.
fn healed_or_why<T>(
    edit: solidcore::Result<T>,
) -> solidcore::Result<Result<std::result::Result<T, String>>> {
    match edit {
        Ok(healed) => Ok(Ok(Ok(healed))),
        Err(e) if goes_out(&e) => as_it_goes_out(e).map(Err),
        Err(e) => Ok(Ok(Err(format!("the cusp heal failed: {e}")))),
    }
}

/// [`heal_curve_cusps`], with the body's check and the proof of what its result must be worked
/// out beside the heal's own edit, as [`heal_tolerance_defects_beside`] works them out.
///
/// # Errors
/// As [`heal_curve_cusps`].
pub fn heal_curve_cusps_beside(
    body: &Body,
    order: &Order,
    join: Option<&dyn Join>,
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
    let edit = || {
        run_on("heal_curve_cusps", &[("brep", body)], |k| {
            let (mut a, expect_copy, copies, tolerances, max_orig_tol) = {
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
                (a, expect_copy, copies, tolerances, max_orig_tol)
            };
            let edit = edit_brep(k, &mut a, |k, b, scope| {
                kernel_heal_curve_cusps(k, b, scope.env)
            });
            let healed = match healed_or_why(edit)? {
                Ok(Ok(healed)) => healed,
                Ok(Err(why)) => return Ok(Ok(Err(why))),
                Err(e) => return Ok(Err(e)),
            };
            Ok(Ok(Ok((
                a,
                expect_copy,
                healed,
                copies,
                tolerances,
                max_orig_tol,
            ))))
        })
    };
    let needs = |made: &Result<Result<std::result::Result<_, String>>>| match made {
        Ok(Ok(Ok((_, _, healed, _, _, _)))) => CurveCuspHealed::any_changed(healed),
        Ok(Ok(Err(_))) => false,
        Ok(Err(e)) | Err(e) => !answers_at_once(e),
    };
    let call = "heal_curve_cusps";
    let (made, mut ahead) = beside(join, call, body, edit, needs, || {
        Ahead::of(body, call, false)
    });
    // An error from the run is an error only for a body the check fails: a body it passes needs
    // no heal, and is given back as it is.
    let made = match made.and_then(|r| r) {
        Ok(made) => made,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Err(e) => {
            let before = ahead.before(body)?;
            if !before.is_valid() {
                return Err(e);
            }
            report.before = Some(before);
            report.why_not = Some("the body passes the check".into());
            return Ok((None, report));
        }
    };
    let (a, mut expect_copy, healed, copies, tolerances, max_orig_tol) = match made {
        Ok(made) => made,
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
    // check-once: a heal that changed nothing gives back no body, so nothing is checked or proved.
    if !healed.any_changed() {
        report.why_not = Some("no curve cusp could be healed".into());
        return Ok((None, report));
    }
    // The body's check decides whether the healed copy is kept at all, so it runs before either
    // proof: a body it passes is given back as it is, and neither the body's copy nor the healed
    // copy is proved (check-once). A passing body was never kept whatever the proofs said.
    let before = ahead.before(body)?;
    report.before = Some(before.clone());
    if before.is_valid() {
        report.why_not = Some("the body passes the check".into());
        return Ok((None, report));
    }
    let finished = run_on("heal_curve_cusps", &[("brep", body)], |k| {
        let expect = match ahead.expect.take() {
            Some(expect) => expect?,
            None => Expect::of(k, &mut expect_copy)?,
        };
        Ok(Ok(match finish(k, a, expect)? {
            Ok(a) => {
                // Verify post-`finish` (including any UV trims added for closed-solid naming)
                // that no existing or newly created edge/vertex tolerance grew.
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
    // the body fails the check, so an error from the proofs is the caller's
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
        let (mut a, copies, tolerances, max_existing) = {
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
            (a, copies, tolerances, max_existing)
        };
        let healed = match core_heal_periodic_seams(k, &mut a) {
            Ok(h) => h,
            Err(e) if e.is_cancelled() => return Err(e),
            Err(e) => return Ok(Ok(Err(format!("the seam heal failed: {e}")))),
        };
        if healed.healed_faces.is_empty() {
            return Ok(Ok(Ok((a, healed, copies, tolerances, max_existing))));
        }
        let mut expect_copy = {
            let g = body.lock();
            brep_copy_mapped(k, &g)?.0
        };
        let expect = Expect::of(k, &mut expect_copy)?;
        Ok(Ok(match finish(k, a, expect)? {
            Ok(a) => Ok((a, healed, copies, tolerances, max_existing)),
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
    let rec_grew = {
        let g = candidate.lock();
        count_grown_seam_tolerances(&g, &tolerances, max_existing)
    };
    if rec_grew > 0 {
        report.why_not = Some(format!("the seam heal would grow {rec_grew} tolerances"));
        return Ok((None, report));
    }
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

/// What [`heal_face_loops`] found and did.
#[derive(Clone, Debug, PartialEq)]
pub struct FaceLoopReport {
    /// The full check of the body as it came; `None` when no edit was made.
    pub before: Option<CheckReport>,
    /// The full check of the healed copy; `None` when no edit was made.
    pub after: Option<CheckReport>,
    /// Whether the healed copy is the result.
    pub kept: bool,
    /// Loops of no area removed (slits: a loop that runs along each of its edges there and
    /// back, edges no other face uses).
    pub dropped_loops: usize,
    /// Faces whose outer loop was not listed first, and now is.
    pub reordered_faces: usize,
    /// Faces whose loops fail the check, left as they were, each with why.
    pub refused: Vec<String>,
    /// Why the healed copy was not kept, when it was not.
    pub why_not: Option<String>,
}

fn loop_refusal_text(r: LoopRefusal) -> &'static str {
    match r {
        LoopRefusal::OrientationUnknown => {
            "the orientation of a loop of the face could not be computed"
        }
        LoopRefusal::ZeroAreaLoopSharesEdges => "a loop of no area shares edges with other faces",
        LoopRefusal::NoOuterLoop => "no loop of the face runs as an outer loop",
        LoopRefusal::SeveralOuterLoops => "more than one loop of the face runs as an outer loop",
    }
}

/// Heals the face loops the full check refuses as "bad orientation" or "zero area", where an
/// exact edit does it (`solidcore::heal::face_loops`): a slit loop (no area, its edges run
/// there and back and bound no other face) is removed, and a face's one outer loop is put
/// first. No geometry moves and no tolerance changes.
///
/// The heal runs on a copy; the copy is the result only when it meets the result contract of
/// the body as it came, and its full check fails fewer tests than the body's and no kind of test
/// more often. Otherwise `None`, with why.
///
/// # Errors
///
/// [`Error::Argument`] for an `order` not matching `body`; [`Error::Cancelled`] when stopped;
/// those of [`Body::check`], copy, or record conversion.
pub fn heal_face_loops(body: &Body, order: &Order) -> Result<(Option<HealedBody>, FaceLoopReport)> {
    let mut report = FaceLoopReport {
        before: None,
        after: None,
        kept: false,
        dropped_loops: 0,
        reordered_faces: 0,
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
    let made = run_on("heal_face_loops", &[("brep", body)], |k| {
        let (mut a, copies) = {
            let g = body.lock();
            let (a, map) = brep_copy_mapped(k, &g)?;
            let Some(copies) = copies_of(&map, &order.faces, EntityRef::Face, |e| match e {
                EntityRef::Face(f) => Some(f),
                _ => None,
            }) else {
                return Ok(Err(Error::Exception));
            };
            (a, copies)
        };
        let healed = match core_heal_face_loops(k, &mut a) {
            Ok(h) => h,
            Err(e) if e.is_cancelled() => return Err(e),
            Err(e) => return Ok(Ok(Err(format!("the loop heal failed: {e}")))),
        };
        if !healed.edited() {
            return Ok(Ok(Ok((a, healed, copies))));
        }
        let mut expect_copy = {
            let g = body.lock();
            brep_copy_mapped(k, &g)?.0
        };
        let expect = Expect::of(k, &mut expect_copy)?;
        Ok(Ok(match finish(k, a, expect)? {
            Ok(a) => Ok((a, healed, copies)),
            Err(e) => Err(format!("the healed copy fails the result contract: {e:?}")),
        }))
    });
    let (healed_brep, healed, copies) = match made.and_then(|r| r)? {
        Ok(made) => made,
        Err(why) => {
            report.why_not = Some(why);
            return Ok((None, report));
        }
    };
    report.dropped_loops = healed.dropped_loops.iter().map(|&(_, n)| n).sum();
    report.reordered_faces = healed.reordered_faces.len();
    report.refused = healed
        .refused_faces
        .iter()
        .map(|&(_, r)| format!("face left: {}", loop_refusal_text(r)))
        .collect();
    if !healed.edited() {
        report.why_not = Some("no face loop could be healed".into());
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
    // the heal removes and creates no face: each face of the copy is one of the body's
    let source: BTreeMap<_, usize> = copies.iter().enumerate().map(|(ii, &c)| (c, ii)).collect();
    let face_source = healed_order
        .faces
        .iter()
        .map(|f| source.get(f).copied())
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

    /// #39522 (review): an invariant of the kernel that did not hold in the edit of the cusp heal
    /// reaches the caller, and as a defect; a refusal of the body does not.
    #[test]
    fn a_defect_of_the_cusp_heals_edit_goes_out() {
        use solidcore::error::topology::TopologyFailure;
        use solidcore::SolidError;
        let (operation, reason) = ("test", "a trim lost its edge");
        let defect = SolidError::PortInvariant { operation, reason };
        assert!(super::goes_out(&defect));
        assert!(crate::error::status(defect).is_own_defect());
        // and so does a typed failure of the topology that is the kernel's own, also as a cause
        let why = "a loop lost its edge";
        let typed = SolidError::topology("test", TopologyFailure::Defect { why });
        let caused = SolidError::failed_after("test", "the edit failed", typed.clone());
        for defect in [typed, caused] {
            assert!(super::goes_out(&defect));
            let (kind, by) = (defect.kind(), defect.operation());
            let said = super::as_it_goes_out(defect).unwrap();
            assert!(
                said.is_own_defect() && said.to_string().contains(why),
                "{said}"
            );
            // (as the kernel classed it, and not as a broken invariant of the conversion)
            assert!(
                matches!(said, crate::Error::Invariant { class, operation, .. } if (class, operation) == (kind, by)),
                "{said:?}"
            );
        }
        let stop = SolidError::cancelled("test");
        assert_eq!(super::as_it_goes_out(stop.clone()).unwrap_err(), stop);
        assert!(super::goes_out(&SolidError::cancelled("test")));
        assert!(!super::goes_out(&SolidError::InvalidInput {
            operation,
            reason
        }));
    }

    /// #40645 (review): the branch the heal takes for the outcome of its edit. With only a stop let
    /// out there, the defect comes back as the words of a heal that could not run.
    #[test]
    fn a_defect_is_the_answer_of_the_cusp_heals_run() {
        use super::healed_or_why;
        use solidcore::error::topology::TopologyFailure;
        use solidcore::SolidError;
        let why = "a loop lost its edge";
        let defect = SolidError::topology("test", TopologyFailure::Defect { why });
        let said = healed_or_why::<()>(Err(defect)).unwrap().unwrap_err();
        assert!(
            said.is_own_defect() && said.to_string().contains(why),
            "{said}"
        );
        // a refusal of the body is a heal that could not run, said in words
        let refusal = SolidError::InvalidInput {
            operation: "test",
            reason: "no such edge",
        };
        let words = healed_or_why::<()>(Err(refusal)).unwrap().unwrap();
        assert!(
            words
                .as_ref()
                .is_err_and(|w| w.starts_with("the cusp heal failed: ")),
            "{words:?}"
        );
        let stop = SolidError::cancelled("test");
        assert_eq!(healed_or_why::<()>(Err(stop.clone())).unwrap_err(), stop);
        assert_eq!(healed_or_why(Ok(3)).unwrap().unwrap(), Ok(3));
    }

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
}

#[cfg(test)]
mod beside_tests {
    use super::{beside, Ahead, Body, Join};
    use crate::fuel::Fuel;
    use crate::Error;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Runs `here`, then `there` (`there_first`: the other way round), on the caller's thread.
    struct InTurn {
        there_first: bool,
    }

    impl Join for InTurn {
        fn join(&self, here: &mut dyn FnMut(), there: &mut (dyn FnMut() + Send)) {
            if self.there_first {
                there();
                here();
            } else {
                here();
                there();
            }
        }
    }

    /// Ten units of work ahead, each done only while the work is not stopped; marks what it made.
    fn ahead(done: &AtomicUsize) -> Ahead {
        for _ in 0..10 {
            if crate::cancel::is_cancelled() {
                break;
            }
            done.fetch_add(1, Ordering::Relaxed);
        }
        Ahead {
            check: Some(Err(Error::Exception)),
            expect: None,
        }
    }

    fn unit_box() -> Body {
        crate::make_box([0.0; 3], [1.0; 3]).unwrap()
    }

    fn run(there_first: bool, needed: bool) -> (usize, bool) {
        run_with(there_first, needed, |_| {})
    }

    /// `edit` on the box the heal would be of, with ten units of work ahead beside it.
    fn run_with(there_first: bool, needed: bool, edit: impl FnOnce(&Body)) -> (usize, bool) {
        let done = AtomicUsize::new(0);
        let join = InTurn { there_first };
        let body = unit_box();
        let (made, worked) = beside(
            Some(&join as &dyn Join),
            "heal_tolerance_defects",
            &body,
            || {
                edit(&body);
                Ok(7)
            },
            |_| needed,
            || ahead(&done),
        );
        assert_eq!(made.ok(), Some(7));
        (done.load(Ordering::Relaxed), worked.check.is_some())
    }

    #[test]
    fn work_ahead_that_the_edit_does_not_need_is_stopped_and_dropped() {
        // the edit first: the work ahead is stopped before its first unit
        assert_eq!(run(false, false), (0, false));
        // the work ahead first: done, but dropped
        assert_eq!(run(true, false), (10, false));
    }

    #[test]
    fn work_ahead_that_the_edit_needs_is_kept() {
        assert_eq!(run(false, true), (10, true));
        assert_eq!(run(true, true), (10, true));
    }

    /// Work ahead would spend a fuel tank of its own, so a call with a limit has none.
    #[test]
    fn a_heal_with_a_fuel_limit_has_nothing_worked_out_ahead() {
        let limited = |fuel| crate::fuel::within(fuel, || run(true, true));
        assert_eq!(limited(Fuel::Limit(1_000_000)), (0, false));
        assert_eq!(limited(Fuel::Unlimited), (10, true));
    }

    #[test]
    fn work_ahead_is_dropped_where_the_body_was_written_to_meanwhile() {
        let write = |body: &Body| {
            let mut b = body.lock();
            let e = b.edge_list()[0];
            let _ = b.edge_mut(e).unwrap();
        };
        assert_eq!(run_with(true, true, write), (10, false));
        let read = |body: &Body| assert!(body.check(super::CheckLevel::All).unwrap().is_valid());
        assert_eq!(run_with(true, true, read), (10, true));
    }

    /// Runs `there` on a thread of its own.
    struct OnAThread;

    impl Join for OnAThread {
        fn join(&self, here: &mut dyn FnMut(), there: &mut (dyn FnMut() + Send)) {
            std::thread::scope(|s| {
                s.spawn(there);
                here();
            });
        }
    }

    /// Inside another kernel call the heals are refused, also where their check, made on a thread
    /// that is in no call, passes the body.
    #[test]
    fn a_heal_inside_a_kernel_call_is_refused_with_work_beside_it_too() {
        let (record, _) = unit_box().to_record().unwrap();
        let (body, order) = Body::from_record(&record, true).unwrap();
        let join = Some(&OnAThread as &dyn Join);
        let refused = crate::session::run("a call around the heals", |_| {
            Ok(Some((
                super::heal_tolerance_defects_beside(&body, &order, join).err(),
                super::heal_curve_cusps_beside(&body, &order, join).err(),
            )))
        });
        let reentered = || Some(Error::Reentered);
        assert_eq!(refused, Ok(Some((reentered(), reentered()))));
    }

    #[test]
    fn a_body_the_check_passes_has_no_proof_worked_out_ahead() {
        let body = unit_box();
        for held in [true, false] {
            let worked = Ahead::of(&body, "heal_tolerance_defects", held);
            assert!(matches!(&worked.check, Some(Ok(c)) if c.is_valid()));
            assert!(worked.expect.is_none());
        }
    }

    #[test]
    fn without_a_join_nothing_is_worked_out_ahead() {
        let done = AtomicUsize::new(0);
        let (made, worked) = beside(
            None,
            "heal_tolerance_defects",
            &unit_box(),
            || Ok(7),
            |_| true,
            || ahead(&done),
        );
        assert_eq!(made.ok(), Some(7));
        assert_eq!(
            (done.load(Ordering::Relaxed), worked.check.is_some()),
            (0, false)
        );
    }
}
