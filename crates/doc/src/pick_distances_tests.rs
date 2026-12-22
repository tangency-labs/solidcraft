//! A feature's distances of its picks' own, through a build that can't read them.

use serde_json::{Value, json};

use crate::format::{FORMAT, format_string};
use crate::{Document, FeatureKind};

/// A Surface Extend of two edges: x = 20 by 5 and y = 20 from 10 at (0, 20) to 12.
fn each() -> Document {
    let mut d = Document::new("Sheets");
    let kind: FeatureKind = serde_json::from_value(json!({
        "type": "surface_extend", "body": "Sheet", "edges": [[20, 10, 0], [10, 20, 0]], "distance": "5",
        "edge_distances": ["10"], "tapers": [{"edge": 1, "end": "12", "from": [0, 20, 0]}], "picks_on_bodies": true
    }))
    .unwrap();
    d.add_feature(kind, Some("Each")).unwrap();
    d
}

fn saved(d: &Document) -> Value {
    serde_json::from_str(&d.to_json()).unwrap()
}

/// `each` saved, its feature then changed by `edit`, as an older build changes what it reads and
/// writes the rest back as it came; and opened again.
fn through_an_older_build(edit: impl Fn(&mut Value)) -> Document {
    let mut file = saved(&each());
    edit(&mut file["features"][0]);
    Document::from_json(&file.to_string()).unwrap()
}

/// The file says what the distances go with, an open design doesn't, and a file nothing changed
/// opens as it was with nothing said. A feature with one distance says nothing.
#[test]
fn distances_of_picks_are_saved_with_what_they_go_with() {
    let d = each();
    let file = saved(&d);
    let note = json!({"distance": "5", "picks": [[20.0, 10.0, 0.0], [10.0, 20.0, 0.0]]});
    assert_eq!(file["features"][0]["distances_saved_with"], note);
    let opened = through_an_older_build(|_| {});
    assert_eq!(opened.features[0].kind, d.features[0].kind);
    assert!(matches!(&opened.features[0].kind, FeatureKind::SurfaceExtend { distances_saved_with: None, .. }));
    assert!(opened.load_warnings.is_empty(), "{:?}", opened.load_warnings);
    assert_eq!(saved(&opened), file);

    let mut one = each();
    if let FeatureKind::SurfaceExtend { edge_distances, tapers, .. } = &mut one.features[0].kind {
        edge_distances.clear();
        tapers.clear();
    }
    assert!(saved(&one)["features"][0].get("distances_saved_with").is_none());
}

/// What an older build changes of the one distance or the picks makes the distances it wrote back
/// a gone feature's: they are dropped, with a warning that names them, and every edge moves by the
/// one distance, as that build showed. The design then saves as one that never had them.
#[test]
fn distances_an_older_build_edited_around_are_dropped_with_a_warning() {
    let edits: [(&str, fn(&mut Value)); 5] = [
        ("the distance", |f| f["distance"] = json!("7")),
        ("the order of the picks", |f| f["edges"] = json!([[10, 20, 0], [20, 10, 0]])),
        ("a pick taken away", |f| f["edges"] = json!([[20, 10, 0]])),
        ("a pick at another point", |f| f["edges"] = json!([[20, 10, 0], [10, 0, 0]])),
        ("up to a plane instead", |f| f["up_to"] = json!({"plane": {"type": "origin", "name": "XY"}})),
    ];
    for (what, edit) in edits {
        let opened = through_an_older_build(edit);
        let FeatureKind::SurfaceExtend { edge_distances, tapers, distances_saved_with, .. } = &opened.features[0].kind else { panic!("{what}") };
        assert!(edge_distances.is_empty() && tapers.is_empty() && distances_saved_with.is_none(), "{what}");
        let [said] = opened.load_warnings.as_slice() else { panic!("{what}: {:?}", opened.load_warnings) };
        assert!(said.starts_with("Each: changed in an older SolidCraft") && said.contains("(5 mm, 10 mm to 12 mm)"), "{what}: {said}");
        let again = Document::from_json(&opened.to_json()).unwrap();
        assert!(again.load_warnings.is_empty(), "{what}: {:?}", again.load_warnings);
        assert!(saved(&opened)["features"][0].get("distances_saved_with").is_none(), "{what}");
    }
}

/// What changes neither keeps them: the distance written as the length it is (as a window gives a
/// stored `5` back), a pick that went through a placement and back (off by 1e-9 mm), a field that
/// isn't theirs, and a file that doesn't say what they go with.
#[test]
fn distances_an_older_build_left_alone_are_kept() {
    let edits: [(&str, fn(&mut Value)); 4] = [
        ("5 mm", |f| f["distance"] = json!("5 mm")),
        ("rounding", |f| f["edges"][0] = json!([20.000000001, 10, 0])),
        ("another field", |f| f["mode"] = json!("tangent")),
        ("no note", |f| {
            f.as_object_mut().unwrap().remove("distances_saved_with");
            f["distance"] = json!("7");
        }),
    ];
    for (what, edit) in edits {
        let opened = through_an_older_build(edit);
        let FeatureKind::SurfaceExtend { edge_distances, tapers, .. } = &opened.features[0].kind else { panic!("{what}") };
        assert_eq!((edge_distances.len(), tapers.len()), (1, 1), "{what}");
        assert!(opened.load_warnings.is_empty(), "{what}: {:?}", opened.load_warnings);
    }
}

/// In a file of a format newer than this build's too: dropped, they are not kept as something this
/// build can't read, which would put them back into the file.
#[test]
fn dropped_distances_do_not_come_back_with_a_newer_builds_file() {
    let mut file = saved(&each());
    file["format"] = json!(format_string(FORMAT + 2));
    file["features"][0]["distance"] = json!("7");
    file["features"][0]["glow"] = json!(3);
    let opened = Document::from_json(&file.to_string()).unwrap();
    assert_eq!(opened.load_warnings.len(), 1, "{:?}", opened.load_warnings);
    let unread = &opened.newer_file.as_ref().unwrap().not_understood;
    assert_eq!(unread, &["field `features[Each].glow`"]);
    let back = saved(&opened);
    let back = back["features"][0].as_object().unwrap();
    assert_eq!(back["glow"], json!(3));
    assert!(["edge_distances", "tapers", "distances_saved_with"].iter().all(|k| !back.contains_key(*k)), "{back:?}");
}
