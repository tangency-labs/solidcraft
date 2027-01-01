//! Break and Trim keep the Frame Members on every piece of the line they cut (#42978), and an edge flange or a
//! hem on the whole side of its sheet (#43215). Their replies say nothing where nothing is lost.

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// Each `(id, from, to)` a line, in a new finished sketch `name` on XY.
fn lines(s: &mut Session, name: &str, lines: &[(&str, [f64; 2], [f64; 2])]) {
    run(s, "sketch.create", json!({"plane": "XY", "name": name}));
    for (id, from, to) in lines {
        run(s, "sketch.line", json!({"points": [from, to], "ids": [id]}));
    }
    run(s, "sketch.finish", json!({}));
}

/// Two uprights 300 mm long, `p1` and `p2`, 200 mm apart.
fn uprights(s: &mut Session, name: &str) {
    lines(s, name, &[("p1", [0.0, 0.0], [0.0, 300.0]), ("p2", [200.0, 0.0], [200.0, 300.0])]);
}

/// A Frame Member `name` of channels on `sketch`, its bodies named after `body`; `more` adds keys.
fn frame(s: &mut Session, sketch: &str, name: &str, body: &str, more: Value) {
    let mut p =
        json!({"sketch": sketch, "profile": {"kind": "channel", "width": 30, "height": 60, "web": 5, "flange": 6}, "name": name, "body_name": body});
    for (key, value) in more.as_object().unwrap() {
        p[key.as_str()] = value.clone();
    }
    run(s, "frame.member", p);
}

/// A rectangle of 100 x 60 with its right side `r`, in a finished sketch.
fn rectangle(s: &mut Session, name: &str) {
    let corners = [[0.0, 0.0], [100.0, 0.0], [100.0, 60.0], [0.0, 60.0]];
    lines(s, name, &[("b", corners[0], corners[1]), ("r", corners[1], corners[2]), ("t", corners[2], corners[3]), ("l", corners[3], corners[0])]);
}

/// A session with a sheet metal rule, 2 mm thick and with bends of 2 mm.
fn sheet_session() -> Session {
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "Plate2", "thickness": 2, "bend_radius": 2, "active": true}));
    s
}

/// The 100 x 60 rectangle as a sheet `Sheet`, from the sketch `Outline`.
fn sheet() -> Session {
    let mut s = sheet_session();
    rectangle(&mut s, "Outline");
    run(&mut s, "sheet.flange", json!({"sketch": "Outline", "name": "Base", "body_name": "Sheet"}));
    s
}

/// The reply's warnings; the key is left out where there is none.
fn warnings(reply: &Value) -> Vec<String> {
    let Some(said) = reply.get("warnings") else { return Vec::new() };
    let said: Vec<String> = said.as_array().unwrap().iter().map(|w| w.as_str().unwrap().to_string()).collect();
    assert!(!said.is_empty(), "{reply}");
    said
}

/// The one curve a Break or Trim added.
fn added(reply: &Value) -> String {
    let curves = reply["created"]["curves"].as_array().unwrap();
    assert_eq!(curves.len(), 1, "{reply}");
    curves[0].as_str().unwrap().to_string()
}

/// A body as `inspect.measure` gives it: its material, its extent along Y and its centre across the line, to 0.01 mm.
#[derive(Clone, Debug, PartialEq)]
struct Shown {
    name: String,
    material: String,
    y: [f64; 2],
    x: f64,
}

fn shown(s: &mut Session) -> Vec<Shown> {
    let round = |v: &Value| (v.as_f64().unwrap() * 100.0).round() / 100.0 + 0.0;
    let bodies = run(s, "inspect.measure", json!({}));
    let one = |b: &Value| Shown {
        name: b["name"].as_str().unwrap().to_string(),
        material: b["material"].as_str().unwrap().to_string(),
        y: [round(&b["bbox"]["min"][1]), round(&b["bbox"]["max"][1])],
        x: round(&b["center_of_mass"][0]),
    };
    bodies["bodies"].as_array().unwrap().iter().map(one).collect()
}

/// The body `name`.
fn body(s: &mut Session, name: &str) -> Shown {
    let all = shown(s);
    all.iter().find(|b| b.name == name).unwrap_or_else(|| panic!("no body {name}: {all:?}")).clone()
}

/// The face of `name` through `point` facing along `normal`, as the view picks it.
fn face(s: &Session, name: &str, point: [f64; 3], normal: [f64; 3]) -> Value {
    let [at, n] = [point, normal].map(|v| cad_values::Vec3::new(v[0], v[1], v[2]));
    let st = s.model.state();
    let b = &st.body(name).unwrap().body;
    let on = |i: &usize| b.planar_face(*i).is_some_and(|p| p.matches_oriented_face(at, n, 0.999, 1e-6));
    json!({"body": name, "index": (0..b.face_count()).find(on).unwrap(), "face": point})
}

fn break_at(s: &mut Session, sketch: &str, curve: &str, at: [i32; 2]) -> Value {
    run(s, "sketch.break", json!({"sketch": sketch, "curve": curve, "points": [at]}))
}

/// No feature of the design failed.
fn all_built(s: &Session) {
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results.iter().filter_map(|r| r.error.clone()).collect::<Vec<_>>());
}

/// Why the feature `name` failed, if it did.
fn error_of(s: &Session, name: &str) -> Option<String> {
    s.model.result(s.doc.find_feature(name).unwrap().id).and_then(|r| r.error.clone())
}

/// #42978, with its script: a member's line broken at 200 of 300 mm is two members that are what the one was: steel,
/// turned by 180 degrees, and as long together. The same whether the frame lists its lines or takes all of them, whether
/// the sketch is open for an edit or not, and after it is saved and opened. One Undo takes it back.
#[test]
fn a_break_keeps_both_pieces_of_a_frame_member() {
    for lines in [json!({"lines": ["p1", "p2"]}), json!({})] {
        for open in [false, true] {
            let mut s = Session::default();
            uprights(&mut s, "S");
            let mut more = lines.clone();
            more["turns"] = json!({"p2": 180});
            frame(&mut s, "S", "Post frame", "Post", more);
            run(&mut s, "material.assign", json!({"bodies": ["Post", "Post (2)"], "material": "Steel"}));
            let before = shown(&mut s);
            assert!((before[0].x + before[1].x - 200.0).abs() < 0.1 && before[0].x.abs() > 1.0, "turned about the middle: {before:?}");
            if open {
                run(&mut s, "sketch.edit", json!({"sketch": "S"}));
            }
            let reply = break_at(&mut s, "S", "p2", [200, 200]);
            assert!(warnings(&reply).is_empty(), "{reply}");
            if open {
                run(&mut s, "sketch.finish", json!({}));
            }
            all_built(&s);
            let whole = &before[1];
            let want = |name: &str, y| Shown { name: name.into(), y, ..whole.clone() };
            let after = shown(&mut s);
            assert_eq!(after.len(), 3, "{lines} open {open}: {after:?}");
            assert_eq!(body(&mut s, "Post"), before[0]);
            assert_eq!(body(&mut s, "Post (2)"), want("Post (2)", [0.0, 200.0]));
            assert_eq!(body(&mut s, "Post (3)"), want("Post (3)", [200.0, 300.0]));

            let mut opened = Session::opened((*s.doc).clone(), Some(&s.model.saved(&s.doc).unwrap()));
            assert_eq!(shown(&mut opened), after);
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(shown(&mut s), before, "{lines} open {open}: undone");
            run(&mut s, "edit.redo", json!({}));
            assert_eq!(shown(&mut s), after, "{lines} open {open}: done again");
        }
    }
}

