//! Tests for the closed 3D sketch loops that lie in no plane (#34059): the issue's saddle and
//! five-curve loop, sides made of in-plane curves, curves hanging off a loop, networks, and the
//! rule that a planar loop stays with the planar search only.

use cad_values::{Plane, Vec2, Vec3};

use crate::loops3d::{ClosedLoop3D, ClosedLoops3D, find_spatial_3d_loops};
use crate::model::{CurveKind, Sketch};
use crate::profiles3d::find_planar_3d_profiles;
use crate::wire::{Wire, WireSpace};

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3 { x, y, z }
}

fn wire(id: &str, pts: &[Vec3]) -> Wire {
    Wire {
        id: id.into(),
        pts: pts.to_vec(),
        space: WireSpace::Component,
        link: None,
        fit: Vec::new(),
        ink_diameter: None,
        ink_color: None,
        arc: None,
        control: None,
        exact: Vec::new(),
        blend: None,
        handles: Vec::new(),
        handle_of: None,
    }
}

/// A 3D sketch with a 3D line between each point of `corners` and the next, round to the first.
fn lines(corners: &[Vec3]) -> Sketch {
    let mut sk = Sketch::new();
    sk.view.three_d = true;
    for (k, a) in corners.iter().enumerate() {
        let b = corners[(k + 1) % corners.len()];
        sk.wires.push(wire(&format!("w{}", k + 1), &[*a, b]));
    }
    sk
}

/// The issue's loop: its corners rise and fall 4 mm in turn round a 20 mm square, so it lies in
/// no plane (the plane through three corners misses the fourth by 8 mm along z).
fn saddle() -> Sketch {
    lines(&[v(0.0, 0.0, 0.0), v(20.0, 0.0, 4.0), v(20.0, 20.0, 0.0), v(0.0, 20.0, 4.0)])
}

fn loops(sk: &Sketch) -> Vec<Vec<String>> {
    let planar = find_planar_3d_profiles(sk, Plane::XY);
    find_spatial_3d_loops(sk, Plane::XY, &planar).into_iter().map(|l| l.curves).collect()
}

#[test]
fn the_issue_saddle_is_one_loop_in_drawing_order() {
    let sk = saddle();
    assert!(find_planar_3d_profiles(&sk, Plane::XY).is_empty(), "no planar loop: main listed none");
    assert_eq!(loops(&sk), vec![vec!["w1", "w2", "w3", "w4"]]);
}

#[test]
fn a_loop_runs_through_its_curves_whichever_way_each_was_drawn() {
    let mut sk = saddle();
    // w2 and w4 drawn the other way round: the loop still runs w1, w2, w3, w4.
    for k in [1, 3] {
        sk.wires[k].pts.reverse();
    }
    assert_eq!(loops(&sk), vec![vec!["w1", "w2", "w3", "w4"]]);
}

#[test]
fn the_issue_five_curve_loop_with_a_side_of_two_curves_is_one_loop() {
    let sk = lines(&[v(0.0, 0.0, 0.0), v(20.0, 0.0, 4.0), v(25.0, 12.0, 0.0), v(10.0, 22.0, 4.0), v(-4.0, 12.0, 0.0)]);
    assert_eq!(loops(&sk), vec![vec!["w1", "w2", "w3", "w4", "w5"]]);
}

#[test]
fn a_planar_loop_stays_with_the_planar_search() {
    // A square tilted about x: z = y / 2 at every corner, so it lies in one plane.
    let sk = lines(&[v(0.0, 0.0, 0.0), v(20.0, 0.0, 0.0), v(20.0, 20.0, 10.0), v(0.0, 20.0, 10.0)]);
    assert_eq!(find_planar_3d_profiles(&sk, Plane::XY).len(), 1);
    assert!(loops(&sk).is_empty());
}

