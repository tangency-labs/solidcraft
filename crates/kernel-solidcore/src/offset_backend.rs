//! Shell, offset faces, draft and thicken through SMLib: the body goes to SMLib as its schema 4
//! record, tagged as operand 0, SMLib runs the operation, and the result comes back with SMLib's own
//! history, renumbered into the body's and the result's face and edge order (as
//! `crate::smlib_boolean` does for booleans). Where the evaluation's validation mode checks
//! each step, a result SMLib's own check refuses is an error, never a body
//! (`crate::validation`).
//!
//! SMLib's tags travel through the copies its offset makes, so a shell's inner wall and a
//! thickened sheet's moved copy carry the tag of the face they were made from, and SMLib reads
//! both that face and its copy as pieces of it (Split). Which is which is a matter of where they
//! lie: the copy is the operation's distance from the face, the face itself on it. So a result
//! face farther from its tagged face than half that distance is recorded as its offset
//! ([`FaceOrigin::Offset`]), and its edges as where its faces meet. A face SMLib makes new along
//! a sheet's open edge (a thickened sheet's wall) is recorded as made in place of that edge.

use solidcraft_geom::prelude::*;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use solidcore_record::Vec3;
use solidcore_record::brep::Surface;
use solidcraft_smlib::history::Order;
use solidcraft_smlib::{Brep, Error as SmError, ShellRules};

use crate::body::Body;
use crate::history::{Change, EdgeOrigin, FaceOrigin, History};
use crate::native::{body_from_smlib_ordered, smlib_operand_ordered};
use crate::{KernelError, Result, record};

fn failed(op: &str, what: &str, e: impl crate::Cause) -> KernelError {
    crate::smlib_error(format!("SMLib {op}: {what}"), e)
}

/// The error for SMLib's refusal of `op`, in the words of the operation; `wall` is its wall's
/// thickness, where it has one.
pub(crate) fn refused(op: &str, wall: Option<f64>, e: SmError) -> KernelError {
    crate::failure::translated(e, |e| match e {
        // Offset Face has no wall: what it moves in is the picked face. Both are the room test's
        // answer without its sizes (solidcore-ops' `bare_room`): no cavity shown, which is not a
        // proof that there is none, so they say "may", as `no_room_words` does.
        SmError::NoRoom if op == "offset faces" => KernelError::Invalid(format!(
            "{op}: the face may move in too far: no room could be shown inside the body behind it; try a smaller distance"
        )),
        SmError::NoRoom => {
            KernelError::Invalid(format!("{op}: the wall may be too thick: no room for a cavity could be shown inside the body; try a thinner wall"))
        }
        // Every face moved in past the middle of the solid (#39494).
        SmError::Empty if op == "offset" => {
            KernelError::Failed(format!("{op}: nothing is left of the body when its faces move in that far; use a smaller distance"))
        }
        // How much room the wall needs and how much the kernel found (#27213).
        SmError::WallLeavesNoRoom { wall, needs, deepest, unproved } => KernelError::Invalid(no_room_words(op, wall, needs, deepest, unproved)),
        // The walls just meet: thinner they stay apart, thicker they cross and merge.
        SmError::WallsTouch => {
            let wall = wall.map(|t| format!(" {t} mm")).unwrap_or_default();
            KernelError::Invalid(format!(
                "{op}: the{wall} walls would meet along a line (between a hole and the side, for example), which leaves no solid there; \
                 use a thinner or thicker wall, or move the feature"
            ))
        }
        // A pad's or hole's corner on the edge of its face (#18568).
        SmError::OutlineTouches { at: [x, y, z], .. } => KernelError::Invalid(format!(
            "{op}: a corner of a pad or hole touches the edge of its face at ({x:.4}, {y:.4}, {z:.4}), so the walls offset from them would meet at a point, \
             which the {op} does not build; move the feature clear of the edge"
        )),
        // solidcore's one construction: a face curves tighter than the wall is thick.
        SmError::WallFolds { largest, at } => KernelError::WallFolds { op: op.to_string(), largest, at },
        // A face the drafted face runs into without meeting it, a hole's wall near the side
        // (#19686): the draft trims only the faces around the drafted one.
        SmError::DraftCutsThrough { at: [x, y, z], depth } => KernelError::Invalid(format!(
            "{op}: the drafted face would cut through the face at ({}, {}, {}), which reaches at least {} mm past it \
             without meeting it (a hole's or pocket's wall near the side); a draft only extends or trims the faces around \
             the drafted face: use a smaller draft angle, or move that face farther from the drafted one",
            crate::blend::trimmed_mm(x),
            crate::blend::trimmed_mm(y),
            crate::blend::trimmed_mm(z),
            crate::blend::trimmed_mm(depth)
        )),
        SmError::NoMatch { point } => KernelError::Invalid(format!("{op}: no face at selection point {}", point + 1)),
        SmError::Ambiguous { point } => KernelError::Invalid(format!("{op}: selection point {} is as near to two faces", point + 1)),
        SmError::Unsupported => KernelError::Failed(format!("not supported yet: SMLib {op} for this geometry")),
        // A face the operation cannot handle, named for what it is (a draft's face that is neither
        // a plane nor a cone or cylinder, #18541).
        SmError::Refused(solidcore_ops::Error::Unsupported(why)) => KernelError::Failed(format!("not supported yet: {op}: {why}")),
        // Name limits already certified by the kernel; otherwise offer only qualitative
        // advice. Keep other operations' translations and the source failure code.
        SmError::Refused(solidcore_ops::Error::OffsetRefused { why: solidcore_ops::OffsetRefusal::Collapses { radius, .. }, .. })
        | SmError::RefusedWithDiagnostic {
            refusal: solidcore_ops::Error::OffsetRefused { why: solidcore_ops::OffsetRefusal::Collapses { radius, .. }, .. },
            ..
        } if op == "offset faces" => {
            KernelError::Invalid(format!("{op}: the moved surface would collapse; the distance must be less than {radius} mm in magnitude"))
        }
        SmError::Refused(solidcore_ops::Error::OffsetRefused { why: solidcore_ops::OffsetRefusal::PastSide { largest }, .. })
        | SmError::RefusedWithDiagnostic {
            refusal: solidcore_ops::Error::OffsetRefused { why: solidcore_ops::OffsetRefusal::PastSide { largest }, .. },
            ..
        } if op == "offset faces" => KernelError::Invalid(format!(
            "{op}: the face would move past the curved face beside it; keep the distance below {} mm in magnitude",
            crate::blend::trimmed_mm(largest)
        )),
        SmError::Refused(solidcore_ops::Error::OffsetRefused { why: solidcore_ops::OffsetRefusal::FaceCloses { largest }, .. })
        | SmError::RefusedWithDiagnostic {
            refusal: solidcore_ops::Error::OffsetRefused { why: solidcore_ops::OffsetRefusal::FaceCloses { largest }, .. },
            ..
        } if op == "offset faces" => {
            KernelError::Invalid(format!("{op}: the face would close between its neighbours; keep the distance below {largest} mm in magnitude"))
        }
        SmError::Refused(solidcore_ops::Error::OffsetRefused {
            why:
                why @ (solidcore_ops::OffsetRefusal::FacesApart
                | solidcore_ops::OffsetRefusal::LoopsCross { .. }
                | solidcore_ops::OffsetRefusal::EdgeVanishes { .. }),
            ..
        })
        | SmError::RefusedWithDiagnostic {
            refusal:
                solidcore_ops::Error::OffsetRefused {
                    why:
                        why @ (solidcore_ops::OffsetRefusal::FacesApart
                        | solidcore_ops::OffsetRefusal::LoopsCross { .. }
                        | solidcore_ops::OffsetRefusal::EdgeVanishes { .. }),
                    ..
                },
            ..
        } if op == "offset faces" => KernelError::Invalid(format!("{op}: {why}; a smaller distance may work")),
        // The faces beside the moved one could not be carried on to meet it, or not to make a sound
        // solid: some of a ring's flat's moves after earlier ones (#36429).
        SmError::Refused(solidcore_ops::Error::OffsetRefused {
            why:
                solidcore_ops::OffsetRefusal::LoopGapUncertified
                | solidcore_ops::OffsetRefusal::ReachUncertified
                | solidcore_ops::OffsetRefusal::Unsound { .. },
            ..
        })
        | SmError::RefusedWithDiagnostic {
            refusal:
                solidcore_ops::Error::OffsetRefused {
                    why:
                        solidcore_ops::OffsetRefusal::LoopGapUncertified
                        | solidcore_ops::OffsetRefusal::ReachUncertified
                        | solidcore_ops::OffsetRefusal::Unsound { .. },
                    ..
                },
            ..
        } if matches!(op, "offset faces" | "transform face") => {
            KernelError::Invalid(format!("{op}: the face can't be moved by this amount; another distance may work, or one move in place of several"))
        }
        // A drafted cone or cylinder whose angle closes it within the face, or whose neutral plane
        // lies at or past its apex (#22807): a geometric refusal, not an unsupported feature.
        SmError::Refused(solidcore_ops::Error::OffsetRefused {
            why: why @ (solidcore_ops::OffsetRefusal::DraftConeCloses | solidcore_ops::OffsetRefusal::DraftNeutralPlanePastApex),
            ..
        }) => KernelError::Invalid(format!("{op}: {why}")),
        // A drafted plane whose angle its hinge, or a right angle to the pull, cannot take (#29743):
        // a geometric refusal naming the largest draft angle the face can turn by (an upper limit:
        // the body may still be refused below it), in degrees as angles are entered.
        SmError::Refused(solidcore_ops::Error::OffsetRefused { why: solidcore_ops::OffsetRefusal::DraftBeyondHinge { largest }, .. }) => {
            KernelError::Invalid(format!(
                "{op}: a drafted plane's line on the neutral plane is too near the pull for the draft angle; the face can turn by at most {}°",
                fitting_degrees(largest)
            ))
        }
        SmError::Refused(solidcore_ops::Error::OffsetRefused { why: solidcore_ops::OffsetRefusal::DraftLeansPastSquare { largest }, .. }) => {
            KernelError::Invalid(format!(
                "{op}: the drafted plane's own lean plus the draft angle reaches a right angle to the pull; a draft angle of at most {}° keeps it below",
                fitting_degrees(largest)
            ))
        }
        SmError::Refused(solidcore_ops::Error::OffsetRefused { why: why @ solidcore_ops::OffsetRefusal::SectionOrderLost { .. }, .. }) => {
            KernelError::Invalid(format!("{op}: {why}"))
        }
        // A tangent blend that cannot follow the moved faces, in solidcore's words (#18575).
        SmError::BlendsNotFollowed { exact: false, why } => KernelError::Failed(format!("not supported yet: SMLib {op}: {why}")),
        SmError::BlendsNotFollowed { exact: true, why } => {
            KernelError::Failed(format!("SMLib {op}: SMLib cannot build this exactly in the input's geometry: {why}"))
        }
        SmError::NoEffect => KernelError::Failed(format!("SMLib made no change: the {op} reported success but moved no face onto its new surface")),
        e => failed(op, "operation", e),
    })
}

/// A largest draft angle in radians, in degrees to four places rounded toward zero, so that the
/// angle shown is within the limit too (rounding 84.99999° up to 85° could name one past it).
fn fitting_degrees(radians: f64) -> String {
    let degrees = radians * (180.0 / std::f64::consts::PI);
    format!("{:.4}", (degrees * 1e4).trunc() / 1e4)
}

/// The refusal of `op`'s wall of `wall` mm that leaves no cavity: how far in from the faces it
/// is offset from a point of the body had to be shown to be (`needs`) and how far the search
/// reached (`deepest`), in mm. `unproved` means the search found a point that deep and its
/// distance could not be certified. The heading is the same for all three: the search not showing a
/// cavity is no proof that there is none (solidcore's own words: the room test could not certify
/// a cavity), so the wall only may be too thick, and a thinner wall is what to try.
fn no_room_words(op: &str, wall: f64, needs: f64, deepest: Option<f64>, unproved: bool) -> String {
    let mm = crate::blend::trimmed_mm;
    let found = match deepest {
        Some(d) if unproved => format!("; a point {} mm in was found, but its distance from the faces could not be proved", mm(d)),
        Some(d) => format!("; the deepest point the search found is {} mm in", mm(d)),
        None => "; the search reached no point inside the body".to_string(),
    };
    format!(
        "{op}: the wall may be too thick: no room for a cavity could be shown inside the body: a wall of {} mm needs a point \
         more than {} mm in from the faces the wall follows{found}; try a thinner wall",
        mm(wall),
        mm(needs)
    )
}

/// How far a selection point may be from the face it picks: the kernel's own picking reach.
fn pick_tolerance(b: &Body) -> f64 {
    b.size() * 1e-3 + 1e-6
}

/// The pick reach widened by the display chord deviation: a near-rim click picks the
/// nearest exact trimmed face, including on a curved wall.
pub(crate) fn exact_pick_reach(b: &Body) -> f64 {
    2.0 * pick_tolerance(b)
}

/// Runs `op` on `b` in SMLib, tagged as operand 0, and brings the result back with SMLib's
/// history over `[b]` (none where an order cannot be matched). `wall`: the operation's wall
/// thickness, for its refusals. SMLib's check of the result runs here when the evaluation's
/// validation mode checks each step, and is left to the feature's end when it checks each
/// feature (`crate::validation`), as for booleans, blends and sweeps (#17601).
pub(crate) fn run(
    name: &str,
    b: &Body,
    wall: Option<f64>,
    op: impl FnOnce(&Brep) -> std::result::Result<Brep, SmError>,
) -> Result<(Body, Option<History>)> {
    run_ordered(name, b, wall, |tagged, _| op(tagged))
}

/// Like [`run`], also passing the operand's SMLib-to-record [`Order`]
/// so the operation can name edges directly by SMLib index.
pub(crate) fn run_ordered(
    name: &str,
    b: &Body,
    wall: Option<f64>,
    op: impl FnOnce(&Brep, Option<&Order>) -> std::result::Result<Brep, SmError>,
) -> Result<(Body, Option<History>)> {
    b.require_brep(name)?;
    let (sb, ob) = smlib_operand_ordered(b)?;
    let tagged = sb.tagged(0).map_err(|e| failed(name, "tag", e))?;
    let r = op(&tagged, ob.as_ref()).map_err(|e| refused(name, wall, e))?;
    finish_run(name, b, &sb, ob, r)
}

