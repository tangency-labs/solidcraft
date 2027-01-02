//! Select Other: press and hold, the viewport menu's entry, click cycling and dialog inputs; and
//! which of overlapping sketch curves a click picks.

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::sketch::CurveKind;

use crate::scenario::Harness;

#[test]
fn select_other_feedback_is_local_when_the_browser_hover_expires() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Body1"})).unwrap();
    let view = crate::documents::view_beside(&mut h.app, None, solidcraft_views::Edge::Right).unwrap();
    h.frames(4);
    let body_row = crate::browser::drawn_rows().into_iter().find(|(label, ..)| label == "Body1").unwrap().1.center();
    h.step(&json!({"move":[body_row.x,body_row.y]})).unwrap();
    assert_eq!(h.app.viewport.hover_bodies, ["Body1"], "establish actual Browser row hover first");
    h.app.ui.show_browser = false;
    h.app.ui.show_timeline = false;
    h.app.viewport.select_other.popup = Some(super::Popup {
        at: egui::pos2(500.0, 300.0),
        rows: vec![super::Row {
            hit: crate::viewport::Hit::Face { body: "Body1".into(), index: 0, point: cad_values::Vec3::ZERO },
            sel: Sel::Body { name: "Body1".into() },
            label: "Body1".into(),
            short_label: "Body1".into(),
            icon: "body",
            category: super::Category::Bodies,
            hierarchy: Vec::new(),
        }],
        sheet: None,
        total: 1,
        hovered: Some(0),
        hovered_occurrence: None,
        filter: None,
        collapsed: std::collections::HashSet::new(),
        revision: h.app.session.revision,
        dialog: false,
        include_hidden: h.app.preferences.select_other_hidden,
        held: Default::default(),
    });
    let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0))), ..Default::default() };
    h.ctx
        .run_ui(raw, |ui| {
            crate::semantic_content::begin(&mut h.app, ui.ctx());
            // Floating show_workspace calls this real producer before semantic finalization.
            // Its new body name is deliberately identical to the previous Browser contribution.
            super::hover_override(&mut h.app);
            assert_eq!(h.app.viewport.hover_bodies, ["Body1"]);
            assert_eq!(super::hovered_body(&h.app), Some("Body1"));
            crate::semantic_content::finalize(&mut h.app, ui.ctx());
        })
        .textures_delta
        .clear();
    assert!(h.app.viewport.hover_bodies.is_empty(), "the Browser's hover expires independently");
    assert!(crate::browser::drawn_rows().is_empty());
    assert!(h.app.session.selection.is_empty());
    let focused_key = crate::viewport::highlight_key(&h.app);
    let focused_lines = crate::viewport::build_highlight(&h.app).merged().lines.len();

    h.app.viewport.card = true;
    super::hover_override(&mut h.app);
    assert!(super::hovered_body(&h.app).is_none());
    let card_key = crate::viewport::highlight_key(&h.app);
    let card_lines = crate::viewport::build_highlight(&h.app).merged().lines.len();
    assert_ne!(card_key, focused_key);
    assert!(card_lines < focused_lines, "the body's preview lines belong only to the focused tile");
    h.app.viewport.card = false;

    assert!(crate::documents::view_activate(&mut h.app, view));
    assert!(!super::is_open(&h.app), "changing the focused tile closes the popup");
    assert!(crate::documents::view_activate(&mut h.app, 1));
    assert!(!super::is_open(&h.app), "returning to a tile must not restore its closed popup");
    assert_eq!(crate::viewport::build_highlight(&h.app).merged().lines.len(), card_lines);
}

/// A sketch with two lines drawn on top of each other (l1, then l2), off the origin axes.
fn two_lines() -> (Harness, Value) {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    for _ in 0..2 {
        h.app.run("sketch.line", json!({"points":[[0,10],[20,10]],"infer":false,"connect":false})).unwrap();
    }
    h.app.cam.distance = 60.0;
    h.settle();
    // Curve tests pick away from MID; the centre is a distinct point target.
    let at = h.call("ui.at", json!({"sketch":[5,10]}))["result"].clone();
    (h, at)
}

/// Two short lines of the sketch's own (`a` on x 5–15, `b` on x 25–35) drawn along a projected
/// line (x 0–40, y 0, a box edge below the sketch plane): the ids of `a`, `b` and the projected
/// one, and screen points on `a`, on `b` and on the projected line alone.
struct OnProjected {
    h: Harness,
    a: String,
    b: String,
    projected: String,
    at_a: Value,
    at_b: Value,
    at_projected: Value,
}

fn own_lines_on_a_projected_line() -> OnProjected {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length":40,"width":10,"height":10,"corner":[0,0,-20]})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.project", json!({"refs":[{"edge":[20,0,-10]}]})).unwrap();
    for (x0, x1) in [(5, 15), (25, 35)] {
        h.app.run("sketch.line", json!({"points":[[x0,0],[x1,0]],"infer":false,"connect":false})).unwrap();
    }
    h.app.cam.distance = 100.0;
    h.settle();
    let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    let projected: Vec<String> = sk.curves.iter().filter(|c| c.link.is_some()).map(|c| c.id.clone()).collect();
    let own: Vec<String> = sk.curves.iter().filter(|c| c.link.is_none()).map(|c| c.id.clone()).collect();
    assert_eq!((projected.len(), own.len()), (1, 2), "{:?}", sk.curves);
    let at = |h: &mut Harness, x: f64| h.call("ui.at", json!({"sketch":[x,0]}))["result"].clone();
    // Away from the midpoints (10, 30 and 20), which are picks of their own.
    let (at_a, at_b, at_projected) = (at(&mut h, 7.0), at(&mut h, 27.0), at(&mut h, 2.0));
    OnProjected { h, a: own[0].clone(), b: own[1].clone(), projected: projected[0].clone(), at_a, at_b, at_projected }
}

fn hovered_curve(h: &Harness) -> Option<String> {
    match &h.app.viewport.hover {
        Some(crate::viewport::Hit::SketchCurve { id, .. }) => Some(id.clone()),
        _ => None,
    }
}

fn labels(h: &Harness) -> Vec<String> {
    crate::select_other::describe(&h.app)["rows"].as_array().into_iter().flatten().filter_map(|r| r["label"].as_str().map(String::from)).collect()
}

fn curves(h: &Harness) -> Vec<String> {
    h.app.session.selection.iter().filter_map(|s| if let Sel::SketchCurve { id, .. } = s { Some(id.clone()) } else { None }).collect()
}

/// Two lines of the sketch's own apart from each other (`l1` on x 0–15, `l2` on x 25–40, at
/// y 10): screen points on each.
fn two_lines_apart() -> (Harness, Value, Value) {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    for (x0, x1) in [(0, 15), (25, 40)] {
        h.app.run("sketch.line", json!({"points":[[x0,10],[x1,10]],"infer":false,"connect":false})).unwrap();
    }
    h.app.cam.distance = 100.0;
    h.settle();
    let at = |h: &mut Harness, x: f64| h.call("ui.at", json!({"sketch":[x,10]}))["result"].clone();
    // Away from the midpoints (7.5 and 32.5), which are picks of their own.
    let (at_a, at_b) = (at(&mut h, 3.0), at(&mut h, 37.0));
    (h, at_a, at_b)
}

/// The open list's row of sketch curve `id`.
fn row_of(h: &Harness, id: &str) -> usize {
    let rows = crate::select_other::describe(&h.app)["rows"].clone();
    let sels: Vec<Sel> = rows.as_array().into_iter().flatten().filter_map(|r| serde_json::from_value(r["sel"].clone()).ok()).collect();
    sels.iter().position(|s| matches!(s, Sel::SketchCurve { id: x, .. } if x == id)).unwrap_or_else(|| panic!("no row for {id}: {rows}"))
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v
}

/// #28159: a held press in the Dimension tool lists the stacked entities, and the chosen one is
/// the tool's pick, not a selection.
#[test]
fn holding_still_in_the_dimension_tool_picks_the_line_underneath() {
    let (mut h, at) = two_lines();
    h.app.start("sketch.dimension");
    h.settle();
    h.step(&json!({"hold": at})).unwrap();
    assert!(crate::select_other::is_open(&h.app), "a held press opens Select Other in the tool");
    assert!(h.app.tool.as_ref().is_some_and(|t| t.picks.is_empty()), "the hold itself picks nothing");
    let row = row_of(&h, "l2");
    h.step(&json!({"click": {"handle": format!("select_other:{row}")}})).unwrap();
    assert!(!crate::select_other::is_open(&h.app));
    assert_eq!(h.app.tool.as_ref().map(|t| t.picks.clone()), Some(vec!["l2".to_string()]));
    // Parallel takes curves only: at the lines' shared end, no point is listed.
    crate::tools::finish(&mut h.app);
    h.app.start("sketch.constraint.parallel");
    h.settle();
    let end = h.call("ui.at", json!({"sketch":[0,10]}))["result"].clone();
    h.step(&json!({"hold": end})).unwrap();
    assert_eq!(labels(&h), ["Line 1", "Line 2"]);
}

#[test]
fn holding_still_lists_both_coincident_lines_and_picks_the_one_underneath() {
    let (mut h, at) = two_lines();
    let before = h.app.session.doc.to_json();
    h.step(&json!({"hold": at})).unwrap();
    assert!(crate::select_other::is_open(&h.app), "a held press opens Select Other");
    let rows = labels(&h);
    assert!(rows.len() >= 2, "{rows:?}");
    assert_eq!(&rows[..2], ["Line 1", "Line 2"], "the sketch's own curves come first");
    // Letting go of the hold neither selected nor dragged anything.
    assert!(h.app.session.selection.is_empty(), "{:?}", h.app.session.selection);
    assert_eq!(h.app.session.doc.to_json(), before);
    // Hovering a row lights it up in the viewport.
    h.step(&json!({"move": {"handle": "select_other:1"}})).unwrap();
    assert!(matches!(&h.app.viewport.hover, Some(crate::viewport::Hit::SketchCurve { id, .. }) if id == "l2"), "{:?}", h.app.viewport.hover);
    h.step(&json!({"click": {"handle": "select_other:1"}})).unwrap();
    assert!(!crate::select_other::is_open(&h.app));
    assert_eq!(curves(&h), ["l2"]);
    // Shift-picking from the list adds, like a Shift-click.
    h.step(&json!({"hold": at})).unwrap();
    h.step(&json!({"click": {"handle": "select_other:0"}, "shift": true})).unwrap();
    let mut got = curves(&h);
    got.sort();
    assert_eq!(got, ["l1", "l2"]);
}

/// #6396: a regular line drawn on part of a construction line is the one hovered and picked
/// first, whichever was drawn first; clicking again (or Select Other) still reaches the
/// construction line. A construction line clearly nearer the cursor still wins.
#[test]
fn a_regular_line_on_a_construction_line_is_picked_before_it() {
    for construction_first in [true, false] {
        let mut h = Harness::new();
        h.app.set_origin_shown(false);
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        let cons = json!({"points":[[0,10],[20,10]],"infer":false,"connect":false,"construction":true,"ids":["c"]});
        let line = json!({"points":[[5,10],[15,10]],"infer":false,"connect":false,"ids":["r"]});
        for p in if construction_first { [cons, line] } else { [line, cons] } {
            h.app.run("sketch.line", p).unwrap();
        }
        h.app.run("sketch.line", json!({"points":[[0,14],[20,14]],"infer":false,"connect":false,"construction":true,"ids":["near"]})).unwrap();
        h.app.cam.distance = 60.0;
        h.settle();
        // Away from the shared midpoint (10, 10), which is a pick of its own.
        let at = h.call("ui.at", json!({"sketch":[7,10]}))["result"].clone();
        h.step(&json!({"move": at})).unwrap();
        assert!(
            matches!(&h.app.viewport.hover, Some(crate::viewport::Hit::SketchCurve { id, .. }) if id == "r"),
            "construction first: {construction_first}: {:?}",
            h.app.viewport.hover
        );
        h.step(&json!({"click": at})).unwrap();
        assert_eq!(curves(&h), ["r"], "construction first: {construction_first}");
        h.frames(30);
        h.step(&json!({"click": at})).unwrap();
        assert_eq!(curves(&h), ["c"], "the next click reaches the construction line");
        // On the construction line alone, it is still the one picked.
        h.app.session.selection.clear();
        let on_near = h.call("ui.at", json!({"sketch":[7,14]}))["result"].clone();
        h.frames(30);
        h.step(&json!({"click": on_near})).unwrap();
        assert_eq!(curves(&h), ["near"]);
    }
}

#[test]
fn esc_and_a_click_elsewhere_close_the_list_without_selecting() {
    let (mut h, at) = two_lines();
    h.step(&json!({"hold": at})).unwrap();
    assert!(crate::select_other::is_open(&h.app));
    h.step(&json!({"key": "Escape"})).unwrap();
    assert!(!crate::select_other::is_open(&h.app));
    assert!(h.app.session.active_sketch.is_some(), "Esc only closed the list");
    h.step(&json!({"hold": at})).unwrap();
    h.step(&json!({"click": [at[0].as_f64().unwrap() + 200.0, at[1].as_f64().unwrap() + 150.0]})).unwrap();
    assert!(!crate::select_other::is_open(&h.app));
    assert!(h.app.session.selection.is_empty(), "{:?}", h.app.session.selection);
}

#[test]
fn clicking_again_on_the_same_spot_selects_the_next_thing_under_it() {
    let (mut h, at) = two_lines();
    h.step(&json!({"click": at})).unwrap();
    assert_eq!(curves(&h), ["l1"]);
    // A deliberate second click (not part of a double-click).
    h.frames(30);
    h.step(&json!({"click": at})).unwrap();
    assert_eq!(curves(&h), ["l2"]);
    h.frames(30);
    h.step(&json!({"click": at})).unwrap();
    assert_eq!(curves(&h), ["l1"], "it wraps around");
    // A click somewhere else starts over.
    let x = at[0].as_f64().unwrap();
    let y = at[1].as_f64().unwrap();
    h.frames(30);
    h.step(&json!({"click": [x + 40.0, y]})).unwrap();
    h.frames(30);
    h.step(&json!({"click": at})).unwrap();
    assert_eq!(curves(&h), ["l1"]);
}

/// A repeat click after the selection mode changed is a plain click in the new mode, not a step
/// through the old mode's list (#4255): two blocks one behind the other, Bodies then Faces & edges.
#[test]
fn a_changed_selection_mode_starts_the_cycle_over() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 20, "width": 10, "height": 20, "corner": [0, 0, 0], "body_name": "Front"})).unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 10, "height": 20, "corner": [0, 30, 0], "body_name": "Back"})).unwrap();
    h.call("ui.view", json!({"view": "front"}));
    h.call("ui.view", json!({"view": "fit"}));
    h.frames(2);
    let p = h.app.viewport.rect.unwrap().center();
    let at = json!([p.x, p.y]);
    h.call("ui.set", json!({"pickMode": "bodies"}));
    h.step(&json!({"click": at})).unwrap();
    assert_eq!(h.app.session.selection, [Sel::Body { name: "Front".into() }]);
    h.frames(30);
    h.call("ui.set", json!({"pickMode": "faces"}));
    h.step(&json!({"click": at})).unwrap();
    assert!(
        matches!(h.app.session.selection.as_slice(), [Sel::Face { body, .. }] if body == "Front"),
        "the front block's face, not the next row: {:?}",
        h.app.session.selection
    );
}

#[test]
fn a_double_click_does_not_cycle() {
    let (mut h, at) = two_lines();
    h.step(&json!({"click": at, "double": true})).unwrap();
    // The double-click's chain starts from the line under the cursor.
    assert!(curves(&h).contains(&"l1".to_string()), "{:?}", h.app.session.selection);
}

#[test]
fn the_viewport_menu_offers_select_other() {
    let (mut h, at) = two_lines();
    h.step(&json!({"click": at, "button": "right"})).unwrap();
    let menu = h.call("ui.menu", json!({}))["result"].clone();
    let items: Vec<&str> = menu["items"].as_array().into_iter().flatten().filter_map(|i| i["id"].as_str()).collect();
    assert!(items.contains(&"ui.selectOther"), "{items:?}");
    let r = h.call("ui.menuPick", json!({"item": "ui.selectOther"}));
    assert_eq!(r["ok"], true, "{r}");
    assert!(labels(&h).starts_with(&["Line 1".to_string(), "Line 2".to_string()]), "{:?}", labels(&h));
    // The control channel picks rows too.
    let r = h.call("ui.selectOther", json!({"pick": 1}));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(curves(&h), ["l2"]);
    // Over empty space there is nothing to offer.
    h.step(&json!({"click": [40, 400], "button": "right"})).unwrap();
    let menu = h.call("ui.menu", json!({}))["result"].clone();
    assert!(!menu["items"].as_array().into_iter().flatten().any(|i| i["id"] == "ui.selectOther"), "{menu}");
}

