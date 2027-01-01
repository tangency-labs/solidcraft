//! Select Hole Faces (#18102): the whole hole from any one of its faces, and nothing beside it.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use std::collections::BTreeSet;
use std::f64::consts::{PI, SQRT_2};

use serde_json::Value;
use solidcraft_derive::json;

use crate::{Sel, Session};

const CMD: &str = "select.hole_faces";

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap_or_else(|e| panic!("{command} {params}: {e}"))
}

/// The holes the command selects, each as its faces.
fn holes(s: &mut Session, params: Value) -> Vec<Vec<usize>> {
    let r = run(s, CMD, params);
    let holes: Vec<Vec<usize>> = serde_json::from_value(r["holes"].clone()).unwrap();
    assert_eq!(s.selection.len(), holes.iter().map(Vec::len).sum::<usize>(), "{r}");
    holes
}

/// The hole that has a face at `point`.
fn hole_at(s: &mut Session, point: [f64; 3]) -> Vec<usize> {
    run(s, "select.set", json!({"items": [{"type": "face", "body": "Part", "point": point}]}));
    let found = holes(s, json!({}));
    assert_eq!(found.len(), 1, "{point:?}: {found:?}");
    found.concat()
}

fn area(s: &Session, faces: &[usize]) -> f64 {
    let state = s.world_state().unwrap();
    let body = &state.body("Part").unwrap().body;
    faces.iter().map(|f| body.face_area(*f).unwrap().unwrap()).sum()
}

/// How many faces each hole of the part has, fewest first. Together they are every face of it but
/// `outside`, no two share one, each of a hole's faces finds that same hole, and a face outside finds
/// none.
fn whole_holes(s: &mut Session, outside: usize) -> Vec<usize> {
    let all = holes(s, json!({"body": "Part", "all": true}));
    let count = s.world_state().unwrap().body("Part").unwrap().body.face_count();
    let inside: BTreeSet<usize> = all.iter().flatten().copied().collect();
    let mut sizes: Vec<usize> = all.iter().map(Vec::len).collect();
    assert_eq!((inside.len(), sizes.iter().sum()), (count - outside, count - outside), "{all:?} of {count}");
    for f in 0..count {
        let found = s.execute(CMD, &json!({"body": "Part", "faces": [f]})).ok().map(|r| r["holes"].clone());
        assert_eq!(found, all.iter().find(|hole| hole.contains(&f)).map(|hole| json!([hole])), "face {f}");
    }
    sizes.sort_unstable();
    sizes
}

/// A block of 120 x 80 x 20 mm, with six faces of its own.
fn block() -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 120, "width": 80, "height": 20, "corner": [0, 0, 0], "body_name": "Part"}));
    s
}

/// Cut a round tool out of the part.
fn bore(s: &mut Session, base: [f64; 3], radius: f64, height: f64) {
    run(s, "solid.cylinder", json!({"base": base, "radius": radius, "height": height, "operation": "cut"}));
}

/// The kinds of hole the Hole command makes, with the area their faces have together.
#[test]
fn every_kind_of_hole_is_taken_whole() {
    let mut s = block();
    for (x, more) in [
        (15, json!({})),
        (35, json!({"depth": 8})),
        (55, json!({"type": "counterbore", "cb_diameter": 12, "cb_depth": 5})),
        (75, json!({"type": "countersink", "cs_diameter": 12, "cs_angle": "90 deg"})),
        (95, json!({"type": "drilled", "depth": 10, "tip_angle": "90 deg"})),
    ] {
        let mut hole = more;
        hole["position"] = json!([x, 40, 20]);
        hole["diameter"] = json!(6);
        run(&mut s, "solid.hole", hole);
    }
    assert_eq!(whole_holes(&mut s, 6), [1, 2, 2, 2, 3]);
    for (x, z, faces, want) in [
        (15.0, 10.0, 1, 120.0 * PI),
        (35.0, 15.0, 2, (48.0 + 9.0) * PI),
        (55.0, 10.0, 3, (60.0 + 27.0 + 90.0) * PI),
        (75.0, 10.0, 2, (27.0 * SQRT_2 + 102.0) * PI),
        (95.0, 15.0, 2, (60.0 + 9.0 * SQRT_2) * PI),
    ] {
        let hole = hole_at(&mut s, [x + 3.0, 40.0, z]);
        let got = area(&s, &hole);
        assert!(hole.len() == faces && (got - want).abs() < 1e-6, "{x}: {hole:?} with {got} mm², not {want}");
    }
}

