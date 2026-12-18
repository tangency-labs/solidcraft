//! Recover parameters left with mass, volume or area unit names by older readers (#23505),
//! including designs saved again after those units were introduced. Opening renames conflicting
//! parameters and their references; saving records the
//! repaired names. Designs without conflicting parameter names stay unchanged.
//! For resaved designs the saving reader already recognised units: `50 ml` stays a volume,
//! as does `2 * ml`: unit words resolve to units even without an adjacent number.
//! Only references recognised by that reader follow the rename. Where both readings are plausible, the
//! saving reader's unit interpretation wins. Names listed by the original pre-unit migration
//! retain its parameter interpretation instead.
//! The last release warns about the newer format and keeps what it cannot read
//! (`crates/doc/src/newer_file.rs`).
use serde_json::Value;

pub fn step(v: &mut Value) -> crate::Result<()> {
    let legacy = solidcraft_format::take_names(v, super::UNIT_WORD_PARAMS, "design")?.unwrap_or_default();
    super::list_unit_word_params(v, &["g", "kg", "lb", "ml", "mm³", "cm³", "m³", "in³", "ft³", "mm²", "cm²", "m²", "in²", "ft²"])?;
    let names = solidcraft_format::take_names(v, super::UNIT_WORD_PARAMS, "design")?.unwrap_or_default();
    let recovered: Vec<_> = names.into_iter().filter(|name| !legacy.contains(name)).collect();
    if let Some(object) = v.as_object_mut() {
        object.insert(super::UNIT_WORD_PARAMS.into(), legacy.into());
        object.insert("recovered_unit_word_params".into(), recovered.into());
    }
    Ok(())
}