#[test]
fn overlapping_bodies_list_both_and_the_hidden_one_can_be_picked() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Inner"})).unwrap();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[5,5,5],"body_name":"Outer"})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.step(&json!({"hold": {"world": [7, 7, 15]}})).unwrap();
    let rows = labels(&h);
    assert!(rows.iter().any(|r| r == "Body · Outer") && rows.iter().any(|r| r == "Body · Inner"), "{rows:?}");
    let faces = rows.iter().filter(|r| r.starts_with("Face ")).count();
    assert_eq!(faces, 4, "the front and back face of each box: {rows:?}");
    let i = rows.iter().position(|r| r == "Body · Inner").unwrap();
    h.call("ui.selectOther", json!({"pick": i}));
    assert_eq!(h.app.session.selection, [Sel::Body { name: "Inner".into() }]);
}

/// Origin plane names (#6491): the list names an origin plane as the preferences do, and picking
/// it still selects the plane by its id.
#[test]
fn origin_planes_are_listed_by_the_names_the_preferences_give_them() {
    let mut h = Harness::new();
    h.call("ui.view", json!({"view":"top"}));
    h.settle();
    h.step(&json!({"hold": {"plane": "XY"}})).unwrap();
    assert!(labels(&h).iter().any(|r| r == "XY Plane"), "{:?}", labels(&h));
    h.step(&json!({"key": "Escape"})).unwrap();
    h.call("ui.prefs", json!({"origin_plane_names": "top_front_right"}));
    h.step(&json!({"hold": {"plane": "XY"}})).unwrap();
    let rows = labels(&h);
    let row = rows.iter().position(|r| r == "Top Plane").unwrap_or_else(|| panic!("{rows:?}"));
    assert!(!rows.iter().any(|r| r == "XY Plane"), "{rows:?}");
    h.step(&json!({"click": {"handle": format!("select_other:{row}")}})).unwrap();
    assert_eq!(h.app.session.selection, vec![Sel::Plane { name: "XY".into(), feature: None }]);
}

#[test]
fn long_names_stay_inside_the_popup_and_remain_available_on_hover() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.call("ui.resize", json!({"width":1000,"height":700}));
    // A body keeps its name without the space at the end.
    let name = "Long assembly component ".repeat(5).trim_end().to_string();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":name})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.step(&json!({"hold": {"world": [5, 5, 10]}})).unwrap();
    let label = format!("Body · {name}");
    let row = labels(&h).iter().position(|r| r == &label).unwrap();
    let mut output = h.ctx.run_ui(egui::RawInput { screen_rect: Some(h.ctx.content_rect()), focused: true, ..Default::default() }, |ui| {
        h.app.logic(ui.ctx());
        h.app.ui(ui);
    });
    output.textures_delta.clear();
    let text = output
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.job.text == label => Some(t),
            _ => None,
        })
        .expect("the body label is painted");
    let popup = crate::scenario::rect_of("select_other").unwrap();
    let text_rect = egui::Rect::from_min_size(text.pos, text.galley.size());
    assert!(popup.contains_rect(text_rect), "{text_rect:?} spills outside {popup:?}");
    assert!(h.ctx.content_rect().contains_rect(popup));
    assert!(text.galley.elided, "long names end in an ellipsis");

    h.step(&json!({"move": {"handle": format!("select_other:{row}")}})).unwrap();
    h.frames(90);
    assert!(h.widget(&label).is_some(), "the tooltip exposes the full label");
    h.step(&json!({"click": {"handle": format!("select_other:{row}")}})).unwrap();
    assert_eq!(h.app.session.selection, [Sel::Body { name }], "the shortened label still selects the original body");
}

#[test]
fn a_dialog_selection_input_takes_its_pick_from_the_list() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Block"})).unwrap();
    h.call("ui.view", json!({"view":"home"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.step(&json!({"start": "solid.fillet"})).unwrap();
    h.frames(2);
    h.step(&json!({"hold": {"world": [5, 0, 10]}})).unwrap();
    let rows = crate::select_other::describe(&h.app)["rows"].clone();
    let sels: Vec<&Value> = rows.as_array().into_iter().flatten().map(|r| &r["sel"]).collect();
    assert!(!sels.is_empty(), "{rows}");
    // The edge in front, then the face behind it; no bodies, which the fillet doesn't take.
    assert_eq!(sels[0]["type"], "edge", "{rows}");
    assert!(sels.iter().all(|s| s["type"] == "edge" || s["type"] == "face"), "only what the fillet's input accepts: {rows}");
    h.call("ui.selectOther", json!({"pick": 0}));
    let d = h.app.dialog.as_ref().expect("the fillet dialog stays open");
    assert!(d.inputs.iter().any(|i| i.items.iter().any(|x| matches!(x, Sel::Edge { .. }))), "{:?}", d.inputs);
    assert!(h.app.session.selection.is_empty(), "the pick went to the dialog, not the selection");
}

#[test]
fn rows_name_points_by_their_curves() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center":[10,10],"radius":3})).unwrap();
    h.app.cam.distance = 60.0;
    h.settle();
    let at = h.call("ui.at", json!({"sketch":[10,10]}))["result"].clone();
    h.call("ui.selectOther", json!({"x": at[0], "y": at[1]}));
    let rows = labels(&h);
    assert!(rows.iter().any(|r| r.starts_with("Point (") && r.contains("centre")), "{rows:?}");
}

#[test]
fn a_dense_spot_is_capped_per_kind_and_reports_the_total() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    // Thirty overlapping lines and their MID targets each exceed the per-kind cap.
    for _ in 0..30 {
        h.app.run("sketch.line", json!({"points":[[0,10],[20,10]],"infer":false,"connect":false})).unwrap();
    }
    h.app.cam.distance = 60.0;
    h.settle();
    let at = h.call("ui.at", json!({"sketch":[10,10]}))["result"].clone();
    h.step(&json!({"hold": at})).unwrap();
    assert!(crate::select_other::is_open(&h.app));
    let d = crate::select_other::describe(&h.app);
    let rows = d["rows"].as_array().expect("rows");
    let lines = rows.iter().filter(|r| r["label"].as_str().is_some_and(|l| l.starts_with("Line "))).count();
    assert_eq!(lines, 20, "at most 20 rows of one kind, nearest first: {rows:?}");
    let mids = rows.iter().filter(|r| r["sel"]["type"] == "sketch_midpoint").count();
    assert_eq!(mids, 20, "MID targets have the same per-kind bound");
    assert_eq!(rows[0]["label"], json!("MID · Line 1"), "the nearest point target leads");
    let total = d["total"].as_u64().expect("total");
    assert!(total >= 60, "the total counts every line and MID candidate, not just the rows: {total}");
    assert!((total as usize) < rows.len() + 30, "the list is truncated: {total} total, {} rows", rows.len());
}

#[test]
fn overlapping_midpoints_can_be_selected_individually_without_creating_points() {
    let (mut h, _) = two_lines();
    let at = h.call("ui.at", json!({"sketch":[10,10]}))["result"].clone();
    let before = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    h.step(&json!({"hold":at})).unwrap();
    assert!(labels(&h).starts_with(&["MID · Line 1".into(), "MID · Line 2".into(), "Line 1".into(), "Line 2".into()]));
    h.step(&json!({"click":{"handle":"select_other:1"}})).unwrap();
    assert_eq!(h.app.session.selection, vec![Sel::SketchMidpoint { id: "l2".into() }]);
    h.step(&json!({"hold":at})).unwrap();
    h.step(&json!({"click":{"handle":"select_other:0"},"shift":true})).unwrap();
    assert_eq!(h.app.session.selection, vec![Sel::SketchMidpoint { id: "l2".into() }, Sel::SketchMidpoint { id: "l1".into() }]);
    assert_eq!(h.app.session.doc.to_json(), before);
    assert_eq!(h.app.session.undo.len(), undo);
}

#[test]
fn select_other_opened_with_shift_adds_its_choice_to_the_selection() {
    // From the viewport menu, opened by a Shift right-click: the right-click's own pick doesn't
    // stay, and the choice adds without Shift still held.
    let (mut h, at_a, at_b) = two_lines_apart();
    h.step(&json!({"click": at_a})).unwrap();
    assert_eq!(curves(&h), ["l1"]);
    h.frames(30);
    h.step(&json!({"click": at_b, "button": "right", "shift": true})).unwrap();
    let r = h.call("ui.menuPick", json!({"item": "ui.selectOther"}));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(curves(&h), ["l1"], "opening the list put the selection back");
    let i = row_of(&h, "l2");
    h.step(&json!({"click": {"handle": format!("select_other:{i}")}})).unwrap();
    assert_eq!(sorted(curves(&h)), ["l1", "l2"]);
    // By press and hold with Shift.
    h.frames(30);
    h.step(&json!({"click": at_a})).unwrap();
    assert_eq!(curves(&h), ["l1"]);
    h.frames(30);
    h.step(&json!({"hold": at_b, "shift": true})).unwrap();
    assert!(crate::select_other::is_open(&h.app));
    let i = row_of(&h, "l2");
    h.step(&json!({"click": {"handle": format!("select_other:{i}")}})).unwrap();
    assert_eq!(sorted(curves(&h)), ["l1", "l2"]);
}

#[test]
fn a_click_picks_the_sketchs_own_curve_over_a_projected_one_under_it() {
    let OnProjected { mut h, a, b, projected, at_a, at_b, at_projected } = own_lines_on_a_projected_line();
    h.step(&json!({"move": at_a})).unwrap();
    assert_eq!(hovered_curve(&h).as_ref(), Some(&a), "the hover shows what a click picks");
    h.step(&json!({"click": at_a})).unwrap();
    assert_eq!(curves(&h), std::slice::from_ref(&a));
    h.frames(30);
    h.step(&json!({"click": at_b, "shift": true})).unwrap();
    assert_eq!(sorted(curves(&h)), sorted(vec![a.clone(), b.clone()]));
    // Where nothing of the sketch's own is, the projected line is picked.
    h.frames(30);
    h.step(&json!({"move": at_projected})).unwrap();
    assert_eq!(hovered_curve(&h).as_ref(), Some(&projected));
    h.step(&json!({"click": at_projected})).unwrap();
    assert_eq!(curves(&h), std::slice::from_ref(&projected));
    // Select Other lists the sketch's own line first, and the projected one under it.
    h.frames(30);
    h.step(&json!({"hold": at_a})).unwrap();
    assert!(row_of(&h, &a) < row_of(&h, &projected), "{:?}", labels(&h));
    h.step(&json!({"click": {"handle": format!("select_other:{}", row_of(&h, &projected))}})).unwrap();
    assert_eq!(curves(&h), [projected]);
}

/// While a sketch is being edited, a click inside the closed zone of ANOTHER sketch of the same
/// design must not select that zone: the zone keeps its pale tint instead of turning into a
/// solid blue shape (#16197).
#[test]
fn a_click_in_sketch_mode_does_not_select_the_closed_zone_of_another_sketch() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("sketch.create", json!({"plane":"XY","name":"Other"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,30]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let other = h.app.session.doc.find_feature("Other").unwrap().id;
    h.app.run("sketch.create", json!({"plane":"XY","name":"Editing"})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.step(&json!({"click":{"world":[20,15,0]}})).unwrap();
    assert!(
        !h.app.session.selection.contains(&Sel::Profile { sketch: other, index: 0 }),
        "a click in sketch mode must not select the closed zone of another sketch: {:?}",
        h.app.session.selection
    );
}

/// Three plates stacked along Z (made bottom, top, middle, so model order isn't depth order),
/// the top one smallest, held over the top plate's edge from above.
fn stacked_plates() -> Harness {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length":30,"width":30,"height":2,"corner":[-15,-15,0],"body_name":"Bottom"})).unwrap();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":2,"corner":[-5,-5,20],"body_name":"Top"})).unwrap();
    h.app.run("solid.box", json!({"length":20,"width":20,"height":2,"corner":[-10,-10,10],"body_name":"Middle"})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    h
}

#[test]
fn stacked_bodies_list_front_to_back_one_body_at_a_time() {
    let mut h = stacked_plates();
    h.step(&json!({"hold": {"world": [4.9, 0, 22]}})).unwrap();
    let rows = labels(&h);
    // Each row's body, in list order: one body at a time, the nearest first (#5345).
    let bodies: Vec<&str> = rows.iter().filter_map(|r| r.rsplit(" · ").next()).collect();
    let mut runs = bodies.clone();
    runs.dedup();
    assert_eq!(runs, ["Top", "Middle", "Bottom"], "front to back, each body's rows together: {rows:?}");
    // Within a body: the edge under the pointer, then its face, then the body itself.
    assert!(rows[0].starts_with("Edge ") && rows[0].ends_with("· Top"), "{rows:?}");
    for body in ["Top", "Middle", "Bottom"] {
        let mine: Vec<&String> = rows.iter().filter(|r| r.ends_with(&format!("· {body}"))).collect();
        assert!(mine.iter().any(|r| r.starts_with("Face ")), "{body}: {rows:?}");
        assert_eq!(mine.last().map(|r| r.as_str()), Some(format!("Body · {body}").as_str()), "{rows:?}");
    }
}

