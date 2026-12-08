//! Contract for changing whether a CAM operation is included in the program.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::IdOrName;

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct OpSetEnabledParams {
    pub op: IdOrName,
    pub setup: Option<IdOrName>,
    pub enabled: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct OpSetEnabledResult {
    pub operation: u64,
    pub name: String,
    pub enabled: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn cam_enable_contract_matches_handler_forms_and_reply() {
        let cmd = "cam.op.set_enabled";
        for params in [json!({"op": 1, "setup": "Top", "enabled": true}), json!({"op": "Pocket", "enabled": false})] {
            assert!(crate::schema::issues(cmd, &params).is_empty(), "{params}");
        }
        let schema = crate::schema::output_schema_for::<OpSetEnabledResult>();
        let schema = schema.as_value();
        let reply = json!(OpSetEnabledResult { operation: 1, name: "Pocket".into(), enabled: false });
        assert!(crate::schema::tests::conforms(schema, schema, &reply), "{reply}");
    }
}
