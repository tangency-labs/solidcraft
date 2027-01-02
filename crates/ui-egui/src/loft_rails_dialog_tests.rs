//! The Loft and Surface Loft dialogs' guide rails (#201): rails picked in the dialog reach the
//! commands with their sketches and the fit, and editing the loft brings them back and keeps them.
//! Their sections follow the picks, two of them from one sketch included (#8221), and profiles
//! picked one after another in one sketch are one section (#11720). The dialog lists the sections,
//! to move up or reverse without picking again (#34781).
use crate::dialogs::Kind;
use crate::dialogs_surface::Surf;
use crate::scenario::Harness;
use crate::viewport::Hit;
use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_engine::doc::{FeatureKind, PathEntry, RailFit, SketchId, SweepRail};
use solidcraft_engine::kernel::Continuity;

/// Circles `Base` (z = 0) and `Top` (z = 40) and in `R` on XZ a rail `out` from (10, 0, 0) out to
/// x = 15 halfway and back to (10, 0, 40); the circles' and the rail's sketch ids.
fn setup(h: &mut Harness) -> (u64, u64, u64) {
    for (name, z) in [("Base", 0), ("Top", 40)] {
        h.app.run("sketch.create", json!({"name": name, "plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}})).unwrap();
        h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 10})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
    }
    h.app.run("sketch.create", json!({"plane": "XZ", "name": "R"})).unwrap();
    h.app.run("sketch.arc.three_point", json!({"start": [10, 0], "end": [10, -40], "through": [15, -20], "id": "out"})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let id = |h: &Harness, n: &str| h.app.session.doc.find_feature(n).unwrap().id;
    (id(h, "Base"), id(h, "Top"), id(h, "R"))
}

/// Presses OK once the preview has answered: a row its answer adds moves the button.
fn ok(h: &mut Harness) {
    h.frames_after_preview(2);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?} {:?}", h.app.dialog.as_ref().map(|d| &d.error), h.app.session.log);
}

#[test]
fn a_rail_picked_in_the_loft_dialog_is_kept_through_an_edit() {
    let mut h = Harness::new();
    let (base, top, rail_sketch) = setup(&mut h);
    h.step(&json!({"call":"ui.start","params":{"command":"solid.loft"}})).unwrap();
    h.frames(3);
    assert!(h.widget("Rail").is_some() && h.widget("Rail Fit").is_some());
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![Sel::Profile { sketch: base, index: 0 }, Sel::Profile { sketch: top, index: 0 }];
    d.inputs[1].items = vec![Sel::SketchCurve { id: "out".into(), sketch: None }];
    let Kind::Loft { rail_fit, .. } = &mut d.kind else { panic!("{:?}", d.kind) };
    *rail_fit = 1;
    ok(&mut h);
    let name = h.app.session.doc.features.last().unwrap().name.clone();
    let rails = |h: &Harness| match &h.app.session.doc.find_feature(&name).unwrap().kind {
        FeatureKind::Loft { rails, rail_fit, .. } => (rails.clone(), *rail_fit),
        k => panic!("{k:?}"),
    };
    let (stored, fit) = rails(&h);
    assert_eq!(stored, vec![SweepRail { sketch: SketchId(rail_sketch), curves: vec!["out".into()] }]);
    assert_eq!(fit, RailFit::Stretch);
    h.step(&json!({"call":"ui.editFeature","params":{"feature":name}})).unwrap();
    h.frames(8);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[1].items, vec![Sel::SketchCurve { id: "out".into(), sketch: Some(rail_sketch) }]);
    assert!(matches!(d.kind, Kind::Loft { rail_fit: 1, .. }), "{:?}", d.kind);
    ok(&mut h);
    assert_eq!(rails(&h), (stored, fit));
}

#[test]
fn a_rail_picked_in_the_surface_loft_dialog_is_kept_through_an_edit() {
    let mut h = Harness::new();
    let (base, top, rail_sketch) = setup(&mut h);
    h.step(&json!({"call":"ui.start","params":{"command":"surface.loft"}})).unwrap();
    h.frames(3);
    assert!(h.widget("Rail").is_some() && h.widget("Rail Fit").is_some());
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![Sel::Profile { sketch: base, index: 0 }, Sel::Profile { sketch: top, index: 0 }];
    d.inputs[1].items = vec![Sel::SketchCurve { id: "out".into(), sketch: None }];
    ok(&mut h);
    let name = h.app.session.doc.features.last().unwrap().name.clone();
    let rails = |h: &Harness| match &h.app.session.doc.find_feature(&name).unwrap().kind {
        FeatureKind::SurfaceLoft { rails, rail_fit, .. } => (rails.clone(), *rail_fit),
        k => panic!("{k:?}"),
    };
    assert_eq!(rails(&h), (vec![SweepRail { sketch: SketchId(rail_sketch), curves: vec!["out".into()] }], RailFit::Scale));
    h.step(&json!({"call":"ui.editFeature","params":{"feature":name}})).unwrap();
    h.frames(8);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(matches!(d.kind, Kind::Surface(Surf::Loft { rail_fit: 0, .. })), "{:?}", d.kind);
    assert_eq!(d.inputs[1].items, vec![Sel::SketchCurve { id: "out".into(), sketch: Some(rail_sketch) }]);
    ok(&mut h);
    assert_eq!(rails(&h).0.len(), 1);
}

