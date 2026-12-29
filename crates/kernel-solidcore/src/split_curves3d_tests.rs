//! Split Face by curves in space (3D sketch curves, #22414): on the scratch sheet (a circular arc
//! 40 mm wide with an 8 mm rise, radius 29 mm, extruded 30 mm) and on a box's top, each piece's
//! area against its closed form.
use crate::*;
use cad_geom::det::DetMath;
use solidcore_record::{Plane, Seg2, Vec2, Vec3};
use solidcraft_geom::bspline::HPoint;
use solidcraft_geom::prelude::*;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

const R: f64 = 29.0;
const LENGTH: f64 = 30.0;

/// The half angle of the sheet's arc: asin(20 / 29).
fn half() -> f64 {
    (20.0 / R).det_asin()
}

/// The sheet's height above its chord at `x`: z = sqrt(29² − x²) − 21.
fn z(x: f64) -> f64 {
    (R * R - x * x).sqrt() - 21.0
}

/// The scratch sheet: x from -20 to 20, y from 0 to 30, its top at z = 8 over x = 0; one face.
fn sheet() -> Body {
    // Sketch x along X, sketch y along Z: the normal X × Z is -Y, so heights -30..0 are y 30..0.
    let plane = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
    let start = (21.0f64).det_atan2(20.0);
    let arc = Seg2::Arc { center: Vec2::new(0.0, -21.0), radius: R, start, sweep: PI - 2.0 * start };
    let s = extrude_sheet(&plane, &[vec![arc]], -LENGTH, 0.0).unwrap();
    assert_eq!(s.face_count(), 1);
    s
}

/// Each face's area by SMLib's integration, smallest first.
fn areas(b: &Body) -> Vec<f64> {
    let form = b.ops_body().unwrap();
    let mut a: Vec<f64> = (0..b.face_count()).map(|f| form.0.face_area(&form.1, f, 1e-9).unwrap()).collect();
    a.sort_by(f64::total_cmp);
    a
}

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs().max(1e-9)
}

/// The whole sheet: the arc's length 29 · 2 asin(20/29) times 30.
fn whole() -> f64 {
    R * 2.0 * half() * LENGTH
}

fn split_by(body: &Body, faces: &[usize], wires: Vec<Vec<PathSeg>>, along: Option<Vec3>) -> Result<Body> {
    let tool = curves3d_tool(body, faces, wires, along)?;
    split_faces(body, faces, &tool)
}

#[test]
fn the_scratch_sheet_is_what_the_tests_say() {
    let a = areas(&sheet());
    assert!(rel(a[0], whole()) < 1e-9, "{a:?} against {}", whole());
}

/// A straight 3D line lying on the sheet along its length, ending on its two straight edges,
/// swept along the sheet's normal there (the default): the radial plane through the sheet's
/// axis, which meets the sheet in the line itself. The piece past it spans the angle from
/// asin(10/29) to asin(20/29).
#[test]
fn a_straight_line_on_the_sheet_splits_along_itself() {
    let s = sheet();
    let line = vec![PathSeg::Line { a: Vec3::new(10.0, 0.0, z(10.0)), b: Vec3::new(10.0, LENGTH, z(10.0)) }];
    let tool = curves3d_tool(&s, &[0], vec![line.clone()], None).unwrap();
    let SplitTool::Curves3d { wires } = &tool else { panic!("a 3D curve tool") };
    let normal = Vec3::new(10.0, 0.0, z(10.0) + 21.0) * (1.0 / R);
    assert!((wires[0].along - normal).len() < 1e-9, "the sweep is the sheet's normal at the line: {:?}", wires[0].along);
    let split = split_faces(&s, &[0], &tool).unwrap();
    assert_eq!(split.face_count(), 2);
    let a = areas(&split);
    let side = R * (half() - (10.0 / R).det_asin()) * LENGTH;
    assert!(rel(a[0], side) < 1e-6, "{} against {side}", a[0]);
    assert!(rel(a[1], whole() - side) < 1e-6, "{} against {}", a[1], whole() - side);
    assert!(rel(a[0] + a[1], whole()) < 1e-9);
}

/// A 3D spline across the sheet (a quadratic B-spline from edge to edge whose plan view is the
/// parabola y = 5 + x²/80), swept along +Z: the piece on the y = 0 side has the area
/// ∫ (5 + x²/80) · 29 / sqrt(29² − x²) dx over -20..20
/// = 29 · (10 asin(20/29) + (29² asin(20/29) − 20 · 21) / 80).
#[test]
fn a_spline_across_the_sheet_splits_it_in_two() {
    let s = sheet();
    let ctrl = [
        HPoint::weighted(Vec3::new(-20.0, 10.0, 0.0), 1.0),
        HPoint::weighted(Vec3::new(0.0, 0.0, 16.0), 1.0),
        HPoint::weighted(Vec3::new(20.0, 10.0, 0.0), 1.0),
    ];
    let spline = vec![PathSeg::Bezier(SpaceBezier::new(&ctrl).unwrap())];
    let split = split_by(&s, &[0], vec![spline], Some(Vec3::Z)).unwrap();
    assert_eq!(split.face_count(), 2);
    let a = areas(&split);
    let near = R * (10.0 * half() + (R * R * half() - 20.0 * 21.0) / 80.0);
    assert!((near - 300.448).abs() < 1e-3, "{near}");
    assert!(rel(a[0], near) < 1e-6, "{} against {near}", a[0]);
    assert!(rel(a[1], whole() - near) < 1e-6, "{} against {}", a[1], whole() - near);
}

