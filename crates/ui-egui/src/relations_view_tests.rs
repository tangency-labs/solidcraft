use serde_json::json;
use solidcraft_engine::Sel;

use super::*;
use crate::context_menu::{Target, items, run_item};
use crate::scenario::Harness;

fn node(key: NodeKey, level: i64) -> Node {
    Node { key, name: String::new(), icon: "feature".into(), level, at: [0.0, 0.0], suppressed: false, rolled_back: false, failed: false }
}

/// A plate with a fillet on its front top edge and a hole in its top.
fn plate() -> (Harness, u64, u64, u64) {
    let mut h = Harness::new();
    h.app.home.open = false;
    for (cmd, p) in [
        ("solid.box", json!({"length": 40, "width": 30, "height": 10, "name": "Plate", "body_name": "Plate"})),
        ("solid.fillet", json!({"edges": [[20, 0, 10]], "radius": 2, "name": "Round"})),
        ("solid.hole", json!({"position": [10, 15, 10], "diameter": 4, "name": "Bore"})),
    ] {
        h.app.run(cmd, p).unwrap_or_else(|e| panic!("{cmd}: {e}"));
    }
    let id = |h: &Harness, name: &str| h.app.session.doc.features.iter().find(|f| f.name == name).map(|f| f.id).unwrap();
    let (plate, round, bore) = (id(&h, "Plate"), id(&h, "Round"), id(&h, "Bore"));
    h.frames(2);
    (h, plate, round, bore)
}

fn pick(h: &mut Harness, target: &Target, id: &str) {
    let item = items(&h.app, target).into_iter().find(|i| i.id == id).unwrap_or_else(|| panic!("no {id} in {target:?}"));
    assert!(item.enabled, "{id} is off: {:?}", item.tip);
    run_item(&mut h.app, &item, pos2(0.0, 0.0));
    h.frames(3);
}

fn graph_of(h: &Harness) -> Graph {
    h.app.relations_view.as_ref().expect("the window is open").graph.clone().expect("the graph was read")
}

fn level_of(g: &Graph, id: u64) -> Option<i64> {
    g.nodes.iter().find(|n| n.key == NodeKey::Feature(id)).map(|n| n.level)
}

fn at(id: u64) -> Pos2 {
    solidcraft_ui_registry::handle_at(&format!("relations:node:{id}")).unwrap_or_else(|| panic!("node {id} is not drawn"))
}

#[test]
fn parents_go_left_children_right_and_each_column_is_centred() {
    let mut nodes = vec![node(NodeKey::Feature(1), -1), node(NodeKey::Feature(2), 0), node(NodeKey::Feature(3), 1), node(NodeKey::Feature(4), 1)];
    layout(&mut nodes);
    assert_eq!(nodes[0].at, [-COLUMN, 0.0]);
    assert_eq!(nodes[1].at, [0.0, 0.0]);
    assert_eq!(nodes[2].at, [COLUMN, ROW / 2.0], "the first child is above the centre's row");
    assert_eq!(nodes[3].at, [COLUMN, -ROW / 2.0]);
}

#[test]
fn a_click_replaces_adds_or_toggles_as_in_the_model_view() {
    let face = Sel::Feature { id: 9 };
    let start = vec![face.clone()];
    assert_eq!(clicked(&start, 5, false, false), vec![Sel::Feature { id: 5 }]);
    assert_eq!(clicked(&start, 5, true, false), vec![face.clone(), Sel::Feature { id: 5 }]);
    assert_eq!(clicked(&start, 9, true, false), start, "adding what is selected keeps it");
    assert!(clicked(&start, 9, true, true).is_empty(), "toggling takes it out");
    assert_eq!(boxed(&start, &[5, 9], true), vec![face, Sel::Feature { id: 5 }]);
    assert_eq!(boxed(&start, &[5], false), vec![Sel::Feature { id: 5 }]);
}

