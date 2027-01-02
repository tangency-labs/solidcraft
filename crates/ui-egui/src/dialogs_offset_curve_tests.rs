//! The Offset Curve dialog (#22414): it opens from the SURFACE tab's command in a sketch, builds
//! the parameters `surface.offset_curve` takes, makes the same link the command makes, shows the
//! command's refusal and leaves the design as it was, and reopens on an offset curve with its
//! stored values, OK changing that link in place.

use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::sketch::{FaceOffsetMeasure, LinkSource};

use super::*;
use crate::dialogs::{Kind, apply_commands};
use crate::dialogs_surface::Surf;
use crate::scenario::{self, Harness};

/// A 40 × 30 plate `Plate` on XY, a sketch `Mark` with the line x = 20 across it, and an XZ
/// sketch `Offsets` being edited. Returns the Mark sketch's id and its line's id.
fn plate() -> (Harness, u64, String) {
    let mut h = Harness::new();
    let run = |h: &mut Harness, c: &str, p: Value| h.app.run(c, p).unwrap_or_else(|e| panic!("{c}: {e}"));
    run(&mut h, "sketch.create", json!({"plane": "XY", "name": "Rect"}));
    run(&mut h, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut h, "sketch.finish", json!({}));
    run(&mut h, "surface.patch", json!({"sketch": "Rect", "body_name": "Plate"}));
    run(&mut h, "sketch.create", json!({"plane": "XY", "name": "Mark"}));
    let mark = h.app.session.active_sketch.unwrap();
    let line = run(&mut h, "sketch.line", json!({"points": [[20, 0], [20, 30]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut h, "sketch.finish", json!({}));
    run(&mut h, "sketch.create", json!({"plane": "XZ", "name": "Offsets"}));
    h.settle();
    (h, mark, line)
}

/// Frames until the live preview (computed on a worker) has its result, then a few more to draw.
fn settle_preview(h: &mut Harness) {
    h.settle();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while h.app.preview.busy {
        assert!(std::time::Instant::now() < deadline, "the preview never finished");
        std::thread::sleep(std::time::Duration::from_millis(1));
        h.frame();
    }
    h.frames(4);
}

fn opts(h: &Harness) -> &OffsetCurveOpts {
    match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::Surface(Surf::OffsetCurve(o))) => o,
        other => panic!("not the Offset Curve dialog: {other:?}"),
    }
}

fn opts_mut(h: &mut Harness) -> &mut OffsetCurveOpts {
    match h.app.dialog.as_mut().map(|d| &mut d.kind) {
        Some(Kind::Surface(Surf::OffsetCurve(o))) => o,
        _ => panic!("not the Offset Curve dialog"),
    }
}

/// The face of the plate at `(x, y)` and its edge through `edge`, as clicks pick them.
fn picks(h: &Harness, (x, y): (f64, f64), from: Sel) -> Vec<Sel> {
    let face = crate::dialogs::face_sel_on(&h.app.session, Some("Plate"), Vec3::new(x, y, 0.0)).unwrap();
    vec![face, from]
}

fn edge(h: &Harness, p: Vec3) -> Sel {
    crate::dialogs::edge_sel_on(&h.app.session, Some("Plate"), p).unwrap()
}

fn set_picks(h: &mut Harness, sels: Vec<Sel>) {
    let d = h.app.dialog.as_mut().unwrap();
    for (input, sel) in d.inputs.iter_mut().zip(sels) {
        input.items = vec![sel];
    }
}

/// The links of the sketch being edited, as stored.
fn links(h: &Harness) -> Vec<(String, LinkSource, Vec<String>)> {
    let sid = h.app.session.active_sketch.unwrap();
    let sk = h.app.session.doc.sketch(sid).unwrap();
    sk.links.iter().map(|l| (l.id.clone(), l.source.clone(), sk.link_wires(&l.id).iter().map(|w| sk.wires[*w].id.clone()).collect())).collect()
}

/// The points of the sketch's 3D curve `wire`, in the world.
fn wire_points(h: &Harness, wire: &str) -> Vec<Vec3> {
    let sid = h.app.session.active_sketch.unwrap();
    let sk = h.app.session.doc.sketch(sid).unwrap();
    sk.wires[sk.wire_index(wire).unwrap()].pts.clone()
}

/// The world points of the 3D curves the live preview draws.
fn previewed(h: &Harness) -> Vec<Vec3> {
    h.app
        .preview
        .sketches
        .iter()
        .flat_map(|s| s.wires.iter().filter_map(|i| s.sketch.sketch.wires.get(*i)).flat_map(|w| w.pts.iter().copied()))
        .collect()
}

/// The dialog's rows and picks, its parameters, and OK: the same link `surface.offset_curve`
/// makes from the same parameters, and the deviation it reports on the status line.
#[test]
fn the_dialog_makes_the_link_the_command_makes() {
    let (mut h, _, _) = plate();
    h.app.start("surface.offset_curve");
    h.settle();
    assert_eq!(opts(&h).link, None);
    assert!(!opts(&h).flip && opts(&h).tolerance.is_empty() && opts(&h).measure == FaceOffsetMeasure::Surface);
    assert!(opts(&h).across, "a new curve continues across smooth edges");
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs.iter().map(|i| i.label).collect::<Vec<_>>(), ["Face", FROM]);
    // Nothing picked: no parameters, and the reason says what to pick.
    let e = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_err();
    assert_eq!(e, solidcraft_ui_text::tr("ui.offset_curve_pick_face"));
    let from = edge(&h, Vec3::new(20.0, 0.0, 0.0));
    let sels = picks(&h, (20.0, 15.0), from);
    set_picks(&mut h, sels);
    opts_mut(&mut h).distance = "7 mm".into();
    settle_preview(&mut h);
    for row in ["Face", FROM, "Distance", "Tolerance", MEASURE] {
        assert!(scenario::rect_of(&format!("dialog:row:{row}")).is_some(), "row {row}");
    }
    assert!(scenario::rect_of(&format!("dialog:{ACROSS}")).is_some(), "the switch is shown");
    let cmds = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(cmds.len(), 1);
    let (cmd, p) = &cmds[0];
    assert_eq!(cmd, "surface.offset_curve");
    assert_eq!(p["body"], json!("Plate"));
    assert_eq!((&p["distance"], &p["across_smooth_edges"], &p["measure"]), (&json!(7.0), &json!(true), &json!("surface")));
    assert_eq!(p["from"]["body"], json!("Plate"));
    assert!(p.get("flip").is_none() && p.get("tolerance").is_none() && p.get("link").is_none(), "{p}");
    // The live preview builds it, with no refusal, and draws the new linked 3D curve.
    assert_eq!(h.app.preview.error, None);
    assert!(h.app.preview.sketches.iter().any(|s| s.wires.len() == 1), "the preview shows the curve");
    // ...and the view draws it (it was computed but never painted), on the line y = 7 OK makes.
    h.step(&json!({"until": {"count": {"name": "sketch_preview_curves", "value": 1}}})).unwrap();
    let shown = previewed(&h);
    assert!(shown.len() >= 2 && shown.iter().all(|q| (q.y - 7.0).abs() < 1e-9 && q.z.abs() < 1e-9), "{shown:?}");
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
    assert!(matches!(&made[0].1, LinkSource::FaceOffset { distance, flip: false, tolerance: None, .. } if *distance == 7.0));
    // The bottom edge (y = 0), 7 in: the line y = 7 across the plate, 40 long.
    let pts = wire_points(&h, &made[0].2[0]);
    assert!(pts.iter().all(|q| (q.y - 7.0).abs() < 1e-9 && q.z.abs() < 1e-9), "{pts:?}");
    let xs = pts.iter().map(|q| q.x);
    assert!((xs.clone().fold(f64::INFINITY, f64::min)).abs() < 1e-9 && (xs.fold(f64::NEG_INFINITY, f64::max) - 40.0).abs() < 1e-9);
    // The status line gives the deviation the command reported (a straight offset: 0 to rounding).
    assert!(reply["deviation"].as_f64().unwrap() < 1e-9, "{reply}");
    let status = h.app.status.as_ref().map(|(s, ..)| s.clone()).unwrap_or_default();
    assert_eq!(status, status_of(&reply), "{status}");
    assert!(status.contains("0.000000"), "{status}");
}

