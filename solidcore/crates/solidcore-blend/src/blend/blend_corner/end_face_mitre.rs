//! The Mitre turn that ends on an end face: two rounds of one convexity sharing a face T at a
//! vertex of four edges, their other faces W and C separated by a face F between the two
//! unblended side edges. Both rounds run on; their crease starts at P, the crossing of their
//! rails on T, and ends at Q, where it meets F; each round then ends on F along its end rib,
//! from Q to where its rail on its other face meets the side edge (A on W's, B on C's).
//!
//! Upstream: none (pinned SMLib and the fork refuse two blended edges next to each other
//! round a vertex of four edges).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`end_face_ring`] | none: the ring's faces and side edge uses |
//! | [`classify`] | none: whether the corner is this mitre, decided before it is built |
//! | [`place_crease_end`] | none: Q, the common point of both rounds and F |
//! | [`run_on_past_wall`] | none: whether the crease leaves a round before F, and where the other round then ends |
//! | [`place_run_on`] | none: the crease's end where it leaves a round |
//! | `FilletCorner::make_end_face_mitre_topology` (crate, `fillet_corner::topology::end_face_mitre`) | none |
//!
//! Where one round turns less than the other, its band is the narrower and the crease can
//! leave it, over its rail on W, before it reaches F (a drafted hub's mid-plane crease and the
//! corner edge above it). The other round then runs on alone: over W from the crease's end X to
//! Q, now on the side edge between W and F, and over F from Q to its own rail's end B
//! ([`run_on_past_wall`]). Built where every face at the vertex is a plane and the two rounds
//! are cylinders of one radius; elsewhere that corner is refused
//! ([`CornerStep::EndFaceMitreCreaseLeavesRound`]).
//!
//! Deviations: none (solidcore's own). It is the limit of the two Mitre turns of three
//! edges that the same vertex makes when F's side edges are moved apart along the rounds'
//! faces. Q is solved as the common point of three surfaces, where the crease crosses F
//! transversally; nothing is marched out of P, where the rounds touch. There is no
//! recursion.

use super::ball::BallSolvers;
use super::support_ball::{rail_vertexuse, sections_through};
use super::{
    bad_input, bad_setup, edge_use_without_edge, edge_without_curve, face_without_surface,
    missing_defect, solver_input, unbuildable,
};
use crate::blend::fillet_corner::p1::{face_by_two_edgeuses, test_g1_continuity};
use crate::blend::fillet_corner::p3::FilletCorner;
use crate::blend::fillet_corner::topology::{
    find_side_edgeuse, new_corner_vertex, same_convexity_edges,
};
use crate::blend::fillet_exact::{BlendQuadric, QuadricKind};
use crate::blend::fillet_geom::p1::{
    FilStatus, FilletBrep, FilletCornerId, FilletEdgeType, FilletGeomId, FilletSolverId,
    FilletVertexType,
};
use crate::blend::fillet_geom::p2::rails_cross_beside_vertex;
use crate::blend::fillet_geom::p4::{rail_crossing_nearest, rail_crossings_in};
use crate::blend::fillet_solver::p1::{FilletSolver, FilletSurfaceGeneratorType};
use crate::curve::curve::Curve;
use crate::error::blend::{
    BlendFailure, CornerInput, CornerShape, CornerStep, FilletSetUp, SolverFailure,
};
use crate::error::{EntityRef, Result, SolidError};
use crate::geom::extent2d::Extent2d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::tol::zone_tol3d;
use crate::intersect::point_class::{PointClassType, PointClassification};
use crate::kernel::Kernel;
use crate::math::{det, Point2, Point3, Vec3, EFF_ZERO};
use crate::query::face::p1::{point_3d_classify, Point3dClassifyOptions};
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::p2 as face2;
use crate::topology::{edge, Brep, EdgeuseId, FaceId, VertexId};
use std::collections::BTreeMap;

const OP_RING: &str = "blend::blend_corner::end_face_mitre::end_face_ring";
/// [`classify`]'s operation: the corner's topology refuses with it.
pub(crate) const OP_CLASSIFY: &str = "blend::blend_corner::end_face_mitre::classify";
/// [`place_crease_end`]'s operation: the session refuses with it.
pub(crate) const OP_PLACE: &str = "blend::blend_corner::end_face_mitre::place_crease_end";

/// The ring of a vertex of four or five edges whose two blended edges are next to each other:
/// the faces round it and the side edge uses, each round's first, in the order of the corner's
/// blended edge uses. At four edges one end face F lies between the two side edges
/// (`end_faces = [F, F]`, `mid = None`); at five edges two distinct end faces F0 and F1 meet
/// along a fifth unblended edge `mid` between the two side edges (`end_faces = [F0, F1]`,
/// `mid = Some(mid_eu)`). Kept on the corner the mitre is built at
/// ([`FilletCorner::end_face_mitre`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EndFaceRing {
    /// The corner's two blended edge uses (its `m_pSolverEUs`).
    pub blended: [EdgeuseId; 2],
    /// The ring's use of the side edge next to each blended edge.
    pub ring_sides: [EdgeuseId; 2],
    /// The use of each side edge on its round's other face (W, C), which the round's rail
    /// there crosses.
    pub sides: [EdgeuseId; 2],
    /// T: the face the two rounds share.
    pub common: FaceId,
    /// W and C: each round's other face.
    pub walls: [FaceId; 2],
    /// Each round's end face beside its side edge (`[F, F]` at four edges; `[F0, F1]` at five
    /// edges, where `F0` borders `sides[0]` and `F1` borders `sides[1]`).
    pub end_faces: [FaceId; 2],
    /// At five edges, the unblended fifth edge use between `end_faces[0]` and `end_faces[1]`;
    /// `None` at four edges.
    pub mid: Option<EdgeuseId>,
}

/// What the corner built as this mitre keeps for its later steps
/// ([`FilletCorner::end_face_mitre`]): its ring and, for each round, which of its rails is on
/// its other face.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct EndFaceMitre {
    /// The ring.
    pub ring: EndFaceRing,
    /// Each round's rail on its other face (W, C): the rail that ends on its side edge.
    pub wall_rails: [usize; 2],
    /// Where the crease leaves one round before F and the other runs on alone, if it does.
    pub run_on: Option<RunOn>,
}

/// The typed refusal of the mitre at `step` ([`BlendFailure::CornerUnbuildable`]).
#[track_caller]
pub(crate) fn refused(op: &'static str, step: CornerStep) -> SolidError {
    unbuildable(op, step)
}

/// The step `error` refuses this mitre at, where it is one of this construction's refusals:
/// what the session notes at the vertex, in the step's words ([`CornerStep::what`]).
pub(crate) fn refusal_of(error: &SolidError) -> Option<CornerStep> {
    match error.blend_failure() {
        Some(&BlendFailure::CornerUnbuildable(
            step @ (CornerStep::EndFaceMitreCreaseEndNotFound
            | CornerStep::EndFaceMitreCreaseEndOffEndFace
            | CornerStep::EndFaceMitreCreaseLeavesRound
            | CornerStep::EndFaceMitreEdgesTurnBack
            | CornerStep::EndFaceMitreRailMissesSideEdge
            | CornerStep::EndFaceMitreRailsDoNotCrossAhead
            | CornerStep::EndFaceMitreRailsRunOn
            | CornerStep::EndFaceMitreSideEdgeOtherConvexity),
        )) => Some(step),
        _ => None,
    }
}

