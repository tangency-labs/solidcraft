//! Offline buildingSMART property-set definitions for physical IFC occurrences.

use crate::IfcVersion;

#[derive(Debug)]
pub struct PsetTemplate {
    pub name: &'static str,
    classes: &'static str,
    pub properties: &'static [PropertyTemplate],
}

#[derive(Debug)]
pub struct PropertyTemplate {
    pub name: &'static str,
    pub kind: &'static str,
    pub data_type: &'static str,
    pub enumeration: &'static str,
    pub choices: &'static str,
}

impl PsetTemplate {
    const fn new(name: &'static str, classes: &'static str, properties: &'static [PropertyTemplate]) -> Self {
        Self { name, classes, properties }
    }

    pub fn applies_to(&self, entity: &str) -> bool {
        self.classes.split_ascii_whitespace().any(|class| class == entity)
    }
}

impl PropertyTemplate {
    const fn new(name: &'static str, kind: &'static str, data_type: &'static str, enumeration: &'static str, choices: &'static str) -> Self {
        Self { name, kind, data_type, enumeration, choices }
    }

    pub fn choices(&self) -> impl Iterator<Item = &'static str> {
        self.choices.split_ascii_whitespace()
    }
}

include!("pset_catalog_data.rs");

pub fn for_class(schema: IfcVersion, entity: &str) -> impl Iterator<Item = &'static PsetTemplate> {
    let rows = match schema {
        IfcVersion::Ifc2x3 => IFC2X3,
        IfcVersion::Ifc4 => IFC4,
        IfcVersion::Ifc4x3 => IFC4X3_ADD2,
    };
    rows.iter().filter(move |set| set.applies_to(entity))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wall_common_is_filtered_by_class_and_schema() {
        for schema in [IfcVersion::Ifc2x3, IfcVersion::Ifc4, IfcVersion::Ifc4x3] {
            let wall = for_class(schema, "IfcWall").find(|set| set.name == "Pset_WallCommon").unwrap();
            assert!(wall.properties.iter().any(|property| property.name == "FireRating" && property.data_type == "IfcLabel"));
            assert!(wall.properties.iter().any(|property| property.name == "IsExternal" && property.kind == "boolean"));
            assert!(for_class(schema, "IfcWindow").all(|set| set.name != "Pset_WallCommon"));
        }
    }

    #[test]
    fn enumerated_values_keep_their_allowed_literals() {
        let wall = for_class(IfcVersion::Ifc4, "IfcWall").find(|set| set.name == "Pset_WallCommon").unwrap();
        let status = wall.properties.iter().find(|property| property.name == "Status").unwrap();
        assert_eq!(status.kind, "enumeration");
        assert_eq!(status.enumeration, "PEnum_ElementStatus");
        assert!(status.choices().any(|value| value == "EXISTING"));
    }
}
