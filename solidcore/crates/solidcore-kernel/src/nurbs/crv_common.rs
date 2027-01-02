//! NURBS circles, circular arcs, ellipses and elliptical arcs (quadratic, quartic and
//! quintic conic constructions) and circle weights.
//!
//! Upstream: `source/SMLib/src/NL_CrvCommon.cpp`, declarations in
//! `source/SMLib/inc/NL_CrvCommon.h`.
//!
//! | Rust                               | Upstream                          |
//! |------------------------------------|-----------------------------------|
//! | [`Arc`]                            | the `C, X, Y, r, as, ae` arguments |
//! | [`EllipseArc`]                     | the `C, X, Y, r1, r2, as, ae` arguments |
//! | [`quadratic_arc_tol`]              | `N_CreateQuadraticArcTol`         |
//! | [`quadratic_arc_min_arcs`]         | not upstream (WR-711)             |
//! | [`quartic_arc_tol`]                | `N_CreateQuarticArcTol`           |
//! | [`quintic_arc_tol`]                | `N_CreateQuinticArcTol`           |
//! | [`circ_arc`], [`DEFAULT_ANGLE_TOL`] | `N_CreateCircArc` (`at = 0.01`)  |
//! | [`circ_arc_tol`]                   | `N_CreateCircArcTol`              |
//! | [`circ_weights`]                   | `N_CalcCircWeights`               |
//! | [`elliptical_arc_tol`]             | `N_CreateEllipticalArcTol`        |
//! | [`elliptical_arc_ang_type_tol`], [`AngleType`] | `N_CreateEllipticalArcAngTypeTol` |
//!
//! Deviations:
//! - [`quadratic_arc_min_arcs`] (not upstream, WR-711) is `N_CreateQuadraticArcTol`
//!   with a floor on its arc count; at `0` it is that function.
//! - [`quadratic_arc_tol`] takes a short segment's middle control point from the circle, where
//!   upstream intersects the end tangents at every sweep.
//! - The output curve is returned as a new [`Curve`] (upstream fills the caller's
//!   `NL_CURVE`, allocating it when NULL, or checks that a pre-allocated one is large
//!   enough). The `NL_STACKS` arguments have no counterpart.
//! - Errors are [`NurbsFailure`]s (`NL_INP_ERR` is [`NurbsFailure::Input`],
//!   `NL_NUM_ERR` [`NurbsFailure::Numerical`]) instead of a flag plus the global
//!   `NL_ERROR` record.
//! - `N_CreateQuadraticArcTol` reads the uninitialised intersection flag when
//!   `N_IsectLineLine` fails (zero tangent or bad division); [`quadratic_arc_tol`]
//!   fails with `NL_INP_ERR` there, which is what upstream does when that flag
//!   happens to be non-zero.
//! - The conic type flag `ctp` is a [`ConicType`], so the `NL_CAL_ERR` branch of
//!   `N_CreateCircArcTol` for an unknown flag cannot be reached. The angle type `atp`
//!   is an [`AngleType`] (upstream: `0` circle angle, anything else ellipse angle).
//! - `N_CreateEllipticalArcAngTypeTol` loops forever for a non-finite end angle (and
//!   `N_CrvGetConicData` for non-finite or huge angles); the port returns
//!   `InvalidInput` instead (after [`CONIC_MAX_TURNS`] turns for the end angle
//!   normalisation, as [`conic_data`]).
//! - `N_CrvClosestPt` and the closure tests read the global `NL_MTOL`; the port uses
//!   [`MODEL_TOL`].

use crate::error::nurbs::NurbsFailure;
use crate::error::{Result, SolidError};
use crate::geom::context::ProofWork;
use crate::math::det;
use crate::math::Vec3;
use crate::nurbs::basis_basic::PTOL;
use crate::nurbs::crv_basic::{
    charge_conic_work, conic_data, conic_data_with_work, ConicType, Curve, CONIC_MAX_TURNS,
};
use crate::nurbs::geom::{
    dist_pt_pt, isect_line_line, normalize, project_pt_line, LinePlaneIsect, LineSeg, PI,
};
use crate::nurbs::math::{combine2_pts, translate_sum2_pts, CPoint, MODEL_TOL};

/// Angle tolerance in degrees used by [`circ_arc`] and [`circ_weights`] (upstream
/// `at = 0.01` in `N_CreateCircArc`), and by [`elliptical_arc_tol`] for a
/// non-positive tolerance.
pub const DEFAULT_ANGLE_TOL: f64 = 0.01;

fn invalid(operation: &'static str, reason: &'static str) -> SolidError {
    SolidError::InvalidInput { operation, reason }
}

fn slot<'a, T>(v: &'a mut [T], i: usize, op: &'static str) -> Result<&'a mut T> {
    v.get_mut(i)
        .ok_or_else(|| invalid(op, "index outside the curve arrays"))
}

fn get<T: Copy>(v: &[T], i: usize, op: &'static str) -> Result<T> {
    v.get(i)
        .copied()
        .ok_or_else(|| invalid(op, "index outside the curve arrays"))
}

