//! Stored parameters and stable entity ids for editing an existing sketch pattern.

use cad_geom::det::DetMath;
use cad_values::Vec2;
use serde::{Deserialize, Serialize};
use solidcraft_geom::prelude::*;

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
    /// The count and occupied length, including the seed width (solid patterns only).
    CountTotal,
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
            Self::CountTotal => "count_total",
            Self::SpacingExtent => "spacing_extent",
            Self::CountList => "count_list",
        }
    }

    /// Read [`PatternDistance::as_str`]'s word.
    pub fn from_word(word: &str) -> Option<Self> {
        [Self::CountSpacing, Self::CountExtent, Self::CountTotal, Self::SpacingExtent, Self::CountList].into_iter().find(|d| d.as_str() == word)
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
        matches!(self, Self::CountExtent | Self::CountTotal | Self::SpacingExtent)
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

    /// Whether a rectangular pattern has a copy along its second direction, or its first.
    pub(crate) fn steps(&self, second: bool) -> bool {
        matches!(self, Self::Rectangular { count, count2, .. } if (if second { *count2 } else { *count }) > 1)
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
    /// Seed group id and copy group id, when the pattern copies one or more closed sketch groups.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<(String, String)>,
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
    /// Seed sketch group ids when this pattern copies closed groups (kept even when `count == 1`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<String>,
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

    /// Whether this pattern copies one or more closed sketch groups.
    pub fn patterns_groups(&self) -> bool {
        !self.groups.is_empty() || self.instances.iter().any(|i| !i.groups.is_empty())
    }

    /// Whether curve `id` is a seed curve or copy curve owned by this pattern (excluding external
    /// direction reference lines).
    pub fn owns_curve(&self, id: &str) -> bool {
        self.entities.iter().any(|e| e == id) || self.instances.iter().any(|i| i.curves.iter().any(|c| c == id))
    }

    /// Whether `entity` is a seed or copy entity/group owned by this pattern (excluding external
    /// `center` and `direction` references).
    pub fn owns_entity(&self, entity: &str) -> bool {
        self.entities.iter().any(|id| id == entity)
            || self.groups.iter().any(|id| id == entity)
            || self.instances.iter().any(|instance| {
                instance.curves.iter().any(|id| id == entity)
                    || instance.points.iter().any(|(_, id)| id == entity)
                    || instance.groups.iter().any(|(s, c)| s == entity || c == entity)
            })
    }

    pub fn contains(&self, entity: &str) -> bool {
        self.owns_entity(entity)
            || matches!(&self.kind, SketchPatternKind::Circular { center, .. } if center == entity)
            || matches!(&self.kind, SketchPatternKind::Rectangular { direction, direction2, .. }
                if direction.as_deref() == Some(entity) || direction2.as_deref() == Some(entity))
    }
}

/// One end of a line of a pattern that a fillet or chamfer cut from its `corner`.
struct Cut {
    end: usize,
    /// The line's other end, and the corner that one was cut from, or itself.
    other: usize,
    far: usize,
    corner: usize,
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

    /// Remove one retired pattern instance: its constraints, any copy groups and their axes, its
    /// copy curves with the rounds and bevels at their corners, and any copy points no remaining
    /// curve still uses. `old` is the instance's pattern.
    pub fn retire_pattern_instance(&mut self, old: &SketchPattern, instance: &PatternInstance) {
        // A fillet or chamfer at the copy's corner gave its curves ends of their own, not in the
        // recorded points (#34813). Those ends go with the copy, and so does the round or bevel
        // that joins two of them.
        let own = self.instance_own_points(old, instance);
        let mine: std::collections::HashSet<usize> = instance.curves.iter().filter_map(|id| self.curve_index(id)).collect();
        let ends: std::collections::HashSet<usize> =
            mine.iter().filter_map(|i| self.curves.get(*i)).flat_map(|c| c.kind.point_ids()).filter(|p| own.contains(p)).collect();
        let rounds: Vec<&Curve> = self
            .curves
            .iter()
            .enumerate()
            .filter(|(i, c)| !mine.contains(i) && c.kind.ends().is_some_and(|(a, b)| ends.contains(&a) && ends.contains(&b)))
            .map(|(_, c)| c)
            .collect();
        let cut: Vec<String> = rounds
            .iter()
            .flat_map(|c| c.kind.point_ids())
            .filter(|p| own.contains(p))
            .chain(ends.iter().copied())
            .filter_map(|p| self.points.get(p).map(|p| p.id.clone()))
            .collect();
        let rounds: Vec<String> = rounds.iter().map(|c| c.id.clone()).collect();
        self.constraints.retain(|c| !instance.constraints.contains(&c.id));
        let mut axes: Vec<String> = Vec::new();
        let copy_groups: std::collections::HashSet<&str> = instance.groups.iter().map(|(_, copy)| copy.as_str()).collect();
        if !copy_groups.is_empty() {
            for b in &self.groups {
                if copy_groups.contains(b.id.as_str()) {
                    axes.push(b.axis.clone());
                }
            }
            self.groups.retain(|b| !copy_groups.contains(b.id.as_str()));
        }
        let mut curves: Vec<_> = instance.curves.iter().chain(&axes).chain(&rounds).filter_map(|id| self.curve_index(id)).collect();
        curves.sort_unstable();
        curves.dedup();
        self.remove_curves(&curves);
        // A curve drawn from a copy's point keeps it: removing the point would take the curve.
        let kept: std::collections::HashSet<usize> = self.curves.iter().flat_map(|c| c.kind.point_ids()).collect();
        let mut points: Vec<_> = instance
            .points
            .iter()
            .map(|(_, id)| id)
            .chain(&cut)
            .filter_map(|id| self.resolve_point(id))
            .filter(|point| !kept.contains(point))
            .collect();
        points.sort_unstable();
        points.dedup();
        self.remove_points(&points);
    }

    /// Rebuild a pattern after its driving expressions change, retaining surviving copy ids.
    pub fn update_pattern(&mut self, index: usize, kind: SketchPatternKind) -> Result<(), SketchError> {
        let old = self.patterns.get(index).cloned().ok_or_else(|| SketchError::Invalid("missing sketch pattern".into()))?;
        if let Some(open) = old
            .groups
            .iter()
            .chain(old.instances.iter().flat_map(|i| i.groups.iter().map(|(s, _)| s)))
            .find_map(|gid| self.groups.iter().find(|b| b.id == *gid && b.is_open()))
        {
            return Err(SketchError::Invalid(format!("group {} is open for editing its contents: close it first", open.label())));
        }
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
        let seed_group_ids = old.groups.clone();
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
            self.retire_pattern_instance(&old, instance);
        }
        if let SketchPatternKind::Rectangular { direction, direction2, .. } = &kind {
            for id in direction.iter().chain(direction2) {
                if self.curve_index(id).is_none() {
                    return Err(SketchError::Invalid("the direction belongs to an instance removed by this edit".into()));
                }
            }
        }
        // A pristine copy (its curves end only at its recorded points) to copy a new instance
        // from when the original's corner was filleted or chamfered (#34813): the original then
        // ends at points of its own, and a copy of it would lack the corner the others keep.
        let template = old.instances.iter().find(|t| slots.iter().any(|(index, _, _)| *index == t.index) && self.pristine_copy(t)).cloned();
        let mut instances = Vec::new();
        let center = center_id.as_ref().and_then(|id| self.resolve_point(id));
        if center_id.is_some() && center.is_none() {
            return Err(SketchError::Invalid("the center belongs to an instance removed by this edit".into()));
        }
        let noneditable_derivatives = self.noneditable_derivative_points();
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
                // Ends of its own (a fillet or chamfer at the copy's corner, #34813) move with the
                // copy's recorded points, so its round or bevel keeps its shape and place.
                let own = self.instance_own_points(&old, &instance);
                let before: Vec<_> =
                    instance.points.iter().filter_map(|(_, id)| self.resolve_point(id)).filter_map(|i| Some((i, self.point(i)?))).collect();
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
                let moved: Vec<_> = before.iter().filter_map(|(i, from)| Some((*from, self.point(*i)?))).collect();
                if !own.is_empty()
                    && let Some(motion) = rigid_motion(&moved)
                {
                    for i in own {
                        if let Some(point) = self.points.get_mut(i) {
                            point.pos = motion(point.pos);
                        }
                    }
                }
                for (seed_g, copy_g) in &instance.groups {
                    if let Some((scale, length)) = self.groups.iter().find(|b| b.id == *seed_g).map(|b| (b.scale, b.length))
                        && let Some(copy) = self.groups.iter_mut().find(|b| b.id == *copy_g)
                    {
                        copy.scale = scale;
                        copy.length = length;
                    }
                    self.place_group_members(copy_g);
                }
                instance
            } else if !seed_group_ids.is_empty() {
                self.make_group_pattern_instance(&entity_ids, &seed_group_ids, index, center, angle, base_offset, directions, &transform)?
            } else if let Some(t) = template.as_ref().filter(|t| self.seed_trimmed(&entity_ids, t)) {
                // Copy the pristine copy, placed as the seed's recorded points map at this slot.
                let back: Vec<_> = t
                    .points
                    .iter()
                    .filter_map(|(seed, copy)| Some((self.point(self.resolve_point(copy)?)?, self.point(self.resolve_point(seed)?)?)))
                    .collect();
                let to_seed = rigid_motion(&back).ok_or_else(|| SketchError::Invalid("missing pattern copy".into()))?;
                let cs: Vec<_> = t.curves.iter().filter_map(|id| self.curve_index(id)).collect();
                let ps: Vec<_> = t.points.iter().filter_map(|(_, id)| self.resolve_point(id)).collect();
                let (made, map) = copy_through(self, &cs, &ps, &[], &|p| transform(to_seed(p)))?;
                let seed_of = |q: usize| {
                    let id = self.points.get(q).map(|p| p.id.as_str())?;
                    t.points.iter().find(|(_, copy)| copy == id).and_then(|(seed, _)| self.resolve_point(seed))
                };
                let map: Vec<(usize, usize)> = map.iter().filter_map(|(q, n)| Some((seed_of(*q)?, *n))).collect();
                let radii: Vec<(usize, usize)> = t
                    .constraints
                    .iter()
                    .filter_map(|cid| self.constraints.iter().find(|c| c.id == *cid))
                    .filter_map(|c| match c.kind {
                        ConstraintKind::PatternRadius { a, b } => cs.iter().position(|x| *x == b).and_then(|k| made.get(k)).map(|m| (a, *m)),
                        _ => None,
                    })
                    .collect();
                let mut cons = Vec::new();
                for (p, q) in &map {
                    cons.push(
                        self.add_constraint(ConstraintKind::PatternPoint { p: *p, q: *q, center, angle, offset: base_offset, directions }, None)?,
                    );
                }
                for (a, b) in radii {
                    cons.push(self.add_constraint(ConstraintKind::PatternRadius { a, b }, None)?);
                }
                PatternInstance {
                    index,
                    curves: made.iter().filter_map(|i| self.curves.get(*i).map(|c| c.id.clone())).collect(),
                    points: map.iter().filter_map(|(p, q)| Some((self.points.get(*p)?.id.clone(), self.points.get(*q)?.id.clone()))).collect(),
                    constraints: cons,
                    groups: Vec::new(),
                }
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
                // With every copy rounded too there is no pristine copy: end the trimmed curves at the
                // original's kept corners, so the new copy is sharp and closed (#34813).
                let corners = self.trimmed_ends(&cs, &old);
                let (made, map) = copy_through(self, &cs, &ps, &corners, &transform)?;
                let mut cons = Vec::new();
                for (p, q) in &map {
                    if noneditable_derivatives.contains(p) {
                        continue;
                    }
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
                    groups: Vec::new(),
                }
            };
            instances.push(instance);
        }

        self.patterns.insert(index.min(self.patterns.len()), SketchPattern { kind, instances, ..old });
        self.follow_pattern_seeds();
        Ok(())
    }

    /// Create one pattern instance that copies closed seed groups (plus any plain sibling entities
    /// in `entity_ids`): each seed group gets a copy group tied only through its two axis points so
    /// all member points and radii stay eligible for `carried::carry` and exact DOF.
    #[allow(clippy::too_many_arguments)]
    fn make_group_pattern_instance(
        &mut self,
        entity_ids: &[String],
        seed_group_ids: &[String],
        index: [usize; 2],
        center: Option<usize>,
        angle: f64,
        base_offset: Vec2,
        directions: [Option<(usize, Vec2)>; 2],
        transform: &dyn Fn(Vec2) -> Vec2,
    ) -> Result<PatternInstance, SketchError> {
        let mut seed_groups = Vec::with_capacity(seed_group_ids.len());
        for gid in seed_group_ids {
            let group = self.groups.iter().find(|b| b.id == *gid).cloned().ok_or_else(|| SketchError::Invalid(format!("missing group `{gid}`")))?;
            if group.is_open() {
                return Err(SketchError::Invalid(format!("group {} is open for editing its contents: close it first", group.label())));
            }
            seed_groups.push(group);
        }
        let mut point_map: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
        let mut group_placed_points: std::collections::HashSet<usize> = std::collections::HashSet::new();
        let mut group_placed_radii: std::collections::HashSet<usize> = std::collections::HashSet::new();
        let mut seed_curve_to_copy: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
        let mut instance_points: Vec<(String, String)> = Vec::new();
        let mut instance_constraints: Vec<String> = Vec::new();
        let mut instance_groups: Vec<(String, String)> = Vec::new();

        // Copy each seed group's axis first so `(seed_o, copy_o)` sits at the head of
        // `instance_points` (anchoring `pattern_spacing_points` cleanly) and tie only the two axis
        // endpoints via `PatternPoint`.
        let mut copied_axes: Vec<(usize, usize, String)> = Vec::with_capacity(seed_groups.len());
        for group in &seed_groups {
            let (seed_o, seed_x) = self
                .curve_index(&group.axis)
                .and_then(|a| self.curves.get(a))
                .and_then(|c| c.kind.ends())
                .ok_or_else(|| SketchError::Invalid(format!("group {} has no valid axis", group.label())))?;
            let (pos_o, pos_x) = (
                self.point(seed_o).ok_or_else(|| SketchError::Invalid("missing group origin".into()))?,
                self.point(seed_x).ok_or_else(|| SketchError::Invalid("missing group axis end".into()))?,
            );
            let copy_o = self.add_point(transform(pos_o), None)?;
            let copy_x = self.add_point(transform(pos_x), None)?;
            let copy_axis_idx = self.add_curve(CurveKind::Line { a: copy_o, b: copy_x }, None)?;
            if let Some(axis_curve) = self.curves.get_mut(copy_axis_idx) {
                axis_curve.construction = true;
            }
            let copy_axis_id = self.curves.get(copy_axis_idx).map(|c| c.id.clone()).unwrap_or_default();
            for (p, q) in [(seed_o, copy_o), (seed_x, copy_x)] {
                point_map.insert(p, q);
                group_placed_points.insert(q);
                if let (Some(pid), Some(qid)) = (self.points.get(p).map(|x| x.id.clone()), self.points.get(q).map(|x| x.id.clone())) {
                    instance_points.push((pid, qid));
                }
                instance_constraints
                    .push(self.add_constraint(ConstraintKind::PatternPoint { p, q, center, angle, offset: base_offset, directions }, None)?);
            }
            copied_axes.push((copy_o, copy_x, copy_axis_id));
        }

        for (group, (_, _, copy_axis_id)) in seed_groups.iter().zip(copied_axes) {
            let mut cs: Vec<usize> = group.curves.iter().filter_map(|id| self.curve_index(id)).collect();
            let spline_ids: std::collections::BTreeSet<String> = cs
                .iter()
                .filter_map(|ci| self.curves.get(*ci))
                .filter(|c| matches!(c.kind, CurveKind::Spline { .. }))
                .map(|c| c.id.clone())
                .collect();
            let mut seen_cs: std::collections::BTreeSet<usize> = cs.iter().copied().collect();
            let guides: Vec<usize> = self
                .curves
                .iter()
                .enumerate()
                .filter_map(|(ci, c)| c.spline_guide_owner().is_some_and(|p| spline_ids.contains(p)).then_some(ci))
                .filter(|ci| seen_cs.insert(*ci))
                .collect();
            cs.extend(guides);
            let loose_ps: Vec<usize> = group.loose.iter().filter_map(|id| self.point_index(id)).collect();
            let member_pts = involved_points(self, &cs, &loose_ps);
            for &p in &member_pts {
                let q = match point_map.get(&p).copied() {
                    Some(existing) => existing,
                    None => {
                        let pos = self.point(p).ok_or_else(|| SketchError::Invalid("missing seed point".into()))?;
                        let n = self.add_point(transform(pos), None)?;
                        point_map.insert(p, n);
                        if let (Some(pid), Some(qid)) = (self.points.get(p).map(|x| x.id.clone()), self.points.get(n).map(|x| x.id.clone())) {
                            instance_points.push((pid, qid));
                        }
                        n
                    }
                };
                group_placed_points.insert(q);
            }
            if self.curves.len().saturating_add(cs.len()) > crate::limits::max_curves() {
                return Err(SketchError::TooLarge);
            }
            let mut clones = Vec::with_capacity(cs.len());
            let mut curve_id_map: std::collections::HashMap<String, String> = std::collections::HashMap::new();
            for &ci in &cs {
                let Some(cu) = self.curves.get(ci).cloned() else { continue };
                let mut kind = cu.kind.clone();
                kind.map_points(&|p| point_map.get(&p).copied().unwrap_or(p));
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
                let id = self.fresh(prefix)?;
                let infinite = cu.infinite && matches!(kind, CurveKind::Line { .. });
                curve_id_map.insert(cu.id.clone(), id.clone());
                clones.push((
                    ci,
                    Curve {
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
                        differentiability: cu.differentiability,
                        fit_parameters: cu.fit_parameters,
                        cut_from: None,
                    },
                ));
            }
            for (seed_ci, mut copy) in clones {
                for parent in [&mut copy.spline_handle_of, &mut copy.spline_control_polygon_of].into_iter().flatten() {
                    *parent = curve_id_map.get(parent).cloned().ok_or_else(|| SketchError::Invalid("missing spline handle parent".into()))?;
                }
                let is_round = matches!(copy.kind, CurveKind::Circle { .. } | CurveKind::Ellipse { .. });
                self.curves.push(copy);
                let copy_ci = self.curves.len() - 1;
                seed_curve_to_copy.insert(seed_ci, copy_ci);
                if is_round {
                    group_placed_radii.insert(copy_ci);
                }
            }
            let copy_group_id = self.fresh("grp")?;
            let copy_curves: Vec<String> = group.curves.iter().filter_map(|id| curve_id_map.get(id).cloned()).collect();
            let copy_points: Vec<(String, [f64; 2])> = group
                .points
                .iter()
                .filter_map(|(pid, uv)| {
                    let pi = self.point_index(pid)?;
                    let qi = point_map.get(&pi).copied()?;
                    Some((self.points.get(qi)?.id.clone(), *uv))
                })
                .collect();
            let copy_radii: Vec<(String, f64)> = group.radii.iter().filter_map(|(cid, k)| Some((curve_id_map.get(cid)?.clone(), *k))).collect();
            let copy_loose: Vec<String> = group
                .loose
                .iter()
                .filter_map(|pid| {
                    let pi = self.point_index(pid)?;
                    let qi = point_map.get(&pi).copied()?;
                    Some(self.points.get(qi)?.id.clone())
                })
                .collect();
            self.groups.push(crate::group::SketchGroup {
                id: copy_group_id.clone(),
                name: group.name.clone(),
                curves: copy_curves,
                axis: copy_axis_id,
                scale: group.scale,
                length: group.length,
                points: copy_points,
                radii: copy_radii,
                texts: Vec::new(),
                patterns: Vec::new(),
                held: Vec::new(),
                loose: copy_loose,
                show_held: false,
                open: None,
            });
            instance_groups.push((group.id.clone(), copy_group_id));
        }

        // Plain sibling entities not belonging to any seed group.
        let mut plain_cs: Vec<usize> =
            entity_ids.iter().filter_map(|id| self.curve_index(id)).filter(|ci| !seed_curve_to_copy.contains_key(ci)).collect();
        let plain_splines: std::collections::BTreeSet<String> = plain_cs
            .iter()
            .filter_map(|ci| self.curves.get(*ci))
            .filter(|c| matches!(c.kind, CurveKind::Spline { .. }))
            .map(|c| c.id.clone())
            .collect();
        let mut seen_plain: std::collections::BTreeSet<usize> = plain_cs.iter().copied().collect();
        let plain_guides: Vec<usize> = self
            .curves
            .iter()
            .enumerate()
            .filter_map(|(ci, c)| c.spline_guide_owner().is_some_and(|p| plain_splines.contains(p)).then_some(ci))
            .filter(|ci| !seed_curve_to_copy.contains_key(ci) && seen_plain.insert(*ci))
            .collect();
        plain_cs.extend(plain_guides);
        let plain_ps: Vec<usize> = entity_ids.iter().filter(|id| self.curve_index(id).is_none()).filter_map(|id| self.resolve_point(id)).collect();
        if !plain_cs.is_empty() || !plain_ps.is_empty() {
            let plain_pts = involved_points(self, &plain_cs, &plain_ps);
            for &p in &plain_pts {
                let q = match point_map.get(&p).copied() {
                    Some(existing) => existing,
                    None => {
                        let pos = self.point(p).ok_or_else(|| SketchError::Invalid("missing seed point".into()))?;
                        let n = self.add_point(transform(pos), None)?;
                        point_map.insert(p, n);
                        if let (Some(pid), Some(qid)) = (self.points.get(p).map(|x| x.id.clone()), self.points.get(n).map(|x| x.id.clone())) {
                            instance_points.push((pid, qid));
                        }
                        n
                    }
                };
                if !group_placed_points.contains(&q) {
                    instance_constraints
                        .push(self.add_constraint(ConstraintKind::PatternPoint { p, q, center, angle, offset: base_offset, directions }, None)?);
                }
            }
            if self.curves.len().saturating_add(plain_cs.len()) > crate::limits::max_curves() {
                return Err(SketchError::TooLarge);
            }
            let mut clones = Vec::with_capacity(plain_cs.len());
            let mut curve_id_map: std::collections::HashMap<String, String> = std::collections::HashMap::new();
            for &ci in &plain_cs {
                let Some(cu) = self.curves.get(ci).cloned() else { continue };
                let mut kind = cu.kind.clone();
                kind.map_points(&|p| point_map.get(&p).copied().unwrap_or(p));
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
                let id = self.fresh(prefix)?;
                let infinite = cu.infinite && matches!(kind, CurveKind::Line { .. });
                curve_id_map.insert(cu.id.clone(), id.clone());
                clones.push((
                    ci,
                    Curve {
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
                        differentiability: cu.differentiability,
                        fit_parameters: cu.fit_parameters,
                        cut_from: None,
                    },
                ));
            }
            for (seed_ci, mut copy) in clones {
                for parent in [&mut copy.spline_handle_of, &mut copy.spline_control_polygon_of].into_iter().flatten() {
                    *parent = curve_id_map.get(parent).cloned().ok_or_else(|| SketchError::Invalid("missing spline handle parent".into()))?;
                }
                let is_round = matches!(copy.kind, CurveKind::Circle { .. } | CurveKind::Ellipse { .. });
                self.curves.push(copy);
                let copy_ci = self.curves.len() - 1;
                seed_curve_to_copy.insert(seed_ci, copy_ci);
                if is_round && !group_placed_radii.contains(&copy_ci) {
                    instance_constraints.push(self.add_constraint(ConstraintKind::PatternRadius { a: seed_ci, b: copy_ci }, None)?);
                }
            }
        }

        // Preserve strict 1-to-1 ordering matching `entity_ids` curves first, then extra guides.
        let mut instance_curves: Vec<String> = Vec::with_capacity(seed_curve_to_copy.len());
        let mut emitted: std::collections::HashSet<usize> = std::collections::HashSet::new();
        for id in entity_ids {
            if let Some(seed_ci) = self.curve_index(id)
                && let Some(&copy_ci) = seed_curve_to_copy.get(&seed_ci)
                && emitted.insert(copy_ci)
                && let Some(c) = self.curves.get(copy_ci)
            {
                instance_curves.push(c.id.clone());
            }
        }
        let mut extra: Vec<usize> = seed_curve_to_copy.values().copied().filter(|ci| emitted.insert(*ci)).collect();
        extra.sort_unstable();
        for copy_ci in extra {
            if let Some(c) = self.curves.get(copy_ci) {
                instance_curves.push(c.id.clone());
            }
        }

        Ok(PatternInstance { index, curves: instance_curves, points: instance_points, constraints: instance_constraints, groups: instance_groups })
    }

    /// Place every member point and radius of closed group `group_id` from its current axis ends.
    pub(crate) fn place_group_members(&mut self, group_id: &str) {
        let Some(group) = self.groups.iter().find(|b| b.id == group_id && !b.is_open()).cloned() else { return };
        let Some((o_idx, x_idx)) = self.curve_index(&group.axis).and_then(|a| self.curves.get(a)).and_then(|c| c.kind.ends()) else { return };
        let (Some(o), Some(x)) = (self.point(o_idx), self.point(x_idx)) else { return };
        let d = x - o;
        let len = d.len();
        if !(len.is_finite() && len > 1e-12) {
            return;
        }
        let perp = d.perp();
        let point_map: std::collections::HashMap<String, usize> = self.points.iter().enumerate().map(|(i, p)| (p.id.clone(), i)).collect();
        for (pid, [u, v]) in &group.points {
            if let Some(&pi) = point_map.get(pid)
                && let Some(pt) = self.points.get_mut(pi)
            {
                let pos = o + d * *u + perp * *v;
                if crate::model::in_range(pos) {
                    pt.pos = pos;
                }
            }
        }
        let curve_map: std::collections::HashMap<String, usize> = self.curves.iter().enumerate().map(|(i, c)| (c.id.clone(), i)).collect();
        for (cid, k) in &group.radii {
            if let Some(&ci) = curve_map.get(cid)
                && let Some(Curve { kind: CurveKind::Circle { r, .. } | CurveKind::Ellipse { r, .. }, .. }) = self.curves.get_mut(ci)
            {
                let nr = (*k * len).abs().max(1e-9);
                if nr.is_finite() {
                    *r = nr;
                }
            }
        }
    }

    /// Start an explicit Move/Scale of seed geometry with its copies already transformed.
    /// Interactive drags instead leave the ordinary relations to the held-point solver,
    /// which also supports dragging an instance back through its seed.
    pub fn follow_pattern_seeds(&mut self) {
        let constraint_indices: std::collections::BTreeMap<String, usize> =
            self.constraints.iter().enumerate().map(|(i, c)| (c.id.clone(), i)).collect();
        let held_patterns: std::collections::HashSet<String> =
            self.groups.iter().filter(|b| !b.is_open()).flat_map(|b| b.patterns.iter().map(|gp| gp.pattern.clone())).collect();
        // Order producer patterns before any pattern whose seeds, groups, center, or direction
        // lines reference the producer's copies (even when a reseeded earlier pattern precedes its
        // producer in `self.patterns`).
        let n = self.patterns.len();
        let order: Vec<usize> = if n <= 1 {
            (0..n).collect()
        } else {
            let mut copy_group_owner: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
            let mut copy_curve_owner: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
            let mut copy_point_owner: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
            let groups_by_id: std::collections::HashMap<&str, &crate::SketchGroup> = self.groups.iter().map(|g| (g.id.as_str(), g)).collect();
            for (idx, pat) in self.patterns.iter().enumerate() {
                for inst in &pat.instances {
                    for (_, cg) in &inst.groups {
                        copy_group_owner.insert(cg.as_str(), idx);
                        if let Some(g) = groups_by_id.get(cg.as_str()) {
                            copy_curve_owner.insert(g.axis.as_str(), idx);
                            for cid in &g.curves {
                                copy_curve_owner.insert(cid.as_str(), idx);
                            }
                            for (pid, _) in &g.points {
                                copy_point_owner.insert(pid.as_str(), idx);
                            }
                            for pid in &g.loose {
                                copy_point_owner.insert(pid.as_str(), idx);
                            }
                        }
                    }
                    for cid in &inst.curves {
                        copy_curve_owner.insert(cid.as_str(), idx);
                    }
                    for (_, qid) in &inst.points {
                        copy_point_owner.insert(qid.as_str(), idx);
                    }
                }
            }
            let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
            let mut indeg: Vec<usize> = vec![0; n];
            for (idx, pat) in self.patterns.iter().enumerate() {
                let mut preds: std::collections::BTreeSet<usize> = std::collections::BTreeSet::new();
                for gid in &pat.groups {
                    if let Some(&owner) = copy_group_owner.get(gid.as_str())
                        && owner != idx
                    {
                        preds.insert(owner);
                    }
                }
                for eid in &pat.entities {
                    if let Some(&owner) = copy_curve_owner.get(eid.as_str()).or_else(|| copy_point_owner.get(eid.as_str()))
                        && owner != idx
                    {
                        preds.insert(owner);
                    }
                }
                match &pat.kind {
                    SketchPatternKind::Circular { center, .. } => {
                        let pt_id = self.resolve_point(center).and_then(|pi| self.points.get(pi)).map(|p| p.id.as_str());
                        if let Some(&owner) = copy_point_owner.get(center.as_str()).or_else(|| pt_id.and_then(|pid| copy_point_owner.get(pid)))
                            && owner != idx
                        {
                            preds.insert(owner);
                        }
                    }
                    SketchPatternKind::Rectangular { direction, direction2, .. } => {
                        for lid in direction.iter().chain(direction2) {
                            if let Some(&owner) = copy_curve_owner.get(lid.as_str())
                                && owner != idx
                            {
                                preds.insert(owner);
                            }
                        }
                    }
                }
                indeg[idx] = preds.len();
                for pred in preds {
                    adj[pred].push(idx);
                }
            }
            let mut ready: std::collections::BTreeSet<usize> = (0..n).filter(|&i| indeg[i] == 0).collect();
            let mut out = Vec::with_capacity(n);
            while let Some(u) = ready.pop_first() {
                out.push(u);
                for &v in &adj[u] {
                    indeg[v] = indeg[v].saturating_sub(1);
                    if indeg[v] == 0 {
                        ready.insert(v);
                    }
                }
            }
            if out.len() < n {
                for i in 0..n {
                    if !out.contains(&i) {
                        out.push(i);
                    }
                }
            }
            out
        };
        for pat_idx in order {
            if held_patterns.contains(&self.patterns[pat_idx].id) {
                continue;
            }
            let pat_groups: Vec<(String, String)> = self.patterns[pat_idx].instances.iter().flat_map(|i| i.groups.iter().cloned()).collect();
            for instance in &self.patterns[pat_idx].instances {
                // Ends of the copy's own (a fillet or chamfer at its corner, #34813) move with
                // its recorded points. Left behind, the solve would bend the original to them.
                let own = self.instance_own_points(&self.patterns[pat_idx], instance);
                let corners = self.own_corners(instance, &own);
                let before: Vec<_> = if own.is_empty() {
                    Vec::new()
                } else {
                    instance.points.iter().filter_map(|(_, id)| self.resolve_point(id)).filter_map(|i| Some((i, self.point(i)?))).collect()
                };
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
                            let (sin, cos) = angle.det_sin_cos();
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
                let moved: Vec<_> = before.iter().filter_map(|(i, from)| Some((*from, self.point(*i)?))).collect();
                if let Some(motion) = rigid_motion(&moved) {
                    // A round keeps its size when the copy is scaled, so its points keep their
                    // place at their corner: turned with the copy, and shifted as the corner is.
                    let shifts: Vec<_> = corners
                        .iter()
                        .filter_map(|corner| {
                            let from = before.iter().find(|(i, _)| Some(*i) == *corner)?.1;
                            Some((*corner, self.point((*corner)?)? - motion(from)))
                        })
                        .collect();
                    for (i, corner) in own.iter().zip(&corners) {
                        let shift = shifts.iter().find(|(c, _)| c == corner).map_or(Vec2::ZERO, |(_, shift)| *shift);
                        if let Some(point) = self.points.get_mut(*i) {
                            point.pos = motion(point.pos) + shift;
                        }
                    }
                }
            }
            // Place this pattern's copied group members before any later pattern reads them
            // (for example, as a circular pattern's center or direction line).
            for (seed_g, copy_g) in pat_groups {
                if let Some(length) = self.groups.iter().find(|b| b.id == seed_g).map(|b| b.length)
                    && let Some(copy) = self.groups.iter_mut().find(|b| b.id == copy_g)
                {
                    copy.length = length;
                }
                self.place_group_members(&copy_g);
            }
        }
        self.refresh_pattern_shapes();
    }

    /// After a scale or stretch of pattern originals: fit each copy's own rounds and bevels
    /// (#34813) to the copy's new shape, with everything else held. Their sizes and tangencies
    /// then hold before the solve, which would otherwise bend the original to restore them.
    /// The points `originals` of the originals' own rounds ([`Self::pattern_round_places`]) are put
    /// back at their corner and fitted the same way: a stretch keeps their size too. Refused when
    /// one no longer fits its curves.
    pub fn settle_pattern_rounds(&mut self, originals: &[(usize, usize, Vec2)]) -> Result<(), SketchError> {
        for (i, corner, offset) in originals {
            if let Some(at) = self.point(*corner)
                && let Some(point) = self.points.get_mut(*i)
            {
                point.pos = at + *offset;
            }
        }
        let mut own: std::collections::BTreeSet<usize> = originals.iter().map(|(i, _, _)| *i).collect();
        for pattern in &self.patterns {
            for instance in &pattern.instances {
                own.extend(self.instance_own_points(pattern, instance));
            }
        }
        // A closed group keeps the shape of what is in it, rounds included, and doesn't solve the
        // sizes inside it, so those are not fitted here.
        let grouped: std::collections::HashSet<&str> =
            self.groups.iter().filter(|b| !b.is_open()).flat_map(|b| b.points.iter().map(|(id, _)| id.as_str())).collect();
        let own: Vec<usize> = own
            .into_iter()
            .filter(|i| self.points.get(*i).is_some_and(|p| !p.fixed && p.link.is_none() && !grouped.contains(p.id.as_str())))
            .collect();
        if own.is_empty() {
            return Ok(());
        }
        let free: std::collections::HashSet<usize> = own.iter().copied().collect();
        let mut cuts = self.pattern_cuts();
        cuts.retain(|cut| self.points.get(cut.end).is_some_and(|p| !grouped.contains(p.id.as_str())));
        let mut held = self.clone();
        held.patterns.clear();
        held.groups.clear();
        held.constraints.retain(|k| !k.driven && self.constraint_points(&k.kind).iter().any(|p| free.contains(p)));
        let off = (0..held.constraints.len()).any(|i| crate::constraint_residual(&held, i).is_some_and(|r| r > 1e-9));
        let mut fits = false;
        if off {
            held.place_rounds(&cuts, &free);
            for (i, point) in held.points.iter_mut().enumerate() {
                point.fixed = !free.contains(&i);
            }
            fits = crate::solve(&mut held).ok();
        }
        // Each cut starts at its corner towards the other end, and the line is left some length.
        // Lines that only got shorter meet every constraint with their ends swapped.
        for cut in &cuts {
            let (Some(corner), Some(far), Some(end), Some(other)) =
                (held.point(cut.corner), held.point(cut.far), held.point(cut.end), held.point(cut.other))
            else {
                continue;
            };
            if !cad_geom::sketch::cut_leaves_line(corner, far, end, other) {
                return Err(SketchError::Invalid("a fillet or chamfer of the pattern does not fit its corner at this size".into()));
            }
        }
        if fits {
            for i in own {
                if let (Some(point), Some(at)) = (self.points.get_mut(i), held.point(i)) {
                    point.pos = at;
                }
            }
        }
        Ok(())
    }

    /// Where the points of the rounds and bevels `rounds` of patterns' originals are, as (point,
    /// corner, offset from the corner), for [`Self::settle_pattern_rounds`] after a stretch.
    pub fn pattern_round_places(&self, rounds: &[usize]) -> Vec<(usize, usize, Vec2)> {
        let mut places: Vec<(usize, usize, Vec2)> = Vec::new();
        for pattern in &self.patterns {
            let seeds: Vec<usize> = pattern.entities.iter().filter_map(|id| self.curve_index(id)).collect();
            for (round, corner) in self.corner_rounds(&self.trimmed_ends(&seeds, pattern)) {
                let (Some(kind), Some(from)) = (self.curves.get(round).map(|c| &c.kind), self.point(corner)) else { continue };
                for p in kind.point_ids() {
                    if rounds.contains(&round)
                        && !places.iter().any(|(i, _, _)| *i == p)
                        && let Some(at) = self.point(p)
                    {
                        places.push((p, corner, at - from));
                    }
                }
            }
        }
        places
    }

    /// The ends that fillets and chamfers cut from the straight lines of patterns' originals and copies.
    fn pattern_cuts(&self) -> Vec<Cut> {
        let mut cuts: Vec<Cut> = Vec::new();
        for pattern in &self.patterns {
            let seeds: Vec<usize> = pattern.entities.iter().filter_map(|id| self.curve_index(id)).collect();
            let recorded = self.recorded_seeds(&seeds, pattern);
            let copies = pattern
                .instances
                .iter()
                .map(|i| (i.curves.iter().filter_map(|id| self.curve_index(id)).collect::<Vec<_>>(), self.recorded_copies(i)));
            for (cs, recorded) in std::iter::once((seeds, recorded)).chain(copies) {
                for line in cs {
                    let Some(CurveKind::Line { a, b }) = self.curves.get(line).map(|c| &c.kind) else { continue };
                    let corner = |end: usize| if recorded.contains(&end) { None } else { self.cut_corner(line, end, &recorded) };
                    let (ca, cb) = (corner(*a), corner(*b));
                    for (end, other, at, far) in [(*a, *b, ca, cb), (*b, *a, cb, ca)] {
                        if let Some(corner) = at
                            && !cuts.iter().any(|c| c.end == end)
                        {
                            cuts.push(Cut { end, other, corner, far: far.unwrap_or(other) });
                        }
                    }
                }
            }
        }
        cuts
    }

    /// Put each round or bevel that joins two of `cuts` where its size has it between their
    /// straight lines, if only `free` points move: the solve then starts on the right side of both.
    fn place_rounds(&mut self, cuts: &[Cut], free: &std::collections::HashSet<usize>) {
        let mut places = Vec::new();
        for kind in self.curves.iter().map(|c| &c.kind) {
            let Some((a, b)) = kind.ends().filter(|_| kind.point_ids().iter().all(|p| free.contains(p))) else { continue };
            let find = |end: usize| cuts.iter().find(|c| c.end == end);
            let Some((ca, cb)) = find(a).zip(find(b)).filter(|(x, y)| x.corner == y.corner) else { continue };
            let (Some(corner), Some(fa), Some(fb), Some(pa), Some(pb)) =
                (self.point(ca.corner), self.point(ca.far), self.point(cb.far), self.point(a), self.point(b))
            else {
                continue;
            };
            match kind {
                CurveKind::Line { .. } => {
                    let cut = |far: Vec2, end: Vec2| cad_geom::vec_geom::point_toward(corner, far, end.dist(corner));
                    places.extend([(a, cut(fa, pa)), (b, cut(fb, pb))]);
                }
                CurveKind::Arc { c, .. } => {
                    let Some(centre) = self.point(*c) else { continue };
                    if let Some([ea, eb, ec]) = cad_geom::sketch::corner_round_places(corner, fa, fb, pa.dist(centre)) {
                        places.extend([(a, ea), (b, eb), (*c, ec)]);
                    }
                }
                _ => {}
            }
        }
        for (i, at) in places {
            if let Some(point) = self.points.get_mut(i) {
                point.pos = at;
            }
        }
    }

    /// A trim or break that opens circle `ci` into arcs leaves it no radius of its own for a
    /// pattern radius relation to follow, so the relations naming it go, and with them their
    /// patterns' association, as a trimmed line copy's removed end breaks it (#27474). The
    /// seed and every copy stay where they are as ordinary geometry.
    pub fn release_pattern_radius(&mut self, ci: usize) {
        let before = self.constraints.len();
        self.constraints.retain(|c| !matches!(c.kind, ConstraintKind::PatternRadius { a, b } if a == ci || b == ci));
        if self.constraints.len() != before {
            self.prune_patterns();
        }
    }
    /// Whether copy `t` ends only at its recorded points, as the pattern made it, with no spline
    /// whose helpers it would have to remap.
    fn pristine_copy(&self, t: &PatternInstance) -> bool {
        let recorded: std::collections::HashSet<usize> = t.points.iter().filter_map(|(_, id)| self.resolve_point(id)).collect();
        !t.curves.is_empty()
            && t.curves.iter().all(|id| {
                self.curve_index(id).and_then(|i| self.curves.get(i)).is_some_and(|c| {
                    !matches!(c.kind, CurveKind::Spline { .. })
                        && c.spline_guide_owner().is_none()
                        && c.kind.point_ids().iter().all(|p| recorded.contains(p))
                })
            })
    }

    /// Whether a seed curve of `entities` ends at a point copy `t` does not record: a fillet or
    /// chamfer at the original's corner trimmed it (#34813).
    fn seed_trimmed(&self, entities: &[String], t: &PatternInstance) -> bool {
        let recorded: std::collections::HashSet<usize> = t.points.iter().filter_map(|(seed, _)| self.resolve_point(seed)).collect();
        entities
            .iter()
            .filter_map(|id| self.curve_index(id))
            .filter_map(|i| self.curves.get(i))
            .any(|c| c.kind.point_ids().iter().any(|p| !recorded.contains(p)))
    }

    /// The ends a fillet or chamfer gave the seed curves `cs` of `pattern`, each with the corner
    /// it was cut from: an end the copies do not record, and the recorded point kept on that
    /// curve as a virtual sharp corner, on that end's side (#34813). A pattern of the original
    /// alone records nothing: there it is an end no other seed curve shares, and a point kept
    /// on two seed curves.
    fn trimmed_ends(&self, cs: &[usize], pattern: &SketchPattern) -> Vec<(usize, usize)> {
        let alone = matches!(pattern.kind, SketchPatternKind::Rectangular { count: 1, count2: 1, .. });
        if pattern.instances.is_empty() && !alone {
            return Vec::new();
        }
        self.kept_corners(cs, &self.recorded_seeds(cs, pattern)).into_iter().map(|(_, end, corner)| (end, corner)).collect()
    }

    /// The points of the seed curves `cs` that the copies of `pattern` record. A pattern of the
    /// original alone has the ends two seed curves share, and the points kept on two of them.
    fn recorded_seeds(&self, cs: &[usize], pattern: &SketchPattern) -> std::collections::HashSet<usize> {
        if matches!(pattern.kind, SketchPatternKind::Rectangular { count: 1, count2: 1, .. }) {
            let ends = cs.iter().filter_map(|c| self.curves.get(*c)).flat_map(|c| c.kind.point_ids());
            let on = self.constraints.iter().filter_map(|k| match k.kind {
                ConstraintKind::PointOnCurve { p, c } if cs.contains(&c) => Some(p),
                _ => None,
            });
            let mut seen = std::collections::HashSet::new();
            ends.chain(on).filter(|p| !seen.insert(*p)).collect()
        } else {
            pattern.instances.iter().flat_map(|i| &i.points).filter_map(|(seed, _)| self.resolve_point(seed)).collect()
        }
    }

    /// The corner that a round or bevel cut curve `line`'s `end` from: the `recorded` point kept
    /// on both curves it joins. Unlike [`Self::kept_corners`] this holds wherever the end is, as
    /// after a scale that leaves the round no room.
    fn cut_corner(&self, line: usize, end: usize, recorded: &std::collections::HashSet<usize>) -> Option<usize> {
        let kept_on = |p: usize, c: usize| self.constraints.iter().any(|k| k.kind == ConstraintKind::PointOnCurve { p, c });
        let far = |c: &Curve| c.kind.ends().and_then(|(a, b)| if a == end { Some(b) } else { (b == end).then_some(a) });
        let others: Vec<usize> = self.curves.iter().enumerate().filter(|(i, _)| *i != line).filter_map(|(_, c)| far(c)).collect();
        let next: Vec<usize> = self
            .curves
            .iter()
            .enumerate()
            .filter(|(i, c)| *i != line && c.kind.ends().is_some_and(|(a, b)| others.contains(&a) || others.contains(&b)))
            .map(|(i, _)| i)
            .collect();
        recorded.iter().copied().filter(|p| kept_on(*p, line) && next.iter().any(|c| kept_on(*p, *c))).min()
    }

    /// The ends of the curves `cs` that a fillet or chamfer cut, as (curve, end, corner): the end
    /// is not among the `recorded` points, and the corner is the one of them kept on that curve
    /// as a virtual sharp corner, on that end's side.
    fn kept_corners(&self, cs: &[usize], recorded: &std::collections::HashSet<usize>) -> Vec<(usize, usize, usize)> {
        let mut trimmed = Vec::new();
        for c in cs {
            let Some((a, b)) = self.curves.get(*c).and_then(|c| c.kind.ends()) else { continue };
            for (end, other) in [(a, b), (b, a)] {
                if recorded.contains(&end) {
                    continue;
                }
                let (Some(at), Some(far)) = (self.point(end), self.point(other)) else { continue };
                let corner = self
                    .constraints
                    .iter()
                    .filter_map(|k| match k.kind {
                        ConstraintKind::PointOnCurve { p, c: on } if on == *c && recorded.contains(&p) => Some((p, self.point(p)?)),
                        _ => None,
                    })
                    .map(|(p, pos)| (p, pos.dist(at) - pos.dist(far)))
                    .filter(|(_, side)| *side < 0.0)
                    .min_by(|x, y| x.1.total_cmp(&y.1));
                if let Some((corner, _)) = corner {
                    trimmed.push((*c, end, corner));
                }
            }
        }
        trimmed
    }

    /// The recorded points of copy `instance`.
    fn recorded_copies(&self, instance: &PatternInstance) -> std::collections::HashSet<usize> {
        instance.points.iter().filter_map(|(_, id)| self.resolve_point(id)).collect()
    }

    /// For each of copy `instance`'s `own` points, the copy's corner it was cut from: a round's
    /// centre goes with the corner of the round's ends.
    fn own_corners(&self, instance: &PatternInstance, own: &[usize]) -> Vec<Option<usize>> {
        if own.is_empty() {
            return Vec::new();
        }
        let cs: Vec<usize> = instance.curves.iter().filter_map(|id| self.curve_index(id)).collect();
        let ends = self.kept_corners(&cs, &self.recorded_copies(instance));
        let at = |p: usize| ends.iter().find(|(_, end, _)| *end == p).map(|(_, _, corner)| *corner);
        let rounds: Vec<Vec<usize>> = self
            .curves
            .iter()
            .enumerate()
            .filter(|(i, _)| !cs.contains(i))
            .map(|(_, c)| c.kind.point_ids())
            .filter(|ps| ps.iter().any(|p| at(*p).is_some()))
            .collect();
        own.iter().map(|p| at(*p).or_else(|| rounds.iter().find(|ps| ps.contains(p))?.iter().find_map(|q| at(*q)))).collect()
    }

    /// The rounds and bevels at the corners of `trimmed` (each end with its corner), as (curve,
    /// corner): a curve that joins the two ends of one corner.
    fn corner_rounds(&self, trimmed: &[(usize, usize)]) -> Vec<(usize, usize)> {
        let at = |p: usize| trimmed.iter().find(|(end, _)| *end == p).map(|(_, corner)| *corner);
        let joins = |c: &Curve| {
            let (a, b) = c.kind.ends()?;
            at(a).filter(|corner| a != b && at(b) == Some(*corner))
        };
        self.curves.iter().enumerate().filter_map(|(i, c)| Some((i, joins(c)?))).collect()
    }

    /// The rounds and bevels of patterns' originals that go with the curves `cs`, and are not
    /// among them: both curves such a round joins are. Left behind when they move, it would bend
    /// the original and every copy of it (#34813).
    pub fn pattern_rounds_of(&self, cs: &[usize]) -> Vec<usize> {
        let mut rounds = Vec::new();
        for pattern in &self.patterns {
            let seeds: Vec<usize> = pattern.entities.iter().filter_map(|id| self.curve_index(id)).collect();
            for (round, _) in self.corner_rounds(&self.trimmed_ends(&seeds, pattern)) {
                let Some(kind) = self.curves.get(round).map(|c| &c.kind) else { continue };
                let Some((a, b)) = kind.ends() else { continue };
                let whole = seeds.iter().all(|s| cs.contains(s) || !self.curves.get(*s).is_some_and(|c| c.kind.uses(a) || c.kind.uses(b)));
                let free = kind.point_ids().iter().all(|p| self.points.get(*p).is_some_and(|p| !p.fixed && p.link.is_none()));
                if whole && free && !cs.contains(&round) && !rounds.contains(&round) {
                    rounds.push(round);
                }
            }
        }
        rounds
    }

    /// The virtual sharp corners of patterns' originals that go with the curves `cs`: every
    /// curve such a corner was cut from is one of them, and so is its round or bevel (#34813).
    pub fn pattern_corners_of(&self, cs: &[usize]) -> Vec<usize> {
        let mut corners = Vec::new();
        for pattern in &self.patterns {
            let seeds: Vec<usize> = pattern.entities.iter().filter_map(|id| self.curve_index(id)).collect();
            let trimmed = self.trimmed_ends(&seeds, pattern);
            let rounds = self.corner_rounds(&trimmed);
            for (_, corner) in trimmed {
                let free = self.points.get(corner).is_some_and(|p| !p.fixed && p.link.is_none());
                let whole = self.constraints.iter().all(|k| match k.kind {
                    ConstraintKind::PointOnCurve { p, c } => p != corner || cs.contains(&c),
                    _ => true,
                }) && rounds.iter().all(|(round, at)| *at != corner || cs.contains(round));
                if free && whole && !corners.contains(&corner) {
                    corners.push(corner);
                }
            }
        }
        corners
    }

    /// The points copy `instance` of pattern `old` has of its own: its curves' ends that are not
    /// recorded copies of seed points (a fillet or chamfer at its corner, #34813), and the other
    /// points of the round or bevel joined to them. Points the seeds or other copies use are not.
    fn instance_own_points(&self, old: &SketchPattern, instance: &PatternInstance) -> Vec<usize> {
        let mine: std::collections::HashSet<usize> = instance.curves.iter().filter_map(|id| self.curve_index(id)).collect();
        let patterned: std::collections::HashSet<usize> = old
            .entities
            .iter()
            .chain(old.instances.iter().flat_map(|i| &i.curves))
            .chain(self.patterns.iter().flat_map(|p| p.entities.iter().chain(p.instances.iter().flat_map(|i| &i.curves))))
            .filter_map(|id| self.curve_index(id))
            .collect();
        let recorded: std::collections::HashSet<usize> = instance.points.iter().filter_map(|(_, id)| self.resolve_point(id)).collect();
        let elsewhere: std::collections::HashSet<usize> = patterned
            .iter()
            .filter(|i| !mine.contains(i))
            .filter_map(|i| self.curves.get(*i))
            .flat_map(|c| c.kind.point_ids())
            .chain(old.entities.iter().filter_map(|id| self.resolve_point(id)))
            .collect();
        let free = |p: &usize| !recorded.contains(p) && !elsewhere.contains(p);
        let mut own: Vec<usize> = Vec::new();
        for p in mine.iter().filter_map(|i| self.curves.get(*i)).flat_map(|c| c.kind.point_ids()).filter(free) {
            if !own.contains(&p) {
                own.push(p);
            }
        }
        let joined: Vec<usize> = self
            .curves
            .iter()
            .enumerate()
            .filter(|(i, c)| !patterned.contains(i) && c.kind.point_ids().iter().any(|p| own.contains(p)))
            .flat_map(|(_, c)| c.kind.point_ids())
            .filter(free)
            .collect();
        for p in joined {
            if !own.contains(&p) {
                own.push(p);
            }
        }
        own
    }

    /// Point `old` of a pattern (an original's point, a copy's point or a circular centre) is
    /// now named `new`, as a fillet or chamfer renames the corner it keeps as a virtual sharp
    /// corner. The point and its pattern relations are unchanged, so the pattern keeps it under
    /// the new name instead of naming a point that no longer exists (#34813).
    pub fn rename_pattern_point(&mut self, old: &str, new: &str) {
        for pattern in &mut self.patterns {
            for id in &mut pattern.entities {
                if id == old {
                    *id = new.to_string();
                }
            }
            if let SketchPatternKind::Circular { center, .. } = &mut pattern.kind
                && center == old
            {
                *center = new.to_string();
            }
            for instance in &mut pattern.instances {
                for (seed, copy) in &mut instance.points {
                    for id in [seed, copy] {
                        if id == old {
                            *id = new.to_string();
                        }
                    }
                }
            }
        }
    }

    /// The patterns of `before` that this sketch no longer has while some of their copies are still in
    /// it, now as ordinary geometry (#39672). One whose copies all went with it is not listed.
    pub fn patterns_released_since(&self, before: &[SketchPattern]) -> Vec<String> {
        let kept: std::collections::HashSet<_> = self.patterns.iter().map(|p| p.id.as_str()).collect();
        let curves: std::collections::HashSet<_> = self.curves.iter().map(|c| c.id.as_str()).collect();
        let points: std::collections::HashSet<_> = self.points.iter().map(|p| p.id.as_str()).collect();
        let copies_stay = |pattern: &SketchPattern| {
            pattern.instances.iter().any(|instance| {
                instance.curves.iter().any(|id| curves.contains(id.as_str()))
                    || instance.points.iter().any(|(_, copy)| points.contains(copy.as_str()))
            })
        };
        before.iter().filter(|p| !kept.contains(p.id.as_str()) && copies_stay(p)).map(|p| p.id.clone()).collect()
    }

    /// The constraints and dimensions of `before` that went because the pattern copies they were on
    /// are no longer made (#39672), each by its id and [`ConstraintKind::name`]. The relations that
    /// place the copies themselves are left out.
    pub fn lost_with_pattern_copies(&self, before: &Sketch) -> Vec<(String, &'static str)> {
        let points: std::collections::HashSet<_> = self.points.iter().map(|p| p.id.as_str()).collect();
        let curves: std::collections::HashSet<_> = self.curves.iter().map(|c| c.id.as_str()).collect();
        let copies = || before.patterns.iter().flat_map(|p| &p.instances);
        let gone_points: std::collections::HashSet<_> =
            copies().flat_map(|i| &i.points).map(|(_, copy)| copy.as_str()).filter(|id| !points.contains(id)).collect();
        let mut gone_curves: std::collections::HashSet<_> =
            copies().flat_map(|i| &i.curves).map(String::as_str).filter(|id| !curves.contains(id)).collect();
        for (_, copy_g) in copies().flat_map(|i| &i.groups) {
            if let Some(group) = before.groups.iter().find(|b| b.id == *copy_g)
                && !curves.contains(group.axis.as_str())
            {
                gone_curves.insert(group.axis.as_str());
            }
        }
        if gone_points.is_empty() && gone_curves.is_empty() {
            return Vec::new();
        }
        let kept: std::collections::HashSet<_> = self.constraints.iter().map(|c| c.id.as_str()).collect();
        let on_a_gone_copy = |kind: &ConstraintKind| {
            // An offset's distance names no curves by index; it goes with the offset's sources.
            if let ConstraintKind::OffsetDistance { output, .. } = kind {
                return before
                    .freeform_chain_offsets
                    .iter()
                    .any(|o| o.outputs.contains(output) && o.sources.iter().any(|(id, _)| gone_curves.contains(id.as_str())));
            }
            let (ps, cs) = kind.indices();
            ps.iter().filter_map(|i| before.points.get(*i)).any(|p| gone_points.contains(p.id.as_str()))
                || cs.iter().filter_map(|i| before.curves.get(*i)).any(|c| gone_curves.contains(c.id.as_str()))
        };
        before
            .constraints
            .iter()
            .filter(|c| !matches!(c.kind, ConstraintKind::PatternPoint { .. } | ConstraintKind::PatternRadius { .. }))
            .filter(|c| !kept.contains(c.id.as_str()) && on_a_gone_copy(&c.kind))
            .map(|c| (c.id.clone(), c.kind.name()))
            .collect()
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
        let group_ids: std::collections::HashSet<_> = self.groups.iter().map(|b| b.id.as_str()).collect();
        let open_group = self.open_group_now();
        let open_group_id = open_group.map(|b| b.id.as_str());
        let open_group_axis_pts: std::collections::HashSet<&str> = open_group
            .and_then(|b| self.curve_index(&b.axis))
            .and_then(|a| self.curves.get(a))
            .and_then(|c| c.kind.ends())
            .into_iter()
            .flat_map(|(o, x)| [o, x])
            .filter_map(|i| self.points.get(i))
            .map(|p| p.id.as_str())
            .collect();
        let open_group_outside_pts: std::collections::HashSet<&str> =
            open_group.and_then(|b| b.open.as_ref()).into_iter().flat_map(|o| o.points.iter().map(String::as_str)).collect();
        let open_group_outside_curves: std::collections::HashSet<&str> =
            open_group.and_then(|b| b.open.as_ref()).into_iter().flat_map(|o| o.outside.iter().map(String::as_str)).collect();
        // A set, since each pattern is looked up in it twice below. With a list, a design with
        // many patterns to drop took minutes at every solve.
        let retired: std::collections::HashSet<_> = self
            .patterns
            .iter()
            .filter(|pattern| {
                let seed_open = open_group_id.is_some_and(|oid| {
                    pattern.groups.iter().any(|g| g == oid) || pattern.instances.iter().any(|i| i.groups.iter().any(|(s, _)| s == oid))
                });
                let missing_entity = pattern.entities.iter().any(|id| {
                    if seed_open && !open_group_outside_curves.contains(id.as_str()) {
                        return false;
                    }
                    !curves.contains(id.as_str()) && !points.contains(id.as_str())
                });
                missing_entity
                    || pattern.groups.iter().any(|gid| !group_ids.contains(gid.as_str()))
                    || matches!(&pattern.kind, SketchPatternKind::Circular { center, .. } if !points.contains(center.as_str()))
                    || matches!(&pattern.kind, SketchPatternKind::Rectangular { direction, direction2, .. }
                        if direction.iter().chain(direction2).any(|id| !curves.contains(id.as_str())))
                    || pattern.instances.iter().any(|instance| {
                        instance.groups.iter().any(|(s, c)| !group_ids.contains(s.as_str()) || !group_ids.contains(c.as_str()))
                            || instance.curves.iter().any(|id| !curves.contains(id.as_str()))
                            || instance.points.iter().any(|(p, q)| {
                                !points.contains(q.as_str())
                                    || (!points.contains(p.as_str())
                                        && !(seed_open && !open_group_outside_pts.contains(p.as_str()) && !open_group_axis_pts.contains(p.as_str())))
                            })
                            || instance.constraints.iter().any(|id| !constraint_ids.contains(id.as_str()))
                    })
            })
            .map(|pattern| pattern.id.clone())
            .collect();
        let constraints: std::collections::BTreeSet<_> =
            self.patterns.iter().filter(|p| retired.contains(&p.id)).flat_map(|p| &p.instances).flat_map(|i| i.constraints.iter().cloned()).collect();
        self.patterns.retain(|p| !retired.contains(&p.id));
        self.constraints.retain(|c| {
            !constraints.contains(&c.id) && !matches!(&c.kind, ConstraintKind::PatternSpacing { pattern, .. } if retired.contains(pattern))
        });
    }

    /// Authored spline parameters and conic/arc shapes follow the seed geometry. These values
    /// are not solver unknowns, so their copies must be synchronized before each solve.
    pub(crate) fn refresh_pattern_shapes(&mut self) {
        if self.patterns.is_empty() {
            return;
        }
        let pattern_entities: std::collections::HashSet<&str> =
            self.patterns.iter().flat_map(|pattern| pattern.entities.iter().map(String::as_str)).collect();
        let mut seen = std::collections::HashSet::new();
        let follows_spline_parameters = self.curves.iter().any(|curve| {
            seen.insert(curve.id.as_str())
                && pattern_entities.contains(curve.id.as_str())
                && matches!(curve.kind, CurveKind::Spline { control: false, .. })
                && curve.fit_parameters.is_some()
        });
        if !(follows_spline_parameters || self.curves.iter().any(|curve| matches!(curve.kind, CurveKind::Conic { .. } | CurveKind::Arc { .. }))) {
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
        let open_group_id = self.open_group_now().map(|b| b.id.clone());
        let held_patterns: std::collections::HashSet<String> =
            self.groups.iter().filter(|b| !b.is_open()).flat_map(|b| b.patterns.iter().map(|gp| gp.pattern.clone())).collect();
        for ((pattern, sources), copies) in self.patterns.iter().zip(&sources).zip(&copies) {
            if held_patterns.contains(&pattern.id)
                || open_group_id.as_deref().is_some_and(|oid| {
                    pattern.groups.iter().any(|g| g == oid) || pattern.instances.iter().any(|i| i.groups.iter().any(|(s, _)| s == oid))
                })
            {
                continue;
            }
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
                    if matches!(source.kind, CurveKind::Spline { control: false, .. })
                        && let Some(copy) = *copy
                        && let Some(target) = self.curves.get_mut(copy)
                        && matches!(target.kind, CurveKind::Spline { control: false, .. })
                    {
                        target.fit_parameters.clone_from(&source.fit_parameters);
                    }
                    if let CurveKind::Arc { c, a, b } = source.kind {
                        let mapped = |p: usize| {
                            self.points
                                .get(p)
                                .and_then(|p| instance.points.iter().find(|(id, _)| *id == p.id))
                                .and_then(|(_, id)| points.get(id.as_str()).copied())
                        };
                        // A fillet or chamfer at the copy's corner trimmed its arc to an end of
                        // its own (#34813): that end is the copy's, not the seed's to restore.
                        let own_end = copy.and_then(|i| self.curves.get(i)).is_some_and(|curve| match curve.kind {
                            CurveKind::Arc { a, b, .. } => {
                                [a, b].into_iter().any(|p| self.points.get(p).is_none_or(|p| !instance.points.iter().any(|(_, id)| *id == p.id)))
                            }
                            _ => false,
                        });
                        if !own_end
                            && let (Some(c), Some(a), Some(b), Some(copy)) = (mapped(c), mapped(a), mapped(b), *copy)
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
        let groups_by_id = std::cell::LazyCell::new(|| self.groups.iter().map(|b| (b.id.as_str(), b)).collect::<std::collections::HashMap<_, _>>());
        let open_group = self.open_group_now();
        let open_group_id = open_group.map(|b| b.id.as_str());
        let open_group_axis_pts: std::collections::HashSet<&str> = open_group
            .and_then(|b| self.curve_index(&b.axis))
            .and_then(|a| self.curves.get(a))
            .and_then(|c| c.kind.ends())
            .into_iter()
            .flat_map(|(o, x)| [o, x])
            .filter_map(|i| self.points.get(i))
            .map(|p| p.id.as_str())
            .collect();
        let open_group_outside_pts: std::collections::HashSet<&str> =
            open_group.and_then(|b| b.open.as_ref()).into_iter().flat_map(|o| o.points.iter().map(String::as_str)).collect();
        let mut ids = std::collections::BTreeSet::new();
        let mut claimed_copy_groups = std::collections::HashSet::new();
        let mut copy_edges: std::collections::HashMap<&str, Vec<&str>> = std::collections::HashMap::new();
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
                || pattern.groups.len() > crate::CEILING_CURVES
                || pattern.instances.len() >= 500
            {
                return Err(SketchError::Invalid("invalid sketch pattern".into()));
            }
            let mut seed_groups_seen = std::collections::HashSet::new();
            for gid in &pattern.groups {
                if gid.is_empty() || gid.len() > 512 || !seed_groups_seen.insert(gid.as_str()) || !groups_by_id.contains_key(gid.as_str()) {
                    return Err(SketchError::Invalid("invalid sketch pattern group".into()));
                }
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
            let seed_open = open_group_id.is_some_and(|oid| {
                pattern.groups.iter().any(|g| g == oid) || pattern.instances.iter().any(|i| i.groups.iter().any(|(s, _)| s == oid))
            });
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
                    || instance.groups.len() > crate::CEILING_CURVES
                    || instance.curves.iter().any(|id| !valid_id(id) || !curves.contains_key(id.as_str()))
                    || instance.points.iter().any(|(p, q)| {
                        !valid_id(p)
                            || !valid_id(q)
                            || !points.contains(q.as_str())
                            || (!points.contains(p.as_str())
                                && !(seed_open && !open_group_outside_pts.contains(p.as_str()) && !open_group_axis_pts.contains(p.as_str())))
                    })
                    || instance.constraints.iter().any(|id| !valid_id(id) || !relations.contains(id.as_str()))
                {
                    return Err(SketchError::Invalid("invalid sketch pattern instance".into()));
                }
                let mut mapped_seeds: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
                for (seed_g, copy_g) in &instance.groups {
                    if !valid_id(seed_g) || !valid_id(copy_g) || seed_g == copy_g {
                        return Err(SketchError::Invalid("invalid sketch pattern instance group".into()));
                    }
                    if !pattern.groups.iter().any(|g| g == seed_g) || !mapped_seeds.insert(seed_g.as_str()) {
                        return Err(SketchError::Invalid("sketch pattern instance group does not match declared seed groups".into()));
                    }
                    let (Some(_), Some(copy)) = (groups_by_id.get(seed_g.as_str()), groups_by_id.get(copy_g.as_str())) else {
                        return Err(SketchError::Invalid("unknown group in sketch pattern instance".into()));
                    };
                    if copy.is_open() || !claimed_copy_groups.insert(copy_g.as_str()) {
                        return Err(SketchError::Invalid("invalid copy group in sketch pattern instance".into()));
                    }
                    copy_edges.entry(seed_g.as_str()).or_default().push(copy_g.as_str());
                }
                if mapped_seeds.len() != pattern.groups.len() {
                    return Err(SketchError::Invalid("incomplete sketch pattern instance group mapping".into()));
                }
            }
        }
        // Reject cycles in the seed-group -> copy-group dependency graph.
        if !copy_edges.is_empty() {
            let mut state: std::collections::HashMap<&str, u8> = std::collections::HashMap::new();
            for &start in copy_edges.keys() {
                if state.contains_key(start) {
                    continue;
                }
                let mut stack: Vec<(&str, usize)> = vec![(start, 0)];
                state.insert(start, 1);
                while let Some((node, next_i)) = stack.pop() {
                    let children = copy_edges.get(node).map(Vec::as_slice).unwrap_or(&[]);
                    if let Some(&child) = children.get(next_i) {
                        stack.push((node, next_i + 1));
                        match state.get(child).copied() {
                            Some(1) => return Err(SketchError::Invalid("cyclic sketch pattern group references".into())),
                            Some(2) => {}
                            _ => {
                                state.insert(child, 1);
                                stack.push((child, 0));
                            }
                        }
                    } else {
                        state.insert(node, 2);
                    }
                }
            }
        }
        // Verify each mapped copy group's member curves and axis endpoints belong to its instance
        // (checked after cycles so cyclic references keep their specific error).
        if !copy_edges.is_empty() {
            let axis_end_ids = |axis: &str| -> Option<(&str, &str)> {
                let (a, b) = curves.get(axis)?.kind.ends()?;
                Some((self.points.get(a)?.id.as_str(), self.points.get(b)?.id.as_str()))
            };
            for pattern in &self.patterns {
                for instance in &pattern.instances {
                    if instance.groups.is_empty() {
                        continue;
                    }
                    let inst_curves: std::collections::HashSet<&str> = instance.curves.iter().map(String::as_str).collect();
                    let inst_points: std::collections::HashSet<(&str, &str)> =
                        instance.points.iter().map(|(s, c)| (s.as_str(), c.as_str())).collect();
                    for (seed_g, copy_g) in &instance.groups {
                        let (Some(seed), Some(copy)) = (groups_by_id.get(seed_g.as_str()), groups_by_id.get(copy_g.as_str())) else {
                            return Err(SketchError::Invalid("unknown group in sketch pattern instance".into()));
                        };
                        if !copy.curves.iter().all(|cid| inst_curves.contains(cid.as_str())) {
                            return Err(SketchError::Invalid("copy group curves do not belong to sketch pattern instance".into()));
                        }
                        let (Some((so, sx)), Some((co, cx))) = (axis_end_ids(&seed.axis), axis_end_ids(&copy.axis)) else {
                            return Err(SketchError::Invalid("group in sketch pattern instance has no valid axis".into()));
                        };
                        if !inst_points.contains(&(so, co)) || !inst_points.contains(&(sx, cx)) {
                            return Err(SketchError::Invalid("copy group axis does not map from seed group in sketch pattern instance".into()));
                        }
                    }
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
pub(crate) fn linear_displacement(sk: &Sketch, kind: &SketchPatternKind, [i, j]: [usize; 2], fallback: Vec2) -> (Vec2, [Option<(usize, Vec2)>; 2]) {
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
/// A copied curve that ends at the first point of a pair in `ends` ends at the second instead.
fn copy_through(
    sk: &mut Sketch,
    cs: &[usize],
    ps: &[usize],
    ends: &[(usize, usize)],
    f: &dyn Fn(Vec2) -> Vec2,
) -> Result<(Vec<usize>, Vec<(usize, usize)>), SketchError> {
    if sk.curves.len().saturating_add(cs.len()) > crate::limits::max_curves() {
        return Err(crate::SketchError::TooLarge);
    }
    let end = |q: usize| ends.iter().find(|x| x.0 == q).map(|x| x.1).unwrap_or(q);
    let mut map: Vec<(usize, usize)> = Vec::new();
    for q in &involved_points(sk, cs, ps) {
        let q = &end(*q);
        if map.iter().any(|x| x.0 == *q) {
            continue;
        }
        let pos = sk.point(*q).unwrap_or_default();
        let n = sk.add_point(f(pos), None)?;
        map.push((*q, n));
    }
    let m = |q: usize| map.iter().find(|x| x.0 == end(q)).map(|x| x.1).unwrap_or(q);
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
            differentiability: cu.differentiability,
            fit_parameters: cu.fit_parameters.clone(),
            cut_from: None,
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

/// The rigid motion (a turn and a shift) taking each pair's first point to its second, as
/// solidcore fits it. None without a pair.
fn rigid_motion(pairs: &[(Vec2, Vec2)]) -> Option<impl Fn(Vec2) -> Vec2> {
    let motion = cad_geom::rigid::Rigid2::fitted(pairs)?;
    Some(move |p: Vec2| motion.point(p))
}

fn rotate(c: Vec2, ang: f64) -> impl Fn(Vec2) -> Vec2 {
    move |q: Vec2| {
        let d = q - c;
        let (s, co) = ang.det_sin_cos();
        c + Vec2::new(d.x * co - d.y * s, d.x * s + d.y * co)
    }
}

/// Each id's first index, as `position` finds it.
pub(crate) fn first_index<'a>(ids: impl Iterator<Item = &'a str>) -> std::collections::HashMap<&'a str, usize> {
    let mut map = std::collections::HashMap::new();
    for (i, id) in ids.enumerate() {
        map.entry(id).or_insert(i);
    }
    map
}

/// A direction a driven pattern steps along, as the solve reads it.
#[derive(Clone, Copy, Debug)]
enum Way {
    Fixed(Vec2),
    Line(usize),
    Across(usize),
}

#[derive(Clone, Copy, Debug)]
enum Spacing {
    /// The pair's steps are distances.
    Given,
    /// Measured by the pair at this index: its copy's step along the direction over its slot's.
    Measured(usize),
}

/// A rectangular pattern with a driven spacing, as the solve reads it: each copy point its
/// seed point moved by its slot's steps of each spacing. A driven spacing is one more unknown,
/// measured by its first copy along that direction, which keeps only its row across it.
#[derive(Clone, Debug)]
pub(crate) struct DrivenPattern {
    /// Seed point, copy point, and the copy's steps along each direction: a count of spacings
    /// along a driven one, a distance along the other.
    pairs: Vec<(usize, usize, f64, f64)>,
    ways: [Way; 2],
    spacing: [Spacing; 2],
}

type At<'a> = &'a dyn Fn(usize) -> Vec2;
type LineAt<'a> = &'a dyn Fn(usize) -> (Vec2, Vec2);

impl DrivenPattern {
    fn units(&self, line: LineAt) -> [Vec2; 2] {
        let unit = |way: Way| match way {
            Way::Fixed(u) => u,
            Way::Line(l) => {
                let (a, b) = line(l);
                (b - a).normalized().unwrap_or(Vec2::X)
            }
            Way::Across(l) => {
                let (a, b) = line(l);
                (b - a).normalized().unwrap_or(Vec2::X).perp()
            }
        };
        [unit(self.ways[0]), unit(self.ways[1])]
    }

    fn spacings(&self, p: At, u: [Vec2; 2]) -> [f64; 2] {
        let one = |k: usize| match self.spacing[k] {
            Spacing::Given => 1.0,
            Spacing::Measured(r) => {
                let Some(&(a, b, m1, m2)) = self.pairs.get(r) else { return 0.0 };
                let m = if k == 0 { m1 } else { m2 };
                (p(b) - p(a)).dot(u[k]) / m
            }
        };
        [one(0), one(1)]
    }

    /// The spacing of the second direction, or the first.
    pub(crate) fn spacing(&self, second: bool, p: At, line: LineAt) -> f64 {
        let u = self.units(line);
        self.spacings(p, u)[usize::from(second)]
    }

    pub(crate) fn reads(&self) -> (Vec<usize>, Vec<usize>) {
        let points = self.pairs.iter().flat_map(|(a, b, _, _)| [*a, *b]).collect();
        let lines = self.ways.iter().filter_map(|w| match w {
            Way::Line(l) | Way::Across(l) => Some(*l),
            Way::Fixed(_) => None,
        });
        (points, lines.collect())
    }

    pub(crate) fn rows(&self, p: At, line: LineAt, out: &mut Vec<f64>) {
        let u = self.units(line);
        let s = self.spacings(p, u);
        for (n, &(a, b, m1, m2)) in self.pairs.iter().enumerate() {
            let delta = p(b) - p(a) - u[0] * (m1 * s[0]) - u[1] * (m2 * s[1]);
            match self.spacing.iter().position(|x| matches!(x, Spacing::Measured(r) if *r == n)) {
                Some(k) => out.push(delta.dot(u[k].perp())),
                None => out.extend([delta.x, delta.y]),
            }
        }
    }
}

impl Sketch {
    /// Each rectangular pattern with a driven spacing, with the constraint indices of the
    /// relations its block stands for.
    pub(crate) fn driven_patterns(&self) -> Vec<(DrivenPattern, Vec<usize>)> {
        let driven: Vec<(&str, bool)> = self
            .constraints
            .iter()
            .filter_map(|c| match &c.kind {
                ConstraintKind::PatternSpacing { pattern, second, .. } if c.driven => Some((pattern.as_str(), *second)),
                _ => None,
            })
            .collect();
        if driven.is_empty() {
            return Vec::new();
        }
        self.patterns
            .iter()
            .enumerate()
            .filter_map(|(index, pattern)| {
                if self.is_closed_group_pattern(&pattern.id) {
                    return None;
                }
                let which = [false, true].map(|second| driven.contains(&(pattern.id.as_str(), second)) && pattern.kind.steps(second));
                if !which.contains(&true) {
                    return None;
                }
                self.driven_pattern(index, which)
            })
            .collect()
    }

    /// Pattern `index` as a solve reads it, its spacings driven as `which` says: `None` unless it
    /// is rectangular and each driven direction is set by count and spacing.
    fn driven_pattern(&self, index: usize, which: [bool; 2]) -> Option<(DrivenPattern, Vec<usize>)> {
        let pattern = self.patterns.get(index)?;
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
        } = &pattern.kind
        else {
            return None;
        };
        for (driven, row) in which.iter().zip([row, row2]) {
            if *driven && !(row.distance == PatternDistance::CountSpacing && row.offsets.is_empty()) {
                return None;
            }
        }
        let line = |id: &Option<String>| id.as_deref().and_then(|id| self.curve_index(id));
        let (l1, l2) = (line(direction), line(direction2));
        let follows = dir2.is_none() && direction2.is_none();
        let first = match l1 {
            Some(l) => Way::Line(l),
            None => Way::Fixed(*dir),
        };
        let second = match (l2, l1, follows) {
            (Some(l), _, _) => Way::Line(l),
            (None, Some(l), true) => Way::Across(l),
            (None, None, true) => Way::Fixed(dir.perp()),
            (None, _, false) => Way::Fixed(dir2.unwrap_or(Vec2::ZERO)),
        };
        let ids: std::collections::HashMap<&str, usize> = self.constraints.iter().enumerate().map(|(i, c)| (c.id.as_str(), i)).collect();
        let mut pairs = Vec::new();
        let mut relations = Vec::new();
        let mut reference = [None, None];
        let step = |driven: bool, row: &SketchPatternRow, k: usize, spacing: f64, alignment: PatternAlignment, reversed: bool| {
            if driven { alignment.multiplier(k, reversed) } else { row.offset(k, spacing, alignment, reversed) }
        };
        for instance in &pattern.instances {
            let [i, j] = instance.index;
            let steps = (step(which[0], row, i, *spacing, *alignment, *reversed), step(which[1], row2, j, *spacing2, *alignment2, *reversed2));
            for cid in &instance.constraints {
                let Some(&ci) = ids.get(cid.as_str()) else { continue };
                let Some(ConstraintKind::PatternPoint { p, q, .. }) = self.constraints.get(ci).map(|c| &c.kind) else { continue };
                let (p, q) = (*p, *q);
                relations.push(ci);
                if reference[0].is_none() && j == 0 && steps.0 != 0.0 {
                    reference[0] = Some(pairs.len());
                } else if reference[1].is_none() && i == 0 && steps.1 != 0.0 {
                    reference[1] = Some(pairs.len());
                }
                pairs.push((p, q, steps.0, steps.1));
            }
        }
        let measured = |driven: bool, r: Option<usize>| if driven { r.map(Spacing::Measured) } else { Some(Spacing::Given) };
        let spacing = [measured(which[0], reference[0])?, measured(which[1], reference[1])?];
        Some((DrivenPattern { pairs, ways: [first, second], spacing }, relations))
    }
}

impl Sketch {
    /// Whether `pattern` has a seed group currently open for editing its contents (so document
    /// parameter refreshes defer rebuilding its copies until the seed group closes).
    pub fn pattern_has_open_seed_group(&self, pattern: &SketchPattern) -> bool {
        let Some(open) = self.open_group_now() else { return false };
        pattern.groups.iter().any(|gid| gid == &open.id) || pattern.instances.iter().any(|i| i.groups.iter().any(|(s, _)| s == &open.id))
    }

    /// The spacing dimensions, as (pattern id, second, value, driven).
    fn spacing_dimensions(&self) -> Vec<(String, bool, f64, bool)> {
        self.constraints
            .iter()
            .filter_map(|c| match &c.kind {
                ConstraintKind::PatternSpacing { pattern, second, value } => {
                    self.patterns.iter().any(|p| p.id == *pattern).then(|| (pattern.clone(), *second, *value, c.driven))
                }
                _ => None,
            })
            .collect()
    }

    /// Set each pattern's spacings from their driving dimensions, and refuse a driven one the
    /// solve can't find. A driven spacing with no copy along it, a count a parameter took to 1,
    /// waits for one.
    pub fn refresh_pattern_spacings(&mut self) -> Result<(), SketchError> {
        for (pat_id, second, value, driven) in self.spacing_dimensions() {
            let Some(index) = self.patterns.iter().position(|p| p.id == pat_id) else { continue };
            if self.patterns.get(index).is_some_and(|p| self.is_closed_group_pattern(&p.id) || self.pattern_has_open_seed_group(p)) {
                continue;
            }
            if driven {
                let steps = self.patterns.get(index).is_some_and(|p| p.kind.steps(second));
                if steps && self.driven_pattern(index, [!second, second]).is_none() {
                    return Err(SketchError::Invalid("only a rectangular pattern set by count and spacing can have a driven spacing".into()));
                }
                continue;
            }
            let Some(mut kind) = self.patterns.get(index).map(|p| p.kind.clone()) else { continue };
            if let SketchPatternKind::Rectangular { spacing, spacing2, .. } = &mut kind {
                let slot = if second { spacing2 } else { spacing };
                if *slot == value {
                    continue;
                }
                *slot = value;
            }
            self.update_pattern(index, kind)?;
        }
        Ok(())
    }

    /// A driven spacing's measured value, as the pattern's own, its relations restated at it.
    pub(crate) fn keep_driven_spacings(&mut self) {
        for (pat_id, second, value, driven) in self.spacing_dimensions() {
            if !driven || !value.is_finite() || value.abs() > crate::MAX_COORD {
                continue;
            }
            let Some(index) = self.patterns.iter().position(|p| p.id == pat_id) else { continue };
            if self.patterns.get(index).is_some_and(|p| self.is_closed_group_pattern(&p.id) || self.pattern_has_open_seed_group(p)) {
                continue;
            }
            let Some(pattern) = self.patterns.get_mut(index) else { continue };
            if let SketchPatternKind::Rectangular { spacing, spacing2, .. } = &mut pattern.kind {
                *if second { spacing2 } else { spacing } = value;
            }
            let Some(pattern) = self.patterns.get(index).cloned() else { continue };
            let ids: std::collections::HashMap<String, usize> = self.constraints.iter().enumerate().map(|(i, c)| (c.id.clone(), i)).collect();
            for instance in &pattern.instances {
                let (offset, directions) = linear_displacement(self, &pattern.kind, instance.index, Vec2::ZERO);
                for cid in &instance.constraints {
                    if let Some(c) = ids.get(cid).and_then(|i| self.constraints.get_mut(*i))
                        && let ConstraintKind::PatternPoint { offset: o, directions: d, .. } = &mut c.kind
                    {
                        *o = offset;
                        *d = directions;
                    }
                }
            }
        }
    }

    /// What a spacing dimension of pattern `id` measures, while it is driven.
    pub(crate) fn measured_spacing(&self, id: &str, second: bool, p: At, line: LineAt) -> Option<f64> {
        let index = self.patterns.iter().position(|x| x.id == id)?;
        let (pattern, _) = self.driven_pattern(index, [!second, second])?;
        matches!(pattern.spacing[usize::from(second)], Spacing::Measured(_)).then(|| pattern.spacing(second, p, line))
    }
}

impl Sketch {
    /// Where a spacing dimension of pattern `id` runs: from the seed's first point to its copy
    /// one step along the direction.
    pub fn pattern_spacing_points(&self, id: &str, second: bool) -> Option<(Vec2, Vec2)> {
        let pattern = self.patterns.iter().find(|p| p.id == id)?;
        let slot = if second { [0, 1] } else { [1, 0] };
        let (seed, copy) = pattern.instances.iter().find(|i| i.index == slot)?.points.first()?;
        Some((self.point(self.resolve_point(seed)?)?, self.point(self.resolve_point(copy)?)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fit_spline(sketch: &mut Sketch, differentiability: u8) -> usize {
        let points =
            [(0.0, 0.0), (10.0, 4.0), (20.0, -3.0), (30.0, 0.0)].into_iter().map(|(x, y)| sketch.add_point(Vec2::new(x, y), None).unwrap()).collect();
        let curve = sketch
            .add_curve(CurveKind::Spline { pts: points, control: false, degree: 5, periodic: false, nurbs: None, handles: Vec::new() }, None)
            .unwrap();
        sketch.curves[curve].differentiability = Some(differentiability);
        sketch.refresh_spline_derivative_cache().unwrap();
        sketch.validate_spline_handles().unwrap();
        curve
    }

    fn rectangular(count: usize) -> SketchPatternKind {
        SketchPatternKind::Rectangular {
            dir: Vec2::X,
            dir2: None,
            direction: None,
            direction2: None,
            count,
            spacing: 40.0,
            count2: 1,
            spacing2: 0.0,
            alignment: PatternAlignment::Right,
            alignment2: PatternAlignment::Right,
            reversed: false,
            reversed2: false,
            row: Box::new(SketchPatternRow::default()),
            row2: Box::new(SketchPatternRow::default()),
        }
    }

    fn add_pattern(sketch: &mut Sketch, curve: usize, kind: SketchPatternKind) {
        let id = sketch.fresh("pat").unwrap();
        let entity = sketch.curves[curve].id.clone();
        sketch.patterns.push(SketchPattern {
            id,
            entities: vec![entity],
            groups: Vec::new(),
            kind: kind.clone(),
            count_expression: None,
            instances: Vec::new(),
            expressions: Default::default(),
        });
        sketch.update_pattern(0, kind).unwrap();
    }

    #[test]
    fn pattern_copies_keep_solver_owned_derivatives_without_relations() {
        let mut sketch = Sketch::new();
        let seed = fit_spline(&mut sketch, 3);
        add_pattern(&mut sketch, seed, rectangular(2));

        let noneditable = sketch.noneditable_derivative_points();
        assert!(!noneditable.is_empty(), "the C3 quintic has solver-owned middle second derivatives");
        assert!(sketch.patterns[0].instances[0].curves.iter().any(|id| {
            sketch.curve_index(id).is_some_and(|index| matches!(&sketch.curves[index].kind, CurveKind::Spline { handles, .. } if !handles.is_empty()))
        }));
        for constraint in &sketch.constraints {
            if matches!(constraint.kind, ConstraintKind::PatternPoint { .. }) {
                let (points, _) = constraint.kind.indices();
                assert!(points.iter().all(|point| !noneditable.contains(point)), "{constraint:?} constrains a solver-owned derivative");
            }
        }
        sketch.validate_spline_handles().unwrap();
        sketch.validate_patterns().unwrap();
    }

    #[test]
    fn control_spline_conversion_refuses_a_spline_that_belongs_to_a_pattern() {
        let mut sketch = Sketch::new();
        let points =
            [(0.0, 0.0), (10.0, 4.0), (20.0, -3.0), (30.0, 0.0)].into_iter().map(|(x, y)| sketch.add_point(Vec2::new(x, y), None).unwrap()).collect();
        let spline = sketch
            .add_curve(CurveKind::Spline { pts: points, control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, Some("c1"))
            .unwrap();
        add_pattern(&mut sketch, spline, rectangular(2));
        let before = sketch.clone();

        assert!(sketch.convert_spline_to_fit_point(spline).is_err());
        assert_eq!(sketch, before, "a refused conversion leaves the seed, copies and constraints intact");
    }

    #[test]
    fn fit_parameter_edits_update_existing_and_new_pattern_copies() {
        let mut sketch = Sketch::new();
        let seed = fit_spline(&mut sketch, 2);
        add_pattern(&mut sketch, seed, rectangular(2));
        let seed_id = sketch.curves[seed].id.clone();

        sketch.set_fit_point_span_parameter_interval(seed, 0, 2.0).unwrap();
        let expected = sketch.curves[seed].fit_parameters.clone().expect("the spline parameters");
        assert_eq!(expected.as_slice(), &[0.0, 2.0, 3.0, 4.0]);
        let first_copy = sketch.patterns[0].instances[0].curves[0].clone();
        let first = sketch.curve_index(&first_copy).expect("the existing pattern copy");
        assert_eq!(sketch.curves[first].fit_parameters.as_ref(), Some(&expected));

        sketch.update_pattern(0, rectangular(3)).unwrap();
        for instance in &sketch.patterns[0].instances {
            let copy_id = instance.curves.first().expect("a copied spline");
            let copy = sketch.curve_index(copy_id).expect("the copied spline still exists");
            assert_eq!(sketch.curves[copy].fit_parameters.as_ref(), Some(&expected));
        }
        assert_eq!(sketch.curve_index(&seed_id), Some(seed));
    }
}
