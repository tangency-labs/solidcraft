//! tangency-labs/solidcore#3140: the loft guided by rails, its guided edges certified.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use solidcore::curve::arc::ArcDefinition;
use solidcore::curve::curve::Curve;
use solidcore::curve::ellipse::Ellipse;
use solidcore::curve::hermite_curve::HermiteCurve;
use solidcore::error::sweep::SweepFailure;
use solidcore::error::{Reason, SolidError};
use solidcore::mass::integrator::properties::{brep_area, brep_volume_default};
use solidcore::math::det;
use solidcore::math::{Point3, Vec3};
use solidcore::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};
use solidcore::query::api_queries::surface_closest_point;
use solidcore::surface::surface::SurfaceKind;
use solidcore::sweep::loft_rails::{loft_rails, RailLoftOptions, RailSection, RailedLoft};
use solidcore::sweep::stations::RailFit;
use solidcore::Kernel;

/// The issue's 20 by 20 square, with four separate section curves.
fn scale_square(z: f64) -> Vec<Curve> {
    let corners = [
        Point3::new(-10.0, -10.0, z),
        Point3::new(10.0, -10.0, z),
        Point3::new(10.0, 10.0, z),
        Point3::new(-10.0, 10.0, z),
    ];
    corners
        .iter()
        .zip(corners.iter().cycle().skip(1))
        .map(|(&a, &b)| line(a, b))
        .collect()
}

fn scale_sections<'a>(lower: &'a [Curve], upper: &'a [Curve]) -> [RailSection<'a>; 2] {
    [
        RailSection {
            origin: Point3::ZERO,
            normal: Vec3::Z,
            curves: lower.iter().collect(),
        },
        RailSection {
            origin: Point3::new(0.0, 0.0, 40.0),
            normal: Vec3::Z,
            curves: upper.iter().collect(),
        },
    ]
}

/// Integral of `(rx² + ry²) / (x² + y²)` when each coordinate is affine in f.
/// Polynomial division leaves a multiple of D'/D and a multiple of 1/D.
fn chord_ratio_integral(span: [f64; 2], source: [[f64; 2]; 2], target: [[f64; 2]; 2]) -> f64 {
    let [[x0, x1], [y0, y1]] = source;
    let [[rx0, rx1], [ry0, ry1]] = target;
    let (a, b, c) = (
        x1 * x1 + y1 * y1,
        2.0 * (x0 * x1 + y0 * y1),
        x0 * x0 + y0 * y0,
    );
    let quotient = (rx1 * rx1 + ry1 * ry1) / a;
    let linear = 2.0 * (rx0 * rx1 + ry0 * ry1) - quotient * b;
    let constant = rx0 * rx0 + ry0 * ry0 - quotient * c;
    let logarithm = linear / (2.0 * a);
    let remainder = constant - logarithm * b;
    let discriminant = det::sqrt(4.0 * a * c - b * b);
    let primitive = |f: f64| {
        quotient * f
            + logarithm * det::ln(a * f * f + b * f + c)
            + remainder * 2.0 / discriminant * det::atan((2.0 * a * f + b) / discriminant)
    };
    primitive(span[1]) - primitive(span[0])
}

/// The reported square ordering, also reflected in x. Keeping the curve order matters:
/// the moving guide takes the shorter way through the right side, not the left side.
fn level_square(h: f64, z: f64, mirror: f64) -> Vec<Curve> {
    let corners = [
        Point3::new(mirror * h, -h, z),
        Point3::new(mirror * h, h, z),
        Point3::new(-mirror * h, h, z),
        Point3::new(-mirror * h, -h, z),
    ];
    corners
        .iter()
        .zip(corners.iter().cycle().skip(1))
        .map(|(&a, &b)| line(a, b))
        .collect()
}

/// Put f=z/400 and h=100-40f. The moving guide's wire parameter is 1.14-1.76f
/// (modulo 4); it leaves the back edge at 7/88 and the right edge at 57/88.
/// Subtracting the other guided point and dividing by h gives (X,Y), successively
/// (1.72+3.52f,1.48-.38f), (2,1.76-3.90f), (4.28-3.52f,-.52-.38f).
/// The actual rail chord is r=(172-126.4f,148-202f). A turned similarity has area
/// 4h² |r|²/(h²(X²+Y²)), hence V=1600 integral |r|²/(X²+Y²) df on those three
/// intervals. For N/D quadratic over quadratic, polynomial division gives q=N2/D2,
/// a=(N1-qD1)/(2D2), b=N0-qD0-aD1 and a primitive
/// qf+a ln D+2b/sqrt(4D2D0-D1²) atan((2D2f+D1)/sqrt(4D2D0-D1²)).
/// Reflection preserves the determinant and this integral. Without contact stations
/// and separate skins this part reaches the wire cap before meeting its rail tolerance.
#[test]
fn level_guides_beside_a_kept_side_use_one_bounded_construction() {
    for mirror in [1.0, -1.0] {
        let mut k = Kernel::default();
        let (lower, upper) = (
            level_square(100.0, 0.0, mirror),
            level_square(60.0, 400.0, mirror),
        );
        let sections = [
            RailSection {
                origin: Point3::ZERO,
                normal: Vec3::Z,
                curves: lower.iter().collect(),
            },
            RailSection {
                origin: Point3::new(0.0, 0.0, 400.0),
                normal: Vec3::Z,
                curves: upper.iter().collect(),
            },
        ];
        let moving = line(
            Point3::new(mirror * 72.0, 100.0, 0.0),
            Point3::new(-mirror * 14.4, -60.0, 400.0),
        );
        let kept = line(
            Point3::new(-mirror * 100.0, -48.0, 0.0),
            Point3::new(-mirror * 60.0, -6.0, 400.0),
        );
        // h = 100 - 40f. The guided chord divided by h is (X,Y), piecewise:
        // (1.72+3.52f, 1.48-.38f), (2, 1.76-3.90f), (4.28-3.52f, -.52-.38f).
        // Breaks: f=7/88 and 57/88. The rail chord is (172-126.4f, 148-202f).
        // Turned scale squared = |r|² / (h² |(X,Y)|²); section area = 4 |r|²/|(X,Y)|².
        // Volume = 400 times its integral. All quantities come from the drawn part.
        let target = [[172.0, -126.4], [148.0, -202.0]];
        let want = 1600.0
            * (chord_ratio_integral([0.0, 7.0 / 88.0], [[1.72, 3.52], [1.48, -0.38]], target)
                + chord_ratio_integral(
                    [7.0 / 88.0, 57.0 / 88.0],
                    [[2.0, 0.0], [1.76, -3.90]],
                    target,
                )
                + chord_ratio_integral(
                    [57.0 / 88.0, 1.0],
                    [[4.28, -3.52], [-0.52, -0.38]],
                    target,
                ));
        assert!(
            want > 0.0 && want < 16_000_000.0,
            "mirror {mirror}: integral {want}"
        );
        let opts = RailLoftOptions {
            closed: true,
            cap: true,
            ..RailLoftOptions::new(1e-4)
        };
        let mut made = loft_rails(&mut k, &sections, &[&moving, &kept], &opts)
            .unwrap_or_else(|e| panic!("mirror {mirror}: {e:?}"));
        let got = brep_volume_default(&k, &mut made.skin.brep, 1e-9)
            .unwrap_or_else(|e| panic!("mirror {mirror}: volume: {e:?}"));
        assert!(
            got < 16_000_000.0,
            "mirror {mirror}: volume {got}, integral {want}"
        );
        // The rail certificate grades the skin's guided curves, not the entire section
        // field. The exact station areas are checked separately in the sweep's unit tests.
        // This integration check also catches a grossly wrong interpolated body.
        assert!(
            (got - want).abs() < want * 0.01,
            "mirror {mirror}: volume {got}, integral {want}"
        );
    }
}

/// Fixed wire parameters leave every station unchanged: its area is `4(100-40f)²`,
/// so the volume is `400 integral_0^1 4(100-40f)² df` = 31,360,000/3 mm³.
#[test]
fn neighbouring_straight_guides_keep_the_square_frustum() {
    let mut k = Kernel::default();
    let (lower, upper) = (
        level_square(100.0, 0.0, 1.0),
        level_square(60.0, 400.0, 1.0),
    );
    let sections = [
        RailSection {
            origin: Point3::ZERO,
            normal: Vec3::Z,
            curves: lower.iter().collect(),
        },
        RailSection {
            origin: Point3::new(0.0, 0.0, 400.0),
            normal: Vec3::Z,
            curves: upper.iter().collect(),
        },
    ];
    let moving = line(
        Point3::new(72.0, 100.0, 0.0),
        Point3::new(43.2, 60.0, 400.0),
    );
    let kept = line(
        Point3::new(-100.0, -48.0, 0.0),
        Point3::new(-60.0, -28.8, 400.0),
    );
    let opts = RailLoftOptions {
        closed: true,
        cap: true,
        ..RailLoftOptions::new(1e-4)
    };
    let mut made = loft_rails(&mut k, &sections, &[&moving, &kept], &opts).unwrap();
    let got = brep_volume_default(&k, &mut made.skin.brep, 1e-9).unwrap();
    // No station moves: 400 * integral_0^1 4(100-40f)^2 df = 31,360,000/3 mm³.
    let want = 31_360_000.0 / 3.0;
    assert!((got - want).abs() < 1e-6 * want, "{got} vs {want}");
}

/// Rotate the reported part by (x,y,z)->(-y,x,z) and exchange the rails. Its area
/// and volume are the same determinant integral derived above; swapping the chord's
/// sign changes neither squared length. The neighbour instead has constant guide
/// parameters and volume 31,360,000/3. This test fails without the contact split on
/// its turned part before reaching the neighbour, which must still have four walls.
#[test]
fn guide_contact_skins_survive_turning_and_swapping_without_changing_the_neighbour() {
    let target = [[172.0, -126.4], [148.0, -202.0]];
    let pieces = [
        ([0.0, 7.0 / 88.0], [[1.72, 3.52], [1.48, -0.38]]),
        ([7.0 / 88.0, 57.0 / 88.0], [[2.0, 0.0], [1.76, -3.90]]),
        ([57.0 / 88.0, 1.0], [[4.28, -3.52], [-0.52, -0.38]]),
    ];
    let integral: f64 = pieces
        .into_iter()
        .map(|(span, source)| 1600.0 * chord_ratio_integral(span, source, target))
        .sum();
    for neighbour in [false, true] {
        let mut k = Kernel::default();
        let p = |x: f64, y: f64, z: f64| Point3::new(-y, x, z);
        let square = |h: f64, z: f64| {
            let corners = [p(h, -h, z), p(h, h, z), p(-h, h, z), p(-h, -h, z)];
            corners
                .iter()
                .zip(corners.iter().cycle().skip(1))
                .map(|(&a, &b)| line(a, b))
                .collect::<Vec<_>>()
        };
        let (lower, upper) = (square(100.0, 0.0), square(60.0, 400.0));
        let sections = [
            RailSection {
                origin: Point3::ZERO,
                normal: Vec3::Z,
                curves: lower.iter().collect(),
            },
            RailSection {
                origin: p(0.0, 0.0, 400.0),
                normal: Vec3::Z,
                curves: upper.iter().collect(),
            },
        ];
        let moving_end = if neighbour {
            p(43.2, 60.0, 400.0)
        } else {
            p(-14.4, -60.0, 400.0)
        };
        let kept_end = if neighbour {
            p(-60.0, -28.8, 400.0)
        } else {
            p(-60.0, -6.0, 400.0)
        };
        let moving = line(p(72.0, 100.0, 0.0), moving_end);
        let kept = line(p(-100.0, -48.0, 0.0), kept_end);
        let opts = RailLoftOptions {
            closed: true,
            cap: true,
            ..RailLoftOptions::new(1e-4)
        };
        let mut made = loft_rails(&mut k, &sections, &[&kept, &moving], &opts).unwrap();
        assert!(made.bounds.iter().all(|b| *b <= 1e-4), "{:?}", made.bounds);
        assert_eq!(made.skin.side_faces.len(), if neighbour { 4 } else { 12 });
        assert_eq!(made.skin.start_faces.len(), 1);
        assert_eq!(made.skin.end_faces.len(), 1);
        let got = brep_volume_default(&k, &mut made.skin.brep, 1e-9).unwrap();
        let want = if neighbour {
            31_360_000.0 / 3.0
        } else {
            integral
        };
        let relative = if neighbour { 1e-6 } else { 0.01 };
        assert!(
            (got - want).abs() < relative * want,
            "neighbour {neighbour}: {got} vs {want}"
        );
    }
}

