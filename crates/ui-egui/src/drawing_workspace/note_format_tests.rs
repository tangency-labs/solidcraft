//! The note editor's format bar, row by row of the behaviour spec (#27221): each action on the
//! selection, on the next letters, and on the paragraphs it touches.

use super::*;
use solidcraft_engine::geom::cell::Source;
use solidcraft_engine::sketch::{Paragraph, Run};

fn plain(text: &str) -> Styled {
    let paragraphs = text
        .split('\n')
        .map(|line| Paragraph {
            runs: if line.is_empty() { Vec::new() } else { vec![Run { content: Part::Text(line.into()), style: RunStyle::default() }] },
            align: None,
            list: List::None,
            indent: 0,
            line_spacing: 1.0,
        })
        .collect();
    Styled::of(Rich { paragraphs })
}

/// The runs of paragraph `p` as (text, bold).
fn bold_runs(styled: &Styled, p: usize) -> Vec<(String, bool)> {
    styled.rich.paragraphs[p].runs.iter().map(|run| (field_name(&run.content), run.style.bold)).collect()
}

/// A1: a style goes on the selected letters only; set again on all of them, it comes off and the
/// runs join back into one.
#[test]
fn a_style_goes_on_the_selection_only_and_comes_off_again() {
    let mut s = plain("Deburr all edges");
    s.selection = 7..10;
    s.toggle(Toggle::Bold);
    assert_eq!(bold_runs(&s, 0), [("Deburr ".into(), false), ("all".into(), true), (" edges".into(), false)]);
    assert!(s.is_on(Toggle::Bold));
    s.toggle(Toggle::Bold);
    assert_eq!(bold_runs(&s, 0), [("Deburr all edges".into(), false)]);
    for toggle in [Toggle::Italic, Toggle::Underline, Toggle::Strike] {
        s.toggle(toggle);
        assert!(s.is_on(toggle), "{toggle:?}");
        s.toggle(toggle);
        assert!(!s.is_on(toggle), "{toggle:?}");
    }
    assert_eq!(s.text, "Deburr all edges", "styles never change the letters");
}

/// A2: with nothing selected, a style chosen is what the next letters typed take.
#[test]
fn with_nothing_selected_a_style_is_the_next_letters() {
    let mut s = plain("Deburr");
    s.selection = 6..6;
    s.toggle(Toggle::Bold);
    assert!(s.is_on(Toggle::Bold), "the bar shows the style chosen");
    assert_eq!(bold_runs(&s, 0), [("Deburr".into(), false)], "nothing typed yet, nothing changed");
    s.typed("Deburr ALL", 10);
    assert_eq!(bold_runs(&s, 0), [("Deburr".into(), false), (" ALL".into(), true)]);
}

/// A3: a text height per selection, from the presets or typed; a selection that shares one shows it.
#[test]
fn a_selection_takes_a_text_height_and_shows_the_one_it_shares() {
    let mut s = plain("M8 THRU");
    s.selection = 0..2;
    assert_eq!(s.size(), Some(None), "the drawing's own height");
    s.set_size(Some(5.0));
    assert_eq!(s.size(), Some(Some(5.0)));
    assert_eq!(s.rich.paragraphs[0].runs[0].style.size_mm, Some(5.0));
    assert_eq!(s.rich.paragraphs[0].runs[1].style.size_mm, None, "the rest keeps its own");
    assert!(SIZES_MM.contains(&5.0) && SIZES_MM.contains(&7.0) && SIZES_MM.contains(&3.5));
}

/// A4: a colour per selection, and Default takes it away again (nothing saved for it).
#[test]
fn a_selection_takes_a_colour_and_default_takes_it_away() {
    let mut s = plain("CAUTION hot");
    s.selection = 0..7;
    s.set_colour(Some(Rgb([200, 0, 0])));
    assert_eq!(s.colour(), Some(Some(Rgb([200, 0, 0]))));
    s.set_colour(None);
    assert_eq!(s.colour(), Some(None));
    assert_eq!(s.rich.paragraphs[0].runs.len(), 1, "back to one plain run");
}

/// A5: raised and lowered are one choice: raising a lowered selection raises it.
#[test]
fn raised_and_lowered_take_each_others_place() {
    let mut s = plain("x2");
    s.selection = 1..2;
    s.toggle(Toggle::Sub);
    assert!(s.is_on(Toggle::Sub) && !s.is_on(Toggle::Super));
    s.toggle(Toggle::Super);
    assert!(s.is_on(Toggle::Super) && !s.is_on(Toggle::Sub));
    assert_eq!(s.rich.paragraphs[0].runs[1].style.baseline, Baseline::Super);
}

