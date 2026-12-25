//! Document-wide classification tags for parameters (#11978).
//!
//! Groups provide hierarchical organization; tags provide cross-cutting classification across
//! groups without altering parameter names, namespaces, expressions, or geometry evaluation.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::document::DesignPart;
use crate::{DocError, Document, Result};

/// Maximum Unicode scalar values allowed in a single tag label.
pub const MAX_TAG_CHARS: usize = 48;
/// Maximum number of tags assigned to a single parameter.
pub const MAX_TAGS_PER_PARAM: usize = 16;
/// Maximum number of distinct tags (case-insensitively) across a single document.
pub const MAX_UNIQUE_TAGS_PER_DOC: usize = 256;

/// Document-wide parameter tags, keyed by parameter name.
///
/// Expressions never read this section. Tags are deduplicated case-insensitively while preserving
/// the document's canonical display casing, and sorted deterministically for stable serialization
/// and equality.
#[derive(Clone, Debug, Default, Eq, Serialize)]
pub struct ParameterTags {
    #[serde(flatten)]
    entries: BTreeMap<String, Vec<String>>,
    #[serde(skip)]
    malformed_entries: usize,
}

impl PartialEq for ParameterTags {
    fn eq(&self, other: &Self) -> bool {
        self.entries == other.entries && self.malformed_entries == other.malformed_entries
    }
}

/// Lenient open-gate decoder for `Document.parameter_tags`: malformed records are counted and
/// dropped so [`Document::validate_parameter_tags`] can emit a load warning while preserving all
/// valid tags and parameters. Live commands enforce strict validation.
pub(crate) fn deserialize_parameter_tags<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<ParameterTags, D::Error> {
    let raw = Value::deserialize(d)?;
    let mut out = ParameterTags::default();
    let Some(obj) = raw.as_object() else {
        if !raw.is_null() {
            out.malformed_entries = 1;
        }
        return Ok(out);
    };
    for (param, value) in obj {
        match value.as_array() {
            Some(items) => {
                let mut list = Vec::new();
                for item in items {
                    match item.as_str() {
                        Some(tag) => list.push(tag.to_string()),
                        None => out.malformed_entries = out.malformed_entries.saturating_add(1),
                    }
                }
                if !list.is_empty() {
                    out.entries.insert(param.clone(), list);
                }
            }
            None if !value.is_null() => {
                out.malformed_entries = out.malformed_entries.saturating_add(1);
            }
            None => {}
        }
    }
    Ok(out)
}

/// Canonicalize a single tag label: trim outer whitespace, collapse internal whitespace runs to a
/// single space, and reject blank labels, control characters, and labels over 48 characters.
pub fn normalize_tag(raw: &str) -> Result<String> {
    if raw.chars().any(char::is_control) {
        return Err(DocError::Invalid("a parameter tag cannot contain control characters".into()));
    }
    let cleaned = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.is_empty() {
        return Err(DocError::Invalid("a parameter tag cannot be empty".into()));
    }
    if cleaned.chars().count() > MAX_TAG_CHARS {
        return Err(DocError::Invalid(format!("a parameter tag allows at most {MAX_TAG_CHARS} characters")));
    }
    Ok(cleaned)
}

fn tag_key(tag: &str) -> String {
    tag.to_lowercase()
}

fn sort_tags(tags: &mut [String]) {
    tags.sort_by(|a, b| tag_key(a).cmp(&tag_key(b)).then_with(|| a.cmp(b)));
}

impl ParameterTags {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn entries(&self) -> &BTreeMap<String, Vec<String>> {
        &self.entries
    }

    pub fn get(&self, name: &str) -> &[String] {
        self.entries.get(name).map_or(&[], Vec::as_slice)
    }

    /// Distinct document tags paired with how many parameters carry each tag, sorted by descending
    /// usage count then case-insensitive alphabetical order.
    pub fn all_tags_with_counts(&self) -> Vec<(String, usize)> {
        let mut counts: BTreeMap<String, (String, usize)> = BTreeMap::new();
        for tags in self.entries.values() {
            for tag in tags {
                let key = tag_key(tag);
                let entry = counts.entry(key).or_insert_with(|| (tag.clone(), 0));
                entry.1 += 1;
            }
        }
        let mut out: Vec<(String, usize)> = counts.into_values().collect();
        out.sort_by(|(ta, ca), (tb, cb)| cb.cmp(ca).then_with(|| tag_key(ta).cmp(&tag_key(tb))).then_with(|| ta.cmp(tb)));
        out
    }