/// The sheet's own cross-section at y = 15, an exact 3D arc from edge to edge over the top:
/// swept along the mean normal (in the arc's plane), it is that plane, which halves the sheet.
#[test]
fn an_arc_on_the_sheet_halves_it() {
    let s = sheet();
    let arc = vec![PathSeg::Arc { a: Vec3::new(-20.0, 15.0, 0.0), center: Vec3::new(0.0, 15.0, -21.0), axis: Vec3::Y, angle: 2.0 * half() }];
    let split = split_by(&s, &[0], vec![arc], None).unwrap();
    assert_eq!(split.face_count(), 2);
    let a = areas(&split);
    assert!(rel(a[0], whole() / 2.0) < 1e-6 && rel(a[1], whole() / 2.0) < 1e-6, "{a:?}");
}

/// The sheet's cross-section at y = 15 as a 3D arc that stops 0.005 mm short of each straight
/// edge (#37174): lengthened to the edges, the cut is one edge. The sheet's two straight edges are
/// each cut in two, its two end arcs stay, and the cut is one: 7 edges. An arc stopping 1 mm short
/// on purpose is carried on by a line as before, so its cut is three edges: 9. Both halve the sheet.
#[test]
fn an_arc_stopping_just_short_of_the_edges_cuts_as_one_edge() {
    let s = sheet();
    for (short, edges) in [(0.005, 7), (1.0, 9)] {
        let t = half() - short / R;
        let a = Vec3::new(-R * t.det_sin(), 15.0, R * t.det_cos() - 21.0);
        let arc = vec![PathSeg::Arc { a, center: Vec3::new(0.0, 15.0, -21.0), axis: Vec3::Y, angle: 2.0 * t }];
        let split = split_by(&s, &[0], vec![arc], None).unwrap();
        assert_eq!(split.face_count(), 2, "{short} mm short");
        assert_eq!(split.edge_count(), edges, "{short} mm short");
        let a = areas(&split);
        assert!(rel(a[0], whole() / 2.0) < 1e-6 && rel(a[1], whole() / 2.0) < 1e-6, "{a:?}");
    }
}

/// A 3D quadratic span on a box's 40 × 30 top from x = 0.005 to 39.995, short of both side edges
/// (#37174). Its x runs evenly and y = 5 + 20 t (1 − t), so its own extension reaches the edges:
/// the box's 12 edges, the two side edges each cut in two, and one cut make 15. Under it lie
/// 39.99 · (5 + 20 / 6) = 333.25 mm² and 0.005 · 5 at each end: 333.30 mm².
#[test]
fn a_spline_stopping_just_short_of_the_edges_cuts_as_one_edge() {
    let b = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 20.0)).unwrap();
    let top = b.face_within(Vec3::new(20.0, 15.0, 20.0), 1e-6).unwrap().unwrap();
    let ctrl = [
        HPoint::weighted(Vec3::new(0.005, 5.0, 20.0), 1.0),
        HPoint::weighted(Vec3::new(20.0, 15.0, 20.0), 1.0),
        HPoint::weighted(Vec3::new(39.995, 5.0, 20.0), 1.0),
    ];
    let spline = vec![PathSeg::Bezier(SpaceBezier::new(&ctrl).unwrap())];
    let tool = curves3d_tool(&b, &[top], vec![spline], None).unwrap();
    let (split, from) = split_faces_with_map(&b, &[top], &tool).unwrap();
    assert_eq!(split.face_count(), 7);
    assert_eq!(split.edge_count(), 15);
    let form = split.ops_body().unwrap();
    let mut a: Vec<f64> =
        (0..split.face_count()).filter(|f| from.get(*f) == Some(&top)).map(|f| form.0.face_area(&form.1, f, 1e-9).unwrap()).collect();
    a.sort_by(f64::total_cmp);
    assert_eq!(a.len(), 2, "{a:?}");
    assert!(rel(a[0], 333.3) < 1e-5 && rel(a[1], 1200.0 - 333.3) < 1e-5, "{a:?}");
}

