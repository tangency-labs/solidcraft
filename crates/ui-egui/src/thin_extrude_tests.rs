//! The Extrude dialog's Thin Extrude (#721): a picked profile's outline becomes the wall's
//! curves, and editing a thin extrude keeps it thin. Revolve and Sweep have the same wall (#36497).
use crate::dialogs::Kind;
use crate::scenario::Harness;
use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_engine::doc::{FeatureKind, ThinSide};

fn rectangle(h: &mut Harness) -> u64 {
    h.app.run("sketch.create", json!({"plane":"XY","name":"Base"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,20]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.session.doc.find_feature("Base").unwrap().id
}

fn volume(h: &Harness) -> f64 {
    h.app.session.world_state().unwrap().bodies.iter().map(|b| solidcraft_engine::doc::kernel::measure(&b.body).unwrap().volume).sum()
}

#[test]
fn turning_on_thin_keeps_an_open_curve_picked_before_extrude() {
    let diagonal = 20.0 / std::f64::consts::SQRT_2;
    for (command, params, curve, point, expected_volume) in [
        ("sketch.line", json!({"points":[[-13.5,0],[20,0]]}), "l1", [12.0, 0.0, 0.0], 670.0),
        (
            "sketch.arc.three_point",
            json!({"start":[20,0],"through":[diagonal,diagonal],"end":[0,20]}),
            "a1",
            [diagonal, diagonal, 0.0],
            200.0 * std::f64::consts::PI,
        ),
    ] {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY","name":"Open"})).unwrap();
        h.app.run(command, params).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let sketch = h.app.session.doc.find_feature("Open").unwrap().id;
        h.step(&json!({"call":"ui.view","params":{"view":"top"}})).unwrap();
        h.step(&json!({"call":"ui.camera","params":{"target":[3,0,0],"distance":100}})).unwrap();
        h.frames(3);
        h.step(&json!({"click":{"world":point}})).unwrap();
        let picked = Sel::SketchCurve { id: curve.into(), sketch: Some(sketch) };
        assert_eq!(h.app.session.selected_items().unwrap(), vec![Sel::ExternalSketchCurve { id: curve.into(), sketch }]);
        h.step(&json!({"call":"ui.start","params":{"command":"solid.extrude"}})).unwrap();
        h.frames(3);
        assert!(h.app.dialog.as_ref().unwrap().inputs[0].items.is_empty());
        h.step(&json!({"widget":"Thin extrude"})).unwrap();
        h.frames(3);
        assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, vec![picked]);
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
        let feature = h.app.session.doc.features.last().unwrap();
        let FeatureKind::Extrude { thin: Some(thin), .. } = &feature.kind else { panic!("a thin extrude: {:?}", feature.kind) };
        assert_eq!(thin.curves, [curve]);
        assert_eq!(h.app.session.world_state().unwrap().bodies.len(), 1);
        assert!((volume(&h) - expected_volume).abs() < 1e-6, "{command}: {}", volume(&h));
    }
}

#[test]
fn ordinary_extrude_still_suggests_a_closed_profile_before_thin_is_turned_on() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Mixed"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,20]})).unwrap();
    let line = h.app.run("sketch.line", json!({"points":[[0,-8],[24,-8]]})).unwrap();
    let curve = line["created"]["curves"][0].as_str().unwrap().to_owned();
    h.app.run("sketch.finish", json!({})).unwrap();
    let sketch = h.app.session.doc.find_feature("Mixed").unwrap().id;
    h.step(&json!({"call":"ui.view","params":{"view":"top"}})).unwrap();
    h.step(&json!({"call":"ui.camera","params":{"target":[12,0,0],"distance":100}})).unwrap();
    h.frames(3);
    h.step(&json!({"click":{"world":[12,-8,0]}})).unwrap();
    assert_eq!(h.app.session.selected_items().unwrap(), [Sel::ExternalSketchCurve { id: curve.clone(), sketch }]);
    h.step(&json!({"call":"ui.start","params":{"command":"solid.extrude"}})).unwrap();
    h.frames(3);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, [Sel::Profile { sketch, index: 0 }]);
    h.step(&json!({"widget":"Thin extrude"})).unwrap();
    h.frames(3);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, [Sel::SketchCurve { id: curve, sketch: Some(sketch) }]);
}