/// The Rail row takes a click on an edge of a body, alone or beside a sketch curve (#15267), and
/// Edit Feature shows the curve the edge became.
#[test]
fn a_rail_takes_a_clicked_edge_beside_a_sketch_curve() {
    let mut h = Harness::new();
    let (base, top, _) = setup(&mut h);
    let plane = json!({"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]});
    h.app.run("sketch.create", json!({"plane": plane, "name": "Outline"})).unwrap();
    h.app.run("sketch.line", json!({"points": [[10, 0], [15, 20], [25, 20], [25, 0], [10, 0]]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.extrude", json!({"sketch": "Outline", "distance": -6, "operation": "new", "body_name": "Plate"})).unwrap();
    h.app.run("sketch.create", json!({"plane": plane, "name": "Upper"})).unwrap();
    h.app.run("sketch.line", json!({"points": [[15, 20], [10, 40]], "ids": ["up"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("view.fit", json!({})).ok();
    let upper = h.app.session.doc.find_feature("Upper").unwrap().id;
    h.app.session.selection.clear();
    h.step(&json!({"call":"ui.start","params":{"command":"solid.loft"}})).unwrap();
    h.frames(3);
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![Sel::Profile { sketch: base, index: 0 }, Sel::Profile { sketch: top, index: 0 }];
    let Kind::Loft { operation, .. } = &mut d.kind else { panic!("{:?}", d.kind) };
    *operation = 0;
    d.active = 1;
    h.frames(2);
    let state = h.app.session.model.state();
    let plate = &state.body("Plate").unwrap().body;
    let (index, point) = (0..plate.edge_count())
        .filter_map(|e| plate.edge_curve(e).and_then(|c| c.point(0.5 * (c.interval()[0] + c.interval()[1]))).map(|q| (e, q)))
        .find(|(_, q)| (q.x - 12.5).abs() + q.y.abs() + (q.z - 10.0).abs() < 1e-6)
        .unwrap();
    let hit = Hit::Edge { body: "Plate".into(), index, mid: point, point };
    let d = h.app.dialog.as_mut().unwrap();
    let pick = d.candidate_on(&h.app.session, &hit, None).unwrap();
    assert!(matches!(&pick, Sel::Edge { .. }), "{pick:?}");
    d.pick(&h.app.session, pick);
    d.pick(&h.app.session, Sel::SketchCurve { id: "up".into(), sketch: Some(upper) });
    assert_eq!(d.inputs[1].items.len(), 2, "{:?}", d.inputs[1].items);
    let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let edge = crate::selection::point_value(point);
    assert_eq!(commands[0].1["rails"], json!([{"curves": [{"edge": edge, "body": "Plate"}, {"sketch": upper, "curve": "up"}]}]));
    ok(&mut h);
    let f = h.app.session.doc.features.last().unwrap();
    let id = f.id;
    let FeatureKind::Loft { rails, .. } = &f.kind else { panic!("{:?}", f.kind) };
    assert_eq!((rails.len(), rails[0].curves.len()), (1, 2), "{rails:?}");
    let back = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    assert!(matches!(back.inputs[1].items.as_slice(), [Sel::SketchCurve { .. }, Sel::SketchCurve { .. }]), "{:?}", back.inputs[1].items);
}

/// Curve ids repeat from one sketch to the next (#3726). Rails `out` in two sketches each reach
/// the loft from their own sketch, not both from the newest one with an `out`; and two sketches'
/// lines `l` both stay in Surface Loft's sections, the second pick not taking the first back out.
#[test]
fn curves_that_share_an_id_are_picked_from_their_own_sketches() {
    let mut h = Harness::new();
    let (base, top, right) = setup(&mut h);
    h.app.run("sketch.create", json!({"plane": "XZ", "name": "L"})).unwrap();
    h.app.run("sketch.arc.three_point", json!({"start": [-10, 0], "end": [-10, -40], "through": [-15, -20], "id": "out"})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let left = h.app.session.doc.find_feature("L").unwrap().id;
    let hit = |sketch: u64, id: &str| Hit::SketchCurve { sketch, id: id.into(), straight: false, point: cad_values::Vec3::ZERO, ink_frame: None };
    h.step(&json!({"call":"ui.start","params":{"command":"solid.loft"}})).unwrap();
    h.frames(3);
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![Sel::Profile { sketch: base, index: 0 }, Sel::Profile { sketch: top, index: 0 }];
    for (input, sketch) in [(1, right), (2, left)] {
        d.active = input;
        let pick = d.candidate_on(&h.app.session, &hit(sketch, "out"), None).unwrap();
        d.pick(&h.app.session, pick);
    }
    let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["rails"], json!([{"sketch": right, "curves": ["out"]}, {"sketch": left, "curves": ["out"]}]));
    h.step(&json!({"key":"Escape"})).unwrap();

    for (name, z) in [("Low", 0), ("High", 40)] {
        h.app.run("sketch.create", json!({"name": name, "plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}})).unwrap();
        h.app.run("sketch.line", json!({"points": [[-10, 0], [10, 0]], "ids": ["l"]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
    }
    let (low, high) = (h.app.session.doc.find_feature("Low").unwrap().id, h.app.session.doc.find_feature("High").unwrap().id);
    h.step(&json!({"call":"ui.start","params":{"command":"surface.loft"}})).unwrap();
    h.frames(3);
    let d = h.app.dialog.as_mut().unwrap();
    for sketch in [low, high] {
        let pick = d.candidate_on(&h.app.session, &hit(sketch, "l"), None).unwrap();
        d.pick(&h.app.session, pick);
    }
    assert_eq!(d.inputs[0].items.len(), 2, "{:?}", d.inputs[0].items);
    let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["sections"], json!([{"sketch": low, "curves": ["l"]}, {"sketch": high, "curves": ["l"]}]));
}

/// A sketch at height `z` named `name`, made by `draw`; its id.
fn sketch_at(h: &mut Harness, name: &str, z: i32, draw: &[(&str, serde_json::Value)]) -> u64 {
    h.app.run("sketch.create", json!({"name": name, "plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}})).unwrap();
    for (command, params) in draw {
        h.app.run(command, params.clone()).unwrap();
    }
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.session.doc.find_feature(name).unwrap().id
}

#[test]
fn browser_sketches_fill_loft_rails_centerlines_and_open_surface_sections() {
    let mut h = Harness::new();
    let (base, top, rail) = setup(&mut h);
    let center = sketch_at(
        &mut h,
        "Center",
        0,
        &[("sketch.options", json!({"sketch_3d":true})), ("sketch.line3d", json!({"points":[[0,0,0],[0,0,20],[0,0,40]]}))],
    );
    let wires = h.app.session.doc.sketch(center).unwrap().wires.iter().map(|w| w.id.clone()).collect::<Vec<_>>();
    for command in ["solid.loft", "surface.loft"] {
        let mut d = crate::dialogs::Dialog::for_command(&h.app, command).unwrap();
        d.active = 0;
        for sketch in [base, top] {
            assert!(d.pick_sketch(&h.app.session, sketch));
        }
        d.active = 1;
        assert!(d.pick_sketch(&h.app.session, rail));
        let commands = crate::dialogs::apply_commands(&h.app, &d).unwrap();
        assert_eq!(commands[0].1["rails"], json!([{"sketch":rail,"curves":["out"]}]));
        if let Kind::Loft { rail_type, .. } = &mut d.kind {
            *rail_type = crate::dialogs_sweep::rail_type_index(true);
            assert!(d.pick_sketch(&h.app.session, center));
            let commands = crate::dialogs::apply_commands(&h.app, &d).unwrap();
            assert_eq!(commands[0].1["centerline"], json!({"sketch":center,"curves":wires}));
        } else {
            d.active = 0;
            d.inputs[0].items.clear();
            for sketch in [rail, center, rail] {
                assert!(d.pick_sketch(&h.app.session, sketch));
            }
            let commands = crate::dialogs::apply_commands(&h.app, &d).unwrap();
            assert_eq!(commands[0].1["sections"], json!([{"sketch":rail,"curves":["out"]},{"sketch":center,"curves":wires}]));
        }
    }
}

/// Two sections can come from one sketch (#8221): Surface Loft from one line of `A`, over `B`'s,
/// back to `A`'s other line makes three sections in pick order, and an edit keeps them.
#[test]
fn surface_loft_sections_from_one_sketch_stay_apart() {
    let mut h = Harness::new();
    let a = sketch_at(
        &mut h,
        "A",
        0,
        &[
            ("sketch.line", json!({"points": [[-10, 0], [10, 0]], "ids": ["front"]})),
            ("sketch.line", json!({"points": [[-10, 40], [10, 40]], "ids": ["back"]})),
        ],
    );
    let b = sketch_at(&mut h, "B", 30, &[("sketch.line", json!({"points": [[-10, 20], [10, 20]], "ids": ["top"]}))]);
    h.step(&json!({"call":"ui.start","params":{"command":"surface.loft"}})).unwrap();
    h.frames(3);
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![
        Sel::SketchCurve { id: "front".into(), sketch: Some(a) },
        Sel::SketchCurve { id: "top".into(), sketch: Some(b) },
        Sel::SketchCurve { id: "back".into(), sketch: Some(a) },
    ];
    let expected = json!([{"sketch": a, "curves": ["front"]}, {"sketch": b, "curves": ["top"]}, {"sketch": a, "curves": ["back"]}]);
    let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["sections"], expected);
    ok(&mut h);
    let name = h.app.session.doc.features.last().unwrap().name.clone();
    h.step(&json!({"call":"ui.editFeature","params":{"feature":name}})).unwrap();
    h.frames(8);
    let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["params"]["sections"], expected);
    ok(&mut h);
}

/// Curves of one sketch that meet end to end are still one Surface Loft section, whatever order
/// they were picked in.
#[test]
fn surface_loft_curves_that_meet_are_one_section() {
    let mut h = Harness::new();
    let a = sketch_at(&mut h, "A", 0, &[("sketch.line", json!({"points": [[-10, 0], [0, 0], [10, 5]], "ids": ["left", "right"]}))]);
    let b = sketch_at(&mut h, "B", 30, &[("sketch.line", json!({"points": [[-10, 0], [10, 0]], "ids": ["top"]}))]);
    h.step(&json!({"call":"ui.start","params":{"command":"surface.loft"}})).unwrap();
    h.frames(3);
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![
        Sel::SketchCurve { id: "right".into(), sketch: Some(a) },
        Sel::SketchCurve { id: "top".into(), sketch: Some(b) },
        Sel::SketchCurve { id: "left".into(), sketch: Some(a) },
    ];
    let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["sections"], json!([{"sketch": a, "curves": ["right", "left"]}, {"sketch": b, "curves": ["top"]}]));
}

/// Loft from one circle of `C`, over `D`'s, back to `C`'s other circle (#8221): each picked
/// profile is a section, in pick order, and an edit keeps them.
#[test]
fn loft_profiles_from_one_sketch_stay_apart() {
    let mut h = Harness::new();
    let circle = |x: i32, y: i32| ("sketch.circle.center", json!({"center": [x, y], "diameter": 12}));
    let c = sketch_at(&mut h, "C", 0, &[circle(0, 0), circle(0, 40)]);
    let d_sketch = sketch_at(&mut h, "D", 30, &[circle(0, 20)]);
    h.step(&json!({"call":"ui.start","params":{"command":"solid.loft"}})).unwrap();
    h.frames(3);
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![Sel::Profile { sketch: c, index: 0 }, Sel::Profile { sketch: d_sketch, index: 0 }, Sel::Profile { sketch: c, index: 1 }];
    let expected = json!([{"sketch": c, "profiles": [0]}, {"sketch": d_sketch, "profiles": [0]}, {"sketch": c, "profiles": [1]}]);
    let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["sections"], expected);
    ok(&mut h);
    assert_eq!(h.app.session.world_state().unwrap().bodies.len(), 1, "{:?}", h.app.session.log);
    let name = h.app.session.doc.features.last().unwrap().name.clone();
    h.step(&json!({"call":"ui.editFeature","params":{"feature":name}})).unwrap();
    h.frames(8);
    let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["params"]["sections"], expected);
    ok(&mut h);
}

/// Both halves of a split outline, picked one after the other, are one section (#11720): a
/// 40 mm square split at x = 0 lofted to a 30 mm one split the same way makes one body, and an
/// edit keeps the two sections. With one half picked above, the two halves below stay one section.
#[test]
fn loft_profiles_picked_together_in_one_sketch_are_one_section() {
    let mut h = Harness::new();
    let split =
        |r: i32| [("sketch.rectangle.two_point", json!({"p0": [-r, -r], "p1": [r, r]})), ("sketch.line", json!({"points": [[0, -r], [0, r]]}))];
    let low = sketch_at(&mut h, "Low", 0, &split(20));
    let high = sketch_at(&mut h, "High", 30, &split(15));
    h.step(&json!({"call":"ui.start","params":{"command":"solid.loft"}})).unwrap();
    h.frames(3);
    let pick = |sketch, index| Sel::Profile { sketch, index };
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![pick(low, 0), pick(low, 1), pick(high, 0)];
    let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["sections"], json!([{"sketch": low, "profiles": [0, 1]}, {"sketch": high, "profiles": [0]}]));
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items.push(pick(high, 1));
    let expected = json!([{"sketch": low, "profiles": [0, 1]}, {"sketch": high, "profiles": [0, 1]}]);
    let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["sections"], expected);
    ok(&mut h);
    let ws = h.app.session.world_state().unwrap();
    assert_eq!(ws.bodies.len(), 1, "{:?}", h.app.session.log);
    // Frustum of a 40 mm square to a 30 mm one, 30 mm tall: h/3 (A + B + sqrt(AB)) = 37000 mm³.
    let volume = solidcraft_engine::doc::kernel::measure(&ws.bodies[0].body).unwrap().volume;
    assert!((volume - 37000.0).abs() < 1.0, "{volume}");
    let name = h.app.session.doc.features.last().unwrap().name.clone();
    h.step(&json!({"call":"ui.editFeature","params":{"feature":name}})).unwrap();
    h.frames(8);
    let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["params"]["sections"], expected);
    ok(&mut h);
}

/// A section that is every profile of its sketch stays "all" through an unchanged edit, now that
/// the edit's picks of it make one section again (#11720): "all" keeps a letter's counter a hole,
/// which the profiles' indices would fill.
#[test]
fn an_unchanged_loft_edit_keeps_a_section_of_all_profiles() {
    let mut h = Harness::new();
    let split = [("sketch.rectangle.two_point", json!({"p0": [-20, -20], "p1": [20, 20]})), ("sketch.line", json!({"points": [[0, -20], [0, 20]]}))];
    let low = sketch_at(&mut h, "Low", 0, &split);
    let high = sketch_at(&mut h, "High", 30, &[("sketch.circle.center", json!({"center": [0, 0], "radius": 10}))]);
    h.app.run("solid.loft", json!({"sections": [{"sketch": low, "profiles": "all"}, {"sketch": high, "profiles": [0]}]})).unwrap();
    let name = h.app.session.doc.features.last().unwrap().name.clone();
    let sections = |h: &Harness| match &h.app.session.doc.find_feature(&name).unwrap().kind {
        FeatureKind::Loft { sections, .. } => sections.iter().map(|s| s.profiles.clone()).collect::<Vec<_>>(),
        k => panic!("{k:?}"),
    };
    let stored = sections(&h);
    assert_eq!(stored[0], solidcraft_engine::doc::ProfileSel::All);
    h.step(&json!({"call":"ui.editFeature","params":{"feature":name}})).unwrap();
    h.frames(8);
    let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["params"]["sections"], json!([{"sketch": low, "profiles": "all"}, {"sketch": high, "profiles": [0]}]));
    ok(&mut h);
    assert_eq!(sections(&h), stored);
}

/// Surface Loft accepts body edge chains as sections (#11838): picking a body edge and a sketch
/// curve produces valid sections parameters, and editing the feature round-trips correctly.
#[test]
fn surface_loft_with_body_edges_and_sketch_sections() {
    let mut h = Harness::new();
    // Create two surface bodies with edges to pick
    h.app.run("sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "LowSketch"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [30, 30]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("surface.extrude", json!({"sketch": "LowSketch", "distance": "10 mm", "body_name": "Low"})).unwrap();

    h.app.run("sketch.create", json!({"plane": {"origin": [0, 0, 40], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "MidSketch"})).unwrap();
    h.app.run("sketch.line", json!({"points": [[15, 15], [25, 25]], "ids": ["m"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let mid = h.app.session.doc.find_feature("MidSketch").unwrap().id;

    h.app.run("sketch.create", json!({"plane": {"origin": [0, 0, 60], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "HighSketch"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [30, 30]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("surface.extrude", json!({"sketch": "HighSketch", "distance": "10 mm", "body_name": "High"})).unwrap();

    // Pick edges from Low and High bodies, and a curve from Mid sketch
    let st = h.app.session.world_state().unwrap();
    let low_body = st.body("Low").unwrap();
    let low_mesh = low_body.mesh();
    let low_edge = low_mesh.edges.iter().find(|e| e.iter().any(|p| (p.z - 10.0).abs() < 1e-6)).unwrap();
    let low_edge_idx = low_mesh.edges.iter().position(|e| std::ptr::eq(e, low_edge)).unwrap();
    let low_edge_point = (low_edge[0] + low_edge[1]) * 0.5;

    let high_body = st.body("High").unwrap();
    let high_mesh = high_body.mesh();
    let high_edge = high_mesh.edges.iter().find(|e| e.iter().any(|p| (p.z - 60.0).abs() < 1e-6)).unwrap();
    let high_edge_idx = high_mesh.edges.iter().position(|e| std::ptr::eq(e, high_edge)).unwrap();
    let high_edge_point = high_edge[high_edge.len() / 2];

    h.step(&json!({"call":"ui.start","params":{"command":"surface.loft"}})).unwrap();
    h.frames(3);
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![
        Sel::Edge { body: "Low".into(), index: low_edge_idx, point: low_edge_point },
        Sel::SketchCurve { id: "m".into(), sketch: Some(mid) },
        Sel::Edge { body: "High".into(), index: high_edge_idx, point: high_edge_point },
    ];

    let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let sections = &commands[0].1["sections"];
    assert_eq!(sections.as_array().unwrap().len(), 3, "should have 3 sections");
    assert!(!sections[0]["body"].is_null(), "first section should be body edge");
    assert!(!sections[1]["sketch"].is_null(), "second section should be sketch curve");
    assert!(!sections[2]["body"].is_null(), "third section should be body edge");

    ok(&mut h);
    let name = h.app.session.doc.features.last().unwrap().name.clone();

    // Edit and verify round-trip
    h.step(&json!({"call":"ui.editFeature","params":{"feature":name}})).unwrap();
    h.frames(8);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[0].items.len(), 3, "should have 3 picks after edit");
    assert!(d.inputs[0].items.iter().any(|x| matches!(x, Sel::Edge { body, .. } if body == "Low")), "should have Low edge");
    assert!(d.inputs[0].items.iter().any(|x| matches!(x, Sel::SketchCurve { id, .. } if id == "m")), "should have mid curve");
    assert!(d.inputs[0].items.iter().any(|x| matches!(x, Sel::Edge { body, .. } if body == "High")), "should have High edge");

    ok(&mut h);
}

#[test]
fn a_loft_to_a_point_keeps_the_point_section_when_reopened_for_editing() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"name": "Base", "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 10})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();

    h.app.run("sketch.create", json!({"name": "Apex", "plane": {"origin": [0, 0, 30], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}})).unwrap();
    h.app.run("sketch.point", json!({"point": [0, 0], "id": "p1"})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();

    let id = |h: &Harness, n: &str| h.app.session.doc.find_feature(n).unwrap().id;
    let base = id(&h, "Base");
    let apex = id(&h, "Apex");

    h.step(&json!({"call": "ui.start", "params": {"command": "solid.loft"}})).unwrap();
    h.frames(3);
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![Sel::Profile { sketch: base, index: 0 }, Sel::SketchPoint { id: format!("{apex}:p1") }];
    ok(&mut h);

    let name = h.app.session.doc.features.last().unwrap().name.clone();
    let sections = |h: &Harness| match &h.app.session.doc.find_feature(&name).unwrap().kind {
        FeatureKind::Loft { sections, .. } => sections.clone(),
        k => panic!("{k:?}"),
    };
    let stored = sections(&h);
    assert_eq!(stored.len(), 2);
    assert_eq!(stored[1].point.as_deref(), Some("p1"));

    h.step(&json!({"call": "ui.editFeature", "params": {"feature": name}})).unwrap();
    h.frames(8);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(
        d.inputs[0].items,
        vec![Sel::Profile { sketch: base, index: 0 }, Sel::SketchPoint { id: format!("{apex}:p1") },],
        "editing a loft with an apex point preserves the sketch point section"
    );
    ok(&mut h);
    assert_eq!(sections(&h), stored);
}

/// A loft to a point never has connector dots or end arrows, so its dialog does not say that they
/// are missing, and OK stays where it is when the preview arrives.
#[test]
fn a_loft_to_a_point_adds_no_note_about_handles_when_its_preview_arrives() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 10})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sketch.create", json!({"name": "Apex", "plane": {"origin": [0, 0, 30], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}})).unwrap();
    h.app.run("sketch.point", json!({"point": [0, 0], "id": "p1"})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let id = |h: &Harness, n: &str| h.app.session.doc.find_feature(n).unwrap().id;
    let (base, apex) = (id(&h, "Base"), id(&h, "Apex"));

    h.step(&json!({"call": "ui.start", "params": {"command": "solid.loft"}})).unwrap();
    h.frames(3);
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Profile { sketch: base, index: 0 }, Sel::SketchPoint { id: format!("{apex}:p1") }];
    let (command, params) = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    let why = h.app.session.loft_handles(&command, &params).expect_err("no handles on a loft to a point");
    h.frames(1);
    let before = h.widget("OK").unwrap();
    h.frames_after_preview(3);
    assert!(matches!(h.app.preview.answer(), Some(Ok(()))), "the loft builds");
    h.step(&json!({"expect": {"not_shown": format!("No connector dots or end arrows: {why}")}})).unwrap();
    assert_eq!(h.widget("OK").unwrap(), before, "OK does not move under the pointer");
}

/// Starts Loft on a circle `Base` (radius 10, z = 0) with what `draw` puts in a sketch `Tip` at
/// z = 30, clicks inside `Base` and at `at`: the ids of the two sketches.
fn click_loft_to(h: &mut Harness, draw: (&str, serde_json::Value), at: [f64; 3]) -> (u64, u64) {
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 10})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "offset": 30, "name": "Tip"})).unwrap();
    h.app.run(draw.0, draw.1).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.call("ui.view", json!({"view": "iso"}));
    h.call("ui.camera", json!({"target": [0, 0, 15], "distance": 150}));
    h.settle();
    h.step(&json!({"start": "solid.loft"})).unwrap();
    h.step(&json!({"click": {"world": [5, -5, 0]}})).unwrap();
    h.step(&json!({"move": {"world": at}})).unwrap();
    h.step(&json!({"click": {"world": at}})).unwrap();
    let id = |n: &str| h.app.session.doc.find_feature(n).unwrap().id;
    (id("Base"), id("Tip"))
}

/// #40483: a sketch point on its sketch's origin, drawn there or projected, is picked by a click
/// as one beside it is. The origin itself, which a finished sketch doesn't draw, took its place
/// and was then refused.
#[test]
fn a_click_picks_a_loft_tip_that_lies_on_its_sketchs_origin() {
    let cases = [
        ("beside it", ("sketch.point", json!({"point": [3, 0]})), 3.0),
        ("drawn on it", ("sketch.point", json!({"point": [0, 0]})), 0.0),
        ("projected onto it", ("sketch.project", json!({"refs": ["origin"]})), 0.0),
    ];
    for (case, draw, x) in cases {
        let mut h = Harness::new();
        let (base, tip) = click_loft_to(&mut h, draw, [x, 0.0, 30.0]);
        let point = h.app.session.model.state().sketch(tip).unwrap().sketch.points[1].id.clone();
        assert_eq!(
            h.app.dialog.as_ref().unwrap().inputs[0].items,
            vec![Sel::Profile { sketch: base, index: 0 }, Sel::SketchPoint { id: format!("{tip}:{point}") }],
            "{case}"
        );
        ok(&mut h);
        // A cone, upright or leaning: a third of its base times its height.
        let cone = std::f64::consts::PI * 100.0 * 30.0 / 3.0;
        let volume = solidcraft_kernel::measure(&h.app.session.model.state().bodies[0].body).unwrap().volume;
        assert!((volume - cone).abs() < 1e-6 * cone, "{case}: {volume}, wanted {cone}");
    }
}

/// A click in the middle of a circle drawn around its sketch's origin takes the circle, not its
/// centre, which a finished sketch doesn't draw (#40483 leaves this as it was).
#[test]
fn a_click_in_the_middle_of_a_circle_on_the_origin_lofts_to_the_circle() {
    let mut h = Harness::new();
    let (base, top) = click_loft_to(&mut h, ("sketch.circle.center", json!({"center": [0, 0], "radius": 5})), [0.0, 0.0, 30.0]);
    let items = &h.app.dialog.as_ref().unwrap().inputs[0].items;
    assert_eq!(items, &vec![Sel::Profile { sketch: base, index: 0 }, Sel::Profile { sketch: top, index: 0 }]);
}

/// #12195: the Loft dialog's Tip row shows once a sketch point is among the profiles. Tangent
/// reaches the command as the point section's `tip`, is saved on that section, and comes back
/// when the loft is edited; Pointed, the default, is left out of the design.
#[test]
fn the_loft_dialogs_tip_row_makes_a_tangent_tip_and_keeps_it_through_an_edit() {
    use solidcraft_engine::doc::LoftTip;
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 10})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sketch.create", json!({"name": "Apex", "plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}})).unwrap();
    h.app.run("sketch.point", json!({"point": [0, 0], "id": "p1"})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let id = |h: &Harness, n: &str| h.app.session.doc.find_feature(n).unwrap().id;
    let (base, apex) = (id(&h, "Base"), id(&h, "Apex"));

    h.step(&json!({"call": "ui.start", "params": {"command": "solid.loft"}})).unwrap();
    h.frames(3);
    assert!(h.widget("Tip").is_none(), "no Tip row before a sketch point is picked");
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![Sel::Profile { sketch: base, index: 0 }, Sel::SketchPoint { id: format!("{apex}:p1") }];
    h.frames(3);
    assert!(h.widget("Tip").is_some(), "the Tip row shows with a sketch point among the profiles");
    let Kind::Loft { tip, .. } = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("not a loft dialog") };
    assert_eq!(*tip, 0, "Pointed is the default");
    *tip = 1;
    ok(&mut h);

    let name = h.app.session.doc.features.last().unwrap().name.clone();
    let tips = |h: &Harness| match &h.app.session.doc.find_feature(&name).unwrap().kind {
        FeatureKind::Loft { sections, .. } => sections.iter().map(|s| s.tip).collect::<Vec<_>>(),
        k => panic!("{k:?}"),
    };
    assert_eq!(tips(&h), [LoftTip::Pointed, LoftTip::Tangent]);

    h.step(&json!({"call": "ui.editFeature", "params": {"feature": name}})).unwrap();
    h.frames(8);
    let d = h.app.dialog.as_mut().unwrap();
    let Kind::Loft { tip, .. } = &mut d.kind else { panic!("{:?}", d.kind) };
    assert_eq!(*tip, 1, "the edit brings Tangent back");
    *tip = 0;
    ok(&mut h);
    assert_eq!(tips(&h), [LoftTip::Pointed, LoftTip::Pointed]);
}

/// #26416: a sketch point picked in the Surface Loft dialog is a section of its own, listed so, that
/// the walls close at, without a base. The Tip row shows with it; what it says is saved on that
/// section, and both come back when the loft is edited.
#[test]
fn the_surface_loft_dialog_takes_a_sketch_point_and_keeps_it_through_an_edit() {
    use solidcraft_engine::doc::LoftTip;
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 10})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sketch.create", json!({"name": "Apex", "plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}})).unwrap();
    h.app.run("sketch.point", json!({"point": [0, 0], "id": "p1"})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let id = |h: &Harness, n: &str| h.app.session.doc.find_feature(n).unwrap().id;
    let (base, apex) = (id(&h, "Base"), id(&h, "Apex"));

    h.step(&json!({"call": "ui.start", "params": {"command": "surface.loft"}})).unwrap();
    h.frames(3);
    assert!(h.widget("Tip").is_none(), "no Tip row before a sketch point is picked");
    let picks = vec![Sel::Profile { sketch: base, index: 0 }, Sel::SketchPoint { id: format!("{apex}:p1") }];
    let d = h.app.dialog.as_mut().unwrap();
    assert!(d.inputs[0].accept & crate::selection::POINTS != 0, "the sections take a sketch point");
    d.inputs[0].items.clone_from(&picks);
    h.frames(3);
    assert!(h.widget("Tip").is_some(), "the Tip row shows with a sketch point among the sections");
    let listed = crate::loft_sections::listed(&h.app.session, &h.app.dialog.as_ref().unwrap().kind, &picks);
    assert_eq!(listed.iter().map(|l| l.what.as_str()).collect::<Vec<_>>(), ["Base, 1 profile", "Apex, point"]);
    ok(&mut h);

    let name = h.app.session.doc.features.last().unwrap().name.clone();
    let saved = |h: &Harness| match &h.app.session.doc.find_feature(&name).unwrap().kind {
        FeatureKind::SurfaceLoft { sections, .. } => sections.iter().map(|s| (s.point.clone(), s.tip)).collect::<Vec<_>>(),
        k => panic!("{k:?}"),
    };
    let walls = |h: &Harness| {
        let body = h.app.session.model.state().bodies[0].body.clone();
        assert!(body.is_surface() && body.face_count() == 1);
        solidcraft_kernel::measure(&body).unwrap().area
    };
    let point = Some("p1".to_string());
    assert_eq!(saved(&h), [(None, LoftTip::Pointed), (point.clone(), LoftTip::Pointed)]);
    // A cone's wall, πr√(r² + h²).
    let cone = std::f64::consts::PI * 10.0 * 200f64.sqrt();
    assert!((walls(&h) - cone).abs() < 1e-6 * cone, "{}, wanted {cone}", walls(&h));

    let edit = |h: &mut Harness, was: usize, now: usize| {
        h.step(&json!({"call": "ui.editFeature", "params": {"feature": name}})).unwrap();
        h.frames(8);
        let d = h.app.dialog.as_mut().unwrap();
        assert_eq!(d.inputs[0].items, picks);
        let Kind::Surface(Surf::Loft { tip, .. }) = &mut d.kind else { panic!("{:?}", d.kind) };
        assert_eq!(*tip, was);
        *tip = now;
        ok(h);
    };
    edit(&mut h, 0, 1);
    assert_eq!(saved(&h), [(None, LoftTip::Pointed), (point.clone(), LoftTip::Tangent)]);
    // Half a sphere, 2πr².
    let dome = 2.0 * std::f64::consts::PI * 100.0;
    assert!((walls(&h) - dome).abs() < 1e-6 * dome, "{}, wanted {dome}", walls(&h));
    edit(&mut h, 1, 0);
    assert_eq!(saved(&h), [(None, LoftTip::Pointed), (point, LoftTip::Pointed)]);
}

