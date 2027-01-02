//! Parallel key size tests. The rows are checked against each other by what a key and its two slots must
//! be: one size after the next with no gap, each slot deeper than none, and the two depths adding up to the
//! key's height plus the play the standard leaves over the key's back, which is the same for every size in a
//! group. A row typed wrong breaks one of them.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;

/// Whether `a` and `b` are the same number of millimetres, as typed in the table.
fn same(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9
}

#[test]
fn the_sizes_run_from_6_to_500_mm_with_no_gap_and_widen_with_the_shaft() {
    let all = key_sizes();
    assert_eq!(all.len(), 26);
    assert!(same(all[0].over, 6.0) && same(all[all.len() - 1].up_to, 500.0));
    for pair in all.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        assert!(same(a.up_to, b.over), "{} ends at {}, {} starts over {}", a.name, a.up_to, b.name, b.over);
        assert!(b.width > a.width, "{} is not wider than {}", b.name, a.name);
        assert!(b.height >= a.height && b.shaft_depth >= a.shaft_depth, "{} after {}", b.name, a.name);
    }
    for k in all {
        assert!(k.over < k.up_to, "{}", k.name);
        assert_eq!(k.name, format!("{}x{}", k.width, k.height), "a size is called by its width and height");
        assert!(k.shaft_depth > 0.0 && k.hub_depth > k.hub_depth_interference && k.hub_depth_interference > 0.0, "{}", k.name);
        assert!(k.shaft_depth < k.height && k.hub_depth < k.height, "{}: each slot holds part of the key", k.name);
        assert!(k.width < k.over, "{}: the key is narrower than the smallest shaft it is for", k.name);
        assert!(2.0 * k.shaft_depth < k.over, "{}: the keyseat is less deep than the smallest shaft's radius", k.name);
        let (least, most) = k.root_radius;
        assert!(least > 0.0 && least < most, "{}: the root radius", k.name);
    }
}

/// The keyseat and the keyway together are deeper than the key is high by the play over its back: 0.2 mm for
/// keys up to 3 mm wide, 0.3 mm from 4 to 16 mm, 0.4 mm from 18 to 90 mm and 0.5 mm for the 100 mm key.
#[test]
fn the_two_slots_leave_the_play_of_their_group_over_the_keys_back() {
    for k in key_sizes() {
        let play = match k.width {
            w if w <= 3.0 => 0.2,
            w if w <= 16.0 => 0.3,
            w if w <= 90.0 => 0.4,
            _ => 0.5,
        };
        let got = k.shaft_depth + k.hub_depth - k.height;
        assert!((got - play).abs() < 1e-9, "{}: t1 + t2 - h = {got}, expected {play}", k.name);
    }
}

/// With the smaller hub depth the key is driven in tight: the two slots are less deep than the key is high, by
/// 0.3 mm for keys up to 6 mm wide, 0.6 mm from 8 to 32 mm and 0.9 mm from 36 mm on.
#[test]
fn the_interference_hub_depth_grips_the_key_by_the_amount_of_its_group() {
    for k in key_sizes() {
        let grip = match k.width {
            w if w <= 6.0 => -0.3,
            w if w <= 32.0 => -0.6,
            _ => -0.9,
        };
        let got = k.shaft_depth + k.hub_depth_interference - k.height;
        assert!((got - grip).abs() < 1e-9, "{}: t1 + t2 (interference) - h = {got}, expected {grip}", k.name);
    }
}

/// A row is for shafts over its first diameter and up to its second: the top of a row is that row's, a hair
/// more is the next row's, and nothing is interpolated.
#[test]
fn a_diameter_takes_the_row_it_is_over_the_start_of_and_up_to_the_end_of() {
    let name = |d: f64| for_diameter(d).map(|k| k.name);
    assert_eq!(name(22.0), Some("6x6"));
    assert_eq!(name(22.000001), Some("8x7"));
    assert_eq!(name(20.0), Some("6x6"));
    assert_eq!(name(24.0), Some("8x7"));
    assert_eq!(name(45.0), Some("14x9"));
    assert_eq!(name(6.000001), Some("2x2"));
    assert_eq!(name(6.0), None, "a 6 mm shaft is below the table");
    assert_eq!(name(5.0), None);
    assert_eq!(name(500.0), Some("100x50"));
    assert_eq!(name(500.1), None, "over 500 mm is beyond the table");
    for k in key_sizes() {
        assert_eq!(for_diameter(k.up_to), Some(*k), "{}", k.name);
        assert!(k.fits(k.up_to) && !k.fits(k.over), "{}", k.name);
    }
}

#[test]
fn a_diameter_that_is_not_a_number_or_not_positive_has_no_size() {
    for d in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -20.0, -0.0, 0.0, f64::MIN, f64::MAX] {
        assert_eq!(for_diameter(d), None, "{d}");
    }
}

#[test]
fn a_size_is_found_by_its_name_however_it_is_written() {
    for written in ["8x7", "8 x 7", " 8X7 ", "8×7"] {
        assert_eq!(by_name(written).map(|k| k.name), Some("8x7"), "{written:?}");
    }
    assert_eq!(by_name("100x50").map(|k| (k.width, k.height, k.shaft_depth, k.hub_depth)), Some((100.0, 50.0, 31.0, 19.5)));
    for unknown in ["7x7", "8x8", "8", "x", "", "auto", "8x7x1", "M8"] {
        assert_eq!(by_name(unknown), None, "{unknown:?}");
    }
    for k in key_sizes() {
        assert_eq!(by_name(k.name), Some(*k));
    }
}

/// The lengths a key is made in are known for the sizes of shafts up to 130 mm: each range starts and ends at
/// a made length. The nearest made length of a size is the nearest within that range, the shorter of two as
/// near.
#[test]
fn the_nearest_made_length_stays_within_the_sizes_range() {
    for k in key_sizes() {
        match k.length {
            Some((least, most)) => {
                assert!(k.up_to <= 130.0, "{}", k.name);
                assert!(least < most && is_made_length(least) && is_made_length(most), "{}: {least} to {most}", k.name);
            }
            None => assert!(k.over >= 130.0, "{}: no range over 130 mm", k.name),
        }
    }
    let six = by_name("6x6").unwrap();
    assert_eq!(six.length, Some((14.0, 70.0)));
    assert_eq!(nearest_length(&six, 25.0), Some(25.0));
    assert_eq!(nearest_length(&six, 24.0), Some(25.0));
    assert_eq!(nearest_length(&six, 23.5), Some(22.0), "22 and 25 are as near: the shorter");
    assert_eq!(nearest_length(&six, 10.0), Some(14.0), "the shortest of the size");
    assert_eq!(nearest_length(&six, 100.0), Some(70.0), "the longest of the size");
    assert_eq!(nearest_length(&six, f64::NAN), None);
    assert_eq!(nearest_length(&by_name("36x20").unwrap(), 100.0), None, "no range for the size");
    assert!(is_made_length(25.0) && !is_made_length(24.0) && !is_made_length(f64::NAN));
    assert!(LENGTHS.windows(2).all(|w| w[0] < w[1]));
}