#[test]
fn square_scale_rails_that_pass_are_refused_for_sheets_and_solids() {
    let mut k = Kernel::default();
    let (lower, upper) = (scale_square(0.0), scale_square(40.0));
    let sections = scale_sections(&lower, &upper);
    let fixed = line(
        Point3::new(10.0, -10.0, 0.0),
        Point3::new(10.0, -10.0, 40.0),
    );
    let start = Point3::new(-10.0, -10.0, 0.0);
    let end = Point3::new(10.0, 0.0, 40.0);
    // The guided parameters are 1.5 f and 1: at f = 2/3 their source chord is zero.
    // The straight rail targets there are (10/3, -10/3) and (10, -10), still apart.
    // A cubic guide has the same affine guided parameters, irrespective of its interior.
    let curved = spline(
        3,
        &[
            start,
            Point3::new(2.0, -10.0, 12.0),
            Point3::new(18.0, 5.0, 28.0),
            end,
        ],
        &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
    );
    for passing in [line(start, end), curved] {
        for cap in [false, true] {
            let opts = RailLoftOptions {
                closed: true,
                cap,
                ..RailLoftOptions::new(1e-6)
            };
            match loft_rails(&mut k, &sections, &[&passing, &fixed], &opts) {
                Err(e) => assert!(
                    e.to_string()
                        .contains("guide rails pass each other round the sections"),
                    "{e}"
                ),
                Ok(_) => panic!("passing rails built, cap = {cap}"),
            }
        }
    }
}

#[test]
fn two_circles_with_a_scale_rail_past_the_other_are_refused() {
    let mut k = Kernel::default();
    let circle = |z| {
        let arc = ArcDefinition {
            centre: Point3::new(0.0, 0.0, z),
            axis: Vec3::Z,
            reference: Vec3::X,
            radius: 10.0,
            start: 0.0,
            end: std::f64::consts::TAU,
        };
        Curve::from(Ellipse::arc(&k, &arc).unwrap())
    };
    let (lower, upper) = ([circle(0.0)], [circle(40.0)]);
    let sections = scale_sections(&lower, &upper);
    let angle = 100.0 * std::f64::consts::PI / 180.0;
    let passing = line(
        Point3::new(10.0, 0.0, 0.0),
        Point3::new(10.0 * det::cos(angle), 10.0 * det::sin(angle), 40.0),
    );
    let fixed = line(Point3::new(0.0, 10.0, 0.0), Point3::new(0.0, 10.0, 40.0));
    // The guided point runs continuously from 0 to 100 degrees in the circle's rational
    // parameter, past the fixed 90-degree point. The exact meeting fraction need not be 0.9.
    for cap in [false, true] {
        let opts = RailLoftOptions {
            closed: true,
            cap,
            ..RailLoftOptions::new(1e-6)
        };
        match loft_rails(&mut k, &sections, &[&passing, &fixed], &opts) {
            Err(e) => assert!(
                e.to_string()
                    .contains("guide rails pass each other round the sections"),
                "{e}"
            ),
            Ok(_) => panic!("passing circle rails built, cap = {cap}"),
        }
    }
}

#[test]
fn scale_rails_on_their_own_side_keep_the_square_prism() {
    let mut k = Kernel::default();
    let (lower, upper) = (scale_square(0.0), scale_square(40.0));
    let sections = scale_sections(&lower, &upper);
    let fixed = line(
        Point3::new(10.0, -10.0, 0.0),
        Point3::new(10.0, -10.0, 40.0),
    );
    // Corner-to-corner, corner-to-middle, and a close approach still short of passing.
    // Both guided points and targets lie at the same affine places on the bottom side:
    // every map is the identity. Wall area = 4*20*40 = 3200; volume = 20*20*40 = 16000.
    for x in [-10.0, 0.0, 9.99] {
        let moving = line(Point3::new(-10.0, -10.0, 0.0), Point3::new(x, -10.0, 40.0));
        for cap in [false, true] {
            let opts = RailLoftOptions {
                closed: true,
                cap,
                ..RailLoftOptions::new(1e-6)
            };
            let mut made = loft_rails(&mut k, &sections, &[&moving, &fixed], &opts).unwrap();
            let value = if cap {
                brep_volume_default(&k, &mut made.skin.brep, 1e-9).unwrap()
            } else {
                brep_area(&k, &mut made.skin.brep, 1e-9).unwrap()
            };
            let want = if cap { 16000.0 } else { 3200.0 };
            assert!(
                (value - want).abs() < 1e-6,
                "x = {x}, cap = {cap}: {value} vs {want}"
            );
        }
    }
}

/// Rails that cross at the height where both guide the same point of the section keep the scale
/// finite on both sides, and loft. The guided parameters are f and 1/2 - f/4: they meet at
/// f = 0.4, where both straight rails are at (-2, -10, 16).
#[test]
fn scale_rails_that_cross_at_one_point_still_build() {
    let mut k = Kernel::default();
    let (lower, upper) = (scale_square(0.0), scale_square(40.0));
    let sections = scale_sections(&lower, &upper);
    // From (x0, -10) to (x1, -10), leaving that side by 4 f (1 - f) times half of `out`.
    let rail = |x0: f64, x1: f64, out: f64| {
        spline(
            2,
            &[
                Point3::new(x0, -10.0, 0.0),
                Point3::new(0.5 * (x0 + x1), -10.0 - out, 20.0),
                Point3::new(x1, -10.0, 40.0),
            ],
            &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        )
    };
    // Straight, every map is the identity: a 20 by 20 by 40 prism with walls of 3200. Bent out
    // alike, the rails only slide each section sideways: the same volume.
    for (out, cap, want) in [
        (0.0, false, 3200.0),
        (0.0, true, 16_000.0),
        (2.0, true, 16_000.0),
    ] {
        let (a, b) = (rail(-10.0, 10.0, out), rail(0.0, -5.0, out));
        let opts = RailLoftOptions {
            closed: true,
            cap,
            ..RailLoftOptions::new(1e-6)
        };
        for rails in [[&a, &b], [&b, &a]] {
            let mut made = loft_rails(&mut k, &sections, &rails, &opts).unwrap();
            let got = if cap {
                brep_volume_default(&k, &mut made.skin.brep, 1e-9).unwrap()
            } else {
                brep_area(&k, &mut made.skin.brep, 1e-9).unwrap()
            };
            // 80 mm of perimeter over 40 mm, each wall within 1e-6 mm of its rails
            assert!(
                (got - want).abs() < 0.01,
                "out = {out}, cap = {cap}: {got} vs {want}"
            );
        }
    }
    // Bent on its own, the second rail passes the first 0.96 mm away.
    let (a, b) = (rail(-10.0, 10.0, 0.0), rail(0.0, -5.0, 2.0));
    let opts = RailLoftOptions {
        closed: true,
        cap: true,
        ..RailLoftOptions::new(1e-6)
    };
    match loft_rails(&mut k, &sections, &[&a, &b], &opts) {
        Err(e) => assert!(
            e.to_string()
                .contains("guide rails pass each other round the sections"),
            "{e}"
        ),
        Ok(_) => panic!("rails that pass 0.96 mm apart built"),
    }
}

#[test]
fn a_genuine_quarter_turn_scale_loft_still_builds() {
    let mut k = Kernel::default();
    let triangle = |z, quarter| {
        let points = [(-10.0, -5.0), (10.0, -5.0), (0.0, 10.0)].map(|(x, y)| {
            if quarter {
                Point3::new(-y, x, z)
            } else {
                Point3::new(x, y, z)
            }
        });
        points
            .iter()
            .zip(points.iter().cycle().skip(1))
            .map(|(&a, &b)| line(a, b))
            .collect::<Vec<_>>()
    };
    let (lower, upper) = (triangle(0.0, false), triangle(40.0, true));
    let sections = scale_sections(&lower, &upper);
    let a = line(Point3::new(-10.0, -5.0, 0.0), Point3::new(5.0, -10.0, 40.0));
    let b = line(Point3::new(10.0, -5.0, 0.0), Point3::new(5.0, 10.0, 40.0));
    let opts = RailLoftOptions {
        closed: true,
        cap: true,
        ..RailLoftOptions::new(1e-6)
    };
    let mut made = loft_rails(&mut k, &sections, &[&a, &b], &opts).unwrap();
    // Every vertex follows ((1-f) + i f) times its initial position, genuinely turning
    // through pi/2 with positive scale. Area = 150*((1-f)^2 + f^2), so volume =
    // 150*40*integral_0^1 ((1-f)^2 + f^2) df = 4000 mm^3.
    let got = brep_volume_default(&k, &mut made.skin.brep, 1e-9).unwrap();
    assert!((got - 4000.0).abs() < 1e-6, "{got} vs 4000");
}

#[test]
fn positive_scale_growth_without_passing_is_kept() {
    let mut k = Kernel::default();
    let (lower, upper) = (scale_square(0.0), scale_square(40.0));
    let sections = scale_sections(&lower, &upper);
    let rail = |x| {
        spline(
            2,
            &[
                Point3::new(x, -10.0, 0.0),
                Point3::new(3.0 * x, -30.0, 20.0),
                Point3::new(x, -10.0, 40.0),
            ],
            &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        )
    };
    let (a, b) = (rail(-10.0), rail(10.0));
    let opts = RailLoftOptions {
        closed: true,
        cap: true,
        ..RailLoftOptions::new(1e-6)
    };
    let mut made = loft_rails(&mut k, &sections, &[&a, &b], &opts).unwrap();
    // z = 40 f; the similarity's scale is 1 + 4 f(1-f), always positive.
    // Volume = 16000 integral_0^1 (1 + 4 f(1-f))^2 df = 16000 * 43/15.
    let want = 16000.0 * 43.0 / 15.0;
    let got = brep_volume_default(&k, &mut made.skin.brep, 1e-9).unwrap();
    // At most 160 mm of perimeter over 40 mm of height, perturbed by the 1e-6 mm
    // rail certificate: twice perimeter*height*tolerance is below 0.02 mm^3.
    assert!((got - want).abs() < 0.02, "{got} vs {want}");
}

#[test]
fn a_cancelled_scale_loft_is_stopped_before_refusing_rails() {
    let mut k = Kernel::default();
    let (lower, upper) = (scale_square(0.0), scale_square(40.0));
    let sections = scale_sections(&lower, &upper);
    let a = line(Point3::new(-10.0, -10.0, 0.0), Point3::new(10.0, 0.0, 40.0));
    let b = line(
        Point3::new(10.0, -10.0, 0.0),
        Point3::new(10.0, -10.0, 40.0),
    );
    let token = solidcore::kernel::CancelToken::new();
    token.cancel();
    k.set_cancel_token(token);
    let opts = RailLoftOptions {
        closed: true,
        cap: true,
        ..RailLoftOptions::new(1e-6)
    };
    assert!(matches!(
        loft_rails(&mut k, &sections, &[&a, &b], &opts),
        Err(SolidError::Cancelled { .. })
    ));
}

