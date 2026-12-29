//! Contract and result types for `inspect.print_weight` in `cmd/print_weight.rs` (#36385).

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::check::whole;
use super::sketch_inspect::SkippedBody;
use super::types::StringList;
use crate::params;

/// Most walls a print has.
pub const MAX_WALLS: f64 = 1000.0;
/// Widest printed line (mm).
pub const MAX_LINE_WIDTH: f64 = 1000.0;
/// Densest filament (g/cm³).
pub const MAX_DENSITY: f64 = 1000.0;

pub(crate) const WALLS_MESSAGE: &str = "`walls` must be a whole number from 0 to 1000";
pub(crate) const LINE_WIDTH_MESSAGE: &str = "`line_width` must be in mm, above 0 and at most 1000";
pub(crate) const INFILL_MESSAGE: &str = "`infill` must be a percentage from 0 to 100";
pub(crate) const DENSITY_MESSAGE: &str = "`density` must be in g/cm³, above 0 and at most 1000";

pub(crate) fn walls_ok(x: f64) -> bool {
    (0.0..=MAX_WALLS).contains(&x) && x.fract() == 0.0
}

pub(crate) fn line_width_ok(x: f64) -> bool {
    x > 0.0 && x <= MAX_LINE_WIDTH
}

pub(crate) fn infill_ok(x: f64) -> bool {
    (0.0..=100.0).contains(&x)
}

pub(crate) fn density_ok(x: f64) -> bool {
    x > 0.0 && x <= MAX_DENSITY
}

/// A number `ok` takes, `null` as left out, with the handler's message for anything else.
fn number<'de, D: Deserializer<'de>>(d: D, ok: fn(f64) -> bool, message: &str) -> Result<Option<f64>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        v => v.as_f64().and_then(params::finite).filter(|x| ok(*x)).map(Some).ok_or_else(|| D::Error::custom(whole(message))),
    }
}

fn walls<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    number(d, walls_ok, WALLS_MESSAGE)
}

fn line_width<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    number(d, line_width_ok, LINE_WIDTH_MESSAGE)
}

fn infill<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    number(d, infill_ok, INFILL_MESSAGE)
}

fn density<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    number(d, density_ok, DENSITY_MESSAGE)
}

fn walls_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": ["integer", "null"], "minimum": 0, "maximum": MAX_WALLS})
}

fn line_width_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": ["number", "null"], "exclusiveMinimum": 0, "maximum": MAX_LINE_WIDTH})
}

fn infill_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": ["number", "null"], "minimum": 0, "maximum": 100})
}

fn density_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": ["number", "null"], "exclusiveMinimum": 0, "maximum": MAX_DENSITY})
}

/// Roughly what bodies weigh when 3D printed, from their exact volume and area: `walls` lines of
/// `line_width` under the whole surface are solid, the rest is filled to `infill` percent.
/// Supports, brim and waste are not counted. Read-only.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PrintWeightParams {
    /// The bodies, by name (default: all).
    #[serde(default)]
    pub bodies: Option<StringList>,
    /// How many lines thick the solid outside is, 0 to 1000 (default 2).
    #[serde(default, deserialize_with = "walls")]
    #[schemars(schema_with = "walls_schema")]
    pub walls: Option<f64>,
    /// How wide one line is, in mm (default 0.4).
    #[serde(default, deserialize_with = "line_width")]
    #[schemars(schema_with = "line_width_schema")]
    pub line_width: Option<f64>,
    /// How much of the inside is filled, in percent (default 20).
    #[serde(default, deserialize_with = "infill")]
    #[schemars(schema_with = "infill_schema")]
    pub infill: Option<f64>,
    /// The filament's density in g/cm³ (default 1.24, PLA's), not the material the design gives
    /// the body.
    #[serde(default, deserialize_with = "density")]
    #[schemars(schema_with = "density_schema")]
    pub density: Option<f64>,
}

/// What `inspect.print_weight` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PrintWeight {
    /// Always true: a slicer's own figure differs.
    pub estimate: bool,
    /// The bodies' printed weights together (g).
    pub mass_g: f64,
    /// The settings used, the defaults included.
    pub walls: f64,
    pub line_width_mm: f64,
    pub infill_percent: f64,
    pub density_g_cm3: f64,
    /// Each body measured.
    pub bodies: Vec<BodyPrintWeight>,
    /// The bodies left out: those that enclose no volume, are left out of the mass or could not
    /// be measured.
    pub skipped: Vec<SkippedBody>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// One body's printed weight.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BodyPrintWeight {
    /// Its name, in the assembly.
    pub body: String,
    /// Roughly what it weighs printed (g).
    pub mass_g: f64,
    /// What it would weigh printed solid (g).
    pub solid_mass_g: f64,
}

#[cfg(test)]
#[path = "../../tests/unit/schema/print_weight_tests.rs"]
mod tests;
