//! `solid.stretch` (#20512): a 40 x 30 x 20 mm box, its sizes derived by hand.
#![allow(clippy::unwrap_used, clippy::panic)]

use crate::Session;
use serde_json::{Value, json};
use solidcraft_doc::Document;

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap_or_else(|error| panic!("{command}: {error}"))
}

fn block() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"}));
    s
}

/// A corner of a body's box, as these tests read it.
#[derive(Clone, Copy, Debug)]
struct P {
    x: f64,
    y: f64,
    z: f64,
}

impl P {
    fn of(v: [f64; 3]) -> P {
        P { x: v[0], y: v[1], z: v[2] }
    }

    /// How far it is from `q`.
    fn dist(self, q: [f64; 3]) -> f64 {
        ((self.x - q[0]).powi(2) + (self.y - q[1]).powi(2) + (self.z - q[2]).powi(2)).sqrt()
    }
}

fn size(s: &Session) -> (P, P, f64) {
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let m = solidcraft_kernel::measure(&s.model.state().body("Block").unwrap().body).unwrap();
    (P::of(m.bbox.min.into()), P::of(m.bbox.max.into()), m.volume)
}

#[test]
fn a_stretch_along_x_makes_the_box_longer_and_the_left_side_stays_put() {
    let mut s = block();
    let v = run(&mut s, "solid.stretch", json!({"body": "Block", "direction": "+x", "distance": "15 mm"}));
    assert_eq!(v["changed_bodies"], json!(["Block"]));
    let (min, max, volume) = size(&s);
    assert!(min.dist([0.0; 3]) < 1e-9 && max.dist([55.0, 30.0, 20.0]) < 1e-6, "{min:?} {max:?}");
    assert!((volume - 55.0 * 30.0 * 20.0).abs() < 1e-6, "{volume}");
    // Undo, redo, and the saved design, all give the same body.
    let saved = s.doc.to_json();
    run(&mut s, "edit.undo", json!({}));
    assert!((size(&s).1.x - 40.0).abs() < 1e-9);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.to_json(), saved);
    let reopened = Session::new(Document::from_json(&saved).unwrap());
    assert!((size(&reopened).1.x - 55.0).abs() < 1e-6);
}

#[test]
fn a_stretch_toward_minus_z_keeps_the_top_and_a_shrink_takes_a_slice_out() {
    let mut s = block();
    run(&mut s, "solid.stretch", json!({"body": "Block", "direction": "-z", "at": 5, "distance": 10}));
    let (min, max, _) = size(&s);
    assert!((min.z + 10.0).abs() < 1e-6 && (max.z - 20.0).abs() < 1e-6, "{min:?} {max:?}");
    run(&mut s, "solid.stretch", json!({"body": "Block", "direction": "+y", "distance": -12}));
    let (min, max, volume) = size(&s);
    assert!((min.y - 0.0).abs() < 1e-6 && (max.y - 18.0).abs() < 1e-6, "{min:?} {max:?}");
    assert!((volume - 40.0 * 18.0 * 30.0).abs() < 1e-6, "{volume}");
}

#[test]
fn the_stretch_follows_its_parameter() {
    let mut s = block();
    run(&mut s, "parameters.add", json!({"name": "extra", "expression": "10 mm"}));
    run(&mut s, "solid.stretch", json!({"body": "Block", "direction": "+x", "distance": "extra"}));
    assert!((size(&s).1.x - 50.0).abs() < 1e-6);
    run(&mut s, "parameters.change", json!({"name": "extra", "expression": "25 mm"}));
    assert!((size(&s).1.x - 65.0).abs() < 1e-6);
    run(&mut s, "parameters.change", json!({"name": "extra", "expression": "-5 mm"}));
    assert!((size(&s).1.x - 35.0).abs() < 1e-6);
}