/// A B-spline curve of `degree` through the control points `points` with the full knots
/// `knots`.
fn spline(degree: usize, points: &[Point3], knots: &[f64]) -> Curve {
    let mut values: Vec<f64> = Vec::new();
    let mut mults: Vec<usize> = Vec::new();
    for &u in knots {
        if values.last() == Some(&u) {
            *mults.last_mut().unwrap() += 1;
        } else {
            values.push(u);
            mults.push(1);
        }
    }
    Curve::from(
        BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree,
            control_points: points,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &mults,
            knots: &values,
            knot_type: KnotType::Unspecified,
            weights: None,
            trim: None,
        })
        .unwrap(),
    )
}

/// A line as a degree-1 B-spline.
fn line(a: Point3, b: Point3) -> Curve {
    spline(1, &[a, b], &[0.0, 0.0, 1.0, 1.0])
}

/// The natural cubic through `points` at chord-length parameters (SolidCraft's sketch
/// spline, `fit_spans`), as its Bézier pieces: each piece's four control points.
fn natural_pieces(points: &[Point3]) -> Vec<[Point3; 4]> {
    let n = points.len() - 1;
    let h: Vec<f64> = points.windows(2).map(|w| w[0].distance(w[1])).collect();
    // second derivatives M (natural: M_0 = M_n = 0), by the tridiagonal system
    let mut m = vec![Vec3::ZERO; n + 1];
    if n >= 2 {
        let size = n - 1;
        let mut diag = vec![0.0; size];
        let mut rhs = vec![Vec3::ZERO; size];
        for i in 1..n {
            diag[i - 1] = 2.0 * (h[i - 1] + h[i]);
            rhs[i - 1] = ((points[i + 1] - points[i]) * (1.0 / h[i])
                - (points[i] - points[i - 1]) * (1.0 / h[i - 1]))
                * 6.0;
        }
        // forward sweep (sub- and super-diagonals h[i])
        for i in 1..size {
            let w = h[i] / diag[i - 1];
            diag[i] -= w * h[i];
            rhs[i] = rhs[i] - rhs[i - 1] * w;
        }
        let mut x = vec![Vec3::ZERO; size];
        x[size - 1] = rhs[size - 1] * (1.0 / diag[size - 1]);
        for i in (0..size - 1).rev() {
            x[i] = (rhs[i] - x[i + 1] * h[i + 1]) * (1.0 / diag[i]);
        }
        m[1..n].copy_from_slice(&x[..n - 1]);
    }
    (0..n)
        .map(|i| {
            let (p0, p3, hi) = (points[i], points[i + 1], h[i]);
            let chord = (p3 - p0) * (1.0 / hi);
            let d0 = chord - (m[i] * 2.0 + m[i + 1]) * (hi / 6.0);
            let d1 = chord + (m[i] + m[i + 1] * 2.0) * (hi / 6.0);
            [p0, p0 + d0 * (hi / 3.0), p3 - d1 * (hi / 3.0), p3]
        })
        .collect()
}

/// The natural cubic through `points` as one B-spline (its pieces joined, knots at the
/// chord-length parameters, each interior one three times).
fn natural(points: &[Point3]) -> Curve {
    let pieces = natural_pieces(points);
    let mut cps = vec![pieces[0][0]];
    let mut knots = vec![0.0; 4];
    let mut t = 0.0;
    for (i, p) in pieces.iter().enumerate() {
        cps.extend_from_slice(&p[1..]);
        t += points[i].distance(points[i + 1]);
        knots.extend([t; 3]);
    }
    knots.push(t);
    spline(3, &cps, &knots)
}

/// Each Bézier piece of the natural cubic through `points` as its own curve on `[0, 1]`.
fn natural_section(points: &[Point3]) -> Vec<Curve> {
    natural_pieces(points)
        .iter()
        .map(|p| spline(3, p, &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]))
        .collect()
}

/// The largest distance from `samples` points along `rail` to the skin's side faces.
fn sampled_off(k: &Kernel, made: &RailedLoft, rail: &Curve, samples: usize) -> f64 {
    let interval = rail.natural_interval();
    let (t0, t1) = (interval.min(), interval.max());
    let mut worst = 0.0_f64;
    for i in 0..=samples {
        let t = t0 + (t1 - t0) * (i as f64) / (samples as f64);
        let q = rail.evaluate_point(k, t).unwrap();
        let d = made
            .skin
            .side_faces
            .iter()
            .filter_map(|&f| {
                let s = made.skin.brep.face(f).unwrap().surface.as_ref()?;
                surface_closest_point(k, s, q)
                    .ok()
                    .map(|c| c.closest.distance)
            })
            .fold(f64::INFINITY, f64::min);
        worst = worst.max(d);
    }
    worst
}

/// A prism tapered by a straight rail: two sections, the second the first scaled 2 about the
/// loft's axis and lifted 10, the rail the straight line through their first corners. Every
/// station's map is the similarity of the frustum, so the skin is the frustum's wall, and the
/// guided edge is the rail itself: certified, and every point of the rail on the skin.
#[test]
fn a_straight_rail_tapering_similar_sections_gives_the_frustum() {
    let mut k = Kernel::default();
    let at = |s: f64, z: f64| {
        [
            Point3::new(s, 0.0, z),
            Point3::new(s, s, z),
            Point3::new(0.0, s, z),
        ]
    };
    let [a0, a1, a2] = at(1.0, 0.0);
    let [b0, b1, b2] = at(2.0, 10.0);
    let lower = [line(a0, a1), line(a1, a2)];
    let upper = [line(b0, b1), line(b1, b2)];
    let sections = [
        RailSection {
            origin: a0,
            normal: Vec3::Z,
            curves: lower.iter().collect(),
        },
        RailSection {
            origin: b0,
            normal: Vec3::Z,
            curves: upper.iter().collect(),
        },
    ];
    let rail = line(a0, b0);
    let opts = RailLoftOptions::new(1e-6);
    let made = loft_rails(&mut k, &sections, &[&rail], &opts).unwrap();
    assert!(made.bounds[0] <= 1e-6, "{:?}", made.bounds);
    let off = sampled_off(&k, &made, &rail, 50);
    assert!(off <= 1e-9, "{off}");
    // the wall's middle corner line: the frustum's, (1 + t, 1 + t, 10 t)
    let corner = line(a1, b1);
    let off = sampled_off(&k, &made, &corner, 50);
    assert!(off <= 1e-9, "{off}");
}

/// The frustum's rail starting 8e-6 off the first section's corner, inside the body's zone
/// tolerance (1e-5) that admits it but past the loft's tolerance (1e-6): the stations are nudged
/// onto the section there, so the skin cannot come nearer the rail than the nudge. The span is
/// held to the tolerance plus the nudge and the loft builds, where before it refined to the wire
/// cap and was refused (#35707). Away from the first section the skin follows the rail.
#[test]
fn a_rail_admitted_off_a_section_by_more_than_the_tolerance_still_builds() {
    let mut k = Kernel::default();
    let at = |s: f64, z: f64| {
        [
            Point3::new(s, 0.0, z),
            Point3::new(s, s, z),
            Point3::new(0.0, s, z),
        ]
    };
    let [a0, a1, a2] = at(1.0, 0.0);
    let [b0, b1, b2] = at(2.0, 10.0);
    let lower = [line(a0, a1), line(a1, a2)];
    let upper = [line(b0, b1), line(b1, b2)];
    let sections = [
        RailSection {
            origin: a0,
            normal: Vec3::Z,
            curves: lower.iter().collect(),
        },
        RailSection {
            origin: b0,
            normal: Vec3::Z,
            curves: upper.iter().collect(),
        },
    ];
    let off = 8e-6;
    let rail = line(Point3::new(1.0 + off, 0.0, 0.0), b0);
    let opts = RailLoftOptions::new(1e-6);
    let made = loft_rails(&mut k, &sections, &[&rail], &opts).unwrap();
    assert!(made.bounds[0] <= 1e-6 + off + 1e-12, "{:?}", made.bounds);
    let worst = sampled_off(&k, &made, &rail, 50);
    assert!(worst <= 1e-6 + off, "{worst}");
}

/// A loft from a circle of radius `radii[0]` to one of radius `radii[1]`, `height` above it, along
/// three S-shaped rails that start `off` outside the lower one, certified to `tolerance`: per rail
/// the bound proved and the most the rail was found off the skin. A rail leaves the lower circle
/// `lean` outward for each 0.325 of the height, and comes to the upper one so.
fn circles_along_rails_off_the_first(
    radii: [f64; 2],
    height: f64,
    lean: f64,
    off: f64,
    tolerance: f64,
) -> Vec<(f64, f64)> {
    let circle = |r: f64, z: f64| -> Vec<Point3> {
        (0..=6_u32)
            .map(|i| {
                let a = std::f64::consts::TAU * f64::from(i) / 6.0;
                Point3::new(r * det::cos(a), r * det::sin(a), z)
            })
            .collect()
    };
    let (lower_pts, upper_pts) = (circle(radii[0], 0.0), circle(radii[1], height));
    let (lower, upper) = (natural_section(&lower_pts), natural_section(&upper_pts));
    let sections = [
        RailSection {
            origin: Point3::ZERO,
            normal: Vec3::Z,
            curves: lower.iter().collect(),
        },
        RailSection {
            origin: Point3::new(0.0, 0.0, height),
            normal: Vec3::Z,
            curves: upper.iter().collect(),
        },
    ];
    let up = Vec3::Z * (0.325 * height);
    let rails: Vec<Curve> = [0, 2, 4]
        .iter()
        .map(|&i| {
            let (a, b) = (lower_pts[i], upper_pts[i]);
            let out = (a - Point3::ZERO) * (1.0 / radii[0]);
            spline(
                3,
                &[a + out * off, a + out * lean + up, b - out * lean - up, b],
                &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            )
        })
        .collect();
    let rail_refs: Vec<&Curve> = rails.iter().collect();
    let mut k = Kernel::default();
    let made = loft_rails(
        &mut k,
        &sections,
        &rail_refs,
        &RailLoftOptions::new(tolerance),
    )
    .unwrap();
    rails
        .iter()
        .zip(&made.bounds)
        .map(|(rail, bound)| (*bound, sampled_off(&k, &made, rail, 50)))
        .collect()
}

/// Rails that start off the first section by less than the loft's tolerance: enough stations bring
/// the skin within the tolerance, so it alone holds and no nudge is added to it (#35707). A lower
/// circle of radius 10 and an upper one of radius 6, 40 above it, with three S-shaped rails that
/// start 0.3, 0.6 and 0.95 of the tolerance outside the lower one. A loft whose rails lie on both
/// sections is certified the same way, so its bounds are the measure of what each keeps.
#[test]
fn rails_off_a_section_by_less_than_the_tolerance_keep_it() {
    let tolerance = 4e-3;
    for part in [0.0, 0.3, 0.6, 0.95] {
        let held =
            circles_along_rails_off_the_first([10.0, 6.0], 40.0, 3.0, part * tolerance, tolerance);
        for (bound, off) in held {
            assert!(
                bound <= tolerance && off <= tolerance,
                "{part}: {bound}, {off}"
            );
        }
    }
}

