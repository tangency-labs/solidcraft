//! Delete Face: a fillet, a hole and a chamfer taken off, healed from the neighbouring planes.

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn volume(s: &mut Session, b: &str) -> f64 {
    run(s, "inspect.measure", json!({ "bodies": [b] }))["bodies"][0]["volume_mm3"].as_f64().unwrap_or(0.0)
}

#[test]
fn delete_a_fillet_face() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "B"}));
    run(&mut s, "solid.fillet", json!({"edges": [[40, 15, 20]], "radius": 5}));
    assert!(volume(&mut s, "B") < 24000.0 - 1.0);
    // A point on the fillet's surface: 45° round from its axis (35, ·, 15).
    let h = 5.0 * std::f64::consts::FRAC_1_SQRT_2;
    let r = run(&mut s, "face.delete", json!({"faces": [[35.0 + h, 15, 15.0 + h]]}));
    assert!(r["feature"].is_u64(), "{r}");
    assert!((volume(&mut s, "B") - 24000.0).abs() < 1e-3 * 24000.0, "{}", volume(&mut s, "B"));
    // Undo-able as a timeline feature, and named after its kind.
    let f = s.doc.features.last().unwrap();
    assert_eq!(f.kind.type_name(), "DeleteFaceFeature");
}

/// A selection point stays in the viewport's frame even when its component is active.
#[test]
fn delete_a_selected_fillet_on_a_moved_component() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Part"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "B"}));
    run(&mut s, "solid.fillet", json!({"edges": [[40, 15, 20]], "radius": 5}));
    let full = 40.0 * 30.0 * 20.0;
    // The round cuts the area outside a quarter circle from a 5 mm square along the 30 mm edge.
    let rounded = full - 30.0 * 25.0 * (1.0 - std::f64::consts::FRAC_PI_4);
    assert!((volume(&mut s, "B") - rounded).abs() < 1e-6);
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.ground", json!({"occurrence": "Part:1", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [0, 100, 0]}));

    let h = 5.0 * std::f64::consts::FRAC_1_SQRT_2;
    let point = [35.0 + h, 115.0, 15.0 + h];
    for active in ["root", "Part"] {
        run(&mut s, "component.activate", json!({"component": active}));
        run(&mut s, "select.set", json!({"items": [{"type": "face", "body": "B", "point": point}]}));
        let selected = json!({"items": &s.selection});
        let mut preview = selected.clone();
        preview["dry_run"] = true.into();
        let before = s.doc.features.len();
        run(&mut s, "selection.delete", preview);
        assert_eq!(s.doc.features.len(), before);
        run(&mut s, "selection.delete", selected);
        assert!((volume(&mut s, "B") - full).abs() < 1e-6, "{active}");
        run(&mut s, "edit.undo", json!({}));
        assert!((volume(&mut s, "B") - rounded).abs() < 1e-6, "{active}");
    }
}

/// A through hole picked in the Delete selection: both halves of its wall go, and the plate
/// closes up.
#[test]
fn delete_a_hole_through_the_selection() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 50, "width": 30, "height": 10, "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"base": [25, 15, -1], "radius": 4, "height": 12, "body_name": "Drill"}));
    run(&mut s, "solid.combine", json!({"target": "Plate", "tools": ["Drill"], "operation": "cut"}));
    let v = volume(&mut s, "Plate");
    assert!(v < 15000.0 - 100.0, "{v}");
    run(&mut s, "selection.delete", json!({"items": [{"type": "face", "body": "Plate", "index": 0, "point": [29, 15, 5]}]}));
    assert!((volume(&mut s, "Plate") - 15000.0).abs() < 1e-3 * 15000.0, "{}", volume(&mut s, "Plate"));
}

/// The volume rounds of radius 3 along concave edges of length `length` (to the sharp corners) add:
/// `(1 - pi/4) r^2` along each edge, less what `mitres` right-angled corners share, twice the
/// first moment `(5/6 - pi/4) r^3` of the section about its wall.
fn rounds_of_3(length: f64, mitres: f64) -> f64 {
    let quarter = std::f64::consts::FRAC_PI_4;
    (1.0 - quarter) * 9.0 * length - mitres * 2.0 * (5.0 / 6.0 - quarter) * 27.0
}

