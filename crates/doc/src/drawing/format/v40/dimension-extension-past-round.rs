//! At a rounded corner, the extension line of a linear, length, flat length, chain, baseline, face,
//! silhouette or cylinder dimension now starts past the round (#44296). An older drawing's such
//! dimensions are marked `extension_beside_round` as it opens, so the drawing draws as it did. A
//! dimension placed from now on saves no mark. The last release doesn't know the key: it warns about
//! the newer format, sets aside only the marked dimensions, keeps them through a save, and opens the
//! rest.
use serde_json::Value;

const KINDS: [&str; 8] = ["linear", "length", "flat_length", "chain", "baseline", "faces", "silhouettes", "cylinder"];

pub fn step(v: &mut Value) -> crate::Result<()> {
    let Some(dimensions) = v.get_mut("dimensions").and_then(Value::as_array_mut) else { return Ok(()) };
    for dimension in dimensions {
        let kind = dimension.get("kind").and_then(Value::as_object);
        if kind.is_some_and(|kind| KINDS.iter().any(|k| kind.contains_key(*k))) {
            dimension["extension_beside_round"] = Value::Bool(true);
        }
    }
    Ok(())
}
