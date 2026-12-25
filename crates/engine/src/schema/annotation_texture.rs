//! Contracts for the model surface texture commands in `cmd/annotation_texture.rs` (#36560). They
//! reply as the frames' and datums' commands do ([`super::annotation`]).
//!
//! An indication is given as the design saves it ([`Indication`]). It is read by hand, so that what
//! the record can't hold (a filter, an areal parameter, another standard) is refused with why, and
//! is never left out, converted or replaced by something similar. A missing acceptance rule is asked
//! for: another rule is another requirement.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value};
use solidcraft_geom::surface_texture::{AsmeParameterLine, Indication, IsoParameterLine, MAX_PARAMETER_LINES, MAX_PROCESS_BYTES, Specification};

use super::annotation::ModelControlsParam;
use super::check::{keyed, truncate};
use super::drawing_dimension::FaceParam;

/// The standards' words, as the saved record writes them.
pub const STANDARDS: [&str; 2] = ["iso_21920_1_2021", "asme_y14_36_2018"];
/// The parameters an ISO 21920-1 line takes.
pub const ISO_PARAMETERS: [&str; 8] = ["Ra", "Rz", "Rp", "Rv", "Rq", "Rmax", "Rt", "Pt"];
/// The parameters an ASME Y14.36 line takes.
pub const ASME_PARAMETERS: [&str; 6] = ["Ra", "Rq", "Rz", "Rt", "Rp", "Rv"];
/// The two senses of an ISO limit.
pub const TOLERANCES: [&str; 2] = ["upper", "lower"];
/// The rules for accepting measured values.
pub const ACCEPTANCES: [&str; 3] = ["maximum", "sixteen_percent", "median"];
/// The units of an ASME value.
pub const UNITS: [&str; 2] = ["micrometre", "microinch"];
/// The symbol's kinds: whether material must, or must not, be removed.
pub const KINDS: [&str; 3] = ["any_process", "removal_required", "removal_prohibited"];
/// The directions of lay.
pub const LAYS: [&str; 7] = ["parallel", "perpendicular", "crossed", "multidirectional", "circular", "radial", "particulate"];

/// The longest part of a caller's own text an error repeats, in bytes.
const SHOWN: usize = 64;

/// The object `v`, whose keys are all of `keys`. Another key is something the record can't hold.
fn object<'a>(v: &'a Value, what: &str, keys: &[&str]) -> Result<&'a Map<String, Value>, String> {
    let o = v.as_object().ok_or_else(|| format!("{what} is an object with {}", keys.join(", ")))?;
    match o.keys().find(|k| !keys.contains(&k.as_str())) {
        None => Ok(o),
        Some(key) => Err(format!(
            "{what} takes {}, not `{}`. A filter, an evaluation length, an allowance or another condition can't be saved yet, and the texture is refused rather than saved without it",
            keys.join(", "),
            truncate(key, SHOWN)
        )),
    }
}

/// The word at `key` of `o`, one of `words`, as the record's own type reads it.
fn word<T: DeserializeOwned>(o: &Map<String, Value>, what: &str, key: &str, words: &[&str]) -> Result<T, String> {
    o.get(key)
        .filter(|v| v.is_string())
        .and_then(|v| T::deserialize(v).ok())
        .ok_or_else(|| format!("{what} needs `{key}`, one of {}", words.join(", ")))
}

/// The parameter of a line. One the standard's subset doesn't have is named, and not replaced.
fn parameter<T: DeserializeOwned>(o: &Map<String, Value>, what: &str, standard: &str, words: &[&str]) -> Result<T, String> {
    word(o, what, "parameter", words).map_err(|needs| {
        let Some(given) = o.get("parameter").and_then(Value::as_str) else { return needs };
        // The areal parameters of ISO 25178-2 most often asked for.
        let areal = matches!(given, "Sa" | "Sq" | "Sz" | "Sp" | "Sv" | "Ssk" | "Sku" | "Sal" | "Str" | "Sdq" | "Sdr" | "Sk" | "Spk" | "Svk");
        format!(
            "{what}'s `{}`{} isn't supported yet: {standard} takes {}, and none of them stands in for it",
            truncate(given, SHOWN),
            if areal { " is an areal parameter (ISO 25178), which" } else { "" },
            words.join(", ")
        )
    })
}

fn number(o: &Map<String, Value>, what: &str, key: &str, unit: &str) -> Result<f64, String> {
    o.get(key).and_then(Value::as_f64).ok_or_else(|| format!("{what} needs `{key}`, a number of {unit}"))
}