/// A sketch point added to an edited Surface Loft that has an end angle leaves the angle out, since
/// a loft to a point takes none and its dialog shows no arrows to clear it with (#26416).
#[test]
fn a_point_added_to_an_edited_surface_loft_drops_its_end_leaves() {
    let mut h = Harness::new();
    let at = |z: f64| json!({"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
    for (name, z, r) in [("Base", 0.0, 10.0), ("Mid", 10.0, 6.0)] {
        h.app.run("sketch.create", json!({"name": name, "plane": at(z)})).unwrap();
        h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": r})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
    }
    h.app.run("sketch.create", json!({"name": "Apex", "plane": at(25.0)})).unwrap();
    h.app.run("sketch.point", json!({"point": [0, 0], "id": "p1"})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let apex = h.app.session.doc.find_feature("Apex").unwrap().id;
    let sections = json!([{"sketch": "Base", "profiles": [0]}, {"sketch": "Mid", "profiles": [0]}]);
    h.app.run("surface.loft", json!({"sections": sections, "leave": [{"angle": 5.0, "strength": 1.0}, null], "name": "Loft"})).unwrap();
    edit(&mut h, "Loft");
    let d = h.app.dialog.as_mut().unwrap();
    assert_ne!(d.extra["leave"], json!([null, null]), "the feature's own came back");
    d.inputs[0].items.push(Sel::SketchPoint { id: format!("{apex}:p1") });
    h.frames(8);
    ok(&mut h);
    let FeatureKind::SurfaceLoft { sections, leave, .. } = &h.app.session.doc.find_feature("Loft").unwrap().kind else { panic!() };
    assert_eq!(sections.iter().map(|s| s.point.as_deref()).collect::<Vec<_>>(), [None, None, Some("p1")]);
    assert_eq!(*leave, [None, None]);
}

/// Keep circle start points, saved ticked, is ticked when the loft is edited; unticked there, the
/// loft is saved without it and the box is empty the next time.
#[test]
fn keep_circle_start_points_can_be_unticked_in_an_edit() {
    let mut h = Harness::new();
    setup(&mut h);
    let sections = json!([{"sketch": "Base"}, {"sketch": "Top"}]);
    h.app.run("solid.loft", json!({"sections": sections, "keep_circle_starts": true})).unwrap();
    let name = h.app.session.doc.features.last().unwrap().name.clone();
    let kept = |h: &Harness| match &h.app.session.doc.find_feature(&name).unwrap().kind {
        FeatureKind::Loft { keep_circle_starts, .. } => *keep_circle_starts,
        k => panic!("{k:?}"),
    };
    let edit = |h: &mut Harness| {
        h.step(&json!({"call": "ui.editFeature", "params": {"feature": name}})).unwrap();
        h.frames(8);
        h.app.dialog.as_ref().unwrap().extra.get("keep_circle_starts").and_then(serde_json::Value::as_bool)
    };
    assert_eq!(edit(&mut h), Some(true));
    ok(&mut h);
    assert!(kept(&h), "an edit that leaves the box alone keeps it");
    edit(&mut h);
    h.step(&json!({"widget": "Keep circle start points"})).unwrap();
    ok(&mut h);
    assert!(!kept(&h));
    assert_ne!(edit(&mut h), Some(true));
}

/// The rail rows of a Loft or Surface Loft dialog, by label, in order.
fn rail_labels(h: &Harness) -> Vec<&'static str> {
    h.app.dialog.as_ref().unwrap().inputs.iter().skip(1).map(|i| i.label).collect()
}

/// Picks the curve `out` into rail row `i` of the open dialog.
fn pick_rail(h: &mut Harness, i: usize) {
    h.app.dialog.as_mut().unwrap().inputs[i].items = vec![Sel::SketchCurve { id: "out".into(), sketch: None }];
    h.frames(3);
}

#[test]
fn a_new_loft_dialog_shows_two_rail_rows() {
    let mut h = Harness::new();
    setup(&mut h);
    h.step(&json!({"call":"ui.start","params":{"command":"solid.loft"}})).unwrap();
    h.frames(3);
    assert_eq!(rail_labels(&h), vec!["Rail", "Second Rail"]);
}

#[test]
fn picking_the_last_rail_row_adds_the_next_and_the_list_stops_at_sixteen() {
    let mut h = Harness::new();
    setup(&mut h);
    h.step(&json!({"call":"ui.start","params":{"command":"solid.loft"}})).unwrap();
    h.frames(3);
    for n in 0..14 {
        let last = h.app.dialog.as_ref().unwrap().inputs.len() - 1;
        pick_rail(&mut h, last);
        assert_eq!(rail_labels(&h).len(), (n + 3).min(16), "after pick {n}: {:?}", rail_labels(&h));
    }
    assert_eq!(rail_labels(&h).len(), 16, "sixteen rail rows is the most");
    assert_eq!(rail_labels(&h).last().copied(), Some("Rail 16"));
}

#[test]
fn clearing_the_last_picked_rail_leaves_one_empty_row_at_the_end() {
    let mut h = Harness::new();
    setup(&mut h);
    h.step(&json!({"call":"ui.start","params":{"command":"solid.loft"}})).unwrap();
    h.frames(3);
    pick_rail(&mut h, 1);
    pick_rail(&mut h, 2);
    assert_eq!(rail_labels(&h), vec!["Rail", "Second Rail", "Rail 3"]);
    pick_rail(&mut h, 3);
    assert_eq!(rail_labels(&h), vec!["Rail", "Second Rail", "Rail 3", "Rail 4"]);
    // Clear Rail 3, the last picked row: the empty Rail 4 goes, and Rail 3 stays as the one empty row.
    h.app.dialog.as_mut().unwrap().inputs[3].items.clear();
    h.frames(3);
    assert_eq!(rail_labels(&h), vec!["Rail", "Second Rail", "Rail 3"], "one empty row at the end, not two");
    assert!(h.app.dialog.as_ref().unwrap().inputs.last().unwrap().items.is_empty());
}

#[test]
fn the_surface_loft_grows_its_rail_rows_the_same_way() {
    let mut h = Harness::new();
    setup(&mut h);
    h.step(&json!({"call":"ui.start","params":{"command":"surface.loft"}})).unwrap();
    h.frames(3);
    assert_eq!(rail_labels(&h), vec!["Rail", "Second Rail"]);
    pick_rail(&mut h, 2);
    assert_eq!(rail_labels(&h), vec!["Rail", "Second Rail", "Rail 3"]);
}

/// A loft of five rails (the fifth on a plane turned 45 degrees about Z, so it meets the circles
/// at their diagonal) edits with five filled rail rows and one empty row, and OK keeps all five.
/// Only the solid loft: the kernel refuses a sheet loft of closed sections along three or more rails.
#[test]
fn a_loft_of_five_rails_edits_with_five_filled_rows_and_one_empty() {
    let mut h = Harness::new();
    for (name, z) in [("Base", 0), ("Top", 40)] {
        let plane = json!({"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
        h.app.run("sketch.create", json!({"name": name, "plane": plane})).unwrap();
        h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 10, "id": "c"})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
    }
    // Each rail's sketch has its y running down world Z.
    let s = std::f64::consts::FRAC_1_SQRT_2;
    for (name, x_dir) in [("RX", [1.0, 0.0, 0.0]), ("RY", [0.0, 1.0, 0.0]), ("RD", [s, s, 0.0])] {
        h.app.run("sketch.create", json!({"name": name, "plane": {"origin": [0, 0, 0], "x_dir": x_dir, "y_dir": [0, 0, -1]}})).unwrap();
        h.app.run("sketch.arc.three_point", json!({"start": [10, 0], "end": [10, -40], "through": [13, -20], "id": "plus"})).unwrap();
        h.app.run("sketch.arc.three_point", json!({"start": [-10, 0], "end": [-10, -40], "through": [-13, -20], "id": "minus"})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
    }
    let id = |h: &Harness, n: &str| h.app.session.doc.find_feature(n).unwrap().id;
    let (rx, ry, rd) = (id(&h, "RX"), id(&h, "RY"), id(&h, "RD"));
    let rails: Vec<SweepRail> = [(rx, "plus"), (ry, "plus"), (rx, "minus"), (ry, "minus"), (rd, "plus")]
        .iter()
        .map(|(sketch, c)| SweepRail { sketch: SketchId(*sketch), curves: vec![(*c).into()] })
        .collect();
    let given: Vec<_> = rails.iter().map(|r| json!({"sketch": r.sketch.0, "curves": r.curves})).collect();
    let sections = json!([{"sketch": id(&h, "Base")}, {"sketch": id(&h, "Top")}]);
    h.app.run("solid.loft", json!({"sections": sections, "rails": given})).unwrap();
    let name = h.app.session.doc.features.last().unwrap().name.clone();
    let stored = |h: &Harness| match &h.app.session.doc.find_feature(&name).unwrap().kind {
        FeatureKind::Loft { rails, .. } => rails.clone(),
        k => panic!("{k:?}"),
    };
    assert_eq!(stored(&h), rails);
    h.step(&json!({"call":"ui.editFeature","params":{"feature":name}})).unwrap();
    h.frames(8);
    assert_eq!(rail_labels(&h), vec!["Rail", "Second Rail", "Rail 3", "Rail 4", "Rail 5", "Rail 6"]);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(d.inputs[5].items.len() == 1 && d.inputs[6].items.is_empty());
    ok(&mut h);
    assert_eq!(stored(&h), rails);
}

/// A rail row's label is looked up by its English text, so a translated locale must show the
/// translated "Rail 3" (German "Leitkurve 3"), not the English one.
#[test]
fn loft_rail_row_labels_are_translated() {
    crate::i18n::install();
    let _de = solidcraft_ui_text::scope("de");
    assert_eq!(solidcraft_ui_text::tr_label("Rail 3"), "Leitkurve 3");
}

/// One rail picked as two pieces from two sketches (#15267): the arc's lower half in `Lo` and its
/// upper half in `Up`, picked one after the other in the first rail row, reach solid.loft as one
/// rail in the first piece's sketch, the other piece with its own sketch; the loft is built, and
/// editing it brings both pieces back into the row and keeps the rail.
#[test]
fn a_rail_picked_from_two_sketches_is_one_rail_kept_through_an_edit() {
    let mut h = Harness::new();
    let (base, top, _) = setup(&mut h);
    let x = -27.5 + (42.5_f64 * 42.5 - 100.0).sqrt();
    for (name, id, start, end, through) in
        [("Lo", "lo", [10.0, 0.0], [15.0, -20.0], [x, -10.0]), ("Up", "up", [15.0, -20.0], [10.0, -40.0], [x, -30.0])]
    {
        h.app.run("sketch.create", json!({"plane": "XZ", "name": name})).unwrap();
        h.app.run("sketch.arc.three_point", json!({"start": start, "end": end, "through": through, "id": id})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
    }
    let id = |h: &Harness, n: &str| h.app.session.doc.find_feature(n).unwrap().id;
    let (lo, up) = (id(&h, "Lo"), id(&h, "Up"));
    let hit = |sketch: u64, id: &str| Hit::SketchCurve { sketch, id: id.into(), straight: false, point: Default::default(), ink_frame: None };
    h.step(&json!({"call":"ui.start","params":{"command":"solid.loft"}})).unwrap();
    h.frames(3);
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![Sel::Profile { sketch: base, index: 0 }, Sel::Profile { sketch: top, index: 0 }];
    d.active = 1;
    for (sketch, curve) in [(lo, "lo"), (up, "up")] {
        let pick = d.candidate_on(&h.app.session, &hit(sketch, curve), None).unwrap();
        d.pick(&h.app.session, pick);
    }
    let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["rails"], json!([{"sketch": lo, "curves": ["lo", {"sketch": up, "curve": "up"}]}]));
    ok(&mut h);
    let name = h.app.session.doc.features.last().unwrap().name.clone();
    let rails = |h: &Harness| match &h.app.session.doc.find_feature(&name).unwrap().kind {
        FeatureKind::Loft { rails, .. } => rails.clone(),
        k => panic!("{k:?}"),
    };
    let stored = rails(&h);
    let pieces = vec![PathEntry::OfPathSketch("lo".into()), PathEntry::OfSketch { sketch: SketchId(up), curve: "up".into() }];
    assert_eq!(stored, vec![SweepRail { sketch: SketchId(lo), curves: pieces }]);
    h.step(&json!({"call":"ui.editFeature","params":{"feature":name}})).unwrap();
    h.frames(8);
    let d = h.app.dialog.as_ref().unwrap();
    let picked = vec![Sel::SketchCurve { id: "lo".into(), sketch: Some(lo) }, Sel::SketchCurve { id: "up".into(), sketch: Some(up) }];
    assert_eq!(d.inputs[1].items, picked);
    ok(&mut h);
    assert_eq!(rails(&h), stored);
}

/// #21216: the Loft dialog's sections take flat faces of bodies, as Extrude's profile does: the
/// 20 mm square top of `Low` (z = 10) to the 10 mm square bottom of `High` (z = 30), a frustum
/// 20/3 · (400 + 100 + 200). Editing the loft brings its sections back and keeps the result.
#[test]
fn flat_body_faces_picked_in_the_loft_dialog_are_its_sections() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [-10, -10, 0], "body_name": "Low"})).unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [-5, -5, 30], "body_name": "High"})).unwrap();
    let face = |h: &Harness, body: &str, up: bool| {
        let st = h.app.session.model.state();
        let b = &st.body(body).unwrap().body;
        let f = b
            .faces((b.size() * 2e-3).max(1e-3))
            .unwrap()
            .into_iter()
            .find(|f| f.plane_normal.is_some_and(|n| (n.z > 0.99) == up && n.z.abs() > 0.99))
            .unwrap();
        Sel::Face { body: body.into(), index: f.index, point: [1.0, 2.0, if up { 10.0 } else { 30.0 }].into() }
    };
    let picks = vec![face(&h, "Low", true), face(&h, "High", false)];
    h.step(&json!({"call":"ui.start","params":{"command":"solid.loft"}})).unwrap();
    h.frames(3);
    let d = h.app.dialog.as_mut().unwrap();
    assert!(picks.iter().all(|p| crate::dialogs::fits(d.inputs[0].accept, p)), "the sections input takes faces");
    assert!(!crate::dialogs::snaps_to_points(d.inputs[0].accept), "a click on a face picks the face, not a hole's place on it");
    d.inputs[0].items = picks;
    let Kind::Loft { operation, .. } = &mut d.kind else { panic!("{:?}", d.kind) };
    *operation = 0;
    ok(&mut h);
    let name = h.app.session.doc.features.last().unwrap().name.clone();
    let frustum = 20.0 / 3.0 * 700.0;
    let loft_volume = |h: &Harness| {
        let st = h.app.session.model.state();
        let b = st.bodies.iter().find(|b| b.name != "Low" && b.name != "High").unwrap();
        solidcraft_kernel::measure(&b.body).unwrap().volume
    };
    assert!((loft_volume(&h) - frustum).abs() < 1e-6 * frustum, "{}", loft_volume(&h));
    let sections = |h: &Harness| match &h.app.session.doc.find_feature(&name).unwrap().kind {
        FeatureKind::Loft { sections, .. } => sections.clone(),
        k => panic!("{k:?}"),
    };
    let stored = sections(&h);
    assert_eq!(stored.len(), 2);
    h.step(&json!({"call":"ui.editFeature","params":{"feature":name}})).unwrap();
    h.frames(8);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.len(), 2);
    ok(&mut h);
    assert_eq!(sections(&h), stored);
    assert!((loft_volume(&h) - frustum).abs() < 1e-6 * frustum);
}

