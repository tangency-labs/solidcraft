use serde_json::{Value, json};
use solidcraft_ifc::{Element, ElementClass, ExportElement, ExportInput, Extrusion, GlobalId, IfcModel, IfcVersion, PValue, Placement, Storey};

use super::{
    IfcClassSetParams, IfcClassSetResult, IfcElementParams, IfcElementResult, IfcModelParams, IfcModelResult, IfcPropertySetParams,
    IfcPropertySetResult,
};
use crate::Session;
use crate::schema::tests::{assert_keys, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// A session that warns about parameters, holding a wall with one property opened from an IFC
/// file.
fn house() -> Session {
    let mut model = IfcModel::default();
    model.storeys.push(Storey::new("Ground floor", 0.0));
    let mut wall = Element::new(GlobalId::from_u128(1), "Wall", ElementClass::Wall);
    wall.storey = Some("Ground floor".into());
    wall.pset_mut("Pset_WallCommon").set("IsExternal", PValue::Bool(true));
    model.elements.push(wall);
    let extrusion = Extrusion {
        profile: vec![[0.0, 0.0], [4000.0, 0.0], [4000.0, 200.0], [0.0, 200.0]],
        holes: Vec::new(),
        analytic_rings: Vec::new(),
        depth_mm: 3000.0,
        direction: [0.0, 0.0, 1.0],
        placement: Placement::default(),
    };
    let geometry = vec![ExportElement { source: "Wall".into(), meshes: Vec::new(), extrusion: Some(extrusion), ..Default::default() }];
    let text = solidcraft_ifc::export_ifc(&ExportInput { model: &model, geometry, version: IfcVersion::Ifc4, file_name: "house.ifc".into() })
        .expect("valid IFC fixture");
    // A file of its own for each call: tests run side by side.
    static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let call = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("solidcraft-ifc-schema-{}-{call}.ifc", std::process::id()));
    std::fs::write(&path, text).unwrap();
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    let _ = std::fs::remove_file(&path);
    s
}

fn matches(schema: schemars::Schema, id: &str, reply: &Value, warned: bool) {
    let schema = schema.as_value();
    assert!(conforms(schema, schema, reply), "{id}: {reply} doesn't match {schema}");
    assert_eq!(reply.get("param_warnings").is_some(), warned, "{id}: {reply}");
}

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(input_schema_for::<IfcModelParams>(), &["elements"]);
    assert_keys(input_schema_for::<IfcElementParams>(), &["body", "id"]);
    assert_keys(
        input_schema_for::<IfcClassSetParams>(),
        &["body", "entity", "id", "layer_set", "material", "object_type", "required_attributes", "schema", "subtype"],
    );
    assert_keys(input_schema_for::<IfcPropertySetParams>(), &["body", "id", "name", "set", "value"]);
}

#[test]
fn an_omitted_property_value_is_not_a_deletion_in_any_parameter_mode() {
    for mode in [ParamCheck::Off, ParamCheck::Warn, ParamCheck::Strict] {
        let mut s = Session { param_check: mode, ..Session::default() };
        let mut model = IfcModel::default();
        let mut wall = Element::new(GlobalId::from_u128(1), "Wall", ElementClass::Wall);
        wall.pset_mut("Pset_WallCommon").set("IsExternal", PValue::Bool(true));
        model.elements.push(wall);
        s.doc_mut().ifc = solidcraft_doc::ifc::IfcData::new(model);
        let params = json!({"id": GlobalId::from_u128(1).as_str(), "set": "Pset_WallCommon", "name": "IsExternal"});
        let before = s.doc.clone();
        let error = s.execute("ifc.property.set", &params).unwrap_err();
        assert!(matches!(error, crate::EngineError::BadParams { .. }), "{mode:?}: {error}");
        assert!(error.to_string().contains("`value` is required"), "{mode:?}: {error}");
        assert_eq!(s.doc, before, "{mode:?}");

        let mut deletion = params;
        deletion["value"] = Value::Null;
        assert_eq!(run(&mut s, "ifc.property.set", deletion)["changed"], true);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc, before, "{mode:?}: explicit null is an undoable deletion");
    }
}

