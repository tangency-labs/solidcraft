//! A design says how its bend notes read their angles (`bend_note_angles`, saved only when it is
//! `included`): in its flat patterns' DXFs, its drawings and beside its bends. Each sheet metal rule
//! said it for its own parts before (`angle_display`). As an older design opens, it takes what the
//! rules of its sheet metal say, and its rules lose the field. Where they disagree, the notes read
//! as the rule new parts get says, and opening the design names the rules whose parts read
//! otherwise. The last release warns about the newer format number, opens what it can read and
//! keeps the rest: its bend notes read bend angles.

use serde_json::Value;

use crate::sheet::{AngleDisplay, STEEL_RULE_NAME};

/// The features that make a sheet of a rule.
const MAKE: [&str; 5] = ["sheet_base", "sheet_contour", "sheet_convert", "sheet_surface_convert", "sheet_recognize"];

pub fn step(v: &mut Value) -> crate::Result<()> {
    let text = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).map(str::to_owned);
    let rules = v.pointer("/sheet/rules").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
    let active = v.pointer("/sheet/active").and_then(Value::as_str);
    // The rule a feature naming `name` is made of, and what it says, as `Document::sheet_rule`
    // finds it: the one named or active, else the built-in steel or the first.
    let says = |name: Option<&str>| {
        let want = name.or(active);
        let named = rules.iter().find(|r| want.is_some() && r.get("name").and_then(Value::as_str) == want);
        match named.or_else(|| rules.first().filter(|_| want != Some(STEEL_RULE_NAME))) {
            Some(rule) => {
                (text(rule, "name").unwrap_or_default(), text(rule, "angle_display").and_then(|t| AngleDisplay::parse(&t)).unwrap_or_default())
            }
            None => (STEEL_RULE_NAME.to_string(), AngleDisplay::Bend),
        }
    };
    let made: std::collections::BTreeMap<String, AngleDisplay> = (v.get("features").and_then(Value::as_array).into_iter().flatten())
        // A suppressed one makes no sheet, so no notes read its rule.
        .filter(|f| f.get("suppressed").and_then(Value::as_bool) != Some(true))
        .filter(|f| f.get("type").and_then(Value::as_str).is_some_and(|t| MAKE.contains(&t)))
        .map(|f| says(f.get("rule").and_then(Value::as_str)))
        .collect();
    let mut all = made.values();
    let angles = all.next().copied().filter(|first| all.all(|other| other == first)).unwrap_or_else(|| says(None).1);
    let otherwise: Vec<String> = made.into_iter().filter(|(_, display)| *display != angles).map(|(rule, _)| rule).collect();
    for rule in v.pointer_mut("/sheet/rules").and_then(Value::as_array_mut).into_iter().flatten() {
        if let Some(rule) = rule.as_object_mut() {
            rule.remove("angle_display");
        }
    }
    let Some(design) = v.as_object_mut() else { return Ok(()) };
    if !angles.is_bend() {
        design.insert("bend_note_angles".into(), angles.name().into());
    }
    if !otherwise.is_empty() {
        design.insert(super::BEND_NOTES_READ_OTHERWISE.into(), otherwise.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use serde_json::{Value, json};

    /// The rules `Shop` (included) and `Plain` (bend angles), `active` the active one, and a base
    /// flange of each rule in `used` (none: the active rule).
    fn design(active: &str, used: &[Option<&str>]) -> Value {
        let base = |rule: &Option<&str>| match rule {
            Some(rule) => json!({"type": "sheet_base", "sketch": 1, "rule": rule}),
            None => json!({"type": "sheet_base", "sketch": 1}),
        };
        let features: Vec<Value> = used.iter().map(base).collect();
        json!({"features": features, "sheet": {"rules": [{"name": "Shop", "angle_display": "included"}, {"name": "Plain"}], "active": active}})
    }

    #[test]
    fn a_designs_notes_read_as_the_rules_of_its_sheet_metal_said() {
        let none: &[&str] = &[];
        for (active, used, want, otherwise) in [
            ("Shop", &[None][..], Some("included"), none),
            ("Plain", &[None], None, none),
            // What its parts are made of counts, not the rule new ones would get.
            ("Plain", &[Some("Shop")], Some("included"), none),
            ("Shop", &[Some("Plain"), Some("Plain")], None, none),
            // The built-in steel rule reads bend angles, and the design's rules don't hold it.
            ("Shop", &[Some("Steel (mm)")], None, none),
            // With no sheet metal yet, or with rules that disagree, the rule new parts get.
            ("Shop", &[], Some("included"), none),
            ("Shop", &[Some("Plain"), Some("Shop")], Some("included"), &["Plain"]),
            ("Plain", &[Some("Plain"), Some("Shop")], None, &["Shop"]),
        ] {
            let mut v = design(active, used);
            super::step(&mut v).unwrap();
            assert_eq!(v.get("bend_note_angles").and_then(Value::as_str), want, "{active}, {used:?}");
            assert_eq!(v.get("bend_notes_read_otherwise"), (!otherwise.is_empty()).then(|| json!(otherwise)).as_ref(), "{active}, {used:?}");
            assert!(!v.to_string().contains("angle_display"), "{v}");
        }
    }

    #[test]
    fn a_suppressed_feature_has_no_say_in_how_the_notes_read() {
        let mut v = design("Plain", &[Some("Shop"), Some("Plain")]);
        v["features"][1]["suppressed"] = true.into();
        super::step(&mut v).unwrap();
        assert_eq!((v["bend_note_angles"].as_str(), v.get("bend_notes_read_otherwise")), (Some("included"), None));
    }

    #[test]
    fn a_design_with_no_sheet_metal_rules_is_left_as_it_is() {
        for mut v in [json!({"features": []}), json!({"features": [{"type": "sheet_base"}], "sheet": {}})] {
            let before = v.clone();
            super::step(&mut v).unwrap();
            assert_eq!(v, before);
        }
    }
}