#[test]
fn an_edge_is_as_deep_as_its_point_under_the_pointer_not_its_middle() {
    let mut h = stacked_plates();
    h.call("ui.view", json!({"view":"iso"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.settle();
    // On the bottom plate's near top edge along Y (x = 15, y from -15 to 15), well off its middle.
    let under = cad_values::Vec3::new(15.0, 9.0, 2.0);
    let at = h.call("ui.at", json!({"world": [under.x, under.y, under.z]}))["result"].clone();
    let pos = egui::pos2(at[0].as_f64().unwrap() as f32, at[1].as_f64().unwrap() as f32);
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let hits = crate::viewport::pick_all(&h.app, &proj, pos);
    let edge = hits.iter().find(|x| matches!(x, crate::viewport::Hit::Edge { body, .. } if body == "Bottom")).expect("the edge");
    let (o, d) = proj.ray(pos);
    let st = crate::open_meshing::shown_world(&h.app);
    let index = st.bodies.iter().enumerate().map(|(i, b)| (b.name.as_str(), i)).collect();
    let t = super::hit_depth(&st, &index, o, d, edge).expect("a depth");
    let want = (under - o).dot(d);
    let mid = cad_values::Vec3::new(15.0, 0.0, 2.0);
    assert!((t - want).abs() < 0.5, "depth {t}, the point under the pointer {want}, its middle {}", (mid - o).dot(d));
}

/// The navigation bar's Orbit, Pan and Zoom: each one's slot and the mode it lights.
fn lit_modes() -> [(&'static str, crate::viewport::NavMode); 3] {
    use crate::viewport::NavMode;
    [("orbit", NavMode::Orbit), ("pan", NavMode::Pan), ("zoom", NavMode::Zoom)]
}

/// Screen point `at` moved by `d` points right and down.
fn offset(at: &Value, d: f64) -> Value {
    json!([at[0].as_f64().unwrap_or_default() + d, at[1].as_f64().unwrap_or_default() + d])
}

/// A mode lit in the navigation bar owns left drags, not a press held still: the hold opens
/// the list as it does with no mode lit, and a plain click still selects.
#[test]
fn holding_still_opens_the_list_while_a_navigation_mode_is_lit() {
    for (slot, mode) in lit_modes() {
        let (mut h, at) = two_lines();
        h.step(&json!({"click": {"handle": format!("nav:slot:{slot}")}})).unwrap();
        assert_eq!(h.app.viewport.nav, Some(mode), "{slot} is lit");
        let cam = h.app.cam;
        h.step(&json!({"hold": at})).unwrap();
        assert!(crate::select_other::is_open(&h.app), "a held press opens Select Other with {slot} lit");
        assert_eq!(h.app.cam, cam, "{slot}: holding still did not move the view");
        assert!(h.app.session.selection.is_empty(), "{slot}: {:?}", h.app.session.selection);
        h.step(&json!({"click": {"handle": "select_other:1"}})).unwrap();
        assert_eq!(curves(&h), ["l2"], "{slot}");
        h.app.session.selection.clear();
        h.step(&json!({"click": at})).unwrap();
        assert_eq!(curves(&h).len(), 1, "{slot}: a click still selects");
        assert_eq!(h.app.viewport.nav, Some(mode), "{slot} stays lit");
    }
}

/// A press held still on an arrow or the angle handle of the open tool is about that handle: no
/// list of what lies behind it, and no "Nothing to select here" (#45946). The pull works after it.
#[test]
fn a_press_held_still_on_a_tools_handle_lists_nothing() {
    for (handle, pull) in [("arrow", egui::vec2(0.0, -60.0)), ("taper", egui::vec2(60.0, 0.0))] {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [8, 6]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.call("ui.view", json!({"view": "iso"}));
        h.app.start("solid.extrude");
        h.settle();
        let at = crate::scenario::handle_at(handle).unwrap_or_else(|| panic!("no {handle}"));
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        h.step(&json!({"move": [at.x, at.y]})).unwrap();
        h.frames(2);
        let status = h.app.status.clone();
        h.app.synthetic.push(button(at, true));
        h.frames(60);
        assert!(!crate::select_other::is_open(&h.app), "{handle}: no list");
        assert_eq!(h.app.status, status, "{handle}: no message");
        let values = |h: &Harness| format!("{:?}", h.app.dialog.as_ref().unwrap().kind);
        let before = values(&h);
        let to = at + pull;
        h.app.synthetic.push(egui::Event::PointerMoved(to));
        h.frames(3);
        h.app.synthetic.push(button(to, false));
        h.frames(3);
        assert_ne!(values(&h), before, "{handle}: pulled after the hold");
    }
}

/// A press held still on a line keeps the line lit until the list opens, with Orbit, Pan or
/// Zoom lit as with none: the press is not navigating yet (#8864).
#[test]
fn a_press_held_still_keeps_the_highlight_while_a_navigation_mode_is_lit() {
    for slot in [None, Some("orbit"), Some("pan"), Some("zoom")] {
        let (mut h, at) = two_lines();
        if let Some(slot) = slot {
            h.step(&json!({"click": {"handle": format!("nav:slot:{slot}")}})).unwrap();
        }
        h.step(&json!({"move": at})).unwrap();
        h.frames(2);
        assert!(hovered_curve(&h).is_some(), "{slot:?}: the line under the pointer is lit");
        let pos = egui::pos2(at[0].as_f64().unwrap_or_default() as f32, at[1].as_f64().unwrap_or_default() as f32);
        let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        h.app.synthetic.push(button(true));
        h.frames(10);
        assert!(!crate::select_other::is_open(&h.app), "{slot:?}: not open yet");
        assert!(hovered_curve(&h).is_some(), "{slot:?}: still lit while the press is held");
        h.frames(40);
        assert!(crate::select_other::is_open(&h.app), "{slot:?}: the hold opened the list");
        h.app.synthetic.push(button(false));
        h.frames(2);
    }
}

/// A drag under a lit mode still moves the view and does not open the list, whether it starts
/// at once or after the press was held still for longer than egui waits to call it a drag.
#[test]
fn a_drag_under_a_lit_navigation_mode_moves_the_view_and_opens_nothing() {
    for (slot, _) in lit_modes() {
        let (mut h, at) = two_lines();
        h.step(&json!({"click": {"handle": format!("nav:slot:{slot}")}})).unwrap();
        let cam = h.app.cam;
        h.step(&json!({"drag": [at, offset(&at, 40.0)]})).unwrap();
        assert_ne!(h.app.cam, cam, "{slot}: the drag moved the view");
        assert!(!crate::select_other::is_open(&h.app), "{slot}: a drag does not open Select Other");
        assert!(h.app.session.selection.is_empty(), "{slot}: {:?}", h.app.session.selection);
    }
}

/// A preset's modifier chord is a gesture to navigate from the press on: Maya's Alt+left held
/// still on overlapping lines does not open the list, unlike a mode lit in the navigation bar.
#[test]
fn a_preset_chord_held_still_does_not_open_the_list() {
    let (mut h, at) = two_lines();
    h.app.preferences.navigation.nav = "maya".into();
    let (x, y) = (at[0].as_f64().unwrap_or_default(), at[1].as_f64().unwrap_or_default());
    h.call("ui.drag", json!({"x0": x, "y0": y, "x1": x, "y1": y, "steps": 1, "hold": 40, "alt": true}));
    h.settle();
    assert!(!crate::select_other::is_open(&h.app), "Maya Alt+left held still navigates, it does not open Select Other");
}

/// Once the list is open, the press it came from does not turn into a drag of the view at
/// egui's 0.8 s mark: the camera stays put under the open list while the pointer moves to a row.
#[test]
fn a_press_that_opened_the_list_does_not_move_the_view_when_it_moves_on() {
    for (slot, _) in lit_modes() {
        let (mut h, at) = two_lines();
        h.step(&json!({"click": {"handle": format!("nav:slot:{slot}")}})).unwrap();
        let cam = h.app.cam;
        let (x, y) = (at[0].as_f64().unwrap_or_default(), at[1].as_f64().unwrap_or_default());
        h.call("ui.drag", json!({"x0": x, "y0": y, "x1": x + 40.0, "y1": y + 40.0, "steps": 8, "hold": 60}));
        h.settle();
        assert!(crate::select_other::is_open(&h.app), "{slot}: the list stays open");
        assert_eq!(h.app.cam, cam, "{slot}: the view did not move under the open list");
    }
}

/// Zooming out does not make a click reach through the body. The pixel of the box's hidden far
/// corner is on the near +X face, so every distance picks something standing on that face —
/// the face, or one of its edges or corners once the box is small on screen — never the far
/// side behind it. The occlusion slack used to be cut from the camera's distance, so far
/// enough out the whole body fitted inside it.
#[test]
fn a_zoomed_out_click_picks_the_near_face_not_an_edge_through_the_body() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[-5,-5,-5]})).unwrap();
    for distance in [40.0, 300.0, 1000.0, 3000.0] {
        h.app.cam.distance = distance;
        h.settle();
        let at = h.at(&json!({"world": [0, 5, -5]})).unwrap();
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let hits = crate::viewport::pick(&h.app, &proj, egui::pos2(at[0] as f32, at[1] as f32));
        let first = hits.first().expect("the box is under the cursor");
        let point = match first {
            crate::viewport::Hit::Face { point, .. } | crate::viewport::Hit::Vertex { point, .. } => *point,
            crate::viewport::Hit::Edge { mid, .. } => *mid,
            other => panic!("at {distance} mm away the box is not picked: {other:?}"),
        };
        assert!(point.x > 4.9, "at {distance} mm away the pick is behind the near face: {first:?}");
    }
}

/// A small part on a large one is picked by its own size, not the assembly's: the 2 mm box's
/// far corner is 2 mm behind its near face, and a slack cut from the 200 mm plate (or from the
/// camera) reached straight through it — the kraken board's 2.54 mm connectors picked their far
/// side from 5 mm behind.
#[test]
fn a_small_body_on_a_large_one_is_not_picked_through() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length":200,"width":200,"height":10,"corner":[-100,-100,-10]})).unwrap();
    h.app.run("solid.box", json!({"length":2,"width":2,"height":2,"corner":[-1,-1,0]})).unwrap();
    for distance in [20.0, 100.0, 600.0] {
        h.app.cam.distance = distance;
        h.settle();
        // The small box's far bottom corner, whose pixel is on its near +X face.
        let at = h.at(&json!({"world": [0, 1, 0]})).unwrap();
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let hits = crate::viewport::pick(&h.app, &proj, egui::pos2(at[0] as f32, at[1] as f32));
        let first = hits.first().expect("the small box is under the cursor");
        let point = match first {
            crate::viewport::Hit::Face { point, .. } | crate::viewport::Hit::Vertex { point, .. } => *point,
            crate::viewport::Hit::Edge { mid, .. } => *mid,
            other => panic!("at {distance} mm away the small box is not picked: {other:?}"),
        };
        assert!(point.x > 0.9, "at {distance} mm away the pick is behind the near face: {first:?}");
    }
}

/// What a click and `view.pick` take at the pixel of a world point.
fn picked_at(h: &mut Harness, world: [f64; 3]) -> (Option<crate::viewport::Hit>, serde_json::Value) {
    let at = h.at(&json!({ "world": world })).unwrap();
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let first = crate::viewport::pick(&h.app, &proj, egui::pos2(at[0] as f32, at[1] as f32)).into_iter().next();
    let told = h.call("ui.pick", json!({"pixels": [[at[0], at[1]]], "frame": "window"}));
    assert_eq!(told["ok"], true, "{told}");
    (first, told["result"]["hits"][0].clone())
}

/// A long stud behind a thin panel (#37946). The slack is a share of the stud's length, 66 mm
/// here, and the panel is 28.5 mm thick: the stud's edges and corners were picked through it.
#[test]
fn a_long_body_is_not_picked_through_a_thin_flat_panel() {
    for fov in [0.0, 0.6] {
        let mut h = Harness::new();
        h.app.set_origin_shown(false);
        h.app.run("solid.box", json!({"corner":[0,0,0],"length":28.5,"width":1200,"height":5600,"body_name":"Panel"})).unwrap();
        h.app.run("solid.box", json!({"corner":[-145,600,45],"length":145,"width":45,"height":5510,"body_name":"Long stud"})).unwrap();
        h.app.run("solid.box", json!({"corner":[-145,300,45],"length":145,"width":45,"height":1000,"body_name":"Short stud"})).unwrap();
        h.app.cam.fov = fov;
        h.app.cam.yaw = -std::f64::consts::FRAC_PI_2;
        h.app.cam.pitch = 0.0;
        h.app.cam.target = Vec3::new(0.0, 600.0, 2800.0);
        h.app.cam.distance = 9000.0;
        h.settle();
        // The long stud's edge halfway up, its corner, and the short stud's edge.
        for world in [[0.0, 600.0, 2800.0], [0.0, 600.0, 45.0], [0.0, 300.0, 600.0]] {
            let (first, told) = picked_at(&mut h, world);
            let near_edge = world[2] == 45.0;
            match first {
                Some(crate::viewport::Hit::Face { body, point, .. }) => assert!(body == "Panel" && (point.x - 28.5).abs() < 1e-6, "{body} {point:?}"),
                // The corner is close to the panel's own bottom edge on screen.
                Some(crate::viewport::Hit::Edge { body, .. }) if near_edge => assert_eq!(body, "Panel"),
                other => panic!("fov {fov}, {world:?}: {other:?}"),
            }
            assert_eq!(told["body"], "Panel", "{told}");
            for part in ["edge", "vertex"] {
                // Only the panel's own front edge may be named, never one behind it.
                let x = told[part]["point"][0].as_f64();
                assert!(x.is_none_or(|x| (x - 28.5).abs() < 1e-6), "fov {fov}, {world:?}: {told}");
            }
        }
    }
}

/// An edge of the face under the pointer is picked from inside the face, also where the face is
/// seen so steeply that its far edge lies deeper than the point under the pointer.
#[test]
fn the_far_edge_of_a_steeply_seen_face_is_picked_from_inside_the_face() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"corner":[-50,-50,-10],"length":100,"width":100,"height":10,"body_name":"Plate"})).unwrap();
    h.app.cam.fov = 0.0;
    h.app.cam.yaw = -std::f64::consts::FRAC_PI_2;
    h.app.cam.target = Vec3::new(-50.0, 0.0, 0.0);
    h.app.cam.distance = 60.0;
    for pitch in [0.3, 0.6, 1.2] {
        h.app.cam.pitch = pitch;
        h.settle();
        let at = h.at(&json!({"world": [-50, 0, 0]})).unwrap();
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        // Three points below the edge on screen: on the top face, in front of the edge.
        let hits = crate::viewport::pick(&h.app, &proj, egui::pos2(at[0] as f32, at[1] as f32 + 3.0));
        assert!(
            matches!(hits.first(), Some(crate::viewport::Hit::Edge { mid, .. }) if (mid.x + 50.0).abs() < 1e-6 && mid.z.abs() < 1e-6),
            "pitch {pitch}: {:?}",
            hits.first()
        );
    }
}

/// The cut face of a section hides what is behind it as a flat face does.
#[test]
fn a_long_body_is_not_picked_through_a_thin_cut_part() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"corner":[0,0,0],"length":60,"width":1200,"height":5600,"body_name":"Panel"})).unwrap();
    h.app.run("solid.box", json!({"corner":[-145,600,45],"length":145,"width":45,"height":5510,"body_name":"Long stud"})).unwrap();
    h.call("engine.execute", json!({"command": "inspect.section", "params": {"plane": {"origin": [30, 0, 0], "normal": [1, 0, 0]}}}));
    h.app.cam.fov = 0.0;
    h.app.cam.yaw = -std::f64::consts::FRAC_PI_2;
    h.app.cam.pitch = 0.0;
    h.app.cam.target = Vec3::new(0.0, 600.0, 2800.0);
    h.app.cam.distance = 9000.0;
    h.settle();
    let (first, told) = picked_at(&mut h, [0.0, 600.0, 2800.0]);
    assert!(!matches!(&first, Some(crate::viewport::Hit::Edge { .. } | crate::viewport::Hit::Vertex { .. })), "{first:?}");
    assert_eq!(told["section_cap"], true, "{told}");
    assert!(told["edge"].is_null() && told["vertex"].is_null(), "{told}");
}

#[test]
fn a_curve_from_intersect_is_labelled_intersected_and_one_from_project_projected() {
    use solidcraft_engine::sketch::LinkKind;
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":40,"width":10,"height":10,"body_name":"Block"})).unwrap();
    let label = |h: &Harness, kind: LinkKind| {
        let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
        let c = sk.curves.iter().find(|c| c.link.as_deref().and_then(|l| sk.link(l)).is_some_and(|l| l.kind == kind)).unwrap();
        crate::select_other::curve_label(sk, &c.id)
    };
    h.app.run("sketch.create", json!({"plane":"XY","offset":5,"project_edges":false})).unwrap();
    h.app.run("sketch.intersect", json!({"refs":[{"body":"Block"}]})).unwrap();
    assert!(label(&h, LinkKind::Intersect).ends_with("(intersected)"));
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","offset":20,"project_edges":false})).unwrap();
    h.app.run("sketch.project", json!({"refs":[{"body":"Block"}]})).unwrap();
    assert!(label(&h, LinkKind::Project).ends_with("(projected)"));
}
#[test]
fn long_press_picks_hidden_profiles_behind_a_body_without_revealing_them() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("sketch.create", json!({"plane":"XY","name":"Buried profile"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[10,10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let sketch = h.app.session.doc.find_feature("Buried profile").unwrap().id;
    h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"corner":[-5,-5,1],"body_name":"Cover"})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.app.session.visibility.hidden_sketches.push(sketch);
    h.app.start("solid.extrude");
    h.app.dialog.as_mut().unwrap().inputs[0].items.clear();
    h.settle();
    assert_eq!(h.call("ui.prefs", json!({}))["result"]["select_other_hidden"], true);
    assert_eq!(h.call("ui.prefs", json!({"select_other_hidden":false}))["ok"], true);
    h.step(&json!({"hold":{"world":[5,5,0]}})).unwrap();
    assert!(!h.app.viewport.select_other.popup.as_ref().unwrap().rows.iter().any(|r| matches!(r.sel, Sel::Profile { .. })));
    h.call("ui.selectOther", json!({"close":true}));
    assert_eq!(h.call("ui.prefs", json!({"select_other_hidden":true}))["ok"], true);
    let before = h.app.session.visibility.hidden_sketches.clone();
    h.step(&json!({"hold":{"world":[5,5,0]}})).unwrap();
    let popup = h.app.viewport.select_other.popup.as_ref().unwrap();
    let row = popup.rows.iter().position(|r| r.sel == Sel::Profile { sketch, index: 0 }).unwrap();
    h.call("ui.selectOther", json!({"pick":row}));
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, [Sel::Profile { sketch, index: 0 }]);
    assert_eq!(h.app.session.visibility.hidden_sketches, before);
    assert!(!crate::viewport::visible_sketches(&h.app).contains(&sketch));
    assert!(h.app.session.selection.is_empty());
}

