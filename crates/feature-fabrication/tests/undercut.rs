//! Undercut checks of whole bodies, against areas worked out by hand (mm²).
#![allow(clippy::unwrap_used)]

use std::f64::consts::{PI, TAU};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use cad_geom::det::DetMath;
use cad_geom::vec_geom::Vec3Geom;
use cad_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_feature_fabrication::undercut::{FREE_TOLERANCE, FaceUndercut, Reason, Undercuts, report_body};
use solidcraft_kernel::ops::transform;
use solidcraft_kernel::query::Query;
use solidcraft_kernel::{
    Body, BoolOp, FaceSurface, KernelError, Stop, as_surface, boolean, box_solid, cylinder, extrude, extrude_whole_sides, face_surface, join_apart,
    mesh_body, revolve, revolve_whole_sides, sphere, step_import, torus,
};
use solidcraft_kernel_api::watch::{Watch, watching};

const Z: [f64; 3] = [0.0, 0.0, 1.0];

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

/// The box with its least corner at `at`.
fn block(at: [f64; 3], size: [f64; 3]) -> Body {
    box_solid(at.into(), v(at[0] + size[0], at[1] + size[1], at[2] + size[2])).unwrap()
}

/// An upright cylinder from `z` up.
fn rod(x: f64, y: f64, z: [f64; 2], radius: f64) -> Body {
    cylinder(v(x, y, z[0]), Vec3::Z, radius, z[1] - z[0]).unwrap()
}

fn cut(a: &Body, b: &Body) -> Body {
    boolean(a, b, BoolOp::Cut).unwrap().unwrap()
}

fn join(a: &Body, b: &Body) -> Body {
    boolean(a, b, BoolOp::Union).unwrap().unwrap()
}

fn groups(f: &FaceUndercut) -> [f64; 7] {
    [f.side_a, f.side_b, f.straight, f.undercut, f.possible, f.sealed, f.unchecked]
}

/// What must hold for every report: each face's groups add up to the kernel's area, no number is
/// negative or not finite, blockers are in order, and a place is given with every undercut.
fn sound(body: &Body, report: &Undercuts) {
    assert_eq!(report.faces.len(), body.face_count());
    for (i, f) in report.faces.iter().enumerate() {
        assert!(groups(f).iter().chain(&f.error).chain(&f.area).chain(f.at.iter().flatten()).all(|n| n.is_finite()), "face {i}: {f:?}");
        assert!(groups(f).iter().chain(&f.error).all(|n| *n >= 0.0), "face {i}: {f:?}");
        let sum: f64 = groups(f).iter().sum();
        assert_eq!(f.area, body.face_area(i).unwrap(), "face {i}");
        assert!((sum - f.area.unwrap_or(0.0)).abs() <= 1e-9 * f.area.unwrap_or(0.0), "face {i}: {sum}, {f:?}");
        assert!(f.blocked_by.is_sorted_by(|a, b| a < b) && f.blocked_by.iter().all(|b| *b < body.face_count()), "face {i}: {f:?}");
        let found = f.undercut > 0.0 || f.possible > 0.0;
        assert_eq!((f.at.is_some(), !f.blocked_by.is_empty()), (found, found), "face {i}: {f:?}");
        assert_eq!(f.reason.is_some(), f.unchecked > 0.0 || f.area.is_none(), "face {i}: {f:?}");
        assert!(f.approximate || f.error.is_none_or(|e| e == 0.0), "face {i}: {f:?}");
        let exact = matches!(face_surface(body, i), Some(FaceSurface::Plane { .. } | FaceSurface::Cylinder { .. }));
        assert!(exact || f.error.is_none(), "face {i}: {f:?}");
        // What is free says down to what size.
        assert!(f.free_tolerance >= 0.004 || f.side_a + f.side_b + f.straight == 0.0, "face {i}: {f:?}");
    }
}

fn checked(body: &Body, pull: [f64; 3], limit: Option<u64>) -> Undercuts {
    let report = report_body(body, pull, limit).unwrap();
    sound(body, &report);
    report
}

fn check(body: &Body, pull: [f64; 3]) -> Undercuts {
    let report = checked(body, pull, None);
    assert!(!report.limit_reached && report.steps > 0);
    report
}

/// Side A, side B, straight, undercut, possible, sealed and unchecked, over all faces.
fn totals(report: &Undercuts) -> [f64; 7] {
    report.faces.iter().map(groups).fold([0.0; 7], |sum, g| std::array::from_fn(|i| sum[i] + g[i]))
}

/// The areas against `want`, within 0.05% of each and nothing at all where 0 is wanted.
fn areas(report: &Undercuts, want: [f64; 7]) {
    let got = totals(report);
    for (g, w) in got.iter().zip(want) {
        assert!((g - w).abs() <= 5e-4 * w, "{got:?}, not {want:?}");
    }
}

fn near(got: f64, want: f64, within: f64) {
    assert!((got - want).abs() <= within, "{got}, not {want}");
}

/// The faces for which `is` holds.
fn faces(report: &Undercuts, is: impl Fn(&FaceUndercut) -> bool) -> Vec<usize> {
    (0..report.faces.len()).filter(|&i| is(&report.faces[i])).collect()
}

/// Whether nothing is known of the face but its area, for `reason`.
fn wholly(f: &FaceUndercut, reason: Reason) -> bool {
    f.reason == Some(reason) && f.area == Some(f.unchecked)
}

/// Box 40 × 20 × 30 with a hole of radius 3 along Z.
fn crossed() -> Body {
    cut(&block([0.0; 3], [40.0, 20.0, 30.0]), &rod(20.0, 10.0, [-5.0, 35.0], 3.0))
}

/// A base, a post at its end and a roof on the post, reaching over the base.
fn arm() -> Body {
    let post = join(&block([0.0; 3], [40.0, 30.0, 10.0]), &block([0.0, 0.0, 10.0], [10.0, 30.0, 10.0]));
    join(&post, &block([0.0, 0.0, 20.0], [30.0, 30.0, 5.0]))
}

const ARM: [f64; 7] = [1200.0, 1200.0, 2500.0, 1500.0, 0.0, 0.0, 0.0];

/// Box 60 × 30 × 20 with a hole of radius 4 at 45° through its middle.
fn slanted() -> Body {
    cut(&block([0.0; 3], [60.0, 30.0, 20.0]), &cylinder(v(0.0, 15.0, -20.0), v(1.0, 0.0, 1.0), 4.0, 90.0).unwrap())
}

/// A cylinder with a round cavity, closed all round.
fn hollow() -> Body {
    cut(&rod(0.0, 0.0, [0.0, 40.0], 20.0), &rod(0.0, 0.0, [5.0, 35.0], 12.0))
}

/// The same with a narrow neck through its top.
fn jar() -> Body {
    cut(&hollow(), &rod(0.0, 0.0, [30.0, 45.0], 4.0))
}

/// `side` × `side` posts with a cap each, on a plate.
fn posts(side: usize) -> Body {
    let mut tools = Vec::new();
    for i in 0..side * side {
        let [x, y] = [i % side, i / side].map(|n| 17.0 + 14.0 * n as f64);
        tools.push(join(&rod(x, y, [4.0, 15.0], 2.0), &rod(x, y, [15.0, 18.0], 5.0)));
    }
    let tools = join_apart(&tools).unwrap().unwrap();
    join(&block([0.0; 3], [300.0, 300.0, 5.0]), &tools)
}

