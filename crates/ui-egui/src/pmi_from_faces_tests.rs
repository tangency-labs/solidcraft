use super::*;
use crate::scenario::Harness;
use solidcraft_engine::geom::prelude::*;

/// The plate of #36625's example: four like bores, looked at from the front and above.
fn plate() -> Harness {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 100, "width": 60, "height": 10, "body_name": "Plate"})).unwrap();
    for (x, y) in [(20, 15), (80, 15), (80, 45), (20, 45)] {
        h.app
            .run("solid.cylinder", json!({"radius": 4, "height": 12, "base": [x, y, -1], "axis": "Z", "operation": "cut", "targets": ["Plate"]}))
            .unwrap();
    }
    h.frames(3);
    h
}

fn face(x: f64, y: f64, z: f64) -> Sel {
    Sel::Face { body: "Plate".into(), index: 0, point: Vec3::new(x, y, z) }
}

/// The pick with the index a click gives it.
fn exact(h: &Harness, sel: Sel) -> Sel {
    let Sel::Face { body, point, .. } = sel else { panic!("a face") };
    let (doc, model) = (&h.app.session.doc, &h.app.session.model);
    let found = doc.face_reference(model, &EdgePick::Point(point), &[]).unwrap();
    Sel::Face { body, index: doc.contact_face(model, &found).unwrap().index, point }
}

fn panel_mut(h: &mut Harness) -> &mut Panel {
    match h.app.dialog.as_mut().map(|d| &mut d.kind) {
        Some(Kind::PmiFromFaces(k)) => k,
        _ => panic!("the panel is open"),
    }
}

fn open_panel(h: &mut Harness) -> &mut Panel {
    match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::PmiFromFaces(_)) => {}
        _ => panic!("the panel is open"),
    }
    panel_mut(h)
}

/// Picks `at`, chooses the function and presses Set Function.
fn set(h: &mut Harness, at: Sel, function: &str) {
    let at = exact(h, at);
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![at];
    open_panel(h).new.function = FUNCTIONS.iter().position(|f| *f == function).unwrap();
    h.frames(2);
    h.step(&json!({"widget": "Set Function"})).unwrap();
    h.frames(2);
}

fn reply(h: &mut Harness) -> Value {
    h.frames(2);
    open_panel(h).reply().cloned().unwrap_or_else(|| panic!("{:?}", panel_mut(h).answer))
}

fn tick(h: &mut Harness, id: &str) {
    let letters = list(&reply(h), "suggestions")
        .iter()
        .find(|x| text(x, "id") == id)
        .map(|x| text(x, "letters").to_owned())
        .unwrap_or_else(|| panic!("no {id}"));
    let pick = open_panel(h).picks.entry(id.to_owned()).or_default();
    (pick.on, pick.letters) = (true, letters);
    h.frames(2);
}

/// The panel with the four functions of the example set: f1 support, f2 side, f3 stop, f4 bore.
fn example() -> Harness {
    example_in("mm")
}

fn example_in(units: &str) -> Harness {
    let mut h = plate();
    if units != "mm" {
        h.app.run("document.units", json!({"units": units})).unwrap();
    }
    h.app.start(ACCEPT);
    h.frames(2);
    set(&mut h, face(50.0, 30.0, 10.0), "support");
    set(&mut h, face(50.0, 0.0, 5.0), "sliding_guide");
    set(&mut h, face(0.0, 30.0, 5.0), "stop");
    set(&mut h, face(80.0, 19.0, 5.0), "thread");
    h
}