#[test]
fn remembered_thin_extrude_opens_with_the_new_preselected_curve() {
    let mut h = Harness::new();
    h.app.preferences.remember_dialog_values = true;
    rectangle(&mut h);
    h.step(&json!({"call":"ui.start","params":{"command":"solid.extrude"}})).unwrap();
    h.frames(3);
    h.step(&json!({"widget":"Thin extrude"})).unwrap();
    h.frames(3);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);

    h.app.run("sketch.create", json!({"plane":"XY","name":"Open"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[-40,-12],[-10,-12]]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let sketch = h.app.session.doc.find_feature("Open").unwrap().id;
    h.step(&json!({"call":"ui.view","params":{"view":"top"}})).unwrap();
    h.step(&json!({"call":"ui.camera","params":{"target":[-25,-12,0],"distance":100}})).unwrap();
    h.frames(3);
    h.step(&json!({"click":{"world":[-25,-12,0]}})).unwrap();
    h.step(&json!({"call":"ui.start","params":{"command":"solid.extrude"}})).unwrap();
    h.frames(3);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, [Sel::SketchCurve { id: "l1".into(), sketch: Some(sketch) }]);
    assert!(h.widget("Wall Thickness").is_some());
}

#[test]
fn a_thin_extrude_of_a_picked_profile_follows_its_outline() {
    let mut h = Harness::new();
    let sketch = rectangle(&mut h);
    h.step(&json!({"call":"ui.start","params":{"command":"solid.extrude"}})).unwrap();
    h.frames(3);
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Profile { sketch, index: 0 }];
    h.step(&json!({"widget":"Thin extrude"})).unwrap();
    h.frames(3);
    assert!(h.widget("Wall Thickness").is_some(), "the wall rows show once Thin is on");
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    let f = h.app.session.doc.features.last().unwrap();
    let FeatureKind::Extrude { thin: Some(thin), .. } = &f.kind else { panic!("a thin extrude: {:?}", f.kind) };
    assert_eq!(thin.curves.len(), 4);
    assert_eq!(thin.side, ThinSide::Center);
    // A 2 mm wall centred on the 40 × 20 outline, 10 mm high.
    assert!((volume(&h) - (42.0 * 22.0 - 38.0 * 18.0) * 10.0).abs() < 1e-6, "{}", volume(&h));
}

#[test]
fn editing_a_thin_extrude_keeps_its_wall() {
    let mut h = Harness::new();
    rectangle(&mut h);
    h.app
        .run(
            "solid.extrude",
            json!({"sketch":"Base","thin":true,"thickness":"3 mm","side":"two_sides","thickness2":"1 mm","distance":"5 mm","name":"Wall"}),
        )
        .unwrap();
    h.frames(4);
    let before = h.app.session.doc.find_feature("Wall").unwrap().clone();
    let v = volume(&h);
    h.step(&json!({"call":"ui.editFeature","params":{"feature":"Wall"}})).unwrap();
    h.frames(8);
    assert!(h.widget("Thickness Outside").is_some());
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    let after = h.app.session.doc.find_feature("Wall").unwrap();
    assert_eq!(after.kind, before.kind);
    assert_eq!(after.param_names, before.param_names);
    assert!((volume(&h) - v).abs() < 1e-9);
}

#[test]
fn the_thin_rows_are_translated() {
    let cases = [
        ("ja", "薄肉押し出し", "壁の位置", "外側の厚さ"),
        ("de", "Dünnwandig extrudieren", "Wandlage", "Dicke außen"),
        ("de", "Dünnwandig extrudieren", "Wandenden", "Wandecken"),
        ("uk", "Тонке видавлювання", "Розташування стінки", "Товщина назовні"),
    ];
    for (lang, thin, location, outside) in cases {
        let mut h = Harness::new();
        h.app.preferences.language = lang.into();
        rectangle(&mut h);
        h.app
            .run(
                "solid.extrude",
                json!({"sketch":"Base","thin":true,"thickness":"3 mm","side":"two_sides","thickness2":"1 mm","distance":"5 mm","name":"Wall"}),
            )
            .unwrap();
        h.step(&json!({"call":"ui.editFeature","params":{"feature":"Wall"}})).unwrap();
        h.frames(8);
        for word in [thin, location, outside] {
            assert!(h.widget(word).is_some(), "{lang}: {word:?} must be on screen");
        }
        assert!(h.widget("Wall Location").is_none(), "{lang}: must not fall back to English");
    }
}

