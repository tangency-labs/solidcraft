//! The numbers of a pattern's or mirror's copies, which name their faces and edges
//! (`F2:side@F4.3`): each place of a copy keeps the number it got first (#39109).
//!
//! A place is a position in the feature's own grid, followed by one in the grid of each pattern or
//! mirror among its sources that the copy came through. Counted through the grid as it is laid out
//! now, a higher second count would give the numbers of the later rows to other places, and a pick
//! saved on a copy would move with its number. So the feature keeps the grids it had
//! ([`Feature::copy_places`]): the places of the first are numbered through it, then those each later
//! grid added. The places of a grid that shrank keep their numbers, unused until they come back. A
//! feature that keeps no grid is numbered through the present one. Once the kept grids are full, the
//! places of a grid that no longer fits are numbered after theirs without being kept: a feature that
//! can't keep the names of its new copies still makes them, and says so.

use std::collections::{BTreeMap, HashMap, hash_map::Entry};
use std::sync::Arc;

use super::{
    Document, Feature, FeatureCopies, MAX_INSTANCES, MAX_NESTING, Model, PatternKind, PatternRowValues, PatternStep, Result, append_warning,
    copied_sources, copy_order, driven_tables, evaluation_values, pattern_count, pattern_row, pattern_step, source_feature, values_with_driven,
};
use crate::expr::Value;
use crate::{CopyLevel, DocError, FeatureId, PatternDistance};

/// The most places a feature keeps, over all its grids. The first ones it is laid out in always fit:
/// [`grids`] has fewer places.
const MAX_KEPT_PLACES: usize = 4 * MAX_INSTANCES * MAX_NESTING;

#[cfg(test)]
thread_local! {
    /// [`MAX_KEPT_PLACES`] for this thread's tests: a few small grids fill it.
    static KEPT_PLACES_LIMIT: std::cell::Cell<usize> = const { std::cell::Cell::new(MAX_KEPT_PLACES) };
}

#[cfg(test)]
fn kept_places_limit() -> usize {
    KEPT_PLACES_LIMIT.with(std::cell::Cell::get)
}

#[cfg(not(test))]
fn kept_places_limit() -> usize {
    MAX_KEPT_PLACES
}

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
    let mut left = kept_places_limit();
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

