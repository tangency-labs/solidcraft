//! Per-design plugin data: the files a plugin keeps with one design, under `plugins/<plugin-id>/`
//! in the design container, held as their bytes ([`Blob`]). The design keeps them and saves them
//! back byte for byte, whether or not the plugin is installed: a missing plugin never stops a
//! design opening, and never loses its data.
//!
//! A plugin with the `storage` capability keeps its data in this layout (RFC 0015, section 5):
//! - `<plugin-id>/meta.json`: [`Meta`], who wrote the data and in which of the plugin's formats;
//! - `<plugin-id>/data.json`: the plugin's main document, any JSON;
//! - `<plugin-id>/blobs/<name>`: files of its own;
//! - `<plugin-id>/cache/<name>`: files it can make again (a cached toolpath), which may be dropped.
//!
//! Only the plugin itself changes them, through the app's `storage.*` commands; anything else in
//! the folder is kept as it came.
use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};

use crate::blob::Blob;

/// The container folder plugin data lives in.
pub const PREFIX: &str = "plugins/";
/// At most this many valid plugin files are loaded or saved; omissions warn and block saving.
pub const MAX_FILES: usize = 1024;

/// A plugin data key, `<plugin-id>/<path>`: a plugin id (1–64 lowercase letters, digits and
/// inner hyphens), then a relative path of plain names (letters, digits, `.`, `_`, `-`; none
/// starting with `.`), 255 bytes at most. Keys are never paths on disk.
pub fn valid_key(key: &str) -> bool {
    let Some((id, path)) = key.split_once('/') else { return false };
    let id_ok = (1..=64).contains(&id.len())
        && id.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        && !id.starts_with('-')
        && !id.ends_with('-');
    id_ok
        && key.len() <= 255
        && path.split('/').all(|name| {
            !name.is_empty() && !name.starts_with('.') && name.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
        })
}

/// The plugin's record of its data, `<plugin-id>/meta.json`.
pub const META: &str = "meta.json";
/// The plugin's main document, `<plugin-id>/data.json`.
pub const DATA: &str = "data.json";
/// The folder of the plugin's own files.
pub const BLOBS: &str = "blobs/";
/// The folder of files the plugin can make again.
pub const CACHE: &str = "cache/";

/// Who wrote a plugin's data and in which of its formats (`<plugin-id>/meta.json`). Read leniently:
/// a field that is missing or of the wrong kind reads as empty, so a hand-edited file never stops
/// the design opening.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Meta {
    pub plugin: String,
    /// The plugin's name, for the user ("Contains Manufacture data").
    pub name: String,
    pub plugin_version: String,
    /// The data's own format number; 0 when it is not known.
    pub format: u32,
}

impl Meta {
    /// Reads `bytes` as a meta record; `None` when they are not a JSON object.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
        let object = value.as_object()?;
        let text = |key: &str, max: usize| -> String {
            object
                .get(key)
                .and_then(serde_json::Value::as_str)
                .filter(|t| !t.chars().any(char::is_control))
                .map(|t| t.chars().take(max).collect())
                .unwrap_or_default()
        };
        let format = object.get("format").and_then(serde_json::Value::as_u64).and_then(|f| u32::try_from(f).ok()).unwrap_or(0);
        Some(Self { plugin: text("plugin", 64), name: text("name", 80), plugin_version: text("plugin_version", 32), format })
    }
}

/// The ids of the plugins that have data in `data`, in order.
pub fn plugins(data: &BTreeMap<String, Blob>) -> Vec<String> {
    let mut ids: Vec<String> = data.keys().filter_map(|key| key.split_once('/').map(|(id, _)| id.to_string())).collect();
    ids.dedup();
    ids
}

/// The bytes of one plugin data file, `None` when there is no such file.
pub fn file<'a>(data: &'a BTreeMap<String, Blob>, id: &str, path: &str) -> Option<&'a [u8]> {
    data.get(&format!("{id}/{path}")).map(Blob::as_bytes)
}

/// A plugin's meta record: its `meta.json`, or, when that is missing or unreadable, one naming
/// only the plugin id, so data written by hand still says which plugin it belongs to.
pub fn meta(data: &BTreeMap<String, Blob>, id: &str) -> Meta {
    let mut meta = file(data, id, META).and_then(Meta::parse).unwrap_or_default();
    meta.plugin = id.to_string();
    meta
}

/// Loaded plugin files and the supported files left out while opening. The diagnostics travel
/// with copies and storage edits, so an otherwise editable design cannot be saved with data missing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Files {
    files: BTreeMap<String, Blob>,
    unread: BTreeMap<String, String>,
}

impl std::ops::Deref for Files {
    type Target = BTreeMap<String, Blob>;
    fn deref(&self) -> &Self::Target {
        &self.files
    }
}

impl std::ops::DerefMut for Files {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.files
    }
}

impl<'a> IntoIterator for &'a Files {
    type Item = (&'a String, &'a Blob);
    type IntoIter = std::collections::btree_map::Iter<'a, String, Blob>;
    fn into_iter(self) -> Self::IntoIter {
        self.files.iter()
    }
}

impl Files {
    /// Read a supported file without refusing the design. A container part can replace a legacy
    /// entry, including one whose legacy text could not be read. No excess part is decompressed.
    pub fn read_file(&mut self, key: &str, read: impl FnOnce() -> Result<Blob, String>) {
        if !valid_key(key) {
            return;
        }
        if self.files.len() >= MAX_FILES && !self.files.contains_key(key) {
            self.unread.insert(key.into(), format!("the design exceeds the {MAX_FILES}-file plugin data limit"));
            return;
        }
        match read() {
            Ok(bytes) => {
                self.files.insert(key.into(), bytes);
                self.unread.remove(key);
            }
            Err(why) => {
                self.unread.insert(key.into(), why);
            }
        }
    }

    /// Supported files that could not be loaded, with their reasons, in name order.
    pub fn omitted(&self) -> impl Iterator<Item = (&str, &str)> {
        self.unread.iter().map(|(key, why)| (key.as_str(), why.as_str()))
    }

    /// `doc.open` reports the same omissions the desktop shows.
    pub fn warnings(&self) -> Vec<String> {
        self.omitted().map(|(key, why)| format!("Plugin file {key} was not loaded: {why}. Saving would lose plugin data.")).collect()
    }

    /// Refuse a write that would discard supported data left out while opening. Ordinary map
    /// edits cannot clear this evidence; only successfully reading the missing file resolves it.
    pub fn save_error(&self) -> Option<String> {
        self.unread
            .first_key_value()
            .map(|(key, why)| format!("plugin data was not read completely: {key}: {why}; saving would lose omitted plugin files"))
    }
}

/// Read legacy base64 without making plugin data a reason to refuse the design. Unsupported
/// names remain ignored; damaged supported values and excess files are reported by `Files`.
pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Files, D::Error> {
    let raw = serde_json::Value::deserialize(deserializer)?;
    let mut out = Files::default();
    let serde_json::Value::Object(values) = raw else {
        out.unread.insert("plugin_data".into(), "expected an object of base64 plugin files".into());
        return Ok(out);
    };
    for (key, value) in values {
        if !valid_key(&key) {
            continue;
        }
        let bytes = value.as_str().and_then(crate::blob::from_legacy_text);
        match bytes {
            Some(bytes) => out.read_file(&key, || Ok(bytes)),
            None => {
                out.unread.insert(key, "not valid base64 text".into());
            }
        }
    }
    Ok(out)
}
