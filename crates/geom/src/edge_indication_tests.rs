use crate::Vec2Geom;

use super::*;
use crate::paper::{Group, ObjectKind, Scene};

fn one(sign: Sign, size_mm: f64) -> Indication {
    Indication { limits: Limits::One { sign, size_mm }, direction: None, all_round: false }
}

fn two(upper_mm: f64, lower_mm: f64) -> Indication {
    Indication { limits: Limits::Two { upper_mm, lower_mm }, direction: None, all_round: false }
}

fn plain(mm: f64) -> Result<(String, f64)> {
    Ok((mm.to_string(), mm))
}

/// Six tenths of the height for each character.
fn even(text: &str, height: f64) -> f64 {
    0.6 * height * text.chars().count() as f64
}

fn drawn(indication: &Indication, h: f64, target: Option<Vec2>) -> Symbol {
    indication.draw(h, target, plain, even).unwrap()
}

/// The straight parts of the symbol's strokes, as their ends.
fn lines(symbol: &Symbol) -> Vec<(Vec2, Vec2)> {
    let paths = symbol.items.iter().flat_map(|item| match item {
        Item::Stroke { path, .. } => path.clone(),
        _ => Vec::new(),
    });
    paths
        .filter_map(|seg| match seg {
            Seg2::Line { a, b } => Some((a, b)),
            _ => None,
        })
        .collect()
}

#[test]
fn limits_say_which_range_they_allow_and_are_written_with_real_signs() {
    for (indication, range, texts, words) in [
        (one(Sign::Plus, 0.3), [0.0, 0.3], vec!["+0.3"], "ISO 13715; 0 to +0.3 mm; burr or passing allowed"),
        (one(Sign::Minus, 0.5), [-0.5, 0.0], vec!["\u{2212}0.5"], "ISO 13715; \u{2212}0.5 to 0 mm; undercut required"),
        (one(Sign::Either, 0.1), [-0.1, 0.1], vec!["±0.1"], "ISO 13715; \u{2212}0.1 to +0.1 mm; burr, passing or undercut allowed"),
        (two(1.0, 0.5), [0.5, 1.0], vec!["+0.5", "+1"], "ISO 13715; +0.5 to +1 mm; burr or passing allowed"),
        (two(0.2, -0.5), [-0.5, 0.2], vec!["\u{2212}0.5", "+0.2"], "ISO 13715; \u{2212}0.5 to +0.2 mm; burr, passing or undercut allowed"),
        (two(-1.0, -2.5), [-2.5, -1.0], vec!["\u{2212}2.5", "\u{2212}1"], "ISO 13715; \u{2212}2.5 to \u{2212}1 mm; undercut required"),
    ] {
        assert_eq!(indication.range_mm(), range, "{indication:?}");
        assert_eq!(indication.text().unwrap(), words);
        let written: Vec<String> = drawn(&indication, 3.5, None).texts.into_iter().map(|t| t.text).collect();
        assert_eq!(written, texts, "the lower limit first");
    }
    let everywhere = Indication { direction: Some(Direction::Vertical), all_round: true, ..one(Sign::Plus, 0.3) };
    assert_eq!(everywhere.text().unwrap(), "ISO 13715; 0 to +0.3 mm; burr or passing allowed; vertical on paper; all round");
}

#[test]
fn limits_that_say_nothing_or_the_wrong_way_round_are_refused() {
    let refused = [0.0, -0.3, f64::NAN, f64::INFINITY, 1000.1].map(|size| one(Sign::Plus, size));
    let paired = [(0.2, 0.5), (0.2, 0.2), (-0.5, -0.2), (0.3, 0.0), (0.0, -0.3), (f64::NAN, 0.1), (0.1, f64::NEG_INFINITY)].map(|(u, l)| two(u, l));
    for indication in refused.into_iter().chain(paired) {
        assert!(indication.validate().is_err(), "{indication:?}");
        assert!(indication.text().is_err());
        assert!(indication.draw(3.5, None, plain, even).is_err());
    }
}

