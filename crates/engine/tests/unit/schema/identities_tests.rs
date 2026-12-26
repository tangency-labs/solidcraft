//! `model.identities` (#36632): the lasting ids of a small assembly, against the values pinned in
//! `solidcraft_doc::ids::lasting`, which were worked out apart from this code.

use std::collections::BTreeSet;

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::Document;
use solidcraft_doc::ids::ObjectId;
use solidcraft_doc::ids::lasting::{DesignKey, Requirement};

use super::{Identities, IdentitiesParams};
use crate::Session;
use crate::schema::tests::{assert_keys, conforms};
use crate::schema::{input_schema_for, output_schema_for};

const KEY: &str = "014d2pf2db9qqr28t5cy4tqkff";

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// `model.identities` with [`KEY`] and the keys of `p`, the reply checked against its schema.
fn identities(s: &mut Session, mut p: Value) -> Value {
    p["key"] = json!(KEY);
    let reply = run(s, "model.identities", p);
    let schema = output_schema_for::<Identities>();
    let schema = schema.as_value();
    assert!(conforms(schema, schema, &reply), "{reply} doesn't match {schema}");
    reply
}

fn list<'a>(reply: &'a Value, which: &str) -> &'a [Value] {
    reply[which].as_array().unwrap()
}

/// The id of the one entry of `reply` with these values.
fn id_of(reply: &Value, want: Value) -> String {
    let has = |item: &&Value| want.as_object().unwrap().iter().all(|(k, v)| item[k] == *v);
    let found: Vec<&Value> = list(reply, "items").iter().filter(has).collect();
    assert_eq!(found.len(), 1, "{want}: {reply}");
    found[0]["id"].as_str().unwrap().to_string()
}

fn session_of(doc: Document) -> Session {
    let mut s = crate::session_new(doc);
    s.refresh();
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results.iter().filter_map(|r| r.error.clone()).collect::<Vec<_>>());
    s
}

/// A bracket (component 5) of 80 × 60 × 12 mm with two equal ⌀6 bores and `more`, placed twice.
fn bracket(more: Vec<Value>) -> Document {
    let bore = |id: u64, x: f64| json!({"id": id, "name": format!("Bore{id}"), "type": "hole", "component": 5, "position": [x, 30.0, 12.0], "direction": [0, 0, -1], "diameter": "6"});
    let mut features =
        vec![json!({"id": 1, "name": "Plate", "type": "box", "component": 5, "corner": [0, 0, 0], "length": "80", "width": "60", "height": "12"})];
    features.extend([bore(2, 20.0), bore(3, 60.0)]);
    features.extend(more);
    let mut doc = Document::new("Assembly");
    doc.components = serde_json::from_value(json!([{"id": 5, "name": "Bracket", "metadata": {"revision": "A"}}])).unwrap();
    doc.occurrences =
        serde_json::from_value(json!([{"id": 8, "component": 5, "name": "Bracket:1"}, {"id": 9, "component": 5, "name": "Bracket:2"}])).unwrap();
    doc.features = serde_json::from_value(Value::Array(features)).unwrap();
    doc.next_id = 100;
    doc
}

#[test]
fn the_schema_takes_what_the_handler_reads() {
    assert_keys(input_schema_for::<IdentitiesParams>(), &["component", "key", "kinds", "limit", "offset"]);
}

