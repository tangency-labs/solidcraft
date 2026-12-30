use super::*;
use solidcraft_math::EPS;

#[test]
fn diameter_twenty_and_paper_overshoot_at_both_scales() {
    let centre = Vec2::new(30.0, 40.0);
    for (radius, half) in [(10.0, 12.0), (5.0, 7.0)] {
        let lines = strokes(centre, radius, 2.0).unwrap();
        assert_eq!(lines[0], Seg2::Line { a: Vec2::new(30.0 - half, 40.0), b: Vec2::new(30.0 + half, 40.0) });
        assert_eq!(lines[1], Seg2::Line { a: Vec2::new(30.0, 40.0 - half), b: Vec2::new(30.0, 40.0 + half) });
        assert_eq!(lines[0].length(), 2.0 * half);
        assert_eq!(lines[1].length(), 2.0 * half);
    }
}

#[test]
fn invalid_sizes_and_coordinates_are_refused() {
    for radius in [0.0, -1.0, f64::NAN, f64::INFINITY, f64::MAX] {
        assert!(strokes(Vec2::ZERO, radius, 2.0).is_err());
    }
    for overshoot in [-1.0, f64::NAN, f64::INFINITY, MAX_SIDE_MM + 1.0] {
        assert!(strokes(Vec2::ZERO, 10.0, overshoot).is_err());
    }
    for centre in [Vec2::new(f64::NAN, 0.0), Vec2::new(0.0, f64::INFINITY), Vec2::new(MAX_COORDINATE_MM, 0.0)] {
        assert!(strokes(centre, 10.0, 2.0).is_err());
    }
    assert!(strokes(Vec2::ZERO, 1.0, 0.0).is_ok());
    assert!(strokes(Vec2::ZERO, EPS / 2.0, 0.0).is_err());
}

#[test]
fn geometry_is_valid_paper_scene_input_and_moves_with_its_centre() {
    use solidcraft_geom::paper::{Group, Item, ObjectKind, Scene};

    let first = strokes(Vec2::new(25.0, 50.0), 5.0, 2.0).unwrap();
    let moved = strokes(Vec2::new(35.0, 70.0), 5.0, 2.0).unwrap();
    for (a, b) in first.iter().zip(moved) {
        assert_eq!(a.start() + Vec2::new(10.0, 20.0), b.start());
        assert_eq!(a.end() + Vec2::new(10.0, 20.0), b.end());
    }
    let items = first.into_iter().map(|line| Item::Stroke { path: vec![line], closed: false, width_mm: 0.18, pattern: None, layer: None }).collect();
    let scene = Scene::new(Vec2::new(100.0, 100.0), vec![Group { object: 1, kind: ObjectKind::CentreMark, items }]);
    assert!(scene.validate().is_ok());
}

#[test]
fn a_centre_line_extends_both_ends_of_projected_points() {
    let line = centre_line(Vec2::new(0.0, 0.0), Vec2::new(3.0, 4.0), 5.0).unwrap();
    assert_eq!(line, Seg2::Line { a: Vec2::new(-3.0, -4.0), b: Vec2::new(6.0, 8.0) });
    assert_eq!(line.length(), 15.0);
    assert!(centre_line(Vec2::ZERO, Vec2::ZERO, 2.0).is_err());
    assert!(centre_line(Vec2::ZERO, Vec2::X, -1.0).is_err());
    assert!(centre_line(Vec2::ZERO, Vec2::new(f64::NAN, 0.0), 0.0).is_err());
    assert!(centre_line(Vec2::ZERO, Vec2::new(MAX_COORDINATE_MM, 0.0), 1.0).is_err());
}

