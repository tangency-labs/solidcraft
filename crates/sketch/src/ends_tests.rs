//! Open and untied ends of profile curves.

use cad_geom::det::DetMath;
use cad_values::Vec2;
use solidcraft_geom::prelude::*;

use crate::{ConstraintKind, CurveKind, EndTouch, Sketch, find_profiles, loose_ends};

fn v(x: f64, y: f64) -> Vec2 {
    Vec2::new(x, y)
}

/// A closed polyline whose corners are each one shared point.
fn shared_square(sk: &mut Sketch) -> Vec<usize> {
    let pts: Vec<usize> = [v(0.0, 0.0), v(10.0, 0.0), v(10.0, 10.0), v(0.0, 10.0)].iter().map(|p| sk.add_point(*p, None).unwrap()).collect();
    (0..4).map(|i| sk.add_line_pts(pts[i], pts[(i + 1) % 4], None).unwrap()).collect()
}

/// A square drawn as four separate lines: every corner is two points at one place.
fn loose_square(sk: &mut Sketch) -> Vec<usize> {
    let c = [v(0.0, 0.0), v(10.0, 0.0), v(10.0, 10.0), v(0.0, 10.0)];
    (0..4).map(|i| sk.add_line(c[i], c[(i + 1) % 4], None, None, None).unwrap()).collect()
}

/// A slot of two lines and two half circles is one tangent chain from any of its curves, whether its
/// ends share points or only lie together; a square's corners end it, a construction line never
/// carries it on, and it stops where two curves both do.
#[test]
fn a_tangent_chain_follows_smooth_joints_only() {
    let tolerance = 2f64.to_radians();
    let mut sk = Sketch::new();
    let top = sk.add_line(v(0.0, 5.0), v(20.0, 5.0), None, None, None).unwrap();
    let right = sk.add_arc(v(20.0, 0.0), v(20.0, -5.0), v(20.0, 5.0), [None; 3], None).unwrap();
    let bottom = sk.add_line(v(0.0, -5.0), v(20.0, -5.0), None, None, None).unwrap();
    let left = sk.add_arc(v(0.0, 0.0), v(0.0, 5.0), v(0.0, -5.0), [None; 3], None).unwrap();
    for start in [top, right, bottom, left] {
        let mut chain = sk.tangent_chain(start, tolerance);
        assert_eq!(chain.first(), Some(&start));
        chain.sort_unstable();
        assert_eq!(chain, [top, right, bottom, left]);
    }
    let mut square = Sketch::new();
    let sides = shared_square(&mut square);
    assert_eq!(square.tangent_chain(sides[0], tolerance), [sides[0]], "corners end it");
    let on = square.add_line(v(10.0, 0.0), v(30.0, 0.0), None, None, None).unwrap();
    assert_eq!(square.tangent_chain(sides[0], tolerance), [sides[0], on]);
    let again = square.add_line(v(10.0, 0.0), v(25.0, 0.0), None, None, None).unwrap();
    assert_eq!(square.tangent_chain(sides[0], tolerance), [sides[0]], "two curves carry it on");
    square.curves[again].construction = true;
    assert_eq!(square.tangent_chain(sides[0], tolerance), [sides[0], on]);
    assert_eq!(square.tangent_chain(99, tolerance), [99], "an unknown curve alone");
}

#[test]
fn shared_corners_are_tied() {
    let mut sk = Sketch::new();
    shared_square(&mut sk);
    assert!(loose_ends(&sk).is_empty(), "{:?}", loose_ends(&sk));
}

#[test]
fn corners_together_by_position_only_are_untied() {
    let mut sk = Sketch::new();
    loose_square(&mut sk);
    // The square closes (profiles are read from positions)...
    assert_eq!(find_profiles(&sk).len(), 1);
    // ...but nothing keeps it closed: four corners, each reported once.
    let r = loose_ends(&sk);
    assert!(r.open.is_empty(), "{r:?}");
    assert_eq!(r.untied.len(), 4, "{r:?}");
    assert!(r.untied.iter().all(|u| matches!(u.touches, EndTouch::Point(_))), "{r:?}");
}

