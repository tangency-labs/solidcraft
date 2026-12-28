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
    let names = &d.features[0].param_names[1..];
    let note = json!({"distance": "5", "picks": [[10.0, 0.0, 5.0], [20.0, 10.0, 5.0]], "sheet": "L", "inputs": {"units": "mm", "names": names}});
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

/// Distances of a design in inches, 2 mm and `second`, its units made millimetres by an older build,
/// which writes the old unit into the lengths it reads and leaves these as they were written. They are
/// kept where each is as long as before: with a unit, a bare number (saved in millimetres whatever the
/// units), and a parameter that says inches. A sum and a parameter that is only a number were 6.35 mm and
/// 101.6 mm and would be 0.25 mm and 4 mm: the list is dropped, with a warning.
#[test]
fn distances_that_read_otherwise_in_new_units_are_dropped_with_a_warning() {
    for (second, unit, kept) in
        [("6 mm", "", true), ("1/4 in", "", true), ("4", "", true), ("w", "in", true), ("1/4", "", false), ("w", "", false), ("w / 2 + 1", "", false)]
    {
        let mut d = each();
        d.units = "in".into();
        d.set_param("w", "4", Some(unit), None).unwrap();
        if let FeatureKind::SurfaceOffset { distance, face_distances, .. } = &mut d.features[0].kind {
            *distance = "2 mm".into();
            *face_distances = vec!["2 mm".into(), second.into()];
        }
        let mut file = saved(&d);
        file["units"] = json!("mm");
        let opened = Document::from_json(&file.to_string()).unwrap();
        let FeatureKind::SurfaceOffset { face_distances, .. } = &opened.features[0].kind else { panic!("{second}") };
        assert_eq!(face_distances.len(), if kept { 2 } else { 0 }, "{second} {unit}");
        let dropped = opened.load_warnings.iter().any(|said| said.starts_with("Each: changed in an older SolidCraft") && said.contains("(2 mm, "));
        assert_eq!((opened.load_warnings.len(), dropped), if kept { (0, false) } else { (1, true) }, "{second} {unit}: {:?}", opened.load_warnings);
    }
}

/// An older build knows two names of a Surface Offset, its distance's and its tolerance's, and saves
/// those. They are the first here too, so the tolerance's stays its own, and the names of the faces'
/// distances come back, also where the order of the timeline and the lowest free names (d1 and up) would give
/// others. Once that build gave `z` to another input, that one keeps it and the distance gets a new name.
#[test]
fn the_distances_an_older_build_saved_no_names_for_get_theirs_back() {
    let names = |d: &Document| d.features.iter().map(|f| f.param_names.clone()).collect::<Vec<_>>();
    let mut d = each();
    if let FeatureKind::SurfaceOffset { tolerance, .. } = &mut d.features[0].kind {
        *tolerance = Some("0.02".into());
    }
    let labels: Vec<_> = d.features[0].kind.inputs().into_iter().map(|(label, _, _)| label).collect();
    assert_eq!(labels, ["Distance", "Tolerance", "Face distance", "Face distance"]);
    let second = d.add_feature(d.features[0].kind.clone(), Some("Second")).unwrap();
    d.features[0].param_names = ["a", "t", "y", "z"].map(String::from).to_vec();
    d.feature_mut(second).unwrap().param_names = ["b", "u", "w", "x"].map(String::from).to_vec();
    let mut file = saved(&d);
    file["features"][0]["param_names"] = json!(["a", "t"]);
    file["features"][1]["param_names"] = json!(["b", "u"]);
    let opened = Document::from_json(&file.to_string()).unwrap();
    assert!(opened.load_warnings.is_empty(), "{:?}", opened.load_warnings);
    assert_eq!(names(&opened), names(&d));

    file["features"][1]["param_names"] = json!(["b", "z"]);
    let opened = names(&Document::from_json(&file.to_string()).unwrap());
    assert_eq!(opened[1], ["b", "z", "w", "x"]);
    assert_eq!(opened[0][..3], ["a", "t", "y"]);
    assert!(!["", "a", "b", "t", "w", "x", "y", "z"].contains(&opened[0][3].as_str()), "{opened:?}");
}