/// The ring of a corner of four or five edges (`all_eus`, in order round the vertex) whose two
/// blended edge uses (`solver_eus`) are next to each other; `None` for any other corner (not
/// four or five edges, a blended use off the ring, the blended edges not adjacent, or a
/// five-edge ring whose fifth edge does not separate two distinct end faces).
///
/// # Errors
///
/// [`BlendFailure::CornerShapeNotBuilt`] at a four-edge corner where the ring's edges do not
/// bound the four faces T, W, F and C in turn (two side edges that share no face, or a side
/// edge off its blended edge's face); those of the topology lookups.
pub(crate) fn end_face_ring(
    target: &Brep,
    solver_eus: &[EdgeuseId],
    all_eus: &[EdgeuseId],
) -> Result<Option<EndFaceRing>> {
    let &[first, second] = solver_eus else {
        return Ok(None);
    };
    let n = all_eus.len();
    if n != 4 && n != 5 {
        return Ok(None);
    }
    let (Some(i0), Some(i1)) = (
        all_eus.iter().position(|&eu| eu == first),
        all_eus.iter().position(|&eu| eu == second),
    ) else {
        return Ok(None);
    };
    // next to each other round the ring: the side edge of each is its other neighbour
    let (before0, before1) = ((i0 + n - 1) % n, (i1 + n - 1) % n);
    let (after0, after1) = ((i0 + 1) % n, (i1 + 1) % n);
    let (side0, side1, mid_idx) = if after0 == i1 {
        (before0, after1, (n == 5).then_some((i1 + 2) % n))
    } else if after1 == i0 {
        (after0, before1, (n == 5).then_some((i0 + 2) % n))
    } else {
        return Ok(None);
    };
    let (Some(&ring0), Some(&ring1)) = (all_eus.get(side0), all_eus.get(side1)) else {
        return Err(SolidError::blend(
            OP_RING,
            BlendFailure::Defect {
                why: "a side edge's place in the ring is not in it, though it is an index \
                      modulo the ring's length",
            },
        ));
    };
    let mid = match mid_idx {
        Some(idx) => {
            let Some(&eu) = all_eus.get(idx) else {
                return Err(SolidError::blend(
                    OP_RING,
                    BlendFailure::Defect {
                        why: "the fifth edge's place in the ring of five is not in it, though it \
                              is an index modulo five",
                    },
                ));
            };
            Some(eu)
        }
        None => None,
    };
    let no_ring = || {
        SolidError::blend(
            OP_RING,
            BlendFailure::CornerShapeNotBuilt(CornerShape::RingEdgesShareNoFace),
        )
    };
    let mut sides = [ring0, ring1];
    let mut walls = [None, None];
    let mut beyond = [None, None];
    for (((slot, wall), far), (blended, ring)) in sides
        .iter_mut()
        .zip(walls.iter_mut())
        .zip(beyond.iter_mut())
        .zip([(first, ring0), (second, ring1)])
    {
        let side = match find_side_edgeuse(target, blended, ring)? {
            Some(side) => side,
            None if mid.is_some() => return Ok(None),
            None => return Err(no_ring()),
        };
        let radial = match eu1::radial(target, side)? {
            Some(radial) => radial,
            None if mid.is_some() => return Ok(None),
            None => {
                return Err(bad_setup(
                    OP_RING,
                    FilletSetUp::RadialEdgeUse,
                    Some(EntityRef::Edgeuse(side)),
                ));
            }
        };
        *slot = side;
        *wall = eu1::face(target, side)?;
        *far = eu1::face(target, radial)?;
    }
    let common = face_by_two_edgeuses(target, Some(first), Some(second), None)?;
    let ([Some(w), Some(c)], [Some(f0), Some(f1)], Some(common)) = (walls, beyond, common) else {
        return if mid.is_some() {
            Ok(None)
        } else {
            Err(no_ring())
        };
    };
    if let Some(mid_eu) = mid {
        let Some(mid_radial) = eu1::radial(target, mid_eu)? else {
            return Ok(None);
        };
        let (Some(mf0), Some(mf1)) = (eu1::face(target, mid_eu)?, eu1::face(target, mid_radial)?)
        else {
            return Ok(None);
        };
        let mid_separates = (mf0 == f0 && mf1 == f1) || (mf0 == f1 && mf1 == f0);
        if !mid_separates
            || f0 == f1
            || [w, c, f0, f1].contains(&common)
            || w == c
            || w == f0
            || w == f1
            || c == f0
            || c == f1
        {
            return Ok(None);
        }
        return Ok(Some(EndFaceRing {
            blended: [first, second],
            ring_sides: [ring0, ring1],
            sides,
            common,
            walls: [w, c],
            end_faces: [f0, f1],
            mid: Some(mid_eu),
        }));
    }
    if f0 != f1 {
        return Err(no_ring());
    }
    if [w, c, f0].contains(&common) || w == c || w == f0 || c == f0 {
        return Err(SolidError::blend(
            OP_RING,
            BlendFailure::CornerShapeNotBuilt(CornerShape::RingFaceRepeated),
        ));
    }
    Ok(Some(EndFaceRing {
        blended: [first, second],
        ring_sides: [ring0, ring1],
        sides,
        common,
        walls: [w, c],
        end_faces: [f0, f0],
        mid: None,
    }))
}

/// Whether the corner of `ring` at `vertex` is the mitre that ends on its end face, decided
/// from the body and the rounds' rails before anything is built: `None` where it is, else
/// the step it is refused at.
///
/// - The rounds' rails on T do not cross beside the vertex, ahead of it along both
///   ([`rails_cross_beside_vertex`], which judges them to second order at the vertex):
///   there is no P. Where the blended edges' tangents are parallel at the vertex within
///   `tangency_tol_deg`, the refusal says which way: edges that run on into each other
///   ([`CornerStep::EndFaceMitreRailsRunOn`]: their rounds would meet in a step on F,
///   which no one corner builds: [`crate::blend::run_on`] puts them in turns) or that leave
///   the vertex along one tangent
///   ([`CornerStep::EndFaceMitreEdgesTurnBack`]: T closes to a cusp there); rails of
///   exactly tangent edges run side by side at every size. Else it says only what was decided
///   ([`CornerStep::EndFaceMitreRailsDoNotCrossAhead`]): the rails may cross past the vertex
///   along one edge (one round too wide for the other) or behind it along both (T turning
///   back at the vertex, at every size), and the two are not told apart.
/// - A side edge of the other convexity than the rounds
///   ([`CornerStep::EndFaceMitreSideEdgeOtherConvexity`]; a smooth side edge is not told
///   from one, the test being of the sign alone): the crease and the ribs lie on the
///   rounds' side of F only where the four edges are of one convexity.
///
/// `solvers` are the rounds' loaded solvers, in the order of the ring's blended edge uses.
///
/// # Errors
///
/// Those of the convexity and continuity tests, the solvers' rail lookups and the rails'
/// crossing.
pub(crate) fn classify(
    k: &Kernel,
    target: &mut Brep,
    vertex: VertexId,
    ring: &EndFaceRing,
    solvers: [&FilletSolver; 2],
    tangency_tol_deg: f64,
) -> Result<Option<CornerStep>> {
    let [s0, s1] = solvers;
    let on_common = [
        (
            s0,
            s0.find_index_of_rail_on_face(target, Some(ring.common))?,
        ),
        (
            s1,
            s1.find_index_of_rail_on_face(target, Some(ring.common))?,
        ),
    ];
    if rails_cross_beside_vertex(k, target, ring.common, on_common, vertex)? {
        for (&blended, &side) in ring.blended.iter().zip(&ring.ring_sides) {
            if !same_convexity_edges(k, target, blended, side, vertex)? {
                return Ok(Some(CornerStep::EndFaceMitreSideEdgeOtherConvexity));
            }
        }
        return Ok(None);
    }
    let [b0, b1] = ring.blended;
    let (continuing, _) = test_g1_continuity(
        k,
        target,
        Some(vertex),
        eu1::edge(target, b0)?,
        eu1::edge(target, b1)?,
        tangency_tol_deg,
    )?;
    Ok(Some(if !continuing {
        CornerStep::EndFaceMitreRailsDoNotCrossAhead
    } else if leaving(k, target, b0, vertex)?.dot(leaving(k, target, b1, vertex)?) < 0.0 {
        CornerStep::EndFaceMitreRailsRunOn
    } else {
        CornerStep::EndFaceMitreEdgesTurnBack
    }))
}

