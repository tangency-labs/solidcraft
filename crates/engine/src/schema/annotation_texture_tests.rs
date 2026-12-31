use serde_json::Value;
use solidcraft_derive::json;

use super::*;
use crate::schema::annotation::{ChangeResult, ItemResult};
use crate::schema::tests::{assert_keys, assert_strict_keeps_todays_errors, conforms, session_at};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

/// Every word a line, a symbol or a lay takes, one indication for each: with a lower limit or a
/// minimum, a process and the all-round mark somewhere among them.
fn every_word() -> Vec<Value> {
    let iso = |parameter: &str, tolerance: &str, acceptance: &str| json!({"standard": STANDARDS[0], "lines": [{"parameter": parameter, "tolerance": tolerance, "limit_um": 0.8, "acceptance": acceptance}]});
    let asme = |unit: &str, parameter: &str| json!({"standard": STANDARDS[1], "unit": unit, "lines": [{"parameter": parameter, "maximum": 32.0, "minimum": 16.0}]});
    let record = |specification: Value, kind: &str, lay: Value| json!({"specification": specification, "kind": kind, "lay": lay, "process": "ground", "all_round": true});
    let first = || iso("Ra", "upper", "maximum");
    let mut all: Vec<Value> = ISO_PARAMETERS.iter().map(|p| record(iso(p, "upper", "maximum"), "any_process", Value::Null)).collect();
    all.extend(TOLERANCES.iter().map(|t| record(iso("Ra", t, "maximum"), "any_process", Value::Null)));
    all.extend(ACCEPTANCES.iter().map(|a| record(iso("Ra", "upper", a), "any_process", Value::Null)));
    all.extend(UNITS.iter().flat_map(|u| ASME_PARAMETERS.iter().map(|p| record(asme(u, p), "any_process", Value::Null))));
    all.extend(KINDS.iter().map(|k| record(first(), k, Value::Null)));
    all.extend(LAYS.iter().map(|l| record(first(), "any_process", json!(l))));
    all
}

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(input_schema_for::<TextureAddParams>(), &["at", "controls", "dry_run", "indication", "plane"]);
    assert_keys(input_schema_for::<TextureEditParams>(), &["dry_run", "set", "texture"]);
    assert_keys(input_schema_for::<TextureParams>(), &["texture"]);
}

/// The parameter reads every word it lists as the saved record writes it: what an inspect returns
/// can be given back as it is, and the schema takes it.
#[test]
fn an_indication_is_given_as_the_record_saves_it() {
    let schema = input_schema_for::<TextureAddParams>();
    let schema = schema.as_value();
    let indications = every_word();
    // 8 ISO parameters, 2 senses, 3 rules, 2 units × 6 ASME parameters, 3 symbols, 7 lays.
    assert_eq!(indications.len(), 8 + 2 + 3 + 12 + 3 + 7);
    for given in indications {
        let IndicationParam(read) = serde_json::from_value(given.clone()).unwrap_or_else(|e| panic!("{given}: {e}"));
        assert_eq!(serde_json::to_value(&read).unwrap(), given);
        let params = json!({"plane": 1, "controls": {"face": [0, 0, 0]}, "at": [0, 0], "indication": given});
        assert!(conforms(schema, schema, &params), "{params}");
    }
    // What may be left out: a lay, a process, the all-round mark and a minimum.
    let short = json!({"specification": {"standard": STANDARDS[1], "unit": "micrometre", "lines": [{"parameter": "Ra", "maximum": 0.8}]}, "kind": "any_process"});
    let params = json!({"plane": 1, "controls": {"face": [0, 0, 0]}, "at": [0, 0], "indication": short});
    assert!(conforms(schema, schema, &params));
    let read: TextureAddParams = serde_json::from_value(params).unwrap();
    assert_eq!((read.indication.0.lay, read.indication.0.process, read.indication.0.all_round, read.dry_run), (None, None, false, false));
}

