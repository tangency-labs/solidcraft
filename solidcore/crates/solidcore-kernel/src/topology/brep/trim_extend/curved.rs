//! A face on a curved surface extended past one of its edges by growing its trim within the
//! surface ([`extend_trim_on_surface`]), the surface continued past its parameter box where the
//! grown trim needs it.
//!
//! Not upstream. [`super::extend_trim`]'s construction carried onto a curved surface, its
//! straight lines the surface's geodesics:
//! - The picked edge moves `distance` outward across the surface: to its geodesic offset
//!   ([`geodesic_offset`]), each point the end of the geodesic of length `distance` that leaves
//!   the edge square to it, away from the face (the side the face's outer loop, dropped into
//!   the parameter plane, does not wind round).
//! - Each neighbouring edge is carried on along the geodesic leaving its end along its end
//!   tangent ([`geodesic_from`]: on a plane a straight line, as [`super::extend_trim`] carries
//!   it; on a cylinder a ruling, a circle or a helix) until it meets the moved edge. Where the
//!   moved edge ends short of a carried neighbour, it is carried on the same way, along the
//!   geodesic leaving its end along its own direction there, to meet it: a new edge from its
//!   end to the corner. The geodesics are [`REACH`] times the distance long: a corner farther
//!   away is not found. A straight neighbour whose carried piece is straight too (a ruling) is
//!   lengthened; any other is kept and its carried piece added as an edge of its own. Every
//!   other edge and every inner loop is kept.
//! - The surface is continued past each side of its parameter box the grown trim's new curves
//!   cross, as `how` says ([`Surface::extended_by_distance`], the existing exact extension: a
//!   cone's or cylinder's sides along its rulings, and every Natural continuation of an
//!   analytic, are the analytic itself), as far as the trim crosses it and [`MARGIN`] times the
//!   distance more. Which sides, and how far, is found on the surface continued as itself
//!   [`GROWTH`] times the distance past every side: the trim is grown there first and its new
//!   curves sampled against the box. A Tangent or Curvature trim is then grown again on the
//!   surface continued as asked (and on past that as itself, where only the geodesics that find
//!   its corners run), and refused if it runs past that continuation. A side the surface closes
//!   across (a full turn) or that is a point (a pole, an apex) is never continued; on the
//!   surface continued as itself, a side whose continuation the kernel refuses is left as it is
//!   (nothing can cross it).
//! - The face is built again on that surface from its loops' 3D curves (its pcurves the face
//!   constructor's drops of them), facing the way the old face did, and the result is checked
//!   valid.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use crate::curve::curve::p2::CurveKind;
use crate::curve::curve::Curve;
use crate::curve::geodesic_offset::{geodesic_end, geodesic_from, geodesic_offset, Side};
use crate::error::intersect::IntersectFailure;
use crate::error::{Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::tol::USE_DEFAULT;
use crate::intersect::api_intersectors::intersect_curves;
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec3};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::nurbs::b_spline_surface_n_lib::p2::{EvaluateFlags, OrientType};
use crate::surface::extend::Continuity;
use crate::surface::side::BoxSide;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;
use crate::topology::brep::p3::new_brep;
use crate::topology::brep::validation::{check_brep_with_keys, CheckLevel};
use crate::topology::face::p1 as face_p1;
use crate::topology::face::p2 as fp2;
use crate::topology::loopuse::notify_ref;
use crate::topology::{Brep, EdgeId, FaceId};

use super::{
    build_into, is_straight, loops_of, segment, Built, Grown, NewCurve, TrimExtension, Use,
};

const OP: &str = "topology::brep::trim_extend::extend_trim_on_surface";

/// How far past a side of its box the surface is continued, as a multiple of the distance: the
/// moved edge lies within the distance of the face across the surface, and the geodesics its
/// corners are found on within [`REACH`] times it.
pub const GROWTH: f64 = 3.0;

/// How much farther than the grown trim reaches past a side of its box the surface is continued
/// there, as a multiple of the distance.
pub const MARGIN: f64 = 0.25;

/// How long, as a multiple of the distance, the geodesics are that a neighbour and the moved
/// edge's ends are carried along to find a corner: a corner farther than that from the edge it
/// carries on (a neighbour meeting the moved edge at a shallow angle) is not found.
pub const REACH: f64 = 2.0;

/// Points sampled along each new curve of the grown trim (and its ends) to find the sides of the
/// box it crosses.
const SAMPLES: u32 = 32;

/// Points sampled along each edge of the outer loop to find which way the loop winds in the
/// parameter plane.
const WINDING_SAMPLES: u32 = 8;

fn unsupported(reason: &'static str) -> SolidError {
    SolidError::Unsupported {
        operation: OP,
        reason,
    }
}

/// The new curves of the outer loop, the outer loop's curves in order, and whether the
/// picked edge's offset met its stop.
struct Trim {
    /// The outer loop's curves, in the loop's order.
    outer: Vec<NewCurve>,
    /// The curves made for it (the moved edge, the carried and added pieces): where the
    /// trim has grown.
    fresh: Vec<Curve>,
}

