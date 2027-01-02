//! WR-696 (#2273, step 5 of the generic blend; the fork's tangency-labs/smlib#79, 410dfe1,
//! 20ba5a9, 8c40818, a34b5e8 and a3d6d81, merged at 5e8c9c1): the rolling ball's local
//! regularity is judged along every blend before the corners (`SmFilletSolver::BallIsRegular`), and a blend that is not
//! regular is refused with `NoRoom`, naming the radius that works and noting the largest
//! size that builds ([`FilletSession::fit_size`]).
//!
//! Values: closed forms from the fork's capi tests (`ops_kernel.cpp` at 5e8c9c1), and the
//! fork's own numbers from a local build of 5e8c9c1's `SMLib` and `SM_API` run the same way
//! (`SetFilletParameters`, `CreateFilletCorners`, `DoFilleting`, `GetFitRadius`). The fork's
//! number is kept where the code it grades is the fork's construction ported as is, and
//! dropped where solidcore's own code decides the value: there the closed form is the grade
//! and what solidcore computes is the baseline.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use solidcore::blend::fillet_executive::session::FilletSession;
use solidcore::blend::fillet_executive::{FitKind, NoRoomReason};
use solidcore::boolean::api_brep::boolean_union;
use solidcore::curve::curve::Curve;
use solidcore::geom::attribute::{AttributeStore, ObjectKey};
use solidcore::kernel::UpstreamFixes;
use solidcore::mass::integrator::properties::{brep_volume, PropertyAttributes};
use solidcore::math::det;
use solidcore::math::Point3;
use solidcore::nurbs::b_spline_curve::BSplineCurve;
use solidcore::primitive::api_primitives::{create_box, create_cylinder};
use solidcore::query::api_queries::edge_closest_point;
use solidcore::surface::procedural_blend::convert::{exact_rebuild, exact_to_record};
use solidcore::sweep::api_brep::create_rotational_sweep;
use solidcore::topology::brep::mirror::transform_matrix;
use solidcore::topology::brep::p2::is_manifold_solid;
use solidcore::topology::brep::p5::{stitch_and_orient, StitchAndOrientOptions};
use solidcore::topology::brep::validation::{check_brep, CheckLevel};
use solidcore::topology::face::p2 as face;
use solidcore::topology::EdgeId;
use solidcore::{Brep, Kernel};

fn kernel() -> Kernel {
    Kernel {
        fixes: UpstreamFixes::all(),
        ..Kernel::default()
    }
}

fn pick(k: &Kernel, b: &Brep, q: Point3) -> EdgeId {
    b.edges()
        .ids()
        .filter_map(|e| {
            edge_closest_point(k, b, e, q)
                .ok()
                .map(|c| (e, c.closest.distance))
        })
        .filter(|&(_, d)| d <= 0.1)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .expect("edge")
        .0
}

struct Refusal {
    comment: String,
    reason: Option<NoRoomReason>,
    fit: Option<(f64, FitKind, bool)>,
}

fn round(k: &mut Kernel, b: &mut Brep, at: Point3, r: f64) -> Result<(), Refusal> {
    let e = pick(k, b, at);
    let mut session = FilletSession::new(k, b).unwrap();
    session
        .prepare_constant_radius_edges(k, &[e], r, 1, 2, 0.0)
        .unwrap();
    session.do_fillet(k).map_err(|_| {
        let info = session.error_info();
        Refusal {
            comment: info.comment.clone(),
            reason: info.no_room_reason(),
            fit: session
                .fit_size()
                .map(|f| (f.size, f.kind, f.edge == Some(e))),
        }
    })
}

/// The same round on several edges at once; the refusal's words where there is one.
fn round_edges(k: &mut Kernel, b: &mut Brep, edges: &[EdgeId], r: f64) -> Result<(), String> {
    let mut session = FilletSession::new(k, b).unwrap();
    session
        .prepare_constant_radius_edges(k, edges, r, 1, 2, 0.0)
        .unwrap();
    session
        .do_fillet(k)
        .map_err(|_| session.error_info().comment.clone())
}

