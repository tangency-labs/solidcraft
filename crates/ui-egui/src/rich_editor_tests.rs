use solidcraft_engine::geom::cell::{Format, Part, Source};
use solidcraft_engine::sketch::{List, Paragraph, Rich, Run, RunStyle, TextAlign};

use super::*;

fn text(t: &str) -> Part {
    Part::Text(t.into())
}

fn mass() -> Part {
    Part::Field { source: Source::Component, key: "mass".into(), format: Format::default() }
}

fn sheet() -> Part {
    Part::Field { source: Source::Sheet, key: "number".into(), format: Format::default() }
}

/// The names the tests' fields show as.
fn name(part: &Part) -> String {
    match part {
        Part::Field { key, .. } if key == "mass" => "(Mass)".into(),
        Part::Field { key, .. } if key == "number" => "(Sheet)".into(),
        _ => "(?)".into(),
    }
}

fn plain() -> RunStyle {
    RunStyle::default()
}

fn bold() -> RunStyle {
    RunStyle { bold: true, ..RunStyle::default() }
}

fn paragraph(runs: Vec<Run<Part>>) -> Paragraph<Part> {
    Paragraph { runs, align: None, list: List::None, indent: 0, line_spacing: 1.0 }
}

fn run(content: Part, style: RunStyle) -> Run<Part> {
    Run { content, style }
}

/// "Mass: (Mass) kg" on one line, then "Sheet (Sheet)", the word Mass in bold.
fn two_lines() -> Rich<Part> {
    Rich {
        paragraphs: vec![
            paragraph(vec![run(text("Mass"), bold()), run(text(": "), plain()), run(mass(), plain()), run(text(" kg"), plain())]),
            paragraph(vec![run(text("Sheet "), plain()), run(sheet(), plain())]),
        ],
    }
}

/// The box shows each field as its name, one character a letter, and the paragraphs a line apart.
#[test]
fn the_box_shows_fields_by_name_and_paragraphs_a_line_apart() {
    assert_eq!(shown(&two_lines(), &name), "Mass: (Mass) kg\nSheet (Sheet)");
    assert_eq!(shown(&Rich { paragraphs: vec![paragraph(Vec::new()), paragraph(Vec::new())] }, &name), "\n");
}

/// Typing inside text takes the style of the letter before it, and the caret follows what was typed.
#[test]
fn typing_takes_the_style_before_it() {
    let edited = typed(&two_lines(), &name, "Masss: (Mass) kg\nSheet (Sheet)", 5, None);
    assert_eq!(shown(&edited.text, &name), "Masss: (Mass) kg\nSheet (Sheet)");
    assert_eq!(edited.caret, 5);
    assert_eq!(edited.text.paragraphs[0].runs[0], run(text("Masss"), bold()), "typed in the bold word: bold");
    // At a paragraph's start, the style of what follows.
    let edited = typed(&two_lines(), &name, "XMass: (Mass) kg\nSheet (Sheet)", 1, None);
    assert_eq!(edited.text.paragraphs[0].runs[0], run(text("XMass"), bold()));
    // A style chosen before typing (bold toggled with nothing selected) wins.
    let edited = typed(&two_lines(), &name, "Mass: (Mass) kg!\nSheet (Sheet)", 16, Some(bold()));
    assert_eq!(edited.text.paragraphs[0].runs.last(), Some(&run(text("!"), bold())));
}

/// A repeated letter typed is placed at the caret, not at the first place the texts differ.
#[test]
fn a_repeated_letter_goes_where_the_caret_is() {
    let one = Rich { paragraphs: vec![paragraph(vec![run(text("aa"), plain()), run(text("a"), bold())])] };
    let edited = typed(&one, &name, "aaaa", 4, None);
    assert_eq!(edited.text.paragraphs[0].runs, vec![run(text("aa"), plain()), run(text("aa"), bold())], "typed after the bold a");
    // Typed before the same letter: it goes at the caret, after the plain a and before the bold
    // one, so it is plain (the box alone can't tell which a was typed; the caret can).
    let two = Rich { paragraphs: vec![paragraph(vec![run(text("a"), plain()), run(text("a"), bold())])] };
    let edited = typed(&two, &name, "aaa", 2, None);
    assert_eq!(edited.text.paragraphs[0].runs, vec![run(text("aa"), plain()), run(text("a"), bold())], "typed between the two");
    assert_eq!(edited.caret, 2);
}

/// A field is one piece: deleting any letter of its name deletes the whole field, and the caret
/// stands where it was.
#[test]
fn deleting_into_a_field_deletes_the_whole_field() {
    // Backspace at the end of "(Mass)".
    let edited = typed(&two_lines(), &name, "Mass: (Mass kg\nSheet (Sheet)", 11, None);
    assert_eq!(shown(&edited.text, &name), "Mass:  kg\nSheet (Sheet)");
    assert_eq!(edited.caret, 6);
    // A selection from inside the field to the end of the line.
    let edited = typed(&two_lines(), &name, "Mass: (Ma\nSheet (Sheet)", 9, None);
    assert_eq!(shown(&edited.text, &name), "Mass: \nSheet (Sheet)");
    assert_eq!(edited.caret, 6);
}

/// Text typed inside a field's name goes after the field, which stays whole.
#[test]
fn typing_inside_a_field_goes_after_it() {
    let edited = typed(&two_lines(), &name, "Mass: (MaXss) kg\nSheet (Sheet)", 10, None);
    assert_eq!(shown(&edited.text, &name), "Mass: (Mass)X kg\nSheet (Sheet)");
    assert_eq!(edited.caret, 13);
    assert_eq!(edited.text.paragraphs[0].runs[2], run(mass(), plain()));
}

