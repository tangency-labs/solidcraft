//! The numbers of a pattern's or mirror's copies, which name their faces and edges
//! (`F2:side@F4.3`): each place of a copy keeps the number it got first (#39109).
//!
//! A place is a position in the feature's own grid, followed by one in the grid of each pattern or
//! mirror among its sources that the copy came through. Counted through the grid as it is laid out
//! now, a higher second count would give the numbers of the later rows to other places, and a pick
//! saved on a copy would move with its number. So the feature keeps the grids it had
//! ([`Feature::copy_places`]): the places of the first are numbered through it, then those each later
//! grid added. The places of a grid that shrank keep their numbers, unused until they come back. A
//! feature that keeps no grid is numbered through the present one.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use super::{
    Document, Feature, FeatureCopies, MAX_INSTANCES, MAX_NESTING, Model, PatternKind, PatternRowValues, PatternStep, Result, copied_sources,
    copy_order, driven_tables, evaluation_values, pattern_count, pattern_row, pattern_step, source_feature, values_with_driven,
};
use crate::expr::Value;
use crate::{CopyLevel, DocError, FeatureId, PatternDistance};

/// A feature cannot expose new names if their places would not fit in its saved history.
const MAX_KEPT_PLACES: usize = 4 * MAX_INSTANCES * MAX_NESTING;

fn size(grid: &[CopyLevel]) -> usize {
    if grid.is_empty() { 0 } else { grid.iter().fold(1, |n, level| n.saturating_mul(level.1)) }
}

/// The places of `grid` in the order its copies are made: the innermost level first.
fn places(grid: &[CopyLevel]) -> impl Iterator<Item = Vec<PatternStep>> + '_ {
    (0..size(grid)).map(move |mut at| {
        let mut steps = Vec::with_capacity(grid.len());
        for CopyLevel(owner, copies, columns) in grid.iter().rev() {
            // Instance 0 of every level is the original, which is no copy.
            steps.push(pattern_step(*owner, at % copies + 1, (*columns).max(1)));
            at /= copies;
        }
        steps.reverse();
        steps
    })
}

/// The places of the copies that the one at `place` is made within, nearest first.
fn enclosing(place: &[PatternStep]) -> impl Iterator<Item = &[PatternStep]> {
    (1..place.len()).rev().filter_map(move |depth| place.get(..depth))
}

/// The kept grids that count, up to [`MAX_KEPT_PLACES`].
fn counted(kept: &[Vec<CopyLevel>]) -> impl Iterator<Item = &[CopyLevel]> {
    let mut left = MAX_KEPT_PLACES;
    kept.iter().map(Vec::as_slice).take_while(move |grid| {
        // As in walk: the outer copier plus at most MAX_NESTING sources. Each place
        // allocates one step per level, even for levels with a single copy.
        if grid.len() > MAX_NESTING + 1 {
            return false;
        }
        let Some(rest) = left.checked_sub(size(grid)) else { return false };
        left = rest;
        true
    })
}

/// Whether every place of `grid` is one of `kept`, level by level.
fn covers(kept: &[CopyLevel], grid: &[CopyLevel]) -> bool {
    kept.len() == grid.len()
        && kept.iter().zip(grid).all(|(CopyLevel(a, had, wide), CopyLevel(b, has, columns))| {
            let (wide, columns) = ((*wide).max(1), (*columns).max(1));
            let full_rows = had.saturating_add(1) / wide;
            a == b && (wide == columns && had >= has || columns <= wide && has.saturating_add(1).div_ceil(columns) <= full_rows)
        })
}

/// Whether `grid` starts with the places of `last`, in the same order: its outermost level, which
/// varies slowest, only got more rows.
fn continues(last: &[CopyLevel], grid: &[CopyLevel]) -> bool {
    match (last, grid) {
        ([CopyLevel(a, had, wide), inner @ ..], [CopyLevel(b, has, columns), rest @ ..]) => a == b && wide == columns && had <= has && inner == rest,
        _ => false,
    }
}

