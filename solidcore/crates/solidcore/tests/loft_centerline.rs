//! The loft that follows a centerline (`sweep::loft_rails::centerline`), against closed forms:
//! where a path of lines and arcs meets a plane, the stations square to the centerline, the
//! straightened sections, and the refusals.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

use solidcore::curve::curve::Curve;
use solidcore::error::SolidError;
use solidcore::math::det;
use solidcore::math::{Point3, Vec3};
use solidcore::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};
use solidcore::query::api_queries::surface_closest_point;
use solidcore::sweep::loft_rails::centerline::{
    centerline_crossings, loft_centerline, straightened, CenterlineLoft, SectionPlane,
};
use solidcore::sweep::loft_rails::RailSection;
use solidcore::sweep::stations::{Path, Piece};
use solidcore::Kernel;

const R: f64 = 10.0;

/// A line as a degree-1 B-spline.
fn line(a: Point3, b: Point3) -> Curve {
    Curve::from(
        BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: 1,
            control_points: &[a, b],
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &[2, 2],
            knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            trim: None,
        })
        .unwrap(),
    )
}

/// The quarter circle of radius [`R`] about the z axis from `(R, 0, 0)` to `(0, R, 0)`: it
/// starts along +y and ends along -x.
fn quarter() -> Path {
    Path {
        pieces: vec![Piece::Arc {
            centre: Point3::ZERO,
            axis: Vec3::Z,
            start: Point3::new(R, 0.0, 0.0),
            angle: FRAC_PI_2,
        }],
    }
}

/// `p` turned about the z axis by `angle`.
fn turned(p: Point3, angle: f64) -> Point3 {
    let (s, c) = det::sin_cos(angle);
    Point3::new(p.x * c - p.y * s, p.x * s + p.y * c, p.z)
}

/// The corners of the square of side `2 h` about the quarter circle at `angle` along it, in
/// the plane square to it there: the square at the start, `(R +- h, 0, +- h)`, turned with the
/// circle.
fn square_at(h: f64, angle: f64) -> [Point3; 4] {
    [
        Point3::new(R + h, 0.0, -h),
        Point3::new(R + h, 0.0, h),
        Point3::new(R - h, 0.0, h),
        Point3::new(R - h, 0.0, -h),
    ]
    .map(|p| turned(p, angle))
}

fn wire(corners: &[Point3; 4]) -> Vec<Curve> {
    (0..4)
        .map(|i| line(corners[i], corners[(i + 1) % 4]))
        .collect()
}

/// The largest distance from `points` to the skin's side faces.
fn off(k: &Kernel, made: &CenterlineLoft, points: &[Point3]) -> f64 {
    points
        .iter()
        .map(|q| {
            made.skin
                .side_faces
                .iter()
                .filter_map(|&f| {
                    let s = made.skin.brep.face(f).unwrap().surface.as_ref()?;
                    surface_closest_point(k, s, *q)
                        .ok()
                        .map(|c| c.closest.distance)
                })
                .fold(f64::INFINITY, f64::min)
        })
        .fold(0.0, f64::max)
}

fn reason(e: &SolidError) -> String {
    e.to_string()
}

/// A line from the origin 10 along z meets the plane z = 4 at 0.4 of its length; the plane
/// z = 10 at its end, once; the plane z = 12 nowhere.
#[test]
fn a_line_meets_a_plane_where_its_distance_is_zero() {
    let path = Path {
        pieces: vec![Piece::Line {
            a: Point3::ZERO,
            b: Point3::new(0.0, 0.0, 10.0),
        }],
    };
    let at = |z: f64| {
        path.plane_crossings(Point3::new(0.0, 0.0, z), Vec3::Z)
            .unwrap()
    };
    let middle = at(4.0);
    assert_eq!(middle.len(), 1);
    assert!((middle[0] - 0.4).abs() <= 1e-15, "{middle:?}");
    assert_eq!(at(10.0), vec![1.0]);
    assert_eq!(at(0.0), vec![0.0]);
    assert!(at(12.0).is_empty());
}

