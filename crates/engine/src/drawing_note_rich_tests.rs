//! A note drawn from its styled content (#27221, slice 2a): unstyled content draws exactly as plain
//! text does, and each style changes what it says it changes.
use solidcraft_doc::drawing::note::Anchor;
use solidcraft_doc::drawing::rich_content::RichContent;
use solidcraft_geom::cell::{Content, HAlign, Part};
use solidcraft_geom::paper::text::TextRun;
use solidcraft_sketch::{Baseline, List, Paragraph, Rich, Run, RunStyle};

use super::*;

const LINE_MM: f64 = 0.25;

fn note(at: [f64; 2], cap_mm: Option<f64>, wrap_mm: Option<f64>, align: Option<HAlign>) -> Note {
    Note {
        id: 9,
        anchor: Anchor::Sheet(1),
        at,
        content: Content(vec![Part::Text("ROUND".into())]).into(),
        cap_mm,
        wrap_mm,
        align,
        branches: Vec::new(),
        hardware: None,
        format: false,
        line_breaks: Default::default(),
    }
}

fn fonts() -> PaperFonts {
    PaperFonts::new("", "en", true)
}

fn runs(group: &Group) -> Vec<&TextRun> {
    group.items.iter().filter_map(|item| if let Item::Text(run) = item { Some(run) } else { None }).collect()
}

/// The strokes a note draws with its text (underlines, strikethroughs): those after its first run,
/// each as its two ends. Its leaders come before its text.
fn text_strokes(on: &OnPaper) -> Vec<(Vec2, Vec2)> {
    on.group
        .items
        .iter()
        .skip_while(|item| !matches!(item, Item::Text(_)))
        .filter_map(|item| match item {
            Item::Rule { a, b, .. } => Some((*a, *b)),
            _ => None,
        })
        .collect()
}

fn one_paragraph(runs: Vec<(&str, RunStyle)>) -> Rich<String> {
    Rich {
        paragraphs: vec![Paragraph {
            runs: runs.into_iter().map(|(text, style)| Run { content: text.to_string(), style }).collect(),
            align: None,
            list: List::None,
            indent: 0,
            line_spacing: 1.0,
        }],
    }
}

/// N4: every note shape the plain path draws, read as unstyled rich text, draws the same group,
/// layout and fonts: one, two or a wrapped line, each alignment, its own cap height, with and
/// without a leader.
#[test]
fn an_unstyled_note_draws_the_same_through_the_rich_path() {
    let shapes: [(&str, Option<f64>, Option<f64>, Option<HAlign>, Option<Vec2>); 6] = [
        ("ROUND", None, None, None, None),
        ("ROUND\nedge", None, None, Some(HAlign::Left), None),
        ("A long note that wraps onto more lines than one", Some(5.0), Some(30.0), Some(HAlign::Centre), None),
        ("RIGHT\nhand", None, None, Some(HAlign::Right), Some(Vec2::new(-40.0, -30.0))),
        ("ROUND", Some(2.5), None, None, Some(Vec2::new(50.0, 20.0))),
        ("", None, None, None, None),
    ];
    for (text, cap, wrap, align, tip) in shapes {
        let n = note([100.0, 80.0], cap, wrap, align);
        let plain = note_group(&n, text, tip.as_slice(), LINE_MM, EndStyle::default(), &fonts());
        let rich = note_group_rich(&n, &Rich::plain(text), tip.as_slice(), LINE_MM, EndStyle::default(), &fonts());
        assert_eq!(rich.group, plain.group, "{text:?}");
        assert_eq!(rich.layout, plain.layout, "{text:?}");
        assert_eq!(rich.why, plain.why, "{text:?}");
        assert_eq!(rich.fonts.iter().map(|f| f.id).collect::<Vec<_>>(), plain.fonts.iter().map(|f| f.id).collect::<Vec<_>>(), "{text:?}");
    }
}

