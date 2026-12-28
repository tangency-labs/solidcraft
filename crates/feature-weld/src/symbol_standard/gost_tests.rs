use super::*;
use crate::symbol_drawing::Style;

/// The row has an answer of its own to every question the table has: what reads the table never has to ask whether the
/// standard is GOST.
#[test]
fn the_row_answers_every_question_the_table_has() {
    // (each field by its name: one added to the table does not compile until it is answered here too)
    let Standard {
        name,
        convention,
        limits,
        layout,
        dashed,
        arrow_side_above,
        sign_scale,
        circle,
        sign,
        sign_size,
        edge_closed,
        toes_sign,
        sizes,
        by_leg,
        lengths,
        staggered,
        tail_between,
        rules,
    } = GOST;
    let Sizes { leg, throat, deep, unequal_legs, depth, hole } = sizes;
    let Lengths { count, counted_outside, centres, write, spots } = lengths;
    let Rules { smaller_leg_first, equal_legs_only, no_filling, needs_count, contour_past_angle, finishing, no_size, back_run, tacks, told, drawn } =
        rules;
    let Drawn { line_width, dashes: _, lines_to_centre, signs: _, contours, flag, zed, gap_outside, middles_in_line, lettered_backing, three_sides } =
        drawn;

    assert_eq!((name, convention, limits), ("gost_2_312_72", Convention::Gost2_312_72 { three_sides: false }, Family::Iso));
    assert_eq!((Convention::named(name), convention.standard().name), (Ok(convention), name));
    // a text on the shelf, above it for the arrow side; no dashed line; half an arrowhead (1.1); a circle on lengths too (p. 7)
    assert_eq!(layout, Layout::Text { letters: "ГОСТ " });
    assert!(layout.writes_text() && layout.half_arrow() && layout.round_in_lengths());
    assert_eq!((dashed, convention.identification(), arrow_side_above), (None, None, true));
    // 2.1: signs as high as the digits, the circle 3 to 5 mm across
    let across = 2.0 * circle * sign_scale * Style::default().height_mm;
    assert!((sign_scale - 0.7).abs() < 1e-9 && (3.0..=5.0).contains(&across), "{across}");
    // 2.2: a leg with no letter, never a throat; no pair of legs, no depth and no hole's size is written
    assert_eq!((leg, throat, deep, unequal_legs, depth, hole), ("", None, None, ["", ""], ["", ""], ["", ""]));
    assert!(!edge_closed && no_filling && counted_outside.is_empty(), "no edge weld's sign, and no count anywhere");
    assert_eq!((by_leg, smaller_leg_first, equal_legs_only, toes_sign), (true, false, true, true));
    // Fig. 5: length/pitch and diameter/pitch, no count
    assert_eq!((count, needs_count, centres, staggered), (false, false, true, Staggered::Zed));
    assert_eq!((write(Some("4"), "50", "100"), spots.unwrap()("4", "100")), ("50/100".to_owned(), "/100".to_owned()));
    // no tail: nothing of a back run, tacks or a finishing goes there, and none has a sign on a side
    assert_eq!((tail_between, back_run), ("", BackRun::Tail { after: "back run", before: None }));
    assert!(tacks.is_none() && !contour_past_angle && told.is_some());
    // every method a weld is saved with, none with a letter: that there is one takes the reinforcement off
    assert_eq!(finishing.iter().map(|(method, _)| *method).collect::<Vec<_>>(), crate::symbol_standard::FINISHINGS);
    assert!(finishing.iter().all(|(_, letter)| letter.is_empty()));
    // 2.1: one line width, its own signs for the finish, the site and an open line, every one as high as the digits
    assert_eq!((line_width, lines_to_centre, gap_outside, middles_in_line, lettered_backing), (1.0, true, false, false, false));
    assert_eq!((zed[0], three_sides.map(|[_, _, high]| high)), (0.5, Some(1.0)), "0.5 either side of its middle");
    let marks = contours.unwrap();
    let widths = [Contour::Flush, Contour::ToesBlended, Contour::Convex, Contour::Concave].map(marks.room);
    assert!(widths[0] > 0.0 && widths[1] > 0.0 && widths[2..] == [0.0, 0.0], "{widths:?}");
    let mut site = Vec::new();
    flag(&mut site, 0.0, 0.0, 1.0, 0.1);
    assert!(matches!(site.as_slice(), [Item::Stroke { .. }]), "a line, no pennant: {site:?}");
    // the open line's sign goes with the weld, not with the row
    assert!(convention.of_weld("as_welded", true).on_three_sides() && !convention.on_three_sides());
    for &kind in Kind::SIGNS {
        assert_eq!(sign(kind).is_err(), matches!(kind, Kind::Stud | Kind::Surfacing), "{kind:?}");
        assert!(sign_size(kind, 1.0).is_ok_and(|(w, h)| w > 0.0 && h > 0.0), "{kind:?}");
        // a size is written, or left out on purpose; a backing has none
        let written = matches!(kind, Kind::Fillet | Kind::Spot | Kind::ResistanceSpot | Kind::ResistanceSeam);
        // (a root reinforcement's height is no part of the text: `left_out` names it)
        let none = matches!(kind, Kind::BackingRun | Kind::BackingStrip | Kind::MeltThrough);
        assert_eq!(no_size.contains(&kind), !written && !none, "{kind:?}");
    }
}

