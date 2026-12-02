//! Recover parameters left with mass, volume or area unit names by older readers (#23505),
//! including designs saved again after those units were introduced. Opening renames conflicting
//! parameters and their references through the existing unit-word migration; saving records the
//! repaired names. Designs without conflicting parameter names stay unchanged.
//! The last release warns about the newer format and keeps what it cannot read
//! (`crates/doc/src/newer_file.rs`).
use serde_json::Value;

pub fn step(v: &mut Value) -> crate::Result<()> {
    super::list_unit_word_params(v, &["g", "kg", "lb", "ml", "mm³", "cm³", "m³", "in³", "ft³", "mm²", "cm²", "m²", "in²", "ft²"])
}