/// How far inside an edge's interval, as a share of it, [`leaving`] reads the edge's direction:
/// far past the rounding of the interval's ends, and too short for a curve to turn.
const JUST_INSIDE: f64 = 1.0e-9;

/// The tangent of the edge of `eu` where it leaves `vertex`, pointing away from it: the
/// curve's first derivative at the end of the edge's interval at `vertex` (its start when
/// `vertex` is its start vertex), negated at the interval's end.
///
/// It is read [`JUST_INSIDE`] the interval. An edge split off at a bend keeps the whole curve,
/// so the vertex is at the bend, and rounding can put the interval's end on either side of it.
/// At the end itself the direction can be that of the piece past the vertex, which is another
/// edge's (tangency-labs/solidcraft#38226).
fn leaving(k: &Kernel, target: &Brep, eu: EdgeuseId, vertex: VertexId) -> Result<Vec3> {
    let e = eu1::edge(target, eu)?.ok_or_else(|| edge_use_without_edge(OP_CLASSIFY, eu))?;
    let curve = edge::curve(target, e)?.ok_or_else(|| edge_without_curve(OP_CLASSIFY, e))?;
    let ivl = edge::interval(target, e)?;
    let at_start = edge::start_vertex(target, e)? == Some(vertex);
    let share = if at_start {
        JUST_INSIDE
    } else {
        1.0 - JUST_INSIDE
    };
    // (the piece that starts at a bend is the one "from the left" there)
    let derivs = curve.evaluate(k, ivl.evaluate(share), 1, at_start, true)?;
    let d = derivs.get(1).copied().ok_or_else(|| {
        missing_defect(
            OP_CLASSIFY,
            "a curve evaluated with one derivative returns it",
        )
    })?;
    Ok(if at_start { d } else { -d })
}

/// A surface with the parameters of a point on it.
struct Foot<'s> {
    surface: &'s Surface,
    domain: Extent2d,
    uv: Point2,
}

/// The foot of `near` on `surface`, over its natural domain; `None` where the drop finds
/// none.
fn foot<'s>(k: &Kernel, surface: &'s Surface, near: Point3) -> Result<Option<Foot<'s>>> {
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let dropped = surface.drop_point::<NoObject>(k, near, &domain, &DropPointOptions::default())?;
    Ok(dropped.success.then_some(Foot {
        surface,
        domain,
        uv: dropped.result_uv,
    }))
}

/// Whether `uv` lies strictly inside `domain`.
fn strictly_inside(domain: &Extent2d, uv: Point2) -> bool {
    let (u, v) = (domain.u_interval(), domain.v_interval());
    uv.x > u.min() && uv.x < u.max() && uv.y > v.min() && uv.y < v.max()
}

/// A point common to two rounds' surfaces and an end surface ([`common_point`]).
#[derive(Debug, Clone, Copy)]
pub(crate) struct CommonPoint {
    /// The point, on the end surface.
    pub point: Point3,
    /// Its parameters on the two rounds.
    pub uvs: [Point2; 2],
    /// The two rounds' natural domains.
    pub domains: [Extent2d; 2],
}

/// The common point of the surfaces `round0`, `round1` and `end` nearest `near`, within
/// `tol` of all three: the three-surface Newton solve
/// ([`Surface::local_surface_surface_intersect`]) from the feet of `near` on each, where the
/// surfaces cross transversally. With it, its parameters on the two rounds. `None` where a
/// foot or the solve finds none, or the point found is farther than `tol` from a surface.
///
/// # Errors
///
/// Those of the drops, the solve and the evaluation.
pub(crate) fn common_point(
    k: &Kernel,
    round0: &Surface,
    round1: &Surface,
    end: &Surface,
    near: Point3,
    tol: f64,
) -> Result<Option<CommonPoint>> {
    let (Some(f0), Some(f1), Some(fe)) = (
        foot(k, round0, near)?,
        foot(k, round1, near)?,
        foot(k, end, near)?,
    ) else {
        return Ok(None);
    };
    let Some(found) = f0.surface.local_surface_surface_intersect(
        k, &f0.domain, f1.surface, &f1.domain, fe.surface, &fe.domain, f0.uv, f1.uv, fe.uv,
    )?
    else {
        return Ok(None);
    };
    if found.distance > tol {
        return Ok(None);
    }
    // on the end surface exactly; the rounds hold it within the solve's distance
    let point = end.evaluate_point(k, found.uv3)?;
    Ok(Some(CommonPoint {
        point,
        uvs: [found.uv1, found.uv2],
        domains: [f0.domain, f1.domain],
    }))
}

/// Whether `point` lies inside the face `face` of the body (not on its boundary, not off it).
fn inside_face(k: &Kernel, target: &mut Brep, face: FaceId, point: Point3) -> Result<bool> {
    let zone = zone_tol3d(k, target.face(face)?.tolerance);
    let mut on = PointClassification::new(zone);
    point_3d_classify(
        k,
        target,
        face,
        point,
        zone,
        true,
        &mut on,
        Point3dClassifyOptions::default(),
    )?;
    Ok(on.point_class() == PointClassType::Face)
}

/// Whether the rail end `rail_end` (A or B) was found on its side edge `side`'s own span.
/// The rail's own solve (`FilletBrep::calc_rail_int_edgeuse`) leaves an end it does not
/// find at `SM_FV_NO_INT_RAIL_EU` (no error at a corner that is not blending; its local
/// solves finding nothing includes their not converging), keeps one it finds on a straight
/// side edge's line run on past the edge's end, and places one on the next edge between the
/// same two faces where the side edge ends at a seam's vertex, re-pointing the end's edge
/// use to it; none of these is on the side edge's own span, which is all this mitre builds,
/// so each is told here from the end's status, the edge use it is on, its parameter on the
/// edge and its distance from the edge's point at that parameter (within `tol` or the edge's own
/// tolerance, the larger: the end is on the rail's face, which a tolerant edge's curve
/// stands that far off).
///
/// # Errors
///
/// [`BlendFailure::CornerInputInvalid`] for a rail end left in any other unplaced state;
/// those of the lookups.
fn rail_end_on_side_edge(
    k: &Kernel,
    target: &Brep,
    pseudo: &FilletBrep,
    rail_end: VertexId,
    side: EdgeuseId,
    tol: f64,
) -> Result<bool> {
    let fv = pseudo.fillet_vertex(rail_end)?;
    if fv.status() == FilStatus::NoIntRailEu {
        return Ok(false);
    }
    if !fv.is_processed() {
        return Err(bad_input(
            OP_PLACE,
            CornerInput::VertexNotProcessed,
            Some(EntityRef::Vertex(rail_end)),
        ));
    }
    // the rail's solve re-points an end it does not find on the side edge to the next edge
    // between the same two faces (a side edge split by a seam's vertex) and places it there:
    // on a further piece, which the ribs and the shortened side edge are not built for
    if fv.point_classification().object() != Some(EntityRef::Edgeuse(side)) {
        return Ok(false);
    }
    let edge = eu1::edge(target, side)?.ok_or_else(|| edge_use_without_edge(OP_PLACE, side))?;
    let ivl = edge::interval(target, edge)?;
    // the slack the rail's own solve gives an end of the edge
    let slack = EFF_ZERO * (1.0 + ivl.length());
    let t = fv.original_t_param();
    if t < ivl.min() - slack || t > ivl.max() + slack {
        return Ok(false);
    }
    // the parameter is the end's foot on the edge's curve, which stops at the curve's ends:
    // an end found past them has its foot at the curve's end, away from the end itself
    let curve = edge::curve(target, edge)?.ok_or_else(|| edge_without_curve(OP_PLACE, edge))?;
    let foot = curve.evaluate_point(k, t)?;
    let within = tol.max(zone_tol3d(k, edge::tolerance(target, edge)?));
    Ok(foot.distance(pseudo.vertex_point(rail_end)?) <= within)
}