fn status_of(reply: &Value) -> String {
    status(reply).unwrap()
}

/// A distance that runs off the face: the command's refusal is in the dialog, OK makes nothing,
/// and the design is as it was. A curve of the sketch being edited is refused before the command.
#[test]
fn a_refusal_shows_in_the_dialog_and_changes_nothing() {
    let (mut h, _, _) = plate();
    let before = h.app.session.doc.to_json();
    h.app.start("surface.offset_curve");
    h.settle();
    let from = edge(&h, Vec3::new(20.0, 0.0, 0.0));
    let sels = picks(&h, (20.0, 15.0), from);
    set_picks(&mut h, sels);
    // The plate is 30 across from that edge.
    opts_mut(&mut h).distance = "50 mm".into();
    settle_preview(&mut h);
    let why = h.app.preview.error.clone().unwrap_or_default();
    assert!(why.contains("runs off the face everywhere"), "{why}");
    assert_eq!(scenario::count_of("dialog:ok:enabled"), Some(0.0), "OK waits for a curve that builds");
    let d = h.app.dialog.clone().unwrap();
    let e = crate::dialogs::run_dialog(&mut h.app, &d).unwrap_err();
    assert!(e.contains("runs off the face everywhere"), "{e}");
    assert_eq!(h.app.session.doc.to_json(), before, "a refusal leaves the design as it was");
    assert!(links(&h).is_empty());
    // A curve of the sketch being edited cannot be what it is offset from.
    let own = h.app.run("sketch.line", json!({"points": [[0, 0], [10, 0]]})).unwrap()["curves"][0].as_str().unwrap().to_string();
    let sid = h.app.session.active_sketch.unwrap();
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[1].items = vec![Sel::ExternalSketchCurve { sketch: sid, id: own }];
    let e = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_err();
    assert_eq!(e, solidcraft_ui_text::tr("ui.offset_curve_other_sketch"));
}

