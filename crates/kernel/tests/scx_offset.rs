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

/// A block 40 long whose top changes at x = 20 from a straight ramp to an arc or back, with a
/// corner of the front wall at x = 20 too: from (0, 0) the wall runs along y = 0 to the corner,
/// then along y = `slope` (x - 20). The back is y = 30, the bottom z = 0.
struct FoldedTop {
    slope: f64,
    /// The arc's centre (x, z), and which half of its circle the top is: 1 above, -1 below.
    centre: (f64, f64),
    radius: f64,
    half: f64,
    /// The arc is on the side x < 20.
    arc_first: bool,
    /// The ramp's rise per mm of x.
    ramp: f64,
}

impl FoldedTop {
    /// A ramp falling 0.4 per mm to z = 20, then the lowest part of an arc of radius 200 rising
    /// from there; the wall turns outward by 1 in 4.
    fn ramp_then_arc() -> Self {
        Self { slope: -0.25, centre: (20.0, 220.0), radius: 200.0, half: -1.0, arc_first: false, ramp: -0.4 }
    }

    /// An arc of radius 150 rising to z = 40, where its slope is 0.1, then a ramp going on at that
    /// slope: the two are tangent. The wall turns inward by 1 in 2.
    fn arc_then_ramp() -> Self {
        let ramp = 0.1_f64;
        let up = 150.0 / (1.0 + ramp * ramp).sqrt();
        Self { slope: 0.5, centre: (20.0 + ramp * up, 40.0 - up), radius: 150.0, half: 1.0, arc_first: true, ramp }
    }

    /// The height of the top at the fold.
    fn fold(&self) -> f64 {
        self.on_arc(20.0)
    }

    fn on_arc(&self, x: f64) -> f64 {
        let (cx, cz) = self.centre;
        cz + self.half * (self.radius * self.radius - (x - cx) * (x - cx)).sqrt()
    }

    /// The top's height, by the piece of it on the side `first` (x < 20) or the other.
    fn top(&self, first: bool, x: f64) -> f64 {
        if first == self.arc_first { self.on_arc(x) } else { self.fold() + self.ramp * (x - 20.0) }
    }

    /// The outline drawn up to z = 70, and all above the top cut away. The cut's profile lies
    /// on XZ and reaches 6 mm past the block at either end.
    fn body(&self) -> Body {
        let l = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        let region = |segs| Region2 { outer: Loop2 { segs }, holes: Vec::new() };
        let end = self.slope * 20.0;
        let outline = region(vec![
            l((0.0, 0.0), (20.0, 0.0)),
            l((20.0, 0.0), (40.0, end)),
            l((40.0, end), (40.0, 30.0)),
            l((40.0, 30.0), (0.0, 30.0)),
            l((0.0, 30.0), (0.0, 0.0)),
        ]);
        let (from, to) = (-6.0, 46.0);
        let piece = |first: bool, a: f64, b: f64| {
            let (za, zb) = (self.top(first, a), self.top(first, b));
            if first != self.arc_first {
                return l((a, za), (b, zb));
            }
            let (cx, cz) = self.centre;
            let start = (za - cz).det_atan2(a - cx);
            let sweep = (zb - cz).det_atan2(b - cx) - start;
            Seg2::Arc { center: Vec2::new(cx, cz), radius: self.radius, start, sweep }
        };
        let above = region(vec![
            piece(true, from, 20.0),
            piece(false, 20.0, to),
            l((to, self.top(false, to)), (to, 90.0)),
            l((to, 90.0), (from, 90.0)),
            l((from, 90.0), (from, self.top(true, from))),
        ]);
        let front = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
        let block = solidcraft_kernel::extrude_planar_regions(&Plane::XY, &[outline], 0.0, 70.0).unwrap();
        let tool = solidcraft_kernel::extrude_planar_regions(&front, &[above], -50.0, 50.0).unwrap();
        solidcraft_kernel::boolean(&block, &tool, solidcraft_kernel::BoolOp::Cut).unwrap().unwrap()
    }