#[test]
fn a_limit_the_drawing_cannot_write_apart_is_refused() {
    let one_decimal = |mm: f64| Ok((format!("{mm:.1}"), (mm * 10.0).round() / 10.0));
    let write = |indication: Indication| indication.draw(3.5, None, one_decimal, even);
    assert_eq!(write(one(Sign::Plus, 0.04)).unwrap_err(), Invalid(ROUNDS_TO_ZERO));
    assert_eq!(write(two(0.52, 0.48)).unwrap_err(), Invalid(ROUND_TO_SAME));
    assert!(write(two(0.5, -0.5)).is_ok(), "the same size either way is two limits");
}

#[test]
fn hostile_measures_and_heights_are_refused() {
    for width in [0.0, -1.0, f64::NAN, f64::INFINITY, 1000.1] {
        assert!(one(Sign::Plus, 0.3).draw(3.5, None, plain, |_, _| width).is_err(), "{width}");
    }
    for height in [0.0, 0.9, 20.1, f64::NAN, f64::INFINITY] {
        assert!(one(Sign::Plus, 0.3).draw(height, None, plain, even).is_err(), "{height}");
    }
    for text in ["", " ", &"9".repeat(200)] {
        assert!(one(Sign::Plus, 0.3).draw(3.5, None, |mm| Ok((text.to_owned(), mm)), even).is_err());
    }
}

/// The standard's sizes for its lettering heights (3.5, 5, 7, 10 and 14 mm: legs 5, 7, 10, 14 and
/// 20 mm over the outside, lines a tenth of the lettering), within the rounding of its table.
#[test]
fn the_symbol_has_the_standards_sizes() {
    for (h, outside) in [(3.5, 5.0), (5.0, 7.0), (7.0, 10.0), (10.0, 14.0), (14.0, 20.0)] {
        let symbol = drawn(&one(Sign::Plus, 0.3), h, None);
        assert!((symbol.width_mm - h / 10.0).abs() < 1e-12);
        let [upright, lower, reference] = lines(&symbol)[..] else { panic!("three lines") };
        assert_eq!((upright.1, lower.0), (Vec2::ZERO, Vec2::ZERO), "the legs meet at the origin");
        for reach in [upright.0.y, lower.1.x] {
            // Its table rounds by up to one part in a hundred.
            assert!((reach + symbol.width_mm / 2.0 - outside).abs() <= 0.011 * outside, "{h}: {reach}");
        }
        assert_eq!((upright.0.x, lower.1.y), (0.0, 0.0), "a right angle");
        assert_eq!(reference.0.y, reference.1.y);
        assert!((-reference.0.y - 0.3 * h).abs() < 1e-12, "two line widths clear under the lower leg");
        assert_eq!(symbol.leader_start, reference.0);
    }
}

/// Without a direction the limits stand in the angle; along the paper past the lower leg; up and
/// down it over the upright one. The upper limit is always over the lower.
#[test]
fn the_direction_moves_the_limits_out_of_the_angle() {
    let place = |direction| {
        let texts = drawn(&Indication { direction, ..two(1.0, 0.5) }, 5.0, None).texts;
        assert!(texts[1].baseline_mm.y - texts[0].baseline_mm.y > 5.0 && texts[1].baseline_mm.x == texts[0].baseline_mm.x);
        texts[0].baseline_mm
    };
    let leg = 5.0 * SQRT_2;
    let inside = place(None);
    assert!(inside.x > 0.0 && inside.x < leg && inside.y > 0.0, "{inside:?}");
    let beside = place(Some(Direction::Horizontal));
    assert!(beside.x > leg && beside.y < 0.0 && beside.y + 5.0 > 0.0, "{beside:?}");
    let above = place(Some(Direction::Vertical));
    assert!(above.y > leg && above.x < 0.0 && above.x + even("+0.5", 5.0) > 0.0, "{above:?}");
    assert_eq!(Direction::Horizontal.quarter_turned(), Direction::Vertical);
    assert_eq!(Direction::Vertical.quarter_turned(), Direction::Horizontal);
}

