//! `inspect.unused_step_data` on an assembly SolidCraft wrote, with records of information no
//! import uses added to the file.
use std::path::Path;

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;
use crate::schema::tests::{assert_keys, conforms};
use crate::schema::unused_step_data::{MAX_PARTS, UnusedStepData, UnusedStepDataParams};
use crate::schema::{input_schema_for, output_schema_for};

const CMD: &str = "inspect.unused_step_data";

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    let reply = s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    if id == CMD {
        let schema = output_schema_for::<UnusedStepData>();
        assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    }
    reply
}

fn error(s: &mut Session, p: Value) -> String {
    s.execute(CMD, &p).unwrap_err().to_string()
}

/// The id of the one record of `text` that holds `what`.
fn id(text: &str, what: &str) -> u64 {
    let mut lines = text.lines().filter(|l| l.contains(what));
    let (Some(line), None) = (lines.next(), lines.next()) else { panic!("one `{what}`") };
    line.trim_start_matches('#').split('=').next().unwrap().parse().unwrap()
}

/// An assembly of the parts Plate and Pin, as a STEP file in `dir` with a hole on the Plate, a
/// tolerance on a face of the Pin and a vendor's record of no part.
fn arm(dir: &Path) -> String {
    let mut s = Session::default();
    for (part, size) in [("Plate", [80, 40, 8]), ("Pin", [6, 6, 30])] {
        run(&mut s, "component.create", json!({"name": part, "parent": 0}));
        run(&mut s, "solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "body_name": part}));
    }
    let path = dir.join("arm.step").to_string_lossy().into_owned();
    run(&mut s, "file.export", json!({"path": path}));
    let text = std::fs::read_to_string(&path).unwrap();
    let shape = |part: &str| {
        let version = id(&text, &format!("=PRODUCT_DEFINITION_FORMATION('','',#{})", id(&text, &format!("=PRODUCT('','{part}'"))));
        let definition = id(&text, &format!("=PRODUCT_DEFINITION('design','',#{version},"));
        id(&text, &format!("=PRODUCT_DEFINITION_SHAPE('','',#{definition})"))
    };
    let body = id(&text, "=MANIFOLD_SOLID_BREP('Pin'");
    let representation = id(&text, &format!("=ADVANCED_BREP_SHAPE_REPRESENTATION('Pin',(#{body},"));
    let shell = text.lines().find(|l| l.starts_with(&format!("#{body}="))).unwrap().rsplit('#').next().unwrap().trim_end_matches(");").to_string();
    let faces = text.lines().find(|l| l.starts_with(&format!("#{shell}="))).unwrap();
    let face = faces.split("(#").nth(1).unwrap().split([',', ')']).next().unwrap();
    let (plate, pin) = (shape("Plate"), shape("Pin"));
    let more = format!(
        "#90001=BASIC_ROUND_HOLE_OCCURRENCE('6 mm','',#{plate},.T.,$);\n#90002=SHAPE_ASPECT('','',#{pin},.T.);\n\
         #90003=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#90002,#{representation},#{face});\n#90004=FLATNESS_TOLERANCE('','',$,#90002);\n\
         #90005=VENDOR_NOTE('Plate');\n"
    );
    let (head, tail) = text.rsplit_once("ENDSEC;").unwrap();
    std::fs::write(&path, format!("{head}{more}ENDSEC;{tail}")).unwrap();
    path
}

fn listed(kind: &str, name: &str, record: &str) -> Value {
    json!([{"kind": kind, "name": name, "count": 1, "records": [record]}])
}

/// #39239: the list stays with the design, by part, and says what is on faces, also after saving
/// the design and opening it, when the STEP file is gone.
#[test]
fn a_saved_design_still_lists_what_its_import_did_not_use() {
    let dir = tempfile::tempdir().unwrap();
    let step = arm(dir.path());
    let mut s = Session::default();
    let import = run(&mut s, "file.insert_step", json!({"path": step}));
    let feature = import["feature"].as_u64().unwrap();
    let plate = json!({"part": "Plate", "bodies": ["Plate"], "not_used": listed("hole_feature", "hole features", "BASIC_ROUND_HOLE_OCCURRENCE")});
    let pin = json!({"part": "Pin", "bodies": ["Pin"], "on_faces": listed("pmi", "PMI items", "FLATNESS_TOLERANCE")});
    let file = listed("other", "other records", "VENDOR_NOTE");
    let all = |parts: Value| json!({"imports": [{"feature": feature, "name": import["name"], "file": "arm.step", "parts": parts, "not_used": file.clone()}]});
    let before = run(&mut s, CMD, json!({}));
    assert_eq!(before, all(json!([plate, pin])));
    // It is as much as the import itself said.
    let said = import["not_used"].as_array().unwrap();
    assert_eq!(said.iter().map(|n| n["kind"].as_str().unwrap()).collect::<Vec<_>>(), ["hole_feature", "pmi", "other"]);

    std::fs::remove_file(&step).unwrap();
    let saved = dir.path().join("arm.sc");
    run(&mut s, "file.save", json!({"path": saved}));
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": saved}));
    let doc = s.doc.clone();
    assert_eq!(run(&mut s, CMD, json!({})), before);
    assert_eq!(run(&mut s, CMD, json!({"feature": feature})), before);
    assert!(std::sync::Arc::ptr_eq(&s.doc, &doc), "asking changes nothing");
    // A renamed body is found by its new name, and only its part is listed.
    run(&mut s, "body.rename", json!({"body": "Pin", "name": "Axle"}));
    let axle = json!({"part": "Pin", "bodies": ["Axle"], "on_faces": pin["on_faces"]});
    assert_eq!(run(&mut s, CMD, json!({"body": "Axle"})), all(json!([axle])));
    // So is it by the name a placed copy lists it under.
    run(&mut s, "occurrence.copy", json!({"component": "Pin", "translate": [30, 0, 0]}));
    let bodies: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
    let copy = bodies.iter().find(|name| name.starts_with("Axle (")).unwrap_or_else(|| panic!("{bodies:?}"));
    assert_eq!(run(&mut s, CMD, json!({"body": copy})), all(json!([axle])));
    assert!(error(&mut s, json!({"body": "Axle (Pin:9)"})).contains("no body `Axle (Pin:9)`"));
}

/// An import kept as bodies has no text to look in, and says so; what is no import is refused.
#[test]
fn an_import_without_its_text_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let step = arm(dir.path());
    let mut s = Session::default();
    let block = run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "Block"}))["feature"].clone();
    assert_eq!(run(&mut s, CMD, json!({})), json!({"imports": []}));
    let import = run(&mut s, "file.insert_step", json!({"path": step, "reader": "cadmpeg"}));
    let reply = run(&mut s, CMD, json!({"feature": import["feature"]}));
    let [one] = &reply["imports"].as_array().unwrap()[..] else { panic!("{reply}") };
    let note = one["note"].as_str().unwrap();
    assert!(note.contains("`arm.step`") && note.contains("no STEP text") && note.contains("cannot be listed"), "{note}");
    assert_eq!((&one["parts"], one.get("not_used")), (&json!([]), None));

    assert!(error(&mut s, json!({"feature": block})).contains("is no import of a STEP file"));
    assert!(error(&mut s, json!({"body": "Block"})).contains("`Block` was not read from a STEP file"));
    assert!(error(&mut s, json!({"body": "Nothing"})).contains("no body `Nothing`"));
    assert!(error(&mut s, json!({"body": 3})).contains("`body` must be a body's name"));
    assert!(error(&mut s, json!({"feature": 999_999})).contains("no feature"));
}

