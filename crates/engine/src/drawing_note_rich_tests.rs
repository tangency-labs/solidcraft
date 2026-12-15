//! A note drawn from its styled content (#27221, slice 2a): unstyled content draws exactly as plain
//! text does, and each style changes what it says it changes.
use solidcraft_doc::drawing::note::Anchor;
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
            Item::Stroke { path, .. } => Some((path[0].start(), path[path.len() - 1].end())),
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
        let plain = note_group(&n, text, tip.as_slice(), LINE_MM, &fonts());
        let rich = note_group_rich(&n, &Rich::plain(text), tip.as_slice(), LINE_MM, &fonts());
        assert_eq!(rich.group, plain.group, "{text:?}");
        assert_eq!(rich.layout, plain.layout, "{text:?}");
        assert_eq!(rich.why, plain.why, "{text:?}");
        assert_eq!(rich.fonts.iter().map(|f| f.id).collect::<Vec<_>>(), plain.fonts.iter().map(|f| f.id).collect::<Vec<_>>(), "{text:?}");
    }
}

/// N5: italic sets its run leaning or in an italic face, a size makes its run bigger, a superscript
/// stands higher and smaller, and underline and strikethrough each draw one stroke, under the run's
/// baseline and through its letters. (The built-in font has no bold face: N6.)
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
    let on = note_group_rich(&n, &rich, &[], LINE_MM, &fonts());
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

/// N7: a bigger first line makes the note's box taller, so the text stays inside its box and a
/// leader's landing meets the box where the styled text stands, not where plain text would.
#[test]
fn a_leader_notes_landing_follows_its_rich_box() {
    let n = note([100.0, 80.0], Some(3.5), None, None);
    let tip = [Vec2::new(40.0, 40.0)];
    let plain = note_group_rich(&n, &Rich::plain("ROUND"), &tip, LINE_MM, &fonts());
    let big = one_paragraph(vec![("ROUND", RunStyle { size_mm: Some(7.0), ..RunStyle::default() })]);
    let styled = note_group_rich(&n, &big, &tip, LINE_MM, &fonts());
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

/// N6: a bold run in a font with no bold face (the built-in one) is refused as plain bold text is
/// (#27221 R5): the note draws nothing, its leaders included, and says why, naming the run.
#[test]
fn a_bold_run_the_font_cant_set_draws_nothing_and_says_why() {
    let n = note([100.0, 80.0], None, None, None);
    let rich = one_paragraph(vec![("Steel ", RunStyle::default()), ("stock", RunStyle { bold: true, ..RunStyle::default() })]);
    let on = note_group_rich(&n, &rich, &[Vec2::new(40.0, 40.0)], LINE_MM, &fonts());
    let why = on.why.expect("a reason");
    assert!(why.contains("stock") && why.contains("no bold face"), "{why}");
    assert!(on.group.items.is_empty(), "nothing is drawn: {:?}", on.group.items.len());
}
