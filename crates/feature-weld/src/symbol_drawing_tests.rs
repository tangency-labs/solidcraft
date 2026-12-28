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
    }
}

/// A groove's root gap inside its sign, on one side of the line only, and its included angle
/// outside it on both (ISO 2553:2019 6.2, 6.3): a double V of 50 and 60 degrees, 2 apart. A
/// gap of nothing is left off, and neither is taken by a fillet.
#[test]
fn a_groove_sign_carries_its_root_gap_and_included_angles() {
    let v = WeldSide { kind: Kind::SingleVButt, size: None, length_mm: None, ..fillet(5.0) };
    let mut n = Weld { arrow_side: Some(v.clone()), other_side: Some(v), all_round: false, field: false, tail: None };
    n.mark_groove(Some(2.04), [Some(50.0), Some(60.0)]);
    for c in [Convention::Iso2553_2019B, Convention::AwsA2_4_2020] {
        let d = draw(&n, c);
        assert_eq!(label(&d, TextRole::Gap(Side::Arrow)).text, "2");
        assert!(!d.text.iter().any(|t| t.role == TextRole::Gap(Side::Other)), "on one side only");
        let (arrow, other) = (label(&d, TextRole::Angle(Side::Arrow)), label(&d, TextRole::Angle(Side::Other)));
        assert_eq!((arrow.text.as_str(), other.text.as_str()), ("50°", "60°"));
        assert!(arrow.baseline.y < label(&d, TextRole::Gap(Side::Arrow)).baseline.y && other.baseline.y > 0.0, "outside the sign");
    }
    assert!(n.text().unwrap().contains("root gap=2 mm, included angle=50 degrees"));
    n.mark_groove(Some(0.0), [None, None]);
    assert!(n.arrow_side.as_ref().is_some_and(|s| s.gap_mm.is_none() && s.angle_deg.is_none()));
    let mut f = Weld { arrow_side: Some(fillet(5.0)), other_side: None, all_round: false, field: false, tail: None };
    f.mark_groove(Some(2.0), [Some(50.0), None]);
    assert_eq!(f.arrow_side, Some(fillet(5.0)), "a fillet has no groove");
    assert!(WeldSide { gap_mm: Some(2.0), ..fillet(5.0) }.validate().is_err());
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
        intermittent: Some(Intermittent { count: None, pitch_mm: 100.0 }),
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
        n.arrow_side.as_mut().unwrap().intermittent = Some(Intermittent { count: Some(3), pitch_mm: 100.0 });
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
    n.arrow_side.as_mut().unwrap().intermittent = Some(Intermittent { count: None, pitch_mm: 100.0 });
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
                _ => s.intermittent = Some(Intermittent { count: None, pitch_mm: v }),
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
        let s = WeldSide { intermittent: Some(Intermittent { count: None, pitch_mm: pitch }), ..fillet(5.0) };
        assert!(s.validate().is_err());
    }
    for length in [MIN_DIMENSION_MM, 50.0] {
        let s = WeldSide {
            length_mm: Some(length),
            intermittent: Some(Intermittent { count: None, pitch_mm: length + MIN_DIMENSION_MM }),
            ..fillet(5.0)
        };
        assert!(s.validate().is_ok());
    }
    let mut n = note();
    n.arrow_side.as_mut().unwrap().intermittent = Some(Intermittent { count: None, pitch_mm: 100.0 });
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
    n.arrow_side.as_mut().unwrap().intermittent = Some(Intermittent { count: None, pitch_mm: 100.0 });
    n.all_round = true;
    assert!(n.validate().is_err());
    n.all_round = false;
    n.other_side = Some(fillet(5.0));
    assert!(n.validate().is_err());
    n.other_side = n.arrow_side.clone();
    assert!(n.validate().is_ok());
    n.arrow_side.as_mut().unwrap().intermittent.as_mut().unwrap().count = Some(3);
    assert!(n.validate().is_err()); // One side cannot silently supply the other side's count.
    n.other_side.as_mut().unwrap().intermittent.as_mut().unwrap().count = Some(4);
    assert!(n.validate().is_err());
    n.other_side.as_mut().unwrap().intermittent.as_mut().unwrap().count = Some(3);
    assert!(n.validate().is_ok());
    n.other_side.as_mut().unwrap().length_mm = Some(25.0);
    assert!(n.validate().is_err());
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
        }]
    );
    items.clear();
    let top = h * 3.0_f64.sqrt() / 2.0;
    elementary(&mut items, Kind::SingleVButt, 10.0, 0.0, h, top, 0.35);
    assert_eq!(
        items,
        vec![Item::Stroke { path: vec![line(10.0, top, 11.75, 0.0), line(11.75, 0.0, 13.5, top)], closed: false, width_mm: 0.35, pattern: None }]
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
        side.intermittent = Some(Intermittent { count: Some(3), pitch_mm: pitch });
        let d = n.draw(Convention::Iso2553_2019B, Style::default(), comma, metric).unwrap();
        assert_eq!(label(&d, TextRole::Size(Side::Arrow)).text, "s8,50 a5,50");
        assert_eq!(label(&d, TextRole::Length(Side::Arrow)).text, format!("3×50,10 ({gap})"));
    }
    let mut n = note();
    let side = n.arrow_side.as_mut().unwrap();
    side.size = Some(Size::Leg(5.5));
    side.length_mm = Some(50.1);
    side.intermittent = Some(Intermittent { count: None, pitch_mm: 60.2 });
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
    side.intermittent = Some(Intermittent { count: None, pitch_mm: 50.4 });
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