/// From the History's menu of the fillet: the window opens on it, the plate one level up.
#[test]
fn the_history_menu_opens_the_window_on_its_feature() {
    let (mut h, plate, round, _) = plate();
    pick(&mut h, &Target::Timeline { feature: round }, "ui.relations");
    let view = h.app.relations_view.as_ref().expect("the window is open");
    assert_eq!(view.centre, round);
    let g = graph_of(&h);
    assert_eq!(level_of(&g, round), Some(0));
    assert_eq!(level_of(&g, plate), Some(-1));
    assert!(g.edges.iter().any(|e| e.parent == NodeKey::Feature(plate) && e.child == round && e.kinds.contains(&"edge".to_string())), "{g:?}");
    assert!(solidcraft_ui_registry::rect_of("relations:canvas").is_some(), "the graph is drawn");
}

/// Every feature menu has the entry: the Browser's feature, sketch and construction menus too.
#[test]
fn every_feature_menu_has_the_entry() {
    let (mut h, plate, round, _) = plate();
    h.app.run("construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "Shelf"})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Mark"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [5, 5], "radius": 2})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let id = |name: &str| h.app.session.doc.features.iter().find(|f| f.name == name).map(|f| f.id).unwrap();
    let (shelf, mark) = (id("Shelf"), id("Mark"));
    for target in [Target::Feature { id: round }, Target::Timeline { feature: plate }, Target::Sketch { id: mark }, Target::Plane { id: shelf }] {
        let entry = items(&h.app, &target).into_iter().find(|i| i.id == "ui.relations");
        assert!(entry.is_some_and(|i| i.enabled), "{target:?}");
    }
    pick(&mut h, &Target::Sketch { id: mark }, "ui.relations");
    let g = graph_of(&h);
    assert!(g.nodes.iter().any(|n| n.key == NodeKey::Origin("XY".into()) && n.level == -1), "the sketch is on XY: {g:?}");
}

/// Clicks and Ctrl-clicks select in the design; a box over empty space takes the nodes in it.
#[test]
fn nodes_select_in_the_design_by_click_ctrl_click_and_box() {
    let (mut h, plate, round, bore) = plate();
    pick(&mut h, &Target::Timeline { feature: plate }, "ui.relations");
    h.app.ui.show_timeline = false;
    h.frames(2);
    let (a, b) = (at(round), at(bore));
    h.step(&json!({"click": [a.x, a.y]})).unwrap();
    h.frames(2);
    assert_eq!(h.app.session.selection, vec![Sel::Feature { id: round }]);
    assert!(!h.app.ui.show_timeline, "selecting in the graph opens no panel or folder");
    h.step(&json!({"click": [b.x, b.y], "ctrl": true})).unwrap();
    h.frames(2);
    assert_eq!(h.app.session.selection, vec![Sel::Feature { id: round }, Sel::Feature { id: bore }]);
    h.step(&json!({"click": [b.x, b.y], "ctrl": true})).unwrap();
    h.frames(2);
    assert_eq!(h.app.session.selection, vec![Sel::Feature { id: round }], "Ctrl toggles");

    // A window box, left to right, round both children; it starts on no node.
    let (top, bottom) = (a.y.min(b.y) - 40.0, a.y.max(b.y) + 40.0);
    let (left, right) = (a.x - 120.0, a.x + 120.0);
    h.step(&json!({"click": [left, top]})).unwrap();
    h.frames(2);
    assert!(h.app.session.selection.is_empty(), "a click on empty space clears the selection");
    h.step(&json!({"drag": [[left, top], [right, bottom]], "steps": 6})).unwrap();
    h.frames(2);
    let mut got = h.app.session.selection.clone();
    got.sort_by_key(|s| if let Sel::Feature { id } = s { *id } else { 0 });
    assert_eq!(got, vec![Sel::Feature { id: round }, Sel::Feature { id: bore }]);
}

