use super::*;
use cad_geom::det::DetMath;
use solidcraft_geom::paper::{Group, ObjectKind, Scene};
use solidcraft_math::prelude::*;

fn fillet(size: f64) -> WeldSide {
    WeldSide {
        kind: Kind::Fillet,
        size: Some(Size::Leg(size)),
        length_mm: Some(50.0),
        intermittent: None,
        contour: None,
        gap_mm: None,
        angle_deg: None,
        fillet: None,
        groove_depth_mm: None,
    }
}

/// W878: what lies in the root, letters 3.5 high, the V 3.5 wide from x = 3 x 3.5 = 10.5, so its middle at 12.25. A
/// spacer's box is 0.8 x 3.5 = 2.8 wide (10.85 to 13.65) and 0.6 x 3.5 = 2.1 high on the middle of the line, which stops at
/// it; the two Vs stand on it, their points at 1.05. An insert's square is 2.1 wide (11.2 to 13.3) on the side away from
/// the V: from the line up in ISO B, from the dashed line at -0.6 x 3.5 = -2.1 down in ISO A. A fillet has neither, nor has a
/// V with a backing run behind it an insert.
#[test]
fn a_spacer_and_an_insert_have_their_signs_w878() {
    let v = WeldSide { kind: Kind::SingleVButt, size: None, length_mm: None, ..fillet(5.0) };
    let note = |arrow: &WeldSide, other: Option<&WeldSide>| Weld {
        arrow_side: Some(arrow.clone()),
        other_side: other.cloned(),
        all_round: false,
        field: false,
        tail: None,
    };
    let below = Convention::Iso2553_2019A { identification: IdentificationLine::Below };
    // each stroke's straight lines, [x, y] to [x, y]
    let lines = |weld: &Weld, root: Option<RootSign>, convention: Convention| -> Vec<Vec<[f64; 4]>> {
        let measure = |text: &str, h: f64| text.chars().count() as f64 * h * 0.6;
        let drawing = weld.draw_with_root(root, convention, Style::default(), &[], |v| Ok((v.to_string(), v)), measure).unwrap();
        let line = |seg: &Seg2| match seg {
            Seg2::Line { a, b } => Some([a.x, a.y, b.x, b.y]),
            _ => None,
        };
        let strokes = drawing.items.iter().filter_map(|item| match item {
            Item::Stroke { path, .. } => Some(path.iter().filter_map(line).collect()),
            _ => None,
        });
        strokes.collect()
    };
    let near = |got: &[f64; 4], want: [f64; 4]| got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-9);
    let has = |strokes: &[Vec<[f64; 4]>], want: [f64; 4]| strokes.iter().flatten().any(|got| near(got, want));

    let both = note(&v, Some(&v));
    let strokes = lines(&both, Some(RootSign::Spacer), Convention::Iso2553_2019B);
    assert!(near(&strokes[0][0], [0.0, 0.0, 10.85, 0.0]), "the line stops at the box: {strokes:?}");
    for want in [[10.85, -1.05, 10.85, 1.05], [10.85, 1.05, 13.65, 1.05], [13.65, 1.05, 13.65, -1.05], [13.65, -1.05, 10.85, -1.05]] {
        assert!(has(&strokes, want), "{want:?}: {strokes:?}");
    }
    for point in [-1.05, 1.05] {
        let stands = strokes.iter().flatten().any(|[_, _, x, y]| (x - 12.25).abs() < 1e-9 && (y - point).abs() < 1e-9);
        assert!(stands, "a V's point at {point}: {strokes:?}");
    }

    let one = note(&v, None);
    for (convention, foot, top) in [(Convention::Iso2553_2019B, 0.0, 2.1), (below, -2.1, -4.2)] {
        let strokes = lines(&one, Some(RootSign::Insert), convention);
        for want in [[11.2, foot, 11.2, top], [11.2, top, 13.3, top], [13.3, top, 13.3, foot], [13.3, foot, 11.2, foot]] {
            assert!(has(&strokes, want), "{convention:?} {want:?}: {strokes:?}");
        }
    }

    let run = WeldSide { kind: Kind::BackingRun, ..v.clone() };
    let round = WeldSide { length_mm: None, ..fillet(5.0) };
    for (weld, root) in [(note(&round, None), RootSign::Spacer), (note(&round, None), RootSign::Insert), (note(&v, Some(&run)), RootSign::Insert)] {
        assert_eq!(lines(&weld, Some(root), Convention::Iso2553_2019B), lines(&weld, None, Convention::Iso2553_2019B), "{root:?}");
    }
}

/// A groove's root gap inside its sign, on one side of the line only, and its included angle
/// outside it on both (ISO 2553:2019 6.2, 6.3): a double V of 50 and 60 degrees, 2.04 apart, the gap as
/// given (W549: it was 2). A gap of nothing is left off, and neither is taken by a fillet.
#[test]
fn a_groove_sign_carries_its_root_gap_and_included_angles() {
    let v = WeldSide { kind: Kind::SingleVButt, size: None, length_mm: None, ..fillet(5.0) };
    let mut n = Weld { arrow_side: Some(v.clone()), other_side: Some(v), all_round: false, field: false, tail: None };
    n.mark_groove(Some(2.04), [Some(50.0), Some(60.0)]);
    for c in [Convention::Iso2553_2019B, Convention::AwsA2_4_2020] {
        let d = draw(&n, c);
        assert_eq!(label(&d, TextRole::Gap(Side::Arrow)).text, "2.04");
        assert!(!d.text.iter().any(|t| t.role == TextRole::Gap(Side::Other)), "on one side only");
        let (arrow, other) = (label(&d, TextRole::Angle(Side::Arrow)), label(&d, TextRole::Angle(Side::Other)));
        assert_eq!((arrow.text.as_str(), other.text.as_str()), ("50°", "60°"));
        assert!(arrow.baseline.y < label(&d, TextRole::Gap(Side::Arrow)).baseline.y && other.baseline.y > 0.0, "outside the sign");
    }
    assert!(n.text().unwrap().contains("root gap=2.04 mm, included angle=50 degrees"));
    n.mark_groove(Some(0.0), [None, None]);
    assert!(n.arrow_side.as_ref().is_some_and(|s| s.gap_mm.is_none() && s.angle_deg.is_none()));
    let mut f = Weld { arrow_side: Some(fillet(5.0)), other_side: None, all_round: false, field: false, tail: None };
    f.mark_groove(Some(2.0), [Some(50.0), None]);
    assert_eq!(f.arrow_side, Some(fillet(5.0)), "a fillet has no groove");
    assert!(WeldSide { gap_mm: Some(2.0), ..fillet(5.0) }.validate().is_err());
}

/// A groove's depth stands left of its weld size under AWS: the two examples of Modern Welding
/// (12th ed.) Fig. 3-30, 13 deep welded 13 deep, and 10 deep on both sides of a 25 plate welded
/// 16 deep. A weld may also reach less deep than its groove. ISO writes the weld's depth alone, its
/// drawing the same with a groove depth as without.
#[test]
fn a_groove_s_depth_stands_left_of_its_weld_size_under_aws_only() {
    let side = |kind: &str, groove: Option<f64>, weld: f64| -> WeldSide {
        let mut v = serde_json::json!({"kind": kind, "size": {"kind": "butt_penetration", "mm": weld}, "length_mm": null, "intermittent": null, "contour": null});
        if let Some(groove) = groove {
            v["groove_depth_mm"] = groove.into();
        }
        serde_json::from_value(v).unwrap()
    };
    let weld =
        |arrow: WeldSide, other: Option<WeldSide>| Weld { arrow_side: Some(arrow), other_side: other, all_round: false, field: false, tail: None };
    let iso = [a(IdentificationLine::Below), a(IdentificationLine::Above), Convention::Iso2553_2019B];
    for kind in ["single_v_butt", "single_bevel_butt", "v_broad_root_butt", "bevel_broad_root_butt", "single_u_butt", "single_j_butt"] {
        let one = weld(side(kind, Some(13.0), 13.0), None);
        assert_eq!(label(&draw(&one, Convention::AwsA2_4_2020), TextRole::Size(Side::Arrow)).text, "13(13)", "{kind}");
        for c in iso {
            assert_eq!(draw(&one, c), draw(&weld(side(kind, None, 13.0), None), c), "{kind}");
        }
    }
    let v = |groove, weld| side("single_v_butt", groove, weld);
    let both = draw(&weld(v(Some(10.0), 16.0), Some(v(Some(10.0), 16.0))), Convention::AwsA2_4_2020);
    for side in [Side::Arrow, Side::Other] {
        assert_eq!(label(&both, TextRole::Size(side)).text, "10(16)");
    }
    // a deeper groove than its weld on one side, none given on the other
    let mixed = weld(v(Some(10.0), 7.5), Some(v(None, 7.5)));
    let d = draw(&mixed, Convention::AwsA2_4_2020);
    assert_eq!((label(&d, TextRole::Size(Side::Arrow)).text.as_str(), label(&d, TextRole::Size(Side::Other)).text.as_str()), ("10(7.5)", "(7.5)"));
    // ISO A draws two sides alike with no dashed line, whatever their grooves' depths
    for c in iso {
        assert_eq!(draw(&mixed, c), draw(&weld(v(None, 7.5), Some(v(None, 7.5))), c));
    }
    // the profile's number format writes both
    let comma = |n: f64| Ok((format!("{n:.1}").replace('.', ","), (n * 10.0).round() / 10.0));
    let d = mixed.draw(Convention::AwsA2_4_2020, Style::default(), comma, metric).unwrap();
    assert_eq!(label(&d, TextRole::Size(Side::Arrow)).text, "10,0(7,5)");
    assert!(mixed.text().unwrap().starts_with("arrow: single-V butt, butt penetration=7.5 mm, groove depth=10 mm; other: single-V butt"));
    // none given saves nothing, so an older record reads and saves as it did
    let saved = |s: &WeldSide| serde_json::to_value(s).unwrap();
    assert!(saved(&v(None, 7.5)).get("groove_depth_mm").is_none());
    assert_eq!(saved(&v(Some(10.0), 7.5))["groove_depth_mm"], 10.0);
}

/// A weld edited apart from its groove keeps the depth given with its symbol: the symbol built again
/// takes it on the side and for the groove it was given for, while that side has a weld size.
#[test]
fn a_symbol_built_again_keeps_the_groove_depths_given() {
    let v = |size, depth| WeldSide { kind: Kind::SingleVButt, size, length_mm: None, groove_depth_mm: depth, ..fillet(5.0) };
    let weld = |arrow, other| Weld { arrow_side: Some(arrow), other_side: other, all_round: false, field: false, tail: None };
    let size = |mm| Some(Size::ButtPenetration(mm));
    let given = weld(v(size(16.0), Some(10.0)), Some(v(size(7.0), None))).groove_depths();
    let kept = |mut built: Weld| {
        built.keep_groove_depths(given);
        built.validate().unwrap();
        [built.arrow_side, built.other_side].map(|side| side.and_then(|s| s.groove_depth_mm))
    };
    assert_eq!(kept(weld(v(size(14.0), None), Some(v(size(7.0), None)))), [Some(10.0), None]);
    let both = weld(v(size(16.0), Some(10.0)), Some(v(size(7.0), Some(6.0)))).groove_depths();
    let mut built = weld(v(size(14.0), None), Some(v(size(8.0), None)));
    built.keep_groove_depths(both);
    assert_eq!(built.groove_depths(), [Some((Kind::SingleVButt, 10.0)), Some((Kind::SingleVButt, 6.0))]);
    assert_eq!(kept(weld(v(None, None), None)), [None, None], "welded through: no size to stand beside");
    assert_eq!(kept(weld(WeldSide { kind: Kind::SingleJButt, ..v(size(16.0), None) }, None)), [None, None], "another groove");
    assert_eq!(kept(weld(fillet(5.0), None)), [None, None]);
}

/// A groove depth is a cut groove's, beside its weld size, and a dimension like any other.
#[test]
fn a_groove_depth_needs_a_prepared_groove_and_its_weld_size() {
    for kind in EVERY_KIND {
        let side = WeldSide { kind, size: Some(Size::ButtPenetration(5.0)), length_mm: None, groove_depth_mm: Some(4.0), ..fillet(5.0) };
        let prepared = kind.is_butt() && !matches!(kind, Kind::SquareButt | Kind::FlareVButt | Kind::FlareBevelButt);
        assert_eq!(side.validate().is_ok(), prepared, "{kind:?}");
    }
    let v = WeldSide { kind: Kind::SingleVButt, size: None, length_mm: None, groove_depth_mm: Some(4.0), ..fillet(5.0) };
    assert!(v.validate().is_err(), "no weld size beside it");
    let v = WeldSide { size: Some(Size::ButtPenetration(5.0)), ..v };
    for wrong in [0.0, -4.0, f64::NAN, f64::INFINITY, 100_001.0] {
        assert!(WeldSide { groove_depth_mm: Some(wrong), ..v.clone() }.validate().is_err(), "{wrong}");
    }
    // one that rounds to nothing on the drawing is refused there, as every dimension is
    let small =
        Weld { arrow_side: Some(WeldSide { groove_depth_mm: Some(0.01), ..v }), other_side: None, all_round: false, field: false, tail: None };
    let whole = |value: f64| Ok((format!("{value:.0}"), value.round()));
    assert!(small.draw(Convention::AwsA2_4_2020, Style::default(), whole, metric).is_err());
    assert!(small.draw(Convention::Iso2553_2019B, Style::default(), whole, metric).is_ok());
}

fn note() -> Weld {
    Weld { arrow_side: Some(fillet(5.0)), other_side: None, all_round: false, field: false, tail: None }
}