    pub(crate) fn remove_param(&mut self, name: &str) {
        self.entries.remove(name);
    }

    pub fn retain_params(&mut self, names: &BTreeSet<String>) {
        self.entries.retain(|name, _| names.contains(name));
    }

    pub(crate) fn rekey_params<'a>(&mut self, lookup: &dyn Fn(&str) -> Option<&'a str>) {
        if self.entries.is_empty() {
            return;
        }
        let old = std::mem::take(&mut self.entries);
        for (key, tags) in old {
            let new_key = lookup(&key).map_or(key, str::to_owned);
            self.entries.insert(new_key, tags);
        }
    }

    /// Existing display casing per lower-cased tag key across all parameters except `skip_param`.
    fn canonical_cases(&self, skip_param: Option<&str>) -> BTreeMap<String, String> {
        let mut map = BTreeMap::new();
        for (param, tags) in &self.entries {
            if skip_param == Some(param.as_str()) {
                continue;
            }
            for tag in tags {
                map.entry(tag_key(tag)).or_insert_with(|| tag.clone());
            }
        }
        map
    }
}

impl Document {
    /// Set the full tag list for parameter `name` (an empty slice removes all tags on `name`).
    /// Deduplicates case-insensitively, preserves existing document display casing, and enforces
    /// per-parameter and per-document bounds atomically.
    pub fn set_param_tags(&mut self, name: &str, tags: &[String]) -> Result<Vec<String>> {
        let name = name.trim();
        if !self.has_parameter(name) {
            return Err(DocError::Unknown(format!("parameter `{name}`")));
        }
        let all_cases = self.parameter_tags.canonical_cases(None);
        let mut dedup: BTreeMap<String, String> = BTreeMap::new();
        for raw in tags {
            let cleaned = normalize_tag(raw)?;
            let key = tag_key(&cleaned);
            if let std::collections::btree_map::Entry::Vacant(slot) = dedup.entry(key) {
                let display = all_cases.get(slot.key()).cloned().unwrap_or(cleaned);
                slot.insert(display);
            }
        }
        if dedup.len() > MAX_TAGS_PER_PARAM {
            return Err(DocError::Invalid(format!("a parameter allows at most {MAX_TAGS_PER_PARAM} tags")));
        }
        let mut unique: HashSet<String> = self.parameter_tags.canonical_cases(Some(name)).into_keys().collect();
        unique.extend(dedup.keys().cloned());
        if unique.len() > MAX_UNIQUE_TAGS_PER_DOC {
            return Err(DocError::Invalid(format!("a design allows at most {MAX_UNIQUE_TAGS_PER_DOC} unique parameter tags")));
        }
        let mut out: Vec<String> = dedup.into_values().collect();
        sort_tags(&mut out);
        if out.is_empty() {
            self.parameter_tags.entries.remove(name);
        } else {
            self.parameter_tags.entries.insert(name.to_string(), out.clone());
        }
        Ok(out)
    }

    /// Apply a batch of staged per-parameter tag replacements atomically: validates every
    /// parameter's tags individually, preserves existing document display casing, and checks
    /// `MAX_UNIQUE_TAGS_PER_DOC` once against the completed tag map so imports do not depend on
    /// row order.
    pub(crate) fn apply_staged_param_tags(&mut self, staged: &BTreeMap<String, Vec<String>>) -> Result<()> {
        if staged.is_empty() {
            return Ok(());
        }
        let mut canonical_cases = self.parameter_tags.canonical_cases(None);
        let mut next_entries = self.parameter_tags.entries.clone();
        for (raw_name, raw_tags) in staged {
            let name = raw_name.trim();
            if !self.has_parameter(name) {
                return Err(DocError::Unknown(format!("parameter `{name}`")));
            }
            let mut dedup: BTreeMap<String, String> = BTreeMap::new();
            for raw in raw_tags {
                let cleaned = normalize_tag(raw)?;
                let key = tag_key(&cleaned);
                if let std::collections::btree_map::Entry::Vacant(slot) = dedup.entry(key) {
                    let display = canonical_cases.entry(slot.key().clone()).or_insert(cleaned).clone();
                    slot.insert(display);
                }
            }
            if dedup.len() > MAX_TAGS_PER_PARAM {
                return Err(DocError::Invalid(format!("a parameter allows at most {MAX_TAGS_PER_PARAM} tags")));
            }
            let mut out: Vec<String> = dedup.into_values().collect();
            sort_tags(&mut out);
            if out.is_empty() {
                next_entries.remove(name);
            } else {
                next_entries.insert(name.to_string(), out);
            }
        }
        let mut unique: HashSet<String> = HashSet::new();
        for tags in next_entries.values() {
            for tag in tags {
                unique.insert(tag_key(tag));
            }
        }
        if unique.len() > MAX_UNIQUE_TAGS_PER_DOC {
            return Err(DocError::Invalid(format!("a design allows at most {MAX_UNIQUE_TAGS_PER_DOC} unique parameter tags")));
        }
        self.parameter_tags.entries = next_entries;
        Ok(())
    }

