//! The Loft dialog's centerline (#20229): with Rail Type set to Centerline, the curves picked in
//! the Rail row reach `solid.loft` as its centerline, and editing the loft brings them back. The
//! Surface Loft dialog's alike, for `surface.loft` (#7754).
use crate::dialogs::Kind;
use crate::dialogs_surface::Surf;
use crate::scenario::Harness;
use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_engine::doc::{FeatureKind, SketchId, SweepRail};

/// Circles `c` of radius 5 `Start` about (20, 0, 0) and `End` about (0, 20, 0), each on a plane
/// square to the quarter circle `bend` of radius 20 between their middles, drawn in `Path` on
/// XY; the sketches' ids.
fn setup(h: &mut Harness) -> (u64, u64, u64) {
    for (name, origin, x_dir) in [("Start", [20, 0, 0], [1, 0, 0]), ("End", [0, 20, 0], [0, 1, 0])] {
        h.app.run("sketch.create", json!({"name": name, "plane": {"origin": origin, "x_dir": x_dir, "y_dir": [0, 0, 1]}})).unwrap();
        h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 5, "id": "c"})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
    }
    let half = 20.0 * std::f64::consts::FRAC_1_SQRT_2;
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Path"})).unwrap();
    h.app.run("sketch.arc.three_point", json!({"start": [20, 0], "end": [0, 20], "through": [half, half], "id": "bend"})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let id = |h: &Harness, n: &str| h.app.session.doc.find_feature(n).unwrap().id;
    (id(h, "Start"), id(h, "End"), id(h, "Path"))
}

fn ok(h: &mut Harness) {
    h.frames(2);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?} {:?}", h.app.dialog.as_ref().map(|d| &d.error), h.app.session.log);
}

#[test]
fn a_centerline_picked_in_the_loft_dialog_is_kept_through_an_edit() {
    let mut h = Harness::new();
    let (start, end, path) = setup(&mut h);
    h.step(&json!({"call":"ui.start","params":{"command":"solid.loft"}})).unwrap();
    h.frames(3);
    assert!(h.widget("Rail Type").is_some() && h.widget("Rail Fit").is_some());
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![Sel::Profile { sketch: start, index: 0 }, Sel::Profile { sketch: end, index: 0 }];
    d.inputs[1].items = vec![Sel::SketchCurve { id: "bend".into(), sketch: Some(path) }];
    let Kind::Loft { rail_type, .. } = &mut d.kind else { panic!("{:?}", d.kind) };
    *rail_type = 1;
    h.frames(2);
    assert!(h.widget("Rail Fit").is_none(), "a centerline has no fit");
    ok(&mut h);
    let name = h.app.session.doc.features.last().unwrap().name.clone();
    let stored = |h: &Harness| match &h.app.session.doc.find_feature(&name).unwrap().kind {
        FeatureKind::Loft { centerline, rails, .. } => (centerline.clone(), rails.clone()),
        k => panic!("{k:?}"),
    };
    let centerline = Some(SweepRail { sketch: SketchId(path), curves: vec!["bend".into()] });
    assert_eq!(stored(&h), (centerline.clone(), Vec::new()));
    h.step(&json!({"call":"ui.editFeature","params":{"feature":name}})).unwrap();
    h.frames(8);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[1].items, vec![Sel::SketchCurve { id: "bend".into(), sketch: Some(path) }]);
    assert!(matches!(d.kind, Kind::Loft { rail_type: 1, .. }), "{:?}", d.kind);
    ok(&mut h);
    assert_eq!(stored(&h), (centerline, Vec::new()));
}

