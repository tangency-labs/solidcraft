//! A trim that cuts a piece off a sheet far smaller than the sheet, whatever made the sheet: the
//! trim asks for a point inside each piece, and a piece keeps the parameter domain of the face it
//! was cut from (#24284). Each piece's area against its closed form.
use crate::*;
use cad_geom::det::DetMath;
use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2};

fn area(b: &Body) -> f64 {
    measure(b).unwrap().area
}

/// The tangent of 15°, the slope of [`slope`] against the vertical.
fn tan15() -> f64 {
    2.0 - 3.0_f64.sqrt()
}

/// A flat sheet in the plane y = 0: x 2…20, z `from`…10.
fn flat(from: f64) -> Body {
    let base = Plane { origin: Vec3::new(0.0, 0.0, from), ..Plane::XY };
    let line = Seg2::Line { a: Vec2::new(2.0, 0.0), b: Vec2::new(20.0, 0.0) };
    extrude_sheet(&base, &[vec![line]], 0.0, 10.0 - from).unwrap()
}

/// The plane z = `z`.
fn level(z: f64) -> SplitTool<'static> {
    SplitTool::Plane(Plane { origin: Vec3::new(0.0, 0.0, z), ..Plane::XY })
}

/// The plane through (`x`, 0, `z`) that holds the y direction and leans 15° from the vertical
/// towards +x.
fn slope(x: f64, z: f64) -> SplitTool<'static> {
    let lean = (15.0_f64.to_radians().det_sin(), 15.0_f64.to_radians().det_cos());
    SplitTool::Plane(Plane { origin: Vec3::new(x, 0.0, z), x: Vec3::new(lean.0, 0.0, lean.1), y: Vec3::Y })
}

fn up_to(sheet: &Body, edge: Vec3, limit: ExtendLimit) -> Body {
    extend_surface(sheet, &[edge], &ExtendOptions { mode: ExtendMode::Natural, limit, neighbours: true, angle: 0.0 }).unwrap()
}

/// Trims the corner of a flat sheet (y = 0, its left edge at `x`, its top at z = 10, `whole` its
/// area) off by the slope that meets the left edge `h` below the top, keeping each side in turn.
/// The corner is the triangle of legs h and h·tan 15°, h²·tan 15°/2.
fn corner_trims_off(what: &str, sheet: &Body, x: f64, whole: f64, h: f64) {
    assert!((area(sheet) - whole).abs() < 1e-9 * whole, "{what}: {} vs {whole}", area(sheet));
    let corner = h * h * tan15() / 2.0;
    let cut = slope(x, 10.0 - h);
    let rest = trim(sheet, &cut, Vec3::new(x + 10.0, 0.0, 6.0)).unwrap_or_else(|e| panic!("{what}: {e}"));
    assert!((area(&rest) - (whole - corner)).abs() < 1e-10 * whole, "{what}: {} vs {}", area(&rest), whole - corner);
    assert_eq!((rest.face_count(), rest.edge_count()), (1, sheet.edge_count() + 1), "{what}");
    let piece = trim(sheet, &cut, Vec3::new(x + 0.3 * h * tan15(), 0.0, 10.0 - 0.1 * h)).unwrap_or_else(|e| panic!("{what}: {e}"));
    assert!((area(&piece) - corner).abs() < 1e-5 * corner, "{what}: {} vs {corner}", area(&piece));
    assert_eq!((piece.face_count(), piece.edge_count()), (1, 3), "{what}");
}

/// The case reported: a sheet in the plane y = 0, x 2…20 and z 2…10, extended down to z = 0, then
/// trimmed by the plane through the origin at 15° to it, which cuts the corner at the top left
/// off. 18 · 10 less the corner: x from 2 to z·tan 15°, above z = 2 / tan 15°.
#[test]
fn a_sheet_extended_up_to_a_plane_trims_obliquely() {
    let sheet = up_to(&flat(2.0), Vec3::new(11.0, 0.0, 2.0), ExtendLimit::UpTo(&level(0.0)));
    assert!((area(&sheet) - 180.0).abs() < 1e-7, "{}", area(&sheet));
    let out = trim(&sheet, &slope(0.0, 0.0), Vec3::new(15.0, 0.0, 6.0)).unwrap();
    let corner = (10.0 * tan15() - 2.0) * (10.0 - 2.0 / tan15()) / 2.0;
    assert!((area(&out) - (180.0 - corner)).abs() < 1e-7, "{} vs {}", area(&out), 180.0 - corner);
}