/// #38573: a block 120 x 74 x 22 with two pockets 40 x 54, one 20 deep and one 19, their floors
/// 1 mm apart, each with a round of 3 along its floor. Both rounds go in one step, as they do one
/// after the other: 120 x 74 x 22 - 40 x 54 x (20 + 19) = 111120. A foot of the deeper pocket's
/// corner was taken up to the other pocket's floor, the nearer plane on the same walls.
#[test]
fn the_floor_rounds_of_two_pockets_of_different_depth_come_off_together() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 120, "width": 74, "height": 22, "corner": [-60, -37, -2], "body_name": "Part"}));
    for (x, z) in [(-50.0, 0.0), (10.0, 1.0)] {
        run(&mut s, "solid.box", json!({"length": 40, "width": 54, "height": 21, "corner": [x, -27, z], "operation": "cut", "targets": ["Part"]}));
        let edges = [[x + 20.0, -27.0, z], [x + 20.0, 27.0, z], [x, 0.0, z], [x + 40.0, 0.0, z]];
        run(&mut s, "solid.fillet", json!({"edges": edges, "radius": 3, "body": "Part"}));
    }
    let sharp = 120.0 * 74.0 * 22.0 - 40.0 * 54.0 * 39.0;
    let before = volume(&mut s, "Part");
    assert!((before - sharp - 2.0 * rounds_of_3(188.0, 4.0)).abs() < 1e-6 * sharp, "{before}");
    // Halfway round each: 3 (1 - 1/sqrt 2) off the wall and off the floor.
    let h = 3.0 * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
    let picks: Vec<[f64; 3]> = [(-50.0, 0.0), (10.0, 1.0)]
        .into_iter()
        .flat_map(|(x, z)| [[x + 20.0, h - 27.0, z + h], [x + 20.0, 27.0 - h, z + h], [x + h, 0.0, z + h], [x + 40.0 - h, 0.0, z + h]])
        .collect();
    run(&mut s, "face.delete", json!({"faces": picks, "body": "Part"}));
    let v = volume(&mut s, "Part");
    assert!((v - sharp).abs() < 1e-6 * sharp, "{v}, want {sharp}");
}

/// A plate 140 x 120 x 3 with four walls 2 thick and 20 high that meet at a crossing, one of them
/// leaning 6 in 40 off square, and a round of 3 along each of the eight feet (#38574).
fn crossing_with_a_slanted_wall() -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 140, "width": 120, "height": 3, "corner": [-70, -60, -3], "body_name": "Part"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 2, "height": 20, "corner": [-50, -1, 0], "operation": "join", "targets": ["Part"]}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 40, "height": 20, "corner": [-1, -40, 0], "operation": "join", "targets": ["Part"]}));
    // From the origin to (6, 40), 1 to either side: (40, -6) / sqrt(6^2 + 40^2).
    let long = 1636f64.sqrt();
    let (nx, ny) = (40.0 / long, -6.0 / long);
    let outline = [[-nx, -ny], [6.0 - nx, 40.0 - ny], [6.0 + nx, 40.0 + ny], [nx, ny]];
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 0, "name": "Slant Sketch"}));
    run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 20, "operation": "join", "name": "Slant"}));
    let edges = [
        [25.0, 1.0, 0.0],
        [-25.0, 1.0, 0.0],
        [3.0 + nx, 20.0 + ny, 0.0],
        [3.0 - nx, 20.0 - ny, 0.0],
        [25.0, -1.0, 0.0],
        [-25.0, -1.0, 0.0],
        [1.0, -20.0, 0.0],
        [-1.0, -20.0, 0.0],
    ];
    run(&mut s, "solid.fillet", json!({"edges": edges, "radius": 3, "body": "Part"}));
    s
}

/// The crossing without its rounds: the plate 140 x 120 x 3, the long wall 100 x 2 x 20, the
/// square one 2 x 39 x 20 below it, and the slanted one, sqrt(1636) long and 2 wide, less its part
/// inside the long wall: its middle line reaches y = 1 after sqrt(1636) / 40.
fn sharp_crossing() -> f64 {
    let long = 1636f64.sqrt();
    50400.0 + 4000.0 + 1560.0 + 20.0 * 2.0 * (long - long / 40.0)
}

