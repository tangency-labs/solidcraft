use super::*;
use crate::symbol_drawing::{Contour, Drawing, Intermittent, Side, Style, Text, TextRole};
use crate::symbol_standard::FINISHINGS;
use cad_values::{Seg2, Vec2};
use solidcraft_geom::paper::Item;

fn side(kind: Kind, size: Option<Size>) -> WeldSide {
    WeldSide { kind, size, length_mm: None, intermittent: None, contour: None, gap_mm: None, angle_deg: None, fillet: None }
}

fn row(side: WeldSide, length_mm: Option<f64>, count: u16, pitch_mm: f64, staggered: bool) -> WeldSide {
    WeldSide { length_mm, intermittent: Some(Intermittent { count: Some(count), pitch_mm, staggered }), ..side }
}

fn note(arrow_side: Option<WeldSide>, other_side: Option<WeldSide>) -> Weld {
    Weld { arrow_side, other_side, all_round: false, field: false, tail: None }
}

/// Lettering 3.5 high, each letter 0.6 of that wide: 2.1.
fn drawn(note: &Weld, finishing: Option<&str>) -> Result<Drawing> {
    let measure = |text: &str, height: f64| text.chars().count() as f64 * height * 0.6;
    let c = JIS.convention;
    let mut drawing = note.shown(c, 1.0).draw(c, Style::default(), |v| Ok((v.to_string(), v)), measure)?;
    drawing.finish(finishing, measure)?;
    Ok(drawing)
}

fn text(d: &Drawing, role: TextRole) -> &Text {
    d.text.iter().find(|t| t.role == role).unwrap()
}

fn said(d: &Drawing, role: TextRole) -> &str {
    d.text.iter().find(|t| t.role == role).map_or("", |t| t.text.as_str())
}

fn near(p: Vec2, x: f64, y: f64) -> bool {
    (p.x - x).abs() < 1e-6 && (p.y - y).abs() < 1e-6
}

/// Whether a straight line of `d` runs between the two points, either way.
fn has_line(d: &Drawing, [x1, y1]: [f64; 2], [x2, y2]: [f64; 2]) -> bool {
    let strokes = d.items.iter().filter_map(|item| if let Item::Stroke { path, .. } = item { Some(path) } else { None });
    strokes.flatten().any(|seg| match seg {
        Seg2::Line { a, b } => (near(*a, x1, y1) && near(*b, x2, y2)) || (near(*a, x2, y2) && near(*b, x1, y1)),
        _ => false,
    })
}

/// The row has an answer of its own to every question the table has, a line for each sign included: what
/// reads the table never has to ask whether the standard is JIS.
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
    } = JIS;
    let Sizes { leg, throat, deep, unequal_legs, depth, hole } = sizes;
    let Lengths { count, counted_outside, centres, write, spots } = lengths;
    let Rules {
        smaller_leg_first,
        equal_legs_only,
        no_filling,
        needs_count,
        contour_past_angle,
        finishing,
        no_size,
        back_run,
        tacks,
        told,
        drawn,
    } = rules;
    assert!(!equal_legs_only && !no_filling && drawn.line_width == Drawn::ISO.line_width && drawn.contours.is_none() && drawn.three_sides.is_none());

    assert_eq!((name, convention, limits, layout), ("jis_z_3021_2016", Convention::JisZ3021_2016, Family::Iso, Layout::Signs));
    assert_eq!((Convention::named(name), convention.standard().name), (Ok(convention), name));
    // one reference line, no dashed one, the arrow side under it; a groove and its back run on that line too
    assert_eq!((dashed, convention.identification(), arrow_side_above), (None, None, false));
    assert_eq!(back_run, BackRun::Tail { after: "back run", before: Some("backing run") });
    assert_eq!((sign_scale, circle, toes_sign, tail_between), (1.0, 0.3, true, "/"));
    assert_eq!((leg, throat, deep, unequal_legs, depth), ("", Some("a"), Some(["ds", " a"]), ["", "×"], ["(", ")"]));
    // 5.6 and 5.7 (p. 18); every count stands beside the sign (5.3.2.1, p. 16); Table 1 No. 19 (p. 7)
    assert_eq!((hole, counted_outside.is_empty(), edge_closed), (["d", "c"], true, true));
    assert_eq!((by_leg, smaller_leg_first, no_size), (false, true, &[Kind::Stake][..]));
    assert_eq!((count, needs_count, centres, staggered), (true, true, true, Staggered::PartOfSign(-0.5)));
    // Table 5 No. 4.3 (p. 23) and 5.1 (p. 24)
    assert_eq!((write(Some("2"), "50", "150"), spots.unwrap()("3", "50")), ("50(2)-150".to_owned(), "(3)-50".to_owned()));
    let tacks = tacks.unwrap();
    assert_eq!((tacks(Some("4"), "5", None), tacks(None, "5", Some("40"))), ("5(4)".to_owned(), "5, pitch 40".to_owned()));
    // Table 3 No. 14 to 17 (p. 10, 11): a letter for each method a weld is saved with
    assert_eq!(finishing.iter().map(|(method, _)| *method).collect::<Vec<_>>(), FINISHINGS);
    assert_eq!(finishing.iter().map(|(_, letter)| *letter).collect::<String>(), "CGMP");
    assert!(contour_past_angle && told.is_some());
    // every sign: its own, but for the two Table 1 leaves out
    for &kind in Kind::SIGNS {
        let own = match kind {
            Kind::VBroadRootButt => Kind::SingleVButt,
            Kind::BevelBroadRootButt => Kind::SingleBevelButt,
            kind => kind,
        };
        assert_eq!(sign(kind), Ok(own));
        assert!(sign_size(own, 1.0).is_ok_and(|(w, h)| w > 0.0 && h > 0.0), "{kind:?}");
    }
}