#[test]
fn bad_input_is_refused_and_leaves_the_design_as_it_was() {
    let mut s = block();
    let before = s.doc.to_json();
    for p in [
        json!({"body": "Block", "direction": "sideways", "distance": 5}),
        json!({"body": "Block", "direction": "+x"}),
        json!({"body": "Nothing", "direction": "+x", "distance": 5}),
        json!({"body": "Block", "direction": "+x", "distance": "nonsense"}),
        json!({"direction": "+x", "distance": 5}),
    ] {
        assert!(s.execute("solid.stretch", &p).is_err(), "{p}");
        assert_eq!(s.doc.to_json(), before, "{p}");
    }
    // A shrink of more than lies in front of the cut is the feature's error, with why.
    let err = s.execute("solid.stretch", &json!({"body": "Block", "direction": "+x", "at": 30, "distance": -15})).unwrap_err().to_string();
    assert!(err.contains("takes out everything in front of the cut plane"), "{err}");
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn a_cut_measured_from_a_picked_face_follows_that_face() {
    let mut s = block();
    // A 10 mm boss on top (z 20…30) over x 0…10: the plain stretch along +X is past x = 10.
    run(&mut s, "solid.box", json!({"corner": [0, 0, 20], "length": 10, "width": 30, "height": 10, "body_name": "Boss"}));
    run(&mut s, "solid.combine", json!({"target": "Block", "tools": ["Boss"], "operation": "join"}));
    // Cut 5 mm past the boss's side face at x = 10: x = 15, clear of the boss.
    run(&mut s, "solid.stretch", json!({"body": "Block", "direction": "+x", "from": [10, 15, 25], "at": 5, "distance": 10}));
    let (_, max, volume) = size(&s);
    assert!((max.x - 50.0).abs() < 1e-6, "{max:?}");
    assert!((volume - (50.0 * 30.0 * 20.0 + 10.0 * 30.0 * 10.0)).abs() < 1e-6, "{volume}");
    // The same cut measured from the side that stays put (x = 0) gives the same body.
    let mut other = block();
    run(&mut other, "solid.box", json!({"corner": [0, 0, 20], "length": 10, "width": 30, "height": 10, "body_name": "Boss"}));
    run(&mut other, "solid.combine", json!({"target": "Block", "tools": ["Boss"], "operation": "join"}));
    run(&mut other, "solid.stretch", json!({"body": "Block", "direction": "+x", "at": 15, "distance": 10}));
    assert!((size(&other).2 - volume).abs() < 1e-6);
}

#[test]
fn one_step_stretches_along_two_axes_and_refuses_two_along_one() {
    let mut s = block();
    run(
        &mut s,
        "solid.stretch",
        json!({"body": "Block", "stretches": [{"direction": "+x", "distance": 15}, {"direction": "-y", "at": 10, "distance": 5}]}),
    );
    let (min, max, volume) = size(&s);
    assert!(min.dist([0.0, -5.0, 0.0]) < 1e-6 && max.dist([55.0, 30.0, 20.0]) < 1e-6, "{min:?} {max:?}");
    assert!((volume - 55.0 * 35.0 * 20.0).abs() < 1e-6, "{volume}");
    assert_eq!(s.doc.features.iter().filter(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Stretch { .. })).count(), 1);
    let before = s.doc.to_json();
    for p in [
        json!({"body": "Block", "stretches": [{"direction": "+x", "distance": 5}, {"direction": "-x", "distance": 5}]}),
        json!({"body": "Block", "stretches": []}),
        json!({"body": "Block", "stretches": "x"}),
    ] {
        assert!(s.execute("solid.stretch", &p).is_err(), "{p}");
        assert_eq!(s.doc.to_json(), before, "{p}");
    }
}

/// A 100 x 60 rectangle on XY with its left side fixed, its bottom dimensioned 100 and its
/// right side 60, extruded 10 into `Plate`.
fn plate() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plate"}));
    let sides = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}))["sides"].clone();
    run(&mut s, "sketch.dimension", json!({"entities": [sides["bottom"]], "value": 100}));
    run(&mut s, "sketch.dimension", json!({"entities": [sides["right"]], "value": 60}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": sides["left"], "fixed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Plate", "distance": 10, "body_name": "Plate"}));
    s
}

fn plate_box(s: &Session) -> (P, P) {
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let m = solidcraft_kernel::measure(&s.model.state().body("Plate").unwrap().body).unwrap();
    (P::of(m.bbox.min.into()), P::of(m.bbox.max.into()))
}

fn stretch_steps(s: &Session) -> usize {
    s.doc.features.iter().filter(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Stretch { .. })).count()
}

