use super::*;
use solidcraft_geom::drawing_break::Band;
use solidcraft_geom::drawing_view::{NamedView, Scale};

fn frame() -> ViewFrame {
    ViewFrame::new(NamedView::Front.basis(), Scale::new(1.0, 1.0).unwrap(), Vec2::new(100.0, 10.0), Vec2::new(10.0, 20.0)).unwrap()
}

fn map() -> BreakMap {
    BreakMap::new(-std::f64::consts::FRAC_PI_2, Vec2::new(1.0, 0.0), Scale::new(1.0, 1.0).unwrap(), &[Band { start: 60.0, end: 140.0, gap_mm: 5.0 }])
        .unwrap()
}

fn near(a: Vec2, b: Vec2) {
    assert!((a - b).length() < 1e-8, "{a:?} != {b:?}");
}

#[test]
fn axis_picker_recognizes_every_horizontal_or_vertical_spelling() {
    assert!(same_shortening_axis([-2.0, 0.0], [1.0, 0.0]));
    assert!(same_shortening_axis([0.0, 3.0], [0.0, 1.0]));
    assert!(!same_shortening_axis([1.0, 1.0], [1.0, 0.0]));
    assert!(!same_shortening_axis([0.0, 0.0], [1.0, 0.0]));
}

#[test]
fn shortening_and_inverse_keep_the_original_frame_origin() {
    let (frame, map) = (frame(), map());
    let left = frame.paper_map().apply(Vec2::ZERO);
    let right = frame.paper_map().apply(Vec2::new(200.0, 0.0));
    near(paper_point(&frame, &map, left).unwrap().unwrap(), Vec2::new(-90.0, 10.0));
    let end = paper_point(&frame, &map, right).unwrap().unwrap();
    near(end, Vec2::new(35.0, 10.0));
    near(model_point(&frame, Some(&map), end).unwrap().unwrap(), Vec2::new(200.0, 0.0));
    near(model_point(&frame, None, right).unwrap().unwrap(), Vec2::new(200.0, 0.0));
    assert!(paper_point(&frame, &map, frame.paper_map().apply(Vec2::new(100.0, 0.0))).unwrap().is_none());
    assert!(model_point(&frame, Some(&map), Vec2::new(-27.5, 10.0)).unwrap().is_none());
}

#[test]
fn clipped_edges_and_their_markers_share_paper_gap_and_height() {
    let (frame, map) = (frame(), map());
    let corners = [Vec2::ZERO, Vec2::new(200.0, 0.0), Vec2::new(200.0, 20.0), Vec2::new(0.0, 20.0)];
    let mut parts = Vec::new();
    for (&a, &b) in corners.iter().zip(corners.iter().cycle().skip(1)) {
        parts.extend(line(&frame, &map, frame.paper_map().apply(a), frame.paper_map().apply(b)).unwrap());
    }
    let markers = end_markers(&frame, &map, &parts).unwrap();
    assert_eq!(markers.len(), 2);
    near(markers[0][0], Vec2::new(-30.0, 10.0));
    near(markers[0][1], Vec2::new(-30.0, 30.0));
    near(markers[1][0], Vec2::new(-25.0, 10.0));
    near(markers[1][1], Vec2::new(-25.0, 30.0));
    let before: Aabb2 = [frame.paper_map().apply(Vec2::ZERO), frame.paper_map().apply(Vec2::new(200.0, 20.0))].into_iter().collect();
    let after = boundary(&frame, &map, before).unwrap();
    near(after.min, Vec2::new(-90.0, 10.0));
    near(after.max, Vec2::new(35.0, 30.0));
    assert_eq!(zigzag(markers[0]).len(), 12);
}

#[test]
fn disjoint_rails_never_get_a_marker_across_empty_paper() {
    let (frame, map) = (frame(), map());
    let mut parts = Vec::new();
    for y in [0.0, 10.0, 40.0, 50.0] {
        let a = frame.paper_map().apply(Vec2::new(0.0, y));
        let b = frame.paper_map().apply(Vec2::new(200.0, y));
        parts.extend(line(&frame, &map, a, b).unwrap());
    }
    let why = end_markers(&frame, &map, &parts).unwrap_err();
    assert!(why.to_string().contains("more than two profile boundaries"), "{why}");
}

#[test]
fn pending_markers_clip_in_the_original_plane_before_shortening() {
    let (frame, map) = (frame(), map());
    let bounds = Aabb2 { min: Vec2::ZERO, max: Vec2::new(200.0, 20.0) };
    let angle = -std::f64::consts::FRAC_PI_2;
    let first = marker(&frame, None, bounds, angle, 60.0).unwrap();
    assert_eq!(first.len(), 1);
    assert!(first[0].iter().all(|p| (p.x + 30.0).abs() < 1e-8));
    let later = marker(&frame, Some(&map), bounds, angle, 160.0).unwrap();
    assert_eq!(later.len(), 1);
    assert!(later[0].iter().all(|p| (p.x + 5.0).abs() < 1e-8));
    assert!(marker(&frame, Some(&map), bounds, angle, 100.0).unwrap().is_empty());
    assert!((cut_coordinate(angle, Vec2::new(160.0, 5.0)) - 160.0).abs() < 1e-8);
}

#[test]
fn an_outside_band_does_not_count_as_a_shortened_profile() {
    let frame = frame();
    let map =
        BreakMap::new(-std::f64::consts::FRAC_PI_2, Vec2::new(1.0, 0.0), frame.scale(), &[Band { start: 250.0, end: 300.0, gap_mm: 5.0 }]).unwrap();
    let parts = line(&frame, &map, frame.paper_map().apply(Vec2::ZERO), frame.paper_map().apply(Vec2::new(200.0, 0.0))).unwrap();
    assert!(end_markers(&frame, &map, &parts).is_err());
    let bounds = Aabb2 { min: Vec2::ZERO, max: Vec2::new(200.0, 20.0) };
    assert!(marker(&frame, None, bounds, f64::NAN, 1.0).is_err());
    assert!(model_point(&frame, None, Vec2::new(f64::INFINITY, 0.0)).is_err());
}
