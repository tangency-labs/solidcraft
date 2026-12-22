use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

const OUTSIDE_RECORDED_SLOTS: u64 = 1 << 63;
const SPLIT_OUTPUT: u64 = 1 << 51;

/// Persistent identity of a body's definition within a design. Assembly occurrences of the
/// same definition share this id and are distinguished by their occurrence paths.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BodyId {
    pub feature: u64,
    pub output: u64,
}

/// Allocation state shared by the versions of an open design. Authored history still
/// restores the exact document it captured, and a new edit cannot reuse an undone ID.
#[derive(Clone, Debug, Default)]
pub struct BodyIdHistory(Arc<Mutex<RetiredBodyIds>>);

#[derive(Clone, Debug, Default)]
struct RetiredBodyIds {
    next_feature: u64,
    next_output: BTreeMap<u64, u64>,
    split_outputs: BTreeMap<u64, crate::SplitIdentitySlotList>,
    pattern_sources: BTreeMap<u64, Vec<Option<crate::FeatureBodyReference>>>,
}

impl PartialEq for BodyIdHistory {
    fn eq(&self, _other: &Self) -> bool {
        // Reservations have no effect on existing geometry or authored document equality.
        true
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CombineBodyIds {
    pub target: BodyId,
    pub tools: Vec<BodyId>,
}

/// Keep the naming ancestry separate from the geometry and from editable labels.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) struct SplitBodyLabel {
    stem: String,
    ancestors: Vec<SplitLabelStep>,
    name_slot: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
struct SplitLabelStep {
    source: BodyId,
    part: usize,
    source_name_slot: Option<usize>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pattern: bool,
}

impl SplitBodyLabel {
    pub(crate) fn is_pattern_copy(&self) -> bool {
        self.ancestors.last().is_some_and(|step| step.pattern)
    }

    pub(crate) fn for_piece(doc: &crate::Document, source: &crate::ModelBody, part: usize, name_slot: Option<usize>) -> Self {
        let inherited = source.split_label.as_deref().filter(|_| !doc.legacy_split_name_pins.contains(&source.id.feature));
        let mut label = inherited.cloned().unwrap_or_else(|| Self { stem: source.name.clone(), ancestors: Vec::new(), name_slot: None });
        label.ancestors.push(SplitLabelStep { source: source.id, part, source_name_slot: label.name_slot, pattern: false });
        label.name_slot = name_slot;
        label
    }

    pub(crate) fn for_pattern(doc: &crate::Document, source: &crate::ModelBody, index: usize) -> Self {
        let inherited = source.split_label.as_deref().filter(|_| !doc.legacy_split_name_pins.contains(&source.id.feature));
        let mut label = inherited.cloned().unwrap_or_else(|| Self { stem: source.name.clone(), ancestors: Vec::new(), name_slot: None });
        label.ancestors.push(SplitLabelStep { source: source.id, part: index, source_name_slot: label.name_slot, pattern: true });
        label.name_slot = None;
        label
    }

    /// Old files record explicit names separately from the automatically pinned aliases.
    /// Read them from the document so label-only edits do not affect cached geometry.
    fn authored_name(doc: &crate::Document, id: BodyId, slot: Option<usize>) -> Option<&str> {
        let slot = slot?;
        let feature = doc.feature(id.feature)?;
        let name = feature.body_names.get(slot).filter(|name| !name.is_empty())?;
        (feature.requested_body_names.get(slot) == Some(name)).then_some(name.as_str())
    }

    fn resolve<'a>(&'a self, doc: &'a crate::Document, id: BodyId, pinned_name: &'a str) -> Cow<'a, str> {
        use std::fmt::Write as _;
        if let Some(name) = Self::authored_name(doc, id, self.name_slot) {
            return Cow::Borrowed(name);
        }
        let authored = self.ancestors.iter().enumerate().rev().find_map(|(i, step)| {
            doc.body_label_override(step.source).or_else(|| Self::authored_name(doc, step.source, step.source_name_slot)).map(|name| (name, i))
        });
        if authored.is_none()
            && self.ancestors.iter().all(|step| step.pattern)
            && pinned_name.strip_prefix(self.stem.as_str()).is_some_and(|suffix| suffix.starts_with(" ("))
        {
            return Cow::Borrowed(pinned_name);
        }
        let (stem, start) = authored.unwrap_or((&self.stem, 0));
        let mut label = stem.to_owned();
        for (index, SplitLabelStep { part, pattern, .. }) in self.ancestors.iter().enumerate().skip(start) {
            if *pattern {
                let _ = write!(label, " ({part})");
            } else {
                let (output, slot) = self.ancestors.get(index + 1).map_or((id, self.name_slot), |next| (next.source, next.source_name_slot));
                let keeps_name = slot.is_none()
                    && doc
                        .feature(output.feature)
                        .is_some_and(|feature| matches!(feature.kind, crate::FeatureKind::Split { keep_name_at: Some(_), .. }));
                if !keeps_name {
                    let _ = write!(label, "[{part}]");
                }
            }
        }
        Cow::Owned(label)
    }
}

