//! Faces by name: `model.faces` lists a point on each face (and a cylinder's axis and radius), and
//! the commands that take a face as a point take the name `model.faces` lists instead.

use cad_geom::det::DetMath;
use std::f64::consts::PI;

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn volume(s: &mut Session, b: &str) -> f64 {
    run(s, "inspect.measure", json!({ "bodies": [b] }))["bodies"][0]["volume_mm3"].as_f64().unwrap_or(f64::NAN)
}

fn vec(v: &Value) -> Vec3 {
    Vec3::new(v[0].as_f64().unwrap_or(f64::NAN), v[1].as_f64().unwrap_or(f64::NAN), v[2].as_f64().unwrap_or(f64::NAN))
}

#[test]
fn a_blend_moving_across_join_keeps_the_named_rim_on_the_consumed_tool() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length":30,"width":20,"height":10,"body_name":"Plate"}));
    run(&mut s, "solid.cylinder", json!({"base":[10,10,10],"radius":4,"height":5,"body_name":"Peg","operation":"new"}));
    run(&mut s, "solid.combine", json!({"target":"Plate","tools":["Peg"],"operation":"join"}));
    run(&mut s, "solid.chamfer", json!({"body":"Plate","edges":[[6,10,15]],"distance":1,"name":"Bevel"}));
    let rim = s.doc.features[3].edge_names.clone();
    let original = volume(&mut s, "Plate");
    for position in [2, 3] {
        run(&mut s, "timeline.reorder", json!({"feature":"Bevel","position":position}));
        assert_eq!(s.doc.features[position].edge_names, rim);
        assert!((volume(&mut s, "Plate") - original).abs() < 1e-6);
    }
    assert!(s.execute("timeline.reorder", &json!({"feature":"Bevel","position":1})).is_err());
    // A history marker before the blend (which skips it) or between it and the Join changes
    // nothing, and stays where it was.
    for marker in [2, 3] {
        run(&mut s, "timeline.roll_to", json!({"position": marker}));
        for position in [2, 3] {
            run(&mut s, "timeline.reorder", json!({"feature":"Bevel","position":position}));
            assert_eq!(s.doc.marker, Some(marker));
            assert_eq!(s.doc.features[position].edge_names, rim, "marker {marker}, position {position}");
        }
        run(&mut s, "timeline.roll_to", json!({"position": "end"}));
        assert!((volume(&mut s, "Plate") - original).abs() < 1e-6, "marker {marker}");
    }
}

/// A `l` x `w` x `h` plate with a through hole of radius 5 in the middle.
fn plate_with_hole(s: &mut Session, l: f64, w: f64, h: f64) {
    run(s, "solid.box", json!({"length": l, "width": w, "height": h, "body_name": "Plate"}));
    run(s, "solid.cylinder", json!({"base": [l / 2.0, w / 2.0, -1], "radius": 5, "height": h + 2.0, "body_name": "Drill"}));
    run(s, "solid.combine", json!({"target": "Plate", "tools": ["Drill"], "operation": "cut"}));
}

fn faces(s: &mut Session, body: &str) -> Vec<Value> {
    run(s, "model.faces", json!({ "body": body }))["faces"].as_array().cloned().unwrap_or_default()
}

/// The name of the face looking up (+z), and the names of the hole's walls (the cylindrical faces).
fn top_and_hole_names(s: &mut Session) -> (String, Vec<String>) {
    let all = faces(s, "Plate");
    let name = |f: &Value| f["name"].as_str().unwrap_or_default().to_string();
    let top = all.iter().find(|f| f["plane_normal"][2].as_f64().is_some_and(|z| z > 0.99)).map(name).unwrap_or_default();
    (top, all.iter().filter(|f| f.get("cylinder").is_some()).map(name).collect())
}

/// A 60 x 40 x 10 plate with a hole of radius 5: its top face is a rectangle with a hole in it,
/// whose centroid (the plate's middle, (30, 20, 10)) is in the hole; the hole's wall is one
/// whole cylinder (SMLib's, closed on its seam), whose centroid is on its axis, halfway up.
#[test]
fn model_faces_gives_a_point_on_each_face_and_the_hole_axis_and_radius() {
    let mut s = crate::session();
    plate_with_hole(&mut s, 60.0, 40.0, 10.0);
    let all = faces(&mut s, "Plate");
    let st = s.model.state();
    let body = st.body("Plate").unwrap();
    for f in &all {
        let (at, index) = (vec(&f["point"]), f["index"].as_u64().unwrap() as usize);
        let (distance, nearest) = solidcraft_doc::appearance::nearest_face(body, at).unwrap();
        assert_eq!(nearest, index, "a pick at the point finds the face: {f}");
        match f.get("cylinder") {
            // On the cylinder itself, not only on its facets (which lie inside it).
            Some(c) => {
                let radial = (at.x - 30.0).det_hypot(at.y - 20.0);
                assert!((radial - 5.0).abs() < 1e-9 && at.z > 0.0 && at.z < 10.0, "{at:?}");
                // The centroid of a whole cylinder's wall is on its axis, not on the wall.
                let centroid = vec(&f["centroid"]);
                let inside = (centroid.x - 30.0).det_hypot(centroid.y - 20.0);
                assert!(inside < 1e-9 && (centroid.z - 5.0).abs() < 1e-9, "the centroid of the hole's wall is on its axis: {centroid:?}");
                // The hole's axis: the line through (30, 20) along z, its radius 5.
                let (origin, axis) = (vec(&c["origin"]), vec(&c["axis"]));
                assert!((origin.x - 30.0).abs() < 1e-9 && (origin.y - 20.0).abs() < 1e-9, "{origin:?}");
                assert!((axis.z.abs() - 1.0).abs() < 1e-9 && axis.x.abs() < 1e-9 && axis.y.abs() < 1e-9, "{axis:?}");
                assert!((c["radius"].as_f64().unwrap_or(f64::NAN) - 5.0).abs() < 1e-9, "{c}");
            }
            None => assert!(distance < 1e-9, "the point lies on the face: {distance} {f}"),
        }
    }
    // The hole's wall, whole: 2π·5·10 = 314.16 mm² (the facets of its halves add up to a little less).
    let wall: f64 = all.iter().filter(|f| f.get("cylinder").is_some()).filter_map(|f| f["area"].as_f64()).sum();
    assert!((wall - 2.0 * PI * 5.0 * 10.0).abs() < 0.02 * 2.0 * PI * 5.0 * 10.0, "{wall}");
    // The top face is the rectangle less the hole; its centroid is in the hole, its point is not.
    let top = all.iter().find(|f| f["plane_normal"][2].as_f64().is_some_and(|z| z > 0.99)).unwrap();
    let (centroid, at) = (vec(&top["centroid"]), vec(&top["point"]));
    assert!((centroid.x - 30.0).det_hypot(centroid.y - 20.0) < 1e-6, "{centroid:?}");
    assert!(
        (at.x - 30.0).det_hypot(at.y - 20.0) > 5.0 && (0.0..=60.0).contains(&at.x) && (0.0..=40.0).contains(&at.y) && (at.z - 10.0).abs() < 1e-9,
        "{at:?}"
    );
}

#[test]
fn delete_face_takes_the_faces_of_the_hole_by_name() {
    let mut s = crate::session();
    plate_with_hole(&mut s, 60.0, 40.0, 10.0);
    // The hole takes π·5²·10 = 785.4 mm³ out of the 24000.
    assert!((volume(&mut s, "Plate") - (24000.0 - 25.0 * PI * 10.0)).abs() < 1.0, "{}", volume(&mut s, "Plate"));
    let (_, walls) = top_and_hole_names(&mut s);
    assert!(!walls.is_empty());
    let r = run(&mut s, "face.delete", json!({"faces": walls, "body": "Plate"}));
    assert!(r["feature"].is_u64(), "{r}");
    assert!((volume(&mut s, "Plate") - 24000.0).abs() < 24.0, "the plate closes up: {}", volume(&mut s, "Plate"));
    // The feature keeps the faces' names, as it does for faces picked by a point.
    assert_eq!(s.doc.features.last().map(|f| f.face_names.clone()), Some(walls));
}

/// A saved point-only pick predates face-name capture. Rebuilding it still finds the same cap.
#[test]
fn a_saved_delete_face_point_rebuilds_on_the_exact_cap() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 9, "body_name": "Part"}));
    run(&mut s, "face.delete", json!({"body": "Part", "faces": [[1, 0, 9]], "heal": false}));
    let mut saved = (*s.doc).clone();
    saved.features.last_mut().unwrap().face_names.clear();
    let doc = solidcraft_doc::Document::from_json(&saved.to_json()).unwrap();
    let mut reopened = crate::session_new(doc);
    assert!(reopened.model.results.iter().all(|r| r.error.is_none()), "{:?}", reopened.model.results);
    let all = faces(&mut reopened, "Part");
    assert_eq!(all.len(), 2, "{all:?}");
    assert!(all.iter().all(|f| !f["point"].is_null()), "{all:?}");
    assert!(all.iter().all(|f| f["centroid"][2].as_f64().unwrap() < 9.0), "the top cap stays deleted: {all:?}");
}

#[test]
fn convert_to_sheet_metal_takes_the_plates_face_by_name() {
    // A 100 x 60 x 2.5 plate with a hole in the middle: the centroid of its large face is in the
    // hole, where no point of the face is.
    let mut s = crate::session();
    plate_with_hole(&mut s, 100.0, 60.0, 2.5);
    let (top, _) = top_and_hole_names(&mut s);
    run(&mut s, "sheet.convert", json!({"body": "Plate", "face": top}));
    let flat = run(&mut s, "sheet.flat_pattern", json!({}));
    for (i, want) in [100.0, 60.0, 2.5].into_iter().enumerate() {
        assert!((flat["flat_size_mm"][i].as_f64().unwrap_or(f64::NAN) - want).abs() < 1e-6, "{flat}");
    }
    assert_eq!(flat["cutouts"].as_array().map(Vec::len), Some(1), "{flat}");
    // The hole is 10 across (its outline is a polygon on the circle, a little less across).
    let hole = flat["cutouts"][0].as_array().cloned().unwrap_or_default();
    for k in 0..2 {
        let at: Vec<f64> = hole.iter().filter_map(|p| p[k].as_f64()).collect();
        let span = at.iter().cloned().fold(f64::MIN, f64::max) - at.iter().cloned().fold(f64::MAX, f64::min);
        assert!(span > 9.8 && span < 10.0 + 1e-6, "{span}");
    }
    // The plate is still 100 x 60 x 2.5 less the hole, which is round: 15000 - π·5²·2.5 =
    // 14803.65 mm³, within the measure's accuracy (SMLib's mass properties come within 2e-7 of
    // a closed form).
    let (v, round) = (volume(&mut s, "Plate"), 15000.0 - 25.0 * PI * 2.5);
    assert!((v - round).abs() < 2e-7 * round, "{v} vs {round}");
}

/// Shell, draft and offset face share the parser of Delete Face.
#[test]
fn shell_takes_the_face_to_open_by_name() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 30, "body_name": "Tray"}));
    let all = faces(&mut s, "Tray");
    let top = all.iter().find(|f| f["plane_normal"][2].as_f64().is_some_and(|z| z > 0.99)).unwrap();
    run(&mut s, "solid.shell", json!({"faces": [top["name"]], "thickness": 2}));
    // 100 x 60 x 30 less the cavity 96 x 56 x 28 (open at the top, floor and walls 2 thick).
    assert!((volume(&mut s, "Tray") - (100.0 * 60.0 * 30.0 - 96.0 * 56.0 * 28.0)).abs() < 1e-6, "{}", volume(&mut s, "Tray"));
}

#[test]
fn split_face_takes_the_face_to_split_by_name() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 30, "body_name": "Tray"}));
    let all = faces(&mut s, "Tray");
    let top = all.iter().find(|f| f["plane_normal"][2].as_f64().is_some_and(|z| z > 0.99)).unwrap();
    run(&mut s, "solid.split_face", json!({"faces": [top["name"]], "body": "Tray", "plane": {"origin": [0, 20, 0], "normal": [0, 1, 0]}}));
    // The top is cut at y = 20 into 100 x 20 and 100 x 40.
    let mut areas: Vec<f64> =
        faces(&mut s, "Tray").iter().filter(|f| f["plane_normal"][2].as_f64().is_some_and(|z| z > 0.99)).filter_map(|f| f["area"].as_f64()).collect();
    areas.sort_by(f64::total_cmp);
    assert!(areas.len() == 2 && (areas[0] - 2000.0).abs() < 1e-6 && (areas[1] - 4000.0).abs() < 1e-6, "{areas:?}");
}

#[test]
fn a_name_that_finds_no_face_is_refused_and_the_design_is_unchanged() {
    let mut s = crate::session();
    plate_with_hole(&mut s, 60.0, 40.0, 10.0);
    let (_, walls) = top_and_hole_names(&mut s);
    let n = s.doc.features.len();
    let mut refused = |p: Value| s.execute("face.delete", &p).unwrap_err().to_string();
    assert!(refused(json!({"faces": ["F99:top"]})).contains("no face is named `F99:top`"));
    assert!(refused(json!({"faces": [walls[0].clone()], "body": "Nope"})).contains("no body `Nope`"));
    assert!(refused(json!({"faces": [""]})).contains("1…512"));
    assert!(refused(json!({"faces": ["x".repeat(513)]})).contains("1…512"));
    assert!(refused(json!({"faces": [true]})).contains("or its name"));
    assert_eq!(s.doc.features.len(), n);
}

/// A 30 x 20 x 10 block with a hole of radius 3 in a component, moved 50 mm along x: `model.faces`
/// speaks the world, and a name finds its face where the component is shown.
#[test]
fn names_find_the_faces_of_a_moved_component() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 30, "width": 20, "height": 10, "body_name": "Block"}));
    run(&mut s, "solid.cylinder", json!({"base": [15, 10, -1], "radius": 3, "height": 12, "operation": "cut"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [50, 0, 0]}));
    let all = faces(&mut s, "Block");
    let top = all.iter().find(|f| f["plane_normal"][2].as_f64().is_some_and(|z| z > 0.99)).unwrap();
    assert!(vec(&top["point"]).x > 50.0, "{top}");
    let walls: Vec<Value> = all.iter().filter(|f| f.get("cylinder").is_some()).map(|f| f["name"].clone()).collect();
    assert!(!walls.is_empty());
    let v = volume(&mut s, "Block");
    assert!((v - (6000.0 - 9.0 * PI * 10.0)).abs() < 1.0, "{v}");
    // Delete Face takes world points, Shell the points in the component's frame: either way the name finds the face.
    run(&mut s, "face.delete", json!({"faces": walls, "body": "Block"}));
    assert!((volume(&mut s, "Block") - 6000.0).abs() < 6.0, "{}", volume(&mut s, "Block"));
    run(&mut s, "solid.shell", json!({"faces": [top["name"]], "thickness": 2, "body": "Block"}));
    // 30 x 20 x 10 less the cavity 26 x 16 x 8.
    assert!((volume(&mut s, "Block") - (6000.0 - 26.0 * 16.0 * 8.0)).abs() < 1e-6, "{}", volume(&mut s, "Block"));
}

