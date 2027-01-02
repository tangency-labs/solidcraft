//! Configuration graph remapping for independent component copies.
use super::{Column, ConfigTable};
use crate::ids::ObjectId;
use crate::{DocError, Document, Result};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Default)]
pub struct ConfigCloneMaps {
    pub features: BTreeMap<u64, u64>,
    pub components: BTreeMap<u64, u64>,
    pub bodies: BTreeMap<String, String>,
    pub parameters: BTreeMap<String, String>,
}

/// Simultaneous token-reference substitution, including maps whose values are other keys.
pub(super) fn remap_expression(source: &str, parameters: &BTreeMap<String, String>) -> String {
    let refs = crate::expr::references(source);
    let mut result = source.to_string();
    let mut replacements = Vec::new();
    for (index, reference) in refs.iter().enumerate() {
        if let Some(mapped) = parameters.get(reference) {
            let mut temporary = format!("_config_clone_{index}");
            while refs.contains(&temporary) || parameters.contains_key(&temporary) || parameters.values().any(|value| value == &temporary) {
                temporary.push('_');
            }
            result = crate::expr::rename_reference(&result, reference, &temporary);
            replacements.push((temporary, mapped));
        }
    }
    for (temporary, mapped) in replacements {
        result = crate::expr::rename_reference(&result, &temporary, mapped);
    }
    result
}

/// `column` for the copies `maps` names; `None` when its target has none there (`maps` has no
/// joints, placements, welds or folders).
fn mapped_column(column: &Column, maps: &ConfigCloneMaps) -> Option<Column> {
    match column {
        Column::Param(name) => maps.parameters.get(name).cloned().map(Column::Param),
        Column::Suppress(id) => maps.features.get(id).copied().map(Column::Suppress),
        Column::SuppressJoint(_) | Column::SuppressOccurrence(_) | Column::SuppressWeld(_) => None,
        Column::Material(name) => maps.bodies.get(name).cloned().map(Column::Material),
        Column::Appearance(name) => maps.bodies.get(name).cloned().map(Column::Appearance),
        Column::ComponentAppearance(id) => maps.components.get(id).copied().map(Column::ComponentAppearance),
        Column::SuppressFolder(_) => None,
        Column::FaceAppearance(target) => maps.bodies.get(&target.body).zip(maps.features.get(&target.origin_feature)).map(|(body, origin)| {
            let mut target = target.clone();
            target.body = body.clone();
            target.name = crate::persistent_name::map_features(&target.name, &maps.features).unwrap_or_else(|| target.name.clone());
            target.origin_feature = *origin;
            if let Some(certificate) = &mut target.certificate {
                certificate.remap_features(&maps.features);
            }
            Column::FaceAppearance(target)
        }),
    }
}

impl ConfigTable {
    /// The parameters the table names, each once: those of its columns, those their cells read,
    /// and those its rules read and set.
    pub fn parameter_names(&self) -> Vec<String> {
        let mut names = BTreeSet::new();
        for (index, column) in self.columns.iter().enumerate() {
            if let Column::Param(name) = column {
                names.insert(name.clone());
                names.extend(self.rows.iter().filter_map(|row| row.cells.get(index)).flat_map(|cell| crate::expr::references(cell)));
            }
        }
        names.extend(self.rules.iter().flat_map(|rule| rule.parameter_references()));
        names.into_iter().collect()
    }

