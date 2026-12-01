//! Bounded, read-only parsing of Parasolid transmit files (X_T and X_B).
//!
//! This module is deliberately a source-model preflight, not yet a SolidCraft
//! import. The mapped Parasolid B-rep uses source units and its assembly
//! transforms remain separate. Converting it to `solidcore_record::brep::Brep`
//! requires an explicit, tested topology/geometry adapter before File → Open
//! can advertise these extensions.

use std::path::Path;

use parasolid_core::{
    BuiltinProfileRegistry, DocumentLimits, InMemorySchemaProvider, InspectionLimits,
    SchemaCatalogLimits, SchemaKey, SchemaProvider, XbHeader, XtHeader,
    brep::{BrepModel, map_xb_brep, map_xt_brep},
    inspect_xb, inspect_xt, parse_schema_catalog, parse_xb, parse_xt,
};

/// Parasolid transmit encoding.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ParasolidFormat {
    /// Text transmit (`.x_t`).
    Text,
    /// Binary transmit (`.x_b`).
    Binary,
}

impl ParasolidFormat {
    /// Select the format from a file name's extension, case-insensitively.
    #[must_use]
    pub fn from_path(path: impl AsRef<Path>) -> Option<Self> {
        match path.as_ref().extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "x_t" => Some(Self::Text),
            "x_b" => Some(Self::Binary),
            _ => None,
        }
    }
}

/// The inspected transmit header; no geometry units are inferred from it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParasolidHeader {
    /// X_T common/internal header.
    Text(XtHeader),
    /// X_B binary header.
    Binary(XbHeader),
}

impl ParasolidHeader {
    /// Complete internal schema key, for example `SCH_3501256_35102_13006`.
    #[must_use]
    pub fn schema_key(&self) -> &str {
        match self {
            Self::Text(header) => &header.schema_key,
            Self::Binary(header) => &header.schema_key,
        }
    }

    /// Transmitter/modeller version string from the internal header.
    #[must_use]
    pub fn modeller_version(&self) -> &str {
        match self {
            Self::Text(header) => &header.modeller_version,
            Self::Binary(header) => &header.modeller_version,
        }
    }
}

/// How the parser obtained the schema definitions used for this source model.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ParasolidSchemaBasis {
    /// An exact/family profile shipped by parasolid-core.
    BuiltinProfile,
    /// A caller-supplied, schema-ID-matched sch_*.sch_txt catalog.
    ExternalCatalog,
    /// Experimental SolidWorks V10 standard dialect mapped from reviewed 13006 definitions.
    ///
    /// Independent evidence covers a separate 10-face part, not the archived
    /// multi-body assembly fixture; this basis is not release-qualified.
    ExperimentalV10Standard13006,
}

/// A successfully parsed Parasolid source B-rep.
///
/// Coordinates and parameters remain in the source model's units. Instance
/// transforms are returned by the parser but are not applied to body geometry.
/// Callers must not insert this model into a SolidCraft design without an
/// explicit source-unit decision and a tested conversion into native records.
#[derive(Debug)]
pub struct ParasolidSourceModel {
    /// Transmit encoding.
    pub format: ParasolidFormat,
    /// Validated file header.
    pub header: ParasolidHeader,
    /// Origin of the schema definitions used to decode this file.
    pub schema_basis: ParasolidSchemaBasis,
    /// Parasolid-native mapped B-rep, including topology, geometry and assembly structure.
    pub brep: BrepModel,
}

impl ParasolidSourceModel {
    /// Summary useful for an import gate or a diagnostics panel.
    #[must_use]
    pub fn summary(&self) -> ParasolidSourceSummary {
        ParasolidSourceSummary {
            schema_key: self.header.schema_key().to_owned(),
            schema_basis: self.schema_basis,
            modeller_version: self.header.modeller_version().to_owned(),
            complete: self.brep.complete,
            topology_valid: self.brep.topology.valid,
            bodies: self.brep.bodies.len(),
            faces: self.brep.faces.len(),
            edges: self.brep.edges.len(),
            vertices: self.brep.vertices.len(),
            assemblies: self.brep.assemblies.len(),
            instances: self.brep.instances.len(),
            diagnostics: self.brep.diagnostics.len(),
        }
    }
}