/// An extrude of the whole sketch, edited and turned thin, takes the outline as its curves: the
/// editor no longer sends `profiles: all` with them, which the command refused until the sketch
/// was picked again.
#[test]
fn an_extrude_of_the_whole_sketch_turned_thin_in_its_editor_follows_the_outline() {
    let mut h = Harness::new();
    rectangle(&mut h);
    h.app.run("solid.extrude", json!({"sketch":"Base","distance":"10 mm","name":"Block"})).unwrap();
    h.frames(4);
    h.step(&json!({"call":"ui.editFeature","params":{"feature":"Block"}})).unwrap();
    h.frames(8);
    h.step(&json!({"widget":"Thin extrude"})).unwrap();
    h.frames(4);
    assert!(h.app.dialog.as_ref().is_some_and(|d| !d.inputs[0].items.is_empty()), "the pick stays");
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    let f = h.app.session.doc.find_feature("Block").unwrap();
    let FeatureKind::Extrude { thin: Some(thin), .. } = &f.kind else { panic!("a thin extrude: {:?}", f.kind) };
    assert_eq!(thin.curves.len(), 4);
    assert!((volume(&h) - (42.0 * 22.0 - 38.0 * 18.0) * 10.0).abs() < 1e-6, "{}", volume(&h));
}

/// #29484: three lines that cross and run past each other bound one triangle, (0, 0), (60, 0),
/// (30, 40). Thin Extrude of that picked area walls the triangle's outline only (2 thick about
/// its 160 perimeter, 10 high), not the lines' whole length, and the edited extrude opens with
/// the one area picked, not its three lines, and keeps its wall.
#[test]
fn a_thin_extrude_of_a_picked_area_walls_only_its_outline_and_reopens_with_the_area() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Lines"})).unwrap();
    for points in [[[-20, 0], [80, 0]], [[-15, -20], [45, 60]], [[75, -20], [15, 60]]] {
        h.app.run("sketch.line", json!({ "points": points })).unwrap();
    }
    h.app.run("sketch.finish", json!({})).unwrap();
    let sketch = h.app.session.doc.find_feature("Lines").unwrap().id;
    h.step(&json!({"call":"ui.start","params":{"command":"solid.extrude"}})).unwrap();
    h.frames(3);
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Profile { sketch, index: 0 }];
    h.step(&json!({"widget":"Thin extrude"})).unwrap();
    h.frames(3);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    let f = h.app.session.doc.features.last().unwrap().clone();
    let FeatureKind::Extrude { thin: Some(thin), .. } = &f.kind else { panic!("a thin extrude: {:?}", f.kind) };
    assert!(thin.outline, "the wall follows the area's outline");
    assert!((volume(&h) - 160.0 * 2.0 * 10.0).abs() < 1e-6, "{}", volume(&h));
    h.step(&json!({"call":"ui.editFeature","params":{"feature":f.name}})).unwrap();
    h.frames(8);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, [Sel::Profile { sketch, index: 0 }], "the area, not its three lines");
    assert!(h.widget("Wall Thickness").is_some(), "still thin");
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    assert_eq!(h.app.session.doc.find_feature(&f.name).unwrap().kind, f.kind);
    assert!((volume(&h) - 160.0 * 2.0 * 10.0).abs() < 1e-6, "{}", volume(&h));
}

/// A wall along the outline of every area of its sketch (`profiles: "all"`) keeps "all" when it
/// is edited and OK'd unchanged, as a solid extrude of every area does: an area drawn later
/// still gets a wall (#29484).
#[test]
fn an_outline_wall_of_every_area_stays_every_area_when_edited() {
    let mut h = Harness::new();
    rectangle(&mut h);
    h.app.run("solid.extrude", json!({"sketch":"Base","thin":true,"profiles":"all","thickness":"2 mm","distance":"10 mm","name":"Wall"})).unwrap();
    h.frames(4);
    let before = h.app.session.doc.find_feature("Wall").unwrap().kind.clone();
    assert!(
        matches!(&before, FeatureKind::Extrude { profiles: solidcraft_engine::doc::ProfileSel::All, thin: Some(t), .. } if t.outline),
        "{before:?}"
    );
    h.step(&json!({"call":"ui.editFeature","params":{"feature":"Wall"}})).unwrap();
    h.frames(8);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    assert_eq!(h.app.session.doc.find_feature("Wall").unwrap().kind, before);
}

