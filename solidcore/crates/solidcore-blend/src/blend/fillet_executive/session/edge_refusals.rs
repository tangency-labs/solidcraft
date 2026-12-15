//! The session's refusals on its edges, typed ([`BlendRefusal`] in
//! [`SolidError::BlendRefused`]): an edge with no blend (from every preparation), a round
//! too small to change the part or to build (constant circular rounds, before preparation), a
//! variable round of a closed edge whose law ends at another radius (before preparation), a
//! round that cannot end where its edge runs on tangentially and a setback asked for too short
//! or too long (from `DoFilleting`), and a round whose trace found no point to start from
//! where its ball's contact lies off a face it rolls on ([`untraced_round_leaves_its_face`],
//! from the solvers' geometry).
//!
//! Not upstream (solidcore's): upstream fails an edge with no blend edge use with
//! `SM_ERR_INVALID_INPUT`, and the others with `SM_ERR`; each refusal keeps that status
//! ([`SolidError::sm_status`]) and the error info noted. No recursion.

use super::ball_regular::{ball_section_at, rolls_a_ball};
use super::fit_size::BallSearch;
use super::tangent_rollover::{classify, contact_at, is_ball_at, off, side_of};
use super::{FilletBody, FilletObject, FilletSession, SolverObject};
use crate::blend::blend_refusal::{continuation_at, law_ends_apart, round_too_small, BlendRefusal};
use crate::blend::fillet_executive::p1::SmoothSequenceAccess;
use crate::blend::fillet_executive::p3::{FilletExecutive, FitKind};
use crate::blend::fillet_executive::NoRoomReason;
use crate::blend::fillet_geom::p1::{FilStatus, FilletErrorType};
use crate::blend::fillet_solver::p1::{FilletSurfaceGeneratorType, SeamDomain};
use crate::blend::fillet_standard_solver::p1::FilletLaw;
use crate::error::blend::{BlendFailure, SolverFailure};
use crate::error::{
    Bound, Failure, Fit, FitMeasure, SolidError, TargetEdge, SM_ERR, SM_ERR_INVALID_INPUT,
};
use crate::math::Point3;
use crate::topology::edgeuse::p1 as eu;
use crate::topology::{edge, Brep, EdgeId, EdgeuseId, FaceId};
use crate::{EntityRef, Kernel, Result};

const OP: &str = "blend::fillet_executive::session::edge_refusals";

/// The tangency (radians) at which a corner takes two edges as running on, where the
/// corner of the vertex cannot be read: the executive's default (`SetFilletParameters`'
/// 10 degrees).
const DEFAULT_TANGENCY: f64 = 10.0 * (crate::math::PI / 180.0);