#[test]
fn coincident_constraints_tie_corners() {
    let mut sk = Sketch::new();
    let lines = loose_square(&mut sk);
    for i in 0..4 {
        let end = sk.curves[lines[i]].kind.ends().unwrap().1;
        let start = sk.curves[lines[(i + 1) % 4]].kind.ends().unwrap().0;
        sk.add_constraint(ConstraintKind::Coincident { p: end, q: start }, None).unwrap();
    }
    assert!(loose_ends(&sk).is_empty(), "{:?}", loose_ends(&sk));
}

#[test]
fn a_gap_is_two_open_ends() {
    let mut sk = Sketch::new();
    let a = sk.add_point(v(0.0, 0.0), None).unwrap();
    let b = sk.add_point(v(10.0, 0.0), None).unwrap();
    let c = sk.add_point(v(10.0, 10.0), None).unwrap();
    sk.add_line_pts(a, b, None).unwrap();
    sk.add_line_pts(b, c, None).unwrap();
    // The closing line stops 0.01 mm short of the start.
    let d = sk.add_point(v(0.0, 0.01), None).unwrap();
    sk.add_line_pts(c, d, None).unwrap();
    assert!(find_profiles(&sk).is_empty());
    let r = loose_ends(&sk);
    assert_eq!(r.open, vec![a, d], "{r:?}");
    assert!(r.untied.is_empty(), "{r:?}");
}

#[test]
fn an_end_on_another_curve_is_untied_until_held() {
    let mut sk = Sketch::new();
    shared_square(&mut sk);
    // A divider from the bottom side's middle to the top side's middle, by position only.
    let l = sk.add_line(v(5.0, 0.0), v(5.0, 10.0), None, None, None).unwrap();
    assert_eq!(find_profiles(&sk).len(), 2);
    let r = loose_ends(&sk);
    assert_eq!(r.untied.len(), 2, "{r:?}");
    assert!(r.untied.iter().all(|u| u.curve == l && matches!(u.touches, EndTouch::Curve(_))), "{r:?}");
    // Held on the sides, they are tied.
    for u in r.untied {
        if let EndTouch::Curve(c) = u.touches {
            sk.add_constraint(ConstraintKind::PointOnCurve { p: u.point, c }, None).unwrap();
        }
    }
    assert!(loose_ends(&sk).is_empty(), "{:?}", loose_ends(&sk));
}

/// T-2362: a line's end held on an arc and the arc's end held on the line, each just past the
/// other curve's end. Both constraints hold (the solver keeps a point on the whole circle and
/// the whole line), yet 0.004 mm stays open and no profile closes. Both ends are open, so the
/// sketch marks the gap instead of showing nothing.
/// A half disc of radius `r`: an arc over the top, a U of three lines under it. The arc's left end
/// sits `h` mm above the horizontal, the left line's top end `h` mm below it, each held on the
/// other curve, which meets it tangentially there. Returns the arc's and the line's end.
fn half_disc_held_past(sk: &mut Sketch, r: f64, h: f64) -> (usize, usize) {
    let left = -(r * r - h * h).sqrt();
    let right_top = sk.add_point(v(r, 0.0), None).unwrap();
    let arc = sk.add_arc(v(0.0, 0.0), v(r, 0.0), v(left, h), [None, Some(right_top), None], None).unwrap();
    let arc_end = sk.curves[arc].kind.ends().unwrap().1;
    let corners: Vec<usize> = [v(left, -h), v(left, -r), v(r, -r)].iter().map(|p| sk.add_point(*p, None).unwrap()).collect();
    let left_line = sk.add_line_pts(corners[1], corners[0], None).unwrap();
    sk.add_line_pts(corners[1], corners[2], None).unwrap();
    sk.add_line_pts(corners[2], right_top, None).unwrap();
    let line_end = corners[0];
    sk.add_constraint(ConstraintKind::PointOnCurve { p: line_end, c: arc }, None).unwrap();
    sk.add_constraint(ConstraintKind::PointOnCurve { p: arc_end, c: left_line }, None).unwrap();
    (arc_end, line_end)
}

