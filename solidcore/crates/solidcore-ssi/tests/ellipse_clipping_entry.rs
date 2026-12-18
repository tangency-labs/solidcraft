//! Public SSI regression for a finite rectangle clipping a sphere's equator.
//! The topology oracle is the analytic sphere/plane intersection, not an exact
//! identity claim for the rounded sphere NURB, output spline, or its UV lifts.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use solidcore::curve::curve::{Curve, CurveKind};
use solidcore::geom::extent2d::Extent2d;
use solidcore::geom::vector2d::{Point2, Vec2};
use solidcore::geom::vector3d::Vec3;
use solidcore::nurbs::b_spline_curve::p1::{BSplineCurveForm, CanonicalData, KnotType};
use solidcore::nurbs::b_spline_curve::BSplineCurve;
use solidcore::surface::plane::Plane;
use solidcore::surface::sphere::{Sphere, SphereOptions};
use solidcore::surface::surface::p2::TsectCurveType;
use solidcore::surface::surface::Surface;
use solidcore::Kernel;
use solidcore_ssi::global_surface_intersect;

// Geometric reconstruction tolerance only; much larger than the tiny x-depth,
// and deliberately not used for topology or for the forbidden gap gate.
const GEOMETRIC_TOL: f64 = 2e-9;

fn fixtures(k: &Kernel) -> (Surface, Surface, Extent2d, Extent2d) {
    let sphere_domain = Extent2d::from_bounds(0.0, -90.0, 360.0, 90.0);
    let mut sphere = Sphere::new(
        k,
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
        sphere_domain.clone(),
        1.0,
        SphereOptions::default(),
    )
    .unwrap();
    sphere.make_nurb(k).unwrap();
    // Requested finite trims are interior to this natural patch by > 5 world
    // units, so endpoint snapping cannot turn an intended trim into no trim.
    let mut plane = Plane::new(
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
        Vec2::new(1.0, 1.0),
        &Extent2d::from_bounds(-8.0, -8.0, 8.0, 8.0),
    );
    plane.make_nurb().unwrap();
    {
        let sphere = Surface::from(sphere);
        let native = sphere.natural_uv_domain_if_built();
        (Surface::from(plane), sphere, sphere_domain, native)
    }
}

fn unit_parameter(k: &Kernel, c: &Curve, unit: f64) -> Vec3 {
    let iv = c.natural_interval();
    c.evaluate_point(k, iv.min() + unit * (iv.max() - iv.min()))
        .unwrap()
}

#[derive(Clone, Copy, Debug)]
enum Case {
    MajorWithGap,
    TinyRetained,
    HalfCircleControl,
}

// If all active controls for a span lie in any of these three halfplanes,
// their nonnegative partition-of-unity blend cannot enter x > 1/2 with
// |y| < gate. This checks continuous spans, not just emitted vertices. In
// particular the chord between the two genuine gap endpoints has x=x_cut
// but crosses y=0 and fails. We use untouched control points, avoiding any
// rounding from decomposing or resampling the public B-spline.
fn active_hulls_exclude_gate(curve: &Curve, gate: f64) -> bool {
    let CurveKind::BSpline(spline) = curve.kind() else {
        return false;
    };
    let Some(net) = spline.gw_nurb() else {
        return false;
    };
    // SSI's fits are polynomial. Positive homogeneous weights also support
    // the independent analytic circular-arc oracle below.
    let weight = |w: f64| if net.is_rational() { w } else { 1.0 };
    let (d, knots, ctrl) = (net.degree(), net.knots(), net.cpts());
    if d == 0 || d >= ctrl.len() || knots.len() != ctrl.len() + d + 1 {
        return false;
    }
    let mut spans = 0;
    for i in d..ctrl.len() {
        if !(knots[i].is_finite() && knots[i + 1].is_finite() && knots[i] <= knots[i + 1]) {
            return false;
        }
        if knots[i] == knots[i + 1] {
            continue;
        }
        let active = &ctrl[i - d..=i];
        // Use strict signs of the homogeneous linear forms; one correctly
        // rounded FMA can turn a tiny result into zero (refusal), never reverse
        // its sign. Positive weights preserve the halfplanes upon projection.
        if !active.iter().all(|p| {
            p.x.is_finite() && p.y.is_finite() && weight(p.w).is_finite() && weight(p.w) > 0.0
        }) || !(active
            .iter()
            .all(|p| (-0.5_f64).mul_add(weight(p.w), p.x) < 0.0)
            || active
                .iter()
                .all(|p| (-gate).mul_add(weight(p.w), p.y) > 0.0)
            || active.iter().all(|p| gate.mul_add(weight(p.w), p.y) < 0.0))
        {
            return false;
        }
        spans += 1;
    }
    spans > 0
}

