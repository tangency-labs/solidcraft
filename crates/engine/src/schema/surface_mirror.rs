//! The `mirror` continuity of a curve or an edge that lies in a mirror plane (#40202), with the
//! `plane` picked for it: one reading for every surface command that takes it.

use schemars::SchemaGenerator;
use serde_json::{Value, json};

use super::types::PlaneOrFace;

/// The continuity word of an edge in a mirror plane, in any case.
pub fn is_mirror(continuity: Option<&Value>) -> bool {
    continuity.and_then(Value::as_str).is_some_and(|w| w.trim().eq_ignore_ascii_case("mirror"))
}

/// Checks the `continuity` (under the key `key`) and `plane` of `o`, called `name` in messages,
/// as far as they can be without the design: whether the continuity is `mirror`.
pub fn mirror(o: &Value, key: &str, name: &str) -> Result<bool, String> {
    let on = is_mirror(o.get(key));
    if let Some(plane) = o.get("plane").filter(|v| !v.is_null()) {
        if !on {
            return Err(format!("{name}: `plane` goes with `{key}` mirror"));
        }
        serde_json::from_value::<PlaneOrFace>(plane.clone()).map_err(|e| format!("{name}.plane: {e}"))?;
    }
    Ok(on)
}

/// The schema of `plane` beside a `mirror` continuity.
pub fn plane_schema(generator: &mut SchemaGenerator) -> Value {
    let plane = generator.subschema_for::<PlaneOrFace>();
    json!({
        "description": "With `mirror`: the mirror plane. Left out, it is found from the curve, which must then not be straight.",
        "anyOf": [plane, {"type": "null"}]
    })
}
