//! [`crate::meeting_edges_past`]: the line two surfaces meet along once each runs on past the edges
//! that face the other.

use std::f64::consts::PI;

use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_geom::prelude::*;

use crate::{Body, KernelError, MeetingEdge, TrimKeep, meeting_edges, meeting_edges_past};

/// How far off its exact place a point of a curve may be: the kernel places a crossing within its
/// working tolerance of 1e-5.
const OFF: f64 = 1e-5;

/// The flat sheet at z = 0 with the outline `corners`.
fn floor(corners: &[[f64; 2]]) -> Body {
    let outer = Loop2::polygon(&corners.iter().map(|c| Vec2::new(c[0], c[1])).collect::<Vec<_>>());
    crate::patch_region(&Plane::XY, &Region2 { outer, holes: Vec::new() }).unwrap()
}

/// The flat sheet at z = 0 over x and y from `lo` to `hi`.
fn level(lo: [f64; 2], hi: [f64; 2]) -> Body {
    floor(&[lo, [hi[0], lo[1]], hi, [lo[0], hi[1]]])
}

/// The upright sheet on x = 0 with the outline `corners`, each a (y, z).
fn upright(corners: &[[f64; 2]]) -> Body {
    let outer = Loop2::polygon(&corners.iter().map(|c| Vec2::new(c[0], c[1])).collect::<Vec<_>>());
    crate::patch_region(&Plane::YZ, &Region2 { outer, holes: Vec::new() }).unwrap()
}

/// The upright sheet on x = 0 over y from `y[0]` to `y[1]` and z from `z[0]` to `z[1]`.
fn wall(y: [f64; 2], z: [f64; 2]) -> Body {
    let foot = Seg2::Line { a: Vec2::new(0.0, y[0]), b: Vec2::new(0.0, y[1]) };
    crate::extrude_sheet(&Plane::XY, &[vec![foot]], z[0], z[1]).unwrap()
}

/// The curve of `a` and `b` past their edges, asked with either first: complete, and none of it told
/// apart as an edge the first has.
fn past(what: &str, a: &Body, b: &Body) -> [Vec<MeetingEdge>; 2] {
    [(a, b, "the first first"), (b, a, "the second first")].map(|(x, y, order)| {
        let met = meeting_edges_past(x, None, y, None, 1e-3).unwrap_or_else(|e| panic!("{what}, {order}: {e}"));
        assert!(!met.cut_short, "{what}, {order}: cut short");
        assert!(met.edges.iter().all(|e| !e.on_own_edge), "{what}, {order}");
        met.edges
    })
}

/// The ends of each edge, the one with the lower (x, y, z) first, rounded for no comparison: in order.
fn spans(edges: &[MeetingEdge]) -> Vec<[Vec3; 2]> {
    let order = |p: &Vec3, q: &Vec3| {
        let near = |a: f64, b: f64| if (a - b).abs() < 1e-3 { std::cmp::Ordering::Equal } else { a.total_cmp(&b) };
        near(p.x, q.x).then(near(p.y, q.y)).then(near(p.z, q.z))
    };
    let mut out: Vec<[Vec3; 2]> = edges
        .iter()
        .map(|e| {
            let (p, q) = (*e.points.first().unwrap(), *e.points.last().unwrap());
            if order(&p, &q).is_le() { [p, q] } else { [q, p] }
        })
        .collect();
    out.sort_by(|a, b| order(&a[0], &b[0]).then(order(&a[1], &b[1])));
    out
}

/// `spans`, those that go on from each other as one: a line may come in several edges that meet end to
/// end, with no gap and none of it twice.
fn joined(spans: Vec<[Vec3; 2]>) -> Vec<[Vec3; 2]> {
    let mut out: Vec<[Vec3; 2]> = Vec::new();
    for [p, q] in spans {
        match out.last_mut() {
            Some(last) if last[1].dist(p) < OFF && (last[0].dist(q) - last[0].dist(p) - p.dist(q)).abs() < OFF => last[1] = q,
            _ => out.push([p, q]),
        }
    }
    out
}

/// That `a` and `b` past their edges meet along the straight lines `lines` and nothing else, in either
/// order. Each of `lines` from its lower end, in order.
fn meets_along(what: &str, a: &Body, b: &Body, lines: &[[Vec3; 2]]) {
    for (order, edges) in past(what, a, b).iter().enumerate() {
        let found = joined(spans(edges));
        assert_eq!(found.len(), lines.len(), "{what}, order {order}: {found:?}");
        for (f, l) in found.iter().zip(lines) {
            assert!(f[0].dist(l[0]).max(f[1].dist(l[1])) < OFF, "{what}, order {order}: {f:?}, not {l:?}");
        }
        for (e, l) in edges.iter().flat_map(|e| e.points.iter().map(move |p| (e, p))).map(|(e, p)| (p, spans(std::slice::from_ref(e))[0])) {
            let ([p0, p1], whole) = (l, l[0].dist(l[1]));
            assert!(e.dist(p0) + e.dist(p1) < whole + OFF, "{what}, order {order}: {e:?} is off its line");
        }
    }
}