/// A Trim in the middle leaves a member on each side of the gap; so does a stroke of Trim, which can cut a line in
/// several places, also as a dry run. One at the end leaves one shorter member. A line can be cut again.
#[test]
fn a_trim_keeps_the_member_on_each_piece_left() {
    let cut = || {
        let mut s = Session::default();
        let across = |x: f64| ([-20.0, x], [20.0, x]);
        let [a, b, c, d] = [60.0, 100.0, 180.0, 240.0].map(across);
        lines(&mut s, "S", &[("p", [0.0, 0.0], [0.0, 300.0]), ("a", a.0, a.1), ("b", b.0, b.1), ("c", c.0, c.1), ("d", d.0, d.1)]);
        frame(&mut s, "S", "Rail frame", "Rail", json!({"lines": ["p"]}));
        run(&mut s, "material.assign", json!({"bodies": ["Rail"], "material": "Steel"}));
        s
    };
    let steel = |s: &mut Session| -> Vec<[f64; 2]> {
        all_built(s);
        let mut all = shown(s);
        assert!(all.iter().all(|b| b.material == "Steel"), "{all:?}");
        all.sort_by(|a, b| a.y[0].total_cmp(&b.y[0]));
        all.into_iter().map(|b| b.y).collect()
    };
    let mut s = cut();
    let reply = run(&mut s, "sketch.trim", json!({"sketch": "S", "curve": "p", "at": [0, 140]}));
    assert!(warnings(&reply).is_empty(), "{reply}");
    assert_eq!(steel(&mut s), [[0.0, 100.0], [180.0, 300.0]]);
    let piece = added(&reply);
    break_at(&mut s, "S", &piece, [0, 270]);
    assert_eq!(steel(&mut s), [[0.0, 100.0], [180.0, 270.0], [270.0, 300.0]]);

    let mut s = cut();
    let stroke = json!({"sketch": "S", "points": [[-5, 80], [30, 80], [30, 210], [-5, 210]]});
    let mut dry = stroke.clone();
    dry["dry_run"] = json!(true);
    let dry = run(&mut s, "sketch.trim.path", dry);
    assert!(warnings(&dry).is_empty(), "{dry}");
    assert_eq!(steel(&mut s), [[0.0, 300.0]]);
    run(&mut s, "sketch.trim.path", stroke);
    assert_eq!(steel(&mut s), [[0.0, 60.0], [100.0, 180.0], [240.0, 300.0]]);

    let mut s = cut();
    run(&mut s, "sketch.trim", json!({"sketch": "S", "curve": "p", "at": [0, 270]}));
    assert_eq!(steel(&mut s), [[0.0, 240.0]]);
}

/// Two rails of 1000 and 500 mm that meet at (0, 1000): `l1` along Y from the origin, `l2` along X.
fn corner_of_rails(more: Value) -> Session {
    let mut s = Session::default();
    lines(&mut s, "S", &[("l1", [0.0, 0.0], [0.0, 1000.0]), ("l2", [0.0, 1000.0], [500.0, 1000.0])]);
    let mut p = json!({"sketch": "S", "profile": {"kind": "rect_tube", "width": 40, "height": 40, "wall": 3}, "name": "Rails", "body_name": "Rail"});
    for (key, value) in more.as_object().unwrap() {
        p[key.as_str()] = value.clone();
    }
    run(&mut s, "frame.member", p);
    s
}

/// A corner's own setting goes to the piece that reaches the corner, whichever end of the line that is; the whole
/// frame failed before.
#[test]
fn a_corners_setting_goes_to_the_piece_that_reaches_it() {
    let corners = json!({"lines": ["l1", "l2"], "corner": "mitre", "corners": [{"members": ["l2", "l1"], "kind": "butt"}]});
    let mut s = corner_of_rails(corners);
    // `l2` runs through: `l1` ends at its near side.
    assert_eq!(body(&mut s, "Rail").y, [0.0, 980.0]);
    let through = body(&mut s, "Rail (2)");
    let reply = break_at(&mut s, "S", "l1", [0, 500]);
    assert!(warnings(&reply).is_empty(), "{reply}");
    all_built(&s);
    assert_eq!(body(&mut s, "Rail").y, [0.0, 500.0]);
    assert_eq!(body(&mut s, "Rail (3)").y, [500.0, 980.0]);
    assert_eq!(body(&mut s, "Rail (2)"), through);
    // The other line, whose start is at the corner: the setting stays with the piece that has its id.
    break_at(&mut s, "S", "l2", [200, 1000]);
    all_built(&s);
    assert_eq!(body(&mut s, "Rail (3)").y, [500.0, 980.0]);
    assert_eq!(shown(&mut s).len(), 4);
}

/// A corner with no setting of its own goes on by its rule: on Auto and Butt the longer member runs through. Of the
/// 1000 mm rail, 400 mm reach the corner when it is broken at 600, so the one of 500 mm runs through then; broken at
/// 300, the 700 mm there still do. The same for listed lines and for every line of the sketch.
#[test]
fn a_corner_without_a_setting_keeps_its_rule() {
    for corner in ["auto", "butt"] {
        for lines in [json!({"corner": corner, "lines": ["l1", "l2"]}), json!({"corner": corner})] {
            for (at, piece, across) in [(600, [600.0, 980.0], 240.0), (300, [300.0, 1020.0], 260.0)] {
                let mut s = corner_of_rails(lines.clone());
                assert_eq!((body(&mut s, "Rail").y, body(&mut s, "Rail (2)").x), ([0.0, 1020.0], 260.0));
                let reply = break_at(&mut s, "S", "l1", [0, at]);
                assert!(warnings(&reply).is_empty(), "{reply}");
                all_built(&s);
                assert_eq!(body(&mut s, "Rail").y, [0.0, f64::from(at)], "{lines} at {at}");
                assert_eq!((body(&mut s, "Rail (3)").y, body(&mut s, "Rail (2)").x), (piece, across), "{lines} at {at}");
            }
        }
    }
}

