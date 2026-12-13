use cad_geom::det::DetMath;
use std::f64::consts::{PI, TAU};

use cad_values::{Loop2, Region2, Vec2, Vec3};
use solidcraft_geom::prelude::*;

use super::*;
use crate::limited::{ACCEPTANCE_STEP, ANGLE_SLACK, chip_thinning, entry_angle, judge_step, plunge_arc, step_for};
use crate::offset::Shape;
use crate::ops::MAX_LEVELS;
use crate::region::{Region, sweep};
use crate::stock::{MAX_INCREMENT_MOVES, Stock};

fn v(x: f64, y: f64) -> Vec2 {
    Vec2::new(x, y)
}

fn polygon(pts: &[(f64, f64)]) -> Region2 {
    Region2 { outer: Loop2::polygon(&pts.iter().map(|p| v(p.0, p.1)).collect::<Vec<_>>()), holes: vec![] }
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Region2 {
    polygon(&[(x0, y0), (x1, y0), (x1, y1), (x0, y1)])
}

fn area(loops: &[Loop2]) -> f64 {
    loops.iter().map(Loop2::signed_area).sum()
}

fn close(a: f64, b: f64, tol: f64) {
    assert!((a - b).abs() <= tol, "{a} is not within {tol} of {b}");
}

/// Every point of the offset loops is `d` from the boundary, and every loop is closed.
fn check_offset(regions: &[Region2], d: f64, loops: &[Loop2]) {
    let shape = Shape::from_regions(regions, 0.01).unwrap();
    for lp in loops {
        assert!(lp.is_closed(1e-3), "open loop");
        for p in lp.polyline(0.001) {
            close(shape.dist(p), d.abs(), 1e-3);
        }
    }
}

fn tool(d: f64) -> Tool {
    Tool::new(1, ToolKind::FlatEndmill, d, 20.0)
}

fn cut(top: f64, bottom: f64, stepdown: f64) -> Cut {
    Cut { heights: Heights { clearance: 10.0, retract: 2.0, top, bottom }, feeds: Feeds { cut: 600.0, plunge: 200.0 }, stepdown }
}

/// A V bit with the longest flute its cone allows at the chosen angle and tip.
fn v_tool(d: f64, angle: f64, tip: f64) -> Tool {
    let mut t = Tool::new(1, ToolKind::VBit, d, (d - tip) / (2.0 * (angle * 0.5).to_radians().det_tan()));
    t.included_angle = Some(angle);
    t.tip_diameter = Some(tip);
    t
}

fn v_params(depth: f64, step: f64) -> VCarveParams {
    VCarveParams { depth_limit: depth, step, tolerance: 0.01, ramp_angle: 0.0 }
}

fn v_cut(depth: f64) -> Cut {
    Cut { heights: Heights { clearance: 10.0, retract: 2.0, top: 0.0, bottom: -depth }, feeds: Feeds { cut: 600.0, plunge: 200.0 }, stepdown: 1.0 }
}

fn cutting_points(path: &Toolpath, below: f64) -> Vec<Vec3> {
    path.points(0.005).into_iter().filter(|(p, cutting)| *cutting && p.z < below).map(|(p, _)| p).collect()
}

/// Distance in XY from `q` to the nearest cut made entirely below `below`.
fn dist_to_cuts(path: &Toolpath, below: f64, q: Vec2) -> f64 {
    let flat = |p: Vec3| Vec3::new(p.x, p.y, 0.0);
    let pts = path.points(0.005);
    pts.windows(2)
        .filter(|w| w[1].1 && w[0].0.z < below && w[1].0.z < below)
        .map(|w| q.extend(0.0).dist_to_segment(flat(w[0].0), flat(w[1].0)))
        .fold(f64::INFINITY, f64::min)
}

#[test]
fn square_offsets_to_a_smaller_square_and_to_a_rounded_larger_one() {
    let r = [rect(0.0, 0.0, 40.0, 30.0)];
    let inner = offset_regions(&r, 5.0, 0.01).unwrap();
    assert_eq!(inner.len(), 1);
    close(area(&inner), 30.0 * 20.0, 1e-6);
    check_offset(&r, 5.0, &inner);
    // Grown by d: area + perimeter × d + π d² (four quarter circles at the corners).
    let outer = offset_regions(&r, -5.0, 0.01).unwrap();
    assert_eq!(outer.len(), 1);
    close(area(&outer), 1200.0 + 140.0 * 5.0 + PI * 25.0, 1e-6);
    check_offset(&r, 5.0, &outer);
}

#[test]
fn inside_corner_of_an_l_shape_is_rounded() {
    // Two 30×10 arms that share a 10×10 square, plus the part of the 5×5 square at the inside
    // corner that is at least 5 from the corner.
    let l = [polygon(&[(0.0, 0.0), (40.0, 0.0), (40.0, 20.0), (20.0, 20.0), (20.0, 40.0), (0.0, 40.0)])];
    let inner = offset_regions(&l, 5.0, 0.01).unwrap();
    assert_eq!(inner.len(), 1);
    close(area(&inner), 500.0 + 25.0 - 25.0 * PI / 4.0, 1e-6);
    check_offset(&l, 5.0, &inner);
}

#[test]
fn circles_and_holes_offset_exactly() {
    let disc = [Region2 { outer: Loop2::circle(v(3.0, -2.0), 10.0), holes: vec![] }];
    close(area(&offset_regions(&disc, 3.0, 0.01).unwrap()), 49.0 * PI, 1e-6);
    close(area(&offset_regions(&disc, -3.0, 0.01).unwrap()), 169.0 * PI, 1e-6);
    // A hole grows as its region shrinks.
    let plate = [Region2 { outer: rect(0.0, 0.0, 40.0, 40.0).outer, holes: vec![Loop2::circle(v(20.0, 20.0), 5.0).reversed()] }];
    let inner = offset_regions(&plate, 3.0, 0.01).unwrap();
    assert_eq!(inner.len(), 2);
    close(area(&inner), 34.0 * 34.0 - 64.0 * PI, 1e-6);
    check_offset(&plate, 3.0, &inner);
    // Hole loops given counter-clockwise are turned round.
    let ccw_hole = [Region2 { outer: rect(0.0, 0.0, 40.0, 40.0).outer, holes: vec![Loop2::circle(v(20.0, 20.0), 5.0)] }];
    close(area(&offset_regions(&ccw_hole, 3.0, 0.01).unwrap()), 34.0 * 34.0 - 64.0 * PI, 1e-6);
}

#[test]
fn narrow_neck_splits_the_offset_and_a_small_region_vanishes() {
    let dumbbell = [polygon(&[
        (0.0, 0.0),
        (20.0, 0.0),
        (20.0, 8.0),
        (30.0, 8.0),
        (30.0, 0.0),
        (50.0, 0.0),
        (50.0, 20.0),
        (30.0, 20.0),
        (30.0, 12.0),
        (20.0, 12.0),
        (20.0, 20.0),
        (0.0, 20.0),
    ])];
    let inner = offset_regions(&dumbbell, 3.0, 0.01).unwrap();
    assert_eq!(inner.len(), 2, "the 4 mm neck is too narrow for a 3 mm offset");
    check_offset(&dumbbell, 3.0, &inner);
    for lp in &inner {
        // A 14×14 square plus a small bulge towards the neck.
        let a = lp.signed_area();
        assert!(a > 196.0 && a < 200.0, "{a}");
    }
    // At 1.5 the neck stays open.
    assert_eq!(offset_regions(&dumbbell, 1.5, 0.01).unwrap().len(), 1);
    assert!(offset_regions(&[rect(0.0, 0.0, 10.0, 10.0)], 6.0, 0.01).unwrap().is_empty());
}

#[test]
fn polygon_with_many_shallow_corners_offsets_to_one_loop() {
    // A regular 720-gon: neighbouring sides turn by half a degree.
    let (n, radius) = (720usize, 25.0);
    let pts: Vec<(f64, f64)> =
        (0..n).map(|i| (radius * (i as f64 * 2.0 * PI / n as f64).det_cos(), radius * (i as f64 * 2.0 * PI / n as f64).det_sin())).collect();
    let gon = [polygon(&pts)];
    let half = PI / n as f64;
    let (apothem, perimeter) = (radius * half.det_cos(), 2.0 * n as f64 * radius * half.det_sin());
    let inner = offset_regions(&gon, 4.0, 0.01).unwrap();
    assert_eq!(inner.len(), 1);
    close(area(&inner), n as f64 * (apothem - 4.0).det_powi(2) * half.det_tan(), 1e-3);
    let outer = offset_regions(&gon, -4.0, 0.01).unwrap();
    assert_eq!(outer.len(), 1);
    close(area(&outer), n as f64 * apothem.det_powi(2) * half.det_tan() + perimeter * 4.0 + PI * 16.0, 1e-3);
}

#[test]
fn pocket_stays_inside_the_walls_and_clears_everything_the_tool_can_reach() {
    let regions = [rect(0.0, 0.0, 40.0, 30.0)];
    let params = PocketParams { stepover: 2.5, climb: true, stock_to_leave: 0.0, tolerance: 0.01, ramp_angle: 0.0 };
    let path = pocket(&regions, &tool(6.0), &params, &cut(0.0, -5.0, 2.0)).unwrap();
    let stats = path.stats();
    assert_eq!(stats.lowest_z, Some(-5.0));
    // Three passes of 5/3 mm.
    let mut levels: Vec<i64> = cutting_points(&path, 0.0).iter().map(|p| (p.z * 1e6).round() as i64).collect();
    levels.sort();
    levels.dedup();
    assert!(levels.len() >= 3 && levels.contains(&-5_000_000) && levels.contains(&-1_666_667), "{levels:?}");
    for p in cutting_points(&path, 0.0) {
        assert!(p.x >= 3.0 - 1e-6 && p.x <= 37.0 + 1e-6 && p.y >= 3.0 - 1e-6 && p.y <= 27.0 + 1e-6, "gouge at {p:?}");
    }
    for i in 0..=34 {
        for j in 0..=24 {
            let q = v(3.0 + i as f64, 3.0 + j as f64);
            let d = dist_to_cuts(&path, -5.0 + 1e-6, q);
            assert!(d <= 3.0 + 0.01, "{q:?} is {d} from the nearest pass");
        }
    }
}

#[test]
fn pocket_goes_round_an_island() {
    let island = Loop2::circle(v(30.0, 20.0), 5.0);
    let regions = [Region2 { outer: rect(0.0, 0.0, 60.0, 40.0).outer, holes: vec![island] }];
    let params = PocketParams { stepover: 3.0, climb: false, stock_to_leave: 0.5, tolerance: 0.01, ramp_angle: 0.0 };
    let path = pocket(&regions, &tool(6.0), &params, &cut(0.0, -2.0, 2.0)).unwrap();
    let shape = Shape::from_regions(&regions, 0.01).unwrap();
    let pts = cutting_points(&path, 0.0);
    for p in &pts {
        // Tool radius 3 plus 0.5 left on the walls.
        assert!(shape.clear(v(p.x, p.y), 3.5 - 1e-4), "gouge at {p:?}");
    }
    for i in 0..=60 {
        for j in 0..=40 {
            let q = v(i as f64, j as f64);
            if shape.clear(q, 3.5 + 1e-3) {
                let d = dist_to_cuts(&path, 0.0, q);
                assert!(d <= 3.0 + 0.01, "{q:?} is {d} from the nearest pass");
            }
        }
    }
}

#[test]
fn contour_runs_round_the_part_with_the_wall_on_the_chosen_side() {
    let regions = [rect(0.0, 0.0, 40.0, 30.0)];
    let c = cut(0.0, -6.0, 3.0);
    let run = |climb: bool| {
        let params = ContourParams { side: Side::Outside, climb, stock_to_leave: 0.0, tolerance: 0.01, ramp_angle: 0.0 };
        contour(&regions, &tool(6.0), &params, &c).unwrap()
    };
    let climb = run(true);
    // Two passes round the rounded rectangle 3 mm outside the part, and 8 mm of plunging
    // (retract 2 → −3 → −6).
    close(climb.stats().cut_length, 2.0 * (140.0 + 6.0 * PI) + 8.0, 1e-6);
    close(climb.stats().cut_minutes, 2.0 * (140.0 + 6.0 * PI) / 600.0 + 8.0 / 200.0, 1e-9);
    let turns = |path: &Toolpath| {
        let pts = cutting_points(path, -5.9);
        pts.iter().zip(pts.iter().cycle().skip(1)).map(|(a, b)| a.x * b.y - a.y * b.x).sum::<f64>()
    };
    // Climb round the outside of a part is clockwise (wall on the right of travel).
    assert!(turns(&climb) < 0.0);
    assert!(turns(&run(false)) > 0.0);
    for p in cutting_points(&climb, 0.0) {
        let outside = (p.x.clamp(0.0, 40.0) - p.x).det_hypot(p.y.clamp(0.0, 30.0) - p.y);
        close(outside, 3.0, 1e-6);
    }
    // Inside an opening the tool must fit.
    let inside = ContourParams { side: Side::Inside, climb: true, stock_to_leave: 0.0, tolerance: 0.01, ramp_angle: 0.0 };
    assert!(contour(&[rect(0.0, 0.0, 5.0, 5.0)], &tool(6.0), &inside, &c).is_err());
    let inner = contour(&regions, &tool(6.0), &inside, &c).unwrap();
    close(inner.stats().cut_length, 2.0 * 2.0 * (34.0 + 24.0) + 8.0, 1e-6);
    // Climb inside an opening is counter-clockwise.
    assert!(turns(&inner) > 0.0);
}

/// The steepest descent of a cutting move (radians), and whether any goes straight down below `top`.
fn steepest(path: &Toolpath, top: f64) -> (f64, bool) {
    let pts = path.points(0.002);
    let (mut angle, mut plunges) = (0.0f64, false);
    for w in pts.windows(2) {
        let (a, b) = (w[0].0, w[1].0);
        if !w[1].1 || b.z >= a.z - 1e-9 || a.z > top + 1e-9 {
            continue;
        }
        let run = (b.x - a.x).det_hypot(b.y - a.y);
        plunges |= run < 1e-9;
        angle = angle.max((a.z - b.z).det_atan2(run));
    }
    (angle, plunges)
}

#[test]
fn ramps_replace_plunges_into_material() {
    let ramp = 3.0f64.to_radians();
    let regions = [rect(0.0, 0.0, 40.0, 30.0)];
    // Round the part: each pass ramps once round the 140 + 6π loop, then cuts it flat.
    let c = cut(0.0, -6.0, 3.0);
    let params = ContourParams { side: Side::Outside, climb: true, stock_to_leave: 0.0, tolerance: 0.01, ramp_angle: ramp };
    let path = contour(&regions, &tool(6.0), &params, &c).unwrap();
    let lap = 140.0 + 6.0 * PI;
    close(path.stats().cut_length, 2.0 * (lap.det_hypot(3.0) + lap) + 2.0, 1e-6);
    let (angle, plunges) = steepest(&path, 0.0);
    assert!(!plunges && angle <= ramp + 1e-6 && angle > 0.01, "{angle} {plunges}");
    assert_eq!(path.stats().lowest_z, Some(-6.0));

    // In a pocket the first ring is short, so the ramp goes round it several times.
    let params = PocketParams { stepover: 2.5, climb: true, stock_to_leave: 0.0, tolerance: 0.01, ramp_angle: ramp };
    let path = pocket(&regions, &tool(6.0), &params, &cut(0.0, -5.0, 2.5)).unwrap();
    let (angle, plunges) = steepest(&path, 0.0);
    assert!(!plunges && angle <= ramp + 1e-6 && angle > 0.01, "{angle} {plunges}");
    assert_eq!(path.stats().lowest_z, Some(-5.0));
    for p in cutting_points(&path, 0.0) {
        assert!(p.x >= 3.0 - 1e-6 && p.x <= 37.0 + 1e-6 && p.y >= 3.0 - 1e-6 && p.y <= 27.0 + 1e-6, "gouge at {p:?}");
    }
    // The floor is still cleared: the flat pass follows the ramp.
    for i in 0..=34 {
        for j in 0..=24 {
            let q = v(3.0 + i as f64, 3.0 + j as f64);
            assert!(dist_to_cuts(&path, -5.0 + 1e-6, q) <= 3.0 + 0.01, "{q:?}");
        }
    }
    // A ring too short to ramp along is plunged into rather than refused.
    let tight = pocket(&[rect(0.0, 0.0, 6.004, 6.004)], &tool(6.0), &params, &cut(0.0, -5.0, 2.5)).unwrap();
    assert_eq!(tight.stats().lowest_z, Some(-5.0));
    assert!(steepest(&tight, 0.0).1);
    assert!(pocket(&regions, &tool(6.0), &PocketParams { ramp_angle: 2.0, ..params }, &c).is_err());
}

#[test]
fn face_cuts_over_the_boundary_or_stays_inside_it() {
    let c =
        Cut { heights: Heights { clearance: 10.0, retract: 3.0, top: 1.0, bottom: 0.0 }, feeds: Feeds { cut: 800.0, plunge: 300.0 }, stepdown: 1.0 };
    let span = |path: &Toolpath| {
        let pts = cutting_points(path, 0.5);
        pts.iter().fold((v(f64::INFINITY, f64::INFINITY), v(f64::NEG_INFINITY, f64::NEG_INFINITY)), |m, p| {
            (v(m.0.x.min(p.x), m.0.y.min(p.y)), v(m.1.x.max(p.x), m.1.y.max(p.y)))
        })
    };
    // Over by the tool's radius: the centre runs from 10 before the 100 × 50 area to 10 past it,
    // in passes from Y 0 to Y 50: ceil(50/15) + 1 = 5 of them 12.5 apart, 120 long, and one 3 mm plunge.
    let over = FaceParams { stepover: 15.0, inside: false, margin: 10.0 };
    let path = face(v(0.0, 0.0), v(100.0, 50.0), &tool(20.0), &over, &c).unwrap();
    close(path.stats().cut_length, 5.0 * 120.0 + 4.0 * 12.5 + 3.0, 1e-9);
    assert_eq!((span(&path), path.stats().lowest_z), ((v(-10.0, 0.0), v(110.0, 50.0)), Some(0.0)));
    // Over by nothing: the area itself is cut whole, the tool's nose a radius past its ends.
    let path = face(v(0.0, 0.0), v(100.0, 50.0), &tool(20.0), &FaceParams { margin: 0.0, ..over }, &c).unwrap();
    assert_eq!(span(&path), (v(0.0, 10.0), v(100.0, 40.0)));
    // Inside by 2: the tool's edge stays 2 from the boundary all round.
    let inside = FaceParams { stepover: 15.0, inside: true, margin: 2.0 };
    let path = face(v(0.0, 0.0), v(100.0, 50.0), &tool(20.0), &inside, &c).unwrap();
    assert_eq!(span(&path), (v(12.0, 12.0), v(88.0, 38.0)));
    // An area narrower than the tool is one pass down its middle; inside, the tool must fit.
    let path = face(v(0.0, 0.0), v(100.0, 10.0), &tool(20.0), &FaceParams { margin: 0.0, ..over }, &c).unwrap();
    assert_eq!(span(&path), (v(0.0, 5.0), v(100.0, 5.0)));
    assert!(face(v(0.0, 0.0), v(100.0, 10.0), &tool(20.0), &inside, &c).is_err());
    assert!(face(v(0.0, 0.0), v(100.0, 50.0), &tool(20.0), &FaceParams { stepover: 25.0, ..over }, &c).is_err(), "stepover above the tool diameter");
    assert!(face(v(0.0, 0.0), v(100.0, 50.0), &tool(20.0), &FaceParams { margin: -1.0, ..over }, &c).is_err());
}

#[test]
fn pocket_with_passes_up_to_a_diameter_apart_still_clears_the_middle() {
    // A 40 × 30 pocket, a 6 mm tool, passes 5 apart: rings 3, 8 and 13 from the walls. The last
    // leaves a strip down the middle (15 from the long walls) more than a radius from it.
    let regions = [rect(0.0, 0.0, 40.0, 30.0)];
    for (stepover, name) in [(5.0, "wide"), (6.0, "a diameter"), (4.0, "moderate")] {
        let params = PocketParams { stepover, climb: true, stock_to_leave: 0.0, tolerance: 0.01, ramp_angle: 0.0 };
        let path = pocket(&regions, &tool(6.0), &params, &cut(0.0, -2.0, 2.0)).unwrap();
        for p in cutting_points(&path, 0.0) {
            assert!(p.x >= 3.0 - 1e-6 && p.x <= 37.0 + 1e-6 && p.y >= 3.0 - 1e-6 && p.y <= 27.0 + 1e-6, "{name}: gouge at {p:?}");
        }
        for i in 0..=68 {
            for j in 0..=48 {
                let q = v(3.0 + i as f64 * 0.5, 3.0 + j as f64 * 0.5);
                let d = dist_to_cuts(&path, -2.0 + 1e-6, q);
                assert!(d <= 3.0 + 0.01, "{name}: {q:?} is {d} from the nearest pass");
            }
        }
    }
    // Two rooms joined by a wide door, one room narrower: each is cleared to its own middle, round an island too.
    let rooms = Region2 {
        outer: polygon(&[(0.0, 0.0), (30.0, 0.0), (30.0, 8.0), (60.0, 8.0), (60.0, 26.0), (30.0, 26.0), (30.0, 40.0), (0.0, 40.0)]).outer,
        holes: vec![Loop2::circle(v(15.0, 20.0), 4.0)],
    };
    let params = PocketParams { stepover: 5.5, climb: true, stock_to_leave: 0.0, tolerance: 0.01, ramp_angle: 0.0 };
    let path = pocket(std::slice::from_ref(&rooms), &tool(6.0), &params, &cut(0.0, -2.0, 2.0)).unwrap();
    let shape = Shape::from_regions(std::slice::from_ref(&rooms), 0.01).unwrap();
    for p in cutting_points(&path, 0.0) {
        assert!(shape.clear(v(p.x, p.y), 3.0 - 1e-4), "gouge at {p:?}");
    }
    for i in 0..=120 {
        for j in 0..=80 {
            let q = v(i as f64 * 0.5, j as f64 * 0.5);
            if shape.clear(q, 3.0 + 1e-3) {
                let d = dist_to_cuts(&path, -2.0 + 1e-6, q);
                assert!(d <= 3.0 + 0.01, "{q:?} is {d} from the nearest pass");
            }
        }
    }
    let too_wide = PocketParams { stepover: 6.5, ..params };
    assert!(pocket(&regions, &tool(6.0), &too_wide, &cut(0.0, -2.0, 2.0)).is_err(), "passes more than a diameter apart");
}

#[test]
fn drill_pecks_and_dwells() {
    let params = DrillParams { peck: Some(4.0), dwell: 0.5 };
    let t = Tool::new(3, ToolKind::Drill, 5.0, 40.0);
    let path = drill(&[v(10.0, 10.0), v(30.0, 10.0)], &t, &params, &cut(0.0, -10.0, 1.0)).unwrap();
    // Three pecks of 10/3: from the retract height 2 to −3.333, then twice from 0.5 above the
    // last depth: 5.333 + 3.833 + 3.833 = 13 mm per hole.
    close(path.stats().cut_length, 26.0, 1e-9);
    close(path.stats().cut_minutes, 26.0 / 200.0 + 2.0 * 0.5 / 60.0, 1e-12);
    assert_eq!(path.stats().lowest_z, Some(-10.0));
    let single = drill(&[v(0.0, 0.0)], &t, &DrillParams { peck: None, dwell: 0.0 }, &cut(0.0, -10.0, 1.0)).unwrap();
    close(single.stats().cut_length, 12.0, 1e-12);
}

fn drill_program() -> Program {
    let t = Tool::new(3, ToolKind::Drill, 5.0, 40.0);
    let path = drill(&[v(10.0, 10.0), v(30.5, 10.0)], &t, &DrillParams { peck: None, dwell: 0.25 }, &cut(0.0, -10.0, 1.0)).unwrap();
    Program {
        name: "Bracket (rev 2)".into(),
        operations: vec![Operation { name: "Drill".into(), tool: t, spindle_rpm: 3000.0, coolant: true, path }],
    }
}

#[test]
fn rs274_program_text() {
    let text = emit(&drill_program(), &Post::rs274()).unwrap();
    let expected = "\
(Bracket rev 2)
G17 G21 G40 G49 G54 G80 G90 G94
(Drill: T3 D5 drill)
M5
T3 M6
G43 H3
S3000 M3
M8
G0 X10 Y10
G0 Z10
G0 Z2
G1 Z-10 F200
G4 P0.25
G0 Z10
G0 X30.5
G0 Z2
G1 Z-10
G4 P0.25
G0 Z10
M9
M5
M30
";
    assert_eq!(text, expected);
}

#[test]
fn lnc_program_text() {
    // As the Advantech-LNC milling programming manual writes programs: every coordinate and
    // feed with a decimal point, `G04 X` in seconds, no `G21` (it resets the coordinate systems).
    let text = emit(&drill_program(), &Post::lnc()).unwrap();
    let expected = "\
(Bracket rev 2)
G17 G40 G80 G90 G94
(Drill: T3 D5 drill)
M03 S3000
M08
G00 X10. Y10.
G00 Z10.
G00 Z2.
G01 Z-10. F200.
G04 X0.25
G00 Z10.
G00 X30.5
G00 Z2.
G01 Z-10.
G04 X0.25
G00 Z10.
M09
M05
M30
";
    assert_eq!(text, expected);
    assert!(!text.contains("G21") && !text.contains("G43") && !text.contains("M06") && !text.contains("G54"));
    let back = Toolpath { moves: parse(&text).unwrap() };
    close(back.stats().cut_length, 24.0, 1e-9);
    close(back.stats().cut_minutes, 24.0 / 200.0 + 2.0 * 0.25 / 60.0, 1e-9);

    // With a tool changer: the tool call and its length offset, in G54.
    let atc = emit(&drill_program(), &Post::lnc_atc()).unwrap();
    assert!(atc.contains("G17 G40 G49 G80 G90 G94 G54\n") && atc.contains("M05\nT3 M06\nG43 H3\nM03 S3000\n"), "{atc}");

    // A ramped pocket: flat arcs stay arcs with decimal points, the ramp's helical arcs become lines.
    let island = Loop2::circle(v(30.0, 20.0), 5.0);
    let regions = [Region2 { outer: rect(0.0, 0.0, 60.0, 40.0).outer, holes: vec![island] }];
    let params = PocketParams { stepover: 3.0, climb: true, stock_to_leave: 0.0, tolerance: 0.01, ramp_angle: 3.0f64.to_radians() };
    let path = pocket(&regions, &tool(6.0), &params, &cut(0.0, -4.0, 2.0)).unwrap();
    assert!(
        path.moves.windows(2).any(|w| matches!((w[0].target(), w[1]), (Some(a), Move::Arc { to, .. }) if (a.z - to.z).abs() > 1e-9)),
        "the ramp has helical arcs"
    );
    let program = Program {
        name: "p".into(),
        operations: vec![Operation { name: "Pocket".into(), tool: tool(6.0), spindle_rpm: 12000.0, coolant: false, path: path.clone() }],
    };
    let text = emit(&program, &Post::lnc()).unwrap();
    let mut z = String::new();
    for line in text.lines() {
        let arc = line.starts_with("G02 ") || line.starts_with("G03 ");
        assert!(!(arc && line.contains(" Z")), "helical arc: {line}");
        // Every coordinate, centre and feed has its decimal point.
        for word in line.split(' ').filter(|w| w.starts_with(['X', 'Y', 'Z', 'I', 'J', 'F'])) {
            assert!(word.contains('.'), "{word} in {line}");
        }
        if let Some(w) = line.split(' ').find(|w| w.starts_with('Z')) {
            z = w.to_string();
        }
    }
    assert!(text.contains("G02 ") || text.contains("G03 "));
    assert!(!z.is_empty());
    let back = Toolpath { moves: parse(&text).unwrap() };
    verify(&back, &cut(0.0, -4.0, 2.0).heights).unwrap();
    close(path.stats().cut_length, back.stats().cut_length, 0.5);
    assert_eq!(back.stats().lowest_z, Some(-4.0));
}

#[test]
fn grbl_stops_for_a_manual_tool_change_and_inches_are_converted() {
    let mut program = drill_program();
    let mut second = program.operations[0].clone();
    second.tool.number = 4;
    second.coolant = false;
    program.operations.push(second);
    let text = emit(&program, &Post::grbl()).unwrap();
    assert!(!text.contains("M6") && !text.contains("G43"), "{text}");
    assert_eq!(text.matches("M0\n").count(), 1, "one stop, before the second tool:\n{text}");
    assert_eq!(text.matches("S3000 M3").count(), 2, "the spindle restarts after the tool change");
    let mut inch = Post::rs274();
    inch.units = Units::Inch;
    inch.line_numbers = Some(LineNumbers { start: 10, step: 10 });
    let text = emit(&drill_program(), &inch).unwrap();
    assert!(text.contains("N10 G17 G20"), "{text}");
    // 30.5 mm = 1.2008 in; 200 mm/min = 7.9 in/min.
    assert!(text.contains(" X1.2008\n") && text.contains(" F7.9\n"), "{text}");
    // Read back, it is the same path in millimetres.
    let back = Toolpath { moves: parse(&text).unwrap() };
    close(back.stats().cut_length, 24.0, 0.01);
}

#[test]
fn written_program_reads_back_as_the_same_path() {
    let island = Loop2::circle(v(30.0, 20.0), 5.0);
    let regions = [Region2 { outer: rect(0.0, 0.0, 60.0, 40.0).outer, holes: vec![island] }];
    let params = PocketParams { stepover: 3.0, climb: true, stock_to_leave: 0.0, tolerance: 0.01, ramp_angle: 0.0 };
    let path = pocket(&regions, &tool(6.0), &params, &cut(0.0, -4.0, 2.0)).unwrap();
    let program = Program {
        name: "p".into(),
        operations: vec![Operation { name: "Pocket".into(), tool: tool(6.0), spindle_rpm: 12000.0, coolant: false, path: path.clone() }],
    };
    for arcs in [true, false] {
        let mut post = Post::rs274();
        post.arcs = arcs;
        let text = emit(&program, &post).unwrap();
        assert_eq!(text.contains("G2 ") || text.contains("G3 "), arcs);
        let back = Toolpath { moves: parse(&text).unwrap() };
        verify(&back, &cut(0.0, -4.0, 2.0).heights).unwrap();
        let (a, b) = (path.stats(), back.stats());
        // Coordinates are written to 0.0001 mm.
        close(a.cut_length, b.cut_length, 0.2);
        close(a.rapid_length, b.rapid_length, 0.2);
        assert_eq!(a.lowest_z, b.lowest_z);
        // Every point of the path as read is on the path as planned.
        let planned: Vec<Vec3> = path.points(0.002).into_iter().map(|(p, _)| p).collect();
        for (p, _) in back.points(0.002) {
            let d = planned.windows(2).map(|w| p.dist_to_segment(w[0], w[1])).fold(f64::INFINITY, f64::min);
            assert!(d < 0.02, "{p:?} is {d} off the planned path");
        }
    }
}

#[test]
fn arc_too_short_to_write_is_never_a_full_circle() {
    // 0.00002 mm of arc: its end is written the same as its start.
    let moves = vec![
        Move::Rapid { to: Vec3::new(10.0, 0.0, 5.0) },
        Move::Feed { to: Vec3::new(10.0, 0.0, -1.0), feed: 100.0 },
        Move::Arc { to: Vec3::new(10.0, 0.00002, -1.0), center: v(0.0, 0.0), ccw: true, feed: 100.0 },
    ];
    let program = Program {
        name: "p".into(),
        operations: vec![Operation { name: "o".into(), tool: tool(6.0), spindle_rpm: 1000.0, coolant: false, path: Toolpath { moves } }],
    };
    let text = emit(&program, &Post::rs274()).unwrap();
    assert!(!text.contains("G2 ") && !text.contains("G3 "), "{text}");
}

#[test]
fn verify_refuses_unsafe_paths() {
    let h = cut(0.0, -5.0, 1.0).heights;
    let at = |x: f64, z: f64| Vec3::new(x, 0.0, z);
    let unsafe_paths = [
        // Starts below the clearance height.
        vec![Move::Rapid { to: at(0.0, 1.0) }],
        // Starts with a cut.
        vec![Move::Feed { to: at(0.0, 10.0), feed: 100.0 }],
        // Rapid down into uncut material.
        vec![Move::Rapid { to: at(0.0, 10.0) }, Move::Rapid { to: at(0.0, -1.0) }],
        // Sideways rapid below the retract height.
        vec![Move::Rapid { to: at(0.0, 10.0) }, Move::Feed { to: at(0.0, -1.0), feed: 100.0 }, Move::Rapid { to: at(5.0, -1.0) }],
        // Below the bottom.
        vec![Move::Rapid { to: at(0.0, 10.0) }, Move::Feed { to: at(0.0, -5.1), feed: 100.0 }],
        // No feed.
        vec![Move::Rapid { to: at(0.0, 10.0) }, Move::Feed { to: at(0.0, -1.0), feed: 0.0 }],
        // Not a number.
        vec![Move::Rapid { to: at(f64::NAN, 10.0) }],
        // An arc whose ends are at different radii.
        vec![Move::Rapid { to: at(5.0, 10.0) }, Move::Arc { to: at(-7.0, 10.0), center: v(0.0, 0.0), ccw: true, feed: 100.0 }],
    ];
    for moves in unsafe_paths {
        assert!(matches!(verify(&Toolpath { moves: moves.clone() }, &h), Err(CamError::Unsafe(_))), "{moves:?}");
    }
    // A drill returning into its own hole is fine.
    let ok = vec![
        Move::Rapid { to: at(0.0, 10.0) },
        Move::Feed { to: at(0.0, -3.0), feed: 100.0 },
        Move::Rapid { to: at(0.0, 2.0) },
        Move::Rapid { to: at(0.0, -2.5) },
        Move::Feed { to: at(0.0, -5.0), feed: 100.0 },
    ];
    verify(&Toolpath { moves: ok }, &h).unwrap();
}

#[test]
fn hostile_values_are_errors_never_panics() {
    let bad = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.0, -1.0, 1e300, -1e300, 1e-300, f64::MIN_POSITIVE];
    let regions = [rect(0.0, 0.0, 40.0, 30.0)];
    let good_cut = cut(0.0, -5.0, 2.0);
    for &b in &bad {
        let _ = offset_regions(&regions, b, 0.01);
        let _ = offset_regions(&regions, 1.0, b);
        let _ = offset_regions(&[rect(0.0, 0.0, b, b)], 1.0, 0.01);
        let _ = offset_regions(&[Region2 { outer: Loop2::circle(v(b, b), b), holes: vec![Loop2::circle(v(0.0, b), b)] }], b, 0.01);
        let t = Tool::new(1, ToolKind::FlatEndmill, b, b);
        let pocket_params = PocketParams { stepover: b, climb: true, stock_to_leave: b, tolerance: b, ramp_angle: b };
        let contour_params = ContourParams { side: Side::Outside, climb: true, stock_to_leave: b, tolerance: b, ramp_angle: b };
        let bad_cut = Cut { heights: Heights { clearance: b, retract: b, top: b, bottom: -b }, feeds: Feeds { cut: b, plunge: b }, stepdown: b };
        for c in [good_cut, bad_cut, Cut { stepdown: b, ..good_cut }] {
            for tl in [&t, &tool(6.0)] {
                let _ = pocket(&regions, tl, &pocket_params, &c);
                let _ = pocket(&regions, tl, &PocketParams { stepover: 2.0, climb: true, stock_to_leave: 0.0, tolerance: 0.01, ramp_angle: 0.0 }, &c);
                let _ = contour(&regions, tl, &contour_params, &c);
                let _ = face(v(0.0, b), v(b, 10.0), tl, &FaceParams { stepover: b, inside: false, margin: b }, &c);
                let _ = face(v(0.0, 0.0), v(10.0, 10.0), tl, &FaceParams { stepover: 2.0, inside: true, margin: b }, &c);
                let _ = drill(&[v(b, 0.0)], tl, &DrillParams { peck: Some(b), dwell: b }, &c);
                let _ = drill(&[v(1.0, 0.0)], tl, &DrillParams { peck: Some(b), dwell: 0.0 }, &c);
            }
        }
        let moves = vec![
            Move::Rapid { to: Vec3::new(b, b, b) },
            Move::Arc { to: Vec3::new(b, 0.0, b), center: v(b, b), ccw: true, feed: b },
            Move::Dwell { seconds: b },
        ];
        let path = Toolpath { moves };
        let _ = path.stats();
        let _ = path.points(b);
        let _ = verify(&path, &good_cut.heights);
        let program =
            Program { name: "x".into(), operations: vec![Operation { name: "o".into(), tool: tool(6.0), spindle_rpm: b, coolant: false, path }] };
        let _ = emit(&program, &Post::rs274());
    }
    // Things that must be refused outright.
    assert!(
        pocket(&regions, &tool(6.0), &PocketParams { stepover: 1e-9, climb: true, stock_to_leave: 0.0, tolerance: 0.01, ramp_angle: 0.0 }, &good_cut)
            .is_err()
    );
    assert!(
        pocket(&regions, &tool(60.0), &PocketParams { stepover: 2.0, climb: true, stock_to_leave: 0.0, tolerance: 0.01, ramp_angle: 0.0 }, &good_cut)
            .is_err()
    );
    assert!(
        pocket(&[], &tool(6.0), &PocketParams { stepover: 2.0, climb: true, stock_to_leave: 0.0, tolerance: 0.01, ramp_angle: 0.0 }, &good_cut)
            .is_err()
    );
    assert!(drill(&[], &tool(6.0), &DrillParams { peck: None, dwell: 0.0 }, &good_cut).is_err());
    let open = Region2 { outer: Loop2 { segs: rect(0.0, 0.0, 10.0, 10.0).outer.segs.into_iter().take(3).collect() }, holes: vec![] };
    assert!(offset_regions(&[open], 1.0, 0.01).is_err());
    assert!(emit(&Program::default(), &Post::rs274()).is_err());
}

