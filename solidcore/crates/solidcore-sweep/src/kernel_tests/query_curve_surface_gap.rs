//! The tests of `query::curve_surface_gap` that build sweeps: they run above it, in `solidcore-sweep`.

use crate::curve::curve::Curve;
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::Point3;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::crv_basic::Curve as NurbCurve;
use crate::nurbs::math::CPoint;
use crate::query::curve_surface_gap::curve_face_gap_bound_within_counted;
use crate::query::curve_surface_gap::structured_trim_image_gap_bound;
use crate::query::curve_surface_gap::trim_image_gap_bound_within;
use crate::surface::surface::Surface;

/// tangency-labs/solidcraft#23213: the walls of a capped extrusion of a 6 x 4 section whose
/// two short sides are arcs (planes and partial cylinders, as SolidCraft runs it with every
/// fix on). Every edge of every wall and cap is bounded against each of its faces without
/// the bisection: an arc or a ruling on a cylinder in closed form
/// ([`cone_residual::cone_curve_gap_bound`]), a line on a plane's border in the one piece
/// between its ends ([`ruled_line_gap_bound`]), an arc in a cap by the plane bound. Before,
/// the bisection cut the cap arcs on the cylinders into 192 pieces and the plane walls' side
/// lines into their 32 first pieces, once for each join the stitch's covers proved.
#[test]
fn an_extrusion_with_arcs_bounds_its_edges_without_bisecting_them() {
    use crate::curve::arc::ArcDefinition;
    use crate::curve::curve::p2::CurveKind;
    use crate::curve::ellipse::Ellipse;
    use crate::math::Vec3;
    let mut k = Kernel {
        fixes: crate::kernel::UpstreamFixes::all(),
        ..Kernel::default()
    };
    let (w, h) = (3.0_f64, 2.0_f64);
    let r = (w * w + h * h).sqrt();
    let half = det::atan(h / w);
    let pi = core::f64::consts::PI;
    let line = |a: (f64, f64), b: (f64, f64)| {
        Curve::from(
            crate::primitive::api_curves::create_line_segment(
                Point3::new(a.0, a.1, 0.0),
                Point3::new(b.0, b.1, 0.0),
            )
            .unwrap(),
        )
    };
    let arc = |k: &Kernel, start: f64, end: f64| {
        let d = ArcDefinition {
            centre: Point3::ZERO,
            axis: Vec3::Z,
            reference: Vec3::X,
            radius: r,
            start,
            end,
        };
        Curve::from(Ellipse::arc(k, &d).unwrap())
    };
    let profile = [
        line((-w, -h), (w, -h)),
        arc(&k, -half, half),
        line((w, h), (-w, h)),
        arc(&k, pi - half, pi + half),
    ];
    let refs: Vec<Option<&Curve>> = profile.iter().map(Some).collect();
    let b =
        crate::sweep::api_brep::create_linear_sweep(&mut k, &refs, Vec3::Z, 46.0, true).unwrap();
    let mut checked = (0, 0);
    for e in crate::query::api_queries::get_edges(&b).unwrap() {
        let rec = b.edge(e).unwrap();
        let curve = match rec.curve.as_ref().map(Curve::kind) {
            Some(CurveKind::Line(l)) => l.base_with_nurb().unwrap().into_owned(),
            Some(CurveKind::Ellipse(el)) => el.base().clone_exact(),
            Some(CurveKind::BSpline(bs)) => bs.clone_exact(),
            _ => continue,
        };
        let range = [rec.interval.min(), rec.interval.max()];
        for f in crate::topology::edge::faces(&b, e, None).unwrap() {
            let on_cylinder = matches!(
                b.face(f).unwrap().surface.as_ref().unwrap().kind(),
                crate::surface::surface::SurfaceKind::Cone(_)
            );
            let within = [1e-5, f64::INFINITY];
            let (g, pieces) =
                curve_face_gap_bound_within_counted(&k, &b, f, &curve, range, 1e-8, within)
                    .unwrap();
            assert!(
                g.is_some_and(|g| (0.0..=1e-9).contains(&g)),
                "{e:?} on {f:?}: {g:?}"
            );
            assert!(pieces <= 1, "{e:?} on {f:?}: {pieces} pieces");
            if on_cylinder {
                checked.0 += 1;
            } else {
                checked.1 += 1;
            }
        }
    }
    // two cylinder walls and two plane walls of four edges each, two caps of four
    assert_eq!(checked, (8, 16), "edge-face pairs on cylinders and planes");
}

