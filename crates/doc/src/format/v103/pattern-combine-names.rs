//! A Pattern of features that copies a Combine and skips a copy stores its copies' names by their
//! places in the pattern, a skipped copy's place left empty, as a pattern without a Combine does
//! (#31067). Older builds stored such a pattern's names one after another but read them by place,
//! so each rebuild gave the copies other names. This step marks those patterns
//! `pattern_names_in_order`: their names are read one after another, so the copies keep the names
//! they were saved with, and the session then stores them by place and clears the mark. Where the
//! Combine's target is not copied, older builds stored the names by place already, with an empty
//! one for a skipped copy: a pattern with an empty name is left as it is. The last
//! release warns about the newer format number, opens the design and reads the names by place: a
//! rebuild there can rename the copies, as it does with its own designs.
//!
//! Which patterns these are depends on the features they copy, so the step takes the design's text. It
//! reads of every feature only what it needs to know, and holds none but a pattern it marks as JSON
//! values, one at a time.
use serde_json::Value;
use serde_json::value::RawValue;
use std::collections::{BTreeMap, BTreeSet};

/// What the step needs to know of a feature, read without the rest of it.
#[derive(Default)]
struct Facts {
    id: Option<u64>,
    /// A Combine that changes its target.
    combines: bool,
    pattern: bool,
    /// A pattern with a copy, or a member of one, left out.
    skips: bool,
    /// The features a pattern copies.
    copied: Vec<u64>,
    /// Its copies have stored names, none of them empty, and it doesn't join them.
    named: bool,
}

/// A field of a feature as a `T`: `None` where it isn't there or is something else.
fn field<'a, T: serde::Deserialize<'a>>(value: Option<&'a RawValue>) -> Option<T> {
    serde_json::from_str(value?.get()).ok()
}

fn filled(value: Option<&RawValue>) -> bool {
    field::<Vec<serde::de::IgnoredAny>>(value).is_some_and(|list| !list.is_empty())
}

impl Facts {
    fn of(feature: &str) -> Facts {
        #[derive(serde::Deserialize)]
        struct Fields<'a> {
            #[serde(borrow)]
            id: Option<&'a RawValue>,
            #[serde(borrow, rename = "type")]
            kind: Option<&'a RawValue>,
            #[serde(borrow)]
            operation: Option<&'a RawValue>,
            #[serde(borrow)]
            features: Option<&'a RawValue>,
            #[serde(borrow)]
            pattern: Option<&'a RawValue>,
            #[serde(borrow)]
            bodies: Option<&'a RawValue>,
            #[serde(borrow)]
            body_names: Option<&'a RawValue>,
            #[serde(borrow)]
            join: Option<&'a RawValue>,
        }
        #[derive(serde::Deserialize)]
        struct Skips<'a> {
            #[serde(borrow)]
            skip: Option<&'a RawValue>,
            #[serde(borrow)]
            skip_members: Option<&'a RawValue>,
        }
        let Ok(f) = serde_json::from_str::<Fields>(feature) else { return Facts::default() };
        let kind = field::<String>(f.kind);
        let pattern = kind.as_deref() == Some("pattern");
        let names: Vec<String> = if pattern { field(f.body_names).unwrap_or_default() } else { Vec::new() };
        Facts {
            id: field(f.id),
            combines: kind.as_deref() == Some("combine") && field::<String>(f.operation).as_deref() != Some("new_body"),
            pattern,
            skips: pattern && field::<Skips>(f.pattern).is_some_and(|p| filled(p.skip) || filled(p.skip_members)),
            copied: if pattern { field(f.features).unwrap_or_default() } else { Vec::new() },
            named: !names.is_empty() && names.iter().all(|name| !name.trim().is_empty()) && !filled(f.bodies) && field::<bool>(f.join) != Some(true),
        }
    }
}

/// Whether the pattern `id` or a pattern it copies has a skip, and whether one copies a Combine
/// that changes its target.
fn skips_and_combines(facts: &BTreeMap<u64, &Facts>, id: u64) -> (bool, bool) {
    let (mut skips, mut combines) = (false, false);
    let (mut stack, mut seen) = (vec![id], BTreeSet::new());
    while let Some(id) = stack.pop() {
        let Some(f) = facts.get(&id).filter(|_| seen.insert(id)) else { continue };
        combines |= f.combines;
        skips |= f.skips;
        stack.extend(&f.copied);
    }
    (skips, combines)
}

