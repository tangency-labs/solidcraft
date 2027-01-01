//! The largest size of a blend that builds, searched by building candidates
//! ([`largest_that_fits`]): for an application's "reduce to fit", whose blend refuses a size as
//! too large and names, where it can, the largest it estimates fits. [`largest_that_serves`] also
//! asks something of the body it returns (that it can be measured).
//!
//! The application builds each candidate and says how it failed ([`FitRefusal`]); this module
//! holds the grid, the order of the candidates and the budget. It reads no clock, so the size
//! found is the same on every computer and however busy it is.

use std::collections::{BTreeMap, BTreeSet};

use crate::blend::fillet_executive::session::chains_sized_by_an_edge;
use crate::math::det;

/// The most candidates [`largest_that_fits`] builds by default: enough to bisect the grid of up
/// to 10,000 sizes (14), with room for the estimates and the exploration below a failed first
/// midpoint.
pub const FIT_CANDIDATES: usize = 22;

/// (not upstream, solidcraft#38782) The most candidates [`largest_that_fits`] builds, a size built
/// among them, where one was a chamfer beside a curved face made by the size of its own edges
/// ([`chains_sized_by_an_edge`]). The last hundredth below the largest that fits, and the sizes just
/// past it, take up to sixty times as long there as the first candidate, so the search ends well
/// before it and names a rougher size.
pub const HELD_CANDIDATES: usize = 3;

/// The most it then builds where none of them does: those further down are the cheap ones.
pub const HELD_CANDIDATES_REFUSED: usize = 6;

/// How many sizes [`largest_that_fits_beside`] tries past one that failed as an operation before
/// it settles under it: those of [`past_a_failure`], then the widest one there is to try.
const TRIES_PAST_A_FAILURE: usize = 3;

/// How far past such a size the first of them lies at most, in steps of the grid. The bands of
/// sizes that fail between sizes that build are 1 to 4 steps wide on the strips of
/// SolidCraft #38284 (a round a hair wider than the strip is high).
const STEPS_PAST_A_FAILURE: u64 = 8;

/// How a candidate of [`largest_that_fits`] failed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FitRefusal {
    /// The size is refused as too large: another size may build. `named`: the largest size the
    /// refusal estimates fits, where it names one (the next candidate where it says where the
    /// largest lies).
    TooLarge {
        /// The size the refusal names as the largest that fits.
        named: Option<f64>,
    },
    /// The blend failed as an operation at this size (its check refusing the result, say):
    /// another size may build.
    Failed,
    /// The blend runs past the faces beside its edge and is refused there, or fails there. The
    /// size told is the one at which it stays on them, so it builds, but a blend past its faces
    /// can build at larger sizes too: it does not say where the largest lies, and does not lead
    /// the search.
    PastItsFaces {
        /// The size at which the blend stays on its faces.
        stays_at: f64,
    },
    /// Not a size the blend could not take (bad input, a kernel fault, a cancelled
    /// evaluation): the search stops with it.
    Stop,
}

/// What [`largest_that_fits`] found: the largest size it built, with its result, or (none built)
/// the smallest size it tried and that candidate's own refusal, so a caller can describe what
/// was tried instead of repeating the first refusal's estimate.
pub struct FitSearch<B, E> {
    /// The largest size built, with its result.
    pub found: Option<(f64, B)>,
    /// When nothing built: the smallest size tried and how it failed.
    pub smallest_refused: Option<(f64, E)>,
    /// How many candidates were built or refused (the search's work).
    pub tried: usize,
}

/// The grid step of [`largest_that_fits`] for `size`: three significant digits of it.
#[must_use]
pub fn fit_step(size: f64) -> f64 {
    det::powf(10.0, det::log10(size).floor() - 3.0)
}

