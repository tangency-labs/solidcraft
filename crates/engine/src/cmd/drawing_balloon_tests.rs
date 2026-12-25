use cad_geom::det::DetMath;
use solidcraft_derive::json;
use solidcraft_doc::drawing::view::{View, ViewKind, ViewPlace};
use solidcraft_doc::drawing_view::{ViewDirection, ViewOverrides};
use solidcraft_geom::drawing_view::NamedView;
use solidcraft_geom::table::BALLOONED;
use solidcraft_sketch::PaperFonts;

use super::*;
use crate::drawing_scene::tests::in_the_model;
use crate::schema::tests::conforms;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    let reply = s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    let schema = output_schema_for::<BalloonResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply) || !matches!(id, ADD | INSPECT | REPAIR), "{id}: {reply}");
    reply
}

fn refused(s: &mut Session, cmd: &str, p: Value) -> String {
    s.execute(cmd, &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("accepted: {p}"))
}

fn saved(s: &Session) -> String {
    s.drawing("test").unwrap().to_json().unwrap()
}

/// A component, Bracket, holding a box 80 x 40 x 30 mm along X, Y and Z from the origin, called
/// Box, placed once where it was made; a 10 mm cube of the design's own, Base, at x = 200; and a
/// drawing of them, open, with a front view at 1:1. The session, the view's id and the Bracket's
/// component and occurrence.
fn placed() -> (Session, u64, [u64; 2]) {
    let mut s = Session::default();
    let made = run(&mut s, "component.create", json!({"name": "Bracket"}));
    let bracket = [made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap()];
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [200, 0, 0], "operation": "new", "body_name": "Base"}));
    let id = front_view(&mut s);
    (s, id, bracket)
}

fn front_view(s: &mut Session) -> u64 {
    run(s, "drawing.create", json!({}));
    let mut d = (**s.drawing("test").unwrap()).clone();
    let id = d.allocate_id(&mut ids::IdSource::seeded(3874)).unwrap();
    let (sheet, source) = (d.sheets[0].id, d.sources[0].id);
    let kind = ViewKind::Base { source, view: ViewDirection::Named(NamedView::Front) };
    let settings = ViewOverrides { scale: Some("1:1".parse().unwrap()), ..ViewOverrides::default() };
    d.add_views([Arc::new(View {
        id,
        sheet,
        kind,
        place: ViewPlace::At([200.0, 150.0]),
        settings,
        reference_shown_percent: 0.0,
        centre_marks: None,
        breaks: None,
        label: None,
        rotation: 0.0,
        name: String::new(),
    })]);
    d.validate().unwrap();
    s.doc_mut().put_drawing(Arc::new(d));
    id
}

/// A balloon on the Box's bottom front edge, through the Bracket, at (60, 40) on paper.
fn add(s: &mut Session, view: u64, occurrence: u64) -> Value {
    run(s, ADD, json!({"view": ids::encode(view), "edge": {"point": [40, 0, 0], "path": [occurrence]}, "at": [60, 40]}))
}

fn ends_at(reply: &Value, p: [f64; 3]) {
    let point: Vec<f64> = reply["point"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect();
    assert!(point.iter().zip(p).all(|(a, b)| (a - b).abs() < 1e-9), "{reply}");
}

/// A balloon numbers the part its edge is placed through, saves the edge by name (any point on it
/// picks the same record), and its arrow ends on the edge's middle, whatever point was picked. An
/// add is one undo step.
#[test]
fn a_balloon_points_at_a_placed_part_and_is_saved_by_name() {
    let (mut s, view, [_, bracket]) = placed();
    let before = saved(&s);
    let reply = add(&mut s, view, bracket);
    assert_eq!((reply["status"].as_str(), reply["exact"].as_bool()), (Some("ok"), Some(true)), "{reply}");
    assert_eq!(reply["occurrence"], json!([bracket]));
    assert_eq!(reply["view"], json!(ids::encode(view)));
    assert_eq!(reply["record"]["edge"]["path"], json!([bracket]));
    assert_eq!(reply["record"]["at"], json!([60.0, 40.0]));
    ends_at(&reply, [40.0, 0.0, 0.0]);
    let elsewhere = run(&mut s, ADD, json!({"view": ids::encode(view), "edge": {"point": [7.5, 0, 0], "path": [bracket]}, "at": [0, 0]}));
    assert_eq!(elsewhere["record"]["edge"], reply["record"]["edge"], "saved by name, not by the point");
    ends_at(&elsewhere, [40.0, 0.0, 0.0]);
    run(&mut s, "edit.undo", json!({}));
    let one = saved(&s);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(saved(&s), before);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(saved(&s), one);
}

/// With `at_edge: picked` the arrow ends where the edge was picked, not on its middle, saved as a
/// part of the edge's length (#22195); a pick by index has no point to keep and is refused.
#[test]
fn a_balloon_can_end_its_arrow_where_its_edge_was_picked() {
    let (mut s, view, [_, bracket]) = placed();
    let v = json!(ids::encode(view));
    let reply = run(&mut s, ADD, json!({"view": v, "edge": {"point": [7.5, 0, 0], "path": [bracket]}, "at": [0, 0], "at_edge": "picked"}));
    assert_eq!(reply["status"].as_str(), Some("ok"), "{reply}");
    ends_at(&reply, [7.5, 0.0, 0.0]);
    let along = reply["record"]["along"].as_f64().unwrap();
    assert!(along > 0.0 && along < 1.0 && (along - 0.5).abs() > 0.3, "{reply}");
    let middle = run(&mut s, ADD, json!({"view": v, "edge": {"point": [7.5, 0, 0], "path": [bracket]}, "at": [0, 0], "at_edge": "middle"}));
    ends_at(&middle, [40.0, 0.0, 0.0]);
    assert!(middle["record"].get("along").is_none(), "a middle saves nothing: {middle}");
    let body = reply["record"]["edge"]["body"].as_str().unwrap().to_string();
    let e = refused(&mut s, ADD, json!({"view": v, "edge": {"body": body, "index": 0, "path": [bracket]}, "at": [0, 0], "at_edge": "picked"}));
    assert!(e.contains("pick the edge by a point"), "{e}");
}

/// What a balloon can't point at is refused with its reason, and the drawing is left as it was: a
/// view the drawing doesn't have, a body of the design itself (no part), an occurrence that isn't
/// there, a point on no edge, and a place off paper.
#[test]
fn a_balloon_is_refused_what_it_cant_point_at() {
    let (mut s, view, [_, bracket]) = placed();
    let before = saved(&s);
    let v = json!(ids::encode(view));
    let nowhere = ids::encode(99);
    let cases = [
        (json!({"view": nowhere, "edge": {"point": [40, 0, 0], "path": [bracket]}, "at": [0, 0]}), format!("the drawing has no view {nowhere}")),
        (json!({"view": v, "edge": [205, 0, 0], "at": [0, 0]}), "a balloon points at a part placed as a component of an assembly: an edge with no `path` is on the design's own body, so place the part as a component and give its occurrence in the edge's `path`".into()),
        // `path` belongs inside `edge` (#19882): at the top level it is an unknown field.
        (json!({"view": v, "edge": [40, 0, 0], "path": [bracket], "at": [0, 0]}), "unknown field `path`".into()),
        (json!({"view": v, "edge": {"point": [40, 0, 0], "path": [999]}, "at": [0, 0]}), "no edge at [40, 0, 0]".into()),
        (json!({"view": v, "edge": {"point": [40, 20, 0], "path": [bracket]}, "at": [0, 0]}), "no edge at [40, 20, 0]".into()),
        (json!({"view": v, "edge": {"point": [40, 0, 0], "path": [bracket]}, "at": [5000.001, 0]}), "its place is at most 5000 mm on paper".into()),
    ];
    for (p, why) in cases {
        let e = refused(&mut s, ADD, p.clone());
        assert!(e.contains(&why), "{p}: {e}");
    }
    assert_eq!(saved(&s), before);
}

/// A balloon attaches only to a part its view draws. One on a part the view's hide leaves out, or
/// that its source doesn't choose, is refused in words that name the view and the setting, and the
/// drawing is left as it was. A view projected from it follows its parent's hide and names the parent.
#[test]
fn a_balloon_is_refused_on_a_part_its_view_leaves_out() {
    let (mut s, view, [_, bracket]) = placed();
    let v = ids::encode(view);
    let on = |view: &str| json!({"view": view, "edge": {"point": [40, 0, 0], "path": [bracket]}, "at": [60, 40]});
    run(&mut s, "drawing.view.edit", json!({"view": v, "set": {"hide": [[bracket]]}}));
    let projected = run(&mut s, "drawing.view.projected", json!({"parent": v, "side": "right"}))["view"].as_str().unwrap().to_string();
    let before = saved(&s);
    let e = refused(&mut s, ADD, on(&v));
    assert!(e.contains(&format!("view {v} doesn't draw that part: its hide leaves out occurrence path [{bracket}]")), "{e}");
    let e = refused(&mut s, ADD, on(&projected));
    assert!(e.contains(&format!("view {projected} doesn't draw that part")) && e.contains(&format!("(set on view {v})")), "{e}");
    assert_eq!(saved(&s), before);
    run(&mut s, "drawing.view.edit", json!({"view": v, "set": {"hide": null, "source": {"occurrences": [[]]}}}));
    let e = refused(&mut s, ADD, on(&v));
    assert!(e.contains(&format!("view {v} doesn't draw that part: its source draws only the occurrences it chose")), "{e}");
    run(&mut s, "drawing.view.edit", json!({"view": v, "set": {"source": null}}));
    assert_eq!(add(&mut s, view, bracket)["status"], "ok");
}

/// A balloon added before its view's settings left its part out stays where it is, and inspect
/// warns, until the edit is undone.
#[test]
fn a_balloon_warns_when_its_view_leaves_its_part_out_later() {
    let (mut s, view, [_, bracket]) = placed();
    let v = ids::encode(view);
    let id = add(&mut s, view, bracket)["balloon"].clone();
    assert!(run(&mut s, INSPECT, json!({"balloon": id}))["warnings"].is_null());
    run(&mut s, "drawing.view.edit", json!({"view": v, "set": {"hide": [[bracket]]}}));
    let warned = run(&mut s, INSPECT, json!({"balloon": id}));
    let words = format!("view {v} doesn't draw this part now: its hide leaves out occurrence path [{bracket}]");
    assert_eq!(warned["warnings"], json!([words]), "{warned}");
    assert_eq!(warned["status"], "ok", "it still points at its part");
    run(&mut s, "edit.undo", json!({}));
    assert!(run(&mut s, INSPECT, json!({"balloon": id}))["warnings"].is_null());
}

/// An edit moves a balloon and names what changed, as one undo step; the same place again changes
/// nothing and adds no step. What it points at isn't one of its settings.
#[test]
fn an_edit_moves_a_balloon_and_the_same_place_again_changes_nothing() {
    let (mut s, view, [_, bracket]) = placed();
    let id = add(&mut s, view, bracket)["balloon"].clone();
    let before = saved(&s);
    let moved = run(&mut s, EDIT, json!({"balloon": id, "set": {"at": [-12.5, 80]}}));
    assert_eq!(moved, json!({"balloon": id, "changed": ["at"]}));
    assert_eq!(run(&mut s, INSPECT, json!({"balloon": id}))["record"]["at"], json!([-12.5, 80.0]));
    let after = saved(&s);
    for same in [json!({"at": [-12.5, 80]}), json!({})] {
        assert_eq!(run(&mut s, EDIT, json!({"balloon": id, "set": same}))["changed"], json!([]));
    }
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(saved(&s), before, "one step for the move, none for the same place");
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(saved(&s), after);
    let e = refused(&mut s, EDIT, json!({"balloon": id, "set": {"edge": [40, 0, 0]}}));
    assert!(e.contains("edge"), "{e}");
    let e = refused(&mut s, EDIT, json!({"balloon": ids::encode(99), "set": {"at": [0, 0]}}));
    assert!(e.contains("the drawing has no balloon"), "{e}");
    assert_eq!(saved(&s), after);
}

/// Inspect says where a balloon stands with the model now: a notch across its edge splits it, so it
/// lists both pieces and has no middle; undone, it is whole again; an occurrence that is gone is
/// lost, said so, and never moved to another part. The model is changed with the drawing closed.
#[test]
fn inspect_says_where_a_balloon_stands_with_the_model() {
    let (mut s, view, [component, bracket]) = placed();
    let drawing = json!({"drawing": ids::encode(s.drawing("test").unwrap().id)});
    let id = add(&mut s, view, bracket)["balloon"].clone();
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "component.activate", json!({"component": component}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 5, "height": 5, "corner": [35, -1, -1], "operation": "cut", "targets": ["Box"]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "drawing.open", drawing.clone());
    let split = run(&mut s, INSPECT, json!({"balloon": id}));
    assert_eq!(split["status"], "ambiguous", "{split}");
    assert_eq!(split["candidates"].as_array().map(Vec::len), Some(2), "{split}");
    assert!(split.get("point").is_none(), "no one middle: {split}");
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "drawing.open", drawing);
    let whole = run(&mut s, INSPECT, json!({"balloon": id}));
    assert_eq!(whole["status"], "ok", "{whole}");
    ends_at(&whole, [40.0, 0.0, 0.0]);
    let mut d = (**s.drawing("test").unwrap()).clone();
    let b = d.balloons.first_mut().map(Arc::make_mut).unwrap();
    b.edge.path = vec![999];
    s.doc_mut().put_drawing(Arc::new(d));
    let gone = run(&mut s, INSPECT, json!({"balloon": id}));
    assert_eq!((gone["status"].as_str(), gone["occurrence"].clone()), (Some("lost"), json!([999])), "{gone}");
    assert!(gone["why"].as_str().is_some_and(|why| !why.is_empty()) && gone.get("point").is_none(), "{gone}");
    let e = refused(&mut s, INSPECT, json!({"balloon": ids::encode(99)}));
    assert!(e.contains("the drawing has no balloon"), "{e}");
}