impl FilletSession<'_> {
    /// The blend edge use of `edge` ([`Self::blend_edgeuse`]), or the refusal of an edge with
    /// none: [`BlendRefusal::EdgeNotBlendable`] with its reason, status
    /// `SM_ERR_INVALID_INPUT`.
    ///
    /// # Errors
    /// The refusal; those of [`edge::blend_edgeuse_or_why`].
    pub fn blendable_edgeuse(&mut self, k: &Kernel, edge: EdgeId) -> Result<EdgeuseId> {
        match edge::blend_edgeuse_or_why(k, self.objects.target, edge)? {
            Ok(eu) => Ok(eu),
            Err(reason) => {
                Err(BlendRefusal::EdgeNotBlendable { edge, reason }.error(OP, SM_ERR_INVALID_INPUT))
            }
        }
    }

    /// A preparation's result (`SetFilletParameters`) with its refusal of an edge with no
    /// blend edge use typed: the edge its error info names, when it has none.
    pub(super) fn typed_unblendable(&mut self, k: &Kernel, result: Result<()>) -> Result<()> {
        let Err(e) = result else {
            return result;
        };
        if e.sm_status() != Some(SM_ERR_INVALID_INPUT)
            || self.executive.error.code != FilletErrorType::InvalidInput as i32
        {
            return Err(e);
        }
        let Some(FilletObject::Topology(FilletBody::Target, EntityRef::Edge(edge))) =
            self.executive.error.edge
        else {
            return Err(e);
        };
        match edge::blend_edgeuse_or_why(k, self.objects.target, edge)? {
            Err(reason) => {
                Err(BlendRefusal::EdgeNotBlendable { edge, reason }.error(OP, SM_ERR_INVALID_INPUT))
            }
            Ok(_) => Err(e),
        }
    }

    /// The first circular constant round of `edges` (edge i at `radii[i]`, or `radii[0]`
    /// for every edge; its section
    /// `sections[i]` or `sections[0]`) too small to change the part or to build
    /// ([`round_too_small`]), refused as [`BlendRefusal::RoundTooSmall`] with status `SM_ERR`
    /// before the edges are prepared. Edges without a blend edge use are left to the
    /// preparation.
    ///
    /// The check runs under [`crate::topology::Brep::with_rollback`] and keeps nothing: its
    /// queries build the UV trim curves an edge use lacks and refit the edge's tolerance to
    /// them
    /// (`GetBlendEdgeuse`, `EvaluateBinormal`), and on the target that would change the body
    /// before upstream's preparation reads it, a refused round included (an all-edges round
    /// of `Fillet/cyl_on_box_w_fillet.smb` left edges at 1.03e-5 where they stay at 1e-5).
    pub(super) fn refuse_rounds_too_small(
        &mut self,
        k: &Kernel,
        edges: &[EdgeId],
        radii: &[f64],
        sections: &[FilletSurfaceGeneratorType],
    ) -> Result<()> {
        // the check only reads: what its queries build (missing trim curves, a refitted
        // edge tolerance) is put back with the target, never kept (#2715: a snapshot keeps
        // the geometry's owners)
        let refusal = self.objects.target.with_rollback(
            |target| {
                for (i, &e) in edges.iter().enumerate() {
                    let radius = radii.get(i).or_else(|| radii.first()).copied();
                    let section = sections.get(i).or_else(|| sections.first()).copied();
                    let (Some(radius), Some(section)) = (radius, section) else {
                        continue; // a size list the preparation refuses
                    };
                    if section != FilletSurfaceGeneratorType::Circular
                        || !(radius.is_finite() && radius > 0.0)
                    {
                        continue;
                    }
                    if let Some(refusal) = round_too_small(k, target, e, radius)? {
                        return Ok(Some(refusal));
                    }
                }
                Ok(None)
            },
            |_| false,
        )?;
        match refusal {
            Some(refusal) => Err(refusal.error(OP, SM_ERR)),
            None => Ok(()),
        }
    }

    /// The first variable round of `edges` (edge i by `laws[i]`, or `laws[0]` for every edge)
    /// on a closed edge whose law ends at another radius than it starts at, by more than the
    /// body's intersection tolerance ([`law_ends_apart`]), refused as
    /// [`BlendRefusal::LawEndsApart`] with status `SM_ERR` before the edges are prepared.
    ///
    /// # Errors
    /// The refusal; those of [`law_ends_apart`].
    pub(super) fn refuse_law_ends_apart(
        &self,
        k: &Kernel,
        edges: &[EdgeId],
        laws: &[FilletLaw],
    ) -> Result<()> {
        for (i, &e) in edges.iter().enumerate() {
            let Some(law) = laws.get(i).or_else(|| laws.first()) else {
                continue; // no law: the preparation refuses it
            };
            if let Some(refusal) = law_ends_apart(k, self.objects.target, e, law)? {
                return Err(refusal.error(OP, SM_ERR));
            }
        }
        Ok(())
    }

    /// `DoFilleting`'s result with its refusal typed, its status unchanged: a Setback's
    /// refusal noted on the way (a setback asked for too short or too long, or one whose
    /// growth the rails' reach held: [`BlendRefusal::SetbackTooShort`],
    /// [`BlendRefusal::SetbackTooLong`], [`BlendRefusal::SetbackUncertifiedWithinRails`]),
    /// which the later steps return as their own failure; else a round that ends where its
    /// edge runs on tangentially ([`NoRoomReason::TangentContinuationEndUnsupported`]): the
    /// first such end's edge and vertex and the edge not blended that it runs on into
    /// ([`BlendRefusal::ContinuesInto`]), at the tangency of the vertex's corner. A refusal
    /// that names no such data stays as it was.
    pub(crate) fn typed_filleting(&mut self, k: &Kernel, result: Result<()>) -> Result<()> {
        let noted = self.objects.setback_refusal.take();
        let Err(e) = result else {
            return result;
        };
        if let (Some(refusal), Some(code)) = (noted, e.sm_status()) {
            return Err(refusal.error(OP, code));
        }
        if self.executive.error.no_room_reason()
            != Some(NoRoomReason::TangentContinuationEndUnsupported)
        {
            return Err(e);
        }
        let Some(code) = e.sm_status() else {
            return Err(e);
        };
        let mut blended = Vec::new();
        for &solver in &self.executive.solvers {
            if let Ok(edge) = self.objects.smooth_solver_edge0_id(solver) {
                blended.push(edge);
            }
        }
        let ends: Vec<_> = self
            .executive
            .open_ends
            .iter()
            .filter(|end| end.section)
            .map(|end| (end.solver, end.vertex))
            .collect();
        for (solver, vertex) in ends {
            let FilletObject::Topology(FilletBody::Target, EntityRef::Vertex(v)) = vertex else {
                continue;
            };
            let Ok(edge) = self.objects.smooth_solver_edge0_id(solver) else {
                continue;
            };
            let tangency = match self.executive.fillet_corner_of_vertex(vertex)? {
                Some(corner) => self.objects.corner_object(corner)?.tangency_tol_radians,
                None => DEFAULT_TANGENCY,
            };
            let turn = self
                .executive
                .chain_turn
                .map_or(tangency, |t| t.min(tangency));
            let next = continuation_at(k, self.objects.target, edge, v, tangency, turn, &blended)?;
            if let Some(continues_into) = next {
                return Err(BlendRefusal::ContinuesInto {
                    edge,
                    vertex: v,
                    continues_into,
                }
                .error(OP, code));
            }
        }
        Err(e)
    }
}

