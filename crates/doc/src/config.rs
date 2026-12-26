//! Configurations: a table whose rows are variants of the design. Each column is a parameter
//! expression, feature or joint suppression, body material, or body/component/face appearance.
//! Activating a row sets those values in the design atomically, which then rebuilds as usual.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

use crate::ids::ObjectId;
use crate::{DEFAULT_MATERIAL, DocError, Document, Result};

#[path = "config_rules.rs"]
mod rules;
pub(crate) use rules::validate_rule_value;
pub use rules::*;
#[path = "config_styles.rs"]
mod styles;
pub use styles::*;
pub(crate) use styles::{validate_column_value, validate_face_appearance_value};
#[path = "config_certificates.rs"]
mod certificates;
pub use certificates::*;
#[path = "config_clone.rs"]
mod clone;
pub use clone::*;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Column {
    /// A parameter's expression.
    Param(String),
    /// A feature's suppression (by feature id).
    Suppress(u64),
    /// A joint's suppression (by joint id).
    SuppressJoint(u64),
    /// A placement in this assembly, independent of other copies of its component.
    SuppressOccurrence(u64),
    /// A body's physical material (library name, or Default to clear).
    Material(String),
    /// A body's appearance (library name, serialized Look, or empty to clear).
    Appearance(String),
    /// Shared component definition's direct appearance.
    ComponentAppearance(u64),
    /// A certified semantic face lineage in a shared definition.
    FaceAppearance(ConfigFaceTarget),
    /// Every feature and joint in a timeline folder and its nested folders (by folder id).
    SuppressFolder(ObjectId),
    /// A weld's suppression (by weld id, #24180 W36): whether the row builds its bead.
    SuppressWeld(u64),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConfigRow {
    /// Fixed for the row's life, from the design's id counter ([`Document::allocate_id`]): a rename
    /// keeps it. Undo can rewind the counter; external links also check [`ConfigTable::row_identity`].
    pub id: u64,
    pub name: String,
    /// One cell per column: expression, suppression, material name or appearance look.
    pub cells: Vec<String>,
}

/// Which configurations an edit of a parameter or a suppression goes to.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum ConfigEditScope {
    /// Modify only the active configuration (auto-adding a column if not yet configured).
    ThisConfiguration,
    /// Modify all configurations (updates every row if configured, else edits the base design).
    #[default]
    AllConfigurations,
    /// Modify only the listed configuration row IDs (auto-adding a column if not yet configured).
    Specify { rows: Vec<u64> },
}

/// An inline edit that can be scoped to one, some, or all configurations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScopedConfigEdit {
    Param { name: String, expr: String },
    SuppressFeature { id: u64, suppressed: bool },
    SuppressJoint { id: u64, suppressed: bool },
    SuppressFolder { id: ObjectId, suppressed: bool },
}

impl ScopedConfigEdit {
    pub fn column(&self) -> Column {
        match self {
            Self::Param { name, .. } => Column::Param(name.clone()),
            Self::SuppressFeature { id, .. } => Column::Suppress(*id),
            Self::SuppressJoint { id, .. } => Column::SuppressJoint(*id),
            Self::SuppressFolder { id, .. } => Column::SuppressFolder(*id),
        }
    }

    fn cell_value(&self) -> String {
        match self {
            Self::Param { expr, .. } => expr.clone(),
            Self::SuppressFeature { suppressed, .. } | Self::SuppressJoint { suppressed, .. } | Self::SuppressFolder { suppressed, .. } => {
                suppressed.to_string()
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ConfigTable {
    pub columns: Vec<Column>,
    /// Rows share their cell storage across document history; detach only the edited row.
    pub rows: Vec<std::sync::Arc<ConfigRow>>,
    /// Creation identities for rows made by this version, seeded from the row id and the name the
    /// row is made with. A row made again on the same id under the same name, after undo or by
    /// building the design again, gets the same identity; under another name it gets another.
    /// Legacy rows have no entry and keep that absence.
    #[serde(default, skip_serializing_if = "identities_empty")]
    pub row_identities: std::sync::Arc<BTreeMap<u64, u64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<String>,
    /// Applied state, independent of edits to the row until the next activation.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub suppressed_occurrences: BTreeSet<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<ConfigRule>,
}

/// The configuration of features about to be built again ([`Document::hold_feature_configuration`]):
/// each suppression column naming one, with its place and each row's cell by row id, each rule
/// naming one, and the timeline folder holding each (a folder's suppression column suppresses what
/// the folder holds).
#[derive(Clone, Debug, Default)]
pub struct HeldFeatureConfiguration {
    columns: Vec<(usize, u64, BTreeMap<u64, String>)>,
    rules: Vec<ConfigRule>,
    /// (folder id, feature id) for each feature a timeline folder holds.
    folders: Vec<(ObjectId, u64)>,
    /// The table's columns and rule ids as they were, for the order of what comes back.
    column_order: Vec<Column>,
    rule_order: Vec<String>,
}

/// The seed of a new row's creation identity: FNV-1a over the row's id and the name it is made
/// with. The same design built again by the same steps gives its rows the same identities, so a
/// link to one of them still finds it (#24267), while a row made under another name on a reused
/// numeric id gets another identity.
fn row_identity_seed(id: u64, name: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in id.to_le_bytes().into_iter().chain(name.bytes()) {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

pub const MAX_COLUMNS: usize = 500;
pub const MAX_ROWS: usize = 2000;

pub fn suppression_cell(value: &str) -> Result<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" => Ok(true),
        "false" | "0" | "no" => Ok(false),
        _ => Err(DocError::Invalid("suppression must be true or false".into())),
    }
}

/// A row of the table, by its id or by its name.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RowKey<'a> {
    Id(u64),
    Name(&'a str),
}

impl<'a> RowKey<'a> {
    /// A row as a command or a file names it: a whole number is its id, text its name, so a row
    /// named `"17"` is not row 17. Anything else names no row.
    pub fn read(v: &'a serde_json::Value) -> Option<Self> {
        v.as_u64().map(RowKey::Id).or_else(|| v.as_str().map(RowKey::Name))
    }
}

impl<'a> From<&'a str> for RowKey<'a> {
    fn from(name: &'a str) -> Self {
        RowKey::Name(name)
    }
}

impl From<u64> for RowKey<'_> {
    fn from(id: u64) -> Self {
        RowKey::Id(id)
    }
}

impl std::fmt::Display for RowKey<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RowKey::Id(id) => write!(f, "{id}"),
            RowKey::Name(name) => f.write_str(name),
        }
    }
}

fn identities_empty(map: &std::sync::Arc<BTreeMap<u64, u64>>) -> bool {
    map.is_empty()
}

impl ConfigTable {
    pub fn is_empty(&self) -> bool {
        self.columns.is_empty() && self.rows.is_empty() && self.rules.is_empty()
    }

    /// The row `key` names: the one with that id, or with that name.
    pub fn row(&self, key: RowKey<'_>) -> Option<&ConfigRow> {
        self.rows
            .iter()
            .find(|r| match key {
                RowKey::Id(id) => r.id == id,
                RowKey::Name(name) => r.name == name,
            })
            .map(AsRef::as_ref)
    }

    /// A row's persistent creation identity, absent for a legacy row.
    pub fn row_identity(&self, id: u64) -> Option<u64> {
        self.row_identities.get(&id).copied()
    }

    /// The active row, when the table still has it.
    pub fn active_row(&self) -> Option<&ConfigRow> {
        self.row(RowKey::Name(self.active.as_deref()?))
    }
}

/// Parse an appearance cell. Empty/Default follows the body's material; named library looks
/// and JSON Look objects support both convenient editing and lossless custom colours.
pub fn appearance_cell(value: &str) -> Result<Option<crate::appearance::Look>> {
    let value = value.trim();
    if value.is_empty() || value.eq_ignore_ascii_case("default") {
        return Ok(None);
    }
    if value.len() > 4096 {
        return Err(DocError::Invalid("appearance value too long".into()));
    }
    if let Some(look) = crate::appearance::library(value) {
        return Ok(Some(look));
    }
    let look: crate::appearance::Look =
        serde_json::from_str(value).map_err(|_| DocError::Invalid(format!("unknown configuration appearance `{value}`")))?;
    if look.name.chars().count() > 128 || !look.opacity.is_finite() || !(0.0..=1.0).contains(&look.opacity) {
        return Err(DocError::Invalid("appearance requires a name up to 128 characters and opacity in 0..1".into()));
    }
    Ok(Some(look))
}

impl Document {
    /// A joint by id.
    pub fn joint(&self, id: u64) -> Option<&crate::joints::Joint> {
        self.assembly.joints.iter().find(|joint| joint.id == id)
    }

    /// A mutable joint by id.
    pub fn joint_mut(&mut self, id: u64) -> Option<&mut crate::joints::Joint> {
        self.assembly.joints.iter_mut().find(|joint| joint.id == id)
    }

    /// Maintain columns and row cell alignment when welds are deleted (#24180 W36).
    pub fn remove_configuration_welds(&mut self, ids: &[u64]) {
        self.remove_configuration_columns(|c| matches!(c, Column::SuppressWeld(id) if ids.contains(id)));
    }

    /// Maintain columns and row cell alignment when joints are deleted.
    pub fn remove_configuration_joints(&mut self, ids: &[u64]) {
        self.remove_configuration_columns(|c| matches!(c, Column::SuppressJoint(id) if ids.contains(id)));
    }

    /// Removes the columns `gone` picks and their cells from every row.
    fn remove_configuration_columns(&mut self, gone: impl Fn(&Column) -> bool) {
        let keep: Vec<bool> = self.configs.columns.iter().map(|c| !gone(c)).collect();
        if !keep.contains(&false) {
            return;
        }
        let mut mask = keep.iter();
        self.configs.columns.retain(|_| mask.next().copied().unwrap_or(true));
        for row in &mut self.configs.rows {
            let row = std::sync::Arc::make_mut(row);
            let mut mask = keep.iter();
            row.cells.retain(|_| mask.next().copied().unwrap_or(true));
        }
    }

    /// Lookup a timeline folder by its persistent id.
    pub fn timeline_group(&self, id: ObjectId) -> Option<&crate::TimelineGroup> {
        self.timeline_groups.iter().find(|group| group.id == id)
    }

