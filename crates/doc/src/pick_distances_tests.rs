//! A feature's thickness that varies, through a build that can't read it.

use serde_json::{Value, json};

use crate::format::{FORMAT, format_string};
use crate::{Document, Feature, FeatureKind};

/// A Thicken of `Sheet` (made by a feature of its own, beside `Other`), 5 thick at (0, 0) and 10
/// at (20, 0).
fn varying() -> Document {
    let mut d = Document::new("Sheets");
    for name in ["Sheet", "Other"] {
        let id = d.add_feature(serde_json::from_value(json!({"type": "patch"})).unwrap(), Some(name)).unwrap();
        d.feature_mut(id).unwrap().body_names = vec![name.into()];
    }
    let kind: FeatureKind = serde_json::from_value(json!({
        "type": "thicken", "bodies": ["Sheet"], "thickness": "5", "operation": "new_body",
        "varying": {"at": [0, 0, 0], "then": [{"at": [20, 0, 0], "size": "10"}]}
    }))
    .unwrap();
    d.add_feature(kind, Some("Slab")).unwrap();
    d
}

fn saved(d: &Document) -> Value {
    serde_json::from_str(&d.to_json()).unwrap()
}

/// `varying` saved, its features then changed by `edit`, as an older build changes what it reads
/// and writes the rest back as it came; and opened again.
fn through_an_older_build(edit: impl Fn(&mut Value)) -> Document {
    let mut file = saved(&varying());
    edit(&mut file["features"]);
    Document::from_json(&file.to_string()).unwrap()
}

fn varies(d: &Document) -> bool {
    matches!(&d.features[2].kind, FeatureKind::Thicken { varying: Some(_), .. })
}

/// The file says what the varying thickness goes with, its sheet by the feature that made it; an
/// open design doesn't, and a file nothing changed opens as it was with nothing said. A Thicken
/// with one thickness says nothing.
#[test]
fn a_varying_thickness_is_saved_with_what_it_goes_with() {
    let d = varying();
    let file = saved(&d);
    let sheet = d.features[0].id;
    assert_eq!(file["features"][2]["distances_saved_with"], json!({"distance": "5", "settings": {"bodies": [[sheet, 0]]}}));
    let opened = through_an_older_build(|_| {});
    assert_eq!(opened.features[2].kind, d.features[2].kind);
    assert!(matches!(&opened.features[2].kind, FeatureKind::Thicken { distances_saved_with: None, .. }));
    assert!(opened.load_warnings.is_empty(), "{:?}", opened.load_warnings);
    assert_eq!(saved(&opened), file);

    let mut one = varying();
    if let FeatureKind::Thicken { varying, .. } = &mut one.features[2].kind {
        *varying = None;
    }
    assert!(saved(&one)["features"][2].get("distances_saved_with").is_none());
}

/// What an older build changes of the thickness, the sheets or the part makes the varying
/// thickness it wrote back a gone feature's: it is dropped, with a warning that names it, and the
/// slab is as thick everywhere as that build showed. The design then saves as one that never
/// varied, also in the file of a format newer than this build's, whose unread fields go back.
#[test]
fn a_varying_thickness_an_older_build_edited_around_is_dropped_with_a_warning() {
    let edits: [(&str, fn(&mut Value)); 4] = [
        ("the thickness", |f| f[2]["thickness"] = json!("7")),
        ("another sheet", |f| f[2]["bodies"] = json!(["Other"])),
        ("a sheet more", |f| f[2]["bodies"] = json!(["Sheet", "Other"])),
        ("another part", |f| f[2]["component"] = json!(1)),
    ];
    for (what, edit) in edits {
        for newer in [false, true] {
            let mut file = saved(&varying());
            file["components"] = json!([{"id": 1, "name": "Part"}]);
            edit(&mut file["features"]);
            if newer {
                file["format"] = json!(format_string(FORMAT + 2));
                file["features"][2]["glow"] = json!(3);
            }
            let opened = Document::from_json(&file.to_string()).unwrap();
            assert!(!varies(&opened), "{what}");
            let [said] = opened.load_warnings.as_slice() else { panic!("{what}: {:?}", opened.load_warnings) };
            assert!(said.starts_with("Slab: changed in an older SolidCraft") && said.contains("(5 mm, 10 mm)"), "{what}: {said}");
            let back = saved(&opened);
            let back = back["features"][2].as_object().unwrap();
            assert!(["varying", "distances_saved_with"].iter().all(|k| !back.contains_key(*k)), "{what}: {back:?}");
            assert_eq!(back.get("glow"), newer.then(|| json!(3)).as_ref(), "{what}");
        }
    }
}