/// A gusset and a joint plate at the corner and a plate under the foot of the broken rail stay as they were.
#[test]
fn what_is_fitted_to_a_member_stays_where_it_is() {
    let mut s = corner_of_rails(json!({"lines": ["l1", "l2"], "corner": "butt"}));
    let supports = [face(&s, "Rail", [20.0, 900.0, 0.0], [1.0, 0.0, 0.0]), face(&s, "Rail (2)", [100.0, 980.0, 0.0], [0.0, -1.0, 0.0])];
    run(&mut s, "frame.gusset", json!({"supports": supports, "leg1": 80, "leg2": 80, "thickness": 6, "body_name": "Brace"}));
    let mut foot = face(&s, "Rail", [0.0, 0.0, 18.5], [0.0, -1.0, 0.0]);
    for (key, value) in [("width", json!(80)), ("height", json!(80)), ("thickness", json!(8)), ("body_name", json!("Foot"))] {
        foot[key] = value;
    }
    run(&mut s, "frame.plate", foot);
    let side = face(&s, "Rail", [0.0, 900.0, 20.0], [0.0, 0.0, 1.0]);
    let joints = json!([{"face": side, "members": [{"body": "Rail"}, {"body": "Rail (2)"}]}]);
    run(&mut s, "frame.joint_plate", json!({"joints": joints, "reach": 150, "thickness": 10, "body_name": "Lap"}));
    let fitted = |s: &mut Session| shown(s).into_iter().filter(|b| !b.name.starts_with("Rail")).collect::<Vec<_>>();
    let before = fitted(&mut s);
    assert_eq!(before.len(), 3, "{before:?}");
    let reply = break_at(&mut s, "S", "l1", [0, 300]);
    assert!(warnings(&reply).is_empty(), "{reply}");
    all_built(&s);
    assert_eq!(fitted(&mut s), before);
    assert_eq!((body(&mut s, "Rail").y, body(&mut s, "Rail (3)").y), ([0.0, 300.0], [300.0, 1020.0]));
}

/// One stroke of Trim cuts both lines of a sharp corner, and the piece that keeps the id of one is the far one: the
/// corner keeps its setting all the same.
#[test]
fn a_stroke_through_both_lines_of_a_corner_keeps_its_setting() {
    let mut s = Session::default();
    // `l2` ends at the corner, 45 degrees from `l1`. The short lines cross each at 400 and 600 mm from it.
    let across = |d: f64| ([d - 20.0, d + 20.0], [d + 20.0, d - 20.0]);
    let (c, d) = (across(280.0), across(420.0));
    let on_x = |x: f64| ([x, -30.0], [x, 30.0]);
    let (a, b) = (on_x(400.0), on_x(600.0));
    let corner = [("l1", [0.0, 0.0], [1000.0, 0.0]), ("l2", [700.0, 700.0], [0.0, 0.0])];
    lines(&mut s, "S", &[corner[0], corner[1], ("a", a.0, a.1), ("b", b.0, b.1), ("c", c.0, c.1), ("d", d.0, d.1)]);
    let tube = json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3});
    let corners = json!([{"members": ["l2", "l1"], "kind": "butt"}]);
    let frame = json!({"sketch": "S", "profile": tube, "body_name": "Rail", "lines": ["l1", "l2"], "corner": "mitre", "corners": corners});
    let frame = run(&mut s, "frame.member", frame)["feature"].as_u64().unwrap();
    let stroke = json!([[500, -20], [500, 20], [370, 340], [340, 370]]);
    let reply = run(&mut s, "sketch.trim.path", json!({"sketch": "S", "points": stroke}));
    assert_eq!(reply["trimmed"].as_array().unwrap().len(), 2, "{reply}");
    assert!(warnings(&reply).is_empty(), "{reply}");
    all_built(&s);
    assert_eq!(shown(&mut s).len(), 4);
    let solidcraft_doc::FeatureKind::FrameMember { corners, .. } = &s.doc.feature(frame).unwrap().kind else { panic!() };
    let members: Vec<&str> = corners.iter().flat_map(|c| c.lines()).collect();
    assert_eq!((members.len(), members[1]), (2, "l1"), "{members:?}");
    assert_ne!(members[0], "l2", "the piece with that id is the far one");
}

/// A Rotate Member step turns every piece: each new one has a step of its own right after, suppressed with it in the
/// configurations. The rolled back end of the timeline stays where it was, also for a sketch open for an edit.
#[test]
fn a_rotate_step_turns_every_piece() {
    for open in [false, true] {
        let mut s = Session::default();
        uprights(&mut s, "S");
        frame(&mut s, "S", "Post frame", "Post", json!({"lines": ["p1", "p2"]}));
        let plain = body(&mut s, "Post (2)");
        let end = face(&s, "Post (2)", [212.5, 300.0, 0.0], [0.0, 1.0, 0.0]);
        let step = run(&mut s, "frame.rotate_member", json!({"face": end, "angle": "180 deg", "name": "Turn"}))["feature"].clone();
        let turned = body(&mut s, "Post (2)");
        assert!((turned.x - plain.x).abs() > 1.0, "{plain:?} {turned:?}");
        run(
            &mut s,
            "solid.box",
            json!({"length": 5, "width": 5, "height": 5, "corner": [500, 0, 0], "operation": "new", "body_name": "Later", "name": "Later"}),
        );
        run(&mut s, "config.configure", json!({"features": [step]}));
        run(&mut s, "timeline.rollback", json!({"position": 3}));
        let steps = |s: &Session| s.doc.features.iter().map(|f| f.name.clone()).collect::<Vec<_>>();
        let before = (steps(&s), s.doc.marker);
        if open {
            run(&mut s, "sketch.edit", json!({"sketch": "S"}));
        }
        break_at(&mut s, "S", "p2", [200, 200]);
        if open {
            run(&mut s, "sketch.finish", json!({}));
        }
        all_built(&s);
        assert_eq!((body(&mut s, "Post (2)").x, body(&mut s, "Post (3)").x), (turned.x, turned.x), "open {open}");
        assert_eq!((steps(&s).len(), s.doc.marker), (5, Some(4)), "open {open}: {:?}", steps(&s));
        assert_eq!(steps(&s)[2], "Turn");
        let columns = &s.doc.configs.columns;
        assert_eq!(columns.len(), 2, "{columns:?}");
        assert!(s.doc.configs.rows.iter().all(|r| r.cells.len() == 2 && r.cells[0] == r.cells[1]));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!((steps(&s), s.doc.marker), before, "open {open}: undone");
        run(&mut s, "edit.redo", json!({}));
        assert_eq!((steps(&s).len(), s.doc.marker), (5, Some(4)), "open {open}: done again");
    }
}

