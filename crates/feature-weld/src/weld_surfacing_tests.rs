//! Surfacing: a layer on a flat face, its edges square, run out and rounded against their closed
//! forms, two layers, a round region, the outside of a shaft and the inside of a bore, a bore the
//! layer closes (refused with the thickness that built), two faces across an edge, bead rows, on
//! flat and on round faces; the part unchanged.

use std::f64::consts::PI;

use crate::weld_tolerance::Level;
use cad_values::{Loop2, Vec2};
use solidcraft_kernel::{SmlibCheck, box_solid, cylinder, validity};

use super::*;
use crate::weld::WeldSettings;

fn volume(b: &Body) -> f64 {
    b.volume_at(1e-9).unwrap()
}

fn check(b: &Body, what: &str) {
    let v = validity(b);
    assert!(v.record.is_ok() && matches!(v.smlib, Some(SmlibCheck::Valid)), "{what}: {v:?}");
}

fn close(a: f64, b: f64, rel: f64, what: &str) {
    assert!((a - b).abs() <= rel * b.abs(), "{what}: {a} against {b}");
}

fn style(thickness: f64, layers: usize, edges: LayerEdges) -> SurfacingStyle {
    SurfacingStyle { thickness, layers, edges, rows: None }
}

fn block() -> Body {
    box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(40.0, 25.0, 10.0)).unwrap()
}

const TOP: [f64; 3] = [20.0, 12.5, 10.0];

/// A slab `l` x `w` x `r` whose top edges are rounded (`round`) or chamfered at `r`, the whole
/// height: the middle, the four edge strips (a quarter circle or a half square across), and the
/// four corners where two meet (`2 r³ / 3` rounded, `r³ / 3` chamfered).
fn slab(l: f64, w: f64, r: f64, round: bool) -> f64 {
    let (strip, corner) = if round { (PI * r * r / 4.0, 2.0 * r * r * r / 3.0) } else { (r * r / 2.0, r * r * r / 3.0) };
    (l - 2.0 * r) * (w - 2.0 * r) * r + 2.0 * (l - 2.0 * r + w - 2.0 * r) * strip + 4.0 * corner
}

#[test]
fn a_layer_on_a_flat_face_with_each_kind_of_edge() {
    let part = block();
    let before = part.try_record().unwrap().clone();
    let square = surfacing(&part, &[TOP], None, &style(3.0, 1, LayerEdges::Square), &WeldSettings::default(), Level::C).unwrap();
    check(&square.layers[0], "square");
    close(volume(&square.layers[0]), 40.0 * 25.0 * 3.0, 1e-9, "square");
    let bb = square.layers[0].exact_bounds().unwrap();
    assert!((bb.min.z - 10.0).abs() < 1e-9 && (bb.max.z - 13.0).abs() < 1e-9, "away from the material: {bb:?}");
    for (edges, round) in [(LayerEdges::Rounded, true), (LayerEdges::RunOut, false)] {
        let s = surfacing(&part, &[TOP], None, &style(3.0, 1, edges), &WeldSettings::default(), Level::C).unwrap();
        check(&s.layers[0], "edged");
        assert!(s.notices.is_empty(), "{:?}", s.notices);
        close(volume(&s.layers[0]), slab(40.0, 25.0, 3.0, round), 1e-9, "edged");
    }
    assert_eq!(part.try_record().unwrap(), &before, "part changed");
}

/// Three square layers of 1 mm on the block's 40 x 25 top: each a slab of its own, 1000 mm3 and six
/// faces, one on the other.
#[test]
fn three_square_layers_are_three_slabs_one_on_the_other() {
    let got = surfacing(&block(), &[TOP], None, &style(1.0, 3, LayerEdges::Square), &WeldSettings::default(), Level::C).unwrap();
    assert_eq!(got.layers.len(), 3);
    for (k, layer) in got.layers.iter().enumerate() {
        close(volume(layer), 1000.0, 1e-6, "a layer");
        assert_eq!(layer.face_count(), 6, "layer {k}");
        let bb = layer.exact_bounds().unwrap();
        let low = TOP[2] + k as f64;
        assert!((bb.min.z - low).abs() < 1e-6 && (bb.max.z - low - 1.0).abs() < 1e-6, "layer {k}: {bb:?}");
    }
}

#[test]
fn two_layers_are_two_bodies() {
    let part = block();
    let s = surfacing(&part, &[TOP], None, &style(2.0, 2, LayerEdges::Square), &WeldSettings::default(), Level::C).unwrap();
    assert_eq!(s.layers.len(), 2);
    for l in &s.layers {
        check(l, "layer");
        close(volume(l), 40.0 * 25.0 * 2.0, 1e-9, "layer");
    }
    let bb = s.layers[1].exact_bounds().unwrap();
    assert!((bb.min.z - 12.0).abs() < 1e-9 && (bb.max.z - 14.0).abs() < 1e-9, "{bb:?}");
    // rounded: only the outermost layer's edges, radius one layer
    let s = surfacing(&part, &[TOP], None, &style(2.0, 2, LayerEdges::Rounded), &WeldSettings::default(), Level::C).unwrap();
    close(volume(&s.layers[0]), 40.0 * 25.0 * 2.0, 1e-9, "inner layer");
    // the whole 4 thick, its top edges rounded at r 2, its upright edges square: strips lose
    // (1 - pi / 4) r²; each corner, where two roundings meet at a square upright edge, keeps the
    // 2 r³ / 3 of its r³ that both quarter cylinders hold (as `slab`'s)
    let (l, w, r) = (40.0, 25.0, 2.0);
    let whole = l * w * 4.0 - 2.0 * (l - 2.0 * r + w - 2.0 * r) * (1.0 - PI / 4.0) * r * r - 4.0 * (r * r * r / 3.0);
    close(volume(&s.layers[1]), whole - l * w * 2.0, 1e-9, "outer layer");
}