/// A balloon put on a piece of a cut edge is found through the piece's numbered name, so not exact.
/// Once the cut is suppressed, the two faces the name names meet in one whole edge again, found
/// exactly, and the arrow moves to its middle.
#[test]
fn a_balloon_on_a_piece_is_not_exact_until_the_edge_is_whole_again() {
    let (mut s, view, [component, bracket]) = placed();
    let drawing = json!({"drawing": ids::encode(s.drawing("test").unwrap().id)});
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "component.activate", json!({"component": component}));
    let cut = run(
        &mut s,
        "solid.box",
        json!({"length": 10, "width": 5, "height": 5, "corner": [35, -1, -1], "operation": "cut", "targets": ["Box"]}),
    )["feature"]
        .clone();
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "drawing.open", drawing.clone());
    let piece = run(&mut s, ADD, json!({"view": ids::encode(view), "edge": {"point": [10, 0, 0], "path": [bracket]}, "at": [60, 40]}));
    assert_eq!((piece["status"].as_str(), piece["exact"].as_bool()), (Some("ok"), Some(false)), "{piece}");
    ends_at(&piece, [17.5, 0.0, 0.0]);
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "component.activate", json!({"component": component}));
    run(&mut s, "timeline.suppress", json!({"feature": cut, "suppressed": true}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "drawing.open", drawing);
    let whole = run(&mut s, INSPECT, json!({"balloon": piece["balloon"]}));
    assert_eq!((whole["status"].as_str(), whole["exact"].as_bool()), (Some("ok"), Some(true)), "{whole}");
    ends_at(&whole, [40.0, 0.0, 0.0]);
}

/// A fillet inside the Bracket takes the Box's bottom front edge a balloon points at: inspect says it
/// is lost and lists leads. The one where the fillet meets the front, at z = 5, passed back as it
/// stands, repairs it on its part: it reads ok with its arrow on that edge's middle, its id, place
/// and part kept, as one undo step, and once it reads it isn't repaired again. Undone, it is lost.
/// A corner, or an edge with a path of its own, is refused and changes nothing.
#[test]
fn a_lost_balloon_is_repaired_on_its_part() {
    let (mut s, view, [component, bracket]) = placed();
    let drawing = json!({"drawing": ids::encode(s.drawing("test").unwrap().id)});
    let id = add(&mut s, view, bracket)["balloon"].clone();
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "component.activate", json!({"component": component}));
    run(&mut s, "solid.fillet", json!({"edges": [[40, 0, 0]], "radius": 5, "body": "Box"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "drawing.open", drawing);
    let lost = run(&mut s, INSPECT, json!({"balloon": id}));
    assert_eq!(lost["status"], "lost", "{lost}");
    let front = {
        let state = s.model.state();
        let mesh = state.body("Box").unwrap().mesh();
        mesh.edges.iter().position(|line| line.iter().all(|p| p.y.abs() < 1e-6 && (p.z - 5.0).abs() < 1e-6)).unwrap()
    };
    let front = json!({"edge": {"body": "Box", "index": front}});
    let pick = lost["candidates"].as_array().and_then(|c| c.iter().find(|c| **c == front)).cloned();
    let pick = pick.unwrap_or_else(|| panic!("the fillet's front edge is a lead: {lost}"));
    let (before, steps) = (saved(&s), s.undo.len());
    let p = json!({"balloon": id, "pick": pick});
    let repaired = run(&mut s, REPAIR, p.clone());
    assert_eq!(repaired["status"], "ok", "{repaired}");
    ends_at(&repaired, [40.0, 0.0, 5.0]);
    assert_eq!((&repaired["balloon"], &repaired["record"]["at"], &repaired["occurrence"]), (&id, &json!([60.0, 40.0]), &json!([bracket])));
    assert_eq!(s.undo.len(), steps + 1, "one undo step");
    assert!(refused(&mut s, REPAIR, p).contains("it reads ok"));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(saved(&s), before);
    assert_eq!(run(&mut s, INSPECT, json!({"balloon": id}))["status"], "lost");
    for (pick, why) in [
        (json!({"corner": [40, 0, 5]}), "this reference is an edge"),
        (json!({"edge": {"point": [40, 0, 5], "path": [bracket]}}), "a repair's pick has no `path`"),
    ] {
        let e = refused(&mut s, REPAIR, json!({"balloon": id, "pick": pick}));
        assert!(e.contains(why), "{e}");
    }
    assert_eq!((saved(&s), s.undo.len()), (before, steps));
}

/// Every place a value can go in `v`, as JSON pointers: `v` itself, then each member and item.
fn places(v: &Value, at: String, out: &mut Vec<String>) {
    out.push(at.clone());
    match v {
        Value::Object(o) => o.iter().for_each(|(k, x)| places(x, format!("{at}/{k}"), out)),
        Value::Array(l) => l.iter().enumerate().for_each(|(i, x)| places(x, format!("{at}/{i}"), out)),
        _ => {}
    }
}

/// A hostile value in each place of each command's parameters, at every depth (the edge's pick and
/// path, the place, the edit's settings): never a panic, and the drawing keeps its rules.
#[test]
fn hostile_balloon_params_never_panic() {
    let (mut s, view, [_, bracket]) = placed();
    let id = add(&mut s, view, bracket)["balloon"].clone();
    let v = json!(ids::encode(view));
    let calls = [
        (ADD, json!({"view": v, "edge": {"point": [40, 0, 0], "path": [bracket]}, "at": [1, 2]})),
        (ADD, json!({"view": v, "edge": {"body": "Box", "index": 0, "path": [bracket]}, "at": [1, 2]})),
        (AUTO, json!({"view": v})),
        (EDIT, json!({"balloon": id, "set": {"at": [3, 4]}})),
        (INSPECT, json!({"balloon": id})),
        (REPAIR, json!({"balloon": id, "pick": {"edge": {"body": "Box", "index": 0}}})),
    ];
    let mut values = crate::tests::hostile_values();
    values.extend([json!({"body": "Box", "index": u64::MAX}), Value::Array(vec![json!(1); 1000]), json!([1e308, 0]), json!("x".repeat(600))]);
    let mut internal = Vec::new();
    for (cmd, template) in calls {
        let mut at = Vec::new();
        places(&template, String::new(), &mut at);
        for (place, value) in at.iter().flat_map(|place| values.iter().map(move |value| (place, value))) {
            let mut p = template.clone();
            if let Some(slot) = p.pointer_mut(place) {
                *slot = value.clone();
            }
            let mut copy = s.scratch();
            if let Err(crate::EngineError::Internal(_, msg)) = copy.execute(cmd, &p) {
                internal.push(format!("{cmd} {p}: {msg}"));
            }
            copy.doc.drawings.iter().for_each(|d| d.validate().unwrap());
        }
    }
    assert!(internal.is_empty(), "balloon commands panicked:\n{}", internal.join("\n"));
}

/// A view lists its balloons. A copied view's balloons are copies with ids of their own, pointing
/// at the same part from the same place, and one undo step takes the copy and them out. A sheet
/// with them on it is refused, naming them, until its contents go with it.
#[test]
fn balloons_go_with_their_view_when_it_is_copied_and_with_its_sheet() {
    let (mut s, view, [_, bracket]) = placed();
    let original = add(&mut s, view, bracket);
    let listed = |s: &mut Session, view: &Value| run(s, "drawing.view.inspect", json!({"view": view}))["balloons"].clone();
    assert_eq!(listed(&mut s, &json!(ids::encode(view))), json!([original["balloon"]]));
    let before = saved(&s);
    let sheet = run(&mut s, "drawing.sheet.add", json!({"name": "Sheet 2"}))["sheet"].clone();
    let reply = run(&mut s, "drawing.view.copy_to_sheet", json!({"view": ids::encode(view), "sheet": sheet, "position_mm": [100, 100]}));
    let copy = reply["view"].clone();
    let copied = listed(&mut s, &copy);
    let [balloon] = copied.as_array().map(Vec::as_slice).unwrap_or_default() else { panic!("one copied balloon: {copied}") };
    assert_ne!(balloon, &original["balloon"]);
    let read = run(&mut s, INSPECT, json!({"balloon": balloon}));
    assert_eq!((read["status"].as_str(), &read["view"]), (Some("ok"), &copy), "{read}");
    assert_eq!((&read["record"]["edge"], &read["record"]["at"]), (&original["record"]["edge"], &original["record"]["at"]));
    assert_eq!(listed(&mut s, &json!(ids::encode(view))), json!([original["balloon"]]), "the original keeps its own");
    let e = refused(&mut s, "drawing.sheet.delete", json!({"sheet": sheet}));
    let named = format!("1 view (`{}`) and 1 balloon (`{}`)", copy.as_str().unwrap(), balloon.as_str().unwrap());
    assert!(e.contains(&named), "{e}");
    run(&mut s, "drawing.sheet.delete", json!({"sheet": sheet, "contents": "delete"}));
    let e = refused(&mut s, INSPECT, json!({"balloon": balloon}));
    assert!(e.contains("the drawing has no balloon"), "{e}");
    for _ in 0..3 {
        run(&mut s, "edit.undo", json!({}));
    }
    assert_eq!(saved(&s), before);
}

/// A parts list on the drawing's first sheet: its id.
fn list(s: &mut Session, set: Value) -> String {
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let reply = s.execute("drawing.table.add", &json!({"sheet": sheet, "kind": "parts_list", "set": set})).unwrap();
    reply["table"].as_str().unwrap().to_string()
}

fn read(s: &mut Session, balloon: &str) -> Value {
    run(s, INSPECT, json!({"balloon": balloon}))
}

/// A parts list of one sheet shows what that sheet's balloons read, each row numbered and counted as in
/// the whole list; with none, its heading alone. One of the drawing shows what any sheet's balloons read.
/// A balloon on a view moved to another sheet goes with it, and the window draws each change as a build.
#[test]
fn a_list_can_show_only_what_its_sheet_balloons() {
    let (mut s, view, [_, bracket]) = placed();
    let drawing = ids::encode(s.drawing("test").unwrap().id);
    run(&mut s, "drawing.close", json!({}));
    let made = |s: &mut Session, name: &str, x: f64| {
        let occurrence = run(s, "component.create", json!({"name": name}))["occurrence"].as_u64().unwrap();
        run(s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "body_name": name}));
        run(s, "component.activate", json!({"component": "root"}));
        occurrence
    };
    let pin = made(&mut s, "Pin", 300.0);
    let nut = made(&mut s, "Nut", 400.0);
    run(&mut s, "occurrence.copy", json!({"component": "Nut", "translate": [0, 100, 0]}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));

    let second = ids::decode(run(&mut s, "drawing.sheet.add", json!({"name": "Sheet 2"}))["sheet"].as_str().unwrap()).unwrap();
    let mut d = (**s.drawing("test").unwrap()).clone();
    let other = d.allocate_id(&mut ids::IdSource::seeded(3875)).unwrap();
    let mut moved = (**d.views.iter().find(|v| v.id == view).unwrap()).clone();
    moved.id = other;
    moved.sheet = second;
    d.add_views([Arc::new(moved)]);
    s.doc_mut().put_drawing(Arc::new(d));

    let table = s.execute("drawing.table.add", &json!({"sheet": ids::encode(second), "kind": "parts_list"})).unwrap();
    let table = ids::decode(table["table"].as_str().unwrap()).unwrap();
    // Each row the table shows: its name, item, quantity and ballooned count, from the rows it is laid out from.
    let names = |s: &Session| -> Vec<[String; 4]> {
        let d = s.drawing("test").unwrap().clone();
        let record = d.tables.by_id(table).unwrap();
        let sheet = d.sheets.iter().find(|sheet| sheet.id == second).unwrap();
        let lettering = PaperFonts::new(&d.font, &d.language, true);
        let space = crate::drawing_table_paper::drawing_space(sheet);
        let placed = crate::drawing_table_paper::place(s, &d, record, space, &lettering).ok().unwrap();
        let by_key = |key: &str| placed.rows.iter().find(|row| row.key == key).unwrap();
        let field = |key: &str, name: &str| by_key(key).fields.get(name).cloned().unwrap_or_default();
        let shown = placed.layout.rows.iter().filter_map(|row| row.key.as_deref());
        shown.map(|key| ["name", "item", "quantity", BALLOONED].map(|name| field(key, name))).collect()
    };
    let whole = names(&s);
    assert_eq!(whole.len(), 3, "{whole:?}");
    let of = |name: &str, count: &str| {
        let [name, item, quantity, _] = whole.iter().find(|row| row[0] == name).unwrap().clone();
        [name, item, quantity, count.to_string()]
    };
    let sheet = second;
    let settled = |s: &mut Session| {
        crate::drawing_scene::extract(s, sheet).unwrap();
        while crate::drawing_scene::step(s) {}
        let view = crate::drawing_scene::extract(s, sheet).unwrap();
        let d = s.drawing("test").unwrap().clone();
        assert_eq!(*view.scene, crate::drawing_scene::build(s, &d, sheet).unwrap().scene, "as a build draws it");
    };
    let filter = |s: &mut Session, scope: &str| {
        let set = json!({"filter": {"ballooned": scope}});
        s.execute("drawing.table.edit", &json!({"table": ids::encode(table), "set": set})).unwrap();
    };

    filter(&mut s, "sheet");
    assert!(names(&s).is_empty(), "no balloons: its heading alone");
    settled(&mut s);
    let on = |s: &mut Session, view: u64, occurrence: u64, x: f64| {
        let edge = json!({"point": [x, 0, 0], "path": [occurrence]});
        run(s, ADD, json!({"view": ids::encode(view), "edge": edge, "at": [60, 40]}))["balloon"].clone()
    };
    on(&mut s, other, nut, 405.0);
    assert_eq!(names(&s), [of("Nut", "1")], "numbered and counted as in the whole list");
    assert_eq!(of("Nut", "1")[2], "2");
    settled(&mut s);
    on(&mut s, other, pin, 305.0);
    assert_eq!(names(&s), [of("Nut", "1"), of("Pin", "1")]);
    on(&mut s, view, bracket, 40.0);
    assert_eq!(names(&s).len(), 2, "the balloon on the other sheet isn't this sheet's");
    settled(&mut s);

    filter(&mut s, "drawing");
    assert_eq!(names(&s).len(), 3, "the drawing's balloons");
    settled(&mut s);
    // What drawing.inspect counts is what the list shows.
    let inspected = s.execute("drawing.inspect", &json!({})).unwrap();
    let list = inspected["parts_lists"].as_array().unwrap().iter().find(|one| one["table"] == ids::encode(table)).unwrap().clone();
    let counted: Vec<u64> = list["ballooned"].as_array().unwrap().iter().map(|row| row["balloons"].as_u64().unwrap()).collect();
    assert_eq!(counted.iter().filter(|n| **n > 0).count(), 3, "{list}");

    filter(&mut s, "sheet");
    assert_eq!(names(&s).len(), 2);
    let inspected = s.execute("drawing.inspect", &json!({})).unwrap();
    let list = inspected["parts_lists"].as_array().unwrap().iter().find(|one| one["table"] == ids::encode(table)).unwrap().clone();
    let counted: Vec<u64> = list["ballooned"].as_array().unwrap().iter().map(|row| row["balloons"].as_u64().unwrap()).collect();
    assert_eq!(counted.iter().filter(|n| **n > 0).count(), 2, "its sheet's count, as the list shows: {list}");
    let mut d = (**s.drawing("test").unwrap()).clone();
    let at = d.views.iter().position(|v| v.id == view).unwrap();
    Arc::make_mut(d.views.get_mut(at).unwrap()).sheet = second;
    s.doc_mut().put_drawing(Arc::new(d));
    assert_eq!(names(&s).len(), 3, "its view moved here");
    settled(&mut s);
}

