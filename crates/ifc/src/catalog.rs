//! Released physical element occurrences (not type objects, openings or virtual elements).

use std::collections::BTreeMap;

use crate::step::{StepEntity, StepValue};
use crate::{ElementClass, IfcVersion};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Classification {
    pub schema: IfcVersion,
    pub entity: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtype: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object_type: Option<String>,
    /// Explicit assignments must never be downgraded by a cross-schema export.
    #[serde(default)]
    pub assigned: bool,
    /// Schema-required numeric attributes supplied when this occurrence was assigned.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub required_attributes: BTreeMap<String, f64>,
}

pub struct Class {
    pub name: &'static str,
    layout: &'static str,
    choices: &'static str,
    missing: &'static str,
    distribution: bool,
}

include!("catalog_data.rs");

pub fn classes(schema: IfcVersion) -> &'static [Class] {
    match schema {
        IfcVersion::Ifc2x3 => IFC2X3,
        IfcVersion::Ifc4 => IFC4,
        IfcVersion::Ifc4x3 => IFC4X3_ADD2,
    }
}

pub fn lookup(schema: IfcVersion, name: &str) -> Option<&'static Class> {
    // Schema names are ASCII. Both STEP's uppercase and the documented mixed case are accepted.
    let rows = classes(schema);
    rows.binary_search_by(|row| row.name.bytes().map(|b| b.to_ascii_uppercase()).cmp(name.bytes().map(|b| b.to_ascii_uppercase())))
        .ok()
        .map(|index| &rows[index])
}

/// The class export writes for `name` in `schema`: the class itself, or an import-only class's
/// supertype (see [`Class::import_only`]).
pub fn export_class(schema: IfcVersion, name: &str) -> Option<&'static Class> {
    lookup(schema, supertype_name(name).unwrap_or(name))
}

fn supertype_name(name: &str) -> Option<&str> {
    ["StandardCase", "ElementedCase"].into_iter().find_map(|suffix| {
        let cut = name.len().checked_sub(suffix.len()).filter(|cut| *cut > 0)?;
        name.get(cut..).filter(|tail| tail.eq_ignore_ascii_case(suffix))?;
        name.get(..cut)
    })
}

impl Class {
    const fn new(name: &'static str, layout: &'static str, choices: &'static str, missing: &'static str, distribution: bool) -> Self {
        Self { name, layout, choices, missing, distribution }
    }