/// `kept` with the grids `now` that have places none of them has.
fn keeping(kept: &[Vec<CopyLevel>], now: &[Vec<CopyLevel>]) -> Result<Vec<Vec<CopyLevel>>> {
    let mut grids = kept.to_vec();
    for grid in now {
        if grids.iter().any(|kept| covers(kept, grid)) {
            continue;
        }
        if grids.last().is_some_and(|last| continues(last, grid)) {
            grids.pop();
        }
        grids.push(grid.clone());
    }
    if counted(&grids).count() != grids.len() {
        return Err(DocError::Invalid(format!(
            "this pattern or mirror can't save the names of its copies: its layouts so far may have {MAX_KEPT_PLACES} places in total and nest {} deep. Go back to counts it had before, or delete it and make it again",
            MAX_NESTING + 1
        )));
    }
    Ok(grids)
}

/// One level: `pattern` laid out by feature `owner`, or a mirror's one copy.
fn level(vals: &BTreeMap<String, Value>, owner: FeatureId, pattern: Option<&PatternKind>) -> Result<CopyLevel> {
    let Some(pattern) = pattern else { return Ok(CopyLevel(owner, 1, 1)) };
    let columns = pattern.rectangular_columns(vals)?;
    let columns = if pattern.leaves_out_direction_2() { 1 } else { columns };
    let places = match pattern {
        PatternKind::Circular { count, .. } | PatternKind::Path { count, .. } => pattern_count(vals, count)?,
        PatternKind::Rectangular { count1, spacing1, extent1, distance1, copy_at_end1, alignment, reference1, spacing_list1, .. } => {
            let rows = if reference1.is_some() || *distance1 == PatternDistance::CountTotal {
                pattern_count(vals, count1)?
            } else {
                let values = PatternRowValues {
                    distance: *distance1,
                    count: Some(count1),
                    spacing: Some(spacing1),
                    extent: extent1.as_deref(),
                    spacing_list: spacing_list1,
                    copy_at_end: *copy_at_end1,
                };
                pattern_row(vals, values, *alignment)?.count
            };
            rows.saturating_mul(columns)
        }
    };
    Ok(CopyLevel(owner, places.saturating_sub(1), columns))
}

/// A To Object pattern without a seed produces no transforms, even if its count is positive.
fn no_reference_seed(doc: &Document, features: &[FeatureId], pattern: Option<&PatternKind>) -> bool {
    matches!(pattern, Some(PatternKind::Rectangular { reference1, reference2, .. }) if reference1.is_some() || reference2.is_some())
        && !features.is_empty()
        && features.iter().all(|id| doc.feature(id.0).is_some_and(|f| f.suppressed))
}

/// The grids a pattern (`pattern`) or mirror of `features` lays its copies out in now, in the order
/// [`super::copy_plan`] numbers them: its own, then one for each pattern or mirror among its sources.
fn grids(doc: &Document, vals: &BTreeMap<String, Value>, features: &[FeatureId], pattern: Option<&PatternKind>) -> Result<Vec<Vec<CopyLevel>>> {
    fn walk(
        doc: &Document,
        vals: &BTreeMap<String, Value>,
        features: &[FeatureId],
        outer: &[CopyLevel],
        left: &mut usize,
        out: &mut Vec<Vec<CopyLevel>>,
    ) -> Result<()> {
        for id in copy_order(doc, features)? {
            let src = source_feature(doc, id)?;
            let Some((inner, pattern)) = copied_sources(doc, src).filter(|_| !src.suppressed) else { continue };
            if no_reference_seed(doc, inner, pattern) {
                continue;
            }
            let mut grid = outer.to_vec();
            grid.push(level(vals, id, pattern)?);
            let places = size(&grid);
            *left = left
                .checked_sub(places)
                .filter(|_| outer.len() <= MAX_NESTING)
                .ok_or_else(|| DocError::Invalid("too many pattern instances".into()))?;
            if places > 0 {
                out.push(grid.clone());
                walk(doc, vals, inner, &grid, left, out)?;
            }
        }
        Ok(())
    }
    if no_reference_seed(doc, features, pattern) {
        return Ok(Vec::new());
    }
    let own = vec![level(vals, FeatureId::DANGLING, pattern)?];
    match size(&own) {
        0 => return Ok(Vec::new()),
        1..=MAX_INSTANCES => {}
        _ => return Err(DocError::Invalid("too many pattern instances".into())),
    }
    let mut out = vec![own.clone()];
    walk(doc, vals, features, &own, &mut (MAX_INSTANCES * MAX_NESTING), &mut out)?;
    Ok(out)
}