#[test]
fn simulation_removes_what_the_tool_sweeps() {
    let regions = [rect(10.0, 10.0, 50.0, 40.0)];
    let c = cut(0.0, -5.0, 2.5);
    let block = || HeightField::block(Vec3::new(0.0, 0.0, -10.0), Vec3::new(60.0, 50.0, 0.0), 0.25).unwrap();
    // The pocket as modelled: a 40 × 30 opening 5 deep in a 60 × 50 × 10 block.
    let mut part = block();
    for j in 0..part.ny {
        for i in 0..part.nx {
            let p = part.centre(i, j);
            if p.x > 10.0 && p.x < 50.0 && p.y > 10.0 && p.y < 40.0 {
                part.z[j * part.nx + i] = -5.0;
            }
        }
    }
    for ramp in [0.0, 3.0f64.to_radians()] {
        let params = PocketParams { stepover: 2.5, climb: true, stock_to_leave: 0.0, tolerance: 0.01, ramp_angle: ramp };
        let path = pocket(&regions, &tool(6.0), &params, &c).unwrap();
        let mut stock = block();
        let report = simulate(&mut stock, &path, &tool(6.0)).unwrap();
        // Everything but the four corners the round tool cannot reach: (4 − π) r² of area.
        let swept = (1200.0 - (4.0 - PI) * 9.0) * 5.0;
        close(report.removed_volume, swept, swept * 0.01);
        close(block().volume() - stock.volume(), report.removed_volume, 1e-6);
        assert_eq!(report.rapid_collisions, 0);
        // Never more than a pass deep.
        close(report.max_engagement, 2.5, 1e-6);
        let against = compare(&stock, &part).unwrap();
        assert_eq!((against.max_gouge, against.gouge_area), (0.0, 0.0));
        // The corners keep their full 5 mm.
        close(against.max_leftover, 5.0, 1e-6);
        // At most the corners' volume; less by the one-column band the comparison forgives.
        let corners = (4.0 - PI) * 9.0 * 5.0;
        assert!(against.leftover_volume > corners * 0.3 && against.leftover_volume <= corners, "{}", against.leftover_volume);
    }
    // A pocket cut 1 mm too deep is a 1 mm gouge over its floor.
    let params = PocketParams { stepover: 2.5, climb: true, stock_to_leave: 0.0, tolerance: 0.01, ramp_angle: 0.0 };
    let deep = pocket(&regions, &tool(6.0), &params, &cut(0.0, -6.0, 3.0)).unwrap();
    let mut stock = block();
    simulate(&mut stock, &deep, &tool(6.0)).unwrap();
    let against = compare(&stock, &part).unwrap();
    close(against.max_gouge, 1.0, 1e-9);
    close(against.gouge_area, 1200.0 - (4.0 - PI) * 9.0, 30.0);
}

#[test]
fn simulation_knows_tool_shapes_and_rapids_through_material() {
    let block = || HeightField::block(Vec3::new(-10.0, -10.0, -20.0), Vec3::new(10.0, 10.0, 0.0), 0.1).unwrap();
    let down =
        |z: f64| Toolpath { moves: vec![Move::Rapid { to: Vec3::new(0.0, 0.0, 5.0) }, Move::Feed { to: Vec3::new(0.0, 0.0, z), feed: 100.0 }] };
    let volume = |kind: ToolKind| {
        let mut stock = block();
        simulate(&mut stock, &down(-8.0), &Tool::new(1, kind, 6.0, 20.0)).unwrap().removed_volume
    };
    // 6 mm tools 8 mm down: a cylinder; a cylinder less the gap round a hemisphere (π r³ / 3);
    // a cylinder less the gap round a 118° point (two thirds of π r² × the point's height).
    let cylinder = PI * 9.0 * 8.0;
    close(volume(ToolKind::FlatEndmill), cylinder, cylinder * 0.01);
    close(volume(ToolKind::BallEndmill), cylinder - PI * 27.0 / 3.0, cylinder * 0.01);
    let point = 3.0 / 59.0f64.to_radians().det_tan();
    close(volume(ToolKind::Drill), cylinder - PI * 9.0 * point * 2.0 / 3.0, cylinder * 0.01);
    // A rapid across the top of the block is fine; one below the top is a collision and cuts nothing.
    let across = |z: f64| Toolpath { moves: vec![Move::Rapid { to: Vec3::new(-20.0, 0.0, z) }, Move::Rapid { to: Vec3::new(20.0, 0.0, z) }] };
    let mut stock = block();
    assert_eq!(simulate(&mut stock, &across(0.0), &tool(6.0)).unwrap().rapid_collisions, 0);
    let hit = simulate(&mut stock, &across(-1.0), &tool(6.0)).unwrap();
    assert_eq!((hit.rapid_collisions, hit.removed_volume), (1, 0.0));
    assert_eq!(stock, block());
    // Nothing is cut below the stock's floor, and sizes that cannot be simulated are refused.
    let mut stock = block();
    close(simulate(&mut stock, &down(-50.0), &tool(6.0)).unwrap().max_engagement, 20.0, 1e-9);
    for bad in [f64::NAN, 0.0, -1.0, 1e-9, f64::INFINITY] {
        assert!(HeightField::block(Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, 100.0, 10.0), bad).is_err(), "{bad}");
        let _ = HeightField::block(Vec3::new(0.0, 0.0, 0.0), Vec3::new(bad, bad, bad), 1.0);
    }
    assert!(compare(&block(), &HeightField::block(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0), 0.5).unwrap()).is_err());
}

#[test]
fn posts_are_data_and_bad_ones_are_refused() {
    let json = serde_json::to_string(&Post::grbl()).unwrap();
    let post: Post = serde_json::from_str(&json).unwrap();
    assert_eq!(post, Post::grbl());
    assert_eq!(Post::builtin("LinuxCNC"), Some(Post::rs274()));
    assert!(Post::BUILTIN.iter().all(|name| Post::builtin(name).is_some_and(|p| p.validate().is_ok())));
    let broken = |change: fn(&mut Post)| {
        let mut p = Post::rs274();
        change(&mut p);
        p.validate().is_err() && emit(&drill_program(), &p).is_err()
    };
    assert!(broken(|p| p.header = vec!["G21 {nonsense}".into()]));
    assert!(broken(|p| p.footer = vec!["M30 {tool".into()]));
    assert!(broken(|p| p.tool_change = vec!["M6\nG0 Z-100".into()]));
    assert!(broken(|p| p.decimals = 9));
    assert!(broken(|p| p.arc_tolerance = f64::NAN));
    assert!(broken(|p| p.line_numbers = Some(LineNumbers { start: 1, step: 0 })));
    assert!(broken(|p| p.extension = "../x".into()));
    assert!(broken(|p| p.spindle_on = vec!["M3".into(); 1000]));
    assert!(broken(|p| p.dwell = "G4 P{minutes}".into()));
    // A post saved before these switches existed reads with what it meant.
    let mut old = serde_json::to_value(Post::rs274()).unwrap();
    for k in ["helical_arcs", "trailing_decimal", "two_digit_codes", "dwell"] {
        old.as_object_mut().unwrap().remove(k);
    }
    assert_eq!(serde_json::from_value::<Post>(old).unwrap(), Post::rs274());
}

#[test]
fn reader_reports_what_it_cannot_read() {
    for text in ["G1 X1 Y1 Z1", "X1 Y1 Z1", "G0 X1 Y1 Z1\nG2 X2 Y2", "G91", "G0 X1..2", "G0 X", "G0 @", "G2 X1 Y1 Z1 I1 F10"] {
        assert!(matches!(parse(text), Err(CamError::Parse(..))), "{text}");
    }
    assert_eq!(parse("%\n(a comment) ; another\nN10 g0 x1 y2 (inline) z3\n").unwrap(), vec![Move::Rapid { to: Vec3::new(1.0, 2.0, 3.0) }]);
    assert_eq!(parse("G20 G0 X1 Y0 Z0\nG1 X2 F10").unwrap().last(), Some(&Move::Feed { to: Vec3::new(50.8, 0.0, 0.0), feed: 254.0 }));
}

#[test]
fn v_bit_tools_validate_their_angle_and_tip() {
    // A valid V bit: 6 mm, 90°, sharp tip, the longest flute its cone allows (3 mm).
    assert!(v_tool(6.0, 90.0, 0.0).validate().is_ok());
    assert!(v_tool(6.0, 60.0, 1.0).validate().is_ok());
    // The angle must stay between 1 and 179 degrees.
    for angle in [0.0, 1.0, 179.0, 180.0, f64::NAN, f64::INFINITY] {
        let mut t = v_tool(6.0, 90.0, 0.0);
        t.included_angle = Some(angle);
        assert!(t.validate().is_err(), "angle {angle}");
    }
    // The tip must be 0 or more and below the diameter.
    for tip in [-1.0, 6.0, f64::NAN] {
        let mut t = v_tool(6.0, 90.0, 0.0);
        t.tip_diameter = Some(tip);
        assert!(t.validate().is_err(), "tip {tip}");
    }
    // The cone must stay inside the cutting diameter over the flutes.
    let mut t = v_tool(6.0, 90.0, 0.0);
    t.flute_length = 4.0; // would need the cone to widen to 8 mm
    assert!(t.validate().is_err());
    // Only a V bit has an angle and a tip.
    let mut flat = tool(6.0);
    flat.included_angle = Some(90.0);
    assert!(flat.validate().is_err());
    let mut flat = tool(6.0);
    flat.tip_diameter = Some(1.0);
    assert!(flat.validate().is_err());
}

#[test]
fn vcarve_depth_follows_the_distance_to_the_boundary() {
    // 90°: the depth equals the distance from the boundary (the 6 mm square's centre is 3 mm in).
    let path = vcarve(&[rect(0.0, 0.0, 6.0, 6.0)], &v_tool(6.0, 90.0, 0.0), &v_params(3.0, 0.5), &v_cut(3.0)).unwrap();
    close(path.path.stats().lowest_z.unwrap(), -3.0, 0.02);
    // 60°: the centre (5 mm in) is 5 · cot 30° ≈ 8.66 mm deep, i.e. 0.866 · width.
    let path = vcarve(&[rect(0.0, 0.0, 10.0, 10.0)], &v_tool(10.0, 60.0, 0.0), &v_params(8.66, 0.5), &v_cut(8.66)).unwrap();
    close(path.path.stats().lowest_z.unwrap(), -8.66, 0.05);
    // A 2 mm tip lifts the whole cut by the tip radius (90°: depth = distance − 1).
    let path = vcarve(&[rect(0.0, 0.0, 6.0, 6.0)], &v_tool(6.0, 90.0, 2.0), &v_params(2.0, 0.5), &v_cut(2.0)).unwrap();
    close(path.path.stats().lowest_z.unwrap(), -2.0, 0.02);
    assert!(path.warnings.is_empty());
}

#[test]
fn vcarve_clears_the_middle_flat_at_the_depth_limit() {
    // A 20 mm square, and a 6 mm 90° bit reaches 3 mm at the depth limit: the rings keep going
    // past that offset at −3 mm, so the middle is cleared at the depth limit instead of left at
    // the top with a warning.
    let report = vcarve(&[rect(0.0, 0.0, 20.0, 20.0)], &v_tool(6.0, 90.0, 0.0), &v_params(3.0, 0.5), &v_cut(3.0)).unwrap();
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    close(report.path.stats().lowest_z.unwrap(), -3.0, 0.02);
    let centre = cutting_points(&report.path, -2.9).into_iter().filter(|p| Vec2::new(p.x, p.y).dist(v(10.0, 10.0)) < 0.5).count();
    assert!(centre > 0, "the middle is cut at the depth limit");
}

#[test]
fn vcarve_does_not_cut_a_loop_at_the_centre() {
    let circle =
        Region2 { outer: Loop2 { segs: vec![cad_values::Seg2::Arc { center: v(0.0, 0.0), radius: 5.0, start: 0.0, sweep: TAU }] }, holes: vec![] };
    let report = vcarve(&[circle], &v_tool(10.0, 90.0, 0.0), &v_params(5.0, 0.5), &v_cut(5.0)).unwrap();
    // The last pass is a plunge to the centre, not a tiny arc round it.
    for m in &report.path.moves {
        if let Move::Arc { to, center, .. } = m {
            assert!((Vec2::new(to.x, to.y) - *center).len() > 0.1, "a tiny arc at the centre: {m:?}");
        }
    }
    close(report.path.stats().lowest_z.unwrap(), -5.0, 0.02);
}

#[test]
fn vcarve_lifts_into_a_sharp_corner() {
    // A triangle with a 53° apex: within a millimetre of the apex the cut is at most half a
    // millimetre deep, far above the 5 mm depth limit reached in the middle.
    let tri = polygon(&[(0.0, 0.0), (20.0, 0.0), (10.0, 15.0)]);
    let report = vcarve(&[tri], &v_tool(10.0, 90.0, 0.0), &v_params(5.0, 0.5), &v_cut(5.0)).unwrap();
    let apex = v(10.0, 15.0);
    let near: Vec<f64> =
        report.path.points(0.01).into_iter().filter(|(p, cutting)| *cutting && Vec2::new(p.x, p.y).dist(apex) < 0.75).map(|(p, _)| p.z).collect();
    assert!(!near.is_empty(), "the boundary passes the apex");
    let deepest = near.iter().copied().fold(f64::INFINITY, f64::min);
    assert!(deepest > -1.5, "the bit lifts into the apex: {deepest}");
}

#[test]
fn vcarve_warns_when_a_stroke_is_narrower_than_the_tip() {
    // A 3 mm strip cannot be V-cut by a 4 mm tip.
    let report = vcarve(&[rect(0.0, 0.0, 3.0, 20.0)], &v_tool(6.0, 90.0, 4.0), &v_params(1.0, 0.2), &v_cut(1.0)).unwrap();
    assert_eq!(report.warnings, vec!["the narrowest stroke is smaller than the tip, so the bit cannot V-cut it".to_string()]);
    assert!(report.path.moves.is_empty());
}

#[test]
fn vcarve_final_ring_reaches_the_medial_axis() {
    // A 7 mm square's inradius is 3.5, not a multiple of the 1 mm step: the final ring still
    // reaches 3.5 mm in, so the deepest cut is the full inradius.
    let report = vcarve(&[rect(0.0, 0.0, 7.0, 7.0)], &v_tool(8.0, 90.0, 0.0), &v_params(4.0, 1.0), &v_cut(4.0)).unwrap();
    close(report.path.stats().lowest_z.unwrap(), -3.5, 0.1);
}

#[test]
fn vcarve_warns_for_a_narrow_component_and_cuts_the_wide_one() {
    // A 3 mm strip (narrower than the 4 mm tip) beside a 6 mm square that fits.
    let regions = [rect(0.0, 0.0, 3.0, 20.0), rect(30.0, 0.0, 36.0, 6.0)];
    let report = vcarve(&regions, &v_tool(6.0, 90.0, 4.0), &v_params(1.0, 0.2), &v_cut(1.0)).unwrap();
    assert_eq!(report.warnings, vec!["the narrowest stroke is smaller than the tip, so the bit cannot V-cut it".to_string()]);
    // The 6 mm square is still cut down to its centre.
    let pts = report.path.points(0.01);
    assert!(pts.iter().any(|(p, c)| *c && p.x > 30.0 && p.z < -0.5), "the wide component is cut");
    close(report.path.stats().lowest_z.unwrap(), -1.0, 0.05);
}

