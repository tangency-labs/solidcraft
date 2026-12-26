//! A spline face offset more than once (tangency-labs/solidcraft#40841). Moved out it reaches past its
//! walls and is cut there; moved back in it needed what was cut, and was carried on straight: a ring
//! moved out 2 and back in 2 came to walls 20.0668 high instead of 20, with no message.

use super::*;
use solidcraft_derive::json;

/// The issue's part: radii 11 and 30, the walls 20 high, the top a spline through four points.
fn ring() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Q"}));
    run(&mut s, "sketch.line", json!({"points": [[11, 20], [11, 0], [30, 0], [30, 20]]}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[30, 20], [24, 25], [17, 25], [11, 20]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "Q", "axis": "Z", "angle": "360 deg", "body_name": "Ring"}));
    s
}

fn faces(s: &mut Session, body: &str) -> Vec<Value> {
    let faces = run(s, "model.faces", json!({"body": body}));
    faces.as_array().or_else(|| faces["faces"].as_array()).unwrap().clone()
}

/// The one face of the ring that is neither flat nor a cylinder, by its name.
fn top(s: &mut Session, body: &str) -> Value {
    let tops: Vec<Value> = faces(s, body).into_iter().filter(|f| !matches!(f["surface_type"].as_str(), Some("plane" | "cylinder"))).collect();
    assert_eq!(tops.len(), 1, "{tops:?}");
    tops[0]["name"].clone()
}

/// The heights of the two walls, the inner first, from the areas of their cylinders.
fn walls(s: &mut Session, body: &str) -> Vec<f64> {
    let mut walls: Vec<(f64, f64)> = faces(s, body)
        .iter()
        .filter_map(|f| Some((f["cylinder"]["radius"].as_f64()?, f["area"].as_f64()?)))
        .map(|(radius, area)| (radius, area / (2.0 * PI * radius)))
        .collect();
    walls.sort_by(|a, b| a.0.total_cmp(&b.0));
    walls.into_iter().map(|(_, height)| height).collect()
}