#[test]
fn a_round_region_of_the_face() {
    let plane = Plane { origin: Vec3::new(0.0, 0.0, 10.0), ..Plane::XY };
    let regions = [Region2 { outer: Loop2::circle(Vec2::new(20.0, 12.5), 8.0), holes: vec![] }];
    let region = SurfacingRegion { plane: &plane, regions: &regions };
    let far = Plane { origin: Vec3::new(0.0, 0.0, 10.0), ..Plane::XY };
    let off = [Region2 { outer: Loop2::circle(Vec2::new(200.0, 12.5), 8.0), holes: vec![] }];
    std::thread::scope(|sc| {
        let h_sq = sc.spawn(|| {
            let part = block();
            let s = surfacing(&part, &[TOP], Some(region), &style(3.0, 1, LayerEdges::Square), &WeldSettings::default(), Level::C).unwrap();
            check(&s.layers[0], "region");
            close(volume(&s.layers[0]), PI * 64.0 * 3.0, 1e-9, "region");
        });
        let h_off = sc.spawn(|| {
            let part = block();
            assert!(matches!(
                surfacing(
                    &part,
                    &[TOP],
                    Some(SurfacingRegion { plane: &far, regions: &off }),
                    &style(3.0, 1, LayerEdges::Square),
                    &WeldSettings::default(),
                    Level::C
                ),
                Err(SurfacingRefusal::RegionOff)
            ));
        });
        // rounded: a cylinder of radius 5 and a quarter torus round it (Pappus)
        let part = block();
        let s = surfacing(&part, &[TOP], Some(region), &style(3.0, 1, LayerEdges::Rounded), &WeldSettings::default(), Level::C).unwrap();
        let want = PI * 25.0 * 3.0 + 2.0 * PI * (5.0 + 4.0 * 3.0 / (3.0 * PI)) * (PI * 9.0 / 4.0);
        close(volume(&s.layers[0]), want, 1e-7, "rounded region");
        h_sq.join().unwrap();
        h_off.join().unwrap();
    });
}

#[test]
fn a_shaft_a_bore_and_a_bore_the_layer_closes() {
    let bored = |r: f64| {
        let block = box_solid(Vec3::new(-10.0, -10.0, 0.0), Vec3::new(10.0, 10.0, 20.0)).unwrap();
        let hole = cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::new(0.0, 0.0, 1.0), r, 22.0).unwrap();
        solidcraft_kernel::boolean(&block, &hole, BoolOp::Cut).unwrap().unwrap()
    };
    std::thread::scope(|sc| {
        let h1 = sc.spawn(|| {
            let shaft = cylinder(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), 4.0, 20.0).unwrap();
            let s = surfacing(&shaft, &[[4.0, 0.0, 10.0]], None, &style(2.0, 1, LayerEdges::Square), &WeldSettings::default(), Level::C).unwrap();
            check(&s.layers[0], "shaft");
            close(volume(&s.layers[0]), PI * (36.0 - 16.0) * 20.0, 1e-9, "shaft");
        });
        let h2 = sc.spawn(|| {
            let s =
                surfacing(&bored(5.0), &[[5.0, 0.0, 10.0]], None, &style(2.0, 1, LayerEdges::Square), &WeldSettings::default(), Level::C).unwrap();
            close(volume(&s.layers[0]), PI * (25.0 - 9.0) * 20.0, 1e-9, "bore");
        });
        let got = surfacing(&bored(2.5), &[[2.5, 0.0, 10.0]], None, &style(3.0, 1, LayerEdges::Square), &WeldSettings::default(), Level::C);
        assert!(matches!(got, Err(SurfacingRefusal::TooThick { fits }) if fits > 2.4 && fits < 2.5), "{got:?}");
        h1.join().unwrap();
        h2.join().unwrap();
    });
}

#[test]
fn two_faces_across_an_edge_take_one_layer() {
    let part = block();
    let s = surfacing(&part, &[TOP, [40.0, 12.5, 5.0]], None, &style(3.0, 1, LayerEdges::Square), &WeldSettings::default(), Level::C).unwrap();
    check(&s.layers[0], "two faces");
    // the top, the side, and the square corner between them
    close(volume(&s.layers[0]), 40.0 * 25.0 * 3.0 + 25.0 * 10.0 * 3.0 + 3.0 * 3.0 * 25.0, 1e-9, "two faces");
}

#[test]
fn the_top_of_two_layers_keeps_its_plan_corners_square() {
    // the top layer (z 12 to 14) is edged along its top only: just above z 12, 0.2 in from the
    // corner, its side stands at x 40 (a rounded plan corner of radius 2 would stand at 38.87)
    let part = block();
    let s = surfacing(&part, &[TOP], None, &style(2.0, 2, LayerEdges::Rounded), &WeldSettings::default(), Level::C).unwrap();
    check(&s.layers[1], "top layer");
    let hit = s.layers[1].face_hits_by_ray([50.0, 24.8, 12.02], [-1.0, 0.0, 0.0]).unwrap().iter().map(|h| h.distance).fold(f64::INFINITY, f64::min);
    assert!(hit < 10.01, "the side stands at x {}", 50.0 - hit);
}

/// `count` pitches of bead rows round a cylinder of radius `r0`, outside it (`out` 1) or in its bore
/// (-1), beads `w` wide and `t` high every `p`: over one pitch the height is √(r² - x²) - (r - t) with
/// r = (w²/4 + t²) / 2t, so its area `a` and the integral `b` of its square are closed forms, and each
/// slice turned round the axis is π ((r0 ± h)² - r0²).
fn rings(r0: f64, out: f64, [t, w, p]: [f64; 3], count: f64) -> f64 {
    use cad_geom::det::DetMath;
    let r = (w * w / 4.0 + t * t) / (2.0 * t);
    let (c, x) = (r - t, p / 2.0);
    let s = x * (r * r - x * x).sqrt() + r * r * (x / r).det_asin();
    let (a, b) = (s - p * c, p * r * r - 2.0 * x * x * x / 3.0 - 2.0 * c * s + p * c * c);
    count * (2.0 * PI * r0 * a + out * PI * b)
}