fn top_name(all: &[Value]) -> Value {
    all.iter().find(|f| f["plane_normal"][2].as_f64().is_some_and(|z| z > 0.99)).map(|f| f["name"].clone()).unwrap_or(Value::Null)
}

#[test]
fn offset_face_takes_the_face_by_name() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 30, "body_name": "Tray"}));
    let top = top_name(&faces(&mut s, "Tray"));
    run(&mut s, "solid.offset_face", json!({"faces": [top], "distance": 5, "body": "Tray"}));
    // The top moves out 5 mm: 100 x 60 x 35.
    assert!((volume(&mut s, "Tray") - 100.0 * 60.0 * 35.0).abs() < 1e-6, "{}", volume(&mut s, "Tray"));
}

/// A cylinder of radius 10 and height 20 has one side face (SMLib's, closed on its seam), which
/// `model.faces` describes (its axis and radius); drafting it 5 degrees from the base plane makes
/// a frustum of radius 10 at the base and 10 - 20 tan 5 degrees at the top.
#[test]
fn draft_takes_a_cylinders_side_by_name() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 20, "body_name": "Pin"}));
    let all = faces(&mut s, "Pin");
    let sides: Vec<&Value> = all.iter().filter(|f| f.get("cylinder").is_some()).collect();
    assert_eq!(sides.len(), 1, "one side: {all:?}");
    for side in &sides {
        assert!((side["cylinder"]["radius"].as_f64().unwrap_or(f64::NAN) - 10.0).abs() < 1e-9, "{side}");
    }
    let names: Vec<Value> = sides.iter().map(|f| f["name"].clone()).collect();
    run(&mut s, "solid.draft", json!({"faces": names, "angle": "5 deg", "neutral": "XY", "body": "Pin"}));
    let small = 10.0 - 20.0 * 5f64.to_radians().det_tan();
    let want = PI * 20.0 / 3.0 * (100.0 + 10.0 * small + small * small);
    assert!((volume(&mut s, "Pin") - want).abs() < 1e-3 * want, "{} vs {want}", volume(&mut s, "Pin"));
}

/// Replace Face takes the faces to replace by name; for a target on another body, the `point`
/// `model.faces` gives picks that body's face.
#[test]
fn replace_face_takes_the_face_by_name() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 15, "corner": [20, 0, 0], "body_name": "B"}));
    let (top_a, top_b) = (top_name(&faces(&mut s, "A")), top_name(&faces(&mut s, "B")));
    let on_b = faces(&mut s, "B").into_iter().find(|f| f["name"] == top_b).map(|f| f["point"].clone());
    run(&mut s, "solid.replace_face", json!({"faces": [top_a], "target_face": on_b, "body": "A"}));
    // A's top moves up to B's, 15 high: 10 x 10 x 15.
    assert!((volume(&mut s, "A") - 1500.0).abs() < 1e-6, "{}", volume(&mut s, "A"));
}

/// A face name on two bodies, each with one such face (two bodies one extrude made, the pieces of
/// a split body), is not a split face: a hole placed on one of them gives no warning (#10699).
#[test]
fn a_face_name_on_two_bodies_is_no_split_face() {
    let said = |s: &Session, feature: &str| {
        let r = s.model.result(s.doc.find_feature(feature).unwrap().id).unwrap();
        format!("{}{}", r.error.clone().unwrap_or_default(), r.warning.clone().unwrap_or_default())
    };
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [14, 0], "p1": [24, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "operation": "new"}));
    run(&mut s, "solid.hole", json!({"position": [5, 5, 10], "diameter": 5, "depth": 5, "name": "Hole1"}));
    assert_eq!(said(&s, "Hole1"), "");
    assert!((volume(&mut s, "Body1") - (1000.0 - PI * 2.5 * 2.5 * 5.0)).abs() < 0.1);
    assert!((volume(&mut s, "Body2") - 1000.0).abs() < 1e-6);
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10}));
    run(&mut s, "solid.split_body", json!({"body": "Body1", "plane": {"origin": [20, 0, 0], "normal": [1, 0, 0]}}));
    run(&mut s, "solid.hole", json!({"position": [30, 10, 10], "diameter": 5, "name": "Hole1", "targets": ["Body1"]}));
    assert_eq!(said(&s, "Hole1"), "");
}

/// A plate with a round wall on each long side, and a tall tab with a curved notch joined to its
/// far end, 12 mm from those walls: this join reports no history, and the bigger body meshes the
/// walls differently. Returns the plate's and the tab's feature ids.
fn plate_and_notched_tab(s: &mut Session) -> (Option<u64>, Option<u64>) {
    let reach = 57.0_f64.sqrt(); // Where a circle of radius 11 meets y = ±8.
    run(s, "sketch.create", json!({"plane": "XY"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [-20, -8], "p1": [20, 8]}));
    run(s, "sketch.arc.three_point", json!({"start": [-reach, 8], "end": [reach, 8], "through": [0, 11]}));
    run(s, "sketch.arc.three_point", json!({"start": [-reach, -8], "end": [reach, -8], "through": [0, -11]}));
    run(s, "sketch.finish", json!({}));
    let plate = run(s, "solid.extrude", json!({"distance": 10, "name": "Plate"}))["feature"].as_u64();
    run(s, "sketch.create", json!({"plane": {"face": [20, 0, 5]}, "project_edges": false}));
    run(s, "sketch.line", json!({"points": [[-8, -5], [8, -5], [8, 23], [-8, 23], [-8, -5]]}));
    run(s, "sketch.circle.center", json!({"center": [0, 23], "radius": 8.0667}));
    run(s, "sketch.finish", json!({}));
    let tab =
        run(s, "solid.extrude", json!({"distance": 10, "operation": "join", "name": "Tab", "profiles": [{"point": [0, -3]}]}))["feature"].as_u64();
    (plate, tab)
}

/// The round walls stay the plate's whole, and an edge picked on one stores no trace of the tab.
#[test]
fn a_join_that_makes_the_body_bigger_leaves_round_walls_it_never_touched_alone() {
    let mut s = crate::session();
    let (plate, tab) = plate_and_notched_tab(&mut s);
    let tab_name = format!("F{}", tab.unwrap_or_default());
    let made_by = |face: &Value| face["name"].as_str().and_then(solidcraft_doc::persistent_name::made_by);
    let all = faces(&mut s, "Body1");
    let round: Vec<&Value> = all.iter().filter(|f| f.get("plane_normal").is_none_or(Value::is_null)).collect();
    let walls: Vec<&&Value> = round.iter().filter(|f| vec(&f["point"]).x < 15.0).collect();
    assert_eq!(walls.len(), 2, "{all:?}");
    for wall in walls {
        assert_eq!(made_by(wall), plate, "{wall}");
        assert!(wall["name"].as_str().is_some_and(|name| !name.contains(&tab_name)), "{wall}");
    }
    assert!(round.iter().filter(|f| vec(&f["point"]).x > 20.0).all(|notch| made_by(notch) == tab), "{all:?}");

    let volume_before = volume(&mut s, "Body1");
    run(&mut s, "solid.fillet", json!({"edges": [[0, -11, 10]], "radius": 1, "name": "Round"}));
    assert!(volume(&mut s, "Body1") < volume_before);
    let filleted = volume(&mut s, "Body1");
    let filleted_faces = faces(&mut s, "Body1");
    let round_id = s.doc.features.iter().position(|f| f.name == "Round").unwrap();
    assert!(s.doc.features[round_id].edge_names.iter().all(|name| !name.contains(&tab_name)), "{:?}", s.doc.features[round_id].edge_names);

    // A design saved while the wall was named after the tab still finds its edge.
    let mut saved = (*s.doc).clone();
    saved.features[round_id].edge_names = vec![format!("F2:top|{tab_name}:side:l4#[F2:side:l1]")];
    let mut reopened = crate::session_opened_at(saved.clone(), None, None);
    let result = reopened.model.result(reopened.doc.features[round_id].id).unwrap();
    assert!(!result.skipped && result.error.is_none(), "{:?}", result.error);
    assert!((volume(&mut reopened, "Body1") - filleted).abs() < 1e-6);
    // The same edge: the plate is symmetric, so the volume alone would take a round on a mirrored
    // edge as well. Every face of the body filleted fresh is there, where it was.
    let reopened_faces = faces(&mut reopened, "Body1");
    assert_eq!(reopened_faces.len(), filleted_faces.len(), "{reopened_faces:?}");
    for face in &filleted_faces {
        assert!(reopened_faces.iter().any(|f| vec(&f["point"]).dist(vec(&face["point"])) < 1e-6), "{face} is not in {reopened_faces:?}");
    }

    // Only the point says which edge that old name meant, and only among the edges of the face the
    // name still finds. Each of these still asks for the edge again: a point on the wall but on no
    // edge; the corner where the wall's top edge meets the plate's straight side; a face of a
    // feature that made nothing on the body (removed, not renamed); the plate's bottom, which the
    // wall's top edge does not bound.
    let on_edge = Vec3::new(0.0, -11.0, 10.0);
    for (name, at) in [
        (format!("F2:top|{tab_name}:side:l4#[F2:side:l1]"), Vec3::new(0.0, -11.0, 5.0)),
        (format!("F2:top|{tab_name}:side:l4#[F2:side:l1]"), Vec3::new(57.0_f64.sqrt(), -8.0, 10.0)),
        ("F2:top|F99:side:l4#[F2:side:l1]".to_string(), on_edge),
        (format!("F2:start|{tab_name}:side:l4#[F2:side:l1]"), on_edge),
    ] {
        let mut off = saved.clone();
        off.features[round_id].edge_names = vec![name.clone()];
        if let solidcraft_doc::FeatureKind::Fillet { edges, .. } = &mut off.features[round_id].kind {
            edges[0].0 = at;
        }
        let reopened = crate::session_opened_at(off, None, None);
        let result = reopened.model.result(reopened.doc.features[round_id].id).unwrap();
        assert!(result.error.as_deref().is_some_and(|e| e.contains("reselect")), "{name} at {at:?}: {:?}", result.error);
    }
}

/// A 40 x 20 x 10 plate with a bar joined across its top from x = `x0` to `x1` (y -5…25, 5 high),
/// splitting the top into two faces of one stem, told apart by their neighbours, and a chamfer on
/// the plate's front top edge left of the bar, picked at (5, 0, 10). Returns the chamfer's index.
fn plate_split_by_a_bar(s: &mut Session, x0: f64, x1: f64) -> usize {
    run(s, "sketch.create", json!({"plane": "XY"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"distance": 10, "name": "Plate"}));
    run(s, "sketch.create", json!({"plane": {"face": [x0 / 2.0, 10, 10]}, "project_edges": false}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [x0, -5], "p1": [x1, 25]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"distance": 5, "operation": "join", "name": "Bar"}));
    run(s, "solid.chamfer", json!({"edges": [[5, 0, 10]], "distance": 1, "name": "Bevel"}));
    s.doc.features.iter().position(|f| f.name == "Bevel").unwrap()
}

/// A design saved with the plate's top named after other neighbours than it has now (a later
/// join, or another build, named the walls around it otherwise), on a body with two top faces of
/// that stem: no face answers to the name exactly, and the saved pick decides, on the one edge
/// between the front side and a top face whose exact curve it lies on.
#[test]
fn a_chamfer_saved_under_a_top_faces_old_neighbours_is_found_at_its_pick() {
    let mut s = crate::session();
    let bevel = plate_split_by_a_bar(&mut s, 15.0, 25.0);
    let tops: Vec<String> =
        faces(&mut s, "Body1").iter().filter_map(|f| f["name"].as_str().map(str::to_string)).filter(|n| n.starts_with("F2:top#[")).collect();
    assert_eq!(tops.len(), 2, "{tops:?}");
    let picked = s.doc.features[bevel].edge_names.clone();
    assert_eq!(picked, vec!["F2:side:l1|F2:top#[F2:side:l4,F4:side:l4]".to_string()]);
    let (chamfered, chamfered_faces) = (volume(&mut s, "Body1"), faces(&mut s, "Body1"));

    // F4:side:l1 (the bar's far wall) bounds neither top face: the name answers to both by stem only.
    let stale = "F2:side:l1|F2:top#[F2:side:l4,F4:side:l1]";
    let mut saved = (*s.doc).clone();
    saved.features[bevel].edge_names = vec![stale.to_string()];
    let mut reopened = crate::session_opened_at(saved.clone(), None, None);
    let result = reopened.model.result(reopened.doc.features[bevel].id).unwrap();
    assert!(!result.skipped && result.error.is_none(), "{:?}", result.error);
    assert!((volume(&mut reopened, "Body1") - chamfered).abs() < 1e-6);
    // The same edge, not the one right of the bar (the plate is symmetric about it).
    let reopened_faces = faces(&mut reopened, "Body1");
    assert_eq!(reopened_faces.len(), chamfered_faces.len(), "{reopened_faces:?}");
    for face in &chamfered_faces {
        assert!(reopened_faces.iter().any(|f| vec(&f["point"]).dist(vec(&face["point"])) < 1e-6), "{face} is not in {reopened_faces:?}");
    }

    // Right of the bar is the other candidate's; on the front side below the edge, or on the bar's
    // edge between the two, is no candidate's: the point lies on exactly one there, or none.
    for (at, finds) in [(Vec3::new(35.0, 0.0, 10.0), true), (Vec3::new(5.0, 0.0, 5.0), false), (Vec3::new(20.0, 0.0, 10.0), false)] {
        let mut off = saved.clone();
        if let solidcraft_doc::FeatureKind::Chamfer { edges, .. } = &mut off.features[bevel].kind {
            edges[0].0 = at;
        }
        let reopened = crate::session_opened_at(off, None, None);
        let result = reopened.model.result(reopened.doc.features[bevel].id).unwrap();
        if finds {
            assert!(result.error.is_none(), "{at:?}: {:?}", result.error);
        } else {
            assert!(result.error.as_deref().is_some_and(|e| e.contains("reselect")), "{at:?}: {:?}", result.error);
        }
    }
}

