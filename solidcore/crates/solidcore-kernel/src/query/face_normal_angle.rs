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
//! points of the extrusion `C(u) + v E` itself (`SurfOfExtrusion::make_nurb`). Where a surface
//! of revolution is an exact sphere ([`analytic_of`], `exact`) whose planar circular-arc
//! generator stays on one side of the revolution axis (so the surface keeps one radial sense
//! everywhere, even across a pole where `Du x Dv` vanishes), the projections `(p - C) . d / R`
//! of the corners of the face's proved box bound its outward normals' angles too
//! (`revolved_sphere_interval`).
//!
//! Nothing is proved (`None`) for another surface kind (offset, blend, curve-bounded, a STEP
//! wrapper of a net), a net stored as a fitted approximation of a definition (a swept wall, a
//! Setback or Mixed corner: the net's normals are not the definition's), an extrusion of
//! another generator, a net whose normal vanishes on the box (a pole, a collapsed side: no cone
//! holds a zero normal, unless bounded by an exact revolved sphere above) or is not held in a
//! cone below a quarter turn by the last split, a face whose box is needed but not proved (no
//! loop, a trim without a certified box, a periodic trim past the seam), a closed-form cone a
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
//! Deviations: not a port.

use crate::curve::curve::{Curve, CurveKind};
use crate::error::native_failure;
use crate::geom::certified::{above, cross_length, dot, next_down, next_up};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent3d::Extent3d;
use crate::math::det;
use crate::nurbs::b_spline_surface::p1::BSplineSurfaceForm;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::math::{gamma, NOW};
use crate::nurbs::srf_basic::Surface as NlSurface;
use crate::query::api_queries::face_normal_at_uv;
use crate::query::brep as qbrep;
use crate::query::face::p1::proved_uv_box;
use crate::query::normal::UnitVector;
use crate::surface::cone::Cone;
use crate::surface::implicit::Implicit;
use crate::surface::recognise::{analytic_of, Recognised};
use crate::surface::surf_of_extrusion::SurfOfExtrusion;
use crate::surface::surface::fold_certificate::NetNormals;
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::Surface;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::p2 as fp2;
use crate::topology::face::p4 as fp4;
use crate::topology::FaceuseId;
use crate::{Brep, FaceId, Kernel, Point2, Result, SolidError, Vec3};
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
        SurfaceKind::Cone(c) if c.semi_angle_deg() == 0.0 && !surface.net_is_fitted() => {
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
        // the proved UV box, narrowed (and covered across poles) by `revolved_sphere_interval`
        // when the surface is an exact sphere of a one-sided circular arc.
        SurfaceKind::SurfOfRevolution(_) => {
            let net = native_failure(net_interval(k, b, f, fu, surface, d))?
                .flatten()
                .filter(|&[lo, hi]| lo > 0.0 || hi < PI);
            let sphere =
                native_failure(revolved_sphere_interval(k, b, f, fu, surface, d))?.flatten();
            Ok(intersect_intervals(net, sphere))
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

/// [`interval`] of a face on a cylinder that covers less than a whole turn: its outward normals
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
        if sense.is_finite() && above(sense.abs(), n.bound + gamma(8)) {
            sigma = Some(sense.signum());
            break;
        }
    }
    let Some(sigma) = sigma else {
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
    if surface.net_is_fitted() || surface.kept_sweep().is_some() {
        return Ok(None);
    }
    let Some(domain) = proved_uv_box(k, b, f, &mut None)? else {
        return Ok(None);
    };
    let normals = match surface.kind() {
        SurfaceKind::BSpline(net) => match net.gw_nurb() {
            Some(nurb) if net.form() != BSplineSurfaceForm::Polynomial => {
                NetNormals::of(nurb, 0.0, true)?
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
                Some(nurb) => NetNormals::of(nurb, 0.0, rev.swap_uv())?,
                None => None,
            }
        }
        SurfaceKind::SurfOfRevolution(_) => {
            let base = surface.analytic_base_with_nurb(k)?;
            match base.gw_nurb() {
                Some(nurb) if base.form() != BSplineSurfaceForm::Polynomial => {
                    NetNormals::of(nurb, 0.0, true)?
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
            return normals.interval(k, &domain, reversed, d);
        }
    }
    Ok(None)
}

/// [`interval`] of a face on a surface of revolution that is proved to be an exact sphere
/// ([`analytic_of`], `exact`) generated by a planar circular arc staying in one closed
/// half-plane of the revolution axis (so the outward normal `sigma (p - centre) / radius`
/// keeps one sign `sigma` everywhere on the face, even across a pole where `Du x Dv`
/// vanishes). The projection `(p - centre) . d` is affine in `p`, so the corners of the face's
/// proved bounding box bound the cosine of the outward normals' angle to `d` over the face.
/// `None` where the surface is not such a sphere, its net is fitted or a kept sweep, the arc
/// crosses the revolution axis, the box is not proved, no point gives the sense, or the bound
/// is the whole `0..=pi`.
fn revolved_sphere_interval(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    fu: FaceuseId,
    surface: &Surface,
    d: Vec3,
) -> Result<Option<[f64; 2]>> {
    if surface.net_is_fitted() || surface.kept_sweep().is_some() {
        return Ok(None);
    }
    let SurfaceKind::SurfOfRevolution(rev) = surface.kind_with_nurb(k)? else {
        return Ok(None);
    };
    if !rev.planar_generator() {
        return Ok(None);
    }
    let Some(gen) = rev.gen_curve() else {
        return Ok(None);
    };
    let CurveKind::Ellipse(arc) = gen.kind() else {
        return Ok(None);
    };
    let (rx, ry) = (arc.x_radius().abs(), arc.y_radius().abs());
    if !(rx.is_finite()
        && ry.is_finite()
        && above(rx, 0.0)
        && (rx - ry).abs() <= gamma(64) * rx.max(ry))
    {
        return Ok(None);
    }
    let (rev_o, rev_a_raw) = (rev.position().origin(), rev.position().z_axis());
    let a_len = rev_a_raw.length();
    if !(a_len.is_finite() && above(a_len, 0.0)) {
        return Ok(None);
    }
    let a = rev_a_raw / a_len;
    let (ec, ex, ey) = arc.position().canonical();
    let unit = |v: Vec3| (v.length() - 1.0).abs() <= gamma(8);
    if !(unit(ex) && unit(ey) && ex.dot(ey).abs() <= gamma(8)) {
        return Ok(None);
    }
    let ez = ex.cross(ey);
    if ez.dot(a).abs() > gamma(64) {
        return Ok(None);
    }
    let x_merid = ez.cross(a);
    let xm_len = x_merid.length();
    if !(xm_len.is_finite() && above(xm_len, 0.0)) {
        return Ok(None);
    }
    let x_merid = x_merid / xm_len;
    let scale = ec.length() + rev_o.length() + rx;
    if !scale.is_finite() || (ec - rev_o).cross(a).length() > gamma(64) * scale {
        return Ok(None);
    }
    let (cx, cy) = (ex.dot(x_merid), ey.dot(x_merid));
    let phi0 = det::atan2(cy, cx);
    if !phi0.is_finite() {
        return Ok(None);
    }
    // Every point of the arc has signed distance from the axis proportional to cos(t - phi0).
    // Keeping one sign over the arc guarantees the revolution never crosses the axis and flips
    // Du x Dv.
    let stays_on_one_side = |ivl: Extent1d| {
        let (t0, t1) = (ivl.min().to_radians(), ivl.max().to_radians());
        if !(t0.is_finite() && t1.is_finite() && above(t1, t0) && t1 - t0 <= PI + gamma(64)) {
            return false;
        }
        let span = t1 - t0;
        let turn = 2.0 * PI;
        let holds = |angle: f64| {
            let t = (angle - t0).rem_euclid(turn);
            t <= span + gamma(64) || t >= turn - gamma(64)
        };
        let (c0, c1) = (det::cos(t0 - phi0), det::cos(t1 - phi0));
        let cos_max = if holds(phi0) { 1.0 } else { c0.max(c1) };
        let cos_min = if holds(phi0 + PI) { -1.0 } else { c0.min(c1) };
        cos_min >= -gamma(64) || cos_max <= gamma(64)
    };
    if !(stays_on_one_side(rev.step_uv_domain().v_interval())
        && stays_on_one_side(arc.step_interval()))
    {
        return Ok(None);
    }
    let Some(nurb) = surface.analytic_base_with_nurb(k)?.gw_nurb() else {
        return Ok(None);
    };
    if !revolved_net_stays_on_one_side(nurb, rev_o, a, rev.swap_uv()) {
        return Ok(None);
    }
    // Only a sphere proved exactly on the surface's stored NURBS net is taken.
    let recognised = match analytic_of(k, surface, 0.0) {
        Ok(found) => found,
        Err(SolidError::InvalidInput { .. }) => None,
        Err(e) => return Err(e),
    };
    let Some(Recognised {
        implicit: Implicit::Sphere { centre, radius },
        exact: true,
        ..
    }) = recognised
    else {
        return Ok(None);
    };
    let radius = radius.abs();
    if !(radius.is_finite()
        && above(radius, 0.0)
        && (centre - ec).length() <= gamma(256) * (centre.length() + ec.length() + radius))
    {
        return Ok(None);
    }
    let Some(bx) = crate::query::face::p1::proved_bounding_box(k, b, f, &mut None)? else {
        return Ok(None);
    };
    let corners = bx.corners();
    let e = gamma(256)
        * (corners.iter().map(|p| p.length()).fold(0.0, f64::max) + centre.length() + radius);
    let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
    for p in corners {
        let proj = (p - centre).dot(d);
        low = low.min(proj);
        high = high.max(proj);
    }
    if !(low.is_finite() && high.is_finite() && e.is_finite()) {
        return Ok(None);
    }
    // The sense: the outward normal against the radial vector at a non-pole point of the face.
    let first = fp2::uv_domain(b, f)?.evaluate(0.5, 0.5);
    let mut sigma = None;
    for uv in candidate_uvs(k, b, f, first)? {
        let p = match qbrep::evaluate_surface_point(k, Some(surface), uv) {
            Ok(p) => p,
            Err(SolidError::InvalidInput { .. }) => continue,
            Err(e) => return Err(e),
        };
        let radial = p - centre;
        let rlen = radial.length();
        if !(rlen.is_finite() && above(rlen, 0.0)) {
            continue;
        }
        let Some(n) = outward_at(k, b, f, uv, fu)? else {
            continue;
        };
        let sense = n.value.dot(radial / rlen);
        if sense.is_finite() && above(sense.abs(), n.bound + gamma(8)) {
            sigma = Some(sense.signum());
            break;
        }
    }
    let Some(sigma) = sigma else {
        return Ok(None);
    };
    let g = gamma(16);
    let (cos_lo, cos_hi) = ((low - e) / radius, (high + e) / radius);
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
    Ok((lo > 0.0 || hi < PI).then_some([lo, hi]))
}

/// Whether the stored rational control net `nurb` of a surface of revolution about `axis`
/// through `rev_o` keeps every non-collapsed sweep slice on one radial side of the axis (with
/// separable positive weights and any collapsed pole slice only at a generator boundary), so
/// `Du x Dv` cannot reverse across the axis anywhere on the evaluated surface.
fn revolved_net_stays_on_one_side(
    nurb: &NlSurface,
    rev_o: Vec3,
    axis: Vec3,
    swap_uv: bool,
) -> bool {
    let rows: Vec<&[crate::nurbs::math::CPoint]> = nurb.rows().collect();
    let n_u = rows.len();
    let Some(first_row) = rows.first() else {
        return false;
    };
    let n_v = first_row.len();
    if n_u < 2 || n_v < 2 || rows.iter().any(|r| r.len() != n_v) {
        return false;
    }
    let (n_sweep, n_gen) = if swap_uv { (n_v, n_u) } else { (n_u, n_v) };
    let at = |i_sweep: usize, j_gen: usize| -> Option<(Vec3, f64)> {
        let (r, col) = if swap_uv {
            (j_gen, i_sweep)
        } else {
            (i_sweep, j_gen)
        };
        let c = rows.get(r)?.get(col)?;
        let w = if c.w == NOW { 1.0 } else { c.w };
        if !(w.is_finite() && above(w, 0.0)) {
            return None;
        }
        let p = Vec3::new(c.x, c.y, c.z) / w;
        (p.x.is_finite() && p.y.is_finite() && p.z.is_finite()).then_some((p, w))
    };
    let Some((_, w00)) = at(0, 0) else {
        return false;
    };
    let mut slices: Vec<(Vec<Vec3>, Vec<Vec3>, bool, f64)> = Vec::with_capacity(n_gen);
    let mut ref_idx: Option<usize> = None;
    let mut max_non_collapsed_r = 0.0_f64;
    let mut min_non_collapsed_r = f64::INFINITY;
    for j in 0..n_gen {
        let Some((p0, w0j)) = at(0, j) else {
            return false;
        };
        let mut pts = Vec::with_capacity(n_sweep);
        let mut rads = Vec::with_capacity(n_sweep);
        let mut collapsed = true;
        let mut max_r = 0.0_f64;
        for i in 0..n_sweep {
            let Some((p, wij)) = at(i, j) else {
                return false;
            };
            let Some((_, wi0)) = at(i, 0) else {
                return false;
            };
            // Separable positive weights (`w_{i, j} = w_u[i] * w_v[j]`): collapsed pole slices
            // contribute identically zero to `Du`.
            let lhs = wij * w00;
            let rhs = wi0 * w0j;
            if !(lhs.is_finite()
                && rhs.is_finite()
                && (lhs - rhs).abs() <= gamma(16) * lhs.max(rhs))
            {
                return false;
            }
            if (p.x - p0.x).abs() > gamma(8) * p0.x.abs()
                || (p.y - p0.y).abs() > gamma(8) * p0.y.abs()
                || (p.z - p0.z).abs() > gamma(8) * p0.z.abs()
            {
                collapsed = false;
            }
            let d = p - rev_o;
            let r = d - axis * d.dot(axis);
            let rlen = r.length();
            if !rlen.is_finite() {
                return false;
            }
            max_r = max_r.max(rlen);
            pts.push(p);
            rads.push(r);
        }
        if collapsed {
            if j != 0 && j + 1 != n_gen {
                return false;
            }
            let scale = p0.length() + rev_o.length() + 1.0;
            if !scale.is_finite() || max_r > gamma(64) * scale {
                return false;
            }
        } else {
            if max_r > max_non_collapsed_r {
                max_non_collapsed_r = max_r;
                ref_idx = Some(j);
            }
            min_non_collapsed_r = min_non_collapsed_r.min(max_r);
        }
        slices.push((pts, rads, collapsed, max_r));
    }
    let Some(ref_idx) = ref_idx else {
        return false;
    };
    let Some((_, ref_rads, _, _)) = slices.get(ref_idx) else {
        return false;
    };
    let mut ref_dirs = Vec::with_capacity(n_sweep);
    for &r in ref_rads {
        let len = r.length();
        if !(len.is_finite() && above(len, 0.0)) {
            return false;
        }
        ref_dirs.push(r / len);
    }
    for (pts, rads, collapsed, max_r) in &slices {
        if *collapsed {
            if *max_r >= 0.25 * min_non_collapsed_r {
                return false;
            }
            continue;
        }
        for (i, &r) in rads.iter().enumerate() {
            let Some(&u) = ref_dirs.get(i) else {
                return false;
            };
            let len = r.length();
            let Some(&p) = pts.get(i) else {
                return false;
            };
            let scale = p.length() + rev_o.length();
            if !(len.is_finite() && above(len, gamma(64) * scale)) {
                return false;
            }
            // Every non-collapsed sweep control point must point strictly on the same radial
            // side as the reference slice (zero slack for opposite-side tails).
            if r.dot(u) <= 0.5 * len {
                return false;
            }
        }
    }
    true
}

/// The normals of the extrusion `e`'s own net, in the face's UV parameters (swapped or not),
/// for a B-spline generator; `None` for another generator or a net with no form here. Its
/// control points are the generator's translated by `E v0` and `E v1` (`E` the extrusion
/// vector, `v0`, `v1` the extrusion range's ends) and taken to homogeneous form, a few
/// roundings each of the sizes `|X| + |w| |E| |v|` (`X` a stored coordinate, `w` its weight):
/// `gamma_16` of the largest such size bounds how far a coefficient is from the exact
/// `C(u) + v E` ([`NetNormals::of`]'s `extra`). `|v|` is the larger of the extrusion range's
/// and the net's knots in that direction (a net reparameterised since it was made keeps its
/// control points). Its normal does not depend on the extrusion parameter: unswapped, the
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
    NetNormals::of(nurb, extra, e.swap_uv())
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

    /// A revolved spherical dome (a planar circular arc revolved about an axis through its
    /// centre) bounds its normals across the north pole and for wide caps whose circumscribed
    /// ball contains the centre, in either half-plane and swapped or not; an arc that crosses
    /// the axis (reversing `Du x Dv` across the pole) proves nothing, and a whole revolved
    /// sphere seen sideways proves nothing.
    #[test]
    fn a_revolved_sphere_dome_bounds_its_normals_including_across_the_pole() {
        use crate::curve::ellipse::{Ellipse, EllipseOptions};
        use crate::surface::surf_of_revolution::SurfOfRevolution;
        let mut k = Kernel::default();
        let r = 10.0;
        let centre = Vec3::new(0.0, 0.0, 5.0);
        // Polar cap of half-angle 60° (from latitude 30° to the north pole at 90°): its AABB
        // circumscribed ball has radius sqrt(2 * (r cos 30°)^2 + ((r - r sin 30°)/2)^2) > 12,
        // larger than the distance to the sphere centre (~7.5), yet every outward normal stays
        // within 60° of +Z. Also test an arc in the -X half-plane (90°..150°).
        for (a0, a1) in [(30.0, 90.0), (90.0, 150.0)] {
            for swap in [false, true] {
                let arc = Ellipse::new_circle(
                    &k,
                    centre,
                    Vec3::X,
                    Vec3::Z,
                    Extent1d::from_min_max(a0, a1),
                    r,
                    &EllipseOptions::default(),
                )
                .unwrap();
                let domain = Extent2d::from_bounds(0.0, a0, 360.0, a1);
                let mut rev = SurfOfRevolution::new(
                    &k,
                    Curve::from(arc),
                    centre,
                    Vec3::X,
                    Vec3::Y,
                    domain,
                    swap,
                )
                .unwrap();
                rev.make_nurb(&k).unwrap();
                // The 11 x 11 grid skips the pole itself (closest ring is ~0.105 rad away), so
                // allow slack 0.15 against the grid while checking exact [0, pi/3] below.
                let [up, down] = sheet_intervals(&mut k, Surface::from(rev), Vec3::Z, 0.15);
                let want = PI / 3.0;
                assert!(
                    up[0] <= 1e-9 && (up[1] - want).abs() < 1e-4,
                    "[{a0},{a1}] {swap}: {up:?} vs {want}"
                );
                assert!(
                    (down[0] - (PI - want)).abs() < 1e-4 && down[1] >= PI - 1e-9,
                    "[{a0},{a1}] {swap}: {down:?}"
                );
            }
        }
        // An arc crossing the north pole (60°..120°) reverses Du x Dv across the axis: must not
        // return a single-sense bound.
        let crossing = Ellipse::new_circle(
            &k,
            centre,
            Vec3::X,
            Vec3::Z,
            Extent1d::from_min_max(60.0, 120.0),
            r,
            &EllipseOptions::default(),
        )
        .unwrap();
        let mut rev_cross = SurfOfRevolution::new(
            &k,
            Curve::from(crossing),
            centre,
            Vec3::X,
            Vec3::Y,
            Extent2d::from_bounds(0.0, 60.0, 180.0, 120.0),
            false,
        )
        .unwrap();
        rev_cross.make_nurb(&k).unwrap();
        let (b, f) = sheet_on(&mut k, Surface::from(rev_cross), 1e-6).unwrap();
        let (one, other) = fp2::faceuses(&b, f).unwrap();
        for fu in [one.unwrap(), other.unwrap()] {
            assert_eq!(normal_angle_interval(&k, &b, f, fu, Vec3::Z).unwrap(), None);
        }
        // Slightly past the north pole within `gamma(64)` of 90°:
        // (1) At radius 10 centred at (0, 0, 5), `30°..90.0000000000001°` collapses its pole row
        //     during NURBS construction, so no opposite-side tail exists and every evaluated
        //     normal right up to the pole stays inside the returned bound.
        // (2) At radius 10000 centred at (0, 0, -10000) (pole at the world origin),
        //     `30°..90.0000000000004°` retains an uncollapsed micro-circle on the opposite side of
        //     the axis (radius ~7e-11 > `pole_round_tol` ~1.78e-11), flipping `Du x Dv`: the net
        //     check must reject it (`None`).
        {
            let arc = Ellipse::new_circle(
                &k,
                centre,
                Vec3::X,
                Vec3::Z,
                Extent1d::from_min_max(30.0, 90.0000000000001),
                r,
                &EllipseOptions::default(),
            )
            .unwrap();
            let mut rev_tiny = SurfOfRevolution::new(
                &k,
                Curve::from(arc),
                centre,
                Vec3::X,
                Vec3::Y,
                Extent2d::from_bounds(0.0, 30.0, 360.0, 90.0000000000001),
                false,
            )
            .unwrap();
            rev_tiny.make_nurb(&k).unwrap();
            let surf = Surface::from(rev_tiny);
            let dom = surf.natural_uv_domain_with_nurb(&k).unwrap();
            let (b, f) = sheet_on(&mut k, surf, 1e-6).unwrap();
            let (one, other) = fp2::faceuses(&b, f).unwrap();
            for fu in [one.unwrap(), other.unwrap()] {
                if let Some([lo, hi]) = normal_angle_interval(&k, &b, f, fu, Vec3::Z).unwrap() {
                    for u_frac in [0.0, 0.25, 0.5, 0.75] {
                        for dv in [1e-2, 1e-6, 1e-10, 1e-13] {
                            let uv = dom.evaluate(u_frac, 1.0 - dv);
                            if let Some(n) = outward_at(&k, &b, f, uv, fu).unwrap() {
                                let a = angle(n.value, Vec3::Z);
                                assert!(
                                    a + n.bound >= lo && a - n.bound <= hi,
                                    "past-pole collapsed normal outside [{lo}, {hi}]: {a} at u={u_frac}, dv={dv:e}"
                                );
                            }
                        }
                    }
                }
            }
        }
        {
            let big_r = 10000.0;
            let big_c = Vec3::new(0.0, 0.0, -big_r);
            let arc = Ellipse::new_circle(
                &k,
                big_c,
                Vec3::X,
                Vec3::Z,
                Extent1d::from_min_max(30.0, 90.0000000000004),
                big_r,
                &EllipseOptions::default(),
            )
            .unwrap();
            let mut rev_tail = SurfOfRevolution::new(
                &k,
                Curve::from(arc),
                big_c,
                Vec3::X,
                Vec3::Y,
                Extent2d::from_bounds(0.0, 30.0, 360.0, 90.0000000000004),
                false,
            )
            .unwrap();
            rev_tail.make_nurb(&k).unwrap();
            let (b, f) = sheet_on(&mut k, Surface::from(rev_tail), 1e-6).unwrap();
            let (one, other) = fp2::faceuses(&b, f).unwrap();
            for fu in [one.unwrap(), other.unwrap()] {
                assert_eq!(normal_angle_interval(&k, &b, f, fu, Vec3::Z).unwrap(), None);
            }
        }
        // A full revolved sphere (-90°..90° over 360°) seen sideways spans all angles 0..=pi, so
        // proves nothing.
        let full = Ellipse::new_circle(
            &k,
            centre,
            Vec3::X,
            Vec3::Z,
            Extent1d::from_min_max(-90.0, 90.0),
            r,
            &EllipseOptions::default(),
        )
        .unwrap();
        let mut rev_full = SurfOfRevolution::new(
            &k,
            Curve::from(full),
            centre,
            Vec3::X,
            Vec3::Y,
            Extent2d::from_bounds(0.0, -90.0, 360.0, 90.0),
            false,
        )
        .unwrap();
        rev_full.make_nurb(&k).unwrap();
        let (b, f) = sheet_on(&mut k, Surface::from(rev_full), 1e-6).unwrap();
        let (one, other) = fp2::faceuses(&b, f).unwrap();
        for fu in [one.unwrap(), other.unwrap()] {
            assert_eq!(normal_angle_interval(&k, &b, f, fu, Vec3::X).unwrap(), None);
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
}