/// The lines of a specification, at least one and at most [`MAX_PARAMETER_LINES`], each read by `line`.
fn lines<T>(o: &Map<String, Value>, line: impl Fn(&Value, &str) -> Result<T, String>) -> Result<Vec<T>, String> {
    let given = o
        .get("lines")
        .and_then(Value::as_array)
        .filter(|l| (1..=MAX_PARAMETER_LINES).contains(&l.len()))
        .ok_or_else(|| format!("`specification` needs `lines`, a list of 1 to {MAX_PARAMETER_LINES}"))?;
    given.iter().enumerate().map(|(i, v)| line(v, &format!("line {}", i + 1))).collect()
}

fn iso_line(v: &Value, what: &str) -> Result<IsoParameterLine, String> {
    let o = object(v, what, &["parameter", "tolerance", "limit_um", "acceptance"])?;
    Ok(IsoParameterLine {
        parameter: parameter(o, what, "ISO 21920-1", &ISO_PARAMETERS)?,
        tolerance: word(o, what, "tolerance", &TOLERANCES)?,
        limit_um: number(o, what, "limit_um", "micrometres")?,
        acceptance: word(o, what, "acceptance", &ACCEPTANCES)
            .map_err(|needs| format!("{needs}: the rule is never filled in, as another rule is another requirement"))?,
    })
}

fn asme_line(v: &Value, what: &str) -> Result<AsmeParameterLine, String> {
    let o = object(v, what, &["parameter", "maximum", "minimum"])?;
    Ok(AsmeParameterLine {
        parameter: parameter(o, what, "ASME Y14.36", &ASME_PARAMETERS)?,
        maximum: number(o, what, "maximum", "the specification's `unit`")?,
        minimum: match o.get("minimum") {
            None | Some(Value::Null) => None,
            Some(_) => Some(number(o, what, "minimum", "the specification's `unit`")?),
        },
    })
}

fn specification(v: &Value) -> Result<Specification, String> {
    let what = "`specification`";
    let given = v.get("standard").and_then(Value::as_str);
    match given {
        Some("iso_21920_1_2021") => {
            let o = object(v, what, &["standard", "lines"])?;
            Ok(Specification::Iso21920_1_2021 { lines: lines(o, iso_line)? })
        }
        Some("asme_y14_36_2018") => {
            let o = object(v, what, &["standard", "unit", "lines"])?;
            Ok(Specification::AsmeY14_36_2018 { unit: word(o, what, "unit", &UNITS)?, lines: lines(o, asme_line)? })
        }
        Some(other) => Err(format!(
            "standard `{}` isn't supported yet: `standard` is one of {}. An indication of another standard or edition isn't converted to one of them, as its rules differ",
            truncate(other, SHOWN),
            STANDARDS.join(", ")
        )),
        None => Err(format!("`specification` needs `standard`, one of {}", STANDARDS.join(", "))),
    }
}

/// Reads an indication as the record saves it, and keeps the record's rules.
fn indication(v: &Value) -> Result<Indication, String> {
    let what = "an indication";
    let o = object(v, what, &["specification", "kind", "lay", "process", "all_round"])?;
    let read = Indication {
        specification: specification(o.get("specification").ok_or("an indication needs `specification`: its standard and its lines")?)?,
        kind: word(o, what, "kind", &KINDS)?,
        lay: match o.get("lay") {
            None | Some(Value::Null) => None,
            Some(_) => Some(word(o, what, "lay", &LAYS)?),
        },
        process: match o.get("process") {
            None | Some(Value::Null) => None,
            Some(Value::String(process)) => Some(process.clone()),
            Some(_) => return Err("`process` is text".into()),
        },
        all_round: match o.get("all_round") {
            None => false,
            Some(Value::Bool(all_round)) => *all_round,
            Some(_) => return Err("`all_round` is true or false".into()),
        },
    };
    read.validate().map_err(|e| e.to_string())?;
    Ok(read)
}

/// A surface texture indication, given as the design saves it.
#[derive(Clone, Debug, PartialEq)]
pub struct IndicationParam(pub Indication);

impl<'de> Deserialize<'de> for IndicationParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        indication(&Value::deserialize(d)?).map(IndicationParam).map_err(|why| D::Error::custom(keyed(why)))
    }
}

