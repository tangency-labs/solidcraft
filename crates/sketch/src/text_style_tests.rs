//! Text styles: alignment along and up or down, letter and line spacing, a made-up italic and bold, and
//! text that follows a curve of its sketch; and text measured (`TextMetrics`) by the rule that draws it.

use cad_geom::det::DetMath;
use cad_values::Vec2;

use super::*;
use crate::{CurveKind, Sketch, font_data};

fn v(x: f64, y: f64) -> Vec2 {
    Vec2::new(x, y)
}

/// Every end and control point of the outlines.
fn points(g: &[LinkGeom]) -> Vec<Vec2> {
    g.iter()
        .flat_map(|x| match x {
            LinkGeom::Line(a, b) => vec![*a, *b],
            LinkGeom::Conic { a, apex, b, .. } => vec![*a, *apex, *b],
            LinkGeom::Spline { pts, .. } => pts.clone(),
            _ => vec![],
        })
        .collect()
}

/// The box around the outlines' end points: (min, max).
fn extent(g: &[LinkGeom]) -> (Vec2, Vec2) {
    let pts: Vec<Vec2> = g
        .iter()
        .flat_map(|x| match x {
            LinkGeom::Line(a, b) | LinkGeom::Conic { a, b, .. } => vec![*a, *b],
            _ => vec![],
        })
        .collect();
    let lo = pts.iter().fold(v(f64::MAX, f64::MAX), |m, p| v(m.x.min(p.x), m.y.min(p.y)));
    let hi = pts.iter().fold(v(f64::MIN, f64::MIN), |m, p| v(m.x.max(p.x), m.y.max(p.y)));
    (lo, hi)
}

fn styled(text: &str, style: &TextStyle, path: Option<&[Vec2]>) -> Vec<LinkGeom> {
    text_geometry_styled(None, text, Vec2::ZERO, 10.0, 0.0, style, path).unwrap()
}

#[test]
fn the_plain_style_is_the_text_as_before() {
    assert!(TextStyle::default().is_plain());
    assert_eq!(styled("Ab\nC", &TextStyle::default(), None), text_geometry("Ab\nC", Vec2::ZERO, 10.0, 0.0).unwrap());
}

#[test]
fn lines_align_left_center_or_right_on_the_anchor() {
    let left = extent(&styled("HH", &TextStyle::default(), None));
    let width = left.1.x - left.0.x;
    let center = extent(&styled("HH", &TextStyle { align: TextAlign::Center, ..TextStyle::default() }, None));
    let right = extent(&styled("HH", &TextStyle { align: TextAlign::Right, ..TextStyle::default() }, None));
    // H has the same side bearing both sides: centred, the ink is about the anchor; right, it ends left of it.
    assert!((center.0.x + center.1.x).abs() < 0.05, "{center:?}");
    assert!((right.1.x - right.0.x - width).abs() < 1e-9 && right.1.x < 0.0 && right.1.x > -2.0, "{right:?}");
    assert!((left.0.y - center.0.y).abs() < 1e-12, "alignment moves lines along, not up");
}

#[test]
fn the_block_of_lines_sits_on_its_baseline_top_middle_or_bottom() {
    let at = |text: &str, vertical_align: TextVerticalAlign| extent(&styled(text, &TextStyle { vertical_align, ..TextStyle::default() }, None));
    let near = |a: f64, b: f64| (a - b).abs() < 0.05;
    // An H stands on the baseline and reaches the capital height, 10 mm.
    let plain = at("H", TextVerticalAlign::Baseline);
    assert!(near(plain.0.y, 0.0) && near(plain.1.y, 10.0), "{plain:?}");
    let top = at("H", TextVerticalAlign::Top);
    assert!(near(top.1.y, 0.0) && near(top.0.y, -10.0), "the capitals hang from the anchor: {top:?}");
    // Two lines: the block runs from the first line's capital tops to the last line's baseline.
    let two = at("H\nH", TextVerticalAlign::Baseline);
    let middle = at("H\nH", TextVerticalAlign::Middle);
    assert!(near(middle.0.y + middle.1.y, 0.0), "centred on the anchor: {middle:?}");
    assert!(near(middle.1.y - middle.0.y, two.1.y - two.0.y), "the block keeps its size: {middle:?}");
    // Bottom leaves room for the tails of g, p and y: the last line's g reaches down to the anchor
    // (the font's descender is a little deeper than its g), and its H stands well above it.
    let tail = at("H\nHg", TextVerticalAlign::Bottom);
    assert!(tail.0.y > -1e-9 && tail.0.y < 0.3, "the tail ends at the anchor: {tail:?}");
    let bottom = at("H\nH", TextVerticalAlign::Bottom);
    assert!(bottom.0.y > 1.0 && bottom.0.y > tail.0.y, "the last line stands above the anchor: {bottom:?}");
    assert!(near(bottom.1.y - bottom.0.y, two.1.y - two.0.y), "the block keeps its size: {bottom:?}");
    assert!((plain.0.x - top.0.x).abs() < 1e-12, "vertical alignment moves lines up or down, not along");
    // On a path the lines move off the curve the same way: centred, an H straddles it.
    let line = [v(-20.0, 0.0), v(20.0, 0.0)];
    let on =
        extent(&styled("H", &TextStyle { path: Some("l".into()), vertical_align: TextVerticalAlign::Middle, ..TextStyle::default() }, Some(&line)));
    assert!(near(on.0.y, -5.0) && near(on.1.y, 5.0), "{on:?}");
}