/// (not upstream, SolidCraft #27832) The candidate of [`largest_that_fits`] for a blend asked
/// at `size` (a multiple of [`fit_step`]) that lies next under the open bound `bound`: the
/// size that search ends on where every size under the bound builds and none at or past it
/// does. Under the bound by more than rounding, so a bound that is itself a candidate (3, for a
/// round asked at 3.5) gives the one before it (2.999). `None` where it is not past `past` (an
/// estimate of the largest that fits, taken a margin under the bound) by more than rounding,
/// not under `size`, or no size at all (a bound within a step of 0, or not finite).
///
/// For a refusal that names a size: the kernel's estimate is the bound less a fixed margin
/// (`fit_margin`, a thousand tolerances), which is wider than the search's step for most
/// sizes, so the search, started from the estimate, climbs past it. A refusal that builds
/// this size instead names the one the search builds.
#[must_use]
pub fn candidate_under(bound: f64, size: f64, past: f64) -> Option<f64> {
    if !(bound.is_finite() && bound > 0.0 && size.is_finite() && size > 1e-6) {
        return None;
    }
    let q = fit_step(size);
    // `n as f64 * q` is the search's own candidate, bit for bit
    let n = (bound / q * (1.0 - 1e-9)).floor();
    let candidate = n * q;
    (n >= 1.0 && candidate > past * (1.0 + 1e-9) && candidate < size).then_some(candidate)
}

/// The first grid index (steps of `q`) not to try past the size `refused`: the one past the
/// narrowest face still wider than it. `widths`: how wide the two faces beside each edge are, as
/// sizes of the blend. Up to that width the blend goes on narrowing the face it already crosses;
/// past it, it takes that face whole and starts on what lies behind, until nothing of the part
/// is left (a block with a pocket beside the edge, #36093 review). 0 where an edge has no face
/// wider than `refused`, or no width is known: nothing is tried.
fn end_beside(widths: &[[f64; 2]], refused: f64, q: f64) -> u64 {
    let narrowest = widths
        .iter()
        .map(|faces| {
            let wider = faces.iter().copied().filter(|w| *w > refused);
            wider.min_by(f64::total_cmp).unwrap_or(0.0)
        })
        .min_by(f64::total_cmp);
    match narrowest {
        Some(w) if w > 0.0 => ((w / q * (1.0 + 1e-12)).floor() as u64).saturating_add(1),
        _ => 0,
    }
}

/// The grid index to try past `failed`, a size that failed as an operation, before a search that
/// has built the size just under it settles there: [`STEPS_PAST_A_FAILURE`] up, or half way to
/// the least larger size refused as too large (`end`, the first not to try, where none is before
/// it) if that is nearer. `refused` holds each index refused, and whether it was as too large.
/// `None` where that size has been tried, or none is left between the two.
fn past_a_failure(failed: u64, refused: &BTreeMap<u64, bool>, end: u64) -> Option<u64> {
    let too_large = refused
        .range(failed.saturating_add(1)..)
        .find(|(_, too_large)| **too_large)
        .map_or(end, |(n, _)| end.min(*n));
    let up = (too_large.saturating_sub(failed) / 2).min(STEPS_PAST_A_FAILURE);
    let next = failed.saturating_add(up);
    (!refused.contains_key(&next)).then_some(next)
}

