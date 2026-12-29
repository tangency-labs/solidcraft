//! Offsets on scx (shell, thicken, offset faces, transform face, draft) through the router,
//! against closed forms. `cargo test -p solidcraft-kernel --test scx_offset -- --nocapture`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use solidcraft_math::det::DetMath as _;
use std::f64::consts::PI;
use std::sync::Arc;

use solidcraft_kernel::history::FaceOrigin;
use solidcraft_kernel::scx::{NAME, ScxKernel};
use solidcraft_kernel::{Body, held_kernel};
use solidcraft_kernel_api::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

fn on_scx(b: &Body) -> bool {
    b.held_body().is_some_and(|h| h.backend().0 == NAME)
}

fn close(a: f64, b: f64, rel: f64) -> bool {
    (a - b).abs() <= rel * b.abs().max(1.0)
}

fn volume(b: &Body) -> f64 {
    b.volume_at(1e-9).unwrap()
}

fn block() -> Body {
    solidcraft_kernel::box_solid(v(0.0, 0.0, 0.0), v(60.0, 40.0, 25.0)).unwrap()
}

/// `op` on scx, its volume against the closed form where there is one; the result held by scx.
fn agree(what: &str, op: impl Fn() -> solidcraft_kernel::Result<Body>, truth: Option<f64>) -> Body {
    let x = held_kernel::with(Arc::new(ScxKernel), &op).unwrap_or_else(|e| panic!("{what}: scx: {e}"));
    assert!(on_scx(&x), "{what}: scx holds the result (unported {:?})", held_kernel::unported_counts());
    let vx = volume(&x);
    println!("{what}: scx {vx:.6} ({} faces)", x.face_count());
    if let Some(t) = truth {
        assert!(close(vx, t, 1e-6), "{what}: scx volume {vx} vs closed form {t}");
    }
    x
}

#[test]
fn shell_open_top_is_scx_with_offset_walls() {
    let made =
        agree("shell open top", || solidcraft_kernel::shell(&block(), &[v(30.0, 20.0, 25.0)], 2.0), Some(60.0 * 40.0 * 25.0 - 56.0 * 36.0 * 23.0));
    let h = made.history().expect("history");
    let offsets = h.faces.iter().filter(|f| f.origins.iter().any(|o| matches!(o, FaceOrigin::Offset { .. }))).count();
    assert_eq!(offsets, 5, "the five inner walls are offsets: {:#?}", h.faces);
}

#[test]
fn shell_closed_and_two_open() {
    agree("shell closed", || solidcraft_kernel::shell(&block(), &[], 3.0), Some(60.0 * 40.0 * 25.0 - 54.0 * 34.0 * 19.0));
    agree(
        "shell open top and front",
        || solidcraft_kernel::shell(&block(), &[v(30.0, 20.0, 25.0), v(30.0, 0.0, 12.0)], 2.0),
        Some(60.0 * 40.0 * 25.0 - 56.0 * 38.0 * 23.0),
    );
}

#[test]
fn shell_cylinder_open_top() {
    let cyl = || solidcraft_kernel::cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 10.0, 30.0).unwrap();
    agree("shell cylinder", || solidcraft_kernel::shell(&cyl(), &[v(0.0, 0.0, 30.0)], 1.5), Some(PI * (100.0 * 30.0 - 8.5 * 8.5 * 28.5)));
}

/// A wall too thick is refused, in scx's own words (the wall and the room).
#[test]
fn shell_too_thick_is_refused() {
    let x = solidcraft_kernel::shell(&block(), &[v(30.0, 20.0, 25.0)], 30.0).expect_err("scx refuses");
    println!("scx: {x}");
    assert!(x.to_string().contains("does not fit"), "{x}");
}

#[test]
fn offset_faces_moves_the_top() {
    let made = agree("offset top +5", || solidcraft_kernel::offset_faces(&block(), &[v(30.0, 20.0, 25.0)], 5.0), Some(60.0 * 40.0 * 30.0));
    let h = made.history().expect("history");
    assert!(h.faces.iter().all(|f| !f.origins.is_empty()), "{:#?}", h.faces);
    agree("offset top -5", || solidcraft_kernel::offset_faces(&block(), &[v(30.0, 20.0, 25.0)], -5.0), Some(60.0 * 40.0 * 20.0));
    agree(
        "offset two sides",
        || solidcraft_kernel::offset_faces(&block(), &[v(0.0, 20.0, 12.0), v(60.0, 20.0, 12.0)], 2.0),
        Some(64.0 * 40.0 * 25.0),
    );
}

#[test]
fn offset_faces_grows_a_hole() {
    let holed = || {
        let rod = solidcraft_kernel::cylinder(v(30.0, 20.0, -5.0), v(0.0, 0.0, 1.0), 8.0, 35.0).unwrap();
        solidcraft_kernel::boolean(&block(), &rod, solidcraft_kernel::BoolOp::Cut).unwrap().unwrap()
    };
    agree("hole wall -2", || solidcraft_kernel::offset_faces(&holed(), &[v(38.0, 20.0, 12.0)], -2.0), Some(60.0 * 40.0 * 25.0 - PI * 100.0 * 25.0));
}

