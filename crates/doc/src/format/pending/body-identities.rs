//! Stores body output numbers for links, editable labels keyed by body identity, and IDs for
//! selected bodies in blends, Combine, and Split Body. Each split result gets its own ID.
//! Older designs derive IDs on rebuild and retain their original feature inputs. A native save
//! records the current body definition IDs even when the file previously had none. Before format
//! 76 there was no distinction between requested and pinned names. Preserve those existing split
//! labels without writing new name requests. Earlier releases warn about the new format and
//! preserve document fields they cannot read.

use serde_json::Value;

use crate::Result;

pub fn step(v: &mut Value) -> Result<()> {
    const REQUESTED_BODY_NAMES: u32 = 76;
    let version = match v.get("format").and_then(Value::as_str) {
        Some(format) => crate::format::version_of(format),
        None => Some(1),
    };
    if version.is_none_or(|n| n >= REQUESTED_BODY_NAMES) {
        return Ok(());
    }
    let ids: Vec<_> = v
        .get("features")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|f| f.get("body_names").and_then(Value::as_array).is_some_and(|names| !names.is_empty()))
        // A constructor set to New Body cannot split an existing body.
        .filter(|f| f.get("operation").and_then(Value::as_str) != Some("new_body"))
        .filter_map(|f| f.get("id").and_then(Value::as_u64))
        .map(Value::from)
        .collect();
    if !ids.is_empty()
        && let Some(doc) = v.as_object_mut()
    {
        doc.insert("legacy_split_name_pins".into(), Value::Array(ids));
    }
    Ok(())
}
