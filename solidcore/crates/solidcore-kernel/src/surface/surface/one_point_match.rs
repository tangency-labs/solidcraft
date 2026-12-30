//! Not upstream: surfaces that agree to second order at one point and nowhere else.
//!
//! The overlap test of [`Surface::base_coincidence_check`] answers from one sample: two surfaces
//! with one point, one normal and one set of normal curvatures there count as coincident. A
//! profile swept along a curve and the same profile extruded straight touch along the profile
//! where the curve runs along the extrusion. At the end of an arc of that profile whose tangent
//! lies in the plane the curve bends in, the bend has no component along the normal, so the two
//! have the same curvatures at that one point, and part as the cube of the distance from it
//! (#15702). [`match_is_one_point`] looks at the pieces of the two surfaces beside such a sample.

use super::p2::{Surface, SurfaceKind};
use super::p4::NoObject;
use super::p5::DropPointOptions;
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::vector2d::Point2;
use crate::kernel::Kernel;
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::surface::bspline_coincide::is_exact_bspline_definition;

/// The parts of a piece's sides at which points are taken, from near to far.
const STEPS: [f64; 3] = [0.125, 0.25, 0.5];

/// How many tolerances off the other surface a point lies that shows the two apart. Surfaces
/// that stay closer (one fitted to the other) keep the sample's answer. So do two that part this
/// slowly: a strip between them whose thickest part is some tens of tolerances comes out with the
/// right volume but at times with edges too close for the body check (seen up to 72).
const CLEARLY_OFF: f64 = 100.0;

/// The least part of the farthest gap that the nearest point shows where two surfaces part from a
/// contact: over [`STEPS`], a gap that grows as the cube of the distance shrinks to 1/64, one that
/// grows as its fourth power to 1/256. Where the two are one beside the sample and the far point
/// drops onto another part of a surface that bends back, the nearest gap is rounding alone.
const GROWTH: f64 = 1e-3;

/// The smallest part of a piece's side that says something of the piece: a sample nearer to its
/// end looks the other way.
const SHORT: f64 = 0.01;

/// A smooth piece of a surface, by its ends in u and in v.
type Piece = [[f64; 2]; 2];

/// The smooth pieces of `s` over `domain` that hold `uv` (up to four, where it lies on knots).
/// `None` for a kind whose pieces are not told here.
fn pieces_at(k: &Kernel, s: &Surface, domain: &Extent2d, uv: Point2) -> Result<Option<Vec<Piece>>> {
    let (u, v) = match s.kind() {
        SurfaceKind::Cone(_) | SurfaceKind::Sphere(_) | SurfaceKind::Torus(_) => {
            (Vec::new(), Vec::new())
        }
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

/// Whether the surfaces `a` and `b`, which match to second order at `ua` on `a` and `ub` on `b`,
/// are apart beside that point. Each smooth piece of `a` that holds `ua` is looked at from there
/// towards its corners, at each of [`STEPS`]: wherever the nearest point drops inside a piece of
/// `b` that holds `ub`, the gap must grow away from the sample ([`GROWTH`]) until it is clear
/// ([`CLEARLY_OFF`]). Two smooth pieces that are one over any patch are one wherever both reach, so
/// a piece seen off is no part of the other surface. `false` where the two stay together, or where
/// some piece of either one is not seen off the other.
///
/// # Errors
/// The kernel's, evaluating `a` and dropping points onto `b`; a cancellation.
fn apart_beside(
    k: &Kernel,
    (a, da, ua): (&Surface, &Extent2d, Point2),
    (b, db, ub): (&Surface, &Extent2d, Point2),
    tol_3d: f64,
) -> Result<bool> {
    let (Some(of_a), Some(of_b)) = (pieces_at(k, a, da, ua)?, pieces_at(k, b, db, ub)?) else {
        return Ok(false);
    };
    let inside = |[u, v]: &Piece, p: Point2| p.x > u[0] && p.x < u[1] && p.y > v[0] && p.y < v[1];
    // the gap from the point of `a` at `uv` to `b`, and the piece of `b` it drops inside
    let gap_at = |uv: Point2| -> Result<Option<(f64, usize)>> {
        let drop = b.drop_point::<NoObject>(
            k,
            a.evaluate_point(k, uv)?,
            db,
            &DropPointOptions {
                operation: SolverOperation::Minimize,
                ..DropPointOptions::default()
            },
        )?;
        let onto = of_b.iter().position(|q| inside(q, drop.result_uv));
        Ok(onto.filter(|_| drop.success).map(|q| (drop.gap, q)))
    };
    let mut seen_b = vec![false; of_b.len()];
    for [u, v] in &of_a {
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
                let mut nearest: Option<(f64, usize)> = None;
                let mut farthest = 0.0_f64;
                for step in STEPS {
                    let uv = Point2::new(ua.x + step * su * du, ua.y + step * sv * dv);
                    let Some((gap, onto)) = gap_at(uv)? else {
                        // a point past `b` ends the look: what lies farther says nothing
                        break;
                    };
                    nearest = nearest.or(Some((gap, onto)));
                    farthest = farthest.max(gap);
                }
                let Some((near, onto)) = nearest else {
                    continue;
                };
                if farthest <= CLEARLY_OFF * tol_3d || near < GROWTH * farthest {
                    return Ok(false);
                }
                seen = true;
                if let Some(seen_q) = seen_b.get_mut(onto) {
                    *seen_q = true;
                }
            }
        }
        if !seen {
            return Ok(false);
        }
    }
    Ok(!of_a.is_empty() && !seen_b.is_empty() && seen_b.into_iter().all(|q| q))
}

/// Whether two surfaces that match to second order at one sample (`a` at `ua`, `b` at `ub`) match
/// there alone, seen from the pieces of either one ([`apart_beside`]).
///
/// # Errors
/// Those of [`apart_beside`].
pub(super) fn match_is_one_point(
    k: &Kernel,
    a: (&Surface, &Extent2d, Point2),
    b: (&Surface, &Extent2d, Point2),
    tol_3d: f64,
) -> Result<bool> {
    Ok(apart_beside(k, a, b, tol_3d)? || apart_beside(k, b, a, tol_3d)?)
}
