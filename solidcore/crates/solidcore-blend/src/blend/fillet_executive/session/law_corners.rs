//! A round turning at its radius law's corners, split there on the live session (not
//! upstream): the fork's `SmFilletExecutive::NoteRadiusCornerSurfaces`,
//! `SplitFilletFacesAtRadiusCorners` and `sm_ReplaceIsoCrvOnSurf`
//! (`source/SMLib/src/SmFilletExecutive.cpp`, tangency-labs/smlib@6eecf04, with 58d03ef's
//! copy of the pieces; WR-685's law-corner addendum, #2273).
//!
//! The circular section skins a round whose radius law has a corner piece by piece and
//! joins the pieces C0 there ([`crate::blend::fillet_standard_solver::p1::CircularCrossSectionFsg::piecewise_surface`]);
//! SMLib's check refuses a face (and the edges round it) with such a kink inside. The
//! merge gives the target copies of the fillet faces and drops the fillet B-rep, so the
//! surfaces are noted before it (with the pieces kept for them, where a corner dips or
//! peaks) and found again after it by their equality: each face on one is split at its
//! law's corners, its surface cut back to the side it lies on, and the new edges
//! along the turn given the iso curve of the surface they lie on, exactly. Where a corner
//! dips or peaks, the faces are then rebuilt as the union of the balls (`BuildLawCorners`,
//! 7babe17 with 62fcc82 and 58d03ef): each side its exact piece, the corner ball's zone a
//! face of its own at a dip, the sides ending on their crossing at a peak.
//!
//! | Rust | Fork |
//! |------|------|
//! | `FilletSession::note_radius_corner_surfaces` (crate) | `SmFilletExecutive::NoteRadiusCornerSurfaces` |
//! | `FilletSession::split_fillet_faces_at_radius_corners` (crate) | `SmFilletExecutive::SplitFilletFacesAtRadiusCorners` |
//! | `FilletSession::build_law_corners` (private) | `SmFilletExecutive::BuildLawCorners` |
//! | `replace_iso_crv_on_surf` (private) | `sm_ReplaceIsoCrvOnSurf` |
//! | `faces_of_pieces` (private) | `sm_PieceOfFace`, in `BuildLawCorners`' two loops |
//! | `edge_between` (private) | `sm_EdgeBetween` |
//!
//! Deviations: the noted copies and their pieces are one list
//! (`m_vRadiusCornerSurfaces`, `m_vRadiusCornerPieces`), owned by the session and emptied
//! by the split. Not the fork's (#22141): a round is noted where pieces are kept for it,
//! and its faces split at the pieces' joints, the law's corners exactly, where the fork
//! splits them at the C0 knots its continuity search finds
//! (`SmBrep::SubdivideFaceAtDiscontinuities`). That search samples the surface and takes a
//! kink whose normals are within one degree for G1; both sides of a law corner touch the
//! corner ball, so their normals there differ only by the angle between the two touch
//! circles, and a corner where the law's slope jumps a little was missed: one face turning
//! inside, its exact pieces dropped. Not the fork's (#16651): a chamfer by its definition whose chord creases
//! where a foot crosses a face's G1-only knot line
//! ([`crate::surface::procedural_blend::ProceduralBlend::chord_creases`]) is noted too,
//! with those knots, and split at them alone; each side keeps the definition, its net
//! trimmed to the side. Where such a crease lies so close to the face's end that the split
//! makes no edge there, the net is carried straight on past it instead
//! (`carry_past_end_creases`, tangency-labs/solidcraft#39433). The split's loop passes over a
//! face the rebuild of an earlier one removed
//! (the fork's list would hold a deleted face there). With `Kernel::blend_face_log` on, a
//! dip's zone is marked as a corner ball's patch (#2489; not the fork's). Not the fork's
//! (not #16651's either): a round whose rails turn at a station of its net
//! ([`crate::surface::procedural_blend::ProceduralBlend::rail_creases`]) is noted too, but
//! split only in a body the solid check refuses for kinks alone, and only where the split makes
//! it pass (`split_at_rail_creases`): a round it takes whole stays whole, as does one the split
//! cannot take. Not the fork's
//! (#22021): a dip's zone is made through its circles' points taken onto the corner ball's
//! sphere, so that it lies on the sphere its definition names. Not the fork's (#29648): where
//! the law turns so little at a peak that no crossing is traced, the sides end on the first
//! side's end section, if it lies on the second within the pieces' accuracy. Not the fork's
//! (tangency-labs/solidcraft#29652): a round past its faces (a cliff overflow) whose law dips or
//! peaks is split and built the same way on the intermediate body, before the trim at the creases
//! ([`FilletSession::build_law_corners_in_sheet`]): the trim then cuts the exact round, and may
//! cut it across a corner, where the corner's edge would not be whole after it. No recursion.

use super::trim_at_creases::{own_sheet_geometry, with_body_env_of};
use super::{FilletObject, FilletSession, SessionObjects, SolverObject};
use crate::blend::definition_check::{BlendFaceKind, CornerKind};
use crate::blend::fillet_corner::p1::nurbs_curve;
use crate::blend::fillet_executive::p3::FaceStitchAccess;
use crate::blend::fillet_geom::p1::{FilletGeomId, FilletSurfaceStorage};
use crate::blend::law_corners::{
    arc_between, curve_between, find_law_corner_pieces, note_built_before_the_trim,
    note_left_to_wider_search, sphere_zone, traced_crossings_only, LawCornerKind, LawCornerPieces,
};
use crate::curve::curve::{Curve, CurveKind};
use crate::error::blend::{BlendFailure, LawCornerSearch};
use crate::error::{EntityRef, Failure, Result, SolidError, SM_ERR, SM_ERR_NULL_POINTER};
use crate::geom::attribute::AttributeStore;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::object::ObjectRef;
use crate::kernel::Kernel;
use crate::math::{Point3, EFF_ZERO_SQRT};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::surface::procedural_blend::corner::CornerDefinition;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p1::faces as brep_faces;
use crate::topology::brep::p2::OldSurface;
use crate::topology::brep::p3::brep_copy;
use crate::topology::brep::p3::{self, orient_trimmed_surfaces};
use crate::topology::brep::p4::stitch_faces;
use crate::topology::brep::p7::{make_face_with_curves, unstitch, FaceCurvesInput};
use crate::topology::brep::{outward_solid_failure, solid_allowing_kinks_failure, SolidTest};
use crate::topology::edge::{self, NotificationStores};
use crate::topology::face::p1::{calculate_uv_domain_from_uv_trim_curves, shrink_geometry};
use crate::topology::topology::NotifyRecords;
use crate::topology::topology_traverser::Marks;
use crate::topology::vertex;
use crate::topology::{Brep, BrepId, EdgeId, FaceId};

const OP: &str = "blend::fillet_executive::session::law_corners";

/// A reviewed defect of the law corners' split or exact round, `why` saying why, with the
/// status the fork returns there (`SM_ERR`, or `SM_ERR_NULL_POINTER` for its `NER`).
fn defect(why: &'static str, status: i32) -> SolidError {
    Failure::new(OP, BlendFailure::Defect { why })
        .with_status(status)
        .into_error()
}

/// The exact round's search for `what` at law corner `corner` found nothing
/// ([`BlendFailure::LawCornerNotFound`], the fork's `NER`).
fn not_found(corner: usize, what: LawCornerSearch) -> SolidError {
    SolidError::blend(OP, BlendFailure::LawCornerNotFound { corner, what })
}