/// The largest size n·q below `size` (q: [`fit_step`], three significant digits of it) at which
/// `blend` builds, over at most `budget` blends. `refusal` says how a candidate failed. A
/// candidate refused ([`FitRefusal::TooLarge`] or [`FitRefusal::Failed`]) narrows the search: a size that does not build is not one
/// that fits, so the size found is one that was built, and (unless the budget stops the search)
/// the next size up, n·q + q, was refused. With none built, the smallest size tried and its
/// failure are kept ([`FitSearch::smallest_refused`]). A candidate [`FitRefusal::Stop`] is the
/// error.
///
/// The usual first midpoint keeps the established fast path, but its refusal does not discard
/// the upper half. Before anything builds, the search samples integer geometric midpoints between
/// halving levels. Halving skipped the entire working band in the fuzzer's seed 242. These probes are
/// capped by the number of grid intervals the remaining probes can bisect, so even the smallest
/// grid size stays reachable. A failed estimate does not discard larger untested sizes, and
/// suspends following estimates until a candidate builds.
/// Once a candidate builds, the search brackets it with the nearest larger refusal and refines
/// by bisection. This finds a validated local maximum, not every disconnected band. A refusal
/// as too large that names the largest size it estimates fits (`hint` for the request's own
/// refusal) is usually within a step or two of it: that size is tried next (unless it is within 1% of the
/// size refused, which says nothing of where the largest lies), and once it builds the sizes
/// above it are tried 1, 2, 4, ... steps up until one is refused, so a close estimate settles the
/// search in two or three blends where bisection takes eleven or more. Where building is monotone
/// in the size (everything below the largest that fits builds), the size found is the one
/// bisection finds; it never depends on how the bracket narrowed.
///
/// A size at which the blend only stays on its faces ([`FitRefusal::PastItsFaces`]) is no such
/// estimate: larger ones can build, past the faces. A box whose end a leaning cylinder cuts, its top
/// edge asked at 15.417 mm, stays on its faces up to 0.29 mm and builds again from 1.54 to 3.68 mm
/// (#36093): led to the first, the search ended there. So the search comes down from the size asked
/// as if the refusal had named nothing, and tries that size before any smaller one.
///
/// Building is not monotone in the size: a narrow band of sizes can build between sizes that fail,
/// so a search that found nothing has not shown that nothing smaller builds.
///
/// The other way round, a narrow band can fail between sizes that build:
/// [`largest_that_fits_beside`] looks past one.
///
/// The budget is `budget` candidates, or fewer for a chamfer made by the size of its own edges
/// ([`HELD_CANDIDATES`]: the size found is then one that builds, not the largest on the grid), and
/// nothing else. It reads no clock: a time limit would
/// make the size depend on how fast the computer is and how busy it is, and a model that keeps
/// the reduced size would change with it.
///
/// # Errors
/// The failure of the first candidate `refusal` calls [`FitRefusal::Stop`].
pub fn largest_that_fits<B, E>(
    size: f64,
    hint: Option<f64>,
    budget: usize,
    blend: impl Fn(f64) -> Result<B, E>,
    refusal: impl Fn(&E) -> FitRefusal,
) -> Result<FitSearch<B, E>, E> {
    largest_that_fits_beside(size, hint, budget, Vec::new, blend, refusal)
}

/// [`largest_that_fits`], which looks a little further before it settles, where `widths` tells
/// how wide the two faces beside each edge are, as sizes of the blend. It is asked at most once,
/// and only where there is something to try.
///
/// - A round of a strip's top edge fails its check from 0.012 to 0.03 mm past the strip's height,
///   and builds again up to the strip's width; the search, led to the height by the refusal's
///   estimate, settled there (SolidCraft #38284: 5.19 mm, where 6.51 builds). So under a size that
///   failed as an operation ([`FitRefusal::Failed`]: it says nothing of larger ones) it tries
///   sizes a little past that one ([`past_a_failure`]), and last the width of the face itself: a
///   wider band of sizes can lie between (4.84 to 5.2 mm on a strip 4.813 wide and 8.172 high).
/// - Two rounds along both sides of a strip fail from 5.9 to 8.84 mm and build at 8.85, where they
///   meet in the middle. The refusals of the sizes above name it, but a search whose first
///   estimate failed follows no other until it has built one, and by then a smaller size was
///   named (#36093 review: 5.89 mm). So the largest size named and never tried is tried first.
///
/// It goes on from one that builds, and settles after [`TRIES_PAST_A_FAILURE`] that do not. No
/// size past the refused one is tried that is wider than the narrowest face still wider than it
/// ([`end_beside`]), here and for the rest of the search. The size found is never smaller for
/// these tries, which come after everything else, and without `widths` there are none.
///
/// # Errors
/// As [`largest_that_fits`].
pub fn largest_that_fits_beside<B, E>(
    size: f64,
    hint: Option<f64>,
    budget: usize,
    widths: impl FnOnce() -> Vec<[f64; 2]>,
    blend: impl Fn(f64) -> Result<B, E>,
    refusal: impl Fn(&E) -> FitRefusal,
) -> Result<FitSearch<B, E>, E> {
    largest_that_serves_beside(size, hint, budget, widths, blend, refusal, |_| Ok(true))
}