/// #24208: Show Hidden Body Under Cursor has no key until one is given. Bound, its key shows the
/// hidden body under the cursor, though a shown body covers it; away from it, the status bar
/// says there is none and nothing changes.
#[test]
fn a_key_shows_the_hidden_body_under_the_cursor() {
    const ID: &str = "browser.show_hidden_at";
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    assert_eq!(crate::keymap::effective(&h.app, ID), None, "unbound by default");
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Hidden"})).unwrap();
    h.app.run("solid.box", json!({"length":30,"width":30,"height":10,"corner":[-10,-10,20],"body_name":"Cover"})).unwrap();
    h.app.run("browser.visibility", json!({"visible": false, "items": ["Hidden"]})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    let r = h.call("ui.shortcut", json!({"command": ID, "key": "Shift+H"}));
    assert_eq!(r["ok"], true, "{r}");
    // Beside the hidden box, over the cover only: nothing to show.
    h.step(&json!({"move": {"world": [15, 15, 30]}})).unwrap();
    h.call("ui.key", json!({"key":"H", "shift":true}));
    assert_eq!(h.app.session.visibility.hidden_bodies, ["Hidden"]);
    assert!(
        h.app.status.as_ref().is_some_and(|(text, _, error)| *error && text.starts_with("Show Hidden Body Under Cursor: no hidden body")),
        "{:?}",
        h.app.status
    );
    // Over it: shown, one undo step.
    h.step(&json!({"move": {"world": [5, 5, 30]}})).unwrap();
    h.call("ui.key", json!({"key":"H", "shift":true}));
    assert!(h.app.session.visibility.hidden_bodies.is_empty());
    h.call("ui.key", json!({"key":"Z", "cmd":true}));
    assert_eq!(h.app.session.visibility.hidden_bodies, ["Hidden"]);
}

/// #24280: a sketch profile behind a body, hovered in the list, is drawn over the body (an x-ray
/// fill, as a hovered face behind it is), so the user sees what the row would pick.
#[test]
fn a_profile_behind_a_body_is_lit_through_it_while_its_row_is_hovered() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("sketch.create", json!({"plane":"XY","name":"Under"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center":[0,0],"radius":8})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let sketch = h.app.session.doc.find_feature("Under").unwrap().id;
    h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"corner":[-10,-10,1],"body_name":"Cover"})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.settle();
    assert!(crate::viewport::build_highlight(&h.app).merged().xray.is_empty(), "nothing is drawn through the body yet");
    h.step(&json!({"hold":{"world":[2,2,0]}})).unwrap();
    let popup = h.app.viewport.select_other.popup.as_ref().unwrap();
    let row = popup.rows.iter().position(|r| r.sel == Sel::Profile { sketch, index: 0 }).expect("the profile is listed");
    h.step(&json!({"move":{"handle":format!("select_other:{row}")}})).unwrap();
    assert_eq!(super::hovered_profile(&h.app), Some((sketch, 0)));
    assert!(!crate::viewport::build_highlight(&h.app).merged().xray.is_empty(), "the hovered profile shows through the body");
    let other = h.app.viewport.select_other.popup.as_ref().unwrap().rows.iter().position(|r| matches!(r.sel, Sel::Face { .. })).unwrap();
    h.step(&json!({"move":{"handle":format!("select_other:{other}")}})).unwrap();
    assert_eq!(super::hovered_profile(&h.app), None, "a face row is not a profile");
}

#[test]
fn see_through_includes_hidden_bodies_and_occluded_edges_but_normal_picks_do_not() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Hidden"})).unwrap();
    h.app.run("solid.box", json!({"length":30,"width":30,"height":10,"corner":[-10,-10,20],"body_name":"Cover"})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    let point = h.at(&json!({"world":[5,0,10]})).unwrap();
    let pos = egui::pos2(point[0] as f32, point[1] as f32);
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let edge = |hit: &crate::viewport::Hit| matches!(hit, crate::viewport::Hit::Edge { body, .. } if body == "Hidden");
    assert!(crate::viewport::pick_through(&h.app, &proj, pos).iter().any(edge));
    assert!(!crate::viewport::pick_all(&h.app, &proj, pos).iter().any(edge));
    h.app.session.visibility.hidden_bodies.push("Hidden".into());
    let hidden = h.app.session.visibility.hidden_bodies.clone();
    h.call("ui.prefs", json!({"select_other_hidden":false}));
    h.call("ui.selectOther", json!({"x":pos.x,"y":pos.y}));
    assert!(!h.app.viewport.select_other.popup.as_ref().unwrap().rows.iter().any(|r| r.sel == Sel::Body { name: "Hidden".into() }));
    h.call("ui.selectOther", json!({"close":true}));
    h.call("ui.prefs", json!({"select_other_hidden":true}));
    h.call("ui.selectOther", json!({"x":pos.x,"y":pos.y}));
    let i = h.app.viewport.select_other.popup.as_ref().unwrap().rows.iter().position(|r| r.sel == Sel::Body { name: "Hidden".into() }).unwrap();
    h.call("ui.selectOther", json!({"pick":i}));
    assert_eq!(h.app.session.selection, [Sel::Body { name: "Hidden".into() }]);
    assert_eq!(h.app.session.visibility.hidden_bodies, hidden);
    assert!(
        !crate::viewport::pick_all(&h.app, &proj, pos).iter().any(|hit| matches!(hit, crate::viewport::Hit::Face { body, .. } if body == "Hidden"))
    );
}

#[test]
fn hold_inside_extrude_reaches_both_ends_of_an_enclosed_cavity() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"corner":[-15,-12,0],"length":30,"width":24,"height":12,"body_name":"Housing"})).unwrap();
    h.app.run("solid.cylinder", json!({"base":[3,2,3],"radius":5,"height":6,"operation":"cut","targets":["Housing"]})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.app.start("solid.extrude");
    h.settle();
    let at = h.at(&json!({"world":[3,2,9]})).unwrap();
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let pos = egui::pos2(at[0] as f32, at[1] as f32);
    let face_rows = |rows: &[super::Row]| {
        rows.iter()
            .enumerate()
            .filter_map(|(i, row)| match &row.sel {
                Sel::Face { body, index, point } if body == "Housing" => Some((i, *index, point.z)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let visible = face_rows(&super::rows_capped(&h.app, &proj, pos, false).0);
    assert_eq!(visible.len(), 1);
    assert!((visible[0].2 - 12.0).abs() < 1e-6);

    h.step(&json!({"hold":at})).unwrap();
    let rows = face_rows(&h.app.viewport.select_other.popup.as_ref().unwrap().rows);
    assert_eq!(rows.len(), 4, "one row per crossing face: {rows:?}");
    for ((_, _, z), expected) in rows.iter().zip([12.0, 9.0, 3.0, 0.0]) {
        assert!((z - expected).abs() < 1e-6);
    }
    for &(row, index, _) in &rows[1..3] {
        h.step(&json!({"move":{"handle":format!("select_other:{row}")}})).unwrap();
        assert_eq!(super::hovered_face(&h.app), Some(("Housing", index)));
        assert!(!crate::viewport::build_highlight(&h.app).merged().xray.is_empty());
    }
    h.step(&json!({"click":{"handle":format!("select_other:{}", rows[2].0)}})).unwrap();
    assert_eq!(super::hovered_face(&h.app), None);
    let dialog = h.app.dialog.as_mut().unwrap();
    assert!(matches!(dialog.inputs[0].items.as_slice(), [Sel::Face { index, .. }] if *index == rows[2].1));
    let crate::dialogs::Kind::Extrude { operation, distance, .. } = &mut dialog.kind else { panic!("expected Extrude") };
    *operation = 0; // New Body
    *distance = "1".into();
    let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    h.app.dialog = None;
    for (command, params) in commands {
        h.app.run(&command, params).unwrap();
    }
    let world = h.app.session.world_state().unwrap();
    assert_eq!(world.bodies.len(), 2);
    let disk = &world.bodies.iter().find(|b| b.name != "Housing").unwrap().body;
    let bounds = disk.exact_bounds().unwrap();
    assert!((bounds.min.z - 3.0).abs() < 1e-6 && (bounds.max.z - 4.0).abs() < 1e-6);
    let volume = solidcraft_engine::kernel::measure(disk).unwrap().volume;
    assert!((volume - 25.0 * std::f64::consts::PI).abs() < 1e-5);
}

#[test]
fn a_long_click_on_stacked_profiles_shows_all_eight_rows_and_none_beside_them() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    let mut sketches = Vec::new();
    for i in 0..8 {
        h.app.run("sketch.create", json!({"plane":"XY","name":format!("Layer{i}")})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[10,10]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        sketches.push(h.app.session.doc.find_feature(&format!("Layer{i}")).unwrap().id);
    }
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.app.session.visibility.hidden_sketches = sketches.clone();
    h.app.start("solid.extrude");
    h.app.dialog.as_mut().unwrap().inputs[0].items.clear();
    h.settle();
    let at = h.at(&json!({"world":[10,5,0]})).unwrap();
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    // Three points outside the rectangles' right side: nothing under the mouse (owner, 12-09).
    let outside = egui::pos2(at[0] as f32 + 3.0, at[1] as f32);
    assert!(!super::rows(&h.app, &proj, outside).iter().any(|r| matches!(r.sel, Sel::Profile { .. })), "a profile beside the pointer");
    let pos = egui::pos2(at[0] as f32 - 3.0, at[1] as f32);
    h.step(&json!({"hold":[pos.x,pos.y]})).unwrap();
    assert_eq!(h.app.viewport.select_other.popup.as_ref().unwrap().rows.len(), 8);
    h.frames(3);
    if let Ok(dir) = std::env::var("SOLIDCRAFT_SELECT_OTHER_EVIDENCE") {
        let ctx = crate::fonts::test_context();
        let mut textures = std::collections::HashMap::new();
        let mut last = None;
        for _ in 0..4 {
            let output = ctx.run_ui(
                egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0))), ..Default::default() },
                |ui| super::show(&mut h.app, ui.ctx()),
            );
            crate::ui_kit::test_textures_update(&mut textures, &output.textures_delta);
            last = Some(output);
        }
        let output = last.unwrap();
        let rect = crate::scenario::rect_of("select_other").unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        crate::ui_kit::test_raster(&ctx, output.shapes, output.pixels_per_point, rect.expand(4.0), &textures)
            .save(std::path::Path::new(&dir).join("select-other.png"))
            .unwrap();
        h.frames(4);
    }
    let rect = crate::scenario::rect_of("select_other").unwrap();
    let tokens = solidcraft_theme::Tokens::get();
    assert!(rect.height() > 8.0 * (tokens.control_height + tokens.space_2), "all eight shared rows plus header: {rect:?}");
    for i in 0..8 {
        assert!(rect.contains(crate::scenario::handle_at(&format!("select_other:{i}")).unwrap()), "row {i}: {rect:?}");
    }
    h.step(&json!({"click":{"handle":"select_other:7"}})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, [Sel::Profile { sketch: sketches[7], index: 0 }]);
    h.app.session.visibility.hidden_sketches.clear();
    h.call("ui.prefs", json!({"select_other_hidden":false}));
    assert!(!super::rows(&h.app, &proj, outside).iter().any(|r| matches!(r.sel, Sel::Profile { .. })), "nor in the visible-only list");
    h.call("ui.prefs", json!({"select_other_hidden":true}));
    assert_eq!(super::rows(&h.app, &proj, pos).iter().filter(|r| matches!(r.sel, Sel::Profile { .. })).count(), 8);
    h.app.session.visibility.hidden_sketches = sketches.clone();
}

#[test]
fn see_through_control_rejects_out_of_range_coordinates() {
    let mut h = Harness::new();
    h.settle();
    for x in [1e300, -1e300, 1e7] {
        let reply = h.call("ui.selectOther", json!({"x":x,"y":10}));
        assert_eq!(reply["ok"], false, "{reply}");
    }
}

#[test]
fn popup_uses_window_height_and_flips_above_the_pointer() {
    for (count, y, height) in [(20, 100.0, 1000), (20, 900.0, 1000), (20, 500.0, 1000), (60, 500.0, 1000), (20, 240.0, 480)] {
        let (mut h, at) = two_lines();
        h.step(&json!({"hold":at})).unwrap();
        let popup = h.app.viewport.select_other.popup.as_mut().unwrap();
        popup.rows = vec![popup.rows[0].clone(); count];
        popup.total = count;
        popup.at.y = y;
        h.call("ui.resize", json!({"width":1600,"height":height}));
        h.frames(4);
        let rect = crate::scenario::rect_of("select_other").unwrap();
        assert!(h.ctx.content_rect().contains_rect(rect), "{count} rows: {rect:?}");
        if count == 20 && height == 1000 {
            assert!(rect.height() > 360.0, "large window shows more than the old fixed cap: {rect:?}");
            assert!(rect.contains(crate::scenario::handle_at("select_other:19").unwrap()), "last row fits: {rect:?}");
            if y > 500.0 {
                assert!(rect.bottom() <= y, "opens above the pointer: {rect:?}");
            } else if y < 500.0 {
                assert!(rect.top() >= y, "opens at or below the pointer: {rect:?}");
            }
        } else {
            assert!(!rect.contains(crate::scenario::handle_at(&format!("select_other:{}", count - 1)).unwrap()), "overflow needs scrolling");
            h.app.synthetic.push(egui::Event::PointerMoved(rect.center()));
            h.app.synthetic.push(egui::Event::MouseWheel {
                source: egui::MouseWheelSource::Unknown,
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -2000.0),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
            });
            h.frames(40);
            assert!(rect.contains(crate::scenario::handle_at(&format!("select_other:{}", count - 1)).unwrap()), "can scroll to the last row");
        }
    }
}

#[test]
fn hidden_selection_preference_is_saved_and_older_settings_get_the_new_default() {
    let prefs: crate::prefs::Prefs = serde_json::from_value(json!({})).unwrap();
    assert_eq!(serde_json::to_value(&prefs).unwrap()["select_other_hidden"], true);
    let prefs: crate::prefs::Prefs = serde_json::from_value(json!({"select_other_hidden":false})).unwrap();
    assert_eq!(serde_json::to_value(&prefs).unwrap()["select_other_hidden"], false);
}

#[test]
fn hidden_selection_preference_can_be_changed_and_cancelled_in_preferences() {
    let mut h = Harness::new();
    h.call("ui.prefs", json!({"open":"Sketch & selection"}));
    crate::prefs::reveal_preference(&mut h, "prefs:select_other_hidden");
    h.step(&json!({"click":{"handle":"prefs:select_other_hidden"}})).unwrap();
    assert_eq!(h.call("ui.prefs", json!({}))["result"]["select_other_hidden"], false);
    h.call("ui.prefs", json!({"button":"cancel"}));
    assert_eq!(h.call("ui.prefs", json!({}))["result"]["select_other_hidden"], true);
}

#[test]
fn changing_hidden_selection_or_opening_an_empty_point_clears_the_old_list() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Hidden"})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    let at = h.at(&json!({"world":[5,5,10]})).unwrap();
    let point = json!({"x":at[0],"y":at[1]});
    h.app.session.selection.clear();
    h.app.session.visibility.hidden_bodies.push("Hidden".into());
    h.call("ui.selectOther", point.clone());
    assert!(super::is_open(&h.app));
    h.call("ui.prefs", json!({"select_other_hidden":false}));
    assert!(!super::is_open(&h.app), "old hidden rows close when the preference changes");
    assert_eq!(h.call("ui.selectOther", point.clone())["result"]["open"], false);
    assert_eq!(h.call("ui.selectOther", json!({"pick":0}))["ok"], false);
    assert!(h.app.session.selection.is_empty());
    h.call("ui.prefs", json!({"select_other_hidden":true}));
    h.call("ui.selectOther", point.clone());
    h.app.preferences.select_other_hidden = false;
    h.frames(2);
    assert!(!super::is_open(&h.app), "direct preference changes also close stale rows");
    h.app.session.visibility.hidden_bodies.clear();
    h.call("ui.selectOther", point);
    assert!(super::is_open(&h.app));
    let rect = h.app.viewport.rect.unwrap();
    assert_eq!(h.call("ui.selectOther", json!({"x":rect.left()+20.0,"y":rect.top()+20.0}))["result"]["open"], false);
    assert!(!super::is_open(&h.app), "an empty point cannot keep the preceding list");
}

