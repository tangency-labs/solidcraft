use super::*;
use crate::symbol_drawing::{Drawing, IdentificationLine, Intermittent, RootSign, Side, Style, Text, TextRole};
use crate::symbol_standard::{IDENTIFICATION_GAP, STANDARDS};

/// Lettering 10 high, so that a millimetre is 12212's u, and its line widths are 1 and 0.7 (T1, p. 5).
const STYLE: Style = Style { height_mm: 10.0, width_mm: 1.0 };

fn side(kind: Kind, size: Option<Size>) -> WeldSide {
    WeldSide { kind, size, length_mm: None, intermittent: None, contour: None, gap_mm: None, angle_deg: None, fillet: None }
}

fn row(side: WeldSide, length_mm: Option<f64>, count: Option<u16>, pitch_mm: f64, staggered: bool) -> WeldSide {
    WeldSide { length_mm, intermittent: Some(Intermittent { count, pitch_mm, staggered }), ..side }
}

fn note(arrow_side: Option<WeldSide>, other_side: Option<WeldSide>) -> Weld {
    Weld { arrow_side, other_side, all_round: false, field: false, tail: None }
}

/// Each letter 0.6 of its height wide: 6 mm.
fn drawn_in(c: Convention, note: &Weld) -> Result<Drawing> {
    note.shown(c, 1.0).draw(c, STYLE, |v| Ok((v.to_string(), v)), |text, height| text.chars().count() as f64 * height * 0.6)
}

fn drawn(note: &Weld) -> Result<Drawing> {
    drawn_in(GB.convention, note)
}

fn arrow(side: WeldSide) -> Drawing {
    drawn(&note(Some(side), None)).unwrap()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-5
}

fn near(p: Vec2, x: f64, y: f64) -> bool {
    close(p.x, x) && close(p.y, y)
}

/// A piece of a sign: a straight line between two points, or an arc by its centre and its radius.
#[derive(Clone, Copy, Debug)]
enum Piece {
    L([f64; 4]),
    A([f64; 3]),
}
use Piece::{A, L};

fn is(seg: &Seg2, piece: Piece) -> bool {
    match (seg, piece) {
        (Seg2::Line { a, b }, L([x1, y1, x2, y2])) => (near(*a, x1, y1) && near(*b, x2, y2)) || (near(*a, x2, y2) && near(*b, x1, y1)),
        (Seg2::Arc { center, radius, .. }, A([x, y, r])) => near(*center, x, y) && close(*radius, r),
        _ => false,
    }
}

/// The lines as wide as the signs, piece by piece; those of the two reference lines are thinner.
fn signs(d: &Drawing) -> Vec<Seg2> {
    let strokes = d.items.iter().filter_map(|item| if let Item::Stroke { path, width_mm, .. } = item { Some((path, *width_mm)) } else { None });
    strokes.filter(|(_, width)| *width == STYLE.width_mm).flat_map(|(path, _)| path.clone()).collect()
}

/// `d` has these signs' lines and no other.
fn has(d: &Drawing, pieces: &[Piece], what: &str) {
    let drawn = signs(d);
    for piece in pieces {
        assert!(drawn.iter().any(|seg| is(seg, *piece)), "{what}: no {piece:?} in {drawn:?}");
    }
    assert_eq!(drawn.len(), pieces.len(), "{what}: {drawn:?}");
}

fn text(d: &Drawing, role: TextRole) -> &Text {
    d.text.iter().find(|t| t.role == role).unwrap()
}

fn said(d: &Drawing, role: TextRole) -> &str {
    d.text.iter().find(|t| t.role == role).map_or("", |t| t.text.as_str())
}

/// W51: a fillet over a bevel, each in GB/T's own size (12212 T2): the bevel 10 u high, then 0.6 x 9 = 5.4 clear, then the
/// fillet of 9, from 15.4 to 24.4 over the line, the bevel's upright running on into it and the leg K beside it. The face's
/// sign is the fillet's: a bar of 15 u, 4 u off the middle of its face, (40.5, 19.9), and turned with that: 4 x 0.7071 = 2.8284
/// out along both axes, then 7.5 x 0.7071 = 5.3033 either way.
#[test]
fn a_fillet_over_a_groove_is_drawn_in_the_standard_s_own_signs_w51() {
    let d = arrow(WeldSide { fillet: Some(Size::Leg(7.0)), contour: Some(Contour::Flush), ..side(Kind::SingleBevelButt, None) });
    let bevel = [L([36.0, 0.0, 36.0, 10.0]), L([36.0, 0.0, 46.0, 10.0]), L([36.0, 10.0, 36.0, 15.4])];
    let over = [L([36.0, 15.4, 36.0, 24.4]), L([36.0, 24.4, 45.0, 15.4]), L([36.0, 15.4, 45.0, 15.4])];
    let bar = L([38.025_126, 28.031_728, 48.631_728, 17.425_126]);
    has(&d, &[&bevel[..], &over[..], &[bar]].concat(), "a fillet over a bevel");
    let leg = text(&d, TextRole::Fillet(Side::Arrow));
    assert!(leg.text == "7" && near(leg.baseline, 20.0, 17.9), "{leg:?}");
}

