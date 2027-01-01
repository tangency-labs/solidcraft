//! Which schema an XML file is written in, from its root element. STEP has more than one XML form,
//! and the Domain Model XML has a schema per edition of AP242, so each is told apart by name.
//!
//! The editions are those of the MBx-IF schema registry
//! (<https://www.mbx-if.org/home/mbx/resources/xsd-schemas/>). The edition of the schema (ISO/TS
//! 10303-4442) is not the edition of AP242: AP242 Edition 3 is ISO/TS 10303-4442 ed-3, but Edition 4
//! is ed-5 (ed-4 is its draft), and Edition 2's schema has `ed-1` in its namespace. The namespaces
//! are not written alike either (`http` or `https`, `/ed-3/` or `/-ed-1/`).

use quick_xml::events::BytesStart;

use super::{Error, Result, tree::attributes};

/// A schema of STEP product structure in XML.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Schema {
    /// The Business Object Model of AP242 Edition 1 (ISO/TS 10303-3001).
    BusinessObjectModel,
    /// AP242 Edition 2, 2020 (ISO/TS 10303-4442 ed-1 and ed-2).
    Edition2,
    /// AP242 Edition 3, 2022 (ISO/TS 10303-4442 ed-3): the one that is read.
    #[default]
    Edition3,
    /// The draft of AP242 Edition 4 (ISO/TS 10303-4442 ed-4).
    Edition4Draft,
    /// AP242 Edition 4, 2025 (ISO/TS 10303-4442 ed-5).
    Edition4,
}

impl std::fmt::Display for Schema {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::BusinessObjectModel => "AP242 Edition 1 (Business Object Model)",
            Self::Edition2 => "AP242 Edition 2",
            Self::Edition3 => "AP242 Edition 3",
            Self::Edition4Draft => "the draft of AP242 Edition 4",
            Self::Edition4 => "AP242 Edition 4",
        })
    }
}

impl Schema {
    /// The schema with this target namespace.
    pub(super) fn of_namespace(uri: &str) -> Option<Self> {
        let rest = uri.trim().trim_end_matches('/');
        let rest = rest.strip_prefix("http://").or_else(|| rest.strip_prefix("https://"))?;
        let (part, rest) = rest.strip_prefix("standards.iso.org/iso/ts/10303/-")?.split_once('/')?;
        let (edition, model) = rest.split_once('/')?;
        let edition = edition.strip_prefix('-').unwrap_or(edition).strip_prefix("ed-")?;
        match (part, edition, model) {
            ("3001", _, "tech/xml-schema/bo_model") => Some(Self::BusinessObjectModel),
            ("4442", "1" | "2", "tech/xml-schema/domain_model") => Some(Self::Edition2),
            ("4442", "3", "tech/xml-schema/domain_model") => Some(Self::Edition3),
            ("4442", "4", "tech/xml-schema/domain_model") => Some(Self::Edition4Draft),
            ("4442", "5", "tech/xml-schema/domain_model") => Some(Self::Edition4),
            _ => None,
        }
    }
}

/// The schema the file's root element names; an error for one that is not read.
pub(super) fn of_root(root: &BytesStart, at: u64) -> Result<Schema> {
    let name = String::from_utf8_lossy(root.name().into_inner()).into_owned();
    let (prefix, local) = name.split_once(':').unwrap_or(("", &name));
    let (mut own, mut location) = (None, None);
    attributes(root, at, |key, value| {
        let declares = if prefix.is_empty() { key == "xmlns" } else { key.strip_prefix("xmlns:") == Some(prefix) };
        if declares {
            own = Some(value.trim().to_string());
        } else if key.ends_with(":schemaLocation") {
            // Pairs of a namespace and where its schema is; the first is the file's own.
            location = value.split_whitespace().next().map(str::to_string);
        }
        Ok(())
    })?;
    let short = |s: &str| s.chars().take(200).collect::<String>();
    if local.eq_ignore_ascii_case("iso_10303_28") || own.as_deref().is_some_and(|ns| ns.starts_with("urn:iso:std:iso:10303:-28:")) {
        return Err(Error::Part28);
    }
    if local != "Uos" {
        return Err(Error::NotStepXml(short(local)));
    }
    // The root element is in the namespace it declares, whatever is said of where schemas are.
    let named = own.filter(|ns| !ns.is_empty()).or(location);
    match named.as_deref().and_then(Schema::of_namespace) {
        Some(Schema::Edition3) => Ok(Schema::Edition3),
        Some(other) => Err(Error::Edition(other)),
        None => Err(Error::UnknownSchema(short(named.as_deref().unwrap_or("none")))),
    }
}