/// A separate cover blocks the target edge at every point along it.
fn covered_edge() -> (Harness, egui::Pos2) {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Target"})).unwrap();
    h.app.run("solid.box", json!({"length":30,"width":30,"height":10,"corner":[-10,-10,20],"body_name":"Cover"})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    let at = h.at(&json!({"world":[5,0,10]})).unwrap();
    (h, egui::pos2(at[0] as f32, at[1] as f32))
}

/// #42042: Selection distance is how near the pointer must be to an edge or a sketch curve, and corners, points and
/// axes follow it in proportion. The highlight under the pointer and the click agree at every setting, a change of the
/// setting counts at once, with the pointer where it was, and of two lines in reach the nearer one is taken.
#[test]
fn the_selection_distance_decides_how_near_a_pick_must_be() {
    use crate::viewport::{Hit, pick, pick_cached, projection};
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Left"})).unwrap();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[10.5,0,0],"body_name":"Right"})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    let proj = projection(&h.app, h.app.viewport.rect.unwrap());
    let screen = |x: f64, y: f64, z: f64| proj.to_screen(cad_values::Vec3::new(x, y, z)).unwrap();
    // Away from the model: left of the Left box, beside the middle of its side, and off its corner.
    let (side, corner) = (screen(0.0, 5.0, 10.0), screen(0.0, 0.0, 10.0));
    let hits = |h: &mut Harness, distance: f32, at: egui::Pos2| -> Vec<Hit> {
        h.app.preferences.selection_distance = distance;
        let hover = pick_cached(&mut h.app, &proj, at);
        assert_eq!(format!("{hover:?}"), format!("{:?}", pick(&h.app, &proj, at)), "the highlight is what a click takes, at {distance}");
        hover
    };
    assert_eq!(crate::prefs::Prefs::default().selection_distance, 6.0);
    let edge = |hits: &[Hit]| hits.iter().any(|hit| matches!(hit, Hit::Edge { .. }));
    let vertex = |hits: &[Hit]| hits.iter().any(|hit| matches!(hit, Hit::Vertex { .. }));
    for distance in [1.0, 2.0, 6.0, 12.0, 20.0_f32] {
        let mut off = |pixels: f32| edge(&hits(&mut h, distance, side - egui::vec2(pixels, 0.0)));
        assert_eq!((off(distance - 0.4), off(distance + 0.4)), (true, false), "an edge at {distance} pixels");
        // A corner reaches 7 pixels where an edge reaches 6.
        let reach = distance * 7.0 / 6.0;
        let mut off = |pixels: f32| vertex(&hits(&mut h, distance, corner - egui::vec2(pixels, 0.0)));
        assert_eq!((off(reach - 0.4), off(reach + 0.4)), (true, false), "a corner at {distance} pixels");
    }
    // The pointer stays, the setting changes: 6 reaches the edge 5 pixels off, 2 does not.
    let near = side - egui::vec2(5.0, 0.0);
    assert!(edge(&hits(&mut h, 6.0, near)) && !edge(&hits(&mut h, 2.0, near)) && edge(&hits(&mut h, 6.0, near)));

    // Between the two boxes, nearer the Right one: that one, however far the setting reaches.
    let (left, right) = (screen(10.0, 5.0, 10.0), screen(10.5, 5.0, 10.0));
    let between = left + (right - left) * 0.9;
    for distance in [6.0, 20.0] {
        let first = hits(&mut h, distance, between).into_iter().find(|hit| matches!(hit, Hit::Edge { .. }));
        assert!(matches!(&first, Some(Hit::Edge { body, .. }) if body == "Right"), "{distance}: {first:?}");
    }

    // A line and a point of the open sketch: what is being edited reaches 2 further at 6, as before.
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[-30,-20],[-10,-20]],"infer":false,"connect":false})).unwrap();
    h.frames(2);
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.frames(1);
    assert!(crate::sketch_view::active_sketch(&h.app).is_some(), "the sketch is the one edited in the view");
    let proj = projection(&h.app, h.app.viewport.rect.unwrap());
    let line = proj.to_screen(cad_values::Vec3::new(-20.0, -20.0, 0.0)).unwrap();
    let hits = |h: &mut Harness, distance: f32, at: egui::Pos2| -> Vec<Hit> {
        h.app.preferences.selection_distance = distance;
        pick(&h.app, &proj, at)
    };
    let curve = |hits: &[Hit]| hits.iter().any(|hit| matches!(hit, Hit::SketchCurve { .. }));
    for (distance, reach) in [(1.5, 2.0), (6.0, 8.0), (12.0, 16.0_f32)] {
        let mut off = |pixels: f32| curve(&hits(&mut h, distance, line + egui::vec2(0.0, pixels)));
        assert_eq!((off(reach - 0.4), off(reach + 0.4)), (true, false), "a sketch line at {distance} pixels");
    }

    // The setting is kept, and one out of range is refused or, in a saved file, the usual one.
    assert_eq!(h.call("ui.prefs", json!({"selection_distance": 3.0}))["ok"], true);
    assert_eq!(h.app.preferences.selection_distance, 3.0);
    for wrong in [0.0, 0.5, 21.0, -6.0] {
        assert_eq!(h.call("ui.prefs", json!({"selection_distance": wrong}))["ok"], false, "{wrong}");
    }
    assert_eq!(h.app.preferences.selection_distance, 3.0);
}

/// #42042: what the sketch tools and windows look for on their own follows the setting as the picks
/// do: a corner to round, the preview handle of a spline, and the middle of a line or an edge.
#[test]
fn what_sketch_tools_pick_on_their_own_follows_the_selection_distance() {
    use crate::viewport::projection;
    let sketched = |command: &str, params: Value| {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.set_origin_shown(false);
        h.app.run("solid.box", json!({"length":40,"width":40,"height":10,"corner":[0,-60,-10],"body_name":"Plate"})).unwrap();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        let id = h.app.run(command, params).unwrap()["curves"][0].as_str().unwrap().to_owned();
        h.app.run("sketch.options", json!({"snap":false,"show_dimensions":false,"show_constraints":false})).unwrap();
        h.call("ui.view", json!({"view":"top"}));
        h.call("ui.view", json!({"view":"fit"}));
        h.frames(2);
        (h, id)
    };
    let at = |h: &Harness, x: f64, y: f64| {
        let proj = projection(&h.app, h.app.viewport.rect.unwrap());
        (proj, proj.to_screen(Vec3::new(x, y, 0.0)).unwrap())
    };
    for distance in [1.0, 6.0, 12.0, 20.0_f32] {
        // Each reaches 8 pixels where an edge reaches 6.
        let inside = |what: &str, near: &mut dyn FnMut(f32) -> bool| {
            let reach = distance * 8.0 / 6.0;
            assert_eq!([reach - 0.3, reach + 0.3].map(near), [true, false], "{what} at {distance} pixels");
        };
        let (mut h, _) = sketched("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,30]}));
        h.app.preferences.selection_distance = distance;
        h.step(&json!({"start":"sketch.fillet"})).unwrap();
        let (proj, corner) = at(&h, 40.0, 0.0);
        inside("a corner", &mut |px| crate::sketch_modify_ui::corner_hit(&h.app, &proj, corner + egui::vec2(px, 0.0)).is_some());

        let (mut h, spline) = sketched("sketch.spline.fit_point", json!({"points":[[0,0],[20,0],[40,0]]}));
        h.app.preferences.selection_distance = distance;
        h.app.session.selection = vec![Sel::SketchCurve { id: spline, sketch: None }];
        h.frames(2);
        let (proj, line) = at(&h, 1.0, 0.0);
        inside("a handle", &mut |px| crate::viewport::preview_handle_line_at(&h.app, None, &proj, line + egui::vec2(0.0, px)).is_some());

        // Coincident takes the middle there, and the whole line or edge farther along.
        for (what, y) in [("a line's middle", 0.0), ("an edge's middle", -20.0)] {
            inside(what, &mut |px| {
                let (mut h, _) = sketched("sketch.line", json!({"points":[[0,0],[40,0]],"connect":false,"infer":false}));
                h.app.preferences.selection_distance = distance;
                h.app.start("sketch.constraint.coincident");
                let (_, middle) = at(&h, 20.0, y);
                h.step(&json!({"click":[middle.x + px, middle.y]})).unwrap();
                let picks = h.app.tool.as_ref().unwrap().picks.clone();
                assert_eq!(picks.len(), 1, "{what} at {distance}, {px} pixels off");
                picks[0].contains("midpoint")
            });
        }
    }
}

#[test]
fn hidden_edge_mode_is_scoped_and_invalidates_hover_without_pointer_motion() {
    use crate::viewport::{Hit, pick_all, pick_cached, projection};
    let (mut h, pos) = covered_edge();
    let proj = projection(&h.app, h.app.viewport.rect.unwrap());
    let target = |hit: &Hit| matches!(hit, Hit::Edge { body, .. } if body == "Target");
    h.app.ui.visual_style = 3;
    assert!(!pick_cached(&mut h.app, &proj, pos).iter().any(target));
    assert_eq!(h.call("ui.prefs", json!({"select_hidden_edges":true}))["ok"], true);
    assert!(pick_cached(&mut h.app, &proj, pos).iter().any(target));
    assert!(pick_all(&h.app, &proj, pos).iter().any(target));
    for style in [0, 1, 2, 3] {
        h.app.ui.visual_style = style;
        assert!(pick_cached(&mut h.app, &proj, pos).iter().any(target), "style {style}");
    }
    h.app.session.visibility.hidden_bodies.push("Target".into());
    assert!(!pick_cached(&mut h.app, &proj, pos).iter().any(target));
    h.app.session.visibility.hidden_bodies.clear();
    // The section removes the target entirely: even hidden-edge mode must exclude it.
    h.app.session.section =
        vec![solidcraft_engine::SectionPlane { id: 1, origin: cad_values::Vec3::new(0.0, 0.0, -5.0), normal: cad_values::Vec3::Z }];
    assert!(!pick_all(&h.app, &proj, pos).iter().any(target));
    h.app.session.section = Vec::new();
    h.call("ui.prefs", json!({"select_hidden_edges":false}));
    assert!(!pick_cached(&mut h.app, &proj, pos).iter().any(target));
}

#[test]
fn edges_are_picked_through_faces_in_every_display_style_when_the_preference_is_on() {
    use crate::viewport::{Hit, pick_all, pick_cached, projection};
    let (mut h, pos) = covered_edge();
    let proj = projection(&h.app, h.app.viewport.rect.unwrap());
    let target = |hit: &Hit| matches!(hit, Hit::Edge { body, .. } if body == "Target");
    for style in [0, 1, 2, 3] {
        h.app.ui.visual_style = style;
        h.app.preferences.select_hidden_edges = false;
        assert_eq!(pick_cached(&mut h.app, &proj, pos).iter().any(target), style == 2, "off, style {style}");
        h.app.preferences.select_hidden_edges = true;
        assert!(pick_cached(&mut h.app, &proj, pos).iter().any(target), "on, style {style}");
        assert!(pick_all(&h.app, &proj, pos).iter().any(target), "on, pick_all, style {style}");
    }
}

#[test]
fn hidden_edge_mode_keeps_section_caps_as_occluders() {
    use crate::viewport::{Hit, pick, pick_all, projection};
    let (mut h, pos) = covered_edge();
    h.app.ui.visual_style = 3;
    h.app.preferences.select_hidden_edges = true;
    let proj = projection(&h.app, h.app.viewport.rect.unwrap());
    let target = |hit: &Hit| matches!(hit, Hit::Edge { body, .. } if body == "Target");
    assert!(pick_all(&h.app, &proj, pos).iter().any(target), "an ordinary face permits hidden edges");
    // The target remains below the cut, but the section cap through the cover hides it.
    h.app.session.section =
        vec![solidcraft_engine::SectionPlane { id: 1, origin: cad_values::Vec3::new(0.0, 0.0, 25.0), normal: cad_values::Vec3::Z }];
    assert!(!pick(&h.app, &proj, pos).iter().any(target), "ordinary picking must respect the cap");
    assert!(!pick_all(&h.app, &proj, pos).iter().any(target), "Select Other must respect the cap");
    // A plane between the bodies removes the cover without making a cap over the target.
    h.app.session.section =
        vec![solidcraft_engine::SectionPlane { id: 1, origin: cad_values::Vec3::new(0.0, 0.0, 15.0), normal: cad_values::Vec3::Z }];
    assert!(pick_all(&h.app, &proj, pos).iter().any(target));
}

#[test]
fn hidden_edge_mode_keeps_caps_behind_a_nearer_kept_face() {
    use crate::viewport::{Hit, pick, pick_all, projection};
    let (mut h, _) = covered_edge();
    // This face counts as kept just before the cut. The Cover still crosses the plane.
    let top = 25.0 + crate::view_pick::SECTION_EPS * 0.5;
    h.app.run("solid.box", json!({"length":30,"width":30,"height":1,"corner":[-10,-10,top-1.0],"body_name":"NearFace"})).unwrap();
    h.app.cam.pitch = std::f64::consts::FRAC_PI_2;
    h.app.ui.perspective = false;
    h.app.ui.visual_style = 3;
    h.app.preferences.select_hidden_edges = true;
    let proj = projection(&h.app, h.app.viewport.rect.unwrap());
    // The ray lies inside the faces, close enough to reach the Target's edge.
    let pos = proj.to_screen(cad_values::Vec3::new(5.0, 0.02, 10.0)).unwrap();
    let target = |hit: &Hit| matches!(hit, Hit::Edge { body, .. } if body == "Target");
    assert!(pick_all(&h.app, &proj, pos).iter().any(target), "ordinary faces permit hidden edges");
    h.app.session.section =
        vec![solidcraft_engine::SectionPlane { id: 1, origin: cad_values::Vec3::new(0.0, 0.0, 25.0), normal: cad_values::Vec3::Z }];
    for enabled in [false, true] {
        h.app.preferences.select_hidden_edges = enabled;
        for hits in [pick(&h.app, &proj, pos), pick_all(&h.app, &proj, pos)] {
            assert!(hits.iter().any(|hit| matches!(hit, Hit::Face { body, .. } if body == "NearFace")), "the nearer kept face remains selectable");
            assert!(!hits.iter().any(target), "the cap still hides the Target with hidden edges {enabled}");
        }
    }
}

#[test]
fn hidden_edge_ties_prefer_visible_edges_without_overriding_distance() {
    use crate::viewport::{Hit, pick, pick_all, projection};
    for front_first in [false, true] {
        for offset in [0.0, -0.1] {
            let mut h = Harness::new();
            h.app.set_origin_shown(false);
            for front in [front_first, !front_first] {
                h.app
                    .run("solid.box", json!({"length":40,"width":30,"height":10,"corner":[0,if front { offset } else { 0.0 },if front { 20 } else { 0 }],"body_name":if front { "Front" } else { "Rear" }}))
                    .unwrap();
            }
            h.call("ui.view", json!({"view":"top"}));
            h.call("ui.view", json!({"view":"fit"}));
            h.app.ui.visual_style = 3;
            // Standard views stop just short of vertical; use an exact pole for a true screen tie.
            h.app.cam.pitch = std::f64::consts::FRAC_PI_2;
            h.app.ui.perspective = false;
            let proj = projection(&h.app, h.app.viewport.rect.unwrap());
            assert_eq!(h.app.session.world_state().unwrap().bodies[0].name, if front_first { "Front" } else { "Rear" });
            if offset == 0.0 {
                for x in [0.0, 40.0] {
                    assert_eq!(proj.to_screen(cad_values::Vec3::new(x, 0.0, 10.0)), proj.to_screen(cad_values::Vec3::new(x, 0.0, 30.0)));
                }
            }
            // Keep the ray inside both faces so boundary rounding cannot hide the nearer face.
            let pos = proj.to_screen(cad_values::Vec3::new(20.0, 0.02, 10.0)).unwrap();
            for enabled in [false, true] {
                h.app.preferences.select_hidden_edges = enabled;
                let expected = if enabled && offset != 0.0 { "Rear" } else { "Front" };
                for (all, hits) in [(false, pick(&h.app, &proj, pos)), (true, pick_all(&h.app, &proj, pos))] {
                    let edges: Vec<&str> =
                        hits.iter().filter_map(|hit| if let Hit::Edge { body, .. } = hit { Some(body.as_str()) } else { None }).collect();
                    assert_eq!(edges.first().copied(), Some(expected), "front_first={front_first}, offset={offset}, enabled={enabled}: {edges:?}");
                    if enabled && all {
                        assert!(edges.contains(&"Rear"), "Select Other still offers the hidden edge: {edges:?}");
                    }
                }
            }
        }
    }
}

#[test]
fn hidden_edge_mode_reaches_the_far_side_of_the_same_body() {
    use crate::viewport::{Hit, pick_all, projection};
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
    h.app.cam.yaw = 0.6;
    h.app.cam.pitch = 0.5;
    h.app.fit_view();
    h.settle();
    h.app.ui.visual_style = 3;
    let proj = projection(&h.app, h.app.viewport.rect.unwrap());
    let mesh = h.app.session.world_state().unwrap().body("Body1").unwrap().mesh();
    let mut hidden = 0;
    for (index, points) in mesh.edges.iter().enumerate() {
        let mid = (points[0] + points[points.len() - 1]) * 0.5;
        let Some(pos) = proj.to_screen(mid) else { continue };
        let wanted = |hit: &Hit| matches!(hit, Hit::Edge { index: i, .. } if *i == index);
        h.app.preferences.select_hidden_edges = false;
        if pick_all(&h.app, &proj, pos).iter().any(wanted) {
            continue;
        }
        h.app.preferences.select_hidden_edges = true;
        assert!(pick_all(&h.app, &proj, pos).iter().any(wanted), "far-side edge {index}");
        hidden += 1;
    }
    assert!(hidden >= 3, "the three edges meeting at the far corner: {hidden}");
}

#[test]
fn hidden_edge_clicks_feed_fillet_before_and_after_opening_the_dialog() {
    for preselect in [true, false] {
        let (mut h, pos) = covered_edge();
        h.call("ui.prefs", json!({"select_hidden_edges":true}));
        h.app.ui.visual_style = 3;
        if !preselect {
            h.app.start("solid.fillet");
        }
        h.step(&json!({"click":[pos.x,pos.y]})).unwrap();
        if preselect {
            #[cfg(not(target_arch = "wasm32"))]
            save_hidden_edge_evidence(&h, "hidden-edge-selected");
            assert!(matches!(h.app.session.selection.first(), Some(Sel::Edge {body,..}) if body == "Target"));
            h.app.start("solid.fillet");
        }
        let d = h.app.dialog.as_mut().unwrap();
        assert!(matches!(d.inputs[0].items.first(), Some(Sel::Edge {body,..}) if body == "Target"));
        if let crate::dialogs::Kind::Fillet { radius, .. } = &mut d.kind {
            *radius = "1".into();
        }
        let cmds = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        let before = h.app.session.doc.features.len();
        h.app.dialog = None;
        for (command, params) in cmds {
            h.app.run(&command, params).unwrap();
        }
        assert_eq!(h.app.session.doc.features.len(), before + 1);
        assert!(h.app.session.model.results.iter().all(|r| r.error.is_none()));
        let state = h.app.session.world_state().unwrap();
        let volume = |name| solidcraft_engine::kernel::measure(&state.body(name).unwrap().body).unwrap().volume;
        let expected = 1000.0 - 10.0 * (1.0 - std::f64::consts::FRAC_PI_4);
        assert!((volume("Target") - expected).abs() < 0.02, "radius-1 fillet on a length-10 edge: {}", volume("Target"));
        assert!((volume("Cover") - 9000.0).abs() < 1e-6, "the cover must stay intact");
        #[cfg(not(target_arch = "wasm32"))]
        if preselect {
            h.app.session.selection.clear();
            save_hidden_edge_evidence(&h, "hidden-edge-fillet");
        }
    }
}

/// Optional real viewport captures for local review, using the same GPU pipeline as the app.
#[cfg(not(target_arch = "wasm32"))]
fn save_hidden_edge_evidence(h: &Harness, name: &str) {
    let Ok(dir) = std::env::var("SOLIDCRAFT_HIDDEN_EDGE_EVIDENCE") else { return };
    let size = 768;
    let proj = crate::viewport::projection(&h.app, egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(size as f32, size as f32)));
    let eye = proj.cam.eye().to_f32();
    let rgba = crate::gpu::render_offscreen(
        crate::viewport::build_scene(&h.app),
        Some(crate::viewport::build_highlight(&h.app)),
        proj.vp.to_f32(),
        proj.cam.back().to_f32(),
        [eye[0], eye[1], eye[2], if proj.cam.fov > 0.0 { 1.0 } else { 0.0 }],
        size,
        None,
        [0.0; 8],
        crate::gpu::analysis_colors(&solidcraft_theme::Tokens::get().analysis),
    )
    .expect("a GPU is required when evidence capture is requested");
    std::fs::create_dir_all(&dir).unwrap();
    image::save_buffer(std::path::Path::new(&dir).join(format!("{name}.png")), &rgba, size, size, image::ColorType::Rgba8).unwrap();
}

