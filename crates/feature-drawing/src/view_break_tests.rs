use super::*;
use solidcraft_geom::drawing_break::Band;
use solidcraft_geom::drawing_view::{NamedView, Scale};
use solidcraft_math::ArcMap;
use solidcraft_math::prelude::*;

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

#[test]
fn exact_arcs_on_retained_ends_translate_and_removed_arcs_disappear() {
    let (frame, map) = (frame(), map());
    let circle = |x| frame.seg_to_paper(&Seg2::Arc { center: Vec2::new(x, 10.0), radius: 5.0, start: 0.0, sweep: std::f64::consts::TAU });
    assert_eq!(arc(&frame, &map, &circle(40.0)).unwrap(), Some(circle(40.0)));
    let expected = circle(160.0).mapped(|p| p - Vec2::new(75.0, 0.0), ArcMap::turn(0.0, false));
    assert_eq!(arc(&frame, &map, &circle(160.0)).unwrap(), Some(expected));
    assert!(arc(&frame, &map, &circle(100.0)).unwrap().is_none());
    assert!(arc(&frame, &map, &circle(60.0)).unwrap_err().to_string().contains("break boundary"));
    // Both endpoints are at x=55, before the band, but the semicircle reaches
    // x=65 and crosses it. Endpoint/midpoint sampling is not a classification.
    let crossing = frame.seg_to_paper(&Seg2::Arc {
        center: Vec2::new(55.0, 10.0),
        radius: 10.0,
        start: -std::f64::consts::FRAC_PI_2,
        sweep: std::f64::consts::PI,
    });
    assert!(arc(&frame, &map, &crossing).is_err());
    let tangent = circle(55.0);
    assert!(arc(&frame, &map, &tangent).is_err());
}

#[test]
fn oblique_arc_support_uses_analytic_extrema_in_the_cut_frame() {
    let frame = ViewFrame::new(NamedView::Front.basis(), Scale::new(1.0, 2.0).unwrap(), Vec2::new(100.0, 10.0), Vec2::new(10.0, 20.0)).unwrap();
    let map =
        BreakMap::new(-std::f64::consts::FRAC_PI_4, Vec2::new(1.0, 0.0), frame.scale(), &[Band { start: 30.0, end: 70.0, gap_mm: 5.0 }]).unwrap();
    let normal = map.normal();
    for coordinate in [26.0, 74.0] {
        let center = normal * coordinate + normal.perp() * 10.0;
        let source = frame.seg_to_paper(&Seg2::Arc { center, radius: 3.0, start: 0.0, sweep: -std::f64::consts::TAU });
        let moved = arc(&frame, &map, &source).unwrap().unwrap();
        let Seg2::Arc { center, radius, start, sweep } = moved else { panic!("{moved:?}") };
        let Seg2::Arc { center: original, radius: before, start: angle, sweep: turn } = source else { panic!("{source:?}") };
        near(center, paper_point(&frame, &map, original).unwrap().unwrap());
        assert_eq!((radius, start, sweep), (before, angle, turn));
    }
    // A circular hole with normal support [23,29] is retained even though its
    // axis-aligned box projects past 30 under this 45-degree cut.
    let center = normal * 26.0 + normal.perp() * 10.0;
    let box_high = center.dot(normal) + 3.0 * (normal.x.abs() + normal.y.abs());
    assert!(box_high > 30.0);
    let removed = frame.seg_to_paper(&Seg2::Arc { center: normal * 50.0, radius: 3.0, start: 0.0, sweep: std::f64::consts::TAU });
    assert!(arc(&frame, &map, &removed).unwrap().is_none());
}