/// A rule that switches the Rotate step off switches those of the other pieces off with it.
#[test]
fn a_rule_on_a_rotate_step_drives_the_step_of_every_piece() {
    let mut s = Session::default();
    uprights(&mut s, "S");
    frame(&mut s, "S", "Post frame", "Post", json!({"lines": ["p1", "p2"]}));
    let plain = body(&mut s, "Post (2)").x;
    let end = face(&s, "Post (2)", [212.5, 300.0, 0.0], [0.0, 1.0, 0.0]);
    let step = run(&mut s, "frame.rotate_member", json!({"face": end, "angle": "180 deg"}))["feature"].clone();
    let turned = body(&mut s, "Post (2)").x;
    run(&mut s, "parameters.add", json!({"name": "Enable", "expression": "1", "unit": ""}));
    run(&mut s, "config.configure", json!({"params": ["Enable"]}));
    let off = json!({"type": "parameter", "parameter": "Enable", "operator": "eq", "expression": "0"});
    let effect = json!({"type": "drive_suppression", "feature": step, "value": true});
    run(&mut s, "config.rule", json!({"rule": {"id": "off", "name": "Off", "enabled": true, "condition": off, "effect": effect}}));
    let reply = break_at(&mut s, "S", "p2", [200, 200]);
    assert!(warnings(&reply).is_empty(), "{reply}");
    let both = |s: &mut Session| [body(s, "Post (2)").x, body(s, "Post (3)").x];
    assert_eq!(both(&mut s), [turned, turned]);
    run(&mut s, "parameters.change", json!({"name": "Enable", "expression": "0"}));
    assert_eq!(both(&mut s), [plain, plain]);
}

/// An End Cap stays on the end it was put on, and so does one at the other end.
#[test]
fn an_end_cap_stays_on_the_far_end() {
    for open in [false, true] {
        let mut s = corner_of_rails(json!({"lines": ["l1"]}));
        let near = face(&s, "Rail", [0.0, 0.0, 18.5], [0.0, -1.0, 0.0]);
        let far = face(&s, "Rail", [0.0, 1000.0, 18.5], [0.0, 1.0, 0.0]);
        run(&mut s, "frame.end_cap", json!({"faces": [far, near], "thickness": 5}));
        let caps = |s: &mut Session| shown(s).into_iter().filter(|b| b.name.contains("Cap")).map(|b| b.y).collect::<Vec<_>>();
        let before = caps(&mut s);
        assert_eq!(before, [[1000.0, 1005.0], [-5.0, 0.0]]);
        if open {
            run(&mut s, "sketch.edit", json!({"sketch": "S"}));
        }
        break_at(&mut s, "S", "l1", [0, 500]);
        if open {
            run(&mut s, "sketch.finish", json!({}));
        }
        all_built(&s);
        assert_eq!(caps(&mut s), before, "open {open}");
        // Each cap follows its own piece from here.
        break_at(&mut s, "S", "l1", [0, 200]);
        all_built(&s);
        assert_eq!(caps(&mut s), before, "open {open}: cut again");
    }
}

/// A Trim/Extend that runs a member out to another one goes to the piece with that end.
#[test]
fn a_trim_of_a_member_goes_to_the_piece_with_that_end() {
    let mut s = Session::default();
    lines(&mut s, "S", &[("p", [0.0, 0.0], [0.0, 300.0]), ("r", [-200.0, 350.0], [200.0, 350.0])]);
    let tube = json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3});
    run(&mut s, "frame.member", json!({"sketch": "S", "profile": tube, "name": "Frame", "body_name": "Post", "lines": ["p", "r"]}));
    run(&mut s, "frame.trim", json!({"members": ["Post"], "to": ["Post (2)"], "name": "Fit"}));
    assert_eq!(body(&mut s, "Post").y, [0.0, 330.0]);
    let reply = break_at(&mut s, "S", "p", [0, 200]);
    assert!(warnings(&reply).is_empty(), "{reply}");
    all_built(&s);
    assert_eq!((body(&mut s, "Post").y, body(&mut s, "Post (3)").y), ([0.0, 200.0], [200.0, 330.0]));
}

/// A second cut while the sketch is still open: the step goes to the piece its cut is in, as it does when the sketch is
/// finished between the two.
#[test]
fn a_trim_stays_with_its_end_through_two_cuts_of_one_edit() {
    for finish_between in [false, true] {
        let mut s = Session::default();
        lines(&mut s, "S", &[("p", [0.0, 0.0], [0.0, 300.0]), ("r", [-200.0, 170.0], [200.0, 170.0])]);
        let tube = json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3});
        run(&mut s, "frame.member", json!({"sketch": "S", "profile": tube, "body_name": "Post", "lines": ["p", "r"]}));
        run(&mut s, "frame.trim", json!({"members": ["Post"], "to": ["Post (2)"], "end": "end", "name": "Fit"}));
        assert_eq!(body(&mut s, "Post").y, [0.0, 150.0]);
        run(&mut s, "sketch.edit", json!({"sketch": "S"}));
        let piece = added(&break_at(&mut s, "S", "p", [0, 100]));
        if finish_between {
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "sketch.edit", json!({"sketch": "S"}));
        }
        let reply = break_at(&mut s, "S", &piece, [0, 200]);
        assert!(warnings(&reply).is_empty(), "{reply}");
        run(&mut s, "sketch.finish", json!({}));
        all_built(&s);
        let mut posts: Vec<[f64; 2]> = shown(&mut s).into_iter().filter(|b| b.name != "Post (2)").map(|b| b.y).collect();
        posts.sort_by(|a, b| a[0].total_cmp(&b[0]));
        assert_eq!(posts, [[0.0, 100.0], [100.0, 150.0], [200.0, 300.0]], "finished between: {finish_between}");
    }
}

/// A Trim/Extend whose members run out to a cut one goes on ending at the pieces they run at: with a member at each,
/// at both.
#[test]
fn a_trim_to_a_cut_member_ends_at_the_piece_there() {
    for (members, both) in [(json!(["Post"]), false), (json!(["Post", "Post (2)"]), true)] {
        let mut s = Session::default();
        let posts = [("p", [100.0, 0.0], [100.0, 300.0]), ("q", [-100.0, 0.0], [-100.0, 300.0])];
        lines(&mut s, "S", &[posts[0], posts[1], ("r", [-200.0, 350.0], [200.0, 350.0])]);
        let tube = json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3});
        run(&mut s, "frame.member", json!({"sketch": "S", "profile": tube, "body_name": "Post", "lines": ["p", "q", "r"]}));
        run(&mut s, "frame.trim", json!({"members": members, "to": ["Post (3)"], "name": "Fit"}));
        let ends = |s: &mut Session| (body(s, "Post").y, body(s, "Post (2)").y);
        let want = ([0.0, 330.0], [0.0, if both { 330.0 } else { 300.0 }]);
        assert_eq!(ends(&mut s), want);
        // `Post` is at the piece that gets a new id.
        let reply = break_at(&mut s, "S", "r", [0, 350]);
        assert!(warnings(&reply).is_empty(), "{reply}");
        all_built(&s);
        assert_eq!(ends(&mut s), want);
    }
}