/// A6: across mixed styles a button is off and the height and colour read as mixed.
#[test]
fn a_mixed_selection_shows_off_and_mixed() {
    let mut s = plain("one two");
    s.selection = 0..3;
    s.toggle(Toggle::Bold);
    s.set_size(Some(7.0));
    s.set_colour(Some(Rgb([0, 0, 255])));
    s.selection = 0..7;
    assert!(!s.is_on(Toggle::Bold));
    assert_eq!(s.size(), None);
    assert_eq!(s.colour(), None);
    // Bold on a mixed selection turns all of it on.
    s.toggle(Toggle::Bold);
    assert!(s.is_on(Toggle::Bold));
}

/// B1, B2, B3, B4: alignment, spacing, list and indent go to each paragraph the selection touches,
/// and to no other.
#[test]
fn paragraph_settings_go_to_the_paragraphs_touched() {
    let mut s = plain("one\ntwo\nthree");
    s.selection = 2..5; // "e\nt": the first two paragraphs
    s.set_align(Some(TextAlign::Center));
    s.set_spacing(1.5);
    s.set_list(List::Letter);
    s.indent(1);
    s.indent(1);
    s.indent(-1);
    for p in &s.rich.paragraphs[..2] {
        assert_eq!((p.align, p.line_spacing, p.list, p.indent), (Some(TextAlign::Center), 1.5, List::Letter, 1));
    }
    let third = &s.rich.paragraphs[2];
    assert_eq!((third.align, third.line_spacing, third.list, third.indent), (None, 1.0, List::None, 0));
    assert_eq!(s.paragraph(|p| p.list), Some(List::Letter));
    s.selection = 0..13;
    assert_eq!(s.paragraph(|p| p.list), None, "lists differ across the selection");
}

/// B4: an indent stays within 0 and the most there is.
#[test]
fn an_indent_stays_within_its_steps() {
    let mut s = plain("item");
    s.indent(-1);
    assert_eq!(s.rich.paragraphs[0].indent, 0);
    for _ in 0..20 {
        s.indent(1);
    }
    assert_eq!(s.rich.paragraphs[0].indent, MAX_INDENT);
}

/// B3: a list item taken away renumbers the rest; a line break in a list item makes another item.
#[test]
fn a_new_line_in_a_list_is_another_item() {
    let mut s = plain("first");
    s.set_list(List::Number);
    s.typed("first\nsecond", 12);
    assert_eq!(s.rich.paragraphs.len(), 2);
    assert!(s.rich.paragraphs.iter().all(|p| p.list == List::Number), "the new item keeps the list");
}

/// C4: a field is one piece in the box: its name taken in part takes the field, and it stays live.
#[test]
fn a_field_is_edited_as_one_piece() {
    let field = Part::Field { source: Source::Sheet, key: "number".into(), format: Default::default() };
    let rich = Rich {
        paragraphs: vec![Paragraph {
            runs: vec![
                Run { content: Part::Text("Sheet ".into()), style: RunStyle::default() },
                Run { content: field.clone(), style: RunStyle::default() },
            ],
            align: None,
            list: List::None,
            indent: 0,
            line_spacing: 1.0,
        }],
    };
    let name = field_name(&field);
    let mut s = Styled::of(rich);
    assert_eq!(s.text, format!("Sheet {name}"));
    s.selection = 8..9;
    s.toggle(Toggle::Bold);
    assert_eq!(s.rich.paragraphs[0].runs[1], Run { content: field, style: RunStyle { bold: true, ..RunStyle::default() } }, "the whole field");
    // One letter of its name deleted: the whole field goes.
    let shorter: String = s.text.chars().enumerate().filter(|(at, _)| *at != 8).map(|(_, letter)| letter).collect();
    s.typed(&shorter, 8);
    assert_eq!(s.text, "Sheet ");
}

/// C4: a field from the bar goes in at the caret whole, as a live field, styled as the text before it.
#[test]
fn a_field_goes_in_at_the_caret_whole() {
    let mut s = plain("Sheet  of 3");
    s.selection = 0..5;
    s.toggle(Toggle::Bold);
    s.selection = 6..6;
    let number = Part::Field { source: Source::Sheet, key: "number".into(), format: Default::default() };
    let name = field_name(&number);
    s.insert_field(number);
    assert_eq!(s.text, format!("Sheet {name} of 3"));
    let after = 6 + name.chars().count();
    assert_eq!(s.selection, after..after, "the caret after it");
    let runs = &s.rich.paragraphs[0].runs;
    let field = runs.iter().find(|run| matches!(run.content, Part::Field { .. })).expect("a field");
    assert_eq!(field.content, Part::Field { source: Source::Sheet, key: "number".into(), format: Default::default() });
    assert!(!field.style.bold, "styled as the space before it");
    for (source, name, keys) in FIELDS {
        for key in keys {
            assert!(solidcraft_engine::doc::drawing::fields::has_key(source, key), "{name}.{key}");
        }
    }
}

