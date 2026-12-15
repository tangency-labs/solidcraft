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
