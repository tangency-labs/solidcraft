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

use solidcore_record::brep::{Curve2, Edge, Loop, Surface};

use crate::body::Body;
use crate::history::{BodyHistory as _, Change, EdgeOrigin, EdgeProv, FaceOrigin, FaceProv, History};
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
pub use solidcraft_kernel_api::op_values::{CurveCuspHeal, EdgeRebuild, GapRepair, LoopHeal, SeamHeal, SlitHeal, ToleranceHeal};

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
    heal_given_check_ahead(body, own, None, &mut None)
}

/// What solidcore-ops' tolerance heal of a body's form gave ([`heal_ahead`]).
pub(crate) struct OpsHeal(solidcore_ops::Result<(Option<solidcore_ops::heal::HealedBody>, solidcore_ops::heal::HealReport)>);

/// solidcore-ops' tolerance heal of `body`'s form, as [`heal_given_check`] runs it (under this
/// thread's token): for a caller that runs it ahead, beside SMLib's check of the body, and
/// hands it to [`heal_given_check_ahead`]. `None` for a body with no form.
pub(crate) fn heal_ahead(body: &Body) -> Option<OpsHeal> {
    heal_ahead_unless(body, None)
}

/// [`heal_ahead`], stopped also by `unneeded`: a caller that runs it ahead stops it there once it
/// knows the heal will not be asked for, rather than waiting for it. Stopped before it starts, it
/// does not make the body's form either (making it cannot be stopped).
pub(crate) fn heal_ahead_unless(body: &Body, unneeded: Option<&solidcore_ops::cancel::CancelToken>) -> Option<OpsHeal> {
    if unneeded.is_some_and(solidcore_ops::cancel::CancelToken::is_cancelled) {
        return None;
    }
    let form = match body.ops_body_as_read()? {
        Ok(form) => form,
        Err(e) => return Some(OpsHeal(Err(e))),
    };
    let (ops, order) = &*form;
    let heal = || solidcore_ops::heal::heal_tolerance_defects_beside(ops, order, join_unless(unneeded));
    Some(OpsHeal(match stop_also(unneeded) {
        Some(token) => solidcore_ops::cancel::within(&token, heal),
        None => heal(),
    }))
}

/// [`heal_ahead`], stopped once it makes more changes than `most`, which its caller would not take.
fn heal_within(body: &Body, most: solidcore_ops::heal::Most) -> Option<OpsHeal> {
    let form = match body.ops_body_as_read()? {
        Ok(form) => form,
        Err(e) => return Some(OpsHeal(Err(e))),
    };
    let (ops, order) = &*form;
    let heal = || solidcore_ops::heal::heal_tolerance_defects_within(ops, order, most);
    Some(OpsHeal(match stop_also(None) {
        Some(token) => solidcore_ops::cancel::within(&token, heal),
        None => heal(),
    }))
}

/// This thread's stop, joined with `also` where given.
fn stop_also(also: Option<&solidcore_ops::cancel::CancelToken>) -> Option<solidcore_ops::cancel::CancelToken> {
    match (also, solidcraft_smlib::stop::token()) {
        (Some(also), Some(token)) => Some(also.either(&token)),
        (Some(also), None) => Some(also.clone()),
        (None, token) => token,
    }
}

/// [`heal_given_check`], taking solidcore-ops' heal of the body's form from `ahead` where the
/// caller ran it ([`heal_ahead`]): it is a function of the record alone, as it runs on a form of its
/// own as the record gives it ([`Body::ops_body_as_read`]), whatever was asked of the body's shared
/// form meanwhile (#45447), so the heal decides as it would have.
pub(crate) fn heal_given_check_ahead(
    body: &Body,
    own: Option<&CheckFailure>,
    ahead: Option<OpsHeal>,
    cusps: &mut Option<OpsCusps>,
) -> Result<Option<(Body, ToleranceHeal)>> {
    // Tried on this record before, deciding on the same check, and nothing kept: the heal is a
    // function of the record and that check (`crate::validation::Known`).
    if let Some(heal) = crate::validation::tried(body).tolerance.filter(|h| h.on == crate::validation::decided_on(body, own)) {
        return heal.untaken.again();
    }
    let healed = tolerance_heal_of(body, own, ahead, None, cusps);
    if let Some(untaken) = crate::validation::Untaken::of(&healed).filter(|_| crate::validation::settled(body)) {
        let on = crate::validation::decided_on(body, own);
        crate::validation::know(body, |k| k.tried.tolerance = Some(crate::validation::Heal { untaken, on }));
    }
    healed
}

