//! Weld tolerances: each value against its formula at two sizes, every pair of joint and
//! deviation either not applying or a finite band with its source, the refusal points (Q227), the
//! user's own value, and the document's family.

use super::*;

const JOINTS: [Joint; 9] =
    [Joint::Fillet, Joint::Butt, Joint::Edge, Joint::Plug, Joint::Resistance, Joint::Fusion, Joint::Stake, Joint::Stud, Joint::Surfacing];

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-12
}

fn fillet(family: Family, level: Level, t: f64, z: f64) -> Band {
    tolerance(family, Joint::Fillet, Deviation::Gap, Sizes { t, reach: Some(z), ..Sizes::default() }, level).unwrap()
}

#[test]
fn a_fillet_s_gap_follows_iso_5817_row_3_2_by_level_and_aws_d1_1() {
    let a = 6.0 / std::f64::consts::SQRT_2;
    // t > 3: B 0.5 + 0.1a max 2, C 0.5 + 0.2a max 3, D 1 + 0.3a max 4; refused past D, whatever the
    // document's level, with no "outside" band before it (29 Nov)
    for (level, want) in [(Level::B, 0.5 + 0.1 * a), (Level::C, 0.5 + 0.2 * a), (Level::D, 1.0 + 0.3 * a)] {
        let b = fillet(Family::Iso, level, 10.0, 6.0);
        assert!(close(b.silent, want), "{level:?}: {}", b.silent);
        assert_eq!(b.outside, None);
        assert!(close(b.refused_past.unwrap(), 1.0 + 0.3 * a), "refused past level D, not past the leg");
        assert!(!b.proposed);
    }
    // the caps: a 30 mm leg's throat 21.2 gives 2.62 / 4.74 / 7.36 before them
    assert!(close(fillet(Family::Iso, Level::B, 10.0, 30.0).silent, 2.0));
    assert!(close(fillet(Family::Iso, Level::C, 10.0, 30.0).silent, 3.0));
    assert!(close(fillet(Family::Iso, Level::C, 10.0, 30.0).refused_past.unwrap(), 4.0));
    // t <= 3: B 0.2 + 0.1a, C 0.3 + 0.1a, D 0.5 + 0.1a, no cap; refused past D
    let a = 2.0;
    let thin = |level| tolerance(Family::Iso, Joint::Fillet, Deviation::Gap, Sizes { t: 2.0, a: Some(a), ..Sizes::default() }, level).unwrap();
    assert!(close(thin(Level::B).silent, 0.4));
    assert!(close(thin(Level::C).silent, 0.5));
    assert!(close(thin(Level::D).silent, 0.7));
    assert!(close(thin(Level::C).refused_past.unwrap(), 0.7));
    // AWS: 1.6 mm (1/16 in) silent, refused past 5 mm, whatever the size
    let b = fillet(Family::Aws, Level::C, 10.0, 4.0);
    assert_eq!((b.silent, b.outside, b.refused_past), (1.6, None, Some(5.0)));
    // no size to read: nothing to say under ISO; AWS's limits need none
    let none = Sizes { t: 5.0, ..Sizes::default() };
    assert_eq!(tolerance(Family::Iso, Joint::Fillet, Deviation::Gap, none, Level::C), None);
    let b = tolerance(Family::Aws, Joint::Fillet, Deviation::Gap, none, Level::C).unwrap();
    assert_eq!((b.silent, b.refused_past), (1.6, Some(5.0)));
}

