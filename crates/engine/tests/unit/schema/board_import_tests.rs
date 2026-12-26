use serde_json::Value;
use solidcraft_derive::json;

use super::{BoardImportResult, InsertGerberParams, KicadInserted, PcbInserted};
use crate::schema::tests::{assert_keys, assert_strict_keeps_todays_errors, conforms};
use crate::schema::{input_schema_for, output_schema_for};

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(
        input_schema_for::<InsertGerberParams>(),
        &[
            "color",
            "component_bodies",
            "components",
            "copper",
            "drills",
            "drills_text",
            "finish",
            "holes",
            "layers",
            "layers_text",
            "name",
            "origin",
            "outline",
            "outline_text",
            "representation",
            "set",
            "silkscreen",
            "solder_mask",
            "thickness",
        ],
    );
}

#[test]
fn strict_keeps_todays_errors() {
    let text = "%MOMM*%\nM02*\n";
    assert_strict_keeps_todays_errors(&[
        ("file.insert_gerber", json!({"outline_text": text, "thickness": 0})),
        ("file.insert_gerber", json!({"outline_text": text, "thickness": 21})),
        ("file.insert_gerber", json!({"outline_text": text, "thickness": "1.6"})),
        ("file.insert_gerber", json!({"outline_text": text, "origin": "centre"})),
        ("file.insert_gerber", json!({"outline_text": text, "origin": 1})),
        ("file.insert_gerber", json!({"outline_text": text, "drills_text": vec![text; 17]})),
        ("file.insert_gerber", json!({"outline": "a.gbr", "outline_text": text})),
    ]);
}

/// Insert PCB's reply is one of two shapes, and the schema takes each: a board built from its
/// fabrication files, or a KiCad board read and linked to its file (#26309).
#[test]
fn a_kicad_board_reply_matches_the_same_schema() {
    let reply = KicadInserted {
        path: "amp.kicad_pcb".into(),
        board_path: "amp.kicad_pcb".into(),
        component: 1,
        component_name: "amp".into(),
        feature: 2,
        name: "amp".into(),
        bodies: vec!["board".into()],
        created_bodies: vec!["board".into()],
        warnings: Vec::new(),
        occurrence: Some(3),
        subcomponents: None,
        rigid_members: None,
        board_solid: Some(true),
    };
    let r = serde_json::to_value(reply).unwrap_or(Value::Null);
    let schema = output_schema_for::<PcbInserted>();
    let schema = schema.as_value();
    assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
}

/// The reply type's schema takes what the command returns.
#[test]
fn a_board_reply_matches_its_schema() {
    let schema = output_schema_for::<BoardImportResult>();
    let schema = schema.as_value();
    let reply = BoardImportResult {
        component: 1,
        component_name: "board-Edge_Cuts".into(),
        sketch: 1,
        feature: 2,
        body: "Board".into(),
        bodies: vec!["Board".into()],
        holes: 4,
        vias: 0,
        slots: 1,
        skipped: 1,
        thickness: 1.6,
        offset: [-10.0, 0.0],
        layer_sketches: vec![3, 4],
        prints: vec!["Top print".into()],
        warnings: vec!["skipped the 3.2 mm hole at (40, 10): it is not wholly inside the board".into()],
        param_warnings: Vec::new(),
    };
    let r = serde_json::to_value(reply).unwrap_or(Value::Null);
    assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
    assert!(r.get("param_warnings").is_none(), "{r}");
}