/// Faces and a function make a row, the ticks show what OK makes, and nothing is written before OK,
/// which is one undo step.
#[test]
fn the_panel_shows_what_ok_makes_and_writes_nothing_before() {
    let mut h = example();
    let (doc, steps) = (h.app.session.doc.clone(), h.app.session.undo.len());
    assert_eq!(open_panel(&mut h).rows.len(), 4);
    assert!(!ready(open_panel(&mut h)) || panel_mut(&mut h).has_work());
    for id in ["datum:f1", "datum:f2", "datum:f3", "size:f4", "position:f4"] {
        tick(&mut h, id);
    }
    // The position has no value yet: OK waits, and the panel says what is missing.
    assert!(!ready(open_panel(&mut h)));
    assert_eq!(text(&list(&reply(&mut h), "issues")[0], "code"), "needs_value");
    open_panel(&mut h).picks.get_mut("position:f4").unwrap().value = "0,2".into();
    h.frames(2);
    assert!(ready(open_panel(&mut h)), "{}", reply(&mut h)["issues"]);
    let shown = open_panel(&mut h).answer.as_ref().unwrap().preview.clone();
    assert_eq!((shown.boxes.len(), shown.sizes.len()), (4, 1), "every annotation OK makes is shown");
    // The dimension's text shows where OK puts it, beside the part, like the other labels.
    let place = list(&reply(&mut h), "suggestions").iter().find(|x| text(x, "id") == "size:f4").unwrap()["at"].clone();
    let on_plane = shown.planes["size:f4"].to_local(shown.sizes[0].1);
    assert!((on_plane.x - place[0].as_f64().unwrap()).abs() < 1e-9 && (on_plane.y - place[1].as_f64().unwrap()).abs() < 1e-9, "{on_plane:?} {place}");
    assert!(Arc::ptr_eq(&doc, &h.app.session.doc) && h.app.session.undo.len() == steps, "the preview writes nothing");

    let k = panel_mut(&mut h).clone();
    run(&mut h.app, &k).unwrap();
    let annotations = &h.app.session.doc.annotations;
    let count = |f: fn(&solidcraft_engine::doc::annotations::AnnotationPlane) -> usize| annotations.planes.iter().map(f).sum::<usize>();
    assert_eq!((count(|p| p.datums.len()), count(|p| p.frames.len()), h.app.session.doc.face_roles.len()), (3, 1, 4));
    assert_eq!(h.app.session.undo.len(), steps + 1, "one undo step");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.annotations, doc.annotations);
    assert!(h.app.session.doc.face_roles.is_empty());
}