/// With a bar 0.1 mm wide, the two edges between the front side and the top faces end within a
/// pick's reach of one point between them: the point lies on both, and the name asks again.
#[test]
fn a_chamfer_whose_old_name_and_pick_fit_two_edges_asks_again() {
    let mut s = crate::session();
    let bevel = plate_split_by_a_bar(&mut s, 20.0, 20.1);
    let mut saved = (*s.doc).clone();
    saved.features[bevel].edge_names = vec!["F2:side:l1|F2:top#[F2:side:l4,F4:side:l1]".to_string()];
    if let solidcraft_doc::FeatureKind::Chamfer { edges, .. } = &mut saved.features[bevel].kind {
        edges[0].0 = Vec3::new(20.05, 0.0, 10.0);
    }
    let reopened = crate::session_opened_at(saved, None, None);
    let result = reopened.model.result(reopened.doc.features[bevel].id).unwrap();
    assert!(result.error.as_deref().is_some_and(|e| e.contains("reselect")), "{:?}", result.error);
}

/// A design saved by 0.30.1 numbered the pieces of a cylinder's round side (`F1:side#2`), which the
/// kernel now builds whole. A cosmetic thread picked on it is found again on that side when its
/// pick lies on it (#16602), for either piece number, and a pick off the face asks again.
#[test]
fn a_thread_saved_under_a_numbered_side_piece_of_a_cylinder_is_found_at_its_pick() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 30, "base": [0, 0, 0], "body_name": "Shaft"}));
    run(&mut s, "solid.thread", json!({"face": [0, 5, 15], "designation": "M10", "modeled": false, "name": "Thread1"}));
    let thread = s.doc.features.iter().position(|f| f.name == "Thread1").unwrap();
    assert_eq!(s.doc.features[thread].face_names, vec!["F1:side".to_string()]);

    for piece in ["F1:side#1", "F1:side#2"] {
        let mut saved = (*s.doc).clone();
        saved.features[thread].face_names = vec![piece.to_string()];
        let reopened = crate::session_opened_at(saved, None, None);
        let result = reopened.model.result(reopened.doc.features[thread].id).unwrap();
        assert!(result.error.is_none(), "{piece}: {:?}", result.error);
        assert_eq!(reopened.model.state().threads.len(), 1, "{piece}");
    }

    let mut off = (*s.doc).clone();
    off.features[thread].face_names = vec!["F1:side#2".to_string()];
    if let solidcraft_doc::FeatureKind::Thread { face, .. } = &mut off.features[thread].kind {
        face.0 = Vec3::new(0.0, 5.0, 45.0);
    }
    let reopened = crate::session_opened_at(off, None, None);
    let result = reopened.model.result(reopened.doc.features[thread].id).unwrap();
    assert!(result.error.as_deref().is_some_and(|e| e.contains("reselect")), "{:?}", result.error);
}

/// The same for a modelled thread in a hole: 0.30.1 built the hole's wall in pieces, named by number
/// (`F4:bore:side:0#1`) or by a later index (`F4:bore:side:1`); it is one face now (#16602).
#[test]
fn a_modelled_thread_saved_under_a_numbered_bore_wall_is_found_at_its_pick() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 40, "base": [40, 0, 0], "body_name": "Boss"}));
    run(&mut s, "solid.hole", json!({"position": [40, 0, 40], "diameter": 8.5, "depth": 25, "body_name": "Boss"}));
    run(&mut s, "solid.thread", json!({"face": [44.25, 0, 20], "designation": "M10", "modeled": true, "name": "Tapped"}));
    let thread = s.doc.features.iter().position(|f| f.name == "Tapped").unwrap();
    let whole = s.doc.features[thread].face_names.clone();
    assert!(whole[0].contains("bore:side"), "{whole:?}");
    let volume_whole = volume(&mut s, "Boss");

    let old_index = format!("{}:1", whole[0].strip_suffix(":0").unwrap_or(&whole[0]));
    for piece in [format!("{}#1", whole[0]), old_index.clone()] {
        let mut saved = (*s.doc).clone();
        saved.features[thread].face_names = vec![piece.clone()];
        let mut reopened = crate::session_opened_at(saved, None, None);
        let result = reopened.model.result(reopened.doc.features[thread].id).unwrap();
        assert!(result.error.is_none(), "{piece}: {:?}", result.error);
        assert!((volume(&mut reopened, "Boss") - volume_whole).abs() < 1e-6, "{piece}");
    }

    let mut off = (*s.doc).clone();
    off.features[thread].face_names = vec![format!("{}#1", whole[0])];
    if let solidcraft_doc::FeatureKind::Thread { face, .. } = &mut off.features[thread].kind {
        face.0 = Vec3::new(50.0, 0.0, 20.0);
    }
    let reopened = crate::session_opened_at(off, None, None);
    let result = reopened.model.result(reopened.doc.features[thread].id).unwrap();
    assert!(result.error.as_deref().is_some_and(|e| e.contains("reselect")), "{:?}", result.error);
}

/// The recovery is a thread's alone (#16602): any other feature saved under the same numbered piece
/// of a cylinder's side would take in the whole side the old piece never covered, so it asks for
/// the face to be picked again.
#[test]
fn a_shell_saved_under_a_numbered_side_piece_of_a_cylinder_still_asks_to_reselect() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 30, "base": [0, 0, 0], "body_name": "Shaft"}));
    run(&mut s, "solid.shell", json!({"faces": [[0, 5, 15]], "thickness": 1, "body": "Shaft", "name": "Shell1"}));
    let shell = s.doc.features.iter().position(|f| f.name == "Shell1").unwrap();
    assert_eq!(s.doc.features[shell].face_names, vec!["F1:side".to_string()]);

    let mut saved = (*s.doc).clone();
    saved.features[shell].face_names = vec!["F1:side#2".to_string()];
    let reopened = crate::session_opened_at(saved, None, None);
    let result = reopened.model.result(reopened.doc.features[shell].id).unwrap();
    assert!(result.error.as_deref().is_some_and(|e| e.contains("reselect")), "{:?}", result.error);
}

/// A 40 x 20 x 10 block, shelled open at the side face of its line `l1` (picked at (20, 0, 5)).
/// Returns the shell's feature id.
fn block_shelled_at_its_first_side(s: &mut Session) -> u64 {
    run(s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"distance": 10, "name": "E1"}));
    let id = run(s, "solid.shell", json!({"faces": [[20, 0, 5]], "thickness": 2}))["feature"].as_u64().unwrap_or(0);
    assert_eq!(shell_error(s, id), None);
    id
}

fn shell_error(s: &Session, id: u64) -> Option<String> {
    s.model.result(id).and_then(|r| r.error.clone())
}

/// Delete `l1` and draw `line` in the sketch under the extrude.
fn replace_first_side(s: &mut Session, line: [[f64; 2]; 2]) {
    run(s, "sketch.edit", json!({"sketch": "S1"}));
    run(s, "sketch.delete", json!({"entities": ["l1"]}));
    run(s, "sketch.line", json!({"points": line}));
    run(s, "sketch.finish", json!({}));
}

/// #16661: a side deleted and drawn again where it was is a new line with a new id, and the
/// shell's saved face still finds the face on it.
#[test]
fn a_side_line_deleted_and_drawn_again_keeps_the_shells_face() {
    let mut s = crate::session();
    let shell = block_shelled_at_its_first_side(&mut s);
    replace_first_side(&mut s, [[0.0, 0.0], [40.0, 0.0]]);
    assert_eq!(shell_error(&s, shell), None);
}

/// A different line in its place is another face: the shell asks for it to be picked again, and a
/// point pick through `timeline.edit` repairs the reference.
#[test]
fn a_different_line_in_its_place_asks_to_reselect_and_a_point_pick_repairs_it() {
    let mut s = crate::session();
    let shell = block_shelled_at_its_first_side(&mut s);
    replace_first_side(&mut s, [[0.0, 0.0], [40.0, 6.0]]);
    let error = shell_error(&s, shell).unwrap_or_default();
    assert!(error.contains("reselect"), "{error}");
    // An edit that sends no point leaves the stored name alone: it still fails.
    let stored = s.doc.feature(shell).map(|f| f.face_names.clone()).unwrap_or_default();
    s.execute("timeline.edit", &json!({"feature": shell, "set": {"thickness": 1}})).ok();
    assert_eq!(s.doc.feature(shell).map(|f| f.face_names.clone()), Some(stored));
    // Picking the face now on the other line stores its name ...
    run(&mut s, "timeline.edit", json!({"feature": shell, "set": {"faces": [[20, 3, 5]]}}));
    assert_eq!(shell_error(&s, shell), None);
    // ... and the stored name is the new face's, so a reopened design finds it too.
    let reopened = crate::session_new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
    assert_eq!(shell_error(&reopened, shell), None);
}

/// An extrude's To or From face point sent again with `timeline.edit` after the part changed size,
/// so that it lies on no face, keeps the face it was saved on: the face at y = 80 of a 100 x 80
/// box, picked at (50, 80, 10), with the box then 70 x 130 or 130 x 70. The name was dropped and
/// the extrude changed with no message.
#[test]
fn an_extrudes_saved_face_point_on_no_face_any_more_keeps_its_face() {
    for extent in [json!({"to": [50, 80, 10]}), json!({"from": [50, 80, 10], "distance": 5})] {
        for (width, depth) in [("70", "130"), ("130", "70")] {
            let mut s = crate::session();
            run(&mut s, "parameters.add", json!({"name": "W", "expression": "100"}));
            run(&mut s, "parameters.add", json!({"name": "D", "expression": "80"}));
            run(&mut s, "solid.box", json!({"length": "W", "width": "D", "height": 20}));
            run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 2], "p1": [20, 12]}));
            run(&mut s, "sketch.finish", json!({}));
            let mut params = extent.clone();
            params["sketch"] = json!("S");
            params["operation"] = json!("new");
            let id = run(&mut s, "solid.extrude", params)["feature"].as_u64().unwrap();
            run(&mut s, "parameters.change", json!({"name": "W", "expression": width}));
            run(&mut s, "parameters.change", json!({"name": "D", "expression": depth}));
            let names = |s: &Session| s.doc.feature(id).map(|f| f.face_names.clone()).unwrap();
            let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
            let centre = |s: &mut Session| run(s, "inspect.measure", json!({}))["bodies"][1]["center_of_mass"].clone();
            let (before, was, at) = (names(&s), volume(&mut s), centre(&mut s));
            let sent = run(&mut s, "timeline.inspect", json!({"feature": id}))["definition"]["extent"].clone();
            run(&mut s, "timeline.edit", json!({"feature": id, "set": {"extent": sent}}));
            assert_eq!(names(&s), before, "{extent} {width} x {depth}");
            assert!((volume(&mut s) - was).abs() < 1e-6, "{extent} {width} x {depth}: {} {was}", volume(&mut s));
            assert_eq!(centre(&mut s), at, "{extent} {width} x {depth}");
        }
    }
}

/// #16661: an edit that sends only `extent.distance` of an extrude that ends at a face sends no
/// face point, so its stored face names stay; sending the `extent.to` point stores them fresh.
#[test]
fn an_extrude_to_a_face_keeps_its_names_when_only_the_distance_is_edited() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [-10, -10, 20], "length": 20, "width": 20, "height": 5, "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-5, -5], "p1": [5, 5]}));
    run(&mut s, "sketch.finish", json!({}));
    let id = run(&mut s, "solid.extrude", json!({"to": [0, 0, 20]}))["feature"].as_u64().unwrap_or(0);
    let names = |s: &Session| s.doc.feature(id).map(|f| f.face_names.clone()).unwrap_or_default();
    let real = names(&s);
    assert!(!real.is_empty() && real.iter().all(|n| !n.is_empty()), "{real:?}");

    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"extent.distance": 7}}));
    assert_eq!(names(&s), real);
    assert_eq!(shell_error(&s, id), None);

    // Another real face name of the plate in its place: sending the same point stores the face's own.
    let other = faces(&mut s, "Plate").iter().filter_map(|f| f["name"].as_str().map(str::to_string)).find(|n| !real.contains(n)).unwrap_or_default();
    assert!(!other.is_empty());
    if let Some(f) = s.doc_mut().feature_mut(id) {
        f.face_names = vec![other.clone()];
    }
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"extent.to": [0, 0, 20]}}));
    assert_eq!(names(&s), real);
    assert_eq!(shell_error(&s, id), None);
}

/// A Fillet's or Chamfer's saved edge points sent again by `timeline.edit` after an earlier change
/// mean the edges it is on, as they do for its window (#31498). On a 100 × 80 × 20 box, a round on
/// the far top edge picked at (70, 80, 20): with the box then 70 wide and 100 deep, that point lies
/// on the right edge, and 130 wide and 70 deep, on no edge. The round stays on the far edge. It
/// moved to the right edge, or the edit was refused ("no longer exists as it was picked").
#[test]
fn a_blends_saved_edge_points_sent_again_keep_it_on_its_edges() {
    let part = |width: &str, depth: &str| {
        let mut s = crate::session();
        run(&mut s, "parameters.add", json!({"name": "W", "expression": width}));
        run(&mut s, "parameters.add", json!({"name": "D", "expression": depth}));
        run(&mut s, "solid.box", json!({"length": "W", "width": "D", "height": 20}));
        s
    };
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
    let pick = json!([70, 80, 20]);
    for (cmd, size_key) in [("solid.fillet", "radius"), ("solid.chamfer", "distance")] {
        for (width, depth) in [("70", "100"), ("130", "70")] {
            let mut s = part("100", "80");
            let id = run(&mut s, cmd, json!({"edges": [pick], size_key: 3}))["feature"].as_u64().unwrap();
            run(&mut s, "parameters.change", json!({"name": "W", "expression": width}));
            run(&mut s, "parameters.change", json!({"name": "D", "expression": depth}));
            let saved = |s: &Session| s.doc.feature(id).map(|f| (f.edge_names.clone(), f.edge_refs.clone())).unwrap();
            let (before, was) = (saved(&s), volume(&mut s));
            run(&mut s, "timeline.edit", json!({"feature": id, "set": {"edges": [pick]}}));
            assert_eq!(saved(&s), before, "{cmd} {width} x {depth}");
            assert_eq!(volume(&mut s), was, "{cmd} {width} x {depth}");
            // With a new size, as a script re-sends the definition it read: the same as the far edge made so.
            run(&mut s, "timeline.edit", json!({"feature": id, "set": {"edges": [pick], size_key: 5}}));
            assert_eq!(saved(&s), before, "{cmd} {width} x {depth}");
            let far = [35.0, depth.parse::<f64>().unwrap(), 20.0];
            let mut fresh = part(width, depth);
            run(&mut fresh, cmd, json!({"edges": [far], size_key: 5}));
            let (got, want) = (volume(&mut s), volume(&mut fresh));
            assert!((got - want).abs() < 1e-6 * want, "{cmd} {width} x {depth}: {got} vs {want}");
            // With a second edge picked where it is now: the first is still the far edge.
            let near = [35.0, 0.0, 20.0];
            run(&mut s, "timeline.edit", json!({"feature": id, "set": {"edges": [pick, near]}}));
            let mut fresh = part(width, depth);
            run(&mut fresh, cmd, json!({"edges": [far, near], size_key: 5}));
            let (got, want) = (volume(&mut s), volume(&mut fresh));
            assert!((got - want).abs() < 1e-6 * want, "{cmd} {width} x {depth}, two edges: {got} vs {want}");
        }
        // A point the edit moved is its own pick: the right edge.
        let mut s = part("100", "80");
        let id = run(&mut s, cmd, json!({"edges": [pick], size_key: 3}))["feature"].as_u64().unwrap();
        let names = s.doc.feature(id).map(|f| f.edge_names.clone());
        run(&mut s, "timeline.edit", json!({"feature": id, "set": {"edges": [[100, 40, 20]]}}));
        assert_ne!(s.doc.feature(id).map(|f| f.edge_names.clone()), names, "{cmd}");
    }
}