/// The row has an answer of its own to every question the table has, the dashed line's, one for each sign and
/// one for each contour included: what reads the table never has to ask whether the standard is GB/T.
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
    } = GB;
    let Sizes { leg, throat, deep, unequal_legs, depth, hole } = sizes;
    let Lengths { count, counted_outside, centres, write, spots } = lengths;
    let Rules { smaller_leg_first, equal_legs_only, no_filling, needs_count, contour_past_angle, finishing, no_size, back_run, tacks, told, drawn } =
        rules;
    let Drawn {
        line_width,
        dashes,
        lines_to_centre,
        signs,
        contours,
        flag,
        zed,
        gap_outside,
        middles_in_line,
        lettered_backing,
        three_sides,
    } = drawn;

    assert_eq!((name, limits, layout), ("gb_t_324_2008", Family::Iso, Layout::Signs));
    assert_eq!((Convention::named(name), convention.standard().name), (Ok(convention), name));
    assert!(STANDARDS.iter().any(|standard| standard.name == name), "the lists offer it");
    // the dashed line: there, 3 u off and under the other one; the arrow side on that, over the line where it is alone
    assert_eq!((dashed, convention.identification(), arrow_side_above), (Some(0.3), Some(IdentificationLine::Below), true));
    assert!(dashed != Some(IDENTIFICATION_GAP), "not ISO's");
    assert_eq!((sign_scale, circle, toes_sign, tail_between), (1.0, 0.5, true, "/"));
    // the leg K and no throat; no letter, ISO's h and s least of all
    assert_eq!((leg, throat, deep, unequal_legs, depth, by_leg), ("", None, None, ["", ""], ["", ""], true));
    assert!(equal_legs_only && !smaller_leg_first && !edge_closed && counted_outside.is_empty());
    assert_eq!(hole, ["d", "c"]);
    assert_eq!((count, centres, needs_count, staggered), (true, false, false, Staggered::Zed));
    // 324 T A.4 No. 3 (p. 11) and 6 (p. 12); 12212 F10 (p. 3)
    let written = [write(Some("4"), "50", "30"), write(None, "50", "30"), spots.unwrap()("4", "30")];
    assert_eq!(written, ["4×50(30)", "50(30)", "4×(30)"]);
    assert_eq!(back_run, BackRun::Tail { after: "back run", before: None });
    assert!(finishing.is_empty() && tacks.is_none() && !contour_past_angle && told.is_some());
    assert!(no_filling && no_size == [Kind::Surfacing]);
    assert_eq!((line_width, dashes, zed, three_sides), (0.7, [9.0, 3.0], [1.2, 0.5, 1.0], Some([0.5, 1.2, 1.0])));
    assert!(lines_to_centre && gap_outside && middles_in_line && lettered_backing);
    // every sign: its own, with a size and lines, or an error that names what has none
    for &kind in Kind::SIGNS {
        if matches!(kind, Kind::Stud | Kind::Stake | Kind::MeltThrough) {
            assert!(sign(kind).is_err_and(|why| why.0.contains("GB/T 324 has no sign")) && sign_size(kind, 1.0).is_err(), "{kind:?}");
            continue;
        }
        assert_eq!(sign(kind), Ok(kind));
        let (w, h) = sign_size(kind, 1.0).unwrap();
        let mut items = Vec::new();
        signs(&mut items, kind, 0.0, 0.0, w, h, 0.1);
        assert!(w > 0.0 && h > 0.0 && !items.is_empty(), "{kind:?}");
    }
    let Contours { draw, room } = contours.unwrap();
    for contour in [Contour::Flush, Contour::Convex, Contour::Concave, Contour::ToesBlended] {
        let mut items = Vec::new();
        draw(&mut items, contour, Kind::Fillet, [0.0, 0.0, 0.9, 0.9], 1.0, 0.1);
        assert!(!items.is_empty() && room(contour) >= 0.4, "{contour:?}");
    }
    let mut items = Vec::new();
    flag(&mut items, 0.0, 0.0, 1.0, 0.1);
    assert_eq!(items.len(), 2, "a pole and a flag");
}