/// Q, where the crease of the corner's two rounds ends on its end face: placed once both
/// rounds are traced and P, A and B are placed, as the common point of the two rounds'
/// surfaces and the end face's nearest the vertex ([`common_point`]). The mitre and both end
/// ribs are then built between placed ends, from the one Q. Nothing where the corner is not
/// this mitre or Q is placed already; `Some(step)` where the corner is refused at `step`,
/// each decided from its own geometry, in this order:
///
/// - a rail end not found on its side edge's own span
///   ([`CornerStep::EndFaceMitreRailMissesSideEdge`]);
/// - a round's rail on its other face meeting the other round's surface, at their crossing
///   nearest the vertex, inside that face:
///   the crease crosses that rail there, short of the end face
///   ([`CornerStep::EndFaceMitreCreaseLeavesRound`]);
/// - no common point found ([`CornerStep::EndFaceMitreCreaseEndNotFound`]: not found is
///   not a decision about the rounds);
/// - a common point not inside the end face, not strictly inside both rounds' surfaces or
///   not on the vertex's side of P ([`CornerStep::EndFaceMitreCreaseEndOffEndFace`]).
///
/// `extended_surfaces` is the executive's map of extended face surfaces: the end ribs are
/// cut with the end face's entry there where it has one, so Q is solved on the same surface.
///
/// # Errors
///
/// A reviewed `Defect` for a corner whose vertices and edges are not the four and three its
/// topology makes; [`BlendFailure::CornerInputInvalid`] for a corner whose P is not placed,
/// a rail end unplaced otherwise than by its solve's miss or a mitre without its rounds;
/// [`SolverFailure::FilletGeomWithoutSurface`] and [`SolverFailure::FilletGeomWithoutRail`]
/// for a round not traced; those of the solves and the classifications.
pub(crate) fn place_crease_end(
    k: &Kernel,
    target: &mut Brep,
    pseudo: &mut FilletBrep,
    corner_id: FilletCornerId,
    corner: &mut FilletCorner,
    extended_surfaces: &BTreeMap<FaceId, Surface>,
) -> Result<Option<CornerStep>> {
    let Some(EndFaceMitre {
        ring, wall_rails, ..
    }) = corner.end_face_mitre
    else {
        return Ok(None);
    };
    // Already placed (including a five-edge asymmetric corner whose topology was already
    // expanded to five vertices and four edges).
    if let Some(&q) = corner.vertices.get(3) {
        if pseudo.fillet_vertex(q)?.is_processed() {
            return Ok(None);
        }
    }
    // Nothing shortens this corner's lists: its adjustment is skipped, the degeneracy check
    // runs once, before Q is placed (an unplaced vertex is not degenerate), no edge of its
    // kinds is marked to be squeezed, and a rib that fails fails the corner
    // (`FilletCorner::calc_corner_edge_geom_with`).
    let (&[p, a, b, q], &[mitre, rib0, rib1]) =
        (corner.vertices.as_slice(), corner.edges.as_slice())
    else {
        return Err(SolidError::blend(
            OP_PLACE,
            BlendFailure::Defect {
                why: "the mitre that ends on its end face does not have its four vertices and \
                      three edges, though its topology makes them and no later step of this \
                      corner removes one",
            },
        ));
    };
    for (rail_end, side) in [a, b].into_iter().zip(ring.sides) {
        if !rail_end_on_side_edge(k, target, pseudo, rail_end, side, corner.approx_tol_3d)? {
            return Ok(Some(CornerStep::EndFaceMitreRailMissesSideEdge));
        }
    }
    if !pseudo.fillet_vertex(p)?.is_processed() {
        return Err(bad_input(
            OP_PLACE,
            CornerInput::VertexNotProcessed,
            Some(EntityRef::Vertex(p)),
        ));
    }
    let vertex = corner
        .vertex
        .ok_or_else(|| bad_setup(OP_PLACE, FilletSetUp::CornerVertex, None))?;
    let near = target.vertex(vertex)?.point;
    let tol = corner.approx_tol_3d;
    let geoms = mitre_geoms(pseudo, mitre)?;
    let at_p = pseudo.vertex_point(p)?;
    if let Some(mid_eu) = ring.mid {
        return place_crease_end_five_edge(
            k,
            target,
            pseudo,
            corner_id,
            corner,
            extended_surfaces,
            FiveEdgeCrease {
                ring,
                wall_rails,
                mid_eu,
                a,
                b,
                q,
                ribs: [rib0, rib1],
                geoms,
                near,
                at_p,
                tol,
            },
        );
    }
    let end_face = ring.end_faces[0];
    let found = {
        let round = |g: FilletGeomId| -> Result<&Surface> {
            pseudo.geom(g)?.fillet_surface(None)?.ok_or_else(|| {
                solver_input(
                    OP_PLACE,
                    SolverFailure::FilletGeomWithoutSurface { fillet_geom: g },
                    None,
                )
            })
        };
        let rail_on_wall = |g: FilletGeomId, side: usize| -> Result<&Curve> {
            let rail = pseudo.geom(g)?.rail(side).ok_or_else(|| {
                solver_input(
                    OP_PLACE,
                    SolverFailure::FilletGeomWithoutRail {
                        fillet_geom: g,
                        side,
                    },
                    None,
                )
            })?;
            pseudo.brep().edge(rail)?.curve.as_ref().ok_or_else(|| {
                bad_setup(
                    OP_PLACE,
                    FilletSetUp::RailCurve,
                    Some(EntityRef::Edge(rail)),
                )
            })
        };
        let [g0, g1] = geoms;
        let rounds = [round(g0)?, round(g1)?];
        // the crease is on both rounds: where one's rail on its other face meets the other
        // round inside that face, the crease crosses that rail there, before the end face
        for (((g, side), wall), other) in geoms
            .into_iter()
            .zip(wall_rails)
            .zip(ring.walls)
            .zip([rounds[1], rounds[0]])
        {
            let rail = rail_on_wall(g, side)?;
            if let Some((_, at)) = rail_crossing_nearest(k, rail, other, near, tol)? {
                if inside_face(k, target, wall, at)? {
                    return Ok(Some(CornerStep::EndFaceMitreCreaseLeavesRound));
                }
            }
        }
        let end = match extended_surfaces.get(&end_face) {
            Some(extended) => extended,
            None => target
                .face(end_face)?
                .surface
                .as_ref()
                .ok_or_else(|| face_without_surface(OP_PLACE, end_face))?,
        };
        common_point(k, rounds[0], rounds[1], end, near, tol)?
    };
    let Some(CommonPoint {
        point,
        uvs,
        domains,
    }) = found
    else {
        return Ok(Some(CornerStep::EndFaceMitreCreaseEndNotFound));
    };
    let [uv0, uv1] = uvs;
    let [d0, d1] = domains;
    // on the vertex's side of the rails' crossing: the crease runs from P towards the vertex
    if !strictly_inside(&d0, uv0)
        || !strictly_inside(&d1, uv1)
        || (point - at_p).dot(near - at_p) <= 0.0
        || !inside_face(k, target, end_face, point)?
    {
        return Ok(Some(CornerStep::EndFaceMitreCreaseEndOffEndFace));
    }
    pseudo.set_vertex_point(q, point)?;
    pseudo
        .fillet_vertex_mut(q)?
        .set_status(FilStatus::Processed);
    Ok(None)
}