/// #36496: the Extrude window chooses a thin wall's free ends and its corners apart. An L of 30 and
/// 20, 2 thick and 10 high, covers 50 x 2; two round ends add a disk of radius 1, and a round
/// corner takes a 1 x 1 square for a quarter of one. Editing shows the choices and keeps them.
#[test]
fn the_window_rounds_a_walls_ends_and_corners_apart() {
    use solidcraft_engine::doc::{WallCorners, WallEnds};
    use std::f64::consts::PI;
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Path"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0,0],[30,0],[30,20]]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app
        .run(
            "solid.extrude",
            json!({"sketch":"Path","thin":true,"thickness":"2 mm","distance":"10 mm","name":"Wall","wall_ends":"round","wall_corners":"round"}),
        )
        .unwrap();
    h.frames(4);
    let check = |h: &Harness, ends, corners, at: &str| {
        let FeatureKind::Extrude { thin: Some(thin), .. } = &h.app.session.doc.find_feature("Wall").unwrap().kind else { panic!("{at}: not thin") };
        assert_eq!((thin.ends, thin.corners), (ends, corners), "{at}");
        let area = 100.0 + if ends == WallEnds::Round { PI } else { 0.0 } + if corners == WallCorners::Round { PI / 4.0 - 1.0 } else { 0.0 };
        assert!((volume(h) - area * 10.0).abs() < 1e-6, "{at}: {} for {area}", volume(h));
    };
    // Opened and confirmed unchanged, it stays as it is.
    let before = h.app.session.doc.find_feature("Wall").unwrap().kind.clone();
    h.step(&json!({"call":"ui.editFeature","params":{"feature":"Wall"}})).unwrap();
    h.frames(8);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    assert_eq!(h.app.session.doc.find_feature("Wall").unwrap().kind, before);
    check(&h, WallEnds::Round, WallCorners::Round, "unchanged");
    // Each choice alone, both ways; no step picks an entry the other row shows as its value.
    for (row, now, next, ends, corners) in [
        ("Wall Ends", "Round", "Square", WallEnds::Square, WallCorners::Round),
        ("Wall Corners", "Round", "Mitre", WallEnds::Square, WallCorners::Mitre),
        ("Wall Corners", "Mitre", "Round", WallEnds::Square, WallCorners::Round),
        ("Wall Corners", "Round", "Mitre", WallEnds::Square, WallCorners::Mitre),
        ("Wall Ends", "Square", "Round", WallEnds::Round, WallCorners::Mitre),
    ] {
        h.step(&json!({"call":"ui.editFeature","params":{"feature":"Wall"}})).unwrap();
        h.frames(8);
        h.step(&json!({"widget":now,"near":row})).unwrap();
        h.frames(2);
        h.step(&json!({ "widget": next })).unwrap();
        h.frames(2);
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
        check(&h, ends, corners, &format!("{row}: {now} to {next}"));
    }
}

/// #36496: the outline of an area is closed, so a wall along it is offered its corners only.
#[test]
fn a_wall_along_an_areas_outline_offers_no_ends() {
    let mut h = Harness::new();
    let sketch = rectangle(&mut h);
    h.step(&json!({"call":"ui.start","params":{"command":"solid.extrude"}})).unwrap();
    h.frames(3);
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Profile { sketch, index: 0 }];
    h.frames(3);
    assert!(h.widget("Wall Corners").is_none(), "only a thin wall has corners to choose");
    h.step(&json!({"widget":"Thin extrude"})).unwrap();
    h.frames(3);
    assert!(h.widget("Wall Corners").is_some());
    assert!(h.widget("Wall Ends").is_none());
}