#[test]
fn loft_picks_the_visible_next_section_above_the_first() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length": 16, "width": 12, "height": 2, "corner": [-8, -6, -2], "body_name": "Lower"})).unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 8, "height": 2, "corner": [-5, -4, 5], "body_name": "Upper"})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    h.call("ui.view", json!({"view": "top"}));
    h.call("ui.view", json!({"view": "fit"}));
    h.settle();
    h.step(&json!({"start": "solid.loft"})).unwrap();
    let Kind::Loft { operation, .. } = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("Loft dialog") };
    *operation = 0;

    h.step(&json!({"click": {"world": [-6, 1, 0]}})).unwrap();
    h.step(&json!({"move": {"world": [2, 1, 7]}})).unwrap();
    assert!(matches!(&h.app.viewport.hover, Some(Hit::Face { body, .. }) if body == "Upper"));
    h.step(&json!({"click": {"world": [2, 1, 7]}})).unwrap();
    let sections = &h.app.dialog.as_ref().unwrap().inputs[0].items;
    assert!(matches!(&sections[..], [Sel::Face { body: first, .. }, Sel::Face { body: second, .. }] if first == "Lower" && second == "Upper"));
    h.step(&json!({"move": {"world": [8, 7, 7]}})).unwrap();
    assert!(crate::viewport::build_highlight(&h.app).merged().xray.is_empty());
    ok(&mut h);
    assert!(matches!(&h.app.session.doc.features.last().unwrap().kind, FeatureKind::Loft { sections, .. } if sections.len() == 2));
}

