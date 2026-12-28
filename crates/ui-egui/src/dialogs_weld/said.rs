//! The builder's own sentences in the user's language, found by their English words: those without a kind of their own
//! ([`solidcraft_engine::doc::weld_build::WeldNotice::Curved`], a groove's), and why a weld does not build. Each English text
//! `ui.weld.notice.said_*` is the builder's, word for word, a length with its unit as one value; a sentence worded otherwise
//! stays English, which `the_builder_s_sentences_are_told_in_the_user_s_language_h76` finds.

use solidcraft_ui_text::Locale;
use std::sync::OnceLock;

/// `text`, one of the builder's as the panel shows it, in `language`: as it is in English, and where the panel has no words for it.
pub(super) fn told(text: &str, language: Locale) -> String {
    if language.catalog().id.starts_with("en") {
        return text.to_owned();
    }
    said(text, language).unwrap_or_else(|| text.to_owned())
}

/// One or more of the builder's sentences in `language`; `None` where one of them has no text here.
pub(super) fn said(text: &str, language: Locale) -> Option<String> {
    sentences(text, language, texts())
}

/// `error`, a weld command's or the weld library's refusal, in `language` and without the command's name before it; `None` where it
/// is another command's, has no text here, or the language is English.
pub(crate) fn refused(error: &str, language: Locale) -> Option<String> {
    let own = error.strip_prefix("invalid parameters for `weld.").and_then(|rest| rest.split_once("`: ")).map(|(_, words)| words);
    by_command(own.or_else(|| error.contains("weld library").then_some(error))?, language)
}

/// `words`, what a weld command tells or refuses (texts `ui.weld.command.*`, word for word as the command's) or the builder does,
/// in `language`; `None` as for [`refused`].
pub(crate) fn by_command(words: &str, language: Locale) -> Option<String> {
    static COMMANDS: OnceLock<Vec<(String, String)>> = OnceLock::new();
    if language.catalog().id.starts_with("en") {
        return None;
    }
    sentences(words, language, COMMANDS.get_or_init(|| read("ui.weld.command."))).or_else(|| said(words, language))
}

/// English texts by key.
type Texts = &'static [(String, String)];

/// One or more sentences of `of` in `language`; `None` where one of them is not there.
fn sentences(text: &str, language: Locale, of: Texts) -> Option<String> {
    whole(text, language, of).or_else(|| {
        text.match_indices(". ").find_map(|(i, _)| {
            let (first, rest) = (whole(&text[..=i], language, of)?, sentences(&text[i + 2..], language, of)?);
            Some(format!("{first} {rest}"))
        })
    })
}

/// `text` as one text of `of`, its values put in `language` where they have a text there too.
fn whole(text: &str, language: Locale, of: Texts) -> Option<String> {
    // (the panel's English is American, the builder's is not)
    let text = text.replace("centre to centre", "center to center").replace("modelled", "modeled");
    let (id, values) = of.iter().find_map(|(id, english)| Some((id, values(english, &text)?)))?;
    let mut words = Vec::with_capacity(values.len());
    for (name, value) in values {
        match sentences(value, language, of) {
            Some(value) => words.push((name, value)),
            // (what follows a side's name is the notice itself: half of it in English is no use)
            None if name == "said" => return None,
            None => words.push((name, value.to_owned())),
        }
    }
    let words: Vec<(&str, &str)> = words.iter().map(|(name, value)| (*name, value.as_str())).collect();
    Some(language.format(id, &words))
}

/// The English texts of the weld's notices.
fn texts() -> Texts {
    static TEXTS: OnceLock<Vec<(String, String)>> = OnceLock::new();
    TEXTS.get_or_init(|| read("ui.weld.notice."))
}

/// The English texts whose key begins with `prefix`, the one with most words of its own first.
fn read(prefix: &str) -> Vec<(String, String)> {
    let mut texts = Vec::new();
    solidcraft_ui_text::each_english_message(|id, text| {
        if id.starts_with(prefix) {
            texts.push((id.to_owned(), text.to_owned()));
        }
    });
    let own = |text: &str| text.split('{').map(|part| part.split_once('}').map_or(part, |(_, own)| own).len()).sum::<usize>();
    texts.sort_by_cached_key(|(id, text)| (std::cmp::Reverse(own(text)), id.clone()));
    texts
}

/// How far the length goes that `text` begins with, its unit too, where more follows after a space: "1.50 mm" of "1.50 mm AWS
/// D1.1:2025 allows". None where it begins with none.
fn length(text: &str) -> Option<usize> {
    let (number, after) = text.split_once(' ')?;
    let (unit, _) = after.split_once(' ')?;
    (number.parse::<f64>().is_ok() && matches!(unit, "mm" | "cm" | "m" | "in" | "ft")).then_some(number.len() + 1 + unit.len())
}

/// The values that make `english`, a text with `{names}`, into `text`; `None` when none do. A value is no more than one sentence,
/// but for the `{said}` after a side's name.
fn values<'a>(english: &'a str, text: &'a str) -> Option<Vec<(&'a str, &'a str)>> {
    let (start, mut english) = english.split_at(english.find('{').unwrap_or(english.len()));
    let mut rest = text.strip_prefix(start)?;
    let mut values = Vec::new();
    while let Some((name, after)) = english.strip_prefix('{').and_then(|named| named.split_once('}')) {
        let (words, next) = after.split_at(after.find('{').unwrap_or(after.len()));
        let end = if next.is_empty() {
            rest.strip_suffix(words)?.len()
        } else {
            length(rest).filter(|_| words == " ").or_else(|| rest.find(words))?
        };
        let value = &rest[..end];
        if value.is_empty() || (name != "said" && value.contains(". ")) {
            return None;
        }
        values.push((name, value));
        rest = &rest[end + words.len()..];
        english = next;
    }
    rest.is_empty().then_some(values)
}