/// An older build named every edge of a blend over two bodies on the first one. The build does not
/// trust such a name (its reference box does not hold the pick), and sending the saved point again
/// still names the edge it lies on.
#[test]
fn a_blends_name_of_another_bodys_edge_is_made_anew_when_its_point_is_sent_again() {
    let mut s = crate::session();
    for x in [0, 100] {
        run(&mut s, "solid.box", json!({"corner": [x, 0, 0], "length": 20, "width": 20, "height": 10}));
    }
    let (other, pick) = ([10, 0, 10], json!([110, 0, 10]));
    let meta = |s: &Session, id: u64| s.doc.feature(id).map(|f| (f.edge_names.clone(), f.edge_refs.clone())).unwrap();
    let id = run(&mut s, "solid.fillet", json!({"edges": [other], "radius": 2}))["feature"].as_u64().unwrap();
    let wrong = meta(&s, id);
    run(&mut s, "edit.undo", json!({}));
    let id = run(&mut s, "solid.fillet", json!({"edges": [pick], "radius": 2}))["feature"].as_u64().unwrap();
    let real = meta(&s, id);
    assert_ne!(real, wrong);
    if let Some(f) = s.doc_mut().feature_mut(id) {
        (f.edge_names, f.edge_refs) = wrong;
        // Those builds saved no body for the blend either.
        if let solidcraft_doc::FeatureKind::Fillet { body, .. } = &mut f.kind {
            *body = None;
        }
    }
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"edges": [pick]}}));
    assert_eq!(meta(&s, id), real);
    assert_eq!(shell_error(&s, id), None);
}

/// Regression (#21380): an edit to a Fillet or Chamfer that omits `edges` (such as changing
/// `radius` or `distance`) keeps its stored `edge_names` and `edge_refs`, whereas sending `edges`
/// — even at the exact same coordinates (#16661) — reselects broken edge references now.
#[test]
fn fillet_and_chamfer_reselect_broken_edges_when_timeline_edit_sends_edges() {
    for (cmd, size_key) in [("solid.fillet", "radius"), ("solid.chamfer", "distance")] {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 10}));
        let pick = [20.0, 0.0, 10.0];
        let id = run(&mut s, cmd, json!({"edges": [pick], size_key: 1.5}))["feature"].as_u64().unwrap();
        let real_names = s.doc.feature(id).map(|f| f.edge_names.clone()).unwrap_or_default();
        let real_refs = s.doc.feature(id).map(|f| f.edge_refs.clone()).unwrap_or_default();
        assert!(!real_names.is_empty() && real_names.iter().all(|n| !n.is_empty()), "{cmd}: {real_names:?}");
        assert!(!real_refs.is_empty(), "{cmd}: {real_refs:?}");

        // Editing only the radius/distance keeps the stored edge names and refs intact.
        run(&mut s, "timeline.edit", json!({"feature": id, "set": {size_key: 2.0}}));
        assert_eq!(s.doc.feature(id).map(|f| f.edge_names.clone()), Some(real_names.clone()));
        assert_eq!(s.doc.feature(id).map(|f| f.edge_refs.clone()), Some(real_refs.clone()));
        assert_eq!(shell_error(&s, id), None);

        // Simulate stale edge metadata pointing to a missing edge name/ref.
        let stale_names = vec!["F99:stale|F99:edge".to_string()];
        if let Some(f) = s.doc_mut().feature_mut(id) {
            f.edge_names = stale_names.clone();
            f.edge_refs.clear();
        }
        s.execute("timeline.edit", &json!({"feature": id, "set": {size_key: 1.2}})).ok();
        assert_eq!(s.doc.feature(id).map(|f| f.edge_names.clone()), Some(stale_names));
        assert!(shell_error(&s, id).is_some(), "{cmd}: stale reference should still fail when `edges` is omitted");

        // Re-sending the same coordinates refreshes `edge_names` and `edge_refs` and clears the error.
        run(&mut s, "timeline.edit", json!({"feature": id, "set": {"edges": [pick]}}));
        assert_eq!(s.doc.feature(id).map(|f| f.edge_names.clone()), Some(real_names));
        assert_eq!(s.doc.feature(id).map(|f| f.edge_refs.clone()), Some(real_refs));
        assert_eq!(shell_error(&s, id), None);

        let reopened = crate::session_new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
        assert_eq!(shell_error(&reopened, id), None);
    }
}

/// A design saved by 0.30.1 numbered the pieces of each peg's round side (`F3:side#1`, `F4:side#2`),
/// which the kernel now builds whole. A chamfer on the pegs' top edges saved under those names is
/// found again on the edge each pick lies on (#16535): the same edges the chamfer had when picked,
/// and a pick on the other peg is not that name's edge, so it asks again.
#[test]
fn a_chamfer_saved_under_numbered_side_pieces_of_a_peg_is_found_at_its_pick() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"base": [10, 10, 10], "radius": 2, "height": 6, "operation": "join", "name": "PegW"}));
    run(&mut s, "solid.cylinder", json!({"base": [30, 10, 10], "radius": 2, "height": 6, "operation": "join", "name": "PegE"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[12, 10, 16], [32, 10, 16]], "distance": 0.5, "name": "LeadIn"}));
    let lead_in = s.doc.features.iter().position(|f| f.name == "LeadIn").unwrap();
    let id = |name: &str| s.doc.features.iter().find(|f| f.name == name).map(|f| f.id).unwrap();
    let (west, east) = (id("PegW"), id("PegE"));
    assert_eq!(s.doc.features[lead_in].edge_names, vec![format!("F{west}:side|F{west}:top"), format!("F{east}:side|F{east}:top")]);
    let (chamfered, chamfered_faces) = (volume(&mut s, "Plate"), faces(&mut s, "Plate"));

    let mut saved = (*s.doc).clone();
    saved.features[lead_in].edge_names = vec![format!("F{west}:side#1|F{west}:top"), format!("F{east}:side#2|F{east}:top")];
    let mut reopened = crate::session_opened_at(saved.clone(), None, None);
    let result = reopened.model.result(reopened.doc.features[lead_in].id).unwrap();
    assert!(!result.skipped && result.error.is_none(), "{:?}", result.error);
    assert!((volume(&mut reopened, "Plate") - chamfered).abs() < 1e-6);
    let names = |all: Vec<Value>| {
        let mut n: Vec<String> = all.iter().filter_map(|f| f["name"].as_str().map(str::to_owned)).collect();
        n.sort();
        n
    };
    // The same faces by name: the chamfer's two cone faces and everything around them.
    assert_eq!(names(faces(&mut reopened, "Plate")), names(chamfered_faces));

    // The first name with its pick on the other peg's top edge is not that peg's edge: it asks again.
    let mut off = saved;
    if let solidcraft_doc::FeatureKind::Chamfer { edges, .. } = &mut off.features[lead_in].kind {
        edges[0].0 = Vec3::new(32.0, 10.0, 16.0);
    }
    let reopened = crate::session_opened_at(off, None, None);
    let result = reopened.model.result(reopened.doc.features[lead_in].id).unwrap();
    assert!(result.error.as_deref().is_some_and(|e| e.contains("reselect")), "{:?}", result.error);
}

/// A design saved by 0.30.1 (#14479): a round part with a flat (a circle of radius 15 cut off by a
/// line at y = -3), whose round side and flat side meet along two upright edges (`~1` and `~2`).
/// Round fillets both, and Bevel chamfers the top edges, the rounds' among them. 0.30.1 wrote
/// Bevel's names in the older form, with the number of the edge each round replaced at the end
/// (`F2:top|F3:blend:F2:side:c1|F2:side:l1~2`). That number is the round's edge, not a second edge
/// between the top and the round, and Bevel finds the round's top edge at its pick again. A pick on
/// another edge is not that round's edge: it asks again.
#[test]
fn a_chamfer_saved_on_a_rounds_edge_with_its_number_at_the_end_is_found_at_its_pick() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 15}));
    run(&mut s, "sketch.line", json!({"points": [[-20, -3], [20, -3]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "profiles": [{"point": [0, -10]}], "body_name": "Part"}));
    run(&mut s, "solid.fillet", json!({"edges": [[14.697, -3, 5], [-14.697, -3, 5]], "radius": 2, "name": "Round"}));
    let picks = [[0.0, -3.0, 10.0], [13.6641, -3.8906, 10.0], [-13.6641, -3.8906, 10.0], [0.0, -15.0, 10.0]];
    run(&mut s, "solid.chamfer", json!({"edges": picks, "distance": 2, "name": "Bevel"}));
    let index = |name: &str| s.doc.features.iter().position(|f| f.name == name).unwrap();
    let (round, bevel) = (index("Round"), index("Bevel"));
    let rounded = s.doc.features[round].edge_names.clone();
    assert_eq!(rounded, vec!["F2:side:c1|F2:side:l1~2".to_string(), "F2:side:c1|F2:side:l1~1".to_string()]);
    let (chamfered, chamfered_faces) = (volume(&mut s, "Part"), faces(&mut s, "Part"));

    let round_id = s.doc.features[round].id;
    let mut saved = (*s.doc).clone();
    saved.features[bevel].edge_names[1] = format!("F2:top|F{round_id}:blend:{}", rounded[0]);
    saved.features[bevel].edge_names[2] = format!("F2:top|F{round_id}:blend:{}", rounded[1]);
    let mut reopened = crate::session_opened_at(saved.clone(), None, None);
    let result = reopened.model.result(reopened.doc.features[bevel].id).unwrap();
    assert!(!result.skipped && result.error.is_none(), "{:?}", result.error);
    assert!((volume(&mut reopened, "Part") - chamfered).abs() < 1e-6);
    let reopened_faces = faces(&mut reopened, "Part");
    assert_eq!(reopened_faces.len(), chamfered_faces.len(), "{reopened_faces:?}");
    for face in &chamfered_faces {
        assert!(reopened_faces.iter().any(|f| vec(&f["point"]).dist(vec(&face["point"])) < 1e-6), "{face} is not in {reopened_faces:?}");
    }

    // The round's name with its pick on the flat side's top edge, or on the round side's: neither
    // edge is between the top and a round, and that name asks again.
    let asked = format!("`{}` no longer exists", saved.features[bevel].edge_names[1]);
    for at in [Vec3::new(6.0, -3.0, 10.0), Vec3::new(5.0, -14.142135623730951, 10.0)] {
        let mut off = saved.clone();
        if let solidcraft_doc::FeatureKind::Chamfer { edges, .. } = &mut off.features[bevel].kind {
            edges[1].0 = at;
        }
        let reopened = crate::session_opened_at(off, None, None);
        let result = reopened.model.result(reopened.doc.features[bevel].id).unwrap();
        assert!(result.error.as_deref().is_some_and(|e| e.contains(&asked)), "{at:?}: {:?}", result.error);
    }
}

/// 0.40 rc.3 saved a chamfer's face as `F3:blend:F2:side:l1|F2:top`. Ordinary face
/// lookup already understood that spelling, but the sketch's lineage anchor compared text
/// and lost the face when names started using parentheses (#20186).
#[test]
fn a_sketch_saved_on_a_chamfer_in_either_name_form_reopens_on_its_face() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "body_name": "Block"}));
    let chamfer = run(&mut s, "solid.chamfer", json!({"edges": [[20, 0, 10]], "distance": 3, "name": "Chamfer1"}))["feature"].as_u64().unwrap();
    let current = format!("F{chamfer}:blend(F2:side:l1|F2:top)");
    let old = format!("F{chamfer}:blend:F2:side:l1|F2:top");
    let before = faces(&mut s, "Block");
    assert_eq!(before.iter().filter(|face| face["name"] == current).count(), 1, "{before:?}");

    // The bevel lies in z - y = 7, with outward normal (0, -1, 1) / sqrt(2).
    let point = Vec3::new(20.0, 1.5, 8.5);
    let made = run(&mut s, "sketch.create", json!({"plane": {"face": [point.x, point.y, point.z]}, "project_edges": false, "name": "OnChamfer"}));
    assert_eq!(made["attachment"], "exact_face", "{made}");
    let sketch = made["sketch"].as_u64().unwrap();
    let local = s.model.state().sketches.iter().find(|solved| solved.feature == sketch).unwrap().plane.to_local(point);
    run(&mut s, "sketch.circle.center", json!({"center": [local.x, local.y], "radius": 0.5}));
    run(&mut s, "sketch.finish", json!({}));
    let boss = run(&mut s, "solid.extrude", json!({"sketch": "OnChamfer", "distance": 2, "operation": "new", "body_name": "Boss"}))["feature"]
        .as_u64()
        .unwrap();
    let original = s.model.state().sketches.iter().find(|solved| solved.feature == sketch).unwrap().plane;

    for name in [&current, &old] {
        let mut saved = (*s.doc).clone();
        let solidcraft_doc::FeatureKind::Sketch { plane: solidcraft_doc::PlaneRef::Face { name: stored, anchor, .. }, .. } =
            &mut saved.feature_mut(sketch).unwrap().kind
        else {
            panic!("a sketch attached to the chamfer face")
        };
        let anchor = anchor.as_mut().unwrap();
        assert_eq!(anchor.target.name, current);
        assert!(matches!(anchor.target.certificate, Some(solidcraft_doc::config::FaceCertificate::Lineage)));
        *stored = Some(name.clone());
        anchor.target.name = name.clone();

        // No saved model cache: reading the document must rebuild the chamfer and its sketch.
        let mut reopened = crate::session_opened_at(solidcraft_doc::format::read(&saved.to_json()).unwrap(), None, None);
        for feature in [chamfer, sketch, boss] {
            let result = reopened.model.result(feature).unwrap();
            assert!(!result.skipped && result.error.is_none(), "{name}: {result:?}");
        }
        let state = reopened.model.state();
        let plane = &state.sketches.iter().find(|solved| solved.feature == sketch).unwrap().plane;
        assert!((plane.origin.z - plane.origin.y - 7.0).abs() < 1e-9, "{name}: {plane:?}");
        assert!(plane.normal().dot(Vec3::new(0.0, -1.0, 1.0).normalized().unwrap()) > 1.0 - 1e-9, "{name}: {plane:?}");
        assert!(plane.origin.dist(original.origin) < 1e-9 && plane.x.dist(original.x) < 1e-9 && plane.y.dist(original.y) < 1e-9);
        assert!(state.body("Boss").is_some(), "the extrude on the attached sketch rebuilds");
        // Compatibility changes lookup only: newly listed faces keep today's names.
        let names = |all: Vec<Value>| {
            let mut names: Vec<String> = all.iter().map(|face| face["name"].as_str().unwrap().to_string()).collect();
            names.sort();
            names
        };
        assert_eq!(names(faces(&mut reopened, "Block")), names(before.clone()));
    }

    // The same saved point cannot rescue the name of an edge the chamfer never replaced.
    let mut missing = (*s.doc).clone();
    let solidcraft_doc::FeatureKind::Sketch { plane: solidcraft_doc::PlaneRef::Face { anchor, .. }, .. } =
        &mut missing.feature_mut(sketch).unwrap().kind
    else {
        panic!("a sketch attached to the chamfer face")
    };
    anchor.as_mut().unwrap().target.name = format!("F{chamfer}:blend:F2:side:l2|F2:top");
    let reopened = crate::session_opened_at(solidcraft_doc::format::read(&missing.to_json()).unwrap(), None, None);
    assert!(reopened.model.result(sketch).unwrap().error.as_deref().is_some_and(|error| error.contains("no longer exists")));
}

