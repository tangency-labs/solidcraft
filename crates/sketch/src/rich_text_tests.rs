//! Rich text (#19012): saved with its defaults left out, and set on paper by the rule plain text is
//! set by. Fonts are the repository's own, never the computer's.

use cad_geom::det::{DetMath, hypot};
use std::path::PathBuf;

use cad_values::Vec2;
use solidcraft_geom::Vec2Geom as _;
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
            assert!(unstyled.runs.iter().all(|run| run.ink.is_none()) && unstyled.strokes.is_empty());
            // One colour over every run takes the styled way, a piece a line.
            let mut red = Rich::plain(text);
            for r in red.paragraphs.iter_mut().flat_map(|p| p.runs.iter_mut()) {
                r.style = coloured(RED);
            }
            let set = rich_set(&red, None, wrap, &style);
            same_on_paper(&plain, &set, text);
            assert!(set.runs.iter().all(|run| run.ink == Some(RED)), "{text:?}: every run red");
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
    assert_eq!(set.runs.iter().map(|run| run.ink).collect::<Vec<_>>(), [Some(RED), Some(BLUE), Some(RED)]);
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

/// R5: a bold run in a family with no bold face is set, in the font's own letters drawn thicker: a font
/// beside the plain one's, and nothing moves.
#[test]
fn a_bold_run_without_a_bold_face_is_drawn_thicker() {
    let bold = RunStyle { bold: true, ..RunStyle::default() };
    let rich = Rich { paragraphs: vec![paragraph(vec![run("Steel ", RunStyle::default()), run("stock", bold)])] };
    let set = rich_set(&rich, None, None, &TextStyle::default());
    let of = |text: &str| set.runs.iter().find(|r| r.text.trim() == text).unwrap();
    assert_ne!(of("Steel").font, of("stock").font);
    assert_eq!(set.fonts.len(), 2);
    let plain = rich_set(&coloured_in("Steel stock", |i| i > 5), None, None, &TextStyle::default());
    let last = |set: &RichSet| set.runs.iter().map(|r| r.origin.x + r.reach()).fold(0.0, f64::max);
    assert!((last(&set) - last(&plain)).abs() < 1e-6, "as wide as it was");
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

/// General notes: 1, a, b, 2. A list goes on after the list inside it and after a line indented under its
/// item; a line as deep as it that is no item of it ends it.
#[test]
fn a_list_goes_on_after_a_list_inside_it() {
    let item =
        |text: &str, list: List, indent: u8| Paragraph { runs: vec![run(text, RunStyle::default())], align: None, list, indent, line_spacing: 1.0 };
    let (number, letter, none) = (List::Number, List::Letter, List::None);
    let markers = |items: &[(List, u8)]| {
        let paragraphs = items.iter().map(|(list, indent)| item("x", *list, *indent)).collect();
        let set = rich_set(&Rich { paragraphs }, None, None, &TextStyle::default());
        set.runs.iter().map(|r| r.text.clone()).filter(|t| t != "x").collect::<Vec<_>>()
    };
    assert_eq!(markers(&[(number, 0), (letter, 1), (letter, 1), (number, 0), (letter, 1), (number, 0)]), ["1.", "a.", "b.", "2.", "a.", "3."]);
    assert_eq!(markers(&[(number, 0), (none, 1), (number, 0)]), ["1.", "2."], "a line under the item");
    assert_eq!(markers(&[(number, 1), (none, 1), (number, 1)]), ["1.", "1."], "a line beside it ends it");
    assert_eq!(markers(&[(number, 1), (number, 0), (number, 1)]), ["1.", "1.", "1."], "a shallower item ends it");
}

/// From "10." a marker is wider than the usual room: the whole list's text stands clear of its widest
/// marker, all in one line, on either side; a short list stands where it always did.
#[test]
fn a_lists_text_stands_clear_of_its_widest_marker() {
    let item = |text: &str| Paragraph { list: List::Number, ..paragraph(vec![run(text, RunStyle::default())]) };
    let set = |text: &str, count: usize| {
        let lines = rich_lines(&Rich { paragraphs: vec![item(text); count] }, None, None, &TextStyle::default());
        lines.set(Vec2::ZERO, 0.0).unwrap().unwrap().runs
    };
    for count in [2, 12, 120] {
        let runs = set("x", count);
        let starts: Vec<f64> = runs.iter().filter(|r| r.text == "x").map(|r| r.origin.x).collect();
        assert!(starts.len() == count && starts.iter().all(|x| (x - starts[0]).abs() < 1e-9), "{count}: one line of text starts");
        let widest = runs.iter().filter(|r| r.text != "x").map(|r| r.origin.x + r.reach()).fold(0.0, f64::max);
        assert!(widest + 0.2 * 5.0 < starts[0], "{count}: markers to {widest}, text from {}", starts[0]);
        assert_eq!((starts[0] - 7.5).abs() < 1e-9, count == 2, "{count}: text from {}", starts[0]);
    }
    let runs = set("\u{5d0}", 12);
    let text = runs.iter().filter(|r| r.text == "\u{5d0}").map(|r| r.origin.x + r.reach()).fold(f64::MIN, f64::max);
    let marker = runs.iter().filter(|r| r.text.ends_with('.')).map(|r| r.origin.x).fold(f64::MAX, f64::min);
    assert!(text < marker, "right to left: text to {text}, markers from {marker}");
}

/// The font a note's Chinese characters take is the whole note's, whichever line or word is styled: kana
/// anywhere makes them Japanese. With a font of each kind to choose from, under the names the search knows.
#[test]
fn styling_a_word_changes_no_other_lines_font() {
    let folder = std::env::temp_dir().join(format!("solidcraft-rich-han-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let gothic = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts/biz-udp-gothic/BIZUDPGothic-Regular.ttf");
    let mut bytes = std::fs::read(gothic).unwrap();
    std::fs::write(folder.join("meiryo.ttc"), &bytes).unwrap();
    bytes.extend([0; 4]); // another file, so another font on paper
    std::fs::write(folder.join("msyh.ttc"), &bytes).unwrap();
    let dirs = [folder.clone()];
    let (first, second) = ("\u{7a74}\u{5f84}\u{306f}", "\u{6750}\u{6599}");
    let font = |rich: &Rich<String>| {
        let lines = paper_rich_lines_in(&dirs, rich, None, "", 5.0, None, &TextStyle::default()).unwrap();
        lines.set(Vec2::ZERO, 0.0).unwrap().unwrap().runs.iter().find(|r| r.text == second).unwrap().font
    };
    let plain = Rich::plain(&format!("{first}\n{second}"));
    let mut styled = plain.clone();
    styled.paragraphs[0].runs[0].style.underline = true;
    let (as_plain, as_styled, alone) = (font(&plain), font(&styled), font(&Rich::plain(second)));
    let _ = std::fs::remove_dir_all(&folder);
    assert_ne!(as_plain, alone, "with no kana the characters are Chinese, in the other font");
    assert_eq!(as_plain, as_styled);
}

/// `text` with its characters in `red` coloured, which changes no letter's shape or size.
fn coloured_in(text: &str, red: impl Fn(usize) -> bool) -> Rich<String> {
    let runs = text.chars().enumerate().map(|(i, ch)| run(&ch.to_string(), if red(i) { coloured(RED) } else { RunStyle::default() }));
    Rich { paragraphs: vec![paragraph(runs.collect())] }
}

/// What differs between a line set plain and the same line with some of it coloured: nothing, when each
/// letter has the same shape at the same place.
fn moved(text: &str, red: impl Fn(usize) -> bool) -> Option<String> {
    let base = TextStyle::default();
    let plain = glyphs(&paper_lines_in(&repo_fonts(), text, None, "", 5.0, None, &base).unwrap().set(AT, ANGLE).unwrap()?.0);
    let mut styled = glyphs(&rich_set(&coloured_in(text, red), None, None, &base).runs);
    if plain.len() != styled.len() {
        return Some(format!("{text:?}: {} glyphs, {} when coloured", plain.len(), styled.len()));
    }
    for (font, id, at) in plain {
        let found = styled.iter().position(|(f, i, p)| (*f, *i) == (font, id) && p.dist(at) < 1e-6);
        let Some(found) = found else { return Some(format!("{text:?}: glyph {id} at {at:?} is not there when coloured")) };
        styled.swap_remove(found);
    }
    None
}

/// Colouring part of a line moves nothing and changes no letter, whichever way it reads: a word, one
/// letter of a joined Arabic word, a mark's letter, a number and punctuation in right-to-left text.
#[test]
fn colouring_part_of_a_line_moves_nothing() {
    let shalom = "\u{5e9}\u{5dc}\u{5d5}\u{5dd}";
    let salaam = "\u{633}\u{644}\u{645} \u{643}\u{62a}\u{628} 12.5 (\u{628}\u{62a})";
    let lines = [
        "Break all edges".to_string(),
        format!("{shalom} abc {shalom}"),
        format!("Plan {shalom}, 12 {shalom}."),
        salaam.to_string(),
        format!("M10 {salaam} THRU"),
        "\u{5e9}\u{5c1}\u{5b8}\u{5dc}\u{5d5}\u{5b9}\u{5dd}".to_string(),
    ];
    for line in &lines {
        let count = line.chars().count();
        for red in 0..count {
            assert_eq!(moved(line, |i| i == red), None, "letter {red}");
            assert_eq!(moved(line, |i| i >= red), None, "from letter {red}");
        }
    }
}

/// Words of an Arabic line stand from right to left when one of them is bold, as they do when none is.
#[test]
fn a_bold_word_keeps_its_place_in_a_right_to_left_line() {
    let (first, second, third) = ("\u{5d0}\u{5d0} ", "\u{5d1}\u{5d1}", " \u{5d2}\u{5d2}");
    let red = coloured(RED);
    let rich = Rich { paragraphs: vec![paragraph(vec![run(first, RunStyle::default()), run(second, red), run(third, RunStyle::default())])] };
    let set = rich_set(&rich, None, None, &TextStyle::default());
    let along = |ch: char| {
        let run = set.runs.iter().find(|r| r.text.contains(ch)).unwrap();
        dot(run.origin - AT, Vec2::new(ANGLE.det_cos(), ANGLE.det_sin()))
    };
    assert!(along('\u{5d2}') < along('\u{5d1}') && along('\u{5d1}') < along('\u{5d0}'), "the first word at the right");
    let drawn: String = set.runs.iter().filter(|r| r.ink == Some(RED)).map(|r| r.text.as_str()).collect();
    assert_eq!(drawn, second);
}

/// A letter is in one style: a mark given another colour takes its letter's, and so does the consonant a
/// virama binds to the one before it.
#[test]
fn a_letter_with_its_marks_is_in_one_style() {
    use crate::rich_text::one_letter;
    assert!(one_letter(Some('\u{5e9}'), '\u{5c1}'), "a Hebrew point");
    assert!(one_letter(Some('\u{915}'), '\u{93f}'), "a vowel sign");
    assert!(one_letter(Some('\u{915}'), '\u{94d}') && one_letter(Some('\u{94d}'), '\u{937}'), "a conjunct");
    assert!(!one_letter(Some('\u{915}'), '\u{937}') && !one_letter(None, '\u{94d}') && !one_letter(Some('\u{94d}'), ' '));
    let set = rich_set(&coloured_in("\u{5e9}\u{5c1}\u{5dc}", |i| i == 1), None, None, &TextStyle::default());
    assert!(set.runs.iter().all(|r| r.ink.is_none()), "{:?}", set.runs);
}

/// A paragraph with its own alignment lines up in the text's box, as wide as its wrap or as its widest
/// line; with no paragraph set another way, every line starts where it did.
#[test]
fn a_paragraphs_own_alignment_lines_up_in_the_box() {
    let aligned = |text: &str, align| Paragraph { align, ..paragraph(vec![run(text, coloured(RED))]) };
    let starts = |base: TextAlign, wrap: Option<f64>| {
        let rich = Rich {
            paragraphs: vec![aligned("a much wider line", None), aligned("ab", Some(TextAlign::Center)), aligned("cd", Some(TextAlign::Right))],
        };
        let lines = rich_lines(&rich, None, wrap, &TextStyle { align: base, ..TextStyle::default() });
        let set = lines.set(Vec2::ZERO, 0.0).unwrap().unwrap();
        let at = |text: &str| set.runs.iter().find(|r| r.text.starts_with(text)).unwrap().origin.x;
        ([at("a much"), at("ab"), at("cd")], lines.lines.iter().map(|(_, w)| *w).collect::<Vec<_>>(), lines.span.unwrap())
    };
    for (base, wrap) in [(TextAlign::Left, None), (TextAlign::Left, Some(120.0)), (TextAlign::Center, Some(120.0)), (TextAlign::Right, None)] {
        let (at, widths, (left, right)) = starts(base, wrap);
        let width = wrap.unwrap_or(widths[0]);
        assert!((right - left - width).abs() < 1e-9, "{base:?} {wrap:?}");
        let anchor = match base {
            TextAlign::Left => left,
            TextAlign::Center => (left + right) / 2.0,
            TextAlign::Right => right,
        };
        assert!(anchor.abs() < 1e-9, "the box stands at the text's anchor: {anchor}");
        assert!((at[1] + widths[1] / 2.0 - (left + right) / 2.0).abs() < 1e-9, "centred in the box");
        assert!((at[2] + widths[2] - right).abs() < 1e-9, "at the box's right");
    }
    let same = Rich { paragraphs: vec![aligned("wide line", None), aligned("ab", None)] };
    assert_eq!(rich_lines(&same, None, Some(120.0), &TextStyle::default()).span, None);
}

/// Japanese and Chinese break inside their box, styled as plain, a list's text beside its marker; and a text
/// saved before that keeps the lines it had.
#[test]
fn japanese_and_chinese_wrap_in_their_box() {
    for text in ["すべての角を面取りすること。バリ、かえりなきこと", "未注倒角均为一毫米，去除毛刺。", "部品SC-1042Aの穴径は12.5mm（貫通）とする"]
    {
        let style = TextStyle { breaks: LineBreaks::ByScript, ..TextStyle::default() };
        let plain = |style: &TextStyle| paper_lines_in(&repo_fonts(), text, None, "", 5.0, Some(40.0), style).unwrap();
        let wrapped = plain(&style);
        assert!(wrapped.lines.len() > 2 && wrapped.lines.iter().all(|(_, width)| *width <= 40.0), "{:?}", wrapped.lines);
        assert_eq!(wrapped.lines.iter().map(|(line, _)| line.as_str()).collect::<String>(), text);
        let red = |style: &TextStyle| rich_lines(&coloured_in(text, |i| i % 3 == 0), None, Some(40.0), style);
        let said = |lines: &[(String, f64)]| lines.iter().map(|(line, _)| line.clone()).collect::<Vec<_>>();
        assert_eq!(said(&red(&style).lines), said(&wrapped.lines), "colours move no break");
        let before = TextStyle::default();
        assert_eq!((said(&plain(&before).lines), said(&red(&before).lines)), (vec![text.to_string()], vec![text.to_string()]));
        // Every byte is still accounted for, so the text copied from a PDF is the text typed.
        wrapped.set_with_flow(AT, ANGLE).unwrap();
    }
}

/// A right-to-left list has its markers at the right, its text to their left, and lines up on the right
/// unless it is given an alignment.
#[test]
fn a_right_to_left_list_has_its_markers_at_the_right() {
    let item = |text: &str| Paragraph { list: List::Number, ..paragraph(vec![run(text, coloured(RED))]) };
    let rich = Rich { paragraphs: vec![item("\u{5d0}\u{5d0}\u{5d0}"), item("\u{5d1}")] };
    let lines = rich_lines(&rich, None, None, &TextStyle::default());
    let set = lines.set(Vec2::ZERO, 0.0).unwrap().unwrap();
    let run = |text: &str| set.runs.iter().find(|r| r.text == text).unwrap();
    let end = |r: &TextRun| r.origin.x + r.reach();
    for (marker, text) in [("1.", "\u{5d0}\u{5d0}\u{5d0}"), ("2.", "\u{5d1}")] {
        assert!(end(run(text)) < run(marker).origin.x, "{marker} is right of its text");
        assert!((end(run(marker)) - lines.span.unwrap().1).abs() < 0.5, "{marker} at the right of the box");
    }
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

mod random {
    use proptest::prelude::*;

    use super::*;

    fn styled_run() -> impl Strategy<Value = Run<String>> {
        let size = prop_oneof![Just(None), (1.0f64..12.0).prop_map(Some)];
        let baseline = prop_oneof![3 => Just(Baseline::Normal), 1 => Just(Baseline::Super), 1 => Just(Baseline::Sub)];
        ("[a-z ]{0,14}", any::<[bool; 3]>(), size, baseline).prop_map(|(text, [italic, underline, red], size_mm, baseline)| {
            run(&text, RunStyle { italic, underline, baseline, size_mm, colour: red.then_some(RED), ..RunStyle::default() })
        })
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 64, failure_persistence: None, ..ProptestConfig::default() })]

        /// However it is styled, a wrapped text has no line past its width but one that is a single
        /// word, keeps every letter in order, and stands at finite places, each run in its colour.
        #[test]
        fn a_wrapped_text_keeps_to_its_width(runs in proptest::collection::vec(styled_run(), 1..6), wrap in 4.0f64..120.0) {
            let rich = Rich { paragraphs: vec![paragraph(runs)] };
            let lines = rich_lines(&rich, None, Some(wrap), &TextStyle::default());
            for (text, width) in &lines.lines {
                prop_assert!(width.is_finite() && *width >= 0.0);
                prop_assert!(*width <= wrap + 1e-6 || !text.trim().contains(' '), "{:?} is {} wide in {}", text, width, wrap);
            }
            let letters = |text: &str| text.chars().filter(|c| *c != ' ').collect::<String>();
            prop_assert_eq!(lines.lines.iter().map(|(text, _)| letters(text)).collect::<String>(), letters(&rich.text()));
            if let Some(set) = lines.set(AT, ANGLE).unwrap() {
                prop_assert!(set.runs.iter().all(|r| r.origin.is_finite() && r.scale > 0.0 && (r.ink.is_none() || r.ink == Some(RED))));
                prop_assert!(set.strokes.iter().all(|s| s.a.is_finite() && s.b.is_finite() && s.width > 0.0));
                let red = |rich: &Rich<String>| rich.paragraphs[0].runs.iter().filter(|r| r.style.colour.is_some()).map(|r| letters(&r.content)).collect::<String>();
                let drawn: String = set.runs.iter().filter(|r| r.ink.is_some()).map(|r| letters(&r.text)).collect();
                prop_assert_eq!(drawn, red(&rich));
            }
        }

        /// Whatever a line says, in Latin, Hebrew, Arabic, digits and punctuation, colouring any part of it
        /// moves no letter and changes none. (A lam and an alef make one letter together, so no text has both.)
        #[test]
        fn colouring_moves_nothing(line in "[a-c \u{5d0}-\u{5d3}\u{628}\u{62a}\u{633}\u{645}0-9().,/-]{1,18}", red in any::<u32>()) {
            prop_assert_eq!(moved(&line, |i| red >> (i % 32) & 1 == 1), None);
        }
    }
}