/// The sections [`untraced_round_leaves_its_face`] solves: at this many equal steps of the
/// edge's parameter, the points strictly between its ends.
const UNTRACED_STEPS: u32 = 8;

/// The samples along a side edge of [`largest_round_reaching_its_face`]'s search: this many
/// equal steps of its parameter, then golden-section steps about the largest.
const SIDE_EDGE_STEPS: u32 = 32;
const SIDE_EDGE_GOLDEN_STEPS: usize = 60;

/// The comment noted for [`untraced_round_leaves_its_face`]'s refusal.
const UNTRACED_LEAVES_FACE: &str =
    "Fillet Error: the round's contact line lies off a face it rolls on all along its edge";

/// Not upstream (#18506): a round whose trace found no point to start from
/// ([`SolverFailure::NoTracePoints`]: both its ends are Ends whose sections lie off the faces,
/// with no G1 knot between) is refused as larger than its faces
/// ([`NoRoomReason::RailLeavesFace`], noted at its edge) where, at every section of its ball
/// between the edge's ends, the contact on one side lies off that side's face: the ball cannot
/// roll on that face anywhere along the edge. The largest size noted is the largest ball that
/// still touches that face, at a point of one of its side edges (an edge of it at an end of the
/// filleted edge, [`largest_round_reaching_its_face`]), less the fit margin (a thousand of the
/// filleted edge's tolerances), where it is found. Where both sides' contacts lie off their
/// faces, each face is sized and the lesser size is noted, at its face; where either face has no
/// such ball the refusal has no size. A round
/// whose contacts reach their faces at some section keeps `error`.
/// An isolated classification probe also keeps `error` when no size was found.
/// The full blend can supply end sections that the isolated round lacks.
///
/// Asked only after the trace has failed, so it never refuses a round that builds. Only a
/// constant ball ([`rolls_a_ball`]) is judged. Its sections are solved at the points strictly
/// between the edge's ends at [`UNTRACED_STEPS`] equal steps of its parameter, on the faces'
/// surfaces extended as the trace extends them ([`ball_section_at`]), each judged only where it
/// is the ball there ([`is_ball_at`], its contacts read past the faces' domains); a section not
/// found is skipped, at least one must be judged, and a solve or a classification that fails
/// ends the search, keeping `error` (only [`SolidError::Unported`] and a cancellation are passed
/// on). The classifications run on a copy of the body (they build edge uses' UV trims), and the
/// solver's trace state is put back after. Bounded: [`UNTRACED_STEPS`] - 1 sections and the side
/// edges' fixed samples, no recursion.
///
/// # Errors
/// [`SolidError::Unported`] and a cancellation from the solves; those of the topology lookups
/// and of copying the body.
pub(super) fn untraced_round_leaves_its_face(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    executive: &mut FilletExecutive<FilletObject>,
    error: SolidError,
) -> Result<SolidError> {
    if !matches!(
        error.root_cause().blend_failure(),
        Some(BlendFailure::Solver(SolverFailure::NoTracePoints))
    ) || rolls_a_ball(solver) != (true, false)
    {
        return Ok(error);
    }
    let base = solver.base();
    let (Some(eu0), Some(eu1)) = (base.edgeuse(0)?, base.edgeuse(1)?) else {
        return Ok(error);
    };
    let offsets = match (base.surface(0)?, base.surface(1)?) {
        (Some(a), Some(b)) => [
            a.surface.offset_distance().abs(),
            b.surface.offset_distance().abs(),
        ],
        _ => return Ok(error),
    };
    let (Some(blended), Some(face0), Some(face1)) = (
        eu::edge(target, eu0)?,
        eu::face(target, eu0)?,
        eu::face(target, eu1)?,
    ) else {
        return Ok(error);
    };
    let faces = [face0, face1];
    let Some(curve) = edge::evaluation_curve(target, blended)? else {
        return Ok(error);
    };
    let ivl = edge::interval(target, blended)?;
    let tolerance = target.tolerance();
    let mut copy = target.clone_standing_for_self()?;
    // the section solves set the solver's trace state: it is put back after
    let saved = solver.base().clone();
    let found = (|| -> Result<Option<([bool; 2], [Point3; 2])>> {
        let mut previous = None;
        let mut judged = false;
        let mut wholly_off = [true, true];
        let mut contacts = [Point3::UNDEF; 2];
        for step in 1..UNTRACED_STEPS {
            k.check_cancelled(OP)?;
            let t = ivl.evaluate(f64::from(step) / f64::from(UNTRACED_STEPS));
            let Some(section) = ball_section_at(
                k,
                &mut copy,
                solver,
                &curve,
                t,
                previous.as_ref(),
                SeamDomain::Extended,
            )?
            else {
                continue;
            };
            if is_ball_at(
                k,
                &copy,
                solver,
                &offsets,
                [true, true],
                &curve,
                t,
                &section,
            )? {
                judged = true;
                for (rail, (off_face, contact)) in
                    wholly_off.iter_mut().zip(contacts.iter_mut()).enumerate()
                {
                    let (Some(&face), true) = (faces.get(rail), *off_face) else {
                        continue;
                    };
                    let uv = section.uv_pos(side_of(rail));
                    *off_face = off(classify(k, &mut copy, face, uv, tolerance)?);
                    if let (true, Some(slot)) = (*off_face, solver.base().surface(rail)?) {
                        *contact = contact_at(k, &slot.surface.surface, uv, true)?;
                    }
                }
                if wholly_off.iter().all(|&w| !w) {
                    return Ok(None);
                }
            }
            previous = Some(section);
        }
        if !judged {
            return Ok(None);
        }
        Ok(wholly_off
            .iter()
            .any(|&w| w)
            .then_some((wholly_off, contacts)))
    })();
    *solver.base_mut() = saved;
    let (wholly_off, contacts) = match found {
        Ok(Some(off_faces)) => off_faces,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Ok(None) | Err(_) => return Ok(error),
    };
    // each side whose contact lies off its face bounds the size: the least of them is noted,
    // and none where a side has no ball reaching its face
    let mut first_off = None;
    let mut least: Option<(f64, Point3, FaceId)> = None;
    let mut every_side_sized = true;
    for (rail, (&w, (&face, &contact))) in wholly_off
        .iter()
        .zip(faces.iter().zip(contacts.iter()))
        .enumerate()
    {
        if !w {
            continue;
        }
        first_off.get_or_insert((face, contact));
        let max = 2.0 * offsets.get(rail).copied().unwrap_or(0.0);
        match largest_round_reaching_its_face(k, target, solver, rail, face, blended, max) {
            Ok(Some((rho, at))) => {
                if least.is_none_or(|(r, _, _)| rho < r) {
                    least = Some((rho, at, face));
                }
            }
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Ok(None) | Err(_) => every_side_sized = false,
        }
    }
    let Some((first_face, contact)) = first_off else {
        return Ok(error);
    };
    let margin = 1000.0 * edge::tolerance(target, blended)?;
    let fit = least
        .filter(|_| every_side_sized)
        .and_then(|(rho, at, face)| {
            let fit = rho - margin;
            (fit > 0.0 && fit.is_finite()).then_some((fit, at, face))
        });
    if executive.classify_only && fit.is_none() {
        return Ok(error);
    }
    let face = fit.map_or(first_face, |(_, _, face)| face);
    let edge_object = FilletObject::Topology(FilletBody::Target, EntityRef::Edge(blended));
    executive.error.note_edge_error(
        Some(edge_object),
        FilStatus::Failure,
        FilletErrorType::NoRoom,
        Some(UNTRACED_LEAVES_FACE),
    );
    executive.error.no_room = Some(NoRoomReason::RailLeavesFace);
    executive.error.side_face = Some(FilletObject::Topology(
        FilletBody::Target,
        EntityRef::Face(face),
    ));
    executive.error.location = Some(fit.map_or(contact, |(_, at, _)| at));
    let mut failure = Failure::new(OP, BlendFailure::NoRoom(NoRoomReason::RailLeavesFace))
        .at(EntityRef::Edge(blended));
    if let Some((size, _, _)) = fit {
        executive.note_fit_radius(size, Some(edge_object), FitKind::Radius);
        failure = failure.with_fit(Fit::closed(
            size,
            FitMeasure::Radius,
            Bound::AtMost,
            Some(TargetEdge::of_target(blended)),
        ));
    }
    Ok(failure.caused_by(error).into_error())
}