/// Bring a tagged operation's result back, with its checked geometry and native origins. `sb`
/// is the SMLib form `b` keeps ([`smlib_operand_ordered`]).
fn finish_run(name: &str, b: &Body, sb: &Brep, ob: Option<Order>, r: Brep) -> Result<(Body, Option<History>)> {
    use crate::validation::Step;
    let step = crate::validation::step();
    let (body, or) = body_from_smlib_ordered(&r)?;
    let history = match (ob, or) {
        (Some(ob), Some(or)) => r.history().map_err(|e| failed(name, "history", e))?.history(&[ob], &or).map(Some).unwrap_or_else(|e| {
            log::debug!(target: "smlib", "{name} history: {e}");
            None
        }),
        _ => None,
    };
    if step == Step::Check
        && let crate::validation::DecodedCheck::Refused(detail) = crate::validation::check_decoded(&format!("SMLib {name}"), body.kernel_record())?
    {
        if let Some(healed) = cusps_healed(name, &body, &detail)? {
            return Ok((healed, history));
        }
        refused_unless_inherited(name, b, sb, &body, &history, detail)?;
    }
    let body = if step == Step::Defer { body.left_unchecked(&format!("SMLib {name}"), &[b]) } else { body };
    Ok((body, history))
}

/// (#34749) The shell's result rebuilt by the certified cusp heal STEP import uses
/// ([`crate::tolerance_heal::heal_curve_cusps`]), where SMLib's check refused it for a curve bent
/// too sharply (its tests #13 and #14). The heal rebuilds a trim or edge curve only within its
/// edge's own tolerance, raises no tolerance, and keeps the body only when SMLib's check then
/// accepts it. An offset trim fitted across its face's knot line a few micrometres short of its
/// end vertex, where a mated seam put that vertex just past the face's edge, bends so (the
/// #20595 loft at 5 mm, by 7e-6 to 1e-5 mm). Only a heal that keeps the result's numbering is
/// taken ([`keeps_numbering`]), so the step's history read from it stays as the shell made it.
/// A stop of the heal is the shell's stop ([`KernelError::Stopped`]), the one kind the shell's
/// second try and its thinner walls pass on at once (#34749 review). `None`
/// for another operation or refusal, or where the heal keeps nothing; a heal that cannot run
/// leaves the refusal as it was.
/// Pinned by `shells_of_a_loft_with_nearly_tangent_sides_build_at_every_wall` (5 mm): without it
/// that wall is refused by test #13.
pub(crate) fn cusps_healed(name: &str, body: &Body, detail: &str) -> Result<Option<Body>> {
    if name != "shell" || !detail.contains("Bad CurveCusp") {
        return Ok(None);
    }
    match crate::tolerance_heal::heal_curve_cusps(body) {
        Ok(healed) => Ok(healed.filter(|(made, heal)| keeps_numbering(body, made, heal) && heal.check.is_none()).map(|(healed, _)| healed)),
        Err(KernelError::Heal(crate::tolerance_heal::HealFailure::CouldNotRun(_))) => Ok(None),
        Err(e @ KernelError::Heal(crate::tolerance_heal::HealFailure::Stopped)) => Err(KernelError::Stopped(format!("SMLib {name}: {e}"))),
        Err(e) => Err(e),
    }
}

/// (#34749 review) Whether the cusp-healed body `made` keeps the numbering of `body`, the shell's
/// result, so the history read from that result names the same faces, edges and vertices of
/// it: no edge split, every face where it was (the heal's `face_source` the identity), and
/// every edge and vertex where it was ([`records_keep_numbering`]). The healed body is written
/// by solidcore's canonical walk of a copy, and the shell's result by SMLib's export: equal
/// counts do not show that the two walks met the edges in the same order, so each edge's and
/// vertex's place is compared. A heal that renumbers anything is not taken.
fn keeps_numbering(body: &Body, made: &Body, heal: &crate::tolerance_heal::CurveCuspHeal) -> bool {
    heal.split_edges == 0
        && heal.face_source.len() == body.face_count()
        && heal.face_source.iter().enumerate().all(|(i, &f)| i == f)
        && records_keep_numbering(body.kernel_record(), made.kernel_record())
}

/// (#34749 review) Whether record `made` numbers its edges and vertices as `body` does, over the
/// same faces: as many of each, every edge with the same end vertices and the same uses (face,
/// loop, place in the loop, side), and every vertex within its tolerance of where it was. An
/// edge's uses are its place in the faces' loops, so two edges swapped, or a loop walked from
/// another start, differ here even where the counts agree.
fn records_keep_numbering(body: &solidcore_record::brep::Brep, made: &solidcore_record::brep::Brep) -> bool {
    body.faces.len() == made.faces.len()
        && body.edges.len() == made.edges.len()
        && body.vertices.len() == made.vertices.len()
        && body.edges.iter().zip(&made.edges).all(|(a, b)| a.vertices == b.vertices && a.uses == b.uses)
        && body
            .vertices
            .iter()
            .zip(&made.vertices)
            .all(|(a, b)| cad_geom::loop_flatten::within(a.point.into(), b.point.into(), a.tolerance.max(b.tolerance)))
}

#[cfg(test)]
pub(crate) fn records_keep_numbering_for_tests(body: &solidcore_record::brep::Brep, made: &solidcore_record::brep::Brep) -> bool {
    records_keep_numbering(body, made)
}

/// (#34749) Whether SMLib's check refused a result for an edge or vertex tolerance past what the
/// B-rep allows (`SmBrep` tests #59 and #82), what a stitch across parted tangent copies leaves.
fn edges_too_wide(e: &KernelError) -> bool {
    let text = e.to_string();
    text.contains("SmBrep::Test #59 ") || text.contains("SmBrep::Test #82 ")
}

/// SMLib's check of `body`, the result of `name` on `b` with `history`: an error with its
/// reason unless it passes, or fails only as `sb`, the input, already does.
fn check_result(name: &str, b: &Body, sb: &Brep, body: &Body, history: &Option<History>) -> Result<()> {
    let crate::validation::DecodedCheck::Refused(detail) = crate::validation::check_decoded(&format!("SMLib {name}"), body.kernel_record())? else {
        return Ok(());
    };
    refused_unless_inherited(name, b, sb, body, history, detail)
}

/// An error with `detail`, what SMLib's check refuses `body` for (the result of `name` on `b`
/// with `history`), unless `sb`, the input, already fails it the same way.
fn refused_unless_inherited(name: &str, b: &Body, sb: &Brep, body: &Body, history: &Option<History>, detail: String) -> Result<()> {
    // as the boolean checks its operands: `sb` is the body's kept form, which later operations share
    let input = crate::validation::operand_check(crate::validation::Judged::Open(sb), &detail);
    // With its history, so what the step carried over untouched may keep the warnings its
    // input came with (solidcore#3653).
    let with_history = history.is_some().then(|| body.clone().with_checked_history(history.clone(), &crate::record::counts(&[b])));
    if crate::validation::accepts_inherited(with_history.as_ref(), &detail, std::slice::from_ref(&input), &[b]) {
        return Ok(());
    }
    let input = input.is_ok_and(|c| !c.is_valid());
    let what = if input { "SMLib's check refuses the result (the body already fails it)" } else { "SMLib's check refuses the result" };
    Err(failed(name, what, detail))
}

/// (#34749 review) `attempt`, the offset `name` of `b`, and where it is refused and an edge or a corner
/// of it was made by the rules of #34749 for them, the same without those rules
/// ([`solidcore_ops::session::settling_offset_edges`]): a wall whose corners are close to what they
/// may leave open can build either way only. The first refusal is the one shown where neither builds.
/// A result whose check is left to the end of the feature is checked here for that, and only where
/// such an edge was taken.
/// Pinned by `walls_of_crowned_six_sided_patches_build_on_both_sides` and
/// `a_crowned_patch_keeps_the_walls_it_had` (engine).
fn either_offset_edges(name: &str, b: &Body, attempt: impl FnMut() -> Result<(Body, Option<History>)>) -> Result<(Body, Option<History>)> {
    either_offset_edges_noting(name, b, &std::cell::Cell::new(false), attempt)
}

/// [`either_offset_edges`], which sets `kinked` where either way was refused for a kink in a curve: the
/// refusal shown is the first one's, and the other may be the one that says so.
fn either_offset_edges_noting(
    name: &str,
    b: &Body,
    kinked: &std::cell::Cell<bool>,
    mut attempt: impl FnMut() -> Result<(Body, Option<History>)>,
) -> Result<(Body, Option<History>)> {
    let deferred = crate::validation::step() == crate::validation::Step::Defer;
    // a check that was stopped or failed inside says nothing of the result: its end is the answer
    // (#40645 review)
    let ended = RefCell::new(None);
    let note = |e: &KernelError| kinked.set(kinked.get() || crate::validation::refused_for_a_kink(e));
    let refused = |made: &Result<(Body, Option<History>)>| match made {
        Err(e) => {
            note(e);
            !ends_the_search(e) && !stopped()
        }
        Ok((body, history)) if deferred => match smlib_operand_ordered(b).and_then(|(sb, _)| check_result(name, b, &sb, body, history)) {
            Err(e) if ends_the_search(&e) => {
                ended.replace(Some(e));
                false
            }
            checked => checked.is_err_and(|e| {
                note(&e);
                crate::validation::is_result_only_check_refusal(&e)
            }),
        },
        Ok(_) => false,
    };
    let codes = RefCell::new(FirstCode::default());
    let made = solidcore_ops::session::settling_offset_edges(|| codes.borrow_mut().noting(attempt(), |e| e), |made| !refused(made));
    match ended.into_inner() {
        Some(end) => Err(end),
        None => made.map_err(|e| codes.into_inner().given_back(e)),
    }
}

/// The code of the first try's refusal ([`crate::failure::code_for`]), kept while a second try runs:
/// a thread keeps one error's code, so the second refusal took it, and the first, which is the one
/// shown, was left with none (#35649 review). And the kernel's own defect that a later try met after a
/// refusal: it is the answer where neither builds ([`is_the_answer`]), and was dropped for the refusal.
#[derive(Default)]
struct FirstCode {
    first: Option<(KernelError, Option<solidcraft_kernel_api::ErrorCode>)>,
    defect: Option<(KernelError, Option<solidcraft_kernel_api::ErrorCode>)>,
}

impl FirstCode {
    /// `made`, one try, its refusal (`error` of what it failed with) noted where it is the first, or the
    /// first that is no refusal of the wall.
    fn noting<T, E>(&mut self, made: std::result::Result<T, E>, error: impl Fn(&E) -> &KernelError) -> std::result::Result<T, E> {
        if let Err(e) = &made {
            let e = error(e);
            let slot = match &self.first {
                None => Some(&mut self.first),
                Some((first, _)) if self.defect.is_none() && is_the_answer(e) && !is_the_answer(first) => Some(&mut self.defect),
                Some(_) => None,
            };
            if let Some(slot) = slot {
                *slot = Some((e.clone(), crate::failure::code_for(e)));
            }
        }
        made
    }

    /// `error`, the refusal shown, with its own code where it is one noted; in the place of a refusal of
    /// the wall, the defect a try met, the first one's too where a later refusal is shown. Pinned by
    /// `a_defect_of_a_later_try_goes_before_the_first_refusal` and
    /// `a_defect_of_any_drawing_is_the_answer_where_none_builds`.
    fn given_back(self, error: KernelError) -> KernelError {
        let refusal = !is_the_answer(&error);
        let mut noted = [self.defect, self.first].into_iter().flatten();
        match noted.find(|(e, _)| *e == error || (refusal && is_the_answer(e))) {
            Some((shown, code)) => crate::failure::remember(shown, code),
            None => error,
        }
    }

    /// [`FirstCode::given_back`] for a refused shell. What its later ways ask of the kernel's own
    /// refusal, they still ask of the one shown before: a defect stops none of them.
    fn given_back_to_shell(self, refusal: ShellRefusal) -> ShellRefusal {
        let (error, failure) = *refusal;
        Box::new((self.given_back(error), failure))
    }
}

/// The one-sided or symmetric thicken of the open sheet `b` by `rules`, or where the check refuses
/// it and a rim edge of the sheet runs over several spans, the thicken with those edges cut at
/// their joints (a side wall per span), if that one passes; else the first as it was. Tried once.
fn wall_per_span(b: &Body, thickness: f64, symmetric: bool, rules: ShellRules) -> Result<(Body, Option<History>)> {
    let made = |by_joints: bool| run("thicken", b, Some(thickness.abs()), |s| s.thicken_with(thickness, symmetric, by_joints, rules));
    let first = made(false);
    let refused = match &first {
        Err(e) => crate::validation::is_result_only_check_refusal(e),
        Ok(done) => deferred_check_refusal(b, done, "rim joints", |s| s.has_rim_joints())?.is_some(),
    };
    if !refused {
        return first;
    }
    match made(true) {
        Ok(done) if deferred_check_refusal(b, &done, "rim joints", |_| Ok(true))?.is_none() => Ok(done),
        Err(stopped @ KernelError::Stopped(_)) => Err(stopped),
        _ => first,
    }
}

/// The refusal of `done`, the thicken of the sheet `b`, by a check left to the end of the feature
/// and run here: only asked for a sheet that has another way to be built (`other_way`, named by
/// `asking` where it fails), and `None` where it passes or the check is not left to the end.
fn deferred_check_refusal(
    b: &Body,
    (body, history): &(Body, Option<History>),
    asking: &str,
    other_way: impl FnOnce(&Brep) -> std::result::Result<bool, SmError>,
) -> Result<Option<KernelError>> {
    if crate::validation::step() != crate::validation::Step::Defer {
        return Ok(None);
    }
    let (sb, _) = smlib_operand_ordered(b)?;
    if !sb.try_clone().and_then(|c| other_way(&c)).map_err(|e| failed("thicken", asking, e))? {
        return Ok(None);
    }
    match check_result("thicken", b, &sb, body, history) {
        Ok(()) => Ok(None),
        Err(e) if crate::validation::is_result_only_check_refusal(&e) => Ok(Some(e)),
        Err(e) => Err(e),
    }
}