/// A circle or circular arc: centre, axes (normalised by the constructors), radius
/// and start / end angles in degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Arc {
    /// Centre `C`.
    pub center: Vec3,
    /// X axis (angle 0).
    pub x: Vec3,
    /// Y axis (angle 90); the circle's normal is `X x Y`.
    pub y: Vec3,
    /// Radius.
    pub r: f64,
    /// Start angle in degrees.
    pub start: f64,
    /// End angle in degrees.
    pub end: f64,
}

/// An ellipse or elliptical arc: centre, axes, major / minor radii and start / end
/// angles in degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EllipseArc {
    /// Centre `C`.
    pub center: Vec3,
    /// Major axis direction.
    pub x: Vec3,
    /// Minor axis direction.
    pub y: Vec3,
    /// Major radius (along `x`).
    pub r1: f64,
    /// Minor radius (along `y`).
    pub r2: f64,
    /// Start angle in degrees.
    pub start: f64,
    /// End angle in degrees.
    pub end: f64,
}

/// How the angles of an [`EllipseArc`] are measured (upstream `atp`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AngleType {
    /// `atp = 0`: the angle of the point on the circle of radius `r1`, projected to
    /// the ellipse.
    #[default]
    Circle,
    /// `atp = 1`: the polar angle of the point on the ellipse.
    Ellipse,
}

/// The sine of a quadratic segment's sweep under which its middle control point is taken from the
/// circle instead of from the end tangents.
///
/// The two agree but for rounding. The intersection of the tangents is off along them by the
/// ends' rounding over the sine of the sweep, so at this value (about 15 degrees) by four times
/// that rounding, and without bound under it; the point from the circle is off by the rounding
/// alone at any sweep. Over it the intersection stays, so those arcs keep their bits.
pub(crate) const SHORT_ARC_SINE: f64 = 0.25;

/// Point `C + r cos(a) X + r sin(a) Y` and unit tangent `-sin(a) X + cos(a) Y`.
fn circle_pt(c: Vec3, x: Vec3, y: Vec3, r: f64, angle: f64) -> (Vec3, Vec3) {
    let cosa = det::cos(angle);
    let sina = det::sin(angle);
    let alf = r * cosa;
    let bet = r * sina;
    (
        translate_sum2_pts(c, alf, x, bet, y),
        combine2_pts(-sina, x, cosa, y),
    )
}

/// Quadratic (degree 2) NURBS circle or circular arc with double interior knots
/// (`N_CreateQuadraticArcTol`). The ends are snapped together when the sweep exceeds
/// `360 - at` degrees.
///
/// # Errors
///
/// `InvalidInput` for non-finite or huge angles; `NL_GEO_ERR` for a zero axis;
/// `NL_INP_ERR` when a segment's tangent lines cannot be intersected.
pub fn quadratic_arc_tol(arc: &Arc, at: f64) -> Result<Curve> {
    quadratic_arc_min_arcs(arc, at, 0)
}

/// [`quadratic_arc_tol`] split into at least `min_arcs` equal arcs (at most four):
/// the arc count [`quadratic_arc_tol`] picks from the sweep when that is more. Not
/// upstream: the sections of an exact circular fillet take the same count along the
/// rails (WR-711).
///
/// # Errors
///
/// As [`quadratic_arc_tol`].
pub fn quadratic_arc_min_arcs(arc: &Arc, at: f64, min_arcs: usize) -> Result<Curve> {
    quadratic_arc_min_arcs_with_work(arc, at, min_arcs, None)
}