#[test]
fn letter_spacing_adds_between_letters_and_line_spacing_scales_the_lines() {
    let plain = extent(&styled("HHH", &TextStyle::default(), None));
    let spaced = extent(&styled("HHH", &TextStyle { letter_spacing: 2.5, ..TextStyle::default() }, None));
    assert!(((spaced.1.x - spaced.0.x) - (plain.1.x - plain.0.x) - 5.0).abs() < 1e-9, "two gaps of 2.5 mm");
    let one = extent(&styled("H\nH", &TextStyle::default(), None));
    let double = extent(&styled("H\nH", &TextStyle { line_spacing: 2.0, ..TextStyle::default() }, None));
    // The second line's baseline: one line distance below the first, then two.
    let gap = -one.0.y;
    assert!((-double.0.y - 2.0 * gap).abs() < 1e-9, "{gap} {double:?}");
    for bad in [TextStyle { line_spacing: 0.0, ..TextStyle::default() }, TextStyle { letter_spacing: f64::NAN, ..TextStyle::default() }] {
        assert!(text_geometry_styled(None, "H", Vec2::ZERO, 10.0, 0.0, &bad, None).is_err());
    }
}

#[test]
fn italic_without_an_italic_face_slants() {
    // The built-in font has none: its I leans 12 degrees, its top moved right by the height times tan 12°.
    let upright = extent(&styled("I", &TextStyle::default(), None));
    let slanted = extent(&styled("I", &TextStyle { italic: true, ..TextStyle::default() }, None));
    assert!((slanted.1.x - upright.1.x - 10.0 * 12_f64.to_radians().det_tan()).abs() < 1e-6, "{upright:?} {slanted:?}");
    assert!((slanted.0.x - upright.0.x).abs() < 1e-9, "the baseline stays");
}

/// #5004: bold in a font without a bold face or a weight axis draws the letters heavier.
#[test]
fn bold_without_a_bold_face_draws_the_letters_heavier() {
    let (plain, bold) = (TextStyle::default(), TextStyle { bold: true, ..TextStyle::default() });
    // An I is one upright stroke: it gets a sixteenth of the capital height wider, starts where it did and is as high.
    let (thin, thick) = (extent(&styled("I", &plain, None)), extent(&styled("I", &bold, None)));
    assert!((thick.1.x - thin.1.x - 10.0 / 16.0).abs() < 1e-6, "{thin:?} {thick:?}");
    for (a, b) in [(thin.0.x, thick.0.x), (thin.0.y, thick.0.y), (thin.1.y, thick.1.y)] {
        assert!((a - b).abs() < 1e-6, "{thin:?} {thick:?}");
    }
    // Each letter moves the next one on by as much more, so the gaps between them stay.
    let (thin, thick) = (extent(&styled("IIII", &plain, None)), extent(&styled("IIII", &bold, None)));
    assert!((thick.1.x - thin.1.x - 4.0 * 10.0 / 16.0).abs() < 1e-6, "{thin:?} {thick:?}");
    // Slanted letters too, whose pointed corners go further out than their sides: two of them stand as far apart as in
    // the regular style, and capitals stay as high.
    for pair in ["AA", "VV", "WW", "vv", "XX"] {
        let gap = |style: &TextStyle| {
            let one = extent(&styled(&pair[..1], style, None));
            let two = extent(&styled(pair, style, None));
            // The second letter is the first one moved on.
            (two.1.x - one.1.x - (one.1.x - one.0.x), one.1.y - one.0.y)
        };
        let (thin, thick) = (gap(&plain), gap(&bold));
        assert!((thin.0 - thick.0).abs() < 1e-6, "{pair}: {thin:?} {thick:?}");
        assert!(pair == "vv" || (thin.1 - thick.1).abs() < 1e-6, "{pair}: {thin:?} {thick:?}");
        assert!(thick.0 > 0.0, "{pair}: {thick:?}");
    }
    // Every letter and digit stays the same letter: as many profiles and as many counters, and more of it.
    for ch in ('0'..='9').chain('A'..='Z').chain('a'..='z') {
        let count = |style: &TextStyle| {
            let source = LinkSource::Text {
                text: ch.into(),
                at: Vec2::ZERO,
                height: 10.0,
                angle: 0.0,
                font: None,
                color: None,
                style: style.clone(),
                exprs: Default::default(),
            };
            let mut sk = Sketch::new();
            sk.add_link(LinkKind::Text, source, &styled(&ch.to_string(), style, None)).unwrap();
            let profiles = crate::profiles::without_text_counters(&sk, crate::profiles::find_profiles(&sk));
            let holes: usize = profiles.iter().map(|p| p.region.holes.len()).sum();
            (profiles.len(), holes, profiles.iter().map(|p| p.area).sum::<f64>())
        };
        let (thin, thick) = (count(&plain), count(&bold));
        assert_eq!((thin.0, thin.1), (thick.0, thick.1), "{ch}");
        assert!(thick.2 > 1.15 * thin.2, "{ch}: {} {}", thin.2, thick.2);
    }
}

/// #8211: a variable font (one file for every weight, as most web fonts ship) has no bold face of
/// its own; Bold sets its weight axis to 700, so the strokes widen at the same height.
#[test]
fn bold_in_a_variable_font_sets_its_weight_axis() {
    let file = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../look/fonts/ibm-plex-sans/IBMPlexSans-Variable.ttf");
    let font = file.to_string_lossy().into_owned();
    let set = |style: &TextStyle| extent(&text_geometry_styled(Some(&font), "l", Vec2::ZERO, 10.0, 0.0, style, None).unwrap());
    let (plain, bold) = (set(&TextStyle::default()), set(&TextStyle { bold: true, ..TextStyle::default() }));
    let width = |(lo, hi): (Vec2, Vec2)| hi.x - lo.x;
    assert!(width(bold) > 1.25 * width(plain), "the stroke widens: {plain:?} {bold:?}");
    assert!((bold.1.y - plain.1.y).abs() < 0.05 * 10.0, "the same height: {plain:?} {bold:?}");
    let (data, slanted) = crate::font_data_styled(Some(&font), true, false).unwrap();
    assert_eq!((data.weight, slanted), (Some(700.0), false));
    assert!(!data.heavier);
}