/// Edit Offset Curve: the selected 3D curve's link reopens the dialog with its face, source,
/// distance, tolerance and Flip; OK changes that link (same link and 3D curve ids).
#[test]
fn edit_reopens_the_offset_curve_and_ok_changes_it_in_place() {
    let (mut h, mark, line) = plate();
    // The line x = 20, 5 mm, the face picked at x = 10, flipped: x = 25.
    let made = h
        .app
        .run(
            "surface.offset_curve",
            json!({"face": [10, 15, 0], "body": "Plate", "from": {"sketch": mark, "curve": line}, "distance": 5, "tolerance": 0.001, "flip": true}),
        )
        .unwrap();
    h.settle();
    let (link, wire) = (made["link"].as_str().unwrap().to_string(), made["wires"][0].as_str().unwrap().to_string());
    assert!(wire_points(&h, &wire).iter().all(|q| (q.x - 25.0).abs() < 1e-9));
    h.app.session.selection = vec![Sel::SketchCurve { id: wire.clone(), sketch: None }];
    assert_eq!(selected(&h.app).as_deref(), Some(link.as_str()));
    let target = crate::context_menu::Target::Viewport;
    let menu: Vec<String> = crate::context_menu::entries(&h.app, &target).into_iter().map(|i| i.id).collect();
    assert!(menu.iter().any(|id| id == "ui.editOffsetCurve"), "{menu:?}");
    assert!(edit(&mut h.app, &link));
    h.settle();
    let o = opts(&h).clone();
    let doc = &h.app.session.doc;
    let mm = |t: &str| crate::length_input::eval(doc, t, ValueKind::Length).unwrap();
    assert_eq!((mm(&o.distance), mm(&o.tolerance), o.flip, o.link.as_deref()), (5.0, 0.001, true, Some(link.as_str())));
    let d = h.app.dialog.as_ref().unwrap();
    assert!(matches!(&d.inputs[0].items[..], [Sel::Face { body, point, .. }] if body == "Plate" && point.dist(Vec3::new(10.0, 15.0, 0.0)) < 1e-9));
    assert_eq!(d.inputs[1].items, vec![Sel::ExternalSketchCurve { sketch: mark, id: line.clone() }]);
    // OK as it stands sends back what the link holds.
    let (_, p) = apply_commands(&h.app, d).unwrap().remove(0);
    assert_eq!(
        (p["distance"].clone(), p["tolerance"].clone(), p["flip"].clone(), p["link"].clone()),
        (json!(5.0), json!(0.001), json!(true), json!(link))
    );
    // 8 mm: x = 28, in the same link and 3D curve.
    opts_mut(&mut h).distance = "8 mm".into();
    settle_preview(&mut h);
    // The changed curve is previewed (its link now reads 8 mm).
    assert_eq!(h.app.preview.error, None);
    assert!(h.app.preview.sketches.iter().any(|s| s.wires.len() == 1), "the preview shows the changed curve");
    // The view draws it where 8 mm puts it, x = 28, not the stored x = 25.
    h.step(&json!({"until": {"count": {"name": "sketch_preview_curves", "value": 1}}})).unwrap();
    let shown = previewed(&h);
    assert!(shown.len() >= 2 && shown.iter().all(|q| (q.x - 28.0).abs() < 1e-9 && q.z.abs() < 1e-9), "{shown:?}");
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.status);
    let now = links(&h);
    assert_eq!(now.len(), 1, "an edit, not another offset curve");
    assert_eq!((now[0].0.as_str(), now[0].2.as_slice()), (link.as_str(), [wire.clone()].as_slice()));
    assert!(matches!(&now[0].1, LinkSource::FaceOffset { distance, flip: true, .. } if *distance == 8.0));
    let pts = wire_points(&h, &wire);
    assert!(pts.iter().all(|q| (q.x - 28.0).abs() < 1e-9 && q.z.abs() < 1e-9), "{pts:?}");
    let ys = pts.iter().map(|q| q.y);
    assert!((ys.clone().fold(f64::INFINITY, f64::min)).abs() < 1e-9 && (ys.fold(f64::NEG_INFINITY, f64::max) - 30.0).abs() < 1e-9);
}