fn quadratic_arc_min_arcs_with_work(
    arc: &Arc,
    at: f64,
    min_arcs: usize,
    work: Option<&ProofWork>,
) -> Result<Curve> {
    const OP: &str = "nurbs::crv_common::quadratic_arc_tol";
    let c = arc.center;
    let (r, as_deg) = (arc.r, arc.start);
    let angle_tol_deg = at;

    // Get number of arcs.
    let cd = conic_data_with_work(ConicType::Quadratic, as_deg, arc.end, work)?;
    let narcs = (cd.n / 2).max(min_arcs.min(4));
    let (ae, n) = (cd.ae, 2 * narcs);
    let m = n + cd.p + 1;
    let theta = ae - as_deg;
    let dtheta = theta / narcs as f64;

    if let Some(work) = work {
        // Actual quadratic N<=9,K<=12. Payload/headers, initialization/writes
        // and fixed per-segment intersection helpers are reserved before arrays.
        let cost = u64::try_from(n)
            .ok()
            .and_then(|n| n.checked_add(1))
            .and_then(|n| n.checked_mul(33))
            .and_then(|c| c.checked_add(u64::try_from(m).ok()?.checked_add(1)?.checked_mul(10)?))
            .and_then(|c| c.checked_add(u64::try_from(narcs).ok()?.checked_mul(16)?))
            .and_then(|c| c.checked_add(152));
        charge_conic_work(Some(work), cost, OP)?;
    }
    let mut pw = vec![CPoint::default(); n + 1];
    let mut u = vec![0.0; m + 1];

    // Get start point.
    let (x, _) = normalize(arc.x)?;
    let (y, _) = normalize(arc.y)?;

    let mut angle = (PI * dtheta) / 360.0;
    let w1 = det::cos(angle);

    angle = (PI * as_deg) / 180.0;
    let (mut p0, mut t0) = circle_pt(c, x, y, r, angle);
    *slot(&mut pw, 0, OP)? = CPoint::weighted(p0, 1.0);

    // Compute segments.
    let dangle = (PI * dtheta) / 180.0;
    let mut j = 0usize;

    for i in 1..=narcs {
        angle += dangle;
        let (p2, t2) = circle_pt(c, x, y, r, angle);

        // The end tangents meet at `r / cos(dtheta / 2)` on the arc's middle direction. A short
        // arc takes the point there: its tangents are nearly parallel, and their intersection
        // slides along them by the ends' rounding over the sweep (not upstream).
        let p1 = if det::sin(dangle) < SHORT_ARC_SINE && dtheta < 90.0 {
            let (p1, _) = circle_pt(c, x, y, r / w1, angle - 0.5 * dangle);
            // (the intersection refuses a non-finite arc itself)
            if !p1.to_array().iter().all(|v| v.is_finite()) {
                return Err(SolidError::nurbs(OP, NurbsFailure::Input));
            }
            p1
        } else {
            let l0 = LineSeg::new(p0, t0, false);
            let l2 = LineSeg::new(p2, t2, false);
            match isect_line_line(l0, l2) {
                Ok(Some(hit)) => hit.p,
                // Lines fail to intersect: this segment is very flat, use the midpoint
                // (upstream computes and ignores the distance of the ends here).
                Ok(None) => {
                    let _dist = dist_pt_pt(p0, p2);
                    combine2_pts(0.5, p0, 0.5, p2)
                }
                Err(_) => return Err(SolidError::nurbs(OP, NurbsFailure::Input)),
            }
        };

        *slot(&mut pw, j + 1, OP)? = CPoint::weighted(p1, w1);
        *slot(&mut pw, j + 2, OP)? = CPoint::weighted(p2, 1.0);

        if i < narcs {
            p0 = p2;
            t0 = t2;
        }
        j += 2;
    }

    // Ensure closure if theta = 360 degrees.
    if theta > 360.0 - angle_tol_deg {
        *slot(&mut pw, n, OP)? = get(&pw, 0, OP)?;
    }

    // Get knot vector.
    for i in 0..=2 {
        *slot(&mut u, i, OP)? = 0.0;
    }
    let inner: &[f64] = match narcs {
        2 => &[0.5, 0.5],
        3 => &[1.0 / 3.0, 1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0],
        4 => &[0.25, 0.25, 0.50, 0.50, 0.75, 0.75],
        _ => &[],
    };
    for (k, &v) in inner.iter().enumerate() {
        *slot(&mut u, 3 + k, OP)? = v;
    }
    for i in 0..=2 {
        *slot(&mut u, n + i + 1, OP)? = 1.0;
    }

    Curve::new(pw, 2, u)
}

