//! (not upstream) How far a face's outward normals turn from a direction: a proved interval
//! of the angle between the direction and the face's outward normal at every point of it,
//! from the surface's definition, rounding included, never samples.
//!
//! Upstream: none.
//!
//! | Rust                      | Kinds                                                  |
//! |---------------------------|--------------------------------------------------------|
//! | [`normal_angle_interval`] | plane, cylinder, cone, sphere, ring torus, ball patch  |
//! |                           | B-spline net, extrusion of a B-spline generator,       |
//! |                           | surface of revolution                                  |
//! | [`normal_angle_past`]     | B-spline net, extrusion of a B-spline generator; any   |
//! |                           | other surface by its interval                          |
//!
//! **Closed forms** (plane, cylinder, cone, sphere, ring torus; a ball patch by its sphere,
//! where its net is certified on it). The ball that holds the face's proved box (for a ball
//! patch, the box of its net's piece over the face's proved UV box) gives the cone holding
//! the surface's normal lines there
//! ([`Surface::normal_cone_in_ball`](crate::surface::surface::Surface), closed form), and the
//! cone the interval (`NormalCone::angle_interval`): its sense is the outward normal at a
//! point of the face's surface inside the ball (the surface within the ball is one sheet
//! whose normals stay in one nappe, so any such point decides it). The point is the first of
//! the UV domain's centre and the middles of the UV trim curves of the face's edge uses that
//! the surface puts inside the ball; where the uv came from does not matter, only that its
//! surface point is checked to lie in the ball. A plane's normal is the same everywhere, so a
//! plane needs no ball and any point of it decides the sense. For a cone seen along its axis,
//! the semi-angle and the acute axial tilt bound the normals in either sense. If the face's box
//! stays on one nappe, one circle about the axis bounds the outward normals more tightly.
//! These bounds also cover full rings whose boxes reach the axis. A ring torus's normals
//! tilt from its axis by the height of their points over its major circle's plane, which the
//! face's proved box bounds (`torus_axial_interval`): the round on a cylinder's rim, a whole
//! turn whose ball reaches the axis, is bounded so, for the caller that asks for it
//! ([`normal_angle_interval_on_rounds`]). On a cylinder the ball may
//! give a loose bound or reach the axis. The exact surface net over the proved UV box can
//! tighten the bound or supply one where the ball could not. Where neither the ball nor a
//! one-nappe box gives a bound in the face's own sense on a cylinder or cone (a whole turn, a
//! side that runs to its apex), every outward normal of a face on one nappe makes one angle
//! with the axis, which bounds the angle from any direction (`axial_interval`); the net or
//! either-sense bound still narrows it.
//!
//! **Nets** (a B-spline surface; a surface of revolution, through its own rational net, with
//! `Du x Dv` varying in both parameters; an extrusion of a B-spline generator, through its own
//! net, the generator's net translated by the extrusion vector times the extrusion range's ends,
//! in the face's UV parameters whether its generator runs along `u` or, swapped, along `v`).
//! The face's UV box is proved (`query::face::p1::proved_uv_box`: the certified box
//! of its trim curves, cut to the surface's natural domain, every strip outside it classified
//! outside the face). Over that box the net's normal `Du x Dv` lies, piece by piece, in a
//! cone (`surface::surface::fold_certificate::NetNormals`); the face's use turns the whole
//! field one way, read at one point of the box from the outward normal there and the cone of
//! the piece that holds it. The interval is the hull of the pieces' intervals, over the box,
//! not the trimmed region: a face that covers little of its box gets a looser interval, never
//! a wrong one. An extrusion's net is taken within the rounding of its translated control
//! points of the extrusion `C(u) + v E` itself (`SurfOfExtrusion::make_nurb`).
//!
//! Nothing is proved (`None`) for another surface kind (offset, blend, curve-bounded, a STEP
//! wrapper of a net), a net stored as a fitted approximation of a definition (a swept wall, a
//! Setback or Mixed corner: the net's normals are not the definition's), an extrusion of
//! another generator, a net whose normal vanishes on the box (a pole, a collapsed side: no cone
//! holds a zero normal) or is not held in a cone below a quarter turn by the last split, a face
//! whose box is needed but not proved (no loop, a trim without a certified box, a periodic trim past the seam), a closed-form cone a
//! quarter turn or wider with no tighter net bound or axial bound (for example, a large
//! spherical cap), a ball patch whose net is not certified on its sphere, no candidate point
//! with a normal, a faceuse of another face or of unknown orientation, a direction of no length,
//! or a construction the kernel refuses on the way (a refusal is not an error here).
//!
//! What it gives: where the interval's upper end is below a quarter turn, the projection of
//! the face along the direction is a local diffeomorphism (near each point, the lines along
//! the direction meet the face once). It does not make the projection one-to-one: a
//! helical ramp, `(r cos t, r sin t, c t)` over two turns, keeps its normals within
//! `atan(c)` of its axis and covers the plane twice. A caller that needs one crossing per
//! line checks that separately. Uses: a face turned toward a direction, draft and undercut
//! against a pull direction, a notice naming how far a face tilts; thresholds and words are
//! the caller's.
//!
//! **Past an angle** ([`normal_angle_past`]): whether the outward normal turns more than an
//! angle from the direction anywhere on the face, with a point of it where it does, from the
//! same nets. Each piece compares `N . d` with `cos(angle) |N|` rather than bounding `N` in a
//! cone, so a face that runs along the direction somewhere (a wall along a pull, its normals
//! square to it) is proved within a quarter turn, which the interval's cones can't prove
//! (they reach past it by up to their half angle). Another surface is read from its interval,
//! whose closed forms are tight. For a caller that must tell a face that leans back past a
//! threshold from one the interval merely can't clear.
//!
//! Deviations: not a port.

use crate::blend::fillet_section::station::as_b_spline;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::native_failure;
use crate::geom::certified::{above, cross_length, dot, next_down, next_up};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::tol::zone_tol3d;
use crate::intersect::point_class::PointClassType;
use crate::math::det;
use crate::nurbs::b_spline_surface::p1::BSplineSurfaceForm;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::bezier;
use crate::nurbs::math::{gamma, CPoint, NOW, NOZ};
use crate::nurbs::srf_basic::Surface as NlSurface;
use crate::nurbs::srf_tool::p1::decompose_to_bez;
use crate::query::api_queries::{face_classify_uv, face_normal_at_uv};
use crate::query::brep as qbrep;
use crate::query::face::p1::proved_uv_box;
use crate::query::normal::UnitVector;
use crate::surface::cone::Cone;
use crate::surface::implicit::Implicit;
use crate::surface::recognise::{analytic_of, Recognised};
use crate::surface::surf_of_extrusion::SurfOfExtrusion;
use crate::surface::surface::fold_certificate::{
    scaled_direction, witness_in_box, NetNormals, NetPast, Turns, PAST_TRIES,
};
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::Surface;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::p2 as fp2;
use crate::topology::face::p4 as fp4;
use crate::topology::{topology_traverser, FaceuseId};
use crate::{Brep, FaceId, Kernel, Point2, Point3, Result, SolidError, Vec3};
use core::f64::consts::{FRAC_PI_2, PI};

/// A proved interval `[lo, hi]` (radians, within `0..=pi`) of the angle between `direction`
/// and the outward normal of face `f` (the sense of its use `fu`) at every point of it
/// (module docs); `None` where nothing is proved.
///
/// # Errors
///
/// Cancellation and the errors [`native_failure`] passes on (an unported call, the port's
/// invariants, a dangling id); a refused construction is `None`.
pub fn normal_angle_interval(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    fu: FaceuseId,
    direction: Vec3,
) -> Result<Option<[f64; 2]>> {
    Ok(native_failure(interval(k, b, f, fu, direction))?.flatten())
}

/// [`normal_angle_interval`] narrowed, for a cylinder face less than a whole turn, by the arc of
/// its own normals ([`cylinder_arc_interval`], exact but for rounding, where the closed forms
/// reach some 0.0175° past a quarter round's): for a caller that needs the tighter bound (the
/// pull-side query, `query::pull_side`). [`normal_angle_interval`] itself is left as it was, so
/// what other features read from it (an overhang report, a weld's footprint) does not change.
///
/// # Errors
///
/// Those of [`normal_angle_interval`].
pub fn normal_angle_interval_on_arc(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    fu: FaceuseId,
    direction: Vec3,
) -> Result<Option<[f64; 2]>> {
    let base = normal_angle_interval(k, b, f, fu, direction)?;
    let arc = native_failure(arc_interval(k, b, f, fu, direction))?.flatten();
    Ok(intersect_intervals(base, arc))
}

/// [`normal_angle_interval`] narrowed, for a face on a ring torus, by the heights of its points
/// over the torus's major circle ([`torus_axial_interval`]): the round on a cylinder's rim, a
/// whole turn whose ball reaches the axis, is bounded so, where [`normal_angle_interval`]
/// proves nothing. The torus is a torus surface's own or that of a surface of revolution held
/// as an exact round about an axis. For a caller that needs it (an overhang report);
/// [`normal_angle_interval`] itself is left as it was, so what other features read from it (a
/// weld's footprint, an extrude to the next face) does not change.
///
/// # Errors
///
/// Those of [`normal_angle_interval`].
pub fn normal_angle_interval_on_rounds(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    fu: FaceuseId,
    direction: Vec3,
) -> Result<Option<[f64; 2]>> {
    let base = normal_angle_interval(k, b, f, fu, direction)?;
    let round = native_failure(round_interval(k, b, f, fu, direction))?.flatten();
    Ok(intersect_intervals(base, round))
}

/// [`normal_angle_interval`] narrowed by exact arc bounds on cylinders
/// ([`cylinder_arc_interval`]) and ring tori ([`torus_arc_interval`] and
/// [`torus_axial_interval`]), and on a sphere by how far its points reach along the direction
/// ([`sphere_reach_interval`], the ball round a piece at the pole being far larger): a partial
/// ring torus whose bounding ball reaches its minor circle's spine, or a partial cylinder whose
/// net bound reaches past a right angle, is bounded to rounding over the face's proved UV box.
/// For callers such as extrude To Next;
/// [`normal_angle_interval`] itself is left as it was so other callers (weld footprints,
/// overhang reports) do not change.
///
/// # Errors
///
/// Those of [`normal_angle_interval`].
pub fn normal_angle_interval_on_arcs(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    fu: FaceuseId,
    direction: Vec3,
) -> Result<Option<[f64; 2]>> {
    let base = normal_angle_interval(k, b, f, fu, direction)?;
    let arc = native_failure(arc_interval(k, b, f, fu, direction))?.flatten();
    let round = native_failure(round_interval(k, b, f, fu, direction))?.flatten();
    let torus = native_failure(torus_uv_interval(k, b, f, fu, direction))?.flatten();
    let sphere = native_failure(sphere_reach_interval(k, b, f, fu, direction))?.flatten();
    Ok(intersect_intervals(
        intersect_intervals(intersect_intervals(base, arc), sphere),
        intersect_intervals(round, torus),
    ))
}

/// How many pieces of equal parameter [`edges_reach`] boxes an edge in.
const EDGE_PIECES: u32 = 64;

/// The least and greatest `(p - c) . d` over the edges of face `f` (`d` a unit vector), bounded by the
/// corners of the certified boxes of each edge's pieces and grown by the zone tolerance of twice the
/// largest tolerance of the face, its edges and its vertices, as [`proved_face_box`] is. `None` for a
/// face with no edge, or where a piece has no certified box.
///
/// [`proved_face_box`]: crate::query::face::p1::proved_face_box
fn edges_reach(k: &Kernel, b: &Brep, f: FaceId, c: Point3, d: Vec3) -> Result<Option<[f64; 2]>> {
    let mut tol = fp2::tolerance(b, f)?;
    for v in crate::query::face::p2::face_vertices(b, f, false, None)? {
        tol = tol.max(crate::topology::vertex::tolerance(b, v)?);
    }
    let (mut least, mut most) = (f64::INFINITY, f64::NEG_INFINITY);
    for edge in topology_traverser::face_edges(b, f)? {
        k.check_cancelled("query::face_normal_angle::edges_reach")?;
        tol = tol.max(crate::topology::edge::tolerance(b, edge)?);
        let Some(curve) = crate::topology::edge::curve(b, edge)? else {
            return Ok(None);
        };
        let whole = crate::topology::edge::interval(b, edge)?;
        // (a box of an interval past the curve's own is of the clamped interval)
        if !whole.is_contained_by(&curve.natural_interval(), 0.0) {
            return Ok(None);
        }
        let at = |i: u32| whole.evaluate(f64::from(i) / f64::from(EDGE_PIECES));
        for i in 0..EDGE_PIECES {
            let piece = Extent1d::from_min_max(at(i), at(i + 1));
            let Some(bx) = curve.certified_bounding_box(k, &piece)? else {
                return Ok(None);
            };
            for p in bx.corners() {
                let reach = (p - c).dot(d);
                least = least.min(reach);
                most = most.max(reach);
            }
        }
    }
    let grow = zone_tol3d(k, 2.0 * tol);
    let (least, most) = (least - grow, most + grow);
    Ok((least.is_finite() && most.is_finite()).then_some([least, most]))
}

/// [`interval`] of a face on a sphere: its outward normal at `p` is `sigma (p - c) / r` (`c` the
/// centre, `r` the radius, `sigma` the face's sense), so the cosine of its angle to `d` is `sigma
/// (p - c) . d / r`, which the corners of the face's proved box bound over the face. The ball round
/// that box, which [`closed_form_interval`] reads, holds much more of the sphere: from a cap of half
/// angle 39 degrees round the pole on it reaches the sphere's centre, and proves nothing.
///
/// Along a tilted `d` the box's corners reach far past the face too. Over a sphere `(p - c) . d` has
/// no least or greatest value but at the two points `c -+ r d`, so over a face without such a point it
/// has it on the face's edges: where the box leaves the side of the normals open and does not hold the
/// point, the edges bound that end ([`edges_reach`]).
/// `None` for a face on no sphere, where the box is not proved, no point gives the sense, or the
/// bound is the whole `0..=pi`.
fn sphere_reach_interval(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    fu: FaceuseId,
    direction: Vec3,
) -> Result<Option<[f64; 2]>> {
    let len = direction.length();
    if !(len.is_finite() && above(len, 0.0)) {
        return Ok(None);
    }
    let d = direction / len;
    let use_ = b.faceuse(fu)?;
    if use_.face != Some(f) || use_.orientation == OrientType::Unknown {
        return Ok(None);
    }
    let Some(surface) = fp2::surface(b, f)? else {
        return Ok(None);
    };
    let SurfaceKind::Sphere(sphere) = surface.kind() else {
        return Ok(None);
    };
    let (c, r) = (sphere.base().position.origin(), sphere.radius().abs());
    let Some(bx) = crate::query::face::p1::proved_bounding_box(k, b, f, &mut None)? else {
        return Ok(None);
    };
    let corners = bx.corners();
    let e = gamma(256) * (corners.iter().map(|p| p.length()).fold(0.0, f64::max) + c.length() + r);
    let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
    for p in corners {
        let reach = (p - c).dot(d);
        low = low.min(reach);
        high = high.max(reach);
    }
    if !(low.is_finite() && high.is_finite() && e.is_finite() && above(r, 0.0)) {
        return Ok(None);
    }
    if low < 0.0 && high > 0.0 {
        if let Some([least, most]) = edges_reach(k, b, f, c, d)? {
            // (the box less than the rounding `e` from the point may hold it)
            if !bx.contains_point(c - d * r, e) {
                low = low.max(least);
            }
            if !bx.contains_point(c + d * r, e) {
                high = high.min(most);
            }
        }
    }
    let first = fp2::uv_domain(b, f)?.evaluate(0.5, 0.5);
    let mut sigma = None;
    for uv in candidate_uvs(k, b, f, first)? {
        let p = match qbrep::evaluate_surface_point(k, Some(surface), uv) {
            Ok(p) => p,
            Err(SolidError::InvalidInput { .. }) => continue,
            Err(e) => return Err(e),
        };
        let Some(n) = outward_at(k, b, f, uv, fu)? else {
            continue;
        };
        let sense = n.value.dot((p - c) / r);
        if sense.is_finite() && above(sense.abs(), n.bound + gamma(8)) {
            sigma = Some(sense.signum());
            break;
        }
    }
    let Some(sigma) = sigma else {
        return Ok(None);
    };
    let g = gamma(16);
    let (cos_lo, cos_hi) = ((low - e) / r, (high + e) / r);
    let (cos_lo, cos_hi) = if sigma > 0.0 {
        (cos_lo, cos_hi)
    } else {
        (-cos_hi, -cos_lo)
    };
    let (cos_lo, cos_hi) = ((cos_lo - g).max(-1.0), (cos_hi + g).min(1.0));
    if cos_lo.is_nan() || cos_hi.is_nan() || cos_lo > cos_hi {
        return Ok(None);
    }
    let g = gamma(8);
    let lo = (det::acos(cos_hi) * (1.0 - g) - g).max(0.0);
    let hi = (det::acos(cos_lo) * (1.0 + g) + g).min(PI);
    // the whole range proves nothing
    Ok((lo > 0.0 || hi < PI).then_some([lo, hi]))
}

/// [`torus_arc_interval`] of face `f` (its use `fu`) from `direction`, where `f` is on an
/// exact ring torus or exact torus-of-revolution whose net isn't fitted; `None` for any other
/// face, a direction with no length or a use that isn't the face's.
fn torus_uv_interval(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    fu: FaceuseId,
    direction: Vec3,
) -> Result<Option<[f64; 2]>> {
    let len = direction.length();
    if !(len.is_finite() && above(len, 0.0)) {
        return Ok(None);
    }
    let d = direction / len;
    let use_ = b.faceuse(fu)?;
    if use_.face != Some(f) || use_.orientation == OrientType::Unknown {
        return Ok(None);
    }
    let Some(surface) = fp2::surface(b, f)? else {
        return Ok(None);
    };
    match surface.kind() {
        SurfaceKind::Torus(_) | SurfaceKind::SurfOfRevolution(_) if !surface.net_is_fitted() => {
            torus_arc_interval(k, b, f, fu, surface, d)
        }
        _ => Ok(None),
    }
}