/// Face `f` of `b`, on a curved surface (not a plane: [`super::extend_trim`] grows a plane's
/// trim), with its edge `e` (on its outer loop) moved `distance` outward across the surface
/// and its neighbouring edges carried along their geodesics to meet it, the surface continued past its box as `how` says where the new trim needs it (module
/// docs), as a new one-face body. `b` is unchanged.
///
/// # Errors
///
/// - `InvalidInput`: a distance not finite and positive; `e` not an edge of `f`'s outer loop;
///   the picked edge's geodesic offset refused ([`geodesic_offset`]: it folds over itself, the
///   distance past the edge's radius of curvature on the surface; it leaves the surface past a
///   side that cannot be continued; the surface is singular on its way);
/// - `Unsupported`: a plane, a vertex loop, an outer loop of fewer than three edges, a face whose
///   outer loop does not wind round it in the parameter plane, a neighbour that never meets the
///   moved edge within [`REACH`] times the distance (parallel to it, or at a shallow angle), neighbours that
///   meet the moved edge the wrong way round, a grown trim that crosses the face's other edges or
///   that the kernel's check refuses;
/// - `NotConverged`: the offset not within a tenth of the body's tolerance;
/// - those of the extension ([`Surface::extended_by_distance`], refused past a pole, an apex or a
///   full turn, or a weight that vanishes), of the lifts, the intersections and the face
///   constructor.
pub fn extend_trim_on_surface(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    e: EdgeId,
    distance: f64,
    how: Continuity,
) -> Result<TrimExtension> {
    if !(distance.is_finite() && distance > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "a distance not finite and positive",
        ));
    }
    let own = b
        .face(f)?
        .surface
        .as_ref()
        .ok_or_else(|| SolidError::invalid_input(OP, "a face without a surface"))?
        .clone();
    if own.reaches_past_trims() {
        return Err(unsupported(
            "a plane, whose trim grows within the plane (`extend_trim`)",
        ));
    }
    let tol = b.tolerance();
    let whole = own.natural_uv_domain_with_nurb(k)?;
    let loops = loops_of(k, b, f)?;
    let outer = loops
        .first()
        .ok_or_else(|| SolidError::invalid_input(OP, "a face without loops"))?;
    let Some(at) = outer.iter().position(|u| u.edge == e) else {
        return Err(SolidError::invalid_input(
            OP,
            "an edge not on the face's outer loop",
        ));
    };
    if outer.len() < 3 {
        return Err(unsupported("an outer loop of fewer than three edges"));
    }
    // the outer loop's winding in the parameter plane: the face lies to its left about the
    // surface's normal where it winds counter-clockwise
    let left = winds_left(k, &own, &whole, outer)?;
    let all = BoxSide::ALL.map(|s| (s, GROWTH * distance));

    // the sides the grown trim crosses, and how far, found on the surface continued as itself
    let (probe, _) = continued(k, &own, &whole, &all, Continuity::Natural, true)?;
    let trial = trimmed(k, &probe, &own, &whole, outer, at, distance, left, tol)?;
    let crossed = sides_crossed(k, &own, &whole, &trial.fresh, tol)?;
    let (on, trim) = if crossed.is_empty() {
        // within the box the continued surface is the face's own, bit for bit
        (own.clone(), trial)
    } else {
        // each side crossed continued as asked as far as the trim crosses it, and a margin
        let far: Vec<(BoxSide, f64)> = crossed
            .iter()
            .map(|&(s, d)| (s, d + MARGIN * distance))
            .collect();
        let (on, _) = continued(k, &own, &whole, &far, how, false)?;
        // continued as itself, the surface past the sides crossed is the one the trim grew on
        let trim = if how == Continuity::Natural {
            trial
        } else {
            // the geodesics the corners are found on run on past them: there the surface
            // continued on as itself (the face does not reach it)
            let on_whole = on.natural_uv_domain_with_nurb(k)?;
            let on_all = BoxSide::ALL.map(|s| (s, GROWTH * distance));
            let (work, _) = continued(k, &on, &on_whole, &on_all, Continuity::Natural, true)?;
            let trim = trimmed(k, &work, &own, &whole, outer, at, distance, left, tol)?;
            if !sides_crossed(k, &on, &on_whole, &trim.fresh, tol)?.is_empty() {
                return Err(unsupported(
                    "the grown trim runs past the surface's continuation",
                ));
            }
            trim
        };
        (on, trim)
    };

    // the face facing the way the old one did: its upward use's sense against the surface's
    // normal, as the old face's was against the old surface's
    let middle = middle_of(k, outer.get(at))?;
    let flip = normal_at(k, &on, &on.natural_uv_domain_with_nurb(k)?, middle)?
        .dot(normal_at(k, &own, &whole, middle)?)
        < 0.0;
    let old_same = match fp2::upward_faceuse(b, f)? {
        Some(fu) => b.faceuse(fu)?.orientation == OrientType::Same,
        None => true,
    };

    let mut curves = trim.outer;
    let mut counts = vec![curves.len()];
    for l in loops.into_iter().skip(1) {
        counts.push(l.len());
        for u in l {
            curves.push(NewCurve {
                from: Some(u.edge),
                orientation: u.orientation(),
                curve: u.curve,
            });
        }
    }
    let domain = on.natural_uv_domain_with_nurb(k)?;
    let g = Grown {
        surface: on,
        domain,
        counts,
        curves,
        tol,
    };
    let mut nb = new_brep(k, USE_DEFAULT, USE_DEFAULT)?;
    nb.set_tolerance(tol);
    let Built { face, edges, added } = build_into(k, &mut nb, g)?;
    // built facing the surface's normal (`build_into`)
    if old_same == flip {
        face_p1::flip_face_orientation(&mut nb, face)?;
        nb.refresh_cached_topology();
    }
    let check = check_brep_with_keys(k, &mut nb, CheckLevel::Level2, &notify_ref)?;
    if !check.is_valid() {
        return Err(unsupported(
            "the extended trim crosses the face's other edges or is not valid",
        ));
    }
    Ok(TrimExtension {
        brep: nb,
        face,
        edges,
        added,
    })
}

/// The point halfway along use `u`'s interval.
fn middle_of(k: &Kernel, u: Option<&Use>) -> Result<Point3> {
    let u = u.ok_or_else(|| SolidError::invalid_input(OP, "the picked edge"))?;
    u.curve.evaluate_point(k, u.interval.evaluate(0.5))
}

/// The foot of `p` on `s` over `dom`.
fn foot(k: &Kernel, s: &Surface, dom: &Extent2d, p: Point3) -> Result<(Point2, f64)> {
    let d = s.drop_point::<NoObject>(k, p, dom, &DropPointOptions::default())?;
    if !d.success {
        return Err(unsupported(
            "a point of the trim with no foot on its surface",
        ));
    }
    Ok((d.result_uv, d.gap))
}

/// `S_u` and `S_v` at `uv`.
fn tangents(k: &Kernel, s: &Surface, uv: Point2) -> Result<(Vec3, Vec3)> {
    let d = s.evaluate(k, uv, 1, 1, EvaluateFlags::default())?;
    let at = |i: usize, j: usize| -> Result<Vec3> {
        d.get(i)
            .and_then(|r| r.get(j))
            .copied()
            .ok_or_else(|| SolidError::invalid_input(OP, "a surface's derivatives"))
    };
    Ok((at(1, 0)?, at(0, 1)?))
}