#[test]
fn category_filter_chips_narrow_rows_without_closing_and_show_only_across_components() {
    // Single category (two coincident sketch lines): no filter bar is shown.
    let (mut h, at) = two_lines();
    h.step(&json!({"hold": at})).unwrap();
    h.frames(2);
    let desc = super::describe(&h.app);
    assert_eq!(desc["categories"].as_array().unwrap().len(), 1, "{desc}");
    assert!(crate::scenario::handle_at("select_other:filter:all").is_none(), "single-category popup omits filter chips");

    // Several categories in one component (faces, edges, bodies of two root boxes): still plain,
    // with no chips (owner, 12-09).
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"corner":[0,0,0],"body_name":"Lower"})).unwrap();
    h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"corner":[0,0,15],"body_name":"Upper"})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    let edge_pt = h.at(&json!({"world":[10,0.2,25]})).unwrap();
    h.step(&json!({"hold": edge_pt})).unwrap();
    h.frames(2);
    let desc = super::describe(&h.app);
    assert!(desc["categories"].as_array().unwrap().len() >= 2, "{desc}");
    assert_eq!((desc["filters"].as_bool(), desc["grouped"].as_bool()), (Some(false), Some(false)), "{desc}");
    assert!(crate::scenario::handle_at("select_other:filter:all").is_none(), "one component's list omits filter chips");
    // A filter sent while no chips show changes nothing.
    h.call("ui.selectOther", json!({"filter": "edges"}));
    let unfiltered = super::describe(&h.app);
    assert!(unfiltered["filter"].is_null(), "{unfiltered}");
    assert_eq!(unfiltered["visible_rows"], desc["visible_rows"]);
    h.call("ui.selectOther", json!({"close": true}));

    // The same boxes in two components: the filter bar appears.
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("component.create", json!({"name":"Bottom"})).unwrap();
    h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"corner":[0,0,0],"body_name":"Lower"})).unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    h.app.run("component.create", json!({"name":"Top"})).unwrap();
    h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"corner":[0,0,15],"body_name":"Upper"})).unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    // Aim just inside a shared edge so edges, faces and bodies are all under the pointer.
    let edge_pt = h.at(&json!({"world":[10,0.05,25]})).unwrap();
    h.step(&json!({"hold": edge_pt})).unwrap();
    h.frames(2);
    let desc = super::describe(&h.app);
    assert_eq!(desc["filters"], true, "{desc}");
    let cats: Vec<&str> = desc["categories"].as_array().unwrap().iter().filter_map(|c| c["key"].as_str()).collect();
    assert!(cats.contains(&"edges") && cats.contains(&"faces") && cats.contains(&"bodies"), "cats={cats:?}");
    let all_visible = desc["visible_rows"].as_array().unwrap().len();
    assert!(crate::scenario::handle_at("select_other:filter:edges").is_some(), "Edges filter chip should be published");

    // Clicking the Edges chip filters to edges only without closing the popup.
    h.step(&json!({"click": {"handle": "select_other:filter:edges"}})).unwrap();
    h.frames(2);
    assert!(super::is_open(&h.app), "clicking a filter chip keeps the popup open");
    let filtered = super::describe(&h.app);
    assert_eq!(filtered["filter"], "edges");
    let edge_rows: Vec<usize> = filtered["visible_rows"].as_array().unwrap().iter().filter_map(Value::as_u64).map(|n| n as usize).collect();
    assert!(!edge_rows.is_empty() && edge_rows.len() < all_visible, "{filtered}");
    let rows = filtered["rows"].as_array().unwrap();
    assert!(edge_rows.iter().all(|&i| rows[i]["category"] == "edges"), "only edges remain visible: {filtered}");

    // Clicking the active Edges chip again toggles back to All.
    h.step(&json!({"click": {"handle": "select_other:filter:edges"}})).unwrap();
    h.frames(2);
    assert!(super::is_open(&h.app));
    let restored = super::describe(&h.app);
    assert!(restored["filter"].is_null());
    assert_eq!(restored["visible_rows"].as_array().unwrap().len(), all_visible);

    // Hostile filter key via control channel returns an error cleanly.
    let err = h.call("ui.selectOther", json!({"filter": "not_a_real_category"}));
    assert_eq!(err["ok"], false);
    assert!(super::is_open(&h.app));
}

/// Owner, 12-09: two bodies of one component under the pointer make a plain list, front to back,
/// with no body tree or chips; picking a body row still selects that body.
#[test]
fn bodies_of_one_component_make_a_plain_list_front_to_back() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"corner":[0,0,0],"body_name":"Far"})).unwrap();
    h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"corner":[0,0,15],"body_name":"Near"})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    let pt = h.at(&json!({"world":[10,0.2,25]})).unwrap();
    h.step(&json!({"hold": pt})).unwrap();
    h.frames(2);

    let desc = super::describe(&h.app);
    assert_eq!(desc["grouped"], false, "{desc}");
    assert_eq!(desc["filters"], false, "{desc}");
    assert!(desc["groups"].as_array().unwrap().is_empty(), "{desc}");
    assert!(crate::scenario::handle_at("select_other:toggle:body:Near").is_none(), "no body chevrons");
    let rows = labels(&h);
    assert_eq!(desc["visible_rows"].as_array().unwrap().len(), rows.len(), "every row shows: {rows:?}");
    let mut bodies: Vec<&str> = rows.iter().filter_map(|r| r.rsplit(" · ").next()).collect();
    bodies.dedup();
    assert_eq!(bodies, ["Near", "Far"], "nearest body first, each body's rows together: {rows:?}");

    let near_body_idx = rows.iter().position(|r| r == "Body · Near").unwrap();
    h.step(&json!({"move": {"handle": format!("select_other:{near_body_idx}")}})).unwrap();
    assert_eq!(super::hovered_body(&h.app), Some("Near"));
    h.step(&json!({"click": {"handle": format!("select_other:{near_body_idx}")}})).unwrap();
    assert!(!super::is_open(&h.app));
    assert_eq!(h.app.session.selection, vec![Sel::Body { name: "Near".into() }]);
}

/// Owner, 12-09: the list is what is under the mouse. A face and body that only lie a few points
/// beside the pointer are not listed; the edge a click there takes is.
#[test]
fn a_face_beside_the_pointer_is_not_listed() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"corner":[0,0,0],"body_name":"Block"})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    let edge = h.at(&json!({"world":[20,10,10]})).unwrap();
    let inside = h.at(&json!({"world":[19,10,10]})).unwrap();
    // Four points off the box's right edge, on the side away from the box.
    let beside = json!([edge[0] + 4.0 * (edge[0] - inside[0]).signum(), edge[1]]);
    h.step(&json!({"hold": beside})).unwrap();
    let rows = labels(&h);
    assert!(rows.iter().any(|r| r.starts_with("Edge ")), "the edge within click distance is listed: {rows:?}");
    assert!(!rows.iter().any(|r| r.starts_with("Face ") || r.starts_with("Body ")), "nothing beside the pointer: {rows:?}");
    h.call("ui.selectOther", json!({"close": true}));
    h.step(&json!({"hold": inside})).unwrap();
    let rows = labels(&h);
    assert!(rows.iter().any(|r| r.starts_with("Face ")) && rows.contains(&"Body · Block".to_string()), "{rows:?}");
}

#[test]
fn grouped_section_rows_keep_rim_numbers_and_point_coordinates() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    for (name, z) in [("Lower", 0), ("Upper", 15)] {
        h.app.run("component.create", json!({"name":name})).unwrap();
        h.app.run("solid.cylinder", json!({"radius":10,"height":10,"base":[0,0,z]})).unwrap();
        h.app.run("component.activate", json!({"component":0})).unwrap();
    }
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.app.start("inspect.section");
    h.frames(3);
    h.step(&json!({"hold":{"world":[6,-7.95,25]}})).unwrap();
    let popup = h.app.viewport.select_other.popup.as_ref().unwrap();
    let (display, grouped) = super::build_display_rows(&popup.rows, None, &popup.collapsed);
    assert!(grouped);
    let mut labels = Vec::new();
    for row in display {
        let super::DisplayRow::Item { row_idx, label, .. } = row else { continue };
        match popup.rows[row_idx].sel {
            Sel::Edge { index, .. } => assert_eq!(label, format!("Axis · Edge {}", index + 1)),
            Sel::Vertex { point, .. } => assert!(label.ends_with(&crate::snap_wake::label(point)), "{label}"),
            _ => continue,
        }
        labels.push(label);
    }
    for kind in ["Axis", "Center", "Point on edge"] {
        assert!(labels.iter().any(|label| label.starts_with(kind)), "{labels:?}");
    }
}

#[test]
fn multi_component_assembly_nests_by_occurrence_tree_and_filters_cleanly() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    // Outer assembly component with a nested child component, plus a sibling component.
    let housing = h.app.run("component.create", json!({"name":"Housing"})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length":20,"width":20,"height":8,"corner":[0,0,0],"body_name":"Base"})).unwrap();
    let lid = h.app.run("component.create", json!({"name":"Lid"})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length":20,"width":20,"height":4,"corner":[0,0,10],"body_name":"Cover"})).unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    let bracket = h.app.run("component.create", json!({"name":"Bracket"})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length":20,"width":20,"height":4,"corner":[0,0,20],"body_name":"Plate"})).unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();

    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    let pt = h.at(&json!({"world":[10,0,24]})).unwrap();
    h.step(&json!({"hold": pt})).unwrap();
    h.frames(2);

    let desc = super::describe(&h.app);
    assert_eq!(desc["grouped"], true, "{desc}");
    let groups = desc["groups"].as_array().unwrap();
    let has_occ = |key: &str, expected_depth: u64| groups.iter().any(|g| g["key"] == key && g["depth"] == expected_depth);
    assert!(has_occ(&format!("occ:{bracket}"), 0), "Bracket occurrence at depth 0: {groups:?}");
    assert!(has_occ(&format!("occ:{housing}"), 0), "Housing occurrence at depth 0: {groups:?}");
    assert!(has_occ(&format!("occ:{housing}/{lid}"), 1), "nested Lid occurrence at depth 1: {groups:?}");

    // Filtering to Edges keeps the component + body hierarchy with non-selectable body headers.
    h.call("ui.selectOther", json!({"filter": "edges"}));
    h.frames(2);
    let edge_desc = super::describe(&h.app);
    assert_eq!(edge_desc["filter"], "edges");
    assert_eq!(edge_desc["grouped"], true);
    let edge_groups = edge_desc["groups"].as_array().unwrap();
    assert!(edge_groups.iter().any(|g| g["key"] == format!("occ:{housing}/{lid}") && g["depth"] == 1), "{edge_groups:?}");

    // Collapsing via the chevron on Housing hides all nested Lid and Base rows without closing
    // or selecting.
    let before = edge_desc["visible_rows"].as_array().unwrap().len();
    let housing_chev = format!("select_other:toggle:occ:{housing}");
    assert!(crate::scenario::handle_at(&housing_chev).is_some(), "Housing chevron handle");
    h.step(&json!({"click": {"handle": housing_chev}})).unwrap();
    h.frames(2);
    assert!(super::is_open(&h.app));
    assert!(h.app.session.selection.is_empty(), "clicking the chevron must not select the component");
    let after = super::describe(&h.app)["visible_rows"].as_array().unwrap().len();
    assert!(after < before, "collapsing Housing hides nested rows: {after} vs {before}");

    // Expanding Housing again via its chevron, then hovering and clicking the component row itself
    // lights up and selects the component occurrence.
    h.step(&json!({"click": {"handle": housing_chev}})).unwrap();
    h.frames(2);
    let housing_row = format!("select_other:group:occ:{housing}");
    assert!(crate::scenario::handle_at(&housing_row).is_some(), "Housing component row handle");
    h.step(&json!({"move": {"handle": housing_row}})).unwrap();
    assert_eq!(super::hovered_occurrence(&h.app), Some(&[housing][..]), "hovering the component row lights up its occurrence");
    h.step(&json!({"click": {"handle": housing_row}})).unwrap();
    assert!(!super::is_open(&h.app), "clicking the component row selects it and closes Select Other");
    assert_eq!(h.app.session.selection, vec![Sel::Occurrence { path: vec![housing] }]);

    // Clicking a nested child component row selects its full occurrence path.
    h.step(&json!({"hold": pt})).unwrap();
    h.frames(2);
    let lid_row = format!("select_other:group:occ:{housing}/{lid}");
    assert!(crate::scenario::handle_at(&lid_row).is_some(), "nested Lid component row handle");
    h.step(&json!({"click": {"handle": lid_row}})).unwrap();
    assert!(!super::is_open(&h.app));
    assert_eq!(h.app.session.selection, vec![Sel::Occurrence { path: vec![housing, lid] }]);
}

#[test]
fn deeply_nested_tree_rows_stay_inside_the_popup() {
    let (mut h, at) = two_lines();
    h.step(&json!({"hold": at})).unwrap();
    let depth = 20usize;
    let mut hierarchy = Vec::with_capacity(depth);
    for i in 1..=depth {
        let path: Vec<u64> = (1..=i as u64).collect();
        hierarchy.push(super::GroupSeg {
            key: format!("occ:{i}"),
            name: format!("Sub{i}:1"),
            icon: "component",
            kind: super::GroupKind::Occurrence,
            path: Some(path),
        });
    }
    let popup = h.app.viewport.select_other.popup.as_mut().unwrap();
    let mut row = popup.rows[0].clone();
    // A second row outside every component, so the list spans components and shows its tree.
    let mut root = row.clone();
    row.hierarchy = hierarchy;
    root.hierarchy = vec![super::GroupSeg { key: "body:Root".into(), name: "Root".into(), icon: "body", kind: super::GroupKind::Body, path: None }];
    popup.rows = vec![row, root];
    popup.total = 2;
    h.frames(4);
    let rect = crate::scenario::rect_of("select_other").unwrap();
    let deep_group = crate::scenario::handle_at("select_other:group:occ:20").unwrap();
    let deep_chev = crate::scenario::handle_at("select_other:toggle:occ:20").unwrap();
    let deep_leaf = crate::scenario::handle_at("select_other:0").unwrap();
    assert!(rect.contains(deep_chev), "deep chevron must stay inside popup: {deep_chev:?} vs {rect:?}");
    assert!(rect.contains(deep_group), "deep group row must stay inside popup: {deep_group:?} vs {rect:?}");
    assert!(rect.contains(deep_leaf), "deep leaf row must stay inside popup: {deep_leaf:?} vs {rect:?}");
}

