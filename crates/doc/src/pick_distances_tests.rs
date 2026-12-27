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
    let inputs = json!({"units": "mm", "names": [d.features[2].param_names[1]]});
    let note = json!({"distance": "5", "settings": {"bodies": [[sheet, 0]]}, "inputs": inputs});
    assert_eq!(file["features"][2]["distances_saved_with"], note);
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

/// What an older build changes of the thickness, the sheets or the sheet's part (whose frame the
/// places are in) makes the varying thickness it wrote back a gone feature's: it is dropped, with a
/// warning that names it, and the slab is as thick everywhere as that build showed. The design then
/// saves as one that never varied, also in the file of a format newer than this build's, whose
/// unread fields go back.
#[test]
fn a_varying_thickness_an_older_build_edited_around_is_dropped_with_a_warning() {
    let edits: [(&str, fn(&mut Value)); 4] = [
        ("the thickness", |f| f[2]["thickness"] = json!("7")),
        ("another sheet", |f| f[2]["bodies"] = json!(["Other"])),
        ("a sheet more", |f| f[2]["bodies"] = json!(["Sheet", "Other"])),
        ("the sheet in another part", |f| f[0]["component"] = json!(1)),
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
/// is built with too), the feature alone in another part (its places are on the sheet), and a file
/// that doesn't say what it goes with.
#[test]
fn a_varying_thickness_an_older_build_left_alone_is_kept() {
    let edits: [(&str, fn(&mut Value)); 5] = [
        ("5 mm", |f| f[2]["thickness"] = json!("5 mm")),
        ("a new name", |f| {
            f[0]["body_names"] = json!(["Top"]);
            f[2]["bodies"] = json!(["Top"]);
        }),
        ("symmetric", |f| f[2]["symmetric"] = json!(true)),
        ("the feature in another part", |f| f[2]["component"] = json!(1)),
        ("no note", |f| {
            f[2].as_object_mut().unwrap().remove("distances_saved_with");
            f[2]["thickness"] = json!("7");
        }),
    ];
    for (what, edit) in edits {
        let mut file = saved(&varying());
        file["components"] = json!([{"id": 1, "name": "Part"}]);
        edit(&mut file["features"]);
        let opened = Document::from_json(&file.to_string()).unwrap();
        assert!(varies(&opened) && opened.load_warnings.is_empty(), "{what}: {:?}", opened.load_warnings);
    }
}

/// A varying thickness of a design in inches, from 2 mm to `size`, its units made millimetres by an
/// older build, which writes the old unit into the lengths it reads and leaves this one as it was
/// written. It is kept where it is as long as before: one with a unit, a bare number (saved in
/// millimetres whatever the units), and a parameter that says inches, as one that build wrote them into
/// does. A sum and a parameter that is only a number were 6.35 mm and 101.6 mm and would be 0.25 mm and 4 mm: they are
/// dropped, with a warning.
#[test]
fn a_varying_thickness_that_reads_otherwise_in_new_units_is_dropped_with_a_warning() {
    for (size, unit, mm) in [
        ("6 mm", "", Some(6.0)),
        ("1/4 in", "", Some(6.35)),
        ("4", "", Some(4.0)),
        ("w", "in", Some(101.6)),
        ("1/4", "", None),
        ("w", "", None),
        ("w / 2 + 1", "", None),
    ] {
        let mut d = varying();
        d.units = "in".into();
        d.set_param("w", "4", Some(unit), None).unwrap();
        if let FeatureKind::Thicken { thickness, varying: Some(places), .. } = &mut d.features[2].kind {
            *thickness = "2 mm".into();
            places.then[0].size = size.into();
        }
        let before = d.length_input(d.features[2].id, "Size at next place").unwrap();
        let mut file = saved(&d);
        file["units"] = json!("mm");
        let opened = Document::from_json(&file.to_string()).unwrap();
        let now = opened.length_input(opened.features[2].id, "Size at next place");
        assert_eq!((varies(&opened), now.is_some()), (mm.is_some(), mm.is_some()), "{size} {unit}");
        if let (Some(now), Some(mm)) = (now, mm) {
            assert!((now - mm).abs() < 1e-9 && (before - mm).abs() < 1e-9, "{size} {unit}: {before}, {now} for {mm}");
            assert!(opened.load_warnings.is_empty(), "{size} {unit}: {:?}", opened.load_warnings);
        } else {
            let [said] = opened.load_warnings.as_slice() else { panic!("{size} {unit}: {:?}", opened.load_warnings) };
            assert!(said.starts_with("Slab: changed in an older SolidCraft") && said.contains("(2 mm, "), "{size} {unit}: {said}");
        }
    }
}

/// An older build saves no parameter names for the sizes it can't read. Two slabs in the timeline
/// with the names (a, z) and (b, y), saved by it as (a) and (b), have their own back, and not the
/// lowest free ones (d1 and up) in the order of the timeline. Once that build gave `z` to another input,
/// that one keeps it and the size gets a new name; `y` still comes back.
#[test]
fn the_sizes_an_older_build_saved_no_names_for_get_theirs_back() {
    let mut d = varying();
    d.features[2].param_names = vec!["a".into(), "z".into()];
    let second = d.add_feature(d.features[2].kind.clone(), Some("Second")).unwrap();
    d.feature_mut(second).unwrap().param_names = vec!["b".into(), "y".into()];
    let one = json!({"type": "thicken", "bodies": ["Other"], "thickness": "1", "operation": "new_body"});
    let third = d.add_feature(serde_json::from_value(one).unwrap(), Some("Third")).unwrap();
    d.feature_mut(third).unwrap().param_names = vec!["c".into()];
    let mut file = saved(&d);
    assert_eq!(names(&Document::from_json(&file.to_string()).unwrap()), names(&d));
    file["features"][2]["param_names"] = json!(["a"]);
    file["features"][3]["param_names"] = json!(["b"]);
    let opened = Document::from_json(&file.to_string()).unwrap();
    assert!(opened.load_warnings.is_empty(), "{:?}", opened.load_warnings);
    assert_eq!(names(&opened), names(&d));

    file["features"][4]["param_names"] = json!(["z"]);
    let opened = names(&Document::from_json(&file.to_string()).unwrap());
    assert_eq!((&opened[3][1], &opened[4][0]), (&"y".to_owned(), &"z".to_owned()));
    assert!(opened[2][0] == "a" && !["", "a", "b", "y", "z"].contains(&opened[2][1].as_str()), "{opened:?}");
}

fn names(d: &Document) -> Vec<Vec<String>> {
    d.features.iter().map(|f| f.param_names.clone()).collect()
}

/// A Thicken of the sheets a feature makes names the sheet its places are on, and the file says which
/// that is by its maker, with the part it is in. An older build that moves that sheet to another part
/// changes the frame the places are in, and they are dropped with their sizes and the name.
#[test]
fn a_varying_thickness_on_a_features_sheet_is_saved_with_that_sheet() {
    let mut d = varying();
    d.features[1].component = 1;
    let other = d.features[1].id;
    if let FeatureKind::Thicken { bodies, body_features, places_on, .. } = &mut d.features[2].kind {
        bodies.clear();
        *body_features = vec![crate::FeatureId(other)];
        *places_on = Some("Other".into());
    }
    let mut file = saved(&d);
    file["components"] = json!([{"id": 1, "name": "Part"}]);
    let settings = json!({"body_features": [other], "places_on": [other, 0, 1]});
    assert_eq!(file["features"][2]["distances_saved_with"]["settings"], settings);
    assert_eq!(file["features"][2]["places_on"], json!("Other"));
    let opened = Document::from_json(&file.to_string()).unwrap();
    assert_eq!((&opened.features[2].kind, opened.load_warnings.len()), (&d.features[2].kind, 0));
    file["features"][1]["component"] = json!(0);
    let opened = Document::from_json(&file.to_string()).unwrap();
    assert!(!varies(&opened) && opened.load_warnings.len() == 1, "{:?}", opened.load_warnings);
    assert!(saved(&opened)["features"][2].get("places_on").is_none());
}

/// Both places move with one sheet, the first of `bodies` or the one named for them, whatever the
/// feature or another sheet moves by; a Thicken with one thickness keeps nothing on a sheet.
#[test]
fn the_places_move_with_the_sheet_they_are_on() {
    let shift = |x: f64| [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [x, 0.0, 0.0, 1.0]];
    let moved = |sheet: &str| match sheet {
        "Sheet" => Some(shift(7.0)),
        "Other" => Some(shift(100.0)),
        _ => None,
    };
    for (on, sheet, want) in [(None, "Sheet", [7.0, 27.0]), (Some("Other"), "Other", [100.0, 120.0]), (Some("Still"), "Still", [0.0, 20.0])] {
        let mut d = varying();
        let kind = &mut d.features[2].kind;
        if let FeatureKind::Thicken { bodies, places_on, .. } = kind {
            bodies.push("Other".into());
            *places_on = on.map(Into::into);
        }
        assert!(kind.keeps_picks_on_bodies());
        assert_eq!(kind.bodies_picked_on(), [sheet]);
        kind.transform_geometry_with_bodies(&shift(1000.0), &moved);
        let FeatureKind::Thicken { varying: Some(places), .. } = kind else { panic!("varies") };
        assert_eq!(places.points().iter().map(|p| p.x).collect::<Vec<_>>(), want, "{on:?}");
    }
    let mut d = varying();
    super::take(&mut d.features[2].kind, true);
    assert!(!d.features[2].kind.keeps_picks_on_bodies() && d.features[2].kind.bodies_picked_on().is_empty());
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
        let said = crate::settle_recorded(&mut feature, Some(saved_with), None);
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