#[test]
fn edit_sketch_grows_the_dimension_across_the_cut_and_the_extrude_depth() {
    let mut s = plate();
    // Along X, in the sketch's plane: the 100 mm bottom spans the cut at x = 50 and becomes 115.
    let v = run(&mut s, "solid.stretch", json!({"body": "Plate", "direction": "+x", "at": 50, "distance": 15, "edit_sketch": true}));
    assert_eq!(v["made_by"], json!("sketch"), "{v}");
    assert_eq!(stretch_steps(&s), 0, "no Stretch step: the sketch changed");
    let (min, max) = plate_box(&s);
    assert!(min.dist([0.0; 3]) < 1e-6 && max.dist([115.0, 60.0, 10.0]) < 1e-6, "{min:?} {max:?}");
    // Along Z, the Extrude's direction: its depth grows from 10 to 15.
    let v = run(&mut s, "solid.stretch", json!({"body": "Plate", "direction": "+z", "at": 5, "distance": 5, "edit_sketch": true}));
    assert_eq!(v["made_by"], json!("sketch"), "{v}");
    assert!((plate_box(&s).1.z - 15.0).abs() < 1e-6);
    assert_eq!(stretch_steps(&s), 0);
    // Undo takes each change back whole.
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert!(plate_box(&s).1.dist([100.0, 60.0, 10.0]) < 1e-6);
}

#[test]
fn edit_sketch_falls_back_to_a_stretch_step_and_says_why() {
    // A box has no sketch: a Stretch step, and why the sketch was not changed.
    let mut s = block();
    let v = run(&mut s, "solid.stretch", json!({"body": "Block", "direction": "+x", "distance": 15, "edit_sketch": true}));
    assert_eq!(v["made_by"], json!("step"), "{v}");
    assert!(v["sketch_not_edited"].as_str().is_some_and(|w| w.contains("Extrude")), "{v}");
    assert!((size(&s).1.x - 55.0).abs() < 1e-6);
    // A plate shrunk from its fixed side: the sketch's side would move, so a Stretch step too.
    let mut s = plate();
    let v = run(&mut s, "solid.stretch", json!({"body": "Plate", "direction": "-z", "at": 5, "distance": 2, "edit_sketch": true}));
    assert_eq!(v["made_by"], json!("step"), "{v}");
    assert_eq!(stretch_steps(&s), 1);
}