/// Every design it changes has a Combine (see `README.md`).
pub const TEXT_WORDS: &[&str] = &["combine"];

pub fn text_step(text: &str, _applied: Option<&[String]>) -> crate::Result<Option<String>> {
    #[derive(serde::Deserialize)]
    struct Timeline<'a> {
        #[serde(borrow, default)]
        features: Option<&'a RawValue>,
    }
    // Anything but a list of features is refused by their reader, which says so.
    let Some(list) = serde_json::from_str::<Timeline>(text).ok().and_then(|timeline| timeline.features) else { return Ok(None) };
    let Ok(features) = serde_json::from_str::<Vec<&RawValue>>(list.get()) else { return Ok(None) };
    let facts: Vec<Facts> = features.iter().map(|f| Facts::of(f.get())).collect();
    let by_id: BTreeMap<u64, &Facts> = facts.iter().filter_map(|f| Some((f.id?, f))).collect();
    let marked = |f: &Facts| f.pattern && f.named && f.id.is_some_and(|id| skips_and_combines(&by_id, id) == (true, true));
    let mut out = String::new();
    let mut copied = 0;
    for (feature, _) in features.iter().map(|f| f.get()).zip(&facts).filter(|(_, facts)| marked(facts)) {
        let mut value = crate::format::value_to_upgrade(feature, crate::format::feature_budget(feature.len()))?;
        value["pattern_names_in_order"] = Value::Bool(true);
        // A feature is a slice of the design's text: where it starts is how far into it it is.
        let start = feature.as_ptr() as usize - text.as_ptr() as usize;
        out.push_str(&text[copied..start]);
        out.push_str(&value.to_string());
        copied = start + feature.len();
    }
    if copied == 0 {
        return Ok(None);
    }
    out.push_str(&text[copied..]);
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn saved_patterns_of_a_combine_with_a_skip_keep_reading_their_names_in_order() {
        let skip = json!({"type": "rectangular", "skip": [[[0, 1, 0]]]});
        let pattern = |id: u64, features: &[u64], kind: &serde_json::Value| json!({"type": "pattern", "id": id, "features": features, "pattern": kind, "body_names": ["Plate (2)"]});
        let mut joined = pattern(7, &[1, 2], &skip);
        joined["join"] = json!(true);
        let mut unnamed = pattern(8, &[1, 2], &skip);
        unnamed["body_names"] = json!([]);
        let mut by_place = pattern(12, &[1, 2], &skip);
        by_place["body_names"] = json!(["", "Peg (2)", "Peg (3)"]);
        let v = json!({"features": [
            {"type": "box", "id": 1, "body_names": ["Plate"]},
            {"type": "combine", "id": 2, "operation": "cut"},
            {"type": "combine", "id": 3, "operation": "new_body"},
            pattern(4, &[1, 2], &skip),
            pattern(5, &[1, 2], &json!({"type": "rectangular"})),
            pattern(6, &[1, 3], &skip),
            joined,
            unnamed,
            pattern(9, &[1], &skip),
            pattern(10, &[5], &skip),
            pattern(11, &[11, 1, 2], &json!({"type": "rectangular", "skip_members": [[[[0, 1, 0]], 1, {"type": "single"}]]})),
            by_place,
        ]});
        let saved = v.to_string();
        let text = super::text_step(&saved, None).unwrap().unwrap();
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        let marked: Vec<u64> = v["features"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["pattern_names_in_order"] == json!(true))
            .map(|f| f["id"].as_u64().unwrap())
            .collect();
        assert_eq!(marked, [4, 10, 11]);
        // Every other byte is as it was.
        assert_eq!(text.replace(r#""pattern_names_in_order":true,"#, ""), saved);
        for unchanged in [r#"{"name":"combine"}"#, r#"{"features":null}"#, r#"{"features":[{"id":1,"type":"combine"},null,7]}"#] {
            assert_eq!(super::text_step(unchanged, None).unwrap(), None, "{unchanged}");
        }
    }
}