/// Ends of a spline on a box's 40 × 30 top that the full padding does not suit (#37174).
///
/// The first curve's end slows down: its last span runs x = 0, 39.945, 39.995 in control points,
/// so carried on it turns back at x = 39.99506, before the edge. It is left as it is and continued
/// by the line along its end, which makes one more edge: 12 + 2 + 2 = 16. With `u = 1 - t` it lies
/// `0.1 · u²` below y = 15 and `dx = 2 (39.945 · u + 0.05 · t) du`, so the area under it is
/// `15 · 39.995 - 0.1 · (39.945 / 2 + 0.05 / 6) = 597.92692`, and the line adds `0.005 · 15 =
/// 0.075`. It bends to a radius of 0.05 at its end, where it is slowest; a radius near the
/// tolerance the kernel's check takes for a kink.
///
/// The second ends in a span only 0.01 long, which can be carried on by its own length and no
/// further: enough for the 0.005 to the edge. A line and that span cut: 12 + 2 + 2 = 16 again, with
/// no third piece.
#[test]
fn a_short_end_is_lengthened_only_where_its_own_curve_reaches_the_edge() {
    let b = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 20.0)).unwrap();
    let top = b.face_within(Vec3::new(20.0, 15.0, 20.0), 1e-6).unwrap().unwrap();
    let span = |points: [[f64; 2]; 3]| {
        let ctrl = points.map(|[x, y]| HPoint::weighted(Vec3::new(x, y, 20.0), 1.0));
        PathSeg::Bezier(SpaceBezier::new(&ctrl).unwrap())
    };
    let cut = |wire: Vec<PathSeg>| {
        let tool = curves3d_tool(&b, &[top], vec![wire], None).unwrap();
        split_faces_with_map(&b, &[top], &tool).unwrap()
    };
    let (split, from) = cut(vec![span([[0.0, 14.9], [39.945, 15.0], [39.995, 15.0]])]);
    assert_eq!((split.face_count(), split.edge_count()), (7, 16));
    let form = split.ops_body().unwrap();
    let least = (0..split.face_count())
        .filter(|f| from.get(*f) == Some(&top))
        .map(|f| form.0.face_area(&form.1, f, 1e-9).unwrap())
        .fold(f64::INFINITY, f64::min);
    assert!(rel(least, 598.001_917) < 1e-6, "{least}");

    let to = Vec3::new(39.985, 14.999, 20.0);
    let line = PathSeg::Line { a: Vec3::new(0.0, 14.0, 20.0), b: to };
    let (split, _) = cut(vec![line, span([[39.985, 14.999], [39.99, 15.0], [39.995, 15.0]])]);
    assert_eq!((split.face_count(), split.edge_count()), (7, 16));
}

/// A closed 3D circle of radius 5 on a box's top, swept along the top's normal (the default):
/// the disc and the rest, the disc named inside the loop.
#[test]
fn a_closed_circle_cuts_a_disc_out_of_a_top() {
    let b = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 20.0)).unwrap();
    let top = b.face_within(Vec3::new(20.0, 15.0, 20.0), 1e-6).unwrap().unwrap();
    let circle = vec![PathSeg::Arc { a: Vec3::new(25.0, 15.0, 20.0), center: Vec3::new(20.0, 15.0, 20.0), axis: Vec3::Z, angle: TAU }];
    let tool = curves3d_tool(&b, &[top], vec![circle], None).unwrap();
    let (split, from) = split_faces_with_map(&b, &[top], &tool).unwrap();
    assert_eq!(split.face_count(), 7);
    let pieces: Vec<usize> = (0..split.face_count()).filter(|f| from.get(*f) == Some(&top)).collect();
    assert_eq!(pieces.len(), 2);
    let form = split.ops_body().unwrap();
    let mut a: Vec<(f64, usize)> = pieces.iter().map(|f| (form.0.face_area(&form.1, *f, 1e-9).unwrap(), *f)).collect();
    a.sort_by(|x, y| x.0.total_cmp(&y.0));
    assert!(rel(a[0].0, 25.0 * PI) < 1e-6 && rel(a[1].0, 1200.0 - 25.0 * PI) < 1e-6, "{a:?}");
    let sides = split_piece_sides(&split, &[a[0].1, a[1].1], &tool).unwrap();
    assert_eq!(sides.fields, vec![FieldKind::Loop]);
    assert_eq!(sides.sides, vec![vec![Some(true)], vec![Some(false)]], "the disc is inside the loop");
}

/// A closed 3D circle of radius 0.005 (under the 0.01 a loop used to be sampled to, which made it
/// one chord and no turn) on the top of a 0.04 × 0.03 × 0.02 box cuts a disc of 0.005² π out of
/// it, named inside the loop whichever way round the circle is drawn.
#[test]
fn a_small_closed_circle_is_inside_either_way_round() {
    let b = box_solid(Vec3::ZERO, Vec3::new(0.04, 0.03, 0.02)).unwrap();
    let top = b.face_within(Vec3::new(0.02, 0.015, 0.02), 1e-9).unwrap().unwrap();
    for angle in [TAU, -TAU] {
        let circle = vec![PathSeg::Arc { a: Vec3::new(0.025, 0.015, 0.02), center: Vec3::new(0.02, 0.015, 0.02), axis: Vec3::Z, angle }];
        let tool = curves3d_tool(&b, &[top], vec![circle], None).unwrap();
        let (split, from) = split_faces_with_map(&b, &[top], &tool).unwrap();
        let pieces: Vec<usize> = (0..split.face_count()).filter(|f| from.get(*f) == Some(&top)).collect();
        let form = split.ops_body().unwrap();
        let mut a: Vec<(f64, usize)> = pieces.iter().map(|f| (form.0.face_area(&form.1, *f, 1e-12).unwrap(), *f)).collect();
        a.sort_by(|x, y| x.0.total_cmp(&y.0));
        assert_eq!(a.len(), 2, "{angle}: {a:?}");
        assert!(rel(a[0].0, 0.005 * 0.005 * PI) < 1e-6, "{angle}: {a:?}");
        let sides = split_piece_sides(&split, &[a[0].1, a[1].1], &tool).unwrap();
        assert_eq!(sides.sides, vec![vec![Some(true)], vec![Some(false)]], "{angle}: the disc is inside the loop");
    }
}