fn fixture(path: &str) -> String {
    std::fs::read_to_string(format!("{}/../../{path}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

/// The only body of a STEP text.
fn import(text: &str) -> Body {
    let mut bodies = step_import(text).unwrap().bodies;
    assert_eq!(bodies.len(), 1);
    bodies.remove(0).body
}

#[test]
fn a_cross_hole_is_undercut() {
    let body = crossed();
    let report = check(&body, [0.0, 1.0, 0.0]);
    // 40 × 30 twice; 2 × 20 × 30 + 2 (40 × 20 - 9π); 2π × 3 × 30.
    areas(&report, [1200.0, 1200.0, 2743.45, 565.49, 0.0, 0.0, 0.0]);
    let hole = faces(&report, |f| f.undercut > 0.0);
    let [i] = hole[..] else { panic!("{hole:?}") };
    let f = &report.faces[i];
    assert_eq!((f.blocked_by.as_slice(), f.approximate, f.error, Some(f.undercut)), (&[i][..], false, Some(0.0), f.area));
    let at = f.at.unwrap();
    near((at[0] - 20.0).det_hypot(at[1] - 10.0), 3.0, 1e-6);
    assert!((0.0..=30.0).contains(&at[2]));
}

#[test]
fn the_same_hole_is_free_along_its_axis() {
    // 2 (800 - 9π); the four sides 2 × 60 × 30, and the hole.
    let end = 800.0 - 9.0 * PI;
    areas(&check(&crossed(), Z), [end, end, 3600.0 + 180.0 * PI, 0.0, 0.0, 0.0, 0.0]);
}

#[test]
fn an_arm_is_undercut_under_its_roof() {
    let report = check(&arm(), Z);
    areas(&report, ARM);
    assert!(report.faces.iter().all(|f| !f.approximate && f.error == Some(0.0)));
}

#[test]
fn turning_the_pull_round_swaps_the_sides() {
    for body in [arm(), jar(), slanted()] {
        let [a, b, straight, undercut, ..] = totals(&check(&body, Z));
        let turned = totals(&check(&body, [0.0, 0.0, -1.0]));
        for (got, want) in turned.iter().zip([b, a, straight, undercut, 0.0, 0.0, 0.0]) {
            near(*got, want, 1e-6 * want);
        }
    }
}

#[test]
fn a_part_turned_with_its_pull_measures_the_same() {
    // A turn by `angle` about X takes Z to (0, -sin, cos).
    for (body, want) in [(arm(), ARM), (jar(), totals(&check(&jar(), Z))), (slanted(), totals(&check(&slanted(), Z)))] {
        for angle in [0.7f64, 2.0] {
            let turned = transform(&body, v(3.0, -4.0, 5.0), v(1.0, 2.0, 3.0), Vec3::X, angle).unwrap();
            areas(&check(&turned, [0.0, -angle.det_sin(), angle.det_cos()]), want);
        }
    }
}

#[test]
fn a_flat_sided_slot_under_a_slit_is_exact() {
    // Box 60 × 40 × 30; a slot 2 wide through it along Y, z 5–25, open to the top by a slit
    // as wide over y 0–10.
    let slotted = cut(&block([0.0; 3], [60.0, 40.0, 30.0]), &block([29.0, -5.0, 5.0], [2.0, 50.0, 20.0]));
    let body = cut(&slotted, &block([29.0, -5.0, 20.0], [2.0, 15.0, 20.0]));
    let report = check(&body, Z);
    // Stuck over y 10–40: the two walls 30 × 20 each, the floor and the roof 2 × 30 each.
    // Side A: the top less the slit, 2400 - 20, and the floor under it, 20.
    // Straight: outside 2 × 40 × 30 + 2 × (60 × 30 - 2 × 20) less the slit's mouth 2 × 5;
    // inside, the walls under and in the slit 2 × 10 × 25, and the slit's end 2 × 5.
    areas(&report, [2400.0, 2400.0, 5920.0 - 10.0 + 500.0 + 10.0, 1320.0, 0.0, 0.0, 0.0]);
    assert!(report.faces.iter().all(|f| !f.approximate && f.error == Some(0.0)));
    assert_eq!(faces(&report, |f| f.undercut > 0.0 && f.straight > 0.0).len(), 2);
}

#[test]
fn a_thin_lug_shades_the_plate() {
    let plate = join(&block([0.0; 3], [100.0, 100.0, 10.0]), &block([0.0, 0.0, 10.0], [2.0, 100.0, 20.0]));
    let body = join(&plate, &block([2.0, 50.3, 25.0], [18.0, 0.5, 0.5]));
    // The lug's underside and its shadow, 18 × 0.5 each, and the wall under it, 0.5 × 15.
    near(totals(&check(&body, Z))[3], 25.5, 25.5 * 5e-4);
}

#[test]
fn a_slanted_hole_says_it_is_approximate() {
    let report = check(&slanted(), Z);
    // The hole is 2π × 4 × 20√2 = 710.86. From each half, ∫ 4 √2 (8√2 sin t) dt over 0..π =
    // 128 gets out.
    let want = 710.861 - 256.0;
    near(totals(&report)[3], want, 0.3);
    let hole = faces(&report, |f| f.undercut > 0.0);
    let [i] = hole[..] else { panic!("{hole:?}") };
    let f = &report.faces[i];
    let error = f.error.unwrap();
    assert!(f.approximate && error < 1.0 && (f.undercut - want).abs() <= error, "{f:?}");
}

#[test]
fn a_jar_traps_all_but_its_neck() {
    let report = check(&jar(), Z);
    // The cavity's wall 2π × 12 × 30, and its floor and roof π (144 - 16) each.
    near(totals(&report)[3], 3066.19, 3066.19 * 5e-4);
    assert_eq!(totals(&report)[4..], [0.0; 3]);
}

#[test]
fn a_sealed_hollow_is_its_own_group() {
    let ball = cut(&block([0.0; 3], [40.0; 3]), &sphere(v(20.0, 20.0, 20.0), 8.0).unwrap());
    // 2π × 12 × 30 + 2π × 144, and 4π × 64.
    for (body, want) in [(hollow(), 3166.73), (ball, 804.25)] {
        let report = check(&body, Z);
        near(totals(&report)[5], want, want * 5e-4);
        assert_eq!([totals(&report)[3], totals(&report)[4], totals(&report)[6]], [0.0; 3]);
    }
}

#[test]
fn everything_inside_a_sealed_hollow_is_sealed() {
    let cube = |half: f64| block([-half; 3], [2.0 * half; 3]);
    let shell = cut(&cube(50.0), &cube(40.0));
    let body = cut(&join(&cube(20.0), &shell), &cube(10.0));
    // 6 × (80² + 40² + 20²).
    areas(&check(&body, Z), [10_000.0, 10_000.0, 40_000.0, 0.0, 0.0, 50_400.0, 0.0]);
}

#[test]
fn solids_pressed_together_are_stuck_there() {
    let body = join_apart(&[block([0.0; 3], [10.0; 3]), block([10.0, 0.0, 0.0], [10.0; 3])]).unwrap().unwrap();
    assert_eq!(body.material_region_count(), 2);
    areas(&check(&body, Z), [200.0, 200.0, 600.0, 200.0, 0.0, 0.0, 0.0]);
}

/// A face 100 high and 5e-6 off the pull looks 0.0005 thin from there. It is stuck all the same,
/// whichever way it looks.
#[test]
fn a_steep_face_under_a_roof_is_stuck_whichever_way_it_leans() {
    let body = join(&block([0.0; 3], [100.0; 3]), &block([-50.0, 0.0, 100.0], [200.0, 100.0, 10.0]));
    for angle in [0.0f64, 0.6, 0.25 * PI, 0.5 * PI, 2.5] {
        let turned = transform(&body, Vec3::ZERO, Vec3::ZERO, Vec3::Z, angle).unwrap();
        let report = check(&turned, [5e-6 * angle.det_cos(), 5e-6 * angle.det_sin(), 1.0]);
        // The wall 100 × 100; the roof's band over it is 100 × 0.0005.
        near(totals(&report)[3], 10_000.0, 0.1);
        assert_eq!(faces(&report, |f| f.undercut > 9999.0).len(), 1);
    }
}

/// A block 40 × 30 × 20, narrower above: each of its four walls leans in by 1°.
fn drafted() -> Body {
    let (low, high, lean) = (-60.0, 140.0, PI / 180.0);
    let outside = [
        (block([40.0, low, low], [50.0, high, high]), v(40.0, 0.0, 0.0), Vec3::Y, -lean),
        (block([-50.0, low, low], [50.0, high, high]), Vec3::ZERO, Vec3::Y, lean),
        (block([low, 30.0, low], [high, 50.0, high]), v(0.0, 30.0, 0.0), Vec3::X, lean),
        (block([low, -50.0, low], [high, 50.0, high]), Vec3::ZERO, Vec3::X, -lean),
    ];
    outside.iter().fold(block([0.0; 3], [40.0, 30.0, 20.0]), |body, (tool, at, axis, angle)| {
        cut(&body, &transform(tool, Vec3::ZERO, *at, *axis, *angle).unwrap())
    })
}

/// Steep walls make much of any small width, so what comes free must still read so.
#[test]
fn drafted_walls_come_free() {
    let clear = |body: &Body, pull: [f64; 3]| {
        let report = check(body, pull);
        assert_eq!(totals(&report)[3..], [0.0; 4], "{pull:?}: {report:#?}");
    };
    let plate = block([-30.0, -30.0, -5.0], [100.0, 90.0, 5.0]);
    let on_a_plate = join(&plate, &drafted());
    // 1° is 0.01745, so the walls stay on their sides.
    for pull in [Z, [1e-5, 0.0, 1.0], [2e-5, -3e-5, 1.0], [0.003, 0.002, 1.0], [0.0, 0.01, 1.0]] {
        clear(&drafted(), pull);
        clear(&on_a_plate, pull);
    }
    // A round boss half sunk into the wall that starts at x = 40, once higher and once lower
    // than it; and one beside it, 0.5 off its foot.
    for (x, top) in [(41.0, 30.0), (41.0, 12.0), (45.5, 30.0)] {
        let body = join(&on_a_plate, &rod(x, 15.0, [-1.0, top], 5.0));
        clear(&body, Z);
        for angle in [0.6, 0.5 * PI] {
            clear(&transform(&body, Vec3::ZERO, Vec3::ZERO, Vec3::Z, angle).unwrap(), Z);
        }
    }
}

/// The coarser pass has coarser outlines, so it must not count what is as narrow as their error:
/// it would find the same slivers beside a hole that leans, and make them sure.
#[test]
fn the_coarser_pass_does_not_confirm_a_sliver() {
    let tube = cut(&rod(0.0, 0.0, [0.0, 30.0], 20.0), &rod(0.0, 0.0, [-1.0, 39.0], 3.0));
    let report = check(&tube, [0.05, 0.02, 1.0]);
    // The hole is stuck in part. Nothing lies over the two flat ends.
    let stuck = faces(&report, |f| f.undercut > 0.0);
    let [hole] = stuck[..] else { panic!("{stuck:?}: {report:#?}") };
    near(report.faces[hole].area.unwrap(), 180.0 * PI, 1e-6);
}

/// A wall that is not quite upright is looked up from its outermost corner, so at its other end
/// "free" is as much coarser as it leans.
#[test]
fn a_tall_wall_that_leans_makes_free_coarser() {
    let tall = block([0.0; 3], [10.0, 10.0, 3400.0]);
    let free = |body: &Body, pull: [f64; 3]| check(body, pull).faces.iter().map(|f| f.free_tolerance).fold(0.0, f64::max);
    assert_eq!(FREE_TOLERANCE, 0.004);
    // 0.004 + 0.9e-6 × 3400.
    near(free(&tall, [0.9e-6, 0.0, 1.0]), 0.00706, 1e-8);
    assert_eq!(free(&tall, Z), 0.004);
    assert_eq!(free(&crossed(), [0.0, 1.0, 0.0]), 0.004);
}

#[test]
fn a_face_a_hair_off_the_pull_is_never_free() {
    let body = join(&block([0.0; 3], [100.0; 3]), &block([0.0, -50.0, 100.0], [100.0, 200.0, 10.0]));
    let report = check(&body, [0.0, 5e-6, 1.0]);
    let wall = |y: f64| {
        let found: Vec<_> = (0..body.face_count())
            .filter(|&f| {
                let b = body.face_boxes().unwrap()[f];
                (b.min.y - y).abs() < 1e-3 && (b.max.y - y).abs() < 1e-3 && b.min.z < 50.0
            })
            .collect();
        let [f] = found[..] else { panic!("{found:?}") };
        &report.faces[f]
    };
    // y = 100 faces up by a hair, under the roof; y = 0 faces down.
    let (up, down) = (wall(100.0), wall(0.0));
    near(up.undercut + up.possible + up.unchecked, 10_000.0, 1e-3);
    near(down.side_b + down.unchecked, 10_000.0, 1e-3);
}

/// A channel 18 wide with a rod of radius 10 in it, which touches the floor along a line and
/// is joined to both walls. Along Y, or along X when `turned`.
fn rod_in_a_channel(turned: bool) -> Body {
    let along = |a: f64, b: f64, c: f64| if turned { [b, a, c] } else { [a, b, c] };
    let slot = cut(&block(along(-20.0, 0.0, -10.0), along(40.0, 50.0, 30.0)), &block(along(-9.0, -1.0, 0.0), along(18.0, 52.0, 30.0)));
    let [x, y, z] = along(0.0, 0.0, 10.0);
    join(&slot, &cylinder(v(x, y, z), if turned { Vec3::X } else { Vec3::Y }, 10.0, 50.0).unwrap())
}

/// Halfway across the floor the rod touches it, and beside that line all of the floor is stuck.
#[test]
fn a_floor_under_a_rod_that_touches_it_is_stuck() {
    for turned in [false, true] {
        let body = rod_in_a_channel(turned);
        let report = check(&body, Z);
        // The floor, 18 × 50, the rod's underside between the walls, 2 × asin(0.9) × 10 × 50, and
        // both walls up to where the rod meets them, 10 − √(10² − 9²).
        near(totals(&report)[3], 900.0 + 1119.77 + 564.11, 1.0);
    }
}

/// The halves of a lying rod come free one each way: π × 10 × 30.
#[test]
fn a_lying_rod_comes_free_both_ways() {
    let body = cylinder(v(0.0, 0.0, 0.0), Vec3::Y, 10.0, 30.0).unwrap();
    let report = check(&body, Z);
    areas(&report, [942.478, 942.478, 200.0 * PI, 0.0, 0.0, 0.0, 0.0]);
    // With one flat side the two differ.
    let flat = cut(&body, &block([-20.0, -5.0, -20.0], [40.0, 40.0, 15.0]));
    let round = check(&flat, Z);
    let ([up, down, ..], width) = (totals(&round), 2.0 * 75f64.sqrt());
    near(up, 942.478, 0.5);
    // The flat, and the two strips of the rod under its middle: 2 × asin(0.5) × 10 × 30.
    near(down, width * 30.0 + PI * 100.0, 0.5);
}

/// Pulled along its length the arm has nothing in the way.
#[test]
fn an_arm_is_free_along_its_side() {
    let report = check(&arm(), [0.0, 1.0, 0.0]);
    assert_eq!(totals(&report)[3..], [0.0; 4]);
}

/// A ball over a plate shades only what lies under it, however small that is.
#[test]
fn a_small_ball_shades_only_what_lies_under_it() {
    let body = join_apart(&[block([0.0; 3], [100.0, 100.0, 5.0]), sphere(v(50.0, 50.0, 10.0), 1.0).unwrap()]).unwrap().unwrap();
    let report = check(&body, Z);
    // The plate's top, π × 1², and the ball's lower half, 2π × 1²: nothing is in the way of the
    // plate's underside.
    let stuck = faces(&report, |f| f.undercut > 0.0);
    assert_eq!(stuck.len(), 2, "{report:#?}");
    let top = &report.faces[*stuck.iter().max_by(|a, b| report.faces[**a].area.unwrap().total_cmp(&report.faces[**b].area.unwrap())).unwrap()];
    near(top.undercut, PI, 0.02 * PI);
    near(totals(&report)[3], 3.0 * PI, 0.02 * 3.0 * PI);
    assert_eq!(totals(&report)[4..], [0.0; 3]);
}

#[test]
fn one_solid_shades_another() {
    let body = join(&block([0.0; 3], [20.0, 20.0, 5.0]), &block([5.0, 5.0, 10.0], [10.0, 10.0, 5.0]));
    assert_eq!(body.material_region_count(), 2);
    areas(&check(&body, Z), [400.0, 400.0, 600.0, 200.0, 0.0, 0.0, 0.0]);
}

#[test]
fn moving_the_body_changes_nothing() {
    for body in [jar(), ball_on_a_post()] {
        let moved = transform(&body, v(1e4, -2e4, 5e3), Vec3::ZERO, Vec3::Z, 0.0).unwrap();
        for (got, want) in totals(&check(&moved, Z)).iter().zip(totals(&check(&body, Z))) {
            near(*got, want, 1e-3 * want);
        }
    }
}

#[test]
fn a_longer_pull_is_the_same_pull() {
    let body = arm();
    assert_eq!(check(&body, [0.0, 0.0, 5.0]), check(&body, Z));
}

/// Its square is not a finite number, or is 0, but it has a direction.
#[test]
fn a_huge_or_a_tiny_pull_is_a_pull() {
    let body = arm();
    assert_eq!(check(&body, [1e308; 3]), check(&body, [1.0; 3]));
    assert_eq!(check(&body, [0.0, 0.0, 1e-300]), check(&body, Z));
}

#[test]
fn bad_input_is_refused() {
    let refused = |body: &Body, pull: [f64; 3], why: &str| match report_body(body, pull, None) {
        Err(KernelError::Invalid(said)) => assert!(said.contains(why), "{said}"),
        other => panic!("{why}: {other:?}"),
    };
    let solid = block([0.0; 3], [10.0; 3]);
    refused(&solid, [0.0; 3], "direction");
    refused(&solid, [f64::NAN, 0.0, 1.0], "direction");
    refused(&solid, [0.0, f64::INFINITY, 1.0], "direction");
    let corners = [v(0.0, 0.0, 0.0), v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0)];
    refused(&mesh_body(&corners, &[[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2]]).unwrap(), Z, "mesh");
    refused(&as_surface(&solid).unwrap(), Z, "surface");
    // One face, open all round.
    let sheet = import(&fixture("tests/step-regressions/thread_crest_band.step"));
    assert!(sheet.is_surface() && sheet.face_count() == 1);
    refused(&sheet, Z, "surface");
}

/// Two damaged files. One has lost two of its box's faces, so it is open. The other is closed: a
/// block 40 × 30 × 10 with a pocket 20 × 10 and 0.3 deep, whose floor has the pocket's rim for its
/// outline and no walls round it. Across the pull the floor is a flat face; along it, a wall that
/// is stuck but, looked up from its outline, has nothing in its way. That the outline lies beside
/// the plane shows only against the kernel's own point of the plane, not against a corner.
#[test]
fn a_damaged_import_is_never_clear() {
    let open = import(&fixture("crates/kernel-solidcore/tests/fixtures/loose_step_part.step"));
    match report_body(&open, Z, None) {
        Err(KernelError::Invalid(why)) => assert!(why.contains("surface body"), "{why}"),
        other => panic!("{other:?}"),
    }

    let body = import(&fixture("tests/step-regressions/cr_edgetol_0001.step"));
    for pull in [Z, [1.0, 0.0, 0.0], [0.0, -1.0, 0.0]] {
        let report = check(&body, pull);
        let floor = faces(&report, |f| wholly(f, Reason::NotCovered));
        let [floor] = floor[..] else { panic!("{report:#?}") };
        near(report.faces[floor].unchecked, 200.0, 1e-6);
        // It may be anywhere in its box, which lies partly over the top, 40 × 30 - 20 × 10.
        let top = faces(&report, |f| f.reason == Some(Reason::BehindUnchecked));
        let [top] = top[..] else { panic!("{report:#?}") };
        let top = &report.faces[top];
        near(top.area.unwrap(), 1000.0, 1e-6);
        if pull == Z {
            let b = body.face_boxes().unwrap()[floor];
            near(top.unchecked, (b.max.x - b.min.x) * (b.max.y - b.min.y) - 200.0, 1e-6);
        }
        assert!(top.unchecked > 0.0);
        assert_eq!(totals(&report)[3..6], [0.0; 3]);
    }
}

#[test]
fn an_import_with_loose_edges_still_adds_up() {
    let body = import(&fixture("crates/kernel-solidcore/tests/fixtures/edges-off-their-faces.step"));
    assert_eq!(totals(&check(&body, Z))[3..], [0.0; 4]);
}

/// A block 20 × 10 × 30 with one edge 0.002 off, twice what may lie between two edges that meet.
#[test]
fn an_outline_with_a_gap_is_unreadable() {
    let report = check(&import(&fixture("tests/step-regressions/block_edge_off_its_face.step")), Z);
    let gapped = faces(&report, |f| wholly(f, Reason::Unreadable));
    assert_eq!(gapped.len(), 2, "{report:#?}");
    assert_eq!(totals(&report)[3..6], [0.0; 3]);
}

/// Plate 60 × 60 × 5, a post of radius 3 on it and a ball of radius 10 at the post's top end.
fn ball_on_a_post() -> Body {
    let plate = join(&block([0.0; 3], [60.0, 60.0, 5.0]), &rod(30.0, 30.0, [4.0, 30.0], 3.0));
    join(&plate, &sphere(v(30.0, 30.0, 30.0), 10.0).unwrap())
}

/// The section with these corners `[x, z]`, turned round the axis Z.
fn turned(corners: &[[f64; 2]]) -> Body {
    let corners: Vec<Vec2> = corners.iter().map(|&[x, z]| Vec2::new(x, z)).collect();
    let section = Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() };
    let plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
    revolve(&plane, &[section], Vec2::ZERO, Vec2::new(0.0, 1.0), TAU).unwrap().remove(0)
}

/// Box 40 × 40 × 20 with a round cavity, 10 wide at its floor z = 5 and 5 at the top (radii).
fn tapered_cavity() -> Body {
    // Cut 5 further up than the top: the radius falls by 1 for each 3 up.
    let tool = turned(&[[0.0, 5.0], [10.0, 5.0], [5.0 - 5.0 / 3.0, 25.0], [0.0, 25.0]]);
    cut(&block([-20.0, -20.0, 0.0], [40.0, 40.0, 20.0]), &tool)
}

/// An upright cylinder with an ellipse of half axes `a` and `b` for its section.
fn oval(a: f64, b: f64, z: [f64; 2]) -> Body {
    let quarter = |from: [f64; 2], apex: [f64; 2], to: [f64; 2]| {
        let [a, apex, b] = [from, apex, to].map(|[x, y]| Vec2::new(x, y));
        Seg2::Conic { a, apex, b, w: 0.5f64.sqrt() }
    };
    let segs = vec![
        quarter([a, 0.0], [a, b], [0.0, b]),
        quarter([0.0, b], [-a, b], [-a, 0.0]),
        quarter([-a, 0.0], [-a, -b], [0.0, -b]),
        quarter([0.0, -b], [a, -b], [a, 0.0]),
    ];
    let section = Region2 { outer: Loop2 { segs }, holes: Vec::new() };
    let plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Y };
    extrude(&plane, &[section], z[0], z[1]).unwrap().remove(0)
}