/// A flared loft, radius 1 to 4 over a height of 1, its rails leaving the lower circle 1.2 outward for
/// 0.325 up: a rail that starts `d` outside the circle is only 0.26 d from the wall
/// (0.325 / hypot(1.2, 0.325)). Up to nearly four times the tolerance the tolerance alone can hold, and
/// then it does: the nudge is added only to a loft that is refused without it (#35707). The rails start
/// up to 9.6e-6 off, within the body's 1e-5 that lets them in.
#[test]
fn rails_off_a_flared_section_by_more_than_the_tolerance_keep_it_where_they_can() {
    let tolerance = 4e-6;
    for part in [1.05, 1.5, 2.0, 2.4] {
        let held =
            circles_along_rails_off_the_first([1.0, 4.0], 1.0, 1.2, part * tolerance, tolerance);
        for (bound, off) in held {
            assert!(
                bound <= tolerance && off <= tolerance,
                "{part}: {bound}, {off}"
            );
        }
    }
}

/// The rectangle and trapezoid lie on perpendicular planes. Their corresponding
/// corners interpolate to nonplanar closed wires, which are valid skin sections.
/// At x in [-2, 2], the YZ area is (20 * (22.5 + 1.25*x) - 10^2) / 2:
/// the outer triangle less the inner triangle. Integrating over x gives 700 mm^3.
#[test]
fn perpendicular_sections_with_a_guide_can_have_nonplanar_interior_wires() {
    let mut k = Kernel::default();
    let first = [
        Point3::new(-2.0, 0.0, 10.0),
        Point3::new(2.0, 0.0, 10.0),
        Point3::new(2.0, 0.0, 20.0),
        Point3::new(-2.0, 0.0, 20.0),
    ];
    let last = [
        Point3::new(-2.0, 10.0, 0.0),
        Point3::new(2.0, 10.0, 0.0),
        Point3::new(2.0, 25.0, 0.0),
        Point3::new(-2.0, 20.0, 0.0),
    ];
    let wire = |points: &[Point3; 4]| {
        points
            .iter()
            .zip(points.iter().cycle().skip(1))
            .map(|(&a, &b)| line(a, b))
            .collect::<Vec<_>>()
    };
    let lower = wire(&first);
    let upper = wire(&last);
    let sections = [
        RailSection {
            origin: Point3::ZERO,
            normal: -Vec3::Y,
            curves: lower.iter().collect(),
        },
        RailSection {
            origin: Point3::ZERO,
            normal: Vec3::Z,
            curves: upper.iter().collect(),
        },
    ];
    let rail = line(Point3::new(0.0, 0.0, 10.0), Point3::new(0.0, 10.0, 0.0));
    let mut opts = RailLoftOptions::new(1e-6);
    opts.fit = RailFit::Stretch;
    opts.closed = true;
    opts.cap = true;
    let mut made = loft_rails(&mut k, &sections, &[&rail], &opts).unwrap();
    assert!(made.bounds.iter().all(|&b| b <= 1e-6));
    assert!(solidcore::topology::brep::is_outward_solid(&mut k, &mut made.skin.brep).unwrap());
    let volume = brep_volume_default(&k, &mut made.skin.brep, 1e-9).unwrap();
    assert!((volume - 700.0).abs() < 1e-6, "volume {volume} vs 700");
}

/// The hull side of #3140 (the case its first comment gives): keel and sheer sections, stem and transom rails, each a
/// natural cubic through its points (mm). SolidCraft's even fill of 15 stations per span left
/// the bow edge up to 2.65 mm off the stem in the forefoot's hook, against its own tolerance
/// of 1e-4 of the diagonal (about 1 mm). Here every guided edge is certified within that
/// tolerance, and sampled along each rail the skin is within it.
#[test]
fn a_hull_side_follows_its_stem_and_transom_within_the_tolerance() {
    let mut k = Kernel::default();
    let keel = natural_section(&[
        Point3::new(0.0, 0.0, -160.0),
        Point3::new(4880.0, 0.0, -600.0),
        Point3::new(10000.0, 0.0, 0.0),
    ]);
    let sheer = natural_section(&[
        Point3::new(0.0, 40.0, 1200.0),
        Point3::new(5000.0, 1650.0, 1200.0),
        Point3::new(10000.0, 1500.0, 1200.0),
    ]);
    let stem = natural(&[
        Point3::new(0.0, 40.0, 1200.0),
        Point3::new(0.0, 45.373_332_545_769_244, -62.868_622_627_622_926),
        Point3::new(0.0, 17.293_450_399_707_694, -155.245_265_955_680_08),
        Point3::new(0.0, 0.0, -160.0),
    ]);
    let transom = natural(&[
        Point3::new(10000.0, 0.0, 0.0),
        Point3::new(10000.0, 1_377.264_719_438_087_5, 394.831_623_162_362_3),
        Point3::new(10000.0, 1500.0, 1200.0),
    ]);
    let sections = [
        RailSection {
            origin: Point3::ZERO,
            normal: Vec3::Y,
            curves: keel.iter().collect(),
        },
        RailSection {
            origin: Point3::new(0.0, 0.0, 1200.0),
            normal: Vec3::Z,
            curves: sheer.iter().collect(),
        },
    ];
    // SolidCraft's tolerance: 1e-4 of the sections' control points' diagonal
    let mut lo = Point3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
    let mut hi = Point3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    for c in keel.iter().chain(&sheer) {
        for p in c.b_spline_base().unwrap().control_polygon().unwrap().0 {
            lo = Point3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
            hi = Point3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
        }
    }
    let tol = (lo.distance(hi) * 1e-4).max(1e-6);
    let mut opts = RailLoftOptions::new(tol);
    opts.max_wires = 33;
    let made = loft_rails(&mut k, &sections, &[&stem, &transom], &opts).unwrap();
    println!(
        "RES hull: tol {tol}, wires {}, bounds {:?}",
        made.wires, made.bounds
    );
    // sampled along each rail first: what the skin does, whatever was certified
    for (name, rail) in [("stem", &stem), ("transom", &transom)] {
        let off = sampled_off(&k, &made, rail, 400);
        println!("RES hull {name}: sampled {off}");
        assert!(
            off <= tol,
            "{name}: the skin is {off} off its rail, past {tol}"
        );
    }
    for b in &made.bounds {
        assert!(*b <= tol, "certified {b} against {tol}");
    }
}

/// Asked tighter than the wires allowed can certify, the loft is refused naming the bound it
/// reached, the tolerance and the wires.
#[test]
fn a_rail_loft_past_its_wires_names_the_bound_reached() {
    let mut k = Kernel::default();
    let keel = natural_section(&[
        Point3::new(0.0, 0.0, -160.0),
        Point3::new(4880.0, 0.0, -600.0),
        Point3::new(10000.0, 0.0, 0.0),
    ]);
    let sheer = natural_section(&[
        Point3::new(0.0, 40.0, 1200.0),
        Point3::new(5000.0, 1650.0, 1200.0),
        Point3::new(10000.0, 1500.0, 1200.0),
    ]);
    let stem = natural(&[
        Point3::new(0.0, 40.0, 1200.0),
        Point3::new(0.0, 45.373_332_545_769_244, -62.868_622_627_622_926),
        Point3::new(0.0, 17.293_450_399_707_694, -155.245_265_955_680_08),
        Point3::new(0.0, 0.0, -160.0),
    ]);
    let sections = [
        RailSection {
            origin: Point3::ZERO,
            normal: Vec3::Y,
            curves: keel.iter().collect(),
        },
        RailSection {
            origin: Point3::new(0.0, 0.0, 1200.0),
            normal: Vec3::Z,
            curves: sheer.iter().collect(),
        },
    ];
    let mut opts = RailLoftOptions::new(1e-3);
    opts.max_wires = 5;
    match loft_rails(&mut k, &sections, &[&stem], &opts) {
        Err(SolidError::Failed(f)) => match f.reason {
            Reason::Sweep(SweepFailure::RailPastStationCap {
                asked,
                reached,
                wires,
            }) => {
                assert_eq!(asked, 1e-3);
                assert!(reached > asked, "{reached}");
                assert!(wires <= 5, "{wires}");
            }
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    }
}

/// The refusals the loft names.
#[test]
fn malformed_rail_lofts_are_refused() {
    let mut k = Kernel::default();
    let a = line(Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0));
    let b = line(Point3::new(0.0, 0.0, 5.0), Point3::new(1.0, 0.0, 5.0));
    let sections = [
        RailSection {
            origin: Point3::ZERO,
            normal: Vec3::Z,
            curves: vec![&a],
        },
        RailSection {
            origin: Point3::new(0.0, 0.0, 5.0),
            normal: Vec3::Z,
            curves: vec![&b],
        },
    ];
    let rail = line(Point3::ZERO, Point3::new(0.0, 0.0, 5.0));
    let invalid = |r: solidcore::Result<RailedLoft>, why: &str| match r {
        Err(SolidError::InvalidInput { reason, .. }) => {
            assert!(reason.starts_with(why), "{reason:?} is not {why:?}");
        }
        other => panic!("{other:?}: expected {why:?}"),
    };
    // a tolerance not positive
    invalid(
        loft_rails(&mut k, &sections, &[&rail], &RailLoftOptions::new(0.0)),
        "a railed loft's tolerance is finite and positive",
    );
    // no rail, seventeen rails
    invalid(
        loft_rails(&mut k, &sections, &[], &RailLoftOptions::new(1e-6)),
        "a loft takes 1 to 16 guide rails",
    );
    invalid(
        loft_rails(&mut k, &sections, &[&rail; 17], &RailLoftOptions::new(1e-6)),
        "a loft takes 1 to 16 guide rails",
    );
    // three rails, two of them at one point of the sections
    invalid(
        loft_rails(
            &mut k,
            &sections,
            &[&rail, &rail, &rail],
            &RailLoftOptions::new(1e-6),
        ),
        "the guide rails meet a section at the same point",
    );
    // one section
    invalid(
        loft_rails(
            &mut k,
            &sections[..1],
            &[&rail],
            &RailLoftOptions::new(1e-6),
        ),
        "a railed loft runs through 2 to 100 sections",
    );
    // a rail crossing a section's plane away from its curves
    let away = line(Point3::new(0.5, 3.0, 0.0), Point3::new(0.5, 3.0, 5.0));
    invalid(
        loft_rails(&mut k, &sections, &[&away], &RailLoftOptions::new(1e-6)),
        "a guide rail crosses a section's plane away from its curves",
    );
    // two rails at one point of the sections
    invalid(
        loft_rails(
            &mut k,
            &sections,
            &[&rail, &rail],
            &RailLoftOptions::new(1e-6),
        ),
        "the two guide rails meet a section at the same point",
    );
    // three rails, one crossing a section's plane away from its curves
    let second = line(Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 0.0, 5.0));
    invalid(
        loft_rails(
            &mut k,
            &sections,
            &[&rail, &second, &away],
            &RailLoftOptions::new(1e-6),
        ),
        "a guide rail crosses a section's plane away from its curves",
    );
}