#[test]
fn a_fillet_s_face_follows_iso_5817_rows_1_10_and_1_20_and_aws_d1_1() {
    let face = |family, deviation, b, level| tolerance(family, Joint::Fillet, deviation, Sizes { t: 10.0, b, ..Sizes::default() }, level);
    let convex = |family, b, level| face(family, Deviation::Convexity, Some(b), level).unwrap();
    // ISO 5817 row 1.10 (503): B 1 + 0.1b max 3, C 1 + 0.15b max 4, D 1 + 0.25b max 5; outside past D
    for (level, want) in [(Level::B, 1.0 + 0.1 * 8.0), (Level::C, 1.0 + 0.15 * 8.0), (Level::D, 1.0 + 0.25 * 8.0)] {
        let b = convex(Family::Iso, 8.0, level);
        assert!(close(b.silent, want), "{level:?}: {}", b.silent);
        assert!(close(b.outside.unwrap(), 3.0) && b.refused_past.is_none() && !b.proposed);
    }
    assert!(close(convex(Family::Iso, 30.0, Level::B).silent, 3.0));
    assert!(close(convex(Family::Iso, 30.0, Level::C).silent, 4.0));
    assert!(close(convex(Family::Iso, 30.0, Level::C).outside.unwrap(), 5.0));
    // AWS D1.1 Figure 7.4 by face width: 1/16 in to 5/16 in, 1/8 in below 1 in, 3/16 in from it
    let inch = 25.4;
    for (w, want) in [(7.9, inch / 16.0), (8.0, inch / 8.0), (25.3, inch / 8.0), (25.4, 3.0 * inch / 16.0)] {
        let b = convex(Family::Aws, w, Level::C);
        assert!(close(b.silent, want) && b.outside == Some(b.silent), "W {w}: {}", b.silent);
    }
    // no face width: nothing to say
    assert_eq!(face(Family::Iso, Deviation::Convexity, None, Level::C), None);
    // a concave face's lost throat: outside past the accuracy of a built bead, both families
    for family in [Family::Iso, Family::Aws] {
        let b = face(family, Deviation::Concavity, None, Level::D).unwrap();
        assert_eq!((b.silent, b.outside, b.refused_past), (ACCURACY, Some(ACCURACY), None));
    }
    // only a fillet's face
    assert_eq!(tolerance(Family::Iso, Joint::Butt, Deviation::Convexity, Sizes { t: 10.0, b: Some(8.0), ..Sizes::default() }, Level::C), None);
    assert_eq!(tolerance(Family::Iso, Joint::Butt, Deviation::Concavity, Sizes::default(), Level::C), None);
}

#[test]
fn a_butt_s_high_low_follows_iso_5817_row_3_1_and_aws_d1_1() {
    let at = |family, t, tube, level| tolerance(family, Joint::Butt, Deviation::Misalignment, Sizes { t, tube, ..Sizes::default() }, level).unwrap();
    assert!(close(at(Family::Iso, 2.0, false, Level::C).silent, 0.2 + 0.15 * 2.0));
    assert!(close(at(Family::Iso, 10.0, false, Level::C).silent, 1.5));
    assert!(close(at(Family::Iso, 40.0, false, Level::C).silent, 4.0));
    assert!(close(at(Family::Iso, 10.0, false, Level::C).outside.unwrap(), 2.5));
    assert!(close(at(Family::Iso, 10.0, true, Level::C).silent, 3.0));
    assert!(close(at(Family::Iso, 4.0, true, Level::B).silent, 2.0));
    assert!(close(at(Family::Aws, 10.0, false, Level::C).silent, 1.0));
    assert!(close(at(Family::Aws, 40.0, false, Level::C).silent, 3.0));
    assert!(close(at(Family::Aws, 20.0, true, Level::C).silent, 4.0));
    assert!(!at(Family::Iso, 10.0, false, Level::C).proposed);
    // an edge stack takes it by analogy
    let edge = tolerance(Family::Iso, Joint::Edge, Deviation::Misalignment, Sizes { t: 10.0, ..Sizes::default() }, Level::C).unwrap();
    assert!(close(edge.silent, 1.5) && edge.proposed);
}

