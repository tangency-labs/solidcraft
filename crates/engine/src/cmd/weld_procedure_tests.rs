//! A procedure entered in a design marks its welds, changes none until it is applied, and is saved.

use crate::Session;
use crate::schema::tests::{assert_keys, conforms};
use crate::schema::weld_procedure::*;
use crate::schema::{input_schema_for, output_schema_for};
use serde_json::{Value, json};

/// Runs `id` and checks its reply against `schema`.
fn run(s: &mut Session, id: &str, p: Value, schema: schemars::Schema) -> Value {
    let reply = s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    let schema = serde_json::to_value(schema).unwrap();
    assert!(conforms(&schema, &schema, &reply), "{reply}");
    reply
}

/// Two fillets on joints of their own, the first in process 111 to WPS-017: their ids.
fn two_welds(s: &mut Session) -> [u64; 2] {
    [(0, json!({"wps": "WPS-017", "process": "111"})), (1, json!({}))].map(|(n, extra)| {
        let p = crate::tests::tee_weld(s, n, extra);
        s.execute("weld.create", &p).unwrap()["id"].as_u64().unwrap()
    })
}

#[test]
fn a_changed_procedure_marks_its_welds_and_apply_gives_it_to_them() {
    assert_keys(input_schema_for::<WeldProcedureSetParams>(), &["origin", "procedure"]);
    assert_keys(input_schema_for::<WeldProcedureApplyParams>(), &["ids", "number"]);
    let mut s = Session::default();
    let [first, second] = two_welds(&mut s);
    let mut procedure = json!({"number": "WPS-017", "cover": {"processes": ["135"], "thickness_mm": {"min": 3.0, "max": 12.0}},
        "filler": {"designation": "ISO 14341-A G 3Si1", "form": "wire", "diameter_mm": 1.2}, "preheat": "min 100 °C", "interpass": "max 250 °C",
        "runs": [{"run": "1", "process": "135", "current": "180 to 220 A"}]});
    let before = (s.undo.len(), s.doc.welds.clone());
    let saved = run(&mut s, "weld.procedure.set", json!({"procedure": procedure}), output_schema_for::<WeldProcedureSaved>());
    assert_eq!((&saved["number"], &saved["replaced"]), (&json!("WPS-017"), &json!(false)));
    assert_eq!(saved["welds"], json!([{"id": first, "name": "W1", "differs": ["process", "filler", "treatment"]}]));
    assert_eq!((s.undo.len(), s.doc.welds.clone()), (before.0 + 1, before.1), "one undo step, no weld changed");
    // the same again is no change
    run(&mut s, "weld.procedure.set", json!({"procedure": procedure}), output_schema_for::<WeldProcedureSaved>());
    assert_eq!(s.undo.len(), before.0 + 1);

    let applied = run(&mut s, "weld.procedure.apply", json!({"number": "WPS-017"}), output_schema_for::<WeldProcedureApplied>());
    assert_eq!(applied["applied"], json!([first]), "the weld that names it");
    let weld = s.doc.welds.iter().find(|w| w.id == first).unwrap();
    let is = &weld.settings;
    assert_eq!((is.process.as_deref(), is.filler.as_deref()), (Some("135"), Some("ISO 14341-A G 3Si1")));
    let treatment = is.treatment.as_ref().unwrap();
    assert_eq!((treatment.preheat.as_deref(), treatment.interpass.as_deref()), (Some("min 100 °C"), Some("max 250 °C")));
    assert_eq!(weld.symbol, is.symbol().ok(), "a built symbol follows the settings");
    assert_eq!(s.doc.welds.iter().find(|w| w.id == second).unwrap().settings.wps, None);

    // the procedure changes: the weld is told as different and stays as it was
    procedure["quality"] = json!("ISO 5817-B");
    let saved = run(&mut s, "weld.procedure.set", json!({"procedure": procedure}), output_schema_for::<WeldProcedureSaved>());
    assert_eq!((&saved["replaced"], &saved["welds"][0]["differs"]), (&json!(true), &json!(["quality"])));
    assert!(s.doc.welds.iter().all(|w| w.settings.quality.is_none()));
    let listed = run(&mut s, "weld.procedure.list", json!({}), output_schema_for::<WeldProcedures>());
    assert_eq!((&listed["procedures"][0]["procedure"], &listed["procedures"][0]["welds"][0]["id"]), (&procedure, &json!(first)));
    // to both welds, one of which did not name it, in one undo step
    let undo = s.undo.len();
    run(&mut s, "weld.procedure.apply", json!({"number": "WPS-017", "ids": [first, second]}), output_schema_for::<WeldProcedureApplied>());
    assert_eq!(s.undo.len(), undo + 1);
    assert!(s.doc.welds.iter().all(|w| w.settings.quality.as_deref() == Some("ISO 5817-B") && w.settings.wps.as_deref() == Some("WPS-017")));

    // its pre-heat taken out: both welds are told as different, and stay so until it is applied
    for gone in ["preheat", "interpass"] {
        procedure.as_object_mut().unwrap().remove(gone);
    }
    let saved = run(&mut s, "weld.procedure.set", json!({"procedure": procedure}), output_schema_for::<WeldProcedureSaved>());
    assert_eq!(saved["welds"].as_array().unwrap().iter().map(|w| &w["differs"]).collect::<Vec<_>>(), [&json!(["treatment"]); 2]);
    assert!(s.doc.welds.iter().all(|w| w.settings.treatment.is_some()));
    run(&mut s, "weld.procedure.apply", json!({"number": "WPS-017"}), output_schema_for::<WeldProcedureApplied>());
    assert!(s.doc.welds.iter().all(|w| w.settings.treatment.is_none()));

    // saved with the design, and gone from it without its welds changing
    let back = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
    assert_eq!(back.weld_procedures, s.doc.weld_procedures);
    let welds = s.doc.welds.clone();
    run(&mut s, "weld.procedure.delete", json!({"number": "WPS-017"}), output_schema_for::<WeldProcedureDeleted>());
    assert!(!s.doc.to_json().contains("weld_procedures"), "a design with none saves nothing");
    assert!(s.doc.welds == welds);
}

