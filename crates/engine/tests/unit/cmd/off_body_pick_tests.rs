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

/// A point on its edge, or off it by less than the warning's limit outside the body, says nothing.
#[test]
fn a_pick_on_its_edge_or_a_hair_off_it_has_no_warning() {
    for off in [0.0, 0.01] {
        let mut s = bar(0.0);
        let reply = run(&mut s, "solid.chamfer", json!({"edges": [[200.0, -off, 10.0]], "distance": 2}));
        assert!(reply["warning"].is_null(), "{off}: {reply}");
    }
}