#[test]
fn a_pitch_circle_splits_round_its_first_hole_and_crosses_every_hole() {
    use std::f64::consts::{FRAC_PI_2, PI};
    let centre = Vec2::new(50.0, 40.0);
    // Four 3 mm holes on a 20 mm circle, the first straight up from the centre.
    let holes = [(Vec2::new(50.0, 60.0), 3.0), (Vec2::new(70.0, 40.0), 3.0), (Vec2::new(50.0, 20.0), 3.0), (Vec2::new(30.0, 40.0), 3.0)];
    let (halves, lines) = pitch_circle(centre, 20.0, &holes, 2.0).unwrap();
    let [Seg2::Arc { start: first, sweep: a, .. }, Seg2::Arc { start: second, sweep: b, .. }] = halves else { panic!("two arcs") };
    assert!((first - 0.0).abs() < EPS && (second - PI).abs() < EPS, "a quarter turn either side of the hole at {FRAC_PI_2}");
    assert_eq!((a, b), (PI, PI));
    assert_eq!(lines.len(), 4);
    // Each line runs along its radius, through its hole, 3 + 2 mm past the centre on both sides.
    assert_eq!(lines[0], Seg2::Line { a: Vec2::new(50.0, 55.0), b: Vec2::new(50.0, 65.0) });
    assert_eq!(lines[1], Seg2::Line { a: Vec2::new(65.0, 40.0), b: Vec2::new(75.0, 40.0) });
    assert!(pitch_circle(centre, 20.0, &[], 2.0).is_err(), "no holes");
    assert!(pitch_circle(centre, 20.0, &[(centre, 3.0)], 2.0).is_err(), "a hole on the centre has no radius");
    assert!(pitch_circle(centre, 0.0, &holes, 2.0).is_err());
    assert!(pitch_circle(centre, 20.0, &[(holes[0].0, 0.0)], 2.0).is_err());
    assert!(pitch_circle(centre, 20.0, &[(holes[0].0, 3.0)], -1.0).is_err());
    assert!(pitch_circle(Vec2::new(MAX_COORDINATE_MM, 0.0), 20.0, &holes, 2.0).is_err());
}

#[test]
fn a_pitch_circles_lines_start_at_its_centre_with_their_outer_ends_kept() {
    let centre = Vec2::new(50.0, 40.0);
    let (_, mut lines) = pitch_circle(centre, 20.0, &[(Vec2::new(50.0, 60.0), 3.0), (Vec2::new(70.0, 40.0), 3.0)], 2.0).unwrap();
    start_at(centre, &mut lines);
    assert_eq!(lines, [Seg2::Line { a: centre, b: Vec2::new(50.0, 65.0) }, Seg2::Line { a: centre, b: Vec2::new(75.0, 40.0) }]);
}

#[test]
fn dimension_gaps_merge_and_keep_distances_for_dash_phase() {
    use super::{GapObstacles, gaps};
    let obstacle = GapObstacles {
        lines: vec![(Vec2::new(4.0, -2.0), Vec2::new(4.0, 2.0)), (Vec2::new(5.0, -2.0), Vec2::new(5.0, 2.0))],
        boxes: vec![[Vec2::new(7.0, -1.0), Vec2::new(8.0, -1.0), Vec2::new(8.0, 1.0), Vec2::new(7.0, 1.0)]],
    };
    let pieces = gaps(Vec2::ZERO, Vec2::new(10.0, 0.0), &obstacle, 0.5).unwrap();
    assert_eq!(pieces.len(), 3);
    let expected = [(0.0, 3.5), (5.5, 6.5), (8.5, 10.0)];
    for ((segment, distance), (start, end)) in pieces.iter().zip(expected) {
        assert!((distance - start).abs() < 1e-9);
        assert!(segment.start().dist(Vec2::new(start, 0.0)) < 1e-9);
        assert!(segment.end().dist(Vec2::new(end, 0.0)) < 1e-9);
    }
    assert!(gaps(Vec2::ZERO, Vec2::new(10.0, 0.0), &obstacle, f64::NAN).is_err());
    assert_eq!(gaps(Vec2::ZERO, Vec2::new(10.0, 0.0), &GapObstacles::default(), 0.5).unwrap().len(), 1);
}