fn in_rows(thickness: f64, layers: usize) -> SurfacingStyle {
    let rows = Rows { width: FIRST_ROW_WIDTH, overlap: FIRST_ROW_OVERLAP, along: None };
    SurfacingStyle { rows: Some(rows), ..style(thickness, layers, LayerEdges::Rounded) }
}

/// B27-U1: rows round a shaft of radius 10, 20 long: a bead every 5 from end to end, four pitches,
/// one body with a face to a bead (5), its two ends and its foot; on top of a smooth layer they start
/// at radius 12. In a bore of radius 20 they stand inward. On the half of the shaft left by a cut
/// through its axis they are half as much (the rows a thousandth lower than the smooth layer).
#[test]
fn bead_rows_run_round_a_shaft_and_a_bore_rowsround() {
    let shaft = cylinder(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), 10.0, 20.0).unwrap();
    let lay =
        |part: &Body, at: [f64; 3], layers: usize| surfacing(part, &[at], None, &in_rows(2.0, layers), &WeldSettings::default(), Level::C).unwrap();
    let one = lay(&shaft, [10.0, 0.0, 7.0], 1);
    assert!(one.notices.is_empty(), "{:?}", one.notices);
    check(&one.layers[0], "rows round a shaft");
    close(volume(&one.layers[0]), rings(10.0, 1.0, [2.0, 10.0, 5.0], 4.0), 1e-6, "rows round a shaft");
    assert_eq!(one.layers[0].face_count(), 8);
    let two = lay(&shaft, [10.0, 0.0, 7.0], 2);
    assert_eq!(two.layers.len(), 2);
    close(volume(&two.layers[0]), PI * (144.0 - 100.0) * 20.0, 1e-9, "the smooth layer below");
    close(volume(&two.layers[1]), rings(12.0, 1.0, [2.0, 10.0, 5.0], 4.0), 1e-6, "rows on it");

    let block = box_solid(Vec3::new(-30.0, -30.0, 0.0), Vec3::new(30.0, 30.0, 20.0)).unwrap();
    let hole = cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 20.0, 22.0).unwrap();
    let bored = solidcraft_kernel::boolean(&block, &hole, BoolOp::Cut).unwrap().unwrap();
    close(volume(&lay(&bored, [20.0, 0.0, 7.0], 1).layers[0]), rings(20.0, -1.0, [2.0, 10.0, 5.0], 4.0), 1e-6, "rows in a bore");

    // (the half without the line along which the cylinder closes, 35° from x: the other half is two faces)
    let away = box_solid(Vec3::new(0.0, -11.0, -1.0), Vec3::new(11.0, 11.0, 21.0)).unwrap();
    let half = solidcraft_kernel::boolean(&shaft, &away, BoolOp::Cut).unwrap().unwrap();
    let got = lay(&half, [-10.0, 0.0, 7.0], 1);
    check(&got.layers[0], "rows on half a shaft");
    close(volume(&got.layers[0]), rings(10.0, 1.0, [2.0, 10.0, 5.0], 2.0), 3e-3, "rows on half a shaft");
}

/// W567: a click on half a shaft or half a cone covers all of that side, whichever half it is: the kernel keeps
/// one of the two in two faces, parted along the line the round closes on, and a click laid 125 of the shaft's 180
/// degrees. The shaft, r 10 and 20 long: rows as [`rings`], half of four pitches; a smooth layer of 2, half of
/// pi (12² - 10²) 20. The cone, r 10 to 16 over a height of 8, its side 10 long: a smooth layer of 2 is a
/// rectangle of 20 mm² with its middle 13 + 0.8 off the axis, half way round 867.08 mm³ (Pappus), and rows are half
/// of the whole cone's (a thousandth lower, where they are cut to the smooth layer).
#[test]
fn a_layer_on_half_a_shaft_or_cone_covers_the_side_clicked_w567() {
    let lay = |part: &Body, at: [f64; 3], style: &SurfacingStyle| {
        let got = surfacing(part, &[at], None, style, &WeldSettings::default(), Level::C).unwrap();
        assert!(got.notices.is_empty(), "{:?}", got.notices);
        check(&got.layers[0], "half");
        volume(&got.layers[0])
    };
    let (rows, smooth) = (in_rows(2.0, 1), style(2.0, 1, LayerEdges::Square));
    let shaft = cylinder(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), 10.0, 20.0).unwrap();
    let corners = [[5.0, 0.0, 0.0], [10.0, 0.0, 0.0], [16.0, 0.0, 8.0], [5.0, 0.0, 8.0]];
    let outline: Vec<Curve> = (0..4).map(|k| Curve::Line { start: corners[k], end: corners[(k + 1) % 4] }).collect();
    let cone = profiles::revolve_curves(&outline, [0.0; 3], [0.0, 0.0, 1.0], 2.0 * PI, true, None).unwrap();
    // a point on the cone's side, 45 degrees from the plane it is cut in
    let r = 13.0 * std::f64::consts::FRAC_1_SQRT_2;
    let whole = lay(&cone, [r, r, 4.0], &rows);
    for side in [1.0_f64, -1.0] {
        let away = box_solid(Vec3::new((-20.0 * side).min(0.0), -20.0, -1.0), Vec3::new((-20.0 * side).max(0.0), 20.0, 21.0)).unwrap();
        let half = |part: &Body| solidcraft_kernel::boolean(part, &away, BoolOp::Cut).unwrap().unwrap();
        let (shaft, cone) = (half(&shaft), half(&cone));
        let what = format!("the half with x {side}");
        close(lay(&shaft, [10.0 * side, 0.0, 7.0], &rows), rings(10.0, 1.0, [2.0, 10.0, 5.0], 2.0), 3e-3, &what);
        close(lay(&shaft, [10.0 * side, 0.0, 7.0], &smooth), PI * 44.0 * 10.0, 1e-6, &what);
        close(lay(&cone, [r * side, r, 4.0], &rows), whole / 2.0, 3e-3, &what);
        close(lay(&cone, [r * side, r, 4.0], &smooth), 20.0 * PI * 13.8, 1e-6, &what);
    }
}

