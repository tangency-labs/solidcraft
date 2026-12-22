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

/// The file says what the varying thickness goes with, its sheet by the feature that made it and
/// by its name; an
/// open design doesn't, and a file nothing changed opens as it was with nothing said. A Thicken
/// with one thickness says nothing.
#[test]
fn a_varying_thickness_is_saved_with_what_it_goes_with() {
    let d = varying();
    let file = saved(&d);
    let sheet = d.features[0].id;
    assert_eq!(file["features"][2]["distances_saved_with"], json!({"distance": "5", "settings": {"bodies": [[sheet, 0]]}, "sheets": ["Sheet"]}));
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

/// A Thicken given on its own (`timeline.add`) is settled against the design it goes into. As its
/// file has it, it keeps its varying thickness there, and in another design whose `Sheet` has a
/// maker of another id; so it does in its own with the sheet given a new name since. One an older
/// build made 7 thick, gave another sheet or moved to another part is dropped and named; so is
/// one whose sheet has another name in another design, which can't be told from another sheet.
#[test]
fn a_varying_thickness_given_on_its_own_is_checked_against_the_design_it_goes_into() {
    let file = saved(&varying());
    let mut its_own = varying();
    let slab = its_own.features.pop().unwrap();
    let mut renamed = its_own.clone();
    renamed.features[0].body_names = vec!["Top".into()];
    let mut another = Document::new("Another");
    for name in ["Base", "Sheet", "Top"] {
        let id = another.add_feature(serde_json::from_value(json!({"type": "patch"})).unwrap(), Some(name)).unwrap();
        another.feature_mut(id).unwrap().body_names = vec![name.into()];
    }
    let as_saved: fn(&mut Value) = |_| {};
    let new_name: fn(&mut Value) = |f| f["bodies"] = json!(["Top"]);
    let cases: [(&str, &Document, fn(&mut Value), bool); 8] = [
        ("its own design", &its_own, as_saved, true),
        ("another design", &another, as_saved, true),
        ("a new name", &renamed, new_name, true),
        ("another name in another design", &another, new_name, false),
        ("the thickness", &its_own, |f| f["thickness"] = json!("7"), false),
        ("the thickness, another design", &another, |f| f["thickness"] = json!("7"), false),
        ("another sheet", &its_own, |f| f["bodies"] = json!(["Other"]), false),
        ("another part", &another, |f| f["component"] = json!(1), false),
    ];
    for (what, design, edit, kept) in cases {
        let mut f = file["features"][2].clone();
        edit(&mut f);
        let saved_with = serde_json::from_value(f.as_object_mut().unwrap().remove("distances_saved_with").unwrap()).unwrap();
        let mut feature: Feature = serde_json::from_value(f).unwrap();
        let said = crate::settle_recorded(&mut feature, saved_with, design);
        assert_eq!(said.is_none(), kept, "{what}: {said:?}");
        assert!(said.is_none_or(|said| said.contains("the sizes it had (5 mm, 10 mm) are dropped")), "{what}");
        let FeatureKind::Thicken { varying, distances_saved_with, .. } = &feature.kind else { panic!("{what}") };
        assert_eq!((varying.is_some(), distances_saved_with.is_some()), (kept, false), "{what}");
        if what == "its own design" {
            assert_eq!(feature.kind, slab.kind);
        }
    }
}
