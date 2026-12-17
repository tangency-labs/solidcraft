//! Rich text (#19012): saved with its defaults left out, and set on paper by the rule plain text is
//! set by. Fonts are the repository's own, never the computer's.

use cad_geom::det::{DetMath, hypot};
use std::path::PathBuf;

use cad_values::Vec2;
use solidcraft_geom::cell::{Part, Source};
use solidcraft_geom::paper::text::{Font, TextRun};

use crate::*;

const AT: Vec2 = Vec2 { x: 100.0, y: 50.0 };
const ANGLE: f64 = 0.3;
const RED: Rgb = Rgb([0xc0, 0x10, 0x20]);
const BLUE: Rgb = Rgb([0x10, 0x30, 0xd0]);

/// The repository's fonts as the only installed ones (as `paper_text_tests` takes them).
fn repo_fonts() -> Vec<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    vec![root.join("../../assets/fonts"), root.join("../look/fonts"), root.join("assets/fonts")]
}

fn plain_set(text: &str, family: Option<&str>, wrap: Option<f64>, style: &TextStyle) -> (Vec<TextRun>, Vec<Font>) {
    paper_lines_in(&repo_fonts(), text, family, "", 5.0, wrap, style).unwrap().set(AT, ANGLE).unwrap().unwrap()
}

fn rich_lines(rich: &Rich<String>, family: Option<&str>, wrap: Option<f64>, style: &TextStyle) -> PaperRichLines {
    paper_rich_lines_in(&repo_fonts(), rich, family, "", 5.0, wrap, style).unwrap()
}

fn rich_set(rich: &Rich<String>, family: Option<&str>, wrap: Option<f64>, style: &TextStyle) -> RichSet {
    rich_lines(rich, family, wrap, style).set(AT, ANGLE).unwrap().unwrap()
}

fn dot(a: Vec2, b: Vec2) -> f64 {
    a.x * b.x + a.y * b.y
}

fn run(text: &str, style: RunStyle) -> Run<String> {
    Run { content: text.to_string(), style }
}

fn paragraph(runs: Vec<Run<String>>) -> Paragraph<String> {
    Paragraph { runs, align: None, list: List::None, indent: 0, line_spacing: 1.0 }
}

fn coloured(colour: Rgb) -> RunStyle {
    RunStyle { colour: Some(colour), ..RunStyle::default() }
}

/// Each glyph where it stands on the sheet, with its font and id, in run order.
fn glyphs(runs: &[TextRun]) -> Vec<([u8; 32], u16, Vec2)> {
    runs.iter()
        .flat_map(|r| {
            let (sin, cos) = r.angle.det_sin_cos();
            r.glyphs.iter().map(move |g| (r.font, g.id, r.origin + Vec2::new(g.x * cos - g.rise * sin, g.x * sin + g.rise * cos)))
        })
        .collect()
}

/// The same glyphs in the same fonts at the same places (to a nanometre), the same fonts, and the
/// same text.
fn same_on_paper(plain: &(Vec<TextRun>, Vec<Font>), rich: &RichSet, what: &str) {
    let (a, b) = (glyphs(&plain.0), glyphs(&rich.runs));
    assert_eq!(a.len(), b.len(), "{what}: glyph count");
    for ((fa, ia, pa), (fb, ib, pb)) in a.iter().zip(&b) {
        assert!(fa == fb && ia == ib, "{what}: glyph {ia} in the same font");
        assert!(hypot(pa.x - pb.x, pa.y - pb.y) < 1e-9, "{what}: glyph {ia} at {pa:?}, not {pb:?}");
    }
    assert_eq!(plain.1, rich.fonts, "{what}: the same fonts holding the same glyphs");
    let text = |runs: &[TextRun]| runs.iter().map(|r| r.text.as_str()).collect::<String>();
    assert_eq!(text(&plain.0), text(&rich.runs), "{what}: the same text");
    for (x, y) in plain.0.iter().zip(&rich.runs) {
        assert!(x.scale == y.scale && x.slant == y.slant && x.angle == y.angle, "{what}: the same size, lean and angle");
    }
}

/// Texts plain text sets one way or another: Latin, a fallback (Japanese), right to left (Hebrew
/// with its points), a wrapped paragraph, several paragraphs and an empty one.
const TEXTS: [(&str, Option<f64>); 6] = [
    ("Steel stock", None),
    ("Size \u{30c6}\u{30b9}\u{30c8} 12 A", None),
    ("Plan \u{5e9}\u{5c1}\u{5b8}\u{5dc}\u{5d5}\u{5b9}\u{5dd} 12", None),
    ("Unless stated: linear 0.2 mm, angles 0.5 deg. Break sharp edges.", Some(40.0)),
    ("First line\nsecond  line with two spaces\n\nafter an empty one", None),
    ("words   wrap   between   spaces   put back one apart", Some(25.0)),
];

