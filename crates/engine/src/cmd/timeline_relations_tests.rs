use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params).unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn id(s: &Session, name: &str) -> u64 {
    s.doc.features.iter().find(|f| f.name == name).map(|f| f.id).unwrap_or_else(|| panic!("no feature {name}"))
}

/// The names of the nodes at `level`, in timeline order.
fn at(r: &Value, level: i64) -> Vec<String> {
    r["nodes"].as_array().unwrap().iter().filter(|n| n["level"] == level).map(|n| n["name"].as_str().unwrap().to_string()).collect()
}

/// Why `parent` is a parent of `child`, from the answer's edges.
fn kinds(s: &Session, r: &Value, parent: &str, child: &str) -> Vec<String> {
    let (p, c) = (id(s, parent), id(s, child));
    r["edges"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["parent"] == p && e["child"] == c)
        .map(|e| e["kinds"].as_array().unwrap().iter().map(|k| k.as_str().unwrap().to_string()).collect())
        .unwrap_or_default()
}

/// A plate with a fillet on an edge and a hole in its top: both are its children, the fillet by
/// the edge it rounds and the hole by the face it starts on. Each has the plate as its parent.
#[test]
fn a_fillet_and_a_hole_are_children_of_the_box_they_are_on() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "name": "Plate"}));
    run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 10]], "radius": 2, "name": "Round"}));
    run(&mut s, "solid.hole", json!({"position": [10, 15, 10], "direction": [0, 0, -1], "diameter": 4, "name": "Bore"}));
    let (undo, revision) = (s.undo.len(), s.revision);
    let r = run(&mut s, "timeline.relations", json!({"feature": "Plate"}));
    assert_eq!(r["centre"], id(&s, "Plate"));
    assert_eq!(at(&r, 0), ["Plate"]);
    assert_eq!(at(&r, 1), ["Round", "Bore"], "{r}");
    assert!(at(&r, -1).is_empty(), "a box on the origin has no feature above it: {r}");
    assert!(kinds(&s, &r, "Plate", "Round").contains(&"edge".to_string()), "{r}");
    assert!(kinds(&s, &r, "Plate", "Bore").contains(&"face".to_string()), "{r}");

    let fillet = run(&mut s, "timeline.relations", json!({"feature": "Round"}));
    assert_eq!(at(&fillet, -1), ["Plate"], "{fillet}");
    assert!(at(&fillet, 1).is_empty(), "nothing is built on the fillet: {fillet}");
    // Nothing is changed: no undo step, and the design keeps its revision.
    assert_eq!((s.undo.len(), s.revision), (undo, revision));
}

/// A sketch on XY, extruded: the extrude's parent is the sketch, and the sketch's is the origin
/// plane XY.
#[test]
fn an_extrude_is_built_on_its_sketch_and_the_sketch_on_the_origin_plane() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Outline", "profiles": [{"point": [5, 5]}], "distance": 5, "name": "Pad"}));
    let r = run(&mut s, "timeline.relations", json!({"feature": "Pad"}));
    assert_eq!(at(&r, -1), ["Outline"], "{r}");
    assert_eq!(kinds(&s, &r, "Outline", "Pad"), ["sketch"], "{r}");
    let sketch = run(&mut s, "timeline.relations", json!({"feature": "Outline"}));
    assert_eq!(sketch["origins"], json!([{"name": "XY", "level": -1, "children": [id(&s, "Outline")]}]), "{sketch}");
    assert_eq!(at(&sketch, 1), ["Pad"]);
}

/// A plane offset from a face of a block, and a sketch on that plane: the sketch's parent is the
/// plane (construction), whose parent is the block (face). Two levels up from the sketch reach
/// the block; one level stops at the plane.
#[test]
fn a_sketch_on_a_plane_on_a_face_reaches_the_block_two_levels_up() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "name": "Block"}));
    run(&mut s, "construct.plane.offset", json!({"base": {"face": [10, 10, 20]}, "offset": 5, "name": "Shelf"}));
    run(&mut s, "sketch.create", json!({"plane": "Shelf", "name": "Mark"}));
    run(&mut s, "sketch.circle.center", json!({"center": [10, 10], "radius": 3}));
    run(&mut s, "sketch.finish", json!({}));
    let one = run(&mut s, "timeline.relations", json!({"feature": "Mark"}));
    assert_eq!(at(&one, -1), ["Shelf"], "{one}");
    assert!(at(&one, -2).is_empty(), "one level by default: {one}");
    assert_eq!(kinds(&s, &one, "Shelf", "Mark"), ["construction"], "{one}");
    let two = run(&mut s, "timeline.relations", json!({"feature": "Mark", "parents": 2}));
    assert_eq!(at(&two, -2), ["Block"], "{two}");
    assert_eq!(kinds(&s, &two, "Block", "Shelf"), ["face"], "{two}");
    let down = run(&mut s, "timeline.relations", json!({"feature": "Block", "children": 2}));
    assert_eq!(at(&down, 1), ["Shelf"], "{down}");
    assert_eq!(at(&down, 2), ["Mark"], "{down}");
}

