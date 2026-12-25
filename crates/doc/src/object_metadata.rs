//! Typed object metadata (#23211): structured key–value entries that can be attached to
//! occurrences, bodies, features, sketches, and construction datums, and read uniformly across
//! designs and components too.
//!
//! Each entry carries a [`MetadataValue`] (string, int, float with optional unit, bool, RFC 3339
//! timestamp, or structured JSON), an optional category/namespace, and [`MetadataFlags`] (such as
//! `read_only`).
//!
//! Reading a saved design never rejects oversized or hand-edited metadata: serde deserializes the
//! map as stored, and [`MetadataMap::set`] refuses growth past the defensive limits while still
//! allowing shrinking or removal (matching [`crate::metadata::Metadata`]).

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use crate::metadata::{MAX_KEY_BYTES, MAX_KEYS, MAX_TOTAL_BYTES, MAX_VALUE_BYTES, MAX_VALUE_DEPTH, Metadata, check_text};
use crate::{DocError, Result};

/// Longest category/namespace label, in bytes.
pub const MAX_CATEGORY_BYTES: usize = 64;
/// Longest unit label on a [`MetadataValue::Float`], in bytes.
pub const MAX_UNIT_BYTES: usize = 32;
/// Longest RFC 3339 timestamp string on a [`MetadataValue::Timestamp`], in bytes.
pub const MAX_TIMESTAMP_BYTES: usize = 64;

/// A typed metadata value attached to an object.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MetadataValue {
    /// UTF-8 text (at most [`MAX_TEXT_BYTES`], no control characters except line breaks and tabs).
    String { value: String },
    /// Signed 64-bit integer.
    Int { value: i64 },
    /// Finite floating-point number with an optional unit label (for example `"mm"`, `"deg"`, `"kg"`).
    Float {
        value: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unit: Option<String>,
    },
    /// Boolean flag.
    Bool { value: bool },
    /// RFC 3339 timestamp (for example `"2026-12-01T10:00:00Z"`).
    Timestamp { value: String },
    /// Structured JSON payload for plugins, part generators, and extensions.
    Json { value: Value },
}

impl MetadataValue {
    pub fn string(value: impl Into<String>) -> Self {
        Self::String { value: value.into() }
    }

    pub fn int(value: i64) -> Self {
        Self::Int { value }
    }

    pub fn float(value: f64) -> Self {
        Self::Float { value, unit: None }
    }

    pub fn float_with_unit(value: f64, unit: impl Into<String>) -> Self {
        Self::Float { value, unit: Some(unit.into()) }
    }

    pub fn bool(value: bool) -> Self {
        Self::Bool { value }
    }

    pub fn timestamp(value: impl Into<String>) -> Self {
        Self::Timestamp { value: value.into() }
    }

    pub fn json(value: Value) -> Self {
        Self::Json { value }
    }

    /// The kind name of this value, matching its serialized `type` tag.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::String { .. } => "string",
            Self::Int { .. } => "int",
            Self::Float { .. } => "float",
            Self::Bool { .. } => "bool",
            Self::Timestamp { .. } => "timestamp",
            Self::Json { .. } => "json",
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String { value } => Some(value.as_str()),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Int { value } => Some(*value),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Float { value, .. } => Some(*value),
            _ => None,
        }
    }

    pub fn unit(&self) -> Option<&str> {
        match self {
            Self::Float { unit, .. } => unit.as_deref(),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool { value } => Some(*value),
            _ => None,
        }
    }

    pub fn as_timestamp(&self) -> Option<&str> {
        match self {
            Self::Timestamp { value } => Some(value.as_str()),
            _ => None,
        }
    }

    pub fn as_json(&self) -> Option<&Value> {
        match self {
            Self::Json { value } => Some(value),
            _ => None,
        }
    }

    /// Validate this value against all defensive size, depth, finite-number, and character limits.
    pub fn validate(&self, key: &str) -> Result<()> {
        match self {
            Self::String { value } => check_text(&format!("`{key}`"), value),
            Self::Int { .. } | Self::Bool { .. } => Ok(()),
            Self::Float { value, unit } => {
                if !value.is_finite() {
                    return Err(invalid(format!("`{key}` must be a finite number")));
                }
                if let Some(u) = unit {
                    check_unit(u)?;
                }
                Ok(())
            }
            Self::Timestamp { value } => check_timestamp(value),
            Self::Json { value } => check_json_value(key, value),
        }
    }

    /// Convert a raw JSON value from legacy [`Metadata`] into a typed [`MetadataValue`].
    ///
    /// Preserves structured objects and arrays (such as reverse-DNS plugin entries) via
    /// [`MetadataValue::Json`].
    pub fn from_legacy_json(value: Value) -> Self {
        match value {
            Value::String(s) => Self::String { value: s },
            Value::Bool(b) => Self::Bool { value: b },
            Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    Self::Int { value: i }
                } else if n.is_u64() {
                    Self::Json { value: Value::Number(n) }
                } else if let Some(f) = n.as_f64().filter(|f| f.is_finite()) {
                    Self::Float { value: f, unit: None }
                } else {
                    Self::Json { value: Value::Number(n) }
                }
            }
            other => Self::Json { value: other },
        }
    }
}