/// A corner far smaller than the sheet, on a sheet never extended, and on one built tall and cut
/// back to the same face.
#[test]
fn a_small_corner_trims_off_a_plain_sheet() {
    let plain = flat(0.0);
    let cut_back = trim(&flat(-1000.0), &level(0.0), Vec3::new(11.0, 0.0, 5.0)).unwrap();
    for h in [0.1, 0.01] {
        corner_trims_off("plain", &plain, 2.0, 180.0, h);
        corner_trims_off("cut back", &cut_back, 2.0, 180.0, h);
    }
}

/// A kept corner (legs 1 up the left edge and tan 15° along the top) worked on again: the level
/// plane 0.1 below its top cuts off a strip from tan 15° wide to 0.9·tan 15°, 0.095·tan 15° in area.
/// Untrim gives a corner of legs 0.1 and 0.1·tan 15° its whole rectangle, 0.01·tan 15°.
#[test]
fn a_small_corner_kept_trims_and_untrims_again() {
    let corner = trim(&flat(0.0), &slope(2.0, 9.0), Vec3::new(2.0 + 0.3 * tan15(), 0.0, 9.9)).unwrap();
    assert!((area(&corner) - tan15() / 2.0).abs() < 1e-9, "{}", area(&corner));
    let strip = trim(&corner, &level(9.9), Vec3::new(2.0 + 0.3 * tan15(), 0.0, 9.95)).unwrap();
    assert!((area(&strip) - 0.095 * tan15()).abs() < 1e-9, "{}", area(&strip));
    let small = trim(&flat(0.0), &slope(2.0, 9.9), Vec3::new(2.0 + 0.03 * tan15(), 0.0, 9.99)).unwrap();
    let whole = untrim(&small, 0, UntrimHoles::All, true, false).unwrap();
    assert!((area(&whole) - 0.01 * tan15()).abs() < 1e-8, "{}", area(&whole));
    assert_eq!((whole.face_count(), whole.edge_count()), (1, 4));
}

/// Split Face 0.1 from a corner of a box's top (18 × 10), by the upright plane at 45° through both
/// sides: the two pieces are told apart by the side of the plane they lie on, and measure 0.005
/// and 180 − 0.005.
#[test]
fn a_small_piece_of_a_split_face_is_told_by_its_side() {
    let r =
        Region2 { outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(18.0, 0.0), Vec2::new(18.0, 10.0), Vec2::new(0.0, 10.0)]), holes: vec![] };
    let block = extrude(&Plane::XY, &[r], 0.0, 10.0).unwrap().pop().unwrap();
    let top = block.face_at(Vec3::new(9.0, 5.0, 10.0), 1e-6).unwrap();
    let along = Vec3::new(FRAC_1_SQRT_2, FRAC_1_SQRT_2, 0.0);
    let tool = SplitTool::Plane(Plane { origin: Vec3::new(17.9, 0.0, 10.0), x: along, y: Vec3::new(0.0, 0.0, 1.0) });
    let (split, from) = split_faces_with_map(&block, &[top], &tool).unwrap();
    let small = split.face_at(Vec3::new(17.97, 0.03, 10.0), 1e-6).unwrap();
    let large = split.face_at(Vec3::new(9.0, 5.0, 10.0), 1e-6).unwrap();
    assert_ne!(small, large);
    assert_eq!((from[small], from[large]), (top, top));
    let sides = split_piece_sides(&split, &[small, large], &tool).unwrap();
    assert_eq!(sides.sides, [vec![Some(true)], vec![Some(false)]]);
}

/// The same corner on a sheet extended from z = 2 down to z = −300, up to a plane, a face and a
/// body, 18 · 310; and extended again, its left edge up to the plane x = −400, 420 · 310, the
/// corner then the one that edge reached.
#[test]
fn a_small_corner_trims_off_a_sheet_extended_up_to_a_target() {
    let r = Region2 {
        outer: Loop2::polygon(&[Vec2::new(-10.0, -10.0), Vec2::new(40.0, -10.0), Vec2::new(40.0, 10.0), Vec2::new(-10.0, 10.0)]),
        holes: vec![],
    };
    let floor = extrude(&Plane::XY, &[r], -302.0, -300.0).unwrap().pop().unwrap();
    let top = floor.face_at(Vec3::new(0.0, 0.0, -300.0), 1e-6).unwrap();
    let (plane, face) = (level(-300.0), SplitTool::Face { body: &floor, face: top });
    let (sheet, edge) = (flat(2.0), Vec3::new(11.0, 0.0, 2.0));
    for (what, limit) in [("plane", ExtendLimit::UpTo(&plane)), ("face", ExtendLimit::UpTo(&face)), ("body", ExtendLimit::UpToBody(&floor))] {
        corner_trims_off(what, &up_to(&sheet, edge, limit), 2.0, 18.0 * 310.0, 0.1);
    }
    let once = up_to(&sheet, edge, ExtendLimit::UpTo(&plane));
    let side = SplitTool::Plane(Plane { origin: Vec3::new(-400.0, 0.0, 0.0), x: Vec3::Y, y: Vec3::new(0.0, 0.0, 1.0) });
    let twice = up_to(&once, Vec3::new(2.0, 0.0, -145.0), ExtendLimit::UpTo(&side));
    corner_trims_off("twice", &twice, -400.0, 420.0 * 310.0, 0.1);
}