/// The areas against `want`, within 1% of each and nothing at all where 0 is wanted: what is
/// asked of parts with curved faces.
fn about(report: &Undercuts, want: [f64; 7]) {
    let got = totals(report);
    for (g, w) in got.iter().zip(want) {
        assert!((g - w).abs() <= 0.01 * w, "{got:?}, not {want:?}");
    }
}

#[test]
fn a_ball_is_never_undercut() {
    let ball = sphere(v(0.0, 0.0, 0.0), 10.0).unwrap();
    // Across a tilted pull the ball turns over within its pieces, and one of those may lean back. They are
    // cut from four-sided cells, 16 to a quarter turn each way. The ball's quarters are rational arcs, whose
    // steps are widest in their middle: 4 tan(π/8) / 16 = 0.1036 radians, a chord of c = 1.0351. A cell with
    // no side over c lies in a circle of radius c / √2 = 0.732 at most, so its corners are at most A = 4.20°
    // from its own normal. Where that leans back by t, the piece ends A - t over the turn, and leans by
    // 10 sin(A - t) tan(t), which is never over 5 (1 / cos A - 1) = 0.0135.
    let leans = 0.0135;
    for (pull, lean) in [(Z, 0.0), ([1.0, 0.0, 0.0], 0.0), ([0.0, -1.0, 0.0], 0.0), ([1.0, 2.0, 3.0], leans), ([0.3, -0.2, 1.0], leans)] {
        let report = check(&ball, pull);
        // 2π × 10² each way.
        about(&report, [628.32, 628.32, 0.0, 0.0, 0.0, 0.0, 0.0]);
        // 4 × 0.05, and the lean.
        let told = |free: f64| if lean > 0.0 { (0.2 - 1e-9..=0.2 + lean).contains(&free) } else { (free - 0.2).abs() < 1e-3 };
        assert!(report.faces.iter().all(|f| f.approximate && told(f.free_tolerance)), "{pull:?}: {report:#?}");
    }
}