/// Two frames on one line both take its pieces, and a pasted one, which names its bodies by place, keeps the names of
/// its other members. In a component, and with a material of its own in a configuration, the pieces are what the
/// member was there.
#[test]
fn every_frame_on_the_line_takes_its_pieces() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Rack"}));
    uprights(&mut s, "S");
    frame(&mut s, "S", "Post frame", "Post", json!({"lines": ["p1", "p2"]}));
    run(&mut s, "material.assign", json!({"bodies": ["Post"], "material": "Steel"}));
    run(&mut s, "timeline.copy", json!({"features": ["Post frame"]}));
    let copy = run(&mut s, "timeline.paste", json!({}))["pasted"][0]["id"].as_u64().unwrap();
    let copied = s.doc.feature(copy).unwrap().body_names.clone();
    assert_eq!(copied.len(), 2);
    run(&mut s, "config.configure", json!({"materials": ["Post"]}));
    let other = body(&mut s, &copied[1]);
    break_at(&mut s, "S", "p1", [0, 200]);
    all_built(&s);
    let names = s.doc.feature(copy).unwrap().body_names.clone();
    assert_eq!((names.len(), &names[0], &names[2]), (3, &copied[0], &copied[1]), "{names:?}");
    assert_eq!(body(&mut s, &copied[1]), other);
    assert_eq!((body(&mut s, &names[0]).y, body(&mut s, &names[1]).y), ([0.0, 200.0], [200.0, 300.0]));
    let all = shown(&mut s);
    let steel: Vec<[f64; 2]> = all.iter().filter(|b| b.material == "Steel").map(|b| b.y).collect();
    // The pasted `Post` is steel too, as the one it was copied from (#41598).
    assert_eq!((all.len(), steel), (6, [[0.0, 200.0], [200.0, 300.0]].repeat(2)), "{all:?}");
    let table = &s.doc.configs;
    assert_eq!(table.columns.len(), 2, "{:?}", table.columns);
    assert!(table.rows.iter().all(|r| r.cells == ["Steel", "Steel"]), "{:?}", table.rows);
}

/// The lengths of the bends of `Sheet`, sorted, to 0.001 mm.
fn bends(s: &mut Session) -> Vec<f64> {
    let flat = run(s, "sheet.flat_pattern", json!({"body": "Sheet"}));
    let mut lengths: Vec<f64> = flat["bends"].as_array().unwrap().iter().map(|b| (b["length"].as_f64().unwrap() * 1e3).round() / 1e3).collect();
    lengths.sort_by(f64::total_cmp);
    lengths
}

/// What `Sheet` is: its bends, its volume, how many holes its flat has, and the names of its faces.
fn sheet_as_it_is(s: &mut Session) -> (Vec<f64>, f64, usize, Vec<String>) {
    let flat = run(s, "sheet.flat_pattern", json!({"body": "Sheet"}));
    let state = s.model.state();
    let body = state.body("Sheet").unwrap();
    let mut names = solidcraft_doc::naming::face_names(body).to_vec();
    names.sort();
    let volume = solidcraft_kernel::measure(&body.body).unwrap().volume;
    (bends(s), volume, flat["cutouts"].as_array().unwrap().len(), names)
}

fn assert_same_sheet(s: &mut Session, was: &(Vec<f64>, f64, usize, Vec<String>), when: &str) {
    assert_eq!(assert_same_size(s, was, when), was.3, "{when}");
}

/// The bends, the volume and the holes are as they were. Gives the names of the faces.
fn assert_same_size(s: &mut Session, was: &(Vec<f64>, f64, usize, Vec<String>), when: &str) -> Vec<String> {
    all_built(s);
    let now = sheet_as_it_is(s);
    assert_eq!((&now.0, now.2), (&was.0, was.2), "{when}");
    assert!((now.1 - was.1).abs() < 1e-6, "{when}: {} mm3, was {}", now.1, was.1);
    now.3
}

/// The features `Lip` to put on the side `r` of the sheet: a flange, one with segments and a height of its own beside
/// another on the next side, one set back with a second flange on its far edge, and a hem.
fn lips() -> Vec<(&'static str, Vec<(&'static str, Value)>)> {
    let segments = json!([{"from": 0, "to": 0.25}, {"from": 0.25, "to": 1, "height": 15}]);
    vec![
        ("flange", vec![("sheet.flange", json!({"edges": [[100, 30, 0]], "height": 25, "name": "Lip"}))]),
        (
            "segments and a corner",
            vec![("sheet.flange", json!({"edges": [{"point": [100, 30, 0], "segments": segments}, [50, 60, 0]], "height": 25, "name": "Lip"}))],
        ),
        (
            "set back, with a return",
            vec![
                ("sheet.flange", json!({"edges": [[100, 30, 0]], "height": 25, "start_setback": 5, "name": "Lip"})),
                ("sheet.flange", json!({"edges": [[100, 30, -23]], "height": 12, "name": "Return"})),
            ],
        ),
        ("hem", vec![("sheet.hem", json!({"edges": [[100, 30, 0]], "length": 8, "name": "Lip"}))]),
    ]
}

/// #43215, with its script: a Break of the side's line changes nothing of the sheet. The bend is as long as it was and
/// one, the flat has no cut in it, and the faces have the names they had, whether the sketch is open or not when it is
/// broken, when a piece is broken again, and after the design is saved and opened. Undo and Merge Lines give back the
/// feature as it was.
#[test]
fn a_break_leaves_a_flange_or_a_hem_on_the_whole_side() {
    for (what, steps) in lips() {
        for open in [false, true] {
            let mut s = sheet();
            for (command, params) in &steps {
                run(&mut s, command, params.clone());
            }
            let was = sheet_as_it_is(&mut s);
            let lip = s.doc.find_feature("Lip").unwrap().clone();
            if open {
                run(&mut s, "sketch.edit", json!({"sketch": "Outline"}));
            }
            let reply = break_at(&mut s, "Outline", "r", [100, 40]);
            assert!(warnings(&reply).is_empty(), "{what}: {reply}");
            let piece = added(&reply);
            if open {
                run(&mut s, "sketch.finish", json!({}));
            }
            assert_same_sheet(&mut s, &was, what);
            let again = added(&break_at(&mut s, "Outline", &piece, [100, 50]));
            break_at(&mut s, "Outline", "r", [100, 10]);
            assert_same_sheet(&mut s, &was, &format!("{what}, broken three times"));

            let mut opened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
            for suppressed in [true, false] {
                run(&mut opened, "timeline.suppress", json!({"feature": "Lip", "suppressed": suppressed}));
            }
            assert_same_sheet(&mut opened, &was, &format!("{what}, opened"));

            run(&mut s, "edit.undo", json!({}));
            assert_same_sheet(&mut s, &was, &format!("{what}, one Break undone"));
            run(&mut s, "sketch.merge_lines", json!({"sketch": "Outline", "curves": ["r", piece, again]}));
            assert_same_sheet(&mut s, &was, &format!("{what}, merged"));
            let now = s.doc.find_feature("Lip").unwrap();
            assert_eq!((&now.kind, &now.edge_names), (&lip.kind, &lip.edge_names), "{what}");
        }
    }
}

