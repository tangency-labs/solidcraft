//! The Draft Angle Curve dialog: it opens from the SKETCH tab's command with Z as the pull
//! direction, builds the parameters `sketch.draft_curve` takes, says what is missing, shows the
//! faces without a curve in the status line, and reopens on a curve with its stored values, OK
//! changing that link in place.

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::sketch::LinkSource;

use super::*;
use crate::dialogs::{Kind, apply_commands};
use crate::dialogs_surface::Surf;
use crate::scenario::Harness;

/// A ball of radius 10 about the origin, a 40 x 40 x 10 block and an upright pin beside it, and an XY
/// sketch being edited.
fn ball() -> Harness {
    let mut h = Harness::new();
    let run = |h: &mut Harness, c: &str, p: Value| h.app.run(c, p).unwrap_or_else(|e| panic!("{c}: {e}"));
    run(&mut h, "solid.sphere", json!({"radius": 10, "center": [0, 0, 0], "body_name": "Ball"}));
    run(&mut h, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [50, 0, 0], "body_name": "Block"}));
    run(&mut h, "solid.cylinder", json!({"radius": 5, "height": 20, "base": [120, 0, 0], "body_name": "Pin"}));
    run(&mut h, "sketch.create", json!({"plane": "XY", "name": "Lines"}));
    h.settle();
    h
}

fn opts_mut(h: &mut Harness) -> &mut DraftCurveOpts {
    match h.app.dialog.as_mut().map(|d| &mut d.kind) {
        Some(Kind::Surface(Surf::DraftCurve(o))) => o,
        _ => panic!("not the Draft Angle Curve dialog"),
    }
}

fn face(h: &Harness, body: &str, p: Vec3) -> Sel {
    crate::dialogs::face_sel_on(&h.app.session, Some(body), p).unwrap()
}

fn pick(h: &mut Harness, input: usize, sels: Vec<Sel>) {
    h.app.dialog.as_mut().unwrap().inputs[input].items = sels;
}

fn refusal(h: &Harness) -> String {
    apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_err()
}

fn sent(h: &Harness) -> Value {
    let (cmd, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    assert_eq!(cmd, COMMAND);
    p
}

/// The links of the sketch being edited, as stored.
fn links(h: &Harness) -> Vec<(String, LinkSource)> {
    let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    sk.links.iter().map(|l| (l.id.clone(), l.source.clone())).collect()
}

fn ok(h: &mut Harness) {
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.status);
}

fn is_z(v: &Value, z: f64) -> bool {
    v[0].as_f64() == Some(0.0) && v[1].as_f64() == Some(0.0) && v[2].as_f64() == Some(z)
}

#[test]
fn the_dialog_makes_the_curve_and_edit_changes_it_in_place() {
    let mut h = ball();
    h.app.start(COMMAND);
    h.settle();
    assert_eq!(*opts_mut(&mut h), DraftCurveOpts::default());
    assert_eq!(refusal(&h), tr!("ui.draft_curve_pick_faces").to_string());
    let on_ball = face(&h, "Ball", Vec3::new(10.0, 0.0, 0.0));
    pick(&mut h, PICKED_FACES, vec![on_ball]);
    // Along Z and 0 degrees without another pick or value.
    let p = sent(&h);
    assert_eq!((&p["body"], &p["angle"]), (&json!("Ball"), &json!(0.0)));
    assert!(is_z(&p["pull"], 1.0) && p.get("link").is_none(), "{p}");
    opts_mut(&mut h).angle = "30 deg".into();
    ok(&mut h);
    let made = links(&h);
    let [(link, LinkSource::DraftCurve { body, faces, pull, angle })] = made.as_slice() else { panic!("{made:?}") };
    assert_eq!((body.as_str(), faces.len(), *pull, *angle), ("Ball", 1, Vec3::Z, 30.0));
    let shown = h.app.status.as_ref().map(|(s, ..)| s.clone()).unwrap_or_default();
    assert_eq!(shown, solidcraft_ui_text::format("ui.draft_curve_done", &[("count", "1")]));

    // The curve's context menu reopens the dialog with what the link holds.
    let sid = h.app.session.active_sketch.unwrap();
    let wire = h.app.session.model.state().sketch(sid).unwrap().sketch.wires[0].id.clone();
    h.app.session.selection = vec![Sel::SketchCurve { id: wire.clone(), sketch: None }];
    assert_eq!(selected(&h.app).as_deref(), Some(link.as_str()));
    let menu: Vec<String> = crate::context_menu::entries(&h.app, &crate::context_menu::Target::Viewport).into_iter().map(|i| i.id).collect();
    assert!(menu.iter().any(|id| id == "ui.editDraftCurve"), "{menu:?}");
    assert!(edit(&mut h.app, link));
    h.settle();
    let o = opts_mut(&mut h);
    assert_eq!((o.flip, o.pull, o.link.as_deref()), (false, None, Some(link.as_str())));
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[PICKED_FACES].items.len(), 1);
    // Pulled the other way: the circle under the middle.
    opts_mut(&mut h).flip = true;
    ok(&mut h);
    let now = links(&h);
    assert_eq!(now.len(), 1, "an edit, not another curve");
    assert!(matches!(&now[0], (l, LinkSource::DraftCurve { pull, angle, .. }) if l == link && *pull == -Vec3::Z && *angle == 30.0), "{now:?}");
    let st = h.app.session.model.state();
    let w = &st.sketch(sid).unwrap().sketch.wires[0];
    assert_eq!(w.id, wire);
    // The kernel's points lie on the circle z = -5 to its fit, 1e-5.
    assert!(w.pts.iter().all(|q| (q.z + 5.0).abs() < 1e-4));
    drop(st);
    // Reopened, the flipped axis is Z with Flip on again.
    assert!(edit(&mut h.app, link));
    assert_eq!((opts_mut(&mut h).flip, opts_mut(&mut h).pull), (true, None));
}