    /// Rename `old_tag` to `new_tag` across every tagged parameter in the document. If `new_tag`
    /// already exists (case-insensitively), the two tags merge cleanly without duplicates and use
    /// `new_tag`'s display casing. Returns `(canonical_new_tag, updated_parameter_count)`.
    pub fn rename_param_tag(&mut self, old_tag: &str, new_tag: &str) -> Result<(String, usize)> {
        let old_clean = normalize_tag(old_tag)?;
        let new_clean = normalize_tag(new_tag)?;
        let old_key = tag_key(&old_clean);
        let new_key = tag_key(&new_clean);
        let mut updated = 0usize;
        let has_old = self.parameter_tags.entries.values().any(|list| list.iter().any(|t| tag_key(t) == old_key));
        if !has_old {
            return Err(DocError::Unknown(format!("parameter tag `{old_clean}`")));
        }
        for list in self.parameter_tags.entries.values_mut() {
            let mut touched = false;
            let mut merged: BTreeMap<String, String> = BTreeMap::new();
            for tag in list.iter() {
                let key = tag_key(tag);
                if key == old_key {
                    touched = true;
                    merged.insert(new_key.clone(), new_clean.clone());
                } else if key == new_key {
                    if tag != &new_clean {
                        touched = true;
                    }
                    merged.insert(new_key.clone(), new_clean.clone());
                } else {
                    merged.entry(key).or_insert_with(|| tag.clone());
                }
            }
            if touched {
                let mut next: Vec<String> = merged.into_values().collect();
                sort_tags(&mut next);
                *list = next;
                updated += 1;
            }
        }
        Ok((new_clean, updated))
    }

    /// Delete `tag` (matched case-insensitively) from every parameter in the document.
    /// Returns the number of parameters that had `tag` removed.
    pub fn delete_param_tag(&mut self, tag: &str) -> Result<usize> {
        let clean = normalize_tag(tag)?;
        let key = tag_key(&clean);
        let mut removed_from = 0usize;
        for list in self.parameter_tags.entries.values_mut() {
            let before = list.len();
            list.retain(|t| tag_key(t) != key);
            if list.len() != before {
                removed_from += 1;
            }
        }
        self.parameter_tags.entries.retain(|_, list| !list.is_empty());
        if removed_from == 0 {
            return Err(DocError::Unknown(format!("parameter tag `{clean}`")));
        }
        Ok(removed_from)
    }