/// The same on a sheet that a flange on the far side or on the next one bent before: its body has one side for the
/// pieces then, named after none of them. What stands on the feature stays too.
#[test]
fn a_break_leaves_the_whole_side_of_a_sheet_bent_before() {
    for (what, steps) in lips() {
        for earlier in [[0, 30, 0], [50, 0, 0]] {
            let mut s = sheet();
            run(&mut s, "sheet.flange", json!({"edges": [earlier], "height": 10, "name": "Earlier"}));
            for (command, params) in &steps {
                run(&mut s, command, params.clone());
            }
            let was = sheet_as_it_is(&mut s);
            let piece = added(&break_at(&mut s, "Outline", "r", [100, 40]));
            assert_same_sheet(&mut s, &was, &format!("{what}, {earlier:?} bent before"));
            break_at(&mut s, "Outline", &piece, [100, 50]);
            break_at(&mut s, "Outline", "r", [100, 10]);
            assert_same_sheet(&mut s, &was, &format!("{what}, {earlier:?} bent before, broken three times"));
        }
    }
}

/// The side moves with its sketch there too, away from the point that was picked.
#[test]
fn a_broken_side_of_a_sheet_bent_before_moves_with_its_sketch() {
    for (command, size, mm) in [("sheet.flange", "height", 25), ("sheet.hem", "length", 8)] {
        let mut s = sheet();
        run(&mut s, "sheet.flange", json!({"edges": [[0, 30, 0]], "height": 10, "name": "Earlier"}));
        run(&mut s, command, json!({"edges": [[100, 30, 0]], (size): mm, "name": "Lip"}));
        let piece = added(&break_at(&mut s, "Outline", "r", [100, 40]));
        run(&mut s, "sketch.edit", json!({"sketch": "Outline"}));
        run(&mut s, "sketch.move", json!({"entities": ["r", piece], "translate": [20, 0]}));
        run(&mut s, "sketch.finish", json!({}));
        all_built(&s);
        assert_eq!(bends(&mut s), [60.0, 60.0], "{command}");
    }
}

/// A flange or hem saved before has no further pieces, and builds as it did then. On a sheet that was bent before, that
/// is on the piece at the middle of the two, 35 mm long in 0.79.0, although its name says the one of 25 mm.
#[test]
fn a_flange_saved_before_builds_as_it_did() {
    use solidcraft_doc::{Document, FeatureKind};
    for (command, size) in [("sheet.flange", "height"), ("sheet.hem", "length")] {
        let mut s = sheet();
        run(&mut s, "sheet.flange", json!({"edges": [[0, 30, 0]], "height": 10, "name": "Earlier"}));
        run(&mut s, command, json!({"edges": [[100, 20, 0]], (size): 20, "name": "Lip"}));
        break_at(&mut s, "Outline", "r", [100, 25]);
        assert_eq!(bends(&mut s), [60.0, 60.0], "{command}");
        let lip = std::sync::Arc::make_mut(&mut s.doc).features.last_mut().unwrap();
        match &mut lip.kind {
            FeatureKind::SheetFlange { runs_on, .. } | FeatureKind::SheetHem { runs_on, .. } => runs_on.clear(),
            other => panic!("{other:?}"),
        }
        let mut saved = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
        all_built(&saved);
        assert_eq!(bends(&mut saved), [35.0, 60.0], "{command}");
    }
}

/// Two features side by side on a broken side, flanges, hems or one of each: a Break of the line of one leaves both as
/// they were, and so does one of the other's then, whichever was made first.
#[test]
fn a_break_beside_another_flange_or_hem_leaves_both() {
    let flange = |y: i32, name: &str| ("sheet.flange", json!({"edges": [[100, y, 0]], "height": 25, "name": name}));
    let hem = |y: i32, name: &str| ("sheet.hem", json!({"edges": [[100, y, 0]], "length": 8, "name": name}));
    let pairs = [
        [flange(20, "One"), flange(45, "Two")],
        [hem(20, "One"), hem(45, "Two")],
        [flange(20, "One"), hem(45, "Two")],
        [hem(20, "One"), flange(45, "Two")],
    ];
    for pair in &pairs {
        for (first, second) in [(0, 1), (1, 0)] {
            for far_piece_first in [false, true] {
                let mut s = sheet();
                let piece = added(&break_at(&mut s, "Outline", "r", [100, 40]));
                for (command, params) in [&pair[first], &pair[second]] {
                    run(&mut s, command, params.clone());
                }
                let was = sheet_as_it_is(&mut s);
                assert_eq!(was.0, [20.0, 40.0], "{pair:?}");
                let mut cuts = [("r", [100, 10]), (piece.as_str(), [100, 50])];
                if far_piece_first {
                    cuts.reverse();
                }
                for (line, at) in cuts {
                    break_at(&mut s, "Outline", line, at);
                    assert_same_size(&mut s, &was, &format!("{pair:?}, {first} made first, broken at {at:?}"));
                }
            }
        }
    }
}

/// Merged into the other piece, the side has that one's id, and the flange is still on it.
#[test]
fn a_flange_follows_its_side_into_the_line_it_is_merged_into() {
    let mut s = sheet();
    run(&mut s, "sheet.flange", json!({"edges": [[100, 30, 0]], "height": 25, "name": "Lip"}));
    let piece = added(&break_at(&mut s, "Outline", "r", [100, 40]));
    run(&mut s, "sketch.merge_lines", json!({"sketch": "Outline", "curves": [piece, "r"]}));
    all_built(&s);
    assert_eq!(bends(&mut s), [60.0]);
    assert_eq!(s.doc.find_feature("Lip").unwrap().edge_names, [format!("F2:bottom|F2:side:{piece}")]);
}

/// The same for a line the flange did not stand on: it was made after the Break, on the new piece alone. Broken again,
/// the side is still whole.
#[test]
fn a_flange_on_one_piece_follows_it_into_the_line_it_is_merged_into() {
    for broken in [false, true] {
        let mut s = sheet();
        let piece = added(&break_at(&mut s, "Outline", "r", [100, 40]));
        run(&mut s, "sheet.flange", json!({"edges": [[100, 45, 0]], "height": 25, "name": "Lip"}));
        if broken {
            break_at(&mut s, "Outline", &piece, [100, 50]);
        }
        assert_eq!(bends(&mut s), [20.0]);
        run(&mut s, "sketch.merge_lines", json!({"sketch": "Outline", "curves": ["r", piece]}));
        all_built(&s);
        assert_eq!(bends(&mut s), [60.0], "broken {broken}");
        break_at(&mut s, "Outline", "r", [100, 20]);
        all_built(&s);
        assert_eq!(bends(&mut s), [60.0], "broken {broken}, and the merged line too");
    }
}