#[test]
fn transform_face_moves_and_turns() {
    agree(
        "move top up 3",
        || solidcraft_kernel::transform_face(&block(), v(30.0, 20.0, 25.0), v(0.0, 0.0, 3.0), v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 0.0),
        Some(60.0 * 40.0 * 28.0),
    );
    // The right side turned 10 degrees about its bottom edge, leaning out at the top.
    let a = 10f64.to_radians();
    agree(
        "turn right side",
        || solidcraft_kernel::transform_face(&block(), v(60.0, 20.0, 12.0), v(0.0, 0.0, 0.0), v(60.0, 0.0, 0.0), v(0.0, -1.0, 0.0), a),
        None,
    );
}

/// The top turned 65 degrees about its middle line reaches 20 tan 65 = 42.9 below it, past the bottom 25 down: the turn
/// alone meets the bottom 25 / tan 65 before the middle and leaves a wedge from there to the back, without the front
/// face. Its section is a triangle, 20 + 25 / tan 65 long and 25 + 20 tan 65 high at the back. Moved up 30 as well the
/// top clears the bottom by 12.1. The two are one motion. The block's height stays linear across it, so the volume is
/// the base by the height over the middle, 55.
#[test]
fn transform_face_turns_and_shifts_in_one_motion() {
    let middle = v(30.0, 20.0, 25.0);
    let turned = |up: f64| solidcraft_kernel::transform_face(&block(), middle, v(0.0, 0.0, up), middle, v(1.0, 0.0, 0.0), 65f64.to_radians());
    let slope = 65f64.to_radians().det_tan();
    let wedge = agree("turn the top 65 degrees", || turned(0.0), Some(60.0 * (20.0 + 25.0 / slope) * (25.0 + 20.0 * slope) / 2.0));
    assert_eq!(wedge.face_count(), 5, "the front face is gone");
    agree("turn the top 65 degrees and lift it 30", || turned(30.0), Some(60.0 * 40.0 * 55.0));
}

/// The top of a 20 mm cube turned 70 degrees about its middle line reaches 10 tan 70 = 27.5 below it, past the bottom 20
/// down. Lifted 30 as well it clears the bottom by 22.5. The height stays linear across the cube, so the volume is the
/// base by the height over the middle: 20 x 20 x 50.
#[test]
fn transform_face_turns_a_cubes_top_70_degrees_and_lifts_it_clear() {
    let cube = || solidcraft_kernel::box_solid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 20.0)).unwrap();
    let middle = v(10.0, 10.0, 20.0);
    let made = agree(
        "turn a cube's top 70 degrees and lift it 30",
        || solidcraft_kernel::transform_face(&cube(), middle, v(0.0, 0.0, 30.0), middle, v(1.0, 0.0, 0.0), 70f64.to_radians()),
        Some(20.0 * 20.0 * 50.0),
    );
    assert_eq!(made.face_count(), 6);
}

/// A hole's wall turned a quarter about Z at the origin goes from the axis (10, 10) to (-10, 10), clear of the cube; the
/// shift of 20 along X brings it back on its own place. The whole motion leaves the body as it was: the cube less the
/// hole, 8000 - 9 pi x 20 = 7434.51332.
#[test]
fn transform_face_turns_a_hole_out_of_the_cube_and_shifts_it_back() {
    let holed = || {
        let cube = solidcraft_kernel::box_solid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 20.0)).unwrap();
        let rod = solidcraft_kernel::cylinder(v(10.0, 10.0, -5.0), v(0.0, 0.0, 1.0), 3.0, 30.0).unwrap();
        solidcraft_kernel::boolean(&cube, &rod, solidcraft_kernel::BoolOp::Cut).unwrap().unwrap()
    };
    let made = agree(
        "turn a hole's wall a quarter and shift it back",
        || {
            let (wall, by) = (v(13.0, 10.0, 10.0), v(20.0, 0.0, 0.0));
            solidcraft_kernel::transform_face(&holed(), wall, by, v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 90f64.to_radians())
        },
        Some(8000.0 - PI * 9.0 * 20.0),
    );
    assert_eq!(made.face_count(), 7);
}

#[test]
fn draft_leans_sides_in_along_the_pull() {
    let a = 5f64.to_radians();
    let made = agree(
        "draft two sides",
        || solidcraft_kernel::draft(&block(), &[v(0.0, 20.0, 12.0), v(60.0, 20.0, 12.0)], &Plane::XY, v(0.0, 0.0, 1.0), a),
        Some(25.0 * 40.0 * (60.0 - 25.0 * a.det_tan())),
    );
    let b = made.exact_bounds().unwrap();
    assert!((b.max.x - 60.0).abs() < 1e-6 && (b.min.x).abs() < 1e-6, "the neutral plane is the bottom: {b:?}");
}

fn square_sheet() -> Body {
    let l = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
    let outer =
        Loop2 { segs: vec![l((0.0, 0.0), (10.0, 0.0)), l((10.0, 0.0), (10.0, 10.0)), l((10.0, 10.0), (0.0, 10.0)), l((0.0, 10.0), (0.0, 0.0))] };
    solidcraft_kernel::extrude_planar_regions(&Plane::XY, &[Region2 { outer, holes: Vec::new() }], 0.0, 1.0)
        .and_then(|b| solidcraft_kernel::copy_faces(&b, &[v(5.0, 5.0, 0.0)]))
        .unwrap()
}

#[test]
fn thicken_a_sheet_each_way() {
    agree("thicken +2", || solidcraft_kernel::thicken(&square_sheet(), 2.0, false), Some(200.0));
    agree("thicken -2", || solidcraft_kernel::thicken(&square_sheet(), -2.0, false), Some(200.0));
    agree("thicken symmetric 2", || solidcraft_kernel::thicken(&square_sheet(), 2.0, true), Some(200.0));
}