/// A child's menu re-centres the graph on it; Show/Hide hides the plate's body in the model.
#[test]
fn a_node_menu_recentres_and_shows_or_hides() {
    let (mut h, plate, round, _) = plate();
    pick(&mut h, &Target::Timeline { feature: round }, "ui.relations");
    let centre = items(&h.app, &Target::RelationsNode { id: round }).into_iter().find(|i| i.id == "ui.relationsCentre").unwrap();
    assert!(!centre.enabled, "the centre is already the centre");
    pick(&mut h, &Target::RelationsNode { id: plate }, "ui.relationsCentre");
    assert_eq!(h.app.relations_view.as_ref().map(|v| v.centre), Some(plate));
    assert_eq!(level_of(&graph_of(&h), round), Some(1));

    pick(&mut h, &Target::RelationsNode { id: plate }, "browser.visibility");
    assert!(h.app.session.visibility.hidden_bodies.contains(&"Plate".to_string()), "{:?}", h.app.session.visibility.hidden_bodies);
    pick(&mut h, &Target::RelationsNode { id: plate }, "browser.visibility");
    assert!(h.app.session.visibility.hidden_bodies.is_empty(), "shown again");
    let fillet = items(&h.app, &Target::RelationsNode { id: round }).into_iter().find(|i| i.id == "browser.visibility").unwrap();
    assert!(!fillet.enabled, "a fillet made no body of its own");
}

/// With a shown and a hidden node selected, the node right-clicked decides for both: on the
/// hidden one Show/Hide shows them, on the shown one it hides them.
#[test]
fn the_node_right_clicked_decides_show_or_hide_for_the_selection() {
    let (mut h, plate, _, _) = plate();
    h.app.run("construct.plane.offset", json!({"base": {"face": [20, 15, 10]}, "offset": 0, "name": "Shelf"})).unwrap();
    let shelf = h.app.session.doc.features.iter().find(|f| f.name == "Shelf").map(|f| f.id).unwrap();
    h.frames(2);
    pick(&mut h, &Target::Timeline { feature: plate }, "ui.relations");
    let hidden = |h: &Harness| {
        let v = &h.app.session.visibility;
        (v.hidden_bodies.contains(&"Plate".to_string()), v.hidden_origin.contains(&"Shelf".to_string()))
    };
    h.app.run("select.set", json!({"items": [{"type": "feature", "id": plate}, {"type": "feature", "id": shelf}]})).unwrap();
    h.app.run("browser.visibility", json!({"items": [shelf], "visible": false})).unwrap();
    h.frames(2);
    assert_eq!(hidden(&h), (false, true));
    pick(&mut h, &Target::RelationsNode { id: shelf }, "browser.visibility");
    assert_eq!(hidden(&h), (false, false), "the hidden plane was clicked: both shown");
    h.app.run("browser.visibility", json!({"items": [shelf], "visible": false})).unwrap();
    h.frames(2);
    pick(&mut h, &Target::RelationsNode { id: plate }, "browser.visibility");
    assert_eq!(hidden(&h), (true, true), "the shown plate was clicked: both hidden");
}

/// V, the key the node menu shows for Show/Hide, does the same over the graph: the plate's body
/// (a feature V leaves alone elsewhere) hides and shows again.
#[test]
fn the_show_hide_key_acts_on_the_selected_nodes_over_the_graph() {
    let (mut h, plate, _, _) = plate();
    pick(&mut h, &Target::Timeline { feature: plate }, "ui.relations");
    h.frames(2);
    let p = at(plate);
    h.step(&json!({"click": [p.x, p.y]})).unwrap();
    h.frames(2);
    h.step(&json!({"key": "V"})).unwrap();
    h.frames(2);
    assert_eq!(h.app.session.visibility.hidden_bodies, vec!["Plate".to_string()]);
    h.step(&json!({"key": "V"})).unwrap();
    h.frames(2);
    assert!(h.app.session.visibility.hidden_bodies.is_empty(), "shown again");
}

