//! The largest size of a blend that builds, searched by building candidates
//! ([`largest_that_fits`]): for an application's "reduce to fit", whose blend refuses a size as
//! too large and names, where it can, the largest it estimates fits. [`largest_that_serves`] also
//! asks something of the body it returns (that it can be measured).
//!
//! The application builds each candidate and says how it failed ([`FitRefusal`]); this module
//! holds the grid, the order of the candidates and the budget. It reads no clock, so the size
//! found is the same on every computer and however busy it is.

use std::collections::BTreeSet;

use crate::math::det;

/// The most candidates [`largest_that_fits`] builds by default: enough to bisect the grid of up
/// to 10,000 sizes (14), with room for the estimates and the exploration below a failed first
/// midpoint.
pub const FIT_CANDIDATES: usize = 22;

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

/// The largest size under `size`, and over `past`, that `room` holds for, of the sizes
/// [`largest_that_fits`] takes: one is looked for a fifth smaller each time, then the steps
/// between it and the one refused before it are halved. Where none of those has room, some between
/// them are tried. For a test that builds nothing. `None`
/// where none is found.
///
/// `likely` is a quicker test that holds wherever `room` does: the search is made on it, and on
/// `room` only where that does not hold for the size found.
pub fn largest_with_room(
    size: f64,
    past: f64,
    likely: impl FnMut(f64) -> bool,
    mut room: impl FnMut(f64) -> bool,
) -> Option<f64> {
    let found = search_room(size, past, likely)?;
    if room(found) {
        return Some(found);
    }
    search_room(size, past, room)
}

/// How many sizes between the steps are tried where none of the steps has room.
const STEPPED_OVER_LOOKS: u32 = 32;

/// [`largest_with_room`] on one test.
fn search_room(size: f64, past: f64, mut room: impl FnMut(f64) -> bool) -> Option<f64> {
    if !(size.is_finite() && size > 1e-6) {
        return None;
    }
    let q = fit_step(size);
    let at = |n: u64| n as f64 * q;
    let mut without = (size / q).ceil() as u64;
    // the least size over `past`: a step down past it still tries it
    let mut least = ((past / q).floor().max(0.0) as u64).saturating_add(1);
    while least < without && at(least) <= past {
        least += 1;
    }
    // the sizes stepped over, between two without room each
    let mut over = std::collections::VecDeque::new();
    let mut found = None;
    while without > least {
        // a fifth less, rounded down
        let fifth = without.saturating_add(4).checked_div(5).unwrap_or(1);
        let n = without.saturating_sub(fifth).max(least);
        if room(at(n)) {
            found = Some(n);
            break;
        }
        over.push_back([n, without]);
        without = n;
    }
    // none of the steps: a size may have room though one under it has not (a round of it goes
    // over a tip, a smaller one over none), so the widest of what was stepped over are halved
    let mut looks = STEPPED_OVER_LOOKS;
    while found.is_none() && looks > 0 {
        let Some([lo, hi]) = over.pop_front() else {
            break;
        };
        if hi - lo < 2 {
            continue;
        }
        looks -= 1;
        let n = lo + (hi - lo) / 2;
        if room(at(n)) {
            (found, without) = (Some(n), hi);
        } else {
            over.extend([[n, hi], [lo, n]]);
        }
    }
    let mut with = found?;
    while without - with > 1 {
        let n = with + (without - with) / 2;
        if room(at(n)) {
            with = n;
        } else {
            without = n;
        }
    }
    Some(at(with))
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
/// Building is not monotone in the size: a narrow band of sizes can build between sizes that fail,
/// so a search that found nothing has not shown that nothing smaller builds.
///
/// The budget is `budget` candidates and nothing else. It reads no clock: a time limit would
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
    largest_that_serves(size, hint, budget, blend, refusal, |_| Ok(true))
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
    if !(size.is_finite() && size > 1e-6) {
        return Ok(FitSearch {
            found: None,
            smallest_refused: None,
            tried: 0,
        });
    }
    let q = fit_step(size);
    // Sizes n·q for n in [0, hi): hi is too large (it is the request, or above it), lo works.
    let mut hi = (size / q).ceil() as u64;
    let mut lo = 0u64;
    let mut best: Option<B> = None;
    let mut smallest_refused: Option<(f64, E)> = None;
    let mut attempted = BTreeSet::new();
    // The step on the grid at or below an estimate (a hair over, so 1.24 / 0.001 is 1240), for an
    // estimate that says where the largest size lies: one at least 1% below the size refused. An
    // estimate a margin below it (2.99 for 3: the kernel names the size less a margin where the
    // ball is as wide as a face it rolls on) says only that the size was refused, and the blend
    // just under such a limit can be the slowest to try: on the engine fuzzer's seed-2 design a
    // 2.99 mm round ran 834 s before it failed, where bisection's 1.5 mm took 2 s.
    let lead = |estimate: f64, refused: f64| {
        (estimate < 0.99 * refused).then(|| (estimate / q * (1.0 + 1e-12)).floor() as u64)
    };
    let mut next_hint = hint.and_then(|e| lead(e, size));
    // Steps up from `lo` while climbing from a built estimate.
    let mut climb: Option<u64> = None;
    // Share the budget between exploration and refinement. Reserve enough calls to bisect the
    // remaining grid even when an estimate fails without narrowing it.
    let (mut led, mut tried) = (0, 0);
    let mut failed_hint = false;
    let last = u32::try_from(budget.saturating_sub(1)).unwrap_or(u32::MAX);
    while hi - lo > 1 && tried < budget {
        let cap =
            2u64.saturating_pow(last.saturating_sub(u32::try_from(tried).unwrap_or(u32::MAX)));
        let guided = if led < 6 && hi - lo <= cap && (best.is_some() || !failed_hint) {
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
        let (n, from_hint) = if let Some(g) = guided {
            led += 1;
            g
        } else {
            let n = if best.is_some() || tried == 0 {
                lo + (hi - lo) / 2
            } else {
                // floor(hi / sqrt(2)) places a probe between each pair of halving
                // levels using exact integer arithmetic. Either outcome leaves at
                // most `cap` grid intervals for the remaining calls to bisect.
                (hi.saturating_mul(hi) / 2).isqrt().min(cap)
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
                lo = n;
                best = Some(b);
                // Estimates below the working band failed without narrowing exploration.
                // Only refusals above this validated success bound its upward refinement.
                hi = attempted
                    .range(n.saturating_add(1)..)
                    .next()
                    .copied()
                    .unwrap_or(hi)
                    .min(hi);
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
                    FitRefusal::Stop => return Err(e),
                };
                // The initial midpoint can fail below a working band. Keep the upper
                // interval for exploration, as with an unvalidated estimate. Its width
                // fits in 14 bits, within the remaining calls' initial cap of 2^21.
                if best.is_some() || (!from_hint && tried > 1) {
                    hi = n;
                } else if from_hint {
                    // A failed estimate is not evidence for another estimate chain.
                    // Resume exploring the grid until there is a validated bracket.
                    failed_hint = true;
                }
                climb = None;
                if let Some(named) = named {
                    next_hint = named.and_then(|est| lead(est, n as f64 * q));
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