#[test]
fn an_aluminium_weld_follows_iso_10042_rows_1_12_1_13_3_1_and_3_2() {
    let al = Family::IsoAluminium;
    let named = |b: Band| b.source.starts_with("ISO 10042:2018");
    // row 3.2 (617): B 0.5 + 0.1a max 3, C 0.5 + 0.15a max 4, D 1 + 0.2a max 5, no split by t;
    // refused past D
    let a = 6.0 / std::f64::consts::SQRT_2;
    for (level, want) in [(Level::B, 0.5 + 0.1 * a), (Level::C, 0.5 + 0.15 * a), (Level::D, 1.0 + 0.2 * a)] {
        let b = fillet(al, level, 10.0, 6.0);
        assert!(close(b.silent, want) && close(b.refused_past.unwrap(), 1.0 + 0.2 * a) && named(b), "{level:?}: {b:?}");
    }
    // the caps: a 40 mm leg is a 28.3 mm throat, past every level's cap
    assert!(close(fillet(al, Level::B, 10.0, 40.0).silent, 3.0));
    assert!(close(fillet(al, Level::C, 10.0, 40.0).silent, 4.0));
    assert!(close(fillet(al, Level::C, 10.0, 40.0).refused_past.unwrap(), 5.0));
    let thin = tolerance(al, Joint::Fillet, Deviation::Gap, Sizes { t: 2.0, a: Some(2.0), ..Sizes::default() }, Level::C).unwrap();
    assert!(close(thin.silent, 0.8), "no thin-sheet row: {}", thin.silent);
    // row 1.12 (503): 1.5 mm + B 0.1b max 3, C 0.15b max 4, D 0.3b max 5; outside past D
    let convex = |b, level| tolerance(al, Joint::Fillet, Deviation::Convexity, Sizes { t: 10.0, b: Some(b), ..Sizes::default() }, level).unwrap();
    for (level, want) in [(Level::B, 2.3), (Level::C, 2.7), (Level::D, 3.9)] {
        let b = convex(8.0, level);
        assert!(close(b.silent, want) && close(b.outside.unwrap(), 3.9) && named(b), "{level:?}: {b:?}");
    }
    assert!(close(convex(30.0, Level::B).silent, 3.0) && close(convex(30.0, Level::C).outside.unwrap(), 5.0));
    // row 1.13 (5213): still short imperfections only, so a whole-length short throat is outside
    let b = tolerance(al, Joint::Fillet, Deviation::Concavity, Sizes::default(), Level::B).unwrap();
    assert!(b.outside == Some(ACCURACY) && named(b));
    // row 3.1 (507): plates B 0.2t max 2, C 0.3t max 4, D 0.4t max 8; circumferential max 4 / 6 / 10
    let high_low = |t, tube, level| tolerance(al, Joint::Butt, Deviation::Misalignment, Sizes { t, tube, ..Sizes::default() }, level).unwrap();
    for (t, tube, want) in
        [(10.0, false, [2.0, 3.0, 4.0]), (40.0, false, [2.0, 4.0, 8.0]), (40.0, true, [4.0, 6.0, 10.0]), (2.0, false, [0.4, 0.6, 0.8])]
    {
        for (level, want) in [Level::B, Level::C, Level::D].into_iter().zip(want) {
            let b = high_low(t, tube, level);
            assert!(close(b.silent, want) && named(b), "t {t} tube {tube} {level:?}: {}", b.silent);
        }
        assert!(close(high_low(t, tube, Level::B).outside.unwrap(), want[2]));
    }
    // rows ISO 10042 leaves to the others stay the ISO ones
    for (joint, deviation) in [(Joint::Butt, Deviation::Tilt), (Joint::Butt, Deviation::Gap), (Joint::Plug, Deviation::Gap)] {
        let sizes = Sizes { t: 5.0, ..Sizes::default() };
        assert_eq!(tolerance(al, joint, deviation, sizes, Level::C), tolerance(Family::Iso, joint, deviation, sizes, Level::C));
    }
}

#[test]
fn angles_follow_iso_13920_class_b_and_beam_welds_iso_13919_1() {
    let tilt = |joint, l, level| tolerance(Family::Iso, joint, Deviation::Tilt, Sizes { t: 5.0, l, ..Sizes::default() }, level).unwrap();
    assert!(close(tilt(Joint::Butt, None, Level::C).silent, 0.75));
    assert!(close(tilt(Joint::Resistance, Some(700.0), Level::C).silent, 0.5));
    assert!(close(tilt(Joint::Stud, Some(1500.0), Level::C).silent, 20.0 / 60.0));
    for (level, want) in [(Level::B, 1.0), (Level::C, 2.0), (Level::D, 4.0)] {
        let b = tilt(Joint::Fusion, None, level);
        assert!(close(b.silent, want) && b.outside == Some(4.0) && !b.proposed);
        assert_eq!(tilt(Joint::Stake, None, level), b);
    }
    assert_eq!(tolerance(Family::Iso, Joint::Fillet, Deviation::Tilt, Sizes::default(), Level::C), None);
}