fn offset(s: &mut Session, body: &str, d: f64) {
    let face = top(s, body);
    run(s, "solid.offset_face", json!({"body": body, "faces": [face], "distance": d}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{d}: {:?}", s.model.results);
}

/// Out and back in, by two steps or more: the ring as drawn, its top the drawn surface itself again.
#[test]
fn a_spline_top_moved_out_and_back_is_the_top_as_drawn() {
    let mut drawn = ring();
    let want = volume(&mut drawn);
    for steps in [vec![2.0, -2.0], vec![1.0, -1.0], vec![2.0, 1.0, -3.0], vec![3.0, -1.0, -2.0], vec![2.0, -2.0, 1.0, -1.0]] {
        let mut s = ring();
        for &d in &steps {
            offset(&mut s, "Ring", d);
        }
        for height in walls(&mut s, "Ring") {
            assert!((height - 20.0).abs() < 1e-7, "{steps:?}: {height}");
        }
        assert!(rel(volume(&mut s), want) < 1e-9, "{steps:?}: {} not {want}", volume(&mut s));
    }
}

/// Two spline faces moved together, the bottom's parameters longer than the top's in the first ring
/// and shorter in the second: each comes back to its own surface, whole, and not to as much of it
/// as the other's parameters cover.
#[test]
fn two_spline_faces_moved_together_come_back_each_to_its_own() {
    for (r0, r1) in [(8.0, 34.0), (14.0, 27.0)] {
        let third = (r1 - r0) / 3.0;
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Q"}));
        run(&mut s, "sketch.line", json!({"points": [[11, 20], [r0, 0]]}));
        run(&mut s, "sketch.spline.fit_point", json!({"points": [[r0, 0], [r0 + third, -4], [r0 + 2.0 * third, -4], [r1, 0]]}));
        run(&mut s, "sketch.line", json!({"points": [[r1, 0], [30, 20]]}));
        run(&mut s, "sketch.spline.fit_point", json!({"points": [[30, 20], [24, 25], [17, 25], [11, 20]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.revolve", json!({"sketch": "Q", "axis": "Z", "angle": "360 deg", "body_name": "Ring"}));
        let want = volume(&mut s);
        for d in [2.0, -2.0] {
            let both: Vec<Value> = faces(&mut s, "Ring")
                .iter()
                .filter(|f| !matches!(f["surface_type"].as_str(), Some("plane" | "cylinder" | "cone")))
                .map(|f| f["name"].clone())
                .collect();
            assert_eq!(both.len(), 2, "{both:?}");
            run(&mut s, "solid.offset_face", json!({"body": "Ring", "faces": both, "distance": d}));
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{d}: {:?}", s.model.results);
        }
        assert!(rel(volume(&mut s), want) < 1e-9, "{r0} to {r1}: {} not {want}", volume(&mut s));
    }
}

/// A run of offsets is one offset by their sum, one fit away from the drawn surface and not one
/// more each time; also in past where it was drawn, and in first.
#[test]
fn a_run_of_offsets_is_one_offset() {
    for (steps, once) in [
        (vec![0.5, 0.5, 0.5, 0.5], 2.0),
        (vec![2.0, -1.0], 1.0),
        (vec![2.0, -1.5, 0.5], 1.0),
        (vec![1.0, -3.0], -2.0),
        (vec![-1.0, -1.0], -2.0),
        (vec![-1.0, 2.0], 1.0),
    ] {
        let mut whole = ring();
        offset(&mut whole, "Ring", once);
        let (want, high) = (volume(&mut whole), walls(&mut whole, "Ring"));
        let mut s = ring();
        for &d in &steps {
            offset(&mut s, "Ring", d);
        }
        for (height, want) in walls(&mut s, "Ring").into_iter().zip(high) {
            assert!((height - want).abs() < 1e-5, "{steps:?}: {height} not {want}");
        }
        assert!(rel(volume(&mut s), want) < 2e-7, "{steps:?}: {} not {want}", volume(&mut s));
    }
}

/// The body changed between the two offsets: moved and turned, scaled, cut through its top and
/// across a wall, and joined with a block. The drawn surface goes with the face, and the ring comes
/// back to what the same step makes of the drawn one; 0.72.0 was 9.33 mm³ off in each.
#[test]
fn a_top_changed_between_its_offsets_comes_back_to_its_own_place() {
    let steps = [
        (1.0, "solid.move", json!({"bodies": ["Ring"], "translate": [30, -12, 7], "axis": [1, 2, 2], "angle": "35 deg", "origin": [0, 0, 0]})),
        (2.0, "solid.scale", json!({"bodies": ["Ring"], "factor": 2, "origin": [0, 0, 0]})),
        (1.0, "solid.cylinder", json!({"base": [20, 0, -40], "axis": "Z", "radius": 3, "height": 60, "operation": "cut"})),
        (1.0, "solid.box", json!({"corner": [25, -4, -40], "length": 20, "width": 8, "height": 60, "operation": "cut"})),
        (1.0, "solid.box", json!({"corner": [25, -4, -10], "length": 20, "width": 8, "height": 10, "operation": "join"})),
    ];
    for (scale, command, step) in steps {
        let mut drawn = ring();
        run(&mut drawn, command, step.clone());
        let want = volume(&mut drawn);
        let mut s = ring();
        offset(&mut s, "Ring", 2.0);
        run(&mut s, command, step.clone());
        offset(&mut s, "Ring", -2.0 * scale);
        assert!(rel(volume(&mut s), want) < 1e-7, "{command} {step}: {} not {want}", volume(&mut s));
    }
}

/// An end moved between the two offsets, so that the walls end elsewhere: the top still comes back.
#[test]
fn a_top_comes_back_after_the_other_end_moved() {
    let mut drawn = ring();
    let end = json!([20, 0, 0]);
    run(&mut drawn, "solid.offset_face", json!({"body": "Ring", "faces": [end], "distance": 3}));
    let want = volume(&mut drawn);
    let mut s = ring();
    offset(&mut s, "Ring", 2.0);
    run(&mut s, "solid.offset_face", json!({"body": "Ring", "faces": [end], "distance": 3}));
    offset(&mut s, "Ring", -2.0);
    assert!(rel(volume(&mut s), want) < 1e-9, "{} not {want}", volume(&mut s));
}

/// The same top on an extruded block, whose second offset 0.72.0 refuses both ways: right or refused.
#[test]
fn an_extruded_spline_top_comes_back_or_is_refused() {
    let block = || {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Q"}));
        run(&mut s, "sketch.line", json!({"points": [[-10, 20], [-10, 0], [10, 0], [10, 20]]}));
        run(&mut s, "sketch.spline.fit_point", json!({"points": [[10, 20], [4, 25], [-4, 24], [-10, 20]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Q", "distance": 10, "body_name": "Block"}));
        s
    };
    let want = volume(&mut block());
    let mut s = block();
    offset(&mut s, "Block", 2.0);
    let face = top(&mut s, "Block");
    if s.execute("solid.offset_face", &json!({"body": "Block", "faces": [face], "distance": -2})).is_ok() {
        assert!(rel(volume(&mut s), want) < 1e-9, "{} not {want}", volume(&mut s));
    }
}

/// `offset-spline-top-twice-0.72.0.sc`, saved by SolidCraft 0.72.0 (`solidcraft-cli run --save`): the
/// ring moved out 2 and back in 2, its walls 20.0668 high. It opens as saved, the rebuild says it
/// came out differently, and Undo shows the ring as drawn.
#[test]
fn a_ring_0_72_0_did_not_bring_back_comes_back_when_rebuilt() {
    let want = volume(&mut ring());
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-spline-top-twice-0.72.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = volume(&mut s);
    assert!((saved - 58_332.734).abs() < 1e-3, "shown as 0.72.0 saved it: {saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Ring came out differently") && said.contains("Undo"), "{said}");
    run(&mut s, "edit.undo", json!({}));
    assert!(rel(volume(&mut s), want) < 1e-9, "the rebuild: {} not {want}", volume(&mut s));
    for height in walls(&mut s, "Ring") {
        assert!((height - 20.0).abs() < 1e-7, "{height}");
    }
}