/// The line x = 0, z = 0 from y = `from` to `to`.
fn along_y(from: f64, to: f64) -> [Vec3; 2] {
    [Vec3::new(0.0, from, 0.0), Vec3::new(0.0, to, 0.0)]
}

/// A floor that ends at x = -5 and a wall on x = 0 that starts at z = 4 meet nowhere; continued past
/// those edges they meet along x = 0, z = 0. Where one is wider, as far as the narrower goes, its
/// sides being where it ends. The same where only one of them stops short.
#[test]
fn flat_sheets_short_of_each_other_meet_as_far_as_the_narrower_goes() {
    let (short, long) = (level([-30.0, -20.0], [-5.0, 20.0]), level([-30.0, -20.0], [5.0, 20.0]));
    assert!(meeting_edges(&short, None, &wall([-20.0, 20.0], [4.0, 24.0]), None, 1e-3).unwrap().is_empty());
    meets_along("both short", &short, &wall([-20.0, 20.0], [4.0, 24.0]), &[along_y(-20.0, 20.0)]);
    meets_along("a wider floor", &level([-30.0, -30.0], [-5.0, 30.0]), &wall([-20.0, 20.0], [4.0, 24.0]), &[along_y(-20.0, 20.0)]);
    meets_along("a wider wall", &short, &wall([-35.0, 25.0], [4.0, 24.0]), &[along_y(-20.0, 20.0)]);
    meets_along("a short floor", &short, &wall([-20.0, 20.0], [-6.0, 24.0]), &[along_y(-20.0, 20.0)]);
    meets_along("a short wall", &long, &wall([-20.0, 20.0], [4.0, 24.0]), &[along_y(-20.0, 20.0)]);
}

/// The free edges of `x` on the line x = 0, z = 0, or with `up` on x = 0, y = 0: their ends, those that go
/// on from each other as one.
fn free_on_the_line(x: &Body, up: bool) -> Vec<[Vec3; 2]> {
    let on = |p: &Vec3| p.x.abs().max(if up { p.y.abs() } else { p.z.abs() }) < 2.0 * OFF;
    let record = x.record();
    let free = |i: usize| record.edges[i].uses.len() == 1;
    let edges = x.edges(1e-3).unwrap().into_iter().filter(|e| free(e.index) && e.points.iter().chain([&e.mid]).all(on));
    let mut out: Vec<[Vec3; 2]> = edges.map(|e| [*e.points.first().unwrap(), *e.points.last().unwrap()]).collect();
    for ends in &mut out {
        if ends[0].y + ends[0].z > ends[1].y + ends[1].z {
            ends.swap(0, 1);
        }
    }
    out.sort_by(|p, q| (p[0].y + p[0].z).total_cmp(&(q[0].y + q[0].z)));
    joined(out)
}

/// The curve is where Mutual Trim's extend leaves the same two sheets, each asked with either first: both
/// trimmed end on it. An imprint of the trimmed ones shows nothing, as the line is then an edge of
/// each, so it is read off those edges: where one is wider, the curve is as long as the narrower's.
/// Flat sheets both short; a wall whose foot leans 50 degrees over a narrower floor; two spline sheets.
#[test]
fn the_curve_is_where_mutual_trim_with_extend_leaves_the_two() {
    let leaning = upright(&[[-40.0, 1.0], [40.0, 1.0 + 80.0 * LEAN_50], [40.0, 120.0], [-40.0, 120.0]]);
    for (what, a, b, keep, up) in [
        (
            "flat",
            level([-30.0, -20.0], [-5.0, 20.0]),
            wall([-20.0, 20.0], [4.0, 24.0]),
            [Vec3::new(-20.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 14.0)],
            false,
        ),
        ("leaning", level([-30.0, -30.0], [30.0, 30.0]), leaning, [Vec3::new(-20.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 110.0)], false),
        ("spline", bowed(false, 0.0), bowed(true, 0.0), [Vec3::new(10.0, 0.5, 5.0), Vec3::new(0.5, 10.0, 5.0)], true),
    ] {
        let curves = past(what, &a, &b).map(|edges| joined(spans(&edges)));
        for first in [true, false] {
            let (x, y, kx, ky) = if first { (&a, &b, keep[0], keep[1]) } else { (&b, &a, keep[1], keep[0]) };
            let (tx, ty) = crate::mutual_trim(x, y, TrimKeep::Side(kx), TrimKeep::Side(ky), true).unwrap();
            let (on_x, on_y) = (free_on_the_line(&tx, up), free_on_the_line(&ty, up));
            assert_eq!((on_x.len(), on_y.len()), (1, 1), "{what}: {on_x:?}, {on_y:?}");
            let shorter = if on_x[0][0].dist(on_x[0][1]) < on_y[0][0].dist(on_y[0][1]) { on_x[0] } else { on_y[0] };
            for found in &curves {
                assert_eq!(found.len(), 1, "{what}: {found:?}");
                assert!(found[0][0].dist(shorter[0]).max(found[0][1].dist(shorter[1])) < 2.0 * OFF, "{what}: {found:?}, not {shorter:?}");
            }
        }
    }
}

/// tan 50°.
const LEAN_50: f64 = 1.191_753_592_594_21;