/// Target Bodies follow every section of a Loft, not only the first: a first section on no body
/// leaves them at All, and a section added on a body's face then puts that body in.
#[test]
fn loft_target_bodies_follow_a_section_added_on_a_body() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":40,"width":40,"height":10,"corner":[-20,-20,30],"body_name":"Slab"})).unwrap();
    h.app.run("sketch.create", json!({"name": "Base", "plane": "XY"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 10})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let on_slab = h.app.run("sketch.create", json!({"plane": {"face": [0, 0, 40]}, "name": "OnSlab"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 5})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let base = h.app.session.doc.find_feature("Base").unwrap().id;
    h.step(&json!({"call":"ui.start","params":{"command":"solid.loft"}})).unwrap();
    h.frames(3);
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = vec![Sel::Profile { sketch: base, index: 0 }];
        let Kind::Loft { operation, .. } = &mut d.kind else { panic!("{:?}", d.kind) };
        *operation = 1;
    }
    h.app.dialog.as_mut().unwrap().op_auto.manual = true;
    h.frames(2);
    let shown = |h: &Harness| h.app.dialog.as_ref().and_then(crate::dialogs::targets::bodies);
    assert_eq!(shown(&h), Some(vec![]), "a section on no body: All");
    h.app.dialog.as_mut().unwrap().inputs[0].items.push(Sel::Profile { sketch: on_slab, index: 0 });
    h.frames(2);
    assert_eq!(shown(&h), Some(vec!["Slab".to_string()]), "the body the added section is on");
}

/// The Loft window shows the bodies a Join joins, and joins the body picked there (#17895).
/// With none picked (All), a Join takes every body the material meets. Target Bodies stays after
/// the rail picks, however many there are, and its row sits under Operation, above Rail Type.
#[test]
fn loft_join_joins_the_target_bodies_picked_in_the_dialog() {
    for picked in [vec![], vec!["Left"]] {
        let mut h = Harness::new();
        // Two slabs the lofted cylinder passes through: All joins both of them.
        h.app.run("solid.box", json!({"length":6,"width":6,"height":10,"corner":[8,-3,-5],"body_name":"Left"})).unwrap();
        h.app.run("solid.box", json!({"length":6,"width":6,"height":15,"corner":[-3,8,30],"body_name":"Right"})).unwrap();
        let (base, top, _) = setup(&mut h);
        h.step(&json!({"call":"ui.start","params":{"command":"solid.loft"}})).unwrap();
        h.frames(3);
        {
            let d = h.app.dialog.as_mut().unwrap();
            d.inputs[0].items = vec![Sel::Profile { sketch: base, index: 0 }, Sel::Profile { sketch: top, index: 0 }];
            let Kind::Loft { operation, .. } = &mut d.kind else { panic!("{:?}", d.kind) };
            *operation = 1;
        }
        // The operation is picked by hand, as in the window's list.
        h.app.dialog.as_mut().unwrap().op_auto.manual = true;
        h.frames(2);
        let shown = |h: &Harness| h.app.dialog.as_ref().and_then(crate::dialogs::targets::bodies);
        assert_eq!(shown(&h), Some(vec![]), "sections on no body: All");
        let labels = |h: &Harness| h.app.dialog.as_ref().unwrap().inputs.iter().map(|i| i.label).collect::<Vec<_>>();
        assert_eq!(labels(&h).last(), Some(&"Target Bodies"), "{:?}", labels(&h));
        let y = |text: &str| h.widget(text).map(|at| at[1]).unwrap_or_else(|| panic!("no {text} row"));
        assert!(y("Operation") < y("Target bodies") && y("Target bodies") < y("Rail Type"), "Target Bodies under Operation");
        if !picked.is_empty() {
            crate::dialogs::targets::pick(h.app.dialog.as_mut().unwrap(), &h.app.session, &picked);
            h.frames(2);
            assert_eq!(shown(&h), Some(picked.iter().map(|n| n.to_string()).collect()));
            assert_eq!(labels(&h).last(), Some(&"Target Bodies"), "{:?}", labels(&h));
        }
        ok(&mut h);
        let FeatureKind::Loft { targets, rails, .. } = &h.app.session.doc.features.last().unwrap().kind else { panic!("loft") };
        assert!(rails.is_empty(), "Target Bodies is no rail: {rails:?}");
        let targets: Vec<String> = targets.iter().map(|t| t.0.clone()).collect();
        let bodies = crate::open_meshing::session_world(&h.app.session).bodies.len();
        if picked.is_empty() {
            assert!(targets.is_empty(), "All stores no targets");
            assert_eq!(bodies, 1, "the lofted cylinder joins both slabs");
        } else {
            assert_eq!(targets, picked, "the picked bodies");
            assert_eq!(bodies, 2, "the slab that was not picked stays apart");
        }
    }
}