#[test]
fn edit_sketch_moves_a_hole_drawn_beyond_the_cut_in_another_sketch() {
    let mut s = plate();
    // A 10 mm hole at (80, 30), drawn in its own sketch and cut through the plate.
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Hole"}));
    run(&mut s, "sketch.circle.center", json!({"center": [80, 30], "radius": 5, "id": "bore"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Hole", "distance": 10, "operation": "cut", "targets": ["Plate"]}));
    let before = solidcraft_kernel::measure(&s.model.state().body("Plate").unwrap().body).unwrap().volume;
    let v = run(&mut s, "solid.stretch", json!({"body": "Plate", "direction": "+x", "at": 50, "distance": 15, "edit_sketch": true}));
    assert_eq!(v["made_by"], json!("sketch"), "{v}");
    assert_eq!(stretch_steps(&s), 0);
    let (_, max) = plate_box(&s);
    assert!((max.x - 115.0).abs() < 1e-6, "{max:?}");
    let after = solidcraft_kernel::measure(&s.model.state().body("Plate").unwrap().body).unwrap().volume;
    assert!((after - (before + 15.0 * 60.0 * 10.0)).abs() < 1e-6, "{after} vs {before}");
    // The hole's sketch moved its circle with the part: its centre is at x = 95 now.
    let st = s.model.state();
    let hole = st.sketches.iter().find(|k| k.name == "Hole").unwrap();
    let centre = hole.sketch.points.iter().map(|p| p.pos.x).fold(f64::NEG_INFINITY, f64::max);
    assert!((centre - 95.0).abs() < 1e-6, "{centre}");
}

/// A 100 x 60 plate held only at its bottom-left corner, so both X and Y can grow.
fn corner_plate() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plate"}));
    let rect = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s, "sketch.dimension", json!({"entities": [rect["sides"]["bottom"]], "value": 100}));
    run(&mut s, "sketch.dimension", json!({"entities": [rect["sides"]["right"]], "value": 60}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": rect["corners"]["bottom_left"], "fixed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Plate", "distance": 10, "body_name": "Plate"}));
    s
}

#[test]
fn edit_sketch_adds_both_axes_moves_to_a_corner_that_both_move() {
    // X then Y in one step. A free hole centre at (80, 45) is beyond both cuts, so it moves 15
    // along X and 10 along Y: the second axis adds to the first axis's move instead of starting
    // again from where the point was solved.
    let mut s = corner_plate();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Hole"}));
    run(&mut s, "sketch.circle.center", json!({"center": [80, 45], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Hole", "distance": 10, "operation": "cut", "targets": ["Plate"]}));
    let v = run(
        &mut s,
        "solid.stretch",
        json!({"body": "Plate", "edit_sketch": true, "stretches": [
            {"direction": "+x", "at": 50, "distance": 15},
            {"direction": "+y", "at": 30, "distance": 10}
        ]}),
    );
    assert_eq!(v["made_by"], json!("sketch"), "{v}");
    assert_eq!(stretch_steps(&s), 0);
    let (min, max) = plate_box(&s);
    assert!(min.dist([0.0; 3]) < 1e-6 && max.dist([115.0, 70.0, 10.0]) < 1e-6, "{min:?} {max:?}");
    let st = s.model.state();
    let hole = st.sketches.iter().find(|k| k.name == "Hole").unwrap();
    assert!(
        hole.sketch.points.iter().any(|p| (p.pos.x - 95.0).abs() < 1e-6 && (p.pos.y - 55.0).abs() < 1e-6),
        "the hole centre is not at (95, 55): {:?}",
        hole.sketch.points.iter().map(|p| p.pos).collect::<Vec<_>>()
    );
}

#[test]
fn edit_sketch_leaves_another_bodys_sketch_alone() {
    // A second body drawn beyond the cut, in its own sketch: stretching the plate does not move it.
    let mut s = plate();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Other"}));
    run(&mut s, "sketch.circle.center", json!({"center": [80, 100], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Other", "distance": 10, "body_name": "Peg"}));
    let v = run(&mut s, "solid.stretch", json!({"body": "Plate", "direction": "+x", "at": 50, "distance": 15, "edit_sketch": true}));
    assert_eq!(v["made_by"], json!("sketch"), "{v}");
    assert!((plate_box(&s).1.x - 115.0).abs() < 1e-6);
    let st = s.model.state();
    let other = st.sketches.iter().find(|k| k.name == "Other").unwrap();
    let centre = other.sketch.points.iter().map(|p| p.pos.x).fold(f64::NEG_INFINITY, f64::max);
    assert!((centre - 80.0).abs() < 1e-6, "the other body's circle moved to {centre}");
    let peg = solidcraft_kernel::measure(&st.body("Peg").unwrap().body).unwrap();
    assert!(((peg.bbox.min.x + peg.bbox.max.x) / 2.0 - 80.0).abs() < 1e-6, "{:?}", peg.bbox);
}

#[test]
fn with_no_cut_given_the_stretch_cuts_clear_of_a_hole_in_the_middle() {
    // A 10 mm hole through the plate's middle (x 45 to 55): half the plate's length would cut
    // through it. The proposal is the middle of a plain run instead (solidcore's, from the faces).
    let mut s = plate();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Hole"}));
    run(&mut s, "sketch.circle.center", json!({"center": [50, 30], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Hole", "distance": 10, "operation": "cut", "targets": ["Plate"]}));
    run(&mut s, "solid.stretch", json!({"body": "Plate", "direction": "+x", "distance": 15}));
    assert!((plate_box(&s).1.x - 115.0).abs() < 1e-6);
    let at = s.doc.features.iter().find_map(|f| match &f.kind {
        solidcraft_doc::FeatureKind::Stretch { stretches, .. } => stretches.first().map(|one| one.at.as_str().to_string()),
        _ => None,
    });
    assert_eq!(at.as_deref(), Some("22.5 mm"));
}

#[test]
fn a_stretch_step_reopens_and_changes_through_redefine() {
    // Editing a Stretch step from the timeline sends `timeline.redefine` with `solid.stretch`:
    // it must count as a command that makes a feature.
    let mut s = block();
    run(&mut s, "solid.stretch", json!({"body": "Block", "direction": "+x", "distance": 15}));
    assert!((size(&s).1.x - 55.0).abs() < 1e-6);
    let id = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Stretch { .. })).map(|f| f.id).unwrap();
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": id, "command": "solid.stretch", "params": {"body": "Block", "direction": "-x", "at": 10, "distance": 34}}),
    );
    // The left side moves now: 34 mm out past x = 0, the right side stays at 40.
    let (min, max, _) = size(&s);
    assert!((min.x + 34.0).abs() < 1e-6 && (max.x - 40.0).abs() < 1e-6, "{min:?} {max:?}");
    assert_eq!(s.doc.features.iter().filter(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Stretch { .. })).count(), 1);
}

/// A 60 x 30 profile with an arched top (up to y = 40 at x = 30), extruded 20 up z and shelled to
/// 2 mm walls with its top face open: a part like the wavy shelled one from the field.
fn arched_shell() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Arch"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 30], [0, 0], [60, 0], [60, 30]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [60, 30], "end": [0, 30], "through": [30, 40]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Arch", "distance": 20, "body_name": "Block"}));
    run(&mut s, "solid.shell", json!({"faces": [[30, 15, 20]], "thickness": 2}));
    s
}

#[test]
fn a_shelled_arched_part_stretches_along_its_straight_walls_and_up_its_height() {
    let mut s = arched_shell();
    let (min0, max0, v0) = size(&s);
    // Up z every wall runs with the stretch: 10 more adds the floor-less section, so the volume
    // grows by (v0 - floor) / 18 * 10 for a 2 mm floor; checked by the height and by growth.
    run(&mut s, "solid.stretch", json!({"body": "Block", "direction": "+z", "at": 10, "distance": 10}));
    let (min, max, v1) = size(&s);
    assert!((max.z - max0.z - 10.0).abs() < 1e-6 && (min.z - min0.z).abs() < 1e-9, "{min:?} {max:?}");
    assert!(v1 > v0, "{v1} {v0}");
    // Along y, a cut at 15 crosses only the straight side walls and the floor.
    run(&mut s, "solid.stretch", json!({"body": "Block", "direction": "+y", "at": 15, "distance": 12}));
    let (_, max, v2) = size(&s);
    assert!((max.y - max0.y - 12.0).abs() < 1e-6, "{max:?}");
    // The section square to y there is two 2 mm walls and the 2 mm floor: (2 + 2) x 30 + 56 x 2.
    assert!((v2 - v1 - 12.0 * (4.0 * 30.0 + 56.0 * 2.0)).abs() < 1e-4, "{}", v2 - v1);
}

#[test]
fn a_cut_across_an_arched_wall_is_refused_by_name_and_changes_nothing() {
    let mut s = arched_shell();
    let before = s.doc.to_json();
    let err = s.execute("solid.stretch", &json!({"body": "Block", "direction": "+x", "at": 20, "distance": 10})).unwrap_err().to_string();
    assert!(err.contains("The cut plane crosses a round face across the direction"), "{err}");
    assert!(err.contains("move the plane clear of it"), "{err}");
    assert_eq!(s.doc.to_json(), before);
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

#[test]
fn a_long_stretch_builds_in_one_step() {
    // 800 mm on a 40 mm block takes many passes; once that failed to join with a kernel error.
    let mut s = block();
    run(&mut s, "solid.stretch", json!({"body": "Block", "direction": "+x", "at": 20, "distance": "800 mm"}));
    let (min, max, volume) = size(&s);
    assert!(min.x.abs() < 1e-9 && (max.x - 840.0).abs() < 1e-6, "{min:?} {max:?}");
    assert!((volume - 840.0 * 30.0 * 20.0).abs() < 1e-3, "{volume}");
}

#[test]
fn a_stretch_step_suppressed_or_deleted_gives_back_the_body() {
    let mut s = block();
    run(&mut s, "solid.stretch", json!({"body": "Block", "direction": "+x", "distance": 15, "name": "Longer"}));
    assert!((size(&s).1.x - 55.0).abs() < 1e-6);
    run(&mut s, "timeline.suppress", json!({"feature": "Longer", "suppressed": true}));
    assert!((size(&s).1.x - 40.0).abs() < 1e-9);
    run(&mut s, "timeline.suppress", json!({"feature": "Longer", "suppressed": false}));
    assert!((size(&s).1.x - 55.0).abs() < 1e-6);
    run(&mut s, "timeline.delete", json!({"features": ["Longer"]}));
    assert!((size(&s).1.x - 40.0).abs() < 1e-9);
    assert_eq!(stretch_steps(&s), 0);
}

#[test]
fn features_after_a_stretch_build_on_the_stretched_body_and_follow_it() {
    let mut s = block();
    run(&mut s, "parameters.add", json!({"name": "extra", "expression": "15 mm"}));
    run(&mut s, "solid.stretch", json!({"body": "Block", "direction": "+x", "distance": "extra"}));
    // A hole in the new length, then a round on the far top edge (x = 55).
    run(&mut s, "solid.hole", json!({"position": [40, 15, 20], "diameter": 6, "name": "Bore"}));
    run(&mut s, "solid.fillet", json!({"edges": [[55, 15, 20]], "radius": 2, "name": "Round"}));
    let (_, max, _) = size(&s);
    assert!((max.x - 55.0).abs() < 1e-6, "{max:?}");
    // Shorten the stretch: the hole stays where it was drawn and the later steps still build.
    run(&mut s, "parameters.change", json!({"name": "extra", "expression": "12 mm"}));
    let (_, max, _) = size(&s);
    assert!((max.x - 52.0).abs() < 1e-6, "{max:?}");
}

#[test]
fn a_body_in_a_moved_component_stretches_by_its_own_size() {
    // A 40 x 30 x 20 box in a component shown 50 mm along x: the stretch works in the
    // component's frame, so the box grows by the distance wherever the component is shown.
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [50, 0, 0]}));
    run(&mut s, "solid.stretch", json!({"body": "Block", "direction": "+x", "distance": 15}));
    let (min, max, volume) = size(&s);
    assert!((max.x - min.x - 55.0).abs() < 1e-6, "{min:?} {max:?}");
    assert!((volume - 55.0 * 30.0 * 20.0).abs() < 1e-6, "{volume}");
    // A cut measured from the face at y = 30 (in the component), 10 back: y = 20.
    run(&mut s, "solid.stretch", json!({"body": "Block", "direction": "+y", "from": [20, 30, 10], "at": -10, "distance": 5}));
    let (min, max, _) = size(&s);
    assert!((max.y - min.y - 35.0).abs() < 1e-6, "{min:?} {max:?}");
}

#[test]
fn edit_sketch_keeps_the_unit_a_length_was_written_in() {
    // A 4 in plate (101.6 mm), its length a parameter in inches: 1 in more is `5 in`, not mm.
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "long", "expression": "4 in"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plate"}));
    let sides = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [101.6, 60]}))["sides"].clone();
    run(&mut s, "sketch.dimension", json!({"entities": [sides["bottom"]], "value": "long"}));
    run(&mut s, "sketch.dimension", json!({"entities": [sides["right"]], "value": 60}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": sides["left"], "fixed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Plate", "distance": 10, "body_name": "Plate"}));
    let v = run(&mut s, "solid.stretch", json!({"body": "Plate", "direction": "+x", "at": 50, "distance": "1 in", "edit_sketch": true}));
    assert_eq!(v["made_by"], json!("sketch"), "{v}");
    assert!((plate_box(&s).1.x - 127.0).abs() < 1e-6);
    let long = s.doc.all_param_exprs().into_iter().find(|(n, ..)| n == "long").map(|(_, e, _)| e);
    assert_eq!(long.as_deref(), Some("5 in"));
}

fn body_box(s: &Session, name: &str) -> (P, P) {
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let m = solidcraft_kernel::measure(&s.model.state().body(name).unwrap_or_else(|| panic!("no body {name}")).body).unwrap();
    (P::of(m.bbox.min.into()), P::of(m.bbox.max.into()))
}

fn body_names(s: &Session) -> Vec<String> {
    s.model.state().bodies.iter().map(|b| b.name.clone()).collect()
}

#[test]
fn a_formula_places_the_cut_and_a_cut_off_the_body_is_refused() {
    let mut s = block();
    run(&mut s, "parameters.add", json!({"name": "width", "expression": "40 mm"}));
    run(&mut s, "solid.stretch", json!({"body": "Block", "direction": "+x", "at": "width / 2", "distance": "10 mm + 5 mm"}));
    assert!((size(&s).1.x - 55.0).abs() < 1e-6);
    let kept = s.doc.features.iter().find_map(|f| match &f.kind {
        solidcraft_doc::FeatureKind::Stretch { stretches, .. } => {
            stretches.first().map(|o| (o.at.as_str().to_string(), o.distance.as_str().to_string()))
        }
        _ => None,
    });
    assert_eq!(kept, Some(("width / 2".to_string(), "10 mm + 5 mm".to_string())));
    // The cut follows the parameter: 30 is clear inside the block too.
    run(&mut s, "parameters.change", json!({"name": "width", "expression": "60 mm"}));
    assert!((size(&s).1.x - 55.0).abs() < 1e-6);
    // A cut behind the side that stays, or past the far side, misses: refused, nothing changes.
    let before = s.doc.to_json();
    for at in [-5.0, 45.0, 0.0] {
        let err = s.execute("solid.stretch", &json!({"body": "Block", "direction": "+y", "at": at, "distance": 5})).unwrap_err().to_string();
        assert!(err.contains("does not cross the body"), "{at}: {err}");
        assert_eq!(s.doc.to_json(), before);
    }
}

#[test]
fn the_most_a_shrink_can_take_as_shown_is_a_shrink_that_builds() {
    // The block with a 10 mm boss on top over x 0…10. Shrinking toward -x from x = 20 (20 from
    // the right side, which stays) by 15 would take out the boss's side at x = 10.
    let mut s = block();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 20], "length": 10, "width": 30, "height": 10, "body_name": "Boss"}));
    run(&mut s, "solid.combine", json!({"target": "Block", "tools": ["Boss"], "operation": "join"}));
    let err = s.execute("solid.stretch", &json!({"body": "Block", "direction": "-x", "at": 20, "distance": -15})).unwrap_err().to_string();
    let most: f64 = err
        .split("The most it can shrink here is ")
        .nth(1)
        .and_then(|rest| rest.split(" mm").next())
        .and_then(|n| n.parse().ok())
        .unwrap_or_else(|| panic!("{err}"));
    assert!(most <= 10.0 && most > 9.99, "{most}");
    run(&mut s, "solid.stretch", json!({"body": "Block", "direction": "-x", "at": 20, "distance": -most}));
    let (min, max, _) = size(&s);
    assert!((max.x - 40.0).abs() < 1e-6 && (min.x - most).abs() < 1e-6, "{min:?} {max:?}");
}

