//! Where an open offset curve is cut back at its free ends when it runs nearer to its source than
//! the offset distance there (#33927). Past a fold over a bend tighter than the distance right at
//! the end of an open curve (a spline whose last control points nearly meet, say), the plain
//! offset's tail comes back over the source without crossing the rest of the offset, so no
//! self-crossing trims it: [`cut_back_free_ends`] moves each end to the last point, found by
//! bisection between samples, that is still the distance from all of the source.
//!
//! The offset is given as its parameter range `0..=span`, increasing samples on it and a
//! clearance test `nearer(u)`: whether the offset's point at `u` is nearer to the source than the
//! distance (`None` when the caller could not tell). The caller owns the curves and the test.

use crate::prelude::*;
use cad_values::Vec2;

/// Halvings [`cut_back_free_ends`] narrows each cut down by, at most.
pub const BISECTIONS: usize = 64;

/// The ends `(lo, hi)` an open offset on `0..=span` keeps, sampled at the increasing `samples`,
/// when either free end is nearer to the source than the distance (`nearer` says so at `0` or at
/// `span`): each such end is moved to the kept side of the boundary between the sample nearest
/// that end that is still kept and its neighbour toward the end, narrowed by bisection.
///
/// Every sample between the two cuts must be kept too: an offset that runs nearer to the source
/// somewhere between its ends (the source's other end coming back near its middle, say) is not
/// mended by cutting its ends, so it is not cut at all (`None`).
///
/// A sample `nearer` cannot judge counts as nearer. `None` when neither end is nearer, when
/// `nearer` cannot judge an end or a bisection point, when no sample is kept, when a sample
/// between the cuts is nearer, or when nothing would be left (`hi <= lo`).
pub fn cut_back_free_ends(
    span: f64,
    samples: &[f64],
    nearer: impl Fn(f64) -> Option<bool>,
) -> Option<(f64, f64)> {
    if samples.len() < 2 {
        return None;
    }
    // Each sample judged once: the end search and the check between the cuts both read it.
    let judged: Vec<bool> = samples
        .iter()
        .map(|u| !nearer(*u).unwrap_or(true))
        .collect();
    let kept = |k: &usize| judged.get(*k).copied().unwrap_or(false);
    // The point between a kept parameter and a nearer one where the offset stops being kept.
    let cut = |mut kept: f64, mut nearer_at: f64| -> Option<f64> {
        for _ in 0..BISECTIONS {
            let mid = (kept + nearer_at) / 2.0;
            if mid == kept || mid == nearer_at {
                break;
            }
            if nearer(mid)? {
                nearer_at = mid;
            } else {
                kept = mid;
            }
        }
        Some(kept)
    };
    let (mut lo, mut hi) = (0.0, span);
    if nearer(span)? {
        let k = (0..samples.len()).rev().find(kept)?;
        hi = cut(
            *samples.get(k)?,
            samples.get(k + 1).copied().unwrap_or(span),
        )?;
    }
    if nearer(0.0)? {
        let k = (0..samples.len()).find(kept)?;
        lo = cut(
            *samples.get(k)?,
            samples.get(k.checked_sub(1)?).copied().unwrap_or(0.0),
        )?;
    }
    if !(hi > lo && (lo > 0.0 || hi < span)) {
        return None;
    }
    // Between the cuts the offset must be the distance from all of the source at every sample.
    let between_kept = samples
        .iter()
        .zip(&judged)
        .all(|(u, kept)| !(*u > lo && *u < hi) || *kept);
    between_kept.then_some((lo, hi))
}

