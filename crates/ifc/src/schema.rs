//! IFC schema versions this crate reads and writes.

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IfcVersion {
    Ifc2x3,
    Ifc4,
    Ifc4x3,
}

impl IfcVersion {
    /// Schema identifier for the FILE_SCHEMA header entry.
    pub fn schema_name(&self) -> &'static str {
        match self {
            IfcVersion::Ifc2x3 => "IFC2X3",
            IfcVersion::Ifc4 => "IFC4",
            IfcVersion::Ifc4x3 => "IFC4X3_ADD2",
        }
    }

    /// Recognize a schema identifier from a file header.
    pub fn from_schema_name(s: &str) -> Option<IfcVersion> {
        let u = s.to_ascii_uppercase();
        if u.starts_with("IFC4X3") {
            Some(IfcVersion::Ifc4x3)
        } else if u.starts_with("IFC4") {
            Some(IfcVersion::Ifc4)
        } else if u.starts_with("IFC2X3") {
            Some(IfcVersion::Ifc2x3)
        } else {
            None
        }
    }

    /// By the name commands take: `ifc2x3`, `ifc4` or `ifc4x3`.
    pub fn from_name(s: &str) -> Option<IfcVersion> {
        match s.to_ascii_lowercase().as_str() {
            "ifc2x3" | "2x3" => Some(IfcVersion::Ifc2x3),
            "ifc4" | "4" => Some(IfcVersion::Ifc4),
            "ifc4x3" | "4x3" | "ifc4.3" => Some(IfcVersion::Ifc4x3),
            _ => None,
        }
    }

    /// IFC4 introduced IfcTriangulatedFaceSet and IfcMapConversion.
    pub fn has_triangulated_face_set(&self) -> bool {
        !matches!(self, IfcVersion::Ifc2x3)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_names_round_trip() {
        for v in [IfcVersion::Ifc2x3, IfcVersion::Ifc4, IfcVersion::Ifc4x3] {
            assert_eq!(IfcVersion::from_schema_name(v.schema_name()), Some(v));
        }
        assert_eq!(IfcVersion::from_schema_name("IFC4X3_ADD2"), Some(IfcVersion::Ifc4x3));
        assert_eq!(IfcVersion::from_schema_name("IFC2X3_TC1"), Some(IfcVersion::Ifc2x3));
        assert_eq!(IfcVersion::from_schema_name("CIS2"), None);
    }
}