/// The sizes and lengths as the document prints them, page by page.
#[test]
fn sizes_and_lengths_are_written_as_in_the_document() {
    use Kind::*;
    let legs = |first_mm, second_mm| Some(Size::UnequalLegs { first_mm, second_mm });
    let hole = |slot| Some(Size::Hole { wide_mm: 22.0, slot, depth_mm: None });
    for (arrow, left, right) in [
        // Table 5 No. 2.1 to 2.3, p. 21
        (side(Fillet, Some(Size::Leg(10.0))), "10", ""),
        (side(Fillet, Some(Size::Throat(7.0))), "a7", ""),
        (side(Fillet, Some(Size::DeepPenetrationThroat { total_mm: 15.0, nominal_mm: 10.0 })), "ds15 a10", ""),
        (side(Fillet, legs(6.0, 10.0)), "6×10", ""),
        (side(Fillet, legs(10.0, 6.0)), "6×10", ""),
        (side(Fillet, legs(6.0, 6.0)), "6", ""),
        // Figure A.1, p. 31
        (row(side(Fillet, Some(Size::Throat(5.0))), Some(100.0), 4, 200.0, false), "a5", "100(4)-200"),
        // a weld's depth is never bare, which would be the groove's (No. 1.2, p. 19; No. 1.6 and 1.7, p. 20)
        (side(SquareButt, Some(Size::ButtPenetration(8.0))), "(8)", ""),
        (side(SingleVButt, Some(Size::ButtPenetration(8.0))), "(8)", ""),
        (side(VBroadRootButt, Some(Size::ButtPenetration(8.0))), "(8)", ""),
        (side(FlareVButt, Some(Size::ButtPenetration(8.0))), "(8)", ""),
        (side(FlareBevelButt, Some(Size::ButtPenetration(8.0))), "(8)", ""),
        // No. 4.3, p. 23; 5.1 and 5.2, p. 24; 6.1, p. 25
        (row(side(Plug, None), Some(50.0), 2, 150.0, false), "", "50(2)-150"),
        (row(side(Plug, hole(true)), Some(50.0), 2, 150.0, false), "c22", "50(2)-150"),
        // 5.7, p. 18; No. 4.1, p. 23
        (WeldSide { length_mm: Some(50.0), ..side(Plug, hole(true)) }, "c22", "50"),
        // 5.6 and 5.11, p. 18: plugs in round holes and studs in a row
        (row(side(Plug, hole(false)), None, 3, 150.0, false), "d22", "(3)-150"),
        (row(side(Stud, Some(Size::Nominal(16.0))), None, 3, 150.0, false), "16", "(3)-150"),
        (row(side(ResistanceSpot, Some(Size::Nominal(6.0))), None, 3, 50.0, false), "6", "(3)-50"),
        (row(side(Spot, Some(Size::Nominal(10.0))), None, 3, 50.0, false), "10", "(3)-50"),
        (row(side(ResistanceSeam, Some(Size::Nominal(10.0))), Some(50.0), 2, 100.0, false), "10", "50(2)-100"),
        // a stake weld's size has no rule: the sign alone
        (side(Stake, Some(Size::Nominal(4.0))), "", ""),
    ] {
        let d = drawn(&note(Some(arrow.clone()), None), None).unwrap();
        assert_eq!((said(&d, TextRole::Size(Side::Arrow)), said(&d, TextRole::Length(Side::Arrow))), (left, right), "{arrow:?}");
    }
    // lengths without their number have no form, and none is made up
    let mut uncounted = row(side(Fillet, Some(Size::Leg(5.0))), Some(30.0), 3, 90.0, false);
    uncounted.intermittent = Some(Intermittent { count: None, pitch_mm: 90.0, staggered: false });
    assert!(drawn(&note(Some(uncounted), None), None).is_err());
}