/// 12212 T6 No. 6 (p. 17): a concave fillet of 5 on the arrow side, 210 long, on three sides of the part.
/// "5" is 6 wide, so the sign stands at 30 + 6 = 36: a triangle of 9 (F12, p. 4). The bracket is at 5 to 17,
/// 10 high. The length stands at 36 + 10 + 10 = 56 and is 18 wide, so the lines end at 36 + 10 + 18 + 30 = 94.
/// The arc's centre is 4 + 7.5 = 11.5 off the middle of the face (40.5, 4.5), 8.131728 each way.
#[test]
fn a_fillet_with_its_leg_on_the_line_the_dashed_one_under_it_and_three_sides() {
    let c = GB.convention.of_weld("as_welded", true);
    let fillet = WeldSide { length_mm: Some(210.0), contour: Some(Contour::Concave), ..side(Kind::Fillet, Some(Size::Leg(5.0))) };
    let n = note(Some(fillet.clone()), None);
    let d = drawn_in(c, &n).unwrap();
    let triangle = [L([36.0, 0.0, 36.0, 9.0]), L([36.0, 9.0, 45.0, 0.0]), L([45.0, 0.0, 36.0, 0.0])];
    let bracket = [L([17.0, 0.0, 5.0, 0.0]), L([5.0, 0.0, 5.0, 10.0]), L([5.0, 10.0, 17.0, 10.0])];
    let concave = [A([48.631_728, 12.631_728, 7.5])];
    has(&d, &[&triangle[..], &bracket, &concave].concat(), "T6 No. 6");
    let (size, length) = (text(&d, TextRole::Size(Side::Arrow)), text(&d, TextRole::Length(Side::Arrow)));
    assert_eq!((size.text.as_str(), length.text.as_str()), ("5", "210"));
    assert!(near(size.baseline, 20.0, 2.5) && near(length.baseline, 56.0, 2.5), "{d:?}");
    // F12 (p. 4): both reference lines 0.7 wide, the dashed one 3 under the other, dashes of 9 with gaps of 3
    let line = |n: usize| match &d.items[n] {
        Item::Stroke { path, width_mm, pattern, .. } => (path[0], *width_mm, pattern.as_ref().map(|dashes| dashes.lengths_mm.clone())),
        _ => panic!("{d:?}"),
    };
    let ((solid, solid_width, none), (dashed, dashed_width, dashes)) = (line(0), line(1));
    assert!(is(&solid, L([0.0, 0.0, 94.0, 0.0])) && is(&dashed, L([0.0, -3.0, 94.0, -3.0])), "{d:?}");
    assert_eq!((solid_width, none, dashed_width, dashes), (0.7, None, 0.7, Some(vec![9.0, 3.0])));
    // on the other side alone the sign and the bracket hang on the dashed line, the upright still on the left
    let d = drawn_in(c, &note(None, Some(WeldSide { contour: None, ..fillet }))).unwrap();
    let under = [L([36.0, -3.0, 36.0, -12.0]), L([36.0, -12.0, 45.0, -3.0]), L([45.0, -3.0, 36.0, -3.0])];
    let bracket = [L([17.0, -3.0, 5.0, -3.0]), L([5.0, -3.0, 5.0, -13.0]), L([5.0, -13.0, 17.0, -13.0])];
    has(&d, &[under, bracket].concat(), "other side");
    // a weld all round is not one on three sides: the circle alone
    let round = drawn_in(c, &Weld { all_round: true, ..note(Some(side(Kind::SquareButt, None)), None) }).unwrap();
    has(&round, &[L([30.0, 0.0, 30.0, 10.0]), L([37.0, 0.0, 37.0, 10.0]), A([0.0, 0.0, 5.0])], "all round");
}

