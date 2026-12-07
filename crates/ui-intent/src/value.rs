use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{Availability, IconRef, Text};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum CommitPolicy {
    OnChange,
    OnRelease,
    OnSubmit,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Cardinality {
    One,
    Many,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChoiceOption {
    pub id: String,
    pub label: Text,
    pub icon: Option<IconRef>,
    pub availability: Availability,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ValueType {
    Bool,
    Number { unit: Option<String>, min: Option<f64>, max: Option<f64>, step: Option<f64> },
    Integer { min: Option<i64>, max: Option<i64> },
    Length,
    Angle,
    Expression,
    Text,
    Search,
    Color,
    Choice { options: Vec<ChoiceOption>, cardinality: Cardinality },
    Reference { filter: Vec<String>, multiplicity: Cardinality },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ValueData {
    Bool(bool),
    Number(f64),
    Integer(i64),
    /// Length in millimetres.
    Length(f64),
    /// Angle in radians.
    Angle(f64),
    Expression(String),
    Text(String),
    Search(String),
    /// sRGB red, green, blue and alpha channels.
    Color([u8; 4]),
    Choice(Vec<String>),
    Reference(Vec<String>),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ValueNode {
    pub label: Option<Text>,
    pub ty: ValueType,
    pub value: ValueData,
    pub revision: u64,
    pub availability: Availability,
    pub commit: CommitPolicy,
    pub help: Option<Text>,
}