/// Four rails bulge the sides of a square-to-square loft out between its corners: each guided
/// edge is certified within the tolerance of its rail, and the skin passes through every rail's
/// bulge (the straight sides of a plain loft between the corners would not).
#[test]
fn four_rails_bulge_the_sides_of_a_square_loft_through_their_bulges() {
    let mut k = Kernel::default();
    let square = |z: f64| {
        [
            Point3::new(1.0, -1.0, z),
            Point3::new(1.0, 1.0, z),
            Point3::new(-1.0, 1.0, z),
            Point3::new(-1.0, -1.0, z),
        ]
    };
    let [a0, a1, a2, a3] = square(0.0);
    let [b0, b1, b2, b3] = square(10.0);
    let lower = [line(a0, a1), line(a1, a2), line(a2, a3), line(a3, a0)];
    let upper = [line(b0, b1), line(b1, b2), line(b2, b3), line(b3, b0)];
    let sections = [
        RailSection {
            origin: Point3::ZERO,
            normal: Vec3::Z,
            curves: lower.iter().collect(),
        },
        RailSection {
            origin: Point3::new(0.0, 0.0, 10.0),
            normal: Vec3::Z,
            curves: upper.iter().collect(),
        },
    ];
    // each corner's rail bulges out through (1.5 x, 1.5 y, 5)
    let bulge = |a: Point3, b: Point3| natural(&[a, Point3::new(1.5 * a.x, 1.5 * a.y, 5.0), b]);
    let rails = [bulge(a0, b0), bulge(a1, b1), bulge(a2, b2), bulge(a3, b3)];
    let rail_refs: Vec<&Curve> = rails.iter().collect();
    let opts = RailLoftOptions::new(1e-3);
    let made = loft_rails(&mut k, &sections, &rail_refs, &opts).unwrap();
    assert_eq!(made.bounds.len(), 4, "{:?}", made.bounds);
    for (rail, bound) in rails.iter().zip(&made.bounds) {
        assert!(*bound <= 1e-3, "{:?}", made.bounds);
        let off = sampled_off(&k, &made, rail, 50);
        assert!(off <= 1e-3, "{off}");
    }
}

/// #25084: the fuselage of SolidCraft's engine test
/// `a_fuselage_lofted_along_four_rails_can_be_shelled` (#12188) with each ellipse given as one
/// closed curve, as a sketch's ellipse is: a rational
/// quadratic of four quarter arcs, starting at the end of its major axis. Four rails, each a
/// natural cubic through its fit points, run along the top, the bottom and both sides. The side
/// rail at +y runs through the first ellipse's start and a little round from the others' (about
/// 7 and 30 degrees), so it runs beside the seam of the loft's one closed wall, its points found
/// on either side of it. Each guided edge is certified within the tolerance, and sampled along
/// each rail the skin is within it.
#[test]
fn a_fuselage_of_one_curve_ellipses_follows_a_rail_beside_its_seam() {
    let mut k = Kernel::default();
    // the ellipse in the plane x, centred at height z, semi-axes a along y and b along z
    let ellipse = |x: f64, z: f64, a: f64, b: f64| {
        let unit = [
            (1.0, 0.0),
            (1.0, 1.0),
            (0.0, 1.0),
            (-1.0, 1.0),
            (-1.0, 0.0),
            (-1.0, -1.0),
            (0.0, -1.0),
            (1.0, -1.0),
            (1.0, 0.0),
        ];
        let points: Vec<Point3> = unit
            .iter()
            .map(|&(u, v)| Point3::new(x, a * u, z + b * v))
            .collect();
        let w = std::f64::consts::FRAC_1_SQRT_2;
        rational(
            2,
            &points,
            &[1.0, w, 1.0, w, 1.0, w, 1.0, w, 1.0],
            &[
                0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0,
            ],
        )
    };
    let at = [
        (30.0, 0.0, 22.0, 20.0),
        (150.0, 5.0, 40.0, 40.0),
        (380.0, 5.0, 10.0, 10.0),
    ];
    let curves: Vec<Curve> = at.iter().map(|&(x, z, a, b)| ellipse(x, z, a, b)).collect();
    let sections: Vec<RailSection> = at
        .iter()
        .zip(&curves)
        .map(|(&(x, _, _, _), c)| RailSection {
            origin: Point3::new(x, 0.0, 0.0),
            normal: Vec3::X,
            curves: vec![c],
        })
        .collect();
    let in_xz = |p: &[(f64, f64)]| -> Vec<Point3> {
        p.iter().map(|&(x, z)| Point3::new(x, 0.0, z)).collect()
    };
    let in_xy = |p: &[(f64, f64)]| -> Vec<Point3> {
        p.iter().map(|&(x, y)| Point3::new(x, y, 0.0)).collect()
    };
    let rails = [
        natural(&in_xz(&[
            (30.0, 20.0),
            (80.0, 42.0),
            (150.0, 45.0),
            (260.0, 35.0),
            (380.0, 15.0),
        ])),
        natural(&in_xz(&[
            (30.0, -20.0),
            (90.0, -38.0),
            (150.0, -35.0),
            (270.0, -15.0),
            (380.0, -5.0),
        ])),
        natural(&in_xy(&[
            (30.0, 22.0),
            (90.0, 40.0),
            (150.0, 39.68626966596886),
            (260.0, 26.0),
            (380.0, 8.660254037844386),
        ])),
        natural(&in_xy(&[
            (30.0, -22.0),
            (90.0, -40.0),
            (150.0, -39.68626966596886),
            (260.0, -26.0),
            (380.0, -8.660254037844386),
        ])),
    ];
    let rail_refs: Vec<&Curve> = rails.iter().collect();
    let tol = 0.05;
    let opts = RailLoftOptions {
        closed: true,
        cap: true,
        ..RailLoftOptions::new(tol)
    };
    let mut made = loft_rails(&mut k, &sections, &rail_refs, &opts).unwrap();
    assert_eq!(
        made.skin.side_faces.len(),
        1,
        "one curve per section, one wall"
    );
    assert_eq!(made.bounds.len(), 4, "{:?}", made.bounds);
    for (rail, bound) in rails.iter().zip(&made.bounds) {
        assert!(*bound <= tol, "{:?}", made.bounds);
        let off = sampled_off(&k, &made, rail, 50);
        assert!(off <= tol, "{off}");
    }
    // closed and capped: one wall and two end caps make a solid
    assert!(solidcore::topology::brep::is_outward_solid(&mut k, &mut made.skin.brep).unwrap());
}

/// Six rails round a circle-to-circle frustum, each from a point of the lower circle to the
/// point above it on the upper circle (twice the radius): straight rails along the frustum's
/// wall, every guided edge certified and on the skin.
#[test]
fn six_rails_round_a_circle_to_circle_frustum_stay_on_the_skin() {
    let mut k = Kernel::default();
    let circle = |r: f64, z: f64| -> Vec<Point3> {
        (0..=6_u32)
            .map(|i| {
                let a = std::f64::consts::TAU * f64::from(i) / 6.0;
                Point3::new(r * det::cos(a), r * det::sin(a), z)
            })
            .collect()
    };
    let lower_pts = circle(5.0, 0.0);
    let upper_pts = circle(10.0, 10.0);
    let lower = natural_section(&lower_pts);
    let upper = natural_section(&upper_pts);
    let sections = [
        RailSection {
            origin: Point3::ZERO,
            normal: Vec3::Z,
            curves: lower.iter().collect(),
        },
        RailSection {
            origin: Point3::new(0.0, 0.0, 10.0),
            normal: Vec3::Z,
            curves: upper.iter().collect(),
        },
    ];
    let rails: Vec<Curve> = lower_pts
        .iter()
        .zip(&upper_pts)
        .take(6)
        .map(|(a, b)| line(*a, *b))
        .collect();
    let rail_refs: Vec<&Curve> = rails.iter().collect();
    let opts = RailLoftOptions::new(1e-6);
    let made = loft_rails(&mut k, &sections, &rail_refs, &opts).unwrap();
    assert_eq!(made.bounds.len(), 6, "{:?}", made.bounds);
    for (rail, bound) in rails.iter().zip(&made.bounds) {
        assert!(*bound <= 1e-6, "{:?}", made.bounds);
        let off = sampled_off(&k, &made, rail, 50);
        assert!(off <= 1e-6, "{off}");
    }
}

/// Eleven rails guide a loft between two matching quarter-arc sections, each one cubic span (the
/// lower at radius 5, the upper at radius 10, twice as high), the rails from the arcs' points at
/// the same parameters: straight along the wall, except the middle one, which bulges out between
/// the sections. Each section has as many points as rails, so the warp's solve must hold.
#[test]
fn eleven_rails_on_quarter_arcs_with_one_bulging_stay_on_the_skin() {
    const KAPPA: f64 = 0.552_284_749_8;
    let mut k = Kernel::default();
    // the quarter arc of radius r at height z as one cubic Bezier, and its point at t
    let arc = |r: f64, z: f64| -> [Point3; 4] {
        [
            Point3::new(r, 0.0, z),
            Point3::new(r, KAPPA * r, z),
            Point3::new(KAPPA * r, r, z),
            Point3::new(0.0, r, z),
        ]
    };
    let at = |p: &[Point3; 4], t: f64| {
        let s = 1.0 - t;
        let (a, b, c, d) = (s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t);
        p[0] * a + p[1] * b + p[2] * c + p[3] * d
    };
    let lower_pts = arc(5.0, 0.0);
    let upper_pts = arc(10.0, 10.0);
    let lower = [spline(
        3,
        &lower_pts,
        &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
    )];
    let upper = [spline(
        3,
        &upper_pts,
        &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
    )];
    let sections = [
        RailSection {
            origin: Point3::ZERO,
            normal: Vec3::Z,
            curves: lower.iter().collect(),
        },
        RailSection {
            origin: Point3::new(0.0, 0.0, 10.0),
            normal: Vec3::Z,
            curves: upper.iter().collect(),
        },
    ];
    let rails: Vec<Curve> = (0..=10_u32)
        .map(|i| {
            let t = f64::from(i) / 10.0;
            let (a, b) = (at(&lower_pts, t), at(&upper_pts, t));
            if i == 5 {
                let mid = Point3::new(1.3 * (a.x + b.x) / 2.0, 1.3 * (a.y + b.y) / 2.0, 5.0);
                natural(&[a, mid, b])
            } else {
                line(a, b)
            }
        })
        .collect();
    let rail_refs: Vec<&Curve> = rails.iter().collect();
    let opts = RailLoftOptions::new(1e-3);
    let made = loft_rails(&mut k, &sections, &rail_refs, &opts).unwrap();
    assert_eq!(made.bounds.len(), 11, "{:?}", made.bounds);
    for (rail, bound) in rails.iter().zip(&made.bounds) {
        assert!(*bound <= 1e-3, "{:?}", made.bounds);
        let off = sampled_off(&k, &made, rail, 50);
        assert!(off <= 1e-3, "{off}");
    }
}

/// Sixteen rails, the most a loft takes, guide a loft between two quarter-arc sections, each
/// one cubic span (the lower at radius 5, the upper at radius 10, twice as high): one rail per
/// point of each arc, straight along the wall, except the middle one, which bulges out between
/// the sections. Each section is a single span, so the warp must move sixteen points through
/// only the control points one span has.
#[test]
fn sixteen_rails_on_single_span_arcs_with_one_bulging_stay_on_the_skin() {
    const KAPPA: f64 = 0.552_284_749_8;
    let mut k = Kernel::default();
    let arc = |r: f64, z: f64| -> [Point3; 4] {
        [
            Point3::new(r, 0.0, z),
            Point3::new(r, KAPPA * r, z),
            Point3::new(KAPPA * r, r, z),
            Point3::new(0.0, r, z),
        ]
    };
    let at = |p: &[Point3; 4], t: f64| {
        let s = 1.0 - t;
        let (a, b, c, d) = (s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t);
        p[0] * a + p[1] * b + p[2] * c + p[3] * d
    };
    let lower_pts = arc(5.0, 0.0);
    let upper_pts = arc(10.0, 10.0);
    let lower = [spline(
        3,
        &lower_pts,
        &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
    )];
    let upper = [spline(
        3,
        &upper_pts,
        &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
    )];
    let sections = [
        RailSection {
            origin: Point3::ZERO,
            normal: Vec3::Z,
            curves: lower.iter().collect(),
        },
        RailSection {
            origin: Point3::new(0.0, 0.0, 10.0),
            normal: Vec3::Z,
            curves: upper.iter().collect(),
        },
    ];
    let rails: Vec<Curve> = (0..=15_u32)
        .map(|i| {
            let t = f64::from(i) / 15.0;
            let (a, b) = (at(&lower_pts, t), at(&upper_pts, t));
            if i == 8 {
                let mid = Point3::new(1.3 * (a.x + b.x) / 2.0, 1.3 * (a.y + b.y) / 2.0, 5.0);
                natural(&[a, mid, b])
            } else {
                line(a, b)
            }
        })
        .collect();
    let rail_refs: Vec<&Curve> = rails.iter().collect();
    let opts = RailLoftOptions::new(1e-3);
    let made = loft_rails(&mut k, &sections, &rail_refs, &opts).unwrap();
    assert_eq!(made.bounds.len(), 16, "{:?}", made.bounds);
    for (rail, bound) in rails.iter().zip(&made.bounds) {
        assert!(*bound <= 1e-3, "{:?}", made.bounds);
        let off = sampled_off(&k, &made, rail, 6);
        assert!(off <= 1e-3, "{off}");
    }
}