fn check_case(case: Case) {
    let k = Kernel::default();
    let (plane, sphere, constructor_domain, sphere_domain) = fixtures(&k);
    eprintln!("case={case:?} sphere analytic constructor={constructor_domain:?}, built native NURB={sphere_domain:?}");
    // equator x^2+y^2=1; cut >0 gives the two endpoints
    // (cut, +/-sqrt((1-cut)*(1+cut)), 0). Use cancellation-free height.
    let cut = match case {
        Case::MajorWithGap => 1.0 - 2.0_f64.powi(-40),
        Case::TinyRetained => 1.0 - 2.0_f64.powi(-50),
        Case::HalfCircleControl => 0.0,
    };
    let edge_y = ((1.0 - cut) * (1.0 + cut)).sqrt();
    let plane_domain = match case {
        Case::TinyRetained => Extent2d::from_bounds(cut, -2.0, 2.0, 2.0),
        _ => Extent2d::from_bounds(-2.0, -2.0, cut, 2.0),
    };
    let mut uv_ok = true;
    for flipped in [false, true] {
        let mut logged_uv_failure = [false; 2];
        let (a, ad, b, bd) = if flipped {
            (&sphere, &sphere_domain, &plane, &plane_domain)
        } else {
            (&plane, &plane_domain, &sphere, &sphere_domain)
        };
        let output =
            global_surface_intersect(&k, a, ad, b, bd, Some(1e-10), None).unwrap_or_else(|e| {
                panic!("public sphere/plane SSI failed (flipped={flipped}): {e:?}")
            });
        let x = output.curves;
        assert!(
            !x.curves_3d.is_empty(),
            "lost a nonempty analytic arc (flipped={flipped})"
        );
        assert_eq!(x.curves_3d.len(), x.curve_types.len());
        assert_eq!(x.curves_3d.len(), x.surface1_uv_curves.len());
        assert_eq!(x.curves_3d.len(), x.surface2_uv_curves.len());
        let mut low = f64::INFINITY;
        let mut high = f64::NEG_INFINITY;
        let mut hit_far_side = false;
        let mut found_gap_lower = false;
        let mut found_gap_upper = false;
        for (i, c) in x.curves_3d.iter().enumerate() {
            assert_eq!(x.curve_types[i], TsectCurveType::Crossing);
            let uv_a = x.surface1_uv_curves[i].as_ref().expect("first UV curve");
            let uv_b = x.surface2_uv_curves[i].as_ref().expect("second UV curve");
            for j in 0..=64 {
                let s = f64::from(j) / 64.0;
                let p = unit_parameter(&k, c, s);
                assert!(p.z.abs() < GEOMETRIC_TOL);
                assert!(((p.x * p.x + p.y * p.y).sqrt() - 1.0).abs() < GEOMETRIC_TOL);
                for (side, (uv, surface, domain)) in
                    [(uv_a, a, ad), (uv_b, b, bd)].into_iter().enumerate()
                {
                    let q = unit_parameter(&k, uv, s);
                    let role = if (side == 0) == flipped {
                        "sphere"
                    } else {
                        "plane"
                    };
                    let lifted = surface.evaluate_point(&k, Point2::new(q.x, q.y))
                        .unwrap_or_else(|err| panic!("raw UV evaluation failed: case={case:?} flipped={flipped} operand={side}/{role} curve={i} sample={j} uv={q:?} xyz={p:?} fit_deviation={:?} bounds={domain:?}: {err:?}", x.deviations.get(i)));
                    let raw_error = (lifted - p).length();
                    if !(raw_error < GEOMETRIC_TOL) {
                        uv_ok = false;
                        if !logged_uv_failure[side] {
                            logged_uv_failure[side] = true;
                            let (lo, hi) = (domain.min(), domain.max());
                            let overshoot = [
                                (lo.x - q.x).max(0.0),
                                (q.x - hi.x).max(0.0),
                                (lo.y - q.y).max(0.0),
                                (q.y - hi.y).max(0.0),
                            ];
                            let clamped_uv =
                                Point2::new(q.x.clamp(lo.x, hi.x), q.y.clamp(lo.y, hi.y));
                            // Diagnostic only: the acceptance inequality always uses raw UV.
                            let clamped = surface.evaluate_point(&k, clamped_uv);
                            let clamped_error = clamped.as_ref().ok().map(|v| (*v - p).length());
                            eprintln!("UV/XYZ mismatch: case={case:?} flipped={flipped} operand={side}/{role} curve={i} sample={j} t={s} uv={q:?} xyz={p:?} evaluated_xyz={lifted:?} raw_error={raw_error:e} fit_deviation={:?} bounds={domain:?} overshoot=[u_below,u_above,v_below,v_above]={overshoot:?} clamped_uv={clamped_uv:?} clamped_xyz={clamped:?} clamped_error={clamped_error:?}", x.deviations.get(i));
                        }
                    }
                }
                low = low.min(p.y);
                high = high.max(p.y);
                hit_far_side |= p.x < -0.95;
            }
            for s in [0.0, 1.0] {
                let p = unit_parameter(&k, c, s);
                // A fitter can split a single analytic arc at the sphere UV
                // seam, so use the presence of both physical end witnesses.
                found_gap_lower |=
                    (p.x - cut).abs() < GEOMETRIC_TOL && (p.y + edge_y).abs() < 0.35 * edge_y;
                found_gap_upper |=
                    (p.x - cut).abs() < GEOMETRIC_TOL && (p.y - edge_y).abs() < 0.35 * edge_y;
            }
            if !matches!(case, Case::TinyRetained) {
                assert!(
                    active_hulls_exclude_gate(c, 0.5 * edge_y),
                    "active hulls cannot exclude the forbidden positive-x gate (flipped={flipped})"
                );
            }
        }
        assert!(
            found_gap_lower && found_gap_upper,
            "missing physical clip endpoints (flipped={flipped}, y_edge={edge_y:e})"
        );
        if matches!(case, Case::TinyRetained) {
            assert!(
                low >= -1.35 * edge_y && low <= -0.65 * edge_y
                    && high >= 0.65 * edge_y && high <= 1.35 * edge_y,
                "tiny retained span is wrong (flipped={flipped}, low={low:e}, high={high:e}, expected ±{edge_y:e})");
            assert!(!hit_far_side);
        } else {
            assert!(hit_far_side, "retained major arc must reach its far side");
        }
    }
    assert!(
        uv_ok,
        "reported raw UV does not agree with XYZ; see operand/trim diagnostics"
    );
}