impl crate::ModelBody {
    /// The input body whose visible label this split result inherits.
    pub fn split_parent_id(&self) -> Option<BodyId> {
        self.split_label.as_deref()?.ancestors.last().filter(|step| !step.pattern).map(|step| step.source)
    }

    /// Whether this result descends from a split of this exact body.
    pub fn is_split_descendant_of(&self, id: BodyId) -> bool {
        self.split_label.as_deref().is_some_and(|label| {
            // A pattern copy and its descendants have their own lineage.
            label.ancestors.iter().rev().take_while(|step| !step.pattern).any(|step| step.source == id)
        })
    }
}

/// Split outputs use a separate range and incorporate the identity of the input body. A
/// split that also affects another body cannot renumber these pieces. Keep the range within
/// JSON's exactly representable integer range.
pub(crate) fn split_body_id(feature: u64, source: Option<BodyId>, part: usize, used: &mut std::collections::BTreeSet<u64>) -> BodyId {
    // Explicit Split Body has one input. Its ordinal follows the feature through copies.
    // For a boolean with multiple targets, use FNV-1a on fixed-width little-endian inputs.
    let value = source.map_or(part as u64, |source| {
        [source.feature, source.output, part as u64]
            .into_iter()
            .flat_map(u64::to_le_bytes)
            .fold(0xcbf29ce484222325_u64, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3))
    });
    let mut output = SPLIT_OUTPUT | (value & (SPLIT_OUTPUT - 1));
    while !used.insert(output) {
        output = SPLIT_OUTPUT | ((output + 1) & (SPLIT_OUTPUT - 1));
    }
    BodyId { feature, output }
}

/// The immutable output numbers of a linked feature, in its current source order.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "BodyIdSlotsWire")]
pub struct BodyIdSlots {
    outputs: Vec<u64>,
    next: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_digest: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    source_geometry: Vec<Option<String>>,
}

#[derive(Deserialize)]
struct BodyIdSlotsWire {
    outputs: Vec<u64>,
    next: u64,
    #[serde(default)]
    source_digest: Option<String>,
    #[serde(default)]
    source_geometry: Vec<Option<String>>,
}

impl TryFrom<BodyIdSlotsWire> for BodyIdSlots {
    type Error = &'static str;

    fn try_from(wire: BodyIdSlotsWire) -> Result<Self, Self::Error> {
        let mut used = std::collections::BTreeSet::new();
        if wire.next > OUTSIDE_RECORDED_SLOTS || wire.outputs.iter().any(|&id| !used.insert(id) || id < OUTSIDE_RECORDED_SLOTS && id >= wire.next) {
            return Err("invalid or duplicate linked body output numbers");
        }
        if (!wire.outputs.is_empty() && !wire.source_geometry.is_empty() && wire.source_geometry.len() != wire.outputs.len())
            || wire.source_geometry.iter().flatten().any(|digest| digest.len() != 64 || !digest.bytes().all(|byte| byte.is_ascii_hexdigit()))
        {
            return Err("invalid linked body geometry signatures");
        }
        Ok(Self { outputs: wire.outputs, next: wire.next, source_digest: wire.source_digest, source_geometry: wire.source_geometry })
    }
}

impl crate::Document {
    /// Use the identity snapshot's source fingerprint when there is one. An older design
    /// starts with the link's own change detection until it records its first identity snapshot.
    pub fn body_id_source_needs_match(&self, feature: u64, digest: &str, otherwise: bool) -> bool {
        self.body_id_slots.get(&feature).and_then(|slots| slots.source_digest.as_deref()).map_or(otherwise, |aligned| aligned != digest)
    }

    pub fn set_body_id_source_digest(&mut self, feature: u64, digest: String) {
        self.body_id_slots.entry(feature).or_default().source_digest = Some(digest);
    }

