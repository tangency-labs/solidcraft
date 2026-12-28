//! Search one polynomial spline interval during a viewport drag.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::Duration;

use cad_geom::det::DetMath;
use egui::Pos2;
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::sketch::{FitSplineCursorHit, FitSplineIntervalPreview};
use solidcraft_kernel::api::{Plane, Seg2, Vec2};
use solidcraft_kernel::curves::{FitSplineSpanHits, FitSplineSpanProgress};
use web_time::Instant;

use super::{Proj, span_control_points_within_drag_bounds};

const CURSOR_TOLERANCE: f64 = 0.25;
pub(super) const FRAME_BUDGET: Duration = Duration::from_millis(4);
const POINTER_SETTLE: Duration = Duration::from_millis(75);
const LIVE_REFINEMENTS: usize = 5;
const FINAL_REFINEMENTS: usize = 26;
const MAX_MINIMA: usize = 8;

pub(super) struct IntervalSearch {
    geometry: FitSplineIntervalPreview,
    original: Vec<Seg2>,
    projection: Proj,
    plane: Plane,
    span: usize,
    start: f64,
    min: f64,
    max: f64,
    collinear: bool,
    coarse: Vec<f64>,
    original_lengths: Vec<Option<f64>>,
    // The same interval may be close to many cursor positions. Keep its geometry and arc length.
    trials: BTreeMap<u64, Option<Trial>>,
    cursor: Option<CursorSearch>,
}

struct Trial {
    segments: Vec<Seg2>,
    straight: bool,
    length_delta: f64,
    spans_measured: usize,
}

struct CursorSearch {
    pointer: Pos2,
    since: Instant,
    reference: f64,
    queue: VecDeque<f64>,
    samples: BTreeMap<u64, f64>,
    refinements: usize,
    finishing: bool,
    isolation: Option<Box<dyn FitSplineSpanHits>>,
    probes: VecDeque<f64>,
    hits: BTreeSet<u64>,
    near_hits: BTreeSet<u64>,
    isolated: bool,
    solve_started: bool,
    solves: VecDeque<CursorHitSolve>,
}

struct CursorHitSolve {
    interval: f64,
    parameter: f64,
    remaining: u8,
}

pub(super) struct SearchUpdate {
    pub interval: Option<f64>,
    pub more: bool,
}

impl IntervalSearch {
    pub fn new(geometry: FitSplineIntervalPreview, projection: Proj, plane: Plane, span: usize, start: f64, min: f64, max: f64) -> Option<Self> {
        if !start.is_finite() || start <= 0.0 || !min.is_finite() || min <= 0.0 || !max.is_finite() || max <= min {
            return None;
        }
        let original = geometry.segments(None)?;
        let collinear = geometry.stays_on_chord_line();
        let straight = collinear && original.iter().copied().all(FitSplineIntervalPreview::segment_is_forward_on_chord);
        let mut coarse = vec![min, max];
        // Explore both scales. A log grid reaches tiny intervals, while a linear grid gives
        // comparable coverage to the ordinary intervals when the bounds span many decades.
        for level in [2, 4, 8, 16] {
            for i in (1..level).step_by(2) {
                let f = f64::from(i) / f64::from(level);
                coarse.push((min.det_ln() + (max.det_ln() - min.det_ln()) * f).det_exp());
                coarse.push(min + (max - min) * f);
            }
        }
        let trials = BTreeMap::from([(
            start.to_bits(),
            Some(Trial { segments: original.clone(), straight, length_delta: 0.0, spans_measured: original.len() }),
        )]);
        let original_lengths = vec![None; original.len()];
        Some(Self { geometry, original, projection, plane, span, start, min, max, collinear, coarse, original_lengths, trials, cursor: None })
    }

