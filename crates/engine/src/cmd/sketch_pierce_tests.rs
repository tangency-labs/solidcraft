use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// The other sketch: a line on the XZ plane that crosses the XY plane at x = 5.
fn other_sketch(s: &mut Session) -> u64 {
    let id = run(s, "sketch.create", json!({"plane": "XZ"}))["sketch"].as_u64().unwrap();
    run(s, "sketch.line", json!({"points": [[5, -5], [5, 5]], "ids": ["l1"]}));
    run(s, "sketch.finish", json!({}));
    id
}

/// The point of the sketch being edited, by id.
fn point(si: &Value, id: &str) -> Value {
    si["points"].as_array().unwrap().iter().find(|p| p["id"] == id).unwrap().clone()
}

/// A Pierce constraint holds a point of this sketch where a curve of another sketch crosses
/// this sketch's plane (#3599): the point of the XY sketch sits on the XZ sketch's line.
#[test]
fn a_pierce_constraint_holds_a_point_where_another_sketches_curve_crosses_this_plane() {
    let mut s = Session::default();
    let other = other_sketch(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.point", json!({"point": [20, 20], "id": "p1"}));

    let r = run(&mut s, "sketch.constraint.pierce", json!({"point": "p1", "curve": {"sketch": other, "curve": "l1"}}));
    assert!(r["constraint"].is_string(), "{r}");

    // The point of this sketch now sits where the other sketch's line crosses this plane.
    let si = run(&mut s, "sketch.inspect", json!({}));
    let p = point(&si, "p1");
    assert!((p["at"][0].as_f64().unwrap() - 5.0).abs() < 1e-9, "{p}");
    assert!(p["at"][1].as_f64().unwrap().abs() < 1e-9, "{p}");
    assert!((p["world"][2].as_f64().unwrap()).abs() < 1e-9, "{p}");

    // The constraint is a Pierce one, named as such.
    let c = si["constraints"].as_array().unwrap().iter().find(|c| c["name"] == "Pierce").unwrap().clone();
    assert_eq!(c["type"], "pierce", "{c}");
    assert_eq!(c["sketch"], other, "{c}");
    assert_eq!(c["curve"], "l1", "{c}");

    // The point is held there, not free to be dragged off the curve.
    assert_eq!(p["fixed"], true, "{p}");
}

/// The point follows the other sketch: the curve moves, the pierced point moves with it.
#[test]
fn a_pierced_point_follows_the_curve_of_the_other_sketch() {
    let mut s = Session::default();
    let other = other_sketch(&mut s);
    let pierced = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.point", json!({"point": [20, 20], "id": "p1"}));
    run(&mut s, "sketch.constraint.pierce", json!({"point": "p1", "curve": {"sketch": other, "curve": "l1"}}));
    run(&mut s, "sketch.finish", json!({}));

    // The other sketch's line moves across this plane: the pierced point follows it.
    // The pierce names `l1`, so `l1` itself moves 2 mm along x (5 + 2 = 7). A second line drawn
    // at x = 7 would not move the pierced curve.
    run(&mut s, "sketch.edit", json!({"sketch": other}));
    run(&mut s, "sketch.move", json!({"entities": ["l1"], "translate": [2, 0]}));
    run(&mut s, "sketch.finish", json!({}));

    let si = run(&mut s, "sketch.inspect", json!({"sketch": pierced}));
    let p = point(&si, "p1");
    assert!((p["at"][0].as_f64().unwrap() - 7.0).abs() < 1e-9, "{p}");
}

/// A Pierce constraint needs a curve of another sketch: anything else is refused.
#[test]
fn a_pierce_constraint_needs_a_curve_of_another_sketch() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.point", json!({"point": [20, 20], "id": "p1"}));
    let e = s.execute("sketch.constraint.pierce", &json!({"point": "p1", "curve": {"sketch": "p1"}})).unwrap_err().to_string();
    assert!(e.contains("curve"), "{e}");
}

/// The pierced curve in a moved component is read where the component puts it, not in the
/// component's own coordinates: the line at the component's local x = 5, its component moved 50 mm along X, crosses the root's XY plane at
/// x = 55 (it was held at 5), while editing and after the sketch is rebuilt.
#[test]
fn a_pierced_curve_in_a_moved_component_is_read_where_the_component_puts_it() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "activate": true}));
    let other = other_sketch(&mut s);
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.ground", json!({"occurrence": "Part:1", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "space": "local", "to_matrix": [1, 0, 0, 50, 0, 1, 0, 0, 0, 0, 1, 0]}));
    let pierced = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.point", json!({"point": [20, 20], "id": "p1"}));
    run(&mut s, "sketch.constraint.pierce", json!({"point": "p1", "curve": {"sketch": other, "curve": "l1"}}));
    let p = point(&run(&mut s, "sketch.inspect", json!({})), "p1");
    assert!((p["at"][0].as_f64().unwrap() - 55.0).abs() < 1e-9, "while editing: {p}");
    assert!(p["at"][1].as_f64().unwrap().abs() < 1e-9, "{p}");
    run(&mut s, "sketch.finish", json!({}));
    let p = point(&run(&mut s, "sketch.inspect", json!({"sketch": pierced})), "p1");
    assert!((p["at"][0].as_f64().unwrap() - 55.0).abs() < 1e-9, "after the rebuild: {p}");
}