    pub fn body_id_source_geometry(&self, feature: u64) -> &[Option<String>] {
        self.body_id_slots.get(&feature).map_or(&[], |slots| slots.source_geometry.as_slice())
    }

    pub fn set_body_id_source_geometry(&mut self, feature: u64, signatures: Vec<Option<String>>) {
        self.body_id_slots.entry(feature).or_default().source_geometry = signatures;
    }

    /// Whether this feature has body output identities that need a separate saved slot record.
    pub fn has_remapped_body_ids(&self, feature: u64) -> bool {
        self.body_id_slots.get(&feature).is_some_and(|slots| slots.outputs.iter().enumerate().any(|(i, &id)| id != i as u64))
    }

    pub fn body_id_for_output(&self, feature: u64, slot: usize) -> BodyId {
        let output = match self.body_id_slots.get(&feature) {
            Some(slots) if !slots.outputs.is_empty() => slots.outputs.get(slot).copied().unwrap_or(OUTSIDE_RECORDED_SLOTS | slot as u64),
            _ => slot as u64,
        };
        BodyId { feature, output }
    }

    /// Carry identities only for established source matches. A replaced source must not
    /// inherit the id of the body that used to occupy its slot.
    pub fn remap_body_id_outputs(&mut self, feature: u64, old_slot_count: usize, old_slots: &[Option<usize>]) -> crate::Result<()> {
        let previous = self.body_id_slots.get(&feature);
        let history = self.body_id_history.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let next_reserved = history.next_output.get(&feature).copied().unwrap_or_default();
        drop(history);
        let mut next = previous.map_or(next_reserved, |slots| slots.next.max(next_reserved)).max(old_slot_count as u64);
        let mut outputs = Vec::with_capacity(old_slots.len());
        let mut kept = std::collections::BTreeSet::new();
        for &slot in old_slots {
            if let Some(slot) = slot.filter(|&slot| slot < old_slot_count && kept.insert(slot)) {
                outputs.push(self.body_id_for_output(feature, slot).output);
            } else {
                if next >= OUTSIDE_RECORDED_SLOTS {
                    return Err(crate::DocError::Invalid("too many linked body outputs".into()));
                }
                outputs.push(next);
                next += 1;
            }
        }
        self.body_id_slots.insert(feature, BodyIdSlots { outputs, next, source_digest: None, source_geometry: Vec::new() });
        Ok(())
    }

    /// Reserve IDs from the version being left, without changing the historical document.
    pub fn reserve_undone_body_ids(&self, current: &Self) {
        if std::ptr::eq(self, current) {
            return;
        }
        let mut retired = self.body_id_history.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        retired.next_feature = retired.next_feature.max(current.next_id);
        for (&feature, live) in &current.split_body_slots {
            if self.feature(feature).is_some() && self.split_body_slots.get(&feature) != Some(live) {
                retired.split_outputs.entry(feature).or_default().reserve_from(live, self.split_body_slots.get(&feature));
            }
        }
        for (&feature, live) in &current.pattern_body_slots {
            if self.feature(feature).is_some() {
                let slots = retired.pattern_sources.entry(feature).or_default();
                // Slots are append-only. Restoring an older authored prefix must not discard
                // sources that received output IDs on the branch being left.
                for (index, source) in live.iter().enumerate() {
                    if let Some(slot) = slots.get_mut(index) {
                        *slot = source.clone();
                    } else {
                        slots.push(source.clone());
                    }
                }
            }
        }
        for (&feature, live) in &current.body_id_slots {
            if self.feature(feature).is_some() && self.body_id_slots.get(&feature).is_none_or(|slots| slots.next < live.next) {
                let next = retired.next_output.entry(feature).or_default();
                *next = (*next).max(live.next);
            }
        }
    }

    pub(crate) fn next_unused_feature_id(&self) -> u64 {
        let retired = self.body_id_history.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        self.next_id.max(retired.next_feature).max(1)
    }