/// One body of a file was asked for: only its part is listed, and what is of no part.
#[test]
fn an_import_of_one_body_lists_only_its_part() {
    let dir = tempfile::tempdir().unwrap();
    let step = arm(dir.path());
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": step, "body_index": 1}));
    let name = s.model.state().bodies[0].name.clone();
    let reply = run(&mut s, CMD, json!({}));
    let parts = reply["imports"][0]["parts"].as_array().unwrap();
    assert_eq!(parts.iter().map(|p| (&p["part"], &p["bodies"])).collect::<Vec<_>>(), [(&json!("Pin"), &json!([name]))], "{reply}");
}

/// A design's STEP text is hostile input like the rest of it: text that does not read is a note,
/// and a file with more parts than a reply lists says how many it leaves out.
#[test]
fn damaged_text_and_many_parts_are_answered() {
    use solidcraft_doc::FeatureKind;
    let dir = tempfile::tempdir().unwrap();
    let step = arm(dir.path());
    let mut s = Session::default();
    let feature = run(&mut s, "file.insert_step", json!({"path": step}))["feature"].as_u64().unwrap();
    let set = |s: &mut Session, text: String| match s.doc_mut().feature_mut(feature).map(|f| &mut f.kind) {
        Some(FeatureKind::Import { step, .. }) => *step = text.into(),
        _ => panic!("the import"),
    };
    set(&mut s, "DATA; #1=".into());
    let one = run(&mut s, CMD, json!({}))["imports"][0].clone();
    assert!(one["note"].as_str().unwrap().contains("what else `arm.step` holds cannot be listed"), "{one}");
    let count = MAX_PARTS + 3;
    let mut text = String::from("ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\n");
    for i in 0..count {
        let n = 10 + 10 * i;
        text += &format!("#{n}=PRODUCT('','P{i}','',());\n#{}=PRODUCT_DEFINITION_FORMATION('','',#{n});\n", n + 1);
        text += &format!("#{}=PRODUCT_DEFINITION('','',#{},$);\n#{}=PRODUCT_DEFINITION_SHAPE('','',#{});\n", n + 2, n + 1, n + 3, n + 2);
        text += &format!("#{}=SHAPE_REPRESENTATION('',(),$);\n#{}=SHAPE_DEFINITION_REPRESENTATION(#{},#{});\n", n + 4, n + 5, n + 3, n + 4);
        text += &format!("#{}=VENDOR_NOTE(#{});\n", n + 6, n + 3);
    }
    set(&mut s, text + "ENDSEC;\nEND-ISO-10303-21;\n");
    let one = run(&mut s, CMD, json!({}))["imports"][0].clone();
    assert_eq!((one["parts"].as_array().unwrap().len(), &one["more_parts"]), (MAX_PARTS, &json!(3)));
}

#[test]
fn the_schemas_name_what_the_command_reads() {
    assert_keys(input_schema_for::<UnusedStepDataParams>(), &["body", "feature"]);
    assert!(serde_json::from_value::<UnusedStepDataParams>(json!({"feature": "Import arm", "body": null})).is_ok());
    assert!(serde_json::from_value::<UnusedStepDataParams>(json!({"feature": []})).is_err());
}