/// The solid dialog previews the very same corner pairing it saves. A missing
/// section point must reach validation rather than quietly clearing the pairing.
#[test]
fn the_solid_centerline_preview_keeps_manual_dots_and_rejects_a_short_pair() {
    let mut h = Harness::new();
    setup(&mut h);
    let params = json!({"sections":[{"sketch":"Start","profiles":[0]},{"sketch":"End","profiles":[0]}],
        "operation":"new","name":"Bend","centerline":{"sketch":"Path","curves":["bend"]}});
    h.app.run("solid.loft", params).unwrap();
    h.step(&json!({"call":"ui.editFeature","params":{"feature":"Bend"}})).unwrap();
    h.frames(8);
    let pair = json!([[{"curve":"c","at":0.25},{"curve":"c","at":0.25}]]);
    h.app.dialog.as_mut().unwrap().extra.insert("connectors".into(), pair.clone());
    h.step(&json!({"until":{"shown_handles":["loft.stored.0.0","loft.stored.0.1"]}})).unwrap();
    let preview = |h: &Harness| crate::dialogs::preview_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0).1;
    assert_eq!(preview(&h)["params"]["connectors"], pair);
    let short = json!([[{"curve":"c","at":0.25}]]);
    h.app.dialog.as_mut().unwrap().extra.insert("connectors".into(), short.clone());
    let invalid = preview(&h);
    assert_eq!(invalid["params"]["connectors"], short);
    assert!(h.app.session.loft_handles("solid.loft", &invalid["params"]).is_err());
    h.app.dialog.as_mut().unwrap().extra.insert("connectors".into(), pair.clone());
    ok(&mut h);
    h.step(&json!({"call":"ui.editFeature","params":{"feature":"Bend"}})).unwrap();
    h.step(&json!({"until":{"shown_handles":["loft.stored.0.0","loft.stored.0.1"]}})).unwrap();
    assert_eq!(preview(&h)["params"]["connectors"], pair);
}

/// A centerline is one chain: with the type set to Centerline and no curves picked, or curves in
/// two rail rows, the inputs make no loft: OK is not offered, Enter says what to pick, and the
/// dialog stays open with the design as it was.
#[test]
fn a_centerline_needs_exactly_one_rail_row() {
    let mut h = Harness::new();
    let (start, end, path) = setup(&mut h);
    h.step(&json!({"call":"ui.start","params":{"command":"solid.loft"}})).unwrap();
    h.frames(3);
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![Sel::Profile { sketch: start, index: 0 }, Sel::Profile { sketch: end, index: 0 }];
    let Kind::Loft { rail_type, .. } = &mut d.kind else { panic!("{:?}", d.kind) };
    *rail_type = 1;
    let features = h.app.session.doc.features.len();
    h.frames(2);
    h.step(&json!({"key":"Enter"})).unwrap();
    h.frames(2);
    let error = |h: &Harness| h.app.dialog.as_ref().and_then(|d| d.error.clone());
    assert!(error(&h).is_some_and(|e| e.contains("pick the centerline's curves")), "{:?}", error(&h));
    let bend = Sel::SketchCurve { id: "bend".into(), sketch: Some(path) };
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[1].items = vec![bend.clone()];
    d.inputs[2].items = vec![bend];
    h.frames(2);
    h.step(&json!({"key":"Enter"})).unwrap();
    h.frames(2);
    assert!(error(&h).is_some_and(|e| e.contains("one chain of curves")), "{:?}", error(&h));
    assert!(h.app.dialog.is_some());
    assert_eq!(h.app.session.doc.features.len(), features);
}