/// [`torus_axial_interval`] of face `f` (its use `fu`) from `direction`, where `f` is on a
/// torus or a surface of revolution; `None` for any other face, a direction with no length or
/// a use that isn't the face's.
fn round_interval(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    fu: FaceuseId,
    direction: Vec3,
) -> Result<Option<[f64; 2]>> {
    let len = direction.length();
    if !(len.is_finite() && above(len, 0.0)) {
        return Ok(None);
    }
    let d = direction / len;
    let use_ = b.faceuse(fu)?;
    if use_.face != Some(f) || use_.orientation == OrientType::Unknown {
        return Ok(None);
    }
    let Some(surface) = fp2::surface(b, f)? else {
        return Ok(None);
    };
    match surface.kind() {
        SurfaceKind::Torus(_) | SurfaceKind::SurfOfRevolution(_) => {
            torus_axial_interval(k, b, f, fu, surface, d)
        }
        _ => Ok(None),
    }
}

/// [`cylinder_arc_interval`] of face `f` (its use `fu`) from `direction`, where `f` is on a
/// cylinder whose net isn't fitted; `None` for any other face, a direction with no length or a
/// use that isn't the face's.
fn arc_interval(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    fu: FaceuseId,
    direction: Vec3,
) -> Result<Option<[f64; 2]>> {
    let len = direction.length();
    if !(len.is_finite() && above(len, 0.0)) {
        return Ok(None);
    }
    let d = direction / len;
    let use_ = b.faceuse(fu)?;
    if use_.face != Some(f) || use_.orientation == OrientType::Unknown {
        return Ok(None);
    }
    let Some(surface) = fp2::surface(b, f)? else {
        return Ok(None);
    };
    match surface.kind() {
        // a cylinder's or a cone's (#35612 QA: a tapered slot's half-cone ends)
        SurfaceKind::Cone(_) if !surface.net_is_fitted() => {
            cylinder_arc_interval(k, b, f, fu, surface, d)
        }
        _ => Ok(None),
    }
}

/// [`normal_angle_interval`], a construction's refusal as an error.
fn interval(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    fu: FaceuseId,
    direction: Vec3,
) -> Result<Option<[f64; 2]>> {
    let len = direction.length();
    if !(len.is_finite() && above(len, 0.0)) {
        return Ok(None);
    }
    let d = direction / len;
    let use_ = b.faceuse(fu)?;
    if use_.face != Some(f) || use_.orientation == OrientType::Unknown {
        return Ok(None);
    }
    let Some(surface) = fp2::surface(b, f)? else {
        return Ok(None);
    };
    match surface.kind() {
        SurfaceKind::BSpline(_) | SurfaceKind::SurfOfExtrusion(_) => {
            net_interval(k, b, f, fu, surface, d)
        }
        // A revolution's ball normal cone holds normal lines, not one sense (its generator can
        // turn back inside a ball), so it is bounded through its exact rational NURBS net over
        // the proved UV box.
        SurfaceKind::SurfOfRevolution(_) => {
            Ok(net_interval(k, b, f, fu, surface, d)?.filter(|&[lo, hi]| lo > 0.0 || hi < PI))
        }
        SurfaceKind::Cone(c) => {
            let circle = if surface.net_is_fitted() {
                None
            } else {
                ConeNormalCircle::of(c)
            };
            // where neither the ball nor a one-nappe box proves an oriented bound (a whole turn
            // of a cylinder, a side that runs to its apex), the axial bound of the face's nappe
            let oriented =
                match native_failure(closed_form_interval(k, b, f, fu, surface, d, circle))? {
                    Some(Some(bound)) => Some(bound),
                    _ => native_failure(axial_interval(k, b, f, fu, surface, d))?.flatten(),
                };
            let other = if c.semi_angle_deg() == 0.0 {
                native_failure(net_interval(k, b, f, fu, surface, d))?
                    .flatten()
                    .filter(|&[lo, hi]| lo > 0.0 || hi < PI)
            } else {
                circle.and_then(|normals| normals.axis_interval(d))
            };
            Ok(intersect_intervals(oriented, other))
        }
        _ => closed_form_interval(k, b, f, fu, surface, d, None),
    }
}

fn intersect_intervals(first: Option<[f64; 2]>, second: Option<[f64; 2]>) -> Option<[f64; 2]> {
    match (first, second) {
        (Some([a, b]), Some([c, d])) => {
            let lo = a.max(c);
            let hi = b.min(d);
            (lo <= hi).then_some([lo, hi])
        }
        (first, second) => first.or(second),
    }
}

/// [`interval`] of a face on one nappe of a cone or on a cylinder, whatever part of a turn
/// it covers: every normal line of a right circular cone `r = r0 + h tan(a)` makes the same
/// angle with its axis, `atan2(1, -tan(a) sign(r))` (`pi / 2` on a cylinder), so the
/// outward normals of a face whose proved box keeps one sign of `r` all lie on one circle
/// of directions at that angle `beta`, or at `pi - beta`, from the axis, the outward normal
/// at one point deciding which. From a `d` at `theta` to the axis the circle's angles run
/// from `|theta - beta|` to `min(theta + beta, 2 pi - theta - beta)`. `None` where the box
/// is not proved or reaches past the apex, or where the circle gives the whole `0..=pi`.
fn axial_interval(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    fu: FaceuseId,
    surface: &Surface,
    d: Vec3,
) -> Result<Option<[f64; 2]>> {
    let SurfaceKind::Cone(c) = surface.kind() else {
        return Ok(None);
    };
    let position = &c.rev().position;
    let (o, a) = (position.origin(), position.z_axis());
    let a_len = a.length();
    if !(a_len.is_finite() && above(a_len, 0.0)) {
        return Ok(None);
    }
    let a = a / a_len;
    let (r0, slope) = (c.base_radius(), c.tan_semi_angle());
    // the generator runs straight, so the radius is affine along it and the corners of the
    // face's proved UV box bound it over the face
    let Some(uv) = proved_uv_box(k, b, f, &mut None)? else {
        return Ok(None);
    };
    let mut corners = Vec::with_capacity(4);
    for (nx, ny) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
        corners.push(
            match qbrep::evaluate_surface_point(k, Some(surface), uv.evaluate(nx, ny)) {
                Ok(p) => p,
                Err(SolidError::InvalidInput { .. }) => return Ok(None),
                Err(e) => return Err(e),
            },
        );
    }
    let e = gamma(64)
        * (corners.iter().map(|p| p.length()).fold(0.0, f64::max) + o.length() + r0.abs());
    // the face may reach the apex, a point with no normal, but not past it into the other
    // nappe
    let radii: Vec<f64> = corners
        .iter()
        .map(|&p| r0 + slope * (p - o).dot(a))
        .collect();
    let m = slope.abs() * 2.0 * e + e;
    let sign = if radii.iter().all(|&r| r > -m) && radii.iter().any(|&r| r > m) {
        1.0
    } else if radii.iter().all(|&r| r < m) && radii.iter().any(|&r| r < -m) {
        -1.0
    } else {
        return Ok(None);
    };
    let s = slope * sign;
    let line = det::atan2(1.0, -s);
    let first = fp2::uv_domain(b, f)?.evaluate(0.5, 0.5);
    for uv in candidate_uvs(k, b, f, first)? {
        let p = match qbrep::evaluate_surface_point(k, Some(surface), uv) {
            Ok(p) => p,
            Err(SolidError::InvalidInput { .. }) => continue,
            Err(e) => return Err(e),
        };
        let v = p - o;
        let q = v - a * v.dot(a);
        let q_len = q.length();
        if !(q_len.is_finite() && above(q_len, 0.0)) {
            continue;
        }
        let Some(n) = outward_at(k, b, f, uv, fu)? else {
            continue;
        };
        let sense = n.value.dot(q / q_len - a * s);
        if !(sense.is_finite() && above(sense.abs(), 0.0)) {
            continue;
        }
        let beta = if sense > 0.0 { line } else { PI - line };
        let theta = det::atan2(a.cross(d).length(), a.dot(d));
        if !(beta.is_finite() && theta.is_finite()) {
            return Ok(None);
        }
        let g = gamma(8);
        let lo = (theta - beta).abs() * (1.0 - g) - g;
        let hi = (theta + beta).min(2.0 * PI - theta - beta) * (1.0 + g) + g;
        let (lo, hi) = (lo.max(0.0), hi.min(PI));
        // the whole range proves nothing
        return Ok((lo > 0.0 || hi < PI).then_some([lo, hi]));
    }
    Ok(None)
}

/// [`interval`] of a face on a ring torus, whatever part of a turn it covers: the normal line
/// at a point `p` of the torus runs through the centre of its minor circle, so the outward
/// normal is `sigma (p - c) / r` (`r` the minor radius, `sigma` the face's sense, one sign over
/// the face since a ring torus has no point on its axis), and its cosine to the axis `a` is
/// `sigma h / r`, `h` the height of `p` over the plane of the major circle. The heights of the
/// corners of the face's proved box bound `h` over the face, so the normals lie between two
/// circles of directions at `beta0..=beta1` from the axis. A direction at `beta` from the axis
/// makes, with a `d` at `theta` from it, an angle between `|theta - beta|` and
/// `pi - |pi - theta - beta|`; over the range of `beta` the least is the distance of `theta`
/// from the range and the most `pi` less the distance of `pi - theta` from it. Where along the
/// major circle the face lies is not read, so the bound is that of the whole turn. The torus
/// is the one the surface is proved to be to the rounding of its stored points
/// ([`analytic_of`], `exact`): a torus's own, or that of a surface of revolution whose net is
/// one (an exact round about an axis). `None` where the surface is no such torus or no ring
/// torus (its major radius not above its minor), its net is fitted, the box is not proved, no
/// point gives the sense, or the bound is the whole `0..=pi`.
fn torus_axial_interval(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    fu: FaceuseId,
    surface: &Surface,
    d: Vec3,
) -> Result<Option<[f64; 2]>> {
    if surface.net_is_fitted() {
        return Ok(None);
    }
    // the tolerance is not used: only a torus proved exactly is taken
    let recognised = match analytic_of(k, surface, 0.0) {
        Ok(found) => found,
        Err(SolidError::InvalidInput { .. }) => None,
        Err(e) => return Err(e),
    };
    let Some(Recognised {
        implicit:
            Implicit::Torus {
                centre: o,
                axis: a,
                major,
                minor,
            },
        exact: true,
        ..
    }) = recognised
    else {
        return Ok(None);
    };
    let a_len = a.length();
    if !(a_len.is_finite() && above(a_len, 0.0)) {
        return Ok(None);
    }
    let a = a / a_len;
    let (major, minor) = (major.abs(), minor.abs());
    if !(major.is_finite() && above(minor, 0.0) && above(major, minor)) {
        return Ok(None);
    }
    let Some(bx) = crate::query::face::p1::proved_bounding_box(k, b, f, &mut None)? else {
        return Ok(None);
    };
    let corners = bx.corners();
    let e =
        gamma(256) * (corners.iter().map(|p| p.length()).fold(0.0, f64::max) + o.length() + major);
    let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
    for p in corners {
        let h = (p - o).dot(a);
        low = low.min(h);
        high = high.max(h);
    }
    if !(low.is_finite() && high.is_finite() && e.is_finite()) {
        return Ok(None);
    }
    // the sense: the outward normal against the direction from the minor circle's centre
    let first = fp2::uv_domain(b, f)?.evaluate(0.5, 0.5);
    let mut sigma = None;
    for uv in candidate_uvs(k, b, f, first)? {
        let p = match qbrep::evaluate_surface_point(k, Some(surface), uv) {
            Ok(p) => p,
            Err(SolidError::InvalidInput { .. }) => continue,
            Err(e) => return Err(e),
        };
        let v = p - o;
        let q = v - a * v.dot(a);
        let q_len = q.length();
        if !(q_len.is_finite() && above(q_len, 0.0)) {
            continue;
        }
        let from_circle = v - q * (major / q_len);
        let len = from_circle.length();
        if !(len.is_finite() && above(len, 0.0)) {
            continue;
        }
        let Some(n) = outward_at(k, b, f, uv, fu)? else {
            continue;
        };
        let sense = n.value.dot(from_circle / len);
        if sense.is_finite() && above(sense.abs(), n.bound + gamma(8)) {
            sigma = Some(sense.signum());
            break;
        }
    }
    let Some(sigma) = sigma else {
        return Ok(None);
    };
    // the cosines of the outward normals' angles to the axis, then the angles
    let g = gamma(16);
    let (cos_lo, cos_hi) = ((low - e) / minor, (high + e) / minor);
    let (cos_lo, cos_hi) = if sigma > 0.0 {
        (cos_lo, cos_hi)
    } else {
        (-cos_hi, -cos_lo)
    };
    let (cos_lo, cos_hi) = ((cos_lo - g).max(-1.0), (cos_hi + g).min(1.0));
    if cos_lo.is_nan() || cos_hi.is_nan() || cos_lo > cos_hi {
        return Ok(None);
    }
    let g = gamma(8);
    let beta0 = (det::acos(cos_hi) * (1.0 - g) - g).max(0.0);
    let beta1 = (det::acos(cos_lo) * (1.0 + g) + g).min(PI);
    let theta = det::atan2(a.cross(d).length(), a.dot(d));
    if !(beta0.is_finite() && beta1.is_finite() && theta.is_finite()) {
        return Ok(None);
    }
    // how far `x` lies outside `beta0..=beta1`
    let outside = |x: f64| (beta0 - x).max(x - beta1).max(0.0);
    let lo = (outside(theta) * (1.0 - g) - g).max(0.0);
    let hi = ((PI - outside(PI - theta)) * (1.0 + g) + g).min(PI);
    // the whole range proves nothing
    Ok((lo > 0.0 || hi < PI).then_some([lo, hi]))
}

/// How many even steps [`cylinder_arc_interval`] reads a cylinder face's sweep in: each turns
/// less than half a turn, as a circle's parameter turns at most a quarter in each eighth.
const ARC_STEPS: u32 = 8;