#[test]
fn ends_held_only_past_each_others_ends_are_open() {
    let mut sk = Sketch::new();
    let r = 10.0;
    let left = -(r * r - 0.002_f64.det_powi(2)).sqrt();
    let (arc_end, line_end) = half_disc_held_past(&mut sk, r, 0.002);
    // Each constraint holds: on the arc's circle, on the line's line.
    let at = |p: usize| sk.point(p).unwrap();
    assert!((at(line_end).dist(v(0.0, 0.0)) - r).abs() < 1e-9);
    assert!((at(arc_end).x - left).abs() < 1e-9);
    assert!(find_profiles(&sk).is_empty(), "the gap keeps the half disc open");
    let report = loose_ends(&sk);
    assert_eq!(report.open, vec![arc_end.min(line_end), arc_end.max(line_end)], "{report:?}");
    assert!(report.untied.is_empty(), "{report:?}");
}

/// The same ends 0.000035 mm apart, as dragging them together leaves them in the ticket's
/// design: profile finding joins a line's and an arc's ends that each lie on the other curve that
/// close (#14256), so the half disc closes and neither end is loose.
#[test]
fn ends_held_just_past_each_other_where_the_profile_closes_are_tied() {
    let mut sk = Sketch::new();
    half_disc_held_past(&mut sk, 10.0, 0.0000175);
    assert_eq!(find_profiles(&sk).len(), 1, "the half disc closes");
    assert!(loose_ends(&sk).is_empty(), "{:?}", loose_ends(&sk));
}

/// As above, with the arc's end held on the line through a point coincident with it: the hold
/// reaches the arc's end through the coincidence, so the closed half disc still has no loose end.
#[test]
fn an_end_held_through_a_coincident_point_just_past_the_other_end_is_tied() {
    let mut sk = Sketch::new();
    let r: f64 = 10.0;
    let h: f64 = 0.0000175;
    let left = -(r * r - h * h).sqrt();
    let right_top = sk.add_point(v(r, 0.0), None).unwrap();
    let arc = sk.add_arc(v(0.0, 0.0), v(r, 0.0), v(left, h), [None, Some(right_top), None], None).unwrap();
    let arc_end = sk.curves[arc].kind.ends().unwrap().1;
    let corners: Vec<usize> = [v(left, -h), v(left, -r), v(r, -r)].iter().map(|p| sk.add_point(*p, None).unwrap()).collect();
    let left_line = sk.add_line_pts(corners[1], corners[0], None).unwrap();
    sk.add_line_pts(corners[1], corners[2], None).unwrap();
    sk.add_line_pts(corners[2], right_top, None).unwrap();
    sk.add_constraint(ConstraintKind::PointOnCurve { p: corners[0], c: arc }, None).unwrap();
    let stand_in = sk.add_point(v(left, h), None).unwrap();
    sk.add_constraint(ConstraintKind::Coincident { p: stand_in, q: arc_end }, None).unwrap();
    sk.add_constraint(ConstraintKind::PointOnCurve { p: stand_in, c: left_line }, None).unwrap();
    assert_eq!(find_profiles(&sk).len(), 1, "the half disc closes");
    assert!(loose_ends(&sk).is_empty(), "{:?}", loose_ends(&sk));
}