/// The schema refuses what the reader refuses, wherever a schema can say it.
#[test]
fn the_schema_and_the_reader_refuse_the_same_indications() {
    let schema = input_schema_for::<TextureAddParams>();
    let schema = schema.as_value();
    let good = json!({"plane": 1, "controls": {"face": [0, 0, 0]}, "at": [0, 0], "indication": every_word().swap_remove(0)});
    let line = "/indication/specification/lines/0";
    for (place, key, value) in [
        (line, "acceptance", None),
        (line, "filter", Some(json!(0.8))),
        (line, "parameter", Some(json!("Sa"))),
        (line, "limit_um", Some(json!(0))),
        (line, "limit_um", Some(json!(1e7))),
        ("/indication/specification", "standard", Some(json!("iso_1302_2002"))),
        ("/indication/specification", "standard", Some(json!(STANDARDS[1]))),
        ("/indication/specification", "lines", Some(json!([]))),
        ("/indication", "kind", None),
        ("/indication", "lay", Some(json!("spiral"))),
        ("/indication", "process", Some(json!(""))),
        ("/indication", "all_round", Some(Value::Null)),
        ("/indication", "allowance", Some(json!(0.5))),
        ("/controls", "edge", Some(json!([0, 0, 0]))),
        ("/controls", "face", None),
    ] {
        let mut params = good.clone();
        let at = params.pointer_mut(place).and_then(Value::as_object_mut).unwrap();
        match value {
            Some(value) => drop(at.insert(key.to_owned(), value)),
            None => drop(at.remove(key)),
        }
        assert!(serde_json::from_value::<TextureAddParams>(params.clone()).is_err(), "{params}");
        assert!(!conforms(schema, schema, &params), "{params}");
    }
    assert!(conforms(schema, schema, &good));
}

#[test]
fn strict_keeps_todays_errors() {
    let mut no_rule = every_word().swap_remove(0);
    no_rule["specification"]["lines"][0].as_object_mut().unwrap().remove("acceptance");
    assert_strict_keeps_todays_errors(&[
        ("annotation.texture.add", json!({"plane": 1, "controls": {"face": [0, 0, 0]}, "at": [0, 0], "indication": no_rule})),
        ("annotation.texture.add", json!({"plane": 1, "controls": {"edge": [0, 0, 0]}, "at": [0, 0], "indication": every_word().swap_remove(0)})),
        ("annotation.texture.edit", json!({"texture": 1, "set": {"indication": no_rule}})),
        ("annotation.texture.inspect", json!({"texture": "one"})),
    ]);
}

#[test]
fn replies_match_the_output_schemas() {
    let mut s = session_at(ParamCheck::Strict);
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run("solid.box", json!({"length": 40, "width": 30, "height": 10}));
    let plane = run("annotation.plane.add", json!({"on": {"view": "top"}}))["plane"].clone();
    let (item, change) = (output_schema_for::<ItemResult>(), output_schema_for::<ChangeResult>());
    let matches = |schema: &Schema, reply: &Value| assert!(conforms(schema.as_value(), schema.as_value(), reply), "{reply}");
    let add = |dry_run: bool| json!({"plane": plane, "controls": {"face": [20, 15, 10]}, "at": [0, 0], "indication": every_word().swap_remove(0), "dry_run": dry_run});
    matches(&item, &run("annotation.texture.add", add(true)));
    let added = run("annotation.texture.add", add(false));
    matches(&item, &added);
    let id = &added["id"];
    matches(&item, &run("annotation.texture.inspect", json!({"texture": id})));
    matches(&change, &run("annotation.texture.edit", json!({"texture": id, "set": {"at": [5, 5]}, "dry_run": true})));
    matches(&change, &run("annotation.texture.edit", json!({"texture": id, "set": {"at": [5, 5]}})));
    matches(&change, &run("annotation.texture.delete", json!({"texture": id})));
}
