//! The Parameters row menu's Move up / Move down actions reorder user parameters (#1187).
use serde_json::json;
use solidcraft_ui_egui::scenario::Harness;

fn order(h: &mut Harness) -> Vec<String> {
    let v = h.app.session.execute("parameters.list", &json!({"filter": "user"})).unwrap();
    v["parameters"].as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap().to_string()).collect()
}

fn move_parameter(h: &mut Harness, name: &str, side: &str) {
    h.step(&json!({"click":{"handle":format!("param:menu:{name}")}})).unwrap();
    h.step(&json!({"click":{"handle":format!("param:{side}:{name}")}})).unwrap();
    // Disabled endpoint actions leave the menu open; close it before the next row's gesture.
    h.step(&json!({"click":{"handle":"dialog:Filter"}})).unwrap();
    h.frames(2);
}

#[test]
fn arrows_move_user_parameters_up_and_down() {
    let mut h = Harness::new();
    for (n, e) in [("a", "1 mm"), ("b", "2 mm"), ("c", "3 mm")] {
        h.app.session.execute("parameters.add", &json!({"name": n, "expression": e})).unwrap();
    }
    // The Browser's Parameters row starts this command; the ribbon shows only the active tab.
    h.call("ui.start", json!({"command":"parameters.change"}));
    h.frames(3);
    assert!(h.app.params.is_some());
    h.frames(3);
    move_parameter(&mut h, "a", "after");
    assert_eq!(order(&mut h), ["b", "a", "c"]);
    move_parameter(&mut h, "c", "before");
    assert_eq!(order(&mut h), ["b", "c", "a"]);
    // The first row cannot move up, the last cannot move down.
    move_parameter(&mut h, "b", "before");
    move_parameter(&mut h, "a", "after");
    assert_eq!(order(&mut h), ["b", "c", "a"]);
    assert!(h.app.params.as_ref().unwrap().error.is_none());
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(order(&mut h), ["b", "a", "c"]);
    h.app.run("edit.redo", json!({})).unwrap();
    assert_eq!(order(&mut h), ["b", "c", "a"]);
}

#[test]
fn grouped_parameters_keep_favorites_and_collapse_through_a_rename() {
    use solidcraft_ui_egui::scenario::{count_of, handle_at};

    let mut h = Harness::new();
    for (name, expression, unit, favorite) in [("span", "20 mm", "mm", false), ("tag", "Servo", "text", true)] {
        h.app.run("parameters.add", json!({"name": name, "expression": expression, "unit": unit, "favorite": favorite})).unwrap();
    }
    let group = h.app.run("parameters.group.create", json!({"name": "Mount"})).unwrap()["group"]["id"].as_u64().unwrap();
    let empty = h.app.run("parameters.group.create", json!({"name": "Empty"})).unwrap()["group"]["id"].as_u64().unwrap();
    for name in ["span", "tag"] {
        h.app.run("parameters.group.assign", json!({"name": name, "group": group})).unwrap();
    }

    h.call("ui.start", json!({"command": "parameters.change"}));
    h.frames(6);
    let band = format!("params:user-group:{group}");
    let members = format!("dialog:table:parameters:group:user-group:{group}:count");
    let empty_members = format!("dialog:table:parameters:group:user-group:{empty}:count");
    assert_eq!(count_of("dialog:table:parameters:group:fav:count"), Some(1.0));
    assert_eq!(count_of(&members), Some(1.0));
    assert_eq!(count_of(&empty_members), Some(0.0));
    assert!(handle_at("param:span").is_some());

    h.step(&json!({"click": {"handle": band}})).unwrap();
    h.frames(3);
    assert!(handle_at("param:span").is_none());
    h.app.run("parameters.group.rename", json!({"group": group, "name": "Board"})).unwrap();
    h.frames(3);
    assert!(handle_at("param:span").is_none());
    h.step(&json!({"click": {"handle": band}})).unwrap();
    h.frames(3);
    assert!(handle_at("param:span").is_some());

    h.app.params.as_mut().unwrap().filter = "span".into();
    h.frames(3);
    assert_eq!(count_of(&members), Some(1.0));
    assert!(handle_at(&format!("params:user-group:{empty}")).is_none());
    h.app.params.as_mut().unwrap().filter.clear();
    h.app.run("parameters.favorite", json!({"name": "tag", "favorite": false})).unwrap();
    h.frames(3);
    assert_eq!(count_of("dialog:table:parameters:group:fav:count"), Some(0.0));
    assert_eq!(count_of(&members), Some(2.0));
}

#[test]
fn adding_a_parameter_inside_a_group_assigns_it_in_one_undo_step() {
    use solidcraft_ui_egui::scenario::{count_of, rect_of};

    let mut h = Harness::new();
    let group = h.app.run("parameters.group.create", json!({"name": "Servo"})).unwrap()["group"]["id"].as_u64().unwrap();
    h.call("ui.start", json!({"command": "parameters.change"}));
    h.frames(6);

    let add_handle = format!("dialog:table:user-group:{group}:add");
    h.step(&json!({"click": {"handle": add_handle}})).unwrap();
    h.frames(3);
    h.run(&json!([
        {"text": "servo_width"},
        {"key": "Enter"},
        {"text": "25 mm"},
        {"key": "Enter"}
    ]))
    .unwrap();
    h.frames(4);

    assert_eq!(h.app.session.doc.user_parameter_groups.membership("servo_width"), Some(group));
    assert_eq!(count_of(&format!("dialog:table:parameters:group:user-group:{group}:count")), Some(1.0));

    let body = rect_of("dialog:body:viewport").expect("body viewport");
    let header = rect_of(&format!("dialog:table:parameters:group:user-group:{group}")).expect("group header");
    assert!(body.expand(1.0).contains_rect(header), "group header clipped: {header:?} in {body:?}");

    h.app.run("edit.undo", json!({})).unwrap();
    assert!(h.app.session.doc.param("servo_width").is_none());
    assert_eq!(h.app.session.doc.user_parameter_groups.membership("servo_width"), None);
}