#[test]
fn spline_holds_add_one_fit_point_only_for_pen_and_finger_and_undo_restores_it() {
    use crate::input_sources::{Phase, PointerEvent, PointerFrame, Source};

    for source in [Source::Pen, Source::Touch, Source::Mouse] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.set_origin_shown(false);
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        let curve = h.app.run("sketch.spline.fit_point", json!({"points":[[0,0],[10,8],[20,0],[30,6]],"connect":false})).unwrap()["curves"][0]
            .as_str()
            .unwrap()
            .to_owned();
        let sid = h.app.session.active_sketch.unwrap();
        h.app.session.selection = vec![Sel::SketchCurve { id: curve.clone(), sketch: None }];
        h.call("ui.view", json!({"view":"top"}));
        h.app.cam.distance = 80.0;
        h.frames(4);
        let state = crate::open_meshing::session_world(&h.app.session);
        let sk = &state.sketch(sid).unwrap().sketch;
        let point = sk.exact_segs(sk.curve_index(&curve).unwrap()).unwrap()[0].point_at(0.4);
        let [x, y] = h.at(&json!({"sketch":[point.x, point.y]})).unwrap();
        let pos = egui::pos2(x as f32, y as f32);
        let before = h.app.session.doc.to_json();
        let mut down = PointerEvent::new(source, 1, Phase::Down, pos, 0.0);
        down.button = Some(0);
        down.buttons = 1;
        h.frame_with_input(
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() },
            ],
            PointerFrame { events: vec![down], ..Default::default() },
        );
        h.frames(60);
        if source != Source::Mouse {
            assert!(super::holding(&h.app), "the inserted point owns the press until release");
            for pressed in [true, false] {
                h.frame_with(vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Secondary,
                    pressed,
                    modifiers: Default::default(),
                }]);
            }
            assert!(h.app.viewport.context_menu.is_none(), "a synthetic right-click cannot take the hold");
        }
        let mut up = PointerEvent::new(source, 1, Phase::Up, pos, 1.0);
        up.button = Some(0);
        h.frame_with_input(
            vec![egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() }],
            PointerFrame { events: vec![up], ..Default::default() },
        );
        assert!(!super::holding(&h.app), "release gives up ownership");
        if source == Source::Mouse {
            assert!(super::is_open(&h.app));
            assert_eq!(h.app.session.doc.to_json(), before);
            continue;
        }
        assert!(!super::is_open(&h.app), "{source:?}: insertion consumes the hold");
        let state = crate::open_meshing::session_world(&h.app.session);
        let sk = &state.sketch(sid).unwrap().sketch;
        let CurveKind::Spline { pts, .. } = &sk.curves[sk.curve_index(&curve).unwrap()].kind else { panic!("a spline") };
        assert_eq!(pts.len(), 5, "{source:?}: one insertion, even when held past the threshold");
        assert!(pts.iter().any(|index| sk.points[*index].pos.dist(point) < 1e-3));
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.to_json(), before, "{source:?}: one undo restores the spline");
    }
}

#[test]
fn spline_holds_leave_other_curves_and_empty_space_alone() {
    use crate::input_sources::{Phase, PointerEvent, PointerFrame, Source};

    for (command, selected, active, on_curve) in [
        ("sketch.spline.fit_point", false, true, true),
        ("sketch.spline.control_point", true, true, true),
        ("sketch.spline.fit_point", true, false, true),
        ("sketch.line", true, true, true),
        ("sketch.spline.fit_point", true, true, false),
    ] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        let curve =
            h.app.run(command, json!({"points":[[0,0],[10,8],[20,0],[30,6]],"connect":false})).unwrap()["curves"][0].as_str().unwrap().to_owned();
        if selected {
            h.app.session.selection = vec![Sel::SketchCurve { id: curve.clone(), sketch: None }];
        }
        let sid = h.app.session.active_sketch.unwrap();
        h.call("ui.view", json!({"view":"top"}));
        h.app.cam.distance = 80.0;
        h.frames(4);
        let state = crate::open_meshing::session_world(&h.app.session);
        let sk = &state.sketch(sid).unwrap().sketch;
        let point = if command == "sketch.line" {
            solidcraft_kernel::api::Vec2::new(4.0, 3.2)
        } else {
            sk.exact_segs(sk.curve_index(&curve).unwrap()).unwrap()[0].point_at(0.4)
        };
        let [x, y] = h.at(&json!({"sketch":[point.x, point.y]})).unwrap();
        let at = egui::pos2(x as f32, y as f32 + if on_curve { 0.0 } else { 200.0 });
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        if !active {
            h.app.run("sketch.finish", json!({})).unwrap();
        }
        let before = h.app.session.doc.to_json();
        let mut down = PointerEvent::new(Source::Pen, 1, Phase::Down, at, 0.0);
        down.buttons = 1;
        down.button = Some(0);
        h.app.pointers.begin_frame(PointerFrame { events: vec![down], ..Default::default() }, &[]);
        assert!(!super::insert_held_spline_point(&mut h.app, &proj, at), "{command}, selected={selected}, active={active}");
        assert_eq!(h.app.session.doc.to_json(), before);
    }
}

/// Screen point of a harness `ui.at` reply.
fn pos(at: &Value) -> egui::Pos2 {
    egui::pos2(at[0].as_f64().unwrap_or_default() as f32, at[1].as_f64().unwrap_or_default() as f32)
}

/// A finger (or, with `pen`, a pen the platform names) pressed at `from`, held still past the
/// hold, moved to `to` and lifted there, as touch events with the pointer egui makes of them.
/// Returns whether a selection box was showing while it moved.
fn hold_still(h: &mut Harness, from: egui::Pos2, pen: bool) {
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    let touch = |phase, pos| egui::Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(1), phase, pos, force: None };
    let mut down = vec![egui::Event::PointerMoved(from), button(from, true)];
    if pen {
        let mut frame = crate::input_sources::PointerFrame::default();
        frame.push(crate::input_sources::PointerEvent::new(crate::input_sources::Source::Pen, 1, crate::input_sources::Phase::Down, from, 0.0));
        let _ = h.app.pointers.begin_frame(frame, &[]);
    } else {
        down.push(touch(egui::TouchPhase::Start, from));
    }
    h.frame_with(down);
    h.frames(45);
}

fn lift_hold(h: &mut Harness, at: egui::Pos2, pen: bool) {
    let mut events = vec![
        egui::Event::PointerMoved(at),
        egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() },
        egui::Event::PointerGone,
    ];
    if !pen {
        events.push(egui::Event::Touch {
            device_id: egui::TouchDeviceId(1),
            id: egui::TouchId(1),
            phase: egui::TouchPhase::End,
            pos: at,
            force: None,
        });
    }
    h.frame_with(events);
    h.frames(2);
}

fn hold_then_drag(h: &mut Harness, from: egui::Pos2, to: egui::Pos2, pen: bool) -> bool {
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    let touch = |phase, pos| egui::Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(1), phase, pos, force: None };
    hold_still(h, from, pen);
    let mut boxed = false;
    for k in 1..=8 {
        let at = from + (to - from) * (k as f32 / 8.0);
        let mut moved = vec![egui::Event::PointerMoved(at)];
        if !pen {
            moved.push(touch(egui::TouchPhase::Move, at));
        }
        h.frame_with(moved);
        boxed |= h.app.viewport.boxsel.is_some();
    }
    let mut up = vec![button(to, false), egui::Event::PointerGone];
    if !pen {
        up.push(touch(egui::TouchPhase::End, to));
    }
    h.frame_with(up);
    h.frames(2);
    boxed
}

#[test]
fn armed_hold_yields_to_a_second_finger_pan() {
    let (mut h, _, _) = two_lines_apart();
    h.app.preferences.touchscreen_navigation = true;
    let (from, _) = around_both_lines(&mut h);
    hold_still(&mut h, from, false);
    assert!(super::holding(&h.app));
    let touch = |id, phase, pos| egui::Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(id), phase, pos, force: None };
    let second = from + egui::vec2(60.0, 0.0);
    h.frame_with(vec![touch(2, egui::TouchPhase::Start, second)]);
    let before = h.app.cam;
    let delta = egui::vec2(24.0, 16.0);
    h.frame_with(vec![
        egui::Event::PointerMoved(from + delta),
        touch(1, egui::TouchPhase::Move, from + delta),
        touch(2, egui::TouchPhase::Move, second + delta),
    ]);
    assert_ne!(h.app.cam, before, "a second finger still pans after a stationary hold");
    h.frame_with(vec![touch(2, egui::TouchPhase::End, second + delta)]);
    lift_hold(&mut h, from + delta, false);
    assert!(!super::is_open(&h.app), "ending the pan does not open Select Other");
    assert!(!h.app.session.has_selection());
}

#[test]
fn armed_hold_cannot_click_a_tool_started_after_the_hold() {
    let (mut h, at) = two_lines();
    h.app.preferences.touchscreen_navigation = true;
    let at = pos(&at);
    hold_still(&mut h, at, false);
    assert!(super::holding(&h.app));
    h.app.tool = crate::tools::Tool::for_command("sketch.line");
    h.frames(2);
    assert_eq!(h.app.tool.as_ref().map(|tool| tool.pts.len()), Some(0));
    lift_hold(&mut h, at, false);
    assert_eq!(h.app.tool.as_ref().map(|tool| tool.pts.len()), Some(0), "the old hold does not click the new tool");
    assert!(!super::is_open(&h.app));
}

#[test]
fn armed_hold_cancelled_with_its_pen_tool_does_not_open_the_list() {
    let (mut h, at) = two_lines();
    h.app.tool = crate::tools::Tool::for_command("sketch.line");
    h.frames(2);
    let at = pos(&at);
    hold_still(&mut h, at, true);
    assert!(super::holding(&h.app));
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(h.app.tool.is_none());
    lift_hold(&mut h, at, true);
    assert!(!super::is_open(&h.app), "Escape also cancels the tool's armed hold");
}

#[test]
fn armed_hold_with_a_closed_pick_dialog_does_not_open_the_list() {
    let (mut h, at) = two_lines();
    h.app.dialog = crate::dialogs::Dialog::for_command(&h.app, "solid.extrude");
    assert!(h.app.dialog.as_ref().is_some_and(|dialog| dialog.wants_picks()));
    h.frames(2);
    let at = pos(&at);
    hold_still(&mut h, at, true);
    assert!(super::holding(&h.app));
    h.app.dialog = None;
    h.frames(2);
    lift_hold(&mut h, at, true);
    assert!(!super::is_open(&h.app), "closing the dialog also cancels its armed hold");
}

/// A move reported with the lift ends the hold without opening Select Other at its old point.
#[test]
fn armed_hold_moved_on_lift_does_not_open_select_other() {
    for pen in [false, true] {
        let (mut h, at) = two_lines();
        h.app.preferences.touchscreen_navigation = true;
        let from = pos(&at);
        hold_still(&mut h, from, pen);
        assert!(super::holding(&h.app));
        lift_hold(&mut h, from + egui::vec2(30.0, 20.0), pen);
        assert!(!super::is_open(&h.app), "a moved hold must not open Select Other on lift, pen={pen}");
    }
}

/// Screen corners of a box, top left to bottom right, around both of [`two_lines_apart`]'s lines.
fn around_both_lines(h: &mut Harness) -> (egui::Pos2, egui::Pos2) {
    let ends: Vec<egui::Pos2> = [0.0, 15.0, 25.0, 40.0].iter().map(|x| pos(&h.call("ui.at", json!({"sketch":[x, 10.0]}))["result"])).collect();
    let r = egui::Rect::from_points(&ends).expand(15.0);
    (r.left_top(), r.right_bottom())
}

/// A finger held still opens the list when it lifts, not while it is down, so that it can still
/// move on to a selection box.
#[test]
fn a_finger_held_still_opens_the_list_when_it_lifts() {
    let (mut h, at) = two_lines();
    h.app.preferences.touchscreen_navigation = true;
    let p = pos(&at);
    hold_then_drag(&mut h, p, p, false);
    assert!(crate::select_other::is_open(&h.app), "the lift opened Select Other");
    assert!(labels(&h).len() >= 2, "{:?}", labels(&h));
    assert!(h.app.session.selection.is_empty(), "{:?}", h.app.session.selection);
}

/// A finger held still and then moved draws a selection box from where it was held, and the view
/// does not turn with it, though a finger's plain drag does.
#[test]
fn a_finger_held_then_moved_box_selects_instead_of_turning_the_view() {
    let (mut h, _, _) = two_lines_apart();
    h.app.preferences.touchscreen_navigation = true;
    let (from, to) = around_both_lines(&mut h);
    let cam = h.app.cam;
    assert!(hold_then_drag(&mut h, from, to, false), "a selection box showed");
    assert_eq!(h.app.cam, cam, "the view did not turn");
    assert!(!crate::select_other::is_open(&h.app));
    assert_eq!(sorted(curves(&h)), ["l1", "l2"]);
}

/// The pen does the same inside a sketch tool: held still and then moved, it box-selects and the
/// Line tool places nothing.
#[test]
fn a_pen_held_then_moved_in_the_line_tool_box_selects_and_draws_nothing() {
    let (mut h, _, _) = two_lines_apart();
    h.app.tool = crate::tools::Tool::for_command("sketch.line");
    h.frames(2);
    let (from, to) = around_both_lines(&mut h);
    let before = h.app.session.doc.to_json();
    assert!(hold_then_drag(&mut h, from, to, true), "a selection box showed");
    assert_eq!(h.app.tool.as_ref().map(|t| t.pts.len()), Some(0), "the Line tool placed no point");
    assert_eq!(h.app.session.doc.to_json(), before, "nothing was drawn");
    assert_eq!(sorted(curves(&h)), ["l1", "l2"]);
    // Lifted still, the hold is the tool's click: the list doesn't open over a tool.
    hold_then_drag(&mut h, from, from, true);
    assert!(!crate::select_other::is_open(&h.app));
    assert_eq!(h.app.tool.as_ref().map(|t| t.pts.len()), Some(1), "the lift placed the line's first point");
}

/// A held finger released outside the view cancels its selection box, like a mouse drag.
#[test]
fn a_finger_hold_box_released_outside_the_view_cancels() {
    let (mut h, _, _) = two_lines_apart();
    h.app.preferences.touchscreen_navigation = true;
    let (from, _) = around_both_lines(&mut h);
    let to = egui::pos2(h.app.viewport.rect.unwrap().right() + 20.0, from.y + 40.0);
    assert!(hold_then_drag(&mut h, from, to, false));
    assert!(h.app.session.selection.is_empty(), "an outside release must not select the enclosed lines");
    assert!(h.app.viewport.boxsel.is_none());
}

#[test]
fn held_box_chips_route_through_the_toolbar_filters() {
    use super::AreaFilter;
    use crate::selection::{BODIES, EDGES, FACES, PROFILES};
    let (mut h, _) = two_lines();
    assert_eq!(super::area_accept(&h.app), None, "mouse boxes keep their established routing");
    h.app.viewport.select_other.area_chips = true;
    h.app.ui.pick_off = vec!["edges".into()];
    assert_eq!(super::area_accept(&h.app), Some(FACES), "inherit the current toolbar filter");
    h.app.ui.pick_off = vec!["faces".into()];
    assert_eq!(super::area_accept(&h.app), Some(EDGES));
    for (filter, mask) in [(AreaFilter::All, BODIES | PROFILES), (AreaFilter::Bodies, BODIES), (AreaFilter::Faces, FACES), (AreaFilter::Edges, EDGES)]
    {
        filter.apply(&mut h.app);
        assert_eq!(super::area_accept(&h.app), Some(mask));
        assert_eq!(crate::selection_mode::picks(&h.app).whole(), filter == AreaFilter::Bodies);
    }
    h.app.viewport.select_other.area_chips = false;
    assert_eq!(super::area_accept(&h.app), None);

    let mut model = Harness::new();
    model.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
    model.app.start("solid.fillet");
    let accepted = model.app.dialog.as_ref().expect("Fillet asks for edges").active_input().unwrap().accept;
    assert_ne!(accepted & EDGES, 0);
    model.app.viewport.select_other.area_chips = true;
    AreaFilter::All.apply(&mut model.app);
    assert_eq!(super::area_accept(&model.app), Some(accepted), "All preserves the dialog's input types");
    assert!(AreaFilter::All.active(&model.app));
    assert!(!AreaFilter::Edges.active(&model.app), "an edge input is not an Edges-only toolbar filter");
}

