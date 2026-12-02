//! Design 16.1's layout and laser outline cases; every number is from the design's rules
//! (`v2-numbers.py`, or the `python3 -I` sums named beside them).

use super::*;

const LASER: f64 = 0.7; // laser_g_min(0.1, 0.5)

fn tabs(stretch: (f64, f64), layout: Layout, w: f64, e: f64) -> Vec<f64> {
    match place(stretch, layout, w, e, LASER).unwrap() {
        Ok(v) => v,
        Err(skip) => panic!("skipped: {skip:?}"),
    }
}

fn skip(stretch: (f64, f64), layout: Layout, w: f64, e: f64) -> StretchSkip {
    match place(stretch, layout, w, e, LASER).unwrap() {
        Ok(v) => panic!("made {v:?}"),
        Err(skip) => skip,
    }
}

fn close(a: &[f64], b: &[f64]) {
    assert_eq!(a.len(), b.len(), "{a:?} vs {b:?}");
    for (x, y) in a.iter().zip(b) {
        assert!((x - y).abs() <= 1e-9 * y.abs().max(1.0), "{a:?} vs {b:?}");
    }
}

#[test]
fn the_laser_least_space_is_the_web_between_two_slots() {
    assert_eq!(laser_g_min(0.1, 0.5).unwrap(), LASER);
    assert!(laser_g_min(-0.1, 0.5).is_err());
    assert!(laser_g_min(0.1, f64::NAN).is_err());
}

#[test]
fn count_lays_three_tabs_on_fixture_f() {
    // F: one stretch x ∈ [20, 140]; count 3, W 20, e 10 -> [30, 50], [70, 90], [110, 130].
    close(
        &tabs((20.0, 140.0), Layout::Count(3), 20.0, 10.0),
        &[30.0, 70.0, 110.0],
    );
    // One tab is centred.
    close(&tabs((20.0, 140.0), Layout::Count(1), 20.0, 10.0), &[70.0]);
}

#[test]
fn auto_follows_the_thickness() {
    // W = e = 3t. L 120, t 6: N 2, g 48: [38, 56], [104, 122] on F.
    close(
        &tabs((20.0, 140.0), Layout::Auto, 18.0, 18.0),
        &[38.0, 104.0],
    );
    // L 200, t 3: N 6, g 25.6.
    let v = tabs((0.0, 200.0), Layout::Auto, 9.0, 9.0);
    assert_eq!(v.len(), 6);
    assert!((v[1] - v[0] - 9.0 - 25.6).abs() < 1e-9);
    // L 50, t 3: N 2, g 14.
    let v = tabs((0.0, 50.0), Layout::Auto, 9.0, 9.0);
    close(&v, &[9.0, 32.0]);
    // L 152, t 6: N 2, g 80.
    close(
        &tabs((0.0, 152.0), Layout::Auto, 18.0, 18.0),
        &[18.0, 116.0],
    );
    // L 68, 60, 54 (U = W just fits), t 6: one centred tab.
    for l in [68.0, 60.0, 54.0] {
        close(
            &tabs((0.0, l), Layout::Auto, 18.0, 18.0),
            &[(l - 18.0) / 2.0],
        );
    }
    // L 53.999: too_short.
    assert!(matches!(
        skip((0.0, 53.999), Layout::Auto, 18.0, 18.0),
        StretchSkip::TooShort { most: 0, .. }
    ));
}

#[test]
fn spacing_centres_the_group() {
    close(
        &tabs((20.0, 140.0), Layout::Spacing(40.0), 20.0, 10.0),
        &[30.0, 70.0, 110.0],
    );
    close(
        &tabs((20.0, 140.0), Layout::Spacing(35.0), 20.0, 10.0),
        &[35.0, 70.0, 105.0],
    );
}

#[test]
fn the_last_tab_does_not_drift() {
    // 3 000 mm, 250 tabs: the last tab's end is b − e within 1e-9 relative.
    let v = tabs((0.0, 3000.0), Layout::Count(250), 10.0, 5.0);
    assert_eq!(v.len(), 250);
    let end = v[249] + 10.0;
    assert!((end - 2995.0).abs() <= 1e-9 * 2995.0, "{end}");
}

#[test]
fn count_names_the_most_that_fit() {
    // Laser g_min 0.7, W 20, e 10 on F: 3·0.7 + 4·20 = 82.1 ≤ 100; five need 102.8.
    match skip((20.0, 140.0), Layout::Count(6), 20.0, 10.0) {
        StretchSkip::TooShort { length, most, .. } => {
            assert_eq!(most, 4);
            assert_eq!(length, 120.0);
        }
        other @ StretchSkip::SpacingTooSmall { .. } => panic!("{other:?}"),
    }
    assert_eq!(tabs((20.0, 140.0), Layout::Count(4), 20.0, 10.0).len(), 4);
    // Auto with a tiny W is capped by g_min too.
    let v = tabs((0.0, 10.0), Layout::Auto, 1.0, 0.0);
    for p in v.windows(2) {
        assert!(p[1] - p[0] - 1.0 >= LASER - 1e-12);
    }
}

#[test]
fn a_hole_splits_the_strip_into_two_stretches() {
    // Ø20 hole at (80, 33): stretches [20, 70] and [90, 140]; count 2, W 10, e 5.
    close(
        &tabs((20.0, 70.0), Layout::Count(2), 10.0, 5.0),
        &[25.0, 55.0],
    );
    close(
        &tabs((90.0, 140.0), Layout::Count(2), 10.0, 5.0),
        &[95.0, 125.0],
    );
}

#[test]
fn the_spacing_rule_at_its_boundary() {
    // Laser, W 20, c 0.1: 20.7001 fits, 20.6999 skips spacing_too_small (20.7 itself is not
    // asserted: 20.7 − 20 is 0.6999999999999993 in f64).
    assert!(!tabs((20.0, 140.0), Layout::Spacing(20.7001), 20.0, 10.0).is_empty());
    match skip((20.0, 140.0), Layout::Spacing(20.6999), 20.0, 10.0) {
        StretchSkip::SpacingTooSmall { space, least } => {
            assert!((space - 0.6999).abs() < 1e-9);
            assert_eq!(least, LASER);
        }
        other @ StretchSkip::TooShort { .. } => panic!("{other:?}"),
    }
}

#[test]
fn a_spacing_fitting_a_whole_number_of_times_keeps_its_last_tab() {
    // U − W = 3 q exactly up to rounding: 0.1 spacing over 0.3 + W; g_min 0 (q − W = 0.05).
    let v = place((0.0, 0.3 + 0.05), Layout::Spacing(0.1), 0.05, 0.0, 0.0)
        .unwrap()
        .unwrap();
    assert_eq!(v.len(), 4, "{v:?}");
}