const EVERY_KIND: [Kind; 22] = [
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
    Kind::MeltThrough,
];

/// ISO 2553:2019 Table 1 No. 22: a stake weld is a narrow triangle standing on its point on the
/// reference line; 5.13 and Table 6 No. 5.3: its size d, the width at the faying surface, to its
/// left. A seam's symbol turns into it, its width replaced by d; a fillet is kept.
#[test]
fn a_stake_weld_stands_on_its_point_sized_at_the_faying_surface() {
    let seam = WeldSide { kind: Kind::Seam, size: Some(Size::Nominal(2.4)), length_mm: None, ..fillet(5.0) };
    let n = Weld { arrow_side: Some(seam), other_side: Some(fillet(5.0)), all_round: false, field: false, tail: None };
    let bare = n.clone().as_stake(None).arrow_side.unwrap();
    assert_eq!((bare.kind, bare.size), (Kind::Stake, None), "no width yet: no size");
    let n = n.as_stake(Some(1.62));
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
        // (a mark, no weld: drawn opposite the weld it belongs to)
        if kind == Kind::MeltThrough {
            continue;
        }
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

/// Melt-through under AWS A2.4 is a filled half round on the side of the reference line away from
/// the groove's sign, its flat side on the line (Modern Welding, 12th ed., Figs. 3-22 and 3-34).
/// The default symbol is 5 mm high, so the half round is 2.5 in radius, opposite the middle of the
/// groove's sign. ISO 2553 draws the groove as it does without the mark.
#[test]
fn melt_through_is_a_filled_half_round_opposite_the_groove_under_aws_only() {
    let plain = |kind| WeldSide { kind, size: None, length_mm: None, ..fillet(5.0) };
    let melt = Some(plain(Kind::MeltThrough));
    for (kind, width) in [(Kind::SingleVButt, 10.0), (Kind::SquareButt, 3.0), (Kind::SingleBevelButt, 5.0)] {
        for below in [false, true] {
            let groove = Some(plain(kind));
            let (arrow_side, other_side) = if below { (melt.clone(), groove) } else { (groove, melt.clone()) };
            let n = Weld { arrow_side, other_side, all_round: false, field: false, tail: None };
            let without = n.clone().without_melt_through();
            let d = draw(&n, Convention::AwsA2_4_2020);
            let fills: Vec<_> = d.items.iter().filter_map(|i| if let Item::Fill { region } = i { Some(region) } else { None }).collect();
            let [region] = fills[..] else { panic!("one filled mark: {fills:?}") };
            let [Seg2::Arc { center, radius, start, sweep }, Seg2::Line { a: from, b: to }] = region.outer.segs[..] else {
                panic!("a half round and its flat side: {region:?}")
            };
            // the sign starts at 3 text heights of 3.5
            assert!((center.x - (10.5 + width / 2.0)).abs() < 1e-9 && center.y.abs() < 1e-9, "{kind:?}: {center:?}");
            assert!((radius - 2.5).abs() < 1e-9 && (sweep - std::f64::consts::PI).abs() < 1e-9, "{kind:?}: {radius} {sweep}");
            let top = center.y + radius * (start + sweep / 2.0).det_sin();
            assert!((top - if below { -2.5 } else { 2.5 }).abs() < 1e-9, "away from the groove's side: {top}");
            assert!(from.y.abs() < 1e-9 && to.y.abs() < 1e-9 && ((to.x - from.x).abs() - 5.0).abs() < 1e-9, "{from:?} {to:?}");
            assert!(d.text.is_empty(), "no root reinforcement height is written");
            // a DXF keeps only the fill's outline: three lines across it, inside it with their
            // width (0.35), tell it from a backing run
            let inside = |p: Vec2| (p.x - center.x).det_hypot(p.y) + 0.175 < 2.5 && p.y.abs() > 0.175 && (p.y < 0.0) == below;
            assert_eq!(lines(&d).iter().filter(|(a, b)| inside(*a) && inside(*b)).count(), 3, "{kind:?}");
            for c in [a(IdentificationLine::Above), a(IdentificationLine::Below), Convention::Iso2553_2019B] {
                assert_eq!(draw(&n, c), draw(&without, c), "{kind:?} in {c:?}");
            }
        }
    }
    // on either side, only opposite a groove weld with no partial penetration depth
    for kind in EVERY_KIND {
        for size in [None, Some(Size::ButtPenetration(4.0))] {
            let weld = Some(WeldSide { size, ..plain(kind) });
            let groove = weld.as_ref().is_some_and(|s| s.kind.is_butt());
            for (arrow_side, other_side) in [(weld.clone(), melt.clone()), (melt.clone(), weld.clone())] {
                let n = Weld { arrow_side, other_side, all_round: false, field: false, tail: None };
                assert_eq!(n.validate().is_ok(), groove && size.is_none(), "{n:?}");
            }
        }
    }
    // (named here, not by the helper the check itself uses: a layer on a surface has no root)
    let n = Weld { arrow_side: Some(plain(Kind::Surfacing)), other_side: melt.clone(), all_round: false, field: false, tail: None };
    assert!(n.validate().is_err(), "{n:?}");
    for (arrow_side, other_side) in [(None, melt.clone()), (melt.clone(), None)] {
        let n = Weld { arrow_side, other_side, all_round: false, field: false, tail: Some("135".into()) };
        assert!(n.validate().is_err(), "alone: {n:?}");
    }
    // nor with a length of its own
    let long = melt.clone().map(|s| WeldSide { length_mm: Some(20.0), ..s });
    let n = Weld { arrow_side: Some(plain(Kind::SingleVButt)), other_side: long, all_round: false, field: false, tail: None };
    assert!(n.validate().is_err());
    // the groove's lengths are its own: the mark opposite has none and does not make them a chain
    let lengths = Intermittent { count: None, pitch_mm: 100.0 };
    let v = WeldSide { length_mm: Some(50.0), intermittent: Some(lengths), ..plain(Kind::SingleVButt) };
    let n = Weld { arrow_side: Some(v), other_side: melt, all_round: false, field: false, tail: None };
    assert_eq!(label(&draw(&n, Convention::AwsA2_4_2020), TextRole::Length(Side::Arrow)).text, "50-100");
    assert_eq!(n.text().unwrap(), "arrow: single-V butt, length=50 mm, intermittent pitch=100 mm; other: melt-through");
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
/// 2553:2019 5.8, Table 6 No. 5.1); AWS A2.4's form is not drawn, and a length is refused.
#[test]
fn spots_in_series_are_written_n_e() {
    for kind in [Kind::ResistanceSpot, Kind::Spot] {
        let side = WeldSide {
            kind,
            size: Some(Size::Nominal(6.0)),
            length_mm: None,
            intermittent: Some(Intermittent { count: Some(5), pitch_mm: 25.0 }),
            contour: None,
            gap_mm: None,
            angle_deg: None,
        };
        let n = Weld { arrow_side: Some(side), other_side: None, all_round: false, field: false, tail: None };
        let d = draw(&n, a(IdentificationLine::Below));
        assert_eq!(label(&d, TextRole::Length(Side::Arrow)).text, "5 (25)", "{kind:?}");
        assert!(n.draw(Convention::AwsA2_4_2020, Style::default(), number, metric).is_err());
        let mut long = n.clone();
        long.arrow_side.as_mut().unwrap().length_mm = Some(10.0);
        assert!(long.validate().is_err(), "{kind:?}");
    }
}

#[test]
fn unequal_legs_and_plain_sizes_are_written_per_convention() {
    let mut n = note();
    n.arrow_side.as_mut().unwrap().size = Some(Size::UnequalLegs { first_mm: 6.0, second_mm: 8.0 });
    assert_eq!(label(&draw(&n, Convention::Iso2553_2019B), TextRole::Size(Side::Arrow)).text, "z6\u{d7}8");
    assert_eq!(label(&draw(&n, Convention::AwsA2_4_2020), TextRole::Size(Side::Arrow)).text, "(6\u{d7}8)");
    assert!(n.text().unwrap().contains("second leg=8 mm"));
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