/// The half circle of radius 10 about z from (10, 0, 0) meets the plane x = 5 at 60 degrees
/// (a third of it), the plane y = 5 at 30 and 150 degrees (a sixth and five sixths), and only
/// touches the plane y = 10, at its middle. Two lines meeting on a plane meet it once.
#[test]
fn an_arc_meets_a_plane_at_the_roots_of_its_distance() {
    let half = Path {
        pieces: vec![Piece::Arc {
            centre: Point3::ZERO,
            axis: Vec3::Z,
            start: Point3::new(R, 0.0, 0.0),
            angle: PI,
        }],
    };
    let x5 = half
        .plane_crossings(Point3::new(5.0, 0.0, 0.0), Vec3::X)
        .unwrap();
    assert_eq!(x5.len(), 1);
    assert!((x5[0] - 1.0 / 3.0).abs() <= 1e-12, "{x5:?}");
    let y5 = half
        .plane_crossings(Point3::new(0.0, 5.0, 0.0), Vec3::Y)
        .unwrap();
    assert_eq!(y5.len(), 2);
    assert!((y5[0] - 1.0 / 6.0).abs() <= 1e-12, "{y5:?}");
    assert!((y5[1] - 5.0 / 6.0).abs() <= 1e-12, "{y5:?}");
    let touch = half
        .plane_crossings(Point3::new(0.0, R, 0.0), Vec3::Y)
        .unwrap();
    assert_eq!(touch.len(), 1);
    assert!((touch[0] - 0.5).abs() <= 1e-7, "{touch:?}");
    // Three quarters of the circle touch the plane x = -10 on the far side of the centre, two
    // thirds of the way along: one crossing, not the same root twice.
    let most = Path {
        pieces: vec![Piece::Arc {
            centre: Point3::ZERO,
            axis: Vec3::Z,
            start: Point3::new(R, 0.0, 0.0),
            angle: 1.5 * PI,
        }],
    };
    let far = most
        .plane_crossings(Point3::new(-R, 0.0, 0.0), Vec3::X)
        .unwrap();
    assert_eq!(far.len(), 1, "{far:?}");
    assert!((far[0] - 2.0 / 3.0).abs() <= 1e-7, "{far:?}");
    let bent = Path {
        pieces: vec![
            Piece::Line {
                a: Point3::ZERO,
                b: Point3::new(0.0, 0.0, 5.0),
            },
            Piece::Line {
                a: Point3::new(0.0, 0.0, 5.0),
                b: Point3::new(0.0, 0.0, 10.0),
            },
        ],
    };
    assert_eq!(
        bent.plane_crossings(Point3::new(0.0, 0.0, 5.0), Vec3::Z)
            .unwrap(),
        vec![0.5]
    );
}

/// Squares of side 2 and 4 at the ends of the quarter circle, each square to it. In the
/// centerline's frame both are squares about the origin, so the station at the fraction `u` is
/// the square of side `2 + 2 u` square to the circle there: its corners at 45 degrees are the
/// start square of half side 1.5 turned 45 degrees, and they lie on the skin. The solid's
/// sections have their middles on the circle, so by Pappus its volume is the circle's radius
/// times the integral of their area over the angle: `R (pi / 2) (2^2 + 2 * 4 + 4^2) / 3`.
/// The skin is a cubic through stations one degree apart (`h = pi / 180`). A skin straight
/// between the stations would be within the chord's sagitta `rho h^2 / 8` of a circle of radius
/// `rho`, and would lose the inscribed polygon's share `h^2 / 6` of the volume; the cubic skin
/// is asked within those: the points within `(R + 2) h^2 / 8 = 4.6e-4`, the volume within
/// `h^2 / 6 = 5.1e-5` of itself.
#[test]
fn stations_along_a_quarter_circle_stay_square_to_it() {
    let mut k = Kernel::default();
    let (first, last) = (wire(&square_at(1.0, 0.0)), wire(&square_at(2.0, FRAC_PI_2)));
    let sections = [
        RailSection {
            origin: Point3::new(R, 0.0, 0.0),
            normal: Vec3::Y,
            curves: first.iter().collect(),
        },
        RailSection {
            origin: Point3::new(0.0, R, 0.0),
            normal: -Vec3::X,
            curves: last.iter().collect(),
        },
    ];
    let mut made = loft_centerline(&mut k, &sections, &quarter(), true, false).unwrap();
    assert_eq!(made.crossings, vec![0.0, 1.0]);
    assert!(made.wires >= 18, "{}", made.wires);
    let h = PI / 180.0;
    let d = off(&k, &made, &square_at(1.5, FRAC_PI_4));
    assert!(d <= (R + 2.0) * h * h / 8.0, "{d}");
    assert!(solidcore::topology::brep::is_outward_solid(&mut k, &mut made.skin.brep).unwrap());
    let volume =
        solidcore::mass::integrator::properties::brep_volume_default(&k, &mut made.skin.brep, 1e-9)
            .unwrap();
    let want = R * FRAC_PI_2 * 28.0 / 3.0;
    assert!(
        (volume - want).abs() <= h * h / 6.0 * want,
        "volume {volume} against {want}"
    );
}