/// A revision table has no rows a balloon reads, so it can't be filtered by them.
#[test]
fn a_revision_table_cant_show_only_what_is_ballooned() {
    let (mut s, ..) = placed();
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let table = s.execute("drawing.table.add", &json!({"sheet": sheet, "kind": "revision"})).unwrap()["table"].clone();
    let e = refused(&mut s, "drawing.table.edit", json!({"table": table, "set": {"filter": {"ballooned": "sheet"}}}));
    assert!(e.contains("parts list"), "{e}");
}

/// A balloon with no list says so, and reads the only one when there is one: the row its part is
/// counted in. Two lists leave it to choose, with the choices listed, until it names one. A list's
/// delete reports the balloon that named it and leaves the balloon. One undo step each.
#[test]
fn a_balloon_reads_its_row_in_a_parts_list() {
    let (mut s, view, [_, occurrence]) = placed();
    let balloon = add(&mut s, view, occurrence)["balloon"].as_str().unwrap().to_string();
    let alone = read(&mut s, &balloon);
    assert_eq!((&alone["row_status"], alone.get("item"), alone.get("parts_list")), (&json!("no_list"), None, None), "{alone}");

    let first = list(&mut s, json!({}));
    let read1 = read(&mut s, &balloon);
    assert_eq!((&read1["row_status"], &read1["item"], &read1["parts_list"]), (&json!("ok"), &json!("1"), &json!(first)), "{read1}");
    assert!(s.drawing("test").unwrap().balloons.by_id(ids::decode(&balloon).unwrap()).unwrap().parts_list.is_none(), "worked out, not saved");

    let second = list(&mut s, json!({"list": {"levels": "top"}}));
    let both = read(&mut s, &balloon);
    assert_eq!(both["row_status"], json!("no_list"), "{both}");
    assert_eq!(both["choices"].as_array().map(Vec::len), Some(2));

    let steps = s.undo.len();
    let named = run(&mut s, EDIT, json!({"balloon": balloon, "set": {"parts_list": second}}));
    assert_eq!((&named["changed"], s.undo.len()), (&json!(["parts_list"]), steps + 1), "{named}");
    assert_eq!(read(&mut s, &balloon)["parts_list"], json!(second));
    run(&mut s, EDIT, json!({"balloon": balloon, "set": {"parts_list": second}}));
    assert_eq!(s.undo.len(), steps + 1, "nothing changed, no step");
    assert!(refused(&mut s, EDIT, json!({"balloon": balloon, "set": {"parts_list": ids::encode(99)}})).contains("parts lists"));

    let gone = s.execute("drawing.table.delete", &json!({"table": second})).unwrap();
    assert_eq!(gone["balloons"], json!([balloon]), "{gone}");
    assert_eq!(read(&mut s, &balloon)["parts_list"], json!(first), "the only one left");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(read(&mut s, &balloon)["parts_list"], json!(second), "the undo brings its link back");
    run(&mut s, EDIT, json!({"balloon": balloon, "set": {"parts_list": null}}));
    assert_eq!(read(&mut s, &balloon)["row_status"], json!("no_list"));

    let on_add = run(
        &mut s,
        ADD,
        json!({"view": ids::encode(view), "edge": {"point": [40, 0, 0], "path": [occurrence]}, "at": [60, 40], "parts_list": first}),
    );
    assert_eq!(on_add["parts_list"], json!(first), "{on_add}");
    refused(&mut s, ADD, json!({"view": ids::encode(view), "edge": {"point": [40, 0, 0], "path": [occurrence]}, "at": [60, 40], "parts_list": "x"}));
}

/// A balloon follows its row: renumbered, it shows the new number. What the model does to the row
/// says what became of it, and never removes the balloon; undoing brings the number back.
#[test]
fn a_balloon_follows_its_row_through_the_model() {
    let (mut s, view, [component, occurrence]) = placed();
    let balloon = add(&mut s, view, occurrence)["balloon"].as_str().unwrap().to_string();
    list(&mut s, json!({}));
    assert_eq!(read(&mut s, &balloon)["item"], json!("1"));
    in_the_model(&mut s, "assembly.bom.renumber", json!({"levels": "flat", "start": 7}));
    assert_eq!(read(&mut s, &balloon)["item"], json!("7"), "renumbered");

    in_the_model(&mut s, "occurrence.bom_type", json!({"occurrence": occurrence, "bom_type": "reference"}));
    let reference = read(&mut s, &balloon);
    assert_eq!((&reference["row_status"], reference.get("item")), (&json!("reference"), None), "{reference}");
    assert!(reference["warnings"][0].as_str().is_some_and(|w| w.contains("reference")), "{reference}");
    in_the_model(&mut s, "edit.undo", json!({}));
    assert_eq!(read(&mut s, &balloon)["item"], json!("7"), "undone");

    in_the_model(&mut s, "occurrence.bom_type", json!({"occurrence": occurrence, "bom_type": "phantom"}));
    assert_eq!(read(&mut s, &balloon)["row_status"], json!("ok"), "a phantom's own bodies are a row of their own");
    in_the_model(&mut s, "edit.undo", json!({}));

    in_the_model(&mut s, "component.delete", json!({"component": component}));
    let deleted = read(&mut s, &balloon);
    assert_eq!(deleted["row_status"], json!("not_found"), "{deleted}");
    assert_eq!(s.drawing("test").unwrap().balloons.len(), 1, "the balloon stays");
    in_the_model(&mut s, "edit.undo", json!({}));
    assert_eq!(read(&mut s, &balloon)["item"], json!("7"), "the part back, its number back");
}

/// How many balloons point at each row of each parts list, as `drawing.inspect` gives them, by the
/// list's id.
fn ballooned(s: &mut Session) -> Vec<(String, Vec<(String, u64)>)> {
    let inspected = s.execute("drawing.inspect", &json!({})).unwrap();
    let rows = |list: &Value| -> Vec<(String, u64)> {
        list["ballooned"].as_array().unwrap().iter().map(|r| (r["item"].as_str().unwrap().into(), r["balloons"].as_u64().unwrap())).collect()
    };
    let lists = inspected["parts_lists"].as_array().unwrap();
    let mut by_id: Vec<_> = lists.iter().map(|list| (list["table"].as_str().unwrap().into(), rows(list))).collect();
    by_id.sort();
    by_id
}

/// Each row of a parts list counts the balloons that read it, 0 included, in the list's order: a
/// balloon reading another list, or none while two are on the sheet, counts for none, as does one
/// whose part is gone. Worked out on each read and never saved, and the same in the rows the sheet
/// draws.
#[test]
fn a_parts_list_counts_the_balloons_on_each_row() {
    let (mut s, view, [component, occurrence]) = placed();
    // A 10 mm pin of its own at x = 100, below the Bracket in the list.
    let pin = in_the_model(&mut s, "component.create", json!({"name": "Pin"}));
    in_the_model(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [100, 0, 0], "body_name": "Pin"}));
    let pin = pin["occurrence"].as_u64().unwrap();
    let first = list(&mut s, json!({}));
    let rows = |counts: [u64; 2]| vec![(first.clone(), vec![("1".to_string(), counts[0]), ("2".to_string(), counts[1])])];
    assert_eq!(ballooned(&mut s), rows([0, 0]), "every row, none ballooned");

    let on_bracket = add(&mut s, view, occurrence)["balloon"].as_str().unwrap().to_string();
    assert_eq!(ballooned(&mut s), rows([1, 0]));
    add(&mut s, view, occurrence);
    assert_eq!(ballooned(&mut s), rows([2, 0]), "two on one row");
    run(&mut s, ADD, json!({"view": ids::encode(view), "edge": {"point": [105, 0, 0], "path": [pin]}, "at": [-60, 40]}));
    assert_eq!(ballooned(&mut s), rows([2, 1]));
    // The rows the sheet draws hold the same counts, in the editor's column.
    let shown = s.execute("drawing.table.inspect", &json!({"table": first})).unwrap();
    let counts: Vec<u64> = shown["rows"].as_array().unwrap().iter().map(|row| row["balloons"].as_u64().unwrap()).collect();
    assert_eq!(counts, [2, 1], "{shown}");

    let second = list(&mut s, json!({}));
    let two = ballooned(&mut s);
    assert_eq!(two.iter().map(|(_, r)| r.iter().map(|(_, n)| n).sum::<u64>()).collect::<Vec<_>>(), [0, 0], "none names a list: none counts");
    run(&mut s, EDIT, json!({"balloon": on_bracket, "set": {"parts_list": second}}));
    let mut named =
        vec![(first.clone(), vec![("1".to_string(), 0), ("2".to_string(), 0)]), (second.clone(), vec![("1".to_string(), 1), ("2".to_string(), 0)])];
    named.sort();
    assert_eq!(ballooned(&mut s), named, "it counts on the list it names alone");
    s.execute("drawing.table.delete", &json!({"table": first})).unwrap();
    assert_eq!(ballooned(&mut s), vec![(second.clone(), vec![("1".to_string(), 2), ("2".to_string(), 1)])], "the only list again");

    in_the_model(&mut s, "component.delete", json!({"component": component}));
    assert_eq!(
        ballooned(&mut s),
        vec![(second.clone(), vec![("2".to_string(), 1)])],
        "the Bracket's balloons count for no row; the Pin keeps its number"
    );
    in_the_model(&mut s, "assembly.bom.renumber", json!({"levels": "flat", "start": 1}));
    assert_eq!(ballooned(&mut s), vec![(second, vec![("1".to_string(), 1)])], "nor for the row that takes the Bracket's number");
}

/// A list of the component the balloon's part is in reads it below that component; a list of the
/// component a balloon's path doesn't run through, or one deleted since, finds nothing.
#[test]
fn a_balloon_reads_a_components_list_below_it() {
    let (mut s, view, [component, occurrence]) = placed();
    let balloon = add(&mut s, view, occurrence)["balloon"].as_str().unwrap().to_string();
    list(&mut s, json!({"list": {"component": component}}));
    assert_eq!(read(&mut s, &balloon)["row_status"], json!("no_row"), "the assembly listed has no row");
    let drawing = ids::encode(s.open_drawing.unwrap());
    s.execute("drawing.close", &json!({})).unwrap();
    s.execute("component.delete", &json!({"component": component})).unwrap();
    s.execute("drawing.open", &json!({"drawing": drawing})).unwrap();
    assert_eq!(read(&mut s, &balloon)["row_status"], json!("not_found"));
}