/// [`heal_given_check`], run: with `most`, `None` also where the heal makes more changes than that.
fn tolerance_heal_of(
    body: &Body,
    own: Option<&CheckFailure>,
    ahead: Option<OpsHeal>,
    most: Option<solidcore_ops::heal::Most>,
    cusps: &mut Option<OpsCusps>,
) -> Result<Option<(Body, ToleranceHeal)>> {
    // a caller that ran the heal beside its check has a core free for the cusp heal too
    let beside = ahead.is_some();
    let Some(OpsHeal(healed)) = ahead.or_else(|| most.map_or_else(|| heal_ahead(body), |most| heal_within(body, most))) else {
        return Ok(None);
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
    // The cusp heal of the healed body's form, which comes next where this heal is kept and
    // its check still fails, runs beside that check: it reads only the form, which the check
    // (on its own copy of SMLib's form) never reads, and says nothing itself.
    // It is stopped, and dropped, as soon as the check shows it will not be asked for: the
    // healed body passes, or this heal is not kept.
    let mut checked = None;
    let mut next = None;
    if beside {
        let unneeded = solidcore_ops::cancel::CancelToken::new();
        crate::par::join_beside(
            || {
                let check = crate::validation::failing_check(&out);
                let needed = match &check {
                    Ok(c) => match c.clone().gate() {
                        Ok(Some(failing)) => {
                            worse(before, Some(&failing)).is_none() && own.is_none_or(|own| worse_than(own, Some(&failing)).is_none())
                        }
                        _ => false,
                    },
                    Err(_) => false,
                };
                if !needed {
                    unneeded.cancel();
                }
                checked = Some(check);
            },
            || next = cusps_ahead(&out, &unneeded),
        );
        if unneeded.is_cancelled() {
            next = None;
        }
    }
    let checked = checked.unwrap_or_else(|| crate::validation::failing_check(&out));
    let check = checked.and_then(crate::validation::Checked::gate).map_err(|e| match e {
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
        face_source: healed.face_source,
        check,
    };
    *cusps = next;
    Ok(Some((out, heal)))
}

/// The most tolerance, mm, the kernel may hold at a side [`heal_narrow_sides`] takes, or beside an edge
/// [`heal_short_edges`] does (0.1 mm in the record): a file whose edges lie further off their faces than that covers, about a fortieth of a
/// millimetre, has a fault to be seen and repaired. Smaller parts are held to less: the tolerance has
/// to stay clear of every other vertex and of each edge's far end.
const MOST_AT_A_NARROW_SIDE: f64 = 0.05;

/// What [`heal_narrow_sides`] did.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct NarrowSideHeal {
    /// The sides made one edge, each by its face in the body as it was.
    pub sides: Vec<solidcore_ops::narrow_sides::NarrowSide>,
    /// For each face of the healed body, the face of the body as it was.
    pub face_source: Vec<usize>,
    /// What SMLib's check of the healed body still fails, if anything.
    pub check: Option<CheckFailure>,
}

impl NarrowSideHeal {
    /// The heal in a line, for the import's note.
    pub(crate) fn summary(&self) -> String {
        let most = |of: fn(&solidcore_ops::narrow_sides::NarrowSide) -> f64| self.sides.iter().map(of).fold(0.0, f64::max);
        let (width, gap, tolerance) = (most(|s| s.width), most(|s| s.gap), most(|s| s.tolerance));
        let what = match self.sides.len() {
            1 => format!("a side at most {width:.2e} mm wide, with an edge up to {gap:.2e} mm off its face, made one edge"),
            n => format!("{n} sides at most {width:.2e} mm wide, with edges up to {gap:.2e} mm off their faces, each made one edge"),
        };
        format!("{what} (the edges that meet there hold up to {tolerance:.2e} mm now)")
    }
}

/// `body` with each of its narrow sides made one edge: a side a few thousandths of a millimetre wide
/// whose edge lies off a face beside it by more than half its length, so that the check refuses the
/// edge ([`solidcore_ops::narrow_sides`], issue #42563). The edges at the side's corners are given the
/// tolerance their gaps ask for, and [`heal_tolerance_defects`] then does the rest. `own` is what the
/// check of `body` fails. `None` where the body has no such side, and unless the result is better than
/// `own` at every kind of test, exactly those sides went and no other edge, and the wider edges are
/// proved clear of the rest.
///
/// # Errors
/// As [`heal_tolerance_defects`].
pub(crate) fn heal_narrow_sides(body: &Body, own: &CheckFailure) -> Result<Option<(Body, NarrowSideHeal)>> {
    let Some(form) = body.ops_body() else { return Ok(None) };
    let (ops, order) = &*form;
    let widened = stoppable(|| solidcore_ops::narrow_sides::widened(body.record(), ops, order, &too_short(own), MOST_AT_A_NARROW_SIDE))?;
    let Some((record, sides)) = widened else { return Ok(None) };
    let wide = Body::from_record(record)?.with_color(body.color()).inherit_regularization_protection(body);
    // Two edges of each side squeezed and the side collapsed: a heal that does more is refused below,
    // so it stops there. A large part with many defects of its own waited for all of it (#43399).
    let most = solidcore_ops::heal::Most { squeezed: 2 * sides.len(), collapsed: sides.len() };
    let Some((healed, heal)) = tolerance_heal_of(&wide, None, None, Some(most), &mut None)? else { return Ok(None) };
    let gone: Vec<usize> = (0..body.face_count()).filter(|f| !heal.face_source.contains(f)).collect();
    // (a hairpin folded or a piece cut out is an edit the heal of `body` itself did not keep)
    let more = heal.squeezed_edges > 2 * sides.len() || heal.folded_hairpins > 0 || heal.cut_pieces > 0;
    if gone != sides.iter().map(|s| s.face).collect::<Vec<_>>() || more {
        log::debug!(target: "repair", "narrow sides not made one edge: faces gone {gone:?}, {}, sides {sides:?}", heal.summary());
        return Ok(None);
    }
    if let Some(why) = worse_than(own, heal.check.as_ref()) {
        log::debug!(target: "repair", "narrow sides not made one edge: {why}");
        return Ok(None);
    }
    let Some(form) = healed.ops_body() else { return Ok(None) };
    if !stoppable(|| solidcore_ops::narrow_sides::stay_clear(&form.0, &sides))? {
        log::debug!(target: "repair", "narrow sides not made one edge: a widened edge or vertex may reach something else");
        return Ok(None);
    }
    Ok(Some((healed, NarrowSideHeal { sides, face_source: heal.face_source, check: heal.check })))
}

/// The edges the check refuses as shorter than their tolerance.
fn too_short(own: &CheckFailure) -> Vec<u32> {
    own.tests.iter().filter(|t| t.name.starts_with("SmEdge::Test #7 ")).flat_map(|t| t.edges.iter().copied()).collect()
}

/// [`heal_tolerance_defects`] of `record`, which is `body`'s with some tolerances raised.
fn heal_widened(body: &Body, record: solidcore_record::brep::Brep) -> Result<Option<(Body, ToleranceHeal)>> {
    let wide = Body::from_record(record)?.with_color(body.color()).inherit_regularization_protection(body);
    heal_tolerance_defects(&wide)
}

/// What [`heal_short_edges`] did.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ShortEdgeHeal {
    /// The edges made a vertex.
    pub edges: Vec<solidcore_ops::short_edges::ShortEdge>,
    /// For each face of the healed body, the face of the body as it was.
    pub face_source: Vec<usize>,
    /// What SMLib's check of the healed body still fails, if anything.
    pub check: Option<CheckFailure>,
}

