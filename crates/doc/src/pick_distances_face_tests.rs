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
/// units), numbers alone that come to 0, and a parameter that says inches. A sum and a parameter that
/// is only a number were 6.35 mm and 101.6 mm and would be 0.25 mm and 4 mm: the list is dropped,
/// with a warning. So it is where the length is the same now and wouldn't be once `w` changes: `(w - 4) / 4` is 0 in both, and 6.35 mm or
/// 0.25 mm with `w` at 5; `max(w, 1)` is 4 in, and 1 in or 1 mm with `w` at 0. So `w` is then changed
/// to 5 and to 0, in the opened design and in the one in inches: a distance that was kept is as long
/// in both each time. One that was dropped would not have been at one of the three, and the one
/// distance, 2 mm, is what every face goes by.
#[test]
fn distances_that_read_otherwise_in_new_units_are_dropped_with_a_warning() {
    for (second, unit, kept) in [
        ("6 mm", "", true),
        ("1/4 in", "", true),
        ("4", "", true),
        ("0", "", true),
        ("(0)", "", true),
        ("1 - 1", "", true),
        ("0 * 2", "", true),
        ("2 - 1", "", false),
        ("w", "in", true),
        ("(w - 4) * 1 in", "", true),
        ("1/4", "", false),
        ("w", "", false),
        ("w / 2 + 1", "", false),
        ("(w - 4) / 4", "", false),
        ("1 mm + (w - 4)", "", false),
        ("max(w, 1)", "in", false),
    ] {
        let mut d = each();
        d.units = "in".into();
        d.set_param("w", "4", Some(unit), None).unwrap();
        if let FeatureKind::SurfaceOffset { distance, face_distances, .. } = &mut d.features[0].kind {
            *distance = "2 mm".into();
            *face_distances = vec!["2 mm".into(), second.into()];
        }
        let mut file = saved(&d);
        file["units"] = json!("mm");
        let mut opened = Document::from_json(&file.to_string()).unwrap();
        let FeatureKind::SurfaceOffset { face_distances, .. } = &opened.features[0].kind else { panic!("{second}") };
        assert_eq!(face_distances.len(), if kept { 2 } else { 0 }, "{second} {unit}");
        let dropped = opened.load_warnings.iter().any(|said| said.starts_with("Each: changed in an older SolidCraft") && said.contains("(2 mm, "));
        assert_eq!((opened.load_warnings.len(), dropped), if kept { (0, false) } else { (1, true) }, "{second} {unit}: {:?}", opened.load_warnings);

        // the lengths of the inputs labelled `label`, by their names, in millimetres
        let lengths = |d: &Document, label: &str| -> Vec<f64> {
            let (values, errors) = d.param_values();
            assert!(errors.is_empty(), "{second} {unit}: {errors:?}");
            let inputs = d.features[0].kind.inputs();
            inputs.iter().zip(&d.features[0].param_names).filter(|((l, ..), _)| *l == label).map(|(_, name)| values[name].v).collect()
        };
        let mut as_written = d.clone();
        as_written.units = "mm".into();
        let mut as_long = true;
        for w in ["4", "5", "0"] {
            for d in [&mut d, &mut opened, &mut as_written] {
                d.set_param("w", w, Some(unit), None).unwrap();
            }
            let same = |a: &[f64], b: &[f64]| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-9);
            let own = lengths(&d, "Face distance");
            as_long &= same(&lengths(&as_written, "Face distance"), &own);
            if kept {
                assert!(same(&lengths(&opened, "Face distance"), &own), "{second} {unit}, w = {w}: {own:?}");
            } else {
                assert!(lengths(&opened, "Face distance").is_empty(), "{second} {unit}, w = {w}");
                assert!(same(&lengths(&opened, "Distance"), &[2.0]), "{second} {unit}, w = {w}");
            }
        }
        assert_eq!(as_long, kept, "{second} {unit}");
    }
}

/// A table that writes a Surface Offset's `Distance` writes its first face's own distance, the same
/// value under another name, so a new row that reads either takes the unit of what it comes to then,
/// whichever row comes first: (2 mm) ^ 3 = 8 mm³, where the distance before, 2 mm, would make it mm².
#[test]
fn an_imported_distance_is_its_first_faces_own_for_the_rows_that_read_that() {
    let mut design = each();
    if let FeatureKind::SurfaceOffset { distance, face_distances, .. } = &mut design.features[0].kind {
        *distance = "2 mm".into();
        *face_distances = vec!["2 mm".into(), "4 mm".into()];
    }
    design.features[0].param_names = ["overall", "first_face", "second_face"].map(String::from).to_vec();
    for (written, read) in [("overall", "first_face"), ("first_face", "overall"), ("overall", "overall")] {
        let rows = [json!({"name": written, "expression": "3 mm"}), json!({"name": "x", "expression": format!("(2 mm) ^ ({read} / (1 mm))")})];
        for order in [[0, 1], [1, 0]] {
            let mut d = design.clone();
            let table = json!([rows[order[0]], rows[order[1]]]);
            d.import_params(&table.to_string()).unwrap_or_else(|e| panic!("{table}: {e}"));
            let (values, errors) = d.param_values();
            assert!(errors.is_empty(), "{table}: {errors:?}");
            let unit = d.params.iter().find(|p| p.name == "x").map(|p| p.unit.as_str());
            assert_eq!(unit, Some("mm³"), "{table}");
            for (name, want) in [("overall", 3.0), ("first_face", 3.0), ("second_face", 4.0), ("x", 8.0)] {
                assert!((values[name].v - want).abs() < 1e-9, "{table}: {name} is {}", values[name].v);
            }
        }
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
    assert!(crate::settle_recorded(&mut feature, saved_with).is_some());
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
        let said = crate::settle_recorded(&mut feature, saved_with);
        assert_eq!(said.is_none(), kept, "{what}: {said:?}");
        assert!(said.is_none_or(|said| said.contains("(5 mm, 10 mm) are dropped")), "{what}");
        let FeatureKind::SurfaceOffset { face_distances, distances_saved_with, .. } = &feature.kind else { panic!("{what}") };
        assert_eq!((face_distances.is_empty(), distances_saved_with.is_none()), (!kept, true), "{what}");
    }
}