/// A balloon on a parts list that a file made, listing another design's file, reads no row and says
/// why: it is never numbered from the design the drawing is in (`Session::drawn`). Not on inspect, not
/// on the sheet, and the list counts no balloons against this design's rows.
#[test]
fn a_balloon_on_a_list_of_a_linked_design_is_never_numbered() {
    let (mut s, view, [_, occurrence]) = placed();
    let balloon = add(&mut s, view, occurrence)["balloon"].as_str().unwrap().to_string();
    let table = list(&mut s, json!({}));
    assert_eq!(read(&mut s, &balloon)["row_status"], json!("ok"), "read from this design while it lists it");
    let mut d = (**s.drawing("test").unwrap()).clone();
    let linked = d.sources.iter().map(|source| source.id).max().unwrap() + 1;
    d.sources.push(solidcraft_doc::drawing::Source { id: linked, path: Some("plate.solidcraft".into()) });
    let at = d.tables.index_of(ids::decode(&table).unwrap()).unwrap();
    if let solidcraft_doc::drawing::table::Kind::PartsList(list) = &mut Arc::make_mut(d.tables.get_mut(at).unwrap()).kind {
        list.of.source = linked;
    }
    s.doc_mut().put_drawing(Arc::new(d));
    s.drawing("test").unwrap().validate().unwrap();

    let reply = read(&mut s, &balloon);
    assert_eq!((&reply["row_status"], reply.get("item"), &reply["parts_list"]), (&json!("unread"), None, &json!(table)), "{reply}");
    let warned = reply["warnings"].as_array().unwrap().iter().any(|w| w.as_str().is_some_and(|w| w.contains("linked design")));
    assert!(warned, "{reply}");
    let (_, word) = on_sheet(&mut s, &balloon);
    assert!(word["why"].as_str().is_some_and(|why| why.contains("linked design")), "{word}");
    let inspected = s.execute("drawing.inspect", &json!({})).unwrap();
    let listed = inspected["parts_lists"].as_array().unwrap().iter().find(|l| l["table"] == json!(table)).cloned().unwrap();
    assert_eq!(listed["ballooned"], Value::Null, "no rows counted from this design: {listed}");
}

/// That `reply` reads ok with its arrow on `p`, to within what the joints' solve places parts to.
fn ends_near(reply: &Value, p: [f64; 3]) {
    let point: Vec<f64> = reply["point"].as_array().unwrap_or_else(|| panic!("no point: {reply}")).iter().map(|x| x.as_f64().unwrap()).collect();
    assert!(reply["status"] == "ok" && point.iter().zip(p).all(|(a, b)| (a - b).abs() < 1e-6), "{reply}");
}

/// A balloon goes on a part of a view in a position of its own, and its arrow ends where that view
/// draws the edge (#13048): on [`hinge_pair`](crate::drawing_scene::tests::hinge_pair)'s view with the
/// leaf turned up 90° about the hinge line (y 20, z 0), the leaf's free bottom edge, (0..40, 40, 0) as
/// designed, is at y 20 + 0, z 0 + 20: its middle at (20, 20, 20), not the design's (20, 40, 0).
#[test]
fn a_balloon_on_a_posed_view_ends_where_the_view_draws_its_edge() {
    let (mut s, view, _) = crate::drawing_scene::tests::hinge_pair();
    let leaf = s.doc.occurrences.iter().find(|o| o.name.starts_with("Leaf")).map(|o| o.id).unwrap();
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(view), "set": {"pose": [{"joint": "Hinge", "values": [90]}]}}));
    let added = run(&mut s, ADD, json!({"view": ids::encode(view), "edge": {"point": [20, 40, 0], "path": [leaf]}, "at": [60, 40]}));
    ends_near(&added, [20.0, 20.0, 20.0]);
    ends_near(&run(&mut s, INSPECT, json!({"balloon": added["balloon"]})), [20.0, 20.0, 20.0]);
}

/// A balloon goes on a part of a view that draws an exploded view, and its arrow ends where that view
/// draws the edge: on [`two_cubes`](crate::drawing_scene::tests::two_cubes) with the second moved 30 mm
/// further along x, the second's bottom front edge, (30..40, 0, 0) assembled, has its middle at
/// (35 + 30, 0, 0).
#[test]
fn a_balloon_on_an_exploded_view_ends_where_the_view_draws_its_edge() {
    let (mut s, [_, second]) = crate::drawing_scene::tests::two_cubes();
    run(&mut s, "explode.create", json!({"name": "Apart", "moves": [{"occurrence": second, "translate": [30, 0, 0]}]}));
    run(&mut s, "drawing.create", json!({}));
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let p = json!({"sheet": sheet, "view": "front", "scale": "1:1", "position_mm": [150, 150], "exploded": "Apart"});
    let view = run(&mut s, "drawing.view.base", p)["view"].clone();
    let added = run(&mut s, ADD, json!({"view": view, "edge": {"point": [35, 0, 0], "path": [second]}, "at": [60, 40]}));
    ends_near(&added, [65.0, 0.0, 0.0]);
    ends_near(&run(&mut s, INSPECT, json!({"balloon": added["balloon"]})), [65.0, 0.0, 0.0]);
}

/// The balloon's group in the reply of `drawing.scene` for the first sheet (`Null` when it isn't
/// drawn), and the reply's word on it (`Null` when it isn't listed).
fn on_sheet(s: &mut Session, balloon: &str) -> (Value, Value) {
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let reply = s.execute("drawing.scene", &json!({"sheet": sheet})).unwrap();
    let schema = output_schema_for::<crate::schema::drawing_scene::SheetSceneResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    let wanted = ids::decode(balloon).unwrap();
    let group = reply["scene"]["groups"].as_array().unwrap().iter().find(|g| g["object"] == json!(wanted)).cloned();
    let word = reply["balloons"].as_array().into_iter().flatten().find(|b| b["balloon"] == json!(balloon)).cloned();
    (group.unwrap_or(Value::Null), word.unwrap_or(Value::Null))
}

fn items_of<'a>(group: &'a Value, kind: &str) -> Vec<&'a Value> {
    group["items"].as_array().into_iter().flatten().filter(|item| item["kind"] == json!(kind)).collect()
}

/// Where the balloon's arrowhead ends on the sheet.
fn tip_of(group: &Value) -> [f64; 2] {
    let at = &items_of(group, "fill")[0]["region"]["outer"]["segs"][0]["a"];
    [at[0].as_f64().unwrap(), at[1].as_f64().unwrap()]
}

/// The centre of the balloon's circle on the sheet, and its radius.
fn circle_of(group: &Value) -> (Value, Value) {
    let circle = items_of(group, "stroke").into_iter().find(|item| item["closed"] == json!(true)).unwrap();
    (circle["path"][0]["center"].clone(), circle["path"][0]["radius"].clone())
}