#[test]
fn measured_text_box_moves_its_gap_and_removing_it_restores_the_stroke() {
    let box_at = |x: f64| [Vec2::new(x, -1.0), Vec2::new(x + 2.0, -1.0), Vec2::new(x + 2.0, 1.0), Vec2::new(x, 1.0)];
    let mut obstacles = GapObstacles { lines: Vec::new(), boxes: vec![box_at(2.0)] };
    let first = gaps(Vec2::ZERO, Vec2::new(10.0, 0.0), &obstacles, 0.5).unwrap();
    assert_eq!(first.len(), 2);
    assert!((first[0].0.end().x - 1.5).abs() < 1e-9);
    obstacles.boxes[0] = box_at(6.0);
    let moved = gaps(Vec2::ZERO, Vec2::new(10.0, 0.0), &obstacles, 0.5).unwrap();
    assert!((moved[0].0.end().x - 5.5).abs() < 1e-9);
    obstacles.boxes.clear();
    assert_eq!(gaps(Vec2::ZERO, Vec2::new(10.0, 0.0), &obstacles, 0.5).unwrap(), vec![(Seg2::Line { a: Vec2::ZERO, b: Vec2::new(10.0, 0.0) }, 0.0)]);
}

#[test]
fn indexed_gaps_match_the_full_scan_for_a_small_hole_grid() {
    let mut obstacles = GapObstacles::default();
    for x in (0..8).map(|i| 12.0 * f64::from(i)) {
        obstacles.lines.push((Vec2::new(x, 0.0), Vec2::new(x + 4.0, 0.0)));
        obstacles.lines.push((Vec2::new(x + 3.0, -2.0), Vec2::new(x + 3.0, 2.0)));
        // Rotated text passes within the gap margin even when its original bounds do not.
        obstacles.boxes.push([Vec2::new(x + 6.0, 0.5), Vec2::new(x + 8.0, 2.5), Vec2::new(x + 7.0, 3.5), Vec2::new(x + 5.0, 1.5)]);
    }
    // The offset of this acute corner extends beyond four margins.
    obstacles.boxes.push([Vec2::new(43.0, 4.0), Vec2::new(47.0, 4.0), Vec2::new(39.0, 5.0), Vec2::new(35.0, 5.0)]);
    // The margin can reach a stroke from a collinear line past its endpoint.
    obstacles.lines.push((Vec2::new(110.75, 0.0), Vec2::new(112.0, 0.0)));
    let mut cutter = GapCutter::new(&obstacles, 1.0);
    for x in (0..8).map(|i| 12.0 * f64::from(i)) {
        for stroke in strokes(Vec2::new(x + 4.0, 0.0), 3.0, 1.0).unwrap() {
            let (a, b) = (stroke.start(), stroke.end());
            assert_eq!(cutter.cut(a, b), gaps(a, b, &obstacles, 1.0));
        }
    }
    let a = Vec2::new(53.0, 3.25);
    let b = Vec2::new(65.0, 3.25);
    let expected = gaps(a, b, &obstacles, 1.0).unwrap();
    assert_eq!(expected.len(), 1);
    assert!(expected[0].0.start().x > a.x);
    assert_eq!(cutter.cut(a, b).unwrap(), expected);
    let a = Vec2::new(100.0, 0.0);
    let b = Vec2::new(110.0, 0.0);
    let expected = gaps(a, b, &obstacles, 1.0).unwrap();
    assert_eq!(expected.len(), 1);
    assert!((expected[0].0.end().x - 109.75).abs() < EPS);
    assert_eq!(cutter.cut(a, b).unwrap(), expected);
}

#[test]
fn a_malformed_obstacle_is_refused_outside_the_stroke_bounds() {
    let far = Vec2::new(100.0, 100.0);
    let obstacles = GapObstacles { lines: vec![(far, far)], boxes: Vec::new() };
    let mut cutter = GapCutter::new(&obstacles, 1.0);
    assert_eq!(cutter.cut(Vec2::ZERO, Vec2::X), Err(INVALID_GAP));
}

#[test]
fn dense_strokes_keep_both_pieces_within_the_gap_budget() {
    // Distinct dimension strokes all cross x = 2 across the full height of the test.
    let obstacles =
        GapObstacles { lines: (0..9600).map(|i| (Vec2::new(2.0, -10.0 - f64::from(i) * 0.001), Vec2::new(2.0, 10.0))).collect(), boxes: Vec::new() };
    let mut cutter = GapCutter::new(&obstacles, 1.0);
    for i in 0..100 {
        let y = f64::from(i) * 0.05;
        let pieces = cutter.cut(Vec2::new(0.0, y), Vec2::new(10.0, y)).unwrap_or_else(|error| panic!("stroke {i}: {error}"));
        assert_eq!(pieces.len(), 2, "stroke {i}");
        for ((segment, distance), (start, end)) in pieces.iter().zip([(0.0, 1.0), (3.0, 10.0)]) {
            assert!(segment.start().dist(Vec2::new(start, y)) < EPS, "stroke {i}");
            assert!(segment.end().dist(Vec2::new(end, y)) < EPS, "stroke {i}");
            assert!((distance - start).abs() < EPS, "stroke {i}");
        }
    }
}