/// Inputs bundled for [`place_crease_end_five_edge`].
#[derive(Clone, Copy)]
struct FiveEdgeCrease {
    ring: EndFaceRing,
    wall_rails: [usize; 2],
    mid_eu: EdgeuseId,
    a: VertexId,
    b: VertexId,
    q: VertexId,
    ribs: [crate::topology::EdgeId; 2],
    geoms: [FilletGeomId; 2],
    near: Point3,
    at_p: Point3,
    tol: f64,
}

/// Places Q (and, when the crease lands strictly inside one of the two end faces rather than on
/// `mid`, a fifth vertex M on `mid` where the continuing round crosses onto the other end face)
/// for a five-edge end-face mitre (tangency-labs/solidcraft#43779).
#[allow(clippy::too_many_lines)]
fn place_crease_end_five_edge(
    k: &Kernel,
    target: &mut Brep,
    pseudo: &mut FilletBrep,
    corner_id: FilletCornerId,
    corner: &mut FilletCorner,
    extended_surfaces: &BTreeMap<FaceId, Surface>,
    ctx: FiveEdgeCrease,
) -> Result<Option<CornerStep>> {
    let FiveEdgeCrease {
        ring,
        wall_rails,
        mid_eu,
        a,
        b,
        q,
        ribs: [rib0, rib1],
        geoms,
        near,
        at_p,
        tol,
    } = ctx;
    let [f0, f1] = ring.end_faces;
    let mid_edge =
        eu1::edge(target, mid_eu)?.ok_or_else(|| edge_use_without_edge(OP_PLACE, mid_eu))?;
    let mid_ivl = edge::interval(target, mid_edge)?;
    let mid_tol = tol.max(zone_tol3d(k, edge::tolerance(target, mid_edge)?));
    let slack = EFF_ZERO * (1.0 + mid_ivl.length());

    // First check that neither round's wall rail crosses the other round inside its wall.
    for (((g, side), wall), other_g) in geoms
        .into_iter()
        .zip(wall_rails)
        .zip(ring.walls)
        .zip([geoms[1], geoms[0]])
    {
        let crossing = {
            let rail_id = pseudo.geom(g)?.rail(side).ok_or_else(|| {
                solver_input(
                    OP_PLACE,
                    SolverFailure::FilletGeomWithoutRail {
                        fillet_geom: g,
                        side,
                    },
                    None,
                )
            })?;
            let rail = pseudo.brep().edge(rail_id)?.curve.as_ref().ok_or_else(|| {
                bad_setup(
                    OP_PLACE,
                    FilletSetUp::RailCurve,
                    Some(EntityRef::Edge(rail_id)),
                )
            })?;
            let other = pseudo.geom(other_g)?.fillet_surface(None)?.ok_or_else(|| {
                solver_input(
                    OP_PLACE,
                    SolverFailure::FilletGeomWithoutSurface {
                        fillet_geom: other_g,
                    },
                    None,
                )
            })?;
            rail_crossing_nearest(k, rail, other, near, tol)?
        };
        if let Some((_, at)) = crossing {
            if inside_face(k, target, wall, at)? {
                return Ok(Some(CornerStep::EndFaceMitreCreaseLeavesRound));
            }
        }
    }

    // Solve the common point on each end face and the crossings of `mid` with both rounds while
    // borrowing `pseudo` and `target` immutably.
    let (q0, q1, on_mid, cross_r0, cross_r1) = {
        let round = |g: FilletGeomId| -> Result<&Surface> {
            pseudo.geom(g)?.fillet_surface(None)?.ok_or_else(|| {
                solver_input(
                    OP_PLACE,
                    SolverFailure::FilletGeomWithoutSurface { fillet_geom: g },
                    None,
                )
            })
        };
        let end_surface = |face: FaceId| -> Result<&Surface> {
            match extended_surfaces.get(&face) {
                Some(extended) => Ok(extended),
                None => target
                    .face(face)?
                    .surface
                    .as_ref()
                    .ok_or_else(|| face_without_surface(OP_PLACE, face)),
            }
        };
        let [g0, g1] = geoms;
        let rounds = [round(g0)?, round(g1)?];
        let q0 = common_point(k, rounds[0], rounds[1], end_surface(f0)?, near, tol)?;
        let q1 = common_point(k, rounds[0], rounds[1], end_surface(f1)?, near, tol)?;
        let mid_curve =
            edge::curve(target, mid_edge)?.ok_or_else(|| edge_without_curve(OP_PLACE, mid_edge))?;

        let on_both_rounds = |pt: Point3| -> Result<bool> {
            for r in rounds {
                let Some(f) = foot(k, r, pt)? else {
                    return Ok(false);
                };
                if !strictly_inside(&f.domain, f.uv)
                    || r.evaluate_point(k, f.uv)?.distance(pt) > mid_tol
                {
                    return Ok(false);
                }
            }
            Ok(true)
        };

        // Case 1: the crease hits `mid` directly (e.g. symmetric arms / equal radii).
        let mut on_mid = None;
        for cand in [q0, q1].into_iter().flatten() {
            let dropped = mid_curve.drop_point(
                k,
                &mid_ivl,
                cand.point,
                None,
                tol,
                None,
                SolverOperation::Minimize,
            )?;
            if dropped.success
                && dropped.parameter > mid_ivl.min() + slack
                && dropped.parameter < mid_ivl.max() - slack
            {
                let pt_mid = mid_curve.evaluate_point(k, dropped.parameter)?;
                if pt_mid.distance(cand.point) <= mid_tol
                    && (pt_mid - at_p).dot(near - at_p) > 0.0
                    && on_both_rounds(pt_mid)?
                {
                    on_mid = Some((dropped.parameter, pt_mid));
                    break;
                }
            }
        }

        // Collect crossings of `mid` strictly inside `mid_ivl` and strictly inside each round.
        let collect_crossings = |r: &Surface| -> Result<Vec<(f64, Point3)>> {
            let mut out = Vec::new();
            for (t, pt) in rail_crossings_in(k, mid_curve, r, &mid_ivl, tol)? {
                if t > mid_ivl.min() + slack && t < mid_ivl.max() - slack {
                    if let Some(f) = foot(k, r, pt)? {
                        if strictly_inside(&f.domain, f.uv)
                            && r.evaluate_point(k, f.uv)?.distance(pt) <= mid_tol
                        {
                            out.push((t, pt));
                        }
                    }
                }
            }
            Ok(out)
        };
        let cross_r0 = collect_crossings(rounds[0])?;
        let cross_r1 = collect_crossings(rounds[1])?;

        // Fallback for Case 1 when Newton missed a grazing end surface but `mid` crosses both
        // rounds at the same point.
        if on_mid.is_none() {
            let mut best: Option<(f64, f64, Point3)> = None;
            for &(t0, p0) in &cross_r0 {
                if (p0 - at_p).dot(near - at_p) <= 0.0 {
                    continue;
                }
                for &(_, p1) in &cross_r1 {
                    if p0.distance(p1) <= mid_tol {
                        let d = p0.distance(near);
                        if best.is_none_or(|(bd, _, _)| d < bd) {
                            best = Some((d, t0, p0));
                        }
                    }
                }
            }
            if let Some((_, t_mid, pt_mid)) = best {
                on_mid = Some((t_mid, pt_mid));
            }
        }
        (q0, q1, on_mid, cross_r0, cross_r1)
    };

    if let Some((t_mid, pt_mid)) = on_mid {
        pseudo.set_vertex_point(q, pt_mid)?;
        let fv = pseudo.fillet_vertex_mut(q)?;
        fv.set_point_class(PointClassType::Edgeuse, Some(EntityRef::Edgeuse(mid_eu)));
        fv.set_original_t_param(t_mid);
        fv.set_status(FilStatus::Processed);
        return Ok(None);
    }

    // Case 2: the crease ends strictly inside one end face (f0 or f1), and the other round
    // continues across that face to `mid` (new vertex M) and then across the other end face.
    let valid_on_face =
        |target: &mut Brep, cp: Option<CommonPoint>, face: FaceId| -> Result<Option<Point3>> {
            let Some(CommonPoint {
                point,
                uvs: [uv0, uv1],
                domains: [d0, d1],
            }) = cp
            else {
                return Ok(None);
            };
            if !strictly_inside(&d0, uv0)
                || !strictly_inside(&d1, uv1)
                || (point - at_p).dot(near - at_p) <= 0.0
                || !inside_face(k, target, face, point)?
            {
                return Ok(None);
            }
            Ok(Some(point))
        };
    let hit0 = valid_on_face(target, q0, f0)?;
    let hit1 = valid_on_face(target, q1, f1)?;
    let (q_pt, f_hit, f_other, cont_geom, old_rib, other_end, crossings) = match (hit0, hit1) {
        (Some(pt), None) => (pt, f0, f1, geoms[1], rib1, b, &cross_r1),
        (None, Some(pt)) => (pt, f1, f0, geoms[0], rib0, a, &cross_r0),
        _ => {
            return Ok(Some(if q0.is_none() && q1.is_none() {
                CornerStep::EndFaceMitreCreaseEndNotFound
            } else {
                CornerStep::EndFaceMitreCreaseEndOffEndFace
            }));
        }
    };
    let mut best_m: Option<(f64, f64, Point3)> = None;
    for &(t, pt) in crossings {
        let d = pt.distance(q_pt);
        if d > mid_tol && best_m.is_none_or(|(bd, _, _)| d < bd) {
            best_m = Some((d, t, pt));
        }
    }
    let Some((_, m_t, m_pt)) = best_m else {
        return Ok(Some(CornerStep::EndFaceMitreCreaseEndOffEndFace));
    };

    pseudo.set_vertex_point(q, q_pt)?;
    {
        let fv = pseudo.fillet_vertex_mut(q)?;
        fv.set_point_class(PointClassType::Face, Some(EntityRef::Face(f_hit)));
        fv.set_status(FilStatus::Processed);
    }

    let m = new_corner_vertex(k, pseudo, corner_id)?;
    pseudo.set_vertex_point(m, m_pt)?;
    {
        let fv = pseudo.fillet_vertex_mut(m)?;
        fv.set_point_class(PointClassType::Edgeuse, Some(EntityRef::Edgeuse(mid_eu)));
        fv.set_original_t_param(m_t);
        fv.set_fillet_vertex_type(FilletVertexType::Precomputed);
        fv.set_status(FilStatus::Processed);
    }
    corner.vertices.push(m);

    pseudo.delete_fillet_edge(old_rib)?;
    corner.edges.retain(|&e| e != old_rib);
    for (from, to, face) in [(q, m, f_hit), (m, other_end, f_other)] {
        let rib = pseudo.make_fillet_edge(Some(from), Some(to), Some(corner_id))?;
        let primary = eu1::primary_edgeuse(pseudo.brep(), rib)?.ok_or_else(|| {
            missing_defect(
                OP_PLACE,
                "a newly created five-edge mitre rib has no primary edge use",
            )
        })?;
        pseudo.set_edgeuse_fillet_geom(primary, Some(cont_geom))?;
        let edge = pseudo.fillet_edge_mut(rib)?;
        edge.set_fillet_edge_type(FilletEdgeType::FilletXSideFace);
        edge.set_original_face(Some(face));
        corner.edges.push(rib);
    }
    Ok(None)
}

