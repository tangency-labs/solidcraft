//! A live fillet solver's trace reach: how far its base surfaces' domains are extended
//! across the filleted edge, so that the trace reaches as far as its rails can lie.
//!
//! Upstream: not in SMLib at the pinned commit. SolidCraft's fork (tangency-labs/smlib,
//! rev `68fb9162`) adds the static `sm_ExtendTraceToItsRails` (`SmFilletExecutive.cpp`)
//! in commit `a9277fd` (WR-609) and calls it for every solver before the corners'
//! vertices in commit `6e77631` (WR-610). It runs only with the opt-in
//! `Kernel::fixes.fillet_trace_reaches_rails`.
//!
//! | Rust | Upstream (fork) |
//! |------|-----------------|
//! | `extend_trace_to_its_rails` (crate) | `sm_ExtendTraceToItsRails` |
//!
//! Deviations: the variable-radius cast (`SM_CAST_PTR(SmVariableRadiusFS, pFS)`) is a
//! match on the session's concrete solver. A failed law evaluation in
//! `SmVariableRadiusFS::GetFilletRadius` is returned as its error, where the fork's `SER`
//! inside that `double` function yields its status code (1001, 1007) as the radius
//! (#21908); a station where the law's continuation gives no usable radius
//! (`RoundRefusal::LawRadiusUnusable`, solidcore's, #2706) sets no reach.
//! A failed `GetOrCreateUVTrimCurve` skips that surface's across test, as the fork
//! does, but an `Unported` one propagates. The reach along the edge (`along_edge_reach`,
//! `reflex_end_reach`) is not the fork's. There is no recursion and no unbounded loop (7 and 65
//! fixed samples, the 65 at most 33 times).

use crate::blend::fillet_executive::session::SolverObject;
use crate::blend::fillet_solver::p1::test_manifold_tangent_rollover;
use crate::blend::fillet_solver::p5::{edge_bounds_material, is_concave_edge};
use crate::blend::fillet_standard_solver::p1::VariableRadiusFs;
use crate::blend::round_room::RoundRefusal;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::blend::BlendFailure;
use crate::error::{EntityRef, Failure, Result, SolidError, SM_ERR_NULL_POINTER};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::tol::ANG_TOL_RAD;
use crate::geom::vector2d::Point2;
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{Point3, Vec3, EFF_ZERO_RAD, EFF_ZERO_SQRT, PI};
use crate::nurbs::knots::Side;
use crate::nurbs::math::{gamma, NOW};
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;
use crate::topology::brep::trim_extend::is_straight;
use crate::topology::edgeuse::p1 as eu;
use crate::topology::edgeuse::p3::{
    evaluate_binormal, get_or_create_uv_trim_curve, BinormalOptions,
};
use crate::topology::{edge, vertex, Brep, EdgeId, EdgeuseId, FaceId, VertexId};

const OP: &str = "blend::fillet_executive::session::trace_reach::extend_trace_to_its_rails";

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