/// Whether two faces of the sheet `b` touch at an end of a sharp edge: `false` where that can't be
/// read, unless the work was stopped, which is passed on.
fn faces_touch(b: &Brep) -> std::result::Result<bool, SmError> {
    match b.faces_touch_at_edge_end() {
        Err(e) if crate::watch::cancelled() || solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped()) => Err(e),
        read => Ok(read.unwrap_or(false)),
    }
}

/// `first`, the thicken of the open sheet `b` by the usual rules, or where it is refused for a kink
/// in a curve and two faces of the sheet touch at an end of a sharp edge (a loft's walls at its round
/// rim), `again`, the same by the rules for such faces ([`ShellRules::TouchingWalls`], #41241), if that one
/// stands; else `first` as it was, with its own failure code. `kinked` says that the thicken was refused
/// for a kink without the rules of #34749 ([`either_offset_edges_noting`]), whatever `first` says.
///
/// Such faces fail for the kink their offsets' crossing gets where they touch. A sheet refused for
/// anything else has a fault those rules leave as it is, and would only be refused later.
///
/// As a shell does, a fast run leaves this to the certified run, which may build the wall without
/// those rules, and says so: what builds without them keeps its body.
fn touching_walls(
    b: &Body,
    first: Result<(Body, Option<History>)>,
    kinked: &std::cell::Cell<bool>,
    again: impl FnOnce() -> Result<(Body, Option<History>)>,
) -> Result<(Body, Option<History>)> {
    let for_a_kink = |e: &KernelError| kinked.get() || crate::validation::refused_for_a_kink(e);
    let refused = match &first {
        Err(e) if ends_the_search(e) || crate::smlib_boolean::stopped(e) || !for_a_kink(e) => false,
        Err(_) => faces_touch(&smlib_operand_ordered(b)?.0).map_err(|e| failed("thicken", "touching faces", e))?,
        Ok(done) => deferred_check_refusal(b, done, "touching faces", faces_touch)?.is_some_and(|e| for_a_kink(&e)),
    };
    if !refused {
        return first;
    }
    if crate::rigor::rigor() == crate::rigor::Rigor::Fast {
        crate::rigor::worded_by_rigor();
        return first;
    }
    let code = first.as_ref().err().and_then(crate::failure::code_for);
    match again() {
        Ok(done) if deferred_check_refusal(b, &done, "touching faces", |_| Ok(true))?.is_none() => Ok(done),
        Err(e) if ends_the_search(&e) || crate::smlib_boolean::stopped(&e) => Err(e),
        _ => first.map_err(|e| crate::failure::remember(e, code)),
    }
}

/// The faces picked at `at`, in `b`'s own order (`input`, for the operation's history) and in
/// SMLib's (`smlib`, what the operation is given).
struct PickedFaces {
    input: Vec<usize>,
    smlib: Vec<usize>,
}

/// The faces of `b` picked at `at`: each point resolved once, to the face nearest it by exact
/// distance to the trimmed faces, then handed to SMLib by index. With `whole_surface`, the faces
/// on one surface with a picked face join it, so a round wall stored in pieces moves or opens
/// whole, including when the pick falls on its seam. `sb` is the SMLib form `b` keeps, only read here,
/// and `order` its numbering ([`smlib_operand_ordered`]).
///
/// SMLib is never given a point to pick again: a point inside a face that ends in a tangent tip
/// can lie on the face's edge, which SMLib's pick refuses as equally near two faces.
fn picked_faces(op: &str, b: &Body, sb: &Brep, order: Option<&Order>, at: &[Vec3], whole_surface: bool) -> Result<PickedFaces> {
    if at.is_empty() {
        return Ok(PickedFaces { input: Vec::new(), smlib: Vec::new() });
    }
    let reach = exact_pick_reach(b);
    let pick = |body: &Body| -> Result<Vec<usize>> {
        let mut picked = Vec::new();
        for &p in at {
            let face = body.face_within(p, reach)?.ok_or_else(|| KernelError::Invalid(format!("no face at {p}")))?;
            if !picked.contains(&face) {
                picked.push(face);
            }
        }
        Ok(if whole_surface { crate::offset::with_same_surface(body, &picked) } else { picked })
    };
    let input = pick(b)?;
    let smlib = match order {
        Some(order) => in_smlib_order(op, &input, order)?,
        None => {
            // An import that re-shared topology can have different numbering. Pick on its own
            // canonical record in that case, preserving intentional Split Face boundaries.
            let probe = sb.try_clone().map_err(|e| failed(op, "copy for face order", e))?;
            let (record, order) = probe.to_native_ordered().map_err(|e| failed(op, "face order", e))?;
            let canonical = Body::from_smlib_record(record)?.with_split_lines(b.splits.clone());
            in_smlib_order(op, &pick(&canonical)?, &order)?
        }
    };
    Ok(PickedFaces { input, smlib })
}

/// `faces`, numbered as the record `order` was read from, in SMLib's order.
fn in_smlib_order(op: &str, faces: &[usize], order: &Order) -> Result<Vec<usize>> {
    if order.faces.is_empty() {
        return Ok(faces.to_vec());
    }
    faces
        .iter()
        .map(|face| order.faces.iter().position(|f| f == face).ok_or_else(|| KernelError::Failed(format!("{op}: missing selected face"))))
        .collect()
}

/// [`crate::shell`] through SMLib: walls of `thickness` inside, open at the selected faces.
#[cfg(test)]
pub(crate) fn shell(b: &Body, open: &[Vec3], thickness: f64) -> Result<Body> {
    shell_with_walls(b, open, thickness).map(|(made, _)| made)
}

/// A shell's refusal, with the kernel's own where the shell itself was refused.
type ShellRefusal = Box<(KernelError, Option<SmError>)>;

/// [`crate::shell`] through SMLib, with each place where a feature it left solid leaves the wall
/// thicker than asked.
pub(crate) fn shell_with_walls(b: &Body, open: &[Vec3], thickness: f64) -> Result<(Body, Vec<solidcraft_kernel_api::ThickWall>)> {
    if !(thickness.is_finite() && thickness > 1e-6) {
        return Err(KernelError::Invalid("shell thickness must be positive".into()));
    }
    b.require_brep("shell")?;
    let (sb, order) = smlib_operand_ordered(b)?;
    let opened = picked_faces("shell", b, &sb, order.as_ref(), open, true)?.smlib;
    let tagged = sb.tagged(0).map_err(|e| failed("shell", "tag", e))?;
    // Each wall tried is checked as it is built, whatever the evaluation checks: a wall that
    // builds is one SMLib's check accepts, so the first wall stands or falls by it and a thinner
    // wall the refusal names does build. The kernel's shell gives its result by the topology test
    // alone (the plain call's contract), so this check is the one the result gets.
    // A refusal comes with the kernel's own, where the shell itself was refused.
    let once_open_at = |opened: &[usize], t: f64, rules: ShellRules| {
        crate::validation::validating(crate::Validation::EachStep, || {
            let (result, walls) =
                tagged.shell_faces_with_walls(opened, -t, rules).map_err(|e| Box::new((refused("shell", Some(t), e.clone()), Some(e))))?;
            finish_run("shell", b, &sb, order.clone(), result).map(|made| (made, walls)).map_err(|e| Box::new((e, None)))
        })
        .0
    };
    let once = |t: f64, rules: ShellRules| once_open_at(&opened, t, rules);
    // A refused wall whose intersections could be drawn otherwise where two faces touch is tried
    // with that drawing (#36869); the refusal shown is the first ([`answers`]). A defect one of the
    // drawings met is noted in `codes`, as none of them ends the search for it (#39522 review).
    let drawn = |t: f64, rules: ShellRules, codes: &RefCell<FirstCode>| {
        let drawings = std::cell::Cell::new(0_u32);
        let draw = || {
            drawings.set(drawings.get() + 1);
            let made = once(t, rules);
            codes.borrow_mut().noting(made, |refusal| &refusal.0)
        };
        let stands = |done: &std::result::Result<_, ShellRefusal>| answers(done.as_ref().err().map(|refusal| &refusal.0), drawings.get() > 1);
        // Closing the narrow gaps in the offset faces' loops is a whole shell more, so it comes after
        // that (#37182).
        solidcore_ops::session::settling_narrow_gaps(|| solidcore_ops::session::settling_node_ends(draw, stands), stands)
    };
    // The same, with that defect as its answer where no drawing builds.
    let settled = |t: f64, rules: ShellRules| {
        let codes = RefCell::new(FirstCode::default());
        let made = drawn(t, rules, &codes);
        made.map_err(|refusal| codes.into_inner().given_back_to_shell(refusal))
    };
    // (#34749) A wall whose edges the stitch left wider than the B-rep allows (SMLib's tests #59
    // and #82), or whose offset walls do not close into a solid (copies parted too far for the
    // stitch to join), is tried once more with the offset mating the tangent edges whose copies
    // part ([`solidcore_ops::session::mating_parted_tangent_edges`]); a wall that builds or is
    // refused for anything else stands as upstream's construction makes it. A body with no
    // such edge offsets the same way twice, only where the first wall was refused.
    //
    // A shell the kernel still refuses is tried last by the rules for a curved wall that touches
    // its neighbours at a corner (solidcore#3776): after every way that builds it without them, so
    // that what builds without them keeps its body. A fast run leaves them to the certified run,
    // which may build the shell without them; it says so, or the evaluation could keep its refusal
    // as final. That holds with no certified run behind it too: a preview would show, and offer to
    // later picks, a body OK does not make.
    // Before that, one that left a hair of an offset closing to a point, and is refused for the pole
    // the hair makes there, is made once more with it carried on (#40953): once, and not for the
    // thinner walls a refusal tries, or the tries would multiply. After another refusal the hair is
    // not what is wrong, and the try took up to 11 s for nothing. A fast run leaves it to the
    // certified run too.
    //
    // What a try after the first refusal leaves: a wall that builds; a stop, an internal failure or a
    // defect of its own, which is the answer where no later try builds (#34749, #39522 review); else
    // the first refusal, with its words, its
    // SMLib error and its failure code as they were.
    let retried = |first: ShellRefusal, again: &dyn Fn() -> std::result::Result<_, ShellRefusal>| {
        let code = crate::failure::code_for(&first.0);
        match again() {
            Err(refusal) if !is_the_answer(&refusal.0) => {
                let (error, failure) = *first;
                Err(Box::new((crate::failure::remember(error, code), failure)))
            }
            answer => answer,
        }
    };
    // The refusal that names `rest`, the parts of the opened flat ends that stay closed, once a shell with
    // them open has built (#40915); work stopped meanwhile is passed on as stopped, not read as a shell
    // that doesn't build.
    let whole_ends = |rest: &[usize]| {
        let named = || -> Result<Option<KernelError>> {
            let Some(at) = points_on_faces(b, &sb, order.as_ref(), rest)? else { return Ok(None) };
            let mut picks = open.to_vec();
            picks.extend(&at);
            let opened = picked_faces("shell", b, &sb, order.as_ref(), &picks, true)?.smlib;
            if !rest.iter().all(|f| opened.contains(f)) {
                return Ok(None);
            }
            once_open_at(&opened, thickness, ShellRules::Usual).map_err(|refusal| refusal.0)?;
            Ok(Some(flat_ends_refusal(thickness, &at)))
        };
        match named() {
            Err(e) if matches!(e, KernelError::Stopped(_)) => Err(e),
            Err(_) | Ok(None) if crate::watch::stopped() => Err(KernelError::Stopped("shell: stopped".into())),
            tried => Ok(tried.unwrap_or_default()),
        }
    };
    // Asked of a refused shell only: where the opened faces are parts of flat ends whose other
    // parts stay closed (two bars that merge so narrowly that each passes through the other's
    // end), those parts are tried opened as well (#40915). Beside them, whether no wall this thick can
    // close them, however its bounds are proved: the refusal that names them is then final at once
    // (`rest_named`), with no other way, no certified run and no thinner wall tried after it.
    let rest = std::sync::OnceLock::new();
    let rest_named = std::sync::atomic::AtomicBool::new(false);
    let is_final = || rest_named.load(std::sync::atomic::Ordering::Relaxed);
    let by_rules = |t: f64, further: bool, codes: &RefCell<FirstCode>| {
        let left = solidcore_ops::offset::shells_leaving_a_closing_hair();
        let mut usual = drawn(t, ShellRules::Usual, codes);
        if let (true, Err(refusal)) = (further, &usual)
            && !ends_the_search(&refusal.0)
            && refusal.1.as_ref().is_some_and(room_was_left)
        {
            let found = match tagged.rest_of_flat_ends(&opened, t) {
                Err(e) if crate::smlib_stopped(&e) => return Err(Box::new((failed("shell", "rest of the opened ends", e), None))),
                found => found.unwrap_or_default(),
            };
            if found.1
                && let Some(error) = whole_ends(&found.0).map_err(|stopped| Box::new((stopped, None)))?
            {
                rest_named.store(true, std::sync::atomic::Ordering::Relaxed);
                return Err(Box::new((crate::failure::remember(error, crate::failure::code_for(&refusal.0)), None)));
            }
            let _ = rest.set(found);
        }
        if let Err(first) = usual {
            let pole = further && crate::validation::left_a_pole(&first.0);
            usual = if pole && solidcore_ops::offset::shells_leaving_a_closing_hair() != left {
                if crate::rigor::rigor() == crate::rigor::Rigor::Fast {
                    crate::rigor::worded_by_rigor();
                    return Err(first);
                }
                match retried(first, &|| once(t, ShellRules::ClosingHairs)) {
                    // the answer, before any other rules are tried, as below
                    Err(end) if ends_the_search(&end.0) => return Err(end),
                    stands => stands,
                }
            } else {
                Err(first)
            };
        }
        let without_touching_rules = match usual {
            Err(first) if edges_too_wide(&first.0) || first.1.as_ref().is_some_and(|f| shell_refusal_cause(f) == NOT_SOLID) => {
                match retried(first, &|| solidcore_ops::session::mating_parted_tangent_edges(true, || settled(t, ShellRules::Usual))) {
                    // the answer, before any other rules are tried (#39522 review)
                    Err(end) if ends_the_search(&end.0) => return Err(end),
                    stands => stands,
                }
            }
            stands => stands,
        };
        let first = match without_touching_rules {
            Err(first)
                if !crate::smlib_boolean::stopped(&first.0)
                    // (an internal failure is the answer, as for the closing hairs above: #40645 review)
                    && !ends_the_search(&first.0)
                    && first.1.as_ref().is_some_and(rules_may_cure)
                    && tagged.curved_wall_at_four_face_corner().unwrap_or(false) =>
            {
                first
            }
            stands => return stands,
        };
        if crate::rigor::rigor() == crate::rigor::Rigor::Fast {
            crate::rigor::worded_by_rigor();
            return Err(first);
        }
        retried(first, &|| settled(t, ShellRules::TouchingWalls))
    };
    // Which of those ways is tried is told by the words of the first refusal, so a defect its other
    // drawings met takes its place only once no way has built the wall.
    let tried = |t: f64, further: bool| {
        let codes = RefCell::new(FirstCode::default());
        let made = by_rules(t, further, &codes);
        made.map_err(|refusal| if is_final() { refusal } else { codes.into_inner().given_back_to_shell(refusal) })
    };
    // The wall asked for, refused with an edge or a corner made by the rules of #34749 for them, is
    // made once more without those rules, as [`either_offset_edges`] does for the other offsets:
    // where the wall of a hole at the rim meets the wall of the side, the curve nearer to the edge's
    // copies can part two faces at their corner. It comes after every other way, so that what one of
    // them builds keeps its body: before them it gave a wall of a circle-to-slot loft whose equal
    // quarters differed. So a fast run, which has not every way, leaves it to the certified run too,
    // and says so. The thinner walls a refusal tries are left out, or the tries would multiply. Pinned by
    // `shell_keeps_the_wall_of_a_hole_at_the_rim_beside_a_second_hole` and
    // `a_later_way_that_builds_a_lofted_shell_keeps_its_corners_alike` (engine).
    let as_drawn = |t: f64, further: bool| {
        if !further || crate::rigor::rigor() == crate::rigor::Rigor::Fast {
            let done = tried(t, further);
            if further && done.is_err() && !is_final() {
                crate::rigor::worded_by_rigor();
            }
            return done;
        }
        let again = std::cell::Cell::new(false);
        let each = || if again.replace(true) { settled(t, ShellRules::Usual) } else { tried(t, true) };
        let codes = RefCell::new(FirstCode::default());
        let noted = || codes.borrow_mut().noting(each(), |refusal| &refusal.0);
        let made = solidcore_ops::session::settling_offset_edges(noted, |done| {
            done.as_ref().err().is_none_or(|refusal| ends_the_search(&refusal.0) || crate::smlib_boolean::stopped(&refusal.0) || is_final())
        });
        made.map_err(|refusal| codes.into_inner().given_back_to_shell(refusal))
    };
    // Last, where a march along a crossing curve turned aside at a point where two branches meet, the
    // shell is made once more by the usual rules with the marches going on there (#41868): neither
    // way builds every loft's shell, so what builds without it keeps its body. Once, and not for the
    // thinner walls a refusal tries; a fast run leaves it to the certified run, as above.
    let attempt = |t: f64, further: bool| {
        if !further {
            return as_drawn(t, further);
        }
        let (first, turned_aside) = solidcore_ops::session::noting_meetings(|| as_drawn(t, further));
        let first = match first {
            Err(refusal) if turned_aside && !ends_the_search(&refusal.0) && !is_final() => refusal,
            done => return done,
        };
        if crate::rigor::rigor() == crate::rigor::Rigor::Fast {
            crate::rigor::worded_by_rigor();
            return Err(first);
        }
        retried(first, &|| solidcore_ops::session::stepping_over_meetings(|| settled(t, ShellRules::Usual)))
    };
    // The first of `walls` that builds. A stop or an internal failure of a thinner wall's try ends
    // the search as a wall that builds does, and is the answer (#34749 review).
    let first_built = |walls: &[f64]| {
        let found = crate::par::first_beside(walls, |&wall| match attempt(wall, false) {
            Ok(_) => Some(Ok(wall)),
            // (with its code: that is kept for the thread that asks, and this one is a worker's)
            Err(refusal) if ends_the_search(&refusal.0) => {
                let code = crate::failure::code_for(&refusal.0);
                Some(Err((refusal.0, code)))
            }
            Err(_) => None,
        });
        found.transpose().map_err(|(error, code)| crate::failure::remember(error, code))
    };
    let ((r, h), walls) = match attempt(thickness, true) {
        Ok(done) => done,
        // a run that was stopped or met a fault of the kernel tries no thinner wall: that is the answer
        Err(refusal) if is_the_answer(&refusal.0) || is_final() => return Err(refusal.0),
        Err(refusal) => {
            let (first, failure) = *refusal;
            let code = crate::failure::code_for(&first);
            // A thinner wall can close them where a proof decides, so a certified run goes first.
            if let Some((parts, false)) = rest.get()
                && !parts.is_empty()
                && !crate::rigor::certified_retry_follows()
            {
                if crate::rigor::rigor() == crate::rigor::Rigor::Fast {
                    crate::rigor::worded_by_rigor();
                }
                if let Some(error) = whole_ends(parts)? {
                    return Err(crate::failure::remember(error, code));
                }
            }
            let failure = failure.map(|f| naming_the_body_s_face(f, order.as_ref()));
            // A fast run's refusal that the evaluation drops for a certified run of the same
            // shell needs no hint: each wall tried is a whole shell, and the certified run's
            // refusal, the one shown, tries them itself. A fast run says its hint depends on its
            // rigor, left or tried, so the evaluation neither keeps nor settles that refusal
            // whatever its kind.
            let error = match failure {
                // A fold the kernel bounds (the smallest radius the face curves at on the
                // wall's side) is refused at once with that bound, as a fillet names the
                // largest radius that fits: trying thinner walls instead cost a whole shell
                // each, minutes on a dense body (T-5017: 16 minutes after a 4 s refusal).
                Some(f) if fold_bound(&f, thickness).is_some() => first,
                Some(f) if shell_may_be_thinner(&f) && crate::rigor::certified_retry_follows() => {
                    crate::rigor::worded_by_rigor();
                    first
                }
                // Two faces whose offsets are measured apart at a corner (#37063). Only once no certified
                // run follows: it draws the faces' extensions its own way, and can close a gap the fast
                // run measured open (a thin wall of a rectangle-to-circle loft). A live preview's fast
                // run says so too: its certified pass comes later.
                Some(f) if gap_left_open(&f).is_some() => {
                    if crate::rigor::rigor() == crate::rigor::Rigor::Fast {
                        crate::rigor::worded_by_rigor();
                    }
                    let builds = first_built(&walls_to_try(thickness, &f))?;
                    gap_refusal(thickness, &f, first, |wall| builds == Some(wall))
                }
                Some(f) if shell_may_be_thinner(&f) => {
                    if crate::rigor::rigor() == crate::rigor::Rigor::Fast {
                        crate::rigor::worded_by_rigor();
                    }
                    let builds = first_built(&walls_to_try(thickness, &f))?;
                    thinner_shell_hint(thickness, &f, first, |wall| builds == Some(wall))
                }
                _ => first,
            };
            return Err(crate::failure::remember(plain_check_refusal(error, thickness), code));
        }
    };
    let h = h.and_then(|h| with_offsets(&r, b, h, thickness));
    Ok((r.with_checked_history(h, &record::counts(&[b])), thick_walls(b, walls, thickness)))
}