#[test]
fn vcarve_final_rings_reach_each_disconnected_component() {
    // A 7 mm square (inradius 3.5) and a 9 mm square (inradius 4.5), 1 mm step, 5 mm depth
    // limit: each gets its own final ring at its own inradius.
    let regions = [rect(0.0, 0.0, 7.0, 7.0), rect(20.0, 0.0, 29.0, 9.0)];
    let report = vcarve(&regions, &v_tool(10.0, 90.0, 0.0), &v_params(5.0, 1.0), &v_cut(5.0)).unwrap();
    let pts = report.path.points(0.01);
    let min7 = pts.iter().filter(|(p, c)| *c && p.x < 10.0).map(|(p, _)| p.z).fold(f64::INFINITY, f64::min);
    let min9 = pts.iter().filter(|(p, c)| *c && p.x >= 15.0).map(|(p, _)| p.z).fold(f64::INFINITY, f64::min);
    close(min7, -3.5, 0.1);
    close(min9, -4.5, 0.1);
}

#[test]
fn vcarve_hostile_params_are_errors_never_panics() {
    let region = [rect(0.0, 0.0, 40.0, 30.0)];
    for &depth in &[0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(vcarve(&region, &v_tool(6.0, 90.0, 0.0), &v_params(depth, 0.2), &v_cut(5.0)).is_err(), "depth {depth}");
    }
    // Depth beyond the flute length is refused.
    assert!(vcarve(&region, &v_tool(6.0, 90.0, 0.0), &v_params(4.0, 0.2), &v_cut(5.0)).is_err());
    for &step in &[0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(vcarve(&region, &v_tool(6.0, 90.0, 0.0), &v_params(2.0, step), &v_cut(3.0)).is_err(), "step {step}");
    }
    // A flat tool is not a V bit.
    assert!(vcarve(&region, &tool(6.0), &v_params(2.0, 0.2), &v_cut(3.0)).is_err());
    // A tiny step makes more than MAX_RINGS rings: refused as too large.
    assert!(vcarve(&region, &v_tool(6.0, 90.0, 0.0), &v_params(2.0, 1e-9), &v_cut(3.0)).is_err());
}

#[test]
fn v_bit_simulation_removes_a_cone_and_a_groove() {
    let block = || HeightField::block(Vec3::new(-10.0, -10.0, -20.0), Vec3::new(10.0, 10.0, 0.0), 0.05).unwrap();
    let t = v_tool(6.0, 90.0, 0.0);
    // Straight down 2 mm: a cone of base radius 2 and height 2.
    let down = Toolpath { moves: vec![Move::Rapid { to: Vec3::new(0.0, 0.0, 5.0) }, Move::Feed { to: Vec3::new(0.0, 0.0, -2.0), feed: 100.0 }] };
    let mut stock = block();
    let cone = simulate(&mut stock, &down, &t).unwrap().removed_volume;
    close(cone, PI * 4.0 * 2.0 / 3.0, 0.2);
    // A straight groove 2 mm deep across the block: a V whose cross-section is a right triangle.
    let groove = Toolpath {
        moves: vec![
            Move::Rapid { to: Vec3::new(-4.0, 0.0, 5.0) },
            Move::Feed { to: Vec3::new(-4.0, 0.0, -2.0), feed: 100.0 },
            Move::Feed { to: Vec3::new(4.0, 0.0, -2.0), feed: 100.0 },
        ],
    };
    let mut stock = block();
    let swept = simulate(&mut stock, &groove, &t).unwrap().removed_volume;
    // The entry plunge leaves a cone (π·2²·2/3), then the 8 mm pass sweeps the V triangle
    // (base 4, height 2, area 4) along its length.
    close(swept, PI * 4.0 * 2.0 / 3.0 + 8.0 * 4.0, 0.5);
}

// ---- engagement-limited offset pocket ----

fn limited_params(limit: f64, corner: Corner) -> LimitedParams {
    LimitedParams {
        max_arc: limit,
        spacing: Spacing::Limited,
        corner,
        ramp_angle: 0.0,
        stock_to_leave: 0.0,
        tolerance: 0.01,
        climb: true,
        max_feed: 1200.0,
        max_rings: 400,
    }
}

fn limited_fixed(limit: f64, stepover: f64, corner: Corner) -> LimitedParams {
    LimitedParams { spacing: Spacing::Fixed { stepover }, ..limited_params(limit, corner) }
}

/// An 80 × 30 block with three 10 wide, 20 deep slots cut in from the top: a comb with 10 wide
/// necks between the slots, so the tool passes everywhere.
fn comb() -> Region2 {
    polygon(&[
        (0.0, 0.0),
        (80.0, 0.0),
        (80.0, 30.0),
        (65.0, 30.0),
        (65.0, 10.0),
        (55.0, 10.0),
        (55.0, 30.0),
        (45.0, 30.0),
        (45.0, 10.0),
        (35.0, 10.0),
        (35.0, 30.0),
        (25.0, 30.0),
        (25.0, 10.0),
        (15.0, 10.0),
        (15.0, 30.0),
        (0.0, 30.0),
    ])
}

/// Two half circles joined by straight sides: a stadium 60 long and 30 wide.
fn stadium() -> Region2 {
    use cad_values::Seg2;
    Region2 {
        outer: Loop2 {
            segs: vec![
                Seg2::Line { a: v(0.0, 15.0), b: v(60.0, 15.0) },
                Seg2::Arc { center: v(60.0, 0.0), radius: 15.0, start: PI / 2.0, sweep: -PI },
                Seg2::Line { a: v(60.0, -15.0), b: v(0.0, -15.0) },
                Seg2::Arc { center: v(0.0, 0.0), radius: 15.0, start: -PI / 2.0, sweep: -PI },
            ],
        },
        holes: vec![],
    }
}

/// A spiral slot: a 12 wide band wound one and a half times about the origin.
fn spiral_slot() -> Region2 {
    let (turns, width, growth) = (1.0f64, 16.0f64, 22.0f64);
    let (steps, t0) = (48usize, 0.0f64);
    let outer: Vec<(f64, f64)> = (0..=steps)
        .map(|k| {
            let t = t0 + turns * 2.0 * PI * k as f64 / steps as f64;
            let radius = 20.0 + growth * t / (2.0 * PI);
            (radius * t.det_cos(), radius * t.det_sin())
        })
        .collect();
    let inner: Vec<(f64, f64)> = (0..=steps)
        .rev()
        .map(|k| {
            let t = t0 + turns * 2.0 * PI * k as f64 / steps as f64;
            let radius = 20.0 + growth * t / (2.0 * PI) - width;
            (radius * t.det_cos(), radius * t.det_sin())
        })
        .collect();
    let mut pts = outer;
    pts.extend(inner);
    polygon(&pts)
}

/// The corpus the plan names, self-authored: rectangle with islands, L, T, U, star, stadium,
/// comb, spiral slot, and a channel narrower than the tool.
fn corpus() -> Vec<(&'static str, Vec<Region2>)> {
    let star: Vec<(f64, f64)> = (0..10)
        .map(|k| {
            let r = if k % 2 == 0 { 20.0 } else { 8.0 };
            let a = k as f64 * PI / 5.0;
            (25.0 + r * a.det_cos(), 25.0 + r * a.det_sin())
        })
        .collect();
    vec![
        (
            "rectangle with islands",
            vec![Region2 {
                outer: rect(0.0, 0.0, 70.0, 50.0).outer,
                holes: vec![Loop2::circle(v(20.0, 25.0), 7.0), Loop2::circle(v(50.0, 25.0), 7.0)],
            }],
        ),
        ("L", vec![polygon(&[(0.0, 0.0), (40.0, 0.0), (40.0, 20.0), (20.0, 20.0), (20.0, 40.0), (0.0, 40.0)])]),
        ("T", vec![polygon(&[(0.0, 0.0), (40.0, 0.0), (40.0, 10.0), (25.0, 10.0), (25.0, 40.0), (15.0, 40.0), (15.0, 10.0), (0.0, 10.0)])]),
        ("U", vec![polygon(&[(0.0, 0.0), (34.0, 0.0), (34.0, 30.0), (22.0, 30.0), (22.0, 12.0), (12.0, 12.0), (12.0, 30.0), (0.0, 30.0)])]),
        ("star", vec![polygon(&star)]),
        ("stadium", vec![stadium()]),
        ("comb", vec![comb()]),
        ("spiral slot", vec![spiral_slot()]),
    ]
}

/// A few points along one move, given where the tool was before it.
fn move_points(m: &Move, from: Vec3) -> Vec<Vec3> {
    match *m {
        Move::Feed { to, .. } => (0..=4).map(|k| from.lerp(to, k as f64 / 4.0)).collect(),
        Move::Arc { to, center, ccw, .. } => {
            let sweep = arc_sweep(from, to, center, ccw);
            let r = Vec2::new(from.x, from.y).dist(center);
            let a0 = (Vec2::new(from.x, from.y) - center).angle();
            (0..=4)
                .map(|k| {
                    let t = k as f64 / 4.0;
                    let p = center + Vec2::from_angle(a0 + sweep * t) * r;
                    p.extend(from.z + (to.z - from.z) * t)
                })
                .collect()
        }
        _ => Vec::new(),
    }
}

/// The box a shape's boundary spans.
fn shape_bounds(shape: &Shape) -> (Vec2, Vec2) {
    shape.loops().iter().flatten().fold((v(f64::INFINITY, f64::INFINITY), v(f64::NEG_INFINITY, f64::NEG_INFINITY)), |(lo, hi), p| {
        let (a, b) = p.bounds();
        (v(lo.x.min(a.x), lo.y.min(a.y)), v(hi.x.max(b.x), hi.y.max(b.y)))
    })
}

/// Runs the limited pocket on one shape at `limit` and checks every promise it makes, with the
/// acceptance numbers in the assertion messages: the measured arc under the limit outside the
/// entry and link moves, the same area cleared as the plain pocket, no gouge, no feed over the
/// cap. Returns `(largest arc the limit applies to, reachable grid points, covered ones)`.
fn accept_limited(name: &str, regions: &[Region2], limit: f64) -> (f64, usize, usize) {
    accept_with(name, regions, &limited_params(limit, Corner::Turn), limit)
}

/// The same acceptance for a given set of parameters.
fn accept_with(name: &str, regions: &[Region2], params: &LimitedParams, limit: f64) -> (f64, usize, usize) {
    let t = tool(6.0);
    let params = *params;
    let c = cut(0.0, -2.0, 2.0);
    let out = limited_pocket(regions, &t, &params, &c).unwrap_or_else(|e| panic!("{name}: {e}"));
    // The bound the operation promises: the limit plus the fixed angular slack and nothing else —
    // the chord tolerance is millimetres and has no say in it. Sampled three times finer than the
    // generator's own analysis, so a peak between its samples shows up.
    let bound = limit + ANGLE_SLACK;
    let report = engagement(regions, &t, &out.path, &EngagementParams { limit: bound, step: 0.1, max_samples: MAX_SAMPLES, rpm: None }).unwrap();
    let mut exempt = out.report.entry_moves.clone();
    exempt.extend(out.report.link_moves.iter().copied());
    let mut worst: f64 = 0.0;
    let mut over = Vec::new();
    for m in &report.moves {
        if m.over {
            over.push(m.index);
            assert!(
                exempt.contains(&m.index),
                "{name}: move {} measures {:.1}°, over the {:.0}° limit and neither an entry nor a link",
                m.index,
                m.max_arc.to_degrees(),
                limit.to_degrees()
            );
        }
        if !exempt.contains(&m.index) {
            worst = worst.max(m.max_arc);
        }
    }
    assert!(worst <= bound, "{name}: {:.2}° measured over the {:.2}° limit", worst.to_degrees(), limit.to_degrees());
    assert!(out.report.over.is_empty(), "{name}: a path over the limit was handed off");
    // The report carries the generator's own analysis, sampled every 0.1 R; the acceptance above
    // is the four-times-finer one, so a peak between the generator's samples shows there first.
    assert!(out.report.max_arc <= bound, "{name}: the report claims {:.2}°", out.report.max_arc.to_degrees());
    // The area the tool can reach is cleared, and nothing is cut into the walls.
    let shape = Shape::from_regions(regions, 0.01).unwrap();
    let r = t.radius();
    let wall = r + params.stock_to_leave;
    let (lo, hi) = shape_bounds(&shape);
    let (mut reachable, mut covered) = (0usize, 0usize);
    let nx = ((hi.x - lo.x) / 1.5).floor() as usize;
    let ny = ((hi.y - lo.y) / 1.5).floor() as usize;
    for i in 0..=nx {
        for j in 0..=ny {
            let q = v(lo.x + i as f64 * 1.5, lo.y + j as f64 * 1.5);
            if shape.clear(q, wall + 1e-3) {
                reachable += 1;
                let d = dist_to_cuts(&out.path, c.heights.bottom + 1e-6, q);
                assert!(d <= r + 0.02, "{name}: {q:?} in the reachable area is {d:.2} from the nearest pass");
                covered += 1;
            }
        }
    }
    for p in cutting_points(&out.path, 0.0) {
        let d = shape.dist(v(p.x, p.y));
        assert!(d >= wall - 1e-4, "{name}: gouge at {p:?}, {d:.3} from the wall");
    }
    for m in &out.path.moves {
        let feed = match *m {
            Move::Feed { feed, .. } | Move::Arc { feed, .. } => feed,
            _ => continue,
        };
        assert!(feed > 0.0 && feed <= params.max_feed, "{name}: a feed of {feed} mm/min");
    }
    // A link never cuts: it retracts and rapids, in air.
    for &i in &out.report.link_moves {
        assert!(matches!(out.path.moves.get(i), Some(Move::Rapid { .. })), "{name}: link move {i} cuts: {:?}", out.path.moves.get(i));
    }
    // What is exempt is pinned: an entry move is on the wall ring — the ring the level is
    // entered on — a link is a measured cut under the limit or a rapid, and nothing else is
    // exempt. A wider exemption (a whole inner ring, say) fails here.
    let mut from = Vec3::new(0.0, 0.0, 0.0);
    for (i, m) in out.path.moves.iter().enumerate() {
        let points = move_points(m, from);
        if let Some(to) = m.target() {
            from = to;
        }
        let cutting = matches!(m, Move::Feed { .. } | Move::Arc { .. });
        if !cutting {
            continue;
        }
        let kind = report.moves.iter().find(|m| m.index == i).map(|m| m.kind);
        if out.report.entry_moves.binary_search(&i).is_ok() {
            // A ramp or a plunge is an entry wherever it is; a *cut* tagged as an entry has to
            // be the ring the level is entered on, or an inner ring's cut would be exempt.
            if kind == Some(MoveKind::Cut) {
                for p in points {
                    let d = shape.dist(v(p.x, p.y));
                    assert!(d <= wall + 1e-3, "{name}: entry move {i} cuts {d:.3} mm from the wall, not on the entry ring: {m:?}");
                }
            } else if kind == Some(MoveKind::Plunge) && !points.iter().all(|p| shape.dist(v(p.x, p.y)) <= wall + 1e-3) {
                // Only the entry ring may be plunged whole; anywhere else the plunge has to
                // measure under the limit, which is what decides whether it is a plunge at all.
                let arc = report.moves.iter().find(|m| m.index == i).map_or(0.0, |m| m.max_arc);
                assert!(arc <= bound, "{name}: plunge move {i} away from the entry ring measures {:.1}°", arc.to_degrees());
            }
        } else if out.report.link_moves.binary_search(&i).is_ok() {
            let arc = report.moves.iter().find(|m| m.index == i).map_or(0.0, |m| m.max_arc);
            assert!(arc <= bound, "{name}: link move {i} cuts at {:.1}°, over the {:.0}° limit", arc.to_degrees(), limit.to_degrees());
        } else {
            assert!(points.iter().any(|p| shape.dist(v(p.x, p.y)) > wall + 1e-3), "{name}: move {i} is held to the limit but lies on the entry ring");
        }
    }
    (worst, reachable, covered)
}

#[test]
fn limited_pocket_holds_the_arc_on_the_corpus_and_clears_what_the_tool_can_reach() {
    let limit = PI / 2.0;
    for (name, regions) in corpus() {
        let (worst, reachable, covered) = accept_limited(name, &regions, limit);
        println!("{name}: largest {:.1}° of the {:.0}° limit, coverage {covered}/{reachable}", worst.to_degrees(), limit.to_degrees());
        assert!(reachable > 40, "{name}: only {reachable} grid points reachable");
        assert_eq!(covered, reachable, "{name}: {covered} of {reachable} reachable points covered");
    }
    // The same pocket entered with a real ramp: the descent is a helix, and the limit still
    // holds. Every other case enters with `ramp_angle: 0`, which plunges.
    let islands = &corpus()[0].1;
    let ramped = LimitedParams { ramp_angle: 3.0f64.to_radians(), ..limited_params(limit, Corner::Turn) };
    let (worst, reachable, covered) = accept_with("rectangle with islands, ramped", islands, &ramped, limit);
    println!("ramped: largest {:.1}° of the {:.0}° limit, coverage {covered}/{reachable}", worst.to_degrees(), limit.to_degrees());
    assert_eq!(covered, reachable);
    let path = limited_pocket(islands, &tool(6.0), &ramped, &cut(0.0, -2.0, 2.0)).unwrap().path;
    let report = engagement(islands, &tool(6.0), &path, &EngagementParams { limit, step: 0.3, max_samples: MAX_SAMPLES, rpm: None }).unwrap();
    assert!(report.moves.iter().any(|m| m.kind == MoveKind::Ramp), "the entry never ramps");
}

/// A channel narrower than the tool cannot be machined: a typed error, not a panic.
#[test]
fn a_channel_narrower_than_the_tool_is_refused() {
    let narrow = [polygon(&[(0.0, 0.0), (40.0, 0.0), (40.0, 2.0), (0.0, 2.0)])];
    let err = limited_pocket(&narrow, &tool(6.0), &limited_params(PI / 2.0, Corner::Turn), &cut(0.0, -2.0, 2.0));
    assert!(matches!(err, Err(CamError::Invalid(_))), "{err:?}");
}

/// The corner treatment touches only corners that over-engage: the ring the level is entered on
/// is the offset exactly as it is, so the tool reaches the corner of the pocket just as the plain
/// pocket does. On a 70 × 50 pocket at 90° the tool's centre reaches the offset corner (67, 3)
/// with `Turn` as with `Sharp`, and its edge reaches 4.243 mm from the stock corner — a radius
/// — where rounding the ring leaves 1.243 mm short of the vertex and 2.485 mm more material.
#[test]
fn a_turn_leaves_the_wall_ring_exactly_as_the_offsets_make_it() {
    let regions = [rect(0.0, 0.0, 70.0, 50.0)];
    let c = cut(0.0, -2.0, 2.0);
    let run = |corner| limited_pocket(&regions, &tool(6.0), &limited_params(PI / 2.0, corner), &c).unwrap_or_else(|e| panic!("{corner:?}: {e}"));
    let (turn, sharp) = (run(Corner::Turn), run(Corner::Sharp));
    for path in [&turn.path, &sharp.path] {
        let pts = cutting_points(path, 0.0);
        let vertex = pts.iter().map(|p| v(p.x, p.y).dist(v(67.0, 3.0))).fold(f64::INFINITY, f64::min);
        assert!(vertex <= 1e-6, "the offset corner is {vertex:.3} mm from the nearest pass");
        let stock = pts.iter().map(|p| v(p.x, p.y).dist(v(70.0, 0.0))).fold(f64::INFINITY, f64::min);
        close(stock, 3.0 * 2.0f64.sqrt(), 1e-3);
    }
}

/// What the operation still refuses is geometry the offsets cannot work in: a limit so tight the
/// pocket needs more passes than `max_rings`, and a channel narrower than the tool.
#[test]
fn a_limit_that_needs_more_passes_than_the_cap_is_refused() {
    let c = cut(0.0, -2.0, 2.0);
    let l = polygon(&[(0.0, 0.0), (40.0, 0.0), (40.0, 20.0), (20.0, 20.0), (20.0, 40.0), (0.0, 40.0)]);
    let err = limited_pocket(std::slice::from_ref(&l), &tool(6.0), &limited_params(5.0f64.to_radians(), Corner::Turn), &c).unwrap_err();
    let text = err.to_string();
    assert!(matches!(err, CamError::TooLarge(_)), "a pocket that needs more passes than the cap: {text}");
    assert!(text.contains("more than 400 rings"), "the refusal has to say what it needs: {text}");
}

/// With the corrected judge a corner engages no more than the wall it sits between: at a 60° apex
/// and a 90° limit the corner reads 45.0°, half the limit, exactly like every straight move, so no
/// corner treatment is applied and `Sharp`, `Turn` and `Loop` emit the identical path. The sizing
/// machinery stays for geometry where a corner does over-engage; the corpus does not reach it.
#[test]
fn a_corner_does_not_engage_more_than_the_wall_it_sits_between() {
    let c = cut(0.0, -2.0, 2.0);
    let t = tool(6.0);
    let run = |regions: &[Region2], deg: f64, corner: Corner| {
        let params = LimitedParams { corner, ramp_angle: 3.0f64.to_radians(), ..limited_params(deg.to_radians(), corner) };
        limited_pocket(regions, &t, &params, &c).unwrap_or_else(|e| panic!("{corner:?} at {deg}°: {e}"))
    };
    // A 75.1° apex and a 60° apex.
    let triangles = [polygon(&[(0.0, 0.0), (40.0, 0.0), (20.0, 26.0)]), polygon(&[(0.0, 0.0), (40.0, 0.0), (20.0, 34.64101615137755)])];
    for tri in &triangles {
        let regions = std::slice::from_ref(tri);
        for deg in [90.0f64, 105.0] {
            let sharp = run(regions, deg, Corner::Sharp);
            let turned = run(regions, deg, Corner::Turn);
            let looped = run(regions, deg, Corner::Loop);
            let (worst, at) = worst_cut(regions, &t, &sharp, ACCEPTANCE_STEP, deg.to_radians());
            println!("apex at {deg}°: worst {:.1}° at move {at}, {:.0} mm cut", worst.to_degrees(), sharp.path.stats().cut_length);
            // Half the limit, the same as a straight wall: the corner treatment has nothing to do.
            close(worst.to_degrees(), deg / 2.0, 0.1);
            assert!(worst <= deg.to_radians() + ANGLE_SLACK, "the corner measures {:.1}° against a {deg}° limit", worst.to_degrees());
            assert_eq!(turned.path.moves, sharp.path.moves, "a turn was applied at a {deg}° limit");
            assert_eq!(looped.path.moves, sharp.path.moves, "a loop was applied at a {deg}° limit");
        }
    }
}

/// The chord tolerance is millimetres and never widens the arc limit: a large but legitimate
/// 0.5 mm chord error leaves the L at the limit it asked for, with the same path as the default.
#[test]
fn a_chord_tolerance_does_not_widen_the_arc_limit() {
    let regions = [polygon(&[(0.0, 0.0), (40.0, 0.0), (40.0, 20.0), (20.0, 20.0), (20.0, 40.0), (0.0, 40.0)])];
    let c = cut(0.0, -2.0, 2.0);
    let coarse = LimitedParams { tolerance: 0.5, ..limited_params(PI / 2.0, Corner::Turn) };
    let out = limited_pocket(&regions, &tool(6.0), &coarse, &c).unwrap_or_else(|e| panic!("a 0.5 mm chord error is legitimate: {e}"));
    let plain = limited_pocket(&regions, &tool(6.0), &limited_params(PI / 2.0, Corner::Turn), &c).unwrap();
    // A polygon's offsets do not depend on the chord error, so the limit alone has to decide.
    assert_eq!(out.path, plain.path);
    let report = engagement(
        &regions,
        &tool(6.0),
        &out.path,
        &EngagementParams { limit: PI / 2.0 + ANGLE_SLACK, step: 0.1, max_samples: MAX_SAMPLES, rpm: None },
    )
    .unwrap();
    let mut exempt = out.report.entry_moves.clone();
    exempt.extend(out.report.link_moves.iter().copied());
    let worst = report.moves.iter().filter(|m| m.kind == MoveKind::Cut && !exempt.contains(&m.index)).fold(0.0f64, |w, m| w.max(m.max_arc));
    assert!(worst <= PI / 2.0 + ANGLE_SLACK, "a 0.5 mm chord error returned {:.1}° against a 90° limit", worst.to_degrees());
}

/// A ring round a 7 mm island engages **more** than a straight wall at the same step: measured
/// like for like on emitted paths, the island's ring at step 0.55 mm reads 39.7° where a plain
/// pocket's straight wall at the same stepover reads 35.25°. That is why `ring_step` reduces the
/// step beside an island, and why the islands' entry still ends up below the L's (39.7° at step
/// 0.55 against 59.1° at 0.879). Both numbers are measured moves, not the static lens: the lens
/// at step 0.55 would be 70.5°, which the judge never reaches.
#[test]
fn a_ring_round_an_island_reads_more_than_a_straight_wall_at_the_same_step() {
    let c = cut(0.0, -2.0, 2.0);
    let t = tool(6.0);
    let regions = &corpus()[0].1;
    let out = limited_pocket(regions, &t, &limited_params(PI / 2.0, Corner::Turn), &c).unwrap();
    let report =
        engagement(regions, &t, &out.path, &EngagementParams { limit: PI / 2.0 + ANGLE_SLACK, step: 0.1, max_samples: MAX_SAMPLES, rpm: None })
            .unwrap();
    let mut exempt = out.report.entry_moves.clone();
    exempt.extend(out.report.link_moves.iter().copied());
    // The second island's entry ring sits at 7 + 3 = 10 mm; the first ring inside it is the ring
    // the step from that entry ring lands on.
    let centre = v(50.0, 25.0);
    let cut_moves: Vec<(f64, f64)> = report
        .moves
        .iter()
        .filter(|m| m.kind == MoveKind::Cut && !exempt.contains(&m.index))
        .map(|m| (Vec2::new(m.at.x, m.at.y).dist(centre), m.max_arc))
        .collect();
    let radius = cut_moves.iter().map(|(d, _)| *d).filter(|d| *d > 10.05).fold(f64::INFINITY, f64::min);
    assert!(radius.is_finite() && radius < 12.0, "no ring found outside the island's entry ring: {radius}");
    let island = cut_moves.iter().filter(|(d, _)| (*d - radius).abs() <= 0.03).fold(0.0f64, |w, (_, a)| w.max(*a));
    let step = radius - 10.0;
    // The same step on a straight wall: a plain pocket cut at that fixed stepover, measured on the
    // straight part of its bottom wall (x from 10 to 30, the first rings in from the wall).
    let plain = [rect(0.0, 0.0, 70.0, 50.0)];
    let flat = limited_pocket(&plain, &t, &limited_fixed(PI / 2.0, step, Corner::Turn), &c).unwrap();
    let flat_report =
        engagement(&plain, &t, &flat.path, &EngagementParams { limit: PI / 2.0 + ANGLE_SLACK, step: 0.1, max_samples: MAX_SAMPLES, rpm: None })
            .unwrap();
    let mut flat_exempt = flat.report.entry_moves.clone();
    flat_exempt.extend(flat.report.link_moves.iter().copied());
    let straight = flat_report
        .moves
        .iter()
        .filter(|m| m.kind == MoveKind::Cut && !flat_exempt.contains(&m.index))
        .filter(|m| (10.0..30.0).contains(&m.at.x) && m.at.y < 10.0)
        .fold(0.0f64, |w, m| w.max(m.max_arc));
    println!(
        "the emitted island ring sits at {radius:.2} mm (step {step:.2} mm) and reads {:.1}°, a straight wall at the same step {:.1}°",
        island.to_degrees(),
        straight.to_degrees()
    );
    close(radius, 10.55, 0.02);
    close(step, 0.55, 0.02);
    close(island.to_degrees(), 39.7, 0.5);
    close(straight.to_degrees(), 35.25, 0.5);
    assert!(
        island > straight + 2.0f64.to_radians(),
        "the island ring reads {:.1}°, the straight wall at the same step {:.1}°",
        island.to_degrees(),
        straight.to_degrees()
    );
}