/// Quartic (degree 4) NURBS circle or circular arc with quadruple interior knots and
/// a better parameterisation than [`quadratic_arc_tol`] (`N_CreateQuarticArcTol`).
///
/// # Errors
///
/// `InvalidInput` for non-finite or huge angles; `NL_GEO_ERR` for a zero axis;
/// `NL_NUM_ERR` when the reparameterisation cannot be solved; the errors of the
/// tangent intersection, or `NL_INP_ERR` when the tangents are parallel.
pub fn quartic_arc_tol(arc: &Arc, at: f64) -> Result<Curve> {
    const OP: &str = "nurbs::crv_common::quartic_arc_tol";
    let c = arc.center;
    let (r, as_deg) = (arc.r, arc.start);
    let angle_tol_deg = at;

    // Get number of arcs.
    let cd = conic_data(ConicType::Quartic, as_deg, arc.end)?;
    let (ae, n, m) = (cd.ae, cd.n, cd.m);

    let narcs = n / 4;
    let theta = ae - as_deg;

    let mut pw = vec![CPoint::default(); n + 1];
    let mut u = vec![0.0; m + 1];

    // Get start point.
    let (x, _) = normalize(arc.x)?;
    let (y, _) = normalize(arc.y)?;

    let dtheta = theta / narcs as f64;
    let mut angle = (PI * dtheta) / 180.0;
    let x2 = det::cos(angle);
    angle *= 0.5;
    let w1 = det::cos(angle);

    angle = (PI * as_deg) / 180.0;
    let (mut p0, mut t0) = circle_pt(c, x, y, r, angle);
    *slot(&mut pw, 0, OP)? = CPoint::weighted(p0, 1.0);

    // Compute quadratic segments and reparameterise them to quartics. First the two
    // parameters of the Bezier quadratic circle (u in [0,1]) which map to the points
    // at 1/4 and 3/4 of the sweep dtheta.
    let mut u1 = 0.0;
    let mut u2 = 0.0;
    for i in 0..2 {
        let ang = if i == 0 {
            (0.25 * PI * dtheta) / 180.0
        } else {
            (0.75 * PI * dtheta) / 180.0
        };
        let cs = det::cos(ang);

        let a = 1.0 - 2.0 * w1 + x2 - 2.0 * cs * (1.0 - w1); // quadratic equation
        let b = 2.0 * (w1 - 1.0) + 2.0 * cs * (1.0 - w1);
        let cc = 1.0 - cs;

        let disc = b * b - 4.0 * a * cc;
        if disc < 0.0 {
            return Err(SolidError::nurbs(OP, NurbsFailure::Numerical));
        }
        let disc = disc.sqrt(); // solve quadratic equation
        let v1 = (-b + disc) / (2.0 * a);
        let v2 = (-b - disc) / (2.0 * a);

        let root = if (0.0..=1.0).contains(&v1) {
            v1
        } else if (0.0..=1.0).contains(&v2) {
            v2
        } else {
            return Err(SolidError::nurbs(OP, NurbsFailure::Numerical));
        };
        if i == 0 {
            u1 = root;
        } else {
            u2 = root;
        }
    }

    // Use u1 and u2 to get the rational quadratic Bezier reparameterisation function:
    // a 2x2 linear system gives the middle control point (1D) and middle weight.
    let a = u1 - u2;
    let wf = -(8.0 + 10.0 * a) / (6.0 * a);
    let fw = (u1 * (10.0 + 6.0 * wf) - 1.0) / 6.0;

    let d = (2.0 * fw * fw) / 3.0;
    let cc = (1.0 - 6.0 * fw + 4.0 * wf * fw - 4.0 * fw * fw) / 3.0;
    let b = (-6.0 * wf + 2.0 * wf * wf - 4.0 * wf * fw + 6.0 * fw + 2.0 * fw * fw) / 3.0;
    let a = wf - fw;

    // Compute all the quadratic segments and reparameterise them: the three middle
    // control points of each quartic.
    let dangle = (PI * dtheta) / 180.0;
    let mut j = 0usize;

    for i in 1..=narcs {
        angle += dangle;
        let (p2, t2) = circle_pt(c, x, y, r, angle);

        let l0 = LineSeg::new(p0, t0, false);
        let l2 = LineSeg::new(p2, t2, false);

        let Some(hit) = isect_line_line(l0, l2)? else {
            return Err(SolidError::nurbs(OP, NurbsFailure::Input));
        };

        let qw = CPoint::weighted(hit.p, w1);
        let pj4 = CPoint::weighted(p2, 1.0);
        *slot(&mut pw, j + 4, OP)? = pj4;

        // The quadratic segment is Pw[j], Qw, Pw[j+4].
        let pj = get(&pw, j, OP)?;
        let pj1 = CPoint::combine2(a, pj, fw, qw);
        *slot(&mut pw, j + 1, OP)? = pj1;
        *slot(&mut pw, j + 2, OP)? = CPoint::combine4(b, pj, cc, qw, d, pj4, 2.0, pj1);
        *slot(&mut pw, j + 3, OP)? = CPoint::combine2(a, qw, fw, pj4);

        if i < narcs {
            p0 = p2;
            t0 = t2;
        }
        j += 4;
    }

    // Ensure closure if theta = 360 degrees.
    if theta > 360.0 - angle_tol_deg {
        *slot(&mut pw, n, OP)? = get(&pw, 0, OP)?;
    }

    // Get knot vector.
    for i in 0..=4 {
        *slot(&mut u, i, OP)? = 0.0;
    }
    match narcs {
        2 => {
            for i in 5..=8 {
                *slot(&mut u, i, OP)? = 0.5;
            }
        }
        3 => {
            for i in 5..=8 {
                *slot(&mut u, i, OP)? = 1.0 / 3.0;
            }
            for i in 9..=12 {
                *slot(&mut u, i, OP)? = 2.0 / 3.0;
            }
        }
        _ => {}
    }
    for i in 0..=4 {
        *slot(&mut u, n + i + 1, OP)? = 1.0;
    }

    Curve::new(pw, 4, u)
}

