//! Property sets: named groups of typed values attached to an element.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PropertySet {
    pub name: String,
    #[serde(default)]
    pub properties: Vec<Property>,
}

impl PropertySet {
    pub fn new(name: impl Into<String>) -> Self {
        PropertySet { name: name.into(), properties: Vec::new() }
    }

    pub fn set(&mut self, name: impl Into<String>, value: PValue) {
        let name = name.into();
        if let Some(p) = self.properties.iter_mut().find(|p| p.name == name) {
            p.value = value;
        } else {
            self.properties.push(Property { name, value });
        }
    }

    pub fn get(&self, name: &str) -> Option<&PValue> {
        self.properties.iter().find(|p| p.name == name).map(|p| &p.value)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Property {
    pub name: String,
    pub value: PValue,
}

/// A typed property value. Measured values carry their unit in the variant,
/// consistently with the rest of the model (mm, mm², mm³, g).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum PValue {
    Text(String),
    Real(f64),
    Integer(i64),
    Bool(bool),
    LengthMm(f64),
    AreaMm2(f64),
    VolumeMm3(f64),
    MassG(f64),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_replaces_existing_property() {
        let mut ps = PropertySet::new("Pset_WallCommon");
        ps.set("FireRating", PValue::Text("REI 30".into()));
        ps.set("FireRating", PValue::Text("REI 60".into()));
        assert_eq!(ps.properties.len(), 1);
        assert_eq!(ps.get("FireRating"), Some(&PValue::Text("REI 60".into())));
    }
}