/// #38574: all eight rounds in one step leave the crossing as it is without them. The feet of the
/// rounds beside the slanted wall were taken to a corner of the walls across it, 2 mm away.
#[test]
fn the_floor_rounds_of_a_crossing_with_a_slanted_wall_come_off_together() {
    let mut s = crossing_with_a_slanted_wall();
    let picks = [
        [4.080806257598544, 4.184341296790646, 0.057600100410701405],
        [4.750285113872351, 3.417369094970643, 0.05712024905796165],
        [-3.667223590017315, 3.4726678610863706, 0.04671017079786477],
        [-2.891681184275883, 4.140306970104842, 0.04649690253515182],
        [-3.0938086839334744, -2.4028685805174455, 0.46047814955223565],
        [-2.4043715607464295, -3.0893225606201256, 0.45953353026551147],
        [3.0938086839334815, -2.4028685805174455, 0.46047814955223565],
        [2.4043715607464295, -3.0893225606201256, 0.4595335302655119],
    ];
    run(&mut s, "face.delete", json!({"faces": picks, "body": "Part"}));
    let (v, sharp) = (volume(&mut s, "Part"), sharp_crossing());
    assert!((v - sharp).abs() < 1e-7 * sharp, "{v}, want {sharp}");
}

/// #38574: the slanted wall's round on one side and the long wall's on its other side, in one
/// step, leave the six other rounds, the two beside the gaps run on to the walls. It came out
/// 0.107 too small. Below the long wall two pairs of rounds, 49 and 39 long, meet in a mitre each.
/// Above it each of the two left ends on the other wall, leaning by t = 6/40: a round 3 out from
/// its own wall ends t times that distance sooner (the long wall's, 50 - x0 at the wall) or later
/// (the slanted wall's, its length less s0), the first moment of the section.
#[test]
fn two_rounds_beside_a_slanted_wall_come_off_with_the_right_volume() {
    let mut s = crossing_with_a_slanted_wall();
    let picks = [[4.080806257598544, 4.184341296790646, 0.057600100410701405], [-3.667223590017315, 3.4726678610863706, 0.04671017079786477]];
    run(&mut s, "face.delete", json!({"faces": picks, "body": "Part"}));
    let (long, t) = (1636f64.sqrt(), 6.0 / 40.0);
    // The slanted wall's right side at y = 1, and its left side there, along the wall.
    let (x0, s0) = (long / 40.0 + t, long / 40.0 - t);
    let moment = (5.0 / 6.0 - std::f64::consts::FRAC_PI_4) * 27.0;
    let above = rounds_of_3(50.0 - x0, 0.0) - t * moment + rounds_of_3(long - s0, 0.0) + t * moment;
    let want = sharp_crossing() + 2.0 * rounds_of_3(88.0, 1.0) + above;
    let v = volume(&mut s, "Part");
    assert!((v - want).abs() < 1e-7 * want, "{v}, want {want}");
}

/// #38574: `delete-face-two-rounds-short-0.70.0.sc`, saved by the SolidCraft 0.70.0 release, is the
/// part above with the same two rounds taken off, 0.107 too small. Opened now, it shows as saved until
/// the rebuild ends, which says that the part came out differently. That shape cannot be kept beside
/// the design, which is said too, so the part then has the volume worked out above.
#[test]
fn two_rounds_0_70_0_took_off_too_small_say_so_and_are_right_when_rebuilt() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/delete-face-two-rounds-short-0.70.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path}));
    let (saved, want) = (58_042.883_418_794, 58_042.990_429_515);
    let is = |s: &mut Session, want: f64, when: &str| {
        let v = volume(s, "Part");
        assert!((v - want).abs() < 1e-7 * want, "{when}: {v}, want {want}");
    };
    is(&mut opened, saved, "shown as saved");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Part came out differently") && said.contains("its saved shape could not be kept"), "{said}");
    is(&mut opened, want, "rebuilt");
}