    /// All folder ids in the subtrees rooted at `roots`, walking nested folders iteratively.
    pub fn timeline_group_subtree(&self, roots: &[ObjectId]) -> BTreeSet<ObjectId> {
        let mut existing = BTreeSet::new();
        let mut children = BTreeMap::<ObjectId, Vec<ObjectId>>::new();
        for group in &self.timeline_groups {
            existing.insert(group.id);
            if let Some(parent) = group.parent {
                children.entry(parent).or_default().push(group.id);
            }
        }
        let mut pending = roots.to_vec();
        let mut visited = BTreeSet::new();
        while let Some(id) = pending.pop() {
            if !existing.contains(&id) || !visited.insert(id) {
                continue;
            }
            if let Some(kids) = children.get(&id) {
                pending.extend(kids.iter().copied());
            }
        }
        visited
    }

    /// Features (in timeline order) and joints (in assembly order) held by folder `id` and its nested folders.
    pub fn timeline_group_contents(&self, id: ObjectId) -> (Vec<u64>, Vec<u64>) {
        let subtree = self.timeline_group_subtree(&[id]);
        if subtree.is_empty() {
            return (Vec::new(), Vec::new());
        }
        let mut feature_ids = BTreeSet::new();
        let mut joint_ids = BTreeSet::new();
        for group in &self.timeline_groups {
            if subtree.contains(&group.id) {
                feature_ids.extend(group.features.iter().copied());
                joint_ids.extend(group.joints.iter().copied());
            }
        }
        let features = self.features.iter().filter(|f| feature_ids.contains(&f.id)).map(|f| f.id).collect();
        let joints = self.assembly.joints.iter().filter(|j| joint_ids.contains(&j.id)).map(|j| j.id).collect();
        (features, joints)
    }

    /// Remove configuration table columns targeting any deleted/ungrouped timeline folder in `ids`.
    pub fn remove_configuration_folders(&mut self, ids: &[ObjectId]) {
        if ids.is_empty() {
            return;
        }
        let gone: BTreeSet<ObjectId> = ids.iter().copied().collect();
        let keep: Vec<bool> = self.configs.columns.iter().map(|c| !matches!(c, Column::SuppressFolder(id) if gone.contains(id))).collect();
        if keep.contains(&false) {
            let mut k = keep.iter();
            self.configs.columns.retain(|_| k.next().copied().unwrap_or(true));
            for r in &mut self.configs.rows {
                let r = std::sync::Arc::make_mut(r);
                let mut k = keep.iter();
                r.cells.retain(|_| k.next().copied().unwrap_or(true));
            }
        }
    }

    fn folder_suppressed(&self, id: ObjectId) -> Option<bool> {
        self.timeline_group(id)?;
        let (features, joints) = self.timeline_group_contents(id);
        let has_contents = !features.is_empty() || !joints.is_empty();
        let all_suppressed = has_contents
            && features.iter().all(|fid| self.feature(*fid).is_some_and(|f| f.suppressed))
            && joints.iter().all(|jid| self.assembly.joints.iter().any(|j| j.id == *jid && j.suppressed));
        Some(all_suppressed)
    }

    fn folder_matches(&self, expected: &Document, id: ObjectId) -> bool {
        if self.timeline_group(id).is_none() || expected.timeline_group(id).is_none() {
            return false;
        }
        let (features, joints) = self.timeline_group_contents(id);
        features.into_iter().all(|fid| self.feature(fid).map(|f| f.suppressed) == expected.feature(fid).map(|f| f.suppressed))
            && joints.into_iter().all(|jid| {
                self.assembly.joints.iter().find(|j| j.id == jid).map(|j| j.suppressed)
                    == expected.assembly.joints.iter().find(|j| j.id == jid).map(|j| j.suppressed)
            })
    }
    /// Parse a physical material cell (a built-in material or one defined in this design),
    /// returning None for the default material.
    pub fn material_cell(&self, value: &str) -> Result<Option<String>> {
        let name = self.material_name(value).ok_or_else(|| DocError::Invalid(format!("unknown configuration material `{value}`")))?;
        Ok((name != DEFAULT_MATERIAL).then_some(name))
    }

    /// Freeze design-unit-sensitive configuration lengths when changing display units: a bare
    /// number names `previous_unit`, and `with_unit` writes it into a sum (`100/2`, `w + 1`). Where
    /// it gives `None` the text stays: it reads the same in every unit, or has no place for the
    /// unit (`max(w, 1)`). It is given the parameter values of the cell's own row, its rules
    /// applied, not those the design has now; a row that can't be applied gives none.
    pub fn preserve_configuration_units(
        &mut self,
        previous_unit: &str,
        kept_parameters: &[String],
        with_unit: &dyn Fn(&str, &BTreeMap<String, crate::expr::Value>) -> Option<String>,
    ) {
        let feature_lengths: std::collections::BTreeSet<String> = self
            .features
            .iter()
            .flat_map(|feature| {
                feature
                    .param_names
                    .iter()
                    .zip(feature.kind.inputs())
                    .filter(|(_, (_, _, kind))| *kind == crate::expr::Kind::Length)
                    .map(|(name, _)| name.clone())
            })
            .collect();
        let kept: std::collections::BTreeSet<String> = kept_parameters.iter().cloned().collect();
        let lengths: std::collections::BTreeSet<&String> = feature_lengths.iter().chain(&kept).collect();
        let mut sums: Vec<(usize, usize)> = Vec::new();
        for (r, row) in self.configs.rows.iter_mut().enumerate() {
            let row = std::sync::Arc::make_mut(row);
            for (c, (column, cell)) in self.configs.columns.iter().zip(&mut row.cells).enumerate() {
                if !matches!(column,Column::Param(name) if lengths.contains(name)) {
                    continue;
                }
                if crate::expr::is_bare_number(cell) {
                    *cell = format!("{} {previous_unit}", cell.trim());
                } else if !crate::expr::is_literal(cell) {
                    sums.push((r, c));
                }
            }
        }
        if !sums.is_empty() {
            // Each row as it reads before the change of units.
            let mut before = self.clone();
            before.units = previous_unit.to_string();
            let mut values: Option<(usize, BTreeMap<String, crate::expr::Value>)> = None;
            for (r, c) in sums {
                let Some(row) = before.configs.rows.get(r) else { continue };
                let Some(cell) = row.cells.get(c) else { continue };
                // A cell that names no parameter (`100/2`) needs no values.
                let none = BTreeMap::new();
                let read = if crate::expr::references(cell).is_empty() {
                    &none
                } else {
                    if values.as_ref().is_none_or(|(of, _)| *of != r) {
                        let mut applied = before.clone();
                        let read = applied.apply_configuration(row.id).map(|()| applied.param_values().0);
                        values = Some((r, read.unwrap_or_default()));
                    }
                    values.as_ref().map_or(&none, |(_, values)| values)
                };
                if let Some(written) = with_unit(cell, read)
                    && let Some(target) = self.configs.rows.get_mut(r).and_then(|row| std::sync::Arc::make_mut(row).cells.get_mut(c))
                {
                    *target = written;
                }
            }
        }
        for rule in &mut self.configs.rules {
            rule.preserve_length_units(&feature_lengths, &kept, previous_unit);
        }
    }

    /// A column's current value in the design.
    pub fn config_current(&self, c: &Column) -> Option<String> {
        match c {
            // As a parameters export writes it, so that applying the cell gives back the same text.
            Column::Param(n) if self.text_param(n).is_some() => self.text_param(n).map(|p| crate::text_params::exported(&p.text, p.built)),
            Column::Param(n) => self.all_param_exprs().into_iter().find(|(m, _, _)| m == n).map(|(_, e, kind)| {
                // Feature literals are stored in base units, unlike newly typed bare
                // row cells. Capture their unit explicitly before editing in an inch design.
                if self.param(n).is_none() && kind == crate::expr::Kind::Length && self.units != "mm" && crate::expr::is_bare_number(&e) {
                    format!("{} mm", e.trim())
                } else {
                    e
                }
            }),
            Column::Suppress(id) => self.feature(*id).map(|f| f.suppressed.to_string()),
            Column::SuppressOccurrence(id) => {
                self.occurrences.iter().find(|o| o.id == *id).map(|_| self.configs.suppressed_occurrences.contains(id).to_string())
            }
            Column::SuppressJoint(id) => self.joint(*id).map(|j| j.suppressed.to_string()),
            Column::SuppressWeld(id) => self.welds.iter().find(|w| w.id == *id).map(|w| w.suppressed.to_string()),
            Column::Material(body) => Some(self.materials.get(body).cloned().unwrap_or_else(|| DEFAULT_MATERIAL.into())),
            Column::Appearance(body) => Some(self.appearances.bodies.get(body).and_then(|look| serde_json::to_string(look).ok()).unwrap_or_default()),
            Column::ComponentAppearance(id) => {
                Some(self.appearances.components.get(id).and_then(|look| serde_json::to_string(look).ok()).unwrap_or_default())
            }
            Column::FaceAppearance(target) => {
                Some(self.config_face_look(target).and_then(|look| serde_json::to_string(&look).ok()).unwrap_or_default())
            }
            Column::SuppressFolder(id) => self.folder_suppressed(*id).map(|on| on.to_string()),
        }
    }

    /// A column's display key, prefixed by its kind to distinguish targets with equal names.
    pub fn config_key(&self, c: &Column) -> String {
        match c {
            Column::Param(n) => format!("param:{n}"),
            Column::Suppress(id) => {
                // As for joints and folders: the name when it picks out this feature alone, else the id.
                let key = self
                    .feature(*id)
                    .filter(|f| {
                        !f.name.is_empty() && f.name.parse::<u64>().is_err() && self.features.iter().filter(|other| other.name == f.name).count() == 1
                    })
                    .map_or_else(|| id.to_string(), |f| f.name.clone());
                format!("suppress:{key}")
            }
            Column::SuppressOccurrence(id) => format!("suppress_occurrence:{id}"),
            Column::SuppressJoint(id) => {
                let key = self
                    .joint(*id)
                    .filter(|j| {
                        !j.name.is_empty()
                            && j.name.parse::<u64>().is_err()
                            && self.assembly.joints.iter().filter(|other| other.name == j.name).count() == 1
                    })
                    .map_or_else(|| id.to_string(), |j| j.name.clone());
                format!("suppress_joint:{key}")
            }
            // A weld by its label, else W<number>: both are unique among the design's welds.
            Column::SuppressWeld(id) => format!(
                "suppress_weld:{}",
                self.welds
                    .iter()
                    .find(|w| w.id == *id)
                    .map_or_else(|| id.to_string(), |w| w.label.clone().unwrap_or_else(|| format!("W{}", w.number)))
            ),
            Column::Material(body) => format!("material:{body}"),
            Column::Appearance(body) => format!("appearance:{body}"),
            Column::ComponentAppearance(id) => format!("component_appearance:{id}"),
            Column::FaceAppearance(target) => format!("face_appearance:{}", target.key()),
            Column::SuppressFolder(id) => {
                let unique = self
                    .timeline_group(*id)
                    .filter(|group| {
                        !group.name.is_empty()
                            && group.name.parse::<u64>().is_err()
                            && self.timeline_groups.iter().filter(|other| other.name == group.name).count() == 1
                    })
                    .map(|group| group.name.as_str());
                format!("suppress_folder:{}", unique.map(str::to_string).unwrap_or_else(|| id.to_string()))
            }
        }
    }

