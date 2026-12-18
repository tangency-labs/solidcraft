use solidcraft_geom::cell::{Format, Source};
use solidcraft_sketch::{Baseline, Rgb};

use super::*;

fn text(t: &str) -> Part {
    Part::Text(t.into())
}

fn field(key: &str) -> Part {
    Part::Field { source: Source::Sheet, key: key.into(), format: Format::default() }
}

/// Plain contents a note may hold: line breaks at either end, between fields and in a row, text
/// parts side by side, and none at all.
fn plain_contents() -> Vec<Content> {
    vec![
        Content(vec![]),
        Content(vec![text("Break all edges")]),
        Content(vec![text("a\nb")]),
        Content(vec![text("\n")]),
        Content(vec![text("a\n\nb")]),
        Content(vec![text("a\n"), text("b")]),
        Content(vec![text("a"), text("b")]),
        Content(vec![field("number"), text("\nof "), field("count")]),
        Content(vec![text("Sheet "), field("number"), text("\n")]),
        Content(vec![field("number"), text("\n"), field("count")]),
        Content(vec![text("")]),
    ]
}

/// N2: content with no style saves as the plain content it is, the same bytes as before styles,
/// and reads back part for part.
#[test]
fn an_unstyled_content_saves_as_the_plain_content_it_is() {
    for content in plain_contents() {
        let rich = RichContent::plain(&content);
        assert!(rich.is_unstyled());
        assert_eq!(rich.parts(), content, "{content:?}");
        let saved = serde_json::to_string(&rich).unwrap();
        assert_eq!(saved, serde_json::to_string(&content).unwrap(), "{content:?}");
        let read: RichContent = serde_json::from_str(&saved).unwrap();
        assert_eq!(read, rich);
        assert_eq!(read.parts(), content);
    }
}

/// N2: unstyled paragraphs made any other way (as an editor makes them, a field at a break, no
/// empty runs) are kept in the one plain form, so they equal the plain content they say.
#[test]
fn unstyled_paragraphs_are_kept_as_the_plain_content_they_say() {
    let p = |runs: Vec<Part>| Paragraph {
        runs: runs.into_iter().map(|content| Run { content, style: RunStyle::default() }).collect(),
        align: None,
        list: List::None,
        indent: 0,
        line_spacing: 1.0,
    };
    let paragraphs = Rich { paragraphs: vec![p(vec![field("number")]), p(vec![field("count")])] };
    let made = RichContent::new(paragraphs.clone());
    let plain = RichContent::plain(&Content(vec![field("number"), text("\n"), field("count")]));
    assert_eq!(made, plain);
    // Read from the paragraphs' own saved form too (a file may hold it): the same one plain form.
    let read: RichContent = serde_json::from_str(&serde_json::to_string(&paragraphs).unwrap()).unwrap();
    assert_eq!(read, plain, "read unstyled paragraphs are kept in the plain form");
    assert_eq!(
        serde_json::to_string(&made).unwrap(),
        r#"[{"field":{"source":"sheet","key":"number","format":{"unit":null,"decimals":null}}},{"text":"\n"},{"field":{"source":"sheet","key":"count","format":{"unit":null,"decimals":null}}}]"#
    );
}

fn styled() -> RichContent {
    let bold = RunStyle { bold: true, ..RunStyle::default() };
    let red = RunStyle { colour: Some(Rgb([200, 16, 16])), baseline: Baseline::Super, size_mm: Some(2.5), ..RunStyle::default() };
    RichContent::new(Rich {
        paragraphs: vec![
            Paragraph {
                runs: vec![Run { content: text("Material: "), style: RunStyle::default() }, Run { content: field("material"), style: bold }],
                align: None,
                list: List::None,
                indent: 0,
                line_spacing: 1.0,
            },
            Paragraph { runs: vec![Run { content: text("Ra 1.6"), style: red }], align: None, list: List::Bullet, indent: 1, line_spacing: 1.5 },
        ],
    })
}

/// A styled content saves its paragraphs, only what is set, and reads back as saved, the same
/// bytes again; what it says is its parts with the paragraphs a line apart.
#[test]
fn a_styled_content_saves_its_paragraphs_and_reads_back() {
    let rich = styled();
    assert!(!rich.is_unstyled());
    let saved = serde_json::to_string(&rich).unwrap();
    assert_eq!(
        saved,
        r##"[{"runs":[{"content":{"text":"Material: "}},{"content":{"field":{"source":"sheet","key":"material","format":{"unit":null,"decimals":null}}},"style":{"bold":true}}]},{"runs":[{"content":{"text":"Ra 1.6"},"style":{"baseline":"super","colour":"#c81010","size_mm":2.5}}],"list":"bullet","indent":1,"line_spacing":1.5}]"##
    );
    let read: RichContent = serde_json::from_str(&saved).unwrap();
    assert_eq!(read, rich);
    assert_eq!(serde_json::to_string(&read).unwrap(), saved);
    assert_eq!(rich.parts(), Content(vec![text("Material: "), field("material"), text("\nRa 1.6")]));
    assert_eq!(rich.check(), Ok(()));
}

/// The parts a plain content's rules count are the joined ones: a style change is no new part.
#[test]
fn a_style_change_is_no_new_part() {
    let runs: Vec<Run<Part>> = (0..100).map(|i| Run { content: text("ab"), style: RunStyle { bold: i % 2 == 0, ..RunStyle::default() } }).collect();
    let rich = RichContent::new(Rich { paragraphs: vec![Paragraph { runs, align: None, list: List::None, indent: 0, line_spacing: 1.0 }] });
    assert_eq!(rich.parts().0.len(), 100);
    assert_eq!(rich.joined(), Content(vec![text(&"ab".repeat(100))]));
    assert!(rich.joined().validate().is_ok());
}

/// N3: a broken content is refused with a sentence, never read part way: an unknown key in either
/// form, a line break inside a styled run, too many paragraphs or runs, a bad style.
#[test]
fn a_broken_content_is_refused() {
    let read = |json: &str| serde_json::from_str::<RichContent>(json).map(|r| r.check());
    for broken in [
        r#"[{"text":"a","bold":true}]"#,
        r#"[{"runs":[],"columns":2}]"#,
        r#"[{"runs":[{"content":{"text":"a"},"font":"x"}]}]"#,
        r#"[{"runs":[{"content":{"text":"a"},"style":{"blink":true}}]}]"#,
        r#"[{"runs":[{"content":{"text":"a"},"style":{"colour":"red"}}]}]"#,
        r#"[{"runs":[{"content":{"words":"a"}}]}]"#,
        r#"{"text":"a"}"#,
        r#""a""#,
    ] {
        let e = read(broken).expect_err(broken).to_string();
        assert!(e.contains("its content is its text and fields, or paragraphs of styled runs of them"), "{broken}: {e}");
    }
    let styled_break = r#"[{"runs":[{"content":{"text":"a\nb"},"style":{"bold":true}}]}]"#;
    assert_eq!(read(styled_break).unwrap(), Err("a run holds no line break: a break starts the next paragraph".to_string()));
    let many = format!("[{}]", vec![r#"{"runs":[{"content":{"text":"a"},"style":{"bold":true}}]}"#; 257].join(","));
    assert_eq!(read(&many).unwrap(), Err("a rich text holds at most 256 paragraphs".to_string()));
    let deep = r#"[{"runs":[{"content":{"text":"a"}}],"indent":9}]"#;
    assert_eq!(read(deep).unwrap(), Err("a paragraph is indented at most 8 steps".to_string()));
}