/// N5: italic sets its run leaning or in an italic face, a size makes its run bigger, a superscript
/// stands higher and smaller, and underline and strikethrough each draw one stroke, under the run's
/// baseline and through its letters. (Bold: N6.)
#[test]
fn a_styled_note_draws_its_styles() {
    let n = note([100.0, 80.0], Some(3.5), None, None);
    let plain = RunStyle::default();
    let rich = one_paragraph(vec![
        ("Aa ", plain),
        ("Ii ", RunStyle { italic: true, ..plain }),
        ("Uu ", RunStyle { underline: true, ..plain }),
        ("Ss ", RunStyle { strike: true, ..plain }),
        ("Zz ", RunStyle { size_mm: Some(7.0), ..plain }),
        ("2", RunStyle { baseline: Baseline::Super, ..plain }),
    ]);
    let on = note_group_rich(&n, &rich, &[], LINE_MM, EndStyle::default(), &fonts());
    assert!(on.why.is_none(), "{:?}", on.why);
    let all = runs(&on.group);
    let run = |start: &str| *all.iter().find(|r| r.text.starts_with(start)).unwrap_or_else(|| panic!("a run {start:?}: {all:?}"));
    let (a, i, z, sup) = (run("Aa"), run("Ii"), run("Zz"), run("2"));
    assert!(i.font != a.font || i.slant != a.slant, "italic leans or takes an italic face");
    assert!((z.scale / a.scale - 2.0).abs() < 0.05, "7 mm is twice 3.5 mm: {} {}", z.scale, a.scale);
    assert!(sup.scale < a.scale && sup.origin.y > a.origin.y, "a superscript is smaller and higher");
    let strokes = text_strokes(&on);
    assert_eq!(strokes.len(), 2, "one underline and one strikethrough: {strokes:?}");
    let (u, s) = (run("Uu"), run("Ss"));
    let under = strokes.iter().find(|(p, q)| p.x <= u.origin.x + 1e-6 && q.x > u.origin.x).expect("a stroke along the underlined run");
    let through = strokes.iter().find(|(p, q)| p.x <= s.origin.x + 1e-6 && q.x > s.origin.x).expect("a stroke along the struck run");
    assert!(under.0.y < u.origin.y, "the underline is below the baseline");
    assert!(through.0.y > s.origin.y && through.0.y < s.origin.y + 3.5, "the strikethrough crosses the letters");
}

/// Coloured words, and the lines under and through them, are drawn in their colour, and nothing else
/// in the note is: its other words and its leader say none (#27222).
#[test]
fn a_runs_colour_goes_with_its_words_and_their_lines() {
    let red = solidcraft_geom::paper::Rgb([200, 16, 16]);
    let plain = RunStyle::default();
    let n = note([100.0, 80.0], Some(3.5), None, None);
    let rich = one_paragraph(vec![
        ("Aa ", plain),
        ("Rr ", RunStyle { colour: Some(red), underline: true, strike: true, ..plain }),
        ("Uu", RunStyle { underline: true, ..plain }),
    ]);
    let on = note_group_rich(&n, &rich, &[Vec2::new(40.0, 40.0)], LINE_MM, EndStyle::default(), &fonts());
    for run in runs(&on.group) {
        assert_eq!(run.ink, run.text.contains('R').then_some(red), "{:?}", run.text);
    }
    let rules: Vec<_> = on.group.items.iter().filter(|item| matches!(item, Item::Rule { .. })).map(Item::ink).collect();
    assert_eq!(rules.iter().filter(|ink| **ink == Some(red)).count(), 2, "{rules:?}");
    assert_eq!(rules.iter().filter(|ink| ink.is_none()).count(), 1, "{rules:?}");
    let scene =
        solidcraft_geom::paper::Scene { fonts: on.fonts.clone(), ..solidcraft_geom::paper::Scene::new(Vec2::new(420.0, 297.0), vec![on.group]) };
    scene.validate().unwrap();
    let saved = serde_json::to_string(&scene.groups[0]).unwrap();
    assert!(saved.contains("\"ink\":\"#c81010\""), "{saved}");
    // Read back, a run keeps its clusters only where they aren't one glyph a letter.
    let mut drawn = scene.groups[0].clone();
    for item in &mut drawn.items {
        if let Item::Text(run) = item {
            run.compact_clusters();
        }
    }
    assert_eq!(serde_json::from_str::<Group>(&saved).unwrap(), drawn);
}