/// [`largest_that_fits`], whose body must also serve (`serves`: SolidCraft asks that it can be
/// measured, tangency-labs/solidcraft#38667). A size that builds a body that does not serve
/// failed, as one whose blend failed; it says nothing of the sizes under it, so it is not a
/// refusal as too large either.
///
/// Only a body the search is about to return is asked, so a search whose largest size serves
/// asks once and builds nothing more. Where that one does not serve, the search goes down from it
/// 1, 2, 4, ... steps at a time (at most half way to 0) until a size builds and serves, then
/// bisects between that and the least size known not to: a size a few steps under the largest is
/// found in about twice the logarithm of that distance. What it spends counts towards `budget`.
/// Where no size it tries serves, or the budget is spent, the largest that builds is found, as
/// [`largest_that_fits`] finds it: a body that does not serve is still the blend asked for.
///
/// # Errors
/// The failure of the first candidate `refusal` calls [`FitRefusal::Stop`]; those of `serves`
/// (a cancelled evaluation).
pub fn largest_that_serves<B, E>(
    size: f64,
    hint: Option<f64>,
    budget: usize,
    blend: impl Fn(f64) -> Result<B, E>,
    refusal: impl Fn(&E) -> FitRefusal,
    serves: impl Fn(&B) -> Result<bool, E>,
) -> Result<FitSearch<B, E>, E> {
    largest_that_serves_beside(size, hint, budget, Vec::new, blend, refusal, serves)
}

