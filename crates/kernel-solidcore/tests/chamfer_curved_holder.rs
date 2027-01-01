//! #2408, reconstructed from the public screenshot (the original design is unavailable).
//! A cylindrical side cut through a rounded bar leaves a very short seam where the top lip
//! meets the tangent junction of the bar's straight and round walls. The chamfer must trim
//! against the round wall instead of extending that short seam outside the solid.

// The adapter's own tests and examples, written against the router's name for it.
use cad_geom::det::DetMath;

extern crate solidcraft_kernel_solidcore as solidcraft_kernel;

use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::{Body, BoolOp, boolean, chamfer, cylinder, extrude, tangent_chain};
use std::f64::consts::PI;

fn holder() -> Body {
    let segs = vec![
        Seg2::Line { a: Vec2::new(0.0, 10.0), b: Vec2::new(0.0, 70.0) },
        Seg2::Arc { center: Vec2::new(10.0, 70.0), radius: 10.0, start: PI, sweep: -PI },
        Seg2::Line { a: Vec2::new(20.0, 70.0), b: Vec2::new(20.0, 10.0) },
        Seg2::Arc { center: Vec2::new(10.0, 10.0), radius: 10.0, start: 0.0, sweep: -PI },
    ];
    let bar = extrude(&Plane::XY, &[Region2 { outer: Loop2 { segs }, holes: vec![] }], 0.0, 60.0).unwrap().pop().unwrap();
    let tool = cylinder(Vec3::new(-1.0, 70.0, 60.0), Vec3::X, 60.0, 22.0).unwrap();
    boolean(&bar, &tool, BoolOp::Cut).unwrap().unwrap()
}

/// Integrate the removed horizontal strips analytically across the capsule's width, then
/// use Simpson integration in height. The chamfer's distance is the straight line from the
/// edge to each foot: the top is a plane meeting the cutter's cylinder (radius 60 about the
/// axis y = 70 at the top, depth 0) at y = 10; the foot on the top is `distance` from there,
/// at y = 10 - distance, and the foot on the cylinder is the chord `distance` round it, a turn
/// `2 asin(distance / 120)`: y = 70 - 60 cos(turn) at depth 60 sin(turn). The bevel is the straight line
/// between the feet.
fn expected_removed(distance: f64) -> f64 {
    let turn = 2.0 * (distance / 120.0).det_asin();
    let center_y = 10.0 - distance;
    let contact_y = 70.0 - 60.0 * turn.det_cos();
    let depth = 60.0 * turn.det_sin();
    let area = |y: f64| {
        let u = (y - 10.0).clamp(-10.0, 0.0);
        u * (100.0 - u * u).sqrt() + 100.0 * (u / 10.0).det_asin() + 20.0 * (y - 10.0).max(0.0)
    };
    let n = 4000;
    let h = depth / n as f64;
    (0..=n)
        .map(|i| {
            let z = i as f64 * h;
            let cut = 70.0 - (3600.0 - z * z).sqrt();
            let bevel = center_y + (contact_y - center_y) * z / depth;
            let weight = if i == 0 || i == n {
                1.0
            } else if i % 2 == 0 {
                2.0
            } else {
                4.0
            };
            weight * (area(cut) - area(bevel))
        })
        .sum::<f64>()
        * h
        / 3.0
}

#[test]
fn chamfer_the_top_lip_at_a_tangent_wall_junction() {
    let body = holder();
    // The pick's tangent chain, as a chamfer feature selects it (the kernel blends the edges it
    // is given).
    let made = chamfer(&body, &tangent_chain(&body, &[Vec3::new(10.0, 10.0, 60.0)]).unwrap(), 2.0).unwrap();
    assert!(made.validity().is_empty(), "{:?}", made.validity());
    assert_eq!(made.crossed_face_loops().unwrap(), 0);
    let history = made.history().expect("the chamfer retains exact face provenance");
    assert!(history.faces.iter().any(|f| f.origins.iter().any(|o| matches!(o, solidcraft_kernel::history::FaceOrigin::Edge { operand: 0, .. }))));
    // Fine enough that the meshes' chord error is below the tolerance: the removed volume
    // measured on meshes is 37.404 at chord 0.002, 37.672 at 0.0005, 37.761 at 0.0001 and 37.759
    // at 0.00003, converged on the expected removed volume (the chamfer as the chord between the contacts
    // 2 mm from the edge on the top and on the cutter). The planner's meshes of the two bodies differ, so their chord errors no
    // longer cancel as truck's did.
    let mesh = |body: &Body| body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.0001)).unwrap();
    let before = mesh(&body).measure().volume;
    let after = mesh(&made);
    let removed = before - after.measure().volume;
    let expected = expected_removed(2.0);
    eprintln!("removed {removed:.8} mm³, expected {expected:.8} mm³");
    assert!((removed - expected).abs() < 0.03, "removed {removed}, expected {expected}");
    assert_eq!(made.classify_point(Vec3::new(10.0, 9.5, 59.5)).unwrap(), solidcraft_kernel::PointClass::Outside, "the old corner was removed");
    assert_eq!(made.classify_point(Vec3::new(10.0, 7.0, 59.5)).unwrap(), solidcraft_kernel::PointClass::Inside, "material behind the bevel remains");
    assert_eq!(made.classify_point(Vec3::new(10.0, 10.0, 55.0)).unwrap(), solidcraft_kernel::PointClass::Inside, "material below the bevel remains");
    // A closed mesh's signed volume is independent of the origin.
    let volume_about = |origin: Vec3| {
        after
            .triangles
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| after.positions[i as usize] - origin);
                a.dot(b.cross(c)) / 6.0
            })
            .sum::<f64>()
    };
    assert!((volume_about(Vec3::ZERO) - volume_about(Vec3::new(-100.0, 50.0, 30.0))).abs() < 0.01);
}

