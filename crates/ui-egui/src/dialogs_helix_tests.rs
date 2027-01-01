//! The Helix dialog: it opens from the SKETCH tab's command in a sketch, builds the parameters
//! `sketch.helix` takes, makes the same link the command makes, shows the command's refusal and
//! leaves the design as it was, and reopens on a helix with its stored values, OK changing that
//! link in place.

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::sketch::{HelixEnd, HelixInput, LinkSource};

use super::*;
use crate::dialogs::{Kind, apply_commands};
use crate::dialogs_surface::Surf;
use crate::scenario::Harness;

/// A cylinder `Bar` of radius 10 from z = 0 to 40, and an XY sketch being edited.
fn bar() -> Harness {
    let mut h = Harness::new();
    let run = |h: &mut Harness, c: &str, p: Value| h.app.run(c, p).unwrap_or_else(|e| panic!("{c}: {e}"));
    run(&mut h, "solid.cylinder", json!({"radius": 10, "height": 40, "body_name": "Bar"}));
    run(&mut h, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    h.settle();
    h
}

fn opts(h: &Harness) -> &HelixOpts {
    match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::Surface(Surf::Helix(o))) => o,
        other => panic!("not the Helix dialog: {other:?}"),
    }
}

fn opts_mut(h: &mut Harness) -> &mut HelixOpts {
    match h.app.dialog.as_mut().map(|d| &mut d.kind) {
        Some(Kind::Surface(Surf::Helix(o))) => o,
        _ => panic!("not the Helix dialog"),
    }
}

fn face(h: &Harness, p: Vec3) -> Sel {
    crate::dialogs::face_sel_on(&h.app.session, Some("Bar"), p).unwrap()
}

/// The dialog's pick inputs, by label.
fn labels(h: &Harness) -> Vec<&'static str> {
    h.app.dialog.as_ref().unwrap().inputs.iter().map(|i| i.label).collect()
}

fn input_mut<'a>(h: &'a mut Harness, label: &str) -> &'a mut crate::selection::SelInput {
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs.iter_mut().find(|i| i.label == label).unwrap_or_else(|| panic!("no {label} input"))
}

fn set_pick(h: &mut Harness, label: &str, sel: Sel) {
    input_mut(h, label).items = vec![sel];
}

/// The links of the sketch being edited, as stored.
fn links(h: &Harness) -> Vec<(String, LinkSource)> {
    let sid = h.app.session.active_sketch.unwrap();
    let sk = h.app.session.doc.sketch(sid).unwrap();
    sk.links.iter().map(|l| (l.id.clone(), l.source.clone())).collect()
}

#[test]
fn the_dialog_makes_the_link_the_command_makes() {
    let mut h = bar();
    h.app.start("sketch.helix");
    h.settle();
    assert_eq!(opts(&h).link, None);
    // Both conditions are angles: only the face is picked.
    assert_eq!(labels(&h), [FACE]);
    // Nothing picked: no parameters, and the reason says what to pick.
    let e = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_err();
    assert_eq!(e, tr!("ui.helix_pick_face"));
    let f = face(&h, Vec3::new(10.0, 0.0, 20.0));
    set_pick(&mut h, FACE, f);
    opts_mut(&mut h).turns = "4".into();
    opts_mut(&mut h).direction = 1;
    let cmds = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let (cmd, p) = &cmds[0];
    assert_eq!(cmd, "sketch.helix");
    assert_eq!(p["body"], json!("Bar"));
    assert_eq!(p["input"], json!("turns"));
    assert_eq!(p["turns"], json!(4.0));
    assert_eq!(p["start"], json!({"angle": 0.0}));
    assert_eq!(p["end"], json!({"angle": 0.0}));
    assert_eq!(p["direction"], json!("counterclockwise"));
    assert!(p.get("pitch").is_none() && p.get("link").is_none(), "{p}");
    // The command run by hand with those parameters, in a copy of the design.
    let mut twin = h.app.session.scratch();
    let reply = twin.execute(cmd, p).unwrap();
    let st = twin.model.state();
    let by_hand = st.sketch(twin.active_sketch.unwrap()).unwrap().sketch.links[0].source.clone();
    drop(st);
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "OK made it: {:?}", h.app.status);
    let made = links(&h);
    assert_eq!(made.len(), 1);
    assert_eq!(made[0].1, by_hand, "the dialog stores what the command stores");
    // The status line gives the turns and pitch the command reported.
    let shown = h.app.status.as_ref().map(|(s, ..)| s.clone()).unwrap_or_default();
    assert_eq!(Some(shown), status(&reply));
}