    pub fn choices(&self) -> impl Iterator<Item = &'static str> {
        self.choices.split_ascii_whitespace()
    }

    pub fn family(&self) -> ElementClass {
        if self.distribution {
            ElementClass::Distribution
        } else {
            crate::import::class_of(&self.name.to_ascii_uppercase(), false).unwrap_or(ElementClass::Proxy)
        }
    }

    pub fn required_subtype(&self) -> bool {
        self.layout.contains('P')
    }

    pub fn allows_parts_with_body(&self, schema: IfcVersion) -> bool {
        schema != IfcVersion::Ifc2x3 || !matches!(self.name, "IfcRamp" | "IfcRoof" | "IfcStair")
    }

    pub fn required_attributes(&self) -> impl Iterator<Item = &'static str> {
        self.missing.split(", ").filter(|name| !name.is_empty())
    }

    /// StandardCase and ElementedCase classes are read from files but never assigned or written.
    /// IFC4 and IFC4.3 deprecate them ("shall not be exported"); IFC2X3's IfcWallStandardCase needs
    /// an IfcMaterialLayerSetUsage, an Axis and a SweptSolid body, which SolidCraft does not keep.
    /// Export writes the supertype instead, with the same predefined type.
    pub fn import_only(&self) -> bool {
        supertype_name(self.name).is_some()
    }

    /// The class an import-only class is written as in `schema`.
    pub fn supertype(&self, schema: IfcVersion) -> Option<&'static Class> {
        supertype_name(self.name).and_then(|name| lookup(schema, name))
    }

    pub(crate) fn read(&self, schema: IfcVersion, row: &StepEntity, length_to_mm: f64, area_to_mm2: f64) -> Classification {
        let subtype = self.layout.find(['p', 'P']).and_then(|i| row.attr(8 + i).as_enum()).map(str::to_owned);
        let custom = self.layout.find('u').and_then(|i| row.attr(8 + i).as_str());
        let mut required = self.required_attributes();
        let required_attributes = self
            .layout
            .bytes()
            .enumerate()
            .filter_map(|(index, slot)| {
                if slot != b'!' {
                    return None;
                }
                let name = required.next()?;
                let value = row.attr(8 + index).as_f64()?;
                let scale = if name.contains("Area") { area_to_mm2 } else { length_to_mm };
                let value = value * scale;
                value.is_finite().then(|| (name.to_owned(), value))
            })
            .collect();
        Classification {
            schema,
            entity: self.name.into(),
            subtype,
            object_type: custom.or_else(|| row.attr(4).as_str()).map(str::to_owned),
            assigned: false,
            required_attributes,
        }
    }

    pub fn validate(&self, subtype: Option<&str>, object_type: Option<&str>) -> Result<(), String> {
        self.validate_for(subtype, object_type, &BTreeMap::new())
    }

    /// Whether this class can be assigned with these values.
    pub fn validate_for(&self, subtype: Option<&str>, object_type: Option<&str>, required_attributes: &BTreeMap<String, f64>) -> Result<(), String> {
        if self.import_only() {
            let instead = supertype_name(self.name).unwrap_or(self.name);
            return Err(format!("{} is only read from files (deprecated since IFC4): choose {instead}", self.name));
        }
        if let Some(value) = subtype {
            if !self.choices().any(|s| s == value) {
                return Err(format!("{value} is not an occurrence type of {}", self.name));
            }
            if value == "USERDEFINED" && object_type.is_none_or(|s| s.trim().is_empty()) {
                return Err(format!("{}: USERDEFINED needs an ObjectType name", self.name));
            }
        } else if self.required_subtype() {
            return Err(format!("{} requires an occurrence type", self.name));
        }
        self.validate_required_attributes(required_attributes)
    }

    fn validate_required_attributes(&self, values: &BTreeMap<String, f64>) -> Result<(), String> {
        let expected = self.required_attributes().count();
        if values.len() > expected {
            return Err(format!("{} accepts at most {expected} schema-required numeric attributes", self.name));
        }
        for name in self.required_attributes() {
            match values.get(name) {
                Some(value) if value.is_finite() && *value > 0.0 => {}
                _ => return Err(format!("{} requires a positive, finite {name}", self.name)),
            }
        }
        if let Some(name) = values.keys().find(|name| !self.required_attributes().any(|required| required == name.as_str())) {
            return Err(format!("{name} is not a required attribute of {}", self.name));
        }
        Ok(())
    }

    pub(crate) fn attributes(&self, schema: IfcVersion, selection: &Classification) -> Result<Vec<StepValue>, String> {
        let target_attributes: BTreeMap<_, _> = if selection.schema == schema {
            selection.required_attributes.clone()
        } else {
            self.required_attributes().filter_map(|name| selection.required_attributes.get(name).map(|value| (name.to_owned(), *value))).collect()
        };
        self.validate_required_attributes(&target_attributes)?;
        if let Some(value) = selection.subtype.as_deref() {
            if !self.choices().any(|choice| choice == value) {
                return Err(format!("{value} is not an occurrence type of {}", self.name));
            }
            if value == "USERDEFINED" && selection.object_type.as_deref().is_none_or(|name| name.trim().is_empty()) {
                return Err(format!("{}: USERDEFINED needs an ObjectType name", self.name));
            }
        } else if self.required_subtype() {
            return Err(format!("{} requires an occurrence type", self.name));
        }
        let mut required = self.required_attributes();
        Ok(self
            .layout
            .bytes()
            .map(|slot| match slot {
                b'p' | b'P' => selection.subtype.clone().map_or(StepValue::Null, StepValue::Enum),
                b'u' if selection.subtype.as_deref() == Some("USERDEFINED") => selection.object_type.clone().map_or(StepValue::Null, StepValue::Str),
                b'N' => StepValue::Enum("NOTDEFINED".into()),
                b'!' => required
                    .next()
                    .and_then(|name| selection.required_attributes.get(name).map(|value| (name, value)))
                    .map(|(name, value)| StepValue::Real(if name.contains("Area") { *value / 1_000_000.0 } else { *value }))
                    .unwrap_or(StepValue::Null),
                _ => StepValue::Null,
            })
            .collect())
    }
}