#[test]
fn public_ellipse_half_circle_control() {
    check_case(Case::HalfCircleControl);
}

#[test]
fn public_ellipse_preserves_tiny_retained_arc() {
    check_case(Case::TinyRetained);
}

#[test]
fn public_ellipse_does_not_bridge_tiny_excluded_gap() {
    check_case(Case::MajorWithGap);
}

fn bezier(points: &[Vec3], weights: Option<&[f64]>) -> Curve {
    Curve::from(
        BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: points.len() - 1,
            control_points: points,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &[points.len(); 2],
            knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights,
            trim: None,
        })
        .expect("independent gate test curve"),
    )
}

#[test]
fn public_ellipse_gap_oracle_accepts_open_circle_and_rejects_bridge_chord() {
    let cut = 1.0 - 2.0_f64.powi(-40);
    let end_y = ((1.0 - cut) * (1.0 + cut)).sqrt();
    let start = end_y.atan2(cut);
    let finish = std::f64::consts::TAU - start;
    let angle = |i| start + f64::from(i) * (finish - start) / 8.0;
    // Each rational quadratic is from the circle's analytic arc formula:
    // endpoints on the unit circle and midpoint tangent intersection at
    // sec(half_sweep), with weights (1, cos(half_sweep), 1).
    for i in 0..8 {
        let (a, b) = (angle(i), angle(i + 1));
        let m = 0.5 * (a + b);
        let w = (0.5 * (b - a)).cos();
        let section = bezier(
            &[
                Vec3::new(a.cos(), a.sin(), 0.0),
                Vec3::new(m.cos() / w, m.sin() / w, 0.0),
                Vec3::new(b.cos(), b.sin(), 0.0),
            ],
            Some(&[1.0, w, 1.0]),
        );
        assert!(active_hulls_exclude_gate(&section, 0.5 * end_y));
    }
    let bridge = bezier(
        &[Vec3::new(cut, -end_y, 0.0), Vec3::new(cut, end_y, 0.0)],
        None,
    );
    assert!(!active_hulls_exclude_gate(&bridge, 0.5 * end_y));
    let p = unit_parameter(&Kernel::default(), &bridge, 0.5);
    assert!(
        p.x > 0.5 && p.y.abs() < 0.5 * end_y,
        "bridge has an independent interior violation"
    );
}