/// A closed 3D loop (10, 5, 20), (30, 25, 20), (10, 25, 22), (30, 5, 22) swept along +Z: seen
/// along the sweep a bow tie crossing itself at (20, 15), its lobes the triangles of area
/// ½ · 20 · 10 = 100 above and below that point, turning opposite ways (the total turn is 0). The
/// 40 × 30 top splits into the two lobes and the rest, 1200 − 200 = 1000, and no piece is named
/// inside or outside the loop, since no one side of it is inside for both lobes.
#[test]
fn a_loop_crossing_itself_along_the_sweep_names_no_inside() {
    let b = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 20.0)).unwrap();
    let top = b.face_within(Vec3::new(20.0, 15.0, 20.0), 1e-6).unwrap().unwrap();
    let p = [Vec3::new(10.0, 5.0, 20.0), Vec3::new(30.0, 25.0, 20.0), Vec3::new(10.0, 25.0, 22.0), Vec3::new(30.0, 5.0, 22.0)];
    let bow: Vec<PathSeg> = (0..4).map(|i| PathSeg::Line { a: p[i], b: p[(i + 1) % 4] }).collect();
    let tool = curves3d_tool(&b, &[top], vec![bow], Some(Vec3::Z)).unwrap();
    let (split, from) = split_faces_with_map(&b, &[top], &tool).unwrap();
    let pieces: Vec<usize> = (0..split.face_count()).filter(|f| from.get(*f) == Some(&top)).collect();
    let form = split.ops_body().unwrap();
    let mut a: Vec<(f64, usize)> = pieces.iter().map(|f| (form.0.face_area(&form.1, *f, 1e-9).unwrap(), *f)).collect();
    a.sort_by(|x, y| x.0.total_cmp(&y.0));
    assert_eq!(a.len(), 3, "{a:?}");
    assert!(rel(a[0].0, 100.0) < 1e-6 && rel(a[1].0, 100.0) < 1e-6 && rel(a[2].0, 1000.0) < 1e-6, "{a:?}");
    let faces: Vec<usize> = a.iter().map(|x| x.1).collect();
    let sides = split_piece_sides(&split, &faces, &tool).unwrap();
    assert_eq!(sides.fields, vec![FieldKind::Loop]);
    assert_eq!(sides.sides, vec![vec![None], vec![None], vec![None]], "neither lobe is called inside");
}

/// A 3D line rising steeply over a box's top, from (20, 15, 20) to (20.01, 15, 30), swept along +Z:
/// its sheet is the plane y = 15, and its ends, run on until they have passed the top across the
/// sweep (not only 0.001 of that), halve the 40 × 30 top: 600 and 600.
#[test]
fn a_steep_line_runs_on_across_the_sweep() {
    let b = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 20.0)).unwrap();
    let top = b.face_within(Vec3::new(20.0, 15.0, 20.0), 1e-6).unwrap().unwrap();
    let steep = vec![PathSeg::Line { a: Vec3::new(20.0, 15.0, 20.0), b: Vec3::new(20.01, 15.0, 30.0) }];
    let tool = curves3d_tool(&b, &[top], vec![steep], Some(Vec3::Z)).unwrap();
    let (split, from) = split_faces_with_map(&b, &[top], &tool).unwrap();
    assert_eq!(split.face_count(), 7);
    let form = split.ops_body().unwrap();
    let a: Vec<f64> = (0..split.face_count()).filter(|f| from.get(*f) == Some(&top)).map(|f| form.0.face_area(&form.1, f, 1e-9).unwrap()).collect();
    assert_eq!(a.len(), 2, "{a:?}");
    assert!(a.iter().all(|x| rel(*x, 600.0) < 1e-6), "{a:?}");
}