/// A limit above a full turn asks for nothing a straight wall can give: the step is clamped at π, so
/// 2π builds exactly the layout π builds.
#[test]
fn a_limit_above_a_full_turn_is_the_limit_of_a_full_turn() {
    let r = 3.0f64;
    close(step_for(None, false, PI, r), step_for(None, false, 2.0 * PI, r), 1e-12);
    close(step_for(Some(2.0 * r), true, PI, r), step_for(Some(2.0 * r), true, 2.0 * PI, r), 1e-12);
    let regions = [rect(0.0, 0.0, 40.0, 30.0)];
    let c = cut(0.0, -2.0, 2.0);
    let wide = limited_pocket(&regions, &tool(6.0), &limited_params(2.0 * PI, Corner::Turn), &c).unwrap();
    let full = limited_pocket(&regions, &tool(6.0), &limited_params(PI, Corner::Turn), &c).unwrap();
    assert_eq!(wide.path, full.path);
    assert_eq!(wide.report, full.report);
}

/// A plunge is measured on the descent itself beside the loops already cut: into virgin material
/// it engages a full turn, and beside the step the spacing leaves only the small lens of that
/// step. Where it measures over the limit the ring is ramped instead — at the caller's angle, or
/// at a shallow default when none was asked for.
#[test]
fn a_plunge_into_uncleared_ground_reads_a_full_turn_and_is_ramped() {
    let regions = [rect(0.0, 0.0, 70.0, 50.0)];
    let params = limited_params(PI / 2.0, Corner::Turn);
    let limit = PI / 2.0 + params.tolerance;
    let shape = Shape::from_regions(&regions, 0.01).unwrap();
    let entry = shape.offset(3.0).unwrap();
    // A point nothing has cut round: the whole rim is in material.
    let virgin = plunge_arc(&[], v(35.0, 25.0), -2.0, &regions, &tool(6.0), &params).unwrap();
    close(virgin, TAU, 1e-9);
    // Half a lens of the step the spacing leaves inside the entry ring: 2·acos(1 − 0.879/3).
    let s = 3.0 * (1.0 - (PI / 4.0).det_cos());
    let beside = plunge_arc(&[entry], v(35.0, 3.0 + s), -2.0, &regions, &tool(6.0), &params).unwrap();
    assert!((beside.to_degrees() - (PI / 2.0).to_degrees()).abs() < 1.0, "beside the step the plunge measures {:.1}°", beside.to_degrees());
    assert!(virgin > limit && beside <= limit, "{:.0}° virgin against {:.1}° beside", virgin.to_degrees(), beside.to_degrees());
    // Over the limit the entry is ramped, at the caller's angle or a shallow default.
    let default = entry_angle(&params, virgin, limit).expect("a plunge into virgin material must ramp");
    assert!(default > 0.0 && default < 5.0f64.to_radians(), "the default ramp is {:.1}°", default.to_degrees());
    let asked = LimitedParams { ramp_angle: 10.0f64.to_radians(), ..params };
    close(entry_angle(&asked, virgin, limit).unwrap(), 10.0f64.to_radians(), 1e-12);
    assert!(entry_angle(&params, beside, limit).is_none(), "beside cleared ground the plunge is taken");
}

/// The spacing relation: `R(1 − cos(limit/2))` at a straight wall — the gate reads the peak, so
/// half the limit is the half-angle that peak allows — more where the wall curves away from the
/// tool, less where it wraps round it, and both going back to the straight value as the radius
/// grows.
#[test]
fn the_admissible_spacing_follows_the_limit_and_the_wall_curvature() {
    let r = 3.0f64;
    // The gate reads the peak, which is twice the steady-state arc, so the step comes from half
    // the limit.
    let straight = |limit: f64| r * (1.0 - (limit * 0.5).det_cos());
    for limit in [30.0f64, 60.0, 90.0, 120.0].map(f64::to_radians) {
        close(step_for(None, false, limit, r), straight(limit), 1e-12);
        // A radius so large it is a straight wall.
        close(step_for(Some(1.0e6), true, limit, r), straight(limit), 1e-4);
        close(step_for(Some(1.0e6), false, limit, r), straight(limit), 1e-4);
    }
    // Beside a boss of radius 2R the wall curves away and more spacing fits; inside a bay of
    // the same radius it wraps round the tool and less does.
    let limit = 90.0f64.to_radians();
    let convex = step_for(Some(2.0 * r), true, limit, r);
    let concave = step_for(Some(2.0 * r), false, limit, r);
    assert!(convex > straight(limit) + 0.1, "a wall curving away admits {convex} against {}", straight(limit));
    assert!(concave < straight(limit) - 0.1, "a wall wrapping round admits {concave} against {}", straight(limit));
    // What the formula says and what the rim inside the material says are the same thing: the
    // half-angle of the lens is half the limit.
    for (rho, material_side) in [(2.0 * r, true), (2.0 * r, false), (7.0, true), (7.0, false)] {
        let s = step_for(Some(rho), material_side, limit, r);
        close(rim_arc(rho, r - s, r, material_side), limit * 0.5, 1e-9);
    }
}

/// The arc of the rim inside material whose edge is an arc of radius `rho` at `b` from the tool
/// centre: the local model [`step_for`] is derived from, computed straight from the geometry.
fn rim_arc(rho: f64, b: f64, r: f64, material_side: bool) -> f64 {
    // Centre of the material edge: `rho + b` away with material inside, `rho - b` with material
    // outside (the tool sits in the bay).
    let a = if material_side { rho + b } else { rho - b };
    let cos = (r * r + a * a - rho * rho) / (2.0 * r * a);
    let theta = cos.clamp(-1.0, 1.0).det_acos();
    if material_side { theta } else { PI - theta }
}

/// Every level enters through recorded entry moves, and the moves between rings are recorded
/// too, so the two lists say which moves the limit is allowed to be exceeded at.
#[test]
fn the_entry_and_link_moves_are_recorded() {
    let params = limited_params(PI / 2.0, Corner::Turn);
    let out = limited_pocket(&[rect(0.0, 0.0, 40.0, 30.0)], &tool(6.0), &params, &cut(0.0, -2.0, 2.0)).unwrap();
    assert!(!out.report.entry_moves.is_empty(), "every level is entered");
    assert!(!out.report.link_moves.is_empty(), "the rings are linked");
    let mut all = out.report.entry_moves.clone();
    all.extend(out.report.link_moves.iter().copied());
    all.sort_unstable();
    let mut unique = all.clone();
    unique.dedup();
    assert_eq!(all, unique, "a move is tagged twice");
    assert!(all.iter().all(|i| *i < out.path.moves.len()), "an index outside the path");
    // The entry moves include the plunge and the ramp; the first of them is a rapid or a feed.
    assert!(out.report.entry_moves.len() > 2, "{} entry moves", out.report.entry_moves.len());
}

/// The length of every loop of a path cut at `z`, in the order the path cuts them: a run of
/// cutting moves at that depth, ended by a retract, a plunge or a rapid.
fn ring_lengths(path: &Toolpath, z: f64) -> Vec<f64> {
    let mut out = Vec::new();
    let mut run = 0.0f64;
    let mut open = false;
    let mut from: Option<Vec3> = None;
    for m in &path.moves {
        let Some(to) = m.target() else { continue };
        let a = from.unwrap_or(to);
        from = Some(to);
        let at_depth = (a.z - z).abs() < 1e-6 && (to.z - z).abs() < 1e-6;
        match *m {
            Move::Feed { .. } if at_depth => {
                run += Vec2::new(a.x, a.y).dist(Vec2::new(to.x, to.y));
                open = true;
            }
            Move::Arc { center, ccw, .. } if at_depth => {
                run += arc_sweep(a, to, center, ccw).abs() * Vec2::new(a.x, a.y).dist(center);
                open = true;
            }
            _ => {
                if open {
                    out.push(run);
                    run = 0.0;
                    open = false;
                }
            }
        }
    }
    if open {
        out.push(run);
    }
    out.sort_by(f64::total_cmp);
    out
}

/// A fixed stepover and sharp corners cut the plain pocket's own rings: the same offsets, at the
/// same spacing, outside in. The way from one ring to the next differs — the plain pocket cuts a
/// link across cleared ground, this one retracts and rapids — so the rings are compared, not the
/// totals the two entry strategies add to them.
#[test]
fn a_fixed_stepover_cuts_the_plain_pockets_ring_offsets() {
    let c = cut(0.0, -2.0, 2.0);
    let disc = [Region2 { outer: Loop2::circle(v(0.0, 0.0), 25.0), holes: vec![] }];
    let l_shape = [polygon(&[(0.0, 0.0), (40.0, 0.0), (40.0, 20.0), (20.0, 20.0), (20.0, 40.0), (0.0, 40.0)])];
    let cases: [(&str, &[Region2]); 3] = [("disc", &disc), ("rectangle", &[rect(0.0, 0.0, 40.0, 30.0)]), ("L", &l_shape)];
    let (r, stepover) = (3.0, 2.5);
    for (name, regions) in cases {
        let limited =
            limited_pocket(regions, &tool(6.0), &limited_fixed(2.0 * PI, stepover, Corner::Sharp), &c).unwrap_or_else(|e| panic!("{name}: {e}"));
        let shape = Shape::from_regions(regions, 0.01).unwrap();
        let mut want = Vec::new();
        for k in 0.. {
            let ring = shape.offset(r + stepover * k as f64).unwrap();
            if ring.is_empty() {
                break;
            }
            for lp in &ring {
                want.push(lp.iter().map(|p| p.length()).sum::<f64>());
            }
        }
        want.sort_by(f64::total_cmp);
        let got = ring_lengths(&limited.path, c.heights.bottom);
        assert_eq!(got.len(), want.len(), "{name}: {} rings cut against {} offsets", got.len(), want.len());
        for (a, b) in got.iter().zip(&want) {
            close(*a, *b, 1e-6);
        }
        println!("{name}: {} rings, {} mm of ring", got.len(), got.iter().sum::<f64>().round());
    }
}

/// The same input gives the same path, and moving or turning the region moves or turns it.
#[test]
fn a_limited_path_is_the_same_twice_and_follows_the_region() {
    let base = [(0.0, 0.0), (44.0, 0.0), (44.0, 14.0), (26.0, 14.0), (26.0, 30.0), (0.0, 30.0)];
    let regions = [polygon(&base)];
    let params = limited_params(PI / 2.0, Corner::Turn);
    let c = cut(0.0, -2.0, 2.0);
    let first = limited_pocket(&regions, &tool(6.0), &params, &c).unwrap();
    let again = limited_pocket(&regions, &tool(6.0), &params, &c).unwrap();
    assert_eq!(first.path, again.path);
    assert_eq!(first.report, again.report);
    // Translated by (7, −3).
    let moved: Vec<(f64, f64)> = base.iter().map(|p| (p.0 + 7.0, p.1 - 3.0)).collect();
    let far = limited_pocket(&[polygon(&moved)], &tool(6.0), &params, &c).unwrap();
    let (a, b) = (first.path.points(0.002), far.path.points(0.002));
    assert_eq!(a.len(), b.len(), "the same path, moved");
    for ((p, pa), (q, qb)) in a.iter().zip(&b) {
        assert_eq!(pa, qb);
        close(p.x + 7.0, q.x, 1e-6);
        close(p.y - 3.0, q.y, 1e-6);
        close(p.z, q.z, 1e-9);
    }
    // Turned by 30° about the origin.
    let (sin, cos) = 30.0f64.to_radians().det_sin_cos();
    let turned: Vec<(f64, f64)> = base.iter().map(|p| (cos * p.0 - sin * p.1, sin * p.0 + cos * p.1)).collect();
    let round = limited_pocket(&[polygon(&turned)], &tool(6.0), &params, &c).unwrap();
    let (a, b) = (first.path.points(0.002), round.path.points(0.002));
    assert_eq!(a.len(), b.len(), "the same path, turned");
    for ((p, pa), (q, qb)) in a.iter().zip(&b) {
        assert_eq!(pa, qb);
        close(cos * p.x - sin * p.y, q.x, 1e-6);
        close(sin * p.x + cos * p.y, q.y, 1e-6);
        close(p.z, q.z, 1e-9);
    }
}

/// Every move's feed is the chip-thinning feed of that move's measured radial depth, under the
/// cap: half a diameter keeps the operation's feed, a lighter cut runs faster, and a cut so
/// light the relation has no meaning runs at the cap.
#[test]
fn a_move_runs_at_the_feed_its_measured_engagement_allows() {
    let d = 6.0f64;
    close(chip_thinning(600.0, d / 2.0, d, 1200.0), 600.0, 1e-9);
    assert!(chip_thinning(600.0, d / 4.0, d, 1200.0) > 600.0);
    close(chip_thinning(600.0, 0.0, d, 1200.0), 1200.0, 1e-9);
    // The thinnest formula is symmetric in the radial depth, so it must not speed up the
    // heaviest cut: at and above half a diameter the operation's own feed stands.
    close(chip_thinning(600.0, d, d, 1200.0), 600.0, 1e-9);
    close(chip_thinning(600.0, 0.75 * d, d, 1200.0), 600.0, 1e-9);
    // The cap holds whatever the arc, and the value is always finite and positive.
    for ae in [0.0, 1e-12, 1.0, d / 2.0, d - 1e-9, d] {
        let f = chip_thinning(600.0, ae, d, 900.0);
        assert!(f > 0.0 && f <= 900.0 && f.is_finite(), "{ae}: {f}");
    }
    // On a real path, every cutting move is fed from its own measured arc.
    let regions = [rect(0.0, 0.0, 50.0, 40.0)];
    let params = LimitedParams { max_feed: 900.0, ..limited_params(PI / 2.0, Corner::Turn) };
    let c = cut(0.0, -2.0, 2.0);
    let out = limited_pocket(&regions, &tool(6.0), &params, &c).unwrap();
    let report = engagement(
        &regions,
        &tool(6.0),
        &out.path,
        &EngagementParams { limit: PI / 2.0, step: judge_step(3.0), max_samples: MAX_SAMPLES, rpm: None },
    )
    .unwrap();
    let (mut fastest, mut capped) = (0.0f64, 0usize);
    for m in &report.moves {
        let feed = match *out.path.moves.get(m.index).unwrap() {
            Move::Feed { feed, .. } | Move::Arc { feed, .. } => feed,
            _ => continue,
        };
        assert!(feed > 0.0 && feed <= 900.0, "move {}: {feed} mm/min", m.index);
        if m.kind != MoveKind::Cut {
            continue;
        }
        let ae = radial_depth(m.max_arc, 3.0);
        let expect = chip_thinning(600.0, ae, 6.0, 900.0);
        close(feed, expect, 1e-9);
        fastest = fastest.max(feed);
        if (feed - 900.0).abs() <= 1e-9 {
            capped += 1;
        }
        // The lighter the cut, the faster the move, up to the cap.
        if ae > 3.0 {
            assert!(feed <= 600.0 + 1e-9, "{ae} mm deep runs at {feed}");
        }
    }
    assert!(capped > 0, "no move reached the cap");
    println!("fastest {fastest:.0} mm/min, {capped} moves at the {:.0} cap", params.max_feed);
}

/// Hostile parameters are typed errors, never a panic, and a tool that does not fit is refused
/// with a message rather than a truncation.
#[test]
fn limited_pocket_refuses_hostile_parameters() {
    let regions = [rect(0.0, 0.0, 40.0, 30.0)];
    let c = cut(0.0, -2.0, 2.0);
    let t = tool(6.0);
    let base = limited_params(PI / 2.0, Corner::Turn);
    let bad: Vec<(&str, LimitedParams)> = vec![
        ("max_arc 0", LimitedParams { max_arc: 0.0, ..base }),
        ("max_arc above 2π", LimitedParams { max_arc: 2.0 * PI + 0.1, ..base }),
        ("max_arc NaN", LimitedParams { max_arc: f64::NAN, ..base }),
        ("stepover 0", LimitedParams { spacing: Spacing::Fixed { stepover: 0.0 }, ..base }),
        ("stepover above the diameter", LimitedParams { spacing: Spacing::Fixed { stepover: 7.0 }, ..base }),
        ("stepover NaN", LimitedParams { spacing: Spacing::Fixed { stepover: f64::NAN }, ..base }),
        ("max_feed 0", LimitedParams { max_feed: 0.0, ..base }),
        ("max_feed above 1e6", LimitedParams { max_feed: 1.0e7, ..base }),
        ("max_feed NaN", LimitedParams { max_feed: f64::NAN, ..base }),
        ("max_rings 0", LimitedParams { max_rings: 0, ..base }),
        ("max_rings above the cap", LimitedParams { max_rings: 10_000, ..base }),
        ("negative allowance", LimitedParams { stock_to_leave: -1.0, ..base }),
        ("allowance NaN", LimitedParams { stock_to_leave: f64::NAN, ..base }),
        ("tolerance 0", LimitedParams { tolerance: 0.0, ..base }),
        ("tolerance NaN", LimitedParams { tolerance: f64::NAN, ..base }),
        ("tolerance above the chord bound", LimitedParams { tolerance: 1.5, ..base }),
        ("negative ramp", LimitedParams { ramp_angle: -0.1, ..base }),
        ("ramp above 90°", LimitedParams { ramp_angle: 2.0, ..base }),
        ("ramp NaN", LimitedParams { ramp_angle: f64::NAN, ..base }),
    ];
    for (what, params) in bad {
        assert!(matches!(limited_pocket(&regions, &t, &params, &c), Err(CamError::Invalid(_))), "{what} was accepted");
    }
    // A tool with no diameter, a cut with no stepdown, and a region with no area.
    assert!(limited_pocket(&regions, &tool(0.0), &base, &c).is_err());
    assert!(limited_pocket(&regions, &t, &base, &Cut { stepdown: 0.0, ..c }).is_err());
    assert!(limited_pocket(&[], &t, &base, &c).is_err());
    assert!(limited_pocket(&[polygon(&[(0.0, 0.0), (1.0, 0.0), (2.0, 0.0)])], &t, &base, &c).is_err());
    // A pocket only just wider than the tool still has somewhere to go.
    let tight = [rect(0.0, 0.0, 7.0, 7.0)];
    assert!(limited_pocket(&tight, &t, &base, &c).is_ok());
}

// ---- engagement ----

/// A plunge at `at` to `depth` and one straight cut across at that depth.
fn pass(at: Vec2, to: Vec2, depth: f64) -> Toolpath {
    Toolpath {
        moves: vec![
            Move::Rapid { to: Vec3::new(at.x, at.y, depth + 5.0) },
            Move::Feed { to: Vec3::new(at.x, at.y, depth), feed: 200.0 },
            Move::Feed { to: Vec3::new(to.x, to.y, depth), feed: 600.0 },
        ],
    }
}

fn params(limit: f64, step: f64) -> EngagementParams {
    EngagementParams { limit, step, max_samples: 20_000, rpm: Some(12_000.0) }
}

/// A straight pass `h` inside a straight wall of the area: the rim inside the material is the
/// leading half less what hangs past the wall, `π/2 + asin(h/R)`.
#[test]
fn engagement_of_a_straight_pass_beside_a_wall_is_the_arc_that_is_inside_it() {
    let r = tool(6.0);
    let material = [rect(0.0, 0.0, 100.0, 100.0)];
    let path = pass(v(10.0, 1.5), v(90.0, 1.5), 0.0);
    let report = engagement(&material, &r, &path, &params(2.5, 0.5)).unwrap();
    let last = report.moves.last().unwrap();
    assert_eq!(last.kind, MoveKind::Cut);
    // h = 1.5 of R = 3: 90° + asin(0.5) = 120°.
    close(last.max_arc.to_degrees(), 90.0 + 30.0, 0.2);
    // A wall would need R(1 - cos 120°) = 1.5R of radial depth to engage this much.
    close(last.max_depth, 1.5 * 3.0, 1e-6);
    // Below half a turn the formula is `R(1 - cos arc)`, not `R(1 - cos(arc/2))`, which would
    // read 1.5R here and be indistinguishable at or above a half turn.
    assert!(last.max_arc < PI, "{} is a half turn or more", last.max_arc);
    close(last.max_depth, r.radius() * (1.0 - last.max_arc.det_cos()), 1e-9);
    assert!(!last.over, "120° is under the 2.5 rad limit");
    // The plunge before it is 1.5 from the wall, so the wall cuts 60° off the full turn.
    let plunge = &report.moves[0];
    assert_eq!(plunge.kind, MoveKind::Plunge);
    close(plunge.max_arc.to_degrees(), 90.0 + 150.0, 0.2);
}

/// Two passes a radius apart: the second cuts the half-step left by the first, 90° of rim, which
/// is what `ae = R` means. A stepover of a whole diameter is the next slot over, 180°.
#[test]
fn engagement_follows_the_stepover_between_passes() {
    let r = tool(6.0);
    let material = [rect(0.0, 0.0, 100.0, 100.0)];
    for (stepover, expect) in [(3.0, 90.0), (6.0, 180.0), (1.5, 60.0)] {
        // The first pass runs well past both ends of the second, so the second sees the band it
        // left all along, not its ends; the second has a lead-in, so the step it is asked about
        // is one it has already started.
        let mut path = pass(v(-20.0, 30.0), v(120.0, 30.0), 0.0);
        path.moves.push(Move::Rapid { to: Vec3::new(20.0, 30.0 + stepover, 0.0) });
        path.moves.push(Move::Feed { to: Vec3::new(30.0, 30.0 + stepover, 0.0), feed: 600.0 });
        path.moves.push(Move::Feed { to: Vec3::new(80.0, 30.0 + stepover, 0.0), feed: 600.0 });
        let report = engagement(&material, &r, &path, &params(2.0, 0.5)).unwrap();
        let second = report.moves.last().unwrap();
        close(second.max_arc.to_degrees(), expect, 0.5);
        // The radial depth the step leaves, as `acos(1 - ae/R)` reads it back, is the stepover.
        close(second.max_depth, stepover, 0.01);
    }
}

/// A pass across open area is slotting: half the rim, whatever the tool's position along it.
#[test]
fn engagement_across_open_area_is_a_full_slot() {
    let r = tool(6.0);
    let material = [rect(0.0, 0.0, 100.0, 100.0)];
    let path = pass(v(10.0, 50.0), v(90.0, 50.0), 0.0);
    let report = engagement(&material, &r, &path, &params(2.0, 1.0)).unwrap();
    let last = report.moves.last().unwrap();
    close(last.max_arc.to_degrees(), 180.0, 0.2);
    close(last.max_depth, 2.0 * 3.0, 1e-6);
    // 12 000 rev/min, 2 flutes, 600 mm/min: 0.025 mm a tooth, halved at 90° of the arc.
    close(last.max_chip.unwrap(), 600.0 / (12_000.0 * 2.0), 1e-9);
}

/// Cutting where the tool has already been removes nothing: the arc is empty.
#[test]
fn a_pass_over_cleared_ground_engages_nothing() {
    let r = tool(6.0);
    let material = [rect(0.0, 0.0, 100.0, 100.0)];
    let mut path = pass(v(10.0, 50.0), v(90.0, 50.0), 0.0);
    path.moves.push(Move::Feed { to: Vec3::new(10.0, 50.0, 0.0), feed: 600.0 });
    let report = engagement(&material, &r, &path, &params(2.0, 1.0)).unwrap();
    let back = report.moves.last().unwrap();
    close(back.max_arc.to_degrees(), 0.0, 0.2);
}

/// A plunge into virgin material has the whole rim in it: a full turn, the entry the offset
/// operations make, which is why entry is the move worth bounding.
#[test]
fn a_plunge_into_virgin_material_reads_a_full_turn() {
    let r = tool(6.0);
    // Material on every side of the tool: the nearest wall is further away than the radius.
    let material = [rect(0.0, 0.0, 100.0, 100.0)];
    let path = Toolpath { moves: vec![Move::Rapid { to: Vec3::new(50.0, 50.0, 5.0) }, Move::Feed { to: Vec3::new(50.0, 50.0, 0.0), feed: 200.0 }] };
    let report = engagement(&material, &r, &path, &params(2.0, 0.5)).unwrap();
    assert_eq!(report.moves.len(), 1);
    let plunge = &report.moves[0];
    assert_eq!(plunge.kind, MoveKind::Plunge);
    close(plunge.max_arc, TAU, 1e-9);
    // A full turn is a full diameter of radial depth.
    close(plunge.max_depth, 2.0 * r.radius(), 1e-9);
    assert!(plunge.over, "a full turn is over the 2 rad limit");
}