/// Tolerances, deviations and budgets are typed and shown in the design's unit: 0.01 in a design in
/// inches is 0.01 in, in the view before OK and on the model after it. In mm it is 0.01 mm.
#[test]
fn lengths_are_typed_and_shown_in_the_unit_of_the_design() {
    for (units, scale, size, budget, place) in
        [("mm", 1.0, "±0.002", "0.014 mm", "(80.00, 15.00, 5.00) mm"), ("in", 25.4, "±0.002", "0.014 in", "(3.1496, 0.5906, 0.1969) in")]
    {
        let mut h = example_in(units);
        for id in ["datum:f1", "datum:f2", "datum:f3", "size:f4", "position:f4"] {
            tick(&mut h, id);
        }
        let k = open_panel(&mut h);
        k.picks.get_mut("size:f4").unwrap().value = "0.002".into();
        // A decimal comma is fine, and so is a length with a unit of its own.
        k.picks.get_mut("position:f4").unwrap().value = "0,01".into();
        k.rows[3].budget = format!("{} mm", 0.012 * scale);
        let said = reply(&mut h);
        let near = |a: &Value, b: f64| (a.as_f64().unwrap() - b * scale).abs() < 1e-9;
        let asked = open_panel(&mut h).answer.as_ref().unwrap().asked.clone();
        let of = |id: &str| list(&asked, "accept").iter().find(|a| text(a, "id") == id).unwrap()["value_mm"].clone();
        assert!(near(&of("size:f4"), 0.002) && near(&of("position:f4"), 0.01), "{units}: {asked}");
        assert!(near(&list(&asked, "draft")[3]["set"]["budget_mm"], 0.012), "{units}: {asked}");

        // The panel: the names of the boxes, the budget's warning and the places of the reasons.
        for label in ["Tolerance", "Plus and minus"] {
            assert!(h.widget(&format!("{label} ({units})")).is_some(), "{label} in {units}");
        }
        let warned = list(&said, "issues").iter().find(|i| i["code"] == "over_budget").unwrap_or_else(|| panic!("{said}"));
        assert!(text(warned, "reason").contains(&format!("take {budget} together")), "{warned}");
        let turn = json!({"slides": [], "turns": [{"axis": [0, 0, 1], "point": [80, 15, 5]}], "text": ""});
        assert_eq!(free_text(&h.app, &turn), format!("turns about Z through {place}"));

        // The view before OK, and the model after it.
        let shown = open_panel(&mut h).answer.as_ref().unwrap().preview.clone();
        assert!(shown.sizes[0].3.contains(size), "{units}: {:?}", shown.sizes);
        assert!(ready(open_panel(&mut h)), "{said}");
        let k = panel_mut(&mut h).clone();
        run(&mut h.app, &k).unwrap();
        let doc = h.app.session.doc.clone();
        let frame = doc.annotations.planes.iter().flat_map(|p| &p.frames).next().unwrap();
        assert!((frame.frame(doc.annotations.standard_in_use(0, &doc.units)).zone.value_mm - 0.01 * scale).abs() < 1e-9, "{units}");
        let (plane, size_id) = doc
            .annotations
            .planes
            .iter()
            .find_map(|p| p.sketch.constraints.iter().find(|c| c.tolerance.is_some()).map(|c| (p.id, c.id.clone())))
            .unwrap();
        let made = model_annotations::dimension_in(&h.app, &h.app.session, plane, &size_id).unwrap().3;
        assert_eq!(made, shown.sizes[0].3, "{units}: OK shows what the view showed");
        let bore = doc.face_roles.iter().find(|r| r.budget_mm.is_some()).unwrap();
        assert_eq!(saved_row(&doc, bore).budget, "0.012", "{units}: a saved budget comes back in the design's unit");
    }
}

/// A number typed before the design changed its unit keeps its size, and what isn't a length is
/// refused with its reason.
#[test]
fn a_typed_length_keeps_its_size_when_the_unit_changes() {
    let mut h = example();
    for id in ["datum:f1", "datum:f2", "datum:f3", "size:f4", "position:f4"] {
        tick(&mut h, id);
    }
    open_panel(&mut h).picks.get_mut("position:f4").unwrap().value = "0.254".into();
    h.frames(2);
    h.app.run("document.units", json!({"units": "in"})).unwrap();
    h.frames(2);
    assert_eq!(open_panel(&mut h).picks["position:f4"].value, "0.01");
    for wrong in ["a", "x = 3", "-1", "0", "3 deg"] {
        open_panel(&mut h).picks.get_mut("position:f4").unwrap().value = wrong.into();
        let said = reply(&mut h);
        assert_eq!(text(&list(&said, "issues")[0], "code"), "bad_value", "{wrong}: {said}");
        assert!(!ready(panel_mut(&mut h)), "{wrong}");
    }
}

/// While something stands in the way, the line beside OK names the suggestion and the reason, so
/// nobody has to scroll for it.
#[test]
fn the_line_beside_ok_says_why_it_waits() {
    let mut h = example();
    for id in ["datum:f1", "datum:f2", "size:f4", "position:f4"] {
        tick(&mut h, id);
    }
    let said = |h: &Harness| panel(&h.app).and_then(|k| waiting(&h.app, k));
    open_panel(&mut h).picks.get_mut("position:f4").unwrap().value = "0.2".into();
    h.frames(2);
    let line = said(&h).unwrap();
    assert!(line.starts_with("Position") && line.contains("Thread") && line.contains(": ") && line.contains(" C"), "{line}");
    press_by_keyboard(&mut h, "Accept Datum C Too");
    assert!(ready(panel_mut(&mut h)) && said(&h).is_none(), "nothing stands in the way");
}