    pub(super) fn advance(&mut self, pointer: Pos2, local: Vec2, current: f64, finishing: bool, budget: Duration) -> SearchUpdate {
        let mut cursor = match self.cursor.take() {
            Some(cursor) if cursor.pointer == pointer => cursor,
            _ => {
                self.trials
                    .retain(|key, _| *key == self.start.to_bits() || *key == current.to_bits() || self.coarse.iter().any(|h| h.to_bits() == *key));
                let mut queue = VecDeque::from([current, self.start]);
                if !self.collinear {
                    for factor in [0.8, 1.25, 0.5, 2.0] {
                        queue.push_back((current * factor).clamp(self.min, self.max));
                    }
                }
                queue.extend(self.coarse.iter().copied());
                CursorSearch {
                    pointer,
                    since: Instant::now(),
                    reference: current,
                    queue,
                    samples: BTreeMap::new(),
                    refinements: 0,
                    finishing: false,
                    isolation: None,
                    probes: VecDeque::new(),
                    hits: BTreeSet::new(),
                    near_hits: BTreeSet::new(),
                    isolated: false,
                    solve_started: false,
                    solves: VecDeque::new(),
                }
            }
        };
        if !cursor.finishing && (finishing || cursor.since.elapsed() >= POINTER_SETTLE) {
            cursor.finishing = true;
            if !self.collinear {
                cursor.isolation = self.geometry.span_hits([self.min, self.max], local);
            }
            // Fill the gaps in the broad search before refining the final pointer position.
            for i in (1..32).step_by(2) {
                let f = f64::from(i) / 32.0;
                cursor.queue.push_back((self.min.det_ln() + (self.max.det_ln() - self.min.det_ln()) * f).det_exp());
                cursor.queue.push_back(self.min + (self.max - self.min) * f);
            }
        }

        // The release pointer can arrive after a live move already used this frame's budget.
        // Seed its cursor from cached valid intervals before bounded refinement, so a later input
        // can discard only optional refinement, never the first result for the released position.
        if finishing && cursor.samples.is_empty() {
            for interval in [current, self.start] {
                let key = interval.to_bits();
                let Some((point, scale)) = self.closest_on_trial(key, local) else { continue };
                let Some(distance) = self.cursor_distance(point, local).filter(|distance| distance.is_finite()) else { continue };
                cursor.samples.insert(key, distance);
                if !self.collinear && point.dist(local) <= 1e-8 * (1.0 + scale) {
                    cursor.near_hits.insert(key);
                }
            }
        }

        let deadline = Instant::now() + budget;
        let mut more = true;
        while Instant::now() < deadline {
            if self.straight_trial(&cursor) == Some(self.min.to_bits()) {
                more = false;
                break;
            }
            if let Some(search) = &mut cursor.isolation {
                let brackets = match search.advance() {
                    FitSplineSpanProgress::Pending => continue,
                    FitSplineSpanProgress::Complete(brackets) => {
                        cursor.isolated = true;
                        brackets
                    }
                    FitSplineSpanProgress::Unresolved(brackets) => brackets,
                };
                for [lo, hi] in brackets {
                    cursor.probes.extend([lo.midpoint(hi), lo, hi]);
                }
                cursor.isolation = None;
                continue;
            }
            if let Some(interval) = cursor.probes.pop_front() {
                let key = interval.to_bits();
                self.sample(interval);
                if let Some((point, scale)) = self.closest_on_trial(key, local)
                    && point.dist(local) <= 1e-8 * (1.0 + scale)
                    && let Some(distance) = self.cursor_distance(point, local)
                {
                    cursor.hits.insert(key);
                    cursor.samples.insert(key, distance);
                }
                continue;
            }
            if cursor.isolated && !cursor.hits.is_empty() {
                // Only compare the isolated hits if any survived the validity and size guards.
                // Cursor distance is the fallback objective when there is no admissible hit.
                if !self.measure_length(&cursor) {
                    more = false;
                    break;
                }
                continue;
            }
            if let Some(interval) = cursor.queue.pop_front() {
                let key = interval.to_bits();
                if let std::collections::btree_map::Entry::Vacant(entry) = cursor.samples.entry(key) {
                    self.sample(interval);
                    let distance = self
                        .closest_on_trial(key, local)
                        .and_then(|(point, scale)| {
                            if !self.collinear && point.dist(local) <= 1e-8 * (1.0 + scale) {
                                cursor.near_hits.insert(key);
                            }
                            self.cursor_distance(point, local)
                        })
                        .filter(|distance| distance.is_finite())
                        .unwrap_or(f64::INFINITY);
                    entry.insert(distance);
                }
                if !self.collinear && cursor.samples.len().is_multiple_of(4) && Instant::now() < deadline {
                    self.measure_length(&cursor);
                }
                continue;
            }
            let limit = if cursor.finishing { FINAL_REFINEMENTS } else { LIVE_REFINEMENTS };
            if cursor.refinements < limit && self.refine(&mut cursor) {
                cursor.refinements += 1;
                continue;
            }
            if cursor.finishing && !cursor.isolated {
                if !cursor.solve_started {
                    cursor.solve_started = true;
                    cursor.solves = cursor
                        .local_minima()
                        .into_iter()
                        .take(MAX_MINIMA)
                        .filter_map(|(_, key, _, _)| {
                            let interval = f64::from_bits(key);
                            let segment = self.trials.get(&key)?.as_ref()?.segments.get(self.span)?;
                            Some(CursorHitSolve { interval, parameter: segment.closest_param(local), remaining: 12 })
                        })
                        .collect();
                }
                if let Some(mut solve) = cursor.solves.pop_front() {
                    if self.solve_cursor_hit(local, &mut solve, &mut cursor) {
                        cursor.solves.push_back(solve);
                    }
                    continue;
                }
                cursor.hits.append(&mut cursor.near_hits);
            }
            if self.straight_trial(&cursor).is_some() || !self.measure_length(&cursor) {
                more = false;
                break;
            }
        }
        let interval =
            self.straight_trial(&cursor).or_else(|| self.best_trial(&cursor)).or_else(|| finishing.then_some(current.to_bits())).map(f64::from_bits);
        more |= !cursor.finishing && !self.collinear;
        self.cursor = Some(cursor);
        SearchUpdate { interval, more }
    }

