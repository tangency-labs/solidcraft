//! Shared package-catalog resolution for the host UI and the guest localization interface.
use std::collections::BTreeMap;

pub type Catalogs = BTreeMap<String, BTreeMap<String, String>>;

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
}