/// [`interval`] of a face on a cylinder or a cone that covers less than a whole turn. On a cone
/// of half angle `alpha` the outward normal is `sigma cos(alpha) (cos(phi) X + sin(phi) Y) + tau
/// |sin(alpha)| Z` (`Z = X x Y` the axis, `tau` the sign of its axial part, one for the whole
/// face), so the cosine of its angle to `d` is the cylinder's below times `cos(alpha)` plus `tau
/// |sin(alpha)| (Z . d)`, a constant: its range over the arc is the cylinder's, scaled and
/// shifted. For a cylinder (`alpha` zero) the outward normals
/// are the radial directions over one arc of angles about the axis, `sigma (cos(phi) X + sin(phi)
/// Y)` (`X`, `Y` the placement's axes, `sigma` the face's sense), so the cosine of their angle to
/// `d` is `sigma s cos(phi - phi_d)`, `s` the length of `d` square to the axis and `phi_d` its
/// angle. Over the arc that cosine runs between its values at the arc's ends, and reaches `s`
/// or `-s` where the arc holds `phi_d` or `phi_d + pi`. The arc is read from the surface, not
/// its parameters: the angles about the axis of the surface's points at nine even steps across
/// the face's proved box in its angular parameter, unwrapped step by step into its signed
/// sweep, so a whole turn, whose two ends can be one point, is told from an arc of no width
/// (and gives no arc bound). The net's bound reaches past an arc's own normals by its
/// pieces' cones (a quarter round across `d` by about 0.0175°); this one by rounding only.
/// `None` where the box is not proved or covers a whole turn, a point does not evaluate or
/// lies on the axis, the placement's axes are not orthonormal, no point gives the sense, or the
/// bound is the whole `0..=pi`.
fn cylinder_arc_interval(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    fu: FaceuseId,
    surface: &Surface,
    d: Vec3,
) -> Result<Option<[f64; 2]>> {
    let SurfaceKind::Cone(c) = surface.kind() else {
        return Ok(None);
    };
    let rev = c.rev();
    let (o, x, y) = rev.position().canonical();
    let unit = |v: Vec3| (v.length() - 1.0).abs() <= gamma(8);
    if !(rev.planar_generator() && unit(x) && unit(y) && x.dot(y).abs() <= gamma(8)) {
        return Ok(None);
    }
    // the half angle (radians): zero on a cylinder
    let alpha = c.semi_angle_deg() * (PI / 180.0);
    if !(alpha.is_finite() && alpha.abs() < FRAC_PI_2) {
        return Ok(None);
    }
    let z = x.cross(y);
    let Some(uv) = proved_uv_box(k, b, f, &mut None)? else {
        return Ok(None);
    };
    // the angle about the axis of the surface's point at the box's fractions (nx, ny), and
    // how far it lies from the axis
    let angle_at = |nx: f64, ny: f64| -> Result<Option<(f64, f64, Vec3)>> {
        let p = match qbrep::evaluate_surface_point(k, Some(surface), uv.evaluate(nx, ny)) {
            Ok(p) => p,
            Err(SolidError::InvalidInput { .. }) => return Ok(None),
            Err(e) => return Err(e),
        };
        let v = p - o;
        let (px, py) = (v.dot(x), v.dot(y));
        let r = Vec3::new(px, py, 0.0).length();
        Ok((r.is_finite() && above(r, 0.0)).then(|| (det::atan2(py, px), r, p)))
    };
    // the angular parameter runs along v when the surface's parameters are swapped
    let at = |t: f64| {
        if rev.swap_uv() {
            angle_at(0.5, t)
        } else {
            angle_at(t, 0.5)
        }
    };
    let turn = 2.0 * PI;
    // The sweep unwrapped step by step along the box's angular parameter: each step turns less
    // than half a turn (a circle's parameter turns at most a quarter in each eighth), so the
    // steps add to the arc's signed sweep, whole turns included, which its two ends alone can't
    // tell from no sweep at all (they can evaluate to one point).
    let mut start = None;
    let (mut prev, mut sweep) = (0.0, 0.0);
    let (mut least_r, mut farthest) = (f64::INFINITY, 0.0_f64);
    for i in 0..=ARC_STEPS {
        let Some((angle, r, p)) = at(f64::from(i) / f64::from(ARC_STEPS))? else {
            return Ok(None);
        };
        if start.is_some() {
            sweep += (angle - prev + PI).rem_euclid(turn) - PI;
        } else {
            start = Some(angle);
        }
        prev = angle;
        least_r = least_r.min(r);
        farthest = farthest.max(p.length());
    }
    let Some(start) = start else {
        return Ok(None);
    };
    // the arc from `lo` over `width` (radians), counter-clockwise about X x Y
    let (lo, width) = if sweep >= 0.0 {
        (start, sweep)
    } else {
        (start + sweep, -sweep)
    };
    let ccw = |from: f64, to: f64| (to - from).rem_euclid(turn);
    // how far the angles may be off: the points' rounding over the radius, the box's ends
    // included
    let m = gamma(64) * (2.0 * farthest + o.length() + least_r) / least_r;
    if !(m.is_finite() && width.is_finite() && width + 2.0 * m < turn) {
        return Ok(None);
    }
    // the sense: the outward normal against the radial direction at a point of the face
    let first = fp2::uv_domain(b, f)?.evaluate(0.5, 0.5);
    let mut sigma = None;
    for q in candidate_uvs(k, b, f, first)? {
        let p = match qbrep::evaluate_surface_point(k, Some(surface), q) {
            Ok(p) => p,
            Err(SolidError::InvalidInput { .. }) => continue,
            Err(e) => return Err(e),
        };
        let v = p - o;
        let radial = x * v.dot(x) + y * v.dot(y);
        let len = radial.length();
        if !(len.is_finite() && above(len, 0.0)) {
            continue;
        }
        let Some(n) = outward_at(k, b, f, q, fu)? else {
            continue;
        };
        let sense = n.value.dot(radial / len);
        let axial = n.value.dot(z);
        // on a cone, the axial part's sign too (on a cylinder there is none to read)
        let tau_read =
            alpha == 0.0 || (axial.is_finite() && above(axial.abs(), n.bound + gamma(8)));
        if sense.is_finite() && above(sense.abs(), n.bound + gamma(8)) && tau_read {
            sigma = Some((sense.signum(), axial.signum()));
            break;
        }
    }
    let Some((sigma, tau)) = sigma else {
        return Ok(None);
    };
    let (dx, dy) = (d.dot(x), d.dot(y));
    let s = Vec3::new(dx, dy, 0.0).length();
    let phi = det::atan2(dy, dx);
    if !(s.is_finite() && phi.is_finite()) {
        return Ok(None);
    }
    // the range of cos(angle - phi) over the arc, widened by the angles' error
    let holds = |a: f64| {
        let t = ccw(lo, a);
        t <= width + m || t >= turn - m
    };
    let ends = [det::cos(lo - phi), det::cos(lo + width - phi)];
    let most = if holds(phi) {
        1.0
    } else {
        (ends[0].max(ends[1]) + m).min(1.0)
    };
    let least = if holds(phi + PI) {
        -1.0
    } else {
        (ends[0].min(ends[1]) - m).max(-1.0)
    };
    // the cosine of the outward normals' angle to d, then the angles
    let g = gamma(16);
    let (cos_lo, cos_hi) = if sigma > 0.0 {
        (s * least, s * most)
    } else {
        (-s * most, -s * least)
    };
    // a cone's: scaled by cos(alpha) and shifted by its normals' axial part along d, rounding
    // and the axis' own error (its length and its square to X and Y, within gamma_8) included;
    // a cylinder's is left exactly as it was
    let (cos_lo, cos_hi) = if alpha == 0.0 {
        (cos_lo, cos_hi)
    } else {
        let (ca, sa) = (det::cos(alpha), det::sin(alpha).abs());
        let shift = tau * sa * z.dot(d);
        let slack = gamma(16) * (1.0 + d.length()) + gamma(8) * 4.0;
        (ca * cos_lo + shift - slack, ca * cos_hi + shift + slack)
    };
    let (cos_lo, cos_hi) = ((cos_lo - g).max(-1.0), (cos_hi + g).min(1.0));
    let g = gamma(8);
    let lo = (det::acos(cos_hi) * (1.0 - g) - g).max(0.0);
    let hi = (det::acos(cos_lo) * (1.0 + g) + g).min(PI);
    Ok((lo > 0.0 || hi < PI).then_some([lo, hi]))
}

/// The range `[least, most]` of `cos(angle - target)` over the circular arc starting at `lo`
/// of non-negative width `width` (radians), widened by the angular margin `margin`. A full
/// turn (`width + 2 * margin >= 2 * pi`) returns `[-1.0, 1.0]`.
fn cos_range_on_arc(lo: f64, width: f64, margin: f64, target: f64) -> [f64; 2] {
    let turn = 2.0 * PI;
    if !(width.is_finite() && margin.is_finite() && width + 2.0 * margin < turn) {
        return [-1.0, 1.0];
    }
    let holds = |a: f64| {
        let t = (a - lo).rem_euclid(turn);
        t <= width + margin || t >= turn - margin
    };
    let e0 = det::cos(lo - target);
    let e1 = det::cos(lo + width - target);
    let most = if holds(target) {
        1.0
    } else {
        (e0.max(e1) + margin).min(1.0)
    };
    let least = if holds(target + PI) {
        -1.0
    } else {
        (e0.min(e1) - margin).max(-1.0)
    };
    [least, most]
}

/// Minimal counter-clockwise circular arc `(lo, width)` enclosing every finite angle in
/// `angles` (radians). `None` if empty or any angle is non-finite.
fn minimal_arc_of_angles(angles: &[f64]) -> Option<(f64, f64)> {
    let turn = 2.0 * PI;
    if angles.is_empty() || angles.iter().any(|a| !a.is_finite()) {
        return None;
    }
    let mut norm: Vec<f64> = angles.iter().map(|&a| a.rem_euclid(turn)).collect();
    norm.sort_by(f64::total_cmp);
    let first = *norm.first()?;
    let last = *norm.last()?;
    let mut best_gap = (first + turn) - last;
    let mut best_start = first;
    for (&a, &b) in norm.iter().zip(norm.iter().skip(1)) {
        let gap = b - a;
        if gap > best_gap {
            best_gap = gap;
            best_start = b;
        }
    }
    let width = (turn - best_gap).max(0.0);
    (best_start.is_finite() && width.is_finite()).then_some((best_start, width))
}

/// Minimal counter-clockwise circular arc `(lo, width)` enclosing the union of the circular
/// arcs `(a_lo, a_width)` on `S^1`, returning `(0.0, 2 * pi)` when the union covers the whole
/// circle. `None` if empty or any arc is non-finite or has negative width.
fn union_arcs_on_circle(arcs: &[(f64, f64)]) -> Option<(f64, f64)> {
    let turn = 2.0 * PI;
    if arcs.is_empty() {
        return None;
    }
    let mut pieces: Vec<[f64; 2]> = Vec::new();
    for &(lo, width) in arcs {
        if !(lo.is_finite() && width.is_finite() && width >= 0.0) {
            return None;
        }
        if width >= turn {
            return Some((0.0, turn));
        }
        let a = lo.rem_euclid(turn);
        let b = a + width;
        if b <= turn {
            pieces.push([a, b]);
        } else {
            pieces.push([a, turn]);
            pieces.push([0.0, (b - turn).min(turn)]);
        }
    }
    pieces.sort_by(|x, y| x[0].total_cmp(&y[0]));
    let mut merged: Vec<[f64; 2]> = Vec::new();
    for piece in pieces {
        if let Some(last) = merged.last_mut() {
            if piece[0] <= last[1] {
                last[1] = last[1].max(piece[1]);
                continue;
            }
        }
        merged.push(piece);
    }
    let first = *merged.first()?;
    let last = *merged.last()?;
    let mut best_gap = (first[0] + turn) - last[1];
    let mut best_start = first[0];
    for (prev, next) in merged.iter().zip(merged.iter().skip(1)) {
        let gap = next[0] - prev[1];
        if gap > best_gap {
            best_gap = gap;
            best_start = next[0];
        }
    }
    if best_gap <= 0.0 {
        return Some((0.0, turn));
    }
    let width = (turn - best_gap).max(0.0);
    (best_start.is_finite() && width.is_finite()).then_some((best_start, width))
}

/// Clips the degree-`deg` Bezier control polygon `pts` over `[a, b]` to a sub-polygon
/// enclosing `[lo, hi]` (`a <= lo <= hi <= b`), nudging the split fractions outward by one
/// ULP so rounding never shrinks the domain.
fn clip_bezier_1d(
    pts: &[CPoint],
    deg: usize,
    a: f64,
    b: f64,
    lo: f64,
    hi: f64,
) -> Result<Option<Vec<CPoint>>> {
    let span = b - a;
    if !(span.is_finite() && above(span, 0.0) && lo >= a && hi <= b && hi >= lo) {
        return Ok(None);
    }
    let mut seg = pts.to_vec();
    let mut cur_a = a;
    if lo > a {
        let t_lo = next_down((lo - a) / span).max(0.0);
        if !(t_lo.is_finite() && t_lo <= 1.0) {
            return Ok(None);
        }
        if t_lo > 0.0 {
            seg = bezier::split(&seg, deg, t_lo)?.1;
            cur_a = next_down(a + t_lo * span).min(lo);
        }
    }
    if hi < b {
        let rem = b - cur_a;
        let t_hi = if above(rem, 0.0) && hi > cur_a {
            next_up((hi - cur_a) / rem).min(1.0)
        } else {
            0.0
        };
        if !(t_hi.is_finite() && t_hi >= 0.0) {
            return Ok(None);
        }
        if t_hi < 1.0 {
            seg = bezier::split(&seg, deg, t_hi)?.0;
        }
    }
    Ok(Some(seg))
}

/// Clips a single Bezier surface patch over `[u0, u1] x [v0, v1]` to a control net enclosing
/// `[u_lo, u_hi] x [v_lo, v_hi]` by exact de Casteljau subdivision.
fn clip_bezier_patch(
    patch: &NlSurface,
    u_lo: f64,
    u_hi: f64,
    v_lo: f64,
    v_hi: f64,
) -> Result<Option<Vec<Vec<CPoint>>>> {
    let rect = patch.parameter_bounds();
    let (p, q) = patch.degrees();
    let rows = patch.cpts();
    let n_u = p.saturating_add(1);
    let n_v = q.saturating_add(1);
    if rows.len() != n_u || rows.iter().any(|r| r.len() != n_v) {
        return Ok(None);
    }
    // Clip along u (each column j = 0..n_v).
    let mut u_clipped = vec![vec![CPoint::ZERO; n_v]; n_u];
    for j in 0..n_v {
        let mut col = Vec::new();
        for row in &rows {
            let Some(&cp) = row.get(j) else {
                return Ok(None);
            };
            col.push(cp);
        }
        let Some(clipped_col) = clip_bezier_1d(&col, p, rect.ul, rect.ur, u_lo, u_hi)? else {
            return Ok(None);
        };
        for (dst_row, &cp) in u_clipped.iter_mut().zip(clipped_col.iter()) {
            let Some(slot) = dst_row.get_mut(j) else {
                return Ok(None);
            };
            *slot = cp;
        }
    }
    // Clip along v (each row i = 0..n_u).
    let mut out = Vec::new();
    for row in &u_clipped {
        let Some(clipped_row) = clip_bezier_1d(row, q, rect.vb, rect.vt, v_lo, v_hi)? else {
            return Ok(None);
        };
        out.push(clipped_row);
    }
    Ok(Some(out))
}

/// Decodes a rational or non-rational `CPoint` into its Euclidean 3D position and strictly
/// positive weight; `None` for a 2D point (`NOZ`), non-positive weight, or non-finite values.
fn decode_positive_cpoint(cp: CPoint) -> Option<(Vec3, f64)> {
    if cp.z == NOZ {
        return None;
    }
    let (p, w) = if cp.w == NOW {
        (Vec3::new(cp.x, cp.y, cp.z), 1.0)
    } else {
        if !(cp.w.is_finite() && above(cp.w, 0.0)) {
            return None;
        }
        (Vec3::new(cp.x / cp.w, cp.y / cp.w, cp.z / cp.w), cp.w)
    };
    (p.x.is_finite() && p.y.is_finite() && p.z.is_finite()).then_some((p, w))
}