#[test]
fn a_mirrored_and_a_patterned_copy_stretch_on_their_own() {
    let mut s = block();
    run(&mut s, "solid.mirror", json!({"bodies": ["Block"], "plane": "YZ"}));
    let mirrored = body_names(&s).into_iter().find(|n| n != "Block").unwrap();
    run(&mut s, "solid.stretch", json!({"body": mirrored, "direction": "-x", "distance": 10}));
    let (min, max) = body_box(&s, &mirrored);
    assert!((min.x + 50.0).abs() < 1e-6 && max.x.abs() < 1e-6, "{min:?} {max:?}");
    assert!((size(&s).1.x - 40.0).abs() < 1e-9, "the original stays as it was");
    let before = body_names(&s);
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Block"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 50}));
    let copy = body_names(&s).into_iter().find(|n| !before.contains(n)).unwrap();
    run(&mut s, "solid.stretch", json!({"body": copy, "direction": "+z", "distance": 5}));
    assert!((body_box(&s, &copy).1.z - 25.0).abs() < 1e-6);
    assert!((size(&s).1.z - 20.0).abs() < 1e-9);
}

#[test]
fn a_renamed_body_keeps_its_stretch() {
    let mut s = block();
    run(&mut s, "solid.stretch", json!({"body": "Block", "direction": "+x", "distance": 15}));
    run(&mut s, "body.rename", json!({"body": "Block", "name": "Slab"}));
    let (_, max) = body_box(&s, "Slab");
    assert!((max.x - 55.0).abs() < 1e-6, "{max:?}");
    let named = s.doc.features.iter().find_map(|f| match &f.kind {
        solidcraft_doc::FeatureKind::Stretch { body, .. } => Some(body.0.clone()),
        _ => None,
    });
    assert_eq!(named.as_deref(), Some("Slab"));
    // Reopened from the saved design, it still builds.
    let reopened = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
    assert!((body_box(&reopened, "Slab").1.x - 55.0).abs() < 1e-6);
}

