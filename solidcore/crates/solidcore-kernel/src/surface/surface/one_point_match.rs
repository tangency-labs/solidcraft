//! Not upstream: surfaces that agree to second order at one point and nowhere else.
//!
//! The overlap test of [`Surface::base_coincidence_check`] answers from one sample: two surfaces
//! with one point, one normal and one set of normal curvatures there count as coincident. A
//! profile swept along a curve and the same profile extruded straight touch along the profile
//! where the curve runs along the extrusion. At the end of an arc of that profile whose tangent
//! lies in the plane the curve bends in, the bend has no component along the normal, so the two
//! have the same curvatures at that one point, and part as the cube of the distance from it.
//!
//! [`match_is_one_point`] proves such a pair apart from the definition of one of them. A smooth
//! piece of a surface (a polynomial or rational patch between knots, a quadric, a torus) is
//! analytic. If it lay on a cone or a sphere over any patch, it would lie on it all over. So one
//! point of the piece off the whole cone or sphere, carried on past its face, proves that the two
//! share no patch beside the sample. The distance to a whole cone or sphere has a closed form,
//! and its lower bound ([`Cone::misses_by`](crate::surface::cone::Cone::misses_by), [`sphere_distance_lower_bound`]) counts its
//! rounding; the rounding of the point itself is bounded from the piece's net ([`point_rounding`])
//! and added. The points looked at are witnesses, not samples of a claim about the points between.

use super::p2::{Surface, SurfaceKind};
use super::p8::point_rounding;
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::vector2d::Point2;
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::surface::bspline_coincide::is_exact_bspline_definition;
use crate::surface::distance_bound::sphere_distance_lower_bound;

/// The parts of a piece's sides at which points are taken, from near to far.
const STEPS: [f64; 3] = [0.125, 0.25, 0.5];

/// How many tolerances off the other surface a point must be proved to lie. Surfaces that stay
/// closer (one fitted to the other) keep the sample's answer. So do two that part this
/// slowly: a strip between them whose thickest part is some tens of tolerances comes out with the
/// right volume but at times with edges too close for the body check (seen up to 72).
const CLEARLY_OFF: f64 = 100.0;

/// The smallest part of a piece's side that says something of the piece: a sample nearer to its
/// end looks the other way.
const SHORT: f64 = 0.01;

/// A smooth piece of a surface, by its ends in u and in v.
type Piece = [[f64; 2]; 2];

/// The smooth pieces of `s` over `domain` that hold `uv` (up to four, where it lies on knots).
/// `None` for a kind whose pieces are not told here.
fn pieces_at(k: &Kernel, s: &Surface, domain: &Extent2d, uv: Point2) -> Result<Option<Vec<Piece>>> {
    let (u, v) = match s.kind() {
        SurfaceKind::Sphere(_) | SurfaceKind::Torus(_) => (Vec::new(), Vec::new()),
        SurfaceKind::BSpline(b) if is_exact_bspline_definition(s) => (
            b.knots(SurfParamType::U, None)?.0,
            b.knots(SurfParamType::V, None)?.0,
        ),
        _ => return Ok(None),
    };
    k.check_cancelled("Surface::coincidence_check")?;
    let holding = |knots: &[f64], ivl: Extent1d, t: f64| {
        let (low, high, eps) = (ivl.min(), ivl.max(), 1e-9 * ivl.length());
        let mut ends = vec![low];
        ends.extend(knots.iter().copied().filter(|x| *x > low && *x < high));
        ends.push(high);
        ends.windows(2)
            .filter_map(|w| match w {
                &[a, b] if t >= a - eps && t <= b + eps => Some([a, b]),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let (us, vs) = (
        holding(&u, domain.u_interval(), uv.x),
        holding(&v, domain.v_interval(), uv.y),
    );
    Ok(Some(
        us.iter()
            .flat_map(|&u| vs.iter().map(move |&v| [u, v]))
            .collect(),
    ))
}

/// Whether `p` is proved to lie farther than `tol` from the whole cone or sphere `s` is part of.
/// `false` for another kind, and where the bound is not known. The margin of `1e-9` of the
/// coordinates' size is `Cone::misses_by`'s, for the rounding of the distance; `tol` holds the
/// rounding of `p`.
fn proved_off(s: &Surface, p: Point3, tol: f64) -> bool {
    match s.kind() {
        SurfaceKind::Cone(c) => c.misses_by(p, tol),
        SurfaceKind::Sphere(b) => {
            let centre = b.base.position.origin();
            let size = 1.0 + (p - centre).length() + b.radius;
            sphere_distance_lower_bound(centre, b.radius, p)
                .is_some_and(|bound| bound > tol + 1.0e-9 * size)
        }
        _ => false,
    }
}

/// Whether the surface `a`, which matches the cone or sphere `b` to second order at `ua`, is
/// proved to share no patch with it beside that point: every smooth piece of `a` that holds `ua`
/// has points off `b` ([`proved_off`], by [`CLEARLY_OFF`] and the point's own rounding) towards
/// each of its corners, at one of [`STEPS`] from there. One point a piece is proof; one towards
/// every corner keeps the sample's answer where the two stay together to one side. `false` where
/// nothing is proved.
///
/// # Errors
/// The kernel's, evaluating `a`; a cancellation.
fn apart_beside(
    k: &Kernel,
    (a, da, ua): (&Surface, &Extent2d, Point2),
    b: &Surface,
    tol_3d: f64,
) -> Result<bool> {
    if !matches!(b.kind(), SurfaceKind::Cone(_) | SurfaceKind::Sphere(_)) {
        return Ok(false);
    }
    let Some(pieces) = pieces_at(k, a, da, ua)? else {
        return Ok(false);
    };
    for [u, v] in &pieces {
        let mut seen = false;
        let corners = u
            .iter()
            .flat_map(|&x| v.iter().map(move |&y| (x - ua.x, y - ua.y)));
        for (du, dv) in corners {
            if du.abs() <= SHORT * (u[1] - u[0]) || dv.abs() <= SHORT * (v[1] - v[0]) {
                continue;
            }
            // off the piece's diagonal, so that no line of symmetry holds every point
            for (su, sv) in [(1.0, 0.75), (0.6, 1.0)] {
                let mut off = false;
                for step in STEPS.iter().rev() {
                    let uv = Point2::new(ua.x + step * su * du, ua.y + step * sv * dv);
                    // a kind whose evaluation has no bound proves nothing
                    let Some(rounding) = point_rounding(k, a, uv)? else {
                        return Ok(false);
                    };
                    off = proved_off(b, a.evaluate_point(k, uv)?, CLEARLY_OFF * tol_3d + rounding);
                    if off {
                        break;
                    }
                }
                if !off {
                    return Ok(false);
                }
                seen = true;
            }
        }
        if !seen {
            return Ok(false);
        }
    }
    Ok(!pieces.is_empty())
}

/// Whether two surfaces that match to second order at one sample (`a` at `ua`, `b` at `ub`) are
/// proved to share no patch beside it, by either one's definition ([`apart_beside`]).
///
/// # Errors
/// Those of [`apart_beside`].
pub(super) fn match_is_one_point(
    k: &Kernel,
    a: (&Surface, &Extent2d, Point2),
    b: (&Surface, &Extent2d, Point2),
    tol_3d: f64,
) -> Result<bool> {
    Ok(apart_beside(k, a, b.0, tol_3d)? || apart_beside(k, b, a.0, tol_3d)?)
}