/// Every item of the bracket has its pinned id, a bore has one however often the bracket is placed,
/// and no label is part of an id.
#[test]
fn a_bracket_placed_twice_has_the_pinned_ids_and_keeps_them_when_renamed() {
    let doc = bracket(Vec::new());
    let mut s = session_of(doc.clone());
    let (before, steps) = (s.doc.to_json(), s.undo.len());
    let reply = identities(&mut s, json!({}));
    assert_eq!((s.doc.to_json(), s.undo.len()), (before, steps), "nothing is saved");
    for (want, id) in [
        (json!({"kind": "product", "component": 5}), "5b2216c7-0d2b-5103-b02d-6a899a010f45"),
        (json!({"kind": "product", "component": 0}), "67a87209-55c4-568e-8b39-5ca373f347e0"),
        (json!({"kind": "version", "component": 5, "name": "A"}), "3035ffd8-d66d-55e7-87d1-70f6b13f9b7c"),
        (json!({"kind": "placement", "object": 8}), "930341b9-9123-5ad0-9f66-df2d729eb9cf"),
        (json!({"kind": "placement", "object": 9}), "f0eb8644-3779-526a-bf7e-f14645d97dbb"),
        (json!({"kind": "face", "component": 5, "name": "F2:bore:side:0"}), "a75ca08d-a456-515b-a39e-bc4184fe5e28"),
        (json!({"kind": "face", "component": 5, "name": "F3:bore:side:0"}), "64c04f91-9077-5c6c-a0c9-537aa5cc45d9"),
        (json!({"kind": "face", "component": 5, "name": "F1:+z"}), "6701b73b-c270-5478-9e41-f9b0ae5887b0"),
        (json!({"kind": "edge", "component": 5, "name": "F1:+z|F2:bore:side:0"}), "5c6b078d-7f72-5e59-b0d7-9f978a68a733"),
    ] {
        assert_eq!(id_of(&reply, want), id);
    }
    // Two products and their versions, two placements, eight faces, and the edges: twelve of the
    // plate, and two rims and the seam of each bore's wall.
    let count = |kind: &str| list(&reply, "items").iter().filter(|i| i["kind"] == kind).count();
    assert_eq!(["product", "version", "placement", "face", "edge"].map(count), [2, 2, 2, 8, 18], "{reply}");
    assert_eq!((reply["items_total"].as_u64(), reply["without_total"].as_u64(), reply["truncated"].as_bool()), (Some(32), Some(0), Some(false)));
    let ids: BTreeSet<&str> = list(&reply, "items").iter().map(|i| i["id"].as_str().unwrap()).collect();
    assert_eq!(ids.len(), 32, "no two share an id");

    let mut renamed = doc;
    renamed.name = "Machine".into();
    renamed.components[0].name = "Holder".into();
    renamed.occurrences[0].name = "Left".into();
    for (k, feature) in renamed.features.iter_mut().enumerate() {
        feature.name = format!("Renamed {k}");
    }
    let again = identities(&mut session_of(renamed), json!({}));
    let ids = |reply: &Value| list(reply, "items").iter().map(|i| i["id"].clone()).collect::<Vec<_>>();
    assert_eq!(ids(&again), ids(&reply));
}

/// `component` and `kinds` choose, and `limit` and `offset` page both lists while the totals stay.
#[test]
fn the_reply_is_filtered_and_paged() {
    let mut s = session_of(bracket(Vec::new()));
    let faces = identities(&mut s, json!({"component": 5, "kinds": ["face"]}));
    assert_eq!((list(&faces, "items").len(), faces["items_total"].as_u64()), (8, Some(8)));
    let root = identities(&mut s, json!({"component": 0}));
    assert_eq!(list(&root, "items").iter().map(|i| i["kind"].as_str().unwrap()).collect::<Vec<_>>(), ["product", "version"], "{root}");
    let page = |s: &mut Session, offset: usize| identities(s, json!({"component": 5, "kinds": ["face"], "limit": 3, "offset": offset}));
    let mut paged = Vec::new();
    for (offset, more) in [(0, true), (3, true), (6, false)] {
        let page = page(&mut s, offset);
        assert_eq!((page["items_total"].as_u64(), page["truncated"].as_bool()), (Some(8), Some(more)), "{page}");
        paged.extend(list(&page, "items").to_vec());
    }
    assert_eq!(paged, list(&faces, "items"));
    let past = page(&mut s, usize::MAX);
    assert_eq!((list(&past, "items").len(), past["truncated"].as_bool()), (0, Some(false)));
}

