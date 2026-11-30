//! The features a batch leaves failing (#24349). Every step of a batch can go through and still
//! make a feature fail: a parameter change that makes a shell's wall too thick only lists the shell
//! in its own `errors`. A batch reads every feature's error before its first step ([`errors`]) and,
//! after its last, names the features that fail now and did not fail before ([`newly_failing`]).

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::Session;

/// Every feature's error in the timeline, by feature id (`None`: it builds).
pub fn errors(s: &Session) -> BTreeMap<u64, Option<String>> {
    s.doc.features.iter().map(|f| (f.id, s.model.result(f.id).and_then(|r| r.error.clone()))).collect()
}

/// The features that fail in `s` and did not fail in `before`, or were not in it (`new_feature`),
/// in timeline order: `[{id, name, type, error, new_feature}]`, as `batch`'s `report` lists them.
pub fn newly_failing(before: &BTreeMap<u64, Option<String>>, s: &Session) -> Vec<Value> {
    s.doc
        .features
        .iter()
        .filter_map(|f| {
            let error = s.model.result(f.id)?.error.clone()?;
            let was = before.get(&f.id);
            if was.is_some_and(Option::is_some) {
                return None;
            }
            Some(json!({"id": f.id, "name": f.name, "type": f.kind.type_name(), "error": error, "new_feature": was.is_none()}))
        })
        .collect()
}