/// The stretches of `lo..hi` an open offset keeps where it runs nearer to its source than the
/// distance along the way, in order: each end of a stretch that is not `lo` or `hi` is on the kept
/// side of its boundary, narrowed by bisection. `samples` are increasing parameters; those within
/// `margin` of `lo` or `hi` are not judged, so an end may be a crossing, where the test is a tie.
///
/// `nearer` judges a point exactly. `deep` says whether it is nearer by more than a fit's error:
/// a run of nearer samples none of which is deep is kept (a joint of two curves that is smooth
/// but for a fraction of a degree makes one), unless it is all there is.
///
/// A sample `nearer` cannot judge counts as nearer and deep. Empty when nothing is kept.
pub fn clear_stretches(
    (lo, hi): (f64, f64),
    samples: &[f64],
    margin: f64,
    nearer: impl Fn(f64) -> Option<bool>,
    deep: impl Fn(f64) -> Option<bool>,
) -> Vec<(f64, f64)> {
    if lo.is_nan() || hi.is_nan() || hi <= lo {
        return Vec::new();
    }
    let inside = |u: &f64| *u > lo + margin && *u < hi - margin;
    let mut judged: Vec<(f64, bool)> = samples
        .iter()
        .copied()
        .filter(inside)
        .map(|u| (u, nearer(u).unwrap_or(true)))
        .collect();
    if judged.is_empty() {
        let mid = (lo + hi) / 2.0;
        judged.push((mid, nearer(mid).unwrap_or(true)));
    }
    if judged.iter().all(|(_, near)| *near) {
        return Vec::new();
    }
    // Runs of samples judged alike; a shallow nearer run joins the kept ones round it.
    let mut runs: Vec<(f64, f64, bool)> = Vec::new();
    for run in judged.chunk_by(|a, b| a.1 == b.1) {
        let (Some(first), Some(last)) = (run.first(), run.last()) else {
            continue;
        };
        let near = first.1 && run.iter().any(|(u, _)| deep(*u).unwrap_or(true));
        match runs.last_mut() {
            Some(previous) if previous.2 == near => previous.1 = last.0,
            _ => runs.push((first.0, last.0, near)),
        }
    }
    let boundary = |mut kept: f64, mut near: f64| {
        for _ in 0..BISECTIONS {
            let mid = (kept + near) / 2.0;
            if mid == kept || mid == near {
                break;
            }
            if nearer(mid).unwrap_or(true) {
                near = mid;
            } else {
                kept = mid;
            }
        }
        kept
    };
    let mut out = Vec::new();
    for (k, run) in runs.iter().enumerate().filter(|(_, run)| !run.2) {
        let before = k.checked_sub(1).and_then(|k| runs.get(k));
        let a = before.map_or(lo, |near| boundary(run.0, near.1));
        let b = runs.get(k + 1).map_or(hi, |near| boundary(run.1, near.0));
        if b > a {
            out.push((a, b));
        }
    }
    out
}