/// Places looked at along a curve, its two ends among them.
const PLACES: u32 = 17;

/// The points of `curve` at [`PLACES`] even steps of its interval.
fn places(k: &Kernel, curve: &Curve) -> Result<Vec<Point3>> {
    let ivl = curve.natural_interval();
    let step = ivl.length() / f64::from(PLACES - 1);
    (0..PLACES)
        .map(|i| curve.evaluate_point(k, ivl.min() + f64::from(i) * step))
        .collect()
}

/// Whether `curve` lies on `surface` within `tol`, at every one of its [`places`].
fn lies_on(k: &Kernel, curve: &Curve, surface: &Surface, tol: f64) -> Result<bool> {
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    for p in places(k, curve)? {
        let drop = surface.drop_point::<NoObject>(k, p, &domain, &DropPointOptions::default())?;
        // (a NaN gap is not within it)
        if !(drop.success && drop.gap <= tol) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Which crossing search failed, none of `curves` (the sides' intersection) running between
/// the rail points: nothing traced, closed curves only (no arc of one the corner's), or
/// curves that miss a point. A curve that stays within `tol` of its start is a point where
/// the sides touch, as where a round closes on itself, and no crossing.
fn why_no_crossing<'a>(
    k: &Kernel,
    curves: impl IntoIterator<Item = &'a Curve>,
    tol: f64,
) -> Result<LawCornerSearch> {
    let mut why = LawCornerSearch::CrossingNotTraced;
    for curve in curves {
        let points = places(k, curve)?;
        let (Some(&start), Some(&end)) = (points.first(), points.last()) else {
            continue;
        };
        if !start.closer_than(tol, end) {
            return Ok(LawCornerSearch::Crossing);
        }
        if points.iter().any(|&p| !start.closer_than(tol, p)) {
            why = LawCornerSearch::CrossingClosed;
        }
    }
    Ok(why)
}

/// Why a face split from a law round has a surface: the split gives each face a piece of
/// the round's surface, which the face had (a face without one is not split).
const SPLIT_FACE_SURFACE: &str = "a face split from a round at its law corners has no surface: \
     the split gives each face a piece of the round's surface";

/// The body a round's faces are split and built in at its law's corners.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RoundBody {
    /// The target, once the round is in it.
    Target,
    /// The intermediate body, before the trim at the creases: an open sheet.
    Sheet,
}

/// Why the session's intermediate body is there when a round is built in it.
const SHEET: &str = "the session has no intermediate body, or one without an issued identity, \
     when a round past its faces is built at its law's corners: the executive has just made it, \
     and the trim takes it only after";

impl SessionObjects<'_> {
    /// The body `on` names.
    ///
    /// # Errors
    ///
    /// A [`BlendFailure::Defect`] for an intermediate body that is not there.
    fn round_body(&mut self, on: RoundBody) -> Result<&mut Brep> {
        self.round_body_parts(on).map(|(body, ..)| body)
    }

    /// The body `on` names, with the session's notification records and attributes, which
    /// hold those of both bodies.
    ///
    /// # Errors
    ///
    /// As [`Self::round_body`].
    pub(super) fn round_body_parts(
        &mut self,
        on: RoundBody,
    ) -> Result<(&mut Brep, &mut NotifyRecords, &mut AttributeStore)> {
        let body = match on {
            RoundBody::Target => &mut *self.target,
            RoundBody::Sheet => self
                .intermediate
                .as_mut()
                .ok_or_else(|| defect(SHEET, SM_ERR_NULL_POINTER))?,
        };
        Ok((body, &mut self.notification_records, &mut self.attributes))
    }

    /// The serial of the issued identities of the body `on` names.
    ///
    /// # Errors
    ///
    /// As [`Self::round_body`], also for an intermediate body without one.
    pub(super) fn round_body_serial(&self, on: RoundBody) -> Result<u64> {
        match on {
            RoundBody::Target => Ok(self.target_serial),
            RoundBody::Sheet => self
                .intermediate
                .as_ref()
                .and_then(Brep::notify_serial)
                .ok_or_else(|| defect(SHEET, SM_ERR_NULL_POINTER)),
        }
    }
}

/// A fillet surface noted before the merge to be split where it turns.
#[derive(Debug)]
pub(super) struct RadiusCornerSurface {
    /// The fillet geometry it is the surface of.
    geom: FilletGeomId,
    /// A copy of the surface, to find its faces again after the merge.
    surface: Surface,
    /// Its kept pieces where a law corner dips or peaks: the faces are rebuilt there.
    pieces: Option<LawCornerPieces>,
    /// The knots `(u, v)` it turns at: a round's law corners (#22141), (#16651) a chamfer's
    /// creases, or a round's rail creases at a C0 station of a tangent chain.
    knots: (Vec<f64>, Vec<f64>),
    /// Which of those it is noted for.
    noted_for: NotedFor,
}

/// What a fillet surface is noted to be split for ([`RadiusCornerSurface`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NotedFor {
    /// Its radius law's corners (#22141).
    LawCorners,
    /// A chamfer's chord creases (#16651): found again by its definition too, and it must be.
    ChordCreases,
    /// A round's rail creases: found again by its definition too, and split only where the body
    /// is refused for them ([`FilletSession::split_at_rail_creases`]).
    RailCreases,
}