/// A line with a right-to-left character is shaped; in a variable font set Bold it is shaped at the weight its outlines
/// are drawn at, so its letters keep the bold advances and stand where they stand in a line without that character.
#[test]
fn bold_in_a_variable_font_keeps_its_advances_in_a_shaped_line() {
    let file = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../look/fonts/ibm-plex-sans/IBMPlexSans-Variable.ttf");
    let font = file.to_string_lossy().into_owned();
    for bold in [false, true] {
        let style = TextStyle { bold, ..TextStyle::default() };
        let set = |text: &str| points(&text_geometry_styled(Some(&font), text, Vec2::ZERO, 10.0, 0.0, &style, None).unwrap());
        // The Hebrew alef (which the font lacks: its missing-glyph box) makes the line a shaped one.
        let (plain, shaped) = (set("HOH"), set("HOH\u{5d0}"));
        assert!(shaped.len() > plain.len(), "the alef is drawn too");
        let moved = plain.iter().zip(&shaped).map(|(p, q)| p.dist(*q)).fold(0.0, f64::max);
        assert!(moved < 1e-9, "bold {bold}: the letters before the alef moved by {moved} mm");
        let (data, _) = crate::font_data_styled(Some(&font), bold, false).unwrap();
        let m = TextMetrics::new(&data, &style).unwrap();
        let alef = m.line_width("\u{5d0}", 10.0).unwrap();
        assert!((m.line_width("HOH\u{5d0}", 10.0).unwrap() - m.line_width("HOH", 10.0).unwrap() - alef).abs() < 1e-9, "bold {bold}");
    }
}

#[test]
fn text_on_a_straight_path_stands_on_it_reading_left_to_right_whichever_way_it_was_drawn() {
    let plain = styled("Hi", &TextStyle::default(), None);
    let on = |path: &[Vec2], reverse: bool| styled("Hi", &TextStyle { path: Some("l".into()), reverse, ..TextStyle::default() }, Some(path));
    let same = |a: &[LinkGeom], b: &[LinkGeom]| points(a).iter().zip(points(b)).all(|(p, q)| p.dist(q) < 1e-9);
    // Along the x axis from the origin: the text as it is at the origin.
    assert!(same(&on(&[v(0.0, 0.0), v(100.0, 0.0)], false), &plain));
    // The same line drawn right to left still reads left to right, from its left end.
    assert!(same(&on(&[v(100.0, 0.0), v(0.0, 0.0)], false), &plain));
    // Reversed: right to left from the right end, upside down below the line.
    let (lo, hi) = extent(&on(&[v(0.0, 0.0), v(100.0, 0.0)], true));
    assert!(hi.y <= 1e-9 && lo.y < -5.0 && hi.x <= 100.0 + 1e-9 && lo.x > 80.0, "{lo:?} {hi:?}");
    // Centred on the path's middle, ended at its end.
    let c = extent(&styled(
        "HH",
        &TextStyle { path: Some("l".into()), align: TextAlign::Center, ..TextStyle::default() },
        Some(&[v(0.0, 0.0), v(100.0, 0.0)]),
    ));
    assert!(((c.0.x + c.1.x) / 2.0 - 50.0).abs() < 0.05, "{c:?}");
}

#[test]
fn text_on_a_circle_stands_outside_it_centred_on_top_and_inside_reversed() {
    let r = 30.0;
    let circle: Vec<Vec2> = (0..=360).map(|i| v(r * (i as f64).to_radians().det_cos(), r * (i as f64).to_radians().det_sin())).collect();
    let style = TextStyle { path: Some("c".into()), align: TextAlign::Center, ..TextStyle::default() };
    let outside = styled("TOP", &style, Some(&circle));
    // Every outline point is outside the circle (but for the O dipping below its baseline), and the text is about the top.
    assert!(points(&outside).iter().all(|p| p.len() >= r - 0.3), "outside");
    let (lo, hi) = extent(&outside);
    // (The ink is not quite symmetric: the P has a wide right side bearing.)
    assert!((lo.x + hi.x).abs() < 2.0 && lo.y > 0.0, "{lo:?} {hi:?}");
    let inside = styled("TOP", &TextStyle { reverse: true, ..style }, Some(&circle));
    assert!(points(&inside).iter().all(|p| p.len() <= r + 0.3), "inside");
}

#[test]
fn a_sketch_sets_its_text_on_one_of_its_curves() {
    let mut sk = Sketch::new();
    let a = sk.add_point(v(0.0, 0.0), None).unwrap();
    let b = sk.add_point(v(80.0, 0.0), None).unwrap();
    let line = sk.add_curve(CurveKind::Line { a, b }, None).unwrap();
    let id = sk.curves[line].id.clone();
    let source = |path: &str| LinkSource::Text {
        text: "Hi".into(),
        at: v(5.0, 5.0),
        height: 10.0,
        angle: 0.7,
        font: None,
        color: None,
        style: TextStyle { path: Some(path.into()), ..TextStyle::default() },
        exprs: Default::default(),
    };
    // On the line: `at` and the angle do not place it.
    let on = sk.text_source_geometry(&source(&id)).unwrap();
    assert_eq!(on, styled("Hi", &TextStyle { path: Some("x".into()), ..TextStyle::default() }, Some(&[v(0.0, 0.0), v(80.0, 0.0)])));
    let e = sk.text_source_geometry(&source("nope")).unwrap_err().to_string();
    assert!(e.contains("not a curve of this sketch"), "{e}");
    // A text cannot follow its own (or another text's) outline.
    let text = sk.add_link(LinkKind::Text, source(&id), &on).unwrap();
    let outline = sk.curves.iter().find(|c| c.link.as_deref() == Some(text.as_str())).unwrap().id.clone();
    let e = sk.text_source_geometry(&source(&outline)).unwrap_err().to_string();
    assert!(e.contains("outline of a text"), "{e}");
}