/// A B-spline curve of `degree` through `points` with `weights` (rational) and the full knots.
fn rational(degree: usize, points: &[Point3], weights: &[f64], knots: &[f64]) -> Curve {
    let mut values: Vec<f64> = Vec::new();
    let mut mults: Vec<usize> = Vec::new();
    for &u in knots {
        if values.last() == Some(&u) {
            *mults.last_mut().unwrap() += 1;
        } else {
            values.push(u);
            mults.push(1);
        }
    }
    Curve::from(
        BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree,
            control_points: points,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &mults,
            knots: &values,
            knot_type: KnotType::Unspecified,
            weights: Some(weights),
            trim: None,
        })
        .unwrap(),
    )
}

/// The quarter arc of radius 10 from (10, 0) to (0, 10) at height `z`: a rational quadratic.
fn quarter_arc(z: f64) -> Curve {
    rational(
        2,
        &[
            Point3::new(10.0, 0.0, z),
            Point3::new(10.0, 10.0, z),
            Point3::new(0.0, 10.0, z),
        ],
        &[1.0, std::f64::consts::FRAC_1_SQRT_2, 1.0],
        &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
    )
}

/// The chord of `quarter_arc` at height `z` as a non-rational quadratic: its control points
/// are collinear, so it is the same straight line.
fn straight_form(z: f64) -> Curve {
    spline(
        2,
        &[
            Point3::new(10.0, 0.0, z),
            Point3::new(5.0, 5.0, z),
            Point3::new(0.0, 10.0, z),
        ],
        &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
    )
}

/// Three rails from the ends and the middle of the chord at z = 0 to the arc's ends and middle
/// at z = 40.
fn three_rails_chord_to_arc() -> [Curve; 3] {
    let r = 10.0 * std::f64::consts::FRAC_1_SQRT_2;
    [
        line(Point3::new(10.0, 0.0, 0.0), Point3::new(10.0, 0.0, 40.0)),
        line(Point3::new(0.0, 10.0, 0.0), Point3::new(0.0, 10.0, 40.0)),
        line(Point3::new(5.0, 5.0, 0.0), Point3::new(r, r, 40.0)),
    ]
}

/// A line section (its straight form, collinear control points) against an arc section under
/// three rails: the line takes the arc's weights and the loft is built, the rails certified.
#[test]
fn a_line_section_takes_an_arc_sections_weights_under_three_rails() {
    let mut k = Kernel::default();
    let lower = [straight_form(0.0)];
    let upper = [quarter_arc(40.0)];
    let sections = [
        RailSection {
            origin: Point3::ZERO,
            normal: Vec3::Z,
            curves: lower.iter().collect(),
        },
        RailSection {
            origin: Point3::new(0.0, 0.0, 40.0),
            normal: Vec3::Z,
            curves: upper.iter().collect(),
        },
    ];
    let rails = three_rails_chord_to_arc();
    let refs: Vec<&Curve> = rails.iter().collect();
    let made = loft_rails(&mut k, &sections, &refs, &RailLoftOptions::new(1e-6)).unwrap();
    assert!(made.bounds.iter().all(|b| *b <= 1e-6), "{:?}", made.bounds);
}

/// A quadratic whose control points are off a line, against the same arc under three rails: both
/// are put over the arc's denominator, so the loft runs through each as it is drawn. Given the
/// arc's weights instead, the quadratic would be the arc, whose middle is
/// `sqrt(2) (7.5 - 10 / sqrt(2)) = 0.61` off its own middle (7.5, 7.5).
#[test]
fn a_bent_curve_against_an_arc_stays_as_drawn_under_three_rails() {
    let mut k = Kernel::default();
    let lower = [spline(
        2,
        &[
            Point3::new(10.0, 0.0, 0.0),
            Point3::new(10.0, 10.0, 0.0),
            Point3::new(0.0, 10.0, 0.0),
        ],
        &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
    )];
    let upper = [quarter_arc(40.0)];
    let sections = [
        RailSection {
            origin: Point3::ZERO,
            normal: Vec3::Z,
            curves: lower.iter().collect(),
        },
        RailSection {
            origin: Point3::new(0.0, 0.0, 40.0),
            normal: Vec3::Z,
            curves: upper.iter().collect(),
        },
    ];
    let [first, last, _] = three_rails_chord_to_arc();
    let r = 10.0 * std::f64::consts::FRAC_1_SQRT_2;
    let middle = line(Point3::new(7.5, 7.5, 0.0), Point3::new(r, r, 40.0));
    let refs = [&first, &last, &middle];
    let made = loft_rails(&mut k, &sections, &refs, &RailLoftOptions::new(1e-6)).unwrap();
    assert!(made.bounds.iter().all(|b| *b <= 1e-6), "{:?}", made.bounds);
    for drawn in lower.iter().chain(&upper) {
        let off = sampled_off(&k, &made, drawn, 20);
        assert!(off <= 1e-9, "{off}");
    }
}

/// Three conics on one control polygon with the middle weights 0.7, 0.7 + 1.5e-9 and 10, under
/// three rails. The first two weights are the same to within the pairing's 1e-9 relative, but the
/// third section's weights multiply what differs, so they must not count as one denominator. A
/// conic's middle lies at 5 (1 + 2 w) / (1 + w) in x and in y, where the third rail passes.
/// That rail bends, so the skin follows it to 2e-5 only; the sections it holds as drawn.
#[test]
fn conics_with_nearly_the_same_weight_beside_a_heavy_one_build_under_three_rails() {
    let mut k = Kernel::default();
    let weights = [0.7, 0.7 + 1.5e-9, 10.0];
    let heights = [0.0, 20.0, 40.0];
    let drawn: Vec<Curve> = (0..3)
        .map(|i| {
            rational(
                2,
                &[
                    Point3::new(10.0, 0.0, heights[i]),
                    Point3::new(10.0, 10.0, heights[i]),
                    Point3::new(0.0, 10.0, heights[i]),
                ],
                &[1.0, weights[i], 1.0],
                &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            )
        })
        .collect();
    let sections: Vec<RailSection<'_>> = drawn
        .iter()
        .zip(heights)
        .map(|(c, z)| RailSection {
            origin: Point3::new(0.0, 0.0, z),
            normal: Vec3::Z,
            curves: vec![c],
        })
        .collect();
    let middles: Vec<Point3> = weights
        .iter()
        .zip(heights)
        .map(|(w, z)| {
            let at = 5.0 * (1.0 + 2.0 * w) / (1.0 + w);
            Point3::new(at, at, z)
        })
        .collect();
    let between = middles[1] * 2.0 - (middles[0] + middles[2]) * 0.5;
    let rails = [
        line(Point3::new(10.0, 0.0, 0.0), Point3::new(10.0, 0.0, 40.0)),
        line(Point3::new(0.0, 10.0, 0.0), Point3::new(0.0, 10.0, 40.0)),
        spline(
            2,
            &[middles[0], between, middles[2]],
            &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        ),
    ];
    let refs: Vec<&Curve> = rails.iter().collect();
    let made = loft_rails(&mut k, &sections, &refs, &RailLoftOptions::new(2e-5)).unwrap();
    assert!(made.bounds.iter().all(|b| *b <= 2e-5), "{:?}", made.bounds);
    for c in &drawn {
        let off = sampled_off(&k, &made, c, 20);
        assert!(off <= 1e-7, "{off}");
    }
}

/// Three sections whose curves pair within solidcore's `1e-9` relative (an interior knot at 0.5
/// in the middle one, 1e-10 above it in the others) under three rails: refining each curve alone
/// gives the first and last one more control point than the middle one, and the loft then reads
/// a control point the middle section lacks. The column must refine to the same knots, so the
/// loft builds.
#[test]
fn a_column_whose_curves_pair_within_the_tolerance_builds_under_three_rails() {
    let mut k = Kernel::default();
    let bent = |z: f64| {
        [
            Point3::new(10.0, 0.0, z),
            Point3::new(0.0, 10.0, z),
            Point3::new(-10.0, 0.0, z),
        ]
    };
    let first = [spline(1, &bent(0.0), &[0.0, 0.0, 0.5 + 1e-10, 1.0, 1.0])];
    let middle = [spline(1, &bent(20.0), &[0.0, 0.0, 0.5, 1.0, 1.0])];
    let last = [spline(1, &bent(40.0), &[0.0, 0.0, 0.5 + 1e-10, 1.0, 1.0])];
    let sections = [
        RailSection {
            origin: Point3::ZERO,
            normal: Vec3::Z,
            curves: first.iter().collect(),
        },
        RailSection {
            origin: Point3::new(0.0, 0.0, 20.0),
            normal: Vec3::Z,
            curves: middle.iter().collect(),
        },
        RailSection {
            origin: Point3::new(0.0, 0.0, 40.0),
            normal: Vec3::Z,
            curves: last.iter().collect(),
        },
    ];
    let rails = [
        line(Point3::new(10.0, 0.0, 0.0), Point3::new(10.0, 0.0, 40.0)),
        line(Point3::new(0.0, 10.0, 0.0), Point3::new(0.0, 10.0, 40.0)),
        line(Point3::new(-10.0, 0.0, 0.0), Point3::new(-10.0, 0.0, 40.0)),
    ];
    let refs: Vec<&Curve> = rails.iter().collect();
    let made = loft_rails(&mut k, &sections, &refs, &RailLoftOptions::new(1e-6)).unwrap();
    assert!(made.bounds.iter().all(|b| *b <= 1e-6), "{:?}", made.bounds);
}