#[test]
fn point_conditions_send_the_picked_points_and_turns_and_pitch_end_at_an_angle() {
    let mut h = bar();
    h.app.start("sketch.helix");
    h.settle();
    let (f, a, b) = (face(&h, Vec3::new(10.0, 0.0, 20.0)), face(&h, Vec3::new(0.0, 10.0, 5.0)), face(&h, Vec3::new(0.0, -10.0, 25.0)));
    set_pick(&mut h, FACE, f);
    {
        let o = opts_mut(&mut h);
        o.input = 1;
        o.pitch = "6 mm".into();
        o.start = 1;
        o.end = 1;
    }
    // Point conditions show their point picks.
    h.settle();
    assert_eq!(labels(&h), [FACE, START_POINT, END_POINT]);
    set_pick(&mut h, START_POINT, a);
    set_pick(&mut h, END_POINT, b);
    let cmds = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let p = &cmds[0].1;
    assert_eq!(p["input"], json!("pitch"));
    assert_eq!(p["pitch"], json!(6.0));
    assert!(p.get("turns").is_none(), "{p}");
    let pt = |v: &Value| Vec3::new(v[0].as_f64().unwrap(), v[1].as_f64().unwrap(), v[2].as_f64().unwrap());
    assert!(pt(&p["start"]["point"]).dist(Vec3::new(0.0, 10.0, 5.0)) < 1e-6, "{p}");
    assert!(pt(&p["end"]["point"]).dist(Vec3::new(0.0, -10.0, 25.0)) < 1e-6, "{p}");
    // Turns and pitch fix the height: the end goes as the angle whatever the end choice says.
    opts_mut(&mut h).input = 2;
    let cmds = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let p = &cmds[0].1;
    assert_eq!(p["input"], json!("turns_and_pitch"));
    assert!(p["end"].get("angle").is_some(), "{p}");
    // A point condition with no point picked says what to pick.
    opts_mut(&mut h).input = 0;
    input_mut(&mut h, START_POINT).items.clear();
    let e = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_err();
    assert_eq!(e, tr!("ui.helix_pick_point"));
}

#[test]
fn a_flat_face_is_refused_and_the_design_is_unchanged() {
    let mut h = bar();
    h.app.start("sketch.helix");
    h.settle();
    let top = face(&h, Vec3::new(3.0, 0.0, 40.0));
    set_pick(&mut h, FACE, top);
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_some(), "the refusal keeps the dialog open");
    assert!(links(&h).is_empty());
}

#[test]
fn edit_reopens_the_helix_and_ok_changes_it_in_place() {
    let mut h = bar();
    let r = h
        .app
        .run(
            "sketch.helix",
            json!({"face": [10, 0, 20], "input": "pitch", "pitch": 8, "start": {"angle": 33.3000000001}, "end": {"angle": 90.00000000000001}}),
        )
        .unwrap();
    let link = r["link"].as_str().unwrap().to_string();
    h.settle();
    assert!(edit(&mut h.app, &link));
    h.settle();
    assert_eq!(opts(&h).link.as_deref(), Some(link.as_str()));
    assert_eq!(opts(&h).input, 1);
    assert_eq!(opts(&h).end_angle, "90.00000000000001 deg");
    opts_mut(&mut h).pitch = "4 mm".into();
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.status);
    let made = links(&h);
    assert_eq!(made.len(), 1, "changed in place, not added");
    assert_eq!(made[0].0, link);
    let LinkSource::Helix { helix, .. } = &made[0].1 else { panic!("a helix") };
    assert_eq!(helix.input, HelixInput::Pitch);
    assert_eq!(helix.pitch, 4.0);
    // Stored angles with more digits than any rounding would keep come back unchanged.
    assert_eq!(helix.start, HelixEnd::Angle(33.3000000001));
    assert_eq!(helix.end, HelixEnd::Angle(90.00000000000001));
}

