//! The cliff overflow's session helpers (not upstream): the fork's `sm_HoldsItsLaw`
//! (`source/SMLib/src/SmFilletCliffOverflow.cpp`, tangency-labs/smlib `8ba4667`, `ae2a6de`,
//! rev `68fb9162`; WR-631, WR-638), the refusal notes and each solver's fillet faces, which
//! the trim at creases (`trim_at_creases`, WR-695) reads. The fork's
//! `SmFilletExecutive::SubtractRemovalRegion`, which subtracted the region the blends
//! remove, went with the flag `fillet_overflow_trim_at_creases`: the trim replaced it, as the
//! fork's smlib#79 step 6 deletes it. The construction steps are in
//! [`crate::blend::fillet_cliff_overflow`].
//!
//! | Rust                                       | Fork                                      |
//! |--------------------------------------------|-------------------------------------------|
//! | `SessionObjects::holds_its_law` (private)   | `sm_HoldsItsLaw`                          |
//!
//! Deviations: a round whose radius law has corners is held to its law on its exact pieces, and
//! at a corner to the law's slope on either side
//! (tangency-labs/solidcraft#29652): the fork reads one side's slope, on the surface joined from
//! the pieces, whose row at a corner is neither side's.

use super::{invalid, FilletExecutive, FilletObject, FilletSession, SessionObjects, SolverObject};
use crate::blend::fillet_cliff_overflow::Refusal;
use crate::blend::fillet_executive::p3::{
    BrepCreationAccess, FaceFit, NoRoomReason, SolverGeometryAccess,
};
use crate::blend::fillet_geom::p1::{FilletErrorType, FilletGeomId, FilletSurfaceStorage};
use crate::blend::fillet_solver::p1::FilletSurfaceGeneratorType;
use crate::blend::law_corners::law_corner_pieces_joined_in;
use crate::error::blend::{BlendFailure, CreaseTrimStop, OverflowInput};
use crate::error::{EntityRef, Failure, Result, SolidError, SM_ERR_NULL_POINTER};
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{Vec3, EFF_ZERO, EFF_ZERO_SQRT, PI};
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::topology::{edge, edgeuse::p1 as eu1, FaceId};

const OP: &str = "blend::fillet_executive::session::cliff_overflow";

/// A missing thing the executive built ([`BlendFailure::Defect`] keeping the upstream `NER`
/// status `SM_ERR_NULL_POINTER`), `why` saying why it is always there.
#[track_caller]
fn null_defect(why: &'static str) -> SolidError {
    Failure::new(OP, BlendFailure::Defect { why })
        .with_status(SM_ERR_NULL_POINTER)
        .into_error()
}

/// Why a solver's rolling edge use and its edge are there.
pub(super) const SOLVER_EDGE: &str =
    "a solver has no edge use, or its edge use no edge: a solver rolls \
     on an edge use of the filleted edge it is made for";

/// `smos_Max` of two doubles.
fn smos_max(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}

/// `smos_Min` of two doubles.
fn smos_min(a: f64, b: f64) -> f64 {
    if a < b {
        a
    } else {
        b
    }
}

impl FilletSession<'_> {
    /// `GetFilletErrorInfo()->NoteError(code, comment)` of a [`Refusal`].
    pub(super) fn note_refusal(&mut self, refusal: Refusal) {
        self.executive.note_trim_refusal(refusal);
    }
}