/// W684: the half shafts of W567, drawn 120 long and cut off at 20 by a plane: the end is small in that plane, so the kernel has
/// a point in no face of the body, and the half in two faces refused its layer. Half of pi (12² - 10²) 20 = 1382.3 mm³.
#[test]
fn a_layer_on_half_a_shaft_cut_off_by_a_plane_covers_the_side_clicked_w684() {
    let shaft = cylinder(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), 10.0, 120.0).unwrap();
    let at = Plane::from_normal(Vec3::new(0.0, 0.0, 20.0), Vec3::new(0.0, 0.0, 1.0)).unwrap();
    let short = solidcraft_kernel::half_space(&shaft, &at, false).unwrap().0.unwrap();
    for side in [1.0_f64, -1.0] {
        let away = box_solid(Vec3::new((-20.0 * side).min(0.0), -20.0, -1.0), Vec3::new((-20.0 * side).max(0.0), 20.0, 21.0)).unwrap();
        let half = solidcraft_kernel::boolean(&short, &away, BoolOp::Cut).unwrap().unwrap();
        let laid = surfacing(&half, &[[10.0 * side, 0.0, 7.0]], None, &style(2.0, 1, LayerEdges::Square), &WeldSettings::default(), Level::C);
        close(volume(&laid.unwrap().layers[0]), PI * 44.0 * 10.0, 1e-6, "half a cut off shaft");
    }
}

/// A ball of radius 20: rings from pole to pole, nowhere thinner than where two beads meet nor
/// thicker than a bead: with t 2 and rows of 10 that is (as flat) about 1.55, so 1.5 to 2.
#[test]
fn bead_rows_run_round_a_ball_rowsround() {
    let ball = solidcraft_kernel::sphere(Vec3::new(0.0, 0.0, 0.0), 20.0).unwrap();
    let s = surfacing(&ball, &[[20.0, 0.0, 0.0]], None, &in_rows(2.0, 1), &WeldSettings::default(), Level::C).unwrap();
    let shell = |h: f64| 4.0 / 3.0 * PI * ((20.0 + h) * (20.0 + h) * (20.0 + h) - 8000.0);
    let v = volume(&s.layers[0]);
    assert!(v > shell(1.5) && v < shell(2.0), "{v}");
}

/// B27-1: the rims of a layer round a shaft are rounded as a plate's edges are, the seam along the
/// shaft left alone: each rim of the 60 x 150 shaft's layer loses (1 - π/4) 3² = 1.9314 mm² turned at
/// the radius of its middle, 33 - 3 (10 - 3π) / (3 (4 - π)) = 32.330 (Pappus): 88279.48 mm³ is left.
#[test]
fn a_layer_round_a_shaft_has_its_rims_rounded() {
    let shaft = cylinder(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), 30.0, 150.0).unwrap();
    let s = surfacing(&shaft, &[[30.0, 0.0, 70.0]], None, &style(3.0, 1, LayerEdges::Rounded), &WeldSettings::default(), Level::C).unwrap();
    assert!(s.notices.is_empty(), "{:?}", s.notices);
    check(&s.layers[0], "rounded rims");
    let lost = (1.0 - PI / 4.0) * 9.0 * 2.0 * PI * (33.0 - (10.0 - 3.0 * PI) / (4.0 - PI));
    close(volume(&s.layers[0]), PI * (33.0 * 33.0 - 900.0) * 150.0 - 2.0 * lost, 1e-7, "rounded rims");
}

/// B27-7: a face 5 wide takes no two roundings of 3: they are laid at the largest that fits, 2.5
/// or just under, and told. What is lost: as in `two_layers_are_two_bodies`.
#[test]
fn a_layer_on_a_narrow_face_is_rounded_as_much_as_fits() {
    let bar = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, 5.0, 40.0)).unwrap();
    let s = surfacing(&bar, &[[50.0, 2.5, 40.0]], None, &style(3.0, 1, LayerEdges::Rounded), &WeldSettings::default(), Level::C).unwrap();
    let [SurfacingNotice::EdgesFitted { asked, laid: r }] = s.notices[..] else { panic!("{:?}", s.notices) };
    assert!(asked == 3.0 && r > 2.4 && r <= 2.5, "{r} of {asked}");
    check(&s.layers[0], "narrow");
    let lost = 2.0 * (100.0 - 2.0 * r + 5.0 - 2.0 * r) * (1.0 - PI / 4.0) * r * r + 4.0 * r * r * r / 3.0;
    close(volume(&s.layers[0]), 100.0 * 5.0 * 3.0 - lost, 1e-6, "narrow");
}

/// B27-U2: rows on a block's top and side, joined over the edge between them. With t 3 and beads of
/// 10 every 5 the rows are nowhere thinner than where two meet, 2.418, and nowhere thicker than the
/// smooth layer: more than (40 · 25 + 25 · 10) · 2.418 + 2.418² · 25, less than the same with 3.
#[test]
fn bead_rows_on_two_faces_are_laid_on_each() {
    let part = block();
    let rows = Rows { width: FIRST_ROW_WIDTH, overlap: FIRST_ROW_OVERLAP, along: None };
    let got = surfacing(
        &part,
        &[TOP, [40.0, 12.5, 5.0]],
        None,
        &SurfacingStyle { thickness: 3.0, layers: 1, edges: LayerEdges::Square, rows: Some(rows) },
        &WeldSettings::default(),
        Level::C,
    );
    let got = got.unwrap();
    assert!(got.notices.is_empty() && got.layers.len() == 1, "{:?}", got.notices);
    check(&got.layers[0], "two faces");
    let over = |h: f64| (40.0 * 25.0 + 25.0 * 10.0) * h + h * h * 25.0;
    let v = volume(&got.layers[0]);
    assert!(v > over(2.418) && v < over(3.0), "{v}");
    assert_eq!(got.layers[0].lumps().unwrap().len(), 1, "one body over the edge");
}

