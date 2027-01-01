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
    // AWS: 2 mm (D1.1's metric value of its 1/16 in) silent, refused past 5 mm, whatever the size; on
    // sheet under 4 mm half its thickness (D1.3)
    let b = fillet(Family::Aws, Level::C, 10.0, 4.0);
    assert_eq!((b.silent, b.outside, b.refused_past), (2.0, None, Some(5.0)));
    let b = fillet(Family::Aws, Level::C, 1.5, 4.0);
    assert!(close(b.silent, 0.75) && b.refused_past == Some(5.0) && b.source.starts_with("AWS D1.3:2018"), "{b:?}");
    assert!(close(fillet(Family::Aws, Level::C, 4.0, 4.0).silent, 2.0) && close(fillet(Family::Aws, Level::C, 0.0, 4.0).silent, 2.0));
    // two sheets corner to corner: a quarter, to 11 gauge; past it D1.1's
    for (t, silent, source) in [(2.0, 0.5, "AWS D1.3:2018 Figure 5.2A"), (4.0, 2.0, "AWS D1.1:2025")] {
        let b = tolerance(Family::Aws, Joint::Fillet, Deviation::Gap, Sizes { t, corner: true, ..Sizes::default() }, Level::C).unwrap();
        assert!(close(b.silent, silent) && b.source.starts_with(source), "{t}: {b:?}");
    }
    // no size to read: nothing to say under ISO; AWS's limits need none
    let none = Sizes { t: 5.0, ..Sizes::default() };
    assert_eq!(tolerance(Family::Iso, Joint::Fillet, Deviation::Gap, none, Level::C), None);
    let b = tolerance(Family::Aws, Joint::Fillet, Deviation::Gap, none, Level::C).unwrap();
    assert_eq!((b.silent, b.refused_past), (2.0, Some(5.0)));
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
    // AWS D1.1:2025 Table 7.9 Schedule C by face width: 2 mm to 8 mm, 3 mm below 25 mm, 5 mm from it
    for (w, want) in [(8.0, 2.0), (8.1, 3.0), (24.9, 3.0), (25.0, 5.0)] {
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

/// W30: in a design in inches AWS D1.1:2025's own inch values: a fillet's gap 1/16 and 3/16 in (7.21.1), its convexity 1/16,
/// 1/8 and 3/16 in at faces of 5/16, under 1 and 1 in (Table 7.9), plates off by 1/8 in at most (7.21.3), tubes by
/// 1/4 in (10.23.1), a gap mended by welding to 3/4 in (7.21.4.2). D1.3's t/2 on sheet stays.
#[test]
fn an_inch_design_takes_aws_d1_1_s_inch_values_w30() {
    let inch = 25.4;
    let at = |joint, deviation, sizes| tolerance(Family::AwsInch, joint, deviation, sizes, Level::C).unwrap();
    let thick = |t: f64| Sizes { t, ..Sizes::default() };
    let b = at(Joint::Fillet, Deviation::Gap, thick(10.0));
    assert!(close(b.silent, inch / 16.0) && b.refused_past.is_some_and(|v| close(v, 3.0 * inch / 16.0)), "{b:?}");
    // W31: from 3 in [75 mm] on 5/16 in [8 mm], on backing; not where the thickness is not known
    for (family, from, usual, wide) in [(Family::Aws, 75.0, 5.0, 8.0), (Family::AwsInch, 3.0 * inch, 3.0 * inch / 16.0, 5.0 * inch / 16.0)] {
        for (t, most) in [(from, wide), (from - 0.1, usual), (f64::INFINITY, usual)] {
            let b = tolerance(family, Joint::Fillet, Deviation::Gap, thick(t), Level::C).unwrap();
            assert!(close(b.refused_past.unwrap(), most) && b.source.contains("backing") == (most == wide), "{t}: {b:?}");
            assert!(family == Family::Aws || !b.source.contains(" mm"), "{b:?}");
        }
    }
    // (the words name the value taken: turned into inches, 5 mm would read 0.2 in)
    for corner in [false, true] {
        let sheet = Sizes { corner, ..thick(1.5) };
        let (b, mm) = (at(Joint::Fillet, Deviation::Gap, sheet), tolerance(Family::Aws, Joint::Fillet, Deviation::Gap, sheet, Level::C).unwrap());
        assert!(close(b.silent, if corner { 0.375 } else { 0.75 }) && b.silent == mm.silent, "{b:?}");
        assert!(b.source.contains("at most 3/16 in") && !b.source.contains(" mm") && mm.source.contains("at most 5 mm"), "{b:?} {mm:?}");
    }
    assert!(!at(Joint::Plug, Deviation::Gap, thick(10.0)).source.contains(" mm"));
    for (w, sixteenths) in [(5.0 * inch / 16.0, 1.0), (0.5 * inch, 2.0), (inch, 3.0)] {
        assert!(close(at(Joint::Fillet, Deviation::Convexity, Sizes { b: Some(w), ..thick(10.0) }).silent, sixteenths * inch / 16.0), "{w}");
    }
    assert!(close(at(Joint::Butt, Deviation::Misalignment, thick(2.0 * inch)).silent, inch / 8.0));
    assert!(close(at(Joint::Butt, Deviation::Misalignment, Sizes { tube: true, ..thick(2.0 * inch) }).silent, inch / 4.0));
    assert!(close(at(Joint::Butt, Deviation::Gap, thick(inch)).refused_past.unwrap(), 0.75 * inch));
    // mm, cm, inches, feet
    assert_eq!([1.0, 10.0, inch, 12.0 * inch].map(in_inches), [false, false, true, true]);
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
    // a beam weld, ISO 13919-1 row 3.1: 0.2 + 0.15t to 3 mm; past it B 0.1t max 2, C 0.15t max 2, D
    // 0.25t max 3; circumferential B 0.2t max 2, C 0.3t max 2, D 0.5t max 3. AWS keeps its own
    let beam = |family, t, tube, level| {
        tolerance(family, Joint::Butt, Deviation::Misalignment, Sizes { t, tube, beam: true, ..Sizes::default() }, level).unwrap()
    };
    assert!(close(beam(Family::Iso, 2.0, false, Level::C).silent, 0.5));
    for (level, plate, thick, tube) in [(Level::B, 1.0, 2.0, 1.0), (Level::C, 1.5, 2.0, 1.5), (Level::D, 2.5, 3.0, 2.5)] {
        assert!(close(beam(Family::Iso, 10.0, false, level).silent, plate), "{level:?}");
        assert!(close(beam(Family::Iso, 40.0, false, level).silent, thick), "{level:?}");
        assert!(close(beam(Family::Iso, 5.0, true, level).silent, tube), "{level:?}");
    }
    assert!(close(beam(Family::Iso, 40.0, false, Level::B).outside.unwrap(), 3.0));
    assert_eq!(beam(Family::Aws, 10.0, false, Level::C), at(Family::Aws, 10.0, false, Level::C));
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
    // a resistance spot or seam: told, never refused (no standard gives a limit)
    let b = gap(Joint::Resistance, s(1.0, Some(0.6)));
    assert_eq!((b.silent, b.refused_past), (ACCURACY, None));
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
    // a groove's drift: AWS D1.1:2025 Figure 7.3's 2 mm
    let d = tolerance(Family::Aws, Joint::Butt, Deviation::Drift, s(6.0, None), Level::C).unwrap();
    assert!(close(d.silent, 2.0));
    // overlaps and the stake's offset: the accuracy of a built bead, proposed
    for joint in [Joint::Fillet, Joint::Butt, Joint::Plug, Joint::Resistance, Joint::Stud] {
        let b = tolerance(Family::Aws, joint, Deviation::Overlap, s(3.0, None), Level::C).unwrap();
        assert!(close(b.silent, ACCURACY) && b.proposed, "{joint:?}");
    }
    // a spot nearer an edge than 1.25 d: its standard named, and none for aluminium
    let toe = |family| tolerance(family, Joint::Resistance, Deviation::Toe, s(1.0, None), Level::C);
    assert!(toe(Family::Iso).is_some_and(|b| b.source.starts_with("ISO/DIS 14373") && !b.proposed) && toe(Family::IsoAluminium).is_none());
    let b = tolerance(Family::Iso, Joint::Stake, Deviation::Misalignment, s(1.0, None), Level::C).unwrap();
    assert!(close(b.silent, ACCURACY));
}

/// W645: what an own value left empty stands for. A fillet's gap goes by its throat and the parts' thickness (C: 0.3 +
/// 0.1 a to 3 mm, 0.5 + 0.2 a above): no one number, only its row. Its overlap and its concavity are 0.1 mm at any
/// size; a butt weld's tilt goes by its shorter leg (45' to 20'), but in a laser weld of level B it is 1 degree.
#[test]
fn an_empty_own_value_stands_for_the_standard_s_w645() {
    let weld = |weld_type: &str, quality: Option<&str>| crate::weld::WeldSettings {
        weld_type: weld_type.into(),
        quality: quality.map(str::to_owned),
        // (a value of the user's own is not the standard's)
        tolerances: [("overlap".to_owned(), 5.0)].into(),
        ..Default::default()
    };
    let fillet = weld("fillet", None);
    let (gap, row) = fillet.standard_band(Deviation::Gap).unwrap();
    assert!(gap.is_none() && row.contains("row 3.2"), "{gap:?} {row}");
    assert_eq!([Deviation::Overlap, Deviation::Concavity].map(|d| fillet.standard_band(d).unwrap().0), [Some(ACCURACY); 2]);
    assert_eq!(weld("butt", None).standard_band(Deviation::Tilt).unwrap().0, None);
    assert_eq!(weld("butt", Some("ISO 13919-1-B")).standard_band(Deviation::Tilt).unwrap().0, Some(1.0));
    // every value asked has a row to stand for
    for (weld_type, count) in [("fillet", 4), ("butt", 2), ("edge", 5), ("stud", 4), ("spot", 0), ("surfacing", 0)] {
        let asked = Deviation::judged(weld_type, "v");
        assert_eq!(asked.len(), count, "{weld_type}");
        assert!(asked.iter().all(|&d| weld(weld_type, None).standard_band(d).is_some()), "{weld_type}");
    }
}

#[test]
fn every_band_is_finite_with_a_source() {
    let sizes = Sizes { t: 4.0, a: Some(3.0), reach: Some(4.0), l: Some(300.0), tube: false, beam: false, corner: false, b: Some(8.0) };
    for family in [Family::Iso, Family::IsoAluminium, Family::Aws, Family::AwsInch] {
        for joint in JOINTS {
            for deviation in Deviation::ALL {
                for level in [Level::B, Level::C, Level::D] {
                    let Some(b) = tolerance(family, joint, deviation, sizes, level) else { continue };
                    let finite = |v: f64| v.is_finite() && v >= 0.0;
                    assert!(finite(b.silent) && b.outside.is_none_or(finite) && b.refused_past.is_none_or(finite), "{joint:?} {deviation:?}");
                    assert!(b.outside.is_none_or(|o| o >= b.silent), "{joint:?} {deviation:?}: outside below silent");
                    assert!(b.refused_past.is_none_or(|r| r >= b.silent), "{joint:?} {deviation:?}: refused within silent");
                    assert!(!b.source.is_empty(), "{joint:?} {deviation:?}");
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
    // the weld's quality picks ISO 10042's rows in an ISO document only
    assert_eq!(Family::of_weld("iso2553_2019_a", Some("ISO 10042-B")), Family::IsoAluminium);
    assert_eq!(Family::of_weld("iso2553_2019_a", Some("ISO 5817-B")), Family::Iso);
    assert_eq!(Family::of_weld("iso2553_2019_a", None), Family::Iso);
    assert_eq!(Family::of_weld("aws_a2_4_2020", Some("ISO 10042-C")), Family::Aws);
    assert_eq!(Level::default(), Level::C);
}