impl FilletSession<'_> {
    /// `NoteRadiusCornerSurfaces` (the fork's 6eecf04, 58d03ef): copies of the fillet
    /// surfaces of the solvers whose radius has a corner, those skinned piece by piece
    /// (matched to their kept pieces by their corners, [`find_law_corner_pieces`]), each
    /// with the corners as the knots to split it at (#22141) and a copy of its pieces where
    /// a corner dips or peaks.
    ///
    /// # Errors
    ///
    /// Those of the solvers' corners, the geometries' surfaces and the pieces' match.
    pub(super) fn note_radius_corner_surfaces(&mut self, k: &Kernel) -> Result<()> {
        let mut noted = Vec::new();
        for index in 0..self.objects.solvers.len() {
            // `GetRadiusCornerParameters` (virtual): the variable radius solver's
            let geoms = match self.objects.solvers.get(index).and_then(Option::as_ref) {
                Some(SolverObject::VariableRadius(vr)) => {
                    if vr.radius_corner_parameters()?.is_empty() {
                        continue;
                    }
                    vr.curve_based.solver.fillet_geoms()
                }
                _ => continue,
            };
            for geom in geoms {
                // (the surface is the intermediate body's face's by now)
                let Some(surface) = self.objects.fillet_surface(geom)? else {
                    continue;
                };
                let copy = surface.clone();
                // the pieces kept with the same corners: the surface turns at their joints
                let base = self
                    .objects
                    .solvers
                    .get_mut(index)
                    .and_then(Option::as_mut)
                    .ok_or_else(|| {
                        defect(
                            "a solver whose fillet surfaces are noted at their law corners is \
                             gone: it was read at the same index just before",
                            SM_ERR_NULL_POINTER,
                        )
                    })?
                    .base_mut();
                let Some(kept) = find_law_corner_pieces(k, &mut base.law_corner_pieces, &copy)?
                    .and_then(|i| base.law_corner_pieces.get(i))
                else {
                    // (skinned whole: no corner inside it)
                    continue;
                };
                noted.push(RadiusCornerSurface {
                    geom,
                    surface: copy,
                    knots: (kept.corner_knots(), Vec::new()),
                    // the exact round where a law corner dips or peaks
                    pieces: kept.has_dip_or_peak().then(|| kept.clone()),
                    noted_for: NotedFor::LawCorners,
                });
            }
        }
        // (not the fork's, #16651) a chamfer by its definition whose feet's s-derivatives
        // jump where a face is only G1 creases along the chord there
        // ([`ProceduralBlend::chord_creases`]): its face is split there as at a radius
        // corner, each side keeping the definition (the net trimmed to it)
        for index in 0..self.objects.solvers.len() {
            let geoms = match self.objects.solvers.get(index).and_then(Option::as_ref) {
                Some(SolverObject::VariableRadius(_)) | None => continue,
                Some(solver) => solver.base().fillet_geoms(),
            };
            for geom in geoms {
                let Some(surface) = self.objects.fillet_surface(geom)? else {
                    continue;
                };
                let SurfaceKind::ProceduralBlend(pb) = surface.kind() else {
                    continue;
                };
                // a chamfer at its chord's creases; a round where a rail turns at a station
                // of its net (a tangent chain's vertex where its edges meet at a small angle)
                let (creases, noted_for) = if pb.chamfer().is_some() {
                    (pb.chord_creases()?, NotedFor::ChordCreases)
                } else {
                    match pb.rail_creases() {
                        Ok(creases) => (creases, NotedFor::RailCreases),
                        Err(e) if e.is_cancelled() => return Err(e),
                        // a net its creases are not read on is left whole
                        Err(_) => continue,
                    }
                };
                if creases.0.is_empty() && creases.1.is_empty() {
                    continue;
                }
                noted.push(RadiusCornerSurface {
                    geom,
                    surface: surface.clone(),
                    pieces: None,
                    knots: creases,
                    noted_for,
                });
            }
        }
        self.objects.radius_corner_surfaces.extend(noted);
        Ok(())
    }

    /// Not the fork's (tangency-labs/solidcraft#29652): the rounds noted by
    /// [`Self::note_radius_corner_surfaces`] whose law dips or peaks, split and built exactly
    /// there ([`Self::build_law_corners`]) in the intermediate body, for a round past its faces
    /// before the trim at its creases. The trim cuts the exact round then: the joined surface
    /// is off it beside a corner (its row there is the mean of the two sides' touch circles),
    /// and where a crease crosses the corner, the edge there would end on the crease, not on
    /// the rail points it is built between. Those rounds leave the noted list, and
    /// [`SessionObjects::fillet_faces`] gives the faces each was built into.
    ///
    /// # Errors
    ///
    /// Those of the split and of [`Self::build_law_corners`]; a [`BlendFailure::Defect`] for a
    /// noted round without its face in the intermediate body.
    pub(super) fn build_law_corners_in_sheet(&mut self, k: &mut Kernel) -> Result<()> {
        crate::profile::profile_scope!(k, "blend::session::build_law_corners_in_sheet");
        let (rounds, others): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.objects.radius_corner_surfaces)
                .into_iter()
                .partition(|noted| noted.pieces.is_some());
        self.objects.radius_corner_surfaces = others;
        if rounds.is_empty() {
            return Ok(());
        }
        note_built_before_the_trim();
        let sheet = self.objects.round_body(RoundBody::Sheet)?;
        let editing = sheet.editing_enabled();
        sheet.set_editing_enabled(true);
        let built = self.build_noted_rounds_in_sheet(k, &rounds);
        // (the unstitch binds geometry under the body's own naming: the session's, as the
        // bound of the open ends leaves it, also after an error)
        let sheet = self.objects.round_body(RoundBody::Sheet)?;
        sheet.set_editing_enabled(editing);
        let owned = own_sheet_geometry(sheet);
        built.and(owned)
    }

    /// The body of [`Self::build_law_corners_in_sheet`] on the noted `rounds`.
    fn build_noted_rounds_in_sheet(
        &mut self,
        k: &mut Kernel,
        rounds: &[RadiusCornerSurface],
    ) -> Result<()> {
        let body = self
            .objects
            .intermediate_identity(EntityRef::Brep(BrepId::from_index(0)))?;
        for round in rounds {
            let face = match self.objects.pseudo.geom(round.geom)?.fillet_surface {
                Some(FilletSurfaceStorage::ManagedFace { body: owner, face }) if owner == body => {
                    face
                }
                _ => {
                    return Err(defect(
                        "a round noted at its law's corners has no face in the intermediate \
                         body: its surface was noted from that face just before",
                        SM_ERR_NULL_POINTER,
                    ))
                }
            };
            let faces = self.split_noted_face(k, RoundBody::Sheet, face, round)?;
            if let Some(&face) = faces.first() {
                self.objects.pseudo.geom_mut(round.geom)?.fillet_surface =
                    Some(FilletSurfaceStorage::ManagedFace { body, face });
            }
            let built = faces.into_iter().map(|face| (round.geom, face));
            self.objects.round_faces.extend(built);
        }
        Ok(())
    }

    /// `SplitFilletFacesAtRadiusCorners` (the fork's 6eecf04): each face of the target on
    /// a surface noted by [`Self::note_radius_corner_surfaces`] split at its noted knots
    /// (the fork's `SmBrep::SubdivideFaceAtDiscontinuities` at the surface's C0 knots; here
    /// the law's corners exactly, #22141), each resulting face's surface cut
    /// at the turns to the side the face lies on and the face shrunk back to it, and the
    /// split's edges given the iso curves they lie along. Empties the noted list.
    ///
    /// # Errors
    ///
    /// Those of the surface equality, the split, the knot search, the trims, the shrink and
    /// the curve replacement.
    pub(super) fn split_fillet_faces_at_radius_corners(&mut self, k: &mut Kernel) -> Result<()> {
        crate::profile::profile_scope!(k, "blend::session::split_at_radius_corners");
        let noted = std::mem::take(&mut self.objects.radius_corner_surfaces);
        if noted.is_empty() {
            return Ok(());
        }
        // the keys a caller-named target recorded before the split name its entities
        // afterwards; the split's new edge curves are named by the session's identity, as
        // the merge's are, and rebound to the target's naming after it (as `merge_fillet`
        // does, tangency-labs/solidcore#423), also after an error
        let recorded = self.objects.target.geometry_owner_keys().clone();
        let (rails, noted): (Vec<_>, Vec<_>) = noted
            .into_iter()
            .partition(|n| n.noted_for == NotedFor::RailCreases);
        let result = self
            .split_noted_faces(k, &noted)
            .and_then(|()| self.split_at_rail_creases(k, &rails));
        let naming = self.objects.target.naming();
        let serial = self.objects.target_serial;
        let session_owner = |e| p3::topology_ref(serial, e);
        let restored =
            super::piecewise::normalize_session_owners(self.objects.target, session_owner, |e| {
                super::piecewise::naming_owner(naming, recorded.get(&e).copied(), e)
                    .unwrap_or_else(|| session_owner(e))
            });
        result.and(restored)
    }

    /// Splits the rounds noted at their rail creases (`rails`), where the target is a solid
    /// but for kinks (its check refuses it for them alone, [`solid_but_for_kinks`]) and the
    /// split makes it pass. A kink is no fault of a round's shape, only of one edge or face
    /// holding it, so a round in a body the check takes, and one in a body it refuses for more
    /// than kinks (or that had them already), stays whole, as it does where the split fails.
    ///
    /// # Errors
    ///
    /// Those of the snapshot, and a cancellation.
    fn split_at_rail_creases(
        &mut self,
        k: &mut Kernel,
        rails: &[RadiusCornerSurface],
    ) -> Result<()> {
        if rails.is_empty() || !solid_but_for_kinks(k, self.objects.target)? {
            return Ok(());
        }
        let whole = self.objects.target.snapshot()?;
        let attributes = self.objects.attributes.clone();
        let split = self
            .split_noted_faces(k, rails)
            .and_then(|()| passes_solid_check(k, self.objects.target));
        if !matches!(split, Ok(true)) {
            self.objects.target.restore(whole);
            self.objects.attributes = attributes;
        }
        match split {
            Err(e) if e.is_cancelled() => Err(e),
            Ok(_) | Err(_) => Ok(()),
        }
    }

    /// The body of [`Self::split_fillet_faces_at_radius_corners`] on the noted surfaces.
    fn split_noted_faces(&mut self, k: &mut Kernel, noted: &[RadiusCornerSurface]) -> Result<()> {
        let mut found = vec![false; noted.len()];
        for face in brep_faces(self.objects.target, None)? {
            // (a face of a round rebuilt at its law's corners below is gone)
            if !self.objects.target.face_list().contains(&face) {
                continue;
            }
            // the merge gives the target an exact copy of each fillet surface
            let Some(surface) = crate::topology::face::p2::surface(self.objects.target, face)?
            else {
                continue;
            };
            let mut fillet = None;
            for (index, entry) in noted.iter().enumerate() {
                // (one noted at its creases, #16651, by its net and definition too: only
                // those, a round noted at its law's corners is matched as before)
                if entry.surface.approx_eq(k, surface)?
                    || (entry.noted_for != NotedFor::LawCorners
                        && same_procedural_blend(k, &entry.surface, surface)?)
                {
                    fillet = Some(index);
                    break;
                }
            }
            let Some(index) = fillet else {
                continue;
            };
            if let Some(slot) = found.get_mut(index) {
                *slot = true;
            }
            let Some(entry) = noted.get(index) else {
                continue;
            };
            self.split_noted_face(k, RoundBody::Target, face, entry)?;
        }
        // (#16651) a chamfer noted at its creases whose face is not found again would keep
        // its crease inside one face: the split stage failed (a typed cause), not left for
        // the check to find
        for (entry, found) in noted.iter().zip(&found) {
            if entry.noted_for == NotedFor::ChordCreases && !found {
                return Err(defect(
                    "a chamfer noted at its creases is not found again after the merge, so \
                     the split would leave its crease inside one face: the merge gives the \
                     target an exact copy of each fillet surface",
                    SM_ERR,
                ));
            }
        }
        Ok(())
    }

    /// The face `face` of the body `on` names, on the surface noted as `entry`, split at the
    /// noted knots, and built exactly at its law's corners where they dip or peak
    /// ([`Self::build_law_corners`]): the faces it is now.
    ///
    /// # Errors
    ///
    /// Those of [`Self::split_fillet_faces_at_radius_corners`]'s steps on one face.
    fn split_noted_face(
        &mut self,
        k: &mut Kernel,
        on: RoundBody,
        face: FaceId,
        entry: &RadiusCornerSurface,
    ) -> Result<Vec<FaceId>> {
        let serial = self.objects.round_body_serial(on)?;
        let key_of = move |entity| p3::topology_ref(serial, entity);
        let (u_knots, v_knots) = &entry.knots;
        let mut pieces = with_body_env_of(&mut self.objects, k, on, |k, b, env, _| {
            let key_of = env.key_of;
            let curve_ref = |e: EdgeId, kind: i64| ObjectRef {
                key: key_of(EntityRef::Edge(e)).key,
                type_code: kind,
            };
            crate::topology::brep::p10::subdivide_face_at_knots(
                k, b, env, &curve_ref, face, u_knots, v_knots,
            )
        })?;
        if !pieces.contains(&face) {
            pieces.push(face);
        }
        // Each face's surface is cut at the turns to the side the face lies on, so the
        // turn is its boundary, then back to the face (whose trims end within tolerance
        // of the turn).
        let target = self.objects.round_body(on)?;
        for &piece in &pieces {
            let bx = calculate_uv_domain_from_uv_trim_curves(k, target, piece, true, false, false)?
                .domain;
            let mid = bx.mid();
            // (one so close to the face's end that no edge fits between them is not cut at)
            let [carried_u, carried_v] = if entry.noted_for == NotedFor::ChordCreases {
                carry_past_end_creases(k, target, piece, &bx, [u_knots, v_knots])?
            } else {
                [Vec::new(), Vec::new()]
            };
            let surface = crate::topology::face::p2::surface(target, piece)?
                .ok_or_else(|| defect(SPLIT_FACE_SURFACE, SM_ERR_NULL_POINTER))?;
            let domain = surface.natural_uv_domain_with_nurb(k)?;
            let (mut lo, mut hi) = (domain.min(), domain.max());
            for &knot in u_knots {
                if knot <= lo.x || knot >= hi.x || carried_u.contains(&knot) {
                    continue;
                }
                if knot < mid.x {
                    lo.x = knot;
                } else {
                    hi.x = knot;
                }
            }
            for &knot in v_knots {
                if knot <= lo.y || knot >= hi.y || carried_v.contains(&knot) {
                    continue;
                }
                if knot < mid.y {
                    lo.y = knot;
                } else {
                    hi.y = knot;
                }
            }
            let asked = Extent2d::from_bounds(lo.x, lo.y, hi.x, hi.y);
            let mut side = asked;
            if side != domain {
                target
                    .face_mut(piece)?
                    .surface
                    .as_mut()
                    .ok_or_else(|| defect(SPLIT_FACE_SURFACE, SM_ERR_NULL_POINTER))?
                    .trim_with_domain(k, &mut side)?;
            }
            if entry.noted_for == NotedFor::ChordCreases {
                carry_past_cut_creases(k, target, piece, &asked, &side)?;
            }
            shrink_geometry(k, target, piece, &key_of)?;
        }

        // The split's edges lie along iso lines of the surface as it was, as curves on
        // that surface (with its turn inside); each becomes that iso curve itself.
        let mut edges = Vec::new();
        for &piece in &pieces {
            for e in crate::topology::face::p4::edges(target, piece, None, false, None)? {
                if !edges.contains(&e) {
                    edges.push(e);
                }
            }
        }
        let (target, records, attributes) = self.objects.round_body_parts(on)?;
        let mut stores = NotificationStores {
            records,
            attributes,
            key_of: &key_of,
        };
        for e in edges {
            replace_iso_crv_on_surf(k, target, &mut stores, e)?;
        }

        // where the law dips or peaks, the exact round there (the faces are rebuilt)
        if let Some(kept) = entry.pieces.as_ref() {
            return self.build_law_corners(k, on, &pieces, kept);
        }
        Ok(pieces)
    }

    /// `BuildLawCorners` (the fork's 7babe17, with 62fcc82's new faces after the unstitch
    /// and 58d03ef's corner edge tolerances): the exact round at the corners of a radius
    /// law where it dips or peaks, on `faces`, the faces of one round split there in the body
    /// `on` names, with `kept` its exact pieces and corners. Returns the round's faces.
    ///
    /// The round is the union of its balls. Each side of a corner is its own piece; the
    /// joined surface the faces were made on took one boundary row at each corner, while
    /// the sides end on the corner ball's touch circles of their own, through the same two
    /// rail points. Where the law dips the ball's sphere fills the zone between the two
    /// circles, a face of its own whose edges are the circles; where it peaks the sides run
    /// past each other and each ends on their crossing curve, or on the first side's end
    /// section where that lies on the second side within the pieces' accuracy. The faces are
    /// unstitched, given their pieces and their corner edges, the zones added, and the lot
    /// stitched and oriented again. G1 at a dip, G0 at a peak: the shape the law's corner
    /// gives.
    ///
    /// # Errors
    ///
    /// A [`BlendFailure::Defect`] (`SM_ERR`) for pieces, corners and joined ends that do not
    /// match, for a face that is no piece's or a piece with two faces, and for lamina edges
    /// left by the stitch (in a sheet, more or fewer than before), and (`SM_ERR_NULL_POINTER`,
    /// the fork's `NER`) for a piece without
    /// a face or a zone face not made; [`BlendFailure::LawCornerNotFound`] for a corner whose
    /// faces share no edge or have no edge between its rail points, a peak whose pieces have
    /// no crossing between them, or a corner curve that does not run between its edge's
    /// ends; those of the steps. After the unstitch, an error leaves the round's faces
    /// unstitched, as the fork's does.
    fn build_law_corners(
        &mut self,
        k: &mut Kernel,
        on: RoundBody,
        faces: &[FaceId],
        kept: &LawCornerPieces,
    ) -> Result<Vec<FaceId>> {
        let count = kept.pieces.len();
        if count < 2 || kept.corners.len() + 1 != count || kept.joined_ends.len() != count {
            return Err(defect(
                "a round's law corner pieces do not match their corners: the pieces are \
                 kept with one corner between each pair and one joined end each",
                SM_ERR,
            ));
        }
        if !kept.has_dip_or_peak() {
            return Ok(faces.to_vec());
        }
        let serial = self.objects.round_body_serial(on)?;
        let key_of = move |entity| p3::topology_ref(serial, entity);

        // each piece's face
        let target = self.objects.round_body(on)?;
        let of = faces_of_pieces(k, target, faces.iter().copied(), kept)?;

        // each corner's rail points: the ends of the edge its two faces share there
        let mut tol = kept.tol_3d;
        let mut rails = Vec::new();
        // (`of` holds a face per piece, one more than the corners: each corner lies between
        // the faces of the pieces on either side)
        let sides = of.iter().zip(of.iter().skip(1));
        for (i, (corner, (&before, &after))) in kept.corners.iter().zip(sides).enumerate() {
            let mut ends = (Point3::ZERO, Point3::ZERO);
            if corner.kind != LawCornerKind::Matching {
                // the two faces of a round closing on itself in two pieces share a second
                // edge, where it closes: the corner's is the one on the corner's ball
                let off = |p: Point3| ((p - corner.centre).length() - corner.radius).abs();
                let mut nearest = None;
                for e in face_edges(target, before)? {
                    if !edge::faces(target, e, None)?.contains(&after) {
                        continue;
                    }
                    let (start, end) = edge_ends(target, e)?;
                    let away = off(start).max(off(end));
                    if nearest.is_none_or(|(best, _, _)| away < best) {
                        if nearest.is_some() && traced_crossings_only() {
                            // the first one stays, and the wider search has another
                            note_left_to_wider_search();
                            break;
                        }
                        nearest = Some((away, e, (start, end)));
                    }
                }
                let (_, shared, rail_ends) =
                    nearest.ok_or_else(|| not_found(i, LawCornerSearch::SharedEdge))?;
                ends = rail_ends;
                tol = tol.max(edge::tolerance(target, shared)?);
            }
            rails.push(ends);
        }

        // the edges the body leaves free around the round: none in the target, a solid's; the
        // rails and open ends of the intermediate body's sheet
        let free = match on {
            RoundBody::Target => 0,
            RoundBody::Sheet => free_edges(target)?,
        };

        // the faces around the round, which it is stitched back to
        let mut stitch: Vec<FaceId> = Vec::new();
        for &f in &of {
            for e in face_edges(target, f)? {
                for g in edge::faces(target, e, None)? {
                    if !faces.contains(&g) && !stitch.contains(&g) {
                        stitch.push(g);
                    }
                }
            }
        }

        // unstitch the round's faces: they are deleted and come back as new faces, which may
        // take the old ones' ids, so the new ones are those not among the faces that stayed
        let stayed: Vec<FaceId> = brep_faces(target, None)?
            .into_iter()
            .filter(|f| !of.contains(f))
            .collect();
        // (not the fork's, #2489: with the blend face log on, each new face keeps its old
        // face's mark, which the session's store holds by the old face)
        let kinds = of
            .iter()
            .map(|&f| self.blend_face_kind(k, key_of(EntityRef::Face(f)).key))
            .collect::<Result<Vec<_>>>()?;
        let target = self.objects.round_body(on)?;
        unstitch(k, target, Some(&of))?;
        let after: Vec<FaceId> = brep_faces(target, None)?
            .into_iter()
            .filter(|f| !stayed.contains(f))
            .collect();
        let of = faces_of_pieces(k, target, after.into_iter(), kept)?;
        for (&f, kind) in of.iter().zip(kinds) {
            if let Some(kind) = kind {
                self.mark_blend_face(k, key_of(EntityRef::Face(f)).key, kind)?;
            }
        }
        stitch.extend_from_slice(&of);

        // each corner's edges, on the face before and the face after
        let mut zones = Vec::new();
        // (a face and a piece on either side of each corner, as above)
        let sides = of.iter().zip(of.iter().skip(1));
        let side_pieces = kept.pieces.iter().zip(kept.pieces.iter().skip(1));
        for (i, (((corner, &(start, end)), (&before, &after)), (first, second))) in kept
            .corners
            .iter()
            .zip(&rails)
            .zip(sides)
            .zip(side_pieces)
            .enumerate()
        {
            if corner.kind == LawCornerKind::Matching {
                continue;
            }
            let target = self.objects.round_body(on)?;
            let corner_edge = || not_found(i, LawCornerSearch::CornerEdge);
            let edges = [
                edge_between(target, before, start, end, tol)?.ok_or_else(corner_edge)?,
                edge_between(target, after, start, end, tol)?.ok_or_else(corner_edge)?,
            ];

            // each side's touch circle: its piece's end section at the corner
            let section = |piece: &Surface, before: bool| -> Result<Curve> {
                let domain = piece.natural_uv_domain_with_nurb(k)?;
                let u = if before {
                    domain.max().x
                } else {
                    domain.min().x
                };
                Ok(piece
                    .create_iso_parametric_curve(k, SurfParamType::U, u, 0.0, None, false)?
                    .curve)
            };

            // the curve of each side's corner edge
            let curves: [Curve; 2] = if corner.kind == LawCornerKind::Dip {
                [section(first, true)?, section(second, false)?]
            } else {
                // where the sides cross: the one curve from rail point to rail point
                let found = first.global_surface_intersect(
                    k,
                    &first.natural_uv_domain_with_nurb(k)?,
                    second,
                    &second.natural_uv_domain_with_nurb(k)?,
                    [true, true],
                    Some(kept.tol_3d / 4.0),
                    Some(20.0_f64.to_radians()),
                )?;
                let mut crossing = None;
                for curve in &found.curves_3d {
                    if crossing.is_some() {
                        break;
                    }
                    crossing = curve_between(k, curve, start, end, tol)?;
                }
                let traced_only = traced_crossings_only();
                if crossing.is_none() && traced_only {
                    note_left_to_wider_search();
                }
                // closed crossings run both ways between the rail points
                for curve in &found.curves_3d {
                    if crossing.is_some() || traced_only {
                        break;
                    }
                    crossing = arc_between(k, curve, start, end, corner, tol)?;
                }
                // a law that turns a little leaves the sides running past each other by less
                // than a trace can tell apart: the first side's end section is then on both
                if crossing.is_none() && !traced_only {
                    let end_section = section(first, true)?;
                    if lies_on(k, &end_section, second, kept.tol_3d)? {
                        crossing = curve_between(k, &end_section, start, end, tol)?;
                    }
                }
                let Some(crossing) = crossing else {
                    return Err(not_found(i, why_no_crossing(k, &found.curves_3d, tol)?));
                };
                let copy = crossing.copy(k)?;
                [crossing, copy]
            };

            // each runs from its edge's start vertex to its end vertex
            {
                let (target, records, attributes) = self.objects.round_body_parts(on)?;
                let mut stores = NotificationStores {
                    records,
                    attributes,
                    key_of: &key_of,
                };
                for (&e, curve) in edges.iter().zip(&curves) {
                    let (from, to) = edge_ends(target, e)?;
                    let oriented = curve_between(k, curve, from, to, tol)?
                        .ok_or_else(|| not_found(i, LawCornerSearch::CurveBetweenEnds))?;
                    crate::topology::brep::p2::replace_curve(k, target, e, oriented, &mut stores)?;
                }
            }
            if corner.kind != LawCornerKind::Dip {
                continue;
            }

            // the zone of the corner ball's sphere between the two circles, a face of its
            // own: the sphere through both circles, which share their ends (the rails'
            // points at the corner)
            let [first, second] = &curves;
            // (not the fork's, #22021) each point the zone is made through is taken onto the
            // corner ball's sphere along its radius: the circles are the pieces' nets' end
            // sections, which lie within the pieces' accuracy of the ball's circles, not on
            // them (a piece by its definition evaluates its net), and the zone through them
            // would lie on another sphere than the definition it keeps. Each point moves by
            // its distance from the sphere, at most that accuracy (`kept.tol_3d`, else the
            // section is not the ball's circle and the corner is refused); the zone's edges
            // take the corner's tolerance, at least that, below.
            let on_ball = |p: Point3| -> Result<Point3> {
                let d = p - corner.centre;
                let length = d.length();
                // (a NaN fails the comparison as well)
                if !(length > 0.0 && (length - corner.radius).abs() <= kept.tol_3d) {
                    return Err(defect(
                        "a dip's touch circle lies off its corner ball by more than the \
                         pieces' accuracy: each piece's end section is the ball's circle \
                         within it",
                        SM_ERR,
                    ));
                }
                Ok(corner.centre + d * (corner.radius / length))
            };
            let middle = |c: &Curve| -> Result<Point3> {
                let ivl = c.natural_interval();
                on_ball(c.evaluate_point(k, 0.5 * (ivl.min() + ivl.max()))?)
            };
            let ivl = first.natural_interval();
            let two = on_ball(first.evaluate_point(k, ivl.min())?)?;
            let one = on_ball(first.evaluate_point(k, ivl.max())?)?;
            let mut zone = Surface::from(sphere_zone(
                corner.centre,
                corner.radius,
                one,
                two,
                middle(first)?,
                middle(second)?,
            )?);
            // outer loop, counterclockwise in (u, v): up the second circle (u = 1), down the
            // first
            let mut curves_3d = Vec::new();
            let mut uv_curves = Vec::new();
            let mut orientations = Vec::new();
            for (j, u) in [1.0, 0.0].into_iter().enumerate() {
                let iso = zone
                    .create_iso_parametric_curve(k, SurfParamType::U, u, 0.0, None, false)?
                    .curve;
                let ivl = iso.natural_interval();
                let line = BSplineCurve::create_line_segment(
                    2,
                    Point3::new(u, ivl.min(), 0.0),
                    Point3::new(u, ivl.max(), 0.0),
                )?;
                curves_3d.push(Some(iso));
                uv_curves.push(Curve::from(line));
                orientations.push(if j == 0 {
                    OrientType::Same
                } else {
                    OrientType::Opposite
                });
            }
            // the zone keeps its corner definition (#2357), as every corner ball's patch does:
            // the ball's sphere and the zone's own loop, certified on it
            let boundary = curves_3d
                .iter()
                .flatten()
                .map(|c| nurbs_curve(c).cloned())
                .collect::<Result<Vec<_>>>()?;
            let definition = CornerDefinition::ball(corner.centre, corner.radius, boundary)?;
            definition.recertify(k, &zone)?;
            zone.set_corner_definition(definition);
            let input = FaceCurvesInput {
                loops: vec![2],
                curves_3d: Some(curves_3d),
                uv_curves: Some(uv_curves),
                orientations,
                loop_points: Vec::new(),
            };
            let domain = zone.natural_uv_domain_with_nurb(k)?;
            let made = with_body_env_of(&mut self.objects, k, on, |k, b, env, _| {
                let key_of = env.key_of;
                let face_ref = |f| key_of(EntityRef::Face(f));
                make_face_with_curves(
                    k,
                    b,
                    None,
                    input,
                    zone,
                    &domain,
                    OrientType::Same,
                    None,
                    &face_ref,
                    env,
                )
            })?;
            let zone_face = made.face.ok_or_else(|| {
                defect(
                    "the face made on a dip's sphere zone is not there: the zone's loop of \
                     its two circles makes a face",
                    SM_ERR_NULL_POINTER,
                )
            })?;
            // (not the fork's, #2489) with the blend face log on, the zone is marked as a
            // corner ball's patch, as the session marks the faces it made before the merge
            let zone_key = key_of(EntityRef::Face(zone_face)).key;
            self.mark_blend_face(k, zone_key, BlendFaceKind::Corner(CornerKind::Ball))?;
            zones.push(zone_face);
            stitch.push(zone_face);
        }

        // each side its exact piece, cut down to the face (as the split cut the joined
        // surface: a piece runs on past the edge's ends, where its law carries on)
        for (piece, &f) in kept.pieces.iter().zip(&of) {
            with_body_env_of(&mut self.objects, k, on, |k, b, env, _| {
                let face_ref = (env.key_of)(EntityRef::Face(f));
                crate::topology::brep::p2::replace_surface(
                    k,
                    b,
                    env,
                    f,
                    piece.clone(),
                    face_ref,
                    OldSurface::Delete,
                    true,
                )
            })?;
            shrink_geometry(k, self.objects.round_body(on)?, f, &key_of)?;
        }

        // stitched back into the body
        let left = match on {
            RoundBody::Target => {
                let list: Vec<Option<FaceId>> = stitch.iter().copied().map(Some).collect();
                stitch_faces(k, self.objects.target, tol, Some(&list), false)?.lamina_edges
            }
            // as the executive stitched the sheet: its narrow end caps stay
            RoundBody::Sheet => {
                let stitched = self
                    .objects
                    .stitch_body(k, FilletObject::IntermediateBrep, tol)?;
                if let Some(failed) = stitched.status {
                    return Err(failed);
                }
                free_edges(self.objects.round_body(on)?)?
            }
        };
        if left != free {
            return Err(defect(
                "the law corner pieces leave lamina edges when stitched back into the body: \
                 each side's corner edge was given the curve the next side's shares, within \
                 the stitch tolerance",
                SM_ERR,
            ));
        }
        // the solid is oriented; the trim orients the body the sheet is sewn into
        if on == RoundBody::Target {
            with_body_env_of(&mut self.objects, k, on, |k, b, env, _| {
                orient_trimmed_surfaces(k, b, env, &mut Marks::default(), true, false, None)
            })?;
        }

        // the corners' edges, and their ends, are as near their faces as the pieces'
        // sections are to the balls' circles (the zone itself is exact, a crossing is traced
        // within a quarter of that)
        let target = self.objects.round_body(on)?;
        for (i, ((corner, &(start, end)), &before)) in
            kept.corners.iter().zip(&rails).zip(&of).enumerate()
        {
            if corner.kind != LawCornerKind::Peak {
                continue;
            }
            let crossing = edge_between(target, before, start, end, tol)?
                .ok_or_else(|| not_found(i, LawCornerSearch::CornerEdge))?;
            edge::set_tolerance(target, crossing, tol, true, true)?;
        }
        for &zone in &zones {
            for e in face_edges(target, zone)? {
                edge::set_tolerance(target, e, tol, true, true)?;
            }
        }
        Ok(of.into_iter().chain(zones).collect())
    }
}