    /// The volume by formula with the sloping wall moved out by `out` and leant out by `lean` mm
    /// per mm of height from z = 0: over x the area between the back and the front wall under
    /// the top. The wall's line at height z is y = slope (x - 20) - (out + lean z) k, with k the
    /// length of (1, slope); it and y = 0 bound the part, whichever is further in where the
    /// corner is convex and whichever is further out where it is not. The height is integrated
    /// in closed form, x by Simpson's rule on either side of the fold.
    fn volume(&self, out: f64, lean: f64) -> f64 {
        let k = (1.0 + self.slope * self.slope).sqrt();
        let area = |first: bool, x: f64| {
            let height = self.top(first, x);
            let (at_floor, per_mm) = (self.slope * (x - 20.0) - out * k, -lean * k);
            let front = |z: f64| {
                let y = at_floor + per_mm * z;
                if self.slope > 0.0 { y.max(0.0) } else { y.min(0.0) }
            };
            // The line of z is straight between the floor, the height where it meets y = 0, and
            // the top: a trapezium each.
            let meets = if per_mm == 0.0 { 0.0 } else { (-at_floor / per_mm).clamp(0.0, height) };
            30.0 * height - 0.5 * meets * (front(0.0) + front(meets)) - 0.5 * (height - meets) * (front(meets) + front(height))
        };
        let simpson = |first: bool, a: f64, b: f64| {
            let n = 20_000_u32;
            let h = (b - a) / f64::from(n);
            let inner: f64 = (1..n).map(|i| if i % 2 == 1 { 4.0 } else { 2.0 } * area(first, a + h * f64::from(i))).sum();
            (area(first, a) + inner + area(first, b)) * h / 3.0
        };
        simpson(true, 0.0, 20.0) + simpson(false, 20.0, 40.0)
    }

    /// `op` on the block, certified and fast: a sound body of the volume `truth`, or refused with
    /// a reason. Work that merely stopped is neither.
    fn right_or_refused(&self, what: &str, truth: f64, op: impl Fn(&Body) -> solidcraft_kernel::Result<Body>) {
        use solidcraft_kernel::rigor::{Rigor, with_rigor};
        let block = held_kernel::with(Arc::new(ScxKernel), || self.body());
        assert!(close(volume(&block), self.volume(0.0, 0.0), 1e-6), "{what}: the block itself: {}", volume(&block));
        for rigor in [Rigor::Certified, Rigor::Fast] {
            match held_kernel::with(Arc::new(ScxKernel), || with_rigor(rigor, || op(&block))) {
                Ok(made) => {
                    let got = volume(&made);
                    println!("{what}, {rigor:?}: built, {got:.4} for {truth:.4}");
                    assert!(on_scx(&made) && solidcraft_kernel::validity(&made).ok(), "{what}, {rigor:?}: not a sound body");
                    assert!(close(got, truth, 1e-6), "{what}, {rigor:?}: built without a message with {got} mm³ for {truth}");
                }
                Err(solidcraft_kernel::KernelError::Stopped(e)) => panic!("{what}, {rigor:?}: stopped: {e}"),
                Err(e) => println!("{what}, {rigor:?}: refused: {e}"),
            }
        }
    }
}

/// Main's #43600: a wall that ends where the two halves of the top meet, moved out so that its
/// corner leaves that place. In the first part its top edge has to change to the other half of
/// the top there. With #42611 main kept that edge on its own arc and built 28,633.969 mm³ without
/// a message.
#[test]
fn a_wall_that_ends_at_a_fold_of_the_top_moves_right_or_is_refused() {
    let (a, b) = (FoldedTop::ramp_then_arc(), FoldedTop::arc_then_ramp());
    let (moved_a, moved_b) = (a.volume(2.0, 0.0), b.volume(0.5, 0.0));
    assert!((moved_a - 28_643.074_1).abs() < 1e-3 && (moved_b - 44_038.355_9).abs() < 1e-3, "main's formula too: {moved_a} {moved_b}");
    a.right_or_refused("ramp then arc, out by 2", moved_a, |b| solidcraft_kernel::offset_faces(b, &[v(30.0, -2.5, 10.125)], 2.0));
    b.right_or_refused("arc then ramp, out by 0.5", moved_b, |b| solidcraft_kernel::offset_faces(b, &[v(30.0, 5.0, 20.5)], 0.5));
}

/// The same two walls drafted about the floor, out and in: the corner keeps its place at the
/// floor and leaves the fold at the top, to either side of it.
#[test]
fn a_wall_that_ends_at_a_fold_of_the_top_drafts_right_or_is_refused() {
    let parts =
        [("ramp then arc", FoldedTop::ramp_then_arc(), v(30.0, -2.5, 10.125)), ("arc then ramp", FoldedTop::arc_then_ramp(), v(30.0, 5.0, 20.5))];
    for (name, part, at) in parts {
        for degrees in [-3.0_f64, -1.0, 1.0, 3.0] {
            let angle = degrees.to_radians();
            // A positive draft leans the wall in along the pull.
            let truth = part.volume(0.0, -angle.det_tan());
            part.right_or_refused(&format!("{name}, drafted by {degrees} degrees"), truth, |b| {
                solidcraft_kernel::draft(b, &[at], &Plane::XY, v(0.0, 0.0, 1.0), angle)
            });
        }
    }
}