/// Each sign on the arrow side with no size, so 30 along: 12212 T2 (p. 6 to 9) and T4 (p. 13). The V's legs
/// stand at 60 degrees: 2 x 10 / 1.7320508 = 11.547005 wide, the Y's above its stem of 4 2 x 6 / 1.7320508 =
/// 6.928203. The edge weld's three lines have nothing on top (324 T1 No. 16, p. 2), whatever ISO's sign has.
#[test]
fn each_sign_has_the_proportions_of_its_page() {
    use Kind::*;
    for (kind, pieces) in [
        (SquareButt, vec![L([30.0, 0.0, 30.0, 10.0]), L([37.0, 0.0, 37.0, 10.0])]),
        (SingleVButt, vec![L([30.0, 10.0, 35.773_503, 0.0]), L([35.773_503, 0.0, 41.547_005, 10.0])]),
        (SingleBevelButt, vec![L([30.0, 10.0, 30.0, 0.0]), L([30.0, 0.0, 40.0, 10.0])]),
        (VBroadRootButt, vec![L([33.464_102, 0.0, 33.464_102, 4.0]), L([30.0, 10.0, 33.464_102, 4.0]), L([33.464_102, 4.0, 36.928_203, 10.0])]),
        (BevelBroadRootButt, vec![L([30.0, 0.0, 30.0, 10.0]), L([30.0, 4.0, 36.0, 10.0])]),
        (SingleUButt, vec![L([34.5, 0.0, 34.5, 3.0]), L([30.0, 10.0, 30.0, 7.5]), A([34.5, 7.5, 4.5]), L([39.0, 7.5, 39.0, 10.0])]),
        (SingleJButt, vec![L([30.0, 0.0, 30.0, 10.0]), A([30.0, 7.5, 4.5]), L([34.5, 7.5, 34.5, 10.0])]),
        (FlareVButt, vec![A([30.0, 1.5, 8.5]), L([38.5, 1.5, 38.5, 0.0]), L([41.5, 0.0, 41.5, 1.5]), A([50.0, 1.5, 8.5])]),
        (FlareBevelButt, vec![L([30.0, 0.0, 30.0, 10.0]), L([33.0, 0.0, 33.0, 1.5]), A([41.5, 1.5, 8.5])]),
        (Edge, vec![L([30.0, 0.0, 30.0, 10.0]), L([33.0, 0.0, 33.0, 10.0]), L([36.0, 0.0, 36.0, 10.0])]),
        (Plug, vec![L([30.0, 0.0, 30.0, 7.0]), L([30.0, 7.0, 42.0, 7.0]), L([42.0, 7.0, 42.0, 0.0])]),
        // on the line from this side, on its middle between the sheets
        (Spot, vec![A([36.5, 6.5, 6.5])]),
        (ResistanceSpot, vec![A([36.5, 0.0, 6.5])]),
        (Seam, vec![A([36.5, 6.5, 6.5]), L([26.5, 4.0, 46.5, 4.0]), L([26.5, 9.0, 46.5, 9.0])]),
        (ResistanceSeam, vec![A([36.5, 0.0, 6.5]), L([26.5, -2.5, 46.5, -2.5]), L([26.5, 2.5, 46.5, 2.5])]),
        (Surfacing, vec![A([36.5, 0.0, 6.5]), A([49.5, 0.0, 6.5])]),
    ] {
        has(&arrow(side(kind, None)), &pieces, kind.name());
    }
    // turned over under the line, not turned round: the uprights stay on the left (12212 T5 No. 3, 5 and 7, p. 14, 15)
    let d = drawn(&note(None, Some(side(SingleJButt, None)))).unwrap();
    has(&d, &[L([30.0, -3.0, 30.0, -13.0]), A([30.0, -10.5, 4.5]), L([34.5, -10.5, 34.5, -13.0])], "a J under the dashed line");
    // a double weld the same on both sides has no dashed line (324 5.3, F3 c, p. 5)
    let d = drawn(&note(Some(side(SingleBevelButt, None)), Some(side(SingleBevelButt, None)))).unwrap();
    has(&d, &[L([30.0, 10.0, 30.0, 0.0]), L([30.0, 0.0, 40.0, 10.0]), L([30.0, -10.0, 30.0, 0.0]), L([30.0, 0.0, 40.0, -10.0])], "K");
    assert_eq!(d.items.len(), 3, "one reference line and the two signs");
}