#[test]
fn laser_outlines() {
    // Tab [30, 50] of F, h = 6 + 0, δ = 0: 20 × 6.
    let tab = tab_outline(30.0, 20.0, 6.0, 0.0).unwrap().unwrap();
    assert_eq!(tab.outer.segs.len(), 4);
    assert!((tab.signed_area().unwrap().value - 120.0).abs() < 1e-9);
    // Its slot, faces w ∈ [30, 36], c 0.1: 20.2 × 6.2 = 125.24.
    let slot = slot_outline(30.0, 20.0, (30.0, 36.0), 0.1).unwrap();
    assert!((slot.signed_area().unwrap().value - 125.24).abs() < 1e-9);
    let (lo, hi) = slot.extent_along(Point2::new(1.0, 0.0), 1e-9).unwrap();
    assert!((lo - 29.9).abs() < 1e-12 && (hi - 50.1).abs() < 1e-12);
    // Protrusion −7 in a 6 plate: no tab.
    assert_eq!(
        tab_outline(30.0, 20.0, 6.0 - 7.0, 0.0).unwrap(),
        Err(TabSkip::TooShort { length: -1.0 })
    );
    // A negative clearance is refused.
    assert!(slot_outline(30.0, 20.0, (30.0, 36.0), -0.1).is_err());
}

#[test]
fn a_tip_chamfer_cuts_the_two_free_corners_only() {
    // Tab [30, 50], h 6, level 0, chamfer 2: 20 x 6 minus two 2 x 2 triangles = 120 - 4.
    let t = tab_outline_chamfered(30.0, 20.0, 6.0, 0.0, 2.0)
        .unwrap()
        .unwrap();
    assert_eq!(t.outer.segs.len(), 6);
    assert!((t.signed_area().unwrap().value - 116.0).abs() < 1e-9);
    // Chamfer 0 is the plain rectangle, as tab_outline.
    assert_eq!(
        tab_outline_chamfered(30.0, 20.0, 6.0, 0.0, 0.0).unwrap(),
        tab_outline(30.0, 20.0, 6.0, 0.0).unwrap()
    );
    // The slot has no chamfer: its outline is the same rectangle.
    let slot = slot_outline(30.0, 20.0, (30.0, 36.0), 0.1).unwrap();
    assert_eq!(slot.outer.segs.len(), 4);
    // Via tab_outline_for: t_S 5 + protrusion 1 = 6.
    let f = tab_outline_for(30.0, 20.0, Some(5.0), 1.0, 0.0, 2.0)
        .unwrap()
        .unwrap();
    assert_eq!(f, t);
}

#[test]
fn a_tip_chamfer_too_big_or_bad_is_refused() {
    // Half the width (10) or more, the length (6) or more, negative, not finite.
    assert!(tab_outline_chamfered(0.0, 8.0, 6.0, 0.0, 4.0).is_err());
    assert!(tab_outline_chamfered(0.0, 20.0, 6.0, 0.0, 6.0).is_err());
    assert!(tab_outline_chamfered(0.0, 20.0, 6.0, 0.0, -0.1).is_err());
    assert!(tab_outline_chamfered(0.0, 20.0, 6.0, 0.0, f64::NAN).is_err());
    assert!(tab_outline_chamfered(0.0, 20.0, 6.0, 0.0, 3.9).is_ok());
}

#[test]
fn refusals() {
    let s = (0.0, 100.0);
    assert!(place((f64::NAN, 1.0), Layout::Auto, 1.0, 0.0, LASER).is_err());
    assert!(place((2.0, 1.0), Layout::Auto, 1.0, 0.0, LASER).is_err());
    assert!(place(s, Layout::Auto, 0.0, 0.0, LASER).is_err());
    assert!(place(s, Layout::Auto, f64::INFINITY, 0.0, LASER).is_err());
    assert!(place(s, Layout::Auto, 1.0, -1.0, LASER).is_err());
    assert!(place(s, Layout::Auto, 1.0, 0.0, f64::NAN).is_err());
    assert!(place(s, Layout::Count(0), 1.0, 0.0, LASER).is_err());
    assert!(place(s, Layout::Spacing(0.0), 1.0, 0.0, LASER).is_err());
    assert!(place(s, Layout::Spacing(f64::NAN), 1.0, 0.0, LASER).is_err());
    assert!(tab_outline(f64::NAN, 1.0, 1.0, 0.0).is_err());
    assert!(slot_outline(0.0, 1.0, (1.0, 1.0), 0.1).is_err());
    // Too many tabs is refused, not allocated.
    assert!(place((0.0, 1e12), Layout::Auto, 1.0, 0.0, 0.0).is_err());
}

#[test]
fn random_finite_inputs_never_panic() {
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let x = f64::from_bits(state);
        if x.is_finite() {
            x
        } else {
            1.0
        }
    };
    for _ in 0..20_000 {
        let (a, b, w, e, g, q) = (next(), next(), next(), next(), next(), next());
        for layout in [Layout::Auto, Layout::Count(3), Layout::Spacing(q)] {
            let _ = place((a, b), layout, w, e, g);
        }
        let _ = tab_outline(a, w, e, g);
        let _ = slot_outline(a, w, (b, e), g);
    }
}

// Design v4 7.4 / 16.1 `over_hole` web: the Stretches fixture's Bottom face with the Ø20 hole
// at (80, 33), slot plate faces w in [30, 36], c = 0.1, laser MIN_LAND 0.5.
const TOL: f64 = 1e-6;
const MIN_LAND: f64 = 0.5;

fn circle(cx: f64, cy: f64, r: f64) -> Loop2 {
    Loop2 {
        segs: vec![Seg2::Arc {
            center: Point2::new(cx, cy),
            radius: r,
            start: 0.0,
            sweep: -std::f64::consts::TAU,
        }],
    }
}

fn bottom(holes: Vec<Loop2>) -> Region2 {
    Region2 {
        outer: rectangle((0.0, 0.0), (160.0, 66.0)).outer,
        holes,
    }
}

/// The slot of the tab ending `end_distance` before the hole's edge at u = 70.
fn slot_before_hole(end_distance: f64) -> Region2 {
    slot_outline(60.0 - end_distance, 10.0, (30.0, 36.0), 0.1).unwrap()
}

