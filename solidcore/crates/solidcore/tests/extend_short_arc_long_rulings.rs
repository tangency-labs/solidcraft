//! A cylinder wall of a short arc far from the origin, extended 500 and 1500 mm along its
//! rulings and round its axis. The iso that certifies the turn is interpolated between rulings
//! up to 3 m long: a weight ratio per row, differing by the continuation's rounding, took it out
//! of its plane by 1.8e-10, and the certificate refused the extension as not exact. Every point
//! of the result stays on the cylinder, radius 80 about its axis.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test helpers
use solidcore::math::det;

#[path = "support/solidcraft_fixes.rs"]
mod solidcraft_fixes;

use solidcore::boolean::api_brep::boolean_intersection;
use solidcore::curve::curve::Curve;
use solidcore::geom::axis2_placement::Axis2Placement;
use solidcore::geom::extent2d::Extent2d;
use solidcore::math::{Point2, Point3, Vec3};
use solidcore::nurbs::b_spline_curve::{BSplineCurve, NurbCircleParam};
use solidcore::primitive::api_curves as curves;
use solidcore::primitive::api_primitives::create_box;
use solidcore::surface::cone::p1::Cone;
use solidcore::surface::extend::{
    round_the_axis, AxisRun, Continuity, ExtendRefusal, ExtendedSides,
};
use solidcore::surface::implicit::AnalyticSupport;
use solidcore::surface::side::BoxSide;
use solidcore::surface::sphere::Sphere;
use solidcore::surface::surf_of_revolution::SurfOfRevolution;
use solidcore::surface::surface::Surface;
use solidcore::sweep::api_brep::create_linear_sweep;
use solidcore::topology::brep::p1 as bp1;
use solidcore::{Brep, Kernel, SolidError};

const CENTRE: (f64, f64) = (-90.0, -280.0);
const RADIUS: f64 = 80.0;

fn p(x: f64, y: f64) -> Point3 {
    Point3::new(x, y, 0.0)
}

fn line(a: Point3, b: Point3) -> Curve {
    Curve::from(curves::create_line_segment(a, b).unwrap())
}

/// A ring sector outside the arc from 90 to 99 degrees, swept 94 up, its ends cut off by a
/// box: the cut wall carries its cylinder, with SolidCraft's fix list.
fn wedge(k: &mut Kernel) -> Brep {
    let c = p(CENTRE.0, CENTRE.1);
    let at = |r: f64, deg: f64| {
        let a = f64::to_radians(deg);
        p(CENTRE.0 + r * det::cos(a), CENTRE.1 + r * det::sin(a))
    };
    let profile = [
        Curve::from(curves::create_arc(c, RADIUS, 90.0, 99.0).unwrap()),
        line(at(RADIUS, 99.0), at(120.0, 99.0)),
        line(at(120.0, 99.0), at(120.0, 90.0)),
        line(at(120.0, 90.0), at(RADIUS, 90.0)),
    ];
    let refs: Vec<Option<&Curve>> = profile.iter().map(Some).collect();
    let prism = create_linear_sweep(k, &refs, Vec3::new(0.0, 0.0, 1.0), 94.0, true).unwrap();
    let block = create_box(k, Point3::new(-200.0, -300.0, 1.0), 300.0, 300.0, 92.0).unwrap();
    boolean_intersection(k, prism, block).unwrap()
}

