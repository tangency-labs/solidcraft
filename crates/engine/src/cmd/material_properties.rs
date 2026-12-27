//! Read-only validation of candidate engineering data; no assignment or simulation.
use super::CommandSpec;
use crate::params::bad;
use crate::schema::material_properties::{CardModulus, CardValidated, DirectionalModulusParams, ValidateCardParams};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};
use serde_json::Value;

const VALIDATE_CONTRACT: TypedContract<ValidateCardParams> = TypedContract::new();
const DIRECTIONAL_CONTRACT: TypedContract<DirectionalModulusParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new("material.properties.validate", "Validate Physical Material Data", crate::checked!("material.properties.validate", validate))
    .icon("material")
    .noundo()
    .doc_only()
    .contract(&VALIDATE_CONTRACT)
    .output(output_schema_for::<CardValidated>)
    .params("card: schema_version 1, 2, 3 or 4 engineering material card in SI units. Returns numerical consistency, derived isotropic moduli, missing conditions, properties without a basis and sources needing review. Read-only; does not assign/save properties or provide an analysis solver. See docs/physical-material-cards.md"),
    CommandSpec::new("material.properties.directional", "Directional Elastic Modulus", crate::checked!("material.properties.directional", directional)).icon("material").noundo().doc_only()
        .contract(&DIRECTIONAL_CONTRACT)
        .output(output_schema_for::<CardModulus>)
        .params("card: schema_version 1, 2, 3 or 4 engineering material card; direction: three finite nonzero-vector components in the card's material-local axes. Returns normalized direction, Young modulus in Pa and source/condition review. Read-only constitutive query; no structural solver, persistence or body-axis assignment. See docs/physical-material-cards.md")];

fn directional(_: &mut Session, params: &Value) -> Result<Value> {
    let cmd = "material.properties.directional";
    let object = params
        .as_object()
        .filter(|o| o.len() == 2 && o.contains_key("card") && o.contains_key("direction"))
        .ok_or_else(|| bad(cmd, "expected {card: ..., direction: [x,y,z]}"))?;
    let value = object.get("card").ok_or_else(|| bad(cmd, "missing card"))?;
    let direction = object
        .get("direction")
        .and_then(Value::as_array)
        .filter(|v| v.len() == 3)
        .ok_or_else(|| bad(cmd, "direction: expected exactly three numeric components"))?;
    let component = |i| direction.get(i).and_then(Value::as_f64).ok_or_else(|| bad(cmd, "direction: expected numeric components"));
    let direction = [component(0)?, component(1)?, component(2)?];
    let card = solidcraft_doc::physical_material::admit_card(value).map_err(|e| bad(cmd, e.to_string()))?;
    let response = card.directional_modulus(direction).map_err(|e| bad(cmd, e.to_string()))?;
    solidcraft_doc::json_layout::to_value(CardModulus::from(response)).map_err(|e| bad(cmd, e.to_string()))
}

