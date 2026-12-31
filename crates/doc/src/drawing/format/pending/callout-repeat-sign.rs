//! A hole's or a hardware callout writes the sign after its count from the drawing's drafting profile
//! (#40776): `4X` under ASME's, which had it all along without a callout reading it, and `4×` under ISO's.
//! An older drawing that may write `X` (its own profile does, or it has none and isn't set to ISO) is
//! marked `repeats_as_saved` as it opens and prints `4×` as it did, until its standard or its profile is
//! set again. The last release opens the drawing with a newer-format warning, prints `4×` and keeps the
//! mark through a save.
use serde_json::Value;

pub fn step(v: &mut Value) -> crate::Result<()> {
    let may_write_x = match v.get("drafting_profile").filter(|profile| !profile.is_null()) {
        Some(profile) => profile.get("repeat").and_then(Value::as_str) == Some("x"),
        None => v.get("gdt_standard").and_then(Value::as_str) != Some("iso1101_2017_iso5459_2024"),
    };
    if let Some(drawing) = v.as_object_mut()
        && may_write_x
    {
        drawing.entry("repeats_as_saved").or_insert(Value::Bool(true));
    }
    Ok(())
}