/// A frame on a flat face shows the zone it allows, before it is made.
#[test]
fn a_suggested_frame_shows_its_zone() {
    let mut h = example();
    tick(&mut h, "datum:f1");
    tick(&mut h, "perpendicularity:f2");
    open_panel(&mut h).picks.get_mut("perpendicularity:f2").unwrap().value = "0.05".into();
    h.frames(2);
    let shown = open_panel(&mut h).answer.as_ref().unwrap().preview.clone();
    assert_eq!(shown.zones.len(), 1, "{shown:?}");
    assert!(h.app.session.doc.annotations.planes.is_empty());
    h.step(&json!({"widget": "Show tolerance zones"})).unwrap();
    h.frames(2);
    assert!(!open_panel(&mut h).zones);
}

/// Turning the view and moving a label keep every tick, value and place (#36625).
#[test]
fn turning_the_view_and_moving_a_label_keep_what_was_chosen() {
    let mut h = example();
    for id in ["datum:f1", "datum:f2", "size:f4"] {
        tick(&mut h, id);
    }
    open_panel(&mut h).picks.get_mut("size:f4").unwrap().value = "0.05".into();
    h.frames(2);
    let chosen = |h: &mut Harness| -> Vec<(String, bool, String, String)> {
        open_panel(h).picks.iter().map(|(id, p)| (id.clone(), p.on, p.value.clone(), p.letters.clone())).collect()
    };
    let before = chosen(&mut h);
    h.step(&json!({"camera": {"yaw": 0.4, "pitch": 0.9}})).unwrap();
    h.frames(2);
    assert_eq!(chosen(&mut h), before);
    open_panel(&mut h).moving = Some("datum:f1".into());
    h.frames(2);
    let view = h.app.viewport.rect.unwrap();
    h.step(&json!({"click": [view.center().x + 60.0, view.center().y - 40.0]})).unwrap();
    h.frames(2);
    let k = open_panel(&mut h);
    assert!(k.moving.is_none() && k.picks["datum:f1"].at.is_some(), "{:?}", k.picks["datum:f1"]);
    let at = k.picks["datum:f1"].at.unwrap();
    assert_eq!(chosen(&mut h), before);
    let k = panel_mut(&mut h).clone();
    run(&mut h.app, &k).unwrap();
    let placed: Vec<[f64; 2]> = h.app.session.doc.annotations.planes.iter().flat_map(|p| &p.datums).map(|d| d.at).collect();
    assert!(placed.contains(&at), "{placed:?}");
}

/// Presses Tab until the widget labelled `label` has the keyboard, then Enter or Space.
fn press_by_keyboard(h: &mut Harness, label: &str) {
    for _ in 0..400 {
        h.step(&json!({"key": "Tab"})).unwrap();
        let on = h.output.accesskit_update.as_ref().and_then(|t| {
            let focus = t.focus;
            t.nodes.iter().find(|(id, _)| *id == focus).and_then(|(_, n)| n.label().map(str::to_owned))
        });
        if on.as_deref() == Some(label) {
            h.step(&json!({"key": "Space"})).unwrap();
            h.frames(3);
            return;
        }
    }
    panic!("no {label} by Tab");
}

/// Without C the diameter stays, the position says what it misses, and the keyboard reaches the ways
/// out. The datum order is never shortened.
#[test]
fn a_missing_datum_is_put_right_from_the_keyboard() {
    let mut h = example();
    for id in ["datum:f1", "datum:f2", "size:f4", "position:f4"] {
        tick(&mut h, id);
    }
    open_panel(&mut h).picks.get_mut("position:f4").unwrap().value = "0.2".into();
    let said = reply(&mut h);
    let issue = &list(&said, "issues")[0];
    assert_eq!((text(issue, "suggestion"), text(issue, "code")), ("position:f4", "needs_datum"));
    assert!(!ready(open_panel(&mut h)));
    let shown = open_panel(&mut h).answer.as_ref().unwrap().preview.clone();
    assert_eq!((shown.boxes.len(), shown.sizes.len()), (2, 1), "the rest is still shown");
    press_by_keyboard(&mut h, "Accept Datum C Too");
    let k = open_panel(&mut h);
    assert!(k.picks["datum:f3"].on && k.picks["datum:f3"].letters == "C", "{:?}", k.picks);
    assert!(ready(k));
}

