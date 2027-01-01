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

/// Edit Helix in a component that has been moved (#45515), far away and by less than the part's size
/// (where the stored point (10, 0, 20) lies on the top as it is shown), and at a second placement: the
/// dialog opens with the wall and the start and end points where they are shown, on the placement being
/// edited, and OK leaves the helix as it was.
#[test]
fn edit_in_a_moved_component_reopens_with_its_picks_and_ok_keeps_the_helix() {
    for (second, by) in [(false, [100.0, 0.0, 20.0]), (false, [5.0, 0.0, -20.0]), (true, [50.0, 0.0, 0.0])] {
        let mut h = Harness::new();
        let run = |h: &mut Harness, c: &str, p: Value| h.app.run(c, p).unwrap_or_else(|e| panic!("{c}: {e}"));
        run(&mut h, "component.create", json!({"name": "Part", "grounded": false}));
        run(&mut h, "solid.cylinder", json!({"radius": 10, "height": 40, "body_name": "Bar"}));
        run(&mut h, "component.activate", json!({"component": "root"}));
        if second {
            run(&mut h, "occurrence.copy", json!({"component": "Part", "translate": by}));
        } else {
            run(&mut h, "occurrence.move", json!({"occurrence": "Part:1", "translate": by}));
            run(&mut h, "component.capture_position", json!({}));
        }
        run(&mut h, "component.activate", json!({"component": "Part", "occurrence": if second { "Part:2" } else { "Part:1" }}));
        run(&mut h, "sketch.create", json!({"plane": "XY", "name": "Path"}));
        let shown = |p: [f64; 3]| Vec3::new(p[0] + by[0], p[1] + by[1], p[2] + by[2]);
        let (wall, start, end) = (shown([10.0, 0.0, 20.0]), shown([0.0, -10.0, 5.0]), shown([0.0, 10.0, 30.0]));
        let pt = |p: Vec3| json!([p.x, p.y, p.z]);
        let given = json!({"face": pt(wall), "body": "Bar", "turns": 3, "start": {"point": pt(start)}, "end": {"point": pt(end)}});
        let link = run(&mut h, "sketch.helix", given)["link"].as_str().unwrap().to_string();
        h.settle();
        let stored = |h: &Harness| match links(h).as_slice() {
            [(id, LinkSource::Helix { body, at, helix })] => (id.clone(), body.clone(), *at, helix.clone()),
            other => panic!("{by:?}: one helix: {other:?}"),
        };
        // The helix's points, in the part's frame.
        let drawn = |h: &Harness| -> Vec<Vec3> {
            let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
            sk.link_wires(&link).iter().flat_map(|w| sk.wires[*w].pts.clone()).collect()
        };
        let (before, curve) = (stored(&h), drawn(&h));
        assert!(curve.len() > 2, "{by:?}: {curve:?}");
        assert_eq!((before.0.as_str(), before.1.as_str()), (link.as_str(), "Bar"));
        assert!(before.2.dist(Vec3::new(10.0, 0.0, 20.0)) < 1e-9, "{by:?}: kept in the part's frame: {:?}", before.2);

        assert!(edit(&mut h.app, &link));
        h.settle();
        assert_eq!(labels(&h), [FACE, START_POINT, END_POINT]);
        let on_bar = if second { "Bar (Part:2)" } else { "Bar" };
        for (label, at) in [(FACE, wall), (START_POINT, start), (END_POINT, end)] {
            let Some(Sel::Face { index: expected, .. }) = crate::dialogs::face_sel_on(&h.app.session, Some(on_bar), at) else {
                panic!("{by:?}: the wall is shown at {at:?}")
            };
            match input_mut(&mut h, label).items.as_slice() {
                [Sel::Face { body, index, point }] => {
                    assert_eq!((body.as_str(), *index), (on_bar, expected), "{by:?} {label}");
                    assert!(point.dist(at) < 1e-9, "{by:?} {label}: {point:?}");
                }
                other => panic!("{by:?} {label}: {other:?}"),
            }
        }
        h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{by:?}: {:?}", h.app.status);
        let after = stored(&h);
        assert_eq!((&after.0, &after.1), (&before.0, &before.1), "{by:?}");
        assert!(after.2.dist(before.2) < 1e-9, "{by:?}: {:?}", after.2);
        for (a, b) in [(after.3.start, before.3.start), (after.3.end, before.3.end)] {
            let (HelixEnd::Point(a), HelixEnd::Point(b)) = (a, b) else { panic!("{by:?}: a start and an end point") };
            assert!(a.dist(b) < 1e-9, "{by:?}: {a:?}");
        }
        assert_eq!(after.3.turns, before.3.turns, "{by:?}");
        let now = drawn(&h);
        assert!(now.len() == curve.len() && now.iter().zip(&curve).all(|(a, b)| a.dist(*b) < 1e-9), "{by:?}: the helix moved");
    }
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