/// A wall over y = -40…40 whose foot leans, from z = 1 up, over a floor over y = -30…30: whatever the
/// lean, its foot comes down to the line x = 0, z = 0 all along the floor. The floor, which crosses the
/// wall's plane, isn't short of it: it is not made wider.
#[test]
fn a_leaning_foot_comes_down_as_far_as_the_floor_goes() {
    let across = level([-30.0, -30.0], [30.0, 30.0]);
    // tan 10°, 40°, 45°, 50°, 80°.
    for slope in [0.176_326_980_708_465, 0.839_099_631_177_28, 1.0, LEAN_50, 5.671_281_819_617_71] {
        let high = 1.0 + 80.0 * slope;
        let leaning = upright(&[[-40.0, 1.0], [40.0, high], [40.0, high + 20.0], [-40.0, high + 20.0]]);
        meets_along(&format!("slope {slope}"), &across, &leaning, &[along_y(-30.0, 30.0)]);
    }
}

/// The floor under the diagonal from (20, -20) to (-20, 20) meets a wall on x = 0 over y = -20…20 from y = -20 to
/// 0, where that side, at 45 degrees to the line, ends it; past that side, all along: 40. The same turned
/// about a skew axis by any angle and moved far off, where the angle reads a rounding more or less than 45.
#[test]
fn a_side_at_45_degrees_is_continued_wherever_the_sheets_lie() {
    let (half, across) = (floor(&[[-20.0, -20.0], [20.0, -20.0], [-20.0, 20.0]]), wall([-20.0, 20.0], [-6.0, 24.0]));
    for turn in 0..24 {
        let by = |x: &Body| {
            let away = Vec3::new(37.0 * f64::from(turn), -81.0, 5.5 * f64::from(turn));
            crate::transform(x, away, Vec3::new(3.0, 1.0, 2.0), Vec3::new(1.0, 2.0, 0.7), 0.37 * f64::from(turn)).unwrap()
        };
        for edges in past(&format!("turn {turn}"), &by(&half), &by(&across)) {
            let long: f64 = spans(&edges).iter().map(|[p, q]| p.dist(*q)).sum();
            assert!((long - 40.0).abs() < 1e-4, "turn {turn}: {long}");
        }
    }
}

/// A floor over x = -30…10, y = -20…20 and a wall on x = 0 whose foot rises from z = 1 at y = -20 to 9 at 20.
/// The first length tried, 6.25, brings the foot down as far as y = 6.9 only. With a hole of radius 2 about
/// (0, 7) just there the line looks complete, as it ends at the hole, and is not: it goes on from y = 9 to
/// 20.
#[test]
fn a_hole_does_not_hide_the_rest_of_the_line() {
    let foot = upright(&[[-20.0, 1.0], [20.0, 9.0], [20.0, 24.0], [-20.0, 24.0]]);
    let holed = |hole: Loop2| {
        let outer = Loop2::polygon(&[Vec2::new(-30.0, -20.0), Vec2::new(10.0, -20.0), Vec2::new(10.0, 20.0), Vec2::new(-30.0, 20.0)]);
        crate::patch_region(&Plane::XY, &Region2 { outer, holes: vec![hole] }).unwrap()
    };
    let rest = [along_y(-20.0, 5.0), along_y(9.0, 20.0)];
    meets_along("a hole", &holed(Loop2::circle(Vec2::new(0.0, 7.0), 2.0)), &foot, &rest);

    // A hole of radius 3.2 about (3, 0) cuts the line at y = ±sqrt(3.2² - 3²), 20 degrees off its edge: an
    // edge of a hole isn't continued, however it lies, and nothing is missing.
    let half = (3.2f64 * 3.2 - 9.0).sqrt();
    let shallow = holed(Loop2::circle(Vec2::new(3.0, 0.0), 3.2));
    meets_along("a hole beside the line", &shallow, &wall([-20.0, 20.0], [-6.0, 24.0]), &[along_y(-20.0, -half), along_y(half, 20.0)]);
}

/// A notch that opens across the line has an end of its own that faces the wall: it is filled up to the
/// line, whether the wall crosses the floor's level or is itself short of it. So is a step.
#[test]
fn a_notch_and_a_step_are_continued_too() {
    let notch = floor(&[[-30.0, -20.0], [10.0, -20.0], [10.0, 5.0], [-10.0, 5.0], [-10.0, 9.0], [10.0, 9.0], [10.0, 20.0], [-30.0, 20.0]]);
    let step = floor(&[[-30.0, -20.0], [5.0, -20.0], [5.0, 0.0], [-5.0, 0.0], [-5.0, 20.0], [-30.0, 20.0]]);
    for (what, sheet) in [("notch", notch), ("step", step)] {
        for foot in [-6.0, 4.0] {
            meets_along(&format!("{what}, foot {foot}"), &sheet, &wall([-20.0, 20.0], [foot, 24.0]), &[along_y(-20.0, 20.0)]);
        }
    }
}