/// The end of a shaft has no straight edge: straight rows all the same, between 1.555 (where two
/// beads meet) and 2 thick on its 100 π mm².
#[test]
fn bead_rows_on_a_shaft_s_end() {
    let shaft = cylinder(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), 10.0, 20.0).unwrap();
    let rows = Rows { width: FIRST_ROW_WIDTH, overlap: FIRST_ROW_OVERLAP, along: None };
    let style = SurfacingStyle { thickness: 2.0, layers: 1, edges: LayerEdges::Square, rows: Some(rows) };
    let got = surfacing(&shaft, &[[0.0, 0.0, 20.0]], None, &style, &WeldSettings::default(), Level::C);
    let v = volume(&got.unwrap().layers[0]);
    assert!(v > 155.5 * PI && v < 200.0 * PI, "{v}");
}

/// W89: a floating layer's bead rows on a sketched rectangle 42 x 20, beads 10 wide lapping half
/// and 2 high along its longer side: a middle every 5 from edge to edge, so across it their tops
/// are arcs of radius (5² + 2²) / (2 · 2) = 7.25 within 2.5 of each middle, four such widths (rows
/// along the shorter side would not end on a whole width). Two layers below the sketch: a smooth
/// slab of 42 · 20 · 2 = 1680, then the same rows hanging from 2 to 4 under it. On a sketched
/// circle of radius 20, with no straight side, the layer is nowhere thinner than where two beads
/// meet, 2.5 off their middles.
#[test]
fn bead_rows_float_on_a_sketch_floatrows() {
    use cad_geom::det::DetMath;
    let plane = Plane { origin: Vec3::new(0.0, 0.0, 0.0), x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 1.0, 0.0) };
    let rows = Rows { width: 10.0, overlap: 0.5, along: None };
    let corners = [Vec2::new(0.0, 0.0), Vec2::new(42.0, 0.0), Vec2::new(42.0, 20.0), Vec2::new(0.0, 20.0)];
    let segs = (0..4).map(|k| Seg2::Line { a: corners[k], b: corners[(k + 1) % 4] }).collect();
    let rectangle = Region2 { outer: Loop2 { segs }, holes: Vec::new() };
    let r = 7.25_f64;
    let half = (r * r - 2.5 * 2.5).sqrt();
    // the area under one top: the arc's height √(r² - x²) - (r - 2) from x = -2.5 to 2.5
    let top = 2.5 * half + r * r * (2.5 / r).det_asin() - 5.0 * (r - 2.0);
    let one = float_rows(&plane, &rectangle, 2.0, 1, rows, false, None).unwrap().layers;
    assert_eq!(one.len(), 1);
    check(&one[0], "rows");
    close(volume(&one[0]), 42.0 * 4.0 * top, 1e-6, "rows");
    let two = float_rows(&plane, &rectangle, 2.0, 2, rows, true, None).unwrap().layers;
    assert_eq!(two.len(), 2);
    close(volume(&two[0]), 1680.0, 1e-9, "the slab");
    close(volume(&two[1]), 42.0 * 4.0 * top, 1e-6, "rows below");
    let bb = two[1].exact_bounds().unwrap();
    assert!((bb.min.z + 4.0).abs() < 1e-6 && (bb.max.z + 2.0).abs() < 1e-6, "{bb:?}");
    let round = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 20.0, start: 0.0, sweep: 2.0 * PI };
    let disc = Region2 { outer: Loop2 { segs: vec![round] }, holes: Vec::new() };
    let v = volume(&float_rows(&plane, &disc, 2.0, 1, rows, false, None).unwrap().layers[0]);
    assert!(v > (half - 5.25) * 400.0 * PI && v < 2.0 * 400.0 * PI, "{v}");
    assert!(float_rows(&plane, &disc, 2.0, 1, Rows { overlap: 1.0, ..rows }, false, None).is_err(), "rows that never move on");
}

fn in_lengths(count: u32, length: f64, pitch: f64) -> Row {
    Row { count, length, pitch, offset: 0.0, reach: None, sections: Vec::new() }
}

/// W89: rows 40 long in three lengths of 8 at a pitch of 16 (0 to 8, 16 to 24, 32 to 40) keep 24/40 of
/// their metal, in three pieces of one body, however the rows are made; the smooth layer below stays
/// whole, 40 x 25 x 3. Lengths with no gap between them are refused. On the block turned 30° about z the
/// rows still start at the face's own end.
#[test]
fn bead_rows_on_a_flat_face_are_laid_in_lengths_f089() {
    let part = block();
    let style = in_rows(3.0, 2);
    let lay = |part: &Body, at: [f64; 3], row: Option<&Row>| surfacing_in_lengths(part, &[at], None, &style, row, &WeldSettings::default(), Level::C);
    let row = in_lengths(3, 8.0, 16.0);
    for prism in [false, true] {
        PRISM.set(prism);
        let whole = lay(&part, TOP, None).unwrap();
        assert!(whole.rows.len() == 1 && (whole.rows[0].length - 40.0).abs() < 1e-6 && !whole.rows[0].closed, "{:?}", whole.rows);
        let got = lay(&part, TOP, Some(&row)).unwrap();
        assert!(got.notices.is_empty() && got.rows[0].told.is_empty(), "{:?} {:?}", got.notices, got.rows);
        check(&got.layers[1], "lengths");
        close(volume(&got.layers[0]), 3000.0, 1e-9, "the layer below");
        close(volume(&got.layers[1]), volume(&whole.layers[1]) * 0.6, 1e-6, "lengths");
        assert_eq!(got.layers[1].lumps().unwrap().len(), 3);
    }
    PRISM.set(ONE_PRISM);
    assert!(matches!(lay(&part, TOP, Some(&in_lengths(3, 8.0, 8.0))), Err(SurfacingRefusal::Lengths(_))), "no gap");
    let turn = affine::rotation([0.0; 3], [0.0, 0.0, 1.0], PI / 6.0).unwrap();
    let turned = solidcraft_kernel::transform_matrix(&part, turn).unwrap();
    let got = lay(&turned, affine::apply_point(&turn, TOP), Some(&row)).unwrap();
    assert!((got.rows[0].length - 40.0).abs() < 1e-6, "{:?}", got.rows);
    close(volume(&got.layers[1]), volume(&lay(&part, TOP, Some(&row)).unwrap().layers[1]), 1e-6, "turned");
}

