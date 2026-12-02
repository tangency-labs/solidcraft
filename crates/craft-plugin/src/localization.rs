//! Shared package-catalog resolution for the host UI and the guest localization interface.
use std::collections::BTreeMap;

pub type Catalogs = BTreeMap<String, BTreeMap<String, String>>;

/// Whether any catalog in the language fallback chain contains `key`.
pub fn contains(catalogs: &Catalogs, language: &str, key: &str) -> bool {
    let has = |tag: &str| catalogs.iter().any(|(candidate, catalog)| candidate.eq_ignore_ascii_case(tag) && catalog.contains_key(key));
    has(language) || language.split_once('-').is_some_and(|(base, _)| has(base)) || has("en")
}

/// Resolve a message only when a source string or a translation exists.
pub fn translate_optional(catalogs: &Catalogs, language: &str, key: &str, default: Option<&str>) -> Option<String> {
    if contains(catalogs, language, key) { Some(translate(catalogs, language, key, default)) } else { default.map(str::to_owned) }
}

/// Resolve exact locale, base language, English, caller's source text, then the key itself.
pub fn translate(catalogs: &Catalogs, language: &str, key: &str, default: Option<&str>) -> String {
    let lookup = |tag: &str| catalogs.iter().find(|(candidate, _)| candidate.eq_ignore_ascii_case(tag)).and_then(|(_, catalog)| catalog.get(key));
    lookup(language)
        .or_else(|| language.split_once('-').and_then(|(base, _)| lookup(base)))
        .or_else(|| lookup("en"))
        .map(String::as_str)
        .or(default)
        .unwrap_or(key)
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_language_base_language_and_default_fallback_are_shared() {
        let catalogs = BTreeMap::from([
            ("en".into(), BTreeMap::from([("english-only".into(), "Hello".into())])),
            ("pt".into(), BTreeMap::from([("greeting".into(), "Olá".into()), ("base-only".into(), "Base".into())])),
            ("pt-BR".into(), BTreeMap::from([("greeting".into(), "Oi".into())])),
        ]);
        assert_eq!(translate(&catalogs, "pt-BR", "greeting", Some("Hello")), "Oi");
        assert_eq!(translate(&catalogs, "pt-BR", "base-only", Some("Source")), "Base");
        assert_eq!(translate(&catalogs, "pt-BR", "english-only", Some("Source")), "Hello");
        assert_eq!(translate(&catalogs, "pt-BR", "missing", Some("Source")), "Source");
        assert_eq!(translate(&catalogs, "pt-BR", "missing", None), "missing");
        assert_eq!(translate(&catalogs, "ja", "greeting", Some("Hello")), "Hello");
    }

    #[test]
    fn english_fallback_precedes_default_and_key() {
        let catalogs = BTreeMap::from([("en".into(), BTreeMap::from([("greeting".into(), "Hello".into())]))]);
        assert_eq!(translate(&catalogs, "fr-CA", "greeting", Some("Bonjour source")), "Hello");
        assert_eq!(translate(&catalogs, "fr-CA", "other", Some("source")), "source");
        assert_eq!(translate(&catalogs, "fr-CA", "other", None), "other");
    }

    #[test]
    fn optional_messages_hide_only_when_source_and_fallbacks_are_absent() {
        let catalogs = BTreeMap::from([
            ("pt".into(), BTreeMap::from([("contextual".into(), "Base".into())])),
            ("en".into(), BTreeMap::from([("english".into(), "English".into())])),
        ]);
        assert_eq!(translate_optional(&catalogs, "pt-BR", "contextual", None).as_deref(), Some("Base"));
        assert_eq!(translate_optional(&catalogs, "pt-BR", "english", Some("Source")).as_deref(), Some("English"));
        assert_eq!(translate_optional(&catalogs, "pt-BR", "missing", Some("Source")).as_deref(), Some("Source"));
        assert_eq!(translate_optional(&catalogs, "pt-BR", "missing", None), None);
    }
}
