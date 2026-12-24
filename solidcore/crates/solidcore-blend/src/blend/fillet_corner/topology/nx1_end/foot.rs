//! A tangent end on a procedural round. The earlier ball's contact curve is
//! both the boundary of the end face and the seam on the new round's support.
//! Continue the definition along the spine, retaining the whole section.
//!
//! Not upstream. No recursion.

use super::{constant_trim_coordinates, invalid, need};
use crate::blend::fillet_executive::NoRoomReason;
use crate::blend::fillet_geom::p2::corner_section_contact;
use crate::blend::fillet_solver::p1::FilletSolverOps;
use crate::curve::curve::Curve;
use crate::error::blend::BlendFailure;
use crate::error::{Result, SolidError};
use crate::kernel::Kernel;
use crate::math::{Vec3, EFF_ZERO};
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::nurbs::math::gamma;
use crate::query::curve_surface_gap::trim_same_parameter_gap_bound_within;
use crate::surface::extend::Continuity;
use crate::surface::side::BoxSide;
use crate::surface::surface::{p4::NoObject, Surface, SurfaceKind};
use crate::surface::surface_cache::p3::definition_bound;
use crate::topology::edge;
use crate::topology::edgeuse::p1 as eu;
use crate::topology::{Brep, EdgeId, EdgeuseId, FaceId, VertexId};

pub(super) struct Foot {
    pub(super) surface: Surface,
    pub(super) curve: Curve,
    pub(super) trim: Curve,
}

/// Size the search interval, not the finished edge. Project the contact chord
/// onto the outgoing tangent, then account for its turn over that distance
/// using the curvature vector dT/ds. The actual crossing must lie on the
/// continued foot and the cap must meet it within the edge tolerance.
fn reach(chord: Vec3, velocity: Vec3, acceleration: Vec3) -> Result<Option<f64>> {
    if velocity.length() <= EFF_ZERO {
        return Ok(None);
    }
    let tangent = velocity.unitize()?;
    let advance = chord.dot(tangent);
    if advance <= EFF_ZERO {
        return Ok(None);
    }
    let length_sq = chord.dot(chord);
    let curvature = (acceleration - tangent * tangent.dot(acceleration)) / velocity.dot(velocity);
    let last = (tangent + curvature * (length_sq / advance)).unitize()?;
    let projection = advance.min(chord.dot(last));
    Ok((projection > EFF_ZERO).then(|| length_sq / projection))
}