#[test]
fn a_point_pick_hides_while_its_condition_is_an_angle_and_keeps_its_point() {
    let mut h = bar();
    h.app.start("sketch.helix");
    h.settle();
    let a = face(&h, Vec3::new(0.0, 10.0, 5.0));
    opts_mut(&mut h).start = 1;
    h.settle();
    assert_eq!(labels(&h), [FACE, START_POINT]);
    set_pick(&mut h, START_POINT, a.clone());
    // Back to an angle: the pick hides, and is not sent.
    opts_mut(&mut h).start = 0;
    h.settle();
    assert_eq!(labels(&h), [FACE]);
    // A point again: the same point is back.
    opts_mut(&mut h).start = 1;
    h.settle();
    assert_eq!(labels(&h), [FACE, START_POINT]);
    assert_eq!(input_mut(&mut h, START_POINT).items, vec![a]);
}

#[test]
fn angles_go_to_the_command_in_degrees() {
    let mut h = bar();
    h.app.start("sketch.helix");
    h.settle();
    let f = face(&h, Vec3::new(10.0, 0.0, 20.0));
    set_pick(&mut h, FACE, f);
    {
        let o = opts_mut(&mut h);
        o.start_angle = "30 deg".into();
        o.end_angle = "12.345 deg".into();
    }
    let cmds = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(cmds[0].1["start"], json!({"angle": 30.0}));
    assert_eq!(cmds[0].1["end"], json!({"angle": 12.345}));
    // An expression goes as the shortest number of degrees with its radians: no conversion
    // noise (29.999999999999996) and no digits cut off.
    for (text, deg) in [("20 deg + 10 deg", Some(30.0)), ("33.3000000001 deg * 1", Some(33.3000000001)), ("0.5 rad", None)] {
        opts_mut(&mut h).end_angle = text.into();
        let cmds = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        let got = cmds[0].1["end"]["angle"].as_f64().unwrap();
        match deg {
            Some(d) => assert_eq!(got, d, "{text}"),
            None => assert_eq!(got.to_radians(), 0.5, "{text}: {got}"),
        }
    }
}

fn turn(h: &mut Harness, name: &str, to: [f64; 3]) {
    h.step(&json!({"drag":[{"handle":name},{"world":to}],"steps":12})).unwrap();
    h.settle();
}

