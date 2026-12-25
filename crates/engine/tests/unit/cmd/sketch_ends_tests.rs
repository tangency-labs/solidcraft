//! `sketch.loose_ends` and `sketch.loose_ends.tie`: ends that touch nothing or only touch by
//! position, and tying them so the profile stays closed when the sketch changes.

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// A square of four separate lines: closed by position only.
fn loose_square(s: &mut Session) -> Vec<String> {
    run(s, "sketch.create", json!({"plane": "XY"}));
    let c = [[0, 0], [10, 0], [10, 10], [0, 10]];
    (0..4)
        .map(|i| {
            let r = run(s, "sketch.line", json!({"points": [c[i], c[(i + 1) % 4]], "infer": false, "connect": false}));
            r["curves"][0].as_str().unwrap().to_string()
        })
        .collect()
}

#[test]
fn a_square_closed_by_position_has_four_untied_corners() {
    let mut s = crate::session();
    loose_square(&mut s);
    assert_eq!(run(&mut s, "sketch.solve", json!({}))["profiles"], 1);
    let r = run(&mut s, "sketch.loose_ends", json!({}));
    assert_eq!(r["open"].as_array().unwrap().len(), 0, "{r}");
    let untied = r["untied"].as_array().unwrap();
    assert_eq!(untied.len(), 4, "{r}");
    assert!(untied.iter().all(|u| u["touches"]["point"].is_string() && u["at"].is_array()), "{r}");
}

#[test]
fn tying_keeps_the_profile_closed_when_a_side_moves() {
    let mut s = crate::session();
    let lines = loose_square(&mut s);
    let r = run(&mut s, "sketch.loose_ends.tie", json!({}));
    assert_eq!(r["constraints"].as_array().unwrap().len(), 4, "{r}");
    assert_eq!(r["untied"].as_array().unwrap().len(), 0, "{r}");
    assert!(run(&mut s, "sketch.loose_ends", json!({}))["untied"].as_array().unwrap().is_empty());
    // Lengthen the bottom side: the corners follow it and the square stays one profile.
    run(&mut s, "sketch.dimension", json!({"entities": [lines[0]], "type": "length", "value": 14}));
    assert_eq!(run(&mut s, "sketch.solve", json!({}))["profiles"], 1);
    // Tying is one undo step.
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(run(&mut s, "sketch.loose_ends", json!({}))["untied"].as_array().unwrap().len(), 4);
}

#[test]
fn tie_takes_only_the_points_asked_for() {
    let mut s = crate::session();
    loose_square(&mut s);
    let r = run(&mut s, "sketch.loose_ends", json!({}));
    let first = r["untied"][0]["point"].clone();
    let t = run(&mut s, "sketch.loose_ends.tie", json!({"points": [first]}));
    assert_eq!(t["constraints"].as_array().unwrap().len(), 1, "{t}");
    assert_eq!(t["untied"].as_array().unwrap().len(), 3, "{t}");
}

#[test]
fn a_gap_shows_two_open_ends() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0], [10, 10], [0, 9.9]], "infer": false}));
    let r = run(&mut s, "sketch.loose_ends", json!({}));
    assert_eq!(r["open"].as_array().unwrap().len(), 2, "{r}");
    assert!(r["untied"].as_array().unwrap().is_empty(), "{r}");
}

/// Extruding a sketch left open by a hair (one end 0.0001 mm off, as rounded script coordinates
/// leave it) is refused naming where: the two open ends and how to join them, not only that there
/// is no closed profile.
#[test]
fn an_extrude_refused_for_a_gap_says_where_the_gap_is() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0], [10, 12], [0, 0.0001]], "infer": false}));
    run(&mut s, "sketch.finish", json!({}));
    let e = s.execute("solid.extrude", &json!({"sketch": "Outline", "distance": 1})).unwrap_err().to_string();
    // (the sketch's report lists open ends in the order of their curves)
    assert!(e.contains("Outline has no closed profiles: 2 ends of its curves touch no other curve, at (0, 0) and (0, 0.0001) in the sketch"), "{e}");
    assert!(e.contains("sketch.constraint.coincident"), "{e}");
}