/// A face that `model.faces` marks `exact` has its exact area. On a 30 x 30 x 5 plate with a
/// radius 5 hole the hole's wall reads 156.83 for 2π·5·5 = 157.08 and the top face 821.97 for
/// 900 - 25π = 821.46, both marked exact, because they come from the mesh
/// ([T-93](https://tickets.solidcraft.io/t/93), #17588).
#[test]
fn faces_marked_exact_report_their_exact_area() {
    let mut s = crate::session();
    plate_with_hole(&mut s, 30.0, 30.0, 5.0);
    let mut checked = 0;
    for f in faces(&mut s, "Plate") {
        let want = if f.get("cylinder").is_some() {
            2.0 * PI * 5.0 * 5.0
        } else if f["plane_normal"][2].as_f64().is_some_and(|z| z.abs() > 0.99) {
            900.0 - 25.0 * PI
        } else {
            30.0 * 5.0
        };
        if f["exact"] == true {
            let got = f["area"].as_f64().unwrap();
            assert!((got - want).abs() < 1e-6 * want, "{}: {got} vs {want}", f["name"]);
            checked += 1;
        }
    }
    // The four sides, at least, are exact.
    assert!(checked >= 4, "{checked}");
}

/// #21192: renaming a body of a design opened from its saved model keeps its faces' history
/// names. They came only from the saved model, and the rename dropped them for `<name>:face:<k>`,
/// which a later feature then stored and a full evaluation no longer found.
#[test]
fn renaming_a_body_opened_from_its_saved_model_keeps_its_face_names() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 50, "width": 50, "height": 20, "body_name": "Block"}));
    let name = |f: &Value| f["name"].as_str().unwrap_or_default().to_string();
    let before: Vec<String> = faces(&mut s, "Block").iter().map(name).collect();
    assert!(before.iter().all(|n| !n.contains(":face:")), "{before:?}");
    let saved = s.model.saved(&s.doc).unwrap();
    s.model = solidcraft_doc::Model::adopt(&s.doc, &saved).unwrap();
    run(&mut s, "body.rename", json!({"body": "Block", "name": "Renamed"}));
    let after: Vec<String> = faces(&mut s, "Renamed").iter().map(name).collect();
    assert_eq!(after, before);
    run(&mut s, "solid.hole", json!({"position": [25, 25, 20], "direction": [0, 0, -1], "diameter": 5, "depth": 10, "name": "Hole1"}));
    s.model = solidcraft_doc::Model::new();
    s.model.evaluate(&s.doc);
    let hole = s.model.state().bodies.iter().find(|b| b.name == "Renamed").map(|b| b.feature);
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?} (body by {hole:?})");
}

/// Deleting an unrelated upstream cut whose face only appeared inside an edge's face qualifier
/// (`F2:side:l1#[...,F4:side:l2]|F6:side:l4`) must not break a downstream fillet on untouched
/// primary faces — even when deleting the cut makes the qualified face whole again — while
/// deleting a feature that owns one of the edge's primary faces still asks to reselect.
#[test]
fn a_fillet_survives_deleting_an_unrelated_cut_listed_only_in_its_edge_qualifier() {
    let build = |with_slot: bool| {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "BaseSketch"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 40]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "BaseSketch", "distance": 20, "name": "Block", "body_name": "Body1"}));
        if with_slot {
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "SlotSketch"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [15, -5], "p1": [25, 10]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": "SlotSketch", "distance": 20, "operation": "cut", "name": "SideSlot"}));
        }
        // A partial-height boss on the front wall far from SideSlot leaves the right piece of
        // F2:side:l1 connected above z = 10, so its vertical concave edges inherit SideSlot's
        // face inside the qualifier of F2:side:l1.
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "BossSketch"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [60, -8], "p1": [80, 0]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "BossSketch", "distance": 10, "operation": "join", "name": "Boss"}));
        run(&mut s, "solid.fillet", json!({"edges": [[60, 0, 5], [80, 0, 5]], "radius": 2, "name": "Rounds"}));
        s
    };

    let mut baseline = build(false);
    let expected_volume = volume(&mut baseline, "Body1");

    let mut s = build(true);
    let slot_id = s.doc.find_feature("SideSlot").unwrap().id;
    let rounds_id = s.doc.find_feature("Rounds").unwrap().id;
    let stored = s.doc.feature(rounds_id).unwrap().edge_names.clone();
    assert_eq!(stored.len(), 2, "{stored:?}");
    let slot_prefix = format!("F{slot_id}:");
    assert!(stored.iter().all(|n| n.contains("#[") && n.contains(&slot_prefix)), "expected SideSlot face inside edge qualifiers: {stored:?}");
    assert_eq!(shell_error(&s, rounds_id), None);

    // Delete the unrelated SideSlot cut: F2:side:l1 becomes whole and F4:* disappears from its
    // bounds, while both primary faces of both filleted edges remain intact.
    run(&mut s, "timeline.delete", json!({"features": ["SideSlot", "SlotSketch"]}));
    let res = s.model.result(rounds_id).unwrap();
    assert_eq!(res.error, None, "fillet must survive deleting unrelated context feature");
    assert_eq!(res.warning, None, "fillet should rebuild cleanly without warning");
    assert!((volume(&mut s, "Body1") - expected_volume).abs() < 1e-3, "{} vs {expected_volume}", volume(&mut s, "Body1"));

    // Cold reopen of the saved document must also rebuild cleanly.
    let mut reopened = crate::session_new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
    let reopened_res = reopened.model.result(rounds_id).unwrap();
    assert_eq!(reopened_res.error, None);
    assert_eq!(reopened_res.warning, None);
    assert!((volume(&mut reopened, "Body1") - expected_volume).abs() < 1e-3);

    // Negative check: deleting Boss removes primary faces of the filleted edges, so Rounds must
    // still fail asking to reselect.
    run(&mut s, "timeline.delete", json!({"features": ["Boss", "BossSketch"]}));
    let err = shell_error(&s, rounds_id).unwrap_or_default();
    assert!(err.contains("no longer exists as it was picked; reselect it"), "{err}");
}

/// An upstream sketch edit that removes a splitting neighbour from a pocket wall's qualifier
/// (`F3:side:l1|F3:side:l2#[F3:side:l1,F5:side:l1]`) must not break a fillet on that vertical
/// pocket corner — both when the corner stays in place and when a parametric sketch edit shifts
/// the corner to a new position.
#[test]
fn a_fillet_on_a_pocket_corner_survives_upstream_edit_changing_its_face_qualifier() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "pocket_x", "expression": "70 mm"}));
    run(&mut s, "parameters.add", json!({"name": "cut_x", "expression": "65 mm"}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 100, "width": 60, "height": 20, "body_name": "Body1"}));

    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "PocketSketch"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [20, 15], "p1": [70, 45]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "l1.start"], "type": "horizontal", "value": "20 mm"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "l1.start"], "type": "vertical", "value": "15 mm"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "type": "length", "value": "pocket_x - 20 mm"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "type": "length", "value": "30 mm"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "PocketSketch", "distance": 20, "operation": "cut", "name": "Pocket"}));

    // A side notch splitting the pocket's right wall (x = 70) away from the corner at (70, 15).
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "NotchSketch"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [65, 27], "p1": [80, 33]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "l1.start"], "type": "horizontal", "value": "cut_x"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "l1.start"], "type": "vertical", "value": "27 mm"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "type": "length", "value": "15 mm"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "type": "length", "value": "6 mm"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "NotchSketch", "distance": 20, "operation": "cut", "name": "Notch"}));

    run(&mut s, "solid.fillet", json!({"edges": [[70, 15, 10]], "radius": 2, "name": "CornerFillet"}));
    let pocket_id = s.doc.find_feature("Pocket").unwrap().id;
    let notch_id = s.doc.find_feature("Notch").unwrap().id;
    let fillet_id = s.doc.find_feature("CornerFillet").unwrap().id;
    let stored = s.doc.feature(fillet_id).unwrap().edge_names.clone();
    assert_eq!(stored.len(), 1, "{stored:?}");
    assert!(
        stored[0].contains("#[") && stored[0].contains(&format!("F{pocket_id}:side:l1")) && stored[0].contains(&format!("F{notch_id}:")),
        "expected corner edge qualified by pocket side and notch face: {stored:?}"
    );
    assert_eq!(shell_error(&s, fillet_id), None);

    // Move Notch off the pocket wall (x = 75..90): the pocket's right wall becomes whole again and
    // Notch's face disappears from its bounds, while the corner at (70, 15) stays intact.
    run(&mut s, "parameters.change", json!({"name": "cut_x", "expression": "75 mm"}));
    let res = s.model.result(fillet_id).unwrap();
    assert_eq!(res.error, None, "fillet must survive upstream sketch edit removing qualifier face");
    assert_eq!(res.warning, None);
    let sharp_area = 100.0 * 60.0 - 50.0 * 30.0 - 15.0 * 6.0;
    let round_area = 4.0 - PI; // concave R2 corner adds (r^2 - pi*r^2/4) = 4 - pi mm^2
    let expected_unmoved = (sharp_area + round_area) * 20.0;
    assert!((volume(&mut s, "Body1") - expected_unmoved).abs() < 0.05, "{} vs {expected_unmoved}", volume(&mut s, "Body1"));

    // Shift the pocket wall itself (x = 70 -> 66) so the corner moves off the stored pick point:
    // the unique corner edge between F3:side:l1 and F3:side:l2 still resolves cleanly.
    run(&mut s, "parameters.change", json!({"name": "pocket_x", "expression": "66 mm"}));
    let res = s.model.result(fillet_id).unwrap();
    assert_eq!(res.error, None, "fillet must follow moved pocket corner edge");
    assert_eq!(res.warning, None);
    let expected_moved = (100.0 * 60.0 - 46.0 * 30.0 - 15.0 * 6.0 + round_area) * 20.0;
    assert!((volume(&mut s, "Body1") - expected_moved).abs() < 0.05, "{} vs {expected_moved}", volume(&mut s, "Body1"));

    // Cold reopen must preserve the moved corner fillet too.
    let mut reopened = crate::session_new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
    assert_eq!(shell_error(&reopened, fillet_id), None);
    assert!((volume(&mut reopened, "Body1") - expected_moved).abs() < 0.05);
}

/// Deleting a hole that was the only distinguishing neighbour between two pieces of a still-split
/// face (leaving the remaining pieces numbered `#1`/`#2` instead of `#[...]`) must still let a
/// fillet on an untouched edge of one piece resolve cleanly at its pick point.
#[test]
fn a_fillet_survives_when_a_still_split_face_loses_its_distinguishing_neighbour() {
    let mut sharp = crate::session();
    run(&mut sharp, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 30, "height": 20, "body_name": "Body1"}));
    run(&mut sharp, "solid.cylinder", json!({"base": [0, -35, 22], "axis": "Y", "radius": 6, "height": 70, "operation": "cut", "name": "Groove"}));
    let sharp_volume = volume(&mut sharp, "Body1");

    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 30, "height": 20, "body_name": "Body1"}));
    // Place TagHole on the -X side BEFORE Groove splits F1:top, so when Groove splits F1:top into
    // two halves (-X and +X), only the -X half touches TagHole and gets qualified as
    // `F1:top#[F2:bore:side:0]`.
    run(&mut s, "solid.hole", json!({"position": [-18, 0, 20], "direction": [0, 0, -1], "diameter": 6, "depth": 5, "name": "TagHole"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, -35, 22], "axis": "Y", "radius": 6, "height": 70, "operation": "cut", "name": "Groove"}));
    // Fillet the unbroken outer top rim of the -X half at (-30, 0, 20) (opposite the +X seam).
    run(&mut s, "solid.fillet", json!({"edges": [[-30, 0, 20]], "radius": 1, "name": "RimRound"}));
    let tag_id = s.doc.find_feature("TagHole").unwrap().id;
    let round_id = s.doc.find_feature("RimRound").unwrap().id;
    let stored = s.doc.feature(round_id).unwrap().edge_names.clone();
    assert_eq!(stored.len(), 1, "{stored:?}");
    assert!(stored[0].contains("#[") && stored[0].contains(&format!("F{tag_id}:")), "{stored:?}");
    assert_eq!(shell_error(&s, round_id), None);

    // Deleting TagHole leaves both halves of F1:top with identical neighbours (numbered `#1`/`#2`,
    // no longer `#[...]`). The rim fillet at (-30, 0, 20) must still rebuild cleanly.
    run(&mut s, "timeline.delete", json!({"features": ["TagHole"]}));
    let res = s.model.result(round_id).unwrap();
    assert_eq!(res.error, None, "fillet must survive still-split face losing its qualifier");
    assert_eq!(res.warning, None);
    let top_names: Vec<String> = faces(&mut s, "Body1")
        .iter()
        .filter_map(|f| f["name"].as_str().map(str::to_string))
        .filter(|n| n.starts_with("F1:top#") && !n.contains("#["))
        .collect();
    assert_eq!(top_names.len(), 2, "both top halves should now be numbered pieces: {top_names:?}");
    assert!(volume(&mut s, "Body1") < sharp_volume - 1.0, "the -X rim should still be filleted");
}

