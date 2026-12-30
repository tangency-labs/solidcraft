//! (not in the fork, solidcraft#43144) The curvature fillets beside a flat face, told by their
//! shape.
//!
//! The section of a curvature-continuous fillet is no circle, so
//! [`identify_along`](super::identify_along) reads no radius off it, and one read from a file has
//! no definition either: it can not be taken off and put back, and the flat left it behind on a
//! strip of wall. It is known here by what makes it a fillet ([`curvature_fillet`]): it joins the
//! flat to a wall parallel to the move, as far down the wall as in from it, stays level with the flat
//! there by a bound on the whole line ([`level_over`]), and bends as they do along both contact
//! lines, by a proof over each whole line ([`bends_as_support`], from the net's own rows there;
//! [`g2_all_along`] for a straight line that is none of the net's). A chamfer, an arc
//! or a spline that somebody drew into the flat meets one of the two with a jump and is left to
//! the caller. No section is made again: the surface is moved as it is
//! ([`slide_with_curvature_fillets`](super::slide_with_curvature_fillets)), on an outside corner as
//! on an inside one.

use super::slide::{is_upright, on_the_plane, rolled_on};
use super::{consumed, face_across, face_edges, holes, OP};
use crate::blend::fillet_section::definition_box::definition_enclosable;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::geom::vector3d::Vec3;
use crate::kernel::Kernel;
use crate::math::EFF_ZERO;
use crate::nurbs::b_spline_surface::p1::SurfParamType;
use crate::nurbs::crv_basic::Curve as NurbsCurve;
use crate::nurbs::knots::Side;
use crate::nurbs::math::NOW;
use crate::offset::offset_executive::overhang::points_on_plane;
use crate::offset::offset_executive::spurs::hull;
use crate::query::tangent_edge::{bends_as_support, g2_all_along, Support, G2};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::{edge, Brep, EdgeId, FaceId};

/// The largest angle between a curvature fillet's normal and its neighbour's along a contact line,
/// and the largest jump between their curvatures as a share of one over the fillet's size: the half
/// degree by which SolidCraft calls an edge smooth and its faces alike in curvature. An arc of the
/// fillet's size jumps by the whole.
const ALIKE: f64 = 0.5 * crate::math::PI / 180.0;

/// The largest share of the larger curvature that [`bends_as_beside`] lets the two differ by,
/// however long the edge: under the whole, by which an arc differs from a flat face.
const MOST_ALIKE: f64 = 0.5;

/// The shares of an edge its places are read at.
const PLACES: [f64; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];

/// The most pieces of a contact line [`level_over`] bounds before it is left unproved. A line that is
/// level takes one, and one that strays from it by nearly the tolerance a few.
const MAX_PIECES: usize = 256;

/// The straight move of the flat face `f` of `b` out of the body by `distance`, into it where that is
/// negative; `None` for a face on another surface.
///
/// # Errors
///
/// Those of the topology queries.
pub fn straight_move(b: &Brep, f: FaceId, distance: f64) -> Result<Option<Vec3>> {
    Ok(consumed::plane(b, f)?.map(|p| p.normal * distance))
}

/// Whether curvature fillets lie beside the flat face `picked` of `b`, moved by the part of `by`
/// along its normal ([`curvature_fillet`]), and if so whether the moved plane still crosses every
/// one of them: there the flat moved without them can end on each, trimming it, where past one that
/// fillet is left on a strip of wall. `None` where there are none, or the face is no plane or does
/// not leave it.
///
/// # Errors
///
/// A cancellation; those of the topology queries.
pub fn curvature_fillets_beside(
    k: &Kernel,
    b: &mut Brep,
    picked: FaceId,
    by: Vec3,
) -> Result<Option<bool>> {
    let Some((along, reach)) = off_its_plane(b, picked, by)? else {
        return Ok(None);
    };
    let fillets = curvature_fillets(k, b, picked, along, reach)?;
    let past = reach.abs() + b.tolerance();
    let crossed = |far: f64| far * reach.signum() > past;
    Ok((!fillets.is_empty()).then(|| fillets.iter().all(|&(_, far)| crossed(far))))
}