/// [`largest_that_fits_beside`], whose body must also serve, as [`largest_that_serves`] has it: the
/// sizes past a refusal are tried first, and the largest that builds is the one asked. Where that
/// one does not serve, the sizes the search would have settled on before it went past a refusal are
/// asked, the largest first, before any other is built: the search ends on no smaller size for
/// having gone on from one that serves, also where the sizes past it used up `budget`.
///
/// # Errors
/// As [`largest_that_serves`].
pub fn largest_that_serves_beside<B, E>(
    size: f64,
    hint: Option<f64>,
    budget: usize,
    widths: impl FnOnce() -> Vec<[f64; 2]>,
    blend: impl Fn(f64) -> Result<B, E>,
    refusal: impl Fn(&E) -> FitRefusal,
    serves: impl Fn(&B) -> Result<bool, E>,
) -> Result<FitSearch<B, E>, E> {
    if !(size.is_finite() && size > 1e-6) {
        return Ok(FitSearch {
            found: None,
            smallest_refused: None,
            tried: 0,
        });
    }
    let q = fit_step(size);
    // Sizes n·q for n in [0, hi): hi is too large (it is the request, or above it), lo works.
    let mut end = (size / q).ceil() as u64;
    let mut hi = end;
    let mut lo = 0u64;
    let mut best: Option<B> = None;
    // The best before each size past a refusal that builds, smallest first.
    let mut settled: Vec<(u64, B)> = Vec::new();
    let mut smallest_refused: Option<(f64, E)> = None;
    let mut attempted = BTreeSet::new();
    // The indices refused, and whether as too large (else the blend failed as an operation).
    let mut refused: BTreeMap<u64, bool> = BTreeMap::new();
    // Sizes tried past the refusal the search is about to settle under, and the widths that end
    // them, until they are asked for.
    let mut tries_past = 0;
    let mut widths = Some(widths);
    // The step on the grid at or below a size (a hair over, so 1.24 / 0.001 is 1240).
    let step_under = |size: f64| (size / q * (1.0 + 1e-12)).floor() as u64;
    // That step for an estimate that says where the largest size lies: one at least 1% below the
    // size refused. An
    // estimate a margin below it (2.99 for 3: the kernel names the size less a margin where the
    // ball is as wide as a face it rolls on) says only that the size was refused, and the blend
    // just under such a limit can be the slowest to try: on the engine fuzzer's seed-2 design a
    // 2.99 mm round ran 834 s before it failed, where bisection's 1.5 mm took 2 s.
    let lead =
        |estimate: f64, refused: f64| (estimate < 0.99 * refused).then(|| step_under(estimate));
    let mut next_hint = hint.and_then(|e| lead(e, size));
    // Every size a refusal named.
    let mut all_named: BTreeSet<u64> = next_hint.into_iter().collect();
    // Of these, the ones at which the blend only stays on its faces.
    let mut on_faces: BTreeSet<u64> = BTreeSet::new();
    // Steps up from `lo` while climbing from a built estimate.
    let mut climb: Option<u64> = None;
    // Share the budget between exploration and refinement. Reserve enough calls to bisect the
    // remaining grid even when an estimate fails without narrowing it.
    let (mut led, mut tried) = (0, 0);
    let mut failed_hint = false;
    let last = u32::try_from(budget.saturating_sub(1)).unwrap_or(u32::MAX);
    let by_an_edge = chains_sized_by_an_edge();
    while tried < budget {
        let few = if best.is_some() {
            HELD_CANDIDATES
        } else {
            HELD_CANDIDATES_REFUSED
        };
        if tried >= few && chains_sized_by_an_edge() != by_an_edge {
            break;
        }
        let past = if hi - lo > 1 {
            None
        } else {
            // Nothing is left between `lo` and `hi`. Where `lo` builds, a size past `hi` may
            // build too: one a refusal named, or any where `hi` failed as an operation.
            let untried = |end: u64| {
                let mut larger = all_named.range(..end).rev().copied();
                larger.find(|n| !attempted.contains(n)).filter(|n| *n > hi)
            };
            let Some(&too_large) = refused.get(&hi) else {
                break;
            };
            if best.is_none()
                || tries_past >= TRIES_PAST_A_FAILURE
                || (too_large && untried(end).is_none())
            {
                break;
            }
            if let Some(widths) = widths.take() {
                end = end.min(end_beside(&widths(), hi as f64 * q, q));
            }
            tries_past += 1;
            let widest = end
                .checked_sub(1)
                .filter(|n| *n > hi && !attempted.contains(n));
            let next = match untried(end) {
                Some(n) => Some((n, true)),
                None if too_large => None,
                None if tries_past == TRIES_PAST_A_FAILURE => widest.map(|n| (n, false)),
                None => past_a_failure(hi, &refused, end)
                    .or(widest)
                    .map(|n| (n, false)),
            };
            if next.is_none() {
                break;
            }
            next
        };
        let cap =
            2u64.saturating_pow(last.saturating_sub(u32::try_from(tried).unwrap_or(u32::MAX)));
        let mut guided = if past.is_some() {
            None
        } else if led < 6 && hi - lo <= cap && (best.is_some() || !failed_hint) {
            match next_hint
                .take()
                .filter(|h| lo < *h && *h < hi && !attempted.contains(h))
            {
                Some(h) => Some((h, true)),
                None => climb.map(|step| (lo.saturating_add(step).min(hi - 1), false)),
            }
        } else {
            None
        };
        // Coming down with nothing built: a size at which the blend stays on its faces, before a probe
        // or an estimate goes below it. One that fails says nothing of the sizes between, so what it
        // was tried before is next all the same.
        let on_faces_over = |under: u64| {
            let mut from_largest = on_faces.iter().rev().copied();
            from_largest.find(|n| under < *n && *n < hi && !attempted.contains(n))
        };
        let before_estimate = guided
            .filter(|_| best.is_none())
            .and_then(|(estimate, _)| Some((estimate, on_faces_over(estimate)?)));
        let mut stays = before_estimate.is_some();
        let (n, from_hint) = if let Some(past) = past {
            past
        } else if let Some((estimate, on)) = before_estimate {
            guided = None;
            next_hint = Some(estimate);
            (on, false)
        } else if let Some(g) = guided {
            led += 1;
            g
        } else {
            let n = if best.is_some() || tried == 0 {
                lo + (hi - lo) / 2
            } else {
                // floor(hi / sqrt(2)) places a probe between each pair of halving
                // levels using exact integer arithmetic. Either outcome leaves at
                // most `cap` grid intervals for the remaining calls to bisect.
                let probe = (hi.saturating_mul(hi) / 2).isqrt().min(cap);
                let on = on_faces_over(probe);
                stays = on.is_some();
                on.unwrap_or(probe)
            };
            (n, false)
        };
        let was_guided = guided.is_some();
        if !attempted.insert(n) {
            // A previously refused estimate can also be an ordinary probe. Its refusal
            // already supplies this bound; rebuilding the same candidate adds no evidence.
            hi = n;
            climb = None;
            continue;
        }
        tried += 1;
        match blend(n as f64 * q) {
            Ok(b) => {
                let step = n - lo;
                let before = best.replace(b);
                if past.is_some() {
                    settled.extend(before.map(|b| (lo, b)));
                }
                lo = n;
                tries_past = 0;
                // Estimates below the working band failed without narrowing exploration.
                // Only refusals above this validated success bound its upward refinement, and
                // `end` (the size asked, or where the sizes past a refusal end).
                hi = attempted
                    .range(n.saturating_add(1)..)
                    .next()
                    .map_or(end, |n| end.min(*n));
                // Climb from a built estimate, doubling the step each time one builds.
                climb = if from_hint {
                    Some(1)
                } else if was_guided {
                    Some(step.saturating_mul(2))
                } else {
                    None
                };
            }
            Err(e) => {
                let named = match refusal(&e) {
                    FitRefusal::TooLarge { named } => Some(named),
                    FitRefusal::Failed => None,
                    FitRefusal::PastItsFaces { stays_at } => {
                        // Kept however close it is to the size refused (#36093 review): it leads no
                        // search, and is a size at which the blend was made, not one worked out from
                        // where it stops, as those are that `lead` passes over.
                        let at = (stays_at < n as f64 * q).then(|| step_under(stays_at));
                        on_faces.extend(at);
                        all_named.extend(at);
                        None
                    }
                    FitRefusal::Stop => return Err(e),
                };
                refused.insert(n, named.is_some());
                // The initial midpoint can fail below a working band. Keep the upper
                // interval for exploration, as with an unvalidated estimate. Its width
                // fits in 14 bits, within the remaining calls' initial cap of 2^21.
                if past.is_some() {
                    // A size past the bound that does not build: the bound and the size
                    // under it stand.
                } else if best.is_some() || (!from_hint && !stays && tried > 1) {
                    hi = n;
                } else if from_hint {
                    // A failed estimate is not evidence for another estimate chain.
                    // Resume exploring the grid until there is a validated bracket.
                    failed_hint = true;
                }
                climb = None;
                if let Some(named) = named {
                    next_hint = named.and_then(|est| lead(est, n as f64 * q));
                    all_named.extend(next_hint);
                }
                if smallest_refused
                    .as_ref()
                    .is_none_or(|(at, _)| n as f64 * q < *at)
                {
                    smallest_refused = Some((n as f64 * q, e));
                }
            }
        }
    }
    let Some(built) = best else {
        return Ok(FitSearch {
            found: None,
            smallest_refused,
            tried,
        });
    };
    let mut found = (lo as f64 * q, built);
    if !serves(&found.1)? {
        // Sizes n·q again: `over` does not serve, `under` does once `served` (0 before).
        let (mut over, mut under, mut served) = (lo, 0u64, false);
        for (n, body) in settled.into_iter().rev() {
            if serves(&body)? {
                found = (n as f64 * q, body);
                (under, served) = (n, true);
                break;
            }
        }
        let mut step = 1u64;
        while over - under > 1 && tried < budget {
            let n = if served {
                under + (over - under) / 2
            } else {
                let n = over.saturating_sub(step).max(over / 2);
                step = step.saturating_mul(2);
                n
            };
            tried += 1;
            let body = match blend(n as f64 * q) {
                Ok(b) => serves(&b)?.then_some(b),
                Err(e) if refusal(&e) == FitRefusal::Stop => return Err(e),
                Err(_) => None,
            };
            match body {
                Some(b) => {
                    found = (n as f64 * q, b);
                    (under, served) = (n, true);
                }
                None => over = n,
            }
        }
    }
    Ok(FitSearch {
        found: Some(found),
        smallest_refused: None,
        tried,
    })
}