/// Figure A.1 (p. 31): the size left of the sign under the line, the lengths right of it, no second line.
/// "a5" is 4.2 wide, so the sign stands at 3 x 3.5 + 4.2 = 14.7, the size at 14.7 - 3.5 - 4.2 = 7 and the
/// lengths at 14.7 + 3.5 + 3.5 = 21.7, both 1.25 x 3.5 = 4.375 down.
#[test]
fn a_fillet_hangs_under_the_one_line_with_its_lettering() {
    let d = drawn(&note(Some(row(side(Kind::Fillet, Some(Size::Throat(5.0))), Some(100.0), 4, 200.0, false)), None), None).unwrap();
    assert!(near(text(&d, TextRole::Size(Side::Arrow)).baseline, 7.0, -4.375));
    assert!(near(text(&d, TextRole::Length(Side::Arrow)).baseline, 21.7, -4.375));
    assert!(has_line(&d, [14.7, 0.0], [14.7, -3.5]), "its upright on the left");
    assert_eq!(d.items.len(), 2, "the line and the sign");
}

/// Table 1 No. 3 and 5 (p. 5, 6): no sign for a broad root face. The V is 3.5 wide and 3.5 x sqrt(3) / 2 =
/// 3.031089 deep with its point on the line, 10.5 along; the bevel 2.625 wide.
#[test]
fn a_broad_root_face_is_drawn_as_a_v_or_a_bevel() {
    let y = drawn(&note(Some(side(Kind::VBroadRootButt, None)), None), None).unwrap();
    assert!(has_line(&y, [10.5, -3.031_088_913], [12.25, 0.0]) && has_line(&y, [12.25, 0.0], [14.0, -3.031_088_913]), "{y:?}");
    let half = drawn(&note(Some(side(Kind::BevelBroadRootButt, None)), None), None).unwrap();
    assert!(has_line(&half, [10.5, 0.0], [10.5, -3.031_088_913]) && has_line(&half, [10.5, 0.0], [13.125, -3.031_088_913]), "{half:?}");
}

/// Table 5 No. 2.6 (p. 22) and 1.5 (p. 20): no "Z" across the line; the lower sign and its lettering stand
/// half a sign to the right of the upper one's, uprights on the left. The fillets are 3.5 wide, at 14.7 and
/// 12.95 (a "10" is 4.2), their lengths 7 on; the squares 1.75 wide, at 10.5 and 9.625.
#[test]
fn staggered_signs_are_shifted_and_have_no_z() {
    let fillet = row(side(Kind::Fillet, Some(Size::Leg(10.0))), Some(30.0), 3, 90.0, true);
    let d = drawn(&note(Some(fillet.clone()), Some(fillet)), None).unwrap();
    assert!(has_line(&d, [14.7, 0.0], [14.7, -3.5]) && has_line(&d, [12.95, 0.0], [12.95, 3.5]), "{d:?}");
    let (arrow, other) = (text(&d, TextRole::Length(Side::Arrow)), text(&d, TextRole::Length(Side::Other)));
    // (5.3.2.3, p. 17: neither side's is left out)
    assert_eq!((arrow.text.as_str(), other.text.as_str()), ("30(3)-90", "30(3)-90"));
    assert!(near(arrow.baseline, 21.7, -4.375) && near(other.baseline, 19.95, 0.875), "{d:?}");
    assert_eq!(d.items.len(), 3, "the line and the two signs");
    let square = row(side(Kind::SquareButt, None), Some(30.0), 3, 90.0, true);
    let d = drawn(&note(Some(square.clone()), Some(square)), None).unwrap();
    for (x, y) in [(10.5, -3.5), (12.25, -3.5), (9.625, 3.5), (11.375, 3.5)] {
        assert!(has_line(&d, [x, 0.0], [x, y]), "{x}: {d:?}");
    }
}