/// Two V notches across a block 40 x 20 x 20, one in its top and one in its side at x = 40, go in
/// one step: 16000. On the end faces they share, the tip of each notch has nowhere to go but the
/// line across it; it was taken to the block's corner between the two notched faces.
#[test]
fn two_notches_in_different_faces_come_off_together() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 20, "corner": [0, 0, 0], "body_name": "Part"}));
    // On XZ a sketch's second coordinate runs down: (x, -z).
    for (name, outline) in
        [("Top", [[7, -21], [7, -20], [10, -17], [13, -20], [13, -21]]), ("Side", [[41, -7], [40, -7], [37, -10], [40, -13], [41, -13]])]
    {
        run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": -1, "name": name}));
        run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": name, "distance": 22, "operation": "cut", "targets": ["Part"]}));
    }
    // Each notch takes a triangle 6 wide and 3 deep: 9 x 20.
    let notched = volume(&mut s, "Part");
    assert!((notched - (16000.0 - 360.0)).abs() < 1e-6, "{notched}");
    let picks = [[8.5, 10.0, 18.5], [11.5, 10.0, 18.5], [38.5, 10.0, 8.5], [38.5, 10.0, 11.5]];
    run(&mut s, "face.delete", json!({"faces": picks, "body": "Part"}));
    let v = volume(&mut s, "Part");
    assert!((v - 16000.0).abs() < 1e-6, "{v}");
    assert_eq!(faces(&s, "Part"), 6);
}

/// A face whose neighbours can't close the gap is refused, and the design is unchanged.
#[test]
fn a_box_face_cannot_be_deleted() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "B"}));
    let n = s.doc.features.len();
    let e = s.execute("face.delete", &json!({"faces": [[5, 5, 10]]})).unwrap_err().to_string();
    assert!(e.contains("Delete Face"), "{e}");
    assert_eq!(s.doc.features.len(), n);
}

/// Deleting the round on a cylinder's top edge gives the plain cylinder back: the cylinder's
/// side extends up to the top plane to close the gap (#14938).
#[test]
fn delete_a_round_on_a_cylinder_edge() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 20, "body_name": "Post"}));
    run(&mut s, "solid.fillet", json!({"edges": [[10, 0, 20]], "radius": 2}));
    let full = std::f64::consts::PI * 10.0 * 10.0 * 20.0;
    assert!(volume(&mut s, "Post") < full - 1.0);
    // A point on the round: 45° round its section circle, centred 8 mm out at height 18.
    let h = 2.0 * std::f64::consts::FRAC_1_SQRT_2;
    let r = run(&mut s, "face.delete", json!({"faces": [[8.0 + h, 0, 18.0 + h]]}));
    assert!(r["feature"].is_u64(), "{r}");
    assert!((volume(&mut s, "Post") - full).abs() < 1e-3 * full, "{} vs {full}", volume(&mut s, "Post"));
}

/// A deleted face whose stored name no longer finds a face (a design saved by an older version
/// names merged faces differently) is still deleted by the point it was picked at (#14206).
#[test]
fn a_deleted_face_with_a_stale_name_is_found_by_its_point() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "B"}));
    run(&mut s, "solid.fillet", json!({"edges": [[40, 15, 20]], "radius": 5}));
    let h = 5.0 * std::f64::consts::FRAC_1_SQRT_2;
    run(&mut s, "face.delete", json!({"faces": [[35.0 + h, 15, 15.0 + h]]}));
    assert!((volume(&mut s, "B") - 24000.0).abs() < 1e-3 * 24000.0);
    let id = s.doc.features.last().map(|f| f.id).unwrap_or_default();
    s.doc_mut().feature_mut(id).unwrap().face_names = vec!["F99:side:l9".to_string()];
    s.refresh();
    assert!((volume(&mut s, "B") - 24000.0).abs() < 1e-3 * 24000.0, "{}", volume(&mut s, "B"));
}