/// A Surface Offset given on its own as an older build wrote it, with no names for the distances of
/// its faces, `y` (5 mm) and `z` (`y * 2`): they get those they were saved under, in a design that has
/// them free, and a name the step gives stays. Where something else in the design, or a parameter of
/// the step, is `y`, the distances are dropped: `y * 2` would read that. Where it is `z`, which none of
/// them reads, that one is left without a name, and it is said that `z` is another input. A name of
/// distances that are dropped is no reason to refuse the step: with the design's units changed from inches to mm, `1 mm + (w - 1)` is
/// 1 mm in both while the count `w` is 1, and 26.4 mm or 2 mm once it is 2.
#[test]
fn distances_given_on_their_own_get_their_names_back_or_are_dropped_before_the_step_goes_in() {
    let step = |second: &str, units: &str, names: Value| {
        let mut d = each();
        d.units = units.into();
        d.set_param("w", "1", Some(""), None).unwrap();
        if let FeatureKind::SurfaceOffset { face_distances, .. } = &mut d.features[0].kind {
            *face_distances = vec!["5".into(), second.into()];
        }
        d.features[0].param_names = ["d1", "y", "z"].map(String::from).to_vec();
        let mut f = saved(&d)["features"][0].clone();
        f["param_names"] = names;
        let saved_with: crate::SavedWith = serde_json::from_value(f.as_object_mut().unwrap().remove("distances_saved_with").unwrap()).unwrap();
        let mut feature: crate::Feature = serde_json::from_value(f).unwrap();
        assert!(crate::settle_recorded(&mut feature, saved_with.clone()).is_none());
        (feature, saved_with.inputs.unwrap())
    };
    let design = |name: &str| {
        let mut d = Document::new("Other");
        d.set_param("w", "1", Some(""), None).unwrap();
        if !name.is_empty() {
            d.set_param(name, "30", Some("mm"), None).unwrap();
        }
        d
    };
    let older = || json!(["d1"]);
    let all = || json!(["d1", "y", "z"]);
    for (what, second, units, given, has, names, said) in [
        ("free", "y * 2", "mm", older(), "", &["d1", "y", "z"][..], None),
        ("given", "10", "mm", json!(["d1", "q"]), "", &["d1", "q", "z"], None),
        ("as this build has it", "y * 2", "mm", all(), "", &["d1", "y", "z"], None),
        ("one none of them reads is taken", "y * 2", "mm", older(), "z", &["d1", "y", ""], Some("something else in this design has (`z`)")),
        ("one a distance reads is taken", "y * 2", "mm", older(), "y", &["d1"], Some("depends on `y`")),
        ("other units", "1 mm + (w - 1)", "in", older(), "", &["d1"], Some("saved with `in`")),
        ("other units, a name taken", "1 mm + (w - 1)", "in", all(), "z", &["d1"], Some("saved with `in`")),
    ] {
        for with_the_step in [false, true] {
            let what = format!("{what}, a parameter of the step: {with_the_step}");
            let (mut feature, inputs) = step(second, units, given.clone());
            let mut into = design(if with_the_step { "" } else { has });
            let params: Vec<_> = design(has).params.into_iter().filter(|p| with_the_step && p.name != "w").collect();
            let dropped = crate::settle_recorded_in(&into, &params, &mut feature, inputs);
            let gone = names.len() == 1;
            assert_eq!(dropped.is_some(), said.is_some(), "{what}: {dropped:?}");
            assert!(said.is_none_or(|why| dropped.is_some_and(|said| said.contains(why) && said.contains("are dropped") == gone)), "{what}");
            assert_eq!(feature.param_names, names, "{what}");
            let FeatureKind::SurfaceOffset { face_distances, .. } = &feature.kind else { panic!("{what}") };
            assert_eq!(face_distances.is_empty(), gone, "{what}");
            into.insert_feature(feature, params).unwrap_or_else(|e| panic!("{what}: {e}"));
        }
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
