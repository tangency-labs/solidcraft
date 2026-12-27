//! A Surface Extend's distances of its edges' own, through a build that can't read them.

use serde_json::{Value, json};

use crate::format::{FORMAT, format_string};
use crate::{Document, FeatureKind};

/// A Surface Extend of two edges: x = 20 by 5 and y = 20 from 10 at (0, 20) to 12.
fn each() -> Document {
    let mut d = Document::new("Sheets");
    let kind: FeatureKind = serde_json::from_value(json!({
        "type": "surface_extend", "body": "Sheet", "edges": [[20, 10, 0], [10, 20, 0]], "distance": "5",
        "edge_distances": ["10"], "varying": [{"edge": 1, "places": {"at": [0, 20, 0], "then": [{"at": [20, 20, 0], "size": "12"}]}}], "picks_on_bodies": true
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
    assert_eq!(names.len(), 2);
    let note = json!({"distance": "5", "picks": [[20.0, 10.0, 0.0], [10.0, 20.0, 0.0]], "sheet": "Sheet", "inputs": {"units": "mm", "names": names}});
    assert_eq!(file["features"][0]["distances_saved_with"], note);
    let opened = through_an_older_build(|_| {});
    assert_eq!(opened.features[0].kind, d.features[0].kind);
    assert!(matches!(&opened.features[0].kind, FeatureKind::SurfaceExtend { distances_saved_with: None, .. }));
    assert!(opened.load_warnings.is_empty(), "{:?}", opened.load_warnings);
    assert_eq!(saved(&opened), file);

    let mut one = each();
    if let FeatureKind::SurfaceExtend { edge_distances, varying, .. } = &mut one.features[0].kind {
        edge_distances.clear();
        varying.clear();
    }
    assert!(saved(&one)["features"][0].get("distances_saved_with").is_none());
}

/// What an older build changes of the one distance, the picks or a setting they are built by makes
/// the distances it wrote back a gone feature's: they are dropped, with a warning that names them,
/// and every edge moves by the one distance, as that build showed. The design then saves as one
/// that never had them.
#[test]
fn distances_an_older_build_edited_around_are_dropped_with_a_warning() {
    let edits: [(&str, fn(&mut Value)); 8] = [
        ("the distance", |f| f["distance"] = json!("7")),
        ("the order of the picks", |f| f["edges"] = json!([[10, 20, 0], [20, 10, 0]])),
        ("a pick taken away", |f| f["edges"] = json!([[20, 10, 0]])),
        ("a pick at another point", |f| f["edges"] = json!([[20, 10, 0], [10, 0, 0]])),
        ("up to a plane instead", |f| f["up_to"] = json!({"plane": {"type": "origin", "name": "XY"}})),
        ("tangent instead of natural", |f| f["mode"] = json!("tangent")),
        ("an Angle strip instead", |f| {
            f["mode"] = json!("law");
            f["angle"] = json!("30");
        }),
        ("its neighbours left as they are", |f| f["neighbours"] = json!(false)),
    ];
    for (what, edit) in edits {
        let opened = through_an_older_build(edit);
        let FeatureKind::SurfaceExtend { edge_distances, varying, distances_saved_with, .. } = &opened.features[0].kind else { panic!("{what}") };
        assert!(edge_distances.is_empty() && varying.is_empty() && distances_saved_with.is_none(), "{what}");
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
        ("another field", |f| f["stays_surface"] = json!(true)),
        ("no note", |f| {
            f.as_object_mut().unwrap().remove("distances_saved_with");
            f["distance"] = json!("7");
        }),
    ];
    for (what, edit) in edits {
        let opened = through_an_older_build(edit);
        let FeatureKind::SurfaceExtend { edge_distances, varying, .. } = &opened.features[0].kind else { panic!("{what}") };
        assert_eq!((edge_distances.len(), varying.len()), (1, 1), "{what}");
        assert!(opened.load_warnings.is_empty(), "{what}: {:?}", opened.load_warnings);
    }
}

/// Distances of a design in inches, its units made millimetres by an older build, which leaves these as
/// they were written: 2 mm and `second` for the edge x = 20 and y = 20, the last one going to `end`. They
/// are kept where each is as long as before. A sum of plain numbers, as a distance or at the end of
/// a varying one, was 6.35 mm and would be 0.25 mm: all are dropped, with a warning. So are they where
/// one is the same length now and wouldn't be once `w`, 1 now, changes: `(w - 1) / 4` is 0 in both.
#[test]
fn distances_that_read_otherwise_in_new_units_are_dropped_with_a_warning() {
    for (second, end, kept) in [
        ("6 mm", "1/4 in", true),
        ("4", "5", true),
        ("(w - 1) * 1 in", "5", true),
        ("1/4", "6 mm", false),
        ("6 mm", "1/4", false),
        ("(w - 1) / 4", "6 mm", false),
        ("6 mm", "(w - 1) / 4", false),
    ] {
        let mut d = each();
        d.units = "in".into();
        d.set_param("w", "1", None, None).unwrap();
        if let FeatureKind::SurfaceExtend { distance, edge_distances, varying, .. } = &mut d.features[0].kind {
            *distance = "2 mm".into();
            *edge_distances = vec![second.into()];
            varying[0].places.then[0].size = end.into();
        }
        let mut file = saved(&d);
        file["units"] = json!("mm");
        let opened = Document::from_json(&file.to_string()).unwrap();
        let FeatureKind::SurfaceExtend { edge_distances, varying, .. } = &opened.features[0].kind else { panic!("{second} to {end}") };
        assert_eq!((edge_distances.len(), varying.len()), if kept { (1, 1) } else { (0, 0) }, "{second} to {end}");
        let dropped = opened.load_warnings.iter().any(|said| said.starts_with("Each: changed in an older SolidCraft") && said.contains("(2 mm, "));
        assert_eq!((opened.load_warnings.len(), dropped), if kept { (0, false) } else { (1, true) }, "{second} to {end}: {:?}", opened.load_warnings);
    }
}

/// An older build knows two names of an Angle extension, its distance's and its angle's, and saves those.
/// They are the first here too, so the angle's stays its own, and the names of the edges' other distances
/// come back, also where the order of the timeline and the lowest free names (d1 and up) would give
/// others.
#[test]
fn the_distances_an_older_build_saved_no_names_for_get_theirs_back() {
    let names = |d: &Document| d.features.iter().map(|f| f.param_names.clone()).collect::<Vec<_>>();
    let mut d = each();
    if let FeatureKind::SurfaceExtend { mode, angle, .. } = &mut d.features[0].kind {
        *mode = crate::ExtendMode::Law;
        *angle = Some("30".into());
    }
    let labels: Vec<_> = d.features[0].kind.inputs().into_iter().map(|(label, _, _)| label).collect();
    assert_eq!(labels, ["Distance", "Angle", "Edge distance", "Size at next place"]);
    let second = d.add_feature(d.features[0].kind.clone(), Some("Second")).unwrap();
    d.features[0].param_names = ["a", "t", "y", "z"].map(String::from).to_vec();
    d.feature_mut(second).unwrap().param_names = ["b", "u", "w", "x"].map(String::from).to_vec();
    let mut file = saved(&d);
    file["features"][0]["param_names"] = json!(["a", "t"]);
    file["features"][1]["param_names"] = json!(["b", "u"]);
    let opened = Document::from_json(&file.to_string()).unwrap();
    assert!(opened.load_warnings.is_empty(), "{:?}", opened.load_warnings);
    assert_eq!(names(&opened), names(&d));
}

/// Distances of a feature whose settings aren't the default ones say which they go with: an Angle
/// extension that leaves its neighbours keeps them through a change of its angle, which goes with
/// any distances, and loses them where it is made natural.
#[test]
fn distances_go_with_the_settings_they_were_saved_in() {
    let mut d = each();
    if let FeatureKind::SurfaceExtend { mode, angle, neighbours, varying, .. } = &mut d.features[0].kind {
        *mode = crate::ExtendMode::Law;
        *angle = Some("30".into());
        *neighbours = false;
        varying.clear();
    }
    let file = saved(&d);
    let settings = &file["features"][0]["distances_saved_with"]["settings"];
    assert_eq!(settings, &json!({"mode": "law", "neighbours": false}));
    let through = |edit: fn(&mut Value)| {
        let mut file = file.clone();
        edit(&mut file["features"][0]);
        let opened = Document::from_json(&file.to_string()).unwrap();
        let FeatureKind::SurfaceExtend { edge_distances, .. } = &opened.features[0].kind else { panic!("an extension") };
        (edge_distances.len(), opened.load_warnings.len())
    };
    assert_eq!(through(|_| {}), (1, 0));
    assert_eq!(through(|f| f["angle"] = json!("45")), (1, 0));
    let natural = through(|f| {
        f.as_object_mut().unwrap().remove("mode");
    });
    assert_eq!(natural, (0, 1));
}

/// Of a long list the warning names the first eight and says how many more there are: 20,000
/// edges, edge i from 5 to i + 1 (5 all along for the fifth), listed from the last, with a second one for edge 0 that is not
/// its first.
#[test]
fn a_long_list_of_dropped_distances_is_named_by_its_first_few() {
    const EDGES: usize = 20_000;
    let mut d = each();
    if let FeatureKind::SurfaceExtend { edges, edge_distances, varying, .. } = &mut d.features[0].kind {
        let vary = |edge: usize, end: usize| crate::VaryingDistance {
            edge,
            places: crate::SizePlaces { at: edges[0], then: vec![crate::SizePlace { at: edges[0], size: end.to_string().into() }] },
        };
        *varying = (0..EDGES).rev().map(|i| vary(i, i + 1)).chain([vary(0, 99)]).collect();
        *edges = vec![edges[0]; EDGES];
        edge_distances.clear();
    }
    let mut file = saved(&d);
    file["features"][0]["distance"] = json!("7");
    let opened = Document::from_json(&file.to_string()).unwrap();
    let [said] = opened.load_warnings.as_slice() else { panic!("{:?}", opened.load_warnings) };
    let named: Vec<String> = (1..=8).map(|end| if end == 5 { "5 mm".into() } else { format!("5 mm to {end} mm") }).collect();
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
    assert!(["edge_distances", "varying", "distances_saved_with"].iter().all(|k| !back.contains_key(*k)), "{back:?}");
}

/// An older build that gives the extension another sheet, with edges at the same points, moves every edge
/// of that one by the one distance: the others were for the other sheet's edges, and are dropped with a
/// warning. The same sheet under a new name, or in another part, keeps them.
#[test]
fn distances_an_older_build_took_to_another_sheet_are_dropped() {
    let mut d = Document::new("Sheets");
    for sheet in ["Sheet", "Other"] {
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
        let FeatureKind::SurfaceExtend { edge_distances, varying, .. } = &opened.features[2].kind else { panic!("an extension") };
        (edge_distances.len(), varying.len(), opened.load_warnings.join(" "))
    };
    assert_eq!(through(|_| {}), (1, 1, String::new()));
    let renamed = through(|file| {
        file["features"][0]["body_names"] = json!(["Shell"]);
        file["features"][2]["body"] = json!("Shell");
    });
    assert_eq!(renamed, (1, 1, String::new()));
    assert_eq!(through(|file| file["features"][0]["component"] = json!(1)), (1, 1, String::new()));
    let (edges, varying, said) = through(|file| file["features"][2]["body"] = json!("Other"));
    assert!((edges, varying) == (0, 0) && said.contains("Each: changed in an older SolidCraft") && said.contains("(5 mm, 10 mm to 12 mm)"), "{said}");
}

/// An older build gave `z`, the name of A's 10 mm at its second edge, to the one distance of another
/// extension. B goes by `z / 2` at its second edge and C by it at the end of one that varies: both are
/// dropped with a warning that names `z`. A keeps its 10 mm under a new name.
#[test]
fn distances_that_read_a_name_an_older_build_gave_away_are_dropped_with_a_warning() {
    let mut d = Document::new("Sheets");
    let mut add = |name: &str, second: &str, end: &str, names: &[&str]| {
        let mut kind = each().features[0].kind.clone();
        if let FeatureKind::SurfaceExtend { edge_distances, varying, .. } = &mut kind {
            *edge_distances = vec![second.into()];
            varying[0].places.then[0].size = end.into();
        }
        let id = d.add_feature(kind, Some(name)).unwrap();
        d.feature_mut(id).unwrap().param_names = names.iter().map(|name| (*name).into()).collect();
    };
    add("A", "10 mm", "12 mm", &["d1", "z", "y"]);
    add("B", "z / 2", "12 mm", &["d2", "d3", "d4"]);
    add("C", "10 mm", "z / 2", &["d5", "d6", "d7"]);
    add("Taker", "1 mm", "1 mm", &["d8", "d9", "d10"]);
    let mut file = saved(&d);
    for (at, first) in [(0, "d1"), (1, "d2"), (2, "d5"), (3, "z")] {
        file["features"][at]["param_names"] = json!([first]);
    }
    let taker = file["features"][3].as_object_mut().unwrap();
    for key in ["edge_distances", "varying", "distances_saved_with"] {
        taker.remove(key);
    }
    let opened = Document::from_json(&file.to_string()).unwrap();
    let own = |f: &crate::Feature| matches!(&f.kind, FeatureKind::SurfaceExtend { edge_distances, .. } if !edge_distances.is_empty());
    assert_eq!(opened.features.iter().map(own).collect::<Vec<_>>(), [true, false, false, false]);
    assert_eq!(opened.features[0].param_names, ["d1", "d8", "y"], "the lowest free name that wasn't a size's");
    assert_eq!(opened.features[3].param_names, ["z"]);
    let [b, c] = opened.load_warnings.as_slice() else { panic!("{:?}", opened.load_warnings) };
    assert!(b.starts_with("B: depends on `z`, which was a size of A ") && b.contains("(5 mm, z / 2 to 12 mm)"), "{b}");
    assert!(c.starts_with("C: depends on `z`, which was a size of A ") && c.contains("(5 mm, 10 mm to z / 2)"), "{c}");
}

/// A Surface Extend given on its own (`timeline.add`), as its file has it, keeps its distances in
/// any design; one an older build made 7, or gave other picks, loses them and says which.
#[test]
fn distances_given_on_their_own_are_kept_or_said_to_be_dropped() {
    let edits: [(&str, fn(&mut Value), bool); 3] = [
        ("as saved", |_| {}, true),
        ("the distance", |f| f["distance"] = json!("7"), false),
        ("a pick taken away", |f| f["edges"] = json!([[20, 10, 0]]), false),
    ];
    for (what, edit, kept) in edits {
        let mut f = saved(&each())["features"][0].clone();
        edit(&mut f);
        let saved_with = serde_json::from_value(f.as_object_mut().unwrap().remove("distances_saved_with").unwrap()).unwrap();
        let mut feature: crate::Feature = serde_json::from_value(f).unwrap();
        let said = crate::settle_recorded(&mut feature, saved_with);
        assert_eq!(said.is_none(), kept, "{what}: {said:?}");
        assert!(said.is_none_or(|said| said.contains("(5 mm, 10 mm to 12 mm) are dropped")), "{what}");
        let FeatureKind::SurfaceExtend { edge_distances, varying, distances_saved_with, .. } = &feature.kind else { panic!("{what}") };
        assert_eq!((edge_distances.is_empty(), varying.is_empty(), distances_saved_with.is_none()), (!kept, !kept, true), "{what}");
    }
}

/// A distance given at both ends of its edge and the same at each is named once.
#[test]
fn one_distance_at_both_ends_is_named_once() {
    let dropped = through_an_older_build(|f| {
        f["varying"][0]["places"]["then"][0]["size"] = json!("10");
        f["distance"] = json!("7");
    });
    let [said] = dropped.load_warnings.as_slice() else { panic!("{:?}", dropped.load_warnings) };
    assert!(said.contains("(5 mm, 10 mm)"), "{said}");
}

/// Distances of a Surface Extend that only a newer build can read, and what they go with, go back
/// into the file as they came, whatever this build changes of the feature: that build then sees
/// that they are not the feature's any more. Nothing was dropped here, and nothing says so.
#[test]
fn a_note_on_distances_this_build_cannot_read_goes_back_with_them() {
    let mut one = each();
    if let FeatureKind::SurfaceExtend { edge_distances, varying, .. } = &mut one.features[0].kind {
        edge_distances.clear();
        varying.clear();
    }
    let mut file = saved(&one);
    file["format"] = json!(format_string(FORMAT + 2));
    let sloped = json!([{"slope": "4"}]);
    let note = json!({"distance": "5", "picks": [[20.0, 10.0, 0.0], [10.0, 20.0, 0.0]]});
    file["features"][0]["sloped"] = sloped.clone();
    file["features"][0]["distances_saved_with"] = note.clone();
    let mut opened = Document::from_json(&file.to_string()).unwrap();
    assert!(opened.load_warnings.is_empty(), "{:?}", opened.load_warnings);
    if let FeatureKind::SurfaceExtend { distance, .. } = &mut opened.features[0].kind {
        *distance = "7".into();
    }
    let back = &saved(&opened)["features"][0];
    assert_eq!((&back["distance"], &back["sloped"], &back["distances_saved_with"]), (&json!("7"), &sloped, &note));
}