/// The part of `by` along the normal of the flat face `f`: its outward normal, and how far along it,
/// negative into the body. `None` where the face is no plane or does not leave it.
pub(super) fn off_its_plane(b: &Brep, f: FaceId, by: Vec3) -> Result<Option<(Vec3, f64)>> {
    let Some(plane) = consumed::plane(b, f)? else {
        return Ok(None);
    };
    let reach = plane.normal.dot(by);
    if !reach.is_finite() || reach.abs() <= b.tolerance() {
        return Ok(None);
    }
    Ok(Some((plane.normal, reach)))
}

/// The curvature fillets beside the flat face `picked` moved `reach` along the unit vector `along`
/// ([`curvature_fillet`]), each once with the height of its far contact line along `along`. A face
/// that cannot be read is none.
///
/// # Errors
///
/// A cancellation; those of the topology queries.
pub(super) fn curvature_fillets(
    k: &Kernel,
    b: &mut Brep,
    picked: FaceId,
    along: Vec3,
    reach: f64,
) -> Result<Vec<(FaceId, f64)>> {
    let mut found: Vec<(FaceId, f64)> = Vec::new();
    for e in face_edges(b, picked)? {
        k.check_cancelled(OP)?;
        if !edge::is_manifold(b, e)? {
            continue;
        }
        let Some(beside) = face_across(b, e, picked)? else {
            continue;
        };
        if beside == picked || found.iter().any(|&(f, _)| f == beside) {
            continue;
        }
        match curvature_fillet(k, b, [picked, beside], e, along, reach) {
            Ok(Some(far)) => found.push((beside, far)),
            Err(e) if e.is_cancelled() => return Err(e),
            Ok(None) | Err(_) => {}
        }
    }
    Ok(found)
}

/// Whether a face of `b` but `taken` is on a spline net that runs into the plane of the flat face
/// `picked` along its own border ([`runs_into_along_its_border`]) and has no edge on a face lying in that
/// plane ([`on_the_plane`]): a piece of a curvature fillet whose foot a slot took away, on an inside
/// corner or an outside one. It is none of [`curvature_fillets`], and a move of `picked` that takes the
/// faces `taken` along would leave it where it is, as [`fillet_cut_free`](super::fillet_cut_free) says
/// of a round one. The bend at the border is not asked: a spline drawn into the plane counts too, and
/// only stops that move. `false` for a face that is no plane. A face that cannot be read is none.
///
/// # Errors
///
/// A cancellation; those of the topology queries.
pub(super) fn curvature_fillet_cut_free(
    k: &Kernel,
    b: &Brep,
    picked: FaceId,
    taken: &[FaceId],
) -> Result<bool> {
    let Some(flat) = consumed::plane(b, picked)? else {
        return Ok(false);
    };
    let tol = b.tolerance();
    for &f in b.face_list() {
        k.check_cancelled(OP)?;
        if f == picked || taken.contains(&f) {
            continue;
        }
        let Some(surface) = b.face(f)?.surface.as_ref() else {
            continue;
        };
        if !matches!(surface.kind(), SurfaceKind::BSpline(_)) {
            continue;
        }
        // (a round one held as a net: `fillet_cut_free` tells of it)
        let free = || -> Result<bool> {
            let plane = [flat.origin, flat.normal];
            Ok(runs_into_along_its_border(k, surface, plane, tol)?
                && rolled_on(k, b, f, tol)?.is_none()
                && !on_the_plane(k, b, f, flat, tol)?)
        };
        match free() {
            Ok(true) => return Ok(true),
            Err(e) if e.is_cancelled() => return Err(e),
            Ok(false) | Err(_) => {}
        }
    }
    Ok(false)
}