impl FilletSession<'_> {
    /// Not the fork's (SolidCraft #27668): a cliff overflow whose trim at its creases failed
    /// or refused it (`trimmed`), where a chamfer of it overflows a face into the body's
    /// material at an end of mixed convexity
    /// ([`FilletExecutive::end_runs`](crate::blend::fillet_executive::p3::FilletExecutive::end_runs)):
    /// refused as running past its face into the material
    /// ([`NoRoomReason::RailRunsPastFaceIntoMaterial`]), naming the largest size at which
    /// those blends stay on their faces, the least of where a rail passes the far end of
    /// its side at such an end and of [`FilletExecutive::note_fit_on_its_faces`]: below it
    /// the overflow, the trim's cause, is absent. Open, so less the fit margin; the site
    /// named is the bound whose size is noted. Just past that size the flat the trim would
    /// leave on the wall beyond the face is smaller than the tolerance its pieces are sewn
    /// to, and the trim does not sew. Only the blends the failure is at count: where the
    /// trim notes an edge, that edge's blend; a failure it notes on no edge is no blend's. A
    /// cancelled call, a trim refused with its own reason, and a trim with no such blend or no
    /// size named keep the trim's result; the refusal keeps the trim's failure as its cause.
    ///
    /// # Errors
    /// The refusal, or `trimmed`'s; those of the sizing, where it is cancelled or unported.
    pub(super) fn refuse_end_overflow_not_trimmed(
        &mut self,
        k: &mut Kernel,
        trimmed: Result<()>,
    ) -> Result<()> {
        let Err(failed) = trimmed else {
            return Ok(());
        };
        // a trim refused with its own reason keeps it
        if failed.is_unported_or_cancelled()
            || self.executive.error.code == FilletErrorType::NoRoom as i32
        {
            return Err(failed);
        }
        let noted = self.executive.error.clone();
        // a failure the trim notes on no edge is no blend's
        let Some(at) = noted.edge else {
            return Err(failed);
        };
        let mut site: Option<(FilletObject, FaceFit<FilletObject>, f64)> = None;
        for (solver, run) in self.executive.end_runs.clone() {
            let Some(fit) = run.fit.filter(|_| run.into_material) else {
                continue;
            };
            if !self.objects.geometry_generator_is_linear(solver)? {
                continue;
            }
            // a failure the trim notes on an edge is that edge's blend's
            if self.objects.geometry_edge(solver)? != at {
                continue;
            }
            let on_faces = match self
                .executive
                .note_fit_on_its_faces(k, &mut self.objects, solver)
            {
                Ok(on_faces) => on_faces,
                Err(stopped) if stopped.is_unported_or_cancelled() => {
                    self.executive.error = noted;
                    return Err(stopped);
                }
                Err(_) => continue,
            };
            // of the blend's bounds, and of the blends, the one whose size is noted least
            for bound in std::iter::once(fit).chain(on_faces) {
                self.executive.note_open_fit(
                    &self.objects,
                    true,
                    bound.size,
                    bound.kind,
                    solver,
                )?;
                let Some((size, _)) =
                    FilletExecutive::open_fit(&self.objects, bound.size, bound.kind, solver)?
                else {
                    continue;
                };
                if site.as_ref().is_none_or(|(_, _, s)| size < *s) {
                    site = Some((solver, bound, size));
                }
            }
        }
        let Some((solver, fit, _)) = site.filter(|_| self.executive.fit_radius >= 0.0) else {
            self.executive.error = noted;
            return Err(failed);
        };
        let edge = self.objects.geometry_edge(solver)?;
        let refused = self.executive.record_no_room(
            NoRoomReason::RailRunsPastFaceIntoMaterial,
            "Fillet Error: a rail runs off the face it rolls on into the body's material at an end of the blend, and the blend past the face does not trim into the body",
        );
        self.executive.error.edge = Some(edge);
        if let (Some(face), Some(at)) = (fit.face, fit.at) {
            self.executive.error.vertex = None;
            self.executive.error.end_face = None;
            self.executive.error.side_face = Some(face);
            self.executive.error.location = Some(at);
            self.executive.error.no_room_without_site = false;
        }
        refused.map_err(|_| {
            Failure::new(
                OP,
                BlendFailure::NoRoom(NoRoomReason::RailRunsPastFaceIntoMaterial),
            )
            .caused_by(failed)
            .into_error()
        })
    }

    /// Not the fork's (#10843, `generic-blend.md` §3.5): notes the size (open) at which the rails
    /// of each of `blends` stay on their faces, for those that are past it, and whether any is.
    /// Below that size a blend overflows nothing, so an overflow of these blends that could not be
    /// built is absent there. Nothing is noted where a blend of them has no such size (a radius
    /// law), where none is past its own (a blend within its size overflows for another reason,
    /// which that size does not cure, #36093 review), or where a face beside the blend closes to
    /// a point, which no size cures ([`Self::narrowing_vertex`]).
    ///
    /// # Errors
    /// Those of the sizing.
    pub(super) fn note_fits_of_blends_past(
        &mut self,
        k: &mut Kernel,
        blends: &[FilletObject],
    ) -> Result<bool> {
        if self.narrowing_vertex().is_some() {
            return Ok(false);
        }
        let mut past = Vec::new();
        for &solver in blends {
            let Some(fit) = self
                .objects
                .creation_largest_size_on_its_faces(k, solver, None)?
            else {
                return Ok(false);
            };
            let own = self.objects.creation_solver_fit(solver)?;
            if own.is_some_and(|own| own.is_past(fit.size, fit.kind)) {
                past.push((solver, fit));
            }
        }
        for &(solver, fit) in &past {
            self.executive
                .note_open_fit(&self.objects, true, fit.size, fit.kind, solver)?;
        }
        Ok(!past.is_empty())
    }

    /// Whether `blends` are of more than one size: their larger offsets apart by more than their
    /// edges' tolerances.
    ///
    /// # Errors
    /// Those of [`BrepCreationAccess::creation_solver_fit`].
    pub(super) fn sizes_differ(&self, blends: &[FilletObject]) -> Result<bool> {
        let (mut least, mut most, mut within) = (f64::INFINITY, f64::NEG_INFINITY, 0.0);
        for &solver in blends {
            let Some(own) = self.objects.creation_solver_fit(solver)? else {
                continue;
            };
            let Some([a, b]) = own.offsets else { continue };
            let size = a.abs().max(b.abs());
            (least, most, within) = (least.min(size), most.max(size), own.tolerance.max(within));
        }
        Ok(most - least > within)
    }

    /// Not the fork's (#10843): a cliff overflow whose trim at its creases failed (`trimmed`, any
    /// [`CreaseTrimStop`] noted as a bad merge), refused as too large for its faces with the size
    /// at which its blends stay on them ([`Self::note_fits_of_blends_past`]), its words and its
    /// failure kept: a blend past its faces that could not be built said what went wrong in the
    /// trim and named no size to try. A piece on the body's boundary has asked the blends of that
    /// piece already ([`CreaseTrimStop::PieceOnBoundaryAwayFromCreases`]); a refusal with a reason
    /// of its own, and a corner the trim does not build, keep it. Pinned by `blend_room`'s
    /// `an_overflow_that_does_not_trim_names_where_it_stays_on_its_faces`.
    ///
    /// The trim is one for all the blends and says of none that it failed there, so where they are of
    /// different sizes it keeps its words: no size named for one of them is known to build beside the
    /// others, and each may build alone. Pinned by `tangent_rollover`'s
    /// `a_trim_failure_on_no_edge_names_no_window_chamfer`.
    ///
    /// Only for a caller that asks ([`super::with_failures_sized`]): to any other the trim's failure
    /// is the cue to build the blend another way.
    ///
    /// # Errors
    /// The refusal, or `trimmed`'s; those of the sizing, where it is cancelled or unported.
    pub(super) fn size_overflow_not_trimmed(
        &mut self,
        k: &mut Kernel,
        trimmed: Result<()>,
    ) -> Result<()> {
        let Err(failed) = trimmed else {
            return Ok(());
        };
        if !super::failures_sized() {
            return Err(failed);
        }
        let asked = matches!(
            failed.blend_failure(),
            Some(BlendFailure::CreaseTrimNotBuilt(stop))
                if *stop != CreaseTrimStop::PieceOnBoundaryAwayFromCreases
        );
        if !asked || self.executive.error.code != FilletErrorType::BadMerge as i32 {
            return Err(failed);
        }
        let blends = self.executive.solvers.clone();
        match self
            .sizes_differ(&blends)
            .and_then(|differ| Ok(!differ && self.note_fits_of_blends_past(k, &blends)?))
        {
            Ok(true) => {}
            Err(stopped) if stopped.is_unported_or_cancelled() => return Err(stopped),
            Ok(false) | Err(_) => return Err(failed),
        }
        let comment = format!(
            "{}{}",
            self.executive.error.comment,
            super::BUILDS_ON_ITS_FACES
        );
        let refused = self
            .executive
            .record_no_room(NoRoomReason::RailLeavesFace, &comment);
        refused.map_err(|_| {
            Failure::new(OP, BlendFailure::NoRoom(NoRoomReason::RailLeavesFace))
                .caused_by(failed)
                .into_error()
        })
    }
}