/// The largest ball of `solver` that touches its face `face` (on side `rail`) at a point of one
/// of the face's side edges, the edges of it but `blended` at an end of `blended`, and the other
/// face ([`ball_through`], the least such ball through each point, up to `max`), with that
/// point: the size below which the ball's contact comes back onto the face across those edges.
/// Each side edge is sampled at [`SIDE_EDGE_STEPS`] equal steps of its parameter, then
/// [`SIDE_EDGE_GOLDEN_STEPS`] golden-section steps about its largest sample. `None` where no
/// point has such a ball.
///
/// # Errors
/// Those of [`ball_through`] and the topology lookups.
fn largest_round_reaching_its_face(
    k: &Kernel,
    target: &Brep,
    solver: &mut SolverObject,
    rail: usize,
    face: FaceId,
    blended: EdgeId,
    max: f64,
) -> Result<Option<(f64, Point3)>> {
    let p0 = edge::vertex(target, blended)?;
    let ends = [p0, edge::other_vertex(target, blended, p0)?];
    let search = BallSearch::prepare_with_edge(k, target, solver)?;
    let mut found: Option<(f64, Point3)> = None;
    for e in crate::topology::face::p4::edges(target, face, None, false, None)? {
        if e == blended {
            continue;
        }
        let v0 = edge::vertex(target, e)?;
        let v1 = edge::other_vertex(target, e, v0)?;
        if ![v0, v1].iter().any(|v| v.is_some() && ends.contains(v)) {
            continue;
        }
        let Some(side) = edge::evaluation_curve(target, e)? else {
            continue;
        };
        let side = side.clone();
        let ivl = edge::interval(target, e)?;
        let mut rho_at = |s: f64| -> Result<(f64, Point3)> {
            let q = side.evaluate_point(k, ivl.evaluate(s.clamp(0.0, 1.0)))?;
            let rho = search
                .ball_through(k, target, solver, rail, q, max, None)?
                .map_or(f64::NEG_INFINITY, |(rho, _)| rho);
            Ok((rho, q))
        };
        let mut best = (f64::NEG_INFINITY, Point3::UNDEF);
        let mut best_s = 0.0;
        for j in 0..=SIDE_EDGE_STEPS {
            let s = f64::from(j) / f64::from(SIDE_EDGE_STEPS);
            let here = rho_at(s)?;
            if here.0 > best.0 {
                best = here;
                best_s = s;
            }
        }
        if best.0.is_nan() || best.0 <= 0.0 {
            continue;
        }
        let step = 1.0 / f64::from(SIDE_EDGE_STEPS);
        let (mut a, mut b) = ((best_s - step).max(0.0), (best_s + step).min(1.0));
        let golden = 0.5 * (5.0_f64.sqrt() - 1.0);
        let mut x1 = b - golden * (b - a);
        let mut x2 = a + golden * (b - a);
        let mut f1 = rho_at(x1)?;
        let mut f2 = rho_at(x2)?;
        for _ in 0..SIDE_EDGE_GOLDEN_STEPS {
            if f1.0 > f2.0 {
                b = x2;
                x2 = x1;
                f2 = f1;
                x1 = b - golden * (b - a);
                f1 = rho_at(x1)?;
            } else {
                a = x1;
                x1 = x2;
                f1 = f2;
                x2 = a + golden * (b - a);
                f2 = rho_at(x2)?;
            }
        }
        for candidate in [f1, f2] {
            if candidate.0 > best.0 {
                best = candidate;
            }
        }
        if found.is_none_or(|(rho, _)| best.0 > rho) {
            found = Some(best);
        }
    }
    Ok(found)
}
