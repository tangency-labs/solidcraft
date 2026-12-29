use super::*;
use serde_json::json;

/// Three 1 mm sheets stacked from z = 0, `Inner`, `Middle` and `Outer` (its outer face at z = 3).
fn sheets() -> Session {
    let mut s = Session::default();
    for (name, z) in [("Inner", 0), ("Middle", 1), ("Outer", 2)] {
        s.execute("solid.box", &json!({"length": 100, "width": 60, "height": 1, "corner": [0, 0, z], "body_name": name})).unwrap();
    }
    s
}

fn import(s: &mut Session, text: &str, more: Value) -> Result<Value> {
    let mut p = json!({"text": text, "coordinates": "top_face"});
    for (key, value) in more.as_object().into_iter().flatten() {
        p[key] = value.clone();
    }
    s.execute(CMD, &p)
}

const THREE: &str = "external_id,x_mm,y_mm,z_mm,diameter_mm\nSP001,25,40,3,5\nSP002,45,40,3,5\nSP003,65,40,3,5\n";

fn sources(s: &Session) -> Vec<String> {
    s.doc.welds.iter().flat_map(|w| w.settings.sources().map(ToString::to_string)).collect()
}

/// Imported welds take the design's standard when it names one (#29347): a design on AWS A2.4
/// imports its spot points as AWS welds, never mixed onto ISO 2553 system A.
#[test]
fn imported_points_take_the_design_s_weld_standard() {
    let mut s = sheets();
    s.execute("weld.standard", &json!({"standard": "aws_a2_4_2020"})).unwrap();
    import(&mut s, THREE, json!({"system": "BIW"})).unwrap();
    assert_eq!(s.doc.welds.len(), 3);
    for weld in &s.doc.welds {
        assert_eq!(weld.settings.symbol_standard, "aws_a2_4_2020", "{} still on its own standard", weld.number);
    }
    // a design that names no standard leaves the imports on the record's default
    let mut plain = sheets();
    import(&mut plain, THREE, json!({"system": "BIW"})).unwrap();
    assert!(plain.doc.welds.iter().all(|w| w.settings.symbol_standard == "iso2553_2019_a"));
}

#[test]
fn a_file_becomes_one_built_spot_weld_a_row_in_one_undo_step() {
    let mut s = sheets();
    let steps = s.undo.len();
    let reply = import(&mut s, THREE, json!({"system": "BIW"})).unwrap();
    let rows: Vec<_> = reply["imported"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["row"].as_u64().unwrap(), r["external_id"].as_str().unwrap(), r["number"].as_str().unwrap()))
        .collect();
    assert_eq!(rows, [(2, "SP001", "W1"), (3, "SP002", "W2"), (4, "SP003", "W3")]);
    assert_eq!(reply["failed"], json!([]));
    assert_eq!(s.undo.len(), steps + 1, "one undo step");
    assert_eq!(s.doc.welds.len(), 3);
    for (weld, row) in s.doc.welds.iter().zip(reply["imported"].as_array().unwrap()) {
        assert_eq!(Some(weld.id), row["id"].as_u64());
        let w = &weld.settings;
        assert_eq!((w.weld_type.as_str(), w.process.as_deref(), w.size.len(), w.size.get("d")), ("spot", Some("21"), 1, Some(&5.0)));
        let below: Vec<_> = w.picks["area"].iter().map(|p| p.body.as_deref().unwrap()).collect();
        assert_eq!(below, ["Middle", "Inner"], "the whole stack, never the nearest two");
    }
    // the ids are saved with their points, per system
    assert_eq!(sources(&s), ["`SP001` of `BIW`", "`SP002` of `BIW`", "`SP003` of `BIW`"]);
    let back = solidcraft_doc::format::read(&serde_json::to_string(&s.doc).unwrap()).unwrap();
    assert_eq!(back.welds, s.doc.welds);
    let status = s.execute("weld.status", &json!({})).unwrap();
    assert!(status["welds"].as_array().unwrap().iter().all(|w| w["status"] == "built"), "{status}");
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.doc.welds.is_empty(), "one undo takes the whole import back");
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(sources(&s).len(), 3);
}