/// Follow a boundary of the band past its first or last section. A trim
/// across a section or through the interior is not a contact curve.
pub(super) fn continuation(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut dyn FilletSolverOps,
    face: FaceId,
    side: EdgeuseId,
    edge: EdgeId,
    vertex: VertexId,
    tol: f64,
) -> Result<Option<Foot>> {
    let surface = need(
        target.face(face)?.surface.as_ref(),
        "end face without surface",
    )?;
    let SurfaceKind::ProceduralBlend(round) = surface.kind() else {
        return Ok(None);
    };
    if round.order() != 1 {
        return Ok(None);
    }
    let Some(end_use) = edge::edgeuse_of_face(target, edge, Some(face))? else {
        return Ok(None);
    };
    let Some(uv) = eu::uv_trim_curve(target, end_use)?.0 else {
        return Ok(None);
    };
    let dom = surface.natural_uv_domain_with_nurb(k)?;
    let (_, _, swap) = round.definition_map();
    let (s, across, coord, param) = match (swap, constant_trim_coordinates(uv)?) {
        (false, (None, Some(t))) => (dom.u_interval(), dom.v_interval(), t, SurfParamType::V),
        (true, (Some(t), None)) => (dom.v_interval(), dom.u_interval(), t, SurfParamType::U),
        _ => return Ok(None),
    };
    // Reversing a trim can leave its constant coordinate a few ulps
    // inside the band. Use the actual boundary for the continued curve.
    let slack = EFF_ZERO * (across.max() - across.min());
    let Some(t) = [across.min(), across.max()]
        .into_iter()
        .find(|&bound| (bound - coord).abs() <= slack)
    else {
        return Ok(None);
    };
    let mut at = dom;
    if swap {
        at.min.x = t;
        at.max.x = t;
    } else {
        at.min.y = t;
        at.max.y = t;
    }
    let foot = round.definition_parameters(at.min).y;
    if foot != 0.0 && foot != 1.0 {
        return Ok(None);
    }
    // The rail solve is seeded with the old edge parameter. Require the same
    // parameter along the boundary. The trim is affine, so both ends suffice.
    let iv = edge::interval(target, edge)?;
    let low = edge::start_vertex(target, edge)? == Some(vertex);
    let close = |x: f64, y: f64| (x - y).abs() <= EFF_ZERO * (1.0 + x.abs().max(y.abs()));
    for p in [iv.min(), iv.max()] {
        let q = uv.evaluate_point(k, p)?;
        if !close(if swap { q.y } else { q.x }, p) {
            return Ok(None);
        }
    }
    let end = if low { iv.min() } else { iv.max() };
    if !close(end, if low { s.min() } else { s.max() }) {
        return Ok(None);
    }
    let out = match (swap, low) {
        (true, true) => BoxSide::VMin,
        (true, false) => BoxSide::VMax,
        (false, true) => BoxSide::UMin,
        (false, false) => BoxSide::UMax,
    };
    let support = need(eu::face(target, side)?, "side without face")?;
    let rail = solver
        .solver()
        .find_index_of_rail_on_face(target, Some(support))?;
    let Some(contact) = corner_section_contact(k, solver, target, Some(vertex), rail)? else {
        return Ok(None);
    };
    let chord = contact.point - target.vertex(vertex)?.point;
    let curve = need(edge::curve(target, edge)?, "side edge without curve")?;
    let jet = curve.evaluate(k, end, 2, low, true)?;
    let &[_, velocity, acceleration, ..] = jet.as_slice() else {
        return Err(invalid("side edge without derivatives"));
    };
    let Some(distance) = reach(chord, if low { -velocity } else { velocity }, acceleration)? else {
        return Ok(None);
    };
    // Measure at the foot. The centre of a changing section need not move
    // as far as either of its endpoints.
    let surface = need(
        target.face(face)?.surface.as_ref(),
        "end face without surface",
    )?;
    let Some(ext) =
        surface.extended_by_distance_at(k, &dom, &at, out, Continuity::Natural, distance + tol)?
    else {
        return Ok(None);
    };
    let surface = ext.surface;
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let iso = surface.create_iso_parametric_curve(k, param, t, tol, Some(&domain), false)?;
    let base = need(
        target.face(support)?.surface.as_ref(),
        "side without surface",
    )?;
    let interval = iso.curve.natural_interval();
    let budget = tol.min(edge::tolerance(target, edge)?);
    let drop = base.drop_curve::<NoObject>(
        k,
        &base.natural_uv_domain_with_nurb(k)?,
        &iso.curve,
        &interval,
        budget / 2.0,
        false,
        None,
        true,
    )?;
    // A single UV chart must cover the continuation. Bound its image against
    // the very same curve the cap uses, including the new span past the vertex.
    let outside = || {
        SolidError::blend(
            super::OP,
            BlendFailure::NoRoom(NoRoomReason::RailLeavesFace),
        )
    };
    let [trim] = drop.uv_curves.as_slice() else {
        return Err(outside());
    };
    let range = if low {
        [interval.min(), end]
    } else {
        [end, interval.max()]
    };
    let gap = trim_same_parameter_gap_bound_within(
        k,
        base,
        &iso.curve,
        trim,
        range,
        0.0,
        [budget, budget],
        None,
    )?;
    // The iso comes from the extended net. Charge its certified distance
    // to the round's definition and the rounding of the two additions.
    let bound = definition_bound(&surface);
    if !gap.is_some_and(|gap| (gap + iso.max_gap_3d + bound) * (1.0 + gamma(2)) <= budget) {
        return Err(outside());
    }
    Ok(Some(Foot {
        surface,
        curve: iso.curve,
        trim: trim.clone(),
    }))
}