/// `sm_PieceOfFace` (the fork's 7babe17) for each of `faces`, as `BuildLawCorners` maps
/// them: the face of each of `kept`'s pieces, the piece whose joined end is first past the
/// middle of the face's uv box in u.
///
/// # Errors
///
/// A [`BlendFailure::Defect`]: `SM_ERR` for a face past every piece or a piece with two
/// faces, `SM_ERR_NULL_POINTER` for a piece without a face; those of the uv box.
fn faces_of_pieces(
    k: &Kernel,
    b: &mut Brep,
    faces: impl Iterator<Item = FaceId>,
    kept: &LawCornerPieces,
) -> Result<Vec<FaceId>> {
    let mut of: Vec<Option<FaceId>> = kept.pieces.iter().map(|_| None).collect();
    for f in faces {
        let bx = calculate_uv_domain_from_uv_trim_curves(k, b, f, true, false, false)?.domain;
        let mid = 0.5 * (bx.min().x + bx.max().x);
        let piece = kept.joined_ends.iter().position(|&end| mid < end);
        match piece.and_then(|piece| of.get_mut(piece)) {
            Some(slot @ None) => *slot = Some(f),
            _ => {
                return Err(defect(
                    "a face of a round split at its law corners lies on no free piece: the \
                     round is split at the pieces' joined ends, a face per piece",
                    SM_ERR,
                ))
            }
        }
    }
    of.into_iter().collect::<Option<Vec<_>>>().ok_or_else(|| {
        defect(
            "a law corner piece has no face: the round is split at the pieces' joined \
                 ends, a face per piece",
            SM_ERR_NULL_POINTER,
        )
    })
}