/// A move that descends while it travels is a ramp, and it is measured at the depth it reaches:
/// the same descent reads nothing where an earlier pass cleared that depth, and the slot where
/// nothing has cut it yet.
#[test]
fn a_ramp_is_measured_at_the_depth_it_reaches() {
    let r = tool(6.0);
    let material = [rect(0.0, 0.0, 100.0, 100.0)];
    // A pass at depth 0 clears the band along y = 50 from the left wall.
    let mut path = pass(v(0.0, 50.0), v(90.0, 50.0), 0.0);
    // The same descent from the wall twice: to the depth the pass cut, and to one nothing has
    // cut, where the ramp has to take the slot the material there leaves it.
    path.moves.push(Move::Rapid { to: Vec3::new(0.0, 50.0, 2.0) });
    path.moves.push(Move::Feed { to: Vec3::new(60.0, 50.0, 0.0), feed: 200.0 });
    path.moves.push(Move::Rapid { to: Vec3::new(0.0, 50.0, 2.0) });
    path.moves.push(Move::Feed { to: Vec3::new(60.0, 50.0, -2.0), feed: 200.0 });
    let report = engagement(&material, &r, &path, &params(2.0, 0.5)).unwrap();
    let cleared = &report.moves[report.moves.len() - 2];
    assert_eq!(cleared.kind, MoveKind::Ramp);
    close(cleared.max_arc, 0.0, 1e-9);
    let deep = &report.moves[report.moves.len() - 1];
    assert_eq!(deep.kind, MoveKind::Ramp);
    // At its end depth the ground is still standing, so the ramp runs a full slot.
    close(deep.max_arc, PI, 1e-9);
    close(deep.max_depth, 2.0 * r.radius(), 1e-9);
}

/// The corpus L: the shape the limited-pocket tests use, with a 90° reflex corner at (20, 20).
fn reflex_l() -> Region2 {
    polygon(&[(0.0, 0.0), (40.0, 0.0), (40.0, 20.0), (20.0, 20.0), (20.0, 40.0), (0.0, 40.0)])
}

/// The moves that bring the tool to a ring `rr` from the reflex corner at (20, 20): retract,
/// plunge, and the lead-in along the bottom arm.
fn ring_lead_in(rr: f64) -> Vec<Move> {
    let start = v(20.0 + rr, 20.0 - rr);
    vec![
        Move::Rapid { to: start.extend(2.0) },
        Move::Feed { to: start.extend(0.0), feed: 200.0 },
        Move::Feed { to: v(20.0, 20.0 - rr).extend(0.0), feed: 600.0 },
    ]
}

/// One clockwise quarter ring round the reflex corner at (20, 20), radius `rr`, with its lead-in
/// and the run up the left arm the offset pocket makes.
fn ring_moves(rr: f64) -> Vec<Move> {
    let mut moves = ring_lead_in(rr);
    moves.push(Move::Arc { to: v(20.0 - rr, 20.0).extend(0.0), center: v(20.0, 20.0), ccw: false, feed: 600.0 });
    moves.push(Move::Feed { to: v(20.0 - rr, 20.0 + rr).extend(0.0), feed: 600.0 });
    moves
}

/// The two rings of the limited pocket's 70° path that meet at the reflex corner, as the emitted
/// path has them: the one already cut (3.5425 mm from the corner) and the one being measured
/// (4.0851 mm).
const REFLEX_RINGS: (f64, f64) = (3.5425438671330234, 4.0850877342660485);

/// At a reflex corner the rim can be tangent to the edge of what the move has already swept. The
/// crossing there is a single point, and an enumeration that drops it leaves a stretch judged by
/// its middle. On the limited pocket's 70° path, move 40, at the sample (17.1292, 17.0938), the
/// predicate is material from 180° to 225° of the rim — 46° — but the stretch it was classified
/// on ran on to 271° and was charged as 91.41°. The ring before and the arc up to the sample are
/// the smallest configuration with the same cusp.
#[test]
fn a_reflex_corner_never_engages_more_than_its_material_predicate_has() {
    let r = tool(6.0);
    let l = reflex_l();
    let material = std::slice::from_ref(&l);
    let (before, current) = REFLEX_RINGS;
    let sample = v(17.12915739337383, 17.093764544185937);
    let mut moves = ring_moves(before);
    moves.extend(ring_lead_in(current));
    // The current ring only as far as the sample: its own swept sector up to that point is what
    // the measure sees there, exactly as it did at the path's sample.
    moves.push(Move::Arc { to: sample.extend(0.0), center: v(20.0, 20.0), ccw: false, feed: 600.0 });
    let arc = crate::engagement::arc_at_end(material, &r, &moves).unwrap().to_degrees();
    close(arc, 46.0, 5.0);
    assert!(arc < 60.0, "the measurement claims {arc}°, not the predicate's 46°");
}

#[test]
fn an_unordered_height_refusal_names_each_height() {
    let heights = crate::ops::Heights { clearance: 1.0, retract: 2.0, top: 0.0, bottom: -5.0 };
    let err = heights.validate().unwrap_err().to_string();
    assert_eq!(err, "invalid value: the heights must be ordered: clearance (1.000 mm) ≥ retract (2.000 mm) ≥ top (0.000 mm) ≥ bottom (-5.000 mm)");
}

/// A finer sampling may find more of the move, never less: the reported peak must be monotone
/// non-decreasing as the step shrinks, so a coarse step is never a bound on what a fine one sees.
/// Before the crossing was emitted this move read 50.5° at a 0.5 mm step and 91.4° at 0.01 mm,
/// the second twice what the predicate has anywhere on it.
#[test]
fn a_reflex_corner_does_not_engage_less_as_the_step_shrinks() {
    let r = tool(6.0);
    let l = reflex_l();
    let material = std::slice::from_ref(&l);
    let (innermost, current) = REFLEX_RINGS;
    // The rings before it establish the swept state; the last ring's arc is the move measured.
    let mut path = Toolpath { moves: ring_moves(3.0) };
    path.moves.extend(ring_moves(3.2712719335665135));
    path.moves.extend(ring_moves(innermost));
    path.moves.extend(ring_moves(current));
    // Five moves a ring, the arc third after its lead-in; the fourth ring's arc is the one read.
    let index = 5 * 3 + 3;
    let at = |step: f64| {
        let report = engagement(material, &r, &path, &params(TAU, step)).unwrap();
        report.moves.iter().find(|m| m.index == index).unwrap().max_arc.to_degrees()
    };
    let (coarse, middle, fine) = (at(0.5), at(0.1), at(0.01));
    for (a, b) in [(coarse, middle), (middle, fine), (coarse, fine)] {
        assert!(b >= a - 0.5, "the step read {a}° and then {b}°");
    }
}

/// The rings round a reflex corner read as the geometry has them: the innermost one lowest,
/// because the previous ring has swept most of what its rim would otherwise meet, then falling
/// again as the rings move away. An independent rim raster of the same predicate reads 43.0°,
/// 58.0°, 56.0° and 54.5° at these radii; the measure read 85.4° at the innermost one while it
/// judged a stretch by its middle.
#[test]
fn a_reflex_corners_rings_read_lowest_where_they_are_closest() {
    let r = tool(6.0);
    let l = reflex_l();
    let material = std::slice::from_ref(&l);
    let radii = [3.4393f64, 4.3180, 5.1967, 6.0754];
    let corner = v(20.0, 20.0);
    let mut moves = ring_moves(3.0);
    let mut arcs = Vec::new();
    for rr in radii {
        moves.extend(ring_lead_in(rr));
        let mid = corner + Vec2::from_angle(225.0f64.to_radians()) * rr;
        moves.push(Move::Arc { to: mid.extend(0.0), center: corner, ccw: false, feed: 600.0 });
        arcs.push(crate::engagement::arc_at_end(material, &r, &moves).unwrap().to_degrees());
        // Finish the ring so the next one sees it, as the pocket cuts it.
        moves.push(Move::Arc { to: v(20.0 - rr, 20.0).extend(0.0), center: corner, ccw: false, feed: 600.0 });
        moves.push(Move::Feed { to: v(20.0 - rr, 20.0 + rr).extend(0.0), feed: 600.0 });
    }
    assert!(arcs[0] + 5.0 < arcs[1], "the innermost ring reads {}°, the next {}°", arcs[0], arcs[1]);
    assert!(arcs[1] > arcs[2] + 0.5, "{}° then {}°", arcs[1], arcs[2]);
    assert!(arcs[2] > arcs[3] + 0.5, "{}° then {}°", arcs[2], arcs[3]);
}

/// A pocket's offset rings over-engage where they run through the middle: the report says so,
/// and every arc is at most a full turn.
#[test]
fn a_pocket_path_over_engages_and_the_analysis_reports_it() {
    let r = tool(6.0);
    let material = [rect(0.0, 0.0, 40.0, 30.0)];
    let params_ = PocketParams { stepover: 2.5, climb: true, stock_to_leave: 0.0, tolerance: 0.01, ramp_angle: 0.05 };
    let path = pocket(&material, &r, &params_, &cut(0.0, -2.5, 2.5)).unwrap();
    let report = engagement(&material, &r, &path, &params(2.0, 0.5)).unwrap();
    assert_eq!(report.cut_moves, report.moves.len());
    assert!(report.samples > 100, "{} samples", report.samples);
    for m in &report.moves {
        assert!((0.0..=360.0 + 1e-9).contains(&m.max_arc.to_degrees()), "{:?}", m.max_arc);
    }
    // Offset clearing runs half the rim through material in the middle of a pocket.
    assert!(report.max_arc.to_degrees() > 150.0, "{}", report.max_arc.to_degrees());
    assert!(report.over_limit > 0);
    // Two runs give the same answers.
    assert_eq!(report, engagement(&material, &r, &path, &params(2.0, 0.5)).unwrap());
    // Nothing is over a limit of a full turn.
    let loose = engagement(&material, &r, &path, &params(2.0 * PI, 0.5)).unwrap();
    assert_eq!(loose.over_limit, 0);
}

/// Bad input is refused, never a panic.
#[test]
fn engagement_refuses_what_it_cannot_measure() {
    let r = tool(6.0);
    let material = [rect(0.0, 0.0, 10.0, 10.0)];
    let path = pass(v(5.0, 5.0), v(9.0, 5.0), 0.0);
    for bad in [
        EngagementParams { limit: 0.0, step: 1.0, max_samples: 100, rpm: None },
        EngagementParams { limit: 7.0, step: 1.0, max_samples: 100, rpm: None },
        EngagementParams { limit: 1.0, step: 0.0, max_samples: 100, rpm: None },
        EngagementParams { limit: 1.0, step: f64::NAN, max_samples: 100, rpm: None },
        EngagementParams { limit: 1.0, step: 1.0, max_samples: 0, rpm: None },
        EngagementParams { limit: 1.0, step: 1.0, max_samples: 100, rpm: Some(0.0) },
    ] {
        assert!(engagement(&material, &r, &path, &bad).is_err(), "{bad:?}");
    }
    assert!(engagement(&[], &r, &path, &params(1.0, 1.0)).is_err());
    // A path that would need more samples than the budget allows is refused, not cut short.
    let tight = EngagementParams { limit: 1.0, step: 0.001, max_samples: 10, rpm: None };
    assert!(matches!(engagement(&material, &r, &path, &tight), Err(CamError::TooLarge(_))));
    // A tool with no diameter cannot be measured.
    assert!(engagement(&material, &tool(0.0), &path, &params(1.0, 1.0)).is_err());
}

#[test]
fn radial_depth_follows_the_arc_it_stands_for() {
    let r = 3.0;
    close(radial_depth(0.0, r), 0.0, 1e-12);
    close(radial_depth(PI, r), 2.0 * r, 1e-9);
    // A buried cutter takes the full diameter, however far round the rim is in material.
    close(radial_depth(2.0 * PI, r), 2.0 * r, 1e-9);
    // `arc = acos(1 - ae/R)` round trip.
    for ae in [0.1, 0.5, 1.0, 2.0, 2.9] {
        let arc = (1.0 - ae / r).det_acos();
        close(radial_depth(arc, r), ae, 1e-9);
    }
}

// ---- region booleans ----

fn region(r: &Region2) -> Region {
    Region::from_regions(std::slice::from_ref(r), 0.01).unwrap()
}

fn loops_of(r: &Region) -> Vec<Region2> {
    r.to_regions()
}

/// How many loops the region has, outers and holes together.
fn loop_count(r: &Region) -> usize {
    loops_of(r).iter().map(|f| 1 + f.holes.len()).sum()
}

/// The region converted to `Region2`s and back.
fn round_trip(r: &Region) -> Region {
    Region::from_regions(&r.to_regions(), 0.01).unwrap()
}

#[test]
fn regions_union_intersect_and_difference_where_they_overlap() {
    let a = region(&rect(0.0, 0.0, 10.0, 10.0));
    let b = region(&rect(8.0, 0.0, 18.0, 10.0));
    let u = a.union(&b).unwrap();
    close(u.area(), 180.0, 1e-9);
    assert_eq!(loop_count(&u), 1);
    let i = a.intersection(&b).unwrap();
    close(i.area(), 20.0, 1e-9);
    assert_eq!(loop_count(&i), 1);
    let d = a.difference(&b).unwrap();
    close(d.area(), 80.0, 1e-9);
    assert_eq!(loop_count(&d), 1);
    // Union is commutative: the same region, loop for loop and piece for piece.
    let u2 = b.union(&a).unwrap();
    assert_eq!(u2.to_regions(), u.to_regions());
    // The point test is exact over the whole outline, including on a vertex's line.
    assert!(u.contains(v(17.0, 5.0)));
    assert!(u.contains(v(5.0, 9.999)));
    assert!(!u.contains(v(5.0, 10.001)));
    assert!(!u.contains(v(17.0, 11.0)));
    assert!(i.contains(v(9.0, 5.0)));
    assert!(!i.contains(v(7.0, 5.0)));
}

#[test]
fn a_region_difference_leaves_a_hole() {
    let a = region(&rect(0.0, 0.0, 10.0, 10.0));
    let b = region(&rect(2.0, 2.0, 8.0, 8.0));
    let d = a.difference(&b).unwrap();
    close(d.area(), 64.0, 1e-9);
    let faces = loops_of(&d);
    assert_eq!(faces.len(), 1);
    assert_eq!(faces[0].holes.len(), 1);
    for lp in std::iter::once(&faces[0].outer).chain(&faces[0].holes) {
        assert!(lp.is_closed(1e-9), "an open loop came out");
    }
    assert!(faces[0].outer.signed_area() > 0.0);
    assert!(faces[0].holes[0].signed_area() < 0.0);
    close(round_trip(&d).area(), 64.0, 1e-9);
    assert!(d.contains(v(1.0, 1.0)));
    assert!(!d.contains(v(5.0, 5.0)), "the hole is outside");
    assert!(!d.contains(v(20.0, 5.0)));
}

#[test]
fn regions_far_apart_stay_far_apart() {
    let a = region(&rect(0.0, 0.0, 10.0, 10.0));
    let b = region(&rect(20.0, 0.0, 30.0, 10.0));
    let u = a.union(&b).unwrap();
    close(u.area(), 200.0, 1e-9);
    assert_eq!(loop_count(&u), 2);
    close(a.difference(&b).unwrap().area(), 100.0, 1e-9);
    assert!(a.intersection(&b).unwrap().is_empty());
}

#[test]
fn a_region_against_itself_follows_the_identities() {
    let square = region(&rect(0.0, 0.0, 10.0, 10.0));
    let disc = region(&Region2 { outer: Loop2::circle(v(0.0, 0.0), 5.0), holes: vec![] });
    for r in [square, disc] {
        let u = r.union(&r).unwrap();
        close(u.area(), r.area(), 1e-9);
        assert_eq!(loop_count(&u), loop_count(&r));
        let i = r.intersection(&r).unwrap();
        close(i.area(), r.area(), 1e-9);
        assert_eq!(loop_count(&i), loop_count(&r));
        assert!(r.difference(&r).unwrap().is_empty());
    }
}

#[test]
fn regions_that_share_an_edge_or_touch_at_a_corner_join() {
    let a = region(&rect(0.0, 0.0, 10.0, 10.0));
    // One shared wall: it is interior to the union and to nothing else.
    let edge = region(&rect(10.0, 0.0, 20.0, 10.0));
    let u = a.union(&edge).unwrap();
    close(u.area(), 200.0, 1e-9);
    assert_eq!(loop_count(&u), 1);
    assert!(a.intersection(&edge).unwrap().is_empty());
    close(a.difference(&edge).unwrap().area(), 100.0, 1e-9);
    // One shared point: still a single outline.
    let corner = region(&rect(10.0, 10.0, 20.0, 20.0));
    let u = a.union(&corner).unwrap();
    close(u.area(), 200.0, 1e-9);
    assert_eq!(loop_count(&u), 1);
    assert!(a.intersection(&corner).unwrap().is_empty());
    close(a.difference(&corner).unwrap().area(), 100.0, 1e-9);
}

#[test]
fn regions_with_arcs_are_exact() {
    let square = region(&rect(0.0, 0.0, 20.0, 20.0));
    let disc = region(&Region2 { outer: Loop2::circle(v(10.0, 10.0), 4.0), holes: vec![] });
    // A disc inside a square: the union is the square, the difference has a hole.
    let u = square.union(&disc).unwrap();
    close(u.area(), 400.0, 1e-9);
    assert_eq!(loop_count(&u), 1);
    close(square.intersection(&disc).unwrap().area(), PI * 16.0, 1e-9);
    let d = square.difference(&disc).unwrap();
    close(d.area(), 400.0 - PI * 16.0, 1e-9);
    close(round_trip(&d).area(), d.area(), 1e-9);
    // A disc tangent to a side from inside, and another from outside.
    let inside = region(&Region2 { outer: Loop2::circle(v(5.0, 3.0), 3.0), holes: vec![] });
    let outer = region(&rect(0.0, 0.0, 10.0, 10.0));
    close(outer.union(&inside).unwrap().area(), 100.0, 1e-9);
    close(outer.difference(&inside).unwrap().area(), 100.0 - PI * 9.0, 1e-9);
    let outside = region(&Region2 { outer: Loop2::circle(v(5.0, -3.0), 3.0), holes: vec![] });
    let u = outer.union(&outside).unwrap();
    close(u.area(), 100.0 + PI * 9.0, 1e-9);
    // The two outlines meet at the tangent point and stay two loops: each keeps its own pieces.
    assert_eq!(loop_count(&u), 2);
    assert!(outer.intersection(&outside).unwrap().is_empty());
}

#[test]
fn a_circle_and_a_rectangle_union_exactly() {
    // A radius-5 disc at a corner of a 10 × 10 square: a quarter of it is already in the square.
    let square = region(&rect(0.0, 0.0, 10.0, 10.0));
    let disc = region(&Region2 { outer: Loop2::circle(v(0.0, 0.0), 5.0), holes: vec![] });
    let quarter = PI * 25.0 / 4.0;
    let u = square.union(&disc).unwrap();
    close(u.area(), 100.0 + 3.0 * quarter, 1e-9);
    assert_eq!(loop_count(&u), 1);
    close(square.intersection(&disc).unwrap().area(), quarter, 1e-9);
    close(square.difference(&disc).unwrap().area(), 100.0 - quarter, 1e-9);
    close(disc.difference(&square).unwrap().area(), 3.0 * quarter, 1e-9);
    for face in loops_of(&u) {
        assert!(face.outer.is_closed(1e-9));
        assert!(face.outer.segs.iter().any(|s| matches!(s, cad_values::Seg2::Arc { .. })), "the arc is kept");
    }
}

#[test]
fn region_booleans_are_deterministic() {
    let a = region(&rect(0.0, 0.0, 10.0, 10.0));
    let b = region(&Region2 { outer: Loop2::circle(v(8.0, 5.0), 4.0), holes: vec![] });
    let ops: [(&str, fn(&Region, &Region) -> crate::Result<Region>); 3] =
        [("union", Region::union), ("intersection", Region::intersection), ("difference", Region::difference)];
    for (name, op) in ops {
        let first = op(&a, &b).unwrap();
        let second = op(&a, &b).unwrap();
        assert_eq!(first.to_regions(), second.to_regions(), "{name} twice");
        close(round_trip(&first).area(), first.area(), 1e-9);
    }
}

#[test]
fn region_booleans_refuse_hostile_input() {
    let square = region(&rect(0.0, 0.0, 10.0, 10.0));
    // A loop with no segments is no region at all.
    assert!(Region::from_regions(&[Region2 { outer: Loop2 { segs: vec![] }, holes: vec![] }], 0.01).is_err());
    for tol in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(Region::from_regions(&[rect(0.0, 0.0, 10.0, 10.0)], tol).is_err(), "{tol}");
    }
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(Region::from_regions(&[rect(0.0, 0.0, bad, 10.0)], 0.01).is_err(), "{bad}");
    }
    for bad in [f64::NAN, f64::INFINITY] {
        let arc =
            Region2 { outer: Loop2 { segs: vec![cad_values::Seg2::Arc { center: v(0.0, 0.0), radius: bad, start: 0.0, sweep: PI }] }, holes: vec![] };
        assert!(Region::from_regions(&[arc], 0.01).is_err(), "{bad}");
    }
    // More pieces than the crate will carry is refused, not followed.
    let many: Vec<(f64, f64)> = (0..5000).map(|i| (f64::from(i), 0.0)).collect();
    assert!(matches!(Region::from_regions(&[polygon(&many)], 0.01), Err(CamError::TooLarge(_))));
    // A tool with no radius sweeps nothing, and says so.
    let path = Toolpath { moves: vec![Move::Rapid { to: Vec3::new(0.0, 0.0, 0.0) }] };
    assert!(sweep(&path, &tool(0.0), 0.0).is_err());
    // Empty operands are the empty region.
    let e = Region::default();
    assert!(e.union(&e).unwrap().is_empty());
    assert!(e.intersection(&square).unwrap().is_empty());
    close(square.difference(&e).unwrap().area(), square.area(), 1e-9);
    assert!(square.union(&e).unwrap().to_regions() == square.to_regions());
}

#[test]
fn a_straight_cut_sweeps_a_stadium() {
    let t = tool(6.0);
    let r = 3.0;
    let path = Toolpath {
        moves: vec![
            Move::Rapid { to: Vec3::new(0.0, 0.0, 5.0) },
            Move::Feed { to: Vec3::new(0.0, 0.0, 0.0), feed: 200.0 },
            Move::Feed { to: Vec3::new(0.0, 100.0, 0.0), feed: 600.0 },
        ],
    };
    let s = sweep(&path, &t, 0.0).unwrap();
    close(s.area(), 2.0 * r * 100.0 + PI * r * r, 1e-9);
    assert_eq!(loop_count(&s), 1);
    // Twice is the same region, loop for loop and piece for piece, and it converts and back.
    assert_eq!(s.to_regions(), sweep(&path, &t, 0.0).unwrap().to_regions());
    close(round_trip(&s).area(), s.area(), 1e-9);
    // A plunge on its own is the tool disc; below the depth it cut, the sweep is empty.
    let plunge = Toolpath { moves: vec![Move::Rapid { to: Vec3::new(1.0, 2.0, 5.0) }, Move::Feed { to: Vec3::new(1.0, 2.0, 0.0), feed: 100.0 }] };
    close(sweep(&plunge, &t, 0.0).unwrap().area(), PI * r * r, 1e-9);
    assert!(sweep(&plunge, &t, -5.0).unwrap().is_empty());
    assert!(sweep(&Toolpath::default(), &t, 0.0).unwrap().is_empty());
}

#[test]
fn a_circular_cut_sweeps_an_annulus_in_either_direction() {
    let t = tool(6.0);
    let (rho, r) = (20.0, 3.0);
    let annulus = PI * ((rho + r) * (rho + r) - (rho - r) * (rho - r));
    let quarter = (PI / 4.0) * ((rho + r) * (rho + r) - (rho - r) * (rho - r)) + PI * r * r;
    for ccw in [true, false] {
        // A full turn as two half turns: a single arc move is always less than a full circle.
        let full = Toolpath {
            moves: vec![
                Move::Rapid { to: Vec3::new(rho, 0.0, 0.0) },
                Move::Arc { to: Vec3::new(-rho, 0.0, 0.0), center: v(0.0, 0.0), ccw, feed: 600.0 },
                Move::Arc { to: Vec3::new(rho, 0.0, 0.0), center: v(0.0, 0.0), ccw, feed: 600.0 },
            ],
        };
        let s = sweep(&full, &t, 0.0).unwrap();
        close(s.area(), annulus, 1e-9);
        // The inner circle is the hole.
        assert_eq!(loop_count(&s), 2, "ccw={ccw}");
        assert!(!s.contains(v(0.0, 0.0)));
        assert!(s.contains(v(rho, 0.0)));
        close(round_trip(&s).area(), s.area(), 1e-9);
        // A quarter turn, the same way round: the sector and the half disc at each end.
        let to = if ccw { v(0.0, rho) } else { v(0.0, -rho) };
        let turn = Toolpath {
            moves: vec![
                Move::Rapid { to: Vec3::new(rho, 0.0, 0.0) },
                Move::Arc { to: Vec3::new(to.x, to.y, 0.0), center: v(0.0, 0.0), ccw, feed: 600.0 },
            ],
        };
        let q = sweep(&turn, &t, 0.0).unwrap();
        close(q.area(), quarter, 1e-9);
        assert_eq!(loop_count(&q), 1, "ccw={ccw}");
    }
}

/// A 45° zigzag: the cap circles of consecutive moves meet at a shallow angle, which used to
/// leave a sub-micrometre sliver that the loops could not close over.
fn zigzag(turns: usize) -> Toolpath {
    let mut moves = vec![Move::Rapid { to: Vec3::new(0.0, 0.0, 0.0) }, Move::Feed { to: Vec3::new(0.0, 0.0, 0.0), feed: 200.0 }];
    let mut x = 0.0;
    for i in 0..turns {
        if i % 2 == 0 {
            moves.push(Move::Feed { to: Vec3::new(x, 10.0, 0.0), feed: 600.0 });
        } else {
            x += 10.0;
            moves.push(Move::Feed { to: Vec3::new(x, 0.0, 0.0), feed: 600.0 });
        }
    }
    Toolpath { moves }
}

#[test]
fn a_diagonal_zigzag_sweeps_at_every_length() {
    let t = tool(6.0);
    let mut last = 0.0;
    for turns in 2..=31 {
        let s = sweep(&zigzag(turns), &t, 0.0).unwrap();
        assert_eq!(loop_count(&s), 1, "{turns} turns");
        assert!(s.area() >= last, "turns {turns} lost area: {} < {last}", s.area());
        last = s.area();
        close(round_trip(&s).area(), s.area(), 1e-9);
    }
    assert!(last > 100.0);
    assert_eq!(sweep(&zigzag(31), &t, 0.0).unwrap().to_regions(), sweep(&zigzag(31), &t, 0.0).unwrap().to_regions());
}

