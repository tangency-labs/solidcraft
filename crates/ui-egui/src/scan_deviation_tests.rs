use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::geom::Vec3Geom as _;
use solidcraft_engine::{ScanVertex, Sel, SurfaceAnalysis};

use super::{COMMAND, Probe};
use crate::scenario::Harness;
use crate::ui_kit::DetailValue as V;

/// The box and the triangle of #36509, seen from above: 20 x 10 x 5 mm, and a scan of three
/// corners 0.25 mm below, on and 0.25 mm above its top.
fn box_and_scan() -> Harness {
    with_scan("v -2 -1 4.75\nv 0 1 5\nv 2 -1 5.25\nf 1 3 2\n")
}

fn with_scan(obj: &str) -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    let path = h.dir.join("Scan.obj");
    std::fs::write(&path, obj).unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 10, "height": 5, "corner": [-10, -5, 0], "body_name": "Box"})).unwrap();
    h.app.run("file.insert_mesh", json!({"path": path, "units": "mm"})).unwrap();
    h.run(&json!([{"call": "ui.view", "params": {"view": "top"}}, {"frames": 2}])).unwrap();
    h
}

fn scan(h: &Harness) -> String {
    h.app.session.world_state().unwrap().bodies.iter().find(|b| b.body.is_mesh()).unwrap().name.clone()
}

fn show(h: &mut Harness, more: Value) -> Value {
    let mut p = json!({"mesh": scan(h), "body": "Box"});
    p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    let r = h.app.run(COMMAND, p).unwrap();
    super::settle(h);
    h.frames(1);
    r
}

thread_local! {
    static HELD: std::cell::RefCell<Option<std::sync::mpsc::Receiver<()>>> = const { std::cell::RefCell::new(None) };
}

/// Hold the next worker before it measures, until what this returns is dropped.
fn hold() -> std::sync::mpsc::Sender<()> {
    let (release, held) = std::sync::mpsc::channel();
    HELD.set(Some(held));
    release
}

/// What a worker waits for before it measures ([`hold`]).
pub(super) fn held() -> impl FnOnce() + Send + 'static {
    let held = HELD.take();
    move || {
        let _ = held.map(|held| held.recv());
    }
}

/// The status row's card of the map on.
fn card(h: &Harness) -> crate::ui_kit::Details {
    let effect = h.app.session.status_items().into_iter().find(|i| i.command == COMMAND).expect("a status row");
    crate::viewport_details::description(&h.app, &effect)
}