/// R1: a text with no style is set exactly as plain text is, and one colour over all of it, or a
/// colour change at a space, moves no glyph.
#[test]
fn unstyled_rich_text_draws_the_same_as_plain_text() {
    let centred = TextStyle { align: TextAlign::Center, letter_spacing: 0.2, line_spacing: 1.3, ..TextStyle::default() };
    for style in [TextStyle::default(), centred] {
        for (text, wrap) in TEXTS {
            let plain = plain_set(text, None, wrap, &style);
            let unstyled = rich_set(&Rich::plain(text), None, wrap, &style);
            assert_eq!(unstyled.runs, plain.0, "{text:?}: unstyled runs are plain text's own");
            assert_eq!(unstyled.fonts, plain.1);
            assert!(unstyled.colours.iter().all(Option::is_none) && unstyled.strokes.is_empty());
            // One colour over every run takes the styled way, a piece a line.
            let mut red = Rich::plain(text);
            for r in red.paragraphs.iter_mut().flat_map(|p| p.runs.iter_mut()) {
                r.style = coloured(RED);
            }
            let set = rich_set(&red, None, wrap, &style);
            same_on_paper(&plain, &set, text);
            assert!(set.colours.iter().all(|c| *c == Some(RED)), "{text:?}: every run red");
            let lines = rich_lines(&red, None, wrap, &style).lines;
            let plain_lines = paper_lines_in(&repo_fonts(), text, None, "", 5.0, wrap, &style).unwrap().lines;
            assert_eq!(lines.len(), plain_lines.len(), "{text:?}: the same lines");
            for ((a, wa), (b, wb)) in lines.iter().zip(&plain_lines) {
                assert!(a == b && (wa - wb).abs() < 1e-9, "{text:?}: line {a:?} {wa} against {b:?} {wb}");
            }
        }
    }
    // A colour change at a space: two pieces, each placed where plain text has it.
    let text = "Material stock code";
    let split =
        Rich { paragraphs: vec![paragraph(vec![run("Material ", coloured(RED)), run("stock ", coloured(BLUE)), run("code", coloured(RED))])] };
    let set = rich_set(&split, None, None, &TextStyle::default());
    same_on_paper(&plain_set(text, None, None, &TextStyle::default()), &set, "a colour change at a space");
    assert_eq!(set.colours, [Some(RED), Some(BLUE), Some(RED)]);
}

fn every_style() -> Rich<String> {
    let full =
        RunStyle { bold: true, italic: true, underline: true, strike: true, baseline: Baseline::Super, colour: Some(BLUE), size_mm: Some(3.5) };
    Rich {
        paragraphs: vec![
            Paragraph {
                runs: vec![
                    run("Plain, ", RunStyle::default()),
                    run("all of it", full),
                    run(" sub", RunStyle { baseline: Baseline::Sub, ..RunStyle::default() }),
                ],
                align: Some(TextAlign::Right),
                list: List::Number,
                indent: 2,
                line_spacing: 1.5,
            },
            Paragraph {
                runs: vec![run("a bullet", RunStyle { underline: true, ..RunStyle::default() })],
                align: None,
                list: List::Bullet,
                indent: 0,
                line_spacing: 1.0,
            },
            paragraph(Vec::new()),
        ],
    }
}

/// R2: every style of a run and of a paragraph comes back as it was saved, and saves the same again.
#[test]
fn styled_runs_round_trip_through_save() {
    let rich = every_style();
    let saved = serde_json::to_string(&rich).unwrap();
    let read: Rich<String> = serde_json::from_str(&saved).unwrap();
    assert_eq!(read, rich);
    assert_eq!(serde_json::to_string(&read).unwrap(), saved, "the same bytes again");
    assert!(saved.contains("\"colour\":\"#1030d0\"") && saved.contains("\"size_mm\":3.5") && saved.contains("\"baseline\":\"super\""), "{saved}");
    // A cell's content: text and fields, styled.
    let field = Part::Field { source: Source::Component, key: "material".into(), format: Default::default() };
    let cell = Rich {
        paragraphs: vec![Paragraph {
            runs: vec![
                Run { content: field, style: RunStyle { bold: true, ..RunStyle::default() } },
                Run { content: Part::Text(" stock".into()), style: RunStyle::default() },
            ],
            align: None,
            list: List::None,
            indent: 0,
            line_spacing: 1.0,
        }],
    };
    let saved = serde_json::to_string(&cell).unwrap();
    assert_eq!(serde_json::from_str::<Rich<Part>>(&saved).unwrap(), cell);
    assert_eq!(
        saved,
        r#"[{"runs":[{"content":{"field":{"source":"component","key":"material","format":{"unit":null,"decimals":null}}},"style":{"bold":true}},{"content":{"text":" stock"}}]}]"#
    );
}