/// The coarser pass cuts these into few pieces, which must still add up to them.
#[test]
fn small_curved_faces_are_checked_too() {
    for radius in [0.05, 0.3, 0.5, 1.0, 2.0] {
        let half = TAU * radius * radius;
        for pull in [Z, [1.0, 2.0, 3.0]] {
            about(&check(&sphere(v(0.0, 0.0, 0.0), radius).unwrap(), pull), [half, half, 0.0, 0.0, 0.0, 0.0, 0.0]);
        }
    }
}

/// A ball of radius 2,000 is cut until its pieces lie within 0.05 of it, and one of radius 5,000 would take
/// too many of them: at least 2 × 1024 columns of 512 steps, where 262,144 are allowed.
#[test]
fn a_ball_too_large_for_its_pieces_is_unreadable() {
    let report = check(&sphere(v(0.0, 0.0, 0.0), 5000.0).unwrap(), Z);
    assert!(!report.faces.is_empty() && report.faces.iter().all(|f| wholly(f, Reason::Unreadable)), "{report:#?}");
}

/// The coarser pass cuts a small round outline into so few pieces that they don't cover the face. That
/// says nothing against what the finer pass found, of the dome or of the plate round it.
#[test]
fn a_shallow_dome_comes_free() {
    for rim in [2.5f64, 3.0, 4.0, 6.0] {
        // A ball of radius 10 that stands out of the top by h, with a rim of this radius.
        let deep = (100.0 - rim * rim).sqrt();
        let body = join(&block([-10.0, -10.0, -20.0], [20.0, 20.0, 20.0]), &sphere(v(0.0, 0.0, -deep), 10.0).unwrap());
        let report = check(&body, Z);
        // The top less the rim's circle, and the dome, 2π × 10 h.
        about(&report, [400.0 - PI * rim * rim + 20.0 * PI * (10.0 - deep), 400.0, 1600.0, 0.0, 0.0, 0.0, 0.0]);
    }
}

