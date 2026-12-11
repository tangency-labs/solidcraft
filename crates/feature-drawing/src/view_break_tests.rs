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
    assert_eq!(arc(&frame, &map, &circle(40.0)).unwrap(), vec![circle(40.0)]);
    let expected = circle(160.0).mapped(|p| p - Vec2::new(75.0, 0.0), ArcMap::turn(0.0, false));
    assert_eq!(arc(&frame, &map, &circle(160.0)).unwrap(), vec![expected]);
    assert!(arc(&frame, &map, &circle(100.0)).unwrap().is_empty());
    // A circle touching the band from outside (x=50..60) stays whole.
    assert_eq!(arc(&frame, &map, &circle(55.0)).unwrap(), vec![circle(55.0)]);
}

/// #29414: an arc crossing a break line is split exactly where it crosses, and only the pieces
/// outside the band are kept, each with the arc's radius and its side's translation.
#[test]
fn arcs_crossing_a_break_line_are_split_where_they_cross() {
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_6, PI, TAU};
    let (frame, map) = (frame(), map());
    let parts = |arc: &Seg2| -> Vec<(Vec2, f64, f64)> {
        super::arc(&frame, &map, arc)
            .unwrap()
            .into_iter()
            .map(|piece| match piece {
                Seg2::Arc { center, radius, sweep, .. } => (center, radius, sweep),
                other => panic!("{other:?}"),
            })
            .collect()
    };
    let centre = |x| frame.paper_map().apply(Vec2::new(x, 10.0));
    // A circle centred on the band's first line keeps only its half before the band.
    let half = parts(&frame.seg_to_paper(&Seg2::Arc { center: Vec2::new(60.0, 10.0), radius: 5.0, start: 0.0, sweep: TAU }));
    assert_eq!(half.len(), 1, "{half:?}");
    near(half[0].0, centre(60.0));
    assert!((half[0].1 - 5.0).abs() < 1e-12 && (half[0].2.abs() - PI).abs() < 1e-9, "{half:?}");
    // Both ends of this half circle are at x=55, before the band, but it reaches x=65: the
    // 30 degrees at each end before x=60 stay, the middle third of the circle goes.
    let bulge = parts(&frame.seg_to_paper(&Seg2::Arc { center: Vec2::new(55.0, 10.0), radius: 10.0, start: -FRAC_PI_2, sweep: PI }));
    assert_eq!(bulge.len(), 2, "{bulge:?}");
    for (center, radius, sweep) in &bulge {
        near(*center, centre(55.0));
        assert!((radius - 10.0).abs() < 1e-12 && (sweep.abs() - FRAC_PI_6).abs() < 1e-9, "{bulge:?}");
    }
    // A circle across the whole band keeps a piece on each side; the far one moves with its side.
    let across = parts(&frame.seg_to_paper(&Seg2::Arc { center: Vec2::new(100.0, 10.0), radius: 50.0, start: 0.0, sweep: TAU }));
    let near_side: f64 = across.iter().filter(|(c, ..)| (*c - centre(100.0)).length() < 1e-8).map(|(.., sweep)| sweep.abs()).sum();
    let far_side: f64 =
        across.iter().filter(|(c, ..)| (*c - (centre(100.0) - Vec2::new(75.0, 0.0))).length() < 1e-8).map(|(.., sweep)| sweep.abs()).sum();
    // Each line is 40 mm from the centre of the 50 mm circle, so each side keeps 2 acos(0.8).
    let kept = 2.0 * 0.643_501_108_793_284_4;
    assert!((near_side - kept).abs() < 1e-9 && (far_side - kept).abs() < 1e-9, "{across:?}");
    assert_eq!(across.len(), 3, "the near piece, and the far piece split where the circle starts: {across:?}");
}

