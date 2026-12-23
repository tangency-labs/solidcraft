//! The finish field (#20114): free text for a part's finish, with a short list of common finishes
//! to pick from beside it. Picking only fills the field in; what is typed is kept as it is, and
//! nothing checks it against the list. The Design Properties window and the Bill of Materials
//! panel both edit a finish through [`editor`].

use crate::ui_kit;
use solidcraft_engine::paper_words::COMMON_FINISHES;
use solidcraft_ui_text::tr_by_id;

/// The common finishes in the current language, in the order the list shows them.
pub fn common() -> impl Iterator<Item = &'static str> {
    COMMON_FINISHES.iter().map(|id| tr_by_id(id))
}

/// The common finishes as they are written into a design (what a pick stores), in the list's order:
/// in reading order, as the language's catalog holds them. [`common`] is what the list draws: a
/// right-to-left line comes back in display order, as egui has no bidirectional layout (see
/// `solidcraft_ui_text::bidi`), and stored that way it would read backwards everywhere else. A
/// message the language lacks reads in English, as it does on screen.
pub fn common_values() -> Vec<String> {
    common_values_in(solidcraft_ui_text::locale())
}

/// [`common_values`] in `locale`. Read through `Locale::reading`, not the catalog's JSON, which a
/// release build leaves out for every language but English and the right-to-left ones.
fn common_values_in(locale: solidcraft_ui_text::Locale) -> Vec<String> {
    let english = solidcraft_ui_text::Locale::for_language("en");
    COMMON_FINISHES.iter().map(|id| locale.reading(id).or_else(|| english.reading(id)).unwrap_or(id).to_string()).collect()
}

/// The finish's text field with its pick list at the right. Returns whether the text changed.
/// `id` keeps the list's state apart from other finish fields.
pub fn editor(ui: &mut egui::Ui, id: &str, value: &mut String, text_field: impl FnOnce(&mut egui::Ui, &mut String, &str) -> (bool, bool)) -> bool {
    let was = value.clone();
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui_kit::compact_dropdown_menu(ui, ("sc_finish_common", id), tr!("ui.finish.pick"), |ui| {
            for (i, (finish, stored)) in common().zip(common_values()).enumerate() {
                let option = ui_kit::list_picker(ui, &format!("finish_common_{i}"), finish, *value == stored);
                crate::scenario::publish_handle(&format!("dialog:Finish:{finish}"), option.rect.center());
                if option.clicked() {
                    *value = stored;
                    ui.close();
                }
            }
        });
        text_field(ui, value, "");
    });
    *value != was
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The list offers distinct, single-line, ordinary text, so a pick is always a finish the design
    /// can hold (`metadata::check_text`) and the same one never shows twice.
    #[test]
    fn the_common_finishes_are_distinct_text_a_design_can_hold() {
        crate::i18n::install();
        let _language = solidcraft_ui_text::scope("en");
        let all: Vec<&str> = common().collect();
        assert!(all.len() >= 6, "{all:?}");
        let mut seen = std::collections::BTreeSet::new();
        for finish in &all {
            assert!(!finish.is_empty() && !finish.starts_with("ui.finish."), "a message is missing: {finish}");
            assert!(finish.trim() == *finish && !finish.contains('\n'), "{finish}");
            assert!(solidcraft_engine::doc::metadata::check_text("finish", finish).is_ok(), "{finish}");
            assert!(seen.insert(*finish), "{finish} twice");
        }
        assert!(all.contains(&"Powder coat, RAL 9005, matt"), "a black powder coat is on the list");
    }

    /// Steel for outdoor work is often hot-dip galvanized: the list offers it beside zinc plating,
    /// in English and in a language that translates it.
    #[test]
    fn hot_dip_galvanized_is_a_common_finish() {
        crate::i18n::install();
        let english = common_values_in(solidcraft_ui_text::Locale::for_language("en"));
        let zinc = english.iter().position(|f| f == "Zinc plate, clear").unwrap();
        assert_eq!(english.get(zinc + 1).map(String::as_str), Some("Hot-dip galvanized"));
        let german = common_values_in(solidcraft_ui_text::Locale::for_language("de"));
        assert_eq!(german.get(zinc + 1).map(String::as_str), Some("Feuerverzinkt"));
    }

    /// No two finishes have the same words, in one language or in two, so a drawing always knows which one a
    /// design has (`paper_words::finish`). Each pair that shares them is named.
    #[test]
    fn no_two_common_finishes_share_their_words_in_any_language() {
        crate::i18n::install();
        let mut said = std::collections::BTreeMap::new();
        let mut shared = Vec::new();
        for catalog in crate::i18n::LOCALES {
            for id in COMMON_FINISHES {
                let Some(words) = solidcraft_ui_text::Locale::new(catalog).reading(id) else { continue };
                let (other, language) = *said.entry(words).or_insert((id, catalog.id));
                if other != id {
                    shared.push(format!("{words}: {other} in {language} and {id} in {}", catalog.id));
                }
            }
        }
        assert!(said.len() > 150 && shared.is_empty(), "{} words; {shared:#?}", said.len());
    }

    /// A pick stores the finish in reading order, as a catalog holds it, not as the window draws it
    /// (right-to-left lines are drawn in display order, as egui has no bidirectional layout): a
    /// design opened in another language, or printed, must read right. Hebrew and Arabic have the
    /// finishes in their own script.
    #[test]
    fn a_picked_finish_is_stored_in_reading_order_in_a_right_to_left_language() {
        crate::i18n::install();
        for language in ["he", "ar"] {
            let _language = solidcraft_ui_text::scope(language);
            let catalog = solidcraft_ui_text::locale().catalog();
            let english = solidcraft_ui_text::Locale::for_language("en").catalog();
            let stored = common_values();
            assert_eq!(stored.len(), COMMON_FINISHES.len());
            let mut shown_differs = false;
            for (id, value) in COMMON_FINISHES.iter().zip(&stored) {
                let reading = catalog.messages().get(*id).or_else(|| english.messages().get(*id)).unwrap();
                assert_eq!(value, reading, "{language} {id}");
                shown_differs |= tr_by_id(id) != reading;
            }
            assert!(shown_differs, "{language}: some finish is drawn in display order, or this test proves nothing");
        }
    }

    /// A release build embeds no JSON for most languages and reads them from their tables. A pick
    /// there still stores the finish in the language the list shows, and a finish saved in that
    /// language still shows as picked: German read as a release build reads it gives the same
    /// finishes as its JSON, not the English ones.
    #[test]
    fn a_picked_finish_is_stored_in_the_shown_language_when_the_catalog_has_no_json() {
        static GERMAN_AS_RELEASED: solidcraft_ui_text::Catalog =
            solidcraft_ui_text::Catalog::numbered("de", "Deutsch", "", include_bytes!(concat!(env!("OUT_DIR"), "/locales/de.tbl.z")));
        crate::i18n::install();
        let released = common_values_in(solidcraft_ui_text::Locale::new(&GERMAN_AS_RELEASED));
        let with_json = common_values_in(solidcraft_ui_text::Locale::for_language("de"));
        let english = common_values_in(solidcraft_ui_text::Locale::for_language("en"));
        assert_eq!(released, with_json);
        assert_ne!(released, english, "German has the finishes in German, or this test proves nothing");
    }
}