/// N7: a bigger first line makes the note's box taller, so the text stays inside its box and a
/// leader's landing meets the box where the styled text stands, not where plain text would.
#[test]
fn a_leader_notes_landing_follows_its_rich_box() {
    let n = note([100.0, 80.0], Some(3.5), None, None);
    let tip = [Vec2::new(40.0, 40.0)];
    let plain = note_group_rich(&n, &Rich::plain("ROUND"), &tip, LINE_MM, EndStyle::default(), &fonts());
    let big = one_paragraph(vec![("ROUND", RunStyle { size_mm: Some(7.0), ..RunStyle::default() })]);
    let styled = note_group_rich(&n, &big, &tip, LINE_MM, EndStyle::default(), &fonts());
    let height = |on: &OnPaper| {
        let b = on.layout.text_boxes[0];
        b.iter().map(|p| p.y).fold(f64::MIN, f64::max) - b.iter().map(|p| p.y).fold(f64::MAX, f64::min)
    };
    assert!(height(&styled) > height(&plain) * 1.8, "the box grows with its 7 mm line: {} {}", height(&styled), height(&plain));
    let top = |on: &OnPaper| on.layout.text_boxes[0].iter().map(|p| p.y).fold(f64::MIN, f64::max);
    let run = runs(&styled.group)[0];
    assert!(run.origin.y + 7.0 <= top(&styled) + 0.05, "the 7 mm capitals stay inside the box");
    assert_ne!(styled.layout.lines, plain.layout.lines, "the leader meets the bigger box elsewhere");
}

/// N6: a bold run in a font with no bold face (the built-in one) is drawn, in the font's own letters made
/// thicker: the note keeps its box, its lines and its leaders, and there is nothing to say.
#[test]
fn a_bold_run_is_drawn_whatever_the_font_has() {
    let n = note([100.0, 80.0], None, None, None);
    let of = |style: RunStyle| {
        let rich = one_paragraph(vec![("Steel ", RunStyle { underline: true, ..RunStyle::default() }), ("stock", style)]);
        note_group_rich(&n, &rich, &[Vec2::new(40.0, 40.0)], LINE_MM, EndStyle::default(), &fonts())
    };
    let plain = of(RunStyle::default());
    for italic in [false, true] {
        let on = of(RunStyle { bold: true, italic, ..RunStyle::default() });
        assert_eq!(on.why, None);
        let run = |on: &OnPaper| runs(&on.group).into_iter().find(|run| run.text.contains("stock")).cloned().unwrap();
        assert_ne!(run(&on).font, run(&plain).font, "drawn thicker, in a font of its own");
        assert_eq!(run(&on).slant > 0.0, italic);
        assert_eq!(on.layout.lines, plain.layout.lines, "its leaders stay");
    }
}

/// A run no font can set draws nothing, the note's leaders included, and says why, naming the run.
#[test]
fn a_run_no_font_can_set_draws_nothing_and_says_why() {
    let n = note([100.0, 80.0], None, None, None);
    // U+FFFF, a noncharacter no font maps: an installed font may have a glyph of its own for U+E000.
    let rich = one_paragraph(vec![("Steel ", RunStyle::default()), ("sto\u{ffff}ck", RunStyle { underline: true, ..RunStyle::default() })]);
    let on = note_group_rich(&n, &rich, &[Vec2::new(40.0, 40.0)], LINE_MM, EndStyle::default(), &fonts());
    let why = on.why.expect("a reason");
    assert!(why.contains("sto") && why.contains("no glyph"), "{why}");
    assert!(on.group.items.is_empty(), "nothing is drawn: {:?}", on.group.items.len());
}

/// N8: the box a styled note's text takes, which the off-paper warning reads, is the box the sheet
/// draws round it, not the box its words would take unstyled.
#[test]
fn a_styled_notes_text_box_is_the_box_it_draws() {
    let n = note([100.0, 80.0], Some(3.5), None, None);
    let big = one_paragraph(vec![("ROUND", RunStyle { size_mm: Some(7.0), ..RunStyle::default() })]);
    let drawn = note_group_rich(&n, &big, &[Vec2::new(40.0, 40.0)], LINE_MM, EndStyle::default(), &fonts()).layout.text_boxes[0];
    let b = text_box(&n, &big, &fonts()).expect("a box");
    let along = |f: fn(&Vec2) -> f64| (drawn.iter().map(f).fold(f64::MAX, f64::min), drawn.iter().map(f).fold(f64::MIN, f64::max));
    let ((x0, x1), (y0, y1)) = (along(|p| p.x), along(|p| p.y));
    for (got, want) in [(b.min.x, x0), (b.max.x, x1), (b.min.y, y0), (b.max.y, y1)] {
        assert!((got - want).abs() < 1e-9, "{b:?} vs x {x0}..{x1}, y {y0}..{y1}");
    }
    let plain = text_box(&n, &Rich::plain("ROUND"), &fonts()).expect("a box");
    assert!(b.max.y - b.min.y > (plain.max.y - plain.min.y) * 1.8, "the 7 mm line makes it taller: {b:?} {plain:?}");
}