/// The Surface Loft dialog's Rail Type (#7754): set to Centerline, the curves picked in the Rail
/// row reach `surface.loft` as its centerline, with no fit, and editing it brings them back.
#[test]
fn a_centerline_picked_in_the_surface_loft_dialog_is_kept_through_an_edit() {
    let mut h = Harness::new();
    let (start, end, path) = setup(&mut h);
    h.step(&json!({"call":"ui.start","params":{"command":"surface.loft"}})).unwrap();
    h.frames(3);
    assert!(h.widget("Rail Type").is_some() && h.widget("Rail Fit").is_some());
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![Sel::Profile { sketch: start, index: 0 }, Sel::Profile { sketch: end, index: 0 }];
    d.inputs[1].items = vec![Sel::SketchCurve { id: "bend".into(), sketch: Some(path) }];
    let Kind::Surface(Surf::Loft { rail_type, .. }) = &mut d.kind else { panic!("{:?}", d.kind) };
    *rail_type = 1;
    h.frames(2);
    assert!(h.widget("Rail Fit").is_none(), "a centerline has no fit");
    ok(&mut h);
    let name = h.app.session.doc.features.last().unwrap().name.clone();
    let stored = |h: &Harness| match &h.app.session.doc.find_feature(&name).unwrap().kind {
        FeatureKind::SurfaceLoft { centerline, rails, .. } => (centerline.clone(), rails.clone()),
        k => panic!("{k:?}"),
    };
    let centerline = Some(SweepRail { sketch: SketchId(path), curves: vec!["bend".into()] });
    assert_eq!(stored(&h), (centerline.clone(), Vec::new()));
    h.step(&json!({"call":"ui.editFeature","params":{"feature":name}})).unwrap();
    h.frames(8);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[1].items, vec![Sel::SketchCurve { id: "bend".into(), sketch: Some(path) }]);
    assert!(matches!(d.kind, Kind::Surface(Surf::Loft { rail_type: 1, .. })), "{:?}", d.kind);
    ok(&mut h);
    assert_eq!(stored(&h), (centerline, Vec::new()));
}

/// Switching to Centerline keeps the stored connector and its handles through OK.
#[test]
fn a_surface_loft_with_a_connector_edited_to_a_centerline_builds() {
    let mut h = Harness::new();
    let (_, _, path) = setup(&mut h);
    h.app
        .run(
            "surface.loft",
            json!({"sections": [{"sketch": "Start", "profiles": [0]}, {"sketch": "End", "profiles": [0]}], "name": "Duct",
                "connectors": [[{"curve": "c", "at": 0.25}, {"curve": "c", "at": 0.25}]]}),
        )
        .unwrap();
    let stored = |h: &Harness| match &h.app.session.doc.find_feature("Duct").unwrap().kind {
        FeatureKind::SurfaceLoft { centerline, connectors, .. } => (centerline.clone(), connectors.len()),
        k => panic!("{k:?}"),
    };
    assert_eq!(stored(&h), (None, 1));
    h.step(&json!({"call":"ui.editFeature","params":{"feature":"Duct"}})).unwrap();
    h.frames(8);
    let d = h.app.dialog.as_mut().unwrap();
    assert!(d.extra.contains_key("connectors"), "the edit holds the saved connector: {:?}", d.extra);
    d.inputs[1].items = vec![Sel::SketchCurve { id: "bend".into(), sketch: Some(path) }];
    let Kind::Surface(Surf::Loft { rail_type, .. }) = &mut d.kind else { panic!("{:?}", d.kind) };
    *rail_type = 1;
    h.step(&json!({"until":{"shown_handles":["loft.stored.0.0","loft.stored.0.1"]}})).unwrap();
    h.step(&json!({"expect":{"hidden_handles":["loft.angle.0","loft.strength.1"]}})).unwrap();
    let preview = crate::dialogs::preview_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(preview[0].1["params"]["connectors"], json!([[{"curve":"c","at":0.25},{"curve":"c","at":0.25}]]));
    ok(&mut h);
    assert_eq!(stored(&h), (Some(SweepRail { sketch: SketchId(path), curves: vec!["bend".into()] }), 1));
    // The walls of the quarter torus (by Pappus `2 pi 5 * pi 20 / 2 = 100 pi^2`, to the loft's
    // fitted circles), as the engine's centerline tests measure them.
    let world = h.app.session.world_state().unwrap();
    assert_eq!(world.bodies.len(), 1);
    let area = solidcraft_engine::kernel::measure(&world.bodies[0].body).unwrap().area;
    let want = 100.0 * std::f64::consts::PI * std::f64::consts::PI;
    assert!((area - want).abs() < 1e-3 * want, "area {area} vs {want}");
}