/// 324 T A.3 No. 1 (p. 9), 12212 T6 No. 4 (p. 16): a V with a back run, their middles in one line. The run's
/// arc, 8 in radius and 4.5 deep, is 2 x root(64 - 3.5 x 3.5) = 14.387495 wide and has its centre 3.5 behind
/// its line, at -3 + 3.5 = 0.5. The V stands (14.387495 - 11.547005) / 2 = 1.420245 further along.
#[test]
fn a_back_run_has_its_own_edge_and_stands_under_the_middle_of_the_groove() {
    let d = drawn(&note(Some(side(Kind::SingleVButt, None)), Some(side(Kind::BackingRun, None)))).unwrap();
    let v = [L([31.420_245, 10.0, 37.193_747, 0.0]), L([37.193_747, 0.0, 42.967_250, 10.0])];
    has(&d, &[&v[..], &[A([37.193_747, 0.5, 8.0]), L([30.0, -3.0, 44.387_495, -3.0])]].concat(), "V and back run");
    // 324 F3 d (p. 5): beside a fillet the square's left line is over the fillet's upright
    let d = drawn(&note(Some(side(Kind::SquareButt, None)), Some(side(Kind::Fillet, None)))).unwrap();
    let below = [L([30.0, -3.0, 30.0, -12.0]), L([30.0, -12.0, 39.0, -3.0]), L([39.0, -3.0, 30.0, -3.0])];
    has(&d, &[&[L([30.0, 0.0, 30.0, 10.0]), L([37.0, 0.0, 37.0, 10.0])][..], &below].concat(), "square and fillet");
}

/// 324 T3 No. 5 and 6 (p. 4), 12212 T3 No. 5 (p. 11): a backing strip's frame, 15 x 8 and open at the line, with
/// M for one that stays and MR for one taken away, as the weld says; without a letter there is no sign. The
/// letters are 6 high and 3.6 wide each, centred at (37.5, -3 - 4).
#[test]
fn a_backing_strip_has_its_letter_or_no_sign() {
    let mut weld = WeldSettings { weld_type: "butt".into(), symbol_standard: GB.name.into(), ..Default::default() };
    for (root, letters, x) in [("backing_permanent", "M", 35.7), ("backing_removable", "MR", 33.9)] {
        weld.root = root.into();
        let symbol = weld.symbol().unwrap();
        let d = drawn_in(weld.convention().unwrap(), &Weld { arrow_side: None, ..symbol.clone() }).unwrap();
        has(&d, &[L([30.0, -3.0, 30.0, -11.0]), L([30.0, -11.0, 45.0, -11.0]), L([45.0, -11.0, 45.0, -3.0])], root);
        let letter = text(&d, TextRole::Backing(Side::Other));
        assert!(letter.text == letters && near(letter.baseline, x, -9.1), "{letter:?}");
        assert!(weld.standard_told(&symbol, 1.0).is_empty());
    }
    let strip = note(Some(side(Kind::SingleVButt, None)), Some(side(Kind::BackingStrip, None)));
    weld.root = "as_welded".into();
    assert!(drawn_in(weld.convention().unwrap(), &strip).is_err());
    assert!(weld.standard_told(&strip, 1.0).join("|").contains("without M"));
}

/// The sizes and lengths as the documents write them: bare numbers, the spacing in brackets with no space.
#[test]
fn sizes_and_lengths_are_written_as_in_the_documents() {
    use Kind::*;
    let leg = side(Fillet, Some(Size::Leg(5.0)));
    // (part-filled: 324 has no form for how deep)
    let hole = |wide_mm, slot| Some(Size::Hole { wide_mm, slot, depth_mm: Some(9.0) });
    for (weld, left, right) in [
        // 12212 F10 (p. 3): 4 lengths of 50 with 30 between them, which is a pitch of 80
        (row(leg.clone(), Some(50.0), Some(4), 80.0, false), "5", "4×50(30)"),
        // F15 (p. 18), T7 No. 2 (p. 20): the count may be left out
        (row(leg, Some(50.0), None, 80.0, false), "5", "50(30)"),
        // a throat is given as its leg: 5 x 1.41421 = 7.07, to a tenth
        (side(Fillet, Some(Size::Throat(5.0))), "7.1", ""),
        // T6 No. 7 (p. 17): how thick the weld is in effect, S
        (side(SquareButt, Some(Size::ButtPenetration(5.0))), "5", ""),
        (side(VBroadRootButt, Some(Size::ButtPenetration(8.0))), "8", ""),
        // 324 T A.4 No. 5 to 7 (p. 11, 12): slots, spots and seams
        (row(side(Plug, hole(20.0, false)), None, Some(3), 30.0, false), "d20", "3×(30)"),
        (row(side(Plug, hole(12.0, true)), Some(20.0), Some(3), 50.0, false), "c12", "3×20(30)"),
        (WeldSide { length_mm: Some(20.0), ..side(Plug, hole(12.0, true)) }, "c12", "20"),
        (row(side(ResistanceSpot, Some(Size::Nominal(6.0))), None, Some(3), 30.0, false), "6", "3×(30)"),
        (row(side(Seam, Some(Size::Nominal(4.0))), Some(20.0), Some(3), 50.0, false), "4", "3×20(30)"),
        // what has no form is left off, and told
        (side(Plug, Some(Size::Nominal(3.0))), "", ""),
        (side(Surfacing, Some(Size::Nominal(2.0))), "", ""),
    ] {
        let d = arrow(weld.clone());
        assert_eq!((said(&d, TextRole::Size(Side::Arrow)), said(&d, TextRole::Length(Side::Arrow))), (left, right), "{weld:?}");
        assert!(!d.text.iter().any(|t| t.text == "9"), "{d:?}");
    }
}