/// #29414: a stroke keeps its retained runs together, so a dashed or sampled curve is not cut into
/// one stroke per piece, and a closed stroke the breaks leave whole is still closed.
#[test]
fn a_cut_stroke_keeps_each_retained_run_together() {
    let (frame, map) = (frame(), map());
    let at = |x: f64, y: f64| frame.paper_map().apply(Vec2::new(x, y));
    let mut left = MAX_CUT_WORK;
    let mut stroke = |path: &[Seg2], chord: f64| super::stroke(&frame, &map, path, chord, &mut left);
    // A zigzag from x=0 to x=200 in 10 mm steps: one run each side of the band.
    let corner = |i: i32| at(f64::from(i) * 10.0, f64::from(i % 2) * 5.0);
    let path: Vec<Seg2> = (0..20).map(|i| Seg2::Line { a: corner(i), b: corner(i + 1) }).collect();
    let cut = stroke(&path, 0.01).unwrap();
    assert_eq!(cut.runs.len(), 2, "{cut:?}");
    assert_eq!(cut.runs[0].len(), 6);
    assert_eq!(cut.runs[1].len(), 6);
    assert!(!cut.ends_at_start);
    // A whole circle on a retained end is still one closed run.
    let hole = [frame.seg_to_paper(&Seg2::Arc { center: Vec2::new(20.0, 10.0), radius: 3.0, start: 0.0, sweep: std::f64::consts::TAU })];
    let cut = stroke(&hole, 0.01).unwrap();
    assert_eq!(cut.runs.len(), 1);
    assert!(cut.ends_at_start);
    assert!(cut.outline.is_empty(), "a whole circle has no ends to meet a break line: {cut:?}");
    // A cubic across the band is cut as chords: one run each side, ending on the break lines.
    let curve = [Seg2::Cubic { p0: at(0.0, 0.0), p1: at(70.0, 30.0), p2: at(130.0, -30.0), p3: at(200.0, 0.0) }];
    let cut = stroke(&curve, 0.01).unwrap();
    assert_eq!(cut.runs.len(), 2, "{cut:?}");
    let ends: Vec<f64> = cut.runs.iter().flat_map(|run| [run.first().unwrap().start().x, run.last().unwrap().end().x]).collect();
    near(Vec2::new(ends[1], 0.0), Vec2::new(paper_point(&frame, &map, at(60.0, 0.0)).unwrap().unwrap().x, 0.0));
    near(Vec2::new(ends[2], 0.0), Vec2::new(paper_point(&frame, &map, at(140.0, 0.0)).unwrap().unwrap().x, 0.0));
    assert!(stroke(&curve, 0.0).is_err());
    // A closed rectangle cut through its middle: the left half's two pieces, either side of where
    // the rectangle starts (x=20), are one run.
    let square = [at(20.0, 0.0), at(200.0, 0.0), at(200.0, 20.0), at(0.0, 20.0), at(0.0, 0.0), at(20.0, 0.0)];
    let path: Vec<Seg2> = square.windows(2).map(|pair| Seg2::Line { a: pair[0], b: pair[1] }).collect();
    let square = stroke(&path, 0.01).unwrap();
    assert_eq!(square.runs.len(), 2, "{square:?}");
    assert!(!square.ends_at_start);
    // The marks: each line crosses the curve's outline once and a straight edge once.
    let mut outline = cut.outline;
    outline.extend(line(&frame, &map, at(0.0, -40.0), at(200.0, -40.0)).unwrap());
    assert_eq!(end_markers(&frame, &map, &outline).unwrap().len(), 2);
}