/// Table 3 No. 16 (p. 11): outwards from the line the gap, the angle, the flat bar and an M. The V is
/// 3.031089 deep with its middle at 12.25. The angle, 0.7 x 3.5 high, is centred 0.55 x 3.5 past the V: its
/// baseline is at -(3.031089 + 1.925 + 0.8575). The bar stands 2 - 1.5 x sqrt(3) / 2 = 0.700962 times 3.5
/// past the V and the angle's 2.45, 0.75 x 3.5 either side of the middle. The M, 2.1 wide, is centred
/// (0.7 + 0.7) x 3.5 = 4.9 past them: its baseline is another 0.35 x 3.5 = 1.225 down.
#[test]
fn a_finishing_letter_stands_past_the_contour_and_the_angle_within_it() {
    let v = WeldSide { contour: Some(Contour::Flush), gap_mm: Some(5.0), angle_deg: Some(45.0), ..side(Kind::SingleVButt, None) };
    let n = note(Some(v), None);
    let d = drawn(&n, Some("machining")).unwrap();
    let (angle, letter) = (text(&d, TextRole::Angle(Side::Arrow)), text(&d, TextRole::Finishing(Side::Arrow)));
    assert_eq!((said(&d, TextRole::Gap(Side::Arrow)), angle.text.as_str(), letter.text.as_str()), ("5", "45°", "M"));
    assert!((angle.baseline.y + 5.813_588_913).abs() < 1e-6, "{angle:?}");
    assert!(has_line(&d, [9.625, -7.934_455_543], [14.875, -7.934_455_543]), "{d:?}");
    assert!(near(letter.baseline, 11.2, -11.606_088_913), "{letter:?}");
    // none set: no letter, and nothing left where it would stand
    assert!(!drawn(&n, None).unwrap().text.iter().any(|t| matches!(t.role, TextRole::Finishing(_))));
}

/// Table 3 No. 14 (p. 10): a C beside the arc of a concave fillet of 12 x 20, on its outer side. "12×20" is
/// 10.5 wide, so the sign stands at 21 and its face's middle at (22.75, -1.75); the letter is centred 4.9
/// out along the diagonal, 3.464823 each way.
#[test]
fn a_fillet_s_finishing_letter_stands_beside_its_contour() {
    let size = Some(Size::UnequalLegs { first_mm: 20.0, second_mm: 12.0 });
    let concave = WeldSide { contour: Some(Contour::Concave), ..side(Kind::Fillet, size) };
    let d = drawn(&note(Some(concave.clone()), None), Some("chipping")).unwrap();
    assert_eq!(said(&d, TextRole::Size(Side::Arrow)), "12×20");
    let letter = text(&d, TextRole::Finishing(Side::Arrow));
    assert_eq!(letter.text, "C");
    assert!(near(letter.baseline, 22.75 + 3.464_823_228 - 1.05, -1.75 - 3.464_823_228 - 1.225), "{letter:?}");
    // a face with no contour sign has nothing for the letter to stand by (4.5.1.A, p. 9)
    let plain = drawn(&note(Some(WeldSide { contour: None, ..concave }), None), Some("chipping")).unwrap();
    assert_eq!(said(&plain, TextRole::Finishing(Side::Arrow)), "");
}

/// What JIS has no sign for is told, and what it writes as asked is not.
#[test]
fn what_jis_has_no_sign_for_is_told() {
    let weld = |weld_type: &str, size: &[(&str, f64)]| WeldSettings {
        weld_type: weld_type.into(),
        symbol_standard: JIS.name.into(),
        size: size.iter().map(|(key, v)| ((*key).to_owned(), *v)).collect(),
        ..Default::default()
    };
    let told = |s: &WeldSettings, mm: f64| s.standard_told(&s.symbol().unwrap(), mm).join("|");
    let has = |told: &str, what: &str| told.contains(what) && !told.contains('|');
    let fillet = weld("fillet", &[("z", 5.0)]);
    let fillet = WeldSettings { size_by_leg: true, ..fillet };
    assert_eq!(told(&fillet, 1.0), "");
    assert!(has(&told(&fillet, 25.4), "inches"));
    let legs = weld("fillet", &[("z1", 6.0), ("z2", 10.0)]);
    assert!(has(&told(&legs, 1.0), "smaller leg first"));
    assert_eq!(told(&WeldSettings { tail_text: Some("6 on the web".into()), ..legs.clone() }, 1.0), "");
    // a note about something else does not say it: neither no number, nor another that has a 6 in it
    for note in ["PWHT", "16 h at 600 °C"] {
        assert!(has(&told(&WeldSettings { tail_text: Some(note.into()), ..legs.clone() }, 1.0), "smaller leg first"), "{note}");
    }
    let y = WeldSettings { groove: "y".into(), ..weld("butt", &[("h", 1.0)]) };
    assert!(has(&told(&y, 1.0), "broad root face"));
    let flare = WeldSettings { groove: "flare_v".into(), ..weld("butt", &[("h", 1.0)]) };
    assert!(has(&told(&flare, 1.0), "flare weld's depth"));
    let v = WeldSettings { penetration: "partial".into(), ..weld("butt", &[("h", 1.0), ("s", 4.0)]) };
    assert!(has(&told(&v, 1.0), "depth of the groove"));
    assert!(has(&told(&WeldSettings { tail_text: Some("PWHT".into()), ..v }, 1.0), "depth of the groove"), "whatever the note is about");
    let seam = weld("seam", &[("w", 6.0)]);
    let stake = seam.symbol().unwrap().as_stake(Some(4.0), 1.0);
    assert!(has(&seam.standard_told(&stake, 1.0).join("|"), "stake weld's size"));
    let plug = weld("plug", &[("h", 1.0)]);
    assert!(has(&plug.standard_told(&plug.symbol().unwrap().as_hole_shut(), 1.0).join("|"), "hole welded shut"));
    // a finishing: with no contour, and in a standard without letters for it
    let ground = WeldSettings { finishing: Some("grinding".into()), ..fillet };
    assert_eq!(told(&ground, 1.0), "", "the default face is convex, and has a contour sign");
    assert!(has(&told(&WeldSettings { face: "standard".into(), ..ground.clone() }, 1.0), "contour"));
    let iso = WeldSettings { symbol_standard: "iso2553_2019_a".into(), ..ground.clone() };
    assert!(has(&told(&iso, 1.0), "no letter"));
    assert!(ground.validate().is_ok() && WeldSettings { finishing: Some("G".into()), ..ground }.validate().is_err());
}

