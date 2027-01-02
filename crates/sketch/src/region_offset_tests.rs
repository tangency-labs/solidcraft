//! Moved profiles against areas worked out by hand, and the drawn piece each new side came from.

use std::f64::consts::PI;

use cad_geom::det::DetMath;
use cad_values::{Loop2, Region2, Seg2, Vec2};
use solidcraft_geom::prelude::*;

use super::{OffsetRegions, offset_regions};

fn polygon(points: &[[f64; 2]]) -> Loop2 {
    Loop2::polygon(&points.iter().map(|p| Vec2::new(p[0], p[1])).collect::<Vec<_>>())
}

fn rectangle(x: f64, y: f64, width: f64, height: f64) -> Loop2 {
    polygon(&[[x, y], [x + width, y], [x + width, y + height], [x, y + height]])
}

fn circle(x: f64, y: f64, radius: f64) -> Loop2 {
    Loop2::circle(Vec2::new(x, y), radius)
}

fn region(outer: Loop2, holes: Vec<Loop2>) -> Region2 {
    Region2 { outer, holes: holes.iter().map(|h| h.ccw().reversed()).collect() }
}

fn offset(regions: &[Region2], by: f64) -> OffsetRegions {
    offset_regions(regions, by).unwrap_or_else(|e| panic!("offset by {by}: {e}"))
}

fn area(of: &OffsetRegions) -> f64 {
    of.regions.iter().map(|r| r.area()).sum()
}

#[track_caller]
fn close(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-6 * (1.0 + b.abs()), "{a} != {b}");
}

/// The regions as (holes, sides) each, the number of outlines and sides a wall count follows.
fn shape(of: &OffsetRegions) -> Vec<(usize, usize)> {
    of.regions.iter().map(|r| (r.holes.len(), r.loops().map(|l| l.segs.len()).sum())).collect()
}

/// A plate with two round holes and a hexagonal one, 0.2 mm larger on every side and then smaller:
/// the outline moves out where the holes close in, each side stays the line or the arc it was, and
/// each has the piece it was drawn as.
#[test]
fn a_plate_grows_as_its_holes_close_in() {
    let hexagon = |across: f64| {
        let r = across / 3f64.sqrt();
        let half = 0.5 * across;
        polygon(&[
            [20.0 + r, 10.0],
            [20.0 + 0.5 * r, 10.0 + half],
            [20.0 - 0.5 * r, 10.0 + half],
            [20.0 - r, 10.0],
            [20.0 - 0.5 * r, 10.0 - half],
            [20.0 + 0.5 * r, 10.0 - half],
        ])
    };
    let plate = |by: f64| {
        region(
            rectangle(-by, -by, 40.0 + 2.0 * by, 20.0 + 2.0 * by),
            vec![circle(6.0, 10.0, 3.0 - by), circle(34.0, 10.0, 3.0 - by), hexagon(7.0 - 2.0 * by)],
        )
    };
    for by in [0.2, -0.2] {
        let new = offset(&[plate(0.0)], by);
        assert_eq!(shape(&new), [(3, 12)], "by {by}");
        close(area(&new), plate(by).area());
        close(
            area(&new),
            (40.0 + 2.0 * by) * (20.0 + 2.0 * by) - 2.0 * PI * (3.0 - by) * (3.0 - by) - 0.5 * 3f64.sqrt() * (7.0 - 2.0 * by) * (7.0 - 2.0 * by),
        );
        assert_eq!((new.drawn.len(), new.filled_holes), (12, 0));
        // Each side lies beside the piece it is said to come from, all along.
        for (side, piece) in &new.drawn {
            assert_eq!(matches!(side, Seg2::Line { .. }), matches!(piece, Seg2::Line { .. }));
            for t in [0.1, 0.5, 0.9] {
                close(piece.distance_to(side.point_at(t)), 0.2);
            }
        }
        // Back again it is the plate that was drawn.
        close(area(&offset(&new.regions, -by)), plate(0.0).area());
    }
}

/// A dovetail's slanted sides and sharp feet: moved by `d`, a polygon with mitred corners has its
/// area plus `d` times its perimeter plus `d²` times the sum of its corners' `tan(turn / 2)`.
#[test]
fn a_dovetail_keeps_its_corners() {
    let rise = 8.0;
    let lean = rise / 3f64.sqrt();
    let tail = [[0.0, 0.0], [20.0, 0.0], [20.0 - lean, rise], [lean, rise]];
    let perimeter = 20.0 + (20.0 - 2.0 * lean) + 2.0 * 2.0 * lean;
    // Two feet of 60° (a turn of 120°) and two of 120° (a turn of 60°).
    let corners = 2.0 * 3f64.sqrt() + 2.0 / 3f64.sqrt();
    let drawn = region(polygon(&tail), Vec::new());
    for by in [0.15, -0.15, 1.0, -1.0] {
        let new = offset(std::slice::from_ref(&drawn), by);
        assert_eq!(shape(&new), [(0, 4)], "by {by}");
        close(area(&new), drawn.area() + by * perimeter + by * by * corners);
        assert_eq!(new.drawn.len(), 4);
    }
}

