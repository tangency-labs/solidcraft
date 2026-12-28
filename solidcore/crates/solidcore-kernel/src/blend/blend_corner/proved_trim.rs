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
use crate::nurbs::crv_fit::p1::ParamMethod;
use crate::surface::surface::exact_pieces::certified_lift;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::{Surface, SurfaceKind};

const OP: &str = "blend::blend_corner::proved_trim::lifted_trim";

/// The most intervals a lifted trim is cut into.
const MOST: usize = 256;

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
/// The curve is one smooth cubic first. Where the edge or the round has a knot that is not
/// smooth ([`joints`]), the feet turn there faster than such a cubic does, and its distance
/// from them only falls with the square of the step: two rounds that share an arc, one with
/// the arc in one rational span and the other in two, stood 0.002 mm apart at [`MOST`]
/// intervals on a round of 3 m, and were not proved (#41438). The trim is then made of a cubic
/// for each stretch between those knots, whose distance falls with the fourth power.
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
    let (t0, t1) = (ivl.min(), ivl.max());
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let from = curve.evaluate_point(k, t0)?;
    let dropped = surface.drop_point::<NoObject>(k, from, &domain, &DropPointOptions::default())?;
    if !dropped.success || dropped.gap > tol {
        return Ok(None);
    }
    let start = dropped.result_uv;
    if let Some(uv) = trim_through_feet(k, surface, curve, &domain, start, &[t0, t1], tol)? {
        return Ok(Some(uv));
    }
    let mut ends = joints(k, surface, curve, start)?;
    if ends.is_empty() {
        return Ok(None);
    }
    ends.insert(0, t0);
    ends.push(t1);
    trim_through_feet(k, surface, curve, &domain, start, &ends, tol)
}

/// [`lifted_trim`]'s curve: a cubic through the feet of the edge's points for each stretch
/// between the parameters `ends` (increasing, the edge's own two among them), joined end to
/// end, each stretch cut into 8 steps and twice as many until the trim is proved.
fn trim_through_feet(
    k: &Kernel,
    surface: &Surface,
    curve: &Curve,
    domain: &Extent2d,
    start: Point2,
    ends: &[f64],
    tol: f64,
) -> Result<Option<Curve>> {
    let ivl = curve.natural_interval();
    let stretches = ends.len().saturating_sub(1);
    let mut count: usize = 8;
    while count.saturating_mul(stretches) <= MOST {
        k.check_cancelled(OP)?;
        let mut params = Vec::new();
        let mut feet = Vec::new();
        let mut guess = start;
        for (index, pair) in ends.windows(2).enumerate() {
            let &[a, b] = pair else { continue };
            // (a stretch starts at the foot the one before it ended at)
            for ii in usize::from(index > 0)..=count {
                let t = if ii == count {
                    b
                } else {
                    a + (b - a) * (ii as f64 / count as f64)
                };
                let Some(foot) = foot_on_surface(k, surface, curve.evaluate_point(k, t)?, guess)?
                else {
                    return Ok(None);
                };
                guess = foot;
                params.push(t);
                feet.push(Point3::new(foot.x, foot.y, 0.0));
            }
        }
        // a foot at an end of the edge on a pole of the round takes the free parameter the
        // trim arrives at it with
        let last = feet.len().saturating_sub(1);
        for (end, near, next) in [
            (0, 1, 2),
            (last, last.saturating_sub(1), last.saturating_sub(2)),
        ] {
            on_pole_as_arrived(k, surface, domain, &mut feet, [end, near, next], tol)?;
        }
        let mut cubics = Vec::new();
        for index in 0..stretches {
            let through = index * count..=(index + 1) * count;
            let (Some(points), Some(at)) = (feet.get(through.clone()), params.get(through)) else {
                return Ok(None);
            };
            cubics.push(BSplineCurve::create_interpolating_curve_with_params(
                ParamMethod::ChordLength,
                2,
                3,
                points,
                &[],
                None,
                false,
                Some(at),
            )?);
        }
        let mut fitted = if cubics.len() > 1 {
            BSplineCurve::create_by_joining(&mut cubics, None)?
        } else {
            let Some(only) = cubics.pop() else {
                return Ok(None);
            };
            only
        };
        held_in_domain(&mut fitted, domain)?;
        let uv = Curve::from(fitted);
        if proved_trim_gap(k, surface, &uv, curve, ivl, tol)?.is_some() {
            return Ok(Some(uv));
        }
        count *= 2;
    }
    Ok(None)
}