    /// Add a row to the configuration table, with an id of its own; at most [`MAX_ROWS`] rows.
    pub fn add_configuration_row(&mut self, name: String, cells: Vec<String>) -> Result<u64> {
        if self.configs.rows.len() >= MAX_ROWS {
            return Err(DocError::Invalid("too many rows".into()));
        }
        let in_use: BTreeSet<_> = self.configs.row_identities.values().copied().collect();
        let id = self.allocate_id()?;
        let identity = crate::ids::IdSource::seeded(row_identity_seed(id, &name)).next(&in_use)?;
        self.configs.rows.push(std::sync::Arc::new(ConfigRow { id, name, cells }));
        std::sync::Arc::make_mut(&mut self.configs.row_identities).insert(id, identity);
        Ok(id)
    }

    /// Set the design to a row's values (all or nothing).
    pub fn apply_configuration<'a>(&mut self, row: impl Into<RowKey<'a>>) -> Result<()> {
        self.apply_configuration_with_trace(row).map(|_| ())
    }

    pub fn apply_configuration_with_trace<'a>(&mut self, row: impl Into<RowKey<'a>>) -> Result<Vec<RuleTrace>> {
        let key = row.into();
        let r = self.configs.row(key).cloned().ok_or_else(|| DocError::Unknown(format!("configuration `{key}`")))?;
        let row = r.name.as_str();
        if self.configs.columns.len() > MAX_COLUMNS || self.configs.rows.len() > MAX_ROWS || r.cells.len() != self.configs.columns.len() {
            return Err(DocError::Invalid("configuration table exceeds limits or has incomplete rows".into()));
        }
        let mut next = self.clone();
        // A rule-only suppression target starts unsuppressed for each row. Configured
        // targets instead get their baseline from the row below, before ordered rules run.
        for rule in &self.configs.rules {
            if rule.enabled
                && let rules::RuleEffect::DriveSuppression { feature, .. } = rule.effect
                && !self.configs.columns.contains(&Column::Suppress(feature))
            {
                let target =
                    next.feature_mut(feature).ok_or_else(|| DocError::Unknown(format!("configuration `{row}`: feature {feature} is gone")))?;
                target.suppressed = false;
            }
        }
        let changes: Vec<(String, String)> = self
            .configs
            .columns
            .iter()
            .zip(&r.cells)
            .filter_map(|(c, v)| match c {
                Column::Param(name) => Some((name.clone(), v.clone())),
                _ => None,
            })
            .collect();
        next.change_params_atomic(&changes).map_err(|e| DocError::Invalid(format!("configuration `{row}`: {e}")))?;
        for (c, v) in self.configs.columns.iter().zip(&r.cells) {
            if v.len() > 4096 {
                return Err(DocError::Invalid("configuration value too long".into()));
            }
            match c {
                Column::Param(_) => {}
                Column::Suppress(id) => {
                    let on = suppression_cell(v)?;
                    let f = next.feature_mut(*id).ok_or_else(|| DocError::Unknown(format!("configuration `{row}`: feature {id} is gone")))?;
                    f.suppressed = on;
                }
                Column::SuppressOccurrence(id) => {
                    if !next.occurrences.iter().any(|o| o.id == *id) {
                        return Err(DocError::Unknown(format!("configuration `{row}`: occurrence {id} is gone")));
                    }
                    if suppression_cell(v)? {
                        next.configs.suppressed_occurrences.insert(*id);
                    } else {
                        next.configs.suppressed_occurrences.remove(id);
                    }
                }
                Column::SuppressJoint(id) => {
                    let on = suppression_cell(v)?;
                    let j = next.joint_mut(*id).ok_or_else(|| DocError::Unknown(format!("configuration `{row}`: joint {id} is gone")))?;
                    j.suppressed = on;
                }
                Column::SuppressWeld(id) => {
                    let on = suppression_cell(v)?;
                    let weld = next.welds.iter_mut().find(|w| w.id == *id);
                    weld.ok_or_else(|| DocError::Unknown(format!("configuration `{row}`: weld {id} is gone")))?.suppressed = on;
                }
                Column::Material(body) => match self.material_cell(v)? {
                    Some(material) => {
                        next.materials.insert(body.clone(), material);
                    }
                    None => {
                        next.materials.remove(body);
                    }
                },
                Column::Appearance(body) => match appearance_cell(v)? {
                    Some(look) => {
                        next.appearances.bodies.insert(body.clone(), look);
                    }
                    None => {
                        next.appearances.bodies.remove(body);
                    }
                },
                Column::ComponentAppearance(id) => {
                    if *id == 0 || !next.components.iter().any(|component| component.id == *id) {
                        return Err(DocError::Unknown(format!("component {id} is gone")));
                    }
                    match appearance_cell(v)? {
                        Some(look) => {
                            next.appearances.components.insert(*id, look);
                        }
                        None => {
                            next.appearances.components.remove(id);
                        }
                    }
                }
                Column::FaceAppearance(target) => {
                    next.certify_config_face(target)?;
                    next.appearances.faces.retain(|face| !target.matches(face));
                    if let Some(look) = appearance_cell(v)? {
                        next.appearances.faces.push(crate::appearance::FaceLook {
                            body: target.body.clone(),
                            point: target.point,
                            look,
                            name: Some(target.name.clone()),
                            strict_name: true,
                            certificate: target.certificate.clone(),
                        });
                    }
                }
                Column::SuppressFolder(id) => {
                    let on = suppression_cell(v)?;
                    if next.timeline_group(*id).is_none() {
                        return Err(DocError::Unknown(format!("configuration `{row}`: folder {id} is gone")));
                    }
                    let (features, joints) = next.timeline_group_contents(*id);
                    for fid in features {
                        if let Some(f) = next.feature_mut(fid) {
                            f.suppressed = on;
                        }
                    }
                    if !joints.is_empty() {
                        let joint_set: BTreeSet<u64> = joints.into_iter().collect();
                        for joint in &mut next.assembly.joints {
                            if joint_set.contains(&joint.id) {
                                joint.suppressed = on;
                            }
                        }
                    }
                }
            }
        }
        next.configs.active = Some(row.to_string());
        let trace = next.evaluate_configuration_rules()?;
        next.restore_active_configuration_body_names(None);
        // A pattern's, mirror's or moved copy's body follows its seed's new appearance, as when
        // the seed is given one by hand; a copy with an appearance of its own keeps it.
        let seeds: Vec<(&str, Option<crate::appearance::Look>)> = self
            .configs
            .columns
            .iter()
            .filter_map(|column| match column {
                Column::Appearance(body) => Some((body.as_str(), self.appearances.bodies.get(body).cloned())),
                _ => None,
            })
            .collect();
        next.propagate_copy_appearances(&seeds);
        *self = next;
        Ok(trace)
    }

    /// Feature ids whose suppression is driven by the configuration table (a feature column,
    /// a folder column containing the feature, or an enabled `DriveSuppression` rule).
    pub fn configuration_suppression_targets(&self) -> BTreeSet<u64> {
        let mut driven = BTreeSet::new();
        for column in &self.configs.columns {
            match column {
                Column::Suppress(id) => {
                    driven.insert(*id);
                }
                Column::SuppressFolder(folder) => {
                    let (features, _) = self.timeline_group_contents(*folder);
                    driven.extend(features);
                }
                _ => {}
            }
        }
        for rule in &self.configs.rules {
            if rule.enabled
                && let rules::RuleEffect::DriveSuppression { feature, .. } = rule.effect
            {
                driven.insert(feature);
            }
        }
        driven
    }

    /// Restore recorded `requested_body_names` onto active configuration-driven features whose
    /// configured peer holding or requesting the same name is suppressed in the active state, and
    /// `requested_kept_names` onto the names of the material a cut keeps (#29393) the same way.
    /// Features that still collide with an active body name keep their pinned fallback.
    /// When `scope` is `Some(ids)`, only pairs where the active candidate or its suppressed peer
    /// is in `ids` are restored (so an unrelated rule switch never renames untouched features).
    pub(crate) fn restore_active_configuration_body_names(&mut self, scope: Option<&BTreeSet<u64>>) {
        let driven = self.configuration_suppression_targets();
        if driven.len() < 2 {
            return;
        }
        let limit = self.marker.unwrap_or(self.features.len()).min(self.features.len());
        // Whether `other` holds or asks for `base`, as a body's name or a kept body's.
        let names_of = |other: &crate::Feature, base: &str| other.body_names.iter().chain(&other.kept_names).any(|n| n == base);
        let requests = |other: &crate::Feature, base: &str| other.requested_body_names.iter().chain(&other.requested_kept_names).any(|n| n == base);
        let mut claimed = BTreeSet::new();
        // Per feature: whether the names are the kept bodies', and the names restored.
        let mut updates: Vec<(u64, bool, Vec<String>)> = Vec::new();
        for feature in self.features.iter().take(limit) {
            if feature.suppressed || !driven.contains(&feature.id) || matches!(feature.kind, crate::FeatureKind::Import { .. }) {
                continue;
            }
            let in_scope = scope.is_none_or(|ids| ids.contains(&feature.id));
            for (kept, current, requested) in
                [(false, &feature.body_names, &feature.requested_body_names), (true, &feature.kept_names, &feature.requested_kept_names)]
            {
                if requested.is_empty() {
                    continue;
                }
                let mut names = current.clone();
                if names.len() < requested.len() {
                    names.resize(requested.len(), String::new());
                }
                let mut changed = false;
                for (index, base) in requested.iter().enumerate() {
                    let base = base.trim();
                    if base.is_empty() || names.get(index).is_some_and(|current| current == base) || claimed.contains(base) {
                        continue;
                    }
                    let has_suppressed_peer = self.features.iter().any(|other| {
                        other.id != feature.id
                            && other.suppressed
                            && driven.contains(&other.id)
                            && (in_scope || scope.is_some_and(|ids| ids.contains(&other.id)))
                            && (names_of(other, base) || requests(other, base))
                    });
                    if !has_suppressed_peer {
                        continue;
                    }
                    let taken_by_active =
                        self.features.iter().take(limit).any(|other| other.id != feature.id && !other.suppressed && names_of(other, base));
                    if taken_by_active {
                        continue;
                    }
                    if let Some(slot) = names.get_mut(index) {
                        *slot = base.to_string();
                        claimed.insert(base.to_string());
                        changed = true;
                    }
                }
                if changed {
                    updates.push((feature.id, kept, names));
                }
            }
        }
        for (id, kept, names) in updates {
            if let Some(feature) = self.feature_mut(id) {
                if kept {
                    feature.kept_names = names;
                } else {
                    feature.body_names = names;
                }
            }
        }
    }

    /// The suppression columns and rules naming features `ids`, held before a command deletes those
    /// features to build them again (a standard part's new size, a gear's new values), so that
    /// [`Document::restore_feature_configuration`] can give them to the features made in their place.
    pub fn hold_feature_configuration(&self, ids: &[u64]) -> HeldFeatureConfiguration {
        let columns = self
            .configs
            .columns
            .iter()
            .enumerate()
            .filter_map(|(index, column)| match column {
                Column::Suppress(id) if ids.contains(id) => {
                    Some((index, *id, self.configs.rows.iter().map(|row| (row.id, row.cells.get(index).cloned().unwrap_or_default())).collect()))
                }
                _ => None,
            })
            .collect();
        let rules = self.configs.rules.iter().filter(|rule| rule.references_features(ids)).cloned().collect();
        let folders =
            self.timeline_groups.iter().flat_map(|group| group.features.iter().filter(|id| ids.contains(id)).map(|id| (group.id, *id))).collect();
        HeldFeatureConfiguration {
            columns,
            rules,
            folders,
            column_order: self.configs.columns.clone(),
            rule_order: self.configs.rules.iter().map(|rule| rule.id.clone()).collect(),
        }
    }

    /// Put back what [`Document::hold_feature_configuration`] held, on the features `map` gives
    /// in place of the deleted ones: each column with each row's cell, and each rule, in the order
    /// the table had, and each feature in its old feature's folder. A column or rule naming a feature that is gone with no replacement in `map`,
    /// or a parameter that is gone, stays deleted.
    pub fn restore_feature_configuration(&mut self, held: HeldFeatureConfiguration, map: &BTreeMap<u64, u64>) {
        let HeldFeatureConfiguration { columns, rules, folders, column_order, rule_order } = held;
        // Each new feature goes into the folder its old feature was in, unless it is in one already.
        for (folder, old) in folders {
            let Some(&id) = map.get(&old) else { continue };
            if self.feature(id).is_none() || self.timeline_groups.iter().any(|group| group.features.contains(&id)) {
                continue;
            }
            if let Some(group) = self.timeline_groups.iter_mut().find(|group| group.id == folder) {
                group.features.push(id);
            }
        }
        let present = |id: &u64| self.feature(*id).is_some();
        let parameters: BTreeSet<String> =
            self.all_param_exprs().into_iter().map(|(name, _, _)| name).chain(self.text_params.iter().map(|p| p.name.clone())).collect();
        let columns: Vec<_> = columns
            .into_iter()
            .filter_map(|(index, old, cells)| map.get(&old).copied().filter(|id| present(id)).map(|id| (index, id, cells)))
            .collect();
        let rules: Vec<_> = rules
            .into_iter()
            .filter_map(|mut rule| {
                rule.map_features(map);
                let whole = rule.feature_references().iter().all(present) && rule.parameter_references().iter().all(|name| parameters.contains(name));
                whole.then_some(rule)
            })
            .collect();
        let table = &mut self.configs;
        // Each column's place in the table as it was: a restored column takes its old column's.
        let mut place: Vec<(Column, usize)> = Vec::new();
        for (index, id, cells) in columns {
            let column = Column::Suppress(id);
            if table.columns.contains(&column) || table.columns.len() >= MAX_COLUMNS {
                continue;
            }
            table.columns.push(column.clone());
            place.push((column, index));
            for row in &mut table.rows {
                let cell = cells.get(&row.id).cloned().unwrap_or_else(|| false.to_string());
                std::sync::Arc::make_mut(row).cells.push(cell);
            }
        }
        if !place.is_empty() {
            let rank = |column: &Column| {
                place
                    .iter()
                    .find(|(c, _)| c == column)
                    .map(|(_, index)| *index)
                    .or_else(|| column_order.iter().position(|c| c == column))
                    .unwrap_or(usize::MAX)
            };
            let mut order: Vec<usize> = (0..table.columns.len()).collect();
            order.sort_by_key(|&i| table.columns.get(i).map_or(usize::MAX, rank));
            table.columns = order.iter().filter_map(|&i| table.columns.get(i).cloned()).collect();
            for row in &mut table.rows {
                let row = std::sync::Arc::make_mut(row);
                row.cells = order.iter().filter_map(|&i| row.cells.get(i).cloned()).collect();
            }
        }
        let restored = !rules.is_empty();
        for rule in rules {
            if table.rules.len() < MAX_RULES && !table.rules.iter().any(|kept| kept.id == rule.id) {
                table.rules.push(rule);
            }
        }
        if restored {
            table.rules.sort_by_key(|rule| rule_order.iter().position(|id| *id == rule.id).unwrap_or(usize::MAX));
        }
    }

    /// The active row's values all hold in the design.
    pub fn configuration_matches(&self) -> bool {
        let Some(r) = self.configs.active_row() else { return false };
        if r.cells.len() != self.configs.columns.len() {
            return false;
        }
        let expected_with_folders =
            (!self.configs.rules.is_empty() || self.configs.columns.iter().any(|column| matches!(column, Column::SuppressFolder(_)))).then(|| {
                let mut expected = self.clone();
                expected.apply_configuration(r.id).ok().map(|()| expected)
            });
        if !self.configs.rules.is_empty() {
            let Some(Some(expected)) = expected_with_folders.as_ref() else {
                return false;
            };
            return self.configs.columns.iter().all(|column| match column {
                Column::SuppressFolder(id) => self.folder_matches(expected, *id),
                _ => self.config_current(column) == expected.config_current(column),
            });
        }
        let expected = match expected_with_folders {
            Some(Some(expected)) => Some(expected),
            Some(None) => return false,
            None => None,
        };
        self.configs.columns.iter().zip(&r.cells).all(|(c, v)| match c {
            Column::Suppress(id) => match expected.as_ref() {
                Some(expected) => self.feature(*id).is_some_and(|f| expected.feature(*id).is_some_and(|exp| f.suppressed == exp.suppressed)),
                None => suppression_cell(v).is_ok_and(|on| self.feature(*id).is_some_and(|f| f.suppressed == on)),
            },
            Column::SuppressOccurrence(id) => {
                self.occurrences.iter().any(|o| o.id == *id)
                    && suppression_cell(v).is_ok_and(|on| self.configs.suppressed_occurrences.contains(id) == on)
            }
            Column::SuppressJoint(id) => match expected.as_ref() {
                Some(expected) => self.joint(*id).is_some_and(|j| expected.joint(*id).is_some_and(|exp| j.suppressed == exp.suppressed)),
                None => suppression_cell(v).is_ok_and(|on| self.joint(*id).is_some_and(|j| j.suppressed == on)),
            },
            Column::SuppressWeld(id) => {
                let weld = |d: &Document| d.welds.iter().find(|w| w.id == *id).map(|w| w.suppressed);
                match expected.as_ref() {
                    Some(expected) => weld(self).is_some_and(|on| weld(expected) == Some(on)),
                    None => suppression_cell(v).is_ok_and(|on| weld(self) == Some(on)),
                }
            }
            Column::SuppressFolder(id) => expected.as_ref().is_some_and(|expected| self.folder_matches(expected, *id)),
            Column::Param(name) if self.text_param(name).is_some() => self.text_param(name).is_some_and(|p| {
                // Read as applying the row reads it: a text built from parameters, or a text as typed.
                let built = self.builds_text(v);
                p.built == built && p.text == if built { v.trim().to_string() } else { crate::text_params::unquote(v) }
            }),
            Column::Param(name) => {
                let kind = self
                    .features
                    .iter()
                    .find_map(|f| f.param_names.iter().position(|n| n == name).and_then(|k| f.kind.inputs().get(k).map(|input| input.2)));
                let expected = kind.map_or_else(|| v.trim().to_string(), |kind| self.with_design_unit(v, kind));
                self.config_current(c)
                    .is_some_and(|current| current.chars().filter(|c| !c.is_whitespace()).eq(expected.chars().filter(|c| !c.is_whitespace())))
            }
            Column::Material(body) => self.material_cell(v).is_ok_and(|m| self.materials.get(body) == m.as_ref()),
            Column::Appearance(body) => appearance_cell(v).is_ok_and(|look| self.appearances.bodies.get(body) == look.as_ref()),
            Column::ComponentAppearance(id) => appearance_cell(v).is_ok_and(|look| self.appearances.components.get(id) == look.as_ref()),
            Column::FaceAppearance(target) => appearance_cell(v).is_ok_and(|look| self.config_face_look(target) == look),
        })
    }

    /// Ensure `column` exists in the configuration table, backfilling existing rows with the
    /// design's current value so non-targeted rows remain unchanged. Returns the column index.
    fn ensure_config_column(&mut self, column: &Column) -> Result<usize> {
        if let Some(idx) = self.configs.columns.iter().position(|c| c == column) {
            return Ok(idx);
        }
        if self.configs.columns.len() >= MAX_COLUMNS {
            return Err(DocError::Invalid("too many columns".into()));
        }
        if let Column::SuppressFolder(id) = column {
            let (features, joints) = self.timeline_group_contents(*id);
            let overlaps = self.configs.columns.iter().any(|c| match c {
                Column::Suppress(fid) => features.contains(fid),
                Column::SuppressJoint(jid) => joints.contains(jid),
                Column::SuppressFolder(gid) => {
                    let (gf, gj) = self.timeline_group_contents(*gid);
                    gf.iter().any(|f| features.contains(f)) || gj.iter().any(|j| joints.contains(j))
                }
                _ => false,
            });
            if overlaps {
                return Err(DocError::Invalid(
                    "cannot add folder suppression column while member features or joints already have suppression columns".into(),
                ));
            }
        }
        let mut previous =
            self.config_current(column).ok_or_else(|| DocError::Unknown(format!("configuration target `{}`", self.config_key(column))))?;
        if let Column::Suppress(fid) = column
            && self.configs.rules.iter().any(|rule| {
                rule.enabled
                    && matches!(
                        rule.effect,
                        rules::RuleEffect::DriveSuppression { feature, .. } if feature == *fid
                    )
            })
        {
            previous = "false".to_string();
        }
        let idx = self.configs.columns.len();
        self.configs.columns.push(column.clone());
        for row in &mut self.configs.rows {
            std::sync::Arc::make_mut(row).cells.push(previous.clone());
        }
        Ok(idx)
    }

    /// Refuse a folder with only some of its features and joints suppressed: one value for the
    /// folder cannot keep that in the rows an edit leaves alone.
    fn whole_folder_state(&self, id: ObjectId) -> Result<()> {
        let (features, joints) = self.timeline_group_contents(id);
        let members: Vec<(&str, bool)> = features
            .iter()
            .filter_map(|id| self.feature(*id).map(|f| (f.name.as_str(), f.suppressed)))
            .chain(joints.iter().filter_map(|id| self.joint(*id).map(|j| (j.name.as_str(), j.suppressed))))
            .collect();
        let named = |on: bool| members.iter().filter(|(_, s)| *s == on).map(|(n, _)| format!("`{n}`")).collect::<Vec<_>>().join(", ");
        let (suppressed, active) = (named(true), named(false));
        if suppressed.is_empty() || active.is_empty() {
            return Ok(());
        }
        Err(DocError::Invalid(format!(
            "only some of the folder is suppressed ({suppressed}), not {active}: the other configurations cannot keep that with one value for the folder. \
             Set these one by one"
        )))
    }

    /// The columns whose value in the design is one a rule set: the rule matches, for the active
    /// row or for the design as it is now, and the design still holds what it drives. A feature a
    /// rule suppresses counts without a column of its own. None without an active row.
    fn driven_by_rules(&self) -> Vec<Column> {
        let Some(active) = self.configs.active_row().filter(|_| !self.configs.rules.is_empty()) else { return Vec::new() };
        let (mut as_row, mut as_now) = (self.clone(), self.clone());
        let as_row = as_row.apply_configuration_with_trace(active.id).ok().map(|trace| (as_row, trace));
        let as_now = as_now.evaluate_configuration_rules().ok().map(|trace| (as_now, trace));
        let mut driven = Vec::new();
        for (ruled, trace) in as_row.into_iter().chain(as_now) {
            for rule in trace.into_iter().filter(|rule| rule.matched) {
                let column = match rule.effect {
                    rules::RuleEffect::DriveParameter { parameter, .. } => Column::Param(parameter),
                    rules::RuleEffect::DriveSuppression { feature, .. } => Column::Suppress(feature),
                    _ => continue,
                };
                if !driven.contains(&column) && self.config_current(&column) == ruled.config_current(&column) {
                    driven.push(column);
                }
            }
        }
        driven
    }

    /// Whether the active row suppresses `feature` before any rule runs: by its own column or its
    /// folder's, the later one, else not.
    fn suppressed_by_active_row(&self, feature: u64) -> Result<bool> {
        let mut on = false;
        if let Some(row) = self.configs.active_row() {
            for (column, cell) in self.configs.columns.iter().zip(&row.cells) {
                let covers = match column {
                    Column::Suppress(id) => *id == feature,
                    Column::SuppressFolder(id) => self.timeline_group_contents(*id).0.contains(&feature),
                    _ => false,
                };
                if covers {
                    on = suppression_cell(cell)?;
                }
            }
        }
        Ok(on)
    }

    /// Make `edit` in the design. What a rule had set (`driven`) goes back to the active row's own
    /// value first, so that a rule the edit turns off leaves nothing behind; the rules run after.
    fn apply_scoped_edit_to_design(&mut self, edit: &ScopedConfigEdit, driven: &[Column]) -> Result<()> {
        let mut changes = Vec::new();
        for column in driven {
            match column {
                Column::Param(name) if !matches!(edit, ScopedConfigEdit::Param { name: edited, .. } if edited == name) => {
                    let at = self.configs.columns.iter().position(|c| c == column);
                    if let Some(cell) = at.and_then(|at| self.configs.active_row()?.cells.get(at)) {
                        changes.push((name.clone(), cell.clone()));
                    }
                }
                Column::Suppress(id) => {
                    let on = self.suppressed_by_active_row(*id)?;
                    if let Some(feature) = self.feature_mut(*id) {
                        feature.suppressed = on;
                    }
                }
                _ => {}
            }
        }
        if let ScopedConfigEdit::Param { name, expr } = edit {
            changes.push((name.clone(), expr.clone()));
        }
        if !changes.is_empty() {
            self.change_params_atomic(&changes)?;
        }
        match edit {
            ScopedConfigEdit::Param { .. } => {}
            ScopedConfigEdit::SuppressFeature { id, suppressed } => {
                let feature = self.feature_mut(*id).ok_or_else(|| DocError::Unknown(format!("feature {id} is gone")))?;
                feature.suppressed = *suppressed;
            }
            ScopedConfigEdit::SuppressJoint { id, suppressed } => {
                let joint = self.joint_mut(*id).ok_or_else(|| DocError::Unknown(format!("joint {id} is gone")))?;
                joint.suppressed = *suppressed;
            }
            ScopedConfigEdit::SuppressFolder { id, suppressed } => {
                if self.timeline_group(*id).is_none() {
                    return Err(DocError::Unknown(format!("folder {id} is gone")));
                }
                let (features, joints) = self.timeline_group_contents(*id);
                for fid in features {
                    if let Some(f) = self.feature_mut(fid) {
                        f.suppressed = *suppressed;
                    }
                }
                if !joints.is_empty() {
                    let joint_set: BTreeSet<u64> = joints.into_iter().collect();
                    for joint in &mut self.assembly.joints {
                        if joint_set.contains(&joint.id) {
                            joint.suppressed = *suppressed;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// Edit a parameter or a suppression in the configurations `scope` names, all or nothing. A
    /// row that is not one of them keeps its value: when the edit needs a new column, the column
    /// starts with the design's own value. Returns what the rules did to the design, if it changed.
    pub fn apply_scoped_config_edit(&mut self, edit: ScopedConfigEdit, scope: ConfigEditScope) -> Result<Vec<RuleTrace>> {
        let cell_value = edit.cell_value();
        if cell_value.len() > 4096 {
            return Err(DocError::Invalid("configuration value too long".into()));
        }
        let column = edit.column();
        let mut next = self.clone();

        let (target_indices, apply_to_design) = match scope {
            ConfigEditScope::AllConfigurations => {
                let indices = if next.configs.columns.contains(&column) { (0..next.configs.rows.len()).collect() } else { Vec::new() };
                (indices, true)
            }
            ConfigEditScope::ThisConfiguration => {
                let active_name = next.configs.active.clone().ok_or_else(|| DocError::Invalid("no configuration is active".into()))?;
                let active_idx = next
                    .configs
                    .rows
                    .iter()
                    .position(|r| r.name == active_name)
                    .ok_or_else(|| DocError::Unknown(format!("configuration `{active_name}`")))?;
                (vec![active_idx], true)
            }
            ConfigEditScope::Specify { rows } => {
                if rows.is_empty() {
                    return Err(DocError::Invalid("specify at least one configuration row".into()));
                }
                let mut indices = Vec::with_capacity(rows.len());
                for id in rows {
                    let idx = next.configs.rows.iter().position(|r| r.id == id).ok_or_else(|| DocError::Unknown(format!("configuration `{id}`")))?;
                    if !indices.contains(&idx) {
                        indices.push(idx);
                    }
                }
                let active_idx = next.configs.active.as_deref().and_then(|name| next.configs.rows.iter().position(|r| r.name == name));
                let touches_active = active_idx.is_some_and(|i| indices.contains(&i));
                (indices, touches_active)
            }
        };

        if !target_indices.is_empty() {
            if let Column::SuppressFolder(id) = &column
                && !next.configs.columns.contains(&column)
                && target_indices.len() < next.configs.rows.len()
            {
                next.whole_folder_state(*id)?;
            }
            let col_idx = next.ensure_config_column(&column)?;
            for &row_idx in &target_indices {
                if let Some(row) = next.configs.rows.get_mut(row_idx) {
                    let row = std::sync::Arc::make_mut(row);
                    if let Some(cell) = row.cells.get_mut(col_idx) {
                        *cell = cell_value.clone();
                    } else {
                        return Err(DocError::Invalid("configuration table has incomplete rows".into()));
                    }
                }
            }
        }

        // Reject feature/joint suppression edits that a later folder column would override on reactivation.
        if let Some(col_idx) = next.configs.columns.iter().position(|c| c == &column) {
            let later_folder = match &edit {
                ScopedConfigEdit::SuppressFeature { id, .. } => next.configs.columns[col_idx + 1..].iter().any(|c| match c {
                    Column::SuppressFolder(gid) => next.timeline_group_contents(*gid).0.contains(id),
                    _ => false,
                }),
                ScopedConfigEdit::SuppressJoint { id, .. } => next.configs.columns[col_idx + 1..].iter().any(|c| match c {
                    Column::SuppressFolder(gid) => next.timeline_group_contents(*gid).1.contains(id),
                    _ => false,
                }),
                _ => false,
            };
            if later_folder {
                return Err(DocError::Invalid("a later folder suppression column overrides this target; edit the folder instead".into()));
            }
        }

        let mut trace = Vec::new();
        if apply_to_design {
            let driven = self.driven_by_rules();
            next.apply_scoped_edit_to_design(&edit, &driven)?;
            if !next.configs.rules.is_empty() {
                trace = next.evaluate_configuration_rules()?;
            }
            next.restore_active_configuration_body_names(None);
        }

        if matches!(edit, ScopedConfigEdit::Param { .. }) {
            // Every row the edit changed must still go on the design, the active one too: the
            // design can differ from its row, so an edit that suits the design can leave the row
            // with a loop.
            for &row_idx in &target_indices {
                let Some(row) = next.configs.rows.get(row_idx) else { continue };
                next.clone().apply_configuration(row.id)?;
            }
            // Without a column no row changed, but every row now goes on a changed design. A row
            // that could not be used before either is not this edit's doing.
            if target_indices.is_empty() {
                for row in &next.configs.rows {
                    if let Err(e) = next.clone().apply_configuration(row.id)
                        && self.clone().apply_configuration(row.id).is_ok()
                    {
                        return Err(e);
                    }
                }
            }
        }
        *self = next;
        Ok(trace)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_snapshot_cell_storage_is_linear() {
        let mut doc = Document::new("Sharing");
        doc.configs.columns = (0..50).map(|i| Column::Param(format!("p{i}"))).collect();
        let mut snapshots = vec![doc.clone()];
        let mut allocated = 0;
        for i in 0..400 {
            doc.add_configuration_row(format!("row{i}"), vec!["1234567890".into(); 50]).unwrap();
            let previous = snapshots.last().unwrap();
            for (index, row) in doc.configs.rows.iter().enumerate() {
                let shared = previous.configs.rows.get(index).is_some_and(|old| std::sync::Arc::ptr_eq(old, row));
                if !shared {
                    allocated += row.cells.iter().map(String::len).sum::<usize>();
                }
            }
            snapshots.push(doc.clone());
        }
        assert_eq!(allocated, 400 * 50 * 10, "only newly added cells allocate storage");
        assert_eq!(snapshots[1].configs.rows.len(), 1);
        assert!(std::sync::Arc::ptr_eq(&snapshots[399].configs.rows[0], &doc.configs.rows[0]));
        let saved = serde_json::to_string(&doc.configs).unwrap();
        let reopened: ConfigTable = serde_json::from_str(&saved).unwrap();
        assert_eq!(serde_json::to_string(&reopened).unwrap(), saved);
        let old_identity = doc.configs.row_identity(doc.configs.rows[0].id);
        std::sync::Arc::make_mut(&mut doc.configs.rows[0]).cells[0] = "changed".into();
        std::sync::Arc::make_mut(&mut doc.configs.row_identities).clear();
        assert_eq!(snapshots[400].configs.rows[0].cells[0], "1234567890");
        assert_eq!(snapshots[400].configs.row_identity(doc.configs.rows[0].id), old_identity);
        assert!(std::sync::Arc::ptr_eq(&snapshots[400].configs.rows[1], &doc.configs.rows[1]));
    }

    #[test]
    fn rows_use_final_graph_and_missing_targets_never_reappear() {
        let mut d = Document::new("A");
        d.set_param("a", "1 mm", None, None).unwrap();
        d.set_param("b", "a", None, None).unwrap();
        d.configs.columns = vec![Column::Param("a".into()), Column::Param("b".into())];
        d.configs.rows.push(std::sync::Arc::new(ConfigRow { id: 1, name: "Reordered".into(), cells: vec!["b".into(), "2 mm".into()] }));
        d.apply_configuration("Reordered").unwrap();
        assert!(d.configuration_matches());
        assert_eq!(d.param_values().0["a"].v, 2.0);
        d.configs.rows.push(std::sync::Arc::new(ConfigRow { id: 2, name: "Cycle".into(), cells: vec!["b".into(), "a".into()] }));
        let before = d.clone();
        assert!(d.apply_configuration("Cycle").is_err());
        assert_eq!(d, before);
        d.params.retain(|p| p.name != "a");
        let before = d.clone();
        assert!(d.apply_configuration("Reordered").is_err());
        assert_eq!(d, before);
    }

    #[test]
    fn bulk_changes_reject_new_errors_in_unchanged_dependents() {
        let mut d = Document::new("A");
        d.set_param("length", "2 mm", None, None).unwrap();
        d.set_param("twice", "length * 2", None, None).unwrap();
        let before = d.clone();
        assert!(d.change_params_atomic(&[("length".into(), "1 / 0".into())]).is_err());
        assert_eq!(d, before);
        assert!(d.change_params_atomic(&[("length".into(), "3 mm".into()), ("length".into(), "4 mm".into())]).is_err());
        assert_eq!(d, before);
    }

    #[test]
    fn unchanged_erroneous_configured_parameter_is_a_noop_but_changed_error_rejects() {
        let mut d = Document::new("Existing broken design");
        d.set_param("width", "10 mm", None, None).unwrap();
        d.params[0].expr = "1/".into();
        d.configs.columns = vec![Column::Param("width".into())];
        d.configs.rows.push(std::sync::Arc::new(ConfigRow { id: 3, name: "Default".into(), cells: vec!["1/".into()] }));
        d.apply_configuration("Default").unwrap();
        assert!(d.configuration_matches());
        d.configs.rows.push(std::sync::Arc::new(ConfigRow { id: 4, name: "Different error".into(), cells: vec!["missing + 1".into()] }));
        let before = d.clone();
        assert!(d.apply_configuration("Different error").is_err());
        assert_eq!(d, before);
    }

    /// A row is found by its id or its name, and activating it by id names it active. A deleted
    /// row's id is never given out again (#14750).
    #[test]
    fn a_row_is_found_by_its_id_or_its_name() {
        let mut d = Document::new("A");
        d.set_param("w", "10 mm", None, None).unwrap();
        d.configs.columns.push(Column::Param("w".into()));
        let (small, large) = (d.allocate_id().unwrap(), d.allocate_id().unwrap());
        d.configs.rows.push(std::sync::Arc::new(ConfigRow { id: small, name: "Small".into(), cells: vec!["10 mm".into()] }));
        d.configs.rows.push(std::sync::Arc::new(ConfigRow { id: large, name: "Large".into(), cells: vec!["40 mm".into()] }));
        assert_eq!(d.configs.row(RowKey::Id(large)).map(|r| r.name.as_str()), Some("Large"));
        assert_eq!(d.configs.row("Small".into()).map(|r| r.id), Some(small));
        d.apply_configuration(large).unwrap();
        assert_eq!((d.configs.active.as_deref(), d.configs.active_row().map(|r| r.id)), (Some("Large"), Some(large)));
        assert!(d.configuration_matches());
        d.configs.rows.retain(|r| r.id != large);
        assert!(d.configs.active_row().is_none() && !d.configuration_matches());
        assert!(d.allocate_id().unwrap() > large, "a deleted row's id is never given again");
        let gone = d.apply_configuration(large).unwrap_err().to_string();
        assert!(gone.contains(&format!("configuration `{large}`")), "{gone}");
    }

    /// A design built twice by the same steps gives its rows the same identities (#24267); a row
    /// made under another name, or a second row, gets its own.
    #[test]
    fn configuration_row_identities_repeat_for_the_same_build_and_differ_by_name() {
        let build = |names: &[&str]| {
            let mut d = Document::new("Family");
            d.set_param("L", "25 mm", None, None).unwrap();
            d.configs.columns.push(Column::Param("L".into()));
            let ids: Vec<u64> = names.iter().map(|n| d.add_configuration_row((*n).into(), vec!["30 mm".into()]).unwrap()).collect();
            (ids.clone(), ids.iter().map(|id| d.configs.row_identity(*id).unwrap()).collect::<Vec<_>>())
        };
        let (ids, first) = build(&["Short", "Long"]);
        let (again_ids, again) = build(&["Short", "Long"]);
        assert_eq!(ids, again_ids);
        assert_eq!(first, again, "the same steps give the same identities");
        assert_ne!(first[0], first[1]);
        assert!(first.iter().all(|identity| *identity != 0));
        let (other_ids, other) = build(&["Short", "Wide"]);
        assert_eq!(other_ids, ids);
        assert_eq!(other[0], first[0]);
        assert_ne!(other[1], first[1], "another name on the same numeric id is another row");
    }

    #[test]
    fn configuration_row_identities_survive_reopen_and_distinguish_reused_numeric_ids() {
        let mut before = Document::new("Family");
        before.set_param("L", "25 mm", None, None).unwrap();
        before.configs.columns.push(Column::Param("L".into()));
        let mut first = before.clone();
        let id = first.add_configuration_row("First".into(), vec!["30 mm".into()]).unwrap();
        let identity = first.configs.row_identity(id).unwrap();
        assert_ne!(identity, 0);
        let reopened = Document::from_json(&first.to_json()).unwrap();
        assert_eq!(reopened.configs.row_identity(id), Some(identity));
        // An old snapshot can reuse the numeric id, but cannot supply this creation identity.
        let replacement = before.add_configuration_row("Replacement".into(), vec!["80 mm".into()]).unwrap();
        assert_eq!(replacement, id);
        assert_ne!(before.configs.row_identity(replacement), Some(identity));
        let mut legacy = serde_json::to_value(&first.configs).unwrap();
        legacy.as_object_mut().unwrap().remove("row_identities");
        let legacy: ConfigTable = serde_json::from_value(legacy).unwrap();
        assert_eq!(legacy.row_identity(id), None);
        assert_eq!(legacy.rows, first.configs.rows);
    }

    #[test]
    fn rows_switch_parameters() {
        let mut d = Document::new("A");
        d.set_param("w", "10 mm", None, None).unwrap();
        d.configs.columns.push(Column::Param("w".into()));
        d.configs.rows.push(std::sync::Arc::new(ConfigRow { id: 5, name: "Small".into(), cells: vec!["10 mm".into()] }));
        d.configs.rows.push(std::sync::Arc::new(ConfigRow { id: 6, name: "Large".into(), cells: vec!["40 mm".into()] }));
        d.apply_configuration("Large").unwrap();
        assert_eq!(d.config_current(&Column::Param("w".into())).as_deref(), Some("40 mm"));
        assert!(d.configuration_matches());
        d.set_param("w", "12 mm", None, None).unwrap();
        assert!(!d.configuration_matches());
        d.configs.rows.push(std::sync::Arc::new(ConfigRow { id: 7, name: "Bad".into(), cells: vec!["1/".into()] }));
        let before = d.clone();
        assert!(d.apply_configuration("Bad").is_err());
        assert_eq!(d, before, "all or nothing");
    }

    #[test]
    fn invalid_saved_appearance_rolls_back_material_and_parameters() {
        let mut d = Document::new("A");
        d.set_param("width", "10 mm", None, None).unwrap();
        d.configs.columns = vec![Column::Param("width".into()), Column::Material("Body".into()), Column::Appearance("Body".into())];
        d.configs.rows.push(std::sync::Arc::new(ConfigRow {
            id: 8,
            name: "Broken".into(),
            cells: vec!["20 mm".into(), "Steel".into(), r#"{"name":"Invalid","color":[1,2,3],"opacity":2}"#.into()],
        }));
        let before = d.clone();
        assert!(d.apply_configuration("Broken").is_err());
        assert_eq!(d, before);
        assert!(appearance_cell(r#"{"name":"Invalid","color":[1,2,3],"opacity":1e999}"#).is_err());
        assert!(appearance_cell(&"a".repeat(4097)).is_err());
        assert!(appearance_cell("default").unwrap().is_none());
    }

    fn test_joint(id: u64, name: &str, suppressed: bool) -> crate::joints::Joint {
        let origin = crate::joints::Snap::Frame { origin: cad_values::Vec3::ZERO, z: cad_values::Vec3::Z, x: None };
        crate::joints::Joint {
            id,
            name: name.into(),
            kind: crate::joints::JointKind::Rigid,
            a: crate::joints::JointOrigin::new(0, origin.clone()),
            b: crate::joints::JointOrigin::new(1, origin),
            values: Vec::new(),
            limits: Vec::new(),
            flip: false,
            offset: 0.0,
            offset_xy: [0.0; 2],
            angle: 0.0,
            suppressed,
            exprs: crate::joints::JointExprs::default(),
            captured: None,
            base_values: None,
            base_exprs: Vec::new(),
            starts_at: None,
            constraint: None,
            center_faces: false,
            dynamics: Vec::new(),
        }
    }

    #[test]
    fn suppress_joint_column_applies_matches_keys_and_cleans_up() {
        let mut d = Document::new("JointConfigs");
        d.assembly.joints.push(test_joint(10, "Angle1", false));
        d.assembly.joints.push(test_joint(11, "Dup", false));
        d.assembly.joints.push(test_joint(12, "Dup", true));
        assert_eq!(d.config_key(&Column::SuppressJoint(10)), "suppress_joint:Angle1");
        assert_eq!(d.config_key(&Column::SuppressJoint(11)), "suppress_joint:11");
        assert_eq!(d.config_key(&Column::SuppressJoint(12)), "suppress_joint:12");
        assert_eq!(d.config_current(&Column::SuppressJoint(10)).as_deref(), Some("false"));
        assert_eq!(d.config_current(&Column::SuppressJoint(12)).as_deref(), Some("true"));

        d.configs.columns = vec![Column::SuppressJoint(10), Column::SuppressJoint(11)];
        d.configs.rows = vec![
            std::sync::Arc::new(ConfigRow { id: 1, name: "Fixed".into(), cells: vec!["false".into(), "false".into()] }),
            std::sync::Arc::new(ConfigRow { id: 2, name: "Free".into(), cells: vec!["true".into(), "false".into()] }),
        ];
        d.apply_configuration("Free").unwrap();
        assert!(d.joint(10).unwrap().suppressed);
        assert!(!d.joint(11).unwrap().suppressed);
        assert!(d.configuration_matches());
        d.joint_mut(10).unwrap().suppressed = false;
        assert!(!d.configuration_matches());

        d.remove_configuration_joints(&[10]);
        assert_eq!(d.configs.columns, vec![Column::SuppressJoint(11)]);
        assert_eq!(d.configs.rows[0].cells, vec!["false"]);
        assert_eq!(d.configs.rows[1].cells, vec!["false"]);

        d.assembly.joints.retain(|j| j.id != 11);
        let before = d.clone();
        assert!(d.apply_configuration("Fixed").is_err());
        assert_eq!(d, before);
    }

    #[test]
    fn suppress_joint_numeric_name_uses_id_key_and_avoids_collisions() {
        let mut d = Document::new("JointNumericKeys");
        d.assembly.joints.push(test_joint(10, "Dup", false));
        d.assembly.joints.push(test_joint(11, "Dup", false));
        d.assembly.joints.push(test_joint(12, "10", false));
        assert_eq!(d.config_key(&Column::SuppressJoint(10)), "suppress_joint:10");
        assert_eq!(d.config_key(&Column::SuppressJoint(11)), "suppress_joint:11");
        assert_eq!(d.config_key(&Column::SuppressJoint(12)), "suppress_joint:12");
    }

    /// #33176: a row suppresses one placement and leaves the component's other placement; what
    /// only suppressed placements reach is not placed either, and a joint on one waits for it; a
    /// saved value without its column suppresses nothing; and a removed placement takes its column
    /// and cells with it.
    #[test]
    fn suppress_occurrence_column_applies_matches_keys_and_cleans_up() {
        let mut d = Document::new("OccurrenceConfigs");
        let frame = d.add_component(Some("Frame"), 0).unwrap();
        let foot = d.add_component(Some("Foot"), frame).unwrap();
        let first = d.occurrence_of(frame).unwrap().id;
        let inner = d.occurrence_of(foot).unwrap().id;
        let second = d.add_occurrence(frame, 0, crate::IDENTITY).unwrap();
        let frame = || crate::joints::Snap::Frame { origin: cad_values::Vec3::ZERO, z: cad_values::Vec3::Z, x: None };
        let mut hold = test_joint(900, "Hold", false);
        (hold.a, hold.b) = (crate::joints::JointOrigin::new(first, frame()), crate::joints::JointOrigin::new(second, frame()));
        d.assembly.joints.push(hold);
        let placed = |d: &Document| d.active_occurrences().map(|o| o.id).collect::<Vec<_>>();
        assert_eq!(placed(&d), [first, inner, second]);
        assert_eq!(d.config_key(&Column::SuppressOccurrence(second)), format!("suppress_occurrence:{second}"));
        assert_eq!(d.config_current(&Column::SuppressOccurrence(second)).as_deref(), Some("false"));
        assert_eq!(d.config_current(&Column::SuppressOccurrence(second + 100)), None);

        d.configs.columns = vec![Column::SuppressOccurrence(first), Column::SuppressOccurrence(second)];
        let row =
            |id: u64, name: &str, cells: [&str; 2]| std::sync::Arc::new(ConfigRow { id, name: name.into(), cells: cells.map(String::from).to_vec() });
        d.configs.rows = vec![row(1, "Both", ["false", "false"]), row(2, "Second only", ["true", "false"]), row(3, "None", ["true", "true"])];
        d.apply_configuration("Second only").unwrap();
        assert!(d.configuration_matches());
        assert_eq!(d.config_current(&Column::SuppressOccurrence(first)).as_deref(), Some("true"));
        // The Foot is still placed, through the second Frame, which is where its first placement
        // placed now runs; the design still has the one through the first Frame.
        assert_eq!(placed(&d), [inner, second]);
        assert_eq!((d.first_placed_path(foot), d.first_path(foot)), (vec![second, inner], vec![first, inner]));
        assert_eq!(d.active_assembly().occurrences.iter().map(|o| o.id).collect::<Vec<_>>(), [inner, second]);
        // The first Frame and the joint on it are still in the design, for the row that places it
        // again; the assembly that is solved has neither.
        assert_eq!((d.occurrences.len(), d.assembly.joints.len()), (3, 1));
        assert!(d.active_assembly().assembly.joints.is_empty());

        d.apply_configuration("None").unwrap();
        // Nothing places the Frame now, so nothing places the Foot inside it: no placement
        // stands in for the first.
        assert!(placed(&d).is_empty());
        assert_eq!(d.first_placed_path(foot), [first, inner]);
        assert!(d.active_assembly().occurrences.is_empty());
        let back = Document::from_json(&d.to_json()).unwrap();
        assert!(placed(&back).is_empty() && back.configuration_matches());

        d.apply_configuration("Both").unwrap();
        assert_eq!(placed(&d), [first, inner, second]);
        assert_eq!(d.first_placed_path(foot), [first, inner]);
        assert_eq!(d.active_assembly().assembly.joints.len(), 1);
        assert!(!d.to_json().contains("suppressed_occurrences"), "nothing suppressed, nothing saved");

        // A value whose column is gone hides nothing: no row could bring the placement back.
        d.configs.suppressed_occurrences.insert(inner);
        assert_eq!(placed(&d), [first, inner, second]);
        d.configs.suppressed_occurrences.clear();

        d.apply_configuration("Second only").unwrap();
        d.remove_occurrences(&BTreeSet::from([first]));
        assert_eq!(d.configs.columns, vec![Column::SuppressOccurrence(second)]);
        assert_eq!(d.configs.rows.iter().map(|row| row.cells.join(",")).collect::<Vec<_>>(), ["false", "false", "true"]);
        assert!(d.configs.suppressed_occurrences.is_empty());
        assert_eq!(placed(&d), [inner, second]);

        d.occurrences.retain(|o| o.id != second);
        let before = d.clone();
        assert!(d.apply_configuration("Both").is_err());
        assert_eq!(d, before);
    }

    fn test_box(d: &mut Document, name: &str) -> u64 {
        d.add_feature(
            crate::FeatureKind::Box {
                corner: ["0".into(), "0".into(), "0".into()],
                length: "10".into(),
                width: "10".into(),
                height: "10".into(),
                operation: crate::Operation::NewBody,
                centred: false,
                turn: None,
            },
            Some(name),
        )
        .unwrap()
    }

    #[test]
    fn suppress_folder_column_applies_nested_features_joints_matches_keys_and_cleans_up() {
        let mut d = Document::new("Folders");
        let f_outer = test_box(&mut d, "OuterBox");
        let f_inner = test_box(&mut d, "InnerBox");
        let j_outer = d.allocate_id().unwrap();
        let j_inner = d.allocate_id().unwrap();
        d.assembly.joints.push(test_joint(j_outer, "OuterJoint", false));
        d.assembly.joints.push(test_joint(j_inner, "InnerJoint", false));

        let g_parent = d.new_object_id().unwrap();
        let g_child = d.new_object_id().unwrap();
        let g_empty = d.new_object_id().unwrap();
        d.timeline_groups = vec![
            crate::TimelineGroup { id: g_parent, name: "Group".into(), parent: None, features: vec![f_outer], joints: vec![j_outer] },
            crate::TimelineGroup { id: g_child, name: "Nested".into(), parent: Some(g_parent), features: vec![f_inner], joints: vec![j_inner] },
            crate::TimelineGroup { id: g_empty, name: "Empty".into(), parent: None, features: vec![], joints: vec![] },
        ];

        let col_parent = Column::SuppressFolder(g_parent);
        let col_empty = Column::SuppressFolder(g_empty);
        let col_override = Column::Suppress(f_inner);
        assert_eq!(d.config_key(&col_parent), "suppress_folder:Group");
        assert_eq!(d.config_current(&col_parent).as_deref(), Some("false"));
        assert_eq!(d.config_current(&col_empty).as_deref(), Some("false"));

        // Overlapping parent folder + child feature override + empty folder.
        d.configs.columns = vec![col_parent.clone(), col_override.clone(), col_empty.clone()];
        let row_off = d.add_configuration_row("On".into(), vec!["false".into(), "false".into(), "false".into()]).unwrap();
        let row_sup = d.add_configuration_row("Suppressed".into(), vec!["true".into(), "false".into(), "true".into()]).unwrap();
        let _ = row_off;

        d.apply_configuration(row_sup).unwrap();
        assert!(d.feature(f_outer).unwrap().suppressed);
        assert!(!d.feature(f_inner).unwrap().suppressed, "later child column overrides nested feature");
        assert!(d.assembly.joints.iter().find(|j| j.id == j_outer).unwrap().suppressed);
        assert!(d.assembly.joints.iter().find(|j| j.id == j_inner).unwrap().suppressed);
        assert!(d.configuration_matches(), "matches immediately after apply despite overlapping override and empty folder");

        // Manual drift on a single nested joint or feature must make configuration_matches false even when config_current is still "false".
        d.apply_configuration("On").unwrap();
        assert!(d.configuration_matches());
        d.feature_mut(f_inner).unwrap().suppressed = true;
        assert_eq!(d.config_current(&col_parent).as_deref(), Some("false"));
        assert!(!d.configuration_matches(), "mixed folder drift is detected as modified");

        // Duplicate folder names fall back to numeric id keys.
        let g_dup = d.new_object_id().unwrap();
        d.timeline_groups.push(crate::TimelineGroup { id: g_dup, name: "Group".into(), parent: None, features: vec![], joints: vec![] });
        assert_eq!(d.config_key(&Column::SuppressFolder(g_parent)), format!("suppress_folder:{g_parent}"));
        assert_eq!(d.config_key(&Column::SuppressFolder(g_dup)), format!("suppress_folder:{g_dup}"));

        // Cleaning up a folder removes its column and cells from every row.
        d.remove_configuration_folders(&[g_parent]);
        assert_eq!(d.configs.columns, vec![col_override, col_empty]);
        assert!(d.configs.rows.iter().all(|r| r.cells.len() == 2));
    }

    #[test]
    fn suppress_folder_numeric_names_missing_subtrees_and_feature_before_folder_order() {
        let mut d = Document::new("FolderEdgeCases");
        let f_inner = test_box(&mut d, "Inner");
        let g_dup1 = d.new_object_id().unwrap();
        let g_dup2 = d.new_object_id().unwrap();
        let g_num = d.new_object_id().unwrap();
        d.timeline_groups = vec![
            crate::TimelineGroup { id: g_dup1, name: "Dup".into(), parent: None, features: vec![f_inner], joints: vec![] },
            crate::TimelineGroup { id: g_dup2, name: "Dup".into(), parent: None, features: vec![], joints: vec![] },
            crate::TimelineGroup { id: g_num, name: g_dup1.to_string(), parent: None, features: vec![], joints: vec![] },
        ];
        assert_eq!(d.config_key(&Column::SuppressFolder(g_dup1)), format!("suppress_folder:{g_dup1}"));
        assert_eq!(d.config_key(&Column::SuppressFolder(g_dup2)), format!("suppress_folder:{g_dup2}"));
        assert_eq!(d.config_key(&Column::SuppressFolder(g_num)), format!("suppress_folder:{g_num}"));
        assert!(d.timeline_group_subtree(&[ObjectId::numbered(999_999)]).is_empty());

        // [Suppress(F), SuppressFolder(G)] with [false, true]: folder wins cleanly and configuration_matches stays true.
        d.configs.columns = vec![Column::Suppress(f_inner), Column::SuppressFolder(g_dup1)];
        d.configs.rows = vec![std::sync::Arc::new(ConfigRow { id: 1, name: "FolderWins".into(), cells: vec!["false".into(), "true".into()] })];
        d.apply_configuration("FolderWins").unwrap();
        assert!(d.feature(f_inner).unwrap().suppressed);
        assert!(d.configuration_matches());

        // [SuppressFolder(G), Suppress(F)] with [true, false]: feature wins cleanly and configuration_matches stays true.
        d.configs.columns = vec![Column::SuppressFolder(g_dup1), Column::Suppress(f_inner)];
        d.configs.rows = vec![std::sync::Arc::new(ConfigRow { id: 2, name: "FeatureWins".into(), cells: vec!["true".into(), "false".into()] })];
        d.apply_configuration("FeatureWins").unwrap();
        assert!(!d.feature(f_inner).unwrap().suppressed);
        assert!(d.configuration_matches());
    }

    /// The active row is tried like the others: the design can differ from it, and an edit that
    /// suits the design can leave the row with `a = b`, `b = a`.
    #[test]
    fn a_scoped_edit_that_leaves_a_row_with_a_loop_is_refused() {
        let mut d = Document::new("Loop");
        d.set_param("a", "10 mm", None, None).unwrap();
        d.set_param("b", "a", None, None).unwrap();
        let one = d.add_configuration_row("One".into(), vec![]).unwrap();
        d.add_configuration_row("Two".into(), vec![]).unwrap();
        d.configs.active = Some("One".into());
        let edit = |name: &str, expr: &str| ScopedConfigEdit::Param { name: name.into(), expr: expr.into() };
        d.apply_scoped_config_edit(edit("b", "a"), ConfigEditScope::ThisConfiguration).unwrap();
        // The design no longer has the row's `b = a`.
        d.set_param("b", "5 mm", None, None).unwrap();
        for scope in [ConfigEditScope::ThisConfiguration, ConfigEditScope::AllConfigurations, ConfigEditScope::Specify { rows: vec![one] }] {
            let before = d.clone();
            let error = d.apply_scoped_config_edit(edit("a", "b"), scope.clone()).unwrap_err().to_string();
            assert!(error.contains("configuration `One`"), "{scope:?}: {error}");
            assert_eq!(d.configs, before.configs, "{scope:?}");
            assert_eq!(d.param("a").unwrap().expr, "10 mm", "{scope:?}");
        }
        d.apply_scoped_config_edit(edit("a", "12 mm"), ConfigEditScope::ThisConfiguration).unwrap();
        d.apply_configuration(one).unwrap();
        assert_eq!(d.param_values().0["b"].v, 12.0);
    }

    #[test]
    fn scoped_config_edit_this_all_and_specify() {
        let mut d = Document::new("ScopedEdits");
        d.set_param("width", "10 mm", None, None).unwrap();
        let boss = test_box(&mut d, "Boss");
        let default_id = d.add_configuration_row("Default".into(), vec![]).unwrap();
        let wide_id = d.add_configuration_row("Wide".into(), vec![]).unwrap();
        d.configs.active = Some("Default".into());

        // "All Configurations" on an unconfigured param edits the base design without adding a column.
        d.apply_scoped_config_edit(ScopedConfigEdit::Param { name: "width".into(), expr: "15 mm".into() }, ConfigEditScope::AllConfigurations)
            .unwrap();
        assert!(d.configs.columns.is_empty());
        assert_eq!(d.param_values().0["width"].v, 15.0);

        // "This Configuration" auto-adds the column and preserves 15 mm on the inactive "Wide" row.
        d.apply_scoped_config_edit(ScopedConfigEdit::Param { name: "width".into(), expr: "25 mm".into() }, ConfigEditScope::ThisConfiguration)
            .unwrap();
        assert_eq!(d.configs.columns, vec![Column::Param("width".into())]);
        assert_eq!(d.configs.row(RowKey::Id(default_id)).unwrap().cells, vec!["25 mm"]);
        assert_eq!(d.configs.row(RowKey::Id(wide_id)).unwrap().cells, vec!["15 mm"]);
        assert!(d.configuration_matches());

        // "Specify" targeting only the inactive row leaves the live design untouched.
        d.apply_scoped_config_edit(
            ScopedConfigEdit::SuppressFeature { id: boss, suppressed: true },
            ConfigEditScope::Specify { rows: vec![wide_id] },
        )
        .unwrap();
        assert!(!d.feature(boss).unwrap().suppressed);
        d.apply_configuration(wide_id).unwrap();
        assert!(d.feature(boss).unwrap().suppressed);
        assert_eq!(d.param_values().0["width"].v, 15.0);
    }

    /// Rules that hold from L = 90 mm on: B = 50 mm, and `Boss` suppressed. The row says
    /// L = 106 mm, B = 54 mm; `C` has a column too, but no rule. With `column`, so has `Boss`.
    fn ruled(column: bool) -> (Document, u64) {
        let mut d = Document::new("Ruled");
        for (name, value) in [("L", "106 mm"), ("B", "54 mm"), ("C", "7 mm")] {
            d.set_param(name, value, None, None).unwrap();
        }
        let boss = test_box(&mut d, "Boss");
        d.configs.columns = ["L", "B", "C"].map(|name| Column::Param(name.into())).to_vec();
        let mut cells: Vec<String> = ["106 mm", "54 mm", "7 mm"].map(String::from).to_vec();
        if column {
            d.configs.columns.push(Column::Suppress(boss));
            cells.push("false".into());
        }
        let row = d.add_configuration_row("Long".into(), cells).unwrap();
        let effects = [
            rules::RuleEffect::DriveParameter { parameter: "B".into(), expression: "50 mm".into() },
            rules::RuleEffect::DriveSuppression { feature: boss, value: true },
        ];
        for (i, effect) in effects.into_iter().enumerate() {
            d.configs.rules.push(rules::ConfigRule {
                id: format!("r{i}"),
                name: format!("Long part {i}"),
                enabled: true,
                length_unit: None,
                enforce_on_edit: false,
                condition: rules::RuleCondition::Parameter { parameter: "L".into(), operator: rules::RuleOperator::Ge, expression: "90 mm".into() },
                effect,
            });
        }
        d.apply_configuration(row).unwrap();
        assert_eq!(d.param_values().0["B"].v, 50.0);
        assert!(d.feature(boss).unwrap().suppressed);
        (d, boss)
    }

    fn set_length(d: &mut Document, value: &str) {
        let edit = ScopedConfigEdit::Param { name: "L".into(), expr: value.into() };
        d.apply_scoped_config_edit(edit, ConfigEditScope::ThisConfiguration).unwrap();
    }

    #[test]
    fn a_scoped_edit_that_turns_a_rule_off_puts_the_rows_value_back() {
        for column in [true, false] {
            let (mut d, boss) = ruled(column);
            set_length(&mut d, "58 mm");
            assert_eq!(d.param("B").unwrap().expr, "54 mm", "column {column}");
            assert!(!d.feature(boss).unwrap().suppressed, "column {column}");
            assert!(d.configuration_matches(), "column {column}");
            // On again, and an edit that leaves the rules on keeps what they set.
            for value in ["95 mm", "120 mm"] {
                set_length(&mut d, value);
                assert_eq!(d.param("B").unwrap().expr, "50 mm", "column {column}, {value}");
                assert!(d.feature(boss).unwrap().suppressed, "column {column}, {value}");
                assert!(d.configuration_matches(), "column {column}, {value}");
            }
        }
    }

    #[test]
    fn a_scoped_edit_that_turns_a_rule_off_keeps_other_changes_in_the_design() {
        // `C` differs from its row, and no rule drives it.
        let (mut d, _) = ruled(true);
        d.set_param("C", "9 mm", None, None).unwrap();
        set_length(&mut d, "58 mm");
        assert_eq!(d.param("C").unwrap().expr, "9 mm");
        assert_eq!(d.param("B").unwrap().expr, "54 mm");
        // `B` was changed by hand after the rule had set it.
        let (mut d, _) = ruled(true);
        d.set_param("B", "61 mm", None, None).unwrap();
        set_length(&mut d, "58 mm");
        assert_eq!(d.param("B").unwrap().expr, "61 mm");
    }
}