/// N9: a styled note's fields are read run by run, and each run says what its field says in its own
/// style; a line break in what one says starts the next line in the same paragraph style. An
/// unstyled note is read whole, as before.
#[test]
fn a_styled_notes_fields_are_read_run_by_run() {
    let bold = RunStyle { bold: true, ..RunStyle::default() };
    let mut n = note([100.0, 80.0], None, None, None);
    n.content = RichContent::new(Rich {
        paragraphs: vec![Paragraph {
            runs: vec![
                Run { content: Part::Text("Steel ".into()), style: RunStyle::default() },
                Run { content: Part::Text("stock".into()), style: bold },
            ],
            align: None,
            list: List::None,
            indent: 1,
            line_spacing: 1.5,
        }],
    });
    let contents = note_contents(&n);
    assert_eq!(contents, vec![Content(vec![Part::Text("Steel ".into())]), Content(vec![Part::Text("stock".into())])]);
    let text = note_text(&n, vec!["Steel ".into(), "A\nB".into()]);
    let said: Vec<Vec<(&str, bool)>> = text.paragraphs.iter().map(|p| p.runs.iter().map(|r| (r.content.as_str(), r.style.bold)).collect()).collect();
    assert_eq!(said, vec![vec![("Steel ", false), ("A", true)], vec![("B", true)]]);
    assert!(text.paragraphs.iter().all(|p| p.indent == 1 && p.line_spacing == 1.5), "each line keeps its paragraph's style");
    let plain = note([100.0, 80.0], None, None, None);
    assert_eq!(note_contents(&plain), vec![plain.content.joined()]);
    assert_eq!(note_text(&plain, vec!["ROUND\nedge".into()]), Rich::plain("ROUND\nedge"));
}

/// A paragraph lined up on the right in a wrapped, left-aligned note ends at the box's right side, and the
/// box is as wide as the wrap (#27221).
#[test]
fn a_paragraph_lined_up_on_the_right_ends_at_the_boxs_right() {
    let mut rich = one_paragraph(vec![("ab", RunStyle { italic: true, ..RunStyle::default() })]);
    rich.paragraphs[0].align = Some(solidcraft_sketch::TextAlign::Right);
    let n = note([100.0, 80.0], None, Some(60.0), Some(HAlign::Left));
    let set = text_box(&n, &rich, &fonts()).unwrap();
    assert!((set.size().x - 60.0).abs() < 1e-6 && (set.min.x - 100.0).abs() < 1e-6, "{set:?}");
    let on = note_group_rich(&n, &rich, &[], LINE_MM, EndStyle::default(), &fonts());
    let run = runs(&on.group)[0];
    assert!(run.origin.x > 150.0 && run.origin.x + run.reach() < 160.0 + 1e-6, "{:?} {}", run.origin, run.reach());
}

/// A paragraph that stops short of the box it lines up in doesn't narrow it: the note's box stays as wide as
/// its wrap, with the paragraph in its place, whichever way the note and the paragraph line up (#27221).
#[test]
fn a_paragraph_lined_up_another_way_leaves_the_box_its_width() {
    use solidcraft_sketch::TextAlign;
    let widths = [(TextAlign::Left, 0.0), (TextAlign::Center, 0.5), (TextAlign::Right, 1.0)];
    for (note_align, note_way) in [(HAlign::Left, TextAlign::Left), (HAlign::Centre, TextAlign::Center), (HAlign::Right, TextAlign::Right)] {
        for (way, share) in widths {
            if way == note_way {
                continue; // lined up as its note is: the box fits its text
            }
            let mut rich = one_paragraph(vec![("ab", RunStyle { italic: true, ..RunStyle::default() })]);
            rich.paragraphs[0].align = Some(way);
            let n = note([100.0, 80.0], None, Some(60.0), Some(note_align));
            let set = text_box(&n, &rich, &fonts()).unwrap();
            assert!((set.size().x - 60.0).abs() < 1e-6, "{way:?} in a {note_way:?} note: {set:?}");
            let on = note_group_rich(&n, &rich, &[], LINE_MM, EndStyle::default(), &fonts());
            let run = runs(&on.group)[0];
            let room = 60.0 - run.reach();
            assert!((run.origin.x - set.min.x - room * share).abs() < 0.5, "{way:?} in a {note_way:?} note: {:?} in {set:?}", run.origin);
        }
    }
}