/// [`interval`] of a face on an exact ring torus over its proved UV box: its outward normals
/// are `sigma (cos(psi) (cos(phi) X + sin(phi) Y) + sin(psi) Z)` (`(X, Y, Z)` a right-handed
/// orthonormal frame on the torus axis `Z`, `phi` the major azimuth, `psi` the minor elevation
/// from the major circle, `sigma` the face's sense). Against `d = dx X + dy Y + dz Z` with
/// `s = sqrt(dx^2 + dy^2)` and `phi_d = atan2(dy, dx)`, the cosine is
/// `sigma (s cos(phi - phi_d) cos(psi) + dz sin(psi))`.
///
/// For any fixed `psi`, the expression is linear in `c = cos(phi - phi_d)`, so its extremes
/// over the major arc `[phi_lo, phi_lo + phi_w]` occur at the extremes `[c_min, c_max]` of
/// `c`. For each `A in {s c_min, s c_max}`, `A cos(psi) + dz sin(psi) = M cos(psi - psi*)`
/// attains exact closed-form extremes over the minor arc `[psi_lo, psi_lo + psi_w]`.
///
/// Both angular enclosures are certified directly from the surface's exact rational Bezier
/// patches over the proved UV box (never sampled): every overlapping Bezier patch is clipped
/// by exact de Casteljau subdivision, verified to have strictly positive weights and separable
/// tensor-product revolution structure, and bounded by the convex cones of its control points
/// (each strictly below a half-turn), then united on `S^1`. This handles arbitrary non-uniform
/// knot vectors, swapped UV parameters, and partial or full sweeps in either direction.
///
/// `None` where the surface is no exact ring torus, its net is fitted or absent, the UV box is
/// not proved or leaves the natural domain, any Bezier patch fails positivity, separability or
/// strict-cone certification, no point gives the sense, or the bound is the whole `0..=pi`.
fn torus_arc_interval(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    fu: FaceuseId,
    surface: &Surface,
    d: Vec3,
) -> Result<Option<[f64; 2]>> {
    if surface.net_is_fitted() {
        return Ok(None);
    }
    let (rev, o, a, major, minor) = match surface.kind() {
        SurfaceKind::Torus(torus) => {
            let rev = torus.base();
            let (o, x, y) = rev.position().canonical();
            if !rev.planar_generator() {
                return Ok(None);
            }
            (
                rev,
                o,
                x.cross(y),
                torus.major_radius(),
                torus.minor_radius(),
            )
        }
        SurfaceKind::SurfOfRevolution(rev) => {
            // Exact round blends (e.g. cylinder-plane fillets) are held as surfaces of
            // revolution whose NURBS net is proved to be an exact ring torus by `analytic_of`.
            let recognised = match analytic_of(k, surface, 0.0) {
                Ok(found) => found,
                Err(SolidError::InvalidInput { .. }) => None,
                Err(e) => return Err(e),
            };
            let Some(Recognised {
                implicit:
                    Implicit::Torus {
                        centre: o,
                        axis: a,
                        major,
                        minor,
                    },
                exact: true,
                ..
            }) = recognised
            else {
                return Ok(None);
            };
            (rev.as_ref(), o, a, major.abs(), minor.abs())
        }
        _ => return Ok(None),
    };
    let a_len = a.length();
    if !(a_len.is_finite()
        && above(a_len, 0.0)
        && major.is_finite()
        && minor.is_finite()
        && above(minor, 0.0)
        && above(major, minor))
    {
        return Ok(None);
    }
    let z = a / a_len;
    let ref_axis = if z.x.abs() <= z.y.abs() && z.x.abs() <= z.z.abs() {
        Vec3::X
    } else if z.y.abs() <= z.z.abs() {
        Vec3::Y
    } else {
        Vec3::Z
    };
    let x_raw = z.cross(ref_axis);
    let x_len = x_raw.length();
    if !(x_len.is_finite() && above(x_len, 0.0)) {
        return Ok(None);
    }
    let x = x_raw / x_len;
    let y = z.cross(x);
    let Some(uv) = proved_uv_box(k, b, f, &mut None)? else {
        return Ok(None);
    };
    let Some(form) = as_b_spline(k, surface)? else {
        return Ok(None);
    };
    let Some(gw_srf) = form.gw_nurb() else {
        return Ok(None);
    };
    let bounds = gw_srf.parameter_bounds();
    let (uv_u0, uv_u1, uv_v0, uv_v1) = (uv.min().x, uv.max().x, uv.min().y, uv.max().y);
    if !(bounds.ul.is_finite()
        && bounds.ur.is_finite()
        && bounds.vb.is_finite()
        && bounds.vt.is_finite()
        && uv_u0.is_finite()
        && uv_u1.is_finite()
        && uv_v0.is_finite()
        && uv_v1.is_finite()
        && uv_u1 >= uv_u0
        && uv_v1 >= uv_v0)
    {
        return Ok(None);
    }
    let dom_tol = gamma(64)
        * (bounds
            .ul
            .abs()
            .max(bounds.ur.abs())
            .max(bounds.vb.abs())
            .max(bounds.vt.abs())
            + 1.0);
    if uv_u0 < bounds.ul - dom_tol
        || uv_u1 > bounds.ur + dom_tol
        || uv_v0 < bounds.vb - dom_tol
        || uv_v1 > bounds.vt + dom_tol
    {
        return Ok(None);
    }
    let (box_u0, box_u1) = (uv_u0.max(bounds.ul), uv_u1.min(bounds.ur));
    let (box_v0, box_v1) = (uv_v0.max(bounds.vb), uv_v1.min(bounds.vt));
    let raw_patches = match decompose_to_bez(gw_srf) {
        Ok(p) => p,
        Err(SolidError::InvalidInput { .. } | SolidError::Failed { .. }) => return Ok(None),
        Err(e) => return Err(e),
    };
    // Collect every Bezier patch overlapping `uv`, clipped to `uv` by exact de Casteljau.
    let mut clipped_nets: Vec<Vec<Vec<CPoint>>> = Vec::new();
    for strip in &raw_patches {
        for patch in strip {
            let r = patch.parameter_bounds();
            if r.ur < box_u0 || r.ul > box_u1 || r.vt < box_v0 || r.vb > box_v1 {
                continue;
            }
            let (pu0, pu1) = (box_u0.max(r.ul), box_u1.min(r.ur));
            let (pv0, pv1) = (box_v0.max(r.vb), box_v1.min(r.vt));
            let Some(net) = clip_bezier_patch(patch, pu0, pu1, pv0, pv1)? else {
                return Ok(None);
            };
            clipped_nets.push(net);
        }
    }
    if clipped_nets.is_empty() {
        return Ok(None);
    }
    let turn = 2.0 * PI;
    let ang_diff = |a: f64, b: f64| ((a - b + PI).rem_euclid(turn) - PI).abs();
    // Try the revolution's declared UV orientation first, then the swapped one.
    let mut arcs = None;
    for major_along_v in [rev.swap_uv(), !rev.swap_uv()] {
        let mut phi_arcs: Vec<(f64, f64)> = Vec::new();
        let mut psi_arcs: Vec<(f64, f64)> = Vec::new();
        let mut ok = true;
        for net in &clipped_nets {
            let n_u = net.len();
            let n_v = net.first().map_or(0, Vec::len);
            if n_u == 0 || n_v == 0 || net.iter().any(|r| r.len() != n_v) {
                ok = false;
                break;
            }
            let (n_maj, n_min) = if major_along_v {
                (n_v, n_u)
            } else {
                (n_u, n_v)
            };
            // Decode control net in `(major, minor)` indexing.
            let mut grid: Vec<Vec<(f64, f64, f64, f64)>> = Vec::new(); // (phi, rho, h, w)
            let mut max_p_len = 0.0_f64;
            let mut least_rho = f64::INFINITY;
            for i in 0..n_maj {
                let mut row_vals: Vec<(f64, f64, f64, f64)> = Vec::new();
                for j in 0..n_min {
                    let cp = if major_along_v {
                        net.get(j).and_then(|r| r.get(i)).copied()
                    } else {
                        net.get(i).and_then(|r| r.get(j)).copied()
                    };
                    let Some((p, w)) = cp.and_then(decode_positive_cpoint) else {
                        ok = false;
                        break;
                    };
                    let v = p - o;
                    let (px, py, h) = (v.dot(x), v.dot(y), v.dot(z));
                    let rho = Vec3::new(px, py, 0.0).length();
                    let p_len = p.length();
                    if !(rho.is_finite() && h.is_finite() && p_len.is_finite() && above(rho, 0.0)) {
                        ok = false;
                        break;
                    }
                    let phi = det::atan2(py, px);
                    if !phi.is_finite() {
                        ok = false;
                        break;
                    }
                    max_p_len = max_p_len.max(p_len);
                    least_rho = least_rho.min(rho);
                    row_vals.push((phi, rho, h, w));
                }
                if !ok {
                    break;
                }
                grid.push(row_vals);
            }
            if !ok {
                break;
            }
            let scale = max_p_len + o.length() + major + minor;
            let e_pos = gamma(512) * scale;
            let e_w = gamma(512);
            if !(scale.is_finite() && e_pos.is_finite() && above(least_rho, e_pos)) {
                ok = false;
                break;
            }
            let Some(&(_, rho00, _, w00)) = grid.first().and_then(|r| r.first()) else {
                ok = false;
                break;
            };
            // Verify all four corners of this Bezier patch lie on the exact ring torus
            // `(major, minor)` (so the boundary iso-curves at `i = 0` and `i = n_maj - 1` have
            // unit major-circle scale `|Q| = 1`).
            for i_c in [0, n_maj.saturating_sub(1)] {
                for j_c in [0, n_min.saturating_sub(1)] {
                    let Some(&(_, rho, h, _)) = grid.get(i_c).and_then(|r| r.get(j_c)) else {
                        ok = false;
                        break;
                    };
                    let r_min = Vec3::new(rho - major, h, 0.0).length();
                    if !(r_min.is_finite() && (r_min - minor).abs() <= e_pos) {
                        ok = false;
                        break;
                    }
                }
                if !ok {
                    break;
                }
            }
            if !ok {
                break;
            }
            // Verify exact tensor-product revolution separability across the whole Bezier net:
            //   h_{i,j} = h_{0,j},  phi_{i,j} = phi_{i,0},
            //   rho_{i,j} = c_i * rho_{0,j},  w_{i,j} = w^U_i * w^V_j.
            let Some(row0) = grid.first() else {
                ok = false;
                break;
            };
            for row in &grid {
                let Some(&(phi_i0, rho_i0, _, w_i0)) = row.first() else {
                    ok = false;
                    break;
                };
                for (&(phi, rho, h, w), &(_, rho_0j, h_0j, w_0j)) in row.iter().zip(row0.iter()) {
                    let phi_lim = e_pos / rho;
                    let rho_err = (rho * rho00 - rho_i0 * rho_0j).abs();
                    let rho_lim = e_pos * (rho + rho00 + rho_i0 + rho_0j);
                    let w_err = (w * w00 - w_i0 * w_0j).abs();
                    let w_lim = e_w * (w * w00 + w_i0 * w_0j);
                    if !((h - h_0j).abs() <= e_pos
                        && ang_diff(phi, phi_i0) <= phi_lim
                        && rho_err <= rho_lim
                        && w_err <= w_lim)
                    {
                        ok = false;
                        break;
                    }
                }
                if !ok {
                    break;
                }
            }
            if !ok {
                break;
            }
            // Certified major cone from every `phi_{i, j}` in the patch: all control points lie
            // in a strict `< pi` sector, so every positive convex combination stays inside it.
            let mut phis: Vec<f64> = Vec::new();
            for row in &grid {
                for &(phi, _, _, _) in row {
                    phis.push(phi);
                }
            }
            let Some((phi_p_lo, phi_p_w)) = minimal_arc_of_angles(&phis) else {
                ok = false;
                break;
            };
            let m_phi_p = e_pos / least_rho + gamma(8);
            if !(m_phi_p.is_finite() && phi_p_w + 2.0 * m_phi_p < PI) {
                ok = false;
                break;
            }
            phi_arcs.push((phi_p_lo - m_phi_p, phi_p_w + 2.0 * m_phi_p));
            // Certified minor cone from boundary column `i = 0` `(rho_{0,j} - major, h_{0,j})`.
            let mut psis: Vec<f64> = Vec::new();
            let mut least_r_min = f64::INFINITY;
            for &(_, rho_0j, h_0j, _) in row0 {
                let dr = rho_0j - major;
                let r_min = Vec3::new(dr, h_0j, 0.0).length();
                if !(r_min.is_finite() && above(r_min, e_pos)) {
                    ok = false;
                    break;
                }
                let psi = det::atan2(h_0j, dr);
                if !psi.is_finite() {
                    ok = false;
                    break;
                }
                least_r_min = least_r_min.min(r_min);
                psis.push(psi);
            }
            if !ok {
                break;
            }
            let Some((psi_p_lo, psi_p_w)) = minimal_arc_of_angles(&psis) else {
                ok = false;
                break;
            };
            let m_psi_p = 2.0 * e_pos / least_r_min + gamma(8);
            if !(m_psi_p.is_finite() && psi_p_w + 2.0 * m_psi_p < PI) {
                ok = false;
                break;
            }
            psi_arcs.push((psi_p_lo - m_psi_p, psi_p_w + 2.0 * m_psi_p));
        }
        if !ok {
            continue;
        }
        if let (Some((phi_lo, phi_width)), Some((psi_lo, psi_width))) = (
            union_arcs_on_circle(&phi_arcs),
            union_arcs_on_circle(&psi_arcs),
        ) {
            arcs = Some((phi_lo, phi_width, psi_lo, psi_width));
            break;
        }
    }
    let Some((phi_lo, phi_width, psi_lo, psi_width)) = arcs else {
        return Ok(None);
    };
    let (m_phi, m_psi) = (gamma(64), gamma(64));
    // The sense: the outward normal against the vector from the minor circle's centre.
    let first = fp2::uv_domain(b, f)?.evaluate(0.5, 0.5);
    let mut sigma = None;
    for q in candidate_uvs(k, b, f, first)? {
        let p = match qbrep::evaluate_surface_point(k, Some(surface), q) {
            Ok(p) => p,
            Err(SolidError::InvalidInput { .. }) => continue,
            Err(e) => return Err(e),
        };
        let v = p - o;
        let radial = x * v.dot(x) + y * v.dot(y);
        let q_len = radial.length();
        if !(q_len.is_finite() && above(q_len, 0.0)) {
            continue;
        }
        let from_circle = v - radial * (major / q_len);
        let len = from_circle.length();
        if !(len.is_finite() && above(len, 0.0)) {
            continue;
        }
        let Some(n) = outward_at(k, b, f, q, fu)? else {
            continue;
        };
        let sense = n.value.dot(from_circle / len);
        if sense.is_finite() && above(sense.abs(), n.bound + gamma(8)) {
            sigma = Some(sense.signum());
            break;
        }
    }
    let Some(sigma) = sigma else {
        return Ok(None);
    };
    let (dx, dy, dz) = (d.dot(x), d.dot(y), d.dot(z));
    let s = Vec3::new(dx, dy, 0.0).length();
    let phi_d = det::atan2(dy, dx);
    if !(s.is_finite() && dz.is_finite() && phi_d.is_finite()) {
        return Ok(None);
    }
    let [c_min, c_max] = if above(s, 0.0) {
        cos_range_on_arc(phi_lo, phi_width, m_phi, phi_d)
    } else {
        [0.0, 0.0]
    };
    let (mut g_lo, mut g_hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for a_val in [s * c_min, s * c_max] {
        let amp = Vec3::new(a_val, dz, 0.0).length();
        if !amp.is_finite() {
            return Ok(None);
        }
        if above(amp, 0.0) {
            let psi_star = det::atan2(dz, a_val);
            if !psi_star.is_finite() {
                return Ok(None);
            }
            let [r_lo, r_hi] = cos_range_on_arc(psi_lo, psi_width, m_psi, psi_star);
            g_lo = g_lo.min(amp * r_lo);
            g_hi = g_hi.max(amp * r_hi);
        } else {
            g_lo = g_lo.min(0.0);
            g_hi = g_hi.max(0.0);
        }
    }
    if !(g_lo.is_finite() && g_hi.is_finite()) {
        return Ok(None);
    }
    let g = gamma(64);
    let (cos_lo, cos_hi) = if sigma > 0.0 {
        (g_lo, g_hi)
    } else {
        (-g_hi, -g_lo)
    };
    let (cos_lo, cos_hi) = ((cos_lo - g).max(-1.0), (cos_hi + g).min(1.0));
    let g = gamma(8);
    let lo = (det::acos(cos_hi) * (1.0 - g) - g).max(0.0);
    let hi = (det::acos(cos_lo) * (1.0 + g) + g).min(PI);
    Ok((lo > 0.0 || hi < PI).then_some([lo, hi]))
}

/// A bound whose orientation is proved from a point in the ball or the one-nappe box.
fn closed_form_interval(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    fu: FaceuseId,
    surface: &Surface,
    d: Vec3,
    circle: Option<ConeNormalCircle>,
) -> Result<Option<[f64; 2]>> {
    // a plane's cone does not depend on the ball, and its sense not on the point
    let plane = matches!(surface.kind(), SurfaceKind::Plane(_));
    let (centre, radius, bounds) = if plane {
        (Vec3::new(0.0, 0.0, 0.0), 0.0, None)
    } else {
        // a ball patch has no proved box there (its net is not among the certified nets):
        // its net's piece over the face's proved UV box holds the face
        let bx = match surface.kind() {
            SurfaceKind::BallPatch(bp) => proved_uv_box(k, b, f, &mut None)?
                .and_then(|uv| bp.net().piece_box(&uv))
                .filter(Extent3d::is_defined),
            _ => crate::query::face::p1::proved_bounding_box(k, b, f, &mut None)?,
        };
        let Some(bx) = bx else {
            return Ok(None);
        };
        let centre = bx.mid();
        (
            centre,
            bx.max_distance_to_point(centre) * (1.0 + gamma(4)),
            Some(bx),
        )
    };
    let ball = surface.normal_cone_in_ball(centre, radius);
    let circle = circle.filter(|c| bounds.is_some_and(|bx| c.has_one_nappe(&bx)));
    if ball.is_none() && circle.is_none() {
        return Ok(None);
    }
    // Read each bound's sense at an outward normal on the surface inside its region.
    let first = fp2::uv_domain(b, f)?.evaluate(0.5, 0.5);
    let mut ball_interval = None;
    let mut circle_interval = None;
    for uv in candidate_uvs(k, b, f, first)? {
        let p = match qbrep::evaluate_surface_point(k, Some(surface), uv) {
            Ok(p) => p,
            Err(SolidError::InvalidInput { .. }) => continue,
            Err(e) => return Err(e),
        };
        let off = (p - centre).length();
        let in_ball = ball.is_some()
            && ball_interval.is_none()
            && off.is_finite()
            && (plane || above(radius, off * (1.0 + gamma(4))));
        let in_box = circle_interval.is_none()
            && circle.is_some()
            && off.is_finite()
            && bounds.is_some_and(|bx| bx.contains_point(p, 0.0));
        if !in_ball && !in_box {
            continue;
        }
        if let Some(n) = outward_at(k, b, f, uv, fu)? {
            if in_ball {
                ball_interval = ball.and_then(|cone| cone.angle_interval(n.value, d));
            }
            if in_box {
                circle_interval = circle.and_then(|normals| normals.interval(n, d));
            }
            if (ball.is_none() || ball_interval.is_some())
                && (circle.is_none() || circle_interval.is_some())
            {
                break;
            }
        }
    }
    Ok(intersect_intervals(ball_interval, circle_interval))
}

/// The full circle of unit normals on one nappe of a circular cone, up to orientation.
#[derive(Clone, Copy)]
struct ConeNormalCircle {
    origin: Vec3,
    axis: Vec3,
    radius_at_origin: f64,
    semi_angle: f64,
}

impl ConeNormalCircle {
    fn of(cone: &Cone) -> Option<Self> {
        let placement = cone.rev().position();
        let (origin, x, y) = placement.canonical();
        let unit = |v: Vec3| (v.length() - 1.0).abs() <= gamma(8);
        if !(cone.rev().planar_generator() && unit(x) && unit(y) && x.dot(y).abs() <= gamma(8)) {
            return None;
        }
        let semi_angle = cone.semi_angle_deg().to_radians();
        let radius_at_origin = cone.base_radius();
        if !(semi_angle.abs() > 0.0
            && semi_angle.abs() < FRAC_PI_2
            && radius_at_origin.is_finite()
            && origin.length().is_finite())
        {
            return None;
        }
        Some(Self {
            origin,
            axis: placement.z_axis(),
            radius_at_origin,
            semi_angle,
        })
    }

    fn has_one_nappe(self, bounds: &Extent3d) -> bool {
        let (sin, cos) = (det::sin(self.semi_angle), det::cos(self.semi_angle));
        let radius = self.radius_at_origin;
        // The signed radius times cos(angle) is affine in height. If every box corner
        // has the same proved sign, the apex plane cannot cut the box.
        let side = |p: Vec3| {
            let value = radius * cos + (p - self.origin).dot(self.axis) * sin;
            let error = gamma(24) * (radius.abs() + p.length() + self.origin.length());
            above(value.abs(), error).then_some(value.is_sign_positive())
        };
        let Some(nappe) = side(bounds.min()) else {
            return false;
        };
        bounds.corners().into_iter().all(|p| side(p) == Some(nappe))
    }

    /// An enclosure in either sense, tight when the build direction follows the cone axis.
    fn axis_interval(self, d: Vec3) -> Option<[f64; 2]> {
        // Allow for the cross product that forms the axis, and the scaling of both vectors.
        let component_error = gamma(4);
        let along = dot(self.axis, d, component_error, component_error);
        let lower = next_down(along.value.abs() - along.bound);
        if !above(lower, 0.0) {
            return None;
        }
        let across = cross_length(self.axis, d, component_error, component_error);
        // The acute tilt is at most its tangent. This keeps the rounding on the small
        // tilt when the axes nearly coincide.
        let tilt = next_up(next_up(across.value + across.bound) / lower);
        let semi_angle = next_up(next_up(self.semi_angle.abs()));
        let spread = next_up(semi_angle + tilt);
        if !above(FRAC_PI_2, spread) {
            return None;
        }
        Some([
            next_down(next_down(FRAC_PI_2) - spread).max(0.0),
            next_up(next_up(FRAC_PI_2) + spread).min(PI),
        ])
    }

    fn interval(self, normal: UnitVector, d: Vec3) -> Option<[f64; 2]> {
        let axial = dot(self.axis, normal.value, gamma(4), normal.bound);
        if !above(axial.value.abs(), axial.bound) {
            return None;
        }
        let axis = self.axis * axial.value.signum();
        let theta = det::atan2(axis.cross(d).length(), axis.dot(d));
        let beta = FRAC_PI_2 - self.semi_angle.abs();
        // The nearest and farthest normals on the circle lie in the axial plane of d.
        let roundoff = gamma(16) * PI;
        let lo = ((theta - beta).abs() - roundoff).max(0.0);
        let hi = (PI - (PI - (theta + beta)).abs() + roundoff).min(PI);
        theta.is_finite().then_some([lo, hi])
    }
}

/// [`interval`] of a face whose normals are given by its exact control net (module docs).
fn net_interval(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    fu: FaceuseId,
    surface: &Surface,
    d: Vec3,
) -> Result<Option<[f64; 2]>> {
    let Some((normals, domain, reversed)) = net_sense(k, b, f, fu, surface)? else {
        return Ok(None);
    };
    normals.interval(k, &domain, reversed, d)
}

/// The normals of face `f`'s exact control net (module docs), the face's proved UV box, and
/// whether its use `fu` turns them against the net's `Du x Dv`; `None` where the net is not
/// read so (a fitted net, a kept sweep, no proved box, no form, no point that decides the
/// sense).
fn net_sense(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    fu: FaceuseId,
    surface: &Surface,
) -> Result<Option<(NetNormals, Extent2d, bool)>> {
    if surface.net_is_fitted() || surface.kept_sweep().is_some() {
        return Ok(None);
    }
    let Some(domain) = proved_uv_box(k, b, f, &mut None)? else {
        return Ok(None);
    };
    let normals = match surface.kind() {
        SurfaceKind::BSpline(net) => match net.gw_nurb() {
            Some(nurb) if net.form() != BSplineSurfaceForm::Polynomial => {
                NetNormals::of(nurb, 0.0, Turns::InBoth)?
            }
            _ => None,
        },
        // On a cylinder the normal turns only around its axis. The net is the one
        // the kernel differentiates, including when the angular parameter is v.
        SurfaceKind::Cone(c) => {
            let rev = c.rev();
            let natural = surface.natural_uv_domain_with_nurb(k)?;
            let full_angle = if rev.swap_uv() {
                domain.v_interval() == natural.v_interval()
            } else {
                domain.u_interval() == natural.u_interval()
            };
            // A full turn offers no trim-specific bound. Avoid subdividing the entire barrel.
            if full_angle && rev.end_angle_deg() - rev.start_angle_deg() >= 360.0 {
                return Ok(None);
            }
            match surface.analytic_base_with_nurb(k)?.gw_nurb() {
                Some(nurb) => NetNormals::of(nurb, 0.0, Turns::across_lines(rev.swap_uv()))?,
                None => None,
            }
        }
        SurfaceKind::SurfOfRevolution(_) => {
            let base = surface.analytic_base_with_nurb(k)?;
            match base.gw_nurb() {
                Some(nurb) if base.form() != BSplineSurfaceForm::Polynomial => {
                    NetNormals::of(nurb, 0.0, Turns::InBoth)?
                }
                _ => None,
            }
        }
        SurfaceKind::SurfOfExtrusion(e) => extrusion_normals(k, e)?,
        _ => None,
    };
    let Some(normals) = normals else {
        return Ok(None);
    };
    // the sense: the outward normal at a point of the box against the net's `Du x Dv` there
    for uv in candidate_uvs(k, b, f, domain.evaluate(0.5, 0.5))? {
        if !domain.contains_point(uv, 0.0) {
            continue;
        }
        let Some(n) = outward_at(k, b, f, uv, fu)? else {
            continue;
        };
        if let Some(reversed) = normals.reversed_at(k, &domain, uv, n.value)? {
            return Ok(Some((normals, domain, reversed)));
        }
    }
    Ok(None)
}

/// What [`normal_angle_past`] finds about a face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NormalPast {
    /// The outward normal turns more than the angle from the direction at `point`, a point
    /// of the face (its surface at `uv`), and everywhere on a piece of the face's surface
    /// about it.
    Somewhere {
        /// The point's surface parameters.
        uv: Point2,
        /// The point.
        point: Point3,
    },
    /// Nowhere on the face does it.
    Nowhere,
}