/// With a stale name, the point must hold exactly one face of the feature's body: on an edge two
/// faces hold it, and in the air none does, so nothing is deleted and the face is to be picked again.
#[test]
fn a_stale_name_deletes_nothing_when_the_point_holds_no_face_or_several() {
    for point in [[35.0, 15.0, 20.0], [20.0, 15.0, 60.0]] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "B"}));
        run(&mut s, "solid.fillet", json!({"edges": [[40, 15, 20]], "radius": 5}));
        let h = 5.0 * std::f64::consts::FRAC_1_SQRT_2;
        run(&mut s, "face.delete", json!({"faces": [[35.0 + h, 15, 15.0 + h]]}));
        let id = s.doc.features.last().map(|f| f.id).unwrap_or_default();
        let f = s.doc_mut().feature_mut(id).unwrap();
        f.face_names = vec!["F99:side:l9".to_string()];
        for (p, q) in f.kind.face_points_mut().into_iter().zip([point]) {
            *p = cad_values::Vec3::new(q[0], q[1], q[2]);
        }
        s.refresh();
        assert!(volume(&mut s, "B") < 24000.0 - 1.0, "{point:?}: the fillet stays");
    }
}

/// A 60 x 40 x 10 plate with a blind hole, r3 and 5 deep from the top at (30, 20), and a point on
/// the hole's wall. The wall alone leaves the floor with no edge, so the plain heal refuses it.
fn blind_hole() -> (Session, Value) {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"base": [30, 20, 5], "radius": 3, "height": 6, "body_name": "Drill"}));
    run(&mut s, "solid.combine", json!({"target": "Plate", "tools": ["Drill"], "operation": "cut"}));
    assert!(volume(&mut s, "Plate") < 24000.0 - 100.0);
    (s, json!([[33, 20, 7.5]]))
}

fn faces(s: &Session, body: &str) -> usize {
    s.model.state().body(body).map_or(0, |b| b.body.face_count())
}

/// The wall alone deletes the floor it closes in too: the plate heals whole, the model names the
/// face it added (no warning stays on the feature), and one undo puts the hole back.
#[test]
fn a_blind_holes_wall_alone_takes_its_floor_and_says_so() {
    let (mut s, wall) = blind_hole();
    let holed = volume(&mut s, "Plate");
    let r = run(&mut s, "face.delete", json!({"faces": wall, "body": "Plate"}));
    assert!((volume(&mut s, "Plate") - 24000.0).abs() < 1e-3 * 24000.0, "{}", volume(&mut s, "Plate"));
    assert_eq!(faces(&s, "Plate"), 6);
    let id = r["feature"].as_u64().unwrap();
    let grown = s.model.result(id).and_then(|r| r.state.grown_faces(id).cloned()).expect("the floor went too");
    assert_eq!((grown.body.as_str(), grown.faces.len()), ("Plate", 1));
    assert_eq!(grown.notice(), "Delete Face: also removed 1 face (the face closed in by the pick)");
    assert!(r.get("warning").is_none_or(Value::is_null), "no lasting warning on the feature: {r}");
    run(&mut s, "edit.undo", json!({}));
    assert!((volume(&mut s, "Plate") - holed).abs() < 1e-6 * holed, "one undo step");
}

/// A Delete Face saved before growth (no `grow` in its JSON) keeps the plain refusal, and an edit
/// that names no `grow` keeps it off.
#[test]
fn a_delete_face_saved_without_grow_stays_refused() {
    let (mut s, wall) = blind_hole();
    let plain = s.execute("face.delete", &json!({"faces": wall, "body": "Plate", "grow": false})).unwrap_err().to_string();
    run(&mut s, "face.delete", json!({"faces": wall, "body": "Plate"}));
    let id = s.doc.features.last().map(|f| f.id).unwrap_or_default();
    let f = s.doc_mut().feature_mut(id).unwrap();
    let mut saved = serde_json::to_value(&f.kind).unwrap();
    assert_eq!(saved["grow"], json!(true), "{saved}");
    saved.as_object_mut().unwrap().remove("grow");
    f.kind = serde_json::from_value(saved).unwrap();
    s.refresh();
    let error = s.model.result(id).and_then(|r| r.error.clone()).unwrap_or_default();
    assert!(!error.is_empty() && plain.contains(&error), "{error} / {plain}");
    assert!(s.model.result(id).is_some_and(|r| r.state.grown_faces(id).is_none()));
    let edit = json!({"feature": id, "command": "face.delete", "params": {"faces": wall, "body": "Plate"}});
    assert!(s.execute("timeline.redefine", &edit).is_err(), "an edit keeps growth off");
    assert!(matches!(s.doc.feature(id).map(|f| &f.kind), Some(solidcraft_doc::FeatureKind::DeleteFace { grow: false, .. })));
}