impl JsonSchema for IndicationParam {
    fn schema_name() -> Cow<'static, str> {
        "SurfaceTextureIndication".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "A surface texture indication. Its values are in the unit it names, never the design's. A filter, an areal parameter or another standard is refused.",
            "type": "object",
            "properties": {
                "specification": {
                    "description": "The standard it is in, and its parameter lines in order, each parameter once (an ISO parameter once for each sense). Neither standard is converted to the other.",
                    "anyOf": [
                        {
                            "type": "object",
                            "properties": {
                                "standard": {"type": "string", "enum": [STANDARDS[0]]},
                                "lines": {
                                    "type": "array",
                                    "minItems": 1,
                                    "maxItems": MAX_PARAMETER_LINES,
                                    "items": {
                                        "type": "object",
                                        "properties": {
                                            "parameter": {"type": "string", "enum": ISO_PARAMETERS},
                                            "tolerance": {"description": "Whether the limit is the upper or the lower one.", "type": "string", "enum": TOLERANCES},
                                            "limit_um": {"description": "The limit, in micrometres.", "type": "number", "exclusiveMinimum": 0, "maximum": 1e6},
                                            "acceptance": {"description": "The rule for accepting measured values. It has no default.", "type": "string", "enum": ACCEPTANCES}
                                        },
                                        "required": ["parameter", "tolerance", "limit_um", "acceptance"],
                                        "additionalProperties": false
                                    }
                                }
                            },
                            "required": ["standard", "lines"],
                            "additionalProperties": false
                        },
                        {
                            "type": "object",
                            "properties": {
                                "standard": {"type": "string", "enum": [STANDARDS[1]]},
                                "unit": {"description": "The unit of every line's values.", "type": "string", "enum": UNITS},
                                "lines": {
                                    "type": "array",
                                    "minItems": 1,
                                    "maxItems": MAX_PARAMETER_LINES,
                                    "items": {
                                        "type": "object",
                                        "properties": {
                                            "parameter": {"type": "string", "enum": ASME_PARAMETERS},
                                            "maximum": {"type": "number", "exclusiveMinimum": 0, "maximum": 1e6},
                                            "minimum": {"description": "The lower end of a range. Default: none, only a maximum.", "type": ["number", "null"], "exclusiveMinimum": 0, "maximum": 1e6}
                                        },
                                        "required": ["parameter", "maximum"],
                                        "additionalProperties": false
                                    }
                                }
                            },
                            "required": ["standard", "unit", "lines"],
                            "additionalProperties": false
                        }
                    ]
                },
                "kind": {"description": "Whether material must be removed, must not be removed, or either.", "type": "string", "enum": KINDS},
                "lay": {"description": "The direction of lay. Default: none.", "anyOf": [{"type": "string", "enum": LAYS}, {"type": "null"}]},
                "process": {"description": "The manufacturing process, one plain line of at most 256 bytes. Default: none.", "type": ["string", "null"], "minLength": 1, "maxLength": MAX_PROCESS_BYTES},
                "all_round": {"description": "The all-round mark. The texture stays on its one face. Default: false.", "type": "boolean", "default": false}
            },
            "required": ["specification", "kind"],
            "additionalProperties": false
        })
    }
}

/// The face a surface texture is on: `{face}`, as `annotation.frame.add` picks one.
#[derive(Debug)]
pub struct TextureControlsParam(pub ModelControlsParam);

impl<'de> Deserialize<'de> for TextureControlsParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let given = Value::deserialize(d)?;
        match given.as_object().map(|o| (o.len(), o.get("face"))) {
            Some((1, Some(face))) => {
                FaceParam::deserialize(face).map(|face| Self(ModelControlsParam::Face(face))).map_err(|e| D::Error::custom(keyed(e)))
            }
            _ => Err(D::Error::custom("must be {face: a face}: a surface texture goes on one face, not on an edge, a dimension or several faces")),
        }
    }
}

impl JsonSchema for TextureControlsParam {
    fn schema_name() -> Cow<'static, str> {
        "SurfaceTextureControls".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "The face the texture is on. A curved face is picked by a point on it, where the leader ends.",
            "type": "object",
            "properties": {"face": generator.subschema_for::<FaceParam>()},
            "required": ["face"],
            "additionalProperties": false
        })
    }
}

/// What `annotation.texture.add` takes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct TextureAddParams {
    /// The annotation plane it is on.
    pub plane: u64,
    pub controls: TextureControlsParam,
    /// The symbol's tip, in mm on the plane.
    pub at: [f64; 2],
    pub indication: IndicationParam,
    /// Check and answer without adding.
    #[serde(default)]
    pub dry_run: bool,
}

/// A surface texture's changes: each given field replaces the texture's, `indication` as a whole.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct TextureSet {
    pub controls: Option<TextureControlsParam>,
    pub at: Option<[f64; 2]>,
    pub indication: Option<IndicationParam>,
}

/// What `annotation.texture.edit` takes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct TextureEditParams {
    pub texture: u64,
    pub set: TextureSet,
    /// Check and answer without changing it.
    #[serde(default)]
    pub dry_run: bool,
}

/// One surface texture by id.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct TextureParams {
    pub texture: u64,
}

#[cfg(test)]
#[path = "annotation_texture_tests.rs"]
mod tests;