/// Not the fork's (#16651): whether `a` and `b` are both blends by their definitions with
/// the same definition and nets equal as B-spline surfaces (the fork's
/// `SmProceduralBlend` is an `SmBSplineSurface`, whose `operator==` compares the nets;
/// [`Surface::approx_eq`] answers false for the pair), as a noted chamfer is found again
/// after the merge.
///
/// # Errors
///
/// Those of [`crate::surface::procedural_blend::ProceduralBlend::same_definition`].
fn same_procedural_blend(k: &Kernel, a: &Surface, b: &Surface) -> Result<bool> {
    let (SurfaceKind::ProceduralBlend(a), SurfaceKind::ProceduralBlend(b)) = (a.kind(), b.kind())
    else {
        return Ok(false);
    };
    Ok(a.net().approx_eq(b.net()) && a.same_definition(k, b)?)
}

/// Whether `target` is a closed solid facing out but for kinks: the solid check refuses it, and
/// takes it with a curve or a surface turning at an interior knot allowed
/// ([`solid_allowing_kinks_failure`]). `false` where the check cannot tell. Asked of a copy: the
/// check may edit what it reads.
///
/// # Errors
///
/// Those of the copy, and a cancellation.
fn solid_but_for_kinks(k: &mut Kernel, target: &Brep) -> Result<bool> {
    let mut copy = brep_copy(k, target)?;
    let kinks_alone = match outward_solid_failure(k, &mut copy) {
        Ok(Some(SolidTest::Invalid)) => {
            solid_allowing_kinks_failure(k, &mut copy).map(|failure| failure.is_none())
        }
        Ok(_) => Ok(false),
        Err(e) => Err(e),
    };
    match kinks_alone {
        Err(e) if e.is_cancelled() => Err(e),
        answer => Ok(answer.unwrap_or(false)),
    }
}