/// Two sheets trimmed to each other, the upright one (z 2…10) extended down to the flat one (z =
/// −300, y −5…5, 18 wide) first: 18 · 310 and 18 · 5. Then the corner off the upright one, and a
/// corner off the flat one: legs 0.1 in y and 0.1 in x, by the upright plane through both, 0.005.
#[test]
fn a_small_corner_trims_off_sheets_trimmed_to_each_other() {
    let r =
        Region2 { outer: Loop2::polygon(&[Vec2::new(2.0, -5.0), Vec2::new(20.0, -5.0), Vec2::new(20.0, 5.0), Vec2::new(2.0, 5.0)]), holes: vec![] };
    let base = patch_region(&Plane { origin: Vec3::new(0.0, 0.0, -300.0), ..Plane::XY }, &r).unwrap();
    let keep = |x: f64, y: f64, z: f64| TrimKeep::Side(Vec3::new(x, y, z));
    let (wall, base) = mutual_trim(&flat(2.0), &base, keep(11.0, 0.0, 6.0), keep(11.0, -3.0, -300.0), true).unwrap();
    corner_trims_off("upright", &wall, 2.0, 18.0 * 310.0, 0.1);
    assert!((area(&base) - 90.0).abs() < 1e-7, "{}", area(&base));
    let across = Vec3::new(FRAC_1_SQRT_2, FRAC_1_SQRT_2, 0.0);
    let cut = SplitTool::Plane(Plane { origin: Vec3::new(2.0, -0.1, -300.0), x: across, y: Vec3::new(0.0, 0.0, 1.0) });
    let out = trim(&base, &cut, Vec3::new(15.0, -3.0, -300.0)).unwrap();
    assert!((area(&out) - (90.0 - 0.005)).abs() < 1e-8, "{}", area(&out));
}

/// Four sheets that reach one line, the z axis, each from 2 to 20 off it and z 2…10, leaning on
/// no axis (turned 10°, 97°, 188° and 301° about it): each extended down to z = −300 and in to
/// the axis, up to the plane through the axis square to it, 20 · 310. Then each one's top corner
/// at the axis trims off by the plane through both its legs, 0.1 and 0.1: 0.005.
#[test]
fn sheets_that_reach_one_line_each_trim_there() {
    for turn in [10.0_f64, 97.0, 188.0, 301.0] {
        let (s, c) = (turn.to_radians().det_sin(), turn.to_radians().det_cos());
        let (out, across, up) = (Vec3::new(c, s, 0.0), Vec3::new(-s, c, 0.0), Vec3::new(0.0, 0.0, 1.0));
        let base = Plane { origin: Vec3::new(0.0, 0.0, 2.0), x: out, y: across };
        let line = Seg2::Line { a: Vec2::new(2.0, 0.0), b: Vec2::new(20.0, 0.0) };
        let sheet = extrude_sheet(&base, &[vec![line]], 0.0, 8.0).unwrap();
        let down = up_to(&sheet, out * 11.0 + up * 2.0, ExtendLimit::UpTo(&level(-300.0)));
        let axis = SplitTool::Plane(Plane { origin: Vec3::ZERO, x: across, y: up });
        let whole = up_to(&down, out * 2.0 + up * -145.0, ExtendLimit::UpTo(&axis));
        assert!((area(&whole) - 6200.0).abs() < 1e-5, "{turn}: {}", area(&whole));
        let cut = SplitTool::Plane(Plane { origin: up * 9.9, x: (out + up) * FRAC_1_SQRT_2, y: across });
        let rest = trim(&whole, &cut, out * 10.0).unwrap_or_else(|e| panic!("{turn}: {e}"));
        assert!((area(&rest) - (area(&whole) - 0.005)).abs() < 1e-6, "{turn}: {}", area(&rest));
        let piece = trim(&whole, &cut, out * 0.02 + up * 9.98).unwrap_or_else(|e| panic!("{turn}: {e}"));
        assert!((area(&piece) - 0.005).abs() < 1e-8, "{turn}: {}", area(&piece));
    }
}