/// Whether the outward normal of face `f` (the sense of its use `fu`) turns more than `angle`
/// (radians, within `0..=pi`) from `direction` anywhere on the face, with a point of the face
/// where it does; `None` where neither is proved.
///
/// Read from the face's exact control net, for a B-spline face or an extrusion of a B-spline
/// generator, the nets [`normal_angle_interval`] reads (module docs). The net's normal `N` is
/// compared piece by piece with `cos(angle) |N|`, through `N . direction` itself rather than
/// a cone about each piece's normal (`NetNormals::past`), so a face that runs exactly along a
/// direction somewhere (a wall along a pull) is proved within a quarter turn of it, where
/// the interval's cones reach past it by up to their half angle. `Nowhere` holds over the
/// face's whole proved UV box, which holds the face. `Somewhere`'s point is the centre of a
/// piece whose every normal turns past the angle, classified inside the face against its
/// trim by the face's own UV classification (`face_classify_uv`, decisively inside, not on
/// an edge); the classification is the kernel's, within its tolerances.
///
/// Any other surface (an analytic one, a ball patch) is read from its proved interval
/// ([`normal_angle_interval_on_arc`]), whose closed forms are tight: `Nowhere` where it ends
/// within the angle, `Somewhere` (a point of the face) where it starts past it. `None` where that
/// interval straddles the angle or there is none, any net [`normal_angle_interval`] proves
/// nothing for, a direction with a component not finite or of no length (it may be of any
/// length: it is scaled exactly), an angle outside `0..=pi`, a piece left undecided at the last
/// split (the face's normals reaching the angle exactly, or a pole), normals past the angle where
/// no point offered classified inside the face, past the work bound, or a construction the
/// kernel refuses on the way. Thresholds and words are the caller's.
///
/// # Errors
///
/// Cancellation and the errors [`native_failure`] passes on (a spent budget, a call not ported or
/// not prepared, the port's invariants, trims not available, a dangling id, a result not
/// certified); a refused construction is `None`.
pub fn normal_angle_past(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    fu: FaceuseId,
    direction: Vec3,
    angle: f64,
) -> Result<Option<NormalPast>> {
    Ok(native_failure(past(k, b, f, fu, direction, angle))?.flatten())
}

/// [`normal_angle_past`], a construction's refusal as an error.
fn past(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    fu: FaceuseId,
    direction: Vec3,
    angle: f64,
) -> Result<Option<NormalPast>> {
    // scaled exactly, so its length rounds as a unit vector's whatever it is stored as
    let Some(direction) = scaled_direction(direction) else {
        return Ok(None);
    };
    let use_ = b.faceuse(fu)?;
    if use_.face != Some(f) || use_.orientation == OrientType::Unknown {
        return Ok(None);
    }
    let sense = {
        let Some(surface) = fp2::surface(b, f)? else {
            return Ok(None);
        };
        if !matches!(
            surface.kind(),
            SurfaceKind::BSpline(_) | SurfaceKind::SurfOfExtrusion(_)
        ) {
            return past_by_interval(k, b, f, fu, direction, angle);
        }
        net_sense(k, b, f, fu, surface)?
    };
    let Some((normals, domain, reversed)) = sense else {
        return Ok(None);
    };
    let found = normals.past(k, &domain, reversed, direction, angle, &mut |uv| {
        inside_face(k, b, f, uv)
    })?;
    Ok(match found {
        NetPast::Nowhere => Some(NormalPast::Nowhere),
        NetPast::Unknown => None,
        NetPast::Somewhere(uv) => {
            let Some(surface) = fp2::surface(b, f)? else {
                return Ok(None);
            };
            Some(NormalPast::Somewhere {
                uv,
                point: surface.evaluate_point(k, uv)?,
            })
        }
    })
}

/// Whether `uv` classifies decisively inside face `f` ([`face_classify_uv`]): not on an edge,
/// outside or undecided. A classification the kernel can't make (a refused construction) is
/// not taken; the errors [`native_failure`] passes on (a cancel or a spent budget, a call not
/// ported or not prepared, the port's invariants, trims not available, a dangling id, a result
/// not certified) stop the caller.
fn inside_face(k: &Kernel, b: &mut Brep, f: FaceId, uv: Point2) -> Result<bool> {
    Ok(native_failure(face_classify_uv(k, b, f, uv))? == Some(PointClassType::Face))
}

/// [`normal_angle_past`] of a face on a surface other than a net, read from its proved interval
/// ([`normal_angle_interval_on_arc`], the narrowed range the pull-side facts read: closed forms,
/// tight but for rounding): `Nowhere` where its upper end is within `angle`; `Somewhere` where its
/// lower end is past `angle`, at a point of the face's proved UV box that classifies inside it
/// (every point of the face is one; the box's centre, then its quarters', breadth first, at most
/// [`PAST_TRIES`]: the centre of a washer's face is in its hole); else `None`.
fn past_by_interval(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    fu: FaceuseId,
    direction: Vec3,
    angle: f64,
) -> Result<Option<NormalPast>> {
    if !(angle.is_finite() && (0.0..=PI).contains(&angle)) {
        return Ok(None);
    }
    let Some([lo, hi]) = normal_angle_interval_on_arc(k, b, f, fu, direction)? else {
        return Ok(None);
    };
    if hi <= angle {
        return Ok(Some(NormalPast::Nowhere));
    }
    if lo <= angle {
        return Ok(None);
    }
    let Some(domain) = proved_uv_box(k, b, f, &mut None)? else {
        return Ok(None);
    };
    let (found, _) = witness_in_box(k, &domain, PAST_TRIES, &mut |uv| inside_face(k, b, f, uv))?;
    let Some(uv) = found else {
        return Ok(None);
    };
    let Some(surface) = fp2::surface(b, f)? else {
        return Ok(None);
    };
    Ok(Some(NormalPast::Somewhere {
        uv,
        point: surface.evaluate_point(k, uv)?,
    }))
}

/// The normals of the extrusion `e`'s own net, in the face's UV parameters (swapped or not),
/// for a B-spline generator; `None` for another generator or a net with no form here. Its
/// control points are the generator's translated by `E v0` and `E v1` (`E` the extrusion
/// vector, `v0`, `v1` the extrusion range's ends) and taken to homogeneous form, a few
/// roundings each of the sizes `|X| + |w| |E| |v|` (`X` a stored coordinate, `w` its weight):
/// `gamma_16` of the largest such size bounds how far a coefficient is from the exact
/// `C(u) + v E` ([`NetNormals::of`]'s `extra`). `|v|` is the larger of the extrusion range's
/// and the net's knots in that direction (a net reparameterised since it was made keeps its
/// control points). Its normal does not depend on the extrusion parameter: the
/// pieces are halved across the generator only.
fn extrusion_normals(k: &Kernel, e: &SurfOfExtrusion) -> Result<Option<NetNormals>> {
    if !matches!(e.gen_curve().map(Curve::kind), Some(CurveKind::BSpline(_))) {
        return Ok(None);
    }
    let net = e.base_with_nurb(k)?;
    let Some(nurb) = net.gw_nurb() else {
        return Ok(None);
    };
    let Some(extra) = translation_error(nurb, e) else {
        return Ok(None);
    };
    NetNormals::of(nurb, extra, Turns::across_lines(e.swap_uv()))
}

/// The `extra` of [`extrusion_normals`]; `None` where a size is not finite.
fn translation_error(nurb: &NlSurface, e: &SurfOfExtrusion) -> Option<f64> {
    let v = e.step_uv_domain().v_interval();
    let knots = if e.swap_uv() {
        nurb.u_knots()
    } else {
        nurb.v_knots()
    };
    let reach = knots
        .iter()
        .chain(&[v.min(), v.max()])
        .fold(0.0_f64, |m, &x| m.max(x.abs()));
    let ev = e.extrusion_vector();
    let along = ev.x.abs().max(ev.y.abs()).max(ev.z.abs()) * reach;
    let mut size = 0.0_f64;
    for row in nurb.rows() {
        for c in row {
            let w = if c.w == NOW { 1.0 } else { c.w.abs() };
            size = size.max(c.x.abs().max(c.y.abs()).max(c.z.abs()) + w * along);
        }
    }
    let extra = gamma(16) * size;
    extra.is_finite().then_some(extra)
}

/// UV points to try for a sense, in order: `first`, then the middle of each UV trim curve
/// face `f`'s edge uses hold (or read from their mates). Each is only a guess: the caller
/// checks it.
fn candidate_uvs(k: &Kernel, b: &Brep, f: FaceId, first: Point2) -> Result<Vec<Point2>> {
    let mut uvs = vec![first];
    for lu in fp4::upward_loopuses(b, f, false, None)? {
        for eu in eu1::loopuse_edgeuses(b, lu)? {
            if let (Some(c), _) = eu1::uv_trim_curve(b, eu)? {
                match c.evaluate_point(k, c.natural_interval().mid()) {
                    Ok(p) => uvs.push(Point2::new(p.x, p.y)),
                    Err(SolidError::InvalidInput { .. }) => {}
                    Err(e) => return Err(e),
                }
            }
        }
    }
    Ok(uvs)
}