/// Behavioural flags on a [`MetadataEntry`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MetadataFlags {
    /// Read-only entries cannot be overwritten or removed without an explicit force call.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read_only: bool,
}

impl MetadataFlags {
    pub fn is_default(&self) -> bool {
        !self.read_only
    }
}

/// A single typed metadata entry attached to an object.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MetadataEntry {
    /// Entry key (unique within its [`MetadataMap`]).
    pub key: String,
    /// Optional category or namespace (for example `"manufacturing"` or `"com.example.woodwork"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// Typed value payload.
    pub value: MetadataValue,
    /// Behavioural flags.
    #[serde(default, skip_serializing_if = "MetadataFlags::is_default")]
    pub flags: MetadataFlags,
}

impl MetadataEntry {
    pub fn new(key: impl Into<String>, value: MetadataValue) -> Self {
        Self { key: key.into(), category: None, value, flags: MetadataFlags::default() }
    }

    pub fn with_category(mut self, category: impl Into<String>) -> Self {
        self.category = Some(category.into());
        self
    }

    pub fn with_read_only(mut self, read_only: bool) -> Self {
        self.flags.read_only = read_only;
        self
    }

    /// Validate key, optional category, and typed value.
    pub fn validate(&self) -> Result<()> {
        check_key(&self.key)?;
        if let Some(cat) = &self.category {
            check_category(cat)?;
        }
        self.value.validate(&self.key)
    }
}

/// Compact on-disk form of an entry inside [`MetadataMap`]; the map key is stored once.
#[derive(Serialize, Deserialize)]
struct StoredMetadataEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    category: Option<String>,
    value: MetadataValue,
    #[serde(default, skip_serializing_if = "MetadataFlags::is_default")]
    flags: MetadataFlags,
}

/// Ordered collection of typed [`MetadataEntry`] values attached to an object.
///
/// Serializes as a JSON object keyed by entry key so keys are never duplicated on disk.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MetadataMap(BTreeMap<String, MetadataEntry>);

impl Serialize for MetadataMap {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (key, entry) in &self.0 {
            let stored = StoredMetadataEntry { category: entry.category.clone(), value: entry.value.clone(), flags: entry.flags };
            map.serialize_entry(key, &stored)?;
        }
        map.end()
    }
}

impl<'de> Deserialize<'de> for MetadataMap {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let raw = BTreeMap::<String, StoredMetadataEntry>::deserialize(deserializer)?;
        let entries = raw
            .into_iter()
            .map(|(key, stored)| {
                let entry = MetadataEntry { key: key.clone(), category: stored.category, value: stored.value, flags: stored.flags };
                (key, entry)
            })
            .collect();
        Ok(Self(entries))
    }
}

impl MetadataMap {
    pub fn new() -> Self {
        Self(BTreeMap::new())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }

    pub fn get(&self, key: &str) -> Option<&MetadataEntry> {
        self.0.get(key)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&String, &MetadataEntry)> {
        self.0.iter()
    }

    pub fn entries(&self) -> impl Iterator<Item = &MetadataEntry> {
        self.0.values()
    }

    pub fn keys(&self) -> impl Iterator<Item = &String> {
        self.0.keys()
    }

    /// Iterate over entries matching a specific category/namespace.
    pub fn by_category<'a>(&'a self, category: &'a str) -> impl Iterator<Item = &'a MetadataEntry> {
        self.0.values().filter(move |e| e.category.as_deref() == Some(category))
    }

    /// Insert or update an entry after validating it and checking limits.
    ///
    /// Refuses to overwrite an existing `read_only` entry. Returns whether the map changed.
    /// On error, the map is left unchanged.
    pub fn set(&mut self, entry: MetadataEntry) -> Result<bool> {
        self.set_inner(entry, false)
    }

    /// Like [`MetadataMap::set`], but permits overwriting an existing `read_only` entry.
    pub fn set_force(&mut self, entry: MetadataEntry) -> Result<bool> {
        self.set_inner(entry, true)
    }

    fn set_inner(&mut self, entry: MetadataEntry, force: bool) -> Result<bool> {
        entry.validate()?;
        if !force && self.0.get(&entry.key).is_some_and(|existing| existing.flags.read_only) {
            return Err(invalid(format!("metadata key `{}` is read-only", entry.key)));
        }
        if self.0.get(&entry.key) == Some(&entry) {
            return Ok(false);
        }
        let (keys, bytes) = (self.0.len(), json_len(self));
        let key = entry.key.clone();
        let old = self.0.insert(key.clone(), entry);
        // Growing past the limits is refused; an oversized file can still shrink or replace in place.
        let (new_keys, new_bytes) = (self.0.len(), json_len(self));
        if (new_keys > MAX_KEYS && new_keys > keys) || (new_bytes > MAX_TOTAL_BYTES && new_bytes > bytes) {
            match old {
                Some(old) => {
                    self.0.insert(key, old);
                }
                None => {
                    self.0.remove(&key);
                }
            }
            return Err(invalid(format!("object metadata is limited to {MAX_KEYS} keys and {} KiB", MAX_TOTAL_BYTES / 1024)));
        }
        Ok(true)
    }