/// Whether `target` passes the solid check ([`outward_solid_failure`]), asked of a copy as
/// [`solid_but_for_kinks`] asks it.
///
/// # Errors
///
/// Those of the copy and of the check.
fn passes_solid_check(k: &mut Kernel, target: &Brep) -> Result<bool> {
    let mut copy = brep_copy(k, target)?;
    Ok(outward_solid_failure(k, &mut copy)?.is_none())
}

/// How far past its face's domain an edge's trim may end, in the surface's parameters: what the
/// check allows it (`SmBrep` Test #70 to #72).
const TRIM_PAST_DOMAIN: f64 = 1.0e-4;

/// The creases of a chamfer's face `piece`, of its noted knots `knots` in u and v, that lie just
/// inside one of its ends without an edge along them, each taken out of its surface: the net is
/// carried straight on from there to the end ([`crate::surface::procedural_blend::ProceduralBlend::carried_past_crease`],
/// tangency-labs/solidcraft#39433). `trims` is the box of the face's trims. The knots so carried.
///
/// The split merges a crease within the tolerance of the face's end edge into that edge. The
/// surface cut back to the crease then ends short of the face, and past [`TRIM_PAST_DOMAIN`] the
/// check refuses the body; left whole, it is refused for the crease. Only such a crease is taken:
/// one the trims pass by less, or not at all, is cut at as before. The edges keep their curves, so
/// the surface may move from its definition by no more than the smallest tolerance of the face's
/// edges, its certified bound included; where it would, nothing changes.
///
/// # Errors
///
/// Those of the face's edges and of [`crate::surface::procedural_blend::ProceduralBlend::carried_past_crease`].
fn carry_past_end_creases(
    k: &Kernel,
    b: &mut Brep,
    piece: FaceId,
    trims: &Extent2d,
    knots: [&[f64]; 2],
) -> Result<[Vec<f64>; 2]> {
    let mut carried = [Vec::new(), Vec::new()];
    let (min, mid, max) = (trims.min(), trims.mid(), trims.max());
    let within = smallest_edge_tolerance(b, piece)?;
    let directions = [
        (SurfParamType::U, [min.x, mid.x, max.x]),
        (SurfParamType::V, [min.y, mid.y, max.y]),
    ];
    for (((along, [first, middle, last]), knots), carried) in
        directions.into_iter().zip(knots).zip(&mut carried)
    {
        for &knot in knots {
            let toward_end = knot >= middle;
            let past = if toward_end {
                last - knot
            } else {
                knot - first
            };
            // (a knot outside the trims is another piece's: `past` is negative)
            if past.is_nan() || past <= TRIM_PAST_DOMAIN {
                continue;
            }
            let Some(surface) = b.face_mut(piece)?.surface.as_mut() else {
                continue;
            };
            let SurfaceKind::ProceduralBlend(blend) = surface.kind_mut() else {
                continue;
            };
            if let Some(straight) = blend.carried_past_crease(k, along, knot, toward_end, within)? {
                **blend = straight;
                carried.push(knot);
            }
        }
    }
    Ok(carried)
}

