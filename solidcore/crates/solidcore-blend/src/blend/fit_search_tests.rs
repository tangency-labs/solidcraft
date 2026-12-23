//! Tests of [`super::candidate_under`] (SolidCraft #27832).

use super::{candidate_under, fit_step, largest_with_room};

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