#[test]
fn unproved_or_invalid_curves_never_enter_a_break_map() {
    let (frame, map) = (frame(), map());
    let line = Seg2::Line { a: Vec2::ZERO, b: Vec2::new(1.0, 0.0) };
    assert!(arc(&frame, &map, &line).is_err());
    for (center, radius, start, sweep) in [
        (Vec2::new(f64::NAN, 0.0), 2.0, 0.0, 1.0),
        (Vec2::ZERO, -2.0, 0.0, 1.0),
        (Vec2::ZERO, 2.0, f64::INFINITY, 1.0),
        (Vec2::ZERO, 2.0, 0.0, f64::NAN),
    ] {
        assert!(arc(&frame, &map, &Seg2::Arc { center, radius, start, sweep }).is_err());
    }
}

/// The rectangle occupies x=0..200, y=0..20. A cut at x=0 or x=200 leaves just
/// its exterior vertical edge on that side, with zero retained width and area.
#[test]
fn exterior_edges_do_not_count_as_retained_sides_of_a_break() {
    let frame = frame();
    let corners = [Vec2::ZERO, Vec2::new(200.0, 0.0), Vec2::new(200.0, 20.0), Vec2::new(0.0, 20.0)];
    for (start, end) in [(0.0, 100.0), (100.0, 200.0)] {
        let map = BreakMap::new(-std::f64::consts::FRAC_PI_2, Vec2::X, frame.scale(), &[Band { start, end, gap_mm: 5.0 }]).unwrap();
        let mut parts = Vec::new();
        for (&a, &b) in corners.iter().zip(corners.iter().cycle().skip(1)) {
            parts.extend(line(&frame, &map, frame.paper_map().apply(a), frame.paper_map().apply(b)).unwrap());
        }
        // Open-interval clipping does retain the exterior edge. Its two endpoints
        // must not be mistaken for two transverse profile crossings.
        assert!(parts.iter().any(|[a, b]| (a.x - b.x).abs() < 1e-8 && (a.y - b.y).abs() > 19.0));
        let why = end_markers(&frame, &map, &parts).unwrap_err();
        assert!(why.to_string().contains("each break line must cross"), "{start}..{end}: {why}");
    }
}

/// Two internal cuts leave three pieces with widths 30, 60 and 30 mm. Every
/// boundary has genuine material beside it, and holes at both ends stay exact.
#[test]
fn several_breaks_keep_each_positive_width_piece_and_opposite_end_holes() {
    let frame = frame();
    let map = BreakMap::new(
        -std::f64::consts::FRAC_PI_2,
        Vec2::X,
        frame.scale(),
        &[Band { start: 30.0, end: 70.0, gap_mm: 5.0 }, Band { start: 130.0, end: 170.0, gap_mm: 5.0 }],
    )
    .unwrap();
    let corners = [Vec2::ZERO, Vec2::new(200.0, 0.0), Vec2::new(200.0, 20.0), Vec2::new(0.0, 20.0)];
    let mut parts = Vec::new();
    for (&a, &b) in corners.iter().zip(corners.iter().cycle().skip(1)) {
        parts.extend(line(&frame, &map, frame.paper_map().apply(a), frame.paper_map().apply(b)).unwrap());
    }
    let markers = end_markers(&frame, &map, &parts).unwrap();
    assert_eq!(markers.len(), 4);
    for (marker, x) in markers.iter().zip([-60.0, -55.0, 5.0, 10.0]) {
        near(marker[0], Vec2::new(x, 10.0));
        near(marker[1], Vec2::new(x, 30.0));
    }
    for x in [15.0, 185.0] {
        let hole = frame.seg_to_paper(&Seg2::Arc { center: Vec2::new(x, 10.0), radius: 3.0, start: 0.0, sweep: std::f64::consts::TAU });
        let retained = arc(&frame, &map, &hole).unwrap().unwrap();
        let Seg2::Arc { center, radius, .. } = retained else { panic!("expected a retained circle") };
        near(center, paper_point(&frame, &map, frame.paper_map().apply(Vec2::new(x, 10.0))).unwrap().unwrap());
        assert_eq!(radius, 3.0);
    }
}