/// A flange or hem with an edge picked on both pieces is one bend once they are one line, the sheet as if it was picked
/// there once. Where the two have heights of their own, which one it takes is asked.
#[test]
fn edges_on_both_pieces_are_one_bend_once_merged() {
    let merged = |command: &str, edges: Value, size: &str, mm: i32| {
        let mut s = sheet();
        let piece = added(&break_at(&mut s, "Outline", "r", [100, 40]));
        run(&mut s, command, json!({"edges": edges, (size): mm, "name": "Lip"}));
        assert_eq!(bends(&mut s), [20.0, 40.0], "{command}");
        run(&mut s, "sketch.merge_lines", json!({"sketch": "Outline", "curves": ["r", piece]}));
        s
    };
    for (command, size, mm) in [("sheet.flange", "height", 25), ("sheet.hem", "length", 8)] {
        let mut whole = sheet();
        run(&mut whole, command, json!({"edges": [[100, 30, 0]], (size): mm, "name": "Lip"}));
        let want = sheet_as_it_is(&mut whole);
        assert_same_sheet(&mut merged(command, json!([[100, 30, 0], [100, 50, 0]]), size, mm), &want, command);
    }
    let s = merged("sheet.flange", json!([[100, 30, 0], {"point": [100, 50, 0], "height": 15}]), "height", 25);
    let why = error_of(&s, "Lip").unwrap();
    assert!(why.contains("edges 1 and 2") && why.contains("one edge of the sheet, with different values"), "{why}");
}

/// Two features on the pieces, whichever was made first: the one on the line that is kept has the merged line. The other
/// loses its edge and says so, or stays on the piece it has besides.
#[test]
fn a_merged_line_stays_with_the_feature_on_the_line_kept() {
    for (first, second) in [("Kept", "Gone"), ("Gone", "Kept")] {
        for broken in [false, true] {
            let mut s = sheet();
            let piece = added(&break_at(&mut s, "Outline", "r", [100, 40]));
            for name in [first, second] {
                let y = if name == "Kept" { 30 } else { 45 };
                run(&mut s, "sheet.flange", json!({"edges": [[100, y, 0]], "height": 25, "name": name}));
            }
            if broken {
                break_at(&mut s, "Outline", &piece, [100, 50]);
            }
            assert_eq!(bends(&mut s), [20.0, 40.0]);
            run(&mut s, "sketch.merge_lines", json!({"sketch": "Outline", "curves": ["r", piece]}));
            assert_eq!(error_of(&s, "Kept"), None, "{first} first, broken {broken}");
            if broken {
                all_built(&s);
                assert_eq!(bends(&mut s), [10.0, 50.0], "{first} first");
            } else {
                let why = error_of(&s, "Gone").unwrap();
                assert!(why.contains(&format!("`F2:bottom|F2:side:{piece}` no longer exists")), "{why}");
                assert_eq!(bends(&mut s), [60.0], "{first} first");
            }
        }
    }
}

/// Pieces that no longer lie in one line, as the point between them was moved, are bent each on its own, as two
/// edges picked by hand are.
#[test]
fn pieces_moved_out_of_line_keep_a_bend_each() {
    for lip in [json!({"edges": [[100, 30, 0]], "height": 25, "name": "Lip"}), json!({"edges": [[100, 30, 0]], "length": 8, "name": "Lip"})] {
        let mut s = sheet();
        run(&mut s, if lip.get("height").is_some() { "sheet.flange" } else { "sheet.hem" }, lip);
        run(&mut s, "sketch.edit", json!({"sketch": "Outline"}));
        let reply = break_at(&mut s, "Outline", "r", [100, 40]);
        run(&mut s, "sketch.move", json!({"entities": [reply["created"]["points"][0]], "translate": [5, 0]}));
        run(&mut s, "sketch.finish", json!({}));
        all_built(&s);
        let lengths = bends(&mut s);
        assert!(lengths.len() == 2 && lengths.iter().sum::<f64>() > 59.0, "{lengths:?}");
    }
}

/// Of three pieces, the last one only meets the one in the middle, not the one that was picked: it is bent too.
#[test]
fn a_piece_beyond_another_one_moved_out_of_line_is_bent_too() {
    for (command, size, mm) in [("sheet.flange", "height", 25), ("sheet.hem", "length", 8)] {
        let mut s = sheet();
        run(&mut s, command, json!({"edges": [[100, 10, 0]], (size): mm, "name": "Lip"}));
        run(&mut s, "sketch.edit", json!({"sketch": "Outline"}));
        let first = break_at(&mut s, "Outline", "r", [100, 20]);
        let second = break_at(&mut s, "Outline", &added(&first), [100, 40]);
        let points = [&first, &second].map(|reply| reply["created"]["points"][0].clone());
        run(&mut s, "sketch.move", json!({"entities": points, "translate": [5, 0]}));
        run(&mut s, "sketch.finish", json!({}));
        all_built(&s);
        let lengths = bends(&mut s);
        assert!(lengths.len() == 3 && lengths.iter().sum::<f64>() > 59.0, "{command}: {lengths:?}");
    }
}

/// A Trim takes the middle of the side away, where a notch is drawn: a bend stays on each piece left.
#[test]
fn a_trim_of_the_middle_leaves_a_bend_on_each_piece() {
    let mut s = sheet();
    run(&mut s, "sheet.flange", json!({"edges": [[100, 10, 0]], "height": 25, "name": "Lip"}));
    run(&mut s, "sketch.edit", json!({"sketch": "Outline"}));
    for (id, points) in [("n1", [[100, 20], [90, 20]]), ("n2", [[90, 20], [90, 40]]), ("n3", [[90, 40], [100, 40]])] {
        run(&mut s, "sketch.line", json!({"points": points, "ids": [id]}));
    }
    let reply = run(&mut s, "sketch.trim", json!({"curve": "r", "at": [100, 30]}));
    assert!(warnings(&reply).is_empty(), "{reply}");
    run(&mut s, "sketch.finish", json!({}));
    all_built(&s);
    assert_eq!(bends(&mut s), [20.0, 20.0]);
}

/// Another value changed, the flange stays on the whole side. Its edges sent again say which pieces it stands on: one of
/// them, or both, which are one bend again.
#[test]
fn an_edit_says_which_pieces_a_flange_stands_on() {
    for (command, size) in [("sheet.flange", "height"), ("sheet.hem", "length")] {
        let mut s = sheet();
        run(&mut s, command, json!({"edges": [[100, 30, 0]], (size): 20, "name": "Lip"}));
        break_at(&mut s, "Outline", "r", [100, 40]);
        run(&mut s, "timeline.edit", json!({"feature": "Lip", "set": {(size): "18"}}));
        assert_eq!(bends(&mut s), [60.0], "{command}");
        // The first is the point the feature has.
        let one = [([100, 30, 0], 40.0), ([100, 20, 0], 40.0), ([100, 50, 0], 20.0)].map(|(point, want)| (json!([point]), want));
        for (edges, want) in one.into_iter().chain([(json!([[100, 20, 0], [100, 50, 0]]), 20.0 + 40.0)]) {
            let mut by_edit = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
            run(&mut by_edit, "timeline.edit", json!({"feature": "Lip", "set": {"edges": edges}}));
            assert_eq!(bends(&mut by_edit), [want], "{command} {edges}");
            let params = json!({"edges": edges, (size): 18});
            let mut by_window = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
            run(&mut by_window, "timeline.redefine", json!({"feature": "Lip", "command": command, "params": params}));
            assert_eq!(bends(&mut by_window), [want], "{command} {edges}, redefined");
        }
    }
}