#[test]
fn a_side_drawn_in_the_sketch_plane_takes_part() {
    // The saddle's first side as a line of the sketch plane (both its ends are at z = 0 there:
    // the loop (0,0,0), (20,0,0), (20,20,4), (0,20,0) lies in no plane either).
    let mut sk = lines(&[v(20.0, 0.0, 0.0), v(20.0, 20.0, 4.0), v(0.0, 20.0, 0.0), v(0.0, 0.0, 0.0)]);
    sk.wires.pop();
    let a = sk.add_point(Vec2 { x: 0.0, y: 0.0 }, None).unwrap();
    let b = sk.add_point(Vec2 { x: 20.0, y: 0.0 }, None).unwrap();
    let ci = sk.add_curve(CurveKind::Line { a, b }, None).unwrap();
    let id = sk.curves[ci].id.clone();
    assert_eq!(loops(&sk), vec![vec![id, "w1".into(), "w2".into(), "w3".into()]]);
}

#[test]
fn a_curve_hanging_off_a_loop_is_left_out_of_it() {
    let mut sk = saddle();
    sk.wires.push(wire("tail", &[v(20.0, 20.0, 0.0), v(30.0, 30.0, 9.0)]));
    sk.wires.push(wire("twig", &[v(30.0, 30.0, 9.0), v(40.0, 30.0, 9.0)]));
    assert_eq!(loops(&sk), vec![vec!["w1", "w2", "w3", "w4"]]);
}

#[test]
fn tangent_handles_take_no_part_in_a_loop() {
    // The saddle's last side as a spline, its first handle drawn right across to another corner,
    // where a line of the drawing would make a network of three curves at each end.
    let mut sk = saddle();
    sk.wires.pop();
    let id = sk.add_drawn_wire_in(&[v(0.0, 20.0, 4.0), v(-3.0, 10.0, 6.0), v(0.0, 0.0, 0.0)], WireSpace::Component).unwrap();
    let handle = sk.add_wire_handles(&id).unwrap().remove(0);
    sk.move_drawn_point(&handle, 1, v(20.0, 0.0, 4.0)).unwrap();
    assert_eq!(loops(&sk).len(), 1);
    assert_eq!(loops(&sk)[0].len(), 4);
}

#[test]
fn a_network_where_three_curves_meet_lists_no_loop() {
    // A diagonal across the saddle: two triangles (each planar) and the saddle share it; the
    // saddle is no longer the piece's one loop.
    let mut sk = saddle();
    sk.wires.push(wire("d", &[v(0.0, 0.0, 0.0), v(20.0, 20.0, 0.0)]));
    assert!(loops(&sk).is_empty());
}

#[test]
fn separate_loops_are_listed_in_the_order_of_their_first_curve() {
    let mut sk = saddle();
    let far = lines(&[v(100.0, 0.0, 0.0), v(120.0, 0.0, 4.0), v(120.0, 20.0, 0.0), v(100.0, 20.0, 4.0)]);
    for (k, mut w) in far.wires.into_iter().enumerate() {
        w.id = format!("f{}", k + 1);
        sk.wires.push(w);
    }
    assert_eq!(loops(&sk), vec![vec!["w1", "w2", "w3", "w4"], vec!["f1", "f2", "f3", "f4"]]);
}

#[test]
fn one_closed_curve_is_a_loop_of_its_own() {
    let mut sk = Sketch::new();
    sk.view.three_d = true;
    // A closed polyline over the saddle's corners.
    let ring = [v(0.0, 0.0, 0.0), v(20.0, 0.0, 4.0), v(20.0, 20.0, 0.0), v(0.0, 20.0, 4.0), v(0.0, 0.0, 0.0)];
    sk.wires.push(wire("ring", &ring));
    assert_eq!(loops(&sk), vec![vec!["ring"]]);
}