/// The number of every place of the grids `kept`, then of those only `now` has.
fn numbers(kept: &[Vec<CopyLevel>], now: &[Vec<CopyLevel>]) -> HashMap<Vec<PatternStep>, usize> {
    let mut numbers = HashMap::new();
    for place in counted(kept).chain(now.iter().map(Vec::as_slice)).flat_map(places) {
        let next = numbers.len() + 1;
        numbers.entry(place).or_insert(next);
    }
    numbers
}

/// How the copies of one feature are numbered. `None`: through its grids as they are laid out now.
pub(super) struct CopyNumbers(Option<HashMap<Vec<PatternStep>, usize>>);

impl CopyNumbers {
    /// The numbers of the copies of `features` by a feature that keeps the grids `kept`.
    pub(super) fn of(
        doc: &Document,
        vals: &BTreeMap<String, Value>,
        kept: &[Vec<CopyLevel>],
        features: &[FeatureId],
        pattern: Option<&PatternKind>,
    ) -> Result<Self> {
        if kept.is_empty() {
            return Ok(Self(None));
        }
        let now = grids(doc, vals, features, pattern)?;
        if now == kept {
            return Ok(Self(None));
        }
        let history = keeping(kept, &now)?;
        Ok(Self(Some(numbers(&history, &[]))))
    }

    pub(super) fn are_through_the_grids(&self) -> bool {
        self.0.is_none()
    }

    /// The number of the copy at `place`, the `through`-th one through the grids as they are now.
    pub(super) fn number(&self, place: &[PatternStep], through: usize) -> usize {
        match &self.0 {
            None => through,
            Some(numbers) => numbers.get(place).copied().unwrap_or(numbers.len().saturating_add(through)),
        }
    }