#[test]
fn the_other_rows_read_their_sizes_and_name_their_refusal_point() {
    let s = |t, reach| Sizes { t, reach, ..Sizes::default() };
    let gap = |joint, sizes| tolerance(Family::Iso, joint, Deviation::Gap, sizes, Level::C).unwrap();
    // a spot or seam: refused past the thinner sheet, a projection past its height
    assert_eq!(gap(Joint::Resistance, s(1.0, None)).refused_past, Some(1.0));
    assert_eq!(gap(Joint::Resistance, s(1.0, Some(0.6))).refused_past, Some(0.6));
    // fusion and stake: 10 % of the top sheet, refused past the zone's depth
    let b = gap(Joint::Fusion, s(2.0, Some(1.5)));
    assert!(close(b.silent, 0.2) && b.refused_past == Some(1.5) && b.proposed);
    // plug: a notice at any gap (Q122, Q222), outside past AWS's 2 mm, never refused
    let b = gap(Joint::Plug, s(5.0, None));
    assert_eq!((b.silent, b.outside, b.refused_past), (0.0, Some(2.0), None));
    // butt: filled as modelled, outside past twice the thinner part or 20 mm
    assert!(close(gap(Joint::Butt, s(6.0, None)).outside.unwrap(), 12.0));
    assert!(close(gap(Joint::Butt, s(15.0, None)).outside.unwrap(), 20.0));
    assert!(gap(Joint::Butt, s(6.0, None)).proposed, "AWS's correction limit is not a fit-up allowance");
    // W30: refused past that limit too
    assert_eq!((gap(Joint::Butt, s(6.0, None)).refused_past, gap(Joint::Butt, s(15.0, None)).refused_past), (Some(12.0), Some(20.0)));
    // a groove's drift: AWS Figure 5.3's 1/16 in
    let d = tolerance(Family::Aws, Joint::Butt, Deviation::Drift, s(6.0, None), Level::C).unwrap();
    assert!(close(d.silent, 1.5875));
    // overlaps and the stake's offset: the accuracy of a built bead, proposed
    for joint in [Joint::Fillet, Joint::Butt, Joint::Plug, Joint::Resistance, Joint::Stud] {
        let b = tolerance(Family::Aws, joint, Deviation::Overlap, s(3.0, None), Level::C).unwrap();
        assert!(close(b.silent, ACCURACY) && b.proposed, "{joint:?}");
    }
    let b = tolerance(Family::Iso, Joint::Stake, Deviation::Misalignment, s(1.0, None), Level::C).unwrap();
    assert!(close(b.silent, ACCURACY));
}

#[test]
fn every_band_is_finite_with_a_source() {
    let sizes = Sizes { t: 4.0, a: Some(3.0), reach: Some(4.0), l: Some(300.0), tube: false, b: Some(8.0) };
    for family in [Family::Iso, Family::IsoAluminium, Family::Aws, Family::NoLimits] {
        for joint in JOINTS {
            for deviation in Deviation::ALL {
                for level in [Level::B, Level::C, Level::D] {
                    let Some(b) = tolerance(family, joint, deviation, sizes, level) else { continue };
                    let finite = |v: f64| v.is_finite() && v >= 0.0;
                    assert!(finite(b.silent) && b.outside.is_none_or(finite) && b.refused_past.is_none_or(finite), "{joint:?} {deviation:?}");
                    assert!(b.outside.is_none_or(|o| o >= b.silent), "{joint:?} {deviation:?}: outside below silent");
                    assert!(b.refused_past.is_none_or(|r| r >= b.silent), "{joint:?} {deviation:?}: refused within silent");
                    assert!(!b.source.is_empty() && !b.last.is_empty(), "{joint:?} {deviation:?}");
                }
            }
        }
    }
    // the surfacing's one part has no gap, and the plug's walls no drift
    assert_eq!(tolerance(Family::Iso, Joint::Surfacing, Deviation::Gap, sizes, Level::C), None);
    assert_eq!(tolerance(Family::Iso, Joint::Plug, Deviation::Drift, sizes, Level::C), None);
}