/// An extrude's From picked where three bodies' faces lie at the point (#26084): the bar's end face
/// that a kept tool's cut left, the tool's own face (both named after the tool's face, #25379), and
/// a third body's face. The two that share a name find neither face again, so the From is named
/// after the third body's face, whichever face is nearest by rounding, and the cut builds, also
/// when the design is reopened. It cuts 4 x 4 x 2 from the 10 x 10 x 10 block.
#[test]
fn an_extrude_from_where_a_kept_tool_cut_left_two_faces_of_one_name_names_a_face_it_finds_again() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Bar"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [30, -5, -5], "operation": "new", "body_name": "Clip"}));
    run(&mut s, "solid.combine", json!({"target": "Bar", "tools": ["Clip"], "operation": "cut", "keep_tools": true}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [30, 0, 0], "operation": "new", "body_name": "Block"}));
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Window"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [3, 3], "p1": [7, 7]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Window", "from": [30, 5, 5], "distance": 2, "direction": "positive", "operation": "cut", "targets": ["Block"], "name": "Cut"}),
    );
    let block_face = faces(&mut s, "Block")
        .iter()
        .find(|f| f["plane_normal"][0].as_f64().is_some_and(|x| x < -0.99) && (vec(&f["centroid"]).x - 30.0).abs() < 1e-6)
        .and_then(|f| f["name"].as_str().map(str::to_string));
    let stored = s.doc.find_feature("Cut").map(|f| f.face_names.clone()).unwrap_or_default();
    assert_eq!(Some(stored), block_face.map(|n| vec![n]), "the From is named after the block's face");
    let mut reopened = crate::session_new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
    for s in [&mut s, &mut reopened] {
        let id = s.doc.find_feature("Cut").unwrap().id;
        assert_eq!(s.model.result(id).unwrap().error, None, "the cut finds its From face");
        let block = volume(s, "Block");
        assert!((block - (1000.0 - 32.0)).abs() < 1e-6, "the block: {block}");
    }
}

/// A cut that keeps its tool leaves the cut body's new end face lying on the tool's face, both
/// named after the tool's face (#25379). A Hole placed there finds its face again: the one its
/// axis enters. Drilled into the cut body, it drills the cut body; placed with no direction, it
/// drills the one body the direction it was given enters. Neither asks for the face to be picked
/// again, also when the design is reopened.
#[test]
fn a_hole_on_the_face_a_kept_tool_cut_leaves_finds_the_face_it_enters() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Bar"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [30, -5, -5], "operation": "new", "body_name": "Clip"}));
    run(&mut s, "solid.combine", json!({"target": "Bar", "tools": ["Clip"], "operation": "cut", "keep_tools": true}));
    let (bar, clip) = (volume(&mut s, "Bar"), volume(&mut s, "Clip"));
    assert!((bar - 3000.0).abs() < 1e-3 && (clip - 8000.0).abs() < 1e-3, "{bar} {clip}");

    // On the bar's end face at x = 30, which the clip's face at x = 30 lies on: into the bar,
    // then with no direction.
    run(&mut s, "solid.hole", json!({"position": [30, 6, 6], "diameter": 4, "depth": 10, "direction": [-1, 0, 0], "name": "IntoBar"}));
    run(&mut s, "solid.hole", json!({"position": [30, 2, 2], "diameter": 2, "depth": 3, "name": "Default"}));
    let default_x = match &s.doc.find_feature("Default").unwrap().kind {
        solidcraft_doc::FeatureKind::Hole { direction, .. } => solidcraft_doc::literal_dir(direction).unwrap().x,
        _ => f64::NAN,
    };
    assert!((default_x.abs() - 1.0).abs() < 1e-9, "the default hole goes square into one of the faces: {default_x}");
    let (into_bar, small) = (PI * 4.0 * 10.0, PI * 3.0);
    // The default hole drills the bar when its direction enters the bar's face (-x), else the clip.
    let (bar_want, clip_want) = if default_x < 0.0 { (3000.0 - into_bar - small, 8000.0) } else { (3000.0 - into_bar, 8000.0 - small) };
    let mut reopened = crate::session_new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
    for s in [&mut s, &mut reopened] {
        for name in ["IntoBar", "Default"] {
            let id = s.doc.find_feature(name).unwrap().id;
            assert_eq!(s.model.result(id).unwrap().error, None, "{name} must find its face");
        }
        let (bar, clip) = (volume(s, "Bar"), volume(s, "Clip"));
        assert!((bar - bar_want).abs() < 0.5, "the bar: {bar} vs {bar_want}");
        assert!((clip - clip_want).abs() < 0.5, "the clip: {clip} vs {clip_want}");
    }
}

#[cfg(feature = "solidcore")]
/// #23681: repeated command calls must read the body's cached exact areas. A blind hole
/// keeps the reported 2π·2.5·12 wall area; another hole changes the top face's area and
/// must not inherit the old body's cache. No wall-clock threshold is needed.
#[test]
fn model_faces_reuses_exact_areas_until_a_blind_hole_changes_the_body() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 600, "width": 560, "height": 18, "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [37, 37, 18], "diameter": 5, "depth": 12}));
    let original = s.model.state().body("Plate").unwrap().body.clone();
    let count = original.record().faces.len();
    assert!((0..count).all(|f| !original.has_kept_face_area(f)));

    let first = faces(&mut s, "Plate");
    assert_eq!(first.len(), count);
    assert!((0..count).all(|f| original.has_kept_face_area(f)), "the command fills the shared body cache");
    let wall = first.iter().find(|f| f.get("cylinder").is_some()).unwrap();
    assert!((wall["area"].as_f64().unwrap() - 2.0 * PI * 2.5 * 12.0).abs() < 1e-6);
    for _ in 0..4 {
        assert_eq!(faces(&mut s, "Plate"), first);
    }

    let top_area = |all: &[Value]| {
        all.iter()
            .find(|f| f["plane_normal"][2].as_f64().is_some_and(|z| z > 0.99) && f["point"][2].as_f64().is_some_and(|z| (z - 18.0).abs() < 1e-6))
            .unwrap()["area"]
            .as_f64()
            .unwrap()
    };
    let before = top_area(&first);
    assert!((before - (600.0 * 560.0 - PI * 2.5 * 2.5)).abs() < 1e-6);
    run(&mut s, "solid.hole", json!({"position": [563, 37, 18], "diameter": 5, "depth": 12}));
    let changed = s.model.state().body("Plate").unwrap().body.clone();
    assert!((0..changed.record().faces.len()).all(|f| !changed.has_kept_face_area(f)));
    let after = faces(&mut s, "Plate");
    assert!((top_area(&after) - (before - PI * 2.5 * 2.5)).abs() < 1e-6);
    assert!((0..changed.record().faces.len()).all(|f| changed.has_kept_face_area(f)));
    assert_eq!(faces(&mut s, "Plate"), after);
}

/// A solid loft along four rails through closed fit-point splines (three sections) had one wall
/// for each span of a spline when main built it before #25084 (`F8:side:s1#1`, `#2`, …, with an
/// edge between each two, `F8:side:s1#1|F8:side:s1#2`); it has one wall per spline now. A design
/// saved before keeps its picks on the wall they lie on: a face split saved on a piece splits the
/// wall, and a sketch that projected an edge between two pieces keeps the curve it had (the
/// edge lies inside the wall now) and names the wall. A piece picked off the wall still asks to
/// be picked again.
#[test]
fn picks_saved_on_the_spans_of_a_railed_loft_wall_build_on_the_one_wall() {
    let mut s = Session::default();
    let script: Vec<Value> = serde_json::from_str(SPLINE_FUSELAGE).unwrap();
    for c in &script {
        run(&mut s, c["command"].as_str().unwrap(), c["params"].clone());
    }
    let loft = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Loft { .. })).unwrap().id;
    let wall = format!("F{loft}:side:s1");
    // Where main's build had the wall's piece `#8`, and the edge between pieces `#1` and `#2`: the
    // points a design it saved keeps with those names.
    let piece = Vec3::new(91.1, 20.11, 38.73);
    let between = Vec3::new(204.21, -34.36, 3.49);
    // The sketch projects an edge of the wall; the saved design below gives the link the old
    // edge's name and point.
    let edges = run(&mut s, "model.edges", json!({"body": "Fuselage"}));
    let rim = format!("F{loft}:end|{wall}");
    let rim = edges["edges"].as_array().unwrap().iter().find(|e| e["name"] == rim.as_str()).map(|e| e["mid"].clone()).expect("the wall's end edge");
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Trace"}));
    run(&mut s, "sketch.project", json!({"refs": [{"edge": rim, "body": "Fuselage"}]}));
    run(&mut s, "sketch.finish", json!({}));
    let trace = s.doc.find_feature("Trace").unwrap().id;
    let curves = s.doc.sketch(trace).unwrap().curves.len();
    assert!(curves > 0);
    run(
        &mut s,
        "solid.split_face",
        json!({"faces": [[piece.x, piece.y, piece.z]], "body": "Fuselage", "plane": {"origin": [100, 0, 0], "normal": [1, 0, 0]}, "name": "Split"}),
    );
    let split = s.doc.features.iter().position(|f| f.name == "Split").unwrap();
    assert_eq!(s.doc.features[split].face_names, vec![wall.clone()]);
    let split_faces = faces(&mut s, "Fuselage").len();

    let mut saved = (*s.doc).clone();
    saved.features[split].face_names = vec![format!("{wall}#8")];
    let link = &mut saved.sketch_mut(trace).unwrap().links[0];
    link.edge_name = Some(format!("{wall}#1|{wall}#2"));
    link.source = solidcraft_sketch::LinkSource::Edge { body: "Fuselage".into(), at: between };
    let mut reopened = Session::opened_at(saved.clone(), None, None);
    let result = reopened.model.result(saved.features[split].id).unwrap();
    assert!(result.error.is_none(), "{:?}", result.error);
    assert_eq!(faces(&mut reopened, "Fuselage").len(), split_faces);
    let sketch = reopened.model.result(trace).unwrap();
    assert!(sketch.error.is_none(), "{:?}", sketch.error);
    let note = format!("projected edge `{wall}#1|{wall}#2` now lies inside face `{wall}`");
    assert!(sketch.warning.as_deref().is_some_and(|w| w.contains(&note)), "{:?}", sketch.warning);
    assert_eq!(reopened.model.state().sketch(trace).unwrap().sketch.curves.len(), curves);

    let mut off = saved;
    for p in off.features[split].kind.face_points_mut() {
        *p = Vec3::new(91.1, 20.11, 80.0);
    }
    let reopened = Session::opened_at(off.clone(), None, None);
    let result = reopened.model.result(off.features[split].id).unwrap();
    assert!(result.error.as_deref().is_some_and(|e| e.contains("reselect")), "{:?}", result.error);
}

/// The fuselage of [`picks_saved_on_the_spans_of_a_railed_loft_wall_build_on_the_one_wall`]:
/// periodic fit-point splines at x = 30, 150 and 380 (8, 12 and 16 points, each rail's crossing
/// a fit point), and fit-point rails along its top, bottom and both sides, lofted as `Fuselage`.
const SPLINE_FUSELAGE: &str = r#"[
{"command":"sketch.create","params":{"name":"S0","plane":{"origin":[30,0,0],"x_dir":[0,1,0],"y_dir":[0,0,1]}}},
{"command":"sketch.spline.fit_point","params":{"points":[[22.0,0.0],[15.556349186,14.142135624],[0.0,20.0],[-15.556349186,14.142135624],[-22.0,0.0],[-15.556349186,-14.142135624],[-0.0,-20.0],[15.556349186,-14.142135624]],"periodic":true}},
{"command":"sketch.finish","params":{}},
{"command":"sketch.create","params":{"name":"S1","plane":{"origin":[150,0,0],"x_dir":[0,1,0],"y_dir":[0,0,1]}}},
{"command":"sketch.spline.fit_point","params":{"points":[[39.686269666,0.0],[36.189267628,22.039275469],[21.429290483,38.775516419],[0.0,45.0],[-21.429290483,38.775516419],[-36.189267628,22.039275469],[-39.686269666,0.0],[-32.851079233,-17.821187376],[-18.535810003,-30.446068153],[-0.0,-35.0],[18.535810003,-30.446068153],[32.851079233,-17.821187376]],"periodic":true}},
{"command":"sketch.finish","params":{}},
{"command":"sketch.create","params":{"name":"S2","plane":{"origin":[380,0,0],"x_dir":[0,1,0],"y_dir":[0,0,1]}}},
{"command":"sketch.spline.fit_point","params":{"points":[[8.660254038,0.0],[10.0,5.0],[8.660254038,10.0],[5.0,13.660254038],[0.0,15.0],[-5.0,13.660254038],[-8.660254038,10.0],[-10.0,5.0],[-8.660254038,-0.0],[-7.071067812,-2.071067812],[-5.0,-3.660254038],[-2.588190451,-4.659258263],[-0.0,-5.0],[2.588190451,-4.659258263],[5.0,-3.660254038],[7.071067812,-2.071067812]],"periodic":true}},
{"command":"sketch.finish","params":{}},
{"command":"sketch.create","params":{"name":"RT","plane":{"origin":[0,0,0],"x_dir":[1,0,0],"y_dir":[0,0,1]}}},
{"command":"sketch.spline.fit_point","params":{"points":[[30,20],[80,42],[150,45],[260,35],[380,15]],"ids":["r"]}},
{"command":"sketch.finish","params":{}},
{"command":"sketch.create","params":{"name":"RB","plane":{"origin":[0,0,0],"x_dir":[1,0,0],"y_dir":[0,0,1]}}},
{"command":"sketch.spline.fit_point","params":{"points":[[30,-20],[90,-38],[150,-35],[270,-15],[380,-5]],"ids":["r"]}},
{"command":"sketch.finish","params":{}},
{"command":"sketch.create","params":{"name":"RS","plane":{"origin":[0,0,0],"x_dir":[1,0,0],"y_dir":[0,1,0]}}},
{"command":"sketch.spline.fit_point","params":{"points":[[30,22.0],[90,40],[150,39.68626966596886],[260,26],[380,8.660254037844386]],"ids":["r"]}},
{"command":"sketch.finish","params":{}},
{"command":"sketch.create","params":{"name":"RS2","plane":{"origin":[0,0,0],"x_dir":[1,0,0],"y_dir":[0,1,0]}}},
{"command":"sketch.spline.fit_point","params":{"points":[[30,-22.0],[90,-40],[150,-39.68626966596886],[260,-26],[380,-8.660254037844386]],"ids":["r"]}},
{"command":"sketch.finish","params":{}},
{"command":"solid.loft","params":{"sections":[{"sketch":"S0"},{"sketch":"S1"},{"sketch":"S2"}],"body_name":"Fuselage","rails":[{"sketch":"RT","curves":["s1"]},{"sketch":"RB","curves":["s1"]},{"sketch":"RS","curves":["s1"]},{"sketch":"RS2","curves":["s1"]}]}}
]"#;