#[test]
fn helix_turn_together_crosses_zero_and_keeps_the_link_and_driving_values() {
    for (width, height) in [(1280, 720), (900, 600)] {
        let mut h = bar();
        h.call("ui.resize", json!({"width":width,"height":height}));
        h.app.start("sketch.helix");
        h.settle();
        let f = face(&h, Vec3::new(10.0, 0.0, 20.0));
        set_pick(&mut h, FACE, f);
        let o = opts_mut(&mut h);
        o.input = 2;
        o.turns = "3".into();
        o.pitch = "6 mm".into();
        o.start_angle = "-10 deg".into();
        o.end_angle = "-10 deg".into();
        h.step(&json!({"call":"ui.view","params":{"view":"top"}})).unwrap();
        if width == 900 {
            // The small window has room for the handles only left of the dialog.
            h.call("ui.camera", json!({"target":[52,21,0]}));
        }
        h.settle();
        // Looking down the shaft, all three angle handles would coincide.
        let positions = ["helix_start", "helix_end", "helix_both"].map(|name| h.at(&json!({"handle":name})).unwrap());
        for (i, p) in positions.iter().enumerate() {
            for q in &positions[..i] {
                assert!((p[0] - q[0]).abs().max((p[1] - q[1]).abs()) > 10.0);
            }
            assert!(!crate::shell::covered(&h.app, egui::pos2(p[0] as f32, p[1] as f32)), "{width}: {p:?}");
        }
        let undo = h.app.session.undo.len();
        turn(&mut h, "helix_both", [0.0, 10.0, 9.0]);
        let d = h.app.dialog.as_ref().unwrap();
        let preview = crate::dialogs::preview_commands(&h.app, d).unwrap();
        let commands = apply_commands(&h.app, d).unwrap();
        assert_eq!(preview, commands);
        let p = &commands[0].1;
        assert_eq!(p["start"], json!({"angle":90.0}));
        assert_eq!(p["end"], p["start"]);
        assert_eq!((&p["turns"], &p["pitch"]), (&json!(3.0), &json!(6.0)));
        assert!(links(&h).is_empty());
        h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
        h.settle();
        let link = links(&h)[0].0.clone();
        assert_eq!(h.app.session.undo.len(), undo + 1);
        assert!(edit(&mut h.app, &link));
        h.settle();
        turn(&mut h, "helix_end", [-10.0, 0.0, 18.0]);
        assert_eq!(opts(&h).start_angle, "90 deg");
        assert_eq!(opts(&h).end_angle, "180 deg");
        h.step(&json!({"widget":"Cancel"})).unwrap();
        h.settle();
        assert!(edit(&mut h.app, &link));
        h.settle();
        assert_eq!(opts(&h).end_angle, "90 deg");
        turn(&mut h, "helix_start", [10.0, 0.0, 0.0]);
        assert_eq!(opts(&h).end_angle, "90 deg");
        h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
        h.settle();
        let after = links(&h);
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].0, link);
        let LinkSource::Helix { helix, .. } = &after[0].1 else { panic!("helix") };
        assert_eq!((helix.start, helix.end), (HelixEnd::Angle(0.0), HelixEnd::Angle(90.0)));
        h.app.run("edit.undo", json!({})).unwrap();
        let LinkSource::Helix { helix, .. } = &links(&h)[0].1 else { panic!("helix") };
        assert_eq!(helix.start, HelixEnd::Angle(90.0));
    }
}

/// The bar's end lies under the sketch's panel in the view, its angles pointing down: the handles
/// go along that ray until they are clear of the panel, where they can be seen and pulled.
#[test]
fn helix_turn_keeps_its_handles_off_the_panels() {
    let mut h = bar();
    h.app.start("sketch.helix");
    h.settle();
    let f = face(&h, Vec3::new(10.0, 0.0, 20.0));
    set_pick(&mut h, FACE, f);
    let o = opts_mut(&mut h);
    (o.start_angle, o.end_angle) = ("-90 deg".into(), "-90 deg".into());
    h.step(&json!({"call":"ui.view","params":{"view":"top"}})).unwrap();
    h.call("ui.camera", json!({"target":[-79,-31,0]}));
    h.settle();
    let end = h.at(&json!({"world":[0,-10,20]})).unwrap();
    assert!(crate::shell::covered(&h.app, egui::pos2(end[0] as f32, end[1] as f32)), "the end itself is under a panel");
    for name in ["helix_start", "helix_end", "helix_both"] {
        let [x, y] = h.at(&json!({"handle":name})).unwrap();
        assert!(!crate::shell::covered(&h.app, egui::pos2(x as f32, y as f32)), "{name}: {x} {y}");
    }
    turn(&mut h, "helix_end", [10.0, 0.0, 20.0]);
    assert_eq!((opts(&h).start_angle.as_str(), opts(&h).end_angle.as_str()), ("-90 deg", "0 deg"));
}

#[test]
fn helix_turn_leaves_a_picked_start_and_a_formula_alone() {
    let mut h = bar();
    let made = h.app.run("sketch.helix", json!({"face":[10,0,20],"start":{"point":[10,0,5]},"end":{"angle":0},"turns":3})).unwrap();
    h.settle();
    assert!(edit(&mut h.app, made["link"].as_str().unwrap()));
    h.settle();
    for name in ["helix_start", "helix_both"] {
        assert!(h.at(&json!({"handle":name})).is_err());
    }
    assert!(h.at(&json!({"handle":"helix_end"})).is_ok());
    opts_mut(&mut h).end_angle = "12.345 deg + 10 deg".into();
    h.frames(3);
    assert!(h.at(&json!({"handle":"helix_end"})).is_err());
    let p = &apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1;
    assert_eq!(p["start"]["point"], json!([10.0, 0.0, 5.0]));
    assert!((p["end"]["angle"].as_f64().unwrap() - 22.345).abs() < 1e-10);
}

