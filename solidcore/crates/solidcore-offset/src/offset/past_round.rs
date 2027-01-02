//! Not upstream (solidcraft#39444): a flat side moved in until it ends past a round beside it.
//!
//! A boss stands on a block with a round at its foot, and the block's side is moved in until its
//! plane passes the rail where the round runs out into the top. The side has to cut the round
//! there. The local operation only trims the side's own neighbours: it leaves the top's loops
//! crossing with the round standing over nothing, and refuses
//! ([`LoopCrossing::RoundPastEdge`], or [`LoopCrossing::Unmerged`] where the crossing is not told
//! as the round's).
//!
//! The moved body is then the body cut off at the side's new plane, where what goes is the move
//! alone: nothing of the body lies in front of the side as it was, and the piece cut off is one solid
//! ([`only_the_move`]), every face of it from the side, a face the side meets at a convex edge, or a
//! curved face tangent to one of those (the round). With a face of anything else
//! in it, such as the wall of the boss itself, which a move leaves standing over the side, the
//! refusal stands.

use crate::boolean::api_brep::{boolean_difference, boolean_intersection};
use crate::error::offset::{LoopCrossing, OffsetFailure};
use crate::error::{EntityRef, Result, SolidError};
use crate::geom::attribute::{ids, Attribute, Behavior};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::tol::USE_DEFAULT;
use crate::kernel::Kernel;
use crate::offset::offset_executive::consumed::{plane, Plane};
use crate::offset::offset_executive::patch_solid::inherit;
use crate::offset::thin_features::TANGENT_DEG;
use crate::primitive::primitive_creation::p1::PrimitiveCreation;
use crate::query::api_queries::brep_bounding_box;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p1::{faces, regions};
use crate::topology::brep::p2::is_manifold_solid;
use crate::topology::brep::p3::new_brep;
use crate::topology::edgeuse::{p1 as eu1, p2 as eu2};
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge, Brep, FaceId};

const OP: &str = "offset::past_round";

/// Whether `refusal`, the general move's, is that a moved face's new edge runs past something on
/// a face beside it, which may be a round.
#[must_use]
pub fn runs_past(refusal: &SolidError) -> bool {
    matches!(
        refusal.offset_failure(),
        Some(OffsetFailure::LoopsCross {
            crossing: LoopCrossing::RoundPastEdge | LoopCrossing::Unmerged,
            ..
        })
    )
}

/// The solid `b` with its flat face `moved` moved in by `distance`'s size, where its new edge runs
/// past a round beside it and the general move is refused for that ([`runs_past`],
/// [module](self)). `b` is only read. `None` where the refusal stands.
///
/// # Errors
///
/// A cancellation, or an unported step, of any call made; any other failure is `None`.
pub fn cut_past_rounds(
    k: &mut Kernel,
    b: &Brep,
    moved: &[FaceId],
    distance: f64,
) -> Result<Option<Brep>> {
    let &[side] = moved else {
        return Ok(None);
    };
    if !(distance.is_finite() && distance < 0.0) {
        return Ok(None);
    }
    match cut_off(k, b, side, distance) {
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(None),
        ok => ok,
    }
}

/// [`cut_past_rounds`], any failure of a step its own.
fn cut_off(k: &mut Kernel, b: &Brep, side: FaceId, distance: f64) -> Result<Option<Brep>> {
    let Some(was) = plane(b, side)? else {
        return Ok(None);
    };
    // the walk steps off the edges on the faces, so it reads a private copy
    let mut probe = b.clone_standing_for_self()?;
    let Some(allowed) = beside(k, &mut probe, side)? else {
        return Ok(None);
    };
    k.check_cancelled(OP)?;
    let front = beyond(k, b, side, was, 0.0)?;
    let ahead = boolean_intersection(k, b.clone_standing_for_self_keeping_definitions()?, front)?;
    if bounded(&ahead)? != 0 {
        return Ok(None);
    }
    k.check_cancelled(OP)?;
    let cutter = beyond(k, b, side, was, distance)?;
    let mut marked = b.clone_standing_for_self_keeping_definitions()?;
    let all = b.face_list().to_vec();
    for (i, &f) in all.iter().enumerate() {
        let Ok(index) = i64::try_from(i) else {
            return Ok(None);
        };
        marked.add_attribute(
            EntityRef::Face(f),
            Attribute::long(ids::FACE_ID, index, Behavior::Copy),
        )?;
    }
    let cut = cutter.clone_standing_for_self()?;
    let mut piece = boolean_intersection(k, marked, cut)?;
    piece.refresh_cached_topology();
    if !only_the_move(&piece, &all, side, &allowed)? {
        return Ok(None);
    }
    k.check_cancelled(OP)?;
    let mut left = boolean_difference(k, b.clone_standing_for_self_keeping_definitions()?, cutter)?;
    left.refresh_cached_topology();
    Ok(is_manifold_solid(&left)?.then_some(left))
}