    pub fn reject(&mut self, interval: f64) {
        let key = interval.to_bits();
        self.trials.insert(key, None);
        if let Some(cursor) = &mut self.cursor {
            cursor.samples.insert(key, f64::INFINITY);
            cursor.hits.remove(&key);
            cursor.near_hits.remove(&key);
        }
    }

    #[cfg(test)]
    pub(super) fn cursor_state(&self) -> Option<(Pos2, bool)> {
        self.cursor.as_ref().map(|cursor| (cursor.pointer, cursor.finishing))
    }

    fn sample(&mut self, interval: f64) {
        self.trials.entry(interval.to_bits()).or_insert_with(|| {
            let segments = self.geometry.segments(Some(interval))?;
            if segments.len() != self.original.len()
                || segments
                    .iter()
                    .zip(&self.original)
                    .any(|(&seg, &old)| !span_control_points_within_drag_bounds(seg, old, &self.projection, &self.plane))
            {
                return None;
            }
            // When continuity changes other spans, the straight shortcut must preserve their
            // shortest (chord-length) traversal as well.
            let straight = self.collinear && segments.iter().copied().all(FitSplineIntervalPreview::segment_is_forward_on_chord);
            Some(Trial { segments, straight, length_delta: 0.0, spans_measured: 0 })
        });
    }

    fn closest_on_trial(&self, key: u64, local: Vec2) -> Option<(Vec2, f64)> {
        let trial = self.trials.get(&key)?.as_ref()?;
        let segment = *trial.segments.get(self.span)?;
        let segment = if trial.straight { Seg2::Line { a: segment.start(), b: segment.end() } } else { segment };
        Some((segment.point_at(segment.closest_param(local)), segment.start().dist(segment.end())))
    }

    fn cursor_distance(&self, point: Vec2, local: Vec2) -> Option<f64> {
        // Preserve the precision of the projection while refining a cursor hit. Converting each
        // projected point to an egui Pos2 first can round several different intervals to a tie.
        let a = self.projection.vp.apply(self.plane.to_world(point));
        let b = self.projection.vp.apply(self.plane.to_world(local));
        if a[3] <= 1e-9 || b[3] <= 1e-9 {
            return None;
        }
        let dx = (a[0] / a[3] - b[0] / b[3]) * f64::from(self.projection.rect.width()) * 0.5;
        let dy = (a[1] / a[3] - b[1] / b[3]) * f64::from(self.projection.rect.height()) * 0.5;
        let distance = solidcraft_kernel::curves::point_distance(Vec2::new(dx, dy), Vec2::ZERO)?;
        distance.is_finite().then_some(distance)
    }

    /// Polish an isolated guess by solving x(h, t) = mouse.x and y(h, t) = mouse.y together.
    /// The small step limit lets a press, a move or the next frame interrupt the work.
    fn solve_cursor_hit(&mut self, local: Vec2, solve: &mut CursorHitSolve, cursor: &mut CursorSearch) -> bool {
        let (h, t) = (solve.interval, solve.parameter);
        self.sample(h);
        let key = h.to_bits();
        if self.trials.get(&key).and_then(Option::as_ref).is_none() {
            return false;
        }
        match self.geometry.refine_cursor_hit(h, t, local, [self.min, self.max]) {
            FitSplineCursorHit::Reached(point) => {
                if let Some(distance) = self.cursor_distance(point, local) {
                    cursor.samples.insert(key, distance);
                    cursor.near_hits.insert(key);
                }
                false
            }
            FitSplineCursorHit::Stop => false,
            FitSplineCursorHit::Step { interval, parameter } if solve.remaining > 0 => {
                solve.interval = interval;
                solve.parameter = parameter;
                solve.remaining -= 1;
                true
            }
            FitSplineCursorHit::Step { .. } => false,
        }
    }

