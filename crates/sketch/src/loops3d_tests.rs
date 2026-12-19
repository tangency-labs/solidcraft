//! Tests for the closed 3D sketch loops that lie in no plane (#34059): the issue's saddle and
//! five-curve loop, sides made of in-plane curves, curves hanging off a loop, networks, and the
//! rule that a planar loop stays with the planar search only.

use cad_values::{Plane, Vec2, Vec3};

use crate::loops3d::find_spatial_3d_loops;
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

#[test]
fn without_3d_sketch_on_there_are_no_loops() {
    let mut sk = saddle();
    sk.view.three_d = false;
    assert!(loops(&sk).is_empty());
}
