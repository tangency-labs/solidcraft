use serde_json::json;

use super::{AddParams, AutoAdded, AutoParams, AutoResult, BalloonSet, EditParams, InspectParams, RepairParams};
use crate::schema::tests::{assert_keys, conforms};
use crate::schema::{input_schema_for, output_schema_for};

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(input_schema_for::<AddParams>(), &["at", "at_edge", "edge", "parts_list", "view"]);
    assert_keys(input_schema_for::<AutoParams>(), &["parts_list", "view"]);
    assert_keys(input_schema_for::<InspectParams>(), &["balloon"]);
    assert_keys(input_schema_for::<EditParams>(), &["balloon", "set"]);
    assert_keys(input_schema_for::<RepairParams>(), &["balloon", "pick"]);
    assert_keys(input_schema_for::<BalloonSet>(), &["at", "parts_list"]);
}

/// An automatic run whose leaders still cross when its swaps ran out says so in `warnings`, and
/// its reply matches the output schema.
#[test]
fn an_auto_reply_with_a_warning_matches_its_schema() {
    let warning = "2 leaders still cross; move them by hand";
    let reply = AutoResult {
        parts_list: "T".into(),
        added: vec![AutoAdded { balloon: "B".into(), item: "1".into() }],
        skipped: Vec::new(),
        warnings: vec![warning.into()],
        param_warnings: Vec::new(),
    };
    let reply = serde_json::to_value(reply).unwrap();
    let schema = output_schema_for::<AutoResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    assert_eq!(reply["warnings"], json!([warning]));
}