/// 324 6.2 and F4 (p. 6, 7): the angle and the root gap stand outside the sign, in that order, the gap with its
/// letter b; nothing stands inside. The V's middle is at 35.773503. "60°" is 18 wide and "b2" 12, 5 apart: 35
/// together, from 18.273503 on; centred 7 over the sign, their baseline is 3.5 lower, at 13.5. A flat bar, 15
/// long, takes the 4 under them.
#[test]
fn the_root_gap_stands_outside_the_sign_beside_the_angle() {
    let v = WeldSide { gap_mm: Some(2.0), angle_deg: Some(60.0), ..side(Kind::SingleVButt, None) };
    for (contour, y) in [(None, 13.5), (Some(Contour::Flush), 17.5)] {
        let d = arrow(WeldSide { contour, ..v.clone() });
        let (angle, gap) = (text(&d, TextRole::Angle(Side::Arrow)), text(&d, TextRole::Gap(Side::Arrow)));
        assert_eq!((angle.text.as_str(), gap.text.as_str(), angle.height_mm, gap.height_mm), ("60°", "b2", 10.0, 10.0));
        assert!(near(angle.baseline, 18.273_503, y) && near(gap.baseline, 41.273_503, y), "{d:?}");
        assert_eq!(signs(&d).iter().any(|seg| is(seg, L([28.273_503, 14.0, 43.273_503, 14.0]))), contour.is_some());
    }
}

/// 12212 T3 No. 1 to 4 (p. 10, 11) over a square groove, whose middle is at 33.5 and top at 10: each 4 off it.
/// The arcs' radius is 7.5: one sunk has its centre at 14 + 7.5, one raised at 14 - 7.5 x 0.573576 = 9.698177.
/// The half rounds of 6.5 stand side by side, the stem ends 17 over their lowest points, at 31.
#[test]
fn the_contour_signs_have_their_radii_and_lengths() {
    let square = [L([30.0, 0.0, 30.0, 10.0]), L([37.0, 0.0, 37.0, 10.0])];
    for (contour, mark) in [
        (Contour::Flush, vec![L([26.0, 14.0, 41.0, 14.0])]),
        (Contour::Concave, vec![A([33.5, 21.5, 7.5])]),
        (Contour::Convex, vec![A([33.5, 9.698_177, 7.5])]),
        (Contour::ToesBlended, vec![A([27.0, 20.5, 6.5]), A([40.0, 20.5, 6.5]), L([33.5, 20.5, 33.5, 31.0])]),
    ] {
        let d = arrow(WeldSide { contour: Some(contour), ..side(Kind::SquareButt, None) });
        has(&d, &[&square[..], &mark[..]].concat(), &format!("{contour:?}"));
        // a sunk arc hangs over the groove, a raised one stands on it: 110 degrees about its lowest or highest point
        let arc = signs(&d).into_iter().find_map(|seg| if let Seg2::Arc { start, sweep, .. } = seg { Some((start, sweep)) } else { None });
        match (contour, arc) {
            (Contour::Concave, Some((start, sweep))) => assert!(close(start, -2.530_727) && close(sweep, 1.919_862), "{start}, {sweep}"),
            (Contour::Convex, Some((start, sweep))) => assert!(close(start, 2.530_727) && close(sweep, -1.919_862), "{start}, {sweep}"),
            _ => {}
        }
    }
}