/// A chamfer's face `piece` that was to be cut at its creases, at the domain `asked`, and came out
/// with the domain `cut`: a cut moves on to another knot of the net a hair past it, so that no span
/// shorter than that is left, and the crease then lies just inside the surface, which the check
/// refuses (solidcraft#40417). The net is carried straight on from the crease to the end, where that
/// moves it by no more than the smallest tolerance of the face's edges, as in
/// [`carry_past_end_creases`]; else it stays as it was cut.
///
/// # Errors
///
/// Those of the face's edges and of [`crate::surface::procedural_blend::ProceduralBlend::carried_past_crease`].
fn carry_past_cut_creases(
    k: &Kernel,
    b: &mut Brep,
    piece: FaceId,
    asked: &Extent2d,
    cut: &Extent2d,
) -> Result<()> {
    let (from, to) = (asked.min(), asked.max());
    let (cut_from, cut_to) = (cut.min(), cut.max());
    let ends = [
        (SurfParamType::U, from.x, false, cut_from.x < from.x),
        (SurfParamType::U, to.x, true, cut_to.x > to.x),
        (SurfParamType::V, from.y, false, cut_from.y < from.y),
        (SurfParamType::V, to.y, true, cut_to.y > to.y),
    ];
    for (along, crease, toward_end, past) in ends {
        if !past {
            continue;
        }
        let within = smallest_edge_tolerance(b, piece)?;
        let Some(surface) = b.face_mut(piece)?.surface.as_mut() else {
            continue;
        };
        let SurfaceKind::ProceduralBlend(blend) = surface.kind_mut() else {
            continue;
        };
        if let Some(straight) = blend.carried_past_crease(k, along, crease, toward_end, within)? {
            **blend = straight;
        }
    }
    Ok(())
}