#[test]
fn wrong_procedure_calls_change_nothing() {
    let mut s = Session::default();
    let [first, _] = two_welds(&mut s);
    s.execute("weld.procedure.set", &json!({"procedure": {"number": "WPS-1", "cover": {"processes": ["135"]}}})).unwrap();
    let doc = s.doc.to_json();
    for (id, wrong) in [
        ("weld.procedure.set", json!({})),
        ("weld.procedure.set", json!({"procedure": {"number": " "}})),
        ("weld.procedure.set", json!({"procedure": {"number": "WPS-2", "fillers": []}})),
        ("weld.procedure.set", json!({"procedure": {"number": "WPS-2", "cover": {"processes": ["MAG"]}}})),
        ("weld.procedure.set", json!({"procedure": {"number": "WPS-2", "filler": {"designation": "x", "diameter_mm": -1}}})),
        ("weld.procedure.set", json!({"procedure": {"number": "WPS-2", "interpass": "i".repeat(65)}})),
        ("weld.procedure.delete", json!({"number": "WPS-2"})),
        ("weld.procedure.apply", json!({"number": "WPS-2"})),
        // no weld names it, and none is given
        ("weld.procedure.apply", json!({"number": "WPS-1"})),
        ("weld.procedure.apply", json!({"number": "WPS-1", "ids": [first, 999_999]})),
    ] {
        assert!(s.execute(id, &wrong).is_err(), "{id} {wrong}");
    }
    assert_eq!(s.doc.to_json(), doc);
}