/// The places `walls` where a shell of `b` left the wall thicker than the `thickness` asked, each
/// with the face of `b` it is under.
fn thick_walls(b: &Body, walls: Vec<solidcraft_smlib::ThickWall>, thickness: f64) -> Vec<solidcraft_kernel_api::ThickWall> {
    let point = |[x, y, z]: [f64; 3]| Vec3::new(x, y, z);
    let walls = walls.into_iter().map(|w| solidcraft_kernel_api::ThickWall {
        face: b.nearest_face(point(w.outside)).map(|(_, face)| face),
        at: point(w.at),
        thickness: w.thickness,
        asked: thickness,
        moved: thickness,
    });
    walls.collect()
}

/// `b` hollowed by SMLib's shell with its walls grown out of the faces by `thickness`, open at the
/// faces under `open`. Its history is over `[b, b]`: a wall's outside is a face of the first, moved,
/// as is what is left of an opened face; its inside, where the face was, is a face of the second.
/// With the places where a feature of a hollow in `b` stays solid and the wall is thicker than asked.
pub(crate) fn shell_outward(b: &Body, open: &[Vec3], thickness: f64) -> Result<(Body, Vec<solidcraft_kernel_api::ThickWall>)> {
    if !(thickness.is_finite() && thickness > 1e-6 && thickness <= 1e6) {
        return Err(KernelError::Invalid("shell thickness must be positive and at most 1000000 mm".into()));
    }
    b.require_brep("shell")?;
    let (sb, order) = smlib_operand_ordered(b)?;
    let opened = picked_faces("shell", b, &sb, order.as_ref(), open, true)?;
    let tagged = sb.tagged(0).map_err(|e| failed("shell", "tag", e))?;
    let attempt = || {
        crate::validation::validating(crate::Validation::EachStep, || {
            // (a defect one of the drawings met is the answer where none builds, as in [`shell_with_walls`])
            let drawn = RefCell::new(FirstCode::default());
            let once = || {
                let made = tagged.shell_faces_with_walls(&opened.smlib, thickness, ShellRules::Usual);
                drawn.borrow_mut().noting(made.map_err(|e| refused("shell", Some(thickness), e)), |e| e)
            };
            let made = solidcore_ops::session::settling_narrow_gaps(
                || solidcore_ops::session::settling_node_ends(once, std::result::Result::is_ok),
                std::result::Result::is_ok,
            );
            let (result, walls) = made.map_err(|e| drawn.into_inner().given_back(e))?;
            finish_run("shell", b, &sb, order.clone(), result).map(|finished| (finished, walls))
        })
        .0
    };
    // A shell refused with an edge or a corner made by the rules of #34749 for them is made once more
    // without those rules, as in [`either_offset_edges`].
    let codes = RefCell::new(FirstCode::default());
    let made = solidcore_ops::session::settling_offset_edges(
        || codes.borrow_mut().noting(attempt(), |e| e),
        |done| done.as_ref().err().is_none_or(|e| ends_the_search(e) || crate::smlib_boolean::stopped(e)),
    );
    let ((r, h), walls) = made.map_err(|e| codes.into_inner().given_back(e))?;
    let faces = h.and_then(|h| with_offsets(&r, b, h, thickness)).map(|h| {
        h.faces
            .into_iter()
            .map(|mut f| {
                let mut moved = false;
                for origin in &mut f.origins {
                    *origin = match *origin {
                        FaceOrigin::Offset { face, .. } => {
                            moved = true;
                            FaceOrigin::Face { operand: 0, face }
                        }
                        FaceOrigin::Face { face, .. } if !opened.input.contains(&face) => FaceOrigin::Face { operand: 1, face },
                        kept => kept,
                    };
                }
                if moved && f.change == Change::Generated {
                    f.change = Change::Modified;
                }
                f
            })
            .collect()
    });
    Ok((record::attach(r, &record::counts(&[b, b]), faces, &[]), thick_walls(b, walls, thickness)))
}

/// A shell whose result SMLib's check refuses, said in words: the list of failed tests says
/// nothing about the part (#43069), so it goes to the log. The check's phrase stays, as the
/// evaluation reads it. Any other error as it is.
fn plain_check_refusal(error: KernelError, thickness: f64) -> KernelError {
    const PHRASE: &str = "SMLib's check refuses the result";
    let KernelError::Failed(words) = &error else { return error };
    let Some((head, rest)) = words.split_once(PHRASE) else { return error };
    // what stands between the phrase and the list, such as that the body already fails the check
    let Some((note, _)) = rest.split_once(": ").filter(|(_, list)| list.contains(" failed test")) else { return error };
    log::warn!(target: "smlib", "{words}");
    KernelError::Failed(format!(
        "{head}{PHRASE}{note}: the hollow for a wall of {thickness} mm does not close into a valid solid; another wall thickness may work"
    ))
}

/// The largest wall a fold refusal names for a wall of `thickness`: the smallest radius the
/// face curves at on the wall's side, where the kernel names one under the wall. `None` for
/// any other refusal, or a fold without that bound.
pub(crate) fn fold_bound(e: &SmError, thickness: f64) -> Option<f64> {
    match e {
        SmError::WallFolds { largest: Some(l), .. } if l.is_finite() && *l >= 0.0 && *l < thickness => Some(*l),
        _ => None,
    }
}

/// A refusal of the shell's offset, which other rules for it can cure: not of its arguments or for
/// want of room inside, found before any offset is made, and not for two faces measured apart at a
/// corner ([`gap_left_open`]), which a fast run refuses at once and finally (#37063).
fn rules_may_cure(e: &SmError) -> bool {
    room_was_left(e) && gap_left_open(e).is_none()
}

/// A refusal of the shell's offset itself: not of its arguments or for want of room inside.
fn room_was_left(e: &SmError) -> bool {
    !matches!(e, SmError::Argument | SmError::NoRoom | SmError::WallLeavesNoRoom { .. })
}

/// The most faces a refusal names to open as well ([`flat_ends_refusal`]).
const MOST_FACES_NAMED: usize = 12;

/// A point on each of `faces` (SMLib's order), in as few decimals as still pick that face: what a
/// refusal prints, and what is tried before it is printed. `None` for no face, for more than
/// [`MOST_FACES_NAMED`], or where a face has no such point.
fn points_on_faces(b: &Body, sb: &Brep, order: Option<&Order>, faces: &[usize]) -> Result<Option<Vec<Vec3>>> {
    if faces.is_empty() || faces.len() > MOST_FACES_NAMED {
        return Ok(None);
    }
    let inside = sb.face_points().map_err(|e| failed("shell", "points on faces", e))?;
    let mut at = Vec::with_capacity(faces.len());
    for face in faces {
        let Some(&[x, y, z]) = inside.get(*face) else { return Ok(None) };
        let mut printed = None;
        for k in [1e3, 1e6, 1e9] {
            let c = |v: f64| (v * k).round() / k + 0.0;
            let p = Vec3::new(c(x), c(y), c(z));
            // rounded off a tiny part, the point is on no face: more decimals are tried
            if b.face_within(p, exact_pick_reach(b))?.is_some() && picked_faces("shell", b, sb, order, &[p], false)?.smlib == [*face] {
                printed = Some(p);
                break;
            }
        }
        let Some(p) = printed else { return Ok(None) };
        at.push(p);
    }
    Ok(Some(at))
}