/// An open clockwise quarter arc on a box's top (radius 5 about (20, 15), from (25, 15) to
/// (20, 10), turning -90° about +Z) is continued along its own travel: before its start toward +Y
/// to the edge at y = 30, after its end toward -X to the edge at x = 0. The piece holding the
/// corner (0, 30) is the rectangle 25 × 20 less the 5 × 5 corner the arc rounds, plus the
/// quarter disc: 500 − 25 + 25π/4; the other is the rest of 1200.
#[test]
fn a_clockwise_open_arc_runs_on_along_its_travel() {
    let b = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 20.0)).unwrap();
    let top = b.face_within(Vec3::new(20.0, 15.0, 20.0), 1e-6).unwrap().unwrap();
    let arc = vec![PathSeg::Arc { a: Vec3::new(25.0, 15.0, 20.0), center: Vec3::new(20.0, 15.0, 20.0), axis: Vec3::Z, angle: -FRAC_PI_2 }];
    let tool = curves3d_tool(&b, &[top], vec![arc], None).unwrap();
    let (split, from) = split_faces_with_map(&b, &[top], &tool).unwrap();
    assert_eq!(split.face_count(), 7);
    let form = split.ops_body().unwrap();
    let mut a: Vec<f64> =
        (0..split.face_count()).filter(|f| from.get(*f) == Some(&top)).map(|f| form.0.face_area(&form.1, f, 1e-9).unwrap()).collect();
    a.sort_by(f64::total_cmp);
    let corner = 475.0 + 25.0 * PI / 4.0;
    assert_eq!(a.len(), 2, "{a:?}");
    assert!(rel(a[0], corner) < 1e-6 && rel(a[1], 1200.0 - corner) < 1e-6, "{a:?} against {corner}");
}

/// A sweep lying in the face's tangent plane all along the curve is refused, and so is a curve
/// whose sheet misses the face; a zero direction is refused too.
#[test]
fn a_sweep_along_the_face_and_a_curve_that_misses_are_refused() {
    let b = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 20.0)).unwrap();
    let top = b.face_within(Vec3::new(20.0, 15.0, 20.0), 1e-6).unwrap().unwrap();
    let along_x = vec![PathSeg::Line { a: Vec3::new(5.0, 15.0, 20.0), b: Vec3::new(35.0, 15.0, 20.0) }];
    let e = curves3d_tool(&b, &[top], vec![along_x.clone()], Some(Vec3::Y)).unwrap_err().to_string();
    assert!(e.contains("tangent"), "{e}");
    let e = curves3d_tool(&b, &[top], vec![along_x.clone()], Some(Vec3::ZERO)).unwrap_err().to_string();
    assert!(e.contains("nonzero"), "{e}");
    // Along the line itself (here also along the top): refused as running along the face.
    let e = split_by(&b, &[top], vec![along_x], Some(Vec3::X)).unwrap_err().to_string();
    assert!(e.contains("tangent"), "{e}");
    // A line standing up through the top swept along itself: its sweep has no area.
    let upright = vec![PathSeg::Line { a: Vec3::new(20.0, 15.0, 10.0), b: Vec3::new(20.0, 15.0, 30.0) }];
    let e = split_by(&b, &[top], vec![upright], Some(Vec3::Z)).unwrap_err().to_string();
    assert!(e.contains("along the split direction"), "{e}");
    // Beside the sheet: it lies over no point of the face, so there is no normal to default to;
    // along +Z its sheet stands beside the face and misses it.
    let s = sheet();
    let beside = vec![PathSeg::Line { a: Vec3::new(30.0, 0.0, 0.0), b: Vec3::new(30.0, LENGTH, 0.0) }];
    let e = split_by(&s, &[0], vec![beside.clone()], None).unwrap_err().to_string();
    assert!(e.contains("give a direction"), "{e}");
    let e = split_by(&s, &[0], vec![beside], Some(Vec3::Z)).unwrap_err().to_string();
    assert!(e.contains("does not cross"), "{e}");
    assert!(curves3d_tool(&s, &[0], vec![], None).is_err());
    assert!(curves3d_tool(&s, &[0], vec![vec![]], None).is_err());
    let quarter = vec![PathSeg::Arc { a: Vec3::new(-20.0, 15.0, 0.0), center: Vec3::new(0.0, 15.0, -21.0), axis: Vec3::Y, angle: FRAC_PI_2 * 5.0 }];
    assert!(split_by(&s, &[0], vec![quarter], None).is_err(), "more than a turn");
}

/// A loop on the front of a cylinder of radius 40 and height 100: where the cylinder of radius
/// `r` about the x axis at mid height meets the front, as `n` lines short enough to lie on it.
fn loop_on_the_front(r: f64, n: usize) -> Vec<PathSeg> {
    let at = |i: usize| {
        let t = TAU * (i % n) as f64 / n as f64;
        let (y, z) = (r * t.det_cos(), r * t.det_sin());
        Vec3::new((1600.0 - y * y).sqrt(), y, 50.0 + z)
    };
    (0..n).map(|i| PathSeg::Line { a: at(i), b: at(i + 1) }).collect()
}