/// The outward normal of `f` at `uv` ([`face_normal_at_uv`]); `None` where it is not
/// defined there (a zero normal, a pole).
fn outward_at(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    uv: Point2,
    fu: FaceuseId,
) -> Result<Option<UnitVector>> {
    match face_normal_at_uv(k, b, f, uv, fu) {
        Ok(n) => Ok(Some(n)),
        Err(SolidError::InvalidInput { .. } | SolidError::Degenerate { .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::geom::extent2d::Extent2d;
    use crate::math::det;
    use crate::math::Point3;
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::nurbs::b_spline_surface::{BSplineSurface, SurfParamType};
    use crate::nurbs::crv_basic::Curve as NurbCurve;
    use crate::nurbs::math::CPoint;
    use crate::surface::ball_patch::BallPatch;
    use crate::surface::sphere::Sphere;
    use crate::surface::torus::{Torus, TorusOptions};
    use crate::topology::brep::sheet::sheet_on;
    use std::f64::consts::PI;

    /// The angle between the unit vectors `n` and `d`.
    fn angle(n: Vec3, d: Vec3) -> f64 {
        det::atan2(n.cross(d).length(), n.dot(d))
    }

    /// A sheet of one face on `surface` over its whole box; each of the face's two uses'
    /// intervals from the unit `d`, checked against the outward normal (`face_normal_at_uv`)
    /// on an 11 x 11 grid of the box (a pole, where it has none, skipped): every angle lies in
    /// the interval, to the normal's own bound, and the interval is within `slack` of the
    /// grid's extremes. The two intervals, by their lower ends.
    fn sheet_intervals(k: &mut Kernel, surface: Surface, d: Vec3, slack: f64) -> [[f64; 2]; 2] {
        sheet_intervals_of(k, surface, d, slack, normal_angle_interval)
    }

    /// One of the module's bounds: [`normal_angle_interval`] or a narrowed one.
    type Bound = fn(&Kernel, &Brep, FaceId, FaceuseId, Vec3) -> Result<Option<[f64; 2]>>;

    /// [`sheet_intervals`] of the bound `query` gives.
    fn sheet_intervals_of(
        k: &mut Kernel,
        surface: Surface,
        d: Vec3,
        slack: f64,
        query: Bound,
    ) -> [[f64; 2]; 2] {
        let (b, f) = sheet_on(k, surface, 1e-6).unwrap();
        let (one, other) = fp2::faceuses(&b, f).unwrap();
        let bx = fp2::surface(&b, f)
            .unwrap()
            .unwrap()
            .natural_uv_domain_with_nurb(k)
            .unwrap();
        let mut got = Vec::new();
        for fu in [one.unwrap(), other.unwrap()] {
            let sense = b.faceuse(fu).unwrap().orientation;
            let [lo, hi] = query(k, &b, f, fu, d)
                .unwrap()
                .unwrap_or_else(|| panic!("{sense:?}: no interval"));
            let (mut least, mut most) = (f64::INFINITY, f64::NEG_INFINITY);
            for i in 0..=10 {
                for j in 0..=10 {
                    let (s, t) = (f64::from(i) / 10.0, f64::from(j) / 10.0);
                    let uv = Point2::new(
                        bx.min().x + s * (bx.max().x - bx.min().x),
                        bx.min().y + t * (bx.max().y - bx.min().y),
                    );
                    let Some(n) = outward_at(k, &b, f, uv, fu).unwrap() else {
                        continue;
                    };
                    let a = angle(n.value, d);
                    let off = 2.0 * n.bound + 1e-12;
                    assert!(
                        (lo - off..=hi + off).contains(&a),
                        "{sense:?} at {uv:?}: {a} outside [{lo}, {hi}]"
                    );
                    least = least.min(a);
                    most = most.max(a);
                }
            }
            assert!(
                lo >= least - slack && hi <= most + slack,
                "{sense:?}: [{lo}, {hi}] against the grid's [{least}, {most}]"
            );
            got.push([lo, hi]);
        }
        got.sort_by(|x, y| x[0].total_cmp(&y[0]));
        [got[0], got[1]]
    }

    /// The paraboloid `z = x^2 + y^2` over `[-a, a]^2`, an exact biquadratic Bezier net
    /// (normal `Du x Dv = (-2 x, -2 y, 1)`), as a B-spline surface.
    fn paraboloid(a: f64) -> Surface {
        let xs = [-a, 0.0, a];
        let zs = [a * a, -a * a, a * a];
        let rows = xs
            .iter()
            .zip(zs)
            .map(|(&x, zx)| {
                xs.iter()
                    .zip(zs)
                    .map(|(&y, zy)| CPoint::new(x, y, zx + zy, NOW))
                    .collect()
            })
            .collect();
        let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let net = NlSurface::new(rows, 2, 2, knots.clone(), knots).unwrap();
        Surface::from(BSplineSurface::from_nurb(net, false))
    }

    /// A B-spline face in both its senses (#23138 review): from `+z` one use's normals turn
    /// `0` to `atan(2 a sqrt 2)` (at the corners) and the other's `pi` less that to `pi`;
    /// from `+x` both a quarter turn less to more `atan(2 a)`. Each interval holds the
    /// outward normal over a grid of the face and its closed form, within `0.05`.
    #[test]
    fn a_b_spline_face_s_interval_holds_its_normals_in_both_senses() {
        let mut k = Kernel::default();
        let a = 0.25;
        let corner = det::atan(2.0 * a * 2.0_f64.sqrt());
        let [up, down] = sheet_intervals(&mut k, paraboloid(a), Vec3::new(0.0, 0.0, 1.0), 0.05);
        assert!(
            up[0] == 0.0 && (corner..=corner + 0.05).contains(&up[1]),
            "{up:?}"
        );
        assert!(
            (PI - corner - 0.05..=PI - corner).contains(&down[0]) && down[1] == PI,
            "{down:?}"
        );
        let side = det::atan(2.0 * a);
        let across = sheet_intervals(&mut k, paraboloid(a), Vec3::new(1.0, 0.0, 0.0), 0.05);
        for [lo, hi] in across {
            assert!(
                (0.5 * PI - side - 0.05..=0.5 * PI - side).contains(&lo),
                "{lo}"
            );
            assert!(
                (0.5 * PI + side..=0.5 * PI + side + 0.05).contains(&hi),
                "{hi}"
            );
        }
    }

    /// Each sense's [`normal_angle_interval_on_arc`] of a sheet of `surface` from `d`, sorted by
    /// its least angle: checked to hold the normals at a grid of points and to come within
    /// `slack` of the grid's range, as [`sheet_intervals`] checks [`normal_angle_interval`]'s, and
    /// never wider than [`normal_angle_interval`] for the same use.
    fn arc_sheet_intervals(k: &mut Kernel, surface: Surface, d: Vec3, slack: f64) -> [[f64; 2]; 2] {
        let (b, f) = sheet_on(k, surface, 1e-6).unwrap();
        let (one, other) = fp2::faceuses(&b, f).unwrap();
        let bx = fp2::surface(&b, f)
            .unwrap()
            .unwrap()
            .natural_uv_domain_with_nurb(k)
            .unwrap();
        let mut got = Vec::new();
        for fu in [one.unwrap(), other.unwrap()] {
            let sense = b.faceuse(fu).unwrap().orientation;
            let [lo, hi] = normal_angle_interval_on_arc(k, &b, f, fu, d)
                .unwrap()
                .unwrap_or_else(|| panic!("{sense:?}: no interval"));
            if let Some([wlo, whi]) = normal_angle_interval(k, &b, f, fu, d).unwrap() {
                assert!(
                    lo >= wlo - 1e-12 && hi <= whi + 1e-12,
                    "{sense:?}: [{lo}, {hi}] wider than [{wlo}, {whi}]"
                );
            }
            let (mut least, mut most) = (f64::INFINITY, f64::NEG_INFINITY);
            for i in 0..=10 {
                for j in 0..=10 {
                    let (s, t) = (f64::from(i) / 10.0, f64::from(j) / 10.0);
                    let uv = Point2::new(
                        bx.min().x + s * (bx.max().x - bx.min().x),
                        bx.min().y + t * (bx.max().y - bx.min().y),
                    );
                    let Some(n) = outward_at(k, &b, f, uv, fu).unwrap() else {
                        continue;
                    };
                    let a = angle(n.value, d);
                    let off = 2.0 * n.bound + 1e-12;
                    assert!(
                        (lo - off..=hi + off).contains(&a),
                        "{sense:?} at {uv:?}: {a} outside [{lo}, {hi}]"
                    );
                    least = least.min(a);
                    most = most.max(a);
                }
            }
            assert!(
                lo >= least - slack && hi <= most + slack,
                "{sense:?}: [{lo}, {hi}] against the grid's [{least}, {most}]"
            );
            got.push([lo, hi]);
        }
        got.sort_by(|x, y| x[0].total_cmp(&y[0]));
        [got[0], got[1]]
    }

    /// A cylinder face less than a whole turn bounds its normals by their own arc, to rounding
    /// (the net's pieces reached about 0.0175° past a quarter round's, more than a draft's
    /// undercut slack): about the axis `Z`, over the angles `[a0, a1]`, from `d` with
    /// `s = |d square to Z|`, one use's normals run over `acos(s cos(phi - phi_d))` on the
    /// arc, the other's `pi` less those, swapped parameters or not.
    #[test]
    fn a_partial_cylinder_bounds_its_normals_by_their_own_arc() {
        let sheet_intervals = arc_sheet_intervals;
        let mut k = Kernel::default();
        let deg = PI / 180.0;
        let acos = |c: f64| det::acos(c);
        for swap in [false, true] {
            for (a0, a1, d, want) in [
                // a quarter round seen across its axis from one end of the arc
                (0.0, 90.0, Vec3::X, [0.0, 0.5 * PI]),
                // an arc that holds neither phi_d nor its opposite: its ends bound it
                (30.0, 60.0, Vec3::X, [30.0 * deg, 60.0 * deg]),
                // phi_d inside the arc: the least angle is 0
                (
                    0.0,
                    90.0,
                    Vec3::new(1.0, 1.0, 0.0) * det::sqrt(0.5),
                    [0.0, 45.0 * deg],
                ),
                // d tilted toward the axis: s = 0.6
                (0.0, 90.0, Vec3::new(0.6, 0.0, 0.8), [acos(0.6), 0.5 * PI]),
            ] {
                let cylinder = Cone::new_bounded(
                    Vec3::ZERO,
                    Vec3::X,
                    Vec3::Y,
                    2.0,
                    2.0,
                    a0,
                    a1,
                    1.0,
                    swap,
                    false,
                    false,
                );
                let [out, inward] = sheet_intervals(&mut k, Surface::from(cylinder), d, 0.01);
                let close = |got: [f64; 2], want: [f64; 2]| {
                    (got[0] - want[0]).abs() < 1e-9 && (got[1] - want[1]).abs() < 1e-9
                };
                assert!(
                    close(out, want),
                    "{swap} [{a0}, {a1}] {d:?}: {out:?}, want {want:?}"
                );
                let other = [PI - want[1], PI - want[0]];
                assert!(
                    close(inward, other),
                    "{swap} [{a0}, {a1}] {d:?}: {inward:?}, want {other:?}"
                );
            }
        }
    }

    /// #35612 (QA): a half-cone (radius 2 to 2.5 over a height of 1, so a half angle `alpha =
    /// atan 0.5`, over the angles -90° to 90°) is bounded by its own normals' arc as a cylinder is:
    /// seen across its axis (from +x) its outward normals turn from `alpha` (at phi = 0) to a
    /// quarter turn (its edges), and the other use's from a quarter turn to `pi - alpha`; seen
    /// along its axis every normal makes one angle, a quarter turn plus `alpha`, or less it. Both
    /// within rounding, where the closed forms reach past a quarter turn (a tapered slot's ends
    /// read as undercuts).
    #[test]
    fn a_partial_cone_bounds_its_normals_by_their_own_arc() {
        let mut k = Kernel::default();
        let alpha = det::atan(0.5);
        for swap in [false, true] {
            for (d, want) in [
                (Vec3::X, [alpha, 0.5 * PI]),
                (
                    Vec3::new(0.0, 0.0, 1.0),
                    [0.5 * PI + alpha, 0.5 * PI + alpha],
                ),
            ] {
                let cone = Cone::new_bounded(
                    Vec3::ZERO,
                    Vec3::X,
                    Vec3::Y,
                    2.0,
                    2.5,
                    -90.0,
                    90.0,
                    1.0,
                    swap,
                    false,
                    false,
                );
                let [first, second] = arc_sheet_intervals(&mut k, Surface::from(cone), d, 0.01);
                let close = |got: [f64; 2], want: [f64; 2]| {
                    (got[0] - want[0]).abs() < 1e-9 && (got[1] - want[1]).abs() < 1e-9
                };
                let other = [PI - want[1], PI - want[0]];
                let (lower, upper) = if want[0] <= other[0] {
                    (want, other)
                } else {
                    (other, want)
                };
                assert!(
                    close(first, lower) && close(second, upper),
                    "{swap} {d:?}: {first:?} {second:?}, want {lower:?} {upper:?}"
                );
            }
        }
    }

    /// A whole turn of a cylinder has no arc to bound its normals by: its normals face every
    /// way square to its axis, so from a direction across the axis their angles run the whole
    /// `0..=pi`, and any bound must hold them all (or prove nothing). Its parameters' two ends
    /// can evaluate to one point, as about an axis at (0, 10, 0), which must not read as an arc
    /// of no width.
    #[test]
    fn a_whole_turn_of_a_cylinder_is_not_bounded_as_an_arc() {
        let mut k = Kernel::default();
        for origin in [Vec3::ZERO, Vec3::new(0.0, 10.0, 0.0)] {
            for swap in [false, true] {
                let cylinder = Cone::new_bounded(
                    origin,
                    Vec3::X,
                    Vec3::Y,
                    2.0,
                    2.0,
                    0.0,
                    360.0,
                    1.0,
                    swap,
                    false,
                    false,
                );
                let (b, f) = sheet_on(&mut k, Surface::from(cylinder), 1e-6).unwrap();
                let (one, other) = fp2::faceuses(&b, f).unwrap();
                for fu in [one.unwrap(), other.unwrap()] {
                    if let Some([lo, hi]) =
                        normal_angle_interval_on_arc(&k, &b, f, fu, Vec3::X).unwrap()
                    {
                        assert!(
                            lo <= 1e-9 && hi >= PI - 1e-9,
                            "{origin:?} {swap}: [{lo}, {hi}] leaves normals out"
                        );
                    }
                }
            }
        }
    }

    /// The round on a rim (#31821): a whole turn of a ring torus over a quarter of its minor
    /// circle, whose ball reaches the axis. From the axis the outward normals of one use turn
    /// `0` to a quarter turn (the upper outer quarter) or a quarter turn to `pi` (the lower
    /// one), and from a tilted direction by the tilt more to either side.
    #[test]
    fn a_whole_turn_of_a_torus_round_bounds_its_normals_by_their_heights() {
        let mut k = Kernel::default();
        let tilted = Vec3::new(0.6, 0.0, 0.8);
        let tilt = angle(Vec3::Z, tilted);
        for origin in [Vec3::ZERO, Vec3::new(3.0, -40.0, 8.0)] {
            for (from, to, centre) in [(0.0, 90.0, PI * 0.25), (270.0, 360.0, PI * 0.75)] {
                let torus = |k: &Kernel| {
                    let mut torus = Torus::new(
                        k,
                        origin,
                        Vec3::X,
                        Vec3::Y,
                        Extent2d::from_bounds(0.0, from, 360.0, to),
                        8.0,
                        2.0,
                        TorusOptions::default(),
                    )
                    .unwrap();
                    torus.make_nurb(k).unwrap();
                    Surface::from(torus)
                };
                let surface = torus(&k);
                let [near, far] = sheet_intervals_of(
                    &mut k,
                    surface,
                    Vec3::Z,
                    0.01,
                    normal_angle_interval_on_rounds,
                );
                // the outer use faces away from the minor circle, the other back at it
                let (outer, inner) = if centre < PI * 0.5 {
                    (near, far)
                } else {
                    (far, near)
                };
                for ([lo, hi], centre) in [(outer, centre), (inner, PI - centre)] {
                    assert!(
                        (lo - (centre - PI * 0.25)).abs() < 1e-5,
                        "{origin:?} {from}: {lo}"
                    );
                    assert!(
                        (hi - (centre + PI * 0.25)).abs() < 1e-5,
                        "{origin:?} {from}: {hi}"
                    );
                }
                // the grid's 36 degree steps about the axis miss the tilted direction itself
                let surface = torus(&k);
                let rounds = normal_angle_interval_on_rounds;
                for [lo, hi] in sheet_intervals_of(&mut k, surface, tilted, 0.05, rounds) {
                    let centre = if lo < PI * 0.25 { PI * 0.25 } else { PI * 0.75 };
                    assert!(
                        (lo - (centre - PI * 0.25 - tilt).max(0.0)).abs() < 1e-5,
                        "{lo}"
                    );
                    assert!(
                        (hi - (centre + PI * 0.25 + tilt).min(PI)).abs() < 1e-5,
                        "{hi}"
                    );
                }
                // the shared bound is as it was: the ball of a whole turn reaches the axis
                let surface = torus(&k);
                let (b, f) = sheet_on(&mut k, surface, 1e-6).unwrap();
                let (one, other) = fp2::faceuses(&b, f).unwrap();
                for fu in [one.unwrap(), other.unwrap()] {
                    assert_eq!(normal_angle_interval(&k, &b, f, fu, Vec3::Z).unwrap(), None);
                }
            }
        }
    }

    /// A partial ring torus whose bounding ball exceeds its minor radius (for example a fillet
    /// blend on a wide curved wall, major 46, minor 6, major arc 32 deg, minor arc 90..180 deg)
    /// proves nothing under the ball bound (`normal_angle_interval`), yet its exact UV arcs
    /// bound its normals to rounding (`normal_angle_interval_on_arcs`), including at exact
    /// 90-degree tangency, for any `swap_uv` and `inside_out`. A full torus (360 x 360 deg)
    /// still proves nothing.
    #[test]
    fn a_partial_ring_torus_bounds_its_normals_by_its_uv_arcs() {
        let mut k = Kernel::default();
        let origin = Vec3::new(0.0, 51.96152422706632, 24.0);
        let d = Vec3::new(0.0, -1.0, 0.0);
        for swap_uv in [false, true] {
            for inside_out in [false, true] {
                let opts = TorusOptions {
                    swap_uv,
                    inside_out,
                    ..TorusOptions::default()
                };
                let make = |k: &Kernel| {
                    let mut t = Torus::new(
                        k,
                        origin,
                        Vec3::X,
                        Vec3::Y,
                        Extent2d::from_bounds(-106.0, 90.0, -74.0, 180.0),
                        46.0,
                        6.0,
                        opts.clone(),
                    )
                    .unwrap();
                    t.make_nurb(k).unwrap();
                    Surface::from(t)
                };
                // The shared ball bound returns None because the 25 mm box's ball swallows the
                // minor-circle spine (radius 6).
                let s = make(&k);
                let (b, f) = sheet_on(&mut k, s, 1e-6).unwrap();
                let (one, other) = fp2::faceuses(&b, f).unwrap();
                for fu in [one.unwrap(), other.unwrap()] {
                    assert_eq!(normal_angle_interval(&k, &b, f, fu, d).unwrap(), None);
                }
                // Exact UV-arc bound: one use faces into -Y (0..pi/2, tangent at psi = 90 deg),
                // the other away (pi/2..pi).
                let s = make(&k);
                let [toward, away] =
                    sheet_intervals_of(&mut k, s, d, 1e-2, normal_angle_interval_on_arcs);
                assert!(
                    toward[0].abs() < 1e-9 && (toward[1] - 0.5 * PI).abs() < 1e-9,
                    "{swap_uv} {inside_out}: toward={toward:?}"
                );
                assert!(
                    (away[0] - 0.5 * PI).abs() < 1e-9 && (away[1] - PI).abs() < 1e-9,
                    "{swap_uv} {inside_out}: away={away:?}"
                );
            }
        }
        // An interior patch [15, 75] x [20, 70] against a tilted direction d = (0.6, 0, 0.8):
        // cos(phi) in [cos(75 deg), cos(15 deg)], A = 0.6 * cos(phi), dz = 0.8.
        let deg = PI / 180.0;
        let mut t = Torus::new(
            &k,
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            Extent2d::from_bounds(15.0, 20.0, 75.0, 70.0),
            20.0,
            4.0,
            TorusOptions::default(),
        )
        .unwrap();
        t.make_nurb(&k).unwrap();
        let tilted = Vec3::new(0.6, 0.0, 0.8);
        let [near, far] = sheet_intervals_of(
            &mut k,
            Surface::from(t),
            tilted,
            0.02,
            normal_angle_interval_on_arcs,
        );
        // Max dot on [15, 75] x [20, 70]: phi = 15 deg (A = 0.6 cos 15), psi* = atan2(0.8, A)
        // = 54.09 deg in [20, 70], so max = hypot(A, 0.8).
        // Min dot: phi = 75 deg (A = 0.6 cos 75), psi = 20 deg -> A cos 20 + 0.8 sin 20.
        let a_hi = 0.6 * det::cos(15.0 * deg);
        let a_lo = 0.6 * det::cos(75.0 * deg);
        let want_lo = det::acos(Vec3::new(a_hi, 0.8, 0.0).length());
        let want_hi = det::acos(a_lo * det::cos(20.0 * deg) + 0.8 * det::sin(20.0 * deg));
        assert!(
            (near[0] - want_lo).abs() < 1e-9 && (near[1] - want_hi).abs() < 1e-9,
            "near={near:?}, want=[{want_lo}, {want_hi}]"
        );
        assert!(
            (far[0] - (PI - want_hi)).abs() < 1e-9 && (far[1] - (PI - want_lo)).abs() < 1e-9,
            "far={far:?}"
        );
        // Full 360 x 360 torus: normals span all directions, so no narrowed interval is claimed.
        let mut full = Torus::new(
            &k,
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            Extent2d::from_bounds(0.0, 0.0, 360.0, 360.0),
            20.0,
            4.0,
            TorusOptions::default(),
        )
        .unwrap();
        full.make_nurb(&k).unwrap();
        let (b, f) = sheet_on(&mut k, Surface::from(full), 1e-6).unwrap();
        let (one, other) = fp2::faceuses(&b, f).unwrap();
        for fu in [one.unwrap(), other.unwrap()] {
            if let Some([lo, hi]) = normal_angle_interval_on_arcs(&k, &b, f, fu, d).unwrap() {
                assert!(lo <= 1e-9 && hi >= PI - 1e-9, "[{lo}, {hi}]");
            }
        }
    }

    /// A non-uniformly parameterised rational circle generator covering 330 degrees
    /// (`0 -> 90 -> 180 -> 270 -> 330` degrees with knot breaks at `0, 0.01, 0.02, 0.03, 1`):
    /// uniform sampling at 8 steps would jump 275 degrees in the first step and wrap onto the
    /// complementary 30-degree wedge, missing `psi = 180` degrees. Exact Bezier-patch
    /// decomposition certifies the true 330-degree arc and exact normal-angle bounds.
    #[test]
    fn a_non_uniformly_parameterised_torus_is_certified_without_sampling() {
        let mut k = Kernel::default();
        let major = 20.0;
        let minor = 4.0;
        let w45 = 0.5_f64.sqrt();
        let w30 = 0.75_f64.sqrt();
        let rpt = |x: f64, z: f64, w: f64| CPoint::new(x * w, 0.0, z * w, w);
        let pw = vec![
            rpt(major + minor, 0.0, 1.0),
            rpt(major + minor, minor, w45),
            rpt(major, minor, 1.0),
            rpt(major - minor, minor, w45),
            rpt(major - minor, 0.0, 1.0),
            rpt(major - minor, -minor, w45),
            rpt(major, -minor, 1.0),
            rpt(major + minor / 3.0_f64.sqrt(), -minor, w30),
            rpt(major + minor * w30, -0.5 * minor, 1.0),
        ];
        let knots = vec![
            0.0, 0.0, 0.0, 0.01, 0.01, 0.02, 0.02, 0.03, 0.03, 1.0, 1.0, 1.0,
        ];
        let cur = NurbCurve::new(pw, 2, knots).unwrap();
        let gen = Curve::from(BSplineCurve::from_nurb(cur, 3, false));
        let make = |k: &Kernel, swap_uv: bool| {
            let mut t = Torus::new(
                k,
                Vec3::ZERO,
                Vec3::X,
                Vec3::Y,
                Extent2d::from_bounds(-15.0, 0.0, 15.0, 330.0),
                major,
                minor,
                TorusOptions {
                    swap_uv,
                    inside_out: false,
                    circle_nurb: Some(gen.clone()),
                },
            )
            .unwrap();
            t.make_nurb(k).unwrap();
            Surface::from(t)
        };
        let deg = PI / 180.0;
        // Direction pointing into the centre of the missing 30-degree minor wedge (-15 deg):
        // outward normals span [15 deg, 180 deg] from `d_gap`, inward [0 deg, 165 deg].
        let d_gap = Vec3::new(det::cos(15.0 * deg), 0.0, -det::sin(15.0 * deg));
        for swap_uv in [false, true] {
            let s = make(&k, swap_uv);
            let (b, f) = sheet_on(&mut k, s, 1e-6).unwrap();
            let (one, other) = fp2::faceuses(&b, f).unwrap();
            // Against +X, psi = 0 gives angle 0 and psi = 180 gives angle pi: no narrower bound
            // may be claimed.
            for fu in [one.unwrap(), other.unwrap()] {
                if let Some([lo, hi]) =
                    normal_angle_interval_on_arcs(&k, &b, f, fu, Vec3::X).unwrap()
                {
                    assert!(lo <= 1e-9 && hi >= PI - 1e-9, "{swap_uv}: [{lo}, {hi}]");
                }
            }
            // Against `d_gap`, the exact certified intervals are [0, 165 deg] and [15 deg, 180 deg].
            let mut got = Vec::new();
            for fu in [one.unwrap(), other.unwrap()] {
                got.push(
                    normal_angle_interval_on_arcs(&k, &b, f, fu, d_gap)
                        .unwrap()
                        .expect("missing 30-degree wedge yields a nontrivial certified interval"),
                );
            }
            got.sort_by(|a, b| a[0].total_cmp(&b[0]));
            let (inward, outward) = (got[0], got[1]);
            assert!(
                inward[0].abs() < 1e-9 && (inward[1] - 165.0 * deg).abs() < 1e-9,
                "{swap_uv}: inward={inward:?}"
            );
            assert!(
                (outward[0] - 15.0 * deg).abs() < 1e-9 && (outward[1] - PI).abs() < 1e-9,
                "{swap_uv}: outward={outward:?}"
            );
        }
    }

    #[test]
    fn a_full_frustum_bounds_its_normal_angles_in_both_senses() {
        let mut k = Kernel::default();
        let d = Vec3::new(0.6, 0.0, 0.8);
        let tilt = angle(Vec3::Z, d);
        for swap in [false, true] {
            let cone = Cone::new_bounded(
                Vec3::ZERO,
                Vec3::X,
                Vec3::Y,
                2.0,
                3.0,
                0.0,
                360.0,
                1.0,
                swap,
                false,
                false,
            );
            let [up, down] = sheet_intervals(&mut k, Surface::from(cone), d, 0.01);
            for ([lo, hi], centre) in [(up, PI * 0.25), (down, PI * 0.75)] {
                assert!((lo - (centre - tilt)).abs() < 1e-12, "{swap}: {lo}");
                assert!((hi - (centre + tilt)).abs() < 1e-12, "{swap}: {hi}");
            }
        }
    }

    /// The parabola `y = x^2`, `x` in `[-a, a]` (a quadratic Bezier over `[0, 2]`), extruded
    /// 1 along `+z`, its generator along the net's `u` or, swapped, its `v`.
    fn parabola_extrusion(k: &Kernel, a: f64, swap: bool) -> Surface {
        let pw = vec![
            CPoint::new(-a, a * a, 0.0, NOW),
            CPoint::new(0.0, -a * a, 0.0, NOW),
            CPoint::new(a, a * a, 0.0, NOW),
        ];
        let cur = NurbCurve::new(pw, 2, vec![0.0, 0.0, 0.0, 2.0, 2.0, 2.0]).unwrap();
        let gen = Curve::from(BSplineCurve::from_nurb(cur, 3, false));
        let domain = Extent2d::from_bounds(0.0, 0.0, 2.0, 1.0);
        let start = Point3::new(-a, a * a, 0.0);
        let mut e =
            SurfOfExtrusion::new(k, gen, start, Vec3::new(0.0, 0.0, 1.0), domain, swap).unwrap();
        e.make_nurb(k).unwrap();
        Surface::from(e)
    }

    /// A revolved B-spline profile bounds its normals in both senses, swapped or not: the
    /// parabola `r(z) = 2 + a z^2` for `z` in `[-1, 1]` revolved by `60°` about `Z` has meridian
    /// normal proportional to `(1, 0, -2 a z)` in the generator plane (tilt up to `atan(2 a)`
    /// from the radial direction). Seen along the sweep bisector `(cos 30°, sin 30°, 0)` every
    /// outward normal stays within `acos(cos(30°) / sqrt(1 + 4 a^2))`, and seen along `+Z`
    /// within `[pi/2 - atan(2 a), pi/2 + atan(2 a)]`.
    #[test]
    fn a_revolved_b_spline_face_bounds_its_normals_in_both_senses() {
        use crate::surface::surf_of_revolution::SurfOfRevolution;
        let mut k = Kernel::default();
        let a = 0.25;
        let pw = vec![
            CPoint::new(2.0 + a, 0.0, -1.0, NOW),
            CPoint::new(2.0 - a, 0.0, 0.0, NOW),
            CPoint::new(2.0 + a, 0.0, 1.0, NOW),
        ];
        let cur = NurbCurve::new(pw, 2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).unwrap();
        let gen = Curve::from(BSplineCurve::from_nurb(cur, 3, false));
        let bisector = Vec3::new(det::cos(PI / 6.0), det::sin(PI / 6.0), 0.0);
        let max_radial = det::acos(det::cos(PI / 6.0) / det::sqrt(1.0 + 4.0 * a * a));
        let tilt = det::atan(2.0 * a);
        for swap in [false, true] {
            let domain = Extent2d::from_bounds(0.0, 0.0, 60.0, 1.0);
            let mut rev =
                SurfOfRevolution::new(&k, gen.clone(), Vec3::ZERO, Vec3::X, Vec3::Y, domain, swap)
                    .unwrap();
            rev.make_nurb(&k).unwrap();
            let surface = Surface::from(rev);
            assert!(matches!(surface.kind(), SurfaceKind::SurfOfRevolution(_)));
            let [toward, away] = sheet_intervals(&mut k, surface.clone(), bisector, 0.05);
            assert!(
                toward[0] == 0.0 && (max_radial..=max_radial + 0.05).contains(&toward[1]),
                "{swap}: {toward:?} vs {max_radial}"
            );
            assert!(
                (PI - max_radial - 0.05..=PI - max_radial).contains(&away[0]) && away[1] == PI,
                "{swap}: {away:?}"
            );
            let axial = sheet_intervals(&mut k, surface, Vec3::Z, 0.05);
            for [lo, hi] in axial {
                assert!(
                    (0.5 * PI - tilt - 0.05..=0.5 * PI - tilt).contains(&lo),
                    "{swap}: {lo}"
                );
                assert!(
                    (0.5 * PI + tilt..=0.5 * PI + tilt + 0.05).contains(&hi),
                    "{swap}: {hi}"
                );
            }
        }
    }

    /// A revolved B-spline face swept past a quarter turn (0°..120°) turns its normals past 90°
    /// from `+X`, so its interval must reach past `pi / 2` (never falsely proving a blocking
    /// face).
    #[test]
    fn a_revolved_face_turning_past_ninety_degrees_is_not_bounded_below_a_quarter_turn() {
        use crate::surface::surf_of_revolution::SurfOfRevolution;
        let mut k = Kernel::default();
        let pw = vec![
            CPoint::new(4.0, 0.0, 0.0, NOW),
            CPoint::new(5.0, 0.0, 2.0, NOW),
            CPoint::new(4.0, 0.0, 4.0, NOW),
        ];
        let cur = NurbCurve::new(pw, 2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).unwrap();
        let gen = Curve::from(BSplineCurve::from_nurb(cur, 3, false));
        let domain = Extent2d::from_bounds(0.0, 0.0, 120.0, 1.0);
        let mut rev =
            SurfOfRevolution::new(&k, gen, Vec3::ZERO, Vec3::X, Vec3::Y, domain, false).unwrap();
        rev.make_nurb(&k).unwrap();
        let [first, second] = sheet_intervals(&mut k, Surface::from(rev), Vec3::X, 0.05);
        assert!(first[1] > 2.0 * PI / 3.0 - 0.01, "{first:?}");
        assert!(second[1] > 2.0 * PI / 3.0 - 0.01, "{second:?}");
    }

    /// An extruded B-spline profile with and without `swap_uv` (#23138 review: a swapped
    /// extrusion's parameters were read as the generator's): its normal is along
    /// `(2 x, -1, 0)`, so from `+y` one use's normals turn `0` to `atan(2 a)` and the other's
    /// `pi` less that to `pi`, the same swapped or not; each holds a grid of the face. The
    /// swapped net's domain is the unswapped one's turned (generator `[0, 2]` along `v`).
    #[test]
    fn an_extruded_profile_s_interval_is_the_same_swapped_or_not() {
        let mut k = Kernel::default();
        let a = 0.5;
        let exact = det::atan(2.0 * a);
        let y = Vec3::new(0.0, 1.0, 0.0);
        for swap in [false, true] {
            let surface = parabola_extrusion(&k, a, swap);
            assert!(matches!(surface.kind(), SurfaceKind::SurfOfExtrusion(_)));
            let bx = surface.natural_uv_domain_with_nurb(&k).unwrap();
            let generator_along_v = bx.max().y > 1.5;
            assert_eq!(generator_along_v, swap, "{bx:?}");
            let [toward, away] = sheet_intervals(&mut k, surface, y, 0.05);
            assert!(
                toward[0] == 0.0 && (exact..=exact + 0.05).contains(&toward[1]),
                "{swap}: {toward:?}"
            );
            assert!(
                (PI - exact - 0.05..=PI - exact).contains(&away[0]) && away[1] == PI,
                "{swap}: {away:?}"
            );
        }
    }

    /// The piece `[u0, u1] x [v0, v1]` (fractions of its box) of the net of the sphere of
    /// radius `r` about `c`.
    fn sphere_piece(k: &Kernel, c: Point3, r: f64, u: [f64; 2], v: [f64; 2]) -> BSplineSurface {
        let sp = Sphere::create_canonical(k, &Axis2Placement::new(c, Vec3::X, Vec3::Y), r).unwrap();
        let mut s = Surface::from(sp.base().base().copy());
        for (param, [lo, hi]) in [(SurfParamType::U, u), (SurfParamType::V, v)] {
            let bx = s.natural_uv_domain_with_nurb(k).unwrap();
            let (a, b) = match param {
                SurfParamType::U => (bx.min().x, bx.max().x),
                _ => (bx.min().y, bx.max().y),
            };
            if hi < 1.0 {
                s = s.split_at(k, a + hi * (b - a), param).unwrap().0;
            }
            if lo > 0.0 {
                // the new box's start is `a`; the cut at `lo` of the old box
                s = s.split_at(k, a + lo * (b - a), param).unwrap().1;
            }
        }
        match s.kind() {
            SurfaceKind::BSpline(net) => net.copy(),
            other => panic!("a sphere's piece is a B-spline: {other:?}"),
        }
    }

    /// A ball patch is bounded by its sphere (#23138 review): a piece of a sphere's net as a
    /// ball patch, from the direction to its middle, has one use's normals from `0` and the
    /// other's to `pi`, each holding a grid of the face; the same net on a sphere it is not
    /// on (its centre moved) proves nothing. A cap to the pole: as a ball patch it is
    /// bounded (the sphere's normal is radial at the pole), as a plain B-spline net it is
    /// not (`Du x Dv` vanishes at the pole, so no cone holds it).
    #[test]
    fn a_ball_patch_is_bounded_by_its_sphere_and_a_net_s_pole_by_nothing() {
        let mut k = Kernel::default();
        let c = Point3::new(0.5, -1.0, 2.0);
        let r = 1.5;
        let piece = sphere_piece(&k, c, r, [0.3, 0.4], [0.55, 0.65]);
        let patch = Surface::from(BallPatch::create(&piece, c, r).unwrap());
        let bx = patch.natural_uv_domain_with_nurb(&k).unwrap();
        let mid = patch.evaluate_point(&k, bx.evaluate(0.5, 0.5)).unwrap();
        let d = (mid - c) / (mid - c).length();
        let [out, inward] = sheet_intervals(&mut k, patch, d, 0.3);
        assert!(out[0] == 0.0 && inward[1] == PI, "{out:?} {inward:?}");
        let off =
            Surface::from(BallPatch::create(&piece, c + Vec3::new(0.1, 0.0, 0.0), r).unwrap());
        let (b, f) = sheet_on(&mut k, off, 1e-6).unwrap();
        let (one, other) = fp2::faceuses(&b, f).unwrap();
        for fu in [one.unwrap(), other.unwrap()] {
            assert_eq!(normal_angle_interval(&k, &b, f, fu, d).unwrap(), None);
        }
        let cap = sphere_piece(&k, c, r, [0.25, 0.5], [0.8, 1.0]);
        let up = Vec3::new(0.0, 0.0, 1.0);
        sheet_intervals(
            &mut k,
            Surface::from(BallPatch::create(&cap, c, r).unwrap()),
            up,
            0.6,
        );
        let (b, f) = sheet_on(&mut k, Surface::from(cap), 1e-6).unwrap();
        let (one, other) = fp2::faceuses(&b, f).unwrap();
        for fu in [one.unwrap(), other.unwrap()] {
            assert_eq!(normal_angle_interval(&k, &b, f, fu, up).unwrap(), None);
        }
    }

    /// A cap round a sphere's pole, too wide for the ball round its box to prove anything, is bounded
    /// by how far it reaches along the direction (#40855): along the pole its outward normals turn `0`
    /// to the cap's half angle. From a tilted direction no normal is left out. The whole sphere is
    /// bounded by nothing.
    #[test]
    fn a_cap_round_a_sphere_s_pole_bounds_its_normals_by_its_reach() {
        use crate::surface::sphere::{Sphere, SphereOptions};
        let mut k = Kernel::default();
        let sphere = |k: &Kernel, from: f64| {
            let mut s = Sphere::new(
                k,
                Point3::new(0.5, -1.0, 2.0),
                Vec3::X,
                Vec3::Y,
                Extent2d::from_bounds(0.0, from, 360.0, 90.0),
                15.0,
                SphereOptions::default(),
            )
            .unwrap();
            s.make_nurb(k).unwrap();
            Surface::from(s)
        };
        let arcs = normal_angle_interval_on_arcs;
        for from in [45.0_f64, 20.0] {
            let cap = sphere(&k, from);
            let [out, inward] = sheet_intervals_of(&mut k, cap, Vec3::Z, 1e-3, arcs);
            let half = (90.0 - from).to_radians();
            assert!(out[0] < 1e-3 && (out[1] - half).abs() < 1e-5, "{out:?}");
            assert!(
                (inward[0] - (PI - half)).abs() < 1e-5 && inward[1] > PI - 1e-3,
                "{inward:?}"
            );
            let cap = sphere(&k, from);
            let (b, f) = sheet_on(&mut k, cap, 1e-6).unwrap();
            let (one, other) = fp2::faceuses(&b, f).unwrap();
            for fu in [one.unwrap(), other.unwrap()] {
                assert_eq!(normal_angle_interval(&k, &b, f, fu, Vec3::Z).unwrap(), None);
            }
        }
        let cap = sphere(&k, 45.0);
        sheet_intervals_of(&mut k, cap, Vec3::new(0.2, -0.1, 1.0), 0.5, arcs);
        // 45 degrees off the axis of a cap of 38, the box's corners reach past a right angle and the
        // normals, 7 to 83 degrees off, do not (a cosine a hair under 1 is an angle well over 0, so the
        // near end is the looser one)
        let cap = sphere(&k, 52.0);
        let tilted = Vec3::new(1.0, 1.0, core::f64::consts::SQRT_2);
        let [out, _] = sheet_intervals_of(&mut k, cap, tilted, 0.2, arcs);
        assert!((out[1] - 83.0_f64.to_radians()).abs() < 0.03, "{out:?}");
        let whole = sphere(&k, -90.0);
        let (b, f) = sheet_on(&mut k, whole, 1e-6).unwrap();
        let (one, _) = fp2::faceuses(&b, f).unwrap();
        assert_eq!(arcs(&k, &b, f, one.unwrap(), Vec3::Z).unwrap(), None);
    }

    /// A B-spline sheet on `surface` over the parameter box `bx` (a face on part of the
    /// surface), and that face.
    fn sheet_over(k: &mut Kernel, surface: Surface, bx: &Extent2d) -> (Brep, FaceId) {
        let mut b = crate::topology::brep::p3::new_brep(
            k,
            crate::geom::tol::USE_DEFAULT,
            crate::geom::tol::USE_DEFAULT,
        )
        .unwrap();
        b.set_tolerance(1e-6);
        let f = crate::topology::brep::sheet::face_on(k, &mut b, surface, bx).unwrap();
        b.refresh_cached_topology();
        (b, f)
    }

    /// `0.01°`, the threshold the tests below ask about, in radians.
    const HUNDREDTH: f64 = 0.01 * PI / 180.0;

    /// [`normal_angle_past`] of face `f`'s use `fu` from `d` past `angle`; a point it gives is
    /// checked: on the face's surface at its `uv`, and its outward normal there turns past
    /// `angle` from `d`.
    fn past_checked(
        k: &Kernel,
        b: &mut Brep,
        f: FaceId,
        fu: FaceuseId,
        d: Vec3,
        angle: f64,
    ) -> Option<NormalPast> {
        let found = normal_angle_past(k, b, f, fu, d, angle).unwrap();
        if let Some(NormalPast::Somewhere { uv, point }) = found {
            let surface = fp2::surface(b, f).unwrap().unwrap();
            let at = surface.evaluate_point(k, uv).unwrap();
            assert!(
                point.distance(at) < 1e-12,
                "{point:?} is not the surface at {uv:?}"
            );
            let n = outward_at(k, b, f, uv, fu).unwrap().unwrap();
            let a = angle_between(n.value, d);
            assert!(
                a > angle,
                "the witness at {uv:?} turns {a}, not past {angle}"
            );
        }
        found
    }

    /// The angle between `n` and `d`, of any lengths.
    fn angle_between(n: Vec3, d: Vec3) -> f64 {
        det::atan2(n.cross(d).length(), n.dot(d))
    }

    /// A wall along `+x` swept along a cubic in the `yz` plane (the line from `x = 0` to
    /// `x = 10` moved along the curve: Model C's line faces, #35612): every normal is square to
    /// `x`, exactly. The cubic's normals turn, so the interval's cones reach past a quarter
    /// turn by their half angle (up to 1.15°), past `0.01°`; `normal_angle_past` proves no
    /// normal past `90.01°`, in both senses, and finds one past `89°` (all are).
    fn swept_wall() -> Surface {
        let curve = [[0.0, 0.0], [0.0, 20.0], [10.0, 35.0], [10.0, 60.0]];
        let rows = [0.0, 10.0]
            .iter()
            .map(|&x| {
                curve
                    .iter()
                    .map(|&[y, z]| CPoint::new(x, y, z, NOW))
                    .collect()
            })
            .collect();
        let net = NlSurface::new(
            rows,
            1,
            3,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        )
        .unwrap();
        Surface::from(BSplineSurface::from_nurb(net, false))
    }

    #[test]
    fn a_wall_along_a_direction_is_proved_within_a_quarter_turn_where_its_interval_reaches_past() {
        let mut k = Kernel::default();
        let x = Vec3::new(1.0, 0.0, 0.0);
        let (mut b, f) = sheet_on(&mut k, swept_wall(), 1e-6).unwrap();
        let (one, other) = fp2::faceuses(&b, f).unwrap();
        for fu in [one.unwrap(), other.unwrap()] {
            let [_, hi] = normal_angle_interval(&k, &b, f, fu, x).unwrap().unwrap();
            assert!(hi > FRAC_PI_2 + HUNDREDTH, "the interval reaches only {hi}");
            assert_eq!(
                past_checked(&k, &mut b, f, fu, x, FRAC_PI_2 + HUNDREDTH),
                Some(NormalPast::Nowhere)
            );
            assert!(matches!(
                past_checked(&k, &mut b, f, fu, x, 89.0_f64.to_radians()),
                Some(NormalPast::Somewhere { .. })
            ));
        }
    }

    /// The paraboloid's half `x <= 0` (a face on part of its net, #35612's loft at its parting
    /// line): from `+x` its normals `(-2 x, -2 y, 1)` turn up to a quarter turn exactly, on the
    /// edge `x = 0`, and lean away elsewhere. In the sense whose normals rise along `+z`, nothing
    /// is past `90.01°` (the interval reaches past it), and something is past `88°`, beside the
    /// edge; in the other sense the normals lean back, so a point is past `90.01°`. The rest of
    /// the surface, `x > 0`, which leans back in the first sense, is not the face's.
    #[test]
    fn a_face_square_to_a_direction_only_along_its_edge_leans_back_nowhere() {
        let mut k = Kernel::default();
        let x = Vec3::new(1.0, 0.0, 0.0);
        let half = Extent2d::from_bounds(0.0, 0.0, 0.5, 1.0);
        let (mut b, f) = sheet_over(&mut k, paraboloid(0.25), &half);
        let (one, other) = fp2::faceuses(&b, f).unwrap();
        for fu in [one.unwrap(), other.unwrap()] {
            let rising = outward_at(&k, &b, f, Point2::new(0.25, 0.5), fu)
                .unwrap()
                .unwrap()
                .value
                .z
                > 0.0;
            let past = past_checked(&k, &mut b, f, fu, x, FRAC_PI_2 + HUNDREDTH);
            if rising {
                let [_, hi] = normal_angle_interval(&k, &b, f, fu, x).unwrap().unwrap();
                assert!(hi > FRAC_PI_2 + HUNDREDTH, "the interval reaches only {hi}");
                assert_eq!(past, Some(NormalPast::Nowhere));
                assert!(matches!(
                    past_checked(&k, &mut b, f, fu, x, 88.0_f64.to_radians()),
                    Some(NormalPast::Somewhere { .. })
                ));
            } else {
                assert!(
                    matches!(past, Some(NormalPast::Somewhere { .. })),
                    "{past:?}"
                );
            }
        }
    }

    /// A flat net (the square `[0, 10]^2` of `z = 0`, normal `+z` in the sense the net's `Du x
    /// Dv` gives) and a direction turned `lean` past a quarter turn from `+z`.
    fn flat_and_leaning(lean: f64) -> (Surface, Vec3) {
        let rows = [0.0, 10.0]
            .iter()
            .map(|&x| {
                [0.0, 10.0]
                    .iter()
                    .map(|&y| CPoint::new(x, y, 0.0, NOW))
                    .collect()
            })
            .collect();
        let knots = vec![0.0, 0.0, 1.0, 1.0];
        let net = NlSurface::new(rows, 1, 1, knots.clone(), knots).unwrap();
        let d = Vec3::new(det::cos(lean), 0.0, -det::sin(lean));
        (Surface::from(BSplineSurface::from_nurb(net, false)), d)
    }

    /// The sense of face `f` whose outward normal is `+z` at the middle of its box.
    fn up_use(k: &Kernel, b: &Brep, f: FaceId) -> FaceuseId {
        let (one, other) = fp2::faceuses(b, f).unwrap();
        [one.unwrap(), other.unwrap()]
            .into_iter()
            .find(|&fu| {
                outward_at(k, b, f, Point2::new(0.5, 0.5), fu)
                    .unwrap()
                    .is_some_and(|n| n.value.z > 0.5)
            })
            .unwrap()
    }

    /// A face leaning back `0.02°` and `0.011°` past square to a direction is past `0.01°`
    /// (with a point), and nowhere past `0.03°` or `0.012°`; one at exactly `0.01°` is never
    /// proved past it (the tie can't be proved either way: a caller reads it as not past).
    #[test]
    fn a_face_leaning_back_past_a_hundredth_of_a_degree_has_a_point_that_does_and_a_tie_has_none() {
        let mut k = Kernel::default();
        for (lean, beyond) in [(0.02, 0.03), (0.011, 0.012)] {
            let (surface, d) = flat_and_leaning(lean * PI / 180.0);
            let (mut b, f) = sheet_on(&mut k, surface, 1e-6).unwrap();
            let fu = up_use(&k, &b, f);
            assert!(
                matches!(
                    past_checked(&k, &mut b, f, fu, d, FRAC_PI_2 + HUNDREDTH),
                    Some(NormalPast::Somewhere { .. })
                ),
                "{lean}° isn't past 0.01°"
            );
            assert_eq!(
                past_checked(&k, &mut b, f, fu, d, FRAC_PI_2 + beyond * PI / 180.0),
                Some(NormalPast::Nowhere),
                "{lean}° is past {beyond}°"
            );
        }
        let (surface, d) = flat_and_leaning(HUNDREDTH);
        let (mut b, f) = sheet_on(&mut k, surface, 1e-6).unwrap();
        let fu = up_use(&k, &b, f);
        let tie = past_checked(&k, &mut b, f, fu, d, FRAC_PI_2 + HUNDREDTH);
        assert!(
            !matches!(tie, Some(NormalPast::Somewhere { .. })),
            "{tie:?}"
        );
    }

    /// A direction stored in the top binade (`1e308`, up to `f64::MAX`) is scaled to the same
    /// direction as a unit one and answers as it does (a review of #36095: its `2^-1023` has
    /// no normal form, so it was turned away and answered nothing).
    #[test]
    fn a_direction_as_long_as_a_float_can_be_answers_as_its_unit_direction_does() {
        let top = f64::from_bits(2046 << 52);
        for d in [
            Vec3::new(0.0, 0.0, f64::MAX),
            Vec3::new(top, -top, 3.0),
            Vec3::new(1e308, 0.0, -1e-300),
        ] {
            let s = scaled_direction(d).unwrap();
            let m = s.x.abs().max(s.y.abs()).max(s.z.abs());
            assert!((1.0..2.0).contains(&m), "{d:?} scaled to {s:?}");
            assert!(
                s.x * d.x >= 0.0 && s.y * d.y >= 0.0 && s.z * d.z >= 0.0,
                "{d:?} to {s:?}"
            );
        }
        let mut k = Kernel::default();
        for (lean, angle) in [
            (0.02, FRAC_PI_2 + HUNDREDTH),
            (0.02, FRAC_PI_2 + 0.03 * PI / 180.0),
        ] {
            let (surface, d) = flat_and_leaning(lean * PI / 180.0);
            let (mut b, f) = sheet_on(&mut k, surface, 1e-6).unwrap();
            let fu = up_use(&k, &b, f);
            let unit = normal_angle_past(&k, &mut b, f, fu, d, angle).unwrap();
            let long = normal_angle_past(&k, &mut b, f, fu, d * 1e308, angle).unwrap();
            assert!(unit.is_some(), "{lean}° at {angle}: {unit:?}");
            assert_eq!(
                std::mem::discriminant(&unit.unwrap()),
                std::mem::discriminant(&long.unwrap()),
                "{lean}° at {angle}"
            );
        }
    }

    /// A surface other than a net is read from its proved interval: a whole sphere's normals
    /// straddle any angle (nothing proved), and a ball patch's (a cap about the pole, its
    /// interval from `+x` tight) are nowhere past its upper end and somewhere past less than its
    /// lower end, at a point of it. A direction of no length or an angle past a half turn
    /// proves nothing, and a cancel stops the search.
    #[test]
    fn past_an_angle_reads_other_surfaces_by_their_interval_and_stops_on_a_cancel() {
        let mut k = Kernel::default();
        let c = Point3::new(1.0, -2.0, 0.5);
        let cap = sphere_piece(&k, c, 3.0, [0.25, 0.5], [0.8, 1.0]);
        let patch = Surface::from(BallPatch::create(&cap, c, 3.0).unwrap());
        let (mut b, f) = sheet_on(&mut k, patch, 1e-6).unwrap();
        let (one, _) = fp2::faceuses(&b, f).unwrap();
        let fu = one.unwrap();
        let x = Vec3::new(1.0, 0.0, 0.0);
        let [lo, hi] = normal_angle_interval(&k, &b, f, fu, x).unwrap().unwrap();
        assert!(lo > 0.1, "[{lo}, {hi}]");
        assert_eq!(
            past_checked(&k, &mut b, f, fu, x, hi + 0.01),
            Some(NormalPast::Nowhere)
        );
        assert!(matches!(
            past_checked(&k, &mut b, f, fu, x, lo - 0.05),
            Some(NormalPast::Somewhere { .. })
        ));
        let sphere = Sphere::create_canonical(
            &k,
            &Axis2Placement::new(Point3::ZERO, Vec3::X, Vec3::Y),
            5.0,
        )
        .unwrap();
        let (mut b, f) = sheet_on(&mut k, Surface::from(sphere), 1e-6).unwrap();
        let (one, _) = fp2::faceuses(&b, f).unwrap();
        let x = Vec3::new(1.0, 0.0, 0.0);
        assert_eq!(
            normal_angle_past(&k, &mut b, f, one.unwrap(), x, 1.0).unwrap(),
            None
        );
        let (mut b, f) = sheet_on(&mut k, swept_wall(), 1e-6).unwrap();
        let (one, _) = fp2::faceuses(&b, f).unwrap();
        let fu = one.unwrap();
        assert_eq!(
            normal_angle_past(&k, &mut b, f, fu, Vec3::ZERO, 1.0).unwrap(),
            None
        );
        assert_eq!(normal_angle_past(&k, &mut b, f, fu, x, 4.0).unwrap(), None);
        let token = crate::kernel::CancelToken::new();
        token.cancel();
        k.set_cancel_token(token);
        let e = normal_angle_past(&k, &mut b, f, fu, x, FRAC_PI_2).unwrap_err();
        assert!(e.is_cancelled(), "{e:?}");
    }

    /// A piece of the net past the angle everywhere is a witness only where the face takes its
    /// centre (a face's box can hold more of the surface than the face): on the flat net leaning
    /// back 0.02°, offered only the corner `u, v < 0.2`, the search finds a point there within a
    /// few tries, the pieces' quarters tried breadth first; offered nothing, it proves nothing
    /// after the piece's share of the tries; a classification's error stops it.
    #[test]
    fn a_piece_past_the_angle_is_a_witness_only_where_the_face_takes_its_centre() {
        use crate::surface::surface::fold_certificate::PIECE_TRIES;
        let mut k = Kernel::default();
        let (surface, d) = flat_and_leaning(0.02 * PI / 180.0);
        let (b, f) = sheet_on(&mut k, surface, 1e-6).unwrap();
        let fu = up_use(&k, &b, f);
        let s = fp2::surface(&b, f).unwrap().unwrap();
        let (normals, domain, reversed) = net_sense(&k, &b, f, fu, s).unwrap().unwrap();
        let angle = FRAC_PI_2 + HUNDREDTH;
        let mut offered = 0;
        let found = normals
            .past(&k, &domain, reversed, d, angle, &mut |uv| {
                offered += 1;
                Ok(uv.x < 0.2 && uv.y < 0.2)
            })
            .unwrap();
        let NetPast::Somewhere(uv) = found else {
            panic!("{found:?}")
        };
        assert!(uv.x < 0.2 && uv.y < 0.2, "{uv:?}");
        assert!(offered <= 1 + 4 + 16, "{offered} tries");
        let mut offered = 0;
        let none = normals
            .past(&k, &domain, reversed, d, angle, &mut |_| {
                offered += 1;
                Ok(false)
            })
            .unwrap();
        assert_eq!((none, offered), (NetPast::Unknown, PIECE_TRIES));
        let e = normals
            .past(&k, &domain, reversed, d, angle, &mut |_| {
                Err(SolidError::invalid_input(
                    "test",
                    "a classification that fails",
                ))
            })
            .unwrap_err();
        assert!(matches!(e, SolidError::InvalidInput { .. }), "{e:?}");
    }

    /// The witness's trim check (`inside_face`) takes a point decisively inside the face; a point
    /// outside it is not taken (the classification's answer, not an error); and an error that
    /// [`native_failure`] passes on, here a face the body doesn't have, stops it rather than
    /// reading as "not the face's".
    #[test]
    fn the_trim_check_takes_points_inside_the_face_and_passes_the_kernel_s_errors_on() {
        let mut k = Kernel::default();
        let half = Extent2d::from_bounds(0.0, 0.0, 0.5, 1.0);
        let (mut b, f) = sheet_over(&mut k, paraboloid(0.25), &half);
        assert!(inside_face(&k, &mut b, f, Point2::new(0.25, 0.5)).unwrap());
        assert!(!inside_face(&k, &mut b, f, Point2::new(0.75, 0.5)).unwrap());
        let e =
            inside_face(&k, &mut b, FaceId::from_index(999), Point2::new(0.25, 0.5)).unwrap_err();
        assert!(native_failure::<()>(Err(e.clone())).is_err(), "{e:?}");
    }
}