#[test]
fn a_3d_line_drawn_back_over_a_sketch_line_encloses_nothing() {
    let mut sk = Sketch::new();
    sk.view.three_d = true;
    let a = sk.add_point(Vec2 { x: 0.0, y: 0.0 }, None).unwrap();
    let b = sk.add_point(Vec2 { x: 20.0, y: 0.0 }, None).unwrap();
    sk.add_curve(CurveKind::Line { a, b }, None).unwrap();
    sk.wires.push(wire("w", &[v(20.0, 0.0, 0.0), v(0.0, 0.0, 0.0)]));
    assert!(loops(&sk).is_empty());
}

/// Curves whose ends meet only because they are shorter than the merge distance (10⁻⁵ mm), or that
/// run out and back along one line, enclose nothing, whatever kind they are; a little larger, a
/// curve that closes on itself is a loop.
#[test]
fn curves_that_stay_on_a_point_or_a_line_enclose_nothing() {
    let one = |w: Wire| {
        let mut sk = Sketch::new();
        sk.view.three_d = true;
        sk.wires.push(w);
        loops(&sk)
    };
    let none: Vec<Vec<String>> = Vec::new();
    // A line 5·10⁻⁶ mm long, its two ends one node.
    assert_eq!(one(wire("w", &[v(0.0, 0.0, 0.0), v(5e-6, 0.0, 0.0)])), none);
    // A curve of three corners in space, 4·10⁻⁶ mm along each axis and back; and 40 mm along each.
    let ring = |a: f64| [v(0.0, 0.0, 0.0), v(a, 0.0, 0.0), v(a, a, 0.0), v(0.0, a, a), v(0.0, 0.0, 0.0)];
    assert_eq!(one(wire("w", &ring(4e-6))), none);
    assert_eq!(one(wire("w", &ring(40.0))), vec![vec!["w"]]);
    // Drawn splines: through points out and back along a line, and round the same corners.
    let spline = |fit: &[Vec3]| {
        let mut sk = Sketch::new();
        sk.view.three_d = true;
        sk.add_drawn_wire_in(fit, WireSpace::Component).unwrap();
        loops(&sk).len()
    };
    let along = |t: f64| v(3.0 * t, 4.0 * t, 12.0 * t);
    assert_eq!(spline(&[along(0.0), along(1.0), along(2.0), along(0.5), along(0.0)]), 0);
    assert_eq!(spline(&ring(4e-6)), 0);
    assert_eq!(spline(&ring(40.0)), 1);
    // A spline drawn along a sketch line, its points on it: the two enclose nothing. Its middle
    // points 1 mm off the line, they do.
    let over = |aside: f64| {
        let mut sk = Sketch::new();
        sk.view.three_d = true;
        let a = sk.add_point(Vec2 { x: 0.0, y: 0.0 }, None).unwrap();
        let b = sk.add_point(Vec2 { x: 20.0, y: 0.0 }, None).unwrap();
        sk.add_curve(CurveKind::Line { a, b }, None).unwrap();
        let fit = [v(20.0, 0.0, 0.0), v(13.0, 0.0, aside), v(6.0, 0.0, aside), v(0.0, 0.0, 0.0)];
        sk.add_drawn_wire_in(&fit, WireSpace::Component).unwrap();
        find_planar_3d_profiles(&sk, Plane::XY).len() + loops(&sk).len()
    };
    assert_eq!(over(0.0), 0);
    assert!(over(1.0) > 0);
}

#[test]
fn without_3d_sketch_on_there_are_no_loops() {
    let mut sk = saddle();
    sk.view.three_d = false;
    assert!(loops(&sk).is_empty());
}