    /// Repair saved parameter tags on load so malformed, orphaned, or oversized tag metadata never
    /// prevents a design from opening. Any repair is recorded in `load_warnings`.
    pub(crate) fn validate_parameter_tags(&mut self) {
        let malformed = std::mem::take(&mut self.parameter_tags.malformed_entries);
        let valid_names: HashSet<String> = self
            .params
            .iter()
            .map(|p| p.name.clone())
            .chain(self.text_params.iter().map(|p| p.name.clone()))
            .chain(self.features.iter().flat_map(|f| f.param_names.iter().take(f.kind.inputs().len()).cloned()))
            .chain(self.driven_params().into_iter().map(|d| d.name))
            .collect();

        let original = std::mem::take(&mut self.parameter_tags.entries);
        let mut canonical_cases: BTreeMap<String, String> = BTreeMap::new();
        let mut repaired = BTreeMap::<String, Vec<String>>::new();
        let mut dropped_params = 0usize;
        let mut dropped_tags = malformed;

        for (param, raw_tags) in original {
            if !valid_names.contains(&param) {
                dropped_params += 1;
                continue;
            }
            let mut dedup: BTreeMap<String, String> = BTreeMap::new();
            for raw in raw_tags {
                let Ok(cleaned) = normalize_tag(&raw) else {
                    dropped_tags += 1;
                    continue;
                };
                let key = tag_key(&cleaned);
                if dedup.contains_key(&key) {
                    dropped_tags += 1;
                    continue;
                }
                if dedup.len() >= MAX_TAGS_PER_PARAM {
                    dropped_tags += 1;
                    continue;
                }
                if !canonical_cases.contains_key(&key) && canonical_cases.len() >= MAX_UNIQUE_TAGS_PER_DOC {
                    dropped_tags += 1;
                    continue;
                }
                let display = canonical_cases.entry(key.clone()).or_insert(cleaned).clone();
                dedup.insert(key, display);
            }
            if !dedup.is_empty() {
                let mut list: Vec<String> = dedup.into_values().collect();
                sort_tags(&mut list);
                repaired.insert(param, list);
            }
        }

        self.parameter_tags.entries = repaired;
        if dropped_params > 0 || dropped_tags > 0 {
            let mut details = Vec::new();
            if dropped_params > 0 {
                let noun = if dropped_params == 1 { "missing parameter entry" } else { "missing parameter entries" };
                details.push(format!("dropped {dropped_params} {noun}"));
            }
            if dropped_tags > 0 {
                let noun = if dropped_tags == 1 { "invalid tag" } else { "invalid tags" };
                details.push(format!("dropped {dropped_tags} {noun}"));
            }
            self.load_warnings.push(format!("Parameter tags: {}", details.join("; ")));
        }
    }

