use super::*;
use serde_json::json;

fn example() -> Value {
    json!({"format":"solidcraft/96","units":"mm","params":[{"name":"pitch","unit":"mm","expr":"20 mm","model":false}],
        "features":[{"id":41,"type":"box","name":"Rocker","width":"pitch","corner":[-1.1,0.0,-0.0]},
            {"id":27,"type":"fillet","name":"Radii","radius":"4","edge_names":["F41:+x|F41:-z"]}],
        "sheet":{"rules":[{"name":"1\" & 2' > A","thickness":"1.8","gap":null}]},"next_id":42})
}

#[test]
fn preserves_records_spans_and_non_ascii_strings() {
    let mut doc = example();
    doc["features"][0]["name"] = json!("ℓ\" <angle> \\ \n ♡ {} &amp;");
    let text = emit(&doc).unwrap();
    let h = parse(&text).unwrap();
    assert_eq!(h.document, doc);
    assert!(text[h.features[&27].clone()].starts_with("<feature id={27} type=\"fillet\""));
    assert!(text[h.parameters["pitch"].clone()].starts_with("<parameter name=\"pitch\""));
    assert_eq!(rewrite(&text, &doc).unwrap(), text);
}

#[test]
fn native_edit_keeps_user_formatting_around_changed_radius() {
    let mut doc = example();
    let source = emit(&doc)
        .unwrap()
        .replace("<feature id={41}", "{/* Design */}\n    <feature /* selected */ id={41}")
        .replace("radius=\"4\"", "radius = {'4'}")
        .replace("type=\"fillet\"", "type='fillet'");
    doc["features"][1]["radius"] = json!("3 mm");
    let changed = rewrite(&source, &doc).unwrap();
    assert_eq!(changed, source.replace("{'4'}", "\"3 mm\""));
    let commented = source.replace("{'4'}", "{/* retain */ '4'}");
    assert!(rewrite(&commented, &doc).is_err());
}

#[test]
fn stable_keyed_nodes_survive_insert_delete_and_reorder() {
    let mut doc = example();
    let source = emit(&doc).unwrap().replace("<feature id={41}", "<feature /* keep me */ id={41}");
    let features = doc["features"].as_array_mut().unwrap();
    features.swap(0, 1);
    features.insert(0, json!({"id":72,"type":"sphere","name":"First"}));
    let changed = rewrite(&source, &doc).unwrap();
    assert!(changed.contains("/* keep me */ id={41}"));
    assert_eq!(parse(&changed).unwrap().document, doc);
    doc["features"].as_array_mut().unwrap().remove(1);
    doc["params"].as_array_mut().unwrap().clear();
    doc["appearances"] = json!({"Paint":{"blue":true}});
    let reduced = rewrite(&changed, &doc).unwrap();
    assert_eq!(parse(&reduced).unwrap().document, doc);
}

#[test]
fn only_unambiguous_literal_data_is_accepted() {
    let text = emit(&example()).unwrap();
    for bad in [
        "id={41}",
        "id={27} type='box'",
        "id={call()}",
        "id={1/0}",
        "id={-1}",
        "id={1e999}",
        "id={27} data={{a:1,a:2}}",
        "id={27} data={{'__proto__':1}}",
        "id={27} {...props}",
        "id={27} data={{['value']:1}}",
        "id={27} data={[,1]}",
        "id={27} data={true && false}",
    ] {
        let err = parse(&text.replace("id={27}", bad)).err().unwrap_or_else(|| panic!("Accepted {bad}"));
        assert!(err.contains(':'), "{err}");
    }
    assert!(parse(&format!("alert(); {text}")).is_err());
    assert!(parse(&"(".repeat(100_000)).is_err());
}

#[test]
fn large_history_keeps_short_vectors_and_order_after_suppression() {
    let features: Vec<_> = (1..=1200).map(|id| json!({"id":id,"type":"box","name":format!("Box {id}"),"corner":[id,0,0]})).collect();
    let mut doc = json!({"format":"solidcraft/96","units":"mm","params":[],"features":features});
    let text = emit(&doc).unwrap();
    assert!(text.contains("corner={[1199, 0, 0]}"));
    doc["features"][1180]["suppressed"] = json!(true);
    doc["features"][1198].as_object_mut().unwrap().remove("corner");
    let updated = rewrite(&text, &doc).unwrap();
    let history = parse(&updated).unwrap();
    assert_eq!(history.document, doc);
    assert!(updated[history.features[&1181].clone()].contains("suppressed={true}"));
    assert!(!updated[history.features[&1199].clone()].contains("corner"));
}
