//! Tests of [`super::candidate_under`] (SolidCraft #27832) and [`super::largest_that_serves`]
//! (SolidCraft #38667).

use super::{
    candidate_under, fit_step, largest_that_serves, FitRefusal, FitSearch, FIT_CANDIDATES,
};

/// The size a refusal builds to name the size a search for the largest ends on: the search's
/// step next under the bound, where that is past the estimate and under the size asked.
#[test]
fn the_candidate_under_a_bound_is_the_search_s_size_next_below_it() {
    // a round asked at 2 is searched in steps of 0.001: under 1.004347 (the issue's bound, its
    // estimate 0.01 less), 1.004
    let q = fit_step(2.0);
    assert_eq!(candidate_under(1.004347, 2.0, 0.994347), Some(1004.0 * q));
    // a bound that is itself a step, exactly or within rounding: the step before it
    assert_eq!(candidate_under(3.0, 3.5, 2.99), Some(2999.0 * q));
    assert_eq!(
        candidate_under(3.000_000_000_000_000_4, 3.01, 2.99),
        Some(2999.0 * q)
    );
    // a round asked at 85 is searched in steps of 0.01: 24.99 under 25 is the estimate itself
    // (within rounding), so not a second size to build
    assert_eq!(candidate_under(25.0, 85.355_339, 24.99), None);
    // not under the size asked; within a step of 0; not a size
    assert_eq!(candidate_under(5.0, 2.0, 1.0), None);
    assert_eq!(candidate_under(0.0005, 2.0, 0.0), None);
    assert_eq!(candidate_under(f64::NAN, 2.0, 0.0), None);
    assert_eq!(candidate_under(1.0, 0.0, 0.0), None);
}

/// A search asked for 6.492724380912335 (steps of 0.001), led by an estimate of 2.154, whose sizes
/// build up to `builds` steps and serve where `serves` says; and how many bodies it asked.
fn search_serving(
    builds: u64,
    serves: impl Fn(u64) -> bool,
    budget: usize,
) -> (FitSearch<u64, ()>, usize) {
    let asked = 6.492_724_380_912_335;
    let q = fit_step(asked);
    let steps = |r: f64| (r / q).round() as u64;
    let bodies = std::cell::Cell::new(0);
    let search = largest_that_serves(
        asked,
        Some(2.154),
        budget,
        |r| {
            let n = steps(r);
            if n <= builds {
                Ok(n)
            } else {
                Err(())
            }
        },
        |(): &()| FitRefusal::TooLarge { named: None },
        |n| {
            bodies.set(bodies.get() + 1);
            Ok(serves(*n))
        },
    )
    .unwrap();
    (search, bodies.get())
}

/// The largest size builds but does not serve (its body can't be measured): it failed, and the
/// search goes on to a smaller one that does. Sizes build up to 2.164 (2164 steps) and serve up to
/// 2.157: down from 2164 by 1, 2 and 4 are 2163, 2161 and 2157, which serves; between it and
/// 2161, 2159 and 2158 don't. That is five blends more, and six bodies asked with the first.
#[test]
fn a_size_that_builds_but_does_not_serve_gives_way_to_a_smaller_one() {
    let q = fit_step(6.492_724_380_912_335);
    let (plain, asked_once) = search_serving(2164, |_| true, FIT_CANDIDATES);
    assert_eq!(plain.found, Some((2164.0 * q, 2164)));
    // where the largest serves, it alone is asked, and nothing more is built
    assert_eq!(asked_once, 1);
    let (search, asked) = search_serving(2164, |n| n <= 2157, FIT_CANDIDATES);
    assert_eq!(search.found, Some((2157.0 * q, 2157)));
    assert!(search.smallest_refused.is_none());
    assert_eq!((search.tried, asked), (plain.tried + 5, 6));
    // only the largest fails: the next one down
    let (search, asked) = search_serving(2164, |n| n != 2164, FIT_CANDIDATES);
    assert_eq!(search.found, Some((2163.0 * q, 2163)));
    assert_eq!((search.tried, asked), (plain.tried + 1, 2));
}

/// Where no size serves, or no blend is left to look for one, the largest that builds is found
/// as before, within the budget.
#[test]
fn where_no_size_serves_the_largest_that_builds_is_kept() {
    let q = fit_step(6.492_724_380_912_335);
    let (search, _) = search_serving(2164, |_| false, FIT_CANDIDATES);
    assert_eq!(search.found, Some((2164.0 * q, 2164)));
    assert!(search.tried <= FIT_CANDIDATES, "{}", search.tried);
    // twelve blends are too few to follow the estimate on this grid, and reach 2164 by
    // bisection with the last of them
    let (search, asked) = search_serving(2164, |n| n <= 2157, 12);
    assert_eq!(search.found, Some((2164.0 * q, 2164)));
    assert_eq!((search.tried, asked), (12, 1));
}
