//! Stored parameters and stable entity ids for editing an existing sketch pattern.

use serde::{Deserialize, Serialize};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::Vec2;

use crate::{ConstraintKind, Curve, CurveKind, Sketch, SketchError};

/// Placement relative to the original, along a pattern direction's oriented line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PatternAlignment {
    Left,
    Center,
    #[default]
    Right,
}

impl PatternAlignment {
    /// Slot zero is always the original. Center alternates sides to retain stable copy ids.
    pub fn multiplier(self, index: usize, reversed: bool) -> f64 {
        let value = match self {
            Self::Left => -(index as f64),
            Self::Right => index as f64,
            Self::Center if index.is_multiple_of(2) => -((index / 2) as f64),
            Self::Center => index.div_ceil(2) as f64,
        };
        if reversed { -value } else { value }
    }
}

/// What a rectangular pattern direction is given, the rest worked out (#8523).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PatternDistance {
    /// The count and the spacing between neighbours.
    #[default]
    CountSpacing,
    /// The count and the extent from the first copy to the last: the spacing is the extent
    /// divided by one less than the count.
    CountExtent,
    /// The spacing and the extent: as many evenly spaced copies as fit in the extent.
    SpacingExtent,
    /// The count and a list of spacings, used in turn and from the start again.
    CountList,
}

impl PatternDistance {
    pub fn is_default(&self) -> bool {
        *self == Self::CountSpacing
    }

    /// The word the command and the design file use.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CountSpacing => "count_spacing",
            Self::CountExtent => "count_extent",
            Self::SpacingExtent => "spacing_extent",
            Self::CountList => "count_list",
        }
    }

    /// Read [`PatternDistance::as_str`]'s word.
    pub fn from_word(word: &str) -> Option<Self> {
        [Self::CountSpacing, Self::CountExtent, Self::SpacingExtent, Self::CountList].into_iter().find(|d| d.as_str() == word)
    }

    /// Whether the count is given (else worked out from the spacing and the extent).
    pub fn uses_count(self) -> bool {
        self != Self::SpacingExtent
    }

    /// Whether one spacing is given (else worked out from the count and the extent, or the
    /// list's first).
    pub fn uses_spacing(self) -> bool {
        matches!(self, Self::CountSpacing | Self::SpacingExtent)
    }

    /// Whether an extent is given.
    pub fn uses_extent(self) -> bool {
        matches!(self, Self::CountExtent | Self::SpacingExtent)
    }

    /// Whether a list of spacings is given.
    pub fn uses_list(self) -> bool {
        self == Self::CountList
    }
}

/// How one direction of a rectangular sketch pattern is set when it is not by count and spacing
/// (#23878), as a solid Rectangular Pattern's direction is. The pattern's `count` and `spacing`
/// always hold what the direction came to, so everything that reads them sees the copies as
/// placed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SketchPatternRow {
    /// What the direction is given: the rest is worked out.
    #[serde(default, skip_serializing_if = "PatternDistance::is_default")]
    pub distance: PatternDistance,
    /// The distance from the original to the last copy, a length expression. Kept when the distance
    /// type doesn't use it, so switching back finds it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extent: Option<String>,
    /// The gaps between neighbours going out from the original, length expressions used in turn
    /// and from the start again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spacing_list: Vec<String>,
    /// Spacing and extent: one more copy exactly at the extent's end when the spacing doesn't
    /// divide it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub copy_at_end: bool,
    /// Where each slot stands along the direction, the original's (zero) first, when the gaps
    /// are not all the spacing (a spacing list, a copy at the end). Empty: slot `i` stands at
    /// the spacing times the alignment's multiplier.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub offsets: Vec<f64>,
}

impl SketchPatternRow {
    /// Count and spacing with nothing else kept: what every pattern saved before #23878 has.
    pub fn is_plain(&self) -> bool {
        *self == Self::default()
    }

    /// The length expressions the row holds: its extent and its spacing list.
    pub fn expressions(&self) -> impl Iterator<Item = &String> {
        self.extent.iter().chain(&self.spacing_list)
    }

    /// [`SketchPatternRow::expressions`], to rewrite (a renamed parameter).
    pub fn expressions_mut(&mut self) -> impl Iterator<Item = &mut String> {
        self.extent.iter_mut().chain(&mut self.spacing_list)
    }

    fn valid(&self, count: usize) -> bool {
        let text = |e: &String| !e.trim().is_empty() && e.len() <= 4096;
        self.spacing_list.len() <= 500
            && self.expressions().all(text)
            && (self.offsets.is_empty() || self.offsets.len() == count)
            && self.offsets.iter().all(|v| v.is_finite() && v.abs() <= crate::MAX_COORD)
            && self.offsets.first().is_none_or(|v| *v == 0.0)
    }

