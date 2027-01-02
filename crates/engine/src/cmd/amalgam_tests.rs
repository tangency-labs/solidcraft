//! Amalgam Tag: labeling a tool design's bodies, and what the tag refuses.
use crate::Session;
use serde_json::{Value, json};
use solidcraft_doc::{AlignFrame, BodyName, FeatureKind};

fn run(s: &mut Session, command: &str, p: Value) -> Value {
    s.execute(command, &p).unwrap_or_else(|e| panic!("{command} {p}: {e}"))
}

fn refused(s: &mut Session, p: Value) -> String {
    let features = s.doc.features.len();
    let e = match s.execute("solid.amalgam_tag", &p) {
        Ok(v) => panic!("{p} was accepted: {v}"),
        Err(e) => e.to_string(),
    };
    assert_eq!(s.doc.features.len(), features, "a refused tag leaves the timeline as it was ({p})");
    e
}

fn volume(s: &Session, body: &str) -> f64 {
    let b = s.model.state().body(body).map(|b| b.body.clone()).unwrap_or_else(|| panic!("no body {body}"));
    solidcraft_kernel::measure(&b).unwrap().volume
}

fn names(list: &[&str]) -> Vec<BodyName> {
    list.iter().map(|n| BodyName::from(*n)).collect()
}

/// A tool design: `Pocket` (20 x 20 x 6) to cut, `Boss` (10 x 10 x 12) to join, `Insert`
/// (8 x 8 x 8) to come in on its own, apart from each other.
fn tool() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 6, "body_name": "Pocket"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 12, "corner": [40, 0, 0], "body_name": "Boss", "operation": "new"}));
    run(&mut s, "solid.box", json!({"length": 8, "width": 8, "height": 8, "corner": [80, 0, 0], "body_name": "Insert", "operation": "new"}));
    s
}

fn tag_of(s: &Session, id: u64) -> (Vec<BodyName>, Vec<BodyName>, Vec<BodyName>) {
    match &s.doc.feature(id).unwrap().kind {
        FeatureKind::AmalgamTag { remove, add, new, .. } => (remove.clone(), add.clone(), new.clone()),
        k => panic!("not a tag: {k:?}"),
    }
}

/// The tag records each body under its role, takes the feature's name as its own, and leaves
/// every body as it was: the same bodies, the same volumes (2,400, 1,200 and 512 mm³).
#[test]
fn a_tag_labels_bodies_and_changes_no_geometry() {
    let mut s = tool();
    let r = run(&mut s, "solid.amalgam_tag", json!({"remove": "Pocket", "add": ["Boss"], "new": ["Insert"], "name": "Hinge cup"}));
    let id = r["feature"].as_u64().unwrap();
    assert_eq!(tag_of(&s, id), (names(&["Pocket"]), names(&["Boss"]), names(&["Insert"])));
    assert_eq!(s.doc.feature(id).unwrap().name, "Hinge cup");
    assert!(s.model.result(id).unwrap().error.is_none());
    assert_eq!(s.model.state().bodies.len(), 3);
    for (body, v) in [("Pocket", 2400.0), ("Boss", 1200.0), ("Insert", 512.0)] {
        assert!((volume(&s, body) - v).abs() < 1e-6, "{body}: {} != {v}", volume(&s, body));
    }
    // A tag may use any of the roles alone, and a design may hold several tags.
    run(&mut s, "solid.amalgam_tag", json!({"new": "Insert", "name": "Insert only"}));
    assert_eq!(s.doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::AmalgamTag { .. })).count(), 2);
}

/// What a tag can't use is refused, naming it, and the timeline is left as it was.
#[test]
fn a_tag_refuses_what_it_cannot_use() {
    let mut s = tool();
    assert!(refused(&mut s, json!({})).contains("tag at least one body"));
    assert!(refused(&mut s, json!({"remove": []})).contains("tag at least one body"));
    assert!(refused(&mut s, json!({"remove": "Ghost"})).contains("`Ghost`"));
    let both = refused(&mut s, json!({"remove": "Pocket", "add": "Pocket"}));
    assert!(both.contains("`Pocket` is tagged both Remove and Add"), "{both}");
    let twice = refused(&mut s, json!({"new": ["Insert", "Insert"]}));
    assert!(twice.contains("`Insert` is tagged New twice"), "{twice}");
    assert!(refused(&mut s, json!({"new": "Insert", "sea": 1})).contains("`sea`"));
    // A surface body (an open tube) can't be cut or joined, but it can come in on its own.
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Square"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [120, 0], "p1": [130, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Square", "distance": "10 mm", "name": "Tube", "body_name": "Tube"}));
    let open = refused(&mut s, json!({"remove": "Tube"}));
    assert!(open.contains("`Tube` does not enclose a volume: Remove bodies are cut"), "{open}");
    assert!(refused(&mut s, json!({"add": "Tube"})).contains("Add bodies are joined"));
    run(&mut s, "solid.amalgam_tag", json!({"new": "Tube"}));
}