#[test]
fn a_circular_move_no_wider_than_the_tool_is_refused() {
    let t = tool(6.0);
    for rho in [2.0, 3.0] {
        let path = Toolpath {
            moves: vec![
                Move::Rapid { to: Vec3::new(rho, 0.0, 0.0) },
                Move::Arc { to: Vec3::new(0.0, rho, 0.0), center: v(0.0, 0.0), ccw: true, feed: 600.0 },
            ],
        };
        assert!(matches!(sweep(&path, &t, 0.0), Err(CamError::Unsupported(_))), "{rho}");
    }
}

#[test]
fn sweep_refuses_hostile_toolpaths() {
    let t = tool(6.0);
    let good = Vec3::new(0.0, 0.0, 0.0);
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let paths = [
            Toolpath { moves: vec![Move::Rapid { to: good }, Move::Feed { to: Vec3::new(bad, 0.0, 0.0), feed: 600.0 }] },
            Toolpath { moves: vec![Move::Rapid { to: Vec3::new(bad, 0.0, 0.0) }, Move::Feed { to: good, feed: 600.0 }] },
            Toolpath {
                moves: vec![Move::Rapid { to: good }, Move::Arc { to: Vec3::new(10.0, 0.0, 0.0), center: v(bad, 0.0), ccw: true, feed: 600.0 }],
            },
            Toolpath { moves: vec![Move::Rapid { to: good }, Move::Feed { to: Vec3::new(10.0, 0.0, bad), feed: 600.0 }] },
        ];
        for path in paths {
            assert!(sweep(&path, &t, 0.0).is_err(), "{bad}");
        }
    }
    assert!(sweep(&Toolpath { moves: vec![Move::Rapid { to: good }] }, &t, f64::NAN).is_err());
}

#[test]
fn cutting_a_region_takes_the_swept_area_away() {
    let t = tool(6.0);
    let r = 3.0;
    let square = region(&rect(0.0, 0.0, 20.0, 20.0));
    // A plunge at the centre removes the tool disc.
    let centre = Toolpath { moves: vec![Move::Rapid { to: Vec3::new(10.0, 10.0, 5.0) }, Move::Feed { to: Vec3::new(10.0, 10.0, 0.0), feed: 100.0 }] };
    let rest = square.difference(&sweep(&centre, &t, 0.0).unwrap()).unwrap();
    close(rest.area(), 400.0 - PI * r * r, 1e-9);
    assert_eq!(loop_count(&rest), 2);
    // A pass right across the square takes a band 2r wide with it, and leaves two pieces.
    let across = Toolpath {
        moves: vec![
            Move::Rapid { to: Vec3::new(-10.0, 10.0, 5.0) },
            Move::Feed { to: Vec3::new(-10.0, 10.0, 0.0), feed: 200.0 },
            Move::Feed { to: Vec3::new(30.0, 10.0, 0.0), feed: 600.0 },
        ],
    };
    let rest = square.difference(&sweep(&across, &t, 0.0).unwrap()).unwrap();
    close(rest.area(), 400.0 - 2.0 * r * 20.0, 1e-9);
    assert_eq!(loop_count(&rest), 2);
}

#[test]
fn a_cut_that_crosses_one_wall_leaves_a_notch() {
    let a = region(&rect(0.0, 0.0, 10.0, 10.0));
    // A 4 × 4 square straddling the left wall: 3 × 4 of it is inside, and the notch opens out.
    let b = region(&rect(-1.0, 3.0, 3.0, 7.0));
    let d = a.difference(&b).unwrap();
    close(d.area(), 100.0 - 12.0, 1e-9);
    assert_eq!(loop_count(&d), 1);
    close(round_trip(&d).area(), 88.0, 1e-9);
    assert!(!d.contains(v(1.0, 5.0)));
    assert!(d.contains(v(5.0, 5.0)));
}

#[test]
fn near_coincident_regions_are_handled() {
    let a = region(&rect(0.0, 0.0, 10.0, 10.0));
    // Offset by less than the on-boundary tolerance: the two walls count as one region.
    let same = region(&rect(1e-10, 0.0, 10.0 + 1e-10, 10.0));
    close(a.union(&same).unwrap().area(), 100.0, 1e-6);
    assert!(a.difference(&same).unwrap().is_empty());
    // Offset by more: the strip one of them adds or loses is 10δ wide. Above the join tolerance
    // it is carried exactly; below it, it is the sliver the loops close across, and the union
    // still comes out right rather than failing.
    for d in [1e-8, 1e-6, 1e-3] {
        let b = region(&rect(d, 0.0, 10.0 + d, 10.0));
        let u = a.union(&b).unwrap();
        close(u.area(), 100.0 + 10.0 * d, 1e-4);
        assert_eq!(loop_count(&u), 1, "union at {d}");
        let diff = a.difference(&b).unwrap();
        assert_eq!(loop_count(&diff), 1, "difference at {d}");
        assert!(diff.area() >= 0.0 && diff.area() <= 10.0 * d + 1e-9, "difference at {d}: {}", diff.area());
        if d > 1e-6 {
            close(diff.area(), 10.0 * d, 1e-9);
        }
    }
}

// ---- the remaining region per depth level ----

fn stock_of(target: &[Region2], t: &Tool, levels: &[f64]) -> Stock {
    Stock::new(target, t, levels, 0.01).unwrap()
}

#[test]
fn a_straight_cut_leaves_the_square_minus_its_stadium() {
    let t = tool(4.0);
    let r = t.radius();
    let square = rect(0.0, 0.0, 20.0, 20.0);
    let mut stock = stock_of(std::slice::from_ref(&square), &t, &[0.0]);
    close(stock.remaining_area(), 400.0, 1e-9);
    // Two 14 mm passes across the middle, 2 mm apart, each entered by a plunge inside its own
    // stadium so that the plunge adds nothing to the area swept.
    let path = Toolpath {
        moves: vec![
            Move::Rapid { to: Vec3::new(3.0, 10.0, 5.0) },
            Move::Feed { to: Vec3::new(3.0, 10.0, 0.0), feed: 200.0 },
            Move::Feed { to: Vec3::new(17.0, 10.0, 0.0), feed: 600.0 },
            Move::Rapid { to: Vec3::new(3.0, 8.0, 5.0) },
            Move::Feed { to: Vec3::new(3.0, 8.0, 0.0), feed: 200.0 },
            Move::Feed { to: Vec3::new(17.0, 8.0, 0.0), feed: 600.0 },
        ],
    };
    // A pass of length L wholly inside the square sweeps 2RL + πR².
    let one = 2.0 * r * 14.0 + PI * r * r;
    stock.cut_to(0, &path, 3).unwrap();
    close(stock.remaining_area(), 400.0 - one, 1e-6);
    // The square with one hole in it: stock above the pass and below it.
    let rest = stock.remaining(0).unwrap();
    assert_eq!(loop_count(rest), 2);
    assert!(rest.contains(v(10.0, 15.0)) && rest.contains(v(10.0, 5.0)));
    assert!(!rest.contains(v(10.0, 10.0)));
    // The second pass is a stepover below the first, so the two stadia overlap in a rectangle
    // 14 mm by (2R − stepover) and, at each end, in the lens where one end disc meets the other.
    let stepover = 2.0;
    let lens = 2.0 * r * r * (stepover / (2.0 * r)).det_acos() - 0.5 * stepover * (4.0 * r * r - stepover * stepover).sqrt();
    let both = 2.0 * one - (14.0 * (2.0 * r - stepover) + lens);
    stock.cut_to(0, &path, path.moves.len()).unwrap();
    close(stock.remaining_area(), 400.0 - both, 1e-6);
    assert_eq!(loop_count(stock.remaining(0).unwrap()), 2);
}

#[test]
fn a_pocket_leaves_only_what_the_tool_cannot_reach() {
    let t = tool(6.0);
    let r = t.radius();
    let square = rect(0.0, 0.0, 40.0, 30.0);
    let params = PocketParams { stepover: 2.5, climb: true, stock_to_leave: 0.0, tolerance: 0.01, ramp_angle: 0.0 };
    let path = pocket(std::slice::from_ref(&square), &t, &params, &cut(0.0, 0.0, 1.0)).unwrap();
    let mut stock = stock_of(std::slice::from_ref(&square), &t, &[0.0]);
    stock.cut_to(0, &path, path.moves.len()).unwrap();
    // The tool centre reaches the square eroded by the radius, and the disc grown back from there
    // misses one corner sliver per corner: r² − ¼πr² each. Once the stepover covers that reach it
    // does not change the corners; the 3.0 regression below runs this target at the stepover that
    // used to stop the path at the link (12,12)->(9,9). The region arithmetic still merges a wall
    // narrower than JOIN_TOL (1e-6 mm) with what it borders, so a sub-micron strip is not carried
    // exactly; that is a separate limitation and is not exercised here.
    let corner = r * r - 0.25 * PI * r * r;
    close(stock.remaining_area(), 4.0 * corner, 1e-6);
    assert!(stock.remaining(0).unwrap().contains(v(0.5, 0.5)));
    assert!(!stock.remaining(0).unwrap().contains(v(20.0, 15.0)));
}

#[test]
fn a_pocket_at_a_stepover_that_used_to_fail_leaves_the_same_corners() {
    // This is the 40x30 path that used to stop at move 7, the link (12,12)->(9,9), when the
    // region arithmetic could not close its loops. #6 fixed the tangential and right-angle joins,
    // so the sweep and the stock now accept it and leave the same four corner slivers:
    // 4(r² − ¼πr²) = 36 − 9π = 7.725666 mm².
    let t = tool(6.0);
    let r = t.radius();
    let square = rect(0.0, 0.0, 40.0, 30.0);
    let params = PocketParams { stepover: 3.0, climb: true, stock_to_leave: 0.0, tolerance: 0.01, ramp_angle: 0.0 };
    let path = pocket(std::slice::from_ref(&square), &t, &params, &cut(0.0, 0.0, 1.0)).unwrap();
    let mut stock = stock_of(std::slice::from_ref(&square), &t, &[0.0]);
    stock.cut_to(0, &path, path.moves.len()).unwrap();
    let corner = r * r - 0.25 * PI * r * r;
    close(stock.remaining_area(), 4.0 * corner, 1e-6);
    assert!(stock.remaining(0).unwrap().contains(v(0.5, 0.5)));
    assert!(!stock.remaining(0).unwrap().contains(v(20.0, 15.0)));
}

#[test]
fn a_u_shaped_prefix_is_swept_and_subtracted() {
    // The plain three-move U (35,14)->(5,14)->(5,22)->(35,22) with a d=4 tool; its difference
    // used to leave a chain that could not close (#6). The sweep is the three stadia less the two
    // right-angle corner overlaps (r² + ¾πr² each) = 264 + 6π mm², so a 40x40 square keeps
    // 1600 − (264 + 6π) = 1336 − 6π = 1317.1504 mm².
    let t = tool(4.0);
    let square = rect(0.0, 0.0, 40.0, 40.0);
    let path = Toolpath {
        moves: vec![
            Move::Rapid { to: Vec3::new(35.0, 14.0, 0.0) },
            Move::Feed { to: Vec3::new(5.0, 14.0, 0.0), feed: 600.0 },
            Move::Feed { to: Vec3::new(5.0, 22.0, 0.0), feed: 600.0 },
            Move::Feed { to: Vec3::new(35.0, 22.0, 0.0), feed: 600.0 },
        ],
    };
    let mut stock = stock_of(std::slice::from_ref(&square), &t, &[0.0]);
    stock.cut_to(0, &path, path.moves.len()).unwrap();
    close(stock.remaining_area(), 1600.0 - (264.0 + 6.0 * PI), 1e-6);
    let rest = stock.remaining(0).unwrap();
    assert!(rest.contains(v(20.0, 2.0)));
    assert!(!rest.contains(v(20.0, 14.0)), "inside the U's bottom band");
}

#[test]
fn an_empty_path_and_a_path_above_the_level_leave_the_whole_target() {
    let t = tool(6.0);
    let square = rect(0.0, 0.0, 20.0, 20.0);
    let mut stock = stock_of(std::slice::from_ref(&square), &t, &[0.0, -5.0]);
    stock.cut_to(0, &Toolpath::default(), 0).unwrap();
    close(stock.remaining_area(), 800.0, 1e-9);
    // A cut at z = 2 reaches neither level.
    let above = Toolpath { moves: vec![Move::Rapid { to: Vec3::new(2.0, 10.0, 2.0) }, Move::Feed { to: Vec3::new(18.0, 10.0, 2.0), feed: 600.0 }] };
    stock.cut_to(0, &above, 2).unwrap();
    stock.cut_to(1, &above, 2).unwrap();
    close(stock.remaining_area(), 800.0, 1e-9);
    close(stock.remaining(0).unwrap().area(), 400.0, 1e-9);
}

#[test]
fn sweeping_in_steps_equals_one_sweep_of_every_move() {
    let t = tool(6.0);
    let square = rect(0.0, 0.0, 40.0, 30.0);
    let params = PocketParams { stepover: 4.0, climb: false, stock_to_leave: 0.0, tolerance: 0.01, ramp_angle: 0.0 };
    let path = pocket(std::slice::from_ref(&square), &t, &params, &cut(0.0, 0.0, 1.0)).unwrap();
    let target = region(&square);
    let mut stock = stock_of(std::slice::from_ref(&square), &t, &[0.0]);
    for k in [1usize, 4, 11, 37, path.moves.len()] {
        let k = k.min(path.moves.len());
        stock.cut_to(0, &path, k).unwrap();
        let batch = target.difference(&sweep(&Toolpath { moves: path.moves[..k].to_vec() }, &t, 0.0).unwrap()).unwrap();
        let left = stock.remaining(0).unwrap();
        close(left.area(), batch.area(), 1e-9);
        // Neither region holds a point the other does not.
        close(left.difference(&batch).unwrap().area(), 0.0, 1e-9);
        close(batch.difference(left).unwrap().area(), 0.0, 1e-9);
    }
}

#[test]
fn the_remaining_area_never_grows_as_the_cut_advances() {
    let t = tool(6.0);
    let square = rect(0.0, 0.0, 20.0, 20.0);
    let params = PocketParams { stepover: 3.0, climb: true, stock_to_leave: 0.0, tolerance: 0.01, ramp_angle: 0.0 };
    let path = pocket(std::slice::from_ref(&square), &t, &params, &cut(0.0, 0.0, 1.0)).unwrap();
    let mut stock = stock_of(std::slice::from_ref(&square), &t, &[0.0]);
    let mut last = stock.remaining_area();
    for k in 0..=path.moves.len() {
        stock.cut_to(0, &path, k).unwrap();
        let now = stock.remaining_area();
        assert!(now <= last + 1e-9, "the remaining area grew from {last} to {now} at move {k}");
        last = now;
    }
    assert!(last < 400.0);
}

#[test]
fn cutting_one_level_leaves_the_other_levels_alone() {
    let t = tool(6.0);
    let square = rect(0.0, 0.0, 20.0, 20.0);
    let mut stock = stock_of(std::slice::from_ref(&square), &t, &[0.0, -2.0]);
    // The first pass cuts at z = 0; the ramp down to −2 ends elsewhere, so it reaches no level
    // here, and the last cut ends at −2, so only the second level sees it.
    let path = Toolpath {
        moves: vec![
            Move::Rapid { to: Vec3::new(2.0, 10.0, 5.0) },
            Move::Feed { to: Vec3::new(2.0, 10.0, 0.0), feed: 200.0 },
            Move::Feed { to: Vec3::new(18.0, 10.0, 0.0), feed: 600.0 },
            Move::Feed { to: Vec3::new(2.0, 10.0, -2.0), feed: 200.0 },
            Move::Feed { to: Vec3::new(18.0, 10.0, -2.0), feed: 600.0 },
        ],
    };
    stock.cut_to(0, &path, 3).unwrap();
    close(stock.remaining(1).unwrap().area(), 400.0, 1e-9);
    let shallow = stock.remaining(0).unwrap().area();
    assert!(shallow < 400.0);
    stock.cut_to(1, &path, path.moves.len()).unwrap();
    close(stock.remaining(0).unwrap().area(), shallow, 1e-9);
    assert!(stock.remaining(1).unwrap().area() < 400.0);
}

#[test]
fn has_width_is_false_once_only_slivers_remain() {
    // A 9.8 mm radius tool across the middle leaves a 0.2 mm strip at the top and one at the
    // bottom, each 20 mm long.
    let t = tool(19.6);
    let square = rect(0.0, 0.0, 20.0, 20.0);
    let mut stock = stock_of(std::slice::from_ref(&square), &t, &[0.0]);
    let path = Toolpath {
        moves: vec![
            // Enter and leave the square outside it, so the plunge cuts nothing inside.
            Move::Rapid { to: Vec3::new(-10.0, 10.0, 5.0) },
            Move::Feed { to: Vec3::new(-10.0, 10.0, 0.0), feed: 200.0 },
            Move::Feed { to: Vec3::new(30.0, 10.0, 0.0), feed: 600.0 },
        ],
    };
    stock.cut_to(0, &path, path.moves.len()).unwrap();
    close(stock.remaining_area(), 2.0 * 20.0 * 0.2, 1e-6);
    assert!(!stock.has_width(0, 0.5).unwrap());
    assert!(stock.has_width(0, 0.1).unwrap());
    close(stock.remaining_area(), 8.0, 1e-6);
}

#[test]
fn the_same_path_and_levels_give_the_same_regions() {
    let t = tool(6.0);
    let square = rect(0.0, 0.0, 40.0, 30.0);
    let params = PocketParams { stepover: 2.5, climb: true, stock_to_leave: 0.0, tolerance: 0.01, ramp_angle: 0.0 };
    let path = pocket(std::slice::from_ref(&square), &t, &params, &cut(0.0, 0.0, 1.0)).unwrap();
    let build = || {
        let mut stock = stock_of(std::slice::from_ref(&square), &t, &[0.0, -1.0]);
        stock.cut_to(0, &path, path.moves.len()).unwrap();
        stock.cut_to(1, &path, path.moves.len()).unwrap();
        stock
    };
    let a = build();
    let b = build();
    assert_eq!(a.remaining(0).unwrap().to_regions(), b.remaining(0).unwrap().to_regions());
    assert_eq!(a.remaining(1).unwrap().to_regions(), b.remaining(1).unwrap().to_regions());
    close(a.remaining_area(), b.remaining_area(), 0.0);
    assert_eq!(a.levels(), b.levels());
    close(a.target().area(), 1200.0, 1e-9);
}

#[test]
fn the_stock_refuses_hostile_input() {
    let t = tool(6.0);
    let square = rect(0.0, 0.0, 20.0, 20.0);
    // No target, no level, a level that is not a number, no tolerance, a tool that is not one, a
    // tool that cannot enter the target.
    assert!(Stock::new(&[], &t, &[0.0], 0.01).is_err());
    assert!(Stock::new(std::slice::from_ref(&square), &t, &[], 0.01).is_err());
    assert!(Stock::new(std::slice::from_ref(&square), &t, &[f64::NAN], 0.01).is_err());
    assert!(Stock::new(std::slice::from_ref(&square), &t, &[0.0], 0.0).is_err());
    assert!(Stock::new(std::slice::from_ref(&square), &tool(0.0), &[0.0], 0.01).is_err());
    assert!(Stock::new(std::slice::from_ref(&square), &tool(60.0), &[0.0], 0.01).is_err());
    let mut stock = stock_of(std::slice::from_ref(&square), &t, &[0.0]);
    let path = Toolpath { moves: vec![Move::Rapid { to: Vec3::new(2.0, 10.0, 0.0) }, Move::Feed { to: Vec3::new(18.0, 10.0, 0.0), feed: 600.0 }] };
    // A level the stock does not have, and a move the path does not have.
    assert!(stock.cut_to(1, &path, 1).is_err());
    assert!(stock.cut_to(0, &path, 3).is_err());
    assert!(stock.remaining(1).is_err());
    assert_eq!(stock.levels(), &[0.0]);
    assert!(stock.has_width(1, 0.5).is_err());
    assert!(stock.has_width(0, 0.0).is_err());
    assert!(stock.has_width(0, f64::INFINITY).is_err());
    stock.cut_to(0, &path, 2).unwrap();
    // A level is never swept back.
    assert!(stock.cut_to(0, &path, 1).is_err());
    // A coordinate that is not a number, and a circular move the tool radius cannot carry.
    let bad = Toolpath { moves: vec![Move::Feed { to: Vec3::new(f64::NAN, 10.0, 0.0), feed: 600.0 }] };
    assert!(stock_of(std::slice::from_ref(&square), &t, &[0.0]).cut_to(0, &bad, 1).is_err());
    let tight = Toolpath {
        moves: vec![
            Move::Feed { to: Vec3::new(10.0, 10.0, 0.0), feed: 600.0 },
            Move::Arc { to: Vec3::new(10.0, 11.0, 0.0), center: Vec2::new(10.0, 10.5), ccw: true, feed: 600.0 },
        ],
    };
    assert!(stock_of(std::slice::from_ref(&square), &t, &[0.0]).cut_to(0, &tight, 2).is_err());
}

#[test]
fn a_cleared_level_is_ok_empty_and_a_bad_index_is_an_error() {
    // A 10x10 target and an 8 mm tool; three passes across it clear it completely.
    let t = tool(8.0);
    let square = rect(0.0, 0.0, 10.0, 10.0);
    let path = Toolpath {
        moves: vec![
            Move::Rapid { to: Vec3::new(-1.0, 1.0, 2.0) },
            Move::Feed { to: Vec3::new(-1.0, 1.0, 0.0), feed: 200.0 },
            Move::Feed { to: Vec3::new(11.0, 1.0, 0.0), feed: 600.0 },
            Move::Feed { to: Vec3::new(-1.0, 5.0, 0.0), feed: 600.0 },
            Move::Feed { to: Vec3::new(11.0, 5.0, 0.0), feed: 600.0 },
            Move::Feed { to: Vec3::new(-1.0, 9.0, 0.0), feed: 600.0 },
            Move::Feed { to: Vec3::new(11.0, 9.0, 0.0), feed: 600.0 },
        ],
    };
    let mut stock = stock_of(std::slice::from_ref(&square), &t, &[0.0]);
    stock.cut_to(0, &path, path.moves.len()).unwrap();
    let rest = stock.remaining(0).unwrap();
    assert!(rest.is_empty());
    close(rest.area(), 0.0, 1e-12);
    close(stock.remaining_area(), 0.0, 1e-12);
    assert!(stock.remaining_area().is_sign_positive(), "a cleared level reported -0");
    // A level the stock does not have is an error, never a silent empty region.
    assert!(stock.remaining(1).is_err());
}

#[test]
fn cutting_to_the_cursor_is_a_no_op() {
    let t = tool(6.0);
    let square = rect(0.0, 0.0, 20.0, 20.0);
    let mut stock = stock_of(std::slice::from_ref(&square), &t, &[0.0]);
    let path = Toolpath {
        moves: vec![Move::Feed { to: Vec3::new(2.0, 10.0, 0.0), feed: 200.0 }, Move::Feed { to: Vec3::new(18.0, 10.0, 0.0), feed: 600.0 }],
    };
    let before = stock.remaining_area();
    stock.cut_to(0, &path, 0).unwrap();
    close(stock.remaining_area(), before, 0.0);
    stock.cut_to(0, &path, 1).unwrap();
    let after = stock.remaining_area();
    assert!(after < before);
    stock.cut_to(0, &path, 1).unwrap();
    close(stock.remaining_area(), after, 0.0);
}

#[test]
fn an_increment_longer_than_the_cap_is_a_typed_error() {
    let t = tool(6.0);
    let square = rect(0.0, 0.0, 20.0, 20.0);
    let mut path = Toolpath { moves: vec![Move::Rapid { to: Vec3::new(2.0, 10.0, 0.0) }] };
    path.moves.extend(std::iter::repeat_n(Move::Dwell { seconds: 0.0 }, MAX_INCREMENT_MOVES));
    let mut stock = stock_of(std::slice::from_ref(&square), &t, &[0.0]);
    let err = stock.cut_to(0, &path, MAX_INCREMENT_MOVES + 1).unwrap_err();
    assert!(matches!(err, CamError::TooLarge(_)), "unexpected error: {err}");
    // The cap-sized increment is accepted, and the next call sweeps only the move after it.
    stock.cut_to(0, &path, MAX_INCREMENT_MOVES).unwrap();
    stock.cut_to(0, &path, MAX_INCREMENT_MOVES + 1).unwrap();
    close(stock.remaining_area(), 400.0, 1e-9);
}

#[test]
fn a_stock_refuses_more_levels_than_one_operation_may_have() {
    let t = tool(6.0);
    let square = rect(0.0, 0.0, 20.0, 20.0);
    let levels = vec![0.0; MAX_LEVELS + 1];
    assert!(matches!(Stock::new(std::slice::from_ref(&square), &t, &levels, 0.01), Err(CamError::TooLarge(_))));
}

#[test]
fn a_pocket_link_that_touches_a_ring_stitches() {
    // Exact paths whose link stadium puts a cap circle on a ring's corner arc: the winding ray
    // runs through the tangential cusp, which used to classify the link's wall as inside and
    // leave a chain that could not close. The swept area is the pocket with the tool's rounded
    // wall: w * h - r^2 (4 - pi).
    let t = tool(6.0);
    for (w, h, stepover) in [(40.0, 30.0, 3.0), (20.0, 20.0, 4.0), (60.0, 20.0, 4.0)] {
        let params = PocketParams { stepover, climb: true, stock_to_leave: 0.0, tolerance: 0.01, ramp_angle: 0.0 };
        let path = pocket(&[rect(0.0, 0.0, w, h)], &t, &params, &cut(0.0, -2.0, 2.0)).unwrap();
        let s = sweep(&path, &t, -2.0).unwrap();
        close(s.area(), w * h - 9.0 * (4.0 - PI), 1e-9);
        assert_eq!(loop_count(&s), 1, "{w}x{h} stepover {stepover}");
        close(round_trip(&s).area(), s.area(), 1e-9);
    }
}

#[test]
fn two_tangent_circles_union_and_difference() {
    // A minimal tangent touch: the outlines meet at one point and stay two loops.
    let a = region(&Region2 { outer: Loop2::circle(v(0.0, 0.0), 5.0), holes: vec![] });
    let b = region(&Region2 { outer: Loop2::circle(v(10.0, 0.0), 5.0), holes: vec![] });
    let u = a.union(&b).unwrap();
    close(u.area(), 50.0 * PI, 1e-9);
    assert_eq!(loop_count(&u), 2);
    assert!(a.intersection(&b).unwrap().is_empty());
    close(a.difference(&b).unwrap().area(), 25.0 * PI, 1e-9);
    assert_eq!(loop_count(&a.difference(&b).unwrap()), 1);
    close(round_trip(&u).area(), 50.0 * PI, 1e-9);
    assert!(u.contains(v(4.0, 0.0)) && u.contains(v(6.0, 0.0)));
    assert!(!u.contains(v(5.0, 0.1)));
}