fn validate(_: &mut Session, params: &Value) -> Result<Value> {
    let object = params
        .as_object()
        .filter(|o| o.len() == 1 && o.contains_key("card"))
        .ok_or_else(|| bad("material.properties.validate", "expected {card: ...}"))?;
    let card = object.get("card").ok_or_else(|| bad("material.properties.validate", "missing card"))?;
    let result = solidcraft_doc::physical_material::validate_card(card).map_err(|e| bad("material.properties.validate", e.to_string()))?;
    let reply = CardValidated { valid: true, validation: result.into(), param_warnings: Vec::new() };
    solidcraft_doc::json_layout::to_value(reply).map_err(|e| bad("material.properties.validate", e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::Document;
    use serde_json::json;
    use std::sync::Arc;

    fn card() -> Value {
        json!({"schema_version":1,"designation":"Original synthetic card, not design data","family":"other",
            "sources":[{"id":"fixture","title":"Original analytic constants","kind":"illustrative","license":"MIT OR Apache-2.0"}],
            "properties":[{"source_id":"fixture","conditions":{"temperature_k":293.15,"state":"synthetic"},
                "data":{"kind":"density","kg_m3":700.0}},
                {"source_id":"fixture","data":{"kind":"elasticity","model":{
                    "symmetry":"isotropic","young_modulus_pa":12.25e9,"poisson_ratio":0.25}}}]})
    }

    fn fixture() -> Session {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"body_name":"Specimen","length":10,"width":20,"height":5})).unwrap();
        s.execute(
            "material.create",
            &json!({"name":"Synthetic","density_g_cm3":0.8,"color":"#b47846",
            "pbr":{"metallic":0,"roughness":0.4,"dielectric_ior":1.5}}),
        )
        .unwrap();
        s.execute("material.assign", &json!({"bodies":["Specimen"],"material":"Synthetic"})).unwrap();
        s
    }

    #[test]
    fn personal_format29_cards_upgrade_to_current_pending_format_without_changing_values() {
        let mut s = fixture();
        s.execute("material.edit", &json!({"material":"Synthetic","physical_card":card()})).unwrap();
        let mass = s.execute("component.properties", &json!({})).unwrap();
        let mut legacy = serde_json::to_value(&*s.doc).unwrap();
        legacy["format"] = json!("solidcraft/29");
        legacy["format_pending"] = json!(["physical-material-cards", "sheet-perforation-from-right"]);
        let loaded = Document::from_json(&legacy.to_string()).unwrap();
        assert_eq!(loaded.user_materials, s.doc.user_materials);
        assert_eq!(loaded.materials, s.doc.materials);
        assert_eq!(loaded.format, crate::doc::format::format_string(crate::doc::format::FORMAT));
        assert!(!loaded.format_pending.iter().any(|name| name == "physical-material-cards"));
        let bytes = solidcraft_io::write_design_container(&loaded).unwrap();
        let reopened = solidcraft_io::read_design(&bytes).unwrap();
        assert_eq!(reopened, loaded);
        let mut session = Session::new(reopened);
        assert_eq!(session.execute("component.properties", &json!({})).unwrap(), mass);
    }

    #[test]
    fn material_inspection_preserves_legacy_entries_and_reports_unknowns_and_density_separately() {
        let mut s = fixture();
        let built_in = s.execute("material.list", &json!({})).unwrap();
        for &(name, density, _) in solidcraft_doc::MATERIALS {
            let row = built_in["materials"].as_array().unwrap().iter().find(|m| m["name"] == name).unwrap();
            assert_eq!(*row, json!({"name":name,"density_g_cm3":density}));
            let inspected = s.execute("material.inspect", &json!({"material":name.to_lowercase()})).unwrap();
            assert_eq!(inspected["density_g_cm3"], density);
            assert!(inspected["physical_card"].is_null());
            assert_eq!(inspected["user"], false);
        }
        s.execute("material.edit", &json!({"material":"Synthetic","physical_card":card()})).unwrap();
        let mass = s.execute("component.properties", &json!({})).unwrap();
        let doc = s.doc.clone();
        let before = (s.revision, s.evaluations, s.undo.len(), s.redo.len(), s.camera, s.selection.clone());
        let inspected = s.execute("material.inspect", &json!({"material":" synthetic "})).unwrap();
        assert_eq!(inspected["physical_card"], serde_json::to_value(s.doc.user_materials[0].physical_card.as_ref().unwrap()).unwrap());
        assert_eq!(inspected["density_comparison"]["assigned_density_kg_m3"], 800.0);
        assert_eq!(inspected["density_comparison"]["card_density_kg_m3"], 700.0);
        assert_eq!(inspected["physical_validation"]["missing_condition_fields"], json!({"elasticity":["temperature_k","state"]}));
        for params in [json!({}), json!({"material":"missing"}), json!({"material":false})] {
            assert!(s.execute("material.inspect", &params).is_err());
        }
        assert!(Arc::ptr_eq(&doc, &s.doc));
        assert_eq!(before, (s.revision, s.evaluations, s.undo.len(), s.redo.len(), s.camera, s.selection.clone()));
        assert_eq!(s.execute("component.properties", &json!({})).unwrap(), mass);
    }

    #[test]
    fn directional_command_reports_modulus_and_preserves_state_on_refusal() {
        let mut s = Session::default();
        let card = json!({"schema_version":1,"designation":"Synthetic","family":"other",
            "sources":[{"id":"test","title":"Original synthetic fixture","kind":"illustrative"}],
            "properties":[{"source_id":"test","data":{"kind":"elasticity","model":{"symmetry":"isotropic","young_modulus_pa":12e9,"poisson_ratio":0.25}}}]});
        let doc = s.doc.clone();
        let before = (s.revision, s.evaluations, s.undo.len(), s.redo.len(), s.camera, s.selection.clone());
        let response = s.execute("material.properties.directional", &json!({"card":card,"direction":[1,2,3]})).unwrap();
        assert_eq!(response["young_modulus_pa"], 12e9);
        assert_eq!(response["validation"]["source_review_required"], json!(["test"]));
        assert_eq!(response["validation"]["missing_condition_fields"], json!({"elasticity":["temperature_k","state"]}));
        for direction in [json!([0, 0, 0]), json!([1, 2]), json!([1, 2, 3, 4]), json!([true, 0, 0]), json!(["1", 0, 0]), Value::Null] {
            assert!(s.execute("material.properties.directional", &json!({"card":card,"direction":direction})).is_err());
        }
        assert!(s.execute("material.properties.directional", &json!({"card":card,"direction":[1,0,0],"assign":true})).is_err());
        assert!(Arc::ptr_eq(&doc, &s.doc));
        assert_eq!(before, (s.revision, s.evaluations, s.undo.len(), s.redo.len(), s.camera, s.selection.clone()));
    }

    #[test]
    fn command_reports_analytic_moduli_and_refuses_unstable_data() {
        let mut s = Session::default();
        let mut card = json!({"schema_version":1,"designation":"Synthetic elastic fixture","family":"other",
            "sources":[{"id":"fixture","title":"Original analytic fixture","kind":"illustrative"}],
            "properties":[{"source_id":"fixture","data":{"kind":"elasticity","model":{
                "symmetry":"isotropic","young_modulus_pa":12e9,"poisson_ratio":0.25}}}]});
        let result = s.execute("material.properties.validate", &json!({"card":card})).unwrap();
        assert_eq!(result["validation"]["isotropic_moduli"], json!({"shear_pa":4.8e9,"bulk_pa":8e9}));
        assert_eq!(result["validation"]["source_review_required"], json!(["fixture"]));
        assert_eq!(result["validation"]["rendering_properties_available"], false);
        assert_eq!(result["validation"]["missing_condition_fields"], json!({"elasticity":["temperature_k","state"]}));
        card["properties"][0]["data"]["model"]["poisson_ratio"] = json!(0.6);
        assert!(s.execute("material.properties.validate", &json!({"card":card})).is_err());
    }
    /// A schema 2 card's report names the properties without a basis, and the directional
    /// query reads its one elasticity past repeated strengths.
    #[test]
    fn validation_lists_properties_without_a_basis_and_directional_reads_past_repeats() {
        let mut s = Session::default();
        let card = json!({"schema_version":2,"designation":"Synthetic printed fixture","family":"other",
            "sources":[{"id":"test","title":"Original synthetic fixture","kind":"illustrative"}],
            "properties":[
                {"source_id":"test","basis":"typical","data":{"kind":"elasticity","model":{"symmetry":"isotropic","young_modulus_pa":12e9,"poisson_ratio":0.25}}},
                {"source_id":"test","basis":"typical","conditions":{"direction":"xy"},"data":{"kind":"tensile_strength","pa":5e7}},
                {"source_id":"test","conditions":{"direction":"z"},"data":{"kind":"tensile_strength","pa":3.5e7}}]});
        let result = s.execute("material.properties.validate", &json!({"card":card})).unwrap();
        assert_eq!(result["validation"]["schema_version"], 2);
        assert_eq!(result["validation"]["unspecified_basis"], json!(["tensile_strength:z"]));
        assert_eq!(result["validation"]["property_kinds"], json!(["elasticity", "tensile_strength"]));
        let response = s.execute("material.properties.directional", &json!({"card":card,"direction":[1,2,3]})).unwrap();
        assert_eq!(response["young_modulus_pa"], 12e9);
        assert_eq!(response["validation"]["missing_condition_fields"]["tensile_strength:z"], json!(["temperature_k", "state"]));
        let mut v1 = card.clone();
        v1["schema_version"] = json!(1);
        let refused = s.execute("material.properties.validate", &json!({"card":v1})).unwrap_err().to_string();
        assert!(refused.contains("schema_version 2"), "{refused}");
    }

    #[test]
    fn validation_preserves_document_history_selection_and_evaluation() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":10,"width":20,"height":5})).unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        let doc = s.doc.clone();
        let undo = s.undo.clone();
        let redo = s.redo.clone();
        let before = (s.is_dirty(), s.revision, s.evaluations, s.model.is_stale(), s.camera, s.selection.clone());
        let card = json!({"schema_version":1,"designation":"Synthetic empty card","family":"other","sources":[],"properties":[]});
        let result = s.execute("material.properties.validate", &json!({"card":card})).unwrap();
        assert_eq!(result["validation"]["analysis_solver_available"], false);
        assert_eq!(result["validation"]["missing_condition_fields"], json!({}));
        for p in [json!({}), json!({"card":card,"assign":true}), json!({"card":{"schema_version":9}})] {
            assert!(s.execute("material.properties.validate", &p).is_err());
        }
        assert!(Arc::ptr_eq(&doc, &s.doc));
        assert_eq!(before, (s.is_dirty(), s.revision, s.evaluations, s.model.is_stale(), s.camera, s.selection.clone()));
        for (a, b) in [(&undo, &s.undo), (&redo, &s.redo)] {
            assert_eq!(a.len(), b.len());
            for (a, b) in a.iter().zip(b) {
                assert!(Arc::ptr_eq(&a.doc, &b.doc));
            }
        }
    }

    #[test]
    fn validation_does_not_settle_live_geometry() {
        let mut s = Session::default();
        for (id, p) in [
            ("sketch.create", json!({"plane":"XY"})),
            ("sketch.rectangle.two_point", json!({"p0":[5,5],"p1":[25,20]})),
            ("sketch.dimension", json!({"entities":["l1"],"value":20})),
            ("sketch.dimension", json!({"entities":["l2"],"value":15})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"distance":5})),
            ("sketch.edit", json!({"sketch":"Sketch1"})),
            ("sketch.drag", json!({"entity":"l1.start","from":[5,5],"to":[4,5],"live":true})),
        ] {
            s.execute(id, &p).unwrap();
        }
        assert!(s.model.is_stale());
        let doc = s.doc.clone();
        let before = (s.revision, s.evaluations, s.active_sketch, s.undo.len(), s.redo.len());
        let card = json!({"schema_version":1,"designation":"Synthetic","family":"other","sources":[],"properties":[]});
        s.execute("material.properties.validate", &json!({"card":card})).unwrap();
        assert!(s.execute("material.properties.validate", &json!({"card":false})).is_err());
        let elastic = json!({"schema_version":1,"designation":"Synthetic","family":"other",
            "sources":[{"id":"test","title":"Original fixture","kind":"illustrative"}],
            "properties":[{"source_id":"test","data":{"kind":"elasticity","model":{"symmetry":"isotropic","young_modulus_pa":12e9,"poisson_ratio":0.25}}}]});
        s.execute("material.properties.directional", &json!({"card":elastic,"direction":[1,2,3]})).unwrap();
        assert!(s.execute("material.properties.directional", &json!({"card":elastic,"direction":[0,0,0]})).is_err());
        s.execute("material.inspect", &json!({"material":"Steel"})).unwrap();
        assert!(s.execute("material.inspect", &json!({"material":"missing"})).is_err());
        assert!(Arc::ptr_eq(&doc, &s.doc));
        assert!(s.model.is_stale());
        assert_eq!(before, (s.revision, s.evaluations, s.active_sketch, s.undo.len(), s.redo.len()));
    }
}