/// #36509: the dialog takes the scan and the body to measure to. Measured, the scan has its
/// colours, the body is see-through, and the key and the card say what the numbers are. A second
/// click on the command turns it off. None of it is an undo step.
#[test]
fn the_dialog_colours_a_scan() {
    let mut h = box_and_scan();
    let (doc, undo) = (h.app.session.doc.clone(), h.app.session.undo.len());
    h.app.start(COMMAND);
    let name = scan(&h);
    let d = h.app.dialog.as_mut().expect("the dialog");
    d.inputs[0].items = vec![Sel::Body { name: name.clone() }];
    d.inputs[1].items = vec![Sel::Body { name: "Box".into() }];
    h.frames(2);
    h.step(&json!({"widget": "OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    assert_eq!(h.app.session.analysis, Some(SurfaceAnalysis::Deviation { tolerance: 0.1, end: None }));
    super::settle(&mut h);
    assert!(super::map_of(&h.app, &name).is_some() && super::map_of(&h.app, "Box").is_none());
    assert!(h.app.display_opacity("Box") < 0.5 && h.app.display_opacity(&name) > 0.99);

    let rows: Vec<String> = super::legend(&h.app).unwrap().2.into_iter().map(|(_, text, _)| text).collect();
    let mm = |v: f64| crate::prefs::show_mm(&h.app, v, 1);
    assert_eq!(rows.len(), 9, "four steps each way and the middle: {rows:?}");
    assert_eq!(rows[4], format!("±{}", mm(0.1)));
    // Four even steps from 0.1 to the largest distance, 0.25 mm.
    assert_eq!(rows[0], format!("+{} … +{}", mm(0.2125), mm(0.25)));
    assert_eq!(rows[8], format!("\u{2212}{} … \u{2212}{}", mm(0.2125), mm(0.25)));
    let card = card(&h);
    let read = |label: &str| card.readout.iter().find(|(l, _)| l == label).map(|(_, v)| v.as_str());
    assert_eq!(read("Within tolerance"), Some("33.3% (1)"));
    assert_eq!(read("Largest distance"), Some(mm(0.25).as_str()));
    assert_eq!(read("Mean distance"), Some(mm(0.5 / 3.0).as_str()));
    assert_eq!(read("RMS distance"), Some(mm((0.125_f64 / 3.0).sqrt()).as_str()));
    assert_eq!((read("Vertices sampled"), read("Not measured")), (Some("3 / 3"), Some("0")));
    assert_eq!(read("Body without scan"), None, "not measured unless asked for");

    h.app.start(COMMAND);
    assert!(h.app.dialog.is_none() && h.app.session.analysis.is_none() && super::legend(&h.app).is_none());
    assert!(h.app.display_opacity("Box") > 0.99);
    assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc) && undo == h.app.session.undo.len());
}

/// The dialog's picks as the command reads them: a body, or faces of one body.
#[test]
fn the_dialog_measures_to_a_body_or_to_faces_of_one() {
    let body = |name: &str| Sel::Body { name: name.into() };
    let face = |body: &str, index: usize| Sel::Face { body: body.into(), index, point: Vec3::ZERO };
    let params = |scan: &[Sel], to: &[Sel]| super::dialog_params(scan, to, "0.2 mm", false);
    let whole = json!({"mesh": "Scan", "body": "Box", "tolerance": "0.2 mm", "reverse": false});
    assert_eq!(params(&[body("Scan")], &[body("Box")]).unwrap(), whole);
    assert_eq!(params(&[body("Scan")], &[body("Box"), face("Box", 1)]).unwrap(), whole);
    assert_eq!(params(&[body("Scan")], &[face("Box", 3), face("Box", 1)]).unwrap()["faces"], json!([3, 1]));
    assert!(params(&[body("Scan")], &[face("Box", 3), face("Lid", 1)]).is_err(), "faces of two bodies");
    assert!(params(&[body("Scan")], &[]).is_err() && params(&[], &[body("Box")]).is_err());
}

/// #36509: the scan lies on the body, here half of it just under the top: the first box takes the
/// scan alone and the second the body alone, whichever is in front.
#[test]
fn each_box_takes_its_own_kind_of_body() {
    let mut h = box_and_scan();
    let name = scan(&h);
    h.app.start(COMMAND);
    let hit = |body: &str| crate::viewport::Hit::Face { body: body.into(), index: 0, point: Vec3::ZERO };
    let d = h.app.dialog.as_mut().unwrap();
    let mut taken = |active: usize, body: &str| {
        d.active = active;
        d.candidate_on(&h.app.session, &hit(body), None)
    };
    assert!(matches!(taken(0, &name), Some(Sel::Body { name: n }) if n == name));
    assert_eq!(taken(0, "Box"), None);
    assert!(matches!(taken(1, "Box"), Some(Sel::Face { body, .. }) if body == "Box"));
    assert_eq!(taken(1, &name), None);

    // Clicked where the scan is at 4.79 mm, under the top at 5 mm, and where it is at 5.21 mm.
    for x in [-1.7, 1.7] {
        for (active, over) in [(0, &name), (1, &"Box".to_string())] {
            let d = h.app.dialog.as_mut().unwrap();
            d.inputs.iter_mut().for_each(|i| i.items.clear());
            d.active = active;
            h.run(&json!([{"frames": 2}, {"click": {"world": [x, -0.9, 5]}}, {"frames": 2}])).unwrap();
            let items = &h.app.dialog.as_ref().unwrap().inputs[active].items;
            let body = match items.as_slice() {
                [Sel::Body { name }] => name,
                [Sel::Face { body, .. }] => body,
                other => panic!("box {active} at {x}: {other:?}"),
            };
            assert_eq!(body, over);
        }
    }
}

/// #36509: resting on the scan shows its nearest vertex's distance and the body's closest point,
/// also where the see-through body lies in front of it.
#[test]
fn the_pointer_reads_the_distance_and_the_closest_point() {
    let mut h = box_and_scan();
    show(&mut h, json!({}));
    let line = |h: &Harness, at: [f64; 3]| super::probe(&h.app, (Vec3::new(at[0], at[1], 50.0), Vec3::new(0.0, 0.0, -1.0)));
    let found = line(&h, [-1.8, -0.95, 0.0]).expect("the corner under the box's top");
    assert!((found.at - Vec3::new(-2.0, -1.0, 4.75)).length() < 1e-9);
    let mm = |v: f64| crate::prefs::show_mm(&h.app, v, 1);
    let bare = |v: f64| crate::prefs::show_mm_bare(&h.app, v);
    let point = |p: [f64; 3]| p.map(bare).join(", ");
    assert_eq!(
        super::probe_lines(&h.app, &found),
        [
            format!("\u{2212}{}", mm(0.25)),
            format!("Scan vertex: {}", point([-2.0, -1.0, 4.75])),
            format!("Closest point on the body: {}", point([-2.0, -1.0, 5.0])),
        ]
    );
    assert_eq!(super::probe_lines(&h.app, &Probe { at: found.at, vertex: ScanVertex::Failed })[0], "Not measured");
    assert_eq!(super::probe_lines(&h.app, &Probe { at: found.at, vertex: ScanVertex::Skipped })[0], "Not sampled");
    assert_eq!(line(&h, [6.0, 0.0, 0.0]), None, "off the scan");

    // A tip waits half a second.
    h.run(&json!([{"move": {"world": [1.7, -0.9, 5.2]}}, {"frames": 60}])).unwrap();
    assert!(crate::scenario::rect_of("scan_deviation:probe").is_some(), "marked on the scan");
    assert!(crate::scenario::rect_of("kit:tooltip").is_some(), "and read beside the pointer");
    h.run(&json!([{"move": {"world": [7, 0, 5]}}, {"frames": 3}])).unwrap();
    assert!(crate::scenario::rect_of("scan_deviation:probe").is_none());
}

/// #36509: the colours stay to read under the pointer: a scan with a map is not lit over when it is
/// pointed at, whole or by its face, and it is again once the map is off.
#[test]
fn the_pointer_leaves_the_colours_to_read() {
    let mut h = box_and_scan();
    let name = scan(&h);
    let filled = |h: &mut Harness| {
        let whole = {
            h.app.viewport.hover = None;
            h.app.viewport.hover_bodies = vec![name.clone()];
            crate::viewport::build_highlight(&h.app)
        };
        h.app.viewport.hover_bodies.clear();
        h.app.viewport.hover = Some(crate::viewport::Hit::Face { body: name.clone(), index: 0, point: Vec3::new(0.0, 0.0, 5.0) });
        let face = crate::viewport::build_highlight(&h.app);
        [whole, face].map(|lit| {
            let drawn = lit.hover_planned.len() + lit.hover_blocks.len() + lit.hover_instanced.len() + lit.hover_face_instanced.len();
            drawn + usize::from(lit.hover_body.is_some()) + lit.merged().tris.len()
        })
    };
    assert!(filled(&mut h).iter().all(|n| *n > 0), "lit as any body without a map");
    show(&mut h, json!({}));
    assert_eq!(filled(&mut h), [0, 0]);
    show(&mut h, json!({"clear": true}));
    assert!(filled(&mut h).iter().all(|n| *n > 0));
}

/// #36509: a change of either body takes the old colours away at once and measures again.
#[test]
fn a_change_of_the_body_measures_the_scan_again() {
    let mut h = box_and_scan();
    show(&mut h, json!({"reverse": true}));
    let name = scan(&h);
    let before = super::map_of(&h.app, &name).unwrap();
    assert!(card(&h).readout.iter().any(|(label, value)| label == "Body without scan" && value.contains('%')), "the gap has its own row");
    h.app.run("solid.move", json!({"bodies": ["Box"], "translate": [0, 0, 1]})).unwrap();
    assert!(super::map_of(&h.app, &name).is_none(), "the old result is not shown");
    super::settle(&mut h);
    let after = super::map_of(&h.app, &name).expect("measured again");
    assert!(!std::sync::Arc::ptr_eq(&before, &after));
    assert_eq!(after.measured(0.1).max_abs_mm.map(|v| (v * 1e6).round() / 1e6), Some(1.25), "4.75 lies 1.25 mm under the top at 6");
}

/// #36509: the command returns at once and a worker measures beside the window, an operation of its
/// own. Esc stops it; it is not started again until the map is asked for again.
#[test]
fn escape_stops_the_measuring() {
    let mut h = box_and_scan();
    let p = json!({"mesh": scan(&h), "body": "Box", "reverse": true});
    let release = hold();
    assert_eq!(h.app.run(COMMAND, p.clone()).unwrap()["measuring"], true, "not on the window's thread");
    h.frames(1);
    let m = h.app.scan_measuring.as_ref().expect("a worker measures");
    let row = crate::operations::current(&h.app).into_iter().find(|r| r.key == super::key(m)).expect("the measuring is an operation");
    assert!(row.cancellable());
    h.run(&json!([{"key": "Escape"}])).unwrap();
    drop(release);
    super::settle(&mut h);
    assert!(h.app.session.scan_deviation_kept().is_none(), "nothing of a stopped measuring is shown");
    assert_eq!(super::setting(&h.app, 0.1), "Stopped");
    h.frames(3);
    assert!(h.app.scan_measuring.is_none(), "not started again by itself");
    h.app.run(COMMAND, p).unwrap();
    super::settle(&mut h);
    assert!(h.app.session.scan_deviation_kept().is_some(), "asked for again, it is measured");
}

/// #36509: a measuring that is refused ends as failed in the list of operations, with its reason.
/// Here the faces measured to are gone: the box loses the walls of a hole.
#[test]
fn a_refused_measuring_ends_as_failed() {
    let mut h = box_and_scan();
    h.app.run("solid.box", json!({"length": 2, "width": 2, "height": 9, "corner": [5, 0, -1], "operation": "cut", "targets": ["Box"]})).unwrap();
    show(&mut h, json!({"faces": [9]}));
    assert!(h.app.session.scan_deviation_kept().is_some());
    let release = hold();
    h.app.run("edit.undo", json!({})).unwrap();
    h.frames(3);
    let key = super::key(h.app.scan_measuring.as_ref().expect("measured again"));
    drop(release);
    super::settle(&mut h);
    let listed = crate::operations::control(&mut h.app, &json!({})).unwrap();
    let ended = listed["finished"].as_array().unwrap().iter().find(|f| f["key"] == key.as_str()).expect("listed").clone();
    assert_eq!(ended["outcome"], "failed", "{ended}");
    assert!(ended["error"].as_str().is_some_and(|e| e.contains("face")), "{ended}");
}

/// #36509: what is selected before the command goes to the box that takes it: the scan to the
/// first, and the body, or its faces, to the second.
#[test]
fn a_selection_fills_the_box_of_its_kind() {
    let mut h = box_and_scan();
    let name = scan(&h);
    let body = |name: &str| Sel::Body { name: name.into() };
    let face = |body: &str, index: usize| Sel::Face { body: body.into(), index, point: Vec3::ZERO };
    let mut filled = |selection: Vec<Sel>| {
        h.app.dialog = None;
        h.app.session.selection = selection;
        h.app.start(COMMAND);
        h.app.dialog.as_ref().unwrap().inputs.iter().map(|i| i.items.clone()).collect::<Vec<_>>()
    };
    let faces = [face("Box", 1), face("Box", 3)];
    assert_eq!(filled(faces.to_vec()), [vec![], faces.to_vec()]);
    assert_eq!(filled(vec![body("Box"), body(&name)]), [vec![body(&name)], vec![body("Box")]]);
    assert_eq!(filled(vec![face(&name, 0), face("Box", 1)]), [vec![body(&name)], vec![face("Box", 1)]]);
}

/// #36509: over a map every pointer move draws a frame: one from vertex to vertex of the same face
/// lights up nothing new, but reads another distance.
#[test]
fn every_move_over_a_map_draws_a_frame() {
    let mut h = box_and_scan();
    let over = json!([{"move": {"world": [1.7, -0.9, 5.2]}}, {"frames": 3}]);
    h.run(&over).unwrap();
    assert!(h.app.viewport.quiet_motion.is_some(), "a still view, only hovered");
    show(&mut h, json!({}));
    h.run(&over).unwrap();
    assert!(h.app.viewport.quiet_motion.is_none());
}

/// #36509: a step of a Motion Study with another configuration shows other bodies under the same
/// names, which were not measured: no colours and nothing to read until the study is closed.
#[test]
fn a_motion_study_step_of_other_bodies_has_no_map() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("parameters.add", json!({"name": "high", "expression": "5 mm"})).unwrap();
    for (component, corner) in [("Frame", [0, 0, 0]), ("Arm", [0, 0, 20])] {
        h.app.run("component.create", json!({"name": component})).unwrap();
        h.app.run("solid.box", json!({"length": 20, "width": 10, "height": "high", "corner": corner, "body_name": component})).unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
    }
    let frame = h.app.session.doc.occurrences.iter().find(|o| o.name.starts_with("Frame:")).unwrap().id;
    h.app.run("occurrence.ground", json!({"occurrence": frame, "grounded": true})).unwrap();
    let side = |occurrence: &str, z: f64| json!({"occurrence": occurrence, "face": [10, 5, z]});
    h.app.run("joint.create", json!({"type": "revolute", "name": "Hinge", "a": side("Frame:1", 5.0), "b": side("Arm:1", 20.0)})).unwrap();
    let path = h.dir.join("Scan.obj");
    std::fs::write(&path, "v 2 2 4.75\nv 4 6 5\nv 6 2 5.25\nf 1 3 2\n").unwrap();
    h.app.run("file.insert_mesh", json!({"path": path, "units": "mm"})).unwrap();
    h.app.run("config.configure", json!({"params": ["high"]})).unwrap();
    for (name, high) in [("High", "8 mm"), ("Low", "5 mm")] {
        h.app.run("config.row", json!({"name": name, "values": {"param:high": high}})).unwrap();
    }
    h.app.run("config.activate", json!({"row": "Low"})).unwrap();
    h.app
        .run("motion.study", json!({"name": "Grow", "steps": 50, "keys": [{"joint": "Hinge", "points": [[0, 0], [50, 90]]}], "configs": [{"step": 0, "config": "High"}]}))
        .unwrap();
    let name = scan(&h);
    let target = h.app.session.world_state().unwrap().bodies.iter().find(|b| b.name.contains("Frame")).unwrap().name.clone();
    h.app.run(COMMAND, json!({"mesh": name, "body": target})).unwrap();
    super::settle(&mut h);
    let ray = (Vec3::new(2.3, 2.1, 50.0), Vec3::new(0.0, 0.0, -1.0));
    assert!(super::map_of(&h.app, &name).is_some() && super::probe(&h.app, ray).is_some());

    h.app.start("motion.study");
    crate::dialogs_motion::open_study(&mut h.app, "Grow");
    h.frames(2);
    assert!(crate::dialogs_motion::preview_world(&h.app).is_some(), "the step shows the other configuration");
    h.app.viewport.hover = None;
    assert!(super::map_of(&h.app, &name).is_none() && super::probe(&h.app, ray).is_none());
    crate::dialogs::cancel(&mut h.app);
    h.frames(1);
    assert!(super::map_of(&h.app, &name).is_some(), "the same measurement again");
}