/// W89: rings round a shaft of radius 10, 20 π round, in four lengths of 2.5 π every 5 π: half of their
/// metal, in four pieces. On half the shaft the rings are 10 π long and open: one length of 5 π from a
/// side is half of what lies there, all of it on one side of the pick. Either half: the line along which the
/// cylinder closes, 35° from x, parts the one with x > 0 into two faces.
#[test]
fn bead_rows_round_a_shaft_are_laid_in_lengths_f089() {
    let shaft = cylinder(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), 10.0, 20.0).unwrap();
    let lay = |part: &Body, x: f64, row: &Row| {
        surfacing_in_lengths(part, &[[x, 0.0, 7.0]], None, &in_rows(2.0, 1), Some(row), &WeldSettings::default(), Level::C).unwrap()
    };
    let got = lay(&shaft, 10.0, &in_lengths(4, 2.5 * PI, 5.0 * PI));
    assert!(got.notices.is_empty() && got.rows[0].closed && (got.rows[0].length - 20.0 * PI).abs() < 1e-6, "{:?} {:?}", got.notices, got.rows);
    check(&got.layers[0], "lengths round a shaft");
    close(volume(&got.layers[0]), rings(10.0, 1.0, [2.0, 10.0, 5.0], 2.0), 1e-6, "lengths round a shaft");
    assert_eq!(got.layers[0].lumps().unwrap().len(), 4);

    for side in [1.0_f64, -1.0] {
        let away = box_solid(Vec3::new((-11.0 * side).min(0.0), -11.0, -1.0), Vec3::new((-11.0 * side).max(0.0), 11.0, 21.0)).unwrap();
        let half = solidcraft_kernel::boolean(&shaft, &away, BoolOp::Cut).unwrap().unwrap();
        let got = lay(&half, 10.0 * side, &in_lengths(1, 5.0 * PI, 5.0 * PI));
        assert!(!got.rows[0].closed && (got.rows[0].length - 10.0 * PI).abs() < 1e-6, "x {side}: {:?}", got.rows);
        close(volume(&got.layers[0]), rings(10.0, 1.0, [2.0, 10.0, 5.0], 1.0), 3e-3, "one length on half a shaft");
        let bb = got.layers[0].exact_bounds().unwrap();
        assert!(bb.min.y > -1e-6 || bb.max.y < 1e-6, "x {side}, from a side to the pick: {bb:?}");
    }
}

/// The sides of a window or of a notch in the rim are no sides of the face: a row in lengths on half a
/// shaft keeps its place and its length. The half (radius 40, 100 long) is 40 pi = 125.66 round and open,
/// so three lengths of 15 every 40 lie at 0 to 15, 40 to 55 and 80 to 95 from a side. The cut-out, 12 wide
/// in the middle, lies from 56.8 to 68.9 whichever side they start from, between two lengths: it takes
/// nothing. (The row ran from the cut-out on.)
#[test]
fn a_window_or_a_notch_in_half_a_shaft_leaves_the_lengths_where_they_are() {
    use cad_geom::det::DetMath;
    let shaft = cylinder(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), 40.0, 100.0).unwrap();
    let away = box_solid(Vec3::new(-41.0, -41.0, -1.0), Vec3::new(0.0, 41.0, 101.0)).unwrap();
    let half = solidcraft_kernel::boolean(&shaft, &away, BoolOp::Cut).unwrap().unwrap();
    // a point of the half at mid-height, that far round from its middle
    let pick = |angle: f64| [40.0 * angle.det_cos(), 40.0 * angle.det_sin(), 50.0];
    let lay = |part: &Body, at: [f64; 3]| {
        let row = in_lengths(3, 15.0, 40.0);
        surfacing_in_lengths(part, &[at], None, &in_rows(2.0, 1), Some(&row), &WeldSettings::default(), Level::C).unwrap()
    };
    let cut = |z: [f64; 2]| {
        let tool = box_solid(Vec3::new(30.0, -6.0, z[0]), Vec3::new(41.0, 6.0, z[1])).unwrap();
        solidcraft_kernel::boolean(&half, &tool, BoolOp::Cut).unwrap().unwrap()
    };
    for at in [pick(1.0), pick(-1.0)] {
        let whole = lay(&half, at);
        check(&whole.layers[0], "half a shaft");
        for (what, part) in [("window", cut([40.0, 60.0])), ("notch", cut([80.0, 101.0]))] {
            let got = lay(&part, at);
            check(&got.layers[0], what);
            assert!(!got.rows[0].closed && (got.rows[0].length - 40.0 * PI).abs() < 1e-6, "{what} {at:?}: {:?}", got.rows);
            assert_eq!(got.layers[0].lumps().unwrap().len(), 3, "{what} {at:?}");
            close(volume(&got.layers[0]), volume(&whole.layers[0]), 1e-5, what);
        }
    }
}

/// N1: the shaft of the test above, its rings 20 pi round: a From/To of 5 pi from 17.5 pi on runs 2.5 pi on over the ring's start, in
/// one piece as much metal as anywhere else (it stopped at the start, half of it), and so do two lengths of 2.5 pi every 5 pi in one
/// of 7.5 pi, 17.5 to 20 and 22.5 to 25.
#[test]
fn a_from_to_round_a_shaft_runs_on_over_the_ring_s_start_n1() {
    let shaft = cylinder(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), 10.0, 20.0).unwrap();
    let one = Row { offset: 17.5 * PI, ..in_lengths(1, 5.0 * PI, 5.0 * PI) };
    let two = Row { offset: 17.5 * PI, reach: Some(25.0 * PI), ..in_lengths(2, 2.5 * PI, 5.0 * PI) };
    for (row, pieces) in [(one, 1), (two, 2)] {
        let style = in_rows(2.0, 1);
        let got = surfacing_in_lengths(&shaft, &[[10.0, 0.0, 7.0]], None, &style, Some(&row), &WeldSettings::default(), Level::C).unwrap();
        assert!(got.rows[0].closed && got.rows[0].told.is_empty(), "{:?}", got.rows);
        close(volume(&got.layers[0]), rings(10.0, 1.0, [2.0, 10.0, 5.0], 1.0), 1e-6, "over the start");
        assert_eq!(got.layers[0].lumps().unwrap().len(), pieces);
    }
}

