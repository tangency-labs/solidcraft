//! Reorder user parameters by dragging a name or using the row menu (#1187).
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

fn drag_name(h: &mut Harness, name: &str, target: &str, below: bool) {
    let rect = solidcraft_ui_egui::scenario::rect_of(&format!("dialog:table:user:{target}")).unwrap();
    let y = rect.center().y + rect.height() * if below { 0.25 } else { -0.25 };
    h.step(&json!({"drag": [{"handle":format!("param:name:{name}")}, [rect.center().x, y]]})).unwrap();
    h.frames(3);
}

#[test]
fn dragging_a_name_moves_the_parameter_in_one_undo_step() {
    let mut h = Harness::new();
    for name in ["width", "height", "depth", "wall"] {
        h.app.run("parameters.add", json!({"name": name, "expression": "2 mm"})).unwrap();
    }
    h.app.start("parameters.change");
    h.frames(6);
    drag_name(&mut h, "wall", "width", false);
    assert_eq!(order(&mut h), ["wall", "width", "height", "depth"]);
    h.app.run("edit.undo", json!({})).unwrap();
    h.frames(3);
    assert_eq!(order(&mut h), ["width", "height", "depth", "wall"]);
    drag_name(&mut h, "width", "wall", true);
    assert_eq!(order(&mut h), ["height", "depth", "wall", "width"]);
    h.step(&json!({"click":{"handle":"params:sort:user"}})).unwrap();
    h.frames(3);
    drag_name(&mut h, "width", "depth", false);
    assert_eq!(order(&mut h), ["height", "depth", "wall", "width"], "sorting by name disables manual moves");
}

#[test]
fn escape_cancels_the_drag_and_cell_ranges_keep_their_gesture() {
    use solidcraft_ui_egui::{
        scenario::handle_at,
        ui_kit::test_support::{key, pointer},
    };
    let mut h = Harness::new();
    for name in ["width", "height", "depth"] {
        h.app.run("parameters.add", json!({"name": name, "expression": "2 mm"})).unwrap();
    }
    h.app.start("parameters.change");
    h.frames(6);
    let from = handle_at("param:name:depth").unwrap();
    let to = handle_at("param:name:width").unwrap();
    h.frame_with(pointer(from, true));
    h.frame_with(vec![egui::Event::PointerMoved(to)]);
    h.frame_with(key(egui::Key::Escape));
    h.frame_with(pointer(to, false));
    h.frames(3);
    assert!(h.app.params.is_some(), "Escape cancels just the drag");
    assert_eq!(order(&mut h), ["width", "height", "depth"]);

    h.step(&json!({"click":{"handle":"params:header:actions"}})).unwrap();
    h.frames(2);
    h.step(&json!({"click":{"handle":"params:cell_ranges"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:Filter"}})).unwrap();
    h.frames(3);
    drag_name(&mut h, "depth", "width", false);
    assert_eq!(order(&mut h), ["width", "height", "depth"]);
}

#[test]
fn dragging_near_the_edge_reaches_a_row_that_started_offscreen() {
    use solidcraft_ui_egui::{
        scenario::{handle_at, rect_of},
        ui_kit::test_support::pointer,
    };
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width":1280, "height":720}));
    for n in 0..20 {
        h.app.run("parameters.add", json!({"name": format!("size_{n}"), "expression": "2 mm"})).unwrap();
    }
    h.app.start("parameters.change");
    h.frames(8);
    let from = handle_at("param:name:size_0").unwrap();
    let clip = rect_of("dialog:body:viewport").unwrap();
    let destination = || handle_at("param:name:size_13").filter(|p| clip.shrink(30.0).contains(*p));
    assert!(destination().is_none());
    let to = egui::pos2(from.x, clip.bottom() - 3.0);
    h.frame_with(pointer(from, true));
    h.frame_with(vec![egui::Event::PointerMoved(to)]);
    for _ in 0..90 {
        if destination().is_some() {
            break;
        }
        h.frame();
    }
    let target = destination().expect("holding the drag at the edge scrolls the table") + egui::vec2(0.0, 5.0);
    h.frame_with(vec![egui::Event::PointerMoved(target)]);
    h.frame_with(pointer(target, false));
    h.frames(3);
    assert_eq!(&order(&mut h)[12..=14], ["size_13", "size_0", "size_14"]);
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
    // Generation 3 keeps favorited parameters inside their own group on the Groups tab while
    // collecting them on the dedicated Favorites tab.
    assert_eq!(count_of("params:favorites:count"), Some(1.0));
    assert_eq!(count_of(&members), Some(2.0));
    assert_eq!(count_of(&empty_members), Some(0.0));
    assert!(handle_at("param:span").is_some());
    assert!(handle_at("param:favorite:tag").is_some());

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
    assert_eq!(count_of("params:favorites:count"), Some(0.0));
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

#[test]
fn nested_parameter_moves_follow_the_same_favorite_at_both_widths() {
    use solidcraft_ui_egui::scenario::{count_of, handle_at, rect_of};
    for width in [420.0_f32, 980.0] {
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width":1440,"height":1100}));
        h.ctx.data_mut(|d| d.insert_persisted(egui::Id::unique("sc_params_width"), width));
        let root = h.app.run("parameters.group.create", json!({"name":"servo","namespace":true})).unwrap()["group"]["id"].clone();
        let child = h.app.run("parameters.group.create", json!({"name":"mounting","parent":root})).unwrap()["group"]["id"].as_u64().unwrap();
        let key = "servo.mounting.hole";
        h.app.run("parameters.add", json!({"name":key,"expression":"3 mm"})).unwrap();
        h.call("ui.start", json!({"command":"parameters.change"}));
        h.frames(6);

        let body = rect_of("dialog:body:viewport").unwrap();
        let band = format!("dialog:table:parameters:group:user-group:{child}");
        assert_eq!(count_of(&format!("{band}:count")), Some(1.0));
        let header = rect_of(&band).unwrap();
        let cell = rect_of(&format!("param:{key}")).unwrap();
        let add = rect_of(&format!("dialog:table:user-group:{child}:add")).unwrap();
        for rect in [header, cell, add] {
            assert!(body.expand(1.0).contains_rect(rect), "{width} {rect:?} clipped by {body:?}");
        }
        assert!(header.expand(1.0).contains_rect(add) && header.bottom() <= cell.top());

        h.app.run("parameters.favorite", json!({"name":key,"favorite":true})).unwrap();
        h.frames(4);
        assert!(handle_at(&format!("param:favorite:{key}")).is_some());
        h.app.run("parameters.group.rename", json!({"group":child,"name":"drill","parent":null})).unwrap();
        h.frames(4);
        assert!(handle_at(&format!("param:favorite:{key}")).is_none());
        assert!(handle_at("param:favorite:drill.hole").is_some());
        h.run(&json!([
            {"click":{"handle":"param:drill.hole"}}, {"key":"A","cmd":true}, {"text":"4 mm"}, {"key":"Enter"}
        ]))
        .unwrap();
        h.frames(4);
        h.app.run("parameters.favorite", json!({"name":"drill.hole","favorite":false})).unwrap();
        h.frames(4);
        assert!(handle_at("param:drill.hole").is_some());
        assert_eq!(h.app.session.doc.param("drill.hole").unwrap().expr, "4 mm");
        assert_eq!(h.app.session.doc.user_parameter_groups.membership("drill.hole"), Some(child));
        assert_eq!(count_of(&format!("{band}:count")), Some(1.0));
    }
}
