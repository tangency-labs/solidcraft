use super::SYMBOLS;

/// Each symbol is offered once, and each has a name of its own that the app's text says in English.
#[test]
fn each_symbol_is_offered_once_with_a_name_of_its_own() {
    crate::i18n::install();
    for (at, (glyph, name)) in SYMBOLS.iter().enumerate() {
        assert!(SYMBOLS[..at].iter().all(|(g, n)| g != glyph && n != name), "{glyph} {name}");
        let said = solidcraft_ui_text::tr_by_id(name);
        assert!(!said.is_empty() && said != *name, "{name} has no text: {said:?}");
    }
}