#[test]
fn a_short_arc_extends_along_long_rulings_on_its_cylinder() {
    let f = solidcraft_fixes::solidcraft_fixes();
    let mut k = Kernel {
        fixes: f,
        ..Kernel::default()
    };
    let b = wedge(&mut k);
    let wall = bp1::faces(&b, None)
        .unwrap()
        .into_iter()
        .map(|f| b.face(f).unwrap().surface.as_ref().unwrap())
        .find(|s| {
            matches!(
                AnalyticSupport::of(s),
                Some(AnalyticSupport::Cylinder { radius, .. }) if (radius - RADIUS).abs() < 1e-6
            )
        })
        .expect("the wall is a cylinder");
    // the rulings run along u, so they are extended first and the turn's iso is taken between them
    let dom = wall.natural_uv_domain_with_nurb(&k).unwrap();
    let x0 = wall
        .evaluate_point(&k, Point2::new(dom.min().x, dom.min().y))
        .unwrap();
    let x1 = wall
        .evaluate_point(&k, Point2::new(dom.max().x, dom.min().y))
        .unwrap();
    assert!((x0.z - x1.z).abs() > 90.0, "{x0:?} {x1:?}");
    for d in [500.0, 1500.0] {
        let grown = wall
            .extended_sides_keeping_parameters(&k, &BoxSide::ALL, Continuity::Ruled, d)
            .unwrap()
            .surface;
        let dom = grown.natural_uv_domain_with_nurb(&k).unwrap();
        let (u, v) = (dom.u_interval(), dom.v_interval());
        for i in 0..=8 {
            for j in 0..=8 {
                let uv = Point2::new(
                    u.min() + u.length() * f64::from(i) / 8.0,
                    v.min() + v.length() * f64::from(j) / 8.0,
                );
                let x = grown.evaluate_point(&k, uv).unwrap();
                let r = det::hypot(x.x - CENTRE.0, x.y - CENTRE.1);
                assert!((r - RADIUS).abs() < 1e-9, "{d} {i} {j} {r}");
            }
        }
    }
}

/// A cylinder of radius 1, 60 degrees round and 1 high at the origin, extended along its
/// rulings and round its axis by up to 1e5: the frame's size stays the source's (about 1)
/// while the rows grow to the extension, so this is where a limit at the iso's own size
/// could fall under its rounding. Every point stays on the cylinder.
#[test]
fn a_small_arc_extends_far_beyond_its_size_on_its_cylinder() {
    let k = Kernel::default();
    let wall = Surface::from(Cone::new_cylinder_bounded(
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
        1.0,
        0.0,
        60.0,
        1.0,
        false,
        false,
        false,
    ));
    for d in [1e2, 1e3, 1e4, 1e5] {
        let grown = wall
            .extended_sides_keeping_parameters(&k, &BoxSide::ALL, Continuity::Ruled, d)
            .unwrap_or_else(|e| panic!("{d}: {e}"))
            .surface;
        let dom = grown.natural_uv_domain_with_nurb(&k).unwrap();
        let (u, v) = (dom.u_interval(), dom.v_interval());
        for i in 0..=8 {
            for j in 0..=8 {
                let uv = Point2::new(
                    u.min() + u.length() * f64::from(i) / 8.0,
                    v.min() + v.length() * f64::from(j) / 8.0,
                );
                let x = grown.evaluate_point(&k, uv).unwrap();
                let r = det::hypot(x.x, x.y);
                assert!(
                    (r - 1.0).abs() < 1e-9 * (1.0 + x.z.abs()),
                    "{d} {i} {j} {r}"
                );
            }
        }
    }
}