    /// Append mapped columns/cells/rules atomically; source targets and active row remain intact.
    pub fn clone_targets(&mut self, maps: &ConfigCloneMaps) -> Result<()> {
        if maps.features.values().chain(maps.components.values()).any(|id| *id == 0)
            || maps.parameters.values().any(|name| crate::Document::param_name_problem(name).is_some())
            || maps.bodies.values().any(|name| name.is_empty() || name.chars().count() > 128)
        {
            return Err(DocError::Invalid("invalid configuration clone identity mapping".into()));
        }
        if self.columns.len() > super::MAX_COLUMNS
            || self.rows.len() > super::MAX_ROWS
            || self.rules.len() > super::MAX_RULES
            || self.rows.iter().any(|row| row.cells.len() != self.columns.len())
        {
            return Err(DocError::Invalid("cannot clone an incomplete configuration table".into()));
        }
        let mut next = self.clone();
        for (index, column) in self.columns.iter().enumerate() {
            if let Column::FaceAppearance(target) = column
                && maps.bodies.contains_key(&target.body)
                && !maps.features.contains_key(&target.origin_feature)
            {
                return Err(DocError::Invalid(format!(
                    "cannot copy configured face `{}`: imported foreign body has no certified cloned lineage",
                    target.name
                )));
            }
            let mapped = mapped_column(column, maps);
            if let Some(mapped) = mapped {
                if mapped == *column {
                    continue;
                }
                if next.columns.iter().any(|column| {
                    *column == mapped
                        || matches!((column,&mapped),(Column::FaceAppearance(a),Column::FaceAppearance(b)) if a.body == b.body && a.name == b.name)
                }) {
                    return Err(DocError::Invalid("configuration copy target collides with an existing column".into()));
                }
                if next.columns.len() >= super::MAX_COLUMNS {
                    return Err(DocError::Invalid("configuration copy exceeds column limit".into()));
                }
                next.columns.push(mapped);
                for (source, destination) in self.rows.iter().zip(&mut next.rows) {
                    let value = source.cells.get(index).cloned().unwrap_or_default();
                    let value = if matches!(column, Column::Param(_)) { remap_expression(&value, &maps.parameters) } else { value };
                    if value.len() > 4096 {
                        return Err(DocError::Invalid("configuration copied value exceeds length limit".into()));
                    }
                    std::sync::Arc::make_mut(destination).cells.push(value);
                }
            }
        }
        // The ids taken so far, looked up rather than scanned: copies of rules whose ids share
        // their first 40 characters try one id after another.
        let mut taken: BTreeSet<String> = next.rules.iter().map(|rule| rule.id.clone()).collect();
        for rule in &self.rules {
            if let Some(mut copied) = rule.clone_for_targets(maps) {
                if next.rules.len() >= super::MAX_RULES {
                    return Err(DocError::Invalid("configuration copy exceeds rule limit".into()));
                }
                let stem: String = rule.id.chars().take(40).collect();
                copied.id = (1..=super::MAX_RULES + 1)
                    .map(|i| format!("{stem}_copy{i}"))
                    .find(|id| !taken.contains(id))
                    .ok_or_else(|| DocError::Invalid("no configuration rule ID available".into()))?;
                taken.insert(copied.id.clone());
                copied.name = format!("{} (copy)", rule.name.chars().take(120).collect::<String>());
                next.rules.push(copied);
            }
        }
        super::validate_rules_json(&serde_json::json!({"configs":{"rules":next.rules}}))?;
        *self = next;
        Ok(())
    }
}