    /// Where slot `index` stands along the direction.
    fn offset(&self, index: usize, spacing: f64, alignment: PatternAlignment, reversed: bool) -> f64 {
        self.offsets.get(index).copied().unwrap_or_else(|| spacing * alignment.multiplier(index, reversed))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SketchPatternKind {
    Circular {
        center: String,
        count: usize,
        angle: f64,
        #[serde(default)]
        alignment: PatternAlignment,
        #[serde(default)]
        reversed: bool,
    },
    Rectangular {
        dir: Vec2,
        #[serde(default)]
        dir2: Option<Vec2>,
        #[serde(default)]
        direction: Option<String>,
        #[serde(default)]
        direction2: Option<String>,
        count: usize,
        spacing: f64,
        count2: usize,
        spacing2: f64,
        #[serde(default)]
        alignment: PatternAlignment,
        #[serde(default)]
        alignment2: PatternAlignment,
        #[serde(default)]
        reversed: bool,
        #[serde(default)]
        reversed2: bool,
        /// How the first direction is set when not by count and spacing. Boxed: few patterns
        /// have one, and the kind is copied and compared at every solve.
        #[serde(default, skip_serializing_if = "SketchPatternRow::is_plain")]
        row: Box<SketchPatternRow>,
        /// The same for the second direction.
        #[serde(default, skip_serializing_if = "SketchPatternRow::is_plain")]
        row2: Box<SketchPatternRow>,
    },
}

impl SketchPatternKind {
    /// The two directions' rows of a rectangular pattern.
    pub fn rows(&self) -> Option<[&SketchPatternRow; 2]> {
        match self {
            Self::Rectangular { row, row2, .. } => Some([row.as_ref(), row2.as_ref()]),
            Self::Circular { .. } => None,
        }
    }

    /// The rows' length expressions with the name of the input each one is: `extent`,
    /// `spacing_list`, and `extent2`, `spacing_list2` for the second direction.
    pub fn row_inputs(&self) -> impl Iterator<Item = (&str, &String)> {
        let names = [("extent", "spacing_list"), ("extent2", "spacing_list2")];
        self.rows()
            .into_iter()
            .flatten()
            .zip(names)
            .flat_map(|(row, (extent, list))| row.extent.iter().map(move |e| (extent, e)).chain(row.spacing_list.iter().map(move |e| (list, e))))
    }

    /// The length expressions the rows hold, beside the pattern's `expressions`.
    pub fn row_expressions(&self) -> impl Iterator<Item = &String> {
        self.rows().into_iter().flatten().flat_map(SketchPatternRow::expressions)
    }

    /// [`SketchPatternKind::row_expressions`], to rewrite (a renamed parameter).
    pub fn row_expressions_mut(&mut self) -> impl Iterator<Item = &mut String> {
        let rows = match self {
            Self::Rectangular { row, row2, .. } => Some([row.as_mut(), row2.as_mut()]),
            Self::Circular { .. } => None,
        };
        rows.into_iter().flatten().flat_map(SketchPatternRow::expressions_mut)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PatternInstance {
    pub index: [usize; 2],
    pub curves: Vec<String>,
    /// Seed point id and instance point id, in the order used to create the copy.
    pub points: Vec<(String, String)>,
    pub constraints: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SketchPattern {
    pub id: String,
    pub entities: Vec<String>,
    pub kind: SketchPatternKind,
    /// Authored circular Quantity expression; absent for legacy and fixed-count patterns.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count_expression: Option<String>,
    pub instances: Vec<PatternInstance>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub expressions: std::collections::BTreeMap<String, String>,
}

impl SketchPattern {
    /// Resolve an evaluated circular Quantity with the dialog's whole-number tolerance.
    pub fn circular_quantity(value: f64) -> Result<usize, SketchError> {
        let count = value.round();
        if !value.is_finite() || !(1.0..=500.0).contains(&value) || count < 2.0 || (value - count).abs() > 1e-9 {
            return Err(SketchError::Invalid("circular pattern Quantity must be a whole number from 2 to 500".into()));
        }
        Ok(count as usize)
    }

    /// Whether an expression sets any of the pattern's inputs, so it follows the parameters.
    pub fn has_expressions(&self) -> bool {
        self.count_expression.is_some() || !self.expressions.is_empty() || self.kind.row_expressions().next().is_some()
    }

    pub fn contains(&self, entity: &str) -> bool {
        self.entities.iter().any(|id| id == entity)
            || self
                .instances
                .iter()
                .any(|instance| instance.curves.iter().any(|id| id == entity) || instance.points.iter().any(|(_, id)| id == entity))
            || matches!(&self.kind, SketchPatternKind::Circular { center, .. } if center == entity)
            || matches!(&self.kind, SketchPatternKind::Rectangular { direction, direction2, .. }
                if direction.as_deref() == Some(entity) || direction2.as_deref() == Some(entity))
    }
}

impl Sketch {
    /// Rebuild a circular Quantity while retaining surviving copy ids.
    pub fn resize_circular_pattern(&mut self, id: &str, count: usize) -> Result<(), SketchError> {
        if !(2..=500).contains(&count) {
            return Err(SketchError::Invalid("circular pattern Quantity must be 2…500".into()));
        }
        self.validate_patterns()?;
        let index = self.patterns.iter().position(|p| p.id == id).ok_or_else(|| SketchError::Invalid("missing sketch pattern".into()))?;
        let mut kind = self.patterns.get(index).ok_or_else(|| SketchError::Invalid("missing sketch pattern".into()))?.kind.clone();
        let SketchPatternKind::Circular { count: previous, .. } = &mut kind else {
            return Err(SketchError::Invalid("Quantity expression requires a circular pattern".into()));
        };
        if *previous == count {
            return Ok(());
        }
        *previous = count;
        self.update_pattern(index, kind)
    }

    /// Change the source entities of an existing rectangular sketch pattern.
    ///
    /// Surviving seed/copy pairs and their solver relations keep their stable IDs. Copies for
    /// removed seeds are discarded, and copies for newly selected seeds are created at every
    /// surviving pattern slot. Selection from the pattern's own generated geometry is rejected.
    pub fn update_pattern_entities(&mut self, id: &str, entity_ids: Vec<String>, kind: SketchPatternKind) -> Result<(), SketchError> {
        let mut candidate = self.clone();
        candidate.update_pattern_entities_inner(id, entity_ids, kind)?;
        *self = candidate;
        Ok(())
    }

    fn update_pattern_entities_inner(&mut self, id: &str, entity_ids: Vec<String>, kind: SketchPatternKind) -> Result<(), SketchError> {
        let index = self.patterns.iter().position(|pattern| pattern.id == id).ok_or_else(|| SketchError::Invalid("missing sketch pattern".into()))?;
        let original = self.patterns.get(index).cloned().ok_or_else(|| SketchError::Invalid("missing sketch pattern".into()))?;
        let SketchPatternKind::Rectangular { .. } = &original.kind else {
            return Err(SketchError::Invalid("only rectangular pattern source entities can be changed".into()));
        };
        if entity_ids.is_empty() || entity_ids.len() > crate::MAX_CURVES + crate::MAX_POINTS {
            return Err(SketchError::Invalid("a rectangular pattern needs at least one valid source entity".into()));
        }
        let mut unique = std::collections::BTreeSet::new();
        if entity_ids.iter().any(|id| id.is_empty() || id.len() > 512 || !unique.insert(id.as_str())) {
            return Err(SketchError::Invalid("pattern source entities must be unique valid IDs".into()));
        }
        if entity_ids == original.entities {
            return self.update_pattern(index, kind);
        }

        let pattern_curve_ids = |ids: &[String]| -> Vec<String> {
            let curves: Vec<_> = ids.iter().filter_map(|id| self.curve_index(id)).collect();
            let spline_ids: std::collections::BTreeSet<_> = curves
                .iter()
                .filter_map(|index| self.curves.get(*index))
                .filter(|curve| matches!(curve.kind, CurveKind::Spline { .. }))
                .map(|curve| curve.id.as_str())
                .collect();
            let mut all = curves.clone();
            let mut seen: std::collections::BTreeSet<_> = all.iter().copied().collect();
            all.extend(
                self.curves
                    .iter()
                    .enumerate()
                    .filter_map(|(index, curve)| curve.spline_handle_of.as_deref().is_some_and(|parent| spline_ids.contains(parent)).then_some(index))
                    .filter(|index| seen.insert(*index)),
            );
            all.into_iter().filter_map(|index| self.curves.get(index).map(|curve| curve.id.clone())).collect()
        };
        // Match update_pattern's seed order: explicitly selected curves first, then their
        // tangent helper lines in sketch order. PatternInstance.curves stores both.
        let old_curve_ids = pattern_curve_ids(&original.entities);
        let new_curve_ids = pattern_curve_ids(&entity_ids);
        let resolve_seed_points = |ids: &[String]| -> Result<Vec<String>, SketchError> {
            let (mut curves, mut points) = (Vec::new(), Vec::new());
            for id in ids {
                if let Some(curve) = self.curve_index(id) {
                    curves.push(curve);
                } else if let Some(point) = self.resolve_point(id) {
                    points.push(point);
                } else {
                    return Err(SketchError::Invalid("pattern source contains a missing sketch entity".into()));
                }
            }
            let mut indices = Vec::new();
            for curve in curves {
                if let Some(shape) = self.curves.get(curve) {
                    indices.extend(shape.kind.point_ids());
                }
            }
            indices.extend(points);
            indices.sort_unstable();
            indices.dedup();
            Ok(indices.into_iter().filter_map(|index| self.points.get(index).map(|point| point.id.clone())).collect())
        };
        let old_point_ids = resolve_seed_points(&original.entities)?;
        let new_point_ids = resolve_seed_points(&entity_ids)?;

        let generated_curves: std::collections::BTreeSet<_> =
            original.instances.iter().flat_map(|instance| instance.curves.iter().cloned()).collect();
        let generated_points: std::collections::BTreeSet<_> =
            original.instances.iter().flat_map(|instance| instance.points.iter().map(|(_, copy)| copy.clone())).collect();
        if entity_ids.iter().any(|id| generated_curves.contains(id) || generated_points.contains(id))
            || new_point_ids.iter().any(|id| generated_points.contains(id))
        {
            return Err(SketchError::Invalid("a pattern cannot use its own generated copies as source entities".into()));
        }

        // Follow dependent patterns through selected geometry, shared endpoints and driving
        // references. Adding any of their outputs as a seed would reverse that dependency.
        let mut dependent_outputs: std::collections::BTreeSet<_> = generated_curves.union(&generated_points).cloned().collect();
        let mut descendants = std::collections::BTreeSet::from([original.id.clone()]);
        loop {
            let previous = descendants.len();
            for pattern in &self.patterns {
                if descendants.contains(&pattern.id) {
                    continue;
                }
                let mut inputs: Vec<&String> = pattern.entities.iter().collect();
                match &pattern.kind {
                    SketchPatternKind::Circular { center, .. } => inputs.push(center),
                    SketchPatternKind::Rectangular { direction, direction2, .. } => {
                        inputs.extend(direction.iter().chain(direction2.iter()));
                    }
                }
                let depends = inputs.iter().any(|id| {
                    dependent_outputs.contains(*id)
                        || self.curve_index(id).is_some_and(|index| {
                            self.curves[index]
                                .kind
                                .point_ids()
                                .iter()
                                .any(|point| self.points.get(*point).is_some_and(|point| dependent_outputs.contains(&point.id)))
                        })
                        || self.resolve_point(id).and_then(|index| self.points.get(index)).is_some_and(|point| dependent_outputs.contains(&point.id))
                });
                if depends {
                    descendants.insert(pattern.id.clone());
                    dependent_outputs.extend(pattern.instances.iter().flat_map(|instance| instance.curves.iter().cloned()));
                    dependent_outputs.extend(pattern.instances.iter().flat_map(|instance| instance.points.iter().map(|(_, copy)| copy.clone())));
                }
            }
            if descendants.len() == previous {
                break;
            }
        }
        if entity_ids.iter().chain(&new_point_ids).any(|id| dependent_outputs.contains(id)) {
            return Err(SketchError::Invalid("a pattern cannot use outputs of a dependent pattern as source entities".into()));
        }
        let references: Vec<_> = match &kind {
            SketchPatternKind::Circular { center, .. } => vec![center],
            SketchPatternKind::Rectangular { direction, direction2, .. } => direction.iter().chain(direction2.iter()).collect(),
        };
        if references.iter().any(|id| {
            dependent_outputs.contains(*id)
                || self.curve_index(id).is_some_and(|index| {
                    self.curves[index]
                        .kind
                        .point_ids()
                        .iter()
                        .any(|point| self.points.get(*point).is_some_and(|point| dependent_outputs.contains(&point.id)))
                })
                || self.resolve_point(id).and_then(|index| self.points.get(index)).is_some_and(|point| dependent_outputs.contains(&point.id))
        }) {
            return Err(SketchError::Invalid("a pattern cannot use its own or dependent outputs as driving references".into()));
        }

        let wanted_curves: std::collections::BTreeSet<_> = new_curve_ids.iter().cloned().collect();
        let wanted_points: std::collections::BTreeSet<_> = new_point_ids.iter().cloned().collect();
        let mut retired_curves = std::collections::BTreeSet::new();
        let mut retired_points = std::collections::BTreeSet::new();
        let mut removed_owned_constraints = std::collections::BTreeSet::new();
        for instance in &original.instances {
            if instance.curves.len() != old_curve_ids.len() {
                return Err(SketchError::Invalid("the pattern's source and generated curve maps are inconsistent".into()));
            }
            for (seed, copy) in old_curve_ids.iter().zip(&instance.curves) {
                if !wanted_curves.contains(seed) {
                    retired_curves.insert(copy.clone());
                }
            }
            for (seed, copy) in &instance.points {
                if !old_point_ids.contains(seed) || self.resolve_point(seed).is_none() || self.resolve_point(copy).is_none() {
                    return Err(SketchError::Invalid("the pattern's source and generated point maps are inconsistent".into()));
                }
                if !wanted_points.contains(seed) {
                    retired_points.insert(copy.clone());
                }
            }
            for constraint_id in &instance.constraints {
                let Some(constraint) = self.constraints.iter().find(|constraint| constraint.id == *constraint_id) else {
                    return Err(SketchError::Invalid("the pattern has a missing generated constraint".into()));
                };
                let remove = match &constraint.kind {
                    ConstraintKind::PatternPoint { p, .. } => {
                        let seed = self.points.get(*p).map(|point| point.id.as_str());
                        seed.is_none_or(|seed| !wanted_points.contains(seed))
                    }
                    ConstraintKind::PatternRadius { a, .. } => {
                        let seed = self.curves.get(*a).map(|curve| curve.id.as_str());
                        seed.is_none_or(|seed| !wanted_curves.contains(seed))
                    }
                    _ => return Err(SketchError::Invalid("the pattern owns an unsupported generated constraint".into())),
                };
                if remove {
                    removed_owned_constraints.insert(constraint_id.clone());
                }
            }
        }

        let retired_curve_indices: std::collections::BTreeSet<_> = retired_curves.iter().filter_map(|id| self.curve_index(id)).collect();
        let retired_point_indices: std::collections::BTreeSet<_> = retired_points.iter().filter_map(|id| self.resolve_point(id)).collect();
        for point_index in &retired_point_indices {
            let has_external_curve = self
                .curves
                .iter()
                .enumerate()
                .any(|(curve_index, curve)| curve.kind.uses(*point_index) && !retired_curve_indices.contains(&curve_index));
            if has_external_curve {
                return Err(SketchError::Invalid(
                    "cannot remove these pattern sources because another sketch curve uses their generated points".into(),
                ));
            }
        }
        let mut downstream_patterns = Vec::new();
        for pattern in self.patterns.iter().filter(|pattern| pattern.id != original.id) {
            if retired_curves.iter().any(|id| pattern.contains(id)) || retired_points.iter().any(|id| pattern.contains(id)) {
                downstream_patterns.push(pattern.id.clone());
            }
        }
        if !downstream_patterns.is_empty() {
            return Err(SketchError::Invalid("cannot remove source entities whose generated copies are used by another sketch pattern".into()));
        }
        for constraint in self.constraints.iter().filter(|constraint| !removed_owned_constraints.contains(&constraint.id)) {
            let mut kind = constraint.kind.clone();
            let survives = kind.remap(&|point| (!retired_point_indices.contains(&point)).then_some(point), &|curve| {
                (!retired_curve_indices.contains(&curve)).then_some(curve)
            });
            if !survives {
                return Err(SketchError::Invalid(
                    "cannot remove these pattern sources because an external sketch constraint depends on their copies".into(),
                ));
            }
        }

        let retained_earlier: Vec<_> = self.patterns.iter().take(index).map(|pattern| pattern.id.clone()).collect();
        let mut pattern = self.patterns.remove(index);
        let mut instance_rebuilds = Vec::new();
        for (instance_index, instance) in pattern.instances.iter().enumerate() {
            let old_copy_curves: std::collections::BTreeMap<_, _> =
                old_curve_ids.iter().zip(&instance.curves).map(|(seed, copy)| (seed.clone(), copy.clone())).collect();
            let old_copy_points: std::collections::BTreeMap<_, _> = instance.points.iter().cloned().collect();
            instance_rebuilds.push((instance_index, old_copy_curves, old_copy_points));
        }

        for instance in &mut pattern.instances {
            instance.curves.retain(|id| !retired_curves.contains(id));
            instance.points.retain(|(seed, _)| wanted_points.contains(seed));
            instance.constraints.retain(|id| !removed_owned_constraints.contains(id));
        }
        self.constraints.retain(|constraint| !removed_owned_constraints.contains(&constraint.id));
        for copy in &retired_curves {
            if let Some(index) = self.curve_index(copy) {
                self.drop_curves(&[index]);
            }
        }
        for copy in &retired_points {
            if let Some(index) = self.resolve_point(copy) {
                self.remove_points(&[index]);
            }
        }

        let seed_curves: Vec<_> = new_curve_ids.iter().filter_map(|id| self.curve_index(id)).collect();
        let seed_points: Vec<_> = new_point_ids.iter().filter_map(|id| self.resolve_point(id)).collect();
        let involved = involved_points(self, &seed_curves, &seed_points);
        let wanted_point_order: Vec<_> = involved.iter().filter_map(|index| self.points.get(*index).map(|point| point.id.clone())).collect();

        for (instance_index, old_copy_curves, old_copy_points) in instance_rebuilds {
            let mut instance = pattern
                .instances
                .get(instance_index)
                .cloned()
                .ok_or_else(|| SketchError::Invalid("missing pattern instance while changing its sources".into()))?;
            let mut point_map = Vec::new();
            for seed_id in &wanted_point_order {
                if let (Some(seed), Some(copy)) = (self.resolve_point(seed_id), old_copy_points.get(seed_id).and_then(|id| self.resolve_point(id))) {
                    point_map.push((seed, copy));
                }
            }
            let missing_points: Vec<_> =
                wanted_point_order.iter().filter(|id| !old_copy_points.contains_key(*id)).filter_map(|id| self.resolve_point(id)).collect();
            let added_curves: Vec<_> = seed_curves
                .iter()
                .copied()
                .filter(|index| self.curves.get(*index).is_some_and(|curve| !old_copy_curves.contains_key(&curve.id)))
                .collect();
            let (made, map) = copy_through_with_map(self, &added_curves, &missing_points, &|point| point, point_map)?;
            let additions: std::collections::BTreeMap<_, _> = added_curves
                .iter()
                .zip(&made)
                .filter_map(|(seed, copy)| Some((self.curves.get(*seed)?.id.clone(), self.curves.get(*copy)?.id.clone())))
                .collect();
            let point_additions: std::collections::BTreeMap<_, _> =
                map.iter().filter_map(|(seed, copy)| Some((self.points.get(*seed)?.id.clone(), self.points.get(*copy)?.id.clone()))).collect();
            let mut curve_ids = Vec::new();
            for seed in &new_curve_ids {
                let copy = old_copy_curves.get(seed).filter(|id| self.curve_index(id).is_some()).or_else(|| additions.get(seed));
                let copy = copy.ok_or_else(|| SketchError::Invalid("failed to preserve or create a source curve copy".into()))?;
                curve_ids.push(copy.clone());
            }
            let mut point_pairs = Vec::new();
            for seed in &wanted_point_order {
                let copy = old_copy_points.get(seed).filter(|id| self.resolve_point(id).is_some()).or_else(|| point_additions.get(seed));
                let copy = copy.ok_or_else(|| SketchError::Invalid("failed to preserve or create a source point copy".into()))?;
                point_pairs.push((seed.clone(), copy.clone()));
            }
            for (seed, copy) in point_pairs.iter().filter(|(seed, _)| !old_copy_points.contains_key(seed)) {
                let p = self.resolve_point(seed).ok_or_else(|| SketchError::Invalid("missing source point after pattern edit".into()))?;
                let q = self.resolve_point(copy).ok_or_else(|| SketchError::Invalid("missing new point copy after pattern edit".into()))?;
                instance.constraints.push(self.add_constraint(
                    ConstraintKind::PatternPoint { p, q, center: None, angle: 0.0, offset: Vec2::ZERO, directions: [None; 2] },
                    None,
                )?);
            }
            for (seed, copy) in new_curve_ids.iter().zip(&curve_ids).filter(|(seed, _)| !old_copy_curves.contains_key(*seed)) {
                let a = self.curve_index(seed).ok_or_else(|| SketchError::Invalid("missing source curve after pattern edit".into()))?;
                if matches!(self.curves.get(a).map(|curve| &curve.kind), Some(CurveKind::Circle { .. } | CurveKind::Ellipse { .. })) {
                    let b = self.curve_index(copy).ok_or_else(|| SketchError::Invalid("missing new curve copy after pattern edit".into()))?;
                    instance.constraints.push(self.add_constraint(ConstraintKind::PatternRadius { a, b }, None)?);
                }
            }
            instance.curves = curve_ids;
            instance.points = point_pairs;
            pattern.instances[instance_index] = instance;
        }
        pattern.entities = entity_ids;
        let insertion = retained_earlier.iter().filter(|id| self.patterns.iter().any(|pattern| pattern.id == **id)).count().min(self.patterns.len());
        self.patterns.insert(insertion, pattern);
        let index = self
            .patterns
            .iter()
            .position(|pattern| pattern.id == id)
            .ok_or_else(|| SketchError::Invalid("pattern was lost while changing source entities".into()))?;
        self.update_pattern(index, kind)
    }

    /// Rebuild a pattern after its driving expressions change, retaining surviving copy ids.
    pub fn update_pattern(&mut self, index: usize, kind: SketchPatternKind) -> Result<(), SketchError> {
        let old = self.patterns.get(index).cloned().ok_or_else(|| SketchError::Invalid("missing sketch pattern".into()))?;
        let check_count = |n: usize| {
            if !(1..=500).contains(&n) { Err(SketchError::Invalid("pattern count must be a positive integer from 1 to 500".into())) } else { Ok(()) }
        };
        match &kind {
            SketchPatternKind::Circular { count, angle, .. } => {
                check_count(*count)?;
                if !angle.is_finite() || angle.abs() <= 1e-9 || angle.abs() > 360.0 {
                    return Err(SketchError::Invalid("pattern angle must be nonzero and at most 360 degrees".into()));
                }
            }
            SketchPatternKind::Rectangular { count, count2, spacing, spacing2, row, row2, .. } => {
                check_count(*count)?;
                check_count(*count2)?;
                if count.checked_mul(*count2).is_none_or(|n| n > 500) {
                    return Err(SketchError::Invalid("pattern counts must make at most 500 instances total".into()));
                }
                if ![spacing, spacing2].iter().all(|v| v.is_finite() && v.abs() <= crate::MAX_COORD) {
                    return Err(SketchError::Invalid("pattern spacing must be finite and in range".into()));
                }
                if !row.valid(*count) || !row2.valid(*count2) {
                    return Err(SketchError::Invalid("invalid sketch pattern distance settings".into()));
                }
            }
        }
        self.patterns.remove(index);
        let entity_ids = old.entities.clone();
        let (center, slots) = match &kind {
            SketchPatternKind::Circular { center, count, angle, alignment, reversed } => {
                let center = self.resolve_point(center).ok_or_else(|| SketchError::Invalid("missing pattern center".into()))?;
                let full = (angle.abs() - 360.0).abs() < 1e-9;
                let step = angle / if full { *count as f64 } else { (count.max(&2) - 1) as f64 };
                (
                    Some(center),
                    (1..*count).map(|i| ([i, 0], (step * alignment.multiplier(i, *reversed)).to_radians(), Vec2::ZERO)).collect::<Vec<_>>(),
                )
            }
            SketchPatternKind::Rectangular { count, count2, .. } => {
                (None, (0..*count).flat_map(|i| (0..*count2).filter_map(move |j| (i != 0 || j != 0).then_some(([i, j], 0.0, Vec2::ZERO)))).collect())
            }
        };
        let center_id = center.and_then(|i| self.points.get(i)).map(|p| p.id.clone());
        let mut existing = old.instances.clone();
        // Remove retired instances first: all following indices are resolved by stable id.
        for instance in existing.iter().filter(|instance| !slots.iter().any(|(index, _, _)| *index == instance.index)) {
            let curves: Vec<_> = instance.curves.iter().filter_map(|id| self.curve_index(id)).collect();
            self.constraints.retain(|c| !instance.constraints.contains(&c.id));
            self.remove_curves(&curves);
            let points: Vec<_> = instance.points.iter().filter_map(|(_, id)| self.resolve_point(id)).collect();
            self.remove_points(&points);
        }
        if let SketchPatternKind::Rectangular { direction, direction2, .. } = &kind {
            for id in direction.iter().chain(direction2) {
                if self.curve_index(id).is_none() {
                    return Err(SketchError::Invalid("the direction belongs to an instance removed by this edit".into()));
                }
            }
        }
        let mut instances = Vec::new();
        let center = center_id.as_ref().and_then(|id| self.resolve_point(id));
        if center_id.is_some() && center.is_none() {
            return Err(SketchError::Invalid("the center belongs to an instance removed by this edit".into()));
        }
        for (index, angle, offset) in slots {
            let (base_offset, directions) = linear_displacement(self, &kind, index, offset);
            let c = center.and_then(|i| self.point(i)).unwrap_or(Vec2::ZERO);
            let mut displacement = base_offset;
            for (line, distance) in directions.into_iter().flatten() {
                if let Some(crate::Shape::Line { a, b }) = self.shape(line)
                    && let Some(u) = (b - a).normalized()
                {
                    displacement += u * distance.x + u.perp() * distance.y;
                }
            }
            let transform = |p| rotate(c, angle)(p) + displacement;
            let instance = if let Some(i) = existing.iter().position(|instance| instance.index == index) {
                let instance = existing.remove(i);
                for cid in &instance.constraints {
                    if let Some(constraint) = self.constraints.iter_mut().find(|constraint| constraint.id == *cid)
                        && let ConstraintKind::PatternPoint { center: slot, angle: a, offset: off, directions: dirs, .. } = &mut constraint.kind
                    {
                        *slot = center;
                        *a = angle;
                        *off = base_offset;
                        *dirs = directions;
                    }
                }
                for (seed, copy) in &instance.points {
                    let pos =
                        self.resolve_point(seed).and_then(|i| self.point(i)).ok_or_else(|| SketchError::Invalid("missing seed point".into()))?;
                    if let Some(point) = self.resolve_point(copy).and_then(|i| self.points.get_mut(i)) {
                        let at = transform(pos);
                        if !crate::model::in_range(at) {
                            return Err(SketchError::Invalid("pattern point is out of range".into()));
                        }
                        point.pos = at;
                    }
                }
                instance
            } else {
                let mut cs: Vec<_> = entity_ids.iter().filter_map(|id| self.curve_index(id)).collect();
                let spline_ids: std::collections::BTreeSet<String> = cs
                    .iter()
                    .filter_map(|index| self.curves.get(*index))
                    .filter(|curve| matches!(curve.kind, CurveKind::Spline { .. }))
                    .map(|curve| curve.id.clone())
                    .collect();
                let helpers = self
                    .curves
                    .iter()
                    .enumerate()
                    .filter_map(|(index, curve)| curve.spline_guide_owner().is_some_and(|parent| spline_ids.contains(parent)).then_some(index));
                let mut seen: std::collections::BTreeSet<usize> = cs.iter().copied().collect();
                cs.extend(helpers.filter(|index| seen.insert(*index)));
                let ps: Vec<_> = entity_ids.iter().filter(|id| self.curve_index(id).is_none()).filter_map(|id| self.resolve_point(id)).collect();
                let (made, map) = copy_through(self, &cs, &ps, &transform)?;
                let mut cons = Vec::new();
                for (p, q) in &map {
                    cons.push(
                        self.add_constraint(ConstraintKind::PatternPoint { p: *p, q: *q, center, angle, offset: base_offset, directions }, None)?,
                    );
                }
                for (a, b) in cs.iter().zip(&made) {
                    if matches!(self.curves.get(*a).map(|c| &c.kind), Some(CurveKind::Circle { .. } | CurveKind::Ellipse { .. })) {
                        cons.push(self.add_constraint(ConstraintKind::PatternRadius { a: *a, b: *b }, None)?);
                    }
                }
                PatternInstance {
                    index,
                    curves: made.iter().filter_map(|i| self.curves.get(*i).map(|c| c.id.clone())).collect(),
                    points: map.iter().filter_map(|(p, q)| Some((self.points.get(*p)?.id.clone(), self.points.get(*q)?.id.clone()))).collect(),
                    constraints: cons,
                }
            };
            instances.push(instance);
        }

        self.patterns.insert(index.min(self.patterns.len()), SketchPattern { kind, instances, ..old });
        self.follow_pattern_seeds();
        Ok(())
    }

    /// Start an explicit Move/Scale of seed geometry with its copies already transformed.
    /// Interactive drags instead leave the ordinary relations to the held-point solver,
    /// which also supports dragging an instance back through its seed.
    pub fn follow_pattern_seeds(&mut self) {
        let constraint_indices: std::collections::BTreeMap<_, _> = self.constraints.iter().enumerate().map(|(i, c)| (c.id.as_str(), i)).collect();
        for pattern in &self.patterns {
            for instance in &pattern.instances {
                for cid in &instance.constraints {
                    let Some(kind) = constraint_indices.get(cid.as_str()).and_then(|i| self.constraints.get(*i)).map(|c| c.kind.clone()) else {
                        continue;
                    };
                    match kind {
                        crate::ConstraintKind::PatternPoint { p, q, center, angle, mut offset, directions } => {
                            for (l, distance) in directions.into_iter().flatten() {
                                if let Some(crate::Shape::Line { a, b }) = self.shape(l)
                                    && let Some(u) = (b - a).normalized()
                                {
                                    offset += u * distance.x + u.perp() * distance.y;
                                }
                            }
                            let Some(seed) = self.point(p) else { continue };
                            let c = center.and_then(|c| self.point(c)).unwrap_or(Vec2::ZERO);
                            let d = seed - c;
                            let (sin, cos) = angle.sin_cos();
                            if let Some(copy) = self.points.get_mut(q) {
                                copy.pos = c + Vec2::new(d.x * cos - d.y * sin, d.x * sin + d.y * cos) + offset;
                            }
                        }
                        crate::ConstraintKind::PatternRadius { a, b } => {
                            let r = match self.curves.get(a).map(|c| &c.kind) {
                                Some(CurveKind::Circle { r, .. } | CurveKind::Ellipse { r, .. }) => Some(*r),
                                _ => None,
                            };
                            if let (Some(r), Some(CurveKind::Circle { r: copy, .. } | CurveKind::Ellipse { r: copy, .. })) =
                                (r, self.curves.get_mut(b).map(|c| &mut c.kind))
                            {
                                *copy = r;
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        self.refresh_pattern_shapes();
    }
    /// Deleting a seed, instance or relation breaks that pattern's association. Remaining
    /// geometry stays in the sketch, without stale metadata that could resurrect a deletion.
    pub fn prune_patterns(&mut self) {
        if self.patterns.is_empty() {
            return;
        }
        let curves: std::collections::HashSet<_> = self.curves.iter().map(|c| c.id.as_str()).collect();
        let points: std::collections::HashSet<_> = self.points.iter().map(|p| p.id.as_str()).collect();
        let constraint_ids: std::collections::HashSet<_> = self.constraints.iter().map(|c| c.id.as_str()).collect();
        // A set, since each pattern is looked up in it twice below. With a list, a design with
        // many patterns to drop took minutes at every solve.
        let retired: std::collections::HashSet<_> = self
            .patterns
            .iter()
            .filter(|pattern| {
                pattern.entities.iter().any(|id| !curves.contains(id.as_str()) && !points.contains(id.as_str()))
                    || matches!(&pattern.kind, SketchPatternKind::Circular { center, .. } if !points.contains(center.as_str()))
                    || matches!(&pattern.kind, SketchPatternKind::Rectangular { direction, direction2, .. }
                        if direction.iter().chain(direction2).any(|id| !curves.contains(id.as_str())))
                    || pattern.instances.iter().any(|instance| {
                        instance.curves.iter().any(|id| !curves.contains(id.as_str()))
                            || instance.points.iter().any(|(p, q)| !points.contains(p.as_str()) || !points.contains(q.as_str()))
                            || instance.constraints.iter().any(|id| !constraint_ids.contains(id.as_str()))
                    })
            })
            .map(|pattern| pattern.id.clone())
            .collect();
        let constraints: std::collections::BTreeSet<_> =
            self.patterns.iter().filter(|p| retired.contains(&p.id)).flat_map(|p| &p.instances).flat_map(|i| i.constraints.iter().cloned()).collect();
        self.patterns.retain(|p| !retired.contains(&p.id));
        self.constraints.retain(|c| !constraints.contains(&c.id));
    }

    /// Conic rho is an authored shape parameter rather than a solver unknown. Like its
    /// defining points, the copies follow the seed's shape when that parameter is edited.
    pub(crate) fn refresh_pattern_shapes(&mut self) {
        if self.patterns.is_empty() || !self.curves.iter().any(|c| matches!(c.kind, CurveKind::Conic { .. } | CurveKind::Arc { .. })) {
            return;
        }
        // This runs before every solve, drag frames included. Ids resolve through maps built
        // once here: a linear search per copy cost patterns × copies × seeds × curves string
        // comparisons, which dominated dragging anything in a sketch with a large pattern.
        // Only curve shapes change below, so the indices stay valid throughout.
        let (sources, copies): (Vec<Vec<usize>>, Vec<Vec<Vec<Option<usize>>>>) = {
            let curves = first_index(self.curves.iter().map(|c| c.id.as_str()));
            self.patterns
                .iter()
                .map(|pattern| {
                    (
                        pattern.entities.iter().filter_map(|id| curves.get(id.as_str()).copied()).collect(),
                        pattern.instances.iter().map(|i| i.curves.iter().map(|id| curves.get(id.as_str()).copied()).collect()).collect(),
                    )
                })
                .unzip()
        };
        let points = first_index(self.points.iter().map(|p| p.id.as_str()));
        for ((pattern, sources), copies) in self.patterns.iter().zip(&sources).zip(&copies) {
            for (instance, copies) in pattern.instances.iter().zip(copies) {
                for (seed, copy) in sources.iter().zip(copies) {
                    if let Some(CurveKind::Conic { rho, .. }) = self.curves.get(*seed).map(|c| &c.kind)
                        && let Some(copy) = *copy
                    {
                        let rho = *rho;
                        if let Some(CurveKind::Conic { rho: slot, .. }) = self.curves.get_mut(copy).map(|c| &mut c.kind) {
                            *slot = rho;
                        }
                    }
                    let Some(source) = self.curves.get(*seed).cloned() else { continue };
                    if let CurveKind::Arc { c, a, b } = source.kind {
                        let mapped = |p: usize| {
                            self.points
                                .get(p)
                                .and_then(|p| instance.points.iter().find(|(id, _)| *id == p.id))
                                .and_then(|(_, id)| points.get(id.as_str()).copied())
                        };
                        if let (Some(c), Some(a), Some(b), Some(copy)) = (mapped(c), mapped(a), mapped(b), *copy)
                            && let Some(curve) = self.curves.get_mut(copy)
                        {
                            curve.kind = CurveKind::Arc { c, a, b };
                            curve.reversed = source.reversed;
                        }
                    }
                }
            }
        }
    }

    /// The ids of the sketch's pattern relations (the constraints that keep a pattern copy
    /// following its original), in order. Each call walks every constraint, so many lookups
    /// belong in a set built from one call.
    pub(crate) fn pattern_relation_ids(&self) -> impl Iterator<Item = &str> {
        #[cfg(test)]
        crate::tests::count_id_search();
        self.constraints
            .iter()
            .filter(|c| matches!(c.kind, ConstraintKind::PatternPoint { .. } | ConstraintKind::PatternRadius { .. }))
            .map(|c| c.id.as_str())
    }

    pub fn validate_patterns(&self) -> Result<(), SketchError> {
        if self.patterns.len() > crate::CEILING_CONSTRAINTS {
            return Err(SketchError::TooLarge);
        }
        // The ids patterns and their copies may name, each index built once at its first use. A
        // linear search per reference or per pattern cost references × ids comparisons, up to
        // about 3e11 and many minutes per sketch for a hostile design file within the size
        // limits, paid by everything that reads designs. Each curve id maps to its first curve,
        // the one `curve_index` finds.
        let curves = std::cell::LazyCell::new(|| {
            let mut first = std::collections::HashMap::with_capacity(self.curves.len());
            for curve in &self.curves {
                first.entry(curve.id.as_str()).or_insert(curve);
            }
            first
        });
        let points = std::cell::LazyCell::new(|| self.points.iter().map(|p| p.id.as_str()).collect::<std::collections::HashSet<_>>());
        let relations = std::cell::LazyCell::new(|| self.pattern_relation_ids().collect::<std::collections::HashSet<_>>());
        // What `resolve_point` finds, a point id first, else `<curve>.<role>` on the first curve of that id.
        let resolves = |r: &str| {
            points.contains(r) || r.rsplit_once('.').is_some_and(|(id, role)| curves.get(id).is_some_and(|c| Self::curve_point(c, role).is_some()))
        };
        let line = |id: &str| curves.get(id).is_some_and(|c| matches!(c.kind, CurveKind::Line { .. }));
        let mut ids = std::collections::BTreeSet::new();
        for pattern in &self.patterns {
            if pattern.expressions.len() > 5
                || pattern.expressions.iter().any(|(key, expression)| {
                    !matches!(key.as_str(), "count" | "count2" | "spacing" | "spacing2" | "angle")
                        || expression.trim().is_empty()
                        || expression.len() > 4096
                })
            {
                return Err(SketchError::Invalid("invalid sketch pattern expression".into()));
            }
            if pattern.count_expression.as_ref().is_some_and(|e| e.trim().is_empty() || e.len() > 4096)
                || (pattern.count_expression.is_some() && !matches!(pattern.kind, SketchPatternKind::Circular { .. }))
            {
                return Err(SketchError::Invalid("invalid circular pattern Quantity expression".into()));
            }
            if pattern.id.is_empty()
                || pattern.id.len() > 512
                || !ids.insert(&pattern.id)
                || pattern.entities.is_empty()
                || pattern.entities.len() > crate::CEILING_CURVES + crate::CEILING_POINTS
                || pattern.instances.len() >= 500
            {
                return Err(SketchError::Invalid("invalid sketch pattern".into()));
            }
            let valid_count = |n| (1..=500).contains(&n);
            let finite = |v: f64| v.is_finite() && v.abs() <= crate::MAX_COORD;
            let valid = match &pattern.kind {
                SketchPatternKind::Circular { count, angle, center, .. } => {
                    valid_count(*count) && angle.is_finite() && angle.abs() > 1e-9 && angle.abs() <= 360.0 && resolves(center)
                }
                SketchPatternKind::Rectangular { count, count2, spacing, spacing2, dir, dir2, direction, direction2, row, row2, .. } => {
                    valid_count(*count)
                        && row.valid(*count)
                        && row2.valid(*count2)
                        && valid_count(*count2)
                        && count.checked_mul(*count2).is_some_and(|n| n <= 500)
                        && finite(*spacing)
                        && finite(*spacing2)
                        && finite(dir.x)
                        && finite(dir.y)
                        && (dir.len() - 1.0).abs() < 1e-6
                        && dir2.is_none_or(|d| finite(d.x) && finite(d.y) && (d.len() - 1.0).abs() < 1e-6)
                        && direction.iter().chain(direction2).all(|id| line(id))
                }
            };
            if !valid {
                return Err(SketchError::Invalid("invalid sketch pattern settings".into()));
            }
            let (n1, n2) = match pattern.kind {
                SketchPatternKind::Circular { count, .. } => (count, 1),
                SketchPatternKind::Rectangular { count, count2, .. } => (count, count2),
            };
            if pattern.instances.len() != n1 * n2 - 1 {
                return Err(SketchError::Invalid("incomplete sketch pattern".into()));
            }
            let mut slots = std::collections::BTreeSet::new();
            for instance in &pattern.instances {
                let [i, j] = instance.index;
                let valid_id = |id: &String| !id.is_empty() && id.len() <= 512;
                if i >= n1
                    || j >= n2
                    || (i == 0 && j == 0)
                    || !slots.insert(instance.index)
                    || instance.points.len() > crate::CEILING_POINTS
                    || instance.curves.len() > crate::CEILING_CURVES
                    || instance.constraints.len() > crate::CEILING_CONSTRAINTS
                    || instance.curves.iter().any(|id| !valid_id(id) || !curves.contains_key(id.as_str()))
                    || instance
                        .points
                        .iter()
                        .any(|(p, q)| !valid_id(p) || !valid_id(q) || !points.contains(p.as_str()) || !points.contains(q.as_str()))
                    || instance.constraints.iter().any(|id| !valid_id(id) || !relations.contains(id.as_str()))
                {
                    return Err(SketchError::Invalid("invalid sketch pattern instance".into()));
                }
            }
        }
        for constraint in &self.constraints {
            if matches!(constraint.kind, crate::ConstraintKind::PatternPoint { .. } | crate::ConstraintKind::PatternRadius { .. }) {
                self.validate(&constraint.kind)?;
            }
        }
        Ok(())
    }
}

/// Keep sampled vector directions compatible with older designs, while picked lines are
/// solver references. The default second direction follows the first line's perpendicular.
fn linear_displacement(sk: &Sketch, kind: &SketchPatternKind, [i, j]: [usize; 2], fallback: Vec2) -> (Vec2, [Option<(usize, Vec2)>; 2]) {
    let SketchPatternKind::Rectangular {
        dir,
        dir2,
        direction,
        direction2,
        spacing,
        spacing2,
        alignment,
        alignment2,
        reversed,
        reversed2,
        row,
        row2,
        ..
    } = kind
    else {
        return (fallback, [None; 2]);
    };
    let mut offset = Vec2::ZERO;
    let mut directions = [None; 2];
    let d1 = row.offset(i, *spacing, *alignment, *reversed);
    let d2 = row2.offset(j, *spacing2, *alignment2, *reversed2);
    if let Some(l) = direction.as_ref().and_then(|id| sk.curve_index(id)) {
        directions[0] = Some((l, Vec2::new(d1, if dir2.is_none() && direction2.is_none() { d2 } else { 0.0 })));
    } else {
        offset += *dir * d1;
        if dir2.is_none() && direction2.is_none() {
            offset += dir.perp() * d2;
        }
    }
    if let Some(l) = direction2.as_ref().and_then(|id| sk.curve_index(id)) {
        directions[1] = Some((l, Vec2::new(d2, 0.0)));
    } else if let Some(dir2) = dir2 {
        offset += *dir2 * d2;
    }
    (offset, directions)
}

fn involved_points(sk: &Sketch, cs: &[usize], ps: &[usize]) -> Vec<usize> {
    let mut v: Vec<usize> = Vec::new();
    for c in cs {
        if let Some(k) = sk.curves.get(*c).map(|c| &c.kind) {
            v.extend(k.point_ids());
        }
    }
    v.extend(ps);
    let mut out = Vec::new();
    for q in v {
        if !out.contains(&q) {
            out.push(q);
        }
    }
    out
}

/// Copy seed curves and their points, returning curves and the original-to-copy point map.
fn copy_through(sk: &mut Sketch, cs: &[usize], ps: &[usize], f: &dyn Fn(Vec2) -> Vec2) -> Result<(Vec<usize>, Vec<(usize, usize)>), SketchError> {
    copy_through_with_map(sk, cs, ps, f, Vec::new())
}

/// Copy curves and points while reusing any original-to-copy point relationships supplied by a
/// retained pattern seed. Shared seed endpoints therefore remain one shared generated point.
fn copy_through_with_map(
    sk: &mut Sketch,
    cs: &[usize],
    ps: &[usize],
    f: &dyn Fn(Vec2) -> Vec2,
    mut map: Vec<(usize, usize)>,
) -> Result<(Vec<usize>, Vec<(usize, usize)>), SketchError> {
    if sk.curves.len().saturating_add(cs.len()) > crate::limits::max_curves() {
        return Err(crate::SketchError::TooLarge);
    }
    let pts = involved_points(sk, cs, ps);
    for q in &pts {
        if map.iter().any(|(seed, _)| seed == q) {
            continue;
        }
        let pos = sk.point(*q).unwrap_or_default();
        let n = sk.add_point(f(pos), None)?;
        map.push((*q, n));
    }
    let m = |q: usize| map.iter().find(|x| x.0 == q).map(|x| x.1).unwrap_or(q);
    let mut clones = Vec::with_capacity(cs.len());
    let mut curve_map = std::collections::BTreeMap::new();
    for c in cs {
        let Some(cu) = sk.curves.get(*c).cloned() else { continue };
        let mut kind = cu.kind.clone();
        kind.map_points(&m);
        let prefix = if cu.spline_guide_owner().is_some() {
            "h"
        } else {
            match &kind {
                CurveKind::Ellipse { .. } => "e",
                CurveKind::Spline { .. } => "s",
                CurveKind::Conic { .. } => "n",
                CurveKind::Line { .. } => "l",
                CurveKind::Circle { .. } => "c",
                CurveKind::Arc { .. } => "a",
            }
        };
        let id = sk.fresh(prefix)?;
        // Copies retain the seed line's extent.
        let infinite = cu.infinite && matches!(kind, CurveKind::Line { .. });
        curve_map.insert(cu.id.clone(), id.clone());
        clones.push(Curve {
            id,
            kind,
            construction: cu.construction,
            reversed: cu.reversed,
            link: None,
            centerline: false,
            fixed: false,
            infinite,
            spline_handle_of: cu.spline_handle_of,
            spline_control_polygon_of: cu.spline_control_polygon_of,
        });
    }
    let mut made = Vec::with_capacity(clones.len());
    for mut copy in clones {
        for parent in [&mut copy.spline_handle_of, &mut copy.spline_control_polygon_of].into_iter().flatten() {
            *parent = curve_map.get(parent).cloned().ok_or_else(|| SketchError::Invalid("missing spline handle parent".into()))?;
        }
        sk.curves.push(copy);
        made.push(sk.curves.len() - 1);
    }
    Ok((made, map))
}

fn rotate(c: Vec2, ang: f64) -> impl Fn(Vec2) -> Vec2 {
    move |q: Vec2| {
        let d = q - c;
        let (s, co) = ang.sin_cos();
        c + Vec2::new(d.x * co - d.y * s, d.x * s + d.y * co)
    }
}

/// Each id's first index, as `position` finds it.
fn first_index<'a>(ids: impl Iterator<Item = &'a str>) -> std::collections::HashMap<&'a str, usize> {
    let mut map = std::collections::HashMap::new();
    for (i, id) in ids.enumerate() {
        map.entry(id).or_insert(i);
    }
    map
}