/// Where the other round runs on past the wall W of the round the crease leaves
/// ([`run_on_past_wall`]), in closed form.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RunOn {
    /// The round the crease leaves (0 or 1, in the ring's order).
    pub left: usize,
    /// X: where the crease leaves that round, on its rail on its other face.
    pub crease_end: Point3,
    /// The centre of that round's ball at X.
    pub centre: Point3,
    /// Q: where the other round's cylinder meets the side edge of the round left.
    pub on_side_edge: Point3,
    /// Q's parameter on that edge.
    pub side_parameter: f64,
    /// How far past the vertex the other round's cylinder must be traced along its edge to
    /// hold Q: from the ball at the rails' crossing to Q, and the radius more.
    pub reach: f64,
}

/// The unit normals of the corner's faces at `vertex`, each pointing to the side the four
/// edges lie on: T's, the two walls' and F's.
struct CornerPlanes {
    common: Vec3,
    walls: [Vec3; 2],
    end: Vec3,
}

/// Where the crease of two cylinders of radius `r` leaves one of them before F, in closed
/// form; `None` where it reaches F first, or no point is decided.
///
/// `apex` is the vertex, `blended` and `sides` the unit directions its edges leave it along
/// (each round's side edge with its round), `side_lengths` the side edges' lengths.
/// The two axes run along the blended edges through one point C, at `r` from T, W and C's
/// planes. By the mirror that swaps the axes, the crease is in the plane through C square to
/// `b0 - b1`, and it turns about both axes by one angle, from the rails' crossing on T. Round
/// i's rail on its wall, `C - r n_i + s b_i`, is in that plane at
/// `s = -r (n_i . b_j) / (1 - b_i . b_j)`; the crease leaves the round whose rail comes first,
/// the one of the smaller turn. That is before F where the point is on the edges' side of F's
/// plane. The other round then ends on the left round's side edge at Q, where the line from
/// the vertex, which starts outside its cylinder, first enters it.
fn run_on_of(
    apex: Point3,
    planes: &CornerPlanes,
    blended: [Vec3; 2],
    sides: [Vec3; 2],
    side_lengths: [f64; 2],
    r: f64,
    tol: f64,
) -> Option<RunOn> {
    let CornerPlanes { common, walls, end } = planes;
    let [w0, w1] = *walls;
    let volume = common.dot(w0.cross(w1));
    if volume.abs() <= EFF_ZERO {
        return None;
    }
    let centre = apex + (w0.cross(w1) + w1.cross(*common) + common.cross(w0)) * (r / volume);
    // the round of the smaller turn from T to its wall: the larger cosine
    let left = usize::from(common.dot(w1) > common.dot(w0));
    let ([bi, bj], n, side, length) = {
        let ([b0, b1], [s0, s1], [l0, l1]) = (blended, sides, side_lengths);
        if left == 0 {
            ([b0, b1], w0, s0, l0)
        } else {
            ([b1, b0], w1, s1, l1)
        }
    };
    let apart = 1.0 - bi.dot(bj);
    if apart <= EFF_ZERO {
        return None;
    }
    let ball = centre - bi * (r * n.dot(bj) / apart);
    let crease_end = ball - n * r;
    if (crease_end - apex).dot(*end) <= tol {
        return None;
    }
    // apex + t side at r from the other round's axis: a t^2 + 2 b t + c = 0
    let from_axis = |v: Vec3| v - bj * v.dot(bj);
    let (o, d) = (from_axis(apex - centre), from_axis(side));
    let (a, b, c) = (d.dot(d), o.dot(d), o.dot(o) - r * r);
    let disc = b * b - a * c;
    if a <= EFF_ZERO || b >= 0.0 || c <= 0.0 || disc <= 0.0 {
        return None;
    }
    let t = c / (det::sqrt(disc) - b);
    if t <= tol || t >= length - tol {
        return None;
    }
    Some(RunOn {
        left,
        crease_end,
        centre: ball,
        on_side_edge: apex + side * t,
        side_parameter: 0.0,
        reach: (centre - (apex + side * t)).dot(bj).abs() + r,
    })
}