/// Where a flange made before leaves the pieces one edge of the body, an edit that sends a point on that edge means the
/// whole side, and the window of the feature shows the edge once.
#[test]
fn an_edit_on_a_sheet_bent_before_keeps_the_whole_side() {
    use solidcraft_doc::{Document, FeatureKind};
    for (command, size) in [("sheet.flange", "height"), ("sheet.hem", "length")] {
        let mut s = sheet();
        run(&mut s, "sheet.flange", json!({"edges": [[0, 30, 0]], "height": 10, "name": "Earlier"}));
        run(&mut s, command, json!({"edges": [[100, 30, 0]], (size): 20, "name": "Lip"}));
        break_at(&mut s, "Outline", "r", [100, 40]);
        let lip = s.doc.find_feature("Lip").unwrap().clone();
        match solidcraft_doc::picked_on_each_piece(&s.doc, &s.model.state_before(lip.id), &lip) {
            Some(FeatureKind::SheetFlange { edges, .. }) => assert_eq!(edges.len(), 1),
            Some(FeatureKind::SheetHem { edges, .. }) => assert_eq!(edges.len(), 1),
            shown => panic!("{command}: {shown:?}"),
        }
        // The first is the point the feature has.
        for y in [30, 20, 50] {
            let params = json!({"edges": [[100, y, 0]], (size): 20});
            let by_edit = json!({"feature": "Lip", "set": {"edges": [[100, y, 0]]}});
            let by_window = json!({"feature": "Lip", "command": command, "params": params});
            for (edit, sent) in [("timeline.edit", by_edit), ("timeline.redefine", by_window)] {
                let mut again = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
                run(&mut again, edit, sent);
                all_built(&again);
                assert_eq!(bends(&mut again), [60.0, 60.0], "{command} {edit} at {y}");
                assert_eq!(again.doc.find_feature("Lip").unwrap().edge_names, lip.edge_names, "{command} {edit} at {y}");
            }
        }
    }
}

/// A mirrored flange is as long as the side it was copied from.
#[test]
fn a_copy_of_a_flange_on_a_broken_side_is_whole() {
    let mut s = sheet();
    run(&mut s, "sheet.flange", json!({"edges": [[100, 30, 0]], "height": 25, "name": "Lip"}));
    run(&mut s, "solid.mirror", json!({"features": ["Lip"], "plane": {"origin": [50, 0, 0], "normal": [1, 0, 0]}}));
    let was = sheet_as_it_is(&mut s);
    assert_eq!(was.0, [60.0, 60.0]);
    break_at(&mut s, "Outline", "r", [100, 40]);
    assert_same_sheet(&mut s, &was, "mirrored");
}

/// A mirrored flange has each bend of the one it is copied from, also where a piece is bent on its own.
#[test]
fn a_copy_of_a_flange_has_the_bend_of_each_piece() {
    let mut s = sheet();
    run(&mut s, "sheet.flange", json!({"edges": [[100, 30, 0]], "height": 25, "name": "Lip"}));
    run(&mut s, "solid.mirror", json!({"features": ["Lip"], "plane": {"origin": [50, 0, 0], "normal": [1, 0, 0]}}));
    run(&mut s, "sketch.edit", json!({"sketch": "Outline"}));
    for (line, x, out) in [("r", 100, 5), ("l", 0, -5)] {
        let reply = break_at(&mut s, "Outline", line, [x, 40]);
        run(&mut s, "sketch.move", json!({"entities": [reply["created"]["points"][0]], "translate": [out, 0]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    all_built(&s);
    let lengths = bends(&mut s);
    assert!(lengths.len() == 4 && lengths[0] == lengths[1] && lengths[2] == lengths[3], "{lengths:?}");
}

/// Two edges in one line that were picked by hand stay two bends, as a design saved before has them.
#[test]
fn edges_picked_on_both_pieces_stay_two_bends() {
    let mut s = sheet();
    break_at(&mut s, "Outline", "r", [100, 40]);
    run(&mut s, "sheet.flange", json!({"edges": [[100, 30, 0], [100, 50, 0]], "height": 25, "name": "Lip"}));
    assert_eq!(bends(&mut s), [20.0, 40.0]);
    run(&mut s, "timeline.edit", json!({"feature": "Lip", "set": {"height": "20"}}));
    assert_eq!(bends(&mut s), [20.0, 40.0]);
}

/// Nothing is said where every feature keeps what it had: a line without a member or flange, a
/// continuous frame, a suppressed one, a solid with a fillet, and a sheet recognized in a solid.
#[test]
fn a_break_that_changes_no_feature_says_nothing() {
    let quiet = |s: &mut Session, sketch: &str, curve: &str, at: Value| {
        let reply = run(s, "sketch.break", json!({"sketch": sketch, "curve": curve, "points": [at]}));
        assert!(warnings(&reply).is_empty(), "{sketch} {curve}: {reply}");
    };
    let mut s = Session::default();
    uprights(&mut s, "Listed");
    frame(&mut s, "Listed", "One", "One", json!({"lines": ["p1"]}));
    quiet(&mut s, "Listed", "p2", json!([200, 200]));
    uprights(&mut s, "Run");
    frame(&mut s, "Run", "Whole", "Whole", json!({"lines": ["p1"], "continuous": true}));
    quiet(&mut s, "Run", "p1", json!([0, 200]));
    uprights(&mut s, "Off");
    frame(&mut s, "Off", "Unused", "Unused", json!({"lines": ["p1"]}));
    run(&mut s, "timeline.suppress", json!({"feature": "Unused", "suppressed": true}));
    quiet(&mut s, "Off", "p1", json!([0, 200]));

    let mut s = sheet();
    run(&mut s, "sheet.flange", json!({"edges": [[100, 30, 0]], "height": 25, "name": "Lip"}));
    quiet(&mut s, "Outline", "l", json!([0, 40]));

    let mut s = sheet_session();
    rectangle(&mut s, "Block");
    run(&mut s, "solid.extrude", json!({"sketch": "Block", "distance": 10, "operation": "new", "body_name": "Solid"}));
    run(&mut s, "solid.fillet", json!({"edges": [[100, 30, 10]], "radius": 3}));
    quiet(&mut s, "Block", "r", json!([100, 40]));

    let mut s = sheet_session();
    rectangle(&mut s, "Plate");
    run(&mut s, "solid.extrude", json!({"sketch": "Plate", "distance": 2, "operation": "new", "body_name": "Sheet"}));
    run(&mut s, "sheet.recognize", json!({"body": "Sheet"}));
    run(&mut s, "sheet.flange", json!({"edges": [[100, 30, 0]], "height": 25, "name": "Lip"}));
    quiet(&mut s, "Plate", "r", json!([100, 40]));
}
