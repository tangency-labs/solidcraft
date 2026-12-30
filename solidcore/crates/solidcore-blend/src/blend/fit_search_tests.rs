//! Tests of [`super::candidate_under`] (SolidCraft #27832), of the sizes [`super::largest_that_fits`]
//! tries past one that failed (#38284), and of the search started at an estimate
//! ([`super::largest_that_fits_near`], solidcraft#38239).

use std::cell::RefCell;

use super::{
    candidate_under, fit_step, largest_that_fits, largest_that_fits_beside, largest_that_fits_near,
    FitRefusal, FIT_CANDIDATES,
};
use super::{largest_that_serves, largest_that_serves_beside, FitSearch};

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
/// its grid step, where the refusal of `asked` named `named`, the faces beside each edge are
/// `widths` wide and `judge` says how the blend at each grid index fails.
fn searched(
    asked: f64,
    named: Option<f64>,
    widths: &[[f64; 2]],
    judge: impl Fn(u64) -> Option<FitRefusal>,
) -> (Option<u64>, Vec<u64>) {
    let index = |size: f64| (size / fit_step(asked)).round() as u64;
    let tried = RefCell::new(Vec::new());
    let search = largest_that_fits_beside(
        asked,
        named,
        FIT_CANDIDATES,
        || widths.to_vec(),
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
/// size asked, the one named, the strip's height and width, the band, the largest that builds).
/// Before, the search settled under the band: 5.19, 2.197 and 6.59 mm.
#[test]
fn sizes_that_fail_between_sizes_that_build_do_not_end_the_search() {
    for (asked, named, faces, band, largest) in [
        (16.8737, 5.17, [5.18, 6.548], 520..=520, 651),
        (6.1489, 2.184, [2.186, 3.285], 2198..=2200, 3281),
        (23.6217, 6.57, [6.58, 8.93], 660..=660, 889),
    ] {
        let (found, tried) = searched(asked, Some(named), &[faces], |n| {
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
    let (found, tried) = searched(4.3456, None, &[[8.035, 3.621]], |n| match n {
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
/// came to it, and at most three under one that failed, where larger ones fail or are too large
/// too: a little past it, half way there, and the strip's width. 5.19 is the largest that builds
/// and the size asked named 5.17 each time.
#[test]
fn only_a_size_that_failed_is_tried_past_and_three_times_at_most() {
    let too_large = FitRefusal::TooLarge { named: None };
    let after = |past: [FitRefusal; 2]| {
        let [at_520, larger] = past;
        searched(16.8737, Some(5.17), &[[5.18, 6.548]], |n| match n {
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
        with(&[528, 654])
    );
    assert_eq!(
        after([FitRefusal::Failed, too_large]),
        with(&[528, 524, 654])
    );
}

/// A wide band of sizes that fail or are too large, before sizes that build again. A strip 4.813
/// wide and 8.172 high that ends in a lower round boss, asked at 11.8023 mm, as measured: up to
/// 4.83 builds, 4.84 to 4.86 fail, 4.87 to 5.29 are too large with no size named, and 5.3 to 8.19
/// build. The last size tried past the failure is the strip's height, the wider of the two faces,
/// and it builds.
#[test]
fn the_width_of_the_wider_face_is_tried_past_a_wide_band_that_fails() {
    let too_large = |named| Some(FitRefusal::TooLarge { named });
    let (found, tried) = searched(11.8023, Some(4.81), &[[4.813, 8.172]], |n| match n {
        ..=483 | 530..=819 => None,
        484..=486 => Some(FitRefusal::Failed),
        487..=529 => too_large(None),
        _ => too_large(Some(4.81)),
    });
    assert_eq!(found, Some(817), "{tried:?}");
    assert!(tried.len() <= 8, "{tried:?}");
}

/// #36093 review: past a size that failed, the search goes no further than the narrowest face
/// still wider than it. A block 9.946 wide and 16.752 high with a pocket beside the edge: its
/// round fails where it meets the pocket (3.53 to 3.56 mm) and builds at every size past that, up
/// to those that leave nothing of the block. The search went on to the last of these, 0.01 mm
/// under the size asked. Two edges end at the narrower of their faces, a face already crossed ends
/// nothing, and past both faces, or where no width is known, nothing is tried: the size found is
/// the one under the failure, after the four blends it took to come there.
#[test]
fn a_search_past_a_failure_ends_at_the_face_the_blend_rolls_on() {
    let of = |widths: &[[f64; 2]]| {
        searched(45.1394, Some(3.51), widths, |n| {
            (353..=356).contains(&n).then_some(FitRefusal::Failed)
        })
    };
    let (block, tried) = of(&[[9.946, 16.752]]);
    assert_eq!(block, Some(994), "{tried:?}");
    assert!(tried.iter().all(|n| *n <= 994), "{tried:?}");
    assert_eq!(of(&[[16.752, 9.946], [7.25, 30.0]]).0, Some(725));
    assert_eq!(of(&[[3.4, 9.946]]).0, Some(994));
    for none in [&[][..], &[[3.4, 3.5]], &[[9.946, 16.752], [3.4, 3.5]]] {
        let (found, tried) = of(none);
        assert_eq!((found, tried), (Some(352), vec![351, 352, 354, 353]));
    }
}

/// #36093 review: a size a refusal named and the search never tried is tried before it settles.
/// Two rounds along the sides of a strip 17.7 wide, asked at 52.045 mm, as measured: 5.89 builds,
/// then only 8.85, where they meet in the middle. The sizes between name 5.8902, those above
/// 8.85, and from 20 mm on the strip's width, which the search tries first and which fails, so it
/// follows no name until it has built 4.59 mm; by then the last name is 5.8902, where it settled.
/// Where the strip's faces are narrower than the size named, it still does.
#[test]
fn a_size_named_by_a_refusal_is_tried_before_the_search_settles_under_it() {
    let on = |widths: [f64; 2]| {
        searched(52.045, Some(17.7), &[widths; 2], |n| {
            let named = match n {
                ..=589 | 885 => return None,
                590..=884 => 5.8902,
                886..=1770 => 8.85,
                1771..=1999 => return Some(FitRefusal::Failed),
                _ => 17.7,
            };
            Some(FitRefusal::TooLarge { named: Some(named) })
        })
    };
    let (found, tried) = on([17.7, 19.634]);
    assert_eq!(found, Some(885), "{tried:?}");
    assert!(tried.len() <= 14, "{tried:?}");
    let (found, narrow) = on([8.0, 19.634]);
    assert_eq!(found, Some(589), "{narrow:?}");
    assert!(!narrow.contains(&885), "{narrow:?}");
}

/// #36093 review: a size at which the blend stays on its faces does not lead the search away from
/// larger ones that build past them. A box 36.153 x 8.108 x 12.626 whose end a leaning cylinder cuts,
/// its top edge asked at 15.417 mm, as measured: up to 0.29 builds, 0.3 to 1.53 fails, 1.54 to 3.68
/// builds, and every refusal tells of 0.29. Taken for an estimate of the largest, as it was, that size
/// ends the search. Where nothing larger builds it is found, in no more blends than by a search that
/// is not told of it, also where the first sizes tried near it are not it.
#[test]
fn a_size_that_stays_on_its_faces_does_not_lead_the_search_from_larger_ones() {
    let on = |told: fn(f64) -> FitRefusal, larger: std::ops::RangeInclusive<u64>| {
        searched(15.417, None, &[[8.108, 12.626]], move |n| {
            (n > 29 && !larger.contains(&n)).then(|| told(0.29))
        })
    };
    let stays = |stays_at| FitRefusal::PastItsFaces { stays_at };
    let largest = |size| FitRefusal::TooLarge { named: Some(size) };
    let (found, tried) = on(stays, 154..=368);
    assert_eq!(found, Some(368), "{tried:?}");
    let (led, _) = on(largest, 154..=368);
    assert_eq!(led, Some(29), "the size that led the search");
    // nothing larger builds
    let (found, told) = on(stays, 0..=0);
    assert_eq!(found, Some(29), "{told:?}");
    let (found, untold) = on(|_| FitRefusal::Failed, 0..=0);
    assert_eq!(found, Some(29), "{untold:?}");
    assert!(told.len() <= untold.len(), "{told:?} vs {untold:?}");
}

/// A size told to stay on its faces that does not build after all takes nothing from the search: the
/// sizes under it are tried as if it had not been told, after one blend more. 4.2 of 10 mm is told and fails, 3.4 to 3.9 builds.
#[test]
fn a_size_told_to_stay_on_its_faces_that_fails_costs_one_blend() {
    let on = |refused: FitRefusal| {
        searched(10.0, None, &[], |n| {
            (!(340..=390).contains(&n)).then_some(refused)
        })
    };
    let (found, told) = on(FitRefusal::PastItsFaces { stays_at: 4.2 });
    let (plain, untold) = on(FitRefusal::Failed);
    assert_eq!(found, Some(390), "{told:?}");
    assert_eq!(plain, found, "{untold:?}");
    assert!(told.contains(&420), "{told:?}");
    assert!(told.len() <= untold.len() + 1, "{told:?} vs {untold:?}");
}

/// #36093 review: a size told to stay on its faces is tried before any smaller one however close it is
/// to the size refused. A blend asked at 10 mm that builds only from 4.97 to 4.98 is refused at 5 mm,
/// which tells of 4.98: 0.4% under it, where an estimate leads no search. It was dropped as one, and
/// the search went on below without having tried it.
#[test]
fn a_size_that_stays_on_its_faces_just_under_the_one_refused_is_tried() {
    let on = |refused: fn(u64) -> FitRefusal| {
        searched(10.0, None, &[], move |n| {
            (!(497..=498).contains(&n)).then(|| refused(n))
        })
    };
    let (found, tried) = on(|n| match n {
        500 => FitRefusal::PastItsFaces { stays_at: 4.98 },
        _ => FitRefusal::Failed,
    });
    assert_eq!(found, Some(498), "{tried:?}");
    let before = tried.iter().take_while(|n| **n != 498);
    assert!(before.clone().all(|n| *n > 498), "{tried:?}");
    // no size below the refused one: nothing is added
    let (_, told) = on(|_| FitRefusal::PastItsFaces { stays_at: f64::NAN });
    let (_, untold) = on(|_| FitRefusal::Failed);
    assert_eq!(told, untold);
}

/// #36093 review: such a size is tried before a smaller estimate too. A blend asked at 10 mm that
/// builds up to 1 mm and at 4.98 is refused at 5 mm, which tells of 4.98, and at every other size
/// with an estimate of 1 mm. The estimate was followed first, and nothing of 4.98 was tried after it.
#[test]
fn a_size_that_stays_on_its_faces_is_tried_before_a_smaller_estimate() {
    let on = |told: f64| {
        searched(10.0, None, &[], move |n| {
            let refused = match n {
                500 => FitRefusal::PastItsFaces { stays_at: told },
                _ => FitRefusal::TooLarge { named: Some(1.0) },
            };
            (n > 100 && n != 498).then_some(refused)
        })
    };
    let (found, tried) = on(4.98);
    assert_eq!(found, Some(498), "{tried:?}");
    // the estimate still leads where nothing larger is told
    let (found, tried) = on(f64::NAN);
    assert_eq!(found, Some(100), "{tried:?}");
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

/// The size found for a blend asked at 10 mm (steps of 0.01) that tells of 5.19 mm, between faces
/// `width` wide: it fails at the sizes in `fails` and builds at all others; and how many were tried.
fn search_serving_beside(
    width: f64,
    fails: &[std::ops::RangeInclusive<u64>],
    serves: impl Fn(u64) -> bool,
    budget: usize,
) -> (Option<u64>, usize) {
    let q = fit_step(10.0);
    let search = largest_that_serves_beside(
        10.0,
        Some(5.19),
        budget,
        || vec![[width, width]],
        |r| {
            let n = (r / q).round() as u64;
            if fails.iter().any(|band| band.contains(&n)) {
                Err(())
            } else {
                Ok(n)
            }
        },
        |(): &()| FitRefusal::Failed,
        |n| Ok(serves(*n)),
    )
    .unwrap();
    (search.found.map(|(_, n)| n), search.tried)
}

/// Both rules in one search. 5.2 to 5.24 mm fails, and the sizes past it build up to the width of the
/// faces, 9 mm, but none of them serves; 5.19 does, where the search settles without the sizes past
/// it. It ends there too, with blends to spare and where the sizes past the band use up all eleven.
#[test]
fn sizes_past_a_failure_that_do_not_serve_give_way_to_the_one_before_it() {
    let serves = |n| n <= 519;
    let band = &(520..=524);
    let bands = std::slice::from_ref(band);
    let past = |budget| search_serving_beside(9.0, bands, serves, budget);
    // no face wider than the size refused: nothing is tried past it
    let (plain, tried) = search_serving_beside(1.0, bands, serves, FIT_CANDIDATES);
    assert_eq!((plain, tried), (Some(519), 2));
    let (found, tried) = past(FIT_CANDIDATES);
    assert_eq!(found, plain, "{tried} tried");
    assert_eq!(past(11), (plain, 11));
    // where the sizes past the band serve, the largest of them is found
    let (found, _) = search_serving_beside(9.0, bands, |_| true, FIT_CANDIDATES);
    assert_eq!(found, Some(900));
}

/// The same past two bands, 5.2 to 5.24 and 5.6 to 5.64 mm: the search settled at 5.19, then at 5.59,
/// and the larger of the two that serves is found.
#[test]
fn past_two_failures_the_larger_size_before_one_that_serves_is_found() {
    for largest in [519, 559] {
        let (found, tried) = search_serving_beside(
            6.0,
            &[520..=524, 560..=564],
            |n| n <= largest,
            FIT_CANDIDATES,
        );
        assert_eq!(found, Some(largest), "{tried} tried");
    }
}