/// Two sides that face the other and share a corner go on together: a foot in two halves that meet at
/// (y, z) = (0, 1) comes down over all of y = -20…20, where each half alone leaves a gap of 4.4 about y = 0.
/// A floor that points a corner at the wall goes on between the lines of its other two sides, y = ±(x + 45):
/// from -45 to 45 at x = 0.
#[test]
fn sides_that_share_a_corner_go_on_together() {
    let foot = upright(&[[-20.0, 10.0], [0.0, 1.0], [20.0, 10.0], [20.0, 24.0], [-20.0, 24.0]]);
    meets_along("a foot in two halves", &level([-30.0, -30.0], [30.0, 30.0]), &foot, &[along_y(-20.0, 20.0)]);
    let pointing = floor(&[[-5.0, 0.0], [-25.0, 20.0], [-45.0, 0.0], [-25.0, -20.0]]);
    meets_along("a corner", &pointing, &wall([-60.0, 60.0], [-6.0, 24.0]), &[along_y(-45.0, 45.0)]);
}

/// The slanted floor of [`a_curve_a_slanted_side_cuts_short_runs_on`] and a wall that ends at y = 0, where the
/// slanted side crosses it: the line from -20 to 0 is all there is, and is not told as cut short.
#[test]
fn a_curve_that_ends_where_the_other_does_is_not_cut_short() {
    let slanted = floor(&[[-30.0, -20.0], [2.0, -20.0], [-2.0, 20.0], [-30.0, 20.0]]);
    meets_along("a shared end", &slanted, &wall([-20.0, 0.0], [-6.0, 24.0]), &[along_y(-20.0, 0.0)]);
}

/// A wall that flares, through a floor: its sides cross it at y = ±13, atan(25/15) = 59 degrees off the line,
/// and are where the wall ends. The curve is the one without the option, -13 to 13, over a floor that
/// ends at ±20 and over one that ends at ±200; no more of it is looked for, so none is told as missing.
/// Nor where a side is in two pieces, the upper one, atan(10/8) = 51 degrees off, being above the floor.
#[test]
fn a_flaring_wall_through_a_floor_ends_the_curve_at_its_sides() {
    let flare = upright(&[[-10.0, -5.0], [10.0, -5.0], [25.0, 20.0], [-25.0, 20.0]]);
    let twice = upright(&[[-10.0, -5.0], [10.0, -5.0], [16.0, 5.0], [24.0, 15.0], [-24.0, 15.0], [-16.0, 5.0]]);
    for half in [20.0, 200.0] {
        let ground = level([-half, -half], [half, half]);
        for (what, sheet) in [("one piece", &flare), ("two pieces", &twice)] {
            meets_along(&format!("{what}, a floor to {half}"), &ground, sheet, &[along_y(-13.0, 13.0)]);
        }
    }
}

/// A floor 40 wide about (-12, 0), turned by 30 degrees, under a wall on x = 0. In the floor's own directions
/// a point (0, y) of the line is (12 c + y s, -12 s + y c), c and s of 30 degrees: it leaves the floor through the
/// sides at -20 and 20 of the second, 60 degrees off it, at y = -14/c and 26/c, 40/c = 46.19 apart. Where the
/// floor is 40 long too, the line ends before that, at y = (20 - 12 c)/s = 19.2 on the side at 20 of the
/// first, 30 degrees off it, which is continued; the other end stays, though that side heads for the wall.
#[test]
fn a_turned_floor_is_continued_only_at_the_side_the_line_runs_along() {
    let (s, c) = (0.5, 0.75f64.sqrt());
    let turned =
        |half: f64| floor(&[[-half, -20.0], [half, -20.0], [half, 20.0], [-half, 20.0]].map(|[u, v]| [-12.0 + u * c - v * s, u * s + v * c]));
    let across = wall([-60.0, 60.0], [-5.0, 20.0]);
    let as_is = spans(&meeting_edges(&turned(20.0), None, &across, None, 1e-3).unwrap());
    assert!(as_is.len() == 1 && (as_is[0][1].y - (20.0 - 12.0 * c) / s).abs() < OFF, "{as_is:?}");
    for half in [20.0, 40.0] {
        meets_along(&format!("{half} long either way"), &turned(half), &across, &[along_y(-14.0 / c, 26.0 / c)]);
    }
}

/// A wall 20 wide at the floor that spreads above it, from y = ±10 at z = 10 to ±30 at 20: the undersides, 27
/// degrees off the line, face the floor. Each continued alone gives the line from its end of the floor to the
/// other side of the stem, -10 to 20 and -20 to 10; those lie on each other in part, and are one, -20 to 20.
#[test]
fn two_sides_that_give_parts_of_one_line_give_it_once() {
    let spread = upright(&[[-10.0, -60.0], [10.0, -60.0], [10.0, 10.0], [30.0, 20.0], [-30.0, 20.0], [-10.0, 10.0]]);
    meets_along("a stem that spreads", &level([-20.0, -20.0], [20.0, 20.0]), &spread, &[along_y(-20.0, 20.0)]);
    for edges in past("a stem that spreads", &level([-20.0, -20.0], [20.0, 20.0]), &spread) {
        let long: f64 = spans(&edges).iter().map(|[p, q]| p.dist(*q)).sum();
        assert!((long - 40.0).abs() < 1e-4, "{long}: part of it twice");
    }
}