/// A round at the mouth, one at the floor and one in the corner of a counterbore are part of the hole,
/// though a round leaves a gap between the walls it joins; the faces they run out into are not. The
/// groove of a retaining ring and a counterbore at each end belong to the hole they are in.
#[test]
fn rounds_grooves_and_both_ends_belong_to_their_hole() {
    let mut s = block();
    bore(&mut s, [20.0, 20.0, 10.0], 5.0, 20.0);
    bore(&mut s, [60.0, 20.0, -5.0], 3.0, 30.0);
    bore(&mut s, [60.0, 20.0, 15.0], 6.0, 10.0);
    bore(&mut s, [100.0, 20.0, -5.0], 4.0, 30.0);
    for (edge, radius) in [([25, 20, 20], 2), ([25, 20, 10], 1), ([66, 20, 15], 1), ([63, 20, 15], 1), ([104, 20, 20], 1)] {
        run(&mut s, "solid.fillet", json!({"edges": [edge], "radius": radius}));
    }
    run(&mut s, "solid.chamfer", json!({"edges": [[104, 20, 0]], "distance": 1}));
    bore(&mut s, [30.0, 60.0, -5.0], 3.0, 30.0);
    bore(&mut s, [30.0, 60.0, 8.0], 5.0, 3.0);
    bore(&mut s, [80.0, 60.0, -5.0], 3.0, 30.0);
    bore(&mut s, [80.0, 60.0, 16.0], 5.0, 10.0);
    bore(&mut s, [80.0, 60.0, -6.0], 5.0, 10.0);
    assert_eq!(whole_holes(&mut s, 6), [3, 4, 5, 5, 5]);
}

/// The round between a hole and the larger one it opens into is the smaller one's mouth and joins the
/// two no more than a sharp edge does: the four screw holes in the floor of a bearing seat, and a port
/// into the side of a bore. Nor does a round lead to the face a leaning hole starts on, or round the
/// open ends of a clip to its outside.
#[test]
fn a_rounded_mouth_ends_the_hole() {
    let mut s = block();
    bore(&mut s, [60.0, 40.0, 12.0], 15.0, 10.0);
    let screws = [(69.0, 40.0), (51.0, 40.0), (60.0, 49.0), (60.0, 31.0)];
    for (x, y) in screws {
        bore(&mut s, [x, y, -5.0], 2.0, 30.0);
    }
    let mouths: Vec<[f64; 3]> = screws.iter().map(|(x, y)| [x + 2.0, *y, 12.0]).collect();
    run(&mut s, "solid.fillet", json!({"edges": mouths, "radius": 0.5}));
    assert_eq!(whole_holes(&mut s, 6), [2, 2, 2, 2, 2]);

    let mut s = block();
    run(&mut s, "solid.cylinder", json!({"base": [60, -5, 10], "axis": [0, 1, 0], "radius": 6, "height": 100, "operation": "cut"}));
    bore(&mut s, [60.0, 40.0, 10.0], 2.0, 20.0);
    run(&mut s, "solid.fillet", json!({"edges": [[62, 40, 10.0 + 32_f64.sqrt()]], "radius": 0.5}));
    assert_eq!(whole_holes(&mut s, 6), [1, 2]);

    let mut s = block();
    run(&mut s, "solid.hole", json!({"position": [40, 40, 20], "direction": [0.6, 0, -0.8], "diameter": 8}));
    run(&mut s, "solid.fillet", json!({"edges": [[40, 44, 20]], "radius": 0.5}));
    assert_eq!(whole_holes(&mut s, 6).len(), 1);

    let mut s = crate::session();
    let (inner, outer) = (10.0 / SQRT_2, 13.0 / SQRT_2);
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    for (start, end, through) in [
        ([inner, inner], [inner, -inner], [-10.0, 0.0]),
        ([outer, outer], [outer, -outer], [-13.0, 0.0]),
        ([inner, inner], [outer, outer], [outer, inner]),
        ([inner, -inner], [outer, -outer], [outer, -inner]),
    ] {
        run(&mut s, "sketch.arc.three_point", json!({"start": start, "end": end, "through": through}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 8, "body_name": "Part"}));
    assert_eq!(whole_holes(&mut s, 3), [3], "the inside and the two round ends");
}