    /// Persist the reservations in the file's existing counters, leaving the live version
    /// and its undo snapshots intact.
    pub fn save_body_id_reservations(design: &mut Cow<'_, Self>) {
        let retired = design.body_id_history.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
        if retired.next_feature > design.next_id {
            design.to_mut().next_id = retired.next_feature;
        }
        for feature in retired.pattern_sources.keys().copied() {
            if design.feature(feature).is_none() {
                continue;
            }
            let slots = design.pattern_body_source_slots(feature).into_owned();
            if design.pattern_body_slots.get(&feature) != Some(&slots) {
                design.to_mut().pattern_body_slots.insert(feature, slots);
            }
        }
        for (feature, next) in retired.next_output {
            if design.feature(feature).is_some() && design.body_id_slots.get(&feature).is_none_or(|slots| slots.next < next) {
                design.to_mut().body_id_slots.entry(feature).or_default().next = next;
            }
        }
        for (feature, slots) in retired.split_outputs {
            if design.feature(feature).is_some() && !slots.is_empty() {
                let saved = design.split_body_slots.get(&feature).cloned().unwrap_or_default().with_reservations(&slots);
                design.to_mut().split_body_slots.insert(feature, saved);
            }
        }
    }

    /// Direct Pattern source slots, including sources reserved by an undone branch. Reading
    /// them never changes the authored snapshot. No numeric output counter sizes this vector.
    pub(crate) fn pattern_body_source_slots(&self, feature: u64) -> Cow<'_, [Option<crate::FeatureBodyReference>]> {
        let authored = self.pattern_body_slots.get(&feature).map_or(&[][..], Vec::as_slice);
        let retired = self.body_id_history.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(slots) = retired.pattern_sources.get(&feature).filter(|slots| slots.len() > authored.len()) else {
            return Cow::Borrowed(authored);
        };
        let mut slots = slots.clone();
        for (slot, source) in slots.iter_mut().zip(authored) {
            slot.clone_from(source);
        }
        Cow::Owned(slots)
    }

    pub(crate) fn split_identity_slots(&self, feature: u64) -> Cow<'_, crate::SplitIdentitySlotList> {
        let authored = self.split_body_slots.get(&feature).map_or_else(|| Cow::Owned(Default::default()), Cow::Borrowed);
        let retired = self.body_id_history.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        match retired.split_outputs.get(&feature).filter(|slots| !slots.is_empty()) {
            Some(slots) => Cow::Owned(authored.with_reservations(slots)),
            None => authored,
        }
    }

    fn body_label_override(&self, id: BodyId) -> Option<&str> {
        self.body_labels.get(&id.feature).and_then(|labels| labels.get(&id.output)).map(String::as_str)
    }

    /// The body's preferred label before resolving conflicts with the other visible labels.
    pub fn body_label<'a>(&'a self, body: &'a crate::ModelBody) -> Cow<'a, str> {
        if let Some(label) = self.body_label_override(body.id) {
            return Cow::Borrowed(label);
        }
        if self.legacy_split_name_pins.contains(&body.id.feature) {
            return Cow::Borrowed(body.name.as_str());
        }
        body.split_label.as_deref().map_or_else(|| Cow::Borrowed(body.name.as_str()), |label| label.resolve(self, body.id, &body.name))
    }

    /// Unique display labels in the supplied body's order. Explicit labels take priority over
    /// defaults, and automatically numbered split labels keep any existing name available to its
    /// owner. A suffix resolves collisions, including old files with duplicate explicit labels.
    pub fn unique_body_labels<'a>(&'a self, bodies: &'a [crate::ModelBody]) -> Vec<Cow<'a, str>> {
        let mut labels: Vec<_> = bodies.iter().map(|body| self.body_label(body)).collect();
        let mut taken: HashSet<_> = labels.iter().cloned().collect();
        if taken.len() == labels.len() {
            return labels;
        }
        let mut order: Vec<_> = (0..bodies.len()).collect();
        order.sort_by_key(|&index| {
            let body = &bodies[index];
            let priority = if self.body_label_override(body.id).is_some() {
                0
            } else if self.legacy_split_name_pins.contains(&body.id.feature)
                || body.split_label.as_deref().is_none_or(|split| SplitBodyLabel::authored_name(self, body.id, split.name_slot).is_some())
            {
                1
            } else {
                2
            };
            (priority, body.id, index)
        });
        let mut suffixes = HashMap::new();
        for index in order {
            let next = suffixes.entry(labels[index].clone()).or_insert(1);
            if *next == 1 {
                *next = 2;
                continue;
            }
            loop {
                let candidate: Cow<'_, str> = Cow::Owned(format!("{} ({next})", labels[index]));
                *next += 1;
                if taken.insert(candidate.clone()) {
                    labels[index] = candidate;
                    break;
                }
            }
        }
        labels
    }

    pub fn set_body_label(&mut self, id: BodyId, label: String) {
        self.body_labels.entry(id.feature).or_default().insert(id.output, label);
    }
}