/// The refusal of a shell of `thickness` that builds once the faces at `at` are opened as well:
/// parts of flat ends it opens that meet the opened parts at corners only (#40915). The points
/// are in the form `solid.shell` takes them.
fn flat_ends_refusal(thickness: f64, at: &[Vec3]) -> KernelError {
    let points: Vec<String> = at.iter().map(|p| format!("[{}, {}, {}]", p.x, p.y, p.z)).collect();
    let (face, them) = match points.len() {
        1 => ("another face lies on the same plane as an opened face and touches it", "it as well, at"),
        _ => ("other faces lie on the same planes as the opened faces and touch them", "them as well, at"),
    };
    KernelError::Invalid(format!(
        "shell: {face} at corners only, and the kernel cannot close the end there with a wall of {} mm; open {them} {}, and the shell builds",
        crate::blend::trimmed_mm(thickness),
        points.join(" and "),
    ))
}

/// A refusal a thinner wall can cure: a fold, or a result that is not a solid.
fn shell_may_be_thinner(e: &SmError) -> bool {
    matches!(e, SmError::WallFolds { .. } | SmError::NotSolid | SmError::Refused(_) | SmError::RefusedWithDiagnostic { .. })
        || e.is_generic_kernel_failure()
}

/// The walls tried under a refused one of `thickness`: from just under the wall the kernel
/// names as the largest (when it names one) down to half of it, else half and a quarter of the wall.
/// Three tries at most: each is a whole shell, and the dialog previews every edit.
pub(crate) fn thinner_walls(thickness: f64, largest: Option<f64>) -> Vec<f64> {
    let (base, steps): (f64, &[f64]) = match largest.filter(|l| l.is_finite() && *l > 0.0 && *l < thickness) {
        Some(l) => (l, &[0.95, 0.75, 0.5]),
        None => (thickness, &[0.5, 0.25]),
    };
    // Rounded to the micrometre first, so the wall tried is the wall the message names.
    steps.iter().map(|k| (base * k * 1e6).round() / 1e6).filter(|w| *w > 1e-6 && *w < thickness).collect()
}

/// The [`thinner_walls`] of a shell of `thickness` refused by `failure`, which may name the largest
/// wall that does not fold.
fn walls_to_try(thickness: f64, failure: &SmError) -> Vec<f64> {
    let largest = match failure {
        SmError::WallFolds { largest, .. } => *largest,
        _ => None,
    };
    thinner_walls(thickness, largest)
}

/// Whether a drawing of a wall refused as `refusal` (`None`: it built) is the wall's answer: it
/// built, it was stopped, or it failed inside when the wall was `redrawn` already. The first
/// drawing's internal failure still lets the other drawing try, as it may build; the other's
/// must not be lost behind the first refusal, which names a cause in the body where the kernel
/// failed (#34749 review).
pub(crate) fn answers(refusal: Option<&KernelError>, redrawn: bool) -> bool {
    refusal.is_none_or(|e| crate::smlib_boolean::stopped(e) || (redrawn && ends_the_search(e)))
}

/// Whether nothing is tried after `e`: the run was stopped, or failed inside by a panic.
pub(crate) fn ends_the_search(e: &KernelError) -> bool {
    matches!(e, KernelError::Stopped(_) | KernelError::Internal(_))
}

/// Whether `e` is no refusal of the wall: the run ended ([`ends_the_search`]), or a statement of its
/// own that the kernel broke failed it. Such a defect leaves the other ways of making the same wall to
/// be tried, as one of them may build it, and is the answer where none does: no thinner wall is looked
/// for behind it. Pinned by `a_kernel_s_own_defect_is_the_answer_where_no_way_builds`.
pub(crate) fn is_the_answer(e: &KernelError) -> bool {
    ends_the_search(e) || matches!(e, KernelError::Wrapper { error, .. } if error.offset == Some(solidcraft_kernel_api::OffsetCause::Defect))
}

/// The first of `walls` that `builds`, each a whole shell, tried beside each other
/// ([`crate::par::first_beside`]).
pub(crate) fn first_that_builds(walls: &[f64], builds: impl Fn(f64) -> bool + Sync) -> Option<f64> {
    crate::par::first_beside(walls, |wall| builds(*wall).then_some(*wall))
}

/// The refusal of a shell of `thickness` with a hint that has been tried: the first of the
/// thinner walls that `builds` is the one named, so the wall the message offers does work. Where
/// none builds and the kernel refused the wall for folding, a face curving tighter than the wall
/// is thick, the message says the wall is not the obstacle. Any other cause is the kernel's own
/// refusal, `first`, kept as it is, but for a face it could not settle ([`not_settled`]), said in
/// plain words with what to do: a result that is not a solid at every wall is not a property
/// of the wall or of how the faces curve, and saying it is would blame valid input.
pub(crate) fn thinner_shell_hint(thickness: f64, failure: &SmError, first: KernelError, builds: impl Fn(f64) -> bool + Sync) -> KernelError {
    let walls = walls_to_try(thickness, failure);
    let t = crate::blend::trimmed_mm(thickness);
    if let Some(w) = first_that_builds(&walls, builds) {
        let w = crate::blend::trimmed_mm(w);
        let why = shell_refusal_cause(failure);
        return KernelError::Invalid(format!("shell: the kernel refused a wall of {t} mm: {why}; a wall of {w} mm builds"));
    }
    match first {
        KernelError::Invalid(_) | KernelError::Failed(_) | KernelError::Wrapper { .. } | KernelError::WallFolds { .. }
            if matches!(failure, SmError::WallFolds { .. }) =>
        {
            KernelError::Invalid(format!(
                "shell: the kernel refused a wall of {t} mm, and no thinner wall builds either, so the wall is not the obstacle: \
             a face of the body curves too tightly to offset inwards, or the body has faces too small or too many to offset into a solid \
             (a curve cut as many tiny flat pieces, for example); round the tight bend or rebuild the body with smoother faces"
            ))
        }
        // (#36479) the kernel could settle neither way whether the face's offset folds: a dome's
        // smooth tip, where the sides of its surface run together in one point
        KernelError::Invalid(_) | KernelError::Failed(_) | KernelError::Wrapper { .. } if not_settled(failure).is_some() => {
            let face = not_settled(failure).flatten().map_or_else(|| "a face of the body".to_owned(), |i| format!("face {i}"));
            KernelError::Invalid(format!(
                "shell: {face} could not be moved in by {t} mm: the kernel could not tell whether the face would fold over itself there \
             (a dome's smooth tip can cause this), and no thinner wall it tried builds either; add that shape after the Shell, where it stays \
             solid, or change the shape of that face"
            ))
        }
        other => other,
    }
}

/// The refusal of a shell whose walls do not close into a solid ([`shell_refusal_cause`]).
const NOT_SOLID: &str = "the walls offset from this body do not close into a solid";

/// The refusal of a shell of `thickness` that parts two faces at a corner ([`gap_left_open`]):
/// both faces, the gap, and what helps. `first` where `failure` is another refusal.
pub(crate) fn gap_refusal(thickness: f64, failure: &SmError, first: KernelError, builds: impl Fn(f64) -> bool + Sync) -> KernelError {
    let Some(OpenGap { face, beside }) = gap_left_open(failure) else { return first };
    let mm = crate::blend::trimmed_mm;
    let named = |face: Option<usize>, other: &str| face.map_or_else(|| other.to_owned(), |i| format!("face {i}"));
    // Tried however wide the gap is: it does not shrink in step with the wall, so its size does not
    // say which walls build.
    let thinner = first_that_builds(&thinner_walls(thickness, None), builds).map_or_else(String::new, |w| format!("; a wall of {} mm builds", mm(w)));
    KernelError::Invalid(format!(
        "shell: {} and {} no longer meet at their corner when they are moved in by {} mm{thinner}; \
         shell the body first, and round or shape that corner after the Shell",
        named(face, "a face"),
        named(beside, "the face beside it"),
        mm(thickness),
    ))
}

/// Two faces whose offsets part at a corner they share.
pub(crate) struct OpenGap {
    face: Option<usize>,
    beside: Option<usize>,
}

/// The gap of a refusal that leaves one open between two faces' offsets; `None` for any other.
pub(crate) fn gap_left_open(failure: &SmError) -> Option<OpenGap> {
    use solidcore_ops::{Error as Ops, OffsetRefusal as Why};
    match failure {
        SmError::Refused(Ops::OffsetRefused { face, why: Why::LoopGapOpen { beside, .. } })
        | SmError::RefusedWithDiagnostic { refusal: Ops::OffsetRefused { face, why: Why::LoopGapOpen { beside, .. } }, .. } => {
            Some(OpenGap { face: *face, beside: *beside })
        }
        _ => None,
    }
}

/// `failure` with the faces the shell's refusal names ([`not_settled`], [`gap_left_open`])
/// numbered as the body numbers them, where the kernel's copy has its faces in another order.
fn naming_the_body_s_face(mut failure: SmError, order: Option<&Order>) -> SmError {
    use solidcore_ops::{Error as Ops, OffsetRefusal as Why};
    let of_body = |face: Option<usize>| {
        face.and_then(|i| match order {
            Some(order) if order.faces.is_empty() => Some(i),
            Some(order) => order.faces.get(i).copied(),
            None => None,
        })
    };
    if let SmError::Refused(Ops::OffsetRefused { face, why }) | SmError::RefusedWithDiagnostic { refusal: Ops::OffsetRefused { face, why }, .. } =
        &mut failure
    {
        match why {
            Why::NotCertified { .. } => *face = of_body(*face),
            Why::LoopGapOpen { beside, .. } => {
                *face = of_body(*face);
                *beside = of_body(*beside);
            }
            _ => {}
        }
    }
    failure
}

/// The face of a refusal that leaves open whether its offset folds, `None` inside where the
/// refusal names no face; `None` for any other refusal.
fn not_settled(failure: &SmError) -> Option<Option<usize>> {
    use solidcore_ops::{Error as Ops, OffsetRefusal as Why};
    match failure {
        SmError::Refused(Ops::OffsetRefused { face, why: Why::NotCertified { .. } })
        | SmError::RefusedWithDiagnostic { refusal: Ops::OffsetRefused { face, why: Why::NotCertified { .. } }, .. } => Some(*face),
        _ => None,
    }
}

/// Why the kernel refused a shell's wall, in the words of the cause it gives (#18284, #18239):
/// a fold only where it says the wall folds, an edge of the offset that closes to nothing
/// where it says so (a thin crest), and a result that is not a solid only where its check
/// says that. A refusal with no cause the shell can name says only that the kernel refused
/// it, never a cause it did not give.
fn shell_refusal_cause(failure: &SmError) -> String {
    use solidcore_ops::{Error as Ops, OffsetRefusal as Why, Unsoundness};
    let refusal = match failure {
        SmError::WallFolds { .. } => return "a face curves tighter than the wall is thick, so its offset would fold".into(),
        SmError::NotSolid => return NOT_SOLID.into(),
        SmError::Refused(r) | SmError::RefusedWithDiagnostic { refusal: r, .. } => r,
        _ => return "the kernel cannot offset this body's faces into that wall".into(),
    };
    let mm = crate::blend::trimmed_mm;
    match refusal {
        Ops::NotSolid => NOT_SOLID.into(),
        r if r.not_solid_test().is_some() => NOT_SOLID.into(),
        Ops::OffsetRefused { why, .. } => match why {
            Why::Unsound { what: Unsoundness::NotManifoldSolid } => NOT_SOLID.into(),
            Why::NotCertified { .. } => "the kernel could not tell whether a face moved in that far would fold over itself".into(),
            Why::EdgeVanishes { .. } => "an edge of the wall closes to nothing, where the wall is as thick as the part is there \
                                  (a thin crest or ridge, for example)"
                .into(),
            Why::LoopGapUncertified => {
                "a bridge across a gap in the outline of a face's offset is not certified within tolerance; no largest wall is certified".into()
            }
            Why::TangentGapUncertified => "where an open face is tangent to a round, an end of the step between them falls off its edge \
                                           (a hole or a boss that crosses the round's edge on the open face, for example)"
                .into(),
            Why::Collapses { radius, .. } => {
                format!("a face's offset collapses onto a line or point, as the face curves with a radius of {} mm", mm(*radius))
            }
            Why::NarrowerThanWall { .. } => "a flat face (a ledge or a strip between two walls) is narrower than the wall, so its \
                                             offset closes up, and the walls beside it do not meet across it"
                .into(),
            // exactly half: the two insets meet on one plane, which only that wall does
            Why::WallsMeetAcross { distance, largest } if (distance.abs() - largest).abs() <= 1e-3 => format!(
                "the wall is exactly half the width between two opposite faces (of a boss, for example), so their insets meet there; use a \
                 wall slightly thinner or slightly thicker than {} mm",
                mm(*largest)
            ),
            Why::WallsMeetAcross { largest, .. } => format!(
                "the wall reaches half the width between two opposite faces (of a boss, for example); a wall there must be thinner than {} mm",
                mm(*largest)
            ),
            Why::BossInsetsPart { below, .. } => format!(
                "the wall parts the insets of two bosses whose sides cross, so the walls do not meet where the sides do; \
                 a wall there must be thinner than {} mm",
                mm(*below)
            ),
            Why::LoopsCross { crossing } => format!("the outlines of a face's offset cross in a way the shell cannot resolve: {crossing}"),
            // the kernel's statement only in words: its own, never a cause read into it
            Why::Phrase { .. } => "the kernel cannot offset this body's faces into that wall".into(),
            why => format!("the kernel refuses the offset: {why}"),
        },
        other => format!("the kernel refuses the offset: {other}"),
    }
}