impl Document {
    /// Give this design, which has no configuration table, the table of `source`, another design
    /// whose history was copied into this one: its columns for the copies `maps` and `joints`
    /// name, its rows (with ids of this design), its active row and its rules. Returns what has
    /// no copy here and was left out, each column and rule named.
    pub fn import_configuration_table(&mut self, source: &Document, maps: &ConfigCloneMaps, joints: &BTreeMap<u64, u64>) -> Result<Vec<String>> {
        let table = &source.configs;
        if !self.configs.is_empty() {
            return Err(DocError::Invalid("this design has a configuration table already".into()));
        }
        if table.columns.len() > super::MAX_COLUMNS
            || table.rows.len() > super::MAX_ROWS
            || table.rules.len() > super::MAX_RULES
            || table.rows.iter().any(|row| row.cells.len() != table.columns.len())
        {
            return Err(DocError::Invalid("cannot copy an incomplete configuration table".into()));
        }
        // A name an expression reads that has no copy would read this design's own, or nothing.
        let uncopied = |expression: &str| crate::expr::references(expression).iter().any(|name| !maps.parameters.contains_key(name));
        let mut left_out = Vec::new();
        let mut kept = Vec::new();
        let mut columns = Vec::new();
        for (index, column) in table.columns.iter().enumerate() {
            let mapped = match column {
                Column::SuppressJoint(id) => joints.get(id).copied().map(Column::SuppressJoint),
                Column::Param(_) if table.rows.iter().any(|row| row.cells.get(index).is_some_and(|cell| uncopied(cell))) => None,
                _ => mapped_column(column, maps),
            };
            match mapped {
                Some(mapped) => {
                    kept.push(index);
                    columns.push(mapped);
                }
                None => {
                    let key = match column {
                        Column::SuppressOccurrence(id) => source
                            .occurrences
                            .iter()
                            .find(|o| o.id == *id)
                            .map_or_else(|| source.config_key(column), |o| format!("suppress_occurrence:{}", o.name)),
                        _ => source.config_key(column),
                    };
                    left_out.push(format!("column `{key}`"));
                }
            }
        }
        let mut next = self.clone();
        for row in &table.rows {
            let mut cells = Vec::with_capacity(columns.len());
            for (&index, column) in kept.iter().zip(&columns) {
                let value = row.cells.get(index).cloned().unwrap_or_default();
                let value = if matches!(column, Column::Param(_)) { remap_expression(&value, &maps.parameters) } else { value };
                if value.len() > 4096 {
                    return Err(DocError::Invalid("configuration copied value exceeds length limit".into()));
                }
                cells.push(value);
            }
            next.add_configuration_row(row.name.clone(), cells)?;
        }
        next.configs.columns = columns;
        next.configs.active = table.active.clone();
        for rule in &table.rules {
            let whole = rule.feature_references().iter().all(|id| maps.features.contains_key(id))
                && rule.parameter_references().iter().all(|name| maps.parameters.contains_key(name));
            match rule.clone_for_targets(maps).filter(|_| whole) {
                Some(copied) => next.configs.rules.push(copied),
                None => left_out.push(format!("rule `{}`", rule.name)),
            }
        }
        super::validate_rules_json(&serde_json::json!({"configs":{"rules":next.configs.rules}}))?;
        *self = next;
        Ok(left_out)
    }

    /// Give each copied feature, placement and joint the suppression column its original has that
    /// [`ConfigTable::clone_targets`] can't add (each map is old id to the copy's), so the rows drive
    /// the copy as they drive the original. A feature or a joint takes the cell of the last column, in
    /// table order, that sets the original, whether its own or a folder column holding it, as
    /// activation applies them; the copy isn't in the folder, so it takes a column of its own. A
    /// placement takes its own column's cells, and is suppressed, or at rest, now if the original is.
    /// The copies get their ids only as they are made, so this comes after
    /// [`ConfigTable::clone_targets`].
    pub fn clone_suppression_configs(
        &mut self,
        features: &BTreeMap<u64, u64>,
        occurrences: &BTreeMap<u64, u64>,
        joints: &BTreeMap<u64, u64>,
    ) -> Result<()> {
        let folders: BTreeMap<ObjectId, (BTreeSet<u64>, BTreeSet<u64>)> = self
            .configs
            .columns
            .iter()
            .filter_map(|column| match column {
                Column::SuppressFolder(id) => {
                    let (features, joints) = self.timeline_group_contents(*id);
                    Some((*id, (features.into_iter().collect(), joints.into_iter().collect())))
                }
                _ => None,
            })
            .collect();
        let held = |id: &ObjectId| folders.get(id);
        for (&original, &copy) in features {
            if self.configs.patterns_to_place.contains(&original) {
                self.configs.patterns_to_place.insert(copy);
            }
            self.configs.clone_driven_column(Column::Suppress(copy), |column| match column {
                Column::Suppress(id) => *id == original,
                Column::SuppressFolder(id) => held(id).is_some_and(|(features, _)| features.contains(&original)),
                _ => false,
            })?;
        }
        for (&original, &copy) in occurrences {
            self.configs.clone_driven_column(Column::SuppressOccurrence(copy), |column| *column == Column::SuppressOccurrence(original))?;
            for applied in [&mut self.configs.suppressed_occurrences, &mut self.configs.resting_copies] {
                if applied.contains(&original) {
                    applied.insert(copy);
                }
            }
        }
        for (&original, &copy) in joints {
            self.configs.clone_driven_column(Column::SuppressJoint(copy), |column| match column {
                Column::SuppressJoint(id) => *id == original,
                Column::SuppressFolder(id) => held(id).is_some_and(|(_, joints)| joints.contains(&original)),
                _ => false,
            })?;
        }
        Ok(())
    }
}