/// Two lines along one side of a square, their ends 0.000035 mm apart and each held on the other
/// line just past its end: profile finding joins ends that close at any angle, so the square
/// closes and neither end is loose.
#[test]
fn collinear_ends_held_just_past_each_other_where_the_profile_closes_are_tied() {
    let mut sk = Sketch::new();
    let h = 0.0000175;
    let p: Vec<usize> = [v(0.0, 0.0), v(5.0 - h, 0.0), v(5.0 + h, 0.0), v(10.0, 0.0), v(10.0, 10.0), v(0.0, 10.0)]
        .iter()
        .map(|q| sk.add_point(*q, None).unwrap())
        .collect();
    let first = sk.add_line_pts(p[0], p[1], None).unwrap();
    let second = sk.add_line_pts(p[2], p[3], None).unwrap();
    for (a, b) in [(3, 4), (4, 5), (5, 0)] {
        sk.add_line_pts(p[a], p[b], None).unwrap();
    }
    sk.add_constraint(ConstraintKind::PointOnCurve { p: p[1], c: second }, None).unwrap();
    sk.add_constraint(ConstraintKind::PointOnCurve { p: p[2], c: first }, None).unwrap();
    assert_eq!(find_profiles(&sk).len(), 1, "the square closes");
    assert!(loose_ends(&sk).is_empty(), "{:?}", loose_ends(&sk));
}

/// The same two lines with a third line's end as near to one of them as the other is: profile
/// finding joins an end only to its unique nearest end, so it joins none of the three and the
/// square stays open. The two held ends are open too, as profile finding leaves them.
#[test]
fn ends_held_just_past_each_other_with_a_third_end_as_near_are_open() {
    let mut sk = Sketch::new();
    let h = 0.0000175;
    let p: Vec<usize> = [v(0.0, 0.0), v(5.0 - h, 0.0), v(5.0 + h, 0.0), v(10.0, 0.0), v(10.0, 10.0), v(0.0, 10.0)]
        .iter()
        .map(|q| sk.add_point(*q, None).unwrap())
        .collect();
    let first = sk.add_line_pts(p[0], p[1], None).unwrap();
    let second = sk.add_line_pts(p[2], p[3], None).unwrap();
    for (a, b) in [(3, 4), (4, 5), (5, 0)] {
        sk.add_line_pts(p[a], p[b], None).unwrap();
    }
    sk.add_constraint(ConstraintKind::PointOnCurve { p: p[1], c: second }, None).unwrap();
    sk.add_constraint(ConstraintKind::PointOnCurve { p: p[2], c: first }, None).unwrap();
    // A third end straight above the first line's end, as far from it as the second line's end.
    sk.add_line(v(5.0 - h, 2.0 * h), v(5.0 - h, 3.0), None, None, None).unwrap();
    assert!(find_profiles(&sk).is_empty(), "no end at the gap is joined");
    let report = loose_ends(&sk);
    assert!(report.open.contains(&p[1]) && report.open.contains(&p[2]), "{report:?}");
}

/// `n` squares in a row, each with its bottom side two lines whose ends are held on each other
/// just past their ends (the case that reads profile finding's corners); returns the best time of
/// three `loose_ends` reports.
fn time_loose_ends(n: usize) -> std::time::Duration {
    let mut sk = Sketch::new();
    let h = 0.0000175;
    for i in 0..n {
        let x = 20.0 * i as f64;
        let p: Vec<usize> = [v(x, 0.0), v(x + 5.0 - h, 0.0), v(x + 5.0 + h, 0.0), v(x + 10.0, 0.0), v(x + 10.0, 10.0), v(x, 10.0)]
            .iter()
            .map(|q| sk.add_point(*q, None).unwrap())
            .collect();
        let first = sk.add_line_pts(p[0], p[1], None).unwrap();
        let second = sk.add_line_pts(p[2], p[3], None).unwrap();
        for (a, b) in [(3, 4), (4, 5), (5, 0)] {
            sk.add_line_pts(p[a], p[b], None).unwrap();
        }
        sk.add_constraint(ConstraintKind::PointOnCurve { p: p[1], c: second }, None).unwrap();
        sk.add_constraint(ConstraintKind::PointOnCurve { p: p[2], c: first }, None).unwrap();
    }
    (0..3)
        .map(|_| {
            let t = solidcraft_testkit::CpuClock::start();
            let report = loose_ends(&sk);
            let took = t.elapsed();
            assert!(report.is_empty(), "{report:?}");
            took
        })
        .min()
        .unwrap_or_default()
}