/// While the panel is open, C becomes another datum: the panel says so and offers other letters, and
/// OK would have changed nothing.
#[test]
fn a_letter_taken_while_the_panel_is_open_asks_for_a_choice() {
    let mut h = example();
    for id in ["datum:f1", "datum:f2", "datum:f3"] {
        tick(&mut h, id);
    }
    let stale = panel_mut(&mut h).clone();
    let plane = h.app.run("annotation.plane.add", json!({"on": {"view": "front"}})).unwrap()["plane"].as_u64().unwrap();
    h.app.run("annotation.datum.add", json!({"plane": plane, "controls": {"face": [100, 30, 5]}, "at": [120, 0], "letters": "C"})).unwrap();
    let before = h.app.session.doc.clone();
    let why = run(&mut h.app, &stale).unwrap_err();
    assert!(why.contains('C'), "{why}");
    assert_eq!(*h.app.session.doc, *before, "a refused OK changes nothing");
    let said = reply(&mut h);
    let issue = &list(&said, "issues")[0];
    assert_eq!((text(issue, "suggestion"), text(issue, "code")), ("datum:f3", "letter_taken"));
    let letters = list(issue, "remedies").iter().find(|r| r["do"] == "letters").unwrap().clone();
    open_panel(&mut h).remedy(&letters);
    h.frames(2);
    assert!(panel_mut(&mut h).picks["datum:f3"].letters == "D" && ready(panel_mut(&mut h)));
}

/// Cancelling the panel keeps what was done before in Annotate mode, and leaves the mode open.
#[test]
fn cancel_keeps_the_rest_of_the_annotate_session() {
    let mut h = plate();
    h.app.ui.tab = "ANNOTATE".into();
    let plane = h.app.run("annotation.plane.add", json!({"on": {"view": "front"}})).unwrap()["plane"].as_u64().unwrap();
    h.app.run("annotation.begin", json!({"plane": plane})).unwrap();
    h.app.run("annotation.datum.add", json!({"plane": plane, "controls": {"face": [100, 30, 5]}, "at": [120, 0], "letters": "A"})).unwrap();
    let doc = h.app.session.doc.clone();
    h.app.start(ACCEPT);
    h.frames(2);
    set(&mut h, face(50.0, 30.0, 10.0), "support");
    tick(&mut h, "datum:f1");
    h.step(&json!({"widget": "Cancel"})).unwrap();
    h.frames(2);
    assert!(h.app.dialog.is_none() && h.app.session.annotating(), "the mode stays open");
    assert_eq!(*h.app.session.doc, *doc);
}

/// The Datum Feature tool and a face's menu open the panel with the picked faces. A size dimension
/// on the model already isn't offered again.
#[test]
fn the_panel_opens_from_the_datum_tool_with_its_faces() {
    let mut h = plate();
    h.app.start(crate::model_gdt::DATUM);
    h.frames(2);
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![face(50.0, 0.0, 5.0)];
    h.frames(2);
    h.step(&json!({"widget": "PMI from Faces"})).unwrap();
    h.frames(2);
    open_panel(&mut h);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, [face(50.0, 0.0, 5.0)]);
}

