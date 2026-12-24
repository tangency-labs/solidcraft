//! Tests of [`super::candidate_under`] (SolidCraft #27832).
//! Then those of the sizes [`super::largest_that_fits`] tries past one that failed (#38284).

use super::{candidate_under, fit_step};
use super::{largest_that_fits, FitRefusal, FIT_CANDIDATES};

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

/// What a search for the largest size under `asked` finds and the sizes it tries, in units of
/// its grid step, where the refusal of `asked` named `named` and `judge` says how the blend at
/// each grid index fails.
fn searched(
    asked: f64,
    named: Option<f64>,
    judge: impl Fn(u64) -> Option<FitRefusal>,
) -> (Option<u64>, Vec<u64>) {
    let index = |size: f64| (size / fit_step(asked)).round() as u64;
    let tried = std::cell::RefCell::new(Vec::new());
    let search = largest_that_fits(
        asked,
        named,
        FIT_CANDIDATES,
        |size| {
            tried.borrow_mut().push(index(size));
            judge(index(size)).map_or(Ok(()), Err)
        },
        |refusal| *refusal,
    )
    .unwrap();
    assert_eq!(search.tried, tried.borrow().len());
    (
        search.found.map(|(size, ())| index(size)),
        tried.into_inner(),
    )
}

/// (#38284) A band of sizes that fail as an operation between sizes that build does not end the
/// search: a round of a strip's top edge fails its check a hair past the strip's height, which
/// the refusal names, and builds again up to the strip's width. Three strips as measured (the
/// size asked, the one named, the band, the largest that builds). Before, the search settled
/// under the band: 5.19, 2.197 and 6.59 mm.
#[test]
fn sizes_that_fail_between_sizes_that_build_do_not_end_the_search() {
    for (asked, named, band, largest) in [
        (16.8737, 5.17, 520..=520, 651),
        (6.1489, 2.184, 2198..=2200, 3281),
        (23.6217, 6.57, 660..=660, 889),
    ] {
        let (found, tried) = searched(asked, Some(named), |n| {
            if n > largest {
                let named = Some(named);
                Some(FitRefusal::TooLarge { named })
            } else {
                band.contains(&n).then_some(FitRefusal::Failed)
            }
        });
        assert_eq!(found, Some(largest), "{asked}: {tried:?}");
        assert!(tried.len() <= FIT_CANDIDATES, "{asked}: {tried:?}");
    }
}

/// (#38284) The same where a size refused as too large lies close above the failure: the size
/// half way between them is tried. The issue's second strip, asked at 4.3456 mm: 3.605 fails,
/// 3.608 is the largest that builds, and the refusals name 3.611. Before, the search met 3.605
/// half way from 3.600 to 3.611 and settled at 3.604.
#[test]
fn the_sizes_between_a_failure_and_one_too_large_close_above_it_are_found() {
    let (found, tried) = searched(4.3456, None, |n| match n {
        3605 => Some(FitRefusal::Failed),
        3609.. => Some(FitRefusal::TooLarge { named: Some(3.611) }),
        _ => None,
    });
    assert!(
        tried.contains(&3605),
        "the size that fails is met: {tried:?}"
    );
    assert_eq!(found, Some(3608), "{tried:?}");
}

/// What the tries past a failure cost: none under a size refused as too large, however the search
/// came to it, and at most two under one that failed, where larger ones fail or are too large
/// too. 5.19 is the largest that builds and the size asked named 5.17 each time.
#[test]
fn only_a_size_that_failed_is_tried_past_and_twice_at_most() {
    let too_large = FitRefusal::TooLarge { named: None };
    let after = |past: [FitRefusal; 2]| {
        let [at_520, larger] = past;
        searched(16.8737, Some(5.17), |n| match n {
            ..=519 => None,
            520 => Some(at_520),
            _ => Some(larger),
        })
    };
    let settled = [517, 518, 520, 519];
    let with = |more: &[u64]| (Some(519), [&settled[..], more].concat());
    assert_eq!(after([too_large, too_large]), with(&[]));
    assert_eq!(after([too_large, FitRefusal::Failed]), with(&[]));
    assert_eq!(
        after([FitRefusal::Failed, FitRefusal::Failed]),
        with(&[528])
    );
    assert_eq!(after([FitRefusal::Failed, too_large]), with(&[528, 524]));
}