/// The window's outer edge resizes it every way: the bottom-right corner grows it down and right;
/// the top-left corner grows it up and left, its bottom-right corner staying put. The graph keeps
/// its zoom and its place on screen: the window shows more of it (#26058 review).
#[test]
fn the_window_resizes_by_its_outer_edge_in_every_direction() {
    let (mut h, plate, round, _) = plate();
    pick(&mut h, &Target::Timeline { feature: plate }, "ui.relations");
    h.frames(3);
    let window = || window_rect_now().expect("the window is drawn");
    let canvas = || solidcraft_ui_registry::rect_of("relations:canvas").unwrap();
    let node = || solidcraft_ui_registry::rect_of(&format!("relations:node:{round}")).unwrap();
    // Away from the corner it opens in, so it has room to grow every way.
    let header = solidcraft_ui_registry::handle_at("relations:resize:header").unwrap();
    h.step(&json!({"drag": [[header.x, header.y], [header.x - 300.0, header.y - 200.0]], "steps": 6})).unwrap();
    h.frames(3);
    let (w0, c0, n0) = (window(), canvas(), node());
    let se = solidcraft_ui_registry::handle_at("relations:resize:se").expect("the corner zone is drawn");
    assert!((se.x - w0.right()).abs() < 12.0 && (se.y - w0.bottom()).abs() < 12.0, "on the window's own corner: {se:?} {w0:?}");
    h.step(&json!({"drag": [[se.x, se.y], [se.x + 100.0, se.y + 50.0]], "steps": 6})).unwrap();
    h.frames(3);
    let (w1, c1) = (window(), canvas());
    assert!(c1.width() > c0.width() + 80.0 && c1.height() > c0.height() + 40.0, "{c0:?} → {c1:?}");
    assert!((w1.left() - w0.left()).abs() < 1.0 && (w1.top() - w0.top()).abs() < 1.0, "the top-left stays: {w0:?} → {w1:?}");
    let n1 = node();
    assert!((n1.size() - n0.size()).length() < 0.5 && (n1.center() - n0.center()).length() < 1.0, "the graph stays as it was: {n0:?} → {n1:?}");

    let nw = solidcraft_ui_registry::handle_at("relations:resize:nw").unwrap();
    h.step(&json!({"drag": [[nw.x, nw.y], [nw.x - 60.0, nw.y - 30.0]], "steps": 6})).unwrap();
    h.frames(3);
    let w2 = window();
    assert!(w2.width() > w1.width() + 40.0 && w2.height() > w1.height() + 20.0, "{w1:?} → {w2:?}");
    assert!((w2.right() - w1.right()).abs() < 2.0 && (w2.bottom() - w1.bottom()).abs() < 2.0, "the bottom-right stays: {w1:?} → {w2:?}");
    let n2 = node();
    assert!((n2.size() - n0.size()).length() < 0.5 && (n2.center() - n0.center()).length() < 2.0, "the graph stays as it was: {n0:?} → {n2:?}");
}

/// The window first opens in the bottom-right corner of the model view's free part: clear of the
/// Browser on the left, the ribbon above and the History below, and small enough to fit there.
#[test]
fn the_window_first_opens_bottom_right_clear_of_the_panels() {
    let (mut h, plate, _, _) = plate();
    h.call("ui.resize", json!({"width": 1280, "height": 720}));
    h.frames(3);
    pick(&mut h, &Target::Timeline { feature: plate }, "ui.relations");
    h.frames(3);
    let w = window_rect_now().expect("the window is drawn");
    let free = free_area(&h.app, &h.ctx);
    let gap = Tokens::get().space_12;
    assert!(free.expand(1.0).contains_rect(w), "inside the free part of the view: {w:?} in {free:?}");
    assert!(
        (w.right() - (free.right() - gap)).abs() < 2.0 && (w.bottom() - (free.bottom() - gap)).abs() < 2.0,
        "in its bottom-right corner: {w:?} in {free:?}"
    );
    let browser = h.app.shell.browser.expect("the Browser is shown");
    assert!(w.left() >= browser.right(), "clear of the Browser: {w:?} {browser:?}");
    let history = h.app.shell.history.expect("the History is shown");
    assert!(w.bottom() <= history.top(), "clear of the History: {w:?} {history:?}");
}