/// `kept` with the grids `now` that have places none of them has, as far as they fit, and whether all
/// of them do. None of `kept` makes room for another: every later number is counted from its places.
fn keeping(kept: &[Vec<CopyLevel>], now: &[Vec<CopyLevel>]) -> Result<(Vec<Vec<CopyLevel>>, bool)> {
    let fit = |grids: &[Vec<CopyLevel>]| counted(grids).count() == grids.len();
    // Only a damaged file has more: which copies its picks are on can't be told.
    if !fit(kept) {
        return Err(DocError::Invalid(format!(
            "the saved layouts of this pattern or mirror are damaged: they may have {} places in total and nest {} deep. Delete it and make it again",
            kept_places_limit(),
            MAX_NESTING + 1
        )));
    }
    let mut grids = kept.to_vec();
    let mut all = true;
    for grid in now {
        if grids.iter().any(|kept| covers(kept, grid)) {
            continue;
        }
        let continued = grids.pop_if(|last| continues(last, grid));
        grids.push(grid.clone());
        if !fit(&grids) {
            grids.pop();
            grids.extend(continued);
            all = false;
        }
    }
    Ok((grids, all))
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
        // It copies components, whose placements are not numbered.
        PatternKind::Follow { .. } => 1,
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
        let (history, all) = keeping(kept, &now)?;
        let left_out = if all { &[][..] } else { now.as_slice() };
        Ok(Self(Some(numbers(&history, left_out))))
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

/// Give the copies of `plan` that repeat one of another pattern or mirror
/// ([`super::PatternPlacement::repeats`]) the number that one gives it, by the grids it keeps itself.
pub(super) fn renumber_repeated(doc: &Document, vals: &BTreeMap<String, Value>, plan: &mut [FeatureCopies<'_>]) -> Result<()> {
    let mut found: HashMap<u64, CopyNumbers> = HashMap::new();
    for copy in plan.iter_mut().flat_map(|(_, copies, _)| copies) {
        let Some((copier, number)) = &mut copy.repeats else { continue };
        let numbers = match found.entry(*copier) {
            Entry::Occupied(numbers) => numbers.into_mut(),
            Entry::Vacant(new) => {
                let Some(f) = doc.feature(*copier).filter(|f| !f.copy_places.is_empty()) else { continue };
                let Some((features, pattern)) = numbered(doc, f) else { continue };
                new.insert(CopyNumbers::of(doc, vals, &f.copy_places, features, pattern)?)
            }
        };
        if numbers.are_through_the_grids() {
            continue;
        }
        // Its place in the other's grids, whose own comes first there.
        let mut place = copy.slot.place.get(1..).unwrap_or_default().to_vec();
        if let Some(first) = place.first_mut() {
            first.0 = FeatureId::DANGLING;
        }
        *number = numbers.number(&place, *number);
    }
    Ok(())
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

/// The note on pattern or mirror `f` whose kept grids have no room for the present ones: its new
/// copies are numbered after those, and otherwise once a count changes again.
pub(super) fn warn_names_not_kept(doc: &Document, vals: &BTreeMap<String, Value>, f: &Feature, warning: &mut Option<String>) {
    let Some((features, pattern)) = numbered(doc, f) else { return };
    if let Ok((_, false)) = grids(doc, vals, features, pattern).and_then(|now| keeping(&f.copy_places, &now)) {
        append_warning(
            warning,
            format!(
                "can't save the names of its new copies, as its layouts so far fill the {} places a pattern or mirror can save: a pick on a new copy may move to another one when a count changes again. Copies from its saved layouts keep their names",
                kept_places_limit()
            ),
        );
    }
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
    Some(keeping(&f.copy_places, &now).map_or_else(|_| f.copy_places.clone(), |(kept, _)| kept)).filter(|kept| *kept != now)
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
        let Ok((kept, _)) = keeping(&f.copy_places, &now) else { continue };
        if kept != f.copy_places {
            found.push((f.id, kept));
        }
    }
    found
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use cad_values::Vec3;
    use serde_json::json;
    use solidcraft_geom::prelude::*;
    use solidcraft_kernel as kernel;

    use super::*;
    use crate::naming;

    const OWN: FeatureId = FeatureId::DANGLING;

    fn grid(rows: usize, columns: usize) -> Vec<CopyLevel> {
        vec![CopyLevel(OWN, rows * columns - 1, columns)]
    }

    /// A grid whose every copy, and the original, holds the copies of a row of `row` made by feature 7.
    fn with_row(own: &[CopyLevel], row: usize) -> Vec<Vec<CopyLevel>> {
        vec![own.to_vec(), [own, &[CopyLevel(FeatureId(7), row - 1, 1)]].concat()]
    }

    /// Lets a feature keep this many places until it is dropped, also by a panic.
    struct KeptPlacesLimit;

    impl KeptPlacesLimit {
        fn set(limit: usize) -> Self {
            KEPT_PLACES_LIMIT.with(|l| l.set(limit));
            Self
        }
    }

    impl Drop for KeptPlacesLimit {
        fn drop(&mut self) {
            KEPT_PLACES_LIMIT.with(|l| l.set(MAX_KEPT_PLACES));
        }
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
            let (grown, all) = keeping(&kept, now).unwrap();
            assert!(all);
            assert_eq!(found, numbers(&grown, now), "storing {now:?} after {kept:?}");
            assert_eq!(keeping(&grown, now).unwrap(), (grown.clone(), true));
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
        let mut kept = keeping(&[], &[grid(2, 3)]).unwrap().0;
        for rows in 3..50 {
            kept = keeping(&kept, &[grid(rows, 3)]).unwrap().0;
        }
        assert_eq!(kept, [grid(49, 3)]);
        assert_eq!(keeping(&kept, &[grid(7, 2)]).unwrap().0, kept, "its places are all kept");
        assert_eq!(keeping(&kept, &[grid(2, 4)]).unwrap().0, [grid(49, 3), grid(2, 4)]);
    }

    /// Past the limit, a grid that doesn't fit is left out: its new places come after the kept ones,
    /// which keep their numbers and are all still there. One that fits is kept.
    #[test]
    fn grids_past_the_limit_are_left_out_and_numbered_after_the_kept_ones() {
        let mut kept = Vec::new();
        for columns in 1..=32 {
            kept = keeping(&kept, &[grid(MAX_INSTANCES / columns, columns)]).unwrap().0;
        }
        assert_eq!(keeping(&kept, &[grid(MAX_INSTANCES / 33, 33)]).unwrap(), (kept.clone(), false));
        assert_eq!(keeping(&kept, &[grid(2, 2)]).unwrap(), (kept, true));

        let _limit = KeptPlacesLimit::set(12);
        // 3 places, then 5: 4 are left. Neither more rows nor another width of 11 places fits.
        let kept = [grid(2, 2), grid(2, 3)];
        for now in [grid(4, 3), grid(3, 4)] {
            assert_eq!(keeping(&kept, std::slice::from_ref(&now)).unwrap(), (kept.to_vec(), false));
            let (had, found) = (numbers(&kept, &[]), numbers(&kept, std::slice::from_ref(&now)));
            assert!(had.iter().all(|(place, number)| found[place] == *number), "{found:?}");
            let mut all: Vec<usize> = found.into_values().collect();
            all.sort_unstable();
            assert!(all.iter().copied().eq(1..=11), "{all:?}");
        }
        // Of two rows copied by a 2 by 2 grid, 12 places don't fit beside its 3, and 6 do.
        let own = grid(2, 2);
        let copied = |feature, copies| [own.as_slice(), &[CopyLevel(FeatureId(feature), copies, 1)]].concat();
        let now = [own.clone(), copied(7, 4), copied(8, 2)];
        let grown = vec![own.clone(), copied(8, 2)];
        assert_eq!(keeping(std::slice::from_ref(&own), &now).unwrap(), (grown.clone(), false));
        assert_eq!(keeping(&grown, &now).unwrap(), (grown.clone(), false), "storing them changes no number");
    }

    /// A pattern whose layouts no longer fit still makes every copy, and so does a mirror of it, with
    /// a note. A pick on a copy from a kept layout finds it, also once the design is saved, opened and
    /// changed again.
    #[test]
    fn a_pattern_and_its_mirror_past_the_limit_build_and_keep_the_names_they_had() {
        let _limit = KeptPlacesLimit::set(12);
        let mut doc = Document::new("pockets");
        for name in ["rows", "columns"] {
            doc.set_param(name, "2", Some(""), None).unwrap();
        }
        let mut add = |kind| doc.add_feature(serde_json::from_value(kind).unwrap(), None).unwrap();
        add(json!({"type": "box", "corner": ["-100", "0", "0"], "length": "200", "width": "100", "height": "10"}));
        let pocket = add(json!({"type": "box", "corner": ["4", "4", "6"], "length": "4", "width": "4", "height": "4", "operation": "cut"}));
        let layout = json!({"type": "rectangular", "dir1": [1, 0, 0], "count1": "rows", "spacing1": "10",
            "dir2": [0, 1, 0], "count2": "columns", "spacing2": "10"});
        let pattern = add(json!({"type": "pattern", "features": [pocket], "pattern": layout}));
        let mirror = add(json!({"type": "mirror", "features": [pocket, pattern], "plane": {"type": "origin", "name": "YZ"}}));

        // Evaluate `rows` by `columns` pockets and keep their places, as the session does. Each floor in
        // `picked` is found by its name. Returns the name of every floor, and where it is.
        let lay_out = |doc: &mut Document, rows: u32, columns: u32, picked: &HashMap<String, Vec3>, fits: bool| {
            for (name, count) in [("rows", rows), ("columns", columns)] {
                doc.set_param(name, &count.to_string(), Some(""), None).unwrap();
            }
            let mut model = Model::new();
            model.evaluate(doc);
            for id in [pattern, mirror] {
                let result = model.result(id).unwrap();
                assert_eq!(result.error, None, "{rows} by {columns}");
                let note = result.warning.as_deref().unwrap_or_default();
                assert_eq!(note.contains("can't save the names of its new copies"), !fits, "{rows} by {columns}: {note}");
            }
            for (id, places) in copy_places_to_keep(doc, &model) {
                doc.feature_mut(id).unwrap().copy_places = places;
            }
            let state = model.state();
            // Each pocket takes 4 x 4 x 4 mm out of the 200 x 100 x 10 mm plate.
            let volume = kernel::measure(&state.bodies[0].body).unwrap().volume;
            assert!((volume - (200_000.0 - 64.0 * f64::from(2 * rows * columns))).abs() < 1e-6, "{rows} by {columns}: {volume}");
            for (name, floor) in picked {
                let found = naming::named_face_point(&state, None, name).unwrap();
                assert!(found.dist(*floor) < 3.0, "{rows} by {columns}: `{name}` is at {found:?}, not at {floor:?}");
            }
            let spots = (0..rows).flat_map(|row| (0..columns).map(move |column| (6.0 + 10.0 * f64::from(row), 6.0 + 10.0 * f64::from(column))));
            let floors: Vec<Vec3> = spots.flat_map(|(x, y)| [Vec3::new(x, y, 6.0), Vec3::new(-x, y, 6.0)]).collect();
            let named: HashMap<String, Vec3> = naming::face_names_at(&state, &floors).into_iter().zip(floors).collect();
            assert_eq!(named.len(), 2 * (rows * columns) as usize, "a name for each floor: {named:?}");
            named
        };

        let picked = lay_out(&mut doc, 2, 2, &HashMap::new(), true);
        let picked = lay_out(&mut doc, 2, 3, &picked, true);
        let kept = |doc: &Document| [pattern, mirror].map(|id| doc.feature(id).unwrap().copy_places.clone());
        let full = kept(&doc);
        assert_eq!(full[0], [grid(2, 2), grid(2, 3)]);

        // 11 places more, after the pattern's 8 and the mirror's 9.
        let past = lay_out(&mut doc, 3, 4, &picked, false);
        assert_eq!(kept(&doc), full);
        let mut opened = Document::from_json(&doc.to_json()).unwrap();
        assert_eq!(kept(&opened), full);
        assert_eq!(lay_out(&mut opened, 3, 4, &picked, false), past, "the same names once opened");
        lay_out(&mut opened, 4, 5, &picked, false);
        assert_eq!(kept(&opened), full);
        assert_eq!(lay_out(&mut opened, 2, 3, &picked, true), picked, "a kept layout fits again");
    }

    /// A saved path deeper than any pattern nests is refused, not walked.
    #[test]
    fn deep_saved_paths_are_refused() {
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