/// A quarter of the cylinder of radius 10 about z, built z −1000…10 and cut back to z = 0, 50π.
/// The plane z = 9.9 + y cuts the corner at (10, 0, 10) off: over the angle t from 0 to
/// asin 0.01, a height of 0.1 − 10 sin t, times the radius: t − 100 (1 − cos t) at that end.
#[test]
fn a_small_corner_trims_off_a_cylindrical_sheet() {
    let base = Plane { origin: Vec3::new(0.0, 0.0, -1000.0), ..Plane::XY };
    let arc = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: FRAC_PI_2 };
    let long = extrude_sheet(&base, &[vec![arc]], 0.0, 1010.0).unwrap();
    let middle = Vec3::new(10.0 * FRAC_1_SQRT_2, 10.0 * FRAC_1_SQRT_2, 5.0);
    let sheet = trim(&long, &level(0.0), middle).unwrap();
    let whole = 100.0 * FRAC_PI_2;
    assert!((area(&sheet) - whole).abs() < 1e-7, "{}", area(&sheet));
    let cut =
        SplitTool::Plane(Plane { origin: Vec3::new(0.0, 0.0, 9.9), x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, FRAC_1_SQRT_2, FRAC_1_SQRT_2) });
    let t = 0.01_f64.det_asin();
    let corner = t - 200.0 * (t / 2.0).det_sin() * (t / 2.0).det_sin();
    let rest = trim(&sheet, &cut, middle).unwrap();
    assert!((area(&rest) - (whole - corner)).abs() < 1e-6, "{} vs {}", area(&rest), whole - corner);
}

/// A spline sheet, the parabola y = x²/20 over x 0…10, built z −1000…10 and cut back to z = 0, and
/// built z 2…10 and extended down to z = −300, and lofted from z = 0 to z = 10. Its arc length to x is L(x) = x r/2 + 5 asinh(x/10),
/// r = √(1 + x²/100). The plane z = 9.9 + x cuts the corner at (0, 0, 10) off: over x from 0 to
/// 0.1, a height of 0.1 − x, so 0.1 L(0.1) less the integral of x r, 100 (r³ − 1)/3.
#[test]
fn a_small_corner_trims_off_a_spline_sheet() {
    let r = |x: f64| (1.0 + x * x / 100.0).sqrt();
    let length = |x: f64| x * r(x) / 2.0 + 5.0 * (x / 10.0).det_asinh();
    let at = |z: f64| Plane { origin: Vec3::new(0.0, 0.0, z), ..Plane::XY };
    let arch = || vec![Seg2::Conic { a: Vec2::new(0.0, 0.0), apex: Vec2::new(5.0, 0.0), b: Vec2::new(10.0, 5.0), w: 1.0 }];
    let sheet = |from: f64| extrude_sheet(&at(from), &[arch()], 0.0, 10.0 - from).unwrap();
    let cut = SplitTool::Plane(Plane { origin: Vec3::new(0.0, 0.0, 9.9), x: Vec3::new(FRAC_1_SQRT_2, 0.0, FRAC_1_SQRT_2), y: Vec3::Y });
    let corner = 0.1 * length(0.1) - 100.0 * (r(0.1) * r(0.1) * r(0.1) - 1.0) / 3.0;
    let middle = Vec3::new(5.0, 1.25, 5.0);
    let cut_back = trim(&sheet(-1000.0), &level(0.0), middle).unwrap();
    let extended = up_to(&sheet(2.0), Vec3::new(5.0, 1.25, 2.0), ExtendLimit::UpTo(&level(-300.0)));
    let lofted = loft_sheet(&[(at(0.0), arch()), (at(10.0), arch())]).unwrap();
    for (what, sheet, height) in [("cut back", cut_back, 10.0), ("extended", extended, 310.0), ("lofted", lofted, 10.0)] {
        let whole = height * length(10.0);
        assert!((area(&sheet) - whole).abs() < 1e-8 * whole, "{what}: {} vs {whole}", area(&sheet));
        let rest = trim(&sheet, &cut, middle).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!((area(&rest) - (area(&sheet) - corner)).abs() < 1e-5, "{what}: {} vs {}", area(&rest), area(&sheet) - corner);
    }
}
