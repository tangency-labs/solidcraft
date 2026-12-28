//! Tests of [`super::candidate_under`] (SolidCraft #27832), of the search from a size a refusal names
//! ([`super::largest_that_fits`]) and of the search started at an estimate
//! ([`super::largest_that_fits_near`], solidcraft#38239).

use std::cell::RefCell;

use super::{
    candidate_under, fit_step, largest_that_fits, largest_that_fits_near, sizes_ahead, FitRefusal,
    FIT_CANDIDATES,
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

/// The search for the largest size under `asked` from `hint`, of a blend that builds at the sizes n
/// (in steps of the grid) `builds` says and is refused naming no size at others: the size found, and
/// the sizes tried in order.
fn search_hinted(
    asked: f64,
    hint: Option<f64>,
    builds: impl Fn(u64) -> bool,
) -> (Option<u64>, Vec<u64>) {
    let q = fit_step(asked);
    let tried = RefCell::new(Vec::new());
    let blend = |d: f64| {
        let n = (d / q).round() as u64;
        tried.borrow_mut().push(n);
        builds(n).then_some(n).ok_or(())
    };
    let too_large = |&(): &()| FitRefusal::TooLarge { named: None };
    let search = largest_that_fits(asked, hint, FIT_CANDIDATES, blend, too_large).unwrap();
    assert_eq!(search.tried, tried.borrow().len());
    (search.found.map(|(_, n)| n), tried.into_inner())
}

/// The foot of a boss 30 across and 55 high on a disc 100 across: a round builds up to 35, where it
/// reaches the disc's rim, and again from 35.31 to 60.71, held by the rim. A refusal names the size
/// under one of the two limits. Asked just past a limit, the search goes to the size named once half
/// the size asked has built, where halving on took 12 or 13 blends. The search ends on the largest
/// of the band the size named lies in: 70 gives 60.71 where the refusal names that, and gave 35
/// while it named 34.99.
#[test]
fn a_size_named_just_under_the_one_asked_is_tried_once_a_size_builds() {
    let builds = |n: u64| n <= 3500 || (3531..=6071).contains(&n);
    for (asked, named, found, sizes) in [
        (35.1, 34.99, 3500, &[1755, 3499, 3500, 3502, 3501][..]),
        (61.0, 60.71, 6071, &[3050, 6071, 6072][..]),
        (64.0, 60.71, 6071, &[6071, 6072][..]),
        (70.0, 60.71, 6071, &[6071, 6072][..]),
        (70.0, 34.99, 3500, &[3499, 3500, 3502, 3501][..]),
    ] {
        let search = search_hinted(asked, Some(named), builds);
        assert_eq!(search, (Some(found), sizes.to_vec()), "asked {asked}");
    }
}

/// A size named just under the one asked decides nothing: where it does not build it costs a blend
/// or two and the size found is the same, and where half the size asked does not build it is never
/// tried.
#[test]
fn a_size_named_just_under_the_one_asked_that_does_not_build_changes_no_answer() {
    let (plain, without) = search_hinted(35.1, None, |n| n <= 3400);
    let (found, tried) = search_hinted(35.1, Some(34.99), |n| n <= 3400);
    assert_eq!((plain, found), (Some(3400), Some(3400)));
    assert_eq!((without.len(), tried.len()), (11, 13), "{tried:?}");
    let small = |n: u64| n <= 1000;
    let plain = search_hinted(35.1, None, small);
    assert_eq!(plain.0, Some(1000));
    assert_eq!(search_hinted(35.1, Some(34.99), small), plain);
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

/// The sizes tried ahead of a search begin with the one it asks for next, whatever it knows, and
/// have an end where it has: taken in any order, they give the search all it asks for alone, in few
/// rounds, also where building is not monotone in the size and where refusals name sizes.
#[test]
#[allow(clippy::type_complexity)] // what builds, the size refusals name, the size near
fn the_sizes_ahead_of_a_search_are_the_search_s_own() {
    let cases: [(&dyn Fn(f64) -> bool, Option<f64>, Option<f64>); 5] = [
        (&|d| d < 1.1205, None, None),
        (&|d| d < 1.1205, Some(1.1107), None),
        (&|d| d < 1.1205, None, Some(1.1235)),
        // refused at 1.0, the first size asked for, and built at 1.414, the second
        (&|d| (1.40..1.45).contains(&d) || d < 0.01, None, None),
        (&|_| false, None, Some(1.5)),
    ];
    for (builds, names, near) in cases {
        let outcome = |d: f64| {
            let named = names.filter(|n| *n < d);
            (!builds(d)).then_some(FitRefusal::TooLarge { named })
        };
        let search = |one: &dyn Fn(f64) -> Result<(), FitRefusal>| {
            let made = match near {
                Some(_) => largest_that_fits_near(2.0, near, FIT_CANDIDATES, one, |r| *r),
                None => largest_that_fits(2.0, None, FIT_CANDIDATES, one, |r| *r),
            };
            made.ok().map(|s| (s.found.map(|f| f.0.to_bits()), s.tried))
        };
        let order = RefCell::new(Vec::new());
        let alone = search(&|d| {
            order.borrow_mut().push(d.to_bits());
            outcome(d).map_or(Ok(()), Err)
        });
        // a round tries six sizes at once and learns of the last first
        let (mut tried, mut rounds) = (Vec::new(), 0);
        loop {
            let ahead = sizes_ahead(|one| _ = search(one), &tried, 6);
            assert!(ahead.len() <= 6);
            let known = |d: &u64| tried.iter().any(|(n, _): &(f64, _)| n.to_bits() == *d);
            let next = order.borrow().iter().copied().find(|d| !known(d));
            assert_eq!(ahead.first().map(|d| d.to_bits()), next);
            if ahead.is_empty() {
                break;
            }
            tried.extend(ahead.into_iter().rev().map(|d| (d, outcome(d))));
            rounds += 1;
        }
        let beside = search(&|d| {
            let made = tried.iter().find(|(n, _)| n.to_bits() == d.to_bits());
            made.and_then(|(_, refusal)| *refusal).map_or(Ok(()), Err)
        });
        assert_eq!(beside, alone);
        // each round settles the next size at least, and of a search by halves two
        let sizes = order.borrow().len();
        assert!(rounds <= sizes, "{rounds} rounds");
        if names.is_none() && near.is_none() && builds(1.0) {
            assert!(2 * rounds <= sizes + 1, "{rounds} rounds");
        }
    }
}

/// A search that builds nothing is settled in few rounds of sizes tried ahead: once four are
/// refused, the sizes ahead are those it asks for if the rest are refused too (nine rounds else).
#[test]
fn a_search_that_builds_nothing_is_tried_ahead_along_its_refusals() {
    let search = |one: &dyn Fn(f64) -> Result<(), FitRefusal>| {
        let _ = largest_that_fits(2.0, None, FIT_CANDIDATES, one, |r| *r);
    };
    let (mut tried, mut rounds) = (Vec::new(), 0);
    loop {
        let ahead = sizes_ahead(search, &tried, 6);
        if ahead.is_empty() {
            break;
        }
        tried.extend(ahead.into_iter().map(|d| (d, Some(FitRefusal::Failed))));
        rounds += 1;
    }
    assert!(rounds <= 5, "{rounds} rounds");
}
