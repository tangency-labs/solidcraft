//! Where a design's copy of a library entry came from (#12982): the receipt a design material or
//! look keeps when a command copies it from a library (`material.assign` or `appearance.assign` with
//! `entry`). The design owns the copy; the receipt only lets `library.entry.status` say whether the
//! library has moved on, or the copy was changed here, and lets `library.entry.update` bring it up
//! to date. The receipt travels with the value, so a rename, an edit or a replace keeps it as the
//! value is kept, and no command has to remember it.

use serde::{Deserialize, Deserializer};

/// The id rule of libraries and of the local part of their entries: 1 to 64 lowercase ASCII letters,
/// digits, `.`, `_` and `-`, starting with a letter. io's library files check ids with this rule too.
pub fn identifier(value: &str) -> bool {
    value.len() <= 64
        && value.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && value.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
}

/// A qualified entry id, `<library id>/<entry id>`, split in two: `None` when it isn't one.
pub fn entry_parts(id: &str) -> Option<(&str, &str)> {
    id.split_once('/').filter(|(library, local)| identifier(library) && identifier(local))
}

/// A SHA-256 as SolidCraft writes it: 64 lowercase hex digits.
fn sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// A copy's receipt: the library and the entry it was copied from, the entry's revision then, and
/// the hash of the values copied (`values`, io's `Definition::values_hash`), so a change made in
/// the design shows even after the library changed too. Every receipt has this shape:
/// [`LibraryOrigin::new`] checks it, and so does reading one from a file.
#[derive(Clone, Debug, PartialEq, Eq, solidcraft_derive::SerializeJson, Deserialize)]
#[serde(try_from = "Wire")]
pub struct LibraryOrigin {
    library: String,
    entry: String,
    revision: String,
    values: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    library: String,
    entry: String,
    revision: String,
    values: String,
}

impl TryFrom<Wire> for LibraryOrigin {
    type Error = &'static str;
    fn try_from(w: Wire) -> Result<Self, Self::Error> {
        Self::new(&w.entry, &w.revision, &w.values).filter(|o| o.library == w.library).ok_or("a damaged library receipt")
    }
}

impl LibraryOrigin {
    /// The receipt of a copy of `entry` (qualified) at `revision`, whose values hash to `values`;
    /// `None` when any of them doesn't have its shape.
    pub fn new(entry: &str, revision: &str, values: &str) -> Option<Self> {
        let (library, _) = entry_parts(entry)?;
        (sha256(revision) && sha256(values)).then(|| Self {
            library: library.to_string(),
            entry: entry.to_string(),
            revision: revision.to_string(),
            values: values.to_string(),
        })
    }
    /// A receipt a file held in a shape no receipt has (a hand edit, or a hostile file). Nothing in
    /// it is kept or trusted: `library.entry.status` reports it, and it isn't saved again.
    fn damaged() -> Self {
        Self { library: String::new(), entry: String::new(), revision: String::new(), values: String::new() }
    }
    pub fn is_damaged(&self) -> bool {
        self.library.is_empty()
    }
    pub fn library(&self) -> &str {
        &self.library
    }
    /// The entry's qualified id.
    pub fn entry(&self) -> &str {
        &self.entry
    }
    /// The entry's revision when it was copied.
    pub fn revision(&self) -> &str {
        &self.revision
    }
    /// The hash of the values as they were copied.
    pub fn values(&self) -> &str {
        &self.values
    }
}

/// Reads a receipt as a design file holds it. A receipt that doesn't have the shape reads as
/// [`LibraryOrigin::is_damaged`], never as an error: the design opens, and the copy says its
/// receipt was damaged rather than claiming a library it may not come from.
pub fn read<'de, D: Deserializer<'de>>(d: D) -> Result<Option<LibraryOrigin>, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    if value.is_null() {
        return Ok(None);
    }
    Ok(Some(LibraryOrigin::deserialize(value).unwrap_or_else(|_| LibraryOrigin::damaged())))
}

/// Whether a receipt stays out of the file: there is none, or it was damaged.
pub fn unsaved(origin: &Option<LibraryOrigin>) -> bool {
    origin.as_ref().is_none_or(LibraryOrigin::is_damaged)
}
