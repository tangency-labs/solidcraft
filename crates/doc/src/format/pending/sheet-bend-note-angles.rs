//! A design says how its bend notes read their angles (`bend_note_angles`, saved only when it is
//! `included`): in its flat patterns' DXFs, its drawings and beside its bends. Each sheet metal rule
//! said it for its own parts before (`angle_display`). As an older design opens, it takes what the
//! rules of its sheet metal say, and its rules lose the field. Where they disagree, the notes read
//! as the rule new parts get says, and opening the design names the rules whose parts read
//! otherwise. The last release warns about the newer format number, opens what it can read and
//! keeps the rest: its bend notes read bend angles.
//!
//! What the features are made of decides, so the step sees them all. It takes the design's text: it
//! reads three fields of each feature, and holds only the rules as a `Value`.

use std::borrow::Cow;
use std::collections::BTreeMap;

use serde_json::{Value, value::RawValue};

use crate::DocError;
use crate::sheet::{AngleDisplay, STEEL_RULE_NAME};

/// The features that make a sheet of a rule.
const MAKE: [&str; 5] = ["sheet_base", "sheet_contour", "sheet_convert", "sheet_surface_convert", "sheet_recognize"];

pub const TEXT_WORDS: &[&str] = &["angle_display"];

/// The parts of a design the step reads or writes.
#[derive(serde::Deserialize)]
struct Saved<'a> {
    #[serde(borrow, default)]
    features: Option<&'a RawValue>,
    #[serde(borrow, default)]
    sheet: Option<&'a RawValue>,
    /// A field of this name in the file already: rewritten, not added a second time.
    #[serde(borrow, default)]
    bend_note_angles: Option<&'a RawValue>,
}

/// What a feature says of the sheet it makes.
#[derive(serde::Deserialize)]
struct Made<'a> {
    #[serde(borrow, rename = "type")]
    kind: Cow<'a, str>,
    #[serde(borrow, default)]
    rule: Option<Cow<'a, str>>,
    #[serde(default)]
    suppressed: bool,
}

pub fn text_step(text: &str, _applied: Option<&[String]>) -> crate::Result<Option<String>> {
    // Text that is no design is left to its reader, which says so.
    let Ok(saved) = serde_json::from_str::<Saved>(text) else { return Ok(None) };
    let Some(sheet_text) = saved.sheet.map(RawValue::get) else { return Ok(None) };
    let mut sheet = super::value_to_upgrade(sheet_text, super::feature_budget(sheet_text.len()))?;
    let features: Vec<&RawValue> = saved.features.and_then(|f| serde_json::from_str(f.get()).ok()).unwrap_or_default();
    let (angles, otherwise) = readings(&sheet, &features);
    for rule in sheet.get_mut("rules").and_then(Value::as_array_mut).into_iter().flatten() {
        if let Some(rule) = rule.as_object_mut() {
            rule.remove("angle_display");
        }
    }
    let written = |v: &Value| serde_json::to_string(v).map_err(|e| DocError::Invalid(format!("design file: {e}")));
    // Each part is a slice of the design's text: where it starts is how far into it it is.
    let place = |part: &str| (part.as_ptr() as usize - text.as_ptr() as usize, part.len());
    let mut edits = vec![(place(sheet_text), written(&sheet)?)];
    // New fields go last: what an earlier step told stands first ([`super::Told`]).
    let mut added = String::new();
    if !angles.is_bend() {
        let angles = written(&angles.name().into())?;
        match saved.bend_note_angles {
            Some(own) => edits.push((place(own.get()), angles)),
            None => added.extend([",\"bend_note_angles\":", &angles]),
        }
    }
    if !otherwise.is_empty() {
        added.extend([",\"", super::BEND_NOTES_READ_OTHERWISE, "\":", &written(&otherwise.into())?]);
    }
    let Some(end) = text.rfind('}') else { return Ok(None) };
    edits.push(((end, 0), added));
    edits.sort_by_key(|((start, _), _)| *start);
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    for ((start, len), new) in edits {
        out.push_str(text.get(copied..start).unwrap_or_default());
        out.push_str(&new);
        copied = start + len;
    }
    out.push_str(text.get(copied..).unwrap_or_default());
    Ok(Some(out))
}