/// 5.7 (p. 18), Table 5 No. 4.1 and 4.2 (p. 23): one slot of 22 x 50, as it is read from the parts, has its length to
/// the right, filled full or 6 deep; a row keeps the lengths it has, and a round hole has none. Slots of different
/// lengths have none to write, which is told.
#[test]
fn a_lone_slot_has_its_length_to_the_right_of_the_sign() {
    let weld = WeldSettings { weld_type: "plug".into(), symbol_standard: JIS.name.into(), size: Default::default(), ..Default::default() };
    let own = weld.symbol().unwrap();
    let has = |n: &Weld, want: [&str; 2]| {
        let d = drawn(n, None).unwrap();
        assert_eq!([said(&d, TextRole::Size(Side::Arrow)), said(&d, TextRole::Length(Side::Arrow))], want, "{n:?}");
        d
    };
    let full = own.clone().with_hole(Some((22.0, true, Some(50.0))), 1.0);
    has(&full, ["c22", "50"]);
    assert!(weld.standard_told(&full, 1.0).is_empty());
    let part = WeldSettings { size: [("s".to_owned(), 6.0)].into(), ..weld.clone() };
    let d = has(&part.symbol().unwrap().with_hole(Some((22.0, true, Some(50.0))), 1.0), ["c22", "50"]);
    assert!(d.text.iter().any(|t| t.text == "6"), "{d:?}");
    let round = own.clone().with_hole(Some((22.0, false, None)), 1.0);
    has(&round, ["d22", ""]);
    assert!(weld.standard_told(&round, 1.0).is_empty());
    let laid = Weld { arrow_side: own.arrow_side.clone().map(|side| row(side, Some(48.0), 2, 150.0, false)), ..own.clone() };
    has(&laid.with_hole(Some((22.0, true, Some(50.0))), 1.0), ["c22", "48(2)-150"]);
    let unlike = own.with_hole(Some((22.0, true, None)), 1.0);
    has(&unlike, ["c22", ""]);
    assert!(matches!(weld.standard_told(&unlike, 1.0).as_slice(), [told] if told.contains("slot's length")));
}

/// A tack's lengths in the tail: ISO's "5 (35)" would be 35 tacks to a reader of JIS.
#[test]
fn tacks_lengths_are_written_with_the_pitch_by_its_name() {
    let tack = |mode: &str, size: [(&str, f64); 2]| WeldSettings {
        weld_type: "tack".into(),
        tack_mode: mode.into(),
        symbol_standard: JIS.name.into(),
        size: size.into_iter().map(|(key, v)| (key.to_owned(), v)).collect(),
        ..Default::default()
    };
    let tail = |s: &WeldSettings| s.symbol().unwrap().tail.unwrap();
    assert_eq!(tail(&tack("pitch", [("l", 5.0), ("e", 40.0)])), "tack 5, pitch 40");
    assert_eq!(tail(&tack("count", [("l", 5.0), ("n", 4.0)])), "tack 5(4)");
}