/// When the app's window shrinks and pushes the graph's window smaller, the graph keeps its
/// centre, and is fitted again when it no longer fits: every node is still drawn whole inside it.
#[test]
fn a_smaller_app_window_keeps_the_graph_in_view() {
    let (mut h, plate, round, bore) = plate();
    h.call("ui.resize", json!({"width": 1280, "height": 720}));
    h.frames(3);
    pick(&mut h, &Target::Timeline { feature: plate }, "ui.relations");
    h.frames(3);
    // A node is published as far as the graph shows it: whole, it has a node's shape.
    let node = |id: u64| solidcraft_ui_registry::rect_of(&format!("relations:node:{id}")).unwrap();
    for (width, height) in [(900, 600), (640, 480)] {
        h.call("ui.resize", json!({"width": width, "height": height}));
        h.frames(4);
        let canvas = solidcraft_ui_registry::rect_of("relations:canvas").unwrap();
        for id in [plate, round, bore] {
            let now = node(id);
            assert!((now.width() / now.height() - NODE.x / NODE.y).abs() < 0.05, "{width}×{height}: node {id} is drawn whole: {now:?} in {canvas:?}");
            assert!(canvas.contains_rect(now), "{width}×{height}: node {id} is inside the graph: {now:?} in {canvas:?}");
        }
    }
}

/// The header shows the grab hand and moves the window; a double-click on it takes back the
/// automatic size, both ways.
#[test]
fn the_header_moves_the_window_and_a_double_click_takes_back_its_size() {
    let (mut h, plate, _, _) = plate();
    pick(&mut h, &Target::Timeline { feature: plate }, "ui.relations");
    h.frames(3);
    let window = || window_rect_now().expect("the window is drawn");
    let w0 = window();
    let header = solidcraft_ui_registry::handle_at("relations:resize:header").expect("the header is drawn");
    h.step(&json!({"move": [header.x, header.y]})).unwrap();
    h.frames(2);
    assert_eq!(h.output.cursor_icon, egui::CursorIcon::Grab, "the hand, as over other dialogs' headers");

    let se = solidcraft_ui_registry::handle_at("relations:resize:se").unwrap();
    h.step(&json!({"drag": [[se.x, se.y], [se.x + 100.0, se.y + 50.0]], "steps": 6})).unwrap();
    h.frames(3);
    assert!(window().width() > w0.width() + 80.0, "resized first");

    let header = solidcraft_ui_registry::handle_at("relations:resize:header").unwrap();
    h.step(&json!({"click": [header.x, header.y], "double": true})).unwrap();
    h.frames(3);
    let w1 = window();
    assert!((w1.size() - w0.size()).length() < 1.0, "back to the automatic size: {w0:?} → {w1:?}");

    let header = solidcraft_ui_registry::handle_at("relations:resize:header").unwrap();
    h.step(&json!({"drag": [[header.x, header.y], [header.x - 80.0, header.y + 40.0]], "steps": 6})).unwrap();
    h.frames(3);
    let w2 = window();
    assert!((w2.min - (w1.min + vec2(-80.0, 40.0))).length() < 3.0, "the header drag moved it: {w1:?} → {w2:?}");
    assert!((w2.size() - w1.size()).length() < 1.0, "without resizing it");
}

fn window_rect_now() -> Option<egui::Rect> {
    solidcraft_ui_registry::rect_of("relations:window")
}