/// Whether the kernel refused a move because an edge beside the face closes to nothing on the way or
/// crosses another, or because the faces beside it came to no solid: what it says also where the
/// face goes past one of them.
fn went_past(e: &SmError) -> bool {
    use solidcore_ops::{Error as Ops, OffsetRefusal as Why};
    let (SmError::Refused(refusal) | SmError::RefusedWithDiagnostic { refusal, .. }) = e else { return false };
    let Ops::OffsetRefused { why, .. } = refusal else { return false };
    matches!(why, Why::EdgeVanishes { .. } | Why::LoopsCross { .. } | Why::LoopGapUncertified | Why::ReachUncertified | Why::Unsound { .. })
}

/// [`crate::offset_faces`] through SMLib: the faces picked at `at`, and those on one surface
/// with them ([`picked_faces`]), moved `distance` along their outward normals. The moved faces
/// are the faces themselves, moved (Modified); they are returned too, in `b`'s face order. The body holds the axes of the rounds the move extended
/// beside them ([`Body::rounds_extended`]).
pub(crate) fn offset_faces(b: &Body, at: &[Vec3], distance: f64) -> Result<(Body, Vec<usize>)> {
    const NAME: &str = "offset faces";
    b.require_brep(NAME)?;
    let (sb, order) = smlib_operand_ordered(b)?;
    let picked = picked_faces(NAME, b, &sb, order.as_ref(), at, true)?;
    offset_picked(b, (&sb, order), picked, at, distance)
}

/// [`offset_faces`] of the faces given by their numbers in `b`'s face order, where a point could
/// name another face that lies there too (#41893). `None` where that order is not known.
pub(crate) fn offset_faces_numbered(b: &Body, faces: &[usize], distance: f64) -> Result<Option<(Body, Vec<usize>)>> {
    const NAME: &str = "offset faces";
    if let Some(&face) = faces.iter().find(|&&f| f >= b.face_count()) {
        return Err(KernelError::Invalid(format!("{NAME}: no face {face}")));
    }
    let (sb, order) = smlib_operand_ordered(b)?;
    let Some(numbers) = order.as_ref() else { return Ok(None) };
    let input = crate::offset::with_same_surface(b, faces);
    let smlib = in_smlib_order(NAME, &input, numbers)?;
    offset_picked(b, (&sb, order), PickedFaces { input, smlib }, &[], distance).map(Some)
}

/// The faces of `b` that look like a round resting on a sharp edge and that a move of the faces at
/// `at` leaves behind (#42589): their moving takes the round's place away, and the kernel cannot
/// make it again. `motion` is [`transform_face`]'s translation, origin, axis and angle, none for
/// [`offset_faces`]. An arc somebody drew can look the same: only the design knows. None for a mesh,
/// a body another kernel holds, or one whose face order is not known. With each the moved face
/// that holds the edge, none where the wall the round is tangent to moves.
///
/// # Errors
/// A point on no face; the kernel's failure.
pub fn rounds_left_on_edges(b: &Body, at: &[Vec3], motion: Option<(Vec3, Vec3, Vec3, f64)>) -> Result<Vec<(usize, Option<usize>)>> {
    const NAME: &str = "rounds on edges";
    if b.is_mesh() || b.held_body().is_some() {
        return Ok(Vec::new());
    }
    let (sb, order) = smlib_operand_ordered(b)?;
    let Some(order) = order else { return Ok(Vec::new()) };
    let picked = picked_faces(NAME, b, &sb, Some(&order), at, motion.is_none())?;
    let motion = motion.map(|(translate, origin, axis, angle)| (translate.into(), origin.into(), axis.into(), angle));
    let left = sb.rounds_left_on_edges(&picked.smlib, motion).map_err(|e| failed(NAME, "find", e))?;
    if order.faces.is_empty() {
        return Ok(left);
    }
    let own = |f: usize| order.faces.get(f).copied();
    Ok(left.into_iter().filter_map(|(round, by)| Some((own(round)?, by.and_then(own)))).collect())
}

/// The faces `picked` of `b` moved by `distance`. `sb` is the SMLib form `b` keeps, with its
/// numbering, and `at` the points that picked the faces, where points did.
fn offset_picked(b: &Body, (sb, order): (&Brep, Option<Order>), picked: PickedFaces, at: &[Vec3], distance: f64) -> Result<(Body, Vec<usize>)> {
    const NAME: &str = "offset faces";
    // A surface body that closes has no free edge: its faces move as a solid's do, and always did.
    let sheet = b.is_surface() && b.open_edge_count()? > 0;
    let tagged = sb.tagged(0).map_err(|e| failed(NAME, "tag", e))?;
    // (only a body the boolean made of touching solids taken a few at a time is asked for the face meant)
    let apart = solidcore_ops::boolean::kept_so_far();
    let one_meant = |moved: &Body| match solidcore_ops::boolean::kept_so_far() == apart {
        true => Ok(()),
        false => crate::swept_face::one_meant(NAME, b, &picked.input, at, [distance; 2], moved),
    };
    let run = tagged.offset_faces_by_index(&picked.smlib, distance);
    let past = run.as_ref().is_err_and(went_past);
    let (r, extended) = match run.map_err(|e| refused(NAME, None, e)) {
        Ok(r) => r,
        Err(e) if solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped()) => return Err(e),
        // (an open surface body sweeps no space to take from it or add to it)
        Err(e) if sheet => return Err(e),
        // (no round is told of here: the kernel extended none)
        Err(e) => {
            let moved = match crate::swept_face::instead(NAME, b, &picked.input, distance)? {
                None if past => crate::swept_face::past_a_neighbour(b, &picked.input, distance)?,
                moved => moved,
            };
            if moved.is_none()
                && past
                && let &[face] = picked.input.as_slice()
                && let Some(healed) = crate::swept_face::without_walls_taken_in(b, face, distance)?
                && let Some((moved, _)) = crate::swept_face::unless_stopped(offset_faces(&healed, at, distance))?
                && crate::swept_face::corners_stay_on_faces(&healed, face, distance, &moved)?
            {
                return Ok((record::after(moved, &healed, &record::counts(&[b])), picked.input));
            }
            let moved = moved.ok_or(e)?;
            one_meant(&moved)?;
            return Ok((moved, picked.input));
        }
    };
    let (r, h) = finish_run(NAME, b, sb, order, r)?;
    let mut moved = moved_faces(r, h, b, &picked.input);
    if sheet {
        sheet_crosses_nothing(b, &picked.input, &moved)?;
    } else if let Some(settled) = crate::swept_face::settled(NAME, b, &picked.input, Some(distance), &moved)? {
        one_meant(&settled)?;
        moved = settled;
    }
    // (on the settled body too: the same faces moved, beside the same rounds)
    moved.rounds_extended = (!extended.is_empty()).then(|| std::sync::Arc::new(extended));
    Ok((moved, picked.input))
}

/// Refuses `moved`, the open surface body `b` with its faces `faces` moved, where one of them, or a
/// face up to two away from one (a round beside it, and the face the round runs into, extended or
/// trimmed to meet it), now crosses another face or ends on it along an edge. Two faces that only
/// touch at one point do not pass through each other, and are not looked for. A solid's moved faces are read
/// against the space they swept ([`crate::swept_face::settled`]); a surface body encloses none.
///
/// # Errors
/// The crossing; a face that could not be read against another.
fn sheet_crosses_nothing(b: &Body, faces: &[usize], moved: &Body) -> Result<()> {
    let mut changed: std::collections::BTreeSet<usize> = faces.iter().copied().collect();
    for _ in 0..2 {
        let beside = b.record().edges.iter().map(crate::history::faces_of).filter(|on| on.iter().any(|f| changed.contains(f)));
        let beside: Vec<usize> = beside.flatten().collect();
        changed.extend(beside);
    }
    match crate::surface_extend::face_crossed(moved, &changed)? {
        Some(_) => Err(KernelError::Invalid("offset faces: the surface would pass through itself; try a smaller distance".into())),
        None => Ok(()),
    }
}

/// `r` with `history`, the picked faces recorded as moved (Modified).
pub(crate) fn moved_faces(r: Body, history: Option<History>, input: &Body, chosen: &[usize]) -> Body {
    let h = history.map(|mut h| {
        for f in &mut h.faces {
            if f.change == Change::Kept && f.origins.iter().any(|o| matches!(o, FaceOrigin::Face { face, .. } if chosen.contains(face))) {
                f.change = Change::Modified;
            }
        }
        h
    });
    r.with_checked_history(h, &[(input.face_count(), input.edge_count())])
}

/// Retrim a single support. Resolve the pick on the original body, without healing away
/// split faces, and carry that exact face into the tagged copy in its native order.
pub fn transform_face(b: &Body, at: Vec3, translate: Vec3, origin: Vec3, axis: Vec3, angle: f64) -> Result<Body> {
    const NAME: &str = "transform face";
    let _span = solidcraft_profile::span("kernel", "transform_face");
    b.require_brep(NAME)?;
    let tolerance = exact_pick_reach(b);
    let chosen = b.face_within(at, tolerance)?.ok_or_else(|| KernelError::Invalid(format!("no face at {at}")))?;
    let (sb, ob) = smlib_operand_ordered(b)?;
    let order = ob.ok_or_else(|| KernelError::Failed("transform face: cannot match the body's face order".into()))?;
    let index = if order.faces.is_empty() {
        chosen
    } else {
        order.faces.iter().position(|&face| face == chosen).ok_or_else(|| KernelError::Failed("transform face: missing selected face".into()))?
    };
    let pick = solidcraft_smlib::PickedFace { index, at: at.into(), tolerance };
    let tagged = sb.tagged(0).map_err(|e| failed(NAME, "tag", e))?;
    // Not turned, a flat face moves by the part of the motion along its normal.
    let along = b.planar_face(chosen).filter(|_| angle == 0.0).map(|plane| plane.height(plane.origin + translate));
    let (r, changed) = match tagged.transform_face(pick, translate.into(), origin.into(), axis.into(), angle) {
        Ok(r) => r,
        Err(e) if stopped() => return Err(refused(NAME, None, e)),
        Err(e) => {
            let past = match along.filter(|_| went_past(&e)) {
                Some(along) => crate::swept_face::past_a_neighbour(b, &[chosen], along)?,
                None => None,
            };
            if past.is_none()
                && went_past(&e)
                && let Some(along) = along
                && let Some(healed) = crate::swept_face::without_walls_taken_in(b, chosen, along)?
                && let Some(moved) = crate::swept_face::unless_stopped(transform_face(&healed, at, translate, origin, axis, angle))?
                && crate::swept_face::corners_stay_on_faces(&healed, chosen, along, &moved)?
            {
                let moved = record::after(moved, &healed, &record::counts(&[b]));
                return Ok(moved.with_split_lines(b.splits.clone()).inherit_regularization_protection(b));
            }
            let past = past.ok_or_else(|| refused(NAME, None, e))?;
            return Ok(past.with_split_lines(b.splits.clone()).inherit_regularization_protection(b));
        }
    };
    if !changed {
        solidcraft_smlib::trace::exported(&r, b.record());
        return Ok(b.unchanged_step());
    }
    let (r, h) = finish_run(NAME, b, &sb, Some(order), r)?;
    let mut moved = moved_faces(r, h, b, &[chosen]);
    let apart = solidcore_ops::boolean::kept_so_far();
    if let Some(settled) = crate::swept_face::settled(NAME, b, &[chosen], along, &moved)? {
        if let Some(along) = along.filter(|_| solidcore_ops::boolean::kept_so_far() != apart) {
            // (moved the same way, a face that lies on this one goes into its own solid where this goes out)
            crate::swept_face::one_meant(NAME, b, &[chosen], &[at], [along, -along], &settled)?;
        }
        moved = settled;
    }
    Ok(moved.with_split_lines(b.splits.clone()).inherit_regularization_protection(b))
}

/// [`crate::thicken`] through SMLib: the sheet `b` grown by `thickness` along its faces'
/// normals, or half each way when `symmetric`. Open sheets grow side walls along their rim;
/// closed single-shell sheets become hollow two-shell solids. A result without a volume is refused
/// ([`require_volume`]).
pub(crate) fn thicken(b: &Body, thickness: f64, symmetric: bool) -> Result<Body> {
    thicken_walls(b, thickness, symmetric, false)
}

/// [`thicken`]; with `every_wall`, a wall that stands on several of the sheet's edges (SMLib makes
/// one flat wall along the edges two coplanar faces have on one line) is recorded as made in place
/// of each of them. [`thicken`] leaves such a wall with no origin, as saved designs have it:
/// named, it would change how the faces beside it are named. But a later step whose history is
/// composed with this one's needs every face to come from something.
pub(crate) fn thicken_walls(b: &Body, thickness: f64, symmetric: bool, every_wall: bool) -> Result<Body> {
    if !(thickness.is_finite() && thickness.abs() > 1e-9) {
        return Err(KernelError::Invalid("thickness must be non-zero".into()));
    }
    let closed = !b.is_surface();
    let made = if closed {
        either_offset_edges("thicken", b, || run("thicken", b, Some(thickness.abs()), |s| s.thicken_closed(thickness, symmetric)))
    } else {
        // Each by the rules of #34749 and without them, before the next: a sheet that builds by the usual
        // rules keeps its body, in a fast run as in a certified one. Whichever of the two was refused
        // for a kink, the rules for touching walls are tried.
        let kinked = std::cell::Cell::new(false);
        let by = |rules: ShellRules| either_offset_edges_noting("thicken", b, &kinked, || wall_per_span(b, thickness, symmetric, rules));
        let first = by(ShellRules::Usual);
        touching_walls(b, first, &kinked, || by(ShellRules::TouchingWalls))
    };
    // A flat sheet tens of metres wide can be refused for the fit of its own trims, or get a wall
    // that is off, with no message (#34865): it is tried once more with them lifted onto its plane
    // exactly. Only then, as the walls come out in other faces (a round one whole, not in halves),
    // which designs refer to.
    let flat = if closed || stopped() { None } else { flat_volume(b, thickness.abs())? };
    let (r, h) = match (made, flat) {
        (Err(e), None) => return Err(e),
        (Err(e), _) if stopped() || ends_the_search(&e) => return Err(e),
        (Err(e), Some(want)) => exactly_lifted(b, thickness, symmetric, want)?.ok_or(e)?,
        (Ok(made), Some(want)) if !has_volume(&made.0, want, WALL_KEPT)? => exactly_lifted(b, thickness, symmetric, want)?.unwrap_or(made),
        (Ok(made), _) => made,
    };
    require_volume(&r)?;
    let step = if symmetric { thickness.abs() / 2.0 } else { thickness.abs() };
    // The walls first, while the sheet's edges still carry their tags on both copies.
    let h = h.map(|h| with_edge_walls(h, every_wall)).and_then(|h| with_offsets(&r, b, h, step));
    // Half each way, both skins lie `step` from the sheet and come out as offsets of the same
    // face, so neither has a name of its own (#16784): the one behind keeps the face's.
    let h = if symmetric { h.map(|h| behind_keeps_source(&r, b, h, step)) } else { h };
    Ok(r.with_checked_history(h, &record::counts(&[b])))
}

