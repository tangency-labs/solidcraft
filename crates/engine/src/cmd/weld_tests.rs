use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn status(s: &mut Session) -> String {
    let r = run(s, "weld.status", json!({}));
    r["welds"][0]["status"].as_str().unwrap_or_default().to_string()
}

/// #34924: a fillet weld on a T joint, its picks given by point and index. `weld.create` saves
/// them named, so the weld follows the plate's top when the plate gets thicker, and is built
/// again at the new thickness.
#[test]
fn a_new_weld_follows_its_faces_when_the_plate_gets_thicker() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "t", "expression": "12 mm"}));
    run(&mut s, "solid.box", json!({"length": 200, "width": 120, "height": "t", "corner": [0, 0, 0], "operation": "new", "body_name": "Base"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 120, "height": 80, "corner": [95, 0, "t"], "operation": "new", "body_name": "Web"}));
    let picks = json!({"line": [{"face": [40, 30, 12], "body": "Base", "index": 0}, {"face": [95, 30, 50], "body": "Web", "index": 2}]});
    run(&mut s, "weld.create", json!({"weld_type": "fillet", "size": {"a": 4}, "picks": picks}));
    let saved = &s.doc.welds[0].settings.picks["line"];
    assert!(saved.iter().all(|pick| pick.name.is_some()), "the picks are saved named");
    assert_eq!(status(&mut s), "built");
    for t in ["12.5 mm", "16 mm"] {
        run(&mut s, "parameters.change", json!({"name": "t", "expression": t}));
        assert_eq!(status(&mut s), "built", "t = {t}");
    }
}

/// #46460: a size given as a parameter in `weld.edit` is kept as the parameter, as `weld.create`
/// keeps it, so the weld follows a later change; a bare number given there stops it following,
/// though the parameter came to that number.
#[test]
fn a_parameter_given_as_a_size_in_an_edit_is_followed() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "Throat", "expression": "3 mm"}));
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 8, "body_name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 60, "width": 8, "height": 40, "corner": [0, 16, 8], "body_name": "Web"}));
    let picks = json!({"line": [{"body": "Plate", "index": 0, "face": [30, 8, 8]}, {"body": "Web", "index": 3, "face": [30, 16, 20]}]});
    run(&mut s, "weld.create", json!({"weld_type": "fillet", "size": {"a": "4 mm"}, "picks": picks}));
    let id = s.doc.welds[0].id;
    let throat = |s: &Session| s.doc.welds[0].settings.size.get("a").copied();
    run(&mut s, "weld.edit", json!({"ids": [id], "set": {"size": {"a": "Throat"}}}));
    assert_eq!(throat(&s), Some(3.0));
    run(&mut s, "parameters.change", json!({"name": "Throat", "expression": "5 mm"}));
    assert_eq!(throat(&s), Some(5.0), "the edited weld follows Throat");
    run(&mut s, "weld.edit", json!({"ids": [id], "set": {"size": {"a": "5 mm"}}}));
    run(&mut s, "parameters.change", json!({"name": "Throat", "expression": "6 mm"}));
    assert_eq!(throat(&s), Some(5.0), "a number typed over the parameter stays");
}

/// #46460: in a design in inches, an edit to a number that the parameter comes to takes the
/// expression out together with the unit it was kept in, and the edit is taken.
#[test]
fn a_number_typed_over_a_parameter_in_an_inch_design_is_taken() {
    let mut s = Session::default();
    // (the parts in mm, then the design in inches)
    let weld = crate::tests::tee_weld(&mut s, 0, json!({"size": {"a": "Throat"}}));
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "parameters.add", json!({"name": "Throat", "expression": "3 mm"}));
    run(&mut s, "weld.create", weld);
    let id = s.doc.welds[0].id;
    assert_eq!(s.doc.welds[0].settings.expression_units, [("size.a".to_owned(), "in".to_owned())].into());
    run(&mut s, "weld.edit", json!({"ids": [id], "set": {"size": {"a": "3 mm"}}}));
    let settings = &s.doc.welds[0].settings;
    assert!(settings.expressions.is_empty() && settings.expression_units.is_empty(), "{:?} {:?}", settings.expressions, settings.expression_units);
}