/// A countersink stays with its hole where the edge at its mouth is rounded or chamfered, or the one at
/// the hole is rounded.
#[test]
fn a_countersink_with_a_worked_edge_stays_with_its_hole() {
    let mut s = block();
    for x in [30, 70, 100] {
        run(&mut s, "solid.hole", json!({"position": [x, 40, 20], "diameter": 6, "type": "countersink", "cs_diameter": 12, "cs_angle": "90 deg"}));
    }
    run(&mut s, "solid.fillet", json!({"edges": [[36, 40, 20]], "radius": 0.5}));
    run(&mut s, "solid.fillet", json!({"edges": [[73, 40, 17]], "radius": 0.5}));
    run(&mut s, "solid.chamfer", json!({"edges": [[106, 40, 20]], "distance": 0.5}));
    assert_eq!(whole_holes(&mut s, 6), [3, 3, 3]);
}

/// A bore is taken with its keyway, through or blind.
#[test]
fn a_keyway_is_taken_with_its_bore() {
    for z in [-5, 8] {
        let mut s = block();
        bore(&mut s, [40.0, 40.0, f64::from(z)], 11.0, 40.0);
        run(&mut s, "solid.box", json!({"corner": [48, 37, z], "length": 6, "width": 6, "height": 40, "operation": "cut"}));
        assert_eq!(whole_holes(&mut s, 6).len(), 1, "from {z}");
    }
}

/// Two holes that run into each other are one where they share their floor, and two where they don't.
#[test]
fn overlapping_holes_are_one_when_they_share_their_floor() {
    for (depth, want) in [(8.0, 1), (12.0, 2)] {
        let mut s = block();
        bore(&mut s, [40.0, 40.0, 12.0], 5.0, 20.0);
        bore(&mut s, [46.0, 40.0, 20.0 - depth], 5.0, 20.0);
        assert_eq!(whole_holes(&mut s, 6).len(), want, "{depth}");
    }
}

/// A slot is taken with its flat sides, its floor and the wider slot over it.
#[test]
fn a_slot_is_taken_with_its_sides_floor_and_counterbore() {
    let mut s = block();
    for (y, width, distance) in [(20, 6, 20), (40, 6, 12), (60, 6, 20), (60, 12, 5)] {
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.slot.center_to_center", json!({"p0": [30, y], "p1": [60, y], "width": width}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": distance, "operation": "cut"}));
    }
    assert_eq!(whole_holes(&mut s, 6), [4, 5, 9]);
}

/// Holes that meet or stand in one another's floor are holes of their own; a pocket, a boss and the
/// outside are of none.
#[test]
fn a_hole_ends_where_another_or_a_pocket_begins() {
    let mut s = block();
    bore(&mut s, [30.0, 40.0, -5.0], 5.0, 30.0);
    run(&mut s, "solid.cylinder", json!({"base": [30, -5, 10], "axis": [0, 1, 0], "radius": 3, "height": 100, "operation": "cut"}));
    bore(&mut s, [90.0, 40.0, 12.0], 15.0, 10.0);
    for (x, y) in [(81.0, 40.0), (99.0, 40.0), (90.0, 31.0), (90.0, 49.0)] {
        bore(&mut s, [x, y, -5.0], 2.0, 30.0);
    }
    run(&mut s, "solid.box", json!({"corner": [50, 10, 15], "length": 10, "width": 10, "height": 10, "operation": "cut"}));
    run(&mut s, "solid.cylinder", json!({"base": [55, 60, 20], "radius": 5, "height": 6, "operation": "join"}));
    // the pocket has five faces and the boss two
    assert_eq!(whole_holes(&mut s, 6 + 5 + 2), [1, 1, 1, 1, 1, 1, 1, 2]);
}

/// A modelled thread leaves the wall in strips between its flanks: they are all of the hole.
#[test]
fn a_modelled_thread_is_part_of_its_hole() {
    for more in [json!({}), json!({"depth": 12}), json!({"type": "countersink", "cs_diameter": 12, "cs_angle": "90 deg"})] {
        let mut s = block();
        let mut hole = more;
        hole["position"] = json!([40, 40, 20]);
        hole["thread"] = json!("M8");
        hole["modeled"] = json!(true);
        run(&mut s, "solid.hole", hole.clone());
        let sizes = whole_holes(&mut s, 6);
        assert!(sizes.len() == 1 && sizes[0] > 2, "{hole}: {sizes:?}");
        run(&mut s, "solid.move", json!({"bodies": ["Part"], "translate": [10, 0, 5], "axis": [1, 0, 0], "angle": "30 deg"}));
        assert_eq!(whole_holes(&mut s, 6), sizes, "{hole}, moved");
    }
}