#[test]
fn a_style_is_saved_only_when_it_is_not_plain_and_reads_back() {
    let plain = LinkSource::Text {
        text: "A".into(),
        at: Vec2::ZERO,
        height: 5.0,
        angle: 0.0,
        font: None,
        color: None,
        style: TextStyle::default(),
        exprs: Default::default(),
    };
    let json = serde_json::to_value(&plain).unwrap();
    assert!(json.get("style").is_none(), "{json}");
    let styled = LinkSource::Text {
        text: "A".into(),
        at: Vec2::ZERO,
        height: 5.0,
        angle: 0.0,
        font: None,
        color: None,
        style: TextStyle {
            bold: true,
            italic: true,
            align: TextAlign::Right,
            vertical_align: TextVerticalAlign::Bottom,
            letter_spacing: -0.5,
            line_spacing: 1.5,
            width: 42.0,
            path: Some("l3".into()),
            reverse: true,
        },
        exprs: Default::default(),
    };
    let json = serde_json::to_value(&styled).unwrap();
    assert_eq!(json["style"]["align"], "right");
    assert_eq!(json["style"]["vertical_align"], "bottom");
    assert_eq!(serde_json::from_value::<LinkSource>(json).unwrap(), styled);
    // Saved without a style (before styles): plain.
    let mut old = serde_json::to_value(&plain).unwrap();
    old.as_object_mut().unwrap().remove("style");
    assert_eq!(serde_json::from_value::<LinkSource>(old).unwrap(), plain);
}

/// What pins an outline exactly: how many pieces it has, its first and last point, and the sum of all its points.
fn pin(g: &[LinkGeom]) -> (usize, Vec2, Vec2, Vec2) {
    let pts = points(g);
    let sum = pts.iter().fold(Vec2::ZERO, |s, p| s + *p);
    (g.len(), pts.first().copied().unwrap_or_default(), pts.last().copied().unwrap_or_default(), sum)
}

#[test]
fn the_outlines_of_styled_texts_stay_exactly_as_they_were() {
    // Pinned before `TextMetrics` took over the layout (#4813): curves and a descender; spacing, a blank line, a made-up
    // italic and an angle; a path; glyphs the font lacks (`?`, and U+FFFF, which its character map sends to `.notdef`);
    // line breaks at both ends.
    let arc: Vec<Vec2> = (0..=90).map(|i| v(40.0 * f64::from(i).to_radians().det_cos(), 40.0 * f64::from(i).to_radians().det_sin())).collect();
    let spaced = TextStyle { italic: true, align: TextAlign::Center, letter_spacing: 0.75, line_spacing: 1.5, ..TextStyle::default() };
    let on_arc = TextStyle { align: TextAlign::Right, path: Some("arc".into()), ..TextStyle::default() };
    let missing = TextStyle { align: TextAlign::Right, letter_spacing: -0.5, ..TextStyle::default() };
    let cases: [(&str, Vec2, f64, f64, &TextStyle, Option<&[Vec2]>); 5] = [
        ("Hg", v(5.0, -3.0), 10.0, 0.0, &TextStyle::default(), None),
        ("Ab\n\nC", v(1.0, 2.0), 7.0, 0.3, &spaced, None),
        ("Hi", Vec2::ZERO, 5.0, 0.0, &on_arc, Some(&arc)),
        ("x\u{5b57}y\u{ffff}", v(-2.0, 0.5), 4.0, -1.0, &missing, None),
        ("\nH\n", Vec2::ZERO, 3.5, 0.0, &TextStyle::default(), None),
    ];
    let pins: Vec<_> = cases
        .iter()
        .map(|(text, at, height, angle, style, path)| pin(&text_geometry_styled(None, text, *at, *height, *angle, style, *path).unwrap()))
        .collect();
    assert_eq!(
        pins,
        [
            (45, v(12.955997161107167, -3.0), v(21.330731014904188, 0.8396025550035482), v(2070.968772178849, 45.508161816891416)),
            (58, v(0.235951166654778, 1.7636519993743809), v(11.036554267036463, -25.010425523555526), v(777.6105726380807, -898.3264755185471)),
            (20, v(39.918286168688034, 2.884686538489657), v(39.984307910534746, 1.1283251324010486), v(1709.968158829435, 122.02595165962421)),
            (66, v(-7.205346806960301, 8.606847326667703), v(-0.7406630833657615, 5.5426375007981274), v(-709.3625374614094, 1175.3199400202661)),
            (12, v(2.784599006387509, -5.849893541518807), v(2.784599006387509, -5.849893541518807), v(44.11639460610361, -97.83108587650818)),
        ]
    );
}

#[test]
fn on_a_closed_curve_left_alignment_starts_at_the_top() {
    let r = 30.0;
    let circle: Vec<Vec2> = (0..=360).map(|i| v(r * (i as f64).to_radians().det_cos(), r * (i as f64).to_radians().det_sin())).collect();
    let (lo, hi) = extent(&styled("START", &TextStyle { path: Some("c".into()), ..TextStyle::default() }, Some(&circle)));
    // It runs clockwise from the top: to the right of it, coming down.
    assert!(lo.x > -1.0 && hi.x > 10.0 && hi.y > r, "{lo:?} {hi:?}");
}