/// 12212 T3 No. 8 and 9 (p. 12): a circle 10 across which both lines run into, and a right-angled flag 10 high
/// and 15 long, its lower edge level and 10 over the line. Over the three-sided sign, which is 10 high, it
/// stands 5 higher.
#[test]
fn the_flag_is_right_angled_and_the_circle_has_the_lines_run_into_it() {
    let n = Weld { all_round: true, field: true, ..note(Some(side(Kind::Edge, None)), None) };
    let flag = |d: &Drawing| {
        let fills = d.items.iter().filter_map(|item| if let Item::Fill { region } = item { Some(region.outer.segs.clone()) } else { None });
        fills.collect::<Vec<_>>()
    };
    let d = drawn(&n).unwrap();
    assert!(signs(&d).iter().any(|seg| is(seg, A([0.0, 0.0, 5.0]))) && signs(&d).iter().any(|seg| is(seg, L([0.0, 5.0, 0.0, 20.0]))), "{d:?}");
    assert!(matches!(&d.items[0], Item::Stroke { path, .. } if is(&path[0], L([0.0, 0.0, d.reference_length_mm, 0.0]))));
    for (weld, c, foot) in [(&n, GB.convention, 10.0), (&Weld { all_round: false, ..n.clone() }, GB.convention.of_weld("", true), 15.0)] {
        let flags = flag(&drawn_in(c, weld).unwrap());
        assert_eq!(flags.len(), 1, "one flag");
        for piece in [L([0.0, foot + 10.0, 0.0, foot]), L([0.0, foot, 15.0, foot]), L([15.0, foot, 0.0, foot + 10.0])] {
            assert!(flags[0].iter().any(|seg| is(seg, piece)), "{piece:?}: {flags:?}");
        }
    }
}

/// 12212 T6 No. 8 (p. 17): fillets of 5 on both sides, 35 lengths of 50 with 30 between them, staggered. The sign
/// stands at 36, "35×50" at 56 and is 30 wide; the "Z" has its middle 6 on, at 92, and reaches 12 either way (25
/// outside its lines, T3 No. 11, p. 12), its arms 10 long and its slope from the top right; "(30)" stands 6 on.
#[test]
fn staggered_lengths_have_a_z_before_the_spacing() {
    let fillet = row(side(Kind::Fillet, Some(Size::Leg(5.0))), Some(50.0), Some(35), 80.0, true);
    let d = drawn(&note(Some(fillet.clone()), Some(fillet))).unwrap();
    for piece in [L([87.0, 12.0, 97.0, 12.0]), L([97.0, 12.0, 87.0, -12.0]), L([87.0, -12.0, 97.0, -12.0])] {
        assert!(signs(&d).iter().any(|seg| is(seg, piece)), "{piece:?}: {d:?}");
    }
    let above: Vec<_> = d.text.iter().filter(|t| t.role == TextRole::Length(Side::Arrow)).map(|t| (t.text.as_str(), t.baseline.x)).collect();
    assert!(matches!(above[..], [("35×50", a), ("(30)", b)] if close(a, 56.0) && close(b, 98.0)), "{above:?}");
}