#[test]
fn named_net_and_gross_quantities_are_reported_separately() {
    use solidcraft_ifc::quantities::{Quantity, QuantitySet, QuantityValue};
    let mut s = Session::default();
    let mut model = IfcModel::default();
    let mut wall = Element::new(GlobalId::from_u128(1), "Wall", ElementClass::Wall);
    wall.quantity_sets.push(QuantitySet {
        name: "Qto_WallBaseQuantities".into(),
        quantities: vec![
            Quantity { name: "NetVolume".into(), value: QuantityValue::VolumeMm3(7000.0) },
            Quantity { name: "GrossVolume".into(), value: QuantityValue::VolumeMm3(8000.0) },
        ],
    });
    model.elements.push(wall);
    s.doc_mut().ifc = solidcraft_doc::ifc::IfcData::new(model);
    let reply = run(&mut s, "ifc.element", json!({"id": GlobalId::from_u128(1).as_str()}));
    assert_eq!(reply["quantity_sets"], json!({"Qto_WallBaseQuantities": {"NetVolume": 7000.0, "GrossVolume": 8000.0}}));
    matches(output_schema_for::<IfcElementResult>(), "ifc.element", &reply, false);
}

/// The commands reply as their output schemas say, in Warn without warnings for good calls and
/// with them for a misspelt key.
#[test]
fn the_commands_reply_with_their_schemas() {
    let mut s = house();
    for (p, warned) in [(json!({}), false), (json!({"elements": true}), false), (json!({"element": true}), true)] {
        matches(output_schema_for::<IfcModelResult>(), "ifc.model", &run(&mut s, "ifc.model", p), warned);
    }
    let wall = run(&mut s, "ifc.element", json!({"body": "Wall"}));
    matches(output_schema_for::<IfcElementResult>(), "ifc.element", &wall, false);
    let p = json!({"body":"Wall","schema":"ifc4","entity":"IfcWindow","subtype":"SKYLIGHT"});
    matches(output_schema_for::<IfcClassSetResult>(), "ifc.class.set", &run(&mut s, "ifc.class.set", p), false);
    matches(output_schema_for::<IfcElementResult>(), "ifc.element", &run(&mut s, "ifc.element", json!({"id": wall["id"], "bodies": 1})), true);
    for (value, warned) in [(json!("REI 60"), false), (json!(0.25), false), (json!(3), false), (json!(false), false), (Value::Null, false)] {
        let p = json!({"body": "Wall", "set": "Pset_WallCommon", "name": "Extra", "value": value});
        matches(output_schema_for::<IfcPropertySetResult>(), "ifc.property.set", &run(&mut s, "ifc.property.set", p), warned);
    }
    let misspelt = json!({"body": "Wall", "set": "Pset_WallCommon", "name": "Extra", "value": 1, "unit": "mm"});
    matches(output_schema_for::<IfcPropertySetResult>(), "ifc.property.set", &run(&mut s, "ifc.property.set", misspelt), true);
}

/// What the schemas refuse, the handlers refuse too: a strict session and a lenient one answer a
/// bad call the same way, so a caller sees one message whatever the parameter check.
#[test]
fn strict_and_lenient_sessions_refuse_the_same_calls() {
    for (id, p) in [
        ("ifc.element", json!({})),
        ("ifc.element", json!({"body": "Wall", "id": "x"})),
        ("ifc.element", json!({"body": "Door"})),
        ("ifc.property.set", json!({"body": "Wall", "set": "A", "name": "b", "value": [1]})),
        ("ifc.property.set", json!({"body": "Wall", "set": "A", "name": "b", "value": {"x": 1}})),
        ("ifc.property.set", json!({"body": "Wall", "set": "Pset_WallCommon", "name": "IsExternal"})),
        ("doc.open", json!({"path": "house.ifc", "representation": "solid"})),
        ("doc.open", json!({"path": "part.stl", "representation": "brep"})),
    ] {
        let mut lenient = house();
        lenient.param_check = ParamCheck::Off;
        let mut strict = house();
        strict.param_check = ParamCheck::Strict;
        assert!(lenient.execute(id, &p).is_err(), "{id} {p}: the handler takes it");
        assert!(strict.execute(id, &p).is_err(), "{id} {p}: the strict check takes it");
    }
}