/// The card's fields send the map as it is with the one value changed.
#[test]
fn the_card_edits_one_setting_and_keeps_the_others() {
    let mut h = box_and_scan();
    show(&mut h, json!({"tolerance": "0.05 mm", "max_samples": 2}));
    let edit = |h: &Harness, id: &str, v: V| super::edit_params(&h.app, 0.05, None, id, &v).unwrap();
    let length = |v: f64| V::Length { value: v, units: "mm".into(), decimals: 3 };
    let same = json!({"mesh": scan(&h), "body": "Box", "tolerance": "0.05 mm", "max_samples": 2, "reverse": false});
    let with = |key: &str, v: Value| {
        let mut p = same.clone();
        p[key] = v;
        p
    };
    assert_eq!(edit(&h, "tolerance", length(0.2)), with("tolerance", json!("0.2 mm")));
    assert_eq!(edit(&h, "end", length(3.0)), with("end", json!("3 mm")));
    assert_eq!(edit(&h, "reverse", V::Check(true)), with("reverse", json!(true)));
    assert_eq!(edit(&h, "fit", V::Check(true)), same);
    assert_eq!(edit(&h, "fit", V::Check(false)), with("end", json!("0.25 mm")), "the end as it is fitted now");
    for (id, v) in [("tolerance", length(0.2)), ("fit", V::Check(false)), ("reverse", V::Check(true))] {
        h.app.run(COMMAND, edit(&h, id, v)).unwrap();
    }
    // Every other vertex: the key names what was left out.
    super::settle(&mut h);
    let rows = super::legend(&h.app).unwrap().2;
    assert!(rows.iter().any(|(_, text, hatched)| text == "Not sampled" && *hatched), "{rows:?}");
}