/// How many sizes [`largest_that_fits_near`] tries down from an estimate that does not build before
/// it leaves the estimate: 2, 6 and 14 steps under the first.
const NEAR_REFUSALS: usize = 4;

/// The widest step up from a size built near an estimate ([`largest_that_fits_near`]); past it the
/// estimate said nothing, and the rest is bisected.
const NEAR_CLIMB: u64 = 8;

/// (not upstream, solidcraft#38239) [`largest_that_fits`], started at `near`: where the caller works
/// out from the faces that the largest size lies next under it. The size of the search's grid next
/// under `near` is tried first, then sizes 2, 6 and 14 steps under that while they are refused, and
/// from the first that builds up to the nearest one refused: up by 1, 2, 4 and 8 steps where none is
/// refused yet, then by halves. A size a few steps under a good estimate is found in three blends or
/// so, where halving the whole grid takes up to fourteen.
///
/// The size found is held to what [`largest_that_fits`] holds it to: it was built, and the next step
/// up was refused (or is the size asked). So `near` decides nothing but where the search starts.
/// Where every size under the largest that fits builds, both end on the same size. Where none of the
/// sizes tried near the estimate builds, or it gives no size on the grid under `size`, the search
/// is [`largest_that_fits`] as it stands, with its whole `budget`.
///
/// # Errors
/// As [`largest_that_fits`].
pub fn largest_that_fits_near<B, E>(
    size: f64,
    near: Option<f64>,
    budget: usize,
    blend: impl Fn(f64) -> Result<B, E>,
    refusal: impl Fn(&E) -> FitRefusal,
) -> Result<FitSearch<B, E>, E> {
    let mut tried = 0;
    if let Some(first) = near.and_then(|near| candidate_under(near, size, 0.0)) {
        let q = fit_step(size);
        // the sizes n q, as `largest_that_fits` has them: `refused` is refused, or the size asked
        let asked = (size / q).ceil() as u64;
        let mut refused = asked;
        let mut at = (first / q).round() as u64;
        let mut attempt = |n: u64| match blend(n as f64 * q) {
            Ok(built) => {
                tried += 1;
                Ok(Some(built))
            }
            Err(e) if refusal(&e) == FitRefusal::Stop => Err(e),
            Err(_) => {
                tried += 1;
                Ok(None)
            }
        };
        let mut best = None;
        let mut down = 2;
        for _ in 0..NEAR_REFUSALS {
            if at == 0 || at >= refused {
                break;
            }
            if let Some(built) = attempt(at)? {
                best = Some((at, built));
                break;
            }
            refused = at;
            at = at.saturating_sub(down);
            down *= 2;
        }
        if let Some((mut lo, mut built)) = best {
            let mut climb = (refused == asked).then_some(1);
            while refused - lo > 1 {
                let n = match climb {
                    Some(step) => lo.saturating_add(step).min(refused - 1),
                    None => lo + (refused - lo) / 2,
                };
                if let Some(b) = attempt(n)? {
                    (lo, built) = (n, b);
                    climb = climb.map(|step| step * 2).filter(|&s| s <= NEAR_CLIMB);
                } else {
                    refused = n;
                    climb = None;
                }
            }
            return Ok(FitSearch {
                found: Some((lo as f64 * q, built)),
                smallest_refused: None,
                tried,
            });
        }
    }
    let mut search = largest_that_fits(size, None, budget, blend, refusal)?;
    search.tried += tried;
    Ok(search)
}

#[cfg(test)]
#[path = "fit_search_tests.rs"]
mod tests;