fn near(a: [f64; 2], b: [f64; 2]) -> bool {
    (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9
}

/// A balloon draws on its sheet after its view: a circle at its place from the view's centre, and a
/// leader to its edge's middle, worked out by hand. The view is centred on what it shows, 0 to 210
/// along X and 0 to 30 up, so at (200, 150) the middle of the bottom edge, (40, 0, 0), is at
/// (135, 135), and the balloon at (60, 40) from the view's centre is at (260, 190). Its number comes
/// with a list, follows the list, and goes when the list does; moving the view moves it all; an
/// export writes it and says where it stands; a delete takes it off the sheet.
#[test]
fn a_balloon_draws_on_its_sheet_with_its_number_and_its_leader() {
    let (mut s, view, [_, occurrence]) = placed();
    let balloon = add(&mut s, view, occurrence)["balloon"].as_str().unwrap().to_string();

    let (group, word) = on_sheet(&mut s, &balloon);
    let said = (group["kind"].as_str(), &word["drawn"], &word["status"], &word["row_status"]);
    assert_eq!(said, (Some("balloon"), &json!(true), &json!("ok"), &json!("no_list")), "{word}");
    assert!(word["why"].as_str().is_some_and(|why| why.contains("no parts list")), "{word}");
    assert!(items_of(&group, "text").is_empty(), "no number yet: {group}");
    assert_eq!(circle_of(&group), (json!([260.0, 190.0]), json!(5.0)), "{group}");
    assert!(near(tip_of(&group), [135.0, 135.0]), "{group}");

    let table = list(&mut s, json!({}));
    let (group, word) = on_sheet(&mut s, &balloon);
    assert_eq!((&items_of(&group, "text")[0]["text"], &word["item"], &word["row_status"]), (&json!("1"), &json!("1"), &json!("ok")), "{word}");
    assert!(word.get("why").is_none(), "{word}");

    let mut d = (**s.drawing("test").unwrap()).clone();
    Arc::make_mut(d.views.first_mut().unwrap()).place = ViewPlace::At([220.0, 140.0]);
    s.doc_mut().put_drawing(Arc::new(d));
    let (moved, _) = on_sheet(&mut s, &balloon);
    assert!(near(tip_of(&moved), [155.0, 125.0]), "moved with its view: {moved}");
    assert_eq!(circle_of(&moved).0, json!([280.0, 180.0]), "{moved}");

    let exported = s.execute("drawing.export", &json!({"sheet": ids::encode(s.drawing("test").unwrap().sheets[0].id)})).unwrap();
    assert_eq!((&exported["balloons"][0]["drawn"], &exported["balloons"][0]["item"]), (&json!(true), &json!("1")), "{exported}");
    assert!(exported["svg"].as_str().is_some_and(|svg| svg.contains("data-kind=\"balloon\"")), "its kind in the file");

    s.execute("drawing.table.delete", &json!({"table": table})).unwrap();
    let (group, word) = on_sheet(&mut s, &balloon);
    assert!(items_of(&group, "text").is_empty() && word["row_status"] == json!("no_list"), "{word}");

    let drawing = ids::encode(s.open_drawing.unwrap());
    s.execute("selection.delete", &json!({"items": [{"type": "drawing", "drawing": drawing, "object": balloon}]})).unwrap();
    assert_eq!(on_sheet(&mut s, &balloon), (Value::Null, Value::Null), "gone from the sheet and its list");
}

/// A balloon whose edge is gone stays where it is, with its circle and its number and no leader, and
/// says it is lost; put back, its leader returns.
#[test]
fn a_lost_balloon_keeps_its_circle_and_number() {
    let (mut s, view, [_, occurrence]) = placed();
    let balloon = add(&mut s, view, occurrence)["balloon"].as_str().unwrap().to_string();
    list(&mut s, json!({}));
    assert_eq!(items_of(&on_sheet(&mut s, &balloon).0, "fill").len(), 1, "its arrowhead");
    let mut d = (**s.drawing("test").unwrap()).clone();
    let was = d.clone();
    Arc::make_mut(d.balloons.first_mut().unwrap()).edge.name = "gone".into();
    s.doc_mut().put_drawing(Arc::new(d));
    let (group, word) = on_sheet(&mut s, &balloon);
    assert_eq!((&word["status"], &word["drawn"]), (&json!("lost"), &json!(true)), "{word}");
    assert!(items_of(&group, "fill").is_empty(), "no arrowhead: {group}");
    assert_eq!(items_of(&group, "stroke").len(), 1, "only its circle: {group}");
    assert_eq!(items_of(&group, "text")[0]["text"], json!("1"), "{group}");
    assert_eq!(circle_of(&group).0, json!([260.0, 190.0]), "where it was: {group}");
    s.doc_mut().put_drawing(Arc::new(was));
    assert_eq!(items_of(&on_sheet(&mut s, &balloon).0, "fill").len(), 1, "back");
}

/// The sheet reads a balloon's row by the rule `drawing.balloon.inspect` reads it by: the same word
/// and number for no list, a list's row, a reference, a part deleted and a list with no row for it.
#[test]
fn the_sheet_and_inspect_read_a_balloons_row_alike() {
    let (mut s, view, [component, occurrence]) = placed();
    let balloon = add(&mut s, view, occurrence)["balloon"].as_str().unwrap().to_string();
    let alike = |s: &mut Session, want: &str| {
        let inspected = read(s, &balloon);
        let (_, word) = on_sheet(s, &balloon);
        assert_eq!((&word["row_status"], word.get("item")), (&inspected["row_status"], inspected.get("item")), "{word} {inspected}");
        assert_eq!(word["row_status"], json!(want), "{word}");
    };
    alike(&mut s, "no_list");
    let first = list(&mut s, json!({}));
    alike(&mut s, "ok");
    in_the_model(&mut s, "occurrence.bom_type", json!({"occurrence": occurrence, "bom_type": "reference"}));
    alike(&mut s, "reference");
    in_the_model(&mut s, "edit.undo", json!({}));
    in_the_model(&mut s, "component.delete", json!({"component": component}));
    alike(&mut s, "not_found");
    in_the_model(&mut s, "edit.undo", json!({}));
    s.execute("drawing.table.delete", &json!({"table": first})).unwrap();
    list(&mut s, json!({"list": {"component": component}}));
    alike(&mut s, "no_row");
}

/// A sheet's scene once nothing is waiting, as the window asks for it.
fn settled(s: &mut Session, sheet: u64) -> crate::drawing_scene::SheetView {
    let mut answer = crate::drawing_scene::extract(s, sheet).unwrap();
    while crate::drawing_scene::step(s) || answer.waiting_for_fonts {
        answer = crate::drawing_scene::extract(s, sheet).unwrap();
    }
    crate::drawing_scene::extract(s, sheet).unwrap()
}

fn built(s: &Session, sheet: u64) -> solidcraft_geom::paper::Scene {
    crate::drawing_scene::build(s, &s.drawing("test").unwrap().clone(), sheet).unwrap().scene
}

/// The provider draws a balloon as a build does, and reads it again only when it or what it reads
/// changes: a new list gives it a number, an edit moves it, and a step with nothing changed reads
/// nothing.
#[test]
fn the_provider_keeps_a_balloon_until_what_it_reads_changes() {
    let (mut s, view, [_, occurrence]) = placed();
    let balloon = ids::decode(add(&mut s, view, occurrence)["balloon"].as_str().unwrap()).unwrap();
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let first = settled(&mut s, sheet);
    assert_eq!(*first.scene, built(&s, sheet), "as a build draws it");
    assert!(first.stale_balloons.is_empty() && first.balloons.iter().any(|b| b.balloon == balloon && b.drawn));
    let again = settled(&mut s, sheet);
    assert_eq!(again.generation, first.generation, "nothing read again");

    list(&mut s, json!({}));
    let numbered = crate::drawing_scene::extract(&mut s, sheet).unwrap();
    assert_eq!((numbered.stale_balloons.as_slice(), numbered.stale_dimensions.len()), ([balloon].as_slice(), 0), "a list to read");
    let numbered = settled(&mut s, sheet);
    assert_eq!(*numbered.scene, built(&s, sheet));
    assert_ne!(numbered.generation, first.generation);
    assert!(numbered.balloons.iter().any(|b| b.row.item() == Some("1")));

    run(&mut s, EDIT, json!({"balloon": ids::encode(balloon), "set": {"at": [70, 50]}}));
    let moved = settled(&mut s, sheet);
    assert_ne!(moved.generation, numbered.generation);
    assert_eq!(*moved.scene, built(&s, sheet));
}

/// Centre annotations, balloons and their table share the one-shot and retained sheet without
/// losing one another when either annotation changes.
#[test]
fn a_centre_line_and_balloon_keep_their_groups_and_table_in_the_cached_sheet() {
    let (mut s, view, [_, occurrence]) = placed();
    let balloon = add(&mut s, view, occurrence)["balloon"].as_str().unwrap().to_owned();
    let table = list(&mut s, json!({}));
    let line = run(
        &mut s,
        "drawing.center_line.add",
        json!({"view": ids::encode(view), "a": {"point": [0, 0, 0], "path": [occurrence]},
               "b": {"point": [80, 0, 0], "path": [occurrence]}, "overshoot_mm": 2.0}),
    )["line"]
        .as_str()
        .unwrap()
        .to_owned();
    let (balloon_id, line_id, table_id) = (ids::decode(&balloon).unwrap(), ids::decode(&line).unwrap(), ids::decode(&table).unwrap());
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let group = |scene: &solidcraft_geom::paper::Scene, id| scene.groups.iter().find(|group| group.object == id).unwrap().clone();
    let first = settled(&mut s, sheet);
    assert_eq!(*first.scene, built(&s, sheet));
    assert!(first.balloons.iter().any(|b| b.balloon == balloon_id && b.drawn && b.row.item() == Some("1")));
    assert!(first.tables.iter().any(|t| t.table == table_id && t.drawn));
    let centre = group(&first.scene, line_id);
    let _ = group(&first.scene, balloon_id);
    let _ = group(&first.scene, table_id);

    run(&mut s, EDIT, json!({"balloon": balloon, "set": {"at": [70, 50]}}));
    let moved = settled(&mut s, sheet);
    assert_eq!(*moved.scene, built(&s, sheet));
    assert_eq!(group(&moved.scene, line_id), centre);
    assert_ne!(group(&moved.scene, balloon_id), group(&first.scene, balloon_id));
    assert!(moved.tables.iter().any(|t| t.table == table_id && t.drawn));

    run(&mut s, "drawing.center_line.edit", json!({"line": line, "overshoot_mm": 4.0}));
    let edited = settled(&mut s, sheet);
    assert_eq!(*edited.scene, built(&s, sheet));
    assert_ne!(group(&edited.scene, line_id), centre);
    assert_eq!(group(&edited.scene, balloon_id), group(&moved.scene, balloon_id));
    let exported = s.execute("drawing.export", &json!({"sheet": ids::encode(sheet)})).unwrap();
    let svg = exported["svg"].as_str().unwrap();
    assert!(svg.contains("data-kind=\"balloon\"") && svg.contains("data-kind=\"centre_line\"") && svg.contains("data-kind=\"parts_list\""));
    assert!(exported["balloons"].as_array().unwrap().iter().any(|b| b["balloon"] == json!(balloon) && b["drawn"] == json!(true)));
    assert!(exported["tables"].as_array().unwrap().iter().any(|t| t["table"] == json!(table) && t["drawn"] == json!(true)));
}

/// A held deferred drawing keeps a balloon as it keeps its dimensions: closed during a model change
/// and opened again, it shows the balloon as it was and lists it out of date, and a background
/// export writes the same; updated, the balloon is read again.
#[test]
fn a_held_drawing_keeps_its_balloons_and_exports_them_from_a_scratch_copy() {
    let (mut s, view, [_, occurrence]) = placed();
    let id = ids::decode(add(&mut s, view, occurrence)["balloon"].as_str().unwrap()).unwrap();
    list(&mut s, json!({}));
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let drawing = json!({"drawing": ids::encode(s.open_drawing.unwrap())});
    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    run(&mut s, "drawing.update", json!({}));
    let before = settled(&mut s, sheet);
    run(&mut s, "drawing.close", json!({}));
    let more = json!({"length": 10, "width": 10, "height": 10, "corner": [300, 0, 0], "operation": "new", "body_name": "More"});
    run(&mut s, "solid.box", more);
    run(&mut s, "drawing.open", drawing);

    let group = |scene: &solidcraft_geom::paper::Scene| serde_json::to_string(scene.groups.iter().find(|g| g.object == id).unwrap()).unwrap();
    let held = settled(&mut s, sheet);
    assert_eq!(group(&held.scene), group(&before.scene), "as it was");
    let svg = json!({"sheet": ids::encode(sheet), "format": "svg"});
    let there = s.scratch_as_shown().execute("drawing.export", &svg).unwrap();
    let here = run(&mut s, "drawing.export", svg);
    assert!(here["out_of_date"].as_array().unwrap().contains(&json!(ids::encode(id))), "{here}");
    assert_eq!((&there["svg"], &there["out_of_date"], &there["balloons"]), (&here["svg"], &here["out_of_date"], &here["balloons"]));

    run(&mut s, "drawing.update", json!({}));
    let now = settled(&mut s, sheet);
    assert_eq!(*now.scene, built(&s, sheet));
    let listed = run(&mut s, "drawing.export", json!({"sheet": ids::encode(sheet)}));
    assert!(!listed["out_of_date"].as_array().into_iter().flatten().any(|v| *v == json!(ids::encode(id))), "{listed}");
}

/// A view's `hide_bodies` leaves out one body of a part (#22107): a balloon on it is refused in words
/// that name the body and its path, on the view and on a view projected from it (naming the parent),
/// and the drawing is left as it was; one added before warns until the edit is undone. Hiding another
/// body refuses nothing.
#[test]
fn a_balloon_is_refused_on_a_body_its_view_leaves_out() {
    let (mut s, view, [_, bracket]) = placed();
    let v = ids::encode(view);
    let id = add(&mut s, view, bracket)["balloon"].clone();
    run(&mut s, "drawing.view.edit", json!({"view": v, "set": {"hide_bodies": [{"body": "Base"}]}}));
    assert!(run(&mut s, INSPECT, json!({"balloon": id}))["warnings"].is_null(), "another body is hidden");
    run(&mut s, "drawing.view.edit", json!({"view": v, "set": {"hide_bodies": [{"path": [bracket], "body": "Box"}]}}));
    let words = format!("its hide leaves out body `Box` at occurrence path [{bracket}]");
    let warned = run(&mut s, INSPECT, json!({"balloon": id}));
    assert_eq!(warned["warnings"], json!([format!("view {v} doesn't draw this part now: {words}")]), "{warned}");
    let projected = run(&mut s, "drawing.view.projected", json!({"parent": v, "side": "right"}))["view"].as_str().unwrap().to_string();
    let before = saved(&s);
    let on = |view: &str| json!({"view": view, "edge": {"point": [40, 0, 0], "path": [bracket]}, "at": [60, 40]});
    let e = refused(&mut s, ADD, on(&v));
    assert!(e.contains(&format!("view {v} doesn't draw that part: {words}")), "{e}");
    let e = refused(&mut s, ADD, on(&projected));
    assert!(e.contains(&format!("view {projected} doesn't draw that part: {words} (set on view {v})")), "{e}");
    assert_eq!(saved(&s), before);
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert!(run(&mut s, INSPECT, json!({"balloon": id}))["warnings"].is_null());
}

/// The W23 assembly sheet's test assembly (#11773), from its command script, and the occurrences
/// the script names: the plate, the first screw, the two holders and the block placed in each.
fn assembly_sheet() -> (Session, [u64; 5]) {
    let (session, named) = crate::tests::w23_assembly_sheet();
    (session, ["plate", "screw", "first_holder", "second_holder", "block"].map(|name| named[name]))
}

/// Balloons on the assembly sheet's top view and the drawing's revision rows, through model edits
/// made with the drawing closed, their undo and redo, and save and reopen: a balloon follows its
/// occurrence; the second holder's balloon reads lost when that holder is deleted, and is never
/// moved to the first holder or removed; the drawing's saved record and its revision rows never
/// change with the model.
#[test]
fn balloons_on_the_assembly_sheet_follow_the_model_and_its_revision_rows_stay() {
    let (mut s, [plate, screw, first, second, block]) = assembly_sheet();
    run(&mut s, "drawing.create", json!({}));
    let top = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "top", "scale": "1:2", "position_mm": [150, 150]}))["view"].clone();
    let drawing = s.drawing("test").unwrap().id;

    // Four balloons: the plate's top front edge, the first screw's top rim, and the block by its
    // top front edge through each holder.
    let put = |s: &mut Session, point: [f64; 3], path: Value, at: [f64; 2]| {
        let reply = run(s, ADD, json!({"view": top, "edge": {"point": point, "path": path}, "at": at}));
        assert_eq!((&reply["status"], &reply["occurrence"]), (&json!("ok"), &path), "{reply}");
        reply
    };
    let on_plate = put(&mut s, [60.0, 0.0, 10.0], json!([plate]), [-60.0, -50.0]);
    let on_screw = put(&mut s, [8.0, 5.0, 30.0], json!([screw]), [-70.0, 40.0]);
    let on_first = put(&mut s, [50.0, 10.0, 40.0], json!([first, block]), [0.0, 60.0]);
    let on_second = put(&mut s, [50.0, 50.0, 40.0], json!([second, block]), [40.0, 60.0]);
    ends_at(&on_plate, [60.0, 0.0, 10.0]);
    ends_at(&on_first, [50.0, 10.0, 40.0]);
    ends_at(&on_second, [50.0, 50.0, 40.0]);
    assert_ne!(on_first["record"]["edge"], on_second["record"]["edge"], "one block, two placements, two balloons");
    let balloons = [&on_plate, &on_screw, &on_first, &on_second].map(|b| b["balloon"].clone());

    // Revision rows 1, 2 and 3; row 2 deleted: 1 and 3 stay, and the next is still 4.
    let mut rows = Vec::new();
    for (description, date) in [("First issue", "2026-11-03"), ("Withdrawn", "2026-11-04"), ("Holder moved", "2026-11-05")] {
        rows.push(run(&mut s, "drawing.revision.add", json!({"set": {"description": description, "designer": "BS", "date": date}}))["row"].clone());
    }
    run(&mut s, "drawing.revision.delete", json!({"row": rows[1]}));
    let revisions = run(&mut s, "drawing.inspect", json!({}))["revisions"].clone();
    let numbers: Vec<&str> = revisions["rows"].as_array().unwrap().iter().map(|r| r["revision"].as_str().unwrap()).collect();
    assert_eq!((numbers, revisions["next"].as_str()), (vec!["1", "3"], Some("4")), "{revisions}");

    // The model is edited with the drawing closed, then the drawing is opened again.
    let record = saved(&s);
    let on_the_model = crate::drawing_scene::tests::in_the_model;
    let read = |s: &mut Session| balloons.clone().map(|b| run(s, INSPECT, json!({"balloon": b})));
    let statuses = |reads: &[Value; 4]| reads.clone().map(|r| r["status"].as_str().unwrap().to_string());
    let ok = ["ok", "ok", "ok", "ok"].map(String::from);

    // The second holder moved 30 mm along Y: its balloon's arrow follows, the others stay.
    on_the_model(&mut s, "occurrence.move", json!({"occurrence": second, "space": "world", "translate": [0, 30, 0]}));
    let moved = read(&mut s);
    assert_eq!(statuses(&moved), ok);
    ends_at(&moved[0], [60.0, 0.0, 10.0]);
    ends_at(&moved[2], [50.0, 10.0, 40.0]);
    ends_at(&moved[3], [50.0, 80.0, 40.0]);
    assert_eq!(saved(&s), record, "a model edit leaves the drawing's record alone");
    on_the_model(&mut s, "edit.undo", json!({}));
    ends_at(&read(&mut s)[3], [50.0, 50.0, 40.0]);

    // The second holder deleted: its balloon is lost, says why, keeps its occurrence and is still
    // there; the others stay ok.
    on_the_model(&mut s, "selection.delete", json!({"occurrences": [second]}));
    let gone = read(&mut s);
    assert_eq!(statuses(&gone), ["ok", "ok", "ok", "lost"].map(String::from), "{gone:?}");
    assert!(gone[3]["why"].is_string(), "{}", gone[3]);
    assert_eq!(gone[3]["occurrence"], json!([second, block]), "never moved to the first holder");
    assert_eq!(gone[3]["record"], on_second["record"], "never removed or changed");
    ends_at(&gone[2], [50.0, 10.0, 40.0]);
    assert_eq!(saved(&s), record);

    // Saved with the holder deleted and opened again: the same record, statuses and revisions.
    let mut opened = crate::drawing_scene::tests::reopened(&mut s, drawing, "assembly.solidcraft");
    assert_eq!(saved(&opened), record, "opened again");
    let again = read(&mut opened);
    assert_eq!(statuses(&again), statuses(&gone));
    for (was, is) in gone.iter().zip(&again) {
        assert_eq!((&is["record"], &is["occurrence"]), (&was["record"], &was["occurrence"]), "{is}");
    }
    assert_eq!(run(&mut opened, "drawing.inspect", json!({}))["revisions"], revisions, "revision rows opened again");

    // Undone: the second holder and its balloon are back; redone, lost again; undone once more.
    on_the_model(&mut s, "edit.undo", json!({}));
    let back = read(&mut s);
    assert_eq!(statuses(&back), ok, "{back:?}");
    ends_at(&back[3], [50.0, 50.0, 40.0]);
    on_the_model(&mut s, "edit.redo", json!({}));
    assert_eq!(statuses(&read(&mut s))[3], "lost");
    on_the_model(&mut s, "edit.undo", json!({}));
    assert_eq!(statuses(&read(&mut s)), ok);

    // Through every model edit, the drawing's record and its revision rows are as they were.
    assert_eq!(saved(&s), record);
    assert_eq!(run(&mut s, "drawing.inspect", json!({}))["revisions"], revisions);
}