/// A closed curve lying on the front of a cylinder cuts one patch out of the side, not the same
/// one out of the back as well (#37175). The patch is the polygon's seen along x, each strip
/// stretched by 40 / sqrt(1600 − y²): ∫ 2 sqrt(15² − y²) · 40 / sqrt(1600 − y²) dy = 719.99 for
/// the circle, less under 0.2 % for the polygon. The tool left as it was made still cuts both.
#[test]
fn a_loop_on_the_front_of_a_cylinder_leaves_the_back_whole() {
    let b = cylinder(Vec3::ZERO, Vec3::Z, 40.0, 100.0).unwrap();
    let side = b.face_within(Vec3::new(40.0, 0.0, 50.0), 1e-6).unwrap().unwrap();
    let through = curves3d_tool(&b, &[side], vec![loop_on_the_front(15.0, 96)], Some(Vec3::X)).unwrap();
    let held = curves3d_on_faces(&b, &[side], &through).unwrap().unwrap();
    let SplitTool::Curves3d { wires } = &held else { panic!("a 3D curve tool") };
    let [lo, hi] = wires[0].span.unwrap();
    // The far side is nearest behind the loop's widest points, 2 sqrt(1600 − 225) away.
    assert!((lo + (1600.0f64 - 225.0).sqrt()).abs() < 1e-6 && hi == f64::INFINITY, "{lo} {hi}");

    let patches = |tool: &SplitTool| {
        let (split, from) = split_faces_with_map(&b, &[side], tool).unwrap();
        let pieces: Vec<usize> = (0..split.face_count()).filter(|f| from.get(*f) == Some(&side)).collect();
        let form = split.ops_body().unwrap();
        let mut a: Vec<(f64, usize)> = pieces.iter().map(|f| (form.0.face_area(&form.1, *f, 1e-9).unwrap(), *f)).collect();
        a.sort_by(|x, y| x.0.total_cmp(&y.0));
        let faces: Vec<usize> = a.iter().map(|x| x.1).collect();
        let sides = split_piece_sides(&split, &faces, tool).unwrap().sides;
        (a.iter().map(|x| x.0).collect::<Vec<_>>(), sides, split)
    };
    let (areas, _, _) = patches(&through);
    assert_eq!(areas.len(), 3, "swept through, the back is cut too: {areas:?}");
    let (areas, sides, split) = patches(&held);
    assert_eq!(areas.len(), 2, "{areas:?}");
    assert!(areas[0] < 719.99 && areas[0] > 719.99 * 0.998, "{areas:?}");
    assert!(rel(areas[0] + areas[1], 80.0 * PI * 100.0) < 1e-6, "{areas:?}");
    assert_eq!(sides, vec![vec![Some(true)], vec![Some(false)]], "the patch is inside the loop, the rest outside");
    assert!(split.face_within(Vec3::new(-40.0, 0.0, 50.0), 1e-6).unwrap() == split.face_within(Vec3::new(-40.0, 0.0, 5.0), 1e-6).unwrap());
}

/// Only a closed curve on the faces that its sweep meets again gets a span: a circle on a flat
/// top, an open line along the front of a cylinder and a loop held off it are swept as before.
#[test]
fn a_curve_that_needs_no_span_keeps_its_whole_sweep() {
    let spanned =
        |b: &Body, f: usize, w: Vec<PathSeg>| curves3d_on_faces(b, &[f], &curves3d_tool(b, &[f], vec![w], Some(Vec3::X)).unwrap()).unwrap().is_some();
    let b = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 20.0)).unwrap();
    let end = b.face_within(Vec3::new(40.0, 15.0, 10.0), 1e-6).unwrap().unwrap();
    let circle = vec![PathSeg::Arc { a: Vec3::new(40.0, 20.0, 10.0), center: Vec3::new(40.0, 15.0, 10.0), axis: Vec3::X, angle: TAU }];
    assert!(!spanned(&b, end, circle));
    let c = cylinder(Vec3::ZERO, Vec3::Z, 40.0, 100.0).unwrap();
    let side = c.face_within(Vec3::new(40.0, 0.0, 50.0), 1e-6).unwrap().unwrap();
    let line = vec![PathSeg::Line { a: Vec3::new(40.0, 0.0, 10.0), b: Vec3::new(40.0, 0.0, 90.0) }];
    assert!(!spanned(&c, side, line));
    let off = vec![PathSeg::Arc { a: Vec3::new(45.0, 20.0, 50.0), center: Vec3::new(45.0, 0.0, 50.0), axis: Vec3::X, angle: TAU }];
    assert!(!spanned(&c, side, off));
    // Corners on the cylinder, chords through it: no curve on the face, though its ends are.
    let x = 79.0f64.sqrt();
    let corners = [[40.0, 0.0, 20.0], [x, 39.0, 20.0], [x, 39.0, 80.0], [x, -39.0, 80.0], [x, -39.0, 20.0]].map(|[x, y, z]| Vec3::new(x, y, z));
    let chords = (0..5).map(|i| PathSeg::Line { a: corners[i], b: corners[(i + 1) % 5] }).collect();
    assert!(!spanned(&c, side, chords));
    // Two rulings joined by arcs lie on it all the way round.
    let arc = |a: [f64; 3], z: f64, axis: Vec3| PathSeg::Arc {
        a: Vec3::new(a[0], a[1], a[2]),
        center: Vec3::new(0.0, 0.0, z),
        axis,
        angle: 2.0 * 0.6f64.det_asin(),
    };
    let ruling = |y: f64, a: f64, b: f64| PathSeg::Line { a: Vec3::new(32.0, y, a), b: Vec3::new(32.0, y, b) };
    let strip =
        vec![arc([32.0, -24.0, 20.0], 20.0, Vec3::Z), ruling(24.0, 20.0, 80.0), arc([32.0, 24.0, 80.0], 80.0, -Vec3::Z), ruling(-24.0, 80.0, 20.0)];
    assert!(spanned(&c, side, strip));
}