/// A design whose only feature imports one triangle as the one mesh body `Mesh`.
fn mesh_session() -> Session {
    let mut doc = solidcraft_doc::Document::default();
    let mesh = solidcraft_doc::MeshData {
        name: "Mesh".into(),
        positions: vec![0.0, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0, 10.0, 0.0].into(),
        triangles: vec![0, 1, 2].into(),
        color: None,
        corner_normals: Default::default(),
        fan_diagonals: Default::default(),
    };
    doc.add_feature(solidcraft_doc::FeatureKind::MeshImport { file: "triangle.stl".into(), meshes: vec![mesh] }, Some("Imported mesh")).unwrap();
    crate::session_new(doc)
}

/// #30596: `model.faces` lists the one face of a mesh body, but a command that takes a face by
/// name searched only solids, so it said the name did not exist. It names the mesh body and the
/// way out instead.
#[test]
fn a_face_name_listed_for_a_mesh_body_says_to_convert_mesh() {
    let mut s = mesh_session();
    let all = faces(&mut s, "Mesh");
    assert_eq!(all.len(), 1, "{all:?}");
    let name = all[0]["name"].as_str().unwrap_or_default().to_string();
    assert!(name.ends_with(":face:0"), "{all:?}");
    let error = s.execute("solid.fillet", &json!({"body": "Mesh", "faces": [name.clone()], "radius": 1})).unwrap_err().to_string();
    assert!(error.contains(&format!("`{name}` is a face of mesh body `Mesh`")), "{error}");
    assert!(error.contains("Convert Mesh"), "{error}");
}

/// `model.faces` gives the centroid of a face's exact area, not of its display triangles, which
/// run inside a round hole and put the centroid off; a moved copy's centroids move with it.
#[test]
fn a_faces_centroid_is_of_its_exact_area() {
    let mut s = crate::session();
    s.execute("solid.box", &json!({"corner": [0, 0, 0], "length": 100, "width": 100, "height": 10, "body_name": "Plate"})).unwrap();
    s.execute("solid.hole", &json!({"position": [30, 30, 10], "diameter": 40})).unwrap();
    // The square's moment less the hole's, over what is left.
    let hole = std::f64::consts::PI * 400.0;
    let want = (50.0 * 10_000.0 - 30.0 * hole) / (10_000.0 - hole);
    let check = |s: &mut Session, dx: f64| {
        let r = s.execute("model.faces", &json!({"body": "Plate"})).unwrap();
        let top: Vec<_> = r["faces"].as_array().unwrap().iter().filter(|f| f["plane_normal"][2].as_f64().is_some_and(|z| z > 0.99)).collect();
        assert_eq!(top.len(), 1, "{r}");
        let c = &top[0]["centroid"];
        assert!((c[0].as_f64().unwrap() - want - dx).abs() < 1e-7, "{c} want x {}", want + dx);
        assert!((c[1].as_f64().unwrap() - want).abs() < 1e-7, "{c} want y {want}");
    };
    check(&mut s, 0.0);
    s.execute("solid.move", &json!({"bodies": ["Plate"], "translate": [200, 0, 0]})).unwrap();
    check(&mut s, 200.0);
}

/// Replacing a straight side by a bent pair removes its swept face and the filleted
/// top edge. The refusal must identify the named source and tell us how to repair it.
#[test]
fn a_lost_fillet_edge_names_its_source_faces_after_an_upstream_edit() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "name": "Extrude3"}));
    let id = run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 10]], "radius": 1, "name": "Fillet1"}))["feature"].as_u64().unwrap();
    assert_eq!(shell_error(&s, id), None);
    run(&mut s, "sketch.edit", json!({"sketch": "S1"}));
    run(&mut s, "sketch.delete", json!({"entities": ["l1"]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 6], [40, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    let error = shell_error(&s, id).expect("the original straight edge is gone");
    let lost = solidcraft_doc::reselect_lost(&error).expect("the message says what is gone");
    assert!(error.contains("Fillet1") && error.contains("reselect"), "{error}");
    assert!(lost.contains("side face of \"Extrude3\""), "{error}");
    for feature in &s.doc.features {
        assert!(!lost.contains(&format!("F{}:", feature.id)), "{error}");
    }
}

const REPLACE_PICK: &str = "timeline.replace_reference";

fn reopen_repaired(s: &Session) -> Session {
    crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap())
}

#[test]
fn inspecting_the_edited_l_plate_lists_every_missing_pick_in_input_order() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Outline"}));
    run(&mut s, "sketch.line", json!({"points":[[0,0],[100,0],[100,40],[60,40],[60,70],[0,70]],"closed":true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":"Outline","distance":15,"operation":"new_body","name":"Plate","body_name":"Bracket"}));
    let edges = [[100, 40, 7], [60, 40, 7], [60, 70, 7], [0, 70, 7]];
    let sides = [[80, 40, 7], [60, 55, 7]];
    run(&mut s, "solid.fillet", json!({"edges":edges,"radius":"5 mm","name":"Corner rounds"}));
    run(&mut s, "solid.draft", json!({"faces":sides,"neutral":"XY","angle":"2 deg","name":"Side draft"}));
    run(&mut s, "sketch.edit", json!({"sketch":"Outline"}));
    run(&mut s, "sketch.delete", json!({"entities":["l2","l3","l4","l5"]}));
    run(&mut s, "sketch.line", json!({"points":["l1.end",[100,70],"l6.start"]}));
    run(&mut s, "sketch.finish", json!({}));
    let all = run(&mut s, "timeline.inspect", json!({"features":"all"}));
    for (feature, input, kind, points) in [("Corner rounds", "edges", "edge", edges.as_slice()), ("Side draft", "faces", "face", sides.as_slice())] {
        let row = all["features"].as_array().unwrap().iter().find(|f| f["name"] == feature).unwrap();
        let missing = row["lost_references"].as_array().unwrap();
        assert_eq!(missing.len(), points.len(), "{row}");
        for (i, pick) in missing.iter().enumerate() {
            assert_eq!(pick["index"], i);
            assert_eq!(pick["input"], input);
            assert_eq!(pick["kind"], kind);
            assert_eq!(pick["point"], json!(points[i].map(f64::from)));
            assert!(pick["origin"].as_str().unwrap().contains("Outline"), "{pick}");
        }
        let one = run(&mut s, "timeline.inspect", json!({"feature":feature}));
        assert_eq!(one["lost_references"], row["lost_references"]);
    }

    // Repair the four independent slots in one rebuild, without changing their order.
    let mut changes = [[100, 0, 7], [100, 70, 7], [0, 70, 7], [0, 0, 7]]
        .into_iter()
        .enumerate()
        .map(|(index, point)| json!({"from":{"feature":"Corner rounds","input":"edges","index":index},"to":{"body":"Bracket","edge":point}}));
    let mut params = changes.next().unwrap();
    params["also"] = Value::Array(changes.collect());
    let before = s.doc.to_json();
    let result = run(&mut s, REPLACE_PICK, params);
    assert_eq!(result["uses"].as_array().unwrap().len(), 4);
    let repaired = run(&mut s, "timeline.inspect", json!({"feature":"Corner rounds"}));
    assert!(repaired["error"].is_null(), "{repaired}");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn a_missing_middle_chamfer_pick_keeps_its_index_and_a_suppressed_maker_is_not_lost() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Outline"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":10,"name":"Plate","body_name":"Block"}));
    run(&mut s, "solid.chamfer", json!({"edges":[[40,10,10],[20,0,10],[0,10,10]],"body":"Block","distance":1,"name":"Bevel"}));
    run(&mut s, "timeline.suppress", json!({"feature":"Plate","suppressed":true}));
    let suppressed = run(&mut s, "timeline.inspect", json!({"feature":"Bevel"}));
    assert!(suppressed["lost_references"].as_array().is_none_or(Vec::is_empty), "{suppressed}");
    run(&mut s, "timeline.suppress", json!({"feature":"Plate","suppressed":false}));
    run(&mut s, "sketch.edit", json!({"sketch":"Outline"}));
    run(&mut s, "sketch.delete", json!({"entities":["l1"]}));
    run(&mut s, "sketch.line", json!({"points":[[0,0],[20,6],[40,0]]}));
    run(&mut s, "sketch.finish", json!({}));
    let bevel = run(&mut s, "timeline.inspect", json!({"feature":"Bevel"}));
    let lost = bevel["lost_references"].as_array().unwrap();
    assert_eq!(lost.len(), 1, "{bevel}");
    assert_eq!(lost[0]["index"], 1);
    assert_eq!(lost[0]["point"], json!([20.0, 0.0, 10.0]));
}

#[test]
fn inspecting_a_multi_body_blend_keeps_lost_indices_around_suppressed_and_live_picks() {
    let mut s = crate::session();
    for (x, name) in [(0, "Left"), (60, "Hidden"), (120, "Middle"), (180, "Right"), (240, "Last")] {
        run(&mut s, "solid.box", json!({"corner":[x,0,0],"length":40,"width":30,"height":10,"name":name}));
    }
    run(&mut s, "solid.chamfer", json!({"edges":[[20,0,10],[80,0,10],[140,0,10],[200,0,10],[260,0,10]],"distance":1,"name":"Bevel"}));
    let id = s.doc.features.last().unwrap().id;
    let picks = s.reference_inputs(id);
    assert_eq!(picks.len(), 5);
    assert!(picks.iter().all(|pick| pick.body.is_none() && !pick.name.is_empty()));

    // A saved blend with two missing makers and a third that can come back.
    let mut saved = (*s.doc).clone();
    saved.features[1].suppressed = true;
    saved.features.retain(|f| f.name != "Left" && f.name != "Right");
    let mut reopened = crate::session_new(saved);
    let before = reopened.doc.to_json();
    let bevel = run(&mut reopened, "timeline.inspect", json!({"feature":id}));
    assert!(bevel["error"].is_string(), "{bevel}");
    let lost = bevel["lost_references"].as_array().unwrap();
    assert_eq!(lost.len(), 2, "{bevel}");
    for (row, index) in lost.iter().zip([0, 3]) {
        assert_eq!(row["index"], index);
        assert_eq!(row["name"], picks[index].name);
    }
    assert_eq!(reopened.doc.to_json(), before);
}

#[test]
fn a_shell_reports_the_missing_side_without_retargeting_it() {
    let mut s = crate::session();
    let id = block_shelled_at_its_first_side(&mut s);
    replace_first_side(&mut s, [[0.0, 0.0], [40.0, 6.0]]);
    let before = s.doc.to_json();
    let shell = run(&mut s, "timeline.inspect", json!({"feature":id}));
    let lost = shell["lost_references"].as_array().unwrap();
    assert_eq!(lost.len(), 1);
    assert_eq!(lost[0]["input"], "faces");
    assert_eq!(lost[0]["index"], 0);
    assert_eq!(lost[0]["kind"], "face");
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn a_draft_and_fillet_follow_one_face_or_neither_and_undo_together() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length":40,"width":30,"height":10,"body_name":"Block"}));
    run(&mut s, "solid.draft", json!({"faces":[[20,0,5]],"neutral":"XY","angle":"2 deg","body":"Block","name":"Taper"}));
    run(&mut s, "solid.fillet", json!({"faces":["F1:-y"],"radius":1,"body":"Block","name":"Rounds"}));
    let from = json!({"feature":"Taper","input":"faces","index":0,"name":"F1:-y"});
    let to = json!({"body":"Block","face":[20,30,5],"name":"F1:+y"});
    let before = s.doc.to_json();
    let preview = run(&mut s, REPLACE_PICK, json!({"from":from,"to":to,"dry_run":true}));
    assert_eq!(preview["uses"].as_array().unwrap().len(), 2);
    assert_eq!(preview["applied"], false);
    assert_eq!(s.doc.to_json(), before);
    let invalid = json!({"from":from,"to":{"body":"Block","face":[20,15,10]}});
    let failure = s.execute(REPLACE_PICK, &invalid).unwrap_err().to_string();
    assert!(failure.contains("Taper"), "{failure}");
    assert_eq!(s.doc.to_json(), before);
    let applied = run(&mut s, REPLACE_PICK, json!({"from":from,"to":to}));
    assert_eq!(preview["uses"], applied["uses"]);
    let reopened = reopen_repaired(&s);
    for f in &reopened.doc.features[1..] {
        assert_eq!(f.face_names, ["F1:+y"]);
        assert_eq!(shell_error(&reopened, f.id), None);
    }
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn a_pair_of_equal_holes_needs_a_pick_in_both_creation_orders() {
    for order in [[10, 30], [30, 10]] {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane":"XY","name":"Plate outline"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,30]}));
        let old = run(&mut s, "sketch.circle.center", json!({"center":[20,15],"radius":3}))["curves"][0].clone();
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance":8,"body_name":"Plate"}));
        run(&mut s, "solid.chamfer", json!({"edges":[[20,18,8]],"distance":0.5,"body":"Plate","name":"Rim"}));
        run(&mut s, "sketch.edit", json!({"sketch":"Plate outline"}));
        for x in order {
            run(&mut s, "sketch.circle.center", json!({"center":[x,15],"radius":3}));
        }
        run(&mut s, "sketch.delete", json!({"entities":[old]}));
        run(&mut s, "sketch.finish", json!({}));
        let from = json!({"feature":"Rim","input":"edges","index":0});
        let before = s.doc.to_json();
        let preview = run(&mut s, REPLACE_PICK, json!({"from":from,"dry_run":true}));
        assert_eq!(preview["needs_pick"], true);
        assert!(preview["uses"][0]["to"].is_null());
        for to in [
            json!({"body":"Plate","edge":[20,18,8]}),
            json!({"body":"Plate","edge":[30,18,8],"name":"wrong rim"}),
            json!({"body":"Plate","face":[30,18,8]}),
            json!({"body":"Plate","index":0}),
        ] {
            assert!(s.execute(REPLACE_PICK, &json!({"from":from,"to":to})).is_err());
        }
        assert_eq!(s.doc.to_json(), before);
        run(&mut s, REPLACE_PICK, json!({"from":from,"to":{"body":"Plate","edge":[30,18,8]}}));
        let reopened = reopen_repaired(&s);
        let rim = reopened.doc.features.last().unwrap();
        assert_eq!(shell_error(&reopened, rim.id), None);
        let state = reopened.model.state();
        let plate = &state.body("Plate").unwrap().body;
        // A 0.5 mm chamfer removes this point on the top surface at the right hole alone.
        for (x, stays) in [(10.0, true), (30.0, false)] {
            let at = Vec3::new(x, 18.25, 8.0);
            let on = (0..plate.face_count()).any(|i| plate.point_lies_on_face(i, at, 1e-6).unwrap().is_some());
            assert_eq!(on, stays, "hole at {x}, order {order:?}");
        }
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), before);
    }
}