/// Loose ends cost about the same per curve at any size, also where ends are held past each other:
/// eight times the curves take well under 32 times as long. The times here are CPU time: on a
/// machine busy with other tests, the larger report's wall-clock time was stretched past the bound
/// in 25 runs of 64 (60 ms against 7 ms idle), with the work unchanged.
#[test]
fn loose_ends_take_linear_time() {
    let small = time_loose_ends(250).max(std::time::Duration::from_millis(1));
    let large = time_loose_ends(2000);
    eprintln!("loose ends: 250 in {small:?}, 2000 in {large:?}");
    assert!(large < small * 32, "250 in {small:?}, 2000 in {large:?}");
}

/// A fan of `n` lines from one shared point to a row of points joined by lines, and one square
/// with two ends held just past each other, so that the report reads profile finding's corners.
/// No end is free, so the time is the held check's; returns the best time of three reports.
fn time_shared_point(n: usize) -> std::time::Duration {
    let mut sk = Sketch::new();
    let h = 0.0000175;
    let p: Vec<usize> = [v(0.0, 0.0), v(5.0 - h, 0.0), v(5.0 + h, 0.0), v(10.0, 0.0), v(10.0, 10.0), v(0.0, 10.0)]
        .iter()
        .map(|q| sk.add_point(*q, None).unwrap())
        .collect();
    let first = sk.add_line_pts(p[0], p[1], None).unwrap();
    let second = sk.add_line_pts(p[2], p[3], None).unwrap();
    for (a, b) in [(3, 4), (4, 5), (5, 0)] {
        sk.add_line_pts(p[a], p[b], None).unwrap();
    }
    sk.add_constraint(ConstraintKind::PointOnCurve { p: p[1], c: second }, None).unwrap();
    sk.add_constraint(ConstraintKind::PointOnCurve { p: p[2], c: first }, None).unwrap();
    let hub = sk.add_point(v(100.0, 100.0), None).unwrap();
    let rim: Vec<usize> = (0..n).map(|i| sk.add_point(v(50.0 + 100.0 * i as f64 / n as f64, 150.0), None).unwrap()).collect();
    for i in 0..n {
        sk.add_line_pts(hub, rim[i], None).unwrap();
        if i + 1 < n {
            sk.add_line_pts(rim[i], rim[i + 1], None).unwrap();
        }
    }
    (0..3)
        .map(|_| {
            let t = solidcraft_testkit::CpuClock::start();
            let report = loose_ends(&sk);
            let took = t.elapsed();
            assert!(report.is_empty(), "{report:?}");
            took
        })
        .min()
        .unwrap_or_default()
}

/// Where thousands of curves share one point (up to the sketch's curve limit), reading profile
/// finding's corners still takes linear time: each end skips the point's own ends at once.
#[test]
fn loose_ends_stay_linear_where_many_curves_share_a_point() {
    let small = time_shared_point(1_000).max(std::time::Duration::from_millis(1));
    let large = time_shared_point(8_000);
    eprintln!("shared point: 1000 in {small:?}, 8000 in {large:?}");
    // Eight times the lines, well under twice eight times as long; scanning the near point's own
    // ends for each of them took about 32 times as long.
    assert!(large < small * 16, "2000 in {small:?}, 16000 in {large:?}");
}

