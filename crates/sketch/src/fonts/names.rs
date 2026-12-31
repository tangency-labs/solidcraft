//! What a font calls its family in other languages. A Chinese, Japanese or Korean font commonly
//! has two names, its own and an English one: people know the first, designs keep the second.

use ttf_parser::Language;
use ttf_parser::name::Table;
use ttf_parser::name_id;

/// The languages fonts name themselves in, as `ttf_parser` calls them, by the app's language tag.
const LANGUAGES: &[(&str, &str)] = &[
    ("ar", "Arabic"),
    ("bg", "Bulgarian"),
    ("bs", "Bosnian"),
    ("ca", "Catalan"),
    ("cs", "Czech"),
    ("da", "Danish"),
    ("de", "German"),
    ("el", "Greek"),
    ("es", "Spanish"),
    ("eu", "Basque"),
    ("fi", "Finnish"),
    ("fr", "French"),
    ("gl", "Galician"),
    ("he", "Hebrew"),
    ("hi", "Hindi"),
    ("hr", "Croatian"),
    ("hu", "Hungarian"),
    ("id", "Indonesian"),
    ("it", "Italian"),
    ("ja", "Japanese"),
    ("ka", "Georgian"),
    ("ko", "Korean"),
    ("lo", "Lao"),
    ("lv", "Latvian"),
    ("ms", "Malay"),
    ("nb", "Norwegian"),
    ("nl", "Dutch"),
    ("pl", "Polish"),
    ("pt", "Portuguese"),
    ("ro", "Romanian"),
    ("ru", "Russian"),
    ("sk", "Slovak"),
    ("sr", "Serbian"),
    ("sv", "Swedish"),
    ("tr", "Turkish"),
    ("uk", "Ukrainian"),
    ("vi", "Vietnamese"),
    ("zh", "Chinese"),
];

/// The names a family's font gives it, by language, beside the one designs keep.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct OtherNames(Vec<(Language, String)>);

impl OtherNames {
    /// The names in a font's name table, `family` being the one designs keep. The family record
    /// comes before the typographic one, as it does for that name, so a language that calls the
    /// family by that same name keeps it. An English name is there to be searched for: the lists
    /// show `family` in English.
    pub(super) fn read(table: &Table, family: &str) -> Self {
        let mut found: Vec<(Language, String)> = Vec::new();
        for id in [name_id::FAMILY, name_id::TYPOGRAPHIC_FAMILY] {
            for record in table.names.into_iter().filter(|record| record.name_id == id) {
                let language = record.language();
                let Some(text) = record.to_string() else { continue };
                let text = text.trim();
                let nothing_new = text == family && matches!(language.primary_language(), "English" | "Unknown");
                let known = nothing_new || found.iter().any(|(l, t)| *l == language && t == text);
                if !text.is_empty() && !known && super::check_family(text).is_ok() {
                    found.push((language, text.to_owned()));
                }
            }
        }
        Self(found)
    }

    /// The name for the app's `language`, a tag such as `ja` or `zh-TW`: the one for its region
    /// when the font has it, otherwise the first one in that language.
    pub(super) fn in_language(&self, language: &str) -> Option<&str> {
        let tag = language.split('-').next()?;
        let (_, wanted) = LANGUAGES.iter().find(|(known, _)| *known == tag)?;
        let regions: &[&str] = match language {
            "pt-BR" => &["Brazil"],
            "pt-PT" => &["Portugal"],
            "zh" => &["People's Republic of China", "Singapore"],
            "zh-TW" => &["Taiwan", "Hong Kong S.A.R.", "Macao S.A.R."],
            _ => &[],
        };
        let mut names = self.0.iter().filter(|(l, _)| l.primary_language().split(' ').next() == Some(*wanted));
        let first = names.clone().next();
        let (_, name) = names.find(|(l, _)| regions.contains(&l.region())).or(first)?;
        Some(name)
    }

    /// Does one of the names hold `query`, given in lower case?
    pub(super) fn contain(&self, query: &str) -> bool {
        self.0.iter().any(|(_, name)| name.to_lowercase().contains(query))
    }
}