/// The Delete key on the wall grows the same way, and its reply carries the note.
#[test]
fn deleting_a_blind_holes_wall_from_the_selection_takes_its_floor() {
    let (mut s, _) = blind_hole();
    let r = run(&mut s, "selection.delete", json!({"items": [{"type": "face", "body": "Plate", "index": 0, "point": [33, 20, 7.5]}]}));
    assert!((volume(&mut s, "Plate") - 24000.0).abs() < 1e-3 * 24000.0, "{}", volume(&mut s, "Plate"));
    assert_eq!(r["warnings"], json!(["Delete Face: also removed 1 face (the face closed in by the pick)"]), "{r}");
}

/// A 10 mm box whose top a STEP file holds as two triangles on one plane, as exporters that
/// triangulate faces write it: a pick on one triangle takes the other too (the rest of its
/// surface), and the whole top cannot close between parallel sides. The refusal names the triangle
/// the pick took, so the plane beside the picked one is seen to go with it.
#[test]
fn a_refused_pick_names_the_face_it_took_on_the_same_surface() {
    let path = std::env::temp_dir().join(format!("solidcraft-delete-face-triangles-{}.step", std::process::id()));
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "B"}));
    run(&mut s, "solid.split_face", json!({"faces": [[7, 3, 10]], "plane": {"origin": [5, 5, 0], "normal": [1, -1, 0]}}));
    run(&mut s, "file.export_step", json!({"path": path.to_string_lossy(), "bodies": ["B"]}));
    let mut s = crate::session();
    run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}));
    let _ = std::fs::remove_file(&path);
    // A cube's 6 faces, 12 edges and 8 corners, and the diagonal: one face and one edge more.
    let counts = s.model.state().body("B").map(|b| (b.body.face_count(), b.body.edge_count(), b.body.vertex_count(), b.body.shell_count()));
    assert_eq!(counts, Some((7, 13, 8, 1)));
    // The triangle off the pick, (0, 0), (10, 10), (0, 10): its centroid is (10/3, 20/3, 10).
    let listed = run(&mut s, "model.faces", json!({"body": "B"}));
    let near = |f: &Value| (0..3).map(|k| f["centroid"][k].as_f64().unwrap_or(f64::NAN) - [10.0 / 3.0, 20.0 / 3.0, 10.0][k]).all(|d| d.abs() < 1e-6);
    let others: Vec<u64> = listed["faces"].as_array().unwrap().iter().filter(|f| near(f)).filter_map(|f| f["index"].as_u64()).collect();
    let [other] = others[..] else { panic!("one face at the other triangle's centroid: {listed}") };
    let n = s.doc.features.len();
    for grow in [true, false] {
        let e = s.execute("face.delete", &json!({"faces": [[7, 3, 10]], "body": "B", "grow": grow})).unwrap_err().to_string();
        assert!(e.contains("cannot close: no neighbouring plane extends across it"), "grow {grow}: {e}");
        assert!(
            e.ends_with(&format!("(the pick also takes face {} (index {other}), which joins it on the same surface)", other + 1)),
            "grow {grow}: {e}"
        );
    }
    // Both triangles picked: the pick took nothing on its own, so the refusal stays as it was.
    let both = json!({"faces": [[7, 3, 10], [10.0 / 3.0, 20.0 / 3.0, 10]], "body": "B"});
    let e = s.execute("face.delete", &both).unwrap_err().to_string();
    assert!(e.contains("cannot close: no neighbouring plane extends across it") && !e.contains("the pick also takes"), "{e}");
    assert_eq!(s.doc.features.len(), n);
}

