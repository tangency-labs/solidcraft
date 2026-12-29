//! A chain member's number that is too long to stand between its extension lines now goes on a line
//! of its own, further out (#29387). An older drawing's chains are marked `numbers_on_one_line` as it
//! opens, so their numbers stay where they were. A chain placed from now on saves no mark. The last
//! release (v0.76.0) doesn't know the key: it warns about the newer format, sets aside only the
//! marked chains, keeps them through a save, and opens the rest.
use serde_json::Value;

pub fn step(v: &mut Value) -> crate::Result<()> {
    let Some(dimensions) = v.get_mut("dimensions").and_then(Value::as_array_mut) else { return Ok(()) };
    for dimension in dimensions {
        if dimension.get("kind").and_then(Value::as_object).is_some_and(|kind| kind.contains_key("chain")) {
            dimension["numbers_on_one_line"] = Value::Bool(true);
        }
    }
    Ok(())
}