/// The circle along the top of a ring (major radius 30, minor 10) goes round it: cut only where it
/// lies, the ring's side still divides (at the curve and the face's own seam), and the bottom,
/// which the whole sweep cuts too, is left whole. The pieces add up to 4π² · 30 · 10.
#[test]
fn a_loop_round_a_ring_is_cut_along_its_top_only() {
    let b = torus(Vec3::ZERO, 30.0, 10.0).unwrap();
    assert_eq!(b.face_count(), 1);
    let top = vec![PathSeg::Arc { a: Vec3::new(30.0, 0.0, 10.0), center: Vec3::new(0.0, 0.0, 10.0), axis: Vec3::Z, angle: TAU }];
    let through = curves3d_tool(&b, &[0], vec![top], None).unwrap();
    let on = curves3d_on_faces(&b, &[0], &through).unwrap().unwrap();
    let (all, one) = (split_faces(&b, &[0], &through).unwrap(), split_faces(&b, &[0], &on).unwrap());
    assert!(one.face_count() > 1 && one.face_count() < all.face_count(), "{} and {}", one.face_count(), all.face_count());
    for s in [&all, &one] {
        assert!(rel(areas(s).iter().sum(), 4.0 * PI * PI * 300.0) < 1e-6, "{:?}", areas(s));
    }
}

/// A closed curve on the side of [`cylinder`] of radius 20 about z (its wall 60 high), as `n`
/// short lines: `half` (radians) round to each side of -x and 12 up and down, an ellipse where
/// the wall is unrolled, of area π · 20 half · 12.
fn ellipse_on_the_back(half: f64, n: usize) -> Vec<PathSeg> {
    let at = |i: usize| {
        let t = TAU * (i % n) as f64 / n as f64;
        let u = PI + half * t.det_cos();
        Vec3::new(20.0 * u.det_cos(), 20.0 * u.det_sin(), 30.0 + 12.0 * t.det_sin())
    };
    (0..n).map(|i| PathSeg::Line { a: at(i), b: at(i + 1) }).collect()
}

/// `b`'s face at `at` split as Split Face does with no direction: along the curves alone where
/// that divides it. The split and what of it strays from the curves.
fn split_undirected(b: &Body, at: Vec3, wires: Vec<Vec<PathSeg>>) -> (Body, Vec<CutStray>) {
    let face = b.face_within(at, 1e-6).unwrap().unwrap();
    let through = curves3d_tool(b, &[face], wires, None).unwrap();
    let held = curves3d_on_faces(b, &[face], &through).unwrap().and_then(|t| split_faces(b, &[face], &t).ok().map(|s| (t, s)));
    let (tool, split) = held.unwrap_or_else(|| (through.clone(), split_faces(b, &[face], &through).unwrap()));
    let strays = curves3d_strays(b, &[face], &tool, &split).unwrap();
    (split, strays)
}

/// Up to 80° to each side one direction cuts the loop alone: π · 20 · (80° in radians) · 12 =
/// 1052.76 less the polygon's 0.02 %, and nothing strays. At 100° the wall has turned away at the
/// loop's ends and the sheet meets it a second time: the cut is named, at a point well off the
/// loop (#43373).
#[test]
fn a_loop_too_far_round_a_cylinder_strays() {
    let b = cylinder(Vec3::ZERO, Vec3::Z, 20.0, 60.0).unwrap();
    let back = Vec3::new(-20.0, 0.0, 5.0);
    let (split, strays) = split_undirected(&b, back, vec![ellipse_on_the_back(80f64.to_radians(), 320)]);
    let true_area = PI * 20.0 * 80f64.to_radians() * 12.0;
    assert!(strays.is_empty(), "{strays:?}");
    assert!(areas(&split).iter().any(|a| rel(*a, true_area) < 1e-3), "{:?} {true_area}", areas(&split));
    let wire = ellipse_on_the_back(100f64.to_radians(), 320);
    let points: Vec<Vec3> = wire.iter().map(PathSeg::start).collect();
    let (_, strays) = split_undirected(&b, back, vec![wire]);
    let [s] = strays[..] else { panic!("{strays:?}") };
    assert!(s.wire == 0 && s.closed && s.turned, "{s:?}");
    let nearest = points.iter().map(|p| (*p - s.at).len()).fold(f64::INFINITY, f64::min);
    assert!(nearest > 1.0 && ((s.at.x * s.at.x + s.at.y * s.at.y).sqrt() - 20.0).abs() < 1e-3, "{s:?} {nearest}");
    // Beside a loop that cuts rightly, only the one that strays is named.
    let small: Vec<PathSeg> = {
        let up = |p: Vec3| Vec3::new(p.x, p.y, 50.0 + (p.z - 30.0) / 4.0);
        ellipse_on_the_back(0.2, 72).iter().map(|s| PathSeg::Line { a: up(s.start()), b: up(s.end()) }).collect()
    };
    let (_, strays) = split_undirected(&b, back, vec![small, ellipse_on_the_back(100f64.to_radians(), 320)]);
    assert_eq!(strays.iter().map(|s| s.wire).collect::<Vec<_>>(), [1], "{strays:?}");
}