/// The pull direction from a flat face, square to it, and from a round face or edge, along its axis,
/// as Draft Analysis takes them; a stored direction that is no axis stays when another value is
/// edited.
#[test]
fn the_pull_direction_is_picked() {
    let mut h = ball();
    h.app.start(COMMAND);
    h.settle();
    let on_ball = face(&h, "Ball", Vec3::new(10.0, 0.0, 0.0));
    let on_block = face(&h, "Block", Vec3::new(50.0, 20.0, 5.0));
    pick(&mut h, PICKED_FACES, vec![on_ball.clone()]);
    pick(&mut h, PULL, vec![on_block.clone()]);
    let pull = sent(&h)["pull"].clone();
    assert!((pull[0].as_f64().unwrap() + 1.0).abs() < 1e-12, "out of the face x = 50: {pull}");
    // A pin of radius 5 standing up at x = 120.
    let round = [face(&h, "Pin", Vec3::new(125.0, 0.0, 10.0)), crate::dialogs::edge_sel(&h.app.session, Vec3::new(125.0, 0.0, 20.0)).unwrap()];
    for sel in round {
        pick(&mut h, PULL, vec![sel.clone()]);
        let pull = sent(&h)["pull"].clone();
        assert!((pull[2].as_f64().unwrap().abs() - 1.0).abs() < 1e-12, "along the pin: {sel:?} gave {pull}");
    }
    // A ball's face has no axis, and nothing picked is no direction.
    for sels in [vec![on_ball.clone()], Vec::new()] {
        pick(&mut h, PULL, sels);
        assert_eq!(refusal(&h), tr!("ui.draft_curve_pick_pull").to_string());
    }
    // Faces of two bodies are refused.
    pick(&mut h, PICKED_FACES, vec![on_ball, on_block]);
    assert_eq!(refusal(&h), tr!("ui.draft_curve_one_body").to_string());
    let stored = LinkSource::DraftCurve { body: "Ball".into(), faces: vec![Vec3::new(10.0, 0.0, 0.0)], pull: Vec3::new(1.0, 0.0, 1.0), angle: 12.5 };
    let (o, ins) = for_link(&h.app, "l", &stored).unwrap();
    assert!(ins[PULL].items.is_empty());
    let (_, p) = command(&h.app, &o, &ins).unwrap();
    assert_eq!((&p["pull"], &p["angle"], &p["link"]), (&json!([1.0, 0.0, 1.0]), &json!(12.5), &json!("l")));
}