/// #30740 review: an arc that only touches a cut line, at its middle, is no third crossing for the
/// break marks; a step or curve sample too short to have a direction is left out, not refused.
#[test]
fn a_touching_arc_and_too_short_steps_do_not_stop_a_break() {
    use std::f64::consts::{FRAC_PI_2, PI};
    let (frame, map) = (frame(), map());
    let at = |x: f64, y: f64| frame.paper_map().apply(Vec2::new(x, y));
    let mut left = MAX_CUT_WORK;
    let mut outline = Vec::new();
    for y in [0.0, 20.0] {
        let edge = [Seg2::Line { a: at(0.0, y), b: at(200.0, y) }];
        outline.extend(stroke(&frame, &map, &edge, 0.01, &mut left).unwrap().outline);
    }
    // Centre x=55, radius 5, the right half: it reaches x=60, the band's first line, at its middle.
    let bump = [frame.seg_to_paper(&Seg2::Arc { center: Vec2::new(55.0, 10.0), radius: 5.0, start: -FRAC_PI_2, sweep: PI })];
    let cut = stroke(&frame, &map, &bump, 0.01, &mut left).unwrap();
    assert_eq!(cut.runs.len(), 1, "{cut:?}");
    outline.extend(cut.outline);
    assert_eq!(end_markers(&frame, &map, &outline).unwrap().len(), 2);
    // The same end drawn as two quarter circles meeting on the line (a slot's round end, its edge
    // split where its circle starts), a straight V whose tip touches it, and one rail edge drawn
    // twice: no third crossing either.
    let quarter = |start: f64| frame.seg_to_paper(&Seg2::Arc { center: Vec2::new(55.0, 10.0), radius: 5.0, start, sweep: FRAC_PI_2 });
    for half in [quarter(-FRAC_PI_2), quarter(0.0)] {
        outline.extend(stroke(&frame, &map, &[half], 0.01, &mut left).unwrap().outline);
    }
    let v = [Seg2::Line { a: at(50.0, 3.0), b: at(60.0, 4.0) }, Seg2::Line { a: at(60.0, 4.0), b: at(50.0, 5.0) }];
    outline.extend(stroke(&frame, &map, &v, 0.01, &mut left).unwrap().outline);
    let twice = [Seg2::Line { a: at(0.0, 20.0), b: at(200.0, 20.0) }];
    outline.extend(stroke(&frame, &map, &twice, 0.01, &mut left).unwrap().outline);
    assert_eq!(end_markers(&frame, &map, &outline).unwrap().len(), 2);
    // A cubic whose first sample is 3.75e-11 mm from its start, and a 5e-10 mm line.
    let o = at(10.0, 10.0);
    let tiny = [
        Seg2::Cubic { p0: o, p1: o + Vec2::new(0.0, 1e-10), p2: o + Vec2::new(-1.0 / 256.0, 0.0), p3: o + Vec2::new(3.0 / 256.0, 0.0) },
        Seg2::Line { a: o + Vec2::new(3.0 / 256.0, 0.0), b: o + Vec2::new(3.0 / 256.0 + 5e-10, 0.0) },
    ];
    let cut = stroke(&frame, &map, &tiny, 0.01, &mut left).unwrap();
    assert!(cut.runs.iter().flatten().all(|seg| seg.start().dist(seg.end()) > 1e-9), "{cut:?}");
    // #30806 review: a too-short step between two long ones, or at the start, keeps the stroke one
    // run, from its own start to its own end, so a dashed line keeps its dashes.
    let xs = [0.0, 1e-9, 10.0, 10.0 + 1.5e-9, 20.0];
    let path: Vec<Seg2> = xs.windows(2).map(|pair| Seg2::Line { a: at(pair[0], 5.0), b: at(pair[1], 5.0) }).collect();
    let cut = stroke(&frame, &map, &path, 0.01, &mut left).unwrap();
    assert_eq!(cut.runs.len(), 1, "{cut:?}");
    assert_eq!(cut.runs[0].len(), 2, "{cut:?}");
    near(cut.runs[0].first().unwrap().start(), at(0.0, 5.0));
    near(cut.runs[0].last().unwrap().end(), at(20.0, 5.0));
}

/// A view's breaks work through a bounded number of segments and pieces, so a hostile view of
/// many long zigzags across many bands is refused before it takes the memory of its pieces.
#[test]
fn cutting_a_view_is_bounded() {
    let frame = frame();
    let bands: Vec<Band> = (0..64).map(|i| Band { start: f64::from(i) * 3.0 + 1.0, end: f64::from(i) * 3.0 + 2.0, gap_mm: 0.5 }).collect();
    let map = BreakMap::new(-std::f64::consts::FRAC_PI_2, Vec2::X, frame.scale(), &bands).unwrap();
    let across = Seg2::Line { a: frame.paper_map().apply(Vec2::ZERO), b: frame.paper_map().apply(Vec2::new(200.0, 0.0)) };
    let mut left = 1_000;
    let mut refused = None;
    for _ in 0..100 {
        if let Err(why) = stroke(&frame, &map, &[across], 0.01, &mut left) {
            refused = Some(why);
            break;
        }
    }
    assert!(refused.is_some_and(|why| why.to_string().contains("too many lines")), "{left}");
}