/// The refusal names the first four open ends and counts the rest: a square open at a corner
/// beside two stray lines has six.
#[test]
fn the_refusal_names_four_open_ends_and_counts_the_rest() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0], [20, 20], [0, 20], [0, 1]], "infer": false}));
    run(&mut s, "sketch.line", json!({"points": [[40, 40], [40.2, 40]], "infer": false}));
    run(&mut s, "sketch.line", json!({"points": [[50, 40], [50.2, 40]], "infer": false}));
    run(&mut s, "sketch.finish", json!({}));
    let e = s.execute("solid.extrude", &json!({"sketch": "Outline", "distance": 1})).unwrap_err().to_string();
    assert!(e.contains("6 ends of its curves touch no other curve, at (0, 0), (0, 1), (40, 40), (40.2, 40) and 2 more in the sketch"), "{e}");
}

/// A T (a line ending against another one's middle) has three open ends and no profile: the
/// refusal names all three (the end on the other line's middle touches it, so it is not open).
#[test]
fn a_t_is_refused_naming_its_open_ends() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "T"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]], "infer": false}));
    run(&mut s, "sketch.line", json!({"points": [[10, 0], [10, 8]], "infer": false}));
    run(&mut s, "sketch.finish", json!({}));
    let e = s.execute("solid.extrude", &json!({"sketch": "T", "distance": 1})).unwrap_err().to_string();
    assert!(e.contains("T has no closed profiles: "), "{e}");
    assert!(e.contains("3 ends of its curves touch no other curve, at (0, 0), (20, 0) and (10, 8) in the sketch"), "{e}");
}

#[test]
fn hostile_tie_params_are_errors() {
    let mut s = crate::session();
    loose_square(&mut s);
    for p in [json!({"points": 3}), json!({"points": ["nope"]}), json!({"points": [null, 1e308]}), json!({"sketch": "missing"})] {
        assert!(s.execute("sketch.loose_ends.tie", &p).is_err(), "{p}");
    }
    assert!(s.execute("sketch.loose_ends", &json!({"sketch": "missing"})).is_err());
    // Nothing changed.
    assert_eq!(run(&mut s, "sketch.loose_ends", json!({}))["untied"].as_array().unwrap().len(), 4);
}

#[test]
fn outside_a_sketch_they_are_refused() {
    let mut s = crate::session();
    assert!(s.execute("sketch.loose_ends", &json!({})).is_err());
    assert!(s.execute("sketch.loose_ends.tie", &json!({})).is_err());
}

/// A surface can be built from open curves, but only where they are picked. A surface command
/// given a sketch of open curves alone is refused with the open ends and the way out: list the
/// curves. The way out is then taken, and builds. A solid extrude, which cannot use open curves,
/// does not offer them.
#[test]
fn a_surface_refused_for_having_no_profile_says_its_open_curves_can_be_listed() {
    let hint = "; to build the surface from the sketch's open curves, list their ids in `curves`";
    let mut s = crate::session();
    for (name, plane, y) in [("A", "XY", 0), ("B", "XZ", 30)] {
        run(&mut s, "sketch.create", json!({"plane": plane, "name": name}));
        run(&mut s, "sketch.line", json!({"points": [[0, y], [20, y]], "infer": false}));
        run(&mut s, "sketch.finish", json!({}));
    }
    let e = s.execute("surface.loft", &json!({"sections": [{"sketch": "A"}, {"sketch": "B"}]})).unwrap_err().to_string();
    assert!(e.contains("A has no closed profiles: 2 ends of its curves touch no other curve"), "{e}");
    assert!(e.contains(hint), "{e}");
    let e = s.execute("surface.extrude", &json!({"sketch": "A", "distance": 5})).unwrap_err().to_string();
    assert!(e.contains(hint), "{e}");
    let e = s.execute("solid.extrude", &json!({"sketch": "A", "distance": 5})).unwrap_err().to_string();
    assert!(e.contains("A has no closed profiles") && !e.contains(hint), "{e}");
    run(&mut s, "surface.loft", json!({"sections": [{"sketch": "A", "curves": ["l1"]}, {"sketch": "B", "curves": ["l1"]}]}));
    run(&mut s, "surface.extrude", json!({"sketch": "A", "curves": ["l1"], "distance": 5}));
}