/// Recipe 4 of #11773 (W23-AS-04), on #11897: on the assembly sheet's first-level parts list, a
/// balloon through either holder to its block reads HL-300's row, item 2. The second holder deleted,
/// its balloon is lost and its row not found, and it is never moved to the first holder or removed;
/// undone, both read item 2 again. With HL-300 a phantom, both read BL-200's row. Every model edit
/// is made with the drawing closed.
#[test]
fn balloons_on_the_assembly_sheet_read_their_holders_row() {
    let (mut s, [_, _, first, second, block]) = assembly_sheet();
    run(&mut s, "assembly.bom.renumber", json!({"levels": "top"}));
    run(&mut s, "drawing.create", json!({}));
    let top = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "top", "scale": "1:2", "position_mm": [150, 150]}))["view"].clone();
    let parts_list = list(&mut s, json!({"list": {"levels": "top"}}));
    let put = |s: &mut Session, point: [f64; 3], holder: u64, at: [f64; 2]| {
        let reply = run(s, ADD, json!({"view": top, "edge": {"point": point, "path": [holder, block]}, "at": at}));
        reply["balloon"].as_str().unwrap().to_string()
    };
    let balloons = [put(&mut s, [50.0, 10.0, 40.0], first, [0.0, 60.0]), put(&mut s, [50.0, 50.0, 40.0], second, [40.0, 60.0])];
    let paper = |s: &mut Session, balloon: &str, item: Option<&str>, lost: bool| {
        let (group, word) = on_sheet(s, balloon);
        assert_eq!(group["kind"], "balloon");
        assert_eq!(word["drawn"], json!(true), "{word}");
        assert_eq!(word["status"], if lost { "lost" } else { "ok" }, "{word}");
        assert_eq!(word["row_status"], if lost { "not_found" } else { "ok" }, "{word}");
        let texts = items_of(&group, "text");
        assert_eq!(texts.iter().map(|i| i["text"].as_str().unwrap()).collect::<Vec<_>>(), item.into_iter().collect::<Vec<_>>());
        assert_eq!(items_of(&group, "fill").len(), if lost { 0 } else { 1 }, "{group}");
        if lost {
            assert_eq!(items_of(&group, "stroke").len(), 1, "the lost balloon keeps its circle");
        }
        circle_of(&group).0
    };
    // Each balloon as {status, row_status, item, parts_list, occurrence}.
    let rows = |s: &mut Session| {
        balloons.clone().map(|b| {
            let r = read(s, &b);
            json!({"status": r["status"], "row_status": r["row_status"], "item": r["item"], "parts_list": r["parts_list"], "occurrence": r["occurrence"]})
        })
    };
    let row =
        |holder: u64, item: Value| json!({"status": "ok", "row_status": "ok", "item": item, "parts_list": parts_list, "occurrence": [holder, block]});
    assert_eq!(rows(&mut s), [row(first, json!("2")), row(second, json!("2"))]);
    let first_centre = paper(&mut s, &balloons[0], Some("2"), false);
    let second_centre = paper(&mut s, &balloons[1], Some("2"), false);
    assert_ne!(first_centre, second_centre);
    let with_drawing_closed = crate::drawing_scene::tests::in_the_model;

    // The second holder deleted: its balloon is lost, its row not found; still its own and still there.
    with_drawing_closed(&mut s, "selection.delete", json!({"occurrences": [second]}));
    let [kept, gone] = rows(&mut s);
    assert_eq!(kept, row(first, json!("2")));
    assert_eq!((&gone["status"], &gone["row_status"]), (&json!("lost"), &json!("not_found")), "{gone}");
    assert_eq!(gone["occurrence"], json!([second, block]), "never moved to the first holder");
    assert_eq!(s.drawing("test").unwrap().balloons.len(), 2, "never removed");
    assert_eq!(paper(&mut s, &balloons[0], Some("2"), false), first_centre);
    assert_eq!(paper(&mut s, &balloons[1], None, true), second_centre);
    with_drawing_closed(&mut s, "edit.undo", json!({}));
    assert_eq!(rows(&mut s), [row(first, json!("2")), row(second, json!("2"))], "undone");
    assert_eq!(paper(&mut s, &balloons[0], Some("2"), false), first_centre);
    assert_eq!(paper(&mut s, &balloons[1], Some("2"), false), second_centre);

    // HL-300 a phantom: both balloons read BL-200's row, with the item the list gives it.
    with_drawing_closed(&mut s, "component.metadata.set", json!({"component": "Holder", "bom_type": "phantom"}));
    let listed = with_drawing_closed(&mut s, "assembly.bom", json!({"levels": "top"}));
    let block_row = listed["rows"].as_array().unwrap().iter().find(|r| r["part_number"] == "BL-200").unwrap();
    let item = match &block_row["item"] {
        Value::Number(n) => json!(n.to_string()),
        other => other.clone(),
    };
    assert!(item.is_string(), "BL-200 has an item on the first level: {listed}");
    assert_eq!(rows(&mut s), [row(first, item.clone()), row(second, item.clone())]);
    for balloon in &balloons {
        paper(&mut s, balloon, Some(item.as_str().unwrap()), false);
    }
}

/// On the W23 assembly sheet, a balloon on a block inside the hidden second holder is refused.
/// The refusal keeps the drawing unchanged. A visible holder still accepts a balloon,
/// and the hidden holder accepts one once its view shows it again. Hiding that holder later keeps
/// the existing balloon on its occurrence and reports a warning until undo.
#[test]
fn the_assembly_sheet_refuses_a_balloon_on_its_hidden_second_holder() {
    let (mut s, [_, _, first, second, block]) = assembly_sheet();
    run(&mut s, "drawing.create", json!({}));
    let top = run(
        &mut s,
        "drawing.view.base",
        json!({
            "sheet": "Sheet 1",
            "view": "top",
            "scale": "1:2",
            "position_mm": [150, 150],
            "hide": [[second]]
        }),
    )["view"]
        .clone();
    let view = top.as_str().unwrap().to_owned();

    let on = |holder: u64, point: [f64; 3], at: [f64; 2]| {
        json!({
            "view": top,
            "edge": {"point": point, "path": [holder, block]},
            "at": at
        })
    };

    let before = saved(&s);
    let error = refused(&mut s, ADD, on(second, [50.0, 50.0, 40.0], [40.0, 60.0]));
    let reason = format!("view {view} doesn't draw that part: its hide leaves out occurrence path [{second}]");
    assert!(error.contains(&reason), "{error}");
    assert_eq!(saved(&s), before, "a refused balloon must not change the drawing");

    let first_balloon = run(&mut s, ADD, on(first, [50.0, 10.0, 40.0], [0.0, 60.0]));
    assert_eq!(first_balloon["status"], "ok", "{first_balloon}");
    assert_eq!(first_balloon["occurrence"], json!([first, block]), "{first_balloon}");

    run(&mut s, "drawing.view.edit", json!({"view": top, "set": {"hide": null}}));

    let second_balloon = run(&mut s, ADD, on(second, [50.0, 50.0, 40.0], [40.0, 60.0]));
    assert_eq!(second_balloon["status"], "ok", "{second_balloon}");
    assert_eq!(second_balloon["occurrence"], json!([second, block]), "{second_balloon}");
    assert_ne!(first_balloon["balloon"], second_balloon["balloon"], "different holders keep distinct balloon ids");

    let id = second_balloon["balloon"].clone();
    let before_hide = run(&mut s, INSPECT, json!({"balloon": id}));
    assert!(before_hide["warnings"].is_null(), "{before_hide}");
    run(&mut s, "drawing.view.edit", json!({"view": top, "set": {"hide": [[second]]}}));
    let warned = run(&mut s, INSPECT, json!({"balloon": id}));
    assert_eq!(warned["balloon"], id, "{warned}");
    assert_eq!(warned["occurrence"], json!([second, block]), "{warned}");
    assert_eq!(warned["record"], before_hide["record"], "the balloon is not rewritten");
    assert_eq!(warned["status"], "ok", "{warned}");
    let reason = format!("view {view} doesn't draw this part now: its hide leaves out occurrence path [{second}]");
    assert_eq!(warned["warnings"], json!([reason]), "{warned}");
    assert_eq!(s.drawing("test").unwrap().balloons.len(), 2);
    run(&mut s, "edit.undo", json!({}));
    let restored = run(&mut s, INSPECT, json!({"balloon": id}));
    assert_eq!(restored["record"], before_hide["record"]);
    assert_eq!(restored["occurrence"], json!([second, block]));
    assert!(restored["warnings"].is_null(), "{restored}");
}

/// `drawing.balloon.edit` supports manual arrow tip adjustment (`set.tip`), resetting back to the
/// model edge (`set.tip: null`), and adjusting `set.along`; `BalloonState.tip_mm` reflects the
/// effective sheet-space tip position and refuses out-of-range coordinates.
#[test]
fn balloon_edit_moves_tip_and_along_and_resets_to_edge() {
    use solidcraft_geom::Vec2Geom;
    let (mut s, view, [_, bracket]) = placed();
    let balloon_str = add(&mut s, view, bracket)["balloon"].as_str().unwrap().to_string();
    let balloon_id = ids::decode(&balloon_str).unwrap();
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let view_centre = s.drawing("test").unwrap().view_centre(view).unwrap();

    let initial = settled(&mut s, sheet);
    let initial_tip =
        initial.balloons.iter().find(|b| b.balloon == balloon_id).and_then(|b| b.tip_mm).expect("resolved balloon exposes its arrow tip on paper");

    // 1. Move the arrow tip manually via `set.tip` (in mm from view centre).
    let target_view_tip = [22.5, -14.0];
    let edited = run(&mut s, EDIT, json!({"balloon": balloon_str, "set": {"tip": target_view_tip}}));
    assert_eq!(edited["changed"], json!(["tip"]), "{edited}");
    let after_tip = settled(&mut s, sheet);
    let moved_tip =
        after_tip.balloons.iter().find(|b| b.balloon == balloon_id).and_then(|b| b.tip_mm).expect("manually moved balloon exposes its new arrow tip");
    let expected_sheet_tip = view_centre + cad_values::Vec2::from(target_view_tip);
    assert!((moved_tip - expected_sheet_tip).len2() < 1e-12, "got {moved_tip:?}, want {expected_sheet_tip:?}");

    // 2. Hostile / out-of-range tip and along values are cleanly refused.
    let bad_tip = refused(&mut s, EDIT, json!({"balloon": balloon_str, "set": {"tip": [1.0e9, 0.0]}}));
    assert!(bad_tip.contains("arrow tip"), "{bad_tip}");
    let bad_along = refused(&mut s, EDIT, json!({"balloon": balloon_str, "set": {"along": 1.5}}));
    assert!(bad_along.contains("from 0 to 1"), "{bad_along}");

    // 3. Reset `tip` to `null` and verify it snaps back to the automatic model edge tip.
    let reset = run(&mut s, EDIT, json!({"balloon": balloon_str, "set": {"tip": null}}));
    assert_eq!(reset["changed"], json!(["tip"]), "{reset}");
    let after_reset = settled(&mut s, sheet);
    let reset_tip = after_reset.balloons.iter().find(|b| b.balloon == balloon_id).and_then(|b| b.tip_mm).expect("reset balloon still has edge tip");
    assert!((reset_tip - initial_tip).len2() < 1e-12, "reset should return to {initial_tip:?}, got {reset_tip:?}");

    // 4. Editing `along` updates the edge parameter and moves the tip along the edge.
    let along_res = run(&mut s, EDIT, json!({"balloon": balloon_str, "set": {"along": 0.25}}));
    assert_eq!(along_res["changed"], json!(["along"]), "{along_res}");
    assert_eq!(read(&mut s, &balloon_str)["record"]["along"], json!(0.25));

    // 5. Undo reverts `along`, `reset`, and manual `tip` cleanly.
    run(&mut s, "edit.undo", json!({}));
    assert!(read(&mut s, &balloon_str)["record"].get("along").is_none());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(read(&mut s, &balloon_str)["record"]["tip"], json!(target_view_tip));
    run(&mut s, "edit.undo", json!({}));
    assert!(read(&mut s, &balloon_str)["record"].get("tip").is_none());
}