/// W47: every row is a weld of its own, its pitch checked against the others': on 1 mm sheets ISO/DIS 14373 asks
/// 16 t = 16 mm. 15 apart both are told, by each other's number; 25 from the next is far enough. Out of the
/// design's welds (suppressed) a spot asks nothing.
#[test]
fn spots_of_two_welds_too_near_each_other_are_told_w47() {
    let mut s = sheets();
    import(&mut s, "x_mm,y_mm,z_mm,diameter_mm\n25,40,3,5\n40,40,3,5\n65,40,3,5\n", json!({})).unwrap();
    let told = |s: &mut Session| -> Vec<Vec<String>> {
        let status = s.execute("weld.status", &json!({})).unwrap();
        let notices = |w: &Value| w["notices"].as_array().into_iter().flatten().filter_map(|n| n.as_str().map(String::from)).collect::<Vec<_>>();
        status["welds"].as_array().unwrap().iter().map(|w| notices(w).into_iter().filter(|n| n.contains("centre to centre")).collect()).collect()
    };
    let [first, second, third]: [Vec<String>; 3] = told(&mut s).try_into().unwrap();
    for (told, other) in [(first, "W2"), (second, "W1")] {
        let [told] = told.as_slice() else { panic!("{told:?}") };
        assert!(["15.00 mm", "16.00 mm", format!("spot 1 of {other}").as_str()].iter().all(|part| told.contains(part)), "{told}");
    }
    // (the pitch counts for the weld's grade, W69)
    let status = s.execute("weld.status", &json!({})).unwrap();
    let graded: Vec<_> = status["welds"].as_array().unwrap().iter().map(|w| w["grade"].as_str().unwrap()).collect();
    assert_eq!(graded[..2], ["notice", "notice"], "{status}");
    assert!(third.is_empty(), "{third:?}");
    let id = s.doc.welds[1].id;
    s.execute("weld.suppress", &json!({"ids": [id], "suppressed": true})).unwrap();
    assert!(told(&mut s).iter().all(Vec::is_empty));
}