/// A shaft with a flat: the arc and the line stay one arc and one line, each named after its own.
#[test]
fn a_shaft_with_a_flat_keeps_its_two_sides() {
    let half = 1.0f64;
    let (sin, cos) = (half.det_sin(), half.det_cos());
    let (a, b) = (Vec2::new(5.0 * cos, 5.0 * sin), Vec2::new(5.0 * cos, -5.0 * sin));
    let flat = Loop2 {
        segs: vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 5.0, start: half, sweep: 2.0 * PI - 2.0 * half }, Seg2::Line { a: b, b: a }],
    };
    let drawn = region(flat, Vec::new());
    // A circle of `r` cut off `h` from its middle.
    let expected = |r: f64, h: f64| PI * r * r - (r * r * (h / r).det_acos() - h * (r * r - h * h).sqrt());
    for by in [0.1, -0.1] {
        let new = offset(std::slice::from_ref(&drawn), by);
        assert_eq!(shape(&new), [(0, 2)], "by {by}");
        close(area(&new), expected(5.0 + by, 5.0 * cos + by));
        assert_eq!(new.drawn.len(), 2);
    }
}

/// A free-form outline moves to within the fit's tolerance of its exact offset, and its pieces are
/// its curve's.
#[test]
fn a_free_form_outline_moves_by_the_distance() {
    let at = |x: f64, y: f64| Vec2::new(x, y);
    let bean = Loop2 {
        segs: vec![
            Seg2::Cubic { p0: at(0.0, 0.0), p1: at(8.0, -6.0), p2: at(20.0, -6.0), p3: at(24.0, 0.0) },
            Seg2::Cubic { p0: at(24.0, 0.0), p1: at(28.0, 6.0), p2: at(20.0, 12.0), p3: at(12.0, 9.0) },
            Seg2::Cubic { p0: at(12.0, 9.0), p1: at(4.0, 6.0), p2: at(-8.0, 6.0), p3: at(0.0, 0.0) },
        ],
    };
    let drawn = region(bean, Vec::new());
    for by in [0.2, -0.2] {
        let new = offset(std::slice::from_ref(&drawn), by);
        assert_eq!((new.regions.len(), new.regions[0].holes.len()), (1, 0), "by {by}");
        assert_eq!(new.drawn.len(), new.regions[0].outer.segs.len(), "every piece has its curve");
        for (side, piece) in &new.drawn {
            assert!((piece.distance_to(side.point_at(0.5)) - 0.2).abs() < 1e-3);
            assert_eq!(drawn.contains(side.point_at(0.5)), by < 0.0);
        }
    }
}

/// A hole 0.3 mm from the edge breaks through it once both have moved 0.2 mm towards each other:
/// the profile is the smaller plate less the larger hole's part of it.
#[test]
fn a_hole_near_the_edge_breaks_out() {
    let plate = region(rectangle(0.0, 0.0, 40.0, 20.0), vec![circle(20.0, 3.3, 3.0), circle(8.0, 12.0, 2.0)]);
    let new = offset(&[plate], -0.2);
    let (r, h) = (3.2f64, 3.1f64);
    let below = r * r * (h / r).det_acos() - h * (r * r - h * h).sqrt();
    assert_eq!((new.regions.len(), new.regions[0].holes.len()), (1, 1));
    close(area(&new), 39.6 * 19.6 - (PI * r * r - below) - PI * 2.2 * 2.2);
    assert_eq!((new.drawn.len(), new.filled_holes), (shape(&new)[0].1, 0));
}

