//! Marks an older design, for the open to find the pieces its joins kept apart in its saved bodies
//! and store which one kept the body's name (`name_kept_by`, see `join-largest-piece-keeps-name`),
//! or say what to check (#37253). The mark is never saved. The last release opens a design with
//! such a record with a warning, and keeps it unread.
use serde_json::Value;

pub fn step(v: &mut Value) -> crate::Result<()> {
    if let Some(design) = v.as_object_mut() {
        design.insert(crate::format::PIECES_NAMED_BEFORE.into(), Value::Bool(true));
    }
    Ok(())
}
