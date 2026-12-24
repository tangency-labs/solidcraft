//! A tangent end on an earlier round. The earlier ball's contact curve is
//! both the boundary of the end face and the seam on the new round's support.
//! A procedural round is continued by its definition along the spine, retaining
//! the whole section ([`continuation`]). Any other end face keeps its own
//! extension, and the seam's edge runs on as its own curve ([`seam_run_on`]).
//!
//! Not upstream. No recursion.

use super::{constant_trim_coordinates, invalid, need};
use crate::blend::fillet_executive::NoRoomReason;
use crate::blend::fillet_geom::p2::corner_section_contact;
use crate::blend::fillet_geom::p5::b_spline_part;
use crate::blend::fillet_solver::p1::FilletSolverOps;
use crate::blend::tangent_seam;
use crate::curve::curve::Curve;
use crate::error::blend::BlendFailure;
use crate::error::{Result, SolidError};
use crate::geom::geom_utility::p2::ContinuityType;
use crate::kernel::Kernel;
use crate::math::{Vec3, EFF_ZERO};
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::nurbs::crv_adv::p1::CurveEnd;
use crate::nurbs::math::gamma;
use crate::query::curve_surface_gap::trim_same_parameter_gap_bound_within;
use crate::surface::extend::Continuity;
use crate::surface::side::BoxSide;
use crate::surface::surface::{p4::NoObject, Surface, SurfaceKind};
use crate::surface::surface_cache::p3::definition_bound;
use crate::topology::edge;
use crate::topology::edgeuse::p1 as eu;
use crate::topology::edgeuse::p3::get_or_create_uv_trim_curve;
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

/// How far the seam `edge` must run on past `vertex` to reach the new ball's contact with
/// `support` in the section there ([`reach`]): `None` where that contact lies back beside
/// the seam, so that the rail meets the seam within its trim.
#[allow(clippy::too_many_arguments)] // the corner's state, read in place
fn distance_past(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut dyn FilletSolverOps,
    support: FaceId,
    edge: EdgeId,
    vertex: VertexId,
    low: bool,
    end: f64,
) -> Result<Option<f64>> {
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
    reach(chord, if low { -velocity } else { velocity }, acceleration)
}

/// How many times as far as asked a seam is run on ([`run_past`]). The rail's solve looks for
/// the crossing within the run only, so a run that ends just before it finds none. The kernel
/// stops at a length within 3 % of the one asked for, on either side, and [`reach`] is an
/// estimate: over 885 shapes of ball, slot and round the crossing lay at up to 1.4 times it, on
/// wide slots cut far below the ball's middle. The cap's edge ends at the crossing, so a longer
/// run changes nothing in the solid.
const RUN_ON: f64 = 1.5;

/// `seam` run on past its end `at` by its own definition, by `distance` or more. `None` for a
/// curve without a B-spline form.
///
/// # Errors
/// Those of the extension.
fn run_past(seam: &Curve, at: CurveEnd, distance: f64) -> Result<Option<Curve>> {
    let Some(net) = b_spline_part(seam) else {
        return Ok(None);
    };
    let longer =
        net.create_extended_curve_by_distance(distance * RUN_ON, at, ContinuityType::CInfinity)?;
    Ok(longer.map(Curve::from))
}

/// The trim of the continued seam `curve` on the rail's surface `base` and how far the two
/// may lie apart, at the same parameter, over the span past the vertex (at `end`). A single
/// UV chart must cover the continuation. `None` where none does, or no gap within `budget`
/// is proved.
fn certified_trim(
    k: &Kernel,
    base: &Surface,
    curve: &Curve,
    low: bool,
    end: f64,
    budget: f64,
) -> Result<Option<(Curve, f64)>> {
    let interval = curve.natural_interval();
    let drop = base.drop_curve::<NoObject>(
        k,
        &base.natural_uv_domain_with_nurb(k)?,
        curve,
        &interval,
        budget / 2.0,
        false,
        None,
        true,
    )?;
    let [trim] = drop.uv_curves.as_slice() else {
        return Ok(None);
    };
    let range = if low {
        [interval.min(), end]
    } else {
        [end, interval.max()]
    };
    let gap = trim_same_parameter_gap_bound_within(
        k,
        base,
        curve,
        trim,
        range,
        0.0,
        [budget, budget],
        None,
    )?;
    Ok(gap.map(|gap| (trim.clone(), gap)))
}

