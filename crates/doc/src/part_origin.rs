//! Where a component was taken from: the published library it was inserted from, at the version
//! that was installed, with its author and license, and the SHA-256 of the file as it was then.
//! It is a note about the past: nothing reads it to build the part, and a component without one
//! works the same. The component keeps it, not its link, so a part whose link is broken still says
//! where it came from.
//!
//! Every other crate goes through [`PartOrigin`], [`Document::part_origin`] and
//! [`Document::set_part_origin`]; only copying a whole component reads the field itself.

use serde::{Deserialize, Deserializer, Serialize};

use crate::{DocError, Document, Result};

/// The most bytes one of an origin's texts may have.
pub const MAX_TEXT: usize = 512;
/// The most bytes the file's path inside its library may have.
pub const MAX_FILE: usize = 1024;

/// A component's origin. [`PartOrigin::checked`] says which values it may have; one a file holds
/// in any other shape reads as none ([`read`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartOrigin {
    /// The library's id.
    pub library: String,
    /// The library's name, as it was published.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The version that was installed: a fixed one, never a range or "latest".
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// The license, as the library states it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    /// The address of the repository it was released from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    /// The release's tag in that repository.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    /// The file's path inside the library, written with `/`.
    pub file: String,
    /// The SHA-256 of the file's bytes when it was inserted, as 64 lowercase hex digits.
    pub sha256: String,
}

/// Whether `text` can be one of an origin's texts: not blank, at most `limit` bytes, on one line,
/// with no control character and none that reorders the text around it.
fn plain(text: &str, limit: usize) -> bool {
    let reorders = |c: char| matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    let breaks = |c: char| matches!(c, '\u{2028}' | '\u{2029}');
    text.len() <= limit && !text.trim().is_empty() && !text.chars().any(|c| c.is_control() || reorders(c) || breaks(c))
}

/// Whether an origin can hold `text`: as [`PartOrigin::checked`] judges each of its texts.
pub fn is_text(text: &str) -> bool {
    plain(text, MAX_TEXT)
}

/// Whether `path` stays inside its library: names joined by `/`, none of them empty, `.` or `..`.
fn inside(path: &str) -> bool {
    plain(path, MAX_FILE) && !path.contains(['\\', ':']) && path.split('/').all(|name| !matches!(name, "" | "." | ".."))
}

impl PartOrigin {
    /// This origin when every value has its shape, else `None`. An optional text that is empty is
    /// left out.
    pub fn checked(mut self) -> Option<Self> {
        for text in [&mut self.name, &mut self.author, &mut self.license, &mut self.repository, &mut self.tag] {
            if text.as_ref().is_some_and(String::is_empty) {
                *text = None;
            }
            if text.as_ref().is_some_and(|t| !plain(t, MAX_TEXT)) {
                return None;
            }
        }
        let sound =
            plain(&self.library, MAX_TEXT) && plain(&self.version, MAX_TEXT) && inside(&self.file) && crate::library_origin::sha256(&self.sha256);
        sound.then_some(self)
    }

    /// What a list calls the source: the library's name, else its id.
    pub fn source(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.library)
    }
}

/// One published source of a design's components ([`Document::part_sources`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PartSource<'a> {
    /// The origin of the first of its components; the others differ in file and SHA-256 at most.
    pub origin: &'a PartOrigin,
    /// The components taken from it, by id, in the design's order.
    pub components: Vec<u64>,
}

/// Reads an origin as a design file holds it. One without the shape (a hand edit, or a hostile
/// file) reads as none, never as an error: the design opens, and claims no source it can't show.
pub(crate) fn read<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Option<PartOrigin>, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    Ok(PartOrigin::deserialize(value).ok().and_then(PartOrigin::checked))
}

impl Document {
    /// Where component `component` was taken from, when that is known.
    pub fn part_origin(&self, component: u64) -> Option<&PartOrigin> {
        self.components.iter().find(|c| c.id == component)?.origin.as_ref()
    }

    /// The published sources of the design's components, by library and version: one for each
    /// library, version and terms, whichever of its files were taken.
    pub fn part_sources(&self) -> Vec<PartSource<'_>> {
        let mut found = std::collections::BTreeMap::new();
        for c in &self.components {
            let Some(origin) = &c.origin else { continue };
            let PartOrigin { library, name, version, author, license, repository, tag, file: _, sha256: _ } = origin;
            let source = (library, version, name, author, license, repository, tag);
            found.entry(source).or_insert_with(|| PartSource { origin, components: Vec::new() }).components.push(c.id);
        }
        found.into_values().collect()
    }

    /// Set where component `component` was taken from, or with `None` forget it. The design itself
    /// (component 0) has no origin.
    pub fn set_part_origin(&mut self, component: u64, origin: Option<PartOrigin>) -> Result<()> {
        let origin = match origin {
            Some(origin) => Some(origin.checked().ok_or_else(|| DocError::Invalid("the part's origin has a value that can't be saved".into()))?),
            None => None,
        };
        let c = self.components.iter_mut().find(|c| c.id == component).ok_or_else(|| DocError::Unknown(format!("component {component}")))?;
        c.origin = origin;
        Ok(())
    }
}
