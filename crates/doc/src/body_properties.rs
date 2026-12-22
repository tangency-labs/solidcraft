//! Identity-bound document properties and their projection into older name-based readers.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::appearance::{FaceLook, Look};
use crate::config::{Column, ConfigFaceTarget};
use crate::{BodyId, BrowserEntry, Document, Mat, Model, ModelBody, ModelState, Visibility};

/// Authored body properties. The ordinary document fields are a compatibility view for
/// command and rendering code. A temporarily absent body's data stays in this record.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BodyProperties {
    bound: bool,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    bodies: BTreeMap<u64, BTreeMap<u64, BodyPropertyEntry>>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    projected_aliases: BTreeMap<String, BodyId>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    unresolved: BTreeMap<String, BodyPropertyValues>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    columns: Vec<Option<BodyColumn>>,
}

/// Identity records owned by the view, so view edits share the unchanged model document.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BodyViewProperties {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    bodies: Vec<BodyVisibility>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    unresolved: BTreeMap<String, VisibilityValues>,
}

impl BodyViewProperties {
    pub fn is_empty(&self) -> bool {
        self.bodies.is_empty() && self.unresolved.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct BodyPropertyEntry {
    alias: String,
    values: BodyPropertyValues,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct BodyPropertyValues {
    #[serde(skip_serializing_if = "Option::is_none")]
    material: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    look: Option<Look>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    faces: Vec<FaceLook>,
    #[serde(skip_serializing_if = "Option::is_none")]
    plastic: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    offset: Option<Mat>,
    #[serde(skip_serializing_if = "Option::is_none")]
    component: Option<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    browser: Vec<BrowserPosition>,
}

pub(crate) enum ConfiguredBodyProperty<'a> {
    Material(Option<String>),
    Appearance(Option<Look>),
    FaceAppearance(&'a ConfigFaceTarget, Option<Look>),
}

/// The component assignments that can affect the geometry in a saved or retained state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct BodyComponentRecords {
    pub(crate) names: BTreeMap<String, u64>,
    pub(crate) active: BTreeMap<BodyId, Option<u64>>,
    pub(crate) dormant: BTreeMap<BodyId, u64>,
}

impl BodyComponentRecords {
    pub(crate) fn component(&self, body: &ModelBody) -> Option<u64> {
        self.active
            .get(&body.id)
            .copied()
            .unwrap_or_else(|| self.names.get(body.definition_name()).copied().or_else(|| self.dormant.get(&body.id).copied()))
    }
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
enum BrowserLocation {
    Group(crate::ids::ObjectId),
    Order(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct BrowserPosition {
    location: BrowserLocation,
    index: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct BodyColumn {
    id: Option<BodyId>,
    alias: String,
    available: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct VisibilityValues {
    hidden: bool,
    locked: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    opacity: Option<u8>,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
struct PlacedBody {
    id: BodyId,
    path: Vec<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct BodyVisibility {
    target: PlacedBody,
    alias: String,
    values: VisibilityValues,
    #[serde(default)]
    projected: bool,
}

impl BodyProperties {
    /// An owner already consumed by a later feature can still be evaluated at its own step.
    fn dormant_body(&self, id: BodyId) -> Option<&BodyPropertyValues> {
        let entry = self.body(id)?;
        (self.projected_aliases.get(&entry.alias) != Some(&id)).then_some(&entry.values)
    }

    pub(crate) fn dormant_body_offset(&self, id: BodyId) -> Option<&Mat> {
        self.dormant_body(id)?.offset.as_ref()
    }

    pub(crate) fn dormant_body_component(&self, id: BodyId) -> Option<u64> {
        self.dormant_body(id)?.component
    }

    pub fn is_empty(&self) -> bool {
        self.bodies.is_empty() && self.unresolved.is_empty() && self.columns.iter().all(Option::is_none)
    }

    fn body(&self, id: BodyId) -> Option<&BodyPropertyEntry> {
        self.bodies.get(&id.feature)?.get(&id.output)
    }

    fn body_mut(&mut self, id: BodyId, alias: &str) -> &mut BodyPropertyEntry {
        self.bodies
            .entry(id.feature)
            .or_default()
            .entry(id.output)
            .or_insert_with(|| BodyPropertyEntry { alias: alias.to_owned(), values: BodyPropertyValues::default() })
    }

    fn bodies(&self) -> impl Iterator<Item = (BodyId, &BodyPropertyEntry)> {
        self.bodies.iter().flat_map(|(&feature, outputs)| outputs.iter().map(move |(&output, entry)| (BodyId { feature, output }, entry)))
    }

    fn projected(&self) -> BTreeMap<String, BodyPropertyValues> {
        self.projected_aliases.iter().filter_map(|(alias, &id)| self.body(id).map(|entry| (alias.clone(), entry.values.clone()))).collect()
    }

    /// A certified split creates fresh identities even for the piece keeping the input's
    /// alias. Seed each new piece once; an existing record also preserves an explicit clear.
    fn inherit_split_looks(&mut self, state: &ModelState) {
        for body in &state.bodies {
            if self.body(body.id).is_some() {
                continue;
            }
            let Some(parent) = body.split_parent_id().and_then(|id| self.body(id)) else { continue };
            let values = BodyPropertyValues { material: parent.values.material.clone(), look: parent.values.look.clone(), ..Default::default() };
            if values != BodyPropertyValues::default() {
                self.body_mut(body.id, body.definition_name()).values = values;
            }
        }
    }

    pub(crate) fn same_outside_browser(&self, other: &Self) -> bool {
        let without_browser = |properties: &Self| {
            let mut props = properties.clone();
            for entry in props.bodies.values_mut().flat_map(|outputs| outputs.values_mut()) {
                entry.values.browser.clear();
            }
            for values in props.unresolved.values_mut() {
                values.browser.clear();
            }
            props.bodies.retain(|_, outputs| {
                outputs.retain(|_, entry| entry.values != BodyPropertyValues::default());
                !outputs.is_empty()
            });
            props.unresolved.retain(|_, values| values != &BodyPropertyValues::default());
            props.projected_aliases.retain(|_, id| props.bodies.get(&id.feature).is_some_and(|outputs| outputs.contains_key(&id.output)));
            props.bound = !props.is_empty();
            props
        };
        self == other || without_browser(self) == without_browser(other)
    }
}

fn column_body(column: &Column) -> Option<&str> {
    match column {
        Column::Material(name) | Column::Appearance(name) => Some(name),
        Column::FaceAppearance(target) => Some(&target.body),
        _ => None,
    }
}

fn set_column_body(column: &mut Column, binding: &BodyColumn) {
    match column {
        Column::Material(name) | Column::Appearance(name) => name.clone_from(&binding.alias),
        Column::FaceAppearance(target) if target.body_id.is_none() => {
            target.body.clone_from(&binding.alias);
            target.body_id = binding.id;
        }
        _ => {}
    }
}

impl BodyPropertyValues {
    fn capture(doc: &Document) -> BTreeMap<String, Self> {
        let mut values: BTreeMap<String, Self> = BTreeMap::new();
        for (name, value) in &doc.materials {
            values.entry(name.clone()).or_default().material = Some(value.clone());
        }
        for (name, value) in &doc.appearances.bodies {
            values.entry(name.clone()).or_default().look = Some(value.clone());
        }
        for face in &doc.appearances.faces {
            let mut value = face.clone();
            value.body.clear();
            values.entry(face.body.clone()).or_default().faces.push(value);
        }
        for (name, value) in &doc.plastic.assigned {
            values.entry(name.clone()).or_default().plastic = Some(value.clone());
        }
        for (name, value) in &doc.body_offsets {
            values.entry(name.clone()).or_default().offset = Some(*value);
        }
        for (name, value) in &doc.body_components {
            values.entry(name.clone()).or_default().component = Some(*value);
        }
        for group in doc.browser_groups.iter().filter(|group| group.folder == "bodies") {
            for (index, item) in group.items.iter().enumerate() {
                if let Some(name) = item.as_item() {
                    values.entry(name.to_owned()).or_default().browser.push(BrowserPosition { location: BrowserLocation::Group(group.id), index });
                }
            }
        }
        for (key, order) in doc.browser_order.iter().filter(|(key, _)| key.ends_with("/bodies")) {
            for (index, item) in order.iter().enumerate() {
                if let Some(name) = item.as_item() {
                    values.entry(name.to_owned()).or_default().browser.push(BrowserPosition { location: BrowserLocation::Order(key.clone()), index });
                }
            }
        }
        values
    }

    fn apply_delta(&mut self, before: &Self, after: &Self) {
        macro_rules! field {
            ($($name:ident),* $(,)?) => {$({ if before.$name != after.$name { self.$name = after.$name.clone(); } })*};
        }
        field!(material, look, faces, plastic, offset, component, browser);
    }

    fn without_recorded_configuration_writes(&self, before: &Self, prior: Option<&Self>, recorded: &Self) -> Self {
        let empty = Self::default();
        let prior = prior.unwrap_or(&empty);
        let mut values = self.clone();
        if recorded.material != prior.material {
            values.material.clone_from(&before.material);
        }
        if recorded.look != prior.look {
            values.look.clone_from(&before.look);
        }
        if recorded.faces != prior.faces {
            values.faces.clone_from(&before.faces);
        }
        values
    }
}

fn unique_keys<N: Ord + Clone, K: Eq>(items: impl IntoIterator<Item = (N, K)>) -> BTreeMap<N, K> {
    let mut names = BTreeMap::new();
    let mut ambiguous = BTreeSet::new();
    for (name, id) in items {
        if names.get(&name).is_some_and(|present| present != &id) {
            ambiguous.insert(name.clone());
        }
        names.insert(name, id);
    }
    names.retain(|name, _| !ambiguous.contains(name));
    names
}

fn definition_names(state: &ModelState) -> BTreeMap<String, BodyId> {
    unique_keys(state.bodies.iter().filter(|body| body.id.feature != 0).map(|body| (body.definition_name().to_owned(), body.id)))
}

fn resolve_legacy_name(doc: &Document, name: &str, names: &BTreeMap<String, BodyId>) -> Option<BodyId> {
    // Two authored producers in one history may have used the same spelling in turn. Old
    // properties contain no event or slot to distinguish which authoring action was intended.
    let producers = doc.features.iter().filter(|feature| feature.body_names.iter().any(|alias| alias == name)).take(2).count();
    (producers < 2).then(|| names.get(name).copied()).flatten()
}

impl Document {
    /// Keep identity metadata for the retained history of an extracted part. A
    /// consumed body may return in that history, so filter by producer, not live names.
    pub fn scope_extracted_body_metadata(&mut self, legacy_aliases: &BTreeSet<String>) {
        let kept: BTreeSet<_> = self.features.iter().map(|feature| feature.id).collect();
        self.body_ids.retain(|id| kept.contains(&id.feature));
        self.body_id_slots.retain(|id, _| kept.contains(id));
        self.body_labels.retain(|id, _| kept.contains(id));
        self.feature_body_ids.retain(|id, _| kept.contains(id));
        self.split_body_slots.retain(|id, _| kept.contains(id));
        self.pattern_body_slots.retain(|id, _| kept.contains(id));
        self.blend_body_ids.retain(|id, _| kept.contains(id));
        self.combine_body_ids.retain(|id, _| kept.contains(id));
        self.legacy_split_name_pins.retain(|id| kept.contains(id));

        let properties = &mut self.body_properties;
        properties.bodies.retain(|id, _| kept.contains(id));
        properties.projected_aliases.retain(|_, id| kept.contains(&id.feature));
        properties.unresolved.retain(|alias, _| legacy_aliases.contains(alias));
        properties.columns.clear();
        if properties.is_empty() {
            properties.bound = false;
        }
    }

    /// Migrate body-level presentation from a legacy link's explicit metadata layout.
    /// Callers establish the old/new correspondence separately from identity matching.
    /// Existing destinations, topology assignments and placement data are never overwritten.
    pub fn copy_link_body_properties(&mut self, copies: &[(BodyId, BodyId)]) {
        for &(source, target) in copies {
            if source == target || self.body_properties.body(target).is_some() {
                continue;
            }
            if let Some(entry) = self.body_properties.body(source).cloned() {
                self.body_properties.body_mut(target, &entry.alias).values =
                    BodyPropertyValues { material: entry.values.material, look: entry.values.look, ..Default::default() };
            }
            if let Some(label) = self.body_labels.get(&source.feature).and_then(|labels| labels.get(&source.output)).cloned() {
                self.body_labels.entry(target.feature).or_default().entry(target.output).or_insert(label);
            }
        }
    }

    /// Read a copy seed through its saved identity, including a consumed seed. A live
    /// projection takes precedence so a command's current material edit is visible.
    pub(crate) fn body_id_material_entry(&self, id: BodyId) -> Option<(&str, &str)> {
        let entry = self.body_properties.body(id)?;
        if self.body_properties.projected_aliases.get(&entry.alias) == Some(&id) {
            self.materials.get_key_value(&entry.alias).map(|(key, value)| (key.as_str(), value.as_str()))
        } else {
            entry.values.material.as_deref().map(|material| (entry.alias.as_str(), material))
        }
    }

    pub(crate) fn rename_body_property_aliases(&mut self, renames: &std::collections::HashMap<&str, &str>) {
        let aliases = &mut self.body_properties.projected_aliases;
        if aliases.keys().any(|name| renames.contains_key(name.as_str())) {
            *aliases = std::mem::take(aliases)
                .into_iter()
                .map(|(name, id)| (renames.get(name.as_str()).map_or(name.clone(), |alias| (*alias).to_owned()), id))
                .collect();
        }
        for entry in self.body_properties.bodies.values_mut().flat_map(|outputs| outputs.values_mut()) {
            if let Some(alias) = renames.get(entry.alias.as_str()) {
                entry.alias = (*alias).to_owned();
            }
        }
        for binding in self.body_properties.columns.iter_mut().flatten() {
            if let Some(alias) = renames.get(binding.alias.as_str()) {
                binding.alias = (*alias).to_owned();
            }
        }
    }

    /// Avoid detaching the session's shared document in a command that carries no body
    /// attributes. History, save and background builds may keep the full document shared.
    pub fn has_body_scoped_properties(&self) -> bool {
        !self.body_properties.is_empty()
            || !self.materials.is_empty()
            || !self.appearances.bodies.is_empty()
            || !self.appearances.faces.is_empty()
            || !self.plastic.assigned.is_empty()
            || !self.body_offsets.is_empty()
            || !self.body_components.is_empty()
            || self.configs.columns.iter().any(|column| column_body(column).is_some())
            || self.browser_groups.iter().any(|group| group.folder == "bodies" && group.items.iter().any(|entry| entry.as_item().is_some()))
            || self.browser_order.iter().any(|(key, order)| key.ends_with("/bodies") && order.iter().any(|entry| entry.as_item().is_some()))
    }

    /// An absent identity keeps its authored properties, including an explicit clear.
    /// Recreating that identity must not seed it as though it were a new copy.
    pub fn has_dormant_body_properties(&self, id: BodyId) -> bool {
        self.body_properties.dormant_body(id).is_some()
    }

    pub(crate) fn body_component_records(&self) -> BodyComponentRecords {
        let properties = &self.body_properties;
        let mut records = BodyComponentRecords { names: self.body_components.clone(), ..Default::default() };
        if properties.bound {
            records.names.retain(|name, _| !properties.projected_aliases.contains_key(name) && !properties.unresolved.contains_key(name));
        }
        for (id, entry) in properties.bodies() {
            if properties.projected_aliases.get(&entry.alias) == Some(&id) {
                if properties.bound {
                    records.active.insert(id, self.body_components.get(&entry.alias).copied());
                }
            } else if let Some(component) = entry.values.component {
                records.dormant.insert(id, component);
            }
        }
        records
    }

    /// Alias for a property reader that already knows its exact body. A dormant assignment
    /// does not apply to a new body that happens to get the same internal name.
    pub fn model_body_property_key<'a>(&'a self, body: &'a ModelBody) -> Option<&'a str> {
        let name = body.definition_name();
        if !self.body_properties.bound {
            return Some(name);
        }
        if let Some(entry) = self.body_properties.body(body.id)
            && self.body_properties.projected_aliases.get(&entry.alias) == Some(&body.id)
        {
            return Some(&entry.alias);
        }
        if self.body_properties.unresolved.contains_key(name) || self.body_properties.projected_aliases.contains_key(name) {
            return None;
        }
        Some(name)
    }

    /// A configured branch can deliberately use the body-level look assigned to a dormant
    /// producer filling the same requested output role. The assignment itself keeps its ID.
    pub(crate) fn configuration_body_role_look(&self, body: &ModelBody) -> Option<&Look> {
        if self.configs.rows.is_empty() || self.body_properties.bodies.is_empty() {
            return None;
        }
        let producer = self.feature(body.id.feature).filter(|feature| !feature.suppressed)?;
        let slot = usize::try_from(body.id.output).ok()?;
        let role = producer.requested_body_names.get(slot).filter(|name| !name.is_empty() && name.as_str() == body.definition_name())?;
        if self.configs.columns.iter().any(|column| matches!(column, Column::Appearance(name) if name == role)) {
            return None;
        }
        let mut looks = self.body_properties.bodies().filter_map(|(id, entry)| {
            let look = entry.values.look.as_ref()?;
            let source = self.feature(id.feature).filter(|source| source.suppressed && source.component == producer.component)?;
            let slot = usize::try_from(id.output).ok()?;
            (source.requested_body_names.get(slot) == Some(role) && self.configuration_variant_producers(id.feature, body.id.feature)).then_some(look)
        });
        let look = looks.next()?;
        looks.all(|other| other == look).then_some(look)
    }

    /// Names kept for a replaced or absent definition must never be treated as live raw keys.
    /// Before-state is available for normal commands and absent on open or snapshot restoration.
    pub fn reconcile_body_properties(
        &mut self,
        previous: Option<&Document>,
        previous_state: Option<&ModelState>,
        current_state: &ModelState,
    ) -> bool {
        self.reconcile_body_properties_in(previous, previous_state, current_state, &BTreeMap::new())
    }

    /// An older design can have a placement offset on the name an evaluated split keeps.
    /// Locate the historical input that used the offset before the saved history made pieces.
    pub fn reconcile_evaluated_body_properties(&mut self, previous: Option<&Document>, previous_state: Option<&ModelState>, model: &Model) -> bool {
        let current = model.state();
        let mut split_inputs = BTreeMap::new();
        if previous.is_none() && !self.body_properties.bound {
            for name in self.body_offsets.keys().chain(self.body_components.keys()) {
                let Some(piece) = current.body(name).filter(|body| body.split_parent_id().is_some()) else { continue };
                let mut source = piece;
                for stage in model.results.iter().rev() {
                    let Some(earlier) = stage.state.body(name) else { break };
                    if earlier.id == source.id {
                        continue;
                    }
                    if source.split_parent_id() != Some(earlier.id) {
                        break;
                    }
                    source = earlier;
                }
                if source.id != piece.id {
                    split_inputs.insert(name.clone(), source.id);
                }
            }
        }
        self.reconcile_body_properties_in(previous, previous_state, &current, &split_inputs)
    }

    fn reconcile_body_properties_in(
        &mut self,
        previous: Option<&Document>,
        previous_state: Option<&ModelState>,
        current_state: &ModelState,
        split_inputs: &BTreeMap<String, BodyId>,
    ) -> bool {
        let current = BodyPropertyValues::capture(self);
        if !self.body_properties.bound && current.is_empty() && !self.configs.columns.iter().any(|column| column_body(column).is_some()) {
            return false;
        }
        let original = self.body_properties.clone();
        let names = definition_names(current_state);
        let earlier_names = previous_state.map(definition_names).unwrap_or_default();
        let aliases: BTreeMap<_, _> = names.iter().map(|(name, &id)| (id, name.as_str())).collect();
        let mut properties = original.clone();
        if properties.bound {
            properties.inherit_split_looks(current_state);
        }
        if !properties.bound {
            properties.bound = true;
            let before = previous.map(BodyPropertyValues::capture).unwrap_or_default();
            for (name, values) in &current {
                let id = if previous.is_some() && before.get(name) != Some(values) {
                    names.get(name).copied()
                } else {
                    // A legacy value already present before this command belongs to the body
                    // that held it then. A split can leave that alias on a fresh output.
                    earlier_names.get(name).copied().or_else(|| resolve_legacy_name(self, name, &names))
                };
                if let Some(id) = id {
                    let mut values = values.clone();
                    if let Some(&source) = split_inputs.get(name) {
                        let placement = &mut properties.body_mut(source, name).values;
                        placement.offset = values.offset.take();
                        placement.component = values.component.take();
                    }
                    properties.body_mut(id, name).values = values;
                } else {
                    properties.unresolved.insert(name.clone(), values.clone());
                }
            }
            properties.inherit_split_looks(current_state);
        } else if let Some(previous) = previous {
            // Some commands and internal callers update the legacy live fields directly.
            // Compare against the last identity projection so an edit made before the
            // current command (or immediately before Save) is still recorded.
            let before = if previous.body_properties.bound { previous.body_properties.projected() } else { BodyPropertyValues::capture(previous) };
            let empty = BodyPropertyValues::default();
            for name in current.keys().chain(before.keys()).collect::<BTreeSet<_>>() {
                let old = before.get(name).unwrap_or(&empty);
                let new = current.get(name).unwrap_or(&empty);
                if old == new {
                    continue;
                }
                let old_id = earlier_names.get(name).or_else(|| previous.body_properties.projected_aliases.get(name));
                let new_id = names.get(name);
                let Some(&id) = new_id else {
                    // Legacy entries made by a command against an item never seen in either
                    // model state still have to survive Save and cannot own a future body.
                    if old_id.is_none() && new != &empty {
                        properties.unresolved.entry(name.clone()).or_default().apply_delta(old, new);
                    }
                    continue;
                };
                // A command that changed an alias's owner has not explicitly cleared the old
                // owner's values. Consider only newly written values for the new owner.
                if old_id.is_some_and(|old| *old != id) && new == &empty {
                    continue;
                }
                if let Some(&old_id) = old_id.filter(|old_id| **old_id != id) {
                    // A configuration cell is written against its bound body before
                    // suppressions are rebuilt. Its legacy view still uses the old alias.
                    // Do not ingest that change as an assignment to the replacement.
                    if let Some(recorded) = original.body(old_id) {
                        let new = new.without_recorded_configuration_writes(
                            old,
                            previous.body_properties.body(old_id).map(|entry| &entry.values),
                            &recorded.values,
                        );
                        properties.body_mut(id, name).values.apply_delta(old, &new);
                        continue;
                    }
                }
                properties.body_mut(id, name).values.apply_delta(old, new);
            }
        }
        // Project after ingesting writes so an obsolete alias cannot leak to its new owner.
        for (&id, alias) in &aliases {
            if let Some(entry) = properties.bodies.get_mut(&id.feature).and_then(|outputs| outputs.get_mut(&id.output)) {
                entry.alias = (*alias).to_owned();
            }
        }
        let old_columns = properties.columns.clone();
        properties.columns = self
            .configs
            .columns
            .iter()
            .enumerate()
            .map(|(index, column)| {
                let name = column_body(column)?;
                let old = match previous {
                    Some(doc) if doc.configs.columns.get(index) == Some(column) => old_columns.get(index).and_then(Option::as_ref),
                    Some(doc) => {
                        let mut matches = doc.configs.columns.iter().enumerate().filter(|(_, other)| *other == column);
                        matches.next().filter(|_| matches.next().is_none()).and_then(|(i, _)| old_columns.get(i).and_then(Option::as_ref))
                    }
                    None => old_columns.get(index).and_then(Option::as_ref),
                };
                let recorded = match column {
                    Column::FaceAppearance(target) => target.body_id,
                    _ => None,
                };
                let id = recorded.or_else(|| {
                    old.map_or_else(
                        || {
                            if previous.is_some_and(|doc| !doc.configs.columns.contains(column)) {
                                names.get(name).copied()
                            } else {
                                resolve_legacy_name(self, name, &names)
                            }
                        },
                        |binding| binding.id,
                    )
                });
                let alias = id.and_then(|id| aliases.get(&id)).copied();
                Some(BodyColumn { id, alias: alias.unwrap_or(name).to_owned(), available: alias.is_some() })
            })
            .collect();
        let projected: BTreeMap<_, _> = properties
            .bodies()
            .filter_map(|(id, entry)| aliases.get(&id).map(|&name| (name.to_owned(), entry.values.clone())))
            .filter(|(_, values)| values != &BodyPropertyValues::default())
            .collect();
        properties.projected_aliases = projected.keys().filter_map(|name| names.get(name).map(|id| (name.clone(), *id))).collect();
        let changed = current != projected || original != properties;
        if changed {
            if current != projected {
                self.project_body_properties(&projected);
            }
            for (column, binding) in self.configs.columns.iter_mut().zip(&properties.columns) {
                if let Some(binding) = binding {
                    set_column_body(column, binding);
                }
            }
            self.body_properties = properties;
        }
        changed
    }

    fn project_body_properties(&mut self, values: &BTreeMap<String, BodyPropertyValues>) {
        self.materials.clear();
        self.appearances.bodies.clear();
        self.appearances.faces.clear();
        self.plastic.assigned.clear();
        self.body_offsets.clear();
        self.body_components.clear();
        let mut browser = BTreeMap::<&BrowserLocation, Vec<(usize, &str)>>::new();
        for (name, v) in values {
            if let Some(value) = &v.material {
                self.materials.insert(name.clone(), value.clone());
            }
            if let Some(value) = &v.look {
                self.appearances.bodies.insert(name.clone(), value.clone());
            }
            self.appearances.faces.extend(v.faces.iter().cloned().map(|mut face| {
                face.body.clone_from(name);
                face
            }));
            if let Some(value) = &v.plastic {
                self.plastic.assigned.insert(name.clone(), value.clone());
            }
            if let Some(value) = v.offset {
                self.body_offsets.insert(name.clone(), value);
            }
            if let Some(value) = v.component {
                self.body_components.insert(name.clone(), value);
            }
            for item in &v.browser {
                browser.entry(&item.location).or_default().push((item.index, name));
            }
        }
        let reorder = |items: &mut Vec<BrowserEntry>, ordered: Option<&Vec<(usize, &str)>>| {
            items.retain(|item| matches!(item, BrowserEntry::Group(_)));
            if let Some(ordered) = ordered {
                let mut ordered = ordered.clone();
                ordered.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(b.1)));
                let mut minimum = 0;
                for (index, name) in ordered {
                    let at = index.max(minimum).min(items.len());
                    items.insert(at, BrowserEntry::item(name));
                    minimum = at + 1;
                }
            }
        };
        for group in self.browser_groups.iter_mut().filter(|group| group.folder == "bodies") {
            reorder(&mut group.items, browser.get(&BrowserLocation::Group(group.id)));
        }
        for location in browser.keys() {
            if let BrowserLocation::Order(key) = location {
                self.browser_order.entry(key.clone()).or_default();
            }
        }
        for (key, items) in self.browser_order.iter_mut().filter(|(key, _)| key.ends_with("/bodies")) {
            reorder(items, browser.get(&BrowserLocation::Order(key.clone())));
        }
    }

    /// Bound columns remain in the table when their body is absent. Applying that row
    /// must never write the cell to a newly created body with its old alias.
    pub(crate) fn inactive_body_property_column(&self, index: usize) -> bool {
        self.body_properties.columns.get(index).and_then(Option::as_ref).is_some_and(|binding| !binding.available)
    }

    pub(crate) fn configuration_body_property_alias(&self, index: usize) -> Option<&str> {
        let binding = self.body_properties.columns.get(index)?.as_ref()?;
        binding.available.then_some(binding.alias.as_str())
    }

    pub(crate) fn record_configuration_body_property(&mut self, index: usize, property: ConfiguredBodyProperty<'_>) {
        let Some(binding) = self.body_properties.columns.get(index).and_then(Option::as_ref) else { return };
        let Some(id) = binding.id else { return };
        let alias = binding.alias.clone();
        let values = &mut self.body_properties.body_mut(id, &alias).values;
        match property {
            ConfiguredBodyProperty::Material(material) => values.material = material,
            ConfiguredBodyProperty::Appearance(look) => values.look = look,
            ConfiguredBodyProperty::FaceAppearance(target, look) => {
                values.faces.retain(|face| !target.matches_lineage(face));
                if let Some(look) = look {
                    values.faces.push(target.face_look(String::new(), look));
                }
            }
        }
    }

    /// Keep a body's persistent visibility against both its definition and exact placement.
    /// The session lists remain the view's compatibility projection and undo snapshot.
    pub fn reconcile_body_visibility(&self, current: &mut Visibility, previous: Option<&Visibility>, current_state: &ModelState) -> bool {
        let payload = VisibilityValues::capture(current);
        if current.body_id_properties.is_empty() && payload.is_empty() {
            return false;
        }
        let names = placed_names(self, current_state);
        let aliases: BTreeMap<_, _> = names.iter().map(|(alias, target)| (target.clone(), alias.as_str())).collect();
        let mut properties = (*current.body_id_properties).clone();
        let mut values: BTreeMap<_, _> = properties.bodies.iter().map(|entry| (entry.target.clone(), entry.values.clone())).collect();
        let previous_raw = previous.map(VisibilityValues::capture).unwrap_or_default();
        let before: BTreeMap<_, _> = properties.bodies.iter().filter(|entry| entry.projected).map(|entry| (entry.alias.as_str(), entry)).collect();
        let empty = VisibilityValues::default();
        for alias in payload.keys().map(String::as_str).chain(before.keys().copied()).collect::<BTreeSet<_>>() {
            let entry = before.get(alias);
            let old = entry.map_or(&empty, |entry| &entry.values);
            let new = payload.get(alias).unwrap_or(&empty);
            if old == new {
                continue;
            }
            match names.get(alias) {
                Some(target) if entry.is_some_and(|entry| entry.target == *target) => {
                    values.entry(target.clone()).or_default().apply_delta(old, new);
                }
                Some(target) if previous.is_some() && previous_raw.get(alias) != Some(new) && new != &empty => {
                    values.entry(target.clone()).or_default().apply_delta(old, new);
                }
                Some(target)
                    if entry.is_none()
                        && !properties.unresolved.contains_key(alias)
                        && current_state.body_by_id(target.id).is_some_and(|body| {
                            self.features
                                .iter()
                                .filter(|feature| feature.body_names.iter().any(|name| name == body.definition_name()))
                                .take(2)
                                .count()
                                < 2
                        }) =>
                {
                    values.insert(target.clone(), new.clone());
                }
                _ if entry.is_none() && new != &empty => {
                    properties.unresolved.insert(alias.to_owned(), new.clone());
                }
                _ => {}
            }
        }
        let previous_names: BTreeMap<_, _> = properties.bodies.iter().map(|entry| (entry.target.clone(), entry.alias.as_str())).collect();
        let mut projected: BTreeMap<_, _> = properties
            .unresolved
            .iter()
            .filter(|(alias, _)| !names.contains_key(*alias))
            .map(|(alias, values)| (alias.clone(), values.clone()))
            .collect();
        properties.bodies = values
            .into_iter()
            .filter(|(_, values)| values != &VisibilityValues::default())
            .map(|(target, values)| {
                let live = aliases.get(&target).copied();
                let alias = live.or_else(|| previous_names.get(&target).copied()).unwrap_or_default();
                let is_projected = !alias.is_empty() && (live.is_some() || !names.contains_key(alias));
                if is_projected {
                    projected.insert(alias.to_owned(), values.clone());
                }
                BodyVisibility { target, alias: alias.to_owned(), values, projected: is_projected }
            })
            .collect();
        let changed = payload != projected || properties != *current.body_id_properties;
        if payload != projected {
            let hidden = current.before_isolate.as_mut().map_or(&mut current.hidden_bodies, |before| &mut before.hidden_bodies);
            let sync_list = |list: &mut Vec<String>, active: &dyn Fn(&VisibilityValues) -> bool| {
                list.retain(|name| projected.get(name).is_some_and(active));
                let kept: BTreeSet<_> = list.iter().cloned().collect();
                list.extend(projected.iter().filter(|(name, values)| active(values) && !kept.contains(*name)).map(|(name, _)| name.clone()));
            };
            sync_list(hidden, &|values| values.hidden);
            sync_list(&mut current.locked_bodies, &|values| values.locked);
            let opacity = std::sync::Arc::make_mut(&mut current.opacity);
            for name in payload.keys().filter(|name| projected.get(*name).and_then(|v| v.opacity).is_none()) {
                opacity.set_body(name, crate::display_opacity::OPAQUE);
            }
            for (name, value) in &projected {
                if let Some(percent) = value.opacity {
                    opacity.set_body(name, percent);
                }
            }
        }
        if properties != *current.body_id_properties {
            current.body_id_properties = properties.into();
        }
        changed
    }
}

impl Visibility {
    /// Delete view settings of bodies that a relink removed from its source. Undo keeps the
    /// former view snapshot, while the updated link will not project its removed aliases.
    pub fn forget_link_body_views(&mut self, ids: &BTreeSet<BodyId>, aliases: &std::collections::HashSet<&str>) {
        let properties = std::sync::Arc::make_mut(&mut self.body_id_properties);
        properties.bodies.retain(|entry| !ids.contains(&entry.target.id));
        properties.unresolved.retain(|alias, _| !aliases.contains(alias.as_str()));
        self.hidden_bodies.retain(|alias| !aliases.contains(alias.as_str()));
        self.locked_bodies.retain(|alias| !aliases.contains(alias.as_str()));
        if let Some(before) = &mut self.before_isolate {
            before.hidden_bodies.retain(|alias| !aliases.contains(alias.as_str()));
            before.shown_bodies.retain(|alias| !aliases.contains(alias.as_str()));
        }
        if self.opacity.bodies().keys().any(|alias| aliases.contains(alias.as_str())) {
            let opacity = std::sync::Arc::make_mut(&mut self.opacity);
            for alias in aliases {
                opacity.set_body(alias, crate::display_opacity::OPAQUE);
            }
        }
    }

    /// Alias changes prepared by the existing placement remapper, including inactive bodies
    /// that have been moved aside to free a name for another definition.
    pub fn rename_body_view_aliases(&mut self, names: &BTreeMap<String, String>) {
        if self.body_id_properties.bodies.iter().any(|entry| names.get(&entry.alias).is_some_and(|name| name != &entry.alias)) {
            for entry in &mut std::sync::Arc::make_mut(&mut self.body_id_properties).bodies {
                if let Some(alias) = names.get(&entry.alias) {
                    entry.alias.clone_from(alias);
                }
            }
        }
    }
}

fn placed_names(doc: &Document, state: &ModelState) -> BTreeMap<String, PlacedBody> {
    let definitions = unique_keys(
        state.bodies.iter().filter(|body| body.id.feature != 0).map(|body| ((body.definition_name(), doc.model_body_component(body)), body.id)),
    );
    unique_keys(doc.body_frames_with_source(state).into_iter().filter_map(|(name, source, component, path, _)| {
        let &id = definitions.get(&(source.as_str(), component))?;
        Some((name, PlacedBody { id, path }))
    }))
}

impl VisibilityValues {
    fn capture(visibility: &Visibility) -> BTreeMap<String, Self> {
        let mut values: BTreeMap<String, Self> = BTreeMap::new();
        let hidden = visibility.before_isolate.as_ref().map_or(&visibility.hidden_bodies, |before| &before.hidden_bodies);
        for name in hidden {
            values.entry(name.clone()).or_default().hidden = true;
        }
        for name in &visibility.locked_bodies {
            values.entry(name.clone()).or_default().locked = true;
        }
        for (name, percent) in visibility.opacity.bodies() {
            values.entry(name.clone()).or_default().opacity = Some(*percent);
        }
        values
    }

    fn apply_delta(&mut self, before: &Self, after: &Self) {
        if before.hidden != after.hidden {
            self.hidden = after.hidden;
        }
        if before.locked != after.locked {
            self.locked = after.locked;
        }
        if before.opacity != after.opacity {
            self.opacity = after.opacity;
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn example(id: u64) -> (Document, std::sync::Arc<ModelState>) {
        let text = serde_json::json!({
            "format": crate::format::format_string(crate::format::FORMAT),
            "name": "Body property fixture", "params": [], "next_id": id + 1,
            "features": [{"id": id, "name": "Box", "type": "box", "body_names": ["Panel"],
                "corner": ["0", "0", "0"], "length": "10", "width": "20", "height": "30", "operation": "new_body"}]
        });
        let doc = crate::format::read(&text.to_string()).unwrap();
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        assert_eq!(model.state().bodies.len(), 1);
        (doc, model.state())
    }

    #[test]
    fn legacy_link_metadata_migrates_only_body_looks_to_fresh_ids() {
        let (mut doc, state) = example(2);
        let source = state.bodies[0].id;
        let target = BodyId { feature: 2, output: 1 };
        let occupied = BodyId { feature: 2, output: 2 };
        let look = Look { name: "Blue".into(), color: [74, 144, 189], opacity: 1.0, pbr: None, origin: None };
        doc.materials.insert("Panel".into(), "Steel".into());
        doc.appearances.bodies.insert("Panel".into(), look.clone());
        doc.body_offsets.insert("Panel".into(), crate::IDENTITY);
        doc.body_components.insert("Panel".into(), 17);
        doc.appearances.faces.push(FaceLook {
            body: "Panel".into(),
            point: cad_values::Vec3::ZERO,
            look: look.clone(),
            name: None,
            strict_name: false,
            certificate: None,
        });
        doc.reconcile_body_properties(None, None, &state);
        doc.body_labels.entry(source.feature).or_default().insert(source.output, "Mount [A] / 名称".into());
        doc.body_properties.body_mut(occupied, "Occupied").values.material = Some("Copper".into());
        doc.copy_link_body_properties(&[(source, target), (source, occupied)]);
        let migrated = &doc.body_properties.body(target).unwrap().values;
        assert_eq!(migrated.material.as_deref(), Some("Steel"));
        assert_eq!(migrated.look.as_ref(), Some(&look));
        assert!(migrated.faces.is_empty());
        assert!(migrated.offset.is_none());
        assert!(migrated.component.is_none());
        assert_eq!(doc.body_labels[&target.feature][&target.output], "Mount [A] / 名称");
        assert_eq!(doc.body_properties.body(occupied).unwrap().values.material.as_deref(), Some("Copper"));
        assert!(!doc.body_labels[&occupied.feature].contains_key(&occupied.output));
        let reopened = crate::format::read(&doc.to_json()).unwrap();
        assert_eq!(reopened.body_properties, doc.body_properties);
    }

    #[test]
    fn consumed_seed_material_uses_its_id_when_another_body_reuses_the_alias() {
        let (mut doc, first) = example(2);
        let (_, second) = example(3);
        let original = first.bodies[0].id;
        let replacement = second.bodies[0].id;
        doc.materials.insert("Panel".into(), "Steel".into());
        doc.reconcile_body_properties(None, None, &first);
        let before = doc.clone();
        doc.reconcile_body_properties(Some(&before), Some(&first), &second);
        let before = doc.clone();
        doc.materials.insert("Panel".into(), "Copper".into());
        doc.reconcile_body_properties(Some(&before), Some(&second), &second);
        assert_eq!(doc.body_id_material_entry(original), Some(("Panel", "Steel")));
        assert_eq!(doc.body_id_material_entry(replacement), Some(("Panel", "Copper")));
        doc.materials.remove("Panel");
        assert_eq!(doc.body_id_material_entry(replacement), None, "a live clear must not read the previous projection");
        assert_eq!(doc.body_id_material_entry(original), Some(("Panel", "Steel")));
    }

    #[test]
    fn body_properties_never_transfer_to_a_reused_alias_and_reappear_with_the_owner() {
        let (mut doc, first) = example(2);
        let (_, second) = example(3);
        doc.materials.insert("Panel".into(), "Steel".into());
        doc.body_offsets.insert("Panel".into(), crate::IDENTITY);
        doc.body_components.insert("Panel".into(), 17);
        doc.plastic.assigned.insert("Panel".into(), "ABS".into());
        doc.appearances.bodies.insert("Panel".into(), Look::custom([90, 110, 150], 1.0));
        doc.appearances.faces.push(FaceLook {
            body: "Panel".into(),
            point: solidcraft_kernel::api::Vec3::new(0.0, 0.0, 0.0),
            look: doc.appearances.bodies["Panel"].clone(),
            name: None,
            strict_name: false,
            certificate: None,
        });
        doc.browser_groups.push(crate::BrowserGroup {
            id: crate::ids::ObjectId::numbered(31),
            name: "Housing".into(),
            folder: "bodies".into(),
            items: vec![BrowserEntry::item("Panel")],
            ..Default::default()
        });
        doc.browser_order.insert("c0/bodies".into(), vec![BrowserEntry::item("Panel")]);
        assert!(doc.reconcile_body_properties(None, None, &first));
        let before = doc.clone();
        let replacement = second.body("Panel").unwrap();
        assert_eq!(doc.model_body_property_key(replacement), None);
        assert!(doc.reconcile_body_properties(Some(&before), Some(&first), &second));
        assert!(doc.materials.is_empty());
        assert!(doc.body_offsets.is_empty());
        assert!(doc.body_components.is_empty());
        assert!(doc.plastic.assigned.is_empty());
        assert!(doc.appearances.bodies.is_empty());
        assert!(doc.appearances.faces.is_empty());
        assert!(doc.browser_groups[0].items.is_empty());
        assert!(doc.browser_order["c0/bodies"].is_empty());

        // A new assignment to the new body leaves the dormant original assignment intact.
        let previous = doc.clone();
        doc.materials.insert("Panel".into(), "Aluminum".into());
        assert!(doc.reconcile_body_properties(Some(&previous), Some(&second), &second));
        assert_eq!(doc.materials["Panel"], "Aluminum");
        assert_eq!(doc.model_body_property_key(first.body("Panel").unwrap()), None);

        let mut reopened = crate::format::read(&doc.to_json()).unwrap();
        assert!(reopened.reconcile_body_properties(None, None, &first));
        assert_eq!(reopened.materials["Panel"], "Steel");
        assert_eq!(reopened.body_components["Panel"], 17);
        assert_eq!(reopened.plastic.assigned["Panel"], "ABS");
        assert_eq!(reopened.appearances.faces[0].body, "Panel");
        assert_eq!(reopened.browser_groups[0].items, [BrowserEntry::item("Panel")]);
        assert_eq!(reopened.browser_order["c0/bodies"], [BrowserEntry::item("Panel")]);
    }

    #[test]
    fn body_properties_seed_every_new_split_piece_and_preserve_explicit_clears() {
        use cad_values::{Plane, Vec3};
        use solidcraft_geom::PlaneGeom;

        let (mut doc, first) = example(2);
        let parent = first.body("Panel").unwrap().id;
        let look = Look { name: "Blue".into(), color: [74, 144, 189], opacity: 1.0, pbr: None, origin: None };
        doc.materials.insert("Panel".into(), "Steel".into());
        doc.appearances.bodies.insert("Panel".into(), look.clone());
        assert!(doc.reconcile_body_properties(None, None, &first));
        let before = doc.clone();
        let split = doc
            .add_feature(
                crate::FeatureKind::Split {
                    body: "Panel".into(),
                    body_id: Some(parent),
                    keep_name_at: None,
                    plane_trim: None,
                    plane: crate::PlaneRef::Custom { plane: Plane::new(Vec3::new(0.0, 0.0, 15.0), Vec3::X, Vec3::Y).unwrap() },
                    tool: None,
                    tool_plane: false,
                    tool_sheet: Default::default(),
                    tool_faces: Vec::new(),
                    tool_bodies: Vec::new(),
                    tool_body_features: Vec::new(),
                    sketch: None,
                    line: None,
                    curves: Vec::new(),
                    extend: true,
                    whole_curves: false,
                },
                None,
            )
            .unwrap();
        let mut model = Model::new();
        model.evaluate(&doc);
        assert!(model.result(split).unwrap().error.is_none());
        let pieces = model.state();
        assert_eq!(pieces.bodies.len(), 2);
        assert!(doc.reconcile_body_properties(Some(&before), Some(&first), &pieces));
        for body in &pieces.bodies {
            assert_ne!(body.id, parent);
            assert_eq!(doc.materials.get(&body.name).map(String::as_str), Some("Steel"));
            assert_eq!(doc.appearances.bodies.get(&body.name), Some(&look));
        }

        let cleared = pieces.bodies[0].name.clone();
        let previous = doc.clone();
        doc.materials.remove(&cleared);
        doc.appearances.bodies.remove(&cleared);
        assert!(doc.reconcile_body_properties(Some(&previous), Some(&pieces), &pieces));
        assert!(!doc.materials.contains_key(&cleared));
        assert!(!doc.appearances.bodies.contains_key(&cleared));
        let mut reopened = crate::format::read(&doc.to_json()).unwrap();
        let mut rebuilt = Model::new();
        rebuilt.evaluate(&reopened);
        assert!(rebuilt.result(split).unwrap().error.is_none());
        let restored = rebuilt.state();
        assert_eq!(restored.bodies.iter().map(|body| body.id).collect::<Vec<_>>(), pieces.bodies.iter().map(|body| body.id).collect::<Vec<_>>());
        reopened.reconcile_body_properties(None, None, &restored);
        assert!(!reopened.materials.contains_key(&cleared));
        assert!(!reopened.appearances.bodies.contains_key(&cleared));
        let other = &pieces.bodies[1].name;
        assert_eq!(reopened.materials.get(other).map(String::as_str), Some("Steel"));
        assert_eq!(reopened.appearances.bodies.get(other), Some(&look));
    }

    #[test]
    fn body_properties_archive_unresolved_legacy_values_and_configuration_cells() {
        let (mut doc, first) = example(2);
        let (_, replacement) = example(3);
        doc.materials.insert("Unknown".into(), "Steel".into());
        doc.configs.columns.push(Column::Material("Panel".into()));
        doc.add_configuration_row("Steel panel".into(), vec!["Steel".into()]).unwrap();
        assert!(doc.reconcile_body_properties(None, None, &first));
        assert!(doc.materials.is_empty());
        assert_eq!(doc.body_properties.unresolved["Unknown"].material.as_deref(), Some("Steel"));
        let before = doc.clone();
        doc.apply_configuration("Steel panel").unwrap();
        assert_eq!(doc.materials["Panel"], "Steel");
        assert!(doc.reconcile_body_properties(Some(&before), Some(&first), &replacement));
        assert!(doc.inactive_body_property_column(0));
        assert!(doc.materials.is_empty());
        doc.apply_configuration("Steel panel").unwrap();
        assert!(doc.materials.is_empty());
        assert!(doc.reconcile_body_properties(None, None, &first));
        assert_eq!(doc.materials["Panel"], "Steel");
    }

    #[test]
    fn body_visibility_projects_only_the_recorded_definition() {
        let (mut doc, first) = example(2);
        let (_, second) = example(3);
        let mut view = Visibility { hidden_bodies: vec!["Panel".into()], locked_bodies: vec!["Panel".into()], ..Default::default() };
        std::sync::Arc::make_mut(&mut view.opacity).set_body("Panel", 40);
        assert!(doc.reconcile_body_visibility(&mut view, None, &first));
        let original = view.clone();
        assert!(doc.reconcile_body_visibility(&mut view, Some(&original), &second));
        assert!(view.hidden_bodies.is_empty());
        assert!(view.locked_bodies.is_empty());
        assert_eq!(view.opacity.body("Panel"), 100);
        let replacement_view = view.clone();
        doc.visibility = view;
        let reopened = crate::format::read(&doc.to_json()).unwrap();
        let mut reopened_view = reopened.visibility.clone();
        assert!(reopened.reconcile_body_visibility(&mut reopened_view, Some(&replacement_view), &first));
        assert_eq!(reopened_view, original);
    }
}
