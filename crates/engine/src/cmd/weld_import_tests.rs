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
    s.execute("weld.standard", &json!({"standard": "aws_a2_4_2020", "limits": "iso5817"})).unwrap();
    import(&mut s, THREE, json!({"system": "BIW"})).unwrap();
    assert_eq!(s.doc.welds.len(), 3);
    for weld in &s.doc.welds {
        assert_eq!(weld.settings.symbol_standard, "aws_a2_4_2020", "{} still on its own standard", weld.number);
        assert_eq!(weld.settings.acceptance.name(), "iso5817", "{}: the design's limits (#40780)", weld.number);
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

#[test]
fn the_parameters_are_checked_and_nothing_is_guessed() {
    let mut s = sheets();
    for (p, why) in [
        (json!({"text": THREE}), "coordinates"),
        (json!({"text": THREE, "coordinates": "interface"}), "interface"),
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