/// Enter splits a paragraph, the new one taking the paragraph's own settings; deleting the break
/// joins them, keeping the first one's.
#[test]
fn a_line_break_splits_a_paragraph_and_deleting_it_joins_them() {
    let mut rich = two_lines();
    rich.paragraphs[0].align = Some(TextAlign::Center);
    rich.paragraphs[1].list = List::Bullet;
    let split = typed(&rich, &name, "Mass: \n(Mass) kg\nSheet (Sheet)", 7, None);
    assert_eq!(split.text.paragraphs.len(), 3);
    assert_eq!(split.text.paragraphs[1].align, Some(TextAlign::Center), "the new paragraph takes its settings");
    assert_eq!(split.caret, 7);
    let joined = typed(&rich, &name, "Mass: (Mass) kgSheet (Sheet)", 15, None);
    assert_eq!(joined.text.paragraphs.len(), 1);
    assert_eq!((joined.text.paragraphs[0].align, joined.text.paragraphs[0].list), (Some(TextAlign::Center), List::None), "the first one's settings");
    assert_eq!(shown(&joined.text, &name), "Mass: (Mass) kgSheet (Sheet)");
}

/// A field goes in at the caret, or in place of the selection, styled as the text before it, and
/// the caret goes after it.
#[test]
fn a_field_goes_in_at_the_caret_or_over_the_selection() {
    let edited = insert_field(&two_lines(), &name, 4..4, mass());
    assert_eq!(shown(&edited.text, &name), "Mass(Mass): (Mass) kg\nSheet (Sheet)");
    assert_eq!(edited.caret, 10);
    assert_eq!(edited.text.paragraphs[0].runs[1], run(mass(), bold()));
    let edited = insert_field(&two_lines(), &name, 13..15, sheet());
    assert_eq!(shown(&edited.text, &name), "Mass: (Mass) (Sheet)\nSheet (Sheet)");
    // A caret inside a field's name puts the new one after it.
    let edited = insert_field(&two_lines(), &name, 8..8, sheet());
    assert_eq!(shown(&edited.text, &name), "Mass: (Mass)(Sheet) kg\nSheet (Sheet)");
}

/// A style is set over a selection, splitting runs at its ends and joining runs that end up alike;
/// what the selection holds says which toggles are on.
#[test]
fn a_style_set_over_a_selection_splits_and_joins_runs() {
    let edited = restyle(&two_lines(), &name, 2..13, |s| s.bold = true);
    assert_eq!(
        edited.paragraphs[0].runs,
        vec![run(text("Mass: "), bold()), run(mass(), bold()), run(text(" "), bold()), run(text("kg"), plain())],
        "Ma and ss: join the bold Mass; the field keeps its own run"
    );
    assert!(styles_in(&edited, &name, 0..12).iter().all(|s| s.bold));
    assert!(!styles_in(&edited, &name, 0..15).iter().all(|s| s.bold), "kg isn't bold");
    // Nothing selected: the style the next letter typed takes.
    assert_eq!(styles_in(&two_lines(), &name, 2..2), vec![bold()]);
    // Clearing it back gives the runs as they were.
    let cleared = restyle(&edited, &name, 2..13, |s| s.bold = false);
    assert_eq!(cleared.paragraphs[0].runs[0], run(text("Ma"), bold()));
    assert_eq!(cleared.paragraphs[0].runs[1], run(text("ss: "), plain()));
}

/// Paragraph settings go on every paragraph the selection touches.
#[test]
fn paragraph_settings_go_on_each_paragraph_the_selection_touches() {
    assert_eq!(paragraphs_in(&two_lines(), &name, 3..3), 0..1);
    assert_eq!(paragraphs_in(&two_lines(), &name, 3..18), 0..2);
    let set = set_paragraphs(&two_lines(), &name, 3..18, |p| p.list = List::Number);
    assert!(set.paragraphs.iter().all(|p| p.list == List::Number));
    let one = set_paragraphs(&two_lines(), &name, 17..17, |p| p.indent = 2);
    assert_eq!(one.paragraphs.iter().map(|p| p.indent).collect::<Vec<_>>(), [0, 2]);
}

/// Each stretch of the box in one style, and whether it is a field, for colouring the box.
#[test]
fn the_box_is_coloured_by_stretches_of_one_style() {
    let spans = spans(&two_lines(), &name);
    let want = [
        (0..4, bold(), false),
        (4..6, plain(), false),
        (6..12, plain(), true),
        (12..15, plain(), false),
        (15..16, plain(), false),
        (16..22, plain(), false),
        (22..29, plain(), true),
    ];
    let got: Vec<_> = spans.iter().map(|s| (s.chars.clone(), s.style, s.field)).collect();
    assert_eq!(got, want);
}

/// What the model makes always passes the rich text's own rules, and plain text round-trips.
#[test]
fn what_it_makes_keeps_the_rich_texts_rules() {
    let edited = typed(&two_lines(), &name, "", 0, None);
    assert_eq!(shown(&edited.text, &name), "");
    assert_eq!(edited.text.paragraphs.len(), 1);
    assert!(edited.text.check_shape().is_ok());
    let line = Rich { paragraphs: vec![paragraph(vec![run(text("a"), plain())])] };
    let edited = typed(&line, &name, "a\n\nb", 4, None);
    assert_eq!(shown(&edited.text, &name), "a\n\nb");
    assert!(edited.text.paragraphs[1].runs.is_empty(), "an empty paragraph has no runs");
}