/// Surfaces `sweep` degrees round z from the x axis, 3 from it in the middle: a cylinder, a
/// cone, a band of a sphere, and an arc revolved (a torus without its label).
fn swept_round_z(k: &Kernel, sweep: f64) -> Vec<(&'static str, Surface)> {
    let o = Vec3::new(0.0, 0.0, 0.0);
    let pl = Axis2Placement::new(o, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
    let over = |v0: f64, v1: f64| Extent2d::from_bounds(0.0, v0, sweep, v1);
    let cone = |bottom: f64, top: f64| {
        let mut c = Cone::create_canonical(k, &pl, bottom, top, 1.0, false, false).unwrap();
        c.adjust_step_uv_domain(k, &over(0.0, 1.0)).unwrap();
        Surface::from(c)
    };
    let mut ball = Sphere::create_canonical(k, &pl, 3.0).unwrap();
    ball.adjust_step_uv_domain(k, &over(-20.0, 20.0)).unwrap();
    // a quarter circle of radius 1 about (2, 0, 0), in the plane y = 0
    let quarter = BSplineCurve::create_arc_from_points(
        Vec3::new(2.0, 0.0, 0.0),
        Vec3::new(2.0 + 0.5_f64.sqrt(), 0.0, -0.5_f64.sqrt()),
        Vec3::new(2.0 + 0.5_f64.sqrt(), 0.0, 0.5_f64.sqrt()),
        NurbCircleParam::Quadratic,
    )
    .unwrap();
    let z = Vec3::new(0.0, 0.0, 1.0);
    let mut ring =
        SurfOfRevolution::create_canonical(k, Curve::from(quarter), o, z, false).unwrap();
    let v = ring.step_uv_domain();
    ring.adjust_step_uv_domain(k, &over(v.min().y, v.max().y))
        .unwrap();
    vec![
        ("cylinder", cone(3.0, 3.0)),
        ("cone", cone(3.5, 2.5)),
        ("sphere", Surface::from(ball)),
        ("revolved arc", Surface::from(ring)),
    ]
}

/// The sides of `s` round its axis, the low one first.
fn round_sides(s: &Surface) -> Vec<BoxSide> {
    let round = |&b: &BoxSide| round_the_axis(s, b) == Some(true);
    BoxSide::ALL.into_iter().filter(round).collect()
}

/// `s` (`sweep` degrees round z) extended 100 past its sides round the axis to hold runs that
/// end `past` those sides (degrees), each from 10 degrees inside its side.
fn held(
    k: &Kernel,
    s: &Surface,
    sweep: f64,
    past: [Option<f64>; 2],
) -> solidcore::Result<ExtendedSides> {
    let at = |deg: f64| {
        let (sin, cos) = det::sin_cos(deg.to_radians());
        Vec3::new(3.0 * cos, 3.0 * sin, 0.0)
    };
    let run = |from: f64, to: f64| AxisRun {
        from: at(from),
        to: at(to),
        beyond: 0.0,
    };
    let runs: Vec<AxisRun> = [
        past[0].map(|t| run(10.0, -t)),
        past[1].map(|t| run(sweep - 10.0, sweep + t)),
    ]
    .into_iter()
    .flatten()
    .collect();
    s.extended_sides_to_hold(k, &round_sides(s), Continuity::Natural, 100.0, &runs)
}

/// A run whose point or distance beyond is not finite is refused as invalid input. It is not read
/// as a run that asks for nothing.
#[test]
fn a_run_that_is_not_finite_is_refused() {
    let k = Kernel::default();
    let at = |deg: f64| {
        let (sin, cos) = det::sin_cos(deg.to_radians());
        Vec3::new(3.0 * cos, 3.0 * sin, 0.0)
    };
    for (kind, s) in swept_round_z(&k, 225.0) {
        for (to, beyond) in [
            (at(285.0), f64::NAN),
            (at(285.0), f64::INFINITY),
            (Vec3::new(f64::NAN, 0.0, 0.0), 0.0),
        ] {
            let runs = [AxisRun {
                from: at(215.0),
                to,
                beyond,
            }];
            let sides = round_sides(&s);
            let made = s.extended_sides_to_hold(&k, &sides, Continuity::Natural, 100.0, &runs);
            assert!(
                matches!(made, Err(SolidError::InvalidInput { .. })),
                "{kind}: {made:?}"
            );
        }
    }
}

/// Round its axis a surface turns on by a quarter of its open turn at each side, so that it
/// never laps. A run that ends within that quarter (33.75 degrees of the 135 a source 225 wide
/// leaves open) changes nothing: the points are the plain extension's, bit for bit. One that
/// ends past it is held, and what the runs leave open is shared in quarters: a run 60 degrees
/// past one side leaves 75, so that side turns 60 + 18.75 and the other 18.75; runs 60 and 50
/// past the two sides leave 25, so they turn 66.25 and 56.25, 12.5 short of lapping. A source
/// 60 wide leaves 300: a run 160 past a side leaves 140, so that side turns 195, more than half
/// a turn. Runs of 80 and 55 leave nothing of 135, and are refused.
///
/// Over the source the points keep their parameters, the new ones keep the distance from the
/// axis of the row they continue, and the parameter runs over each joint at one speed.
#[test]
fn a_surface_turns_on_past_a_quarter_of_its_open_turn_only_to_hold_a_run() {
    let k = Kernel::default();
    let turns = |s: &Surface, e: &ExtendedSides, sweep: f64| -> Vec<f64> {
        let d = e.surface.natural_uv_domain_with_nurb(&k).unwrap();
        let end = |b: BoxSide| {
            let x = e.surface.evaluate_point(&k, b.point(&d, 0.5)).unwrap();
            let deg = det::atan2(x.y, x.x).to_degrees();
            let out = if b.is_high() { deg - sweep } else { -deg };
            out.rem_euclid(360.0)
        };
        round_sides(s).into_iter().map(end).collect()
    };
    for (kind, s) in swept_round_z(&k, 225.0) {
        let plain = held(&k, &s, 225.0, [None, None]).unwrap();
        for turn in turns(&s, &plain, 225.0) {
            assert!((turn - 33.75).abs() < 1e-7, "{kind}: {turn}");
        }
        let d = plain.surface.natural_uv_domain_with_nurb(&k).unwrap();
        for past in [
            [None, Some(33.0)],
            [Some(33.0), None],
            [Some(5.0), Some(30.0)],
        ] {
            let e = held(&k, &s, 225.0, past).unwrap();
            assert_eq!(
                e.surface.natural_uv_domain_with_nurb(&k).unwrap(),
                d,
                "{kind}"
            );
            for i in 0..=20 {
                let uv = d.evaluate(f64::from(i) / 20.0, 0.3);
                let [a, b] = [&e, &plain].map(|e| e.surface.evaluate_point(&k, uv).unwrap());
                assert_eq!(a, b, "{kind} {past:?} {uv:?}");
            }
        }
        match held(&k, &s, 225.0, [Some(80.0), Some(55.0)]) {
            Err(SolidError::ExtendRefused {
                refusal: ExtendRefusal::OverATurn,
                ..
            }) => {}
            other => panic!("{kind}: {other:?}"),
        }
    }
    for (sweep, past, want) in [
        (225.0, [None, Some(60.0)], [18.75, 78.75]),
        (225.0, [Some(60.0), None], [78.75, 18.75]),
        (225.0, [Some(60.0), Some(50.0)], [66.25, 56.25]),
        (225.0, [None, Some(130.0)], [1.25, 131.25]),
        (60.0, [None, Some(160.0)], [35.0, 195.0]),
        (60.0, [Some(160.0), None], [195.0, 35.0]),
    ] {
        for (kind, s) in swept_round_z(&k, sweep) {
            let at = format!("{kind} {sweep} {past:?}");
            let e = held(&k, &s, sweep, past).unwrap();
            let got = turns(&s, &e, sweep);
            for (turn, want) in got.iter().zip(want) {
                assert!((turn - want).abs() < 1e-7, "{at}: {got:?}");
            }
            let point = |s: &Surface, uv: Point2| s.evaluate_point(&k, uv).unwrap();
            let (source, grown) = (
                s.natural_uv_domain_with_nurb(&k).unwrap(),
                e.surface.natural_uv_domain_with_nurb(&k).unwrap(),
            );
            let along_u = round_sides(&s)[0].is_u();
            for j in [0.0, 0.3, 1.0] {
                // the row at `j` along the axis, at the parameter `t` round it
                let row = if along_u {
                    source.evaluate(0.0, j).y
                } else {
                    source.evaluate(j, 0.0).x
                };
                let uv = |t: f64| {
                    if along_u {
                        Point2::new(t, row)
                    } else {
                        Point2::new(row, t)
                    }
                };
                let round = |d: &Extent2d| {
                    if along_u {
                        d.u_interval()
                    } else {
                        d.v_interval()
                    }
                };
                let first = point(&s, uv(round(&source).min()));
                for i in 0..=40 {
                    let x = f64::from(i) / 40.0;
                    let on = uv(round(&source).evaluate(x));
                    let moved = point(&e.surface, on) - point(&s, on);
                    assert!(moved.length() < 1e-13, "{at} {on:?}: {moved:?}");
                    let p = point(&e.surface, uv(round(&grown).evaluate(x)));
                    let off = det::hypot(p.x, p.y) - det::hypot(first.x, first.y);
                    assert!(
                        off.abs() < 1e-12 && (p.z - first.z).abs() < 1e-12,
                        "{at}: {p:?}"
                    );
                }
                for t in [round(&source).min(), round(&source).max()] {
                    let step = 1e-6 * round(&source).length();
                    let [a, b, c] = [t - step, t, t + step].map(|t| point(&e.surface, uv(t)));
                    let (before, after) = ((b - a).length(), (c - b).length());
                    assert!(
                        (before / after - 1.0).abs() < 1e-4,
                        "{at}: {before} {after}"
                    );
                }
            }
        }
    }
}