/// A round wider than the rim it rounds: a ball of r2 inside a pin of radius R < 2 (the
/// fork's capi test of 4ebf04e/a3d6d81). The side curves toward the ball by 1 / R, so the
/// ball fits while 1 - r / R > 0: refused naming R, and the largest radius that builds is R
/// itself (a closed bound: the hemispherical end). The fork's build gives 1.99, 1.5 and 1 in
/// the reason.
///
/// Graded against R alone, with no fork number: whether this bound is closed or open is
/// solidcore's own decision, not the port's. `refuse_irregular_balls` asks
/// `ball_zone_open_at_an_end` (#2401, "Not the fork's") whether the ball's zone at that
/// radius is open at an end of the edge, and takes the fit margin off when it is. The pin's
/// zone is not, so the bound stays closed at R, but the branch that says so is written here.
#[test]
fn a_ball_wider_than_its_pin_is_refused_naming_the_pin() {
    for pin in [1.99, 1.5, 1.0] {
        let mut k = kernel();
        let mut b = create_cylinder(&mut k, Point3::ZERO, pin, 10.0).unwrap();
        let refusal = round(&mut k, &mut b, Point3::new(0.0, pin, 10.0), 2.0).expect_err("refused");
        eprintln!("R {pin}: {} fit {:?}", refusal.comment, refusal.fit);
        assert_eq!(refusal.reason, Some(NoRoomReason::BallDoesNotFit));
        assert_eq!(
            refusal.comment,
            format!("Fillet Error: a face curves tighter than the rolling ball of radius 2, which does not fit it: a radius below {pin} fits")
        );
        let (fit, kind, on_edge) = refusal.fit.expect("a fit");
        assert_eq!(kind, FitKind::Radius);
        assert!(on_edge);
        assert!(
            (fit - pin).abs() <= 1e-9 * pin,
            "{fit} vs closed form {pin}"
        );
    }
}

fn volume(k: &Kernel, b: &mut Brep) -> f64 {
    let store = AttributeStore::default();
    let attrs = PropertyAttributes {
        store: &store,
        key_of: &|_| ObjectKey(0),
    };
    brep_volume(k, b, 1e-8, &attrs).unwrap()
}

/// The cone rises 12 for a radius of 5: theta = atan(5/12), sin(theta) = 5/13,
/// cos(theta) = 12/13 and tan(theta/2) = 1/5. For round radius r, its meridian
/// centre is (c,z0) = (a-r,h-r/5), cylinder foot (a,z0), cone foot (a-r/13,z0+5r/13).
/// Integrate disks, with t = 5r/13, a = 5s and h = 10s:
///
/// ```text
/// V/pi = a^2 z0 + integral_0^t (c + sqrt(r^2-u^2))^2 du + (a-r/13)^2 (h+12s-z0-t)/3
/// integral = (c^2+r^2) t - t^3/3 + c (t sqrt(r^2-t^2) + r^2 theta)
/// ```
///
/// At s = 1, r = 20 this is `pi (105650/39 - 6000 atan(5/12))`, about 1068.86 mm^3, independently
/// of a kernel result.
fn conical_pin_volume(scale: f64, r: f64) -> f64 {
    let a = 5.0 * scale;
    let h = 10.0 * scale;
    let c = a - r;
    let z0 = h - r / 5.0;
    let t = 5.0 * r / 13.0;
    let foot = a - r / 13.0;
    let arc = (c * c + r * r) * t - t * t * t / 3.0
        + c * (t * 12.0 * r / 13.0 + r * r * det::atan2(5.0, 12.0));
    std::f64::consts::PI * (a * a * z0 + arc + foot * foot * (22.0 * scale - z0 - t) / 3.0)
}