/// #29414 review: a circle inside the band that touches its line from inside is removed, though
/// the middle of the circle as it is drawn is that touching point; a piece whose start angle grows
/// past the largest a curve takes is drawn with the same angle within one turn.
#[test]
fn touching_circles_and_far_start_angles_cut_like_any_other() {
    use std::f64::consts::TAU;
    let (frame, map) = (frame(), map());
    // Centre x=70, radius 10: from x=60, the band's first line, to x=80, all inside [60,140].
    let inside = Seg2::Arc { center: Vec2::new(70.0, 10.0), radius: 10.0, start: 0.0, sweep: TAU };
    assert!(arc(&frame, &map, &frame.seg_to_paper(&inside)).unwrap().is_empty());
    // Start angle 1e6 (allowed), crossing x=60 (centre x=55, radius 10).
    let far = Seg2::Arc { center: frame.paper_map().apply(Vec2::new(55.0, 10.0)), radius: 10.0, start: 1e6, sweep: TAU };
    let pieces = arc(&frame, &map, &far).unwrap();
    assert!(!pieces.is_empty());
    for piece in pieces {
        let Seg2::Arc { start, .. } = piece else { panic!("{piece:?}") };
        assert!(start.abs() <= 1e6, "{start}");
    }
}

/// #29414 review: a clockwise arc across an oblique cut at 1:2 is split on the cut lines, its kept
/// pieces end on them, and the far one moves as a point there does.
#[test]
fn a_clockwise_arc_across_an_oblique_cut_at_half_scale_ends_on_the_lines() {
    let frame = ViewFrame::new(NamedView::Front.basis(), Scale::new(1.0, 2.0).unwrap(), Vec2::new(100.0, 10.0), Vec2::new(10.0, 20.0)).unwrap();
    let map =
        BreakMap::new(-std::f64::consts::FRAC_PI_4, Vec2::new(1.0, 0.0), frame.scale(), &[Band { start: 30.0, end: 70.0, gap_mm: 5.0 }]).unwrap();
    let normal = map.normal();
    let center = normal * 50.0 + normal.perp() * 10.0;
    let source = frame.seg_to_paper(&Seg2::Arc { center, radius: 30.0, start: 0.0, sweep: -std::f64::consts::TAU });
    let Seg2::Arc { sweep: turn, .. } = source else { panic!("{source:?}") };
    let pieces = arc(&frame, &map, &source).unwrap();
    assert_eq!(pieces.len(), 3, "two pieces beyond the band, split where the circle starts, and one before it: {pieces:?}");
    let gaps = map.paper_gaps();
    let lines = [gaps[0][0], gaps[0][1]];
    let origin = frame.paper_map().apply(Vec2::ZERO);
    let mut on_lines = 0;
    for piece in &pieces {
        let Seg2::Arc { sweep, radius, .. } = *piece else { panic!("{piece:?}") };
        assert!((sweep < 0.0) == (turn < 0.0) && (radius - 15.0).abs() < 1e-12, "{piece:?}");
        for end in [piece.start(), piece.end()] {
            let along = (end - origin).dot(normal);
            if lines.iter().any(|line| (along - line).abs() < 1e-9) {
                on_lines += 1;
            }
        }
    }
    // Each of the two lines crosses the circle twice: four cut ends.
    assert_eq!(on_lines, 4, "{pieces:?}");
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
        let [moved] = arc(&frame, &map, &source).unwrap()[..] else { panic!("expected one retained arc") };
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
    assert!(arc(&frame, &map, &removed).unwrap().is_empty());
}

#[test]
fn invalid_arcs_never_enter_a_break_map() {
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
        let [retained] = arc(&frame, &map, &hole).unwrap()[..] else { panic!("expected a retained circle") };
        let Seg2::Arc { center, radius, .. } = retained else { panic!("expected a retained circle") };
        near(center, paper_point(&frame, &map, frame.paper_map().apply(Vec2::new(x, 10.0))).unwrap().unwrap());
        assert_eq!(radius, 3.0);
    }
}