    /// Remove `key` if it is present and not `read_only`. Returns whether an entry was removed.
    pub fn remove(&mut self, key: &str) -> Result<bool> {
        if self.0.get(key).is_some_and(|existing| existing.flags.read_only) {
            return Err(invalid(format!("metadata key `{key}` is read-only")));
        }
        Ok(self.0.remove(key).is_some())
    }

    /// Remove `key` even if it is marked `read_only`. Returns whether an entry was removed.
    pub fn remove_force(&mut self, key: &str) -> bool {
        self.0.remove(key).is_some()
    }

    /// Build a unified [`MetadataMap`] read view from a legacy [`Metadata`] map (used by
    /// `Document::metadata` and `Component::metadata`).
    pub fn from_legacy(legacy: &Metadata) -> Self {
        let mut map = BTreeMap::new();
        for (key, value) in &legacy.0 {
            let entry = MetadataEntry {
                key: key.clone(),
                category: None,
                value: MetadataValue::from_legacy_json(value.clone()),
                flags: MetadataFlags::default(),
            };
            map.insert(key.clone(), entry);
        }
        Self(map)
    }

    /// Return a new map combining `base` with `self`, where entries in `self` override entries
    /// with the same key in `base` (for example, an occurrence overriding its component).
    pub fn merged_over(&self, base: &MetadataMap) -> MetadataMap {
        let mut merged = base.clone();
        for (k, v) in &self.0 {
            merged.0.insert(k.clone(), v.clone());
        }
        merged
    }
}

impl Metadata {
    /// Expose this legacy design or component metadata map through the unified [`MetadataMap`] view.
    pub fn to_metadata_map(&self) -> MetadataMap {
        MetadataMap::from_legacy(self)
    }
}

/// An object in a [`crate::Document`] that can hold or expose metadata.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MetadataTarget {
    /// The design itself (`Document::metadata`).
    Design,
    /// A component definition (`Component::metadata`), by component id.
    Component(u64),
    /// A component placement (`Occurrence::metadata`), by occurrence id.
    Occurrence(u64),
    /// A body (`Document::body_metadata`), by body name.
    Body(String),
    /// A feature, sketch, or construction datum (`Feature::metadata`), by feature id.
    Feature(u64),
}

/// Validate a metadata key: non-empty, at most [`MAX_KEY_BYTES`] bytes, starts with an ASCII
/// letter or digit, uses only ASCII letters, digits, `.`, `-`, `_`, `:`, has no consecutive dots,
/// and does not end with a dot.
pub fn check_key(key: &str) -> Result<()> {
    if key.is_empty() {
        return Err(invalid("metadata key must not be empty".into()));
    }
    if key.len() > MAX_KEY_BYTES {
        return Err(invalid(format!("metadata key is longer than {MAX_KEY_BYTES} bytes")));
    }
    let bytes = key.as_bytes();
    if !bytes.first().is_some_and(u8::is_ascii_alphanumeric) {
        return Err(invalid(format!("metadata key `{}` must start with an ASCII letter or digit", preview(key))));
    }
    if bytes.last() == Some(&b'.') {
        return Err(invalid(format!("metadata key `{}` must not end with `.`", preview(key))));
    }
    if !bytes.iter().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b':')) {
        return Err(invalid(format!("metadata key `{}` may only use ASCII letters, digits, `.`, `-`, `_`, and `:`", preview(key))));
    }
    if key.contains("..") {
        return Err(invalid(format!("metadata key `{}` must not contain `..`", preview(key))));
    }
    Ok(())
}

/// Validate an optional metadata category/namespace: non-empty, trimmed, at most
/// [`MAX_CATEGORY_BYTES`] bytes, and free of control characters.
pub fn check_category(category: &str) -> Result<()> {
    if category.is_empty() {
        return Err(invalid("metadata category must not be empty".into()));
    }
    if category.len() > MAX_CATEGORY_BYTES {
        return Err(invalid(format!("metadata category is longer than {MAX_CATEGORY_BYTES} bytes")));
    }
    if category.trim() != category {
        return Err(invalid("metadata category must not have leading or trailing whitespace".into()));
    }
    if category.chars().any(char::is_control) {
        return Err(invalid("metadata category has a control character".into()));
    }
    Ok(())
}