/// A ball may pass beyond the cylinder's axis while its short contact arc stays
/// entirely on one side. The whole spindle torus intersects itself, but this
/// trimmed arc's revolution is a simple surface tangent to both straight meridians.
#[test]
fn conical_pin_rounds_wider_than_the_cylinder_keep_the_correct_torus_sheet() {
    for (scale, radius, turned) in [
        (1.0, 20.0, false),
        (1.2, 28.5, false),
        (1.0, 20.0, true),
        // The nearest formerly supported size: centre on the axis, unchanged.
        (1.0, 5.0, false),
    ] {
        let mut k = kernel();
        let pts = [
            Point3::ZERO,
            Point3::new(5.0 * scale, 0.0, 0.0),
            Point3::new(5.0 * scale, 0.0, 10.0 * scale),
            Point3::new(0.0, 0.0, 22.0 * scale),
        ];
        let curves: Vec<Curve> = (0..4)
            .map(|i| {
                Curve::from(BSplineCurve::create_line_segment(3, pts[i], pts[(i + 1) % 4]).unwrap())
            })
            .collect();
        let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
        let mut b =
            create_rotational_sweep(&mut k, &refs, Point3::ZERO, Point3::Z, 360.0, false).unwrap();
        // halfway round the rim from the seam, which passes the rim at +x
        let mut at = Point3::new(-5.0 * scale, 0.0, 10.0 * scale);
        if turned {
            // rows: where x, y and z go, then the move
            let m = [
                [0.0, 0.0, -1.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [1.0, 0.0, 0.0, 0.0],
                [31.0, -17.0, 9.0, 1.0],
            ];
            transform_matrix(&mut k, &mut b, &m, true).unwrap();
            at = Point3::new(at.z + 31.0, at.y - 17.0, -at.x + 9.0);
        }
        let before = volume(&k, &mut b);
        let unrounded = 350.0 * std::f64::consts::PI * scale * scale * scale;
        assert!((before - unrounded).abs() <= 1e-8 * unrounded);
        round(&mut k, &mut b, at, radius)
            .map_err(|r| r.comment)
            .unwrap();
        assert!(is_manifold_solid(&b).unwrap());
        let check = check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
        assert!(
            check.is_valid(),
            "r{radius}, turned {turned}: {:?}",
            check.lines()
        );
        assert_eq!(b.faces().ids().count(), 4);
        let want = conical_pin_volume(scale, radius);
        let got = volume(&k, &mut b);
        assert!(
            (got - want).abs() <= 1e-8 * want,
            "r{radius}, turned {turned}: {got} vs {want}"
        );
        assert!(got < before);
        assert_pin_round_rebuilds(&k, &b);
    }
}

/// The same pin joined from a cylinder and a cone: their seams meet the rim apart, so the rim is two
/// edges and the round two pieces, which share a section at each seam.
#[test]
fn a_pin_joined_from_a_cylinder_and_a_cone_takes_the_round_of_a_turned_one() {
    for radius in [20.0, 7.5] {
        for turn in [0.6, -0.6, 2.5] {
            for other_first in [false, true] {
                let mut k = kernel();
                let pin = create_cylinder(&mut k, Point3::ZERO, 5.0, 10.0).unwrap();
                let pts = [
                    Point3::new(0.0, 0.0, 10.0),
                    Point3::new(5.0, 0.0, 10.0),
                    Point3::new(0.0, 0.0, 22.0),
                ];
                let curves: Vec<Curve> = (0..3)
                    .map(|i| {
                        Curve::from(
                            BSplineCurve::create_line_segment(3, pts[i], pts[(i + 1) % 3]).unwrap(),
                        )
                    })
                    .collect();
                let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
                let mut tip =
                    create_rotational_sweep(&mut k, &refs, Point3::ZERO, Point3::Z, 360.0, false)
                        .unwrap();
                let (s, c) = (det::sin(turn), det::cos(turn));
                let m = [
                    [c, s, 0.0, 0.0],
                    [-s, c, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                    [0.0, 0.0, 0.0, 1.0],
                ];
                transform_matrix(&mut k, &mut tip, &m, true).unwrap();
                let mut b = boolean_union(&mut k, pin, tip).unwrap();
                let mut rim: Vec<EdgeId> = Vec::new();
                for i in 0..12 {
                    let a = 0.1 + f64::from(i) * std::f64::consts::PI / 6.0;
                    let at = Point3::new(5.0 * det::cos(a), 5.0 * det::sin(a), 10.0);
                    let e = pick(&k, &b, at);
                    if !rim.contains(&e) {
                        rim.push(e);
                    }
                }
                assert_eq!(rim.len(), 2, "turn {turn}");
                if other_first {
                    rim.reverse();
                }
                round_edges(&mut k, &mut b, &rim, radius)
                    .map_err(|why| format!("r{radius}, turn {turn}: {why}"))
                    .unwrap();
                assert!(is_manifold_solid(&b).unwrap());
                let check = check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
                assert!(
                    check.is_valid(),
                    "r{radius}, turn {turn}: {:?}",
                    check.lines()
                );
                let want = conical_pin_volume(1.0, radius);
                let got = volume(&k, &mut b);
                assert!(
                    (got - want).abs() <= 1e-8 * want,
                    "r{radius}, turn {turn}: {got} vs {want}"
                );
            }
        }
    }
}

/// A drilled hole of radius 5 in a block of radius 12 and height 30, 10 deep to its cone and 22 to
/// its tip: the pin above, upside down, taken out. The round between its wall and its cone adds what
/// the pin's takes off, so the hole left is [`conical_pin_volume`]: 144 pi 30 less that.
#[test]
fn a_drilled_hole_takes_a_round_wider_than_itself_at_its_cone() {
    for radius in [20.0, 6.5] {
        let mut k = kernel();
        let pts = [
            Point3::ZERO,
            Point3::new(12.0, 0.0, 0.0),
            Point3::new(12.0, 0.0, 30.0),
            Point3::new(5.0, 0.0, 30.0),
            Point3::new(5.0, 0.0, 20.0),
            Point3::new(0.0, 0.0, 8.0),
        ];
        let curves: Vec<Curve> = (0..6)
            .map(|i| {
                Curve::from(BSplineCurve::create_line_segment(3, pts[i], pts[(i + 1) % 6]).unwrap())
            })
            .collect();
        let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
        let mut b =
            create_rotational_sweep(&mut k, &refs, Point3::ZERO, Point3::Z, 360.0, false).unwrap();
        round(&mut k, &mut b, Point3::new(-5.0, 0.0, 20.0), radius)
            .map_err(|r| r.comment)
            .unwrap();
        assert!(is_manifold_solid(&b).unwrap());
        let check = check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
        assert!(check.is_valid(), "r{radius}: {:?}", check.lines());
        assert_eq!(b.faces().ids().count(), 6);
        let want = 4320.0 * std::f64::consts::PI - conical_pin_volume(1.0, radius);
        let got = volume(&k, &mut b);
        assert!(
            (got - want).abs() <= 1e-8 * want,
            "r{radius}: {got} vs {want}"
        );
        assert_pin_round_rebuilds(&k, &b);
    }
}

fn assert_pin_round_rebuilds(k: &Kernel, b: &Brep) {
    let mut definitions = 0;
    for f in b.faces().ids() {
        let s = face::surface(b, f).unwrap().unwrap();
        if s.procedural_blend().is_some() {
            let record = exact_to_record(k, s).unwrap();
            let rebuilt = exact_rebuild(k, &record).unwrap();
            assert_eq!(exact_to_record(k, &rebuilt).unwrap(), record);
            definitions += 1;
        }
    }
    assert_eq!(definitions, 1);
}

/// A pin of radius 2 standing on a plate whose top is the plane z = x tan 60 degrees, its
/// foot rounded (the fork's capi test of c11eeb6). The touch arc is progressive while
/// (R + r)^2 - r (R + r) / cos a > 0, zero at r = R cos a / (1 - cos a) = 2: r2.2 is refused
/// naming 2 (the fork's build: "a radius below 2 fits", fit 1.9899999999991815, the open
/// bound less a thousand edge tolerances of 1e-5), and r1.8 builds (the fork's volume
/// 32500.37689795169). The fold's bound keeps its fork number: the branch that sizes it is
/// the port of the fork's, unchanged, and #2401's clause above it is for the ball that does
/// not fit, not for a fold.
fn pin_on_a_slope(k: &mut Kernel) -> Brep {
    let a = std::f64::consts::PI / 3.0;
    let (ca, sa) = (det::cos(a), det::sin(a));
    let mut slab = create_box(k, Point3::new(-20.0, -20.0, -20.0), 40.0, 40.0, 20.0).unwrap();
    let m = [
        [ca, 0.0, sa, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [-sa, 0.0, ca, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    transform_matrix(k, &mut slab, &m, true).unwrap();
    let pin = create_cylinder(k, Point3::new(0.0, 0.0, -30.0), 2.0, 60.0).unwrap();
    boolean_union(k, slab, pin).unwrap()
}

#[test]
fn a_round_at_a_pin_on_a_slope_folds_past_two() {
    let mut k = kernel();
    let mut b = pin_on_a_slope(&mut k);
    let refusal = round(&mut k, &mut b, Point3::new(0.0, 2.0, 0.0), 2.2).expect_err("refused");
    eprintln!("{} fit {:?}", refusal.comment, refusal.fit);
    assert_eq!(refusal.reason, Some(NoRoomReason::BallsFold));
    assert!(refusal.comment.starts_with("Fillet Error: the rolling ball of radius 2.2 folds over itself along the edge (its touch circles move back): a radius below 2 fits"), "{}", refusal.comment);
    let (fit, kind, on_edge) = refusal.fit.expect("a fit");
    assert_eq!(kind, FitKind::Radius);
    assert!(on_edge);
    assert!(
        (fit - (2.0 - 0.01)).abs() < 1e-9,
        "{fit} vs closed form 2 less the margin"
    );
    assert!((fit - 1.9899999999991815).abs() < 1e-9, "{fit} vs fork");

    let mut k = kernel();
    let mut b = pin_on_a_slope(&mut k);
    round(&mut k, &mut b, Point3::new(0.0, 2.0, 0.0), 1.8)
        .map_err(|r| r.comment)
        .unwrap();
    stitch_and_orient(&mut k, &mut b, &StitchAndOrientOptions::default()).unwrap();
    let v = volume(&k, &mut b);
    eprintln!("r1.8 volume {v}");
    assert!((v - 32500.37689795169).abs() <= 1e-7 * v, "{v}");
}