#[test]
fn a_grazing_arc_end_counts_by_its_vertical_motion() {
    use crate::piece::Piece;
    use crate::region::crossings;
    // A ray at the circle's bottom tangent (y = -3). The sign is the side the arc is on just
    // inside the end, which is second-order and the same for either direction of travel.
    let p = v(-1.0, -3.0);
    let cases = [
        ("start, sweep +", 270.0f64.to_radians(), 90.0f64.to_radians(), 1.0),
        ("start, sweep -", 270.0f64.to_radians(), -90.0f64.to_radians(), 1.0),
        ("end, sweep +", 180.0f64.to_radians(), 90.0f64.to_radians(), -1.0),
        ("end, sweep -", 360.0f64.to_radians(), -90.0f64.to_radians(), -1.0),
    ];
    for (name, a0, sweep, expected) in cases {
        let piece = Piece::Arc { c: v(0.0, 0.0), r: 3.0, a0, sweep };
        assert!(close_eq(crossings(&piece, p), expected), "{name}: {} instead of {expected}", crossings(&piece, p));
    }
}

fn close_eq(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-12
}

#[test]
fn a_tangent_cusp_on_a_hole_does_not_flip_the_winding() {
    // The U-shaped band from the pocket tangency as a hole: its arcs are traversed clockwise
    // (negative sweeps) and the two left cap halves meet in a cusp at (12, 15). A grazing end
    // must count by the vertical motion just inside it, not by the direction of travel, or a
    // point outside the part reads as inside.
    let u = Loop2 {
        segs: vec![
            cad_values::Seg2::Line { a: v(12.0, 9.0), b: v(28.0, 9.0) },
            cad_values::Seg2::Arc { center: v(28.0, 12.0), radius: 3.0, start: -PI / 2.0, sweep: PI / 2.0 },
            cad_values::Seg2::Line { a: v(31.0, 12.0), b: v(31.0, 18.0) },
            cad_values::Seg2::Arc { center: v(28.0, 18.0), radius: 3.0, start: 0.0, sweep: PI / 2.0 },
            cad_values::Seg2::Line { a: v(28.0, 21.0), b: v(12.0, 21.0) },
            cad_values::Seg2::Arc { center: v(12.0, 18.0), radius: 3.0, start: PI / 2.0, sweep: PI },
            cad_values::Seg2::Arc { center: v(12.0, 12.0), radius: 3.0, start: PI / 2.0, sweep: PI },
        ],
    };
    let holed = region(&Region2 { outer: rect(0.0, 0.0, 40.0, 30.0).outer, holes: vec![u] });
    assert!(holed.contains(v(9.0, 15.0)), "west of the cusp is material");
    assert!(holed.contains(v(33.0, 15.0)), "east of the hole is material");
    assert!(!holed.contains(v(13.0, 15.0)), "east of the cusp is the hole");
    assert!(!holed.contains(v(-1.0, 15.0)), "west of the part is outside");
    let inside = region(&rect(2.0, 14.0, 4.0, 16.0));
    close(holed.union(&inside).unwrap().area(), holed.area(), 1e-9);
    close(holed.difference(&inside).unwrap().area(), holed.area() - 4.0, 1e-9);
    let outside = region(&rect(-5.0, 14.0, -3.0, 16.0));
    close(holed.union(&outside).unwrap().area(), holed.area() + 4.0, 1e-9);
    assert_eq!(loop_count(&holed.union(&outside).unwrap()), loop_count(&holed) + 1);
}

#[test]
fn a_plain_u_shaped_sweep_can_be_subtracted() {
    // Three moves forming a U, tool diameter 4. The sweep is one U-shaped band; its area is the
    // three stadia less the two right-angle corner overlaps, each r^2 + (3/4) pi r^2.
    let t = tool(4.0);
    let r = t.radius();
    let u = Toolpath {
        moves: vec![
            Move::Rapid { to: Vec3::new(35.0, 14.0, 0.0) },
            Move::Feed { to: Vec3::new(5.0, 14.0, 0.0), feed: 600.0 },
            Move::Feed { to: Vec3::new(5.0, 22.0, 0.0), feed: 600.0 },
            Move::Feed { to: Vec3::new(35.0, 22.0, 0.0), feed: 600.0 },
        ],
    };
    let band_area = 2.0 * r * 30.0 + PI * r * r + 2.0 * r * 8.0 + PI * r * r + 2.0 * r * 30.0 + PI * r * r - 2.0 * (r * r + 0.75 * PI * r * r);
    let band = sweep(&u, &t, 0.0).unwrap();
    close(band.area(), band_area, 1e-9);
    assert_eq!(loop_count(&band), 1);
    let square = region(&rect(0.0, 0.0, 40.0, 40.0));
    let rest = square.difference(&band).unwrap();
    close(rest.area(), 1600.0 - band_area, 1e-9);
    let faces = loops_of(&rest);
    assert_eq!(faces.len(), 1);
    assert_eq!(faces[0].holes.len(), 1, "the U is a hole in the square");
    close(round_trip(&rest).area(), rest.area(), 1e-9);
    assert!(rest.contains(v(20.0, 2.0)));
    assert!(!rest.contains(v(20.0, 14.0)), "inside the U's bottom band");
}

#[test]
fn a_ray_through_a_cap_endpoint_counts_the_crossing() {
    // A vertical cut with a d=4 tool: the point (9,30) is inside the top cap, and the ray from
    // it runs through the cap's two diameter endpoints at (8,30) and (12,30), where the tangents
    // are steep. Exactly one of those endpoints must count.
    let t = tool(4.0);
    let path = Toolpath { moves: vec![Move::Rapid { to: Vec3::new(10.0, 10.0, 0.0) }, Move::Feed { to: Vec3::new(10.0, 30.0, 0.0), feed: 600.0 }] };
    let s = sweep(&path, &t, 0.0).unwrap();
    assert!(s.contains(v(9.0, 30.0)), "on the cap diameter's level, inside the stadium");
    assert!(s.contains(v(9.0, 30.0 + 1e-7)));
    assert!(s.contains(v(9.0, 30.0 - 1e-7)));
    assert!(!s.contains(v(7.0, 30.0)));
}

#[test]
fn a_stadium_cap_endpoint_meets_a_small_rectangle() {
    let t = tool(4.0);
    let path = Toolpath { moves: vec![Move::Rapid { to: Vec3::new(10.0, 10.0, 0.0) }, Move::Feed { to: Vec3::new(10.0, 30.0, 0.0), feed: 600.0 }] };
    let s = sweep(&path, &t, 0.0).unwrap();
    let r = region(&rect(3.0, 29.0, 9.0, 31.0));
    let u = s.union(&r).unwrap();
    let i = s.intersection(&r).unwrap();
    let d = s.difference(&r).unwrap();
    close(u.area() + i.area(), s.area() + r.area(), 1e-9);
    close(d.area(), s.area() - i.area(), 1e-9);
    close(r.difference(&s).unwrap().area(), r.area() - i.area(), 1e-9);
    assert_eq!(loop_count(&u), 1);
    assert_eq!(loop_count(&d), 1);
    close(round_trip(&u).area(), u.area(), 1e-9);
    close(round_trip(&d).area(), d.area(), 1e-9);
}

#[test]
fn a_lens_whose_arcs_share_endpoints_on_the_ray() {
    // A lens between (-5,0) and (5,0): two equal circular arcs bowing down and up, so both
    // shared endpoints sit on the ray y = 0 with steep tangents. Tested as a wall and as a hole.
    let (a, b) = (5.0f64, 4.0f64);
    let rr = (a * a + b * b).sqrt();
    let lower_start = (-b).det_atan2(-a);
    let lower_sweep = ((-b).det_atan2(a) - lower_start).rem_euclid(TAU);
    let upper_start = b.det_atan2(a);
    let upper_sweep = (b.det_atan2(-a) - upper_start).rem_euclid(TAU);
    let lens_r2 = Region2 {
        outer: Loop2 {
            segs: vec![
                cad_values::Seg2::Arc { center: v(0.0, b), radius: rr, start: lower_start, sweep: lower_sweep },
                cad_values::Seg2::Arc { center: v(0.0, -b), radius: rr, start: upper_start, sweep: upper_sweep },
            ],
        },
        holes: vec![],
    };
    let segment = rr * rr * (b / rr).det_acos() - b * (rr * rr - b * b).sqrt();
    let lens_area = 2.0 * segment;
    let lens = region(&lens_r2);
    close(lens.area(), lens_area, 1e-9);
    assert!(lens.contains(v(0.0, 0.0)), "inside the lens");
    // The ray from (-6,0) crosses both shared endpoints, which sit on it with steep tangents.
    assert!(!lens.contains(v(-6.0, 0.0)), "outside, with both endpoints on the ray");
    assert!(lens.contains(v(0.0, 1.0)));
    assert!(!lens.contains(v(0.0, 3.0)));
    // Wall form: the lens against the right half-plane.
    let right = region(&rect(0.0, -10.0, 10.0, 10.0));
    let u = lens.union(&right).unwrap();
    let i = lens.intersection(&right).unwrap();
    let d = lens.difference(&right).unwrap();
    close(i.area(), lens_area / 2.0, 1e-9);
    close(d.area(), lens_area / 2.0, 1e-9);
    close(u.area(), right.area() + lens_area / 2.0, 1e-9);
    assert_eq!(loop_count(&u), 1);
    close(round_trip(&u).area(), u.area(), 1e-9);
    // Hole form: a square with the lens cut out.
    let square = region(&rect(-20.0, -20.0, 20.0, 20.0));
    let holed = square.difference(&lens).unwrap();
    close(holed.area(), 1600.0 - lens_area, 1e-9);
    let faces = loops_of(&holed);
    assert_eq!(faces.len(), 1);
    assert_eq!(faces[0].holes.len(), 1);
    assert!(!holed.contains(v(0.0, 0.0)));
    assert!(holed.contains(v(0.0, 3.0)));
    close(round_trip(&holed).area(), holed.area(), 1e-9);
}
/// The worst non-exempt cutting move of an emitted path, measured at `step` millimetres, and its
/// index. The exemption is the report's own - entry moves and links, exactly as the acceptance
/// takes them - and no move is exempt for any other reason.
fn worst_cut(regions: &[Region2], t: &Tool, out: &LimitedPath, step: f64, limit: f64) -> (f64, usize) {
    let bound = limit + ANGLE_SLACK;
    let report = engagement(regions, t, &out.path, &EngagementParams { limit: bound, step, max_samples: MAX_SAMPLES, rpm: None }).unwrap();
    let mut exempt = out.report.entry_moves.clone();
    exempt.extend(out.report.link_moves.iter().copied());
    let mut worst = (0.0f64, 0usize);
    for m in &report.moves {
        assert!(
            !(m.over && !exempt.contains(&m.index)),
            "move {} measures {:.1}° over a {:.0}° limit and is neither an entry nor a link",
            m.index,
            m.max_arc.to_degrees(),
            limit.to_degrees()
        );
        if m.kind == MoveKind::Cut && !exempt.contains(&m.index) && m.max_arc > worst.0 {
            worst = (m.max_arc, m.index);
        }
    }
    worst
}

/// A tight limit holds on the L, reflex corner and all: with the corrected judge the measured peak
/// follows the step (40.9° at 60°, 47.2° at 70°, 59.1° at 90°), so the 60° refusal this
/// operation used to make was the old over-count at a reflex corner, not the geometry. Every case
/// is measured at the acceptance's 0.1 mm and again at 0.05 mm.
#[test]
fn a_tight_limit_holds_on_the_l() {
    let c = cut(0.0, -2.0, 2.0);
    let t = tool(6.0);
    let l = polygon(&[(0.0, 0.0), (40.0, 0.0), (40.0, 20.0), (20.0, 20.0), (20.0, 40.0), (0.0, 40.0)]);
    let regions = std::slice::from_ref(&l);
    for (deg, expect, cut_length) in [(60.0f64, 40.91f64, 2044.0f64), (70.0, 47.17, 1516.0), (90.0, 59.09, 952.0)] {
        let limit = deg.to_radians();
        let out =
            limited_pocket(regions, &t, &limited_params(limit, Corner::Turn), &c).unwrap_or_else(|e| panic!("the L holds {deg} degrees now: {e}"));
        close(out.path.stats().cut_length, cut_length, 1.0);
        for step in [ACCEPTANCE_STEP, 0.05] {
            let (worst, at) = worst_cut(regions, &t, &out, step, limit);
            close(worst.to_degrees(), expect, 0.05);
            assert!(worst <= limit + ANGLE_SLACK, "at {step} mm move {at} measures {:.2}° against {deg}°", worst.to_degrees());
        }
        assert!(out.report.max_arc <= limit + ANGLE_SLACK, "the report claims {:.2}°", out.report.max_arc.to_degrees());
    }
}

/// A tight limit that the offsets *can* hold is held when measured at the acceptance's own
/// sampling: the star at 45° is the case where a sampled gate at 0.1 R saw 44.8 and the emitted
/// path engaged 46.93° at move 43. Every non-exempt cutting move is within the bound now, and a
/// finer sampling does not find a peak the judgement missed.
#[test]
fn a_tight_limit_is_held_at_the_acceptance_sampling() {
    let c = cut(0.0, -2.0, 2.0);
    let t = tool(6.0);
    let star: Vec<(f64, f64)> = (0..10)
        .map(|k| {
            let r = if k % 2 == 0 { 20.0 } else { 8.0 };
            let a = k as f64 * PI / 5.0;
            (25.0 + r * a.det_cos(), 25.0 + r * a.det_sin())
        })
        .collect();
    let shape = polygon(&star);
    let regions = std::slice::from_ref(&shape);
    let limit = 45.0f64.to_radians();
    let out = limited_pocket(regions, &t, &limited_params(limit, Corner::Turn), &c).expect("a 45 degree limit holds on the star");
    for step in [ACCEPTANCE_STEP, 0.05] {
        let (worst, at) = worst_cut(regions, &t, &out, step, limit);
        assert!(worst <= limit + ANGLE_SLACK, "at {step} mm move {at} measures {:.2}° against a 45° limit", worst.to_degrees());
    }
    assert!(out.report.max_arc <= limit + ANGLE_SLACK, "the report claims {:.2}°", out.report.max_arc.to_degrees());
}

/// The judgement never samples more coarsely than the acceptance, whatever the tool: a 6 mm
/// radius tool's gate reads every 0.5 mm, and the judged step is held at the acceptance's 0.1.
#[test]
fn the_judgement_is_never_coarser_than_the_acceptance() {
    assert!(judge_step(3.0) <= ACCEPTANCE_STEP);
    // A 5 mm radius tool's gate reads every 0.5 mm, so a third of it would be 0.167 mm: the cap
    // holds the judgement at the acceptance's own 0.1 mm instead.
    assert_eq!(judge_step(5.0), ACCEPTANCE_STEP);
    assert_eq!(judge_step(12.0), ACCEPTANCE_STEP);
}

/// What the corrected judge measures at a reflex corner: the rings are arcs round the vertex, the
/// innermost reads the most, and the whole lot follows the step — the L's innermost ring round
/// (20, 20) reads 40.9° at a 60° limit, 47.2° at 70° and 59.1° at 90°. There is no geometric
/// floor on what a reflex corner engages, which is why a tight limit is held on the L.
#[test]
fn the_reflex_corner_engages_with_the_step_not_against_it() {
    let c = cut(0.0, -2.0, 2.0);
    let t = tool(6.0);
    let l = polygon(&[(0.0, 0.0), (40.0, 0.0), (40.0, 20.0), (20.0, 20.0), (20.0, 40.0), (0.0, 40.0)]);
    let regions = std::slice::from_ref(&l);
    // The (radius, arc) of every non-exempt cutting arc centred on the reflex vertex, nearest first.
    let corner_arcs = |deg: f64| {
        let out = limited_pocket(regions, &t, &limited_params(deg.to_radians(), Corner::Turn), &c).unwrap();
        let report =
            engagement(regions, &t, &out.path, &EngagementParams { limit: TAU, step: ACCEPTANCE_STEP, max_samples: MAX_SAMPLES, rpm: None }).unwrap();
        let mut exempt = out.report.entry_moves.clone();
        exempt.extend(out.report.link_moves.iter().copied());
        let corner = Vec2::new(20.0, 20.0);
        let mut arcs: Vec<(f64, f64)> = Vec::new();
        let mut prev = Vec3::new(0.0, 0.0, 0.0);
        for (i, mv) in out.path.moves.iter().enumerate() {
            let (to, center) = match *mv {
                Move::Arc { to, center, .. } => (to, Some(center)),
                Move::Feed { to, .. } | Move::Rapid { to } => (to, None),
                _ => (prev, None),
            };
            if let Some(center) = center
                && center.dist(corner) < 1e-6
                && !exempt.contains(&i)
                && let Some(m) = report.moves.iter().find(|q| q.index == i)
            {
                let radius = Vec2::new(prev.x, prev.y).dist(center);
                if (t.radius() - 1e-6..=t.radius() + 4.0).contains(&radius) {
                    arcs.push((radius, m.max_arc));
                }
            }
            prev = to;
        }
        arcs.sort_by(|a, b| a.0.total_cmp(&b.0));
        arcs
    };
    let tight = corner_arcs(60.0);
    let loose = corner_arcs(90.0);
    for arcs in [&tight, &loose] {
        assert!(arcs.len() >= 3, "expected at least three rings round the corner, got {arcs:?}");
        // The ring nearest the vertex reads the most, and each ring further out reads less.
        for pair in arcs.windows(2) {
            assert!(
                pair[1].1 < pair[0].1,
                "a ring {:.2} mm from the corner reads {:.1}°, not less than the {:.2} mm one at {:.1}°",
                pair[1].0,
                pair[1].1.to_degrees(),
                pair[0].0,
                pair[0].1.to_degrees()
            );
        }
    }
    close(tight[0].1.to_degrees(), 40.91, 0.05);
    close(loose[0].1.to_degrees(), 59.09, 0.05);
    // Halving the limit lowers what the corner engages by more than a quarter: it follows the
    // step, so a tighter limit is held here rather than refused.
    assert!(
        loose[0].1 > tight[0].1 + 15.0f64.to_radians(),
        "the innermost ring reads {:.1}° at 90° and {:.1}° at 60°",
        loose[0].1.to_degrees(),
        tight[0].1.to_degrees()
    );
}

// ---- adaptive clearing ----

fn adaptive_params(limit: f64) -> AdaptiveParams {
    AdaptiveParams {
        cut: cut(0.0, -2.0, 2.0),
        max_arc: limit,
        ramp_angle: 0.0,
        wall_allowance: 0.0,
        floor_allowance: 0.0,
        min_cut: 0.05,
        tolerance: 0.01,
        climb: true,
        max_steps: 2000,
        max_feed: 1200.0,
    }
}

/// How finely the gouge check follows every move, cuts and links alike (mm).
const GOUGE_STEP: f64 = 0.01;

/// How far a rotated path may be from the rotation of the unrotated one, as a Hausdorff bound
/// between their cut points (mm). Measured 0.003 mm on the shape the test rotates (0.67 mm before
/// the entry search was made to turn with the input); the bound is stated with room, not fitted.
const POSE_TOLERANCE: f64 = 0.05;

/// What a plan measured, per shape: the largest held arc, how many reachable grid points there
/// were and how many a cutting move reached, the rest area and the cut length.
#[derive(Clone, Copy, Debug)]
struct Accept {
    worst: f64,
    reachable: usize,
    covered: usize,
    rest: f64,
    cut: f64,
    /// What the plan itself reported as its largest held arc (radians).
    reported: f64,
}

/// Every point of the path at most `step` apart, each with whether it was reached at feed. Unlike
/// [`Toolpath::points`], a straight move is followed too, not just its end.
fn dense_points(path: &Toolpath, step: f64) -> Vec<(Vec3, bool)> {
    let mut out = Vec::new();
    let mut from = Vec3::new(0.0, 0.0, 0.0);
    for m in &path.moves {
        match *m {
            Move::Rapid { to } => out.push((to, false)),
            Move::Feed { to, .. } => {
                let n = ((from.dist(to) / step).ceil().max(1.0)) as usize;
                for k in 1..=n {
                    out.push((from.lerp(to, k as f64 / n as f64), true));
                }
            }
            Move::Arc { to, center, ccw, .. } => {
                let sweep = arc_sweep(from, to, center, ccw);
                let r = Vec2::new(from.x, from.y).dist(center);
                let a0 = (Vec2::new(from.x, from.y) - center).angle();
                let n = (((sweep.abs() * r) / step).ceil().max(1.0)) as usize;
                for k in 1..=n {
                    let t = k as f64 / n as f64;
                    let p = center + Vec2::from_angle(a0 + sweep * t) * r;
                    out.push((p.extend(from.z + (to.z - from.z) * t), true));
                }
            }
            Move::Dwell { .. } => {}
        }
        if let Some(to) = m.target() {
            from = to;
        }
    }
    out
}

/// The cutting moves of one level, bucketed by a `cell` grid so a point query looks at nine cells
/// instead of the whole path.
fn cut_cells(path: &Toolpath, z: f64, cell: f64) -> std::collections::HashMap<(i64, i64), Vec<Vec2>> {
    let mut map: std::collections::HashMap<(i64, i64), Vec<Vec2>> = std::collections::HashMap::new();
    for (p, cutting) in dense_points(path, 0.05) {
        if cutting && (p.z - z).abs() <= 1e-6 {
            let key = ((p.x / cell).floor() as i64, (p.y / cell).floor() as i64);
            map.entry(key).or_default().push(v(p.x, p.y));
        }
    }
    map
}

fn near_cut(map: &std::collections::HashMap<(i64, i64), Vec<Vec2>>, q: Vec2, r: f64, cell: f64) -> bool {
    let (cx, cy) = ((q.x / cell).floor() as i64, (q.y / cell).floor() as i64);
    for i in -1..=1 {
        for j in -1..=1 {
            if let Some(pts) = map.get(&(cx + i, cy + j))
                && pts.iter().any(|p| p.dist(q) <= r + 1e-6)
            {
                return true;
            }
        }
    }
    false
}

/// Runs the plan on one shape and checks every promise: the held moves under the limit at the
/// acceptance's 0.1 mm, the reachable area cleared, no gouge, continuity, feeds, verify. Returns
/// the numbers the acceptance records.
fn accept_adaptive(name: &str, regions: &[Region2], limit: f64) -> Accept {
    let t = tool(6.0);
    let params = adaptive_params(limit);
    let out = plan(regions, &[], &t, &params).unwrap_or_else(|e| panic!("{name}: {e}"));
    crate::verify(&out.path, &params.cut.heights).unwrap_or_else(|e| panic!("{name}: verify: {e}"));
    let bound = limit + ANGLE_SLACK;
    let report = engagement(regions, &t, &out.path, &EngagementParams { limit: bound, step: ACCEPTANCE_STEP, max_samples: MAX_SAMPLES, rpm: None })
        .unwrap_or_else(|e| panic!("{name}: measurement: {e}"));
    let mut exempt = out.entry_moves.clone();
    exempt.extend(out.link_moves.iter().copied());
    exempt.sort_unstable();
    let mut worst: f64 = 0.0;
    for m in &report.moves {
        if m.over && exempt.binary_search(&m.index).is_err() {
            panic!(
                "{name}: move {} measures {:.1} degrees, over the {:.0} degree limit and neither an entry nor a link",
                m.index,
                m.max_arc.to_degrees(),
                limit.to_degrees()
            );
        }
        if exempt.binary_search(&m.index).is_err() {
            worst = worst.max(m.max_arc);
        }
    }
    assert!(worst <= bound, "{name}: {:.2} degrees measured over the {:.2} degree limit", worst.to_degrees(), limit.to_degrees());
    // The rest is what no cutter reaches; the reachable area must all be cut.
    let r = t.radius();
    let wall = r + params.wall_allowance;
    let shape = Shape::from_regions(regions, params.tolerance).unwrap();
    let target = Region::from_regions(regions, params.tolerance).unwrap();
    // The region the tool centre may occupy, and what the tool can reach: a point within a tool
    // radius of it.
    let allowed_loops = Shape::from_regions(regions, params.tolerance).unwrap().offset(wall).unwrap();
    let allowed = Region::from_loops(allowed_loops).unwrap();
    let allowed_shape = Shape::from_regions(&allowed.to_regions(), params.tolerance).unwrap();
    let z = params.cut.heights.bottom;
    let cell = r;
    let map = cut_cells(&out.path, z, cell);
    let mut rest_target = Region::default();
    for level in &out.rest {
        if (level.z - z).abs() <= 1e-6 && !level.region.is_empty() {
            rest_target = Region::from_regions(&level.region, params.tolerance).unwrap();
        }
    }
    let (lo, hi) = shape_bounds(&shape);
    let (mut reach, mut covered) = (0usize, 0usize);
    let step = 0.25;
    let nx = ((hi.x - lo.x) / step).floor() as usize;
    let ny = ((hi.y - lo.y) / step).floor() as usize;
    for i in 0..=nx {
        for j in 0..=ny {
            let q = v(lo.x + i as f64 * step, lo.y + j as f64 * step);
            if !target.contains(q) {
                continue;
            }
            let reachable_point = target.contains(q) && (allowed.contains(q) || allowed_shape.dist(q) <= r + 1e-6);
            if reachable_point {
                reach += 1;
                if !near_cut(&map, q, r + 0.05, cell) {
                    panic!("{name}: {q:?} is reachable but no cutting move comes within {r} mm of it");
                }
                covered += 1;
            } else if !rest_target.is_empty() {
                assert!(rest_target.contains(q), "{name}: unreachable {q:?} is not reported as rest");
            }
        }
    }
    // No gouge anywhere the tool is at feed — cuts and links alike — sampled at a hundredth of a
    // millimetre along every move, not just at its ends. A chord of a small arc that is drawn on
    // the arc instead of against it misses the wall by about ten microns, and only a sampling
    // along the moves can see it.
    let mut worst_gouge = (f64::INFINITY, Vec3::ZERO);
    for (p, cutting) in dense_points(&out.path, GOUGE_STEP) {
        if !cutting {
            continue;
        }
        let d = shape.dist(v(p.x, p.y));
        if d < worst_gouge.0 {
            worst_gouge = (d, p);
        }
        assert!(d >= wall - 1e-4, "{name}: gouge at {p:?}, {:.4} mm from the wall", wall - d);
    }
    let _ = worst_gouge;
    // Continuity: a link is a rapid at or above the retract height, or a measured feed through
    // cleared ground; a rapid below the retract height never moves sideways.
    let mut prev = Vec3::new(0.0, 0.0, params.cut.heights.clearance);
    for m in &out.path.moves {
        if let Move::Rapid { to } = *m
            && v(prev.x, prev.y).dist(v(to.x, to.y)) > 1e-9
        {
            assert!(
                prev.z >= params.cut.heights.retract - 1e-6 && to.z >= params.cut.heights.retract - 1e-6,
                "{name}: a sideways rapid below the retract height"
            );
        }
        if let Some(to) = m.target() {
            prev = to;
        }
    }
    // Feeds never exceed the cap.
    for m in &out.path.moves {
        if let Move::Feed { feed, .. } | Move::Arc { feed, .. } = *m {
            assert!(feed > 0.0 && feed <= params.max_feed, "{name}: a feed of {feed} mm/min");
        }
    }
    Accept {
        worst,
        reachable: reach,
        covered,
        rest: out.rest.iter().map(|l| l.area).sum(),
        cut: out.path.stats().cut_length,
        reported: out.stats.max_arc,
    }
}

