//! A drafting profile can save the zone dimensions for its sheets. A sheet's saved border can
//! specify its own zone-label heights; older border records without them retain the legacy heights.
//! The ASME profile now has zones: 6 mm labels in a wider strip, which moves the drawing border in.
//! An older drawing set to ASME that keeps no profile of its own would take them, so its sheets are
//! marked `saved_zones` as it opens and draw as they did, until a standard or profile is set again.
//! A sheet added from now on saves no mark. The last release opens the drawing with a newer-format
//! warning and preserves fields it cannot read.
use serde_json::Value;

pub fn step(v: &mut Value) -> crate::Result<()> {
    let set_to_asme = v.get("gdt_standard").and_then(Value::as_str) == Some("asme_y14_5_2018");
    if !set_to_asme || v.get("drafting_profile").is_some_and(|profile| !profile.is_null()) {
        return Ok(());
    }
    for sheet in v.get_mut("sheets").and_then(Value::as_array_mut).into_iter().flatten() {
        if let Some(sheet) = sheet.as_object_mut() {
            sheet.insert("saved_zones".into(), Value::Bool(true));
        }
    }
    Ok(())
}