/// A sketch of a part that has been moved, and of one that has been turned by 90 degrees too: the dialog
/// reopens with the faces where they are shown and the direction the world has them in, and OK
/// without a change leaves faces, pull and curve as they were, to the last digit.
#[test]
fn an_edit_in_a_moved_or_turned_part_changes_nothing_by_itself() {
    for turned in [false, true] {
        for (pull, axis, flip) in [
            (json!([0, 0, 1]), Some("Z"), false),
            (json!([0, 0, -1]), Some("Z"), true),
            (json!([0, 1, 0]), Some("Y"), false),
            (json!([0.6, 0, 0.8]), None, false),
        ] {
            let mut h = Harness::new();
            let run = |h: &mut Harness, c: &str, p: Value| h.app.run(c, p).unwrap_or_else(|e| panic!("{c}: {e}"));
            run(&mut h, "component.create", json!({"name": "Part", "parent": "root", "grounded": true}));
            let doc = &h.app.session.doc;
            let part = doc.occurrence_of(doc.find_component("Part").unwrap()).unwrap().id;
            run(&mut h, "solid.sphere", json!({"radius": 10, "center": [0, 0, 0], "body_name": "Ball"}));
            let mut to = json!({"occurrence": part, "translate": [100, 0, 20], "move_grounded": true});
            if turned {
                to["axis"] = json!([1, 0, 0]);
                to["angle"] = json!("90 deg");
            }
            run(&mut h, "occurrence.move", to);
            run(&mut h, "sketch.create", json!({"plane": "XY", "name": "Lines"}));
            // (100 + 8, 0, 20 + 6) is on the ball as it is shown.
            run(&mut h, COMMAND, json!({"faces": [[108, 0, 26]], "body": "Ball", "pull": pull, "angle": 30}));
            h.settle();
            let points = |h: &Harness| {
                let st = h.app.session.model.state();
                st.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch.wires[0].pts.clone()
            };
            let (before, curve) = (links(&h), points(&h));
            assert!(edit(&mut h.app, &before[0].0));
            h.settle();
            let case = format!("turned {turned}, pull {pull}");
            let o = opts_mut(&mut h).clone();
            assert_eq!((o.flip, o.pull.is_none()), (flip, axis.is_some()), "{case}");
            let ins = &h.app.dialog.as_ref().unwrap().inputs;
            let [Sel::Face { body, point, .. }] = ins[PICKED_FACES].items.as_slice() else { panic!("{case}: no face") };
            assert!(body == "Ball" && point.dist(Vec3::new(108.0, 0.0, 26.0)) < 1e-9, "{case}: {body} {point:?}");
            match (ins[PULL].items.as_slice(), axis) {
                ([Sel::Axis { name, .. }], Some(axis)) => assert_eq!(name, axis, "{case}"),
                ([], None) => {}
                (items, _) => panic!("{case}: {items:?}"),
            }
            let along = sent(&h)["pull"].clone();
            for i in 0..3 {
                assert!((along[i].as_f64().unwrap() - pull[i].as_f64().unwrap()).abs() < 1e-12, "{case}: {along}");
            }
            ok(&mut h);
            assert_eq!(links(&h), before, "{case}");
            assert_eq!(points(&h), curve, "{case}");
        }
    }
}

/// The tool started again after an edit has the angle of that edit, not the direction stored on the
/// curve that was edited: with no pull picked it asks for one.
#[test]
fn a_new_start_has_no_direction_of_an_edited_curve() {
    let mut h = ball();
    h.app.preferences.remember_dialog_values = true;
    h.app.run(COMMAND, json!({"faces": [[10, 0, 0]], "body": "Ball", "pull": [0.6, 0, 0.8], "angle": 12})).unwrap();
    let link = links(&h)[0].0.clone();
    assert!(edit(&mut h.app, &link));
    h.settle();
    assert!(opts_mut(&mut h).pull.is_some());
    ok(&mut h);
    h.app.start(COMMAND);
    h.settle();
    let o = opts_mut(&mut h).clone();
    assert_eq!((o.angle.as_str(), o.pull, o.link), ("12 deg", None, None));
    let on_ball = face(&h, "Ball", Vec3::new(10.0, 0.0, 0.0));
    pick(&mut h, PICKED_FACES, vec![on_ball]);
    assert!(is_z(&sent(&h)["pull"], 1.0));
    pick(&mut h, PULL, Vec::new());
    assert_eq!(refusal(&h), tr!("ui.draft_curve_pick_pull").to_string());
}

/// A refusal keeps the dialog open with the reason and the sketch as it was: a flat top never has
/// the angle 0 to its own normal.
#[test]
fn a_refusal_shows_in_the_dialog() {
    let mut h = ball();
    h.app.start(COMMAND);
    h.settle();
    let top = face(&h, "Block", Vec3::new(70.0, 20.0, 10.0));
    pick(&mut h, PICKED_FACES, vec![top]);
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_some(), "the dialog stays");
    assert_eq!(links(&h), []);
    let said = format!("{:?} {:?}", h.app.preview.error, h.app.status);
    assert!(said.contains("doesn't reach this angle"), "{said}");
}

#[test]
fn the_status_line_names_the_faces_without_a_curve() {
    let named = |n: &[&str]| -> Vec<Value> { n.iter().map(|n| json!({"at": [0, 0, 0], "name": n})).collect() };
    let reply = json!({
        "wires": ["w1", "w2"],
        "everywhere": named(&["a", "b", "c", "d", "e"]),
        "nowhere": named(&["top"]),
        "unclear": [[1, 2, 3]],
    });
    use solidcraft_ui_text::format;
    let more = format("ui.draft_curve_more", &[("names", "a, b, c"), ("count", "2")]);
    let want = [
        format("ui.draft_curve_done", &[("count", "2")]),
        format("ui.draft_curve_everywhere", &[("faces", &more)]),
        format("ui.draft_curve_nowhere", &[("faces", "top")]),
        format("ui.draft_curve_unclear", &[("count", "1")]),
    ];
    assert_eq!(status(&reply), Some(want.join(". ")));
    assert_eq!(status(&json!({"link": "l"})), None);
}