/// An older build gave `z`, the name of A's 10 mm, to the one distance of another offset. B goes by
/// `z / 2` at its first face, C by a parameter that is `z / 2` and D by C's distance + 1 mm: they are
/// dropped with a warning that names the name. A keeps its 10 mm under a new name, which is none of
/// those lost, and E is as it was. A warning says what else reads `z`: the parameter.
#[test]
fn distances_that_read_a_name_an_older_build_gave_away_are_dropped_with_a_warning() {
    let mut d = Document::new("Shells");
    let sizes = [
        ("A", ["5", "10 mm"], ["d1", "d2", "z"]),
        ("B", ["z / 2", "5"], ["d3", "d4", "d5"]),
        ("C", ["5", "w"], ["d6", "d7", "d8"]),
        ("D", ["5", "d8 + 1 mm"], ["d9", "d10", "d11"]),
        ("E", ["5", "3 mm"], ["d12", "d13", "d14"]),
    ];
    for (name, own, names) in sizes {
        let mut kind = each().features[0].kind.clone();
        if let FeatureKind::SurfaceOffset { face_distances, .. } = &mut kind {
            *face_distances = own.map(Into::into).to_vec();
        }
        let id = d.add_feature(kind, Some(name)).unwrap();
        d.feature_mut(id).unwrap().param_names = names.map(str::to_owned).to_vec();
    }
    let one = json!({"type": "surface_offset", "body": "L", "faces": [[10, 0, 5]], "distance": "30 mm", "corners": "extended"});
    let taker = d.add_feature(serde_json::from_value(one).unwrap(), Some("Taker")).unwrap();
    d.feature_mut(taker).unwrap().param_names = vec!["d15".into()];
    d.set_param("w", "z / 2", Some("mm"), None).unwrap();
    let mut file = saved(&d);
    for (at, (_, _, [first, ..])) in sizes.iter().enumerate() {
        file["features"][at]["param_names"] = json!([first]);
    }
    let opened = Document::from_json(&file.to_string()).unwrap();
    assert!(opened.load_warnings.is_empty() && opened.features[0].param_names == ["d1", "d2", "z"], "{:?}", opened.load_warnings);

    file["features"][5]["param_names"] = json!(["z"]);
    let opened = Document::from_json(&file.to_string()).unwrap();
    let own = |f: &crate::Feature| matches!(&f.kind, FeatureKind::SurfaceOffset { face_distances, .. } if !face_distances.is_empty());
    assert_eq!(opened.features.iter().map(own).collect::<Vec<_>>(), [true, false, false, false, true, false]);
    assert_eq!(opened.features[0].param_names, ["d1", "d2", "d15"], "the lowest free name that wasn't a distance's");
    assert_eq!((&opened.features[4].param_names, &opened.features[5].param_names), (&d.features[4].param_names, &vec!["z".to_owned()]));
    let said = &opened.load_warnings;
    assert_eq!(said.len(), 4, "{said:?}");
    for (warning, starts) in
        said.iter().zip(["B: depends on `z`, which was a size of A ", "C: depends on `", "D: depends on `", "A: an older SolidCraft gave `z`"])
    {
        assert!(warning.starts_with(starts), "{warning}");
    }
    assert!(said[0].contains("(z / 2, 5 mm)") && said[3].contains("read now by parameter w: check"), "{said:?}");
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

/// An older build that gives the offset another sheet, with faces at the same points, moves every face of
/// that one by the one distance: the list was for the other sheet's faces, and is dropped with a
/// warning. The same sheet under a new name, or in another part, keeps it.
#[test]
fn distances_an_older_build_took_to_another_sheet_are_dropped() {
    let mut d = Document::new("Shells");
    for sheet in ["L", "M"] {
        let made = d.add_feature(serde_json::from_value(json!({"type": "patch"})).unwrap(), Some(sheet)).unwrap();
        d.feature_mut(made).unwrap().body_names = vec![sheet.into()];
    }
    d.add_feature(each().features[0].kind.clone(), Some("Each")).unwrap();
    let mut file = saved(&d);
    file["components"] = json!([{"id": 1, "name": "Part"}]);
    assert_eq!(file["features"][2]["distances_saved_with"]["sheet"], json!([d.features[0].id, 0]));
    let through = |edit: fn(&mut Value)| {
        let mut file = file.clone();
        edit(&mut file);
        let opened = Document::from_json(&file.to_string()).unwrap();
        let FeatureKind::SurfaceOffset { face_distances, .. } = &opened.features[2].kind else { panic!("an offset") };
        (face_distances.len(), opened.load_warnings.join(" "))
    };
    assert_eq!(through(|_| {}), (2, String::new()));
    let renamed = through(|file| {
        file["features"][0]["body_names"] = json!(["Shell"]);
        file["features"][2]["body"] = json!("Shell");
    });
    assert_eq!(renamed, (2, String::new()));
    assert_eq!(through(|file| file["features"][0]["component"] = json!(1)), (2, String::new()));
    let (left, said) = through(|file| file["features"][2]["body"] = json!("M"));
    assert!(left == 0 && said.contains("Each: changed in an older SolidCraft") && said.contains("(5 mm, 10 mm)"), "{said}");
}

/// Dropped, the faces' distances take their parameter names with them, and the distance and the tolerance
/// keep theirs: in a design, and in a feature given on its own, whose names are then those of the inputs
/// it has left, first to last.
#[test]
fn dropped_distances_leave_the_tolerance_its_name() {
    let mut d = each();
    if let FeatureKind::SurfaceOffset { tolerance, .. } = &mut d.features[0].kind {
        *tolerance = Some("0.02".into());
    }
    let mut faces = ["one", "two"].into_iter();
    let names = d.features[0].kind.inputs().into_iter().map(|(label, _, _)| match label {
        "Distance" => "dist".to_string(),
        "Tolerance" => "tol".to_string(),
        _ => faces.next().unwrap().to_string(),
    });
    let names = names.collect();
    d.features[0].param_names = names;
    let mut file = saved(&d);
    file["features"][0]["distance"] = json!("7");
    let opened = Document::from_json(&file.to_string()).unwrap();
    assert_eq!(opened.features[0].param_names, ["dist", "tol"]);
    assert_eq!(opened.features[0].kind.inputs()[1].0, "Tolerance");

    let mut f = file["features"][0].clone();
    let saved_with = serde_json::from_value(f.as_object_mut().unwrap().remove("distances_saved_with").unwrap()).unwrap();
    let mut feature: crate::Feature = serde_json::from_value(f).unwrap();
    assert!(crate::settle_recorded(&mut feature, Some(saved_with), None).is_some());
    let mut other = Document::new("Other");
    other.insert_feature(feature, Vec::new()).unwrap();
    assert_eq!(other.features[0].param_names, ["dist", "tol"]);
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
        let names = &d.features[0].param_names;
        let (own, next) = names[1..].split_at(names.len() - 2);
        let inputs = |names: &[String]| json!({"units": "mm", "names": names});
        let varies = json!({"distances": distances, "picks": picks, "settings": {"body": "L"}, "inputs": inputs(next)});
        assert_eq!(file["features"][0]["varying_saved_with"], varies);
        let note = of_one_pick.then(|| json!({"distance": "5", "picks": picks, "sheet": "L", "inputs": inputs(own)}));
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
/// sheet to another part changes that frame: they are dropped with a warning, and the distances per face
/// stay. One that gives the feature another sheet leaves both on none, and both are dropped. A new name for
/// the sheet leaves it the same one.
#[test]
fn distances_that_vary_are_saved_with_the_sheet_they_are_on() {
    let mut d = Document::new("Shells");
    let sheet = d.add_feature(serde_json::from_value(json!({"type": "patch"})).unwrap(), Some("Sheet")).unwrap();
    d.feature_mut(sheet).unwrap().body_names = vec!["L".into()];
    d.add_feature(varying(true).features[0].kind.clone(), Some("Each")).unwrap();
    let mut file = saved(&d);
    file["components"] = json!([{"id": 1, "name": "Part"}]);
    assert_eq!(file["features"][1]["varying_saved_with"]["settings"], json!({"body": [sheet, 0]}));
    let edits: [(&str, fn(&mut Value), [usize; 2]); 4] = [
        ("nothing", |_| {}, [2, 1]),
        (
            "a new name",
            |f| {
                f[0]["body_names"] = json!(["Top"]);
                f[1]["body"] = json!("Top");
            },
            [2, 1],
        ),
        ("the sheet in another part", |f| f[0]["component"] = json!(1), [2, 0]),
        ("another sheet", |f| f[1]["body"] = json!("Other"), [0, 0]),
    ];
    for (what, edit, left) in edits {
        let mut file = file.clone();
        edit(&mut file["features"]);
        let opened = Document::from_json(&file.to_string()).unwrap();
        let FeatureKind::SurfaceOffset { face_distances, varying, .. } = &opened.features[1].kind else { panic!("{what}") };
        assert_eq!([face_distances.len(), varying.len()], left, "{what}");
        assert_eq!(opened.load_warnings.len(), 1 - left[1], "{what}: {:?}", opened.load_warnings);
    }
}

/// Distances per face, 2 mm and 6 mm to `end`, of a design in inches that is then in millimetres. Its
/// units changed by a build that reads one distance, `1/4` at the end is another length: all are dropped,
/// as that build showed it. By one that reads those per face, which writes their note anew in
/// millimetres, the varying one alone is. With a unit both stay.
#[test]
fn distances_that_vary_and_read_otherwise_in_new_units_are_dropped() {
    for (end, reads_each, left) in [("1/4 in", false, [2, 1]), ("1/4", false, [0, 0]), ("1/4 in", true, [2, 1]), ("1/4", true, [2, 0])] {
        let mut d = varying(true);
        d.units = "in".into();
        if let FeatureKind::SurfaceOffset { distance, face_distances, varying, .. } = &mut d.features[0].kind {
            *distance = "2 mm".into();
            *face_distances = vec!["2 mm".into(), "6 mm".into()];
            varying[0].places.then[0].size = end.into();
        }
        let mut file = saved(&d);
        file["units"] = json!("mm");
        if reads_each {
            file["features"][0]["distances_saved_with"]["inputs"]["units"] = json!("mm");
        }
        let opened = Document::from_json(&file.to_string()).unwrap();
        let FeatureKind::SurfaceOffset { face_distances, varying, .. } = &opened.features[0].kind else { panic!("{end}") };
        assert_eq!([face_distances.len(), varying.len()], left, "{end}, {reads_each}");
        assert_eq!(opened.load_warnings.len(), 1 - left[1], "{end}, {reads_each}: {:?}", opened.load_warnings);
    }
}

/// The names of a Surface Offset's inputs are saved up to where the build reads them: its distance and
/// tolerance, or also its distances per face. The others come back, the varying one's last.
#[test]
fn distances_that_vary_get_their_names_back() {
    let mut d = varying(true);
    if let FeatureKind::SurfaceOffset { tolerance, .. } = &mut d.features[0].kind {
        *tolerance = Some("0.02".into());
    }
    let labels: Vec<_> = d.features[0].kind.inputs().into_iter().map(|(label, _, _)| label).collect();
    assert_eq!(labels, ["Distance", "Tolerance", "Face distance", "Face distance", "Size at next place"]);
    let names = ["a", "t", "x", "y", "z"];
    d.features[0].param_names = names.map(String::from).to_vec();
    for read in [2, 4, 5] {
        let mut file = saved(&d);
        file["features"][0]["param_names"] = json!(names[..read]);
        let opened = Document::from_json(&file.to_string()).unwrap();
        assert!(opened.load_warnings.is_empty(), "{:?}", opened.load_warnings);
        assert_eq!(opened.features[0].param_names, names, "{read}");
    }
}

/// An older build that reads one distance gave `z`, a size of `A`'s, to another input. `B` has distances
/// per face and one that varies. Where only that one reads `z` it alone is dropped, and each face is moved by
/// its one distance; where a face's distance does, all are, with one warning. Its names go with them:
/// `C`, whose size is `B`'s varying one, is dropped too, and where `C` is a face's distance it stays while
/// that does. `A` keeps `z`'s size under a new name, whichever of its sizes it was.
#[test]
fn sizes_of_both_kinds_that_read_a_name_an_older_build_gave_away_are_dropped() {
    let offset = |own: [&str; 2], end: &str| {
        let mut kind = varying(true).features[0].kind.clone();
        if let FeatureKind::SurfaceOffset { face_distances, varying, .. } = &mut kind {
            *face_distances = own.map(Into::into).to_vec();
            varying[0].places.then[0].size = end.into();
        }
        kind
    };
    // the size of `A` that is `z`, `B`'s sizes, `C`'s first, and how many each of B and C keeps
    for (z, own, end, c, left) in [
        (3, ["5", "10"], "z / 2", "b3", [[2, 0], [0, 0]]),
        (3, ["5", "10"], "z / 2", "b2", [[2, 0], [2, 1]]),
        (2, ["5", "z / 2"], "4", "b3", [[0, 0], [0, 0]]),
        (2, ["5", "z / 2"], "z", "7", [[0, 0], [2, 1]]),
    ] {
        let mut d = Document::new("Shells");
        for (name, kind) in
            [("a", offset(["5", "10 mm"], "4 mm")), ("b", offset(own, end)), ("c", offset([c, "5"], "4")), ("t", each().features[0].kind.clone())]
        {
            let id = d.add_feature(kind, Some(name)).unwrap();
            let f = d.feature_mut(id).unwrap();
            f.param_names = (0..f.kind.inputs().len()).map(|k| if name == "a" && k == z { "z".into() } else { format!("{name}{k}") }).collect();
        }
        if let FeatureKind::SurfaceOffset { face_distances, .. } = &mut d.features[3].kind {
            face_distances.clear();
        }
        d.features[3].param_names.truncate(1);
        let mut file = saved(&d);
        for at in 0..3 {
            file["features"][at]["param_names"].as_array_mut().unwrap().truncate(1);
        }
        let opened = Document::from_json(&file.to_string()).unwrap();
        assert!(opened.load_warnings.is_empty(), "{:?}", opened.load_warnings);
        assert_eq!(opened.features[0].param_names, d.features[0].param_names);

        file["features"][3]["param_names"] = json!(["z"]);
        let opened = Document::from_json(&file.to_string()).unwrap();
        let count = |at: usize| {
            let FeatureKind::SurfaceOffset { face_distances, varying, .. } = &opened.features[at].kind else { panic!("an offset") };
            [face_distances.len(), varying.len()]
        };
        let what = format!("{own:?} to {end}, then {c}: {:?}", opened.load_warnings);
        assert_eq!((count(0), [count(1), count(2)]), ([2, 1], left), "{what}");
        let mut names = d.features[0].param_names.clone();
        names[z] = "d1".into();
        assert_eq!(opened.features[0].param_names, names, "{what}");
        assert_eq!(opened.features[3].param_names, ["z"], "{what}");
        let dropped = left.iter().filter(|left| left[1] == 0).count();
        assert_eq!(opened.load_warnings.len(), dropped, "{what}");
        let so = if left[0][0] == 0 { "it builds as that version built it" } else { "each face is moved by one distance" };
        let b = &opened.load_warnings[0];
        assert!(b.starts_with("b: depends on `z`, which was a size of a ") && b.ends_with(so), "{what}");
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