fn reference_plane_heights(s: &mut Session) -> [f64; 3] {
    ["Seat", "Gage", "Control"].map(|name| run(s, "inspect.section", json!({"plane":name}))["section"]["origin"][2].as_f64().unwrap())
}

#[test]
fn replacing_a_base_face_changes_only_the_chosen_planes_even_when_two_coincide() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length":40,"width":30,"height":10,"name":"Base","body_name":"First"}));
    run(&mut s, "solid.box", json!({"length":40,"width":30,"height":16,"corner":[60,0,0],"name":"New base","body_name":"Second"}));
    let ids = [("Seat", 2), ("Gage", 5), ("Control", 8)].map(|(name, offset)| {
        run(&mut s, "construct.plane.offset", json!({"base":{"face":[20,15,10]},"offset":offset,"name":name}));
        s.doc.features.last().unwrap().id
    });
    let from = json!({"feature":"Seat","input":"base","index":0,"name":"F1:+z"});
    let to = json!({"body":"Second","face":[80,15,16],"name":"F2:+z"});
    let mut change = json!({"from":from,"to":to,"features":["Seat","Gage"],"dry_run":true});
    let before = s.doc.to_json();
    let preview = run(&mut s, REPLACE_PICK, change.clone());
    let uses = preview["uses"].as_array().unwrap();
    assert_eq!(uses.len(), 3);
    for (i, row) in uses.iter().enumerate() {
        assert_eq!(row["feature"], ids[i]);
        assert_eq!(row["from"]["name"], "F1:+z");
        assert_eq!(row["selected"], i != 2);
    }
    assert!(uses[2]["to"].is_null());
    for subset in [json!([]), json!(null), json!(["Seat", "Seat"]), json!(["Seat", "Base"])] {
        assert!(s.execute(REPLACE_PICK, &json!({"from":from,"to":to,"features":subset})).is_err());
    }
    assert_eq!(s.doc.to_json(), before);
    change["dry_run"] = json!(false);
    let after = run(&mut s, REPLACE_PICK, change);
    assert_eq!(preview["uses"], after["uses"]);
    let repaired = s.doc.to_json();
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    // Each section is an undoable view change. Measure on a copy to keep the repair redoable.
    assert_eq!(reference_plane_heights(&mut s.scratch()), [12.0, 15.0, 18.0]);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.to_json(), repaired);
    let mut reopened = reopen_repaired(&s);
    assert_eq!(ids.map(|id| reopened.reference_inputs(id)[0].name.clone()), ["F2:+z", "F2:+z", "F1:+z"]);
    assert_eq!(reference_plane_heights(&mut reopened), [18.0, 21.0, 18.0]);
    run(&mut reopened, "timeline.edit", json!({"feature":"New base","set":{"height":"17 mm"}}));
    assert_eq!(reference_plane_heights(&mut reopened), [19.0, 22.0, 18.0]);
}

/// A side made from two sketch lines in one straight line is one face, and a pick on it is saved by
/// the line under it. Its replacement is too, for a face, an edge and the base of a plane.
#[test]
fn a_replacement_on_a_side_of_two_lines_is_saved_by_the_line_picked() {
    for (x, line) in [(10, "F1:side:l1"), (30, "F1:side:l2")] {
        for (command, params, input, from_kind) in [
            ("solid.draft", json!({"faces":[[20,30,5]],"neutral":"XY","angle":"2 deg","body":"Plate","name":"User"}), "faces", "face"),
            ("solid.chamfer", json!({"edges":[[20,30,10]],"distance":1,"body":"Plate","name":"User"}), "edges", "edge"),
            ("construct.plane.offset", json!({"base":{"face":[20,30,5]},"offset":2,"name":"User"}), "base", "face"),
        ] {
            let mut s = crate::session();
            run(&mut s, "sketch.create", json!({"plane":"XY","name":"Outline"}));
            run(&mut s, "sketch.line", json!({"points":[[0,0],[20,0],[40,0],[40,30],[0,30]],"closed":true}));
            run(&mut s, "sketch.finish", json!({}));
            let made = run(&mut s, "solid.extrude", json!({"distance":10,"name":"Plate","body_name":"Plate"}))["feature"].as_u64().unwrap();
            let line = line.replace("F1:", &format!("F{made}:"));
            run(&mut s, command, params);
            let id = s.doc.features.last().unwrap().id;
            let from = json!({"feature":"User","input":input,"index":0});
            let to = json!({"body":"Plate",(from_kind):[x, 0, if from_kind == "edge" { 10 } else { 5 }]});
            let preview = run(&mut s, REPLACE_PICK, json!({"from":from,"to":to,"dry_run":true}));
            let applied = run(&mut s, REPLACE_PICK, json!({"from":from,"to":to}));
            assert_eq!(preview["uses"], applied["uses"], "{command} at {x}");
            let reopened = reopen_repaired(&s);
            assert_eq!(shell_error(&reopened, id), None, "{command} at {x}");
            let name = &reopened.reference_inputs(id)[0].name;
            assert!(name.split('|').any(|face| face == line), "{command} at {x}: {name}");
        }
    }
}

fn replace_seat_support(flush_cover: bool) {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length":40,"width":30,"height":10,"body_name":"First"}));
    run(&mut s, "solid.box", json!({"length":40,"width":30,"height":16,"corner":[60,0,0],"body_name":"Second"}));
    if flush_cover {
        run(&mut s, "solid.box", json!({"length":40,"width":30,"height":5,"corner":[60,0,16],"body_name":"Cover"}));
    }
    run(&mut s, "construct.plane.offset", json!({"base":{"face":[20,15,10]},"offset":2,"name":"Seat"}));
    let id = s.doc.features.last().unwrap().id;
    if !flush_cover {
        run(&mut s, "solid.shell", json!({"faces":[[80,15,16]],"body":"Second","thickness":1}));
    }
    let at = Vec3::new(80.0, 15.0, 16.0);
    let holds = |state: &solidcraft_doc::ModelState, body: &str| {
        let solid = &state.body(body).unwrap().body;
        (0..solid.face_count()).any(|i| solid.point_lies_on_face(i, at, 1e-6).unwrap().is_some())
    };
    assert!(holds(&s.model.state_before(id), "Second"));
    assert_eq!(holds(&s.model.state(), "Second"), flush_cover);
    if flush_cover {
        assert!(holds(&s.model.state_before(id), "Cover"));
    }
    let from = json!({"feature":id,"input":"base","index":0});
    let to = json!({"body":"Second","face":[80,15,16],"name":"F2:+z"});
    let before = s.doc.to_json();
    let preview = run(&mut s, REPLACE_PICK, json!({"from":from,"to":to,"dry_run":true}));
    assert_eq!(s.doc.to_json(), before);
    let applied = run(&mut s, REPLACE_PICK, json!({"from":from,"to":to}));
    assert_eq!(preview["uses"], applied["uses"]);
    let mut reopened = reopen_repaired(&s);
    let pick = reopened.reference_inputs(id).pop().unwrap();
    assert_eq!(pick.body.as_deref(), Some("Second"));
    assert_eq!(pick.name, "F2:+z");
    assert_eq!(run(&mut reopened, "inspect.section", json!({"plane":"Seat"}))["section"]["origin"][2], 18.0);
}

#[test]
fn replacing_a_plane_base_uses_the_picked_body_at_a_flush_interface() {
    replace_seat_support(true);
}

#[test]
fn replacing_a_plane_base_uses_the_face_before_a_later_shell_opens_it() {
    replace_seat_support(false);
}

#[test]
fn replacement_rejects_stale_wrong_body_ambiguous_and_mechanically_incompatible_picks_atomically() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length":40,"width":30,"height":10,"body_name":"First"}));
    run(&mut s, "solid.box", json!({"length":40,"width":30,"height":16,"corner":[60,0,0],"body_name":"Other"}));
    run(&mut s, "solid.chamfer", json!({"edges":[[20,0,10]],"body":"First","distance":1,"name":"Bevel"}));
    run(&mut s, "solid.draft", json!({"faces":[[20,30,5]],"neutral":"XY","angle":"2 deg","body":"First","name":"Side"}));
    let from = json!({"feature":"Bevel","input":"edges","index":0});
    let to = json!({"body":"First","edge":[20,0,0]});
    let before = s.doc.to_json();
    for invalid in [
        json!({"from":from}),
        json!({"from":from,"to":{"body":"Other","edge":[80,0,16]}}),
        json!({"from":from,"to":{"body":"First","edge":[0,0,0]}}),
        json!({"from":from,"to":{"body":"First","edge":[20,0,0],"face":[20,0,5]}}),
        json!({"from":from,"to":{"body":"First","edge":[20,0,0],"path":[44]}}),
        json!({"from":{"feature":"Bevel","input":"edges","index":0,"name":"stale"},"to":to}),
        json!({"from":from,"to":to,"also":[{"from":from,"to":to}]}),
    ] {
        assert!(s.execute(REPLACE_PICK, &invalid).is_err(), "{invalid}");
    }
    let second = json!({"from":{"feature":"Side","input":"faces","index":0},"to":{"body":"First","face":[20,15,10]}});
    let error = s.execute(REPLACE_PICK, &json!({"from":from,"to":to,"also":[second]})).unwrap_err();
    assert!(error.to_string().contains("Side"), "{error}");
    assert_eq!(s.doc.to_json(), before);
    s.active_occurrence_path = Some(vec![44]);
    assert!(s.execute(REPLACE_PICK, &json!({"from":from,"to":to})).is_err());
    assert_eq!(s.doc.to_json(), before);
}

/// Regression for #42312: on a sheet-metal part with tear-relief edge flanges, fillet A is
/// absorbed onto the sheet and geometric naming falls back for the tear-slit walls, which lie
/// back-to-back with opposite-facing bend end faces. Breaking near-ties by face normal keeps
/// untouched faces from failing to match and being misnamed after fillet A, so fillet B keeps its
/// tab corner edge when length parameter L changes.
#[test]
fn sheet_metal_fillet_keeps_untouched_tear_relief_face_names_across_length_changes() {
    let build = |setback: &str| {
        let mut s = crate::session();
        run(&mut s, "parameters.add", json!({"name": "L", "expression": "1000 mm"}));
        run(&mut s, "sheet.manage_rules", json!({"active": true, "bend_radius": "1 mm", "k_factor": 0.3, "name": "R1", "thickness": "2 mm"}));
        run(
            &mut s,
            "sketch.create",
            json!({"name": "S1", "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "project_edges": false}),
        );
        run(&mut s, "sketch.line", json!({"points": [[0, 65], [0, 0], [100, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(
            &mut s,
            "sheet.flange",
            json!({"curves": ["l1", "l2"], "distance": "L/2", "name": "Base", "orientation": "side2", "sketch": "S1", "type": "contour", "symmetric": true}),
        );
        run(
            &mut s,
            "sketch.create",
            json!({"name": "T1", "plane": {"origin": [100, 2, "L/2"], "x_dir": [1, 0, 0], "y_dir": [0, 0, -1]}, "project_edges": false}),
        );
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [70, 0], [70, 90], [0, 90]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.tab", json!({"name": "TabT1", "sketch": "T1"}));
        run(
            &mut s,
            "sketch.create",
            json!({"name": "T2", "plane": {"origin": [100, 2, "-L/2+90 mm"], "x_dir": [1, 0, 0], "y_dir": [0, 0, -1]}, "project_edges": false}),
        );
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [70, 0], [70, 90], [0, 90]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.tab", json!({"name": "TabT2", "sketch": "T2"}));
        run(
            &mut s,
            "sheet.flange",
            json!({
                "angle": "90 deg",
                "bend_relief_shape": "tear",
                "edges": [[86, 2, 500], [86, 2, -500]],
                "end_setback": setback,
                "start_setback": setback,
                "height": "60 mm",
                "height_from": "inner",
                "name": "Ends",
                "position": "inside",
                "type": "edge"
            }),
        );
        run(&mut s, "solid.fillet", json!({"edges": [[1, 65, 500]], "name": "A", "radius": "5 mm"}));
        s
    };
    for setback in ["0.1 mm", "0.5 mm", "1 mm"] {
        let mut s = build(setback);
        let mut names_at_1000: Option<Vec<String>> = None;
        for length in ["1000 mm", "1050 mm", "1100 mm", "950 mm"] {
            run(&mut s, "parameters.change", json!({"name": "L", "expression": length}));
            let mut names: Vec<String> = faces(&mut s, "Body1").into_iter().filter_map(|f| f["name"].as_str().map(str::to_string)).collect();
            names.sort();
            let blends: Vec<&String> = names.iter().filter(|n| n.contains(":blend(")).collect();
            assert_eq!(blends.len(), 1, "setback={setback} L={length}: unexpected blend faces: {blends:?}");
            if setback == "0.1 mm" {
                match &names_at_1000 {
                    None => names_at_1000 = Some(names),
                    Some(expected) if length == "1050 mm" => assert_eq!(&names, expected, "L=1050 mm changed face names after fillet A"),
                    Some(_) => {}
                }
            }
        }
    }
    let mut s = build("0.1 mm");
    let b = run(&mut s, "solid.fillet", json!({"edges": [[170, 1, 410]], "name": "B", "radius": "20 mm"}))["feature"].as_u64().unwrap();
    // Stay above ~983 mm here: below that length Ends's own geometric tolerance (size * 1e-4)
    // drops below the 0.1 mm tear setback, so Ends itself drops the `#1` piece even without A.
    for length in ["1050 mm", "1010 mm", "1100 mm", "1200 mm", "990 mm"] {
        run(&mut s, "parameters.change", json!({"name": "L", "expression": length}));
        assert_eq!(shell_error(&s, b), None, "L={length}: fillet B lost its edge");
    }
}