/// A feature that is not there, a depth of 0 or past the limit, or a depth that is not a whole
/// number is refused by name.
#[test]
fn bad_features_and_depths_are_refused_by_name() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "name": "A"}));
    for (params, word) in [
        (json!({"feature": "Nope"}), "Nope"),
        (json!({"feature": 99999}), "99999"),
        (json!({}), "feature"),
        (json!({"feature": "A", "parents": 0}), "parents"),
        (json!({"feature": "A", "children": 1001}), "children"),
        (json!({"feature": "A", "parents": 1.5}), "parents"),
        (json!({"feature": "A", "children": "all"}), "children"),
    ] {
        let e = s.execute("timeline.relations", &params).expect_err(&params.to_string()).to_string();
        assert!(e.contains(word), "{params}: {e}");
    }
    assert!(s.execute("timeline.relations", &json!({"feature": "A", "parents": 1000, "children": 1000})).is_ok());
}

/// `order` takes true or false: anything else is refused, not read as false.
#[test]
fn a_non_boolean_order_is_refused() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "name": "A"}));
    for order in [json!("true"), json!(1)] {
        let e = s.execute("timeline.relations", &json!({"feature": "A", "order": order})).expect_err(&order.to_string()).to_string();
        assert!(e.contains("order"), "{order}: {e}");
    }
    for order in [json!(true), json!(false), Value::Null] {
        assert!(s.execute("timeline.relations", &json!({"feature": "A", "order": order})).is_ok(), "{order}");
    }
}

/// Two sketches on XY, the second projecting a curve of the first: XY is the second's origin one
/// level up, and stays there when two levels are asked for and the first sketch reaches it too.
#[test]
fn an_origin_reached_two_ways_stays_at_its_nearest_level() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "First"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    let first = id(&s, "First");
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Second"}));
    run(&mut s, "sketch.project", json!({"refs": [{"sketch": first, "curve": "l1"}]}));
    run(&mut s, "sketch.finish", json!({}));
    let second = id(&s, "Second");
    for parents in [1, 2] {
        let r = run(&mut s, "timeline.relations", json!({"feature": "Second", "parents": parents}));
        assert_eq!(at(&r, -1), ["First"], "{r}");
        let xy = r["origins"].as_array().and_then(|o| o.iter().find(|o| o["name"] == "XY")).unwrap_or_else(|| panic!("XY: {r}"));
        assert_eq!(xy["level"], json!(-1), "parents {parents}: {r}");
        assert!(xy["children"].as_array().is_some_and(|c| c.contains(&json!(second))), "{r}");
    }
}

/// A plane on a certified face keeps its parent through the face's anchor, also without the
/// persistent name older references carry.
#[test]
fn a_plane_on_an_anchored_face_without_a_name_keeps_its_parent() {
    use solidcraft_doc::{FeatureKind, PlaneRef};
    fn face(p: &mut PlaneRef) -> Option<&mut PlaneRef> {
        match p {
            PlaneRef::Face { .. } => Some(p),
            PlaneRef::Offset { base, .. } | PlaneRef::Flipped { base, .. } => face(base),
            _ => None,
        }
    }
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "name": "Block"}));
    run(&mut s, "construct.plane.offset", json!({"base": {"face": [10, 10, 20]}, "offset": 5, "name": "Shelf"}));
    let shelf = id(&s, "Shelf");
    let doc = std::sync::Arc::make_mut(&mut s.doc);
    let f = doc.features.iter_mut().find(|f| f.id == shelf).expect("Shelf");
    let FeatureKind::ConstructionPlane { plane } = &mut f.kind else { panic!("Shelf is a plane: {:?}", f.kind) };
    let Some(PlaneRef::Face { name, anchor, .. }) = face(plane) else { panic!("on a face: {plane:?}") };
    assert!(anchor.is_some(), "Offset Plane certifies the face it is on");
    *name = None;
    let r = run(&mut s, "timeline.relations", json!({"feature": "Shelf"}));
    assert_eq!(at(&r, -1), ["Block"], "{r}");
}
