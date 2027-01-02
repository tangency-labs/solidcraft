use crate::test_support::run_all;
use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::json;

use super::*;
use crate::Services;
use crate::dialogs::{Dialog, apply_commands, for_feature as edit_dialog};

fn app_with(cmds: &[(&str, Value)]) -> SolveApp {
    let mut s = solidcraft_engine_app::session();
    for (id, p) in cmds {
        s.execute(id, p).unwrap();
    }
    SolveApp::new(s, Services::default())
}

/// A 600 × 400 rectangle on XY as the frame sketch `Frame`, and, drawn after it on YZ, a ring of
/// two circles as the section sketch `Ring` (its circles' ids are not the frame's line ids).
fn frame_app() -> SolveApp {
    app_with(&frame_commands())
}

fn frame_commands() -> Vec<(&'static str, Value)> {
    vec![
        ("sketch.create", json!({"plane": "XY", "name": "Frame"})),
        ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [600, 400]})),
        ("sketch.finish", json!({})),
        ("sketch.create", json!({"plane": "YZ", "name": "Ring"})),
        ("sketch.circle.center", json!({"center": [0, 0], "radius": 20})),
        ("sketch.circle.center", json!({"center": [0, 0], "radius": 17})),
        ("sketch.finish", json!({})),
    ]
}

fn sketch_id(app: &SolveApp, name: &str) -> u64 {
    app.session.doc.find_feature(name).unwrap().id
}

fn frame_lines(app: &SolveApp) -> Vec<String> {
    app.session.doc.sketch(sketch_id(app, "Frame")).unwrap().curves.iter().map(|c| c.id.clone()).collect()
}

fn body_names(app: &SolveApp) -> Vec<String> {
    crate::open_meshing::session_world(&app.session).bodies.iter().map(|b| b.name.clone()).collect()
}

/// The dialog started with the given lines picked.
fn dialog_on(app: &mut SolveApp, lines: &[String]) -> Dialog {
    app.session.selection = lines.iter().map(|id| Sel::SketchCurve { id: id.clone(), sketch: None }).collect();
    app.start("frame.member");
    app.dialog.clone().unwrap()
}

fn member(d: &mut Dialog) -> &mut Member {
    match &mut d.kind {
        Kind::Frame(m) => m,
        k => panic!("{k:?}"),
    }
}

/// Picked lines and the default built-in profile make one member a line; Edit Feature refills
/// the dialog and runs `timeline.redefine`, and the members keep their names.
#[test]
fn members_from_picked_lines_and_a_built_in_profile() {
    let mut app = frame_app();
    let lines = frame_lines(&app);
    let mut d = dialog_on(&mut app, &lines[..2]);
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(c[0].0, "frame.member");
    let p = &c[0].1;
    assert_eq!(p["sketch"], json!(sketch_id(&app, "Frame")), "the frame sketch, not the newer section sketch: {p}");
    assert_eq!(p["lines"], json!(lines[..2]));
    assert_eq!(p["profile"], json!({"kind": "rect_tube", "width": "40 mm", "height": "40 mm", "wall": "3 mm"}));
    assert!(p.get("anchor").is_none() && p.get("angle").is_none() && p.get("mirror").is_none() && p.get("body_name").is_none(), "{p}");
    // Another built-in profile and its dimensions; an optional one left empty takes its default.
    let m = member(&mut d);
    m.kind = frame::profile_kinds().iter().position(|k| k.kind == "angle").unwrap();
    m.dims[m.kind][2] = "4 mm".into();
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(c[0].1["profile"], json!({"kind": "angle", "width": "50 mm", "height": "50 mm", "thickness": "4 mm"}));
    run_all(&mut app, c);
    assert_eq!(body_names(&app), ["Angle 50x50x4", "Angle 50x50x4 (2)"]);
    app.run("body.rename", json!({"body": "Angle 50x50x4 (2)", "name": "Rail"})).unwrap();
    let f = app.session.doc.features.last().unwrap().id;
    let mut e = edit_dialog(&app, f, None).unwrap();
    assert_eq!(e.inputs[0].items.len(), 2);
    let m = member(&mut e);
    assert_eq!((frame::profile_kinds()[m.kind].kind, m.dims[m.kind][2].as_str()), ("angle", "4 mm"));
    m.dims[m.kind][2] = "5 mm".into();
    let c = apply_commands(&app, &e).unwrap();
    assert_eq!(c[0].0, "timeline.redefine");
    run_all(&mut app, c);
    assert_eq!(body_names(&app), ["Angle 50x50x4", "Rail"], "the members keep their names through the edit");
}

/// A section picked in another sketch is the profile, the picks naming its regions; All Lines,
/// anchor, angle, mirror and name reach the command and come back when editing.
#[test]
fn a_picked_section_and_the_placement() {
    let mut app = frame_app();
    let lines = frame_lines(&app);
    let ring = sketch_id(&app, "Ring");
    let mut d = dialog_on(&mut app, &lines[..1]);
    // The ring between the circles: the region whose interior point lies between radii 17 and 20.
    let ss = crate::open_meshing::session_world(&app.session).sketch(ring).unwrap().clone();
    let index = ss.profiles.iter().position(|p| (p.region.interior_point().len() - 18.5).abs() < 1.5).unwrap();
    d.inputs[1].items = vec![Sel::Profile { sketch: ring, index }];
    let m = member(&mut d);
    m.all = true;
    m.anchor = ANCHORS.iter().position(|a| a.0 == "bottom").unwrap();
    m.angle = "15 deg".into();
    m.mirror = true;
    m.name = " Rail ".into();
    let c = apply_commands(&app, &d).unwrap();
    let p = &c[0].1;
    assert_eq!(p["sketch"], json!(sketch_id(&app, "Frame")));
    assert!(p.get("lines").is_none() && p.get("profile").is_none(), "{p}");
    assert_eq!((&p["profile_sketch"], &p["profiles"]), (&json!(ring), &json!([index])));
    assert_eq!((&p["anchor"], &p["angle"], &p["mirror"], &p["body_name"]), (&json!("bottom"), &json!("15 deg"), &json!(true), &json!("Rail")));
    run_all(&mut app, c);
    assert_eq!(body_names(&app), ["Rail", "Rail (2)", "Rail (3)", "Rail (4)"]);
    let f = app.session.doc.features.last().unwrap().id;
    let mut e = edit_dialog(&app, f, None).unwrap();
    assert_eq!(e.inputs[0].items.len(), 4, "every line of the sketch shows as picked");
    assert_eq!(e.inputs[1].items, [Sel::Profile { sketch: ring, index }]);
    let m = member(&mut e);
    assert!(m.all && m.mirror && m.name == "Rail" && m.angle == "15 deg" && ANCHORS[m.anchor].0 == "bottom", "{m:?}");
}

/// The Up Axis row: a part drawn with Y up picks Y, the command gets `up: "Y"`, and Edit Feature
/// shows the member's own axis and keeps it; Z, the default, is left out of the command.
#[test]
fn the_up_axis_row_sets_and_keeps_the_members_up_axis() {
    let mut app = frame_app();
    let lines = frame_lines(&app);
    let mut d = dialog_on(&mut app, &lines);
    assert_eq!(UP_AXES[member(&mut d).up].0, "Z");
    let c = apply_commands(&app, &d).unwrap();
    assert!(c[0].1.get("up").is_none(), "{}", c[0].1);
    member(&mut d).up = UP_AXES.iter().position(|a| a.0 == "Y").unwrap();
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(c[0].1["up"], json!("Y"), "{}", c[0].1);
    run_all(&mut app, c);
    let f = app.session.doc.features.last().unwrap().id;
    let mut e = edit_dialog(&app, f, None).unwrap();
    assert_eq!(UP_AXES[member(&mut e).up].0, "Y");
    member(&mut e).angle = "90 deg".into();
    let c = apply_commands(&app, &e).unwrap();
    assert_eq!(c[0].1["params"]["up"], json!("Y"), "{}", c[0].1);
    run_all(&mut app, c);
    let FeatureKind::FrameMember { up, angle, .. } = &app.session.doc.feature(f).unwrap().kind else { panic!() };
    assert_eq!((up, angle.as_deref()), (&frame::UpAxis::Y, Some("90 deg")));
    // Back to Z: the axis is dropped, not kept from the feature.
    let mut e = edit_dialog(&app, f, None).unwrap();
    member(&mut e).up = 0;
    let c = apply_commands(&app, &e).unwrap();
    assert!(c[0].1["params"].get("up").is_none(), "{}", c[0].1);
}

/// A member whose section is a whole profile sketch keeps it when edited: the dialog shows the
/// sketch rather than picking every region of it, which would fill the tube's hole.
#[test]
fn a_whole_sketch_section_stays_whole_through_an_edit() {
    let mut app = frame_app();
    app.run("frame.member", json!({"sketch": "Frame", "profile_sketch": "Ring"})).unwrap();
    let volume = |app: &mut SolveApp| app.session.execute("inspect.measure", &json!({})).unwrap()["bodies"][0]["volume_mm3"].as_f64().unwrap();
    let before = volume(&mut app);
    let f = app.session.doc.features.last().unwrap().id;
    let mut e = edit_dialog(&app, f, None).unwrap();
    assert!(e.inputs[1].items.is_empty());
    assert_eq!(member(&mut e).whole, Some(sketch_id(&app, "Ring")));
    member(&mut e).angle = "30 deg".into();
    let c = apply_commands(&app, &e).unwrap();
    assert!(c[0].1["params"].get("profiles").is_none(), "{}", c[0].1);
    run_all(&mut app, c);
    // To the accuracy SMLib measures at (1e-4 relative, the finest it takes: kernel
    // `measure::ACCURACY`); the ring's exact π (20² − 17²) 600 = 209230.07 mm³ came out
    // 209229.86 before the turn and 209230.43 after it. The filled circle would be 3.6 times it.
    let after = volume(&mut app);
    assert!((after - before).abs() < 1e-4 * before, "still the ring, not the filled circle: {after} mm³, {before} before");
    // Unticked, the section is a built-in profile again.
    let mut e = edit_dialog(&app, f, None).unwrap();
    member(&mut e).whole = None;
    assert_eq!(apply_commands(&app, &e).unwrap()[0].1["params"]["profile"]["kind"], "rect_tube");
}

/// A member placed by a profile point (`locate`, which the dialog has no field for) keeps it
/// through an edit, so it stays attached where it was.
#[test]
fn an_edit_keeps_a_located_point() {
    let mut app = frame_app();
    let profile = json!({"kind": "angle", "width": 60, "height": 40, "thickness": 5});
    app.run("frame.member", json!({"sketch": "Frame", "profile": profile, "locate": [10, 5]})).unwrap();
    let f = app.session.doc.features.last().unwrap().id;
    let mut e = edit_dialog(&app, f, None).unwrap();
    member(&mut e).angle = "90 deg".into();
    let c = apply_commands(&app, &e).unwrap();
    assert_eq!(c[0].1["params"]["locate"], json!([10.0, 5.0]), "{}", c[0].1);
    run_all(&mut app, c);
    let FeatureKind::FrameMember { locate, .. } = &app.session.doc.feature(f).unwrap().kind else { panic!() };
    assert_eq!(*locate, Some([10.0, 5.0]));
}

/// Each group keeps its own located point through an edit, while another group is shown and
/// after the edit runs.
#[test]
fn an_edit_keeps_each_groups_located_point() {
    let mut app = frame_app();
    let lines = frame_lines(&app);
    let profile = json!({"kind": "angle", "width": 60, "height": 40, "thickness": 5});
    let groups = json!([{"lines": [&lines[0]], "locate": [10, 5]}, {"lines": [&lines[1]], "angle": "90 deg"}]);
    app.run("frame.member", json!({"sketch": "Frame", "profile": profile, "groups": groups})).unwrap();
    let f = app.session.doc.features.last().unwrap().id;
    let mut e = edit_dialog(&app, f, None).unwrap();
    if let Kind::Frame(m) = &mut e.kind {
        m.show(1, &mut e.inputs);
        m.name = "Post".into();
        m.show(0, &mut e.inputs);
        assert_eq!(m.locate, Some([10.0, 5.0]));
    }
    let c = apply_commands(&app, &e).unwrap();
    let sent = &c[0].1["params"];
    assert!(sent.get("locate").is_none(), "{sent}");
    assert_eq!(sent["groups"][0]["locate"], json!([10.0, 5.0]), "{sent}");
    assert!(sent["groups"][1].get("locate").is_none(), "{sent}");
    run_all(&mut app, c);
    let groups = frame::member_groups(&app.session.doc.feature(f).unwrap().kind);
    assert_eq!(groups.iter().map(|g| g.locate).collect::<Vec<_>>(), [Some([10.0, 5.0]), None]);
    assert_eq!(groups[1].body_name.as_deref(), Some("Post"));
}

/// Edit Feature shows a located member's Offset A and B, worked out once from its `locate` and
/// its anchor; OK keeps the located point as it was.
#[test]
fn an_edit_shows_the_offsets_of_a_located_member() {
    let mut app = frame_app();
    let tube = json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3});
    app.run("frame.member", json!({"sketch": "Frame", "profile": tube, "anchor": "bottom", "locate": [0, -70]})).unwrap();
    let f = app.session.doc.features.last().unwrap().id;
    let mut e = edit_dialog(&app, f, None).unwrap();
    assert_eq!(member(&mut e).offset, ["0 mm".to_string(), "50 mm".to_string()], "the tube's bottom is 50 mm from its line");
    let c = apply_commands(&app, &e).unwrap();
    assert_eq!(c[0].1["params"]["locate"], json!([0.0, -70.0]), "{}", c[0].1);
}

/// A file can hold a `locate` beside a member's `offset` (0.70.0 saves one): the member is built from
/// its `locate`, and an edit of only its name leaves it there, alone and in groups.
#[test]
fn renaming_a_member_saved_with_a_locate_and_an_offset_leaves_it_in_place() {
    fn add_locate(v: &mut Value) {
        match v {
            Value::Object(o) => {
                o.values_mut().for_each(add_locate);
                if o.contains_key("offset") && o.contains_key("anchor") {
                    o.insert("locate".into(), json!([0, -30]));
                }
            }
            Value::Array(a) => a.iter_mut().for_each(add_locate),
            _ => {}
        }
    }
    let tube = json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3});
    for grouped in [false, true] {
        let mut app = frame_app();
        let lines = frame_lines(&app);
        let member_params = if grouped {
            let groups = json!([
                {"lines": [&lines[0]], "anchor": "bottom", "offset": [0, 50]},
                {"lines": [&lines[1]], "anchor": "bottom", "offset": [0, 50]}
            ]);
            json!({"sketch": "Frame", "profile": tube, "groups": groups})
        } else {
            json!({"sketch": "Frame", "profile": tube, "anchor": "bottom", "offset": [0, 50]})
        };
        app.run("frame.member", member_params).unwrap();
        let mut file: Value = serde_json::from_str(&app.session.doc.to_json()).unwrap();
        add_locate(&mut file);
        app.session = solidcraft_engine::Session::new(solidcraft_engine::doc::Document::from_json(&file.to_string()).unwrap());
        app.session.refresh();
        let boxes = |app: &mut SolveApp| {
            let r = app.session.execute("inspect.measure", &json!({})).unwrap();
            r["bodies"]
                .as_array()
                .unwrap()
                .iter()
                .map(|b| [b["bbox"]["min"][2].as_f64().unwrap(), b["bbox"]["max"][2].as_f64().unwrap()])
                .collect::<Vec<_>>()
        };
        let before = boxes(&mut app);
        assert!(before.iter().all(|z| (z[0] - 10.0).abs() < 1e-6 && (z[1] - 50.0).abs() < 1e-6), "built from its `locate`: {before:?}");
        let f = app.session.doc.features.last().unwrap().id;
        let mut e = edit_dialog(&app, f, None).unwrap();
        assert_eq!(member(&mut e).offset[1], "10 mm", "the dialog shows where it is");
        member(&mut e).name = "Rail".into();
        let c = apply_commands(&app, &e).unwrap();
        run_all(&mut app, c);
        assert_eq!(boxes(&mut app), before, "grouped: {grouped}");
    }
}

/// A member saved with `offset` opens with it in Offset A and B, in each group, and an edit of
/// another value keeps it as an offset. Typing an offset over a `locate` saves an offset.
#[test]
fn an_edit_keeps_a_saved_offset_and_a_typed_one_replaces_a_located_point() {
    let mut app = frame_app();
    let lines = frame_lines(&app);
    let tube = json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3});
    let groups = json!([
        {"lines": [&lines[0]], "anchor": "bottom", "offset": [0, 50.1234567891]},
        {"lines": [&lines[1]], "anchor": "top", "offset": [5, 0]}
    ]);
    app.run("frame.member", json!({"sketch": "Frame", "profile": tube, "groups": groups})).unwrap();
    let f = app.session.doc.features.last().unwrap().id;
    let mut e = edit_dialog(&app, f, None).unwrap();
    assert!(member(&mut e).offset[1].starts_with("50.12"), "{:?}", member(&mut e).offset);
    member(&mut e).name = "Rail".into();
    let c = apply_commands(&app, &e).unwrap();
    let sent = &c[0].1["params"]["groups"];
    assert_eq!((&sent[0]["offset"], &sent[1]["offset"]), (&json!([0.0, 50.1234567891]), &json!([5.0, 0.0])), "{sent}");
    assert!(sent[0].get("locate").is_none() && sent[1].get("locate").is_none(), "{sent}");
    run_all(&mut app, c);

    app.run("frame.member", json!({"sketch": "Frame", "profile": tube, "anchor": "bottom", "locate": [0, -70]})).unwrap();
    let f = app.session.doc.features.last().unwrap().id;
    let mut e = edit_dialog(&app, f, None).unwrap();
    member(&mut e).offset[1] = "30 mm".into();
    let c = apply_commands(&app, &e).unwrap();
    let sent = &c[0].1["params"];
    assert_eq!(sent["offset"], json!([0.0, 30.0]), "{sent}");
    assert!(sent.get("locate").is_none(), "{sent}");
    run_all(&mut app, c);
}

/// A parameter a profile dimension names, changed while the dialog is open, moves the anchors: the
/// offsets stay as they were and `locate` is worked out again from them, as OK would.
#[test]
fn a_parameter_change_while_open_works_locate_out_again() {
    let mut app = frame_app();
    app.run("parameters.add", json!({"name": "H", "expression": "40 mm"})).unwrap();
    let tube = json!({"kind": "rect_tube", "width": 40, "height": "H", "wall": 3});
    app.run("frame.member", json!({"sketch": "Frame", "profile": tube, "anchor": "bottom", "locate": [0, -70]})).unwrap();
    let f = app.session.doc.features.last().unwrap().id;
    let mut e = edit_dialog(&app, f, None).unwrap();
    assert_eq!(member(&mut e).offset, ["0 mm".to_string(), "50 mm".to_string()]);
    app.run("parameters.change", json!({"name": "H", "expression": "60 mm"})).unwrap();
    let (inputs, extra, mut m) = (e.inputs.clone(), e.extra.clone(), member(&mut e).clone());
    super::sync_offset(&app, &mut m, &inputs, &extra);
    // The bottom is 30 mm below the centre now; 50 mm from the line is 80 mm.
    assert_eq!(m.locate, Some([0.0, -80.0]));
    assert_eq!(m.offset, ["0 mm".to_string(), "50 mm".to_string()], "the offsets are kept");
}

/// A `locate` the engine takes can be farther from the anchor than any one coordinate may be: an
/// unchanged edit keeps it. A saved `offset` as far goes through an edit too; a larger one is refused.
#[test]
fn an_edit_keeps_a_located_point_far_from_its_anchor() {
    let mut app = frame_app();
    let tube = json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3});
    app.run("frame.member", json!({"sketch": "Frame", "profile": tube, "anchor": "bottom", "locate": [0, 10000]})).unwrap();
    let f = app.session.doc.features.last().unwrap().id;
    let mut e = edit_dialog(&app, f, None).unwrap();
    assert_eq!(member(&mut e).offset, ["0 mm".to_string(), "-10020 mm".to_string()]);
    let c = apply_commands(&app, &e).unwrap();
    assert_eq!(c[0].1["params"]["locate"], json!([0.0, 10000.0]), "{}", c[0].1);
    member(&mut e).offset[1] = "-20001 mm".into();
    assert!(apply_commands(&app, &e).is_err());

    app.run("frame.member", json!({"sketch": "Frame", "profile": tube, "anchor": "bottom", "offset": [15000, 0]})).unwrap();
    let f = app.session.doc.features.last().unwrap().id;
    let mut e = edit_dialog(&app, f, None).unwrap();
    member(&mut e).name = "Rail".into();
    let c = apply_commands(&app, &e).unwrap();
    assert_eq!(c[0].1["params"]["offset"], json!([15000.0, 0.0]), "{}", c[0].1);
}

/// Without lines there is nothing to place; lines and the section in one sketch are refused.
#[test]
fn missing_or_mixed_picks_are_refused() {
    let mut app = frame_app();
    let d = dialog_on(&mut app, &[]);
    assert!(apply_commands(&app, &d).unwrap_err().contains("lines"));
    let ring = sketch_id(&app, "Ring");
    let circles: Vec<String> = app.session.doc.sketch(ring).unwrap().curves.iter().map(|c| c.id.clone()).collect();
    let mut d = dialog_on(&mut app, &circles[..1]);
    d.inputs[1].items = vec![Sel::Profile { sketch: ring, index: 0 }];
    assert!(apply_commands(&app, &d).is_err());
}

/// Lines picked in the view keep their sketch: two 3D sketches both number their lines `w1`…, and
/// the members go on the lines that were clicked, not on the newer sketch's lines of those ids.
#[test]
fn picked_lines_stay_in_the_sketch_they_were_picked_in() {
    let mut app = app_with(&[
        ("sketch.create", json!({"plane": "XY", "name": "Uprights"})),
        ("sketch.options", json!({"sketch_3d": true})),
        ("sketch.line3d", json!({"points": [[0, 0, 0], [0, 0, 500]]})),
        ("sketch.line3d", json!({"points": [[300, 0, 0], [300, 0, 500]]})),
        ("sketch.finish", json!({})),
        ("sketch.create", json!({"plane": "XY", "name": "Rails"})),
        ("sketch.options", json!({"sketch_3d": true})),
        ("sketch.line3d", json!({"points": [[0, 0, 250], [300, 0, 250]]})),
        ("sketch.line3d", json!({"points": [[0, 0, 480], [300, 0, 480]]})),
        ("sketch.finish", json!({})),
    ]);
    let (uprights, rails) = (sketch_id(&app, "Uprights"), sketch_id(&app, "Rails"));
    let wires = |id: u64| -> Vec<String> { app.session.doc.sketch(id).unwrap().wires.iter().map(|w| w.id.clone()).collect() };
    let ids = wires(uprights);
    assert_eq!(ids, wires(rails), "the two sketches share their line ids");
    app.start("frame.member");
    let mut d = app.dialog.clone().unwrap();
    d.inputs[0].items = ids.iter().map(|id| Sel::ExternalSketchCurve { sketch: uprights, id: id.clone() }).collect();
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(c[0].1["sketch"], json!(uprights));
    run_all(&mut app, c.clone());
    // Two posts the height of the uprights, not two rails.
    let m = app.session.execute("inspect.measure", &json!({})).unwrap();
    for b in m["bodies"].as_array().unwrap() {
        let (lo, hi) = (b["bbox"]["min"][2].as_f64().unwrap(), b["bbox"]["max"][2].as_f64().unwrap());
        assert!(lo.abs() < 1e-6 && (hi - 500.0).abs() < 1e-6, "{b}");
    }
    // Lines picked in two sketches are refused.
    d.inputs[0].items.push(Sel::ExternalSketchCurve { sketch: rails, id: ids[0].clone() });
    assert!(apply_commands(&app, &d).unwrap_err().contains("one sketch"));
}

/// Lines clicked in two sketches on XY, one 300 mm above the other: the first sketch's line is
/// the path's line, the other sketch's goes in as its two end points, a pair, so neither click
/// is refused. A 3D sketch's line goes in the same way.
#[test]
fn a_line_clicked_in_another_sketch_goes_in_as_its_two_end_points() {
    let mut app = app_with(&[
        ("sketch.create", json!({"plane": "XY", "name": "Low"})),
        ("sketch.line", json!({"points": [[0, 0], [500, 0]]})),
        ("sketch.finish", json!({})),
        ("sketch.create", json!({"plane": "XY", "offset": 300, "name": "High"})),
        ("sketch.line", json!({"points": [[0, 0], [500, 0]]})),
        ("sketch.finish", json!({})),
        ("sketch.create", json!({"plane": "XY", "name": "Post"})),
        ("sketch.options", json!({"sketch_3d": true})),
        ("sketch.line3d", json!({"points": [[0, 0, 0], [0, 0, 300]]})),
        ("sketch.finish", json!({})),
    ]);
    let (low, high, post) = (sketch_id(&app, "Low"), sketch_id(&app, "High"), sketch_id(&app, "Post"));
    let line = |sketch: u64| {
        let sk = app.session.doc.sketch(sketch).unwrap();
        let id = sk.curves.first().map(|c| c.id.clone()).or_else(|| sk.wires.first().map(|w| w.id.clone())).unwrap();
        Sel::ExternalSketchCurve { sketch, id }
    };
    let (l_low, l_high, l_post) = (line(low), line(high), line(post));
    let mut d = dialog_on(&mut app, &[]);
    pick_all(&app, &mut d, &[l_low.clone(), l_high, l_post]);
    assert_eq!(d.error, None);
    let items = path(&d);
    assert_eq!(items.len(), 5, "{items:?}");
    assert_eq!(items[0], l_low);
    assert!(items[1..].iter().all(|x| matches!(x, Sel::SketchPoint { .. })), "{items:?}");
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(c[0].1["sketch"], json!(low));
    let pairs = c[0].1["pairs"].as_array().unwrap();
    assert_eq!(pairs.len(), 2);
    assert_eq!(pairs[0]["a"]["sketch"], json!(high));
    assert_eq!(pairs[1]["b"]["sketch"], json!(post));
    run_all(&mut app, c);
    assert_eq!(members(&app).len(), 3);
    // The high member lies 300 mm up, the post stands from 0 to 300.
    let m = app.session.execute("inspect.measure", &json!({})).unwrap();
    let zs: Vec<(f64, f64)> =
        m["bodies"].as_array().unwrap().iter().map(|b| (b["bbox"]["min"][2].as_f64().unwrap(), b["bbox"]["max"][2].as_f64().unwrap())).collect();
    assert!(zs.iter().any(|(lo, hi)| (lo + hi) / 2.0 > 290.0 && (hi - lo) < 100.0), "{zs:?}");
}

// ---------------------------------------------------------------------------------------------
// Members between pairs of points (#15705)

/// A 600 × 400 × 400 box `Box` extruded from the rectangle `Base` on XY: its corners are points to
/// pick, and `Base` keeps its lines.
fn box_app() -> SolveApp {
    app_with(&[
        ("sketch.create", json!({"plane": "XY", "name": "Base"})),
        ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [600, 400]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"distance": 400, "name": "Box", "body_name": "Box"})),
    ])
}

fn corner(x: f64, y: f64, z: f64) -> Sel {
    Sel::Vertex { body: "Box".into(), point: Vec3::new(x, y, z) }
}

/// A body vertex as the command takes it from a pick.
fn vertex(x: f64, y: f64, z: f64) -> Value {
    json!({"vertex": [x, y, z]})
}

/// The bodies Frame Member made (all but the box).
fn members(app: &SolveApp) -> Vec<String> {
    body_names(app).into_iter().filter(|n| n != "Box").collect()
}

/// Each pick goes through the path's picking as a click in the view does.
fn pick_all(app: &SolveApp, d: &mut Dialog, picks: &[Sel]) {
    for p in picks {
        pick(app, d, p.clone());
    }
}

fn path(d: &Dialog) -> &[Sel] {
    &d.inputs[0].items
}

#[test]
fn four_points_make_two_separate_members() {
    let mut app = box_app();
    let mut d = dialog_on(&mut app, &[]);
    assert_eq!(d.inputs[0].label, "Path");
    pick_all(&app, &mut d, &[corner(0., 0., 0.), corner(0., 0., 400.), corner(600., 0., 0.), corner(600., 0., 400.)]);
    assert_eq!(path(&d).len(), 4);
    assert_eq!(d.error, None);
    let c = apply_commands(&app, &d).unwrap();
    let p = &c[0].1;
    assert!(p.get("sketch").is_none() && p.get("lines").is_none(), "{p}");
    assert_eq!(p["pairs"], json!([{"a": vertex(0., 0., 0.), "b": vertex(0., 0., 400.)}, {"a": vertex(600., 0., 0.), "b": vertex(600., 0., 400.)}]));
    run_all(&mut app, c);
    assert_eq!(members(&app).len(), 2);
}

/// p0, p1, p1, p2: the corner picked twice is where two members meet.
#[test]
fn a_shared_point_picked_twice_joins_two_members() {
    let mut app = box_app();
    let mut d = dialog_on(&mut app, &[]);
    pick_all(&app, &mut d, &[corner(0., 0., 0.), corner(0., 0., 400.), corner(0., 0., 400.), corner(600., 0., 400.)]);
    assert_eq!(path(&d).len(), 4, "a point picked again goes in again");
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(
        c[0].1["pairs"],
        json!([{"a": vertex(0., 0., 0.), "b": vertex(0., 0., 400.)}, {"a": vertex(0., 0., 400.), "b": vertex(600., 0., 400.)}])
    );
    run_all(&mut app, c);
    assert_eq!(members(&app).len(), 2);
}

#[test]
fn a_lone_last_point_waits_with_pick_the_second_point() {
    let mut app = box_app();
    let mut d = dialog_on(&mut app, &[]);
    pick(&app, &mut d, corner(0., 0., 0.));
    assert_eq!(d.error.as_deref(), Some("Pick the second point"));
    pick_all(&app, &mut d, &[corner(0., 0., 400.), corner(600., 0., 0.)]);
    assert_eq!(d.error.as_deref(), Some("Pick the second point"));
    // OK makes the members already paired; the lone point waits.
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(c[0].1["pairs"], json!([{"a": vertex(0., 0., 0.), "b": vertex(0., 0., 400.)}]));
    pick(&app, &mut d, corner(600., 0., 400.));
    assert_eq!(d.error, None, "paired: nothing waits");
    let c = apply_commands(&app, &d).unwrap();
    run_all(&mut app, c);
    assert_eq!(members(&app).len(), 2);
}

#[test]
fn a_line_clicked_while_a_point_waits_unpicks_the_point() {
    let mut app = box_app();
    let base = sketch_id(&app, "Base");
    let line = Sel::ExternalSketchCurve { sketch: base, id: app.session.doc.sketch(base).unwrap().curves[0].id.clone() };
    let mut d = dialog_on(&mut app, &[]);
    pick(&app, &mut d, corner(0., 0., 0.));
    pick(&app, &mut d, line.clone());
    assert_eq!((path(&d), d.error.as_deref()), (&[line.clone()][..], None), "the line takes the waiting point's place");
    // After a whole pair the pair stays.
    pick_all(&app, &mut d, &[corner(0., 0., 0.), corner(0., 0., 400.), corner(600., 0., 400.)]);
    let other = Sel::ExternalSketchCurve { sketch: base, id: app.session.doc.sketch(base).unwrap().curves[1].id.clone() };
    pick(&app, &mut d, other.clone());
    assert_eq!(path(&d), [line.clone(), corner(0., 0., 0.), corner(0., 0., 400.), other]);
    // The command itself still refuses a point followed by a line.
    d.inputs[0].items = vec![corner(0., 0., 0.), line.clone()];
    assert_eq!(apply_commands(&app, &d).unwrap_err(), "A point needs another point after it");
    d.inputs[0].items = vec![line.clone(), corner(0., 0., 0.), corner(0., 0., 400.)];
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!((&c[0].1["sketch"], c[0].1["pairs"].as_array().map(Vec::len)), (&json!(base), Some(1)));
}

#[test]
fn clicking_the_waiting_point_again_unpicks_it() {
    let mut app = box_app();
    let mut d = dialog_on(&mut app, &[]);
    pick(&app, &mut d, corner(0., 0., 0.));
    assert_eq!(d.error.as_deref(), Some("Pick the second point"));
    pick(&app, &mut d, corner(0., 0., 0.));
    assert_eq!((path(&d), d.error.as_deref()), (&[][..], None), "the point is unpicked and nothing waits");
    // After a whole pair, its last point clicked again starts the next member from it.
    pick_all(&app, &mut d, &[corner(0., 0., 0.), corner(0., 0., 400.), corner(0., 0., 400.)]);
    assert_eq!(path(&d).len(), 3);
    assert_eq!(d.error.as_deref(), Some("Pick the second point"));
    // And that waiting point, clicked again, goes; its pair stays.
    pick(&app, &mut d, corner(0., 0., 400.));
    assert_eq!(path(&d), [corner(0., 0., 0.), corner(0., 0., 400.)]);
}

#[test]
fn a_point_can_be_picked_again_and_ctrl_click_takes_out_its_last_occurrence() {
    let mut app = box_app();
    let mut d = dialog_on(&mut app, &[]);
    let (p0, p1, p2) = (corner(0., 0., 0.), corner(0., 0., 400.), corner(600., 0., 400.));
    pick_all(&app, &mut d, &[p0.clone(), p1.clone(), p1.clone(), p2.clone()]);
    app.dialog = Some(d);
    assert!(take_out(&mut app, &p1));
    let d = app.dialog.clone().unwrap();
    assert_eq!(path(&d), [p0.clone(), p1.clone(), p2.clone()], "the later p1 goes");
    assert_eq!(d.error.as_deref(), Some("Pick the second point"), "p2 now waits");
    assert_eq!(apply_commands(&app, &d).unwrap()[0].1["pairs"], json!([{"a": vertex(0., 0., 0.), "b": vertex(0., 0., 400.)}]));
    // A point not in the path, or a line, is no Ctrl+click take-out: it goes to the input as usual.
    assert!(!take_out(&mut app, &corner(600., 400., 0.)));
    let line = Sel::ExternalSketchCurve { sketch: sketch_id(&app, "Base"), id: "l1".into() };
    assert!(!take_out(&mut app, &line));
}

#[test]
fn vertex_construction_point_sketch_point_and_midpoint_picks_all_make_pairs() {
    use solidcraft_engine::snap::{SnapKind, SnapPoint};
    let mut app = box_app();
    app.run("construct.point.vertex", json!({"point": {"point": [600, 400, 600]}, "name": "Apex"})).unwrap();
    for (id, p) in [
        ("sketch.create", json!({"plane": "XY", "name": "Marks"})),
        ("sketch.point", json!({"point": [0, -100], "id": "m1"})),
        ("sketch.finish", json!({})),
    ] {
        app.run(id, p).unwrap();
    }
    let marks = sketch_id(&app, "Marks");
    // The middle of the box's top front edge, woken by hovering the edge.
    let middle = Vec3::new(300.0, 0.0, 400.0);
    let edge = Sel::Edge { body: "Box".into(), index: 0, point: Vec3::new(100.0, 0.0, 400.0) };
    app.viewport.snapped = vec![(edge, SnapPoint { at: middle, kind: SnapKind::Middle, body: "Box".into() })];
    let mut d = dialog_on(&mut app, &[]);
    pick_all(
        &app,
        &mut d,
        &[
            corner(0., 0., 0.),
            Sel::ConstructionPoint { name: "Apex".into(), feature: None },
            Sel::SketchPoint { id: format!("{marks}:m1") },
            Sel::Vertex { body: "Box".into(), point: middle },
        ],
    );
    assert_eq!((path(&d).len(), d.error.as_deref()), (4, None));
    assert!(member(&mut d).refs.iter().all(Option::is_some), "each point's reference is fixed as it is picked");
    // The woken middle is forgotten (256 woken points later, in a long session): it stays the
    // middle, not the vertex nearest it.
    app.viewport.snapped.clear();
    let c = apply_commands(&app, &d).unwrap();
    let pairs = &c[0].1["pairs"];
    assert_eq!(pairs[0], json!({"a": vertex(0., 0., 0.), "b": {"construct_point": "Apex"}}));
    assert_eq!(pairs[1]["a"], json!({"sketch": marks, "point": "m1"}));
    assert_eq!((&pairs[1]["b"]["type"], &pairs[1]["b"]["kind"]), (&json!("snap"), &json!("middle")), "{pairs}");
    run_all(&mut app, c);
    assert_eq!(members(&app).len(), 2);
}

/// Edit Feature refills the path with the lines, then each pair's points in order, keeping the
/// references they were saved as: OK unchanged gives the pairs back exactly, ids and all.
#[test]
fn edit_feature_refills_lines_and_pair_points_in_order_and_keeps_their_refs() {
    let mut app = box_app();
    let base = sketch_id(&app, "Base");
    let l0 = app.session.doc.sketch(base).unwrap().curves[0].id.clone();
    let upright = json!({"a": vertex(600., 0., 0.), "b": vertex(600., 0., 400.)});
    let rail = json!({"a": vertex(0., 0., 400.), "b": vertex(600., 0., 400.)});
    app.run(
        "frame.member",
        json!({"sketch": "Base", "lines": [l0], "profile": {"kind": "rect_tube", "width": 40, "height": 40, "wall": 3}, "pairs": [upright, rail]}),
    )
    .unwrap();
    let f = app.session.doc.features.last().unwrap().id;
    let stored = |app: &SolveApp| match &app.session.doc.feature(f).unwrap().kind {
        FeatureKind::FrameMember { pairs, next_pair, .. } => (serde_json::to_value(pairs).unwrap(), *next_pair),
        _ => panic!(),
    };
    let (before, next) = stored(&app);
    let mut e = edit_dialog(&app, f, None).unwrap();
    assert_eq!(
        path(&e),
        [
            Sel::ExternalSketchCurve { sketch: base, id: l0.clone() },
            corner(600., 0., 0.),
            corner(600., 0., 400.),
            corner(0., 0., 400.),
            corner(600., 0., 400.),
        ]
    );
    let refs: Vec<Option<Value>> =
        std::iter::once(None).chain(before.as_array().unwrap().iter().flat_map(|p| [Some(p["a"].clone()), Some(p["b"].clone())])).collect();
    assert_eq!(member(&mut e).refs, refs);
    let c = apply_commands(&app, &e).unwrap();
    assert_eq!(c[0].0, "timeline.redefine");
    assert_eq!(c[0].1["params"]["pairs"], before, "each pair goes back with its id and its references verbatim");
    run_all(&mut app, c);
    assert_eq!(stored(&app), (before, next));
}

/// A pair's own turn (from a script: its row shows no box) goes back with the pair through Edit Feature, and the
/// member stays turned.
#[test]
fn a_pairs_own_turn_survives_edit_feature() {
    let mut app = box_app();
    let base = sketch_id(&app, "Base");
    let l0 = app.session.doc.sketch(base).unwrap().curves[0].id.clone();
    let rail = json!({"a": vertex(0., 0., 400.), "b": vertex(600., 0., 400.)});
    let tube = json!({"kind": "rect_tube", "width": 40, "height": 20, "wall": 3});
    app.run("frame.member", json!({"sketch": "Base", "lines": [l0.clone()], "profile": tube, "pairs": [rail], "turns": {"pair1": 90}})).unwrap();
    let f = app.session.doc.features.last().unwrap().id;
    let turns = |app: &SolveApp| match &app.session.doc.feature(f).unwrap().kind {
        FeatureKind::FrameMember { turns, .. } => turns.clone(),
        _ => panic!(),
    };
    assert_eq!(turns(&app), [("pair1".to_string(), 90.0)].into());
    let e = edit_dialog(&app, f, None).unwrap();
    // The pair's rows show no turn; the line's row does.
    let picks = &e.inputs[0].items;
    assert_eq!(row_turn(&app.session, &e.kind, 0, &picks[0]), Some(0.0));
    assert_eq!(row_turn(&app.session, &e.kind, 0, &picks[1]), None);
    let c = apply_commands(&app, &e).unwrap();
    assert_eq!(c[0].1["params"]["turns"], json!({"pair1": 90.0}), "{}", c[0].1);
    run_all(&mut app, c);
    assert_eq!(turns(&app), [("pair1".to_string(), 90.0)].into());
}

/// A continuous member's own turn (`$path`, from a script: its rows show no box) goes back through Edit Feature.
#[test]
fn a_continuous_members_own_turn_survives_edit_feature() {
    let mut app = app_with(&[
        ("sketch.create", json!({"plane": "XY", "name": "Run"})),
        ("sketch.line", json!({"points": [[0, 0], [600, 0]], "ids": ["run"]})),
        ("sketch.finish", json!({})),
    ]);
    let tube = json!({"kind": "rect_tube", "width": 40, "height": 20, "wall": 3});
    app.run("frame.member", json!({"sketch": "Run", "lines": ["run"], "continuous": true, "profile": tube, "turns": {"$path": 90}})).unwrap();
    let f = app.session.doc.features.last().unwrap().id;
    let turns = |app: &SolveApp| match &app.session.doc.feature(f).unwrap().kind {
        FeatureKind::FrameMember { turns, .. } => turns.clone(),
        _ => panic!(),
    };
    assert_eq!(turns(&app), [("$path".to_string(), 90.0)].into());
    let e = edit_dialog(&app, f, None).unwrap();
    let c = apply_commands(&app, &e).unwrap();
    assert_eq!(c[0].1["params"]["turns"], json!({"$path": 90.0}), "{}", c[0].1);
    run_all(&mut app, c);
    assert_eq!(turns(&app), [("$path".to_string(), 90.0)].into());
}

/// An arc's row of the Path list has no turn: `frame.member` turns only straight members.
#[test]
fn an_arcs_path_row_has_no_turn() {
    let mut app = app_with(&[
        ("sketch.create", json!({"plane": "XY", "name": "Bend"})),
        ("sketch.line", json!({"points": [[0, -200], [0, 0]], "ids": ["straight"]})),
        ("sketch.arc.three_point", json!({"start": [0, 0], "through": [29.29, 70.71], "end": [100, 100]})),
        ("sketch.finish", json!({})),
    ]);
    let bend = sketch_id(&app, "Bend");
    let arc = app.session.doc.sketch(bend).unwrap().curves.iter().find(|c| c.id != "straight").unwrap().id.clone();
    let d = dialog_on(&mut app, &["straight".to_string(), arc.clone()]);
    let row = |id: &str| row_turn(&app.session, &d.kind, 0, &Sel::ExternalSketchCurve { sketch: bend, id: id.into() });
    assert_eq!(row("straight"), Some(0.0));
    assert_eq!(row(&arc), None);
    assert_eq!(row_turn(&app.session, &d.kind, 0, &Sel::SketchCurve { id: arc.clone(), sketch: None }), None);
    // Nor a continuous member's rows.
    let mut d = d;
    member(&mut d).continuous = true;
    assert_eq!(row_turn(&app.session, &d.kind, 0, &Sel::ExternalSketchCurve { sketch: bend, id: "straight".into() }), None);
}

/// Editing an end cap shows a face for each saved end. When one cannot be found, the faces start
/// empty and OK names the missing end instead of dropping it unasked; what is picked again is taken,
/// even fewer ends.
#[test]
fn an_end_cap_edit_refuses_to_drop_an_end_it_cannot_find() {
    let tube = json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3, "outer_radius": 0});
    let mut app = app_with(&[
        ("sketch.create", json!({"plane": "XY", "name": "Post path"})),
        ("sketch.options", json!({"sketch_3d": true})),
        ("sketch.line3d", json!({"points": [[0, 0, 0], [0, 0, 300]]})),
        ("sketch.finish", json!({})),
        ("frame.member", json!({"sketch": "Post path", "body_name": "Post", "profile": tube})),
    ]);
    let end = |app: &SolveApp, z: f64| {
        let st = app.session.model.state();
        let b = st.body("Post").unwrap();
        let i = (0..b.body.face_count())
            .find(|i| b.body.planar_face(*i).is_some_and(|pl| pl.normal().z.abs() > 0.999 && (pl.origin.z - z).abs() < 1e-6))
            .unwrap();
        Sel::Face { body: "Post".into(), index: i, point: cad_values::Vec3::new(18.5, 0.0, z) }
    };
    let (top, bottom) = (end(&app, 300.0), end(&app, 0.0));
    let faces: Vec<Value> = [&top, &bottom]
        .iter()
        .map(|s| match s {
            Sel::Face { body, index, point } => json!({"body": body, "index": index, "face": point}),
            _ => Value::Null,
        })
        .collect();
    app.session.execute("frame.end_cap", &json!({"faces": faces, "thickness": 6})).unwrap();
    let kind = app.session.doc.find_feature("EndCap1").unwrap().kind.clone();
    let (crate::dialogs::Kind::EndCap(c), inputs, extra) = crate::dialogs_end_cap::for_feature(&app, &kind).unwrap() else { panic!() };
    assert!(c.unresolved.is_empty() && inputs[0].items.len() == 2, "{c:?}");
    assert!(crate::dialogs_end_cap::commands(&app, &c, &inputs, &extra).is_ok());
    // The second end could not be found: nothing is picked, and OK says which end is missing.
    let c = crate::dialogs_end_cap::EndCap { unresolved: vec![2], ..c };
    let mut inputs = inputs;
    inputs[0].items.clear();
    let e = crate::dialogs_end_cap::commands(&app, &c, &inputs, &extra).unwrap_err();
    assert!(e.contains('2'), "{e}");
    // Picked again, the remaining end alone is a deliberate choice, as are both.
    inputs[0].items = vec![top.clone()];
    assert!(crate::dialogs_end_cap::commands(&app, &c, &inputs, &extra).is_ok());
    inputs[0].items = vec![top, bottom];
    assert!(crate::dialogs_end_cap::commands(&app, &c, &inputs, &extra).is_ok());
}

/// A 300 mm post up Z, a 40 × 40 square tube named `Post`, and a `Ref` sketch line on XY at 30°.
fn post_commands() -> Vec<(&'static str, Value)> {
    let tube = json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3, "outer_radius": 0});
    vec![
        ("sketch.create", json!({"plane": "XY", "name": "Post path"})),
        ("sketch.options", json!({"sketch_3d": true})),
        ("sketch.line3d", json!({"points": [[0, 0, 0], [0, 0, 300]]})),
        ("sketch.finish", json!({})),
        ("frame.member", json!({"sketch": "Post path", "body_name": "Post", "profile": tube})),
        ("sketch.create", json!({"plane": "XY", "name": "Ref"})),
        ("sketch.line", json!({"points": [[100, 0], [100.0 + 100.0 * 3f64.sqrt() / 2.0, 50]], "ids": ["ref"]})),
        ("sketch.finish", json!({})),
    ]
}

fn post_app() -> SolveApp {
    app_with(&post_commands())
}

fn post_harness() -> crate::scenario::Harness {
    let mut h = crate::scenario::Harness::new();
    for (id, p) in post_commands() {
        h.app.run(id, p).unwrap();
    }
    h
}

/// The post's outer side facing +X, as the view picks it, and as the command takes it.
fn post_side(app: &SolveApp) -> (Sel, Value) {
    let st = app.session.model.state();
    let b = st.body("Post").unwrap();
    // Its outer side towards +x, wherever the post stands.
    let (i, x) = (0..b.body.face_count())
        .filter_map(|i| b.body.planar_face(i).filter(|pl| pl.normal().x > 0.999).map(|pl| (i, pl.origin.x)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap();
    let point = cad_values::Vec3::new(x, 0.0, 150.0);
    (Sel::Face { body: "Post".into(), index: i, point }, json!({"face": point, "body": "Post", "index": i}))
}

fn rotate(d: &mut Dialog) -> &mut crate::dialogs_rotate_member::RotateMember {
    match &mut d.kind {
        Kind::RotateMember(r) => r,
        k => panic!("{k:?}"),
    }
}

/// The dialog's picks: as each frame's rows see them.
fn sync(app: &SolveApp, d: &mut Dialog) {
    let mut inputs = d.inputs.clone();
    crate::dialogs_rotate_member::sync(app, rotate(d), &mut inputs);
    d.inputs = inputs;
}

/// Each line's row of the open Path list has the member's own turn: its ↻ button turns the member another 90°, its
/// box takes a typed turn, and the command takes them as `turns`, by line (none for an unturned line). Edit Feature
/// brings them back.
#[test]
fn a_path_rows_turn_button_and_box_set_the_members_own_turn() {
    let mut h = crate::scenario::Harness::new();
    for (id, p) in frame_commands() {
        h.app.run(id, p).unwrap();
    }
    let lines = frame_lines(&h.app);
    h.app.session.selection = lines[..2].iter().map(|id| Sel::SketchCurve { id: id.clone(), sketch: None }).collect();
    h.step(&json!({"call": "ui.start", "params": {"command": "frame.member"}})).unwrap();
    h.frames(3);
    h.app.dialog.as_mut().unwrap().preview_enabled = false;
    let click = |h: &mut crate::scenario::Harness, handle: &str| {
        h.step(&json!({"click": {"handle": handle}})).unwrap_or_else(|e| panic!("{handle}: {e}"));
        h.frames(2);
    };
    let turns = |h: &crate::scenario::Harness| apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1.get("turns").cloned();
    if crate::scenario::handle_at("dialog:list:Path:1:turn").is_none() {
        click(&mut h, "dialog:list_toggle:Path");
    }
    assert_eq!(turns(&h), None, "no turn: none sent");
    click(&mut h, "dialog:list:Path:1:turn");
    assert_eq!(turns(&h), Some(json!({(lines[1].clone()): 90.0})));
    click(&mut h, "dialog:list:Path:1:turn");
    assert_eq!(turns(&h), Some(json!({(lines[1].clone()): 180.0})), "another 90°");
    click(&mut h, "dialog:list:Path:0:turn_box");
    h.step(&json!({"key": "A", "cmd": true})).unwrap();
    h.step(&json!({"text": "405"})).unwrap();
    // Tab leaves the box, which takes what was typed (Enter would be the dialog's OK), within one turn: 405 is 45.
    h.step(&json!({"key": "Tab"})).unwrap();
    h.frames(2);
    assert_eq!(turns(&h), Some(json!({(lines[0].clone()): 45.0, (lines[1].clone()): 180.0})));
    // Two more quarter turns of the second line make a whole turn: none.
    for _ in 0..2 {
        click(&mut h, "dialog:list:Path:1:turn");
    }
    assert_eq!(turns(&h), Some(json!({(lines[0].clone()): 45.0})));
    click(&mut h, "dialog:list:Path:1:turn");
    let c = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    run_all(&mut h.app, c);
    let f = h.app.session.doc.features.last().unwrap().id;
    let mut e = edit_dialog(&h.app, f, None).unwrap();
    assert_eq!(member(&mut e).turns, [(lines[0].clone(), 45.0), (lines[1].clone(), 90.0)].into());
    assert_eq!(apply_commands(&h.app, &e).unwrap()[0].1["params"]["turns"], json!({(lines[0].clone()): 45.0, (lines[1].clone()): 90.0}));
}

/// The dial of an angle-section post: on the post's profile's box centre (off its line: the line
/// is on a corner), at mid-length, along the line.
#[test]
fn rotate_member_dial_sits_on_the_turn_pivot() {
    let angle = json!({"kind": "angle", "width": 60, "height": 40, "thickness": 5});
    let app = app_with(&[
        ("sketch.create", json!({"plane": "XY", "name": "Post path"})),
        ("sketch.options", json!({"sketch_3d": true})),
        ("sketch.line3d", json!({"points": [[0, 0, 0], [0, 0, 300]]})),
        ("sketch.finish", json!({})),
        ("frame.member", json!({"sketch": "Post path", "body_name": "Post", "profile": angle, "anchor": "bottom_left"})),
    ]);
    // The post runs up Z, so its box centre is the profile's box centre at mid-length.
    let centre = app.session.model.state().body("Post").unwrap().mesh().bounds().center();
    assert!((centre.z - 150.0).abs() < 1e-6 && centre.x.det_hypot(centre.y) > 1.0, "an angle's box centre is off its line: {centre:?}");
    let st = app.session.model.state();
    let b = st.body("Post").unwrap();
    let index = (0..b.body.face_count()).find(|i| b.body.planar_face(*i).is_some()).unwrap();
    let mut inputs = crate::dialogs_rotate_member::start(&app, "frame.rotate_member").unwrap().1;
    inputs[0].items = vec![Sel::Face { body: "Post".into(), index, point: centre }];
    let (at, along) = crate::dialogs_rotate_member::dial(&app, &inputs).expect("a dial on the picked post");
    assert!(at.dist(centre) < 1e-6, "dial centre {at:?}, the turn's pivot {centre:?}");
    assert!(along.cross(cad_values::Vec3::Z).len() < 1e-9 && along.z > 0.0, "dial axis {along:?}, the post's line +Z");
}

/// No dial on a member inside a component, moved off the origin: the command refuses those
/// members (not supported yet), so the dial would set an angle OK can't use.
#[test]
fn rotate_member_no_dial_on_a_member_in_a_component() {
    let angle = json!({"kind": "angle", "width": 60, "height": 40, "thickness": 5});
    let mut app = app_with(&[
        ("component.create", json!({"name": "Frame", "grounded": false})),
        ("sketch.create", json!({"plane": "XY", "name": "Post path"})),
        ("sketch.options", json!({"sketch_3d": true})),
        ("sketch.line3d", json!({"points": [[0, 0, 0], [0, 0, 300]]})),
        ("sketch.finish", json!({})),
        ("frame.member", json!({"sketch": "Post path", "body_name": "Post", "profile": angle, "anchor": "bottom_left"})),
    ]);
    let frame = app.session.doc.find_component("Frame").unwrap();
    let occurrence = app.session.doc.occurrence_of(frame).unwrap().id;
    app.run("occurrence.move", json!({"occurrence": occurrence, "axis": [1, 2, 3], "angle": "37 deg", "translate": [50, 20, 10]})).unwrap();
    let world = crate::open_meshing::session_world(&app.session);
    let body = world.bodies.iter().find(|b| b.name.contains("Post")).unwrap_or_else(|| panic!("{:?}", body_names(&app)));
    let index = (0..body.body.face_count()).find(|i| body.body.planar_face(*i).is_some()).unwrap();
    let mut inputs = crate::dialogs_rotate_member::start(&app, "frame.rotate_member").unwrap().1;
    inputs[0].items = vec![Sel::Face { body: body.name.clone(), index, point: body.mesh().bounds().center() }];
    assert!(crate::dialogs_rotate_member::dial(&app, &inputs).is_none());
}

fn turns(app: &SolveApp) -> Vec<String> {
    app.session
        .doc
        .features
        .iter()
        .filter_map(|f| match &f.kind {
            FeatureKind::FrameMemberTurn { angle, .. } => Some(angle.to_string()),
            _ => None,
        })
        .collect()
}

/// The picked member and the typed angle make one `frame.rotate_member`.
#[test]
fn rotate_member_dialog_emits_its_command() {
    let mut app = post_app();
    let (side, face) = post_side(&app);
    app.start("frame.rotate_member");
    let mut d = app.dialog.clone().unwrap();
    d.inputs[0].items = vec![side];
    rotate(&mut d).angle = "30 deg".into();
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(c, [("frame.rotate_member".to_string(), json!({"face": face, "angle": "30 deg"}))]);
    run_all(&mut app, c);
    assert_eq!(turns(&app), ["30 deg"]);
}

/// A Parallel To pick that names no one line (a curve id in two sketches) says so on OK, rather
/// than OK leaving it out.
#[test]
fn rotate_member_dialog_reports_an_unresolved_parallel_to() {
    let mut app = post_app();
    app.run("sketch.create", json!({"plane": "XY", "name": "Ref 2"})).unwrap();
    app.run("sketch.line", json!({"points": [[0, 100], [50, 150]], "ids": ["ref"]})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    let (side, _) = post_side(&app);
    app.start("frame.rotate_member");
    let mut d = app.dialog.clone().unwrap();
    d.inputs[0].items = vec![side];
    d.inputs[1].items = vec![Sel::SketchCurve { id: "ref".into(), sketch: None }];
    let e = apply_commands(&app, &d).unwrap_err();
    assert!(e.contains("only one sketch"), "{e}");
}

/// Edit Feature opens on the step's member and angle, and runs `timeline.redefine` even with the
/// angle unchanged.
#[test]
fn rotate_member_edit_opens_with_its_member_and_angle() {
    let mut app = post_app();
    let (_, face) = post_side(&app);
    app.run("frame.rotate_member", json!({"face": face, "angle": "30 deg"})).unwrap();
    let f = app.session.doc.features.iter().find(|f| matches!(f.kind, FeatureKind::FrameMemberTurn { .. })).unwrap().id;
    let mut e = edit_dialog(&app, f, None).unwrap();
    assert!(matches!(e.inputs[0].items.as_slice(), [Sel::Face { body, .. }] if body == "Post"), "{:?}", e.inputs[0].items);
    assert_eq!(rotate(&mut e).angle, "30 deg");
    sync(&app, &mut e);
    assert_eq!(rotate(&mut e).angle, "30 deg", "the step's own angle stays");
    assert_eq!(apply_commands(&app, &e).unwrap()[0].0, "timeline.redefine", "an edit back to the current turn still runs");
    rotate(&mut e).angle = "45 deg".into();
    let c = apply_commands(&app, &e).unwrap();
    run_all(&mut app, c);
    assert_eq!(turns(&app), ["45 deg"]);
}

/// OK on a new step at the member's current turn closes without adding one.
#[test]
fn rotate_member_dialog_same_angle_runs_nothing() {
    let mut h = post_harness();
    let (side, face) = post_side(&h.app);
    h.app.start("frame.rotate_member");
    let mut d = h.app.dialog.clone().unwrap();
    d.inputs[0].items = vec![side.clone()];
    sync(&h.app, &mut d);
    assert_eq!(rotate(&mut d).angle, "0 deg", "a member never turned shows 0");
    assert_eq!(apply_commands(&h.app, &d).unwrap(), []);
    h.app.run("frame.rotate_member", json!({"face": face, "angle": "30 deg"})).unwrap();
    h.app.start("frame.rotate_member");
    let mut d = h.app.dialog.clone().unwrap();
    d.inputs[0].items = vec![side];
    sync(&h.app, &mut d);
    assert_eq!(rotate(&mut d).angle, "30 deg", "the member's current turn");
    assert_eq!(apply_commands(&h.app, &d).unwrap(), []);
    rotate(&mut d).angle = "45 deg".into();
    assert_eq!(apply_commands(&h.app, &d).unwrap().len(), 1);
    // OK at the current turn closes the dialog and adds nothing.
    rotate(&mut d).angle = "30 deg".into();
    h.app.dialog = Some(d);
    h.frames(2);
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none());
    assert_eq!(turns(&h.app), ["30 deg"]);
}

/// A parameter at the member's current turn still adds a step: OK on `tilt` (0 deg) on a member
/// never turned adds one, and changing `tilt` turns the member.
#[test]
fn rotate_member_dialog_adds_a_parameter_angle_at_the_current_turn() {
    let mut app = post_app();
    app.run("parameters.add", json!({"name": "tilt", "expression": "0 deg"})).unwrap();
    let (side, _) = post_side(&app);
    app.start("frame.rotate_member");
    let mut d = app.dialog.clone().unwrap();
    d.inputs[0].items = vec![side];
    sync(&app, &mut d);
    rotate(&mut d).angle = "tilt".into();
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(c.len(), 1, "a step is added: {c:?}");
    run_all(&mut app, c);
    assert_eq!(turns(&app), ["tilt"]);
    let x = |app: &SolveApp| app.session.model.state().body("Post").unwrap().mesh().bounds().max.x;
    assert!((x(&app) - 20.0).abs() < 1e-6, "{}", x(&app));
    app.run("parameters.change", json!({"name": "tilt", "expression": "30 deg"})).unwrap();
    // Turned 30 deg, the 40 x 40 section spans 20 (cos 30 deg + sin 30 deg) each side.
    let half = 20.0 * (30f64.to_radians().det_cos() + 30f64.to_radians().det_sin());
    assert!((x(&app) - half).abs() < 1e-6, "{} vs {half}", x(&app));
}

/// The post's design with a second post, `Other`, 100 mm along -X.
fn two_posts_app() -> SolveApp {
    let tube = json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3, "outer_radius": 0});
    let mut cmds = post_commands();
    cmds.extend([
        ("sketch.create", json!({"plane": "XY", "name": "Other path"})),
        ("sketch.options", json!({"sketch_3d": true})),
        ("sketch.line3d", json!({"points": [[-100, 0, 0], [-100, 0, 300]]})),
        ("sketch.finish", json!({})),
        ("frame.member", json!({"sketch": "Other path", "body_name": "Other", "profile": tube})),
    ]);
    app_with(&cmds)
}

/// Edit Feature opens with the member fixed: a click on another member leaves the member, the
/// Angle and the pick as they were.
#[test]
fn rotate_member_edit_keeps_its_member() {
    let mut app = two_posts_app();
    let (_, face) = post_side(&app);
    app.run("frame.rotate_member", json!({"face": face, "angle": "30 deg"})).unwrap();
    let f = app.session.doc.features.iter().find(|f| matches!(f.kind, FeatureKind::FrameMemberTurn { .. })).unwrap().id;
    let mut e = edit_dialog(&app, f, None).unwrap();
    let member = rotate(&mut e).member.clone();
    let picked = e.inputs[0].items.clone();
    let st = app.session.model.state();
    let other = st.body("Other").unwrap();
    let i = (0..other.body.face_count())
        .find(|i| other.body.planar_face(*i).is_some_and(|pl| pl.normal().x > 0.999 && (pl.origin.x + 80.0).abs() < 1e-6))
        .unwrap();
    e.inputs[0].items = vec![Sel::Face { body: "Other".into(), index: i, point: cad_values::Vec3::new(-80.0, 0.0, 150.0) }];
    sync(&app, &mut e);
    assert_eq!(rotate(&mut e).member, member, "the step's member");
    assert_eq!(rotate(&mut e).angle, "30 deg");
    assert_eq!(e.inputs[0].items, picked, "the pick goes back to the step's member");
    // Clearing the pick keeps the step's member and the Angle as typed.
    rotate(&mut e).angle = "45 deg".into();
    e.inputs[0].items.clear();
    sync(&app, &mut e);
    assert_eq!(rotate(&mut e).member, member, "a cleared pick keeps the step's member");
    assert_eq!(e.inputs[0].items, picked, "and puts its pick back");
    assert_eq!(rotate(&mut e).angle, "45 deg");
}

/// [`post_app`] with two lines beside its 40 x 40 post: `right` at x = 60 and `below` at y = -70.
fn post_lines_app() -> (SolveApp, u64) {
    let mut app = post_app();
    app.run("sketch.create", json!({"plane": "XY", "name": "Beside"})).unwrap();
    app.run("sketch.line", json!({"points": [[60, -50], [60, 50]], "ids": ["right"]})).unwrap();
    app.run("sketch.line", json!({"points": [[-50, -70], [50, -70]], "ids": ["below"]})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    let sketch = sketch_id(&app, "Beside");
    (app, sketch)
}

fn post_corners(app: &SolveApp) -> [f64; 4] {
    let b = app.session.model.state().body("Post").unwrap().mesh().bounds();
    [b.min.x, b.min.y, b.max.x, b.max.y]
}

fn near4(a: [f64; 4], b: [f64; 4]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-6)
}

/// Line 1 and Line 2 fill in the moves, which follow the Angle, and OK lays the post against both lines; an edited move
/// wins; clearing the lines puts the member back.
#[test]
fn rotate_member_lines_fill_the_moves() {
    let (mut app, sketch) = post_lines_app();
    let (side, face) = post_side(&app);
    let line = |id: &str| Sel::SketchCurve { id: id.into(), sketch: Some(sketch) };
    app.start("frame.rotate_member");
    let mut d = app.dialog.clone().unwrap();
    d.inputs[0].items = vec![side];
    d.inputs[2].items = vec![line("right")];
    d.inputs[3].items = vec![line("below")];
    sync(&app, &mut d);
    let mut sizes: Vec<f64> = rotate(&mut d).moves.iter().map(|m| m.trim_end_matches(" mm").parse::<f64>().unwrap().abs()).collect();
    sizes.sort_by(f64::total_cmp);
    assert!((sizes[0] - 40.0).abs() < 1e-6 && (sizes[1] - 50.0).abs() < 1e-6, "{sizes:?}");
    let flat = rotate(&mut d).moves.clone();
    rotate(&mut d).angle = "30 deg".into();
    sync(&app, &mut d);
    assert_ne!(rotate(&mut d).moves, flat, "the moves follow the Angle");
    let c = apply_commands(&app, &d).unwrap();
    let lines = |id: &str| json!({"sketch": sketch, "curve": id});
    assert_eq!(c[0].1, json!({"face": face, "angle": "30 deg", "line_1": lines("right"), "line_2": lines("below")}));
    let mut cleared = d.clone();
    cleared.inputs[2].items.clear();
    cleared.inputs[3].items.clear();
    sync(&app, &mut cleared);
    assert_eq!(rotate(&mut cleared).moves, ["0 mm", "0 mm"]);
    let mut edited = d.clone();
    rotate(&mut edited).moves = ["7 mm".into(), "0 mm".into()];
    sync(&app, &mut edited);
    assert_eq!(apply_commands(&app, &edited).unwrap()[0].1, json!({"face": face, "angle": "30 deg", "move_across": "7 mm"}));
    run_all(&mut app, c);
    let wide = 40.0 * (30f64.to_radians().det_cos() + 30f64.to_radians().det_sin());
    assert!(near4(post_corners(&app), [60.0 - wide, -70.0, 60.0, wide - 70.0]), "{:?}", post_corners(&app));
}

/// A typed move stays when the Angle changes, 0 included, and is what OK sends, until another line is picked.
#[test]
fn rotate_member_keeps_a_typed_move_when_the_angle_changes() {
    let (mut app, sketch) = post_lines_app();
    let (side, face) = post_side(&app);
    let line = |id: &str| Sel::SketchCurve { id: id.into(), sketch: Some(sketch) };
    app.start("frame.rotate_member");
    let mut d = app.dialog.clone().unwrap();
    d.inputs[0].items = vec![side];
    d.inputs[2].items = vec![line("right")];
    d.inputs[3].items = vec![line("below")];
    sync(&app, &mut d);
    rotate(&mut d).moves[0] = "0 mm".into();
    let typed = rotate(&mut d).moves.clone();
    for angle in ["30 deg", "45 deg"] {
        rotate(&mut d).angle = angle.into();
        sync(&app, &mut d);
        assert_eq!(rotate(&mut d).moves, typed);
        assert_eq!(apply_commands(&app, &d).unwrap()[0].1, json!({"face": face, "angle": angle, "move_up": typed[1]}));
    }
    d.inputs[3].items.clear();
    sync(&app, &mut d);
    assert_ne!(rotate(&mut d).moves, typed, "another pick works them out again");
}

/// Lines that can't be touched go with OK, so the command says why, until a move is typed instead.
#[test]
fn rotate_member_takes_typed_moves_after_refused_lines() {
    let (mut app, sketch) = post_lines_app();
    let (side, face) = post_side(&app);
    let line = Sel::SketchCurve { id: "right".into(), sketch: Some(sketch) };
    app.start("frame.rotate_member");
    let mut d = app.dialog.clone().unwrap();
    d.inputs[0].items = vec![side];
    d.inputs[2].items = vec![line.clone()];
    d.inputs[3].items = vec![line];
    sync(&app, &mut d);
    let sent = apply_commands(&app, &d).unwrap();
    let e = app.run(&sent[0].0, sent[0].1.clone()).unwrap_err().to_string();
    assert!(e.contains("parallel"), "{e}");
    rotate(&mut d).moves[0] = "7 mm".into();
    sync(&app, &mut d);
    assert_eq!(apply_commands(&app, &d).unwrap()[0].1, json!({"face": face, "angle": "0 deg", "move_across": "7 mm"}));
}

/// Editing a step with a later one for the same member: the boxes show what OK saves, and go back to the step's own
/// moves without lines.
#[test]
fn rotate_member_edit_leaves_out_the_later_steps() {
    let (mut app, sketch) = post_lines_app();
    let (_, face) = post_side(&app);
    app.run("frame.rotate_member", json!({"face": face, "angle": "0 deg", "move_across": "3 mm", "move_up": "4 mm"})).unwrap();
    let first = app.session.doc.features.last().unwrap().id;
    let (_, face) = post_side(&app);
    app.run("frame.rotate_member", json!({"face": face, "angle": "0 deg", "move_across": "11 mm", "move_up": "-9 mm"})).unwrap();
    let mut e = edit_dialog(&app, first, None).unwrap();
    let own = rotate(&mut e).moves.clone();
    assert_eq!(own, ["3 mm", "4 mm"]);
    e.inputs[2].items = vec![Sel::SketchCurve { id: "right".into(), sketch: Some(sketch) }];
    sync(&app, &mut e);
    let shown = rotate(&mut e).moves.clone();
    assert_ne!(shown, own);
    let c = apply_commands(&app, &e).unwrap();
    assert!(!c[0].1.to_string().contains("move_across"), "the lines go, not the boxes: {c:?}");
    e.inputs[2].items.clear();
    sync(&app, &mut e);
    assert_eq!(rotate(&mut e).moves, own);
    run_all(&mut app, c);
    assert_eq!(rotate(&mut edit_dialog(&app, first, None).unwrap()).moves, shown);
}

/// Edit Feature shows the step's moves and keeps them on OK; lines picked then are touched from where the member
/// stood without the step, as the command works them out.
#[test]
fn rotate_member_edit_keeps_and_reworks_its_moves() {
    let (mut app, sketch) = post_lines_app();
    let (_, face) = post_side(&app);
    let line = |id: &str| json!({"sketch": sketch, "curve": id});
    app.run("frame.rotate_member", json!({"face": face, "angle": "0 deg", "line_1": line("right"), "line_2": line("below")})).unwrap();
    let stood = post_corners(&app);
    assert!(near4(stood, [20.0, -70.0, 60.0, -30.0]), "{stood:?}");
    let f = app.session.doc.features.iter().find(|f| matches!(f.kind, FeatureKind::FrameMemberTurn { .. })).unwrap().id;
    let mut e = edit_dialog(&app, f, None).unwrap();
    sync(&app, &mut e);
    assert_ne!(rotate(&mut e).moves, ["0 mm", "0 mm"], "the step's own moves");
    let c = apply_commands(&app, &e).unwrap();
    run_all(&mut app, c);
    assert!(near4(post_corners(&app), stood), "{:?}", post_corners(&app));
    let mut e = edit_dialog(&app, f, None).unwrap();
    e.inputs[2].items = vec![Sel::SketchCurve { id: "right".into(), sketch: Some(sketch) }];
    sync(&app, &mut e);
    let c = apply_commands(&app, &e).unwrap();
    let shown = rotate(&mut e).moves.clone();
    run_all(&mut app, c);
    assert!(near4(post_corners(&app), [20.0, -20.0, 60.0, 20.0]), "{:?}", post_corners(&app));
    assert_eq!(rotate(&mut edit_dialog(&app, f, None).unwrap()).moves, shown, "what was shown is what was saved");
}

/// Editing a top-level step while another component is active: Parallel To still works the angle
/// out, in the step's own component as `timeline.redefine` runs it.
#[test]
fn rotate_member_edit_works_parallel_to_out_with_another_component_active() {
    let mut app = post_app();
    let (_, face) = post_side(&app);
    app.run("frame.rotate_member", json!({"face": face, "angle": "30 deg"})).unwrap();
    let f = app.session.doc.features.iter().find(|f| matches!(f.kind, FeatureKind::FrameMemberTurn { .. })).unwrap().id;
    app.run("component.create", json!({"name": "Other"})).unwrap();
    assert_ne!(app.session.active_component, 0, "another component is active");
    let sketch = sketch_id(&app, "Ref");
    let mut e = edit_dialog(&app, f, None).unwrap();
    e.inputs[1].items = vec![Sel::SketchCurve { id: "ref".into(), sketch: Some(sketch) }];
    sync(&app, &mut e);
    // The step is left out, so the side facing +X is square to the 30 deg line at -60 deg.
    assert_eq!(rotate(&mut e).angle, "-60 deg");
}

/// Picking Parallel To works the angle out (the side facing +X turned square to the 30° line:
/// −60°, the nearer of −60° and 120°); the Angle stays editable, and an edited one wins.
#[test]
fn rotate_member_parallel_to_fills_the_angle() {
    let mut app = post_app();
    let (side, face) = post_side(&app);
    let sketch = sketch_id(&app, "Ref");
    app.start("frame.rotate_member");
    let mut d = app.dialog.clone().unwrap();
    d.inputs[0].items = vec![side];
    d.inputs[1].items = vec![Sel::SketchCurve { id: "ref".into(), sketch: Some(sketch) }];
    sync(&app, &mut d);
    assert_eq!(rotate(&mut d).angle, "-60 deg");
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(c[0].1, json!({"face": face, "angle": "-60 deg", "parallel_to": {"sketch": sketch, "curve": "ref"}}));
    rotate(&mut d).angle = "-50 deg".into();
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(c[0].1, json!({"face": face, "angle": "-50 deg"}), "the typed angle wins");
    run_all(&mut app, c);
    assert_eq!(turns(&app), ["-50 deg"]);
}

/// The dial sits on the member once it is picked; dragging it a quarter turn sets the Angle, and
/// the camera stays put.
#[test]
fn rotate_member_dial_sets_the_angle() {
    let mut h = post_harness();
    h.app.preferences.navigation.nav = "openscad".into();
    h.step(&json!({"call": "ui.view", "params": {"view": "top"}})).unwrap();
    h.app.start("frame.rotate_member");
    h.frames(3);
    assert!(crate::scenario::handle_at("rotate_member").is_none(), "no dial before a member is picked");
    let (side, _) = post_side(&h.app);
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![side];
    h.frames(5);
    let camera = h.app.cam;
    let start = h.at(&json!({"handle": "rotate_member"})).unwrap();
    let centre = h.at(&json!({"world": [0, 0, 150]})).unwrap();
    // A quarter turn clockwise in the top view is -90 degrees about the post's line (+Z).
    let end = [centre[0] - (start[1] - centre[1]), centre[1] + (start[0] - centre[0])];
    h.step(&json!({"drag": [start, end], "steps": 12})).unwrap();
    assert_eq!(rotate(h.app.dialog.as_mut().unwrap()).angle, "-90 deg");
    assert_eq!(h.app.cam, camera, "the dial owns the drag");
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none());
    assert_eq!(turns(&h.app), ["-90 deg"]);
}

fn corner_type(name: &str) -> usize {
    CORNER_TYPES.iter().position(|c| c.0 == name).unwrap()
}

// ---------------------------------------------------------------------------------------------
// Ghost Frame Members (#15705)

fn tube() -> Value {
    json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3})
}

/// The box with a rail over its top: a 40 mm tube `Rail` on the 3D sketch line from
/// (100, 200, 500) to (500, 200, 500), and an orthographic camera straight down over the middle
/// (0.75 px a millimetre in a 960 × 600 view).
fn railed_box() -> SolveApp {
    let mut app = box_app();
    for (id, p) in [
        ("sketch.create", json!({"plane": "XY", "name": "Rail path"})),
        ("sketch.options", json!({"sketch_3d": true})),
        ("sketch.line3d", json!({"points": [[100, 200, 500], [500, 200, 500]]})),
        ("sketch.finish", json!({})),
        ("frame.member", json!({"sketch": "Rail path", "body_name": "Rail", "profile": tube()})),
    ] {
        app.run(id, p).unwrap();
    }
    app.cam = solidcraft_viewport::Camera {
        target: Vec3::new(300.0, 200.0, 450.0),
        yaw: 0.0,
        pitch: std::f64::consts::FRAC_PI_2,
        roll: 0.0,
        distance: 1000.0,
        fov: 0.0,
        up: Default::default(),
        // Test change: Camera gained `frame` (the design's own orientation, #6455); None is the camera as before.
        frame: None,
    };
    app
}

/// The 960 × 600 model view `view.pick` answers for by default, as the mouse picker sees it.
fn model_proj(app: &SolveApp) -> crate::viewport::Proj {
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(960.0, 600.0));
    crate::viewport::Proj { cam: app.cam, vp: app.cam.view_proj(960.0 / 600.0, crate::viewport::scene_radius(app)), rect, bounds: None }
}

fn model_body(st: &solidcraft_engine::doc::ModelState, name: &str) -> solidcraft_engine::doc::ModelBody {
    st.bodies.iter().find(|b| b.name == name).unwrap().clone()
}

/// The colour the model scene paints the body in (its first face's): see-through below 255.
fn drawn(app: &SolveApp, body: &str) -> [u8; 4] {
    crate::viewport::build_scene(app);
    let arena = app.viewport.palette.lock().unwrap();
    arena.slots(body).and_then(|s| arena.get(s.face(0))).unwrap()
}

/// The first face the mouse picker finds under the centre of the view.
fn face_under_centre(app: &SolveApp) -> String {
    let hits = crate::viewport::pick(app, &model_proj(app), egui::pos2(480.0, 300.0));
    hits.iter()
        .find_map(|h| match h {
            crate::viewport::Hit::Face { body, .. } => Some(body.clone()),
            _ => None,
        })
        .unwrap()
}

fn frame_dialog(app: &mut SolveApp) -> Dialog {
    app.start("frame.member");
    app.dialog.clone().unwrap()
}

/// The Frame Member dialog with Ghost Frame Members ticked.
fn ghosted_frame_dialog(app: &mut SolveApp) -> Dialog {
    app.start("frame.member");
    member(app.dialog.as_mut().unwrap()).ghost = true;
    app.dialog.clone().unwrap()
}

#[test]
fn ghosting_is_off_when_the_dialog_opens() {
    let mut app = railed_box();
    let st = crate::open_meshing::shown_world(&app);
    let (rail, boxed) = (model_body(&st, "Rail"), model_body(&st, "Box"));
    assert!(!crate::viewport::frame_ghosted(&app, &rail), "no dialog: nothing is ghosted");
    let mut d = frame_dialog(&mut app);
    assert!(!member(&mut d).ghost);
    assert!(!crate::viewport::frame_ghosted(&app, &rail), "unticked: nothing is ghosted");
    member(app.dialog.as_mut().unwrap()).ghost = true;
    assert!(crate::viewport::frame_ghosted(&app, &rail));
    assert!(!crate::viewport::frame_ghosted(&app, &boxed), "only frame members are");
    // Not remembered: unticked again whenever the dialog opens, Edit Feature's too.
    crate::dialogs::cancel(&mut app);
    assert!(!member(&mut frame_dialog(&mut app)).ghost);
    crate::dialogs::cancel(&mut app);
    let f = app.session.doc.features.last().unwrap().id;
    assert!(!member(&mut edit_dialog(&app, f, None).unwrap()).ghost);
}

#[test]
fn a_click_on_a_ghosted_members_face_goes_through_to_what_is_behind() {
    let mut app = railed_box();
    ghosted_frame_dialog(&mut app);
    assert_eq!(face_under_centre(&app), "Box", "the mouse picks the box's top through the rail");
    let r = crate::view_pick::pick_command(&mut app, &json!({"frame": "model", "pixels": [[480, 300]]})).unwrap();
    let hit = &r["hits"][0];
    assert_eq!(hit["body"], "Box", "view.pick agrees: {hit}");
    assert!((hit["point"][2].as_f64().unwrap() - 400.0).abs() < 1e-6, "{hit}");
}

#[test]
fn a_ghosted_members_vertex_and_centreline_end_can_be_picked() {
    let mut app = railed_box();
    ghosted_frame_dialog(&mut app);
    let proj = model_proj(&app);
    let at = |p: Vec3| proj.to_screen(p).unwrap();
    // A corner of the tube's start (rounded: its vertices sit where the sides meet the arcs).
    let corner = Vec3::new(100.0, 180.0, 514.0);
    let hits = crate::viewport::pick(&app, &proj, at(corner));
    assert!(
        hits.iter().any(|h| matches!(h, crate::viewport::Hit::Vertex { body, point } if body == "Rail" && point.dist(corner) < 1e-6)),
        "{hits:?}"
    );
    let end = Vec3::new(500.0, 200.0, 500.0);
    let hits = crate::viewport::pick(&app, &proj, at(end));
    let rail = app.session.doc.features.last().unwrap().id;
    let path_sketch = sketch_id(&app, "Rail path");
    let wire = app.session.doc.sketch(path_sketch).unwrap().wires[0].id.clone();
    assert!(
        hits.iter().any(|h| matches!(h, crate::viewport::Hit::MemberEnd { feature, line, end: 1, point } if *feature == rail && *line == wire && point.dist(end) < 1e-6)),
        "{hits:?}"
    );
    // The path takes it as the point that end is built on: the 3D line's last node.
    let (_, sel) = crate::viewport::candidate(&app, &hits).unwrap();
    assert_eq!(sel, Sel::SketchPoint { id: format!("{path_sketch}:{wire}:1") });
    // A hidden member offers no end: the marker would take a click meant for what is shown.
    app.session.visibility.hidden_bodies.push("Rail".into());
    assert!(super::member_ends(&app).is_empty());
    assert!(!crate::viewport::pick(&app, &proj, at(end)).iter().any(|h| matches!(h, crate::viewport::Hit::MemberEnd { .. })));
}

#[test]
fn a_copys_hidden_crossing_tube_offers_no_end() {
    // An Auto plus, v (200, −100)…(200, 100) drawn before h (0, 0)…(400, 0): its members are v's two pieces, then h.
    // Named by position as a copy is, h's body is the third, not the second (a piece of v).
    let mut app = box_app();
    for (id, p) in [
        ("sketch.create", json!({"plane": "XY", "name": "Plus"})),
        ("sketch.line", json!({"points": [[200, -100], [200, 100]], "ids": ["v"]})),
        ("sketch.line", json!({"points": [[0, 0], [400, 0]], "ids": ["h"]})),
        ("sketch.finish", json!({})),
        ("frame.member", json!({"sketch": "Plus", "profile": tube(), "corner": "auto", "names": {"h": "H", "v": "V"}})),
    ] {
        app.run(id, p).unwrap();
    }
    let f = app.session.doc.features.last().unwrap().id;
    app.session.doc_mut().feature_mut(f).unwrap().body_names = ["V", "V · H", "H"].map(String::from).to_vec();
    app.session.refresh();
    ghosted_frame_dialog(&mut app);
    app.session.visibility.hidden_bodies.push("H".into());
    let lines: Vec<String> = super::member_ends(&app)
        .into_iter()
        .filter_map(|h| match h {
            crate::viewport::Hit::MemberEnd { feature, line, .. } if feature == f => Some(line),
            _ => None,
        })
        .collect();
    assert_eq!(lines, ["v", "v"], "h's body is hidden, v's shown");
}

#[test]
fn picking_a_centreline_end_stores_the_point_it_is_built_on() {
    let mut app = box_app();
    let base = sketch_id(&app, "Base");
    let l0 = app.session.doc.sketch(base).unwrap().curves[0].clone();
    let upright = json!({"a": vertex(600., 0., 0.), "b": vertex(600., 0., 400.)});
    app.run("frame.member", json!({"sketch": "Base", "lines": [l0.id], "profile": tube(), "pairs": [upright]})).unwrap();
    let f = app.session.doc.features.last().unwrap().id;
    let FeatureKind::FrameMember { pairs, .. } = &app.session.doc.feature(f).unwrap().kind else { panic!() };
    let pair_a = serde_json::to_value(&pairs[0].a).unwrap();
    let solidcraft_engine::sketch::CurveKind::Line { a, .. } = l0.kind else { panic!() };
    let start = app.session.doc.sketch(base).unwrap().points[a].id.clone();
    let mut d = ghosted_frame_dialog(&mut app);
    let ends = super::member_ends(&app);
    let end_of = |line: &str, end: usize| {
        ends.iter().find(|h| matches!(h, crate::viewport::Hit::MemberEnd { line: l, end: e, .. } if l == line && *e == end)).unwrap().clone()
    };
    for hit in [end_of(&l0.id, 0), end_of("pair1", 0)] {
        let (_, sel) = crate::viewport::candidate(&app, std::slice::from_ref(&hit)).unwrap();
        pick_hit(&app, &mut d, &hit, sel);
    }
    assert_eq!(path(&d)[0], Sel::SketchPoint { id: format!("{base}:{start}") });
    let refs = member(&mut d).refs.clone();
    assert_eq!(refs, [Some(json!({"sketch": base, "point": start})), Some(pair_a.clone())], "the line's end point, and a copy of the pair's");
    assert_eq!(apply_commands(&app, &d).unwrap()[0].1["pairs"][0]["b"], pair_a);
}

#[test]
fn this_frame_members_tubes_are_tinted_apart_from_other_frame_members() {
    let mut app = railed_box();
    let mut d = ghosted_frame_dialog(&mut app);
    pick_all(&app, &mut d, &[corner(0., 0., 400.), corner(600., 0., 400.)]);
    app.dialog = Some(d.clone());
    let colors = crate::preview::colors(&app);
    let built = crate::preview::compute(&app.session, &apply_commands(&app, &d).unwrap(), colors).unwrap();
    assert!(colors.glass_new);
    assert!(built.scene.tris.is_empty() && !built.scene.glass.is_empty(), "this feature's new tube is drawn see-through");
    let own = colors.new_body;
    let other = drawn(&app, "Rail");
    assert!(own[3] < 255 && other[3] < 255, "both see-through: {own:?} {other:?}");
    let body = solidcraft_theme::Tokens::get().body.to_srgba_unmultiplied();
    assert_eq!(other[..3], body[..3], "other frame members are grey");
    assert_ne!(own[..3], other[..3], "this one's are tinted");
}

/// With a component placed away from its frame the preview is of the placed model; this feature's
/// new tubes are still drawn see-through in the ghost colour there.
#[test]
fn a_placed_models_preview_keeps_the_ghost_colour() {
    let mut app = box_app();
    let c = app.run("component.create", json!({"name": "Away", "grounded": false})).unwrap()["component"].as_u64().unwrap();
    let o = app.session.doc.occurrence_of(c).unwrap().id;
    app.run("occurrence.move", json!({"occurrence": o, "translate": [0, 0, 1000]})).unwrap();
    app.run("component.activate", json!({"component": 0})).unwrap();
    assert!(solidcraft_engine::frames::placed(&app.session));
    let mut d = ghosted_frame_dialog(&mut app);
    pick_all(&app, &mut d, &[corner(0., 0., 400.), corner(600., 0., 400.)]);
    app.dialog = Some(d.clone());
    let colors = crate::preview::colors(&app);
    let built = crate::preview::compute(&app.session, &apply_commands(&app, &d).unwrap(), colors).unwrap();
    assert!(built.scene.tris.is_empty() && !built.scene.glass.is_empty(), "the new tube is drawn see-through");
    let drawn: std::collections::BTreeSet<[u8; 4]> = built
        .scene
        .glass
        .chunks(crate::gpu::TRI_SIZE)
        .filter_map(|v| v.get(24..28).and_then(|b| b.try_into().ok()).map(u32::from_le_bytes))
        .filter_map(|i| built.scene.palette.get(crate::gpu::PaletteIndex(i)))
        .collect();
    assert_eq!(drawn.into_iter().collect::<Vec<_>>(), [colors.new_body], "in the ghost colour, its alpha {}", colors.new_body[3]);
}

/// A Remove body is magenta at 20 % (0.2 * 255 = 51), while the Add body keeps its look.
/// Suppression, role edits and deletion restore its appearance without changing the bodies.
#[test]
fn a_body_tagged_remove_is_a_see_through_ghost_until_the_tag_goes() {
    let mut app = app_with(&[
        ("solid.box", json!({"length": 20, "width": 20, "height": 6, "body_name": "Pocket"})),
        ("solid.box", json!({"length": 8, "width": 8, "height": 4, "corner": [6, 6, 1], "body_name": "Boss", "operation": "new"})),
    ]);
    // Read the palette handed to the renderer by the same scene builder as the viewport,
    // rather than inferring alpha from the tag or the body's saved appearance.
    let colors = |app: &SolveApp| {
        let scene = crate::viewport::build_scene(app);
        let arena = app.viewport.palette.lock().unwrap();
        ["Pocket", "Boss"].map(|name| scene.palette.get(arena.slots(name).unwrap().face(0)).unwrap())
    };
    let key = |app: &SolveApp| crate::viewport::display_scene_keys(app, &model_proj(app)).0;
    let [pocket, boss] = colors(&app);
    assert_eq!(pocket[3], 255, "solid before it is tagged");
    let before = key(&app);
    let tag = app.run("solid.amalgam_tag", json!({"remove": "Pocket", "add": "Boss"})).unwrap()["feature"].clone();
    assert_ne!(key(&app), before, "adding a tag invalidates the cached scene even though geometry is unchanged");
    assert_eq!(colors(&app), [[255, 0, 255, 51], boss], "an Add body keeps its look");
    let st = crate::open_meshing::shown_world(&app);
    assert!(app.session.doc.model_body_opacity(&model_body(&st, "Pocket")) >= 1.0, "the look is not saved on the body");

    let tagged = key(&app);
    app.run("timeline.suppress", json!({"feature": tag, "suppressed": true})).unwrap();
    assert_ne!(key(&app), tagged, "suppression invalidates the cached scene");
    assert_eq!(colors(&app), [pocket, boss], "a suppressed tag draws a solid body again");
    let suppressed = key(&app);
    app.run("timeline.suppress", json!({"feature": tag, "suppressed": false})).unwrap();
    assert_ne!(key(&app), suppressed, "unsuppression invalidates the cached scene");
    assert_eq!(colors(&app), [[255, 0, 255, 51], boss]);

    let tagged = key(&app);
    app.run("timeline.edit", json!({"feature": tag, "set": {"remove": [], "add": ["Pocket", "Boss"]}})).unwrap();
    assert_ne!(key(&app), tagged, "editing roles invalidates the cached scene");
    assert_eq!(colors(&app), [pocket, boss], "a body now tagged Add is solid again");
    app.run("timeline.edit", json!({"feature": tag, "set": {"remove": ["Pocket"], "add": ["Boss"]}})).unwrap();
    assert_eq!(colors(&app), [[255, 0, 255, 51], boss]);
    let tagged = key(&app);
    app.run("timeline.delete", json!({"feature": tag})).unwrap();
    assert_ne!(key(&app), tagged, "deleting a tag invalidates the cached scene");
    assert_eq!(colors(&app), [pocket, boss], "deleting the tag restores both bodies' looks");
}

/// A theme-only change keeps the body and document but changes the ghost's palette and scene key.
/// A solid two-colour token still ghosts at 20 %: 0.2 * 255 = 51.
#[test]
fn a_remove_ghost_follows_theme_only_changes() {
    use egui::Color32;
    use std::sync::Arc;

    let mut tokens = solidcraft_theme::Tokens::base();
    tokens.amalgam_remove = Color32::from_rgba_unmultiplied(255, 0, 255, 51);
    let _theme = solidcraft_theme::scoped_tokens(tokens);
    let mut app = app_with(&[("solid.cylinder", json!({"radius": 8, "height": 12, "body_name": "Bore"}))]);
    app.run("solid.amalgam_tag", json!({"remove": "Bore"})).unwrap();
    assert_eq!(drawn(&app, "Bore"), [255, 0, 255, 51]);
    let before = crate::viewport::display_scene_keys(&app, &model_proj(&app)).0;
    let doc = app.session.doc.clone();
    let state = app.session.model.state();
    // The same theme base, with just this one token different; the fallback opacity also
    // covers the shipped two-colour themes, whose tokens are necessarily opaque.
    tokens.amalgam_remove = Color32::BLACK;
    let _changed = solidcraft_theme::scoped_tokens(tokens);
    assert_ne!(crate::viewport::display_scene_keys(&app, &model_proj(&app)).0, before);
    assert_eq!(drawn(&app, "Bore"), [0, 0, 0, 51]);
    assert!(Arc::ptr_eq(&doc, &app.session.doc));
    assert!(Arc::ptr_eq(&state, &app.session.model.state()));
}

/// Transparency changes no pick: a top view at x = 6 meets the radius-8 cylinder, outside the
/// radius-3 post. Whole-body selection and hover still paint opaque feedback over the ghost.
#[test]
fn a_remove_ghost_keeps_its_picks_and_highlights() {
    let mut app = app_with(&[
        ("solid.cylinder", json!({"radius": 8, "height": 12, "body_name": "Bore"})),
        ("solid.cylinder", json!({"radius": 3, "height": 18, "body_name": "Post", "operation": "new"})),
    ]);
    app.set_origin_shown(false);
    app.ui.visual_style = 1; // Shaded: highlights fill the body rather than only its edges.
    app.cam.target = Vec3::new(6.0, 0.0, 6.0);
    app.cam.yaw = 0.0;
    app.cam.pitch = std::f64::consts::FRAC_PI_2;
    app.cam.roll = 0.0;
    app.cam.distance = 40.0;
    app.cam.fov = 0.0;
    assert_eq!(face_under_centre(&app), "Bore");
    app.run("solid.amalgam_tag", json!({"remove": "Bore", "add": "Post"})).unwrap();
    assert_eq!(drawn(&app, "Bore")[3], 51);
    assert_eq!(face_under_centre(&app), "Bore", "the ghost's faces still stop a pick");
    let slot = app.viewport.palette.lock().unwrap().slots("Bore").unwrap().face(0);
    for selected in [false, true] {
        app.viewport.hover_bodies = if selected { Vec::new() } else { vec!["Bore".into()] };
        app.session.selection = if selected { vec![Sel::Body { name: "Bore".into() }] } else { Vec::new() };
        let feedback = crate::viewport::build_highlight(&app);
        assert_eq!(feedback.recoloured.len(), 1, "selected {selected}: the ghost's vertices are lit");
        assert!(!feedback.recoloured[0].vertices.is_empty());
        assert_eq!(feedback.palette.get(slot).unwrap()[3], 255, "selected {selected}: feedback stays visible");
    }
    assert_eq!(drawn(&app, "Post")[3], 255, "the neighbouring Add body remains solid");
}

#[test]
fn with_ghosting_off_members_draw_and_pick_as_today() {
    let mut app = railed_box();
    let opaque = drawn(&app, "Rail");
    assert_eq!(opaque[3], 255);
    assert_eq!(face_under_centre(&app), "Rail");
    let mut d = frame_dialog(&mut app);
    member(&mut d).ghost = false;
    app.dialog = Some(d);
    assert_eq!(drawn(&app, "Rail"), opaque);
    assert_eq!(face_under_centre(&app), "Rail");
    let r = crate::view_pick::pick_command(&mut app, &json!({"frame": "model", "pixels": [[480, 300]]})).unwrap();
    assert_eq!(r["hits"][0]["body"], "Rail");
    assert!(super::member_ends(&app).is_empty(), "no centreline ends to pick");
    let colors = crate::preview::colors(&app);
    assert!(colors.new_body[3] == 255 && !colors.glass_new, "the preview's new tubes are solid");
}

#[test]
fn end_caps_are_ghosted_with_members() {
    let mut app = app_with(&[
        ("sketch.create", json!({"plane": "XY", "name": "Post path"})),
        ("sketch.options", json!({"sketch_3d": true})),
        ("sketch.line3d", json!({"points": [[0, 0, 0], [0, 0, 300]]})),
        ("sketch.finish", json!({})),
        ("frame.member", json!({"sketch": "Post path", "body_name": "Post", "profile": tube()})),
    ]);
    let st = app.session.model.state();
    let b = st.body("Post").unwrap();
    let top = (0..b.body.face_count())
        .find(|i| b.body.planar_face(*i).is_some_and(|pl| pl.normal().z > 0.999 && (pl.origin.z - 300.0).abs() < 1e-6))
        .unwrap();
    app.run("frame.end_cap", json!({"faces": [{"body": "Post", "index": top, "face": [18.5, 0.0, 300.0]}], "thickness": 6})).unwrap();
    let st = crate::open_meshing::shown_world(&app);
    let cap = st.bodies.iter().find(|b| b.name != "Post").unwrap().name.clone();
    assert_eq!(drawn(&app, &cap)[3], 255);
    ghosted_frame_dialog(&mut app);
    assert!(crate::viewport::frame_ghosted(&app, &model_body(&st, &cap)));
    assert!(drawn(&app, &cap)[3] < 255 && drawn(&app, "Post")[3] < 255);
}

// ---------------------------------------------------------------------------------------------
// Remove Tube in the dialog (#15705)

/// The box seen from straight above, as `railed_box` sees it.
fn from_above(app: &mut SolveApp) {
    app.cam = solidcraft_viewport::Camera {
        target: Vec3::new(300.0, 200.0, 450.0),
        yaw: 0.0,
        pitch: std::f64::consts::FRAC_PI_2,
        roll: 0.0,
        distance: 1000.0,
        fov: 0.0,
        up: Default::default(),
        // Test change: Camera gained `frame` (the design's own orientation, #6455); None is the camera as before.
        frame: None,
    };
}

/// The open dialog's live preview, computed to the end.
fn settle_preview(app: &mut SolveApp) {
    let ctx = egui::Context::default();
    for _ in 0..4000 {
        crate::preview::update(app, &ctx);
        if !app.preview.busy {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("the preview did not finish");
}

/// The Frame Member dialog open with `picks` in its path, its preview computed.
fn dialog_with(app: &mut SolveApp, picks: &[Sel]) {
    let mut d = frame_dialog(app);
    pick_all(app, &mut d, picks);
    app.dialog = Some(d);
    settle_preview(app);
}

fn open(app: &mut SolveApp) -> &mut Dialog {
    app.dialog.as_mut().unwrap()
}

fn picked_tubes(app: &mut SolveApp) -> Vec<String> {
    member(open(app)).picked_tubes.clone()
}

fn centreline(line: &str) -> crate::viewport::Hit {
    crate::viewport::Hit::Centreline { line: line.into() }
}

/// A diagonal over the box's top, seen from above: its ends on screen.
fn diagonal(app: &mut SolveApp) -> (egui::Pos2, egui::Pos2) {
    from_above(app);
    dialog_with(app, &[corner(0., 0., 400.), corner(600., 400., 400.)]);
    let proj = model_proj(app);
    (proj.to_screen(Vec3::new(0., 0., 400.)).unwrap(), proj.to_screen(Vec3::new(600., 400., 400.)).unwrap())
}

fn menu_labels(app: &SolveApp) -> Vec<(String, String)> {
    crate::context_menu::items(app, &crate::context_menu::Target::FrameTubes).into_iter().map(|i| (i.label, i.icon.to_string())).collect()
}

#[test]
fn a_centreline_is_hovered_within_8_px_and_clicked_to_select() {
    let mut app = box_app();
    let (a, b) = diagonal(&mut app);
    let lines = &app.preview.centrelines;
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!((lines[0].id.as_str(), lines[0].pair), ("pair1", Some(0)));
    let proj = model_proj(&app);
    let across = (b - a).normalized().rot90();
    let middle = a + (b - a) * 0.5;
    let hover = |app: &SolveApp, px: f32| super::tube_hover(app, &crate::viewport::pick(app, &proj, middle + across * px));
    assert_eq!(hover(&app, 6.0), Some(centreline("pair1")));
    assert_eq!(hover(&app, -6.0), Some(centreline("pair1")));
    assert_eq!(hover(&app, 10.0), None, "too far off");
    assert!(super::click_tube(&mut app, &centreline("pair1")));
    assert_eq!(picked_tubes(&mut app), ["pair1"]);
    assert!(super::click_tube(&mut app, &centreline("pair1")));
    assert!(picked_tubes(&mut app).is_empty(), "a second click takes it out of the selection");
    assert!(!super::click_tube(&mut app, &crate::viewport::Hit::Axis { name: "X".into(), feature: None }), "only a centreline");
    // A right-click on a centreline selects it and opens its menu: one item, Remove Tube.
    app.viewport.hover = Some(centreline("pair1"));
    assert!(super::open_menu(&mut app, middle));
    assert_eq!(app.menu.target, crate::context_menu::Target::FrameTubes);
    assert_eq!(picked_tubes(&mut app), ["pair1"]);
    assert_eq!(menu_labels(&app), [("Remove Tube".to_string(), "delete".to_string())]);
    // With Right-click confirms on, the right-click confirms the input as before: no menu.
    app.preferences.right_click_confirms = true;
    assert!(!super::open_menu(&mut app, middle));
}

/// A click on a line member's sketch line picks the line as before (it comes out of the path):
/// the centreline over it takes a click only where nothing else would be picked.
#[test]
fn a_line_under_a_line_members_centreline_is_picked_not_the_tube() {
    let mut app = frame_app();
    let frame = sketch_id(&app, "Frame");
    let id = frame_lines(&app)[0].clone();
    from_above(&mut app);
    dialog_with(&mut app, &[Sel::ExternalSketchCurve { sketch: frame, id: id.clone() }]);
    let proj = model_proj(&app);
    let c = app.preview.centrelines.first().cloned().unwrap();
    // A third of the way along, clear of the line's ends and its middle.
    let at = proj.to_screen(c.a + (c.b - c.a) * (1.0 / 3.0)).unwrap();
    let hits = crate::viewport::pick(&app, &proj, at);
    assert!(hits.contains(&centreline(&id)), "{hits:?}");
    assert_eq!(super::tube_hover(&app, &hits), None);
    assert!(matches!(crate::viewport::candidate(&app, &hits), Some((crate::viewport::Hit::SketchCurve { .. }, _))), "{hits:?}");
}

#[test]
fn a_point_under_the_cursor_wins_over_a_centreline() {
    let mut app = box_app();
    let (a, _) = diagonal(&mut app);
    let hits = crate::viewport::pick(&app, &model_proj(&app), a);
    assert!(hits.contains(&centreline("pair1")), "{hits:?}");
    assert!(hits.iter().any(|h| matches!(h, crate::viewport::Hit::Vertex { body, .. } if body == "Box")), "{hits:?}");
    assert_eq!(super::tube_hover(&app, &hits), None, "the corner is picked, not the tube");
}

#[test]
fn remove_tube_on_a_pair_takes_out_its_two_points_and_keeps_a_shared_one() {
    let mut app = box_app();
    let (p0, p1, p2) = (corner(0., 0., 0.), corner(0., 0., 400.), corner(600., 0., 400.));
    dialog_with(&mut app, &[p0, p1.clone(), p1.clone(), p2.clone()]);
    assert_eq!(app.preview.centrelines.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["pair1", "pair2"]);
    let refs = member(open(&mut app)).refs.clone();
    super::remove_tubes(&mut app, &["pair1".to_string()]);
    let d = app.dialog.clone().unwrap();
    assert_eq!(path(&d), [p1, p2], "only this pair's occurrence of the shared point goes");
    assert_eq!(member(open(&mut app)).refs, refs[2..], "the others keep their references");
    assert_eq!(apply_commands(&app, &d).unwrap()[0].1["pairs"], json!([{"a": vertex(0., 0., 400.), "b": vertex(600., 0., 400.)}]));
}

#[test]
fn remove_tube_on_a_line_member_unpicks_its_line() {
    let mut app = box_app();
    let base = sketch_id(&app, "Base");
    let ids: Vec<String> = app.session.doc.sketch(base).unwrap().curves.iter().map(|c| c.id.clone()).collect();
    let line = |id: &String| Sel::ExternalSketchCurve { sketch: base, id: id.clone() };
    dialog_with(&mut app, &[line(&ids[0]), line(&ids[1]), corner(0., 0., 0.), corner(0., 0., 400.)]);
    assert_eq!(app.preview.centrelines.iter().map(|c| c.id.clone()).collect::<Vec<_>>(), [ids[0].clone(), ids[1].clone(), "pair1".into()]);
    super::remove_tubes(&mut app, std::slice::from_ref(&ids[0]));
    let d = app.dialog.clone().unwrap();
    assert_eq!(path(&d), [line(&ids[1]), corner(0., 0., 0.), corner(0., 0., 400.)]);
    let p = &apply_commands(&app, &d).unwrap()[0].1;
    assert_eq!((&p["lines"], p["pairs"].as_array().map(Vec::len)), (&json!([ids[1]]), Some(1)));
    // On every line of the sketch (All Lines): the others are listed from then on.
    crate::dialogs::cancel(&mut app);
    app.run("frame.member", json!({"sketch": "Base", "profile": tube()})).unwrap();
    let f = app.session.doc.features.last().unwrap().id;
    app.edit_feature(f);
    settle_preview(&mut app);
    assert!(member(open(&mut app)).all);
    super::remove_tubes(&mut app, std::slice::from_ref(&ids[2]));
    assert!(!member(open(&mut app)).all);
    let d = app.dialog.clone().unwrap();
    let rest: Vec<&String> = ids.iter().filter(|id| **id != ids[2]).collect();
    assert_eq!(apply_commands(&app, &d).unwrap()[0].1["params"]["lines"], json!(rest));
}

#[test]
fn delete_removes_the_selected_tubes() {
    let mut app = box_app();
    let selection = app.session.selection.clone();
    let features = app.session.doc.features.len();
    dialog_with(&mut app, &[corner(0., 0., 0.), corner(0., 0., 400.), corner(600., 0., 0.), corner(600., 0., 400.)]);
    for id in ["pair1", "pair2"] {
        assert!(super::click_tube(&mut app, &centreline(id)));
    }
    assert_eq!(menu_labels(&app), [("Remove 2 Tubes".to_string(), "delete".to_string())]);
    crate::delete::delete_selection(&mut app);
    assert!(path(app.dialog.as_ref().unwrap()).is_empty(), "both pairs go");
    assert!(picked_tubes(&mut app).is_empty());
    assert_eq!((&app.session.selection, app.session.doc.features.len()), (&selection, features), "nothing else is deleted");
    // The menu's item does the same.
    let mut d = app.dialog.clone().unwrap();
    pick_all(&app, &mut d, &[corner(0., 0., 0.), corner(0., 0., 400.)]);
    app.dialog = Some(d);
    settle_preview(&mut app);
    assert!(super::click_tube(&mut app, &centreline("pair1")));
    let item = crate::context_menu::items(&app, &crate::context_menu::Target::FrameTubes).remove(0);
    crate::context_menu::run_item(&mut app, &item, egui::Pos2::ZERO);
    assert!(path(app.dialog.as_ref().unwrap()).is_empty());
}

#[test]
fn cancel_after_remove_tube_leaves_the_feature_unchanged() {
    let mut app = box_app();
    let pairs = json!([{"a": vertex(0., 0., 0.), "b": vertex(0., 0., 400.)}, {"a": vertex(0., 0., 400.), "b": vertex(600., 0., 400.)}]);
    app.run("frame.member", json!({"pairs": pairs, "profile": tube()})).unwrap();
    let f = app.session.doc.features.last().unwrap().id;
    let stored = |app: &SolveApp| serde_json::to_value(&app.session.doc.feature(f).unwrap().kind).unwrap();
    let (before, bodies) = (stored(&app), members(&app));
    app.edit_feature(f);
    settle_preview(&mut app);
    super::remove_tubes(&mut app, &["pair1".to_string()]);
    let d = app.dialog.clone().unwrap();
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(c[0].1["params"]["pairs"][0]["id"], "pair2", "the pair kept keeps its id: {}", c[0].1);
    assert_eq!(c[0].1["params"]["pairs"].as_array().map(Vec::len), Some(1));
    crate::dialogs::cancel(&mut app);
    assert!(app.dialog.is_none());
    assert_eq!((stored(&app), members(&app)), (before, bodies));
}

/// Remove Tube on every tube of an edited Frame Member: Cancel leaves it, OK deletes it (as
/// `frame.remove_member` does), in one undo step.
#[test]
fn ok_after_removing_every_tube_deletes_the_frame_member() {
    let mut app = box_app();
    let pairs = json!([{"a": vertex(0., 0., 0.), "b": vertex(0., 0., 400.)}, {"a": vertex(0., 0., 400.), "b": vertex(600., 0., 400.)}]);
    app.run("frame.member", json!({"pairs": pairs, "profile": tube()})).unwrap();
    let f = app.session.doc.features.last().unwrap().id;
    let (doc, bodies, undo) = (serde_json::to_value(&*app.session.doc).unwrap(), members(&app), app.session.undo.len());
    let empty = |app: &mut SolveApp| {
        app.edit_feature(f);
        settle_preview(app);
        super::remove_tubes(app, &["pair1".to_string(), "pair2".to_string()]);
        settle_preview(app);
        assert!(path(app.dialog.as_ref().unwrap()).is_empty());
        assert_eq!(app.preview.error, None);
    };
    empty(&mut app);
    crate::dialogs::cancel(&mut app);
    assert_eq!((serde_json::to_value(&*app.session.doc).unwrap(), members(&app)), (doc, bodies.clone()), "Cancel changes nothing");
    empty(&mut app);
    let d = app.dialog.clone().unwrap();
    crate::dialogs::run_dialog(&mut app, &d).unwrap();
    assert!(app.session.doc.feature(f).is_none(), "the Frame Member is deleted");
    assert!(members(&app).is_empty(), "{:?}", members(&app));
    assert_eq!(app.session.undo.len(), undo + 1, "one undo step");
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(members(&app), bodies);
}

/// The box with a circle drawn in sketch `Hoop`, and the circle as a pick: a line no member can
/// be laid on.
fn hoop_app() -> (SolveApp, Sel) {
    let mut app = box_app();
    for (id, p) in [
        ("sketch.create", json!({"plane": "XY", "name": "Hoop"})),
        ("sketch.circle.center", json!({"center": [0, 0], "radius": 50})),
        ("sketch.finish", json!({})),
    ] {
        app.run(id, p).unwrap();
    }
    let hoop = sketch_id(&app, "Hoop");
    let circle = Sel::ExternalSketchCurve { sketch: hoop, id: app.session.doc.sketch(hoop).unwrap().curves[0].id.clone() };
    (app, circle)
}

/// `picks` made in the open dialog, as clicks make them.
fn pick_in(app: &mut SolveApp, picks: &[Sel]) {
    let mut d = app.dialog.take().unwrap();
    pick_all(app, &mut d, picks);
    app.dialog = Some(d);
}

/// A line refused in place of the waiting point gives the point back as it was picked, with its
/// reference: once the live preview of the path it made is in and fails, so a pick never waits for
/// a build on the UI thread. A valid pick after it is kept.
#[test]
fn a_refused_line_gives_the_waiting_point_back_with_its_reference() {
    let (mut app, circle) = hoop_app();
    let d = dialog_on(&mut app, &[]);
    app.dialog = Some(d);
    pick_in(&mut app, &[corner(0., 0., 0.), corner(0., 0., 400.)]);
    settle_preview(&mut app);
    // A reference other than the one the corner would be found as again.
    let given = json!({"vertex": [600.0, 0.0, 0.001]});
    let mut d = app.dialog.take().unwrap();
    super::pick_as(&app, &mut d, corner(600., 0., 0.), Some(given.clone()));
    pick(&app, &mut d, circle.clone());
    assert!(!d.error.as_deref().is_some_and(super::refused_pick), "{:?}", d.error);
    assert_eq!(path(&d).last(), Some(&circle), "taken until its preview is in");
    app.dialog = Some(d);
    settle_preview(&mut app);
    let d = app.dialog.as_ref().unwrap();
    assert!(d.error.as_deref().is_some_and(super::refused_pick), "{:?}", d.error);
    assert_eq!(path(d), [corner(0., 0., 0.), corner(0., 0., 400.), corner(600., 0., 0.)]);
    settle_preview(&mut app);
    pick_in(&mut app, &[corner(600., 0., 400.)]);
    settle_preview(&mut app);
    let d = app.dialog.clone().unwrap();
    assert!(d.error.is_none() && app.preview.error.is_none(), "{:?} {:?}", d.error, app.preview.error);
    assert_eq!(path(&d).len(), 4, "the valid pick is kept");
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(c[0].1["pairs"][1]["a"], given, "{}", c[0].1);
}

/// A valid pick is kept when the frame fails for a change made after it (a wall thicker than the
/// tube), before its preview is in: that preview's error is not the pick's.
#[test]
fn a_change_after_a_valid_pick_does_not_take_it_back() {
    let mut app = box_app();
    let d = dialog_on(&mut app, &[]);
    app.dialog = Some(d);
    pick_in(&mut app, &[corner(0., 0., 0.), corner(0., 0., 400.)]);
    let m = member(open(&mut app));
    let kinds = frame::profile_kinds();
    let k = &kinds[m.kind];
    let wall = k.required.iter().chain(k.optional).position(|n| *n == "wall").unwrap();
    m.dims[m.kind][wall] = "30".into();
    settle_preview(&mut app);
    let d = app.dialog.as_ref().unwrap();
    assert!(app.preview.error.is_some(), "the frame fails");
    assert!(!d.error.as_deref().is_some_and(super::refused_pick), "{:?}", d.error);
    assert_eq!(path(d), [corner(0., 0., 0.), corner(0., 0., 400.)]);
}

/// A failing pick's preview takes back only that pick: a pick made after it, before that preview
/// is in, stays, though the path it made fails too.
#[test]
fn a_preview_of_an_older_path_takes_no_newer_pick_back() {
    let (mut app, circle) = hoop_app();
    let d = dialog_on(&mut app, &[]);
    app.dialog = Some(d);
    pick_in(&mut app, std::slice::from_ref(&circle));
    crate::preview::update(&mut app, &egui::Context::default());
    assert!(app.preview.busy, "the circle's path is previewed");
    pick_in(&mut app, &[corner(0., 0., 0.), corner(0., 0., 400.)]);
    settle_preview(&mut app);
    let d = app.dialog.as_ref().unwrap();
    assert!(app.preview.error.is_some());
    assert!(!d.error.as_deref().is_some_and(super::refused_pick), "{:?}", d.error);
    assert_eq!(path(d), [circle, corner(0., 0., 0.), corner(0., 0., 400.)]);
}

/// In a design with a component placed away from its frame the preview is of the placed model,
/// and it still gives the dialog the centrelines to pick for Remove Tube.
#[test]
fn a_design_with_a_placed_component_still_previews_centrelines() {
    let mut app = box_app();
    let c = app.run("component.create", json!({"name": "Away", "grounded": false})).unwrap()["component"].as_u64().unwrap();
    let o = app.session.doc.occurrence_of(c).unwrap().id;
    app.run("occurrence.move", json!({"occurrence": o, "translate": [0, 0, 1000]})).unwrap();
    app.run("component.activate", json!({"component": 0})).unwrap();
    assert!(solidcraft_engine::frames::placed(&app.session));
    dialog_with(&mut app, &[corner(0., 0., 0.), corner(0., 0., 400.)]);
    assert_eq!(app.preview.centrelines.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["pair1"]);
}

/// While OK computes, the path holds: Ctrl+click and Remove Tube take nothing out.
#[test]
fn the_path_holds_while_ok_computes() {
    let mut app = box_app();
    let picks = [corner(0., 0., 0.), corner(0., 0., 400.)];
    dialog_with(&mut app, &picks);
    let (_finish, done) = std::sync::mpsc::channel();
    app.applying = Some(crate::dialogs::Applying {
        done,
        ready: None,
        seen: true,
        started: 0.0,
        cmds: Vec::new(),
        progress: Default::default(),
        quality: Default::default(),
    });
    assert!(!super::take_out(&mut app, &picks[1]));
    super::remove_tubes(&mut app, &["pair1".to_string()]);
    assert_eq!(path(app.dialog.as_ref().unwrap()), picks);
}

/// Remove Tube while the preview is computing (of the same path: picks go when the path changes)
/// still takes the picked tubes out, from the last finished preview's centrelines.
#[test]
fn remove_tube_while_the_preview_is_busy_still_removes_the_picked_tubes() {
    let mut app = box_app();
    dialog_with(&mut app, &[corner(0., 0., 0.), corner(0., 0., 400.), corner(600., 0., 0.), corner(600., 0., 400.)]);
    assert!(super::click_tube(&mut app, &centreline("pair1")));
    app.preview.busy = true;
    assert!(super::remove_picked(&mut app));
    assert_eq!(path(app.dialog.as_ref().unwrap()), [corner(600., 0., 0.), corner(600., 0., 400.)], "pair1's two points go");
}

/// The view's pick cache knows the centrelines it offers: they go when the preview starts again
/// and come back when it finishes, and Ghost Frame Members changes what a click goes through.
#[test]
fn the_pick_cache_follows_the_previews_centrelines_and_ghosting() {
    let mut app = box_app();
    let (a, b) = diagonal(&mut app);
    let proj = model_proj(&app);
    let middle = a + (b - a) * 0.5;
    let tube_hit = |app: &mut SolveApp| crate::viewport::pick_cached(app, &proj, middle).contains(&centreline("pair1"));
    assert!(tube_hit(&mut app));
    app.preview.busy = true;
    assert!(!tube_hit(&mut app), "no centreline while the preview computes");
    app.preview.busy = false;
    assert!(tube_hit(&mut app));
    let mut app = railed_box();
    ghosted_frame_dialog(&mut app);
    let proj = model_proj(&app);
    let first_face = |app: &mut SolveApp| {
        crate::viewport::pick_cached(app, &proj, egui::pos2(480.0, 300.0)).into_iter().find_map(|h| match h {
            crate::viewport::Hit::Face { body, .. } => Some(body),
            _ => None,
        })
    };
    assert_eq!(first_face(&mut app).as_deref(), Some("Box"), "ghosted, the click goes through the rail");
    member(open(&mut app)).ghost = false;
    assert_eq!(first_face(&mut app).as_deref(), Some("Rail"));
}

// ---------------------------------------------------------------------------------------------
// The path's picked list (#15705)

/// The box, and the Frame Member dialog open on it in a harness with the given path picks made
/// as clicks in the view make them.
fn path_harness(picks: impl FnOnce(&SolveApp) -> Vec<Sel>) -> crate::scenario::Harness {
    let mut h = tall_harness();
    for (id, p) in [
        ("sketch.create", json!({"plane": "XY", "name": "Base"})),
        ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [600, 400]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"distance": 400, "name": "Box", "body_name": "Box"})),
    ] {
        h.app.run(id, p).unwrap();
    }
    h.app.start("frame.member");
    let mut d = h.app.dialog.take().unwrap();
    pick_all(&h.app, &mut d, &picks(&h.app));
    h.app.dialog = Some(d);
    h.frames(2);
    h
}

/// The Base sketch's first line as the view picks it.
fn base_line(app: &SolveApp) -> Sel {
    let base = sketch_id(app, "Base");
    Sel::ExternalSketchCurve { sketch: base, id: app.session.doc.sketch(base).unwrap().curves[0].id.clone() }
}

/// The number of rows in the Path list, opened.
fn path_rows(h: &mut crate::scenario::Harness) -> usize {
    if h.app.dialog.as_ref().unwrap().listed != Some(0) {
        h.step(&json!({"click": {"handle": "dialog:list_toggle:Path"}})).unwrap();
        h.frames(2);
    }
    (0..8).take_while(|i| crate::scenario::handle_at(&format!("dialog:list:Path:{i}:remove")).is_some()).count()
}

fn drawn_texts(h: &crate::scenario::Harness) -> Vec<String> {
    h.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t.galley.text().to_owned()) } else { None }).collect()
}

/// A line and a pair of points: two rows, the line's and the pair's, which reads as its tube; the
/// chip counts the two.
#[test]
fn a_point_pair_is_one_path_row() {
    let mut h = path_harness(|app| vec![base_line(app), corner(0., 0., 0.), corner(0., 0., 400.)]);
    assert_eq!(path(h.app.dialog.as_ref().unwrap()).len(), 3);
    assert!(drawn_texts(&h).iter().any(|t| t == "2 selected"), "the line and the tube");
    assert_eq!(path_rows(&mut h), 2, "the line's row and the pair's");
    let texts = drawn_texts(&h);
    let tube = texts.iter().find(|t| t.starts_with("Tube 1: ")).unwrap_or_else(|| panic!("a Tube 1 row: {texts:?}"));
    assert_eq!(tube.matches(" → ").count(), 1, "{tube}");
}

/// A lone first point makes no row: the dialog asks for the second, and the view still draws the
/// point (it stays in the path). The second point makes the pair's row.
#[test]
fn a_lone_first_point_is_not_a_row_and_the_prompt_asks_for_the_second() {
    let mut h = path_harness(|app| vec![base_line(app), corner(0., 0., 0.)]);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.error.as_deref(), Some("Pick the second point"));
    assert!(path(d).contains(&corner(0., 0., 0.)), "the waiting point is still picked, so drawn");
    assert!(drawn_texts(&h).iter().any(|t| t == "1 selected"), "the line alone");
    assert_eq!(path_rows(&mut h), 1, "the line's row only");
    assert!(!drawn_texts(&h).iter().any(|t| t.starts_with("Tube")));
    let mut d = h.app.dialog.take().unwrap();
    pick(&h.app, &mut d, corner(0., 0., 400.));
    h.app.dialog = Some(d);
    h.frames(2);
    assert_eq!(h.app.dialog.as_ref().unwrap().error, None);
    assert_eq!(path_rows(&mut h), 2);
}

/// A lone first point is no row yet: the Path chip stays the plain "Select" it is with nothing
/// picked, never a filled "0 selected" (the prompt asks for the second point).
#[test]
fn a_lone_first_point_leaves_the_path_chip_unfilled() {
    let empty = drawn_texts(&path_harness(|_| Vec::new()));
    let h = path_harness(|_| vec![corner(0., 0., 0.)]);
    assert_eq!(h.app.dialog.as_ref().unwrap().error.as_deref(), Some("Pick the second point"));
    let texts = drawn_texts(&h);
    assert!(!texts.iter().any(|t| t.ends_with("selected")), "{texts:?}");
    let selects = |t: &[String]| t.iter().filter(|t| *t == "Select").count();
    assert_eq!(selects(&texts), selects(&empty), "{texts:?} vs {empty:?}");
}

/// p0, p1, p1, p2 (two pairs sharing p1): two rows. Removing the second pair's row takes out both
/// its points, and the first pair keeps its points, references and id.
#[test]
fn removing_a_pair_row_removes_both_points() {
    let mut h = crate::scenario::Harness::new();
    let rail = json!({"a": vertex(0., 0., 0.), "b": vertex(0., 0., 400.)});
    let top = json!({"a": vertex(0., 0., 400.), "b": vertex(600., 0., 400.)});
    for (id, p) in [
        ("sketch.create", json!({"plane": "XY", "name": "Base"})),
        ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [600, 400]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"distance": 400, "name": "Box", "body_name": "Box"})),
        ("frame.member", json!({"profile": tube(), "pairs": [rail, top]})),
    ] {
        h.app.run(id, p).unwrap();
    }
    let f = h.app.session.doc.features.last().unwrap().id;
    let stored = match &h.app.session.doc.feature(f).unwrap().kind {
        FeatureKind::FrameMember { pairs, .. } => serde_json::to_value(pairs).unwrap(),
        _ => panic!(),
    };
    h.app.dialog = Some(edit_dialog(&h.app, f, None).unwrap());
    h.frames(2);
    let (p0, p1, p2) = (corner(0., 0., 0.), corner(0., 0., 400.), corner(600., 0., 400.));
    assert_eq!(path(h.app.dialog.as_ref().unwrap()), [p0.clone(), p1.clone(), p1.clone(), p2]);
    let m = member(h.app.dialog.as_mut().unwrap());
    let (refs, ids) = (m.refs.clone(), m.pair_ids.clone());
    assert_eq!(ids[1].as_deref(), Some("pair1"));
    assert_eq!(path_rows(&mut h), 2, "a row for each pair");
    h.step(&json!({"click": {"handle": "dialog:list:Path:1:remove"}})).unwrap();
    h.frames(2);
    let d = h.app.dialog.as_mut().unwrap();
    assert_eq!(path(d), [p0, p1], "both of the second pair's points go");
    assert_eq!(d.error, None, "nothing waits");
    let m = member(d);
    assert_eq!(m.refs, refs[..2]);
    assert_eq!(m.pair_ids, ids[..2]);
    let c = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(c[0].1["params"]["pairs"], json!([stored[0]]), "the first pair is intact, id and references");
}

/// The Frame sketch's point at (x, y) (not the sketch origin).
fn point_at(app: &SolveApp, x: f64, y: f64) -> String {
    let sk = app.session.doc.sketch(sketch_id(app, "Frame")).unwrap();
    sk.points.iter().find(|p| p.id != "origin" && (p.pos.x - x).abs() < 1e-6 && (p.pos.y - y).abs() < 1e-6).unwrap().id.clone()
}

/// The Frame sketch's lines with an end at (x, y), in the order they were drawn.
fn lines_at(app: &SolveApp, x: f64, y: f64) -> Vec<String> {
    let sk = app.session.doc.sketch(sketch_id(app, "Frame")).unwrap();
    let at = |i: usize| sk.points.get(i).is_some_and(|p| (p.pos.x - x).abs() < 1e-6 && (p.pos.y - y).abs() < 1e-6);
    sk.curves.iter().filter(|c| c.kind.ends().is_some_and(|(a, b)| at(a) || at(b))).map(|c| c.id.clone()).collect()
}

/// Corner Type and Flip reach the command; None writes neither, and a Mitre, which has no Flip,
/// no flip.
#[test]
fn corner_type_and_flip_go_into_the_command() {
    let mut app = frame_app();
    let lines = frame_lines(&app);
    let mut d = dialog_on(&mut app, &lines);
    member(&mut d).corner = corner_type("none");
    let p = &apply_commands(&app, &d).unwrap()[0].1;
    assert!(p.get("corner").is_none() && p.get("flip").is_none() && p.get("corners").is_none(), "{p}");
    let m = member(&mut d);
    m.corner = corner_type("butt");
    m.flip = true;
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!((&c[0].1["corner"], &c[0].1["flip"]), (&json!("butt"), &json!(true)), "{}", c[0].1);
    member(&mut d).corner = corner_type("mitre");
    let p = &apply_commands(&app, &d).unwrap()[0].1;
    assert!(p["corner"] == "mitre" && p.get("flip").is_none(), "{p}");
    run_all(&mut app, c);
    assert_eq!(body_names(&app).len(), 4);
}

/// A corner point picked into Corner Overrides is saved by the two lines that end there, with its
/// own type: a new pick takes the feature's type, unflipped.
#[test]
fn a_picked_corner_point_becomes_an_override() {
    let mut app = frame_app();
    let lines = frame_lines(&app);
    let frame = sketch_id(&app, "Frame");
    let mut d = dialog_on(&mut app, &lines);
    member(&mut d).corner = corner_type("butt");
    let corner = Sel::ExternalSketchPoint { sketch: frame, id: point_at(&app, 0.0, 0.0) };
    d.active = 2;
    d.pick(&app.session, corner.clone());
    assert_eq!(d.inputs[2].items, std::slice::from_ref(&corner), "{:?}", d.error);
    let members = lines_at(&app, 0.0, 0.0);
    assert_eq!(members.len(), 2);
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(c[0].1["corners"], json!([{"members": members, "kind": "butt", "flip": false}]));
    member(&mut d).overrides = vec![Override::new(corner, corner_type("mitre"))];
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(c[0].1["corners"], json!([{"members": members, "kind": "mitre", "flip": false}]), "a Mitre pair: today's order");
    run_all(&mut app, c);
    assert_eq!(body_names(&app).len(), 4);
}

/// A point where no two members end alone (the foot of a T, a point on a line's middle) is not
/// taken, and the dialog says why.
#[test]
fn a_point_that_is_no_corner_is_refused_at_the_pick() {
    let mut app = app_with(&[
        ("sketch.create", json!({"plane": "XY", "name": "Frame"})),
        ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [600, 400]})),
        ("sketch.line", json!({"points": [[300, 0], [300, 400]], "ids": ["post"]})),
        ("sketch.point", json!({"point": [0, 200], "id": "middle"})),
        ("sketch.finish", json!({})),
    ]);
    let frame = sketch_id(&app, "Frame");
    let lines = frame_lines(&app);
    let mut d = dialog_on(&mut app, &lines);
    d.active = 2;
    for id in [point_at(&app, 300.0, 0.0), "middle".to_string()] {
        d.pick(&app.session, Sel::ExternalSketchPoint { sketch: frame, id: id.clone() });
        assert!(d.inputs[2].items.is_empty(), "{id}");
        let e = d.error.clone().unwrap_or_default();
        assert!(e.contains("members end"), "{id}: {e}");
    }
    let corner = Sel::ExternalSketchPoint { sketch: frame, id: point_at(&app, 600.0, 400.0) };
    d.pick(&app.session, corner.clone());
    assert_eq!((d.inputs[2].items.as_slice(), d.error.as_deref()), ([corner].as_slice(), None));
}

/// Edit Feature brings back Corner Type, Flip and each override, the override as the point of its
/// corner.
#[test]
fn an_edit_shows_the_corner_settings_and_overrides() {
    let mut app = frame_app();
    let members = lines_at(&app, 0.0, 0.0);
    let corners = json!([{"members": members, "corner": "mitre", "flip": false}]);
    app.run("frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "butt", "flip": true, "corners": corners})).unwrap();
    let f = app.session.doc.features.last().unwrap().id;
    let mut e = edit_dialog(&app, f, None).unwrap();
    let frame = sketch_id(&app, "Frame");
    let [Sel::ExternalSketchPoint { sketch, id }] = e.inputs[2].items.as_slice() else { panic!("{:?}", e.inputs[2].items) };
    let sk = app.session.doc.sketch(frame).unwrap();
    assert_eq!((*sketch, sk.points[sk.point_index(id).unwrap()].pos), (frame, cad_values::Vec2::new(0.0, 0.0)));
    assert!(e.extra.get("corners").is_none());
    let m = member(&mut e);
    assert_eq!((CORNER_TYPES[m.corner].0, m.flip), ("butt", true));
    assert_eq!(m.overrides.iter().map(|o| (CORNER_TYPES[o.corner].0, o.flip)).collect::<Vec<_>>(), [("mitre", false)]);
    let c = apply_commands(&app, &e).unwrap();
    assert_eq!(c[0].1["params"]["corners"], json!([{"members": saved_orders(&app, f)[0], "kind": "mitre"}]), "as saved: {}", c[0].1);
}

/// A harness window tall enough for the whole Frame Member card with its corner rows: in the
/// default one the card scrolls, and its OK and Cancel lie over the last rows.
fn tall_harness() -> crate::scenario::Harness {
    let mut h = crate::scenario::Harness::new();
    h.call("ui.resize", json!({"width": 1600, "height": 1400}));
    h.app.home.open = false;
    h
}

/// An override whose two lines no longer meet still opens for editing: it is kept, listed as a
/// Missing corner, and its row's bin removes it.
#[test]
fn an_edit_opens_with_an_override_whose_corner_has_gone() {
    let mut h = tall_harness();
    for (id, p) in frame_commands() {
        h.app.run(id, p).unwrap();
    }
    h.app.run("frame.member", json!({"sketch": "Frame", "profile": tube()})).unwrap();
    let lines = frame_lines(&h.app);
    let f = h.app.session.doc.features.last().unwrap().id;
    // The opposite sides of the rectangle never meet, as two lines a dimension edit moved apart.
    let gone = json!([{"members": [lines[0], lines[2]], "corner": "butt", "flip": true}]);
    let doc = std::sync::Arc::make_mut(&mut h.app.session.doc);
    let FeatureKind::FrameMember { corners, .. } = &mut doc.feature_mut(f).unwrap().kind else { panic!() };
    *corners = serde_json::from_value(gone.clone()).unwrap();
    let e = edit_dialog(&h.app, f, None).unwrap();
    assert!(e.inputs[2].items.is_empty());
    let gone = saved(&gone);
    assert_eq!(e.extra.get("corners"), Some(&gone));
    // OK keeps it (the feature then says the override is not at a corner).
    assert_eq!(apply_commands(&h.app, &e).unwrap()[0].1["params"]["corners"], gone);
    h.app.dialog = Some(e);
    h.frames(2);
    let bin = "dialog:button:Corner 1:×";
    assert!(crate::scenario::rect_of(bin).is_some(), "the missing corner has a row with a bin");
    h.step(&json!({"click": {"handle": bin}})).unwrap();
    h.frames(1);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(d.extra.get("corners").is_none());
    assert!(apply_commands(&h.app, d).unwrap()[0].1["params"].get("corners").is_none());
}

/// An X brace's diagonals cross where no sketch point is, so the edit can't show their override as
/// a picked point: it is kept, and its row reads Crossing (it still applies), not Missing corner.
#[test]
fn an_edit_shows_a_kept_crossing_override_as_a_crossing() {
    let mut h = tall_harness();
    for (id, p) in [
        ("sketch.create", json!({"plane": "XY", "name": "Frame"})),
        ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [600, 400]})),
        ("sketch.line", json!({"points": [[0, 0], [600, 400]], "ids": ["d1"]})),
        ("sketch.line", json!({"points": [[0, 400], [600, 0]], "ids": ["d2"]})),
        ("sketch.finish", json!({})),
    ] {
        h.app.run(id, p).unwrap();
    }
    let over = json!([{"members": ["d1", "d2"], "kind": "auto", "flip": true}]);
    h.app.run("frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "auto", "corners": over})).unwrap();
    let f = h.app.session.doc.features.last().unwrap().id;
    let e = edit_dialog(&h.app, f, None).unwrap();
    assert!(e.inputs[2].items.is_empty());
    // Saved as the order Flip gave: d2 stays whole.
    assert_eq!(e.extra.get("corners").and_then(|c| c[0].get("members")), Some(&json!([{"line": "d2"}, {"line": "d1"}])));
    h.app.dialog = Some(e);
    h.frames(2);
    let texts = drawn_texts(&h);
    assert!(texts.iter().any(|t| t == "Crossing") && !texts.iter().any(|t| t == "Missing corner"), "{texts:?}");
}

/// An override of a corner where a point-to-point member ends (#15705) can't show as a picked
/// sketch point: an edit keeps it as it is, its row says its type, and OK sends it back.
#[test]
fn an_edit_keeps_an_override_of_a_pair_members_corner() {
    let mut app = frame_app();
    // The bottom line, and a tube up the right side between its two corner points: they meet at (600, 0).
    let bottom = lines_at(&app, 0.0, 0.0).into_iter().find(|l| lines_at(&app, 600.0, 0.0).contains(l)).unwrap();
    let (a, b) = (point_at(&app, 600.0, 0.0), point_at(&app, 600.0, 400.0));
    let over = json!([{"members": [bottom, "pair1"], "corner": "mitre", "flip": false}]);
    app.run(
        "frame.member",
        json!({"sketch": "Frame", "lines": [bottom], "profile": tube(), "corners": over,
               "pairs": [{"a": {"sketch": "Frame", "point": a}, "b": {"sketch": "Frame", "point": b}}]}),
    )
    .unwrap();
    let f = app.session.doc.features.last().unwrap().id;
    let e = edit_dialog(&app, f, None).unwrap();
    assert!(e.inputs[2].items.is_empty());
    let over = saved(&over);
    assert_eq!(e.extra.get("corners"), Some(&over));
    assert_eq!(kept_corner_text(&over[0], false), "Mitre");
    assert_eq!(kept_corner_text(&json!({"members": [bottom, "l9"], "corner": "mitre"}), false), "Missing corner");
    assert_eq!(apply_commands(&app, &e).unwrap()[0].1["params"]["corners"], over);
}

/// Remove Tube drops the corner overrides naming the tube taken out, as `frame.remove_member` does: one kept
/// from the edited feature (the bottom line and pair1), and a picked row (the brace's corner when the brace goes).
#[test]
fn remove_tube_drops_the_overrides_naming_it() {
    let mut app = frame_app();
    let bottom = lines_at(&app, 0.0, 0.0).into_iter().find(|l| lines_at(&app, 600.0, 0.0).contains(l)).unwrap();
    let (a, b) = (point_at(&app, 600.0, 0.0), point_at(&app, 600.0, 400.0));
    let over = json!([{"members": [bottom, "pair1"], "corner": "mitre", "flip": false}]);
    app.run(
        "frame.member",
        json!({"sketch": "Frame", "lines": [bottom], "profile": tube(), "corners": over,
               "pairs": [{"a": {"sketch": "Frame", "point": a}, "b": {"sketch": "Frame", "point": b}}]}),
    )
    .unwrap();
    let f = app.session.doc.features.last().unwrap().id;
    app.edit_feature(f);
    settle_preview(&mut app);
    super::remove_tubes(&mut app, &["pair1".to_string()]);
    let d = app.dialog.clone().unwrap();
    let c = apply_commands(&app, &d).unwrap();
    assert!(c[0].1["params"].get("corners").is_none(), "{}", c[0].1);
    crate::dialogs::run_dialog(&mut app, &d).unwrap();
    // A picked row: the three-tube corner at (0, 0) goes with the brace.
    let mut app = braced_app();
    let corners = json!([{"members": lines_at(&app, 0.0, 0.0), "corner": "auto", "flip": true}]);
    app.run("frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "auto", "corners": corners})).unwrap();
    let f = app.session.doc.features.last().unwrap().id;
    app.edit_feature(f);
    settle_preview(&mut app);
    assert_eq!(open(&mut app).inputs[2].items.len(), 1);
    super::remove_tubes(&mut app, &["brace".to_string()]);
    let d = app.dialog.clone().unwrap();
    assert!(d.inputs[2].items.is_empty(), "{:?}", d.inputs[2].items);
    let c = apply_commands(&app, &d).unwrap();
    assert!(c[0].1["params"].get("corners").is_none(), "{}", c[0].1);
    crate::dialogs::run_dialog(&mut app, &d).unwrap();
}

/// A new Frame Member starts on None (members left overlapping, the command's own default) with Fit
/// Ends to Earlier Frames ticked, unflipped, with no overrides, even after one made with Butt; its
/// command sends no corner, and under None no fit_ends.
#[test]
fn a_new_frame_member_starts_on_none_with_fit_ends() {
    let mut app = frame_app();
    let lines = frame_lines(&app);
    let mut d = dialog_on(&mut app, &lines);
    assert_eq!(d.inputs[2].label, "Corner Overrides");
    let m = member(&mut d);
    assert_eq!((CORNER_TYPES[m.corner].0, m.flip, m.fit_ends, m.overrides.len()), ("none", false, true, 0));
    let p = &apply_commands(&app, &d).unwrap()[0].1;
    assert!(p.get("corner").is_none() && p.get("fit_ends").is_none(), "{p}");
    assert!(p.get("flip").is_none() && p.get("corners").is_none(), "{p}");
    member(&mut d).corner = corner_type("butt");
    let c = apply_commands(&app, &d).unwrap();
    run_all(&mut app, c);
    app.dialog = None;
    let mut d = dialog_on(&mut app, &lines);
    assert_eq!(CORNER_TYPES[member(&mut d).corner].0, "none");
}

/// Fit Ends to Earlier Frames unticked writes nothing, and under None, ticked or not, neither.
#[test]
fn fit_ends_unticked_writes_nothing() {
    let mut app = frame_app();
    let lines = frame_lines(&app);
    let mut d = dialog_on(&mut app, &lines);
    member(&mut d).corner = corner_type("auto");
    member(&mut d).fit_ends = false;
    let p = &apply_commands(&app, &d).unwrap()[0].1;
    assert!(p["corner"] == "auto" && p.get("fit_ends").is_none(), "{p}");
    let m = member(&mut d);
    (m.fit_ends, m.corner) = (true, corner_type("none"));
    let p = &apply_commands(&app, &d).unwrap()[0].1;
    assert!(p.get("corner").is_none() && p.get("fit_ends").is_none(), "{p}");
    member(&mut d).corner = corner_type("mitre");
    assert_eq!(apply_commands(&app, &d).unwrap()[0].1["fit_ends"], json!(true));
}

/// Flip is hidden under Auto (it has no one corner to act on) and shows under Butt; Fit Ends to
/// Earlier Frames shows under every type but None.
#[test]
fn flip_is_hidden_under_auto() {
    let mut h = tall_harness();
    for (id, p) in frame_commands() {
        h.app.run(id, p).unwrap();
    }
    let lines = frame_lines(&h.app);
    h.app.session.selection = lines.iter().map(|id| Sel::SketchCurve { id: id.clone(), sketch: None }).collect();
    h.app.start("frame.member");
    h.frames(2);
    member(h.app.dialog.as_mut().unwrap()).corner = corner_type("auto");
    h.frames(2);
    assert!(h.widgets("Flip").is_empty(), "no Flip under Auto");
    assert!(h.widget("Fit Ends to Earlier Frames").is_some());
    member(h.app.dialog.as_mut().unwrap()).corner = corner_type("butt");
    h.frames(2);
    assert!(!h.widgets("Flip").is_empty(), "Flip under Butt");
    member(h.app.dialog.as_mut().unwrap()).corner = corner_type("none");
    h.frames(2);
    assert!(h.widget("Fit Ends to Earlier Frames").is_none(), "nothing to fit under None");
}

/// Under an Auto frame an override row's Type lists Auto (a new pick starts on it), and its Flip
/// is enabled and saved. On a frame of another type, Auto isn't offered, and an Auto override
/// reads and saves as the frame's type (it builds as that type, spec A6).
#[test]
fn override_rows_offer_auto_and_flip_it() {
    let names = |c: &[(&str, &str)]| c.iter().map(|c| c.0.to_string()).collect::<Vec<_>>();
    assert_eq!(names(override_choices(corner_type("auto"))), names(&CORNER_TYPES));
    assert_eq!(names(override_choices(corner_type("mitre"))), ["none", "mitre", "butt"]);
    let (mut h, _) = overrides_dialog("auto");
    assert!(h.widget_near("Auto", "Corner 1").is_some());
    assert!(corner_nodes(&h, 1).any(|node| node.label() == Some("Flip") && !node.is_disabled()));
    member(h.app.dialog.as_mut().unwrap()).overrides[0].flip = true;
    let c = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!((&c[0].1["corners"][0]["kind"], &c[0].1["corners"][0]["flip"]), (&json!("auto"), &json!(true)), "{}", c[0].1);
    member(h.app.dialog.as_mut().unwrap()).corner = corner_type("mitre");
    h.frames(2);
    assert!(h.widget_near("Mitre", "Corner 1").is_some());
    let c = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!((&c[0].1["corners"][0]["kind"], c[0].1["corners"][0].get("flip")), (&json!("mitre"), Some(&json!(false))), "{}", c[0].1);
    // Back on Auto, the row is Auto again.
    member(h.app.dialog.as_mut().unwrap()).corner = corner_type("auto");
    let c = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(c[0].1["corners"][0]["kind"], json!("auto"));
}

/// The 600 × 400 rectangle with a brace `brace` from corner to corner: three lines end at (0, 0)
/// and at (600, 400).
fn braced_app() -> SolveApp {
    app_with(&[
        ("sketch.create", json!({"plane": "XY", "name": "Frame"})),
        ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [600, 400]})),
        ("sketch.line", json!({"points": [[0, 0], [600, 400]], "ids": ["brace"]})),
        ("sketch.finish", json!({})),
    ])
}

/// Under Auto, a point where three lines end is a corner to override, saved by all three; under
/// Mitre the same pick is refused, as stage 1 refuses it.
#[test]
fn under_auto_a_three_tube_point_is_an_override() {
    let mut app = braced_app();
    let frame = sketch_id(&app, "Frame");
    let lines = frame_lines(&app);
    let corner = Sel::ExternalSketchPoint { sketch: frame, id: point_at(&app, 0.0, 0.0) };
    let members = lines_at(&app, 0.0, 0.0);
    assert_eq!(members.len(), 3, "{members:?}");
    let mut d = dialog_on(&mut app, &lines);
    member(&mut d).corner = corner_type("auto");
    d.active = 2;
    d.pick(&app.session, corner.clone());
    assert_eq!(d.inputs[2].items, std::slice::from_ref(&corner), "{:?}", d.error);
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(c[0].1["corners"], json!([{"members": members, "kind": "auto", "flip": false}]), "{}", c[0].1);
    let mut d = dialog_on(&mut app, &lines);
    member(&mut d).corner = corner_type("mitre");
    d.active = 2;
    d.pick(&app.session, corner);
    assert!(d.inputs[2].items.is_empty());
    let e = d.error.clone().unwrap_or_default();
    assert!(e.contains("exactly two members end"), "{e}");
}

/// Under Auto, a corner picked where a point-to-point member ends too is saved with that pair's id, as
/// the build counts every member ending there (ruling A16), and the feature builds. An edit that adds a
/// pair names it by the id the command gives it.
#[test]
fn an_auto_override_names_the_pairs_ending_at_its_corner() {
    let mut app = app_with(&[
        ("sketch.create", json!({"plane": "XY", "name": "Frame"})),
        ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [600, 400]})),
        ("sketch.point", json!({"point": [300, 200], "id": "mid"})),
        ("sketch.finish", json!({})),
    ]);
    let frame = sketch_id(&app, "Frame");
    let lines = frame_lines(&app);
    let at = |app: &SolveApp, x: f64, y: f64| Sel::SketchPoint { id: format!("{frame}:{}", point_at(app, x, y)) };
    let mid = Sel::SketchPoint { id: format!("{frame}:mid") };
    let mut d = dialog_on(&mut app, &lines);
    member(&mut d).corner = corner_type("auto");
    d.active = 0;
    pick_all(&app, &mut d, &[at(&app, 0.0, 0.0), mid.clone()]);
    assert_eq!((path(&d).len(), d.error.as_deref()), (6, None));
    d.active = 2;
    d.pick(&app.session, Sel::ExternalSketchPoint { sketch: frame, id: point_at(&app, 0.0, 0.0) });
    let c = apply_commands(&app, &d).unwrap();
    let mut members = lines_at(&app, 0.0, 0.0);
    members.push("pair1".into());
    assert_eq!(c[0].1["corners"], json!([{"members": members, "kind": "auto", "flip": false}]), "{}", c[0].1);
    run_all(&mut app, c);
    let f = app.session.doc.features.last().unwrap().id;
    // The edit adds a second pair from (600, 400): its id is pair2.
    let mut e = edit_dialog(&app, f, None).unwrap();
    e.active = 0;
    pick_all(&app, &mut e, &[at(&app, 600.0, 400.0), mid]);
    e.active = 2;
    e.pick(&app.session, Sel::ExternalSketchPoint { sketch: frame, id: point_at(&app, 600.0, 400.0) });
    let c = apply_commands(&app, &e).unwrap();
    let mut far = lines_at(&app, 600.0, 400.0);
    far.push("pair2".into());
    let corners = c[0].1["params"]["corners"].as_array().cloned().unwrap_or_default();
    assert!(corners.iter().any(|o| o["members"] == json!(far)), "{}", c[0].1);
    run_all(&mut app, c);
    assert_eq!(body_names(&app).len(), 6);
}

/// Edit Feature brings back Auto, Fit Ends to Earlier Frames and a three-tube override as the point
/// of its corner, and OK sends them back as they were. An override that names only two of the
/// three is no longer that corner: it is kept as a Missing corner.
#[test]
fn an_edit_shows_a_three_tube_override() {
    let mut app = braced_app();
    let members = lines_at(&app, 0.0, 0.0);
    let corners = json!([{"members": members, "corner": "auto", "flip": true}]);
    app.run("frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "auto", "fit_ends": true, "corners": corners})).unwrap();
    let f = app.session.doc.features.last().unwrap().id;
    let mut e = edit_dialog(&app, f, None).unwrap();
    let frame = sketch_id(&app, "Frame");
    let [Sel::ExternalSketchPoint { sketch, id }] = e.inputs[2].items.as_slice() else { panic!("{:?} {:?}", e.inputs[2].items, e.extra) };
    let sk = app.session.doc.sketch(frame).unwrap();
    assert_eq!((*sketch, sk.points[sk.point_index(id).unwrap()].pos), (frame, cad_values::Vec2::new(0.0, 0.0)));
    assert!(e.extra.get("corners").is_none());
    let m = member(&mut e);
    assert_eq!((CORNER_TYPES[m.corner].0, m.fit_ends), ("auto", true));
    assert_eq!(m.overrides.iter().map(|o| (CORNER_TYPES[o.corner].0, o.flip)).collect::<Vec<_>>(), [("auto", true)]);
    let p = &apply_commands(&app, &e).unwrap()[0].1["params"];
    let kept = json!([{"members": saved_orders(&app, f)[0], "kind": "auto"}]);
    assert_eq!((&p["corner"], &p["fit_ends"], &p["corners"]), (&json!("auto"), &json!(true), &kept), "as saved: {p}");
    // Two of the three: the set of tubes there changed, so it no longer matches.
    let two = json!([{"members": members[..2], "corner": "auto", "flip": false}]);
    let doc = std::sync::Arc::make_mut(&mut app.session.doc);
    let FeatureKind::FrameMember { corners, .. } = &mut doc.feature_mut(f).unwrap().kind else { panic!() };
    *corners = serde_json::from_value(two.clone()).unwrap();
    let e = edit_dialog(&app, f, None).unwrap();
    assert!(e.inputs[2].items.is_empty(), "{:?}", e.inputs[2].items);
    assert_eq!(e.extra.get("corners"), Some(&saved(&two)));
}

/// Corner overrides as a design saves them (#17854: `{members: [{line}], kind}`, an old `flip` dropped).
fn saved(corners: &Value) -> Value {
    serde_json::to_value(serde_json::from_value::<Vec<solidcraft_engine::doc::frame::CornerOverride>>(corners.clone()).unwrap()).unwrap()
}

/// The Gap fields on the row under the one at height `y`: whether each is greyed.
fn gaps_under(h: &crate::scenario::Harness, y: f64) -> Vec<bool> {
    let tree = h.output.accesskit_update.as_ref().unwrap();
    let row = f64::from(solidcraft_theme::Tokens::get().control_height);
    tree.nodes
        .iter()
        .filter(|(_, n)| n.role() == egui::accesskit::Role::TextInput && n.label() == Some("Gap"))
        .filter(|(_, n)| n.bounds().is_some_and(|b| (2.0..1.5 * row).contains(&(f64::midpoint(b.y0, b.y1) - y))))
        .map(|(_, n)| n.is_disabled())
        .collect()
}

/// The frame's own Coped box: the topmost box labelled Coped, as the Corner Overrides rows (each with a Coped of its
/// own) come under the frame's rows. Its centre, and whether it is greyed.
fn frame_coped(h: &crate::scenario::Harness) -> ([f64; 2], bool) {
    let tree = h.output.accesskit_update.as_ref().unwrap();
    let mut boxes: Vec<_> = tree
        .nodes
        .iter()
        .filter(|(_, n)| n.role() == egui::accesskit::Role::CheckBox && n.label() == Some("Coped"))
        .filter_map(|(_, n)| Some((n.bounds()?, n.is_disabled())))
        .collect();
    boxes.sort_by(|a, b| a.0.y0.total_cmp(&b.0.y0));
    let (b, disabled) = *boxes.first().unwrap_or_else(|| panic!("no Coped box"));
    ([f64::midpoint(b.x0, b.x1), f64::midpoint(b.y0, b.y1)], disabled)
}

/// Gap (#17854) is a row of its own under Fit Ends and Coped: typed, it goes into the command as `gap`; 0 or empty
/// sends nothing; under None it is greyed and sends nothing. An edit brings it back.
#[test]
fn the_gap_field_is_sent() {
    let (mut h, _) = overrides_dialog("butt");
    let ([_, cy], _) = frame_coped(&h);
    assert_eq!(gaps_under(&h, cy), [false], "one enabled Gap under Coped");
    let sent = |h: &crate::scenario::Harness| apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1.get("gap").cloned();
    assert_eq!(sent(&h), None, "Gap starts empty: nothing sent");
    for (typed, expected) in [("3 mm", Some(json!("3 mm"))), ("0", None), ("0 mm", None), ("", None)] {
        member(h.app.dialog.as_mut().unwrap()).gap = typed.into();
        assert_eq!(sent(&h), expected, "Gap {typed:?}");
    }
    member(h.app.dialog.as_mut().unwrap()).gap = "3 mm".into();
    member(h.app.dialog.as_mut().unwrap()).corner = corner_type("none");
    h.frames(2);
    let ([_, cy], _) = frame_coped(&h);
    assert_eq!(gaps_under(&h, cy), [true], "Gap is greyed under None");
    assert_eq!(sent(&h), None, "under None no gap is sent");
    member(h.app.dialog.as_mut().unwrap()).corner = corner_type("butt");
    let c = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    h.app.dialog = None;
    run_all(&mut h.app, c);
    let f = h.app.session.doc.features.last().unwrap().id;
    let mut e = edit_dialog(&h.app, f, None).unwrap();
    assert_eq!(member(&mut e).gap, "3 mm");
}

/// Each Corner Overrides row has a Gap row of its own under it (empty: the frame's): a row sends its `kind` and its
/// gap, a Mitre row (Flip greyed) `flip` false, a Butt row its own. A kept override of tubes that overlap has no Gap.
#[test]
fn an_override_row_sends_its_gap_and_kind() {
    let (mut h, _) = overrides_dialog("butt");
    for n in [1, 2] {
        assert!(
            corner_nodes(&h, n).any(|node| node.label() == Some("Gap") && node.role() == egui::accesskit::Role::TextInput && !node.is_disabled())
        );
    }
    let m = member(h.app.dialog.as_mut().unwrap());
    m.overrides[0].corner = corner_type("mitre");
    m.overrides[0].gap = "2 mm".into();
    let c = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let members = lines_at(&h.app, 0.0, 0.0);
    assert_eq!(c[0].1["corners"][0], json!({"members": members, "kind": "mitre", "flip": false, "gap": "2 mm"}), "{}", c[0].1);
    assert_eq!(c[0].1["corners"][1], json!({"members": lines_at(&h.app, 600.0, 400.0), "kind": "butt", "flip": false}), "{}", c[0].1);
    h.app.dialog = None;
    run_all(&mut h.app, c);
    let f = h.app.session.doc.features.last().unwrap().id;
    let mut e = edit_dialog(&h.app, f, None).unwrap();
    assert_eq!(member(&mut e).overrides.iter().map(|o| o.gap.as_str()).collect::<Vec<_>>(), ["2 mm", ""]);

    // A post whose foot stops 15 mm short of the bottom rail: its tube overlaps the rail's.
    let mut h = tall_harness();
    for (id, p) in [
        ("sketch.create", json!({"plane": "XY", "name": "Frame"})),
        ("sketch.line", json!({"points": [[0, 0], [600, 0]], "ids": ["rail"]})),
        ("sketch.line", json!({"points": [[300, 15], [300, 300]], "ids": ["post"]})),
        ("sketch.finish", json!({})),
    ] {
        h.app.run(id, p).unwrap();
    }
    let over = json!([{"members": ["rail", "post"], "kind": "auto"}]);
    h.app.run("frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "auto", "corners": over})).unwrap();
    let f = h.app.session.doc.features.last().unwrap().id;
    let e = edit_dialog(&h.app, f, None).unwrap();
    assert!(e.inputs[2].items.is_empty() && e.extra.get("corners").is_some(), "kept: {:?}", e.extra);
    h.app.dialog = Some(e);
    h.frames(2);
    let [_, y] = h.widget("Corner 1").unwrap();
    assert!(gaps_under(&h, y).is_empty(), "the overlap row has no Gap");
}

/// A Corner Overrides row's Coped copes that one butt: a row with a Coped of its own sends it, even one equal to
/// the frame's (a design saved so keeps that corner as it is when the frame's Coped changes), a row left alone sends
/// nothing and follows the frame, and Edit Feature shows each again.
#[test]
fn an_override_row_copes_its_own_butt() {
    let (mut h, _) = overrides_dialog("butt");
    let m = member(h.app.dialog.as_mut().unwrap());
    assert!(!m.coped);
    m.overrides[0].coped = Some(true);
    m.overrides[1].coped = Some(false);
    let c = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(c[0].1["corners"][0]["coped"], json!(true), "{}", c[0].1);
    assert_eq!(c[0].1["corners"][1]["coped"], json!(false), "its own, though the frame's too: {}", c[0].1);
    h.app.dialog = None;
    run_all(&mut h.app, c);
    let f = h.app.session.doc.features.last().unwrap().id;
    let FeatureKind::FrameMember { corners, .. } = &h.app.session.doc.feature(f).unwrap().kind else { panic!() };
    assert_eq!(corners.iter().map(|c| c.coped).collect::<Vec<_>>(), [Some(true), Some(false)]);
    let mut e = edit_dialog(&h.app, f, None).unwrap();
    assert_eq!(member(&mut e).overrides.iter().map(|o| o.coped).collect::<Vec<_>>(), [Some(true), Some(false)]);
}

/// A corner's Coped ticked on a frame that isn't coped is its own; ticked off again it is the frame's once more, so
/// it follows the frame when the frame's Coped is ticked, and OK sends no Coped for it.
#[test]
fn a_corner_ticked_back_to_the_frames_coped_follows_the_frame() {
    let (mut h, _) = overrides_dialog("butt");
    // Taller than `tall_harness`: below the Section Source rows, Corner 1's Coped box sits under the
    // bottom bar of a 1400 px window, where a click doesn't reach it.
    h.call("ui.resize", json!({"width": 1600, "height": 1800}));
    // One corner, so its card is in the window.
    h.app.dialog.as_mut().unwrap().inputs[2].items.truncate(1);
    h.frames(2);
    let ([x, y], _) = frame_coped(&h);
    let corner = |h: &crate::scenario::Harness| {
        let [_, card] = h.widget("Corner 1").unwrap();
        let mut boxes: Vec<[f64; 2]> = h.widgets("Coped").into_iter().filter(|&[bx, by]| by > card && [bx, by] != [x, y]).collect();
        boxes.sort_by(|a, b| a[1].total_cmp(&b[1]));
        *boxes.first().unwrap_or_else(|| panic!("no Coped under Corner 1"))
    };
    let click = |h: &mut crate::scenario::Harness, [cx, cy]: [f64; 2]| {
        h.call("ui.click", json!({"x": cx, "y": cy}));
        h.frames(2);
    };
    let at = corner(&h);
    click(&mut h, at);
    assert_eq!(member(h.app.dialog.as_mut().unwrap()).overrides[0].coped, Some(true), "ticked: its own");
    let at = corner(&h);
    click(&mut h, at);
    assert_eq!(member(h.app.dialog.as_mut().unwrap()).overrides[0].coped, None, "ticked off: the frame's again");
    member(h.app.dialog.as_mut().unwrap()).coped = true;
    let c = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert!(c[0].1["corners"][0].get("coped").is_none(), "{}", c[0].1);
}

/// The Butt frame on the rectangle with an override at (0, 0) saved in today's order and one at (600, 400) saved
/// the other way round (`flip` makes those orders), and the lines of each.
fn flipped_frame(app: &mut SolveApp) -> [Vec<String>; 2] {
    let (near, far) = (lines_at(app, 0.0, 0.0), lines_at(app, 600.0, 400.0));
    let corners = json!([{"members": near, "kind": "butt", "flip": false}, {"members": far, "kind": "butt", "flip": true}]);
    app.run("frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "butt", "corners": corners})).unwrap();
    [near, far]
}

/// The saved order of each override of Frame Member `f`.
fn saved_orders(app: &SolveApp, f: u64) -> Vec<Vec<String>> {
    let FeatureKind::FrameMember { corners, .. } = &app.session.doc.feature(f).unwrap().kind else { panic!() };
    corners.iter().map(|c| c.lines().map(String::from).collect()).collect()
}

/// Reopened, a row shows Flip ticked when its saved order is not the one today's rules give (`default_order`), and
/// unticked when it is.
#[test]
fn reopening_shows_flip_from_the_saved_order() {
    let mut app = frame_app();
    let [near, far] = flipped_frame(&mut app);
    let f = app.session.doc.features.last().unwrap().clone();
    let st = app.session.model.state_before(f.id);
    let default = |lines: &[String]| frame::default_order(&app.session.doc, &st, &f, lines).unwrap();
    let (near, mut far) = (default(&near), default(&far));
    far.swap(0, 1);
    assert_eq!(saved_orders(&app, f.id), [near, far], "one in today's order, one the other way round");
    let mut e = edit_dialog(&app, f.id, None).unwrap();
    assert_eq!(member(&mut e).overrides.iter().map(|o| o.flip).collect::<Vec<_>>(), [false, true]);
}

/// Two Frame Members alike in every setting: editing the second reads its Flips against the model before it, not
/// the first one's (which, moved before its sketch, has no lines to order).
#[test]
fn an_edit_reads_flip_for_its_own_frame_of_two_alike() {
    let mut app = frame_app();
    flipped_frame(&mut app);
    flipped_frame(&mut app);
    let doc = std::sync::Arc::make_mut(&mut app.session.doc);
    let n = doc.features.len();
    // Alike down to the names their tubes keep.
    doc.features[n - 1].kind = doc.features[n - 2].kind.clone();
    let (first, second) = (doc.features[n - 2].clone(), doc.features[n - 1].clone());
    // The first Frame Member before every sketch.
    doc.features.remove(n - 2);
    doc.features.insert(0, first);
    app.session.refresh();
    let mut e = edit_dialog(&app, second.id, None).unwrap();
    assert_eq!(member(&mut e).overrides.iter().map(|o| o.flip).collect::<Vec<_>>(), [false, true]);
}

/// OK on an edit leaves an override whose Flip was not touched exactly as it was saved: a three-tube corner whose
/// first two are not the pair today's rules give keeps its order (a Flip would only swap today's first two).
/// Unticking Flip sends `flip` against today's order.
#[test]
fn an_untouched_override_keeps_its_saved_order() {
    let mut app = braced_app();
    let members = lines_at(&app, 0.0, 0.0);
    app.run("frame.member", json!({"sketch": "Frame", "profile": tube(), "corner": "auto"})).unwrap();
    let f = app.session.doc.features.last().unwrap().clone();
    let st = app.session.model.state_before(f.id);
    let today = frame::default_order(&app.session.doc, &st, &f, &members).unwrap();
    let order = vec![today[0].clone(), today[2].clone(), today[1].clone()];
    let corners = json!([{"members": order, "kind": "auto"}]);
    let params = json!({"sketch": "Frame", "profile": tube(), "corner": "auto", "corners": corners});
    app.run("timeline.redefine", json!({"feature": f.id, "command": "frame.member", "params": params})).unwrap();
    assert_eq!(saved_orders(&app, f.id), std::slice::from_ref(&order));
    let mut e = edit_dialog(&app, f.id, None).unwrap();
    assert_eq!(member(&mut e).overrides.iter().map(|o| o.flip).collect::<Vec<_>>(), [true], "not today's first two");
    let c = apply_commands(&app, &e).unwrap();
    assert_eq!(c[0].1["params"]["corners"], json!([{"members": order, "kind": "auto"}]), "{}", c[0].1);
    run_all(&mut app, c);
    assert_eq!(saved_orders(&app, f.id), std::slice::from_ref(&order), "OK changed nothing");
    // Unticked: today's order.
    let mut e = edit_dialog(&app, f.id, None).unwrap();
    member(&mut e).overrides[0].flip = false;
    let c = apply_commands(&app, &e).unwrap();
    assert_eq!(c[0].1["params"]["corners"][0]["flip"], json!(false), "{}", c[0].1);
    run_all(&mut app, c);
    assert_eq!(saved_orders(&app, f.id), [today]);
}

/// A new Mitre row (Flip greyed) is sent with `flip` false, so it is saved in today's order, not as the corner lists
/// its lines: reopened, its Flip is unticked, and a later switch to Butt runs today's member through.
#[test]
fn a_new_mitre_row_is_saved_in_todays_order() {
    let (mut h, _) = overrides_dialog("butt");
    for o in &mut member(h.app.dialog.as_mut().unwrap()).overrides {
        o.corner = corner_type("mitre");
    }
    let c = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert!(c[0].1["corners"].as_array().unwrap().iter().all(|e| e["flip"] == json!(false)), "{}", c[0].1);
    h.app.dialog = None;
    run_all(&mut h.app, c);
    let f = h.app.session.doc.features.last().unwrap().clone();
    let st = h.app.session.model.state_before(f.id);
    let today: Vec<Vec<String>> = saved_orders(&h.app, f.id).iter().map(|o| frame::default_order(&h.app.session.doc, &st, &f, o).unwrap()).collect();
    assert_eq!(saved_orders(&h.app, f.id), today);
    let mut e = edit_dialog(&h.app, f.id, None).unwrap();
    assert_eq!(member(&mut e).overrides.iter().map(|o| o.flip).collect::<Vec<_>>(), [false, false]);
}

/// With Corner Overrides active, a corner of the frame sketch (not being edited) is picked in the
/// view as that sketch's point.
#[test]
fn a_corner_is_picked_in_the_view() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    for (id, p) in frame_commands() {
        h.app.run(id, p).unwrap();
    }
    h.app.set_origin_shown(false);
    h.call("ui.view", json!({"view": "top"}));
    h.call("ui.view", json!({"view": "fit"}));
    h.app.start("frame.member");
    h.app.dialog.as_mut().unwrap().active = 2;
    h.frames(2);
    let [x, y] = h.at(&json!({"world": [600, 400, 0]})).unwrap();
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let hits = crate::viewport::pick(&h.app, &proj, egui::pos2(x as f32, y as f32));
    let d = h.app.dialog.as_ref().unwrap();
    let picked: Vec<Sel> = hits.iter().filter_map(|hit| d.candidate(&h.app.session, hit)).collect();
    let frame = sketch_id(&h.app, "Frame");
    assert!(picked.contains(&Sel::ExternalSketchPoint { sketch: frame, id: point_at(&h.app, 600.0, 400.0) }), "{picked:?} from {hits:?}");
}

/// A marquee over the frame sketch picks its straight lines into Lines (not a construction line or
/// an arc drawn inside it), and its corners into Corner Overrides.
#[test]
fn a_box_over_the_frame_sketch_picks_its_lines() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    for (id, p) in frame_commands() {
        h.app.run(id, p).unwrap();
    }
    let mut want = frame_lines(&h.app);
    want.sort();
    for (id, p) in [
        ("sketch.edit", json!({"sketch": "Frame"})),
        ("sketch.line", json!({"points": [[100, 100], [500, 100]], "construction": true})),
        ("sketch.arc.three_point", json!({"start": [100, 300], "through": [300, 350], "end": [500, 300]})),
        ("sketch.finish", json!({})),
    ] {
        h.app.run(id, p).unwrap();
    }
    h.app.set_origin_shown(false);
    h.app.ui.show_browser = false;
    h.app.ui.show_timeline = false;
    h.call("ui.view", json!({"view": "top"}));
    h.call("ui.camera", json!({"target": [300, 200, 0], "distance": 1600}));
    h.app.start("frame.member");
    h.frames(2);
    let frame = sketch_id(&h.app, "Frame");
    let drag = json!({"drag": [{"world": [-50, -50, 0]}, {"world": [650, 450, 0]}]});
    h.step(&drag).unwrap();
    let mut lines: Vec<String> = h.app.dialog.as_ref().unwrap().inputs[0]
        .items
        .iter()
        .filter_map(|s| match s {
            Sel::ExternalSketchCurve { sketch, id } if *sketch == frame => Some(id.clone()),
            _ => None,
        })
        .collect();
    lines.sort();
    assert_eq!(lines, want, "{:?}", h.app.dialog.as_ref().unwrap().inputs[0].items);
    // With Corner Overrides active the same marquee takes the 4 corners.
    h.app.dialog.as_mut().unwrap().active = 2;
    h.frames(2);
    h.step(&drag).unwrap();
    let corners = &h.app.dialog.as_ref().unwrap().inputs[2].items;
    assert_eq!(corners.len(), 4, "{corners:?}");
    assert!(corners.contains(&Sel::ExternalSketchPoint { sketch: frame, id: point_at(&h.app, 600.0, 400.0) }), "{corners:?}");
}

/// A marquee over a 3D sketch picks its straight lines into Lines, as a click on each does.
#[test]
fn a_box_over_a_3d_sketch_picks_its_lines() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    for (id, p) in [
        ("sketch.create", json!({"plane": "XY", "name": "Space"})),
        ("sketch.options", json!({"sketch_3d": true})),
        ("sketch.line3d", json!({"points": [[0, 0, 0], [600, 0, 0]]})),
        ("sketch.line3d", json!({"points": [[600, 0, 0], [600, 400, 0]]})),
        ("sketch.finish", json!({})),
    ] {
        h.app.run(id, p).unwrap();
    }
    let space = sketch_id(&h.app, "Space");
    let mut want: Vec<String> = h.app.session.doc.sketch(space).unwrap().wires.iter().map(|w| w.id.clone()).collect();
    want.sort();
    assert_eq!(want.len(), 2, "{want:?}");
    h.app.set_origin_shown(false);
    h.app.ui.show_browser = false;
    h.app.ui.show_timeline = false;
    h.call("ui.view", json!({"view": "top"}));
    h.call("ui.camera", json!({"target": [300, 200, 0], "distance": 1600}));
    h.app.start("frame.member");
    h.frames(2);
    h.step(&json!({"drag": [{"world": [-50, -50, 0]}, {"world": [650, 450, 0]}]})).unwrap();
    let mut lines: Vec<String> = h.app.dialog.as_ref().unwrap().inputs[0]
        .items
        .iter()
        .filter_map(|s| match s {
            Sel::ExternalSketchCurve { sketch, id } if *sketch == space => Some(id.clone()),
            _ => None,
        })
        .collect();
    lines.sort();
    assert_eq!(lines, want, "{:?}", h.app.dialog.as_ref().unwrap().inputs[0].items);
}

/// The frame dialog in a harness, the frame's lines picked, the feature's type `corner`, and the
/// rectangle's corners at (0, 0) and (600, 400) picked into Corner Overrides.
fn overrides_dialog(corner: &str) -> (crate::scenario::Harness, [Sel; 2]) {
    let mut h = tall_harness();
    for (id, p) in frame_commands() {
        h.app.run(id, p).unwrap();
    }
    let lines = frame_lines(&h.app);
    h.app.session.selection = lines.iter().map(|id| Sel::SketchCurve { id: id.clone(), sketch: None }).collect();
    h.app.start("frame.member");
    let frame = sketch_id(&h.app, "Frame");
    let picks = [(0.0, 0.0), (600.0, 400.0)].map(|(x, y)| Sel::ExternalSketchPoint { sketch: frame, id: point_at(&h.app, x, y) });
    let d = h.app.dialog.as_mut().unwrap();
    member(d).corner = corner_type(corner);
    d.active = 2;
    for p in &picks {
        h.app.dialog.as_mut().unwrap().pick(&h.app.session, p.clone());
    }
    h.frames(2);
    (h, picks)
}

/// With two or more corners picked, "All n corners" rows above the corners' own rows give them one type, gap and
/// Coped at once; what they set goes into the command as each corner's own, a Coped equal to the frame's as the frame's.
#[test]
fn several_corners_are_set_at_once() {
    let (mut h, picks) = overrides_dialog("mitre");
    assert!(h.widget("All 2 corners").is_some(), "the rows for every corner are shown");
    let m = member(h.app.dialog.as_mut().unwrap());
    set_corners(m, &picks, Some(corner_type("butt")), Some("3 mm"), Some(true));
    assert!(m.overrides.iter().all(|o| o.corner == corner_type("butt") && o.gap == "3 mm" && o.coped == Some(true)));
    let c = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    for k in 0..2 {
        let row = &c[0].1["corners"][k];
        assert_eq!((row["kind"].as_str(), row["gap"].as_str(), row["coped"].as_bool()), (Some("butt"), Some("3 mm"), Some(true)), "{}", c[0].1);
    }
    // Set back to the frame's Coped, the corners follow the frame again.
    let m = member(h.app.dialog.as_mut().unwrap());
    set_corners(m, &picks, None, None, Some(false));
    assert!(m.overrides.iter().all(|o| o.coped.is_none()), "the frame's: {:?}", m.overrides.iter().map(|o| o.coped).collect::<Vec<_>>());
    // A mitre can't be coped, so it saves no Coped; the butt beside it does.
    set_corners(m, &picks[..1], Some(corner_type("mitre")), None, None);
    set_corners(m, &picks, None, None, Some(true));
    let coped = |m: &Member, pick: &Sel| m.overrides.iter().find(|o| o.pick == *pick).unwrap().coped;
    assert_eq!((coped(m, &picks[0]), coped(m, &picks[1])), (None, Some(true)), "the mitre, then the butt");
    // One corner alone has only its own rows.
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[2].items.truncate(1);
    h.frames(2);
    assert!(h.widget("All 1 corners").is_none() && h.widget("All 2 corners").is_none());
}

/// With a mitre among the corners picked, the card's Coped shows and sets the butt's alone: clicked, it stays ticked
/// and the butt is coped; clicked again, it is clear and the butt follows the frame.
#[test]
fn the_coped_of_several_corners_leaves_a_mitre_out() {
    let (mut h, picks) = overrides_dialog("butt");
    // Taller than `tall_harness`: with the Section Source rows above, this Coped box sits under the bottom bar too.
    h.call("ui.resize", json!({"width": 1600, "height": 1800}));
    let m = member(h.app.dialog.as_mut().unwrap());
    m.overrides.iter_mut().find(|o| o.pick == picks[0]).unwrap().corner = corner_type("mitre");
    h.frames(2);
    let ([x, y], _) = frame_coped(&h);
    let tick = |h: &crate::scenario::Harness| {
        let [_, card] = h.widget("All 2 corners").unwrap();
        let mut boxes: Vec<[f64; 2]> = h.widgets("Coped").into_iter().filter(|&[bx, by]| by > card && [bx, by] != [x, y]).collect();
        boxes.sort_by(|a, b| a[1].total_cmp(&b[1]));
        *boxes.first().unwrap_or_else(|| panic!("no Coped under All 2 corners"))
    };
    for want in [Some(true), None] {
        let [cx, cy] = tick(&h);
        h.call("ui.click", json!({"x": cx, "y": cy}));
        h.frames(2);
        let m = member(h.app.dialog.as_mut().unwrap());
        let coped = |pick: &Sel| m.overrides.iter().find(|o| o.pick == *pick).unwrap().coped;
        assert_eq!((coped(&picks[0]), coped(&picks[1])), (None, want), "the mitre, then the butt");
    }
}

/// A corner taken out of Corner Overrides forgets its own type and flip: picked again, it starts
/// as the feature's type, unflipped.
#[test]
fn a_corner_picked_again_starts_as_the_features_type() {
    let (mut h, [corner, _]) = overrides_dialog("mitre");
    let d = h.app.dialog.as_mut().unwrap();
    let o = member(d).overrides.iter_mut().find(|o| o.pick == corner).unwrap();
    (o.corner, o.flip) = (corner_type("butt"), true);
    d.inputs[2].items.retain(|x| *x != corner);
    h.frames(1);
    h.app.dialog.as_mut().unwrap().pick(&h.app.session, corner.clone());
    h.frames(1);
    let m = member(h.app.dialog.as_mut().unwrap());
    let o = m.overrides.iter().find(|o| o.pick == corner).unwrap();
    assert_eq!((CORNER_TYPES[o.corner].0, o.flip), ("mitre", false), "{:?}", m.overrides);
}

/// The accessibility subtree of an individual selected corner, independent of the card's position.
fn corner_nodes(h: &crate::scenario::Harness, n: usize) -> impl Iterator<Item = &egui::accesskit::Node> {
    let rect = crate::scenario::rect_of(&format!("dialog:card:Corner {n}")).unwrap();
    h.output.accesskit_update.as_ref().unwrap().nodes.iter().filter_map(move |(_, node)| {
        let bounds = node.bounds()?;
        let center = egui::pos2(f64::midpoint(bounds.x0, bounds.x1) as f32, f64::midpoint(bounds.y0, bounds.y1) as f32);
        rect.contains(center).then_some(node)
    })
}

#[test]
fn each_corner_override_has_its_own_type_flip_gap_and_remove() {
    let (mut h, picks) = overrides_dialog("butt");
    h.call("ui.resize", json!({"width":1600,"height":3600}));
    h.frames(5);
    member(h.app.dialog.as_mut().unwrap()).overrides[0].corner = corner_type("mitre");
    h.frames(2);
    for (n, kind) in [(1, "Mitre"), (2, "Butt")] {
        let header = crate::scenario::rect_of(&format!("dialog:card_header:Corner {n}")).unwrap();
        let delete = crate::scenario::rect_of(&format!("dialog:button:Corner {n}:×")).unwrap();
        assert_eq!(header.center().y, delete.center().y);
        assert!(header.right() <= delete.left(), "delete is independent of the disclosure hit area");
        assert!(corner_nodes(&h, n).any(|node| node.value() == Some(kind) || node.label() == Some(kind)));
        assert!(corner_nodes(&h, n).any(|node| node.label() == Some("Flip") && node.is_disabled() == (n == 1)));
        assert!(corner_nodes(&h, n).any(|node| node.label() == Some("Gap") && node.role() == egui::accesskit::Role::TextInput));
    }
    if let Some(path) = std::env::var_os("SOLIDCRAFT_FRAME_CORNER_CARDS_EVIDENCE") {
        let m = member(h.app.dialog.as_mut().unwrap());
        m.overrides[0].gap = "1.5 mm".into();
        m.overrides[1].gap = "2 mm".into();
        m.overrides[1].flip = true;
        crate::test_support::capture_tool_panel(&mut h.app, path);
        h.frames(2);
    }
    h.step(&json!({"click": {"handle": "dialog:button:Corner 2:×"}})).unwrap();
    h.frames(1);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[2].items, std::slice::from_ref(&picks[0]));
}

/// A collapsed card belongs to its corner when removing an earlier pick changes the display numbering.
#[test]
fn removing_an_earlier_corner_preserves_the_surviving_cards_disclosure() {
    let (mut h, picks) = overrides_dialog("butt");
    h.call("ui.resize", json!({"width":1600,"height":3600}));
    h.frames(5);
    h.step(&json!({"click":{"handle":"dialog:card_header:Corner 2"}})).unwrap();
    h.frames(1);
    assert!(!corner_nodes(&h, 2).any(|node| node.label() == Some("Flip")));
    h.step(&json!({"click":{"handle":"dialog:button:Corner 1:×"}})).unwrap();
    h.frames(2);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[2].items, std::slice::from_ref(&picks[1]));
    assert!(!corner_nodes(&h, 1).any(|node| node.label() == Some("Flip")));
    h.step(&json!({"click":{"handle":"dialog:card_header:Corner 1"}})).unwrap();
    h.frames(1);
    assert!(corner_nodes(&h, 1).any(|node| node.label() == Some("Flip")));
}

/// Corner Type offers Auto, None, Mitre and Butt, and an override row None, Mitre and Butt: Coped (#17854) is a tick
/// box of its own on the Fit Ends to Earlier Frames row, to the right of that box, unticked at the start and greyed
/// under None. Each override row has a Coped row of its own, under its Gap.
#[test]
fn coped_is_a_tick_box_beside_fit_ends() {
    assert_eq!(CORNER_TYPES.map(|c| c.0)[..], ["auto", "none", "mitre", "butt"]);
    let (mut h, _) = overrides_dialog("butt");
    assert!(!member(h.app.dialog.as_mut().unwrap()).coped);
    h.frames(2);
    let coped = frame_coped;
    let fit = h.widgets("Fit Ends to Earlier Frames");
    let ([x, y], disabled) = coped(&h);
    assert!(!disabled, "Coped is enabled under Butt");
    assert!(fit.len() >= 2 && fit.iter().all(|f| (f[1] - y).abs() < 2.0 && f[0] < x), "Coped at {x}, {y}: Fit Ends at {fit:?}");
    // Each override card offers its own Coped, under the card's header.
    let boxes = h.widgets("Coped");
    let [_, card] = h.widget("Corner 1").unwrap();
    assert_eq!(boxes.len(), 4, "the frame's Coped, All 2 corners' and one per corner: {boxes:?}");
    assert!(boxes.iter().any(|&[bx, by]| by > card && [bx, by] != [x, y]), "Corner 1's own Coped under {card}: {boxes:?}");
    member(h.app.dialog.as_mut().unwrap()).corner = corner_type("none");
    h.frames(2);
    assert!(coped(&h).1, "Coped is greyed under None");
    assert!(h.widget("Fit Ends to Earlier Frames").is_none());
}

/// Coped ticked puts `"coped": true` in the command under every type but None (unticked or under None, nothing), and
/// Edit Feature brings it back ticked.
#[test]
fn coped_goes_into_the_command_and_an_edit_brings_it_back() {
    let mut app = frame_app();
    let lines = frame_lines(&app);
    let mut d = dialog_on(&mut app, &lines);
    member(&mut d).corner = corner_type("butt");
    assert!(apply_commands(&app, &d).unwrap()[0].1.get("coped").is_none());
    member(&mut d).coped = true;
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!((&c[0].1["corner"], &c[0].1["coped"]), (&json!("butt"), &json!(true)), "{}", c[0].1);
    member(&mut d).corner = corner_type("none");
    let p = &apply_commands(&app, &d).unwrap()[0].1;
    assert!(p.get("corner").is_none() && p.get("coped").is_none(), "{p}");
    run_all(&mut app, c);
    let f = app.session.doc.features.last().unwrap().id;
    let mut e = edit_dialog(&app, f, None).unwrap();
    let m = member(&mut e);
    assert_eq!((CORNER_TYPES[m.corner].0, m.coped), ("butt", true));
    let p = &apply_commands(&app, &e).unwrap()[0].1["params"];
    assert_eq!((&p["corner"], &p["coped"]), (&json!("butt"), &json!(true)), "{p}");
}

/// The Corner Overrides line's arrow folds the corner rows away and back; a new pick opens them.
#[test]
fn the_corner_override_rows_fold() {
    let (mut h, _) = overrides_dialog("butt");
    let rows = || [1, 2].map(|n| crate::scenario::rect_of(&format!("dialog:button:Corner {n}:×")).is_some());
    assert_eq!(rows(), [true, true], "open at the start");
    let toggle = "dialog:list_toggle:Corner Overrides";
    h.step(&json!({"click": {"handle": toggle}})).unwrap();
    h.frames(1);
    assert_eq!(rows(), [false, false], "folded");
    assert!(crate::scenario::handle_at(toggle).is_some(), "the arrow stays to open them again");
    h.step(&json!({"click": {"handle": toggle}})).unwrap();
    h.frames(1);
    assert_eq!(rows(), [true, true], "open again");
    h.step(&json!({"click": {"handle": toggle}})).unwrap();
    h.frames(1);
    let corner = Sel::ExternalSketchPoint { sketch: sketch_id(&h.app, "Frame"), id: point_at(&h.app, 600.0, 0.0) };
    h.app.dialog.as_mut().unwrap().pick(&h.app.session, corner);
    h.frames(2);
    assert!(crate::scenario::rect_of("dialog:button:Corner 3:×").is_some(), "a new pick opens the rows");
}

/// The pointer over an overridden corner in the view lights that corner's row (the Corner
/// Overrides line while the rows are folded); over a corner with no override, nothing.
#[test]
fn hovering_an_overridden_corner_lights_its_row() {
    let (mut h, _) = overrides_dialog("butt");
    h.app.set_origin_shown(false);
    h.call("ui.view", json!({"view": "top"}));
    h.call("ui.view", json!({"view": "fit"}));
    h.frames(2);
    let lit = || crate::scenario::rects("dialog:lit:").into_iter().map(|r| r.0).collect::<Vec<_>>();
    h.step(&json!({"move": {"world": [600, 400, 0]}})).unwrap();
    h.frames(2);
    assert_eq!(lit(), ["dialog:lit:Corner 2"]);
    h.step(&json!({"move": {"world": [600, 0, 0]}})).unwrap();
    h.frames(2);
    assert!(lit().is_empty(), "{:?}", lit());
    h.step(&json!({"click": {"handle": "dialog:list_toggle:Corner Overrides"}})).unwrap();
    h.step(&json!({"move": {"world": [600, 400, 0]}})).unwrap();
    h.frames(2);
    assert_eq!(lit(), ["dialog:lit:Corner Overrides"]);
}

/// Under Auto a sketch point where two of the frame's lines cross (none ending there) is an
/// override, saved by the lines crossing there. Its row reads Crossing, with Flip and no Type
/// list, and an edit brings it back. Under None, which cuts no crossing, the same pick is refused.
#[test]
fn a_crossing_point_override_is_a_crossing_row_with_flip() {
    let mut h = tall_harness();
    for (id, p) in [
        ("sketch.create", json!({"plane": "XY", "name": "Frame"})),
        ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [600, 400]})),
        ("sketch.line", json!({"points": [[0, 0], [600, 400]], "ids": ["d1"]})),
        ("sketch.line", json!({"points": [[0, 400], [600, 0]], "ids": ["d2"]})),
        ("sketch.point", json!({"point": [300, 200], "id": "x"})),
        ("sketch.finish", json!({})),
    ] {
        h.app.run(id, p).unwrap();
    }
    let frame = sketch_id(&h.app, "Frame");
    let lines = frame_lines(&h.app);
    let x = Sel::ExternalSketchPoint { sketch: frame, id: "x".into() };
    let mut d = dialog_on(&mut h.app, &lines);
    member(&mut d).corner = corner_type("auto");
    d.active = 2;
    d.pick(&h.app.session, x.clone());
    assert_eq!(d.inputs[2].items, std::slice::from_ref(&x), "{:?}", d.error);
    let c = apply_commands(&h.app, &d).unwrap();
    assert_eq!(c[0].1["corners"], json!([{"members": ["d1", "d2"], "kind": "auto", "flip": false}]), "{}", c[0].1);
    h.app.dialog = Some(d);
    h.frames(2);
    assert!(h.widget_near("Crossing", "Corner 1").is_some(), "the row reads Crossing");
    assert!(corner_nodes(&h, 1).any(|node| node.label() == Some("Flip") && !node.is_disabled()));
    assert!(!corner_nodes(&h, 1).any(|node| node.role() == egui::accesskit::Role::ComboBox));
    member(h.app.dialog.as_mut().unwrap()).overrides[0].flip = true;
    let c = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(c[0].1["corners"], json!([{"members": ["d1", "d2"], "kind": "auto", "flip": true}]), "{}", c[0].1);
    run_all(&mut h.app, c);
    let f = h.app.session.doc.features.last().unwrap().id;
    let mut e = edit_dialog(&h.app, f, None).unwrap();
    assert_eq!(e.inputs[2].items, std::slice::from_ref(&x), "{:?}", e.extra);
    assert!(e.extra.get("corners").is_none());
    assert_eq!(member(&mut e).overrides.iter().map(|o| o.flip).collect::<Vec<_>>(), [true]);
    h.app.dialog = None;
    let mut d = dialog_on(&mut h.app, &lines);
    member(&mut d).corner = corner_type("none");
    d.active = 2;
    d.pick(&h.app.session, x);
    assert!(d.inputs[2].items.is_empty());
    let e = d.error.clone().unwrap_or_default();
    assert!(e.contains("exactly two members end"), "{e}");
}

/// Mitre, Butt and Coped frames split crossings as Auto does: on a Mitre frame a sketch point where
/// the diagonals cross is taken as an override, saved by the lines crossing there with its Flip, its
/// row reads Crossing with an enabled Flip, and Flip keeps the other diagonal whole.
#[test]
fn a_crossing_point_on_a_mitre_frame_is_a_crossing_override() {
    let mut h = tall_harness();
    for (id, p) in [
        ("sketch.create", json!({"plane": "XY", "name": "Frame"})),
        ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [600, 400]})),
        ("sketch.line", json!({"points": [[0, 0], [600, 400]], "ids": ["d1"]})),
        ("sketch.line", json!({"points": [[0, 400], [600, 0]], "ids": ["d2"]})),
        ("sketch.point", json!({"point": [300, 200], "id": "x"})),
        ("sketch.finish", json!({})),
    ] {
        h.app.run(id, p).unwrap();
    }
    let frame = sketch_id(&h.app, "Frame");
    let lines = frame_lines(&h.app);
    let x = Sel::ExternalSketchPoint { sketch: frame, id: "x".into() };
    let mut d = dialog_on(&mut h.app, &lines);
    member(&mut d).corner = corner_type("mitre");
    d.active = 2;
    d.pick(&h.app.session, x.clone());
    assert_eq!(d.inputs[2].items, std::slice::from_ref(&x), "{:?}", d.error);
    h.app.dialog = Some(d);
    h.frames(2);
    assert!(h.widget_near("Crossing", "Corner 1").is_some(), "the row reads Crossing");
    assert!(corner_nodes(&h, 1).any(|node| node.label() == Some("Flip") && !node.is_disabled()));
    assert!(!corner_nodes(&h, 1).any(|node| node.role() == egui::accesskit::Role::ComboBox));
    member(h.app.dialog.as_mut().unwrap()).overrides[0].flip = true;
    let c = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(c[0].1["corners"], json!([{"members": ["d1", "d2"], "kind": "mitre", "flip": true}]), "{}", c[0].1);
    run_all(&mut h.app, c);
    let f = h.app.session.doc.features.last().unwrap();
    let ids = frame::member_line_ids(&h.app.session.model.state(), &f.kind).unwrap();
    assert!(ids.iter().any(|i| i == "d1>d2") && !ids.iter().any(|i| i == "d2>d1"), "{ids:?}");
    // An edit brings the override back as the picked point, flipped.
    let f = f.id;
    let mut e = edit_dialog(&h.app, f, None).unwrap();
    assert_eq!(e.inputs[2].items, std::slice::from_ref(&x), "{:?}", e.extra);
    assert_eq!(member(&mut e).overrides.iter().map(|o| o.flip).collect::<Vec<_>>(), [true]);
}

/// A crossing where another tube also ends (the two diagonals, and a post from the bottom ending
/// where they cross) is a crossing too: the pick is taken and saved by the two diagonals alone, its
/// row reads Crossing with Flip, and Flip changes which diagonal stays whole.
#[test]
fn a_crossing_where_a_tube_also_ends_is_a_crossing_override() {
    let mut h = tall_harness();
    for (id, p) in [
        ("sketch.create", json!({"plane": "XY", "name": "Frame"})),
        ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [600, 400]})),
        ("sketch.line", json!({"points": [[0, 0], [600, 400]], "ids": ["d1"]})),
        ("sketch.line", json!({"points": [[0, 400], [600, 0]], "ids": ["d2"]})),
        ("sketch.line", json!({"points": [[300, 0], [300, 200]], "ids": ["post"]})),
        ("sketch.finish", json!({})),
    ] {
        h.app.run(id, p).unwrap();
    }
    let frame = sketch_id(&h.app, "Frame");
    let lines = frame_lines(&h.app);
    let x = Sel::ExternalSketchPoint { sketch: frame, id: point_at(&h.app, 300.0, 200.0) };
    let mut d = dialog_on(&mut h.app, &lines);
    member(&mut d).corner = corner_type("auto");
    d.active = 2;
    d.pick(&h.app.session, x.clone());
    assert_eq!(d.inputs[2].items, std::slice::from_ref(&x), "{:?}", d.error);
    let c = apply_commands(&h.app, &d).unwrap();
    assert_eq!(c[0].1["corners"], json!([{"members": ["d1", "d2"], "kind": "auto", "flip": false}]), "{}", c[0].1);
    h.app.dialog = Some(d);
    h.frames(2);
    assert!(h.widget_near("Crossing", "Corner 1").is_some(), "the row reads Crossing");
    // Which diagonal is cut: its later piece is `<it>>‹the whole one›`.
    let cut = |app: &SolveApp| {
        let f = app.session.doc.features.last().unwrap();
        let ids = frame::member_line_ids(&app.session.model.state(), &f.kind).unwrap();
        ["d1>d2", "d2>d1"].into_iter().filter(|p| ids.iter().any(|i| i == p)).collect::<Vec<_>>()
    };
    let mut flipped = h.app.dialog.clone().unwrap();
    run_all(&mut h.app, c);
    let plain = cut(&h.app);
    assert_eq!(plain.len(), 1, "one diagonal is cut: {plain:?}");
    member(&mut flipped).overrides[0].flip = true;
    let c = apply_commands(&h.app, &flipped).unwrap();
    assert_eq!(c[0].1["corners"][0]["flip"], json!(true), "{}", c[0].1);
    h.app.run("edit.undo", json!({})).unwrap();
    run_all(&mut h.app, c);
    let other = cut(&h.app);
    assert_eq!(other.len(), 1, "{other:?}");
    assert_ne!(plain, other, "Flip keeps the other diagonal whole");
}

#[test]
fn switching_groups_keeps_picks_and_placement_through_an_edit() {
    let mut app = frame_app();
    let lines = frame_lines(&app);
    let mut d = dialog_on(&mut app, &lines[..1]);
    let m = member(&mut d);
    m.all = true;
    m.name = "Rail".into();
    m.angle = "15 deg".into();
    if let Kind::Frame(m) = &mut d.kind {
        m.add_group(&mut d.inputs);
        assert!(!m.all);
        assert!(d.inputs[0].items.is_empty());
        m.name = "Post".into();
        m.angle = "90 deg".into();
        m.mirror = true;
        d.inputs[0].items = vec![Sel::ExternalSketchCurve { sketch: sketch_id(&app, "Frame"), id: lines[1].clone() }];
        m.show(0, &mut d.inputs);
        assert_eq!((m.name.as_str(), m.angle.as_str(), m.mirror), ("Rail", "15 deg", false));
        assert_eq!(d.inputs[0].items.len(), 1);
        m.show(1, &mut d.inputs);
        assert_eq!((m.name.as_str(), m.angle.as_str(), m.mirror), ("Post", "90 deg", true));
    }
    let c = apply_commands(&app, &d).unwrap();
    let original = c[0].1.clone();
    assert_eq!(original["groups"][0]["lines"], json!([lines[0]]));
    assert_eq!(original["groups"][1]["lines"], json!([lines[1]]));
    run_all(&mut app, c);
    assert_eq!(body_names(&app), ["Rail", "Post"]);
    let feature = app.session.doc.features.last().unwrap().id;
    let e = edit_dialog(&app, feature, None).unwrap();
    let c = apply_commands(&app, &e).unwrap();
    assert_eq!(c[0].1["params"]["groups"], original["groups"]);
    run_all(&mut app, c);
    assert_eq!(body_names(&app), ["Rail", "Post"]);
}

#[test]
fn path_group_picker_precedes_path_and_adds_or_switches_groups() {
    use crate::scenario::Harness;
    use solidcraft_ui_registry::rect_of;

    for (width, height) in [(1280, 720), (800, 600)] {
        for count in [1, 3] {
            let mut h = Harness::new();
            *h.app = frame_app();
            h.call("ui.resize", json!({"width": width, "height": height}));
            let lines = frame_lines(&h.app);
            let mut d = dialog_on(&mut h.app, &lines[..1]);
            if let Kind::Frame(m) = &mut d.kind {
                for _ in 1..count {
                    m.add_group(&mut d.inputs);
                }
                m.show(0, &mut d.inputs);
            }
            h.app.dialog = Some(d);
            h.frames(3);

            let visible = rect_of("dialog:card").unwrap().intersect(h.ctx.content_rect());
            let picker = rect_of("dialog:frame_group:select").unwrap();
            let add = rect_of("dialog:frame_group:add").unwrap();
            let path = rect_of("dialog:row:Path").unwrap();
            assert!(visible.contains_rect(picker) && visible.contains_rect(add));
            assert!(picker.bottom() <= add.top() && add.bottom() <= path.top());
            assert_eq!(rect_of("dialog:frame_group:remove").is_some(), count > 1);
            if (width, count) == (1280, 3)
                && let Some(path) = std::env::var_os("SOLIDCRAFT_FRAME_GROUPS_EVIDENCE")
            {
                crate::test_support::capture_tool_panel(&mut h.app, path);
                h.frames(3);
            }
            for k in 1..=count {
                crate::test_support::click(&mut h, "dialog:frame_group:select");
                crate::test_support::click(&mut h, &format!("dialog:ui.frame_member.path_group:Group {k}"));
                assert_eq!(member(h.app.dialog.as_mut().unwrap()).current, k - 1);
            }
            crate::test_support::click(&mut h, "dialog:frame_group:add");
            let d = h.app.dialog.as_mut().unwrap();
            assert_eq!(member(d).groups.len(), count + 1, "{width}x{height}, {count} groups: New Group must respond to a click");
            assert_eq!(member(d).current, count);
            assert!(d.inputs[0].items.is_empty());
        }
    }
}

#[test]
fn removing_the_shown_group_keeps_its_neighbours_values() {
    let mut app = frame_app();
    let lines = frame_lines(&app);
    let mut d = dialog_on(&mut app, &lines[..1]);
    member(&mut d).name = "Removed".into();
    if let Kind::Frame(m) = &mut d.kind {
        m.add_group(&mut d.inputs);
        m.name = "Kept".into();
        m.angle = "45 deg".into();
        d.inputs[0].items = vec![Sel::ExternalSketchCurve { sketch: sketch_id(&app, "Frame"), id: lines[1].clone() }];
        m.show(0, &mut d.inputs);
        m.remove_group(&mut d.inputs);
        assert_eq!(m.groups.len(), 1);
        assert_eq!((m.name.as_str(), m.angle.as_str()), ("Kept", "45 deg"));
        m.remove_group(&mut d.inputs);
        assert_eq!(m.groups.len(), 1, "the last group cannot be removed");
    }
    let c = apply_commands(&app, &d).unwrap();
    assert!(c[0].1.get("groups").is_none());
    assert_eq!(c[0].1["lines"], json!([lines[1]]));
    assert_eq!(c[0].1["body_name"], "Kept");
    run_all(&mut app, c);
    assert_eq!(body_names(&app), ["Kept"]);
}

#[test]
fn groups_send_the_frames_corners_and_finishing_once() {
    let mut app = frame_app();
    let lines = frame_lines(&app);
    let mut d = dialog_on(&mut app, &lines[..1]);
    let Kind::Frame(m) = &mut d.kind else { panic!("not a frame member") };
    m.corner = corner_type("auto");
    m.coped = true;
    m.gap = "2 mm".into();
    m.add_group(&mut d.inputs);
    m.angle = "90 deg".into();
    d.inputs[0].items = vec![Sel::ExternalSketchCurve { sketch: sketch_id(&app, "Frame"), id: lines[1].clone() }];
    let commands = apply_commands(&app, &d).unwrap();
    let p = &commands[0].1;
    assert_eq!(p["groups"].as_array().map(Vec::len), Some(2), "{p}");
    assert!(p["groups"].as_array().unwrap().iter().all(|g| g.get("corner").is_none() && g.get("gap").is_none()), "{p}");
    assert_eq!(p["corner"], "auto");
    assert_eq!(p["coped"], true);
    assert_eq!(p["gap"], "2 mm");
    assert_eq!(p["fit_ends"], true);
    run_all(&mut app, commands);
    assert_eq!(body_names(&app).len(), 2);
}

/// A corner where a line of each group ends is taken as an override under Auto, as OK reads it
/// over every group's lines, though only one group's lines are shown.
#[test]
fn a_corner_between_two_groups_is_taken_while_one_group_is_shown() {
    let mut app = frame_app();
    let lines = frame_lines(&app);
    let frame = sketch_id(&app, "Frame");
    // The rectangle's corner where its first two lines meet: the one a frame of just those two takes.
    let both = dialog_on(&mut app, &lines[..2]);
    let mut flat = both.clone();
    let Kind::Frame(m) = &mut flat.kind else { panic!("not a frame member") };
    m.corner = corner_type("auto");
    let m = m.clone();
    let corner = [(0.0, 0.0), (600.0, 0.0), (600.0, 400.0), (0.0, 400.0)]
        .into_iter()
        .map(|(x, y)| Sel::ExternalSketchPoint { sketch: frame, id: point_at(&app, x, y) })
        .find(|c| refused_corner(&app.session, &m, &flat.inputs, c).is_none())
        .expect("the two lines meet at a corner");
    let mut d = dialog_on(&mut app, &lines[..1]);
    let Kind::Frame(m) = &mut d.kind else { panic!("not a frame member") };
    m.corner = corner_type("auto");
    m.add_group(&mut d.inputs);
    d.inputs[0].items = vec![Sel::ExternalSketchCurve { sketch: frame, id: lines[1].clone() }];
    let Kind::Frame(m) = &d.kind else { panic!("not a frame member") };
    assert_eq!(refused_corner(&app.session, m, &d.inputs, &corner), None, "the corner of a line of each group");
}

fn trim(d: &mut Dialog) -> &mut Trim {
    match &mut d.kind {
        Kind::FrameTrim(t) => t,
        k => panic!("{k:?}"),
    }
}

/// A post along Y at x = 0 and a rail along X from x = 100, 45 × 45 bar, each its own member
/// feature: `Post` and `Rail`.
fn post_and_rail() -> SolveApp {
    let bar = json!({"kind": "bar", "width": 45, "height": 45});
    app_with(&[
        ("sketch.create", json!({"plane": "XY", "name": "Posts"})),
        ("sketch.line", json!({"points": [[0, -100], [0, 100]]})),
        ("sketch.finish", json!({})),
        ("sketch.create", json!({"plane": "XY", "name": "Rails"})),
        ("sketch.line", json!({"points": [[100, 0], [300, 0]]})),
        ("sketch.finish", json!({})),
        ("frame.member", json!({"sketch": "Posts", "profile": bar, "body_name": "Post"})),
        ("frame.member", json!({"sketch": "Rails", "profile": bar, "body_name": "Rail"})),
    ])
}

/// Members and a target picked in the view make `frame.trim`; End and Gap follow the rows; a face
/// of a member is that member, a plane its name. Edit Feature refills the picks and rows, and a
/// target a pick can't show (a member's chosen side) is kept unless unticked.
#[test]
fn trim_from_picked_members_and_targets() {
    let mut app = post_and_rail();
    app.session.selection = vec![Sel::Body { name: "Rail".into() }];
    app.start("frame.trim");
    let mut d = app.dialog.clone().unwrap();
    assert_eq!(d.inputs[0].items, [Sel::Body { name: "Rail".into() }], "the selected member is picked");
    assert!(apply_commands(&app, &d).is_err(), "nothing to trim to yet");
    d.inputs[1].items = vec![
        Sel::Face { body: "Post".into(), index: 0, point: cad_values::Vec3::new(22.5, 0.0, 0.0) },
        Sel::Plane { name: "YZ".into(), feature: None },
    ];
    let t = trim(&mut d);
    t.end = 1;
    t.gap = "2 mm".into();
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(c[0].0, "frame.trim");
    assert_eq!(c[0].1, json!({"members": ["Rail"], "to": ["Post", {"plane": "YZ"}], "end": "start", "gap": "2 mm"}));
    // Only the post: the rail's start butts its side, 2 short of it.
    d.inputs[1].items.truncate(1);
    let c = apply_commands(&app, &d).unwrap();
    run_all(&mut app, c);

    let f = app.session.doc.features.last().unwrap().id;
    let mut e = edit_dialog(&app, f, None).unwrap();
    assert_eq!(e.inputs[0].items, [Sel::Body { name: "Rail".into() }]);
    assert_eq!(e.inputs[1].items, [Sel::Body { name: "Post".into() }]);
    let t = trim(&mut e);
    assert_eq!((t.end, t.gap.as_str(), t.kept.len()), (1, "2 mm", 0));
    t.gap.clear();
    let c = apply_commands(&app, &e).unwrap();
    assert_eq!(c[0].0, "timeline.redefine");
    run_all(&mut app, c);

    // A side chosen through the command is kept by Edit Feature as it is.
    app.run(
        "timeline.redefine",
        json!({"feature": f, "command": "frame.trim", "params": {"members": ["Rail"], "to": [{"member": "Post", "side": "left"}]}}),
    )
    .unwrap();
    let mut e = edit_dialog(&app, f, None).unwrap();
    assert!(e.inputs[1].items.is_empty());
    let t = trim(&mut e);
    assert!(t.keep && t.kept.len() == 1, "{:?}", t.kept);
    let c = apply_commands(&app, &e).unwrap();
    assert_eq!(c[0].1["params"]["to"][0]["side"], json!("left"), "{}", c[0].1);
    // Unticked, it goes, and with nothing else picked there is nothing to trim to.
    trim(&mut e).keep = false;
    assert!(apply_commands(&app, &e).unwrap_err().contains("trim them to"));
    run_all(&mut app, c);
}

/// A face of a body that isn't a member is a plane target, sent as the exact face picked (its
/// body, index and path), as Start Sketch sends one.
#[test]
fn a_face_target_is_the_exact_face_picked() {
    let mut app = post_and_rail();
    app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [400, 0, 0], "body_name": "Block"})).unwrap();
    app.session.selection = vec![Sel::Body { name: "Rail".into() }];
    app.start("frame.trim");
    let mut d = app.dialog.clone().unwrap();
    d.inputs[1].items = vec![Sel::Face { body: "Block".into(), index: 2, point: cad_values::Vec3::new(400.0, 5.0, 5.0) }];
    let c = apply_commands(&app, &d).unwrap();
    let plane = &c[0].1["to"][0]["plane"];
    assert_eq!((&plane["face"], &plane["body"], &plane["index"]), (&json!([400.0, 5.0, 5.0]), &json!("Block"), &json!(2)), "{}", c[0].1);
    assert!(plane["path"].is_array(), "{}", c[0].1);
}

/// A point picked as a target is `{point}`, a sketch line `{line}`; Edit Feature shows the point
/// again and keeps the line as saved.
#[test]
fn a_point_or_line_target_extends_the_member_to_it() {
    let mut app = post_and_rail();
    app.run("construct.point.vertex", json!({"point": {"point": [400, 30, 0]}, "name": "Stop"})).unwrap();
    app.run("sketch.create", json!({"plane": "XY", "name": "Stops"})).unwrap();
    app.run("sketch.line", json!({"points": [[450, -50], [450, 50]]})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    let sketch = app.session.doc.find_feature("Stops").unwrap().id;
    app.session.selection = vec![Sel::Body { name: "Rail".into() }];
    app.start("frame.trim");
    let mut d = app.dialog.clone().unwrap();
    d.inputs[1].items = vec![Sel::ConstructionPoint { name: "Stop".into(), feature: None }];
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(c[0].1["to"], json!([{"point": {"construct_point": "Stop"}}]), "{}", c[0].1);
    d.inputs[1].items = vec![Sel::ExternalSketchCurve { sketch, id: "l1".into() }];
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(c[0].1["to"], json!([{"line": {"sketch": sketch, "curve": "l1"}}]), "{}", c[0].1);
    run_all(&mut app, c);
    let b = app.session.world_state().unwrap().body("Rail").unwrap().body.exact_bounds().unwrap();
    assert!((b.max.x - 450.0).abs() < 1e-6, "{b:?}");

    // Edit Feature keeps the line as saved; a point shows as its pick.
    let f = app.session.doc.features.last().unwrap().id;
    let e = edit_dialog(&app, f, None).unwrap();
    let Kind::FrameTrim(t) = &e.kind else { panic!("not a trim") };
    assert!(e.inputs[1].items.is_empty() && t.keep && t.kept.len() == 1, "{:?}", t.kept);
    let c = apply_commands(&app, &e).unwrap();
    run_all(&mut app, c);
    app.run(
        "timeline.redefine",
        json!({"feature": f, "command": "frame.trim", "params": {"members": ["Rail"], "to": {"point": {"construct_point": "Stop"}}}}),
    )
    .unwrap();
    let e = edit_dialog(&app, f, None).unwrap();
    let stop = app.session.doc.find_feature("Stop").unwrap().id;
    assert_eq!(e.inputs[1].items, [Sel::ConstructionPoint { name: "Stop".into(), feature: Some(stop) }]);

    // A saved point goes back as the feature saved it, not as the pick that shows it: the
    // origin of the design here, a fixed point a snap leaves behind.
    let snap = json!({"type": "snap", "of": {"type": "edge", "at": [0, 0, 0]}, "kind": "middle", "at": [400, 30, 0]});
    let mut e = edit_dialog(&app, f, None).unwrap();
    let Kind::FrameTrim(t) = &mut e.kind else { panic!("not a trim") };
    t.point_refs = vec![(Sel::ConstructionPoint { name: "Stop".into(), feature: Some(stop) }, snap.clone())];
    let c = apply_commands(&app, &e).unwrap();
    assert_eq!(c[0].1["params"]["to"], json!([{"point": snap}]), "{}", c[0].1);
}

/// A member's body or a face of it butts the member; an edge of it is that edge's line and a
/// corner that point, as on any other body, however they were picked.
#[test]
fn an_edge_of_a_member_is_its_line_and_a_corner_its_point() {
    let mut app = post_and_rail();
    app.session.selection = vec![Sel::Body { name: "Rail".into() }];
    app.start("frame.trim");
    let mut d = app.dialog.clone().unwrap();
    let edge = Sel::Edge { body: "Post".into(), index: 0, point: Vec3::new(22.5, 0.0, 22.5) };
    d.inputs[1].items = vec![edge, Sel::Vertex { body: "Post".into(), point: Vec3::new(22.5, 100.0, 22.5) }];
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(c[0].1["to"], json!([{"line": {"edge": [22.5, 0.0, 22.5]}}, {"point": {"vertex": [22.5, 100.0, 22.5]}}]), "{}", c[0].1);

    let st = app.session.world_state().unwrap();
    let face = st.body("Post").unwrap().body.faces(0.01).unwrap().into_iter().find(|f| f.plane_normal.is_some_and(|n| n.x > 0.99)).unwrap();
    for pick in [Sel::Body { name: "Post".into() }, Sel::Face { body: "Post".into(), index: face.index, point: face.centroid }] {
        d.inputs[1].items = vec![pick];
        let c = apply_commands(&app, &d).unwrap();
        assert_eq!(c[0].1["to"], json!(["Post"]), "{}", c[0].1);
    }

    // Trimmed to the line of the post's far edge, the rail runs on through the post to x = -22.5;
    // butting the post would stop it at the near side, x = 22.5.
    d.inputs[1].items = vec![Sel::Edge { body: "Post".into(), index: 0, point: Vec3::new(-22.5, 0.0, 22.5) }];
    let c = apply_commands(&app, &d).unwrap();
    run_all(&mut app, c);
    let b = app.session.world_state().unwrap().body("Rail").unwrap().body.exact_bounds().unwrap();
    assert!((b.min.x + 22.5).abs() < 1e-6, "{b:?}");
}

/// Each edge of a member as a pick, with its index and the middle of its polyline.
fn member_edges(app: &SolveApp, body: &str) -> Vec<Sel> {
    let st = app.session.world_state().unwrap();
    let m = st.body(body).unwrap().mesh();
    m.edges.iter().enumerate().map(|(index, e)| Sel::Edge { body: body.into(), index, point: e[e.len() / 2] }).collect()
}

/// A window over a member in To takes every edge of it: they are that member, so a window over
/// the posts butts the rails against them. A window that takes one edge is still its line.
#[test]
fn a_window_over_a_member_butts_it() {
    let mut app = post_and_rail();
    app.session.selection = vec![Sel::Body { name: "Rail".into() }];
    app.start("frame.trim");
    let mut d = app.dialog.clone().unwrap();
    d.active = 1;
    let edges = member_edges(&app, "Post");
    d.take_box(&app.session, edges.clone(), false);
    assert_eq!(d.inputs[1].items, [Sel::Body { name: "Post".into() }]);
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(c[0].1["to"], json!(["Post"]), "{}", c[0].1);

    let one = edges.iter().find(|e| crate::dialogs::is_straight_edge(&app.session, e)).unwrap().clone();
    d.take_box(&app.session, vec![one.clone()], false);
    assert_eq!(d.inputs[1].items, [one]);
    assert!(apply_commands(&app, &d).unwrap()[0].1["to"][0]["line"].is_object());

    d.take_box(&app.session, edges, false);
    let c = apply_commands(&app, &d).unwrap();
    run_all(&mut app, c);
    let b = app.session.world_state().unwrap().body("Rail").unwrap().body.exact_bounds().unwrap();
    assert!((b.min.x - 22.5).abs() < 1e-6, "{b:?}");
}

/// A curved edge of a member has no line: a click on a round tube's end circle butts the tube.
#[test]
fn a_curved_edge_of_a_member_butts_it() {
    let mut app = app_with(&[
        ("sketch.create", json!({"plane": "XY", "name": "Posts"})),
        ("sketch.line", json!({"points": [[0, -100], [0, 100]]})),
        ("sketch.finish", json!({})),
        ("sketch.create", json!({"plane": "XY", "name": "Rails"})),
        ("sketch.line", json!({"points": [[100, 0], [300, 0]]})),
        ("sketch.finish", json!({})),
        ("frame.member", json!({"sketch": "Posts", "profile": {"kind": "round_tube", "diameter": 40, "wall": 3}, "body_name": "Post"})),
        ("frame.member", json!({"sketch": "Rails", "profile": {"kind": "bar", "width": 20, "height": 20}, "body_name": "Rail"})),
    ]);
    app.session.selection = vec![Sel::Body { name: "Rail".into() }];
    app.start("frame.trim");
    let mut d = app.dialog.clone().unwrap();
    let rim = member_edges(&app, "Post").into_iter().find(|e| !crate::dialogs::is_straight_edge(&app.session, e)).unwrap();
    d.inputs[1].items = vec![rim];
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(c[0].1["to"], json!(["Post"]), "{}", c[0].1);
    run_all(&mut app, c);
    let b = app.session.world_state().unwrap().body("Rail").unwrap().body.exact_bounds().unwrap();
    assert!((b.min.x - 20.0).abs() < 1e-6, "{b:?}");
}

/// Paul's frame: a 40x40 tube meeting an I-beam's line at 50°, trimmed to the beam's edge in the
/// web face on its side, ends on the web: its whole end lies in the web's plane, not in the plane
/// of the flange tips that butting the member gives.
#[test]
fn a_tube_trimmed_to_an_edge_in_an_i_beams_web_ends_on_the_web() {
    let (c, s) = (50f64.to_radians().det_cos(), 50f64.to_radians().det_sin());
    let mut app = app_with(&[
        ("sketch.create", json!({"plane": "XY", "name": "Beams"})),
        ("sketch.line", json!({"points": [[-100, 0], [900, 0]]})),
        ("sketch.finish", json!({})),
        ("sketch.create", json!({"plane": "XY", "name": "Tubes"})),
        ("sketch.line", json!({"points": [[500.0, 0.0], [500.0 + 400.0 * c, 400.0 * s]]})),
        ("sketch.finish", json!({})),
        (
            "frame.member",
            json!({"sketch": "Beams", "profile": {"kind": "i_beam", "height": 100, "width": 50, "web": 4.5, "flange": 7}, "body_name": "Beam"}),
        ),
        (
            "frame.member",
            json!({"sketch": "Tubes", "profile": {"kind": "rect_tube", "width": 40, "height": 40, "wall": 3}, "fit_ends": true, "body_name": "Tube"}),
        ),
    ]);
    // The beam's straight edge along X in the web face on the tube's side, y = 2.25.
    let (index, on) = {
        let st = app.session.world_state().unwrap();
        let beam = st.body("Beam").unwrap().mesh();
        beam.edges
            .iter()
            .enumerate()
            .find_map(|(i, e)| {
                let (a, b) = (e.first()?, e.last()?);
                ((a.y - 2.25).abs() < 1e-6 && (b.y - 2.25).abs() < 1e-6 && (a.z - b.z).abs() < 1e-6 && (a.x - b.x).abs() > 500.0).then_some((i, *a))
            })
            .unwrap()
    };
    app.session.selection = vec![Sel::Body { name: "Tube".into() }];
    app.start("frame.trim");
    let mut d = app.dialog.clone().unwrap();
    d.inputs[1].items = vec![Sel::Edge { body: "Beam".into(), index, point: Vec3::new(400.0, on.y, on.z) }];
    let cmds = apply_commands(&app, &d).unwrap();
    assert!(cmds[0].1["to"][0]["line"]["edge"].is_array(), "{}", cmds[0].1);
    run_all(&mut app, cmds);

    let st = app.session.world_state().unwrap();
    let faces = st.body("Tube").unwrap().body.faces(0.01).unwrap();
    let toward = |n: [f64; 2]| {
        faces.iter().filter(move |f| f.plane_normal.is_some_and(|p| (p.x - n[0]).abs() < 1e-6 && (p.y - n[1]).abs() < 1e-6)).collect::<Vec<_>>()
    };
    let (ends, far, square) = (toward([0.0, -1.0]), toward([c, s]), toward([-c, -s]));
    assert!(ends.len() == 1 && far.len() == 1 && square.is_empty(), "{faces:?}");
    // The whole section, slanted across the web at 50°.
    assert!((ends[0].centroid.y - 2.25).abs() < 1e-6, "{:?}", ends[0]);
    assert!((ends[0].area * s - far[0].area).abs() < 1e-2 * far[0].area, "{} against {}", ends[0].area, far[0].area / s);
}

/// A curved face picked as a target is `{surface}`, a body that isn't a member `{body}`; a flat
/// face is still a plane.
#[test]
fn a_curved_face_or_a_body_target_copes_the_member() {
    let mut app = post_and_rail();
    app.run("solid.cylinder", json!({"radius": 50, "height": 200, "base": [450, 0, -100], "body_name": "Pin"})).unwrap();
    app.session.selection = vec![Sel::Body { name: "Rail".into() }];
    app.start("frame.trim");
    let mut d = app.dialog.clone().unwrap();
    let st = app.session.world_state().unwrap();
    let pin = st.body("Pin").unwrap();
    let faces = pin.body.faces(0.01).unwrap();
    let side = faces.iter().find(|f| f.plane_normal.is_none()).unwrap();
    let top = faces.iter().find(|f| f.plane_normal.is_some()).unwrap();
    let at = cad_values::Vec3::new(400.0, 0.0, 0.0);
    d.inputs[1].items = vec![Sel::Face { body: "Pin".into(), index: side.index, point: at }];
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(c[0].1["to"], json!([{"surface": {"face": [400.0, 0.0, 0.0]}}]), "{}", c[0].1);
    d.inputs[1].items = vec![Sel::Body { name: "Pin".into() }];
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(c[0].1["to"], json!([{"body": "Pin"}]), "{}", c[0].1);
    d.inputs[1].items = vec![Sel::Face { body: "Pin".into(), index: top.index, point: top.centroid }];
    let c = apply_commands(&app, &d).unwrap();
    assert!(c[0].1["to"][0]["plane"].is_object(), "{}", c[0].1);
    // Coped to the pin's side, the rail ends on it; Edit Feature shows the body pick again.
    d.inputs[1].items = vec![Sel::Body { name: "Pin".into() }];
    let c = apply_commands(&app, &d).unwrap();
    run_all(&mut app, c);
    let f = app.session.doc.features.last().unwrap().id;
    let e = edit_dialog(&app, f, None).unwrap();
    assert_eq!(e.inputs[1].items, [Sel::Body { name: "Pin".into() }]);
}

#[test]
fn a_changed_member_face_target_follows_its_actual_face() {
    let mut app = post_and_rail();
    app.run("solid.move", json!({"bodies": ["Post"], "translate": [10, 0, 0]})).unwrap();
    app.session.selection = vec![Sel::Body { name: "Rail".into() }];
    app.start("frame.trim");
    let mut d = app.dialog.clone().unwrap();
    let st = app.session.world_state().unwrap();
    let b = st.body("Post").unwrap();
    let face = b.body.faces(0.01).unwrap().into_iter().find(|f| f.plane_normal.is_some_and(|n| n.x > 0.99)).unwrap();
    d.inputs[1].items = vec![Sel::Face { body: "Post".into(), index: face.index, point: face.centroid }];
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(c[0].1["to"][0]["plane"]["body"], "Post");
    run_all(&mut app, c);
}

#[test]
fn editing_a_trim_resolves_a_renamed_construction_plane_by_id() {
    let mut app = post_and_rail();
    let cut = app.run("construct.plane.offset", json!({"base": "YZ", "offset": 150, "name": "Cut"})).unwrap()["feature"].as_u64();
    let trim = app.run("frame.trim", json!({"members": ["Rail"], "to": {"plane": "Cut"}})).unwrap()["feature"].clone();
    app.run("timeline.rename", json!({"feature": "Cut", "name": "Renamed cut"})).unwrap();
    let d = edit_dialog(&app, trim.as_u64().unwrap(), None).unwrap();
    assert_eq!(d.inputs[1].items, [Sel::Plane { name: "Renamed cut".into(), feature: cut }]);
    let c = apply_commands(&app, &d).unwrap();
    run_all(&mut app, c);

    // A placed construction plane cannot be reduced to its name: keep its saved placement.
    let cut = app.session.doc.find_feature("Renamed cut").unwrap().id;
    let mut placement = solidcraft_engine::doc::IDENTITY;
    placement[3][0] = 10.0;
    let plane = json!({"type": "construction", "feature": cut, "placement": placement});
    app.run("timeline.redefine", json!({"feature": trim, "command": "frame.trim", "params": {"members": ["Rail"], "to": {"plane_ref": plane}}}))
        .unwrap();
    let d = edit_dialog(&app, trim.as_u64().unwrap(), None).unwrap();
    assert!(d.inputs[1].items.is_empty(), "the placement is kept as an exact reference");
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(c[0].1["params"]["to"][0]["plane_ref"], plane);
    run_all(&mut app, c);
}

#[test]
fn a_transferred_member_face_is_an_exact_plane_target() {
    let mut app = post_and_rail();
    let c = app.run("component.create", json!({"name": "Child"})).unwrap()["component"].clone();
    app.run("component.move_bodies", json!({"component": c, "bodies": ["Post"]})).unwrap();
    app.run("component.activate", json!({"component": "root"})).unwrap();
    app.session.selection = vec![Sel::Body { name: "Rail".into() }];
    app.start("frame.trim");
    let mut d = app.dialog.clone().unwrap();
    let st = app.session.world_state().unwrap();
    let face = st.body("Post").unwrap().body.faces(0.01).unwrap().into_iter().find(|f| f.plane_normal.is_some_and(|n| n.x > 0.99)).unwrap();
    d.inputs[1].items = vec![Sel::Face { body: "Post".into(), index: face.index, point: face.centroid }];
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(c[0].1["to"][0]["plane"]["body"], "Post");
    run_all(&mut app, c);
}

#[test]
fn continuous_member_dialog_preserves_path_order_and_edit_intent() {
    let d = 100.0 / 2f64.sqrt();
    let mut app = app_with(&[
        ("sketch.create", json!({"plane": "XY", "name": "Chassis"})),
        ("sketch.line", json!({"points": [[100, -200], [100, 0]]})),
        ("sketch.arc.three_point", json!({"start": [100, 0], "through": [d, d], "end": [0, 100]})),
        ("sketch.line", json!({"points": [[0, 100], [-300, 100]]})),
        ("sketch.finish", json!({})),
    ]);
    let id = sketch_id(&app, "Chassis");
    let ids: Vec<_> = app.session.doc.sketch(id).unwrap().curves.iter().map(|c| c.id.clone()).collect();
    let mut d = dialog_on(&mut app, &ids);
    member(&mut d).continuous = true;
    let commands = apply_commands(&app, &d).unwrap();
    assert_eq!(commands[0].1["continuous"], true);
    assert_eq!(commands[0].1["lines"], json!(ids));
    run_all(&mut app, commands);
    assert_eq!(body_names(&app).len(), 1);
    let fid = app.session.doc.features.last().unwrap().id;
    let mut edit = edit_dialog(&app, fid, None).unwrap();
    assert!(member(&mut edit).continuous);
    let commands = apply_commands(&app, &edit).unwrap();
    assert_eq!(commands[0].1["params"]["continuous"], true);
    run_all(&mut app, commands);
    assert_eq!(body_names(&app).len(), 1);
    member(&mut edit).all = true;
    assert!(apply_commands(&app, &edit).unwrap_err().contains("path order"));
}

/// Preselect two exact support faces as a user would before starting the dialog.
fn gusset_with_picked_supports() -> SolveApp {
    let mut app = app_with(&[
        ("solid.box", json!({"corner":[-20,-20,0],"length":40,"width":40,"height":300,"body_name":"Post"})),
        ("solid.box", json!({"corner":[20,-20,0],"length":300,"width":40,"height":40,"body_name":"Rail"})),
    ]);
    for (name, point, normal) in [("Post", [20., 0., 100.], [1., 0., 0.]), ("Rail", [100., 0., 40.], [0., 0., 1.])] {
        let face = flat_face(&app, name, point, normal);
        app.session.selection.push(face);
    }
    app
}

/// The flat face of `name` through `point` with this normal, as a click on it picks it.
fn flat_face(app: &SolveApp, name: &str, point: [f64; 3], normal: [f64; 3]) -> Sel {
    let st = app.session.model.state();
    let body = st.body(name).unwrap();
    let point = cad_values::Vec3::new(point[0], point[1], point[2]);
    let normal = cad_values::Vec3::new(normal[0], normal[1], normal[2]);
    let index = (0..body.body.face_count())
        .find(|i| body.body.planar_face(*i).is_some_and(|p| p.normal().dot(normal) > 0.999 && (p.origin - point).dot(normal).abs() < 1e-6))
        .unwrap();
    Sel::Face { body: name.into(), index, point }
}

/// #36486: the legs and the thickness follow the picked faces until the user types their own.
#[test]
fn gusset_suggests_sizes_that_fit_the_picked_faces_until_one_is_typed() {
    let mut h = crate::scenario::Harness::new();
    // The large joint, and two bars of 10 mm where a gusset has room for legs of 30 and 20 mm.
    *h.app = gusset_with_picked_supports();
    h.app.session.selection.clear();
    for (name, corner, length, width) in [("Side", [500, 0, 0], 10, 40), ("Foot", [510, 0, 0], 20, 10)] {
        h.app.session.execute("solid.box", &json!({"corner":corner,"length":length,"width":width,"height":10,"body_name":name})).unwrap();
    }
    h.app.session.selection.clear();
    h.app.home.open = false;
    let small = [flat_face(&h.app, "Side", [510., 20., 5.], [1., 0., 0.]), flat_face(&h.app, "Foot", [520., 10., 5.], [0., 1., 0.])];
    let large = [flat_face(&h.app, "Post", [20., 0., 100.], [1., 0., 0.]), flat_face(&h.app, "Rail", [100., 0., 40.], [0., 0., 1.])];
    let pick = |h: &mut crate::scenario::Harness, faces: &[Sel]| {
        for (input, face) in h.app.dialog.as_mut().unwrap().inputs.iter_mut().zip(faces) {
            input.items = vec![face.clone()];
        }
        h.frames(2);
    };
    let sizes = |h: &crate::scenario::Harness| {
        let Kind::Gusset(g) = &h.app.dialog.as_ref().unwrap().kind else { panic!("wrong dialog") };
        [g.leg1.clone(), g.leg2.clone(), g.thickness.clone()]
    };
    h.app.start("frame.gusset");
    h.frames(2);
    assert_eq!(sizes(&h), ["75 mm", "75 mm", "6 mm"]);
    pick(&mut h, &small[..1]);
    assert_eq!(sizes(&h), ["75 mm", "75 mm", "6 mm"], "one face says nothing yet");
    pick(&mut h, &small);
    assert_eq!(sizes(&h), ["30 mm", "20 mm", "6 mm"]);
    pick(&mut h, &large);
    assert_eq!(sizes(&h), ["75 mm", "75 mm", "6 mm"], "room for the sizes it opens with");

    // A typed leg stays, whatever fits; the others still follow the faces.
    let Kind::Gusset(g) = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("wrong dialog") };
    g.leg1 = "15 mm".into();
    pick(&mut h, &small);
    assert_eq!(sizes(&h), ["15 mm", "20 mm", "6 mm"]);
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    run_all(&mut h.app, commands);
    let fid = h.app.session.doc.features.last().unwrap().id;
    let state = h.app.session.model.state();
    let body = state.bodies.iter().find(|b| b.feature == fid).unwrap();
    assert!((body.mesh().measure().volume - 15. * 20. / 2. * 6.).abs() < 1e-5);

    // Edit Feature shows the sizes it has.
    h.app.dialog = edit_dialog(&h.app, fid, None);
    h.frames(2);
    assert_eq!(sizes(&h), ["15 mm", "20 mm", "6 mm"]);
    pick(&mut h, &large);
    assert_eq!(sizes(&h), ["15 mm", "20 mm", "6 mm"]);
}

/// Sizes suggested for other faces aren't remembered as the user's own (#36486).
#[test]
fn gusset_remembers_typed_sizes_only() {
    let mut g = crate::dialogs_gusset::Gusset::default();
    g.leg2 = "20 mm".into();
    g.start_over();
    assert_eq!([g.leg1.as_str(), g.leg2.as_str(), g.thickness.as_str()], ["75 mm", "20 mm", "6 mm"]);
}

#[test]
/// Preselection, preview and Edit Feature preserve the picks and rebuild the changed plate.
fn gusset_preselection_preview_and_edit_keep_exact_supports() {
    let mut app = gusset_with_picked_supports();
    app.start("frame.gusset");
    let mut d = app.dialog.clone().unwrap();
    assert!(d.previews());
    assert_eq!(d.inputs.iter().map(|i| i.items.len()).collect::<Vec<_>>(), [1, 1]);
    let Kind::Gusset(g) = &mut d.kind else { panic!("wrong dialog") };
    g.leg1 = "80 mm".into();
    g.leg2 = "100 mm".into();
    let preview = crate::dialogs::preview_commands(&app, &d).unwrap();
    assert_eq!(preview[0].0, "frame.gusset");
    assert!(preview[0].1["supports"][0]["index"].is_number());
    let c = apply_commands(&app, &d).unwrap();
    run_all(&mut app, c);
    let fid = app.session.doc.features.last().unwrap().id;
    let mut edit = edit_dialog(&app, fid, None).unwrap();
    assert!(edit.inputs.iter().all(|i| i.items.len() == 1));
    let Kind::Gusset(g) = &mut edit.kind else { panic!("wrong edit dialog") };
    assert_eq!(g.leg2, "100 mm");
    g.thickness = "8 mm".into();
    let c = apply_commands(&app, &edit).unwrap();
    assert_eq!(c[0].0, "timeline.redefine");
    run_all(&mut app, c);
    let state = app.session.model.state();
    let body = state.bodies.iter().find(|b| b.feature == fid).unwrap();
    assert!((body.mesh().measure().volume - 32000.).abs() < 1e-5);
}

/// The outline follows the evaluated clip, and editing thickness preserves its expression.
#[test]
fn gusset_edit_restores_the_outline_from_the_clip_expression() {
    let mut app = gusset_with_picked_supports();
    app.session.execute("parameters.add", &json!({"name":"tip","expression":"0.0 mm"})).unwrap();
    app.start("frame.gusset");
    let mut d = app.dialog.clone().unwrap();
    let Kind::Gusset(g) = &mut d.kind else { panic!("wrong dialog") };
    g.clip = "tip".into();
    g.profile = 1;
    let c = apply_commands(&app, &d).unwrap();
    run_all(&mut app, c);
    let fid = app.session.doc.features.last().unwrap().id;

    let mut edit = edit_dialog(&app, fid, None).unwrap();
    let Kind::Gusset(g) = &mut edit.kind else { panic!("wrong edit dialog") };
    assert_eq!(g.profile, 0);
    g.thickness = "8 mm".into();
    let c = apply_commands(&app, &edit).unwrap();
    assert_eq!(c[0].1["params"]["clip"], "tip");
    run_all(&mut app, c);
    app.session.execute("parameters.change", &json!({"name":"tip","expression":"10 mm"})).unwrap();
    let edit = edit_dialog(&app, fid, None).unwrap();
    let Kind::Gusset(g) = &edit.kind else { panic!("wrong edit dialog") };
    assert_eq!(g.profile, 1);
}

#[test]
/// Click each icon and verify both the resulting plate bounds and translated accessible names.
fn gusset_placement_icons_select_both_sides_and_center_with_exact_bounds() {
    let mut h = crate::scenario::Harness::new();
    *h.app = gusset_with_picked_supports();
    h.app.home.open = false;
    h.app.start("frame.gusset");
    h.frames(3);
    assert!(crate::scenario::rect_of("dialog:segments:Thickness Placement").is_some(), "placement is a visible icon strip");
    let nodes = &h.output.accesskit_update.as_ref().unwrap().nodes;
    for label in ["Negative Side", "Centered", "Positive Side"] {
        assert!(nodes.iter().any(|(_, n)| n.role() == egui::accesskit::Role::Button && n.label() == Some(label)), "accessible icon: {label}");
    }
    for (label, placement, min, max) in
        [("Negative Side", "negative", 0., 6.), ("Centered", "center", -3., 3.), ("Positive Side", "positive", -6., 0.)]
    {
        crate::test_support::click(&mut h, &format!("dialog:Thickness Placement:{label}"));
        let d = h.app.dialog.as_ref().unwrap();
        let commands = crate::dialogs::preview_commands(&h.app, d).unwrap();
        assert_eq!(commands[0].1["placement"], placement);
        let mut preview = solidcraft_engine_app::session_new(solidcraft_engine::doc::Document::from_json(&h.app.session.doc.to_json()).unwrap());
        let result = preview.execute(&commands[0].0, &commands[0].1).unwrap();
        let state = preview.model.state();
        let body = state.bodies.iter().find(|b| b.feature == result["feature"].as_u64().unwrap()).unwrap();
        let bounds = body.mesh().bounds();
        assert!((bounds.min.y - min).abs() < 1e-6 && (bounds.max.y - max).abs() < 1e-6, "{label}: {bounds:?}");
    }
    // Icon-only controls still have translated names for keyboard/screen-reader users.
    h.app.preferences.language = "de".into();
    h.frames(3);
    let nodes = &h.output.accesskit_update.as_ref().unwrap().nodes;
    for id in ["ui.gusset.negative", "ui.gusset.center", "ui.gusset.positive"] {
        assert!(nodes.iter().any(|(_, n)| n.role() == egui::accesskit::Role::Button && n.label() == Some(h.app.tr_by_id(id))), "{id}");
    }
}

fn plate_app() -> (SolveApp, Sel) {
    let app = app_with(&[
        ("sketch.create", json!({"plane":"XY","name":"Post"})),
        ("sketch.options", json!({"sketch_3d":true})),
        ("sketch.line3d", json!({"points":[[0,0,0],[0,0,300]]})),
        ("sketch.finish", json!({})),
        ("frame.member", json!({"sketch":"Post","profile":{"kind":"rect_tube","width":40,"height":40,"wall":3,"outer_radius":0},"body_name":"Post"})),
    ]);
    let state = app.session.world_state().unwrap();
    let body = state.body("Post").unwrap();
    let face = body.body.faces(0.001).unwrap().into_iter().find(|f| f.plane_normal.is_some_and(|n| n.z > 0.999)).unwrap();
    let mesh = body.mesh();
    let (tri, _) = mesh.triangles.iter().zip(&mesh.tri_face).find(|(_, i)| **i as usize == face.index).unwrap();
    let [a, b, c] = mesh.tri(tri).unwrap();
    let pick = Sel::Face { body: body.name.clone(), index: face.index, point: (a + b + c) / 3. };
    (app, pick)
}

#[test]
fn mounting_plate_dialog_preselects_previews_and_edits_a_bolt_circle() {
    let (mut app, pick) = plate_app();
    app.session.selection = vec![pick.clone()];
    app.start("frame.plate");
    let mut dialog = app.dialog.clone().unwrap();
    assert_eq!(dialog.inputs[0].items, [pick]);
    let Kind::FramePlate(plate) = &mut dialog.kind else { panic!("plate dialog") };
    plate.shape = 1;
    plate.diameter = "120 mm".into();
    plate.pattern = 2;
    plate.count = "6".into();
    plate.pitch_diameter = "90 mm".into();
    plate.pattern_angle = "15 deg".into();
    let commands = apply_commands(&app, &dialog).unwrap();
    let before = app.session.doc.to_json();
    let preview = app.session.preview_visible_world(&commands).unwrap();
    assert_eq!(app.session.doc.to_json(), before, "preview leaves the document alone");
    assert_eq!(preview.after.bodies.len(), 2);
    run_all(&mut app, commands);
    let feature = app.session.doc.features.last().unwrap().id;
    let mut edited = edit_dialog(&app, feature, None).unwrap();
    assert_eq!(edited.inputs[0].items.len(), 1, "support face restored on material, not in the tube's bore");
    let Kind::FramePlate(plate) = &mut edited.kind else { panic!("plate dialog") };
    assert_eq!((plate.shape, plate.pattern, plate.count.as_str()), (1, 2, "6"));
    assert_eq!(plate.pattern_angle, "15 deg");
    plate.thickness = "10 mm".into();
    let commands = apply_commands(&app, &edited).unwrap();
    assert_eq!(commands[0].0, "timeline.redefine");
    run_all(&mut app, commands);
    assert_eq!(app.session.world_state().unwrap().bodies.len(), 2, "editing replaces the plate");
    let FeatureKind::FramePlate { thickness, .. } = &app.session.doc.feature(feature).unwrap().kind else { panic!("plate feature") };
    assert_eq!(thickness.as_str(), "10 mm");
}

#[test]
fn mounting_plate_dialog_requires_a_face_and_whole_hole_count() {
    let (mut app, pick) = plate_app();
    app.start("frame.plate");
    let mut dialog = app.dialog.clone().unwrap();
    assert!(apply_commands(&app, &dialog).is_err());
    dialog.inputs[0].items = vec![pick];
    let Kind::FramePlate(plate) = &mut dialog.kind else { panic!("plate dialog") };
    plate.pattern = 2;
    plate.count = "4.5".into();
    assert!(apply_commands(&app, &dialog).unwrap_err().contains("whole number"));
}

/// A ladder of fourteen 300 mm lines along Y on XY, 60 mm apart, framed with the tube, and the
/// Frame Member open for editing, its preview done; seen from straight above, and the Path's
/// fourteen picks.
fn ladder() -> (crate::scenario::Harness, Vec<Sel>) {
    let mut h = tall_harness();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Ladder"})).unwrap();
    for i in 0..14 {
        h.app.run("sketch.line", json!({"points": [[60 * i, 0], [60 * i, 300]]})).unwrap();
    }
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("frame.member", json!({"sketch": "Ladder", "profile": tube()})).unwrap();
    let f = h.app.session.doc.features.last().unwrap().id;
    h.app.cam = solidcraft_viewport::Camera {
        target: Vec3::new(390.0, 150.0, 0.0),
        yaw: 0.0,
        pitch: std::f64::consts::FRAC_PI_2,
        roll: 0.0,
        distance: 1600.0,
        fov: 0.0,
        up: Default::default(),
        ..h.app.cam
    };
    h.app.edit_feature(f);
    h.frames_after_preview(30);
    let items = path(h.app.dialog.as_ref().unwrap()).to_vec();
    assert_eq!(items.len(), 14, "{items:?}");
    (h, items)
}

/// The body the preview built for the line `item` picks, with its mesh.
fn member_of(h: &crate::scenario::Harness, item: &Sel) -> (String, std::sync::Arc<solidcraft_engine::geom::Mesh>) {
    let line = line_id(Some(item)).unwrap();
    let (_, body, mesh) = h.app.preview.members.iter().find(|(id, ..)| id == line).unwrap_or_else(|| panic!("{:?}", h.app.preview.members));
    (body.clone(), mesh.clone())
}

/// The lit triangles: the Path's sketch lines are picked, so the highlight is drawn as projected
/// sketch feedback, in the scene's own triangles.
fn opaque(h: &crate::scenario::Harness) -> usize {
    crate::viewport::build_highlight(&h.app).tris.len()
}

/// Hovering a Path row lights its line's member in the view, as the preview built it: the row's
/// hover lights the tube, not only the sketch line under it.
#[test]
fn hovering_a_path_row_lights_its_member() {
    let (mut h, items) = ladder();
    let (body, _) = member_of(&h, &items[3]);
    let unlit = opaque(&h);
    h.app.dialog.as_mut().unwrap().list_hover = Some((0, items[3].clone()));
    assert_eq!(super::hovered_members(&h.app), [body.as_str()]);
    let lit = opaque(&h);
    assert!(lit > unlit, "the hovered row's member lights: {lit} > {unlit}");
    h.app.preview.members.retain(|(_, b, _)| *b != body);
    assert!(opaque(&h) < lit, "what lit is the member's mesh");
}

/// The pointer over a member in the view lights its Path row, the list scrolled to show it: the
/// last of fourteen, below the ten rows in view. The member lights as the row's hover lights it.
#[test]
fn a_member_under_the_pointer_lights_and_reveals_its_row() {
    let (mut h, items) = ladder();
    h.step(&json!({"click": {"handle": "dialog:list_toggle:Path"}})).unwrap();
    h.frames(2);
    let (body, mesh) = member_of(&h, &items[13]);
    let c = solidcraft_engine::geom::MeshGeom::bounds(&*mesh).center();
    h.step(&json!({"move": {"world": [c.x, c.y, c.z]}})).unwrap();
    h.frames(3);
    assert_eq!(h.app.dialog.as_ref().unwrap().view_hover, Some((0, items[13].clone())));
    assert_eq!(h.app.viewport.hover_preview_body.as_deref(), Some(body.as_str()));
    let row = crate::scenario::rect_of("dialog:lit:Path:13").expect("its row is lit");
    let view = crate::scenario::rect_of("dialog:list_view:Path").expect("the list's view");
    assert!(row.top() >= view.top() - 0.5 && row.bottom() <= view.bottom() + 0.5, "scrolled into view: {row:?} in {view:?}");
    let lit = opaque(&h);
    h.app.preview.members.retain(|(_, b, _)| *b != body);
    assert!(opaque(&h) < lit, "the member under the pointer is lit");
}

/// A plain click on a picked member keeps it picked and marks its Path row, the list opened and
/// scrolled to it, until the pointer is on another row or item; Ctrl+click takes it out.
#[test]
fn a_click_on_a_picked_member_marks_its_row_and_ctrl_click_takes_it_out() {
    let (mut h, items) = ladder();
    let (_, mesh) = member_of(&h, &items[13]);
    // Off the line's middle, where a click would take its midpoint.
    let c = solidcraft_engine::geom::MeshGeom::bounds(&*mesh).center() - Vec3::new(0.0, 70.0, 0.0);
    h.step(&json!({"click": {"world": [c.x, c.y, c.z]}})).unwrap();
    h.frames(3);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(path(d), items.as_slice(), "still picked");
    assert_eq!(d.marked, Some((0, items[13].clone())));
    let row = crate::scenario::rect_of("dialog:lit:Path:13").expect("its row is marked");
    let view = crate::scenario::rect_of("dialog:list_view:Path").expect("the list is open");
    assert!(row.top() >= view.top() - 0.5 && row.bottom() <= view.bottom() + 0.5, "scrolled into view: {row:?} in {view:?}");
    // Off the ladder the row stays marked.
    h.step(&json!({"move": {"world": [390.0, 450.0, 0.0]}})).unwrap();
    h.frames(3);
    assert!(crate::scenario::rect_of("dialog:lit:Path:13").is_some(), "marked until another row or item is under the pointer");
    h.step(&json!({"click": {"world": [c.x, c.y, c.z]}, "ctrl": true})).unwrap();
    h.frames(3);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(path(d), &items[..13], "Ctrl+click takes it out");
}

/// The box's top diagonal from (0, 0) to (600, 400), as a pair.
fn diagonal_pair() -> Value {
    json!({"a": vertex(0., 0., 400.), "b": vertex(600., 400., 400.)})
}

/// Tubes between the points of `pairs` on the box's top, their Frame Member open for editing and
/// seen from straight above; its Path's points, and a point over the [`diagonal_pair`] tube's body
/// off its centreline (a click there is on the body, not on the centreline Remove Tube picks).
fn pair_tubes(pairs: Value) -> (crate::scenario::Harness, Vec<Sel>, Vec3) {
    let mut h = tall_harness();
    for (id, p) in [
        ("sketch.create", json!({"plane": "XY", "name": "Base"})),
        ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [600, 400]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"distance": 400, "name": "Box", "body_name": "Box"})),
        ("frame.member", json!({"profile": tube(), "pairs": pairs})),
    ] {
        h.app.run(id, p).unwrap();
    }
    let f = h.app.session.doc.features.last().unwrap().id;
    h.app.cam = solidcraft_viewport::Camera {
        target: Vec3::new(300.0, 200.0, 400.0),
        yaw: 0.0,
        pitch: std::f64::consts::FRAC_PI_2,
        roll: 0.0,
        distance: 500.0,
        fov: 0.0,
        up: Default::default(),
        ..h.app.cam
    };
    h.app.edit_feature(f);
    h.frames_after_preview(30);
    let items = path(h.app.dialog.as_ref().unwrap()).to_vec();
    assert!(h.app.preview.members.iter().any(|(id, ..)| id == "pair1"), "{:?}", h.app.preview.members);
    // 12 mm across the diagonal from its middle.
    (h, items, Vec3::new(300.0 - 6.66, 200.0 + 9.98, 400.0))
}

/// A click on a picked point-to-point tube's body stands for its whole row: a plain click marks
/// the row and adds no point, Shift+click (a toggle by default) takes the row out; with Corner
/// Overrides active the click offers it nothing.
#[test]
fn a_click_on_a_pair_tube_marks_its_row_and_shift_click_takes_it_out() {
    let (mut h, items, at) = pair_tubes(json!([diagonal_pair()]));
    assert_eq!(items.len(), 2, "{items:?}");
    let click = |h: &mut crate::scenario::Harness, chord: Option<&str>| {
        let mut step = json!({"click": {"world": [at.x, at.y, at.z]}});
        if let Some(key) = chord {
            step[key] = json!(true);
        }
        h.step(&step).unwrap();
        h.frames(3);
    };
    h.app.dialog.as_mut().unwrap().active = 2;
    click(&mut h, None);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!((path(d), d.inputs[2].items.len(), d.marked.clone()), (items.as_slice(), 0, None), "Corner Overrides is offered nothing");
    h.app.dialog.as_mut().unwrap().active = 0;
    click(&mut h, None);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(path(d), items.as_slice(), "no point is added");
    assert_eq!(d.error, None, "nothing waits for a second point");
    assert_eq!(d.marked, Some((0, items[0].clone())), "the tube's row is marked");
    assert!(crate::scenario::rect_of("dialog:lit:Path:0").is_some(), "and lit");
    click(&mut h, Some("shift"));
    assert!(path(h.app.dialog.as_ref().unwrap()).is_empty(), "Shift+click takes the tube's row out");
}

/// Two tubes from one point, the second along the box's top diagonal: Shift+click on the second's
/// body takes out its own row, not the first, which starts at the same point.
#[test]
fn shift_click_on_the_second_of_two_tubes_from_one_point_takes_out_that_tube() {
    let edge = json!({"a": vertex(0., 0., 400.), "b": vertex(600., 0., 400.)});
    let (mut h, items, at) = pair_tubes(json!([edge, diagonal_pair()]));
    assert_eq!(items, [corner(0., 0., 400.), corner(600., 0., 400.), corner(0., 0., 400.), corner(600., 400., 400.)]);
    h.step(&json!({"move": {"world": [at.x, at.y, at.z]}})).unwrap();
    h.frames(3);
    h.step(&json!({"click": {"world": [at.x, at.y, at.z]}, "shift": true})).unwrap();
    h.frames(3);
    assert_eq!(path(h.app.dialog.as_ref().unwrap()), &items[..2], "the first tube stays");
}

/// A trim coped to a member's real shape (`{"body": ..}`) is not the butt joint a picked member makes:
/// Edit Feature keeps it as stored.
#[test]
fn editing_a_trim_coped_to_a_members_body_keeps_the_cope() {
    let mut app = post_and_rail();
    let id = app.run("frame.trim", json!({"members": ["Rail"], "to": {"body": "Post"}})).unwrap()["feature"].as_u64().unwrap();
    let before = app.session.doc.feature(id).unwrap().kind.clone();
    let d = edit_dialog(&app, id, None).unwrap();
    let c = apply_commands(&app, &d).unwrap();
    run_all(&mut app, c);
    assert_eq!(app.session.doc.feature(id).unwrap().kind, before);
}

/// Owner, 2026-12-17: changing a tool's mode keeps the value typed. A Width typed for the
/// Rectangular Tube stays when the Profile becomes an L-Angle, which has a Width too; the angle's
/// Height and Thickness, never typed, keep the angle's own sizes, and the member is built at them.
#[test]
fn a_profile_switch_keeps_a_dimension_typed_that_both_profiles_have() {
    let mut h = crate::scenario::Harness::new();
    for (id, p) in frame_commands() {
        h.app.run(id, p).unwrap();
    }
    let lines = frame_lines(&h.app);
    h.app.session.selection = lines[..1].iter().map(|id| Sel::SketchCurve { id: id.clone(), sketch: None }).collect();
    h.step(&json!({"start": "frame.member"})).unwrap();
    h.frames(4);
    h.step(&json!({"click": {"handle": "dialog:Width"}})).unwrap();
    h.step(&json!({"key": "A", "cmd": true})).unwrap();
    h.step(&json!({"text": "60 mm"})).unwrap();
    h.frames(2);
    h.step(&json!({"click": {"handle": "dialog:Profile"}})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:Profile:L-Angle"}})).unwrap();
    h.frames(2);
    let c = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(c[0].1["profile"], json!({"kind": "angle", "width": "60 mm", "height": "50 mm", "thickness": "5 mm"}), "{:?}", c[0].1);
}

// ---------------------------------------------------------------------------------------------
// Joint Plate (#21885)

/// A sketch on XY and a Frame Member with Auto corners for each (sketch name, SHS size, lines):
/// the app and the member bodies, in order.
fn joint_plate_frame(groups: &[(&str, &str, &[[[i32; 2]; 2]])]) -> (SolveApp, Vec<String>) {
    let mut s = Session::default();
    let mut members = Vec::new();
    for &(sketch, size, lines) in groups {
        s.execute("sketch.create", &json!({"plane": "XY", "name": sketch})).unwrap();
        for points in lines {
            s.execute("sketch.line", &json!({ "points": points })).unwrap();
        }
        s.execute("sketch.finish", &json!({})).unwrap();
        let r = s.execute("frame.member", &json!({"sketch": sketch, "profile": {"size": size}, "corner": "auto"})).unwrap();
        members.extend(r["created_bodies"].as_array().unwrap().iter().map(|b| b.as_str().unwrap().to_string()));
    }
    (SolveApp::new(s, Services::default()), members)
}

/// Stage 2's K joint (a chord (-500,0) to (500,0) in SHS 100, braces (0,0) to (+-300,300) in
/// SHS 80) with a top member (-300,300) to (300,300) beside the braces closing the triangle: the
/// app and the bodies chord, braces, top.
fn joint_plate_k() -> (SolveApp, Vec<String>) {
    let braces: &[[[i32; 2]; 2]] = &[[[0, 0], [300, 300]], [[0, 0], [-300, 300]], [[-300, 300], [300, 300]]];
    let (app, members) = joint_plate_frame(&[("Chord", "SHS 100x100x5", &[[[-500, 0], [500, 0]]]), ("Braces", "SHS 80x80x5", braces)]);
    assert_eq!(members.len(), 4, "{members:?}");
    (app, members)
}

/// [`joint_plate_k`] with a post from the K joint's point up the XZ plane in SHS 80: a joint of the
/// chord and post in the chord's side plane. The app and the bodies chord, braces, top, post.
fn joint_plate_k_and_post() -> (SolveApp, Vec<String>) {
    let (mut app, mut members) = joint_plate_k();
    app.run("sketch.create", json!({"plane": "XZ", "name": "Post"})).unwrap();
    app.run("sketch.line", json!({"points": [[0, 0], [0, 300]]})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    let r = app.run("frame.member", json!({"sketch": "Post", "profile": {"size": "SHS 80x80x5"}, "corner": "auto"})).unwrap();
    members.extend(r["created_bodies"].as_array().unwrap().iter().map(|b| b.as_str().unwrap().to_string()));
    assert_eq!(members.len(), 5, "{members:?}");
    (app, members)
}

/// The chord's top face (z = 50), picked near the K joint at (10, 0, 50).
fn chord_top(app: &SolveApp, chord: &str) -> Sel {
    top_face(app, chord, Vec3::new(10.0, 0.0, 50.0))
}

/// `body`'s upward face in the plane z = `point.z`, picked at `point`.
fn top_face(app: &SolveApp, body: &str, point: Vec3) -> Sel {
    let st = app.session.model.state();
    let b = st.body(body).unwrap();
    let index = (0..b.body.face_count())
        .find(|i| b.body.planar_face(*i).is_some_and(|pl| pl.normal().z > 0.999 && (pl.origin.z - point.z).abs() < 1e-6))
        .unwrap();
    Sel::Face { body: body.into(), index, point }
}

/// `body`'s face towards −Y in the plane y = `point.y`, picked at `point`.
fn side_face(app: &SolveApp, body: &str, point: Vec3) -> Sel {
    let st = app.session.model.state();
    let b = st.body(body).unwrap();
    let index = (0..b.body.face_count())
        .find(|i| b.body.planar_face(*i).is_some_and(|pl| pl.normal().y < -0.999 && (pl.origin.y - point.y).abs() < 1e-6))
        .unwrap();
    Sel::Face { body: body.into(), index, point }
}

/// `face` picked in the open dialog `d`, its joints found as its rows find them.
fn pick_face(app: &SolveApp, d: &mut Dialog, face: &Sel) {
    d.inputs[0].items = vec![face.clone()];
    let inputs = d.inputs.clone();
    crate::dialogs_joint_plate::sync(app, joint_plate(d), &inputs);
}

fn joint_plate(d: &mut Dialog) -> &mut crate::dialogs_joint_plate::JointPlate {
    match &mut d.kind {
        Kind::JointPlate(k) => k,
        k => panic!("{k:?}"),
    }
}

/// The Joint Plate dialog as its toolbar button opens it, with `face` picked and the joints found
/// as its rows find them.
fn joint_plate_dialog(app: &mut SolveApp, face: Sel) -> Dialog {
    app.start("frame.joint_plate");
    let mut d = app.dialog.take().unwrap();
    assert!(d.previews());
    d.inputs[0].items = vec![face];
    let inputs = d.inputs.clone();
    crate::dialogs_joint_plate::sync(app, joint_plate(&mut d), &inputs);
    d
}

/// Add Joint with `members` picked, as its button does.
fn add_joint(app: &SolveApp, d: &mut Dialog, members: &[&String]) {
    d.inputs[1].items = members.iter().map(|name| Sel::Body { name: (*name).clone() }).collect();
    let mut inputs = d.inputs.clone();
    crate::dialogs_joint_plate::add_joint(app, joint_plate(d), &mut inputs);
    d.inputs = inputs;
}

#[test]
fn picking_a_face_lists_the_joints_and_ticks_the_nearest() {
    let (mut app, m) = joint_plate_k();
    let face = chord_top(&app, &m[0]);
    let mut d = joint_plate_dialog(&mut app, face);
    let rows: Vec<(Vec<String>, bool, bool)> = joint_plate(&mut d).joints.iter().map(|j| (j.members.clone(), j.on, j.found)).collect();
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert_eq!(rows[0], (vec![m[0].clone(), m[1].clone(), m[2].clone()], true, true));
    // The two top corners, unticked.
    assert!(rows[1..].iter().all(|(j, on, found)| !on && *found && j.len() == 2 && j.contains(&m[3])), "{rows:?}");
    let c = crate::dialogs::preview_commands(&app, &d).unwrap();
    assert_eq!(c.len(), 1);
    assert_eq!(c[0].0, "frame.joint_plate");
    let joints = c[0].1["joints"].as_array().unwrap();
    assert_eq!(joints.len(), 1, "{joints:?}");
    let bodies: Vec<&str> = joints[0]["members"].as_array().unwrap().iter().map(|b| b["body"].as_str().unwrap()).collect();
    assert_eq!(bodies, [m[0].as_str(), m[1].as_str(), m[2].as_str()]);
}

#[test]
fn adding_members_makes_one_joint() {
    let (mut app, m) = joint_plate_k();
    let face = chord_top(&app, &m[0]);
    let mut d = joint_plate_dialog(&mut app, face);
    let picked = crate::dialogs_joint_plate::face_pick(&d.inputs).unwrap();
    add_joint(&app, &mut d, &[&m[1], &m[2]]);
    assert!(d.inputs[1].items.is_empty(), "the members pick is cleared for the next");
    let k = joint_plate(&mut d);
    assert_eq!(k.note, None);
    assert_eq!(k.joints.len(), 4);
    let added = k.joints.last().unwrap();
    assert!(added.on && !added.found && added.face == picked, "{added:?}");
    assert_eq!(added.members, [m[1].clone(), m[2].clone()]);
    // The same two again, in either order: nothing more.
    add_joint(&app, &mut d, &[&m[2], &m[1]]);
    assert_eq!(joint_plate(&mut d).joints.len(), 4);
    assert_eq!(joint_plate(&mut d).note.as_deref(), Some(tr!(app, "error.joint_plate_listed")));
    add_joint(&app, &mut d, &[&m[1]]);
    assert_eq!(joint_plate(&mut d).note.as_deref(), Some(tr!(app, "error.joint_plate_members")));
    d.inputs[0].items.clear();
    add_joint(&app, &mut d, &[&m[1], &m[3]]);
    assert_eq!(joint_plate(&mut d).note.as_deref(), Some(tr!(app, "error.joint_plate_face")));
    assert_eq!(joint_plate(&mut d).joints.len(), 4);
}

#[test]
fn a_face_with_no_joints_says_so() {
    let (mut app, m) = joint_plate_frame(&[("Chord", "SHS 100x100x5", &[[[-500, 0], [500, 0]]])]);
    let face = chord_top(&app, &m[0]);
    let mut d = joint_plate_dialog(&mut app, face);
    let k = joint_plate(&mut d);
    assert!(k.joints.is_empty() && k.find_error.is_none(), "{k:?}");
    let (text, _) = crate::dialogs_joint_plate::find_status(&app, k).unwrap();
    assert_eq!(text, tr!(app, "ui.joint_plate.no_joints"));
    assert_eq!(apply_commands(&app, &d).unwrap_err(), tr!(app, "error.joint_plate_none"));
    // The face cleared: what finding said goes with it.
    let k = joint_plate(&mut d);
    k.find_error = Some("an earlier refusal".into());
    d.inputs[0].items.clear();
    let inputs = d.inputs.clone();
    let k = joint_plate(&mut d);
    crate::dialogs_joint_plate::sync(&app, k, &inputs);
    assert!(k.find_error.is_none() && crate::dialogs_joint_plate::find_status(&app, k).is_none(), "{k:?}");
}

#[test]
fn picking_another_face_keeps_the_ticked_and_added_joints() {
    let (mut app, m) = joint_plate_k_and_post();
    let top = chord_top(&app, &m[0]);
    let side = side_face(&app, &m[0], Vec3::new(10.0, -50.0, 0.0));
    let mut d = joint_plate_dialog(&mut app, top.clone());
    let on_top = crate::dialogs_joint_plate::face_pick(&d.inputs).unwrap();
    // The K joint ticked as found; the chord and post added by hand.
    add_joint(&app, &mut d, &[&m[0], &m[4]]);
    let ticked = |d: &mut Dialog| -> Vec<(Vec<String>, Value)> {
        joint_plate(d).joints.iter().filter(|j| j.on).map(|j| (j.members.clone(), j.face.clone())).collect()
    };
    let want = [(vec![m[0].clone(), m[1].clone(), m[2].clone()], on_top.clone()), (vec![m[0].clone(), m[4].clone()], on_top.clone())];
    // The side plane holds only the chord and post's joint, already listed: both stay on the top.
    pick_face(&app, &mut d, &side);
    assert_eq!(ticked(&mut d), want);
    assert_eq!(joint_plate(&mut d).joints.len(), 2, "{:?}", joint_plate(&mut d).joints);
    // Back on the top: the corners listed again, unticked; nothing ticked lost.
    pick_face(&app, &mut d, &top);
    assert_eq!(ticked(&mut d), want);
    assert_eq!(joint_plate(&mut d).joints.len(), 4, "{:?}", joint_plate(&mut d).joints);
}

#[test]
fn joint_plate_dialog_sends_every_setting() {
    let (mut app, m) = joint_plate_k();
    app.run("parameters.add", json!({"name": "t", "expression": "10 mm"})).unwrap();
    let face = chord_top(&app, &m[0]);
    let mut d = joint_plate_dialog(&mut app, face);
    let picked = crate::dialogs_joint_plate::face_pick(&d.inputs).unwrap();
    let k = joint_plate(&mut d);
    k.edges = 1;
    k.sides = 1;
    k.fit = true;
    k.fit_holes = "3".into();
    k.lines = 2;
    k.pattern = 1;
    k.reach = "200 mm".into();
    k.thickness = "t + 2 mm".into();
    k.cutback = "5 mm".into();
    k.setback = "2 mm".into();
    k.hole_diameter = "18 mm".into();
    k.edge_distance = "25 mm".into();
    k.pitch = "50 mm".into();
    k.gauge = "45 mm".into();
    k.end_clearance = "20 mm".into();
    // A member's own reach goes with fitted reaches too (the fit wins); the plate's own reach,
    // hidden while fitted, goes as its default.
    k.joints[0].reach[1] = "300 mm".into();
    let settings = json!({
        "reach": "200 mm", "edges": "arc", "thickness": "t + 2 mm", "sides": "both", "cutback": "5 mm", "setback": "2 mm",
        "lines": "two", "pattern": "staggered", "hole_diameter": "18 mm", "edge_distance": "25 mm", "pitch": "50 mm",
        "gauge": "45 mm", "end_clearance": "20 mm", "fixing": "bolt", "hole_chamfer": "0 mm",
        "weld": {"prep": "square", "angle": "45 deg", "land": "2 mm", "top_chamfer": "0 mm", "overhang": "flare", "process": "gmaw", "finish": "paint"},
    });
    let members = json!([{"body": m[0]}, {"body": m[1], "reach": "300 mm"}, {"body": m[2]}]);
    let with = |fit: Option<u32>| {
        let mut want = settings.clone();
        want["joints"] = json!([{"face": picked, "members": members}]);
        if let Some(n) = fit {
            want["fit_holes"] = json!(n);
            want["reach"] = json!("150 mm");
        }
        want
    };
    let fitted = apply_commands(&app, &d).unwrap();
    assert_eq!(fitted.len(), 1);
    assert_eq!(fitted[0].0, "frame.joint_plate");
    assert_eq!(fitted[0].1, with(Some(3)));
    joint_plate(&mut d).fit = false;
    let typed = apply_commands(&app, &d).unwrap();
    assert_eq!(typed[0].1, with(None));
    run_all(&mut app, fitted);
    let f = app.session.doc.features.last().unwrap();
    let FeatureKind::FrameJointPlate {
        joints,
        reach,
        fit_holes,
        edges,
        thickness,
        sides,
        cutback,
        setback,
        lines,
        pattern,
        hole_diameter,
        edge_distance,
        pitch,
        gauge,
        end_clearance,
        rules,
        ..
    } = &f.kind
    else {
        panic!("{:?}", f.kind)
    };
    assert_eq!(*rules, None);
    use solidcraft_engine::doc::joint_plate as jp;
    assert_eq!(joints.len(), 1);
    assert_eq!(joints[0].members.len(), 3);
    assert_eq!((*fit_holes, *edges, *sides, *lines, *pattern), (Some(3), jp::Edges::Arc, jp::Sides::Both, jp::Lines::Two, jp::Pattern::Staggered));
    let stored: Vec<&str> =
        [reach, thickness, cutback, setback, hole_diameter, edge_distance, pitch, gauge, end_clearance].iter().map(|e| e.as_str()).collect();
    assert_eq!(stored, ["150 mm", "t + 2 mm", "5 mm", "2 mm", "18 mm", "25 mm", "50 mm", "45 mm", "20 mm"]);
}

/// Whether `commands` build in a scratch copy of the design.
fn builds(app: &SolveApp, commands: Vec<(String, Value)>) {
    let mut s = app.session.scratch();
    for (command, params) in commands {
        s.execute(&command, &params).unwrap_or_else(|e| panic!("{command} {params}: {e}"));
    }
}

/// Each listed joint has a card: its tick box shows its members' own reaches, the × takes it off
/// the list, and Add Joint lists the picked members.
#[test]
fn joint_plate_cards_tick_and_remove_their_joints() {
    let (app, m) = joint_plate_k();
    let mut h = tall_harness();
    *h.app = app;
    let face = chord_top(&h.app, &m[0]);
    let mut d = joint_plate_dialog(&mut h.app, face);
    let titles: Vec<String> = joint_plate(&mut d).joints.iter().map(|j| j.members.join(", ")).collect();
    h.app.dialog = Some(d);
    h.frames(3);
    let on = |h: &mut crate::scenario::Harness| joint_plate(h.app.dialog.as_mut().unwrap()).joints.iter().map(|j| j.on).collect::<Vec<_>>();
    assert_eq!(on(&mut h), [true, false, false]);
    let card = |i: usize, part: &str| format!("dialog:reference:joint_plate_joint:{i}/{part}");
    assert!(crate::scenario::rect_of(&card(0, "reach")).is_some() && crate::scenario::rect_of(&card(1, "reach")).is_none());
    let click = |h: &mut crate::scenario::Harness, handle: &str| {
        h.step(&json!({"click": {"handle": handle}})).unwrap_or_else(|e| panic!("{handle}: {e}"));
        h.frames(2);
    };
    click(&mut h, &card(0, "on"));
    assert_eq!(on(&mut h), [false; 3]);
    assert!(crate::scenario::rect_of(&card(0, "reach")).is_none());
    click(&mut h, &card(0, "on"));
    assert_eq!(on(&mut h), [true, false, false]);
    click(&mut h, &format!("dialog:button:{}:×", titles[1]));
    let left: Vec<String> = joint_plate(h.app.dialog.as_mut().unwrap()).joints.iter().map(|j| j.members.join(", ")).collect();
    assert_eq!(left, [titles[0].clone(), titles[2].clone()]);
    h.app.dialog.as_mut().unwrap().inputs[1].items = [&m[1], &m[2]].map(|name| Sel::Body { name: name.clone() }).to_vec();
    h.frames(2);
    click(&mut h, "dialog:action:joint_plate_add");
    assert_eq!(on(&mut h), [true, false, true]);
}

/// A row the dialog hides is sent as its default, so a draft left in it neither refuses the plate
/// nor is saved; fitting needs hole lines, and its count is a whole number however it is written.
#[test]
fn hidden_joint_plate_rows_send_their_defaults() {
    let (mut app, m) = joint_plate_k();
    let face = chord_top(&app, &m[0]);
    let mut d = joint_plate_dialog(&mut app, face);
    let k = joint_plate(&mut d);
    k.reach = "-1 mm".into();
    k.fit = true;
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!((&c[0].1["reach"], &c[0].1["fit_holes"]), (&json!("150 mm"), &json!(2)));
    builds(&app, c);
    // Typed reaches, one line: the gauge typed wrong is hidden.
    let k = joint_plate(&mut d);
    k.fit = false;
    k.reach = "200 mm".into();
    k.gauge = "nope".into();
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(c[0].1["gauge"], "55 mm");
    builds(&app, c);
    // No hole lines: no fit (the reach row shows again), and the hole sizes hidden.
    let k = joint_plate(&mut d);
    k.fit = true;
    k.lines = 0;
    k.hole_diameter = "x".into();
    let c = apply_commands(&app, &d).unwrap();
    assert!(c[0].1.get("fit_holes").is_none(), "{}", c[0].1);
    assert_eq!((&c[0].1["reach"], &c[0].1["hole_diameter"]), (&json!("200 mm"), &json!("22 mm")));
    builds(&app, c);
    // Lines again: the fit and its count come back, "2.0" as the count field steps it.
    let k = joint_plate(&mut d);
    k.lines = 1;
    k.hole_diameter = "22 mm".into();
    k.fit_holes = "2.0".into();
    assert_eq!(apply_commands(&app, &d).unwrap()[0].1["fit_holes"], 2);
    joint_plate(&mut d).fit_holes = "2.5".into();
    assert_eq!(apply_commands(&app, &d).unwrap_err(), tr!(app, "error.joint_plate_fit_holes"));
}

/// The face cleared: the joints found on it go, unless ticked or added.
#[test]
fn clearing_the_face_drops_the_unticked_joints_found_on_it() {
    let (mut app, m) = joint_plate_k();
    let face = chord_top(&app, &m[0]);
    let mut d = joint_plate_dialog(&mut app, face);
    assert_eq!(joint_plate(&mut d).joints.len(), 3);
    d.inputs[0].items.clear();
    let inputs = d.inputs.clone();
    crate::dialogs_joint_plate::sync(&app, joint_plate(&mut d), &inputs);
    let rows: Vec<(Vec<String>, bool)> = joint_plate(&mut d).joints.iter().map(|j| (j.members.clone(), j.on)).collect();
    assert_eq!(rows, [(vec![m[0].clone(), m[1].clone(), m[2].clone()], true)]);
}

/// A plate with more joints than the dialog lists isn't cut down by an edit's OK.
#[test]
fn editing_a_plate_of_too_many_joints_refuses_rather_than_drop_them() {
    let (mut app, m) = joint_plate_k();
    let face = chord_top(&app, &m[0]);
    let d = joint_plate_dialog(&mut app, face);
    let c = apply_commands(&app, &d).unwrap();
    run_all(&mut app, c);
    let f = app.session.doc.features.last().unwrap().clone();
    let mut kind = f.kind.clone();
    let FeatureKind::FrameJointPlate { joints, .. } = &mut kind else { panic!("{kind:?}") };
    let one = joints[0].clone();
    joints.resize(70, one);
    let (k, inputs, extra) = crate::dialogs_joint_plate::for_feature(&app, f.id, &kind, f.component, &solidcraft_engine::doc::IDENTITY).unwrap();
    let Kind::JointPlate(k) = k else { panic!("{k:?}") };
    assert_eq!(k.joints.len(), 64);
    let e = crate::dialogs_joint_plate::commands(&app, &k, &inputs, &extra).unwrap_err();
    assert!(e.contains("70"), "{e}");
    assert_eq!(k.note.as_deref(), Some(e.as_str()));
}

/// An edit keeps the values saved in rows it hides: a plate without hole lines keeps its 18 mm
/// hole and 25 mm edge distance, and a fitted plate its typed reach `2 * 75 mm`, through an
/// unrelated edit of the thickness, so turning hole lines back on, or the fit off, finds them.
#[test]
fn an_edit_keeps_the_values_of_hidden_rows_as_saved() {
    let (mut app, m) = joint_plate_k();
    let face = chord_top(&app, &m[0]);
    let mut d = joint_plate_dialog(&mut app, face);
    let k = joint_plate(&mut d);
    k.lines = 0;
    let c = apply_commands(&app, &d).unwrap();
    run_all(&mut app, c);
    let edit = |app: &SolveApp, change: &dyn Fn(&mut serde_json::Value)| {
        let f = app.session.doc.features.last().unwrap().clone();
        let mut kind = serde_json::to_value(&f.kind).unwrap();
        change(&mut kind);
        let kind: FeatureKind = serde_json::from_value(kind).unwrap();
        let (k, inputs, extra) = crate::dialogs_joint_plate::for_feature(app, f.id, &kind, f.component, &solidcraft_engine::doc::IDENTITY).unwrap();
        let Kind::JointPlate(mut k) = k else { panic!("{k:?}") };
        k.thickness = "12 mm".into();
        crate::dialogs_joint_plate::commands(app, &k, &inputs, &extra).unwrap().remove(0).1
    };
    let sent = edit(&app, &|kind| {
        kind["hole_diameter"] = json!("18 mm");
        kind["edge_distance"] = json!("25 mm");
    });
    assert_eq!((&sent["lines"], &sent["hole_diameter"], &sent["edge_distance"]), (&json!("none"), &json!("18 mm"), &json!("25 mm")), "{sent}");
    let sent = edit(&app, &|kind| {
        kind["lines"] = json!("one");
        kind["fit_holes"] = json!(3);
        kind["reach"] = json!("2 * 75 mm");
    });
    assert_eq!((&sent["fit_holes"], &sent["reach"]), (&json!(3), &json!("2 * 75 mm")), "{sent}");
}

/// A member face selected before Joint Plate starts is its Face pick, which lists the joints.
#[test]
fn a_preselected_member_face_is_the_joint_plates_face() {
    let (mut app, m) = joint_plate_k();
    let face = chord_top(&app, &m[0]);
    app.session.selection.push(face.clone());
    app.start("frame.joint_plate");
    let d = app.dialog.clone().unwrap();
    assert_eq!(d.inputs[0].items, [face]);
    assert!(d.inputs[1].items.is_empty(), "{:?}", d.inputs[1].items);
}

/// A plate on one piece of a face a cut split before it: its edit finds that piece again, so an
/// unchanged OK rebuilds it.
#[test]
fn editing_a_plate_on_a_split_face_keeps_its_piece() {
    for x in [-220, 200] {
        let (mut app, m) = joint_plate_k();
        let cut = json!({"corner": [x, -60, 40], "length": 20, "width": 120, "height": 20, "operation": "cut", "targets": [m[0]]});
        app.run("solid.box", cut).unwrap();
        let point = Vec3::new(10.0, 0.0, 50.0);
        let index = {
            let st = app.session.model.state();
            let b = st.body(&m[0]).unwrap();
            b.body.face_at(point, 1e-6).unwrap()
        };
        let d = joint_plate_dialog(&mut app, Sel::Face { body: m[0].clone(), index, point });
        let c = apply_commands(&app, &d).unwrap();
        run_all(&mut app, c);
        let id = app.session.doc.features.last().unwrap().id;
        assert!(app.session.model.result(id).unwrap().error.is_none(), "{x}");
        let e = edit_dialog(&app, id, None).unwrap();
        let c = apply_commands(&app, &e).unwrap();
        assert_eq!(c[0].0, "timeline.redefine");
        run_all(&mut app, c);
        assert!(app.session.model.result(id).unwrap().error.is_none(), "{x}: {:?}", app.session.model.result(id));
    }
}

/// What `frame.joint_plate.check` says of the open dialog's plate once made.
fn checks_once_made(app: &SolveApp) -> Value {
    let mut s = app.session.scratch();
    let mut name = Value::Null;
    for (command, params) in apply_commands(app, app.dialog.as_ref().unwrap()).unwrap() {
        name = s.execute(&command, &params).unwrap()["name"].clone();
    }
    s.execute("frame.joint_plate.check", &json!({ "feature": name })).unwrap()["checks"].clone()
}

#[test]
fn preview_carries_the_checks_of_the_previewed_plate() {
    let (mut app, m) = joint_plate_k();
    let face = chord_top(&app, &m[0]);
    let d = joint_plate_dialog(&mut app, face);
    app.dialog = Some(d);
    let lines = |app: &SolveApp| crate::dialogs_joint_plate::check_lines(app).into_iter().map(|(t, _)| t).collect::<Vec<_>>();
    // No plate previewed yet: no all-clear.
    assert_eq!(lines(&app), ["…"]);
    settle_preview(&mut app);
    let shown = serde_json::to_value(app.preview.joint_plate_checks.as_ref().unwrap()).unwrap();
    assert_eq!(shown, checks_once_made(&app));
    let texts: Vec<&str> = shown.as_array().unwrap().iter().map(|c| c["text"].as_str().unwrap()).collect();
    // The fillet's toe without a set-back, and the weld runs line; the default 150 mm reach leaves
    // the braces no room for a hole past the chord, said; then a packer line a brace.
    assert_eq!(texts.len(), 6, "{texts:?}");
    assert!(texts[0].starts_with("the fillet's toe reaches 0 mm "), "{texts:?}");
    assert!(texts[1].starts_with("Weld runs: "), "{texts:?}");
    assert!(texts[2..4].iter().all(|t| t.starts_with("No holes fit on ")), "{texts:?}");
    assert!(texts[4..].iter().all(|t| t.starts_with("Packer 10 mm under ")), "{texts:?}");
    // A cited check's source has its own line under it.
    let mut want = texts;
    want.insert(1, "EN 10219-2 Table 3 · checked");
    assert_eq!(lines(&app), want);
    // While the next preview computes, neither the old checks nor an all-clear.
    app.preview.busy = true;
    assert_eq!(lines(&app), ["…"]);
    app.preview.busy = false;
    // Thicker, on both sides: packers over the far plate too.
    let k = joint_plate(app.dialog.as_mut().unwrap());
    k.thickness = "12 mm".into();
    k.sides = 1;
    settle_preview(&mut app);
    let now = serde_json::to_value(app.preview.joint_plate_checks.as_ref().unwrap()).unwrap();
    assert_eq!(now, checks_once_made(&app));
    assert_eq!(now.as_array().unwrap().len(), 8, "{now}");
}

/// The position of bolt `name` in the dialog's list.
fn bolt(name: &str) -> usize {
    solidcraft_engine::doc::joint_rules::bolt_names().iter().position(|n| *n == name).unwrap()
}

/// The K joint's dialog with one hole line, its rule set chosen as the Rules rows choose it.
fn eurocode_dialog(app: &mut SolveApp, m: &[String]) -> Dialog {
    let face = chord_top(app, &m[0]);
    let mut d = joint_plate_dialog(app, face);
    let k = joint_plate(&mut d);
    assert_eq!(k.lines, 1);
    let was = k.rules.clone();
    k.rules.set = 1;
    crate::dialogs_joint_plate::rules_changed(app, k, &was);
    d
}

#[test]
fn choosing_eurocode_fills_the_typical_spacings() {
    let (mut app, m) = joint_plate_k();
    let mut d = eurocode_dialog(&mut app, &m);
    // Long enough for a hole on the chord past the braces: under Enforce a member without one is refused.
    joint_plate(&mut d).reach = "260 mm".into();
    let Kind::JointPlate(k) = &d.kind else { panic!() };
    // M20, d₀ 22: the minimums × 1.25 up to a whole 5 mm.
    assert_eq!([&k.edge_distance, &k.pitch, &k.end_clearance], ["35 mm", "65 mm", "35 mm"]);
    assert_eq!(k.gauge, "70 mm");
    let c = apply_commands(&app, &d).unwrap();
    let p = &c[0].1;
    assert!(p.get("hole_diameter").is_none(), "the hole comes from the bolt: {p}");
    let rules = json!({
        "set": "eurocode", "mode": "enforce", "preset": "typical", "bolt": "M20", "bolt_grade": "8.8", "exc": "exc2",
        "edge_grade": "p1", "holes": "drilled", "exposed": true, "steel": "s355",
    });
    assert_eq!(p["rules"], rules);
    assert_eq!((&p["edge_distance"], &p["pitch"], &p["end_clearance"]), (&json!("35 mm"), &json!("65 mm"), &json!("35 mm")));
    run_all(&mut app, c);
    let FeatureKind::FrameJointPlate { hole_diameter, rules: Some(r), .. } = &app.session.doc.features.last().unwrap().kind else { panic!() };
    assert_eq!((hole_diameter.as_str(), r.bolt.as_str()), ("22 mm", "M20"));
}

#[test]
fn a_bigger_bolt_moves_values_up_under_enforce() {
    // One hole line: the gauge row is hidden, so the gauge isn't moved or noted.
    for (mode, want) in [(0, ["36 mm", "66 mm", "70 mm", "36 mm"]), (1, ["28 mm", "65 mm", "70 mm", "35 mm"])] {
        let (mut app, m) = joint_plate_k();
        let mut d = eurocode_dialog(&mut app, &m);
        let k = joint_plate(&mut d);
        k.rules.preset = 2;
        k.rules.mode = mode;
        k.edge_distance = "28 mm".into();
        let was = k.rules.clone();
        k.rules.bolt = bolt("M27");
        crate::dialogs_joint_plate::rules_changed(&app, k, &was);
        // M27, d₀ 30: e ≥ 36, p ≥ 66, gauge ≥ 72, end ≥ 36.
        assert_eq!([&k.edge_distance, &k.pitch, &k.gauge, &k.end_clearance], want, "mode {mode}");
        let notes: &[&str] =
            if mode == 0 { &["Edge distance 28 → 36 mm for M27", "Pitch 65 → 66 mm for M27", "End clearance 35 → 36 mm for M27"] } else { &[] };
        assert_eq!(k.moved, notes, "mode {mode}");
        assert_eq!(k.rules.preset, 2, "a bump keeps Custom");
    }
}

/// The bump reads a bare number in the design's units, as OK does: in an inch design an edge of
/// "2" (50.8 mm) is over M27's 36 mm and stays.
#[test]
fn the_bump_reads_bare_numbers_in_the_designs_units() {
    let (mut app, m) = joint_plate_k();
    let mut d = eurocode_dialog(&mut app, &m);
    app.session.doc_mut().units = "in".into();
    let k = joint_plate(&mut d);
    k.rules.preset = 2;
    k.edge_distance = "2".into();
    let was = k.rules.clone();
    k.rules.bolt = bolt("M27");
    crate::dialogs_joint_plate::rules_changed(&app, k, &was);
    assert_eq!(k.edge_distance, "2");
    assert!(!k.moved.iter().any(|n| n.starts_with("Edge distance")), "{:?}", k.moved);
}

/// Two staggered lines under Custom and Enforce: M20 → M27 (d₀ 30) moves the pitch 65 → 72, as
/// note 5 keeps two holes of one line 2.4 d₀ = 72 apart too, then the gauge to keep the diagonal
/// pairs 72 apart at that pitch: √(72² − 36²) = 62.35 → 62.4 (note 5's 1.2 d₀ = 36 alone would
/// keep 55). Typing a spacing clears the notes.
#[test]
fn a_bigger_bolt_moves_a_staggered_gauge_with_the_pitch() {
    let (mut app, m) = joint_plate_k();
    let mut d = eurocode_dialog(&mut app, &m);
    let k = joint_plate(&mut d);
    (k.lines, k.pattern, k.rules.preset) = (2, 1, 2);
    [k.edge_distance, k.pitch, k.gauge, k.end_clearance] = ["40 mm", "65 mm", "55 mm", "40 mm"].map(String::from);
    let was = k.rules.clone();
    k.rules.bolt = bolt("M27");
    crate::dialogs_joint_plate::rules_changed(&app, k, &was);
    assert_eq!([&k.edge_distance, &k.pitch, &k.gauge, &k.end_clearance], ["40 mm", "72 mm", "62.4 mm", "40 mm"]);
    assert_eq!(k.moved, ["Pitch 65 → 72 mm for M27", "Gauge 55 → 62.4 mm for M27"]);
    let typed = [k.edge_distance.clone(), k.pitch.clone(), k.gauge.clone(), k.end_clearance.clone()];
    k.pitch = "70 mm".into();
    crate::dialogs_joint_plate::spacings_changed(k, &typed, 1);
    assert!(k.moved.is_empty(), "{:?}", k.moved);
}

/// Review Focus 5: under Enforce every break is listed with its clause and OK is grey; Warn only
/// keeps the typed values, lists them as warnings and enables OK.
#[test]
fn enforce_lists_every_break_and_greys_ok() {
    let (app, m) = joint_plate_k();
    let mut h = crate::scenario::Harness::new();
    *h.app = app;
    let mut d = eurocode_dialog(&mut h.app, &m);
    let k = joint_plate(&mut d);
    k.rules.preset = 2;
    k.pitch = "40 mm".into();
    k.edge_distance = "20 mm".into();
    h.app.dialog = Some(d);
    let breaks = [
        "edge distance 20 mm is under 1.2 d₀ = 26.4 mm (EN 1993-1-8 Table 3.3); make it at least 26.4 mm",
        "pitch 40 mm is under 2.2 d₀ = 48.4 mm (EN 1993-1-8 Table 3.3); make it at least 48.4 mm",
    ];
    for (mode, level, ok) in [(0, joint_plate::Level::Error, 0.0), (1, joint_plate::Level::Warn, 1.0)] {
        joint_plate(h.app.dialog.as_mut().unwrap()).rules.mode = mode;
        h.frame();
        settle_preview(&mut h.app);
        h.frames(2);
        let checks = h.app.preview.joint_plate_checks.clone().unwrap();
        // The fillet's toe on the corner radius (set-back 0) is a warning in both modes.
        let toe = |c: &&joint_plate::Check| c.clause.as_deref() != Some("EN 10219-2 Table 3");
        let broken: Vec<&str> = checks.iter().filter(|c| c.level == level).filter(toe).map(|c| c.text.as_str()).collect();
        assert_eq!(broken, breaks, "mode {mode}: {checks:?}");
        assert!(checks.iter().filter(|c| c.level == level).filter(toe).all(|c| c.clause.as_deref() == Some("EN 1993-1-8 Table 3.3")));
        assert!(!checks.iter().any(|c| c.level == joint_plate::Level::Error && mode == 1), "{checks:?}");
        assert_eq!(h.app.preview.error.is_some(), mode == 0, "{:?}", h.app.preview.error);
        assert_eq!(crate::scenario::count_of("dialog:ok:enabled"), Some(ok), "mode {mode}");
        let k = joint_plate(h.app.dialog.as_mut().unwrap());
        assert_eq!((k.pitch.as_str(), k.edge_distance.as_str(), k.rules.preset), ("40 mm", "20 mm", 2));
        // Each break shows with where it comes from.
        let lines: Vec<String> = crate::dialogs_joint_plate::check_lines(&h.app).into_iter().map(|(t, _)| t).collect();
        let at = lines.iter().position(|l| l == breaks[0]).unwrap();
        assert_eq!(lines[at + 1], "EN 1993-1-8 Table 3.3 · EN 1993-1-8:2005 · checked");
    }
}

#[test]
fn joint_plate_rules_edit_round_trip() {
    let (mut app, m) = joint_plate_k();
    let face = chord_top(&app, &m[0]);
    let mut d = joint_plate_dialog(&mut app, face);
    let k = joint_plate(&mut d);
    let was = k.rules.clone();
    k.rules.set = 1;
    k.rules.bolt = bolt("M24");
    k.rules.mode = 1;
    k.rules.holes = 1;
    k.rules.exposed = false;
    k.rules.bolt_grade = 3;
    k.rules.exc = 2;
    k.rules.edge_grade = 2;
    k.rules.steel = 0;
    crate::dialogs_joint_plate::rules_changed(&app, k, &was);
    let made = apply_commands(&app, &d).unwrap();
    let rules = json!({
        "set": "eurocode", "mode": "warn", "preset": "typical", "bolt": "M24", "bolt_grade": "10.9", "exc": "exc3",
        "edge_grade": "p3", "holes": "punched", "exposed": false, "steel": "s235",
    });
    assert_eq!(made[0].1["rules"], rules);
    run_all(&mut app, made.clone());
    let f = app.session.doc.features.last().unwrap().id;
    let e = edit_dialog(&app, f, None).unwrap();
    let c = apply_commands(&app, &e).unwrap();
    assert_eq!(c[0].0, "timeline.redefine");
    assert_eq!(c[0].1["params"], made[0].1);
}

/// The K joint's dialog with fixing `fixing` (an index of the Fixing row) under None or Eurocode
/// (`set`), a rivet's or plug's hole typed 18 mm and a setscrew's M16 thread in a 18 mm hole
/// without a set.
fn fixing_dialog(app: &mut SolveApp, m: &[String], fixing: usize, set: bool) -> Dialog {
    let mut d = if set { eurocode_dialog(app, m) } else { joint_plate_dialog(app, chord_top(app, &m[0])) };
    let k = joint_plate(&mut d);
    k.fixing = fixing;
    k.hole_diameter = "18 mm".into();
    k.thread = crate::dialogs_joint_plate::threads().iter().position(|t| t == "M16").unwrap();
    d
}

/// Each fixing sends what the command takes for it, with and without a rule set, and the engine
/// makes every one: the hole typed for a rivet or plug weld (no bolt, Custom); a setscrew's
/// thread and clearance hole without a set, the set's bolt with one; a bolt as before.
#[test]
fn each_fixing_sends_its_parameters() {
    let (mut app, m) = joint_plate_k();
    let threads = crate::dialogs_joint_plate::threads();
    assert_eq!((threads.first().map(String::as_str), threads.last().map(String::as_str)), (Some("M3"), Some("M36")));
    assert!(threads.iter().all(|t| !t.contains('x')), "coarse only: {threads:?}");
    // Without a set a setscrew starts at M20, which fits the default 22 mm hole.
    let default = crate::dialogs_joint_plate::JointPlate::default();
    assert_eq!((threads.get(default.thread).map(String::as_str), default.hole_diameter.as_str()), (Some("M20"), "22 mm"));
    for set in [false, true] {
        for (fixing, word) in ["bolt", "rivet", "setscrew", "plug_weld"].into_iter().enumerate() {
            let mut d = fixing_dialog(&mut app, &m, fixing, set);
            // Warn only: a setscrew in the chord's 5 mm wall breaks 8.8 in S355's 1.11 d
            // engagement, which Enforce refuses; the parameters are what's tested here.
            joint_plate(&mut d).rules.mode = 1;
            let c = apply_commands(&app, &d).unwrap();
            let p = &c[0].1;
            let at = format!("{word}, set {set}: {p}");
            assert_eq!(p["fixing"], json!(word), "{at}");
            let typed = matches!(word, "rivet" | "plug_weld");
            assert_eq!(p.get("hole_diameter").is_some(), !set || typed, "{at}");
            if typed || !set {
                assert_eq!(p["hole_diameter"], json!("18 mm"), "{at}");
            }
            assert_eq!(p.get("thread"), (word == "setscrew" && !set).then_some(&json!("M16")), "{at}");
            if set {
                let r = &p["rules"];
                assert_eq!(r["steel"], json!("s355"), "{at}");
                assert_eq!(r.get("bolt").is_some(), !typed, "{at}");
                assert_eq!(r["preset"], json!(if typed { "custom" } else { "typical" }), "{at}");
            } else {
                assert!(p.get("rules").is_none(), "{at}");
            }
            // The engine takes what the dialog sends: the plate is made.
            let mut s = app.session.scratch();
            let made = s.execute(&c[0].0, p).unwrap_or_else(|e| panic!("{at}: {e}"));
            let f = s.doc.features.last().unwrap();
            let FeatureKind::FrameJointPlate { fixing: stored, .. } = &f.kind else { panic!("{at}") };
            assert_eq!(serde_json::to_value(stored).unwrap(), json!(word), "{at}: {made}");
        }
    }
}

/// The preview runs the command, so its after-state has the chord cut by the fixing: a bolt's
/// holes through both walls add faces a plug weld's (plate only) doesn't.
#[test]
fn the_preview_shows_the_member_cuts() {
    let (mut app, m) = joint_plate_k();
    let faces = |st: &solidcraft_engine::doc::ModelState| st.body(&m[0]).unwrap().body.face_count();
    let before = faces(&app.session.model.state());
    let mut after = Vec::new();
    for fixing in [0, 3] {
        let d = fixing_dialog(&mut app, &m, fixing, false);
        let commands = apply_commands(&app, &d).unwrap();
        let preview = app.session.preview_visible_world(&commands).unwrap();
        after.push(faces(&preview.after));
    }
    assert!(after[0] > before, "a bolt cuts the chord: {before} → {after:?}");
    assert_eq!(after[1], before, "a plug weld leaves the chord: {after:?}");
}

/// Rivet → bolt under Custom and Enforce moves a spacing under the bolt's minimum up, as a bolt
/// change does: edge 20 → 26.4 for M20.
#[test]
fn a_rivet_turned_bolt_moves_values_up_under_enforce() {
    let (mut app, m) = joint_plate_k();
    let mut d = fixing_dialog(&mut app, &m, 1, true);
    let k = joint_plate(&mut d);
    (k.rules.preset, k.rules.mode) = (2, 0);
    k.edge_distance = "20 mm".into();
    k.fixing = 0;
    crate::dialogs_joint_plate::fixing_changed(&app, k);
    assert_eq!(k.edge_distance, "26.4 mm");
    assert_eq!(k.moved, ["Edge distance 20 → 26.4 mm for M20"]);
}

/// Editing a plate brings back its fixing, a setscrew's thread and the steel grade, and sends the
/// same command again.
#[test]
fn edit_keeps_the_fixing() {
    for (fixing, set) in [(2, false), (1, true), (3, true), (2, true)] {
        let (mut app, m) = joint_plate_k();
        let mut d = fixing_dialog(&mut app, &m, fixing, set);
        joint_plate(&mut d).rules.steel = 4;
        // Long enough for a hole on the chord past the braces: under Enforce a member without one is refused.
        joint_plate(&mut d).reach = "260 mm".into();
        let made = apply_commands(&app, &d).unwrap();
        run_all(&mut app, made.clone());
        let f = app.session.doc.features.last().unwrap().id;
        let mut e = edit_dialog(&app, f, None).unwrap();
        let k = joint_plate(&mut e);
        let thread = crate::dialogs_joint_plate::threads().iter().position(|t| t == "M16").unwrap();
        assert_eq!(k.fixing, fixing, "set {set}");
        if !set {
            assert_eq!(k.thread, thread);
        } else {
            assert_eq!(k.rules.steel, 4);
        }
        let c = apply_commands(&app, &e).unwrap();
        assert_eq!(c[0].0, "timeline.redefine");
        assert_eq!(c[0].1["params"], made[0].1, "fixing {fixing}, set {set}");
    }
    // A thread stored in another spelling ("M24x3", from an older build) is still M24, not the
    // default M20 or the M16 it was made with.
    let (mut app, m) = joint_plate_k();
    let d = fixing_dialog(&mut app, &m, 2, false);
    let made = apply_commands(&app, &d).unwrap();
    run_all(&mut app, made);
    let f = app.session.doc.features.last().unwrap().id;
    let Some(FeatureKind::FrameJointPlate { thread, hole_diameter, .. }) = app.session.doc_mut().feature_mut(f).map(|f| &mut f.kind) else {
        panic!("a joint plate")
    };
    *thread = Some("M24x3".into());
    *hole_diameter = "26 mm".into();
    let mut e = edit_dialog(&app, f, None).unwrap();
    let k = joint_plate(&mut e);
    assert_eq!(crate::dialogs_joint_plate::threads().get(k.thread).map(String::as_str), Some("M24"));
    assert_eq!(apply_commands(&app, &e).unwrap()[0].1["params"]["thread"], json!("M24"));
}

/// A setscrew's thread is the rule set's bolt under a set: no Thread row then, and the hole shows
/// as the bolt's. Without a set the Thread row is there; a rivet's hole is typed under a set, with
/// no Bolt, Bolt Grade or Preset row, and a plug weld has no Bolt Grade either.
#[test]
fn setscrew_under_a_rule_set_has_no_thread_row() {
    use crate::scenario::rect_of;
    let (app, m) = joint_plate_k();
    let mut h = crate::scenario::Harness::new();
    *h.app = app;
    h.call("ui.resize", json!({"width": 1600, "height": 1200}));
    let rows = |h: &mut crate::scenario::Harness, d: Dialog| {
        h.app.dialog = Some(d);
        h.frames(3);
        ["Thread", "Plate hole diameter", "Rivet Hole", "Bolt", "Preset", "Steel Grade", "Fixing", "Bolt Grade"]
            .map(|label| rect_of(&format!("dialog:row:{label}")).is_some())
    };
    let none = fixing_dialog(&mut h.app, &m, 2, false);
    assert_eq!(rows(&mut h, with_rules(none)), [true, true, false, false, false, false, true, false]);
    let set = fixing_dialog(&mut h.app, &m, 2, true);
    assert_eq!(rows(&mut h, with_rules(set)), [false, true, false, true, true, true, true, true]);
    let rivet = fixing_dialog(&mut h.app, &m, 1, true);
    assert_eq!(rows(&mut h, with_rules(rivet)), [false, false, true, false, false, true, true, false]);
    let plug = fixing_dialog(&mut h.app, &m, 3, true);
    assert!(!rows(&mut h, with_rules(plug))[7], "no Bolt Grade for a plug weld");
}

/// The K joint in a harness whose window shows the whole Joint Plate dialog.
fn weld_harness() -> (crate::scenario::Harness, Vec<String>) {
    let (app, m) = joint_plate_k();
    let mut h = crate::scenario::Harness::new();
    *h.app = app;
    h.call("ui.resize", json!({"width": 1600, "height": 1200}));
    (h, m)
}

/// Dialog `d` with its Rules section shown, which the app hides while standards are disabled.
fn with_rules(mut d: Dialog) -> Dialog {
    joint_plate(&mut d).rules_shown = true;
    d
}

/// Which of `labels` dialog `d` shows as rows once drawn.
fn shown_rows<const N: usize>(h: &mut crate::scenario::Harness, d: Dialog, labels: [&str; N]) -> [bool; N] {
    h.app.dialog = Some(d);
    h.frames(3);
    labels.map(|label| crate::scenario::rect_of(&format!("dialog:row:{label}")).is_some())
}

/// A square edge shows its fillet leg; a bevel from either face shows its angle and land instead.
#[test]
fn edges_and_weld_rows_follow_the_preparation() {
    let (mut h, m) = weld_harness();
    let labels = ["Weld Preparation", "Fillet Leg z", "Bevel Angle β", "Land", "Top Edge Chamfer", "Under the Overhang", "Finish"];
    for (prep, square) in [(0, true), (1, false), (2, false)] {
        let face = chord_top(&h.app, &m[0]);
        let mut d = joint_plate_dialog(&mut h.app, face);
        joint_plate(&mut d).prep = prep;
        assert_eq!(shown_rows(&mut h, d, labels), [true, square, !square, !square, true, true, true], "prep {prep}");
    }
}

/// The welding process is for the flare-bevel weld under the overhang only.
#[test]
fn process_row_shows_only_with_flare() {
    let (mut h, m) = weld_harness();
    for (overhang, shown) in [(0, true), (1, false)] {
        let face = chord_top(&h.app, &m[0]);
        let mut d = joint_plate_dialog(&mut h.app, face);
        joint_plate(&mut d).overhang = overhang;
        assert_eq!(shown_rows(&mut h, d, ["Welding Process", "Finish"]), [shown, true], "overhang {overhang}");
    }
}

/// The Hole Chamfer row is in Holes for hole lines of bolts or rivets; with no lines or for a plug
/// weld it hides and the command gets none (it refuses one there). The engine makes each plate.
#[test]
fn hole_chamfer_row_hides_for_plug_welds_and_no_holes() {
    let (mut h, m) = weld_harness();
    for (lines, fixing, shown) in [(1, 0, true), (2, 1, true), (1, 3, false), (0, 0, false)] {
        let mut d = fixing_dialog(&mut h.app, &m, fixing, false);
        let k = joint_plate(&mut d);
        k.lines = lines;
        k.hole_chamfer = "1 mm".into();
        let c = apply_commands(&h.app, &d).unwrap();
        let at = format!("lines {lines}, fixing {fixing}");
        assert_eq!(c[0].1.get("hole_chamfer"), shown.then_some(&json!("1 mm")), "{at}");
        h.app.session.scratch().execute(&c[0].0, &c[0].1).unwrap_or_else(|e| panic!("{at}: {e}"));
        assert_eq!(shown_rows(&mut h, d, ["Hole Chamfer"]), [shown], "{at}");
        // Hidden, the value typed is kept for when the row comes back.
        assert_eq!(joint_plate(h.app.dialog.as_mut().unwrap()).hole_chamfer, "1 mm");
    }
}

/// OK sends the whole `weld` as typed, expressions and all, and the plate stores it; an empty leg
/// is left out (min(6 mm, t)).
#[test]
fn the_dialog_runs_the_weld_params() {
    let (mut app, m) = joint_plate_k();
    app.run("parameters.add", json!({"name": "t", "expression": "10 mm"})).unwrap();
    let mut d = fixing_dialog(&mut app, &m, 0, false);
    let default = apply_commands(&app, &d).unwrap()[0].1["weld"].clone();
    assert_eq!(
        default,
        json!({"prep": "square", "angle": "45 deg", "land": "2 mm", "top_chamfer": "0 mm", "overhang": "flare", "process": "gmaw", "finish": "paint"})
    );
    let k = joint_plate(&mut d);
    k.thickness = "t".into();
    (k.prep, k.overhang, k.process, k.finish) = (1, 1, 1, 1);
    k.leg = "5 mm".into();
    k.angle = "40 deg".into();
    k.land = "1.5 mm".into();
    k.top_chamfer = "t / 5".into();
    k.hole_chamfer = "1 mm".into();
    let c = apply_commands(&app, &d).unwrap();
    let weld = json!({
        "prep": "bevel_top", "leg": "5 mm", "angle": "40 deg", "land": "1.5 mm", "top_chamfer": "t / 5",
        "overhang": "none", "process": "smaw", "finish": "galvanized",
    });
    assert_eq!((&c[0].1["weld"], &c[0].1["hole_chamfer"]), (&weld, &json!("1 mm")));
    run_all(&mut app, c);
    let FeatureKind::FrameJointPlate { weld: stored, hole_chamfer, .. } = &app.session.doc.features.last().unwrap().kind else { panic!() };
    assert_eq!((serde_json::to_value(stored).unwrap(), hole_chamfer.as_str()), (weld, "1 mm"));
}

/// Ruling 11: Eurocode under Enforce moves a fillet leg under 3/0.7 mm up to 4.29 mm with a note;
/// Warn only keeps it. Under Enforce, edge grade P3 moves the top edge chamfer up to 2 mm. An
/// empty leg is min(6 mm, t); a bevel's hidden leg isn't moved. The plate as moved is made. On a
/// plate too thin for the minimum, neither goes past its hard limit (the leg the thickness, the
/// chamfer a third of it), and the note says the plate it needs.
#[test]
fn enforce_bumps_the_leg_to_the_en_minimum() {
    let (mut app, m) = joint_plate_k();
    let face = chord_top(&app, &m[0]);
    let mut d = joint_plate_dialog(&mut app, face);
    let change = |app: &SolveApp, k: &mut crate::dialogs_joint_plate::JointPlate, f: &dyn Fn(&mut crate::dialogs_joint_plate::Rules)| {
        let was = k.rules.clone();
        f(&mut k.rules);
        crate::dialogs_joint_plate::rules_changed(app, k, &was);
    };
    let k = joint_plate(&mut d);
    // Long enough for a hole on every member: under Enforce one without is refused.
    k.reach = "260 mm".into();
    k.leg = "4 mm".into();
    k.top_chamfer = "1 mm".into();
    change(&app, k, &|r| (r.set, r.mode) = (1, 1));
    assert_eq!((k.leg.as_str(), k.weld_moved.len()), ("4 mm", 0), "Warn only keeps it");
    change(&app, k, &|r| r.mode = 0);
    assert_eq!(k.leg, "4.29 mm");
    assert_eq!(k.weld_moved, ["Fillet leg 4 → 4.29 mm for EN 1993-1-8 4.5.2"]);
    change(&app, k, &|r| r.edge_grade = 2);
    assert_eq!((k.leg.as_str(), k.top_chamfer.as_str()), ("4.29 mm", "2 mm"));
    assert_eq!(k.weld_moved, ["Top edge chamfer 1 → 2 mm for edge grade P3"]);
    let c = apply_commands(&app, &d).unwrap();
    app.session.scratch().execute(&c[0].0, &c[0].1).unwrap();
    // An empty leg on a 4 mm plate is 4 mm, which can't reach 4.29 mm: it stays the thickness.
    let k = joint_plate(&mut d);
    k.leg.clear();
    k.thickness = "4 mm".into();
    change(&app, k, &|r| r.set = 0);
    change(&app, k, &|r| r.set = 1);
    assert_eq!(k.leg, "");
    assert_eq!(k.weld_moved, ["Fillet leg 4 → 4 mm, the plate's thickness: EN 1993-1-8 4.5.2 needs a plate at least 4.29 mm thick"]);
    // A leg typed under it goes up to the thickness (the empty leg), not past it.
    k.leg = "3 mm".into();
    change(&app, k, &|r| r.set = 0);
    change(&app, k, &|r| r.set = 1);
    assert_eq!(k.leg, "");
    assert_eq!(k.weld_moved, ["Fillet leg 3 → 4 mm, the plate's thickness: EN 1993-1-8 4.5.2 needs a plate at least 4.29 mm thick"]);
    // A bevel's leg doesn't apply: kept.
    k.leg = "3 mm".into();
    k.prep = 1;
    change(&app, k, &|r| r.set = 0);
    change(&app, k, &|r| r.set = 1);
    assert_eq!((k.leg.as_str(), k.weld_moved.len()), ("3 mm", 0));
    // P3 on the 4 mm plate: the chamfer stops at a third of it.
    k.top_chamfer = "1 mm".into();
    change(&app, k, &|r| r.edge_grade = 0);
    change(&app, k, &|r| r.edge_grade = 2);
    assert_eq!(k.top_chamfer, "1.33 mm");
    assert_eq!(k.weld_moved, ["Top edge chamfer 1 → 1.33 mm, a third of the plate's thickness: edge grade P3 needs a plate at least 6 mm thick"]);
}

/// Editing a plate brings back its weld and hole chamfer as stored, expressions shown as typed, and
/// sends them again.
#[test]
fn editing_a_plate_keeps_its_weld() {
    let (mut app, m) = joint_plate_k();
    app.run("parameters.add", json!({"name": "t", "expression": "10 mm"})).unwrap();
    let mut d = fixing_dialog(&mut app, &m, 0, false);
    let k = joint_plate(&mut d);
    (k.prep, k.overhang, k.process, k.finish) = (2, 0, 1, 1);
    k.leg = "5 mm".into();
    k.angle = "50 deg".into();
    k.land = "1 mm".into();
    k.top_chamfer = "t / 4".into();
    k.hole_chamfer = "1.5 mm".into();
    let made = apply_commands(&app, &d).unwrap();
    run_all(&mut app, made.clone());
    let f = app.session.doc.features.last().unwrap().id;
    let mut e = edit_dialog(&app, f, None).unwrap();
    let k = joint_plate(&mut e);
    assert_eq!((k.prep, k.overhang, k.process, k.finish), (2, 0, 1, 1));
    assert_eq!([&k.leg, &k.angle, &k.land, &k.top_chamfer, &k.hole_chamfer], ["5 mm", "50 deg", "1 mm", "t / 4", "1.5 mm"]);
    let c = apply_commands(&app, &e).unwrap();
    assert_eq!(c[0].0, "timeline.redefine");
    assert_eq!(c[0].1["params"], made[0].1);
}

/// The overlay draws one stroke per weld run of a shown plate, dashed for a run under the plate,
/// and nothing for a hidden plate.
#[test]
fn weld_runs_are_drawn_for_visible_plates() {
    let (mut app, m) = joint_plate_k();
    let face = chord_top(&app, &m[0]);
    let d = joint_plate_dialog(&mut app, face);
    let made = apply_commands(&app, &d).unwrap();
    run_all(&mut app, made);
    let st = crate::open_meshing::shown_world(&app);
    let welds = &st.joint_welds;
    let strokes = crate::viewport::weld_strokes(welds, |b| app.body_visible(b));
    assert_eq!(strokes.len(), welds.len(), "{welds:?}");
    for ((points, dashed), w) in strokes.iter().zip(welds) {
        assert_eq!((*points, *dashed), (w.points.as_slice(), w.hidden));
    }
    assert!(strokes.iter().any(|s| s.1) && strokes.iter().any(|s| !s.1), "solid along the edges, dashed under the overhang: {welds:?}");
    let plate = welds[0].plate.clone();
    app.session.visibility.hidden_bodies.push(plate.clone());
    assert!(!app.body_visible(&plate));
    let others = welds.iter().filter(|w| w.plate != plate).count();
    assert_eq!(crate::viewport::weld_strokes(welds, |b| app.body_visible(b)).len(), others);
}

/// A hidden weld run with an end far off screen is cut to the view before it is dashed: a shape
/// for each dash in view, not for each of the line's.
#[test]
fn a_hidden_weld_run_is_dashed_only_in_view() {
    let clip = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 400.0));
    let stroke = egui::Stroke::new(2.0, egui::Color32::WHITE);
    let run = vec![egui::pos2(10.0, 200.0), egui::pos2(1e6, 200.0)];
    let dashes = crate::viewport::weld_shapes(run.clone(), true, clip, stroke).len();
    assert!((1..=600 / 7 + 6).contains(&dashes), "{dashes} dashes");
    assert_eq!(crate::viewport::weld_shapes(run, false, clip, stroke).len(), 1);
}

/// A company set tightening Eurocode: edge and pitch × 1.1, the bolts given, any thickness.
fn company(name: &str, bolts: &[&str]) -> solidcraft_engine::doc::joint_rules::Company {
    solidcraft_engine::doc::joint_rules::Company {
        name: name.into(),
        base: solidcraft_engine::doc::joint_rules::Set::Eurocode,
        edge_factor: 1.1,
        pitch_factor: 1.1,
        bolts: bolts.iter().map(|b| b.to_string()).collect(),
        thicknesses: Vec::new(),
        punching: true,
    }
}

/// The preferences' company sets, replaced by `sets`.
fn company_sets(app: &mut SolveApp, sets: &[solidcraft_engine::doc::joint_rules::Company]) {
    app.preferences.joint_rule_sets = crate::joint_rule_sets::Library::default();
    for set in sets {
        app.preferences.joint_rule_sets.add(set.clone()).unwrap();
    }
}

/// Choosing entry `i` of the set picker, as the Rules rows do.
fn choose_set(app: &SolveApp, k: &mut crate::dialogs_joint_plate::JointPlate, i: usize) {
    let was = k.rules.clone();
    crate::dialogs_joint_plate::choose_set(app, &mut k.rules, i);
    crate::dialogs_joint_plate::rules_changed(app, k, &was);
}

/// Review Focus 4, Ruling 7: a company set chosen under Custom and Enforce whose bolts leave out
/// M20 moves the bolt to the next size up it lists, noted, and the spacings up to its tightened
/// minimums (M24, d₀ 26: edge and end 1.2 × 26 × 1.1 = 34.32, rounded up to 34.4 (ruling 4), pitch
/// 2.2 × 26 × 1.1 = 62.92 under the 65 typed). With no bigger size listed, the bolt takes the largest.
#[test]
fn company_set_moves_the_bolt_into_its_list() {
    let (mut app, m) = joint_plate_k();
    company_sets(&mut app, &[company("Acme", &["M16", "M24"]), company("Small", &["M12", "M16"])]);
    let mut d = eurocode_dialog(&mut app, &m);
    let k = joint_plate(&mut d);
    k.rules.preset = 2;
    [k.edge_distance, k.pitch, k.end_clearance] = ["30 mm", "65 mm", "30 mm"].map(String::from);
    let (sets, chosen) = crate::dialogs_joint_plate::set_choices(&app, &k.rules, k.step.is_some());
    assert_eq!(
        (sets.as_slice(), chosen),
        (["None", "Eurocode (draft)", "AISC (draft)", "AS (draft)", "Timber (draft)", "Acme", "Small"].map(String::from).as_slice(), 1)
    );
    choose_set(&app, k, COMPANY);
    assert_eq!(k.rules.company, Some(company("Acme", &["M16", "M24"])));
    assert_eq!(k.rules.bolt, bolt("M24"));
    assert_eq!([&k.edge_distance, &k.pitch, &k.end_clearance], ["34.4 mm", "65 mm", "34.4 mm"]);
    assert_eq!(k.moved, ["Bolt M20 → M24 for Acme", "Edge distance 30 → 34.4 mm for M24", "End clearance 30 → 34.4 mm for M24"]);
    choose_set(&app, k, COMPANY + 1);
    assert_eq!(k.rules.bolt, bolt("M16"));
    assert_eq!(k.moved, ["Bolt M24 → M16 for Small"]);
    // Back to Eurocode: M16 is taken, nothing moves.
    choose_set(&app, k, 1);
    assert_eq!((k.rules.company.as_ref(), k.rules.bolt), (None, bolt("M16")));
    assert!(k.moved.is_empty(), "{:?}", k.moved);
}

/// The set picker's built-in sets: None, Eurocode, AISC, AS.
const AISC: usize = 2;
const AS: usize = 3;
/// The set picker's first company set, after the built-in sets.
const COMPANY: usize = crate::dialogs_fabrication_rules::BUILT_IN.len();

/// The rules the dialog sends, by key.
fn sent_rules(app: &SolveApp, d: &Dialog, keys: &[&str]) -> Vec<Value> {
    let c = apply_commands(app, d).unwrap();
    keys.iter().map(|key| c[0].1["rules"][key].clone()).collect()
}

/// Review Focus 5, ruling 13: switching sets keeps the bolt the new set takes (M20 from Eurocode to
/// AS) and takes M20 for one it doesn't (M14 isn't in AISC's Table J3.3M), noted; the grade and
/// steel go to the new set's defaults and the preset refills, nothing left blank. The engine makes
/// each plate the dialog sends.
#[test]
fn switching_sets_keeps_or_resets_the_bolt() {
    let (mut app, m) = joint_plate_k();
    let mut d = eurocode_dialog(&mut app, &m);
    // Long enough for a hole on every member: under Enforce one without is refused.
    joint_plate(&mut d).reach = "260 mm".into();
    let k = joint_plate(&mut d);
    choose_set(&app, k, AS);
    assert_eq!((k.rules.bolt, k.moved.len()), (bolt("M20"), 0), "{:?}", k.moved);
    // AS Typical, sheared edges: 1.75 × 20 = 35 → 45, 2.5 × 20 = 50 → 65.
    assert_eq!([&k.edge_distance, &k.pitch, &k.gauge, &k.end_clearance], ["45 mm", "65 mm", "65 mm", "45 mm"]);
    assert_eq!(sent_rules(&app, &d, &["set", "bolt", "bolt_grade", "steel"]), [json!("as"), json!("M20"), json!("8.8/s"), json!("c350l0")]);
    let c = apply_commands(&app, &d).unwrap();
    app.session.scratch().execute(&c[0].0, &c[0].1).unwrap();
    // M14 under AS, then AISC: M20, A325 and A500C; Typical refills from Table J3.4M's 26 mm edge
    // and 2⅔ d = 53.33 (→ 35, 70).
    let k = joint_plate(&mut d);
    let was = k.rules.clone();
    k.rules.bolt = bolt("M14");
    crate::dialogs_joint_plate::rules_changed(&app, k, &was);
    assert_eq!(k.edge_distance, "35 mm", "AS M14: 1.75 × 14 = 24.5 → 35");
    choose_set(&app, k, AISC);
    assert_eq!(k.rules.bolt, bolt("M20"));
    assert_eq!(k.moved, ["Bolt M14 → M20 for AISC (draft)"]);
    assert_eq!([&k.edge_distance, &k.pitch, &k.gauge, &k.end_clearance], ["35 mm", "70 mm", "70 mm", "35 mm"]);
    assert_eq!(sent_rules(&app, &d, &["set", "bolt", "bolt_grade", "steel"]), [json!("aisc"), json!("M20"), json!("a325"), json!("a500c")]);
    let c = apply_commands(&app, &d).unwrap();
    app.session.scratch().execute(&c[0].0, &c[0].1).unwrap();
    // Back to Eurocode: 8.8 and S355 again.
    let k = joint_plate(&mut d);
    choose_set(&app, k, 1);
    assert_eq!(sent_rules(&app, &d, &["set", "bolt", "bolt_grade", "steel"]), [json!("eurocode"), json!("M20"), json!("8.8"), json!("s355")]);
}

/// Edge Cutting shows under AS only and Execution Class under Eurocode only (ruling 12). Machine
/// cutting refills AS's Typical edge and end (1.5 × 20 = 30 → 40) and is sent.
#[test]
fn edge_cutting_row_only_under_as() {
    let (mut h, m) = weld_harness();
    for (set, shown) in [(1, [false, true]), (AISC, [false, false]), (AS, [true, false])] {
        let mut d = eurocode_dialog(&mut h.app, &m);
        choose_set(&h.app, joint_plate(&mut d), set);
        assert_eq!(shown_rows(&mut h, with_rules(d), ["Edge Cutting", "Execution Class", "Steel Grade"]), [shown[0], shown[1], true], "set {set}");
    }
    let mut d = eurocode_dialog(&mut h.app, &m);
    let k = joint_plate(&mut d);
    choose_set(&h.app, k, AS);
    assert_eq!(sent_rules(&h.app, &d, &["edge_cut"]), [Value::Null], "sheared is the command's default");
    let k = joint_plate(&mut d);
    let was = k.rules.clone();
    k.rules.edge_cut = 1;
    crate::dialogs_joint_plate::rules_changed(&h.app, k, &was);
    assert_eq!([&k.edge_distance, &k.end_clearance], ["40 mm", "40 mm"]);
    assert_eq!(sent_rules(&h.app, &d, &["edge_cut"]), [json!("machine")]);
}

/// Ruling 4: under AISC, Custom and Enforce, a 40 mm pitch moves up to 2⅔ × 20 = 53.33, rounded up
/// to 53.4 mm, with a note, and the plate as moved passes its own checks. 1/2 in's edge (Table
/// J3.4's 3/4 in = 19.05 mm) is 19.1 mm from the bump and from the Minimum preset alike.
#[test]
fn enforce_bump_rounds_up_under_aisc() {
    let (mut app, m) = joint_plate_k();
    let mut d = eurocode_dialog(&mut app, &m);
    // Long enough for a hole on every member: under Enforce one without is refused.
    joint_plate(&mut d).reach = "260 mm".into();
    let k = joint_plate(&mut d);
    k.rules.preset = 2;
    k.pitch = "40 mm".into();
    choose_set(&app, k, AISC);
    assert_eq!(k.pitch, "53.4 mm");
    assert_eq!(k.moved, ["Pitch 40 → 53.4 mm for M20"]);
    assert_eq!([&k.edge_distance, &k.end_clearance], ["35 mm", "35 mm"], "over Table J3.4M's 26 mm: kept");
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(c[0].1["rules"]["mode"], json!("enforce"));
    app.session.scratch().execute(&c[0].0, &c[0].1).unwrap();
    let k = joint_plate(&mut d);
    k.edge_distance = "15 mm".into();
    let was = k.rules.clone();
    k.rules.bolt = bolt("1/2 in");
    crate::dialogs_joint_plate::rules_changed(&app, k, &was);
    assert_eq!(k.edge_distance, "19.1 mm");
    assert!(k.moved.contains(&"Edge distance 15 → 19.1 mm for 1/2 in".to_string()), "{:?}", k.moved);
    let was = k.rules.clone();
    k.rules.preset = 0;
    crate::dialogs_joint_plate::rules_changed(&app, k, &was);
    assert_eq!(k.edge_distance, "19.1 mm", "Minimum");
}

/// Ruling 11 under AISC: a 4 mm fillet leg on a 10 mm plate moves up to Table J2.4's 5 mm, noted;
/// on a 6.5 mm plate J2.2b holds the leg at 4.5 mm, under J2.4's 5, so it is left alone with no
/// note (the checks say why). The leg's hint is AISC's default. The engine makes each plate.
#[test]
fn enforce_bumps_the_leg_under_aisc() {
    let (mut app, m) = joint_plate_k();
    let mut d = eurocode_dialog(&mut app, &m);
    // Long enough for a hole on every member: under Enforce one without is refused.
    joint_plate(&mut d).reach = "260 mm".into();
    let change = |app: &SolveApp, k: &mut crate::dialogs_joint_plate::JointPlate, f: &dyn Fn(&mut crate::dialogs_joint_plate::Rules)| {
        let was = k.rules.clone();
        f(&mut k.rules);
        crate::dialogs_joint_plate::rules_changed(app, k, &was);
    };
    for (t, leg, notes) in [("10 mm", "5 mm", vec!["Fillet leg 4 → 5 mm for AISC 360-22 Table J2.4"]), ("6.5 mm", "4 mm", vec![])] {
        let k = joint_plate(&mut d);
        k.thickness = t.into();
        k.leg = "4 mm".into();
        change(&app, k, &|r| r.set = 0);
        change(&app, k, &|r| (r.set, r.mode) = (AISC, 0));
        assert_eq!(k.leg, leg, "t {t}");
        assert_eq!(k.weld_moved, notes, "t {t}");
        let c = apply_commands(&app, &d).unwrap();
        app.session.scratch().execute(&c[0].0, &c[0].1).unwrap_or_else(|e| panic!("t {t}: {e}"));
    }
    let hint = tr(crate::dialogs_joint_plate::leg_hint(&joint_plate(&mut d).rules));
    assert_eq!(hint, "6 mm, or J2.2b's greatest along the plate's edge if smaller");
}

/// Review Focus 2: a plate keeps its company set after preferences change or delete it. The
/// command sends the set in full with its base; the edit lists the stored set by name, chosen,
/// and sends it unchanged.
#[test]
fn edit_keeps_a_company_set_missing_from_preferences() {
    let acme = company("Acme", &["M16", "M20", "M24"]);
    let (mut app, m) = joint_plate_k();
    company_sets(&mut app, std::slice::from_ref(&acme));
    let mut d = eurocode_dialog(&mut app, &m);
    choose_set(&app, joint_plate(&mut d), COMPANY);
    // Long enough for a hole on the chord past the braces: under Enforce a member without one is refused.
    joint_plate(&mut d).reach = "260 mm".into();
    let made = apply_commands(&app, &d).unwrap();
    assert_eq!(made[0].1["rules"]["set"], "eurocode");
    assert_eq!(made[0].1["rules"]["company"], serde_json::to_value(&acme).unwrap());
    run_all(&mut app, made.clone());
    let f = app.session.doc.features.last().unwrap().id;
    let changed = solidcraft_engine::doc::joint_rules::Company { edge_factor: 1.5, ..acme.clone() };
    for library in [vec![changed], vec![]] {
        company_sets(&mut app, &library);
        let mut e = edit_dialog(&app, f, None).unwrap();
        let k = joint_plate(&mut e);
        assert_eq!(k.rules.company.as_ref(), Some(&acme));
        let (sets, chosen) = crate::dialogs_joint_plate::set_choices(&app, &k.rules, k.step.is_some());
        assert_eq!((sets.len(), sets.get(chosen).map(String::as_str)), (COMPANY + 1 + library.len(), Some("Acme (saved in this plate)")));
        let c = apply_commands(&app, &e).unwrap();
        assert_eq!(c[0].1["params"], made[0].1, "{library:?}");
    }
}

/// Review Focus 5: a hand-edited settings file's company sets that don't read, are looser than
/// their base, have an unknown key or repeat a name in any case are dropped; the rest of the
/// preferences load.
#[test]
fn a_bad_company_set_in_preferences_is_dropped() {
    let good = serde_json::to_value(company("Acme", &["M20"])).unwrap();
    let with = |name: &str, key: &str, v: Value| {
        let mut set = good.clone();
        set["name"] = json!(name);
        set[key] = v;
        set
    };
    let sets = json!([
        null,
        good,
        with("Loose", "edge_factor", json!(0.9)),
        with("ACME", "pitch_factor", json!(1.2)),
        with("Extra", "colour", json!("red")),
        with("M99", "bolts", json!(["M99"])),
        {"name": "Incomplete"},
        serde_json::to_value(company("Beta", &[])).unwrap(),
    ]);
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.load_prefs(&json!({"preferences": {"length_decimals": 4, "joint_rule_sets": sets}}).to_string());
    assert_eq!(app.preferences.length_decimals, 4);
    let names: Vec<&str> = app.preferences.joint_rule_sets.sets().iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Acme", "Beta"]);
}

/// Settings saved before company sets load with none, and the picker lists the built-in sets only.
#[test]
fn older_settings_load_with_no_company_sets() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    company_sets(&mut app, &[company("Acme", &[])]);
    app.preferences.length_decimals = 4;
    let mut saved: Value = serde_json::from_str(&app.prefs()).unwrap();
    assert!(saved["preferences"].as_object_mut().unwrap().remove("joint_rule_sets").is_some());
    let mut older = SolveApp::new(Session::default(), Services::default());
    older.load_prefs(&saved.to_string());
    assert_eq!(older.preferences.length_decimals, 4);
    assert!(older.preferences.joint_rule_sets.sets().is_empty());
    let (sets, _) = crate::dialogs_joint_plate::set_choices(&older, &crate::dialogs_joint_plate::Rules::default(), false);
    assert_eq!(sets, ["None", "Eurocode (draft)", "AISC (draft)", "AS (draft)", "Timber (draft)"]);
}

/// A set refused by `add`, `replace` or `import` leaves the library as it was; an import adds the
/// valid sets whose names are free and names the rest.
#[test]
fn a_refused_company_set_leaves_the_library_unchanged() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    company_sets(&mut app, &[company("Acme", &["M20"])]);
    let library = &mut app.preferences.joint_rule_sets;
    let before = library.clone();
    let loose = solidcraft_engine::doc::joint_rules::Company { edge_factor: 0.9, ..company("Loose", &[]) };
    assert!(library.add(loose.clone()).unwrap_err().contains("edge_factor"));
    assert_eq!(library.add(company("ACME", &[])).unwrap_err(), "A rule set named \"ACME\" already exists");
    assert!(library.replace("Acme", loose.clone()).is_err());
    assert_eq!(*library, before);
    assert_eq!(library.import(vec![company("Beta", &[]), loose, company("acme", &[])]), (1, vec!["Loose".to_string(), "acme".to_string()]));
    let names: Vec<&str> = library.sets().iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Acme", "Beta"]);
    assert!(library.replace("beta", company("Acme", &[])).is_err(), "a rename onto another set's name");
    library.replace("beta", company("Gamma", &[])).unwrap();
    library.remove("ACME");
    assert_eq!(library.get("gamma"), Some(&company("Gamma", &[])));
    assert_eq!(library.sets().len(), 1);
}

/// The Fabrication Rules window's names of the company sets in preferences.
fn company_names(app: &SolveApp) -> Vec<String> {
    app.preferences.joint_rule_sets.sets().iter().map(|c| c.name.clone()).collect()
}

/// Ruling 3: Copy to Company Set… on Eurocode makes a company set of factors 1 with no
/// restrictions, shown and editable; None has nothing to copy. The limits table shows each
/// limit's value with the company factor alongside (Appendix A: e₁ 1.2 × d₀), its clause, edition
/// and confidence as a word.
#[test]
fn copy_eurocode_makes_an_editable_company_set() {
    use crate::dialogs_fabrication_rules::{Manager, Shown};
    use solidcraft_engine::doc::joint_rules::Set;
    let mut app = SolveApp::new(Session::default(), Services::default());
    let library = &mut app.preferences.joint_rule_sets;
    let mut m = Manager::default();
    m.select(library, Shown::Builtin(Set::None));
    assert!(m.copy(library, "Shop").is_err(), "None has no limits to copy");
    assert!(library.sets().is_empty());
    m.select(library, Shown::Builtin(Set::Eurocode));
    let rows = crate::dialogs_fabrication_rules::limit_rows(&m.snapshot(library).unwrap());
    assert_eq!(rows.len(), 14);
    assert_eq!(rows[3], ["Least edge distance (× d₀)", "1.2", "EN 1993-1-8 Table 3.3", "EN 1993-1-8:2005", "checked"].map(String::from));
    m.copy(library, "  Shop ").unwrap();
    let shop = solidcraft_engine::doc::joint_rules::Company { edge_factor: 1.0, pitch_factor: 1.0, punching: true, ..company("Shop", &[]) };
    assert_eq!(library.get("Shop"), Some(&shop));
    assert_eq!(m.shown, Shown::Company("Shop".into()));
    // Edited: stricter factors, two bolts, two thicknesses, no punching.
    let draft = m.draft.as_mut().unwrap();
    // A decimal comma reads as in every number field (#1347): thicknesses part at semicolons or
    // spaces, so "12,5" is one thickness.
    draft.edge_factor = "1,1".into();
    draft.pitch_factor = "1.25".into();
    draft.bolts[2] = true;
    draft.bolts[4] = true;
    draft.thicknesses = "12,5; 15".into();
    draft.punching = false;
    assert!(m.modified(library));
    m.save(library).unwrap();
    assert!(!m.modified(library));
    assert_eq!(m.draft.as_ref().map(|d| d.thicknesses.as_str()), Some("12.5; 15"), "the stored values, as stored");
    let saved = library.get("Shop").unwrap();
    assert_eq!((saved.edge_factor, saved.pitch_factor, saved.punching), (1.1, 1.25, false));
    assert_eq!((saved.bolts.as_slice(), saved.thicknesses.as_slice()), (["M16", "M20"].map(String::from).as_slice(), [12.5, 15.0].as_slice()));
    let rows = crate::dialogs_fabrication_rules::limit_rows(&m.snapshot(library).unwrap());
    assert_eq!((rows[3][1].as_str(), rows[5][1].as_str(), rows[0][1].as_str()), ("1.2 × 1.1", "2.2 × 1.25", "1"));
    // A company set copies as a duplicate; a name taken in any case is refused.
    m.copy(library, "Shop 2").unwrap();
    assert_eq!(library.get("Shop 2").map(|c| c.bolts.len()), Some(2));
    assert!(m.copy(library, "shop").unwrap_err().contains("already exists"));
    m.rename(library, "Yard").unwrap();
    assert_eq!(company_names(&app), ["Shop", "Yard"]);
}

/// The window shows AISC and AS too: AISC's hole per bolt (Table J3.3's 13/16 in = 20.6375 mm for
/// 3/4 in) in place of Eurocode's three clearances, each bolt's tabulated least edge distance beside
/// it (Table J3.4M's 26 mm for M20) with 1.25 d labelled as for bolts past the table, its factors × d
/// to 0.01 (2⅔ as 2.67) and its bare weathering steel pitch; AS's edge factor per cut, the plain one
/// labelled sheared. Copying AISC makes a company set on an AISC base whose bolts are AISC's, inch
/// ones included.
#[test]
fn fabrication_rules_copy_an_aisc_set() {
    use crate::dialogs_fabrication_rules::{Manager, Shown};
    use solidcraft_engine::doc::joint_rules::{Company, Set};
    let mut app = SolveApp::new(Session::default(), Services::default());
    let library = &mut app.preferences.joint_rule_sets;
    let mut m = Manager::default();
    let row = |rows: &[[String; 5]], label: &str| rows.iter().find(|r| r[0] == label).cloned().unwrap_or_else(|| panic!("{label}: {rows:?}"));
    m.select(library, Shown::Builtin(Set::As));
    let rows = crate::dialogs_fabrication_rules::limit_rows(&m.snapshot(library).unwrap());
    assert_eq!(row(&rows, "Least edge distance, machine-cut (× d)")[1..3], ["1.5", "AS 4100 9.5.2"]);
    assert_eq!(row(&rows, "Least edge distance, sheared or hand flame-cut (× d)")[1..3], ["1.75", "AS 4100 9.5.2"]);
    assert_eq!(row(&rows, "Hole, M24 (mm)")[1], "26");
    m.select(library, Shown::Builtin(Set::Aisc));
    let rows = crate::dialogs_fabrication_rules::limit_rows(&m.snapshot(library).unwrap());
    // 17 holes, the 15 bolts Table J3.4M or J3.4 lists an edge for, 11 limits.
    assert_eq!(rows.len(), 17 + 15 + 11, "{rows:?}");
    assert!(rows.iter().all(|r| !r[0].contains("clearance") && !r[0].contains("d₀")), "{rows:?}");
    assert_eq!(row(&rows, "Hole, 3/4 in (mm)")[1..4], ["20.6375", "AISC 360-22 Table J3.3", "AISC 360-22"]);
    assert_eq!(row(&rows, "Least edge distance, M20 (mm)")[1..3], ["26", "AISC 360-22 Table J3.4M"]);
    assert_eq!(row(&rows, "Least edge distance, 3/4 in (mm)")[1..3], ["25.4", "AISC 360-22 Table J3.4"]);
    assert!(!rows.iter().any(|r| r[0] == "Least edge distance, 1-3/8 in (mm)"), "past the table: {rows:?}");
    assert_eq!(row(&rows, "Least edge distance, bolts past the table (× d)")[1..3], ["1.25", "AISC 360-22 Table J3.4"]);
    assert_eq!(row(&rows, "Least pitch (× d)")[1..3], ["2.67", "AISC 360-22 J3.4"]);
    assert_eq!(row(&rows, "Greatest pitch, bare weathering steel (× t)")[1], "14");
    assert_eq!(row(&rows, "Greatest edge distance cap (mm)")[1], "150");
    m.copy(library, "US Shop").unwrap();
    let shop = Company { base: Set::Aisc, edge_factor: 1.0, pitch_factor: 1.0, punching: true, ..company("US Shop", &[]) };
    assert_eq!(library.get("US Shop"), Some(&shop));
    let draft = m.draft.as_mut().unwrap();
    assert_eq!(draft.bolts.len(), 17, "AISC's metric and inch bolts");
    // AISC's eight metric bolts, then 1/2, 5/8 and 3/4 in.
    draft.bolts[10] = true;
    m.save(library).unwrap();
    assert_eq!(library.get("US Shop").map(|c| c.bolts.clone()), Some(vec!["3/4 in".to_string()]));
    let rows = crate::dialogs_fabrication_rules::limit_rows(&m.snapshot(library).unwrap());
    let holes: Vec<&str> = rows.iter().filter(|r| r[0].starts_with("Hole")).map(|r| r[0].as_str()).collect();
    assert_eq!(holes, ["Hole, 3/4 in (mm)"], "the company set's bolts only");
}

/// An edit that would loosen the set (an edge factor under 1), or that doesn't read, is refused
/// with its text in the window, and preferences keep the set as it was.
#[test]
fn a_looser_edit_is_refused_and_not_saved() {
    use crate::dialogs_fabrication_rules::{Manager, Shown};
    let mut app = SolveApp::new(Session::default(), Services::default());
    company_sets(&mut app, &[company("Acme", &["M20"])]);
    let before = app.preferences.joint_rule_sets.clone();
    let library = &mut app.preferences.joint_rule_sets;
    let mut m = Manager::default();
    m.select(library, Shown::Company("Acme".into()));
    for (edge, thicknesses, refusal) in
        [("0.9", "", "edge_factor"), ("1.2", "10, ten", "\"ten\" is not a number"), ("NaN", "", "\"NaN\" is not a number")]
    {
        let draft = m.draft.as_mut().unwrap();
        draft.edge_factor = edge.into();
        draft.thicknesses = thicknesses.into();
        assert!(m.save(library).is_err());
        assert!(m.error.as_deref().unwrap().contains(refusal), "{:?}", m.error);
        assert_eq!(*library, before);
        assert!(m.modified(library), "the typed values stay in the window");
    }
}

/// Export writes every company set; importing the file back skips and names the sets whose names
/// preferences have (Ruling 4) and adds the rest.
#[test]
fn export_then_import_round_trips_and_skips_clashes() {
    let folder = std::env::temp_dir().join(format!("solidcraft-joint-rules-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("joint-rules.json").to_string_lossy().into_owned();
    let mut app = SolveApp::new(Session::default(), Services::default());
    let (acme, beta) = (company("Acme", &["M16", "M20"]), company("Beta", &[]));
    company_sets(&mut app, &[acme, beta.clone()]);
    let (message, error) = crate::dialogs_fabrication_rules::export(&mut app, &path);
    assert_eq!((message.as_str(), error), ("Exported 2 rule sets.", false));
    let mut other = SolveApp::new(Session::default(), Services::default());
    company_sets(&mut other, &[company("ACME", &[])]);
    let (message, error) = crate::dialogs_fabrication_rules::import(&mut other, &path);
    assert!(!error, "{message}");
    assert!(message.starts_with("Imported 1 rule sets.") && message.ends_with(": Acme."), "{message}");
    assert_eq!(other.preferences.joint_rule_sets.get("Beta"), Some(&beta));
    assert_eq!(other.preferences.joint_rule_sets.get("acme"), Some(&company("ACME", &[])), "a clash never changes a set");
    let mut fresh = SolveApp::new(Session::default(), Services::default());
    crate::dialogs_fabrication_rules::import(&mut fresh, &path);
    assert_eq!(fresh.preferences.joint_rule_sets, app.preferences.joint_rule_sets);
    let _ = std::fs::remove_dir_all(&folder);
}

/// Review Focus 1: a hostile file (a looser factor in one set, an unknown key, a file over the
/// size limit, not JSON) is refused whole and preferences are unchanged.
#[test]
fn a_refused_joint_rule_file_leaves_preferences_unchanged() {
    let folder = std::env::temp_dir().join(format!("solidcraft-joint-rules-bad-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("bad.json").to_string_lossy().into_owned();
    let mut app = SolveApp::new(Session::default(), Services::default());
    company_sets(&mut app, &[company("Acme", &["M20"])]);
    let before = app.preferences.joint_rule_sets.clone();
    let good = serde_json::to_value(company("Beta", &[])).unwrap();
    let mut loose = serde_json::to_value(company("Loose", &[])).unwrap();
    loose["pitch_factor"] = json!(0.9);
    let file = |sets: Value| json!({"format": "solidcraft-joint-rules", "version": 1, "sets": sets}).to_string();
    // A valid file padded past the size limit: refused for its size alone.
    let valid = file(json!([good.clone()]));
    let padded = format!("{valid}{}", " ".repeat(solidcraft_engine::doc::joint_rule_file::MAX_FILE_BYTES));
    for text in [file(json!([good.clone(), loose])), file(json!([good, {"name": "X", "colour": "red"}])), padded, "{".into()] {
        std::fs::write(&path, text).unwrap();
        let (message, error) = crate::dialogs_fabrication_rules::import(&mut app, &path);
        assert!(error && message.starts_with("Couldn't import rule sets"), "{message}");
        assert_eq!(app.preferences.joint_rule_sets, before);
    }
    // Unpadded, the same file imports.
    std::fs::write(&path, valid).unwrap();
    let (message, error) = crate::dialogs_fabrication_rules::import(&mut app, &path);
    assert!(!error, "{message}");
    assert_eq!(company_names(&app), ["Acme", "Beta"]);
    let _ = std::fs::remove_dir_all(&folder);
}

/// Delete asks through a confirmation first: pressing it removes nothing; confirming removes the
/// set and shows Eurocode. A built-in set can't be deleted.
#[test]
fn delete_asks_first() {
    use crate::dialogs_fabrication_rules::{Manager, Shown};
    use solidcraft_engine::doc::joint_rules::Set;
    let mut app = SolveApp::new(Session::default(), Services::default());
    company_sets(&mut app, &[company("Acme", &[]), company("Beta", &[])]);
    let library = &mut app.preferences.joint_rule_sets;
    let mut m = Manager::default();
    m.ask_delete();
    assert!(!m.deleting, "Eurocode is built in");
    m.select(library, Shown::Company("Acme".into()));
    m.ask_delete();
    assert!(m.deleting);
    assert_eq!(library.sets().len(), 2);
    m.delete(library);
    assert_eq!((m.shown.clone(), m.deleting), (Shown::Builtin(Set::Eurocode), false));
    assert_eq!(company_names(&app), ["Beta"]);
}

/// I1: Manage… saves, renames or deletes the company set a new plate's dialog has chosen. The dialog
/// follows (Ruling 7's bolt move with it), and the preview and the command use the set as it is
/// now; the restriction checks cite the set with no empty edition. Deleted, the plate falls back to
/// Eurocode with a note. A set the dialog holds that preferences don't have is listed by name only.
#[test]
fn a_new_plate_follows_the_company_set_the_window_changes() {
    use crate::dialogs_fabrication_rules::{Manager, Shown};
    use solidcraft_engine::doc::joint_rules::Company;
    let acme = company("Acme", &["M16", "M20", "M24"]);
    let (mut app, m) = joint_plate_k();
    company_sets(&mut app, std::slice::from_ref(&acme));
    let mut d = eurocode_dialog(&mut app, &m);
    choose_set(&app, joint_plate(&mut d), COMPANY);
    let mut w = Manager::default();
    w.select(&app.preferences.joint_rule_sets, Shown::Company("Acme".into()));
    let follow = |app: &SolveApp, d: &mut Dialog, w: &mut Manager| {
        let (old, new) = w.changed.take().expect("a change to follow");
        crate::dialogs_joint_plate::company_changed(app, joint_plate(d), &old, new.as_ref());
    };
    // Save: a stricter edge factor, and bolts without M20.
    let draft = w.draft.as_mut().unwrap();
    draft.edge_factor = "1,3".into();
    draft.bolts[bolt("M20")] = false;
    w.save(&mut app.preferences.joint_rule_sets).unwrap();
    follow(&app, &mut d, &mut w);
    let stricter = Company { edge_factor: 1.3, bolts: vec!["M16".into(), "M24".into()], ..acme.clone() };
    let k = joint_plate(&mut d);
    assert_eq!((k.rules.company.as_ref(), k.rules.bolt), (Some(&stricter), bolt("M24")));
    assert_eq!(k.moved.first().map(String::as_str), Some("Bolt M20 → M24 for Acme"));
    let (sets, chosen) = crate::dialogs_joint_plate::set_choices(&app, &k.rules, false);
    assert_eq!((sets.len(), sets.get(chosen).map(String::as_str)), (COMPANY + 1, Some("Acme")));
    let made = apply_commands(&app, &d).unwrap();
    assert_eq!(made[0].1["rules"]["company"], serde_json::to_value(&stricter).unwrap());
    app.dialog = Some(d);
    settle_preview(&mut app);
    let lines: Vec<String> = crate::dialogs_joint_plate::check_lines(&app).into_iter().map(|(t, _)| t).collect();
    assert!(lines.iter().any(|l| l == "Acme · checked"), "{lines:?}");
    assert!(lines.iter().all(|l| !l.contains("·  ·")), "{lines:?}");
    let mut d = app.dialog.take().unwrap();
    // Rename.
    w.rename(&mut app.preferences.joint_rule_sets, "Yard").unwrap();
    follow(&app, &mut d, &mut w);
    let yard = Company { name: "Yard".into(), ..stricter.clone() };
    let k = joint_plate(&mut d);
    assert_eq!(k.rules.company.as_ref(), Some(&yard));
    assert_eq!(
        crate::dialogs_joint_plate::set_choices(&app, &k.rules, false),
        (["None", "Eurocode (draft)", "AISC (draft)", "AS (draft)", "Timber (draft)", "Yard"].map(String::from).to_vec(), COMPANY)
    );
    // A set held but missing from preferences: by name, not "saved in this plate".
    let mut held = k.rules.clone();
    held.company = Some(acme.clone());
    assert_eq!(crate::dialogs_joint_plate::set_choices(&app, &held, false).0.last().map(String::as_str), Some("Acme"));
    // Delete.
    w.delete(&mut app.preferences.joint_rule_sets);
    follow(&app, &mut d, &mut w);
    let k = joint_plate(&mut d);
    assert_eq!((k.rules.set, k.rules.company.as_ref()), (1, None));
    assert_eq!(k.moved.last().map(String::as_str), Some("Yard was deleted; Eurocode (draft) is used"));
    assert_eq!(
        crate::dialogs_joint_plate::set_choices(&app, &k.rules, false),
        (["None", "Eurocode (draft)", "AISC (draft)", "AS (draft)", "Timber (draft)"].map(String::from).to_vec(), 1)
    );
    let made = apply_commands(&app, &d).unwrap();
    assert!(made[0].1["rules"].get("company").is_none_or(Value::is_null), "{}", made[0].1["rules"]);
}

/// A company set copied from AISC, picked for a new plate and then deleted in the window: the plate
/// stays on AISC, its base, and the note names AISC, not Eurocode.
#[test]
fn deleting_an_aisc_company_set_keeps_aisc_and_says_so() {
    use crate::dialogs_fabrication_rules::{Manager, Shown};
    use solidcraft_engine::doc::joint_rules::Set;
    let (mut app, m) = joint_plate_k();
    company_sets(&mut app, &[]);
    let mut w = Manager::default();
    w.select(&app.preferences.joint_rule_sets, Shown::Builtin(Set::Aisc));
    w.copy(&mut app.preferences.joint_rule_sets, "US Shop").unwrap();
    let mut d = eurocode_dialog(&mut app, &m);
    choose_set(&app, joint_plate(&mut d), COMPANY);
    assert_eq!(joint_plate(&mut d).rules.set, AISC);
    w.delete(&mut app.preferences.joint_rule_sets);
    let (old, new) = w.changed.take().unwrap();
    let k = joint_plate(&mut d);
    crate::dialogs_joint_plate::company_changed(&app, k, &old, new.as_ref());
    assert_eq!((k.rules.set, k.rules.company.as_ref()), (AISC, None));
    assert_eq!(k.moved.last().map(String::as_str), Some("US Shop was deleted; AISC (draft) is used"));
    assert_eq!(sent_rules(&app, &d, &["set"]), [json!("aisc")]);
}

/// I1 for an edit: a stored set that merely shares its name with one in preferences doesn't follow
/// a save; one picked from preferences in the edit does. Deleted, the edit keeps the copy it
/// stores, listed as saved in the plate.
#[test]
fn an_edited_plate_keeps_its_stored_set_when_the_window_deletes_it() {
    use crate::dialogs_fabrication_rules::{Manager, Shown};
    use solidcraft_engine::doc::joint_rules::Company;
    let acme = company("Acme", &["M16", "M20", "M24"]);
    let (mut app, m) = joint_plate_k();
    company_sets(&mut app, std::slice::from_ref(&acme));
    let mut d = eurocode_dialog(&mut app, &m);
    choose_set(&app, joint_plate(&mut d), COMPANY);
    joint_plate(&mut d).reach = "260 mm".into();
    let made = apply_commands(&app, &d).unwrap();
    run_all(&mut app, made);
    let f = app.session.doc.features.last().unwrap().id;
    let mut w = Manager::default();
    let change = |app: &mut SolveApp, w: &mut Manager, edge: &str| {
        w.select(&app.preferences.joint_rule_sets, Shown::Company("Acme".into()));
        w.draft.as_mut().unwrap().edge_factor = edge.into();
        w.save(&mut app.preferences.joint_rule_sets).unwrap();
        w.changed.take().unwrap()
    };
    // Preferences' Acme changed before the edit opened: the stored one doesn't follow a save.
    change(&mut app, &mut w, "1.2");
    let mut e = edit_dialog(&app, f, None).unwrap();
    let (old, new) = change(&mut app, &mut w, "1.4");
    let k = joint_plate(&mut e);
    crate::dialogs_joint_plate::company_changed(&app, k, &old, new.as_ref());
    assert_eq!(k.rules.company.as_ref(), Some(&acme));
    // Picked from preferences in this edit, it follows a save.
    let was = k.rules.clone();
    crate::dialogs_joint_plate::choose_set(&app, &mut k.rules, COMPANY);
    crate::dialogs_joint_plate::rules_changed(&app, k, &was);
    let (old, new) = change(&mut app, &mut w, "1.5");
    let k = joint_plate(&mut e);
    crate::dialogs_joint_plate::company_changed(&app, k, &old, new.as_ref());
    let stored = Company { edge_factor: 1.5, ..acme.clone() };
    assert_eq!(k.rules.company.as_ref(), Some(&stored));
    // Deleted: the edit keeps its copy, listed as saved in the plate.
    w.delete(&mut app.preferences.joint_rule_sets);
    let (old, new) = w.changed.take().unwrap();
    crate::dialogs_joint_plate::company_changed(&app, k, &old, new.as_ref());
    assert_eq!((k.rules.set, k.rules.company.as_ref()), (1, Some(&stored)));
    let (sets, chosen) = crate::dialogs_joint_plate::set_choices(&app, &k.rules, true);
    assert_eq!(sets.get(chosen).map(String::as_str), Some("Acme (saved in this plate)"));
    let c = apply_commands(&app, &e).unwrap();
    assert_eq!(c[0].1["params"]["rules"]["company"], serde_json::to_value(&stored).unwrap());
}

/// An edited plate whose stored set equals the one in preferences: a save of the preferences'
/// set doesn't change the plate's, as the user never picked it in this edit.
#[test]
fn an_edited_plate_keeps_its_stored_set_equal_to_the_librarys() {
    use crate::dialogs_fabrication_rules::{Manager, Shown};
    let acme = company("Acme", &["M16", "M20", "M24"]);
    let (mut app, m) = joint_plate_k();
    company_sets(&mut app, std::slice::from_ref(&acme));
    let mut d = eurocode_dialog(&mut app, &m);
    choose_set(&app, joint_plate(&mut d), COMPANY);
    joint_plate(&mut d).reach = "260 mm".into();
    let made = apply_commands(&app, &d).unwrap();
    run_all(&mut app, made);
    let f = app.session.doc.features.last().unwrap().id;
    let mut e = edit_dialog(&app, f, None).unwrap();
    let mut w = Manager::default();
    w.select(&app.preferences.joint_rule_sets, Shown::Company("Acme".into()));
    w.draft.as_mut().unwrap().edge_factor = "1.5".into();
    w.save(&mut app.preferences.joint_rule_sets).unwrap();
    let (old, new) = w.changed.take().unwrap();
    let k = joint_plate(&mut e);
    crate::dialogs_joint_plate::company_changed(&app, k, &old, new.as_ref());
    assert_eq!(k.rules.company.as_ref(), Some(&acme));
}

/// Enter in Delete's confirmation deletes: the window under it leaves Enter alone.
#[test]
fn enter_confirms_a_fabrication_rules_prompt() {
    use crate::dialogs_fabrication_rules::Shown;
    let key = |key, pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    let mut h = crate::scenario::Harness::new();
    let (app, m) = joint_plate_k();
    *h.app = app;
    company_sets(&mut h.app, &[company("Acme", &[])]);
    let d = eurocode_dialog(&mut h.app, &m);
    h.app.dialog = Some(d);
    h.frames(2);
    crate::dialogs_fabrication_rules::open(&h.ctx, &h.app.preferences.joint_rule_sets, Shown::Company("Acme".into()));
    h.frames(2);
    h.step(&json!({"click": {"handle": "dialog:fabrication_rules:delete"}})).unwrap();
    h.frames(2);
    h.frame_with(vec![key(egui::Key::Enter, true)]);
    h.frame_with(vec![key(egui::Key::Enter, false)]);
    h.frames(2);
    assert!(company_names(&h.app).is_empty(), "{:?}", company_names(&h.app));
}

/// A name longer than the Copy and Rename prompt holds is refused, never cut: "A", 255 spaces and
/// "B" cut to 256 characters would trim to "A".
#[test]
fn a_name_the_prompt_cuts_is_refused() {
    use crate::dialogs_fabrication_rules::{Manager, Prompt, Shown};
    let mut app = SolveApp::new(Session::default(), Services::default());
    company_sets(&mut app, &[company("Acme", &[])]);
    let library = &mut app.preferences.joint_rule_sets;
    let mut m = Manager::default();
    m.select(library, Shown::Company("Acme".into()));
    let mut name = format!("A{}B", " ".repeat(255));
    m.bound(&mut name);
    assert_eq!(name.trim(), "A");
    assert!(m.answer(library, &Prompt::Rename(name)).is_err());
    assert_eq!(company_names(&app), ["Acme"]);
    // Typed shorter again, a name is taken.
    let library = &mut app.preferences.joint_rule_sets;
    let mut name = "Yard".to_string();
    m.bound(&mut name);
    m.answer(library, &Prompt::Rename(name)).unwrap();
    assert_eq!(company_names(&app), ["Yard"]);
}

/// m1: with the Fabrication Rules window open over the Joint Plate dialog, Enter and Escape are
/// the window's (Escape closes it, the dialog stays), and the dialog's own Cancel still works.
#[test]
fn the_joint_plate_dialog_answers_its_buttons_with_fabrication_rules_open() {
    use crate::dialogs_fabrication_rules::Shown;
    let key = |key, pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    let mut h = crate::scenario::Harness::new();
    let (app, m) = joint_plate_k();
    *h.app = app;
    let d = eurocode_dialog(&mut h.app, &m);
    h.app.dialog = Some(d);
    h.frames(3);
    let features = h.app.session.doc.features.len();
    for k in [egui::Key::Enter, egui::Key::Escape] {
        crate::dialogs_fabrication_rules::open(&h.ctx, &h.app.preferences.joint_rule_sets, Shown::default());
        h.frames(2);
        assert!(crate::dialogs_fabrication_rules::is_open(&h.ctx, h.app.dialog.as_ref()));
        h.frame_with(vec![key(k, true)]);
        h.frame_with(vec![key(k, false)]);
        h.frames(2);
        assert!(h.app.dialog.is_some(), "{k:?} is the window's");
        assert_eq!(h.app.session.doc.features.len(), features, "{k:?} made no plate");
    }
    assert!(!crate::dialogs_fabrication_rules::is_open(&h.ctx, h.app.dialog.as_ref()), "Escape closed the window");
    crate::dialogs_fabrication_rules::open(&h.ctx, &h.app.preferences.joint_rule_sets, Shown::default());
    h.frames(2);
    // By its label: the window's Close publishes `dialog:cancel` too.
    h.step(&json!({"click": {"handle": "dialog:Cancel"}})).unwrap();
    h.frames(2);
    assert!(h.app.dialog.is_none(), "the dialog's Cancel closed it with the window open");
    assert!(!crate::dialogs_fabrication_rules::is_open(&h.ctx, h.app.dialog.as_ref()));
}

/// The Fabrication Rules window at 1600 × 1000 with a company set shown: every action is on screen
/// above the window's Close, and the clause, edition and confidence columns hold their widest text.
#[test]
fn fabrication_rules_fit_a_1600_by_1000_window() {
    use crate::dialogs_fabrication_rules::Shown;
    use solidcraft_ui_registry::{handle_at, rect_of};
    let mut h = crate::scenario::Harness::new();
    let (app, m) = joint_plate_k();
    *h.app = app;
    h.call("ui.resize", json!({"width": 1600, "height": 1000}));
    company_sets(&mut h.app, &[company("Acme", &["M16", "M20"])]);
    let d = eurocode_dialog(&mut h.app, &m);
    h.app.dialog = Some(d);
    h.frames(3);
    crate::dialogs_fabrication_rules::open(&h.ctx, &h.app.preferences.joint_rule_sets, Shown::Company("Acme".into()));
    h.frames(4);
    let screen = h.ctx.content_rect();
    let close = handle_at(&format!("dialog:{}", tr!("ui.close"))).expect("the window's Close");
    for action in ["save", "copy", "rename", "delete", "import", "export"] {
        let at = handle_at(&format!("dialog:fabrication_rules:{action}")).unwrap();
        assert!(screen.contains(at) && at.y < close.y - 20.0, "{action} at {at:?}, Close at {close:?}, screen {screen:?}");
    }
    let snapshot = solidcraft_engine::doc::joint_rules::resolve(&company("Acme", &["M16", "M20"])).unwrap();
    let rows = crate::dialogs_fabrication_rules::limit_rows(&snapshot);
    // The list shows ten rows at a time and builds only those, all with the same column widths.
    h.call("ui.resize", json!({"width": 1600, "height": 2000}));
    h.frames(3);
    let font = egui::TextStyle::Body.resolve(&h.ctx.global_style());
    let column = tr!("ui.joint_rules.value");
    let cell = rows
        .iter()
        .find_map(|[label, _, _, edition, confidence]| {
            rect_of(&format!("dialog:table:fabrication_rules_limits:{edition} · {confidence}:{label}:cell:{column}"))
        })
        .expect("a limit in view");
    for [label, value, clause, ..] in &rows {
        assert!(rect_of(&format!("dialog:row:{label}")).is_some(), "{label} isn't listed");
        let text = format!("{value} · {clause}");
        let width = h.ctx.fonts_mut(|f| f.layout_no_wrap(text.clone(), font.clone(), egui::Color32::WHITE).size().x);
        assert!(width <= cell.width(), "{text:?} ({width}) in a {} wide cell", cell.width());
    }
}

#[test]
fn joint_plate_edit_round_trips() {
    // Fitted reaches, then typed ones with a member's own.
    for fit in [true, false] {
        let (mut app, m) = joint_plate_k();
        app.run("parameters.add", json!({"name": "t", "expression": "10 mm"})).unwrap();
        let face = chord_top(&app, &m[0]);
        let mut d = joint_plate_dialog(&mut app, face);
        let k = joint_plate(&mut d);
        k.edges = 1;
        k.sides = 1;
        k.fit = fit;
        k.fit_holes = "3".into();
        k.lines = 2;
        k.pattern = 1;
        k.reach = "200 mm".into();
        k.thickness = "t + 2 mm".into();
        k.cutback = "5 mm".into();
        k.setback = "2 mm".into();
        k.hole_diameter = "18 mm".into();
        k.edge_distance = "25 mm".into();
        k.pitch = "50 mm".into();
        k.gauge = "45 mm".into();
        k.end_clearance = "20 mm".into();
        k.joints[0].reach[1] = "300 mm".into();
        let made = apply_commands(&app, &d).unwrap();
        run_all(&mut app, made.clone());
        let f = app.session.doc.features.last().unwrap().id;
        let e = edit_dialog(&app, f, None).unwrap();
        let c = apply_commands(&app, &e).unwrap();
        assert_eq!(c[0].0, "timeline.redefine");
        assert_eq!(c[0].1["params"], made[0].1, "fit {fit}");
    }
}

/// `v` with its numbers to 1e-6: a pick mapped back onto a slanted member's face moves by rounding.
fn rounded(v: &Value) -> Value {
    match v {
        Value::Number(n) => json!((n.as_f64().unwrap() * 1e6).round() / 1e6),
        Value::Array(a) => Value::Array(a.iter().map(rounded).collect()),
        Value::Object(o) => Value::Object(o.iter().map(|(k, v)| (k.clone(), rounded(v))).collect()),
        v => v.clone(),
    }
}

fn pick_json(sel: &Sel) -> Value {
    let Sel::Face { body, index, point } = sel else { panic!("{sel:?}") };
    json!({"face": point, "body": body, "index": index})
}

#[test]
fn editing_keeps_each_joints_face_and_flags_a_missing_member() {
    // The top member in its own Frame Member, to delete it alone.
    let braces: &[[[i32; 2]; 2]] = &[[[0, 0], [300, 300]], [[0, 0], [-300, 300]]];
    let (mut app, m) = joint_plate_frame(&[
        ("Chord", "SHS 100x100x5", &[[[-500, 0], [500, 0]]]),
        ("Braces", "SHS 80x80x5", braces),
        ("Top", "SHS 80x80x5", &[[[-300, 300], [300, 300]]]),
    ]);
    // The K joint on the chord's top, the corner of the first brace and the top on the brace's.
    let faces = [pick_json(&chord_top(&app, &m[0])), pick_json(&top_face(&app, &m[1], Vec3::new(150.0, 150.0, 40.0)))];
    let joints = json!([
        {"face": faces[0], "members": [{"body": m[0]}, {"body": m[1]}, {"body": m[2]}]},
        {"face": faces[1], "members": [{"body": m[1]}, {"body": m[3]}]},
    ]);
    app.run("frame.joint_plate", json!({"joints": joints, "reach": "150 mm", "thickness": "10 mm"})).unwrap();
    let f = app.session.doc.features.last().unwrap().id;
    let mut e = edit_dialog(&app, f, None).unwrap();
    let inputs = e.inputs.clone();
    let k = joint_plate(&mut e);
    let rows: Vec<(Value, bool, bool)> = k.joints.iter().map(|j| (rounded(&j.face), j.on, j.found)).collect();
    assert_eq!(rows, [(rounded(&faces[0]), true, false), (rounded(&faces[1]), true, false)]);
    assert_eq!(k.found_for.as_ref(), Some(&faces[0]), "the face input starts with the first joint's face");
    assert!(crate::dialogs_joint_plate::find_status(&app, k).is_none(), "the stored joints are in the face's plane");
    // Already found for: opening doesn't search again.
    let before = k.joints.clone();
    crate::dialogs_joint_plate::sync(&app, k, &inputs);
    assert_eq!(k.joints, before);
    assert_eq!(rounded(&apply_commands(&app, &e).unwrap()[0].1["params"]["joints"]), rounded(&joints));
    // Picking joint 2's face, then the chord's again: both joints stay, each on its own face.
    pick_face(&app, &mut e, &top_face(&app, &m[1], Vec3::new(150.0, 150.0, 40.0)));
    pick_face(&app, &mut e, &chord_top(&app, &m[0]));
    assert_eq!(rounded(&apply_commands(&app, &e).unwrap()[0].1["params"]["joints"]), rounded(&joints));

    // The top member's Frame Member deleted: its joint is kept, ticked and flagged.
    let FeatureKind::FrameJointPlate { joints: stored, .. } = &app.session.doc.feature(f).unwrap().kind else { panic!() };
    let line = stored[1].members[1].member.line.clone();
    let top = app.session.doc.features.iter().rfind(|f| matches!(f.kind, FeatureKind::FrameMember { .. })).unwrap().id;
    app.run("timeline.delete", json!({ "feature": top })).unwrap();
    let mut e = edit_dialog(&app, f, None).unwrap();
    let k = joint_plate(&mut e);
    assert_eq!(k.joints[1].members, [m[1].clone(), line.clone()]);
    assert_eq!(k.joints[1].missing, std::slice::from_ref(&line));
    assert!(k.joints.iter().all(|j| j.on));
    assert_eq!(rounded(&k.joints[1].face), rounded(&faces[1]));
    let joint = format!("{}, {line}", m[1]);
    let want = solidcraft_ui_text::format("error.joint_plate_missing", &[("joint", &joint), ("missing", &line)]);
    assert_eq!(apply_commands(&app, &e).unwrap_err(), want);
    joint_plate(&mut e).joints[1].on = false;
    let sent = &apply_commands(&app, &e).unwrap()[0].1["params"]["joints"];
    assert_eq!(sent, &json!([joints[0]]));
}

#[test]
fn editing_reads_the_members_as_the_plate_was_built() {
    let (mut app, m) = joint_plate_k();
    let face = chord_top(&app, &m[0]);
    let d = joint_plate_dialog(&mut app, face);
    let made = apply_commands(&app, &d).unwrap();
    run_all(&mut app, made.clone());
    let f = app.session.doc.features.last().unwrap().id;
    // The chord, the plate's member and its face's body, deleted after it.
    app.run("selection.delete", json!({"items": [Sel::Body { name: m[0].clone() }]})).unwrap();
    assert!(app.session.model.state().body(&m[0]).is_none());
    let mut e = edit_dialog(&app, f, None).unwrap();
    let k = joint_plate(&mut e);
    assert!(k.joints.iter().all(|j| j.missing.is_empty() && !j.face.is_null()), "{:?}", k.joints);
    assert_eq!(apply_commands(&app, &e).unwrap()[0].1["params"], made[0].1);
}

// Timber (#21885, stage 7b)

/// The K joint's chord and two braces in 100 × 100 bars of Oak: timber (ruling 1). The app and the
/// member bodies, chord first. The app is boxed, as the harness keeps it (#21642): two held by
/// value overflow a test thread's stack.
fn joint_plate_timber() -> (Box<SolveApp>, Vec<String>) {
    timber_k(100, 100)
}

/// The K joint in `width` × `height` bars of Oak, as [`joint_plate_timber`].
fn timber_k(width: u32, height: u32) -> (Box<SolveApp>, Vec<String>) {
    let mut s = Session::default();
    let mut members = Vec::new();
    let groups: [(&str, &[[[i32; 2]; 2]]); 2] = [("Chord", &[[[-500, 0], [500, 0]]]), ("Braces", &[[[0, 0], [300, 300]], [[0, 0], [-300, 300]]])];
    for (sketch, lines) in groups {
        s.execute("sketch.create", &json!({"plane": "XY", "name": sketch})).unwrap();
        for points in lines {
            s.execute("sketch.line", &json!({ "points": points })).unwrap();
        }
        s.execute("sketch.finish", &json!({})).unwrap();
        let r = s
            .execute("frame.member", &json!({"sketch": sketch, "profile": {"kind": "bar", "width": width, "height": height}, "corner": "auto"}))
            .unwrap();
        members.extend(r["created_bodies"].as_array().unwrap().iter().map(|b| b.as_str().unwrap().to_string()));
    }
    assert_eq!(members.len(), 3, "{members:?}");
    s.execute("material.assign", &json!({"bodies": members, "material": "Oak"})).unwrap();
    (Box::new(SolveApp::new(s, Services::default())), members)
}

/// The Fixing row's Wood Screw.
const WOOD_SCREW: usize = 4;
/// The set picker's Timber.
const TIMBER: usize = 4;

/// On a timber joint the pilot rows show for a wood screw (Pilot Diameter without a set), Plate
/// Material under Timber, a Loaded End tick per member ending at the joint (none for the chord,
/// which runs through it), and Edges and Weld only its top edge chamfer; Hole Lines None becomes
/// One, noted. On the steel K joint none of them shows and the weld rows are back.
#[test]
fn timber_joint_shows_its_rows() {
    let labels = ["Pilot Depth", "Pilot Diameter", "Plate Material", "Top Edge Chamfer", "Weld Preparation", "Finish"];
    let (mut h, m) = weld_harness();
    let (timber, t) = joint_plate_timber();
    let steel = std::mem::replace(&mut h.app, timber);
    let face = chord_top(&h.app, &t[0]);
    let mut d = joint_plate_dialog(&mut h.app, face.clone());
    let k = joint_plate(&mut d);
    assert_eq!(k.joints.iter().filter(|j| j.on).map(|j| j.members.len()).collect::<Vec<_>>(), [3], "{:?}", k.joints);
    (k.lines, k.fixing) = (0, WOOD_SCREW);
    assert_eq!(shown_rows(&mut h, with_rules(d), labels), [true, true, false, true, false, false]);
    let k = joint_plate(h.app.dialog.as_mut().unwrap());
    assert_eq!(k.lines, 1, "timber takes no welds, so it needs hole lines");
    assert!(k.moved.iter().any(|n| n == "Hole Lines set to One: timber takes no welds"), "{:?}", k.moved);
    let ticks: Vec<bool> = t.iter().map(|b| crate::scenario::rect_of(&format!("dialog:row:{b}")).is_some()).collect();
    assert_eq!(ticks, [false, true, true], "a Loaded End tick per brace, none for the chord running through");
    let mut d = joint_plate_dialog(&mut h.app, face);
    let k = joint_plate(&mut d);
    k.fixing = WOOD_SCREW;
    choose_set(&h.app, k, TIMBER);
    assert_eq!(shown_rows(&mut h, with_rules(d), labels), [true, false, true, true, false, false], "under Timber");
    h.app = steel;
    let mut d = eurocode_dialog(&mut h.app, &m);
    joint_plate(&mut d).lines = 0;
    assert_eq!(shown_rows(&mut h, with_rules(d), labels), [false, false, false, true, true, true], "on steel");
    assert!(crate::scenario::rect_of(&format!("dialog:row:{}", m[0])).is_none(), "no Loaded End on steel");
    assert_eq!(joint_plate(h.app.dialog.as_mut().unwrap()).lines, 0, "steel keeps None");
}

/// An empty Pilot Depth stays empty, a hint worked out when sent: half the depth under the plate
/// with one plate (100 mm deep → 50 mm), 0.4 of it with plates on both sides (40 mm), whose pilots
/// would meet at half. One typed is kept. OK sends it.
#[test]
fn pilot_depth_prefills_half_the_timber() {
    let (mut h, _) = weld_harness();
    let (app, t) = joint_plate_timber();
    h.app = app;
    for (typed, sides, sent) in [("", 0, "50 mm"), ("", 1, "40 mm"), ("30 mm", 1, "30 mm")] {
        let face = chord_top(&h.app, &t[0]);
        let mut d = joint_plate_dialog(&mut h.app, face);
        let k = joint_plate(&mut d);
        (k.fixing, k.pilot_depth, k.sides) = (WOOD_SCREW, typed.into(), sides);
        assert_eq!(shown_rows(&mut h, d, ["Pilot Depth"]), [true]);
        let d = h.app.dialog.clone().unwrap();
        let Kind::JointPlate(k) = &d.kind else { panic!("joint plate") };
        assert_eq!(k.pilot_depth, typed, "a hint, not a value typed in");
        assert_eq!(apply_commands(&h.app, &d).unwrap()[0].1["pilot_depth"], json!(sent), "typed {typed:?}, sides {sides}");
    }
}

/// A new plate on timber builds from its defaults, the Timber set and a wood screw picked and
/// nothing typed: its reach fits the holes and its pilots go half the depth under the plate. On
/// 100 × 100 oak and on a 195 × 45 plank laid flat on its wide face, 45 deep: pilots 22.5 mm,
/// not half its 195 mm side.
#[test]
fn a_timber_plate_builds_from_its_defaults() {
    for (width, height, depth) in [(100, 100, 100.0), (195, 45, 45.0)] {
        let (mut app, t) = timber_k(width, height);
        let st = app.session.model.state();
        let bounds = st.body(&t[0]).unwrap().body.exact_bounds().unwrap();
        assert_eq!(bounds.max.z - bounds.min.z, depth, "laid flat");
        let face = top_face(&app, &t[0], Vec3::new(10.0, 0.0, bounds.max.z));
        let mut d = joint_plate_dialog(&mut app, face);
        let k = joint_plate(&mut d);
        assert!(k.fit, "a new timber plate fits its reach to the holes");
        k.fixing = WOOD_SCREW;
        choose_set(&app, k, TIMBER);
        let c = apply_commands(&app, &d).unwrap();
        let p = &c[0].1;
        assert_eq!(p["pilot_depth"], json!(format!("{} mm", solidcraft_engine::doc::frame::short(depth / 2.0))), "{p}");
        let mut s = app.session.scratch();
        s.execute(&c[0].0, p).unwrap_or_else(|e| panic!("{width} × {height}: {e}: {p}"));
        let made = s.model.results.last().unwrap();
        assert_eq!((made.error.as_deref(), made.warning.as_deref()), (None, None), "{width} × {height}: {p}");
    }
}

/// An unticked Loaded End goes into the command as `loaded: false` on that member alone, with the
/// Timber set's wood screw (`rules.bolt` 6 mm, a steel plate, no typed hole or pilot diameter) and
/// square edges; the engine makes the plate and stores the member's end as unloaded.
#[test]
fn loaded_tick_goes_into_the_command() {
    let (mut app, t) = joint_plate_timber();
    let face = chord_top(&app, &t[0]);
    let mut d = joint_plate_dialog(&mut app, face);
    let k = joint_plate(&mut d);
    (k.fixing, k.prep) = (WOOD_SCREW, 1);
    choose_set(&app, k, TIMBER);
    // Typical for a 6 mm screw in a steel plate: edge a₄ = 18 (no Typical rule for a steel
    // plate's edge), pitch 30, gauge 25 (across the chord's grain), end 90.
    assert_eq!([&k.edge_distance, &k.pitch, &k.gauge, &k.end_clearance], ["18 mm", "30 mm", "25 mm", "90 mm"]);
    let brace = k.joints[0].members.iter().position(|b| *b == t[1]).unwrap();
    k.joints[0].loaded = vec![true; 3];
    k.joints[0].loaded[brace] = false;
    let c = apply_commands(&app, &d).unwrap();
    let p = &c[0].1;
    let members = p["joints"][0]["members"].as_array().unwrap();
    let loaded: Vec<Option<&Value>> = members.iter().map(|m| m.get("loaded")).collect();
    let unloaded = json!(false);
    let mut expected = vec![None; 3];
    expected[brace] = Some(&unloaded);
    assert_eq!(loaded, expected, "{p}");
    assert_eq!((&p["fixing"], &p["pilot_depth"]), (&json!("wood_screw"), &json!("50 mm")), "{p}");
    assert_eq!((&p["rules"]["set"], &p["rules"]["bolt"], &p["rules"]["plate"]), (&json!("timber"), &json!("6 mm"), &json!("steel")), "{p}");
    assert!(p.get("hole_diameter").is_none() && p.get("pilot_diameter").is_none(), "{p}");
    assert_eq!(p["weld"]["prep"], json!("square"), "timber takes square edges: {p}");
    let mut s = app.session.scratch();
    s.execute(&c[0].0, p).unwrap_or_else(|e| panic!("{e}: {p}"));
    let FeatureKind::FrameJointPlate { joints, .. } = &s.doc.features.last().unwrap().kind else { panic!("joint plate") };
    assert_eq!(joints[0].members.iter().map(|m| m.loaded).collect::<Vec<_>>(), expected.iter().map(Option::is_none).collect::<Vec<_>>());
}

/// The Fabrication Rules window lists Timber: its wood screws' ISO 273 holes, its bolts' d + 1,
/// each rule family's spacings as factors of d with their clauses, the floor, the plate factors and
/// the pilot, and no steel limit. Copied, its company set takes the screws and bolts, and the edge
/// factor shows on the end and side distances.
#[test]
fn fabrication_rules_show_timber() {
    use crate::dialogs_fabrication_rules::{BUILT_IN, Manager, Shown};
    use solidcraft_engine::doc::joint_rules::Set;
    assert!(BUILT_IN.iter().any(|b| b.0 == Set::Timber));
    let mut app = SolveApp::new(Session::default(), Services::default());
    let library = &mut app.preferences.joint_rule_sets;
    let mut m = Manager::default();
    let row = |rows: &[[String; 5]], label: &str| rows.iter().find(|r| r[0] == label).cloned().unwrap_or_else(|| panic!("{label}: {rows:?}"));
    m.select(library, Shown::Builtin(Set::Timber));
    let rows = crate::dialogs_fabrication_rules::limit_rows(&m.snapshot(library).unwrap());
    assert_eq!(row(&rows, "Hole, 6 mm wood screw (mm)")[1..3], ["6.6", "ISO 273 medium"]);
    assert_eq!(row(&rows, "Hole, M16 (mm)")[1..3], ["17", "EN 1995-1-1 10.4.3"]);
    assert_eq!(row(&rows, "Nail rules for wood screws up to (mm)")[1..3], ["6", "EN 1995-1-1 8.7.1 + A2"]);
    assert_eq!(row(&rows, "Nail rules: least spacing along the grain a₁ (× d)")[1..3], ["5", "EN 1995-1-1 Table 8.2"]);
    assert_eq!(row(&rows, "Nail rules: least distance to a loaded end a₃,t (× d)")[1], "12");
    assert_eq!(row(&rows, "Bolt rules: least spacing across the grain a₂ (× d)")[1..3], ["4", "EN 1995-1-1 Table 8.4"]);
    assert_eq!(row(&rows, "Bolt rules: least distance to an unloaded end a₃,c (× d)")[1], "4");
    assert_eq!(row(&rows, "Bolt rules: least distance to a loaded end, at least (mm)")[1], "80");
    assert_eq!(row(&rows, "Nail rules a₁ and a₂, steel plate (factor)")[1..3], ["0.7", "EN 1995-1-1 8.3.1.4"]);
    assert_eq!(row(&rows, "Nail rules a₁ and a₂, plywood plate (factor)")[1], "0.85");
    assert_eq!(row(&rows, "Plywood plate edge distance, loaded member (× d)")[1..3], ["7", "EN 1995-1-1 8.3.1.3"]);
    assert_eq!(row(&rows, "Wood screw pilot hole (× d)")[1..3], ["0.7", "EN 1995-1-1 10.4.5"]);
    assert!(!rows.iter().any(|r| r[0].starts_with("Least") || r[0].starts_with("Greatest")), "no steel limit: {rows:?}");
    // 6 screws, 10 bolts, the threshold, 2 × 8 spacings (3 of them on a member running
    // through), the floor, 2 plate factors, 2 plywood edges and the pilot.
    assert_eq!(rows.len(), 6 + 10 + 1 + 16 + 1 + 2 + 2 + 1, "{rows:?}");
    m.copy(library, "Joinery").unwrap();
    assert_eq!(library.get("Joinery").map(|c| c.base), Some(Set::Timber));
    let draft = m.draft.as_mut().unwrap();
    assert_eq!(draft.bolts.len(), 16, "Timber's wood screws and bolts");
    draft.edge_factor = "1.5".into();
    m.save(library).unwrap();
    let rows = crate::dialogs_fabrication_rules::limit_rows(&m.snapshot(library).unwrap());
    assert_eq!(row(&rows, "Bolt rules: least distance to the side a₄ (× d)")[1], "3 × 1.5");
    assert_eq!(row(&rows, "Nail rules: least spacing along the grain a₁ (× d)")[1], "5 × 1");
    assert_eq!(row(&rows, "Wood screw pilot hole (× d)")[1], "0.7");
}

/// Joint Plate docks at the top of the viewport (shifting the navigation widget left, like
/// Endplate Connector), and a joint-specific preview refusal flags only the offending joint row
/// rather than neighbouring joints that share a member.
#[test]
fn joint_plate_takes_full_height_and_flags_offending_joint_only() {
    let (mut app, t) = joint_plate_timber();
    let face = chord_top(&app, &t[0]);
    let mut d = joint_plate_dialog(&mut app, face);
    assert!(crate::dialogs::takes_full_height(&d.kind));
    let k = joint_plate(&mut d);
    // Add a second ticked joint sharing member t[0] with an unrelated member name.
    let mut other = k.joints[0].clone();
    other.members = vec![t[0].clone(), t[1].clone()];
    k.joints.push(other);
    let st = app.session.model.state();
    let lines: Vec<String> = k.joints[0].members.iter().filter_map(|b| crate::dialogs_joint_plate::member_line_id(&app, &st, b)).collect();
    app.preview.error = Some(format!("invalid parameters for `frame.joint_plate`: joint of {}: not supported yet", lines.join(", ")));
    let w0 = crate::dialogs_joint_plate::joint_warning(&app, k, &k.joints[0]);
    let w1 = crate::dialogs_joint_plate::joint_warning(&app, k, &k.joints[1]);
    assert!(w0.as_deref().is_some_and(|s| s.contains("not supported yet")), "{w0:?}");
    assert!(w1.is_none(), "shared-member neighbour must not be flagged: {w1:?}");
}

/// The pointer on a ticked joint's card, or on a member's reach in it, names what to light in the
/// view; a tube under the pointer in the view lights the cards that have it.
#[test]
fn joint_plate_cards_follow_the_pointer_both_ways() {
    let (app, m) = joint_plate_k();
    let mut h = tall_harness();
    *h.app = app;
    let face = chord_top(&h.app, &m[0]);
    let mut d = joint_plate_dialog(&mut h.app, face);
    let title = joint_plate(&mut d).joints[0].members.join(", ");
    h.app.dialog = Some(d);
    h.frames(3);
    let hover = |h: &mut crate::scenario::Harness, at: egui::Pos2| {
        h.frame_with(vec![egui::Event::PointerMoved(at)]);
        h.frames(2);
        let k = joint_plate(h.app.dialog.as_mut().unwrap());
        (k.hover_joint, k.hover_reach.clone())
    };
    let rect = |part: &str| crate::scenario::rect_of(&format!("dialog:reference:joint_plate_joint:{part}"));
    let header = rect("0").unwrap().center();
    assert_eq!(hover(&mut h, header).0, Some(0));
    let unticked = rect("1").unwrap().center();
    assert_eq!(hover(&mut h, unticked).0, None, "an unticked joint has no plate to light");
    // Member Reach starts folded.
    assert!(rect("0/reach/reach:1").is_none());
    let section = rect("0/reach").unwrap();
    h.step(&json!({"click": [section.center().x, section.top() + 12.0]})).unwrap();
    h.frames(3);
    let reach = rect("0/reach/reach:1").expect("the section opened").center();
    let member = joint_plate(h.app.dialog.as_mut().unwrap()).joints[0].members[1].clone();
    assert_eq!(hover(&mut h, reach).1, Some((0, member)));

    let lit = || crate::scenario::rects("dialog:lit:").into_iter().map(|r| r.0).collect::<Vec<_>>();
    assert!(lit().is_empty(), "{:?}", lit());
    h.app.set_origin_shown(false);
    h.call("ui.view", json!({"view": "top"}));
    h.call("ui.view", json!({"view": "fit"}));
    h.frames(2);
    h.step(&json!({"move": {"world": [-450, 0, 50]}})).unwrap();
    h.frames(2);
    assert_eq!(lit(), [format!("dialog:lit:{title}")]);
}

/// Bidirectional Joint Plate hover helpers map ticked joint rows (skipping unticked rows) to their
/// preview plates, map Member Reach rows to both their tube and their joint's plate(s), and filter
/// viewport tube hover to members of ticked joints.
#[test]
fn joint_plate_hover_maps_ticked_joints_plates_and_member_reach_tubes() {
    let (mut app, m) = joint_plate_k();
    let face = chord_top(&app, &m[0]);
    let mut d = joint_plate_dialog(&mut app, face);
    let k = joint_plate(&mut d);
    let base = k.joints[0].clone();
    // Row 0 unticked, row 1 ticked (plate group 0), row 2 ticked (plate group 1, two plates).
    let mut j0 = base.clone();
    j0.on = false;
    j0.members = vec!["Unticked Tube".into()];
    let mut j1 = base.clone();
    j1.on = true;
    j1.members = vec![m[0].clone(), m[1].clone()];
    let mut j2 = base;
    j2.on = true;
    j2.members = vec![m[1].clone(), m[2].clone()];
    k.joints = vec![j0, j1, j2];
    app.dialog = Some(d);
    app.preview.joint_plate_groups = vec![(0, vec!["Joint plate".into()]), (1, vec!["Joint plate (2)".into(), "Joint plate (3)".into()])];

    // Viewport plate -> JOINTS row (skipping unticked row 0), including when `app.dialog` is
    // temporarily taken out during dialog rendering (`joint_of_plate_in`).
    assert_eq!(crate::dialogs_joint_plate::joint_of_plate(&app, "Joint plate"), Some(1));
    assert_eq!(crate::dialogs_joint_plate::joint_of_plate(&app, "Joint plate (3)"), Some(2));
    assert_eq!(crate::dialogs_joint_plate::joint_of_plate(&app, "Other"), None);
    let taken = app.dialog.take().unwrap();
    let Kind::JointPlate(taken_k) = &taken.kind else { panic!("expected JointPlate") };
    assert_eq!(crate::dialogs_joint_plate::joint_of_plate_in(&app, &taken_k.joints, "Joint plate"), Some(1));
    assert_eq!(crate::dialogs_joint_plate::joint_of_plate_in(&app, &taken_k.joints, "Joint plate (3)"), Some(2));
    app.dialog = Some(taken);

    // Unticked row hovered -> nothing lit.
    joint_plate(app.dialog.as_mut().unwrap()).hover_joint = Some(0);
    assert!(crate::dialogs_joint_plate::hovered_plates(&app).is_empty());

    // Ticked row 1 hovered -> plate group 0 lit.
    joint_plate(app.dialog.as_mut().unwrap()).hover_joint = Some(1);
    assert_eq!(crate::dialogs_joint_plate::hovered_plates(&app), vec!["Joint plate"]);

    // Member Reach row hovered -> both tube and joint 2's plates lit.
    {
        let k = joint_plate(app.dialog.as_mut().unwrap());
        k.hover_joint = None;
        k.hover_reach = Some((2, m[2].clone()));
    }
    assert_eq!(crate::dialogs_joint_plate::hovered_tube(&app), Some(m[2].as_str()));
    assert_eq!(crate::dialogs_joint_plate::hovered_plates(&app), vec!["Joint plate (2)", "Joint plate (3)"]);

    // Viewport tube hover recognizes only members of ticked joints.
    assert!(!crate::dialogs_joint_plate::has_member_tube(&app, "Unticked Tube"));
    assert!(crate::dialogs_joint_plate::has_member_tube(&app, &m[0]));
    assert!(crate::dialogs_joint_plate::has_member_tube(&app, &m[2]));
}

/// The Rules section is hidden in the Joint Plate dialog and Rule Set defaults to None.
#[test]
fn joint_plate_rules_section_is_hidden_and_defaults_to_none() {
    let mut h = crate::scenario::Harness::new();
    let (app, m) = joint_plate_k();
    *h.app = app;
    let face = chord_top(&h.app, &m[0]);
    let mut d = joint_plate_dialog(&mut h.app, face);
    d.extra.insert("feature_edit_name".into(), json!("Joint plate 1"));
    h.app.dialog = Some(d);
    h.frames(3);
    // When editing a Joint Plate, the Name row sits at the top of the dialog (above Edges).
    let name_pos = crate::scenario::handle_at("dialog:Name").expect("Name row should be rendered");
    let edges_pos = crate::scenario::handle_at("dialog:Edges").expect("Edges row should be rendered");
    assert!(name_pos.y < edges_pos.y, "Name row ({name_pos:?}) should be above Edges ({edges_pos:?})");
    // Rules section is hidden and Rule Set defaults to None (index 0).
    assert!(crate::scenario::handle_at("dialog:Rule Set").is_none(), "Rules section must be hidden");
    let Kind::JointPlate(k) = &h.app.dialog.as_ref().unwrap().kind else { panic!("expected JointPlate") };
    assert_eq!(k.rules.set, 0, "Rule Set must default to None");
}

/// Sharp corner Cut-back is disabled when Sharp corner < Angle is 0, enabled when > 0, and
/// round-trips through command execution and editing.
#[test]
fn sharp_corner_cutback_disables_at_zero_and_round_trips() {
    let mut h = crate::scenario::Harness::new();
    let (app, m) = joint_plate_k();
    *h.app = app;
    let face = chord_top(&h.app, &m[0]);
    h.app.dialog = Some(joint_plate_dialog(&mut h.app, face));
    assert!(!crate::dialogs_joint_plate::sharp_angle_active(&h.app, "0 deg"));
    assert!(!crate::dialogs_joint_plate::sharp_angle_active(&h.app, "0"));
    assert!(!crate::dialogs_joint_plate::sharp_angle_active(&h.app, ""));
    assert!(crate::dialogs_joint_plate::sharp_angle_active(&h.app, "30 deg"));
    assert!(crate::dialogs_joint_plate::sharp_angle_active(&h.app, "30"));

    // At default 0 deg, Sharp corner Cut-back is disabled in AccessKit.
    h.frames(3);
    let cutback_disabled = |h: &crate::scenario::Harness| {
        h.output.accesskit_update.as_ref().and_then(|u| {
            u.nodes
                .iter()
                .find(|(_, n)| n.label() == Some("Sharp corner Cut-back") && n.role() == egui::accesskit::Role::TextInput)
                .map(|(_, n)| n.is_disabled())
        })
    };
    assert_eq!(cutback_disabled(&h), Some(true), "Sharp corner Cut-back must be disabled when angle is 0");

    // Setting Sharp corner < Angle > 0 enables Sharp corner Cut-back and sends both fields.
    {
        let k = joint_plate(h.app.dialog.as_mut().unwrap());
        k.sharp_corner_angle = "30 deg".into();
        k.sharp_corner_cutback = "40 mm".into();
    }
    h.frames(3);
    assert_eq!(cutback_disabled(&h), Some(false), "Sharp corner Cut-back must be enabled when angle > 0");

    let cmds = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(cmds[0].1["sharp_corner_angle"], "30 deg");
    assert_eq!(cmds[0].1["sharp_corner_cutback"], "40 mm");
    run_all(&mut h.app, cmds);
    let id = h.app.session.doc.features.last().unwrap().id;
    let edited = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    let Kind::JointPlate(ek) = &edited.kind else { panic!("expected JointPlate") };
    assert_eq!(ek.sharp_corner_angle, "30 deg");
    assert_eq!(ek.sharp_corner_cutback, "40 mm");
}

/// Member hole diameter warns inline when smaller than Plate hole diameter, stays silent when
/// blank or >= Plate hole diameter, and round-trips through command execution and editing.
#[test]
fn member_hole_diameter_warns_when_smaller_and_round_trips() {
    let mut h = crate::scenario::Harness::new();
    let (app, m) = joint_plate_k();
    *h.app = app;
    let face = chord_top(&h.app, &m[0]);
    h.app.dialog = Some(joint_plate_dialog(&mut h.app, face));
    {
        let k = joint_plate(h.app.dialog.as_mut().unwrap());
        k.hole_diameter = "10 mm".into();
        k.member_hole_diameter = String::new();
    }
    let warn_of = |app: &SolveApp| {
        let Kind::JointPlate(k) = &app.dialog.as_ref().unwrap().kind else { panic!("expected JointPlate") };
        crate::dialogs_joint_plate::member_hole_warning(app, k)
    };
    assert!(warn_of(&h.app).is_none());
    joint_plate(h.app.dialog.as_mut().unwrap()).member_hole_diameter = "12 mm".into();
    assert!(warn_of(&h.app).is_none());
    joint_plate(h.app.dialog.as_mut().unwrap()).member_hole_diameter = "8 mm".into();
    assert!(warn_of(&h.app).is_some());

    let cmds = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(cmds[0].1["member_hole_diameter"], "8 mm");
    run_all(&mut h.app, cmds);
    let id = h.app.session.doc.features.last().unwrap().id;
    let edited = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    let Kind::JointPlate(ek) = &edited.kind else { panic!("expected JointPlate") };
    assert_eq!(ek.member_hole_diameter, "8 mm");
}

/// Standard steel size picker: selecting Standard mode builds members by named size (`IPE 200`,
/// `UPN 200`, `UA 100x50x8`), Edit Feature reopens in Standard mode on the same family and size,
/// and switching back to Custom pre-fills the size's dimensions for custom edits.
#[test]
fn standard_size_picker_builds_reopens_and_copies_to_custom() {
    let mut app = frame_app();
    let lines = frame_lines(&app);
    let mut d = dialog_on(&mut app, &lines[..1]);
    // Default stays Custom so existing behavior is unchanged.
    assert!(!member(&mut d).standard_size);
    let m = member(&mut d);
    m.standard_size = true;
    assert_eq!(m.selected_standard_size().map(|s| s.name.as_str()), Some("IPE 200"));
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(c[0].1["profile"], json!({"size": "IPE 200"}), "{}", c[0].1);
    run_all(&mut app, c);
    assert_eq!(body_names(&app), ["IPE 200"]);

    // Edit Feature restores Standard mode on IPE 200, then switches to UPN 200.
    let f = app.session.doc.features.last().unwrap().id;
    let mut e = edit_dialog(&app, f, None).unwrap();
    let m = member(&mut e);
    assert!(m.standard_size);
    assert_eq!(m.selected_standard_size().map(|s| s.name.as_str()), Some("IPE 200"));
    assert!(m.select_standard_size("UPN 200"));
    let c = apply_commands(&app, &e).unwrap();
    assert_eq!(c[0].0, "timeline.redefine");
    assert_eq!(c[0].1["params"]["profile"], json!({"size": "UPN 200"}), "{}", c[0].1);
    run_all(&mut app, c);

    // Reopen on UPN 200, then verify aliases and Custom fallback.
    let mut e2 = edit_dialog(&app, f, None).unwrap();
    let m2 = member(&mut e2);
    assert!(m2.standard_size);
    assert_eq!(m2.selected_standard_size().map(|s| s.name.as_str()), Some("UPN 200"));
    assert!(m2.select_standard_size("HE 200 A"));
    assert_eq!(m2.selected_standard_size().map(|s| s.name.as_str()), Some("HEA 200"));
    assert!(m2.select_standard_size("L 100x50x8"));
    assert_eq!(m2.selected_standard_size().map(|s| s.name.as_str()), Some("UA 100x50x8"));
    // Switching back to Custom keeps the loaded dimensions editable.
    m2.load_dims_from_spec(&frame::ProfileSpec::of_size(m2.selected_standard_size().unwrap()));
    m2.standard_size = false;
    let c = apply_commands(&app, &e2).unwrap();
    assert_eq!(c[0].1["params"]["profile"]["kind"], json!("angle"), "{}", c[0].1);
    assert_eq!(c[0].1["params"]["profile"]["height"], json!("100 mm"), "{}", c[0].1);
    assert_eq!(c[0].1["params"]["profile"]["width"], json!("50 mm"), "{}", c[0].1);
    assert_eq!(c[0].1["params"]["profile"]["thickness"], json!("8 mm"), "{}", c[0].1);
}

/// A saved member naming a standard size (`RSC 203x89`) whose saved dimensions differ from the
/// catalogue (for example a height of 200 instead of 203.2) reopens on its plain profile with the
/// saved dimensions, and confirming without changes keeps that height instead of replacing it from
/// the table.
#[test]
fn editing_a_named_size_with_custom_saved_dimensions_keeps_them() {
    let mut app = frame_app();
    let lines = frame_lines(&app);
    app.run("frame.member", json!({"sketch": sketch_id(&app, "Frame"), "lines": &lines[..1], "profile": {"size": "RSC 203x89"}})).unwrap();
    let f = app.session.doc.features.last().unwrap().id;
    let feat = app.session.doc_mut().feature_mut(f).unwrap();
    if let FeatureKind::FrameMember { profile: MemberProfile::Library { profile }, .. } = &mut feat.kind {
        let mut saved = serde_json::to_value(&*profile).unwrap();
        saved["height"] = json!("200");
        *profile = serde_json::from_value(saved).unwrap();
    } else {
        panic!("expected a library frame member");
    }

    let mut e = edit_dialog(&app, f, None).unwrap();
    let m = member(&mut e);
    assert!(!m.standard_size, "mismatched saved dimensions must stay on the plain profile");
    assert_eq!(frame::profile_kinds()[m.kind].kind, "channel");
    let c = apply_commands(&app, &e).unwrap();
    assert_eq!(c[0].0, "timeline.redefine");
    let prof = &c[0].1["params"]["profile"];
    assert_eq!(prof["kind"], json!("channel"), "{prof}");
    assert!(prof.get("size").is_none(), "must not overwrite with table lookup: {prof}");
    assert_eq!(prof["height"], json!("200 mm"), "{prof}");
    run_all(&mut app, c);
    let FeatureKind::FrameMember { profile: MemberProfile::Library { profile }, .. } = &app.session.doc.feature(f).unwrap().kind else {
        panic!("expected a library frame member after redefine");
    };
    assert_eq!(profile.dims.get("height").map(|e| e.as_str()), Some("200 mm"));
}

/// Interactive UI check: choosing Standard Size in Profile exposes Family and Size dropdowns,
/// builds a European section (`UPN 320`), and switching back to Channel copies its dimensions for
/// custom editing.
#[test]
fn standard_size_picker_switches_family_and_size_in_the_dialog() {
    let mut h = crate::scenario::Harness::new();
    for (id, p) in frame_commands() {
        h.app.run(id, p).unwrap();
    }
    let lines = frame_lines(&h.app);
    h.app.session.selection = lines[..1].iter().map(|id| Sel::SketchCurve { id: id.clone(), sketch: None }).collect();
    h.step(&json!({"start": "frame.member"})).unwrap();
    h.frames(4);
    h.step(&json!({"click": {"handle": "dialog:Profile"}})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:Profile:Standard Size"}})).unwrap();
    h.frames(4);
    h.step(&json!({"click": {"handle": "dialog:Family"}})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:Family:UPN (Channel)"}})).unwrap();
    h.frames(3);
    h.step(&json!({"click": {"handle": "dialog:Size"}})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:Size:UPN 320"}})).unwrap();
    h.frames(3);
    let c = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(c[0].1["profile"], json!({"size": "UPN 320"}), "{:?}", c[0].1);
    h.step(&json!({"click": {"handle": "dialog:Profile"}})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:Profile:Channel"}})).unwrap();
    h.frames(4);
    let c = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(c[0].1["profile"]["kind"], json!("channel"), "{:?}", c[0].1);
    assert_eq!(c[0].1["profile"]["height"], json!("320 mm"), "{:?}", c[0].1);
}

#[test]
fn frame_section_picker_handles_design_sketch_and_dxf_file_with_overall_dimensions() {
    use crate::frame_section_picker::SectionSource;
    use solidcraft_engine::io::Geom2;

    let mut h = crate::scenario::Harness::new();
    let app = &mut h.app;
    // Path sketch: 200 mm line.
    app.run("sketch.create", json!({"plane": "XY", "name": "Frame"})).unwrap();
    app.run("sketch.line", json!({"points": [[0, 0], [200, 0]]})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    // In-design section sketch: two adjacent 20x30 mm rectangles side-by-side (combined W = 40, H = 30).
    app.run("sketch.create", json!({"plane": "XY", "name": "DoubleCell"})).unwrap();
    app.run("sketch.rectangle.two_point", json!({"p0": [-20, -15], "p1": [0, 15]})).unwrap();
    app.run("sketch.rectangle.two_point", json!({"p0": [0, -15], "p1": [20, 15]})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    let sec_id = app.session.doc.features.iter().find(|f| f.name == "DoubleCell").unwrap().id;

    app.start("frame.member");
    let mut d = app.dialog.take().unwrap();
    let frame_sk = app.session.doc.features.iter().find(|f| f.name == "Frame").unwrap().id;
    let line_id = app.session.doc.sketch(frame_sk).unwrap().curves[0].id.clone();
    d.inputs[0].items = vec![Sel::ExternalSketchCurve { sketch: frame_sk, id: line_id }];

    // Sketch mode with no selected enclosed area must require a selection rather than falling back to Built-in.
    if let Kind::Frame(m) = &mut d.kind {
        m.section_source = SectionSource::Sketch;
        m.picker.open = true;
        m.picker.design_sketch = Some(sec_id);
        m.whole = None;
        d.inputs[1].items.clear();
    }
    assert!(apply_commands(app, &d).is_err(), "empty Sketch mode must not fall back to Built-in");

    // Select both adjacent regions in Sketch mode and check combined overall W x H = 40 x 30 mm.
    if let Kind::Frame(m) = &mut d.kind {
        d.inputs[1].items = vec![Sel::Profile { sketch: sec_id, index: 0 }, Sel::Profile { sketch: sec_id, index: 1 }];
        let (title, count, overall) = m.picker.summary(app, m.section_source, &d.inputs, m.whole);
        assert_eq!(title, "DoubleCell");
        assert_eq!(count, 2);
        let sz = overall.expect("combined bounds").size();
        assert!((sz.x - 40.0).abs() < 1e-2 && (sz.y - 30.0).abs() < 1e-2, "got {sz:?}");
    }

    // Load a 2-section DXF file into File mode: opening a file does NOT auto-select any area.
    let two_rects = [
        ("0", Geom2::Line(Vec2::new(-15.0, -10.0), Vec2::new(15.0, -10.0))),
        ("0", Geom2::Line(Vec2::new(15.0, -10.0), Vec2::new(15.0, 10.0))),
        ("0", Geom2::Line(Vec2::new(15.0, 10.0), Vec2::new(-15.0, 10.0))),
        ("0", Geom2::Line(Vec2::new(-15.0, 10.0), Vec2::new(-15.0, -10.0))),
        ("0", Geom2::Line(Vec2::new(40.0, -10.0), Vec2::new(60.0, -10.0))),
        ("0", Geom2::Line(Vec2::new(60.0, -10.0), Vec2::new(60.0, 10.0))),
        ("0", Geom2::Line(Vec2::new(60.0, 10.0), Vec2::new(40.0, 10.0))),
        ("0", Geom2::Line(Vec2::new(40.0, 10.0), Vec2::new(40.0, -10.0))),
    ];
    let dxf = solidcraft_engine::io::write_dxf_entities(&two_rects, 4);
    let dxf_path = h.dir.join("section.dxf");
    std::fs::write(&dxf_path, dxf.as_bytes()).unwrap();
    let path_str = dxf_path.to_string_lossy().into_owned();

    if let Kind::Frame(m) = &mut d.kind {
        m.section_source = SectionSource::File;
        m.picker.load_file_path(&path_str);
        assert!(m.picker.error.is_none(), "{:?}", m.picker.error);
        assert!(m.picker.file_selected.is_empty(), "opening a file must not auto-select a section");
        // Pick the 30x20 mm section explicitly.
        let picked_idx =
            m.picker.loaded.as_ref().unwrap().sketches[0].profiles.iter().position(|p| (p.area - 600.0).abs() < 1.0).expect("30x20 section");
        m.picker.file_selected.insert(picked_idx);
        let (_, count, overall) = m.picker.summary(app, m.section_source, &d.inputs, m.whole);
        assert_eq!(count, 1);
        let sz = overall.expect("dxf bounds").size();
        assert!((sz.x - 30.0).abs() < 1e-2 && (sz.y - 20.0).abs() < 1e-2, "got {sz:?}");
        assert_eq!(crate::frame_section_picker::format_dim(&app.session.doc, 429.191588902), "429.19 mm");

        // A failed Change File keeps the previously loaded file, path, and selection intact.
        m.picker.load_file_path("/nonexistent/definitely-missing-section.dxf");
        assert!(m.picker.error.is_some());
        assert_eq!(m.picker.file_path.as_deref(), Some(path_str.as_str()));
        assert_eq!(m.picker.file_selected.len(), 1);
    }

    let cmds = apply_commands(app, &d).unwrap();
    let reply = app.run(&cmds[0].0, cmds[0].1.clone()).unwrap();
    let feat_id = reply["feature"].as_u64().unwrap();

    // Edit Feature while the source file is still on disk reloads ALL sections from that file
    // while keeping the saved section selected.
    let edit_live = edit_dialog(app, feat_id, None).unwrap();
    let Kind::Frame(m_live) = &edit_live.kind else { panic!("expected Frame dialog") };
    assert_eq!(m_live.section_source, SectionSource::File);
    assert_eq!(m_live.picker.loaded.as_ref().unwrap().sketches[0].profiles.len(), 2, "all sections from file are visible on edit");
    assert_eq!(m_live.picker.file_selected.len(), 1, "saved selection is preserved on edit");
    assert!(!m_live.picker.source_missing);

    // The supplier's DXF changes after the member is made: its 30 x 20 area is now 50 x 20, so the
    // area at the saved index is no longer the saved section. Edit Feature shows the saved section
    // and says the file changed, and OK after changing only the anchor keeps the section as made:
    // the same volume and the same box size (bherbruck's review of #33300).
    let measure = |app: &mut SolveApp| {
        let m = app.session.execute("inspect.measure", &json!({})).unwrap();
        let bodies = m["bodies"].as_array().unwrap().clone();
        bodies
            .iter()
            .map(|b| {
                let size: Vec<f64> = (0..3).map(|i| b["bbox"]["max"][i].as_f64().unwrap() - b["bbox"]["min"][i].as_f64().unwrap()).collect();
                (b["volume_mm3"].as_f64().unwrap(), size)
            })
            .collect::<Vec<_>>()
    };
    let made = measure(app);
    let changed = [
        ("0", Geom2::Line(Vec2::new(-25.0, -10.0), Vec2::new(25.0, -10.0))),
        ("0", Geom2::Line(Vec2::new(25.0, -10.0), Vec2::new(25.0, 10.0))),
        ("0", Geom2::Line(Vec2::new(25.0, 10.0), Vec2::new(-25.0, 10.0))),
        ("0", Geom2::Line(Vec2::new(-25.0, 10.0), Vec2::new(-25.0, -10.0))),
        ("0", Geom2::Line(Vec2::new(40.0, -10.0), Vec2::new(60.0, -10.0))),
        ("0", Geom2::Line(Vec2::new(60.0, -10.0), Vec2::new(60.0, 10.0))),
        ("0", Geom2::Line(Vec2::new(60.0, 10.0), Vec2::new(40.0, 10.0))),
        ("0", Geom2::Line(Vec2::new(40.0, 10.0), Vec2::new(40.0, -10.0))),
    ];
    std::fs::write(&dxf_path, solidcraft_engine::io::write_dxf_entities(&changed, 4).as_bytes()).unwrap();
    let mut edit_changed = edit_dialog(app, feat_id, None).unwrap();
    let Kind::Frame(m) = &mut edit_changed.kind else { panic!("expected Frame dialog") };
    assert!(m.picker.source_changed, "the changed file is noticed");
    let (_, count, overall) = m.picker.summary(app, m.section_source, &edit_changed.inputs, m.whole);
    assert_eq!(count, 1);
    let sz = overall.expect("saved bounds").size();
    assert!((sz.x - 30.0).abs() < 1e-2 && (sz.y - 20.0).abs() < 1e-2, "the saved section is shown: {sz:?}");
    m.anchor = if m.anchor == 0 { 1 } else { 0 };
    for (id, params) in apply_commands(app, &edit_changed).unwrap() {
        app.run(&id, params).unwrap();
    }
    let edited = measure(app);
    assert_eq!(edited.len(), made.len());
    for ((v0, s0), (v1, s1)) in made.iter().zip(&edited) {
        assert!((v0 - v1).abs() <= 1e-6 * v0, "volume {v0} → {v1}");
        assert!(s0.iter().zip(s1).all(|(a, b)| (a - b).abs() < 1e-6), "box {s0:?} → {s1:?}");
    }

    // Edit Feature after the source file is removed still recalls the saved custom section cleanly.
    let _ = std::fs::remove_file(&dxf_path);
    let edit = edit_dialog(app, feat_id, None).unwrap();
    let Kind::Frame(m) = &edit.kind else { panic!("expected Frame dialog") };
    assert_eq!(m.section_source, SectionSource::File);
    assert!(m.picker.source_missing);
    let (_, count, overall) = m.picker.summary(app, m.section_source, &edit.inputs, m.whole);
    assert_eq!(count, 1);
    let sz = overall.expect("recalled bounds").size();
    assert!((sz.x - 30.0).abs() < 1e-2 && (sz.y - 20.0).abs() < 1e-2, "got {sz:?}");
    // Saving while offline preserves the original source file_path metadata.
    let offline_cmds = apply_commands(app, &edit).unwrap();
    assert_eq!(offline_cmds[0].1["params"]["profile_custom"]["origin"]["file_path"], json!(path_str));

    // A section of two areas, a rectangle inside a rectangle both picked (a solid bar), is stored
    // merged into one region. Edit Feature on the untouched file reads it as the same section: both
    // areas selected, nothing said to have changed, the file kept (bherbruck's review of #33300).
    let nested = [
        ("0", Geom2::Line(Vec2::new(-20.0, -15.0), Vec2::new(20.0, -15.0))),
        ("0", Geom2::Line(Vec2::new(20.0, -15.0), Vec2::new(20.0, 15.0))),
        ("0", Geom2::Line(Vec2::new(20.0, 15.0), Vec2::new(-20.0, 15.0))),
        ("0", Geom2::Line(Vec2::new(-20.0, 15.0), Vec2::new(-20.0, -15.0))),
        ("0", Geom2::Line(Vec2::new(-10.0, -5.0), Vec2::new(10.0, -5.0))),
        ("0", Geom2::Line(Vec2::new(10.0, -5.0), Vec2::new(10.0, 5.0))),
        ("0", Geom2::Line(Vec2::new(10.0, 5.0), Vec2::new(-10.0, 5.0))),
        ("0", Geom2::Line(Vec2::new(-10.0, 5.0), Vec2::new(-10.0, -5.0))),
    ];
    let nested_path = h.dir.join("nested.dxf");
    std::fs::write(&nested_path, solidcraft_engine::io::write_dxf_entities(&nested, 4).as_bytes()).unwrap();
    let nested_str = nested_path.to_string_lossy().into_owned();
    if let Kind::Frame(m) = &mut d.kind {
        m.picker.load_file_path(&nested_str);
        assert!(m.picker.error.is_none(), "{:?}", m.picker.error);
        let count = m.picker.loaded.as_ref().unwrap().sketches[0].profiles.len();
        assert_eq!(count, 2, "the ring and the bore");
        m.picker.file_selected = (0..count).collect();
    }
    let cmds = apply_commands(app, &d).unwrap();
    let bar = app.run(&cmds[0].0, cmds[0].1.clone()).unwrap()["feature"].as_u64().unwrap();
    let edit_bar = edit_dialog(app, bar, None).unwrap();
    let Kind::Frame(m) = &edit_bar.kind else { panic!("expected Frame dialog") };
    assert!(!m.picker.source_changed, "the untouched file is the same section");
    assert_eq!(m.picker.file_selected.len(), 2, "both areas selected");
    assert_eq!(m.picker.loaded.as_ref().unwrap().sketches[0].profiles.len(), 2, "both areas shown");
    assert_eq!(m.picker.file_path.as_deref(), Some(nested_str.as_str()), "the file kept");
}

#[test]
fn frame_section_picker_companion_sheet_renders_for_sketch_and_file_modes() {
    use crate::frame_section_picker::SectionSource;
    let mut h = crate::scenario::Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Frame"})).unwrap();
    h.app.run("sketch.line", json!({"points": [[0, 0], [200, 0]]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "ProfileSketch"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [-20, -15], "p1": [20, 15]})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [-10, -5], "p1": [10, 5]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let sec_id = h.app.session.doc.features.iter().find(|f| f.name == "ProfileSketch").unwrap().id;

    h.step(&json!({"start": "frame.member"})).unwrap();
    h.frames(2);
    if let Some(Kind::Frame(m)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        m.section_source = SectionSource::Sketch;
        m.picker.open = true;
        m.picker.design_sketch = Some(sec_id);
    }
    h.frames(3);
    assert!(crate::scenario::rect_of("frame_section:window").is_some(), "companion sheet renders in Sketch mode");
    let canvas = crate::scenario::rect_of("frame_section:canvas").expect("2D enclosed-area canvas renders in Sketch mode");

    // Frame Member + companion sheet must settle with 1 pass per frame (no request_discard storm).
    let before_passes = h.ctx.cumulative_pass_nr();
    h.frames(1);
    assert_eq!(h.ctx.cumulative_pass_nr() - before_passes, 1, "Frame Member dialog must not call request_discard on settled frames");

    // Clicking inside the centre of an enclosed area (not on a perimeter line) selects and toggles it cleanly.
    let center = canvas.center();
    h.step(&json!({"move": [center.x, center.y]})).unwrap();
    h.frames(1);
    h.step(&json!({"click": [center.x, center.y]})).unwrap();
    h.frames(2);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[1].items.len(), 1, "clicking inside enclosed area selects it");
    h.step(&json!({"click": [center.x, center.y]})).unwrap();
    h.frames(2);
    assert!(h.app.dialog.as_ref().unwrap().inputs[1].items.is_empty(), "clicking inside enclosed area again unselects it");

    // Choosing a file from the dialog while `dialogs::show` has taken `app.dialog` invokes the host file picker and loads it.
    let rect = [
        ("0", solidcraft_engine::io::Geom2::Line(Vec2::new(-15.0, -10.0), Vec2::new(15.0, -10.0))),
        ("0", solidcraft_engine::io::Geom2::Line(Vec2::new(15.0, -10.0), Vec2::new(15.0, 10.0))),
        ("0", solidcraft_engine::io::Geom2::Line(Vec2::new(15.0, 10.0), Vec2::new(-15.0, 10.0))),
        ("0", solidcraft_engine::io::Geom2::Line(Vec2::new(-15.0, 10.0), Vec2::new(-15.0, -10.0))),
    ];
    let dxf = solidcraft_engine::io::write_dxf_entities(&rect, 4);
    let dxf_path = h.dir.join("picked.dxf");
    std::fs::write(&dxf_path, dxf.as_bytes()).unwrap();
    let path_str = dxf_path.to_string_lossy().into_owned();
    let chosen = path_str.clone();
    h.app.services.pick_file = Some(Box::new(move |_label, _exts| {
        let p = chosen.clone();
        Box::pin(async move { Some(p) })
    }));
    if let Some(Kind::Frame(m)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        m.section_source = SectionSource::File;
        m.picker.request_file_pick = true;
    }
    h.frames(3);
    let _ = std::fs::remove_file(&dxf_path);
    let Kind::Frame(m) = &h.app.dialog.as_ref().unwrap().kind else { panic!("expected Frame dialog") };
    assert_eq!(m.picker.loaded.as_ref().map(|l| l.file_name.as_str()), Some("picked.dxf"));
    assert!(m.picker.file_selected.is_empty(), "opening a file must not auto-select a section");
}

#[test]
fn a_saved_section_file_on_a_server_not_allowed_is_not_read() {
    // The path came with the design, so Edit Feature must not reach a network share for it:
    // the picker treats the source file as missing.
    let source = solidcraft_engine::doc::frame::ProfileSource {
        file_name: "section.dxf".into(),
        file_path: Some(r"\\some-server\share\section.dxf".into()),
        ..Default::default()
    };
    let mut picker = crate::frame_section_picker::SectionPicker::default();
    let calls = solidcraft_engine::io::vfs::file_calls();
    picker.load_saved_custom(&[], "section.dxf", Some(&source), None);
    assert_eq!(solidcraft_engine::io::vfs::file_calls(), calls, "nothing was asked of the disk or the network");
    assert!(picker.source_missing, "a refused path counts as a missing source file");
    assert!(picker.file_path.is_none());
}

#[test]
fn the_wheel_over_the_section_canvas_zooms_it_and_leaves_the_sheet_where_it_is() {
    use crate::frame_section_picker::SectionSource;
    let mut h = crate::scenario::Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Frame"})).unwrap();
    h.app.run("sketch.line", json!({"points": [[0, 0], [200, 0]]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Cells"})).unwrap();
    for i in 0..40 {
        h.app.run("sketch.rectangle.two_point", json!({"p0": [i * 12, 0], "p1": [i * 12 + 10, 10]})).unwrap();
    }
    h.app.run("sketch.finish", json!({})).unwrap();
    let cells = h.app.session.doc.features.iter().find(|f| f.name == "Cells").unwrap().id;
    h.step(&json!({"start": "frame.member"})).unwrap();
    h.frames(2);
    if let Some(Kind::Frame(m)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        m.section_source = SectionSource::Sketch;
        m.picker.open = true;
        m.picker.design_sketch = Some(cells);
    }
    h.frames(3);
    let canvas = crate::scenario::rect_of("frame_section:canvas").unwrap();
    h.frame_with(vec![egui::Event::PointerMoved(canvas.center())]);
    h.frame_with(vec![egui::Event::MouseWheel {
        source: egui::MouseWheelSource::Unknown,
        unit: egui::MouseWheelUnit::Line,
        delta: egui::vec2(0.0, -3.0),
        modifiers: egui::Modifiers::NONE,
        phase: egui::TouchPhase::Move,
    }]);
    h.frames(20);
    let after = crate::scenario::rect_of("frame_section:canvas").unwrap();
    assert!((after.top() - canvas.top()).abs() < 0.5, "the sheet scrolled under the wheel: {canvas:?} then {after:?}");
}