/// The status line's words for a reply, its first warning after them, and none for a reply without a deviation.
#[test]
fn the_status_line_gives_the_deviation_and_a_cut() {
    assert_eq!(
        status(&json!({"deviation": 0.00125, "clipped": false})).unwrap(),
        solidcraft_ui_text::format("ui.offset_curve_done", &[("deviation", "0.001250")])
    );
    assert_eq!(
        status(&json!({"deviation": 0.0, "clipped": true})).unwrap(),
        solidcraft_ui_text::format("ui.offset_curve_done_clipped", &[("deviation", "0.000000")])
    );
    assert_eq!(status(&json!({"link": "j1"})), None);
    // the first of its warnings after them
    assert_eq!(
        status(&json!({"deviation": 0.0, "clipped": true, "warnings": ["the offset stays on one face.", "more"]})).unwrap(),
        format!("{} the offset stays on one face.", solidcraft_ui_text::format("ui.offset_curve_done_clipped", &[("deviation", "0.000000")]))
    );
}

/// Remember dialog values on: an Edit's OK keeps its values for the next Offset Curve, but not
/// its link. A new Offset Curve from the ribbon after an Edit adds a curve of its own, and the
/// edited curve stays where the Edit put it.
#[test]
fn a_new_offset_curve_after_an_edit_adds_a_curve_and_keeps_the_edited_one() {
    let (mut h, _, _) = plate();
    h.app.preferences.remember_dialog_values = true;
    // The bottom edge, 5 in (y = 5), then edited to 8 (y = 8) in the dialog.
    let made = h.app.run("surface.offset_curve", json!({"face": [20, 15, 0], "body": "Plate", "from": {"edge": [20, 0, 0]}, "distance": 5})).unwrap();
    h.settle();
    let (link, wire) = (made["link"].as_str().unwrap().to_string(), made["wires"][0].as_str().unwrap().to_string());
    assert!(edit(&mut h.app, &link));
    h.settle();
    opts_mut(&mut h).distance = "8 mm".into();
    settle_preview(&mut h);
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.status);
    let edited = links(&h);
    assert_eq!(edited.len(), 1);
    // A new Offset Curve: the Edit's distance comes back, its link does not.
    h.app.start("surface.offset_curve");
    h.settle();
    let mm = |h: &Harness, t: &str| crate::length_input::eval(&h.app.session.doc, t, ValueKind::Length).unwrap();
    let o = opts(&h).clone();
    assert_eq!((mm(&h, &o.distance), o.link), (8.0, None));
    // The left edge (x = 0), 8 in: the line x = 8 across the plate.
    let from = edge(&h, Vec3::new(0.0, 15.0, 0.0));
    let sels = picks(&h, (20.0, 15.0), from);
    set_picks(&mut h, sels);
    settle_preview(&mut h);
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.status);
    let now = links(&h);
    assert_eq!(now.len(), 2, "a new curve, not the edited one changed again: {now:?}");
    assert_eq!(now[0], edited[0], "the edited curve is as the Edit left it");
    assert!(wire_points(&h, &wire).iter().all(|q| (q.y - 8.0).abs() < 1e-9 && q.z.abs() < 1e-9));
    assert_eq!(now[1].2.len(), 1);
    let pts = wire_points(&h, &now[1].2[0]);
    assert!(pts.iter().all(|q| (q.x - 8.0).abs() < 1e-9 && q.z.abs() < 1e-9), "{pts:?}");
}

