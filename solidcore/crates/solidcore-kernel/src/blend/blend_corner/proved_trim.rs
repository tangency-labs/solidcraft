//! Trims on rounds kept as their definitions, proved against their edges (#23151).
//!
//! Upstream: none (solidcore-native; the fork joins the two vertices of a cross section on
//! each round with `sm_CreateUVCurve`, and takes a mitre's trims from the rounds' traced
//! intersection).
//!
//! | Rust                 | Upstream |
//! |----------------------|----------|
//! | [`proved_trim_gap`]  | none     |
//! | [`held_in_domain`]   | none     |
//! | [`lifted_trim`]      | none     |
//! | [`paced_trim`]       | none     |
//!
//! An edge on a round is a curve in space and a trim, a curve in the round's parameters.
//! The round's face is cut where the trim runs, so the trim must map onto the edge: the
//! distance between the round at the trim and the edge, at one parameter, over the whole
//! edge, within the corner's tolerance. A check at sample points proves nothing of the
//! stretch between them (`docs/definitions-and-certificates.md` §4): the distance is
//! enclosed, by [`certified_lift`], which takes a surface that is its net. A round kept as
//! its definition S is not; its net B is proved within the definition's bound of S at
//! every parameter, so the distance is enclosed on B and the bound added.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use crate::blend::blend_corner::patch::foot_on_surface;
use crate::curve::curve::Curve;
use crate::error::{Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::kernel::Kernel;
use crate::math::{Point2, Point3};
use crate::nurbs::b_spline_curve::p2::ControlPointForm;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::nurbs::crv_fit::p1::ParamMethod;
use crate::nurbs::knots::Side;
use crate::surface::surface::exact_pieces::certified_lift;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::{Surface, SurfaceKind};

const OP: &str = "blend::blend_corner::proved_trim::lifted_trim";

/// The most intervals a lifted trim is cut into.
const MOST: usize = 256;

/// A surface's point and first partials, from the left at a knot.
const FIRST_ORDER: EvaluateFlags = EvaluateFlags {
    u_side: Side::Left,
    v_side: Side::Left,
    only_upper_half: true,
    non_zero_tangents: false,
};

/// A proved bound on how far the trim `uv` of `surface` stands from its edge `curve`: for
/// every `t` of `ivl`, the interval the two share, `surface(uv(t))` is within the returned distance of
/// `curve(t)`. Enclosed, with its rounding ([`certified_lift`]). A round kept as its
/// definition is read on its net, and the net's proved distance from the definition is
/// added (module docs). `None` where the distance is not proved within `tol`.
///
/// # Errors
///
/// Those of the enclosure other than its refusal (`Unsupported`: a distance not proved
/// within `tol`, or a curve kind it does not take), which is `None` here.
pub fn proved_trim_gap(
    k: &Kernel,
    surface: &Surface,
    uv: &Curve,
    curve: &Curve,
    ivl: Extent1d,
    tol: f64,
) -> Result<Option<f64>> {
    let (net, bound) = match surface.kind() {
        SurfaceKind::ProceduralBlend(blend) => {
            (Some(Surface::from(blend.net().copy())), blend.bound())
        }
        _ => (None, 0.0),
    };
    // the two roundings of the budget and of the sum
    let room = (tol - bound) * (1.0 - 4.0 * f64::EPSILON);
    if room.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
        return Ok(None);
    }
    match certified_lift(k, net.as_ref().unwrap_or(surface), uv, curve, ivl, room) {
        Ok(gap) => Ok(Some((gap + bound) * (1.0 + 4.0 * f64::EPSILON))),
        Err(SolidError::Unsupported { .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Holds the fitted trim `uv` inside `domain`: every control point outside is put on the
/// side it is past, and the curve, which has no weights, then lies in the box its control
/// points lie in. A trim that touches a side of the domain along the side has a fit
/// whose control points stand past it by the fit's error, and one that ends on a side by
/// its rounding. The trim is proved against its edge after this ([`proved_trim_gap`]), so
/// a move that takes it off the edge is not accepted.
///
/// # Errors
///
/// Those of reading and writing the control points.
pub fn held_in_domain(uv: &mut BSplineCurve, domain: &Extent2d) -> Result<()> {
    let (lo, hi) = (domain.min(), domain.max());
    let (points, _) = uv.control_polygon()?;
    for (index, point) in points.into_iter().enumerate() {
        let held = Point3::new(
            point.x.max(lo.x).min(hi.x),
            point.y.max(lo.y).min(hi.y),
            0.0,
        );
        if held != point {
            uv.set_control_point(ControlPointForm::NonRational, index, held, 1.0)?;
        }
    }
    Ok(())
}

/// The trim of the edge `curve` on the round `surface` it runs across: the curve through
/// the feet of the edge's points on the round, at the edge's own parameters, cut finer
/// until its distance from the edge is proved within `tol` ([`proved_trim_gap`]). `None`
/// where a point of the edge has no foot on the round or the distance is not proved at
/// [`MOST`] intervals. The trim is held in the round's domain ([`held_in_domain`]).
///
/// # Errors
///
/// Those of the evaluations, the drop, the fit and the enclosure; cancellation.
pub fn lifted_trim(
    k: &Kernel,
    surface: &Surface,
    curve: &Curve,
    tol: f64,
) -> Result<Option<Curve>> {
    let ivl = curve.natural_interval();
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let from = curve.evaluate_point(k, ivl.min())?;
    let dropped = surface.drop_point::<NoObject>(k, from, &domain, &DropPointOptions::default())?;
    if !dropped.success || dropped.gap > tol {
        return Ok(None);
    }
    proved_through_feet(k, surface, curve, tol, |params| {
        let mut feet = Vec::new();
        let mut guess = dropped.result_uv;
        for &t in params {
            let Some(foot) = foot_on_surface(k, surface, curve.evaluate_point(k, t)?, guess)?
            else {
                return Ok(None);
            };
            guess = foot;
            feet.push(Point3::new(foot.x, foot.y, 0.0));
        }
        // a foot at an end of the edge on a pole of the round takes the free parameter the
        // trim arrives at it with
        let count = params.len().saturating_sub(1);
        for (end, near, next) in [
            (0, 1, 2),
            (count, count.saturating_sub(1), count.saturating_sub(2)),
        ] {
            on_pole_as_arrived(k, surface, &domain, &mut feet, [end, near, next], tol)?;
        }
        Ok(Some(feet))
    })
}

/// The trim that runs where `line`, a curve in the parameters of `surface`, runs, at the
/// pace of the edge `curve`: the curve through the points of `line` whose points on the
/// surface are nearest the edge's, at the edge's own parameters, from the line's start to
/// its end, cut finer until its distance from the edge is proved within `tol`
/// ([`proved_trim_gap`]). A straight `line` between the ends of the edge can lie on it and
/// still pass its points at other parameters. The face is cut where it was: only the pace
/// changes. `None` where the nearest point is not found (the surface does not move along
/// `line` there) or the distance is not proved at [`MOST`] intervals.
///
/// # Errors
///
/// Those of the evaluations, the fit and the enclosure; cancellation.
pub fn paced_trim(
    k: &Kernel,
    surface: &Surface,
    line: &Curve,
    curve: &Curve,
    tol: f64,
) -> Result<Option<Curve>> {
    let own = line.natural_interval();
    proved_through_feet(k, surface, curve, tol, |params| {
        let count = params.len().saturating_sub(1);
        let mut feet = Vec::new();
        let mut at = own.min();
        for (ii, &t) in params.iter().enumerate() {
            at = if ii == 0 {
                own.min()
            } else if ii == count {
                own.max()
            } else {
                match nearest_along(k, surface, line, curve.evaluate_point(k, t)?, at)? {
                    Some(at) => at,
                    None => return Ok(None),
                }
            };
            feet.push(line.evaluate_point(k, at)?);
        }
        Ok(Some(feet))
    })
}

/// The parameter of `line`, a curve in the parameters of `surface`, whose point on the
/// surface is nearest `point`, from the guess `at`: Gauss-Newton on the distance along the
/// line, held in the line's interval. `None` where the surface does not move along the line,
/// or the steps do not come down to a billionth of the interval in 40 (the trim through the
/// points is proved against its edge, so they need no more).
///
/// # Errors
///
/// Those of the evaluations.
fn nearest_along(
    k: &Kernel,
    surface: &Surface,
    line: &Curve,
    point: Point3,
    mut at: f64,
) -> Result<Option<f64>> {
    let own = line.natural_interval();
    let small = 1e-9 * (own.max() - own.min());
    for _ in 0..40 {
        let along = line.evaluate(k, at, 1, true, false)?;
        let (Some(&uv), Some(&d)) = (along.first(), along.get(1)) else {
            return Ok(None);
        };
        let on = surface.evaluate(k, Point2::new(uv.x, uv.y), 1, 1, FIRST_ORDER)?;
        let part = |i: usize, j: usize| on.get(i).and_then(|row| row.get(j)).copied();
        let (Some(p), Some(su), Some(sv)) = (part(0, 0), part(1, 0), part(0, 1)) else {
            return Ok(None);
        };
        let moves = su * d.x + sv * d.y;
        let square = moves.dot(moves);
        if square.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
            return Ok(None);
        }
        let next = (at + moves.dot(point - p) / square)
            .max(own.min())
            .min(own.max());
        let step = (next - at).abs();
        at = next;
        if step <= small {
            return Ok(Some(at));
        }
    }
    Ok(None)
}

/// The trim of the edge `curve` through the points `feet` gives for even steps of the edge's
/// parameters (its ends exact), cut from 8 intervals to at most [`MOST`] until its distance
/// from the edge is proved within `tol` ([`proved_trim_gap`]), held in the surface's domain
/// ([`held_in_domain`]). `None` where `feet` has none or the distance is not proved.
///
/// # Errors
///
/// Those of `feet`, the fit and the enclosure; cancellation.
fn proved_through_feet(
    k: &Kernel,
    surface: &Surface,
    curve: &Curve,
    tol: f64,
    mut feet: impl FnMut(&[f64]) -> Result<Option<Vec<Point3>>>,
) -> Result<Option<Curve>> {
    let ivl = curve.natural_interval();
    let (t0, t1) = (ivl.min(), ivl.max());
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let mut count: usize = 8;
    loop {
        k.check_cancelled(OP)?;
        let params: Vec<f64> = (0..=count)
            .map(|ii| {
                if ii == count {
                    t1
                } else {
                    t0 + (t1 - t0) * (ii as f64 / count as f64)
                }
            })
            .collect();
        let Some(points) = feet(&params)? else {
            return Ok(None);
        };
        let mut fitted = BSplineCurve::create_interpolating_curve_with_params(
            ParamMethod::ChordLength,
            2,
            3,
            &points,
            &[],
            None,
            false,
            Some(&params),
        )?;
        held_in_domain(&mut fitted, &domain)?;
        let uv = Curve::from(fitted);
        if proved_trim_gap(k, surface, &uv, curve, ivl, tol)?.is_some() {
            return Ok(Some(uv));
        }
        if count >= MOST {
            return Ok(None);
        }
        count *= 2;
    }
}

/// Where `feet[end]` lies on a pole of `surface` (a side of `domain` the surface collapses
/// along to one point, [`Surface::is_singularity`] at `tol`), its free parameter along that
/// side as the trim arrives at it: carried on in a line from the feet `near` and `next`
/// beside it (the feet are at even steps of the edge's parameter). Every value of the free
/// parameter names the pole's one point, so the foot's own is whatever the solve drifted
/// to, and the trim fitted through it turned along the pole to reach it: a dog leg the body
/// check refuses (`Bad UVTrimCurve Near Pole`), and only proved within `tol` once cut into
/// [`MOST`] intervals (SolidCraft #28481: a ball's end section from its rim to its pole, the
/// pole's foot at u = 0.74 where the section runs at u = 0). The foot keeps its point, the
/// pole; the trim is proved against the edge after this as before. The value is held in
/// `domain`. A foot off every pole is left as it is.
///
/// # Errors
///
/// Those of the singularity test.
fn on_pole_as_arrived(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    feet: &mut [Point3],
    [end, near, next]: [usize; 3],
    tol: f64,
) -> Result<()> {
    let (Some(&at), Some(&a), Some(&b)) = (feet.get(end), feet.get(near), feet.get(next)) else {
        return Ok(());
    };
    let sing = surface.is_singularity(k, Point2::new(at.x, at.y), tol, false)?;
    if !sing.singular {
        return Ok(());
    }
    let (lo, hi) = (domain.min(), domain.max());
    let side = |x: f64, lo: f64, hi: f64| {
        let reach = 1e-9 * (1.0 + (hi - lo).abs());
        (x - lo).abs() <= reach || (x - hi).abs() <= reach
    };
    let carried = |a: f64, b: f64, lo: f64, hi: f64| (2.0 * a - b).max(lo).min(hi);
    let held = match sing.direction {
        // a pole of constant v: u runs along it
        SurfParamType::U if side(at.y, lo.y, hi.y) => {
            Point3::new(carried(a.x, b.x, lo.x, hi.x), at.y, 0.0)
        }
        SurfParamType::V if side(at.x, lo.x, hi.x) => {
            Point3::new(at.x, carried(a.y, b.y, lo.y, hi.y), 0.0)
        }
        _ => return Ok(()),
    };
    if !(held.x.is_finite() && held.y.is_finite()) {
        return Ok(());
    }
    if let Some(slot) = feet.get_mut(end) {
        *slot = held;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::curve::CurveKind;
    use crate::curve::line::Line;
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::nurbs::crv_basic::Curve as NlCurve;
    use crate::nurbs::math::CPoint;
    use crate::nurbs::srf_basic::Surface as NlSurface;
    use crate::surface::plane::Plane;

    fn spline(points: &[[f64; 3]], dim: u64) -> BSplineCurve {
        let degree = points.len() - 1;
        let pw = points
            .iter()
            .map(|p| CPoint::new(p[0], p[1], p[2], 1.0))
            .collect();
        let mut knots = vec![0.0; degree + 1];
        knots.extend(vec![1.0; degree + 1]);
        BSplineCurve::from_nurb(NlCurve::new(pw, degree, knots).unwrap(), dim, false)
    }

    /// `S(u, v) = (u, v, u^2 / 2)` over the unit square.
    fn trough() -> Surface {
        let rows = [[0.0, 0.0], [0.5, 0.0], [1.0, 0.5]]
            .iter()
            .map(|&[x, z]| vec![CPoint::new(x, 0.0, z, 1.0), CPoint::new(x, 1.0, z, 1.0)])
            .collect();
        let net = NlSurface::new(
            rows,
            2,
            1,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        Surface::from(BSplineSurface::from_nurb(net, false))
    }

    /// The edge `(t, 1/2, 3 z t (1 - t)^2)` stands `4 z / 9` over the plane's trim
    /// `(t, 1/2)` at `t = 1/3`, and less at both ends and the middle. The gap proved is
    /// that largest distance, not a sample's; past the tolerance it is not proved.
    #[test]
    fn a_trim_s_gap_is_its_largest_distance_and_is_not_proved_past_the_tolerance() {
        let k = Kernel::default();
        let tol = 1e-5;
        let ivl = Extent1d::from_min_max(0.0, 1.0);
        let plane = Surface::from(Plane::create_canonical(&Axis2Placement::IDENTITY).unwrap());
        let trim = Curve::from(Line::from_points(
            Point3::new(0.0, 0.5, 0.0),
            Point3::new(1.0, 0.5, 0.0),
            2,
        ));
        let edge = |peak: f64| {
            let z = 2.25 * peak;
            Curve::from(spline(
                &[
                    [0.0, 0.5, 0.0],
                    [1.0 / 3.0, 0.5, z],
                    [2.0 / 3.0, 0.5, 0.0],
                    [1.0, 0.5, 0.0],
                ],
                3,
            ))
        };
        let gap = proved_trim_gap(&k, &plane, &trim, &edge(0.9 * tol), ivl, tol)
            .unwrap()
            .unwrap();
        assert!((0.9 * tol..=tol).contains(&gap), "{gap}");
        let over = edge(1.1 * tol);
        for t in [0.0, 0.5, 1.0] {
            assert!(over.evaluate_point(&k, t).unwrap().z < tol);
        }
        assert_eq!(
            proved_trim_gap(&k, &plane, &trim, &over, ivl, tol).unwrap(),
            None
        );
    }

    /// A control point past a side of the domain is put on the side; the others stay.
    #[test]
    fn a_fitted_trim_is_held_in_the_domain_by_its_control_points() {
        let mut trim = spline(
            &[
                [0.0, 1.0, 0.0],
                [-1e-6, 0.7, 0.0],
                [0.2, 0.3, 0.0],
                [0.4, -1e-9, 0.0],
            ],
            2,
        );
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        held_in_domain(&mut trim, &domain).unwrap();
        let (points, _) = trim.control_polygon().unwrap();
        assert_eq!(
            points,
            vec![
                Point3::new(0.0, 1.0, 0.0),
                Point3::new(0.0, 0.7, 0.0),
                Point3::new(0.2, 0.3, 0.0),
                Point3::new(0.4, 0.0, 0.0),
            ]
        );
    }

    /// `S(u, v) = (v (2u - 1), v, v + u^2 v^2)` over the unit square: a fan that collapses to
    /// the origin along `v = 0`, a pole.
    fn fan() -> Surface {
        // the Bezier points of x = 2uv - v, y = v, z = v + u^2 v^2 at (i/2, j/2) blossoms
        let point = |i: usize, j: usize| {
            let (u, v) = (i as f64 / 2.0, j as f64 / 2.0);
            // u^2 blossoms to 0, 0, 1 and v^2 to 0, 0, 1 at i, j = 0, 1, 2
            let (uu, vv) = ([0.0, 0.0, 1.0][i], [0.0, 0.0, 1.0][j]);
            CPoint::new(2.0 * u * v - v, v, v + uu * vv, 1.0)
        };
        let rows = (0..3)
            .map(|i| (0..3).map(|j| point(i, j)).collect())
            .collect();
        let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let net = NlSurface::new(rows, 2, 2, knots.clone(), knots).unwrap();
        Surface::from(BSplineSurface::from_nurb(net, false))
    }

    /// SolidCraft #28481: an edge that runs into the fan's pole along its iso line
    /// `u = 0.6`, `S(0.6, 1 - t)`. Its trim is that line to its end: the end's foot, the pole,
    /// takes the `u` the trim arrives with, not one the solve drifts to along the pole, and
    /// the trim runs along no part of the pole.
    #[test]
    fn an_edge_into_a_pole_lifts_to_a_trim_that_arrives_on_its_own_line() {
        let k = Kernel::default();
        let tol = 1e-6;
        // (0.2 v, v, v + 0.36 v^2) at v = 1 - t, a quadratic: its Bezier points
        let edge = Curve::from(spline(
            &[[0.2, 1.0, 1.36], [0.1, 0.5, 0.5], [0.0, 0.0, 0.0]],
            3,
        ));
        let trim = lifted_trim(&k, &fan(), &edge, tol).unwrap().unwrap();
        let CurveKind::BSpline(fitted) = trim.kind() else {
            panic!("a fitted trim is a B-spline");
        };
        let (points, _) = fitted.control_polygon().unwrap();
        for p in &points {
            assert!((p.x - 0.6).abs() < 1e-9, "{points:?}");
        }
        let end = trim.evaluate_point(&k, 1.0).unwrap();
        assert!(end.y.abs() < 1e-9, "{end:?}");
    }

    /// The curve `S(t, 0.2 + 0.6 t)` runs across the trough from one side of it to the
    /// other, off every iso line. Its trim is `(t, 0.2 + 0.6 t)`, and is proved on it; the
    /// same curve stood 1e-3 over the trough has no trim within 1e-6.
    #[test]
    fn a_curve_across_a_surface_lifts_to_a_trim_proved_on_it() {
        let k = Kernel::default();
        let tol = 1e-6;
        let surface = trough();
        let across = |lift: f64| {
            Curve::from(spline(
                &[[0.0, 0.2, lift], [0.5, 0.5, lift], [1.0, 0.8, 0.5 + lift]],
                3,
            ))
        };
        let edge = across(0.0);
        let trim = lifted_trim(&k, &surface, &edge, tol).unwrap().unwrap();
        for t in [0.0, 0.25, 0.5, 1.0] {
            let uv = trim.evaluate_point(&k, t).unwrap();
            assert!((uv.x - t).abs() < 1e-9 && (uv.y - (0.2 + 0.6 * t)).abs() < 1e-9);
        }
        let ivl = Extent1d::from_min_max(0.0, 1.0);
        let gap = proved_trim_gap(&k, &surface, &trim, &edge, ivl, tol).unwrap();
        assert!(gap.is_some_and(|g| g <= tol), "{gap:?}");
        assert!(lifted_trim(&k, &surface, &across(1e-3), tol)
            .unwrap()
            .is_none());
    }

    /// Two edges that run along a straight trim at another pace, `w(t) = 0.7 t + 0.3 t^2` of
    /// the way at `t` (0.075 off the line's pace at the middle): across the trough,
    /// `S(w, 1/2) = (w, 1/2, w^2 / 2)`, and along the fan's side `u = 0` into its pole,
    /// `S(0, 1 - w) = (w - 1, 1 - w, 1 - w)`. The line lies on each edge and is not its trim
    /// at the edge's parameters. The paced trim is `w` along the line at every `t`, on the line
    /// (on the fan's side exactly, to the pole) and with the line's ends. An edge 1e-3 beside
    /// the line has none within 1e-6.
    #[test]
    fn a_line_run_at_another_pace_than_its_edge_is_paced_to_it_and_stays_where_it_is() {
        let k = Kernel::default();
        let tol = 1e-6;
        let ivl = Extent1d::from_min_max(0.0, 1.0);
        let pace = |t: f64| 0.7 * t + 0.3 * t * t;
        let line = |p: [f64; 2], q: [f64; 2]| {
            Curve::from(Line::from_points(
                Point3::new(p[0], p[1], 0.0),
                Point3::new(q[0], q[1], 0.0),
                2,
            ))
        };
        // w's Bezier points are 0, 0.35, 1; at degree 4 they are 0, 0.175, 0.4, 0.675, 1, and
        // those of w^2 / 2 = 0.245 t^2 + 0.21 t^3 + 0.045 t^4 are 0, 0, 0.245 / 6,
        // 0.245 / 2 + 0.21 / 4 and 1/2
        let across = |beside: f64| {
            let y = 0.5 + beside;
            Curve::from(spline(
                &[
                    [0.0, y, 0.0],
                    [0.175, y, 0.0],
                    [0.4, y, 0.245 / 6.0],
                    [0.675, y, 0.175],
                    [1.0, y, 0.5],
                ],
                3,
            ))
        };
        let into_pole = Curve::from(spline(
            &[[-1.0, 1.0, 1.0], [-0.65, 0.65, 0.65], [0.0, 0.0, 0.0]],
            3,
        ));
        let on_trough = line([0.0, 0.5], [1.0, 0.5]);
        for (surface, line, edge) in [
            (trough(), on_trough.clone(), across(0.0)),
            (fan(), line([0.0, 1.0], [0.0, 0.0]), into_pole),
        ] {
            assert_eq!(
                proved_trim_gap(&k, &surface, &line, &edge, ivl, tol).unwrap(),
                None
            );
            let trim = paced_trim(&k, &surface, &line, &edge, tol)
                .unwrap()
                .unwrap();
            for i in 0..=32 {
                let t = f64::from(i) / 32.0;
                let uv = trim.evaluate_point(&k, t).unwrap();
                let own = line.evaluate_point(&k, pace(t)).unwrap();
                assert!(uv.distance(own) < tol, "{t}: {uv:?}, not {own:?}");
            }
            for t in [0.0, 1.0] {
                assert_eq!(
                    trim.evaluate_point(&k, t).unwrap(),
                    line.evaluate_point(&k, t).unwrap()
                );
            }
            let gap = proved_trim_gap(&k, &surface, &trim, &edge, ivl, tol).unwrap();
            assert!(gap.is_some_and(|g| g <= tol), "{gap:?}");
        }
        assert!(paced_trim(&k, &trough(), &on_trough, &across(1e-3), tol)
            .unwrap()
            .is_none());
    }
}