/// The built-in font, Liberation Sans, as its own tables give it: 2048 units per em, a capital height of 1409 units,
/// ascender 1854, descender -434 and line gap 67 (2355 units from baseline to baseline); `0` and `?` advance 1139
/// units, `H` 1479, `A` and `V` 1366. At a capital height of 1409 mm a unit is a millimetre.
const CAP: f64 = 1409.0;

#[test]
fn text_is_measured_by_the_fonts_own_tables() {
    let font = font_data(None).unwrap();
    let m = TextMetrics::new(&font, &TextStyle::default()).unwrap();
    assert_eq!((m.scale(CAP).unwrap(), m.line_pitch(CAP).unwrap()), (1.0, 2355.0));
    assert_eq!((m.line_width("0", CAP).unwrap(), m.line_width("H0", CAP).unwrap()), (1139.0, 1479.0 + 1139.0));
    assert_eq!(m.line_width("", CAP).unwrap(), 0.0);
    // No kerning: the font's own pair for A and V (152 units closer) is not used, in measured or drawn text.
    assert_eq!(m.line_width("AV", CAP).unwrap(), 2.0 * 1366.0);
    // At 3.5 mm, a parts list's text: 5.850 mm between lines, 2.829 mm a digit.
    assert!((m.line_pitch(3.5).unwrap() - 5.850).abs() < 5e-4 && (m.line_width("0", 3.5).unwrap() - 2.829).abs() < 5e-4);
}

#[test]
fn letter_spacing_goes_between_letters_only_and_line_spacing_scales_the_pitch() {
    let font = font_data(None).unwrap();
    let spaced = TextMetrics::new(&font, &TextStyle { letter_spacing: 2.5, line_spacing: 1.5, ..TextStyle::default() }).unwrap();
    // One letter has no gap, three have two.
    assert_eq!(spaced.line_width("0", CAP).unwrap(), 1139.0);
    assert_eq!(spaced.line_width("000", CAP).unwrap(), 3.0 * 1139.0 + 2.0 * 2.5);
    assert_eq!(spaced.line_pitch(CAP).unwrap(), 1.5 * 2355.0);
    // Closer than the letters are wide, each starts left of the one before and the line measures less than nothing.
    let tight = TextMetrics::new(&font, &TextStyle { letter_spacing: -2000.0, ..TextStyle::default() }).unwrap();
    assert_eq!(tight.line_width("000", CAP).unwrap(), 3.0 * 1139.0 - 2.0 * 2000.0);
}

#[test]
fn the_characters_a_font_lacks_are_named_in_order_each_time() {
    let font = font_data(None).unwrap();
    let m = TextMetrics::new(&font, &TextStyle::default()).unwrap();
    // It has no 字, tab or emoji; its character map sends U+FFFF to its missing-glyph box.
    assert_eq!(m.missing("a\u{5b57}b\t\u{5b57}\u{ffff}\u{1f600}c"), ['\u{5b57}', '\t', '\u{5b57}', '\u{ffff}', '\u{1f600}']);
    assert!(m.missing("").is_empty() && m.missing("Hello, w\u{f6}rld \u{20ac} 0?").is_empty());
    // Only characters it lacks: each is set, drawn and measured as `?`, which is why they are named.
    assert_eq!(m.line_width("\u{5b57}\u{5b57}", CAP).unwrap(), 2.0 * 1139.0);
    assert_eq!(styled("\u{5b57}", &TextStyle::default(), None), styled("?", &TextStyle::default(), None));
    // The box is drawn and measured as it is (1536 units), as before.
    assert_eq!(m.line_width("\u{ffff}", CAP).unwrap(), 1536.0);
}

#[test]
fn a_line_too_long_to_draw_is_still_measured() {
    // A hundred times the characters a text may have, in one pass.
    let font = font_data(None).unwrap();
    let m = TextMetrics::new(&font, &TextStyle::default()).unwrap();
    let long = "0".repeat(100 * MAX_TEXT_CHARS);
    assert!(matches!(text_geometry(&long, Vec2::ZERO, 1.0, 0.0), Err(SketchError::TooLarge)));
    assert_eq!(m.line_width(&long, CAP).unwrap(), 100_000.0 * 1139.0);
    assert!(m.missing(&long).is_empty());
}

#[test]
fn line_breaks_at_the_ends_are_empty_lines() {
    let font = font_data(None).unwrap();
    let m = TextMetrics::new(&font, &TextStyle::default()).unwrap();
    // Three lines: the H stands on the second baseline, one measured pitch below the first.
    assert_eq!(extent(&styled("\nH\n", &TextStyle::default(), None)).0.y, -m.line_pitch(10.0).unwrap());
    assert!(styled("\n", &TextStyle::default(), None).is_empty());
}