#[test]
fn a_loop_is_found_by_its_curves_and_by_no_other_set() {
    // The saddle, a flat triangle apart from it, and the saddle's own outline ids.
    let mut sk = saddle();
    let tri = [v(40.0, 0.0, 0.0), v(50.0, 0.0, 0.0), v(40.0, 0.0, 10.0)];
    for k in 0..3 {
        sk.wires.push(wire(&format!("t{}", k + 1), &[tri[k], tri[(k + 1) % 3]]));
    }
    let planar = find_planar_3d_profiles(&sk, Plane::XY);
    let listed = ClosedLoops3D::new(&sk, Plane::XY, &planar);
    let ids = |list: &[&str]| list.iter().map(|s| (*s).to_string()).collect::<Vec<String>>();
    let found = |list: &[&str]| listed.made_of(&ids(list)).map(|(i, l)| (i, l.curves().len()));
    assert_eq!(found(&["t1", "t2", "t3"]), Some((0, 3)), "a planar loop, by its outline");
    assert_eq!(found(&["w1", "w2", "w3", "w4"]), Some((1, 4)), "the saddle, listed after it");
    for gone in [&["w1", "w2", "w3"][..], &["w1", "w2", "w3", "w4", "w5"], &["w1", "w2", "w3", "t1"], &[]] {
        assert_eq!(found(gone), None, "{gone:?}");
    }
    // The index is the place in the one list, planar loops first, and nothing past its end.
    assert!(matches!(listed.get(0), Some(ClosedLoop3D::Planar(_))) && matches!(listed.get(1), Some(ClosedLoop3D::Spatial(_))));
    assert!(listed.get(2).is_none() && listed.iter().count() == 2);
    for (l, own, other) in [(listed.get(0).unwrap(), "t2", "w2"), (listed.get(1).unwrap(), "w2", "t2")] {
        assert!(l.bounded_by(own) && !l.bounded_by(other), "{own}");
    }
}

#[test]
fn a_loop_that_crosses_itself_in_a_plane_is_no_loop_in_no_plane() {
    // A bow tie of four lines in z = 0: w1 and w3 cross at (10, 10). The planar search lists the
    // triangles on either side of the crossing, each with parts of w1 and w3; the four whole lines
    // bound no one face, and they do lie in a plane.
    let sk = lines(&[v(0.0, 0.0, 0.0), v(20.0, 20.0, 0.0), v(20.0, 0.0, 0.0), v(0.0, 20.0, 0.0)]);
    let planar = find_planar_3d_profiles(&sk, Plane::XY);
    assert_eq!(planar.len(), 2);
    // Each triangle: base 20, the crossing 10 from it.
    assert!(planar.iter().all(|p| !p.outer_whole && (p.area - 100.0).abs() < 1e-9));
    assert!(loops(&sk).is_empty());
    // Two curves that cross where they are not joined (a figure eight): found by their ids as one
    // of its lobes, which says it is not the whole of them.
    let mut eight = Sketch::new();
    eight.view.three_d = true;
    eight.wires.push(wire("a", &[v(0.0, 0.0, 0.0), v(10.0, 5.0, 0.0), v(30.0, -5.0, 0.0), v(40.0, 0.0, 0.0)]));
    eight.wires.push(wire("b", &[v(0.0, 0.0, 0.0), v(10.0, -5.0, 0.0), v(30.0, 5.0, 0.0), v(40.0, 0.0, 0.0)]));
    let lobes = find_planar_3d_profiles(&eight, Plane::XY);
    let listed = ClosedLoops3D::new(&eight, Plane::XY, &lobes);
    assert!(!lobes.is_empty() && listed.iter().count() == lobes.len() && listed.iter().all(|l| matches!(l, ClosedLoop3D::Planar(_)) && !l.whole()));
    assert!(listed.made_of(&["a".into(), "b".into()]).is_some_and(|(_, l)| !l.whole()));
    // One corner lifted out of the plane: w1 and w3 miss each other, and the loop lies in no plane.
    let sk = lines(&[v(0.0, 0.0, 0.0), v(20.0, 20.0, 0.0), v(20.0, 0.0, 0.0), v(0.0, 20.0, 5.0)]);
    assert_eq!(loops(&sk), vec![vec!["w1", "w2", "w3", "w4"]]);
}