/// A distance typed as an expression of a parameter (#34047): an offset curve made with `L / 2`
/// (L = 12 mm) in a straight line from the line x = 20, toward x = 30, is the line x = 26. Edit
/// shows the expression and Straight line, OK sends both as they stand (the curve keeps following
/// L), and the link stays straight. With the sketch finished and L = 16 mm the curve is the line x = 28.
#[test]
fn edit_keeps_a_distance_expression_and_the_measure() {
    let (mut h, mark, line) = plate();
    h.app.run("parameters.add", json!({"name": "L", "expression": "12 mm"})).unwrap();
    let made = h
        .app
        .run(
            "surface.offset_curve",
            json!({"face": [30, 15, 0], "body": "Plate", "from": {"sketch": mark, "curve": line}, "distance": "L / 2", "measure": "straight"}),
        )
        .unwrap();
    h.settle();
    let (link, wire) = (made["link"].as_str().unwrap().to_string(), made["wires"][0].as_str().unwrap().to_string());
    assert!(wire_points(&h, &wire).iter().all(|q| (q.x - 26.0).abs() < 1e-9));
    let expr = match &links(&h)[0].1 {
        LinkSource::FaceOffset { distance_expr: Some(e), .. } => e.clone(),
        other => panic!("{other:?}"),
    };
    assert!(edit(&mut h.app, &link));
    h.settle();
    assert_eq!((&opts(&h).distance, opts(&h).measure), (&expr, FaceOffsetMeasure::Straight));
    let (_, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    assert_eq!(p["distance"], json!(expr));
    assert_eq!(p["measure"], json!("straight"));
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.status);
    assert!(matches!(
        &links(&h)[0].1,
        LinkSource::FaceOffset { distance_expr: Some(e), measure: FaceOffsetMeasure::Straight, .. } if *e == expr
    ));
    // the sketch finished, the model rebuilt with L = 16 mm
    let sid = h.app.session.active_sketch.unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("parameters.change", json!({"name": "L", "expression": "16 mm"})).unwrap();
    h.settle();
    let st = h.app.session.model.state();
    let sk = &st.sketch(sid).unwrap().sketch;
    let pts = &sk.wires[sk.wire_index(&wire).unwrap()].pts;
    assert!(!pts.is_empty() && pts.iter().all(|q| (q.x - 28.0).abs() < 1e-9), "{pts:?}");
}