#[test]
fn separate_preheat_and_interpass_apply_remove_and_round_trip() {
    let mut s = Session::default();
    let [first, second] = two_welds(&mut s);
    s.execute("weld.edit", &json!({"ids": [second], "set": {"treatment": {"preheat": "shop 120 °C"}}})).unwrap();

    let (long_preheat, long_interpass) = ("p".repeat(64), "i".repeat(64));
    let mut procedure = json!({"number": "WPS-017", "cover": {}, "preheat": long_preheat, "interpass": long_interpass});
    run(&mut s, "weld.procedure.set", json!({"procedure": procedure}), output_schema_for::<WeldProcedureSaved>());
    let listed = run(&mut s, "weld.procedure.list", json!({}), output_schema_for::<WeldProcedures>());
    assert_eq!(listed["procedures"][0]["procedure"], procedure);
    run(&mut s, "weld.procedure.apply", json!({"number": "WPS-017", "ids": [first, second]}), output_schema_for::<WeldProcedureApplied>());
    let reopened = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
    for weld in &reopened.welds {
        let t = weld.settings.treatment.as_ref().unwrap();
        assert_eq!((t.preheat.as_deref(), t.interpass.as_deref()), (Some(long_preheat.as_str()), Some(long_interpass.as_str())));
    }

    // removing preheat alone keeps interpass, and undo restores both welds atomically
    procedure.as_object_mut().unwrap().remove("preheat");
    run(&mut s, "weld.procedure.set", json!({"procedure": procedure}), output_schema_for::<WeldProcedureSaved>());
    let before_apply = s.doc.welds.clone();
    run(&mut s, "weld.procedure.apply", json!({"number": "WPS-017"}), output_schema_for::<WeldProcedureApplied>());
    for weld in &s.doc.welds {
        let t = weld.settings.treatment.as_ref().unwrap();
        assert_eq!((t.preheat.as_deref(), t.interpass.as_deref()), (None, Some(long_interpass.as_str())));
    }
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc.welds, before_apply);

    // restoring preheat and removing interpass alone keeps preheat
    procedure["preheat"] = json!(long_preheat);
    run(&mut s, "weld.procedure.set", json!({"procedure": procedure}), output_schema_for::<WeldProcedureSaved>());
    procedure.as_object_mut().unwrap().remove("interpass");
    run(&mut s, "weld.procedure.set", json!({"procedure": procedure}), output_schema_for::<WeldProcedureSaved>());
    run(&mut s, "weld.procedure.apply", json!({"number": "WPS-017"}), output_schema_for::<WeldProcedureApplied>());
    for weld in &s.doc.welds {
        let t = weld.settings.treatment.as_ref().unwrap();
        assert_eq!((t.preheat.as_deref(), t.interpass.as_deref()), (Some(long_preheat.as_str()), None));
    }

    // interpass-only procedure preserves a weld's own preheat
    let interpass_only = json!({"number": "WPS-IP", "interpass": "max 200 °C"});
    run(&mut s, "weld.procedure.set", json!({"procedure": interpass_only}), output_schema_for::<WeldProcedureSaved>());
    s.execute("weld.edit", &json!({"ids": [second], "set": {"treatment": {"preheat": "shop 120 °C"}}})).unwrap();
    run(&mut s, "weld.procedure.apply", json!({"number": "WPS-IP", "ids": [second]}), output_schema_for::<WeldProcedureApplied>());
    let t = s.doc.welds.iter().find(|w| w.id == second).unwrap().settings.treatment.as_ref().unwrap();
    assert_eq!((t.preheat.as_deref(), t.interpass.as_deref()), (Some("shop 120 °C"), Some("max 200 °C")));
}