/// The volume of a sheet that lies in one plane, thickened by `wall`: its area times that. `None`
/// for any other sheet, or one that can't be measured.
fn flat_volume(sheet: &Body, wall: f64) -> Result<Option<f64>> {
    let Some(first) = (sheet.face_count() > 0).then(|| sheet.planar_face(0)).flatten() else { return Ok(None) };
    let normal = first.normal();
    let within = 1e-9 * (1.0 + sheet.size());
    let level = |plane: solidcore_record::Plane| {
        let [at, facing, origin, along] = [plane.origin, plane.normal(), first.origin, normal].map(|v| [v.x, v.y, v.z]);
        solidcore_ops::cap::is_square_plane_at_height(at, facing, origin, along, 0.0, within)
    };
    if !(1..sheet.face_count()).all(|face| sheet.planar_face(face).is_some_and(level)) {
        return Ok(None);
    }
    Ok(measured(sheet)?.map(|m| m.area * wall))
}

/// How far off its volume a flat sheet's first wall may be and still be kept, as a part of that
/// volume. Good walls are up to 4e-6 off, wrong ones 2.6e-5 and more. A good one stays: later
/// steps and saved designs are built on its faces, and some of them fail on the exact wall.
const WALL_KEPT: f64 = 1e-5;

/// The same for the exact wall that takes its place.
const WALL_LIFTED: f64 = 1e-6;

/// Whether `body`'s volume is `want` to within `part` of it. A body that can't be measured
/// passes: nothing shows it is wrong.
fn has_volume(body: &Body, want: f64, part: f64) -> Result<bool> {
    Ok(measured(body)?.is_none_or(|m| (m.volume - want).abs() <= part * want))
}

/// Whether the work on this thread was stopped.
fn stopped() -> bool {
    solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped())
}

/// `body` measured; `None` where that fails, an error only for work that was stopped.
fn measured(body: &Body) -> Result<Option<crate::BodyMeasure>> {
    match crate::measure(body) {
        Ok(m) => Ok(Some(m)),
        Err(e) if stopped() => Err(e),
        Err(_) => Ok(None),
    }
}

/// The flat sheet `b` thickened with its trims lifted onto its plane exactly, where that builds a
/// body of the volume `want`; an error only for work that was stopped.
fn exactly_lifted(b: &Body, thickness: f64, symmetric: bool, want: f64) -> Result<Option<(Body, Option<History>)>> {
    match run("thicken", b, Some(thickness.abs()), |s| s.thicken_lifting_exactly(thickness, symmetric)) {
        Ok(made) => Ok(has_volume(&made.0, want, WALL_LIFTED)?.then_some(made)),
        Err(e) if stopped() => Err(e),
        Err(_) => Ok(None),
    }
}

/// Refuses a thickened sheet that has no volume. SMLib gives the wall by the topology test alone
/// (its walls are offset surfaces, on which it takes no volume), and a sheet left open along a seam
/// whose edges lie on each other can pass that test with walls that cross (#38961). The record `r`
/// holds has every surface written out, so its volume is measured here, and kept with the body for
/// whoever asks next. Work that was stopped, and a panic, are passed on as they are. A wall whose
/// integration fails in any other way (one that does not converge, say) says nothing of the volume,
/// so it is given as it always was.
fn require_volume(r: &Body) -> Result<()> {
    /// How the integration refuses a body that encloses nothing
    /// (`mass::integrator::properties`).
    const NO_VOLUME: &str = "nonpositive mass or volume";
    match crate::measure::measure_mass(r) {
        Ok(m) if m.volume > 0.0 => return Ok(()),
        Ok(_) => {}
        Err(e @ (KernelError::Stopped(_) | KernelError::Internal(_))) => return Err(e),
        Err(e) if e.to_string().contains(NO_VOLUME) => {}
        Err(_) => return Ok(()),
    }
    Err(KernelError::Failed(
        "thicken: the walls do not enclose a volume. If the surface was stitched, a seam may still be open: \
         stitch it again with a larger tolerance"
            .into(),
    ))
}

/// `h`, a symmetric thicken's history (both skins offsets of their source face), with the skin
/// behind each source face (against its normal) recorded as that face, moved (Modified, or Split
/// where it is in pieces), as a one-sided thicken keeps its near skin and an offset solid its
/// moved faces; the skin in front stays its offset. `h` as it was when a skin's side can't be
/// told or a source face lacks a skin on either side.
fn behind_keeps_source(result: &Body, input: &Body, h: History, distance: f64) -> History {
    // Exact geometry only, all from the kernel: a point of the skin face (its closest point to
    // the result's box centre), the source face's closest point to that and its normal there,
    // and which of the two rays from there along the normal reaches the skin, `distance` away.
    let Ok(bounds) = result.exact_bounds() else { return h };
    let centre = (bounds.min + bounds.max) * 0.5;
    let side = |i: usize, face: usize| -> Option<bool> {
        let s = result.closest_to_point(&[i], &[], [centre.x, centre.y, centre.z]).ok()??.to;
        let q = input.closest_to_point(&[face], &[], s).ok()??.to;
        let n = input.face_normal_at(face, Vec3::from(q)).ok()??;
        let nearest = |d: Vec3| -> Option<Option<f64>> {
            let hits = result.face_hits_by_ray(q, [d.x, d.y, d.z]).ok()?;
            Some(hits.iter().filter(|hit| hit.face == i && hit.distance >= distance * 0.5).map(|hit| hit.distance).min_by(f64::total_cmp))
        };
        match (nearest(n)?, nearest(-n)?) {
            (None, Some(_)) => Some(true),
            (Some(_), None) => Some(false),
            // On a closed shell a ray along -n can cross the cavity and hit the far side of the
            // same outer face; the side the skin actually lies on is the hit near `distance`.
            (Some(front), Some(back)) if back <= distance * 1.5 && front > distance * 1.5 => Some(true),
            (Some(front), Some(back)) if front <= distance * 1.5 && back > distance * 1.5 => Some(false),
            _ => None,
        }
    };
    let mut behind: Vec<Option<usize>> = vec![None; h.faces.len()];
    let mut sides: BTreeMap<usize, [usize; 2]> = BTreeMap::new();
    for (i, f) in h.faces.iter().enumerate() {
        let [FaceOrigin::Offset { operand: 0, face }] = f.origins[..] else { continue };
        let Some(back) = side(i, face) else { return h };
        sides.entry(face).or_default()[usize::from(back)] += 1;
        if back {
            behind[i] = Some(face);
        }
    }
    if sides.is_empty() || sides.values().any(|[front, back]| *front == 0 || *back == 0) {
        return h;
    }
    let mut h = h;
    for (f, back) in h.faces.iter_mut().zip(&behind) {
        if let Some(face) = *back {
            let pieces = sides.get(&face).map_or(1, |[_, n]| *n);
            f.origins = vec![FaceOrigin::Face { operand: 0, face }];
            f.change = if pieces > 1 { Change::Split } else { Change::Modified };
        }
    }
    let faces = h.faces.clone();
    for e in &mut h.edges {
        if e.faces.iter().any(|f| behind.get(*f).is_some_and(Option::is_some)) {
            e.origins = record::meeting(&e.faces, &faces);
        }
    }
    h
}

/// [`crate::offset_solid`] through SMLib: the closed solid `b` grown by `distance` along its
/// faces' outward normals (negative: shrunk), the convex edges extended or (`round`) rounded with
/// `distance` as the radius. Each moved face is the face itself, moved (Modified); a round SMLib
/// makes along an edge or at a corner is new.
pub(crate) fn offset_solid(b: &Body, distance: f64, round: bool) -> Result<Body> {
    if !(distance.is_finite() && distance.abs() > 1e-9 && distance.abs() <= 1e6) {
        return Err(KernelError::Invalid("the offset distance must be non-zero and at most 1e6 mm".into()));
    }
    let (r, h) = either_offset_edges("offset", b, || run("offset", b, None, |s| s.offset_solid(distance, round)))?;
    let h = h.map(|mut h| {
        for f in &mut h.faces {
            if f.change == Change::Kept && f.origins.iter().any(|o| matches!(o, FaceOrigin::Face { operand: 0, .. })) {
                f.change = Change::Modified;
            }
        }
        h
    });
    Ok(r.with_checked_history(h, &record::counts(&[b])))
}

/// [`crate::draft`] through SMLib: the faces picked at `at` ([`picked_faces`]; flat, parallel to `pull`)
/// tilted by `angle` about their lines on `neutral`, leaning in going along `pull`; the faces
/// around them extended or trimmed to meet them. A tilted face is the face itself (Modified).
/// A face SMLib can't draft (neither flat nor a cone or cylinder about the pull, or a plane not
/// parallel to it) is "not supported yet", naming which.
pub(crate) fn draft<'a>(b: &Body, faces: impl Into<Draft<'a>>, neutral: &solidcore_record::Plane, pull: Vec3, angle: f64) -> Result<Body> {
    // A draft of 0° tilts nothing, and SMLib refuses it only as "invalid argument for SMLib".
    if !angle.is_finite() || angle == 0.0 || angle.abs() >= std::f64::consts::FRAC_PI_2 - 1e-3 {
        return Err(KernelError::Invalid("draft angle must be between −90° and 90°, and not 0°".into()));
    }
    let pull = pull.normalized().ok_or_else(|| KernelError::Invalid("pull direction".into()))?;
    let normal = neutral.normal().normalized().ok_or_else(|| KernelError::Invalid("neutral plane".into()))?;
    if normal.dot(pull).abs() < 1e-9 {
        return Err(KernelError::Failed("the neutral plane is parallel to the pull direction".into()));
    }
    b.require_brep(DRAFT)?;
    let (sb, order) = smlib_operand_ordered(b)?;
    let picked = match faces.into() {
        Draft::At(at) => whole_round_walls(b, &sb, order.as_ref(), picked_faces(DRAFT, b, &sb, order.as_ref(), at, false)?)?,
        Draft::Numbered(faces) => numbered(b, &sb, order.as_ref(), faces)?,
    };
    draft_picked(b, &sb, order, picked, neutral, pull, normal, angle)
}

/// `picked`, with every curved face picked made whole: the pieces on its surface joined to it, as a
/// round wall is stored split at its seam, so one point tilts the whole wall (#42979). A flat face
/// stays as picked, and so do the pieces of a face split on purpose.
fn whole_round_walls(b: &Body, sb: &Brep, order: Option<&Order>, picked: PickedFaces) -> Result<PickedFaces> {
    let faces = &b.record().faces;
    let curved: Vec<usize> = picked
        .input
        .iter()
        .copied()
        .filter(|&f| faces.get(f).is_some_and(|face| !matches!(face.surface, Surface::Plane { .. } | Surface::PlaneThrough { .. })))
        .collect();
    let mut whole = picked.input.clone();
    whole.extend(crate::offset::with_same_surface(b, &curved).into_iter().filter(|f| !picked.input.contains(f)));
    if whole.len() == picked.input.len() { Ok(picked) } else { numbered(b, sb, order, &whole) }
}

/// Which faces [`draft`] tilts.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Draft<'a> {
    /// The faces at these points ([`picked_faces`]).
    At(&'a [Vec3]),
    /// The faces with these numbers in the body's face order, as a feature that sorts the faces
    /// itself has them (Parting Draft): handed to SMLib by index, as the faces picked at points
    /// are, so the faces drafted are exactly these.
    Numbered(&'a [usize]),
}

/// Faces picked at points, as a slice.
impl<'a> From<&'a [Vec3]> for Draft<'a> {
    fn from(at: &'a [Vec3]) -> Self {
        Draft::At(at)
    }
}

/// Faces picked at points, as an array.
impl<'a, const N: usize> From<&'a [Vec3; N]> for Draft<'a> {
    fn from(at: &'a [Vec3; N]) -> Self {
        Draft::At(at)
    }
}

/// The operation name of [`draft`].
const DRAFT: &str = "draft";

/// The faces `faces` of `b` (by number) as [`draft`] hands them to SMLib: each once, in SMLib's
/// numbering (`sb` the SMLib form `b` keeps, only read here, `order` the record's numbering:
/// [`smlib_operand_ordered`]).
fn numbered(b: &Body, sb: &Brep, order: Option<&Order>, faces: &[usize]) -> Result<PickedFaces> {
    if let Some(f) = faces.iter().find(|&&f| f >= b.face_count()) {
        return Err(KernelError::Invalid(format!("{DRAFT}: the body has no face {f}")));
    }
    let mut input: Vec<usize> = Vec::with_capacity(faces.len());
    for &f in faces {
        if !input.contains(&f) {
            input.push(f);
        }
    }
    let smlib = match order {
        Some(order) => in_smlib_order(DRAFT, &input, order)?,
        None => numbered_apart(DRAFT, b, sb, &input)?,
    };
    Ok(PickedFaces { input, smlib })
}