#[test]
fn the_gap_budget_bounds_dense_queries() {
    let obstacles = GapObstacles { lines: vec![(Vec2::new(2.0, -1.0), Vec2::new(2.0, 1.0)); 100], boxes: Vec::new() };
    let mut cutter = GapCutter::new(&obstacles, 1.0);
    cutter.remaining = 100;
    let a = Vec2::ZERO;
    let b = Vec2::new(10.0, 0.0);
    assert_eq!(cutter.cut(a, b).unwrap().len(), 2);
    assert_eq!(cutter.cut(a, b), Err(GAP_WORK_LIMIT));
    assert_eq!(cutter.cut(a, b), Err(GAP_WORK_LIMIT));
}

/// Each arm of a cross, and each end of a centre line, can run its own overshoot: the cross's first
/// stroke goes from the -x end to the +x end and its second from -y to +y, as the shared one does.
/// A bad overshoot in any slot is refused.
#[test]
fn each_arm_and_line_end_runs_its_own_overshoot() {
    let centre = Vec2::new(30.0, 40.0);
    let [across, up] = strokes_ends(centre, 5.0, [9.0, 1.0, 2.0, 0.0]).unwrap();
    assert_eq!(across, Seg2::Line { a: Vec2::new(23.0, 40.0), b: Vec2::new(44.0, 40.0) });
    assert_eq!(up, Seg2::Line { a: Vec2::new(30.0, 35.0), b: Vec2::new(30.0, 46.0) });
    let line = centre_line_ends(Vec2::ZERO, Vec2::new(3.0, 4.0), [5.0, 10.0]).unwrap();
    assert_eq!(line, Seg2::Line { a: Vec2::new(-3.0, -4.0), b: Vec2::new(9.0, 12.0) });
    for bad in [-1.0, f64::NAN, f64::INFINITY, MAX_SIDE_MM + 1.0] {
        for slot in 0..4 {
            let mut overshoot = [2.0; 4];
            overshoot[slot] = bad;
            assert!(strokes_ends(centre, 5.0, overshoot).is_err(), "arm {slot}: {bad}");
        }
        assert!(centre_line_ends(Vec2::ZERO, Vec2::X, [bad, 2.0]).is_err(), "past a: {bad}");
        assert!(centre_line_ends(Vec2::ZERO, Vec2::X, [2.0, bad]).is_err(), "past b: {bad}");
    }
}

