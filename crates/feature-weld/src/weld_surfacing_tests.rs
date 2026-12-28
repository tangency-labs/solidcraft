//! Surfacing: a layer on a flat face, its edges square, run out and rounded against their closed
//! forms, two layers, a round region, the outside of a shaft and the inside of a bore, a bore the
//! layer closes (refused with the thickness that built), two faces across an edge, bead rows; the
//! part unchanged.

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
    let part = block();
    let plane = Plane { origin: Vec3::new(0.0, 0.0, 10.0), ..Plane::XY };
    let regions = [Region2 { outer: Loop2::circle(Vec2::new(20.0, 12.5), 8.0), holes: vec![] }];
    let region = SurfacingRegion { plane: &plane, regions: &regions };
    let s = surfacing(&part, &[TOP], Some(region), &style(3.0, 1, LayerEdges::Square), &WeldSettings::default(), Level::C).unwrap();
    check(&s.layers[0], "region");
    close(volume(&s.layers[0]), PI * 64.0 * 3.0, 1e-9, "region");
    // rounded: a cylinder of radius 5 and a quarter torus round it (Pappus)
    let s = surfacing(&part, &[TOP], Some(region), &style(3.0, 1, LayerEdges::Rounded), &WeldSettings::default(), Level::C).unwrap();
    let want = PI * 25.0 * 3.0 + 2.0 * PI * (5.0 + 4.0 * 3.0 / (3.0 * PI)) * (PI * 9.0 / 4.0);
    close(volume(&s.layers[0]), want, 1e-7, "rounded region");
    let far = Plane { origin: Vec3::new(0.0, 0.0, 10.0), ..Plane::XY };
    let off = [Region2 { outer: Loop2::circle(Vec2::new(200.0, 12.5), 8.0), holes: vec![] }];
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
}

#[test]
fn a_shaft_a_bore_and_a_bore_the_layer_closes() {
    let shaft = cylinder(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), 4.0, 20.0).unwrap();
    let s = surfacing(&shaft, &[[4.0, 0.0, 10.0]], None, &style(2.0, 1, LayerEdges::Square), &WeldSettings::default(), Level::C).unwrap();
    check(&s.layers[0], "shaft");
    close(volume(&s.layers[0]), PI * (36.0 - 16.0) * 20.0, 1e-9, "shaft");
    let bored = |r: f64| {
        let block = box_solid(Vec3::new(-10.0, -10.0, 0.0), Vec3::new(10.0, 10.0, 20.0)).unwrap();
        let hole = cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::new(0.0, 0.0, 1.0), r, 22.0).unwrap();
        solidcraft_kernel::boolean(&block, &hole, BoolOp::Cut).unwrap().unwrap()
    };
    let s = surfacing(&bored(5.0), &[[5.0, 0.0, 10.0]], None, &style(2.0, 1, LayerEdges::Square), &WeldSettings::default(), Level::C).unwrap();
    close(volume(&s.layers[0]), PI * (25.0 - 9.0) * 20.0, 1e-9, "bore");
    let got = surfacing(&bored(2.5), &[[2.5, 0.0, 10.0]], None, &style(3.0, 1, LayerEdges::Square), &WeldSettings::default(), Level::C);
    assert!(matches!(got, Err(SurfacingRefusal::TooThick { fits }) if fits > 2.4 && fits < 2.5), "{got:?}");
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

#[test]
fn bead_rows_on_two_faces_are_refused() {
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
    assert!(matches!(got, Err(SurfacingRefusal::RowsOnOneFace)), "{:?}", got.map(|s| s.notices));
}

#[test]
fn bead_rows_on_a_round_face_need_their_direction() {
    let shaft = cylinder(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), 10.0, 20.0).unwrap();
    let rows = Rows { width: FIRST_ROW_WIDTH, overlap: FIRST_ROW_OVERLAP, along: None };
    let style = SurfacingStyle { thickness: 2.0, layers: 1, edges: LayerEdges::Square, rows: Some(rows) };
    let got = surfacing(&shaft, &[[0.0, 0.0, 20.0]], None, &style, &WeldSettings::default(), Level::C);
    assert!(matches!(got, Err(SurfacingRefusal::RowsNeedStraightEdge)), "{:?}", got.map(|s| s.notices));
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
    let shaft = cylinder(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), 4.0, 20.0).unwrap();
    let got = surfacing(
        &shaft,
        &[[4.0, 0.0, 10.0]],
        None,
        &SurfacingStyle { thickness: 1.0, layers: 1, edges: LayerEdges::Square, rows: Some(rows) },
        &WeldSettings::default(),
        Level::C,
    );
    assert!(matches!(got, Err(SurfacingRefusal::RowsNeedFlat)), "{got:?}");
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