/// The dome is too small for the pieces of the coarser pass, so nothing is known of how far off what lies
/// under it is. That is told, and not taken for no error at all. Nor does it take away what the finer
/// pass found free beside the dome, though the dome's stand-in, a box round all of the ball, lies over it.
#[test]
fn an_error_that_was_not_measured_is_not_told() {
    let ball = sphere(v(0.0, 0.0, 20.0), 10.0).unwrap();
    // The lowest part of a ball of radius 10, with a rim of radius 3, over a plate.
    let rim = 20.0 - 91f64.sqrt();
    let cap = cut(&ball, &block([-20.0, -20.0, rim], [40.0; 3]));
    let plate = block([-14.0, -10.0, 0.0], [20.0, 20.0, 5.0]);
    let beside = cylinder(v(8.0, -3.0, 2.0), Vec3::Y, 1.0, 6.0).unwrap();
    let apart = transform(&slanted(), v(100.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0).unwrap();
    let body = join_apart(&[plate, cap, beside, apart]).unwrap().unwrap();
    let report = check(&body, Z);
    let of = |area: f64| {
        let found = faces(&report, |f| f.undercut > 0.0 && (f.area.unwrap() - area).abs() < 0.01);
        let [f] = found[..] else { panic!("{area}: {found:?} {report:#?}") };
        &report.faces[f]
    };
    // The plate's top under the rim, π × 3², and the dome, 2π × 10 (10 - √91).
    let (top, dome) = (of(400.0), of(20.0 * PI * (10.0 - 91f64.sqrt())));
    near(top.undercut, 9.0 * PI, 0.02 * 9.0 * PI);
    assert_eq!((top.approximate, top.error, dome.error), (true, None, None));
    // The hole at 45° is nowhere near: 2π × 4 × 20√2.
    let hole = of(160.0 * 2f64.sqrt() * PI);
    assert!(hole.error.is_some_and(|e| e > 0.0), "{hole:?}");
    // The rod beside the plate, 2π × 6: one half comes free each way.
    let rod = faces(&report, |f| (f.area.unwrap() - 12.0 * PI).abs() < 0.01);
    let [rod] = rod[..] else { panic!("{rod:?} {report:#?}") };
    let rod = &report.faces[rod];
    near(rod.side_a, 6.0 * PI, 0.01 * 6.0 * PI);
    near(rod.side_b, 6.0 * PI, 0.01 * 6.0 * PI);
    assert_eq!((rod.approximate, rod.error, rod.unchecked), (true, None, 0.0));
    assert_eq!(totals(&report)[4..], [0.0; 3]);
}

/// The wall of an oval post is straight, also where the turn of the part leaves its normals a
/// rounding error off level.
#[test]
fn a_turned_oval_post_is_straight() {
    // Half axes 6 and 4: girth 31.731, as below, times 20, and π × 6 × 4 on each end.
    let (end, wall) = (24.0 * PI, 31.731 * 20.0);
    for angle in [0.0f64, 0.7, 2.0] {
        let post = transform(&oval(6.0, 4.0, [0.0, 20.0]), v(3.0, -4.0, 5.0), v(1.0, 2.0, 3.0), Vec3::X, angle).unwrap();
        about(&check(&post, [0.0, -angle.det_sin(), angle.det_cos()]), [end, end, wall, 0.0, 0.0, 0.0, 0.0]);
    }
}

/// Pulled along its axis a ring has a free half each way, 2π² × 20 × 5.
#[test]
fn a_ring_lying_flat_comes_free() {
    let report = check(&torus(v(0.0, 0.0, 0.0), 20.0, 5.0).unwrap(), Z);
    about(&report, [1973.92, 1973.92, 0.0, 0.0, 0.0, 0.0, 0.0]);
}

/// A ball of radius 10 and a block of 2 × 2 × 1 over its middle.
#[test]
fn a_tiny_undercut_on_a_ball_is_only_possible() {
    let body = join_apart(&[sphere(v(0.0, 0.0, 0.0), 10.0).unwrap(), block([-1.0, -1.0, 15.0], [2.0, 2.0, 1.0])]).unwrap().unwrap();
    let report = check(&body, Z);
    let [ball] = faces(&report, |f| f.area.unwrap() > 100.0)[..] else { panic!("{report:#?}") };
    let ball = &report.faces[ball];
    // Under the block lies ∬ 10 / √(100 - x² - y²) over its 2 × 2, which is 4 + (8 / 3) / 200 = 4.013 and
    // next to nothing more. That is 0.32% of the ball's 400 π.
    near(ball.possible, 4.013, 0.05);
    assert_eq!((ball.undercut, ball.error), (0.0, None));
    near(ball.side_a, 200.0 * PI - 4.013, 6.3);
    // The block's underside is flat, and all of it is over the ball.
    let under = faces(&report, |f| f.undercut > 0.0);
    let [under] = under[..] else { panic!("{report:#?}") };
    near(report.faces[under].undercut, 4.0, 1e-9);
}

#[test]
fn a_ball_on_a_post_shades_the_plate() {
    let body = ball_on_a_post();
    let report = check(&body, Z);
    // The ball meets the post √(10² - 3²) = 9.539 under its middle. Stuck are the ball's lower half
    // less the cap in the post, 2π × 10 × 9.539 = 599.38; the plate under it, π (10² - 3²) = 285.88;
    // and the post between them, 2π × 3 × (25 - 9.539) = 291.43.
    let [a, b, straight, undercut, possible, sealed, unchecked] = totals(&report);
    near(undercut, 1176.69, 11.77);
    assert_eq!([possible, sealed, unchecked], [0.0; 3]);
    // The upper half of the ball, 2π × 10², and the plate's top less 10²π. Its underside. Its sides.
    near(a, 3600.0 + 100.0 * PI, 39.1);
    near(b, 3600.0, 1.8);
    near(straight, 1200.0, 1e-6);
    assert!(report.faces.iter().any(|f| f.approximate && f.undercut > 0.0));
    let plate = faces(&report, |f| f.side_a > 0.0 && f.undercut > 0.0 && f.side_a > 1000.0);
    let [plate] = plate[..] else { panic!("{report:#?}") };
    assert!(report.faces[plate].approximate, "{:?}", report.faces[plate]);
    near(report.faces[plate].undercut, 285.88, 2.86);
    // How far off the flat face is can be told, and is told: the shadow is π (10² - 3²). Of the ball it can't.
    let error = report.faces[plate].error.unwrap();
    assert!((report.faces[plate].undercut - 91.0 * PI).abs() <= error && error < 2.86, "{error}");
    let ball = faces(&report, |f| f.undercut > 0.0 && f.error.is_none());
    let [ball] = ball[..] else { panic!("{report:#?}") };
    near(report.faces[ball].undercut, 599.38, 5.99);
    // The plate's top and its underside lie over or under the ball; its sides have nothing near them.
    assert_eq!(report.faces[plate].free_tolerance, 0.2);
    assert_eq!(faces(&report, |f| f.free_tolerance == 0.004).len(), 4);
}

#[test]
fn a_tapered_cavity_is_undercut() {
    let report = check(&tapered_cavity(), Z);
    // Its wall, π (10 + 5) √(15² + 5²) = 745.10, and its floor less the mouth, π (10² - 5²) = 235.62.
    near(totals(&report)[3], 980.71, 9.81);
    assert_eq!(totals(&report)[4..], [0.0; 3]);
}

/// Two slender cones, one upside down over the other. Their sides lean by 0.00005 radians, 50 times what
/// a wall may, so each has one way out only, and the other cone is in it.
#[test]
fn slender_cones_over_each_other_are_stuck() {
    let lower = turned(&[[0.0, 0.0], [0.05, 0.0], [0.0, 1000.0]]);
    let upper = turned(&[[0.0, 1001.0], [0.06, 2201.0], [0.0, 2201.0]]);
    let body = join_apart(&[lower, upper]).unwrap().unwrap();
    let report = check(&body, Z);
    let of = |area: f64| {
        let found = faces(&report, |f| (f.area.unwrap() - area).abs() < 0.01);
        let [f] = found[..] else { panic!("{area}: {found:?} {report:#?}") };
        &report.faces[f]
    };
    // The lower one's side, π × 0.05 × 1000, all of it under the upper one.
    let low = of(50.0 * PI);
    near(low.undercut, 50.0 * PI, 0.01 * 50.0 * PI);
    // The upper one's, π × 0.06 × 1200. Out to a radius of 0.05 the lower one is under it: π × 0.05 × 1000 again.
    let high = of(72.0 * PI);
    near(high.undercut, 50.0 * PI, 0.02 * 50.0 * PI);
    near(high.side_b, 22.0 * PI, 0.02 * 50.0 * PI);
    assert_eq!([totals(&report)[2], totals(&report)[5], totals(&report)[6]], [0.0; 3]);
}

/// The same wall widening upwards has nothing in its way.
#[test]
fn a_tapered_hole_that_widens_comes_free() {
    let tool = turned(&[[0.0, 5.0], [5.0, 5.0], [10.0 + 5.0 / 3.0, 25.0], [0.0, 25.0]]);
    let report = check(&cut(&block([-20.0, -20.0, 0.0], [40.0, 40.0, 20.0]), &tool), Z);
    // The top less π 10², the floor π 5² and the wall 745.10.
    about(&report, [1600.0 - 75.0 * PI + 745.10, 1600.0, 3200.0, 0.0, 0.0, 0.0, 0.0]);
}

/// A curved wall is made of flat pieces that cut its corners: looked up closer than they lie from
/// the surface, it finds itself inside the post, and nothing over it.
#[test]
fn an_oval_post_under_a_cap_is_stuck() {
    let plate = join(&block([-20.0, -20.0, 0.0], [40.0, 40.0, 5.0]), &oval(6.0, 4.0, [4.0, 21.0]));
    let body = join(&plate, &rod(0.0, 0.0, [20.0, 25.0], 10.0));
    let report = check(&body, Z);
    // The post's girth is π (3 (6 + 4) - √((3 × 6 + 4) (6 + 3 × 4))) = 31.731, times 15 of height. Under the cap
    // and on the plate π (10² - 6 × 4) each.
    let want = 31.731 * 15.0 + 2.0 * 76.0 * PI;
    near(totals(&report)[3], want, 0.01 * want);
    assert_eq!(totals(&report)[4..], [0.0; 3]);
}

/// The coarser "free" of a curved face is for what lies near it, and not for the whole part.
#[test]
fn a_small_lip_beside_a_dome_is_still_found() {
    let dome = join(&block([0.0; 3], [20.0; 3]), &sphere(v(10.0, 10.0, 20.0), 3.0).unwrap());
    let lip = |z: f64| block([19.0, 0.0, z], [1.1, 20.0, 1.0]);
    let body = join(&join(&dome, &lip(2.0)), &lip(10.0));
    let report = check(&body, Z);
    // Between the lips 20 × 7 of the wall, and the sides of the lips that face each other, 20 × 0.1.
    near(totals(&report)[3], 144.0, 0.5);
    let wall = faces(&report, |f| f.undercut > 100.0);
    let [wall] = wall[..] else { panic!("{report:#?}") };
    near(report.faces[wall].undercut, 140.0, 0.4);
    assert_eq!(report.faces[wall].free_tolerance, 0.004);
    let lips = faces(&report, |f| f.undercut > 0.0 && f.undercut < 100.0);
    assert_eq!(lips.len(), 2, "{report:#?}");
    for lip in lips {
        near(report.faces[lip].undercut, 2.0, 0.02);
    }
}

/// The section from x = 0 to a side near `x` with `count` equal ribs, 600 high in all. The side is one smooth
/// curve, level at the foot and at the top of each rib, which stand out by `height`.
fn ribbed(x: f64, count: usize, height: f64) -> Region2 {
    let half = 300.0 / count as f64;
    let at = |k: usize| Vec2::new(x + if k % 2 == 1 { height } else { 0.0 }, half * k as f64);
    let third = Vec2::new(0.0, half / 3.0);
    let corner = Vec2::new;
    let mut segs = vec![Seg2::Line { a: corner(0.0, 600.0), b: corner(0.0, 0.0) }, Seg2::Line { a: corner(0.0, 0.0), b: corner(x, 0.0) }];
    segs.extend((0..2 * count).map(|k| Seg2::Cubic { p0: at(k), p1: at(k) + third, p2: at(k + 1) - third, p3: at(k + 1) }));
    segs.push(Seg2::Line { a: corner(x, 600.0), b: corner(0.0, 600.0) });
    Region2 { outer: Loop2 { segs }, holes: Vec::new() }
}

const UPRIGHT: Plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };

/// The face with the ribs: the only one that is neither level nor upright.
fn ribbed_face(body: &Body, report: &Undercuts) -> FaceUndercut {
    let found = faces(report, |f| f.area.unwrap() > 1000.0);
    let curved = |f: &&usize| !matches!(face_surface(body, **f), Some(FaceSurface::Plane { .. } | FaceSurface::Cylinder { .. }));
    let found: Vec<&usize> = found.iter().filter(curved).collect();
    let [f] = found[..] else { panic!("{found:?} {report:#?}") };
    report.faces[*f].clone()
}

/// A shaft of radius 200 with ribs round it, as even as the places that halving its length finds. Only the
/// lowest flank comes free down and the topmost one up: the others, all but 2 of 2 × `count`, have ribs over
/// and under them.
#[test]
fn a_shaft_with_even_ribs_is_stuck_along_its_axis() {
    for (count, height) in [(16, 1.125), (32, 0.5625)] {
        let section = ribbed(200.0, count, height);
        let shaft = revolve_whole_sides(&UPRIGHT, &[section], Vec2::ZERO, Vec2::new(0.0, 1.0), TAU, &|_, _| true).unwrap().remove(0);
        let report = check(&shaft, Z);
        let face = ribbed_face(&shaft, &report);
        // The stuck part of a cylinder of radius 200, 2π × 200 × 600 = 753,982, is less than that of the face.
        // One of the radius of the ribs' tops is more, if made longer as the flanks are: each rises by
        // `height` over 300 / `count` = 16.67 `height`, as 3t² - 2t³, whose slope squared is 6/5 / 16.67² =
        // 0.00432 in the mean, and half of that longer.
        let stuck = 1.0 - 1.0 / count as f64;
        let least = TAU * 200.0 * 600.0 * stuck;
        let most = TAU * (200.0 + height) * 600.0 * 1.00216 * stuck;
        // 1% less for the pieces.
        assert!((0.99 * least..=most).contains(&face.undercut), "{count}: {} of {least} to {most}", face.undercut);
        assert_eq!((face.reason, face.unchecked), (None, 0.0), "{count}: {face:?}");
    }
}

/// The same ribs along a wall 40 wide. Its two flat ends may be told as not covered, where the short lines along
/// their ribbed edge miss the ribs. Their boxes reach over the ribbed face by no more than a hair.
#[test]
fn a_wall_with_even_ribs_is_stuck_across_them() {
    for (count, height) in [(16, 1.125), (32, 0.5625)] {
        let wall = extrude_whole_sides(&UPRIGHT, &[ribbed(20.0, count, height)], 0.0, 40.0, &|_, _| true).unwrap().remove(0);
        let report = check(&wall, Z);
        let face = ribbed_face(&wall, &report);
        // As above, of 600 × 40.
        let least = 24_000.0 * (1.0 - 1.0 / count as f64);
        assert!((0.99 * least..=1.00216 * least).contains(&face.undercut), "{count}: {} of {least}: {face:?}", face.undercut);
        assert!(face.possible == 0.0 && face.unchecked < 0.01, "{count}: {face:?}");
    }
}

#[test]
fn four_hundred_posts_are_all_checked() {
    let body = posts(20);
    assert_eq!(body.face_count(), 1606);
    let report = check(&body, Z);
    // Each: the cap's underside and its shadow, π (25 - 4), and the wall 2π × 2 × 10.
    let want = 400.0 * (2.0 * 21.0 * PI + 40.0 * PI);
    near(totals(&report)[3], want, want * 5e-4);
    assert_eq!(totals(&report)[6], 0.0);
}

struct Cancelled;

impl Watch for Cancelled {
    fn cancelled(&self) -> bool {
        true
    }
    fn progress(&self, _: &'static str, _: usize, _: usize) {}
}

#[test]
fn a_stopped_check_ends_without_a_result() {
    let body = posts(3);
    let stop = Stop::new();
    let within = stop.within(|| report_body(&body, Z, None));
    assert!(within.is_ok());
    stop.stop();
    for stopped in [stop.within(|| report_body(&body, Z, None)), watching(Arc::new(Cancelled), || report_body(&body, Z, None))] {
        assert!(matches!(stopped, Err(KernelError::Stopped(_))), "{stopped:?}");
    }
    assert_eq!(within.unwrap(), check(&body, Z));
}

/// Says to stop from the `after`-th time it is asked.
struct StopsLater {
    after: usize,
    asked: AtomicUsize,
}

impl StopsLater {
    fn new(after: usize) -> Arc<StopsLater> {
        Arc::new(StopsLater { after, asked: 0.into() })
    }