/// The window follows the design, and says so when its feature is deleted.
#[test]
fn the_window_follows_edits_and_a_deleted_centre() {
    let (mut h, plate, _, _) = plate();
    pick(&mut h, &Target::Timeline { feature: plate }, "ui.relations");
    assert_eq!(graph_of(&h).nodes.len(), 3);
    h.app.run("solid.fillet", json!({"edges": [[0, 15, 10]], "radius": 1, "name": "Round2"})).unwrap();
    std::thread::sleep(REFRESH);
    h.frames(3);
    assert_eq!(graph_of(&h).nodes.len(), 4, "the new fillet is a child");
    h.app.run("timeline.delete", json!({"feature": plate})).unwrap();
    std::thread::sleep(REFRESH);
    h.frames(3);
    let view = h.app.relations_view.as_ref().expect("the window stays open");
    let gone = tr!(h.app, "ui.relations_gone").to_string();
    assert_eq!(message(&h.app, view), Some(Ok(gone)), "it says the feature is gone, not an error");
    assert!(solidcraft_ui_registry::rect_of("relations:canvas").is_none(), "with no graph, only the message");
    h.app.run("edit.undo", json!({})).unwrap();
    std::thread::sleep(REFRESH);
    h.frames(3);
    assert_eq!(message(&h.app, h.app.relations_view.as_ref().unwrap()), None, "undo brings the graph back");
    assert_eq!(graph_of(&h).nodes.len(), 4);
}

/// The wheel zooms the graph, not the model view.
#[test]
fn the_wheel_zooms_the_graph_and_leaves_the_model_view() {
    let (mut h, plate, _, _) = plate();
    pick(&mut h, &Target::Timeline { feature: plate }, "ui.relations");
    h.frames(2);
    let before = h.app.relations_view.as_ref().and_then(|v| v.cam).map(|c| c.distance).unwrap();
    let model = h.app.cam.distance;
    let c = solidcraft_ui_registry::handle_at("relations:canvas").unwrap();
    h.step(&json!({"call": "ui.scroll", "params": {"x": c.x, "y": c.y, "delta": 40}})).unwrap();
    h.frames(3);
    let after = h.app.relations_view.as_ref().and_then(|v| v.cam).map(|c| c.distance).unwrap();
    assert!((after - before).abs() > 1e-6, "the graph zoomed: {before} → {after}");
    assert!((h.app.cam.distance - model).abs() < 1e-9, "the model view kept its zoom");
}

/// CATIA's mouse (#26058 review): a middle drag over the graph pans it, and a left tap during
/// that drag zooms it, while the model view behind the window stays where it was.
#[test]
fn catia_pan_and_zoom_over_the_graph_leave_the_model_view() {
    let (mut h, plate, _, _) = plate();
    crate::prefs::choose_nav_preset(&mut h.app.preferences, crate::prefs::nav_preset("catia"));
    pick(&mut h, &Target::Timeline { feature: plate }, "ui.relations");
    // The design's own fit has ended: the model view stands still from here.
    h.settle();
    h.frames(30);
    let graph = |h: &Harness| h.app.relations_view.as_ref().and_then(|v| v.cam).unwrap();
    let model = h.app.cam;
    h.frames(30);
    assert_eq!((h.app.cam.target, h.app.cam.distance), (model.target, model.distance), "the model view is still");
    let c = solidcraft_ui_registry::rect_of("relations:canvas").unwrap().center();
    assert!(window_rect(&h.app).is_some_and(|w| w.contains(c)), "the window is known: {:?}", window_rect(&h.app));
    assert!(crate::shell::covered(&h.app, c), "the model view counts the graph as covering it");
    let before = graph(&h);
    h.call("ui.drag", json!({"x0": c.x, "y0": c.y, "x1": c.x + 60.0, "y1": c.y + 30.0, "button": "middle", "steps": 6}));
    h.frames(3);
    let panned = graph(&h);
    assert!((panned.target.x - before.target.x).abs() > 1e-6, "the graph panned: {:?} → {:?}", before.target, panned.target);
    assert_eq!((h.app.cam.target, h.app.cam.distance), (model.target, model.distance), "the model view did not pan");
    h.call("ui.drag", json!({"x0": c.x, "y0": c.y, "x1": c.x, "y1": c.y + 60.0, "button": "middle", "chord_tap": "left", "steps": 6}));
    h.frames(3);
    assert!((graph(&h).distance - panned.distance).abs() > 1e-6, "the graph zoomed");
    assert_eq!((h.app.cam.target, h.app.cam.distance), (model.target, model.distance), "the model view did not zoom");
}