/// The pick is one quarter along an 80 mm edge. Translating its occurrence by 30 mm
/// takes the tip to x = 50, even after the design is reopened.
#[test]
fn picked_balloon_follows_its_occurrence_through_reopen() {
    let (mut s, view, [_, bracket]) = placed();
    let drawing = s.drawing("test").unwrap().id;
    let edge = json!({"point": [20, 0, 0], "path": [bracket]});
    let added = run(&mut s, ADD, json!({"view": ids::encode(view), "edge": edge, "at": [60, 40], "at_edge": "picked"}));
    ends_at(&added, [20.0, 0.0, 0.0]);
    let id = added["balloon"].as_str().unwrap();
    in_the_model(&mut s, "occurrence.move", json!({"occurrence": bracket, "space": "world", "move_grounded": true, "translate": [30, 0, 0]}));
    ends_at(&read(&mut s, id), [50.0, 0.0, 0.0]);
    let mut opened = crate::drawing_scene::tests::reopened(&mut s, drawing, "picked-balloon.solidcraft");
    let again = read(&mut opened, id);
    assert_eq!(again["record"], added["record"]);
    assert_eq!(again["occurrence"], json!([bracket]));
    ends_at(&again, [50.0, 0.0, 0.0]);
}

/// Components made where they are placed, each a box `[length, width, height]` from `corner` and
/// placed again once for each `translate` of its copies; then a front view of them. The session, the
/// view, and each component's occurrences, the one it was made with first.
fn parts(made: &[(&str, [f64; 3], [f64; 3], &[[f64; 3]])]) -> (Session, u64, Vec<Vec<u64>>) {
    let mut s = Session::default();
    let mut occurrences = Vec::new();
    for (name, [length, width, height], corner, copies) in made {
        let created = run(&mut s, "component.create", json!({"name": name}));
        let first = created["occurrence"].as_u64().unwrap();
        run(
            &mut s,
            "solid.box",
            json!({"length": length, "width": width, "height": height, "corner": corner, "operation": "new", "body_name": name}),
        );
        run(&mut s, "component.activate", json!({"component": "root"}));
        let mut placed = vec![first];
        for translate in *copies {
            placed.push(run(&mut s, "occurrence.copy", json!({"occurrence": first, "translate": translate}))["occurrence"].as_u64().unwrap());
        }
        occurrences.push(placed);
    }
    let view = front_view(&mut s);
    (s, view, occurrences)
}

/// A plate 100 x 60 x 10 mm, and a bolt 6 x 6 x 30 mm standing on it at x 10 and placed four times,
/// 25 mm apart along X: all four in a row, none hiding another from the front. The session, the
/// view, the plate's occurrence and the bolts'.
fn plate_and_four_bolts() -> (Session, u64, Vec<u64>, Vec<u64>) {
    let bolts: &[[f64; 3]] = &[[25.0, 0.0, 0.0], [50.0, 0.0, 0.0], [75.0, 0.0, 0.0]];
    let made: &[(&str, [f64; 3], [f64; 3], &[[f64; 3]])] =
        &[("Plate", [100.0, 60.0, 10.0], [0.0, 0.0, 0.0], &[]), ("Bolt", [6.0, 6.0, 30.0], [10.0, 27.0, 10.0], bolts)];
    let (s, view, mut placed) = parts(made);
    let bolts = placed.pop().unwrap();
    let plate = placed.pop().unwrap();
    (s, view, plate, bolts)
}

fn auto(s: &mut Session, view: u64) -> Value {
    let reply = run(s, AUTO, json!({"view": ids::encode(view)}));
    let schema = output_schema_for::<AutoResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    reply
}

/// The balloon an auto run added, as the drawing saves it.
fn saved_balloon(s: &Session, added: &Value) -> Balloon {
    let id = ids::decode(added["balloon"].as_str().unwrap()).unwrap();
    s.drawing("test").unwrap().balloons.by_id(id).unwrap().clone()
}

/// Where an added balloon's arrow ends, in the design's frame.
fn tip(s: &mut Session, added: &Value) -> [f64; 3] {
    serde_json::from_value(read(s, added["balloon"].as_str().unwrap())["point"].clone()).unwrap()
}

/// A plate and four bolts give two balloons, 1 and 2, one for each row. The plate's is on its
/// longest edge, a front one 100 mm long whose middle is at x 50. The bolt's is on one of its front
/// uprights, 30 mm long, whose middle is at z 25. Both are visible from the front. The run is one
/// undo step. On paper, from the view's centre (x 50, z 20 at 1:1), the boundary runs ±50 by ±20,
/// and each balloon goes to the side its tip is nearest, a head, gap and radius (10 mm) outside it, at the
/// tip's own place along that side. The plate's tip (0, -20 or -10) is nearest the bottom: its balloon
/// is at (0, -30). A bolt's upright at x 10 is 10 mm from the left side and 15 from the top, so its
/// balloon is at (-60, 5); one at x 91 is at (60, 5); any other is above its tip, at y 30.
#[test]
fn auto_balloons_number_each_row_the_view_shows_once() {
    let (mut s, view, plate, bolts) = plate_and_four_bolts();
    list(&mut s, json!({}));
    let steps = s.undo.len();
    let reply = auto(&mut s, view);
    let added = reply["added"].as_array().unwrap().clone();
    let mut items: Vec<&str> = added.iter().map(|a| a["item"].as_str().unwrap()).collect();
    items.sort_unstable();
    assert_eq!(items, ["1", "2"], "{reply}");
    assert!(reply["warnings"].is_null(), "{reply}");
    assert_eq!(s.undo.len(), steps + 1, "one undo step");
    let (on_plate, on_bolt) = match saved_balloon(&s, &added[0]).occurrence() == plate.as_slice() {
        true => (&added[0], &added[1]),
        false => (&added[1], &added[0]),
    };
    let [x, y, z] = tip(&mut s, on_plate);
    assert!((x - 50.0).abs() < 1e-9 && y.abs() < 1e-9 && (z.abs() < 1e-9 || (z - 10.0).abs() < 1e-9), "{x} {y} {z}");
    let bolt = saved_balloon(&s, on_bolt);
    assert!(bolts.iter().any(|b| bolt.occurrence() == [*b]), "{:?}", bolt.occurrence());
    let [x, y, z] = tip(&mut s, on_bolt);
    assert!((y - 27.0).abs() < 1e-9 && (z - 25.0).abs() < 1e-9, "{y} {z}");
    let near = |at: [f64; 2], want: [f64; 2]| (at[0] - want[0]).abs() < 1e-6 && (at[1] - want[1]).abs() < 1e-6;
    let at = saved_balloon(&s, on_plate).at;
    assert!(near(at, [0.0, -30.0]), "{at:?}");
    let want = match x - 50.0 {
        left if left < -35.0 => [-60.0, 5.0],
        right if right > 35.0 => [60.0, 5.0],
        along => [along, 30.0],
    };
    let at = saved_balloon(&s, on_bolt).at;
    assert!(near(at, want), "{at:?}, its tip at x {x}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.drawing("test").unwrap().balloons.is_empty(), "one undo takes both");
}

#[test]
fn auto_balloons_accept_a_view_label_and_repeat_by_id() {
    let (mut s, view, ..) = plate_and_four_bolts();
    list(&mut s, json!({}));
    let reply = run(&mut s, AUTO, json!({"view": " Front "}));
    let added = reply["added"].as_array().unwrap();
    assert_eq!(added.len(), 2);
    assert!(added.iter().all(|item| saved_balloon(&s, item).view == view));
    assert_eq!(auto(&mut s, view)["added"], json!([]));
}

/// Run again, it adds none, says each part has its balloon, and makes no undo step and no change.
#[test]
fn auto_balloons_run_again_add_none() {
    let (mut s, view, ..) = plate_and_four_bolts();
    list(&mut s, json!({}));
    auto(&mut s, view);
    let (before, steps, revision) = (saved(&s), s.undo.len(), s.revision);
    let again = auto(&mut s, view);
    assert_eq!(again["added"], json!([]), "{again}");
    let skipped = again["skipped"].as_array().unwrap();
    assert!(!skipped.is_empty() && skipped.iter().all(|k| k["why"] == "it has a balloon"), "{again}");
    assert_eq!((saved(&s), s.undo.len(), s.revision), (before, steps, revision));
}

/// A bar 100 mm long behind a post that hides the middle of both its long front edges: its balloon
/// lands on an exposed stretch of the long edge, outside the post spanning x = 45 to 55.
#[test]
fn an_auto_balloon_uses_the_exposed_end_when_the_middle_is_hidden() {
    let made: &[(&str, [f64; 3], [f64; 3], &[[f64; 3]])] =
        &[("Bar", [100.0, 6.0, 6.0], [0.0, 30.0, 0.0], &[]), ("Post", [10.0, 6.0, 40.0], [45.0, 0.0, 0.0], &[])];
    let (mut s, view, placed) = parts(made);
    list(&mut s, json!({}));
    let reply = auto(&mut s, view);
    let added = reply["added"].as_array().unwrap();
    let bar = added.iter().find(|a| saved_balloon(&s, a).occurrence() == placed[0].as_slice());
    let bar = bar.unwrap_or_else(|| panic!("{reply}")).clone();
    let [x, _, z] = tip(&mut s, &bar);
    assert!((0.0 < x && x < 45.0 || 55.0 < x && x < 100.0) && (z.abs() < 1e-9 || (z - 6.0).abs() < 1e-9), "{x} {z}");
    let record = saved_balloon(&s, &bar);
    assert!(record.tip.is_none() && record.along.is_some_and(|f| (f - 0.5).abs() > 0.05));
}

/// What auto balloons can't number by is refused, and nothing changes: no list, two lists and none
/// named, a table that isn't a list, an unknown view, a view a deferred drawing holds out of date.
/// A drawing of the design's own body adds none: it has no placed part.
#[test]
fn auto_balloons_are_refused_what_they_cant_number_by() {
    let (mut s, view, ..) = plate_and_four_bolts();
    let v = ids::encode(view);
    let unchanged = |s: &mut Session, p: Value, says: &str| {
        let (before, revision) = (saved(s), s.revision);
        let why = refused(s, AUTO, p);
        assert!(why.contains(says), "{why}");
        assert_eq!((saved(s), s.revision), (before, revision), "{why}");
    };
    unchanged(&mut s, json!({"view": v}), "no parts list");
    let first = list(&mut s, json!({}));
    list(&mut s, json!({"list": {"levels": "top"}}));
    unchanged(&mut s, json!({"view": v}), "name the parts list");
    unchanged(&mut s, json!({"view": v, "parts_list": ids::encode(99)}), "isn't one of the drawing's parts lists");
    unchanged(&mut s, json!({"view": ids::encode(99), "parts_list": first}), "no view");
    let drawing = json!({"drawing": ids::encode(s.open_drawing.unwrap())});
    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    run(&mut s, "drawing.update", json!({}));
    run(&mut s, "drawing.close", json!({}));
    let plate = s.doc.features[0].id;
    run(&mut s, "timeline.edit", json!({"feature": plate.to_string(), "set": {"height": 12}}));
    run(&mut s, "drawing.open", drawing);
    unchanged(&mut s, json!({"view": v, "parts_list": first}), "older model");

    let mut own = Session::default();
    run(&mut own, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    let view = front_view(&mut own);
    list(&mut own, json!({}));
    assert_eq!(auto(&mut own, view)["added"], json!([]));
}

/// Of a part's copies, its row's balloon goes on the copy whose edge shows longest. The bar made
/// first sits behind a post that leaves only its 6 mm ends' middles in view; its copy, 40 mm in
/// front of the post, shows its whole 100 mm front edges. So the balloon is on the copy, at x 50.
#[test]
fn an_auto_balloon_goes_on_the_copy_that_shows_most() {
    let made: &[(&str, [f64; 3], [f64; 3], &[[f64; 3]])] =
        &[("Bar", [100.0, 6.0, 6.0], [0.0, 30.0, 0.0], &[[0.0, -40.0, 0.0]]), ("Post", [10.0, 6.0, 40.0], [45.0, 0.0, 0.0], &[])];
    let (mut s, view, placed) = parts(made);
    list(&mut s, json!({}));
    let reply = auto(&mut s, view);
    let added = reply["added"].as_array().unwrap();
    let bar = added.iter().find(|a| placed[0].iter().any(|o| saved_balloon(&s, a).occurrence() == [*o]));
    let bar = bar.unwrap_or_else(|| panic!("{reply}")).clone();
    assert_eq!(saved_balloon(&s, &bar).occurrence(), [placed[0][1]], "{reply}");
    let [x, y, _] = tip(&mut s, &bar);
    assert!((x - 50.0).abs() < 1e-9 && (y + 10.0).abs() < 1e-9, "{x} {y}");
}

/// Auto-balloons on an exploded view number its moved parts where the view draws them: a plate and
/// a bolt 6 x 6 x 30 mm standing on it, as [`plate_and_four_bolts`] makes them but placed once, with
/// the bolt moved 50 mm up. The view draws the bolt's front uprights 50 mm above where the design
/// has them, so its balloon ends on one of them there: y 27, z 25 + 50.
#[test]
fn auto_balloons_on_an_exploded_view_number_its_moved_parts() {
    let made: &[(&str, [f64; 3], [f64; 3], &[[f64; 3]])] =
        &[("Plate", [100.0, 60.0, 10.0], [0.0, 0.0, 0.0], &[]), ("Bolt", [6.0, 6.0, 30.0], [10.0, 27.0, 10.0], &[])];
    let (mut s, view, placed) = parts(made);
    let bolt = placed[1][0];
    let drawing = json!({"drawing": ids::encode(s.open_drawing.unwrap())});
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "explode.create", json!({"name": "Apart", "moves": [{"occurrence": bolt, "translate": [0, 0, 50]}]}));
    run(&mut s, "drawing.open", drawing);
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(view), "set": {"exploded": "Apart"}}));
    list(&mut s, json!({}));
    let reply = auto(&mut s, view);
    let added = reply["added"].as_array().unwrap();
    let on_bolt = added.iter().find(|a| saved_balloon(&s, a).occurrence() == [bolt]).cloned();
    assert!(on_bolt.is_some(), "the moved bolt is numbered: {reply}");
    let [_, y, z] = tip(&mut s, &on_bolt.unwrap_or_default());
    assert!((y - 27.0).abs() < 1e-6 && (z - 75.0).abs() < 1e-6, "{y} {z}");
}

