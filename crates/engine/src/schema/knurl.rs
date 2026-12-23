//! Input and result contracts for `solid.knurl`.

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use solidcraft_doc::knurl::KnurlPattern;
use solidcraft_ui_text::{format as localize, tr_by_id};

use super::check::whole;

use super::features::FeatureResult;
use super::types::{AngleExpr, FaceRef, FeatureCommon, LengthExpr, feature_common};

/// Cut a knurl into one external cylindrical face as a parametric feature.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct KnurlParams {
    /// A point in mm on the face, or the face name shown by `model.faces`.
    pub face: FaceRef,
    /// The body the face is on, when the pick would otherwise be ambiguous.
    #[serde(default)]
    pub body: Option<String>,
    /// Knurling pattern. Defaults to straight.
    #[serde(default, deserialize_with = "deserialize_pattern")]
    #[schemars(schema_with = "pattern_schema")]
    pub pattern: KnurlPattern,
    /// Straight: requested circumferential pitch along the original radius.
    pub pitch: LengthExpr,
    /// Radial depth below the original cylindrical surface.
    pub depth: LengthExpr,
    /// Included V-groove profile angle. Default: 90 degrees.
    #[serde(default)]
    pub angle: Option<AngleExpr>,
    /// Axial offset from the first end of the cylindrical face. Default: zero.
    #[serde(default)]
    pub offset: Option<LengthExpr>,
    /// Axial length of the band. Required unless `full_length` is true.
    #[serde(default)]
    pub length: Option<LengthExpr>,
    /// Cover the entire cylindrical face. Requires zero offset and no `length`.
    #[serde(default)]
    pub full_length: bool,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

fn pattern_schema(_: &mut SchemaGenerator) -> Schema {
    let patterns: Vec<_> = KnurlPattern::ALL.into_iter().filter(|pattern| pattern.is_available()).map(KnurlPattern::id).collect();
    json_schema!({ "type": "string", "enum": patterns, "default": KnurlPattern::default().id() })
}

pub(crate) fn parse_pattern(value: &Value) -> Result<KnurlPattern, String> {
    let id = value
        .as_str()
        .ok_or_else(|| pattern_diagnostic("knurl.pattern_type", &[], || "Invalid knurl pattern. Give a string pattern identifier.".into()))?;
    let pattern = KnurlPattern::from_id(id);
    if let Some(pattern) = pattern.filter(|pattern| pattern.is_available()) {
        return Ok(pattern);
    }
    let label = |pattern: KnurlPattern| {
        let key = pattern.label_key();
        let translated = tr_by_id(key);
        if translated == key { pattern.id() } else { translated }
    };
    let supported = KnurlPattern::ALL.into_iter().filter(|pattern| pattern.is_available()).map(label).collect::<Vec<_>>().join(", ");
    if let Some(pattern) = pattern {
        let name = label(pattern);
        Err(pattern_diagnostic("knurl.pattern_unavailable", &[("pattern", name), ("supported", &supported)], || {
            format!("{name} knurling is not implemented yet. Currently supported pattern: {supported}.")
        }))
    } else {
        let displayed_id: String = id.chars().take(64).collect();
        let displayed_id = format!("{displayed_id:?}");
        Err(pattern_diagnostic("knurl.pattern_invalid", &[("pattern", &displayed_id), ("supported", &supported)], || {
            format!("Invalid knurl pattern {displayed_id}. Currently supported pattern: {supported}.")
        }))
    }
}

fn pattern_diagnostic(key: &str, args: &[(&str, &str)], headless: impl FnOnce() -> String) -> String {
    if tr_by_id(key) == key { headless() } else { localize(key, args) }
}

fn deserialize_pattern<'de, D: Deserializer<'de>>(deserializer: D) -> Result<KnurlPattern, D::Error> {
    parse_pattern(&Value::deserialize(deserializer)?).map_err(|error| D::Error::custom(whole(error)))
}

/// The feature and the measurements of the knurl actually produced.
#[derive(Debug, Serialize, JsonSchema)]
pub struct KnurlResult {
    #[serde(flatten)]
    pub feature: FeatureResult,
    /// Whole number of grooves around the cylinder.
    pub groove_count: u32,
    /// Circumferential pitch in mm after fitting a whole number of grooves.
    pub effective_pitch: f64,
    /// Diameter in mm at the bottom of the grooves.
    pub root_diameter: f64,
}