/// `n` lines all between the same two points, one 0.002 mm from the gap of a square whose two
/// ends are held just past each other, the other 5 mm away: profile finding's corners are worked
/// out around the gap, with the `n` ends at the near point in reach and nothing else near them. Returns the best time of three reports.
fn time_repeated_ends(n: usize) -> std::time::Duration {
    let mut sk = Sketch::new();
    let h = 0.0000175;
    let p: Vec<usize> = [v(0.0, 0.0), v(5.0 - h, 0.0), v(5.0 + h, 0.0), v(10.0, 0.0), v(10.0, 10.0), v(0.0, 10.0)]
        .iter()
        .map(|q| sk.add_point(*q, None).unwrap())
        .collect();
    let first = sk.add_line_pts(p[0], p[1], None).unwrap();
    let second = sk.add_line_pts(p[2], p[3], None).unwrap();
    for (a, b) in [(3, 4), (4, 5), (5, 0)] {
        sk.add_line_pts(p[a], p[b], None).unwrap();
    }
    sk.add_constraint(ConstraintKind::PointOnCurve { p: p[1], c: second }, None).unwrap();
    sk.add_constraint(ConstraintKind::PointOnCurve { p: p[2], c: first }, None).unwrap();
    let a = sk.add_point(v(5.0, 0.002), None).unwrap();
    let b = sk.add_point(v(5.0, 5.0), None).unwrap();
    for _ in 0..n {
        sk.add_line_pts(a, b, None).unwrap();
    }
    (0..3)
        .map(|_| {
            let t = solidcraft_testkit::CpuClock::start();
            let report = loose_ends(&sk);
            let took = t.elapsed();
            // With this many ends this close, profile finding runs out of its budget for end joins
            // and joins none, so the gap may be reported open, as the profile stays open.
            assert!(report.untied.is_empty() && report.open.iter().all(|e| [p[1], p[2]].contains(e)), "{report:?}");
            took
        })
        .min()
        .unwrap_or_default()
}

/// Many lines between the same two points near a held end cost profile finding's end joins a
/// bounded amount: each end skips its own point's other ends at once, and every other end it
/// looks at counts towards the joins' budget.
#[test]
fn loose_ends_stay_linear_where_many_lines_repeat_their_ends() {
    let small = time_repeated_ends(2_000).max(std::time::Duration::from_millis(1));
    let large = time_repeated_ends(16_000);
    eprintln!("repeated ends: 2000 in {small:?}, 16000 in {large:?}");
    // Eight times the lines, well under twice eight times as long; scanning the near point's own
    // ends for each of them took about 32 times as long.
    assert!(large < small * 16, "2000 in {small:?}, 16000 in {large:?}");
}