/// The other way round: CATIA's pan and zoom on the model view, beside the window, leave the
/// graph where it was.
#[test]
fn catia_pan_and_zoom_on_the_model_view_leave_the_graph() {
    let (mut h, plate, _, _) = plate();
    crate::prefs::choose_nav_preset(&mut h.app.preferences, crate::prefs::nav_preset("catia"));
    pick(&mut h, &Target::Timeline { feature: plate }, "ui.relations");
    h.settle();
    h.frames(30);
    let graph = |h: &Harness| h.app.relations_view.as_ref().and_then(|v| v.cam).unwrap();
    let window = window_rect(&h.app).unwrap();
    let view = h.app.viewport.rect.unwrap();
    // A point of the model view that nothing covers, away from the window.
    let at = [0.1, 0.9]
        .into_iter()
        .flat_map(|fx| [0.15, 0.5, 0.85].map(|fy| egui::pos2(view.left() + view.width() * fx, view.top() + view.height() * fy)))
        .find(|p| !window.expand(40.0).contains(*p) && !crate::shell::covered(&h.app, *p))
        .expect("some of the model view is free");
    let before = graph(&h);
    let model = h.app.cam;
    h.call("ui.drag", json!({"x0": at.x, "y0": at.y, "x1": at.x, "y1": at.y - 50.0, "button": "middle", "steps": 6}));
    h.frames(3);
    h.call("ui.drag", json!({"x0": at.x, "y0": at.y, "x1": at.x, "y1": at.y - 50.0, "button": "middle", "chord_tap": "left", "steps": 6}));
    h.frames(3);
    h.call("ui.drag", json!({"x0": at.x, "y0": at.y, "x1": at.x, "y1": at.y - 50.0, "button": "middle", "chord_tap": "right", "steps": 6}));
    h.frames(3);
    assert!(h.app.cam.target != model.target || h.app.cam.distance != model.distance, "the model view moved");
    let after = graph(&h);
    assert_eq!((after.target, after.distance), (before.target, before.distance), "the graph stayed where it was");
}

/// Another design in the window (a tab switch swaps the session): the graph was read for the
/// first, whose feature ids the other reuses, so it closes rather than act there (#26058 review).
#[test]
fn the_window_closes_when_another_design_takes_its_place() {
    let (mut h, plate, _, _) = plate();
    pick(&mut h, &Target::Timeline { feature: plate }, "ui.relations");
    assert!(h.app.relations_view.is_some());
    h.app.session.uid = h.app.session.uid.wrapping_add(1);
    h.frames(2);
    assert!(h.app.relations_view.is_none(), "closed on another design");
}

/// In the Clean layout the window is not drawn, yet a node menu left open must not act on the
/// design now in front, even where its feature ids are the same (#26058 review).
#[test]
fn a_node_menu_left_from_another_design_closes_in_the_clean_layout() {
    let (mut h, plate, _, _) = plate();
    pick(&mut h, &Target::Timeline { feature: plate }, "ui.relations");
    let node = Target::RelationsNode { id: plate };
    crate::context_menu::open_for(&mut h.app, pos2(400.0, 300.0), node.clone());
    h.frames(2);
    assert!(h.app.viewport.context_menu.is_some(), "the node menu is open");
    h.app.run("tab.window.clean", json!({"window": 0, "on": true})).unwrap();
    h.app.session.uid = h.app.session.uid.wrapping_add(1);
    h.frames(2);
    assert!(crate::view_windows::is_clean(&h.app));
    assert!(h.app.relations_view.is_none(), "closed on another design");
    assert!(h.app.viewport.context_menu.is_none(), "its node menu closed too");
    assert!(crate::context_menu::check_target(&h.app, &node).is_err(), "ui.menu refuses the old node");
    assert!(items(&h.app, &node).is_empty(), "the old node offers nothing");
}