#[test]
fn switching_a_legacy_combined_weld_to_an_interpass_only_procedure_cleans_preheat() {
    let mut s = Session::default();
    let [first, second] = two_welds(&mut s);
    // v0.80.0 procedures and welds holding legacy combined preheat strings
    run(
        &mut s,
        "weld.procedure.set",
        json!({"procedure": {"number": "WPS-017", "preheat": "min 100 °C", "interpass": "max 250 °C"}}),
        output_schema_for::<WeldProcedureSaved>(),
    );
    run(
        &mut s,
        "weld.procedure.set",
        json!({"procedure": {"number": "WPS-OLD-IP", "interpass": "max 250 °C"}}),
        output_schema_for::<WeldProcedureSaved>(),
    );
    run(
        &mut s,
        "weld.procedure.set",
        json!({"procedure": {"number": "WPS-2", "interpass": "max 200 °C"}}),
        output_schema_for::<WeldProcedureSaved>(),
    );
    s.execute("weld.edit", &json!({"ids": [first], "set": {"wps": "WPS-017", "treatment": {"preheat": "min 100 °C, interpass max 250 °C"}}}))
        .unwrap();
    s.execute("weld.edit", &json!({"ids": [second], "set": {"wps": "WPS-OLD-IP", "treatment": {"preheat": "interpass max 250 °C"}}})).unwrap();

    run(&mut s, "weld.procedure.apply", json!({"number": "WPS-2", "ids": [first, second]}), output_schema_for::<WeldProcedureApplied>());
    let t1 = s.doc.welds.iter().find(|w| w.id == first).unwrap().settings.treatment.as_ref().unwrap();
    assert_eq!((t1.preheat.as_deref(), t1.interpass.as_deref()), (Some("min 100 °C"), Some("max 200 °C")));
    let t2 = s.doc.welds.iter().find(|w| w.id == second).unwrap().settings.treatment.as_ref().unwrap();
    assert_eq!((t2.preheat.as_deref(), t2.interpass.as_deref()), (None, Some("max 200 °C")));

    // retyping wps to WPS-2 first, then applying WPS-2 still splits WPS-017's legacy string
    s.execute("weld.edit", &json!({"ids": [first], "set": {"wps": "WPS-2", "treatment": {"preheat": "min 100 °C, interpass max 250 °C"}}})).unwrap();
    run(&mut s, "weld.procedure.apply", json!({"number": "WPS-2", "ids": [first]}), output_schema_for::<WeldProcedureApplied>());
    let t1 = s.doc.welds.iter().find(|w| w.id == first).unwrap().settings.treatment.as_ref().unwrap();
    assert_eq!((t1.preheat.as_deref(), t1.interpass.as_deref()), (Some("min 100 °C"), Some("max 200 °C")));

    // revising WPS-017 (moving old combined text into taken_out), then applying WPS-2 still splits it cleanly
    s.execute("weld.edit", &json!({"ids": [first], "set": {"wps": "WPS-017", "treatment": {"preheat": "min 100 °C, interpass max 250 °C"}}}))
        .unwrap();
    s.execute("weld.edit", &json!({"ids": [second], "set": {"wps": "WPS-OLD-IP", "treatment": {"preheat": "interpass max 250 °C"}}})).unwrap();
    run(&mut s, "weld.procedure.set", json!({"procedure": {"number": "WPS-017"}}), output_schema_for::<WeldProcedureSaved>());
    run(&mut s, "weld.procedure.set", json!({"procedure": {"number": "WPS-OLD-IP"}}), output_schema_for::<WeldProcedureSaved>());
    run(&mut s, "weld.procedure.apply", json!({"number": "WPS-2", "ids": [first, second]}), output_schema_for::<WeldProcedureApplied>());
    let t1 = s.doc.welds.iter().find(|w| w.id == first).unwrap().settings.treatment.as_ref().unwrap();
    assert_eq!((t1.preheat.as_deref(), t1.interpass.as_deref()), (Some("min 100 °C"), Some("max 200 °C")));
    let t2 = s.doc.welds.iter().find(|w| w.id == second).unwrap().settings.treatment.as_ref().unwrap();
    assert_eq!((t2.preheat.as_deref(), t2.interpass.as_deref()), (None, Some("max 200 °C")));

    // Case A: WPS-A and WPS-B both start with identical temperatures; revising WPS-B to drop them and
    // applying WPS-B clears the weld's legacy combined preheat rather than splitting it via WPS-A
    let mut s = Session::default();
    let [first, _] = two_welds(&mut s);
    for number in ["WPS-A", "WPS-B"] {
        run(
            &mut s,
            "weld.procedure.set",
            json!({"procedure": {"number": number, "preheat": "min 100 °C", "interpass": "max 250 °C"}}),
            output_schema_for::<WeldProcedureSaved>(),
        );
    }
    s.execute("weld.edit", &json!({"ids": [first], "set": {"wps": "WPS-B", "treatment": {"preheat": "min 100 °C, interpass max 250 °C"}}})).unwrap();
    run(&mut s, "weld.procedure.set", json!({"procedure": {"number": "WPS-B"}}), output_schema_for::<WeldProcedureSaved>());
    run(&mut s, "weld.procedure.apply", json!({"number": "WPS-B", "ids": [first]}), output_schema_for::<WeldProcedureApplied>());
    assert_eq!(s.doc.welds.iter().find(|w| w.id == first).unwrap().settings.treatment, None);
}