/// Quintic (degree 5) NURBS circle or circular arc without interior knots, a
/// rational quintic Bezier curve (`N_CreateQuinticArcTol`): a full quintic circle
/// whose segment between the start and end points is extracted.
///
/// # Errors
///
/// `InvalidInput` for non-finite or huge angles; `NL_GEO_ERR` for a zero axis; the
/// errors of [`Curve::closest_pt`] and [`Curve::extract_seg`].
pub fn quintic_arc_tol(arc: &Arc, at: f64) -> Result<Curve> {
    const OP: &str = "nurbs::crv_common::quintic_arc_tol";
    let c = arc.center;
    let (r, as_deg) = (arc.r, arc.start);
    let angle_tol_deg = at;

    // Get number of arcs.
    let cd = conic_data(ConicType::Quintic, as_deg, arc.end)?;
    let (ae, n, p, m) = (cd.ae, cd.n, cd.p, cd.m);

    let mut pw = vec![CPoint::default(); n + 1];
    let mut u = vec![0.0; m + 1];

    // Get start, end and mid points.
    let mut am = 0.5 * (as_deg + ae);
    am += 180.0; // ??

    let (x, _) = normalize(arc.x)?;
    let (y, _) = normalize(arc.y)?;

    let mut angle = (PI * as_deg) / 180.0;
    let ps = translate_sum2_pts(c, r * det::cos(angle), x, r * det::sin(angle), y);

    angle = (PI * ae) / 180.0;
    let pe = translate_sum2_pts(c, r * det::cos(angle), x, r * det::sin(angle), y);

    angle = (PI * am) / 180.0;
    let cosa = det::cos(angle);
    let sina = det::sin(angle);
    let alf = r * cosa;
    let bet = r * sina;

    let pm = translate_sum2_pts(c, alf, x, bet, y);
    let t = combine2_pts(-sina, x, cosa, y);
    let s = combine2_pts(-cosa, x, -sina, y);

    let (t, _) = normalize(t)?;
    let (s, _) = normalize(s)?;

    // Get quintic full circle.
    *slot(&mut pw, 0, OP)? = CPoint::weighted(pm, 5.0);
    *slot(&mut pw, 5, OP)? = CPoint::weighted(pm, 5.0);

    let a = combine2_pts(1.0, pm, 4.0 * r, t);
    *slot(&mut pw, 1, OP)? = CPoint::weighted(a, 1.0);

    let a = combine2_pts(1.0, pm, -4.0 * r, t);
    *slot(&mut pw, 4, OP)? = CPoint::weighted(a, 1.0);

    let a = translate_sum2_pts(c, 3.0 * r, s, 2.0 * r, t);
    *slot(&mut pw, 2, OP)? = CPoint::weighted(a, 1.0);

    let a = translate_sum2_pts(c, 3.0 * r, s, -2.0 * r, t);
    *slot(&mut pw, 3, OP)? = CPoint::weighted(a, 1.0);

    for i in 0..=5 {
        *slot(&mut u, i, OP)? = 0.0;
        *slot(&mut u, i + 6, OP)? = 1.0;
    }

    // Extract curve segment.
    if (ae - as_deg) > 360.0 - angle_tol_deg {
        *slot(&mut pw, 5, OP)? = get(&pw, 0, OP)?;
        return Curve::new(pw, p, u);
    }
    let cur = Curve::new(pw, p, u)?;

    let mut dangle = as_deg - am;
    dangle += 360.0;
    let u0 = dangle / 360.0;
    let (us, _) = cur.closest_pt(ps, u0, MODEL_TOL, MODEL_TOL)?;

    dangle = ae - am;
    if dangle < 0.0 {
        dangle += 360.0;
    }
    let u0 = dangle / 360.0;
    let (ue, _) = cur.closest_pt(pe, u0, MODEL_TOL, MODEL_TOL)?;

    cur.extract_seg(us, ue)
}

/// NURBS circle or circular arc of type `ctp` with the default angle tolerance
/// [`DEFAULT_ANGLE_TOL`] (`N_CreateCircArc`).
///
/// # Errors
///
/// As [`circ_arc_tol`].
pub fn circ_arc(arc: &Arc, ctp: ConicType) -> Result<Curve> {
    circ_arc_tol(arc, DEFAULT_ANGLE_TOL, ctp)
}

/// NURBS circle or circular arc of type `ctp` (`N_CreateCircArcTol`): degree 2 with
/// double interior knots, degree 4 with quadruple interior knots, or a degree 5
/// Bezier curve. `at` is the angle tolerance in degrees for closing full circles.
///
/// # Errors
///
/// The errors of [`quadratic_arc_tol`], [`quartic_arc_tol`] or [`quintic_arc_tol`].
pub fn circ_arc_tol(arc: &Arc, at: f64, ctp: ConicType) -> Result<Curve> {
    match ctp {
        ConicType::Quadratic => quadratic_arc_tol(arc, at),
        ConicType::Quartic => quartic_arc_tol(arc, at),
        ConicType::Quintic => quintic_arc_tol(arc, at),
    }
}

fn circ_arc_tol_with_work(
    arc: &Arc,
    at: f64,
    ctp: ConicType,
    work: Option<&ProofWork>,
) -> Result<Curve> {
    if let Some(work) = work {
        // Only the actual query's quadratic fallback is priced by this companion.
        if ctp != ConicType::Quadratic {
            work.disable();
            return Err(work.stopped("nurbs::crv_common::circ_arc_tol"));
        }
        quadratic_arc_min_arcs_with_work(arc, at, 0, Some(work))
    } else {
        circ_arc_tol(arc, at, ctp)
    }
}

/// Weights `w[0..=k]` of the unit circle arc from `as_deg` to `ae_deg` degrees built
/// by [`circ_arc`] with type `ctp` (`N_CalcCircWeights`); the highest index `k` is
/// `len - 1`.
///
/// # Errors
///
/// As [`circ_arc`].
pub fn circ_weights(as_deg: f64, ae_deg: f64, ctp: ConicType) -> Result<Vec<f64>> {
    // Create unit circle.
    let arc = Arc {
        center: Vec3::new(0.0, 0.0, 0.0),
        x: Vec3::new(1.0, 0.0, 0.0),
        y: Vec3::new(0.0, 1.0, 0.0),
        r: 1.0,
        start: as_deg,
        end: ae_deg,
    };
    let cur = circ_arc(&arc, ctp)?;

    // Extract weights.
    Ok(cur.cpts().iter().map(|pw| pw.w).collect())
}

/// NURBS ellipse or elliptical arc with circle angles ([`AngleType::Circle`])
/// (`N_CreateEllipticalArcTol`); a non-positive `at` becomes
/// [`DEFAULT_ANGLE_TOL`].
///
/// # Errors
///
/// As [`elliptical_arc_ang_type_tol`].
pub fn elliptical_arc_tol(e: &EllipseArc, at: f64, ctp: ConicType) -> Result<Curve> {
    elliptical_arc_tol_with_work(e, at, ctp, None)
}