#[test]
fn helix_turn_reopens_stored_points_in_the_turned_sketch_frame() {
    let mut h = Harness::new();
    h.app.run("component.create", json!({"name":"Shaft","activate":true,"grounded":false})).unwrap();
    h.app.run("solid.cylinder", json!({"radius":10,"height":40,"body_name":"Bar"})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence":"Shaft:1","to_matrix":[0,-1,0,30,1,0,0,0,0,0,1,0]})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Path"})).unwrap();
    let made = h.app.run("sketch.helix", json!({"face":[30,10,20],"start":{"point":[30,10,5]},"end":{"angle":0},"turns":3})).unwrap();
    h.settle();
    assert!(edit(&mut h.app, made["link"].as_str().unwrap()));
    h.step(&json!({"call":"ui.view","params":{"view":"iso"}})).unwrap();
    h.step(&json!({"call":"ui.view","params":{"view":"fit"}})).unwrap();
    h.settle();
    let p = &apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1;
    let point: [f64; 3] = serde_json::from_value(p["start"]["point"].clone()).unwrap();
    assert!((Vec3::from(point) - Vec3::new(30.0, 10.0, 5.0)).len() < 1e-8);
    turn(&mut h, "helix_end", [20.0, 0.0, 40.0]);
    assert_eq!(opts(&h).end_angle, "90 deg");
    assert_eq!(opts(&h).start, 1);
}