/// How the notes of a design with the rules of `sheet` and these `features` read, and the rules
/// whose parts read the other way.
fn readings(sheet: &Value, features: &[&RawValue]) -> (AngleDisplay, Vec<String>) {
    let text = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).map(str::to_owned);
    let rules = sheet.get("rules").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
    let active = sheet.get("active").and_then(Value::as_str);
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
    let made: BTreeMap<String, AngleDisplay> = features
        .iter()
        .filter_map(|f| serde_json::from_str::<Made>(f.get()).ok())
        // A suppressed one makes no sheet, so no notes read its rule.
        .filter(|f| !f.suppressed && MAKE.contains(&&*f.kind))
        .map(|f| says(f.rule.as_deref()))
        .collect();
    let mut all = made.values();
    let angles = all.next().copied().filter(|first| all.all(|other| other == first)).unwrap_or_else(|| says(None).1);
    let otherwise = made.into_iter().filter(|(_, display)| *display != angles).map(|(rule, _)| rule).collect();
    (angles, otherwise)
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

    fn upgraded(v: &Value) -> Value {
        let text = v.to_string();
        super::text_step(&text, None).unwrap().map_or_else(|| v.clone(), |new| serde_json::from_str(&new).unwrap())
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
            let v = upgraded(&design(active, used));
            assert_eq!(v.get("bend_note_angles").and_then(Value::as_str), want, "{active}, {used:?}");
            assert_eq!(v.get("bend_notes_read_otherwise"), (!otherwise.is_empty()).then(|| json!(otherwise)).as_ref(), "{active}, {used:?}");
            assert!(!v.to_string().contains("angle_display"), "{v}");
        }
    }

    #[test]
    fn a_suppressed_feature_has_no_say_in_how_the_notes_read() {
        let mut v = design("Plain", &[Some("Shop"), Some("Plain")]);
        v["features"][1]["suppressed"] = true.into();
        let v = upgraded(&v);
        assert_eq!((v["bend_note_angles"].as_str(), v.get("bend_notes_read_otherwise")), (Some("included"), None));
    }

    #[test]
    fn a_design_with_no_sheet_metal_rules_is_left_as_it_is() {
        for v in [json!({"features": []}), json!({"features": [{"type": "sheet_base"}], "sheet": {}})] {
            assert_eq!(upgraded(&v), v);
        }
    }

    /// Only the rules and the new fields change in the text, what an earlier step told stays first,
    /// and a field of the new name already there is written over, not twice.
    #[test]
    fn the_rest_of_the_text_stays_as_it_was() {
        let rules = r#"{"active":"Shop","rules":[{"name":"Shop","angle_display":"included"}]}"#;
        let left = r#"{"active":"Shop","rules":[{"name":"Shop"}]}"#;
        let rest = r#"{"faces_renumbered":true,"kept":0.1000000000000000055, "features": [] ,"#;
        let step = |text: String| super::text_step(&text, None).unwrap().unwrap();
        assert_eq!(step(format!(r#"{rest}"sheet":{rules}}}"#)), format!(r#"{rest}"sheet":{left},"bend_note_angles":"included"}}"#));
        assert_eq!(
            step(format!(r#"{rest}"bend_note_angles":"bend","sheet":{rules}}}"#)),
            format!(r#"{rest}"bend_note_angles":"included","sheet":{left}}}"#)
        );
    }

    /// A design held whole, as one from before 0.69 is, is told of the same rules.
    #[test]
    fn a_design_upgraded_whole_names_the_same_rules() {
        let mut v = design("Shop", &[Some("Plain"), Some("Shop")]);
        let told = crate::format::upgrade(&mut v, 101, None).unwrap();
        assert_eq!((told.read_otherwise, v["bend_note_angles"].as_str()), (vec!["Plain".to_string()], Some("included")));
        assert!(v.get("bend_notes_read_otherwise").is_none(), "{v}");
    }
}