/// What has no certain id comes with the reason: the copies of a pattern in two directions and
/// their edges, and a linked component. The pieces of a split face lead to the id it had.
#[test]
fn what_is_not_certain_has_a_reason_and_a_split_face_its_old_id() {
    let grid = json!({"id": 4, "name": "Grid", "type": "pattern", "component": 5, "features": [2], "pattern": {"type": "rectangular",
        "dir1": [1, 0, 0], "count1": "2", "spacing1": "15", "dir2": [0, 1, 0], "count2": "2", "spacing2": "14"}});
    let mut doc = bracket(vec![grid]);
    doc.links.insert(5, solidcraft_doc::DesignLink { path: "bracket.sc".into(), ..Default::default() });
    let reply = identities(&mut session_of(doc), json!({}));
    let without = |kind: &str| list(&reply, "without").iter().filter(|i| i["kind"] == kind).collect::<Vec<_>>();
    // Three copies with a wall each, its two rims and its seam.
    assert_eq!((without("face").len(), without("edge").len()), (3, 9), "{reply}");
    assert!(without("face").iter().all(|i| i["name"].as_str().unwrap().contains("@F4.") && i["reason"].as_str().unwrap().contains("pattern")));
    assert_eq!(id_of(&reply, json!({"kind": "face", "name": "F2:bore:side:0"})), "a75ca08d-a456-515b-a39e-bc4184fe5e28");
    for kind in ["product", "version"] {
        let linked = without(kind);
        assert_eq!((linked.len(), linked[0]["component"].as_u64()), (1, Some(5)), "{reply}");
        assert!(linked[0]["reason"].as_str().unwrap().contains("linked"), "{reply}");
    }

    let slot = json!({"id": 4, "name": "Slot", "type": "box", "component": 5, "corner": [38, -1, 9], "length": "4", "width": "62", "height": "4",
        "operation": "cut"});
    let reply = identities(&mut session_of(bracket(vec![slot])), json!({"kinds": ["face"]}));
    let whole = |i: &&Value| i["whole"] == "6701b73b-c270-5478-9e41-f9b0ae5887b0";
    let pieces: BTreeSet<&str> = list(&reply, "items").iter().filter(whole).map(|i| i["id"].as_str().unwrap()).collect();
    assert_eq!(pieces.len(), 2, "both pieces of the top face: {reply}");
}

/// The frames, datums and dimensions on an annotation plane have the ids the rule gives them.
#[test]
fn requirements_have_ids() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    run(&mut s, "annotation.datum.add", json!({"plane": plane, "controls": {"face": [40, 20, 0]}, "at": [0, -10]}));
    run(
        &mut s,
        "annotation.frame.add",
        json!({"plane": plane, "controls": {"face": [0, 20, 15]}, "at": [50, 20], "characteristic": "perpendicularity", "tolerance_mm": 0.1,
               "datums": [{"letters": "A"}]}),
    );
    let on = &s.doc.annotations.planes[0];
    let (frame, datum) = (on.frames[0].id, on.datums[0].id);
    let key = DesignKey::new(ObjectId::decode(KEY).unwrap()).unwrap();
    let reply = identities(&mut s, json!({"kinds": ["frame", "datum", "dimension"]}));
    assert_eq!(list(&reply, "items").len(), 2, "{reply}");
    let id = |requirement| key.requirement(requirement).unwrap().to_string();
    assert_eq!(id_of(&reply, json!({"kind": "frame", "object": frame})), id(Requirement::Frame(ObjectId::numbered(frame))));
    assert_eq!(id_of(&reply, json!({"kind": "datum", "object": datum})), id(Requirement::Datum(ObjectId::numbered(datum))));
}

/// A key that is none, or that stands for a small number, and wrong filters are refused, each
/// naming what is wrong.
#[test]
fn wrong_parameters_are_refused_by_name() {
    let mut s = session_of(bracket(Vec::new()));
    let numbered = ObjectId::numbered(5).encode();
    for (p, names) in [
        (json!({}), "`key`"),
        (json!({"key": 5}), "`key`"),
        (json!({"key": ""}), "`key`"),
        (json!({"key": &KEY[1..]}), "`key`"),
        (json!({"key": KEY.to_uppercase()}), "`key`"),
        (json!({"key": KEY.replace('q', "u")}), "`key`"),
        (json!({"key": format!("8{}", &KEY[1..])}), "`key`"),
        (json!({"key": "ä".repeat(13)}), "`key`"),
        (json!({"key": numbered}), "`key`"),
        (json!({"key": KEY, "component": 99}), "component 99"),
        (json!({"key": KEY, "component": -1}), "`component`"),
        (json!({"key": KEY, "kinds": ["body"]}), "`kinds"),
        (json!({"key": KEY, "limit": 0}), "`limit`"),
        (json!({"key": KEY, "offset": -1}), "`offset`"),
    ] {
        let error = s.execute("model.identities", &p).unwrap_err().to_string();
        assert!(error.contains(names), "{p}: {error}");
    }
}