/// Every feature's definition and every body's area and volume.
fn shape(h: &mut Harness) -> (Vec<FeatureKind>, serde_json::Value) {
    let kinds = h.app.session.doc.features.iter().map(|f| f.kind.clone()).collect();
    let bodies = h.app.run("inspect.measure", json!({})).unwrap()["total"].clone();
    (kinds, bodies)
}

/// A surface loft along a centerline whose sections are whole sketches (no `profiles`, #36436):
/// Edit Feature and OK without a change keep its sections, its centerline and its shape.
#[test]
fn editing_a_surface_loft_of_whole_sketches_along_a_centerline_keeps_it() {
    for profiles in [None, Some(json!("all"))] {
        let mut h = Harness::new();
        setup(&mut h);
        let section = |name: &str| {
            let mut s = json!({"sketch": name});
            if let Some(profiles) = &profiles {
                s["profiles"] = profiles.clone();
            }
            s
        };
        let params = json!({"sections": [section("Start"), section("End")], "centerline": {"sketch": "Path", "curves": ["bend"]}, "name": "Duct"});
        h.app.run("surface.loft", params).unwrap();
        let before = shape(&mut h);
        assert!(matches!(before.0.last(), Some(FeatureKind::SurfaceLoft { centerline: Some(_), .. })), "{:?}", before.0);
        h.step(&json!({"call":"ui.editFeature","params":{"feature":"Duct"}})).unwrap();
        h.frames(8);
        ok(&mut h);
        assert_eq!(shape(&mut h), before, "{profiles:?}");
    }
}

/// Sections of four conics each that close within a rounding error (#36332) follow a centerline
/// as the ones that meet exactly do, as a surface and as a solid.
#[test]
fn lofts_along_a_centerline_take_sections_that_close_within_a_rounding_error() {
    for (command, key) in [("surface.loft", "area_mm2"), ("solid.loft", "volume_mm3")] {
        let size = |gap: f64| {
            let mut h = Harness::new();
            setup(&mut h);
            for (name, origin, x_dir) in [("S2", [20, 0, 0], [1, 0, 0]), ("E2", [0, 20, 0], [0, 1, 0])] {
                h.app.run("sketch.create", json!({"name": name, "plane": {"origin": origin, "x_dir": x_dir, "y_dir": [0, 0, 1]}})).unwrap();
                let r = 5.0;
                let starts = [[r, 0.0], [0.0, r], [-r, 0.0], [0.0, -r]];
                let ends = [[-gap, r], [-r, -gap], [gap, -r], [r, gap]];
                let apexes = [[r, r], [-r, r], [-r, -r], [r, -r]];
                for ((start, end), apex) in starts.iter().zip(ends).zip(apexes) {
                    let rho = std::f64::consts::SQRT_2 - 1.0;
                    h.app.run("sketch.conic", json!({"start": start, "end": end, "apex": apex, "rho": rho})).unwrap();
                }
                h.app.run("sketch.finish", json!({})).unwrap();
            }
            let section = |name: &str| json!({"sketch": name, "profiles": [0]});
            let params = json!({"sections": [section("S2"), section("E2")], "centerline": {"sketch": "Path", "curves": ["bend"]}});
            h.app.run(command, params).unwrap();
            let m = h.app.run("inspect.measure", json!({})).unwrap();
            m["bodies"][0][key].as_f64().unwrap_or_else(|| panic!("{m}"))
        };
        let met = size(0.0);
        eprintln!("DIAG {command} {met}");
        for gap in [1e-11, 1e-9, -1e-9] {
            let v = size(gap);
            assert!((v - met).abs() < 1e-9 * met, "{command}, gap {gap}: {v} vs {met}");
        }
    }
}
