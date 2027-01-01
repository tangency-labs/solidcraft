//! A point given outside its body, within the reach of an edge, is stored on that edge. The reply
//! read the stored point, so a pick 16 mm off its edge was answered as if it had been on it: a
//! chamfer made from coordinates of the wrong frame took the neighbouring edge without a word.
use serde_json::{Value, json};
use solidcraft_engine::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// A 400 x 40 x 10 bar in its own component, `lifted` mm up: a pick reaches 20 mm from an edge.
fn bar(lifted: f64) -> Session {
    let mut s = crate::session();
    let part = run(&mut s, "component.create", json!({"name": "Bar", "parent": "root", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 400, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Bar"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": part["occurrence"], "translate": [0, 0, lifted]}));
    s
}

#[test]
fn a_pick_outside_its_body_is_answered_with_its_distance_and_a_warning() {
    for (command, size) in [("solid.chamfer", "distance"), ("solid.fillet", "radius")] {
        for lifted in [0.0, 100.0] {
            let mut s = bar(lifted);
            // 16 mm beside the top front edge, outside the bar.
            let pick = [200.0, -16.0, 10.0 + lifted];
            let mut p = json!({"edges": [pick]});
            p[size] = json!(2);
            let reply = run(&mut s, command, p);
            let warning = reply["warning"].as_str().unwrap_or_default();
            let told = format!("[200, -16, {}] is 16 mm from the edge it took", 10.0 + lifted);
            assert!(warning.contains(&told), "{command} {lifted}: {reply}");
            assert_eq!(reply["picks"][0]["pick"], json!(pick), "{command} {lifted}: {reply}");
            let distance = reply["picks"][0]["distance"].as_f64().unwrap_or_default();
            assert!((distance - 16.0).abs() < 1e-6, "{command} {lifted}: {reply}");
        }
    }
}

/// Several picks in a component turned 30 degrees about Z: each keeps its own point and distance,
/// and only the one off its edge is warned of. The bar's top edges at y 40 and y 0, given 0 and
/// 16 mm off.
#[test]
fn a_pick_outside_a_turned_body_is_told_beside_one_on_its_edge() {
    let mut s = bar(0.0);
    run(&mut s, "occurrence.move", json!({"occurrence": "Bar:1", "axis": [0, 0, 1], "angle": "30 deg"}));
    let (cos, sin) = (3.0_f64.sqrt() / 2.0, 0.5);
    let world = |x: f64, y: f64| [x * cos - y * sin, x * sin + y * cos, 10.0];
    let (on, off) = (world(300.0, 40.0), world(100.0, -16.0));
    let reply = run(&mut s, "solid.chamfer", json!({"edges": [on, off], "distance": 2}));
    let distance = |i: usize| reply["picks"][i]["distance"].as_f64().unwrap_or(f64::NAN);
    assert!(distance(0) < 1e-6 && (distance(1) - 16.0).abs() < 1e-6, "{reply}");
    assert_eq!(reply["picks"][1]["pick"], json!(off), "{reply}");
    let warning = reply["warning"].as_str().unwrap_or_default();
    assert!(warning.contains("[94.603, 36.144, 10] is 16 mm from the edge it took"), "{reply}");
    assert_eq!(warning.matches("from the edge it took").count(), 1, "{reply}");
}

/// A point on its edge, or off it by less than the warning's limit outside the body, says nothing.
#[test]
fn a_pick_on_its_edge_or_a_hair_off_it_has_no_warning() {
    for off in [0.0, 0.01] {
        let mut s = bar(0.0);
        let reply = run(&mut s, "solid.chamfer", json!({"edges": [[200.0, -off, 10.0]], "distance": 2}));
        assert!(reply["warning"].is_null(), "{off}: {reply}");
    }
}