/// #20373: a round profile swept along a straight path (`sweep_along_segments`: the wall
/// copied from a linear sweep, planar caps built from the circles, then
/// `stitch_and_orient`, as SolidCraft's straight members are built) has every trim of its
/// circle edges, on the caps and on the wall as the stitch and orientation leave it,
/// answered by the structured bound far below `1e-5`: the bisection that cut each of them
/// into about 1000 pieces is not reached.
#[test]
fn an_extruded_round_profiles_circle_trims_are_answered_at_once() {
    use crate::curve::arc::ArcDefinition;
    use crate::curve::ellipse::Ellipse;
    use crate::curve::path::{PathTolerances, Segment};
    use crate::math::Vec3;
    use crate::surface::surface::SurfaceKind;
    use crate::sweep::segments::sweep_along_segments;
    let mut k = Kernel::default();
    let d = ArcDefinition {
        centre: Point3::ZERO,
        axis: Vec3::X,
        reference: Vec3::Y,
        radius: 12.5,
        start: 0.0,
        end: std::f64::consts::TAU,
    };
    let profile = vec![Curve::from(Ellipse::arc(&k, &d).unwrap())];
    let path = [Segment::Line {
        start: Point3::ZERO,
        end: Point3::new(50.0, 0.0, 0.0),
    }];
    let tol = PathTolerances {
        gap: 1e-9,
        turn: 1e-12,
        length: 1e-12,
        closed: 1e-6,
    };
    let (b, _) = sweep_along_segments(&mut k, &profile, &path, true, &tol).unwrap();
    let (mut planes, mut sides) = (0, 0);
    for e in crate::query::api_queries::get_edges(&b).unwrap() {
        let rec = b.edge(e).unwrap();
        let Some(curve) = rec.curve.as_ref() else {
            continue;
        };
        if matches!(curve.kind(), crate::curve::curve::CurveKind::Line(_)) {
            continue;
        }
        for &eu in &rec.edgeuses {
            let Some(trim) = b.edgeuse(eu).unwrap().uv_trim_curve.as_ref() else {
                continue;
            };
            let f = crate::topology::edgeuse::p1::face(&b, eu).unwrap().unwrap();
            let mut s = b
                .face(f)
                .unwrap()
                .surface
                .as_ref()
                .unwrap()
                .clone_for_evaluation()
                .unwrap();
            let _ = s.set_owner(None);
            let range = [rec.interval.min(), rec.interval.max()];
            let g = structured_trim_image_gap_bound(&k, &s, curve, trim, range)
                .unwrap()
                .unwrap_or_else(|| {
                    panic!("edge {} trim on {:?} not structured", e.index(), s.kind())
                });
            assert!(g <= trim_cap(&s), "{g:e}");
            match s.kind() {
                SurfaceKind::Plane(_) => planes += 1,
                _ => sides += 1,
            }
        }
    }
    // Both wall trims, and the cap trims there are (the stitch leaves the cap built at
    // the path's start without UV trims: a trimless face, covered as one).
    assert!(
        sides == 2 && planes >= 1,
        "{planes} cap and {sides} wall trims structured"
    );
}

/// The cap on a structured trim's answer on `s`: `1e-9` off a cone, and on the full-turn
/// cylinders of radius 12.5 these tests build `1e-9` plus the seam snap's reach
/// (#20643): `Ellipse::step_inversion` snaps a polar point within `τ = 1e-7` of the
/// domain's end onto the seam, so the surface is up to `asin(τ / rx) r ≤ (π/3) τ r / rx`
/// (the map's norm `1` for an orthonormal frame and a round circle; `r = rx = 12.5` here:
/// 1.05e-7) off its net there (measured 4.5e-8 at 5e-8 before the end, 9e-8 at 1e-7:
/// `a_full_turn_cones_seam_snap_is_inside_the_bound`), and the bound counts it; 1% over
/// for the bound's frame factor and margins. Still far below the `1e-5` the bisection was
/// asked for.
fn trim_cap(s: &Surface) -> f64 {
    use crate::surface::surface::SurfaceKind;
    match s.kind() {
        SurfaceKind::Cone(_) => 1e-9 + std::f64::consts::FRAC_PI_3 * 1e-7 * 1.01,
        _ => 1e-9,
    }
}