thread_local! {
    /// Which way this test's straight rows are built ([`one_prism`]).
    pub(super) static PRISM: std::cell::Cell<bool> = const { std::cell::Cell::new(ONE_PRISM) };
}

/// W204: rows on the block's 40 x 25 top as a union of beads and as one prism are the same solid.
/// Beads 10 wide and 3 high every 5 along the 40, a middle on each side edge: five whole pitches
/// across. Over a pitch the top is an arc of radius r = (5² + 3²) / (2 · 3) within 2.5 of a middle,
/// its height √(r² - x²) - (r - 3), so its area is 2.5 √(r² - 2.5²) + r² asin(2.5 / r) - 5 (r - 3).
/// The prism stands on one flat face.
#[test]
fn bead_rows_as_one_prism_are_the_united_beads_w526() {
    use cad_geom::det::DetMath;
    let rows = Rows { width: 10.0, overlap: 0.5, along: None };
    let style = SurfacingStyle { rows: Some(rows), ..style(3.0, 1, LayerEdges::Square) };
    let r = 34.0_f64 / 6.0;
    let top = 2.5 * (r * r - 6.25).sqrt() + r * r * (2.5 / r).det_asin() - 5.0 * (r - 3.0);
    for prism in [false, true] {
        PRISM.set(prism);
        let s = surfacing(&block(), &[TOP], None, &style, &WeldSettings::default(), Level::C).unwrap();
        check(&s.layers[0], "rows");
        close(volume(&s.layers[0]), 40.0 * 5.0 * top, 1e-6, "rows");
        if prism {
            let down = |f: &usize| s.layers[0].face_plane_normal(*f).unwrap().is_some_and(|n| n.value[2] < -0.99);
            assert_eq!((0..s.layers[0].face_count()).filter(down).count(), 1, "one flat underside");
        }
    }
}

/// Beads 12 wide and 1 high that only touch, on a face 101.02 and one 102.02 across: middles every 12
/// from one side to 96, so eight beads and a half end at 102, 0.98 past the first face and 0.02 short of
/// the second. Both ways lay whole beads and cut them at the face. A bead's area is that of a segment 12
/// wide and 1 high, r = (6² + 1²) / 2 = 18.5: r² asin(6 / r) - 6 (r - 1) = 8.0443 mm². The 0.98 missing
/// is 0.2 % of the eight and a half, the 0.01 the prism is joined by 0.5 %.
#[test]
fn touching_beads_on_a_face_a_little_off_whole_rows_build_w526() {
    let rows = Rows { width: 12.0, overlap: 0.0, along: None };
    let style = SurfacingStyle { rows: Some(rows), ..style(1.0, 1, LayerEdges::Square) };
    for across in [101.02, 102.02] {
        let part = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(150.0, across, 10.0)).unwrap();
        for prism in [false, true] {
            PRISM.set(prism);
            let s = surfacing(&part, &[[75.0, 50.0, 10.0]], None, &style, &WeldSettings::default(), Level::C).unwrap();
            assert!(s.notices.is_empty(), "{:?}", s.notices);
            close(volume(&s.layers[0]), 150.0 * 8.5 * 8.0443, 1e-2, "touching beads");
        }
    }
}

/// The same beads round a shaft of radius 20: on 102.02 the rows end at 102 and the 0.02 left is told;
/// before, its row was three points on one line and the weld was refused. On 102 nothing is left, on
/// 101.02 the last bead is cut at the end. Volumes as [`rings`], the join and the cut within 1 %.
#[test]
fn a_rest_too_narrow_for_a_bead_round_a_shaft_is_left_bare_rowsround_w526() {
    let rows = Rows { width: 12.0, overlap: 0.0, along: None };
    let style = SurfacingStyle { rows: Some(rows), ..style(1.0, 1, LayerEdges::Square) };
    for (length, end, left) in [(102.02, 102.0, true), (102.0, 102.0, false), (101.02, 101.02, false)] {
        let shaft = cylinder(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), 20.0, length).unwrap();
        let s = surfacing(&shaft, &[[20.0, 0.0, 50.0]], None, &style, &WeldSettings::default(), Level::C).unwrap();
        check(&s.layers[0], "touching rings");
        match s.notices[..] {
            [SurfacingNotice::RowsShort { bare }] => assert!(left && (bare - 0.02).abs() < 1e-6, "{length}: {bare}"),
            _ => assert!(!left && s.notices.is_empty(), "{length}: {:?}", s.notices),
        }
        let bb = s.layers[0].exact_bounds().unwrap();
        assert!((bb.max.z - bb.min.z - end).abs() < 1e-6, "{length}: {bb:?}");
        close(volume(&s.layers[0]), rings(20.0, 1.0, [1.0, 12.0, 12.0], 8.5), 1e-2, "touching rings");
    }
}