/// Three square sections, each edge a straight line in every section (the middle section's first
/// edge with weights 1 + 1e-10, within the pairing's tolerance), under three rails up three
/// corners: the columns refine together, so the loft builds.
#[test]
fn a_straight_column_with_a_line_within_the_tolerance_builds_under_three_rails() {
    let mut k = Kernel::default();
    let knots = [0.0, 0.0, 1.0, 1.0];
    let corners = |z: f64| {
        [
            Point3::new(10.0, 10.0, z),
            Point3::new(-10.0, 10.0, z),
            Point3::new(-10.0, -10.0, z),
            Point3::new(10.0, -10.0, z),
        ]
    };
    let edges = |z: f64| {
        let c = corners(z);
        [
            line(c[0], c[1]),
            line(c[1], c[2]),
            line(c[2], c[3]),
            line(c[3], c[0]),
        ]
    };
    let first = edges(0.0);
    let c20 = corners(20.0);
    let middle = [
        rational(1, &[c20[0], c20[1]], &[1.0 + 1e-10, 1.0 + 1e-10], &knots),
        line(c20[1], c20[2]),
        line(c20[2], c20[3]),
        line(c20[3], c20[0]),
    ];
    let last = edges(40.0);
    let sections = [
        RailSection {
            origin: Point3::ZERO,
            normal: Vec3::Z,
            curves: first.iter().collect(),
        },
        RailSection {
            origin: Point3::new(0.0, 0.0, 20.0),
            normal: Vec3::Z,
            curves: middle.iter().collect(),
        },
        RailSection {
            origin: Point3::new(0.0, 0.0, 40.0),
            normal: Vec3::Z,
            curves: last.iter().collect(),
        },
    ];
    let c40 = corners(40.0);
    let rails = [
        line(corners(0.0)[0], c40[0]),
        line(corners(0.0)[1], c40[1]),
        line(corners(0.0)[2], c40[2]),
    ];
    let refs: Vec<&Curve> = rails.iter().collect();
    let made = loft_rails(&mut k, &sections, &refs, &RailLoftOptions::new(1e-6)).unwrap();
    assert!(made.bounds.iter().all(|b| *b <= 1e-6), "{:?}", made.bounds);
}

/// Independent diamond sections: a quarter circle replaces a different chord on each.
/// Corner rails meet both sections exactly; line/arc columns have different degrees.
#[test]
fn mixed_line_arc_sections_with_three_and_four_rails() {
    let points = |z| {
        [
            Point3::new(1.0, 0.0, z),
            Point3::new(0.0, 1.0, z),
            Point3::new(-1.0, 0.0, z),
            Point3::new(0.0, -1.0, z),
        ]
    };
    let section = |z, rounded| {
        let pts = points(z);
        (0..4)
            .map(|i| {
                let a = pts[i];
                let b = pts[(i + 1) % 4];
                if i != rounded {
                    return line(a, b);
                }
                Curve::from(
                    BSplineCurve::create_canonical(&CanonicalData {
                        dim: 3,
                        degree: 2,
                        control_points: &[a, Point3::new(a.x + b.x, a.y + b.y, z), b],
                        form: BSplineCurveForm::Unspecified,
                        knot_multiplicities: &[3, 3],
                        knots: &[0.0, 1.0],
                        knot_type: KnotType::Unspecified,
                        weights: Some(&[1.0, det::sqrt(0.5), 1.0]),
                        trim: None,
                    })
                    .unwrap(),
                )
            })
            .collect::<Vec<_>>()
    };
    let lower = section(0.0, 0);
    let upper = section(10.0, 1);
    let sections = [
        RailSection {
            origin: Point3::ZERO,
            normal: Vec3::Z,
            curves: lower.iter().collect(),
        },
        RailSection {
            origin: Point3::new(0.0, 0.0, 10.0),
            normal: Vec3::Z,
            curves: upper.iter().collect(),
        },
    ];
    let rails: Vec<_> = points(0.0)
        .into_iter()
        .zip(points(10.0))
        .map(|(a, b)| line(a, b))
        .collect();
    for count in [3, 4] {
        let mut k = Kernel::default();
        let refs: Vec<_> = rails.iter().take(count).collect();
        let made = loft_rails(&mut k, &sections, &refs, &RailLoftOptions::new(1e-3)).unwrap();
        assert_eq!(made.bounds.len(), count);
        for (rail, bound) in refs.iter().zip(&made.bounds) {
            assert!(*bound <= 1e-3);
            assert!(sampled_off(&k, &made, rail, 50) <= 1e-3);
        }
    }
}

#[test]
fn different_rational_sections_with_three_rails() {
    let points = |z| {
        [
            Point3::new(1.0, 0.0, z),
            Point3::new(0.0, 1.0, z),
            Point3::new(-1.0, 0.0, z),
            Point3::new(0.0, -1.0, z),
        ]
    };
    let section = |z, rounded| {
        let pts = points(z);
        (0..4)
            .map(|i| {
                let a = pts[i];
                let b = pts[(i + 1) % 4];
                if i != rounded {
                    return line(a, b);
                }
                Curve::from(
                    BSplineCurve::create_canonical(&CanonicalData {
                        dim: 3,
                        degree: 2,
                        control_points: &[a, Point3::new(a.x + b.x, a.y + b.y, z), b],
                        form: BSplineCurveForm::Unspecified,
                        knot_multiplicities: &[3, 3],
                        knots: &[0.0, 1.0],
                        knot_type: KnotType::Unspecified,
                        weights: Some(&[1.0, if z == 0.0 { det::sqrt(0.5) } else { 0.8 }, 1.0]),
                        trim: None,
                    })
                    .unwrap(),
                )
            })
            .collect::<Vec<_>>()
    };
    let lower = section(0.0, 0);
    let upper = section(10.0, 0);
    let sections = [
        RailSection {
            origin: Point3::ZERO,
            normal: Vec3::Z,
            curves: lower.iter().collect(),
        },
        RailSection {
            origin: Point3::new(0.0, 0.0, 10.0),
            normal: Vec3::Z,
            curves: upper.iter().collect(),
        },
    ];
    let rails: Vec<_> = points(0.0)
        .into_iter()
        .zip(points(10.0))
        .map(|(a, b)| line(a, b))
        .collect();
    let count = 3;
    let mut k = Kernel::default();
    let refs: Vec<_> = rails.iter().take(count).collect();
    let made = loft_rails(&mut k, &sections, &refs, &RailLoftOptions::new(1e-3)).unwrap();
    assert_eq!(made.bounds.len(), count);
    for (rail, bound) in refs.iter().zip(&made.bounds) {
        assert!(*bound <= 1e-3);
        assert!(sampled_off(&k, &made, rail, 50) <= 1e-3);
    }
}

/// Independent 23-piece profiles with interior rail hits and degree-six rational
/// partners (degree twelve after the common-denominator conversion). The upper
/// profile turns ninety degrees and tilts; the rails join corresponding points.
#[test]
fn tilted_rational_sections_with_three_interior_rails() {
    let transform = |p: Point3| {
        if p.z == 0.0 {
            p
        } else {
            Point3::new(-0.8 * p.y, p.x, p.z + 0.6 * p.y)
        }
    };
    let points = |z| {
        (0..23)
            .map(|i| {
                let angle = f64::from(i) * std::f64::consts::TAU / 23.0;
                Point3::new(10.0 * det::cos(angle), 10.0 * det::sin(angle), z)
            })
            .collect::<Vec<_>>()
    };
    let section = |z, rounded| {
        let pts = points(z);
        (0..23)
            .map(|i| {
                let a = pts[i];
                let b = pts[(i + 1) % 23];
                if i != rounded {
                    return line(transform(a), transform(b));
                }
                let mut curve = BSplineCurve::create_canonical(&CanonicalData {
                    dim: 3,
                    degree: 2,
                    control_points: &[
                        transform(a),
                        transform(Point3::new(0.55 * (a.x + b.x), 0.55 * (a.y + b.y), z)),
                        transform(b),
                    ],
                    form: BSplineCurveForm::Unspecified,
                    knot_multiplicities: &[3, 3],
                    knots: &[0.0, 1.0],
                    knot_type: KnotType::Unspecified,
                    weights: Some(&[1.0, if z == 0.0 { det::sqrt(0.5) } else { 0.8 }, 1.0]),
                    trim: None,
                })
                .unwrap();
                curve.degree_elevate(6).unwrap();
                Curve::from(curve)
            })
            .collect::<Vec<_>>()
    };
    let lower = section(0.0, 0);
    let upper = section(10.0, 0);
    let sections = [
        RailSection {
            origin: Point3::ZERO,
            normal: Vec3::Z,
            curves: lower.iter().collect(),
        },
        RailSection {
            origin: Point3::new(0.0, 0.0, 10.0),
            normal: Vec3::new(0.6, 0.0, 0.8),
            curves: upper.iter().collect(),
        },
    ];
    let rails: Vec<_> = [0, 7, 15]
        .into_iter()
        .map(|i| {
            let (a, b) = (&lower[i], &upper[i]);
            let a = a.evaluate_point(&Kernel::default(), 0.5).unwrap();
            let b = b.evaluate_point(&Kernel::default(), 0.5).unwrap();
            line(a, b)
        })
        .collect();
    let count = 3;
    let mut k = Kernel::default();
    let refs: Vec<_> = rails.iter().take(count).collect();
    let mut opts = RailLoftOptions::new(1e-3);
    opts.max_wires = 9;
    let made = loft_rails(&mut k, &sections, &refs, &opts).unwrap();
    assert_eq!(made.bounds.len(), count);
    for (rail, bound) in refs.iter().zip(&made.bounds) {
        assert!(*bound <= 1e-3);
        assert!(sampled_off(&k, &made, rail, 50) <= 1e-3);
    }
}

/// The half nose of solidcraft#7746: six closed sections on the planes y = 0 ... 128, each a
/// line along its flat bottom (z = 10), a cubic over its top and a line down its inner side on
/// x = 0, guided by a rail over the top in x = 0 and a rail along the bottom corner in z = 10
/// (natural cubics through the sections' corners, as sketch splines). The plain loft keeps both
/// columns of lines in their planes, and each rail lies in one of them, so every station is sized
/// along x and z and not turned: the inner side stays on x = 0 and the bottom on z = 10, and the
/// skin makes both flat walls planes. Turned about the loft's direction, the stations tilted the
/// inner side up to 0.04 mm off x = 0, and the half no longer joined its mirror image.
#[test]
fn a_half_nose_along_two_rails_keeps_its_symmetry_plane_and_its_flat_bottom() {
    let mut k = Kernel::default();
    let ys = [0.0, 30.0, 60.0, 90.0, 115.0, 128.0];
    let widths = [21.0, 19.5, 16.5, 12.5, 8.5, 5.5];
    let heights = [40.0, 39.0, 36.0, 31.0, 23.0, 18.0];
    let curves: Vec<[Curve; 3]> = ys
        .iter()
        .zip(widths.iter().zip(&heights))
        .map(|(&y, (&w, &h))| {
            let bottom = Point3::new(0.0, y, 10.0);
            let corner = Point3::new(w, y, 10.0);
            let top = Point3::new(0.0, y, h);
            let over = spline(
                3,
                &[
                    corner,
                    Point3::new(w, y, 10.0 + 0.55 * (h - 10.0)),
                    Point3::new(0.55 * w, y, h),
                    top,
                ],
                &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            );
            [line(bottom, corner), over, line(top, bottom)]
        })
        .collect();
    let sections: Vec<RailSection<'_>> = ys
        .iter()
        .zip(&curves)
        .map(|(&y, c)| RailSection {
            origin: Point3::new(0.0, y, 0.0),
            normal: Vec3::Y,
            curves: c.iter().collect(),
        })
        .collect();
    let top: Vec<Point3> = ys
        .iter()
        .zip(&heights)
        .map(|(&y, &h)| Point3::new(0.0, y, h))
        .collect();
    let side: Vec<Point3> = ys
        .iter()
        .zip(&widths)
        .map(|(&y, &w)| Point3::new(w, y, 10.0))
        .collect();
    let (top, side) = (natural(&top), natural(&side));
    let opts = RailLoftOptions {
        closed: true,
        cap: true,
        ..RailLoftOptions::new(1e-3)
    };
    let made = loft_rails(&mut k, &sections, &[&top, &side], &opts).unwrap();
    assert!(made.bounds.iter().all(|b| *b <= 1e-3), "{:?}", made.bounds);
    // the side walls that are planes, by their normals and heights
    let planes: Vec<(Vec3, f64)> = made
        .skin
        .side_faces
        .iter()
        .filter_map(|&f| {
            let s = made.skin.brep.face(f).unwrap().surface.as_ref()?;
            let SurfaceKind::Plane(plane) = s.kind() else {
                return None;
            };
            let (origin, normal, _) = plane.is_planar();
            let n = normal.unitize().unwrap();
            Some((n, origin.dot(n)))
        })
        .collect();
    let on = |axis: Vec3, at: f64| {
        planes
            .iter()
            .any(|(n, h)| n.cross(axis).length() <= 1e-12 && (h - at * n.dot(axis)).abs() <= 1e-9)
    };
    assert!(on(Vec3::X, 0.0), "no inner wall on x = 0: {planes:?}");
    assert!(on(Vec3::Z, 10.0), "no bottom wall on z = 10: {planes:?}");
    assert_eq!(planes.len(), 2, "{planes:?}");
}