/// A line's end held on a spline between two of the samples its drawing joins stays tied: the
/// check reads the spline's exact pieces, as profile finding does, not the sampled chords, which
/// pass the point by far more than the tolerance where the spline bends.
#[test]
fn an_end_held_on_a_spline_between_its_samples_stays_tied() {
    let mut sk = Sketch::new();
    let pts = [v(0.0, 0.0), v(10.0, 20.0), v(20.0, -20.0), v(30.0, 0.0)].map(|q| sk.add_point(q, None).unwrap()).to_vec();
    let spline = sk.add_curve(CurveKind::Spline { pts, control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap();
    let piece = sk.exact_pieces(spline)[0];
    // Halfway between two of the 24 samples a cubic piece is drawn with.
    let on = piece.point_at(8.5 / 24.0);
    assert!(sk.segs(spline).iter().all(|chord| chord.distance_to(on) > 1e-3), "the chords pass the point by far");
    let l = sk.add_line(on + v(0.0, -10.0), on, None, None, None).unwrap();
    let end = sk.curves[l].kind.ends().unwrap().1;
    sk.add_constraint(ConstraintKind::PointOnCurve { p: end, c: spline }, None).unwrap();
    let report = loose_ends(&sk);
    assert!(!report.open.contains(&end) && report.untied.iter().all(|u| u.point != end), "{report:?}");
}

/// A point held on a curve where that curve is drawn stays tied, at its middle and at an end.
#[test]
fn an_end_held_on_the_drawn_curve_stays_tied() {
    let mut sk = Sketch::new();
    shared_square(&mut sk);
    // A divider held on the bottom side and on the top side's end corner.
    let l = sk.add_line(v(5.0, 0.0), v(0.0, 10.0), None, None, None).unwrap();
    let (a, b) = sk.curves[l].kind.ends().unwrap();
    sk.add_constraint(ConstraintKind::PointOnCurve { p: a, c: 0 }, None).unwrap();
    sk.add_constraint(ConstraintKind::PointOnCurve { p: b, c: 2 }, None).unwrap();
    assert!(loose_ends(&sk).is_empty(), "{:?}", loose_ends(&sk));
}

#[test]
fn construction_lines_and_circles_have_no_loose_ends() {
    let mut sk = Sketch::new();
    let l = sk.add_line(v(0.0, 0.0), v(10.0, 0.0), None, None, None).unwrap();
    sk.curves[l].construction = true;
    sk.add_circle(v(20.0, 0.0), 3.0, None, None).unwrap();
    assert!(loose_ends(&sk).is_empty(), "{:?}", loose_ends(&sk));
}

#[test]
fn a_lone_line_has_two_open_ends() {
    let mut sk = Sketch::new();
    let l = sk.add_line(v(0.0, 0.0), v(10.0, 0.0), None, None, None).unwrap();
    let (a, b) = sk.curves[l].kind.ends().unwrap();
    assert_eq!(loose_ends(&sk).open, vec![a.min(b), a.max(b)]);
}

#[test]
fn three_ends_meeting_by_position_are_one_place_tied_at_once() {
    let mut sk = Sketch::new();
    for to in [v(0.0, 0.0), v(20.0, 0.0), v(10.0, 10.0)] {
        sk.add_line(to, v(10.0, 0.0), None, None, None).unwrap();
    }
    let r = loose_ends(&sk);
    // Two of the three need tying, both to the third.
    assert_eq!(r.untied.len(), 2, "{r:?}");
    let anchor = match r.untied[0].touches {
        EndTouch::Point(q) => q,
        EndTouch::Curve(_) => usize::MAX,
    };
    assert!(r.untied.iter().all(|u| u.touches == EndTouch::Point(anchor) && u.point != anchor), "{r:?}");
    for u in &r.untied {
        sk.add_constraint(ConstraintKind::Coincident { p: u.point, q: anchor }, None).unwrap();
    }
    assert!(loose_ends(&sk).untied.is_empty(), "{:?}", loose_ends(&sk));
}

/// A suppressed Coincident, PointOnCurve or Midpoint is as if deleted (#26053): it ties no
/// corner and holds no end, so the end it held shows as loose. One suppressed Coincident of the
/// four in a square drawn as separate lines leaves its one corner untied; one suppressed hold of
/// a divider's two ends on the square's sides leaves that one end untied.
#[test]
fn a_suppressed_tie_or_hold_leaves_its_end_loose() {
    let mut sk = Sketch::new();
    let lines = loose_square(&mut sk);
    for i in 0..4 {
        let end = sk.curves[lines[i]].kind.ends().unwrap().1;
        let start = sk.curves[lines[(i + 1) % 4]].kind.ends().unwrap().0;
        sk.add_constraint(ConstraintKind::Coincident { p: end, q: start }, None).unwrap();
    }
    assert!(loose_ends(&sk).is_empty());
    sk.constraints[0].suppressed = true;
    let r = loose_ends(&sk);
    assert!(r.open.is_empty(), "{r:?}");
    assert_eq!(r.untied.len(), 1, "{r:?}");

    for midpoint in [false, true] {
        let mut sk = Sketch::new();
        let sides = shared_square(&mut sk);
        let l = sk.add_line(v(5.0, 0.0), v(5.0, 10.0), None, None, None).unwrap();
        let (bottom_end, top_end) = sk.curves[l].kind.ends().unwrap();
        let (bottom, top) = (sides[0], sides[2]);
        let held =
            if midpoint { ConstraintKind::Midpoint { p: bottom_end, l: bottom } } else { ConstraintKind::PointOnCurve { p: bottom_end, c: bottom } };
        sk.add_constraint(held, None).unwrap();
        sk.add_constraint(ConstraintKind::PointOnCurve { p: top_end, c: top }, None).unwrap();
        assert!(loose_ends(&sk).is_empty(), "{:?}", loose_ends(&sk));
        sk.constraints[0].suppressed = true;
        let r = loose_ends(&sk);
        assert_eq!(r.untied.len(), 1, "midpoint {midpoint}: {r:?}");
        assert!(r.untied.iter().all(|u| u.point == bottom_end), "midpoint {midpoint}: {r:?}");
    }
}
