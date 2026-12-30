//! Issue #1776: a plus profile's reflex corners reversed upstream's weighted-turns
//! `ComputeCrvsNormal`, so outward and inward drafts were exchanged. The area
//! normal gives each corner rule the requested direction, checked against
//! closed-form volumes.
#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use solidcore::curve::curve::Curve;
use solidcore::curve::ellipse::Ellipse;
use solidcore::curve::line::Line;
use solidcore::geom::attribute::{AttributeStore, ObjectKey};
use solidcore::mass::integrator::properties::{brep_volume, PropertyAttributes};
use solidcore::math::det;
use solidcore::sweep::api_brep::{
    create_taper_extrude_with_corner, OffsetCornerType, TaperExtrude,
};
use solidcore::topology::brep::p2::is_manifold_solid;
use solidcore::{Kernel, Vec3};

/// Width 10, arm length 30: area 1300, perimeter 280, eight convex and four
/// reflex corners. Offsets up to `10 tan(10 degrees)` preserve this topology.
fn plus() -> Vec<Curve> {
    let points = [
        (-5.0, -35.0),
        (5.0, -35.0),
        (5.0, -5.0),
        (35.0, -5.0),
        (35.0, 5.0),
        (5.0, 5.0),
        (5.0, 35.0),
        (-5.0, 35.0),
        (-5.0, 5.0),
        (-35.0, 5.0),
        (-35.0, -5.0),
        (-5.0, -5.0),
    ];
    points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .map(|(&(x1, y1), &(x2, y2))| {
            Curve::from(
                Line::create_line_segment(3, Vec3::new(x1, y1, 0.0), Vec3::new(x2, y2, 0.0), None)
                    .unwrap(),
            )
        })
        .collect()
}

fn expected_volume(outward: bool, round: bool) -> f64 {
    let offset = 10.0 * det::tan(10.0_f64.to_radians());
    let sign = if outward { 1.0 } else { -1.0 };
    let quadratic = if !round {
        4.0
    } else if outward {
        2.0 * std::f64::consts::PI - 4.0
    } else {
        8.0 - std::f64::consts::PI
    };
    // Integrate A(z) = 1300 + sign * 280 d(z) + quadratic * d(z)^2.
    10.0 * (1300.0 + sign * 140.0 * offset + quadratic * offset * offset / 3.0)
}

fn drafted_volume(outward: bool, corner: OffsetCornerType) -> f64 {
    let mut kernel = Kernel::default();
    let curves = plus();
    let refs: Vec<_> = curves.iter().map(Some).collect();
    let draft = if outward { -10.0 } else { 10.0 };
    let result =
        create_taper_extrude_with_corner(&mut kernel, &refs, 10.0, draft, 3, corner).unwrap();
    let TaperExtrude::Solid(mut brep) = result else {
        panic!("unexpected refusal: {result:?}");
    };
    assert!(is_manifold_solid(&brep).unwrap());
    let store = AttributeStore::default();
    let key_of = |_| ObjectKey(0);
    let attributes = PropertyAttributes {
        store: &store,
        key_of: &key_of,
    };
    brep_volume(&kernel, &mut brep, 1e-9, &attributes).unwrap()
}

fn assert_volume(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 1e-9 * actual.abs().max(expected.abs()),
        "volume {actual}, expected {expected}"
    );
}

#[test]
fn area_normal_gives_both_mitred_rules_the_requested_draft() {
    for corner in [
        OffsetCornerType::LinearExtension,
        OffsetCornerType::CurveExtension,
    ] {
        for outward in [false, true] {
            assert_volume(
                drafted_volume(outward, corner),
                expected_volume(outward, false),
            );
        }
    }
}

#[test]
fn area_normal_gives_round_corners_the_requested_draft() {
    for outward in [false, true] {
        assert_volume(
            drafted_volume(outward, OffsetCornerType::FilletCorner),
            expected_volume(outward, true),
        );
    }
}