#[test]
fn a_slot_leaving_too_thin_a_web_beside_a_hole_is_over_hole() {
    let face = bottom(vec![circle(80.0, 33.0, 10.0)]);
    match check_slot(&slot_before_hole(0.5), &face, MIN_LAND, TOL).unwrap() {
        Some(SlotSkip::OverHole { web }) => assert!((web - 0.4).abs() < 1e-9, "web {web}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        check_slot(&slot_before_hole(0.7), &face, MIN_LAND, TOL).unwrap(),
        None
    );
}

#[test]
fn the_laser_over_hole_boundary_is_an_end_distance_of_c_plus_min_land() {
    let face = bottom(vec![circle(80.0, 33.0, 10.0)]);
    assert_eq!(
        check_slot(&slot_before_hole(0.6 + 1e-4), &face, MIN_LAND, TOL).unwrap(),
        None
    );
    assert!(matches!(
        check_slot(&slot_before_hole(0.6 - 1e-4), &face, MIN_LAND, TOL).unwrap(),
        Some(SlotSkip::OverHole { .. })
    ));
}

#[test]
fn a_tangent_slot_and_a_slot_holding_a_hole_are_over_hole() {
    let tangent = bottom(vec![circle(80.0, 33.0, 10.0)]);
    assert_eq!(
        check_slot(&slot_before_hole(0.1), &tangent, MIN_LAND, TOL).unwrap(),
        Some(SlotSkip::OverHole { web: 0.0 })
    );
    let inside = bottom(vec![circle(64.5, 33.0, 1.0)]);
    assert_eq!(
        check_slot(&slot_before_hole(0.5), &inside, MIN_LAND, TOL).unwrap(),
        Some(SlotSkip::OverHole { web: 0.0 })
    );
}

#[test]
fn a_slot_wholly_inside_a_hole_is_over_hole() {
    let face = bottom(vec![circle(80.0, 33.0, 10.0)]);
    let inside = slot_outline(78.0, 4.0, (32.0, 34.0), 0.1).unwrap();
    assert_eq!(
        check_slot(&inside, &face, MIN_LAND, TOL).unwrap(),
        Some(SlotSkip::OverHole { web: 0.0 })
    );
}

#[test]
fn a_slot_running_out_through_the_face_edge_is_at_edge() {
    let face = bottom(Vec::new());
    let out = slot_outline(-5.0, 10.0, (30.0, 36.0), 0.1).unwrap();
    assert_eq!(
        check_slot(&out, &face, MIN_LAND, TOL).unwrap(),
        Some(SlotSkip::AtEdge)
    );
    let flush = slot_outline(5.0, 10.0, (60.0, 65.9), 0.1).unwrap();
    assert_eq!(
        check_slot(&flush, &face, MIN_LAND, TOL).unwrap(),
        Some(SlotSkip::AtEdge)
    );
    assert_eq!(
        check_slot(&slot_before_hole(0.5), &face, MIN_LAND, TOL).unwrap(),
        None
    );
}

#[test]
fn check_slot_refuses_bad_tolerances() {
    let face = bottom(Vec::new());
    let s = slot_before_hole(0.5);
    assert!(check_slot(&s, &face, MIN_LAND, 0.0).is_err());
    assert!(check_slot(&s, &face, MIN_LAND, f64::NAN).is_err());
    assert!(check_slot(&s, &face, TOL, TOL).is_err());
}

/// Design 5.7: cut outlines apart by at least the least land pass; nearer, touching, crossing
/// or one holding the other is the first such pair.
#[test]
fn apart_names_the_first_pair_that_meets() {
    let a = rectangle((0.0, 0.0), (10.0, 6.0));
    let far = rectangle((10.5, 0.0), (20.0, 6.0));
    let near = rectangle((10.4, 0.0), (20.0, 6.0));
    let crossing = rectangle((5.0, 3.0), (8.0, 9.0));
    let inner = rectangle((2.0, 2.0), (4.0, 4.0));
    assert_eq!(
        apart(&[a.clone(), far.clone()], MIN_LAND, TOL).unwrap(),
        None
    );
    assert_eq!(
        apart(&[a.clone(), near], MIN_LAND, TOL).unwrap(),
        Some((0, 1))
    );
    assert_eq!(
        apart(&[far.clone(), a.clone(), crossing], MIN_LAND, TOL).unwrap(),
        Some((1, 2))
    );
    assert_eq!(
        apart(&[inner, a.clone()], MIN_LAND, TOL).unwrap(),
        Some((0, 1))
    );
    assert!(apart(&[a, far], TOL, TOL).is_err());
}

/// Design v2 11.3's ids for the stretch, tab and slot skips.
#[test]
fn skips_name_their_reason_ids() {
    let too_short = StretchSkip::TooShort {
        length: 10.0,
        need: 24.0,
        most: 0,
    };
    let spacing = StretchSkip::SpacingTooSmall {
        space: 0.5,
        least: 0.7,
    };
    assert_eq!(too_short.reason_id(), "too_short");
    assert_eq!(spacing.reason_id(), "spacing_too_small");
    assert_eq!(
        TabSkip::TooShort { length: -1.0 }.reason_id(),
        "tab_too_short"
    );
    assert_eq!(SlotSkip::AtEdge.reason_id(), "at_edge");
    assert_eq!(SlotSkip::OverHole { web: 0.0 }.reason_id(), "over_hole");
}

// Seeded width variation (h0witzer's request 3).

fn varied(
    stretch: (f64, f64),
    layout: Layout,
    w: f64,
    e: f64,
    seed: u64,
    j: f64,
) -> Vec<(f64, f64)> {
    let starts = tabs(stretch, layout, w, e);
    vary(stretch, &starts, w, e, LASER, seed, j).unwrap()
}

#[test]
fn zero_jitter_keeps_every_tab_as_placed() {
    let v = varied((0.0, 100.0), Layout::Count(3), 6.0, 5.0, 7, 0.0);
    let s = tabs((0.0, 100.0), Layout::Count(3), 6.0, 5.0);
    assert_eq!(v, s.iter().map(|&u| (u, 6.0)).collect::<Vec<_>>());
}

#[test]
fn the_same_seed_gives_the_same_widths_and_another_seed_others() {
    let a = varied((0.0, 100.0), Layout::Count(4), 6.0, 5.0, 11, 2.0);
    assert_eq!(a, varied((0.0, 100.0), Layout::Count(4), 6.0, 5.0, 11, 2.0));
    assert_ne!(a, varied((0.0, 100.0), Layout::Count(4), 6.0, 5.0, 12, 2.0));
    assert!(a.iter().any(|&(_, w)| (w - 6.0).abs() > 1e-9));
}

#[test]
fn widths_stay_within_the_jitter_and_the_floor() {
    for seed in 0..200 {
        for &(_, w) in &varied((0.0, 100.0), Layout::Count(4), 6.0, 5.0, seed, 2.0) {
            assert!((4.0 - 1e-9..=8.0 + 1e-9).contains(&w), "{w}");
        }
        // A jitter past the width cannot take a tab under a tenth of it.
        for &(_, w) in &varied((0.0, 100.0), Layout::Count(4), 6.0, 5.0, seed, 50.0) {
            assert!(w >= 0.6 - 1e-9, "{w}");
        }
    }
}

#[test]
fn varied_tabs_stay_in_the_usable_length_and_keep_the_least_space() {
    for layout in [
        Layout::Count(1),
        Layout::Count(5),
        Layout::Auto,
        Layout::Spacing(12.0),
    ] {
        for seed in 0..200 {
            let v = varied((10.0, 110.0), layout, 6.0, 5.0, seed, 4.0);
            let mut prev_end = 15.0;
            for &(u, w) in &v {
                assert!(
                    u >= prev_end - 1e-9 && (prev_end == 15.0 || u - prev_end >= LASER - 1e-9),
                    "{v:?}"
                );
                prev_end = u + w;
            }
            assert!(prev_end <= 105.0 + 1e-9, "{v:?}");
        }
    }
}

#[test]
fn one_seed_chains_along_the_stretch_and_a_stretch_index_changes_it() {
    let a = varied((0.0, 100.0), Layout::Count(3), 6.0, 5.0, 5, 2.0);
    // The first tab does not depend on how many follow it.
    let b = varied((0.0, 100.0), Layout::Count(3), 6.0, 5.0, 5, 2.0);
    assert_eq!(a[0], b[0]);
    assert_ne!(stretch_seed(5, 0), stretch_seed(5, 1));
}

#[test]
fn a_bad_jitter_is_refused() {
    for j in [-1.0, f64::NAN, f64::INFINITY] {
        assert!(vary((0.0, 100.0), &[47.0], 6.0, 5.0, LASER, 1, j).is_err());
    }
}

#[test]
fn a_thickness_clearance_sizes_the_slot_across_and_the_clearance_along() {
    // Tab [30, 50] between faces w 30 and 36; clearance 0.1 along, 0.3 across: 20.2 x 6.6.
    let slot = slot_outline_split(30.0, 20.0, (30.0, 36.0), 0.1, 0.3).unwrap();
    let (lo, hi) = slot.extent_along(Point2::new(1.0, 0.0), 1e-9).unwrap();
    assert!((hi - lo - (20.0 + 2.0 * 0.1)).abs() < 1e-12, "{lo} {hi}");
    let (lo, hi) = slot.extent_along(Point2::new(0.0, 1.0), 1e-9).unwrap();
    assert!((hi - lo - (6.0 + 2.0 * 0.3)).abs() < 1e-12, "{lo} {hi}");
    // The same both ways is the plain outline.
    assert_eq!(
        slot_outline_split(30.0, 20.0, (30.0, 36.0), 0.1, 0.1).unwrap(),
        slot_outline(30.0, 20.0, (30.0, 36.0), 0.1).unwrap()
    );
    // Along a strip turned a quarter: the sizes swap axes.
    let d = crate::math::Vec2::new(0.0, 1.0);
    let turned = slot_outline_along(30.0, 20.0, (30.0, 36.0), 0.1, 0.3, d).unwrap();
    let (lo, hi) = turned.extent_along(Point2::new(0.0, 1.0), 1e-9).unwrap();
    assert!((hi - lo - 20.2).abs() < 1e-9, "{lo} {hi}");
    let (lo, hi) = turned.extent_along(Point2::new(1.0, 0.0), 1e-9).unwrap();
    assert!((hi - lo - 6.6).abs() < 1e-9, "{lo} {hi}");
    assert!(slot_outline_split(30.0, 20.0, (30.0, 36.0), 0.1, -0.1).is_err());
    assert!(slot_outline_split(30.0, 20.0, (30.0, 36.0), 0.1, f64::NAN).is_err());
}

#[test]
fn a_width_filling_the_whole_room_does_not_panic() {
    for seed in 0..64 {
        let v = vary((0.1, 1.0), &[0.3], 0.5, 0.0, 0.0, seed, 10.0).unwrap();
        let (s, w) = v[0];
        assert!(
            s >= 0.1 - 1e-12 && s + w <= 1.0 + 1e-12,
            "seed {seed}: {v:?}"
        );
    }
}

// Relief design 8: the slot 10.2 x 6.2 (W 10, faces 0..6, c = c_t = 0.1), bit d = 3 (r = 1.5).

fn relief(style: dogbone::Style, radius: f64) -> SlotRelief {
    SlotRelief {
        options: dogbone::Options {
            radius,
            style,
            max_angle: std::f64::consts::FRAC_PI_2,
        },
        tab_roots: true,
    }
}

fn relieved(style: dogbone::Style, radius: f64) -> Result<std::result::Result<Region2, SlotSkip>> {
    relieved_slot_outline(0.0, 10.0, (0.0, 6.0), 0.1, 0.1, &relief(style, radius))
}

const TBONE_LONGER: dogbone::Style = dogbone::Style::TBone {
    side: dogbone::Side::Longer,
};
const TBONE_SHORTER: dogbone::Style = dogbone::Style::TBone {
    side: dogbone::Side::Shorter,
};

/// 8 segments, arc then line, each starting where the one before ends, every arc a half circle
/// of the bit's radius turning counter-clockwise; the loop's area (positive: counter-clockwise).
fn shape_and_area(region: &Region2) -> f64 {
    let segs = &region.outer.segs;
    assert_eq!(segs.len(), 8, "{segs:?}");
    for (k, (s, next)) in segs.iter().zip(segs.iter().cycle().skip(1)).enumerate() {
        let gap = s.end() - next.start();
        assert!(
            gap.x.abs() < 1e-12 && gap.y.abs() < 1e-12,
            "seg {k}: {s:?} -> {next:?}"
        );
        match (k % 2, *s) {
            (0, Seg2::Arc { radius, sweep, .. }) => {
                assert!((radius - 1.5).abs() < 1e-15, "{s:?}");
                assert!((sweep - std::f64::consts::PI).abs() < 1e-12, "{s:?}");
            }
            (1, Seg2::Line { .. }) => {}
            _ => panic!("seg {k} out of order: {s:?}"),
        }
    }
    assert!(region.holes.is_empty());
    region.signed_area().unwrap().value
}

#[test]
fn a_dogbone_relieved_slot_is_the_rectangle_and_four_half_circles() {
    let area = shape_and_area(&relieved(dogbone::Style::Normal, 1.5).unwrap().unwrap());
    // 63.24 + 4 r² (π/2 − 1) = 63.24 + 9 (π/2 − 1) (relief design 8 rounds a corner to 1.28434
    // and the area to 68.3774; r² (π/2 − 1) is 1.28429, the area 68.37717).
    let want = 63.24 + 9.0 * (std::f64::consts::FRAC_PI_2 - 1.0);
    assert!((area - want).abs() < 1e-9, "{area} vs {want}");
    assert!((area - 68.3772).abs() < 5e-5, "{area}");
}

#[test]
fn a_dogbone_arc_runs_between_its_chord_ends_on_both_walls() {
    let region = relieved(dogbone::Style::Normal, 1.5).unwrap().unwrap();
    let Seg2::Arc { center, .. } = region.outer.segs[0] else {
        panic!("{:?}", region.outer.segs[0]);
    };
    let h = 1.5 / std::f64::consts::SQRT_2;
    let chord = 1.5 * std::f64::consts::SQRT_2;
    assert!((center.x - (-0.1 + h)).abs() < 1e-12 && (center.y - (-0.1 + h)).abs() < 1e-12);
    let (s, e) = (region.outer.segs[0].start(), region.outer.segs[0].end());
    assert!(
        (s.x + 0.1).abs() < 1e-12 && (s.y - (-0.1 + chord)).abs() < 1e-12,
        "{s:?}"
    );
    assert!(
        (e.x - (-0.1 + chord)).abs() < 1e-12 && (e.y + 0.1).abs() < 1e-12,
        "{e:?}"
    );
}

#[test]
fn a_t_bone_relieved_slot_bites_the_chosen_walls() {
    // 63.24 + 4 π r² / 2 = 63.24 + 4.5 π, whichever wall each bite goes into (3 + 3 < 6.2).
    let want = 63.24 + 4.5 * std::f64::consts::PI;
    for (style, centre) in [(TBONE_LONGER, (1.4, -0.1)), (TBONE_SHORTER, (-0.1, 1.4))] {
        let region = relieved(style, 1.5).unwrap().unwrap();
        let area = shape_and_area(&region);
        assert!((area - want).abs() < 1e-9, "{style:?}: {area} vs {want}");
        assert!((area - 77.3772).abs() < 5e-5, "{area}");
        let Seg2::Arc { center, .. } = region.outer.segs[0] else {
            panic!("{:?}", region.outer.segs[0]);
        };
        assert!(
            (center.x - centre.0).abs() < 1e-12 && (center.y - centre.1).abs() < 1e-12,
            "{style:?}: {center:?}"
        );
        // The touched wall keeps its whole length: the arc starts or ends at the corner.
        let (s, e) = (region.outer.segs[0].start(), region.outer.segs[0].end());
        let corner = |p: Point2| (p.x + 0.1).abs() < 1e-12 && (p.y + 0.1).abs() < 1e-12;
        assert!(
            corner(if style == TBONE_LONGER { s } else { e }),
            "{s:?} {e:?}"
        );
    }
}

#[test]
fn a_minimal_relief_or_a_bit_of_no_size_is_refused() {
    assert!(relieved(dogbone::Style::Minimal { gap: 0.1 }, 1.5).is_err());
    assert!(relieved(dogbone::Style::Normal, 0.0).is_err());
}

#[test]
fn a_bit_wider_than_the_slot_skips_it_as_bit_too_wide() {
    // d = 6.3 > 6.2, the slot's shorter side, whatever the style.
    for style in [dogbone::Style::Normal, TBONE_LONGER, TBONE_SHORTER] {
        assert_eq!(
            relieved(style, 3.15).unwrap(),
            Err(SlotSkip::BitTooWide),
            "{style:?}"
        );
    }
    // d = 6 fits across: T-bone longer bites only the 10.2 walls, where 6 + 6 > 10.2 meets,
    // so it is reliefs_meet, not bit_too_wide.
    assert_eq!(
        relieved(TBONE_LONGER, 3.0).unwrap(),
        Err(SlotSkip::ReliefsMeet)
    );
    assert_eq!(SlotSkip::BitTooWide.reason_id(), "bit_too_wide");
}

#[test]
fn reliefs_whose_chords_meet_on_a_wall_skip_the_slot_as_reliefs_meet() {
    // Normal d = 4.4: chords 2 √2 · 2.2 = 6.22 on the 6.2 walls.
    assert_eq!(
        relieved(dogbone::Style::Normal, 2.2).unwrap(),
        Err(SlotSkip::ReliefsMeet)
    );
    // T-bone shorter d = 3.2: 4 · 1.6 = 6.4 on the 6.2 walls; longer leaves 10.2 − 6.4.
    assert_eq!(
        relieved(TBONE_SHORTER, 1.6).unwrap(),
        Err(SlotSkip::ReliefsMeet)
    );
    assert!(relieved(TBONE_LONGER, 1.6).unwrap().is_ok());
    // Just below: Normal d = 4.3 leaves 6.2 − 2 √2 · 2.15 = 0.119 of each short wall.
    assert!(relieved(dogbone::Style::Normal, 2.15).unwrap().is_ok());
    assert_eq!(SlotSkip::ReliefsMeet.reason_id(), "reliefs_meet");
}

#[test]
fn a_12_mm_tab_slot_along_y_takes_a_t_bone_but_not_a_6_mm_dogbone() {
    // The ui refill fixture's slot: a 12 mm tab of a 6 mm Wall, clearance 0.1, so 12.2 × 6.2,
    // along a turned strip. T-bone shorter bites the 6.2 walls 2r per corner (d 2: 4, d 3: 6,
    // both < 6.2); a 6 mm dogbone's chords are 3 √2 = 4.24 per corner, 8.49 > 6.2.
    let slot = |style, radius| {
        relieved_slot_outline_along(
            0.0,
            12.0,
            (0.0, 6.0),
            0.1,
            0.1,
            &relief(style, radius),
            crate::math::Vec2::new(0.0, 1.0),
        )
        .unwrap()
    };
    assert!(slot(TBONE_SHORTER, 1.0).is_ok());
    assert!(slot(TBONE_SHORTER, 1.5).is_ok());
    assert!(slot(dogbone::Style::Normal, 1.5).is_ok());
    assert_eq!(
        slot(dogbone::Style::Normal, 3.0),
        Err(SlotSkip::ReliefsMeet)
    );
}

#[test]
fn a_relieved_slot_along_a_turned_strip_turns_its_arcs() {
    // Relief design 8: an arc's centre turns and its start angle gains atan2(d); radius, sweep
    // and the area are kept.
    let r = relief(dogbone::Style::Normal, 1.5);
    let flat = relieved_slot_outline(0.0, 10.0, (0.0, 6.0), 0.1, 0.1, &r)
        .unwrap()
        .unwrap();
    for (dx, dy) in [(1.0, 0.0), (0.0, 1.0), (0.6, 0.8), (-0.8, -0.6)] {
        let d = crate::math::Vec2::new(dx, dy);
        let turned = relieved_slot_outline_along(0.0, 10.0, (0.0, 6.0), 0.1, 0.1, &r, d)
            .unwrap()
            .unwrap();
        let turn = |p: Point2| Point2::new(p.x * dx - p.y * dy, p.x * dy + p.y * dx);
        let near = |p: Point2, q: Point2| (p.x - q.x).abs() < 1e-12 && (p.y - q.y).abs() < 1e-12;
        let gain = det::atan2(dy, dx);
        assert_eq!(turned.outer.segs.len(), 8);
        for (s, t) in flat.outer.segs.iter().zip(&turned.outer.segs) {
            assert!(near(turn(s.start()), t.start()), "{d:?}: {s:?} -> {t:?}");
            assert!(near(turn(s.end()), t.end()), "{d:?}: {s:?} -> {t:?}");
            match (*s, *t) {
                (
                    Seg2::Arc {
                        center: c0,
                        radius: r0,
                        start: a0,
                        sweep: w0,
                    },
                    Seg2::Arc {
                        center: c1,
                        radius: r1,
                        start: a1,
                        sweep: w1,
                    },
                ) => {
                    assert!(near(turn(c0), c1), "{d:?}: {c0:?} -> {c1:?}");
                    assert!((a1 - (a0 + gain)).abs() < 1e-15, "{d:?}: {a0} -> {a1}");
                    assert_eq!((r0, w0), (r1, w1));
                }
                (Seg2::Line { .. }, Seg2::Line { .. }) => {}
                _ => panic!("{d:?}: {s:?} -> {t:?}"),
            }
        }
        let area = turned.signed_area().unwrap().value;
        assert!((area - shape_and_area(&flat)).abs() < 1e-9, "{d:?}: {area}");
    }
    // A skip comes through unturned, a direction that is not unit is refused.
    let d = crate::math::Vec2::new(0.0, 1.0);
    assert_eq!(
        relieved_slot_outline_along(
            0.0,
            10.0,
            (0.0, 6.0),
            0.1,
            0.1,
            &relief(dogbone::Style::Normal, 3.15),
            d
        )
        .unwrap(),
        Err(SlotSkip::BitTooWide)
    );
    let skew = crate::math::Vec2::new(1.0, 1.0);
    assert!(relieved_slot_outline_along(0.0, 10.0, (0.0, 6.0), 0.1, 0.1, &r, skew).is_err());
}

#[test]
fn a_relief_reaches_past_the_slot_end_by_its_style() {
    // Relief design 8: Normal r (1 − 1/√2) = 0.43934, T-bone longer (bites the 10.2 walls) 0,
    // shorter (bites the 6.2 walls) r = 1.5.
    let reach = |style| relief_reach(10.0, (0.0, 6.0), 0.1, 0.1, &relief(style, 1.5)).unwrap();
    let normal = reach(dogbone::Style::Normal);
    assert!(
        (normal - 1.5 * (1.0 - std::f64::consts::FRAC_1_SQRT_2)).abs() < 1e-12,
        "{normal}"
    );
    assert!((normal - 0.43934).abs() < 5e-6, "{normal}");
    assert!(reach(TBONE_LONGER).abs() < 1e-12);
    assert!((reach(TBONE_SHORTER) - 1.5).abs() < 1e-12);
    // A slot turned the other way round (across longer than along) swaps the T-bone sides.
    let tall = |style| relief_reach(4.0, (0.0, 8.0), 0.1, 0.1, &relief(style, 1.5)).unwrap();
    assert!((tall(TBONE_LONGER) - 1.5).abs() < 1e-12);
    assert!(tall(TBONE_SHORTER).abs() < 1e-12);
    // g_min = 2 (c + s) + min_land: 1.57868, 0.7, 3.7.
    let g = |s| router_g_min(0.1, 0.5, s).unwrap();
    assert!((g(normal) - 1.57868).abs() < 5e-6, "{}", g(normal));
    assert!((g(0.0) - 0.7).abs() < 1e-12);
    assert!((g(1.5) - 3.7).abs() < 1e-12);
    assert_eq!(g(0.0), laser_g_min(0.1, 0.5).unwrap());
    assert!(router_g_min(0.1, 0.5, -0.1).is_err());
    assert!(router_g_min(0.1, f64::NAN, 0.0).is_err());
    let bad = |w, style, r| relief_reach(w, (0.0, 6.0), 0.1, 0.1, &relief(style, r)).is_err();
    assert!(bad(10.0, dogbone::Style::Minimal { gap: 0.1 }, 1.5));
    assert!(bad(10.0, dogbone::Style::Normal, 0.0));
    assert!(bad(0.0, dogbone::Style::Normal, 1.5));
}

// Review of PR 24576: with width jitter a narrower varied tab can turn a T-bone (longer side)
// onto the walls across; the gap budget is sized for the reach of every width vary can give.

/// The least land between neighbouring relieved slots of a varied layout, each slot reaching
/// `c + relief_reach(w_k)` past its tab; `None` when the stretch gets no tabs.
fn least_land(stretch: (f64, f64), g_min: f64, seed: u64, r: &SlotRelief) -> Option<f64> {
    let (w, jitter, faces, c) = (6.4, 0.5, (0.0, 6.0), 0.1);
    let starts = place(stretch, Layout::Count(10), w, 0.0, g_min)
        .unwrap()
        .ok()?;
    let sized = vary(stretch, &starts, w, 0.0, g_min, seed, jitter).unwrap();
    let reach = |w| relief_reach(w, faces, c, 0.1, r).unwrap();
    sized
        .windows(2)
        .map(|p| {
            let ((s0, w0), (s1, w1)) = (p[0], p[1]);
            s1 - (s0 + w0) - 2.0 * c - reach(w0) - reach(w1)
        })
        .reduce(f64::min)
}

#[test]
fn a_varied_tab_keeps_its_land_to_the_next_relieved_slot() {
    let r = relief(TBONE_LONGER, 1.5);
    // 6.4 wide: along 6.6 > across 6.2, the T-bone bites the walls along (reach 0); 5.9 wide:
    // along 6.1 < 6.2, it bites the walls across (reach r = 1.5). Dogbone reach is constant.
    let reach = |j| varied_relief_reach(6.4, j, (0.0, 6.0), 0.1, 0.1, &r).unwrap();
    assert!(reach(0.0).abs() < 1e-12);
    assert!((reach(0.5) - 1.5).abs() < 1e-12);
    let dog = relief(dogbone::Style::Normal, 1.5);
    let nominal = relief_reach(6.4, (0.0, 6.0), 0.1, 0.1, &dog).unwrap();
    let varied = varied_relief_reach(6.4, 0.5, (0.0, 6.0), 0.1, 0.1, &dog).unwrap();
    assert!((varied - nominal).abs() < 1e-12);
    assert!(varied_relief_reach(6.4, -0.1, (0.0, 6.0), 0.1, 0.1, &r).is_err());
    assert!(varied_relief_reach(6.4, f64::NAN, (0.0, 6.0), 0.1, 0.1, &r).is_err());
    // Ten tabs at the nominal budget (pitch about 7.1): some seed narrows a tab and its slot eats the
    // 0.5 land. At the varied budget that stretch is too short for ten, and a stretch that fits
    // them keeps every land for every seed.
    let tight = (0.0, 6.4 + 9.0 * 7.1 + 0.01);
    let g = |s| router_g_min(0.1, 0.5, s).unwrap();
    assert!((0..64).any(|seed| least_land(tight, g(reach(0.0)), seed, &r).unwrap() < 0.5 - 1e-9));
    assert!(least_land(tight, g(reach(0.5)), 0, &r).is_none());
    let room = (0.0, 6.4 + 9.0 * (6.4 + g(reach(0.5))));
    for seed in 0..64 {
        let land = least_land(room, g(reach(0.5)), seed, &r).unwrap();
        assert!(land >= 0.5 - 1e-9, "{seed}: {land}");
    }
}

// Relief design 6, 8 (K7): check_slot runs unchanged on relieved outlines, so a relief that
// opens S's outline is at_edge and one that comes too near a hole is over_hole.

#[test]
fn a_relief_reaching_the_face_edge_is_at_edge() {
    // The slot's clearance rectangle ends 1.0 below the face's top edge (w = 66): a dogbone
    // reaches r (1 − 1/√2) = 0.44 past it across and is cut, a T-bone biting the 10.2 walls
    // reaches r = 1.5 and opens the outline.
    let face = bottom(Vec::new());
    let slot = |style| {
        relieved_slot_outline(20.0, 10.0, (58.9, 64.9), 0.1, 0.1, &relief(style, 1.5))
            .unwrap()
            .unwrap()
    };
    assert_eq!(
        check_slot(&slot(dogbone::Style::Normal), &face, MIN_LAND, TOL).unwrap(),
        None
    );
    assert_eq!(
        check_slot(&slot(TBONE_SHORTER), &face, MIN_LAND, TOL).unwrap(),
        None
    );
    assert_eq!(
        check_slot(&slot(TBONE_LONGER), &face, MIN_LAND, TOL).unwrap(),
        Some(SlotSkip::AtEdge)
    );
}

#[test]
fn a_relief_crossing_into_a_hole_is_over_hole() {
    // The Ø20 hole at (80, 33) starts at u = 70; the slot's clearance rectangle ends at u = 69,
    // 1.0 before it, centred on the hole across (w 29.9 .. 36.1).
    let face = bottom(vec![circle(80.0, 33.0, 10.0)]);
    let slot = |style| {
        relieved_slot_outline(58.9, 10.0, (30.0, 36.0), 0.1, 0.1, &relief(style, 1.5))
            .unwrap()
            .unwrap()
    };
    // T-bone shorter bites the end wall: its circles about (69, 31.4) and (69, 34.6) reach
    // u = 70.5 and cross the hole, so the web is 0.
    assert_eq!(
        check_slot(&slot(TBONE_SHORTER), &face, MIN_LAND, TOL).unwrap(),
        Some(SlotSkip::OverHole { web: 0.0 })
    );
    // A dogbone's circles about (69 − h, 29.9 + h) and (69 − h, 36.1 − h), h = r/√2, come
    // within |(80, 33) − centre| − r − 10 = 0.73186 of the hole (nearer than the end wall's 1.0,
    // more than MIN_LAND), so the slot is cut; T-bone longer reaches nothing along u.
    let dogbone = slot(dogbone::Style::Normal);
    let h = 1.5 * std::f64::consts::FRAC_1_SQRT_2;
    let want = det::hypot(11.0 + h, 3.1 - h) - 11.5;
    assert!((want - 0.73186).abs() < 5e-6, "{want}");
    let web = dogbone.outer.nearest(&face.holes[0], TOL).unwrap();
    assert!((web - want).abs() < 1e-9, "{web} vs {want}");
    assert_eq!(check_slot(&dogbone, &face, MIN_LAND, TOL).unwrap(), None);
    assert_eq!(
        check_slot(&slot(TBONE_LONGER), &face, MIN_LAND, TOL).unwrap(),
        None
    );
}

// Relief design 4.2, 8 (K8): a tab from u = 20 to 30, T's end face at δ = 0.5, length h = 6
// (side 6.5), r = 1.5.

fn roots(style: dogbone::Style, lands: (f64, f64)) -> Vec<Region2> {
    root_reliefs(20.0, 10.0, 0.5, lands, 6.0, &relief(style, 1.5)).unwrap()
}

/// The circle's centre and radius: two half arcs about one centre, counter-clockwise.
fn centre_and_radius(region: &Region2) -> (Point2, f64) {
    let segs = &region.outer.segs;
    assert_eq!(segs.len(), 2, "{segs:?}");
    let Seg2::Arc { center, radius, .. } = segs[0] else {
        panic!("{segs:?}");
    };
    for (s, next) in segs.iter().zip(segs.iter().cycle().skip(1)) {
        let Seg2::Arc {
            center: c,
            radius: rr,
            sweep,
            ..
        } = *s
        else {
            panic!("{s:?}");
        };
        assert_eq!((c, rr), (center, radius), "{segs:?}");
        assert!((sweep - std::f64::consts::PI).abs() < 1e-15, "{s:?}");
        let gap = s.end() - next.start();
        assert!(gap.x.abs() < 1e-12 && gap.y.abs() < 1e-12, "{segs:?}");
    }
    let area = region.signed_area().unwrap().value;
    assert!(
        (area - std::f64::consts::PI * radius * radius).abs() < 1e-9,
        "{area}"
    );
    (center, radius)
}

#[test]
fn root_reliefs_sit_in_both_roots_by_style() {
    let h = 1.5 * std::f64::consts::FRAC_1_SQRT_2;
    // Normal: on the bisector of each root, r/√2 out along T's end face and down the tab.
    // T-bone longer with lands of 20 (> 6.5): bites T's end face, r out along it; shorter
    // bites the tab's sides, r down them.
    for (style, want) in [
        (
            dogbone::Style::Normal,
            [(20.0 - h, 0.5 - h), (30.0 + h, 0.5 - h)],
        ),
        (TBONE_LONGER, [(18.5, 0.5), (31.5, 0.5)]),
        (TBONE_SHORTER, [(20.0, -1.0), (30.0, -1.0)]),
    ] {
        let got = roots(style, (20.0, 20.0));
        assert_eq!(got.len(), 2, "{style:?}");
        for (region, (x, y)) in got.iter().zip(want) {
            let (c, radius) = centre_and_radius(region);
            assert_eq!(radius, 1.5);
            assert!(
                (c.x - x).abs() < 1e-12 && (c.y - y).abs() < 1e-12,
                "{style:?}: {c:?} vs ({x}, {y})"
            );
        }
    }
    // A land of 3 (< 6.5) before the tab makes the tab's side the longer wall at the left root.
    let got = roots(TBONE_LONGER, (3.0, 20.0));
    let (left, _) = centre_and_radius(&got[0]);
    let (right, _) = centre_and_radius(&got[1]);
    assert!(
        (left.x - 20.0).abs() < 1e-12 && (left.y + 1.0).abs() < 1e-12,
        "{left:?}"
    );
    assert!(
        (right.x - 31.5).abs() < 1e-12 && (right.y - 0.5).abs() < 1e-12,
        "{right:?}"
    );
    // An overlap joint's roots sit on P (δ = 0).
    let flat = root_reliefs(
        20.0,
        10.0,
        0.0,
        (20.0, 20.0),
        6.0,
        &relief(TBONE_SHORTER, 1.5),
    )
    .unwrap();
    let (c, _) = centre_and_radius(&flat[1]);
    assert!(
        (c.x - 30.0).abs() < 1e-12 && (c.y + 1.5).abs() < 1e-12,
        "{c:?}"
    );
}

#[test]
fn root_reliefs_off_or_bad_inputs() {
    let mut off = relief(dogbone::Style::Normal, 1.5);
    off.tab_roots = false;
    assert!(root_reliefs(20.0, 10.0, 0.5, (20.0, 20.0), 6.0, &off)
        .unwrap()
        .is_empty());
    let bad = |start, width, level, lands, h, style, r| {
        root_reliefs(start, width, level, lands, h, &relief(style, r)).is_err()
    };
    let n = dogbone::Style::Normal;
    assert!(bad(
        20.0,
        10.0,
        0.5,
        (20.0, 20.0),
        6.0,
        dogbone::Style::Minimal { gap: 0.1 },
        1.5
    ));
    assert!(bad(20.0, 10.0, 0.5, (20.0, 20.0), 6.0, n, 0.0));
    assert!(bad(f64::NAN, 10.0, 0.5, (20.0, 20.0), 6.0, n, 1.5));
    assert!(bad(20.0, 0.0, 0.5, (20.0, 20.0), 6.0, n, 1.5));
    assert!(bad(20.0, 10.0, f64::INFINITY, (20.0, 20.0), 6.0, n, 1.5));
    assert!(bad(20.0, 10.0, 0.5, (-1.0, 20.0), 6.0, n, 1.5));
    assert!(bad(20.0, 10.0, 0.5, (20.0, f64::NAN), 6.0, n, 1.5));
    assert!(bad(20.0, 10.0, 0.5, (20.0, 20.0), -0.5, n, 1.5));
    assert!(bad(20.0, 10.0, 0.5, (20.0, 20.0), f64::NAN, n, 1.5));
    // A land of 0 (a tab at the stretch's end) still gets its reliefs.
    assert_eq!(roots(n, (0.0, 0.0)).len(), 2);
}

/// Relief design 4.2 (O3): a stretch [20, 140] with tabs at 25 and 125, 10 wide, has lands of 5,
/// 90 and 5; tabs that touch or pass a neighbour or the stretch's end get a land of 0. `root_reliefs_for`
/// is `root_reliefs` of the tab's length, thickness plus protrusion.
#[test]
fn tab_lands_and_root_reliefs_for_a_planned_tab() {
    let lands = tab_lands((20.0, 140.0), &[(25.0, 10.0), (125.0, 10.0)]).unwrap();
    assert_eq!(lands, vec![(5.0, 90.0), (90.0, 5.0)]);
    assert_eq!(
        tab_lands((20.0, 40.0), &[(19.0, 10.0), (29.0, 12.0)]).unwrap(),
        vec![(0.0, 0.0), (0.0, 0.0)]
    );
    assert!(tab_lands((20.0, 40.0), &[]).unwrap().is_empty());
    assert!(tab_lands((20.0, f64::NAN), &[(25.0, 10.0)]).is_err());
    assert!(tab_lands((20.0, 40.0), &[(25.0, f64::INFINITY)]).is_err());
    let r = relief(TBONE_SHORTER, 1.5);
    assert_eq!(
        root_reliefs_for(20.0, 10.0, 5.0, 1.0, 0.5, (20.0, 20.0), &r).unwrap(),
        root_reliefs(20.0, 10.0, 0.5, (20.0, 20.0), 6.0, &r).unwrap()
    );
    assert!(root_reliefs_for(20.0, 10.0, 5.0, f64::NAN, 0.5, (20.0, 20.0), &r).is_err());
}

/// Review of PR 24576: a clearance that overflows `2 (c + s) + min_land` to infinity is refused,
/// not handed on as a spacing.
#[test]
fn a_router_spacing_that_overflows_is_refused() {
    assert!(router_g_min(f64::MAX, 0.5, 0.0).is_err());
    assert!(router_g_min(0.1, f64::MAX, f64::MAX).is_err());
    assert!((router_g_min(0.1, 0.5, 0.0).unwrap() - 0.7).abs() < 1e-12);
}

/// Review of PR 24576: a direction within `check_unit`'s tolerance but not exactly unit turns
/// lines and arcs by one rotation, so every arc still meets its lines.
#[test]
fn a_nearly_unit_direction_keeps_the_arcs_on_their_lines() {
    let r = relief(dogbone::Style::Normal, 1.5);
    let e = 1.0 + 5e-10;
    for (dx, dy) in [(e, 0.0), (0.6 * e, 0.8 * e), (0.0, -e)] {
        let d = crate::math::Vec2::new(dx, dy);
        let turned = relieved_slot_outline_along(0.0, 10.0, (0.0, 6.0), 0.1, 0.1, &r, d)
            .unwrap()
            .unwrap();
        let segs = &turned.outer.segs;
        assert_eq!(segs.len(), 8);
        for (s, next) in segs.iter().zip(segs.iter().cycle().skip(1)) {
            let gap = s.end() - next.start();
            assert!(
                gap.x.abs() < 1e-12 && gap.y.abs() < 1e-12,
                "{d:?}: {s:?} -> {next:?}"
            );
        }
        let plain = slot_outline_along(0.0, 10.0, (0.0, 6.0), 0.1, 0.1, d).unwrap();
        let unit = crate::math::Vec2::new(dx / e, dy / e);
        let exact = slot_outline_along(0.0, 10.0, (0.0, 6.0), 0.1, 0.1, unit).unwrap();
        for (s, t) in plain.outer.segs.iter().zip(&exact.outer.segs) {
            let gap = s.start() - t.start();
            assert!(gap.x.abs() < 1e-12 && gap.y.abs() < 1e-12, "{s:?} vs {t:?}");
        }
    }
}

/// Review of PR 24576: a 3.1 mm Longer T-bone on a 3 mm wide tab 6 mm deep with lands of 2 bites
/// both long sides 1.55 mm each, 3.1 mm across 3 mm: the roots meet. A wide tab, a smaller bit
/// or roots off is fine.
#[test]
fn root_reliefs_that_meet_across_a_tab_skip_it() {
    let r = relief(TBONE_LONGER, 1.55);
    let skip =
        |w: f64, r: &SlotRelief| roots_skip_for(20.0, w, 6.0, 0.0, 0.0, (2.0, 2.0), r).unwrap();
    assert_eq!(skip(3.0, &r), Some(TabSkip::RootsMeet));
    assert_eq!(TabSkip::RootsMeet.reason_id(), "roots_meet");
    assert_eq!(skip(3.2, &r), None);
    assert_eq!(skip(3.0, &relief(TBONE_LONGER, 1.4)), None);
    let mut off = r;
    off.tab_roots = false;
    assert_eq!(skip(3.0, &off), None);
    // Normal: the circles stand r/√2 out of each root and meet when W ≤ 2r (1 − 1/√2).
    let normal = relief(dogbone::Style::Normal, 1.5);
    let wide = |w: f64| roots_skip_for(20.0, w, 6.0, 0.0, 0.0, (20.0, 20.0), &normal).unwrap();
    assert_eq!(wide(0.8), Some(TabSkip::RootsMeet));
    assert_eq!(wide(1.0), None);
    // The K8 tab (10 wide, r = 1.5) keeps its roots in every style.
    for style in [dogbone::Style::Normal, TBONE_LONGER, TBONE_SHORTER] {
        assert_eq!(
            roots_skip(20.0, 10.0, &roots(style, (20.0, 20.0))),
            None,
            "{style:?}"
        );
    }
}
