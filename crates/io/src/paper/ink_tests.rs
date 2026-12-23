//! Words in a colour of their own (#27222): a file whose lines are coloured by kind writes it, and the
//! line under them in it; one that is all black, or on a coloured paper, stays in one ink.
use cad_values::{Seg2, Vec2};
use solidcraft_geom::paper::{Group, Item, NoPictures, ObjectKind, Rgb, Scene};
use solidcraft_sketch::{TextStyle, paper_text};

use super::*;

/// Not in DXF's palette: 12 (165, 0, 0) is its nearest.
const RED: Rgb = Rgb([200, 16, 16]);
/// In it, as 5.
const BLUE: Rgb = Rgb([0, 0, 255]);

/// A note: plain words, red words with a red line under them, blue words, and its leader.
fn note() -> Scene {
    let mut items = vec![Item::Stroke {
        path: vec![Seg2::Line { a: Vec2::new(5.0, 5.0), b: Vec2::new(15.0, 5.0) }],
        closed: false,
        width_mm: 0.25,
        pattern: None,
    }];
    let mut fonts = Vec::new();
    for (row, ink) in [None, Some(RED), Some(BLUE)].into_iter().enumerate() {
        let at = Vec2::new(20.0, 10.0 + 10.0 * row as f64);
        let (runs, more) = paper_text("HOLE", None, "", at, 3.5, 0.0, &TextStyle::default()).unwrap().unwrap();
        items.extend(runs.into_iter().map(|run| Item::Text(solidcraft_geom::paper::text::TextRun { ink, ..run })));
        fonts = more;
    }
    items.push(Item::Rule { a: Vec2::new(20.0, 19.0), b: Vec2::new(30.0, 19.0), width_mm: 0.3, ink: Some(RED) });
    Scene { fonts, ..Scene::new(Vec2::new(60.0, 40.0), vec![Group { object: 1, kind: ObjectKind::Note, items }]) }
}

fn svg(paper: Option<PaperColour>, lines: Lines) -> String {
    String::from_utf8(paper_svg_on(&note().prepare().unwrap(), paper, lines, &NoPictures, 300.0).unwrap().0).unwrap()
}

/// With each kind of line in its colour, the coloured words keep theirs, and the red line goes with
/// its words, not with the leader; the plain words are in the text colour.
#[test]
fn svg_words_keep_their_own_colour_beside_coloured_lines() {
    let text = svg(None, Lines::Kinds(SheetLines::LIGHT));
    assert_eq!(text.matches("fill=\"#C81010\"").count(), 1, "{text}");
    assert_eq!(text.matches("stroke=\"#C81010\"").count(), 1, "the line under them: {text}");
    assert_eq!(text.matches("fill=\"#0000FF\"").count(), 1, "{text}");
    assert_eq!(text.matches("fill=\"#203FDE\"").count(), 1, "the plain words: {text}");
}

/// A file asked for all black is all black, and a blueprint is one ink on its paper: no word's own
/// colour is in either.
#[test]
fn an_all_black_file_and_a_blueprint_stay_in_one_ink() {
    let kinds = Lines::Kinds(SheetLines::LIGHT);
    for (paper, lines) in [(None, Lines::Black), (Some(PaperColour::Blueprint), Lines::Black), (Some(PaperColour::Blueprint), kinds)] {
        let text = svg(paper, lines);
        assert!(!text.contains("#C81010") && !text.contains("#0000FF"), "{paper:?} {lines:?}: {text}");
    }
}

/// A colour PNG paints them; one that is all black, or on a coloured paper, stays in one ink.
#[test]
fn a_png_that_holds_colour_paints_them() {
    let pixels = |colour: PngColour, lines: Lines| {
        let mut out = Vec::new();
        let scene = note();
        paper_png_with(&scene.prepare().unwrap(), PngOptions { dpi: 254.0, colour }, lines, &NoPictures, &mut out).unwrap();
        let mut reader = ::png::Decoder::new(std::io::Cursor::new(out)).read_info().unwrap();
        let mut bytes = vec![0; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut bytes).unwrap();
        bytes
    };
    let count = |bytes: &[u8], rgb: [u8; 3]| bytes.as_chunks::<3>().0.iter().filter(|p| **p == rgb).count();
    let kinds = Lines::Kinds(SheetLines::LIGHT);
    let colour = pixels(PngColour::Rgb, kinds);
    assert!(count(&colour, RED.0) > 20 && count(&colour, BLUE.0) > 20, "red {} blue {}", count(&colour, RED.0), count(&colour, BLUE.0));
    for one_ink in [pixels(PngColour::Rgb, Lines::Black), pixels(PngColour::On(PaperColour::Blueprint), kinds)] {
        assert_eq!((count(&one_ink, RED.0), count(&one_ink, BLUE.0)), (0, 0));
    }
}

/// Each outline of coloured words, and the line under them, carries the nearest index of its
/// colour; the plain words and the leader carry none, so they stay their layer's. The one colour the
/// palette doesn't hold is counted.
#[test]
fn a_dxf_writes_the_nearest_index_on_each_outline() {
    let scene = note();
    let (text, report) = paper_dxf(&scene.prepare().unwrap(), &|_| 0.5).unwrap();
    assert_eq!(report.colours_rounded, 1);
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let pairs: Vec<(&str, &str)> = lines.as_chunks::<2>().0.iter().map(|c| (c[0], c[1])).collect();
    let start = pairs.iter().position(|p| *p == ("2", "ENTITIES")).unwrap();
    let mut found: Vec<(&str, Option<&str>)> = Vec::new();
    for (code, value) in pairs[start..].iter().take_while(|p| **p != ("0", "ENDSEC")) {
        match *code {
            "8" => found.push((value, None)),
            "62" => found.last_mut().unwrap().1 = Some(value),
            _ => {}
        }
    }
    let count = |layer: &str, colour: Option<&str>| found.iter().filter(|e| **e == (layer, colour)).count();
    let plain = count("TEXT", None);
    assert!(plain > 0, "{found:?}");
    assert_eq!((count("TEXT", Some("5")), count("TEXT", Some("12"))), (plain, plain + 1), "as many outlines blue, and red with its line: {found:?}");
    assert_eq!(count("THIN", None), 1, "the leader alone is a thin line: {found:?}");
    assert_eq!(found.len(), 3 * plain + 2, "{found:?}");
    assert!(crate::read_dxf(&text).is_ok(), "our own reader still takes it");
}