#[test]
fn sizes_and_spacings_a_text_refuses_are_refused_by_its_measure() {
    let font = font_data(None).unwrap();
    let m = TextMetrics::new(&font, &TextStyle::default()).unwrap();
    // A capital height above a micrometre and below a kilometre.
    for h in [0.0, -1.0, 1e-6, 1e6, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(m.scale(h).is_err() && m.line_pitch(h).is_err() && m.line_width("H", h).is_err(), "{h}");
        assert!(text_geometry("H", Vec2::ZERO, h, 0.0).is_err(), "{h}");
    }
    for h in [2e-6, 999_999.0] {
        let width = m.line_width(&"W".repeat(MAX_TEXT_CHARS), h).unwrap();
        assert!(width.is_finite() && width > 0.0 && m.line_pitch(h).unwrap().is_finite(), "{h}");
    }
    // The spacing a text accepts, at its bounds and just past them.
    for (letter_spacing, line_spacing, ok) in [
        (MAX_LETTER_SPACING, LINE_SPACING_RANGE.0, true),
        (-MAX_LETTER_SPACING, LINE_SPACING_RANGE.1, true),
        (MAX_LETTER_SPACING * (1.0 + 1e-12), 1.0, false),
        (f64::NAN, 1.0, false),
        (0.0, LINE_SPACING_RANGE.0 * (1.0 - 1e-12), false),
        (0.0, LINE_SPACING_RANGE.1 * (1.0 + 1e-12), false),
        (0.0, f64::INFINITY, false),
    ] {
        let style = TextStyle { letter_spacing, line_spacing, ..TextStyle::default() };
        assert_eq!(TextMetrics::new(&font, &style).is_ok(), ok, "{style:?}");
        assert_eq!(text_geometry_styled(None, "H", Vec2::ZERO, 10.0, 0.0, &style, None).is_ok(), ok, "{style:?}");
    }
}

#[test]
fn a_line_measures_what_it_draws() {
    // Right-aligned, a line ends at the anchor: its outline is the left-aligned one moved back by its measured width
    // (centred, by half of it). The next line stands one measured pitch below.
    for style in [TextStyle::default(), TextStyle { italic: true, letter_spacing: -0.4, line_spacing: 1.3, ..TextStyle::default() }] {
        let (font, _) = font_data_styled(None, style.bold, style.italic).unwrap();
        let m = TextMetrics::new(&font, &style).unwrap();
        for line in ["Hg", "W i d e ", "x\u{5b57}y\u{ffff}?", "0"] {
            let width = m.line_width(line, 10.0).unwrap();
            let left = points(&styled(line, &style, None));
            for (align, by) in [(TextAlign::Center, -width / 2.0), (TextAlign::Right, -width)] {
                let moved = points(&styled(line, &TextStyle { align, ..style.clone() }, None));
                let same = moved.len() == left.len() && left.iter().zip(&moved).all(|(p, q)| (*p + v(by, 0.0)).dist(*q) < 1e-9);
                assert!(same, "{line:?} {align:?} {style:?}");
            }
        }
        let two = points(&styled("Hg\nHg", &style, None));
        let (first, second) = two.split_at(two.len() / 2);
        let pitch = m.line_pitch(10.0).unwrap();
        assert!(first.iter().zip(second).all(|(p, q)| (*p - v(0.0, pitch)).dist(*q) < 1e-9), "{style:?}");
    }
}

#[test]
fn hostile_lines_are_measured_as_they_are_drawn_or_refused_alike() {
    // Characters the font has and lacks (字, a tab, U+FFFF, an emoji, NUL, a carriage return), a lone combining accent,
    // sizes and spacings at and past their bounds: never a panic, the measure refuses what the text refuses, and what
    // it measures is what is drawn.
    let chars = ['H', 'g', ' ', '?', '\u{e9}', '\u{301}', '\u{5b57}', '\t', '\u{ffff}', '\u{1f600}', '\0', '\r'];
    let lacks = ['\u{5b57}', '\t', '\u{ffff}', '\u{1f600}', '\0', '\r'];
    let heights = [0.0, -1.0, 1e-6, 2e-6, 0.5, 10.0, 999_999.0, 1e6, f64::NAN, f64::INFINITY];
    let letter = [0.0, -0.5, 3.0, -1e5, 1e5, 1.5e5, f64::NAN];
    let lines = [1.0, 0.05, 100.0, 0.04, 101.0, f64::INFINITY];
    let mut rnd = crate::tests::Lcg(4813);
    let mut pick = |n: usize| ((rnd.next() * n as f64) as usize).min(n - 1);
    let font = font_data(None).unwrap();
    for _ in 0..1000 {
        let line: String = (0..pick(10)).map(|_| chars[pick(chars.len())]).collect();
        let height = heights[pick(heights.len())];
        let style = TextStyle { letter_spacing: letter[pick(letter.len())], line_spacing: lines[pick(lines.len())], ..TextStyle::default() };
        let measured = TextMetrics::new(&font, &style).and_then(|m| Ok((m.line_width(&line, height)?, m.line_pitch(height)?, m.missing(&line))));
        let right_aligned = TextStyle { align: TextAlign::Right, ..style.clone() };
        let drawn = [&style, &right_aligned].map(|s| text_geometry_styled(None, &line, Vec2::ZERO, height, 0.0, s, None));
        let (Ok((width, pitch, missing)), [Ok(left), Ok(right)]) = (&measured, &drawn) else {
            assert!(measured.is_err() && drawn.iter().all(|d| d.is_err()), "{line:?} {height} {style:?}");
            continue;
        };
        assert!(width.is_finite() && pitch.is_finite() && *pitch > 0.0, "{line:?} {height} {style:?}");
        assert_eq!(*missing, line.chars().filter(|c| lacks.contains(c)).collect::<Vec<_>>());
        let (left, right, tol) = (points(left), points(right), 1e-12 * (1.0 + width.abs() + 2.0 * height));
        assert!(
            left.len() == right.len() && left.iter().zip(&right).all(|(p, q)| (*p - v(*width, 0.0)).dist(*q) <= tol),
            "{line:?} {height} {style:?}"
        );
    }
}