/// The unit normal `S_u x S_v` of `s` (over `dom`) at the foot of `p`.
fn normal_at(k: &Kernel, s: &Surface, dom: &Extent2d, p: Point3) -> Result<Vec3> {
    let (uv, _) = foot(k, s, dom, p)?;
    let (su, sv) = tangents(k, s, uv)?;
    su.cross(sv)
        .unitize()
        .map_err(|_| unsupported("a surface singular at the picked edge"))
}

/// Whether the outer loop `outer` (as the face's upward use runs it) winds counter-clockwise
/// in `s`'s parameter plane (its signed area, by the shoelace rule over the loop's points
/// dropped onto `s`, positive): the face then lies to the loop's left about `S_u x S_v`.
fn winds_left(k: &Kernel, s: &Surface, dom: &Extent2d, outer: &[Use]) -> Result<bool> {
    let mut points: Vec<Point2> = Vec::new();
    for u in outer {
        for i in 0..WINDING_SAMPLES {
            let f = f64::from(i) / f64::from(WINDING_SAMPLES);
            let t = if u.same {
                u.interval.evaluate(f)
            } else {
                u.interval.evaluate(1.0 - f)
            };
            let (uv, _) = foot(k, s, dom, u.curve.evaluate_point(k, t)?)?;
            points.push(uv);
        }
    }
    let mut area = 0.0;
    for (i, p) in points.iter().enumerate() {
        let q = points
            .get(i + 1)
            .or_else(|| points.first())
            .copied()
            .unwrap_or(*p);
        area += p.x * q.y - q.x * p.y;
    }
    let size = dom.u_interval().length() * dom.v_interval().length();
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
    if !(area.abs() > 1e-12 * size) {
        return Err(unsupported(
            "a face whose outer loop does not wind round it in the parameter plane",
        ));
    }
    Ok(area > 0.0)
}

/// Whether `s` closes on itself across side `side` of `dom` (a full turn), or the side is a point
/// within `tol` (a pole, an apex): a side that is never continued.
fn fixed_side(k: &Kernel, s: &Surface, dom: &Extent2d, side: BoxSide, tol: f64) -> Result<bool> {
    let param = if side.is_u() {
        SurfParamType::U
    } else {
        SurfParamType::V
    };
    Ok(s.is_periodic(k, dom, param)? || s.side_diameter(k, dom, side)?.upper <= tol)
}

/// `s` (its box `whole`) continued past each side of `sides` its distance as `how` says, in turn, each
/// on the box the ones before left ([`Surface::extended_by_distance`]), given back its
/// analytic kind where it has one, and the side of its box each side of `s`'s is on. A side that
/// closes or is a point is left; with `probe`, so is one whose continuation is refused.
fn continued(
    k: &Kernel,
    s: &Surface,
    whole: &Extent2d,
    sides: &[(BoxSide, f64)],
    how: Continuity,
    probe: bool,
) -> Result<(Surface, [BoxSide; 4])> {
    let mut current = s.clone();
    // the side of the current surface each side of `s`'s box is on
    let mut on = BoxSide::ALL;
    let mut grew = false;
    for (i, side) in BoxSide::ALL.into_iter().enumerate() {
        let Some(&(_, reach)) = sides.iter().find(|(s, _)| *s == side) else {
            continue;
        };
        if fixed_side(k, s, whole, side, 0.0)? {
            continue;
        }
        let now = *on
            .get(i)
            .ok_or_else(|| SolidError::invalid_input(OP, "a side of the box"))?;
        let dom = current.natural_uv_domain_with_nurb(k)?;
        match current.extended_by_distance(k, &dom, now, how, reach) {
            Ok(Some(made)) => {
                on = on.map(|x| made.side_of(x));
                current = made.surface;
                grew = true;
            }
            // below the side's resolution: the side as it is
            Ok(None) => {}
            Err(e) if probe && !(e.is_unported() || e.is_cancelled()) => {}
            Err(e) => return Err(e),
        }
    }
    if grew {
        current = current.copy_and_add_analytics(k)?;
    }
    Ok((current, on))
}

/// The sides of `s`'s box `whole` that the points of `curves` pass, each with how far past it
/// they reach: a point's foot on `s` over the box past a side by more than the tolerance (in
/// that side's parameter), or on the side with the point more than the tolerance out across it
/// (along the surface's derivative across the side, outward). How far: the point's distance
/// from its foot, or its parameter past the side times the speed across it, the larger.
fn sides_crossed(
    k: &Kernel,
    s: &Surface,
    whole: &Extent2d,
    curves: &[Curve],
    tol: f64,
) -> Result<Vec<(BoxSide, f64)>> {
    let mut crossed: Vec<(BoxSide, f64)> = Vec::new();
    for c in curves {
        let ivl = c.natural_interval();
        for i in 0..=SAMPLES {
            let p = c.evaluate_point(k, ivl.evaluate(f64::from(i) / f64::from(SAMPLES)))?;
            let (uv, _) = foot(k, s, whole, p)?;
            let (su, sv) = tangents(k, s, uv)?;
            let off = p - s.evaluate_point(k, uv)?;
            for side in BoxSide::ALL {
                let (x, d) = if side.is_u() { (uv.x, su) } else { (uv.y, sv) };
                let speed = d.length();
                let bound = side.at(whole);
                let (past, out) = if side.is_high() {
                    (x - bound, off.dot(d))
                } else {
                    (bound - x, -off.dot(d))
                };
                let eps = if speed > 0.0 { tol / speed } else { 0.0 };
                let across = speed > 0.0 && out > tol * speed;
                if past > eps || (past > -eps && across) {
                    let far = off.length().max(past * speed);
                    match crossed.iter_mut().find(|(s, _)| *s == side) {
                        Some((_, most)) => *most = most.max(far),
                        None => crossed.push((side, far)),
                    }
                }
            }
        }
    }
    Ok(crossed)
}

/// The geodesic from `from` along `d` on `s` (over `dom`), `reach` long, within a tenth of `tol`
/// ([`geodesic_from`]): on its own arc length from 0.
fn geodesic(
    k: &Kernel,
    s: &Surface,
    dom: &Extent2d,
    from: Point3,
    d: Vec3,
    reach: f64,
    tol: f64,
) -> Result<Curve> {
    let g = geodesic_from(k, s, dom, from, d, reach, 0.1 * tol)?;
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
    if !(g.worst <= 0.1 * tol) {
        // the geodesic is not within a tenth of the tolerance
        return Err(SolidError::NotConverged {
            operation: OP,
            iterations: u32::try_from(g.stations).unwrap_or(u32::MAX),
        });
    }
    Ok(g.curve)
}

