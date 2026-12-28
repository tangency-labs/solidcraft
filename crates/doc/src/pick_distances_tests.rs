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
/// does. A sum and a parameter that is only a number were 6.35 mm and 101.6 mm and would be 0.25 mm and
/// 4 mm: they are dropped, with a warning. So is one that is the same length now and wouldn't be once
/// `w` changes: `max(w, 1)` is 4 in, and 1 in or 1 mm with `w` at 0; `1 mm + (w - 4)` is 1 mm, and
/// 26.4 mm or 2 mm with `w` at 5.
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
        ("(w - 4) / 4", "", None),
        ("1 mm + (w - 4)", "", None),
        ("max(w, 1)", "in", None),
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

/// Slabs on `Sheet`, each 1 mm at one end, `size` at the other and with the names (`first`, `next`), and
/// after them one of one thickness, 30 mm, whose name is `c`.
fn slabs(units: &str, each: &[(&str, &str, &str, &str)]) -> Document {
    let mut d = varying();
    d.units = units.into();
    let slab = d.features.pop().unwrap();
    for (name, size, first, next) in each {
        let mut kind = slab.kind.clone();
        if let FeatureKind::Thicken { thickness, varying: Some(places), .. } = &mut kind {
            *thickness = "1 mm".into();
            places.then[0].size = (*size).into();
        }
        let id = d.add_feature(kind, Some(name)).unwrap();
        d.feature_mut(id).unwrap().param_names = vec![(*first).into(), (*next).into()];
    }
    let one = json!({"type": "thicken", "bodies": ["Other"], "thickness": "30 mm", "operation": "new_body"});
    let id = d.add_feature(serde_json::from_value(one).unwrap(), Some("Third")).unwrap();
    d.feature_mut(id).unwrap().param_names = vec!["c".into()];
    d
}

/// The names of the slabs of `d` that vary.
fn that_vary(d: &Document) -> Vec<&str> {
    let varies = |f: &&Feature| matches!(&f.kind, FeatureKind::Thicken { varying: Some(_), .. });
    d.features.iter().filter(varies).map(|f| f.name.as_str()).collect()
}

/// An older build gave `z`, the name of A's 10 mm that it doesn't read, to an input of 30 mm. B is
/// `z / 2` at its other end, C a parameter that is `z / 2`, and D and E go on from C's size and D's: they
/// were 5, 5, 6 and 7 mm and would be 15, 15, 16 and 17. Each is dropped with a warning that names the
/// name. That input keeps `z`; A keeps its 10 mm under a new name, which is none of those lost; F
/// and its name stay as they were. A warning says what else reads `z`: the parameter. Saved again,
/// the design has nothing more to say.
#[test]
fn sizes_that_read_a_name_an_older_build_gave_away_are_dropped_with_a_warning() {
    let each = [
        ("A", "10 mm", "d1", "z"),
        ("B", "z / 2", "d2", "d3"),
        ("C", "w", "d4", "d5"),
        ("D", "d5 + 1 mm", "d6", "d7"),
        ("E", "d7 + 1 mm", "d8", "d9"),
        ("F", "3 mm", "d10", "f"),
    ];
    let mut d = slabs("mm", &each);
    d.set_param("w", "z / 2", Some("mm"), None).unwrap();
    let mm = |d: &Document, at: usize| d.length_input(d.features[at].id, "Size at next place");
    assert_eq!([2, 3, 4, 5, 6].map(|at| mm(&d, at)), [10.0, 5.0, 5.0, 6.0, 7.0].map(Some));
    let mut file = saved(&d);
    let opened = Document::from_json(&file.to_string()).unwrap();
    assert!(opened.load_warnings.is_empty() && names(&opened) == names(&d), "{:?}", opened.load_warnings);
    for (at, (_, _, first, _)) in each.iter().enumerate() {
        file["features"][at + 2]["param_names"] = json!([first]);
    }
    // nothing else has the name yet: all is as it was
    let opened = Document::from_json(&file.to_string()).unwrap();
    assert!(opened.load_warnings.is_empty() && names(&opened) == names(&d), "{:?}", opened.load_warnings);

    file["features"][8]["param_names"] = json!(["z"]);
    let opened = Document::from_json(&file.to_string()).unwrap();
    assert_eq!(that_vary(&opened), ["A", "F"]);
    assert_eq!((mm(&opened, 2), mm(&opened, 7)), (Some(10.0), Some(3.0)));
    let now = names(&opened);
    assert_eq!((&now[7], &now[8]), (&vec!["d10".to_owned(), "f".to_owned()], &vec!["z".to_owned()]));
    assert_eq!(now[2], ["d1", "d11"], "not d3, d5, d7 or d9, which were sizes too");
    let said = &opened.load_warnings;
    assert_eq!(said.len(), 5, "{said:?}");
    for (warning, name) in said.iter().zip(["B", "C", "D", "E"]) {
        assert!(warning.starts_with(&format!("{name}: depends on `")) && warning.contains("the sizes it had (1 mm, "), "{warning}");
    }
    assert!(said[0].contains("depends on `z`, which was a size of A ") && said[0].contains("(1 mm, z / 2)"), "{}", said[0]);
    assert!(said[4].starts_with("A: an older SolidCraft gave `z`") && said[4].contains("read now by parameter w: check"), "{}", said[4]);
    let again = Document::from_json(&opened.to_json()).unwrap();
    assert!(again.load_warnings.is_empty() && names(&again) == now, "{:?}", again.load_warnings);
}

/// The names of sizes that are dropped are nobody's any more. An older build made A 2 mm thick, so its
/// 10 mm go; B is A's size at its other end, and would read a name that is gone or, once given out
/// again, another input. Both are dropped. Two slabs saved under one
/// name (a file put together by hand) keep what reads it: one of them has it as saved.
#[test]
fn sizes_that_read_a_dropped_size_are_dropped_with_it() {
    let mut file = saved(&slabs("mm", &[("A", "10 mm", "d1", "d2"), ("B", "d2", "d3", "d4"), ("C", "3 mm", "d5", "d6")]));
    file["features"][2]["thickness"] = json!("2 mm");
    for (at, first) in [(2, "d1"), (3, "d3"), (4, "d5")] {
        file["features"][at]["param_names"] = json!([first]);
    }
    let opened = Document::from_json(&file.to_string()).unwrap();
    assert_eq!(that_vary(&opened), ["C"]);
    let [first, second] = opened.load_warnings.as_slice() else { panic!("{:?}", opened.load_warnings) };
    assert!(first.starts_with("A: changed in an older SolidCraft") && first.contains("(1 mm, 10 mm)"), "{first}");
    assert!(second.starts_with("B: depends on `d2`, which was a size of A ") && second.contains("(1 mm, d2)"), "{second}");
    assert_eq!(names(&opened)[2..5], [vec!["d1".to_owned()], vec!["d3".to_owned()], vec!["d5".to_owned(), "d6".to_owned()]]);

    let mut file = saved(&slabs("mm", &[("A", "10 mm", "d1", "z"), ("B", "z / 2", "d2", "d3"), ("C", "3 mm", "d4", "d5")]));
    file["features"][4]["distances_saved_with"]["inputs"]["names"] = json!(["z"]);
    for (at, first) in [(2, "d1"), (3, "d2"), (4, "d4")] {
        file["features"][at]["param_names"] = json!([first]);
    }
    let opened = Document::from_json(&file.to_string()).unwrap();
    assert!(that_vary(&opened) == ["A", "B", "C"] && opened.load_warnings.is_empty(), "{:?}", opened.load_warnings);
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