#[test]
fn the_user_s_value_replaces_the_silent_band_only() {
    let b = fillet(Family::Iso, Level::C, 10.0, 6.0);
    assert_eq!(b.with_override(None), b);
    let mine = b.with_override(Some(0.4));
    assert_eq!((mine.silent, mine.outside, mine.refused_past), (0.4, b.outside, b.refused_past));
    assert!(mine.user && !b.user);
    assert_eq!((mine.source, mine.proposed), (b.source, b.proposed), "the outside notice still names the standard");
}

#[test]
fn keys_and_families() {
    let keys: Vec<_> = Deviation::ALL.iter().map(|d| d.key()).collect();
    assert_eq!(keys, ["gap", "overlap", "tilt", "drift", "toe", "misalignment", "convexity", "concavity"]);
    assert_eq!(Family::of("aws_a2_4_2020"), Family::Aws);
    assert_eq!(Family::of("iso2553_2019_a"), Family::Iso);
    assert_eq!(Family::of("iso2553_2019_b"), Family::Iso);
    // #40780: a symbol standard without limits of its own gives none, never ISO's, whatever the quality
    for unknown in ["jis_z_3021", "gb_t_324", "gost_2_312", ""] {
        assert_eq!(Family::of(unknown), Family::NoLimits, "{unknown}");
        for quality in [None, Some("ISO 5817-B"), Some("ISO 10042-B")] {
            assert_eq!(Family::of_weld(unknown, quality), Family::NoLimits, "{unknown} {quality:?}");
        }
    }
    // the weld's quality picks ISO 10042's rows in an ISO document only
    assert_eq!(Family::of_weld("iso2553_2019_a", Some("ISO 10042-B")), Family::IsoAluminium);
    assert_eq!(Family::of_weld("iso2553_2019_a", Some("ISO 5817-B")), Family::Iso);
    assert_eq!(Family::of_weld("iso2553_2019_a", None), Family::Iso);
    assert_eq!(Family::of_weld("aws_a2_4_2020", Some("ISO 10042-C")), Family::Aws);
    assert_eq!(Level::default(), Level::C);
}

/// #40780: a design accepts its welds by its symbols' standard's limits, as before, or by ISO 5817
/// or AWS D1.1 whatever the symbols. ISO 10042 for an aluminium weld's quality goes with ISO's, and
/// each choice is told as its document and level.
#[test]
fn the_design_s_choice_picks_the_limits_whatever_the_symbols() {
    use crate::weld::WeldSettings;
    use crate::weld_acceptance::Acceptance::{self, AwsD11, FromSymbols, Iso5817};
    let (iso_b, aluminium) = (Some("ISO 5817-B"), Some("ISO 10042-D"));
    for (symbols, quality, by_symbols, by_iso) in [
        ("iso2553_2019_a", None, (Family::Iso, Some("ISO 5817 C")), (Family::Iso, "ISO 5817 C")),
        ("iso2553_2019_b", iso_b, (Family::Iso, Some("ISO 5817 B")), (Family::Iso, "ISO 5817 B")),
        ("iso2553_2019_a", aluminium, (Family::IsoAluminium, Some("ISO 10042 D")), (Family::IsoAluminium, "ISO 10042 D")),
        ("aws_a2_4_2020", iso_b, (Family::Aws, Some("AWS D1.1")), (Family::Iso, "ISO 5817 B")),
        ("aws_a2_4_2020", aluminium, (Family::Aws, Some("AWS D1.1")), (Family::IsoAluminium, "ISO 10042 D")),
        ("jis_z_3021", None, (Family::NoLimits, None), (Family::Iso, "ISO 5817 C")),
        ("jis_z_3021", aluminium, (Family::NoLimits, None), (Family::IsoAluminium, "ISO 10042 D")),
    ] {
        for (acceptance, want) in [(FromSymbols, by_symbols), (Iso5817, (by_iso.0, Some(by_iso.1))), (AwsD11, (Family::Aws, Some("AWS D1.1")))] {
            let s = WeldSettings { symbol_standard: symbols.into(), quality: quality.map(str::to_owned), acceptance, ..WeldSettings::default() };
            assert_eq!((s.family(), s.judged_by()), want, "{symbols} {quality:?} {acceptance:?}");
            let sizes = Sizes { a: Some(5.0), ..Sizes::default() };
            let gap = |d| s.tolerance(Joint::Fillet, d, sizes, Level::C);
            assert_eq!(gap(Deviation::Gap), tolerance(want.0, Joint::Fillet, Deviation::Gap, sizes, Level::C), "{symbols} {acceptance:?}");
            // the choice is the design's: a weld is saved without it
            assert!(!serde_json::to_string(&s).unwrap().contains("acceptance"));
        }
    }
    for a in Acceptance::ALL {
        assert_eq!(Acceptance::named(a.name()), Some(a));
        assert_eq!(serde_json::to_value(a).unwrap(), a.name());
    }
    assert_eq!((Acceptance::named("iso2553"), Acceptance::default()), (None, FromSymbols));
    // a groove weld's plate offset is held to ISO 5817 level B under AWS symbols too, unless AWS D1.1
    // is chosen
    for (symbols, acceptance, by) in [
        ("iso2553_2019_a", FromSymbols, Some("ISO 5817 B")),
        ("aws_a2_4_2020", FromSymbols, Some("ISO 5817 B")),
        ("aws_a2_4_2020", AwsD11, Some("AWS D1.1")),
        ("jis_z_3021", FromSymbols, None),
    ] {
        let butt = WeldSettings { weld_type: "butt".into(), symbol_standard: symbols.into(), acceptance, ..WeldSettings::default() };
        assert_eq!(butt.judged_by(), by, "{symbols} {acceptance:?}");
    }
    // a type these limits don't judge names none, and none is asked for
    let spot = WeldSettings { weld_type: "spot".into(), acceptance: Iso5817, ..WeldSettings::default() };
    assert_eq!((spot.is_judged(), spot.judged_by()), (false, None));
}