/// A half cylinder of radius 10, 30 high (the arc (10, 0) to (-10, 0) through (0, 10)), and a 3D
/// sketch being edited.
fn half_cylinder() -> Harness {
    let mut h = Harness::new();
    let run = |h: &mut Harness, c: &str, p: Value| h.app.run(c, p).unwrap_or_else(|e| panic!("{c}: {e}"));
    run(&mut h, "sketch.create", json!({"plane": "XY", "name": "Arc"}));
    run(&mut h, "sketch.arc.three_point", json!({"start": [10, 0], "end": [-10, 0], "through": [0, 10]}));
    run(&mut h, "sketch.finish", json!({}));
    run(&mut h, "surface.extrude", json!({"sketch": "Arc", "curves": ["a1"], "distance": 30, "body_name": "Half"}));
    run(&mut h, "sketch.create3d", json!({"name": "Offsets"}));
    h.settle();
    h
}

/// Whether the one offset curve is the ruling of the half cylinder at `angle` (radians) from (10, 0).
fn assert_ruling(h: &Harness, angle: f64) {
    let made = links(h);
    assert_eq!((made.len(), made[0].2.len()), (1, 1), "{made:?}");
    let (x, y) = (10.0 * angle.det_cos(), 10.0 * angle.det_sin());
    let pts = wire_points(h, &made[0].2[0]);
    assert!(!pts.is_empty() && pts.iter().all(|q| (q.x - x).abs() < 1e-4 && (q.y - y).abs() < 1e-4), "{pts:?}, expected ({x}, {y})");
}

fn stored_measure(h: &Harness) -> FaceOffsetMeasure {
    match &links(h)[0].1 {
        LinkSource::FaceOffset { measure, .. } => *measure,
        other => panic!("{other:?}"),
    }
}

/// Chooses `option` in the Measure row, as clicks do.
fn choose_measure(h: &mut Harness, option: &str) {
    h.step(&json!({"click": {"handle": format!("dialog:{MEASURE}")}})).unwrap();
    h.step(&json!({"click": {"handle": format!("dialog:{MEASURE}:{option}")}})).unwrap();
    settle_preview(h);
}

fn press_ok(h: &mut Harness) {
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.status);
}