#[test]
fn helix_turn_evaluates_the_other_angle_with_the_pending_parameter() {
    let mut h = Harness::new();
    h.app.run("parameters.add", json!({"name":"phase","expression":"30 deg"})).unwrap();
    h.app.run("solid.cylinder", json!({"radius":10,"height":40,"body_name":"Bar"})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Path"})).unwrap();
    h.app.start("sketch.helix");
    h.settle();
    let f = face(&h, Vec3::new(10.0, 0.0, 20.0));
    set_pick(&mut h, FACE, f);
    let o = opts_mut(&mut h);
    o.start_angle = "phase".into();
    o.end_angle = "phase + 90 deg".into();
    h.call("ui.view", json!({"view":"top"}));
    h.settle();
    turn(&mut h, "helix_start", [0.0, 10.0, 0.0]);
    let d = h.app.dialog.as_ref().unwrap();
    let cmds = apply_commands(&h.app, d).unwrap();
    assert_eq!(crate::dialogs::preview_commands(&h.app, d).unwrap(), cmds);
    assert_eq!(cmds[0].1["expression"], "90 deg");
    assert_eq!(cmds[1].1["start"]["angle"], 90.0);
    assert_eq!(cmds[1].1["end"]["angle"], 180.0);
    assert_eq!(opts(&h).end_angle, "phase + 90 deg");
    assert_eq!(h.app.session.doc.param("phase").unwrap().expr, "30 deg");
}

fn pull_past_face() -> (Harness, [f64; 2], [f64; 2]) {
    let mut h = bar();
    h.app.start("sketch.helix");
    h.settle();
    let f = face(&h, Vec3::new(10.0, 0.0, 20.0));
    set_pick(&mut h, FACE, f);
    let o = opts_mut(&mut h);
    o.input = 1;
    o.pitch = "60 mm".into();
    o.end_angle = "180 deg".into();
    h.call("ui.view", json!({"view":"top"}));
    h.settle();
    let from = h.at(&json!({"handle":"helix_end"})).unwrap();
    let past = h.at(&json!({"world":[0,-10,30]})).unwrap();
    let pos = |p: [f64; 2]| egui::pos2(p[0] as f32, p[1] as f32);
    h.frame_with(vec![egui::Event::PointerMoved(pos(from))]);
    turn_button(&mut h, from, true);
    h.frame_with(vec![egui::Event::PointerMoved(pos(past))]);
    h.frames(3);
    // Three quarters of a turn needs 45 mm on a 40 mm face.
    assert_eq!(opts(&h).end_angle, "270 deg");
    (h, from, past)
}

fn turn_button(h: &mut Harness, p: [f64; 2], pressed: bool) {
    h.frame_with(vec![egui::Event::PointerButton {
        pos: egui::pos2(p[0] as f32, p[1] as f32),
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }]);
}

#[test]
fn helix_turn_can_reverse_in_one_drag_after_running_past_the_face() {
    let (mut h, _, _) = pull_past_face();
    let back = h.at(&json!({"world":[-10,0,30]})).unwrap();
    h.frame_with(vec![egui::Event::PointerMoved(egui::pos2(back[0] as f32, back[1] as f32))]);
    h.frames(3);
    turn_button(&mut h, back, false);
    h.settle();
    assert_eq!(opts(&h).end_angle, "180 deg");
    let cmds = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    h.app.session.preview(&cmds).unwrap();
}

#[test]
fn helix_turn_can_pick_up_the_last_valid_end_after_releasing_past_the_face() {
    let (mut h, from, past) = pull_past_face();
    turn_button(&mut h, past, false);
    h.settle();
    assert_eq!(opts(&h).end_angle, "270 deg");
    let cmds = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert!(h.app.session.preview(&cmds).is_err());
    for name in ["helix_start", "helix_end", "helix_both"] {
        assert!(h.at(&json!({"handle":name})).is_ok(), "{name}");
    }
    let grip = h.at(&json!({"handle":"helix_end"})).unwrap();
    assert!((grip[0] - from[0]).abs() < 1.0 && (grip[1] - from[1]).abs() < 1.0);
    turn(&mut h, "helix_end", [0.0, 10.0, 30.0]);
    assert_eq!(opts(&h).end_angle, "90 deg");
    let cmds = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    h.app.session.preview(&cmds).unwrap();
}

#[test]
fn helix_turn_stages_one_shared_angle_only_once_and_preserves_a_difference() {
    let mut h = Harness::new();
    h.app.run("parameters.add", json!({"name":"phase","expression":"30 deg"})).unwrap();
    h.app.run("solid.cylinder", json!({"radius":10,"height":40,"body_name":"Bar"})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Path"})).unwrap();
    h.app.start("sketch.helix");
    h.settle();
    let f = face(&h, Vec3::new(10.0, 0.0, 20.0));
    set_pick(&mut h, FACE, f);
    let o = opts_mut(&mut h);
    o.start_angle = "phase".into();
    o.end_angle = "phase".into();
    h.call("ui.view", json!({"view":"top"}));
    h.settle();
    for key in ["helix_start", "helix_end"] {
        assert!(h.at(&json!({"handle":key})).is_err());
    }
    turn(&mut h, "helix_both", [0.0, 10.0, 20.0]);
    let d = h.app.dialog.as_ref().unwrap();
    let preview = crate::dialogs::preview_commands(&h.app, d).unwrap();
    assert_eq!(preview, apply_commands(&h.app, d).unwrap());
    assert_eq!(preview.len(), 2);
    assert_eq!(preview[0].0, "parameters.change");
    assert_eq!(preview[0].1["expression"], "90 deg");
    assert_eq!(preview[1].1["start"], json!({"angle":90.0}));
    assert_eq!(preview[1].1["end"], preview[1].1["start"]);
    opts_mut(&mut h).end_angle = "120.125 deg".into();
    h.settle();
    turn(&mut h, "helix_both", [-10.0, 0.0, 20.0]);
    let cmds = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(cmds[1].1["start"], json!({"angle":180.0}));
    assert_eq!(cmds[1].1["end"], json!({"angle":210.125}));
    h.step(&json!({"widget":"Cancel"})).unwrap();
    h.settle();
    assert_eq!(h.app.session.doc.param("phase").unwrap().expr, "30 deg");
    assert!(links(&h).is_empty());
}
