//! A library entry and its rules: what it holds, its identity and its revision. The single-file
//! catalog and the library folder (`crate::library`) both read and write entries through these.
use crate::{IoError, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use solidcraft_doc::{UserMaterial, appearance::Look, frame_library::LibraryProfile, valid_density};

pub(crate) fn invalid(message: impl Into<String>) -> IoError {
    IoError::Invalid(message.into())
}
pub(crate) fn text(value: &str, max: usize) -> bool {
    !value.is_empty() && value == value.trim() && value.len() <= max && !value.chars().any(char::is_control)
}
/// A library's id or an entry's local id: the rule a design's library receipts keep too (doc's).
pub(crate) fn identifier(value: &str) -> bool {
    solidcraft_doc::library_origin::identifier(value)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Provenance {
    pub license: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// Information only: never fetched or treated as a local resource path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
}
impl Default for Provenance {
    fn default() -> Self {
        Self { license: "LicenseRef-User-Provided".into(), author: None, source_url: None }
    }
}
impl Provenance {
    pub(crate) fn validate(&self) -> Result<()> {
        if !text(&self.license, 128)
            || self.author.as_ref().is_some_and(|s| !text(s, 256))
            || self.source_url.as_ref().is_some_and(|s| !text(s, 2048))
        {
            return Err(invalid("invalid library provenance (license 128, author 256, source URL 2048 bytes)"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryLook {
    pub name: String,
    pub color: [u8; 3],
    pub opacity: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pbr: Option<solidcraft_doc::pbr_appearance::PbrParameters>,
}
impl LibraryLook {
    pub fn from_look(look: &Look) -> Result<Self> {
        if look.emissive.is_some() {
            return Err(invalid(format!("the appearance `{}` glows, which a library cannot hold; take its glow away first", look.name)));
        }
        let out = Self::of(look);
        out.validate()?;
        Ok(out)
    }
    /// A look's values as an entry holds them, unchecked.
    fn of(look: &Look) -> Self {
        Self { name: look.name.clone(), color: look.color, opacity: look.opacity, pbr: look.pbr }
    }
    pub fn to_look(&self) -> Look {
        Look { name: self.name.clone(), color: self.color, opacity: self.opacity, pbr: self.pbr, emissive: None, origin: None }
    }
    fn validate(&self) -> Result<()> {
        if !text(&self.name, 128) || !self.opacity.is_finite() || !(0.0..=1.0).contains(&self.opacity) {
            return Err(invalid("library appearance needs a 1–128 byte name and finite opacity 0–1"));
        }
        self.to_look().opaque_surface().map_err(|e| invalid(e.to_string()))?;
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryMaterial {
    pub name: String,
    pub density_g_cm3: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appearance: Option<LibraryLook>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub physical_card: Option<solidcraft_doc::physical_material::ValidatedCard>,
}
impl LibraryMaterial {
    pub fn from_material(material: &UserMaterial) -> Result<Self> {
        let out = Self::of(material);
        if let Some(look) = &out.appearance {
            look.validate()?;
        }
        Ok(out)
    }
    /// A design material's values as an entry holds them, unchecked.
    fn of(material: &UserMaterial) -> Self {
        Self {
            name: material.name.clone(),
            density_g_cm3: material.density,
            appearance: material.appearance.as_ref().map(LibraryLook::of),
            physical_card: material.physical_card.clone(),
        }
    }
    /// The entry's values as a design material called `name`, with no library receipt.
    pub fn to_material(&self, name: String) -> UserMaterial {
        UserMaterial {
            name,
            origin: None,
            density: self.density_g_cm3,
            appearance: self.appearance.as_ref().map(LibraryLook::to_look),
            physical_card: self.physical_card.clone(),
        }
    }
    fn validate(&self) -> Result<()> {
        if !text(&self.name, 128) {
            return Err(invalid("invalid library material name: it needs 1-128 bytes, with no control characters and no space at either end"));
        }
        if !valid_density(self.density_g_cm3) {
            return Err(invalid(format!(
                "invalid library material density {}: it must be above 0 and at most {} g/cm3",
                self.density_g_cm3,
                solidcraft_doc::MAX_DENSITY
            )));
        }
        if let Some(look) = &self.appearance {
            look.validate()?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case", deny_unknown_fields)]
pub enum Definition {
    Appearance(LibraryLook),
    Material(LibraryMaterial),
    /// A frame profile: its section, placement points and stock data, sizes as plain numbers.
    Profile(Box<LibraryProfile>),
}
impl Definition {
    pub(crate) fn requires_v2(&self) -> bool {
        match self {
            Self::Appearance(look) => look.pbr.is_some(),
            Self::Material(material) => material.physical_card.is_some() || material.appearance.as_ref().is_some_and(|l| l.pbr.is_some()),
            // Version 1 readers know materials and appearances only.
            Self::Profile(_) => true,
        }
    }
    pub fn name(&self) -> &str {
        match self {
            Self::Appearance(l) => &l.name,
            Self::Material(m) => &m.name,
            Self::Profile(p) => &p.name,
        }
    }
    /// The SHA-256 of the values alone, with every name left empty (a material's and its look's, a
    /// profile's):
    /// what a design's copy of the entry keeps in its receipt. A copy renamed in the design hashes
    /// the same; any other change to it doesn't. The bytes are the same compact JSON
    /// [`Entry::content_revision`] hashes, without the provenance.
    pub fn values_hash(&self) -> Result<String> {
        let mut unnamed = self.clone();
        match &mut unnamed {
            Self::Appearance(look) => look.name.clear(),
            Self::Material(material) => {
                material.name.clear();
                if let Some(look) = &mut material.appearance {
                    look.name.clear();
                }
            }
            Self::Profile(profile) => {
                profile.name.clear();
                **profile = profile.for_library();
            }
        }
        let bytes = serde_json::to_vec(&unnamed).map_err(|e| invalid(e.to_string()))?;
        Ok(format!("{:x}", Sha256::digest(bytes)))
    }
    /// [`Self::values_hash`] of a design material as it is now, to compare with its receipt.
    pub fn material_values_hash(material: &UserMaterial) -> Result<String> {
        Self::Material(LibraryMaterial::of(material)).values_hash()
    }
    /// [`Self::values_hash`] of a look in a design as it is now, to compare with its receipt.
    pub fn look_values_hash(look: &Look) -> Result<String> {
        Self::Appearance(LibraryLook::of(look)).values_hash()
    }
    /// [`Self::values_hash`] of a design's frame profile as it is now, to compare with its receipt.
    pub fn profile_values_hash(profile: &LibraryProfile) -> Result<String> {
        Self::Profile(Box::new(profile.for_library())).values_hash()
    }
    fn validate(&self) -> Result<()> {
        match self {
            Self::Appearance(l) => l.validate(),
            Self::Material(m) => m.validate(),
            Self::Profile(p) => p.check_library_entry().map_err(|e| invalid(e.to_string())),
        }
    }
    pub(crate) fn kind(&self) -> &str {
        match self {
            Self::Appearance(_) => "appearance",
            Self::Material(_) => "material",
            Self::Profile(_) => "profile",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub id: String,
    pub revision: String,
    pub provenance: Provenance,
    pub definition: Definition,
}
impl Entry {
    /// SHA-256 of compact serde JSON `[provenance, definition]`. Absent v2 fields
    /// are omitted, preserving the exact v1 scalar writer contract.
    pub fn content_revision(&self) -> Result<String> {
        self.provenance.validate()?;
        self.definition.validate()?;
        let bytes = serde_json::to_vec(&(&self.provenance, &self.definition)).map_err(|e| invalid(e.to_string()))?;
        Ok(format!("{:x}", Sha256::digest(bytes)))
    }
    pub fn new(pack_id: &str, definition: Definition, provenance: Provenance) -> Result<Self> {
        if !identifier(pack_id) {
            return Err(invalid("invalid library identifier"));
        }
        let mut out = Self { id: String::new(), revision: String::new(), provenance, definition };
        out.revision = out.content_revision()?;
        let prefix = out.revision.get(..16).ok_or_else(|| invalid("invalid library revision"))?;
        out.id = format!("{pack_id}/{}-{prefix}", out.definition.kind());
        Ok(out)
    }
    /// An entry under an id the library chose: the id stays when the content changes, only the
    /// revision follows it. Only the library module allocates ids (`crate::library`).
    pub(crate) fn with_id(pack_id: &str, local_id: &str, definition: Definition, provenance: Provenance) -> Result<Self> {
        if !identifier(pack_id) || !identifier(local_id) {
            return Err(invalid("invalid library or entry identifier"));
        }
        let mut out = Self { id: format!("{pack_id}/{local_id}"), revision: String::new(), provenance, definition };
        out.revision = out.content_revision()?;
        Ok(out)
    }
    pub(crate) fn validate(&self, pack_id: &str) -> Result<()> {
        let (pack, local) = self.id.split_once('/').ok_or_else(|| invalid("entry ID must be qualified by its library ID"))?;
        if pack != pack_id || !identifier(local) || self.revision != self.content_revision()? {
            return Err(invalid("invalid entry identity or content revision"));
        }
        Ok(())
    }
}