/// Along a straight centerline the frame never turns, so the loft is the plain loft: squares
/// of side 2 and 4, 10 apart, give the frustum, `h / 3 (A_0 + A_1 + sqrt(A_0 A_1))`. The
/// centerline need not pass through the middles of the sections, only through their planes.
#[test]
fn a_straight_centerline_gives_the_plain_loft() {
    let mut k = Kernel::default();
    let at = |h: f64, z: f64| {
        [
            Point3::new(h, -h, z),
            Point3::new(h, h, z),
            Point3::new(-h, h, z),
            Point3::new(-h, -h, z),
        ]
    };
    let (lower, upper) = (wire(&at(1.0, 0.0)), wire(&at(2.0, 10.0)));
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
    // off the sections' middles, and longer than the loft at both ends
    let path = Path {
        pieces: vec![Piece::Line {
            a: Point3::new(7.0, 3.0, -5.0),
            b: Point3::new(7.0, 3.0, 20.0),
        }],
    };
    let mut made = loft_centerline(&mut k, &sections, &path, true, false).unwrap();
    assert!((made.crossings[0] - 0.2).abs() <= 1e-12 && (made.crossings[1] - 0.6).abs() <= 1e-12);
    let volume =
        solidcore::mass::integrator::properties::brep_volume_default(&k, &mut made.skin.brep, 1e-9)
            .unwrap();
    let want = 10.0 / 3.0 * 28.0;
    assert!((volume - want).abs() <= 1e-6 * want, "{volume}");
}

/// Pulled straight, the quarter circle's end plane lies its arc length `pi R / 2` along the
/// start tangent +y from the start `(R, 0, 0)`, turned back a quarter turn about z: its axes
/// +y and +z become +x and +z. The start plane stays where it is.
#[test]
fn straightened_planes_lie_along_the_start_tangent() {
    let k = Kernel::default();
    let planes = [
        SectionPlane {
            origin: Point3::new(R, 0.0, 0.0),
            x: Vec3::X,
            y: Vec3::Z,
            middle: Point3::new(R, 0.0, 0.0),
        },
        SectionPlane {
            origin: Point3::new(0.0, R + 1.0, 0.0),
            x: Vec3::Y,
            y: Vec3::Z,
            middle: Point3::new(0.0, R, 0.0),
        },
    ];
    let moved = straightened(&k, &quarter(), &planes).unwrap();
    let near = |a: Vec3, b: Vec3| a.distance(b) <= 1e-12 * (1.0 + b.length());
    assert!(near(moved[0].origin, planes[0].origin) && near(moved[0].x, Vec3::X));
    assert!(
        near(moved[1].origin, Point3::new(R + 1.0, FRAC_PI_2 * R, 0.0)),
        "{:?}",
        moved[1]
    );
    assert!(
        near(moved[1].x, Vec3::X) && near(moved[1].y, Vec3::Z),
        "{:?}",
        moved[1]
    );
}