/// The smallest tolerance of the edges of `piece`, infinite without edges.
fn smallest_edge_tolerance(b: &Brep, piece: FaceId) -> Result<f64> {
    let mut within = f64::INFINITY;
    for e in face_edges(b, piece)? {
        within = within.min(edge::tolerance(b, e)?);
    }
    Ok(within)
}

/// The edges of face `f`, in the face's order (`SmFace::GetEdges`).
fn face_edges(b: &Brep, f: FaceId) -> Result<Vec<EdgeId>> {
    crate::topology::face::p4::edges(b, f, None, false, None)
}

/// How many edges of `b` are free, on one face only.
fn free_edges(b: &Brep) -> Result<u32> {
    let mut free = 0;
    for e in crate::topology::brep::p1::edges(b, None)? {
        if edge::is_lamina(b, e)? {
            free += 1;
        }
    }
    Ok(free)
}

/// The points of edge `e`'s start and end vertices.
///
/// # Errors
///
/// A [`BlendFailure::Defect`] (`SM_ERR_NULL_POINTER`, the fork's `NER`) for an edge without
/// both.
fn edge_ends(b: &Brep, e: EdgeId) -> Result<(Point3, Point3)> {
    let null = || {
        defect(
            "an edge of a round's law corner faces has no end vertex: the split and the \
             stitch give every edge of the faces both its vertices",
            SM_ERR_NULL_POINTER,
        )
    };
    let start = edge::start_vertex(b, e)?.ok_or_else(null)?;
    let end = edge::end_vertex(b, e)?.ok_or_else(null)?;
    Ok((vertex::point(b, start)?, vertex::point(b, end)?))
}

/// `sm_EdgeBetween` (the fork's 7babe17): the edge of face `f` between the points `a` and
/// `b` (either way round, each end within `tol`), `None` when it has none; edges without
/// both vertices are passed over.
fn edge_between(brep: &Brep, f: FaceId, a: Point3, b: Point3, tol: f64) -> Result<Option<EdgeId>> {
    for e in face_edges(brep, f)? {
        let (Some(start), Some(end)) = (edge::start_vertex(brep, e)?, edge::end_vertex(brep, e)?)
        else {
            continue;
        };
        let (s, t) = (vertex::point(brep, start)?, vertex::point(brep, end)?);
        if (s.closer_than(tol, a) && t.closer_than(tol, b))
            || (s.closer_than(tol, b) && t.closer_than(tol, a))
        {
            return Ok(Some(e));
        }
    }
    Ok(None)
}

/// `sm_ReplaceIsoCrvOnSurf` (the fork's 6eecf04): an edge whose curve is a curve on a
/// surface along an iso line of that surface gets that iso curve, exactly, as its curve
/// (its part between the edge's ends, its way round), where it runs between the edge's
/// own ends within the edge's tolerance; other edges are left as they are.
///
/// # Errors
///
/// Those of the evaluations, the iso curve, its trim and reversal, and
/// [`crate::topology::brep::p2::replace_curve`].
fn replace_iso_crv_on_surf(
    k: &mut Kernel,
    b: &mut Brep,
    stores: &mut NotificationStores<'_>,
    e: EdgeId,
) -> Result<()> {
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(());
    };
    let CurveKind::CrvOnSurf(cos) = curve.kind() else {
        return Ok(());
    };
    // the edge's ends in the surface's parameters
    let ivl = edge::interval(b, e)?;
    let uv0 = cos.uv_curve().evaluate_point(k, ivl.min())?;
    let uv1 = cos.uv_curve().evaluate_point(k, ivl.max())?;
    let surface = cos.surface();
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let tol = EFF_ZERO_SQRT * (1.0 + domain.size().length());
    let (param, iso, from, to) = if (uv0.x - uv1.x).abs() <= tol {
        (SurfParamType::U, uv0.x, uv0.y, uv1.y)
    } else if (uv0.y - uv1.y).abs() <= tol {
        (SurfParamType::V, uv0.y, uv0.x, uv1.x)
    } else {
        return Ok(()); // not along an iso line
    };
    if (to - from).abs() <= tol {
        return Ok(());
    }
    let mut iso_curve: Curve = surface
        .create_iso_parametric_curve(k, param, iso, 0.0, None, false)?
        .curve;

    // the iso curve runs along the other parameter: keep the edge's part, its way round
    let natural = iso_curve.natural_interval();
    let mut part = Extent1d::from_min_max(
        natural.min().max(from.min(to)),
        natural.max().min(from.max(to)),
    );
    if part.length() <= tol {
        return Ok(());
    }
    iso_curve.trim(k, &mut part, TrimMode::Notify)?;
    if to < from {
        let whole = iso_curve.natural_interval();
        iso_curve.reverse_parameterization(k, &whole)?;
    }

    // it must run between the edge's own ends
    let end0 = curve.evaluate_point(k, ivl.min())?;
    let end1 = curve.evaluate_point(k, ivl.max())?;
    let iso_ivl = iso_curve.natural_interval();
    let iso0 = iso_curve.evaluate_point(k, iso_ivl.min())?;
    let iso1 = iso_curve.evaluate_point(k, iso_ivl.max())?;
    let edge_tol = edge::tolerance(b, e)?;
    if !iso0.closer_than(edge_tol, end0) || !iso1.closer_than(edge_tol, end1) {
        return Ok(());
    }
    crate::topology::brep::p2::replace_curve(k, b, e, iso_curve, stores)
}