/// The radius of a constant circular round, from its two offsets; `None` for any other blend.
fn circular_radius(solver: &FilletSolver, tol: f64) -> Result<Option<f64>> {
    let circular = solver
        .fsg
        .as_ref()
        .is_some_and(|f| f.fillet_surface_generator_type() == FilletSurfaceGeneratorType::Circular);
    if !circular || solver.chamfer.is_some() {
        return Ok(None);
    }
    let (Some(first), Some(second)) = (solver.surface(0)?, solver.surface(1)?) else {
        return Ok(None);
    };
    let r = first.surface.offset_distance().abs();
    let other = second.surface.offset_distance().abs();
    Ok(((r - other).abs() <= tol && r > tol).then_some(r))
}

/// Whether the crease at the corner of `ring` leaves one round before F ([`run_on_of`]): the
/// round left then ends at X, where its rail on its wall W meets the crease, and the other runs
/// on alone, over W from X to Q on the side edge between W and F, and over F from Q to its own
/// rail's end. No surface is added: the crease is the two cylinders' conic, and both ribs are
/// the other cylinder's sections by W's and F's planes. `None` where the rounds (`solvers`, in
/// the ring's order) are not of one constant radius between planes, the crease leaves neither,
/// or the other round does not end on the side edge's span.
///
/// # Errors
///
/// Those of the lookups, the evaluations and the classification.
pub(crate) fn run_on_past_wall(
    k: &Kernel,
    target: &mut Brep,
    vertex: VertexId,
    ring: &EndFaceRing,
    solvers: [&FilletSolver; 2],
    tol: f64,
) -> Result<Option<RunOn>> {
    if ring.mid.is_some() {
        return Ok(None);
    }
    let [s0, s1] = solvers;
    let (Some(r), Some(r1)) = (circular_radius(s0, tol)?, circular_radius(s1, tol)?) else {
        return Ok(None);
    };
    if (r - r1).abs() > tol {
        return Ok(None);
    }
    let apex = target.vertex(vertex)?.point;
    let [b0, b1] = ring.blended;
    let blended = [
        leaving(k, target, b0, vertex)?.unitize()?,
        leaving(k, target, b1, vertex)?.unitize()?,
    ];
    let mut sides = [Vec3::default(); 2];
    let mut side_lengths = [0.0_f64; 2];
    for ((side, length), &eu) in sides
        .iter_mut()
        .zip(&mut side_lengths)
        .zip(&ring.ring_sides)
    {
        *side = leaving(k, target, eu, vertex)?.unitize()?;
        let e = eu1::edge(target, eu)?.ok_or_else(|| edge_use_without_edge(OP_CLASSIFY, eu))?;
        let Some(far) = edge::other_vertex(target, e, Some(vertex))? else {
            return Ok(None);
        };
        // between two planes the edge is a line
        *length = target.vertex(far)?.point.distance(apex);
    }
    // each face's plane, its normal turned to the side the edges off it lie on
    let ([d0, d1], [e0, e1]) = (blended, sides);
    let [w0, w1] = ring.walls;
    let mut normals = [Vec3::default(); 4];
    for (normal, (face, across)) in normals.iter_mut().zip([
        (ring.common, e0 + e1),
        (w0, d1 + e1),
        (w1, d0 + e0),
        (ring.end_faces[0], d0 + d1),
    ]) {
        let mid = face2::uv_domain(target, face)?.mid();
        let surface =
            face2::surface(target, face)?.ok_or_else(|| face_without_surface(OP_CLASSIFY, face))?;
        let plane = BlendQuadric::from_surface(k, surface, mid, tol)?;
        if plane.kind != QuadricKind::Plane {
            return Ok(None);
        }
        *normal = if plane.dir.dot(across) < 0.0 {
            -plane.dir
        } else {
            plane.dir
        };
    }
    let [common, n0, n1, end] = normals;
    let planes = CornerPlanes {
        common,
        walls: [n0, n1],
        end,
    };
    let Some(run_on) = run_on_of(apex, &planes, blended, sides, side_lengths, r, tol) else {
        return Ok(None);
    };
    let [side0, side1] = ring.sides;
    let (wall, side) = if run_on.left == 0 {
        (w0, side0)
    } else {
        (w1, side1)
    };
    if !inside_face(k, target, wall, run_on.crease_end)? {
        return Ok(None);
    }
    let e = eu1::edge(target, side)?.ok_or_else(|| edge_use_without_edge(OP_CLASSIFY, side))?;
    let dropped = edge::curve(target, e)?
        .ok_or_else(|| edge_without_curve(OP_CLASSIFY, e))?
        .drop_point(
            k,
            &edge::interval(target, e)?,
            run_on.on_side_edge,
            None,
            tol,
            None,
            SolverOperation::Minimize,
        )?;
    Ok(dropped.success.then_some(RunOn {
        side_parameter: dropped.parameter,
        ..run_on
    }))
}

/// Places X, the end of the crease that leaves a round before F ([`RunOn`]), on that round's
/// rail once P is placed: the round's section there is the ball's at X, solved from its section
/// at P. Returns the other round's solver with the length its trace must reach past the vertex
/// ([`RunOn::reach`]); `None` at any other corner.
///
/// # Errors
///
/// [`BlendFailure::CornerInputInvalid`] for a corner whose P is not placed; those of the
/// lookups and of the section's solve.
pub(crate) fn place_run_on(
    k: &Kernel,
    pseudo: &mut FilletBrep,
    corner: &FilletCorner,
    solvers: &dyn BallSolvers,
) -> Result<Option<(FilletSolverId, f64)>> {
    let Some(EndFaceMitre {
        run_on: Some(run_on),
        ..
    }) = corner.end_face_mitre
    else {
        return Ok(None);
    };
    let (&[p, a, b, _], &[mitre, _, _]) = (corner.vertices.as_slice(), corner.edges.as_slice())
    else {
        return Err(SolidError::blend(
            OP_PLACE,
            BlendFailure::Defect {
                why: "the mitre whose crease leaves a round does not have its four vertices and \
                      three edges, though its topology makes them and no step before this one \
                      removes one",
            },
        ));
    };
    let [g0, g1] = mitre_geoms(pseudo, mitre)?;
    let (x, geom, other) = if run_on.left == 0 {
        (a, g0, g1)
    } else {
        (b, g1, g0)
    };
    let runs_on = pseudo.geom(other)?.fillet_solver().ok_or_else(|| {
        solver_input(
            OP_PLACE,
            SolverFailure::FilletGeomWithoutSolver { fillet_geom: other },
            None,
        )
    })?;
    if pseudo.fillet_vertex(x)?.is_processed() {
        return Ok(Some((runs_on, run_on.reach)));
    }
    if !pseudo.fillet_vertex(p)?.is_processed() {
        return Err(bad_input(
            OP_PLACE,
            CornerInput::VertexNotProcessed,
            Some(EntityRef::Vertex(p)),
        ));
    }
    let from = rail_vertexuse(pseudo, p, geom)?;
    let at_p = pseudo.fillet_vertexuse(from)?.tsect_pnt().clone();
    let to = rail_vertexuse(pseudo, x, geom)?;
    pseudo.fillet_vertexuse_mut(to)?.set_tsect_pnt(&at_p);
    let own = sections_through(k, pseudo, solvers, x, run_on.centre, corner.approx_tol_3d)?;
    pseudo.set_vertex_point(x, run_on.crease_end)?;
    let record = pseudo.fillet_vertex_mut(x)?;
    if let Some(uv) = own {
        record.set_original_uv(uv);
    }
    record.set_status(FilStatus::Processed);
    Ok(Some((runs_on, run_on.reach)))
}

