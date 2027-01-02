use super::*;
use crate::symbol_drawing::Intermittent;
use solidcraft_geom::paper::Item;

const GOST: Convention = Convention::Gost2_312_72 { three_sides: false };

fn side(kind: Kind, size: Option<Size>) -> WeldSide {
    WeldSide { kind, size, groove_depth_mm: None, length_mm: None, intermittent: None, contour: None, gap_mm: None, angle_deg: None, fillet: None }
}

/// `side` laid in lengths of 50 at a pitch of 100.
fn in_lengths(side: WeldSide, staggered: bool) -> WeldSide {
    WeldSide { length_mm: Some(50.0), intermittent: Some(Intermittent { count: None, pitch_mm: 100.0, staggered }), ..side }
}

/// A note with `joint` at the head of its text.
fn note(joint: &str, arrow_side: Option<WeldSide>, other_side: Option<WeldSide>) -> Weld {
    Weld { arrow_side, other_side, all_round: false, field: false, tail: Some(joint.into()) }
}

fn number(v: f64) -> Result<(String, f64)> {
    Ok((v.to_string(), v))
}

/// 3.5 mm lettering, each letter 0.6 of that wide: 2.1 mm. The digits and the signs are 0.7 of it high, 2.45.
fn draw(note: &Weld) -> Drawing {
    note.draw(GOST, Style::default(), number, |text, height| text.chars().count() as f64 * height * 0.6).unwrap()
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

/// The text of `d` stands at these places, `(text, x, y)`, in this order.
fn assert_text(d: &Drawing, want: &[(&str, f64, f64)]) {
    let got: Vec<_> = d.text.iter().map(|t| (t.text.as_str(), t.baseline.x, t.baseline.y)).collect();
    let same = |(a, b): (&(&str, f64, f64), &(&str, f64, f64))| a.0 == b.0 && near(a.1, b.1) && near(a.2, b.2);
    assert!(got.len() == want.len() && got.iter().zip(want).all(same), "{got:?}, not {want:?}");
}

/// Each stroke as its corners (an arc as its centre, radius, start and sweep), in the order drawn.
fn strokes(d: &Drawing) -> Vec<Vec<f64>> {
    let path = |item: &Item| match item {
        Item::Stroke { path, pattern: None, .. } => path
            .iter()
            .flat_map(|seg| match seg {
                Seg2::Line { a, b } => vec![a.x, a.y, b.x, b.y],
                Seg2::Arc { center, radius, start, sweep } => vec![center.x, center.y, *radius, *start, *sweep],
                _ => panic!("only straight and round lines"),
            })
            .collect(),
        _ => panic!("GOST 2.312-72 2.1: thin solid lines alone"),
    };
    d.items.iter().map(path).collect()
}

fn assert_strokes(d: &Drawing, want: &[&[f64]]) {
    let got = strokes(d);
    let same = |(a, b): (&Vec<f64>, &&[f64])| a.len() == b.len() && a.iter().zip(*b).all(|(a, b)| near(*a, *b));
    assert!(got.len() == want.len() && got.iter().zip(want).all(same), "{got:?}, not {want:?}");
}

const PI: f64 = std::f64::consts::PI;
const TAU: f64 = std::f64::consts::TAU;

/// p. 7, the tee welded all round on both sides in staggered lengths: circle on the knee, the leg's sign with
/// its upright on the left, "Z" between length and pitch. The circle is 3.5 across (3 to 5 mm), the text
/// starts 0.875 past it, at 2.625, and stands 0.875 over the shelf; 22 letters end at 48.825, 0.42 on either side of a
/// sign; the sign is 2.45 wide, the "Z" 0.53 x 2.45 = 1.2985.
#[test]
fn a_staggered_fillet_all_round_stands_above_the_shelf() {
    let fillet = || Some(in_lengths(side(Kind::Fillet, Some(Size::Leg(6.0))), true));
    let n = Weld { all_round: true, ..note("ГОСТ 14806-80-Т3-РИНп", fillet(), fillet()) };
    let d = draw(&n);
    assert_text(&d, &[("ГОСТ 14806-80-Т3-РИНп-", 2.625, 0.875), ("6-", 52.115, 0.875), ("50", 56.315, 0.875), ("100", 62.6535, 0.875)]);
    let leg = [49.245, 0.875, 49.245, 3.325, 49.245, 3.325, 51.695, 0.875, 51.695, 0.875, 49.245, 0.875];
    let zed = [60.935, 3.325, 62.2335, 3.325, 62.2335, 3.325, 60.935, 0.875, 60.935, 0.875, 62.2335, 0.875];
    let end = 62.6535 + 6.3 + 0.875;
    assert_strokes(&d, &[&leg, &zed, &[0.0, 0.0, end, 0.0], &[0.0, 0.0, 1.75, 0.0, TAU]]);
    assert!(near(d.reference_length_mm, end), "{}", d.reference_length_mm);
}

/// 2.4 b and p. 8's lap: from the far side the text hangs under the shelf, its digits' tops 0.875 below it, so
/// their foot at -3.325; it is not turned over, nor is the leg's sign or the slanted stroke (2.1), which runs
/// 2.45 / tan 60 = 1.414508 along.
#[test]
fn a_weld_on_the_far_side_hangs_under_the_shelf() {
    let n = note("ГОСТ 14806-80-Н1", None, Some(in_lengths(side(Kind::Fillet, Some(Size::Leg(5.0))), false)));
    let d = draw(&n);
    // 17 letters from 0.875 end at 36.575
    assert_text(&d, &[("ГОСТ 14806-80-Н1-", 0.875, -3.325), ("5-", 39.865, -3.325), ("50", 44.065, -3.325), ("100", 50.519_508, -3.325)]);
    let leg = [36.995, -3.325, 36.995, -0.875, 36.995, -0.875, 39.445, -3.325, 39.445, -3.325, 36.995, -3.325];
    let chain = [48.685, -3.325, 50.099_508, -0.875];
    assert_strokes(&d, &[&leg, &chain, &[0.0, 0.0, 50.519_508 + 6.3 + 0.875, 0.0]]);
}

/// p. 6, the butt weld of one curved bevel with its back welded, both reinforcements taken off, made on site: one text,
/// its code for both sides; the circle on its bar above the shelf and turned over below it; on the knee an
/// upright 2.45 high with 0.67 of that back to the left. From the far side the text alone goes under the shelf.
#[test]
fn both_reinforcements_off_stand_on_both_sides_of_the_shelf_and_the_site_sign_on_the_knee() {
    let off = |kind| Some(WeldSide { contour: Some(Contour::Flush), ..side(kind, None) });
    // 16 letters from 0.875 end at 34.475; the signs start 1.75 on
    let bars = |y: f64| [36.225, y, 41.125, y];
    let circle = |y: f64| [38.675, y, 1.225, PI, TAU];
    let end = 42.0;
    let knee = [0.0, 0.0, 0.0, 2.45, 0.0, 2.45, -1.6415, 2.45];
    for (arrow, other, foot) in [(Kind::SingleJButt, Kind::BackingRun, 0.875), (Kind::BackingRun, Kind::SingleJButt, -3.325)] {
        let d = draw(&Weld { field: true, ..note("ГОСТ 5264-80-С13", off(arrow), off(other)) });
        assert_text(&d, &[("ГОСТ 5264-80-С13", 0.875, foot)]);
        assert_strokes(&d, &[&circle(2.1), &bars(0.875), &circle(-2.1), &bars(-0.875), &[0.0, 0.0, end, 0.0], &knee]);
    }
    // with both on the knee the site sign stands clear of the circle (2.2, Fig. 5): 1.75 + 2.45
    let d = draw(&Weld { field: true, all_round: true, ..note("ГОСТ 5264-80-С13", off(Kind::SingleJButt), None) });
    let (sign, bar) = ([40.425, 2.1, 1.225, PI, TAU], [37.975, 0.875, 42.875, 0.875]);
    let knee = [0.0, 0.0, 0.0, 4.2, 0.0, 4.2, -1.6415, 4.2];
    assert_strokes(&d, &[&sign, &bar, &[0.0, 0.0, 43.75, 0.0], &[0.0, 0.0, 1.75, 0.0, TAU], &knee]);
}

/// 2.1's table: worked smoothly into the parts, two bowls open upwards on a bar, turned over under the shelf.
#[test]
fn a_smooth_transition_is_two_bowls_on_a_bar() {
    let smooth = |on: bool| on.then(|| WeldSide { contour: Some(Contour::ToesBlended), ..side(Kind::SingleVButt, None) });
    // 5 letters from 0.875 end at 11.375; the bar runs from 13.125 over 2.4 x 2.45 = 5.88, its middle at 16.065
    for (arrow, up) in [(true, 1.0), (false, -1.0)] {
        let d = draw(&note("ГОСТ1", smooth(arrow), smooth(!arrow)));
        let bowls = [14.84, up * 2.1, 1.225, PI, up * PI, 17.29, up * 2.1, 1.225, PI, up * PI];
        assert_strokes(&d, &[&bowls, &[13.125, up * 0.875, 19.005, up * 0.875], &[0.0, 0.0, 19.88, 0.0]]);
    }
    // a face laid flat, convex or concave has no sign: only a reinforcement is taken off
    for (kind, contour) in [(Kind::Fillet, Contour::Flush), (Kind::Fillet, Contour::Convex), (Kind::SingleVButt, Contour::Concave)] {
        let n = note("ГОСТ1", Some(WeldSide { contour: Some(contour), ..side(kind, None) }), None);
        assert_strokes(&draw(&n), &[&[0.0, 0.0, 12.25, 0.0]]);
    }
}

/// p. 8, the lap weld round three sides: a bracket open to the left, as high as the digits, 1.75 behind the text and 2.4 x
/// 2.45 = 5.88 wide. It is not turned over under the shelf, and a weld all round has none.
#[test]
fn a_weld_round_three_sides_has_a_bracket_behind_its_text() {
    let open = Convention::Gost2_312_72 { three_sides: true };
    let on = |arrow: bool| note("ГОСТ1", arrow.then(|| side(Kind::SquareButt, None)), (!arrow).then(|| side(Kind::SquareButt, None)));
    let draw = |n: &Weld| n.draw(open, Style::default(), number, |text, height| text.chars().count() as f64 * height * 0.6).unwrap();
    // the text ends at 11.375
    for (arrow, foot) in [(true, 0.875), (false, -3.325)] {
        let bracket = [13.125, foot, 19.005, foot, 19.005, foot, 19.005, foot + 2.45, 19.005, foot + 2.45, 13.125, foot + 2.45];
        assert_strokes(&draw(&on(arrow)), &[&bracket, &[0.0, 0.0, 19.88, 0.0]]);
    }
    let round = Weld { all_round: true, ..on(true) };
    assert_eq!(draw(&round).items.len(), 2, "the shelf and the circle");
}

/// The examples of Annex 1 (pp. 6 to 8) that our welds have, in plain characters, and what Fig. 5 leaves out.
#[test]
fn the_text_has_the_parts_of_figure_5_in_its_order() {
    use Kind::*;
    let mm = |v| Some(Size::Nominal(v));
    let row = |kind, size, pitch_mm| WeldSide { intermittent: Some(Intermittent { count: Some(4), pitch_mm, staggered: false }), ..side(kind, size) };
    let leg = |v| side(Fillet, Some(Size::Leg(v)));
    for (joint, weld, want) in [
        ("ГОСТ 14806-80-Т3-РИНп", in_lengths(leg(6.0), false), "ГОСТ 14806-80-Т3-РИНп-◺6-50/100"),
        ("ГОСТ 14806-80-Н1-ПИП", leg(5.0), "ГОСТ 14806-80-Н1-ПИП-◺5"),
        ("ГОСТ 14776-79-Н1-Ф", side(Spot, mm(11.0)), "ГОСТ 14776-79-Н1-Ф-11"),
        ("ГОСТ 14776-79-Н1-ИП", row(Spot, mm(9.0), 100.0), "ГОСТ 14776-79-Н1-ИП-9/100"),
        ("ГОСТ 15878-79-Кт", side(ResistanceSpot, mm(5.0)), "ГОСТ 15878-79-Кт-5"),
        ("ГОСТ 15878-79-Кш", side(ResistanceSeam, mm(6.0)), "ГОСТ 15878-79-Кш-6"),
        ("ГОСТ 15878-79-Кш", in_lengths(side(ResistanceSeam, mm(6.0)), false), "ГОСТ 15878-79-Кш-6×50/100"),
        // the depth, a continuous weld's one length and every other size are the code's or the drawing's
        ("ГОСТ 5264-80-С13", WeldSide { length_mm: Some(80.0), ..side(SingleVButt, Some(Size::ButtPenetration(4.0))) }, "ГОСТ 5264-80-С13"),
        ("X-1", in_lengths(side(Edge, mm(4.0)), false), "X-1-50/100"),
        ("X-1", side(Fillet, None), "X-1"),
        ("X-1", side(Fillet, Some(Size::UnequalLegs { first_mm: 5.0, second_mm: 5.0 })), "X-1-◺5"),
    ] {
        assert_eq!(note(joint, Some(weld.clone()), None).shelf_text(GOST, number).as_deref(), Ok(want));
        assert_eq!(note(joint, None, Some(weld)).shelf_text(GOST, number).as_deref(), Ok(want), "the same from the far side");
    }
    // a standard that draws signs writes no text
    assert!(note("X-1", Some(leg(5.0)), None).shelf_text(Convention::Iso2553_2019B, number).is_err());
}

/// p. 6, the bevelled corner weld with a leg of 22: the leg of the fillet over a groove stands behind the code, whichever
/// side it lies on, and before the lengths (Fig. 5). Its flat face has no reinforcement to take off. Two that differ
/// have no form.
#[test]
fn a_fillet_over_a_groove_has_its_leg_behind_the_code_w51() {
    let bevel = |leg: Option<f64>| WeldSide { fillet: leg.map(Size::Leg), ..side(Kind::SingleBevelButt, None) };
    let of = |arrow, other| note("ГОСТ 15164-78-У2-ШЭ", arrow, other).shelf_text(GOST, number);
    for (arrow, other) in [(Some(bevel(Some(22.0))), None), (None, Some(bevel(Some(22.0)))), (Some(bevel(None)), Some(bevel(Some(22.0))))] {
        assert_eq!(of(arrow, other).as_deref(), Ok("ГОСТ 15164-78-У2-ШЭ-◺22"));
    }
    assert_eq!(of(Some(in_lengths(bevel(Some(22.0)), false)), None).as_deref(), Ok("ГОСТ 15164-78-У2-ШЭ-◺22-50/100"));
    assert!(of(Some(bevel(Some(22.0))), Some(bevel(Some(10.0)))).is_err());
    let flat = WeldSide { contour: Some(Contour::Flush), ..bevel(Some(22.0)) };
    assert_eq!(draw(&note("ГОСТ1", Some(flat), None)).items.len(), 2, "the leg's sign and the shelf");
}

/// What has no form is an error, never a shorter text or another weld's.
#[test]
fn a_weld_without_a_form_is_refused() {
    let leg = |v| Some(side(Kind::Fillet, Some(Size::Leg(v))));
    let legs = Some(side(Kind::Fillet, Some(Size::UnequalLegs { first_mm: 4.0, second_mm: 6.0 })));
    let nominal = |kind| Some(side(kind, Some(Size::Nominal(5.0))));
    for (arrow, other) in [
        (None, None),
        (nominal(Kind::Stud), None),
        // (round plugs in a row: no length)
        (Some(WeldSide { intermittent: Some(Intermittent { count: Some(3), pitch_mm: 50.0, staggered: false }), ..side(Kind::Plug, None) }), None),
        (nominal(Kind::Surfacing), None),
        (Some(side(Kind::BackingRun, None)), None),
        (legs, None),
        (Some(side(Kind::Fillet, Some(Size::Throat(4.0)))), None),
        (leg(4.0), leg(5.0)),
        (leg(4.0), Some(side(Kind::SingleVButt, None))),
        (leg(4.0), Some(in_lengths(side(Kind::Fillet, Some(Size::Leg(4.0))), false))),
        (Some(side(Kind::Spot, None)), None),
        (Some(side(Kind::ResistanceSeam, None)), None),
    ] {
        let n = note("ГОСТ 5264-80-Т1", arrow, other);
        assert!(n.draw(GOST, Style::default(), number, |_, _| 1.0).is_err() && n.shelf_text(GOST, number).is_err(), "{n:?}");
    }
    // nor is a note drawn that has no joint standard and code: a note shown has none until they are put in
    let shown = note("135/PA", leg(4.0), None).shown(GOST, 1.0);
    assert_eq!(shown.tail, None, "GOST 2.312-72 has no tail");
    assert!(shown.draw(GOST, Style::default(), number, |_, _| 1.0).is_err());
}