/// Optional query work, forwarded through the same normalization and construction.
pub(crate) fn elliptical_arc_tol_with_work(
    e: &EllipseArc,
    at: f64,
    ctp: ConicType,
    work: Option<&ProofWork>,
) -> Result<Curve> {
    let a_tol = if at <= 0.0 { DEFAULT_ANGLE_TOL } else { at };
    elliptical_arc_ang_type_tol_with_work(e, a_tol, AngleType::Circle, ctp, work)
}

/// NURBS ellipse or elliptical arc (`N_CreateEllipticalArcAngTypeTol`): the circle
/// of radius `r1` over the corresponding angles ([`circ_arc_tol`] with type `ctp`),
/// scaled by `r2 / r1` towards the major axis. `atp` says whether the start and end
/// angles are circle angles or polar angles on the ellipse.
///
/// # Errors
///
/// `InvalidInput` for a non-finite or huge end angle; `NL_GEO_ERR` for a zero axis;
/// the errors of [`circ_arc_tol`]; `NL_INP_ERR` when a control point cannot be
/// projected to the major axis.
pub fn elliptical_arc_ang_type_tol(
    e: &EllipseArc,
    at: f64,
    atp: AngleType,
    ctp: ConicType,
) -> Result<Curve> {
    elliptical_arc_ang_type_tol_with_work(e, at, atp, ctp, None)
}