/// Sections made without picking profiles, from squares with round holes, keep that default as a
/// rule (`drawn_material_filled`) that follows their sketches (#33362). An unchanged edit keeps both; a
/// pick in one section's sketch, even of the region it has, saves that section as picked and
/// leaves the other one the rule.
#[test]
fn an_edit_keeps_the_default_profile_rule_section_by_section() {
    use solidcraft_engine::doc::ProfileSel;
    let mut h = Harness::new();
    let holed = [
        ("sketch.line", json!({"points": [[-20, -20], [20, -20], [20, 20], [-20, 20]], "closed": true})),
        ("sketch.circle.center", json!({"center": [0, 0], "radius": 5})),
    ];
    let low = sketch_at(&mut h, "Low", 0, &holed);
    let high = sketch_at(&mut h, "High", 30, &holed);
    let top = sketch_at(&mut h, "Top", 60, &holed);
    h.app.run("solid.loft", json!({"sections": [{"sketch": low}, {"sketch": high}]})).unwrap();
    let name = h.app.session.doc.features.last().unwrap().name.clone();
    let sections = |h: &Harness| match &h.app.session.doc.find_feature(&name).unwrap().kind {
        FeatureKind::Loft { sections, .. } => sections.iter().map(|s| s.profiles.clone()).collect::<Vec<_>>(),
        k => panic!("{k:?}"),
    };
    assert_eq!(sections(&h), vec![ProfileSel::DrawnMaterialFilled, ProfileSel::DrawnMaterialFilled]);
    h.step(&json!({"call":"ui.editFeature","params":{"feature":name}})).unwrap();
    h.frames(8);
    let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let rule = json!({"type": "drawn_material_filled"});
    assert_eq!(commands[0].1["params"]["sections"], json!([{"sketch": low, "profiles": rule}, {"sketch": high, "profiles": rule}]));
    let plate = |h: &Harness, sketch: u64| {
        h.app.session.model.state().sketch(sketch).unwrap().profiles.iter().position(|p| !p.region.holes.is_empty()).unwrap()
    };
    // A third section added from Top: the other two keep the rule.
    let top_plate = plate(&h, top);
    let d = h.app.dialog.as_mut().unwrap();
    d.active = 0;
    d.take_box(&h.app.session, vec![Sel::Profile { sketch: top, index: top_plate }], true);
    let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let sent = &commands[0].1["params"]["sections"];
    assert_eq!((&sent[0]["profiles"], &sent[1]["profiles"]), (&rule, &rule), "{sent}");
    assert!(sent[2]["profiles"].is_array(), "{sent}");
    // Box the High plate it already has: a pick of that section alone.
    let high_plate = plate(&h, high);
    let d = h.app.dialog.as_mut().unwrap();
    d.take_box(&h.app.session, vec![Sel::Profile { sketch: high, index: high_plate }], true);
    let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let sent = &commands[0].1["params"]["sections"];
    assert_eq!(sent[0]["profiles"], rule, "{sent}");
    assert!(sent[1]["profiles"].is_array(), "{sent}");
}

/// A Surface Loft saved before #32055 that sampled its 3D sketch sections (`sampled_sections`)
/// keeps that through an edit in the dialog, so accepting it unchanged (a rename) leaves its
/// surface as it was; a loft that does not say it stays exact.
#[test]
fn a_surface_loft_that_samples_its_3d_sections_keeps_that_through_an_edit() {
    let mut h = Harness::new();
    let mut ids = Vec::new();
    for (name, z) in [("Lo", 0), ("Hi", 30)] {
        h.app.run("sketch.create3d", json!({"name": name})).unwrap();
        let made = h.app.run("sketch.line3d", json!({"points": [[0, 0, z], [10, 0, z], [10, 10, z]]})).unwrap();
        ids.push(made["curves"].clone());
        h.app.run("sketch.finish", json!({})).unwrap();
    }
    let sections = json!([{"sketch": "Lo", "curves": ids[0]}, {"sketch": "Hi", "curves": ids[1]}]);
    for (body, sampled) in [("Old", true), ("New", false)] {
        h.app.run("surface.loft", json!({"sections": sections, "sampled_sections": sampled, "body_name": body})).unwrap();
        let name = h.app.session.doc.features.last().unwrap().name.clone();
        let says = |h: &Harness| match &h.app.session.doc.find_feature(&name).unwrap().kind {
            FeatureKind::SurfaceLoft { sampled_sections, .. } => *sampled_sections,
            k => panic!("{k:?}"),
        };
        assert_eq!(says(&h), sampled);
        h.step(&json!({"call":"ui.editFeature","params":{"feature":name}})).unwrap();
        h.frames(8);
        ok(&mut h);
        assert_eq!(says(&h), sampled, "{body}");
    }
}

/// Keep part between sections (#36116): the toggle shows the two section steppers, the command
/// gets the 0-based pair, and an edit brings the pair back into the dialog and keeps it.
#[test]
fn a_surface_loft_kept_between_two_sections_keeps_them_through_an_edit() {
    let mut h = Harness::new();
    let mut circles = Vec::new();
    for (name, z, r) in [("Base", 0, 10), ("Mid", 20, 14), ("Top", 40, 10)] {
        h.app.run("sketch.create", json!({"name": name, "plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}})).unwrap();
        h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": r})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        circles.push(h.app.session.doc.find_feature(name).unwrap().id);
    }
    h.step(&json!({"call":"ui.start","params":{"command":"surface.loft"}})).unwrap();
    h.frames(3);
    assert!(h.widget("From section").is_none());
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = circles.iter().map(|&sketch| Sel::Profile { sketch, index: 0 }).collect();
    h.step(&json!({"widget":"Keep part between sections"})).unwrap();
    h.frames(3);
    assert!(h.widget("From section").is_some() && h.widget("To section").is_some());
    let d = h.app.dialog.as_mut().unwrap();
    let Kind::Surface(Surf::Loft { keep_between, .. }) = &mut d.kind else { panic!("{:?}", d.kind) };
    assert_eq!(*keep_between, Some([0, 1]), "the toggle starts on the first two sections");
    *keep_between = Some([1, 2]);
    ok(&mut h);
    let name = h.app.session.doc.features.last().unwrap().name.clone();
    let kept = |h: &Harness| match &h.app.session.doc.find_feature(&name).unwrap().kind {
        FeatureKind::SurfaceLoft { keep_between, .. } => *keep_between,
        k => panic!("{k:?}"),
    };
    assert_eq!(kept(&h), Some([1, 2]));
    h.step(&json!({"call":"ui.editFeature","params":{"feature":name}})).unwrap();
    h.frames(8);
    assert!(h.widget("From section").is_some());
    let d = h.app.dialog.as_ref().unwrap();
    assert!(matches!(d.kind, Kind::Surface(Surf::Loft { keep_between: Some([1, 2]), .. })), "{:?}", d.kind);
    ok(&mut h);
    assert_eq!(kept(&h), Some([1, 2]));
    // A loft along a centerline is not cut at its sections: no rows while the rail type says one.
    h.step(&json!({"call":"ui.editFeature","params":{"feature":name}})).unwrap();
    h.frames(8);
    for (centerline, shown) in [(1, false), (0, true)] {
        let Kind::Surface(Surf::Loft { rail_type, .. }) = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("a surface loft") };
        *rail_type = centerline;
        h.frames(3);
        assert_eq!(h.widget("Keep part between sections").is_some(), shown);
        assert_eq!(h.widget("From section").is_some(), shown);
    }
    ok(&mut h);
    assert_eq!(kept(&h), Some([1, 2]));
    // Turning it off in an edit gives the whole loft back.
    h.step(&json!({"call":"ui.editFeature","params":{"feature":name}})).unwrap();
    h.frames(8);
    h.step(&json!({"widget":"Keep part between sections"})).unwrap();
    h.frames(3);
    ok(&mut h);
    assert_eq!(kept(&h), None);
}

/// A loft with a section on a flat 3D sketch loop (#32026) opens no Loft dialog, which would
/// drop the section: the status line says so and names what edits it, and the design is as it
/// was.
#[test]
fn editing_a_loft_through_a_3d_sketch_loop_says_what_edits_it() {
    let mut h = Harness::new();
    for (name, z) in [("Lo", 0), ("Hi", 30)] {
        h.app.run("sketch.create3d", json!({"name": name})).unwrap();
        h.app.run("sketch.line3d", json!({"points": [[-10, -10, z], [10, -10, z], [10, 10, z], [-10, 10, z], [-10, -10, z]]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
    }
    h.app
        .run("solid.loft", json!({"sections": [{"sketch": "Lo", "profiles_3d": [0]}, {"sketch": "Hi", "profiles_3d": [0]}], "operation": "new"}))
        .unwrap();
    let name = h.app.session.doc.features.last().unwrap().name.clone();
    let before = h.app.session.doc.to_json();
    h.step(&json!({"call":"ui.editFeature","params":{"feature":name}})).unwrap();
    h.frames(4);
    assert!(h.app.dialog.is_none());
    let (text, _, error) = h.app.status.as_ref().expect("a status explains the missing editor");
    assert!(text.contains("3D sketch loop") && text.contains("timeline.redefine"), "{text}");
    assert!(!error, "an informational notice");
    assert_eq!(h.app.session.doc.to_json(), before);
}

/// Click a widget the dialog publishes by its handle, then let the dialog draw again.
fn click(h: &mut Harness, handle: &str) {
    h.frames(2);
    h.step(&json!({"click": {"handle": handle}})).unwrap_or_else(|e| panic!("{handle}: {e}"));
    h.frames(2);
}

/// The Loft dialog lists the sections its picks make (#34781). Picked ring, ring, disk, disk
/// (a 60 mm square around an r 15 circle in `A`, the same 2 mm along X in `B` 50 mm up), the
/// picks make four sections, there and back twice, which the loft refuses. Moving the third (A's
/// disk) up puts it beside A's ring, which makes one section of them, and B's two follow as one:
/// one body, the square sheared 2 mm over 50 mm, 60 × 60 × 50 = 180000 mm³ (Cavalieri: every
/// level is the whole square).
#[test]
fn moving_a_loft_section_up_joins_the_profiles_of_its_sketch_without_picking_again() {
    let mut h = Harness::new();
    let shapes = |x: i32| {
        [
            ("sketch.rectangle.two_point", json!({"p0": [x - 30, -30], "p1": [x + 30, 30]})),
            ("sketch.circle.center", json!({"center": [x, 0], "radius": 15})),
        ]
    };
    let a = sketch_at(&mut h, "A", 0, &shapes(0));
    let b = sketch_at(&mut h, "B", 50, &shapes(2));
    h.step(&json!({"call":"ui.start","params":{"command":"solid.loft"}})).unwrap();
    h.frames(3);
    let pick = |sketch, index| Sel::Profile { sketch, index };
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![pick(a, 0), pick(b, 0), pick(a, 1), pick(b, 1)];
    h.frames(2);
    assert!(h.widget("Sections").is_some(), "the sections are listed");
    let listed = |h: &Harness| {
        let d = h.app.dialog.as_ref().unwrap();
        crate::loft_sections::listed(&h.app.session, &d.kind, &d.inputs[0].items).into_iter().map(|l| l.what).collect::<Vec<_>>()
    };
    assert_eq!(listed(&h), ["A, 1 profile", "B, 1 profile", "A, 1 profile", "B, 1 profile"]);
    click(&mut h, "dialog:loft:section:3:up");
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, vec![pick(a, 0), pick(a, 1), pick(b, 0), pick(b, 1)]);
    assert_eq!(listed(&h), ["A, 2 profiles", "B, 2 profiles"]);
    let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["sections"], json!([{"sketch": a, "profiles": [0, 1]}, {"sketch": b, "profiles": [0, 1]}]));
    ok(&mut h);
    let ws = h.app.session.world_state().unwrap();
    assert_eq!(ws.bodies.len(), 1, "{:?}", h.app.session.log);
    let volume = solidcraft_engine::doc::kernel::measure(&ws.bodies[0].body).unwrap().volume;
    assert!((volume - 180_000.0).abs() < 1.0, "{volume}");
}

/// Reverse Order and Move Up reorder a loft's sections (#34781): the connectors set on the canvas
/// keep their points on the same sections, and an end's leave stays with its section while that
/// section is an end, and is dropped when it no longer is.
#[test]
fn reversing_and_moving_loft_sections_carries_their_connectors_and_leaves() {
    let mut h = Harness::new();
    let circle = |r: i32| [("sketch.circle.center", json!({"center": [0, 0], "radius": r}))];
    let low = sketch_at(&mut h, "Low", 0, &circle(10));
    let mid = sketch_at(&mut h, "Mid", 20, &circle(15));
    let high = sketch_at(&mut h, "High", 40, &circle(5));
    h.step(&json!({"call":"ui.start","params":{"command":"solid.loft"}})).unwrap();
    h.frames(3);
    let pick = |sketch| Sel::Profile { sketch, index: 0 };
    let point = |at: f64| json!({"curve": 0, "at": at});
    let leave = |angle: f64| json!({"angle": angle, "strength": 1.5});
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![pick(low), pick(mid), pick(high)];
    d.extra.insert("connectors".into(), json!([[point(0.1), point(0.2), point(0.3)]]));
    d.extra.insert("leave".into(), json!([leave(10.0), leave(20.0)]));
    fn ends(d: &mut crate::dialogs::Dialog) -> &mut [Continuity; 2] {
        match &mut d.kind {
            Kind::Loft { continuity, .. } => continuity,
            _ => panic!("a Loft"),
        }
    }
    *ends(d) = [Continuity::G1, Continuity::G2];
    click(&mut h, "dialog:loft:sections:reverse");
    assert_eq!(*ends(h.app.dialog.as_mut().unwrap()), [Continuity::G2, Continuity::G1]);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[0].items, vec![pick(high), pick(mid), pick(low)]);
    assert_eq!(d.extra["connectors"], json!([[point(0.3), point(0.2), point(0.1)]]));
    assert_eq!(d.extra["leave"], json!([leave(20.0), leave(10.0)]));
    let commands = crate::dialogs::apply_commands(&h.app, d).unwrap();
    assert_eq!(
        commands[0].1["sections"],
        json!([{"sketch": high, "profiles": [0]}, {"sketch": mid, "profiles": [0]}, {"sketch": low, "profiles": [0]}])
    );
    click(&mut h, "dialog:loft:section:3:up");
    assert_eq!(*ends(h.app.dialog.as_mut().unwrap()), [Continuity::G2, Continuity::G0], "Mid was no end");
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[0].items, vec![pick(high), pick(low), pick(mid)]);
    assert_eq!(d.extra["connectors"], json!([[point(0.3), point(0.1), point(0.2)]]));
    assert_eq!(d.extra["leave"], json!([leave(20.0), null]), "Mid is no end of the loft before the move");
}

/// A Surface Loft section of curves that meet moves as one (#34781): moving it up takes every
/// curve of it, in the order picked, and the list names it by its sketch and curves.
#[test]
fn moving_a_surface_loft_section_up_takes_all_its_curves() {
    let mut h = Harness::new();
    let a = sketch_at(&mut h, "A", 0, &[("sketch.line", json!({"points": [[-10, 0], [0, 0], [10, 5]], "ids": ["left", "right"]}))]);
    let b = sketch_at(&mut h, "B", 30, &[("sketch.line", json!({"points": [[-10, 0], [10, 0]], "ids": ["top"]}))]);
    h.step(&json!({"call":"ui.start","params":{"command":"surface.loft"}})).unwrap();
    h.frames(3);
    let curve = |id: &str, sketch| Sel::SketchCurve { id: id.into(), sketch: Some(sketch) };
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![curve("right", a), curve("top", b), curve("left", a)];
    h.frames(2);
    let d = h.app.dialog.as_ref().unwrap();
    let what: Vec<_> = crate::loft_sections::listed(&h.app.session, &d.kind, &d.inputs[0].items).into_iter().map(|l| l.what).collect();
    assert_eq!(what, ["A, 2 curves", "B, 1 curve"]);
    click(&mut h, "dialog:loft:section:2:up");
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[0].items, vec![curve("top", b), curve("right", a), curve("left", a)]);
    let commands = crate::dialogs::apply_commands(&h.app, d).unwrap();
    assert_eq!(commands[0].1["sections"], json!([{"sketch": b, "curves": ["top"]}, {"sketch": a, "curves": ["right", "left"]}]));
}

