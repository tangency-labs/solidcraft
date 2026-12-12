//! A sheet metal feature that names the built-in steel rule ("Steel (mm)") is built of steel in a
//! design that has rules of its own too. It was built from the design's first rule instead, because
//! the rule lookup only searched the design's rules. Nothing new is saved. So that an older design
//! rebuilds as it was, this step rewrites, as one opens, each sheet metal feature that names the
//! steel rule in a design whose rules do not include it to name the design's first rule, and drops
//! an active rule of that name, which the design's first rule stood in for. The last release warns
//! about the newer format number, opens what it can read and keeps the rest: it builds such a
//! feature from the design's first rule.

use serde_json::Value;

use crate::sheet::STEEL_RULE_NAME;

/// The sheet metal features that keep a rule name.
const RULED: [&str; 5] = ["sheet_base", "sheet_contour", "sheet_convert", "sheet_surface_convert", "sheet_recognize"];

pub fn step(v: &mut Value) -> crate::Result<()> {
    let names: Vec<&str> = v
        .pointer("/sheet/rules")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|r| r.get("name").and_then(Value::as_str))
        .collect();
    // With no rules of its own, or with one named as the steel rule, the steel name always found
    // what it names.
    let Some(first) = names.first().map(|n| n.to_string()) else { return Ok(()) };
    if names.contains(&STEEL_RULE_NAME) {
        return Ok(());
    }
    for feature in v.get_mut("features").and_then(Value::as_array_mut).into_iter().flatten() {
        let ruled = feature.get("type").and_then(Value::as_str).is_some_and(|t| RULED.contains(&t));
        if ruled && feature.get("rule").and_then(Value::as_str) == Some(STEEL_RULE_NAME) {
            feature["rule"] = Value::String(first.clone());
        }
    }
    if let Some(sheet) = v.get_mut("sheet").and_then(Value::as_object_mut)
        && sheet.get("active").and_then(Value::as_str) == Some(STEEL_RULE_NAME)
    {
        sheet.remove("active");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use serde_json::json;

    #[test]
    fn a_feature_naming_steel_beside_the_designs_own_rules_names_its_first_rule() {
        let mut v = json!({
            "features": [
                {"type": "sheet_base", "sketch": 1, "rule": "Steel (mm)"},
                {"type": "sheet_recognize", "body": "B", "rule": "Steel (mm)"},
                {"type": "sheet_base", "sketch": 2, "rule": "Mid"},
                {"type": "sheet_contour", "sketch": 3},
                {"type": "extrude", "rule": "Steel (mm)"},
            ],
            "sheet": {"rules": [{"name": "Thin"}, {"name": "Mid"}], "active": "Steel (mm)"},
        });
        super::step(&mut v).unwrap();
        assert_eq!(v["features"][0]["rule"], json!("Thin"));
        assert_eq!(v["features"][1]["rule"], json!("Thin"));
        assert_eq!(v["features"][2]["rule"], json!("Mid"), "a rule the design has is kept");
        assert!(v["features"][3].get("rule").is_none(), "a feature with no rule follows the active one");
        assert_eq!(v["features"][4]["rule"], json!("Steel (mm)"), "only sheet metal features");
        assert!(v["sheet"].get("active").is_none(), "the first rule stood in for a missing active steel rule");
    }

    #[test]
    fn steel_already_meant_steel_with_no_rules_or_a_rule_of_its_name() {
        for sheet in [json!({}), json!({"rules": []}), json!({"rules": [{"name": "Thin"}, {"name": "Steel (mm)"}]})] {
            let mut v = json!({"features": [{"type": "sheet_base", "sketch": 1, "rule": "Steel (mm)"}], "sheet": sheet});
            let before = v.clone();
            super::step(&mut v).unwrap();
            assert_eq!(v, before);
        }
    }
}
