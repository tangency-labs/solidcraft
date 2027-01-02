//! Surface Extend says when the extended sheet no longer meets a sheet it was touching (#37159).

use super::*;

/// The issue's two sheets: `Base`, an arch over x −50 … 50 whose top is at z = 0 and whose ends are
/// at z = −8 (the sketch's y runs down), of radius (50² + 8²) / 16 = 160.25, over y −50 … 50, and
/// `Fin`, upright on y = 0 over x −40 … 0, z −15 … 40. `trimmed`: `Fin` cut to `Base`.
fn on_a_curved_base(trimmed: bool) -> Session {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": -50, "name": "B"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [-50, 8], "through": [0, 0], "end": [50, 8]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "B", "curves": ["a1"], "distance": 100, "body_name": "Base"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": -15, "name": "F"}));
    run(&mut s, "sketch.line", json!({"points": [[-40, 0], [0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "F", "curves": ["l1"], "distance": 55, "body_name": "Fin"}));
    if trimmed {
        run(&mut s, "surface.trim", json!({"body": "Fin", "tool": {"body": "Base"}, "keep": [-20, 0, 20]}));
    }
    s
}

fn warning(reply: &Value) -> String {
    reply["warning"].as_str().unwrap_or_default().to_string()
}

/// Trimmed to the base and then extended by 30, the fin's foot runs on level: its new corner
/// (30, 0, 0) is √(160.25² + 30²) − 160.25 = 2.784 from the base. The note names the base, the
/// place and the distance; the extension is built as before, and a saved design says it again.
#[test]
fn a_fin_that_runs_off_its_curved_base_says_so() {
    let mut s = on_a_curved_base(true);
    let said = warning(&run(&mut s, "surface.extend", json!({"body": "Fin", "edges": [[0, 0, 20]], "distance": 30})));
    assert!(said.contains("`Fin` no longer meets `Base`") && said.contains("2.784 mm") && said.contains("[30, 0, 0]"), "{said}");
    let cold = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let id = cold.doc.features.last().unwrap().id;
    assert_eq!(cold.model.result(id).unwrap().warning.as_deref(), Some(said.as_str()));
}

/// A fin that runs through the base (extended before it is trimmed to it) has no side on it, and
/// nothing is said; nor where the trimmed fin's top is extended, whose sides end there on nothing.
#[test]
fn a_fin_that_still_meets_its_base_says_nothing() {
    let mut s = on_a_curved_base(false);
    let r = run(&mut s, "surface.extend", json!({"body": "Fin", "edges": [[0, 0, 20]], "distance": 30}));
    assert_eq!(warning(&r), "");
    let mut s = on_a_curved_base(true);
    let r = run(&mut s, "surface.extend", json!({"body": "Fin", "edges": [[-20, 0, 40]], "distance": 10}));
    assert_eq!(warning(&r), "");
}

/// On a flat floor 40 long, a wall over its first 20 extended by 10 stays on it, and extended by 30
/// runs past the floor's end: neither has left it.
#[test]
fn a_wall_on_a_flat_floor_says_nothing_past_the_floor_s_end() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "P", "body_name": "Floor"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "W"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 10], [20, 10]], "ids": ["w"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "W", "curves": ["w"], "distance": 10, "body_name": "Wall"}));
    for distance in [10, 30] {
        let r = run(&mut s, "surface.extend", json!({"body": "Wall", "edges": [[20, 10, 5]], "distance": distance}));
        assert_eq!(warning(&r), "", "{distance}");
        run(&mut s, "edit.undo", json!({}));
    }
}