/// Two sheets that meet as they are give the curve they give without the option, whether they cross
/// or one ends on the other.
#[test]
fn sheets_that_meet_all_along_give_the_same_curve() {
    let across = level([-30.0, -20.0], [5.0, 20.0]);
    for (what, foot) in [("crossing", -6.0), ("ending on it", 0.0)] {
        let upright = wall([-20.0, 20.0], [foot, 24.0]);
        assert_eq!(spans(&meeting_edges(&across, None, &upright, None, 1e-3).unwrap()).len(), 1, "{what}");
        meets_along(what, &across, &upright, &[along_y(-20.0, 20.0)]);
    }
}

/// A floor whose far side slants across the wall, from x = 2 at y = -20 to x = -2 at y = 20, meets it
/// from y = -20 to y = 0. Past that side it meets the wall all along, and that is one curve, not the
/// part it had and the rest.
#[test]
fn a_curve_a_slanted_side_cuts_short_runs_on() {
    let slanted = floor(&[[-30.0, -20.0], [2.0, -20.0], [-2.0, 20.0], [-30.0, 20.0]]);
    let upright = wall([-20.0, 20.0], [-6.0, 24.0]);
    let as_is = spans(&meeting_edges(&slanted, None, &upright, None, 1e-3).unwrap());
    assert!(as_is.len() == 1 && as_is[0][1].dist(Vec3::ZERO) < OFF, "{as_is:?}");
    for edges in past("slanted", &slanted, &upright) {
        let found = spans(&edges);
        let [first, last] = [found[0][0], found[found.len() - 1][1]];
        assert!(first.dist(Vec3::new(0.0, -20.0, 0.0)).max(last.dist(Vec3::new(0.0, 20.0, 0.0))) < OFF, "{found:?}");
        // End to end: none of it twice, none left out.
        assert!(found.windows(2).all(|w| w[0][1].dist(w[1][0]) < OFF), "{found:?}");
    }
}

/// y = x/10 - x²/200 over x = 5…15 from z = `foot` to 10, one B-spline face, or with `mirrored` the same with
/// x and y swapped. As a cubic Bézier whose x is even in its parameter the parabola is exact, so
/// continued on its own surface it stays on it.
fn bowed(mirrored: bool, foot: f64) -> Body {
    let (y, slope) = (|x: f64| 0.1 * x - 0.005 * x * x, |x: f64| 0.1 - 0.01 * x);
    let at = |x: f64, y: f64| if mirrored { Vec2::new(y, x) } else { Vec2::new(x, y) };
    let third = 10.0 / 3.0;
    let curve = Seg2::Cubic {
        p0: at(5.0, y(5.0)),
        p1: at(5.0 + third, y(5.0) + third * slope(5.0)),
        p2: at(15.0 - third, y(15.0) - third * slope(15.0)),
        p3: at(15.0, y(15.0)),
    };
    crate::extrude_sheet(&Plane::XY, &[vec![curve]], foot, 10.0).unwrap()
}

/// A spline sheet that starts at z = 4 comes down to a floor at z = 0 along its own parabola, from (5, 0.375)
/// to (15, 0.375).
#[test]
fn a_spline_sheet_comes_down_to_a_flat_one_along_its_own_curve() {
    let y = |x: f64| 0.1 * x - 0.005 * x * x;
    for edges in past("a spline over a floor", &bowed(false, 4.0), &level([0.0, -10.0], [20.0, 10.0])) {
        for p in edges.iter().flat_map(|e| &e.points) {
            assert!((p.y - y(p.x)).abs().max(p.z.abs()) < OFF, "{p:?}");
        }
        let found = joined(spans(&edges));
        assert!(found[0][0].dist(Vec3::new(5.0, 0.375, 0.0)) < OFF && found[found.len() - 1][1].dist(Vec3::new(15.0, 0.375, 0.0)) < OFF, "{found:?}");
    }
}

/// Two spline sheets that bow toward the z axis and stop 5 short of it meet along it, at y(0) = 0.
#[test]
fn spline_sheets_continue_on_their_own_surfaces() {
    meets_along("bowed", &bowed(false, 0.0), &bowed(true, 0.0), &[[Vec3::ZERO, Vec3::new(0.0, 0.0, 10.0)]]);
}

/// An arch, the part of the cylinder of radius 10 about y above z = 5, over a floor at z = 0: both its
/// feet are continued round the cylinder, and it meets the floor along x = -10 and x = 10.
#[test]
fn an_arch_short_at_both_feet_meets_the_floor_twice() {
    // On XZ a sketch's y runs along world -z.
    let round = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: -PI / 6.0, sweep: -2.0 * PI / 3.0 };
    let arch = crate::extrude_sheet(&Plane::XZ, &[vec![round]], -20.0, 20.0).unwrap();
    let line = |x: f64| [Vec3::new(x, -20.0, 0.0), Vec3::new(x, 20.0, 0.0)];
    meets_along("arch", &arch, &level([-30.0, -30.0], [30.0, 30.0]), &[line(-10.0), line(10.0)]);
}