#[test]
fn a_pasted_diameter_uses_the_bundled_outline_without_a_system_font_warning() {
    let style = TextStyle::default();
    let draw = |text| text_geometry_styled_with_missing_in(&[], None, text, Vec2::ZERO, 10.0, 0.0, &style, None).unwrap();
    let (sign, missing) = draw("⌀12");
    assert!(missing.is_empty());
    assert_ne!(sign, draw("?12").0);
    assert_ne!(sign, draw("Ø12").0);
    let saved = saved_text_geometry_with_missing_in(&[], None, "⌀12", Vec2::ZERO, 10.0, 0.0, &style, None).unwrap();
    assert!(saved.note.is_none() && saved.missing.is_empty());
    assert_eq!(saved.geom, sign);
}

#[test]
fn missing_glyphs_are_reported_once_in_order_and_formatted_cleanly() {
    let sk = Sketch::new();
    let make_src = |text: &str, font: Option<&str>| LinkSource::Text {
        text: text.into(),
        at: Vec2::ZERO,
        height: 10.0,
        angle: 0.0,
        font: font.map(str::to_string),
        color: None,
        style: TextStyle::default(),
        exprs: Default::default(),
    };

    // U+2161 'Ⅱ' is absent in built-in Liberation Sans: outlines still build, and 'Ⅱ' is reported.
    let roman = make_src("A \u{2161} B", None);
    let (geom, missing) = sk.text_source_geometry_with_missing(&roman).unwrap();
    assert_eq!(geom, sk.text_source_geometry(&roman).unwrap());
    assert_eq!(missing, ['\u{2161}']);
    assert_eq!(
        missing_glyph_warning(None, &missing).as_deref(),
        Some("the font Liberation Sans has no glyph for 'Ⅱ'; missing glyphs render as '?' or placeholder")
    );

    // Repeated missing characters across lines are deduplicated in first-appearance order.
    let repeated = make_src("a\u{5b57}b\u{2161}\u{5b57}\n\u{ffff}\u{2161}\t", None);
    let (_, missing) = sk.text_source_geometry_with_missing(&repeated).unwrap();
    assert_eq!(missing, ['\u{5b57}', '\u{2161}', '\u{ffff}', '\t']);
    assert_eq!(
        missing_glyph_warning(Some("  "), &missing).as_deref(),
        Some("the font Liberation Sans has no glyph for '字', 'Ⅱ', '\\u{ffff}', '\\t'; missing glyphs render as '?' or placeholder")
    );
    assert_eq!(
        missing_glyph_warning(Some(" CustomFont "), &['\u{2161}']).as_deref(),
        Some("the font CustomFont has no glyph for 'Ⅱ'; missing glyphs render as '?' or placeholder")
    );

    // Clean text (including normalized CRLF line breaks) reports no missing glyphs and no warning.
    for clean in [clean_text("A\r\nB"), "SO".to_string(), String::new()] {
        let (geom, missing) = sk.text_source_geometry_with_missing(&make_src(&clean, None)).unwrap();
        assert_eq!(geom, sk.text_source_geometry(&make_src(&clean, None)).unwrap());
        assert!(missing.is_empty(), "{clean:?}: {missing:?}");
        assert_eq!(missing_glyph_warning(None, &missing), None);
    }
}

/// Curves count to their farthest point, which is neither an end nor a control point.
#[test]
fn a_text_size_reaches_the_farthest_point_of_each_curve() {
    let close = |size: Option<Vec2>, x: f64, y: f64| {
        let size = size.unwrap();
        assert!((size.x - x).abs() < 1e-12 && (size.y - y).abs() < 1e-12, "{size:?} for {x} x {y}");
    };
    let conic = |a, apex, b, rho| LinkGeom::Conic { a, apex, b, rho };
    // The top of a conic with its apex at 2 is at 2 rho.
    close(text_size(&[conic(v(0.0, 0.0), v(1.0, 2.0), v(2.0, 0.0), 0.5)], 0.0), 2.0, 1.0);
    close(text_size(&[conic(v(0.0, 0.0), v(1.0, 2.0), v(2.0, 0.0), 0.75)], 0.0), 2.0, 1.5);
    // Seen from the side: the slope is a line, and the apex lies outside.
    close(text_size(&[conic(v(0.0, 0.0), v(2.0, 1.0), v(0.0, 2.0), 0.5)], 0.0), 1.0, 2.0);
    let cubic = |pts: [Vec2; 4]| LinkGeom::Spline { pts: pts.to_vec(), control: true, degree: 3, periodic: false, nurbs: None };
    close(text_size(&[cubic([v(0.0, 0.0), v(0.0, 4.0), v(4.0, 4.0), v(4.0, 0.0)])], 0.0), 4.0, 3.0);
    // One that goes up and down: y = 3t(1-t)(1-2t) turns at (3 +- sqrt 3) / 6, sqrt(3) / 6 from the middle.
    close(text_size(&[cubic([v(0.0, 0.0), v(1.0, 1.0), v(2.0, -1.0), v(3.0, 0.0)])], 0.0), 3.0, 3f64.sqrt() / 3.0);
    // A slanted line measured along itself.
    close(text_size(&[LinkGeom::Line(v(1.0, 1.0), v(4.0, 5.0))], 4f64.det_atan2(3.0)), 5.0, 0.0);
    assert_eq!(text_size(&[], 0.0), None);
    assert_eq!(text_size(&[LinkGeom::Circle(Vec2::ZERO, 1.0)], 0.0), None);
}