/// The top is 10 mm deep at the lip, so a chamfer of 30 takes all of it and ends on the bar's round
/// wall. Its ends are on two faces each, the straight and the round wall: refused until such an
/// end could run on past a face used up (tangency-labs/solidcore#3497).
#[test]
fn a_chamfer_wider_than_the_holder_top_takes_all_of_it() {
    let body = holder();
    let made = chamfer(&body, &[Vec3::new(10.0, 10.0, 60.0)], 30.0).unwrap();
    assert!(made.validity().is_empty(), "{:?}", made.validity());
    assert_eq!(made.crossed_face_loops().unwrap(), 0);
    assert_eq!(made.face_count(), body.face_count(), "the bevel takes the top's place");
    assert_eq!(made.material_region_count(), body.material_region_count());
    // At chord 0.0003 the meshes' volumes are within 0.25 of exact here.
    let volume = |b: &Body| b.mesh(&solidcraft_kernel::MeshTolerance::chord(0.0003)).unwrap().measure().volume;
    let (removed, expected) = (volume(&body) - volume(&made), expected_removed(30.0));
    assert!((removed - expected).abs() < 0.3, "removed {removed}, expected {expected}");
}

/// A plate of side `plate` with a 50 x 10 mm stadium boss, 10 mm tall, joined on top.
fn plate_with_stadium(plate: f64) -> Body {
    let base = solidcraft_kernel::box_solid(Vec3::new(-plate / 2.0, -plate / 2.0, 0.0), Vec3::new(plate / 2.0, plate / 2.0, 10.0)).unwrap();
    let segs = vec![
        Seg2::Line { a: Vec2::new(-20.0, -5.0), b: Vec2::new(20.0, -5.0) },
        Seg2::Arc { center: Vec2::new(20.0, 0.0), radius: 5.0, start: -PI / 2.0, sweep: PI },
        Seg2::Line { a: Vec2::new(20.0, 5.0), b: Vec2::new(-20.0, 5.0) },
        Seg2::Arc { center: Vec2::new(-20.0, 0.0), radius: 5.0, start: PI / 2.0, sweep: PI },
    ];
    let plane = Plane::XY.offset(10.0);
    let boss = extrude(&plane, &[Region2 { outer: Loop2 { segs }, holes: vec![] }], 0.0, 10.0).unwrap().pop().unwrap();
    boolean(&base, &boss, BoolOp::Union).unwrap().unwrap()
}

/// #2672: one pick on a straight edge that runs on into an arc chamfers the whole tangent
/// chain, whatever the size of the part (it used to stop at the straight edge once the
/// bounding-box diagonal passed about 200 mm).
#[test]
fn one_chamfer_pick_follows_the_tangent_chain_at_any_part_size() {
    for plate in [140.0, 145.0, 250.0] {
        let body = plate_with_stadium(plate);
        let made = chamfer(&body, &tangent_chain(&body, &[Vec3::new(0.0, 5.0, 20.0)]).unwrap(), 1.0).unwrap();
        assert!(made.validity().is_empty(), "{:?}", made.validity());
        // Two straight edges (c^2/2 * 40 each) and both end arcs (Pappus, c^2/2 * 2 pi (R - c/3)).
        let expected = 40.0 + 0.5 * 2.0 * PI * (5.0 - 1.0 / 3.0);
        let volume = |b: &Body| b.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-4)).unwrap().measure().volume;
        let removed = volume(&body) - volume(&made);
        assert!((removed - expected).abs() < 0.3, "plate {plate}: removed {removed}, expected {expected}");
        assert_eq!(made.face_count(), body.face_count() + 4, "plate {plate}: one chamfer face per rim edge");
    }
}