/// The SMLib face of each face `faces` of `b`, where SMLib numbers its faces apart from `b`'s
/// record (an import that re-shared topology): the SMLib face whose own inside point lies on it
/// ([`one_each`]).
fn numbered_apart(op: &str, b: &Body, sb: &Brep, faces: &[usize]) -> Result<Vec<usize>> {
    // on a copy: the kept form is shared, and reading its face points runs the kernel on it
    let probe = sb.try_clone().map_err(|e| failed(op, "copy for face points", e))?;
    let inside = probe.face_points().map_err(|e| failed(op, "a point inside each face", e))?;
    let reach = exact_pick_reach(b);
    let mut on = Vec::new();
    for p in &inside {
        on.push(b.face_within(Vec3::new(p[0], p[1], p[2]), reach)?);
    }
    one_each(op, &on, faces)
}

/// The SMLib face of each face `faces`, from `on`, the face of `b` each SMLib face's inside point
/// lies on (by SMLib's number). Each face must be met by exactly one SMLib face: none, or two (a
/// point that fell on a neighbour, as one on a tip's edge can), is refused rather than guessed,
/// so a draft never tilts a face it wasn't asked to.
pub(crate) fn one_each(op: &str, on: &[Option<usize>], faces: &[usize]) -> Result<Vec<usize>> {
    faces
        .iter()
        .map(|&f| {
            let mut meeting = on.iter().enumerate().filter(|(_, g)| **g == Some(f)).map(|(j, _)| j);
            match (meeting.next(), meeting.next()) {
                (Some(j), None) => Ok(j),
                (None, _) => Err(KernelError::Failed(format!("{op}: face {f} has no face in SMLib's numbering"))),
                (Some(_), Some(_)) => Err(KernelError::Failed(format!("{op}: face {f} matches more than one face in SMLib's numbering"))),
            }
        })
        .collect()
}

/// The draft of the faces `picked` of `b` (`sb` the SMLib form `b` keeps, `order` its numbering) about
/// `neutral` (its unit `normal`) along the unit `pull`.
#[allow(clippy::too_many_arguments)]
fn draft_picked(
    b: &Body,
    sb: &Brep,
    order: Option<Order>,
    picked: PickedFaces,
    neutral: &solidcore_record::Plane,
    pull: Vec3,
    normal: Vec3,
    angle: f64,
) -> Result<Body> {
    const NAME: &str = DRAFT;
    let tagged = sb.tagged(0).map_err(|e| failed(NAME, "tag", e))?;
    let o = neutral.origin;
    let r = tagged.draft_faces(&picked.smlib, [o.x, o.y, o.z], [normal.x, normal.y, normal.z], [pull.x, pull.y, pull.z], angle).map_err(|e| {
        let face = refused_face(&e).and_then(|f| record_face(order.as_ref(), f, b.face_count()));
        on_face(refused(NAME, None, e), face)
    })?;
    let (r, h) = finish_run(NAME, b, sb, order, r)?;
    Ok(moved_faces(r, h, b, &picked.input))
}

/// The face SMLib's refusal names, by its index among the faces of the copy it was given.
pub(crate) fn refused_face(e: &SmError) -> Option<usize> {
    match e {
        SmError::Refused(solidcore_ops::Error::OffsetRefused { face, .. })
        | SmError::RefusedWithDiagnostic { refusal: solidcore_ops::Error::OffsetRefused { face, .. }, .. } => *face,
        _ => None,
    }
}

/// SMLib's face `face` of a copy numbered by `order` (`faces[i]` the record face of SMLib's face
/// `i`, none for the record's own order) as a face of the body's record, which has `count`
/// faces; `None` where the copy's numbering isn't known or the face isn't the record's.
pub(crate) fn record_face(order: Option<&Order>, face: usize, count: usize) -> Option<usize> {
    let order = order?;
    let mapped = if order.faces.is_empty() { Some(face) } else { order.faces.get(face).copied() };
    mapped.filter(|&f| f < count)
}

/// `error` naming record face `face` of the body, where it is the library's call refused
/// ([`KernelError::Wrapper`]); its failure code kept ([`crate::failure::code_for`]).
pub(crate) fn on_face(error: KernelError, face: Option<usize>) -> KernelError {
    let code = crate::failure::code_for(&error);
    match (error, face) {
        (KernelError::Wrapper { call, mut error, note }, Some(face)) => {
            // a face past `u32::MAX` isn't named: the refusal stands without it
            error.face = u32::try_from(face).ok();
            crate::failure::with_code(KernelError::Wrapper { call, error, note }, code)
        }
        (error, _) => error,
    }
}

/// `h` over `[input]` with each result face that lies `distance` (more than half of it) from
/// the input face it is tagged with recorded as that face's offset, the faces left on their
/// input face Split only where several still share it, and every edge of an offset face as
/// where its faces meet. `None` where a face cannot be measured.
pub(crate) fn with_offsets(result: &Body, input: &Body, mut h: History, distance: f64) -> Option<History> {
    let bounds = result.exact_bounds().ok()?;
    let centre = solidcore_ops::measure::point_bounds_center([bounds.min, bounds.max].map(|p| [p.x, p.y, p.z]))?;
    // Ask solidcore for a point on each exact trimmed result face, then its
    // distance to the exact trimmed source face. A triangle centroid lies
    // inside a curved support and changes with the display tessellation.
    // One call a body: a call a face reads the whole body again for each.
    let (at, sources): (Vec<usize>, Vec<usize>) = h
        .faces
        .iter()
        .enumerate()
        .filter_map(|(i, f)| match f.origins[..] {
            [FaceOrigin::Face { operand: 0, face }] => Some((i, face)),
            _ => None,
        })
        .unzip();
    let asked: Vec<_> = at.iter().map(|&i| (i, centre)).collect();
    let points = result.closest_on_faces(&asked).ok()?;
    let pairs = sources.iter().zip(points).map(|(&face, c)| Some((face, c?.to))).collect::<Option<Vec<_>>>()?;
    let measured = input.closest_on_faces(&pairs).ok()?;
    let mut offset = vec![false; h.faces.len()];
    for ((&i, &face), c) in at.iter().zip(&sources).zip(measured) {
        let d = c?.distance;
        if !d.is_finite() {
            return None;
        }
        if d > distance / 2.0 {
            h.faces[i] = record::generated(vec![FaceOrigin::Offset { operand: 0, face }]);
            offset[i] = true;
        }
    }
    // Faces still on an input face: Split only where several share it.
    let mut uses: BTreeMap<FaceOrigin, usize> = BTreeMap::new();
    for f in &h.faces {
        if let [o @ FaceOrigin::Face { .. }] = f.origins[..] {
            *uses.entry(o).or_default() += 1;
        }
    }
    for f in &mut h.faces {
        if f.change == Change::Split
            && let [o @ FaceOrigin::Face { .. }] = f.origins[..]
            && uses.get(&o) == Some(&1)
        {
            f.change = Change::Modified;
        }
    }
    let faces = h.faces.clone();
    for e in &mut h.edges {
        if e.faces.iter().any(|f| offset.get(*f).copied().unwrap_or(false)) {
            e.origins = record::meeting(&e.faces, &faces);
        }
    }
    Some(h)
}

/// `h` with each face new to the operation that stands on exactly one input edge (its edges
/// tagged with that edge, a thickened sheet's wall) recorded as made in place of that edge; with
/// `every_wall`, one that stands on several too, in place of each ([`thicken_walls`]).
fn with_edge_walls(mut h: History, every_wall: bool) -> History {
    let mut along: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); h.faces.len()];
    for e in &h.edges {
        for o in &e.origins {
            if let EdgeOrigin::Edge { operand: 0, edge } = o {
                for f in &e.faces {
                    if let Some(s) = along.get_mut(*f) {
                        s.insert(*edge);
                    }
                }
            }
        }
    }
    for (f, edges) in h.faces.iter_mut().zip(&along) {
        if f.origins.is_empty() && (edges.len() == 1 || (every_wall && !edges.is_empty())) {
            *f = record::generated(edges.iter().map(|&edge| FaceOrigin::Edge { operand: 0, edge }).collect());
        }
    }
    h
}

#[cfg(test)]
mod plain_check_refusal_tests {
    use super::*;

    #[test]
    fn a_refused_shell_is_said_without_the_list_of_tests() {
        let list = "8 failed tests:\nSmBrep::Test #71 Point: Edge endpoints within face domain\nAssertValid skipped";
        let error = KernelError::Failed(format!("SMLib shell: SMLib's check refuses the result (the body already fails it): {list}"));
        let said = plain_check_refusal(error, 0.202);
        assert_eq!(
            said,
            KernelError::Failed(
                "SMLib shell: SMLib's check refuses the result (the body already fails it): the hollow for a wall of 0.202 mm does not close into a valid solid; another wall thickness may work"
                    .into()
            )
        );
        let other = KernelError::Failed("SMLib shell: history: lost".into());
        assert_eq!(plain_check_refusal(other.clone(), 1.0), other);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore_record::{Loop2, Plane, Region2, Vec2};

    /// (#35649 review) Two tries refused each with a code of its own: the first refusal, which is the
    /// one shown, has its code again after the second, and another error is given none by it.
    #[test]
    fn the_first_of_two_refusals_keeps_its_code() {
        use crate::KernelError as E;
        use crate::failure::{ErrorCode, code_for, remember};
        let refused = |kind| {
            let code = ErrorCode { call: "offset".into(), kind, operation: "offset".into(), class: "refusal".into() };
            Err::<(), E>(remember(E::Failed(format!("SMLib offset: refusal {kind}")), Some(code)))
        };
        let mut codes = FirstCode::default();
        let first = codes.noting(refused(1), |e| e).unwrap_err();
        let second = codes.noting(refused(2), |e| e).unwrap_err();
        assert!(code_for(&first).is_none(), "the second refusal took its place");
        let shown = codes.given_back(first);
        assert_eq!(code_for(&shown).map(|c| c.kind), Some(1));

        let mut codes = FirstCode::default();
        codes.noting(refused(1), |e| e).unwrap_err();
        let shown = codes.given_back(second);
        assert_eq!(code_for(&shown), None, "not the first one's code");
    }

    /// (#35649 review) A refusal of the wall and then the kernel's own defect in a later try: the defect
    /// is the answer, with its code. After a defect the first one stays, and a later refusal hides none.
    #[test]
    fn a_defect_of_a_later_try_goes_before_the_first_refusal() {
        use crate::failure::{ErrorCode, code_for, remember};
        use solidcore_ops::{Error, ErrorKind, OffsetRefusal};
        let phrase = |defect| Error::OffsetRefused {
            face: None,
            why: OffsetRefusal::Phrase { class: ErrorKind::StageFailed, defect, phrase: "a gap's ends".into() },
        };
        let refused = |defect, kind| {
            let code = ErrorCode { call: "offset".into(), kind, operation: "offset".into(), class: "refusal".into() };
            let error = crate::smlib_error("shell", solidcraft_smlib::Error::Refused(phrase(defect)));
            Err::<(), KernelError>(remember(error, Some(code)))
        };
        for (first, second, shown) in [(false, true, 2), (true, false, 1), (true, true, 1), (false, false, 1)] {
            let mut codes = FirstCode::default();
            let error = codes.noting(refused(first, 1), |e| e).unwrap_err();
            codes.noting(refused(second, 2), |e| e).unwrap_err();
            let error = codes.given_back(error);
            assert_eq!(is_the_answer(&error), first || second, "{first} {second}");
            assert_eq!(code_for(&error).map(|c| c.kind), Some(shown), "{first} {second}");
        }
    }

    /// (#39522 review) The drawings of one wall, of which the settlement shows the first refusal or a
    /// later one: a defect that any of them met is the answer where none builds, with its own code. A
    /// stop stays the answer over a defect met before it, and a refusal alone stays the refusal shown.
    #[test]
    fn a_defect_of_any_drawing_is_the_answer_where_none_builds() {
        use crate::failure::{ErrorCode, code_for, remember};
        use solidcore_ops::{Error, ErrorKind, OffsetRefusal};
        let error = |defect, kind: u16| {
            let phrase = format!("a gap's ends, drawing {kind}");
            let why = OffsetRefusal::Phrase { class: ErrorKind::StageFailed, defect, phrase };
            crate::smlib_error("shell", solidcraft_smlib::Error::Refused(Error::OffsetRefused { face: None, why }))
        };
        // (which of the three drawings met a defect, the one the settlement shows, the one told)
        for (met, shown, told) in [
            ([false, true, false], 0, 1),
            ([false, true, false], 2, 1),
            ([true, false, false], 2, 0),
            ([false, false, true], 0, 2),
            ([false, false, false], 0, 0),
        ] {
            let mut codes = FirstCode::default();
            let made: Vec<KernelError> = (0_u16..)
                .zip(met)
                .map(|(kind, defect)| {
                    let code = ErrorCode { call: "offset".into(), kind, operation: "offset".into(), class: "refusal".into() };
                    codes.noting(Err::<(), _>(remember(error(defect, kind), Some(code))), |e| e).unwrap_err()
                })
                .collect();
            let answer = codes.given_back(made[shown].clone());
            assert_eq!(answer, made[told], "{met:?}, {shown} shown");
            assert_eq!(code_for(&answer).map(|c| c.kind), u16::try_from(told).ok(), "{met:?}, {shown} shown");
        }

        let mut codes = FirstCode::default();
        for defect in [false, true] {
            codes.noting(Err::<(), _>(error(defect, 1)), |e| e).unwrap_err();
        }
        let stopped = KernelError::Stopped("shell".into());
        assert_eq!(codes.given_back(stopped.clone()), stopped);
    }

    /// [`require_volume`] refuses a body that encloses nothing (#38961), here a flat 10 × 10
    /// sheet, and passes the wall thickened from it, 10 · 10 · 2 = 200 mm³.
    #[test]
    fn a_thickened_body_must_enclose_a_volume() {
        let square = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]].map(|[x, y]| Vec2::new(x, y));
        let sheet = crate::patch_region(&Plane::XY, &Region2 { outer: Loop2::polygon(&square), holes: vec![] }).unwrap();
        let refused = require_volume(&sheet).unwrap_err().to_string();
        assert!(refused.contains("do not enclose a volume"), "{refused}");

        let wall = thicken(&sheet, 2.0, false).unwrap();
        require_volume(&wall).unwrap();
        let volume = crate::measure(&wall).unwrap().volume;
        assert!((volume - 200.0).abs() < 1e-6, "{volume}");
    }
}