#[test]
fn a_second_finger_changes_a_held_box_filter_without_ending_the_drag() {
    for pen in [false, true] {
        let (mut h, _, _) = two_lines_apart();
        h.app.preferences.touchscreen_navigation = true;
        h.app.preferences.pencil_mode = pen;
        let (from, to) = around_both_lines(&mut h);
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        let touch = |id, phase, pos| egui::Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(id), phase, pos, force: None };
        let pointer_input = |source, id, phase, pos| {
            let mut input = crate::input_sources::PointerFrame::default();
            let mut event = crate::input_sources::PointerEvent::new(source, id, phase, pos, 0.0);
            event.button = Some(0);
            event.buttons = if phase == crate::input_sources::Phase::Up { 0 } else { 1 };
            input.push(event);
            input
        };
        let cam = h.app.cam;
        let mut down = vec![egui::Event::PointerMoved(from), button(from, true)];
        if !pen {
            down.push(touch(1, egui::TouchPhase::Start, from));
        }
        if pen {
            h.frame_with_input(down, pointer_input(crate::input_sources::Source::Pen, 1, crate::input_sources::Phase::Down, from));
        } else {
            h.frame_with(down);
        }
        h.frames(45);
        h.frame_with(vec![egui::Event::PointerMoved(to)]);
        h.frames(2);
        assert!(h.app.viewport.boxsel.is_some());
        let at = crate::scenario::handle_at("area_filter:Edges").expect("held box's chips");
        h.frame_with_input(
            vec![touch(2, egui::TouchPhase::Start, at)],
            pointer_input(crate::input_sources::Source::Touch, 102, crate::input_sources::Phase::Down, at),
        );
        let next = to + egui::vec2(4.0, 4.0);
        let mut moving = vec![egui::Event::PointerMoved(next), touch(2, egui::TouchPhase::End, at)];
        if !pen {
            moving.push(touch(1, egui::TouchPhase::Move, next));
        }
        h.frame_with_input(moving, pointer_input(crate::input_sources::Source::Touch, 102, crate::input_sources::Phase::Up, at));
        assert!(h.app.viewport.boxsel.is_some(), "the first contact is still dragging");
        assert_eq!(super::area_accept(&h.app), Some(crate::selection::EDGES));
        assert_eq!(h.app.cam, cam);
        let mut up = vec![button(next, false), egui::Event::PointerGone];
        if !pen {
            up.push(touch(1, egui::TouchPhase::End, next));
        }
        if pen {
            h.frame_with_input(up, pointer_input(crate::input_sources::Source::Pen, 1, crate::input_sources::Phase::Up, next));
        } else {
            h.frame_with(up);
        }
        h.frames(2);
        assert!(h.app.viewport.boxsel.is_none());
        assert!(h.app.viewport.select_other.chip_rects.is_empty());
        assert!(h.app.session.selection.is_empty(), "Edges excludes sketch geometry on release");
        let mut mouse = egui::RawInput { events: vec![button(next, true)], ..Default::default() };
        h.app.raw_input_hook_with_input(&h.ctx, &mut mouse, Default::default());
        assert!(
            mouse.events.iter().any(|event| matches!(event, egui::Event::PointerButton { pressed: true, .. })),
            "a chip finger must not leave Pencil mode holding the next mouse press"
        );
    }
}

#[test]
fn cancelled_chip_contacts_and_contacts_outside_chips_leave_the_filter_alone() {
    let (mut h, _) = two_lines();
    let at = egui::pos2(100.0, 100.0);
    h.app.viewport.select_other.area_chips = true;
    h.app.viewport.select_other.chip_rects = vec![(super::AreaFilter::Edges, egui::Rect::from_center_size(at, egui::vec2(60.0, 44.0)))];
    let touch = |phase, pos| egui::Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(2), phase, pos, force: None };
    for end in [egui::TouchPhase::Cancel, egui::TouchPhase::End] {
        let first_move = egui::Event::PointerMoved(egui::pos2(400.0, 400.0));
        let mut raw = egui::RawInput { events: vec![touch(egui::TouchPhase::Start, at), first_move.clone()], ..Default::default() };
        super::area_chip_input(&mut h.app, &mut raw);
        assert_eq!(raw.events, vec![first_move], "the first contact keeps moving");
        raw.events = vec![touch(end, if end == egui::TouchPhase::End { at + egui::vec2(80.0, 0.0) } else { at })];
        super::area_chip_input(&mut h.app, &mut raw);
        assert!(h.app.ui.pick_off.is_empty());
    }
    let mut raw = egui::RawInput { events: vec![touch(egui::TouchPhase::Start, at)], ..Default::default() };
    super::area_chip_input(&mut h.app, &mut raw);
    raw.events = vec![touch(egui::TouchPhase::Move, at + egui::vec2(30.0, 0.0)), touch(egui::TouchPhase::End, at)];
    super::area_chip_input(&mut h.app, &mut raw);
    assert!(h.app.ui.pick_off.is_empty(), "a drag back to its start is not a tap");
    let outside = touch(egui::TouchPhase::Start, at + egui::vec2(100.0, 0.0));
    let mut raw = egui::RawInput { events: vec![outside.clone()], ..Default::default() };
    super::area_chip_input(&mut h.app, &mut raw);
    assert_eq!(raw.events, vec![outside]);
}

#[test]
fn a_chip_contact_from_an_ended_box_cannot_change_the_next_box_filter() {
    let (mut h, _) = two_lines();
    let at = egui::pos2(100.0, 100.0);
    let rect = egui::Rect::from_center_size(at, egui::vec2(60.0, 44.0));
    let touch = |phase| egui::Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(2), phase, pos: at, force: None };
    h.app.viewport.select_other.area_chips = true;
    h.app.viewport.select_other.chip_rects = vec![(super::AreaFilter::Edges, rect)];
    let mut raw = egui::RawInput { time: Some(10.0), events: vec![touch(egui::TouchPhase::Start)], ..Default::default() };
    super::area_chip_input(&mut h.app, &mut raw);
    assert!(raw.events.is_empty());
    assert!(h.app.viewport.boxsel.is_none());
    super::show_area_chips(&mut h.app, &h.ctx);
    h.app.viewport.select_other.area_chips = true;
    h.app.viewport.select_other.chip_rects = vec![(super::AreaFilter::Edges, rect)];
    // The next 0.5-second hold can arm before egui's 0.8-second click window ends.
    raw.time = Some(10.65);
    raw.events = vec![touch(egui::TouchPhase::End)];
    super::area_chip_input(&mut h.app, &mut raw);
    assert!(raw.events.is_empty(), "the old contact stays consumed through its lift");
    assert!(h.app.viewport.select_other.chip_touch.is_none());
    assert!(h.app.ui.pick_off.is_empty(), "the ended box's pending choice is invalid");
}

#[test]
fn a_lost_chip_contact_does_not_block_a_new_chip_tap() {
    let (mut h, _) = two_lines();
    let at = egui::pos2(100.0, 100.0);
    let rect = egui::Rect::from_center_size(at, egui::vec2(60.0, 44.0));
    let touch = |id, phase| egui::Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(id), phase, pos: at, force: None };
    h.app.viewport.select_other.area_chips = true;
    h.app.viewport.select_other.chip_rects = vec![(super::AreaFilter::Edges, rect)];
    let mut raw = egui::RawInput { events: vec![touch(2, egui::TouchPhase::Start)], ..Default::default() };
    super::area_chip_input(&mut h.app, &mut raw);
    h.app.raw_input_hook_with_input(&h.ctx, &mut egui::RawInput::default(), crate::input_sources::PointerFrame { lost: true, ..Default::default() });
    h.app.viewport.select_other.chip_rects = vec![(super::AreaFilter::Bodies, rect)];
    raw.events = vec![touch(3, egui::TouchPhase::Start), touch(3, egui::TouchPhase::End)];
    super::area_chip_input(&mut h.app, &mut raw);
    assert!(crate::selection_mode::picks(&h.app).whole(), "a contact with no lift after focus loss must not block the next chip");
}

#[test]
fn a_synthetic_pen_right_click_does_not_take_an_owned_hold() {
    use crate::input_sources::{Phase, PointerEvent, PointerFrame, Source};
    let (mut h, at) = two_lines();
    let p = pos(&at);
    let mut down = PointerEvent::new(Source::Pen, 1, Phase::Down, p, 0.0);
    down.buttons = 1;
    down.button = Some(0);
    h.frame_with_input(
        vec![
            egui::Event::PointerMoved(p),
            egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() },
        ],
        PointerFrame { events: vec![down], ..Default::default() },
    );
    h.frames(45);
    assert!(super::holding(&h.app));
    let mut moved = PointerEvent::new(Source::Pen, 1, Phase::Move, p, 1.0);
    moved.buttons = 1;
    h.frame_with_input(
        vec![egui::Event::PointerButton { pos: p, button: egui::PointerButton::Secondary, pressed: true, modifiers: Default::default() }],
        PointerFrame { events: vec![moved], ..Default::default() },
    );
    assert!(super::holding(&h.app));
    assert!(!crate::pen_wheel::is_open(&h.app), "a synthetic right-click cannot open a second owner");
    assert!(h.app.viewport.context_menu.is_none());
}

#[test]
fn lost_frame_chip_events_cannot_reserve_or_apply_a_filter() {
    for hook in 0..2 {
        for end in [false, true] {
            let (mut h, _) = two_lines();
            let at = egui::pos2(100.0, 100.0);
            let rect = egui::Rect::from_center_size(at, egui::vec2(60.0, 44.0));
            let touch = |id, phase| egui::Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(id), phase, pos: at, force: None };
            h.app.viewport.select_other.area_chips = true;
            h.app.viewport.select_other.chip_rects = vec![(super::AreaFilter::Edges, rect)];
            let mut held = egui::RawInput { events: vec![touch(1, egui::TouchPhase::Start)], ..Default::default() };
            super::area_chip_input(&mut h.app, &mut held);
            let mut raw = egui::RawInput { events: vec![touch(1, egui::TouchPhase::End), touch(2, egui::TouchPhase::Start)], ..Default::default() };
            if end {
                raw.events.push(touch(2, egui::TouchPhase::End));
            }
            match hook {
                0 => h.app.raw_input_hook_with_input(&h.ctx, &mut raw, crate::input_sources::PointerFrame { lost: true, ..Default::default() }),
                _ => h.app.raw_input_hook_with_taps(&h.ctx, &mut raw, crate::pencil::PlatformTaps { lost: true, ..Default::default() }),
            }
            assert!(h.app.viewport.select_other.chip_touch.is_none(), "lost-frame Start must not keep the chip reserved");
            assert!(h.app.ui.pick_off.is_empty(), "lost-frame Start/End must not apply a filter");
            assert!(
                !raw.events.iter().any(|event| matches!(event, egui::Event::Touch { id: egui::TouchId(2), .. })),
                "nested hooks must not see lost chip events"
            );
            h.app.viewport.select_other.chip_rects = vec![(super::AreaFilter::Bodies, rect)];
            raw.events = vec![touch(3, egui::TouchPhase::Start), touch(3, egui::TouchPhase::End)];
            super::area_chip_input(&mut h.app, &mut raw);
            assert!(crate::selection_mode::picks(&h.app).whole(), "the next contact can choose a filter");
        }
    }
}

/// A pen hold driven through the platform's pen events, as the web app sends them: pressed at
/// `from`, held still past the hold, moved to `to` and lifted there. Returns whether a selection
/// box showed and whether the pen wheel was open before the lift.
fn pen_hold_then_move(h: &mut Harness, from: egui::Pos2, to: egui::Pos2) -> (bool, bool) {
    use crate::input_sources::{Phase, PointerEvent, PointerFrame, Source};
    let pen = |phase, pos, buttons| {
        let mut frame = PointerFrame::default();
        frame.push(PointerEvent { buttons, on_canvas: true, ..PointerEvent::new(Source::Pen, 1, phase, pos, 0.0) });
        frame
    };
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    h.frame_with_input(vec![egui::Event::PointerMoved(from), button(from, true)], pen(Phase::Down, from, 1));
    for _ in 0..45 {
        h.frame_with_input(vec![], PointerFrame::default());
    }
    let (mut boxed, mut wheel) = (false, false);
    for k in 1..=8 {
        let at = from + (to - from) * (k as f32 / 8.0);
        h.frame_with_input(vec![egui::Event::PointerMoved(at)], pen(Phase::Move, at, 1));
        boxed |= h.app.viewport.boxsel.is_some();
        wheel |= crate::pen_wheel::is_open(&h.app);
    }
    h.frame_with_input(vec![button(to, false), egui::Event::PointerGone], pen(Phase::Up, to, 0));
    h.frames(2);
    (boxed, wheel)
}

/// With a job for the pen's Hold, a tip held still and moved on does the job (here Right-click,
/// which opens the pen wheel where the tip was held) instead of drawing a selection box.
#[test]
fn a_pen_hold_job_takes_a_held_then_moved_tip_instead_of_the_box() {
    let (mut h, _, _) = two_lines_apart();
    h.app.preferences.pen_buttons.insert(crate::pen_buttons::PenButton::Hold, crate::pen_buttons::PenJob::RightClick);
    let (from, _) = around_both_lines(&mut h);
    // Short of a wedge, so the wheel stays open for a tap after the lift.
    let to = from + egui::vec2(20.0, 0.0);
    let (boxed, wheel) = pen_hold_then_move(&mut h, from, to);
    assert!(!boxed, "no selection box");
    assert!(wheel, "the pen wheel opened while the tip was down");
    assert!(crate::pen_wheel::is_open(&h.app), "let go near the centre, the wheel waits for a tap");
    assert_eq!(h.app.viewport.context_menu, Some(from), "it opened where the tip was held");
    assert!(!crate::select_other::is_open(&h.app));
    assert!(h.app.session.selection.is_empty(), "{:?}", h.app.session.selection);
}

/// The Hold job leaves a tip held still and lifted still alone: that is Select Other's.
#[test]
fn a_pen_hold_job_keeps_hold_still_and_lift_as_select_other() {
    let (mut h, at_a, _) = two_lines_apart();
    h.app.preferences.pen_buttons.insert(crate::pen_buttons::PenButton::Hold, crate::pen_buttons::PenJob::RightClick);
    let at = pos(&at_a);
    let (boxed, wheel) = pen_hold_then_move(&mut h, at, at);
    assert!(!boxed && !wheel);
    assert!(crate::select_other::is_open(&h.app), "the still lift opened Select Other");
}

/// Without a Hold job the tip held still and moved on still draws its selection box.
#[test]
fn without_a_pen_hold_job_a_held_then_moved_tip_box_selects() {
    let (mut h, _, _) = two_lines_apart();
    let (from, to) = around_both_lines(&mut h);
    let (boxed, wheel) = pen_hold_then_move(&mut h, from, to);
    assert!(boxed && !wheel);
    assert_eq!(sorted(curves(&h)), ["l1", "l2"]);
}

/// With the pen wheel off, the Hold's Right-click still opens the view's menu, though the tip has
/// moved on since the press.
#[test]
fn a_pen_hold_right_click_opens_the_menu_with_the_pen_wheel_off() {
    let (mut h, _, _) = two_lines_apart();
    h.app.preferences.pen_wheel = false;
    h.app.preferences.pen_buttons.insert(crate::pen_buttons::PenButton::Hold, crate::pen_buttons::PenJob::RightClick);
    let (from, _) = around_both_lines(&mut h);
    let (boxed, wheel) = pen_hold_then_move(&mut h, from, from + egui::vec2(60.0, 0.0));
    assert!(!boxed && !wheel);
    assert!(h.app.viewport.context_menu.is_some(), "the menu opened under the tip");
    assert!(!h.ctx.input(|i| i.pointer.secondary_down()));
}

/// A tip that moves on and lifts in the same frame never hands the hold over: the right button is
/// not left down with no lift to come.
#[test]
fn a_pen_hold_that_moves_and_lifts_in_one_frame_leaves_no_button_down() {
    use crate::input_sources::{Phase, PointerEvent, PointerFrame, Source};
    let (mut h, _, _) = two_lines_apart();
    h.app.preferences.pen_buttons.insert(crate::pen_buttons::PenButton::Hold, crate::pen_buttons::PenJob::RightClick);
    let (from, to) = around_both_lines(&mut h);
    let mut down = PointerFrame::default();
    down.push(PointerEvent { buttons: 1, on_canvas: true, ..PointerEvent::new(Source::Pen, 1, Phase::Down, from, 0.0) });
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    h.frame_with_input(vec![egui::Event::PointerMoved(from), button(from, true)], down);
    for _ in 0..45 {
        h.frame_with_input(vec![], PointerFrame::default());
    }
    let mut lift = PointerFrame::default();
    lift.push(PointerEvent { buttons: 1, on_canvas: true, ..PointerEvent::new(Source::Pen, 1, Phase::Move, to, 0.0) });
    lift.push(PointerEvent { buttons: 0, on_canvas: true, ..PointerEvent::new(Source::Pen, 1, Phase::Up, to, 0.0) });
    h.frame_with_input(vec![egui::Event::PointerMoved(to), button(to, false), egui::Event::PointerGone], lift);
    h.frames(3);
    assert!(!h.ctx.input(|i| i.pointer.secondary_down()), "no right button left down");
    assert!(!crate::pen_wheel::is_open(&h.app));
}
