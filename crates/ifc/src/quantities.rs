//! The measured quantities an element carries (IFC base quantities).

use serde::{Deserialize, Serialize};

/// Physical quantities supported by the importer, in canonical model units.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum QuantityValue {
    LengthMm(f64),
    AreaMm2(f64),
    VolumeMm3(f64),
    MassG(f64),
    #[serde(alias = "real", alias = "integer")]
    Count(f64),
}

impl QuantityValue {
    pub fn as_number(&self) -> f64 {
        match *self {
            Self::LengthMm(x) | Self::AreaMm2(x) | Self::VolumeMm3(x) | Self::MassG(x) | Self::Count(x) => x,
        }
    }
}

/// An IFC physical quantity, retaining its name and dimension in canonical model units.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Quantity {
    pub name: String,
    pub value: QuantityValue,
}

/// A named quantity set. Distinct gross/net measures must not overwrite one another.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuantitySet {
    pub name: String,
    pub quantities: Vec<Quantity>,
}

/// Measured quantities of one element, in the model's base units.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct ElementQuantities {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area_mm2: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume_mm3: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mass_g: Option<f64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantities_reject_nonphysical_values_and_keep_older_numeric_counts() {
        let quantity = |value: &str| format!(r#"{{"name":"Count","value":{value}}}"#);
        for value in [r#"{"type":"text","value":"two"}"#, r#"{"type":"bool","value":true}"#] {
            assert!(serde_json::from_str::<Quantity>(&quantity(value)).is_err());
        }
        let old = serde_json::from_str::<Quantity>(&quantity(r#"{"type":"real","value":2.5}"#)).unwrap();
        assert_eq!(old.value, QuantityValue::Count(2.5));
    }
}