/// `Path`, a line 15 long and 10 from the Y axis, and `Along`, a line 40 up, with its curve `up`.
fn wall_line(h: &mut Harness) -> (u64, u64) {
    h.app.run("sketch.create", json!({"plane":"XY","name":"Path"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[10,0],[10,15]],"ids":["wall"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XZ","name":"Along"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[10,0],[10,-40]],"ids":["up"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let id = |name: &str| h.app.session.doc.find_feature(name).unwrap().id;
    (id("Path"), id("Along"))
}

/// #36497: Revolve and Sweep make the wall of Thin Extrude from their own windows. The line turns
/// into a sleeve from radius 9 to 11, 600 pi; swept 40 up, its wall 2 x 15 is 1200. The first input
/// takes curves with the wall and areas and faces without it. Editing shows the wall, keeps it when
/// nothing changes, and stores another thickness on the same feature, its curves untouched.
#[test]
fn revolve_and_sweep_build_a_thin_wall_from_their_windows() {
    use std::f64::consts::PI;
    for (command, switch, unit) in [("solid.revolve", "Thin revolve", 300.0 * PI), ("solid.sweep", "Thin sweep", 600.0)] {
        let mut h = Harness::new();
        let (path, along) = wall_line(&mut h);
        h.step(&json!({"call":"ui.start","params":{"command":command}})).unwrap();
        h.frames(3);
        assert!(h.widget("Wall Thickness").is_none(), "{command}: no wall yet");
        let accepts_curves = |h: &Harness| h.app.dialog.as_ref().unwrap().inputs[0].accept & crate::selection::CURVES != 0;
        assert!(!accepts_curves(&h), "{command}");
        h.step(&json!({ "widget": switch })).unwrap();
        h.frames(3);
        for row in ["Wall Location", "Wall Thickness", "Wall Ends", "Wall Corners"] {
            assert!(h.widget(row).is_some(), "{command}: {row}");
        }
        assert!(h.widget("Thickness Outside").is_none(), "{command}");
        assert!(accepts_curves(&h), "{command}");
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = vec![Sel::SketchCurve { id: "wall".into(), sketch: Some(path) }];
        d.inputs[1].items = vec![if command == "solid.revolve" {
            Sel::Axis { name: "Y".into(), feature: None }
        } else {
            Sel::SketchCurve { id: "up".into(), sketch: Some(along) }
        }];
        h.frames(2);
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{command}: {:?}", h.app.session.log);
        let feature = h.app.session.doc.features.last().unwrap().clone();
        let check = |h: &Harness, thickness: &str, times: f64| {
            let kind = &h.app.session.doc.feature(feature.id).unwrap().kind;
            let (sketch, thin) = kind.thin_wall().unwrap_or_else(|| panic!("{command}: {kind:?}"));
            assert_eq!((sketch.0, thin.curves.as_slice()), (path, ["wall".to_string()].as_slice()), "{command}");
            assert_eq!(thin.thickness.to_string(), thickness, "{command}");
            assert!((volume(h) - times * unit).abs() < 1e-6 * unit, "{command}: {} for {}", volume(h), times * unit);
        };
        check(&h, "2 mm", 2.0);
        // Opened and confirmed as it is, then with a wall twice as thick.
        h.step(&json!({"call":"ui.editFeature","params":{"feature":feature.name}})).unwrap();
        h.frames(8);
        assert!(accepts_curves(&h), "{command}: reopened");
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{command}: {:?}", h.app.session.log);
        assert_eq!(h.app.session.doc.feature(feature.id).unwrap().kind, feature.kind, "{command}");
        h.step(&json!({"call":"ui.editFeature","params":{"feature":feature.name}})).unwrap();
        h.frames(8);
        let mut d = h.app.dialog.take().unwrap();
        let (Kind::Revolve { wall, .. } | Kind::Sweep { wall, .. }) = &mut d.kind else { panic!("{command}: {:?}", d.kind) };
        wall.thickness = "4 mm".into();
        h.app.dialog = Some(d);
        h.frames(2);
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{command}: {:?}", h.app.session.log);
        check(&h, "4 mm", 4.0);
    }
}

/// #36497: a Revolve of a whole open sketch, its own line the axis, turns into a wall along the
/// sketch's other curves when the wall is switched on.
#[test]
fn a_whole_sketch_turns_into_a_wall_without_its_axis_line() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Half"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[10,0],[10,15]],"ids":["wall"]})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0,0],[0,15]],"ids":["axis"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let sketch = h.app.session.doc.find_feature("Half").unwrap().id;
    h.step(&json!({"call":"ui.start","params":{"command":"solid.revolve"}})).unwrap();
    h.frames(3);
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![Sel::Feature { id: sketch }];
    d.inputs[1].items = vec![Sel::SketchCurve { id: "axis".into(), sketch: Some(sketch) }];
    h.step(&json!({"widget":"Thin revolve"})).unwrap();
    h.frames(3);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    let (_, thin) = h.app.session.doc.features.last().unwrap().kind.thin_wall().unwrap();
    assert_eq!(thin.curves, ["wall"]);
    assert!((volume(&h) - 600.0 * std::f64::consts::PI).abs() < 1e-6, "{}", volume(&h));
}