impl FilletExecutive<FilletObject> {
    /// Preserve the cause and fit metadata of the sheet boundary construction.
    pub(super) fn note_trim_refusal(&mut self, refusal: Refusal) {
        self.error.code = refusal.code as i32;
        self.error.comment = refusal.comment.into();
        self.error.no_room = refusal.reason;
        self.error.no_room_without_site = true;
        // (not upstream) a refusal noted here is not an earlier classification's
        self.error.corner_cause = None;
    }
}

impl SessionObjects<'_> {
    /// The fork's `sm_HoldsItsLaw`: whether a variable round on planar faces holds its
    /// radius law between the filleted edge's ends.
    ///
    /// The round's point on the touch circle of the ball at each of seven points along the
    /// edge, in the wedge's bisector plane, must lie on the fillet surface, to twenty times
    /// the solver's tolerance and a ten-thousandth of the radius; of the two angles the
    /// planes make, and the bisector either way, the one that fits. Rounds of other solvers,
    /// with other than a circular section, on faces that are not both planes, with other
    /// than one fillet geometry, or along an edge that is not straight, pass.
    ///
    /// The point is on the round's touch circle, not the great circle (the fork's
    /// tangency-labs/smlib@8bedf89 = d01d7b0's 6007a3d, WR-685; its first `sm_HoldsItsLaw`
    /// took the great circle's point `r (1 / sin(a/2) - 1)` off the edge): the ball's
    /// centre `r / sin(a/2)` off the edge on the bisector, the circle square to the
    /// centres' line, its centre moved along that line by `-r dr/ds` (`s` the
    /// centres' arc length) and its radius `r sqrt(1 - (dr/ds)^2)`, its point in the
    /// bisector plane on the edge's side; the law's value and slope are read with `SER`.
    ///
    /// Not the fork's (tangency-labs/solidcraft#29652): where the law has corners, the point
    /// must lie on one of the exact pieces the surface is joined from (the round is built from
    /// them), and at a corner both sides' points must, each with its own side's slope.
    pub(super) fn holds_its_law(&self, k: &Kernel, solver: FilletObject) -> Result<bool> {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("object is not a solver"));
        };
        let object = self.solver(id)?;
        let SolverObject::VariableRadius(vr) = object else {
            return Ok(true);
        };
        let base = object.base();
        if base.fsg.as_ref().map(
            crate::blend::fillet_solver::p1::FilletSurfaceGenerator::fillet_surface_generator_type,
        ) != Some(FilletSurfaceGeneratorType::Circular)
        {
            return Ok(true);
        }
        let mut normals = [Vec3::UNDEF; 2];
        for (rail, normal) in normals.iter_mut().enumerate() {
            let offset = base.surface(rail)?.ok_or_else(|| {
                null_defect(
                    "a loaded solver has no offset surface for a rail: the solver set-up \
                         gives each rail the offset of its face's surface before the solver is \
                         loaded",
                )
            })?;
            let planar = offset.surface.base_surface().is_planar(k, EFF_ZERO)?;
            if !planar.is_planar {
                return Ok(true);
            }
            *normal = planar.normal;
        }
        let [n0, n1] = normals;
        let phi = det::acos(smos_max(-1.0, smos_min(1.0, n0.dot(n1))));
        let [geom] = base.fillet_geoms[..] else {
            return Ok(true);
        };
        let Some(fillet) = self.fillet_surface(geom)? else {
            return Ok(true);
        };
        // the round's surfaces, each with its domain: its exact pieces between its law's
        // corners, or itself
        let pieces = law_corner_pieces_joined_in(k, &base.law_corner_pieces, fillet)?
            .and_then(|i| base.law_corner_pieces.get(i))
            .map_or_else(
                || std::slice::from_ref(fillet),
                |kept| kept.pieces.as_slice(),
            );
        let mut round = Vec::new();
        for piece in pieces {
            let piece = piece.clone_for_evaluation()?;
            let domain = piece.natural_uv_domain_with_nurb(k)?;
            round.push((piece, domain));
        }
        let eu = base.edgeuse(0)?.ok_or_else(|| null_defect(SOLVER_EDGE))?;
        let target = &*self.target;
        let e = eu1::edge(target, eu)?.ok_or_else(|| null_defect(SOLVER_EDGE))?;
        let curve = edge::curve(target, e)?.ok_or_else(|| {
            SolidError::blend(
                OP,
                BlendFailure::OverflowInputMissing(OverflowInput::EdgeCurve),
            )
        })?;
        if !curve.is_linear(k, EFF_ZERO, false)?.linear {
            return Ok(true);
        }
        let interval = edge::interval(target, e)?;
        let tol = 20.0 * base.approx_tol_3d;
        // (the law evaluates through its own caches: a copy, the solver stays shared)
        let mut law = vr.law.clone();
        // the fork's tangency-labs/smlib@8bedf89 (= d01d7b0's 6007a3d; WR-685): the round
        // touches each ball along its touch circle, not its great circle
        let mut holds = true;
        let mut i = 1;
        while i < 8 && holds {
            let t = interval.evaluate(f64::from(i) / 8.0);
            i += 1;
            let edge_pv = curve.evaluate(k, t, 1, true, false)?;
            let [pnt, edge_d, ..] = *edge_pv.as_slice() else {
                return Err(SolidError::blend(
                    OP,
                    BlendFailure::Defect {
                        why: "the filleted edge's curve evaluated with one derivative gives no \
                              point and derivative: a curve's evaluation returns its point and \
                              each derivative asked for",
                    },
                ));
            };
            let [r, after, _] = law.evaluate_side(t, &vr.law_interval, vr.law_orientation, true)?;
            let [_, before, _] =
                law.evaluate_side(t, &vr.law_interval, vr.law_orientation, false)?;
            let radius = r.abs();
            // the law's slopes there: one, or each side's at a corner
            let slopes = [Some(after), (before != after).then_some(before)];
            for dr in slopes.into_iter().flatten() {
                // d|r|/dT
                let slope = if r < 0.0 { -dr } else { dr };
                // The ball's centre on the wedge's bisector, r / sin(a/2) off the edge, and the
                // touch circle's point on the bisector plane toward the edge. The planes'
                // normals are both outward (or inward), the bisector along their sum and the
                // angle pi less theirs, or one of each, the bisector along their difference.
                let mut fits = false;
                let mut c = 0;
                while c < 4 && !fits {
                    let bisector = if c < 2 { n0 + n1 } else { n0 - n1 };
                    let angle = if c < 2 { PI - phi } else { phi };
                    let sign = if c % 2 == 1 { -1.0 } else { 1.0 };
                    c += 1;
                    let len = bisector.length();
                    if len <= EFF_ZERO_SQRT || angle <= EFF_ZERO_SQRT {
                        continue;
                    }
                    let out = bisector * (sign / len); // edge to centre
                    let off = 1.0 / det::sin(angle / 2.0);
                    let centre = pnt + out * (radius * off);
                    let along = edge_d + out * (slope * off); // dC/dT
                    let speed = along.length();
                    if speed <= EFF_ZERO {
                        continue;
                    }
                    let along = along / speed;
                    let rate = slope / speed; // dr/ds
                    if rate.abs() >= 1.0 {
                        continue;
                    }
                    let to_edge = -out - along * (-out).dot(along);
                    let to_edge_len = to_edge.length();
                    if to_edge_len <= EFF_ZERO {
                        continue;
                    }
                    let middle = centre
                        + along * (-radius * rate)
                        + to_edge * (radius * (1.0 - rate * rate).sqrt() / to_edge_len);
                    for (piece, domain) in &round {
                        let dropped = piece.drop_point::<NoObject>(
                            k,
                            middle,
                            domain,
                            &DropPointOptions::default(),
                        )?;
                        fits = dropped.success && dropped.gap <= tol + 1.0e-4 * radius;
                        if fits {
                            break;
                        }
                    }
                }
                holds = holds && fits;
            }
        }
        Ok(holds)
    }

    /// The face of the intermediate body each of `solver`'s fillet geometries' surfaces is
    /// on (`pFG->GetFilletSurface()->GetOwner()` in `m_pFilletBrep`), `None` for none; each of
    /// its faces for one built at its law's corners there
    /// ([`FilletSession::build_law_corners_in_sheet`]).
    pub(super) fn fillet_faces(
        &self,
        solver: FilletObject,
    ) -> Result<Vec<(FilletGeomId, Option<FaceId>)>> {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("object is not a solver"));
        };
        let body =
            self.intermediate_identity(EntityRef::Brep(crate::topology::BrepId::from_index(0)))?;
        let mut out = Vec::new();
        for &g in &self.solver(id)?.base().fillet_geoms {
            let built = self.round_faces.iter().filter(|&&(of, _)| of == g);
            let before = out.len();
            out.extend(built.map(|&(_, face)| (g, Some(face))));
            if out.len() > before {
                continue;
            }
            let face = match self.pseudo.geom(g)?.fillet_surface {
                Some(FilletSurfaceStorage::ManagedFace { body: owner, face }) if owner == body => {
                    Some(face)
                }
                _ => None,
            };
            out.push((g, face));
        }
        Ok(out)
    }
}