// ---- #16003: round corners at a tip, where the outline turns back by half a turn ----

const PI: f64 = std::f64::consts::PI;

fn p(x: f64, y: f64) -> Vec3 {
    Vec3::new(x, y, 0.0)
}

/// The closed outline through `points`, the side from point `i` to the next an arc through
/// `mid` for each `(i, mid)` in `arcs`.
fn outline(points: &[Vec3], arcs: &[(usize, Vec3)]) -> Vec<Curve> {
    let k = Kernel::default();
    (0..points.len())
        .map(|i| {
            let (a, b) = (points[i], points[(i + 1) % points.len()]);
            match arcs.iter().find(|(j, _)| *j == i) {
                Some((_, mid)) => {
                    Curve::from(Ellipse::circle_from_3_points(&k, a, *mid, b, 3, false).unwrap())
                }
                None => Curve::from(Line::create_line_segment(3, a, b, None).unwrap()),
            }
        })
        .collect()
}

/// The point of the circle about `c` of radius `r` at `degrees`.
fn on_circle(c: Vec3, r: f64, degrees: f64) -> Vec3 {
    let a = degrees.to_radians();
    c + r * p(det::cos(a), det::sin(a))
}

/// `curves` drafted by `draft` degrees over `height` with round corners: its faces, edges and
/// vertices, and its volume.
fn rounded(curves: &[Curve], height: f64, draft: f64) -> ([usize; 3], f64) {
    let (counts, volume, _) = rounded_with_edges(curves, height, draft);
    (counts, volume)
}

/// [`rounded`], with nine points along each edge.
fn rounded_with_edges(
    curves: &[Curve],
    height: f64,
    draft: f64,
) -> ([usize; 3], f64, Vec<Vec<Vec3>>) {
    let mut k = Kernel::default();
    let refs: Vec<_> = curves.iter().map(Some).collect();
    let corner = OffsetCornerType::FilletCorner;
    let made = create_taper_extrude_with_corner(&mut k, &refs, height, draft, 3, corner).unwrap();
    let TaperExtrude::Solid(mut b) = made else {
        panic!("refused: {made:?}");
    };
    assert!(is_manifold_solid(&b).unwrap(), "not a closed solid");
    let store = AttributeStore::default();
    let key_of = |_| ObjectKey(0);
    let attributes = PropertyAttributes {
        store: &store,
        key_of: &key_of,
    };
    let counts = [
        b.face_list().len(),
        b.edge_list().len(),
        b.vertex_list().len(),
    ];
    let edges = b
        .edge_list()
        .iter()
        .filter_map(|&e| b.edge(e).unwrap().curve.as_ref())
        .map(|curve| {
            let along = curve.natural_interval();
            (0..=8)
                .map(|i| along.evaluate(f64::from(i) / 8.0))
                .map(|t| curve.evaluate_point(&k, t).unwrap())
                .collect()
        })
        .collect();
    let volume = brep_volume(&k, &mut b, 1e-9, &attributes).unwrap();
    (counts, volume, edges)
}

/// The volume over `height` of the section `area + slope d + bend d^2`, `d` growing to `top`.
fn steiner(height: f64, top: f64, [area, slope, bend]: [f64; 3]) -> f64 {
    height * (area + 0.5 * slope * top + bend * top * top / 3.0)
}

/// The volume over `height` of the section `area(d)`, `d` growing to `top`: Simpson's rule over s
/// with d = top s^2, in which a section with a tip that closes is smooth.
fn integrated(height: f64, top: f64, area: impl Fn(f64) -> f64) -> f64 {
    let of = |s: f64| 2.0 * s * area(top * s * s);
    let steps = 2000;
    let step = 1.0 / f64::from(steps);
    let sum: f64 = (0..steps)
        .map(|i| {
            let s = f64::from(i) * step;
            of(s) + 4.0 * of(s + 0.5 * step) + of(s + step)
        })
        .sum();
    height * sum * step / 6.0
}