/// A saved function is changed or taken away on OK only.
#[test]
fn a_saved_function_changes_only_on_ok() {
    let mut h = plate();
    let set = json!({"faces": [[50, 30, 0]], "function": "support", "fit": {"fit": "H7"}});
    let role = h.app.run("annotation.role.set", json!({"set": set})).unwrap()["role"].as_u64().unwrap();
    h.app.start(ACCEPT);
    h.frames(2);
    assert!(!ready(open_panel(&mut h)), "nothing to do yet");
    let mut row = saved_row(&h.app.session.doc, &h.app.session.doc.face_roles[0]);
    assert_eq!((row.fit.as_str(), FUNCTIONS[row.function]), ("H7", "support"));
    row.function = FUNCTIONS.iter().position(|f| *f == "stop").unwrap();
    row.fit.clear();
    open_panel(&mut h).rows.push(row);
    h.frames(2);
    let k = panel_mut(&mut h).clone();
    assert!(ready(&k));
    run(&mut h.app, &k).unwrap();
    let saved = h.app.session.doc.face_roles[0].clone();
    assert_eq!((saved.id, saved.role.word(), saved.fit), (role, "stop", None));
    let mut k = Panel::new(0, &h.app.session.doc);
    k.clear.insert(role);
    run(&mut h.app, &k).unwrap();
    assert!(h.app.session.doc.face_roles.is_empty());
}

/// Two blocks that touch have faces at the same point: the picked one is taken, with the face of the
/// other block it works with. Use Picked Faces moves the function and keeps its fit and reason.
#[test]
fn touching_parts_are_told_apart_and_a_function_moves_with_its_fit() {
    let mut h = Harness::new();
    for (name, z) in [("Base", 0), ("Lid", 10)] {
        h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 10, "body_name": name, "corner": [0, 0, z]})).unwrap();
    }
    let on = |h: &Harness, body: &str, z: f64| {
        let index = (0..6)
            .find(|i| {
                let pick = EdgePick::Index { body: body.into(), index: *i };
                let found = h.app.session.doc.face_reference(&h.app.session.model, &pick, &[]).unwrap();
                let shape = h.app.session.doc.contact_face(&h.app.session.model, &found).unwrap().surface;
                matches!(shape, solidcraft_engine::doc::drawing::dimension::ContactSurface::Flat { point, normal } if (point.z - z).abs() < 1e-9 && normal.z.abs() > 0.9)
            })
            .unwrap();
        Sel::Face { body: body.into(), index, point: Vec3::new(20.0, 10.0, z) }
    };
    h.app.start(ACCEPT);
    h.frames(2);
    let (top, under) = (on(&h, "Base", 10.0), on(&h, "Lid", 10.0));
    let d = h.app.dialog.as_mut().unwrap();
    (d.inputs[0].items, d.inputs[1].items, d.active) = (vec![top], vec![under], 1);
    h.frames(2);
    h.step(&json!({"widget": "Set Function"})).unwrap();
    let said = reply(&mut h)["roles"][0].clone();
    assert_eq!((&said["faces"][0]["body"], &said["mates_with"]["body"]), (&json!("Base"), &json!("Lid")), "{said}");
    let d = h.app.dialog.as_ref().unwrap();
    assert!(d.active == 0 && d.inputs.iter().all(|i| i.items.is_empty()), "the next function starts with its own faces");

    // Another name for the body in between: the pick still means the same face.
    h.app.run("body.rename", json!({"body": "Base", "name": "Foot"})).unwrap();
    assert_eq!(reply(&mut h)["roles"][0]["faces"][0]["body"], "Foot");

    let k = panel_mut(&mut h);
    (k.rows[0].fit, k.rows[0].why) = ("H7".into(), "drawing 12".into());
    let bottom = on(&h, "Foot", 0.0);
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![bottom];
    h.frames(2);
    h.step(&json!({"widget": "Support · Faces: 1"})).unwrap();
    h.frames(2);
    h.step(&json!({"widget": "Use Picked Faces"})).unwrap();
    let k = panel_mut(&mut h).clone();
    run(&mut h.app, &k).unwrap();
    let saved = h.app.session.doc.face_roles[0].clone();
    assert!(saved.faces[0].at.z.abs() < 1e-9, "{saved:?}");
    assert_eq!(saved.fit.as_ref().map(|f| (f.fit.as_str(), f.why.as_str())), Some(("H7", "drawing 12")));
    assert_eq!(saved.mates_with.as_ref().map(|m| m.face.body.as_str()), Some("Lid"));
}