/// The parameters strictly inside the edge `curve`, in order, where its feet on `surface` are
/// not smooth: the curve's own knots where it is not twice differentiable, and the parameters
/// at which the feet cross such a knot of the surface. A crossing is looked for between
/// neighbouring feet of 8 even steps from the foot `start`, and halved down to the
/// parameters' rounding: its error moves the trim by about its square.
fn joints(k: &Kernel, surface: &Surface, curve: &Curve, start: Point2) -> Result<Vec<f64>> {
    // the inner knots a curve of `degree` is less than twice differentiable at
    let turning = |(knots, multiplicities): (Vec<f64>, Vec<usize>), degree: usize| -> Vec<f64> {
        let inner = knots.len().saturating_sub(1);
        knots
            .into_iter()
            .zip(multiplicities)
            .enumerate()
            .filter(|&(i, (_, times))| i > 0 && i < inner && times + 1 >= degree)
            .map(|(_, (knot, _))| knot)
            .collect()
    };
    let ivl = curve.natural_interval();
    let (t0, t1) = (ivl.min(), ivl.max());
    // (a kind of curve or surface that gives no knots has none to part the trim at)
    let mut found = match (curve.knots(k, None), curve.degree()) {
        (Ok(knots), Ok(degree)) => turning(knots, degree),
        _ => Vec::new(),
    };
    let foot = |t: f64, guess: Point2| -> Result<Option<Point2>> {
        foot_on_surface(k, surface, curve.evaluate_point(k, t)?, guess)
    };
    for param in [SurfParamType::U, SurfParamType::V] {
        let along = |p: Point2| {
            if param == SurfParamType::U {
                p.x
            } else {
                p.y
            }
        };
        let knots = match (
            surface.knots_with_nurb(k, param, None),
            surface.degree_with_nurb(k, param),
        ) {
            (Ok(knots), Ok(degree)) => turning(knots, degree),
            _ => Vec::new(),
        };
        if knots.is_empty() {
            continue;
        }
        let mut before = (t0, start);
        for ii in 1..=8_u32 {
            let t = t0 + (t1 - t0) * (f64::from(ii) / 8.0);
            let Some(here) = foot(t, before.1)? else {
                break;
            };
            for &knot in &knots {
                let past = |p: Point2| along(p) > knot;
                if past(before.1) == past(here) {
                    continue;
                }
                let (mut lo, mut hi) = (before, (t, here));
                loop {
                    let mid = 0.5 * (lo.0 + hi.0);
                    if hi.0 - lo.0 <= 1e-12 * (t1 - t0) || mid <= lo.0 || mid >= hi.0 {
                        break;
                    }
                    let Some(at) = foot(mid, lo.1)? else {
                        break;
                    };
                    if past(at) == past(lo.1) {
                        lo = (mid, at);
                    } else {
                        hi = (mid, at);
                    }
                }
                found.push(0.5 * (lo.0 + hi.0));
            }
            before = (t, here);
        }
    }
    // (one joint where the edge's knot and the surface's are met together, none at an end)
    let near = 1e-9 * (t1 - t0);
    found.retain(|&t| t - t0 > near && t1 - t > near);
    found.sort_by(f64::total_cmp);
    found.dedup_by(|a, b| *a - *b <= near);
    Ok(found)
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
    use crate::math::det;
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

    /// An arc from angle 0 about the z axis, of radius `r` and `spans` rational quadratic
    /// spans of `span` radians each, their knots evenly spaced over [0, 1]: its control
    /// points in the plane, with their weights.
    fn arc_net(r: f64, spans: usize, span: f64) -> (Vec<[f64; 3]>, Vec<f64>) {
        let w = det::cos(span / 2.0);
        let points = (0..=2 * spans)
            .map(|i| {
                let angle = span / 2.0 * i as f64;
                let (r, w) = if i % 2 == 0 { (r, 1.0) } else { (r / w, w) };
                [r * det::cos(angle), r * det::sin(angle), w]
            })
            .collect();
        let mut knots = vec![0.0; 3];
        for i in 1..spans {
            knots.extend([i as f64 / spans as f64; 2]);
        }
        knots.extend([1.0; 3]);
        (points, knots)
    }

    /// The angle an arc of [`arc_net`] stands at, at `t`: with `s` the place in its span,
    /// the span's point is `z^2 / |z|^2` for `z = (1 - s) + s e^(i span / 2)`.
    fn arc_angle(spans: usize, span: f64, t: f64) -> f64 {
        let whole = (t * spans as f64).floor().min(spans as f64 - 1.0);
        let s = t * spans as f64 - whole;
        let (sin, cos) = det::sin_cos(span / 2.0);
        whole * span + 2.0 * det::atan2(s * sin, 1.0 - s + s * cos)
    }

    /// The parameter an arc of [`arc_net`] stands at `angle` at: [`arc_angle`]'s inverse.
    fn arc_parameter(spans: usize, span: f64, angle: f64) -> f64 {
        let whole = (angle / span).floor().min(spans as f64 - 1.0);
        let tan = det::tan((angle - whole * span) / 2.0);
        let (sin, cos) = det::sin_cos(span / 2.0);
        (whole + tan / (sin + tan * (1.0 - cos))) / spans as f64
    }

    /// #41438: two rounds share an arc, in one rational span on one and in two on the other
    /// (a round kept as its definition beside one built exactly). The two stand at the same
    /// points at the ends and the middle, and elsewhere at one parameter they are up to 0.03 of
    /// the radius apart. The trim is proved within the tolerance at every size, and is the
    /// parameter at which the round stands at the edge's angle. The feet turn at the round's
    /// joint or the edge's own; one cubic through them all is 0.002 mm off at 3 m and more.
    #[test]
    fn an_arc_lifts_onto_a_round_that_has_it_in_other_spans_at_every_size() {
        let k = Kernel::default();
        let tol = 4e-5;
        let ivl = Extent1d::from_min_max(0.0, 1.0);
        let sixth = std::f64::consts::FRAC_PI_3;
        for r in [3.0, 3000.0, 15_000.0] {
            // the edge's spans and their angle, and the round's
            for (edge_spans, edge_span, spans, span) in [
                (1, 2.0 * sixth, 2, sixth),
                (2, sixth, 1, 2.0 * sixth),
                // the round's joint is met off the edge's middle
                (1, 2.0 * sixth, 2, 1.25 * sixth),
            ] {
                let (points, knots) = arc_net(r, edge_spans, edge_span);
                let pw = points
                    .iter()
                    .map(|&[x, y, w]| CPoint::new(x * w, y * w, 6.0 * r * w, w))
                    .collect();
                let edge = Curve::from(BSplineCurve::from_nurb(
                    NlCurve::new(pw, 2, knots).unwrap(),
                    3,
                    false,
                ));
                let (points, knots) = arc_net(r, spans, span);
                // the upright cylinder from the edge's height up, by its length
                let rows = [6.0 * r, 7.0 * r]
                    .iter()
                    .map(|&z| {
                        points
                            .iter()
                            .map(|&[x, y, w]| CPoint::new(x * w, y * w, z * w, w))
                            .collect()
                    })
                    .collect();
                let net = NlSurface::new(rows, 1, 2, vec![0.0, 0.0, r, r], knots).unwrap();
                let round = Surface::from(BSplineSurface::from_nurb(net, false));
                let what = format!("r {r}, {edge_spans} span(s) on {spans} of {span}");
                let trim = lifted_trim(&k, &round, &edge, tol)
                    .unwrap()
                    .unwrap_or_else(|| panic!("no trim: {what}"));
                let gap = proved_trim_gap(&k, &round, &trim, &edge, ivl, tol).unwrap();
                assert!(gap.is_some_and(|g| g <= tol), "{gap:?}: {what}");
                for i in 0..=64 {
                    let t = f64::from(i) / 64.0;
                    let uv = trim.evaluate_point(&k, t).unwrap();
                    let v = arc_parameter(spans, span, arc_angle(edge_spans, edge_span, t));
                    // (the round turns by at least a radian over its parameter)
                    assert!(
                        uv.x.abs() <= tol && (uv.y - v).abs() * r <= tol,
                        "{uv:?} for v {v} at {t}: {what}"
                    );
                }
            }
        }
    }
}