/// Parameters where an offset comes closest to a part of its source other than the point it is
/// offset from, for every such approach that ends nearer than `distance`: a stretch that is too
/// close but lies between two samples has its deepest point here.
///
/// `samples` are increasing parameters, `offset` and `source` the points of both curves at them,
/// and `at` gives both at any parameter. The source within half a turn of a circle of radius
/// `distance` from the offset's own foot is left out: a curve that nowhere bends tighter than that
/// circle stays outside it for that long, and where it does bend tighter the offset folds, which
/// the samples of a fold show.
pub fn close_approaches(
    distance: f64,
    samples: &[f64],
    offset: &[Vec2],
    source: &[Vec2],
    at: impl Fn(f64) -> Option<(Vec2, Vec2)>,
) -> Vec<f64> {
    const CHUNK: usize = 32;
    const MOST: usize = 256;
    // An arc between two samples is little longer than its chord.
    const CHORD_TO_ARC: f64 = 1.1;
    let n = samples.len();
    if n < 3 || offset.len() != n || source.len() != n || !distance.is_finite() || distance <= 0.0 {
        return Vec::new();
    }
    let step = |points: &[Vec2]| {
        points
            .iter()
            .zip(points.iter().skip(1))
            .map(|(p, q)| p.dist(*q))
            .fold(0.0_f64, f64::max)
    };
    let reach = distance + step(offset) + step(source);
    if !reach.is_finite() {
        return Vec::new();
    }
    let mut run = 0.0;
    let mut along = vec![0.0];
    for (p, q) in source.iter().zip(source.iter().skip(1)) {
        run += p.dist(*q);
        along.push(run);
    }
    let boxes: Vec<(Vec2, Vec2)> = source
        .chunks(CHUNK)
        .map(|c| {
            let first = c.first().copied().unwrap_or(Vec2::ZERO);
            c.iter().fold((first, first), |(lo, hi), p| {
                (
                    Vec2::new(lo.x.min(p.x), lo.y.min(p.y)),
                    Vec2::new(hi.x.max(p.x), hi.y.max(p.y)),
                )
            })
        })
        .collect();
    let own = std::f64::consts::PI * distance;
    // Each sample's nearest other part of the source: its distance and place in `source`.
    let nearest: Vec<(f64, usize)> = offset
        .iter()
        .zip(&along)
        .map(|(q, foot)| {
            let mut best = (f64::INFINITY, 0);
            for (c, (lo, hi)) in boxes.iter().enumerate() {
                if q.x < lo.x - reach
                    || q.x > hi.x + reach
                    || q.y < lo.y - reach
                    || q.y > hi.y + reach
                {
                    continue;
                }
                let first = c * CHUNK;
                for j in first..(first + CHUNK).min(n) {
                    let (Some(p), Some(s)) = (source.get(j), along.get(j)) else {
                        continue;
                    };
                    let gap = p.dist(*q);
                    if (s - foot).abs() > own && gap < best.0 && gap < reach {
                        best = (gap, j);
                    }
                }
            }
            best
        })
        .collect();
    let range = |lo: usize, hi: usize| {
        samples
            .get(lo)
            .copied()
            .zip(samples.get(hi.min(n - 1)).copied())
    };
    // The lowest gap from `q` to the source round its sample `j`.
    let to_source = |q: Vec2, j: usize| {
        range(j.saturating_sub(2), j + 2).map_or(f64::INFINITY, |vs| {
            lowest(vs, |v| at(v).map_or(f64::INFINITY, |p| p.1.dist(q))).1
        })
    };
    let approach = |us: (f64, f64), j: usize| {
        lowest(us, |u| at(u).map_or(f64::INFINITY, |p| to_source(p.0, j)))
    };
    let mut out = Vec::new();
    // Round a sample that is nearer than the ones beside it.
    let mut searched = vec![false; n];
    for (i, &(gap, j)) in nearest.iter().enumerate() {
        let side = |k: Option<usize>| {
            k.and_then(|k| nearest.get(k))
                .map_or(f64::INFINITY, |s| s.0)
        };
        if !gap.is_finite() || gap > side(i.checked_sub(1)) || gap > side(Some(i + 1)) {
            continue;
        }
        let first = i.saturating_sub(1);
        searched
            .iter_mut()
            .skip(first)
            .take(i + 1 - first)
            .for_each(|s| *s = true);
        let Some(us) = range(first, i + 1) else {
            continue;
        };
        let (u, found) = approach(us, j);
        if found < distance {
            out.push(u);
            if out.len() >= MOST {
                return out;
            }
        }
    }
    // Between two samples that are both far enough, wherever the offset is long enough there to
    // come too near and leave again: its gap changes by no more than the length it runs.
    let mut between: Vec<(f64, usize)> = Vec::new();
    for (i, (((a, ja), (b, jb)), (p, q))) in nearest
        .iter()
        .zip(nearest.iter().skip(1))
        .zip(offset.iter().zip(offset.iter().skip(1)))
        .enumerate()
    {
        let length = CHORD_TO_ARC * p.dist(*q);
        if searched.get(i) != Some(&false) || !(a.is_finite() && b.is_finite()) {
            continue;
        }
        let (a, b) = (a.min(to_source(*p, *ja)), b.min(to_source(*q, *jb)));
        let lowest_possible = (a + b - length) / 2.0;
        if a >= distance && b >= distance && lowest_possible < distance {
            between.push((lowest_possible, i));
        }
    }
    between.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (_, i) in between.into_iter().take(MOST) {
        let (Some(us), Some((_, ja)), Some((_, jb))) =
            (range(i, i + 1), nearest.get(i), nearest.get(i + 1))
        else {
            continue;
        };
        let mut found = approach(us, *ja);
        if ja != jb {
            let other = approach(us, *jb);
            if other.1 < found.1 {
                found = other;
            }
        }
        if found.1 < distance && out.len() < MOST {
            out.push(found.0);
        }
    }
    out
}