/// W47: the same spots, 15 and 25 apart, on 1 mm sheets of stainless steel. ISO/DIS 14373 is for low-carbon steel: the
/// welds say that they are not checked, which is no fault of theirs, and no steel rule is told. AWS C1.1 Table 15 asks
/// 14.3 mm at 0.86 and 15.9 at 1.02: at 1 mm the larger, and the pitch is told by it. It has no edge distance: told too.
#[test]
fn spots_on_stainless_steel_are_not_told_the_rule_for_steel_w47() {
    let mut s = sheets();
    import(&mut s, "x_mm,y_mm,z_mm,diameter_mm\n25,40,3,5\n40,40,3,5\n65,40,3,5\n", json!({})).unwrap();
    s.execute("material.assign", &json!({"bodies": ["Inner", "Middle", "Outer"], "material": "Stainless Steel"})).unwrap();
    let told = |s: &mut Session| -> Vec<(String, String)> {
        let status = s.execute("weld.status", &json!({})).unwrap();
        let words = |w: &Value| w["notices"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join("\n");
        status["welds"].as_array().unwrap().iter().map(|w| (w["grade"].as_str().unwrap().to_owned(), words(w))).collect()
    };
    for (grade, words) in told(&mut s) {
        assert!(grade == "ok" && words.contains("not checked") && words.contains("stainless steel"), "{grade}: {words}");
        assert!(!words.contains("centre to centre"), "{words}");
    }
    // the Weld panel's preview says the same
    let (mut settings, world) = (s.doc.welds[0].settings.clone(), s.world_state().unwrap());
    let preview = crate::weld_beads::build_weld_preview_saving(&mut settings, &world).unwrap();
    assert!(preview.notes.iter().all(|note| !note.contains("not checked")), "the builder knows no materials: {:?}", preview.notes);
    let preview = s.preview_by_metal(preview, &world);
    assert!(preview.notes.iter().any(|note| note.contains("not checked")), "{:?}", preview.notes);

    for weld in &mut s.doc_mut().welds {
        weld.settings.symbol_standard = "aws_a2_4_2020".into();
    }
    let [first, second, third]: [(String, String); 3] = told(&mut s).try_into().unwrap();
    for (grade, words) in [first, second] {
        assert_eq!(grade, "notice", "{words}");
        for part in ["15.00 mm", "15.90 mm", "stainless steel sheets", "Table 15", "edge distance of the spots is not checked"] {
            assert!(words.contains(part), "no {part}: {words}");
        }
    }
    assert!(third.0 == "ok" && !third.1.contains("centre to centre") && third.1.contains("edge distance of the spots is not checked"), "{third:?}");
}

#[test]
fn one_failing_row_imports_nothing_unless_partial_is_asked_for() {
    let mut s = sheets();
    // row 3 is in the air; row 5 names a sheet that is not there
    let text = "external_id,x_mm,y_mm,z_mm,diameter_mm,sheets\nA,25,40,3,5,\nB,45,40,9,5,\nC,65,40,3,5,Middle\nD,85,40,3,5,Brace\n";
    let (before, steps) = (s.doc.clone(), s.undo.len());
    let error = import(&mut s, text, json!({})).unwrap_err().to_string();
    assert!(error.contains("nothing was imported, 2 problems"), "{error}");
    assert!(error.contains("row 3: the point is on no body") && error.contains("row 5, `sheets`: no body is named `Brace`"), "{error}");
    assert_eq!((&*s.doc, s.undo.len()), (&*before, steps), "nothing saved, no undo step");
    let reply = import(&mut s, text, json!({"partial": true})).unwrap();
    let imported: Vec<_> =
        reply["imported"].as_array().unwrap().iter().map(|r| (r["row"].as_u64().unwrap(), r["number"].as_str().unwrap())).collect();
    assert_eq!(imported, [(2, "W1"), (4, "W2")]);
    let failed: Vec<_> = reply["failed"].as_array().unwrap().iter().map(|r| (r["row"].as_u64().unwrap(), r["field"].as_str())).collect();
    assert_eq!(failed, [(3, None), (5, Some("sheets"))]);
    assert_eq!((sources(&s), s.undo.len()), (vec!["`A`".to_string(), "`C`".into()], steps + 1), "one undo step");
    let named: Vec<_> = s.doc.welds[1].settings.picks["area"].iter().map(|p| p.body.as_deref().unwrap()).collect();
    assert_eq!(named, ["Middle"], "the sheets the file names, no other added");
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.doc.welds.is_empty());
    // a partial import with no row that fits imports nothing and is an error
    assert!(import(&mut s, "x_mm,y_mm,z_mm,diameter_mm\n1,1,9,5\n", json!({"partial": true})).is_err());
    assert_eq!(s.undo.len(), steps, "no step for an import that imported nothing");
}