/// #40780: a limit is told with its document and the level it was read at. The gap that refuses a
/// fillet is level D's, whatever the weld's own level; its silent one is the weld's level's.
#[test]
fn a_band_names_its_document_and_level() {
    let sizes = Sizes { t: 10.0, a: Some(5.0), b: Some(8.0), ..Sizes::default() };
    for (family, document) in [(Family::Iso, "ISO 5817:2023 "), (Family::IsoAluminium, "ISO 10042:2018 ")] {
        for (level, name) in [(Level::B, "level B"), (Level::C, "level C"), (Level::D, "level D")] {
            for (joint, deviation) in [
                (Joint::Fillet, Deviation::Gap),
                (Joint::Fillet, Deviation::Convexity),
                (Joint::Fillet, Deviation::Concavity),
                (Joint::Butt, Deviation::Misalignment),
                (Joint::Edge, Deviation::Misalignment),
            ] {
                let b = tolerance(family, joint, deviation, sizes, level).unwrap();
                assert!(b.source.starts_with(document) && b.source.ends_with(name), "{joint:?} {deviation:?} {level:?}: {}", b.source);
                let last = if deviation == Deviation::Concavity { name } else { "level D" };
                assert!(b.last.starts_with(document) && b.last.ends_with(last), "{joint:?} {deviation:?} {level:?}: {}", b.last);
            }
        }
    }
    // AWS D1.1 has no such levels; with no limits chosen no document is named and nothing is outside
    let aws = tolerance(Family::Aws, Joint::Fillet, Deviation::Concavity, sizes, Level::C).unwrap();
    assert!(aws.source.starts_with("AWS D1.1") && !aws.source.contains("ISO"), "{}", aws.source);
    for joint in [Joint::Fillet, Joint::Butt, Joint::Edge] {
        for deviation in [Deviation::Gap, Deviation::Misalignment, Deviation::Convexity, Deviation::Concavity] {
            let Some(b) = tolerance(Family::NoLimits, joint, deviation, sizes, Level::C) else { continue };
            // (a groove is filled as far as it can be bridged, which is no judgement)
            let bridged = joint == Joint::Butt && deviation == Deviation::Gap;
            assert_eq!((b.outside, b.refused_past.is_some()), (None, bridged), "{joint:?} {deviation:?}");
            assert!(!b.source.contains("5817") && !b.source.contains("D1.1") && !b.source.contains("10042"), "{joint:?} {deviation:?}: {}", b.source);
        }
    }
}