/// The first crossing of `line` (a geodesic on its arc length from its start `from`) with
/// `target` past `tol` from `from`: the point, its parameter on `target` and on `line`. `None`
/// where they do not meet.
fn first_crossing(
    k: &Kernel,
    line: &Curve,
    target: &Curve,
    from: Point3,
    tol: f64,
) -> Result<Option<(Point3, f64, f64)>> {
    // an empty search is the kernel's typed no-intersection, not a failure here
    let found = match intersect_curves(k, line, target, true) {
        Ok(found) => found,
        Err(e)
            if matches!(
                e.intersect_failure(),
                Some(IntersectFailure::NoIntersection)
            ) =>
        {
            return Ok(None);
        }
        Err(e) => return Err(e),
    };
    let points = found.points.unwrap_or_default();
    let mut best: Option<(f64, Point3, f64, f64)> = None;
    for ((p, t2), t1) in points.iter().zip(&found.params2).zip(&found.params1) {
        if (*p - from).length() > tol && best.is_none_or(|(b, ..)| *t1 < b) {
            best = Some((*t1, *p, *t2, *t1));
        }
    }
    Ok(best.map(|(_, p, t2, t1)| (p, t2, t1)))
}

/// `c` over `[0, to]`.
fn piece(k: &Kernel, c: &Curve, to: f64) -> Result<Curve> {
    let mut c = c.copy(k)?;
    let mut ivl = Extent1d::from_raw(c.natural_interval().min(), to);
    c.trim(k, &mut ivl, TrimMode::Silent)?;
    Ok(c)
}

/// One end of the grown trim: where the carried neighbour meets the moved edge (its parameter
/// on the moved edge there, `None` where it meets the moved edge's own carried end), the
/// neighbour's carried piece (run from the neighbour's end) and the piece the moved edge is
/// carried on by (run from its end), if any.
struct Corner {
    point: Point3,
    t: Option<f64>,
    carried: Curve,
    added: Option<Curve>,
}

/// The corner where the neighbour ending at `from`, carried along its geodesic in direction `d`
/// (`reach` long), meets `moved`; or, where it does not, meets the moved edge's end `end`
/// (at its parameter `end_t`) carried on along its geodesic in direction `away` (its direction
/// there, pointing away from it). On a plane the geodesics are the straight lines
/// [`super::extend_trim`] carries along; on a cylinder or cone its rulings and helices.
#[allow(clippy::too_many_arguments)]
fn corner(
    k: &Kernel,
    s: &Surface,
    dom: &Extent2d,
    from: Point3,
    d: Vec3,
    moved: &Curve,
    (end, end_t): (Point3, f64),
    away: Vec3,
    reach: f64,
    tol: f64,
) -> Result<Corner> {
    let line = geodesic(k, s, dom, from, d, reach, tol)?;
    if let Some((p, t, along)) = first_crossing(k, &line, moved, from, tol)? {
        return Ok(Corner {
            point: p,
            t: Some(t),
            carried: piece(k, &line, along)?,
            added: None,
        });
    }
    // the moved edge's end on the carried neighbour (within the tolerance): the corner is the end
    let dropped = line.drop_point(
        k,
        &line.natural_interval(),
        end,
        None,
        tol,
        None,
        SolverOperation::Minimize,
    )?;
    if dropped.success && dropped.distance <= tol && dropped.parameter > tol {
        return Ok(Corner {
            point: end,
            t: Some(end_t),
            carried: piece(k, &line, dropped.parameter)?,
            added: None,
        });
    }
    let on = geodesic(k, s, dom, end, away, reach, tol)?;
    let Some((p, t_on, along)) = first_crossing(k, &line, &on, from, tol)? else {
        return Err(unsupported(
            "a neighbouring edge carried along its tangent never meets the moved edge",
        ));
    };
    // the neighbour meets the moved edge at its end (within the tolerance): the corner is the end
    if (p - end).length() <= tol || t_on <= tol {
        return Ok(Corner {
            point: end,
            t: Some(end_t),
            carried: piece(k, &line, along)?,
            added: None,
        });
    }
    Ok(Corner {
        point: p,
        t: None,
        carried: piece(k, &line, along)?,
        added: Some(piece(k, &on, t_on)?),
    })
}

/// `curve` over `ivl` offset `distance` along `s` (over `dom`) to `side` ([`geodesic_offset`]),
/// within a tenth of `tol`: piece by piece between the curve's knots where it is at most once
/// differentiable (as many as its degree less one: a rational circle's quarters, a cubic fit's
/// Hermite joints), each piece interpolated on its own (an interpolating cubic does not converge
/// across a jump in the curve's second derivative), joined end to end on the curve's own
/// parameters.
#[allow(clippy::too_many_arguments)]
fn offset_by_pieces(
    k: &Kernel,
    s: &Surface,
    dom: &Extent2d,
    curve: &Curve,
    ivl: &Extent1d,
    distance: f64,
    side: Side,
    tol: f64,
) -> Result<Curve> {
    let mut breaks = vec![ivl.min()];
    // the knots of the curve's own form (a conic's are its rational quarters'); a kind with none
    // to read has no joints
    if let (Ok((knots, mults)), Ok(degree)) = (curve.knots(k, Some(ivl)), curve.degree()) {
        for (kn, m) in knots.into_iter().zip(mults) {
            // where the curve is at most once differentiable: an interpolating cubic converges
            // to it only on either side
            if kn > ivl.min() && kn < ivl.max() && m + 1 >= degree {
                breaks.push(kn);
            }
        }
    }
    breaks.push(ivl.max());
    let mut pieces: Vec<BSplineCurve> = Vec::new();
    for w in breaks.windows(2) {
        let [a, z] = w else { continue };
        let off = geodesic_offset(
            k,
            s,
            dom,
            curve,
            &Extent1d::from_raw(*a, *z),
            distance,
            side,
            0.1 * tol,
        )?;
        #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
        if !(off.worst <= 0.1 * tol) {
            // the offset is not within a tenth of the tolerance
            return Err(SolidError::NotConverged {
                operation: OP,
                iterations: u32::try_from(off.stations).unwrap_or(u32::MAX),
            });
        }
        let CurveKind::BSpline(piece) = off.curve.kind() else {
            return Err(unsupported("a geodesic offset that is not a B-spline"));
        };
        pieces.push(piece.clone());
    }
    match pieces.len() {
        1 => pieces
            .pop()
            .map(Curve::from)
            .ok_or_else(|| unsupported("an offset of no piece")),
        _ => Ok(Curve::from(BSplineCurve::create_by_joining(
            &mut pieces,
            None,
        )?)),
    }
}