/// Whether one border of the net `surface` lies on the plane through `on` with the unit normal
/// `normal`, all of it within `tol` ([`level_over`]), and the net is smooth with the plane there
/// ([`ALIKE`], at [`PLACES`]) and leaves it towards the border across.
///
/// # Errors
///
/// Those of the evaluations and of taking the border off the net.
fn runs_into_along_its_border(
    k: &Kernel,
    surface: &Surface,
    [on, normal]: [Vec3; 2],
    tol: f64,
) -> Result<bool> {
    let whole = surface.natural_uv_domain_with_nurb(k)?;
    for param in [SurfParamType::U, SurfParamType::V] {
        let at = |across: f64, share: f64| {
            if param == SurfParamType::U {
                whole.evaluate(across, share)
            } else {
                whole.evaluate(share, across)
            }
        };
        let is_on = |across: f64| -> Result<bool> {
            let p = surface.evaluate_point(k, at(across, 0.5))?;
            Ok(normal.dot(p - on).abs() <= tol)
        };
        for (here, across) in [(0.0, 1.0), (1.0, 0.0)] {
            // (a net with both borders there lies in the plane, or bulges over it: no fillet)
            if !is_on(here)? || is_on(across)? {
                continue;
            }
            let place = at(here, 0.5);
            let iso = if param == SurfParamType::U {
                place.x
            } else {
                place.y
            };
            let row = surface
                .create_iso_parametric_curve(k, param, iso, EFF_ZERO, None, false)?
                .curve;
            let level = level_over(k, &row, &row.natural_interval(), [on, normal], tol)?;
            if level.is_none_or(|height| height.abs() > tol) {
                continue;
            }
            let mut smooth = true;
            for share in PLACES {
                let n = surface.evaluate_normal(k, at(here, share), Side::Left, Side::Left)?;
                // (where the net has no normal it is given as zero)
                smooth &= n.cross(normal).length() <= ALIKE && n.dot(normal).abs() > 0.5;
            }
            if smooth {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether `f`, the face beside the flat face `picked` along `rail`, is a curvature fillet between it
/// and a wall parallel to the move: the height along `along` of its other contact line, `None`
/// for any other face. That line runs level with the flat, which is proved over the whole of it
/// ([`level_over`]), as far from it as `rail` is from the wall, and along the whole of both lines the
/// fillet bends as the face it runs into ([`bends_as_beside`]). What its ends run into is not asked
/// here: they must slide too.
///
/// How far `rail` is from a flat wall is proved over all of it as well. From a round wall it is read at
/// five places: that distance is not linear in the point, so no hull bounds it without cutting the
/// rail very fine. It only tells which shapes are called a fillet. Nothing is placed by it: the
/// face moves as it is, and that it runs smoothly into both sides is proved along the whole of both
/// lines.
///
/// # Errors
///
/// Those of the topology queries, the evaluations and the proofs; a cancellation.
fn curvature_fillet(
    k: &Kernel,
    b: &mut Brep,
    [picked, f]: [FaceId; 2],
    rail: EdgeId,
    along: Vec3,
    reach: f64,
) -> Result<Option<f64>> {
    let tol = b.tolerance();
    let Some(flat) = consumed::plane(b, picked)? else {
        return Ok(None);
    };
    if consumed::plane(b, f)?.is_some() {
        return Ok(None);
    }
    // A rolling ball's round that keeps its definition: its section is an arc by that, which jumps by
    // one over its radius. The proof from the net's rows does not read a definition, and the one for
    // two faces of any kind encloses it at every point.
    if b.face(f)?
        .surface
        .as_ref()
        .is_some_and(definition_enclosable)
    {
        return Ok(None);
    }
    for other in face_edges(b, f)? {
        if other == rail || !edge::is_manifold(b, other)? {
            continue;
        }
        let Some(wall) = face_across(b, other, f)?.filter(|&w| w != picked && w != f) else {
            continue;
        };
        let level = level_along(k, b, other, [flat.origin, along], tol)?;
        let Some(far) = level.filter(|h| h.abs() > tol) else {
            continue;
        };
        if !is_upright(k, b, wall, along, reach.abs(), tol)? {
            continue;
        }
        let flat_wall = consumed::plane(b, wall)?.is_some();
        let (set_back, support) = if let Some(w) = consumed::plane(b, wall)? {
            let off = level_along(k, b, rail, [w.origin, w.normal], tol)?;
            (off.map(f64::abs), on_plane(w))
        } else if let Some(c) = holes::cylinder_of(k, b, wall, tol)? {
            let off = along_edge(k, b, rail, tol, |p| (c.off_axis(p) - c.radius()).abs())?;
            let support = Support::Cylinder {
                origin: c.origin,
                axis: c.axis,
                radius: c.radius,
            };
            (off, support)
        } else {
            continue;
        };
        let size = far.abs();
        if set_back.is_none_or(|near| (near - size).abs() > tol) {
            continue;
        }
        if bends_as_beside(k, b, [f, picked], (rail, flat_wall), &on_plane(flat), size)?
            && bends_as_beside(k, b, [f, wall], (other, flat_wall), &support, size)?
        {
            return Ok(Some(far));
        }
    }
    Ok(None)
}

/// The height of the whole edge `e` over the plane through `on` with the unit normal `normal`
/// ([`level_over`]).
fn level_along(k: &Kernel, b: &Brep, e: EdgeId, plane: [Vec3; 2], tol: f64) -> Result<Option<f64>> {
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(None);
    };
    level_over(k, curve, &edge::interval(b, e)?, plane, tol)
}

/// The height of `curve` over the plane through `on` with the unit normal `normal`, where all of the
/// curve over `over` is proved to be at that one within `tol`; `None` where it is not.
///
/// A height is linear in the point, so no point of a piece of the curve is higher or lower than the
/// points whose convex hull holds the piece ([`hull`]: a spline's control points), however the part
/// stands. A piece whose hull reaches further is halved, which draws the hull in to the curve,
/// until all are proved or [`MAX_PIECES`] are read. The places read first ([`sampled`]) only turn
/// away at once a line that is not level. A line on the border of a spline net is read as the net's own
/// row there ([`border_row`]).
fn level_over(
    k: &Kernel,
    curve: &Curve,
    over: &Extent1d,
    [on, normal]: [Vec3; 2],
    tol: f64,
) -> Result<Option<f64>> {
    if let Some((row, across)) = border_row(k, curve, over)? {
        return level_over(k, &row, &across, [on, normal], tol);
    }
    let over = &evaluated_over(curve, over);
    let height = |p: Vec3| normal.dot(p - on);
    let Some(level) = sampled(k, curve, over, tol, height)? else {
        return Ok(None);
    };
    let at = on + normal * level;
    let mut left = vec![*over];
    for _ in 0..MAX_PIECES {
        let Some(piece) = left.pop() else {
            break;
        };
        k.check_cancelled(OP)?;
        let Some(points) = hull(k, curve, &piece)? else {
            return Ok(None);
        };
        if !points.is_empty() && points_on_plane(&points, at, normal, tol) {
            continue;
        }
        let (lo, middle, hi) = (piece.min(), piece.mid(), piece.max());
        // (a height that is no number is off the level)
        let may_be_level = lo < middle
            && middle < hi
            && (height(curve.evaluate_point(k, middle)?) - level).abs() <= tol;
        if !may_be_level {
            return Ok(None);
        }
        left.push(Extent1d::from_min_max(middle, hi));
        left.push(Extent1d::from_min_max(lo, middle));
    }
    Ok(left.is_empty().then_some(level))
}

/// The part of `over` that `curve` is evaluated on: a spline or a conic takes a parameter past its own
/// interval for that end, so over an edge's interval that is longer by a rounding it runs through the
/// same points, where a piece past the end has no hull. Any other curve is taken as asked.
fn evaluated_over(curve: &Curve, over: &Extent1d) -> Extent1d {
    let stops = !matches!(curve.kind(), CurveKind::Line(_))
        && curve
            .b_spline_base()
            .is_some_and(|base| !base.is_out_of_bounds_enabled());
    if !stops {
        return *over;
    }
    let whole = curve.natural_interval();
    Extent1d::from_min_max(whole.clamp_value(over.min()), whole.clamp_value(over.max()))
}

/// The line of a spline net that `curve` runs along over `over`, as a curve of its own, and the
/// interval of it that `curve` covers: for a curve on a surface that is straight in u and v, along
/// one of them exactly, and has no [`hull`]. That is one on the net's border, where a fillet's contact
/// lines lie: the box of its UV points, their error included, reaches past the net. `None` for any
/// other curve.
///
/// # Errors
///
/// Those of the evaluations and of taking the line off the net.
fn border_row(k: &Kernel, curve: &Curve, over: &Extent1d) -> Result<Option<(Curve, Extent1d)>> {
    let CurveKind::CrvOnSurf(on) = curve.kind() else {
        return Ok(None);
    };
    if !matches!(on.surface().kind(), SurfaceKind::BSpline(_)) || hull(k, curve, over)?.is_some() {
        return Ok(None);
    }
    let Some(uv) = on.uv_curve().bspline_part(k)? else {
        return Ok(None);
    };
    let Some(&[a, z]) = uv.gw_nurb().map(NurbsCurve::cpts) else {
        return Ok(None);
    };
    if a.w != NOW || z.w != NOW {
        return Ok(None);
    }
    let from = on.evaluate_uv_point(k, over.min())?;
    let to = on.evaluate_uv_point(k, over.max())?;
    let (param, at, ends) = if a.x == z.x {
        (SurfParamType::U, a.x, [from.y, to.y])
    } else if a.y == z.y {
        (SurfParamType::V, a.y, [from.x, to.x])
    } else {
        return Ok(None);
    };
    // (a spline surface gives its line as it is: the tolerance is for the other kinds)
    let made = on
        .surface()
        .create_iso_parametric_curve(k, param, at, EFF_ZERO, None, false)?;
    let whole = made.curve.natural_interval();
    // (past the net the surface has no point)
    let inside = ends.iter().all(|&t| whole.contains_value(t, 0.0));
    let [first, last] = ends;
    Ok(inside.then(|| (made.curve, Extent1d::from_min_max(first, last))))
}

/// What `read` gives along edge `e` ([`sampled`]).
fn along_edge(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    tol: f64,
    read: impl Fn(Vec3) -> f64,
) -> Result<Option<f64>> {
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(None);
    };
    sampled(k, curve, &edge::interval(b, e)?, tol, read)
}

/// What `read` gives on `curve` at the ends of `over` and three places between, where that is one
/// value within `tol`. It says nothing of the curve between them.
fn sampled(
    k: &Kernel,
    curve: &Curve,
    over: &Extent1d,
    tol: f64,
    read: impl Fn(Vec3) -> f64,
) -> Result<Option<f64>> {
    let mut value = None;
    for share in PLACES {
        let here = read(curve.evaluate_point(k, over.evaluate(share))?);
        let first = *value.get_or_insert(here);
        // (a value that is no number is none)
        let same = (here - first).abs() <= tol;
        if !same {
            return Ok(None);
        }
    }
    Ok(value)
}

/// The plane of a flat face as the surface a fillet runs into.
fn on_plane(p: consumed::Plane) -> Support {
    Support::Plane {
        origin: p.origin,
        normal: p.normal,
    }
}

/// Whether the fillet `f` of size `size` is proved to meet `beside`, the face on the other side of
/// its contact line `e`, smoothly and to bend as it does across the line all along it: both within
/// [`ALIKE`], of `1 / size` for the bend, whatever the edge's length. `beside` lies on `support`.
///
/// A fillet's contact line is a line of its net, and there the net's first rows tell
/// ([`bends_as_support`]). Any other line takes the proof for two faces of any kind
/// ([`g2_all_along`]), but only a line between two flat walls, `straight`: the cost of that proof grows
/// with the net's degrees and the turn of the line, to minutes round a boss. A turning line that is
/// none of the net's is not proved, and the fillet is left to the caller.
fn bends_as_beside(
    k: &Kernel,
    b: &mut Brep,
    [f, beside]: [FaceId; 2],
    (e, straight): (EdgeId, bool),
    support: &Support,
    size: f64,
) -> Result<bool> {
    // the proofs read both faces' UV curves: made where the body lacks them
    for face in [f, beside] {
        let _ = edge::uv_trim_curve_of_surface(k, b, e, Some(face))?;
    }
    if let Some(proved) = bends_as_support(k, b, e, f, support, ALIKE, ALIKE / size)? {
        return Ok(proved);
    }
    if !straight {
        return Ok(false);
    }
    // The proof takes a share of the larger curvature, or of one over the edge's length where both
    // are flatter. The face beside is straight across the line, so the jump is the fillet's own
    // bend there, and under a share of less than the whole only the length can let it pass: at
    // `ALIKE length / size` that is a jump of `ALIKE / size`, and at a smaller share a smaller one.
    let length = crate::mass::integrator::properties::edge_length(k, b, e, 1e-6)?;
    let jump = (ALIKE * length / size).min(MOST_ALIKE);
    Ok(g2_all_along(k, b, e, ALIKE, jump)? == Some(G2::Continuous))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::curve::crv_on_surf::CrvOnSurf;
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::nurbs::math::CPoint;
    use crate::nurbs::srf_basic::Surface as NurbSurface;

    /// The line `v = 1` of the net `S(t, v) = (-4 (1 - v)^3, 40 t, -b(t) v^3)`, its `y` along `y` and
    /// its `z` along `z`: `b = 4 - dip (4 u (1 - u))^3` with `u = 4 t` up to `t = 1/4`, and 4 from
    /// there. Of degree 6 with a knot at 1/4. `64 u^3 (1 - u)^3` has one Bernstein coefficient that is not 0,
    /// the middle one, `64 / C(6, 3) = 3.2`.
    fn far_line(dip: f64, [y, z]: [Vec3; 2]) -> Curve {
        let points = (0..=12_u8).map(|i| {
            let share = f64::from(i) / 6.0;
            let along = if i <= 6 {
                10.0 * share
            } else {
                10.0 + 30.0 * (share - 1.0)
            };
            let up = if i == 3 { 3.2 * dip - 4.0 } else { -4.0 };
            CPoint::from_point(y * along + z * up)
        });
        let knots = [[0.0; 7].as_slice(), &[0.25; 6], &[1.0; 7]].concat();
        let net = NurbsCurve::new(points.collect(), 6, knots).unwrap();
        Curve::from(BSplineCurve::from_nurb(net, 3, false))
    }

    /// A contact line 4 below the flat that comes up to 2 below it at `t = 1/8` is at 4 at all five
    /// places read, and is not level. One that is level is, and so is one that strays by 0.6 of the
    /// tolerance, whose control point strays by 1.92 of it: its halves tell. How the part stands
    /// changes none of it: upright, turned, and with the heights counted the other way.
    #[test]
    fn a_line_that_dips_between_the_places_read_is_not_level() {
        let k = Kernel::default();
        let whole = Extent1d::from_min_max(0.0, 1.0);
        let tol = 1e-3;
        let upright = [Vec3::Y, Vec3::Z];
        let turned = [
            Vec3::new(3.0, -6.0, 2.0) / 7.0,
            Vec3::new(2.0, 3.0, 6.0) / 7.0,
        ];
        for frame in [upright, turned] {
            for sense in [1.0, -1.0] {
                let normal = frame[1] * sense;
                let is_4_below = |level: Option<f64>| {
                    level.is_some_and(|height| (height + 4.0 * sense).abs() < 1e-12)
                };
                let level = |curve: &Curve| {
                    level_over(&k, curve, &whole, [Vec3::ZERO, normal], tol).unwrap()
                };
                let dipping = far_line(2.0, frame);
                let top = dipping.evaluate_point(&k, 0.125).unwrap();
                assert!((normal.dot(top) + 2.0 * sense).abs() < 1e-12, "{top:?}");
                let read = sampled(&k, &dipping, &whole, tol, |p| normal.dot(p)).unwrap();
                assert!(is_4_below(read), "{read:?}");
                assert_eq!(level(&dipping), None);
                assert!(is_4_below(level(&far_line(0.0, frame))));
                assert!(is_4_below(level(&far_line(0.6 * tol, frame))));
            }
        }
    }

    /// The line `v = 0` of a strip 3 wide standing on `row`, as a curve on that strip from `from` to
    /// `to` of its length.
    fn on_border(k: &Kernel, row: &Curve, side: Vec3, [from, to]: [f64; 2]) -> Curve {
        let net = row.b_spline_base().unwrap().gw_nurb().unwrap();
        let rows = net.cpts().iter().map(|p| {
            let at = |v: f64| CPoint::from_point(Vec3::new(p.x, p.y, p.z) + side * v);
            vec![at(0.0), at(3.0)]
        });
        let across = vec![0.0, 0.0, 1.0, 1.0];
        let strip = NurbSurface::new(rows.collect(), 6, 1, net.knots().to_vec(), across).unwrap();
        let strip = Surface::from(BSplineSurface::from_nurb(strip, false));
        let end = |u: f64| Vec3::new(u, 0.0, 0.0);
        let uv = BSplineCurve::create_line_segment(2, end(from), end(to)).unwrap();
        Curve::from(CrvOnSurf::new(k, Curve::from(uv), strip, None, 2).unwrap())
    }

    /// A contact line held as the border of its own face's net has no hull of its own. It is read off
    /// the net's border row, either way round and in part: level where the row is, and not where it
    /// dips.
    #[test]
    fn a_line_on_the_border_of_its_net_is_read_off_the_net() {
        let k = Kernel::default();
        let frame = [Vec3::Y, Vec3::Z];
        let level = |curve: &Curve| {
            let whole = curve.natural_interval();
            assert!(hull(&k, curve, &whole).unwrap().is_none());
            level_over(&k, curve, &whole, [Vec3::ZERO, Vec3::Z], 1e-3).unwrap()
        };
        for ends in [[0.0, 1.0], [1.0, 0.0], [0.0, 0.75]] {
            let straight = on_border(&k, &far_line(0.0, frame), Vec3::X, ends);
            let height = level(&straight).unwrap();
            assert!((height + 4.0).abs() < 1e-12, "{ends:?}: {height}");
            let dipping = on_border(&k, &far_line(2.0, frame), Vec3::X, ends);
            assert_eq!(level(&dipping), None, "{ends:?}");
        }
        // past the dip the same row is level
        let past = on_border(&k, &far_line(2.0, frame), Vec3::X, [0.25, 1.0]);
        let height = level(&past).unwrap();
        assert!((height + 4.0).abs() < 1e-12, "{height}");
    }

    /// The quarter bend `S(u, v) = (40 u, x(v), z(v))` with the section's points (4, 0), (2, 0), (1, 0),
    /// (0, 1), (0, 2), (0, 4) runs into the plane z = 0 along its border v = 0, and into x = 0 along the
    /// other. It meets z = 4 square, crosses z = 1 inside, and leaves z = 0 with a crease where its second
    /// point is 0.2 up. The flat net in the plane is none.
    #[test]
    fn a_net_that_runs_into_a_plane_along_its_border_is_told() {
        let k = Kernel::default();
        let net = |section: [[f64; 2]; 6]| {
            let row = |along: f64| {
                let point = |[x, z]: [f64; 2]| CPoint::from_point(Vec3::new(along, x, z));
                section.into_iter().map(point).collect()
            };
            let across = [[0.0; 6], [1.0; 6]].concat();
            let along = vec![0.0, 0.0, 1.0, 1.0];
            let net = NurbSurface::new(vec![row(0.0), row(40.0)], 1, 5, along, across).unwrap();
            Surface::from(BSplineSurface::from_nurb(net, false))
        };
        let mut section = [
            [4.0, 0.0],
            [2.0, 0.0],
            [1.0, 0.0],
            [0.0, 1.0],
            [0.0, 2.0],
            [0.0, 4.0],
        ];
        let runs_into = |net: &Surface, on: Vec3, normal: Vec3| {
            runs_into_along_its_border(&k, net, [on, normal], 1e-6).unwrap()
        };
        let bend = net(section);
        for sense in [1.0, -1.0] {
            assert!(runs_into(&bend, Vec3::ZERO, Vec3::Z * sense));
            assert!(runs_into(&bend, Vec3::ZERO, Vec3::Y * sense));
            for height in [1.0, 4.0] {
                assert!(!runs_into(&bend, Vec3::Z * height, Vec3::Z * sense));
            }
        }
        section[1][1] = 0.2;
        assert!(!runs_into(&net(section), Vec3::ZERO, Vec3::Z));
        let flat = net(section.map(|[x, _]| [x, 0.0]));
        assert!(!runs_into(&flat, Vec3::ZERO, Vec3::Z));
    }

    /// An edge's interval that is longer than its curve's by a rounding covers the same points.
    #[test]
    fn an_interval_past_the_ends_by_a_rounding_is_read_to_the_ends() {
        let k = Kernel::default();
        let over = Extent1d::from_min_max(-1e-12, 1.0 + 1e-12);
        let frame = [Vec3::Y, Vec3::Z];
        let level = |dip: f64| {
            let plane = [Vec3::ZERO, Vec3::Z];
            level_over(&k, &far_line(dip, frame), &over, plane, 1e-3).unwrap()
        };
        assert!(level(0.0).is_some_and(|height| (height + 4.0).abs() < 1e-12));
        assert_eq!(level(2.0), None);
    }
}