/// A cross in a drawing's centre style (#32487). With no gap it is the plain cross to the bit, whatever
/// the mark size, so a drawing with today's style draws as before. With a gap of 1 and a mark of 2
/// about a circle of radius 5 at (30, 40): the four arms first, +x, +y, -x, -y, each from 2 out (half
/// the mark and the gap) to its own overshoot past the circle, then the small cross, 2 across. With no
/// mark the arms alone, from the gap. A circle too small for the gap keeps the plain cross. A gap or
/// mark that isn't finite, is negative or is longer than a sheet is refused.
#[test]
fn a_styled_cross_has_its_gap_and_mark_size() {
    let centre = Vec2::new(30.0, 40.0);
    for mark in [0.0, 3.0] {
        assert_eq!(
            styled_strokes(centre, 5.0, [9.0, 1.0, 2.0, 0.0], 0.0, mark).unwrap(),
            strokes_ends(centre, 5.0, [9.0, 1.0, 2.0, 0.0]).unwrap().to_vec()
        );
    }
    let near = |s: &Seg2, a: (f64, f64), b: (f64, f64)| s.start().dist(Vec2::new(a.0, a.1)) < EPS && s.end().dist(Vec2::new(b.0, b.1)) < EPS;
    let styled = styled_strokes(centre, 5.0, [2.0, 2.0, 2.0, 4.0], 1.0, 2.0).unwrap();
    assert_eq!(styled.len(), 6, "{styled:?}");
    let want = [
        ((32.0, 40.0), (37.0, 40.0)),
        ((30.0, 42.0), (30.0, 47.0)),
        ((28.0, 40.0), (23.0, 40.0)),
        ((30.0, 38.0), (30.0, 31.0)),
        ((29.0, 40.0), (31.0, 40.0)),
        ((30.0, 39.0), (30.0, 41.0)),
    ];
    for (stroke, (a, b)) in styled.iter().zip(want) {
        assert!(near(stroke, a, b), "{stroke:?} should run {a:?} to {b:?}");
    }
    let arms = styled_strokes(centre, 5.0, [2.0; 4], 1.0, 0.0).unwrap();
    assert_eq!(arms.len(), 4, "{arms:?}");
    assert!(near(&arms[0], (31.0, 40.0), (37.0, 40.0)), "{arms:?}");
    let small = styled_strokes(centre, 1.0, [0.5; 4], 1.0, 2.0).unwrap();
    assert_eq!(small, strokes_ends(centre, 1.0, [0.5; 4]).unwrap().to_vec(), "no arm reaches past the gap");
    for bad in [-1.0, f64::NAN, f64::INFINITY, MAX_SIDE_MM + 1.0] {
        assert!(styled_strokes(centre, 5.0, [2.0; 4], bad, 2.0).is_err(), "gap {bad}");
        assert!(styled_strokes(centre, 5.0, [2.0; 4], 1.0, bad).is_err(), "mark {bad}");
    }
    assert!(styled_strokes(centre, -1.0, [2.0; 4], 1.0, 2.0).is_err(), "the plain cross's own refusals still hold");
}

/// A cross turned to lie along an edge (#32487) keeps its strokes in their order, each turned about
/// the centre: along an edge that falls a half for each one across, the plain cross about (30, 40)
/// with arms 5 long runs from 5 back along the edge to 5 on, then square to it; the gapped cross's
/// +x arm runs out along the edge. An edge with no length on paper leaves the cross as it was, and
/// an arm the turn takes past the scene's limit is refused.
#[test]
fn a_turned_cross_lies_along_its_edge_in_the_same_order() {
    let centre = Vec2::new(30.0, 40.0);
    let u = Vec2::new(2.0, -1.0) * (1.0 / 5f64.sqrt());
    let square = Vec2::new(-u.y, u.x);
    let along = [Vec2::new(0.0, 0.0), Vec2::new(-4.0, 2.0)];
    let near = |s: &Seg2, a: Vec2, b: Vec2| s.start().dist(a) < EPS && s.end().dist(b) < EPS;
    let plain = turned_strokes(centre, 3.0, [2.0; 4], 0.0, 3.0, along).unwrap();
    assert_eq!(plain.len(), 2, "{plain:?}");
    assert!(near(&plain[0], centre - u * 5.0, centre + u * 5.0), "{plain:?}");
    assert!(near(&plain[1], centre - square * 5.0, centre + square * 5.0), "{plain:?}");
    let gapped = turned_strokes(centre, 5.0, [2.0; 4], 1.0, 2.0, along).unwrap();
    assert_eq!(gapped.len(), 6, "{gapped:?}");
    assert!(near(&gapped[0], centre + u * 2.0, centre + u * 7.0), "{gapped:?}");
    let flat = [Vec2::new(3.0, 4.0); 2];
    assert_eq!(turned_strokes(centre, 3.0, [2.0; 4], 0.0, 3.0, flat), styled_strokes(centre, 3.0, [2.0; 4], 0.0, 3.0));
    let (edge, uneven) = (Vec2::new(MAX_COORDINATE_MM - 4.0, 0.0), [0.5, 50.0, 0.5, 50.0]);
    assert!(styled_strokes(edge, 1.0, uneven, 0.0, 3.0).is_ok(), "on the axes its short arms point at the limit");
    assert!(turned_strokes(edge, 1.0, uneven, 0.0, 3.0, [Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.9)]).is_err(), "turned it doesn't");
}