    /// Whether it has said so.
    fn said(&self) -> bool {
        self.asked.load(Ordering::Relaxed) > self.after
    }
}

impl Watch for StopsLater {
    fn cancelled(&self) -> bool {
        self.asked.fetch_add(1, Ordering::Relaxed) >= self.after
    }
    fn progress(&self, _: &'static str, _: usize, _: usize) {}
}

/// Wherever the stop comes, in either pass, no half result is given.
#[test]
fn a_stop_at_any_time_gives_no_result() {
    let body = slanted();
    let (full, mut stops) = (check(&body, Z), 0);
    for after in 0.. {
        let watch = StopsLater::new(after);
        match watching(watch.clone(), || report_body(&body, Z, None)) {
            Err(KernelError::Stopped(_)) => stops += 1,
            Ok(report) => {
                assert_eq!(report, full);
                break;
            }
            other => panic!("{after}: {other:?}"),
        }
    }
    assert!(stops > 10, "{stops}");
}

/// Asked to stop and out of steps at once, the check was stopped.
#[test]
fn a_stop_wins_over_a_spent_limit() {
    let body = arm();
    let full = check(&body, Z).steps;
    for limit in [0, 1, full / 8, full / 2, full - 1] {
        let mut stops = 0;
        for after in 0.. {
            let watch = StopsLater::new(after);
            match watching(watch.clone(), || report_body(&body, Z, Some(limit))) {
                Err(KernelError::Stopped(_)) => stops += 1,
                Ok(report) => {
                    assert!(report.limit_reached && !watch.said(), "limit {limit}, stop {after}");
                    break;
                }
                other => panic!("{after}: {other:?}"),
            }
        }
        // With no steps at all it asks once for each face's area, once at the first step, and
        // once more when the limit has ended the work.
        if limit == 0 {
            assert_eq!(stops, body.face_count() + 2);
        }
    }
}

#[test]
fn a_spent_limit_leaves_whole_faces_unchecked() {
    let body = arm();
    let full = check(&body, Z);
    let none = checked(&body, Z, Some(0));
    assert!(none.limit_reached && none.faces.iter().all(|f| wholly(f, Reason::WorkLimit)));
    let mut mixed = false;
    for eighth in 1..8 {
        let limit = Some(full.steps * eighth / 8);
        let part = checked(&body, Z, limit);
        assert!(part.limit_reached);
        assert!(part.faces.iter().zip(&full.faces).all(|(got, want)| got == want || wholly(got, Reason::WorkLimit)));
        assert_eq!(part, checked(&body, Z, limit));
        let left = faces(&part, |f| f.reason == Some(Reason::WorkLimit)).len();
        mixed |= left > 0 && left < body.face_count();
    }
    assert!(mixed, "no limit ended the check between two faces");
    assert_eq!(checked(&body, Z, Some(full.steps)), full);
}

/// Why a face isn't measured is known as soon as it is looked at, whatever ends the check later.
#[test]
fn a_limit_keeps_the_reasons_already_found() {
    let body = import(&fixture("tests/step-regressions/block_edge_off_its_face.step"));
    let gapped = faces(&check(&body, Z), |f| wholly(f, Reason::Unreadable));
    // Reading six faces takes a few hundred steps. Somewhere on the way one of the two is known to
    // have a gap, and the rest isn't looked at.
    let mut early = false;
    for limit in 0..1000 {
        let report = checked(&body, Z, Some(limit));
        let known = faces(&report, |f| wholly(f, Reason::Unreadable));
        assert!(known.iter().all(|f| gapped.contains(f)), "limit {limit}: {report:#?}");
        let rest = faces(&report, |f| wholly(f, Reason::WorkLimit)).len();
        early |= !known.is_empty() && known.len() + rest == body.face_count();
    }
    assert!(early);
}

/// While the ball is cut into pieces nobody knows yet what it covers, so no face is judged.
#[test]
fn a_limit_spent_on_the_pieces_leaves_everything_unchecked() {
    let body = ball_on_a_post();
    // A line across the ball counts as 50,000 steps, and it takes over a hundred lines.
    for limit in [100_000, 500_000, 5_000_000] {
        let report = checked(&body, Z, Some(limit));
        assert!(report.limit_reached && report.steps == limit, "{limit}");
        assert!(report.faces.iter().all(|f| wholly(f, Reason::WorkLimit)), "{limit}: {report:#?}");
    }
}

/// A sealed face needs no work, so a limit takes nothing from it.
#[test]
fn a_spent_limit_keeps_what_is_sealed() {
    let report = checked(&hollow(), Z, Some(0));
    near(totals(&report)[5], 3166.73, 1.6);
    assert_eq!(faces(&report, |f| wholly(f, Reason::WorkLimit)).len(), 3);
}

#[test]
fn a_limit_spent_on_the_error_pass_is_told() {
    let body = slanted();
    let full = check(&body, Z);
    let short = checked(&body, Z, Some(full.steps - 1));
    assert!(short.limit_reached);
    assert_eq!(totals(&short), totals(&full));
    assert_eq!(totals(&short)[4], 0.0);
    let hole = faces(&short, |f| f.undercut > 0.0);
    assert_eq!(hole.len(), 1);
    assert_eq!((short.faces[hole[0]].approximate, short.faces[hole[0]].error), (true, None));
}

/// The same with a curved face, which the coarser pass reads anew. The limits are parts of what the
/// whole check takes, so they stay right when that changes: some end the finer pass, which leaves faces
/// unchecked, and the later ones the coarser pass, at the least the last one, a step short of all.
#[test]
fn a_limit_spent_on_the_coarser_pieces_is_told() {
    let body = ball_on_a_post();
    let full = check(&body, Z);
    let (mut in_fine, mut in_coarse) = (0, 0);
    for limit in (1..16).map(|part| full.steps * part / 16).chain([full.steps - 1]) {
        let short = checked(&body, Z, Some(limit));
        assert!(short.limit_reached, "{limit}");
        if faces(&short, |f| f.reason.is_some()).is_empty() {
            in_coarse += 1;
            assert_eq!(totals(&short), totals(&full), "{limit}");
            assert!(short.faces.iter().all(|f| f.error == (!f.approximate).then_some(0.0)), "{limit}: {short:#?}");
        } else {
            in_fine += 1;
            assert_eq!(in_coarse, 0, "{limit}");
        }
    }
    // The coarser pass is asked for about half as many lines across the ball as the finer one, and both take
    // most of their steps for those.
    assert!(in_fine > 1 && in_coarse > 1, "{in_fine}, {in_coarse}");
}

/// Cells across each parameter of a face that rays are sent from.
const CELLS: usize = 40;

/// A point of a face, the normal there out of the material and the area it stands for.
struct Sample {
    point: Vec3,
    normal: Vec3,
    area: f64,
}

/// The middles of a grid over face `f`'s parameters that lie inside its trims. `None` if the
/// kernel can't answer somewhere.
fn samples(body: &Body, f: usize) -> Option<Vec<Sample>> {
    let found = body.with_trimmed_face(f, |surface| {
        let [[u0, u1], [v0, v1]] = surface.uv_bounds();
        let [du, dv] = [u1 - u0, v1 - v0].map(|d| d / CELLS as f64);
        let mut found = Vec::new();
        for i in 0..CELLS {
            let u = u0 + du * (i as f64 + 0.5);
            let spans = surface.v_spans(u)?;
            for j in 0..CELLS {
                let v = v0 + dv * (j as f64 + 0.5);
                if spans.iter().any(|&[from, to]| from <= v && v <= to) {
                    let s = surface.sample([u, v])?;
                    found.push(Sample { point: s.point.into(), normal: s.normal.into(), area: s.jacobian * du * dv });
                }
            }
        }
        Some(found)
    });
    found.unwrap().flatten()
}

/// How far a point lies outside a cone, a ball or a ring that is not trimmed, below 0 inside. On the
/// way between two points it changes by no more than their distance.
fn outside(surface: FaceSurface, p: Vec3) -> Option<f64> {
    let from_axis = |on: Vec3, axis: Vec3| {
        let h = (p - on).dot(axis);
        [(p - on - axis * h).length(), h]
    };
    match surface {
        FaceSurface::Sphere { center, radius } => Some((p - center).length() - radius),
        FaceSurface::Cone { apex, axis, half_angle } => {
            let [r, h] = from_axis(apex, axis.vec());
            Some(r * half_angle.det_cos() - h * half_angle.det_sin())
        }
        FaceSurface::Torus { center, axis, major, minor } if major > minor => {
            let [r, h] = from_axis(center, axis.vec());
            Some((r - major).det_hypot(h) - minor)
        }
        _ => None,
    }
}

/// Where the ray meets such a surface within `reach`, each place to 1e-7. `None` if it can't be told.
fn curved_meetings(surface: FaceSurface, from: Vec3, d: Vec3, reach: f64) -> Option<Vec<f64>> {
    let off = |t: f64| outside(surface, from + d * t);
    // A little past its start, which may itself lie on a surface that it only leaves there.
    let start = 1e-5;
    let mut stretches = vec![(start, off(start)?, reach, off(reach)?)];
    let (mut met, mut looked) = (Vec::new(), 0);
    while let Some((a, at_a, b, at_b)) = stretches.pop() {
        // Too far off at both ends for the way between them to get there and back.
        if at_a * at_b > 0.0 && at_a.abs() + at_b.abs() > b - a {
            continue;
        }
        let t = a.midpoint(b);
        if b - a < 1e-7 {
            met.push(t);
            continue;
        }
        looked += 1;
        if looked > 10_000 {
            return None;
        }
        let at_t = off(t)?;
        stretches.extend([(a, at_a, t, at_t), (t, at_t, b, at_b)]);
    }
    Some(met)
}

/// Whether the ray may meet face `f`. `false` is a proof: nothing of the ray lies on the face's surface
/// inside its box and, on a round cylinder, between its two ends or, on a cone, a ball or a ring, on the
/// face itself.
fn may_meet(body: &Body, query: &Query<'_>, f: usize, from: Vec3, d: Vec3) -> bool {
    let surface = face_surface(body, f);
    let (met, axial, curved) = match surface {
        Some(FaceSurface::Plane { normal, point }) => {
            let n = normal.vec();
            let across = n.dot(d);
            if across.abs() < 1e-12 {
                return true;
            }
            (vec![n.dot(point - from) / across], None, false)
        }
        Some(FaceSurface::Cylinder { origin, axis, radius }) => {
            let axis = axis.vec();
            let flat = |p: Vec3| p - axis * p.dot(axis);
            let [o, e] = [flat(from - origin), flat(d)];
            let [a, b, c] = [e.dot(e), o.dot(e), o.dot(o) - radius * radius];
            if a < 1e-12 {
                return true;
            }
            // Its ends are only a proof when they are known this closely.
            let Some(ends) = query.cylinder_axial_extent(f, 1e-6).filter(|ends| ends.within_tolerance) else { return true };
            let square = b * b - a * c;
            let met = if square < 0.0 { Vec::new() } else { [-1.0, 1.0].map(|side| (-b + side * square.sqrt()) / a).to_vec() };
            (met, Some((origin, axis, ends.range)), false)
        }
        Some(surface) => match curved_meetings(surface, from, d, REACH) {
            Some(met) => (met, None, true),
            None => return true,
        },
        None => return true,
    };
    let around = body.face_boxes().unwrap()[f];
    met.into_iter().any(|t| {
        let p = from + d * t;
        let [low, high, p3] = [around.min, around.max, p].map(<[f64; 3]>::from);
        t > 0.0
            && (0..3).all(|i| low[i] - 1e-4 <= p3[i] && p3[i] <= high[i] + 1e-4)
            && axial.is_none_or(|(origin, axis, [lo, hi])| {
                let h = (p - origin).dot(axis);
                lo - 1e-4 <= h && h <= hi + 1e-4
            })
            && (!curved || query.face_contains(f, p, 1e-4))
    })
}

/// Longer than any ray inside the box round one of the parts.
const REACH: f64 = 200.0;

/// Whether the ray surely passes through face `f`, a cone, a ball or a ring: the kernel meets no ring
/// with a ray.
fn passes_through(body: &Body, query: &Query<'_>, f: usize, from: Vec3, d: Vec3) -> bool {
    let met = face_surface(body, f).and_then(|surface| curved_meetings(surface, from, d, REACH));
    met.into_iter().flatten().any(|t| {
        let p = from + d * t;
        let normal = query.face_uv(f, p, 1e-6).filter(|_| query.face_contains(f, p, 1e-6)).and_then(|uv| query.face_normal(f, uv));
        normal.is_some_and(|n| n.dot(d).abs() > 1e-3)
    })
}

/// Whether the ray from `from` along `d` meets the body again, passing through a face there and
/// not only touching it. `None` if there is no clear answer.
fn meets(body: &Body, query: &Query<'_>, from: Vec3, d: Vec3) -> Option<bool> {
    let (hits, untested) = query.ray_known(from, d, 1e-6, f64::INFINITY);
    let mut unclear = false;
    for (_, face, point) in hits {
        match query.face_uv(face, point, 1e-6).and_then(|uv| query.face_normal(face, uv)) {
            Some(n) if n.dot(d).abs() > 1e-6 => return Some(true),
            Some(_) => {}
            None => unclear = true,
        }
    }
    // Only the first face the kernel couldn't answer for is named, so it and all after it are
    // looked at. The kernel gives no answer for some rays that pass well clear of a slanted hole.
    for f in untested.map_or(0..0, |first| first..body.face_count()) {
        if may_meet(body, query, f, from, d) {
            if passes_through(body, query, f, from, d) {
                return Some(true);
            }
            unclear = true;
        }
    }
    (!unclear).then_some(false)
}

/// Whether the area at a sample can't come free along the unit pull `d` or against it.
fn blocked(body: &Body, query: &Query<'_>, s: &Sample, d: Vec3) -> Option<bool> {
    let from = s.point + s.normal * 1e-3;
    let across = s.normal.dot(d);
    if across > 1e-6 {
        meets(body, query, from, d)
    } else if across < -1e-6 {
        meets(body, query, from, -d)
    } else {
        // A wall comes free if either way is open.
        match (meets(body, query, from, d), meets(body, query, from, -d)) {
            (Some(false), _) | (_, Some(false)) => Some(false),
            (Some(true), Some(true)) => Some(true),
            _ => None,
        }
    }
}

/// The samples' normals must point out of the material, also where the surface's own normal
/// does not: the top of a block, and the wall of a round cavity.
fn assert_normals_point_out() {
    let top = block([0.0; 3], [10.0; 3]);
    let up = (0..top.face_count()).filter(|&f| samples(&top, f).unwrap().iter().all(|s| (s.point.z - 10.0).abs() < 1e-9));
    let up: Vec<usize> = up.collect();
    let [up] = up[..] else { panic!("{up:?}") };
    assert!(samples(&top, up).unwrap().iter().all(|s| s.normal.z > 0.999));
    let cavity = hollow();
    let mut walls = 0;
    for f in 0..cavity.face_count() {
        let found = samples(&cavity, f).unwrap();
        let radius = |s: &Sample| s.point.x.det_hypot(s.point.y);
        if found.iter().all(|s| (radius(s) - 12.0).abs() < 1e-6) {
            assert!(found.iter().all(|s| s.normal.x * s.point.x + s.normal.y * s.point.y < -11.0));
            walls += 1;
        }
    }
    assert!(walls > 0);
}

/// A block with two slanted holes and a slanted rod standing out of its top, all apart.
fn drilled() -> Body {
    let first = cylinder(v(-10.0, 12.0, -20.0), v(1.0, 0.0, 1.0), 4.0, 90.0).unwrap();
    let second = cylinder(v(20.0, 17.0, -10.0), v(0.0, 0.5, 1.0), 4.0, 70.0).unwrap();
    let pin = cylinder(v(35.0, 30.0, 35.0), v(0.5, -0.3, 1.0), 6.0, 22.0).unwrap();
    join(&cut(&cut(&block([0.0; 3], [60.0, 50.0, 40.0]), &first), &second), &pin)
}

/// The same block with a cone, a ball and a ring half sunk into it: the cone and the ring slanted in its
/// top, the ball in its side x = 60. Standing out of it, or cut into it.
fn with_curves(op: BoolOp) -> Body {
    let tilted = |tool: &Body, axis: Vec3, at: Vec3| transform(tool, at, Vec3::ZERO, axis, 0.5).unwrap();
    // 24 long, its radius 8 at the lower end and 4 at the upper one.
    let cone = tilted(&turned(&[[0.0, -12.0], [8.0, -12.0], [4.0, 12.0], [0.0, 12.0]]), Vec3::X, v(15.0, 20.0, 40.0));
    let ring = tilted(&torus(Vec3::ZERO, 10.0, 3.0).unwrap(), Vec3::Y, v(40.0, 30.0, 40.0));
    let ball = sphere(v(60.0, 25.0, 20.0), 9.0).unwrap();
    let block = block([0.0; 3], [60.0, 50.0, 40.0]);
    [cone, ball, ring].iter().fold(block, |body, tool| boolean(&body, tool, op).unwrap().unwrap())
}

/// The report against rays sent from a grid on every face, which share nothing with its method.
#[test]
fn undercuts_agree_with_rays() {
    assert_normals_point_out();
    let (mut compared, mut with_undercut, mut unchecked) = (0, 0, 0);
    let (mut skipped, mut wrong, mut table) = (Vec::new(), Vec::new(), Vec::new());
    let parts = [
        ("arm", arm()),
        ("jar", jar()),
        ("drilled", drilled()),
        ("ball on a post", ball_on_a_post()),
        ("curves joined", with_curves(BoolOp::Union)),
        ("curves cut", with_curves(BoolOp::Cut)),
    ];
    for (name, body) in parts {
        let query = Query::of(&body);
        for pull in [Z, [0.3, 0.2, 1.0], [0.01, 0.005, 1.0]] {
            let report = check(&body, pull);
            let d = Vec3::from(pull).normalized().unwrap();
            let (mut here, mut undercut_here, mut worst) = (0, 0, 0.0f64);
            for (f, found) in report.faces.iter().enumerate() {
                let at = format!("{name}, pull {pull:?}, face {f}");
                let Some(points) = samples(&body, f) else {
                    skipped.push(format!("{at}: its points can't be read"));
                    continue;
                };
                // So that "not on the face" is an answer, and not one the kernel fails to give.
                assert!(points.iter().all(|s| query.face_contains(f, s.point, 1e-4)), "{at}");
                let area = body.face_area(f).unwrap().unwrap();
                let (mut sampled, mut stuck, mut unclear) = (0.0, 0.0, 0.0);
                for s in &points {
                    sampled += s.area;
                    match blocked(&body, &query, s, d) {
                        Some(true) => stuck += s.area,
                        Some(false) => {}
                        None => unclear += s.area,
                    }
                }
                // A grid cell is in or out by its middle, so a slanted or round trim is off by
                // part of a cell in each of the 40 lines: well within 2%.
                if (sampled - area).abs() > 0.02 * area {
                    wrong.push(format!("{at}: only {sampled} of {area} mm² sampled"));
                    continue;
                }
                if unclear > 0.005 * sampled {
                    skipped.push(format!("{at}: no clear answer for {unclear} of {sampled} mm²"));
                    continue;
                }
                let rays = stuck / sampled;
                let said = (found.undercut + found.possible) / area;
                let line = format!("{at}: rays {rays:.4}, report {said:.4}, unchecked {:.4}", found.unchecked / area);
                // A face with an unchecked part may differ. One without, blocked for the rays by over
                // 5%, can't pass with a report of nothing.
                if found.unchecked > 0.0 {
                    unchecked += 1;
                    continue;
                }
                if (rays - said).abs() > 0.05 {
                    wrong.push(line);
                }
                here += 1;
                undercut_here += usize::from(rays > 0.05);
                worst = worst.max((rays - said).abs());
            }
            table.push(format!("{name}, pull {pull:?}: {} faces, {here} compared, {undercut_here} undercut, worst {worst:.4}", body.face_count()));
            compared += here;
            with_undercut += undercut_here;
        }
    }
    println!("{}\nunchecked: {unchecked}; skipped: {skipped:#?}", table.join("\n"));
    assert!(wrong.is_empty(), "{wrong:#?}\nskipped: {skipped:#?}");
    // By hand the parts have 10, 7, 10, 8, 10 and 10 faces, and the kernel parts a round one of each of the
    // last two at its seam: 57, or 171 over the three pulls, of which 2 may be skipped. Each part and pull traps at least 3 faces,
    // 54 in all. The arm: under its roof, the top below it and the post's side. The jar: the cavity's
    // wall, floor and roof. The third: both holes and the rod. The ball, its post and the plate. The cone
    // and the ring that lean, and the top below them. The cavities of the cone, the ball and the ring.
    assert!(
        compared >= 169 && with_undercut >= 54,
        "{compared} compared, {with_undercut} undercut, {unchecked} unchecked: {table:#?}\nskipped: {skipped:#?}"
    );
}