/// A circle right round the wall is cut rightly although the wall faces away from the sweep over
/// half of it: a flat curve's sheet is a plane, and meets the wall along the curve alone. So the
/// cut is judged, not how far the wall turns.
#[test]
fn a_ring_round_the_wall_does_not_stray() {
    let b = cylinder(Vec3::ZERO, Vec3::Z, 20.0, 60.0).unwrap();
    let n = 160;
    let at = |i: usize| {
        let u = TAU * (i % n) as f64 / n as f64;
        Vec3::new(20.0 * u.det_cos(), 20.0 * u.det_sin(), 30.0 + 10.0 * u.det_sin())
    };
    let ring: Vec<PathSeg> = (0..n).map(|i| PathSeg::Line { a: at(i), b: at(i + 1) }).collect();
    let face = b.face_within(Vec3::new(20.0, 0.0, 5.0), 1e-6).unwrap().unwrap();
    let tool = curves3d_tool(&b, &[face], vec![ring], Some(Vec3::X)).unwrap();
    let split = split_faces(&b, &[face], &tool).unwrap();
    // Half the wall, 20 · 60 · π, on each side of the tilted plane.
    assert_eq!(areas(&split).iter().filter(|a| rel(**a, 1200.0 * PI) < 1e-3).count(), 2, "{:?}", areas(&split));
    assert_eq!(curves3d_strays(&b, &[face], &tool, &split).unwrap(), []);
}

/// An open line along the wall is swept through to the far side by design, and a curve off the
/// faces is swept onto them: neither strays. Nor does any other tool.
#[test]
fn a_cut_swept_through_by_design_does_not_stray() {
    let b = cylinder(Vec3::ZERO, Vec3::Z, 20.0, 60.0).unwrap();
    let back = Vec3::new(-20.0, 0.0, 5.0);
    let line = vec![PathSeg::Line { a: Vec3::new(-20.0, 0.0, 10.0), b: Vec3::new(-20.0, 0.0, 50.0) }];
    assert_eq!(split_undirected(&b, back, vec![line]).1, []);
    let off = vec![PathSeg::Arc { a: Vec3::new(-30.0, 8.0, 30.0), center: Vec3::new(-30.0, 0.0, 30.0), axis: Vec3::X, angle: TAU }];
    assert_eq!(split_undirected(&b, back, vec![off]).1, []);
    let face = b.face_within(back, 1e-6).unwrap().unwrap();
    let tool = SplitTool::Plane(Plane::XY.offset(30.0));
    let split = split_faces(&b, &[face], &tool).unwrap();
    assert_eq!(curves3d_strays(&b, &[face], &tool, &split).unwrap(), []);
}

/// Stopped work while the bodies are made ready to be looked at is a stop, not "no strays".
#[test]
fn a_stop_before_the_look_for_strays_is_passed_on() {
    let b = cylinder(Vec3::ZERO, Vec3::Z, 20.0, 60.0).unwrap();
    let face = b.face_within(Vec3::new(-20.0, 0.0, 5.0), 1e-6).unwrap().unwrap();
    let tool = curves3d_tool(&b, &[face], vec![ellipse_on_the_back(100f64.to_radians(), 72)], None).unwrap();
    let split = split_faces(&b, &[face], &tool).unwrap();
    assert_eq!(curves3d_strays(&b, &[face], &tool, &split).unwrap().len(), 1);
    b.release_kernel_form();
    split.release_kernel_form();
    let token = solidcore_ops::cancel::CancelToken::new();
    token.cancel();
    let got = solidcore_ops::cancel::within(&token, || curves3d_strays(&b, &[face], &tool, &split));
    assert!(matches!(got, Err(KernelError::Stopped(_))), "{got:?}");
}

/// A 184° flat arc is run on right round the wall and halves it, as a 120° one does: that the wall
/// turns away at its last 2° changes nothing, so it is not named.
#[test]
fn an_arc_past_half_a_turn_does_not_stray() {
    let b = cylinder(Vec3::ZERO, Vec3::Z, 20.0, 60.0).unwrap();
    for degrees in [120.0f64, 184.0] {
        let u = 0.5 * degrees.to_radians();
        let a = Vec3::new(-20.0 * u.det_cos(), 20.0 * u.det_sin(), 30.0);
        let arc = vec![PathSeg::Arc { a, center: Vec3::new(0.0, 0.0, 30.0), axis: Vec3::Z, angle: 2.0 * u }];
        let (split, strays) = split_undirected(&b, Vec3::new(-20.0, 0.0, 5.0), vec![arc]);
        assert_eq!(areas(&split).iter().filter(|a| rel(**a, 1200.0 * PI) < 1e-6).count(), 2, "{degrees}: {:?}", areas(&split));
        assert_eq!(strays, [], "{degrees}");
    }
}