impl ShortEdgeHeal {
    /// The heal in a line, for the import's note.
    pub(crate) fn summary(&self) -> String {
        let most = |of: fn(&solidcore_ops::short_edges::ShortEdge) -> f64| self.edges.iter().map(of).fold(0.0, f64::max);
        let (length, gap, tolerance) = (most(|e| e.length), most(|e| e.gap), most(|e| e.tolerance));
        let what = match self.edges.len() {
            1 => format!("an edge at most {length:.2e} mm long made a point"),
            n => format!("{n} edges at most {length:.2e} mm long each made a point"),
        };
        format!("{what} (the edges that meet there lie up to {gap:.2e} mm off their faces and need up to {tolerance:.2e} mm of tolerance)")
    }
}

/// `body` with each short edge made a vertex that [`heal_tolerance_defects`] left because an edge beside
/// it holds too little for its end to move ([`solidcore_ops::short_edges`], issue #42664): those edges
/// are given the tolerance their gaps and the move ask for, and the heal does the rest. `own` is what
/// the check of `body` fails. `None` where the body has no such edge, and unless the result is better
/// than `own` at every kind of test, exactly those edges went and no face, and the wider edges are
/// proved clear of the rest.
///
/// # Errors
/// As [`heal_tolerance_defects`].
pub(crate) fn heal_short_edges(body: &Body, own: &CheckFailure) -> Result<Option<(Body, ShortEdgeHeal)>> {
    let Some(form) = body.ops_body() else { return Ok(None) };
    let (ops, order) = &*form;
    let widened = stoppable(|| solidcore_ops::short_edges::widened(body.record(), ops, order, &too_short(own), MOST_AT_A_NARROW_SIDE))?;
    let Some((record, edges)) = widened else { return Ok(None) };
    let Some((healed, heal)) = heal_widened(body, record)? else { return Ok(None) };
    let only = heal.squeezed_edges == edges.len() && heal.folded_hairpins == 0 && heal.cut_pieces == 0;
    if healed.face_count() != body.face_count() || !only {
        log::debug!(target: "repair", "short edges not made a point: {}, edges {edges:?}", heal.summary());
        return Ok(None);
    }
    if let Some(why) = worse_than(own, heal.check.as_ref()) {
        log::debug!(target: "repair", "short edges not made a point: {why}");
        return Ok(None);
    }
    let Some(form) = healed.ops_body() else { return Ok(None) };
    // (as many edges could have gone with another in the place of one of these)
    if !stoppable(|| solidcore_ops::short_edges::made_vertices(&form.0, &edges))? {
        log::debug!(target: "repair", "short edges not made a point: another edge went in the place of one of {edges:?}");
        return Ok(None);
    }
    if !stoppable(|| solidcore_ops::short_edges::stay_clear(&form.0, &edges))? {
        log::debug!(target: "repair", "short edges not made a point: a widened edge or vertex may reach something else");
        return Ok(None);
    }
    Ok(Some((healed, ShortEdgeHeal { edges, face_source: heal.face_source, check: heal.check })))
}

