//! The Extrude dialog's Thin Extrude (#721): a picked profile's outline becomes the wall's
//! curves, and editing a thin extrude keeps it thin.
use crate::scenario::Harness;
use cad_geom::det::DetMath;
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

fn walls(h: &Harness) -> [String; 2] {
    let crate::dialogs::Kind::Extrude { wall, wall2, .. } = &h.app.dialog.as_ref().unwrap().kind else { panic!("extrude") };
    [wall.clone(), wall2.clone()]
}

/// A new thin extrude of a 20 × 20 square, and the same in Edit Feature. `side`: the Wall Location.
fn thin_squares(side: usize, name: &str) -> [Harness; 2] {
    let new = crate::extrude_edit_tests::new_square_extrude(|kind| {
        let crate::dialogs::Kind::Extrude { thin, wall, wall2, wall_side, .. } = kind else { panic!("extrude") };
        (*thin, *wall, *wall2, *wall_side) = (true, "2 mm".into(), "1 mm".into(), side);
    });
    let mut params = json!({"thin":true,"thickness":"2 mm","side":name});
    if side == 3 {
        params["thickness2"] = json!("1 mm");
    }
    [new, crate::extrude_edit_tests::edited_square_extrude(params)]
}

/// The way into the square from the middle of the side the wall's arrows stand on.
fn inward(h: &mut Harness, name: &str, outward: bool) -> [f64; 3] {
    h.frame();
    let at = h.at(&json!({"handle":name})).unwrap();
    // The arrow's head is `2` or `1` mm from its side: the side it is nearest to.
    let ways = [([10.0, 0.0], [0.0, 1.0]), ([20.0, 10.0], [-1.0, 0.0]), ([10.0, 20.0], [0.0, -1.0]), ([0.0, 10.0], [1.0, 0.0])];
    let far = ways.map(|(middle, way)| {
        let p = h.at(&json!({"world":[middle[0], middle[1], 0]})).unwrap();
        ((p[0] - at[0]).det_hypot(p[1] - at[1]), way)
    });
    let way = far.into_iter().min_by(|a, b| a.0.total_cmp(&b.0)).unwrap().1;
    let sign = if outward { -1.0 } else { 1.0 };
    [way[0] * sign, way[1] * sign, 0.0]
}

/// #41270: the arrow across the wall sets Wall Thickness the way Wall Location says, and stops
/// before the inside closes.
#[test]
fn the_wall_arrow_sets_the_thickness() {
    use crate::extrude_edit_tests::{esc_takes_back, press_ok, pull};
    // Inside: a 20 × 20 outline with a hole of 20 less twice the wall; Outside: the hole is 20 × 20;
    // Center: half each way, so 1 mm of pull is 2 mm of wall.
    for (side, name, wall, volume_now) in [
        (1, "inside", "3.00 mm", (400.0 - 196.0) * 10.0),
        (2, "outside", "3.00 mm", (26.0 * 26.0 - 400.0) * 10.0),
        (0, "center", "4.00 mm", (24.0 * 24.0 - 16.0 * 16.0) * 10.0),
    ] {
        for mut h in thin_squares(side, name) {
            let way = inward(&mut h, "wall", side == 2);
            esc_takes_back(&mut h, "wall", way, |h| walls(h)[0].clone());
            pull(&mut h, "wall", way);
            assert_eq!(walls(&h)[0], wall, "{name}");
            let steps = h.app.session.undo.len();
            press_ok(&mut h);
            assert!((volume(&h) - volume_now).abs() < 1e-6, "{name}: {}", volume(&h));
            assert_eq!(h.app.session.undo.len(), steps + 1);
        }
    }
    let [mut h, _] = thin_squares(1, "inside");
    let way = inward(&mut h, "wall", false);
    pull(&mut h, "wall", way.map(|v| v * 15.0));
    // The square is full at 10 mm.
    assert_eq!(walls(&h)[0], "9.9 mm");
    press_ok(&mut h);
    assert!((volume(&h) - (400.0 - 0.04) * 10.0).abs() < 1e-6, "{}", volume(&h));
    // Center: 9.9 mm each way is 19.8 mm of wall, whatever Length decimals rounds to: 20 mm is full.
    let [mut h, _] = thin_squares(0, "center");
    h.app.preferences.length_decimals = 0;
    let way = inward(&mut h, "wall", false);
    pull(&mut h, "wall", way.map(|v| v * 15.0));
    assert_eq!(walls(&h)[0], "19.8 mm");
    press_ok(&mut h);
    let volume_now = (39.8 * 39.8 - 0.2 * 0.2) * 10.0;
    assert!((volume(&h) - volume_now).abs() < 1e-6, "{}", volume(&h));
}

/// #41270: with Two Sides each way has its arrow, and each sets its own thickness.
#[test]
fn each_way_of_a_two_sided_wall_has_its_arrow() {
    use crate::extrude_edit_tests::{esc_takes_back, press_ok, pull};
    for (handle, field, now, volume_now) in
        [("wall", 0, ["3.00 mm", "1 mm"], (22.0 * 22.0 - 14.0 * 14.0) * 10.0), ("wall2", 1, ["2 mm", "2.00 mm"], (24.0 * 24.0 - 16.0 * 16.0) * 10.0)]
    {
        for mut h in thin_squares(3, "two_sides") {
            let way = inward(&mut h, handle, field == 1);
            // The two stand apart along the side, not one on the other's line.
            let [a, b] = ["wall", "wall2"].map(|name| h.at(&json!({"handle":name})).unwrap());
            let [o, along] = [[0.0; 3], [way[1].abs(), way[0].abs(), 0.0]].map(|p| h.at(&json!({"world":p})).unwrap());
            let across = h.at(&json!({"world":way})).unwrap();
            // How far apart in mm along the side: `b - a` in the screen's directions of the two.
            let (u, v, w) = ([along[0] - o[0], along[1] - o[1]], [across[0] - o[0], across[1] - o[1]], [b[0] - a[0], b[1] - a[1]]);
            let apart = (w[0] * v[1] - w[1] * v[0]) / (u[0] * v[1] - u[1] * v[0]);
            assert!(apart.abs() > 5.0, "the arrows stand {apart} mm apart along the side");
            esc_takes_back(&mut h, handle, way, |h| walls(h)[field].clone());
            pull(&mut h, handle, way);
            assert_eq!(walls(&h), now, "{handle}");
            press_ok(&mut h);
            assert!((volume(&h) - volume_now).abs() < 1e-6, "{handle}: {}", volume(&h));
        }
    }
}