/// Validate a unit label on a float value: non-empty, trimmed, at most [`MAX_UNIT_BYTES`] bytes,
/// and free of control characters.
pub fn check_unit(unit: &str) -> Result<()> {
    if unit.is_empty() {
        return Err(invalid("metadata unit must not be empty".into()));
    }
    if unit.len() > MAX_UNIT_BYTES {
        return Err(invalid(format!("metadata unit is longer than {MAX_UNIT_BYTES} bytes")));
    }
    if unit.trim() != unit {
        return Err(invalid("metadata unit must not have leading or trailing whitespace".into()));
    }
    if unit.chars().any(char::is_control) {
        return Err(invalid("metadata unit has a control character".into()));
    }
    Ok(())
}

/// Validate an RFC 3339 date-time string (`YYYY-MM-DDTHH:MM:SS(.frac)?(Z|[+-]HH:MM)`).
pub fn check_timestamp(ts: &str) -> Result<()> {
    if ts.len() > MAX_TIMESTAMP_BYTES {
        return Err(invalid(format!("metadata timestamp is longer than {MAX_TIMESTAMP_BYTES} bytes")));
    }
    let b = ts.as_bytes();
    // Minimum valid length: "YYYY-MM-DDTHH:MM:SSZ" (20 bytes).
    if b.len() < 20 {
        return Err(invalid(format!("metadata timestamp `{}` is not a valid RFC 3339 date-time", preview(ts))));
    }
    let Some(year) = parse_digits(b, 0, 4) else {
        return Err(invalid_timestamp(ts));
    };
    if b.get(4) != Some(&b'-') {
        return Err(invalid_timestamp(ts));
    }
    let Some(month) = parse_digits(b, 5, 2) else {
        return Err(invalid_timestamp(ts));
    };
    if b.get(7) != Some(&b'-') {
        return Err(invalid_timestamp(ts));
    }
    let Some(day) = parse_digits(b, 8, 2) else {
        return Err(invalid_timestamp(ts));
    };
    if !matches!(b.get(10), Some(b'T' | b't')) {
        return Err(invalid_timestamp(ts));
    }
    let Some(hour) = parse_digits(b, 11, 2) else {
        return Err(invalid_timestamp(ts));
    };
    if b.get(13) != Some(&b':') {
        return Err(invalid_timestamp(ts));
    }
    let Some(minute) = parse_digits(b, 14, 2) else {
        return Err(invalid_timestamp(ts));
    };
    if b.get(16) != Some(&b':') {
        return Err(invalid_timestamp(ts));
    }
    let Some(second) = parse_digits(b, 17, 2) else {
        return Err(invalid_timestamp(ts));
    };

    if !(1..=12).contains(&month) || day < 1 || day > days_in_month(year, month) {
        return Err(invalid_timestamp(ts));
    }
    if hour > 23 || minute > 59 || second > 60 {
        return Err(invalid_timestamp(ts));
    }

    let mut idx = 19;
    if b.get(idx) == Some(&b'.') {
        idx += 1;
        let frac_start = idx;
        while b.get(idx).is_some_and(u8::is_ascii_digit) {
            idx += 1;
        }
        if idx == frac_start {
            return Err(invalid_timestamp(ts));
        }
    }

    let offset_minutes: i32 = match b.get(idx) {
        Some(b'Z' | b'z') if idx + 1 == b.len() => 0,
        Some(&sign @ (b'+' | b'-')) if idx + 6 == b.len() => {
            let Some(tz_hour) = parse_digits(b, idx + 1, 2) else {
                return Err(invalid_timestamp(ts));
            };
            if b.get(idx + 3) != Some(&b':') {
                return Err(invalid_timestamp(ts));
            }
            let Some(tz_min) = parse_digits(b, idx + 4, 2) else {
                return Err(invalid_timestamp(ts));
            };
            if tz_hour > 23 || tz_min > 59 {
                return Err(invalid_timestamp(ts));
            }
            let mins = (tz_hour * 60 + tz_min) as i32;
            if sign == b'+' { mins } else { -mins }
        }
        _ => return Err(invalid_timestamp(ts)),
    };

    if second == 60 && !is_valid_leap_second_boundary(year, month, day, hour, minute, offset_minutes) {
        return Err(invalid_timestamp(ts));
    }
    Ok(())
}

/// RFC 3339 permits second `60` only at a UTC leap-second boundary (`23:59:60Z` on the last day of
/// a month), adjusted for the timestamp's timezone offset.
fn is_valid_leap_second_boundary(year: u32, month: u32, day: u32, hour: u32, minute: u32, offset_minutes: i32) -> bool {
    let local_minutes = (hour * 60 + minute) as i32;
    let total = local_minutes - offset_minutes;
    let (day_delta, utc_minutes) = if total < 0 {
        (-1i32, total + 1440)
    } else if total >= 1440 {
        (1i32, total - 1440)
    } else {
        (0i32, total)
    };
    if utc_minutes != 23 * 60 + 59 {
        return false;
    }
    let (utc_year, utc_month, utc_day) = match day_delta {
        -1 => {
            if day > 1 {
                (year, month, day - 1)
            } else if month > 1 {
                (year, month - 1, days_in_month(year, month - 1))
            } else if year > 0 {
                (year - 1, 12, 31)
            } else {
                return false;
            }
        }
        1 => {
            let dim = days_in_month(year, month);
            if day < dim {
                (year, month, day + 1)
            } else if month < 12 {
                (year, month + 1, 1)
            } else {
                (year + 1, 1, 1)
            }
        }
        _ => (year, month, day),
    };
    utc_day == days_in_month(utc_year, utc_month)
}