/// The lowest value of `f` on a range where it has one valley, and where: golden section search,
/// the ends included.
fn lowest((mut a, mut b): (f64, f64), f: impl Fn(f64) -> f64) -> (f64, f64) {
    const RATIO: f64 = 0.618_033_988_749_894_9;
    let mut best = (a, f(a));
    let mut take = |x: f64, y: f64| {
        if y < best.1 {
            best = (x, y);
        }
        y
    };
    take(b, f(b));
    let (mut x, mut y) = (b - RATIO * (b - a), a + RATIO * (b - a));
    let (mut fx, mut fy) = (take(x, f(x)), take(y, f(y)));
    for _ in 0..40 {
        if fx <= fy {
            (b, y, fy) = (y, x, fx);
            x = b - RATIO * (b - a);
            fx = take(x, f(x));
        } else {
            (a, x, fx) = (x, y, fy);
            y = a + RATIO * (b - a);
            fy = take(y, f(y));
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A source that runs along the x axis from `(0, 0)` to `(len, 0)` and ends in a half-circle
    /// hook of radius `r` turning left (centre `(len, r)`), with its offset `d > r` on the left:
    /// the hook is far tighter than the distance, so the offset folds there and its tail runs back
    /// over the source without crossing the rest of the offset.
    fn sq(x: f64) -> f64 {
        x * x
    }

    struct Hook {
        len: f64,
        r: f64,
        d: f64,
    }

    impl Hook {
        fn span(&self) -> f64 {
            self.len + std::f64::consts::PI * self.r
        }

        /// The source point and its left unit normal at parameter `u` (arc length).
        fn source(&self, u: f64) -> ([f64; 2], [f64; 2]) {
            if u <= self.len {
                return ([u, 0.0], [0.0, 1.0]);
            }
            let a = (u - self.len) / self.r - std::f64::consts::FRAC_PI_2;
            let (s, c) = crate::det::sin_cos(a);
            ([self.len + self.r * c, self.r + self.r * s], [-c, -s])
        }

        fn offset(&self, u: f64) -> [f64; 2] {
            let (p, n) = self.source(u);
            [p[0] + self.d * n[0], p[1] + self.d * n[1]]
        }

        /// The exact distance from `q` to the source: the straight run, then the hook's right half.
        fn clearance(&self, q: [f64; 2]) -> f64 {
            let x = q[0].clamp(0.0, self.len);
            let line = (sq(q[0] - x) + sq(q[1])).sqrt();
            let (dx, dy) = (q[0] - self.len, q[1] - self.r);
            let to_centre = (dx * dx + dy * dy).sqrt();
            let arc = if dx >= 0.0 {
                (to_centre - self.r).abs()
            } else {
                let top = (dx * dx + sq(q[1] - 2.0 * self.r)).sqrt();
                let bottom = (dx * dx + sq(q[1])).sqrt();
                top.min(bottom)
            };
            line.min(arc)
        }

        fn nearer(&self, u: f64) -> bool {
            self.clearance(self.offset(u)) < self.d * (1.0 - 1e-9) - 1e-12
        }

        fn samples(&self, count: usize) -> Vec<f64> {
            (0..=count)
                .map(|k| self.span() * k as f64 / count as f64)
                .collect()
        }
    }

    #[test]
    fn a_hook_tighter_than_the_distance_is_cut_back_where_the_offset_stops_being_the_distance() {
        for (r, d) in [(0.002, 0.5), (0.05, 0.5), (0.1, 0.4), (0.2, 0.5)] {
            let hook = Hook { len: 20.0, r, d };
            let (lo, hi) =
                cut_back_free_ends(hook.span(), &hook.samples(400), |u| Some(hook.nearer(u)))
                    .unwrap();
            assert_eq!(lo, 0.0, "r {r}, d {d}: the plain start is kept");
            // The offset (x, d) of the straight run is `d` from the hook's top end (len, 2r) at
            // x = len - 2 sqrt(r (d - r)); nearer past it.
            let expected = hook.len - 2.0 * (r * (d - r)).sqrt();
            assert!(
                (hi - expected).abs() < 1e-7,
                "r {r}, d {d}: cut at {hi}, expected {expected}"
            );
            // Everything kept is exactly the distance from the source, and only the hook is trimmed.
            for k in 0..=256 {
                let u = lo + (hi - lo) * f64::from(k) / 256.0;
                let gap = hook.clearance(hook.offset(u));
                assert!(
                    (gap - d).abs() < 1e-8,
                    "r {r}, d {d}: {gap} from the source at {u}"
                );
            }
            assert!(hi > 18.0, "r {r}, d {d}: the offset stops at {hi}");
        }
    }

    #[test]
    fn a_hook_at_the_start_moves_the_start() {
        let hook = Hook {
            len: 20.0,
            r: 0.05,
            d: 0.5,
        };
        let span = hook.span();
        // The same offset walked from the hook end.
        let (lo, hi) =
            cut_back_free_ends(span, &hook.samples(400), |u| Some(hook.nearer(span - u))).unwrap();
        assert_eq!(hi, span);
        let expected = span - (hook.len - 2.0 * (hook.r * (hook.d - hook.r)).sqrt());
        assert!(
            (lo - expected).abs() < 1e-7,
            "cut at {lo}, expected {expected}"
        );
        assert!(hook.clearance(hook.offset(span - lo)) - hook.d > -1e-9);
    }

    #[test]
    fn nothing_is_cut_when_neither_end_is_nearer() {
        // A hook gentler than the distance on its outer side: the offset swings round it.
        let hook = Hook {
            len: 20.0,
            r: 1.0,
            d: 0.5,
        };
        assert_eq!(
            cut_back_free_ends(hook.span(), &hook.samples(100), |u| Some(hook.nearer(u))),
            None
        );
        assert_eq!(
            cut_back_free_ends(10.0, &[0.0, 5.0, 10.0], |_| Some(false)),
            None
        );
    }

    #[test]
    fn nothing_is_left_or_nothing_can_be_judged() {
        assert_eq!(
            cut_back_free_ends(10.0, &[0.0, 5.0, 10.0], |_| Some(true)),
            None
        );
        assert_eq!(cut_back_free_ends(10.0, &[0.0, 5.0, 10.0], |_| None), None);
        assert_eq!(cut_back_free_ends(10.0, &[0.0], |u| Some(u > 5.0)), None);
        assert_eq!(cut_back_free_ends(10.0, &[], |u| Some(u > 5.0)), None);
        // An unjudged bisection point refuses the cut.
        assert_eq!(
            cut_back_free_ends(10.0, &[0.0, 5.0, 10.0], |u| if u == 10.0 {
                Some(true)
            } else if u == 5.0 {
                Some(false)
            } else {
                None
            }),
            None
        );
        // Hostile values never panic.
        for span in [f64::NAN, f64::INFINITY, -1.0, 0.0] {
            let _ = cut_back_free_ends(span, &[0.0, f64::NAN, span], |u| {
                Some(u.is_nan() || u > 1.0)
            });
        }
    }

    #[test]
    fn an_offset_nearer_to_the_source_between_its_cuts_is_not_cut() {
        // #33927 review: the start folds and is cut back, but the offset also runs nearer to the
        // source around its middle (the source's other end comes back there): cutting the ends
        // does not mend that, so nothing is cut and the caller refuses as before.
        let samples: Vec<f64> = (0..=40).map(|k| f64::from(k) / 4.0).collect();
        assert_eq!(
            cut_back_free_ends(10.0, &samples, |u| Some(
                u < 1.0 || (4.6..=5.4).contains(&u)
            )),
            None
        );
        // A sample between the cuts that cannot be judged counts as nearer.
        assert_eq!(
            cut_back_free_ends(10.0, &samples, |u| if u == 5.0 {
                None
            } else {
                Some(u < 1.0)
            }),
            None
        );
        // Without the middle the start alone is cut.
        let (lo, hi) = cut_back_free_ends(10.0, &samples, |u| Some(u < 1.0)).unwrap();
        assert!(lo >= 1.0 && lo - 1.0 < 1e-12 && hi == 10.0, "{lo} {hi}");
    }

    #[test]
    fn the_cut_falls_on_the_kept_side_of_the_boundary() {
        let (lo, hi) = cut_back_free_ends(10.0, &[0.0, 2.5, 5.0, 7.5, 10.0], |u| {
            Some(!(1.0..=6.0).contains(&u))
        })
        .unwrap();
        assert!(lo >= 1.0 && lo - 1.0 < 1e-12, "{lo}");
        assert!(hi <= 6.0 && 6.0 - hi < 1e-12, "{hi}");
    }

    /// Two nearer stretches are cut out, one that only grazes the distance is not, and samples at
    /// the ends are not judged.
    #[test]
    fn stretches_nearer_along_the_way_are_cut_out() {
        let samples: Vec<f64> = (0..=100).map(|k| f64::from(k) / 10.0).collect();
        let near = |u: f64| (2.05..=3.05).contains(&u) || (6.02..=6.13).contains(&u);
        let graze = |u: f64| (8.0..=8.2).contains(&u);
        let judge = |u: f64| Some(near(u) || graze(u) || u == 0.0 || u == 10.0);
        let kept = clear_stretches((0.0, 10.0), &samples, 1e-5, judge, |u| Some(near(u)));
        let expected = [(0.0, 2.05), (3.05, 6.02), (6.13, 10.0)];
        assert_eq!(kept.len(), expected.len(), "{kept:?}");
        for (k, e) in kept.iter().zip(expected) {
            assert!(
                (k.0 - e.0).abs() < 1e-9 && (k.1 - e.1).abs() < 1e-9,
                "{kept:?}"
            );
        }
        assert!(
            clear_stretches((0.0, 1.0), &samples, 1e-5, |_| Some(true), |_| Some(false)).is_empty()
        );
        assert!(clear_stretches((1.0, 0.0), &samples, 1e-5, |_| None, |_| None).is_empty());
        assert_eq!(
            clear_stretches((0.0, 1.0), &[], 1e-5, |_| Some(false), |_| None),
            [(0.0, 1.0)]
        );
    }

    /// A source along the x axis whose far end comes back over the middle, 1.99 above it: the
    /// offset at 1 above the axis is 0.99 from that end at one point only, between two samples.
    #[test]
    fn an_approach_between_samples_is_found() {
        let source = |u: f64| match u {
            u if u <= 20.0 => Vec2::new(u, 0.0),
            u if u <= 24.0 => Vec2::new(20.0, u - 20.0),
            u if u <= 34.03 => Vec2::new(44.0 - u, 4.0),
            u => Vec2::new(9.97, 4.0 - (u - 34.03)),
        };
        let end = 34.03 + 2.01;
        let at = |u: f64| {
            let p = source(u);
            Some((
                if u <= 20.0 {
                    Vec2::new(u, 1.0)
                } else {
                    Vec2::new(200.0 + u, 0.0)
                },
                p,
            ))
        };
        let samples: Vec<f64> = (0..=180).map(|k| end * f64::from(k) / 180.0).collect();
        let (offset, points): (Vec<_>, Vec<_>) = samples.iter().filter_map(|u| at(*u)).unzip();
        let found = close_approaches(1.0, &samples, &offset, &points, at);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!((found[0] - 9.97).abs() < 1e-4, "{found:?}");
        assert!(close_approaches(0.98, &samples, &offset, &points, at).is_empty());
        assert!(close_approaches(f64::NAN, &samples, &offset, &points, at).is_empty());
    }
    /// The far part of the source comes down to 0.96 above the offset between two samples, while
    /// the gaps at the samples themselves only shrink along the way: none is lower than both beside it.
    #[test]
    fn an_approach_between_samples_whose_gaps_only_shrink_is_found() {
        let height = |x: f64| {
            let across = 1.0 - 4.0 * (x - 4.5) * (x - 4.5);
            let bump = 0.25 * across.max(0.0) * across.max(0.0);
            1.3 - 0.02 * x - bump
        };
        let source = |u: f64| match u {
            u if u <= 20.0 => Vec2::new(u, -1.0),
            u if u <= 23.0 => Vec2::new(20.0, u - 21.0),
            u if u < 33.0 => Vec2::new(43.0 - u, 2.0),
            u => Vec2::new(43.0 - u, height(43.0 - u)),
        };
        let at = |u: f64| {
            let q = if u <= 10.0 {
                Vec2::new(u, 0.0)
            } else {
                Vec2::new(200.0 + u, 0.0)
            };
            Some((q, source(u)))
        };
        let samples: Vec<f64> = (0..=43).map(f64::from).collect();
        let (offset, points): (Vec<_>, Vec<_>) = samples.iter().filter_map(|u| at(*u)).unzip();
        let found = close_approaches(1.0, &samples, &offset, &points, at);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!((found[0] - 4.5).abs() < 0.05, "{found:?}");
        assert!(close_approaches(0.95, &samples, &offset, &points, at).is_empty());
    }
}