#[test]
fn spots_and_ids_the_design_already_has_are_refused() {
    let mut s = sheets();
    import(&mut s, THREE, json!({})).unwrap();
    let before = s.doc.welds.clone();
    for (text, more, why) in [
        (THREE, json!({}), "row 2, `external_id`: the id `SP001` is already on a point of weld W1"),
        // the id is found although its point moved
        ("external_id,x_mm,y_mm,z_mm,diameter_mm\nSP002,10,10,3,5\n", json!({}), "the id `SP002` is already on a point of weld W2"),
        ("x_mm,y_mm,z_mm,diameter_mm\n25.02,40,3,5\n", json!({}), "row 2: weld W1 already has a spot at this place, on the same sheets"),
        ("x_mm,y_mm,z_mm,diameter_mm\n25.3,40,3,5\n", json!({"duplicate_distance": 0.5}), "weld W1 already has a spot at this place"),
        ("x_mm,y_mm,z_mm,diameter_mm\n10,10,3,5\n10.01,10,3,5\n", json!({}), "row 3: row 2 has a spot at this place"),
        ("external_id,x_mm,y_mm,z_mm,diameter_mm\nN1,10,10,3,5\nN1,20,10,3,5\n", json!({}), "row 3, `external_id`: the id is also row 2's"),
        ("x_mm,y_mm,z_mm,diameter_mm\n10,10,3,\n", json!({}), "row 2, `diameter_mm`: the value is missing"),
    ] {
        let error = import(&mut s, text, more).unwrap_err().to_string();
        assert!(error.contains(why), "{why}: {error}");
        assert_eq!(s.doc.welds, before);
    }
    // the same ids in another system, at other places, are other spots
    let moved = THREE.replace(",40,3,", ",20,3,");
    assert_eq!(import(&mut s, &moved, json!({"system": "Line 2"})).unwrap()["imported"].as_array().unwrap().len(), 3);
    assert_eq!(s.doc.welds.len(), 6);
}

/// W898: a row whose weld has a label is told with it, beside the number; a weld without one has none in the reply.
#[test]
fn a_row_of_a_labelled_weld_tells_its_label_w898() {
    let mut s = sheets();
    import(&mut s, THREE, json!({})).unwrap();
    let first = s.doc.welds[0].id;
    s.execute("weld.rename", &json!({"id": first, "name": "Rib"})).unwrap();
    for (how, list) in [("skip", "skipped"), ("update", "updated")] {
        let reply = import(&mut s, THREE, json!({"duplicates": how})).unwrap();
        let (named, other) = (&reply[list][0], &reply[list][1]);
        assert_eq!((&named["id"], &named["number"], &named["label"]), (&json!(first), &json!("W1"), &json!("Rib")), "{how}");
        assert!(other["number"] == "W2" && other.get("label").is_none(), "{how}: {other}");
    }
    // a file without its row: the weld is told as missing, by its label too
    let rest = THREE.replace("SP001,25,40,3,5\n", "");
    let reply = import(&mut s, &rest, json!({"duplicates": "skip"})).unwrap();
    assert_eq!(reply["missing"], json!([{"external_id": "SP001", "id": first, "number": "W1", "label": "Rib"}]));
}

#[test]
fn a_file_imported_again_skips_or_updates_the_welds_there_are() {
    let mut s = sheets();
    import(&mut s, THREE, json!({})).unwrap();
    let first = s.doc.welds[0].id;
    s.execute("weld.edit", &json!({"ids": [first], "set": {"wps": "WPS-7"}})).unwrap();
    let (before, steps) = (s.doc.welds.clone(), s.undo.len());
    // the same file again: every row is there, nothing changes and there is no undo step
    for (how, list) in [("skip", "skipped"), ("update", "updated")] {
        let reply = import(&mut s, THREE, json!({"duplicates": how})).unwrap();
        let numbers: Vec<_> = reply[list].as_array().unwrap().iter().map(|r| r["number"].as_str().unwrap()).collect();
        assert_eq!((numbers, &reply["imported"]), (vec!["W1", "W2", "W3"], &json!([])), "{how}");
        assert_eq!((&s.doc.welds, s.undo.len()), (&before, steps), "{how}");
    }
    // the next issue of the file: SP001 moved and is 4 mm, SP004 is new
    let next = "external_id,x_mm,y_mm,z_mm,diameter_mm\nSP001,25,20,3,4\nSP004,85,40,3,5\n";
    let reply = import(&mut s, next, json!({"duplicates": "update"})).unwrap();
    assert_eq!((&reply["updated"][0]["number"], &reply["imported"][0]["number"]), (&json!("W1"), &json!("W4")));
    assert_eq!((s.doc.welds.len(), s.undo.len()), (4, steps + 1), "one undo step");
    let w = &s.doc.welds[0];
    assert_eq!((w.id, w.settings.wps.as_deref(), w.settings.size["d"]), (first, Some("WPS-7"), 4.0), "the weld stays the one it was");
    assert_eq!(w.settings.picks["point"][1].point, Some([25.0, 20.0, 3.0]));
    assert_eq!(w.symbol, w.settings.symbol().ok(), "its symbol says the new diameter");
    assert_eq!(s.doc.welds[1..3], before[1..], "a weld the file does not name stays");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc.welds, before);
}