/// The corpus the plan names, at a 90 degree limit and a 6 mm tool: the acceptance numbers are
/// printed and asserted per shape.
#[test]
fn the_adaptive_core_holds_the_limit_on_the_corpus() {
    let limit = PI / 2.0;
    for (name, regions) in corpus() {
        let a = accept_adaptive(name, &regions, limit);
        println!(
            "{name:24} largest {:5.2} of {:3.0} deg (reported {:5.2}), coverage {:5}/{}, rest {:8.2} mm2, cut {:8.1} mm",
            a.worst.to_degrees(),
            limit.to_degrees(),
            a.reported.to_degrees(),
            a.covered,
            a.reachable,
            a.rest,
            a.cut
        );
        assert!(a.reachable > 40, "{name}: only {} reachable points", a.reachable);
        assert_eq!(a.covered, a.reachable, "{name}: {} of {} reachable points covered", a.covered, a.reachable);
        assert!(a.worst <= limit + ANGLE_SLACK);
        // The plan's own report is the same measurement, not a coarser one.
        close(a.reported, a.worst, 1e-6);
    }
}

/// A rectangle with all four corners rounded at `rc`.
fn rounded_rect(w: f64, h: f64, rc: f64) -> Region2 {
    use cad_values::Seg2;
    let corner = |c: Vec2, start: f64| Seg2::Arc { center: c, radius: rc, start, sweep: PI / 2.0 };
    Region2 {
        outer: Loop2 {
            segs: vec![
                Seg2::Line { a: v(rc, 0.0), b: v(w - rc, 0.0) },
                corner(v(w - rc, rc), -PI / 2.0),
                Seg2::Line { a: v(w, rc), b: v(w, h - rc) },
                corner(v(w - rc, h - rc), 0.0),
                Seg2::Line { a: v(w - rc, h), b: v(rc, h) },
                corner(v(rc, h - rc), PI / 2.0),
                Seg2::Line { a: v(0.0, h - rc), b: v(0.0, rc) },
                corner(v(rc, rc), PI),
            ],
        },
        holes: vec![],
    }
}

/// Convex arcs narrower than the tool: a round pocket leaves the centre a disc, and the inset wall
/// of a rounded corner is an arc of radius `rc - R`. The region is inside those arcs, so the chords
/// have to be inscribed in them; circumscribing would take the centre outside the allowed region,
/// where the plan is refused. These are the shapes the circumscribed-chord fix broke.
#[test]
fn the_adaptive_core_plans_convex_arcs() {
    let limit = PI / 2.0;
    let mut cases: Vec<(String, Vec<Region2>)> = Vec::new();
    for rad in [4.0f64, 5.0, 5.9] {
        cases.push((format!("round pocket r={rad}"), vec![Region2 { outer: Loop2::circle(v(12.0, 12.0), rad), holes: vec![] }]));
    }
    for rc in [4.0f64, 4.5, 5.0, 5.5] {
        cases.push((format!("rounded corners rc={rc}"), vec![rounded_rect(40.0, 30.0, rc)]));
    }
    for (name, regions) in cases {
        let a = accept_adaptive(&name, &regions, limit);
        println!(
            "{name:22} largest {:5.2}, coverage {}/{}, rest {:7.3} mm2, cut {:8.2} mm",
            a.worst.to_degrees(),
            a.covered,
            a.reachable,
            a.rest,
            a.cut
        );
        assert_eq!(a.covered, a.reachable, "{name}: {} of {} reachable points covered", a.covered, a.reachable);
        assert!(a.worst <= limit + ANGLE_SLACK, "{name}: {:.2} degrees", a.worst.to_degrees());
        close(a.reported, a.worst, 1e-6);
    }
}

/// A wall allowance is left standing on purpose, and the report says which material that is: the
/// allowance ring is reachable, so it is reported as left for the allowance, while what no cutter
/// reaches is unchanged.
#[test]
fn a_wall_allowance_is_reported_as_left_for_the_allowance() {
    let regions = [rect(0.0, 0.0, 40.0, 30.0)];
    let t = tool(6.0);
    let limit = PI / 2.0;
    let plain = plan(&regions, &[], &t, &adaptive_params(limit)).unwrap();
    let kept = plan(&regions, &[], &t, &AdaptiveParams { wall_allowance: 0.5, ..adaptive_params(limit) }).unwrap();
    let warning = |out: &AdaptiveResult, f: fn(&Warning) -> Option<(f64, f64)>| -> Vec<(f64, f64)> { out.warnings.iter().filter_map(f).collect() };
    let unreachable = |w: &Warning| match *w {
        Warning::UnreachableLeft { area, .. } => Some((area, 0.0)),
        _ => None,
    };
    let allowance = |w: &Warning| match *w {
        Warning::AllowanceLeft { area, allowance, .. } => Some((area, allowance)),
        _ => None,
    };
    let plain_unreachable: f64 = warning(&plain, unreachable).iter().map(|(a, _)| a).sum();
    let kept_unreachable: f64 = warning(&kept, unreachable).iter().map(|(a, _)| a).sum();
    let left: Vec<(f64, f64)> = warning(&kept, allowance);
    println!(
        "allowance 0.5: left {left:?} (rest {:.2} mm2), unreachable {kept_unreachable:.2} with the allowance against {plain_unreachable:.2} without",
        kept.rest.iter().map(|l| l.area).sum::<f64>()
    );
    assert_eq!(warning(&plain, allowance).len(), 0, "an allowance was reported without one being asked for");
    assert_eq!(left.len(), 1, "the allowance is not reported");
    let (area, value) = left[0];
    close(value, 0.5, 1e-12);
    // The ring a half millimetre stands on: the profile less the four corners' own shortfall.
    let ring = 2.0 * (40.0 + 30.0) * 0.5;
    assert!(area > ring * 0.9 && area < ring * 1.1, "the allowance ring measures {area:.2} mm2, not about {ring:.2}");
    // Whatever the allowance leaves is reachable, so no level stopped over it.
    for w in &kept.warnings {
        assert!(!matches!(w, Warning::LevelStopped { .. } | Warning::NarrowLeft { .. }), "{w:?}");
    }
    // And it is not counted as material no cutter reaches.
    close(kept_unreachable, plain_unreachable, 1.0);
}

#[test]
fn a_plan_warning_reads_as_one_line_naming_its_depth_and_area() {
    // The plans return warning text, not a count or a kind a caller has to match on.
    assert_eq!(Warning::UnreachableLeft { z: -2.0, area: 3.4336 }.message(), "at Z -2.00 mm: 3.43 mm² in corners the cutter cannot reach");
    let allowance = Warning::AllowanceLeft { z: -2.0, area: 140.0, allowance: 0.5 }.message();
    assert!(allowance.contains("140.00 mm²") && allowance.contains("0.50 mm wall allowance"), "{allowance}");
    let stopped = Warning::LevelStopped { z: -4.0, area: 1.25 }.message();
    assert!(stopped.contains("at Z -4.00 mm") && stopped.contains("no step or loop held the limit"), "{stopped}");
    let narrow = Warning::NarrowLeft { z: -4.0, area: 0.4 }.message();
    assert!(narrow.contains("at Z -4.00 mm") && narrow.contains("narrower than the shortest cut"), "{narrow}");
}

/// A tighter limit is held by a smaller step, not refused.
#[test]
fn a_tighter_limit_is_held_by_a_smaller_step() {
    let regions = [rect(0.0, 0.0, 40.0, 30.0)];
    for deg in [60.0f64, 45.0] {
        let limit = deg.to_radians();
        let a = accept_adaptive("tighter", &regions, limit);
        println!("{deg} deg: largest {:.1}, coverage {}/{}, cut {:.1} mm", a.worst.to_degrees(), a.covered, a.reachable, a.cut);
        assert_eq!(a.covered, a.reachable);
        assert!(a.worst <= limit + ANGLE_SLACK, "{:.2} over {:.0}", a.worst.to_degrees(), deg);
    }
}

/// Hostile parameters are typed errors, never a panic, and a tool that does not fit is refused.
#[test]
fn the_adaptive_core_refuses_hostile_parameters() {
    let regions = [rect(0.0, 0.0, 40.0, 30.0)];
    let t = tool(6.0);
    let base = adaptive_params(PI / 2.0);
    let bad: Vec<(&str, AdaptiveParams)> = vec![
        ("max_arc 0", AdaptiveParams { max_arc: 0.0, ..base }),
        ("max_arc above 2π", AdaptiveParams { max_arc: 2.0 * PI + 0.1, ..base }),
        ("max_arc NaN", AdaptiveParams { max_arc: f64::NAN, ..base }),
        ("min_cut 0", AdaptiveParams { min_cut: 0.0, ..base }),
        ("min_cut NaN", AdaptiveParams { min_cut: f64::NAN, ..base }),
        ("tolerance 0", AdaptiveParams { tolerance: 0.0, ..base }),
        ("tolerance above the chord bound", AdaptiveParams { tolerance: 1.5, ..base }),
        ("negative wall allowance", AdaptiveParams { wall_allowance: -1.0, ..base }),
        ("negative floor allowance", AdaptiveParams { floor_allowance: -1.0, ..base }),
        ("negative ramp", AdaptiveParams { ramp_angle: -0.1, ..base }),
        ("ramp above 90 degrees", AdaptiveParams { ramp_angle: 2.0, ..base }),
        ("max_steps 0", AdaptiveParams { max_steps: 0, ..base }),
        ("max_steps above the cap", AdaptiveParams { max_steps: 1_000_000, ..base }),
        ("max_feed 0", AdaptiveParams { max_feed: 0.0, ..base }),
        ("max_feed above 1e6", AdaptiveParams { max_feed: 1.0e7, ..base }),
    ];
    for (what, params) in bad {
        assert!(matches!(plan(&regions, &[], &t, &params), Err(CamError::Invalid(_))), "{what} was accepted");
    }
    // A tool with no diameter, no area, an area with no width, and a tool that fits nowhere.
    assert!(plan(&regions, &[], &tool(0.0), &base).is_err());
    assert!(plan(&[], &[], &t, &base).is_err());
    assert!(plan(&[polygon(&[(0.0, 0.0), (1.0, 0.0), (2.0, 0.0)])], &[], &t, &base).is_err());
    assert!(plan(&[rect(0.0, 0.0, 5.0, 5.0)], &[], &t, &base).is_err());
    // An island touching the wall is refused with a message.
    let touching = [Region2 { outer: rect(0.0, 0.0, 40.0, 30.0).outer, holes: vec![Loop2::circle(v(0.0, 15.0), 4.0)] }];
    assert!(plan(&touching, &[], &t, &base).is_err());
}

/// The same input gives the same path, twice.
#[test]
fn an_adaptive_path_is_the_same_twice() {
    let regions = [rect(0.0, 0.0, 40.0, 30.0)];
    let params = adaptive_params(PI / 2.0);
    let first = plan(&regions, &[], &tool(6.0), &params).unwrap();
    let again = plan(&regions, &[], &tool(6.0), &params).unwrap();
    assert_eq!(first.path, again.path);
    assert_eq!(first.passes, again.passes);
    assert_eq!(first.stats, again.stats);
}

/// Every feed is at or under the cap, and each move's feed is the chip-thinning feed of its own
/// measured arc: half a diameter keeps the operation's feed, a lighter cut runs faster, and the
/// boost is never applied to a cut at or above half a diameter.
#[test]
fn an_adaptive_move_runs_at_the_feed_its_measured_engagement_allows() {
    use crate::adaptive::chip_thinning;
    let d = 6.0f64;
    close(chip_thinning(600.0, d / 2.0, d, 1200.0), 600.0, 1e-9);
    assert!(chip_thinning(600.0, d / 4.0, d, 1200.0) > 600.0);
    close(chip_thinning(600.0, 0.0, d, 1200.0), 1200.0, 1e-9);
    close(chip_thinning(600.0, d, d, 1200.0), 600.0, 1e-9);
    for ae in [0.0, 1e-12, 1.0, d / 2.0, d - 1e-9, d] {
        let f = chip_thinning(600.0, ae, d, 900.0);
        assert!(f > 0.0 && f <= 900.0 && f.is_finite(), "{ae}: {f}");
    }
    // On a real path, each cut's feed is its own measured arc's chip-thinning feed.
    let regions = [rect(0.0, 0.0, 40.0, 30.0)];
    let params = AdaptiveParams { max_feed: 900.0, ..adaptive_params(PI / 2.0) };
    let out = plan(&regions, &[], &tool(6.0), &params).unwrap();
    let report =
        engagement(&regions, &tool(6.0), &out.path, &EngagementParams { limit: PI / 2.0, step: 0.1, max_samples: MAX_SAMPLES, rpm: None }).unwrap();
    let mut fastest = 0.0f64;
    for m in &report.moves {
        let feed = match *out.path.moves.get(m.index).unwrap_or(&Move::Dwell { seconds: 0.0 }) {
            Move::Feed { feed, .. } | Move::Arc { feed, .. } => feed,
            _ => continue,
        };
        assert!(feed > 0.0 && feed <= 900.0, "move {}: {feed} mm/min", m.index);
        if m.kind != MoveKind::Cut || out.entry_moves.contains(&m.index) || out.link_moves.contains(&m.index) {
            continue;
        }
        let expect = chip_thinning(600.0, radial_depth(m.max_arc, 3.0), d, 900.0);
        close(feed, expect, 1e-9);
        fastest = fastest.max(feed);
    }
    assert!(fastest > 600.0, "no light cut was sped up (fastest {fastest})");
    assert!(fastest <= 900.0);
}

/// Two depth levels of the same pocket: both are cut, both hold the limit, and the rest is the
/// same unreachable corners once per level.
#[test]
fn a_two_level_run_holds_the_limit_on_both_levels() {
    let regions = [rect(0.0, 0.0, 40.0, 30.0)];
    let t = tool(6.0);
    let params = AdaptiveParams { cut: cut(0.0, -4.0, 2.0), ..adaptive_params(PI / 2.0) };
    let out = plan(&regions, &[], &t, &params).unwrap();
    crate::verify(&out.path, &params.cut.heights).unwrap();
    let bound = PI / 2.0 + ANGLE_SLACK;
    let report =
        engagement(&regions, &t, &out.path, &EngagementParams { limit: bound, step: ACCEPTANCE_STEP, max_samples: MAX_SAMPLES, rpm: None }).unwrap();
    let mut exempt = out.entry_moves.clone();
    exempt.extend(out.link_moves.iter().copied());
    let mut levels = std::collections::BTreeSet::new();
    for m in &report.moves {
        if m.over && !exempt.contains(&m.index) {
            panic!("move {} measures {:.1} degrees over the limit", m.index, m.max_arc.to_degrees());
        }
        if m.kind == MoveKind::Cut {
            levels.insert((m.at.z * 1000.0).round() as i64);
        }
    }
    assert!(levels.contains(&-2000) && levels.contains(&-4000), "both levels were cut: {levels:?}");
    assert_eq!(out.rest.len(), 2, "a rest level per depth");
    for level in &out.rest {
        close(level.area, 4.0 * (9.0 - 9.0 * PI / 4.0), 0.2);
    }
}

/// The Hausdorff distance between two point sets: the largest distance from a point of one to the
/// nearest point of the other, both ways. The sets are a few thousand points, so every pair is
/// checked and no search can stop short.
fn hausdorff(a: &[Vec2], b: &[Vec2]) -> f64 {
    type Grid = std::collections::HashMap<(i64, i64), Vec<Vec2>>;
    let cells = |pts: &[Vec2]| -> Grid {
        let mut map: Grid = Grid::new();
        for p in pts {
            map.entry(pose_cell(*p)).or_default().push(*p);
        }
        map
    };
    // A grid of five by five cells covers `HAUS_FAR` from anywhere in the middle one, so a point
    // with nothing nearer than that is reported as that: either way it is far over the bound.
    const HAUS_FAR: f64 = 0.1;
    let one_way = |a: &[Vec2], grid: &Grid| -> f64 {
        let mut worst: f64 = 0.0;
        for q in a {
            let (cx, cy) = pose_cell(*q);
            let mut best = HAUS_FAR;
            for i in -2..=2 {
                for j in -2..=2 {
                    if let Some(pts) = grid.get(&(cx + i, cy + j)) {
                        for p in pts {
                            best = best.min(p.dist(*q));
                        }
                    }
                }
            }
            worst = worst.max(best);
        }
        worst
    };
    one_way(a, &cells(b)).max(one_way(b, &cells(a)))
}

/// The grid cell of a point, at a twentieth of the bound: two cells of slack on each side covers
/// the reported distance.
fn pose_cell(p: Vec2) -> (i64, i64) {
    ((p.x / (POSE_TOLERANCE / 20.0)).floor() as i64, (p.y / (POSE_TOLERANCE / 20.0)).floor() as i64)
}

/// How finely the pose tests sample the cut geometry (mm). The sampling phase alone puts two
/// identical curves half this apart, so it is a tenth of [`POSE_TOLERANCE`] and the numbers the
/// tests print are not the sampling's own resolution.
const POSE_STEP: f64 = 0.005;

/// The points of the *cut* geometry: every feed and arc that is neither an entry nor a link. A
/// link feed is a path across cleared ground and an entry a descent, so neither is part of the
/// shape the two poses are asked to cut.
fn cut_points(out: &AdaptiveResult) -> Vec<Vec2> {
    let mut pts = Vec::new();
    let mut from = Vec3::new(0.0, 0.0, 0.0);
    for (i, m) in out.path.moves.iter().enumerate() {
        if !out.entry_moves.contains(&i) && !out.link_moves.contains(&i) {
            match *m {
                Move::Feed { to, .. } => {
                    let n = ((from.dist(to) / POSE_STEP).ceil().max(1.0)) as usize;
                    for k in 1..=n {
                        let p = from.lerp(to, k as f64 / n as f64);
                        pts.push(v(p.x, p.y));
                    }
                }
                Move::Arc { to, center, ccw, .. } => {
                    let sweep = arc_sweep(from, to, center, ccw);
                    let r = Vec2::new(from.x, from.y).dist(center);
                    let a0 = (Vec2::new(from.x, from.y) - center).angle();
                    let n = (((sweep.abs() * r) / POSE_STEP).ceil().max(1.0)) as usize;
                    for k in 1..=n {
                        let p = center + Vec2::from_angle(a0 + sweep * k as f64 / n as f64) * r;
                        pts.push(p);
                    }
                }
                _ => {}
            }
        }
        if let Some(to) = m.target() {
            from = to;
        }
    }
    pts
}

/// Translating the input translates the path, in the sense the plan's criterion states: the entry
/// point, the pass kinds, the steps, the cut length and the reported arc are the same, and the cut
/// geometry differs by at most a chord phase of [`TRANSLATION_TOLERANCE`], which is one chord
/// tolerance — entering a contour at a different one of several equally far points starts the
/// chords on a corner arc at a different place. Bit-identical output is not claimed: a translation
/// comparable to the plan's coincidence tolerances may select a different, equally valid pass
/// structure.
#[test]
fn translating_the_input_translates_the_path() {
    const TRANSLATION_TOLERANCE: f64 = 0.01;
    let base = [(0.0, 0.0), (40.0, 0.0), (40.0, 30.0), (0.0, 30.0)];
    let params = adaptive_params(PI / 2.0);
    let first = plan(&[polygon(&base)], &[], &tool(6.0), &params).unwrap();
    let d = (7.0, -3.0);
    let moved: Vec<(f64, f64)> = base.iter().map(|q| (q.0 + d.0, q.1 + d.1)).collect();
    let far = plan(&[polygon(&moved)], &[], &tool(6.0), &params).unwrap();
    let steps = |out: &AdaptiveResult| out.passes.iter().map(|p| (p.kind, p.step)).collect::<Vec<_>>();
    assert_eq!(steps(&first), steps(&far), "the same passes at the same steps");
    // The entry is the same point of the region, moved with it.
    let entry_of = |out: &AdaptiveResult| -> Option<Vec2> {
        let pass = out.passes.iter().find(|p| p.kind == PassKind::Entry)?;
        let to = out.path.moves.get(pass.first_move)?.target()?;
        Some(v(to.x, to.y))
    };
    let entry = entry_of(&first).expect("no entry pass");
    let entry_far = entry_of(&far).expect("no entry pass in the translated plan");
    close(entry_far.dist(v(entry.x + d.0, entry.y + d.1)), 0.0, 1e-6);
    let a: Vec<Vec2> = cut_points(&first).into_iter().map(|p| v(p.x + d.0, p.y + d.1)).collect();
    let b = cut_points(&far);
    let h = hausdorff(&a, &b);
    println!(
        "translation: hausdorff {h:.3e} mm of {TRANSLATION_TOLERANCE} mm, cut {:.6} vs {:.6}, arc {:.4} vs {:.4}, {} vs {} moves",
        first.path.stats().cut_length,
        far.path.stats().cut_length,
        first.stats.max_arc.to_degrees(),
        far.stats.max_arc.to_degrees(),
        first.path.moves.len(),
        far.path.moves.len()
    );
    assert!(h <= TRANSLATION_TOLERANCE, "the translated cut geometry differs by {h:.3e} mm");
    close(first.path.stats().cut_length, far.path.stats().cut_length, 1e-6);
    close(first.stats.max_arc, far.stats.max_arc, 1e-9);
}

/// Rotating the input rotates the path within [`POSE_TOLERANCE`], sampled every [`POSE_STEP`]:
/// the entry is the point of the largest inscribed circle nearest the region's centroid, and the
/// pass starts follow it, so the two paths trace the same curves; a rotation is not exact because
/// the region's own frame is not the plane's.
#[test]
fn rotating_the_input_rotates_the_path_within_the_stated_bound() {
    let base = [(0.0, 0.0), (40.0, 0.0), (40.0, 10.0), (25.0, 10.0), (25.0, 40.0), (15.0, 40.0), (15.0, 10.0), (0.0, 10.0)];
    let params = adaptive_params(PI / 2.0);
    let first = plan(&[polygon(&base)], &[], &tool(6.0), &params).unwrap();
    let (sin, cos) = 30.0f64.to_radians().det_sin_cos();
    let turned: Vec<(f64, f64)> = base.iter().map(|q| (cos * q.0 - sin * q.1, sin * q.0 + cos * q.1)).collect();
    let round = plan(&[polygon(&turned)], &[], &tool(6.0), &params).unwrap();
    let a: Vec<Vec2> = cut_points(&first).into_iter().map(|p| v(cos * p.x - sin * p.y, sin * p.x + cos * p.y)).collect();
    let b = cut_points(&round);
    let h = hausdorff(&a, &b);
    println!("rotation: hausdorff {h:.4} mm (tolerance {POSE_TOLERANCE}), {} vs {} moves", a.len(), b.len());
    assert!(h <= POSE_TOLERANCE, "the rotated path is {h:.4} mm from the rotation of the original, sampled every {POSE_STEP} mm");
}

/// The loop where stepping cannot hold the limit, as the planner builds it: a full turn entered
/// from cleared ground, two half-turn arcs, sized from the measurement. The corpus never reaches
/// this case — the stepping holds the limit on every shape there — so the loop gets its own.
#[test]
fn a_loop_entered_from_cleared_ground_holds_the_limit() {
    use crate::adaptive::{far_point, full_turn, measure_candidate};
    let t = tool(6.0);
    let r = t.radius();
    // A pocket whose ground above y = 12 is still to cut; everything below it has been cleared by
    // three passes, so a loop can sit in cleared ground and reach the material edge at y = 12.
    let material = [rect(0.0, 0.0, 60.0, 20.0)];
    let cleared: Vec<Move> = [3.0f64, 6.0, 9.0]
        .iter()
        .flat_map(|y| [Move::Rapid { to: v(5.0, *y).extend(0.0) }, Move::Feed { to: v(55.0, *y).extend(0.0), feed: 600.0 }])
        .collect();
    // The loop: a bite `s` wide from the material edge, its circle `R - s` from it, entered at the
    // point of the circle furthest from the material.
    let limit = PI / 2.0;
    // The advance a straight wall admits under the limit; the loop bites the same.
    let s = r * (1.0 - (limit * 0.5).det_cos());
    let rho = r * 1.05;
    let centre = v(30.0, 12.0 - (r - s) - rho);
    let dir = v(0.0, -1.0);
    let far = far_point(centre, rho, dir);
    assert!(far.y < centre.y, "the loop is entered from the cleared side");
    let turn = full_turn(far, centre, 0.0, false, 600.0).expect("a full turn is two half-turn arcs");
    assert_eq!(turn.len(), 2, "a turn is two half-turn arcs, never a circle that ends where it starts");
    let report =
        measure_candidate(&material, &t, &[(&cleared, v(5.0, 3.0).extend(0.0))], far.extend(0.0), &turn, limit + ANGLE_SLACK, ACCEPTANCE_STEP)
            .expect("the loop is measured");
    let worst = report.iter().map(|(_, arc, _)| *arc).fold(0.0f64, f64::max);
    println!("loop: rho {rho:.3}, bite {s:.3}, worst {:.1} deg of {:.0}", worst.to_degrees(), limit.to_degrees());
    assert!(worst <= limit + ANGLE_SLACK, "the loop measures {:.1} degrees", worst.to_degrees());
    assert!(worst > 0.0, "the loop bites the material, it is not a turn in air");
}