/// An arch of radius 5 on straight legs, 6 wide: its left leg goes through the floor along x = -5, the right
/// one stops `foot` above it. The floor, 16 x 20, is 25.6 across. A foot 20 above it is brought down too, and
/// the curve is both lines; one 40 above it, farther off than the floor is large, isn't, and the curve is
/// the first line and told as cut short.
#[test]
fn a_second_line_too_far_off_is_told() {
    let plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
    let ground = level([-8.0, -10.0], [8.0, 10.0]);
    let line = |x: f64| [Vec3::new(x, -3.0, 0.0), Vec3::new(x, 3.0, 0.0)];
    let arch = |foot: f64| {
        let outline = vec![
            Seg2::Line { a: Vec2::new(-5.0, -4.0), b: Vec2::new(-5.0, 45.0) },
            Seg2::Arc { center: Vec2::new(0.0, 45.0), radius: 5.0, start: PI, sweep: -PI },
            Seg2::Line { a: Vec2::new(5.0, 45.0), b: Vec2::new(5.0, foot) },
        ];
        crate::extrude_sheet(&plane, &[outline], -3.0, 3.0).unwrap()
    };
    meets_along("a foot 20 above", &arch(20.0), &ground, &[line(-5.0), line(5.0)]);
    let far = arch(40.0);
    for (x, y) in [(&far, &ground), (&ground, &far)] {
        let met = meeting_edges_past(x, None, y, None, 1e-3).unwrap();
        let found = joined(spans(&met.edges));
        assert!(found.len() == 1 && found[0][0].dist(line(-5.0)[0]).max(found[0][1].dist(line(-5.0)[1])) < OFF, "{found:?}");
        assert!(met.cut_short, "the line at x = 5 is left out without a word");
    }
}

/// A floor whose edge toward the wall steps back from x = -5 to x = -105 at y = 0, and a wall over y = -20…20,
/// 4 short of it and 44.7 across: they meet over y = -20…0. The step is deeper than the wall is large, so it
/// isn't filled as a shallow one is, and that the line would go on is told.
#[test]
fn a_step_deeper_than_the_wall_is_large_is_told() {
    let step = floor(&[[-130.0, -20.0], [-5.0, -20.0], [-5.0, 0.0], [-105.0, 0.0], [-105.0, 20.0], [-130.0, 20.0]]);
    let upright = wall([-20.0, 20.0], [4.0, 24.0]);
    for (x, y) in [(&step, &upright), (&upright, &step)] {
        let met = meeting_edges_past(x, None, y, None, 1e-3).unwrap();
        let (found, line) = (joined(spans(&met.edges)), along_y(-20.0, 0.0));
        assert!(found.len() == 1 && found[0][0].dist(line[0]).max(found[0][1].dist(line[1])) < OFF, "{found:?}");
        assert!(met.cut_short, "that the line would go on is not told");
    }
}

/// A trough of radius 1 along x in three strips, its two sides from z = 0 down to -0.6 and its bottom below
/// -0.96, under a wall 44 long. Brought down by the first length tried, 1.25 times the 3.6 or 3.7 it is
/// short, the wall's foot stops at z = -0.9 or -0.925, between the sides and the bottom: the line looks
/// complete and is not. The foot crosses the trough's surface at two points less than 0.9 apart, which lie
/// between two of the 33 points it is first read at, 1.375 apart.
#[test]
fn a_gap_at_a_small_round_part_does_not_hide_the_rest_of_the_line() {
    // 0.6 and 0.8, 0.96 and 0.28 are the sine and cosine of the angles where the strips end.
    let (rim, bottom) = (0.643_501_108_793_284_4, 0.283_794_109_208_327_9);
    let middle = Vec2::new(0.6875, 0.0);
    let strip = |start: f64, sweep: f64| vec![Seg2::Arc { center: middle, radius: 1.0, start, sweep }];
    let trough = crate::extrude_sheet(&Plane::YZ, &[strip(PI, rim), strip(1.5 * PI - bottom, 2.0 * bottom), strip(-rim, rim)], -4.0, 2.0).unwrap();
    let ends = [[-1.0, 0.0, -0.8, -0.6], [-0.28, -0.96, 0.28, -0.96], [0.8, -0.6, 1.0, 0.0]];
    for foot in [3.6, 3.7] {
        for edges in past(&format!("foot {foot}"), &trough, &wall([-22.0, 22.0], [foot, foot + 3.0])) {
            let found = spans(&edges);
            assert_eq!(found.len(), 3, "foot {foot}: {found:?}");
            for (f, e) in found.iter().zip(ends) {
                let [p, q] = [Vec3::new(0.0, middle.x + e[0], e[1]), Vec3::new(0.0, middle.x + e[2], e[3])];
                assert!(f[0].dist(p).max(f[1].dist(q)) < OFF, "foot {foot}: {f:?}, not {p:?} to {q:?}");
            }
            for p in edges.iter().flat_map(|e| &e.points) {
                assert!((p.dist(Vec3::new(0.0, middle.x, 0.0)) - 1.0).abs().max(p.x.abs()) < OFF, "foot {foot}: {p:?}");
            }
        }
    }
}