fn elliptical_arc_ang_type_tol_with_work(
    e: &EllipseArc,
    at: f64,
    atp: AngleType,
    ctp: ConicType,
    work: Option<&ProofWork>,
) -> Result<Curve> {
    const OP: &str = "nurbs::crv_common::elliptical_arc_ang_type_tol";
    charge_conic_work(work, Some(66), OP)?;
    let c = e.center;
    let (r1, r2, as_deg) = (e.r1, e.r2, e.start);
    let mut ae = e.end;

    // Normalize vectors.
    let (x, _) = normalize(e.x)?;
    let (y, _) = normalize(e.y)?;

    let lx = LineSeg::new(c, x, false);

    // Get start and end points.
    if !ae.is_finite() {
        return Err(invalid(OP, "non-finite end angle"));
    }
    let mut turns = 0usize;
    while ae <= as_deg {
        charge_conic_work(work, Some(8), OP)?;
        ae += 360.0;
        turns += 1;
        if turns > CONIC_MAX_TURNS {
            return Err(invalid(OP, "end angle too far from the start angle"));
        }
    }
    while (ae - as_deg) >= 360.1 {
        charge_conic_work(work, Some(8), OP)?;
        ae -= 360.0;
        turns += 1;
        if turns > CONIC_MAX_TURNS {
            return Err(invalid(OP, "end angle too far from the start angle"));
        }
    }
    if (ae - as_deg) > 360.0 {
        ae = as_deg + 360.0;
    }

    let mut apnt = [0.0; 2];
    for (ap_out, ang) in apnt.iter_mut().zip([as_deg, ae]) {
        let angle = (PI * ang) / 180.0;

        let (alf, bet) = match atp {
            AngleType::Circle => {
                // Point on circle at angle, projected to the ellipse.
                (r1 * det::cos(angle), r2 * det::sin(angle))
            }
            AngleType::Ellipse => {
                // Point on the ellipse at polar angle: with e = tan(angle),
                // x = a*b/sqrt(a*a*e*e + b*b) and y = b/a * sqrt(a*a - x*x).
                let e = det::tan(angle);
                let mut alf = r1 * r2 / (r2 * r2 + r1 * r1 * e * e).sqrt();
                if det::cos(angle) < 0.0 {
                    alf = -alf;
                }
                let mut bet = r1 * r1 - alf * alf;
                if bet < 1.0e-12 {
                    bet = 0.0;
                } else {
                    bet = (r2 / r1) * bet.sqrt();
                }
                if det::sin(angle) < 0.0 {
                    bet = -bet;
                }
                (alf, bet)
            }
        };

        // Polar angle of the circle point.
        let tmp_angle = det::atan2(bet / r2, alf / r1);
        let mut ap = (180.0 * tmp_angle) / PI;

        // Angle snapping up to NL_PTOL degrees.
        if ap.abs() <= PTOL {
            ap = 0.0;
        }
        if ap < 0.0 {
            ap += 360.0;
        }
        *ap_out = ap;
    }
    let [ap0, ap1] = apnt;

    // Compute circle/circular arc.
    let arc = Arc {
        center: c,
        x,
        y,
        r: r1,
        start: ap0,
        end: ap1,
    };
    let mut cur = circ_arc_tol_with_work(&arc, at, ctp, work)?;

    // Apply affine transformation to get ellipse control points.
    let fac = r2 / r1;
    let omf = 1.0 - fac;

    if let Some(work) = work {
        let (backing, _) = cur.storage();
        let cost = u64::try_from(backing)
            .ok()
            .and_then(|n| n.checked_mul(32))
            .and_then(|c| c.checked_add(u64::try_from(cur.cpts().len()).ok()?.checked_mul(3)?))
            .and_then(|c| c.checked_add(40));
        charge_conic_work(Some(work), cost, OP)?;
    }
    for pw in cur.cpts_mut() {
        let (p, w) = pw.to_euclid_and_w();
        let q = match project_pt_line(lx, p)? {
            LinePlaneIsect::Hit { p: q, .. } => q,
            LinePlaneIsect::Parallel | LinePlaneIsect::OutOfBounds { .. } => {
                return Err(SolidError::nurbs(OP, NurbsFailure::Input));
            }
        };
        let p = combine2_pts(fac, p, omf, q);
        *pw = CPoint::weighted(p, w);
    }

    Ok(cur)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::knots::Side;

    fn unit_arc(start: f64, end: f64) -> Arc {
        Arc {
            center: Vec3::new(1.0, 2.0, 3.0),
            x: Vec3::new(2.0, 0.0, 0.0),
            y: Vec3::new(0.0, 3.0, 0.0),
            r: 2.0,
            start,
            end,
        }
    }

    fn point(cur: &Curve, t: f64) -> Vec3 {
        cur.eval(t, Side::Left).unwrap()
    }

    fn assert_on_circle(cur: &Curve, arc: &Arc) {
        let (u0, u1) = (cur.knots()[0], *cur.knots().last().unwrap());
        for k in 0..=20 {
            let t = u0 + (u1 - u0) * f64::from(k) / 20.0;
            let p = point(cur, t);
            let d = p - arc.center;
            assert!(
                (d.length() - arc.r).abs() < 1e-9,
                "t={t} |d|={}",
                d.length()
            );
        }
    }

    #[test]
    fn quadratic_quarter_circle() {
        let arc = unit_arc(0.0, 90.0);
        let cur = quadratic_arc_tol(&arc, 0.01).unwrap();
        assert_eq!((cur.n(), cur.degree(), cur.m()), (2, 2, 5));
        assert_eq!(cur.knots(), &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
        let w = cur.cpts()[1].w;
        assert!((w - core::f64::consts::FRAC_1_SQRT_2).abs() < 1e-15);
        assert_on_circle(&cur, &arc);
    }

    /// A short arc's middle parameter is its middle angle to the points' own rounding: where the
    /// end tangents were intersected the middle slid along the arc by the rounding over the sweep,
    /// 1e-11 on the shortest here.
    #[test]
    fn a_short_arc_halves_at_its_middle_angle() {
        let (x, y) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        let center = Vec3::new(0.0, 0.0, 0.0);
        for r in [0.83, 58.3, 347.9] {
            for sweep in [0.021, 0.19, 0.83, 3.1, 11.0, 17.0] {
                for k in 0..90 {
                    let start = 3.7 + 4.0 * f64::from(k);
                    let end = start + sweep;
                    let arc = Arc {
                        center,
                        x,
                        y,
                        r,
                        start,
                        end,
                    };
                    let cur = quadratic_arc_tol(&arc, DEFAULT_ANGLE_TOL).unwrap();
                    let (exact, _) = circle_pt(center, x, y, r, PI * (start + 0.5 * sweep) / 180.0);
                    let off = (point(&cur, 0.5) - exact).length();
                    assert!(
                        off < 1e-14 * r,
                        "r {r}, {sweep} degrees from {start}: {off:e}"
                    );
                }
            }
        }
    }

    #[test]
    fn full_circles_close() {
        for ctp in [ConicType::Quadratic, ConicType::Quartic, ConicType::Quintic] {
            let arc = unit_arc(30.0, 30.0);
            let cur = circ_arc(&arc, ctp).unwrap();
            let pw = cur.cpts();
            assert_eq!(pw[0], pw[cur.n()]);
            assert_on_circle(&cur, &arc);
        }
    }

    #[test]
    fn partial_arcs_lie_on_circle() {
        for ctp in [ConicType::Quadratic, ConicType::Quartic, ConicType::Quintic] {
            for (s, e) in [(0.0, 45.0), (10.0, 200.0), (-30.0, 250.0), (100.0, 50.0)] {
                let arc = unit_arc(s, e);
                let cur = circ_arc(&arc, ctp).unwrap();
                assert_on_circle(&cur, &arc);
            }
        }
    }

    #[test]
    fn weights_of_half_circle() {
        let w = circ_weights(0.0, 180.0, ConicType::Quadratic).unwrap();
        assert_eq!(w.len(), 5);
        assert_eq!(w[0], 1.0);
        assert_eq!(w[2], 1.0);
        assert!((w[1] - core::f64::consts::FRAC_1_SQRT_2).abs() < 1e-15);
    }

    #[test]
    fn zero_axis_fails() {
        let mut arc = unit_arc(0.0, 90.0);
        arc.x = Vec3::new(0.0, 0.0, 0.0);
        let e = quadratic_arc_tol(&arc, 0.01).unwrap_err();
        assert!(matches!(e.nurbs_failure(), Some(NurbsFailure::Geometry)));
    }

    /// The failure a routine reports when the input defeats it (the goldens'
    /// `cov_quartic_circ_arc_tiny_sweep_*` cases): a typed NURBS failure, with the
    /// failing routine's path, kind `InvalidInput`, the `SM_ERR` its `Sm*` callers report and
    /// the `NL_INP_ERR` number the C++ stores.
    #[test]
    fn parallel_tangents_fail_as_typed_input_failures() {
        use crate::error::{nurbs::nlib_number, ErrorKind, SM_ERR};
        let arc = Arc {
            center: Vec3::new(1.0, 2.0, 3.0),
            x: Vec3::new(1.0, 0.0, 0.0),
            y: Vec3::new(0.0, 1.0, 0.0),
            r: 10.0,
            start: 0.0,
            end: 1.2e-6,
        };
        for e in [
            quartic_arc_tol(&arc, DEFAULT_ANGLE_TOL).unwrap_err(),
            circ_arc(&arc, ConicType::Quartic).unwrap_err(),
        ] {
            assert_eq!(e.nurbs_failure(), Some(&NurbsFailure::Input), "{e}");
            assert!(e.is_nurbs_failure());
            assert_eq!(e.operation(), "nurbs::crv_common::quartic_arc_tol");
            assert_eq!(e.kind(), ErrorKind::InvalidInput);
            assert!(!e.is_port_failure());
            assert!(e.is_status_answer());
            assert_eq!(e.sm_status(), Some(SM_ERR));
            assert_eq!(nlib_number(&e), Some(14));
            assert_eq!(
                e.to_string(),
                "nurbs::crv_common::quartic_arc_tol: the input data is not valid"
            );
        }
    }

    #[test]
    fn ellipse_points_satisfy_equation() {
        let e = EllipseArc {
            center: Vec3::new(0.0, 0.0, 0.0),
            x: Vec3::new(1.0, 0.0, 0.0),
            y: Vec3::new(0.0, 1.0, 0.0),
            r1: 3.0,
            r2: 1.5,
            start: 20.0,
            end: 300.0,
        };
        for atp in [AngleType::Circle, AngleType::Ellipse] {
            for ctp in [ConicType::Quadratic, ConicType::Quartic, ConicType::Quintic] {
                let cur = elliptical_arc_ang_type_tol(&e, 0.01, atp, ctp).unwrap();
                let (u0, u1) = (cur.knots()[0], *cur.knots().last().unwrap());
                for k in 0..=10 {
                    let p = point(&cur, u0 + (u1 - u0) * f64::from(k) / 10.0);
                    let v = det::powi(p.x / 3.0, 2) + det::powi(p.y / 1.5, 2);
                    assert!((v - 1.0).abs() < 1e-9, "{atp:?} {ctp:?} {v}");
                }
            }
        }
    }

    /// A short arc's middle control point is not intersected, which refused these.
    #[test]
    fn a_non_finite_short_arc_is_rejected() {
        let good = unit_arc(0.0, 5.0);
        assert!(quadratic_arc_tol(&good, DEFAULT_ANGLE_TOL).is_ok());
        let centre = |v: f64| Vec3::new(0.0, v, 0.0);
        for bad in [
            Arc {
                r: f64::NAN,
                ..good
            },
            Arc {
                r: f64::INFINITY,
                ..good
            },
            Arc {
                center: centre(f64::NAN),
                ..good
            },
            Arc {
                center: centre(f64::NEG_INFINITY),
                ..good
            },
        ] {
            let e = quadratic_arc_tol(&bad, DEFAULT_ANGLE_TOL).unwrap_err();
            assert_eq!(
                e.nurbs_failure(),
                Some(&NurbsFailure::Input),
                "{bad:?}: {e}"
            );
        }
    }

    #[test]
    fn non_finite_end_angle_is_rejected() {
        let e = EllipseArc {
            center: Vec3::new(0.0, 0.0, 0.0),
            x: Vec3::new(1.0, 0.0, 0.0),
            y: Vec3::new(0.0, 1.0, 0.0),
            r1: 3.0,
            r2: 1.5,
            start: 0.0,
            end: f64::INFINITY,
        };
        assert!(elliptical_arc_tol(&e, 0.0, ConicType::Quadratic).is_err());
    }

    #[test]
    fn optional_elliptical_arc_work_preserves_exact_output_and_stops_actual_turns() {
        let arc = EllipseArc {
            center: Vec3::ZERO,
            x: Vec3::X,
            y: Vec3::Y,
            r1: 3.0,
            r2: 1.5,
            start: 0.0,
            end: 360.0,
        };
        let ordinary = elliptical_arc_tol(&arc, 0.01, ConicType::Quadratic).unwrap();
        let work = ProofWork::new(2_000);
        let observed =
            elliptical_arc_tol_with_work(&arc, 0.01, ConicType::Quadratic, Some(&work)).unwrap();
        assert_eq!(observed.cpts(), ordinary.cpts());
        assert_eq!(observed.knots(), ordinary.knots());
        assert_eq!(observed.array_sizes(), (8, 11));
        assert!(!work.is_disabled());
        let many_turns = EllipseArc {
            end: 360.0 * 10_000.0,
            ..arc
        };
        assert!(matches!(
            elliptical_arc_tol_with_work(&many_turns, 0.01, ConicType::Quadratic, Some(&work)),
            Err(SolidError::OutOfFuel { .. })
        ));
        assert!(work.is_disabled());
        // No global allowance affects the original public constructor.
        assert_eq!(
            elliptical_arc_tol(&arc, 0.01, ConicType::Quadratic)
                .unwrap()
                .cpts(),
            ordinary.cpts()
        );
    }
}