/// The two ends of a half circle lie in one plane, y = 0: a section there is at the end
/// nearest its middle, so sections about `(R, 0, 0)` and `(-R, 0, 0)` are at the start and the
/// end. A middle on the axis is as near one end as the other, and refused.
#[test]
fn a_plane_met_twice_is_met_nearest_the_section() {
    let k = Kernel::default();
    let half = Path {
        pieces: vec![Piece::Arc {
            centre: Point3::ZERO,
            axis: Vec3::Z,
            start: Point3::new(R, 0.0, 0.0),
            angle: PI,
        }],
    };
    let about = |x: f64| (Point3::new(x, 0.0, 1.0), Vec3::Y);
    assert_eq!(
        centerline_crossings(&k, &half, &[about(R - 2.0), about(3.0 - R)]).unwrap(),
        vec![0.0, 1.0]
    );
    let e = centerline_crossings(&k, &half, &[about(R), about(0.0)]).unwrap_err();
    assert!(
        reason(&e).contains("as near the section as each other"),
        "{e}"
    );
}

/// Refused, naming why: a centerline that stops short of a section's plane, one with a
/// corner, and crossings out of the sections' order.
#[test]
fn a_centerline_that_cannot_carry_the_sections_is_refused() {
    let k = Kernel::default();
    let up = |a: f64, b: f64| Piece::Line {
        a: Point3::new(0.0, 0.0, a),
        b: Point3::new(0.0, 0.0, b),
    };
    let plane = |z: f64| (Point3::new(0.0, 0.0, z), Vec3::Z);
    let short = Path {
        pieces: vec![up(0.0, 5.0)],
    };
    let e = centerline_crossings(&k, &short, &[plane(0.0), plane(10.0)]).unwrap_err();
    assert!(
        reason(&e).contains("does not reach a section's plane"),
        "{e}"
    );
    let cornered = Path {
        pieces: vec![
            up(0.0, 5.0),
            Piece::Line {
                a: Point3::new(0.0, 0.0, 5.0),
                b: Point3::new(5.0, 0.0, 5.0),
            },
        ],
    };
    let e = centerline_crossings(&k, &cornered, &[plane(0.0), plane(4.0)]).unwrap_err();
    assert!(reason(&e).contains("a centerline with a corner"), "{e}");
    let long = Path {
        pieces: vec![up(0.0, 10.0)],
    };
    let e = centerline_crossings(&k, &long, &[plane(0.0), plane(8.0), plane(4.0)]).unwrap_err();
    assert!(reason(&e).contains("does not run on"), "{e}");
    // the sections may be given from the centerline's far end
    let back = centerline_crossings(&k, &long, &[plane(10.0), plane(4.0), plane(0.0)]).unwrap();
    assert!(
        back[0] == 1.0 && (back[1] - 0.4).abs() <= 1e-15 && back[2] == 0.0,
        "{back:?}"
    );
}

/// One rail through the middles of two circles of radius 5 (T-5169): the quarter circle of
/// radius 20 from the middle of a circle on XY at the origin to the middle of one square to x at
/// (20, 0, 20) crosses both planes at their circles' centres, 5 from each outline: it runs
/// through the middles, either way along it and with the sections either way round. A rail
/// that crosses a plane on its circle (a guide rail), or outside it, does not.
#[test]
fn a_rail_through_the_circles_middles_is_told_from_guide_rails() {
    use solidcore::math::Point2;
    use solidcore::prism::profile::{Loop2, Seg2};
    use solidcore::sweep::loft_rails::centerline::{rail_through_middles, OutlinedPlane};

    let circle = Loop2 {
        segs: vec![Seg2::Arc {
            center: Point2::new(0.0, 0.0),
            radius: 5.0,
            start: 0.0,
            sweep: 2.0 * PI,
        }],
    };
    let a = OutlinedPlane {
        origin: Point3::ZERO,
        x: Vec3::X,
        y: Vec3::Y,
        outline: &circle,
    };
    let b = OutlinedPlane {
        origin: Point3::new(20.0, 0.0, 20.0),
        x: Vec3::Y,
        y: Vec3::Z,
        outline: &circle,
    };
    let quarter: Vec<Point3> = (0..=64)
        .map(|i| {
            let t = FRAC_PI_2 * f64::from(i) / 64.0;
            let (s, c) = det::sin_cos(t);
            Point3::new(20.0 - 20.0 * c, 0.0, 20.0 * s)
        })
        .collect();
    let back: Vec<Point3> = quarter.iter().rev().copied().collect();
    assert!(rail_through_middles(&[a, b], &quarter));
    assert!(rail_through_middles(&[a, b], &back));
    assert!(rail_through_middles(&[b, a], &quarter));
    let shifted = |dx: f64| -> Vec<Point3> {
        quarter
            .iter()
            .map(|p| Point3::new(p.x + dx, p.y, p.z))
            .collect()
    };
    // Starts on circle a's outline, at (5, 0, 0): a guide rail.
    assert!(!rail_through_middles(&[a, b], &shifted(5.0)));
    let guide = [Point3::new(5.0, 0.0, 0.0), Point3::new(20.0, 5.0, 20.0)];
    assert!(!rail_through_middles(&[a, b], &guide));
    let outside = [Point3::new(9.0, 0.0, 0.0), Point3::new(20.0, 9.0, 20.0)];
    assert!(!rail_through_middles(&[a, b], &outside));
    assert!(!rail_through_middles(&[a], &quarter));
}