#[test]
fn points_between_the_sheets_are_moved_out_and_the_new_welds_grouped() {
    let mut s = sheets();
    // between `Middle` and `Outer` (z = 2): 1 mm through `Outer` to its outer face at z = 3
    let head = "external_id,x_mm,y_mm,z_mm,diameter_mm,top_sheet\n";
    let more = json!({"coordinates": "interface", "duplicates": "skip", "group": " Line 1 "});
    let steps = s.undo.len();
    let reply = import(&mut s, &format!("{head}SP001,25,40,2,5,Outer\nSP002,45,40,2,5,Outer\n"), more.clone()).unwrap();
    for (row, weld) in reply["imported"].as_array().unwrap().iter().zip(&s.doc.welds) {
        assert!((row["moved"].as_f64().unwrap() - 1.0).abs() < 1e-9, "{row}");
        let z = weld.settings.picks["point"][1].point.unwrap()[2];
        assert!((z - 3.0).abs() < 1e-9, "saved on the outer face: {z}");
    }
    assert_eq!((s.doc.welds.len(), s.undo.len()), (2, steps + 1), "the welds and their group are one undo step");
    // the next issue: SP002 is gone from it, SP003 is new and goes in the same group
    let reply = import(&mut s, &format!("{head}SP001,25,40,2,5,Outer\nSP003,65,40,2,5,Outer\n"), more).unwrap();
    assert_eq!(reply["missing"], json!([{"external_id": "SP002", "id": s.doc.welds[1].id, "number": "W2"}]));
    assert_eq!(s.doc.welds.len(), 3, "a weld the file no longer has stays");
    let group = &s.doc.browser_groups[0];
    assert_eq!((s.doc.browser_groups.len(), group.name.as_str(), group.folder.as_str()), (1, "Line 1", "welds"));
    let ids: Vec<String> = s.doc.welds.iter().map(|w| w.id.to_string()).collect();
    assert_eq!(group.item_keys().collect::<Vec<_>>(), ids);
}

#[test]
fn the_parameters_are_checked_and_nothing_is_guessed() {
    let mut s = sheets();
    for (p, why) in [
        (json!({"text": THREE}), "coordinates"),
        (json!({"text": THREE, "coordinates": "middle"}), "middle"),
        (json!({"text": THREE, "coordinates": "interface"}), "name it in `top_sheet`"),
        (json!({"text": THREE, "coordinates": "top_face", "group": " "}), "group"),
        (json!({"coordinates": "top_face"}), "give `text` or `path`"),
        (json!({"text": THREE, "path": "points.csv", "coordinates": "top_face"}), "give `text` or `path`"),
        (json!({"text": THREE, "coordinates": "top_face", "diameter": 5}), "diameter"),
        (json!({"text": THREE, "coordinates": "top_face", "duplicate_distance": -1}), "duplicate_distance"),
        (json!({"text": THREE, "coordinates": "top_face", "system": ""}), "system"),
        (json!({"text": "", "coordinates": "top_face"}), "the file is empty"),
    ] {
        let error = s.execute(CMD, &p).unwrap_err().to_string();
        assert!(error.contains(why), "{p}: {error}");
        assert!(s.doc.welds.is_empty());
    }
}