/// The outer loop `outer` grown on surface `on` past its use `at`, moved `distance` (module
/// docs): its curves in loop order and the new ones among them. `left`: the face lies to the
/// loop's left about `own`'s normal (`own` the face's surface, `whole` its box).
#[allow(clippy::too_many_arguments)]
fn trimmed(
    k: &Kernel,
    on: &Surface,
    own: &Surface,
    whole: &Extent2d,
    outer: &[Use],
    at: usize,
    distance: f64,
    left: bool,
    tol: f64,
) -> Result<Trim> {
    let dom = on.natural_uv_domain_with_nurb(k)?;
    let n = outer.len();
    let picked = outer
        .get(at)
        .cloned()
        .ok_or_else(|| SolidError::invalid_input(OP, "the picked edge"))?;
    let round: Vec<Use> = outer
        .iter()
        .cycle()
        .skip(at + 1)
        .take(n - 1)
        .cloned()
        .collect();
    let after = round
        .first()
        .cloned()
        .ok_or_else(|| SolidError::invalid_input(OP, "the edge after"))?;
    let before = round
        .last()
        .cloned()
        .ok_or_else(|| SolidError::invalid_input(OP, "the edge before"))?;

    // outward: away from the face, across the loop's run; about `on`'s normal, which may face
    // the other way from `own`'s
    let middle = middle_of(k, Some(&picked))?;
    let flip = normal_at(k, on, &dom, middle)?.dot(normal_at(k, own, whole, middle)?) < 0.0;
    // to the right of the run where the face lies to its left; the run is the curve's own
    // direction where the use runs along it
    let right_of_curve = left == picked.same;
    let side = if right_of_curve == flip {
        Side::Left
    } else {
        Side::Right
    };
    let ivl = picked.interval;
    let moved = offset_by_pieces(k, on, &dom, &picked.curve, &ivl, distance, side, tol)?;
    // the moved edge's parameters at the loop's start and end of it, and the loop's sense on it
    let (t_start, t_end, sense) = if picked.same {
        (ivl.min(), ivl.max(), 1.0)
    } else {
        (ivl.max(), ivl.min(), -1.0)
    };
    // the moved edge's ends and its directions there, as the geodesics reach them (not through
    // the offset's fit)
    let end = |t: f64| geodesic_end(k, on, &dom, &picked.curve, t, distance, side, 0.1 * tol);
    let ((m0, d0), (m1, d1)) = (end(t_start)?, end(t_end)?);
    let (v0, v1) = (picked.start(k)?, picked.end(k)?);
    let c0 = corner(
        k,
        on,
        &dom,
        v0,
        before.direction(k, true)?,
        &moved,
        (m0, t_start),
        d0 * -sense,
        REACH * distance,
        tol,
    )?;
    let c1 = corner(
        k,
        on,
        &dom,
        v1,
        -after.direction(k, false)?,
        &moved,
        (m1, t_end),
        d1 * sense,
        REACH * distance,
        tol,
    )?;
    let (a, z) = (c0.t.unwrap_or(t_start), c1.t.unwrap_or(t_end));
    // the corners in the loop's order along the moved edge
    if (z - a) * sense <= 0.0 {
        return Err(unsupported(
            "the neighbours meet the moved edge the other way round",
        ));
    }
    let mut piece = moved;
    let mut span = Extent1d::from_raw(a.min(z), a.max(z));
    piece.trim(k, &mut span, TrimMode::Silent)?;

    let mut fresh = vec![piece.copy(k)?];
    let mut new_outer: Vec<NewCurve> = Vec::new();
    // the edges from the one after the picked one round to the one before it, kept
    let last = round.len().saturating_sub(1);
    for u in round.iter().take(last).skip(1) {
        new_outer.push(NewCurve {
            from: Some(u.edge),
            curve: u.curve.copy(k)?,
            orientation: u.orientation(),
        });
    }
    // the edge before, carried to the first corner
    if is_straight(&before.curve, tol)? && is_straight(&c0.carried, tol)? {
        let mut c = segment(before.start(k)?, c0.point)?;
        c.from = Some(before.edge);
        fresh.push(c.curve.copy(k)?);
        new_outer.push(c);
    } else {
        new_outer.push(NewCurve {
            from: Some(before.edge),
            curve: before.curve.copy(k)?,
            orientation: before.orientation(),
        });
        fresh.push(c0.carried.copy(k)?);
        new_outer.push(NewCurve {
            from: None,
            curve: c0.carried,
            orientation: OrientType::Same,
        });
    }
    // the moved edge carried back from its start to the first corner, run toward it
    if let Some(added) = c0.added {
        fresh.push(added.copy(k)?);
        new_outer.push(NewCurve {
            from: None,
            curve: added,
            orientation: OrientType::Opposite,
        });
    }
    new_outer.push(NewCurve {
        from: Some(picked.edge),
        curve: piece,
        orientation: picked.orientation(),
    });
    if let Some(added) = c1.added {
        fresh.push(added.copy(k)?);
        new_outer.push(NewCurve {
            from: None,
            curve: added,
            orientation: OrientType::Same,
        });
    }
    // the edge after, carried back from the last corner
    if is_straight(&after.curve, tol)? && is_straight(&c1.carried, tol)? {
        let mut c = segment(c1.point, after.end(k)?)?;
        c.from = Some(after.edge);
        fresh.push(c.curve.copy(k)?);
        new_outer.push(c);
    } else {
        fresh.push(c1.carried.copy(k)?);
        new_outer.push(NewCurve {
            from: None,
            curve: c1.carried,
            orientation: OrientType::Opposite,
        });
        new_outer.push(NewCurve {
            from: Some(after.edge),
            curve: after.curve.copy(k)?,
            orientation: after.orientation(),
        });
    }
    Ok(Trim {
        outer: new_outer,
        fresh,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::math::det;
    use crate::nurbs::math::CPoint;
    use crate::primitive::api_curves::{create_arc, create_line_segment};
    use crate::surface::cone::Cone;
    use crate::surface::surface::p2::SurfaceKind;
    use crate::topology::brep::side_extend::on_edge;

    const TOL: f64 = 1e-6;
    const PI: f64 = std::f64::consts::PI;

    /// The surface of the half cylinder of radius 10 about z, from (10, 0) over (0, 10) to
    /// (-10, 0) (u 0 to 180 degrees), 20 high (v 0 to 20); as its exact B-spline form with
    /// `spline`.
    /// [`half_cylinder`] about the axis through (`x0`, 0).
    fn half_cylinder_at(k: &Kernel, spline: bool, x0: f64) -> Surface {
        let pl = Axis2Placement::new(Vec3::new(x0, 0.0, 0.0), Vec3::X, Vec3::Y);
        let mut c = Cone::create_canonical(k, &pl, 10.0, 10.0, 20.0, false, false).unwrap();
        c.adjust_step_uv_domain(k, &Extent2d::from_bounds(0.0, 0.0, 180.0, 20.0))
            .unwrap();
        let s = Surface::from(c);
        if spline {
            let form = crate::blend::fillet_section::station::as_b_spline(k, &s)
                .unwrap()
                .unwrap()
                .into_owned();
            Surface::from(form)
        } else {
            s
        }
    }

    fn line(a: [f64; 3], b: [f64; 3]) -> Curve {
        Curve::from(
            create_line_segment(Point3::new(a[0], a[1], a[2]), Point3::new(b[0], b[1], b[2]))
                .unwrap(),
        )
    }

    /// The top of the trim at height `h` (the plane z = h): the half circle from (10, 0, h)
    /// over (0, 10, h) to (-10, 0, h).
    fn flat_top(h: f64) -> Curve {
        flat_top_at(h, 0.0)
    }

    /// [`flat_top`] about the axis through (`x0`, 0).
    fn flat_top_at(h: f64, x0: f64) -> Curve {
        Curve::from(create_arc(Point3::new(x0, 0.0, h), 10.0, 0.0, 180.0).unwrap())
    }

    /// The top of the trim by the plane through (0, 0, 15) with normal (0, 0.5, 1): the half
    /// ellipse z = 15 - y / 2 on the cylinder, from (10, 0, 15) over (0, 10, 10) to
    /// (-10, 0, 15). Exactly: the half circle's rational quadratic net (two quarters, middle
    /// weights 1 / sqrt 2) mapped by the affine z = 15 - y / 2, which maps the curve with it.
    fn slanted_top() -> Curve {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let p = |x: f64, y: f64, wt: f64| CPoint {
            x: x * wt,
            y: y * wt,
            z: (15.0 - 0.5 * y) * wt,
            w: wt,
        };
        let net = [
            p(10.0, 0.0, 1.0),
            p(10.0, 10.0, w),
            p(0.0, 10.0, 1.0),
            p(-10.0, 10.0, w),
            p(-10.0, 0.0, 1.0),
        ];
        Curve::from(
            BSplineCurve::from_data(3, 4, 7, 2, &net, &[0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0])
                .unwrap(),
        )
    }

    /// The half cylinder's face below `top` (running from (10, 0, h) to (-10, 0, h)), on the
    /// whole surface of [`half_cylinder`]: the bottom half circle, the side up x = -10, the top
    /// back, the side down x = 10. Built as the extension builds its faces, and checked valid.
    fn trimmed_face(k: &mut Kernel, spline: bool, top: Curve, h: f64) -> (Brep, FaceId) {
        trimmed_face_at(k, spline, top, h, 0.0)
    }

    /// [`trimmed_face`] about the axis through (`x0`, 0) (`top` placed there too).
    fn trimmed_face_at(
        k: &mut Kernel,
        spline: bool,
        top: Curve,
        h: f64,
        x0: f64,
    ) -> (Brep, FaceId) {
        let surface = half_cylinder_at(k, spline, x0);
        let domain = surface.natural_uv_domain_with_nurb(k).unwrap();
        let curve = |c: Curve, o: OrientType| NewCurve {
            from: None,
            curve: c,
            orientation: o,
        };
        let g = Grown {
            surface,
            domain,
            counts: vec![4],
            curves: vec![
                curve(flat_top_at(0.0, x0), OrientType::Same),
                curve(
                    line([x0 - 10.0, 0.0, 0.0], [x0 - 10.0, 0.0, h]),
                    OrientType::Same,
                ),
                curve(top, OrientType::Opposite),
                curve(
                    line([x0 + 10.0, 0.0, h], [x0 + 10.0, 0.0, 0.0]),
                    OrientType::Same,
                ),
            ],
            tol: TOL,
        };
        let mut b = new_brep(k, USE_DEFAULT, USE_DEFAULT).unwrap();
        b.set_tolerance(TOL);
        let built = build_into(k, &mut b, g).unwrap();
        assert!(
            check_brep_with_keys(k, &mut b, CheckLevel::Level2, &notify_ref)
                .unwrap()
                .is_valid()
        );
        (b, built.face)
    }

    /// The edge of `b` through `p`.
    fn edge_at(k: &Kernel, b: &Brep, p: [f64; 3]) -> EdgeId {
        let p = Point3::new(p[0], p[1], p[2]);
        *b.edge_list()
            .iter()
            .find(|&&e| on_edge(k, b, e, p, 1e-6))
            .expect("an edge through the point")
    }

    fn area(k: &Kernel, out: &mut TrimExtension) -> f64 {
        crate::mass::integrator::properties::face_area(k, &mut out.brep, out.face, 1e-10).unwrap()
    }

    fn kind(out: &TrimExtension) -> SurfaceKind {
        out.brep
            .face(out.face)
            .unwrap()
            .surface
            .as_ref()
            .unwrap()
            .kind()
            .clone()
    }

    fn top_z(b: &Brep) -> f64 {
        b.vertex_list()
            .iter()
            .map(|&v| b.vertex(v).unwrap().point.z)
            .fold(f64::NEG_INFINITY, f64::max)
    }

    /// The half cylinder cut flat at z = 15 (its surface 20 high), the top moved up 5: the
    /// moved top is the half circle at z = 20, the sides lengthened. One face, still on the
    /// cylinder, of area pi 10 20 = 200 pi (the half cylinder's pi r h), four edges.
    #[test]
    fn a_half_cylinder_cut_flat_grows_up_its_cylinder() {
        let mut k = Kernel::default();
        let (b, f) = trimmed_face(&mut k, false, flat_top(15.0), 15.0);
        let top = edge_at(&k, &b, [0.0, 10.0, 15.0]);
        let mut out = extend_trim_on_surface(&mut k, &b, f, top, 5.0, Continuity::Natural).unwrap();
        assert!(matches!(kind(&out), SurfaceKind::Cone(_)));
        let a = area(&k, &mut out);
        assert!((a - 200.0 * PI).abs() < 1e-6 * 200.0 * PI, "{a}");
        assert!((top_z(&out.brep) - 20.0).abs() < 1e-6);
        assert_eq!(out.brep.edge_list().len(), 4);
        assert!(out.added.is_empty());
        // the moved top is the half circle at z = 20, the sides lengthened
        for p in [[0.0, 10.0, 20.0], [10.0, 0.0, 17.5], [-10.0, 0.0, 17.5]] {
            edge_at(&k, &out.brep, p);
        }
    }

    /// Cut at z = 18 and moved up 5, the top passes the surface's own top (z = 20): the cylinder
    /// is continued past it, along its rulings, which is the cylinder itself for every
    /// continuity. Natural, Tangent and Curvature each give one face on the cylinder 23 high:
    /// 230 pi. So does the cylinder's exact B-spline form, continued by its own net (straight
    /// across that side, its rows' every continuation the same line).
    #[test]
    fn a_cylinder_continued_along_its_rulings_is_the_same_every_way() {
        let mut k = Kernel::default();
        for spline in [false, true] {
            let (b, f) = trimmed_face(&mut k, spline, flat_top(18.0), 18.0);
            let top = edge_at(&k, &b, [0.0, 10.0, 18.0]);
            for how in [
                Continuity::Natural,
                Continuity::Tangent,
                Continuity::Curvature,
            ] {
                let mut out = extend_trim_on_surface(&mut k, &b, f, top, 5.0, how)
                    .unwrap_or_else(|e| panic!("{spline} {how:?}: {e:?}"));
                let a = area(&k, &mut out);
                assert!(
                    (a - 230.0 * PI).abs() < 1e-6 * 230.0 * PI,
                    "{spline} {how:?}: {a}"
                );
                assert!((top_z(&out.brep) - 23.0).abs() < 1e-6, "{spline} {how:?}");
                assert_eq!(out.brep.edge_list().len(), 4, "{spline} {how:?}");
                if !spline {
                    assert!(matches!(kind(&out), SurfaceKind::Cone(_)), "{how:?}");
                }
            }
        }
    }

    /// The half cylinder cut by the plane through (0, 0, 15) with normal (0, 0.5, 1), its slanted
    /// top moved up 5 across the cylinder. Unrolled (s = 10 theta along the arc, z up) the top
    /// is z(s) = 15 - 5 sin(s / 10), s from 0 to 10 pi, and the cylinder is developable, so the
    /// moved top is its parallel curve 5 away: each of its points 5 from the old top, on the
    /// cylinder. Its ends lie inside the strip, at s = sqrt 5 and 10 pi - sqrt 5 (z' = -+1/2 at
    /// the ends: the normal (1, 2) / sqrt 5 there), z = 15 + 2 sqrt 5, so it is carried on along
    /// its end tangent (slope -+1/2) to the sides s = 0 and 10 pi, at z = 15 + 2.5 sqrt 5 =
    /// 20.590 (past the surface's top: the cylinder continued, itself every way). Area: under
    /// the old top 150 pi - 100, plus the band 5 L - (5^2 / 2) 2 atan(1/2) (L the old top's
    /// length, the band's inner side turning 2 atan(1/2) toward it), less the two pieces of the
    /// band past the strip's sides (15 sqrt 5 + 5 each) and plus the two pieces under the carried
    /// ends (15 sqrt 5 + 11.25 each): 150 pi - 100 + 5 L - 25 atan(1/2) + 12.5 = 538.6269.
    #[test]
    fn a_slanted_cut_grows_its_ellipse_up_the_cylinder() {
        let mut k = Kernel::default();
        let (b, f) = trimmed_face(&mut k, false, slanted_top(), 15.0);
        let top = edge_at(&k, &b, [0.0, 10.0, 10.0]);
        // L = 10 int_0^pi sqrt(1 + cos^2(t) / 4) dt: the integrand is smooth and pi-periodic, so
        // the trapezoid rule over its period is exact to rounding
        let n = 256;
        let length = (0..n)
            .map(|i| {
                let c = det::cos(PI * f64::from(i) / f64::from(n));
                (1.0 + 0.25 * c * c).sqrt()
            })
            .sum::<f64>()
            * 10.0
            * PI
            / f64::from(n);
        let want = 150.0 * PI - 100.0 + 5.0 * length - 25.0 * det::atan(0.5) + 12.5;
        let corner = 15.0 + 2.5 * 5f64.sqrt();
        for how in [
            Continuity::Natural,
            Continuity::Tangent,
            Continuity::Curvature,
        ] {
            let mut out = extend_trim_on_surface(&mut k, &b, f, top, 5.0, how)
                .unwrap_or_else(|e| panic!("{how:?}: {e:?}"));
            assert!(matches!(kind(&out), SurfaceKind::Cone(_)), "{how:?}");
            let a = area(&k, &mut out);
            assert!((a - want).abs() < 1e-6 * want, "{how:?}: {a} vs {want}");
            // the moved top, two pieces carried along its end tangents, the sides lengthened
            // to them, the bottom
            assert_eq!(out.added.len(), 2, "{how:?}");
            assert_eq!(out.brep.edge_list().len(), 6, "{how:?}");
            for x in [10.0, -10.0] {
                let at = Point3::new(x, 0.0, corner);
                assert!(
                    out.brep
                        .vertex_list()
                        .iter()
                        .any(|&v| (out.brep.vertex(v).unwrap().point - at).length() < 1e-6),
                    "{how:?}: no corner at {at:?}"
                );
            }
            // each point of the moved top on the cylinder and 5 from the old top, unrolled
            let moved = out
                .edges
                .iter()
                .find(|(old, _)| *old == top)
                .map(|(_, new)| *new)
                .unwrap();
            let edge = out.brep.edge(moved).unwrap();
            let c = edge.curve.as_ref().unwrap();
            for i in 0..=64 {
                let p = c
                    .evaluate_point(&k, edge.interval.evaluate(f64::from(i) / 64.0))
                    .unwrap();
                assert!((det::hypot(p.x, p.y) - 10.0).abs() < 1e-6, "{how:?}: {p:?}");
                let s = 10.0 * det::atan2(p.y, p.x);
                // the foot on z(t) = 15 - 5 sin(t / 10): (t - s) + (z(t) - z) z'(t) = 0
                let mut t = s;
                for _ in 0..50 {
                    let (zt, d1, d2) = (
                        15.0 - 5.0 * det::sin(t / 10.0),
                        -0.5 * det::cos(t / 10.0),
                        0.05 * det::sin(t / 10.0),
                    );
                    let g = (t - s) + (zt - p.z) * d1;
                    let dg = 1.0 + d1 * d1 + (zt - p.z) * d2;
                    t -= g / dg;
                }
                let gap = det::hypot(t - s, 15.0 - 5.0 * det::sin(t / 10.0) - p.z);
                assert!((gap - 5.0).abs() < 1e-6, "{how:?}: {p:?} is {gap} away");
            }
        }
    }

    /// The flat cut's side x = 10 (a ruling, u = 0 of the surface) moved 5 round the axis: the
    /// bottom and top half circles carried on round it (their geodesics) to meet it, the surface
    /// continued past its side u = 0 (round the axis Natural is the cylinder itself; Tangent and
    /// Curvature its own run-off, a straight extrusion of the mirrored arc, still developable).
    /// In each the face gains the strip 5 across and 15 high: 150 pi + 75, one face, the half
    /// circles kept and a piece round the axis added to each.
    #[test]
    fn a_side_moved_round_the_axis_adds_its_strip() {
        let mut k = Kernel::default();
        let (b, f) = trimmed_face(&mut k, false, flat_top(15.0), 15.0);
        let side = edge_at(&k, &b, [10.0, 0.0, 7.5]);
        let want = 150.0 * PI + 75.0;
        for how in [
            Continuity::Natural,
            Continuity::Tangent,
            Continuity::Curvature,
        ] {
            let mut out = extend_trim_on_surface(&mut k, &b, f, side, 5.0, how)
                .unwrap_or_else(|e| panic!("{how:?}: {e:?}"));
            let a = area(&k, &mut out);
            assert!((a - want).abs() < 1e-6 * want, "{how:?}: {a} vs {want}");
            // the half circles kept, each with its carried piece round the axis added
            assert_eq!(out.brep.edge_list().len(), 6, "{how:?}");
            assert_eq!(out.added.len(), 2, "{how:?}");
        }
        // Natural: still the cylinder, the moved side the ruling at angle -1/2 radian
        let out = extend_trim_on_surface(&mut k, &b, f, side, 5.0, Continuity::Natural).unwrap();
        assert!(matches!(kind(&out), SurfaceKind::Cone(_)));
        let at = [10.0 * det::cos(0.5), -10.0 * det::sin(0.5), 7.5];
        edge_at(&k, &out.brep, at);
    }

    /// Far from the origin (229 m along x) and far out (a kilometre up), the flat cut grows as at
    /// the origin: 200 pi there; 10 pi (15 + 1e6) a kilometre up. And just past the tolerance
    /// (1e-4): 10 pi 15.0001.
    #[test]
    fn far_out_far_away_and_short_distances_grow_as_near_ones() {
        let mut k = Kernel::default();
        let x0 = 229_000.0;
        let (b, f) = trimmed_face_at(&mut k, false, flat_top_at(15.0, x0), 15.0, x0);
        let top = edge_at(&k, &b, [x0, 10.0, 15.0]);
        let mut out = extend_trim_on_surface(&mut k, &b, f, top, 5.0, Continuity::Natural).unwrap();
        let a = area(&k, &mut out);
        assert!((a - 200.0 * PI).abs() < 1e-6 * 200.0 * PI, "{a}");

        let (b, f) = trimmed_face(&mut k, false, flat_top(15.0), 15.0);
        let top = edge_at(&k, &b, [0.0, 10.0, 15.0]);
        for (d, want) in [(1e6, 10.0 * PI * (15.0 + 1e6)), (1e-4, 10.0 * PI * 15.0001)] {
            let mut out = extend_trim_on_surface(&mut k, &b, f, top, d, Continuity::Natural)
                .unwrap_or_else(|e| panic!("{d}: {e:?}"));
            let a = area(&k, &mut out);
            assert!((a - want).abs() < 1e-6 * want, "{d}: {a} vs {want}");
            assert!(
                (top_z(&out.brep) - (15.0 + d)).abs() < 1e-6 * (15.0 + d),
                "{d}"
            );
        }
    }

    /// Moved 25 up, past the slanted top's radius of curvature on the cylinder (unrolled,
    /// z'' = sin(s / 10) / 20 is 1/20 at its middle, where z' = 0: the radius is 20), the top's
    /// offset folds over itself: refused with that reason. A plane's trim is not this route's.
    #[test]
    fn an_offset_that_folds_and_a_plane_are_refused() {
        let mut k = Kernel::default();
        let (b, f) = trimmed_face(&mut k, false, slanted_top(), 15.0);
        let top = edge_at(&k, &b, [0.0, 10.0, 10.0]);
        match extend_trim_on_surface(&mut k, &b, f, top, 25.0, Continuity::Natural) {
            Err(SolidError::InvalidInput { reason, .. }) => {
                assert!(reason.contains("folds over itself"), "{reason}");
            }
            other => panic!("{other:?}"),
        }
        let plane =
            crate::primitive::api_primitives::create_plane(&mut k, Point3::ZERO, 9.0, 8.0).unwrap();
        let pf = *plane.face_list().first().unwrap();
        let pe = *plane.edge_list().first().unwrap();
        assert!(matches!(
            extend_trim_on_surface(&mut k, &plane, pf, pe, 5.0, Continuity::Natural),
            Err(SolidError::Unsupported { .. })
        ));
        for d in [0.0, -1.0, f64::NAN] {
            assert!(matches!(
                extend_trim_on_surface(&mut k, &b, f, top, d, Continuity::Natural),
                Err(SolidError::InvalidInput { .. })
            ));
        }
    }
}