    /// Give the copies of `plan` their numbers, and the copies they are made within the same ones: a
    /// nested cut finds the copy of the body it belongs to by them.
    pub(super) fn renumber(&self, plan: &mut [FeatureCopies<'_>]) {
        if self.0.is_some() {
            for copy in plan.iter_mut().flat_map(|(_, copies, _)| copies) {
                copy.instance = self.number(&copy.slot.place, copy.instance);
                for (outer, place) in copy.outer.iter_mut().zip(enclosing(&copy.slot.place)) {
                    *outer = self.number(place, *outer);
                }
            }
        }
    }
}

/// In tests: [`grids`] gives every copy of a plan the number [`super::copy_plan`]'s walk counted, on
/// which storing the grids without changing a name rests.
#[cfg(test)]
pub(super) fn assert_counted_alike(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    features: &[FeatureId],
    pattern: Option<&PatternKind>,
    plan: &[FeatureCopies<'_>],
) {
    let found = grids(doc, vals, features, pattern).map(|now| numbers(&[], &now)).unwrap_or_default();
    for copy in plan.iter().flat_map(|(_, copies, _)| copies) {
        assert_eq!(found.get(&copy.slot.place), Some(&copy.instance), "the copy at {:?}", copy.slot.place);
        let around: Vec<_> = enclosing(&copy.slot.place).filter_map(|place| found.get(place).copied()).collect();
        assert_eq!(around, copy.outer, "around the copy at {:?}", copy.slot.place);
    }
}

/// The sources and the layout of a pattern or mirror whose copies are numbered here.
fn numbered<'a>(doc: &Document, f: &'a Feature) -> Option<(&'a [FeatureId], Option<&'a PatternKind>)> {
    copied_sources(doc, f).filter(|(features, _)| !features.is_empty())
}

/// What the numbers of the copies of `f` depend on besides its definition: the grids it keeps, with
/// the present ones, unless it is numbered through those alone. The same before and after
/// [`copy_places_to_keep`], which changes no number.
pub(super) fn kept_apart(doc: &Document, vals: &BTreeMap<String, Value>, f: &Feature) -> Option<Vec<Vec<CopyLevel>>> {
    if f.copy_places.is_empty() {
        return None;
    }
    let (features, pattern) = numbered(doc, f)?;
    let now = grids(doc, vals, features, pattern).unwrap_or_default();
    Some(keeping(&f.copy_places, &now).unwrap_or_else(|_| f.copy_places.clone())).filter(|kept| *kept != now)
}

/// The patterns and mirrors of `doc` that lay out copies in places they do not keep yet, by id,
/// each with the grids to keep from now on ([`Feature::copy_places`]). Their copies are numbered so
/// already, so storing them changes no name. A row without a second direction, a circle, a path or a
/// mirror always has the same places in the same order, and keeps none until it copies the copies of
/// another pattern; a Rectangular Pattern can be given a second direction, and keeps its row.
pub fn copy_places_to_keep(doc: &Document, model: &Model) -> Vec<(u64, Vec<Vec<CopyLevel>>)> {
    let copiers: Vec<_> = doc.features.iter().enumerate().filter_map(|(i, f)| Some((i, f, numbered(doc, f)?))).collect();
    if copiers.is_empty() {
        return Vec::new();
    }
    let driven = doc.driven_params();
    let defs = if driven.is_empty() { Vec::new() } else { doc.param_defs() };
    // The values the features read, with the measured sketch dimensions they were worked out from.
    let mut read = None;
    let mut found = Vec::new();
    for (i, f, (features, pattern)) in copiers {
        // A count can follow a measured sketch dimension, which only the evaluated model has.
        let tables = if driven.is_empty() { Default::default() } else { driven_tables(doc, i, &model.state_before(f.id), &driven) };
        let (_, vals) = match read.take().filter(|(of, _)| *of == tables) {
            Some(same) => read.insert(same),
            None if driven.is_empty() => read.insert((tables, model.evaluated_values.clone().unwrap_or_else(|| Arc::new(evaluation_values(doc).0)))),
            None => {
                let vals = Arc::new(values_with_driven(doc, &defs, &tables).0);
                read.insert((tables, vals))
            }
        };
        let Ok(now) = grids(doc, vals, features, pattern) else { continue };
        if f.copy_places.is_empty() && now.len() < 2 && !matches!(pattern, Some(PatternKind::Rectangular { .. })) {
            continue;
        }
        let Ok(kept) = keeping(&f.copy_places, &now) else { continue };
        if kept != f.copy_places {
            found.push((f.id, kept));
        }
    }
    found
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const OWN: FeatureId = FeatureId::DANGLING;

    fn grid(rows: usize, columns: usize) -> Vec<CopyLevel> {
        vec![CopyLevel(OWN, rows * columns - 1, columns)]
    }

    /// A grid whose every copy, and the original, holds the copies of a row of `row` made by feature 7.
    fn with_row(own: &[CopyLevel], row: usize) -> Vec<Vec<CopyLevel>> {
        vec![own.to_vec(), [own, &[CopyLevel(FeatureId(7), row - 1, 1)]].concat()]
    }

    /// Whatever the counts do one after another, a place keeps the number it got first, no two
    /// places share one, and storing the grids changes none.
    #[test]
    fn every_place_keeps_its_first_number_through_any_counts() {
        let mut counts = Vec::new();
        for (rows, columns, row) in [(2, 2, 2), (2, 3, 2), (4, 1, 3), (3, 3, 3), (2, 2, 5), (5, 2, 1), (1, 6, 2), (6, 6, 5), (2, 2, 2)] {
            counts.push(vec![grid(rows, columns)]);
            counts.push(with_row(&grid(rows, columns), row).into_iter().filter(|g| size(g) > 0).collect());
        }
        let (mut kept, mut first) = (Vec::new(), HashMap::new());
        for now in &counts {
            let found = numbers(&kept, now);
            let grown = keeping(&kept, now).unwrap();
            assert_eq!(found, numbers(&grown, now), "storing {now:?} after {kept:?}");
            assert_eq!(keeping(&grown, now).unwrap(), grown);
            for place in now.iter().flat_map(|g| places(g)) {
                let number = found[&place];
                assert_eq!(*first.entry(place.clone()).or_insert(number), number, "{place:?} in {now:?} after {kept:?}");
            }
            let mut all: Vec<usize> = found.into_values().collect();
            all.sort_unstable();
            assert!(all.iter().copied().eq(1..=all.len()), "{all:?}");
            kept = grown;
        }
    }

    /// A grid on its own is numbered row by row, and a longer row, or more rows of the same
    /// width, only add numbers: one grid says it.
    #[test]
    fn more_rows_replace_the_grid_they_continue() {
        let steps = |i, j| vec![PatternStep(OWN, i, j)];
        let found = numbers(&[], &[grid(2, 3)]);
        assert_eq!([steps(0, 1), steps(0, 2), steps(1, 0), steps(1, 2)].map(|place| found[&place]), [1, 2, 3, 5]);
        let mut kept = keeping(&[], &[grid(2, 3)]).unwrap();
        for rows in 3..50 {
            kept = keeping(&kept, &[grid(rows, 3)]).unwrap();
        }
        assert_eq!(kept, [grid(49, 3)]);
        assert_eq!(keeping(&kept, &[grid(7, 2)]).unwrap(), kept, "its places are all kept");
        assert_eq!(keeping(&kept, &[grid(2, 4)]).unwrap(), [grid(49, 3), grid(2, 4)]);
    }

    #[test]
    fn refuses_unrecordable_names_and_deep_saved_paths() {
        let mut kept = Vec::new();
        for columns in 1..=32 {
            kept = keeping(&kept, &[grid(MAX_INSTANCES / columns, columns)]).unwrap();
        }
        let refused = keeping(&kept, &[grid(MAX_INSTANCES / 33, 33)]).unwrap_err().to_string();
        assert!(refused.contains("Go back to counts it had before"), "{refused}");
        assert_eq!(keeping(&kept, &[grid(2, 2)]).unwrap(), kept);

        let mut deep = vec![CopyLevel(FeatureId(7), 1, 1); 10_001];
        deep[0] = CopyLevel(OWN, 100_000, 1);
        assert!(keeping(&[deep], &[grid(2, 2)]).is_err());
    }

    /// Grids from a damaged file: no levels, no columns, counts past every limit, and more grids
    /// than are counted. The present places still get one number each.
    #[test]
    fn damaged_kept_grids_are_counted_up_to_a_limit() {
        let huge = CopyLevel(OWN, usize::MAX, usize::MAX);
        let nested = vec![CopyLevel(FeatureId(9), 2, 1); MAX_NESTING + 1];
        let kept = [vec![], vec![CopyLevel(OWN, 3, 0)], vec![CopyLevel(OWN, 0, 5)], nested, vec![huge, huge], grid(9, 9)];
        let now = [grid(3, 3)];
        let found = numbers(&kept, &now);
        // The first grid with places is a column of 3, two of them in the present grid. The huge one
        // and what follows it do not count.
        assert_eq!(found.len(), 3 + (1 << (MAX_NESTING + 1)) + (8 - 2));
        assert!(places(&now[0]).all(|place| found.contains_key(&place)));
        assert!(keeping(&kept, &now).is_err());
        let many = vec![grid(100, 100); 40];
        assert!(counted(&many).count() < many.len());
        assert_eq!(numbers(&many, &now).len(), 9999);
    }
}