/// Profiles that grow into each other become one: two squares side by side, a disc in a ring, and
/// a clip whose mouth closes and leaves its opening as a hole.
#[test]
fn profiles_that_meet_join() {
    let squares = [region(rectangle(0.0, 0.0, 10.0, 10.0), Vec::new()), region(rectangle(10.3, 0.0, 10.0, 10.0), Vec::new())];
    let new = offset(&squares, 0.2);
    assert_eq!(shape(&new), [(0, 4)], "one rectangle, each side in one piece");
    close(area(&new), 20.7 * 10.4);
    assert_eq!(offset(&squares, 0.1).regions.len(), 2, "0.1 mm still between them");

    let ring = [region(circle(0.0, 0.0, 10.0), vec![circle(0.0, 0.0, 6.0)]), region(circle(0.0, 0.0, 4.0), Vec::new())];
    let near = offset(&ring, 0.5);
    assert_eq!((near.regions.len(), near.filled_holes), (2, 0));
    close(area(&near), PI * (10.5 * 10.5 - 5.5 * 5.5 + 4.5 * 4.5));
    let met = offset(&ring, 1.1);
    assert_eq!((shape(&met), met.filled_holes), (vec![(0, 1)], 1));
    close(area(&met), PI * 11.1 * 11.1);

    let clip = polygon(&[
        [0.0, 0.0],
        [20.0, 0.0],
        [20.0, 9.85],
        [15.0, 9.85],
        [15.0, 5.0],
        [5.0, 5.0],
        [5.0, 15.0],
        [15.0, 15.0],
        [15.0, 10.15],
        [20.0, 10.15],
        [20.0, 20.0],
        [0.0, 20.0],
    ]);
    let closed = offset(&[region(clip, Vec::new())], 0.2);
    assert_eq!((closed.regions.len(), closed.regions[0].holes.len()), (1, 1));
    close(area(&closed), 20.4 * 20.4 - 9.6 * 9.6);
}

/// Two 10 mm squares joined by a neck 0.3 mm wide.
fn squares_joined_by_a_neck() -> Loop2 {
    polygon(&[
        [0.0, 0.0],
        [10.0, 0.0],
        [10.0, 4.85],
        [15.0, 4.85],
        [15.0, 0.0],
        [25.0, 0.0],
        [25.0, 10.0],
        [15.0, 10.0],
        [15.0, 5.15],
        [10.0, 5.15],
        [10.0, 10.0],
        [0.0, 10.0],
    ])
}

/// A neck thinner than twice the distance goes, and leaves the two ends it joined.
#[test]
fn a_thin_neck_parts() {
    let new = offset(&[region(squares_joined_by_a_neck(), Vec::new())], -0.2);
    assert_eq!(new.regions.len(), 2);
    close(area(&new), 2.0 * 9.6 * 9.6);
}

/// A hole that closes is counted beside one that parts in two, which leaves as many holes as were
/// drawn: the count is of the drawn holes with nothing left open, not of the holes before and after.
#[test]
fn a_closed_hole_is_counted_beside_one_that_parts() {
    let plate = region(rectangle(-5.0, -5.0, 45.0, 20.0), vec![squares_joined_by_a_neck(), circle(32.0, 5.0, 0.15)]);
    let new = offset(&[plate], 0.2);
    assert_eq!((new.regions.len(), new.regions[0].holes.len()), (1, 2), "the two ends of the parted hole");
    assert_eq!(new.filled_holes, 1);
    close(area(&new), 45.4 * 20.4 - 2.0 * 9.6 * 9.6);
}

/// What is left of nothing is refused, naming the profile and how far it can shrink; a hole that
/// closes is filled in and counted.
#[test]
fn a_profile_shrunk_away_is_refused_and_a_closed_hole_counted() {
    let profile = [region(rectangle(0.0, 0.0, 10.0, 10.0), Vec::new()), region(circle(30.0, 5.0, 1.0), Vec::new())];
    let refused = offset_regions(&profile, -2.0).map(|n| shape(&n)).unwrap_err().to_string();
    assert!(refused.contains("leaves nothing of the profile at (30.000, 5.000)"), "{refused}");
    let most: f64 = refused.rsplit("up to ").next().and_then(|s| s.strip_suffix(" mm")).and_then(|s| s.parse().ok()).unwrap();
    assert!((0.99..=1.0).contains(&most), "{refused}");
    assert_eq!(offset(&profile, -most).regions.len(), 2, "what it names fits");

    let plate = region(rectangle(0.0, 0.0, 10.0, 10.0), vec![circle(3.0, 5.0, 0.15), circle(7.0, 5.0, 1.0)]);
    let new = offset(&[plate], 0.2);
    assert_eq!((new.filled_holes, new.regions[0].holes.len()), (1, 1));
    close(area(&new), 10.4 * 10.4 - PI * 0.8 * 0.8);
}