/// What a surfacing weld with bead rows costs built both ways, the faster to be kept (W204): the
/// playground's plate of 150 x 100 with SU07's rows (12 wide lapping 4, 2 high) and with the panel's
/// first sizes. Each number is the middle one of three whole builds, then its picture. Run by name
/// with `--ignored --nocapture`.
#[test]
#[ignore = "a timing, run on its own"]
fn time_bead_rows_both_ways_w526() {
    use std::time::Instant;
    let plate = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(150.0, 100.0, 20.0)).unwrap();
    let middle = |mut times: [f64; 3]| {
        times.sort_by(f64::total_cmp);
        times[1]
    };
    for (what, t, width, overlap) in [("SU07", 2.0, 12.0, 4.0 / 12.0), ("panel sizes", FIRST_THICKNESS, FIRST_ROW_WIDTH, FIRST_ROW_OVERLAP)] {
        let style = SurfacingStyle { rows: Some(Rows { width, overlap, along: None }), ..style(t, 1, LayerEdges::Square) };
        for (way, prism) in [("united beads", false), ("one prism", true)] {
            PRISM.set(prism);
            let (mut built, mut drawn) = ([0.0; 3], [0.0; 3]);
            let mut made = None;
            for i in 0..3 {
                let from = Instant::now();
                let s = surfacing(&plate, &[[75.0, 50.0, 20.0]], None, &style, &WeldSettings::default(), Level::C).unwrap();
                built[i] = from.elapsed().as_secs_f64() * 1e3;
                let from = Instant::now();
                let mesh = s.layers[0].mesh(&solidcraft_kernel::MeshTolerance::chord(0.02)).unwrap();
                drawn[i] = from.elapsed().as_secs_f64() * 1e3;
                assert!(!mesh.triangles.is_empty());
                made = Some(s);
            }
            let body = &made.unwrap().layers[0];
            eprintln!(
                "TIME rows, {what}, {way}: built {:.1} ms, drawn {:.1} ms, {} faces, {:.3} mm3",
                middle(built),
                middle(drawn),
                body.face_count(),
                volume(body)
            );
        }
    }
}

#[test]
fn bead_rows_lie_within_the_layer() {
    let part = block();
    let rows = Rows { width: FIRST_ROW_WIDTH, overlap: FIRST_ROW_OVERLAP, along: None };
    let s = surfacing(
        &part,
        &[TOP],
        None,
        &SurfacingStyle { thickness: 3.0, layers: 1, edges: LayerEdges::Square, rows: Some(rows) },
        &WeldSettings::default(),
        Level::C,
    )
    .unwrap();
    check(&s.layers[0], "rows");
    let v = volume(&s.layers[0]);
    assert!(v > 0.5 * 3000.0 && v < 3000.0, "{v}");
    let bb = s.layers[0].exact_bounds().unwrap();
    assert!(bb.min.z >= 10.0 - 1e-9 && bb.max.z <= 13.0 + 1e-9 && bb.min.x >= -1e-9 && bb.max.x <= 40.0 + 1e-9, "{bb:?}");
}

#[test]
fn bad_input_is_refused() {
    let part = block();
    assert!(matches!(
        surfacing(&part, &[], None, &style(3.0, 1, LayerEdges::Square), &WeldSettings::default(), Level::C),
        Err(SurfacingRefusal::Invalid(_))
    ));
    assert!(matches!(
        surfacing(&part, &[TOP], None, &style(0.0, 1, LayerEdges::Square), &WeldSettings::default(), Level::C),
        Err(SurfacingRefusal::Invalid(_))
    ));
    assert!(matches!(
        surfacing(&part, &[TOP], None, &style(3.0, 0, LayerEdges::Square), &WeldSettings::default(), Level::C),
        Err(SurfacingRefusal::Invalid(_))
    ));
}

#[test]
fn a_region_within_the_tolerance_of_the_face_s_edges_lays_the_whole_face() {
    let part = block();
    let plane = Plane { origin: Vec3::new(0.0, 0.0, 10.0), ..Plane::XY };
    let near = |m: f64| {
        [Region2 {
            outer: Loop2::polygon(&[Vec2::new(m, m), Vec2::new(40.0 - m, m), Vec2::new(40.0 - m, 25.0 - m), Vec2::new(m, 25.0 - m)]),
            holes: vec![],
        }]
    };
    let regions = near(0.05);
    let s = surfacing(
        &part,
        &[TOP],
        Some(SurfacingRegion { plane: &plane, regions: &regions }),
        &style(3.0, 1, LayerEdges::Square),
        &WeldSettings::default(),
        Level::C,
    )
    .unwrap();
    close(volume(&s.layers[0]), 40.0 * 25.0 * 3.0, 1e-9, "snapped to the whole face");
    assert!(matches!(s.notices[..], [SurfacingNotice::RegionSnapped { .. }]), "{:?}", s.notices);
    let regions = near(1.0);
    let s = surfacing(
        &part,
        &[TOP],
        Some(SurfacingRegion { plane: &plane, regions: &regions }),
        &style(3.0, 1, LayerEdges::Square),
        &WeldSettings::default(),
        Level::C,
    )
    .unwrap();
    close(volume(&s.layers[0]), 38.0 * 23.0 * 3.0, 1e-9, "a region 1 inside is built as drawn");
    assert!(s.notices.is_empty(), "{:?}", s.notices);
}

/// A pick beside an edge of a long face takes the face the point lies on, the plate's top, not the
/// wall across the edge: the kernel's `nearest_face` reads picks by the exact distance. Before, it
/// took the wall; a saved weld picked so is built on the top when opened, a `make` result change
/// (result_versions/pending/make-welds-shared-fixes.txt).
#[test]
fn a_pick_beside_an_edge_of_a_long_face_takes_the_face_it_lies_on() {
    let plate = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, 100.0, 1.0)).unwrap();
    let s = surfacing(&plate, &[[50.0, 1.0, 1.0]], None, &style(3.0, 1, LayerEdges::Square), &WeldSettings::default(), Level::C).unwrap();
    close(volume(&s.layers[0]), 100.0 * 100.0 * 3.0, 1e-9, "on the top");
    let bb = s.layers[0].exact_bounds().unwrap();
    assert!((bb.min.z - 1.0).abs() < 1e-9 && (bb.max.z - 4.0).abs() < 1e-9, "up from the top: {bb:?}");
}

/// SU17: the thickness that fits is told rounded down to 0.01 mm, so the size named builds
/// (never 3.9990234375, nor 4.00 where 3.999 is the most that fits).
#[test]
fn layers_too_thick_tell_the_thickness_that_fits_rounded_down() {
    let why = SurfacingRefusal::TooThick { fits: 3.999_023_437_5 }.to_string();
    assert!(why.contains("at most 3.99 mm in all fits"), "{why}");
}