/// Unit tangent of `edge_id` leaving `vertex_id`, or `None` when `edge_id` is not
/// incident on `vertex_id` or its end tangent cannot be evaluated or unitized.
fn leaving_tangent(
    k: &Kernel,
    target: &Brep,
    edge_id: EdgeId,
    vertex_id: VertexId,
) -> Result<Option<Vec3>> {
    let (start_v, end_v) = edge::start_end_vertices(target, edge_id)?;
    let at_start = if start_v == Some(vertex_id) {
        true
    } else if end_v == Some(vertex_id) {
        false
    } else {
        return Ok(None);
    };
    let raw = match edge::end_tangent(k, target, edge_id, at_start) {
        Ok(t) => t,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    let dir = if at_start { raw } else { -raw };
    match dir.unitize() {
        Ok(unit) => Ok(Some(unit)),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// A line or a B-spline with its whole control polygon on a line to roundoff.
fn straight_side(curve: &Curve, chord: f64) -> bool {
    match curve.kind() {
        CurveKind::Line(_) => true,
        CurveKind::BSpline(spline) if chord.is_finite() && chord > 0.0 => {
            // Positive rational weights keep the entire curve in the control hull.
            let Ok(points) = spline.control_points() else {
                return false;
            };
            if !points
                .iter()
                .all(|p| p.w == NOW || (p.w.is_finite() && p.w > 0.0))
            {
                return false;
            }
            // The hull check uses differences from its first point. Allow roundoff
            // at the side's scale for the difference, unit vector, projection and norm.
            matches!(is_straight(curve, gamma(32) * chord), Ok(true))
        }
        _ => false,
    }
}

/// Cosine threshold for an edge that carries another on smoothly past their vertex (~0.8 deg).
const SEAM_COS: f64 = 1.0 - 1.0e-4;

/// Smooth continuation of `cur_edge` past `far_v` across a seam vertex: an unvisited open
/// edge incident on `far_v` between the same two faces whose tangent continues `cur_edge`
/// smoothly. Returns `None` when none or more than one matches.
fn seam_continuation(
    k: &Kernel,
    target: &Brep,
    cur_edge: EdgeId,
    far_v: VertexId,
    visited: &[Option<EdgeId>],
) -> Result<Option<EdgeId>> {
    let cur_faces = edge::faces(target, cur_edge, None)?;
    if cur_faces.len() != 2 {
        return Ok(None);
    }
    let Some(t_back) = leaving_tangent(k, target, cur_edge, far_v)? else {
        return Ok(None);
    };
    let mut found = None;
    for cand in vertex::edges(target, far_v, None)? {
        if cand == cur_edge || visited.contains(&Some(cand)) || edge::is_closed(target, cand)? {
            continue;
        }
        let cand_faces = edge::faces(target, cand, None)?;
        if cand_faces.len() != 2
            || !cand_faces.iter().all(|f| cur_faces.contains(f))
            || !cur_faces.iter().all(|f| cand_faces.contains(f))
        {
            continue;
        }
        let Some(t_next) = leaving_tangent(k, target, cand, far_v)? else {
            continue;
        };
        if (-t_back).dot(t_next) >= SEAM_COS {
            if found.is_some() {
                return Ok(None);
            }
            found = Some(cand);
        }
    }
    Ok(found)
}

/// How far backward along `-t_fil` from `v` a curved side edge (and any smooth seam
/// continuations of it between the same two faces) reaches before its transverse distance
/// from the blended edge's tangent line exceeds `d_rail` or turns back after its first peak.
fn curved_side_back_reach(
    k: &Kernel,
    target: &Brep,
    v: VertexId,
    t_fil: Vec3,
    side: EdgeId,
    d_rail: f64,
) -> Result<f64> {
    const SAMPLES: u32 = 64;
    const MAX_HOPS: usize = 8;
    let v_pt = vertex::point(target, v)?;
    let mut cur_edge = side;
    let mut cur_v = v;
    let mut visited = [None; MAX_HOPS];
    let mut best_back = 0.0_f64;
    let mut prev_perp = 0.0_f64;
    let mut prev_back = 0.0_f64;
    let mut peak_perp = 0.0_f64;

    for hop in 0..MAX_HOPS {
        if let Some(slot) = visited.get_mut(hop) {
            *slot = Some(cur_edge);
        }
        let Some(side_curve) = edge::curve(target, cur_edge)? else {
            break;
        };
        let (Some(a), Some(b)) = edge::start_end_vertices(target, cur_edge)? else {
            break;
        };
        let (from_start, far_v) = if a == cur_v {
            (true, b)
        } else if b == cur_v {
            (false, a)
        } else {
            break;
        };
        let ivl = edge::interval(target, cur_edge)?;
        let mut stopped = false;
        for i in 1..=SAMPLES {
            k.check_cancelled(OP)?;
            let u = f64::from(i) / f64::from(SAMPLES);
            let t = if from_start {
                ivl.evaluate(u)
            } else {
                ivl.evaluate(1.0 - u)
            };
            let p = side_curve.evaluate_point(k, t)?;
            let delta = p - v_pt;
            let back = delta.dot(-t_fil);
            let perp = (delta + t_fil * back).length();
            if !back.is_finite() || !perp.is_finite() {
                stopped = true;
                break;
            }
            if perp > d_rail {
                let denom = perp - prev_perp;
                let cross_back = if denom > 0.0 {
                    prev_back + (d_rail - prev_perp) / denom * (back - prev_back)
                } else {
                    back
                };
                if cross_back > 0.0 && cross_back.is_finite() {
                    best_back = smos_max(best_back, cross_back);
                }
                stopped = true;
                break;
            }
            if perp >= peak_perp {
                peak_perp = perp;
                if back > 0.0 && back.is_finite() {
                    best_back = smos_max(best_back, back);
                }
            } else if peak_perp > 0.0 {
                stopped = true;
                break;
            }
            prev_perp = perp;
            prev_back = back;
        }
        if stopped {
            break;
        }
        let Some(next) = seam_continuation(k, target, cur_edge, far_v, &visited)? else {
            break;
        };
        cur_edge = next;
        cur_v = far_v;
    }
    Ok(best_back)
}

/// How far past an end vertex a rail can project along `edge_id` when a straight
/// side edge of one of `edge_id`'s faces leaves that vertex obliquely backward
/// (past the end of `edge_id` at an obtuse interior corner). Returns `0.0` when
/// neither end has such a side edge, or when the filleted edge is closed.
fn oblique_end_reach(
    k: &Kernel,
    target: &Brep,
    edge_id: EdgeId,
    edge_faces: [Option<FaceId>; 2],
    d_rail: f64,
    radius: f64,
) -> Result<f64> {
    // Side edges collinear with the reversed filleted-edge tangent (within `EFF_ZERO_RAD`,
    // 1e-4 deg) are tangent continuations handled by smooth/tangent propagation rather than
    // oblique corner intersections; cap `cot(theta)` for near-collinear numerical jitter so
    // the projection stays finite and bounded (exact down to ~0.057 deg).
    const MIN_SLOPE_SIN: f64 = 1.0e-3;
    if edge::is_closed(target, edge_id)? {
        return Ok(0.0);
    }
    let (Some(start_v), Some(end_v)) = edge::start_end_vertices(target, edge_id)? else {
        return Ok(0.0);
    };
    if start_v == end_v {
        return Ok(0.0);
    }
    let [face0, face1] = edge_faces;
    let mut max_along = 0.0_f64;
    for v in [start_v, end_v] {
        let Some(t_fil) = leaving_tangent(k, target, edge_id, v)? else {
            continue;
        };
        for side in vertex::edges(target, v, None)? {
            k.check_cancelled(OP)?;
            if side == edge_id || edge::is_closed(target, side)? {
                continue;
            }
            let shares_face = edge::is_connected_to_face(target, side, face0)?
                || edge::is_connected_to_face(target, side, face1)?;
            if !shares_face {
                continue;
            }
            let Some(t_side) = leaving_tangent(k, target, side, v)? else {
                continue;
            };
            let cos_back = t_side.dot(-t_fil);
            let sin_theta = t_side.cross(t_fil).length();
            if cos_back > 0.0 && sin_theta > EFF_ZERO_RAD {
                // The cotangent gives the run along a straight side. Curved sides
                // can turn away from their tangent, so their trims are intersected
                // as curves in the rail solve.
                let Some(side_curve) = edge::curve(target, side)? else {
                    continue;
                };
                let (Some(a), Some(b)) = edge::start_end_vertices(target, side)? else {
                    continue;
                };
                let chord = vertex::point(target, a)?.distance(vertex::point(target, b)?);
                if !straight_side(side_curve, chord) {
                    continue;
                }
                let proj = d_rail * (cos_back / smos_max(sin_theta, MIN_SLOPE_SIN));
                if proj.is_finite() {
                    max_along = smos_max(max_along, proj);
                }
            }
        }
    }
    Ok(if max_along > 0.0 {
        2.0 * max_along + radius
    } else {
        0.0
    })
}

/// How far past an end vertex a rail runs before it meets the face its blend ends on, where a
/// face of `edge_id` turns there by more than half a turn, as it does round the tip of a narrow
/// notch. That end face stands on the other side of the notch. Carried on past the vertex, it
/// leaves the edge's line at the notch's angle, so a rail `d_rail` beside the edge meets it only
/// `d_rail` times that angle's cotangent on. `0.0` where neither end is such a corner, or when
/// the filleted edge is closed.
fn reflex_end_reach(
    k: &Kernel,
    target: &mut Brep,
    edge_id: EdgeId,
    edgeuses: [Option<EdgeuseId>; 2],
    d_rail: f64,
) -> Result<f64> {
    // Past this the two sides of the notch are as good as one line (0.06 degrees), and no end
    // face is met at any length a blend has.
    const LEAST_SIN: f64 = 1.0e-3;
    let (Some(start_v), Some(end_v)) = edge::start_end_vertices(target, edge_id)? else {
        return Ok(0.0);
    };
    if start_v == end_v {
        return Ok(0.0);
    }
    let interval = edge::interval(target, edge_id)?;
    let mut past = 0.0_f64;
    for (v, t) in [(start_v, interval.min()), (end_v, interval.max())] {
        let Some(t_fil) = leaving_tangent(k, target, edge_id, v)? else {
            continue;
        };
        for eu_id in edgeuses.into_iter().flatten() {
            k.check_cancelled(OP)?;
            let Some(face) = eu::face(target, eu_id)? else {
                continue;
            };
            let options = BinormalOptions::default();
            let into = match evaluate_binormal(k, target, eu_id, t, true, &options)
                .and_then(|at| at.binormal.unitize())
            {
                Ok(into) => into,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(_) => continue,
            };
            for side in vertex::edges(target, v, Some(face))? {
                if side == edge_id || edge::is_closed(target, side)? {
                    continue;
                }
                let Some(t_side) = leaving_tangent(k, target, side, v)? else {
                    continue;
                };
                // The side leaves beside the blended edge, but on the side the face is not.
                let (beside, away) = (t_side.dot(t_fil), -t_side.dot(into));
                if beside > 0.0 && away > LEAST_SIN {
                    past = smos_max(past, d_rail * beside / away);
                }
            }
        }
    }
    Ok(past)
}

/// How far past an end vertex a rail can project along a straight concave `edge_id` when a
/// sharp curved side edge of one of its faces (e.g. a circular bore or barrel rim) bends
/// backward past the end within `d_rail` of the blended edge's line. Returns `0.0` for
/// convex, curved, or closed filleted edges, and skips smooth tangent side edges and sides that
/// carry the blended edge on smoothly past the end (solidcraft#38100). `0.0` too where the
/// kernel runs no round on to a rim ([`Kernel::with_rim_reach`]).
fn curved_concave_end_reach(
    k: &Kernel,
    target: &mut Brep,
    edge_id: EdgeId,
    fil_curve: &Curve,
    edge_faces: [Option<FaceId>; 2],
    d_rail: f64,
    radius: f64,
) -> Result<f64> {
    if !k.runs_on_to_rims() || edge::is_closed(target, edge_id)? {
        return Ok(0.0);
    }
    let (Some(start_v), Some(end_v)) = edge::start_end_vertices(target, edge_id)? else {
        return Ok(0.0);
    };
    if start_v == end_v {
        return Ok(0.0);
    }
    let fil_chord = vertex::point(target, start_v)?.distance(vertex::point(target, end_v)?);
    if !straight_side(fil_curve, fil_chord)
        || !edge_bounds_material(target, edge_id)?
        || !is_concave_edge(k, target, edge_id)?
    {
        return Ok(0.0);
    }
    let [face0, face1] = edge_faces;
    let mut max_along = 0.0_f64;
    for v in [start_v, end_v] {
        let Some(t_fil) = leaving_tangent(k, target, edge_id, v)? else {
            continue;
        };
        for side in vertex::edges(target, v, None)? {
            k.check_cancelled(OP)?;
            if side == edge_id || edge::is_closed(target, side)? {
                continue;
            }
            let shares_face = edge::is_connected_to_face(target, side, face0)?
                || edge::is_connected_to_face(target, side, face1)?;
            if !shares_face {
                continue;
            }
            let Some(side_curve) = edge::curve(target, side)? else {
                continue;
            };
            let (Some(a), Some(b)) = edge::start_end_vertices(target, side)? else {
                continue;
            };
            let chord = vertex::point(target, a)?.distance(vertex::point(target, b)?);
            if straight_side(side_curve, chord) {
                continue;
            }
            // A side that carries the blended edge on smoothly (the arc of a slot's foot after
            // its straight edge) is no rim the round ends on: the round stops where it starts.
            if leaving_tangent(k, target, side, v)?.is_some_and(|t| (-t_fil).dot(t) >= SEAM_COS) {
                continue;
            }
            let sharp_side = match test_manifold_tangent_rollover(k, target, side, ANG_TOL_RAD) {
                Ok((tangent, _)) => !tangent,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(_) => false,
            };
            if sharp_side {
                let back = curved_side_back_reach(k, target, v, t_fil, side, d_rail)?;
                if back > 0.0 {
                    max_along = smos_max(max_along, back);
                }
            }
        }
    }
    Ok(if max_along > 0.0 {
        k.note_rim_reach();
        2.0 * max_along + radius
    } else {
        0.0
    })
}

/// The largest radius (by size) of the law of `vr` over `stretch` of the edge's parameter (65
/// samples), and at least `radius`. A station past the law's ends where its continuation gives
/// no usable radius (#2706) is left out: the trace does not run there.
///
/// # Errors
///
/// A failed law evaluation is its error, not its status number as a radius (#21908).
fn largest_law_radius(vr: &mut VariableRadiusFs, stretch: &Extent1d, radius: f64) -> Result<f64> {
    let law_ivl = vr.fillet_law_interval();
    let mut largest = radius;
    for i in 0..=64 {
        let t = stretch.evaluate(f64::from(i) / 64.0);
        // SmVariableRadiusFS::GetFilletRadius
        let r = match vr.law.evaluate(t, &law_ivl, vr.law_orientation) {
            Ok(values) => values.first().copied().unwrap_or(0.0),
            Err(SolidError::RoundRefused {
                refusal: RoundRefusal::LawRadiusUnusable { .. },
                ..
            }) => continue,
            Err(e) => return Err(e),
        };
        // (a chamfer's other offset, where that follows its own law)
        let ([w0, w1], _) = vr.offset_weights(t)?;
        largest = smos_max(largest, r.abs() * smos_max(w0.abs(), w1.abs()));
    }
    Ok(largest)
}

/// How far past the edge's ends the trace has to reach along the edge so that its rails meet the
/// side edges that lean or bend back there ([`oblique_end_reach`], [`curved_concave_end_reach`]) or
/// the other side of a notch ([`reflex_end_reach`]).
///
/// How far back a side comes depends on how far off the edge the rail runs, so on the radius.
/// For a round of one radius that is `whole`. A variable round's law runs on past the ends, and
/// over the whole run-on (2.5 edge lengths) a spline's radius can grow to hundreds of times what
/// it is at the edge; a rail meets the side long before that, and a reach taken from it carries
/// the trace into stations where no round is (tangency-labs/solidcraft#38190). So the radius is
/// the law's largest over the edge and only as far past its ends as the sides come back at that
/// radius: the stretch is grown from the edge alone until it holds the reach it asks for. A law
/// with no such stretch keeps `whole`, the largest radius over the whole run-on.
///
/// `middle` is the radius the solver's offsets have, `half_tan` the tangent of half the faces'
/// angle, `length` the distance between the edge's ends and `run_on` how far past them, in the
/// edge's parameter, the trace can run at all. The trace runs `default_run` past the ends by
/// itself; only a notch's other side farther on than that counts ([`reflex_end_reach`]).
///
/// # Errors
///
/// Those of the law's evaluation and of the two reaches.
#[allow(clippy::too_many_arguments)] // the caller's state, read in place
fn along_edge_reach(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    edge_id: EdgeId,
    curve: &Curve,
    edgeuses: [Option<EdgeuseId>; 2],
    edge_faces: [Option<FaceId>; 2],
    half_tan: f64,
    middle: f64,
    whole: f64,
    length: f64,
    run_on: f64,
    default_run: f64,
) -> Result<f64> {
    // Each step grows the stretch by a quarter more than it lacks, so a law that has one is
    // through in a few; one that is not by then takes the whole run-on's radius.
    const STEPS: usize = 32;
    const GROWTH: f64 = 1.25;
    // the reach the sides ask for, and how far on the other side of a notch is met
    let mut reaches_for = |radius: f64| -> Result<(f64, f64)> {
        let d_rail = radius / half_tan;
        let sides = smos_max(
            oblique_end_reach(k, target, edge_id, edge_faces, d_rail, radius)?,
            curved_concave_end_reach(k, target, edge_id, curve, edge_faces, d_rail, radius)?,
        );
        let past_notch = reflex_end_reach(k, target, edge_id, edgeuses, d_rail)?;
        Ok((sides, past_notch))
    };
    // A notch's end face may lie farther on than the default extension takes the trace along a
    // short edge (#25071). One it does reach leaves the trace as it is.
    let with_notch = |sides: f64, past_notch: f64, radius: f64| {
        if past_notch > default_run {
            smos_max(sides, 2.0 * past_notch + radius)
        } else {
            sides
        }
    };
    if let SolverObject::VariableRadius(vr) = solver {
        let law_ivl = vr.fillet_law_interval();
        let mut past = 0.0;
        for _ in 0..STEPS {
            k.check_cancelled(OP)?;
            let stretch = Extent1d::from_min_max(law_ivl.min() - past, law_ivl.max() + past);
            let radius = largest_law_radius(vr, &stretch, middle)?;
            let grows_on = radius < whole;
            if !grows_on {
                break;
            }
            let (sides, past_notch) = reaches_for(radius)?;
            // the sides' reaches are twice what the side comes back, and the radius more; 0 for none
            let back = smos_max(0.5 * (sides - radius), past_notch);
            let needed = back * law_ivl.length() / length;
            if needed <= past {
                return Ok(with_notch(sides, past_notch, radius));
            }
            past = GROWTH * needed;
            let traced = past < run_on;
            if !traced {
                break;
            }
        }
    }
    let (sides, past_notch) = reaches_for(whole)?;
    Ok(with_notch(sides, past_notch, whole))
}

/// `sm_ExtendTraceToItsRails(pFS)` (fork, WR-609/WR-610): sets the solver's trace reach
/// ([`crate::blend::fillet_solver::p1::FilletSolver::set_trace_reach`]) when the default
/// extension does not reach as far as its rails can lie from the filleted edge.
///
/// A rail lies `r / tan(t/2)` from the edge, `r` the radius (or offset) and `t` the
/// smallest angle between the two faces' planes along the edge (seven samples, at
/// least one degree): the base domains are made to reach twice that and `r` more, `r`
/// the largest over the trace's whole length (a variable round's law as it runs past
/// the edge's ends, 65 samples), in the parameter directions that run across the edge
/// (not mostly along it, by the edge's UV direction at its middle scaled to 3D). Along
/// the edge they reach as far as the side edges at its ends ask ([`along_edge_reach`]), and as
/// far as the other side of a notch at its tip ([`reflex_end_reach`]). A solver the default
/// reach covers is left as it is. `target` holds the solver's edge uses; their UV trim curves are
/// made when missing.
///
/// # Errors
///
/// A [`BlendFailure::Defect`] (`SM_ERR_NULL_POINTER`) for a solver without its first edge
/// use or its edge, [`BlendFailure::EdgeWithoutCurve`] for an edge without its curve; those
/// of the curve and surface evaluations and the drops.
pub(crate) fn extend_trace_to_its_rails(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
) -> Result<()> {
    let base = solver.base();
    let (Some(first), Some(second)) = (base.surface(0)?, base.surface(1)?) else {
        return Ok(());
    };
    let offsets = [first.surface.clone(), second.surface.clone()];
    let bases: [&Surface; 2] = [offsets[0].base_surface(), offsets[1].base_surface()];
    let null_defect = |why| {
        Failure::new(OP, BlendFailure::Defect { why })
            .with_status(SM_ERR_NULL_POINTER)
            .into_error()
    };
    let edgeuse = base.edgeuse(0)?.ok_or_else(|| {
        null_defect(
            "a round's solver with both offset surfaces has no first edge use: the solver is \
             set up on the filleted edge's edge uses",
        )
    })?;
    let edge_id = eu::edge(target, edgeuse)?.ok_or_else(|| {
        null_defect(
            "a round's solver's first edge use has no edge: the solver was set up on that edge \
             use of the filleted edge",
        )
    })?;
    let curve = edge::curve(target, edge_id)?
        .ok_or_else(|| {
            SolidError::blend_at(OP, BlendFailure::EdgeWithoutCurve, EntityRef::Edge(edge_id))
        })?
        .clone();
    let interval = edge::interval(target, edge_id)?;

    // the smallest angle between the faces' planes along the edge
    let mut angle = PI / 2.0;
    for i in 1..8 {
        let pnt = curve.evaluate_point(k, interval.evaluate(f64::from(i) / 8.0))?;
        let mut normals = [Vec3::UNDEF; 2];
        let mut both = true;
        for (normal, surface) in normals.iter_mut().zip(bases) {
            if !both {
                break;
            }
            let domain = surface.natural_uv_domain_with_nurb(k)?;
            let drop =
                surface.drop_point::<NoObject>(k, pnt, &domain, &DropPointOptions::default())?;
            both = drop.success;
            if drop.success {
                *normal = surface.evaluate_normal(k, drop.result_uv, Side::Left, Side::Left)?;
            }
        }
        if !both {
            continue;
        }
        let [n0, n1] = normals;
        let cos = smos_min(1.0, n0.dot(n1).abs());
        angle = smos_min(angle, det::acos(cos));
    }
    angle = smos_max(angle, PI / 180.0);

    // the largest radius over the trace's length: the edge, and for a variable round (its
    // law growing on) as far past the ends as SmVariableRadiusFS::LoadInitialValues lets it run
    let middle = smos_max(
        offsets[0].offset_distance().abs(),
        offsets[1].offset_distance().abs(),
    );
    let mut radius = middle;
    let mut run_on = 0.0;
    let factor = base.extension_factor();
    let edgeuses = [base.edgeuse(0)?, base.edgeuse(1)?];
    if let SolverObject::VariableRadius(vr) = &mut *solver {
        let law_ivl = vr.fillet_law_interval();
        run_on = 5.0 * factor * law_ivl.length();
        let traced = Extent1d::from_min_max(law_ivl.min() - run_on, law_ivl.max() + run_on);
        radius = largest_law_radius(vr, &traced, middle)?;
    }
    // `!( dRadius > 0.0 )`: a NaN radius returns too
    let positive = radius > 0.0;
    if !positive {
        return Ok(());
    }
    let reach = (2.0 / det::tan(angle / 2.0) + 1.0) * radius;
    let [eu0, eu1] = edgeuses;
    let edge_faces = [
        match eu0 {
            Some(id) => eu::face(target, id)?,
            None => None,
        },
        match eu1 {
            Some(id) => eu::face(target, id)?,
            None => None,
        },
    ];
    let length = curve
        .evaluate_point(k, interval.min())?
        .distance(curve.evaluate_point(k, interval.max())?);
    let along_reach = along_edge_reach(
        k,
        target,
        solver,
        edge_id,
        &curve,
        edgeuses,
        edge_faces,
        det::tan(angle / 2.0),
        middle,
        radius,
        length,
        run_on,
        factor * length,
    )?;

    // Each base surface's parameter directions that run across or along the edge (by the
    // edge's direction on it in 3D proportions), and whether the default reaches.
    let mut across = [[true, true], [true, true]];
    let mut along_dirs = [[true, true], [true, true]];
    let mut short = false;
    for (((surface, row), along_row), edgeuse) in bases
        .into_iter()
        .zip(across.iter_mut())
        .zip(along_dirs.iter_mut())
        .zip(edgeuses)
    {
        let domain: Extent2d = surface.natural_uv_domain_with_nurb(k)?;
        let mid = domain.mid();
        let ends: [Point3; 4] = [
            surface.evaluate_point(k, Point2::new(domain.min.x, mid.y))?,
            surface.evaluate_point(k, Point2::new(domain.max.x, mid.y))?,
            surface.evaluate_point(k, Point2::new(mid.x, domain.min.y))?,
            surface.evaluate_point(k, Point2::new(mid.x, domain.max.y))?,
        ];
        let [u_min, u_max, v_min, v_max] = ends;
        let d3d = [u_min.distance(u_max), v_min.distance(v_max)];
        let uv_size = domain.size();
        for d in d3d {
            if d > EFF_ZERO_SQRT && factor * d < reach {
                short = true;
            }
        }
        let Some(edgeuse) = edgeuse else {
            continue;
        };
        match get_or_create_uv_trim_curve(k, target, edgeuse, false, false, true) {
            Ok(fetch) => match fetch.status {
                Ok(()) => {}
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(_) => continue,
            },
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => continue,
        }
        let Some(uv) = eu::uv_trim_curve(target, edgeuse)?.0 else {
            continue;
        };
        let derivs = uv.evaluate(k, uv.natural_interval().evaluate(0.5), 1, true, false)?;
        let Some(&tangent) = derivs.get(1) else {
            continue;
        };
        let scale = |size: f64, d: f64| if size > 0.0 { d / size } else { 0.0 };
        let along = [
            tangent.x * scale(uv_size.x, d3d[0]),
            tangent.y * scale(uv_size.y, d3d[1]),
        ];
        let len = (along[0] * along[0] + along[1] * along[1]).sqrt();
        if len > 0.0 {
            for ((flag, along_flag), a) in row.iter_mut().zip(along_row.iter_mut()).zip(along) {
                let ratio = a.abs() / len;
                *flag = ratio < 0.9;
                *along_flag = ratio > 0.1;
            }
        }
    }
    if short {
        solver.base_mut().set_trace_reach(reach, across);
    }
    // Always store a positive oblique along-edge reach: even when the support faces' own
    // UV spans already cover it (`reaching_extension` takes `max`), the fillet cylinder's
    // centre-line span and side-edge run-on still depend on `trace_reach_along`.
    if along_reach > 0.0 {
        solver
            .base_mut()
            .set_trace_reach_along(along_reach, along_dirs);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blend::fillet_executive::session::{FilletObject, FilletSession};
    use crate::blend::fillet_executive::{FilletLaw, FilletLawKind};
    use crate::kernel::CancelToken;
    use crate::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};
    use crate::primitive::api_primitives::create_box;

    #[test]
    fn oblique_side_linearity_uses_the_whole_polygon_in_local_coordinates() {
        // A straight quadratic displaced far from the origin. Its stored points
        // are exactly collinear, though sampled curve positions can round off line.
        let far = 1.0e12;
        let line = Curve::from(
            BSplineCurve::create_canonical(&CanonicalData {
                dim: 3,
                degree: 2,
                control_points: &[
                    Point3::new(far, 0.0, 0.0),
                    Point3::new(far + 0.5, 0.5, 0.0),
                    Point3::new(far + 1.0, 1.0, 0.0),
                ],
                form: BSplineCurveForm::Unspecified,
                knot_multiplicities: &[3, 3],
                knots: &[0.0, 1.0],
                knot_type: KnotType::Unspecified,
                weights: None,
                trim: None,
            })
            .unwrap(),
        );
        assert!(straight_side(&line, det::sqrt(2.0)));

        // A bump supported strictly between the samples at 1/9 and 2/9.
        let bump = Curve::from(
            BSplineCurve::create_canonical(&CanonicalData {
                dim: 3,
                degree: 1,
                control_points: &[
                    Point3::ZERO,
                    Point3::new(0.12, 0.0, 0.0),
                    Point3::new(0.16, 0.01, 0.0),
                    Point3::new(0.20, 0.0, 0.0),
                    Point3::X,
                ],
                form: BSplineCurveForm::Unspecified,
                knot_multiplicities: &[2, 1, 1, 1, 2],
                knots: &[0.0, 0.12, 0.16, 0.20, 1.0],
                knot_type: KnotType::Unspecified,
                weights: None,
                trim: None,
            })
            .unwrap(),
        );
        assert!(!straight_side(&bump, 1.0));
    }

    /// #21908: a law evaluation that fails is the error, not its status number (1001)
    /// taken as the radius, which set a reach of `(2 / tan(45 deg) + 1) * 1001` across the
    /// edge. The solver's construction refuses a law with no radius at its middle, so the
    /// law is swapped after it; no public path reaches the failing branch, so this calls
    /// the crate function on a live session's solver.
    #[test]
    fn a_failed_law_evaluation_is_its_error_not_a_reach() {
        let mut k = Kernel::default();
        k.fixes.fillet_trace_reaches_rails = true;
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 20.0, 30.0).unwrap();
        // the top edge at x = 0, 20 long
        let e = b
            .edges()
            .ids()
            .find(|&e| {
                let ivl = edge::interval(&b, e).unwrap();
                let c = edge::curve(&b, e).unwrap().unwrap();
                [ivl.min(), ivl.max()].into_iter().all(|t| {
                    let p = c.evaluate_point(&k, t).unwrap();
                    p.z == 30.0 && p.x == 0.0
                })
            })
            .unwrap();
        let mut session = FilletSession::new(&mut k, &mut b).unwrap();
        session
            .prepare_variable_radius_edges(
                &mut k,
                &[e],
                2.0,
                FilletLaw::linear(2.0, 10.0, None),
                1,
                1,
            )
            .unwrap();
        let Some(&FilletObject::Solver(id)) = session.executive().solvers.first() else {
            panic!("no solver");
        };
        let objects = &mut session.objects;
        let solver = objects.solvers[id.0 as usize].as_mut().unwrap();
        let SolverObject::VariableRadius(vr) = &mut *solver else {
            panic!("not a variable-radius solver");
        };
        // a base law has no value anywhere (LawHasNoValue, SM_ERR = 1001)
        vr.law = FilletLaw::new(FilletLawKind::Base);
        let result = extend_trace_to_its_rails(&k, objects.target, solver);
        assert!(
            matches!(
                result.as_ref().map_err(SolidError::blend_failure),
                Err(Some(BlendFailure::LawHasNoValue))
            ),
            "{result:?}"
        );
        assert_eq!(solver.base().trace_reach, 0.0);
    }

    #[test]
    fn oblique_end_corner_sets_along_edge_trace_reach() {
        use crate::sweep::api_brep::create_linear_sweep;

        let mut k = Kernel::default();
        k.fixes.fillet_trace_reaches_rails = true;

        // Orthogonal box corner: no side edge runs backward past either end vertex.
        let mut bx = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 20.0, 30.0).unwrap();
        let box_edge = bx
            .edges()
            .ids()
            .find(|&e| {
                let ivl = edge::interval(&bx, e).unwrap();
                let c = edge::curve(&bx, e).unwrap().unwrap();
                [ivl.min(), ivl.max()].into_iter().all(|t| {
                    let p = c.evaluate_point(&k, t).unwrap();
                    p.z == 30.0 && p.x == 0.0
                })
            })
            .unwrap();
        let mut box_session = FilletSession::new(&mut k, &mut bx).unwrap();
        box_session
            .prepare_constant_radius_edges(&mut k, &[box_edge], 1.0, 1, 1, 1.0)
            .unwrap();
        let Some(&FilletObject::Solver(box_sid)) = box_session.executive().solvers.first() else {
            panic!("no solver");
        };
        let box_objects = &mut box_session.objects;
        let box_solver = box_objects.solvers[box_sid.0 as usize].as_mut().unwrap();
        extend_trace_to_its_rails(&k, box_objects.target, box_solver).unwrap();
        assert_eq!(box_solver.base().trace_reach_along, 0.0);

        // Extruded polygon with a 3x45° chamfer meeting a sloped outer wall (-24,40)-(0,3):
        // cot(theta) = 61/13 ≈ 4.6923, exceeding half the chamfer's 4.2426 length.
        let pts = [
            Point3::new(-24.0, 40.0, 0.0),
            Point3::new(0.0, 3.0, 0.0),
            Point3::new(3.0, 0.0, 0.0),
            Point3::new(45.0, 0.0, 0.0),
            Point3::new(45.0, 40.0, 0.0),
        ];
        let segs: Vec<Curve> = (0..pts.len())
            .map(|i| {
                Curve::from(
                    BSplineCurve::create_line_segment(3, pts[i], pts[(i + 1) % pts.len()]).unwrap(),
                )
            })
            .collect();
        let refs: Vec<Option<&Curve>> = segs.iter().map(Some).collect();
        let mut bar =
            create_linear_sweep(&mut k, &refs, Vec3::new(0.0, 0.0, 1.0), 50.0, true).unwrap();
        let chamfer_top = bar
            .edges()
            .ids()
            .find(|&e| {
                let ivl = edge::interval(&bar, e).unwrap();
                let c = edge::curve(&bar, e).unwrap().unwrap();
                let mid = c.evaluate_point(&k, ivl.evaluate(0.5)).unwrap();
                (mid.x - 1.5).abs() < 1e-4
                    && (mid.y - 1.5).abs() < 1e-4
                    && (mid.z - 50.0).abs() < 1e-4
            })
            .unwrap();
        let cancelled = CancelToken::new();
        cancelled.cancel();
        k.set_cancel_token(cancelled);
        assert!(matches!(
            oblique_end_reach(&k, &bar, chamfer_top, [None, None], 1.0, 1.0),
            Err(SolidError::Cancelled { .. })
        ));
        k.clear_cancel_token();

        let mut session = FilletSession::new(&mut k, &mut bar).unwrap();
        session
            .prepare_constant_radius_edges(&mut k, &[chamfer_top], 1.0, 1, 1, 1.0)
            .unwrap();
        let Some(&FilletObject::Solver(sid)) = session.executive().solvers.first() else {
            panic!("no solver");
        };
        let objects = &mut session.objects;
        let solver = objects.solvers[sid.0 as usize].as_mut().unwrap();
        extend_trace_to_its_rails(&k, objects.target, solver).unwrap();
        let expected_min = 2.0 * (61.0 / 13.0) + 1.0 - 1e-6;
        assert!(
            solver.base().trace_reach_along >= expected_min,
            "trace_reach_along = {}, expected >= {expected_min}",
            solver.base().trace_reach_along
        );
        assert!(
            solver.base().trace_along.iter().flatten().any(|&flag| flag),
            "trace_along = {:?}",
            solver.base().trace_along
        );
    }

    #[test]
    fn oblique_end_reach_handles_large_supports_and_shallow_angles() {
        use crate::sweep::api_brep::create_linear_sweep;

        let sweep_poly = |k: &mut Kernel, pts: &[Point3]| -> Brep {
            let segs: Vec<Curve> = (0..pts.len())
                .map(|i| {
                    Curve::from(
                        BSplineCurve::create_line_segment(3, pts[i], pts[(i + 1) % pts.len()])
                            .unwrap(),
                    )
                })
                .collect();
            let refs: Vec<Option<&Curve>> = segs.iter().map(Some).collect();
            create_linear_sweep(k, &refs, Vec3::new(0.0, 0.0, 1.0), 50.0, true).unwrap()
        };
        let eval_along_reach = |k: &mut Kernel, mut b: Brep, mid_target: Point3, r: f64| -> f64 {
            let e = b
                .edges()
                .ids()
                .find(|&e| {
                    let ivl = edge::interval(&b, e).unwrap();
                    let c = edge::curve(&b, e).unwrap().unwrap();
                    let mid = c.evaluate_point(k, ivl.evaluate(0.5)).unwrap();
                    mid.distance(mid_target) < 1e-4
                })
                .unwrap();
            let mut session = FilletSession::new(k, &mut b).unwrap();
            session
                .prepare_constant_radius_edges(k, &[e], r, 1, 1, 1.0)
                .unwrap();
            let Some(&FilletObject::Solver(sid)) = session.executive().solvers.first() else {
                panic!("no solver");
            };
            let objects = &mut session.objects;
            let solver = objects.solvers[sid.0 as usize].as_mut().unwrap();
            extend_trace_to_its_rails(k, objects.target, solver).unwrap();
            solver.base().trace_reach_along
        };

        let mut k = Kernel::default();
        k.fixes.fillet_trace_reaches_rails = true;

        // 1. Support surfaces already larger than `along_reach` (`factor * 4.24 = 2.12 > 2.08`
        //    at r = 0.2): `trace_reach_along` must still be stored for cylinder axial extension.
        let bar_pts = [
            Point3::new(-24.0, 40.0, 0.0),
            Point3::new(0.0, 3.0, 0.0),
            Point3::new(3.0, 0.0, 0.0),
            Point3::new(45.0, 0.0, 0.0),
            Point3::new(45.0, 40.0, 0.0),
        ];
        let bar = sweep_poly(&mut k, &bar_pts);
        let reach_small_r = eval_along_reach(&mut k, bar, Point3::new(1.5, 1.5, 50.0), 0.2);
        let want_small_r = 2.0 * 0.2 * (61.0 / 13.0) + 0.2;
        assert!(
            (reach_small_r - want_small_r).abs() < 1e-6,
            "got {reach_small_r}, want {want_small_r}"
        );

        // 2. Shallow 0.5° oblique corner (below 1°, above `EFF_ZERO_RAD`): computes a finite
        //    positive `trace_reach_along`.
        let half_deg = 0.5_f64.to_radians();
        let shallow_pts = [
            Point3::new(-10.0 * det::cos(half_deg), 10.0 * det::sin(half_deg), 0.0),
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(4.0, 0.0, 0.0),
            Point3::new(4.0, 20.0, 0.0),
            Point3::new(-10.0, 20.0, 0.0),
        ];
        let shallow = sweep_poly(&mut k, &shallow_pts);
        let reach_shallow = eval_along_reach(&mut k, shallow, Point3::new(2.0, 0.0, 50.0), 1.0);
        let want_shallow = 2.0 / det::tan(half_deg) + 1.0;
        assert!(
            reach_shallow.is_finite() && (reach_shallow - want_shallow).abs() < 1e-3,
            "got {reach_shallow}, want {want_shallow}"
        );

        // 3. Truly collinear continuation (0°, within `EFF_ZERO_RAD`): excluded (`0.0`).
        let collinear_pts = [
            Point3::new(-10.0, 0.0, 0.0),
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(4.0, 0.0, 0.0),
            Point3::new(4.0, 20.0, 0.0),
            Point3::new(-10.0, 20.0, 0.0),
        ];
        let collinear = sweep_poly(&mut k, &collinear_pts);
        let reach_collinear = eval_along_reach(&mut k, collinear, Point3::new(2.0, 0.0, 50.0), 1.0);
        assert_eq!(reach_collinear, 0.0);
    }

    /// tangency-labs/solidcraft#38190: a variable round's reach along the edge comes from the
    /// law where its rail meets the side edges, not from the largest radius of the run-on.
    ///
    /// The edge is 40 long and both sides leave its ends 3 back for every 1 off it. A radius
    /// of `r` at the far end growing by `g` a unit has its rail on the side `s` past that end,
    /// `s = 3 (r + g s)`, so `s = 3 r / (1 - 3 g)`.
    #[test]
    fn a_variable_round_reaches_as_far_as_its_rails_meet_the_sides() {
        use crate::sweep::api_brep::create_linear_sweep;

        let mut k = Kernel::default();
        k.fixes.fillet_trace_reaches_rails = true;
        let pts = [
            Point3::new(-30.0, 10.0, 0.0),
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(40.0, 0.0, 0.0),
            Point3::new(70.0, 10.0, 0.0),
        ];
        // A notch 10 wide at the foot of the same edge, its tip at the edge's far end: its other
        // side runs back 4 for every 1 off the edge.
        let notched = [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(40.0, 0.0, 0.0),
            Point3::new(0.0, -10.0, 0.0),
            Point3::new(0.0, -30.0, 0.0),
            Point3::new(80.0, -30.0, 0.0),
            Point3::new(80.0, 30.0, 0.0),
            Point3::new(0.0, 30.0, 0.0),
        ];
        let mut reach_of = |pts: &[Point3], r0: f64, r1: f64| -> f64 {
            let segs: Vec<Curve> = (0..pts.len())
                .map(|i| {
                    Curve::from(
                        BSplineCurve::create_line_segment(3, pts[i], pts[(i + 1) % pts.len()])
                            .unwrap(),
                    )
                })
                .collect();
            let refs: Vec<Option<&Curve>> = segs.iter().map(Some).collect();
            let mut bar =
                create_linear_sweep(&mut k, &refs, Vec3::new(0.0, 0.0, 1.0), 50.0, true).unwrap();
            let e = bar
                .edges()
                .ids()
                .find(|&e| {
                    let ivl = edge::interval(&bar, e).unwrap();
                    let c = edge::curve(&bar, e).unwrap().unwrap();
                    let mid = c.evaluate_point(&k, ivl.evaluate(0.5)).unwrap();
                    mid.distance(Point3::new(20.0, 0.0, 50.0)) < 1e-4
                })
                .unwrap();
            let mut session = FilletSession::new(&mut k, &mut bar).unwrap();
            session
                .prepare_variable_radius_edges(
                    &mut k,
                    &[e],
                    r0,
                    FilletLaw::linear(r0, r1, None),
                    1,
                    1,
                )
                .unwrap();
            let Some(&FilletObject::Solver(sid)) = session.executive().solvers.first() else {
                panic!("no solver");
            };
            let objects = &mut session.objects;
            let solver = objects.solvers[sid.0 as usize].as_mut().unwrap();
            extend_trace_to_its_rails(&k, objects.target, solver).unwrap();
            solver.base().trace_reach_along
        };

        // 1 to 3 grows 0.05 a unit: the rail meets the side 9 / 0.85 = 10.59 past the end, at
        // the radius 3 / 0.85. The reach is twice 3 radii and one more, of that radius or a
        // little over; the run-on's largest radius, 8 at 100 past the end, gives 56.
        let meets = 7.0 * 3.0 / 0.85;
        let got = reach_of(&pts, 1.0, 3.0);
        assert!(
            got >= meets && got < 1.1 * meets,
            "got {got}, meets {meets}"
        );

        // 1 to 15 grows 0.35 a unit, faster than the side comes back (3 * 0.35 > 1): the rail
        // never meets it, and the run-on's largest radius, 15 + 0.35 * 100 = 50, stays.
        let got = reach_of(&pts, 1.0, 15.0);
        assert!((got - 350.0).abs() < 1e-6, "got {got}, want 350");

        // Beside the notch the rail of a round of radius `r` meets the other side `4 r` past the
        // tip: with 1 to 5, growing 0.1 a unit, 20 / 0.6 = 33.3 past it, more than the 20 the trace
        // runs on by itself, at the radius 5 / 0.6. The reach is twice 4 radii and one more; the
        // run-on's largest radius, 15, gives 135.
        let meets = 9.0 * 5.0 / 0.6;
        let got = reach_of(&notched, 1.0, 5.0);
        assert!(
            got >= meets && got < 1.1 * meets,
            "got {got}, meets {meets}"
        );
        // 1 to 2 meets it 8 / 0.9 past the tip, which the trace reaches by itself.
        assert_eq!(reach_of(&notched, 1.0, 2.0), 0.0);
    }

    #[test]
    fn curved_side_end_reach_follows_bore_rim_and_seam_splits() {
        use crate::boolean::api_brep::{boolean_difference, boolean_union};
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::primitive::api_primitives::create_cylinder;
        use crate::topology::brep::p5::transform;

        let mut k = Kernel::default();
        k.fixes.fillet_trace_reaches_rails = true;

        // Build a hollow barrel (R_in = 20, R_out = 25) with a flat web on x <= 0 and a slot
        // cut on x >= 0, z in [40, 60]. Test both unrotated (seam at +X) and rotated seams
        // (seam splits the bore rim inside the first quadrant).
        for seam_angle in [0.0_f64, 0.45_f64] {
            let mut barrel = create_cylinder(&mut k, Point3::ZERO, 25.0, 100.0).unwrap();
            let mut bore =
                create_cylinder(&mut k, Point3::new(0.0, 0.0, -5.0), 20.0, 110.0).unwrap();
            if seam_angle != 0.0 {
                let mut rot = Axis2Placement::default();
                rot.rotate_about_axis(seam_angle, Vec3::Z);
                transform(&mut k, &mut barrel, &rot, None, false).unwrap();
                transform(&mut k, &mut bore, &rot, None, false).unwrap();
            }
            let web =
                create_box(&mut k, Point3::new(-20.0, -25.0, 0.0), 20.0, 50.0, 100.0).unwrap();
            let body = boolean_union(&mut k, barrel, web).unwrap();
            let body = boolean_difference(&mut k, body, bore).unwrap();
            let slot = create_box(&mut k, Point3::new(0.0, -35.0, 40.0), 35.0, 70.0, 20.0).unwrap();
            let mut body = boolean_difference(&mut k, body, slot).unwrap();

            let picked = body
                .edges()
                .ids()
                .find(|&e| {
                    let ivl = edge::interval(&body, e).unwrap();
                    let c = edge::curve(&body, e).unwrap().unwrap();
                    let mid = c.evaluate_point(&k, ivl.evaluate(0.5)).unwrap();
                    mid.distance(Point3::new(0.0, 22.5, 40.0)) < 1e-3
                })
                .unwrap();
            let mut session = FilletSession::new(&mut k, &mut body).unwrap();
            session
                .prepare_constant_radius_edges(&mut k, &[picked], 16.0, 1, 1, 1.0)
                .unwrap();
            let Some(&FilletObject::Solver(sid)) = session.executive().solvers.first() else {
                panic!("no solver");
            };
            let objects = &mut session.objects;
            let solver = objects.solvers[sid.0 as usize].as_mut().unwrap();
            extend_trace_to_its_rails(&k, objects.target, solver).unwrap();
            // At r = 16 on bore R_in = 20: backward excursion is 20 - sqrt(20^2 - 16^2) = 8.0,
            // so `2 * 8.0 + 16.0 = 32.0`.
            let want = 2.0 * (20.0 - (400.0_f64 - 256.0).sqrt()) + 16.0;
            assert!(
                (solver.base().trace_reach_along - want).abs() < 0.2,
                "seam_angle={seam_angle}: got {}, want ~{want}",
                solver.base().trace_reach_along
            );
        }
    }
}