    fn straight_trial(&self, cursor: &CursorSearch) -> Option<u64> {
        self.collinear.then_some(())?;
        cursor
            .samples
            .range(self.min.to_bits()..)
            .find_map(|(&key, _)| self.trials.get(&key).and_then(Option::as_ref).is_some_and(|trial| trial.straight).then_some(key))
    }

    fn refine(&self, cursor: &mut CursorSearch) -> bool {
        let mut brackets = Vec::new();
        if let Some(key) = self.straight_trial(cursor) {
            if let Some((&left, _)) = cursor.samples.range(self.min.to_bits()..key).next_back() {
                brackets.push((left, key));
            }
        } else {
            for (_, key, left, right) in cursor.local_minima().into_iter().take(MAX_MINIMA) {
                brackets.extend(left.map(|h| (h, key)));
                brackets.extend(right.map(|h| (key, h)));
            }
        }
        for (left, right) in brackets {
            let a = f64::from_bits(left).max(self.min);
            let b = f64::from_bits(right);
            if b > a * (1.0 + 1e-8) {
                let center = (a.det_ln().midpoint(b.det_ln())).det_exp().clamp(self.min, self.max);
                let key = center.to_bits();
                if left < key && key < right && !cursor.samples.contains_key(&key) {
                    cursor.queue.push_back(center);
                }
            }
        }
        !cursor.queue.is_empty()
    }

    fn measure_length(&mut self, cursor: &CursorSearch) -> bool {
        let key = cursor.contenders().find_map(|(key, _)| {
            let trial = self.trials.get(key)?.as_ref()?;
            (trial.spans_measured < trial.segments.len()).then_some(key)
        });
        let Some(trial) = key.and_then(|key| self.trials.get_mut(key)).and_then(Option::as_mut) else { return false };
        // Measure only contenders within the cursor tolerance, a few spans at a time. At base
        // continuity the other spans are unchanged, so their lengths cancel out.
        for _ in 0..8 {
            let i = trial.spans_measured;
            let Some(((seg, old), old_length)) = trial.segments.get(i).zip(self.original.get(i)).zip(self.original_lengths.get_mut(i)) else { break };
            if seg != old {
                trial.length_delta += seg.length() - *old_length.get_or_insert_with(|| old.length());
            }
            trial.spans_measured += 1;
        }
        true
    }

    fn best_trial(&self, cursor: &CursorSearch) -> Option<u64> {
        let change = |h| (f64::from_bits(h) / cursor.reference).det_ln().abs();
        let ranked = cursor.contenders();
        let measured = ranked.clone().filter_map(|(&key, _)| {
            let trial = self.trials.get(&key)?.as_ref()?;
            (trial.spans_measured == self.original.len() && trial.length_delta.is_finite()).then_some((key, trial.length_delta))
        });
        let shortest = measured.clone().map(|(_, length)| length).fold(f64::INFINITY, f64::min);
        let length_limit = shortest + 1e-8 * (1.0 + shortest.abs());
        measured
            .filter(|&(_, length)| length <= length_limit)
            .min_by(|(h, _), (other, _)| change(*h).total_cmp(&change(*other)))
            .map(|(key, _)| key)
            .or_else(|| {
                ranked
                    .min_by(|&(&a, &distance), &(&b, &other)| distance.total_cmp(&other).then_with(|| change(a).total_cmp(&change(b))))
                    .map(|(&key, _)| key)
            })
    }
}

impl CursorSearch {
    fn local_minima(&self) -> Vec<(f64, u64, Option<u64>, Option<u64>)> {
        let mut minima = self
            .samples
            .iter()
            .filter_map(|(&key, &distance)| {
                if !distance.is_finite() {
                    return None;
                }
                let left = self.samples.range(..key).next_back();
                let right = self.samples.range((std::ops::Bound::Excluded(key), std::ops::Bound::Unbounded)).next();
                let left_distance = left.map_or(f64::INFINITY, |(_, &d)| d);
                let right_distance = right.map_or(f64::INFINITY, |(_, &d)| d);
                (distance <= left_distance && distance <= right_distance && (distance < left_distance || distance < right_distance)).then_some((
                    distance,
                    key,
                    left.map(|(&h, _)| h),
                    right.map(|(&h, _)| h),
                ))
            })
            .collect::<Vec<_>>();
        minima.sort_by(|a, b| a.0.total_cmp(&b.0));
        minima
    }

    fn contenders(&self) -> impl Clone + Iterator<Item = (&u64, &f64)> {
        let limit = self.samples.values().copied().fold(f64::INFINITY, f64::min) + CURSOR_TOLERANCE;
        self.samples.iter().filter(move |&(key, &d)| d.is_finite() && if self.hits.is_empty() { d <= limit } else { self.hits.contains(key) })
    }
}
