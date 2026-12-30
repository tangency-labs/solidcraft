//! Which standard a component's model annotations read in, and where it comes from: what
//! `annotation.standard` takes, and what it, `annotation.list` and `annotation.check` say of it.

use std::borrow::Cow;
use std::collections::BTreeSet;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::value::{Error as WordError, StrDeserializer};
use serde::de::{Error as _, IntoDeserializer};
use serde::{Deserialize, Deserializer, Serialize};
use solidcraft_doc::annotations::Annotations;
use solidcraft_geom::gdt::Standard;

use super::drawing_gdt::{StandardParam, standard_word};

/// The schema of a component's standard: a drawing's two, or `automatic`, which only a component
/// has, as a design has units to go by.
pub struct ComponentStandard;

impl JsonSchema for ComponentStandard {
    fn schema_name() -> Cow<'static, str> {
        "ComponentStandard".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "iso: ISO 1101:2017 with ISO 5459:2024; asme: ASME Y14.5-2018; automatic: takes the component's choice away, so its standard goes with the design's units again (asme in inches and feet, iso in any other)",
            "type": "string",
            "enum": ["iso", "asme", "automatic"]
        })
    }
}

/// Reads a [`ComponentStandard`]: the standard to choose, or none for `automatic`.
pub fn chosen<'de, D: Deserializer<'de>>(d: D) -> Result<Option<StandardParam>, D::Error> {
    let word = String::deserialize(d)?;
    if word == "automatic" {
        return Ok(None);
    }
    if word == "jis" {
        return Err(D::Error::custom(
            "JIS is not available yet: its rules are not checked against its own editions. A component's standard is `iso`, `asme` or `automatic`",
        ));
    }
    let named: StrDeserializer<'_, WordError> = word.as_str().into_deserializer();
    StandardParam::deserialize(named).map(Some).map_err(|_| D::Error::custom("a component's standard is `iso`, `asme` or `automatic`"))
}

/// Where a component's standard comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StandardSource {
    /// The component has chosen it (`annotation.standard`): the design's units don't change it.
    Chosen,
    /// It goes with the design's units, and changes with them.
    Units,
}

/// The standard a component's annotations read in.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StandardInUse {
    pub component: u64,
    /// `iso` or `asme`.
    pub standard: String,
    /// The editions its rules are from.
    pub editions: Vec<String>,
    pub source: StandardSource,
}

impl StandardInUse {
    /// What `component` reads in, by `annotations` in a design in `units`.
    pub fn of(annotations: &Annotations, component: u64, units: &str) -> Self {
        let standard = annotations.standard_in_use(component, units);
        let editions: &[&str] = match standard {
            Standard::Iso1101_2017Iso5459_2024 => &["ISO 1101:2017", "ISO 5459:2024"],
            Standard::AsmeY14_5_2018 => &["ASME Y14.5-2018"],
        };
        StandardInUse {
            component,
            standard: standard_word(standard).into(),
            editions: editions.iter().map(|&e| e.to_owned()).collect(),
            source: if annotations.standards.contains_key(&component) { StandardSource::Chosen } else { StandardSource::Units },
        }
    }

    /// What each component `wanted` that has an annotation plane or has chosen a standard reads in,
    /// by component id.
    pub fn each(annotations: &Annotations, units: &str, wanted: impl Fn(u64) -> bool) -> Vec<Self> {
        let components: BTreeSet<u64> = annotations.planes.iter().map(|p| p.component).chain(annotations.standards.keys().copied()).collect();
        components.into_iter().filter(|c| wanted(*c)).map(|c| Self::of(annotations, c, units)).collect()
    }
}