/// What GB/T has no sign or no form for is told, drawn without what it lacks or not at all, and never as
/// another's sign; what it writes as asked is not told.
#[test]
fn what_gb_has_no_sign_for_is_told_and_not_made_up() {
    let weld = |weld_type: &str, size: &[(&str, f64)]| WeldSettings {
        weld_type: weld_type.into(),
        symbol_standard: GB.name.into(),
        size: size.iter().map(|(key, v)| ((*key).to_owned(), *v)).collect(),
        ..Default::default()
    };
    let told = |s: &WeldSettings| s.standard_told(&s.symbol().unwrap(), 1.0).join("|");
    let refused = |s: &WeldSettings| drawn(&s.symbol().unwrap()).is_err();
    let once = |told: &str, what: &str| told.contains(what) && !told.contains('|');

    let fillet = weld("fillet", &[("a", 5.0)]);
    assert!(told(&fillet).is_empty() && !refused(&fillet));
    assert!(once(&fillet.standard_told(&fillet.symbol().unwrap(), 25.4).join("|"), "inches"));
    let stud = weld("stud", &[("d", 8.0)]);
    assert!(once(&told(&stud), "stud") && refused(&stud));
    let seam = weld("seam", &[("w", 6.0)]);
    let stake = seam.symbol().unwrap().as_stake(Some(4.0), 1.0);
    assert!(once(&seam.standard_told(&stake, 1.0).join("|"), "stake") && drawn(&stake).is_err());
    let legs = weld("fillet", &[("z1", 4.0), ("z2", 8.0)]);
    assert!(once(&told(&legs), "different legs") && refused(&legs));
    // two legs that are the same are one leg
    let alike = side(Kind::Fillet, Some(Size::UnequalLegs { first_mm: 6.0, second_mm: 6.0 }));
    assert_eq!(said(&arrow(alike), TextRole::Size(Side::Arrow)), "6");
    // drawn, without what has no form
    let deep = weld("fillet", &[("a", 5.0), ("s", 8.0)]);
    assert!(once(&told(&deep), "penetration") && !refused(&deep));
    let plug = weld("plug", &[("s", 3.0)]);
    assert!(once(&told(&plug), "filled to") && !refused(&plug));
    // 324 T A.4 No. 5 (p. 11): one slot of 22 x 50, as it is read from the parts, has its l; slots of different
    // lengths have none to write
    let slot = |long| weld("plug", &[]).symbol().unwrap().with_hole(Some((22.0, true, long)), 1.0);
    let d = drawn(&slot(Some(50.0))).unwrap();
    assert_eq!((said(&d, TextRole::Size(Side::Arrow)), said(&d, TextRole::Length(Side::Arrow))), ("c22", "50"));
    let of_slot = |long| weld("plug", &[]).standard_told(&slot(long), 1.0).join("|");
    assert_eq!(of_slot(Some(50.0)), "");
    assert!(once(&of_slot(None), "length of each slot"));
    // a root reinforcement of 1.5: the groove's sign alone, the same as with no height asked
    let groove = WeldSettings { root: "melt_through".into(), ..weld("butt", &[]) };
    let high = WeldSettings { root_height: Some(1.5), ..groove.clone() };
    assert_eq!((told(&groove), high.symbol()), (String::new(), groove.symbol()));
    assert!(once(&told(&high), "root reinforcement") && !refused(&high));
    let by_hand = note(Some(side(Kind::SingleVButt, None)), Some(side(Kind::MeltThrough, None)));
    assert!(once(&groove.standard_told(&by_hand, 1.0).join("|"), "no symbol") && drawn(&by_hand).is_err());
    // what lies in the root has no sign here either: drawn as without
    let v = note(Some(side(Kind::SingleVButt, None)), None);
    for root in [RootSign::Spacer, RootSign::Insert] {
        let with = v.draw_with_root(Some(root), GB.convention, STYLE, &[], |v| Ok((v.to_string(), v)), |_, h| h).unwrap();
        assert_eq!(signs(&with).len(), signs(&drawn(&v).unwrap()).len(), "{root:?}");
    }
    let layer = weld("surfacing", &[("t", 2.0)]);
    assert!(once(&told(&layer), "surfacing layer") && !refused(&layer));
    let tack = weld("tack", &[("l", 5.0), ("e", 40.0)]);
    assert!(once(&told(&tack), "tack") && !refused(&tack));
    let shut = weld("plug", &[("h", 1.0)]);
    assert!(once(&shut.standard_told(&shut.symbol().unwrap().as_hole_shut(), 1.0).join("|"), "welded shut"));
}

/// A weld on three sides is one in GB/T alone, along a joint and not round it; in a standard without the sign it is
/// told, and the weld keeps it.
#[test]
fn three_sides_is_a_mark_of_the_weld_that_only_gb_has_a_sign_for() {
    let weld = WeldSettings { three_sides: true, symbol_standard: GB.name.into(), ..Default::default() };
    let on = |s: &WeldSettings| s.convention().unwrap().on_three_sides();
    assert!(on(&weld) && weld.standard_told(&weld.symbol().unwrap(), 1.0).is_empty());
    assert!(!on(&WeldSettings { all_around: true, ..weld.clone() }));
    assert!(!on(&WeldSettings { weld_type: "spot".into(), size: [("d".to_owned(), 5.0)].into(), ..weld.clone() }));
    for standard in STANDARDS.iter().filter(|standard| standard.rules.drawn.three_sides.is_none()) {
        let other = WeldSettings { symbol_standard: standard.name.into(), ..weld.clone() };
        assert!(!on(&other) && other.validate().is_ok());
        let told = other.standard_told(&other.symbol().unwrap(), 1.0);
        assert!(other.standard_tells() && told.iter().any(|told| told.contains("three sides")), "{}: {told:?}", standard.name);
    }
}
