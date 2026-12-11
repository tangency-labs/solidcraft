//! A drawing's hatch for each material, which its section views draw cut parts of that material with.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::TypedContract;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Set {
    /// The material's name, as the design names it.
    pub material: String,
    /// One of the open drawing's patterns, by id, or a built-in: `lines_45` or `cross_hatch`.
    pub pattern: String,
    /// How much the pattern is stretched on paper, 0.01 to 100 (1 when left out).
    pub scale: Option<f64>,
    /// How far the pattern is turned on paper, in degrees anticlockwise (0 when left out).
    pub angle_deg: Option<f64>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Remove {
    /// The material's name.
    pub material: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct List {}

/// One material's hatch.
#[derive(Serialize, JsonSchema)]
pub struct Reading {
    pub material: String,
    /// The pattern's name.
    pub pattern: String,
    pub scale: f64,
    pub angle_deg: f64,
}

/// The open drawing's hatch for each material, in the order they were given.
#[derive(Serialize, JsonSchema)]
pub struct Readings {
    pub drawing: String,
    pub material_hatches: Vec<Reading>,
}

pub static SET: TypedContract<Set> = TypedContract::new();
pub static REMOVE: TypedContract<Remove> = TypedContract::new();
pub static LIST: TypedContract<List> = TypedContract::new();
