//! Tests of [`super::candidate_under`] (SolidCraft #27832) and of the search started at an estimate
//! ([`super::largest_that_fits_near`], solidcraft#38239).

use std::cell::RefCell;

use super::largest_with_room;
use super::{
    candidate_under, fit_step, largest_that_fits, largest_that_fits_near, FitRefusal,
    FIT_CANDIDATES,
};
use super::{largest_that_serves, FitSearch};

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

/// Where a fifth less than the size refused is no more than the size known to fit, the sizes
/// between are still looked through.
#[test]
fn the_room_just_over_what_fits_is_found() {
    for past in [7.5, 8.5, 9.48] {
        let room = |r: f64| r < 9.5;
        let found = largest_with_room(10.0, past, room, room).unwrap();
        assert!((found - 9.49).abs() < 1e-9, "{past}: {found}");
    }
    assert_eq!(
        largest_with_room(10.0, 9.495, |r| r < 9.5, |r| r < 9.5),
        None
    );
}

/// Room over a band alone, none under it, is found where every step passes it by.
#[test]
fn a_band_of_room_between_two_steps_is_found() {
    for (low, high) in [(2.9, 3.1), (2.86, 2.95), (3.25, 3.5)] {
        let room = |r: f64| r >= low && r < high;
        let found = largest_with_room(4.0, 2.85, room, room).unwrap();
        assert!(
            found < high && found > high - 0.0021,
            "{low}..{high}: {found}"
        );
    }
    let mut looks = 0;
    let none = |_: f64| {
        looks += 1;
        false
    };
    assert_eq!(largest_with_room(4.0, 2.85, none, |_| false), None);
    assert!(looks < 40, "{looks}");
}

/// The largest size found under `size` by a blend that builds where `builds` says, started at
/// `near`, and the sizes tried, in steps of the search's grid.
fn search_near(
    size: f64,
    near: Option<f64>,
    builds: impl Fn(u64) -> bool,
) -> (Option<u64>, Vec<u64>) {
    let q = fit_step(size);
    let tried = RefCell::new(Vec::new());
    let blend = |d: f64| {
        let n = (d / q).round() as u64;
        tried.borrow_mut().push(n);
        if builds(n) {
            Ok(n)
        } else {
            Err(())
        }
    };
    let made = largest_that_fits_near(size, near, FIT_CANDIDATES, blend, |&()| FitRefusal::Failed);
    let search = made.unwrap();
    assert_eq!(search.tried, tried.borrow().len());
    let found = search.found.map(|(d, n)| {
        assert_eq!(d, n as f64 * q);
        n
    });
    (found, tried.into_inner())
}

/// The search of solidcraft#38239: a chamfer of 5 on a bored ball's rims, whose faces leave room for
/// `sqrt(625 - 23^2) / 2 = 4.89897...` and whose largest that builds is 4.896, in steps of 0.001.
/// Started there it tries 4.898, 4.896 and 4.897; halving the grid from 0 to 5 takes 12 blends to
/// the same size.
#[test]
fn a_search_started_at_a_good_estimate_ends_on_the_same_size_in_three_blends() {
    let builds = |n| n <= 4896;
    let (found, tried) = search_near(5.0, Some(4.898_979_485_566_356), builds);
    assert_eq!((found, tried), (Some(4896), vec![4898, 4896, 4897]));
    let (found, tried) = search_near(5.0, None, builds);
    assert_eq!(found, Some(4896));
    assert!(tried.len() >= 12, "{tried:?}");
}

/// An estimate decides nothing but where the search starts: whatever it is, the size found is the one
/// the search finds without it.
#[test]
fn a_search_started_at_a_wrong_estimate_ends_on_the_same_size() {
    for largest in [0, 1, 7, 2500, 4763, 4896, 4999] {
        let builds = |n| n <= largest && n > 0;
        let (plain, _) = search_near(5.0, None, builds);
        assert_eq!(plain, (largest > 0).then_some(largest));
        for near in [
            0.0005,
            0.0015,
            0.0085,
            1.0,
            2.5,
            4.763,
            4.77,
            4.8,
            4.899,
            4.9999,
            5.0,
            7.0,
            f64::NAN,
        ] {
            let (found, tried) = search_near(5.0, Some(near), builds);
            assert_eq!(found, plain, "{largest} from {near}: {tried:?}");
            // four refused near the estimate, or five built up from it, and then the grid by halves
            // (up to 14) or the whole search (up to its own 22)
            assert!(tried.len() <= FIT_CANDIDATES + 4, "{near}: {tried:?}");
        }
    }
}

/// Where nothing builds, the smallest size tried and its refusal are the search's without an
/// estimate; a candidate that is no matter of size stops it.
#[test]
fn a_search_started_at_an_estimate_keeps_the_refusals_of_one_without() {
    let refused = |near| {
        let blend = |d: f64| Err::<(), f64>(d);
        let made = largest_that_fits_near(5.0, near, FIT_CANDIDATES, blend, |_| FitRefusal::Failed);
        made.unwrap().smallest_refused
    };
    let blend = |d: f64| Err::<(), f64>(d);
    let plain = largest_that_fits(5.0, None, FIT_CANDIDATES, blend, |_| FitRefusal::Failed);
    let plain = plain.unwrap().smallest_refused;
    assert!(plain.is_some());
    assert_eq!(refused(None), plain);
    assert_eq!(refused(Some(4.899)), plain);
    let stopped = largest_that_fits_near(5.0, Some(4.899), FIT_CANDIDATES, blend, |_| {
        FitRefusal::Stop
    });
    assert_eq!(stopped.err(), Some(4898.0 * fit_step(5.0)));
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