/// A tagged body that is renamed keeps its role under its new name.
#[test]
fn a_tag_follows_a_renamed_body() {
    let mut s = tool();
    let id = run(&mut s, "solid.amalgam_tag", json!({"remove": "Pocket", "add": "Boss"}))["feature"].as_u64().unwrap();
    run(&mut s, "body.rename", json!({"body": "Pocket", "name": "Cup bore"}));
    assert_eq!(tag_of(&s, id).0, names(&["Cup bore"]));
    assert!(s.model.result(id).unwrap().error.is_none());
}

/// A tag is saved with the design and comes back as it was.
#[test]
fn a_tag_is_saved_and_read_back() {
    let mut s = tool();
    let id = run(&mut s, "solid.amalgam_tag", json!({"remove": "Pocket", "add": "Boss", "new": "Insert", "name": "Hinge cup"}))["feature"]
        .as_u64()
        .unwrap();
    let bytes = solidcraft_io::write_design(&s.doc).unwrap();
    let text = String::from_utf8(bytes.clone()).unwrap();
    assert!(text.contains("\"type\":\"amalgam_tag\"") || text.contains("\"type\": \"amalgam_tag\""), "{text}");
    let back = solidcraft_io::read_design(&bytes).unwrap();
    let f = back.feature(id).unwrap();
    assert_eq!(f.name, "Hinge cup");
    assert!(matches!(&f.kind, FeatureKind::AmalgamTag { remove, add, new, seat: None }
        if *remove == names(&["Pocket"]) && *add == names(&["Boss"]) && *new == names(&["Insert"])));
}

/// The seat is the tool's origin, a frame found on the tool design: a sketch point, or a joint
/// origin picked on a body (here the center of `Boss`'s top, at (45, 5, 12)). A seat that isn't
/// there is refused, naming it.
#[test]
fn a_tag_takes_a_seat() {
    let mut s = tool();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Seat"}));
    run(&mut s, "sketch.point", json!({"point": [10, 10], "id": "o"}));
    run(&mut s, "sketch.finish", json!({}));
    let id = run(&mut s, "solid.amalgam_tag", json!({"remove": "Pocket", "seat": {"sketch": "Seat", "point": "o"}}))["feature"].as_u64().unwrap();
    assert!(
        matches!(&s.doc.feature(id).unwrap().kind, FeatureKind::AmalgamTag { seat: Some(AlignFrame::SketchPoint { point, .. }), .. } if point == "o")
    );
    let on_face = run(&mut s, "solid.amalgam_tag", json!({"add": "Boss", "seat": {"face": [45, 5, 12]}}))["feature"].as_u64().unwrap();
    assert!(matches!(&s.doc.feature(on_face).unwrap().kind, FeatureKind::AmalgamTag { seat: Some(AlignFrame::Origin { .. }), .. }));
    assert!(s.model.result(on_face).unwrap().error.is_none());
    let missing = refused(&mut s, json!({"remove": "Pocket", "seat": {"sketch": "Seat", "point": "nowhere"}}));
    assert!(missing.contains("nowhere"), "{missing}");
}