/// Turning a text does not change its size, and capitals are as high as the text's height.
#[test]
fn a_text_size_does_not_depend_on_its_angle_or_place() {
    let size = |text: &str, at: Vec2, angle: f64| {
        let geom = text_geometry_styled(None, text, at, 10.0, angle, &TextStyle::default(), None).unwrap();
        text_size(&geom, angle).unwrap()
    };
    let h = size("H", Vec2::ZERO, 0.0);
    assert!((h.y - 10.0).abs() < 1e-3, "{h:?}");
    for text in ["H", "SOg&", "two\nlines"] {
        let level = size(text, Vec2::ZERO, 0.0);
        for (at, angle) in [(v(30.0, -12.0), 0.0), (Vec2::ZERO, 0.7), (v(-5.0, 8.0), -2.4)] {
            let other = size(text, at, angle);
            assert!((other.x - level.x).abs() < 1e-9 && (other.y - level.y).abs() < 1e-9, "{text}: {level:?}, {other:?} at {angle}");
        }
    }
    // Round letters stand a little above and below the line.
    assert!(size("O", Vec2::ZERO, 0.0).y > h.y);
}

/// A box (#16738): lines break between words to fit its width, as they would if they were typed
/// that way, and the alignment sets them inside it.
#[test]
fn a_box_breaks_lines_between_words_and_aligns_them_inside_it() {
    let font = font_data(None).unwrap();
    let metrics = TextMetrics::new(&font, &TextStyle::default()).unwrap();
    let wide = |line: &str| metrics.line_width(line, 10.0).unwrap();
    let boxed = |text: &str, width: f64, align| styled(text, &TextStyle { width, align, ..TextStyle::default() }, None);
    let left = |text: &str, width: f64| boxed(text, width, TextAlign::Left);
    let plain = |text: &str| styled(text, &TextStyle::default(), None);
    // Just wide enough for two words, or a hair less.
    let two = wide("HH HH");
    assert_eq!(left("HH HH HH", two), plain("HH HH\nHH"));
    assert_eq!(left("HH HH HH", two - 1e-3), plain("HH\nHH\nHH"));
    assert_eq!(left("HH HH HH", 1e6), plain("HH HH HH"));
    // Typed line breaks stay, empty lines too, and the spaces at a break go.
    assert_eq!(left("HH\n\nHH   HH HH", two), plain("HH\n\nHH\nHH HH"));
    // A word wider than the box stays whole on a line of its own.
    assert_eq!(left("H HHHHHH H", wide("HH")), plain("H\nHHHHHH\nH"));
    // So does one whose row a long word set closer than its letters are wide would make narrower again.
    let close = |text: &str, width: f64| styled(text, &TextStyle { width, letter_spacing: -4.0, ..TextStyle::default() }, None);
    assert_eq!(close("WW iiiiiiiiii", 20.0), close("WW\niiiiiiiiii", 0.0));
    assert_eq!(close("iiiiiiiiii WW", 20.0), close("iiiiiiiiii\nWW", 0.0));
    assert_eq!(close("i iiiiiiiiii WW i", 20.0), close("i iiiiiiiiii\nWW\ni", 0.0));
    assert_eq!(close("i WW iiiiiiiiii", 20.0), close("i\nWW\niiiiiiiiii", 0.0));
    // Every line lies inside: centred, both lines are about the box's middle; right, they end at its side.
    let (lo, hi) = extent(&boxed("HH HH H", two, TextAlign::Center));
    assert!((lo.x + hi.x - two).abs() < 0.05, "{lo:?} {hi:?}");
    let bearing = extent(&plain("H")).0.x;
    let (lo, hi) = extent(&boxed("HH HH H", two, TextAlign::Right));
    assert!((lo.x - bearing).abs() < 1e-9 && hi.x < two && two - hi.x < 2.0, "{lo:?} {hi:?}");
    let (last, _) = extent(&boxed("H", two, TextAlign::Right));
    assert!((last.x - (two - wide("H") + bearing)).abs() < 1e-9, "{last:?}");
    // The block counts the lines it was broken into.
    let top = TextStyle { width: two, vertical_align: TextVerticalAlign::Bottom, ..TextStyle::default() };
    assert!((extent(&styled("HH HH HH", &top, None)).0.y - metrics.descent(10.0).unwrap()).abs() < 1e-9);
    for width in [-1.0, 2e6, f64::NAN, f64::INFINITY] {
        let style = TextStyle { width, ..TextStyle::default() };
        assert!(text_geometry_styled(None, "H", Vec2::ZERO, 10.0, 0.0, &style, None).is_err(), "{width}");
    }
}

/// The widest box a text can have is still one after a group kept it as a part of its axis' length.
#[test]
fn the_widest_box_survives_a_groups_rounding() {
    let scaled = crate::text::scaled_box_width;
    assert!(std::hint::black_box(1e6) / 30.0 * 30.0 > 1e6, "the rounding this is about");
    assert_eq!(scaled(1e6 / 30.0, 30.0), Some(1e6));
    assert_eq!((scaled(0.0, 30.0), scaled(4.0, 10.0)), (Some(0.0), Some(40.0)));
    assert_eq!((scaled(1e6, 1.0 + 1e-6), scaled(-1.0, 1.0), scaled(f64::NAN, 1.0)), (None, None, None));
}

/// The longest text in the narrowest box, and words of any script, are laid out in good time.
#[test]
fn a_box_takes_any_text() {
    for text in ["a ".repeat(499) + "a", "W".repeat(1000), " ".repeat(999) + "a", "\u{5e9}\u{5dc} ".repeat(300), "\u{7ed3}\u{679c} ".repeat(300)] {
        for width in [1e-9, 5.0, 1e6] {
            let start = std::time::Instant::now();
            let made = text_geometry_styled(None, &text, Vec2::ZERO, 1.0, 0.0, &TextStyle { width, ..TextStyle::default() }, None);
            assert!(made.is_ok() || matches!(made, Err(SketchError::TooLarge)), "{width}: {made:?}");
            assert!(start.elapsed().as_secs() < 20, "{width}: {:?}", start.elapsed());
        }
    }
}