    /// Tag edits never affect evaluated expressions or geometry.
    pub fn differs_only_in_parameter_tags(&self, previous: &Document) -> bool {
        self.parameter_tags != previous.parameter_tags && self.same_apart_from(previous, &[DesignPart::ParameterTags])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parameter_tags_normalize_dedup_case_insensitively_and_preserve_document_casing() {
        let mut doc = Document::new("tags");
        doc.add_user_param("width", "25 mm", Some("mm"), None).unwrap();
        doc.add_user_param("height", "12 mm", Some("mm"), None).unwrap();

        let saved = doc.set_param_tags("width", &["  Mechanical  ".into(), "Critical".into(), "critical".into(), "Print  Ready".into()]).unwrap();
        assert_eq!(saved, vec!["Critical", "Mechanical", "Print Ready"]);

        // Assigning lowercase `critical` to another parameter reuses existing document casing `Critical`.
        let second = doc.set_param_tags("height", &["critical".into(), "Electrical".into()]).unwrap();
        assert_eq!(second, vec!["Critical", "Electrical"]);

        assert_eq!(
            doc.parameter_tags.all_tags_with_counts(),
            vec![("Critical".into(), 2), ("Electrical".into(), 1), ("Mechanical".into(), 1), ("Print Ready".into(), 1)]
        );

        // Renaming merges cleanly when target casing/key already exists.
        let (canonical, count) = doc.rename_param_tag("mechanical", "CRITICAL").unwrap();
        assert_eq!(canonical, "CRITICAL");
        assert_eq!(count, 2);
        assert_eq!(doc.parameter_tags.get("width"), &["CRITICAL", "Print Ready"]);
        assert_eq!(doc.parameter_tags.get("height"), &["CRITICAL", "Electrical"]);

        // Deleting removes across all parameters without touching values.
        let removed = doc.delete_param_tag("critical").unwrap();
        assert_eq!(removed, 2);
        assert_eq!(doc.parameter_tags.get("width"), &["Print Ready"]);
        assert_eq!(doc.param("width").unwrap().expr, "25 mm");
    }

    #[test]
    fn parameter_tags_enforce_bounds_and_reject_control_or_empty_inputs() {
        let mut doc = Document::new("bounds");
        doc.add_user_param("w", "10 mm", Some("mm"), None).unwrap();

        assert!(doc.set_param_tags("w", &["".into()]).is_err());
        assert!(doc.set_param_tags("w", &["   ".into()]).is_err());
        assert!(doc.set_param_tags("w", &["bad\ntag".into()]).is_err());
        assert!(doc.set_param_tags("w", &["a".repeat(MAX_TAG_CHARS + 1)]).is_err());
        assert!(doc.set_param_tags("missing", &["Critical".into()]).is_err());

        let too_many: Vec<String> = (0..=MAX_TAGS_PER_PARAM).map(|i| format!("t{i}")).collect();
        assert!(doc.set_param_tags("w", &too_many).is_err());
        assert!(doc.parameter_tags.is_empty());

        // Unicode tags work up to MAX_TAG_CHARS Unicode scalars.
        let unicode = "重要-公差";
        let ok = doc.set_param_tags("w", &[unicode.into()]).unwrap();
        assert_eq!(ok, vec![unicode]);
    }

    #[test]
    fn parameter_tags_survive_renames_deletes_and_lenient_load_repair() {
        let mut doc = Document::new("lifecycle");
        let servo = doc.create_parameter_group("servo", None, true).unwrap().id;
        doc.add_user_param("servo.width", "25 mm", Some("mm"), None).unwrap();
        doc.add_user_param("label", "REV-A", Some("text"), None).unwrap();
        doc.set_param_tags("servo.width", &["Critical".into(), "Mechanical".into()]).unwrap();
        doc.set_param_tags("label", &["Printable".into()]).unwrap();

        // Single rename and namespace rename re-key tags atomically.
        doc.rename_param("label", "part_label").unwrap();
        assert!(doc.parameter_tags.get("label").is_empty());
        assert_eq!(doc.parameter_tags.get("part_label"), &["Printable"]);

        doc.rename_user_parameter_group(servo, "actuator").unwrap();
        assert!(doc.parameter_tags.get("servo.width").is_empty());
        assert_eq!(doc.parameter_tags.get("actuator.width"), &["Critical", "Mechanical"]);

        // Differs-only check isolates tag edits from geometry and render equality.
        let before = doc.clone();
        doc.set_param_tags("actuator.width", &["Critical".into()]).unwrap();
        assert!(doc.differs_only_in_parameter_tags(&before));
        assert!(!doc.same_apart_from(&before, &[]));
        assert!(!doc.same_apart_from(&before, &[DesignPart::Render]));
        assert!(doc.same_apart_from(&before, &[DesignPart::ParameterTags]));

        // Deleting parameters drops their tags cleanly.
        doc.remove_param("part_label").unwrap();
        assert!(doc.parameter_tags.get("part_label").is_empty());

        // Malformed saved JSON opens cleanly with a load warning and preserves valid tags.
        let mut raw: Value = serde_json::from_str(&doc.to_json()).unwrap();
        raw["parameter_tags"] = serde_json::json!({
            "actuator.width": ["Critical", 42, "", "critical"],
            "ghost_param": ["Mechanical"]
        });
        let reopened = Document::from_json(&raw.to_string()).unwrap();
        assert_eq!(reopened.parameter_tags.get("actuator.width"), &["Critical"]);
        assert!(reopened.parameter_tags.get("ghost_param").is_empty());
        assert!(reopened.load_warnings.iter().any(|w| w.contains("Parameter tags:")));
    }

    #[test]
    fn driven_dimension_tags_sync_on_rename_clear_and_sketch_delete() {
        let mut doc = Document::new("driven-tags");
        let mut sk = solidcraft_sketch::Sketch::new();
        let a = cad_values::Vec2::new(0.0, 0.0);
        let b = cad_values::Vec2::new(10.0, 0.0);
        let p0 = sk.add_point(a, None).unwrap();
        let p1 = sk.add_point(b, None).unwrap();
        let line = sk.add_line(a, b, Some(p0), Some(p1), None).unwrap();
        let cid = sk.add_constraint(solidcraft_sketch::ConstraintKind::Length { l: line, value: 10.0 }, None).unwrap();
        let c = sk.constraints.iter_mut().find(|c| c.id == cid).unwrap();
        c.driven = true;
        c.driven_param = Some("diag".into());
        let sk_id = doc.add_feature(crate::FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
        doc.set_param_tags("diag", &["Critical".into()]).unwrap();
        assert_eq!(doc.parameter_tags.get("diag"), &["Critical"]);

        // OD-01: Replacing driven param name rekeys its tags atomically.
        doc.set_driven_dimension_param(sk_id, &cid, Some("measured")).unwrap();
        assert!(doc.parameter_tags.get("diag").is_empty());
        assert_eq!(doc.parameter_tags.get("measured"), &["Critical"]);

        // OD-01: Clearing driven param name removes its tags so reuse cannot inherit them.
        doc.set_driven_dimension_param(sk_id, &cid, None).unwrap();
        assert!(doc.parameter_tags.get("measured").is_empty());

        // M-01: Deleting a single driven dimension constraint (pruned via prune_model_params)
        // removes its tags without disturbing surviving parameter tags.
        doc.add_user_param("keep_param", "8 mm", Some("mm"), None).unwrap();
        doc.set_param_tags("keep_param", &["Mechanical".into()]).unwrap();
        doc.set_driven_dimension_param(sk_id, &cid, Some("span_ref")).unwrap();
        doc.set_param_tags("span_ref", &["Reference".into()]).unwrap();
        if let Some(crate::FeatureKind::Sketch { sketch, .. }) = doc.features.iter_mut().find(|f| f.id == sk_id).map(|f| &mut f.kind) {
            sketch.constraints.retain(|c| c.id != cid);
        }
        doc.prune_model_params();
        assert!(doc.parameter_tags.get("span_ref").is_empty());
        assert_eq!(doc.parameter_tags.get("keep_param"), &["Mechanical"]);

        // Re-adding a driven constraint and deleting the whole sketch also clears its tags.
        let mut readded = false;
        if let Some(crate::FeatureKind::Sketch { sketch, .. }) = doc.features.iter_mut().find(|f| f.id == sk_id).map(|f| &mut f.kind) {
            let id = sketch.add_constraint(solidcraft_sketch::ConstraintKind::Length { l: line, value: 10.0 }, None).unwrap();
            let c = sketch.constraints.iter_mut().find(|c| c.id == id).unwrap();
            c.driven = true;
            c.driven_param = Some("span_ref".into());
            readded = true;
        }
        assert!(readded);
        doc.set_param_tags("span_ref", &["Reference".into()]).unwrap();
        doc.delete_feature(sk_id).unwrap();
        assert!(doc.parameter_tags.get("span_ref").is_empty());
        doc.add_user_param("span_ref", "5 mm", Some("mm"), None).unwrap();
        assert!(doc.parameter_tags.get("span_ref").is_empty());
    }

    #[test]
    fn replacing_sole_owner_tag_preserves_display_casing_and_respects_document_cap() {
        let mut doc = Document::new("casing-and-cap");
        doc.add_user_param("width", "25 mm", Some("mm"), None).unwrap();
        doc.set_param_tags("width", &["Critical".into()]).unwrap();

        // Replacing tags on the sole carrier of `Critical` still preserves existing display casing.
        let saved = doc.set_param_tags("width", &["critical".into(), "Mechanical".into()]).unwrap();
        assert_eq!(saved, vec!["Critical", "Mechanical"]);
        assert_eq!(doc.parameter_tags.get("width"), &["Critical", "Mechanical"]);

        // Fill document to MAX_UNIQUE_TAGS_PER_DOC (16 params x 16 unique tags = 256).
        let mut cap_doc = Document::new("cap");
        for i in 0..16 {
            let pname = format!("p{i}");
            cap_doc.add_user_param(&pname, "1 mm", Some("mm"), None).unwrap();
            let tags: Vec<String> = (0..MAX_TAGS_PER_PARAM).map(|j| format!("Tag_{i}_{j}")).collect();
            cap_doc.set_param_tags(&pname, &tags).unwrap();
        }
        assert_eq!(cap_doc.parameter_tags.all_tags_with_counts().len(), MAX_UNIQUE_TAGS_PER_DOC);

        // Replacing p0's own 16 tags with 16 brand-new tags remains valid at the 256-tag cap.
        let replacement: Vec<String> = (0..MAX_TAGS_PER_PARAM).map(|j| format!("Fresh_{j}")).collect();
        cap_doc.set_param_tags("p0", &replacement).unwrap();
        assert_eq!(cap_doc.parameter_tags.all_tags_with_counts().len(), MAX_UNIQUE_TAGS_PER_DOC);

        // Adding a 257th unique tag on another parameter is still rejected atomically.
        cap_doc.add_user_param("extra", "1 mm", Some("mm"), None).unwrap();
        assert!(cap_doc.set_param_tags("extra", &["OverflowTag".into()]).is_err());
        assert!(cap_doc.parameter_tags.get("extra").is_empty());
    }
}