/// Editing uses the same role and seat checks as creating a tag, before it changes the
/// timeline. A valid role edit leaves the box volumes 20*20*6 and 10*10*12 unchanged.
#[test]
fn a_tag_edit_checks_roles_and_seat_before_it_changes_the_timeline() {
    let mut s = tool();
    let id = run(&mut s, "solid.amalgam_tag", json!({"remove": "Pocket"}))["feature"].as_u64().unwrap();
    for (set, reason) in [
        (json!({"remove": []}), "tags no body"),
        (json!({"add": ["Pocket"]}), "both Remove and Add"),
        (json!({"remove": ["Ghost"]}), "Ghost"),
        (json!({"seat": {"type": "sketch_point", "sketch": 999999, "point": "missing"}}), "seat"),
    ] {
        let before = s.doc.to_json();
        let error = s.execute("timeline.edit", &json!({"feature": id, "set": set})).unwrap_err().to_string();
        assert!(error.contains(reason), "{error}");
        assert_eq!(s.doc.to_json(), before, "a refused edit changes nothing");
    }
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"remove": [], "add": ["Boss"]}}));
    assert_eq!(tag_of(&s, id), (Vec::new(), names(&["Boss"]), Vec::new()));
    assert!(s.model.result(id).unwrap().error.is_none());
    assert!((volume(&s, "Pocket") - 2400.0).abs() < 1e-6);
    assert!((volume(&s, "Boss") - 1200.0).abs() < 1e-6);
}

/// A seat on another component is refused in an edit as it is in a new tag, for a sketch point
/// and for a joint origin.
#[test]
fn a_tag_edit_refuses_a_seat_on_another_component() {
    let mut s = tool();
    run(&mut s, "component.create", json!({"name": "Other"}));
    let occurrence = s.doc.occurrences.last().unwrap().id;
    let sketch = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Away"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.point", json!({"point": [10, 10], "id": "o"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let id = run(&mut s, "solid.amalgam_tag", json!({"remove": "Pocket"}))["feature"].as_u64().unwrap();
    let snap = solidcraft_doc::joints::Snap::Point { point: cad_values::Vec3::ZERO, z: None, x: None, slot_faces: None };
    let origin = Box::new(solidcraft_doc::joints::JointOrigin::new(occurrence, snap));
    for seat in [AlignFrame::SketchPoint { sketch: solidcraft_doc::SketchId(sketch), point: "o".into() }, AlignFrame::Origin { origin }] {
        let before = s.doc.to_json();
        let error = s.execute("timeline.edit", &json!({"feature": id, "set": {"seat": seat}})).unwrap_err().to_string();
        assert!(error.contains("another component"), "{error}");
        assert_eq!(s.doc.to_json(), before, "a refused edit changes nothing");
    }
}

/// A body name with spaces around it is found, as in every command that names bodies.
#[test]
fn a_tag_finds_a_body_named_with_spaces_around_it() {
    let mut s = tool();
    let id = run(&mut s, "solid.amalgam_tag", json!({"remove": " Pocket", "add": ["Boss "], "new": " Insert "}))["feature"].as_u64().unwrap();
    assert_eq!(tag_of(&s, id), (names(&["Pocket"]), names(&["Boss"]), names(&["Insert"])));
}

/// A file whose tagged body has gone still loads, and its tag names the missing body when
/// rebuilt. Loading a broken reference never silently tags another body.
#[test]
fn a_tag_reports_a_body_missing_from_a_saved_design() {
    let mut s = tool();
    let id = run(&mut s, "solid.amalgam_tag", json!({"remove": "Pocket"}))["feature"].as_u64().unwrap();
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let tag = saved["features"].as_array_mut().unwrap().iter_mut().find(|f| f["id"] == id).unwrap();
    tag["remove"] = json!(["Lost pocket"]);
    *s.doc_mut() = solidcraft_doc::Document::from_json(&serde_json::to_string(&saved).unwrap()).unwrap();
    s.refresh();
    let error = s.model.result(id).unwrap().error.as_ref().unwrap().to_string();
    assert!(error.contains("Lost pocket"), "{error}");
}

/// The additive tag format does not change an existing design's feature definitions. The
/// independent 7*11*3 mm box still encloses 231 mm³ after writing and opening it.
#[test]
fn a_design_without_a_tag_keeps_its_features_when_saved_and_opened() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 7, "width": 11, "height": 3, "body_name": "Plate"}));
    let before: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let bytes = solidcraft_io::write_design(&s.doc).unwrap();
    let doc = solidcraft_io::read_design(&bytes).unwrap();
    let after: Value = serde_json::from_str(&doc.to_json()).unwrap();
    assert_eq!(before["features"], after["features"]);
    assert!(!doc.features.iter().any(|f| matches!(f.kind, FeatureKind::AmalgamTag { .. })));
    *s.doc_mut() = doc;
    s.refresh();
    assert!((volume(&s, "Plate") - 231.0).abs() < 1e-6);
}