// Deliberately simple test font; production supplies actual font metrics.
fn metric(text: &str, height: f64) -> f64 {
    text.chars().count() as f64 * height * 0.6
}

fn number(n: f64) -> Result<(String, f64)> {
    Ok((n.to_string(), n))
}

fn draw(weld: &Weld, c: Convention) -> Drawing {
    weld.draw(c, Style::default(), number, metric).unwrap()
}

fn a(line: IdentificationLine) -> Convention {
    Convention::Iso2553_2019A { identification: line }
}

fn lines(d: &Drawing) -> Vec<(Vec2, Vec2)> {
    d.items
        .iter()
        .flat_map(|i| match i {
            Item::Stroke { path, .. } => path.as_slice(),
            _ => &[],
        })
        .filter_map(|s| match s {
            Seg2::Line { a, b } => Some((*a, *b)),
            _ => None,
        })
        .collect()
}

fn label(d: &Drawing, role: TextRole) -> &Text {
    d.text.iter().find(|t| t.role == role).unwrap()
}

// Reference carriers are standalone strokes, separate from an elementary symbol's base.
fn reference_strokes(d: &Drawing) -> Vec<(Vec2, Vec2)> {
    d.items
        .iter()
        .filter_map(|item| match item {
            Item::Stroke { path, .. } => match path.as_slice() {
                [Seg2::Line { a, b }] if a.y == b.y => Some((*a, *b)),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[test]
fn manual_record_text_retains_every_requirement_and_precision() {
    let mut n = note();
    n.arrow_side = Some(WeldSide {
        size: Some(Size::Throat(5.123456789)),
        intermittent: Some(Intermittent { count: None, pitch_mm: 100.0, staggered: false }),
        contour: Some(Contour::Concave),
        ..fillet(5.0)
    });
    n.other_side = n.arrow_side.clone();
    n.field = true;
    n.tail = Some("135 / WPS-12 / \"inspect\"".into());
    assert_eq!(
        n.text().unwrap(),
        "arrow: fillet, throat=5.123456789 mm, length=50 mm, chain pitch=100 mm, concave; other: fillet, throat=5.123456789 mm, length=50 mm, chain pitch=100 mm, concave; field; tail=\"135 / WPS-12 / \\\"inspect\\\"\""
    );
    n.arrow_side.as_mut().unwrap().intermittent = None;
    n.other_side.as_mut().unwrap().intermittent = None;
    n.all_round = true;
    assert!(n.text().unwrap().contains("all round; field"));
}

#[test]
fn one_sided_intermittent_notes_do_not_claim_a_chain() {
    for side in [Side::Arrow, Side::Other] {
        let mut n = note();
        n.arrow_side.as_mut().unwrap().intermittent = Some(Intermittent { count: Some(3), pitch_mm: 100.0, staggered: false });
        if side == Side::Other {
            n.other_side = n.arrow_side.take();
        }
        let summary = n.text().unwrap();
        assert!(summary.contains("intermittent count=3, intermittent pitch=100 mm"), "{summary}");
        assert!(!summary.contains("chain"), "{summary}");
        let spec = n.arrow_side.as_ref().or(n.other_side.as_ref()).unwrap().clone();
        n.arrow_side = Some(spec.clone());
        n.other_side = Some(spec);
        assert!(n.text().unwrap().contains("chain count=3, chain pitch=100 mm"));
    }
}

/// w530: staggered lengths, 3 of 10 at 40 on both sides. ISO 2553:2019 5.3.2.3 and Table 6 No. 2.6:
/// a "Z" across the line between "3×10" and "(30)". The lettering is 3.5 high and 2.1 a letter wide:
/// "z5" is 4.2, so the sign stands from 10.5 + 4.2 = 14.7 to 18.2, "3×10" from 21.7 to 30.1, the Z's
/// middle at 30.1 + 0.6 * 3.5 = 32.2, "(30)" at 34.3 to 42.7 and the line ends 10.5 - 3.5 past it, at
/// 49.7. The Z reaches 1.7 * 3.5 = 5.95 and leans 0.45 * 3.5 = 1.575 either way. AWS A2.4:2012 8.4.4
/// has no Z: "10-40" twice, the other side's sign and lettering offset by half a sign, 5 / 2 = 2.5.
/// With only one side marked so, or none, there is neither.
#[test]
fn staggered_lengths_have_iso_s_z_and_aws_s_offset_signs_w530() {
    let side = |staggered: bool| WeldSide {
        length_mm: Some(10.0),
        intermittent: Some(Intermittent { count: Some(3), pitch_mm: 40.0, staggered }),
        ..fillet(5.0)
    };
    let n = |other: bool| Weld { arrow_side: Some(side(true)), other_side: Some(side(other)), all_round: false, field: false, tail: None };
    let across = |d: &Drawing| lines(d).into_iter().filter(|(a, b)| a.y * b.y < 0.0).collect::<Vec<_>>();
    let texts = |d: &Drawing, side: Side| -> Vec<(String, f64)> {
        d.text.iter().filter(|t| t.role == TextRole::Length(side)).map(|t| (t.text.clone(), t.baseline.x)).collect()
    };
    let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
    for c in [a(IdentificationLine::Below), Convention::Iso2553_2019B] {
        let d = draw(&n(true), c);
        for side in [Side::Arrow, Side::Other] {
            let told = texts(&d, side);
            assert!(matches!(&told[..], [(row, x), (space, y)] if row == "3×10" && space == "(30)" && near(*x, 21.7) && near(*y, 34.3)), "{told:?}");
        }
        let zed = across(&d);
        assert!(matches!(zed[..], [(p, q)] if near(p.x, 33.775) && near(p.y, 5.95) && near(q.x, 30.625) && near(q.y, -5.95)), "{zed:?}");
        assert!(near(d.reference_length_mm, 49.7), "{}", d.reference_length_mm);
        let chain = draw(&n(false), c);
        assert!(across(&chain).is_empty() && texts(&chain, Side::Arrow)[0].0 == "3×10 (30)");
    }
    let aws = Convention::AwsA2_4_2020;
    for (other, offset) in [(true, 2.5), (false, 0.0)] {
        let d = draw(&n(other).shown(aws, 1.0), aws);
        let (arrow, far) = (texts(&d, Side::Arrow), texts(&d, Side::Other));
        assert!(arrow.len() == 1 && arrow[0].0 == "10-40" && far[0].0 == "10-40" && near(far[0].1 - arrow[0].1, offset), "{arrow:?} {far:?}");
        let signs: Vec<f64> = d
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Stroke { path, closed: true, .. } => path.first().map(|seg| seg.start().x),
                _ => None,
            })
            .collect();
        assert!(matches!(signs[..], [arrow, far] if near(far - arrow, offset)) && across(&d).is_empty(), "{signs:?}");
    }
    assert!(n(true).text().unwrap().contains("staggered count=3, staggered pitch=40 mm"));
    let json = serde_json::to_string(&n(true)).unwrap();
    assert_eq!(serde_json::from_str::<Weld>(&json).unwrap(), n(true));
    assert!(!serde_json::to_string(&side(false)).unwrap().contains("staggered"), "left out of the file when not");
}

#[test]
fn verified_iso_butt_penetration_is_unprefixed() {
    for c in [a(IdentificationLine::Above), a(IdentificationLine::Below), Convention::Iso2553_2019B] {
        for kind in [Kind::SquareButt, Kind::SingleVButt] {
            let mut n = note();
            n.arrow_side = Some(WeldSide { kind, size: Some(Size::ButtPenetration(6.25)), ..fillet(5.0) });
            assert_eq!(label(&draw(&n, c), TextRole::Size(Side::Arrow)).text, "6.25");
        }
    }
}

#[test]
fn verified_iso_intermittent_count_is_optional() {
    let mut n = note();
    n.arrow_side.as_mut().unwrap().intermittent = Some(Intermittent { count: None, pitch_mm: 100.0, staggered: false });
    for c in [a(IdentificationLine::Above), a(IdentificationLine::Below), Convention::Iso2553_2019B] {
        assert_eq!(label(&draw(&n, c), TextRole::Length(Side::Arrow)).text, "50 (50)");
    }
}

#[test]
fn verified_iso_identification_has_equal_reference_extent() {
    for pos in [IdentificationLine::Above, IdentificationLine::Below] {
        let d = draw(&note(), a(pos));
        let y = if pos == IdentificationLine::Above { IDENTIFICATION_GAP * 3.5 } else { -IDENTIFICATION_GAP * 3.5 };
        let dashes: Vec<_> = reference_strokes(&d).into_iter().filter(|(a, b)| a.y == y && b.y == y).collect();
        assert_eq!(dashes.first().unwrap().0.x, 0.0);
        assert_eq!(dashes.last().unwrap().1.x, d.reference_length_mm);
    }
}

#[test]
fn fillet_on_identification_line_keeps_a_complete_base() {
    let mut n = note();
    n.other_side = n.arrow_side.take();
    n.other_side.as_mut().unwrap().size = Some(Size::Leg(5.125));
    let h = Style::default().height_mm;
    for pos in [IdentificationLine::Above, IdentificationLine::Below] {
        let d = draw(&n, a(pos));
        let y = if pos == IdentificationLine::Above { IDENTIFICATION_GAP * h } else { -IDENTIFICATION_GAP * h };
        let size = label(&d, TextRole::Size(Side::Other));
        let x = size.baseline.x + size.width_mm + h;
        let mut spans: Vec<_> = lines(&d).into_iter().filter(|(a, b)| a.y == y && b.y == y).map(|(a, b)| (a.x.min(b.x), a.x.max(b.x))).collect();
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut covered = x;
        for (start, end) in spans {
            if start > covered + 1e-9 {
                break;
            }
            covered = covered.max(end);
        }
        assert!(covered >= x + h - 1e-9, "fillet base ends at {covered}, needs {}", x + h);
    }
}

#[test]
fn verified_iso_deep_throat_needs_nominal_dimension() {
    assert!(serde_json::from_str::<Size>(r#"{"kind":"deep_penetration_throat","mm":8}"#).is_err());
    let mut n = note();
    n.arrow_side.as_mut().unwrap().size = Some(Size::DeepPenetrationThroat { total_mm: 8.0, nominal_mm: 5.0 });
    assert!(n.text().unwrap().contains("deep penetration throat=8 mm, nominal throat=5 mm"));
    for c in [a(IdentificationLine::Above), a(IdentificationLine::Below), Convention::Iso2553_2019B] {
        assert_eq!(label(&draw(&n, c), TextRole::Size(Side::Arrow)).text, "s8 a5");
    }
    let json = serde_json::to_string(&n).unwrap();
    assert_eq!(serde_json::from_str::<Weld>(&json).unwrap(), n);
    for nominal_mm in [f64::NAN, f64::INFINITY, 0.0, -1.0, 8.0, 9.0] {
        n.arrow_side.as_mut().unwrap().size = Some(Size::DeepPenetrationThroat { total_mm: 8.0, nominal_mm });
        assert!(n.validate().is_err());
        assert!(n.text().is_err());
        assert!(n.draw(Convention::Iso2553_2019B, Style::default(), number, metric).is_err());
    }
    for total_mm in [f64::NAN, f64::INFINITY, 0.0, -1.0, 4.0, MAX_DIMENSION_MM + 1.0] {
        n.arrow_side.as_mut().unwrap().size = Some(Size::DeepPenetrationThroat { total_mm, nominal_mm: 5.0 });
        assert!(n.validate().is_err());
    }
    n.arrow_side.as_mut().unwrap().size = Some(Size::DeepPenetrationThroat { total_mm: MAX_DIMENSION_MM, nominal_mm: MIN_DIMENSION_MM });
    n.validate().unwrap();
    let mut extra = serde_json::to_value(Size::DeepPenetrationThroat { total_mm: 8.0, nominal_mm: 5.0 }).unwrap();
    extra["mm"]["surprise"] = true.into();
    assert!(serde_json::from_value::<Size>(extra).is_err());
}

#[test]
fn verified_aws_reference_proportions_are_not_iso_proportions() {
    for (kind, width, height) in [(Kind::Fillet, 5.0, 5.0), (Kind::SquareButt, 3.0, 6.0), (Kind::SingleVButt, 10.0, 5.0)] {
        let n = Weld {
            arrow_side: Some(WeldSide { kind, size: None, length_mm: None, ..fillet(5.0) }),
            other_side: None,
            all_round: false,
            field: false,
            tail: None,
        };
        let d = draw(&n, Convention::AwsA2_4_2020);
        let pieces: Vec<_> = lines(&d).into_iter().filter(|(a, b)| a.y != 0.0 || b.y != 0.0).collect();
        let min_x = pieces.iter().flat_map(|(a, b)| [a.x, b.x]).fold(f64::INFINITY, f64::min);
        let max_x = pieces.iter().flat_map(|(a, b)| [a.x, b.x]).fold(f64::NEG_INFINITY, f64::max);
        let min_y = pieces.iter().flat_map(|(a, b)| [a.y, b.y]).fold(0.0, f64::min);
        assert!((max_x - min_x - width).abs() < 1e-10);
        assert!((min_y + height).abs() < 1e-10);
    }
}

#[test]
fn verified_field_flag_is_a_solid_region() {
    let mut n = note();
    n.field = true;
    n.all_round = true;
    let d = draw(&n, Convention::AwsA2_4_2020);
    let area = d
        .items
        .iter()
        .find_map(|i| match i {
            Item::Fill { region } => Some(region.area()),
            _ => None,
        })
        .unwrap();
    assert!((area - 7.5).abs() < 1e-10);
}

#[test]
fn round_trip_and_unknown_fields() {
    let n = note();
    let json = serde_json::to_string(&n).unwrap();
    let read: Weld = serde_json::from_str(&json).unwrap();
    read.validate().unwrap();
    assert_eq!(read, n);
    let mut value = serde_json::to_value(n).unwrap();
    value["arrow_side"]["silent_typo"] = true.into();
    assert!(serde_json::from_value::<Weld>(value).is_err());
    for c in [a(IdentificationLine::Above), a(IdentificationLine::Below), Convention::Iso2553_2019B, Convention::AwsA2_4_2020] {
        assert_eq!(serde_json::from_str::<Convention>(&serde_json::to_string(&c).unwrap()).unwrap(), c);
    }
    assert!(serde_json::from_str::<Kind>("\"single_u\"").is_err());
    assert!(serde_json::from_str::<Size>(r#"{"kind":"leg","mm":5,"surprise":2}"#).is_err());
    assert_eq!(serde_json::to_value(a(IdentificationLine::Above)).unwrap(), serde_json::json!({"iso2553_2019_a": {"identification": "above"}}));
    assert_eq!(serde_json::to_value(Convention::AwsA2_4_2020).unwrap(), serde_json::json!("aws_a2_4_2020"));
    let unit = serde_json::to_value(Convention::Iso2553_2019B).unwrap();
    assert_eq!(unit, serde_json::json!("iso2553_2019_b"));
    let mut mixed = serde_json::Map::new();
    mixed.insert(unit.as_str().unwrap().into(), serde_json::json!({"identification": "above"}));
    assert!(serde_json::from_value::<Convention>(serde_json::Value::Object(mixed)).is_err());
    let mut mixed = serde_json::to_value(a(IdentificationLine::Above)).unwrap();
    mixed.as_object_mut().unwrap().values_mut().next().unwrap()["surprise"] = true.into();
    assert!(serde_json::from_value::<Convention>(mixed).is_err());
}

#[test]
fn hostile_dimensions_are_rejected_by_validation_text_and_drawing() {
    for v in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0, 0.0, 1e-7, MAX_DIMENSION_MM + 1.0] {
        for field in 0..3 {
            let mut n = note();
            let s = n.arrow_side.as_mut().unwrap();
            match field {
                0 => s.size = Some(Size::Leg(v)),
                1 => s.length_mm = Some(v),
                _ => s.intermittent = Some(Intermittent { count: None, pitch_mm: v, staggered: false }),
            }
            assert!(n.validate().is_err(), "{v} field {field}");
            assert!(n.text().is_err());
            assert!(n.draw(Convention::AwsA2_4_2020, Style::default(), number, metric).is_err());
        }
    }
    for v in [MIN_DIMENSION_MM, MAX_DIMENSION_MM] {
        let mut n = note();
        let s = n.arrow_side.as_mut().unwrap();
        s.size = Some(Size::Leg(v));
        s.length_mm = Some(v);
        assert!(n.validate().is_ok());
        assert!(draw(&n, Convention::AwsA2_4_2020).text.iter().any(|t| t.text == v.to_string()));
    }
}

#[test]
fn invalid_size_kind_combinations_fail_and_supported_ones_survive() {
    for kind in [Kind::Fillet, Kind::SquareButt, Kind::SingleVButt] {
        for size in [Size::Leg(5.0), Size::Throat(5.0), Size::DeepPenetrationThroat { total_mm: 8.0, nominal_mm: 5.0 }, Size::ButtPenetration(5.0)] {
            let s = WeldSide { kind, size: Some(size), ..fillet(5.0) };
            let should_pass = (kind == Kind::Fillet) != matches!(size, Size::ButtPenetration(_));
            assert_eq!(s.validate().is_ok(), should_pass);
        }
    }
}

#[test]
fn pitch_is_centre_spacing_and_must_leave_a_real_gap() {
    for pitch in [49.0, 50.0, 50.0 + 1e-7] {
        let s = WeldSide { intermittent: Some(Intermittent { count: None, pitch_mm: pitch, staggered: false }), ..fillet(5.0) };
        assert!(s.validate().is_err());
    }
    for length in [MIN_DIMENSION_MM, 50.0] {
        let s = WeldSide {
            length_mm: Some(length),
            intermittent: Some(Intermittent { count: None, pitch_mm: length + MIN_DIMENSION_MM, staggered: false }),
            ..fillet(5.0)
        };
        assert!(s.validate().is_ok());
    }
    let mut n = note();
    n.arrow_side.as_mut().unwrap().intermittent = Some(Intermittent { count: None, pitch_mm: 100.0, staggered: false });
    assert!(n.validate().is_ok());
    assert_eq!(label(&draw(&n, Convention::AwsA2_4_2020), TextRole::Length(Side::Arrow)).text, "50-100");
    assert_eq!(label(&draw(&n, Convention::Iso2553_2019B), TextRole::Length(Side::Arrow)).text, "50 (50)");
    n.arrow_side.as_mut().unwrap().intermittent.as_mut().unwrap().count = Some(3);
    assert_eq!(label(&draw(&n, Convention::Iso2553_2019B), TextRole::Length(Side::Arrow)).text, "3×50 (50)");
    assert!(n.text().unwrap().contains("intermittent count=3, intermittent pitch=100 mm"));
    assert!(n.draw(Convention::AwsA2_4_2020, Style::default(), number, metric).is_err());
    n.arrow_side.as_mut().unwrap().intermittent.as_mut().unwrap().count = Some(1);
    assert!(n.validate().is_err());
    n.arrow_side.as_mut().unwrap().intermittent.as_mut().unwrap().count = Some(u16::MAX);
    assert!(n.validate().is_ok());
    n.arrow_side.as_mut().unwrap().length_mm = None;
    assert!(n.validate().is_err());
}

#[test]
fn contradictory_round_and_intermittent_requirements_are_rejected() {
    let mut n = note();
    n.arrow_side.as_mut().unwrap().intermittent = Some(Intermittent { count: None, pitch_mm: 100.0, staggered: false });
    n.all_round = true;
    assert!(n.validate().is_err());
    n.all_round = false;
    n.other_side = Some(WeldSide { length_mm: None, ..fillet(5.0) });
    n.all_round = true;
    assert!(n.validate().is_err()); // Not with one side continuous either.
    n.all_round = false;
    // AWS A2.4:2012 Figure 10(B): lengths of 50 at 100 on the arrow side, the other side continuous.
    for (convention, lengths) in [(Convention::AwsA2_4_2020, "50-100"), (a(IdentificationLine::Above), "50 (50)")] {
        let drawing = draw(&n, convention);
        assert_eq!(label(&drawing, TextRole::Length(Side::Arrow)).text, lengths);
        assert!(!drawing.text.iter().any(|t| t.role == TextRole::Length(Side::Other)));
    }
    assert!(!n.text().unwrap().contains("chain"));
    n.other_side = n.arrow_side.clone();
    assert!(n.validate().is_ok());
    n.arrow_side.as_mut().unwrap().intermittent.as_mut().unwrap().count = Some(3);
    n.other_side.as_mut().unwrap().intermittent.as_mut().unwrap().count = Some(4);
    // Each side its own row, neither supplying the other's count: no chain.
    let summary = n.text().unwrap();
    assert!(summary.contains("intermittent count=3") && summary.contains("intermittent count=4") && !summary.contains("chain"), "{summary}");
    n.other_side.as_mut().unwrap().intermittent.as_mut().unwrap().count = Some(3);
    assert!(n.validate().is_ok());
    n.other_side.as_mut().unwrap().length_mm = Some(25.0);
    assert!(!n.text().unwrap().contains("chain"));
}

#[test]
fn tail_only_notes_work_without_any_bead_or_dashed_line() {
    let mut n = Weld { arrow_side: None, other_side: None, all_round: false, field: false, tail: Some("WPS-135".into()) };
    let drawing = draw(&n, a(IdentificationLine::Above));
    assert_eq!(drawing.items.len(), 2); // Reference and fork; the leader belongs to W19.
    assert_eq!(drawing.text.len(), 1);
    assert_eq!(label(&drawing, TextRole::Tail).text, "WPS-135");
    n.tail = None;
    assert!(n.validate().is_err());
    n.field = true;
    n.all_round = true;
    assert!(n.validate().is_err());
}

/// W550: the tail's items below one another, as ISO 2553:2019 Figure 6 a) draws them: a `/` after each
/// but the last, centred on the reference line; AWS A2.4:2012 writes none (Figure 28). The lettering is
/// 3.5 high, so the lines are 1.25 x 3.5 = 4.375 apart and the middle one's baseline is where the one
/// line's is, 1.75 under the reference line. The lines and the fork stay as they are.
#[test]
fn the_tail_s_items_stand_below_one_another_w550() {
    let n = Weld { tail: Some("135/PA/WPS 12/3".into()), ..note() };
    let items = ["135", "PA", "WPS 12/3"].map(str::to_owned);
    let tail = |d: &Drawing| d.text.iter().filter(|t| t.role == TextRole::Tail).cloned().collect::<Vec<_>>();
    for (c, between) in [(a(IdentificationLine::Below), "/"), (Convention::Iso2553_2019B, "/"), (Convention::AwsA2_4_2020, "")] {
        let plain = draw(&n, c);
        let one = tail(&plain);
        assert_eq!(one.iter().map(|t| (t.text.as_str(), t.baseline.y)).collect::<Vec<_>>(), [("135/PA/WPS 12/3", -1.75)], "by default");
        let d = n.draw_tail_lines(c, Style::default(), &items, number, metric).unwrap();
        let below = tail(&d);
        let texts: Vec<&str> = below.iter().map(|t| t.text.as_str()).collect();
        assert_eq!(texts, [format!("135{between}"), format!("PA{between}"), "WPS 12/3".to_owned()]);
        assert_eq!(below.iter().map(|t| t.baseline.y).collect::<Vec<_>>(), [2.625, -1.75, -6.125]);
        assert!(below.iter().all(|t| t.baseline.x == one[0].baseline.x), "each as clear of the fork as the one line");
        assert_eq!(d.items, plain.items);
    }
    // 482 letters are 482 x 0.6 x 3.5 = 1012 mm on one line, too wide to draw; 161 are 338
    let long = "x".repeat(160);
    let n = Weld { tail: Some([long.as_str(); 3].join("/")), ..note() };
    assert!(n.draw(Convention::Iso2553_2019B, Style::default(), number, metric).is_err());
    let items = [long.clone(), long.clone(), long];
    assert_eq!(tail(&n.draw_tail_lines(Convention::Iso2553_2019B, Style::default(), &items, number, metric).unwrap()).len(), 3);
}

/// W550: the tail is taken apart at its `/`, but not inside a filler, a procedure or a note that has one of
/// its own; what the weld as built adds (its lengths) is an item, and a tail set by hand goes by its `/`.
#[test]
fn a_tail_item_with_a_slash_of_its_own_stays_whole_w550() {
    let s = crate::weld::WeldSettings {
        process: Some("135".into()),
        filler: Some("AWS A5.18/A5.18M ER70S-6".into()),
        wps: Some("12/3".into()),
        tail_text: Some("grind 1/4 flush".into()),
        ..Default::default()
    };
    let items = ["135", "AWS A5.18/A5.18M ER70S-6", "WPS 12/3", "grind 1/4 flush", "in 3 lengths"];
    assert_eq!(s.tail_items(&items.join("/")), items);
    assert_eq!(s.tail_items("1350 / see note//WPS 12/3 /PA/"), ["1350", "see note", "WPS 12/3", "PA"]);
}

/// W220: the tail writes `WPS` before a procedure's name once: not where the name starts with that word itself, or with the
/// `pWPS` of a preliminary procedure, in capitals or not. Another word that only starts so is a name like any other.
#[test]
fn a_procedure_with_wps_in_its_name_is_named_once_in_the_tail_w220() {
    for (name, shown) in [
        ("017", "WPS 017"),
        ("WPS-017", "WPS-017"),
        (" WPS 12/3 ", "WPS 12/3"),
        ("wps017", "wps017"),
        ("pWPS-017", "pWPS-017"),
        ("PWPS 4", "PWPS 4"),
        ("WPS", "WPS"),
        ("WPSX-3", "WPS WPSX-3"),
        ("Shop WPS 7", "WPS Shop WPS 7"),
    ] {
        let s = crate::weld::WeldSettings {
            weld_type: "fillet".into(),
            size: [("a".to_owned(), 3.0)].into(),
            process: Some("135".into()),
            wps: Some(name.into()),
            tail_text: Some("grind".into()),
            ..Default::default()
        };
        let tail = s.symbol().unwrap().tail.unwrap();
        assert_eq!(tail, format!("135/{shown}/grind"), "{name}");
        assert_eq!(s.tail_items(&tail), ["135", shown, "grind"], "{name}");
        // A weld saved before this has the name after a second `WPS` in its symbol: one item too.
        let saved = format!("WPS {}", name.trim());
        assert_eq!(s.tail_items(&format!("135/{saved}/grind")), ["135", &saved, "grind"], "{name}");
    }
    // a filler named as the procedure starts keeps its own item, also in a symbol saved before this
    for (wps, saved) in [("WPS/WPS", "WPS WPS/WPS"), ("WPS/017", "WPS WPS/017"), ("WPS", "WPS WPS")] {
        let s = crate::weld::WeldSettings {
            weld_type: "fillet".into(),
            size: [("a".to_owned(), 3.0)].into(),
            process: Some("135".into()),
            filler: Some("WPS".into()),
            wps: Some(wps.into()),
            tail_text: Some("grind".into()),
            ..Default::default()
        };
        let tail = s.symbol().unwrap().tail.unwrap();
        assert_eq!(tail, format!("135/WPS/{wps}/grind"));
        assert_eq!(s.tail_items(&tail), ["135", "WPS", wps, "grind"]);
        assert_eq!(s.tail_items(&format!("135/WPS/{saved}/grind")), ["135", "WPS", saved, "grind"]);
    }
    let unnamed = crate::weld::WeldSettings {
        weld_type: "fillet".into(),
        size: [("a".to_owned(), 3.0)].into(),
        process: Some("135".into()),
        wps: Some("  ".into()),
        ..Default::default()
    };
    assert_eq!(unnamed.symbol().unwrap().tail.as_deref(), Some("135"));
}

/// W207: a weld nut's symbol has the resistance spot's sign without a size, and names the nut after the process; its
/// thread's own `/` does not part it. A stud keeps its sign and size and is named by its name alone. The lists name both by
/// their size, and what is told of a nut does not call it a stud.
#[test]
fn a_weld_on_part_is_named_in_the_tail_and_the_lists_w908() {
    use crate::weld::{OnPart, OnPartWhat, Outside, WeldSettings};
    let of = |what: OnPartWhat, name: &str, process: &str, outside: Outside| WeldSettings {
        weld_type: "stud".into(),
        size: [("d".to_owned(), 8.0)].into(),
        process: Some(process.into()),
        quality: Some("C".into()),
        on_part: Some(OnPart { what, name: name.into(), outside, under: None }),
        ..WeldSettings::default()
    };
    let nut = of(OnPartWhat::Nut, "1/4-20 UNC", "23", Outside::None);
    let symbol = nut.symbol().unwrap();
    let side = symbol.arrow_side.as_ref().unwrap();
    assert_eq!((side.kind, side.size), (Kind::ResistanceSpot, None));
    assert_eq!(symbol.tail.as_deref(), Some("23/weld nut 1/4-20 UNC/C"));
    assert_eq!(nut.tail_items("23/weld nut 1/4-20 UNC/C"), ["23", "weld nut 1/4-20 UNC", "C"]);
    assert_eq!((nut.kind_id(), nut.kind_name("Weld nut")), ("nut", "Weld nut 1/4-20".to_owned()));
    assert_eq!(
        nut.told_of_part("Stud 2 is left out: a stud needs room for its collar."),
        "Weld nut 2 is left out: a weld nut needs room for its weld."
    );

    let stud = of(OnPartWhat::Stud, "M8 ISO 13918", "783", Outside::Usual);
    let symbol = stud.symbol().unwrap();
    let side = symbol.arrow_side.as_ref().unwrap();
    assert_eq!((side.kind, side.size), (Kind::Stud, Some(Size::Nominal(8.0))));
    assert_eq!(symbol.tail.as_deref(), Some("783/M8 ISO 13918/C"));
    assert_eq!((stud.kind_id(), stud.kind_name("Stud")), ("stud", "Stud M8".to_owned()));
    assert_eq!(stud.told_of_part("Stud 2 leans: the collar"), "Stud 2 leans: the collar");
    let tab = of(OnPartWhat::Tab, "6.3", "786", Outside::Usual);
    assert_eq!(tab.told_of_part("a stud"), "an earth tab");
    let symbol = tab.symbol().unwrap();
    let side = symbol.arrow_side.as_ref().unwrap();
    assert_eq!((side.kind, side.size), (Kind::Stud, None), "a tab has no diameter");
    assert_eq!(symbol.tail.as_deref(), Some("786/earth tab 6.3/C"));
}

/// A boss arc welded round its foot has a fillet's sign with its leg, all round, in a row of them too; by stud welding (786) it keeps the
/// stud's.
#[test]
fn a_weld_on_part_arc_welded_round_its_foot_has_a_fillet_s_sign() {
    use crate::weld::{OnPart, OnPartWhat, Outside, WeldSettings};
    let of = |process: &str| WeldSettings {
        weld_type: "stud".into(),
        size: [("d".to_owned(), 25.0)].into(),
        process: Some(process.into()),
        spots_grouped: true,
        on_part: Some(OnPart { what: OnPartWhat::Stud, name: "M8 25x25".into(), outside: Outside::Ring([3.75; 2]), under: None }),
        ..WeldSettings::default()
    };
    let symbol = of("135").symbol().unwrap();
    let side = symbol.arrow_side.as_ref().unwrap();
    assert_eq!((side.kind, side.size, symbol.all_round), (Kind::Fillet, Some(Size::Leg(3.75)), true));
    assert!(side.intermittent.is_none() && side.contour.is_none());
    let symbol = of("786").symbol().unwrap();
    let side = symbol.arrow_side.as_ref().unwrap();
    assert_eq!((side.kind, side.size), (Kind::Stud, Some(Size::Nominal(25.0))));
}

#[test]
fn tail_limits_use_bytes_and_reject_visual_control_injection() {
    let mut n = note();
    for text in ["", " \t", "x\ny", "x\ry", "x\0y", "x\u{200f}y", "x\u{feff}y", "x\u{202e}y", "x\u{2067}y", "x\u{2028}y"] {
        n.tail = Some(text.into());
        assert!(n.validate().is_err(), "{text:?}");
        assert!(n.text().is_err(), "{text:?}");
        assert!(n.draw(a(IdentificationLine::Above), Style::default(), number, metric).is_err(), "{text:?}");
    }
    n.tail = Some("é".repeat(MAX_TAIL_BYTES / 2));
    n.validate().unwrap();
    n.tail.as_mut().unwrap().push('é');
    assert!(n.validate().is_err());
    n.tail = Some("135 / WPS-α / inspect <&>".into());
    n.validate().unwrap();
}

#[test]
fn iso_a_side_meaning_follows_line_identity_in_both_positions() {
    let mut n = note();
    n.other_side = Some(fillet(7.0));
    let above = draw(&n, a(IdentificationLine::Above));
    let below = draw(&n, a(IdentificationLine::Below));
    let h = Style::default().height_mm;
    for (drawing, sign) in [(&above, 1.0), (&below, -1.0)] {
        let arrow = label(drawing, TextRole::Size(Side::Arrow));
        let other = label(drawing, TextRole::Size(Side::Other));
        assert_eq!(arrow.text, "z5");
        assert_eq!(other.text, "z7");
        assert!(sign * arrow.baseline.y < 0.0);
        assert!(sign * other.baseline.y > IDENTIFICATION_GAP * h);
        assert!(reference_strokes(drawing).iter().any(|(a, b)| a.y == sign * (IDENTIFICATION_GAP * h) && b.y == a.y));
    }
    assert_eq!(n.arrow_side.unwrap().size, Some(Size::Leg(5.0)));
}

#[test]
fn iso_b_and_aws_arrow_side_is_below_and_swapping_moves_content() {
    let mut n = note();
    n.other_side = Some(fillet(7.0));
    for c in [Convention::Iso2553_2019B, Convention::AwsA2_4_2020] {
        let first = draw(&n, c);
        assert!(label(&first, TextRole::Size(Side::Arrow)).baseline.y < 0.0);
        assert!(label(&first, TextRole::Size(Side::Other)).baseline.y > 0.0);
        assert_eq!(reference_strokes(&first).len(), 1);
        let mut swapped = n.clone();
        std::mem::swap(&mut swapped.arrow_side, &mut swapped.other_side);
        let second = draw(&swapped, c);
        assert_eq!(label(&first, TextRole::Size(Side::Arrow)).text, label(&second, TextRole::Size(Side::Other)).text);
        assert_eq!(label(&first, TextRole::Size(Side::Other)).text, label(&second, TextRole::Size(Side::Arrow)).text);
    }
}

#[test]
fn symmetric_iso_a_omits_identification_only_when_all_side_data_matches() {
    let mut n = note();
    n.other_side = n.arrow_side.clone();
    assert_eq!(draw(&n, a(IdentificationLine::Above)).items, draw(&n, a(IdentificationLine::Below)).items);
    for pos in [IdentificationLine::Above, IdentificationLine::Below] {
        let d = draw(&n, a(pos));
        assert_eq!(reference_strokes(&d).len(), 1);
        assert!(label(&d, TextRole::Size(Side::Arrow)).baseline.y < 0.0);
        assert!(label(&d, TextRole::Size(Side::Other)).baseline.y > 0.0);
    }
    n.other_side.as_mut().unwrap().contour = Some(Contour::Convex);
    assert!(reference_strokes(&draw(&n, a(IdentificationLine::Above))).len() > 1);
}

#[test]
fn size_prefixes_are_not_silently_converted_to_aws_legs() {
    for (size, text) in [(Size::Leg(5.0), "z5"), (Size::Throat(5.0), "a5"), (Size::DeepPenetrationThroat { total_mm: 8.0, nominal_mm: 5.0 }, "s8 a5")]
    {
        let mut n = note();
        n.arrow_side.as_mut().unwrap().size = Some(size);
        let before = n.clone();
        assert_eq!(label(&draw(&n, Convention::Iso2553_2019B), TextRole::Size(Side::Arrow)).text, text);
        assert_eq!(n.draw(Convention::AwsA2_4_2020, Style::default(), number, metric).is_ok(), matches!(size, Size::Leg(_)));
        assert_eq!(n, before);
    }
    let mut n = note();
    n.arrow_side.as_mut().unwrap().kind = Kind::SingleVButt;
    n.arrow_side.as_mut().unwrap().size = Some(Size::ButtPenetration(5.0));
    assert_eq!(label(&draw(&n, Convention::Iso2553_2019B), TextRole::Size(Side::Arrow)).text, "5");
    // AWS A2.4 writes a groove weld's size in parentheses
    assert_eq!(label(&draw(&n, Convention::AwsA2_4_2020), TextRole::Size(Side::Arrow)).text, "(5)");
}

#[test]
fn elementary_shapes_have_analytic_coordinates_and_keep_the_vertical_leg_left() {
    let h = 3.5;
    let mut items = Vec::new();
    elementary(&mut items, Kind::Fillet, 10.0, 0.0, h, -h, 0.35);
    assert_eq!(
        items,
        vec![Item::Stroke {
            path: vec![line(10.0, 0.0, 10.0, -3.5), line(10.0, -3.5, 13.5, 0.0), line(13.5, 0.0, 10.0, 0.0)],
            closed: true,
            width_mm: 0.35,
            pattern: None,
            layer: None,
        }]
    );
    items.clear();
    let top = h * 3.0_f64.sqrt() / 2.0;
    elementary(&mut items, Kind::SingleVButt, 10.0, 0.0, h, top, 0.35);
    assert_eq!(
        items,
        vec![Item::Stroke {
            path: vec![line(10.0, top, 11.75, 0.0), line(11.75, 0.0, 13.5, top)],
            closed: false,
            width_mm: 0.35,
            pattern: None,
            layer: None
        }]
    );
    items.clear();
    elementary(&mut items, Kind::SquareButt, 10.0, 0.0, h / 2.0, h, 0.35);
    assert_eq!(items.len(), 2);
    for i in items {
        let Item::Stroke { path, .. } = i else { panic!() };
        assert_eq!(path[0].start().y, 0.0);
        assert_eq!(path[0].end().y, 3.5);
    }
}

#[test]
fn round_field_and_tail_marks_are_at_reference_endpoints() {
    let mut n = note();
    n.all_round = true;
    n.field = true;
    n.tail = Some("WPS-12".into());
    let d = draw(&n, Convention::AwsA2_4_2020);
    assert!(d.items.iter().any(|i| matches!(i, Item::Stroke { path, closed: true, .. } if matches!(path.as_slice(), [Seg2::Arc {center,radius,..}] if *center == Vec2::ZERO && *radius == 2.25))));
    assert!(lines(&d).contains(&(Vec2::new(0.0, 2.25), Vec2::new(0.0, 6.0))));
    assert!(lines(&d).contains(&(Vec2::new(2.25, 0.0), Vec2::new(d.reference_length_mm, 0.0))));
    assert!(lines(&d).iter().any(|(a, b)| *a == Vec2::new(d.reference_length_mm, 0.0) && *b == Vec2::new(d.reference_length_mm + 5.0, 5.0)));
    assert!(label(&d, TextRole::Tail).baseline.x > d.reference_length_mm + 5.0);
}

#[test]
fn contours_bulge_outward_or_inward_on_each_side() {
    for contour in [Contour::Convex, Contour::Concave] {
        let mut n = note();
        n.arrow_side.as_mut().unwrap().contour = Some(contour);
        n.other_side = n.arrow_side.clone();
        let d = draw(&n, Convention::AwsA2_4_2020);
        let curves: Vec<_> = d
            .items
            .iter()
            .flat_map(|i| match i {
                Item::Stroke { path, .. } => path.as_slice(),
                _ => &[],
            })
            .filter(|p| matches!(p, Seg2::Arc { .. }))
            .collect();
        assert_eq!(curves.len(), 2);
        for curve in curves {
            let Seg2::Arc { center, radius, start, sweep } = curve else { panic!() };
            assert!((*radius - 7.5).abs() < 1e-10);
            let angle = start + sweep / 2.0;
            let middle = *center + Vec2::new(angle.det_cos(), angle.det_sin()) * *radius;
            let chord_middle = (curve.start() + curve.end()) / 2.0;
            assert_eq!(chord_middle.y.signum() * (middle.y - chord_middle.y) > 0.0, contour == Contour::Convex);
        }
    }
}

#[test]
fn concave_fillet_keeps_ink_clear_at_the_widest_stroke() {
    let mut n = note();
    n.arrow_side.as_mut().unwrap().contour = Some(Contour::Concave);
    let d = n.draw(Convention::AwsA2_4_2020, Style { height_mm: 1.0, width_mm: 0.25 }, number, metric).unwrap();
    let x = label(&d, TextRole::Size(Side::Arrow)).baseline.x + label(&d, TextRole::Size(Side::Arrow)).width_mm + 1.0;
    let curve = d
        .items
        .iter()
        .find_map(|i| match i {
            Item::Stroke { path, .. } => path.iter().find(|s| matches!(s, Seg2::Arc { .. })),
            _ => None,
        })
        .unwrap();
    let Seg2::Arc { center, radius, start, sweep } = curve else { panic!() };
    let angle = start + sweep / 2.0;
    let midpoint = *center + Vec2::new(angle.det_cos(), angle.det_sin()) * *radius;
    // Normal distance to the fillet's diagonal must exceed the sum of the two half widths.
    assert!((midpoint.x - x + midpoint.y.abs() - 10.0 / 7.0) / 2.0_f64.sqrt() > 0.25);
}

#[test]
fn geometry_validates_as_paper_for_all_supported_shapes_sizes_and_sides() {
    for c in [a(IdentificationLine::Above), a(IdentificationLine::Below), Convention::Iso2553_2019B, Convention::AwsA2_4_2020] {
        for kind in [Kind::Fillet, Kind::SquareButt, Kind::SingleVButt] {
            for contour in [None, Some(Contour::Flush), Some(Contour::Concave), Some(Contour::Convex)] {
                for h in [1.0, 3.5, 20.0] {
                    let side = WeldSide { kind, size: None, contour, ..fillet(5.0) };
                    for (arrow, other) in [(Some(side.clone()), None), (None, Some(side.clone())), (Some(side.clone()), Some(side.clone()))] {
                        let n = Weld { arrow_side: arrow, other_side: other, all_round: true, field: true, tail: Some("WPS-135".into()) };
                        let d = n.draw(c, Style { height_mm: h, width_mm: h / 10.0 }, number, metric).unwrap();
                        Scene::new(Vec2::new(420.0, 297.0), vec![Group { object: 1, kind: ObjectKind::TitleBlock, items: d.items }])
                            .validate()
                            .unwrap();
                    }
                }
            }
        }
    }
}

#[test]
fn physical_style_scales_geometry_and_metrics_together() {
    let n = note();
    let one = draw(&n, Convention::AwsA2_4_2020);
    let two = n.draw(Convention::AwsA2_4_2020, Style { height_mm: 7.0, width_mm: 0.7 }, number, metric).unwrap();
    assert_eq!(two.reference_length_mm, 2.0 * one.reference_length_mm);
    for (a, b) in lines(&one).iter().zip(lines(&two)) {
        assert_eq!(b.0, a.0 * 2.0);
        assert_eq!(b.1, a.1 * 2.0);
    }
    for (a, b) in one.text.iter().zip(&two.text) {
        assert_eq!(a.text, b.text);
        assert_eq!(b.baseline, a.baseline * 2.0);
    }
}

#[test]
fn actual_text_metrics_reserve_space_without_touching_the_symbol_or_tail() {
    let mut n = note();
    n.tail = Some("WPS".into());
    let d = n.draw(Convention::AwsA2_4_2020, Style::default(), number, |_, _| 1000.0).unwrap();
    let size = label(&d, TextRole::Size(Side::Arrow));
    let length = label(&d, TextRole::Length(Side::Arrow));
    assert!(size.baseline.x + size.width_mm < length.baseline.x - 3.5);
    assert!(length.baseline.x + length.width_mm < d.reference_length_mm);
    assert!(d.items.len() < 500);
    let d = n.draw(a(IdentificationLine::Above), Style { height_mm: 1.0, width_mm: 0.1 }, number, |_, _| 1000.0).unwrap();
    assert!(d.items.len() < 500);
    // (lettering 1 mm high: the dashed line the gap itself over the continuous one)
    let dashes: Vec<_> = reference_strokes(&d).into_iter().filter(|(a, b)| a.y == IDENTIFICATION_GAP && b.y == IDENTIFICATION_GAP).collect();
    assert_eq!(dashes.first().unwrap().0.x, 0.0);
    assert_eq!(dashes.last().unwrap().1.x, d.reference_length_mm);
    assert_eq!(dashes.len(), 1, "one patterned reference carrier");
    let Item::Stroke { pattern: Some(pattern), .. } = d.items.iter().find(|item| matches!(item, Item::Stroke { pattern: Some(_), .. })).unwrap()
    else {
        panic!("expected a patterned identification line")
    };
    assert_eq!(pattern.lengths_mm.len(), 2);
    assert!((pattern.lengths_mm[1] - 0.3).abs() < 1e-12, "the gap follows line width, independently of label width");
}

#[test]
fn hostile_styles_and_metrics_fail_without_partial_output() {
    let n = note();
    for value in [f64::NAN, f64::INFINITY, -1.0, 0.0, 0.99, 20.01] {
        assert!(n.draw(Convention::AwsA2_4_2020, Style { height_mm: value, width_mm: 0.1 }, number, metric).is_err());
    }
    for value in [f64::NAN, f64::INFINITY, -1.0, 0.0, 0.009, 1.0] {
        assert!(n.draw(Convention::AwsA2_4_2020, Style { height_mm: 3.5, width_mm: value }, number, metric).is_err());
    }
    for value in [f64::NAN, f64::INFINITY, -1.0, 0.0, 1000.1] {
        assert!(n.draw(Convention::AwsA2_4_2020, Style::default(), number, |_, _| value).is_err());
    }
}

#[test]
fn drawing_formats_all_dimensions_using_the_caller_profile() {
    let comma = |n: f64| -> Result<(String, f64)> {
        let rounded = (n * 100.0).round() / 100.0;
        Ok((format!("{rounded:.2}").replace('.', ","), rounded))
    };
    for (pitch, gap) in [(60.2, "10,10"), (100.3, "50,20")] {
        let mut n = note();
        let side = n.arrow_side.as_mut().unwrap();
        side.size = Some(Size::DeepPenetrationThroat { total_mm: 8.5, nominal_mm: 5.5 });
        side.length_mm = Some(50.1);
        side.intermittent = Some(Intermittent { count: Some(3), pitch_mm: pitch, staggered: false });
        let d = n.draw(Convention::Iso2553_2019B, Style::default(), comma, metric).unwrap();
        assert_eq!(label(&d, TextRole::Size(Side::Arrow)).text, "s8,50 a5,50");
        assert_eq!(label(&d, TextRole::Length(Side::Arrow)).text, format!("3×50,10 ({gap})"));
    }
    let mut n = note();
    let side = n.arrow_side.as_mut().unwrap();
    side.size = Some(Size::Leg(5.5));
    side.length_mm = Some(50.1);
    side.intermittent = Some(Intermittent { count: None, pitch_mm: 60.2, staggered: false });
    let d = n.draw(Convention::AwsA2_4_2020, Style::default(), comma, metric).unwrap();
    assert_eq!(label(&d, TextRole::Size(Side::Arrow)).text, "5,50");
    assert_eq!(label(&d, TextRole::Length(Side::Arrow)).text, "50,10-60,20");
    let side = n.arrow_side.as_mut().unwrap();
    side.intermittent = None;
    side.kind = Kind::SquareButt;
    side.size = Some(Size::ButtPenetration(6.25));
    let d = n.draw(Convention::Iso2553_2019B, Style::default(), comma, metric).unwrap();
    assert_eq!(label(&d, TextRole::Size(Side::Arrow)).text, "6,25");
}

#[test]
fn invalid_formatted_dimensions_fail_before_measurement() {
    let n = note();
    for (text, rounded) in [("", 1.0), ("12\n34", 1.0), ("12\u{200f}", 1.0), ("5", 0.0), ("5", f64::NAN), ("5", f64::INFINITY)] {
        assert!(n.draw(Convention::Iso2553_2019B, Style::default(), |_| Ok((text.into(), rounded)), metric).is_err());
    }
    assert!(n.draw(Convention::Iso2553_2019B, Style::default(), |_| Ok(("1".repeat(129), 1.0)), metric).is_err());
    assert!(n.draw(Convention::Iso2553_2019B, Style::default(), |_| Err(Invalid("formatter failed")), metric).is_err());

    let mut n = note();
    let side = n.arrow_side.as_mut().unwrap();
    side.length_mm = Some(50.2);
    side.intermittent = Some(Intermittent { count: None, pitch_mm: 50.4, staggered: false });
    let whole = |value: f64| Ok((format!("{value:.0}"), value.round()));
    let no_measure = |_: &str, _: f64| panic!("rejected formatting must not measure text");
    n.validate().unwrap();
    let err = n.draw(Convention::AwsA2_4_2020, Style::default(), whole, no_measure).unwrap_err();
    assert_eq!(err, Invalid("formatted pitch must exceed the formatted element length"));

    let side = n.arrow_side.as_mut().unwrap();
    side.intermittent = None;
    side.size = Some(Size::DeepPenetrationThroat { total_mm: 6.4, nominal_mm: 5.6 });
    n.validate().unwrap();
    let err = n.draw(Convention::Iso2553_2019B, Style::default(), whole, no_measure).unwrap_err();
    assert_eq!(err, Invalid("formatted total throat must exceed the formatted nominal throat"));
}

#[test]
fn identification_line_uses_one_balanced_pattern_at_paper_sizes() {
    let mut n = note();
    let side = n.arrow_side.as_mut().unwrap();
    side.size = None;
    side.length_mm = None;
    for h in [1.0, 3.5, 20.0] {
        for pos in [IdentificationLine::Above, IdentificationLine::Below] {
            let d = n.draw(a(pos), Style { height_mm: h, width_mm: h / 10.0 }, number, metric).unwrap();
            let patterned: Vec<_> = d.items.iter().filter(|item| matches!(item, Item::Stroke { pattern: Some(_), .. })).collect();
            assert_eq!(patterned.len(), 1);
            let Item::Stroke { path, closed, pattern: Some(pattern), .. } = patterned[0] else { panic!("expected a patterned identification line") };
            let y = if pos == IdentificationLine::Above { IDENTIFICATION_GAP * h } else { -IDENTIFICATION_GAP * h };
            assert_eq!(path, &[line(0.0, y, 7.0 * h, y)]);
            assert!(!closed);
            assert!((pattern.lengths_mm[0] - 1.2 * h).abs() < 1e-12);
            assert!((pattern.lengths_mm[1] - 0.3 * h).abs() < 1e-12);
            assert!((pattern.phase_mm - 0.1 * h).abs() < 1e-12);
        }
    }
    n.all_round = true;
    let d = n.draw(a(IdentificationLine::Above), Style { height_mm: 1.0, width_mm: 0.1 }, number, metric).unwrap();
    let Item::Stroke { path, pattern: Some(pattern), .. } =
        d.items.iter().find(|item| matches!(item, Item::Stroke { pattern: Some(_), .. })).unwrap()
    else {
        panic!("expected a patterned identification line")
    };
    assert_eq!(path[0].start(), Vec2::new(0.3, IDENTIFICATION_GAP));
    assert_eq!(path[0].end(), Vec2::new(7.0, IDENTIFICATION_GAP));
    assert!((pattern.lengths_mm[0] - 1.2).abs() < 1e-12);
    assert!((pattern.lengths_mm[1] - 0.3).abs() < 1e-12);
    assert!((pattern.phase_mm - 0.25).abs() < 1e-12);
}

#[test]
fn single_line_and_tail_only_notes_do_not_gain_a_pattern() {
    let unpatterned = |d: Drawing| assert!(d.items.iter().all(|item| !matches!(item, Item::Stroke { pattern: Some(_), .. })));
    let mut n = note();
    unpatterned(draw(&n, Convention::Iso2553_2019B));
    unpatterned(draw(&n, Convention::AwsA2_4_2020));
    n.other_side = n.arrow_side.clone();
    unpatterned(draw(&n, a(IdentificationLine::Above)));
    n.arrow_side = None;
    n.other_side = None;
    n.tail = Some("WPS-12".into());
    unpatterned(draw(&n, a(IdentificationLine::Above)));
}

const EVERY_KIND: [Kind; 21] = [
    Kind::Fillet,
    Kind::SquareButt,
    Kind::SingleVButt,
    Kind::SingleBevelButt,
    Kind::VBroadRootButt,
    Kind::BevelBroadRootButt,
    Kind::SingleUButt,
    Kind::SingleJButt,
    Kind::FlareVButt,
    Kind::FlareBevelButt,
    Kind::Edge,
    Kind::Plug,
    Kind::Spot,
    Kind::ResistanceSpot,
    Kind::Seam,
    Kind::ResistanceSeam,
    Kind::Stake,
    Kind::Stud,
    Kind::Surfacing,
    Kind::BackingRun,
    Kind::BackingStrip,
];

/// W51: in AWS a V and the run on its back take a reference line each, the first operation nearest
/// the arrowhead (A2.4:2012 7.7.2, 7.7.3, Figure 27), each with its circle and flag (6.7.3); every
/// other standard keeps one line. The lettering is 3.5 high and g is 5: over either line the flag's staff
/// reaches 6; under the V's the V and the tail's fork reach 5, under the run's the circle 2.25. So
/// from one line up to the next it is 6 + 5 + 3.5 = 14.5 with the run first, 6 + 2.25 + 3.5 = 11.75
/// with it after, and down the same two the other way round. With three items in the tail, one below
/// another 1.25 x 3.5 = 4.375 apart, the V's line reaches 4.375 + 1.75 + 0.875 = 7 under it and 4.375 -
/// 1.75 + 3.5 = 6.125 over it: 6 + 7 + 3.5 = 16.5 and 6.125 + 2.25 + 3.5 = 11.875 up.
#[test]
fn a_groove_and_the_run_on_its_back_take_a_line_each_in_their_order_w51() {
    let side = |kind| WeldSide { kind, size: None, length_mm: None, ..fillet(5.0) };
    let (v, run) = (Kind::SingleVButt, Kind::BackingRun);
    let n = Weld { arrow_side: Some(side(v)), other_side: Some(side(run)), all_round: true, field: true, tail: Some("135".into()) };
    let aws = Convention::AwsA2_4_2020;
    let one_line = |s: &&crate::symbol_standard::Standard| s.rules.back_run != crate::symbol_standard::BackRun::Lines;
    assert!(!one_line(&aws.standard()));
    for standard in crate::symbol_standard::STANDARDS.iter().filter(one_line) {
        assert_eq!(n.operations(standard.convention, true), std::slice::from_ref(&n), "{}", standard.name);
    }
    let items = ["135", "ISO 5817-B", "PA"].map(str::to_owned);
    assert_eq!(note().operations(aws, true), [note()], "no back run: one line");
    for (after, order, up, down, listed) in [(false, [run, v], 14.5, 11.75, 16.5), (true, [v, run], 11.75, 14.5, 11.875)] {
        let operations = n.operations(aws, after);
        let kinds: Vec<Kind> = operations.iter().filter_map(|w| w.arrow_side.as_ref().or(w.other_side.as_ref())).map(|s| s.kind).collect();
        assert_eq!(kinds, order);
        for (away, second) in [
            (Vec2::new(36.0, 28.0), Vec2::new(up, up)),
            (Vec2::new(-1.0, 2.0), Vec2::new(-up / 2.0, up)),
            (Vec2::new(2.0, -1.0), Vec2::new(down, -down)),
        ] {
            let d = draw_operations(&operations, aws, Style::default(), &[], away, number, metric).unwrap();
            let circles: Vec<Vec2> = d
                .items
                .iter()
                .filter_map(|item| match item {
                    Item::Stroke { path, closed: true, .. } => match path.as_slice() {
                        [Seg2::Arc { center, .. }] => Some(*center),
                        _ => None,
                    },
                    _ => None,
                })
                .collect();
            assert!(matches!(circles.as_slice(), [a, b] if *a == Vec2::ZERO && b.dist(second) < 1e-9), "{after} {away:?}: {circles:?}");
            // the arrow line runs on from the first elbow to the second
            assert!(lines(&d).iter().any(|(a, b)| *a == Vec2::ZERO && b.dist(second) < 1e-9), "{after} {away:?}");
            assert_eq!(d.text.iter().filter(|t| t.role == TextRole::Tail).count(), 1, "the tail is said once");
        }
        // the tail's items stand below one another on the groove's line, the lines as far apart as they ask
        let d = draw_operations(&operations, aws, Style::default(), &items, Vec2::new(0.0, 1.0), number, metric).unwrap();
        assert!(lines(&d).iter().any(|(a, b)| *a == Vec2::ZERO && b.dist(Vec2::new(0.0, listed)) < 1e-9), "{after}");
        let tail: Vec<f64> = d.text.iter().filter(|t| t.role == TextRole::Tail).map(|t| t.baseline.y).collect();
        let middle = if after { 0.0 } else { listed };
        assert!(tail.len() == 3 && tail.iter().zip([2.625_f64, -1.75, -6.125]).all(|(y, at)| (y - middle - at).abs() < 1e-9), "{after}: {tail:?}");
        // the first flag points away from an arrow line that runs on up to the right
        let d = draw_operations(&operations, aws, Style::default(), &[], Vec2::new(1.0, 1.0), number, metric).unwrap();
        let flag = d.items.iter().find_map(|i| if let Item::Fill { region } = i { Some(&region.outer.segs) } else { None }).unwrap();
        assert!(flag.iter().all(|seg| seg.start().x <= 0.0), "{flag:?}");
    }
    assert!(draw_operations(&[], aws, Style::default(), &[], Vec2::new(1.0, 1.0), number, metric).is_err());
}

/// W51: two operations stand a lettering height, 3.5, apart in every standard, from the ink of the lower line to that
/// of the upper one: a V and the run on its back, each on a line of its own, with the arrow line running up. A V is 3.5 x √3/2 =
/// 3.0311 deep and a run 1.75.
/// ISO A: the V over the line, the run under the dashed one 2.1 below it. Run first: 2.1 + 3.5 = 5.6; after: 3.0311 + 2.1 +
/// 1.75 + 3.5. ISO B and JIS: the V under the one line, the run over it: 1.75 + 3.0311 + 3.5; after: 3.5. AWS, its signs 5
/// and 2.5: 2.5 + 5 + 3.5 = 11; after: 3.5. GB/T: the V 3.5 over the line, the run 1.575 under a dashed one 1.05 below: 1.05 + 3.5 = 4.55;
/// after: 3.5 + 1.05 + 1.575 + 3.5 = 9.625. GOST writes no text for a run alone: two grooves, one's text under its shelf, from
/// 0.875 + 2.45 + 0.875 = 4.2 below it to 0.175 over it, the other's over its shelf to 0.875 + 3.5 = 4.375: 0.175 + 3.5 = 3.675,
/// the other way round 4.375 + 4.2 + 3.5 = 12.075.
#[test]
fn two_operations_stand_clear_of_each_other_in_every_standard_w51() {
    const V: f64 = 3.031_088_913;
    let steps = [
        ("iso2553_2019_a", 5.6, V + 7.35),
        ("iso2553_2019_b", V + 5.25, 3.5),
        ("aws_a2_4_2020", 11.0, 3.5),
        ("jis_z_3021_2016", V + 5.25, 3.5),
        ("gb_t_324_2008", 4.55, 9.625),
        ("gost_2_312_72", 3.675, 12.075),
    ];
    assert_eq!(steps.map(|(name, ..)| name), crate::symbol_standard::NAMES, "one for each standard");
    let side = |kind| Some(WeldSide { kind, size: None, length_mm: None, ..fillet(5.0) });
    let none = Weld { arrow_side: None, other_side: None, all_round: false, field: false, tail: None };
    let (v, run) = (Weld { arrow_side: side(Kind::SingleVButt), ..none.clone() }, Weld { other_side: side(Kind::BackingRun), ..none.clone() });
    let texts = |arrow_side, other_side| Weld { arrow_side, other_side, tail: Some("ГОСТ 5264-80-С17".into()), ..none.clone() };
    for (name, run_first, run_after) in steps {
        let convention = Convention::named(name).unwrap();
        let own = convention.standard();
        let (first, then) = if own.layout.writes_text() {
            let (under, over) = (texts(None, side(Kind::SingleVButt)), texts(side(Kind::SingleVButt), None));
            let alone = [over.clone(), texts(None, side(Kind::BackingRun))];
            assert!(draw_operations(&alone, convention, Style::default(), &[], Vec2::new(0.0, 1.0), number, metric).is_err());
            (under, over)
        } else {
            (run.clone(), v.clone())
        };
        for (operations, up) in [([first.clone(), then.clone()], run_first), ([then, first], run_after)] {
            let d = draw_operations(&operations, convention, Style::default(), &[], Vec2::new(0.0, 1.0), number, metric).unwrap();
            // (the arrow line runs on to the second elbow, as wide as the standard has it)
            let arrow_line = d.items.iter().find_map(|item| match item {
                Item::Stroke { path, width_mm, .. } => match path.as_slice() {
                    [Seg2::Line { a, b }] if *a == Vec2::ZERO && b.dist(Vec2::new(0.0, up)) < 1e-6 => Some(*width_mm),
                    _ => None,
                },
                _ => None,
            });
            assert_eq!(arrow_line, Some(0.35 * own.rules.drawn.line_width), "{name}, {up}: {:?}", lines(&d));
        }
    }
}

/// W51: a fillet over a bevel stands past the bevel's sign with a space between, only their upright
/// running through it (ISO 2553:2019 Table 2 No. 4, AWS A2.4:2012 Figure 7): in AWS the bevel is 5
/// high and the space 0.6 of 5 = 3, so under the line the fillet runs from 8 to 13 below it, its
/// size beside it to its left. A V has no upright to run on. Only a groove takes a fillet.
#[test]
fn a_fillet_over_a_groove_stands_clear_of_its_sign_w51() {
    let bevel = WeldSide { kind: Kind::SingleBevelButt, size: None, length_mm: None, fillet: Some(Size::Leg(7.0)), ..fillet(5.0) };
    let n = Weld { arrow_side: Some(bevel.clone()), other_side: None, all_round: false, field: false, tail: None };
    let d = draw(&n, Convention::AwsA2_4_2020);
    let triangle = d.items.iter().find_map(|item| match item {
        Item::Stroke { path, closed: true, .. } if path.len() == 3 => Some(path.iter().map(|seg| seg.start()).collect::<Vec<_>>()),
        _ => None,
    });
    let triangle = triangle.unwrap();
    let (low, high) = triangle.iter().fold((f64::MAX, f64::MIN), |(low, high), p| (low.min(p.y), high.max(p.y)));
    assert!((low + 13.0).abs() < 1e-9 && (high + 8.0).abs() < 1e-9, "{triangle:?}");
    let upright = lines(&d).into_iter().find(|(a, b)| a.x == b.x && a.y.max(b.y) == 0.0).unwrap().0.x;
    assert!((triangle[0].x - upright).abs() < 1e-9, "{triangle:?} on {upright}");
    let through = |d: &Drawing| lines(d).iter().any(|(a, b)| a.x == b.x && (a.y + 5.0).abs() < 1e-9 && (b.y + 8.0).abs() < 1e-9);
    assert!(through(&d), "the upright runs on to the fillet");
    let v = Weld { arrow_side: Some(WeldSide { kind: Kind::SingleVButt, ..bevel.clone() }), ..n.clone() };
    assert!(!through(&draw(&v, Convention::AwsA2_4_2020)));
    let size = label(&d, TextRole::Fillet(Side::Arrow));
    assert_eq!((size.text.as_str(), d.text.len()), ("7", 1));
    assert!(size.baseline.x + size.width_mm < upright && size.baseline.y < -8.0 && size.baseline.y > -13.0, "{size:?}");
    let iso = Weld { arrow_side: Some(WeldSide { fillet: Some(Size::Throat(5.0)), ..bevel }), ..n.clone() };
    assert_eq!(label(&draw(&iso, Convention::Iso2553_2019B), TextRole::Fillet(Side::Arrow)).text, "a5");
    assert!(n.text().unwrap().contains("fillet over it, leg=7 mm"));
    assert!(WeldSide { fillet: Some(Size::Leg(7.0)), ..fillet(5.0) }.validate().is_err());
}

/// H90: a fillet over the groove on each side of the line (w876e): in AWS, by the numbers of
/// [`a_fillet_over_a_groove_stands_clear_of_its_sign_w51`], from 8 to 13 under the line and from 8 to 13 over it, each with its
/// own size beside it. In every standard that draws signs there are two, one on each side.
#[test]
fn a_fillet_over_the_groove_on_each_side_has_a_sign_and_a_size_each_w876f() {
    let bevel = |leg: f64| WeldSide { kind: Kind::SingleBevelButt, size: None, length_mm: None, fillet: Some(Size::Leg(leg)), ..fillet(5.0) };
    let both = Weld { arrow_side: Some(bevel(7.0)), other_side: Some(bevel(4.0)), all_round: false, field: false, tail: None };
    let spans = |d: &Drawing| -> Vec<[f64; 2]> {
        let closed = d.items.iter().filter_map(|item| match item {
            Item::Stroke { path, closed: true, .. } if path.len() == 3 => Some(path.iter().map(|seg| seg.start().y).collect::<Vec<_>>()),
            _ => None,
        });
        let mut spans: Vec<[f64; 2]> =
            closed.map(|ys| [ys.iter().copied().fold(f64::MAX, f64::min), ys.iter().copied().fold(f64::MIN, f64::max)]).collect();
        spans.sort_by(|x, y| x[0].total_cmp(&y[0]));
        spans
    };
    let d = draw(&both, Convention::AwsA2_4_2020);
    let (got, want) = (spans(&d), [[-13.0, -8.0], [8.0, 13.0]]);
    assert!(got.len() == 2 && got.iter().zip(want).all(|(g, w)| (g[0] - w[0]).abs() < 1e-9 && (g[1] - w[1]).abs() < 1e-9), "{got:?}");
    for (side, text, [low, high]) in [(Side::Arrow, "7", want[0]), (Side::Other, "4", want[1])] {
        let size = label(&d, TextRole::Fillet(side));
        assert!(size.text == text && size.baseline.y > low && size.baseline.y < high, "{size:?}");
    }
    for name in crate::symbol_standard::NAMES {
        let convention = Convention::named(name).unwrap();
        if convention.standard().layout.writes_text() {
            continue;
        }
        let got = spans(&draw(&both, convention));
        assert!(got.len() == 2 && got[0][1] < 0.0 && got[1][0] > 0.0, "{name}: {got:?}");
    }
}

/// W426: a plug's depth of filling stands inside its sign (ISO 2553:2019 5.6, 5.7), not before it; a
/// plug to the full depth has no number.
#[test]
fn a_plug_s_depth_of_filling_stands_inside_its_sign() {
    let plug = |size| WeldSide { kind: Kind::Plug, size, length_mm: None, contour: Some(Contour::Flush), ..fillet(5.0) };
    let note = |size| Weld { arrow_side: Some(plug(size)), other_side: None, all_round: false, field: false, tail: None };
    // the sign's own lines, from its left side to its right one
    let sign = |d: &Drawing| {
        let xs = d.items.iter().find_map(|item| match item {
            Item::Stroke { path, .. } if path.len() == 3 => match (&path[0], &path[2]) {
                (Seg2::Line { a, .. }, Seg2::Line { b, .. }) => Some([a.x, b.x]),
                _ => None,
            },
            _ => None,
        });
        xs.unwrap()
    };
    for convention in [a(IdentificationLine::Below), Convention::Iso2553_2019B, Convention::AwsA2_4_2020] {
        assert!(draw(&note(None), convention).text.is_empty());
        let d = draw(&note(Some(Size::Nominal(4.0))), convention);
        let (text, [left, right]) = (label(&d, TextRole::Size(Side::Arrow)), sign(&d));
        assert_eq!((text.text.as_str(), d.text.len()), ("4", 1));
        assert!(text.baseline.x > left && text.baseline.x + text.width_mm < right, "{:?} in {left}..{right}", text.baseline);
    }
}

/// W583: a plug's hole before its sign and its depth of filling in it (ISO 2553:2019 Table 6 No. 3 and 4; AWS
/// A2.4:2012 9.2, 10.2), rows of plugs, slots, seams and studs (Table 6 No. 3.3, 4.3, 6.1, 8.1; AWS 9.5, 9.6, 12.5,
/// 14.3, 14.4): in AWS their number is in brackets outside the sign. The clear space of 40 every 100 is 60.
#[test]
fn plugs_and_studs_say_their_hole_and_their_row_w583() {
    let round = |depth_mm| Some(Size::Hole { wide_mm: 20.0, slot: false, depth_mm });
    let slot = Some(Size::Hole { wide_mm: 12.0, slot: true, depth_mm: None });
    for (kind, size, length_mm, row, iso, aws) in [
        (Kind::Plug, round(None), None, None, "d20", "Ø 20"),
        (Kind::Plug, round(Some(5.0)), None, None, "d20|5", "Ø 20|5"),
        (Kind::Plug, slot, None, None, "c12", "12"),
        (Kind::Plug, round(None), None, Some((3, 50.0)), "d20|3 (50)", "Ø 20|50|(3)"),
        (Kind::Plug, slot, Some(40.0), Some((3, 100.0)), "c12|3×40 (60)", "12|40-100|(3)"),
        (Kind::Seam, Some(Size::Nominal(4.0)), Some(40.0), Some((3, 100.0)), "4|3×40 (60)", "4|40-100|(3)"),
        (Kind::Stud, Some(Size::Nominal(8.0)), None, Some((4, 30.0)), "8|4 (30)", "8|30|(4)"),
    ] {
        let intermittent = row.map(|(count, pitch_mm)| Intermittent { count: Some(count), pitch_mm, staggered: false });
        let n = Weld { arrow_side: Some(WeldSide { kind, size, length_mm, intermittent, ..fillet(5.0) }), ..note() };
        for (c, want) in [(a(IdentificationLine::Below), iso), (Convention::Iso2553_2019B, iso), (Convention::AwsA2_4_2020, aws)] {
            let d = draw(&n.shown(c, 1.0), c);
            assert_eq!(d.text.iter().map(|t| t.text.as_str()).collect::<Vec<_>>().join("|"), want, "{kind:?} in {c:?}");
            // the number hangs below the sign, 5 high (0.6 of it a plug's), on the arrow side below the line
            if let Some(number) = d.text.iter().find(|t| t.text.starts_with('(')) {
                let foot = if kind == Kind::Plug { -3.0 } else { -5.0 };
                assert!(number.baseline.y + 0.7 * number.height_mm < foot, "{kind:?}: {:?}", number.baseline);
            }
        }
    }
    let row = Some(Intermittent { count: Some(4), pitch_mm: 80.0, staggered: false });
    let stud = WeldSide { kind: Kind::Stud, size: None, intermittent: row, ..fillet(5.0) };
    assert!(stud.validate().is_err(), "studs have no length");
    assert!(WeldSide { size: round(None), ..fillet(5.0) }.validate().is_err(), "a fillet has no hole");
    assert!(WeldSide { kind: Kind::Plug, size: round(Some(0.0)), ..fillet(5.0) }.validate().is_err());
}

/// W583: a plug's sign takes the hole read from the parts beside its depth of filling, to a hundredth of a mm; no
/// other sign does. An edge weld's sign is closed on top (ISO 2553:2019 Table 1 No. 19): three lines round, one up its middle.
#[test]
fn a_plug_s_sign_takes_its_hole_and_an_edge_s_is_closed_w583() {
    let of = |kind, size| Weld { arrow_side: Some(WeldSide { kind, size, length_mm: None, ..fillet(5.0) }), ..note() };
    let read = of(Kind::Plug, Some(Size::Nominal(4.0))).with_hole(Some((20.004, false, None)), 1.0).arrow_side.unwrap().size;
    assert_eq!(read, Some(Size::Hole { wide_mm: 20.0, slot: false, depth_mm: Some(4.0) }));
    assert_eq!(of(Kind::Plug, None).with_hole(None, 1.0), of(Kind::Plug, None));
    assert_eq!(note().with_hole(Some((20.0, false, None)), 1.0), note());
    // a slot's length goes to the right of the sign (ISO 2553:2019 5.3.1; AWS A2.4:2012 10.3), to a hundredth too
    let slot = of(Kind::Plug, None).with_hole(Some((22.0, true, Some(50.004))), 1.0);
    let read = slot.arrow_side.as_ref().unwrap();
    assert_eq!((read.size, read.length_mm), (Some(Size::Hole { wide_mm: 22.0, slot: true, depth_mm: None }), Some(50.0)));
    for (c, want) in [(Convention::Iso2553_2019B, "c22|50"), (Convention::AwsA2_4_2020, "22|50")] {
        let d = draw(&slot.shown(c, 1.0), c);
        assert_eq!(d.text.iter().map(|t| t.text.as_str()).collect::<Vec<_>>().join("|"), want, "{c:?}");
    }
    for (c, high) in [(Convention::Iso2553_2019B, 3.5), (Convention::AwsA2_4_2020, 5.0)] {
        let d = draw(&of(Kind::Edge, None), c);
        let bars = lines(&d).into_iter().filter(|(a, b)| (a.y - b.y).abs() < 1e-9 && a.y.abs() > 1e-9);
        let level: Vec<f64> = bars.map(|(a, b)| (a.x - b.x).abs() + a.y).collect();
        // (0.6 of the sign's height wide, that far below the line)
        assert!(matches!(level[..], [bar] if (bar - (0.6 - 1.0) * high).abs() < 1e-9), "{c:?}: {level:?}");
        assert_eq!(d.items.len(), 3, "the reference line, the outline and the middle");
    }
}

/// W639: the sign of a root reinforcement 3 high, opposite the V (ISO 2553:2019 4.5.5, Figure 3; AWS A2.4:2012 6.13): a
/// filled half round as wide as the lettering is high (3.5, AWS 5) with its flat on the line, on the dashed one below in
/// system A, 0.6 x 3.5 = 2.1 down; the 3 left of it. With no height it stands without a number.
#[test]
fn a_root_reinforcement_is_a_filled_half_round_with_its_height_left_of_it_w639() {
    let side = |kind, size| WeldSide { kind, size, length_mm: None, ..fillet(5.0) };
    for (convention, wide, line, way) in
        [(a(IdentificationLine::Below), 3.5, -2.1, -1.0), (Convention::Iso2553_2019B, 3.5, 0.0, 1.0), (Convention::AwsA2_4_2020, 5.0, 0.0, 1.0)]
    {
        for height in [Some(3.0), None] {
            let other = side(Kind::MeltThrough, height.map(Size::Nominal));
            let d = draw(&Weld { arrow_side: Some(side(Kind::SingleVButt, None)), other_side: Some(other), ..note() }, convention);
            let filled = d.items.iter().find_map(|item| if let Item::Fill { region } = item { Some(&region.outer.segs) } else { None }).unwrap();
            let [Seg2::Arc { center, radius, start, sweep }, Seg2::Line { a: from, b: to }] = filled[..] else { panic!("{filled:?}") };
            assert!((radius - wide / 2.0).abs() < 1e-9 && (center.y - line).abs() < 1e-9 && (sweep - std::f64::consts::PI).abs() < 1e-9);
            // (counter-clockwise from its right end up, from its left end down, and the flat closes it)
            let first = if way > 0.0 { 0.0 } else { std::f64::consts::PI };
            assert!((start - first).abs() < 1e-9 && ((to.x - from.x) * way - wide).abs() < 1e-9 && (from.y - to.y).abs() < 1e-9, "{convention:?}");
            let text = d.text.iter().find(|t| t.role == TextRole::Size(Side::Other));
            assert_eq!(text.map(|t| t.text.as_str()), height.map(|_| "3"), "{convention:?}");
            assert!(text.is_none_or(|t| t.baseline.x + t.width_mm < center.x - radius), "{convention:?}: left of the sign");
        }
    }
    let row = Some(Intermittent { count: Some(3), pitch_mm: 50.0, staggered: false });
    assert!(WeldSide { intermittent: row, length_mm: Some(10.0), ..side(Kind::MeltThrough, None) }.validate().is_err());
}

/// W135: a hole welded shut takes the basic symbol in every standard: one plain reference line, no
/// sign on it, and the words in the tail after what it said; a fillet is kept.
#[test]
fn a_hole_welded_shut_has_the_basic_symbol_with_words_in_its_tail() {
    let plug = WeldSide { kind: Kind::Plug, size: None, length_mm: None, contour: Some(Contour::Flush), ..fillet(5.0) };
    let n = Weld { arrow_side: Some(plug), other_side: None, all_round: false, field: true, tail: None };
    for (typed, want) in [(None, "hole welded shut"), (Some("135/WPS 12"), "135/WPS 12/hole welded shut")] {
        let shut = Weld { tail: typed.map(str::to_owned), ..n.clone() }.as_hole_shut();
        assert!(shut.field && shut.arrow_side.is_none() && shut.other_side.is_none());
        for convention in [a(IdentificationLine::Below), Convention::Iso2553_2019B, Convention::AwsA2_4_2020] {
            let d = draw(&shut, convention);
            assert!(!d.items.iter().any(|item| matches!(item, Item::Stroke { pattern: Some(_), .. })), "no dashed line");
            assert_eq!(d.text.iter().map(|t| (t.role, t.text.as_str())).collect::<Vec<_>>(), [(TextRole::Tail, want)]);
        }
    }
    let full = "x".repeat(MAX_TAIL_BYTES);
    assert_eq!(Weld { tail: Some(full.clone()), ..n }.as_hole_shut().tail, Some(full), "a full tail keeps what was typed");
    assert_eq!(note().as_hole_shut(), note());
}

/// ISO 2553:2019 Table 1 No. 22: a stake weld is a narrow triangle standing on its point on the
/// reference line; 5.13 and Table 6 No. 5.3: its size d, the width at the faying surface, to its
/// left. A seam's symbol turns into it, its width replaced by d; a fillet is kept.
#[test]
fn a_stake_weld_stands_on_its_point_sized_at_the_faying_surface() {
    let seam = WeldSide { kind: Kind::Seam, size: Some(Size::Nominal(2.4)), length_mm: None, ..fillet(5.0) };
    let n = Weld { arrow_side: Some(seam), other_side: Some(fillet(5.0)), all_round: false, field: false, tail: None };
    let bare = n.clone().as_stake(None, 1.0).arrow_side.unwrap();
    assert_eq!((bare.kind, bare.size), (Kind::Stake, None), "no width yet: no size");
    // w554: 1.6154 mm wide is 1.62, in an inch design 0.0636 in and not 0.063598
    let inches = n.clone().as_stake(Some(1.6154), 25.4).shown(Convention::Iso2553_2019B, 25.4);
    assert!(matches!(inches.arrow_side.unwrap().size, Some(Size::Nominal(d)) if (d - 0.0636).abs() < 1e-9));
    let n = n.as_stake(Some(1.6154), 1.0);
    let stake = n.arrow_side.clone().unwrap();
    assert_eq!((stake.kind, stake.size), (Kind::Stake, Some(Size::Nominal(1.62))));
    assert_eq!(n.other_side.as_ref().unwrap().kind, Kind::Fillet);
    let one = Weld { other_side: None, ..n };
    let d = draw(&one, Convention::Iso2553_2019B);
    let triangle: Vec<(Vec2, Vec2)> = d
        .items
        .iter()
        .find_map(|item| match item {
            Item::Stroke { path, closed: true, .. } if path.len() == 3 => {
                Some(path.iter().filter_map(|s| if let Seg2::Line { a, b } = s { Some((*a, *b)) } else { None }).collect())
            }
            _ => None,
        })
        .unwrap();
    // the point sits on the reference line; the base, across from it, is half as wide as it stands high
    let point = triangle[0].1;
    assert!(reference_strokes(&d).iter().any(|(a, _)| (a.y - point.y).abs() < 1e-9), "{triangle:?}");
    let (base_a, base_b) = triangle[2];
    assert!((base_a.y - base_b.y).abs() < 1e-9, "{triangle:?}");
    assert!(((base_a.y - point.y).abs() - 2.0 * (base_a.x - base_b.x).abs()).abs() < 1e-9, "{triangle:?}");
    assert!(d.text.iter().any(|t| t.text == "1.62"), "{:?}", d.text.iter().map(|t| &t.text).collect::<Vec<_>>());
    // AWS A2.4:2012 has no stake weld symbol: the seam's circle, no triangle
    let aws = draw(&one, Convention::AwsA2_4_2020);
    assert!(!aws.items.iter().any(|item| matches!(item, Item::Stroke { path, closed: true, .. } if path.len() == 3)));
    assert!(aws.items.iter().any(|item| matches!(item, Item::Stroke { path, .. } if matches!(path.as_slice(), [Seg2::Arc { .. }]))));
}

#[test]
fn every_kind_draws_on_either_side_in_every_convention() {
    for kind in EVERY_KIND {
        let side = WeldSide { kind, size: None, length_mm: None, ..fillet(5.0) };
        for (arrow, other) in [(true, false), (false, true), (true, true)] {
            let n =
                Weld { arrow_side: arrow.then(|| side.clone()), other_side: other.then(|| side.clone()), all_round: false, field: false, tail: None };
            for c in [a(IdentificationLine::Above), a(IdentificationLine::Below), Convention::Iso2553_2019B, Convention::AwsA2_4_2020] {
                let d = draw(&n, c);
                // the reference line and at least one stroke of the symbol itself
                assert!(d.items.len() >= 2, "{kind:?} in {c:?}");
                let dashed = d.items.iter().any(|item| matches!(item, Item::Stroke { pattern: Some(_), .. }));
                // only ISO system A names a side by its dashed line, and only for a one-sided weld
                // that has a side: a weld between the sheets sits on the middle of the line
                let expected = matches!(c, Convention::Iso2553_2019A { .. }) && arrow != other && !kind.is_centred();
                assert_eq!(dashed, expected, "{kind:?} in {c:?}");
            }
        }
    }
}

/// W575: every sign stands wholly on its own side. ISO 2553:2019 Table 5 and 4.7.2.1A: system A has the arrow side's
/// on the continuous line and the other side's on the dashed one, each away from the other line; 4.7.2.1B and AWS
/// A2.4:2012 6.2: the arrow side's below the line, the other's above. A resistance spot or seam stands across it.
#[test]
fn each_sign_stands_on_its_own_side_of_the_line_w575() {
    use IdentificationLine::{Above, Below};
    let gap = IDENTIFICATION_GAP * Style::default().height_mm;
    // which way the arrow side's sign points, and the line the other side's stands on
    let systems = [(a(Below), 1.0, -gap), (a(Above), -1.0, gap), (Convention::Iso2553_2019B, -1.0, 0.0), (Convention::AwsA2_4_2020, -1.0, 0.0)];
    let mut wrong = Vec::new();
    for kind in EVERY_KIND {
        for (convention, up, dashed) in systems {
            // (at a weld between the sheets there is no dashed line)
            let dashed = if kind.is_centred() { 0.0 } else { dashed };
            for (side, up, foot) in [(Side::Arrow, up, 0.0), (Side::Other, -up, dashed)] {
                let sign = WeldSide { kind, size: None, length_mm: None, ..fillet(5.0) };
                let on = |of: Side| (of == side).then(|| sign.clone());
                let d = draw(&Weld { arrow_side: on(Side::Arrow), other_side: on(Side::Other), ..note() }, convention);
                // (the first item is the reference line, the dashed one has its pattern)
                let mut heights: Vec<f64> = Vec::new();
                for item in d.items.iter().skip(1) {
                    let Item::Stroke { path, pattern: None, .. } = item else { continue };
                    for seg in path {
                        heights.extend([seg.start().y, seg.end().y]);
                        // (a whole circle's top and foot, a half round's far point)
                        if let Seg2::Arc { center, radius, sweep, .. } = seg {
                            if sweep.abs() > 6.0 {
                                heights.extend([center.y - radius, center.y + radius]);
                            } else if sweep.abs() > 3.0 {
                                heights.push(center.y + radius * sweep.signum());
                            }
                        }
                    }
                }
                let out: Vec<f64> = heights.iter().map(|y| up * (y - foot)).collect();
                let (least, most) = (out.iter().copied().fold(f64::INFINITY, f64::min), out.iter().copied().fold(f64::NEG_INFINITY, f64::max));
                let right = if kind.is_centred() { (least + most).abs() < 1e-9 && most > 0.5 } else { least > -1e-9 && most > 0.5 };
                if !right {
                    wrong.push(format!("{kind:?} on the {side:?} side in {convention:?}: {least} to {most} off its line"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} of {}:\n{}", wrong.len(), EVERY_KIND.len() * 8, wrong.join("\n"));
}

/// #24180 W11: a flare-V is two quarter rounds, a flare bevel an upright and one quarter round,
/// each round centred on the line and curving away from the root (ISO 2553:2019 Table 1 No. 8 and 9,
/// AWS A2.4:2012 Figure 1); on both sides, mirrored across the line (ISO 2553:2019 Table 6 No. 1.6,
/// AWS A2.4:2012 Figure 22 (E)).
#[test]
fn flare_grooves_are_quarter_rounds_curving_away_from_the_root() {
    for (kind, rounds) in [(Kind::FlareVButt, 2), (Kind::FlareBevelButt, 1)] {
        let side = WeldSide { kind, size: Some(Size::ButtPenetration(4.0)), length_mm: None, ..fillet(5.0) };
        let n = Weld { arrow_side: Some(side.clone()), other_side: Some(side), all_round: false, field: false, tail: None };
        for c in [Convention::Iso2553_2019B, Convention::AwsA2_4_2020] {
            let d = draw(&n, c);
            let arcs: Vec<_> = d
                .items
                .iter()
                .flat_map(|i| match i {
                    Item::Stroke { path, .. } => path.as_slice(),
                    _ => &[],
                })
                .filter_map(|s| match *s {
                    Seg2::Arc { center, radius, start, sweep } => Some((center, radius, start, sweep)),
                    _ => None,
                })
                .collect();
            assert_eq!(arcs.len(), 2 * rounds, "{kind:?} in {c:?}");
            // each round's foot on the line, its top a radius off it above the centre: (foot x, top)
            let ends: Vec<(f64, Vec2)> = arcs
                .iter()
                .map(|&(center, radius, start, sweep)| {
                    assert!(center.y.abs() < 1e-12 && (sweep.abs() - std::f64::consts::FRAC_PI_2).abs() < 1e-12, "{kind:?} in {c:?}");
                    let at = |t: f64| Vec2::new(center.x + radius * t.det_cos(), center.y + radius * t.det_sin());
                    let (a, b) = (at(start), at(start + sweep));
                    let (foot, top) = if a.y.abs() < 1e-9 { (a, b) } else { (b, a) };
                    assert!(foot.y.abs() < 1e-9 && (top.y.abs() - radius).abs() < 1e-9 && (top.x - center.x).abs() < 1e-9, "{kind:?} in {c:?}");
                    (foot.x, top)
                })
                .collect();
            for below in [false, true] {
                let side: Vec<_> = ends.iter().filter(|(_, top)| (top.y < 0.0) == below).collect();
                assert_eq!(side.len(), rounds, "one shape each side: {kind:?} in {c:?}");
                // the root: between a flare-V's feet, or a flare bevel's upright on this side
                let root = if rounds == 2 {
                    (side[0].0 + side[1].0) / 2.0
                } else {
                    lines(&d).iter().find(|(a, b)| a.x == b.x && ((a.y + b.y) < 0.0) == below).map(|(a, _)| a.x).unwrap()
                };
                for (foot, top) in side {
                    assert!((top.x - root).abs() > (foot - root).abs() + 1e-9, "curving away from the root: {kind:?} in {c:?}");
                }
            }
            assert_eq!(label(&d, TextRole::Size(Side::Arrow)).text, if c == Convention::AwsA2_4_2020 { "(4)" } else { "4" });
        }
    }
}

#[test]
fn a_weld_between_the_sheets_straddles_the_reference_line() {
    for kind in [Kind::ResistanceSpot, Kind::ResistanceSeam] {
        let side = WeldSide { kind, size: Some(Size::Nominal(6.0)), length_mm: None, ..fillet(5.0) };
        let n = Weld { arrow_side: Some(side), other_side: None, all_round: false, field: false, tail: None };
        let d = draw(&n, Convention::Iso2553_2019B);
        let circle = d
            .items
            .iter()
            .find_map(|item| match item {
                Item::Stroke { path, .. } => match path.as_slice() {
                    [Seg2::Arc { center, .. }] => Some(*center),
                    _ => None,
                },
                _ => None,
            })
            .unwrap();
        assert!(circle.y.abs() < 1e-12, "{kind:?}");
        assert_eq!(label(&d, TextRole::Size(Side::Arrow)).text, "6");
    }
}

/// Spots in series are a count and a spacing centre to centre, n (e), with no length (ISO
/// 2553:2019 5.8, Table 6 No. 5.1), and a length is refused. AWS A2.4:2012 has the pitch right of the sign (11.3)
/// and the number in brackets on the side the sign is on, centred on it (11.4.1): under an arrow side's.
#[test]
fn spots_in_series_are_written_n_e() {
    for kind in [Kind::ResistanceSpot, Kind::Spot] {
        let side = WeldSide {
            kind,
            size: Some(Size::Nominal(6.0)),
            length_mm: None,
            intermittent: Some(Intermittent { count: Some(5), pitch_mm: 25.0, staggered: false }),
            contour: None,
            gap_mm: None,
            angle_deg: None,
            fillet: None,
            groove_depth_mm: None,
        };
        let n = Weld { arrow_side: Some(side), other_side: None, all_round: false, field: false, tail: None };
        let d = draw(&n, a(IdentificationLine::Below));
        assert_eq!(label(&d, TextRole::Length(Side::Arrow)).text, "5 (25)", "{kind:?}");
        let d = draw(&n, Convention::AwsA2_4_2020);
        let row: Vec<&Text> = d.text.iter().filter(|t| t.role == TextRole::Length(Side::Arrow)).collect();
        assert_eq!(row.iter().map(|t| t.text.as_str()).collect::<Vec<_>>(), ["25", "(5)"], "{kind:?}");
        // (the sign is the only circle)
        let arc = |seg: &Seg2| if let Seg2::Arc { center, radius, .. } = seg { Some((*center, *radius)) } else { None };
        let circle = d.items.iter().find_map(|item| if let Item::Stroke { path, .. } = item { path.iter().find_map(arc) } else { None });
        let (centre, radius) = circle.expect("the spot's sign");
        assert!((row[1].baseline.x + row[1].width_mm / 2.0 - centre.x).abs() < 1e-9, "{kind:?}: centred on it");
        assert!(row[1].baseline.y + 0.7 * row[1].height_mm < centre.y - radius, "{kind:?}: clear below it");
        assert!(row[0].baseline.x > centre.x + radius, "{kind:?}: the pitch right of it");
        let mut long = n.clone();
        long.arrow_side.as_mut().unwrap().length_mm = Some(10.0);
        assert!(long.validate().is_err(), "{kind:?}");
    }
}

#[test]
fn unequal_legs_and_plain_sizes_are_written_per_convention() {
    let mut n = note();
    n.arrow_side.as_mut().unwrap().size = Some(Size::UnequalLegs { first_mm: 6.0, second_mm: 8.0 });
    // ISO 2553:2019 5.5.1, Table 6 No. 2.3; AWS A2.4:2012 Figure 32 (D)
    assert_eq!(label(&draw(&n, Convention::Iso2553_2019B), TextRole::Size(Side::Arrow)).text, "z₁6 z₂8");
    assert_eq!(label(&draw(&n, Convention::AwsA2_4_2020), TextRole::Size(Side::Arrow)).text, "6 × 8");
    assert!(n.text().unwrap().contains("second leg=8 mm"));
    n.arrow_side.as_mut().unwrap().size = Some(Size::UnequalLegs { first_mm: 6.0, second_mm: 6.0 });
    assert_eq!(label(&draw(&n, Convention::Iso2553_2019B), TextRole::Size(Side::Arrow)).text, "z6", "two alike are one leg");
    assert_eq!(label(&draw(&n, Convention::AwsA2_4_2020), TextRole::Size(Side::Arrow)).text, "6");
    // a size's meaning stays with its kind
    for kind in EVERY_KIND {
        let nominal = WeldSide { kind, size: Some(Size::Nominal(5.0)), length_mm: None, ..fillet(5.0) };
        assert_eq!(nominal.validate().is_ok(), kind.takes_nominal(), "{kind:?}");
        let depth = WeldSide { kind, size: Some(Size::ButtPenetration(5.0)), length_mm: None, ..fillet(5.0) };
        assert_eq!(depth.validate().is_ok(), kind.is_butt(), "{kind:?}");
    }
}

#[test]
fn toes_blended_is_iso_s_sign_and_aws_s_convex_mark() {
    let mut n = note();
    n.arrow_side.as_mut().unwrap().contour = Some(Contour::ToesBlended);
    let radii = |d: &Drawing| -> Vec<f64> {
        d.items
            .iter()
            .flat_map(|i| match i {
                Item::Stroke { path, .. } => path.as_slice(),
                _ => &[],
            })
            .filter_map(|p| match p {
                Seg2::Arc { radius, .. } => Some(*radius),
                _ => None,
            })
            .collect()
    };
    let near = |got: Vec<f64>, want: &[f64]| got.len() == want.len() && got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-9);
    // ISO 2553:2019 Table 3 No. 4: two cups, a quarter of g = 3.5 round, and no convex arc
    let iso = radii(&draw(&n, Convention::Iso2553_2019B));
    assert!(near(iso.clone(), &[0.875, 0.875]), "{iso:?}");
    // AWS A2.4 has no such sign: the convex face's mark, 1.5 g = 7.5 round
    let aws = radii(&draw(&n, Convention::AwsA2_4_2020));
    assert!(near(aws.clone(), &[7.5]), "{aws:?}");
    assert!(n.text().unwrap().contains("toes blended smoothly"));
}