/// The tangent seam `edge` run on past `vertex` as its own curve, and its trim on the face
/// of `side`, the new round's support. The rail ends on the seam past the vertex, so its
/// solve needs the seam there, and the cap's edge is that same run. For an end face
/// [`continuation`] does not take: the round of a slot's rim on a ball is kept as an exact
/// surface, and its contact curve, a circle, runs on as that circle (#19788). `None` where
/// the solve runs the seam on itself (a straight trim, or an iso-curve of the end face:
/// [`tangent_seam::continuation`]), where the rail meets the seam within its trim, and where
/// the run is not proved to lie on the support to the seam's tolerance.
///
/// Pinned by `the_floor_ring_of_a_slotted_ball_rounds_after_its_rims` (solidcore-ops,
/// `tests/blend.rs`): without it the ring's round is refused at every radius past 0.018 mm.
///
/// # Errors
/// Those of the topology, the section at the vertex, the extension and the proof.
#[allow(clippy::too_many_arguments)] // the corner's state, read in place
pub(super) fn seam_run_on(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut dyn FilletSolverOps,
    side: EdgeuseId,
    edge: EdgeId,
    vertex: VertexId,
    tol: f64,
    tangency: f64,
) -> Result<Option<(Curve, Curve)>> {
    let support = need(eu::face(target, side)?, "side without face")?;
    get_or_create_uv_trim_curve(k, target, side, false, false, true)?.status?;
    let Some(uv) = eu::uv_trim_curve(target, side)?.0 else {
        return Ok(None);
    };
    if uv.is_linear(k, EFF_ZERO, false)?.linear {
        return Ok(None);
    }
    let base = need(
        target.face(support)?.surface.as_ref(),
        "side without surface",
    )?;
    if tangent_seam::continuation(k, target, side, base, tangency)?.is_some() {
        return Ok(None);
    }
    let mut trimmed = edge::interval(target, edge)?;
    let low = edge::start_vertex(target, edge)? == Some(vertex);
    let end = if low { trimmed.min() } else { trimmed.max() };
    let Some(distance) = distance_past(k, target, solver, support, edge, vertex, low, end)? else {
        return Ok(None);
    };
    let mut seam = need(edge::curve(target, edge)?, "side edge without curve")?.clone();
    seam.trim(k, &mut trimmed, TrimMode::Notify)?;
    let at = if low { CurveEnd::Start } else { CurveEnd::End };
    let Some(curve) = run_past(&seam, at, distance + tol)? else {
        return Ok(None);
    };
    let base = need(
        target.face(support)?.surface.as_ref(),
        "side without surface",
    )?;
    let budget = tol.min(edge::tolerance(target, edge)?);
    Ok(certified_trim(k, base, &curve, low, end, budget)?
        .filter(|&(_, gap)| gap <= budget)
        .map(|(trim, _)| (curve, trim)))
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
    let Some(distance) = distance_past(k, target, solver, support, edge, vertex, low, end)? else {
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
    let budget = tol.min(edge::tolerance(target, edge)?);
    // Bound the trim's image against the very same curve the cap uses,
    // including the new span past the vertex.
    let outside = || {
        SolidError::blend(
            super::OP,
            BlendFailure::NoRoom(NoRoomReason::RailLeavesFace),
        )
    };
    let Some((trim, gap)) = certified_trim(k, base, &iso.curve, low, end, budget)? else {
        return Err(outside());
    };
    // The iso comes from the extended net. Charge its certified distance
    // to the round's definition and the rounding of the two additions.
    let bound = definition_bound(&surface);
    let within = (gap + iso.max_gap_3d + bound) * (1.0 + gamma(2)) <= budget;
    if !within {
        return Err(outside());
    }
    Ok(Some(Foot {
        surface,
        curve: iso.curve,
        trim,
    }))
}

#[cfg(test)]
mod tests {
    use super::run_past;
    use crate::curve::curve::Curve;
    use crate::kernel::Kernel;
    use crate::math::{det, Point3};
    use crate::nurbs::crv_adv::p1::CurveEnd;
    use crate::primitive::api_curves::create_arc;

    /// The rail's solve looks for its crossing within the run only, so the run must reach the
    /// distance asked for, however long the arc's last span is (#19788). The kernel's own
    /// extension stops within 3 % of that distance, on either side, and on a slotted ball the
    /// crossing lies only 0.04 to 1 % before the distance [`super::reach`] gives: without
    /// [`super::RUN_ON`] an arc of 24 to 48 degrees ends before it. The run must also stay on
    /// the arc's circle and keep the old span's parameters, since the rail's solve starts from
    /// the edge's own parameter at the vertex.
    #[test]
    fn a_seam_runs_on_at_least_as_far_as_asked() {
        let k = Kernel::default();
        let radius = 46.0;
        for degrees in [16.0, 24.0, 32.0, 40.0, 48.0, 60.0, 90.0, 123.0] {
            let arc = Curve::from(create_arc(Point3::ZERO, radius, 0.0, degrees).unwrap());
            let old = arc.natural_interval();
            for distance in [0.3, 1.3, 4.0, 9.2] {
                for at in [CurveEnd::Start, CurveEnd::End] {
                    let run = run_past(&arc, at, distance).unwrap().unwrap();
                    let new = run.natural_interval();
                    let (vertex, end) = match at {
                        CurveEnd::Start => (old.min(), new.min()),
                        CurveEnd::End => (old.max(), new.max()),
                    };
                    for t in [old.min(), old.evaluate(0.3), old.max()] {
                        let moved = run
                            .evaluate_point(&k, t)
                            .unwrap()
                            .distance(arc.evaluate_point(&k, t).unwrap());
                        assert!(moved <= 1.0e-9, "{degrees} deg, {at:?}: {t} moved {moved}");
                    }
                    let last = run.evaluate_point(&k, end).unwrap();
                    let off = (last.distance(Point3::ZERO) - radius).abs();
                    assert!(
                        off <= 1.0e-9,
                        "{degrees} deg, {at:?}: off the circle by {off}"
                    );
                    let chord = last.distance(run.evaluate_point(&k, vertex).unwrap());
                    let length = 2.0 * radius * det::asin(chord / (2.0 * radius));
                    assert!(
                        length >= distance,
                        "{degrees} deg, {at:?}: ran on {length}, asked for {distance}"
                    );
                }
            }
        }
    }
}