/// The faces a move of `side` may cut: those it meets, and the curved faces tangent to one of
/// them. `None` where it does not meet each of them at one convex edge or more and at no other (a
/// round beside it moves with it, and past a concave edge the body goes on in front of it).
fn beside(k: &Kernel, b: &mut Brep, side: FaceId) -> Result<Option<Vec<FaceId>>> {
    let mut found: Vec<FaceId> = Vec::new();
    for e in face_edges(b, side)? {
        let Some((u, next)) = across(b, e, side)? else {
            return Ok(None);
        };
        if eu2::is_tangent_sector(k, b, u, TANGENT_DEG, false, true)?
            || !eu2::is_convex_radial_sector(k, b, u, 5, false, TANGENT_DEG)?
        {
            return Ok(None);
        }
        if !found.contains(&next) {
            found.push(next);
        }
    }
    for g in found.clone() {
        for e in face_edges(b, g)? {
            let Some((u, next)) = across(b, e, g)? else {
                continue;
            };
            let flat = match b.face(next)?.surface.as_ref() {
                Some(s) => matches!(s.kind(), SurfaceKind::Plane(_)),
                None => true,
            };
            if !flat
                && next != side
                && !found.contains(&next)
                && eu2::is_tangent_sector(k, b, u, TANGENT_DEG, false, true)?
            {
                found.push(next);
            }
        }
    }
    Ok(Some(found))
}

/// The use of edge `e` on face `f` that faces out of the material, and the face across it;
/// `None` for an edge of other than two faces.
fn across(
    b: &Brep,
    e: crate::topology::EdgeId,
    f: FaceId,
) -> Result<Option<(crate::topology::EdgeuseId, FaceId)>> {
    let pair = edge::faces(b, e, None)?;
    let next = match pair.as_slice() {
        [x, y] if *x == f => *y,
        [x, y] if *y == f => *x,
        _ => return Ok(None),
    };
    let outer = crate::topology::face::p2::outer_faceuse(b, f)?;
    for u in edge::edgeuses(b, e, None, None)? {
        if eu1::face(b, u)? == Some(f) && eu1::faceuse(b, u)? == outer {
            return Ok(Some((u, next)));
        }
    }
    Ok(None)
}

/// A box on the plane `was` of `side` moved by `distance`, on the side's outer side of it, that
/// holds all of `b` there. The side's attributes go to the box's face on the plane, which takes
/// its place.
fn beyond(k: &mut Kernel, b: &Brep, side: FaceId, was: Plane, distance: f64) -> Result<Brep> {
    let extent = brep_bounding_box(k, b, false)?;
    let size = (extent.max() - extent.min()).length() - distance;
    let middle = extent.min() + (extent.max() - extent.min()) * 0.5;
    let at = was.origin + was.normal * distance;
    let foot = middle - was.normal * was.normal.dot(middle - at);
    // (the side's own axes, so the cut runs along them exactly)
    let x = match b.face(side)?.surface.as_ref().map(Surface::kind) {
        Some(SurfaceKind::Plane(p)) => p.position().x_axis(),
        _ => return Err(SolidError::invalid_input(OP, "a side that is not flat")),
    };
    let y = was.normal.cross(x);
    let corner = Axis2Placement::from_stored(foot - x * size - y * size, x, y);
    let mut cutter = new_brep(k, USE_DEFAULT, USE_DEFAULT)?;
    cutter.set_tolerance(b.tolerance());
    PrimitiveCreation::new(cutter.infinite_region(), 0, true).create_box(
        k,
        &mut cutter,
        2.0 * size,
        2.0 * size,
        size,
        &corner,
    )?;
    cutter.refresh_cached_topology();
    for f in cutter.face_list().to_vec() {
        // (the one face of the box that faces back into the body)
        if plane(&cutter, f)?.is_some_and(|p| p.normal.dot(was.normal) < -0.5) {
            inherit(b, EntityRef::Face(side), &mut cutter, EntityRef::Face(f))?;
        }
    }
    Ok(cutter)
}

/// How many bounded regions `b` has: none where a cut left nothing.
fn bounded(b: &Brep) -> Result<usize> {
    let infinite = b.infinite_region();
    let all = regions(b, None)?;
    Ok(all.into_iter().filter(|&r| Some(r) != infinite).count())
}

/// Whether the piece cut off is of the move of `side` and no more ([module](self)): `all` are the
/// body's faces as they are numbered in the marks, `allowed` those the move may cut.
fn only_the_move(piece: &Brep, all: &[FaceId], side: FaceId, allowed: &[FaceId]) -> Result<bool> {
    if bounded(piece)? != 1 {
        return Ok(false);
    }
    let mut has_side = false;
    for f in faces(piece, None)? {
        for (_, a) in piece.entity_attributes(EntityRef::Face(f)) {
            if a.attribute_id() != ids::FACE_ID {
                continue;
            }
            let from = a
                .long_value()
                .and_then(|i| usize::try_from(i).ok())
                .and_then(|i| all.get(i));
            match from {
                Some(&g) if g == side => has_side = true,
                Some(g) if allowed.contains(g) => {}
                _ => return Ok(false),
            }
        }
    }
    Ok(has_side)
}