/// The part of the cylinder of `radius` about y through (0, 0, `z`), from `from` degrees up from +x over `sweep`
/// more, `half` long either way.
fn round_about_y(radius: f64, z: f64, [from, sweep]: [f64; 2], half: f64) -> Body {
    let plane = Plane { origin: Vec3::new(0.0, 0.0, z), x: Vec3::X, y: Vec3::Z };
    let round = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius, start: from.to_radians(), sweep: sweep.to_radians() };
    crate::extrude_sheet(&plane, &[vec![round]], -half, half).unwrap()
}

/// Half a tunnel of radius 2, 200 long, that starts at z = 1: the first length tried, a tenth of its size,
/// is more than a full turn. It still meets the floor once under each foot, along x = -2 and x = 2.
#[test]
fn a_long_thin_tunnel_meets_the_floor_under_each_foot() {
    let line = |x: f64| [Vec3::new(x, -100.0, 0.0), Vec3::new(x, 100.0, 0.0)];
    let ground = level([-30.0, -150.0], [30.0, 150.0]);
    meets_along("tunnel", &round_about_y(2.0, 0.0, [30.0, 120.0], 100.0), &ground, &[line(-2.0), line(2.0)]);
}

/// The cylinder of radius 10 about the line x = 0, z = 8 crosses the floor at x = ±6. A sheet on it from 60
/// degrees above its middle round to 40 below reaches x = 6 first, 2.3 on, and x = -6 with 15.2, less than the
/// first length tried: only the nearer is where it comes down. Its upper side runs away from the floor.
#[test]
fn a_side_that_would_cross_twice_ends_at_the_nearer() {
    let ground = level([-30.0, -150.0], [30.0, 150.0]);
    meets_along("hook", &round_about_y(10.0, 8.0, [-40.0, 100.0], 100.0), &ground, &[[Vec3::new(6.0, -100.0, 0.0), Vec3::new(6.0, 100.0, 0.0)]]);
}

/// A tube of radius 10 that starts at z = 5 meets the floor z = 0 in a circle: closed, of radius 10,
/// 20π long.
#[test]
fn a_tube_short_of_a_floor_meets_it_in_a_closed_circle() {
    let round = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: 2.0 * PI };
    let tube = crate::extrude_sheet(&Plane::XY, &[vec![round]], 5.0, 20.0).unwrap();
    for edges in past("tube", &tube, &level([-30.0, -30.0], [30.0, 30.0])) {
        let mut long = 0.0;
        for e in &edges {
            for p in &e.points {
                assert!((p.dist(Vec3::ZERO) - 10.0).abs().max(p.z.abs()) < OFF, "{p:?}");
            }
            long += e.points.windows(2).map(|w| w[0].dist(w[1])).sum::<f64>();
        }
        // The points are drawn within a chord of 1e-3 of the circle: shorter than it by less than 1e-3 of it.
        assert!(long < 20.0 * PI && long > 20.0 * PI * 0.999, "{long}");
        assert!(edges[0].points[0].dist(*edges[edges.len() - 1].points.last().unwrap()) < OFF, "open");
    }
}

/// A box is met as it is, with the sheet alone continued up to its face x = 0; and one face of a box runs
/// on as a sheet of its own: its top, x = -30…-5 at z = 0, meets the wall as a floor there does.
#[test]
fn a_solid_is_met_as_it_is_and_one_face_of_it_runs_on() {
    let block = crate::box_solid(Vec3::new(0.0, -20.0, -10.0), Vec3::new(10.0, 20.0, 10.0)).unwrap();
    meets_along("a box", &level([-30.0, -10.0], [-5.0, 10.0]), &block, &[along_y(-10.0, 10.0)]);

    let step = crate::box_solid(Vec3::new(-30.0, -20.0, -8.0), Vec3::new(-5.0, 20.0, 0.0)).unwrap();
    let top = [step.face_at(Vec3::new(-15.0, 0.0, 0.0), 1e-6).unwrap()];
    let upright = wall([-20.0, 20.0], [4.0, 24.0]);
    for met in [meeting_edges_past(&step, Some(&top), &upright, None, 1e-3), meeting_edges_past(&upright, None, &step, Some(&top), 1e-3)] {
        let (found, line) = (spans(&met.unwrap().edges), along_y(-20.0, 20.0));
        assert!(found.len() == 1 && found[0][0].dist(line[0]).max(found[0][1].dist(line[1])) < OFF, "{found:?}");
    }
}

/// Sheets that never meet, however far they run on, are refused, in either order: two level ones 10
/// apart, and two tubes about one axis.
#[test]
fn parallel_sheets_are_refused() {
    let plane = |z: f64| Plane { origin: Vec3::new(0.0, 0.0, z), ..Plane::XY };
    let square = |z: f64| {
        let outer = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 20.0), Vec2::new(0.0, 20.0)]);
        crate::patch_region(&plane(z), &Region2 { outer, holes: Vec::new() }).unwrap()
    };
    let tube = |radius: f64| {
        let round = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius, start: 0.0, sweep: 2.0 * PI };
        crate::extrude_sheet(&Plane::XY, &[vec![round]], 0.0, 10.0).unwrap()
    };
    for (what, a, b) in [("level", square(0.0), square(10.0)), ("tubes", tube(5.0), tube(10.0))] {
        for (x, y) in [(&a, &b), (&b, &a)] {
            match meeting_edges_past(x, None, y, None, 1e-3) {
                // Nothing to look for, and what to do about it.
                Err(KernelError::Invalid(why)) => {
                    assert!(why.contains("no edge of either heads toward the other") && why.contains("pick other faces"), "{what}: {why}")
                }
                other => panic!("{what}: {other:?}"),
            }
        }
    }
}