/// `run` under the token over this thread's work, its errors as a heal's.
fn stoppable<T>(run: impl FnOnce() -> solidcore_ops::Result<T>) -> Result<T> {
    let made = match solidcraft_smlib::stop::token() {
        Some(token) => solidcore_ops::cancel::within(&token, run),
        None => run(),
    };
    made.map_err(|e| match e {
        solidcore_ops::Error::Cancelled => KernelError::Heal(HealFailure::Stopped),
        solidcore_ops::Error::Internal(m) => KernelError::Internal(format!("heal: {m}")),
        _ if stopped() => KernelError::Heal(HealFailure::Stopped),
        e => KernelError::Heal(HealFailure::CouldNotRun(e.to_string())),
    })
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
    heal_curve_cusps_given_check_ahead(body, own, None)
}

/// Runs the work solidcore-ops' heals hand back beside their own ([`crate::par::join_beside`]):
/// their check of the body and the proof of their result's expectation, beside their edit.
struct JoinBeside;

impl solidcore_ops::heal::Join for JoinBeside {
    fn join(&self, here: &mut dyn FnMut(), there: &mut (dyn FnMut() + Send)) {
        crate::par::join_beside(here, there);
    }
}

/// The join a heal runs its own check and proof beside its edit with: [`JoinBeside`] only for a
/// heal run ahead, which its caller stops once `unneeded` (the import's one solid); every other
/// heal runs them in turn on its own thread, so a file of many solids starts no more threads.
fn join_unless(unneeded: Option<&solidcore_ops::cancel::CancelToken>) -> Option<&'static dyn solidcore_ops::heal::Join> {
    unneeded.map(|_| &JoinBeside as &dyn solidcore_ops::heal::Join)
}

/// solidcore-ops' curve-cusp heal of a body's form, and the form it ran on ([`cusps_ahead`]).
pub(crate) struct OpsCusps(
    crate::body::OpsForm,
    solidcore_ops::Result<(Option<solidcore_ops::heal::HealedBody>, solidcore_ops::heal::CurveCuspReport)>,
);

/// solidcore-ops' curve-cusp heal of `body`'s form, as [`heal_curve_cusps_given_check`] runs it
/// (under this thread's token), for a caller that runs it ahead. `None` for a body with no form,
/// and where `unneeded` is already stopped (as [`heal_ahead_unless`]).
fn cusps_ahead(body: &Body, unneeded: &solidcore_ops::cancel::CancelToken) -> Option<OpsCusps> {
    if unneeded.is_cancelled() {
        return None;
    }
    let form = body.ops_body()?;
    let healed = cusps_of(&form, Some(unneeded));
    Some(OpsCusps(form, healed))
}

fn cusps_of(
    form: &crate::body::OpsForm,
    unneeded: Option<&solidcore_ops::cancel::CancelToken>,
) -> solidcore_ops::Result<(Option<solidcore_ops::heal::HealedBody>, solidcore_ops::heal::CurveCuspReport)> {
    let (ops, order) = &**form;
    let heal = || solidcore_ops::heal::heal_curve_cusps_beside(ops, order, join_unless(unneeded));
    match stop_also(unneeded) {
        Some(token) => solidcore_ops::cancel::within(&token, heal),
        None => heal(),
    }
}

/// [`heal_curve_cusps_given_check`], taking solidcore-ops' heal from `ahead` where it ran on
/// this very form ([`cusps_ahead`]): it is a function of the form alone.
pub(crate) fn heal_curve_cusps_given_check_ahead(
    body: &Body,
    own: Option<&CheckFailure>,
    ahead: Option<OpsCusps>,
) -> Result<Option<(Body, CurveCuspHeal)>> {
    // As [`heal_given_check`]: tried on this record and check before, and nothing kept.
    if let Some(heal) = crate::validation::tried(body).cusps.filter(|h| h.on == crate::validation::decided_on(body, own)) {
        return heal.untaken.again();
    }
    let healed = curve_cusp_heal_of(body, own, ahead);
    if let Some(untaken) = crate::validation::Untaken::of(&healed).filter(|_| crate::validation::settled(body)) {
        let on = crate::validation::decided_on(body, own);
        crate::validation::know(body, |k| k.tried.cusps = Some(crate::validation::Heal { untaken, on }));
    }
    healed
}