/// The issue's smaller outline: 5 wide, the side x = 5 running up to a tip at (5, 7.5), where
/// an arc of radius 2.5 about (2.5, 7.5) leaves it tangentially, back down.
fn horn() -> Vec<Curve> {
    let points = [
        p(2.5, 5.0),
        p(0.0, 5.0),
        p(0.0, 0.0),
        p(5.0, 0.0),
        p(5.0, 7.5),
    ];
    outline(&points, &[(4, on_circle(p(2.5, 7.5), 2.5, -45.0))])
}

/// Drafted out, the horn's section at d is every point within d of it: `A + P d + pi d^2`, its
/// tip rounded by half a turn about it. Its side wall there is a cone standing on the tip: five
/// walls, a cone at each of three square corners and at the tip, and two caps.
#[test]
fn a_tip_drafted_out_gets_a_cone_about_it() {
    let area = 25.0 + 2.5 * 2.5 * (1.0 - 0.25 * PI);
    let around = 20.0 + 2.5 * 0.5 * PI;
    for (height, draft) in [(1.0, 1.0_f64), (1.0, 30.0), (0.2, 30.0), (2.0, 45.0)] {
        let top = height * det::tan(draft.to_radians());
        let (counts, volume, edges) = rounded_with_edges(&horn(), height, -draft);
        assert_eq!(counts, [11, 23, 14], "{draft} degrees over {height}");
        // the cone's rim: half a circle of radius `top` about the tip, over it
        let tip = Vec3::new(5.0, 7.5, height);
        let rims = edges.iter().filter(|edge| {
            let far = |q: &Vec3| (q.distance(tip) - top).abs() < 1e-7;
            edge.iter().all(far) && edge[4].distance(tip + p(0.0, top)) < 1e-7
        });
        assert_eq!(rims.count(), 1, "{draft} degrees over {height}");
        assert_volume(volume, steiner(height, top, [area, around, PI]));
    }
}

/// Drafted in, no corner of the horn opens, so there is nothing to round: the side comes in to
/// x = 5 - d, the arc grows to 2.5 + d about its centre, and they meet sqrt(10 d) below the tip's
/// height. The section is what lies under the arc, `w = 2.5 - d` wide, and beside it.
#[test]
fn a_tip_drafted_in_runs_back_along_its_seam() {
    let section = |d: f64| {
        let (w, r) = (2.5 - d, 2.5 + d);
        let under = w * (10.0 * d).sqrt() + r * r * det::asin(w / r);
        w * (5.0 - 2.0 * d) + w * (7.5 - d) - 0.5 * under
    };
    for (height, draft) in [(1.0, 1.0_f64), (1.0, 30.0), (0.2, 30.0)] {
        let top = height * det::tan(draft.to_radians());
        let (counts, volume, edges) = rounded_with_edges(&horn(), height, draft);
        assert_eq!(counts, [7, 15, 10], "{draft} degrees over {height}");
        // the seam from the tip: the side at x = 5 - d, sqrt(10 d) below the tip, all the way up
        let seams = edges.iter().filter(|edge| {
            let on = |q: &Vec3| {
                let d = q.z * top / height;
                (q.x - 5.0 + d).abs() < 1e-7 && ((7.5 - q.y).powi(2) - 10.0 * d).abs() < 1e-6
            };
            edge.iter().all(on) && (edge[8].z - edge[0].z).abs() > 0.5 * height
        });
        assert_eq!(seams.count(), 1, "{draft} degrees over {height}");
        assert_volume(volume, integrated(height, top, section));
    }
}