#[test]
fn a_redefined_step_undoes_to_the_step_as_it_was() {
    let mut s = block();
    run(&mut s, "solid.stretch", json!({"body": "Block", "direction": "+x", "distance": 15}));
    let id = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Stretch { .. })).map(|f| f.id).unwrap();
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": id, "command": "solid.stretch", "params": {"body": "Block", "direction": "-y", "at": 10, "distance": 7}}),
    );
    let (min, _, _) = size(&s);
    assert!((min.y + 7.0).abs() < 1e-6, "{min:?}");
    run(&mut s, "edit.undo", json!({}));
    let (min, max, _) = size(&s);
    assert!(min.y.abs() < 1e-9 && (max.x - 55.0).abs() < 1e-6, "{min:?} {max:?}");
    run(&mut s, "edit.redo", json!({}));
    assert!((size(&s).0.y + 7.0).abs() < 1e-6);
}

#[test]
fn deleting_what_made_the_body_takes_the_stretch_with_it_or_refuses_without_a_crash() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block", "name": "Base"}));
    run(&mut s, "solid.stretch", json!({"body": "Block", "direction": "+x", "distance": 15}));
    let before = s.doc.to_json();
    match s.execute("timeline.delete", &json!({"features": ["Base"]})) {
        // Refused: the design is as it was.
        Err(_) => assert_eq!(s.doc.to_json(), before),
        // Done: no body is left, and undo brings both steps back.
        Ok(_) => {
            assert!(s.model.state().body("Block").is_none());
            run(&mut s, "edit.undo", json!({}));
            assert!((size(&s).1.x - 55.0).abs() < 1e-6);
        }
    }
}