/// A component `name` holding what `solid` makes, placed where it is made: its occurrence.
fn part(s: &mut Session, name: &str, solid: &str, mut p: Value) -> u64 {
    let occurrence = run(s, "component.create", json!({"name": name}))["occurrence"].as_u64().unwrap();
    p["operation"] = json!("new");
    p["body_name"] = json!(name);
    run(s, solid, p);
    run(s, "component.activate", json!({"component": "root"}));
    occurrence
}

/// A drawing of the design with a front view at 1:1 round (210, 150) on its sheet, and a parts list.
fn front_sheet(s: &mut Session) -> u64 {
    run(s, "drawing.create", json!({}));
    let made = run(s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [210, 150]}));
    list(s, json!({}));
    ids::decode(made["view"].as_str().unwrap()).unwrap()
}

/// A flange 80 mm across and `bolts` different bolts, 6 mm across, on a circle of radius 30 round it.
fn flange(bolts: u32) -> Session {
    let mut s = Session::default();
    part(&mut s, "Flange", "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 1, 0], "radius": 40, "height": 10}));
    for i in 0..bolts {
        let turn = std::f64::consts::TAU * f64::from(i) / f64::from(bolts);
        let base = [30.0 * turn.det_cos(), -5.0, 30.0 * turn.det_sin()];
        part(&mut s, &format!("B{i}"), "solid.cylinder", json!({"base": base, "axis": [0, 1, 0], "radius": 3, "height": 20}));
    }
    s
}

/// A rail 200 mm long and `blocks` different blocks in a row on it.
fn rail(blocks: u32) -> Session {
    let mut s = Session::default();
    part(&mut s, "Rail", "solid.box", json!({"length": 200, "width": 20, "height": 8, "corner": [0, 0, 0]}));
    let pitch = 200.0 / f64::from(blocks);
    for i in 0..blocks {
        let size = json!({"length": pitch * 0.8, "width": 10, "height": 20 + i % 3 * 5, "corner": [pitch * f64::from(i), 5, 8]});
        part(&mut s, &format!("K{i}"), "solid.box", size);
    }
    s
}

/// The sheet's balloon `balloon` as the page draws it.
fn on_the_page(s: &mut Session, balloon: &str) -> crate::drawing_scene::BalloonState {
    let d = s.drawing("test").unwrap().clone();
    let page = crate::drawing_scene::as_shown(s, &d, d.sheets[0].id).unwrap();
    let id = ids::decode(balloon).unwrap();
    page.balloons.into_iter().find(|b| b.balloon == id).unwrap()
}

/// A balloon's arrow ends on a stroke the view shows of the balloon's own part.
#[track_caller]
fn arrow_on_its_part(s: &mut Session, view: u64, added: &Value) {
    let state = on_the_page(s, added["balloon"].as_str().unwrap());
    assert!(state.drawn && state.why.is_none(), "{state:?}");
    let centre = s.drawing("test").unwrap().view_centre(view).unwrap();
    let tip = state.tip_mm.unwrap() - centre;
    let path = saved_balloon(s, added).occurrence().to_vec();
    let shown = view_edges(s, view, "test").unwrap();
    let near = shown.edges.iter().filter(|e| e.body.path == path).flat_map(|e| e.visible.iter().flatten()).map(|seg| seg.distance_to(tip));
    let near = near.fold(f64::INFINITY, f64::min);
    assert!(near < 1e-6, "{near} mm off its part, {added}");
}

/// A drawing keeps no balloon on a broken view yet, placed by hand or not, so the command says that
/// and not that a part has no edge to point at. Nothing changes.
#[test]
fn auto_balloons_on_a_broken_view_are_refused_as_not_supported_yet() {
    let mut s = Session::default();
    part(&mut s, "Plate", "solid.box", json!({"length": 300, "width": 60, "height": 10, "corner": [0, 0, 0]}));
    let bolt = part(&mut s, "Bolt", "solid.box", json!({"length": 6, "width": 6, "height": 30, "corner": [280, 27, 10]}));
    let view = front_sheet(&mut s);
    let v = ids::encode(view);
    let breaks = json!([{"start": 60, "end": 220, "gap_mm": 5}]);
    run(&mut s, "drawing.view.break", json!({"view": v, "angle_rad": -std::f64::consts::FRAC_PI_2, "breaks": breaks}));
    let before = saved(&s);
    let why = refused(&mut s, AUTO, json!({"view": v}));
    assert!(why.contains("not supported yet: balloons on a broken view"), "{why}");
    let by_hand = refused(&mut s, ADD, json!({"view": v, "edge": {"point": [283, 27, 40], "path": [bolt]}, "at": [0, 60]}));
    assert!(by_hand.contains("not supported yet"), "{by_hand}");
    assert_eq!(saved(&s), before);
}

/// A detail view whose window, x 24 to 45 and z -8 to 12, shows a short arc of a flange's 80 mm rim
/// and one of its four bolts whole. Both get a balloon, and the flange's ends on the arc the window
/// leaves: on the rim, 40 mm from the flange's axis, and inside the window.
#[test]
fn an_auto_balloon_ends_on_the_arc_a_detail_leaves_of_a_rim() {
    let mut s = flange(4);
    let parent = front_sheet(&mut s);
    let window = json!({"rectangle": {"min": [24, -8], "max": [45, 12]}});
    let place = json!({"at": [400.0, 150.0]});
    let made = run(&mut s, "drawing.view.detail", json!({"parent": ids::encode(parent), "boundary": window, "scale": "1:1", "place": place}));
    let view = ids::decode(made["view"].as_str().unwrap()).unwrap();
    let reply = auto(&mut s, view);
    let added = reply["added"].as_array().unwrap().clone();
    assert_eq!(added.len(), 2, "{reply}");
    let mut from_axis = Vec::new();
    for a in &added {
        arrow_on_its_part(&mut s, view, a);
        let [x, _, z] = tip(&mut s, a);
        assert!((24.0..=45.0).contains(&x) && (-8.0..=12.0).contains(&z), "outside the window: {x} {z}");
        from_axis.push(Vec2::new(x, z).length());
    }
    // The bolt's circle is 27 to 33 mm from the axis.
    from_axis.sort_by(f64::total_cmp);
    assert!((27.0..=33.0).contains(&from_axis[0]) && (from_axis[1] - 40.0).abs() < 1e-6, "{from_axis:?}");
}

/// Rows of parts for which there is room get all their balloons, whatever order their items come
/// in: a balloon for the rail or the flange and one for each part on it.
#[test]
fn auto_balloons_number_long_rails_and_full_flanges() {
    let made = [12, 16, 20].map(|n| (rail(n), n)).into_iter().chain([12, 16, 24].map(|n| (flange(n), n)));
    for (mut s, parts) in made {
        let view = front_sheet(&mut s);
        let reply = auto(&mut s, view);
        let added = reply["added"].as_array().unwrap();
        let items: HashSet<&str> = added.iter().map(|a| a["item"].as_str().unwrap()).collect();
        assert_eq!((added.len(), items.len()), (parts as usize + 1, parts as usize + 1), "{reply}");
        assert_eq!(auto(&mut s, view)["added"], json!([]));
    }
}

/// A search that ends at its limit doesn't say there is no room.
#[test]
fn a_layout_search_that_ends_early_says_so() {
    let full = no_layout(NoLayout::NoRoom, "1, 2");
    assert!(full.contains("items 1, 2") && full.contains("make room"), "{full}");
    let early = no_layout(NoLayout::SearchLimit, "1, 2");
    assert!(early.contains("items 1, 2") && early.contains("limit") && early.contains("may still be room"), "{early}");
}

#[test]
fn auto_balloon_saved_sheet_keeps_the_same_tips_and_export() {
    let (mut s, view, ..) = plate_and_four_bolts();
    list(&mut s, json!({}));
    let drawing = s.drawing("test").unwrap().id;
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let made = auto(&mut s, view);
    let added = made["added"].as_array().unwrap();
    assert_eq!(added.len(), 2);
    let tips = |s: &mut Session| added.iter().map(|a| tip(s, a)).collect::<Vec<_>>();
    let before = tips(&mut s);
    let export = |s: &mut Session| run(s, "drawing.export", json!({"sheet": sheet, "format": "svg"}));
    // The title block reads the file name. Compare two exports of the same named file.
    let dir = crate::tests::Folder::new("auto-balloon-export");
    let path = dir.path("assembly.solidcraft");
    run(&mut s, "file.save", json!({"path":path}));
    let rendered = export(&mut s);
    assert!(rendered["svg"].as_str().is_some_and(|svg| svg.contains("<svg")));
    let mut reopened = Session::default();
    run(&mut reopened, "doc.open", json!({"path":path}));
    run(&mut reopened, "drawing.open", json!({"drawing":ids::encode(drawing)}));
    assert_eq!(before, tips(&mut reopened));
    assert_eq!(rendered["svg"], export(&mut reopened)["svg"]);
    let path = dir.path("assembly.pdf");
    run(&mut reopened, "drawing.export", json!({"sheet": sheet, "format":"pdf", "path":path}));
    assert!(std::fs::read(path).unwrap().starts_with(b"%PDF-"));
    assert_eq!(auto(&mut reopened, view)["added"], json!([]));
}

#[test]
fn auto_balloon_no_room_keeps_the_drawing_and_undo_history() {
    let (mut s, view, ..) = plate_and_four_bolts();
    list(&mut s, json!({}));
    let mut d = (**s.drawing("test").unwrap()).clone();
    let at = d.view_index(view).unwrap();
    Arc::make_mut(d.views.get_mut(at).unwrap()).place = ViewPlace::At([1000.0, 1000.0]);
    s.doc_mut().put_drawing(Arc::new(d));
    let before = (saved(&s), s.undo.len());
    let why = refused(&mut s, AUTO, json!({"view": ids::encode(view)}));
    assert!(why.contains("layout"), "{why}");
    assert_eq!((saved(&s), s.undo.len()), before);
}

#[test]
fn picked_balloon_keeps_one_quarter_of_a_resized_edge() {
    let (mut s, view, [_, bracket]) = placed();
    let edge = json!({"point": [20, 0, 0], "path": [bracket]});
    let first = run(&mut s, ADD, json!({"view": ids::encode(view), "edge": edge, "at": [60, 40], "at_edge": "picked"}));
    let id = first["balloon"].as_str().unwrap();
    let feature = s.doc.features[0].id.to_string();
    in_the_model(&mut s, "timeline.edit", json!({"feature": feature, "set": {"length": 120}}));
    ends_at(&read(&mut s, id), [30.0, 0.0, 0.0]);
    in_the_model(&mut s, "edit.undo", json!({}));
    ends_at(&read(&mut s, id), [20.0, 0.0, 0.0]);
}

#[test]
fn a_balloon_follows_a_circular_edge_away_from_its_cardinal_points() {
    let (mut s, [_, screw, ..]) = assembly_sheet();
    run(&mut s, "drawing.create", json!({}));
    let view = run(&mut s, "drawing.view.base", json!({"sheet":"Sheet 1","view":"top","scale":"1:1","position_mm":[150,150]}))["view"].clone();
    // The screw head's radius is 3 mm about (5, 5). The 3-4-5 triangle places the pick off the axes.
    let point = [6.8, 7.4, 30.0];
    let made = run(&mut s, ADD, json!({"view": view,"edge":{"point":point,"path":[screw]},"at":[-75,45],"at_edge":"picked"}));
    ends_at(&made, point);
    let drawing = s.drawing("test").unwrap().id;
    let mut opened = crate::drawing_scene::tests::reopened(&mut s, drawing, "round.solidcraft");
    ends_at(&read(&mut opened, made["balloon"].as_str().unwrap()), point);
}
