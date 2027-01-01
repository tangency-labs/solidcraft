//! Welders' certificates out of a weld library that an earlier build wrote. This SolidCraft keeps none, yet
//! such a file may still be given to a command as its text (`weld.library.import`). Every place that writes a
//! command's parameters down asks here first, and leaves them out.

use serde_json::Value;

/// The fields of a certificate that no other record has.
const FIELDS: [&str; 2] = ["welder_id", "certificate_no"];

/// Whether `text`, parameters as JSON, holds a certificate, also in a text within them.
#[must_use]
pub fn quoted_in(text: &str) -> bool {
    FIELDS.iter().any(|field| text.contains(field))
}

/// Whether `params` hold a certificate, in a field or in a text.
#[must_use]
pub fn held_by(params: &Value) -> bool {
    match params {
        Value::String(text) => quoted_in(text),
        Value::Array(all) => all.iter().any(held_by),
        Value::Object(fields) => fields.iter().any(|(name, one)| quoted_in(name) || held_by(one)),
        _ => false,
    }
}

/// Command `id` as a report keeps it.
pub(crate) fn command(id: &str, params: &Value) -> Value {
    if held_by(params) {
        serde_json::json!({ "command": id, "params_omitted": true })
    } else {
        serde_json::json!({ "command": id, "params": params })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_certificate_is_found_in_a_field_and_in_a_text() {
        let file = json!({"certificates": [{"welder_id": "W-07", "name": "Example Welder"}]});
        for params in
            [json!({"text": file.to_string()}), json!({"commands": [{"command": "weld.library.import", "params": {"text": file.to_string()}}]}), file]
        {
            assert!(held_by(&params) && quoted_in(&params.to_string()), "{params}");
            assert_eq!(command("weld.library.import", &params), json!({"command": "weld.library.import", "params_omitted": true}));
        }
        let cart = json!({"length": 1, "name": "Welder cart", "certificate": "3.1"});
        assert!(!held_by(&cart) && !quoted_in(&cart.to_string()));
        assert_eq!(command("solid.box", &cart)["params"], cart);
    }
}