/// A quadratic parabola C(t)=(20t,4t(1-t),0) has speed sqrt(400+(4-8t)^2).
/// It meets x=10 at exactly half its length by reflection symmetry. Transport preserves
/// its plane normal, including where the tangent turns back towards the x axis.
#[test]
fn a_spline_centerline_uses_exact_crossings_and_planar_transport() {
    use solidcore::nurbs::{
        crv_basic::Curve as NurbCurve,
        math::{CPoint, NOW},
    };
    use solidcore::sweep::stations::{stations, Laws, Stop};
    let c = NurbCurve::new(
        vec![
            CPoint::new(0.0, 0.0, 0.0, NOW),
            CPoint::new(10.0, 2.0, 0.0, NOW),
            CPoint::new(20.0, 0.0, 0.0, NOW),
        ],
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
    )
    .unwrap();
    let path = Path {
        pieces: vec![Piece::Spline(c)],
    };
    let k = Kernel::default();
    let met = path
        .plane_crossings(Point3::new(10.0, 0.0, 0.0), Vec3::X)
        .unwrap();
    assert_eq!(met.len(), 1);
    assert!((met[0] - 0.5).abs() < 1e-10);
    let placed = stations(
        &k,
        &path,
        Vec3::new(20.0, 4.0, 0.0),
        &Laws::default(),
        &[Stop::At(0.5), Stop::At(1.0)],
    )
    .unwrap();
    assert!(placed[0].at.distance(Point3::new(10.0, 1.0, 0.0)) < 1e-9);
    // The third column is the transported world z vector.
    for frame in placed {
        assert!((frame.m[2] - Vec3::Z).length() < 1e-10);
    }
}

#[test]
fn a_non_g1_spline_centerline_names_its_knot_tangents() {
    use solidcore::nurbs::{
        crv_basic::Curve as NurbCurve,
        math::{CPoint, NOW},
    };
    let c = NurbCurve::new(
        vec![
            CPoint::new(0.0, 0.0, 0.0, NOW),
            CPoint::new(10.0, 0.0, 0.0, NOW),
            CPoint::new(10.0, 10.0, 0.0, NOW),
        ],
        1,
        vec![0.0, 0.0, 0.5, 1.0, 1.0],
    )
    .unwrap();
    let err = Path {
        pieces: vec![Piece::Spline(c)],
    }
    .length()
    .unwrap_err();
    assert!(reason(&err).contains("non-G1 spline centerline"), "{err}");
}

#[test]
fn a_degenerate_spline_centerline_names_its_stationary_span() {
    use solidcore::nurbs::{
        crv_basic::Curve as NurbCurve,
        math::{CPoint, NOW},
    };
    let c = NurbCurve::new(
        vec![
            CPoint::new(0.0, 0.0, 0.0, NOW),
            CPoint::new(0.0, 0.0, 0.0, NOW),
        ],
        1,
        vec![0.0, 0.0, 1.0, 1.0],
    )
    .unwrap();
    let err = Path {
        pieces: vec![Piece::Spline(c)],
    }
    .length()
    .unwrap_err();
    assert!(
        reason(&err).contains("degenerate spline centerline"),
        "{err}"
    );
}