/// Measure, on the half cylinder, 10 from its straight edge at (10, 0). In a straight line the curve
/// is where the chord 2R sin(a / 2) is 10: a = 2 asin(1/2) = 60 degrees. Along the surface it is
/// where the arc R a is 10: a = 1 radian. Each choice is saved, shown when the curve is edited, and
/// changes no other row; back at Along the surface it stays there.
#[test]
fn measure_chooses_between_a_straight_line_and_along_the_surface() {
    let mut h = half_cylinder();
    h.app.start("surface.offset_curve");
    h.settle();
    let s = &h.app.session;
    let face = crate::dialogs::face_sel_on(s, Some("Half"), Vec3::new(0.0, 10.0, 15.0)).unwrap();
    let from = crate::dialogs::edge_sel_on(s, Some("Half"), Vec3::new(10.0, 0.0, 15.0)).unwrap();
    set_picks(&mut h, vec![face, from]);
    let o = opts_mut(&mut h);
    (o.distance, o.tolerance) = ("10 mm".into(), "0.00001 mm".into());
    settle_preview(&mut h);
    let before = opts(&h).clone();
    choose_measure(&mut h, "ui.offset_curve_measure_straight");
    assert_eq!(*opts(&h), OffsetCurveOpts { measure: FaceOffsetMeasure::Straight, ..before }, "its own value only");
    assert_eq!(h.app.preview.error, None);
    press_ok(&mut h);
    assert_eq!(stored_measure(&h), FaceOffsetMeasure::Straight);
    assert_ruling(&h, std::f64::consts::FRAC_PI_3);

    let link = links(&h)[0].0.clone();
    assert!(edit(&mut h.app, &link));
    settle_preview(&mut h);
    assert_eq!(opts(&h).measure, FaceOffsetMeasure::Straight);
    choose_measure(&mut h, "ui.offset_curve_measure_surface");
    press_ok(&mut h);
    assert_eq!(stored_measure(&h), FaceOffsetMeasure::Surface);
    assert_ruling(&h, 1.0);
    assert!(edit(&mut h.app, &link));
    settle_preview(&mut h);
    assert_eq!(opts(&h).measure, FaceOffsetMeasure::Surface, "it stays along the surface");
}

/// Offset curves a script made, with and without a measure, opened and closed with OK keep all they had.
#[test]
fn an_offset_curve_opened_and_closed_with_ok_keeps_its_measure() {
    // (all but the picked points, which are found again on the face and the edge)
    let held = |(link, source, wires): &(String, LinkSource, Vec<String>)| match source {
        LinkSource::FaceOffset { distance, tolerance, flip, side, distance_expr, measure, .. } => {
            (link.clone(), wires.clone(), *distance, *tolerance, *flip, *side, distance_expr.clone(), *measure)
        }
        other => panic!("{other:?}"),
    };
    for measure in [None, Some("surface"), Some("straight")] {
        let mut h = half_cylinder();
        let mut p = json!({"face": [0, 10, 15], "body": "Half", "from": {"edge": [10, 0, 15]}, "distance": 10});
        if let Some(m) = measure {
            p["measure"] = json!(m);
        }
        h.app.run("surface.offset_curve", p).unwrap();
        h.settle();
        let before = links(&h);
        assert!(edit(&mut h.app, &before[0].0));
        settle_preview(&mut h);
        press_ok(&mut h);
        let after = links(&h);
        assert_eq!(after.len(), 1, "{measure:?}");
        assert_eq!(held(&after[0]), held(&before[0]), "{measure:?}");
    }
}

/// A sheet `Bend` of a flat face, 20 long on y = 0, and a quarter cylinder of radius 10 that
/// continues it smoothly at x = 20, both 10 high, and a 3D sketch being edited.
fn smooth_sheet() -> Harness {
    let mut h = Harness::new();
    let run = |h: &mut Harness, c: &str, p: Value| h.app.run(c, p).unwrap_or_else(|e| panic!("{c}: {e}"));
    run(&mut h, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut h, "sketch.line", json!({"points": [[0, 0], [20, 0]]}));
    run(&mut h, "sketch.arc.center_point", json!({"center": [20, 10], "start": [20, 0], "end": [30, 10]}));
    run(&mut h, "sketch.finish", json!({}));
    run(&mut h, "surface.extrude", json!({"sketch": "Path", "curves": ["l1", "a1"], "distance": 10, "body_name": "Bend"}));
    run(&mut h, "sketch.create3d", json!({"name": "Offsets"}));
    h.settle();
    h
}