/// [`heal_curve_cusps_given_check`], run.
fn curve_cusp_heal_of(body: &Body, own: Option<&CheckFailure>, ahead: Option<OpsCusps>) -> Result<Option<(Body, CurveCuspHeal)>> {
    let Some(form) = body.ops_body() else {
        return Ok(None);
    };
    let healed = match ahead {
        Some(OpsCusps(ran_on, healed)) if std::sync::Arc::ptr_eq(&ran_on, &form) => healed,
        _ => cusps_of(&form, None),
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
        face_source: healed.face_source,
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
    let repaired = repair_bad_gaps_exempt(body, max_gap, own, &[]);
    let tried = match &repaired {
        Ok(GapRepairOutcome::Unchanged { refused }) => Some(Ok(refused.clone())),
        Ok(GapRepairOutcome::Healed(..)) | Err(KernelError::Heal(HealFailure::Stopped) | KernelError::Internal(_)) => None,
        Err(e) => Some(Err(e.clone())),
    };
    if let Some(tried) = tried.filter(|_| crate::validation::settled(body)) {
        let on = crate::validation::decided_on(body, own);
        crate::validation::know(body, |k| k.gaps.push((max_gap.to_bits(), on, tried)));
    }
    repaired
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
    // The repair only removes faces: one that was not proved is no more proved now (#38550).
    let was = body.unchecked_faces();
    let unchecked = repaired.face_source.iter().enumerate().filter(|(_, source)| was.contains(source)).map(|(face, _)| face).collect();
    let out = Body::from_smlib_record_unchecked(repaired.record, unchecked)?.with_color(body.color()).inherit_regularization_protection(body);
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
    Ok(GapRepairOutcome::Healed(Box::new(out), gap_repair, repaired.face_source))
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
    let healed = periodic_seam_heal_of(body, own);
    let untaken = match &healed {
        Ok(SeamHealOutcome::Unchanged) => Some(crate::validation::Untaken::NotKept),
        Ok(SeamHealOutcome::Healed(..)) => None,
        Err(e) => crate::validation::Untaken::of::<()>(&Err(e.clone())),
    };
    if let Some(untaken) = untaken.filter(|_| crate::validation::settled(body)) {
        let on = crate::validation::decided_on(body, own);
        crate::validation::know(body, |k| k.tried.seams = Some(crate::validation::Heal { untaken, on }));
    }
    healed
}

/// [`heal_periodic_seams`], run.
fn periodic_seam_heal_of(body: &Body, own: Option<&CheckFailure>) -> Result<SeamHealOutcome> {
    if let Some(check) = own
        && !has_periodic_seam_failure(check)
    {
        return Ok(SeamHealOutcome::Unchanged);
    }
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
        face_source: healed.face_source,
        check,
    };
    Ok(SeamHealOutcome::Healed(Box::new(out), seam_heal))
}

/// Where pcurve `c` starts and ends: its end control points where its knots are clamped there.
fn pcurve_ends(c: &Curve2) -> Option<[[f64; 2]; 2]> {
    let [t0, t1] = c.interval()?;
    let (knots, first, last) = match c {
        Curve2::Spline { knots, points } => (knots, *points.first()?, *points.last()?),
        Curve2::RationalSpline { knots, homogeneous } => {
            let at = |h: &[f64; 3]| [h[0] / h[2], h[1] / h[2]];
            (knots, at(homogeneous.first()?), at(homogeneous.last()?))
        }
    };
    let clamped = |end: Option<&f64>, t: f64| end.is_some_and(|k| k.to_bits() == t.to_bits());
    Some([
        if clamped(knots.first(), t0) { first } else { solidcore_ops::pcurve::eval(c, t0)? },
        if clamped(knots.last(), t1) { last } else { solidcore_ops::pcurve::eval(c, t1)? },
    ])
}

/// Whether a free-form face of `body` has a loop that winds round its surface: followed in
/// (u, v) it ends a period from where it starts, as only a face with no seam edge has one. Read
/// from the record alone, so it costs an ordinary body next to nothing.
fn winds_round_a_spline(body: &Body) -> bool {
    body.kernel_record().faces.iter().any(|f| {
        if !matches!(f.parameters(), Surface::Spline { .. } | Surface::RationalSpline { .. }) {
            return false;
        }
        let half = f.domain.map(|[a, b]| (b - a) / 2.0);
        f.loops.iter().any(|l| {
            let Loop::Edges { edges } = l else { return false };
            let mut went = [0.0; 2];
            for e in edges {
                let Some([a, b]) = pcurve_ends(&e.pcurve) else { return false };
                let sign = if e.forward { 1.0 } else { -1.0 };
                went[0] += sign * (b[0] - a[0]);
                went[1] += sign * (b[1] - a[1]);
            }
            went[0].abs() > half[0] || went[1].abs() > half[1]
        })
    })
}