/// The report's window: an arc of radius 746.6 that touches the side x = 406, one of the two
/// pieces that run out to a tip there. The same rule: `A + P d + pi d^2`, three walls, three
/// cones and two caps.
#[test]
fn the_reports_window_drafted_out_gets_a_cone_about_its_tip() {
    let (r, up) = (746.6148244733217, 223.65345387045102);
    let centre = p(406.0 - r, 0.0);
    let turn = det::asin(up / r);
    let across = (r * r - up * up).sqrt();
    let curves = outline(
        &[p(406.0, up), centre + p(across, up), p(406.0, 0.0)],
        &[(1, on_circle(centre, r, 0.5 * turn.to_degrees()))],
    );
    let area = r * up - 0.5 * (up * across + r * r * turn);
    let around = up + (r - across) + r * turn;
    for draft in [1.0_f64, 15.0] {
        let top = 20.0 * det::tan(draft.to_radians());
        let (counts, volume) = rounded(&curves, 20.0, -draft);
        assert_eq!(counts, [8, 15, 9], "{draft} degrees");
        assert_volume(volume, steiner(20.0, top, [area, around, PI]));
    }
}

/// Two arcs that touch from inside, of radius 5 about (0, 0) and 3 about (2, 0), bend the same way
/// at the tip (5, 0) between them, one more than the other: the half above y = 0 drafted out.
#[test]
fn a_tip_between_two_arcs_drafted_out_gets_a_cone_about_it() {
    let curves = outline(
        &[p(5.0, 0.0), p(-5.0, 0.0), p(-1.0, 0.0)],
        &[(0, p(0.0, 5.0)), (2, p(2.0, 3.0))],
    );
    let top = det::tan(30.0_f64.to_radians());
    let (counts, volume) = rounded(&curves, 1.0, -30.0);
    assert_eq!(counts, [8, 15, 9]);
    assert_volume(volume, steiner(1.0, top, [8.0 * PI, 8.0 * PI + 4.0, PI]));
}

/// A slot that runs in to a tip at (5, 3), between the side x = 5 and an arc of radius 2.5 about
/// (7.5, 3): there the outline turns back the other way, and the draft in opens it. The slot's end
/// is rounded about the tip, half a disc (pi d^2 / 2); each of the five square corners keeps its
/// d^2, and the arc its quarter (pi d^2 / 4).
#[test]
fn a_slots_tip_drafted_in_gets_a_cone_about_it() {
    let points = [
        p(0.0, 0.0),
        p(10.0, 0.0),
        p(10.0, 5.5),
        p(7.5, 5.5),
        p(5.0, 3.0),
        p(5.0, 10.0),
        p(0.0, 10.0),
    ];
    let curves = outline(&points, &[(3, on_circle(p(7.5, 3.0), 2.5, 135.0))]);
    let area = 50.0 + 15.0 + 6.25 + 6.25 * 0.25 * PI;
    let around = 40.0 + 2.5 * 0.5 * PI;
    let top = det::tan(30.0_f64.to_radians());
    let (counts, volume) = rounded(&curves, 1.0, 30.0);
    assert_eq!(counts, [10, 23, 15]);
    assert_volume(volume, steiner(1.0, top, [area, -around, 5.0 - 0.25 * PI]));
}

/// Any corner beside an arc runs along a conic as it closes, not only a tip: a half disc of radius
/// 10 drafted in has nothing to round either, and its section is what a disc of radius 10 - d
/// keeps above the line d from its centre. The offset method made its two seams straight, and the
/// solid too small by a ten-thousandth of it at 20 degrees.
#[test]
fn a_corner_beside_an_arc_drafted_in_runs_along_its_conic() {
    let curves = outline(&[p(-10.0, 0.0), p(10.0, 0.0)], &[(1, p(0.0, 10.0))]);
    let section = |d: f64| {
        let r = 10.0 - d;
        r * r * det::acos(d / r) - d * (r * r - d * d).sqrt()
    };
    for draft in [1.0_f64, 20.0] {
        let top = det::tan(draft.to_radians());
        let (counts, volume) = rounded(&curves, 1.0, draft);
        assert_eq!(counts, [4, 6, 4], "{draft} degrees");
        assert_volume(volume, integrated(1.0, top, section));
    }
}
