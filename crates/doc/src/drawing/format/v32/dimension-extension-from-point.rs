//! A linear, length, flat length, chain or baseline dimension's extension lines now start past a
//! visible edge in line with them (#32542). An older drawing's such dimensions are marked
//! `extension_from_point` as it opens, so they keep starting at a gap from their points and the
//! drawing draws as it did. A dimension placed from now on saves no mark. The last release (v0.69.0)
//! doesn't know the key: it warns about the newer format, sets aside only the marked dimensions,
//! keeps them through a save, and opens the rest.
use serde_json::Value;

pub fn step(v: &mut Value) -> crate::Result<()> {
    let Some(dimensions) = v.get_mut("dimensions").and_then(Value::as_array_mut) else { return Ok(()) };
    for dimension in dimensions {
        let kind = dimension.get("kind").and_then(Value::as_object);
        if kind.is_some_and(|kind| ["linear", "length", "flat_length", "chain", "baseline"].iter().any(|k| kind.contains_key(*k))) {
            dimension["extension_from_point"] = Value::Bool(true);
        }
    }
    Ok(())
}