/// The half disc of radius `r` on the plane y = `y`, its flat side on x = 0: the half circle
/// from (0, y, -r) over (r, y, 0) to (0, y, r) (two rational quadratic quarters) and the line
/// back down.
fn half_disc(y: f64, r: f64) -> [Curve; 2] {
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let p = |x: f64, z: f64| Point3::new(x, y, z);
    [
        rational(
            2,
            &[p(0.0, -r), p(r, -r), p(r, 0.0), p(r, r), p(0.0, r)],
            &[1.0, h, 1.0, h, 1.0],
            &[0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0],
        ),
        line(p(0.0, r), p(0.0, -r)),
    ]
}

/// A half frustum between half discs of radius 10 (y = 0) and 5 (y = 30), flat side on x = 0,
/// along straight rails over the flat side's top edge (in x = 0) and along the rim at z = 0:
/// the side in x = 0 is kept, every station is the half disc of the frustum, and the loft is
/// the half frustum exactly, pi h (R1^2 + R1 R2 + R2^2) / 6 = 875 pi mm^3, its flat side a
/// plane on x = 0 and its box from (0, 0, -10) to (10, 30, 10).
#[test]
fn a_half_frustum_along_two_straight_rails_is_exact() {
    let mut k = Kernel::default();
    let (lower, upper) = (half_disc(0.0, 10.0), half_disc(30.0, 5.0));
    let sections = [
        RailSection {
            origin: Point3::ZERO,
            normal: Vec3::Y,
            curves: lower.iter().collect(),
        },
        RailSection {
            origin: Point3::new(0.0, 30.0, 0.0),
            normal: Vec3::Y,
            curves: upper.iter().collect(),
        },
    ];
    let top = line(Point3::new(0.0, 0.0, 10.0), Point3::new(0.0, 30.0, 5.0));
    let rim = line(Point3::new(10.0, 0.0, 0.0), Point3::new(5.0, 30.0, 0.0));
    let opts = RailLoftOptions {
        closed: true,
        cap: true,
        ..RailLoftOptions::new(1e-6)
    };
    let mut made = loft_rails(&mut k, &sections, &[&top, &rim], &opts).unwrap();
    assert!(made.bounds.iter().all(|b| *b <= 1e-6), "{:?}", made.bounds);
    let volume = brep_volume_default(&k, &mut made.skin.brep, 1e-9).unwrap();
    let want = 875.0 * std::f64::consts::PI;
    assert!(
        (volume - want).abs() <= 1e-12 * want,
        "volume {volume} vs {want}"
    );
    let flat = made.skin.side_faces.iter().any(|&f| {
        let Some(s) = made.skin.brep.face(f).unwrap().surface.as_ref() else {
            return false;
        };
        let SurfaceKind::Plane(plane) = s.kind() else {
            return false;
        };
        let (origin, normal, _) = plane.is_planar();
        let n = normal.unitize().unwrap();
        n.cross(Vec3::X).length() <= 1e-12 && origin.dot(n).abs() <= 1e-12
    });
    assert!(flat, "no flat side on x = 0");
}

/// A straight rail with no NURBS form (a Hermite cubic) along a loft whose sections have a side
/// in a plane the rail lies in (the frustum of
/// `a_straight_rail_tapering_similar_sections_gives_the_frustum`): the search for kept planes
/// does not convert it (it keeps no plane), so the loft is refused where it was before, naming
/// the guide rail, not "a section curve with no NURBS form".
#[test]
fn a_rail_with_no_nurbs_form_is_refused_as_a_rail_not_a_section_curve() {
    let mut k = Kernel::default();
    let at = |s: f64, z: f64| {
        [
            Point3::new(s, 0.0, z),
            Point3::new(s, s, z),
            Point3::new(0.0, s, z),
        ]
    };
    let [a0, a1, a2] = at(1.0, 0.0);
    let [b0, b1, b2] = at(2.0, 10.0);
    let lower = [line(a0, a1), line(a1, a2)];
    let upper = [line(b0, b1), line(b1, b2)];
    let sections = [
        RailSection {
            origin: a0,
            normal: Vec3::Z,
            curves: lower.iter().collect(),
        },
        RailSection {
            origin: b0,
            normal: Vec3::Z,
            curves: upper.iter().collect(),
        },
    ];
    let rail = Curve::from(HermiteCurve::new(a0, b0 - a0, b0, b0 - a0, 3));
    match loft_rails(&mut k, &sections, &[&rail], &RailLoftOptions::new(1e-6)) {
        Err(SolidError::Unsupported { reason, .. }) => {
            assert_eq!(reason, "a guide rail with no NURBS form");
        }
        Err(e) => panic!("{e:?}"),
        Ok(_) => panic!("a rail with no NURBS form built"),
    }
}

/// The outline `corners` at the height `z`, reflected in x with `mirror` -1, its corners taken
/// the other way round with `turned`.
fn outline(mut corners: [[f64; 2]; 4], z: f64, mirror: f64, turned: bool) -> Vec<Curve> {
    if turned {
        corners.reverse();
    }
    let corners = corners.map(|[x, y]| Point3::new(mirror * x, y, z));
    corners
        .iter()
        .zip(corners.iter().cycle().skip(1))
        .map(|(&a, &b)| line(a, b))
        .collect()
}

/// Two equal trapezoids 200 mm apart, the upper one moved aside. The first rail's guided point
/// passes the second one's (wire parameters 2.22 to 3.25 and 2.58 to 2.91) at 18/35 of the height,
/// where the rails are 9.79 mm apart, so the stretch has no size there. It is refused by name for
/// either direction of the outline, the mirrored part and both orders of the rails.
#[test]
fn stretch_guides_that_pass_apart_are_refused_by_name() {
    let lower = [[-50.0, -35.0], [50.0, -35.0], [30.0, 35.0], [-25.0, 35.0]];
    let upper = [[-45.1, -32.5], [54.9, -32.5], [34.9, 37.5], [-20.1, 37.5]];
    for (mirror, turned) in [(1.0, false), (1.0, true), (-1.0, false), (-1.0, true)] {
        let mut k = Kernel::default();
        let (lower, upper) = (
            outline(lower, 0.0, mirror, turned),
            outline(upper, 200.0, mirror, turned),
        );
        let sections = [
            RailSection {
                origin: Point3::ZERO,
                normal: Vec3::Z,
                curves: lower.iter().collect(),
            },
            RailSection {
                origin: Point3::new(0.0, 0.0, 200.0),
                normal: Vec3::Z,
                curves: upper.iter().collect(),
            },
        ];
        let first = line(
            Point3::new(mirror * 17.9, 35.0, 0.0),
            Point3::new(-mirror * 26.35, 20.0, 200.0),
        );
        let second = line(
            Point3::new(-mirror * 1.9, 35.0, 0.0),
            Point3::new(-mirror * 15.15, 37.5, 200.0),
        );
        let opts = RailLoftOptions {
            closed: true,
            cap: true,
            fit: RailFit::Stretch,
            ..RailLoftOptions::new(1e-4)
        };
        for rails in [[&first, &second], [&second, &first]] {
            match loft_rails(&mut k, &sections, &rails, &opts) {
                Err(e) => assert!(
                    e.to_string()
                        .contains("pass each other on the outline while the rails are apart"),
                    "mirror {mirror}, turned {turned}: {e}"
                ),
                Ok(_) => panic!("mirror {mirror}, turned {turned}: built"),
            }
        }
    }
}

/// One rail's point goes round a square's corner at half the height (wire parameter 0.5 + f),
/// after the other's on the side beyond it (1.75 - 0.15f). They keep their order, 2 mm apart at
/// the top: a = (10 - 20f, 15 - 3f), from f = 1/2 on (0, 25 - 23f), and the rails are
/// r = (10 - 10f, 15 - 13f) apart. The stretch keeps lengths square to the chord and takes |a| to
/// |r|, so a station's area is 400 |r| / |a| and V = 16000 integral |r| / |a| df, smooth on each
/// half: Simpson's rule there, 13,419.70 mm³.
///
/// With the second rail ending at y = -0.5 its parameter is 1.75 - 0.275f, and the points pass at
/// f = 50/51, the rails 10/51 (1, -1) apart: refused.
#[test]
fn stretch_guides_build_until_they_pass() {
    let ratio = |f: f64| {
        let (ax, ay) = if f <= 0.5 {
            (10.0 - 20.0 * f, 15.0 - 3.0 * f)
        } else {
            (0.0, 25.0 - 23.0 * f)
        };
        let (rx, ry) = (10.0 - 10.0 * f, 15.0 - 13.0 * f);
        det::sqrt((rx * rx + ry * ry) / (ax * ax + ay * ay))
    };
    let steps = 800;
    let sum: f64 = (0..steps)
        .map(|i| {
            let at = |j: i32| f64::from(2 * i + j) / f64::from(2 * steps);
            ratio(at(0)) + 4.0 * ratio(at(1)) + ratio(at(2))
        })
        .sum();
    let want = 16_000.0 * sum / f64::from(6 * steps);
    assert!((want - 13_419.70).abs() < 0.01, "integral {want}");
    let square = [[-10.0, -10.0], [10.0, -10.0], [10.0, 10.0], [-10.0, 10.0]];
    for (mirror, turned) in [(1.0, false), (1.0, true), (-1.0, false), (-1.0, true)] {
        let mut k = Kernel::default();
        let (lower, upper) = (
            outline(square, 0.0, mirror, turned),
            outline(square, 40.0, mirror, turned),
        );
        let sections = scale_sections(&lower, &upper);
        let round = line(
            Point3::new(0.0, -10.0, 0.0),
            Point3::new(mirror * 10.0, 0.0, 40.0),
        );
        let ahead = |end: f64| {
            line(
                Point3::new(mirror * 10.0, 5.0, 0.0),
                Point3::new(mirror * 10.0, end, 40.0),
            )
        };
        let opts = RailLoftOptions {
            closed: true,
            cap: true,
            fit: RailFit::Stretch,
            ..RailLoftOptions::new(1e-3)
        };
        let mut made = loft_rails(&mut k, &sections, &[&round, &ahead(2.0)], &opts)
            .unwrap_or_else(|e| panic!("mirror {mirror}, turned {turned}: {e:?}"));
        let got = brep_volume_default(&k, &mut made.skin.brep, 1e-9)
            .unwrap_or_else(|e| panic!("mirror {mirror}, turned {turned}: volume: {e:?}"));
        assert!(
            (got - want).abs() < want * 0.01,
            "mirror {mirror}, turned {turned}: volume {got}, integral {want}"
        );
        match loft_rails(&mut k, &sections, &[&round, &ahead(-0.5)], &opts) {
            Err(e) => assert!(
                e.to_string().contains("pass each other on the outline"),
                "mirror {mirror}, turned {turned}: {e}"
            ),
            Ok(_) => panic!("mirror {mirror}, turned {turned}: passing rails built"),
        }
    }
}