#[test]
fn the_leader_leaves_on_the_side_of_what_it_points_at_and_clears_the_limits() {
    for direction in [None, Some(Direction::Horizontal), Some(Direction::Vertical)] {
        let indication = Indication { direction, all_round: true, ..one(Sign::Plus, 0.25) };
        for target in [None, Some(Vec2::new(-30.0, 4.0)), Some(Vec2::new(4.0, -20.0))] {
            let symbol = drawn(&indication, 3.5, target);
            assert!(symbol.leader_start.x < 0.0, "{direction:?} {target:?}");
        }
        let symbol = drawn(&indication, 3.5, Some(Vec2::new(60.0, 4.0)));
        let text = &symbol.texts[0];
        assert!(symbol.leader_start.x >= text.baseline_mm.x + even(&text.text, 3.5) - 1e-9, "{direction:?}: past the limits");
        assert!(text.baseline_mm.y >= symbol.leader_start.y + 0.25 * 3.5 - 1e-9, "{direction:?}: over the line");
        let circle = symbol.items.iter().find_map(|item| match item {
            Item::Stroke { path, closed: true, .. } => match path[..] {
                [Seg2::Arc { center, radius, .. }] => Some((center, radius)),
                _ => None,
            },
            _ => None,
        });
        let (centre, radius) = circle.unwrap();
        assert_eq!(centre, symbol.leader_start, "the all-round circle is where the leader meets the line");
        let end = text.baseline_mm.x + even(&text.text, 3.5);
        assert!(centre.x - radius - symbol.width_mm / 2.0 > end, "{direction:?}: the circle clears the limits");
    }
}

#[test]
fn every_symbol_is_a_valid_paper_group_and_grows_with_its_lettering() {
    for direction in [None, Some(Direction::Horizontal), Some(Direction::Vertical)] {
        for all_round in [false, true] {
            let indication = Indication { direction, all_round, ..two(0.2, -0.5) };
            let (small, large) = (drawn(&indication, 5.0, None), drawn(&indication, 10.0, None));
            assert_eq!(small.items.len(), if all_round { 3 } else { 2 });
            let ends = |symbol: &Symbol| lines(symbol).into_iter().flat_map(|(a, b)| [a, b]).collect::<Vec<_>>();
            for (a, b) in ends(&small).into_iter().zip(ends(&large)) {
                assert!((b - a * 2.0).length() < 1e-9);
            }
            let group = Group { object: 1, kind: ObjectKind::EdgeIndication, items: small.items };
            assert!(Scene::new(Vec2::new(210.0, 297.0), vec![group]).validate().is_ok());
        }
    }
}

/// The saved form: a fixed set of names, and nothing it doesn't know.
#[test]
fn it_is_saved_by_name_and_refuses_unknown_fields() {
    let indication = Indication { direction: Some(Direction::Horizontal), all_round: true, ..one(Sign::Minus, 0.5) };
    let json = serde_json::to_value(indication).unwrap();
    assert_eq!(json, serde_json::json!({"limits": {"one": {"sign": "minus", "size_mm": 0.5}}, "direction": "horizontal", "all_round": true}));
    assert_eq!(serde_json::from_value::<Indication>(json).unwrap(), indication);
    let json = serde_json::to_value(two(1.0, 0.5)).unwrap();
    assert_eq!(json, serde_json::json!({"limits": {"two": {"upper_mm": 1.0, "lower_mm": 0.5}}}));
    for bad in [
        serde_json::json!({"limits": {"one": {"sign": "+", "size_mm": 0.5}}}),
        serde_json::json!({"limits": {"one": {"sign": "plus", "size_mm": 0.5, "upper_mm": 1.0}}}),
        serde_json::json!({"limits": {"one": {"sign": "plus", "size_mm": 0.5}}, "standard": "other"}),
        serde_json::json!({"limits": {}}),
    ] {
        assert!(serde_json::from_value::<Indication>(bad.clone()).is_err(), "{bad}");
    }
}