/// Two sheets of two flat faces each, over the polylines (5, 0) (10, 0) (15, 3) and (0, 5) (0, 10)
/// (3, 15), 10 high: their near faces run on to the z axis.
#[test]
fn sheets_of_several_faces_run_on_past_their_near_faces() {
    let bent = |points: [[f64; 2]; 3]| {
        let at = points.map(|p| Vec2::new(p[0], p[1]));
        crate::extrude_sheet(&Plane::XY, &[vec![Seg2::Line { a: at[0], b: at[1] }, Seg2::Line { a: at[1], b: at[2] }]], 0.0, 10.0).unwrap()
    };
    let (a, b) = (bent([[5.0, 0.0], [10.0, 0.0], [15.0, 3.0]]), bent([[0.0, 5.0], [0.0, 10.0], [3.0, 15.0]]));
    assert_eq!((a.face_count(), b.face_count()), (2, 2));
    meets_along("bent", &a, &b, &[[Vec3::ZERO, Vec3::new(0.0, 0.0, 10.0)]]);
}

/// A floor over y = 0…10 and a wall over y = 20…30 pass beside each other: past the edges that face the
/// other they come to the same line, x = 0, z = 0, but to no point of it both have. Refused, with how far
/// was looked. So is a wall beside a floor that crosses its plane, whichever corner the floor's outline
/// starts from: no side of the floor heads toward the wall, so none is continued to it.
#[test]
fn sheets_that_pass_beside_each_other_are_refused() {
    let corners = [[-30.0, -30.0], [30.0, -30.0], [30.0, 30.0], [-30.0, 30.0]];
    let mut pairs = vec![(level([-30.0, 0.0], [-5.0, 10.0]), wall([20.0, 30.0], [4.0, 24.0]))];
    for first in 0..4 {
        let mut from = corners;
        from.rotate_left(first);
        pairs.push((floor(&from), wall([40.0, 60.0], [4.0, 24.0])));
    }
    for (i, (a, b)) in pairs.iter().enumerate() {
        for (x, y) in [(a, b), (b, a)] {
            match meeting_edges_past(x, None, y, None, 1e-3) {
                Err(KernelError::Invalid(why)) => {
                    assert!(why.contains("up to ") && why.contains(" mm") && why.contains("pick other faces"), "{i}: {why}")
                }
                other => panic!("{i}: {other:?}"),
            }
        }
    }
}

/// Two sheets of eight flat strips each that cross all along, 40 x 24 and 39.6 x 13: every side but the
/// ends heads toward strips of the other, continued without end, and none comes to the other however far it
/// is continued. So the curve is the one without the option. What is asked for it, by count: the way into
/// the surface once for each of the 18 edges of a sheet's outline, not once for each strip of the other
/// (288); the distance to an edge only near an end of the curve, three for each end, not one for every
/// corner of the curve at every length (over 600); and no sides at one length twice, where a search farther
/// off began again.
#[test]
fn sheets_of_many_strips_that_cross_are_asked_little() {
    use crate::intersection_past::{BUILT, SOLVED};
    use crate::surface_trim::INWARD_READ;
    let strips = |plane: &Plane, from: f64, step: f64, rise: f64, along: [f64; 2]| {
        let corner = |i: usize| Vec2::new(from + step * i as f64, if i % 2 == 1 { rise } else { 0.0 });
        let outline = (0..8).map(|i| Seg2::Line { a: corner(i), b: corner(i + 1) }).collect();
        crate::extrude_sheet(plane, &[outline], along[0], along[1]).unwrap()
    };
    let floor = strips(&Plane::XZ, -20.0, 5.0, 1.5, [-12.0, 12.0]);
    let wall = strips(&Plane::XY, -19.8, 4.95, 4.0, [-5.0, 8.0]);
    assert_eq!((floor.face_count(), wall.face_count()), (8, 8));
    let as_is = meeting_edges(&wall, None, &floor, None, 1e-3).unwrap();
    INWARD_READ.with(|n| n.set(0));
    SOLVED.with(|n| n.set(0));
    BUILT.with(|b| b.borrow_mut().clear());
    let past = meeting_edges_past(&wall, None, &floor, None, 1e-3).unwrap();
    assert_eq!(past.edges.len(), as_is.len());
    assert_eq!(INWARD_READ.with(std::cell::Cell::get), 2 * 18);
    let solved = SOLVED.with(std::cell::Cell::get);
    assert!(solved <= 6, "{solved} distances to edges");
    BUILT.with(|b| {
        let built = b.borrow();
        assert!(!built.is_empty());
        for (i, one) in built.iter().enumerate() {
            assert!(!built[..i].contains(one), "built twice, {} long", one.1);
        }
    });
}