/// #20373 (the reporter's rectangle extrudes): a rectangle profile swept along a straight
/// line (`create_linear_sweep`, as SolidCraft extrudes it) has every UV trim of its edges,
/// on its sides (whose trims run along their nets' box edges) and on its caps, answered by
/// the structured bound at once, a rounding: the bisection that cut each side trim into
/// 32 pieces (about 1 ms each, 1040 of them in the reported case) is not reached. (A side
/// trim is an iso line of its net, so either the plane case or the iso case answers it;
/// which one is not pinned here: [`a_trim_on_its_plane_nets_edge_is_in_the_box`] pins
/// the plane case's box test.)
#[test]
fn an_extruded_rectangles_trims_are_answered_at_once() {
    let mut k = Kernel::default();
    let c = [
        Point3::new(0.0, -3.0, -2.0),
        Point3::new(0.0, 3.0, -2.0),
        Point3::new(0.0, 3.0, 2.0),
        Point3::new(0.0, -3.0, 2.0),
    ];
    // (the sketch's sides as degree-1 B-splines, as SolidCraft hands them over: their trims
    // are B-splines too, evaluated exactly)
    let profile: Vec<Curve> = (0..4)
        .map(|i| {
            let cps = vec![CPoint::from_point(c[i]), CPoint::from_point(c[(i + 1) % 4])];
            let side = NurbCurve::new(cps, 1, vec![0.0, 0.0, 1.0, 1.0]).unwrap();
            Curve::from(BSplineCurve::from_nurb(side, 3, false))
        })
        .collect();
    let refs: Vec<Option<&Curve>> = profile.iter().map(Some).collect();
    let b = crate::sweep::api_brep::create_linear_sweep(
        &mut k,
        &refs,
        crate::math::Vec3::new(1.0, 0.0, 0.0),
        5.0,
        true,
    )
    .unwrap();
    let mut trims = 0;
    for e in crate::query::api_queries::get_edges(&b).unwrap() {
        let rec = b.edge(e).unwrap();
        let Some(curve) = rec.curve.as_ref() else {
            continue;
        };
        for &eu in &rec.edgeuses {
            let Some(trim) = b.edgeuse(eu).unwrap().uv_trim_curve.as_ref() else {
                continue;
            };
            let f = crate::topology::edgeuse::p1::face(&b, eu).unwrap().unwrap();
            let mut s = b
                .face(f)
                .unwrap()
                .surface
                .as_ref()
                .unwrap()
                .clone_for_evaluation()
                .unwrap();
            let _ = s.set_owner(None);
            let range = [rec.interval.min(), rec.interval.max()];
            // (the stitch bounds each side trim as the degree-1 B-spline of its stored
            // points, evaluated exactly: the line it becomes carries its own rounding)
            let spline;
            let trim = match trim.kind() {
                crate::curve::curve::CurveKind::Line(l) => {
                    spline = Curve::from(l.base().clone_exact());
                    &spline
                }
                _ => trim,
            };
            let g = structured_trim_image_gap_bound(&k, &s, curve, trim, range)
                .unwrap()
                .unwrap_or_else(|| {
                    panic!("edge {} trim on {:?} not structured", e.index(), s.kind())
                });
            assert!(g <= 1e-9, "{g:e}");
            let within = trim_image_gap_bound_within(
                &k,
                &s,
                curve,
                trim,
                range,
                1e-8,
                [1e-5, f64::INFINITY],
                Some(0),
            )
            .unwrap();
            assert_eq!(within, Some(g), "edge {}: no bisection", e.index());
            trims += 1;
        }
    }
    assert!(trims >= 16, "{trims} trims");
}