/// Every row of the Symbols and Fields menus stands for its own symbol or field, a group's row for
/// none, and no two rows share an id.
#[test]
fn every_menu_row_stands_for_its_own_symbol_or_field() {
    let symbols: Vec<_> = symbol_items().iter().map(|item| symbol_of(&item.id)).collect();
    let want: Vec<_> = super::super::text_symbols::SYMBOLS.iter().map(|(symbol, _)| Some(*symbol)).collect();
    assert_eq!(symbols, want);
    let groups = field_items();
    assert_eq!(groups.len(), FIELDS.len());
    let mut ids = std::collections::BTreeSet::new();
    for (group, (source, name, keys)) in groups.iter().zip(FIELDS) {
        assert_eq!(field_of(&group.id), None, "{name}: the group's own row");
        let fields: Vec<_> = group.children.iter().map(|item| field_of(&item.id)).collect();
        let want: Vec<_> = keys.iter().map(|key| Some(Part::Field { source, key: (*key).into(), format: Default::default() })).collect();
        assert_eq!(fields, want, "{name}");
        assert!(group.children.iter().all(|item| ids.insert(item.id.clone())), "{name}: an id twice");
    }
    for wrong in ["", "note_field:sheet:nothing", "note_field:nothing:number", "note_symbol:9999", "note_symbol:x"] {
        assert_eq!((symbol_of(wrong), field_of(wrong)), (None, None), "{wrong}");
    }
}

/// C5: a symbol from the palette goes in at the caret, or in place of the selection.
#[test]
fn a_symbol_goes_in_at_the_caret() {
    let mut s = plain("6.6 THRU");
    s.selection = 0..0;
    s.insert("Ø");
    assert_eq!((s.text.as_str(), s.selection.clone()), ("Ø6.6 THRU", 1..1));
    s.selection = 5..9;
    s.insert("↧ 12");
    assert_eq!(s.text, "Ø6.6 ↧ 12");
    assert!(super::super::text_symbols::SYMBOLS.iter().any(|(symbol, _)| *symbol == "Ø"));
}

/// Undo in the editor gives back what was there, not its letters: a deleted field is the field again, a
/// deleted word has its style, and a style, a list and a field put in are each taken back. Redo does them
/// again, until something else is done.
#[test]
fn undo_in_the_editor_gives_back_fields_and_styles() {
    let mut s = plain("Sheet ");
    s.selection = 6..6;
    s.insert_field(Part::Field { source: Source::Sheet, key: "number".into(), format: Default::default() });
    s.selection = 0..5;
    s.toggle(Toggle::Bold);
    s.set_list(List::Number);
    let whole = s.rich.clone();
    // The whole text deleted, as the box says it: no letters left.
    s.selection = 0..s.text.chars().count();
    s.typed("", 0);
    assert!(s.text.is_empty());
    assert!(s.undo(false));
    assert_eq!(s.rich, whole, "the field and the bold word are back");
    assert_eq!(s.text, format!("Sheet {}", field_name(&Part::Field { source: Source::Sheet, key: "number".into(), format: Default::default() })));
    assert!(s.undo(false) && s.rich.paragraphs[0].list == List::None, "the list");
    assert!(s.undo(false) && !s.rich.paragraphs[0].runs[0].style.bold, "the bold");
    assert!(s.undo(false) && s.text == "Sheet ", "the field put in");
    assert!(!s.undo(false), "nothing more");
    for _ in 0..3 {
        assert!(s.undo(true));
    }
    assert_eq!(s.rich, whole, "done again");
    s.selection = 0..5;
    s.toggle(Toggle::Italic);
    assert!(!s.undo(true), "something else done: nothing to do again");
}

/// Letters typed one after another are undone a word at a time, and a caret moved between them ends the word.
#[test]
fn typing_is_undone_a_word_at_a_time() {
    let mut s = plain("");
    for (i, _) in "ab cd".char_indices() {
        s.typed(&"ab cd"[..=i], i + 1);
        s.selection = i + 1..i + 1;
    }
    assert!(s.undo(false));
    assert_eq!(s.text, "ab ");
    assert!(s.undo(false));
    assert_eq!(s.text, "");
    assert!(!s.undo(false));
}

/// A selection of only a line's end has the style there, not a mixed one.
#[test]
fn a_selected_line_end_has_the_style_there() {
    let mut s = plain("ab\ncd");
    s.selection = 0..2;
    s.set_size(Some(5.0));
    s.selection = 2..3;
    assert_eq!(s.size(), Some(Some(5.0)));
}