/// #32212: a 40 × 40 × 10 block with its +X and +Y sides split at half height; the upper +X
/// piece deleted with heal on. The +X side is one face of 400 mm² again, and the +Y side is as
/// it was: two pieces of 200 mm² divided at z = 5 (they were 300 and 100, the split line's end
/// at the shared corner moved up to z = 10). With all four sides split the other three keep
/// their pieces too. The body is the block: 16000 mm³, 4800 mm².
#[test]
fn deleting_one_piece_of_a_split_face_leaves_the_neighbours_split_lines_where_they_are() {
    for sides in [vec![[20, 0, 5], [0, 20, 5]], vec![[20, 0, 5], [0, 20, 5], [-20, 0, 5], [0, -20, 5]]] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "center": [0, 0, 5], "body_name": "Block"}));
        run(&mut s, "solid.split_face", json!({"body": "Block", "faces": sides, "plane": {"origin": [0, 0, 5], "normal": [0, 0, 1]}}));
        let split = faces(&s, "Block");
        run(&mut s, "face.delete", json!({"body": "Block", "faces": [[20, 0, 7.5]], "heal": true}));
        assert_eq!(faces(&s, "Block"), split - 1, "{sides:?}");
        assert!((volume(&mut s, "Block") - 16000.0).abs() < 1e-6, "{sides:?}");
        let listed = run(&mut s, "model.faces", json!({"body": "Block"}));
        let listed = listed["faces"].as_array().cloned().unwrap_or_default();
        let num = |f: &Value, key: &str, k: usize| f[key][k].as_f64().unwrap_or(f64::NAN);
        // The faces whose centroid is at `at`, by their areas.
        let areas = |at: [f64; 3]| -> Vec<f64> {
            listed.iter().filter(|f| (0..3).all(|k| (num(f, "centroid", k) - at[k]).abs() < 1e-6)).filter_map(|f| f["area"].as_f64()).collect()
        };
        let one = |at: [f64; 3], area: f64| {
            let found = areas(at);
            assert!(found.len() == 1 && (found[0] - area).abs() < 1e-6, "{sides:?}: at {at:?} {found:?}, want {area}: {listed:?}");
        };
        one([20.0, 0.0, 5.0], 400.0);
        for side in sides.iter().skip(1) {
            let (x, y) = (f64::from(side[0]), f64::from(side[1]));
            one([x, y, 2.5], 200.0);
            one([x, y, 7.5], 200.0);
        }
        let total: f64 = listed.iter().filter_map(|f| f["area"].as_f64()).sum();
        assert!((total - 4800.0).abs() < 1e-6, "{sides:?}: {total}");
    }
}

/// `delete-face-split-piece-0.64.0.sc` was saved by the SolidCraft 0.64.0 release CLI from the
/// two-sides script above (#32212), when the heal slanted the +Y side's split line: its pieces
/// 300 and 100 mm². Opened now, the rebuild says the block came out differently and keeps it as
/// saved; Undo shows it rebuilt, the +Y pieces 200 mm² each.
#[test]
fn a_split_piece_deleted_by_0_64_0_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/delete-face-split-piece-0.64.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path}));
    // The areas of the +Y side's pieces, smallest first.
    let y_pieces = |s: &mut Session| {
        let listed = run(s, "model.faces", json!({"body": "Block"}));
        let mut areas: Vec<f64> = listed["faces"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|f| (f["centroid"][1].as_f64().unwrap_or(f64::NAN) - 20.0).abs() < 1e-6)
            .filter_map(|f| f["area"].as_f64())
            .collect();
        areas.sort_by(f64::total_cmp);
        areas
    };
    let near = |got: &[f64], want: [f64; 2]| got.len() == 2 && got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6);
    let saved = y_pieces(&mut opened);
    assert!(near(&saved, [100.0, 300.0]), "shown as 0.64.0 saved it at first: {saved:?}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Block came out differently"), "{said}");
    let kept = y_pieces(&mut opened);
    assert!(near(&kept, [100.0, 300.0]), "kept as saved: {kept:?}");
    run(&mut opened, "edit.undo", json!({}));
    let rebuilt = y_pieces(&mut opened);
    assert!(near(&rebuilt, [200.0, 200.0]), "{rebuilt:?}");
}