/// Validate a structured JSON metadata value: nesting depth `<= MAX_VALUE_DEPTH` and compact
/// serialized size `<= MAX_VALUE_BYTES`.
pub fn check_json_value(key: &str, value: &Value) -> Result<()> {
    if json_depth(value) > MAX_VALUE_DEPTH {
        return Err(invalid(format!("`{key}` is nested more than {MAX_VALUE_DEPTH} levels deep")));
    }
    if json_len(value) > MAX_VALUE_BYTES {
        return Err(invalid(format!("`{key}` is larger than {} KiB", MAX_VALUE_BYTES / 1024)));
    }
    Ok(())
}

fn parse_digits(bytes: &[u8], start: usize, len: usize) -> Option<u32> {
    let slice = bytes.get(start..start + len)?;
    let mut acc: u32 = 0;
    for &c in slice {
        if !c.is_ascii_digit() {
            return None;
        }
        acc = acc * 10 + u32::from(c - b'0');
    }
    Some(acc)
}

fn days_in_month(year: u32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

fn json_depth(v: &Value) -> usize {
    // Iterative, so a hostile value can't overflow the stack.
    let mut deepest = 0;
    let mut stack = vec![(v, 1usize)];
    while let Some((v, d)) = stack.pop() {
        deepest = deepest.max(d);
        if d > MAX_VALUE_DEPTH {
            break;
        }
        match v {
            Value::Array(a) => stack.extend(a.iter().map(|x| (x, d + 1))),
            Value::Object(m) => stack.extend(m.values().map(|x| (x, d + 1))),
            _ => {}
        }
    }
    deepest
}

fn json_len(v: &impl Serialize) -> usize {
    serde_json::to_vec(v).map_or(usize::MAX, |b| b.len())
}

fn preview(s: &str) -> String {
    s.chars().take(64).collect()
}

fn invalid_timestamp(ts: &str) -> DocError {
    invalid(format!("metadata timestamp `{}` is not a valid RFC 3339 date-time", preview(ts)))
}

fn invalid(msg: String) -> DocError {
    DocError::Invalid(msg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::{AUTHOR, MAX_TEXT_BYTES, Owner};
    use serde_json::json;

    #[test]
    fn typed_values_round_trip_through_json() {
        let mut map = MetadataMap::new();
        map.set(MetadataEntry::new("label", MetadataValue::string("Side panel"))).unwrap();
        map.set(MetadataEntry::new("count", MetadataValue::int(4))).unwrap();
        map.set(MetadataEntry::new("thickness", MetadataValue::float_with_unit(18.5, "mm")).with_category("manufacturing")).unwrap();
        map.set(MetadataEntry::new("ratio", MetadataValue::float(0.75))).unwrap();
        map.set(MetadataEntry::new("edge_banded", MetadataValue::bool(true)).with_read_only(true)).unwrap();
        map.set(MetadataEntry::new("stamped_at", MetadataValue::timestamp("2026-12-01T10:00:00Z"))).unwrap();
        map.set(MetadataEntry::new("woodwork", MetadataValue::json(json!({"role": "board", "cabinet": "Base 1"})))).unwrap();

        let serialized = serde_json::to_value(&map).unwrap();
        // Map key is not duplicated inside each stored entry.
        assert!(serialized["woodwork"].get("key").is_none());
        assert_eq!(serialized["woodwork"]["value"]["type"], "json");
        assert_eq!(serialized["woodwork"]["value"]["value"]["role"], "board");
        assert_eq!(serialized["thickness"]["category"], "manufacturing");
        assert_eq!(serialized["thickness"]["value"]["unit"], "mm");
        assert!(serialized["ratio"]["value"].get("unit").is_none());
        assert_eq!(serialized["edge_banded"]["flags"]["read_only"], true);
        assert!(serialized["label"].get("flags").is_none());

        let round_tripped: MetadataMap = serde_json::from_value(serialized).unwrap();
        assert_eq!(round_tripped, map);
        assert_eq!(round_tripped.get("woodwork").unwrap().key, "woodwork");
        assert_eq!(round_tripped.get("thickness").unwrap().value.unit(), Some("mm"));
        assert_eq!(round_tripped.get("count").unwrap().value.as_i64(), Some(4));
        assert_eq!(round_tripped.get("edge_banded").unwrap().value.as_bool(), Some(true));
        assert_eq!(round_tripped.get("stamped_at").unwrap().value.as_timestamp(), Some("2026-12-01T10:00:00Z"));
        assert_eq!(round_tripped.by_category("manufacturing").count(), 1);
    }

    #[test]
    fn key_category_unit_and_timestamp_validation() {
        for ok_key in ["woodwork", "com.example.tool", "woodwork.role", "cam:feed_rate", "part-number_1", "A0"] {
            assert!(check_key(ok_key).is_ok(), "{ok_key}");
        }
        for bad_key in ["", " ", ".leading", "trailing.", "a..b", "has space", "bad\nkey", "é", "-dash", "_under", ":colon"] {
            assert!(check_key(bad_key).is_err(), "{bad_key:?}");
        }
        assert!(check_key(&"k".repeat(MAX_KEY_BYTES)).is_ok());
        assert!(check_key(&"k".repeat(MAX_KEY_BYTES + 1)).is_err());

        for ok_cat in ["manufacturing", "Sheet Metal", "com.example.woodwork"] {
            assert!(check_category(ok_cat).is_ok(), "{ok_cat}");
        }
        for bad_cat in ["", " leading", "trailing ", "bad\ncat", "bad\u{7}cat"] {
            assert!(check_category(bad_cat).is_err(), "{bad_cat:?}");
        }
        assert!(check_category(&"c".repeat(MAX_CATEGORY_BYTES)).is_ok());
        assert!(check_category(&"c".repeat(MAX_CATEGORY_BYTES + 1)).is_err());

        for ok_unit in ["mm", "in", "deg", "kg/m³"] {
            assert!(check_unit(ok_unit).is_ok(), "{ok_unit}");
        }
        for bad_unit in ["", " mm", "mm ", "mm\n", "mm\u{0}"] {
            assert!(check_unit(bad_unit).is_err(), "{bad_unit:?}");
        }
        assert!(check_unit(&"u".repeat(MAX_UNIT_BYTES + 1)).is_err());

        for ok_ts in [
            "2026-12-01T10:00:00Z",
            "2026-12-01t10:00:00z",
            "2024-02-29T23:59:59+02:30",
            "2026-06-15T00:00:00.123456-07:00",
            "2016-12-31T23:59:60Z",
            "2017-01-01T00:59:60+01:00",
            "2016-12-31T18:59:60-05:00",
        ] {
            assert!(check_timestamp(ok_ts).is_ok(), "{ok_ts}");
        }
        for bad_ts in [
            "",
            "2026-12-01",
            "2025-02-29T00:00:00Z",
            "2026-13-01T00:00:00Z",
            "2026-00-01T00:00:00Z",
            "2026-04-31T00:00:00Z",
            "2026-12-01T24:00:00Z",
            "2026-12-01T10:60:00Z",
            "2026-12-01T10:00:60Z",
            "2026-12-30T23:59:60Z",
            "2026-12-31T23:58:60Z",
            "2016-12-31T23:59:60+01:00",
            "2026-12-01T10:00:61Z",
            "2026-12-01T10:00:00",
            "2026-12-01T10:00:00.Z",
            "2026-12-01T10:00:00+24:00",
            "2026-12-01T10:00:00+00:60",
            "2026-12-01 10:00:00Z",
            "2026-12-01T10:00:00Zextra",
        ] {
            assert!(check_timestamp(bad_ts).is_err(), "{bad_ts:?}");
        }
    }

    #[test]
    fn value_limits_and_hostile_inputs_refuse_without_modifying_map() {
        let mut map = MetadataMap::new();
        assert!(map.set(MetadataEntry::new("keep", MetadataValue::int(1))).unwrap());
        let before = map.clone();

        // Non-finite floats are rejected.
        for bad_float in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(map.set(MetadataEntry::new("f", MetadataValue::float(bad_float))).is_err());
        }
        // Oversized text and control characters are rejected.
        assert!(map.set(MetadataEntry::new("s", MetadataValue::string("x".repeat(MAX_TEXT_BYTES + 1)))).is_err());
        assert!(map.set(MetadataEntry::new("s", MetadataValue::string("a\u{7}b"))).is_err());
        // Deeply nested JSON and oversized JSON are rejected.
        let mut deep = json!({});
        for _ in 0..MAX_VALUE_DEPTH {
            deep = json!({ "a": deep });
        }
        assert!(map.set(MetadataEntry::new("j", MetadataValue::json(deep))).is_err());
        assert!(map.set(MetadataEntry::new("j", MetadataValue::json(json!({"a": "x".repeat(MAX_VALUE_BYTES)})))).is_err());

        assert_eq!(map, before, "refused entries leave the map untouched");
    }

    #[test]
    fn read_only_entries_require_force_to_overwrite_or_remove() {
        let mut map = MetadataMap::new();
        let ro = MetadataEntry::new("woodwork", MetadataValue::string("board")).with_read_only(true);
        assert!(map.set(ro.clone()).unwrap());
        assert!(!map.set(MetadataEntry::new("woodwork", MetadataValue::string("board")).with_read_only(true)).is_ok());
        assert!(map.set(MetadataEntry::new("woodwork", MetadataValue::string("panel"))).is_err());
        assert!(map.remove("woodwork").is_err());
        assert_eq!(map.get("woodwork"), Some(&ro));

        assert!(map.set_force(MetadataEntry::new("woodwork", MetadataValue::string("panel")).with_read_only(true)).unwrap());
        assert_eq!(map.get("woodwork").unwrap().value.as_str(), Some("panel"));
        assert!(map.remove_force("woodwork"));
        assert!(map.is_empty());
    }

    #[test]
    fn map_limits_refuse_growth_but_allow_oversized_file_to_shrink() {
        let mut map = MetadataMap::new();
        for i in 0..MAX_KEYS {
            map.set(MetadataEntry::new(format!("k{i}"), MetadataValue::int(i as i64))).unwrap();
        }
        assert!(map.set(MetadataEntry::new("one_more", MetadataValue::int(0))).is_err());
        assert_eq!(map.len(), MAX_KEYS);

        // Simulate a file written past MAX_KEYS by another tool: deserializes cleanly and can shrink.
        let mut raw = serde_json::Map::new();
        for i in 0..MAX_KEYS + 5 {
            raw.insert(format!("k{i}"), json!({"value": {"type": "int", "value": i}}));
        }
        let mut big: MetadataMap = serde_json::from_value(Value::Object(raw)).unwrap();
        assert_eq!(big.len(), MAX_KEYS + 5);
        assert!(big.remove("k0").unwrap());
        assert!(big.set(MetadataEntry::new("new_key", MetadataValue::int(1))).is_err());
        assert!(big.set(MetadataEntry::new("k1", MetadataValue::int(99))).is_ok());
    }

    #[test]
    fn legacy_metadata_exposes_unified_read_view_and_override_merge() {
        let mut legacy = Metadata::default();
        legacy.set(Owner::Component, AUTHOR, json!("Jane")).unwrap();
        legacy.set(Owner::Component, "com.acme.woodwork", json!({"role": "board", "cabinet": "Base 1"})).unwrap();

        let view = legacy.to_metadata_map();
        assert_eq!(view.get(AUTHOR).unwrap().value, MetadataValue::string("Jane"));
        assert_eq!(view.get("com.acme.woodwork").unwrap().value, MetadataValue::json(json!({"role": "board", "cabinet": "Base 1"})));

        // Unsigned integers above i64::MAX stay exact as Json instead of rounding to f64.
        let big = 9_223_372_036_854_775_809u64;
        assert_eq!(MetadataValue::from_legacy_json(json!(big)), MetadataValue::json(json!(big)));

        let mut override_map = MetadataMap::new();
        override_map.set(MetadataEntry::new(AUTHOR, MetadataValue::string("Bob"))).unwrap();
        override_map.set(MetadataEntry::new("instance_tag", MetadataValue::string("L-01"))).unwrap();

        let merged = override_map.merged_over(&view);
        assert_eq!(merged.get(AUTHOR).unwrap().value, MetadataValue::string("Bob"));
        assert_eq!(merged.get("instance_tag").unwrap().value, MetadataValue::string("L-01"));
        assert_eq!(merged.get("com.acme.woodwork").unwrap().value, MetadataValue::json(json!({"role": "board", "cabinet": "Base 1"})));
    }

    #[test]
    fn document_persists_object_metadata_across_targets_and_skips_empty() {
        let mut doc = crate::Document::new("cabinet");
        doc.metadata.set(Owner::Design, AUTHOR, json!("Jane")).unwrap();

        let comp_id = doc.add_component(Some("Panel"), 0).unwrap();
        doc.components
            .iter_mut()
            .find(|c| c.id == comp_id)
            .unwrap()
            .metadata
            .set(Owner::Component, "com.acme.woodwork", json!({"species": "oak"}))
            .unwrap();
        let occ_id = doc.occurrences.iter().find(|o| o.component == comp_id).unwrap().id;
        doc.occurrences
            .iter_mut()
            .find(|o| o.id == occ_id)
            .unwrap()
            .metadata
            .set(MetadataEntry::new("position", MetadataValue::string("left")))
            .unwrap();

        let sketch_id = doc
            .add_feature(
                crate::FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch: crate::sketch::Sketch::new() },
                Some("Profile"),
            )
            .unwrap();
        doc.feature_mut(sketch_id).unwrap().metadata.set(MetadataEntry::new("source", MetadataValue::string("template"))).unwrap();

        let datum_id = doc
            .add_feature(
                crate::FeatureKind::ConstructionPlane {
                    plane: crate::PlaneRef::Offset {
                        base: Box::new(crate::PlaneRef::Origin { name: "XY".into() }),
                        distance: crate::Expr::new("18"),
                    },
                },
                Some("TopFace"),
            )
            .unwrap();
        doc.feature_mut(datum_id).unwrap().metadata.set(MetadataEntry::new("datum_tag", MetadataValue::string("A"))).unwrap();

        let mut body_meta = MetadataMap::new();
        body_meta.set(MetadataEntry::new("woodwork", MetadataValue::json(json!({"role": "board", "cabinet": "Base 1"})))).unwrap();
        doc.body_metadata.insert("Body1".into(), body_meta);

        let saved = doc.to_json();
        let reopened = crate::format::read(&saved).unwrap();
        assert_eq!(reopened.body_metadata, doc.body_metadata);
        assert_eq!(reopened.feature(sketch_id).unwrap().metadata, doc.feature(sketch_id).unwrap().metadata);
        assert_eq!(reopened.feature(datum_id).unwrap().metadata, doc.feature(datum_id).unwrap().metadata);
        assert_eq!(
            reopened.occurrences.iter().find(|o| o.id == occ_id).unwrap().metadata,
            doc.occurrences.iter().find(|o| o.id == occ_id).unwrap().metadata
        );

        // Unified read view across all targets, including occurrence inheriting component metadata.
        assert_eq!(reopened.object_metadata(&MetadataTarget::Design).unwrap().get(AUTHOR).unwrap().value, MetadataValue::string("Jane"));
        assert_eq!(
            reopened.object_metadata(&MetadataTarget::Component(comp_id)).unwrap().get("com.acme.woodwork").unwrap().value,
            MetadataValue::json(json!({"species": "oak"}))
        );
        let eff = reopened.effective_occurrence_metadata(occ_id).unwrap();
        assert_eq!(eff.get("position").unwrap().value, MetadataValue::string("left"));
        assert_eq!(eff.get("com.acme.woodwork").unwrap().value, MetadataValue::json(json!({"species": "oak"})));
        assert_eq!(
            reopened.object_metadata(&MetadataTarget::Body("Body1".into())).unwrap().get("woodwork").unwrap().value,
            MetadataValue::json(json!({"role": "board", "cabinet": "Base 1"}))
        );
        assert_eq!(
            reopened.object_metadata(&MetadataTarget::Feature(sketch_id)).unwrap().get("source").unwrap().value,
            MetadataValue::string("template")
        );
        assert_eq!(reopened.object_metadata(&MetadataTarget::Feature(datum_id)).unwrap().get("datum_tag").unwrap().value, MetadataValue::string("A"));
        assert!(reopened.object_metadata(&MetadataTarget::Body("Missing".into())).unwrap().is_empty());
        assert!(reopened.object_metadata(&MetadataTarget::Feature(999_999)).is_none());
        assert!(reopened.object_metadata(&MetadataTarget::Occurrence(999_999)).is_none());

        // Empty metadata is omitted on disk.
        let clean = crate::Document::new("clean");
        let clean_json: Value = serde_json::from_str(&clean.to_json()).unwrap();
        assert!(clean_json.get("body_metadata").is_none());
    }

    #[test]
    fn body_rename_preserves_body_metadata_and_object_metadata_edits_skip_eval() {
        let mut before = crate::Document::new("board");
        let comp_id = before.add_component(Some("Panel"), 0).unwrap();
        let occ_id = before.occurrences.iter().find(|o| o.component == comp_id).unwrap().id;
        let feat_id = before
            .add_feature(
                crate::FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch: crate::sketch::Sketch::new() },
                Some("S1"),
            )
            .unwrap();

        let mut after_body = before.clone();
        let mut bm = MetadataMap::new();
        bm.set(MetadataEntry::new("woodwork", MetadataValue::json(json!({"role": "board"})))).unwrap();
        after_body.body_metadata.insert("Body1".into(), bm);
        assert!(after_body.differs_only_in_part_properties(&before));

        // Renaming Body1 -> SidePanel moves its body_metadata entry.
        after_body.rename_body_keys("Body1", "SidePanel");
        assert!(!after_body.body_metadata.contains_key("Body1"));
        assert!(after_body.body_metadata.contains_key("SidePanel"));

        // Occurrence and feature metadata edits also count as part-property-only changes.
        let mut after_occ = before.clone();
        after_occ
            .occurrences
            .iter_mut()
            .find(|o| o.id == occ_id)
            .unwrap()
            .metadata
            .set(MetadataEntry::new("tag", MetadataValue::string("A1")))
            .unwrap();
        assert!(after_occ.differs_only_in_part_properties(&before));

        let mut after_feat = before.clone();
        after_feat.feature_mut(feat_id).unwrap().metadata.set(MetadataEntry::new("note", MetadataValue::string("profile"))).unwrap();
        assert!(after_feat.differs_only_in_part_properties(&before));
    }
}