/// The sections list shows only once the picks make two sections, and the first has no Move Up.
#[test]
fn the_loft_sections_list_waits_for_two_sections() {
    let mut h = Harness::new();
    let circle = |r: i32| [("sketch.circle.center", json!({"center": [0, 0], "radius": r}))];
    let low = sketch_at(&mut h, "Low", 0, &circle(10));
    let high = sketch_at(&mut h, "High", 40, &circle(5));
    h.step(&json!({"call":"ui.start","params":{"command":"solid.loft"}})).unwrap();
    h.frames(3);
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Profile { sketch: low, index: 0 }];
    h.frames(2);
    assert!(h.widget("Sections").is_none(), "one section: no list");
    h.app.dialog.as_mut().unwrap().inputs[0].items.push(Sel::Profile { sketch: high, index: 0 });
    h.frames(2);
    assert!(h.widget("Sections").is_some());
    let before = h.app.dialog.as_ref().unwrap().inputs[0].items.clone();
    let _ = h.step(&json!({"click": {"handle": "dialog:loft:section:1:up"}}));
    h.frames(2);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, before, "the first section has nowhere to go");
}

/// Circles `A`, `C` and `D` (z = 0, 36 and 54) and a 16 mm square `B` (z = 18) that a line cuts into
/// two profiles: the sketch ids of A, B, C and D.
fn whole_sketch_sections(h: &mut Harness) -> [u64; 4] {
    ["A", "B", "C", "D"].map(|name| {
        let z = match name {
            "A" => 0,
            "B" => 18,
            "C" => 36,
            _ => 54,
        };
        h.app.run("sketch.create", json!({"name": name, "plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}})).unwrap();
        if name == "B" {
            h.app.run("sketch.rectangle.two_point", json!({"p0": [-8, -8], "p1": [8, 8]})).unwrap();
            h.app.run("sketch.line", json!({"points": [[0, -8], [0, 8]]})).unwrap();
        } else {
            h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 12, "id": "ring"})).unwrap();
        }
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.session.doc.find_feature(name).unwrap().id
    })
}

/// Every feature's definition and every body's area and volume.
fn shape(h: &mut Harness) -> (Vec<FeatureKind>, serde_json::Value) {
    let kinds = h.app.session.doc.features.iter().map(|f| f.kind.clone()).collect();
    let bodies = h.app.run("inspect.measure", json!({})).unwrap()["total"].clone();
    (kinds, bodies)
}

fn edit(h: &mut Harness, feature: &str) {
    h.step(&json!({"call":"ui.editFeature","params":{"feature":feature}})).unwrap();
    h.frames(8);
}

fn sent_sections(h: &Harness) -> serde_json::Value {
    let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    commands[0].1["params"]["sections"].clone()
}

/// A command's section may be a whole sketch, without `profiles` (#36436). Edit Feature lists its
/// profiles, and OK without a change keeps the loft as it was: a sketch in two profiles stays one
/// section, however the section names them.
#[test]
fn editing_a_loft_of_whole_sketches_lists_them_and_keeps_its_shape() {
    for command in ["surface.loft", "solid.loft"] {
        for profiles in [None, Some(json!("all")), Some(json!([0, 1]))] {
            let mut h = Harness::new();
            let [a, b, c, _] = whole_sketch_sections(&mut h);
            let mut split = json!({"sketch": b});
            if let Some(profiles) = &profiles {
                split["profiles"] = profiles.clone();
            }
            h.app.run(command, json!({"sections": [{"sketch": a}, split, {"sketch": c}], "name": "Loft"})).unwrap();
            let before = shape(&mut h);
            edit(&mut h, "Loft");
            let pick = |sketch, index| Sel::Profile { sketch, index };
            assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, [pick(a, 0), pick(b, 0), pick(b, 1), pick(c, 0)], "{command} {profiles:?}");
            ok(&mut h);
            assert_eq!(shape(&mut h), before, "{command} {profiles:?}");
        }
    }
}

/// Changing the picks changes only the sections they belong to: the others stay whole sketches.
#[test]
fn a_surface_loft_keeps_its_whole_sketches_while_other_sections_change() {
    let mut h = Harness::new();
    let [a, b, c, d] = whole_sketch_sections(&mut h);
    h.app.run("surface.loft", json!({"sections": [{"sketch": a}, {"sketch": b}, {"sketch": c}], "name": "Loft"})).unwrap();
    edit(&mut h, "Loft");
    let whole = h.app.dialog.as_ref().unwrap().inputs[0].items.clone();
    let items = |h: &mut Harness, items: Vec<Sel>| h.app.dialog.as_mut().unwrap().inputs[0].items = items;
    let more = Sel::Profile { sketch: d, index: 0 };
    items(&mut h, [&whole[..3], std::slice::from_ref(&more)].concat());
    assert_eq!(sent_sections(&h), json!([{"sketch": a}, {"sketch": b}, {"sketch": d, "profiles": [0]}]));
    // Half of the split square is that half.
    items(&mut h, vec![whole[0].clone(), whole[2].clone(), whole[3].clone()]);
    assert_eq!(sent_sections(&h), json!([{"sketch": a}, {"sketch": b, "profiles": [1]}, {"sketch": c}]));
    // A second visit to a sketch is a section of its own, picked as a profile (#8221).
    items(&mut h, [&whole[..], &whole[..1]].concat());
    assert_eq!(sent_sections(&h), json!([{"sketch": a}, {"sketch": b}, {"sketch": c}, {"sketch": a, "profiles": [0]}]));
}

/// Reverse Order on an edited loft (#34781) turns whole sections around: a sketch a line cuts in two is one row
/// and stays one section, stored as it was, and so does "all".
#[test]
fn reversing_an_edited_loft_keeps_its_whole_sketches() {
    for (command, profiles) in [("surface.loft", None), ("surface.loft", Some("all")), ("solid.loft", None), ("solid.loft", Some("all"))] {
        let mut h = Harness::new();
        let [a, b, c, _] = whole_sketch_sections(&mut h);
        let whole = |sketch| match profiles {
            Some(profiles) => json!({"sketch": sketch, "profiles": profiles}),
            None => json!({"sketch": sketch}),
        };
        h.app.run(command, json!({"sections": [whole(a), whole(b), whole(c)], "name": "Loft"})).unwrap();
        let sections = |h: &Harness| match &h.app.session.doc.find_feature("Loft").unwrap().kind {
            FeatureKind::Loft { sections, .. } => json!(sections),
            FeatureKind::SurfaceLoft { sections, .. } => json!(sections),
            other => panic!("{other:?}"),
        };
        let stored = sections(&h);
        edit(&mut h, "Loft");
        let d = h.app.dialog.as_ref().unwrap();
        let what: Vec<_> = crate::loft_sections::listed(&h.app.session, &d.kind, &d.inputs[0].items).into_iter().map(|l| l.what).collect();
        assert_eq!(what, ["A, 1 profile", "B, 2 profiles", "C, 1 profile"], "{command} {profiles:?}");
        click(&mut h, "dialog:loft:sections:reverse");
        let pick = |sketch, index| Sel::Profile { sketch, index };
        assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, [pick(c, 0), pick(b, 0), pick(b, 1), pick(a, 0)], "{command} {profiles:?}");
        ok(&mut h);
        let mut turned = stored.as_array().unwrap().clone();
        turned.reverse();
        assert_eq!(sections(&h), json!(turned), "{command} {profiles:?}");
    }
}