/// Whether the one offset curve is one 3D curve 5 above the sheet's bottom edge that ends at
/// (20, 0), where the flat face does, or else goes on round the cylinder to (30, 10).
fn assert_reach(h: &Harness, across: bool) {
    let made = links(h);
    assert_eq!((made.len(), made[0].2.len()), (1, 1), "{made:?}");
    assert!(matches!(made[0].1, LinkSource::FaceOffset { across_smooth_edges, .. } if across_smooth_edges == across), "{:?}", made[0].1);
    let pts = wire_points(h, &made[0].2[0]);
    assert!(!pts.is_empty() && pts.iter().all(|q| (q.z - 5.0).abs() < 2e-3), "{pts:?}");
    let far = pts.iter().map(|q| q.x).fold(f64::NEG_INFINITY, f64::max);
    let expected = if across { 30.0 } else { 20.0 };
    assert!((far - expected).abs() < 2e-3, "it reaches x = {far}, not {expected}");
}

/// Continue across smooth edges (#35317): on for a new curve, which then runs over both faces. Off,
/// the curve is cut where the picked face ends. The choice is saved, shown when the curve is edited,
/// changes no other value, and can be turned back on; the curve keeps its id.
#[test]
fn continuing_across_smooth_edges_can_be_turned_off_and_on_again() {
    let mut h = smooth_sheet();
    h.app.start("surface.offset_curve");
    h.settle();
    let s = &h.app.session;
    let face = crate::dialogs::face_sel_on(s, Some("Bend"), Vec3::new(10.0, 0.0, 2.0)).unwrap();
    let from = crate::dialogs::edge_sel_on(s, Some("Bend"), Vec3::new(10.0, 0.0, 0.0)).unwrap();
    set_picks(&mut h, vec![face, from]);
    let o = opts_mut(&mut h);
    (o.distance, o.tolerance) = ("5 mm".into(), "0.0001 mm".into());
    settle_preview(&mut h);
    assert!(opts(&h).across);
    press_ok(&mut h);
    assert_reach(&h, true);

    let (link, _, wires) = links(&h)[0].clone();
    for across in [false, true] {
        assert!(edit(&mut h.app, &link));
        settle_preview(&mut h);
        let shown = opts(&h).clone();
        assert_eq!(shown.across, !across, "the window shows what the curve has");
        h.step(&json!({"click": {"handle": format!("dialog:{ACROSS}")}})).unwrap();
        settle_preview(&mut h);
        assert_eq!(*opts(&h), OffsetCurveOpts { across, ..shown }, "its own value only");
        assert_eq!(h.app.preview.error, None);
        press_ok(&mut h);
        assert_reach(&h, across);
        assert_eq!(links(&h)[0].2, wires, "the curve keeps its id");
    }
}

/// Curves a script made, running on or cut at the face's edge (as every one saved by an older
/// version is), opened and closed with OK stay as they are, by either measure: up the sheet both
/// give the curve at 5.
#[test]
fn an_offset_curve_opened_and_closed_with_ok_keeps_its_reach() {
    let (along, straight) = (FaceOffsetMeasure::Surface, FaceOffsetMeasure::Straight);
    for (given, across, measure) in [(None, true, along), (Some(true), true, straight), (Some(false), false, along), (Some(false), false, straight)] {
        let mut h = smooth_sheet();
        let mut p = json!({"face": [10, 0, 2], "body": "Bend", "from": {"edge": [10, 0, 0]}, "distance": 5, "tolerance": 0.0001, "measure": measure});
        if let Some(on) = given {
            p["across_smooth_edges"] = json!(on);
        }
        h.app.run("surface.offset_curve", p).unwrap();
        h.settle();
        assert_reach(&h, across);
        let (link, _, wires) = links(&h)[0].clone();
        assert!(edit(&mut h.app, &link));
        settle_preview(&mut h);
        assert_eq!((opts(&h).across, opts(&h).measure), (across, measure), "{given:?}");
        press_ok(&mut h);
        assert_reach(&h, across);
        assert_eq!((&links(&h)[0].0, &links(&h)[0].2), (&link, &wires), "{given:?}");
        assert_eq!(stored_measure(&h), measure, "{given:?}");
    }
}