/// How far a profile can shrink is said alike whatever was asked: a pin of radius 1 mm by 1 mm, a
/// plate 3000 mm long and 40 wide by 20 mm. Searched for from the size asked, a billion millimetres
/// left "up to 0.000 mm".
#[test]
fn how_far_a_profile_can_shrink_does_not_depend_on_what_was_asked() {
    for (outline, most) in [(circle(30.0, 5.0, 1.0), 1.0), (rectangle(0.0, 0.0, 3000.0, 40.0), 20.0)] {
        let profile = [region(outline, Vec::new())];
        for asked in [most + 0.1, 1e3, 9e8] {
            let refused = offset_regions(&profile, -asked).map(|n| shape(&n)).unwrap_err().to_string();
            let named: f64 = refused.rsplit("up to ").next().and_then(|s| s.strip_suffix(" mm")).and_then(|s| s.parse().ok()).unwrap();
            assert!((most - 0.01..=most).contains(&named), "{asked} asked of {most}: {refused}");
            assert_eq!(offset(&profile, -named).regions.len(), 1, "what it names fits");
        }
    }
}

/// A half disc of radius 10 with a pocket behind a mouth 0.3 mm wide in its flat side, 0.2 mm
/// larger: the mouth closes, and the corners between the arc and the flat, far from it, stay where
/// the larger circle meets the moved line, as when nothing closes. The new area is that of the
/// circle of radius 10.2 left of x = 0.2 less the pocket 0.2 smaller all round, and no part of it
/// lies outside that circle. The corners had a leg along the arc's tangent, out to (0.2, 10.2).
#[test]
fn a_corner_runs_on_where_a_mouth_elsewhere_closes() {
    let corners =
        [[0.0, -10.0], [0.0, -0.15], [-2.0, -0.15], [-2.0, -5.0], [-7.0, -5.0], [-7.0, 5.0], [-2.0, 5.0], [-2.0, 0.15], [0.0, 0.15], [0.0, 10.0]];
    let at: Vec<Vec2> = corners.iter().map(|p| Vec2::new(p[0], p[1])).collect();
    let mut segs = vec![Seg2::Arc { center: Vec2::ZERO, radius: 10.0, start: 0.5 * PI, sweep: PI }];
    segs.extend(at.windows(2).map(|w| Seg2::Line { a: w[0], b: w[1] }));
    let new = offset(&[Region2 { outer: Loop2 { segs }, holes: Vec::new() }], 0.2);
    assert_eq!((new.regions.len(), new.regions[0].holes.len()), (1, 1), "the mouth is closed");
    let (r, x) = (10.2_f64, 0.2_f64);
    let past_the_middle = x * (r * r - x * x).sqrt() + r * r * (x / r).det_asin();
    let expected = 0.5 * PI * r * r + past_the_middle - 4.6 * 9.6;
    assert!((area(&new) - expected).abs() < 1e-6, "{} != {expected}", area(&new));
    let furthest = new.regions[0].outer.segs.iter().map(|s| s.end().len()).fold(0.0, f64::max);
    assert!(furthest < r + 1e-6, "a corner {furthest} from the arc's centre");
}

/// No distance moves nothing, and one that is not a number or out of range is refused.
#[test]
fn no_distance_moves_nothing() {
    let drawn = [region(rectangle(0.0, 0.0, 10.0, 10.0), vec![circle(5.0, 5.0, 2.0)])];
    let same = offset(&drawn, 0.0);
    assert_eq!((same.regions.as_slice(), same.drawn.len()), (drawn.as_slice(), 0));
    for by in [f64::NAN, f64::INFINITY, 2e9, -2e9] {
        assert!(offset_regions(&drawn, by).is_err(), "{by}");
    }
}

/// A parabola whose tightest radius is 0.5 mm: 0.4 mm into the bend builds, and 0.48, still less
/// than the radius but too near it for the fit, is refused in words that say so.
#[test]
fn an_offset_near_the_radius_of_a_bend_is_refused_for_what_it_is() {
    let at = |x: f64, y: f64| Vec2::new(x, y);
    let bend = Seg2::Cubic { p0: at(-1.0, 1.0), p1: at(-1.0 / 3.0, -1.0 / 3.0), p2: at(1.0 / 3.0, -1.0 / 3.0), p3: at(1.0, 1.0) };
    let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
    let segs = vec![bend, line(at(1.0, 1.0), at(1.0, 3.0)), line(at(1.0, 3.0), at(-1.0, 3.0)), line(at(-1.0, 3.0), at(-1.0, 1.0))];
    let region = [Region2 { outer: Loop2 { segs }, holes: Vec::new() }];
    let new = offset_regions(&region, -0.4).unwrap();
    assert!(new.regions.len() == 1 && new.regions[0].area() < region[0].area());
    let why = offset_regions(&region, -0.48).unwrap_err().to_string();
    assert!(why.contains("95 % of the tightest radius"), "{why}");
}