/// A triangle with legs of 40 along x and y, drawn 10 up: its long side slopes across x and y.
fn triangle() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Triangle"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0], [0, 40], [0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Triangle", "distance": 10, "body_name": "Block"}));
    s
}

#[test]
fn fill_straight_stretches_a_triangle_across_its_sloped_side_and_saves_the_choice() {
    let mut s = triangle();
    let before = s.doc.to_json();
    let err = s.execute("solid.stretch", &json!({"body": "Block", "direction": "-y", "at": 20, "distance": 10})).unwrap_err().to_string();
    assert!(err.contains("a sloped face"), "{err}");
    assert_eq!(s.doc.to_json(), before);
    // Cut 20 in from the top corner (y = 20), the far part moves 10 toward -y, and the section
    // there (20 wide, 10 high) fills the gap: 0.5 × 40 × 40 × 10 + 20 × 10 × 10.
    run(&mut s, "solid.stretch", json!({"body": "Block", "direction": "-y", "at": 20, "distance": 10, "fill_straight": true}));
    let (min, max, volume) = size(&s);
    assert!(min.dist([0.0, -10.0, 0.0]) < 1e-6 && max.dist([40.0, 40.0, 10.0]) < 1e-6, "{min:?} {max:?}");
    assert!((volume - (8000.0 + 2000.0)).abs() < 1e-6, "{volume}");
    let saved = s.doc.to_json();
    assert!(saved.contains("\"fill_straight\": true") || saved.contains("\"fill_straight\":true"), "the choice is saved");
    let reopened = Session::new(Document::from_json(&saved).unwrap());
    assert!((size(&reopened).2 - 10000.0).abs() < 1e-6);
}

#[test]
fn fill_straight_shrinks_across_a_sloped_side_leaving_a_step() {
    let mut s = triangle();
    // Along +y from the bottom, the slice from y = 10 to 20 holds ∫₁₀²⁰ (40 − y) dy × 10.
    run(&mut s, "solid.stretch", json!({"body": "Block", "direction": "+y", "at": 10, "distance": -10, "fill_straight": true}));
    let (_, max, volume) = size(&s);
    assert!((max.y - 30.0).abs() < 1e-6, "{max:?}");
    assert!((volume - (8000.0 - 2500.0)).abs() < 1e-6, "{volume}");
}