/// N6: three lengths of 50, 100 apart, and the circle set on a fillet's symbol by hand: both are taken in GOST (Annex 1, p. 7) and
/// nothing is said to not fit; in ISO 2553 (4.5.2 a) they do not go together, and the symbol stays the weld's.
#[test]
fn all_around_by_hand_goes_on_lengths_in_gost_n6() {
    let by_hand: crate::weld_symbol_by_hand::SymbolByHand =
        serde_json::from_str(r#"{"arrow_side":{"length_mm":50,"count":3,"pitch_mm":100},"all_round":true}"#).unwrap();
    for (standard, fits) in [(GOST.name, true), ("iso2553_2019_a", false)] {
        let s = WeldSettings {
            symbol_standard: standard.into(),
            size: [("z".to_owned(), 6.0)].into(),
            size_by_leg: true,
            symbol_by_hand: Some(by_hand.clone()),
            ..Default::default()
        };
        let own = WeldSettings { symbol_by_hand: None, ..s.clone() }.symbol().unwrap();
        assert_eq!(s.by_hand_refused().is_none(), fits, "{standard}: {:?}", s.by_hand_refused());
        assert_eq!(s.symbol_set_by_hand(own.clone()).all_round, fits, "{standard}");
        assert_eq!(s.symbol_told(&own, 1.0).is_some_and(|told| told.contains("no longer fits")), !fits, "{standard}");
    }
}

/// Both notices the user gets while a text is missing, and what the text leaves to the drawing once both are there.
#[test]
fn what_is_missing_and_what_the_text_leaves_out_is_told() {
    let gost = WeldSettings {
        symbol_standard: GOST.name.into(),
        size: [("z".to_owned(), 6.0)].into(),
        size_by_leg: true,
        joint_standard: Some("5264-80".into()),
        weld_code: Some("Т1".into()),
        ..Default::default()
    };
    let told = |s: &WeldSettings| s.standard_told(&s.symbol().unwrap(), 1.0).join("|");
    let has = |told: &str, what: &str| told.contains(what) && !told.contains('|');
    assert_eq!(told(&gost), "");
    assert!(has(&told(&WeldSettings { joint_standard: None, ..gost.clone() }), "no symbol for this weld: the joint standard's number is not given"));
    assert!(has(&told(&WeldSettings { weld_code: None, ..gost.clone() }), "no symbol for this weld: the weld code is not given"));
    let stud = WeldSettings { weld_type: "stud".into(), size: [("d".to_owned(), 8.0)].into(), size_by_leg: false, ..gost.clone() };
    assert!(has(&told(&stud), "no form"));
    assert!(has(&told(&WeldSettings { extent: Some([5.0, 20.0]), ..gost.clone() }), "no length for a continuous weld"));
    let deep = WeldSettings { size: [("a".to_owned(), 4.0), ("s".to_owned(), 7.0)].into(), size_by_leg: false, ..gost.clone() };
    assert!(has(&told(&deep), "penetration"));
    let v = WeldSettings { weld_type: "butt".into(), size: [("h".to_owned(), 1.0)].into(), size_by_leg: false, both_sides: true, ..gost };
    assert_eq!(told(&v), "");
    let mut other = crate::weld::WeldOtherSide::of(&v);
    other.groove = "u".into();
    assert!(has(&told(&WeldSettings { other_side: Some(other), ..v }), "main weld"));
}

/// Every size and number the text has no place for is named, all in one notice; where a pitch is measured from is our own
/// reading, and told.
#[test]
fn the_sizes_the_text_leaves_out_are_named() {
    let gost = |weld_type: &str, size: &[(&str, f64)]| WeldSettings {
        weld_type: weld_type.into(),
        symbol_standard: GOST.name.into(),
        size: size.iter().map(|(key, v)| ((*key).to_owned(), *v)).collect(),
        size_by_leg: weld_type == "fillet",
        joint_standard: Some("5264-80".into()),
        weld_code: Some("Т1".into()),
        ..Default::default()
    };
    let left = |s: &WeldSettings, symbol: &Weld| {
        let told = s.standard_told(symbol, 1.0);
        let [told] = told.as_slice() else { panic!("{told:?}") };
        told.split_once("Fig. 5) for ").unwrap().1.strip_suffix(": say it in the drawing").unwrap().to_owned()
    };
    let own = |s: &WeldSettings| left(s, &s.symbol().unwrap());
    let plug = gost("plug", &[("s", 6.0)]);
    let hole = |hole| left(&plug, &plug.symbol().unwrap().with_hole(Some(hole), 1.0));
    assert_eq!(hole((20.0, false, None)), "the hole's diameter, the depth of filling");
    assert_eq!(hole((12.0, true, Some(40.0))), "the slot's width, the slot's length, the depth of filling");
    // (a fusion seam: a resistance seam's width is written)
    let seam = WeldSettings { process: Some("135".into()), ..gost("seam", &[("w", 6.0)]) };
    assert_eq!(own(&seam), "the seam's width");
    assert_eq!(left(&seam, &seam.symbol().unwrap().as_stake(Some(4.0), 1.0)), "the stake weld's size");
    assert_eq!(own(&gost("edge", &[("s", 3.0)])), "the edge weld's thickness");
    assert_eq!(own(&WeldSettings { penetration: "partial".into(), ..gost("butt", &[("s", 4.0)]) }), "the groove weld's depth");
    // (the text is there: the root reinforcement is no second weld)
    let high = WeldSettings { root: "melt_through".into(), root_height: Some(1.5), ..gost("butt", &[]) };
    assert_eq!(own(&high), "the root reinforcement's height");
    let insert = WeldSettings { root_insert: Some("consumable".into()), ..gost("butt", &[]) };
    assert_eq!(own(&insert), "the consumable insert");
    let fillet = gost("fillet", &[("z", 6.0)]);
    let concave = WeldSettings { face: "concave".into(), finishing: Some("grinding".into()), ..fillet.clone() };
    assert_eq!(own(&concave), "the concave face, the method of finishing (grinding)");
    let row = WeldSettings { spans: Some(crate::weld::WeldSpans { count: 3, length_mm: 50.0, pitch_mm: 100.0 }), ..fillet };
    let told = row.standard_told(&row.symbol().unwrap(), 1.0);
    assert!(matches!(told.as_slice(), [pitch, left] if pitch.contains("centre to centre") && left.contains("for how many there are:")), "{told:?}");
}