/// The fillet geometries of the mitre's two rounds: its primary edge use's and its mate's.
fn mitre_geoms(pseudo: &FilletBrep, mitre: crate::topology::EdgeId) -> Result<[FilletGeomId; 2]> {
    let no_geom = |eu: Option<EdgeuseId>| {
        bad_input(
            OP_PLACE,
            CornerInput::EdgeUseWithoutFilletGeometry,
            eu.map(EntityRef::Edgeuse),
        )
    };
    let primary = eu1::primary_edgeuse(pseudo.brep(), mitre)?.ok_or_else(|| no_geom(None))?;
    let mate = eu1::mate(pseudo.brep(), primary)?.ok_or_else(|| no_geom(Some(primary)))?;
    Ok([
        pseudo
            .fillet_edgeuse(primary)?
            .fillet_geom()
            .ok_or_else(|| no_geom(Some(primary)))?,
        pseudo
            .fillet_edgeuse(mate)?
            .fillet_geom()
            .ok_or_else(|| no_geom(Some(mate)))?,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::{Vec2, Vec3};
    use crate::surface::plane::Plane;

    /// The plane through `origin` spanned by the unit vectors `x` and `y`, 20 each way.
    fn plane(origin: Point3, x: Vec3, y: Vec3) -> Surface {
        Surface::from(Plane::new(
            origin,
            x,
            y,
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(-20.0, -20.0, 20.0, 20.0),
        ))
    }

    /// The planes x = 1, y = 2 and x + y + z = 6 meet in the one point (1, 2, 3); from the
    /// origin, which is on none of them, the solve finds it on all three.
    #[test]
    fn three_planes_meet_at_their_common_point() {
        let k = Kernel::default();
        let (ex, ey, ez) = (
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
        );
        let r = 0.5_f64.sqrt();
        let s = 6.0_f64.sqrt();
        let round0 = plane(Point3::new(1.0, 0.0, 0.0), ey, ez);
        let round1 = plane(Point3::new(0.0, 2.0, 0.0), ez, ex);
        let end = plane(
            Point3::new(2.0, 2.0, 2.0),
            Vec3::new(r, -r, 0.0),
            Vec3::new(1.0 / s, 1.0 / s, -2.0 / s),
        );
        let CommonPoint {
            point,
            uvs,
            domains,
        } = common_point(&k, &round0, &round1, &end, Point3::new(0.0, 0.0, 0.0), 1e-9)
            .unwrap()
            .unwrap();
        assert!(
            point.distance(Point3::new(1.0, 2.0, 3.0)) < 1e-12,
            "{point:?}"
        );
        // (1, 2, 3) is at (y, z) = (2, 3) on x = 1 and at (z, x) = (3, 1) on y = 2
        assert!(uvs[0].distance(Point2::new(2.0, 3.0)) < 1e-12, "{uvs:?}");
        assert!(uvs[1].distance(Point2::new(3.0, 1.0)) < 1e-12, "{uvs:?}");
        assert!(strictly_inside(&domains[0], uvs[0]) && strictly_inside(&domains[1], uvs[1]));
    }

    /// Two parallel planes have no common point with a third: none is found.
    #[test]
    fn parallel_rounds_have_no_common_point() {
        let k = Kernel::default();
        let (ex, ey, ez) = (
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
        );
        let round0 = plane(Point3::new(1.0, 0.0, 0.0), ey, ez);
        let round1 = plane(Point3::new(2.0, 0.0, 0.0), ey, ez);
        let end = plane(Point3::new(0.0, 0.0, 3.0), ex, ey);
        let found =
            common_point(&k, &round0, &round1, &end, Point3::new(0.0, 0.0, 0.0), 1e-9).unwrap();
        assert!(found.is_none());
    }

    /// SolidCraft #35929: a hexagonal hub's corner at the origin, its sides drafted by 2
    /// degrees both ways from z = 0, a round of 1 on the crease towards -x and one on the corner
    /// edge above. X is on the crease round's lower plane at 1 from both axes, on the
    /// body's side of the plane beyond it. Below the vertex by h the lower corner edge is at
    /// y = -m h, m = tan 2 / cos 30, and the corner round's axis at y = m h - 1 / (cos 30 cos 2):
    /// 1 apart, square to the axis, at h = (1 / (cos 30 cos 2) - sqrt(1 + m^2)) / (2 m). An edge
    /// shorter than that has no Q.
    #[test]
    fn the_wider_round_runs_on_past_a_hubs_crease_to_the_edge_below() {
        let (sin, cos) = det::sin_cos(crate::math::PI / 90.0);
        let c = det::sqrt(0.75);
        let m = sin / cos / c;
        let slant = det::sqrt(1.0 + m * m);
        let planes = CornerPlanes {
            common: Vec3::new(0.5 * cos, -c * cos, -sin),
            walls: [
                Vec3::new(0.5 * cos, -c * cos, sin),
                Vec3::new(-0.5 * cos, -c * cos, -sin),
            ],
            end: Vec3::new(-0.5 * cos, -c * cos, sin),
        };
        let crease = Vec3::new(-c, -0.5, 0.0);
        let corner = Vec3::new(0.0, -m / slant, 1.0 / slant);
        let sides = [
            Vec3::new(0.0, -m / slant, -1.0 / slant),
            Vec3::new(c, -0.5, 0.0),
        ];
        let apex = Point3::new(0.0, 0.0, 0.0);
        let of = |length: f64| {
            run_on_of(
                apex,
                &planes,
                [crease, corner],
                sides,
                [length, 10.0],
                1.0,
                1e-6,
            )
        };
        let h = (1.0 / (c * cos) - slant) / (2.0 * m);
        let run_on = of(4.0).unwrap();
        assert_eq!(run_on.left, 0);
        assert!(
            run_on.on_side_edge.distance(Point3::new(0.0, -m * h, -h)) < 1e-12,
            "{run_on:?}"
        );
        let x = run_on.crease_end;
        assert!(x.dot(planes.walls[0]).abs() < 1e-12, "{run_on:?}");
        assert!(x.dot(planes.end) > 0.0, "{run_on:?}");
        // the corner round's axis passes y = -1 / (cos 30 cos 2) at z = 0
        let axis = Point3::new(0.0, -1.0 / (c * cos), 0.0);
        assert!(((x - axis).cross(corner).length() - 1.0).abs() < 1e-12);
        assert!(((x - run_on.centre).length() - 1.0).abs() < 1e-12);
        assert!(run_on.reach > h);
        assert!(of(h).is_none());
    }

    /// Only this construction's refusals are noted in its words.
    #[test]
    fn only_this_mitres_steps_are_its_refusals() {
        let step = CornerStep::EndFaceMitreRailsRunOn;
        assert_eq!(refusal_of(&refused("blend::op", step)), Some(step));
        let other = unbuildable("blend::op", CornerStep::SweptNoTurn);
        assert_eq!(refusal_of(&other), None);
    }
}