/// `body` with the seams its closed free-form faces need, for an operation that intersects it:
/// `None` when it lacks none and is to be taken as it is. The history of the body given is over
/// `[body]`: every face kept, every edge kept or a piece of one, the seams new.
///
/// SMLib tells the inside of a closed face from its outside by its seam. Without one it takes
/// the wrong region and may give a closed body that passes its check with a wrong volume.
///
/// # Errors
/// [`KernelError::Invalid`] where a face lacks its seam and none can be put in; a stopped or
/// failed check or heal.
pub(crate) fn with_missing_seams(body: &Body) -> Result<Option<Body>> {
    if body.is_mesh() || !winds_round_a_spline(body) {
        return Ok(None);
    }
    // The check tests a loop's ends first, and stops there where a winding loop's do not meet in
    // (u, v); only past that does it look for the seam itself.
    let lacks_a_seam = |c: &CheckFailure| {
        let kinds = ["SmTrimmingTools::Test #1", "SmFace::Test #29", "SmFace::Test #31", "SmFace::Test #36", "SmVertexuse::Test #5"];
        c.tests.iter().filter_map(|t| kind(&t.name)).any(|k| kinds.contains(&k.as_str()))
    };
    if !crate::validation::failing_check(body)?.into_failure().is_some_and(|c| lacks_a_seam(&c)) {
        return Ok(None);
    }
    let refused = || {
        KernelError::Invalid(
            "a closed spline face of the body has no seam edge and none could be added, so the result could be wrong; run Repair on the body first"
                .into(),
        )
    };
    let (seamed, heal) = match heal_periodic_seams(body, None) {
        Ok(SeamHealOutcome::Healed(seamed, heal)) if !heal.check.as_ref().is_some_and(lacks_a_seam) => (*seamed, heal),
        Err(e @ (KernelError::Heal(HealFailure::Stopped) | KernelError::Internal(_))) => return Err(e),
        Ok(_) | Err(_) => return Err(refused()),
    };
    let history = seam_history(body, &seamed, &heal.face_source);
    let sources = std::sync::Arc::new(history.face_sources(&[body]));
    let seamed = seamed.with_checked_history(Some(history), &crate::record::counts(&[body]));
    Ok(Some(seamed.with_face_sources(Some(sources)).inherit_split_lines(&[body])))
}

/// The history over `[body]` of `seamed`, its face `i` the body's `face_source[i]`: an edge on the
/// curve of one of the body's, within its interval, is that edge or a piece of it; any other is
/// a seam put in, and comes from none.
fn seam_history(body: &Body, seamed: &Body, face_source: &[usize]) -> History {
    let (was, now) = (body.record(), seamed.record());
    let origin = |e: &Edge| {
        let slack = 1e-9 * (e.interval[1] - e.interval[0]);
        was.edges
            .iter()
            .position(|o| o.interval[0] <= e.interval[0] + slack && e.interval[1] <= o.interval[1] + slack && o.parameters() == e.parameters())
    };
    let edges = crate::history::edge_faces(now)
        .into_iter()
        .zip(&now.edges)
        .map(|(faces, e)| EdgeProv { faces, origins: origin(e).map(|edge| EdgeOrigin::Edge { operand: 0, edge }).into_iter().collect() })
        .collect();
    let faces = face_source.iter().map(|&face| FaceProv { origins: vec![FaceOrigin::Face { operand: 0, face }], change: Change::Kept }).collect();
    History { operands: 1, faces, edges }
}

/// Whether `check` fails a face loop's orientation tests (`SmTrimmingTools::Test #2–#4`, "unable
/// to compute loop orientation", "bad orientation", "zero area"), which [`heal_face_loops`]
/// looks at. A test it cannot name counts, so the heal still looks.
fn has_loop_failure(check: &CheckFailure) -> bool {
    check.tests.iter().any(|t| match kind(&t.name).as_deref() {
        Some("SmTrimmingTools::Test #2" | "SmTrimmingTools::Test #3" | "SmTrimmingTools::Test #4") | None => true,
        Some(_) => false,
    })
}

/// Whether every test `check` fails is a face loop's orientation test (`SmTrimmingTools::Test
/// #2–#4`), and it fails some.
pub(crate) fn only_loop_failures(check: &CheckFailure) -> bool {
    !check.tests.is_empty()
        && check
            .tests
            .iter()
            .all(|t| matches!(kind(&t.name).as_deref(), Some("SmTrimmingTools::Test #2" | "SmTrimmingTools::Test #3" | "SmTrimmingTools::Test #4")))
}

/// Heals the face loops SMLib's check refuses as running the wrong way or enclosing no area
/// (`SmTrimmingTools::Test #3`, `#4`) where an exact edit does it ([`solidcore_ops::heal::heal_face_loops`]:
/// a slit loop removed, a face's one outer loop put first), keeping the result only when SMLib
/// takes it and its check fails fewer tests and no kind more often, by solidcore-ops' check and
/// by SMLib's own (`own`, else run here). `None` when nothing is kept.
///
/// # Errors
/// As [`heal_tolerance_defects`].
pub(crate) fn heal_face_loops(body: &Body, own: Option<&CheckFailure>) -> Result<Option<(Body, LoopHeal)>> {
    // As [`heal_given_check`]: tried on this record and check before, and nothing kept.
    if let Some(heal) = crate::validation::tried(body).loops.filter(|h| h.on == crate::validation::decided_on(body, own)) {
        return heal.untaken.again();
    }
    let healed = face_loop_heal_of(body, own);
    if let Some(untaken) = crate::validation::Untaken::of(&healed).filter(|_| crate::validation::settled(body)) {
        let on = crate::validation::decided_on(body, own);
        crate::validation::know(body, |k| k.tried.loops = Some(crate::validation::Heal { untaken, on }));
    }
    healed
}

