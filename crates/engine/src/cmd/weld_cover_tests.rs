//! Welds compared with the design's procedures and the library's: what fits comes first, what cannot be
//! told is named, and nothing is changed.

use crate::Session;
use crate::schema::output_schema_for;
use crate::schema::tests::conforms;
use crate::schema::weld_cover::WeldCoverChecked;
use serde_json::{Value, json};

/// Runs `id` and checks its reply against its schema.
fn check(s: &mut Session, id: &str, p: Value) -> Value {
    let reply = s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    let schema = serde_json::to_value(output_schema_for::<WeldCoverChecked>()).unwrap();
    assert!(conforms(&schema, &schema, &reply), "{reply}");
    reply
}

/// The points of a procedure's entry that are `fit`.
fn points(entry: &Value, fit: &str) -> Vec<String> {
    let points = entry["points"].as_array().unwrap().iter().filter(|p| p["fit"] == fit);
    points.map(|p| p["on"].as_str().unwrap().to_owned()).collect()
}

/// A fillet between a base and a web, both 8 thick (`tests::tee_weld`), in process 135 and position PB.
fn welded(s: &mut Session) -> Value {
    let p = crate::tests::tee_weld(s, 0, json!({"process": "135", "position": "PB"}));
    s.execute("weld.create", &p).unwrap()["id"].clone()
}

/// Two made-up procedures: 3 to 12 mm in 135, and up to 5 mm in 141.
fn procedures() -> [Value; 2] {
    let cover = |process: &str, thickness: Value| json!({"processes": [process], "weld_kinds": ["fillet"], "positions": ["PA", "PB"], "materials": ["Steel"], "thickness_mm": thickness});
    [
        json!({"number": "WPS-1", "cover": cover("141", json!({"max": 5.0}))}),
        json!({"number": "WPS-2", "preliminary": true, "cover": cover("135", json!({"min": 3.0, "max": 12.0}))}),
    ]
}

#[test]
fn a_weld_is_compared_with_the_design_s_procedures() {
    let mut s = Session::default();
    let id = welded(&mut s);
    assert_eq!(check(&mut s, "weld.procedure.check", json!({})), json!({"welds": []}), "nothing for one who has entered nothing");
    for procedure in procedures() {
        s.execute("weld.procedure.set", &json!({"procedure": procedure})).unwrap();
    }
    let checked = check(&mut s, "weld.procedure.check", json!({}));
    let of = &checked["welds"][0]["procedures"];
    assert_eq!((&checked["welds"][0]["id"], &of[0]["number"], &of[1]["number"]), (&id, &json!("WPS-2"), &json!("WPS-1")), "the better one first");
    // no part has a material yet
    assert_eq!((&of[0]["fit"], &of[0]["preliminary"]), (&json!("not_checked"), &json!(true)));
    assert_eq!(points(&of[0], "not_checked"), ["materials"]);
    assert_eq!(&of[1]["fit"], "outside");
    assert_eq!(points(&of[1], "outside"), ["processes", "thickness_mm"]);

    s.execute("material.assign", &json!({"bodies": ["Base0", "Web0"], "material": "Steel"})).unwrap();
    let (doc, undo) = (s.doc.to_json(), s.undo.len());
    let checked = check(&mut s, "weld.procedure.check", json!({"ids": [id], "number": "WPS-2"}));
    let of = &checked["welds"][0]["procedures"];
    assert_eq!((of.as_array().unwrap().len(), &of[0]["fit"]), (1, &json!("fits")));
    let thickness = json!({"on": "thickness_mm", "clause": "ISO 15609-1:2019 4.3.2", "fit": "fits", "found": ["Base0: 8 mm", "Web0: 8 mm"]});
    assert_eq!(of[0]["points"][4], thickness);
    assert_eq!((s.doc.to_json(), s.undo.len()), (doc, undo), "nothing is changed");
    // f038h: in an inch design the same plates are 8 / 25.4 = 0.315 in, and still between 3 and 12 mm
    s.execute("document.units", &json!({"units": "in"})).unwrap();
    let checked = check(&mut s, "weld.procedure.check", json!({"ids": [id], "number": "WPS-2"}));
    let point = &checked["welds"][0]["procedures"][0]["points"][4];
    assert_eq!((&point["fit"], &point["found"]), (&json!("fits"), &json!(["Base0: 0.315 in", "Web0: 0.315 in"])));

    for wrong in [json!({"number": "WPS-3"}), json!({"ids": []}), json!({"ids": [999_999]}), json!({"wps": "WPS-1"})] {
        assert!(s.execute("weld.procedure.check", &wrong).is_err(), "{wrong}");
    }
    // 1000 procedures for 11 welds is over 10000 comparisons
    let (weld, own) = (s.doc.welds[0].clone(), s.doc.weld_procedures[0].clone());
    let doc = s.doc_mut();
    doc.welds = (1..12)
        .map(|id| {
            let mut copy = weld.clone();
            copy.id = id;
            copy
        })
        .collect();
    doc.weld_procedures = vec![own; 1000];
    let refused = s.execute("weld.procedure.check", &json!({})).unwrap_err().to_string();
    assert!(refused.contains("over 10000"), "{refused}");
}