/// R3: what has no style of its own saves nothing for it.
#[test]
fn an_unstyled_run_saves_as_its_content_alone() {
    assert_eq!(serde_json::to_string(&Rich::plain("Steel")).unwrap(), r#"[{"runs":[{"content":"Steel"}]}]"#);
    assert_eq!(serde_json::to_string(&Rich::plain("")).unwrap(), r#"[{"runs":[]}]"#);
    // A styled run saves only what is set: every unset part of its style is left out.
    let italic = Rich { paragraphs: vec![paragraph(vec![run("a", RunStyle { italic: true, ..RunStyle::default() })])] };
    assert_eq!(serde_json::to_string(&italic).unwrap(), r#"[{"runs":[{"content":"a","style":{"italic":true}}]}]"#);
    let read: Rich<String> = serde_json::from_str(r#"[{"runs":[{"content":"a"}]},{"runs":[{"content":"b","style":{}}]}]"#).unwrap();
    assert!(read.is_unstyled() && read.text() == "a\nb");
    // Unknown keys and bad values are refused, never dropped.
    for bad in [
        r#"[{"runs":[{"content":"a","font":"x"}]}]"#,
        r#"[{"runs":[{"content":"a","style":{"blink":true}}]}]"#,
        r#"[{"runs":[],"columns":2}]"#,
        r#"[{"runs":[{"content":"a","style":{"colour":"red"}}]}]"#,
        r##"[{"runs":[{"content":"a","style":{"colour":"#12345g"}}]}]"##,
        r#"[{"runs":[{"content":"a","style":{"baseline":"middle"}}]}]"#,
        r#"[{"runs":[],"list":"star"}]"#,
    ] {
        assert!(serde_json::from_str::<Rich<String>>(bad).is_err(), "{bad} is refused");
    }
}

/// R4: a line wrapped in the middle of a styled stretch keeps each piece's face and size, and its
/// underline follows it onto the next line.
#[test]
fn runs_break_across_lines_and_keep_their_style() {
    let big = RunStyle { underline: true, italic: true, size_mm: Some(7.0), ..RunStyle::default() };
    let rich = |tail: &str| Rich { paragraphs: vec![paragraph(vec![run("aaaa ", RunStyle::default()), run(tail, big)])] };
    let fits = rich_lines(&rich("bbbb"), None, None, &TextStyle::default()).lines[0].1;
    let lines = rich_lines(&rich("bbbb cccc"), None, Some(fits + 0.5), &TextStyle::default());
    let texts: Vec<&str> = lines.lines.iter().map(|(t, _)| t.as_str()).collect();
    assert_eq!(texts, ["aaaa bbbb", "cccc"]);
    let set = lines.set(AT, 0.0).unwrap().unwrap();
    let plain = set.runs.iter().find(|r| r.text.starts_with("aaaa")).unwrap();
    for word in ["bbbb", "cccc"] {
        let r = set.runs.iter().find(|r| r.text.contains(word)).unwrap();
        assert!((r.scale / plain.scale - 7.0 / 5.0).abs() < 1e-12, "{word} keeps its size");
        assert!(r.slant > 0.0 && plain.slant == 0.0, "{word} keeps its lean");
    }
    assert_eq!(set.strokes.len(), 2, "an underline on each line: {:?}", set.strokes);
    let (first, second) = (&set.strokes[0], &set.strokes[1]);
    let b = set.runs.iter().find(|r| r.text.contains("bbbb")).unwrap();
    let c = set.runs.iter().find(|r| r.text.contains("cccc")).unwrap();
    // Each starts where its run does, just under its baseline, and runs as far as its run.
    for (stroke, r) in [(first, b), (second, c)] {
        assert!((stroke.a.x - r.origin.x).abs() < 1e-9 && stroke.a.y < r.origin.y && r.origin.y - stroke.a.y < 7.0 * 0.3, "{stroke:?} under {r:?}");
        let end = r.origin.x + r.glyphs.last().map(|g| g.x + g.advance).unwrap();
        assert!(stroke.b.x >= end - 1e-9, "{stroke:?} reaches the end of {:?}", r.text);
        assert!((stroke.width - 0.08 * 7.0).abs() < 1e-12 && stroke.colour.is_none());
    }
    assert!(second.a.y < first.a.y - 5.0, "the second underline is a line down");
}

/// R5: bold in a family with no bold face is refused, naming the run.
#[test]
fn bold_without_a_bold_face_is_refused_as_today() {
    let bold = RunStyle { bold: true, ..RunStyle::default() };
    let rich = Rich { paragraphs: vec![paragraph(vec![run("Steel ", RunStyle::default()), run("stock", bold)])] };
    let e = paper_rich_lines_in(&repo_fonts(), &rich, None, "", 5.0, None, &TextStyle::default()).unwrap_err().to_string();
    assert!(e.contains("“stock”") && e.contains("the font Liberation Sans has no bold face"), "{e}");
    // Italic, which leans without a face of its own, is set.
    let italic = Rich {
        paragraphs: vec![paragraph(vec![run("Steel ", RunStyle::default()), run("stock", RunStyle { italic: true, ..RunStyle::default() })])],
    };
    let set = rich_set(&italic, None, None, &TextStyle::default());
    assert!(set.runs.iter().any(|r| r.text == "stock" && r.slant > 0.0));
}

/// R6: a superscript sits above the baseline and a subscript below it, both smaller.
#[test]
fn super_and_sub_sit_above_and_below_the_baseline_and_are_smaller() {
    let sup = RunStyle { baseline: Baseline::Super, ..RunStyle::default() };
    let sub = RunStyle { baseline: Baseline::Sub, ..RunStyle::default() };
    let rich = Rich { paragraphs: vec![paragraph(vec![run("x", RunStyle::default()), run("2", sup), run("y", RunStyle::default()), run("3", sub)])] };
    let set = rich_set(&rich, None, None, &TextStyle::default());
    let at = |t: &str| set.runs.iter().find(|r| r.text == t).unwrap();
    let (x, two, y, three) = (at("x"), at("2"), at("y"), at("3"));
    // Up the page is the baseline's left at the angle it is set at.
    let up = Vec2::new(-ANGLE.det_sin(), ANGLE.det_cos());
    let height = |r: &TextRun| dot(r.origin - x.origin, up);
    assert!((height(y)).abs() < 1e-9, "y back on the baseline");
    assert!((height(two) - 0.45 * 5.0).abs() < 1e-9, "the superscript is raised: {}", height(two));
    assert!((height(three) + 0.2 * 5.0).abs() < 1e-9, "the subscript is lowered: {}", height(three));
    for r in [two, three] {
        assert!((r.scale / x.scale - 0.65).abs() < 1e-12, "smaller");
    }
    // Each starts where the one before it ends.
    let along = Vec2::new(ANGLE.det_cos(), ANGLE.det_sin());
    let start = |r: &TextRun| dot(r.origin - x.origin, along);
    let end = |r: &TextRun| start(r) + r.glyphs.last().map(|g| g.x + g.advance).unwrap();
    assert!((start(two) - end(x)).abs() < 1e-9 && (start(y) - end(two)).abs() < 1e-9 && (start(three) - end(y)).abs() < 1e-9);
}

/// What any rich text must hold is checked before it is set.
#[test]
fn a_rich_text_out_of_bounds_is_refused() {
    let mut deep = Rich::plain("a");
    deep.paragraphs[0].indent = MAX_INDENT + 1;
    let mut spaced = Rich::plain("a");
    spaced.paragraphs[0].line_spacing = 0.0;
    let mut tiny = Rich::plain("a");
    tiny.paragraphs[0].runs[0].style.size_mm = Some(-1.0);
    let mut nan = Rich::plain("a");
    nan.paragraphs[0].runs[0].style.size_mm = Some(f64::NAN);
    let broken = Rich { paragraphs: vec![paragraph(vec![run("a\nb", RunStyle::default())])] };
    let many = Rich { paragraphs: vec![paragraph(vec![run("a", RunStyle::default()); MAX_RICH_RUNS + 1])] };
    let long = Rich::plain(&"x".repeat(MAX_PAPER_TEXT_CHARS + 1));
    for (what, rich) in [("indent", deep), ("spacing", spaced), ("size", tiny), ("nan", nan), ("break", broken), ("runs", many), ("long", long)] {
        assert!(rich.check().is_err(), "{what}");
        assert!(paper_rich_lines_in(&repo_fonts(), &rich, None, "", 5.0, None, &TextStyle::default()).is_err(), "{what} is not set");
    }
    assert!(
        Rgb::parse("#c01020") == Some(RED) && Rgb::parse("c01020").is_none() && Rgb::parse("#c0102").is_none() && Rgb::parse("#c01020ff").is_none()
    );
}

/// A list's marker stands at its indent and its text past it, on the first line only; numbers
/// count at one indent.
#[test]
fn a_list_paragraph_starts_with_its_marker() {
    let item =
        |text: &str, list: List, indent: u8| Paragraph { runs: vec![run(text, RunStyle::default())], align: None, list, indent, line_spacing: 1.0 };
    let rich = Rich { paragraphs: vec![item("one", List::Number, 0), item("two", List::Number, 0), item("dot", List::Bullet, 1)] };
    let set = rich_set(&rich, None, None, &TextStyle::default());
    let texts: Vec<&str> = set.runs.iter().map(|r| r.text.as_str()).collect();
    assert_eq!(texts, ["1.", "one", "2.", "two", "\u{2022}", "dot"]);
    let along = |r: &TextRun| dot(r.origin - AT, Vec2::new(ANGLE.det_cos(), ANGLE.det_sin()));
    assert!(along(&set.runs[0]).abs() < 1e-9 && (along(&set.runs[1]) - 1.5 * 5.0).abs() < 1e-9);
    assert!((along(&set.runs[4]) - 2.0 * 5.0).abs() < 1e-9 && (along(&set.runs[5]) - 3.5 * 5.0).abs() < 1e-9, "indented a step");
}

/// A lettered list counts as a numbered one does, in letters (a. to z., then aa.), restarting where
/// another list or another indent comes between; a number list beside it keeps its own count.
#[test]
fn a_lettered_list_counts_in_letters() {
    let item =
        |text: &str, list: List, indent: u8| Paragraph { runs: vec![run(text, RunStyle::default())], align: None, list, indent, line_spacing: 1.0 };
    let mut paragraphs: Vec<Paragraph<String>> = (0..28).map(|_| item("x", List::Letter, 0)).collect();
    paragraphs.extend([item("n", List::Number, 0), item("again", List::Letter, 0), item("in", List::Letter, 1)]);
    let set = rich_set(&Rich { paragraphs }, None, None, &TextStyle::default());
    let markers: Vec<&str> = set.runs.iter().map(|r| r.text.as_str()).filter(|t| t.ends_with('.')).collect();
    assert_eq!(&markers[..3], ["a.", "b.", "c."]);
    assert_eq!(&markers[25..28], ["z.", "aa.", "ab."]);
    assert_eq!(&markers[28..], ["1.", "a.", "a."], "a number between restarts the letters, and so does another indent");
    let saved = serde_json::to_string(&item("x", List::Letter, 0)).unwrap();
    assert!(saved.contains("\"list\":\"letter\""), "{saved}");
}

/// Random runs and styles: each is set or refused with a message, never a panic.
#[test]
fn hostile_rich_text_is_set_or_refused() {
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let pieces = ["", " ", "a", "Steel", "\u{30c6}", "\u{5e9}", "\u{1200}", "\t", "  x  ", "1e308", "\u{1f600}"];
    for _ in 0..60 {
        let mut paragraphs = Vec::new();
        for _ in 0..(next() % 4) {
            let mut runs = Vec::new();
            for _ in 0..(next() % 5) {
                let style = RunStyle {
                    bold: false,
                    italic: next() % 2 == 0,
                    underline: next() % 2 == 0,
                    strike: next() % 3 == 0,
                    baseline: [Baseline::Normal, Baseline::Super, Baseline::Sub][(next() % 3) as usize],
                    colour: (next() % 2 == 0).then_some(RED),
                    size_mm: [None, Some(2.5), Some(0.0), Some(1e9), Some(f64::INFINITY)][(next() % 5) as usize],
                };
                runs.push(run(pieces[(next() % pieces.len() as u64) as usize], style));
            }
            let list = [List::None, List::Bullet, List::Number, List::Letter][(next() % 4) as usize];
            paragraphs.push(Paragraph { runs, align: None, list, indent: (next() % 10) as u8, line_spacing: [1.0, 0.0, 2.0][(next() % 3) as usize] });
        }
        let rich = Rich { paragraphs };
        let wrap = [None, Some(20.0), Some(0.0), Some(-5.0)][(next() % 4) as usize];
        match paper_rich_lines_in(&repo_fonts(), &rich, None, "", 5.0, wrap, &TextStyle::default()) {
            Ok(lines) => {
                let _ = lines.set(AT, ANGLE).unwrap();
            }
            Err(e) => assert!(!e.to_string().is_empty()),
        }
    }
}