/// Compact gate result; counts describe the mapped source model, not SolidCraft records.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ParasolidSourceSummary {
    /// Internal schema key.
    pub schema_key: String,
    /// Source of the schema layouts used by the parser.
    pub schema_basis: ParasolidSchemaBasis,
    /// Writer/modeller version string.
    pub modeller_version: String,
    /// False when the source mapper retained unsupported geometry or mapping losses.
    pub complete: bool,
    /// Structural topology checks passed.
    pub topology_valid: bool,
    /// Mapped body count.
    pub bodies: usize,
    /// Mapped face count.
    pub faces: usize,
    /// Mapped edge count.
    pub edges: usize,
    /// Mapped vertex count.
    pub vertices: usize,
    /// Assembly definition count.
    pub assemblies: usize,
    /// Occurrence/instance count.
    pub instances: usize,
    /// Number of non-fatal mapper diagnostics.
    pub diagnostics: usize,
}

/// Failure to parse a transmit file or find a reviewed built-in schema.
#[derive(Debug, thiserror::Error)]
pub enum ParasolidIoError {
    /// The transmit header, node stream or B-rep mapping failed validation.
    #[error(transparent)]
    Parse(#[from] parasolid_core::ParseError),
    /// This internal schema key is not covered by a compiled exact/family profile.
    #[error("no reviewed built-in Parasolid schema profile supports {schema_key}")]
    UnsupportedSchema {
        /// The schema key read from the source header.
        schema_key: String,
    },
    /// The caller-supplied catalog is for a different base schema than the transmit stream.
    #[error("Parasolid transmit needs schema {expected}, but the supplied catalog is {actual}")]
    SchemaCatalogMismatch {
        /// Schema ID requested by the transmit header.
        expected: String,
        /// Schema ID stored in the supplied catalog.
        actual: String,
    },
}

/// Whether a path ends in `.x_t` or `.x_b`, case-insensitively.
///
/// This identifies a format only. It does not mean File → Open is wired to the
/// parser or that the source can be converted into a SolidCraft B-rep.
#[must_use]
pub fn is_parasolid_path(path: &str) -> bool {
    ParasolidFormat::from_path(path).is_some()
}

/// Inspect a transmit header without decoding its node stream or geometry.
///
/// This is the inexpensive first gate for a file picker or diagnostics flow.
pub fn inspect_parasolid(
    bytes: &[u8],
    format: ParasolidFormat,
) -> Result<ParasolidHeader, ParasolidIoError> {
    let limits = InspectionLimits::default();
    match format {
        ParasolidFormat::Text => Ok(ParasolidHeader::Text(inspect_xt(bytes, limits)?)),
        ParasolidFormat::Binary => Ok(ParasolidHeader::Binary(inspect_xb(bytes, limits)?)),
    }
}

/// Parse and map the complete transmit B-rep with the parser's default resource bounds.
///
/// The function accepts source bytes so the existing file-load worker can own
/// file IO, cancellation, progress and scratch-file lifetime. It does not
/// modify a document, create an Import feature or convert units.
pub fn parse_parasolid(
    bytes: &[u8],
    format: ParasolidFormat,
) -> Result<ParasolidSourceModel, ParasolidIoError> {
    parse_parasolid_with_limits(bytes, format, DocumentLimits::default())
}

/// Parse and map a complete transmit B-rep with caller-selected resource bounds.
///
/// Schema resolution uses only the parser's compiled, reviewed exact/family
/// profiles. An unknown schema fails closed; this function does not guess a
/// field layout or search the machine for a commercial Parasolid SDK catalog.
pub fn parse_parasolid_with_limits(
    bytes: &[u8],
    format: ParasolidFormat,
    limits: DocumentLimits,
) -> Result<ParasolidSourceModel, ParasolidIoError> {
    let header = inspect_with_limits(bytes, format, limits)?;
    let key = SchemaKey::parse(header.schema_key())?;
    let registry = BuiltinProfileRegistry::compiled()?;
    let provider = registry
        .provider_for_key(&key)
        .ok_or_else(|| ParasolidIoError::UnsupportedSchema {
            schema_key: header.schema_key().to_owned(),
        })?;

    parse_with_provider(
        bytes,
        format,
        header,
        &provider,
        limits,
        ParasolidSchemaBasis::BuiltinProfile,
    )
}

/// Parse the two-component SolidWorks V10 standard dialect `SCH_1000000_100040`
/// using reviewed 13006 definitions and the two documented V10 differences.
///
/// This is an **experimental compatibility path**, not a promoted built-in profile:
/// the independent evidence covers a separate 10-face SolidWorks part, not the
/// archived multi-body assembly. It removes the leading FIN attributes pointer,
/// removes ATTRIB_DEF's field-label pointer and reduces its legal-owner array
/// from 14 to 13. All other types come from the compiled SolidWorks 13006 profile.
///
/// Use it to gather diagnostics when the local `sch_100040.sch_txt` catalog is
/// unavailable. For release qualification, prefer the matching catalog or add
/// independent fixtures proving this exact stream and geometry.
///
/// # Errors
///
/// Returns an error if the stream does not use the exact key, if the compiled
/// 13006 provider is unavailable, or if parsing/B-rep mapping fails.
pub fn parse_parasolid_experimental_v10_100040(
    bytes: &[u8],
    format: ParasolidFormat,
    limits: DocumentLimits,
) -> Result<ParasolidSourceModel, ParasolidIoError> {
    let header = inspect_with_limits(bytes, format, limits)?;
    const EXPECTED_KEY: &str = "SCH_1000000_100040";
    if format != ParasolidFormat::Text || header.schema_key() != EXPECTED_KEY {
        return Err(ParasolidIoError::UnsupportedSchema {
            schema_key: header.schema_key().to_owned(),
        });
    }

    let provider = experimental_v10_100040_provider()?;
    parse_with_provider(
        bytes,
        format,
        header,
        &provider,
        limits,
        ParasolidSchemaBasis::ExperimentalV10Standard13006,
    )
}

fn experimental_v10_100040_provider() -> Result<InMemorySchemaProvider, ParasolidIoError> {
    let registry = BuiltinProfileRegistry::compiled()?;
    let base_key = SchemaKey::parse("SCH_3501256_35102_13006")?;
    let base = registry
        .provider_for_key(&base_key)
        .ok_or_else(|| ParasolidIoError::UnsupportedSchema {
            schema_key: base_key.raw().to_owned(),
        })?;

    let mut provider = InMemorySchemaProvider::new();
    provider.add_schema("100040");
    for node_type in 2..=u16::MAX {
        let Some(mut definition) = base.type_definition("13006", node_type).cloned() else {
            continue;
        };
        match definition.node_type {
            17 => {
                if definition.fields.len() != 10 {
                    return Err(ParasolidIoError::UnsupportedSchema {
                        schema_key: "13006 FIN field layout is not the reviewed 10-field base".to_owned(),
                    });
                }
                definition.fields.remove(0);
            }
            80 => {
                if definition.fields.len() != 7 || definition.fields[5].element_count != 14 {
                    return Err(ParasolidIoError::UnsupportedSchema {
                        schema_key: "13006 ATTRIB_DEF field layout is not the reviewed 14-owner base".to_owned(),
                    });
                }
                definition.fields.remove(4);
                definition.fields[4].element_count = 13;
            }
            _ => {}
        }
        let _ = provider.insert("100040", definition);
    }
    Ok(provider)
}

/// Parse using an explicit Parasolid `sch_*.sch_txt` catalog.
///
/// This is the route for valid transmit schema IDs which are not part of the
/// parser's reviewed built-in profile set. The catalog is treated as the
/// authoritative provider; a mismatched or incomplete catalog fails closed.
/// For the archived SolidWorks 2024 / Parasolid 35.1 fixture, the stream
/// advertises provider schema `100040`, so the matching catalog must be
/// `sch_100040.sch_txt`.
pub fn parse_parasolid_with_schema_catalog(
    bytes: &[u8],
    format: ParasolidFormat,
    schema_catalog: &[u8],
    limits: DocumentLimits,
) -> Result<ParasolidSourceModel, ParasolidIoError> {
    let header = inspect_with_limits(bytes, format, limits)?;
    let key = SchemaKey::parse(header.schema_key())?;
    let catalog = parse_schema_catalog(schema_catalog, SchemaCatalogLimits::default())?;
    let expected = key.provider_schema().to_owned();
    if catalog.schema_id != expected {
        return Err(ParasolidIoError::SchemaCatalogMismatch {
            expected,
            actual: catalog.schema_id,
        });
    }

    let mut provider = InMemorySchemaProvider::new();
    provider.add_schema(catalog.schema_id.clone());
    for definition in catalog.definitions {
        let _ = provider.insert(catalog.schema_id.clone(), definition);
    }
    parse_with_provider(
        bytes,
        format,
        header,
        &provider,
        limits,
        ParasolidSchemaBasis::ExternalCatalog,
    )
}

fn parse_with_provider<P: SchemaProvider>(
    bytes: &[u8],
    format: ParasolidFormat,
    header: ParasolidHeader,
    provider: &P,
    limits: DocumentLimits,
    schema_basis: ParasolidSchemaBasis,
) -> Result<ParasolidSourceModel, ParasolidIoError> {
    let document_key = SchemaKey::parse(header.schema_key())?;
    if !provider.supports_schema_key(&document_key) {
        return Err(ParasolidIoError::SchemaCatalogMismatch {
            expected: document_key.provider_schema().to_owned(),
            actual: "unavailable provider".to_owned(),
        });
    }
    let brep = match format {
        ParasolidFormat::Text => {
            let document = parse_xt(bytes, provider, limits)?;
            map_xt_brep(&document)?
        }
        ParasolidFormat::Binary => {
            let document = parse_xb(bytes, provider, limits)?;
            map_xb_brep(&document)?
        }
    };
    Ok(ParasolidSourceModel { format, header, schema_basis, brep })
}

fn inspect_with_limits(
    bytes: &[u8],
    format: ParasolidFormat,
    limits: DocumentLimits,
) -> Result<ParasolidHeader, ParasolidIoError> {
    let inspection = InspectionLimits {
        max_file_size: limits.max_file_size,
        max_string_bytes: limits.max_string_bytes,
    };
    match format {
        ParasolidFormat::Text => Ok(ParasolidHeader::Text(inspect_xt(bytes, inspection)?)),
        ParasolidFormat::Binary => Ok(ParasolidHeader::Binary(inspect_xb(bytes, inspection)?)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn experimental_v10_profile_applies_the_two_documented_schema_differences() -> Result<(), Box<dyn std::error::Error>> {
        let provider = experimental_v10_100040_provider()?;
        let fin = provider.type_definition("100040", 17).ok_or("missing FIN schema")?;
        assert_eq!(fin.fields.len(), 9, "V10 FIN omits the leading attributes pointer");

        let attrib = provider.type_definition("100040", 80).ok_or("missing ATTRIB_DEF schema")?;
        assert_eq!(attrib.fields.len(), 6, "V10 ATTRIB_DEF omits the field-label pointer");
        assert_eq!(attrib.fields[4].name, "allowed_owners");
        assert_eq!(attrib.fields[4].element_count, 13);
        assert!(attrib.variable, "the trailing value-kind array remains variable");
        Ok(())
    }

    #[test]
    fn recognizes_transmit_extensions_without_claiming_other_formats() {
        assert_eq!(ParasolidFormat::from_path("part.x_t"), Some(ParasolidFormat::Text));
        assert_eq!(ParasolidFormat::from_path("assembly.X_T"), Some(ParasolidFormat::Text));
        assert_eq!(ParasolidFormat::from_path("part.x_b"), Some(ParasolidFormat::Binary));
        assert_eq!(ParasolidFormat::from_path("assembly.X_B"), Some(ParasolidFormat::Binary));
        assert_eq!(ParasolidFormat::from_path("part.step"), None);
        assert_eq!(ParasolidFormat::from_path("part.xt"), None);
        assert!(!is_parasolid_path("assembly.step"));
    }

    /// Experimental no-catalog fallback for the exact key observed in the archived fixture.
    #[test]
    #[ignore = "requires the real X_T fixture; the V10/13006 schema fallback is experimental"]
    fn real_xt_fixture_uses_experimental_v10_100040_profile() -> Result<(), Box<dyn std::error::Error>> {
        let xt_path = std::env::var("SOLIDCRAFT_PARASOLID_XT")
            .map_err(|_| "set SOLIDCRAFT_PARASOLID_XT to a local .x_t fixture")?;
        let bytes = std::fs::read(xt_path)?;
        let source = parse_parasolid_experimental_v10_100040(
            &bytes,
            ParasolidFormat::Text,
            DocumentLimits::default(),
        )?;
        let summary = source.summary();
        eprintln!("Experimental V10/13006 Parasolid summary: {summary:#?}");
        for diagnostic in &source.brep.diagnostics {
            eprintln!(
                "Parasolid diagnostic [{}] role={} source_node={}: {}",
                diagnostic.code,
                diagnostic.role,
                diagnostic.source.node_index,
                diagnostic.message
            );
        }
        assert_eq!(source.schema_basis, ParasolidSchemaBasis::ExperimentalV10Standard13006);
        assert!(!source.brep.bodies.is_empty(), "no source bodies were mapped: {summary:#?}");
        assert!(source.brep.topology.valid, "source topology validation failed: {summary:#?}");
        Ok(())
    }

    /// Run with scripts/parasolid-preflight.ps1 and a local licensed schema catalog.
    #[test]
    #[ignore = "requires a real X_T fixture and matching local sch_*.sch_txt catalog"]
    fn real_xt_fixture_maps_auditable_source_brep() -> Result<(), Box<dyn std::error::Error>> {
        let xt_path = std::env::var("SOLIDCRAFT_PARASOLID_XT")
            .map_err(|_| "set SOLIDCRAFT_PARASOLID_XT to a local .x_t fixture")?;
        let catalog_path = std::env::var("SOLIDCRAFT_PARASOLID_SCHEMA")
            .map_err(|_| "set SOLIDCRAFT_PARASOLID_SCHEMA to the matching .sch_txt catalog")?;
        let bytes = std::fs::read(xt_path)?;
        let catalog = std::fs::read(catalog_path)?;
        let source = parse_parasolid_with_schema_catalog(
            &bytes,
            ParasolidFormat::Text,
            &catalog,
            DocumentLimits::default(),
        )?;
        let summary = source.summary();
        eprintln!("Parasolid source summary: {summary:#?}");
        for diagnostic in &source.brep.diagnostics {
            eprintln!(
                "Parasolid diagnostic [{}] role={} source_node={}: {}",
                diagnostic.code,
                diagnostic.role,
                diagnostic.source.node_index,
                diagnostic.message
            );
        }
        assert!(!source.brep.bodies.is_empty(), "no source bodies were mapped: {summary:#?}");
        assert!(source.brep.topology.valid, "source topology validation failed: {summary:#?}");
        Ok(())
    }
}