/// #34472: a 100 × 10 × 60 box joined with a 10 mm tab whose sides sit 1.871e-5 mm inside the box's
/// sides (as an imported part's do), so the joined faces meet within their tolerance, not exactly;
/// a mitre split leaves a 0.6 mm strip of the tab's R10 corner. Deleting the strip heals: the tab's
/// slanted side and the mitre plane extend to their sharp corner. The strip's face goes and nothing
/// else (one face fewer, no cylinder left), the body stays closed, and it grows by the strip's
/// section times the tab's 10 mm thickness. In the section (x, z): the arc's centre (60, 10), radius
/// 10, from T = (51.339746, 15) on the slanted side (through (36.904746, −10.00142)) to U where the
/// mitre (through (51.657752, 15.514244), normal (0.76903, 0.63922)) cuts the circle, U = (51.657752,
/// 15.514244); the sides meet at P = (51.645302, 15.529223). The section is triangle T P U, 0.0055827
/// mm², less the circle's segment on chord T U (angle 0.060472 rad), 0.0018425 mm²: 0.0037402 mm²,
/// so 0.037402 mm³. With the tab's sides on the box's sides this healed before; here the heal's
/// new edges from the joined corners took the record's tolerance alone, off by the gap, and their
/// pcurves were refused ("the neighbouring faces do not close the gap").
#[test]
fn a_strip_between_faces_joined_within_their_tolerance_heals() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [0, 95, -60], "length": 100, "width": 10, "height": 60, "body_name": "Angled", "name": "Box"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 104.99998129, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Tab"}));
    run(&mut s, "sketch.line", json!({"points": [[70.0, 10.0], [70, -10], [36.904746, -10.00142], [51.339746, 15.0]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [60.0, 10.0], "start": [70.0, 10.0], "end": [51.339746, 15.0]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Tab", "distance": 10, "body_name": "Tab", "name": "Tab"}));
    run(&mut s, "solid.combine", json!({"target": "Angled", "tools": ["Tab"], "operation": "join"}));
    let mitre = json!({"origin": [51.657752, 100, 15.514244], "normal": [0.76903, 0, 0.63922]});
    run(&mut s, "solid.split_body", json!({"body": "Angled", "plane": mitre, "keep_name_at": [20, 100, -30]}));
    let cylinders = |s: &mut Session| {
        let listed = run(s, "model.faces", json!({"body": "Angled"}));
        listed["faces"].as_array().into_iter().flatten().filter(|f| f["surface_type"] == "cylinder").count()
    };
    assert_eq!(cylinders(&mut s), 1, "the strip of the tab's corner");
    let (split, before) = (faces(&s, "Angled"), volume(&mut s, "Angled"));
    run(&mut s, "face.delete", json!({"faces": [[51.494861, 100, 15.259526]], "body": "Angled", "heal": true}));
    assert_eq!(faces(&s, "Angled"), split - 1);
    assert_eq!(cylinders(&mut s), 0, "the strip went");
    let measured = run(&mut s, "inspect.measure", json!({"bodies": ["Angled"]}));
    assert_eq!(measured["bodies"][0]["closed"], json!(true), "{measured}");
    let grown = volume(&mut s, "Angled") - before;
    assert!((grown - 0.037402).abs() < 1e-4, "{grown}");
}

#[test]
fn a_pick_that_heals_alone_adds_no_faces() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 50, "width": 30, "height": 10, "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"base": [25, 15, -1], "radius": 4, "height": 12, "body_name": "Drill"}));
    run(&mut s, "solid.combine", json!({"target": "Plate", "tools": ["Drill"], "operation": "cut"}));
    let r = run(&mut s, "face.delete", json!({"faces": [[29, 15, 5]], "body": "Plate"}));
    assert!((volume(&mut s, "Plate") - 15000.0).abs() < 1e-3 * 15000.0);
    assert!(r.get("warning").is_none_or(Value::is_null), "{r}");
    let id = r["feature"].as_u64().unwrap();
    assert!(s.model.result(id).is_some_and(|r| r.state.grown_faces(id).is_none()));
}