/// Reverse Order keeps a loft's shape when its ends differ (#34781), and a second one gives the loft back as it was: the
/// continuity set for an end, and the crown an edited Surface Loft keeps without showing it, go with their section. Circles of radius 10 at z = 0, tangent, and of
/// radius 5 at z = 40.
#[test]
fn reversing_a_loft_with_two_different_ends_keeps_its_shape() {
    for (command, crown) in [("solid.loft", None), ("surface.loft", None), ("surface.loft", Some([0.3, 0.0]))] {
        let mut h = Harness::new();
        let circle = |r: i32| [("sketch.circle.center", json!({"center": [0, 0], "radius": r}))];
        let low = sketch_at(&mut h, "Low", 0, &circle(10));
        let high = sketch_at(&mut h, "High", 40, &circle(5));
        let mut loft =
            json!({"sections": [{"sketch": low}, {"sketch": high}], "continuity": ["G1", if crown.is_some() { "G1" } else { "G0" }], "name": "Loft"});
        if let Some(crown) = crown {
            loft["crown"] = json!(crown);
        }
        h.app.run(command, loft).unwrap();
        // The area, and the volume of a solid.
        let size = |h: &mut Harness| {
            let m = h.app.run("inspect.measure", json!({})).unwrap();
            [m["total"]["area_mm2"].as_f64().unwrap(), m["total"]["volume_mm3"].as_f64().unwrap_or_default()]
        };
        let ends = |h: &Harness| match &h.app.session.doc.find_feature("Loft").unwrap().kind {
            FeatureKind::Loft { continuity, .. } => (*continuity, [0.0, 0.0]),
            FeatureKind::SurfaceLoft { continuity, crown, .. } => (*continuity, *crown),
            other => panic!("{other:?}"),
        };
        let kind = |h: &Harness| h.app.session.doc.find_feature("Loft").unwrap().kind.clone();
        let (start, before) = (kind(&h), size(&mut h));
        let (continuity, crowns) = ends(&h);
        for turned in [true, false] {
            edit(&mut h, "Loft");
            click(&mut h, "dialog:loft:sections:reverse");
            ok(&mut h);
            let after = size(&mut h);
            assert!(before.iter().zip(&after).all(|(b, a)| (b - a).abs() <= 1e-6 * b.abs()), "{command} {crown:?}: {before:?} became {after:?}");
            if turned {
                assert_eq!(ends(&h), ([continuity[1], continuity[0]], [crowns[1], crowns[0]]), "{command} {crown:?}");
            } else {
                assert_eq!(kind(&h), start, "{command} {crown:?}");
            }
        }
    }
}

/// A Move Up that joins two sections of an edited loft drops the feature's own connectors and end leaves with
/// the dialog's, so the edit is taken (#34781).
#[test]
fn joining_sections_of_an_edited_loft_drops_its_connectors_and_leaves() {
    let mut h = Harness::new();
    let [a, b, c, d] = whole_sketch_sections(&mut h);
    let connector: Vec<_> = [0.1, 0.2, 0.3].iter().map(|at| json!({"curve": "ring", "at": at})).collect();
    let loft = json!({
        "sections": [{"sketch": a}, {"sketch": c}, {"sketch": d}],
        "connectors": [connector], "leave": [{"angle": 5.0, "strength": 1.0}, null], "name": "Loft",
    });
    h.app.run("solid.loft", loft).unwrap();
    edit(&mut h, "Loft");
    let extra = |h: &Harness, key: &str| h.app.dialog.as_ref().unwrap().extra[key].clone();
    assert!(extra(&h, "connectors") != json!([]) && extra(&h, "leave") != json!([null, null]), "the feature's own came back");
    let pick = |sketch, index| Sel::Profile { sketch, index };
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![pick(b, 0), pick(c, 0), pick(b, 1)];
    // The dialog scrolls down to say why this loft is refused: let it arrive, then scroll back to the list.
    h.frames_after_preview(4);
    h.frames(60);
    let body = crate::scenario::rect_of("dialog:body:viewport").unwrap().center();
    h.call("ui.scroll", json!({"x": body.x, "y": body.y, "delta": 1000}));
    h.frames(60);
    if let Kind::Loft { continuity, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
        *continuity = [Continuity::G1, Continuity::G1];
    }
    click(&mut h, "dialog:loft:section:3:up");
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, [pick(b, 0), pick(b, 1), pick(c, 0)]);
    ok(&mut h);
    let FeatureKind::Loft { sections, connectors, leave, continuity, .. } = &h.app.session.doc.find_feature("Loft").unwrap().kind else { panic!() };
    assert_eq!(sections.len(), 2);
    assert_eq!(*continuity, [Continuity::G0; 2]);
    assert!(connectors.is_empty() && leave.iter().all(Option::is_none), "{connectors:?} {leave:?}");
    assert!(h.app.session.model.results.iter().all(|r| r.error.is_none()), "{:?}", h.app.session.model.results);
}

/// Connectors hold one point a section, so they stay only while the sections keep their number.
#[test]
fn editing_a_surface_loft_of_whole_sketches_keeps_its_connectors() {
    let mut h = Harness::new();
    let [a, _, c, d] = whole_sketch_sections(&mut h);
    let connector: Vec<_> = [0.1, 0.2, 0.3].iter().map(|at| json!({"curve": "ring", "at": at})).collect();
    h.app.run("surface.loft", json!({"sections": [{"sketch": a}, {"sketch": c}, {"sketch": d}], "connectors": [connector], "name": "Loft"})).unwrap();
    let before = shape(&mut h);
    edit(&mut h, "Loft");
    ok(&mut h);
    assert_eq!(shape(&mut h), before);
}

/// `loft-whole-sketches-0.69.0.sc` was saved by the 0.69.0 release: a surface loft `Loft` through the
/// whole sketches A (a circle), B (a square a line cuts in two) and C (a circle), and a Thicken of it.
#[test]
fn editing_a_loft_of_whole_sketches_saved_by_0_69_keeps_its_shape_and_the_thicken_after_it() {
    let mut h = Harness::new();
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/loft-whole-sketches-0.69.0.sc");
    h.app.run("doc.open", json!({"path": file})).unwrap();
    let before = shape(&mut h);
    edit(&mut h, "Loft");
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.len(), 4);
    ok(&mut h);
    assert_eq!(shape(&mut h), before);
    assert!(h.app.session.model.state().bodies.iter().all(|b| b.body.face_count() > 0));
    // 0.69.0 measured 2667.6672845642056 mm³ for the thickened loft.
    let volume = before.1["volume_mm3"].as_f64().unwrap();
    assert!((volume - 2667.6672845642056).abs() < 1e-6 * volume, "{volume}");
}

/// A Surface Loft 0.69.0 saved a little off its three rails (the engine's
/// `loft-rails-taper-0.69.0.sc`, worked out in its `loft_rails_tests.rs`) keeps its 2126.42527 mm2
/// when Edit is accepted without a change, and the window says nothing. With two rails swapped it
/// follows them, two flat walls of 0.375 (√7600000 + √8440000) mm2, and the window says so.
#[test]
fn an_older_loft_moves_onto_its_rails_only_when_its_edit_changes_them_and_says_so() {
    let mut h = Harness::new();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../engine/src/tests/fixtures/loft-rails-taper-0.69.0.sc");
    h.app.run("doc.open", json!({"path": path})).unwrap();
    let area = |h: &mut Harness| h.app.run("inspect.measure", json!({"bodies": ["Skin"]})).unwrap()["bodies"][0]["area_mm2"].as_f64().unwrap();
    let flat = 0.375 * (7_600_000f64.sqrt() + 8_440_000f64.sqrt());
    for (swap, want) in [(false, 2126.425269570262), (true, flat)] {
        h.step(&json!({"call":"ui.editFeature","params":{"feature":"Loft"}})).unwrap();
        h.frames(8);
        h.app.status = None;
        if swap {
            let d = h.app.dialog.as_mut().unwrap();
            let first = std::mem::take(&mut d.inputs[1].items);
            d.inputs[1].items = std::mem::replace(&mut d.inputs[2].items, first);
        }
        ok(&mut h);
        let said = h.app.status.as_ref().is_some_and(|(s, ..)| s.contains("guide rails"));
        assert_eq!(said, swap, "{:?}", h.app.status);
        let now = area(&mut h);
        assert!((now - want).abs() < 1e-6 * want, "swapped {swap}: {now}, wanted {want}");
    }
}

/// Two open 3D sketch sections with a corner have connector dots at g0 and none above it. Where
/// the loft builds there, the dots go once the dialog says so, and stay gone through further
/// changes. A loft that does not build (it takes no stored connector above g0) keeps them. Back at
/// g0 they return, the stored connector with them.
#[test]
fn a_surface_loft_that_builds_without_handles_draws_none() {
    let mut h = Harness::new();
    let mut picks = Vec::new();
    for (name, z) in [("Lo", 0), ("Hi", 30)] {
        h.app.run("sketch.create3d", json!({"name": name})).unwrap();
        let made = h.app.run("sketch.line3d", json!({"points": [[-20, 0, z], [0, 10, z], [20, 0, z]]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let sketch = Some(h.app.session.doc.find_feature(name).unwrap().id);
        picks.extend(made["curves"].as_array().unwrap().iter().map(|id| Sel::SketchCurve { id: id.as_str().unwrap().into(), sketch }));
    }
    let Sel::SketchCurve { id: first, .. } = picks[0].clone() else { panic!("a curve") };
    h.step(&json!({"start": "surface.loft"})).unwrap();
    h.frames(3);
    h.app.dialog.as_mut().unwrap().inputs[0].items = picks;
    let end = |h: &mut Harness, g: Continuity| {
        let Kind::Surface(Surf::Loft { continuity, .. }) = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("a Surface Loft") };
        continuity[0] = g;
    };
    let dots = ["loft.connector.0.0", "loft.connector.0.1"];
    let shown = json!({"until": {"shown_handles": dots}});
    let hidden = json!({"expect": {"hidden_handles": dots}});
    h.step(&shown).unwrap();
    end(&mut h, Continuity::G1);
    let (command, params) = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    let why = h.app.session.loft_handles(&command, &params).expect_err("no handles above g0");
    h.step(&json!({"until": {"shown": format!("No connector dots or end arrows: {why}")}})).unwrap();
    h.step(&hidden).unwrap();
    end(&mut h, Continuity::G2);
    for _ in 0..10 {
        h.frames(1);
        h.step(&hidden).unwrap();
    }
    end(&mut h, Continuity::G0);
    h.step(&shown).unwrap();

    let connector = json!([[{"curve": first, "at": 0.4}, {"curve": first, "at": 0.6}]]);
    h.app.dialog.as_mut().unwrap().extra.insert("connectors".into(), connector.clone());
    let stored = json!({"until": {"shown_handles": ["loft.stored.0.0", "loft.stored.0.1"]}});
    h.step(&stored).unwrap();
    end(&mut h, Continuity::G1);
    h.frames(2);
    for _ in 0..600 {
        if matches!(h.app.preview.answer(), Some(Err(_))) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
        h.frames(1);
    }
    assert!(matches!(h.app.preview.answer(), Some(Err(_))), "a connector above g0 is refused");
    h.frames(2);
    h.step(&json!({"expect": {"shown_handles": ["loft.stored.0.0"]}})).unwrap();
    end(&mut h, Continuity::G0);
    h.frames(2);
    h.step(&stored).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().extra["connectors"], connector);
}

/// #36983: every pick of the Surface Loft dialog says on hover what it expects, the rail rows it
/// adds included; a Loft's and a sweep's rails, which follow other rules, have their own text.
#[test]
fn the_surface_loft_dialogs_picks_explain_themselves_on_hover() {
    let mut h = Harness::new();
    setup(&mut h);
    let tips = |h: &Harness| -> Vec<Option<&'static str>> { h.app.dialog.as_ref().unwrap().inputs.iter().map(|i| i.tip).collect() };
    h.step(&json!({"call":"ui.start","params":{"command":"surface.loft"}})).unwrap();
    h.frames(3);
    let (sections, rail) = (Some("ui.surface_loft_sections_tip"), Some("ui.surface_loft_rail_tip"));
    assert_eq!(tips(&h), [sections, rail, rail]);
    pick_rail(&mut h, 2);
    assert_eq!(tips(&h), [sections, rail, rail, rail], "a row added for a third rail");
    for (command, tip) in [("solid.loft", "ui.loft_rail_tip"), ("solid.sweep", "ui.sweep_rail_tip"), ("surface.sweep", "ui.sweep_rail_tip")] {
        h.step(&json!({"call":"ui.start","params":{"command":command}})).unwrap();
        h.frames(3);
        let rails: Vec<_> = h.app.dialog.as_ref().unwrap().inputs.iter().filter(|i| i.label.contains("Rail")).map(|i| i.tip).collect();
        assert_eq!(rails, [Some(tip), Some(tip)], "{command}");
    }
}