impl ConfigTable {
    /// Give `copy` in every row the cell of the last column that `drives` its original: a new column,
    /// or the one [`ConfigTable::clone_targets`] added, where a later folder column wins over it.
    fn clone_driven_column(&mut self, copy: Column, drives: impl Fn(&Column) -> bool) -> Result<()> {
        let Some(driver) = self.columns.iter().rposition(drives) else { return Ok(()) };
        if self.rows.iter().any(|row| row.cells.len() != self.columns.len()) {
            return Err(DocError::Invalid("cannot clone an incomplete configuration table".into()));
        }
        let at = match self.columns.iter().position(|column| *column == copy) {
            Some(at) => at,
            None => {
                if self.columns.len() >= super::MAX_COLUMNS {
                    return Err(DocError::Invalid("configuration copy exceeds column limit".into()));
                }
                self.columns.push(copy);
                for row in &mut self.rows {
                    std::sync::Arc::make_mut(row).cells.push(String::new());
                }
                self.columns.len() - 1
            }
        };
        for row in &mut self.rows {
            let value = row.cells.get(driver).cloned().unwrap_or_default();
            if let Some(cell) = std::sync::Arc::make_mut(row).cells.get_mut(at) {
                *cell = value;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{ConfigFaceTarget, ConfigRow, ConfigRule, RuleCondition, RuleEffect};
    /// #46573: what a row did to a pattern and its copies holds for the duplicate too.
    #[test]
    fn a_duplicate_takes_the_copies_at_rest_and_the_patterns_still_to_place() {
        let mut d = Document::new("duplicate");
        d.configs.patterns_to_place = BTreeSet::from([3, 4]);
        d.configs.resting_copies = BTreeSet::from([5, 6]);
        d.clone_suppression_configs(&BTreeMap::from([(3, 13), (8, 18)]), &BTreeMap::from([(5, 15), (9, 19)]), &BTreeMap::new()).unwrap();
        assert_eq!(d.configs.patterns_to_place, BTreeSet::from([3, 4, 13]));
        assert_eq!(d.configs.resting_copies, BTreeSet::from([5, 6, 15]));
    }

    #[test]
    fn clone_preserves_source_variations_and_remaps_only_typed_targets_and_tokens() {
        let mut table = ConfigTable {
            columns: vec![
                Column::Param("d1".into()),
                Column::Param("d2".into()),
                Column::Appearance("Old".into()),
                Column::ComponentAppearance(2),
                Column::FaceAppearance(ConfigFaceTarget {
                    body: "Old".into(),
                    origin_feature: 3,
                    name: "F3:+z".into(),
                    point: cad_values::Vec3::new(1., 1., 2.),
                    certificate: None,
                }),
            ],
            rows: vec![std::sync::Arc::new(ConfigRow {
                id: 1,
                name: "Default".into(),
                cells: vec!["d1 * 2 + d2".into(), "4 mm".into(), "d1".into(), String::new(), String::new()],
            })],
            active: Some("Default".into()),
            rules: vec![ConfigRule {
                id: "Rule1".into(),
                name: "Rule1".into(),
                enabled: true,
                length_unit: Some("mm".into()),
                enforce_on_edit: false,
                condition: RuleCondition::Suppression { feature: 3, value: false },
                effect: RuleEffect::DriveParameter { parameter: "d1".into(), expression: "d2 * 2 + d1".into() },
            }],
            ..Default::default()
        };
        let original = table.clone();
        let maps = ConfigCloneMaps {
            features: BTreeMap::from([(3, 7)]),
            components: BTreeMap::from([(2, 8)]),
            bodies: BTreeMap::from([("Old".into(), "New".into())]),
            parameters: BTreeMap::from([("d1".into(), "copy_d1".into()), ("d2".into(), "copy_d2".into())]),
        };
        table.clone_targets(&maps).unwrap();
        assert_eq!(&table.columns[..5], &original.columns);
        assert_eq!(&table.rows[0].cells[..5], &original.rows[0].cells);
        assert_eq!(table.columns[5], Column::Param("copy_d1".into()));
        assert_eq!(table.rows[0].cells[5], "copy_d1 * 2 + copy_d2");
        assert_eq!(table.rows[0].cells[7], "d1"); // appearance strings are never parameter expressions
        assert_eq!(table.columns[8], Column::ComponentAppearance(8));
        let Column::FaceAppearance(face) = &table.columns[9] else { panic!() };
        assert_eq!(face.name, "F7:+z");
        assert_eq!(face.body, "New");
        assert_eq!(table.rules[0], original.rules[0]);
        assert!(
            matches!(&table.rules[1].effect,RuleEffect::DriveParameter{parameter,expression} if parameter=="copy_d1" && expression=="copy_d2 * 2 + copy_d1")
        );
        assert!(matches!(table.rules[1].condition, RuleCondition::Suppression { feature: 7, .. }));
        assert_eq!(table.active, original.active);
        let chained = BTreeMap::from([("d1".into(), "d2".into()), ("d2".into(), "d3".into())]);
        assert_eq!(remap_expression("d1 * 2 + d2", &chained), "d2 * 2 + d3");
        let collision = ConfigCloneMaps { parameters: chained, ..Default::default() };
        let mut original_copy = original.clone();
        assert!(original_copy.clone_targets(&collision).is_err());
        assert_eq!(original_copy, original);
    }
    /// A parameter many cells read is named once: the copy counts each name against its limit.
    #[test]
    fn a_table_names_each_parameter_once() {
        let mut source = Document::default();
        source.configs.columns = vec![Column::Param("w".into()), Column::Param("h".into())];
        for row in ["Small", "Large"] {
            source.add_configuration_row(row.into(), vec!["base + 1 mm".into(), "base".into()]).unwrap();
        }
        assert_eq!(source.configs.parameter_names(), ["base", "h", "w"]);
    }

    /// The welds of a linked design are not copied, so a column that suppresses one is left out and
    /// named, and the cells after it stay with their columns.
    #[test]
    fn an_imported_table_leaves_out_and_names_a_weld_column() {
        let mut source = Document::default();
        source.configs.columns = vec![Column::SuppressWeld(7), Column::Param("w".into())];
        source.add_configuration_row("Small".into(), vec!["true".into(), "10 mm".into()]).unwrap();
        source.add_configuration_row("Large".into(), vec!["false".into(), "40 mm".into()]).unwrap();
        let maps = ConfigCloneMaps { parameters: BTreeMap::from([("w".into(), "w_2".into())]), ..Default::default() };
        let mut target = Document::default();
        let left_out = target.import_configuration_table(&source, &maps, &BTreeMap::new()).unwrap();
        assert_eq!(left_out, ["column `suppress_weld:7`"]);
        assert_eq!(target.configs.columns, [Column::Param("w_2".into())]);
        let rows: Vec<_> = target.configs.rows.iter().map(|row| (row.name.as_str(), row.cells.as_slice())).collect();
        assert_eq!(rows, [("Small", &["10 mm".to_string()][..]), ("Large", &["40 mm".to_string()][..])]);
    }
    #[test]
    fn foreign_strict_lineage_failure_is_atomic() {
        let mut table = ConfigTable {
            columns: vec![
                Column::Param("width".into()),
                Column::FaceAppearance(ConfigFaceTarget {
                    body: "Foreign".into(),
                    origin_feature: 3,
                    name: "F3:+z".into(),
                    point: cad_values::Vec3::ZERO,
                    certificate: None,
                }),
            ],
            rows: vec![std::sync::Arc::new(ConfigRow { id: 2, name: "Default".into(), cells: vec!["2 mm".into(), String::new()] })],
            ..Default::default()
        };
        let original = table.clone();
        let maps = ConfigCloneMaps {
            bodies: BTreeMap::from([("Foreign".into(), "Copied".into())]),
            parameters: BTreeMap::from([("width".into(), "copied_width".into())]),
            ..Default::default()
        };
        assert!(table.clone_targets(&maps).unwrap_err().to_string().contains("certified"));
        assert_eq!(table, original);
    }
}
