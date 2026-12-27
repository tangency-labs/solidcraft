//! A feature's distances of its picks' own, through a build that can't read them.

use serde_json::{Value, json};

use crate::format::{FORMAT, format_string};
use crate::{Document, FeatureKind};

/// A Surface Offset of two faces, y = 0 by 5 and x = 20 by 10, with a new one's corners.
fn each() -> Document {
    let mut d = Document::new("Shells");
    let kind: FeatureKind = serde_json::from_value(json!({
        "type": "surface_offset", "body": "L", "faces": [[10, 0, 5], [20, 10, 5]], "distance": "5", "face_distances": ["5", "10"],
        "corners": "extended"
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
    let note = json!({"distance": "5", "picks": [[10.0, 0.0, 5.0], [20.0, 10.0, 5.0]]});
    assert_eq!(file["features"][0]["distances_saved_with"], note);
    let opened = through_an_older_build(|_| {});
    assert_eq!(opened.features[0].kind, d.features[0].kind);
    assert!(matches!(&opened.features[0].kind, FeatureKind::SurfaceOffset { distances_saved_with: None, .. }));
    assert!(opened.load_warnings.is_empty(), "{:?}", opened.load_warnings);
    assert_eq!(saved(&opened), file);

    let mut one = each();
    if let FeatureKind::SurfaceOffset { face_distances, .. } = &mut one.features[0].kind {
        face_distances.clear();
    }
    assert!(saved(&one)["features"][0].get("distances_saved_with").is_none());
}

/// What an older build changes of the one distance, the picks or a setting they are built by makes
/// the distances it wrote back a gone feature's: they are dropped, with a warning that names them, and every face moves by the
/// one distance, as that build showed. The design then saves as one that never had them.
#[test]
fn distances_an_older_build_edited_around_are_dropped_with_a_warning() {
    let edits: [(&str, fn(&mut Value)); 7] = [
        ("the distance", |f| f["distance"] = json!("7")),
        ("the order of the picks", |f| f["faces"] = json!([[20, 10, 5], [10, 0, 5]])),
        ("a pick taken away", |f| f["faces"] = json!([[10, 0, 5]])),
        ("a pick at another point", |f| f["faces"] = json!([[10, 0, 5], [0, 10, 5]])),
        ("each pick's whole chain", |f| f["chain"] = json!(true)),
        ("corners apart", |f| f["corners"] = json!("apart")),
        ("no corners, which is apart", |f| {
            f.as_object_mut().unwrap().remove("corners");
        }),
    ];
    for (what, edit) in edits {
        let opened = through_an_older_build(edit);
        let FeatureKind::SurfaceOffset { face_distances, distances_saved_with, .. } = &opened.features[0].kind else { panic!("{what}") };
        assert!(face_distances.is_empty() && distances_saved_with.is_none(), "{what}");
        let [said] = opened.load_warnings.as_slice() else { panic!("{what}: {:?}", opened.load_warnings) };
        assert!(said.starts_with("Each: changed in an older SolidCraft") && said.contains("(5 mm, 10 mm)"), "{what}: {said}");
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
        ("rounding", |f| f["faces"][0] = json!([10.000000001, 0, 5])),
        ("another field", |f| f["stays_surface"] = json!(true)),
        ("no note", |f| {
            f.as_object_mut().unwrap().remove("distances_saved_with");
            f["distance"] = json!("7");
        }),
    ];
    for (what, edit) in edits {
        let opened = through_an_older_build(edit);
        let FeatureKind::SurfaceOffset { face_distances, .. } = &opened.features[0].kind else { panic!("{what}") };
        assert_eq!(face_distances.len(), 2, "{what}");
        assert!(opened.load_warnings.is_empty(), "{what}: {:?}", opened.load_warnings);
    }
}

/// Distances of a feature whose settings aren't a new one's say which they go with: with whole
/// chains moved apart they stay through a change of the tolerance, which goes with any distances,
/// and where `corners` is no longer saved, which means apart too. They are dropped where the faces
/// are joined instead (faces that meet smoothly can't be at two distances) or only the picked faces
/// moved. A feature saved without `corners` says apart as well.
#[test]
fn distances_go_with_the_settings_they_were_saved_in() {
    fn without(f: &mut Value, field: &str) {
        f.as_object_mut().unwrap().remove(field);
    }
    let saved_as = |apart: Option<solidcraft_kernel::OffsetCorners>| {
        let mut d = each();
        if let FeatureKind::SurfaceOffset { chain, corners, .. } = &mut d.features[0].kind {
            *chain = true;
            *corners = apart;
        }
        saved(&d)
    };
    let file = saved_as(Some(solidcraft_kernel::OffsetCorners::Apart));
    for file in [&file, &saved_as(None)] {
        let settings = &file["features"][0]["distances_saved_with"]["settings"];
        assert_eq!(settings, &json!({"chain": true, "corners": "apart"}));
    }
    let through = |edit: fn(&mut Value)| {
        let mut file = file.clone();
        edit(&mut file["features"][0]);
        let opened = Document::from_json(&file.to_string()).unwrap();
        let FeatureKind::SurfaceOffset { face_distances, .. } = &opened.features[0].kind else { panic!("an offset") };
        (face_distances.len(), opened.load_warnings.len())
    };
    assert_eq!(through(|_| {}), (2, 0));
    assert_eq!(through(|f| f["tolerance"] = json!("0.02")), (2, 0));
    assert_eq!(through(|f| without(f, "corners")), (2, 0));
    assert_eq!(through(|f| f["corners"] = json!("extended")), (0, 1));
    assert_eq!(through(|f| without(f, "chain")), (0, 1));
}

/// Of a long list the warning names the first eight and says how many more there are: 20,000
/// faces, face i by i + 1.
#[test]
fn a_long_list_of_dropped_distances_is_named_by_its_first_few() {
    const FACES: usize = 20_000;
    let mut d = each();
    if let FeatureKind::SurfaceOffset { faces, distance, face_distances, .. } = &mut d.features[0].kind {
        *faces = vec![faces[0]; FACES];
        *distance = "1".into();
        *face_distances = (1..=FACES).map(|by| by.to_string().into()).collect();
    }
    let mut file = saved(&d);
    file["features"][0]["distance"] = json!("7");
    let opened = Document::from_json(&file.to_string()).unwrap();
    let [said] = opened.load_warnings.as_slice() else { panic!("{:?}", opened.load_warnings) };
    let named: Vec<String> = (1..=8).map(|by| format!("{by} mm")).collect();
    assert!(said.contains(&format!("({} and 19992 more)", named.join(", "))), "{said}");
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
    assert!(["face_distances", "distances_saved_with"].iter().all(|k| !back.contains_key(*k)), "{back:?}");
}

/// A Surface Offset given on its own (`timeline.add`), as its file has it, keeps its distances in
/// any design; one an older build made 7, gave other picks or made take whole chains loses them
/// and says which.
#[test]
fn distances_given_on_their_own_are_kept_or_said_to_be_dropped() {
    let edits: [(&str, fn(&mut Value), bool); 4] = [
        ("as saved", |_| {}, true),
        ("the distance", |f| f["distance"] = json!("7"), false),
        ("a pick taken away", |f| f["faces"] = json!([[10, 0, 5]]), false),
        ("each pick's whole chain", |f| f["chain"] = json!(true), false),
    ];
    for (what, edit, kept) in edits {
        let mut f = saved(&each())["features"][0].clone();
        edit(&mut f);
        let saved_with = serde_json::from_value(f.as_object_mut().unwrap().remove("distances_saved_with").unwrap()).unwrap();
        let mut feature: crate::Feature = serde_json::from_value(f).unwrap();
        let said = crate::settle_recorded(&mut feature, Some(saved_with), None);
        assert_eq!(said.is_none(), kept, "{what}: {said:?}");
        assert!(said.is_none_or(|said| said.contains("(5 mm, 10 mm) are dropped")), "{what}");
        let FeatureKind::SurfaceOffset { face_distances, distances_saved_with, .. } = &feature.kind else { panic!("{what}") };
        assert_eq!((face_distances.is_empty(), distances_saved_with.is_none()), (!kept, true), "{what}");
    }
}

/// Distances of a Surface Offset that only a newer build can read, and what they go with, go back
/// into the file as they came, whatever this build changes of the feature: that build then sees
/// that they are not the feature's any more. Nothing was dropped here, and nothing says so.
#[test]
fn a_note_on_distances_this_build_cannot_read_goes_back_with_them() {
    let mut one = each();
    if let FeatureKind::SurfaceOffset { face_distances, .. } = &mut one.features[0].kind {
        face_distances.clear();
    }
    let mut file = saved(&one);
    file["format"] = json!(format_string(FORMAT + 2));
    let sloped = json!([{"slope": "4"}]);
    let note = json!({"distance": "5", "picks": [[10.0, 0.0, 5.0], [20.0, 10.0, 5.0]]});
    file["features"][0]["sloped"] = sloped.clone();
    file["features"][0]["distances_saved_with"] = note.clone();
    let mut opened = Document::from_json(&file.to_string()).unwrap();
    assert!(opened.load_warnings.is_empty(), "{:?}", opened.load_warnings);
    if let FeatureKind::SurfaceOffset { distance, .. } = &mut opened.features[0].kind {
        *distance = "7".into();
    }
    let back = &saved(&opened)["features"][0];
    assert_eq!((&back["distance"], &back["sloped"], &back["distances_saved_with"]), (&json!("7"), &sloped, &note));
}

/// `each` with its second face's distance going from 10 at x = 20, y = 0 to 4 at y = 20, or
/// without distances of its picks' own, one going from 5 to 4 over every face.
fn varying(of_one_pick: bool) -> Document {
    let mut d = each();
    if let FeatureKind::SurfaceOffset { face_distances, varying, .. } = &mut d.features[0].kind {
        let at = |y: f64| crate::Position(cad_values::Vec3::new(20.0, y, 5.0));
        let places = crate::SizePlaces { at: at(0.0), then: vec![crate::SizePlace { at: at(20.0), size: "4".into() }] };
        *varying = vec![crate::VaryingFaceDistance { face: of_one_pick.then_some(1), places }];
        if !of_one_pick {
            face_distances.clear();
        }
    }
    d
}

/// Distances that vary are saved with what they go with, every pick's distance too, beside the
/// note the distances per face have; opened as they were, and dropped as the others are where an
/// older build changed what they go with, named from end to end.
#[test]
fn distances_that_vary_go_with_their_picks_too() {
    for (of_one_pick, named) in [(true, "(5 mm, 10 mm to 4 mm)"), (false, "(5 mm to 4 mm)")] {
        let d = varying(of_one_pick);
        let mut file = saved(&d);
        let picks = json!([[10.0, 0.0, 5.0], [20.0, 10.0, 5.0]]);
        let distances = if of_one_pick { json!(["5", "10"]) } else { json!(["5"]) };
        assert_eq!(file["features"][0]["varying_saved_with"], json!({"distances": distances, "picks": picks, "settings": {"body": "L"}}));
        let note = of_one_pick.then(|| json!({"distance": "5", "picks": picks}));
        assert_eq!(file["features"][0].get("distances_saved_with"), note.as_ref());
        let opened = Document::from_json(&file.to_string()).unwrap();
        assert_eq!(opened.features[0].kind, d.features[0].kind);
        assert!(opened.load_warnings.is_empty(), "{:?}", opened.load_warnings);
        file["features"][0]["distance"] = json!("7");
        let opened = Document::from_json(&file.to_string()).unwrap();
        let FeatureKind::SurfaceOffset { distance, face_distances, varying, .. } = &opened.features[0].kind else { panic!("an offset") };
        assert_eq!((distance.as_str(), face_distances.len(), varying.len()), ("7", 0, 0));
        let [said] = opened.load_warnings.as_slice() else { panic!("{:?}", opened.load_warnings) };
        assert!(said.contains(named), "{said}");
    }
}

/// A build that reads distances per face and not those that vary writes a note of its own after an
/// edit, right for what it read. What the varying ones go with is not that any more, or isn't
/// said at all: they are dropped with a warning that names them as they were, in the file of a
/// newer format too, and the distances per face stay as that build left them.
#[test]
fn distances_that_vary_are_dropped_after_an_edit_that_did_not_know_them() {
    let edits: [(&str, fn(&mut Value), &str); 4] = [
        (
            "another distance on the face",
            |f| {
                f["face_distances"] = json!(["5", "2"]);
            },
            "(5 mm, 10 mm to 4 mm)",
        ),
        (
            "the picks the other way round",
            |f| {
                f["distance"] = json!("10");
                f["face_distances"] = json!(["10", "5"]);
                f["faces"] = json!([[20, 10, 5], [10, 0, 5]]);
                f["distances_saved_with"] = json!({"distance": "10", "picks": [[20, 10, 5], [10, 0, 5]]});
            },
            "(5 mm, 10 mm to 4 mm)",
        ),
        (
            "nothing said",
            |f| {
                f.as_object_mut().unwrap().remove("varying_saved_with");
            },
            "(5 mm, 10 mm to 4 mm)",
        ),
        (
            "nothing said, and another distance",
            |f| {
                f.as_object_mut().unwrap().remove("varying_saved_with");
                f["face_distances"] = json!(["5", "2"]);
            },
            "(5 mm, 2 mm to 4 mm)",
        ),
    ];
    for (what, edit, named) in edits {
        for newer in [false, true] {
            let mut file = saved(&varying(true));
            edit(&mut file["features"][0]);
            if newer {
                file["format"] = json!(format_string(FORMAT + 2));
            }
            let opened = Document::from_json(&file.to_string()).unwrap();
            let FeatureKind::SurfaceOffset { face_distances, varying, varying_saved_with, .. } = &opened.features[0].kind else { panic!("{what}") };
            assert_eq!((face_distances.len(), varying.len(), varying_saved_with.is_none()), (2, 0, true), "{what}");
            let [said] = opened.load_warnings.as_slice() else { panic!("{what}: {:?}", opened.load_warnings) };
            assert!(said.starts_with("Each: changed in an older SolidCraft") && said.contains(named), "{what}: {said}");
            let back = saved(&opened);
            let back = back["features"][0].as_object().unwrap();
            assert!(["varying", "varying_saved_with"].iter().all(|k| !back.contains_key(*k)), "{what}: {back:?}");
            assert_eq!(back["face_distances"], file["features"][0]["face_distances"], "{what}");
        }
    }
}

/// A step's feature (`timeline.add`) with neither note is not from a file and keeps its distances
/// that vary; one that says what they went with keeps them only where that is what it has.
#[test]
fn distances_that_vary_given_on_their_own_are_kept_or_said_to_be_dropped() {
    let file = saved(&varying(false))["features"][0].clone();
    for (note, distance, kept) in [(false, "5", true), (false, "7", true), (true, "5", true), (true, "7", false)] {
        let mut f = file.as_object().unwrap().clone();
        f["distance"] = json!(distance);
        if !note {
            f.remove("varying_saved_with");
        }
        let said = crate::take_varying_note(&mut f).unwrap();
        assert_eq!(said.is_some(), note);
        assert_eq!(f["varying_saved_with"]["distances"], json!([distance]), "a design of its own keeps them");
        let mut feature: crate::Feature = serde_json::from_value(Value::Object(f)).unwrap();
        if let FeatureKind::SurfaceOffset { varying_saved_with, .. } = &mut feature.kind {
            *varying_saved_with = None;
        }
        let dropped = crate::settle_recorded(&mut feature, None, said);
        assert_eq!(dropped.is_none(), kept, "{distance}, {note}: {dropped:?}");
        assert!(dropped.is_none_or(|said| said.contains("(5 mm to 4 mm) are dropped")));
        let FeatureKind::SurfaceOffset { varying, .. } = &feature.kind else { panic!("an offset") };
        assert_eq!(!varying.is_empty(), kept, "{distance}, {note}");
    }
}

/// The places of a distance that varies are in the frame of its sheet, and the file says which that is
/// by its maker, with the part it is in, as for a varying thickness. An older build that moves the
/// sheet to another part changes that frame, and one that gives the feature another sheet leaves the
/// places on none: they are dropped with a warning, and the distances per face stay. A new name for the
/// sheet leaves it the same one.
#[test]
fn distances_that_vary_are_saved_with_the_sheet_they_are_on() {
    let mut d = Document::new("Shells");
    let sheet = d.add_feature(serde_json::from_value(json!({"type": "patch"})).unwrap(), Some("Sheet")).unwrap();
    d.feature_mut(sheet).unwrap().body_names = vec!["L".into()];
    d.add_feature(varying(true).features[0].kind.clone(), Some("Each")).unwrap();
    let mut file = saved(&d);
    file["components"] = json!([{"id": 1, "name": "Part"}]);
    assert_eq!(file["features"][1]["varying_saved_with"]["settings"], json!({"body": [sheet, 0]}));
    let edits: [(&str, fn(&mut Value), usize); 4] = [
        ("nothing", |_| {}, 1),
        (
            "a new name",
            |f| {
                f[0]["body_names"] = json!(["Top"]);
                f[1]["body"] = json!("Top");
            },
            1,
        ),
        ("the sheet in another part", |f| f[0]["component"] = json!(1), 0),
        ("another sheet", |f| f[1]["body"] = json!("Other"), 0),
    ];
    for (what, edit, left) in edits {
        let mut file = file.clone();
        edit(&mut file["features"]);
        let opened = Document::from_json(&file.to_string()).unwrap();
        let FeatureKind::SurfaceOffset { face_distances, varying, .. } = &opened.features[1].kind else { panic!("{what}") };
        assert_eq!((face_distances.len(), varying.len()), (2, left), "{what}");
        assert_eq!(opened.load_warnings.len(), 1 - left, "{what}: {:?}", opened.load_warnings);
    }
}

/// With its picks kept on the sheet, an offset's places move with them, by what the sheet moves and
/// not by what the feature does; kept in the feature's component they move with that. Its sheet is the
/// one its places are on, and one distance has none.
#[test]
fn the_places_of_a_distance_move_with_the_picks() {
    let shift = |x: f64| [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [x, 0.0, 0.0, 1.0]];
    for (on_sheet, sheet_moves, by) in [(true, true, 7.0), (true, false, 0.0), (false, true, 1000.0)] {
        let mut kind = varying(true).features[0].kind.clone();
        if let FeatureKind::SurfaceOffset { picks_on_bodies, .. } = &mut kind {
            *picks_on_bodies = on_sheet;
        }
        assert_eq!(crate::sheet_of_places(&kind).map(|sheet| &**sheet), Some("L"));
        kind.transform_geometry_with_bodies(&shift(1000.0), &|sheet| (sheet_moves && sheet == "L").then(|| shift(7.0)));
        let FeatureKind::SurfaceOffset { faces, varying, .. } = &kind else { panic!("an offset") };
        let points = faces.iter().map(|p| p.0.x).chain(varying[0].places.points().iter().map(|p| p.x)).collect::<Vec<_>>();
        assert_eq!(points, [10.0 + by, 20.0 + by, 20.0 + by, 20.0 + by], "{on_sheet}, {sheet_moves}");
    }
    assert_eq!(crate::sheet_of_places(&each().features[0].kind), None);
}