/// What changes neither keeps it: the thickness written as the length it is (as a window gives a
/// stored `5` back), its sheet given another name, half the thickness each way (which a varying one
/// is built with too), and a file that doesn't say what it goes with.
#[test]
fn a_varying_thickness_an_older_build_left_alone_is_kept() {
    let edits: [(&str, fn(&mut Value)); 4] = [
        ("5 mm", |f| f[2]["thickness"] = json!("5 mm")),
        ("a new name", |f| {
            f[0]["body_names"] = json!(["Top"]);
            f[2]["bodies"] = json!(["Top"]);
        }),
        ("symmetric", |f| f[2]["symmetric"] = json!(true)),
        ("no note", |f| {
            f[2].as_object_mut().unwrap().remove("distances_saved_with");
            f[2]["thickness"] = json!("7");
        }),
    ];
    for (what, edit) in edits {
        let opened = through_an_older_build(edit);
        assert!(varies(&opened) && opened.load_warnings.is_empty(), "{what}: {:?}", opened.load_warnings);
    }
}

/// A Thicken given on its own, as its file has it (`timeline.add`), loses its varying thickness
/// and says which sizes: the ids that tell its sheet count from 1 in every design, so one that
/// matches here may be of another design. Its own thickness stays, also one an older build
/// changed. One with one thickness has nothing to lose.
#[test]
fn a_varying_thickness_given_on_its_own_is_dropped_with_a_warning() {
    let file = saved(&varying());
    let settled = |thickness: &str, varies: bool| {
        let mut f = file["features"][2].clone();
        f["thickness"] = json!(thickness);
        let fields = f.as_object_mut().unwrap();
        if !varies {
            fields.remove("varying");
        }
        let saved_with = serde_json::from_value(fields.remove("distances_saved_with").unwrap()).unwrap();
        let mut feature: Feature = serde_json::from_value(f).unwrap();
        let said = crate::settle_recorded(&mut feature, saved_with);
        let FeatureKind::Thicken { thickness: left, varying: None, distances_saved_with: None, .. } = &feature.kind else {
            panic!("one thickness: {:?}", feature.kind)
        };
        assert_eq!(left.as_str(), thickness);
        said
    };
    for (thickness, everywhere) in [("5", "it is 5 mm thick everywhere"), ("7", "it is 7 mm thick everywhere")] {
        let said = settled(thickness, true).unwrap();
        assert!(said.starts_with("the sizes it had (5 mm, 10 mm) are dropped") && said.contains(everywhere), "{said}");
    }
    assert_eq!(settled("5", false), None);
}

/// Distances of another feature that only a newer build can read, and what they go with, go back
/// into the file as they came, whatever this build changes of the feature: that build then sees
/// that they are not the feature's any more. Nothing was dropped here, and nothing says so.
#[test]
fn a_note_on_distances_this_build_cannot_read_goes_back_with_them() {
    let mut d = Document::new("Shells");
    let kind = json!({"type": "surface_offset", "body": "L", "faces": [[10, 0, 5], [20, 10, 5]], "distance": "5"});
    d.add_feature(serde_json::from_value(kind).unwrap(), Some("Each")).unwrap();
    let mut file = saved(&d);
    file["format"] = json!(format_string(FORMAT + 2));
    let own = json!([{"of": 1, "size": "10"}]);
    let note = json!({"distance": "5", "picks": [[10.0, 0.0, 5.0], [20.0, 10.0, 5.0]]});
    file["features"][0]["own"] = own.clone();
    file["features"][0]["distances_saved_with"] = note.clone();
    let mut opened = Document::from_json(&file.to_string()).unwrap();
    assert!(opened.load_warnings.is_empty(), "{:?}", opened.load_warnings);
    if let FeatureKind::SurfaceOffset { distance, .. } = &mut opened.features[0].kind {
        *distance = "7".into();
    }
    let back = &saved(&opened)["features"][0];
    assert_eq!((&back["distance"], &back["own"], &back["distances_saved_with"]), (&json!("7"), &own, &note));
}