/// A leaning hole, a hole across a rod with its curved mouth rounded, and the holes of a mirrored
/// body, whose faces are turned the other way.
#[test]
fn leaning_mirrored_and_curved_holes_are_taken_whole() {
    let mut s = block();
    run(
        &mut s,
        "solid.hole",
        json!({"position": [40, 40, 20], "direction": [0.6, 0, -0.8], "diameter": 8, "type": "counterbore", "cb_diameter": 14, "cb_depth": 6}),
    );
    bore(&mut s, [90.0, 40.0, 10.0], 5.0, 20.0);
    run(&mut s, "solid.fillet", json!({"edges": [[95, 40, 20]], "radius": 1}));
    assert_eq!(whole_holes(&mut s, 6), [3, 3]);
    run(&mut s, "solid.mirror", json!({"bodies": ["Part"], "plane": "YZ"}));
    run(&mut s, "solid.remove", json!({"bodies": ["Part"]}));
    run(&mut s, "body.rename", json!({"body": "Part (2)", "name": "Part"}));
    assert_eq!(whole_holes(&mut s, 6), [3, 3]);

    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 60, "body_name": "Part"}));
    run(&mut s, "solid.cylinder", json!({"base": [-30, 0, 30], "axis": [1, 0, 0], "radius": 4, "height": 60, "operation": "cut"}));
    assert_eq!(whole_holes(&mut s, 3), [1]);
    run(&mut s, "solid.fillet", json!({"edges": [[384_f64.sqrt(), 4, 30]], "radius": 1}));
    assert_eq!(whole_holes(&mut s, 3), [2]);
}

/// The picked face stays as it was picked, `add` keeps what was selected, selecting is no undo step,
/// and a call that names no hole is refused with the selection as it was.
#[test]
fn the_selection_is_kept_where_it_should_be() {
    let mut s = block();
    bore(&mut s, [30.0, 40.0, 10.0], 5.0, 20.0);
    bore(&mut s, [70.0, 40.0, 10.0], 5.0, 20.0);
    let history = (s.undo.len(), s.redo.len());
    let wall = |x: f64| json!({"type": "face", "body": "Part", "point": [x + 5.0, 40, 15]});
    assert!(s.execute(CMD, &json!({})).is_err(), "nothing selected");
    run(&mut s, "select.set", json!({"items": [wall(30.0)]}));
    let picked = s.selection.clone();
    let first = holes(&mut s, json!({}));
    assert!(first.len() == 1 && first[0].len() == 2 && s.selection.contains(&picked[0]), "{first:?} {:?}", s.selection);
    run(&mut s, "select.set", json!({"items": [wall(30.0), wall(70.0)]}));
    assert_eq!(holes(&mut s, json!({})).len(), 2, "one face of each");
    run(&mut s, "select.set", json!({"items": [{"type": "body", "name": "Part"}]}));
    assert_eq!(run(&mut s, CMD, json!({"body": "Part", "faces": first[0], "add": true}))["selected"], 3);
    assert_eq!(history, (s.undo.len(), s.redo.len()), "selecting is no undo step");

    run(&mut s, "solid.box", json!({"body_name": "Plain", "corner": [200, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new"}));
    let selected = s.selection.clone();
    for params in [
        json!({"body": "Part"}),
        json!({"faces": [0]}),
        json!({"body": "Missing", "all": true}),
        json!({"body": "Plain", "all": true}),
        json!({"body": "Plain", "faces": [0]}),
        json!({"body": "Part", "faces": []}),
        json!({"body": "Part", "faces": [u64::MAX]}),
        json!({"body": "Part", "faces": [-1]}),
        json!({"body": "Part", "faces": first[0], "all": "yes"}),
        json!({"body": "Part", "faces": first[0], "extra": true}),
        json!([]),
    ] {
        assert!(s.execute(CMD, &params).is_err(), "{params}");
        assert_eq!(s.selection, selected, "{params}");
    }
    run(&mut s, "select.set", json!({"items": [wall(30.0), {"type": "face", "body": "Plain", "index": 0}]}));
    assert!(s.execute(CMD, &json!({})).is_err(), "two bodies");
    assert!(s.selection.iter().all(|x| matches!(x, Sel::Face { .. })) && s.selection.len() == 2);
}