/// [`heal_face_loops`], run.
fn face_loop_heal_of(body: &Body, own: Option<&CheckFailure>) -> Result<Option<(Body, LoopHeal)>> {
    if let Some(check) = own
        && !has_loop_failure(check)
    {
        return Ok(None);
    }
    let Some(form) = body.ops_body() else {
        return Ok(None);
    };
    let (ops, order) = &*form;
    let run = || solidcore_ops::heal::heal_face_loops(ops, order);
    let healed = match solidcraft_smlib::stop::token() {
        Some(token) => solidcore_ops::cancel::within(&token, run),
        None => run(),
    };
    let (healed, report) = healed.map_err(|e| match e {
        solidcore_ops::Error::Cancelled => KernelError::Heal(HealFailure::Stopped),
        solidcore_ops::Error::Internal(m) => KernelError::Internal(format!("face loop heal: {m}")),
        _ if stopped() => KernelError::Heal(HealFailure::Stopped),
        e => KernelError::Heal(HealFailure::CouldNotRun(e.to_string())),
    })?;
    let Some(healed) = healed else {
        log::debug!(target: "repair", "face loop heal not kept: {:?} ({} refused: {:?})", report.why_not, report.refused.len(), report.refused);
        return Ok(None);
    };
    let Some(before) = report.before.as_ref() else {
        log::debug!(target: "repair", "face loop heal not kept: no check of the body decided it");
        return Ok(None);
    };
    let out = Body::from_record(healed.record)?.with_color(body.color()).inherit_regularization_protection(body);
    if let Some(refused) = out.smlib_refusal() {
        log::debug!(target: "repair", "face loop heal not kept: SMLib refuses the healed body: {}", refused.why);
        return Ok(None);
    }
    let check = crate::validation::failing_check(&out).and_then(crate::validation::Checked::gate).map_err(|e| match e {
        e @ KernelError::Internal(_) => e,
        _ if stopped() => KernelError::Heal(HealFailure::Stopped),
        e => KernelError::Heal(HealFailure::CouldNotRun(format!("SMLib's check of the loop-healed body: {e}"))),
    })?;
    if let Some(why) = worse(before, check.as_ref()) {
        log::debug!(target: "repair", "face loop heal not kept: {why}");
        return Ok(None);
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
    if check.is_some()
        && let Some(why) = own.map_or(Some("SMLib's check passes the body".to_string()), |own| worse_than(own, check.as_ref()))
    {
        log::debug!(target: "repair", "face loop heal not kept: {why}");
        return Ok(None);
    }
    let heal = LoopHeal {
        dropped_loops: report.dropped_loops,
        reordered_faces: report.reordered_faces,
        failed: [own.map_or(before.failures, |o| o.failures), check.as_ref().map_or(0, |c| c.failures)],
        face_source: healed.face_source,
        check,
    };
    Ok(Some((out, heal)))
}

/// The body of `record`, a repair of `body` that `what` names, when it is better: SMLib takes it,
/// its check fails fewer tests than `own` (the check of `body`, run here when not given) and no
/// kind of test more often, no edge or corner is held more loosely than the loosest was, and its
/// volume (an open body's area) is the body's within the first (second) of what `slack` allows for
/// the body's own measures. Given with the failed tests before and after, and the check after;
/// otherwise why it is not kept.
///
/// # Errors
/// SMLib's check stopped or broken.
pub(crate) fn kept_if_better(
    body: &Body,
    own: Option<&CheckFailure>,
    record: solidcore_record::brep::Brep,
    what: &str,
    slack: impl FnOnce(&crate::BodyMeasure) -> [f64; 2],
) -> Result<std::result::Result<(Body, [usize; 2], Option<CheckFailure>), String>> {
    let not_kept = |why: String| {
        log::debug!(target: "repair", "{what} not kept: {why}");
        Ok(Err(why))
    };
    let could_not = |of: &str, e: KernelError| match e {
        e @ KernelError::Internal(_) => e,
        _ if stopped() => KernelError::Heal(HealFailure::Stopped),
        e => KernelError::Heal(HealFailure::CouldNotRun(format!("SMLib's check of {of}: {e}"))),
    };
    let checked;
    let own = match own {
        Some(own) => own,
        None => {
            checked = crate::validation::failing_check(body).map(crate::validation::Checked::into_failure).map_err(|e| could_not("the body", e))?;
            match checked.as_ref() {
                Some(own) => own,
                None => return not_kept("the part passes the check as it is".into()),
            }
        }
    };
    let loosest = |r: &solidcore_record::brep::Brep| {
        let edges = r.edges.iter().map(|e| e.tolerance).fold(r.tolerance, f64::max);
        r.vertices.iter().map(|v| v.tolerance).fold(edges, f64::max)
    };
    if loosest(&record) > loosest(body.record()) {
        return not_kept("it holds an edge or a corner more loosely".into());
    }
    let out = match Body::from_record(record) {
        Ok(out) => out.with_color(body.color()).inherit_regularization_protection(body),
        Err(e) => return not_kept(format!("not a body: {e}")),
    };
    if let Some(refused) = out.smlib_refusal() {
        return not_kept(format!("SMLib refuses it: {}", refused.why));
    }
    let check = crate::validation::failing_check(&out).and_then(crate::validation::Checked::gate).map_err(|e| could_not("the repaired body", e))?;
    if let Some(why) = worse_than(own, check.as_ref()) {
        return not_kept(why);
    }
    let (was, now) = match (crate::measure(body), crate::measure(&out)) {
        (Ok(was), Ok(now)) => (was, now),
        (Err(e), _) | (_, Err(e)) => return not_kept(format!("its size could not be measured: {e}")),
    };
    let [volume, area] = slack(&was);
    let (size, was, now, slack) = if body.is_surface() { ("area", was.area, now.area, area) } else { ("volume", was.volume, now.volume, volume) };
    // a size that is no number is not the same
    if !matches!((was - now).abs().partial_cmp(&(slack + 1e-9 * was.abs())), Some(std::cmp::Ordering::Less | std::cmp::Ordering::Equal)) {
        return not_kept(format!("the part's {size} would change from {was:.6} to {now:.6}"));
    }
    let failed = [own.failures, check.as_ref().map_or(0, |c| c.failures)];
    Ok(Ok((out, failed, check)))
}

/// Whether the token over this thread's work is stopped.
pub(crate) fn stopped() -> bool {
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

    /// Only a heal run ahead, under its caller's `unneeded`, starts a thread for its check and
    /// proof: any other heal starts none.
    #[test]
    fn only_a_heal_run_ahead_starts_a_thread_beside_its_edit() {
        let started = |unneeded: Option<&solidcore_ops::cancel::CancelToken>| {
            let Some(join) = join_unless(unneeded) else { return 0 };
            let here = std::thread::current().id();
            let (mut ran, mut there) = (None, None);
            join.join(&mut || ran = Some(std::thread::current().id()), &mut || there = Some(std::thread::current().id()));
            assert_eq!(ran, Some(here));
            usize::from(there.is_some_and(|t| t != here))
        };
        assert_eq!(started(None), 0);
        assert_eq!(started(Some(&solidcore_ops::cancel::CancelToken::new())), 1);
    }

    /// A heal ahead that nobody needs any more when it would start does not make the body's
    /// form, which cannot be stopped.
    #[test]
    fn an_unneeded_heal_ahead_makes_no_form() {
        let v = solidcore_record::Vec3::new;
        let made = crate::box_solid(v(0.0, 0.0, 0.0), v(10.0, 20.0, 30.0)).unwrap();
        let part = Body::from_record(made.record().clone()).unwrap();
        let unneeded = solidcore_ops::cancel::CancelToken::new();
        unneeded.cancel();
        assert!(heal_ahead_unless(&part, Some(&unneeded)).is_none());
        assert!(cusps_ahead(&part, &unneeded).is_none());
        assert!(!part.ops_settled());
        assert!(heal_ahead_unless(&part, Some(&solidcore_ops::cancel::CancelToken::new())).is_some());
        assert!(part.ops_settled());
    }

    /// A heal starts from the part as it was read, though a question asked before made trims on the
    /// shared form and raised an edge tolerance with them (#45447). This part has all its trims, so
    /// the test raises the edge itself.
    #[test]
    fn a_heal_starts_from_the_part_as_read_after_a_question_raised_a_tolerance() {
        use solidcore_record::brep::{Brep, Curve};
        let part = || crate::step_in::tests::hair_step_body(3e-4, 1e-3);
        let healed = |heal: Option<OpsHeal>| heal.expect("the part has a form").0.unwrap().0.expect("healed").record;
        let tolerances = |r: &Brep| r.edges.iter().map(|e| e.tolerance).chain(r.vertices.iter().map(|v| v.tolerance)).collect::<Vec<_>>();
        let read = healed(heal_ahead(&part()));
        assert_eq!((part().face_count(), read.faces.len()), (8, 7), "the riser is healed away");

        let asked = part();
        let form = asked.ops_body().unwrap();
        let on_the_bottom = |c: &Curve| matches!(c, Curve::Line { start, end } if start[2].abs() < 1e-6 && end[2].abs() < 1e-6);
        let edge = form.1.edges[asked.record().edges.iter().position(|e| on_the_bottom(&e.curve)).unwrap()];
        form.0.lock().edge_mut(edge).unwrap().tolerance = 2e-3;
        let (carried, _) = solidcore_ops::heal::heal_tolerance_defects(&form.0, &form.1).unwrap();
        assert_ne!(tolerances(&carried.expect("healed").record), tolerances(&read), "a heal of the shared form carries the raise on");

        let most = solidcore_ops::heal::Most { squeezed: 2, collapsed: 1 };
        for record in [healed(heal_ahead(&asked)), healed(heal_within(&asked, most))] {
            assert_eq!(tolerances(&record), tolerances(&read));
            assert_eq!(record, read);
        }
        assert!(std::sync::Arc::ptr_eq(&form, &asked.ops_body().unwrap()), "the heal's own form is not kept");
        assert_eq!(form.0.lock().edge(edge).unwrap().tolerance, 2e-3, "the heal leaves the shared form as it is");
    }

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
}
