//! SolidCraft's message catalogs and the adapters that read its own names and engine messages.
//! The message machinery (lookup, labels, substitution, the language choice) is the shared
//! `solidcraft_ui_text` crate; [`install`] hands it these catalogs at startup.

use solidcraft_ui_text::{Catalog, Locale};

mod mesh_messages;

/// A catalog's JSON, for the tests that read it (the catalogs' coverage and wording). The app
/// reads every catalog but English from its table (`build.rs`, `numbered_tables`), embedded
/// deflated and inflated when it is first read, so outside tests the JSON is left out of the
/// program. A right-to-left catalog's table holds the lines in display order, so it has a second
/// one in reading order (`with_reading`) for what a design stores.
macro_rules! json {
    ($locale:literal) => {
        if cfg!(test) { include_str!(concat!(env!("OUT_DIR"), "/locales/", $locale, ".json")) } else { "" }
    };
}

/// The Hindi table. The web build leaves it out, since it never reads it: no web font has
/// Devanagari, so `Locale::for_language` gives English for `hi` there (`NO_WEB_FONT`).
#[cfg(not(target_arch = "wasm32"))]
const HINDI_TABLE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/locales/hi.tbl.z"));
#[cfg(target_arch = "wasm32")]
const HINDI_TABLE: &[u8] = &[];

static ENGLISH: Catalog = Catalog::numbered(
    "en",
    "English (US)",
    include_str!(concat!(env!("OUT_DIR"), "/locales/en.json")),
    include_bytes!(concat!(env!("OUT_DIR"), "/locales/en.tbl.z")),
);
static ARABIC: Catalog = Catalog::numbered("ar", "العربية", json!("ar"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/ar.tbl.z")))
    .with_reading(include_bytes!(concat!(env!("OUT_DIR"), "/locales/ar.reading.tbl.z")));
static BULGARIAN: Catalog = Catalog::numbered("bg", "Български", json!("bg"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/bg.tbl.z")));
static BOSNIAN: Catalog = Catalog::numbered("bs", "Bosanski", json!("bs"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/bs.tbl.z")));
static CATALAN: Catalog = Catalog::numbered("ca", "Català", json!("ca"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/ca.tbl.z")));
static CZECH: Catalog = Catalog::numbered("cs", "Čeština", json!("cs"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/cs.tbl.z")));
static DANISH: Catalog = Catalog::numbered("da", "Dansk", json!("da"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/da.tbl.z")));
static GERMAN: Catalog = Catalog::numbered("de", "Deutsch", json!("de"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/de.tbl.z")));
static GREEK: Catalog = Catalog::numbered("el", "Ελληνικά", json!("el"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/el.tbl.z")));
/// English in UK spelling: only the messages whose spelling differs; the rest are English's.
static ENGLISH_UK: Catalog =
    Catalog::numbered("en-GB", "English (UK)", json!("en-GB"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/en-GB.tbl.z")));
static SPANISH: Catalog = Catalog::numbered("es", "Español (España)", json!("es"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/es.tbl.z")));
static BASQUE: Catalog = Catalog::numbered("eu", "Euskara", json!("eu"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/eu.tbl.z")));
static PERSIAN: Catalog = Catalog::numbered("fa", "فارسی", json!("fa"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/fa.tbl.z")))
    .with_reading(include_bytes!(concat!(env!("OUT_DIR"), "/locales/fa.reading.tbl.z")));
static FINNISH: Catalog = Catalog::numbered("fi", "Suomi", json!("fi"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/fi.tbl.z")));
static FRENCH: Catalog = Catalog::numbered("fr", "Français", json!("fr"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/fr.tbl.z")));
static GALICIAN: Catalog = Catalog::numbered("gl", "Galego", json!("gl"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/gl.tbl.z")));
static HEBREW: Catalog = Catalog::numbered("he", "עברית", json!("he"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/he.tbl.z")))
    .with_reading(include_bytes!(concat!(env!("OUT_DIR"), "/locales/he.reading.tbl.z")));
static HINDI: Catalog = Catalog::numbered("hi", "हिन्दी", json!("hi"), HINDI_TABLE);
static CROATIAN: Catalog = Catalog::numbered("hr", "Hrvatski", json!("hr"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/hr.tbl.z")));
static HUNGARIAN: Catalog = Catalog::numbered("hu", "Magyar", json!("hu"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/hu.tbl.z")));
static INDONESIAN: Catalog = Catalog::numbered("id", "Bahasa Indonesia", json!("id"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/id.tbl.z")));
static ITALIAN: Catalog = Catalog::numbered("it", "Italiano", json!("it"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/it.tbl.z")));
static JAPANESE: Catalog = Catalog::numbered("ja", "日本語", json!("ja"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/ja.tbl.z")));
static GEORGIAN: Catalog = Catalog::numbered("ka", "ქართული", json!("ka"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/ka.tbl.z")));
static KOREAN: Catalog = Catalog::numbered("ko", "한국어", json!("ko"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/ko.tbl.z")));
static LAO: Catalog = Catalog::numbered("lo", "ພາສາລາວ", json!("lo"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/lo.tbl.z")));
static LATVIAN: Catalog = Catalog::numbered("lv", "Latviešu", json!("lv"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/lv.tbl.z")));
static MALAY: Catalog = Catalog::numbered("ms", "Bahasa Melayu", json!("ms"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/ms.tbl.z")));
static NORWEGIAN: Catalog = Catalog::numbered("nb", "Norsk bokmål", json!("nb"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/nb.tbl.z")));
static DUTCH: Catalog = Catalog::numbered("nl", "Nederlands", json!("nl"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/nl.tbl.z")));
static POLISH: Catalog = Catalog::numbered("pl", "Polski", json!("pl"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/pl.tbl.z")));
static PORTUGUESE_BR: Catalog =
    Catalog::numbered("pt-BR", "Português (Brasil)", json!("pt-BR"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/pt-BR.tbl.z")));
static PORTUGUESE_PT: Catalog =
    Catalog::numbered("pt-PT", "Português (Portugal)", json!("pt-PT"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/pt-PT.tbl.z")));
static ROMANIAN: Catalog = Catalog::numbered("ro", "Română", json!("ro"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/ro.tbl.z")));
static RUSSIAN: Catalog = Catalog::numbered("ru", "Русский", json!("ru"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/ru.tbl.z")));
static SLOVAK: Catalog = Catalog::numbered("sk", "Slovenčina", json!("sk"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/sk.tbl.z")));
static SERBIAN: Catalog = Catalog::numbered("sr", "Српски", json!("sr"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/sr.tbl.z")));
/// Serbian in Latin script: the Cyrillic catalog transliterated at build time (`build.rs`).
static SERBIAN_LATIN: Catalog =
    Catalog::numbered("sr-Latn", "Srpski (latinica)", json!("sr-Latn"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/sr-Latn.tbl.z")));
static SWEDISH: Catalog = Catalog::numbered("sv", "Svenska", json!("sv"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/sv.tbl.z")));
static TURKISH: Catalog = Catalog::numbered("tr", "Türkçe", json!("tr"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/tr.tbl.z")));
static UKRAINIAN: Catalog = Catalog::numbered("uk", "Українська", json!("uk"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/uk.tbl.z")));
static VIETNAMESE: Catalog = Catalog::numbered("vi", "Tiếng Việt", json!("vi"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/vi.tbl.z")));
static CHINESE: Catalog = Catalog::numbered("zh", "中文", json!("zh"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/zh.tbl.z")));
static CHINESE_TRADITIONAL: Catalog =
    Catalog::numbered("zh-TW", "繁體中文", json!("zh-TW"), include_bytes!(concat!(env!("OUT_DIR"), "/locales/zh-TW.tbl.z")));
/// English first (the fallback), then by language id, one per line so that adding a language
/// doesn't edit a line another addition edits.
#[rustfmt::skip]
pub const LOCALES: &[&Catalog] = &[
    &ENGLISH,
    &ARABIC,
    &BULGARIAN,
    &BOSNIAN,
    &CATALAN,
    &CZECH,
    &DANISH,
    &GERMAN,
    &GREEK,
    &ENGLISH_UK,
    &SPANISH,
    &BASQUE,
    &PERSIAN,
    &FINNISH,
    &FRENCH,
    &GALICIAN,
    &HEBREW,
    &HINDI,
    &CROATIAN,
    &HUNGARIAN,
    &INDONESIAN,
    &ITALIAN,
    &JAPANESE,
    &GEORGIAN,
    &KOREAN,
    &LAO,
    &LATVIAN,
    &MALAY,
    &NORWEGIAN,
    &DUTCH,
    &POLISH,
    &PORTUGUESE_BR,
    &PORTUGUESE_PT,
    &ROMANIAN,
    &RUSSIAN,
    &SLOVAK,
    &SERBIAN,
    &SERBIAN_LATIN,
    &SWEDISH,
    &TURKISH,
    &UKRAINIAN,
    &VIETNAMESE,
    &CHINESE,
    &CHINESE_TRADITIONAL,
];

/// Install SolidCraft's catalogs for every lookup, and how the kit's tree rows show labels: once,
/// at startup, before the first message is read. Calling it again does nothing.
pub fn install() {
    // This crate's own tests read English whatever the PC's language (#10297): the shared crate
    // only sees `cfg!(test)` in its own tests. Pinned before installing, so no test thread reads
    // the OS language in between.
    #[cfg(test)]
    solidcraft_ui_text::pin_system_language();
    solidcraft_ui_text::install(LOCALES);
    crate::ui_kit::install_row_names(row_name);
}

/// How the kit's tree rows show a label: a given name with [`tr_name`], any other with [`tr_dyn`].
fn row_name(label: &str, name: bool) -> String {
    if name { tr_name(label) } else { tr_dyn(label) }
}

/// The names SolidCraft gives and the engine messages it shows, translated with a [`Locale`].
pub trait LocaleNames {
    /// A name someone gave (a body, sketch, component, …): shown as typed, even when it matches
    /// a UI label ("Fillet", "Boss"); only the default names are translated. A right-to-left name
    /// is given in display order like a catalog message (see [`solidcraft_ui_text::bidi`]), so a
    /// multi-word Hebrew or Arabic name reads from the right like the interface's own labels (#10471).
    fn given_name(self, text: &str) -> String;
    /// A design's own name, from its file or typed: shown as it is, also when it is a feature's
    /// default name (a file `Wedge2`, #42127). Only `Untitled`, a design never named, is translated.
    fn design_name(self, text: &str) -> String;
    /// Evaluation errors stay English for scripts; the empty Cut/Intersect hint that names
    /// another component, a feature's request to reselect a reference it lost, an open Stitch
    /// result, a revolve axis hint, a profile pick with too many curves and a pattern's coordinate
    /// range refusal are translated where they are shown. Other text is returned unchanged.
    fn diagnostic(self, text: &str) -> String;
    /// Translate generated browser names and labels, preserving custom names otherwise.
    fn dynamic(self, text: &str) -> String;
}

/// Split an auto-generated `<Prefix><digits>` name into its English prefix and trailing number.
fn split_numbered_prefix<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let number = text.strip_prefix(prefix)?;
    (!number.is_empty() && number.chars().all(|c| c.is_ascii_digit())).then_some(number)
}

/// Split a numbered name followed by a split piece, for example `Body1 (1)`.
fn split_piece_suffix(text: &str) -> Option<(&str, &str)> {
    let (base, suffix) = if let Some(base) = text.strip_suffix(')') {
        let (base, number) = base.rsplit_once(" (")?;
        if number.is_empty() || !number.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        (base, number)
    } else {
        let base = text.strip_suffix('）')?;
        let (base, number) = base.rsplit_once('（')?;
        if number.is_empty() || !number.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        (base, number)
    };
    (!base.is_empty()).then_some((base, suffix))
}

/// The default names SolidCraft gives (`Untitled` for a new design, `Sketch1`, `Body2`,
/// `Component3`, `Extrude1`, `Chamfer1`, …), translated. A drawing's paper reads the first four through
/// [`solidcraft_engine::paper_words::default_name`].
fn default_name(locale: Locale, text: &str) -> Option<String> {
    if let Some((base, number)) = split_piece_suffix(text)
        && let Some(base) = default_name(locale, base)
    {
        return Some(locale.format("browser.split_piece", &[("name", &base), ("number", number)]));
    }
    if text == "Untitled" {
        return Some(tr!(locale, "ui.untitled").to_string());
    }
    for (prefix, id) in [("Sketch", "browser.sketch_name"), ("Body", "browser.body_name"), ("Component", "browser.component_name")] {
        if let Some(number) = split_numbered_prefix(text, prefix) {
            return Some(locale.format(id, &[("number", number)]));
        }
    }
    if matches!(locale.catalog().id, "en" | "en-GB") {
        return None;
    }
    for &kind in solidcraft_engine::doc::DefaultFeatureKind::ALL {
        if kind == solidcraft_engine::doc::DefaultFeatureKind::Sketch {
            continue;
        }
        if let Some(number) = split_numbered_prefix(text, kind.prefix()) {
            // Prefer the `#23850` `feature_name.<Prefix>` `{number}` message when present in the
            // active catalog, falling back to the feature's existing UI label key otherwise. The
            // message comes in display order already, so it is not reordered again.
            if locale.reading(kind.message_id()).is_some() {
                return Some(locale.format(kind.message_id(), &[("number", number)]));
            }
            if let Some(fallback_id) = kind.fallback_ui_id()
                && let Some(translated) = locale.reading(fallback_id)
            {
                let sep = if locale.reading("browser.sketch_name").is_some_and(|template| template.contains(" {number}")) { " " } else { "" };
                return Some(solidcraft_ui_text::bidi::visual(&format!("{translated}{sep}{number}")).into_owned());
            }
        }
    }
    None
}

/// A command or timeline error may name the feature before the hint or add guidance after it.
fn translated_detail(locale: Locale, text: &str, id: &str) -> Option<String> {
    let (before, after) = text.split_once(Locale::new(&ENGLISH).text(id))?;
    Some(format!("{before}{}{after}", locale.text(id)))
}

/// Only the hint after the body's name is translated. The name itself may be
/// identical to the English hint, and the kernel's explanation follows it.
fn tessellation_hint(locale: Locale, text: &str) -> Option<String> {
    let id = "diagnostic.body_tessellation_failed";
    let english = Locale::new(&ENGLISH).text(id);
    let (body, reason) = text.split_once(&format!(" — {english}"))?;
    Some(format!("{} — {}{reason}", locale.given_name(body), locale.text(id)))
}

/// What Create Components from Bodies says of a history that stays, wholly or in part (#37135). The
/// names in it are shown as they are.
fn history_stays(locale: Locale, text: &str) -> Option<String> {
    const MARK: &str = "\u{1}";
    // The names `text` has where the English message `id` has `args`, in the order they stand there.
    let names = |id: &str, args: &[&str]| -> Option<Vec<&str>> {
        let marks: Vec<(&str, &str)> = args.iter().map(|arg| (*arg, MARK)).collect();
        let english = Locale::new(&ENGLISH).format(id, &marks);
        let mut fixed = english.split(MARK);
        let mut rest = text.strip_prefix(fixed.next()?)?;
        let fixed: Vec<&str> = fixed.collect();
        let (last, middle) = fixed.split_last()?;
        let mut found = Vec::new();
        for part in middle {
            let (name, after) = rest.split_once(part)?;
            found.push(name);
            rest = after;
        }
        found.push(rest.strip_suffix(last)?);
        Some(found)
    };
    if let Some(&[feature, by]) = names("diagnostic.history_stays_used", &["feature", "by"]).as_deref() {
        return Some(tr!(locale, "diagnostic.history_stays_used", feature = feature, by = by));
    }
    if let Some(&[feature]) = names("diagnostic.history_stays_suppressed", &["feature"]).as_deref() {
        return Some(tr!(locale, "diagnostic.history_stays_suppressed", feature = feature));
    }
    if let Some(&[body, feature, other]) = names("diagnostic.history_left_shared", &["body", "feature", "other"]).as_deref() {
        return Some(tr!(locale, "diagnostic.history_left_shared", body = body, feature = feature, other = other));
    }
    let [body, why] = names("diagnostic.history_left", &["body", "why"])?.try_into().ok()?;
    Some(tr!(locale, "diagnostic.history_left", body = body, why = why))
}

/// An airfoil error ends in the hint. The filename may itself contain the same words.
fn airfoil_binary_hint(locale: Locale, text: &str) -> Option<String> {
    let id = "diagnostic.airfoil_binary_file";
    let before = text.strip_suffix(Locale::new(&ENGLISH).text(id))?;
    Some(format!("{before}{}", locale.text(id)))
}

/// Recognition refusals keep face names and coordinates literal in command and timeline errors.
fn sheet_recognition_refusal(locale: Locale, text: &str) -> Option<String> {
    if let Some((before, detail)) = text.split_once("Material is missing from the recognised sheet at face `") {
        for (reason, id) in [
            ("This torus face curves in two directions and cannot be unfolded.", "diagnostic.sheet_recognize_saved_fold"),
            ("The face is not accounted for by a panel, bend, roll or sheet edge.", "diagnostic.sheet_recognize_saved_face"),
        ] {
            let suffix = format!(". {reason} This saved recognition keeps its previous result.");
            let Some((location, after)) = detail.split_once(suffix.as_str()) else { continue };
            let Some((face, point)) = location.rsplit_once("` at ") else { continue };
            let message = locale.format(id, &[("face", face), ("point", point)]);
            return Some(format!("{before}{message}{after}"));
        }
    }
    let (before, detail) = text.split_once("Cannot recognise sheet metal: ")?;
    for (prefix, suffix, id) in [
        (
            "a hem or fold follows a bend at face `",
            ". This torus face curves in two directions and cannot be unfolded. The solid is unchanged.",
            "diagnostic.sheet_recognize_fold_on_bend",
        ),
        (
            "face `",
            " is not accounted for by a panel, bend, roll or sheet edge. The solid is unchanged.",
            "diagnostic.sheet_recognize_unaccounted_face",
        ),
    ] {
        let Some(detail) = detail.strip_prefix(prefix) else { continue };
        let Some((location, after)) = detail.split_once(suffix) else { continue };
        let Some((face, point)) = location.rsplit_once("` at ") else { continue };
        let message = locale.format(id, &[("face", face), ("point", point)]);
        return Some(format!("{before}{message}{}", sheet_recognition_way_out(locale, after)));
    }
    None
}

/// What follows a recognition refusal: which other faces it holds for, and how to leave them out.
fn sheet_recognition_way_out(locale: Locale, text: &str) -> String {
    const ALL: &str = ". Pick all of these faces in Skip Faces to leave them out.";
    if let Some(rest) = text.strip_prefix(" Pick this face in Skip Faces to leave it out.") {
        return format!(" {}{rest}", locale.text("diagnostic.sheet_recognize_skip_one"));
    }
    match text.strip_prefix(" The same goes for: ").and_then(|t| t.split_once(ALL)) {
        Some((faces, rest)) => format!(" {}{rest}", locale.format("diagnostic.sheet_recognize_skip_all", &[("faces", faces)])),
        None => text.to_string(),
    }
}

/// A revolve can report the same axis hint in a command error or a timeline diagnostic.
fn revolve_axis_hint(locale: Locale, text: &str) -> Option<String> {
    if !text.ends_with('?') {
        return None;
    }
    let id = "diagnostic.revolve_sketch_axis";
    for (world, sketch) in [("X", "x"), ("Y", "y")] {
        let args = [("world", world), ("sketch", sketch)];
        let english = Locale::new(&ENGLISH).format(id, &args);
        if let Some(before) = text.strip_suffix(&english) {
            return Some(format!("{before}{}", locale.format(id, &args)));
        }
    }
    None
}

/// The catalog ids of a Delete Face's note of the faces it deleted beyond its pick, the one-face
/// form of each before the other.
const DELETE_FACE_GREW: &[&str] = &[
    "diagnostic.delete_face_grew_continued_one",
    "diagnostic.delete_face_grew_continued",
    "diagnostic.delete_face_grew_enclosed_one",
    "diagnostic.delete_face_grew_enclosed",
    "diagnostic.delete_face_grew_emptied_one",
    "diagnostic.delete_face_grew_emptied",
    "diagnostic.delete_face_grew_stranded_one",
    "diagnostic.delete_face_grew_stranded",
    "diagnostic.delete_face_grew_lump_one",
    "diagnostic.delete_face_grew_lump",
];

/// The `no longer on it` / `new` clauses of a profile fallback note, in the interface language.
fn profile_fallback_changes(locale: Locale, changes: &str) -> String {
    changes
        .split(", ")
        .map(|change| {
            if let Some(curves) = change.strip_suffix(" no longer on it") {
                tr!(locale, "diagnostic.profile_fallback_gone", curves = curves)
            } else if let Some(curves) = change.strip_suffix(" new") {
                tr!(locale, "diagnostic.profile_fallback_new", curves = curves)
            } else {
                change.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The saved side clauses (`inside `l1`, outside `l2``) of a profile fallback note.
fn profile_fallback_sides(locale: Locale, sides: &str) -> String {
    sides
        .split(", ")
        .map(|side| {
            if let Some(curve) = side.strip_prefix("on both sides of ") {
                tr!(locale, "diagnostic.profile_side_both", curve = curve)
            } else if let Some(curve) = side.strip_prefix("inside ") {
                tr!(locale, "diagnostic.profile_side_inside", curve = curve)
            } else if let Some(curve) = side.strip_prefix("outside ") {
                tr!(locale, "diagnostic.profile_side_outside", curve = curve)
            } else if let Some(curve) = side.strip_prefix("left of ") {
                tr!(locale, "diagnostic.profile_side_left", curve = curve)
            } else if let Some(curve) = side.strip_prefix("right of ") {
                tr!(locale, "diagnostic.profile_side_right", curve = curve)
            } else {
                side.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Each Delete Face note of the faces it deleted beyond its pick (`GrownFaces::notice`) in `text`,
/// wherever it stands (the Delete key on two bodies joins two).
fn delete_face_grew(locale: Locale, text: &str) -> Option<String> {
    const START: &str = "Delete Face: also removed ";
    let (mut out, mut rest, mut changed) = (String::new(), text, false);
    while let Some(at) = rest.find(START) {
        let (before, from) = rest.split_at(at);
        out.push_str(before);
        let after_start = from.strip_prefix(START).unwrap_or_default();
        let count = after_start.split(' ').next().filter(|n| n.parse::<usize>().is_ok()).unwrap_or_default();
        let args = [("count", count)];
        let note = DELETE_FACE_GREW.iter().find_map(|id| {
            let english = Locale::new(&ENGLISH).format(id, &args);
            Some((from.strip_prefix(english.as_str())?, locale.format(id, &args)))
        });
        match note {
            Some((after, translated)) if !count.is_empty() => {
                out.push_str(&translated);
                rest = after;
                changed = true;
            }
            _ => {
                out.push_str(START);
                rest = after_start;
            }
        }
    }
    out.push_str(rest);
    changed.then_some(out)
}

/// What a Stitch or a Trim says of a face left apart at an edge two others share, translated where
/// it stands in `text`; `None` where it does not.
fn shared_edge_note(locale: Locale, text: &str) -> Option<String> {
    let found = solidcraft_engine::doc::stitch_text::shared_edge_parts(text)?;
    let message = match found.count {
        1 => tr!(locale, "diagnostic.stitch_shared_edge_one", at = found.at),
        count => tr!(locale, "diagnostic.stitch_shared_edge", count = &count.to_string(), at = found.at),
    };
    Some(format!("{}{message}{}", found.before, found.after))
}

/// What a Repair Part says first in `text` of loose faces, voids and solids, translated; what stands
/// after it stays. `None` where it says none of it.
fn repair_notes(locale: Locale, text: &str) -> Option<String> {
    let (mut out, mut rest) = (String::new(), text);
    loop {
        let note = REPAIR_NOTES.iter().find_map(|(id, args)| {
            let (values, after) = read_note(Locale::new(&ENGLISH).text(id), args, rest)?;
            let named: Vec<(&str, &str)> = args.iter().copied().zip(values).collect();
            Some((locale.format(id, &named), after))
        });
        let Some((translated, after)) = note else { break };
        out.push_str(&translated);
        rest = after;
        let Some(next) = rest.strip_prefix(' ') else { break };
        out.push(' ');
        rest = next;
    }
    (!out.is_empty()).then(|| out + rest)
}

/// What Repair Part says ([`repair_notes`]), with the values in it in the order they stand there.
const REPAIR_NOTES: [(&str, &[&str]); 10] = [
    ("diagnostic.repair_loose_gap_one", &["distance", "gap"]),
    ("diagnostic.repair_loose_gap_many", &["count", "distance", "gap"]),
    ("diagnostic.repair_loose_gap_nearest", &["count", "distance", "gap"]),
    ("diagnostic.repair_loose_edge_one", &["distance"]),
    ("diagnostic.repair_loose_edge_many", &["count", "distance"]),
    ("diagnostic.repair_loose_edge_nearest", &["count", "distance"]),
    ("diagnostic.repair_maybe_void_one", &[]),
    ("diagnostic.repair_maybe_void_many", &["count"]),
    ("diagnostic.repair_made_void_one", &[]),
    ("diagnostic.repair_made_void_many", &["count"]),
];

/// The values of `args` where `text` starts with the English message `english`, and what stands after
/// it. A value is a count or a length, whose decimal point ends no sentence.
fn read_note<'a>(english: &str, args: &[&str], text: &'a str) -> Option<(Vec<&'a str>, &'a str)> {
    let (mut fixed, mut rest) = (english, text);
    let mut values = Vec::with_capacity(args.len());
    for arg in args {
        let (before, after) = fixed.split_once(&format!("{{{arg}}}"))?;
        rest = rest.strip_prefix(before)?;
        let next = after.split('{').next().unwrap_or_default();
        let ends = |at: usize| next != "." || rest.get(at + 1..).is_some_and(|after| after.is_empty() || after.starts_with(' '));
        let (at, _) = rest.match_indices(next).find(|(at, _)| ends(*at))?;
        let (value, left) = rest.split_at_checked(at)?;
        if value.is_empty() || value.len() > 40 {
            return None;
        }
        values.push(value);
        (fixed, rest) = (after, left);
    }
    Some((values, rest.strip_prefix(fixed)?))
}

/// What a Trim or a Stitch says of the gaps it leaves open and of the sides that run on past
/// another surface, each sentence translated where it stands in `text`; `None` where there is none.
fn left_open_note(locale: Locale, text: &str) -> Option<String> {
    use solidcraft_engine::doc::slot_text::{LeftOpenText, left_open_parts};
    let mut rest = text;
    let mut out = String::new();
    while let Some(found) = left_open_parts(rest) {
        let message = match found.said {
            LeftOpenText::One { body, at, width, other } => {
                let (body, other) = (locale.given_name(&body), locale.given_name(&other));
                tr!(locale, "diagnostic.side_left_short", body = &body, at = at, width = width, other = &other)
            }
            LeftOpenText::Both { body, at, other, other_at, width } => {
                let (body, other) = (locale.given_name(&body), locale.given_name(&other));
                tr!(locale, "diagnostic.sides_left_short", body = &body, at = at, other = &other, other_at = other_at, width = width)
            }
            LeftOpenText::Past { count, body, base, at } => {
                let (body, base) = (locale.given_name(&body), locale.given_name(&base));
                match count {
                    1 => tr!(locale, "diagnostic.side_past_one", body = &body, base = &base, at = at),
                    count => tr!(locale, "diagnostic.side_past", count = &count.to_string(), body = &body, base = &base, at = at),
                }
            }
            LeftOpenText::More("1") => tr!(locale, "diagnostic.more_gap_left_open").to_owned(),
            LeftOpenText::More(count) => tr!(locale, "diagnostic.more_gaps_left_open", count = count),
        };
        out.push_str(found.before);
        out.push_str(&message);
        rest = found.after;
    }
    (rest.len() < text.len()).then(|| out + rest)
}

/// Each Stitch result said to remain open in `text`, with what the Stitch says after it, translated
/// where it stands: a pattern of a Stitch says so of each of its results. `None` where there is none.
fn stitch_results_open(locale: Locale, text: &str) -> Option<String> {
    // The edges' note first: it adds no name, so the names are still as written for the gaps' note.
    let beside = |text: &str| {
        let text = shared_edge_note(locale, text).unwrap_or_else(|| text.to_string());
        left_open_note(locale, &text).unwrap_or(text)
    };
    let (mut out, mut rest) = (String::new(), text);
    while let Some(found) = solidcraft_engine::doc::stitch_text::stitch_open_parts(rest) {
        let body = locale.given_name(&found.body);
        out.push_str(&beside(found.before));
        out.push_str(&tr!(locale, "diagnostic.stitch_open_edges", body = &body, count = found.count));
        rest = found.after;
    }
    (rest.len() < text.len()).then(|| out + beside(rest).as_str())
}

/// Translate a single Mutual Trim extension-gap warning clause when it matches one of the three
/// English forms emitted by `crates/doc/src/eval_surface.rs`.
fn mutual_trim_extension_gap_clause(locale: Locale, clause: &str) -> Option<String> {
    if let Some(rest) = clause.strip_prefix("the side of `").and_then(|s| s.strip_suffix('`'))
        && let Some((before_name, name)) = rest.rsplit_once(" mm short of extended `")
        && let Some((other, mid)) = before_name.split_once("` at ")
        && let Some((point, gap)) = mid.rsplit_once(" stops ")
        && !other.is_empty()
        && !name.is_empty()
        && !gap.is_empty()
        && point.starts_with('[')
        && point.ends_with(']')
    {
        let (other, name) = (locale.given_name(other), locale.given_name(name));
        return Some(tr!(locale, "diagnostic.mutual_trim_side_stops_short", other = &other, point = point, gap = gap, name = &name));
    }
    if let Some(rest) = clause.strip_prefix("extended `").and_then(|s| s.strip_suffix(", leaving an open gap"))
        && let Some((bodies, point)) = rest.rsplit_once("` only at ")
        && let Some((name, other)) = bodies.split_once("` touches `")
        && !name.is_empty()
        && !other.is_empty()
        && point.starts_with('[')
        && point.ends_with(']')
    {
        let (name, other) = (locale.given_name(name), locale.given_name(other));
        return Some(tr!(locale, "diagnostic.mutual_trim_touches_point", name = &name, other = &other, point = point));
    }
    if let Some(rest) = clause.strip_prefix("there is an open gap between extended `").and_then(|s| s.strip_suffix('`'))
        && let Some((name, other)) = rest.split_once("` and `")
        && !name.is_empty()
        && !other.is_empty()
    {
        let (name, other) = (locale.given_name(name), locale.given_name(other));
        return Some(tr!(locale, "diagnostic.mutual_trim_open_gap", name = &name, other = &other));
    }
    None
}

/// Translate Mutual Trim extension-gap warnings joined by `; `, keeping any other clauses intact.
fn mutual_trim_extension_gap(locale: Locale, text: &str) -> Option<String> {
    let mut changed = false;
    let parts: Vec<String> = text
        .split("; ")
        .map(|clause| match mutual_trim_extension_gap_clause(locale, clause) {
            Some(translated) => {
                changed = true;
                translated
            }
            None => clause.to_string(),
        })
        .collect();
    changed.then(|| parts.join("; "))
}

/// A Shell's notes of a wall that runs out thin beside its opening (`doc::thin_wall_notice`) and of metal
/// over it (`doc::over_opening_notice`), wherever they stand in `text`: it can have both.
fn shell_opening_notes(locale: Locale, text: &str) -> Option<String> {
    let thin = shell_opening_note(locale, text, "diagnostic.shell_thin_beside_round");
    let over = shell_opening_note(locale, thin.as_deref().unwrap_or(text), "diagnostic.shell_metal_over_opening");
    over.or(thin)
}

fn shell_opening_note(locale: Locale, text: &str, id: &str) -> Option<String> {
    let english = Locale::new(&ENGLISH).text(id);
    let (start, end) = english.split_once("{point}")?;
    let (before, from) = text.split_once(start)?;
    let (point, after) = from.split_once(end)?;
    Some(format!("{before}{}{after}", locale.format(id, &[("point", point)])))
}

/// Each Boundary Surface note of a side that turns back over itself (`doc::boundary_notice`) in
/// `text`, wherever it stands: one side of a surface can have one and the next another.
fn boundary_turns_back(locale: Locale, text: &str) -> Option<String> {
    const EASED: &str = "Boundary Surface: the tangent across ";
    const TURNS: &str = "Boundary Surface: the surface turns back over itself near ";
    // The note `from` starts with, translated, and the text after it.
    let note = |from: &str| -> Option<(usize, String)> {
        let (id, side, strength) = if let Some(after) = from.strip_prefix(EASED) {
            let (side, after) = after.split_once(" is shortened to strength ")?;
            ("diagnostic.boundary_side_eased", side, after.split_once(", ")?.0)
        } else {
            let (side, _) = from.strip_prefix(TURNS)?.split_once(", ")?;
            ("diagnostic.boundary_side_turns_back", side, "")
        };
        let args = [("side", side), ("strength", strength)];
        let english = Locale::new(&ENGLISH).format(id, &args);
        from.starts_with(english.as_str()).then(|| (english.len(), locale.format(id, &args)))
    };
    const START: &str = "Boundary Surface: the ";
    let (mut out, mut rest, mut changed) = (String::new(), text, false);
    while let Some(at) = rest.find(START) {
        let (before, from) = rest.split_at(at);
        out.push_str(before);
        if let Some((len, translated)) = note(from) {
            out.push_str(&translated);
            rest = from.get(len..).unwrap_or_default();
            changed = true;
        } else {
            out.push_str(START);
            rest = from.strip_prefix(START).unwrap_or_default();
        }
    }
    out.push_str(rest);
    changed.then_some(out)
}

/// The curve-pick errors refuse a cut or extrude when its saved curves no longer name exactly
/// one profile. The engine has no catalog; translate them where they are shown. Generated
/// sketch names follow the interface language, curve ids stay as the engine wrote them.
fn curve_pick_error(locale: Locale, text: &str) -> Option<String> {
    const MISSING_MIDDLE: &str = " is bounded by exactly the curves ";
    const MISSING_END: &str = " (a curve was deleted, or another curve now cuts the region)";
    if let Some(middle) = text.find(MISSING_MIDDLE)
        && let Some(end) = text.find(MISSING_END).filter(|at| *at >= middle + MISSING_MIDDLE.len())
        && let Some(start) = text[..middle].rfind("no profile of ")
    {
        let sketch = &text[start + "no profile of ".len()..middle];
        let curves = &text[middle + MISSING_MIDDLE.len()..end];
        if !sketch.is_empty() && curves.starts_with('[') && curves.ends_with(']') {
            let sketch = locale.given_name(sketch);
            let message = tr!(locale, "diagnostic.curve_pick_missing", sketch = &sketch, curves = curves);
            return Some(format!("{}{message}{}", &text[..start], &text[end + MISSING_END.len()..]));
        }
    }
    const AMBIGUOUS_MIDDLE: &str = " are bounded by exactly the curves ";
    const AMBIGUOUS_END: &str = "; add a curve that tells them apart, or pick by index or point";
    if let Some(middle) = text.find(AMBIGUOUS_MIDDLE)
        && let Some(end) = text.find(AMBIGUOUS_END).filter(|at| *at >= middle + AMBIGUOUS_MIDDLE.len())
        && let Some((head, sketch)) = text[..middle].rsplit_once(" profiles of ")
    {
        let count = head.rsplit(' ').next().unwrap_or_default();
        let curves = &text[middle + AMBIGUOUS_MIDDLE.len()..end];
        if !count.is_empty() && count.bytes().all(|b| b.is_ascii_digit()) && !sketch.is_empty() && curves.starts_with('[') && curves.ends_with(']') {
            let sketch = locale.given_name(sketch);
            let message = tr!(locale, "diagnostic.curve_pick_ambiguous", count = count, sketch = &sketch, curves = curves);
            let before = head.strip_suffix(count).unwrap_or(head);
            return Some(format!("{before}{message}{}", &text[end + AMBIGUOUS_END.len()..]));
        }
    }
    None
}

/// The engine keeps save warnings in English; translate the known save-cache and
/// file-size notes here, keeping any unrecognized reason (for example a body-cache
/// refusal detail) verbatim.
fn save_warning(locale: Locale, text: &str) -> Option<String> {
    const PREFIX: &str = "Model cache not saved: ";
    const MIDDLE: &str = "; opening this design will rebuild its model.";
    if let Some(rest) = text.strip_prefix(PREFIX)
        && let Some(english_reason) = rest.strip_suffix(MIDDLE)
    {
        let reason = match english_reason {
            "there are no evaluated bodies to cache" => tr!(locale, "diagnostic.save_cache_reason.no_evaluated_bodies").to_string(),
            "a sketch is being edited" => tr!(locale, "diagnostic.save_cache_reason.sketch_being_edited").to_string(),
            "a component was moved and its position not captured yet" => tr!(locale, "diagnostic.save_cache_reason.component_moved").to_string(),
            "the model has not been evaluated yet" => tr!(locale, "diagnostic.save_cache_reason.not_evaluated").to_string(),
            "the model was not up to date with the design" => tr!(locale, "diagnostic.save_cache_reason.not_up_to_date").to_string(),
            "the design still uses legacy face or edge names" => tr!(locale, "diagnostic.save_cache_reason.legacy_names").to_string(),
            "an imported file's parts were still being checked (a save once the check ends keeps it)" => {
                tr!(locale, "diagnostic.save_cache_reason.imports_checking").to_string()
            }
            "a feature's geometry check was still running (a save once it ends keeps it)" => {
                tr!(locale, "diagnostic.save_cache_reason.feature_checking").to_string()
            }
            "an imported file's parts were healed after evaluation (a save once it updates keeps it)" => {
                tr!(locale, "diagnostic.save_cache_reason.imports_healed").to_string()
            }
            "the cache could not fit or be encoded within the design file budget" => tr!(locale, "diagnostic.save_cache_reason.budget").to_string(),
            _ => english_reason.strip_prefix("feature ").and_then(|name| name.strip_suffix(" has an error")).map_or_else(
                || english_reason.to_string(),
                |feature| tr!(locale, "diagnostic.save_cache_reason.feature_error", feature = &locale.given_name(feature)).to_string(),
            ),
        };
        return Some(tr!(locale, "diagnostic.save_cache_not_saved", reason = &reason).to_string());
    }
    const PARTIAL: &str = "Model cache saved partially: ";
    const ERROR_SUFFIX: &str = " has an error and was left out of the cache; opening this design will re-evaluate only that feature.";
    const MANY_MIDDLE: &str = " features with errors (including ";
    const LEFT_TAIL: &str = " left without a cached state, which opening this design will evaluate again";
    // `partial_note` names the bodies that could not be stored, then counts the features
    // still left without a cached state. A save may append a feature-error clause. The
    // refusal detail stays verbatim; only the framing is translated. One whole-message
    // template per form keeps right-to-left reading order correct.
    if let Some(rest) = text.strip_prefix(PARTIAL) {
        if let Some(feature) = rest.strip_prefix("feature ").and_then(|r| r.strip_suffix(ERROR_SUFFIX)) {
            return Some(tr!(locale, "diagnostic.save_cache_partial", feature = &locale.given_name(feature)).to_string());
        }
        if let Some((count, rest)) = rest.split_once(MANY_MIDDLE)
            && count.bytes().all(|c| c.is_ascii_digit())
            && let Some(feature) = rest.strip_suffix(") were left out of the cache; opening this design will re-evaluate only those features.")
        {
            return Some(tr!(locale, "diagnostic.save_cache_partial_many", count = count, feature = &locale.given_name(feature)).to_string());
        }
        // A feature name can itself contain LEFT_TAIL, so scan from the end for the
        // occurrence that really follows a `; <count> feature(s)` clause.
        let split = rest.rmatch_indices(LEFT_TAIL).find_map(|(i, _)| {
            let head = &rest[..i];
            let tail = &rest[i + LEFT_TAIL.len()..];
            let (refusals, count_features) = head.rsplit_once("; ")?;
            (!refusals.is_empty()).then_some(())?;
            let (count, features) = count_features.split_once(' ')?;
            (!count.is_empty() && count.bytes().all(|c| c.is_ascii_digit()) && matches!(features, "feature" | "features"))
                .then_some((refusals, count, features, tail))
        });
        if let Some((refusals, count, features, tail)) = split {
            let plural = features == "features";
            // `partial_note` ends without a period; the engine appends one. A combined
            // warning then adds ` feature-error clause`. An unrecognized clause leaves
            // the whole note untranslated.
            let (error_count, feature) = if tail.is_empty() || tail == "." {
                (None, None)
            } else {
                let clause = tail.strip_prefix(". ")?;
                if let Some(feature) = clause.strip_prefix("feature ").and_then(|r| r.strip_suffix(ERROR_SUFFIX)) {
                    (None, Some(feature))
                } else if let Some((n, rest)) = clause.split_once(MANY_MIDDLE)
                    && n.bytes().all(|c| c.is_ascii_digit())
                    && let Some(feature) =
                        rest.strip_suffix(") were left out of the cache; opening this design will re-evaluate only those features.")
                {
                    (Some(n), Some(feature))
                } else {
                    return None;
                }
            };
            let id = match (plural, error_count.is_some(), feature.is_some()) {
                (false, false, false) => "diagnostic.save_cache_body_refusal_one",
                (true, false, false) => "diagnostic.save_cache_body_refusal_many",
                (false, false, true) => "diagnostic.save_cache_body_refusal_error_one",
                (false, true, true) => "diagnostic.save_cache_body_refusal_error_one_many",
                (true, false, true) => "diagnostic.save_cache_body_refusal_error_many_one",
                (true, true, true) => "diagnostic.save_cache_body_refusal_error_many_many",
                _ => return None,
            };
            let feature = feature.map(|name| locale.given_name(name));
            let mut args = vec![("refusals", refusals), ("count", count)];
            if let Some(feature) = feature.as_deref() {
                args.push(("feature", feature));
            }
            if let Some(error_count) = error_count {
                args.push(("error_count", error_count));
            }
            return Some(locale.format(id, &args));
        }
    }
    const LIMIT_ON_DISK: &str = " MB, over the ";
    const LIMIT_SUFFIX: &str = " MB design file limit.";
    if let Some(rest) = text.strip_prefix("Saved, but the design is ")
        && let Some((size, rest)) = rest.split_once(LIMIT_ON_DISK)
        && let Some((limit, after)) = rest.split_once(LIMIT_SUFFIX)
        && size.bytes().all(|c| c.is_ascii_digit())
        && limit.bytes().all(|c| c.is_ascii_digit())
    {
        // The framing, size/limit clause and guidance share one catalog message so a
        // right-to-left locale converts the whole warning to display order once.
        let guidance = save_limit_guidance(locale, after);
        return Some(tr!(locale, "diagnostic.save_limit_on_disk", size = size, limit = limit, guidance = &guidance).to_string());
    }
    if let Some(rest) = text.strip_prefix("Design saved. Reopening it requires a higher file-size limit for its unpacked contents.") {
        let guidance = save_limit_guidance(locale, rest);
        return Some(tr!(locale, "diagnostic.save_limit_unpacked", guidance = &guidance).to_string());
    }
    None
}

/// The localized equivalent of `solidcraft_io::limits::how_to_raise()` appended to save-limit
/// warnings: the original leading space is kept before a localized clause.
fn save_limit_guidance(locale: Locale, after: &str) -> String {
    if after.is_empty() {
        return String::new();
    }
    const DESKTOP: &str =
        " Raise the limit in Preferences > General > File size limits, or start SolidCraft with --max-file-size (for example --max-file-size 2GB).";
    const WEB_TAB: &str = " the web app can't open larger files: a browser tab can't hold them";
    const WEB_DESKTOP: &str = " The web app can't open larger files; the desktop app can raise the limit.";
    if let Some(rest) = after.strip_prefix(DESKTOP) {
        format!(" {}", tr!(locale, "diagnostic.save_limit_raise_desktop")) + rest
    } else if let Some(rest) = after.strip_prefix(WEB_TAB) {
        format!(" {}", tr!(locale, "diagnostic.save_limit_web_tab")) + rest
    } else if let Some(rest) = after.strip_prefix(WEB_DESKTOP) {
        format!(" {}", tr!(locale, "diagnostic.save_limit_web_desktop")) + rest
    } else {
        after.to_string()
    }
}

/// A blend edge that is gone, described in `locale`: each feature's name is shown as a name is
/// ([`LocaleNames::given_name`]), apart from the words around it.
fn lost_edge(locale: Locale, edge: &solidcraft_engine::doc::lost_edge::LostEdge) -> Option<String> {
    use solidcraft_engine::doc::lost_edge::{LostEdge, LostFace};
    let face = |face: &LostFace| -> Option<String> {
        let key = match face.role {
            "top" => "diagnostic.edge_face_top",
            "bottom" => "diagnostic.edge_face_bottom",
            "start" => "diagnostic.edge_face_start",
            "end" => "diagnostic.edge_face_end",
            "base" => "diagnostic.edge_face_base",
            "side" => "diagnostic.edge_face_side",
            _ => return None,
        };
        Some(locale.format(key, &[("feature", &locale.given_name(&face.feature))]))
    };
    Some(match edge {
        LostEdge::Between(first, second) => {
            tr!(locale, "diagnostic.edge_between_faces", first = &face(first)?, second = &face(second)?)
        }
        LostEdge::MadeBy(features) => {
            let names: Vec<String> = features.iter().map(|name| locale.given_name(name)).collect();
            tr!(locale, "diagnostic.edge_made_by", features = &names.join(", "))
        }
        LostEdge::DeletedSource => tr!(locale, "diagnostic.edge_deleted_source").to_string(),
        LostEdge::Picked => tr!(locale, "diagnostic.edge_picked").to_string(),
    })
}

impl LocaleNames for Locale {
    fn given_name(self, text: &str) -> String {
        default_name(self, text).unwrap_or_else(|| solidcraft_ui_text::bidi::visual(text).into_owned())
    }

    fn design_name(self, text: &str) -> String {
        if text == "Untitled" { tr!(self, "ui.untitled").to_string() } else { solidcraft_ui_text::bidi::visual(text).into_owned() }
    }

    fn diagnostic(self, text: &str) -> String {
        if let Some(message) = tessellation_hint(self, text) {
            return message;
        }
        if let Some(message) = airfoil_binary_hint(self, text) {
            return message;
        }

        if let Some(told) = crate::dialogs_weld::refused(text, self) {
            return told;
        }
        // A linked design's name is user text, even when it contains a backtick.
        if let Some((before, after)) = Locale::new(&ENGLISH).text("diagnostic.bom_missing_suppressions").split_once("{design}")
            && let Some(design) = text.strip_prefix(before).and_then(|rest| rest.strip_suffix(after))
        {
            return tr!(self, "diagnostic.bom_missing_suppressions", design = design);
        }
        if let Some(message) = save_warning(self, text) {
            return message;
        }
        if let Some(message) = history_stays(self, text) {
            return message;
        }
        if let Some(message) = translated_detail(self, text, "error.emboss_plane_orientation") {
            return message;
        }
        if let Some(message) = revolve_axis_hint(self, text) {
            return message;
        }
        if let Some((feature, maker)) = solidcraft_engine::doc::maker_failed_parts(text) {
            return tr!(self, "diagnostic.pick_maker_failed", feature = &self.given_name(feature), maker = &self.given_name(maker));
        }
        if let Some(picks) = solidcraft_engine::doc::old_profile_places::PicksToCheck::read(text) {
            let named: Vec<String> = picks.steps.iter().map(|step| format!("`{}`", self.given_name(step))).collect();
            let named = named.join(", ");
            return match picks.more {
                0 if picks.steps.len() == 1 => tr!(self, "diagnostic.check_picked_area", steps = &named),
                0 => tr!(self, "diagnostic.check_picked_areas", steps = &named),
                more => tr!(self, "diagnostic.check_picked_areas_more", steps = &named, count = &more.to_string()),
            };
        }
        if let Some((feature, reference)) = solidcraft_engine::doc::reselect_parts(text) {
            // Where the message describes what is gone, that is shown in place of the saved name.
            let described = solidcraft_engine::doc::reselect_lost(text)
                .and_then(solidcraft_engine::doc::lost_edge::LostEdge::read)
                .and_then(|edge| lost_edge(self, &edge));
            let message = tr!(
                self,
                "diagnostic.reselect_reference",
                feature = &self.given_name(feature),
                reference = described.as_deref().unwrap_or(reference)
            );
            use solidcraft_engine::doc::tspline_surface::LostTip;
            return match LostTip::of(reference) {
                None => message,
                Some(LostTip::Side) => tr!(self, "diagnostic.tspline_lost_side", message = &message),
                Some(LostTip::Fill) => tr!(self, "diagnostic.tspline_lost_fill", message = &message),
                Some(LostTip::Replace) => tr!(self, "diagnostic.tspline_lost_face", message = &message),
            };
        }
        if let Some(lost) = solidcraft_engine::doc::lost_projection_parts(text) {
            let feature = self.given_name(lost.feature);
            let (count, more) = (lost.count.to_string(), lost.more.to_string());
            let args = [("feature", feature.as_str()), ("count", &count), ("projections", lost.listed), ("projection", lost.listed), ("more", &more)];
            return match (lost.count, lost.more) {
                (1, _) => self.format("diagnostic.lost_projection", &args),
                (_, 0) => self.format("diagnostic.lost_projections", &args),
                _ => self.format("diagnostic.lost_projections_more", &args),
            };
        }
        if let Some(message) = stitch_results_open(self, text) {
            return message;
        }
        if let Some(message) = repair_notes(self, text) {
            return message;
        }
        // The profile search reuses a close profile when an exact pick is gone. The engine keeps
        // the English wording; this warning is shown in the timeline, so translate it here.
        // A feature can warn about more than one profile selection; `append_warning` joins the
        // notes with "; ". Translate each supported note in turn, leaving any other text alone.
        if solidcraft_engine::doc::profile_fallback_parts(text).is_some() {
            let mut out = String::new();
            let mut rest = text;
            while let Some(note) = solidcraft_engine::doc::profile_fallback_parts(rest) {
                let sketch = self.given_name(note.sketch);
                let sketch = if self.catalog().id.starts_with("en") { note.sketch } else { sketch.as_str() };
                let (curves, sides) = (note.curves, profile_fallback_sides(self, note.sides));
                let changes = profile_fallback_changes(self, note.changes);
                let gone = profile_fallback_changes(self, note.gone);
                let (count, shared, total) = (note.count.to_string(), note.shared.to_string(), note.total.to_string());
                let message = match note.kind {
                    solidcraft_engine::doc::ProfileFallbackKind::CutByCurve => {
                        tr!(self, "diagnostic.profile_cut_by_curve", sketch = &sketch, curves = curves, count = &count)
                    }
                    solidcraft_engine::doc::ProfileFallbackKind::SharedCurves => tr!(
                        self,
                        "diagnostic.profile_shared_curves",
                        sketch = &sketch,
                        curves = curves,
                        changes = &changes,
                        shared = &shared,
                        total = &total
                    ),
                    solidcraft_engine::doc::ProfileFallbackKind::Hairline => {
                        tr!(self, "diagnostic.profile_hairline", sketch = &sketch, curves = curves, gone = &gone)
                    }
                    solidcraft_engine::doc::ProfileFallbackKind::SidedCut => {
                        tr!(self, "diagnostic.profile_sided_cut", sketch = &sketch, sides = &sides, count = &count)
                    }
                    solidcraft_engine::doc::ProfileFallbackKind::SidedShared => {
                        tr!(self, "diagnostic.profile_sided_shared", sketch = &sketch, sides = &sides, shared = &shared, total = &total)
                    }
                    solidcraft_engine::doc::ProfileFallbackKind::Gone => tr!(self, "diagnostic.profile_gone", sketch = &sketch, curves = curves),
                };
                out.push_str(note.before);
                out.push_str(&message);
                rest = note.after;
                if rest.is_empty() {
                    return out;
                }
            }
            return format!("{out}{rest}");
        }

        if let Some(note) = solidcraft_engine::doc::loose_letters_parts(text) {
            let message = tr!(self, "diagnostic.loose_letters", bodies = note.bodies, text = note.text);
            return format!("{}{message}{}", note.before, note.after);
        }
        if let Some(before) = text.strip_suffix(solidcraft_engine::doc::WHOLE_PROFILE_TOO_MANY_CURVES) {
            return format!("{before}{}", tr!(self, "diagnostic.whole_profile_too_many_curves"));
        }
        if let Some(message) = delete_face_grew(self, text) {
            return message;
        }
        if let Some(message) = mutual_trim_extension_gap(self, text) {
            return message;
        }
        if let Some(message) = sheet_recognition_refusal(self, text) {
            return message;
        }
        if let Some(message) = boundary_turns_back(self, text) {
            return message;
        }
        if let Some(message) = shell_opening_notes(self, text) {
            return message;
        }
        if let Some(message) = curve_pick_error(self, text) {
            return message;
        }
        // (a Trim that stitches and extends can say both)
        if let Some(message) = shared_edge_note(self, text) {
            return left_open_note(self, &message).unwrap_or(message);
        }
        if let Some(message) = left_open_note(self, text) {
            return message;
        }
        if let Some(message) = mesh_messages::translate(self, text) {
            return message;
        }
        for id in [
            "diagnostic.pattern_circular_coordinate_range",
            "diagnostic.pattern_spacing_coordinate_range",
            "diagnostic.blend_open_rim",
            "diagnostic.emboss_across_axis",
            "diagnostic.thread_flat_face",
            "diagnostic.shaft_spline_foot_step",
            "diagnostic.step_pmi_zero_length",
            "diagnostic.drawing_dimension_reads_zero_horizontal",
            "diagnostic.drawing_dimension_reads_zero_vertical",
            "diagnostic.drawing_dimension_reads_zero_along",
            "diagnostic.drawing_dimension_reads_zero_end_on",
        ] {
            if let Some(message) = translated_detail(self, text, id) {
                return message;
            }
        }
        const PREFIX: &str = "there is no body to cut or intersect in component '";
        if let Some((before, detail)) = text.split_once(PREFIX)
            && let Some((component, detail)) = detail.split_once("'; the tool may overlap '")
            && let Some((body, detail)) = detail.split_once("' in component '")
            && let Some((other, after)) = detail.split_once("' — activate that component or pick the body as a target")
        {
            let (component, body, other) = (self.given_name(component), self.given_name(body), self.given_name(other));
            let message = tr!(self, "diagnostic.empty_boolean_component", component = &component, body = &body, other = &other);
            return format!("{before}{message}{after}");
        }
        text.to_string()
    }

    fn dynamic(self, text: &str) -> String {
        if let Some(name) = default_name(self, text) {
            return name;
        }
        for (prefix, id, arg) in [("Units: ", "browser.units", "units"), ("Precision: ", "browser.precision", "precision")] {
            if let Some(value) = text.strip_prefix(prefix) {
                return self.format(id, &[(arg, value)]);
            }
        }
        if let Some(count) = text.strip_prefix("Parameters (").and_then(|s| s.strip_suffix(')')) {
            return tr!(self, "browser.parameters", count = count);
        }
        if let Some(number) = text.strip_prefix("Section ").filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())) {
            return tr!(self, "browser.section_plane", number = number);
        }
        if let Some(count) = text.strip_suffix(" degrees of freedom")
            && !count.is_empty()
            && count.chars().all(|c| c.is_ascii_digit())
        {
            return tr!(self, "sketch.degrees_of_freedom", count = count);
        }
        self.label(text).to_string()
    }
}

pub fn tr_dyn(text: &str) -> String {
    solidcraft_ui_text::locale().dynamic(text)
}
pub fn tr_name(text: &str) -> String {
    solidcraft_ui_text::locale().given_name(text)
}
/// The name SolidCraft gives a drawing's sheet (`Sheet 1`), in the interface language; none for a
/// name someone typed. Apart from [`default_name`], so a body someone called "Sheet 1" keeps it.
pub fn default_sheet_name(name: &str) -> Option<String> {
    let number = split_numbered_prefix(name, "Sheet ")?;
    Some(tr!("ui.drawing_sheets.default_name", number = number))
}
/// A drawing sheet's name as the app shows it. The saved name stays as it is (#28975): files,
/// scripts and a title block read that one, and so do the fields it is edited in. A sheet someone
/// called "Body2" keeps that name, so this does not use [`tr_name`].
pub fn tr_sheet_name(name: &str) -> String {
    default_sheet_name(name).unwrap_or_else(|| solidcraft_ui_text::bidi::visual(name).into_owned())
}
/// A design's own name ([`LocaleNames::design_name`]).
pub fn tr_design_name(text: &str) -> String {
    solidcraft_ui_text::locale().design_name(text)
}
pub fn tr_diagnostic(text: &str) -> String {
    solidcraft_ui_text::locale().diagnostic(text)
}

/// The id of an offset curve an engine error names at the start, `` `{id}` ``.
fn offset_error_id<'a>(text: &'a str, middle: &str, end: &str) -> Option<&'a str> {
    let rest = text.strip_prefix('`')?;
    let (id, rest) = rest.split_once('`')?;
    (rest.contains(middle) && rest.ends_with(end)).then_some(id)
}

/// The id of the sketch point an engine error names: ``point `{id}` `` at the start, then the
/// reason it cannot move.
fn point_error_id<'a>(text: &'a str, reason: &str) -> Option<&'a str> {
    let rest = text.strip_prefix("point `")?;
    let (id, rest) = rest.split_once('`')?;
    let rest = rest.strip_prefix(" is ")?;
    let rest = rest.strip_suffix(" and cannot move")?;
    (rest == reason).then_some(id)
}

/// Translate known engine error messages using i18n keys.
/// If the error message is not recognized, returns it unchanged.
pub fn tr_engine_error(error: &str) -> String {
    use solidcraft_ui_text::{format, tr_by_id};
    // `EngineError::BadParams` carries `invalid parameters for `<command>`: ` in front.
    let text = error.strip_prefix("invalid parameters for `").and_then(|rest| rest.split_once("`: ")).map_or(error, |(_, text)| text);
    let locale = solidcraft_ui_text::locale();
    if let Some(message) = tessellation_hint(locale, text) {
        return message;
    }
    if let Some(message) = translated_detail(locale, text, "error.emboss_plane_orientation") {
        return message;
    }
    if let Some(message) = sheet_recognition_refusal(locale, text)
        .or_else(|| airfoil_binary_hint(locale, text))
        .or_else(|| revolve_axis_hint(locale, text))
        .or_else(|| translated_detail(locale, text, "diagnostic.blend_open_rim"))
        .or_else(|| translated_detail(locale, text, "diagnostic.emboss_across_axis"))
        .or_else(|| translated_detail(locale, text, "diagnostic.thread_flat_face"))
        .or_else(|| mesh_messages::translate(locale, text))
    {
        return message;
    }
    for (english, id) in [
        ("Boundary Fill cell points must be away from tool boundaries", "boundary_fill.error.boundary_point"),
        ("Boundary Fill needs closed solid tools; open surface and mesh tools are not supported", "boundary_fill.error.closed_tools"),
        ("Boundary Fill did not produce a closed solid cell", "boundary_fill.error.open_cell"),
        (
            "This geometry comes after the sketch in the timeline. Choose earlier geometry or use a later sketch.",
            "sketch.error.geometry_later_in_timeline",
        ),
        ("a half section's cutting line must turn away from its arrows", "diagnostic.cutting_line_half_turn"),
        ("every leg of an offset section must run the same way as its first one", "diagnostic.cutting_line_legs"),
        ("`show_cutting_line` is a section view's: no other view has a cutting line", "diagnostic.cutting_line_no_other_view"),
        ("only a section view has a cutting line to line up", "diagnostic.cutting_line_none_to_line_up"),
        ("only a full section's straight cutting line can be lined up so far", "diagnostic.cutting_line_only_full_lines_up"),
        ("`linear` is a radial diameter's", "diagnostic.drawing_dimension_linear_is_radial"),
    ] {
        if text == english {
            return tr_by_id(id).to_string();
        }
    }
    if text == solidcraft_engine::cmd::TANGENT_TWO_LINES {
        return tr!(
            "sketch.error.tangent_two_lines",
            circle = solidcraft_ui_text::tr_command("sketch.circle.two_tangent", "2-Tangent Circle"),
            fillet = solidcraft_ui_text::tr_command("sketch.fillet", "Fillet")
        );
    }
    if let Some((name, ids)) = text
        .strip_prefix("ambiguous component `")
        .and_then(|rest| rest.strip_suffix("; use a numeric component ID"))
        .and_then(|rest| rest.rsplit_once("`; matching IDs: "))
    {
        return tr!("component.error.ambiguous_name", name = name, ids = ids);
    }
    for (prefix, suffix, id) in [
        ("ambiguous contact set `", "; use a numeric contact set ID", "contact.error.ambiguous_name"),
        ("ambiguous exploded view `", "; use a numeric exploded view ID", "explode.error.ambiguous_name"),
        ("ambiguous joint `", "; use a numeric joint ID", "joint.error.ambiguous_name"),
        ("ambiguous motion study `", "; use a numeric motion study ID", "motion.error.ambiguous_name"),
    ] {
        if let Some((name, ids)) =
            text.strip_prefix(prefix).and_then(|rest| rest.strip_suffix(suffix)).and_then(|rest| rest.rsplit_once("`; matching IDs: "))
        {
            return format(id, &[("name", name), ("ids", ids)]);
        }
    }
    if text == "joint limit minimum must not exceed maximum" {
        return tr!("joint.error.limit_order").to_string();
    }
    if let Some(why) = text.strip_suffix(solidcraft_engine::cmd::BREAK_OR_POINTS) {
        if why == solidcraft_engine::cmd::BREAK_NEEDS_A_PLACE {
            return tr!("sketch.error.break_needs_a_place").to_string();
        }
        if why == solidcraft_engine::cmd::BREAK_NEEDS_TWO_PLACES {
            return tr!("sketch.error.break_needs_two_places").to_string();
        }
    }
    if text == "nothing to break at there" {
        return tr!("sketch.error.nothing_to_break").to_string();
    }
    if let Some(name) = text.strip_prefix("sketch `").and_then(|rest| {
        rest.strip_suffix("` comes after this sketch in the timeline, so its geometry cannot be used here. Move the source sketch earlier if its dependencies allow, or use a sketch after it.")
    }) {
        return tr!("sketch.error.source_later_in_timeline", name = name);
    }
    if let Some(id) = offset_error_id(
        text,
        " is an offset, and its ends follow its source curves: ",
        " the source curves instead, or break the offset association first",
    ) {
        return tr!("sketch.error.offset_trim", id = id);
    }
    if let Some(id) = offset_error_id(
        text,
        " is an offset, and its corners follow its source curves: ",
        " the source corners before offsetting, or break the offset association first",
    ) {
        return tr!("sketch.error.offset_fillet_chamfer", id = id);
    }
    if text == "a closed curve needs two crossings to trim" {
        return tr!("sketch.error.closed_curve_two_crossings").to_string();
    }
    if let Some(id) = text
        .strip_prefix("point `")
        .and_then(|rest| rest.strip_suffix("` is projected and follows its source: change the source, or use Break Link on it first"))
    {
        return tr!("sketch.error.point_is_projected_follows_source", id = id);
    }
    if let Some(id) = point_error_id(text, "projected") {
        return tr!("sketch.error.point_is_projected", id = id);
    }
    if let Some(id) = point_error_id(text, "fixed") {
        return tr!("sketch.error.point_is_fixed", id = id);
    }
    error.to_string()
}

/// Interface direction follows the selected catalog, including English fallback.
/// Message contents and document coordinates never determine workspace direction.
pub(crate) fn panel_direction(preference: &str) -> solidcraft_engine::panels::Direction {
    use solidcraft_engine::panels::Direction;
    match solidcraft_ui_text::effective_language(preference) {
        "ar" | "fa" | "he" => Direction::Rtl,
        _ => Direction::Ltr,
    }
}

#[cfg(test)]
mod tests {
    use super::install;
    use solidcraft_ui_text::*;
    use std::collections::BTreeMap;

    /// A release build embeds no JSON for most languages. A command still takes its own entry
    /// there, not another message with the same English text: "Chain" the dimension command is
    /// "Maßkette" in German, while the plain label "Chain" is "Kette".
    #[test]
    fn a_command_takes_its_own_entry_when_the_catalog_has_no_json() {
        static GERMAN_AS_RELEASED: Catalog = Catalog::numbered("de", "Deutsch", "", include_bytes!(concat!(env!("OUT_DIR"), "/locales/de.tbl.z")));
        install();
        let released = Locale::new(&GERMAN_AS_RELEASED).command("drawing.dimension.chain", "Chain");
        assert_eq!(released, Locale::for_language("de").command("drawing.dimension.chain", "Chain"));
        assert_ne!(released, Locale::new(&GERMAN_AS_RELEASED).label("Chain"), "the label differs, or this test proves nothing");
    }

    /// A string id, as code written before `tr!` reads it (`tr("ui.x")`, `app.tr("ui.x")`), finds
    /// the same text as the checked message, in the catalogs as a release embeds them: tables
    /// only (German, Japanese), and the right-to-left ones (Arabic, Hebrew), whose JSON a test
    /// build still has.
    #[test]
    fn a_string_id_reads_as_its_checked_message_in_a_release_embedding() {
        static GERMAN_AS_RELEASED: Catalog = Catalog::numbered("de", "Deutsch", "", include_bytes!(concat!(env!("OUT_DIR"), "/locales/de.tbl.z")));
        static JAPANESE_AS_RELEASED: Catalog = Catalog::numbered("ja", "日本語", "", include_bytes!(concat!(env!("OUT_DIR"), "/locales/ja.tbl.z")));
        install();
        let released = [Locale::new(&GERMAN_AS_RELEASED), Locale::new(&JAPANESE_AS_RELEASED), Locale::for_language("ar"), Locale::for_language("he")];
        for locale in released {
            for (msg, id) in
                [(msg!("ui.cancel"), "ui.cancel"), (msg!("ui.preferences"), "ui.preferences"), (msg!("recovery.just_now"), "recovery.just_now")]
            {
                assert_eq!(Key::read(id, locale), locale.tr(msg), "{}: {id}", locale.name());
                assert_eq!(Key::read(&id.to_string(), locale), locale.tr(msg), "{}: {id}", locale.name());
            }
            assert_eq!(Key::read("ui.cancel", locale), tr!(locale, "ui.cancel"));
            assert_ne!(Key::read("ui.cancel", locale), "Cancel", "{}: not translated, so this test proves nothing", locale.name());
            assert_eq!(Key::read("ui.no_such_message", locale), "ui.no_such_message", "an unknown id still reads as itself");
        }
        // The id in a variable, so `cargo xtask ui-text-ids` does not count these as new calls.
        let (id, owned) = ("ui.cancel", String::from("ui.cancel"));
        let _scope = scope("ja");
        assert_eq!(tr(id), tr!("ui.cancel"));
        assert_eq!(tr(owned.as_str()), tr!("ui.cancel"));
        assert_eq!(tr(msg!("ui.cancel")), tr!("ui.cancel"));
    }

    /// A release build embeds no JSON for Arabic, Persian or Hebrew: what a design stores is read
    /// from their second table. It gives, for every message, what the JSON gives.
    #[test]
    fn a_right_to_left_catalog_without_json_reads_as_its_json_does() {
        static ARABIC_AS_RELEASED: Catalog = Catalog::numbered("ar", "العربية", "", include_bytes!(concat!(env!("OUT_DIR"), "/locales/ar.tbl.z")))
            .with_reading(include_bytes!(concat!(env!("OUT_DIR"), "/locales/ar.reading.tbl.z")));
        static PERSIAN_AS_RELEASED: Catalog = Catalog::numbered("fa", "فارسی", "", include_bytes!(concat!(env!("OUT_DIR"), "/locales/fa.tbl.z")))
            .with_reading(include_bytes!(concat!(env!("OUT_DIR"), "/locales/fa.reading.tbl.z")));
        static HEBREW_AS_RELEASED: Catalog = Catalog::numbered("he", "עברית", "", include_bytes!(concat!(env!("OUT_DIR"), "/locales/he.tbl.z")))
            .with_reading(include_bytes!(concat!(env!("OUT_DIR"), "/locales/he.reading.tbl.z")));
        install();
        let english: Messages = serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/locales/en.json"))).unwrap();
        for (catalog, json) in [
            (&ARABIC_AS_RELEASED, include_str!(concat!(env!("OUT_DIR"), "/locales/ar.json"))),
            (&PERSIAN_AS_RELEASED, include_str!(concat!(env!("OUT_DIR"), "/locales/fa.json"))),
            (&HEBREW_AS_RELEASED, include_str!(concat!(env!("OUT_DIR"), "/locales/he.json"))),
        ] {
            let json: Messages = serde_json::from_str(json).unwrap();
            // A table holds English's ids only, so the catalog must have no others.
            assert!(json.keys().all(|id| english.contains_key(id)), "{}", catalog.id);
            let released = Locale::new(catalog);
            let mut shown_differs = false;
            for id in english.keys() {
                let reading = released.reading(id);
                assert_eq!(reading, json.get(id).map(String::as_str), "{}: {id}", catalog.id);
                shown_differs |= reading.is_some_and(|reading| reading != released.text(id));
            }
            assert!(shown_differs, "{}: some text is shown in display order, or this test proves nothing", catalog.id);
        }
    }

    #[test]
    fn keymap_caption_uses_the_current_packed_catalog_and_uk_fallback() {
        install();
        let source: BTreeMap<String, String> = serde_json::from_str(include_str!("../../../assets/locales/en.json")).unwrap();
        let id = "prefs.shortcuts_not_assigned";
        assert_eq!(source.get(id).map(String::as_str), Some("Add Shortcut"));
        for language in ["en", "en-GB"] {
            assert_eq!(Locale::for_language(language).text(id), source[id], "{language}: the packed runtime catalog must match this worktree");
        }
    }

    /// The system's locale tags pick a catalog: exact tag, then base language, then English (#10138).
    #[test]
    fn panel_direction_follows_effective_catalog_including_missing_message_fallback() {
        use solidcraft_engine::panels::Direction;
        install();
        for language in ["ar", "he"] {
            assert_eq!(super::panel_direction(language), Direction::Rtl);
            // An untranslated message may be English without making the UI LTR.
            assert_eq!(Locale::for_language(language).text("unregistered.caption"), "unregistered.caption");
        }
        for language in ["en", "de", "ja", "unknown"] {
            assert_eq!(super::panel_direction(language), Direction::Ltr);
        }
    }

    #[test]
    fn a_plugin_failure_is_worded_from_the_catalog_and_the_cli_english_matches_it() {
        use solidcraft_engine::plugin::{PluginFailure, messages::MESSAGES};
        install();
        for (id, english) in MESSAGES {
            assert_eq!(Locale::for_language("en").text(id), *english, "{id}: the engine's English is the catalog's");
        }
        let failure = PluginFailure {
            requested_limits: None,
            fixed_budget: false,
            messages: Vec::new(),
            plugin: "Dutchman".into(),
            file: Some("cube.f3d".into()),
            exporting: false,
            error: solidcraft_engine::plugin::HostError::OverCeiling { limit: "memory_mib".into(), requested: 2048, allowed: 128 },
        };
        let _scope = scope("de");
        assert!(failure.text().starts_with("Dutchman konnte cube.f3d nicht öffnen: Es verlangt 2048 MiB Arbeitsspeicher, Plugins dürfen 128 MiB"));
    }

    /// A drawing's built-in paper words (#19884): the engine's English is the catalog's, every
    /// language a drawing can be written in (Drawing Settings offers every catalog) has each word, so
    /// none prints a word of English left over, and a word whose English a label already had leaves
    /// that label as it was: [`Locale::label`] still shows the older message's text. English and its
    /// regional forms print the English, through their base language.
    #[test]
    fn the_paper_words_are_in_every_label_language_and_take_over_no_label() {
        use solidcraft_engine::paper_words::MESSAGES;
        install();
        let english = Locale::for_language("en").catalog().messages();
        for (id, text) in MESSAGES {
            assert_eq!(Locale::for_language("en").text(id), *text, "{id}: the engine's English is the catalog's");
            let older: Vec<&str> = english
                .iter()
                .filter(|(other, said)| said.as_str() == *text && !other.starts_with("drawing.paper."))
                .map(|(other, _)| other.as_str())
                .collect();
            for catalog in LOCALES.iter().filter(|catalog| catalog.id.split('-').next() != Some("en")) {
                let (language, locale) = (catalog.id, Locale::new(catalog));
                assert!(locale.catalog().messages().contains_key(*id), "{language} has no {id}");
                let label = locale.label(text);
                assert!(
                    older.is_empty() || older.iter().any(|other| locale.text(other) == label),
                    "{language}: `{text}` now shows `{label}`, none of {older:?}"
                );
            }
        }
    }

    #[test]
    fn component_ambiguity_is_translated_without_truncating_names() {
        install();
        let _scope = scope("de");
        let name = "A`; matching IDs: 99";
        let message = format!("ambiguous component `{name}`; matching IDs: 1, 3; use a numeric component ID");
        let expected = format!("Mehrere Komponenten heißen `{name}`. Verwenden Sie eine numerische Komponenten-ID: 1, 3.");
        assert_eq!(super::tr_engine_error(&message), expected);
        assert_eq!(super::tr_engine_error(&format!("invalid parameters for `component.delete`: {message}")), expected);
        assert_eq!(super::tr_engine_error("another error"), "another error");
    }

    #[test]
    fn binary_airfoil_errors_keep_the_filename_in_commands_and_previews() {
        install();
        let id = "diagnostic.airfoil_binary_file";
        let english = "Insert Airfoil needs a Selig or Lednicer .dat coordinate file. This file contains binary data.";
        assert_eq!(Locale::for_language("en").text(id), english);
        let message = format!("wing.png: {english}");
        for language in ["en-GB", "ar", "de", "he", "ja", "ko", "vi", "zh"] {
            let _scope = scope(language);
            let translated = Locale::for_language(language).text(id);
            assert_ne!(translated, english, "{language}");
            let expected = format!("wing.png: {translated}");
            assert_eq!(super::tr_engine_error(&message), expected);
            assert_eq!(super::tr_diagnostic(&message), expected);
            let repeated = format!("{english}.png: {english}");
            let expected = format!("{english}.png: {translated}");
            assert_eq!(super::tr_engine_error(&repeated), expected);
            assert_eq!(super::tr_diagnostic(&repeated), expected);
        }
    }

    #[test]
    fn open_rim_blend_hint_is_translated_in_command_and_timeline_errors() {
        install();
        let _scope = scope("de");
        let id = "diagnostic.blend_open_rim";
        let (english, german) = (Locale::for_language("en").text(id), Locale::for_language("de").text(id));
        assert_ne!(english, german);
        for after in ["", " (a picked edge continues tangentially into the edge at (0.000, 1.000, 0.000))"] {
            let message = format!("invalid input: {english}{after}");
            let translated = format!("invalid input: {german}{after}");
            assert_eq!(super::tr_engine_error(&message), translated);
            assert_eq!(Locale::for_language("de").diagnostic(&format!("Fillet1: {message}")), format!("Fillet1: {translated}"));
        }
    }

    #[test]
    fn body_tessellation_failure_translates_the_hint_and_keeps_the_name_and_reason() {
        use solidcraft_engine::{doc::ModelBody, kernel, kernel::api::record::Vec3, view};

        install();
        let _scope = scope("de");
        let id = "diagnostic.body_tessellation_failed";
        let english = Locale::for_language("en").text(id);
        let body = ModelBody::new("Bob's plate".into(), kernel::box_solid(Vec3::ZERO, Vec3::new(2., 3., 4.)).unwrap(), 1);
        let error = kernel::KernelError::Invalid("can't mesh\nthis face".into());
        let message = view::tessellation_error(&body, &error);
        let expected = |hint: &str| format!("Bob's plate — {hint} {}", error.to_string().replace('\n', " "));
        assert_eq!(message, expected(english));
        for language in ["de", "ja", "zh", "ko", "vi", "ar", "he"] {
            let locale = Locale::for_language(language);
            let translated = locale.text(id);
            assert_ne!(english, translated, "{language}");
            assert_eq!(locale.diagnostic(&message), expected(translated));
        }
        assert_eq!(super::tr_engine_error(&message), expected(Locale::for_language("de").text(id)));
    }

    #[test]
    fn body_tessellation_shows_the_name_in_display_order_even_when_it_matches_the_hint() {
        install();
        let id = "diagnostic.body_tessellation_failed";
        let english = Locale::for_language("en").text(id);
        for (language, name, displayed) in [("he", "לוח עליון קטן", "קטן עליון לוח"), ("de", english, english)] {
            let _scope = scope(language);
            let message = format!("{name} — {english} missing boss boundary");
            let expected = format!("{displayed} — {} missing boss boundary", Locale::for_language(language).text(id));
            assert_eq!(super::tr_diagnostic(&message), expected);
            assert_eq!(super::tr_engine_error(&message), expected);
        }
    }

    #[test]
    fn flat_face_thread_hint_is_translated_in_command_and_timeline_errors() {
        install();
        let _scope = scope("de");
        let id = "diagnostic.thread_flat_face";
        let english = Locale::for_language("en").text(id);
        for language in ["de", "ja", "zh", "ko", "vi", "ar", "he"] {
            let locale = Locale::for_language(language);
            let translated = locale.text(id);
            assert_ne!(english, translated, "{language}");
            let message = format!("Thread1: invalid input: {english}");
            assert_eq!(locale.diagnostic(&message), format!("Thread1: invalid input: {translated}"));
            assert_eq!(Locale::for_language("en").diagnostic(&message), message);
        }
        assert_eq!(super::tr_engine_error(english), Locale::for_language("de").text(id));
    }

    /// A drawing dimension refused because it would read 0 gives its reason in the interface
    /// language (#34609): the panel showed a Spanish lead-in followed by the engine's English. Each
    /// reason the engine gives is the English text of its catalog message, and the Dimension tool's
    /// panel (`tr_diagnostic`) puts the translation in its place, keeping what comes around it.
    #[test]
    fn a_drawing_dimension_that_reads_0_is_refused_in_the_interface_language() {
        use super::LocaleNames;
        use solidcraft_engine::doc::drawing::measure;

        install();
        for (engine, id) in [
            (measure::READS_ZERO_HORIZONTAL, "diagnostic.drawing_dimension_reads_zero_horizontal"),
            (measure::READS_ZERO_VERTICAL, "diagnostic.drawing_dimension_reads_zero_vertical"),
            (measure::READS_ZERO_ALONG, "diagnostic.drawing_dimension_reads_zero_along"),
            (measure::READS_ZERO_END_ON, "diagnostic.drawing_dimension_reads_zero_end_on"),
        ] {
            assert_eq!(Locale::for_language("en").text(id), engine, "{id}");
            let message = format!("drawing view: {engine}");
            assert_eq!(Locale::for_language("en").diagnostic(&message), message);
            for language in ["es", "de", "ja", "zh", "ko", "vi", "ar", "he"] {
                let locale = Locale::for_language(language);
                let translated = locale.text(id);
                assert_ne!(engine, translated, "{language} {id}");
                assert_eq!(locale.diagnostic(&message), format!("drawing view: {translated}"), "{language} {id}");
            }
            let _scope = scope("es");
            assert_eq!(super::tr_diagnostic(engine), Locale::for_language("es").text(id));
        }
    }

    /// The refusals of a cutting line's options and of a linear diameter are in the interface language
    /// (#32741), alone and after the command's prefix: each is the English text of its catalog message.
    #[test]
    fn cutting_line_and_linear_diameter_refusals_are_translated() {
        install();
        for (engine, id, command) in [
            (
                "`show_cutting_line` is a section view's: no other view has a cutting line",
                "diagnostic.cutting_line_no_other_view",
                "drawing.view.edit",
            ),
            ("only a section view has a cutting line to line up", "diagnostic.cutting_line_none_to_line_up", "drawing.view.edit"),
            ("only a full section's straight cutting line can be lined up so far", "diagnostic.cutting_line_only_full_lines_up", "drawing.view.edit"),
            ("`linear` is a radial diameter's", "diagnostic.drawing_dimension_linear_is_radial", "drawing.dimension.edit"),
        ] {
            assert_eq!(Locale::for_language("en").text(id), engine, "{id}");
            for language in ["de", "ja", "zh", "ko", "vi", "ar", "he"] {
                let _scope = scope(language);
                let translated = Locale::for_language(language).text(id);
                assert_ne!(translated, engine, "{language} {id}");
                assert_eq!(super::tr_engine_error(engine), translated, "{language} {id}");
                assert_eq!(super::tr_engine_error(&format!("invalid parameters for `{command}`: {engine}")), translated, "{language} {id}");
            }
        }
    }

    #[test]
    fn revolve_axis_hint_in_bad_params_is_translated_without_the_command_prefix() {
        install();
        let _scope = scope("de");
        let english = r#"the Y axis does not lie in the sketch plane. Did you mean "y", the sketch's own axis?"#;
        let german = "Die Achse Y liegt nicht in der Skizzenebene. Meinten Sie „y“, die skizzeneigene Achse?";
        assert_eq!(super::tr_engine_error(english), german);
        assert_eq!(super::tr_engine_error(&format!("invalid parameters for `solid.revolve`: {english}")), german);
    }

    #[test]
    fn revolve_axis_hint_in_a_timeline_diagnostic_retains_its_context() {
        use super::LocaleNames;

        install();
        let english = r#"the X axis does not lie in the sketch plane. Did you mean "x", the sketch's own axis?"#;
        let german = "Die Achse X liegt nicht in der Skizzenebene. Meinten Sie „x“, die skizzeneigene Achse?";
        assert_eq!(Locale::for_language("de").diagnostic(english), german);
        let prefix = "Turn: ";
        assert_eq!(Locale::for_language("de").diagnostic(&format!("{prefix}{english}")), format!("{prefix}{german}"));
    }

    /// #39496: Tangent's refusal of two lines names the tools as their buttons do, in the window's
    /// language, and in English reads as the engine says it.
    #[test]
    fn tangent_on_two_lines_names_the_tools_to_use_in_the_ui_language() {
        install();
        solidcraft_engine_app::install();
        let cmd = "sketch.constraint.tangent";
        let english = solidcraft_engine::cmd::TANGENT_TWO_LINES;
        for language in ["en", "de", "ar", "ja"] {
            let _scope = scope(language);
            let status = crate::friendly_error(cmd, &format!("invalid parameters for `{cmd}`: {english}"));
            for (tool, label) in [("sketch.circle.two_tangent", "2-Tangent Circle"), ("sketch.fillet", "Fillet")] {
                assert!(status.contains(solidcraft_ui_text::tr_command(tool, label)), "{language}: {status}");
            }
            assert_eq!(status == english, language == "en", "{language}: {status}");
        }
    }

    /// Create Components from Bodies says in the app's language what stays of a history, with the
    /// names as they are and a reason it doesn't know in English (#37135).
    #[test]
    fn what_stays_of_a_history_is_said_in_the_interface_language() {
        install();
        for (english, german) in [
            ("Shared stays where it is: Up uses it too", "Shared bleibt, wo es ist: Up verwendet es auch"),
            ("Slot is suppressed and stays where it is", "Slot ist unterdrückt und bleibt, wo es ist"),
            (
                "Seed (1) moved without its history: Row also builds or changes Seed",
                "Seed (1) kam ohne seinen Verlauf mit: Row erzeugt oder ändert auch Seed",
            ),
            ("Rod moved without its history: no such part", "Rod kam ohne seinen Verlauf mit: no such part"),
        ] {
            assert_eq!(Locale::for_language("en").diagnostic(english), english);
            assert_eq!(Locale::for_language("de").diagnostic(english), german);
        }
    }

    #[test]
    fn the_loose_letters_of_a_text_are_named_in_the_interface_language() {
        install();
        let before = "Combine Join keeps the 3 separate pieces of `Body1` in one body; ";
        for (bodies, text) in [("`Body1 (4)`, `Body1 (5)`", "\"KLMNO\""), ("`Body1 (4)`, \u{2026} (+3)", "\"A of the text B\", \u{2026}")] {
            let english = format!(
                "letters left as separate bodies: {bodies} of the text {text} (extrude the text with the operation Join, and new letters join too)"
            );
            assert_eq!(Locale::for_language("en").diagnostic(&english), english);
            for language in ["ar", "de", "es", "fr", "he", "ja", "vi", "zh"] {
                let said = Locale::for_language(language).diagnostic(&format!("{before}{english}"));
                assert!(said.starts_with(before) && !said.contains("letters left"), "{language}: {said}");
                assert!(said.contains(bodies) && said.contains(text), "{language}: {said}");
            }
        }
    }

    #[test]
    fn boundary_fill_refusals_are_translated() {
        install();
        let _scope = scope("de");
        for (english, id) in [
            ("Boundary Fill cell points must be away from tool boundaries", "boundary_fill.error.boundary_point"),
            ("Boundary Fill needs closed solid tools; open surface and mesh tools are not supported", "boundary_fill.error.closed_tools"),
            ("Boundary Fill did not produce a closed solid cell", "boundary_fill.error.open_cell"),
        ] {
            assert_eq!(Locale::for_language("en").text(id), english);
            let expected = Locale::for_language("de").text(id);
            assert_ne!(expected, english);
            assert_eq!(super::tr_engine_error(english), expected);
            assert_eq!(super::tr_engine_error(&format!("invalid parameters for `solid.boundary_fill`: {english}")), expected);
        }
    }

    #[test]
    fn assembly_ambiguity_is_translated_without_truncating_names() {
        install();
        let _scope = scope("de");
        let name = "A`; matching IDs: 99; use a numeric joint ID {ids}";
        for (kind, command, plural, id_name) in [
            ("contact set", "contact.edit", "Kontaktsätze", "Kontaktsatz-ID"),
            ("exploded view", "explode.delete", "Explosionsdarstellungen", "ID der Explosionsdarstellung"),
            ("joint", "joint.delete", "Gelenke", "Gelenk-ID"),
            ("motion study", "motion.delete", "Bewegungsuntersuchungen", "ID der Bewegungsuntersuchung"),
        ] {
            let message = format!("ambiguous {kind} `{name}`; matching IDs: 1, 3; use a numeric {kind} ID");
            let expected = format!("Mehrere {plural} heißen `{name}`. Verwenden Sie eine numerische {id_name}: 1, 3.");
            assert_eq!(super::tr_engine_error(&message), expected, "{kind}");
            assert_eq!(super::tr_engine_error(&format!("invalid parameters for `{command}`: {message}")), expected, "{kind}");
            let unknown = format!("ambiguous {kind} `{name}`; matching IDs: 1, 3; another reason");
            assert_eq!(super::tr_engine_error(&unknown), unknown);
        }
    }

    #[test]
    fn mutual_trim_extension_gap_warnings_are_translated() {
        install();
        let de = Locale::for_language("de");
        let en = Locale::for_language("en");
        let joined = "the side of `Plate` at [30, 25, 12.5] stops 5 mm short of extended `Wall`; the side of `Plate` at [30, 35, 12.5] stops 5 mm short of extended `Wall`";
        assert_eq!(en.diagnostic(joined), joined);
        assert_eq!(
            de.diagnostic(joined),
            "Die Seite von `Plate` bei [30, 25, 12.5] endet 5 mm vor dem verlängerten `Wall`; Die Seite von `Plate` bei [30, 35, 12.5] endet 5 mm vor dem verlängerten `Wall`"
        );
        let touch = "extended `Body1` touches `Body2` only at [0, 10, 0], leaving an open gap";
        assert_eq!(en.diagnostic(touch), touch);
        assert_eq!(
            de.diagnostic(touch),
            format!(
                "Das verlängerte `{}` berührt `{}` nur bei [0, 10, 0] und lässt eine offene Lücke",
                de.given_name("Body1"),
                de.given_name("Body2")
            )
        );
        let fallback = "there is an open gap between extended `Wall` and `Plate`";
        assert_eq!(en.diagnostic(fallback), fallback);
        assert_eq!(de.diagnostic(fallback), "Zwischen dem verlängerten `Wall` und `Plate` bleibt eine offene Lücke");
    }

    /// #16164: the refusal to move a point the sketch holds fixed, or projects from a body, says
    /// which of the two it is; the translation names the point as well.
    #[test]
    fn the_refusal_to_move_a_fixed_or_projected_point_is_translated() {
        install();
        let _scope = scope("de");
        assert_eq!(
            super::tr_engine_error("invalid parameters for `sketch.move`: point `p8` is projected and cannot move"),
            "Der Punkt `p8` ist projiziert und kann nicht verschoben werden"
        );
        // #35219: the refusal names the way out, and so does its translation.
        assert_eq!(
            super::tr_engine_error(
                "invalid parameters for `sketch.scale`: point `p2` is projected and follows its source: change the source, or use Break Link on it first"
            ),
            "Der Punkt `p2` ist projiziert und folgt seiner Quelle: Ändern Sie die Quelle oder wenden Sie zuerst Verknüpfung trennen auf ihn an"
        );
        assert_eq!(super::tr_engine_error("point `origin` is fixed and cannot move"), "Der Punkt `origin` ist fest und kann nicht verschoben werden");
        assert_eq!(super::tr_engine_error("another error"), "another error");
    }

    #[test]
    fn a_later_sketch_source_is_translated_without_truncating_its_name() {
        install();
        let _scope = scope("de");
        for name in ["Sketch3", "Source` comes after this sketch {name}"] {
            let message = format!(
                "sketch `{name}` comes after this sketch in the timeline, so its geometry cannot be used here. Move the source sketch earlier if its dependencies allow, or use a sketch after it."
            );
            let expected = format!(
                "Die Skizze `{name}` liegt im Verlauf nach dieser Skizze. Ihre Geometrie kann hier daher nicht verwendet werden. Verschieben Sie die Quellskizze nach vorne, wenn ihre Abhängigkeiten dies erlauben, oder verwenden Sie eine Skizze, die nach ihr liegt."
            );
            assert_eq!(super::tr_engine_error(&message), expected);
            for command in ["sketch.project", "sketch.intersect", "sketch.include_3d"] {
                assert_eq!(super::tr_engine_error(&format!("invalid parameters for `{command}`: {message}")), expected, "{command}");
            }
            let unknown = format!("sketch `{name}` is unavailable for another reason");
            assert_eq!(super::tr_engine_error(&unknown), unknown);
        }
    }

    #[test]
    fn system_tags_match_the_catalog_exact_then_base_then_english() {
        install();
        let tags = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(match_system_tags(&tags(&["zh-TW"])), "zh-TW", "exact tag");
        assert_eq!(match_system_tags(&tags(&["pt-BR"])), "pt-BR");
        assert_eq!(match_system_tags(&tags(&["en-GB"])), "en-GB");
        assert_eq!(match_system_tags(&tags(&["zh-CN"])), "zh", "base language of zh-CN");
        assert_eq!(match_system_tags(&tags(&["de-AT"])), "de");
        assert_eq!(match_system_tags(&tags(&["zh_CN"])), "zh", "underscores normalize");
        assert_eq!(match_system_tags(&tags(&["FR"])), "fr", "case-insensitive");
        assert_eq!(match_system_tags(&tags(&["nl"])), "nl", "bare base tag");
        assert_eq!(match_system_tags(&tags(&["pt-PT"])), "pt-PT", "exact tag");
        assert_eq!(match_system_tags(&tags(&["xx-YY"])), "en", "unknown: English");
        assert_eq!(match_system_tags(&tags(&[])), "en", "nothing: English");
        assert_eq!(match_system_tags(&tags(&["xx-YY", "de-DE"])), "de", "the first tag that matches wins");
        // #10306: a Chinese tag goes by its script, else by its region.
        for (tag, want) in [
            ("zh-Hant-TW", "zh-TW"),
            ("zh-Hant-HK", "zh-TW"),
            ("zh-Hant", "zh-TW"),
            ("zh_Hant_MO", "zh-TW"),
            ("ZH-HANT-tw", "zh-TW"),
            ("zh-Hant-CN", "zh-TW"),
            ("zh-HK", "zh-TW"),
            ("zh-MO", "zh-TW"),
            ("zh-Hans-CN", "zh"),
            ("zh-Hans", "zh"),
            ("zh-Hans-TW", "zh"),
            ("zh-SG", "zh"),
            ("zh", "zh"),
        ] {
            assert_eq!(match_system_tags(&tags(&[tag])), want, "{tag}");
        }
        // Other languages keep the exact tag, then the base language.
        assert_eq!(match_system_tags(&tags(&["sk-SK"])), "sk");
        // Serbian in Latin script is only used when chosen by hand: every Serbian system tag,
        // with or without a script, keeps Cyrillic, as before sr-Latn existed.
        for tag in ["sr-Latn-RS", "sr_Latn", "sr-Latn", "sr-Cyrl-RS", "sr-RS"] {
            assert_eq!(match_system_tags(&tags(&[tag])), "sr", "{tag}");
        }
        assert_eq!(match_system_tags(&tags(&["zhx-TW", "de"])), "de", "only zh itself is Chinese");
    }

    /// Tests name English words, so the PC's own language never reaches them (#10297).
    #[test]
    fn tests_take_english_as_the_system_language() {
        install();
        assert_eq!(system_language(), "en");
    }

    /// A saved language is never overridden: only `system` resolves through the OS (#10138).
    #[test]
    fn a_saved_language_choice_is_never_overridden() {
        install();
        assert_eq!(Locale::for_language("de").name(), "Deutsch");
        assert_eq!(Locale::for_language("zh-TW").name(), "繁體中文");
        assert_eq!(effective_language("de"), "de");
        assert_eq!(effective_language("ja"), "ja");
        // A first start has no saved language: the default follows the system.
        assert_eq!(crate::prefs::Prefs::default().language, SYSTEM);
        // A saved choice in the settings file wins over the default.
        let saved: crate::prefs::Prefs = serde_json::from_str(r#"{"language":"ja"}"#).unwrap();
        assert_eq!(saved.language, "ja");
        // `system` is a preference value, not a catalog: it never enters the language list.
        assert!(!is_supported(SYSTEM));
        assert!(is_supported(effective_language(SYSTEM)), "system resolves to a catalog");
    }

    #[test]
    fn theme_options_resolved_labels_are_verbatim_and_restore_catalog_adapters() {
        install();
        let _language = scope("de");
        assert_eq!(tr_label("Profile"), "Profil");
        {
            let _labels = resolved_labels();
            assert_eq!(tr_label("Profile"), "Profile");
            assert_eq!(tr_label("ui.cancel"), "ui.cancel");
            assert_ne!(tr_by_id("ui.cancel"), "ui.cancel", "stable catalog messages remain translated");
            {
                let _nested = resolved_labels();
                assert_eq!(tr_label("Profile"), "Profile");
            }
            assert_eq!(tr_label("Profile"), "Profile");
        }
        assert_eq!(tr_label("Profile"), "Profil");
    }

    use super::*;

    #[test]
    fn navigation_held_key_ships_in_the_packed_runtime_catalogs() {
        // Read the app's packed catalogs directly: the kit's test catalog must not
        // make a missing production message pass this regression.
        let id = "prefs.navigation.held_key";
        assert_eq!(ENGLISH.messages().get(id).map(String::as_str), Some("Held key"), "shipped English: {id}");
        for catalog in [&ARABIC, &GERMAN, &HEBREW, &JAPANESE, &KOREAN, &VIETNAMESE, &CHINESE] {
            assert!(catalog.messages().get(id).is_some_and(|text| !text.trim().is_empty()), "{}: {id}", catalog.id);
        }
    }

    /// Strings a pull request adds under `assets/locales/pending/` work before they are folded
    /// into the catalogs (the build merges them in).
    #[test]
    fn pending_messages_are_in_the_catalogs() {
        install();
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/locales/pending");
        for entry in std::fs::read_dir(dir).unwrap().filter_map(Result::ok).filter(|e| e.path().extension().is_some_and(|x| x == "json")) {
            let pending: BTreeMap<String, Messages> = serde_json::from_str(&std::fs::read_to_string(entry.path()).unwrap()).unwrap();
            for (locale, messages) in pending {
                for (id, text) in messages {
                    // The catalogs hand right-to-left text out in display order (`solidcraft_ui_text::bidi`);
                    // pending files hold it in reading order, as the catalogs do (#7527).
                    assert_eq!(Locale::for_language(&locale).text(&id), solidcraft_ui_text::bidi::visual_template(&text), "{locale}: {id}");
                }
            }
        }
    }

    /// The byte Windows-1252 gives `c`, with U+0080 to U+00FF standing for themselves (the
    /// bytes 1252 leaves undefined decode to those code points in the usual mis-reading).
    fn cp1252_byte(c: char) -> Option<u8> {
        const HIGH: [char; 32] = [
            '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–',
            '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
        ];
        match c as u32 {
            0..=0x7f | 0xa0..=0xff => Some(c as u8),
            _ => HIGH.iter().position(|&h| h == c).map(|i| 0x80 + i as u8),
        }
    }

    /// `text` read back as the UTF-8 it was before someone decoded it as Windows-1252, when it
    /// is that (`wÃ¤hlen` gives `wählen`); `None` for ordinary text.
    fn undo_cp1252_misread(text: &str) -> Option<String> {
        let bytes: Vec<u8> = text.chars().map(cp1252_byte).collect::<Option<_>>()?;
        String::from_utf8(bytes).ok().filter(|fixed| fixed != text)
    }

    /// No message is mojibake: UTF-8 read as Windows-1252 and saved again, which showed the
    /// Finger Joint dialog as Latin symbols in Arabic (#28925). Checks the catalog files and
    /// pending files as written, so a bad batch fails here before it ships.
    #[test]
    fn no_message_is_utf8_misread_as_windows_1252() {
        // Real text whose characters also happen to spell valid UTF-8 bytes.
        const GENUINE: &[(&str, &str)] = &[("fi", "Sort Z to A")];
        assert_eq!(undo_cp1252_misread("gewÃ¼nschten Reihenfolge wÃ¤hlen"), Some("gewünschten Reihenfolge wählen".into()));
        assert_eq!(undo_cp1252_misread("Ø§Ù„ØµÙ\u{81}Ø§Ø¦Ø\u{ad}"), Some("الصفائح".into()));
        assert_eq!(undo_cp1252_misread("æ\u{9d}¿"), Some("板".into()), "undefined 1252 bytes pass through");
        assert_eq!(undo_cp1252_misread("Gebürstet, längs"), None);
        assert_eq!(undo_cp1252_misread("Rør Ølæg"), None);
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/locales");
        let mut found = Vec::new();
        let mut check = |locale: &str, messages: BTreeMap<String, serde_json::Value>| {
            for (id, text) in messages {
                if let Some(fixed) = text.as_str().and_then(undo_cp1252_misread)
                    && !GENUINE.contains(&(locale, id.as_str()))
                {
                    found.push(format!("{locale}: {id}: {text:?} should read {fixed:?}"));
                }
            }
        };
        let json = |path: &std::path::Path| path.extension().is_some_and(|x| x == "json");
        for path in std::fs::read_dir(&dir).unwrap().filter_map(Result::ok).map(|e| e.path()).filter(|p| json(p)) {
            let locale = path.file_stem().unwrap().to_string_lossy().into_owned();
            check(&locale, serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap());
        }
        for path in std::fs::read_dir(dir.join("pending")).unwrap().filter_map(Result::ok).map(|e| e.path()).filter(|p| json(p)) {
            let pending: BTreeMap<String, BTreeMap<String, serde_json::Value>> =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            for (locale, messages) in pending {
                check(&locale, messages);
            }
        }
        assert!(found.is_empty(), "mojibake in assets/locales:\n{}", found.join("\n"));
    }

    /// A sheet SolidCraft named is shown in the interface language, and a name someone typed as
    /// typed. A body or component called "Sheet 1" is not a sheet, so it keeps its name (#28975).
    #[test]
    fn default_sheet_names_are_translated_and_typed_ones_are_not() {
        install();
        for (language, want) in [("de", "Blatt 2"), ("fr", "Feuille 2"), ("ja", "シート2"), ("en", "Sheet 2"), ("en-GB", "Sheet 2")] {
            let _language = scope(language);
            assert_eq!(tr_sheet_name("Sheet 2"), want, "{language}");
            for typed in ["Sheet", "Sheet A", "Sheet 2b", "sheet 2", "Front plate", "Body2", "Sketch1", "Untitled"] {
                assert_eq!(tr_sheet_name(typed), typed, "{language}: typed");
            }
            assert_eq!(tr_name("Sheet 2"), "Sheet 2", "{language}: a body's name");
        }
    }

    /// A name someone gave is shown in display order, like a catalog message: a multi-word
    /// Hebrew name must read from the right, not with its words backwards (#10471).
    #[test]
    fn given_names_are_shown_in_display_order() {
        install();
        let _language = scope("he");
        assert_eq!(tr_name("לוח עליון קטן"), "קטן עליון לוח");
        assert_eq!(tr_name("לוח"), "לוח", "one word is shown as it is");
        assert_eq!(tr_name("Top plate"), "Top plate", "Latin is shown as it is");
        assert_eq!(tr_name("Body2"), tr_by_id("browser.body_name").replace("{number}", "2"), "default names stay translated");
        let body = tr_by_id("browser.body_name").replace("{number}", "1");
        let expected = tr_by_id("browser.split_piece").replace("{name}", &body).replace("{number}", "1");
        assert_eq!(tr_name("Body1 (1)"), expected, "split pieces of default names stay translated");
        let _arabic = scope("ar");
        assert_eq!(tr_name("لوحة علوية صغيرة"), "صغيرة علوية لوحة");
    }

    #[test]
    fn construction_operation_names_exist_in_every_supported_catalog() {
        install();
        let family = crate::sketch_families::family("sketch.construction_line").unwrap();
        for catalog in LOCALES {
            assert!(catalog.messages().get("ui.construction.ribbon_label").is_some_and(|v| !v.trim().is_empty()), "{}: ribbon label", catalog.id);
            for id in family.commands {
                let key = format!("cmd.{id}");
                assert!(catalog.messages().get(&key).is_some_and(|v| !v.trim().is_empty()), "{}: {key}", catalog.id);
            }
        }
    }

    #[test]
    fn alias_resolution_regression() {
        install();
        static LEGACY: Catalog = Catalog::new("test-legacy", "Test", r#"{"Pitch":"legacy pitch"}"#);
        static ALIAS: Catalog = Catalog::new("test-alias", "Test", r#"{"coupling.pitch":"mechanical pitch"}"#);
        assert_eq!(ENGLISH.messages().get("Pitch").map(String::as_str), Some("Pitch"));
        assert_eq!(ENGLISH.messages().get("coupling.pitch").map(String::as_str), Some("Pitch"));
        let legacy = Locale::new(&LEGACY);
        assert_eq!(legacy.label("Pitch"), "legacy pitch");
        assert_eq!(legacy.label("coupling.pitch"), "Pitch");
        let alias = Locale::new(&ALIAS);
        assert_eq!(alias.label("Pitch"), "mechanical pitch");
        assert_eq!(alias.label("coupling.pitch"), "mechanical pitch");
        assert_eq!(alias.label("original unknown caption"), "original unknown caption");
    }

    #[test]
    fn timeline_feature_hint_comes_from_the_catalog() {
        install();
        let id = "timeline.feature_hint";
        let english = "Double-click to edit · drag to reorder · right-click for more";
        assert_eq!(ENGLISH.messages().get(id).map(String::as_str), Some(english));
        for language in ["en", "ja", "zh", "de", "ko", "es"] {
            let _scope = scope(language);
            let hint = tr_by_id(id);
            assert_eq!(hint, Locale::for_language(language).text(id));
            assert_ne!(hint, id);
            if ["ja", "zh", "de", "ko"].contains(&language) {
                assert_ne!(hint, english, "{language}: the hint must be translated");
            }
        }
    }

    #[test]
    fn save_cache_warnings_read_in_the_interface_language() {
        install();
        let messages = [
            "Model cache not saved: a sketch is being edited; opening this design will rebuild its model.",
            "Model cache not saved: there are no evaluated bodies to cache; opening this design will rebuild its model.",
            "Model cache not saved: feature Fillet {1} has an error; opening this design will rebuild its model.",
            "Model cache saved partially: feature Fillet {1} has an error and was left out of the cache; opening this design will re-evaluate only that feature.",
            "Model cache saved partially: 3 features with errors (including Fillet {1}) were left out of the cache; opening this design will re-evaluate only those features.",
            "Saved, but the design is 12 MB, over the 10 MB design file limit. Raise the limit in Preferences > General > File size limits, or start SolidCraft with --max-file-size (for example --max-file-size 2GB).",
            "Design saved. Reopening it requires a higher file-size limit for its unpacked contents. The web app can't open larger files; the desktop app can raise the limit.",
        ];
        for message in messages {
            assert_eq!(Locale::for_language("en").diagnostic(message), message, "English stays unchanged");
            for language in ["ar", "de", "he", "ja", "ko", "vi", "zh"] {
                let translated = Locale::for_language(language).diagnostic(message);
                assert_ne!(translated, message, "{language}: the save warning must be translated");
                assert!(!translated.contains("Model cache") && !translated.contains("opening this design"), "{language}: {translated}");
            }
        }
        let zh = Locale::for_language("zh").diagnostic(messages[0]);
        assert!(zh.contains("正在编辑草图") && zh.contains("重新构建模型"), "{zh}");
        let zh = Locale::for_language("zh").diagnostic(messages[1]);
        assert!(zh.contains("没有可缓存的已求值实体") && zh.contains("重新构建模型"), "{zh}");
        // Right-to-left catalogs hand out display order, where the first clause in reading
        // order sits on the right. The size/limit reason must be read before the "raise the
        // limit" guidance, so in the string egui draws the guidance anchor (`max-file-size`)
        // must be left of the size (`12`). The bidi pass keeps the ASCII run intact but may
        // move its surrounding punctuation, so match the run without its leading dashes.
        // Joining two display-order clauses used to put the guidance on the right, i.e. first
        // in reading order.
        for language in ["ar", "he"] {
            let translated = Locale::for_language(language).diagnostic(messages[5]);
            let guidance = translated.find("max-file-size").unwrap_or_else(|| panic!("{language}: no guidance anchor: {translated}"));
            let size = translated.find("12").unwrap_or_else(|| panic!("{language}: no size anchor: {translated}"));
            assert!(guidance < size, "{language}: limit clause must precede guidance in reading order: {translated}");
        }
        // Unknown cache refusals keep their detail verbatim rather than being masked.
        let other =
            "Model cache not saved: a body could not be stored exactly: native body encoding failed; opening this design will rebuild its model.";
        let translated = Locale::for_language("zh").diagnostic(other);
        assert!(translated.contains("native body encoding failed"), "{translated}");
        assert!(translated.starts_with("模型缓存未保存："), "{translated}");

        // A partial cache can also name bodies whose exact state could not be stored, with
        // or without a following feature-error clause. Keep the refusal detail verbatim.
        let refusals = [
            "Model cache saved partially: body 'Boss {1}' in feature 'Pocket {2}' could not be stored exactly: native body encoding failed; 1 feature left without a cached state, which opening this design will evaluate again.",
            "Model cache saved partially: body 'Boss {1}' could not be stored exactly: native body encoding failed; a body in feature 'Pocket {2}' could not be stored exactly: kernel refused; 2 features left without a cached state, which opening this design will evaluate again.",
            "Model cache saved partially: body 'Boss {1}' could not be stored exactly: native body encoding failed; 1 feature left without a cached state, which opening this design will evaluate again. feature Pocket {2} has an error and was left out of the cache; opening this design will re-evaluate only that feature.",
            "Model cache saved partially: body 'Boss {1}' could not be stored exactly: native body encoding failed; 2 features left without a cached state, which opening this design will evaluate again. 3 features with errors (including Fillet {1}) were left out of the cache; opening this design will re-evaluate only those features.",
        ];
        for message in refusals {
            assert_eq!(Locale::for_language("en").diagnostic(message), message, "English stays unchanged");
            for language in ["ar", "de", "he", "ja", "ko", "vi", "zh"] {
                let translated = Locale::for_language(language).diagnostic(message);
                assert_ne!(translated, message, "{language}: the body-refusal warning must be translated");
                assert!(!translated.contains("Model cache saved partially"), "{language}: {translated}");
                assert!(translated.contains("native body encoding failed"), "{language}: refusal detail stays verbatim: {translated}");
            }
        }
        let zh = Locale::for_language("zh").diagnostic(refusals[0]);
        assert!(zh.contains("模型缓存已部分保存") && zh.contains("重新求值"), "{zh}");

        // A feature name may itself contain one of the terminal clauses. Only the trailing
        // clause is framing: splitting at its first occurrence would truncate the name and
        // leave the warning untranslated.
        let embedded = [
            "Model cache not saved: feature A) were left out of the cache; opening this design will re-evaluate only those features. has an error; opening this design will rebuild its model.",
            "Model cache saved partially: 2 features with errors (including A) were left out of the cache; opening this design will re-evaluate only those features.) were left out of the cache; opening this design will re-evaluate only those features.",
            "Model cache saved partially: body 'Boss {1}' in feature 'A left without a cached state, which opening this design will evaluate again' could not be stored exactly: native body encoding failed; 1 feature left without a cached state, which opening this design will evaluate again.",
            "Model cache saved partially: body 'Boss {1}' in feature 'A left without a cached state, which opening this design will evaluate again' could not be stored exactly: native body encoding failed; 1 feature left without a cached state, which opening this design will evaluate again. feature Pocket {2} has an error and was left out of the cache; opening this design will re-evaluate only that feature.",
        ];
        for message in embedded {
            assert_eq!(Locale::for_language("en").diagnostic(message), message, "English stays unchanged");
            for language in ["ar", "de", "he", "ja", "ko", "vi", "zh"] {
                let translated = Locale::for_language(language).diagnostic(message);
                assert_ne!(translated, message, "{language}: a terminal clause inside a feature name must not block translation: {translated}");
                assert!(!translated.contains("Model cache"), "{language}: {translated}");
            }
        }
    }

    #[test]
    fn every_engine_save_cache_reason_stays_translated() {
        install();
        // Pin the mapping to the engine's literals: reword a reason there and the
        // `contains` check fails until the catalogs and `save_warning` are updated,
        // instead of quietly showing English inside a translated sentence.
        const FILE_RS: &str = include_str!("../../engine/src/cmd/file.rs");
        const MODEL_CACHE_RS: &str = include_str!("../../doc/src/model_cache.rs");
        let reasons = [
            ("there are no evaluated bodies to cache", FILE_RS),
            ("a sketch is being edited", FILE_RS),
            ("a component was moved and its position not captured yet", FILE_RS),
            ("the cache could not fit or be encoded within the design file budget", FILE_RS),
            ("the model has not been evaluated yet", MODEL_CACHE_RS),
            ("the model was not up to date with the design", MODEL_CACHE_RS),
            ("the design still uses legacy face or edge names", MODEL_CACHE_RS),
            ("an imported file's parts were still being checked (a save once the check ends keeps it)", MODEL_CACHE_RS),
            ("a feature's geometry check was still running (a save once it ends keeps it)", MODEL_CACHE_RS),
            ("an imported file's parts were healed after evaluation (a save once it updates keeps it)", MODEL_CACHE_RS),
        ];
        for (reason, source) in reasons {
            assert!(source.contains(reason), "the engine no longer emits {reason:?}; update the mapping and this list");
            let message = format!("Model cache not saved: {reason}; opening this design will rebuild its model.");
            assert_eq!(Locale::for_language("en").diagnostic(&message), message, "English stays unchanged");
            for language in ["ar", "de", "he", "ja", "ko", "vi", "zh"] {
                let translated = Locale::for_language(language).diagnostic(&message);
                assert_ne!(translated, message, "{language}: {reason:?} must be translated");
                assert!(!translated.contains(reason), "{language}: English reason left in {translated}");
            }
        }
    }

    #[test]
    fn sheet_recognition_refusals_translate_with_literal_face_and_point() {
        install();
        for message in [
            "Cannot recognise sheet metal: a hem or fold follows a bend at face `F4:side` at (1.000, 2.000, 3.000). This torus face curves in two directions and cannot be unfolded. The solid is unchanged. Pick this face in Skip Faces to leave it out.",
            "Cannot recognise sheet metal: face `F4:side` at (1.000, 2.000, 3.000) is not accounted for by a panel, bend, roll or sheet edge. The solid is unchanged. The same goes for: `F5` (4.000, 5.000, 6.000), `F6` (7.000, 8.000, 9.000). Pick all of these faces in Skip Faces to leave them out.",
            "Material is missing from the recognised sheet at face `F4:side` at (1.000, 2.000, 3.000). This torus face curves in two directions and cannot be unfolded. This saved recognition keeps its previous result.",
            "Material is missing from the recognised sheet at face `F4:side` at (1.000, 2.000, 3.000). The face is not accounted for by a panel, bend, roll or sheet edge. This saved recognition keeps its previous result.",
        ] {
            let wrapped = format!("sheet.recognize: {message}; another warning");
            assert_eq!(Locale::for_language("en").diagnostic(&wrapped), wrapped.replace("recognise", "recognize"));
            assert_eq!(Locale::for_language("en-GB").diagnostic(&wrapped), wrapped);
            let translated = Locale::for_language("de").diagnostic(&wrapped);
            assert_ne!(translated, wrapped);
            assert!(translated.contains("`F4:side`") && translated.contains("(1.000, 2.000, 3.000)"), "{translated}");
            assert!(!translated.contains("Skip Faces"), "the way out is translated too: {translated}");
            if message.contains("The same goes for") {
                assert!(translated.contains("`F5` (4.000, 5.000, 6.000), `F6` (7.000, 8.000, 9.000)"), "{translated}");
            }
            assert!(translated.starts_with("sheet.recognize: ") && translated.ends_with("; another warning"));
        }
    }

    #[test]
    fn empty_boolean_component_diagnostic_translates_with_literal_names() {
        install();
        let message = "solid.extrude: there is no body to cut or intersect in component 'Part {1}'; the tool may overlap 'Bracket' in component 'Imported STEP' — activate that component or pick the body as a target";
        assert_eq!(Locale::for_language("en").diagnostic(message), message);
        for (language, prefix) in [("ja", "solid.extrude: コンポーネント"), ("zh", "solid.extrude: 组件")] {
            let translated = Locale::for_language(language).diagnostic(message);
            assert!(translated.starts_with(prefix), "{translated}");
            for name in ["Part {1}", "Bracket", "Imported STEP"] {
                assert!(translated.contains(name), "{translated}");
            }
        }
        let plain = "there is no body to cut or intersect";
        assert_eq!(Locale::for_language("ja").diagnostic(plain), plain);
    }

    #[test]
    fn reselect_reference_diagnostic_translates_with_the_feature_and_reference_as_given() {
        install();
        let message = solidcraft_engine::doc::DocError::reselect("F4:side:c1#1|F4:top").in_feature("Fillet {2}").to_string();
        assert_eq!(Locale::for_language("en").diagnostic(&message), message);
        for language in ["ar", "de", "he", "ja", "ko", "zh"] {
            let translated = Locale::for_language(language).diagnostic(&message);
            assert_ne!(translated, message, "{language}");
            // Right-to-left text comes back in display order, so only what it holds is checked.
            assert!(translated.contains("Fillet {2}") && translated.contains("`F4:side:c1#1|F4:top`"), "{language}: {translated}");
        }
        // A T-spline's says how to pick again, in each language.
        for reference in ["side t0's edge F1:+y|F1:+z", "the fill's rim's edge F1:+y|F1:+z", "the replaced face F1:+z"] {
            let message = solidcraft_engine::doc::DocError::reselect(reference).in_feature("Sheet").to_string();
            assert!(message.contains(". Tip: "), "{message}");
            assert_eq!(Locale::for_language("en").diagnostic(&message), message);
            // Saved before there was a tip, it is read as the same message; with other words after it, not.
            let saved = message.split_once(". Tip: ").map(|(saved, _)| saved).unwrap_or_default();
            assert_eq!(solidcraft_engine::doc::reselect_parts(saved), Some(("Sheet", reference)));
            assert_eq!(solidcraft_engine::doc::reselect_parts(&format!("{saved} later")), None);
            for language in ["ar", "de", "he", "ja", "ko", "vi", "zh"] {
                let locale = Locale::for_language(language);
                assert_eq!(locale.diagnostic(saved), locale.diagnostic(&message), "{language}");
                let plain = tr!(locale, "diagnostic.reselect_reference", feature = "Sheet", reference = reference);
                let translated = locale.diagnostic(&message);
                assert!(translated.contains(reference) && translated.chars().count() > plain.chars().count() + 10, "{language}: {translated}");
            }
        }
    }

    /// A pick on a face of a feature that failed is said in each language with both names as given.
    #[test]
    fn a_pick_on_a_failed_feature_keeps_both_names() {
        install();
        let message = solidcraft_engine::doc::maker_failed_message("Fillet {2}", "Rim `, which failed; fix ` {5}");
        assert_eq!(solidcraft_engine::doc::maker_failed_parts(&message), Some(("Fillet {2}", "Rim `, which failed; fix ` {5}")));
        assert_eq!(solidcraft_engine::doc::reselect_parts(&message), None);
        assert_eq!(Locale::for_language("en").diagnostic(&message), message);
        for language in ["ar", "de", "eu", "he", "ja", "ko", "vi", "zh"] {
            let translated = Locale::for_language(language).diagnostic(&message);
            assert_ne!(translated, message, "{language}");
            assert!(translated.contains("Fillet {2}") && translated.contains("{5}"), "{language}: {translated}");
        }
    }

    #[test]
    fn a_step_to_check_after_opening_an_old_design_keeps_its_name() {
        install();
        for (steps, more) in [(vec!["Lobe {2}"], 0), (vec!["Lobe {2}", "Lobe 3"], 0), (vec!["Lobe {2}", "Lobe 3", "Lobe 4"], 225)] {
            let message = solidcraft_engine::doc::old_profile_places::PicksToCheck { steps: steps.clone(), more }.message();
            assert_eq!(Locale::for_language("en").diagnostic(&message), message);
            for language in ["ar", "de", "eu", "he", "ja", "ko", "vi", "zh"] {
                let translated = Locale::for_language(language).diagnostic(&message);
                assert_ne!(translated, message, "{language}");
                assert!(steps.iter().all(|step| translated.contains(step)), "{language}: {translated}");
                assert_eq!(translated.contains("225"), more > 0, "{language}: {translated}");
            }
        }
    }

    #[test]
    fn a_lost_edge_keeps_each_feature_name_apart_from_the_words_around_it() {
        use solidcraft_engine::doc::DocError;
        use solidcraft_engine::doc::lost_edge::{LostEdge, LostFace};
        install();
        let face = |role, feature: &str| LostFace { role, feature: feature.to_string() };
        let message = |edge: LostEdge| DocError::reselect_described("F4:top", edge.to_string()).in_feature("Fillet1").to_string();
        let between = message(LostEdge::Between(face("top", "Stock meets Fixture"), face("side", "Stock meets Fixture")));
        let en = Locale::for_language("en").diagnostic(&between);
        assert!(en.contains("edge where top face of Stock meets Fixture meets side face of Stock meets Fixture"), "{en}");
        assert!(!en.contains("F4:top"), "{en}");
        let made = message(LostEdge::MadeBy(vec!["Extrude3".to_string(), "Plate, left".to_string()]));
        for language in ["de", "ja", "ko", "vi", "zh"] {
            let locale = Locale::for_language(language);
            let translated = locale.diagnostic(&between);
            assert!(translated.contains("Stock meets Fixture") && !translated.contains("face of"), "{language}: {translated}");
            // A default name is translated; a custom one, commas and all, is kept.
            let translated = locale.diagnostic(&made);
            let extrude = locale.given_name("Extrude3");
            assert!(translated.contains(&extrude) && translated.contains("Plate, left"), "{language}: {translated}");
            assert!(!translated.contains("edge made by") && !translated.contains('"'), "{language}: {translated}");
        }
        // Right-to-left names come back in display order.
        let hebrew = Locale::for_language("he");
        let name = "לוח עליון קטן";
        let translated = hebrew.diagnostic(&message(LostEdge::MadeBy(vec![name.to_string()])));
        assert!(translated.contains(&hebrew.given_name(name)), "{translated}");
    }

    #[test]
    fn stitch_open_edges_diagnostic_preserves_names_counts_and_other_warnings() {
        install();
        let names = ["A", "Plate ` {body} {count}", "Plate` remains open (boundary edges: 2). {body}", "Plate; Stitch result `Insert"];
        for body in names {
            // The backticks in a name are doubled; a design saved before that has them single.
            for ((before, after), written) in [("", ""), ("surface.stitch: ", "; another warning")]
                .into_iter()
                .flat_map(|around| [body.to_string(), body.replace('`', "``")].map(|written| (around, written)))
            {
                let message = format!("{before}Stitch result `{written}` remains open (boundary edges: 14).{after}");
                let shown = format!("{before}Stitch result `{body}` remains open (boundary edges: 14).{after}");
                assert_eq!(Locale::for_language("en").diagnostic(&message), shown);
                for language in ["ar", "de", "he", "ja", "ko", "vi", "zh"] {
                    let translated = Locale::for_language(language).diagnostic(&message);
                    assert_ne!(translated, message, "{language}");
                    assert!(translated.contains(body) && translated.contains("14"), "{language}: {translated}");
                    assert!(translated.starts_with(before) && translated.ends_with(after), "{language}: {translated}");
                }
            }
        }
    }

    /// The sentence that follows a Stitch's open edges, and stands alone in a Trim that stitches
    /// (#24356), read in the interface's language with its count and point, and the open-edges
    /// sentence as before.
    #[test]
    fn a_face_left_apart_at_a_shared_edge_is_said_in_the_interface_language() {
        install();
        let open = "Stitch result `A` remains open (boundary edges: 16).";
        let at = "(0.000, 1.500, 10.000)";
        let one = format!(
            "1 edge lies along an edge that two other faces already share, near {at}: an edge joins only two faces, so the faces there are not all joined."
        );
        let several = format!(
            "27 edges each lie along an edge that two other faces already share, the first near {at}: an edge joins only two faces, so the faces there are not all joined."
        );
        for (before, message, id, count) in [
            (format!("{open} "), &one, "diagnostic.stitch_shared_edge_one", ""),
            (format!("{open} "), &several, "diagnostic.stitch_shared_edge", "27"),
            (String::new(), &one, "diagnostic.stitch_shared_edge_one", ""),
        ] {
            let text = format!("{before}{message}; another warning");
            assert_eq!(Locale::for_language("en").diagnostic(&text), text);
            for language in ["ar", "de", "he", "ja", "ko", "vi", "zh"] {
                let locale = Locale::for_language(language);
                let expected = format!("{}{}; another warning", locale.diagnostic(&before), locale.format(id, &[("count", count), ("at", at)]));
                assert_eq!(locale.diagnostic(&text), expected, "{language}");
                assert!(!expected.contains("two") && expected.contains(at) && expected.contains(count), "{language}: {expected}");
            }
        }
        // A pattern of a Stitch says it of each result left open: each is translated as it is alone,
        // and what stands around them is kept.
        let other = "Stitch result `B (1)` remains open (boundary edges: 9).";
        let text = format!("a warning; {open} {one}; {other} {several}; another warning");
        assert_eq!(Locale::for_language("en").diagnostic(&text), text);
        for language in ["ar", "de", "he", "ja", "ko", "vi", "zh"] {
            let locale = Locale::for_language(language);
            let alone = |said: String| locale.diagnostic(&said);
            let expected = format!("a warning; {}; {}; another warning", alone(format!("{open} {one}")), alone(format!("{other} {several}")));
            assert_eq!(locale.diagnostic(&text), expected, "{language}");
            assert!(!expected.contains("remains open") && !expected.contains("two other faces"), "{language}: {expected}");
        }
        // The same where a result's name holds the words another result starts with, or a whole result.
        for name in ["Plate; Stitch result `Insert", "Lid` remains open (boundary edges: 1).; Stitch result `Base"] {
            let named = format!("Stitch result `{}` remains open (boundary edges: 9).", name.replace('`', "``"));
            for named_first in [true, false] {
                let both = |named: &str, open: &str| {
                    let (first, second) = if named_first { (named, open) } else { (open, named) };
                    format!("a warning; {first}; {second}; another warning")
                };
                let text = both(&named, open);
                let english = both(&format!("Stitch result `{name}` remains open (boundary edges: 9)."), open);
                assert_eq!(Locale::for_language("en").diagnostic(&text), english);
                for language in ["ar", "de", "he", "ja", "ko", "vi", "zh"] {
                    let locale = Locale::for_language(language);
                    let said = |name: &str, count: &str| locale.format("diagnostic.stitch_open_edges", &[("body", name), ("count", count)]);
                    assert_eq!(locale.diagnostic(&text), both(&said(name, "9"), &said("A", "16")), "{language}");
                }
            }
        }
    }

    /// What a Trim or a Stitch says of a gap left open, alone, after another warning and after a
    /// Stitch's open edges, each sentence in the interface's language with its names, points,
    /// width and count.
    #[test]
    fn a_gap_left_open_is_said_in_the_interface_language() {
        install();
        let (at, there) = ("(3.000, 0.000, 10.000)", "(0.000, 3.000, 10.000)");
        let one = format!("The side of `Lid` near {at} stops up to 0.0578 mm short of `Base`: the gap between them is left open.");
        let both = format!(
            "The sides of `Lid` near {at} and of `Base` near {there} stop up to 3 mm short of each other: the gap between them is left open."
        );
        let text = format!("{one} {both} 1 more such gap is left open. 27 more such gaps are left open.; another warning");
        assert_eq!(Locale::for_language("en").diagnostic(&text), text);
        let open = "Stitch result `Lid` remains open (boundary edges: 16).";
        for language in ["ar", "de", "he", "ja", "ko", "vi", "zh"] {
            let locale = Locale::for_language(language);
            let names = [("body", "Lid"), ("other", "Base"), ("at", at), ("other_at", there)];
            let with = |width| names.into_iter().chain([("width", width)]).collect::<Vec<_>>();
            let expected = format!(
                "{} {} {} {}; another warning",
                locale.format("diagnostic.side_left_short", &with("0.0578")),
                locale.format("diagnostic.sides_left_short", &with("3")),
                locale.format("diagnostic.more_gap_left_open", &[]),
                locale.format("diagnostic.more_gaps_left_open", &[("count", "27")]),
            );
            assert_eq!(locale.diagnostic(&text), expected, "{language}");
            assert!(
                !expected.contains("short") && [at, there, "0.0578", "27", "Lid", "Base"].iter().all(|s| expected.contains(s)),
                "{language}: {expected}"
            );
            assert_eq!(locale.diagnostic(&format!("{open} {text}")), format!("{} {expected}", locale.diagnostic(open)), "{language}");
            let beside = format!(
                "1 edge lies along an edge that two other faces already share, near {at}: an edge joins only two faces, so the faces there are not all joined."
            );
            assert_eq!(locale.diagnostic(&format!("{beside}; {text}")), format!("{}; {expected}", locale.diagnostic(&beside)), "{language}");
        }
    }

    /// What a Trim or a Stitch says of the sides of a surface that run on past another, of one edge and
    /// of several, after a gap and after a Stitch's open edges, in the interface's language.
    #[test]
    fn a_side_that_runs_on_past_another_is_said_in_the_interface_language() {
        install();
        let at = "(-5.000, 30.000, 0.000)";
        let gap = format!("The side of `Lid` near {at} stops up to 3 mm short of `Base`: the gap between them is left open.");
        let one = format!("1 edge of `Wall` runs on past `Base`, near {at}: it is left open there.");
        let two = format!("27 edges of `Wall` run on past `Base`, the first near {at}: they are left open there.");
        let open = "Stitch result `Lid` remains open (boundary edges: 16).";
        let text = format!("{open} {gap} {one} {two}; another warning");
        assert_eq!(Locale::for_language("en").diagnostic(&text), text);
        for language in ["ar", "de", "he", "ja", "ko", "vi", "zh"] {
            let locale = Locale::for_language(language);
            let names = [("body", "Wall"), ("base", "Base"), ("at", at)];
            let several = names.into_iter().chain([("count", "27")]).collect::<Vec<_>>();
            let (one, two) = (locale.format("diagnostic.side_past_one", &names), locale.format("diagnostic.side_past", &several));
            let expected = format!("{} {} {one} {two}; another warning", locale.diagnostic(open), locale.diagnostic(&gap));
            assert_eq!(locale.diagnostic(&text), expected, "{language}");
            let kept = [at, "Wall", "Base"].iter().all(|s| one.contains(s) && two.contains(s)) && two.contains("27");
            assert!(kept && !expected.contains("runs on") && !expected.contains("run on"), "{language}: {expected}");
        }
        // A body named with a whole Stitch result, or with the words of these sentences: each stays the
        // name it is, in a result and in the gap and the sides said of it.
        for name in
            ["Stitch result `A` remains open (boundary edges: 1).", "Wall` runs on past `Inset", "Lid` near (1, 2, 3) stops up to 2 mm short of `B"]
        {
            let written = name.replace('`', "``");
            let gap = format!("The side of `{written}` near {at} stops up to 3 mm short of `Base`: the gap between them is left open.");
            let side = format!("1 edge of `Wall` runs on past `{written}`, near {at}: it is left open there.");
            let result = format!("Stitch result `{written}` remains open (boundary edges: 16).");
            for language in ["en", "ar", "de", "he", "ja", "ko", "vi", "zh"] {
                let locale = Locale::for_language(language);
                let gap_said = locale.format("diagnostic.side_left_short", &[("body", name), ("at", at), ("width", "3"), ("other", "Base")]);
                let side_said = locale.format("diagnostic.side_past_one", &[("body", "Wall"), ("base", name), ("at", at)]);
                let result_said = locale.format("diagnostic.stitch_open_edges", &[("body", name), ("count", "16")]);
                assert_eq!(locale.diagnostic(&format!("{gap} {side}")), format!("{gap_said} {side_said}"), "{language}");
                let all = locale.diagnostic(&format!("{result} {gap} {side}; another warning"));
                assert_eq!(all, format!("{result_said} {gap_said} {side_said}; another warning"), "{language}");
            }
        }
    }

    #[test]
    fn delete_face_grown_note_is_translated_with_its_count() {
        install();
        use solidcraft_engine::kernel::Growth;
        let growths = [
            (Growth::Continued, "continued"),
            (Growth::Enclosed, "enclosed"),
            (Growth::Emptied, "emptied"),
            (Growth::Stranded, "stranded"),
            (Growth::Lump, "lump"),
        ];
        for (growth, key) in growths {
            let note = |faces: Vec<usize>| solidcraft_engine::doc::GrownFaces { body: "Plate".into(), faces, growth }.notice();
            let (one, three) = (note(vec![6]), note(vec![6, 7, 8]));
            let message = format!("deleted; a plane; {one} {three}");
            assert_eq!(Locale::for_language("en").diagnostic(&message), message);
            for language in ["ar", "de", "he", "ja", "ko", "vi", "zh"] {
                let translated = Locale::for_language(language).diagnostic(&message);
                let locale = Locale::for_language(language);
                let expected = format!(
                    "deleted; a plane; {} {}",
                    locale.format(&format!("diagnostic.delete_face_grew_{key}_one"), &[("count", "1")]),
                    locale.format(&format!("diagnostic.delete_face_grew_{key}"), &[("count", "3")])
                );
                assert_eq!(translated, expected, "{language} {key}");
                assert!(!translated.contains("also removed") && translated.contains('3'), "{language}: {translated}");
            }
        }
    }

    /// #42675: a Shell can say that a wall is thin and that metal stands over the opening. Both notes are
    /// translated, each with its own place.
    #[test]
    fn a_shells_two_opening_notes_are_both_translated() {
        install();
        use solidcraft_engine::doc::{over_opening_notice, thin_wall_notice};
        let message = format!("{}; {}", thin_wall_notice([1.0, 2.0, 3.0].into()), over_opening_notice([-4.0, 5.5, 0.0].into()));
        assert_eq!(Locale::for_language("en").diagnostic(&message), message);
        for language in ["ar", "he", "ja", "vi", "zh"] {
            let locale = Locale::for_language(language);
            let thin = locale.format("diagnostic.shell_thin_beside_round", &[("point", "[1.000, 2.000, 3.000]")]);
            let over = locale.format("diagnostic.shell_metal_over_opening", &[("point", "[-4.000, 5.500, 0.000]")]);
            assert_eq!(locale.diagnostic(&message), format!("{thin}; {over}"), "{language}");
            assert!(!over.contains("metal stands") && over.contains("5.500"), "{language}: {over}");
        }
    }

    /// #42475: the note of a wall that runs out thin beside a Shell's opening keeps the place it
    /// names and what stands round it, in every complete language.
    #[test]
    fn a_shells_thin_wall_note_is_translated_with_its_place() {
        install();
        let note = solidcraft_engine::doc::thin_wall_notice([-12.5, 0.0, 7.1234].into());
        for (before, after) in [("", ""), ("Shell1: ", "; another warning")] {
            let message = format!("{before}{note}{after}");
            assert_eq!(Locale::for_language("en").diagnostic(&message), message);
            for language in ["ar", "he", "ja", "vi", "zh"] {
                let locale = Locale::for_language(language);
                let said = locale.format("diagnostic.shell_thin_beside_round", &[("point", "[-12.500, 0.000, 7.123]")]);
                assert_eq!(locale.diagnostic(&message), format!("{before}{said}{after}"), "{language}");
                assert!(!said.contains("runs out thin") && said.contains("7.123"), "{language}: {said}");
            }
        }
    }

    #[test]
    fn boundary_side_notes_are_translated_with_their_side_and_strength() {
        install();
        use solidcraft_engine::doc::boundary_notice;
        use solidcraft_engine::kernel::BoundaryNote;
        // 0.75^5 = 0.2373
        let eased = boundary_notice(&BoundaryNote::Eased { label: "U2".into(), strength: 0.237_304_687_5 });
        let turns = boundary_notice(&BoundaryNote::TurnsBack { label: "V1".into() });
        let message = format!("{eased}; {turns}");
        assert_eq!(Locale::for_language("en").diagnostic(&message), message);
        for language in ["ar", "de", "he", "ja", "ko", "vi", "zh"] {
            let locale = Locale::for_language(language);
            let expected = format!(
                "{}; {}",
                locale.format("diagnostic.boundary_side_eased", &[("side", "U2"), ("strength", "0.2373")]),
                locale.format("diagnostic.boundary_side_turns_back", &[("side", "V1")])
            );
            let translated = locale.diagnostic(&message);
            assert_eq!(translated, expected, "{language}");
            assert!(!translated.contains("turn back") && translated.contains("0.2373"), "{language}: {translated}");
        }
        // a look-alike stays as it is
        let other = "Boundary Surface: the tangent across U2 is long";
        assert_eq!(Locale::for_language("de").diagnostic(other), other);
    }

    #[test]
    fn stitch_open_edges_diagnostic_leaves_malformed_lookalikes_unchanged() {
        install();
        for count in ["", "0", "-1", "+14", "1.5", " 14", "14 ", "١٤", "184467440737095516160"] {
            let message = format!("Stitch result `A` remains open (boundary edges: {count}).");
            assert_eq!(Locale::for_language("ja").diagnostic(&message), message);
        }
        for message in [
            "Stitch result `` remains open (boundary edges: 14).",
            "Stitch result `A` remains open (boundary edges: 14)",
            "Stitch result `A` remains open (boundary edges: 14.5).",
        ] {
            assert_eq!(Locale::for_language("ja").diagnostic(message), message);
        }
    }

    #[test]
    fn profile_fallback_notes_translate_the_whole_family_keeping_curve_ids() {
        install();
        let family = [
            concat!(
                "the profile of Sketch1 bounded by `l1`, `a2` is cut by another curve now; ",
                "using the 3 pieces inside it (islands inside it stay holes)",
            ),
            concat!(
                "no profile of Sketch6 is bounded by exactly `l3`, `l9`, `a1`, `l6`, `a2`, `l7` any more ",
                "(`a1`, `a2` no longer on it, `l4` new); using the profile that shares 4 of its 6 curves",
            ),
            concat!(
                "no profile of Quarter is bounded by exactly `s1`, `s2` any more ",
                "(`s2` no longer on it, a hairline piece the profile search now leaves out); ",
                "using the profile with the rest of its curves",
            ),
            concat!(
                "the profile of Bowl that lies inside `l1`, outside `a2` is cut by another curve now; ",
                "using the 7 pieces inside it (islands inside it stay holes)",
            ),
            concat!("no profile of Bowl lies right of `l1` any more; ", "using the profile that lies the same way on 2 of those 3 curves",),
        ];
        for message in family {
            assert_eq!(Locale::for_language("en").diagnostic(message), message);
            for language in ["ar", "de", "he", "ja", "ko", "vi", "zh"] {
                let translated = Locale::for_language(language).diagnostic(message);
                assert_ne!(translated, message, "{language}");
                for id in ["l1", "l2", "l3", "l9", "a1", "a2", "l4", "l6", "l7", "s1", "s2"] {
                    if message.contains(&format!("`{id}`")) {
                        assert!(translated.contains(&format!("`{id}`")), "{language}: {translated}");
                    }
                }
                assert!(
                    translated.contains(if message.contains("no profile of Quarter") {
                        '2'
                    } else if message.contains("of its 6 curves") {
                        '6'
                    } else if message.contains("of those 3 curves") {
                        '3'
                    } else if message.contains(" that lies ") {
                        '7'
                    } else {
                        '3'
                    }),
                    "{language}: {translated}"
                );
            }
        }
    }

    /// The warning of a real Repair Part, a box with a loose lid and a solid in it, is translated note by
    /// note, and what it says after them stays.
    #[test]
    fn what_a_repair_says_of_loose_faces_and_voids_is_translated() {
        install();
        let mut s = solidcraft_engine::Session::default();
        let mut run = |command: &str, params: serde_json::Value| s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"));
        let solid = |name: &str, z: f64, [side, height]: [f64; 2]| {
            let low = (20.0 - side) / 2.0;
            serde_json::json!({"length": side, "width": side, "height": height, "corner": [low, low, z], "body_name": name})
        };
        run("solid.box", solid("P", 0.0, [20.0, 10.0]));
        run("surface.unstitch", serde_json::json!({"body": "P", "faces": [[10, 10, 10]]}));
        run("solid.move", serde_json::json!({"bodies": ["Body1"], "translate": [0, 0, 0.5]}));
        run("solid.box", solid("S", 2.0, [10.0, 6.0]));
        run("surface.stitch", serde_json::json!({"bodies": ["P", "Body1", "S"], "tolerance": 0.001, "allow_open": true}));
        let said = run("body.repair", serde_json::json!({"body": "P", "patch_holes": true}))["warning"].as_str().unwrap().to_string();
        let lid = "1 loose face was left out. It is 0.5 mm away from the part, more than the gap of 0.2 mm.";
        assert_eq!(said, format!("{lid} 1 solid inside the part was made a void. Its faces pointed outwards."));
        let german = Locale::for_language("de");
        let part = |id: &str, args: &[(&str, &str)]| german.format(id, args);
        let lid_de = part("diagnostic.repair_loose_gap_one", &[("distance", "0.5 mm"), ("gap", "0.2 mm")]);
        let void_de = part("diagnostic.repair_made_void_one", &[]);
        assert!(!lid_de.contains("loose") && !void_de.contains("solid"), "{lid_de} {void_de}");
        assert_eq!(german.diagnostic(&said), format!("{lid_de} {void_de}"));
        assert_eq!(
            german.diagnostic(&format!("{lid} a hole of 4 edges is left open; more")),
            format!("{lid_de} a hole of 4 edges is left open; more")
        );
        for (id, args) in REPAIR_NOTES {
            let args: Vec<(&str, &str)> = args.iter().map(|arg| (*arg, if *arg == "count" { "3" } else { "1.25 in" })).collect();
            let english = Locale::new(&ENGLISH).format(id, &args);
            for locale in ["ar", "de", "ja", "pt-BR", "zh"] {
                let locale = Locale::for_language(locale);
                assert_eq!(locale.diagnostic(&english), locale.format(id, &args), "{id}");
                assert_ne!(locale.diagnostic(&english), english, "{id}");
            }
        }
        for other in ["1 loose face was left out.", "3 solids inside the part", "some other warning"] {
            assert_eq!(german.diagnostic(other), other);
        }
    }

    #[test]
    fn profile_fallback_notes_translate_changes_sides_and_neighbouring_warnings() {
        install();
        let joined = concat!(
            "an earlier warning; no profile of Sketch: cut is bounded by exactly `l1`, `a2` any more ",
            "(`a1` new, `l1`, `a2` no longer on it); using the profile that shares 1 of its 2 curves; ",
            "a later warning",
        );
        let translated = Locale::for_language("zh").diagnostic(joined);
        assert!(translated.starts_with("an earlier warning; "), "{translated}");
        assert!(translated.ends_with("; a later warning"), "{translated}");
        for part in ["`l1`", "`a2`", "`a1`", "1", "2", "已不在其上", "为新增"] {
            assert!(translated.contains(part), "missing {part}: {translated}");
        }

        let sided = concat!(
            "the profile of Bowl that lies inside `l1`, on both sides of `a2` is cut by another curve now; ",
            "using the 7 pieces inside it (islands inside it stay holes)",
        );
        let translated = Locale::for_language("zh").diagnostic(sided);
        for part in ["`l1`", "`a2`", "7", "内部", "两侧"] {
            assert!(translated.contains(part), "missing {part}: {translated}");
        }

        for other in [
            "no profile of Sketch1 is bounded by exactly curves any more",
            "no profile of Sketch1 is bounded by exactly `l1` any more (); using the profile that shares x of its 2 curves",
            "some other warning",
        ] {
            assert_eq!(Locale::for_language("zh").diagnostic(other), other);
        }
    }

    #[test]
    fn joined_profile_fallback_notes_are_all_localized() {
        install();
        let joined = concat!(
            "an earlier warning; ",
            "no profile of First is bounded by exactly `l1` any more (`l1` no longer on it); using the profile that shares 1 of its 2 curves; ",
            "no profile of Second is bounded by exactly `s2` any more (`s2` no longer on it, a hairline piece the profile search now leaves out); ",
            "using the profile with the rest of its curves; a later warning",
        );
        let translated = Locale::for_language("zh").diagnostic(joined);
        assert!(translated.starts_with("an earlier warning; "), "{translated}");
        assert!(translated.ends_with("; a later warning"), "{translated}");
        assert!(translated.contains("已不在其上"), "first note untranslated: {translated}");
        assert!(translated.contains("极细部分"), "second note untranslated: {translated}");
        assert!(translated.contains("`l1`"), "{translated}");
        assert!(translated.contains("`s2`"), "{translated}");
        assert!(!translated.contains("no profile of"), "an English note is left: {translated}");

        // A shared note joined before a cut note must be translated too, not left in `before`.
        let shared_before_cut = concat!(
            "no profile of First is bounded by exactly `l1` any more (`l1` no longer on it); using the profile that shares 1 of its 2 curves; ",
            "the profile of Second bounded by `l2` is cut by another curve now; using the 3 pieces inside it (islands inside it stay holes)",
        );
        let translated = Locale::for_language("zh").diagnostic(shared_before_cut);
        assert!(translated.contains("已不在其上"), "shared note untranslated: {translated}");
        assert!(translated.contains("曲线"), "cut note untranslated: {translated}");
        assert!(!translated.contains("no profile of"), "an English note is left: {translated}");
        assert!(!translated.contains("is cut by another curve"), "an English note is left: {translated}");

        let single = concat!(
            "no profile of Quarter is bounded by exactly `s1`, `s2` any more ",
            "(`s2` no longer on it, a hairline piece the profile search now leaves out); ",
            "using the profile with the rest of its curves",
        );
        assert_eq!(Locale::for_language("en").diagnostic(single), single);
    }

    #[test]
    fn a_left_out_loop_note_translates_keeping_its_curves_and_sketch() {
        install();
        let gone = concat!(
            "no profile of Holes is bounded by exactly `c1`, `c2` any more ",
            "(each of those curves deleted or made construction); leaving it out of the feature",
        );
        assert_eq!(Locale::for_language("en").diagnostic(gone), gone);
        for language in ["ar", "ca", "de", "es", "eu", "he", "it", "ja", "ko", "lv", "pl", "tr", "vi", "zh"] {
            let translated = Locale::for_language(language).diagnostic(gone);
            assert_ne!(translated, gone, "{language}");
            for part in ["`c1`", "`c2`", "Holes"] {
                assert!(translated.contains(part), "{language} misses {part}: {translated}");
            }
        }
        // Joined after another note, both are translated.
        let joined = format!(
            "{}; {gone}",
            "no profile of First is bounded by exactly `l1` any more (`l1` no longer on it); using the profile that shares 1 of its 2 curves"
        );
        let translated = Locale::for_language("zh").diagnostic(&joined);
        assert!(translated.contains("已不在其上") && translated.contains("`c2`"), "{translated}");
        assert!(!translated.contains("no profile of"), "an English note is left: {translated}");
    }

    #[test]
    fn lost_projections_diagnostic_translates_with_the_sketch_and_projections_as_given() {
        install();
        let lost = |link: &str, body: &str, curve: &str| solidcraft_engine::doc::LostProjection {
            link: link.into(),
            what: format!("projected face of {body}"),
            curves: vec![curve.into()],
            points: Vec::new(),
            name: "F2:side:l1".into(),
            from: Vec::new(),
        };
        let lost_error = |n: usize| {
            let links = [("j1", "Tray", "l1"), ("j2", "Cover", "l2"), ("j3", "Tray", "l3"), ("j4", "Tray", "l4")];
            let links = links.into_iter().take(n).map(|(link, body, curve)| lost(link, body, curve)).collect();
            solidcraft_engine::doc::DocError::LostProjections { feature: String::new(), links }
        };
        // One, three named, four with the last counted; under a plain name, one holding ": ", and in
        // the error of a feature built from the sketch.
        let wrapped = |n: usize| format!("sketch `A: b` failed: {}", lost_error(n).in_feature("A: b"));
        let cases = [
            (lost_error(1).in_feature("Outline {1}").to_string(), "Outline {1}", "projected face of Tray (curve l1)"),
            (lost_error(3).in_feature("Outline {1}").to_string(), "Outline {1}", "projected face of Cover (curve l2)"),
            (lost_error(4).in_feature("Outline {1}").to_string(), "Outline {1}", "projected face of Cover (curve l2)"),
            (lost_error(4).in_feature("A: b").to_string(), "A: b", "projected face of Tray (curve l3)"),
            (wrapped(1), "sketch `A: b` failed: A: b", "projected face of Tray (curve l1)"),
            (wrapped(4), "sketch `A: b` failed: A: b", "projected face of Tray (curve l3)"),
        ];
        for (message, feature, shown) in cases {
            assert!(!message.contains("F2:side:l1"), "{message}");
            assert_eq!(Locale::for_language("en").diagnostic(&message), message);
            for language in ["ar", "de", "he", "ja", "ko", "vi", "zh"] {
                let translated = Locale::for_language(language).diagnostic(&message);
                assert_ne!(translated, message, "{language}");
                assert!(translated.contains(feature) && translated.contains(shown), "{language}: {translated}");
                assert!(!translated.contains(" more"), "the count of the rest is translated too: {language}: {translated}");
            }
        }
    }

    #[test]
    fn curve_pick_errors_read_in_the_interface_language() {
        install();
        let curves = "[\"I43\", \"a39\", \"I44\"]";
        let missing = format!(
            "solid.extrude: no profile of Sketch4 is bounded by exactly the curves {curves} (a curve was deleted, or another curve now cuts the region)"
        );
        // "Bowl" is a custom name, not SketchN, so it stays exactly as the engine wrote it.
        let ambiguous =
            format!("2 profiles of Bowl are bounded by exactly the curves {curves}; add a curve that tells them apart, or pick by index or point");
        for message in [&missing, &ambiguous] {
            assert_eq!(Locale::for_language("en").diagnostic(message), *message);
        }
        for language in ["ar", "de", "he", "ja", "ko", "vi", "zh"] {
            let locale = Locale::for_language(language);
            // Generated names follow the interface; custom names stay; curve ids are never rewritten.
            let translated_missing = locale.diagnostic(&missing);
            assert_ne!(translated_missing, missing, "{language}: the refusal must be translated");
            assert!(!translated_missing.contains("Sketch4"), "{language}: {translated_missing}");
            assert!(translated_missing.contains(curves) && translated_missing.contains("I43"), "{language}: {translated_missing}");

            let translated_ambiguous = locale.diagnostic(&ambiguous);
            assert_ne!(translated_ambiguous, ambiguous, "{language}: the refusal must be translated");
            assert!(translated_ambiguous.contains("Bowl"), "{language}: a custom sketch name is kept");
            assert!(translated_ambiguous.contains(curves) && translated_ambiguous.contains("I43"), "{language}: {translated_ambiguous}");
        }
        // Lookalikes that are not the engine's exact messages stay unchanged.
        for lookalike in [
            format!("no profile of Sketch4 is bounded by the curves {curves} (a curve was deleted, or another curve now cuts the region)"),
            format!("no profile of Sketch4 is bounded by exactly the curves {curves}"),
            format!("2 profiles of Bowl are bounded by exactly the curves {curves}"),
        ] {
            assert_eq!(Locale::for_language("zh").diagnostic(&lookalike), lookalike);
        }
    }

    #[test]
    fn a_profile_pick_with_too_many_curves_reads_in_the_interface_language() {
        install();
        let message = format!("solid.extrude: {}", solidcraft_engine::doc::WHOLE_PROFILE_TOO_MANY_CURVES);
        let english = Locale::for_language("en").diagnostic(&message);
        assert_eq!(english, format!("solid.extrude: {}", Locale::for_language("en").text("diagnostic.whole_profile_too_many_curves")));
        assert!(english.contains("Pick fewer profiles"), "{english}");
        for language in ["ar", "de", "he", "ja", "ko", "pt-BR", "vi", "zh"] {
            let translated = Locale::for_language(language).diagnostic(&message);
            assert!(translated.starts_with("solid.extrude: "), "{language}: {translated}");
            assert_ne!(translated, english, "{language}: the refusal must be translated");
        }
    }

    /// SolidCraft's materials print in English by the name its library gives them, which is the US
    /// spelling, and as Aluminium in the UK's (#22084).
    #[test]
    fn a_materials_english_word_is_its_library_name() {
        install();
        let (english, uk) = (Locale::for_language("en"), Locale::for_language("en-GB"));
        let read: std::collections::BTreeSet<&str> =
            english.catalog().messages().iter().filter(|(id, _)| id.starts_with("drawing.paper.material.")).map(|(_, text)| text.as_str()).collect();
        let library = solidcraft_engine::doc::MATERIALS.iter().map(|(name, ..)| *name).filter(|name| *name != "Default").collect();
        assert_eq!(read, library);
        assert_eq!(uk.catalog().messages().get("drawing.paper.material.aluminum").map(String::as_str), Some("Aluminium"));
    }

    /// English first, then by id, so adding a locale edits only its own line.
    #[test]
    fn locales_are_listed_english_first_then_by_id() {
        install();
        let ids: Vec<&str> = LOCALES.iter().map(|c| c.id).collect();
        assert_eq!(ids.first(), Some(&"en"));
        assert!(ids[1..].is_sorted(), "{ids:?}");
    }

    /// English (UK) holds only the messages it spells differently; the rest are English's.
    #[test]
    fn english_uk_shows_uk_spelling_and_english_for_the_rest() {
        install();
        let (uk, english) = (Locale::for_language("en-GB"), Locale::for_language("en"));
        assert_eq!((Locale::for_language("en").name(), uk.name()), ("English (US)", "English (UK)"));
        assert_eq!(uk.label("Center X"), "Centre X");
        assert_eq!(uk.label("Customize Toolbar"), "Customise Toolbar");
        assert_eq!(uk.text("ui.design_properties.organization"), "Organisation");
        assert_eq!(uk.text("ui.preferences"), english.text("ui.preferences"));
        assert_eq!(english.label("Center X"), "Center X");
    }

    /// English is in US spelling (#9194, #13470): no message spells a word the British way,
    /// and English (UK) still reads the ones it changed in British spelling.
    #[test]
    fn english_messages_are_in_us_spelling() {
        install();
        // Names keep their own spelling: a font's licence and a filament's colour name.
        let names = ["Ubuntu Font Licence", "ABS - Grey"];
        let british = [
            "centre",
            "centres",
            "centred",
            "colour",
            "colours",
            "coloured",
            "moulding",
            "modelling",
            "labelled",
            "behaviour",
            "cancelled",
            "towards",
            "favourite",
            "licence",
            "neighbouring",
            "millimetres",
            "modelled",
            "moulded",
            "cancelling",
            "aluminium",
            "summarises",
            "recolour",
            "cancellable",
        ];
        let mut found = Vec::new();
        solidcraft_ui_text::each_english_message(|id, text| {
            let mut rest = text.to_string();
            for name in names {
                rest = rest.replace(name, "");
            }
            let words = rest.split(|c: char| !c.is_ascii_alphabetic()).map(str::to_ascii_lowercase);
            if let Some(word) = words.into_iter().find(|w| british.contains(&w.as_str())) {
                found.push(format!("{id}: {word}"));
            }
        });
        assert!(found.is_empty(), "British spelling in English: {found:#?}");
        let uk = Locale::for_language("en-GB");
        assert_eq!(
            Locale::for_language("en").text("help.sketch.circle.center"),
            "Draws a circle from its center and its diameter. Use it for holes, bosses and other round features whose center is known."
        );
        assert_eq!(
            uk.text("help.sketch.circle.center"),
            "Draws a circle from its centre and its diameter. Use it for holes, bosses and other round features whose centre is known."
        );
        assert!(uk.text("refused.face_flat").contains("modelling"), "{}", uk.text("refused.face_flat"));
    }

    /// A new design's name, `Untitled`, is a default name like `Sketch1`: it shows translated
    /// wherever the design's name is shown (the tab, the browser's top row, the save prompt).
    #[test]
    fn a_new_designs_name_is_translated_like_the_other_default_names() {
        install();
        let ja = Locale::for_language("ja");
        assert_eq!(ja.given_name("Untitled"), ja.text("ui.untitled"));
        assert_ne!(ja.given_name("Untitled"), "Untitled");
        assert_eq!(Locale::for_language("en").given_name("Untitled"), "Untitled");
        // Only the whole default name: names people type stay as typed.
        assert_eq!(ja.given_name("Untitled bracket"), "Untitled bracket");
        assert_eq!(ja.given_name("Boss"), "Boss");
    }

    /// The screen and a drawing's paper show a default name alike (#19884): both ask the engine's one
    /// rule, so in every left-to-right language an untitled design reads on its drawing as on its tab,
    /// and so does each other name. Right to left, paper keeps the catalog's reading order, which the
    /// screen turns into display order for egui.
    #[test]
    fn the_screen_and_paper_show_a_default_name_alike() {
        use solidcraft_engine::paper_words::given_name as on_paper;
        install();
        let names = ["Untitled", "Sketch1", "Body2", "Component3", "Untitled bracket", "untitled", "Sans titre", "Boss"];
        let left_to_right = LOCALES.iter().filter(|catalog| !catalog.messages().values().any(|text| bidi::has_rtl(text)));
        for catalog in left_to_right {
            let locale = Locale::for_language(catalog.id);
            for name in names {
                assert_eq!(locale.given_name(name), on_paper(catalog.id, name), "{}: {name}", catalog.id);
            }
        }
        assert_eq!(on_paper("fr", "Untitled"), "Sans titre");
        let hebrew = Locale::for_language("he");
        assert_eq!(on_paper("he", "Untitled"), hebrew.catalog().messages()["ui.untitled"], "reading order");
        assert_eq!(hebrew.given_name("Untitled"), hebrew.text("ui.untitled"), "display order");
    }
    use proc_macro2::{Delimiter, TokenStream, TokenTree};
    use std::collections::BTreeSet;

    fn placeholders(text: &str) -> BTreeSet<&str> {
        let mut result = BTreeSet::new();
        let mut rest = text;
        while let Some((_, after)) = rest.split_once('{') {
            let (name, remaining) = after.split_once('}').expect("unclosed placeholder");
            assert!(!name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
            result.insert(name);
            rest = remaining;
        }
        result
    }

    /// Every English text `label()` can be asked to translate, read straight from the catalogs.
    fn english_texts() -> BTreeSet<&'static str> {
        ENGLISH.messages().values().map(String::as_str).collect()
    }

    /// English is the source catalog. Arabic, Hebrew, Japanese, Vietnamese and Chinese
    /// are complete; every English key must be present. Other catalogs are partial:
    /// gaps fall back to English and `cargo xtask i18n` reports them without failing.
    /// New labels still require German and Korean under the contributor policy.
    const COMPLETE: &[&str] = &["ar", "he", "ja", "vi", "zh"];

    /// `text()` falls back to English silently, so a message a complete locale never received is
    /// shown in English inside an otherwise translated UI, with nothing in the build to say so.
    /// This is the guard against that: adding a key to `en.json` and forgetting a complete
    /// catalog fails here.
    #[test]
    fn every_complete_catalog_carries_every_english_message() {
        install();
        let english: Messages = serde_json::from_str(ENGLISH.source).unwrap();
        for catalog in LOCALES.iter().filter(|c| COMPLETE.contains(&c.id)) {
            let messages: Messages = serde_json::from_str(catalog.source).unwrap();
            let missing: Vec<&str> = english.keys().filter(|id| !messages.contains_key(*id)).map(String::as_str).collect();
            assert!(missing.is_empty(), "{} is missing {} English message(s): {}", catalog.id, missing.len(), missing.join(", "));
        }
    }

    /// The figures in a text, as digit strings: `1,048,576`, `1 048 576` and `1.048.576` all read
    /// `1048576`, and a number below two digits is left out (it is mostly a count word).
    fn figures(text: &str) -> BTreeSet<String> {
        let chars: Vec<char> = text.chars().collect();
        let mut result = BTreeSet::new();
        let mut current = String::new();
        let mut i = 0;
        let mut in_name = false;
        while i < chars.len() {
            let c = chars[i];
            match c {
                '{' => in_name = true,
                '}' => in_name = false,
                _ if in_name => {}
                _ if c.is_ascii_digit() => current.push(c),
                ',' | '.' | ' ' | '\u{a0}' | '\u{202f}' | '\u{2009}' | '\u{2019}' | '\'' if !current.is_empty() => {
                    let group = &chars[(i + 1).min(chars.len())..];
                    let digits = group.iter().take_while(|d| d.is_ascii_digit()).count();
                    if digits != 3 {
                        if current.len() >= 2 {
                            result.insert(std::mem::take(&mut current));
                        }
                        current.clear();
                    }
                }
                _ => {
                    if current.len() >= 2 {
                        result.insert(std::mem::take(&mut current));
                    }
                    current.clear();
                }
            }
            i += 1;
        }
        if current.len() >= 2 {
            result.insert(current);
        }
        result
    }

    /// A message that states a limit (a depth, a byte count, a port, a pixel count) must state the
    /// same figures in every language. A translation written for an older limit kept saying 16 path
    /// bounces and a 128-byte name after the app moved to 64 and 512, and an example command with
    /// port 7878 while the default is 27878; nothing checked the numbers. These messages are read
    /// against English, and English against the constants the app enforces.
    #[test]
    fn translations_of_limit_messages_state_the_figures_english_states() {
        install();
        let english: Messages = serde_json::from_str(ENGLISH.source).unwrap();
        let ids = [
            "ai.prefs.control_port_note",
            "prefs.plugin_resource_limits_note",
            "prefs.sketch.max_points_note",
            "render.cpu_body_missing",
            "render.cpu_environment_bounds",
            "render.cpu_path_help",
            "render.cpu_progressive_limits",
            "render.image_too_large",
            "render.output_presentation_limits",
            "render.studio_environment_bounds",
            "view_gizmo.too_detailed",
        ];
        let path_depth = solidcraft_engine::render::job::MAX_PATH_DEPTH.to_string();
        assert!(figures(&english["render.cpu_path_help"]).contains(&path_depth), "render.cpu_path_help must name the path depth limit {path_depth}");
        let mut wrong = Vec::new();
        for catalog in LOCALES {
            let messages: Messages = serde_json::from_str(catalog.source).unwrap();
            for id in ids {
                let (Some(text), Some(original)) = (messages.get(id), english.get(id)) else { continue };
                let stated = figures(text);
                let missing: Vec<String> = figures(original).into_iter().filter(|number| !stated.contains(number)).collect();
                if !missing.is_empty() {
                    wrong.push(format!("{} {id}: does not state {}", catalog.id, missing.join(", ")));
                }
                // The example command carries the default port too, and a digit-set check cannot see a port typed as 7878.
                if id == "ai.prefs.control_port_note" && !text.contains("127.0.0.1:27878") {
                    wrong.push(format!("{} {id}: the example command does not use 127.0.0.1:27878", catalog.id));
                }
            }
        }
        assert!(wrong.is_empty(), "translations that disagree with English on a limit:\n{}", wrong.join("\n"));
    }

    /// A toolbar tab or panel reaches the UI as a bare source string (`toolbar::TABS`,
    /// `CommandSpec::tab` / `.panel`) and is resolved only by `label()`'s English-text lookup, so
    /// a heading missing from `en.json` can never translate in any locale. There are a dozen of
    /// them, so all of them are required rather than ratcheted.
    #[test]
    fn every_toolbar_tab_and_panel_is_in_the_english_catalog() {
        install();
        let texts = english_texts();
        let mut wanted: Vec<&str> = crate::toolbar::TABS.to_vec();
        wanted.push(crate::toolbar_custom::WORKSPACE);
        for section in crate::workspace::SECTIONS {
            wanted.push(section.tab);
            wanted.push(section.panel);
        }
        for spec in solidcraft_engine_app::command_specs() {
            wanted.push(spec.tab);
            wanted.push(spec.panel);
        }
        let mut missing: Vec<&str> = wanted.into_iter().filter(|t| !t.is_empty() && !texts.contains(t)).collect();
        missing.sort_unstable();
        missing.dedup();
        assert!(missing.is_empty(), "toolbar tabs/panels absent from en.json: {missing:?}");
    }

    /// Every command label the engine can show must exist as an English catalog message.
    ///
    /// `label()` resolves source text coming from the engine by looking that exact English string
    /// up in `en.json`, so a label the catalog does not carry stays English in *every* locale —
    /// nothing fails, the row just looks untranslated. The whole registry now has entries (their
    /// ids are `cmd.<command id>`), so this is a hard requirement rather than a budget: a new
    /// command added without a catalog entry fails here.
    #[test]
    fn every_command_label_is_in_the_english_catalog() {
        install();
        let texts = english_texts();
        let mut untranslated: Vec<&str> =
            solidcraft_engine_app::command_specs().iter().map(|c| c.label).filter(|label| !texts.contains(label)).collect();
        untranslated.sort_unstable();
        untranslated.dedup();
        assert!(
            untranslated.is_empty(),
            "{} command label(s) have no English catalog entry, so they would stay English in every locale: {untranslated:?}",
            untranslated.len()
        );
    }

    /// The start page shows each built-in sample's name and description through `label()`, so a
    /// sample added to the engine without English catalog entries would stay English everywhere.
    #[test]
    fn every_sample_name_and_description_is_in_the_english_catalog() {
        install();
        let texts = english_texts();
        let samples = solidcraft_engine::sample::samples();
        let missing: Vec<&str> = samples.iter().flat_map(|s| [s.name, s.about]).filter(|text| !texts.contains(text)).collect();
        assert!(missing.is_empty(), "sample texts absent from en.json: {missing:?}");
        assert_eq!(Locale::for_language("ja").label("Sample Plate"), "サンプル プレート");
    }

    /// The whole engine registry now reaches the catalogs. Sample command labels from areas that
    /// had no entry at all before (sheet metal, inspect, joints, motion) must resolve to their
    /// translation rather than echo the English source text — `label()` returns its argument when
    /// it finds no English message, so a dropped entry looks like a working English UI.
    #[test]
    fn newly_catalogued_command_labels_translate() {
        install();
        let cases = [
            ("cs", "Obruba", "Zebra analýza", "Pohybová studie"),
            ("da", "Flange", "Zebraanalyse", "Bevægelsesanalyse"),
            ("nb", "Flens", "Zebraanalyse", "Bevegelsesanalyse"),
            ("zh", "法兰", "斑马纹分析", "运动研究"),
            ("ja", "フランジ", "ゼブラ解析", "モーション スタディ"),
            ("de", "Flansch", "Zebrastreifen", "Bewegungsuntersuchung"),
            ("ko", "플랜지", "얼룩말줄무늬 분석", "운동 연구"),
            ("pl", "Kołnierz", "Analiza zebry", "Badanie ruchu"),
            ("ru", "Фланец", "Зебра-анализ", "Исследование движения"),
            ("fr", "Bord tombé", "Analyse zébrée", "Étude de mouvement"),
            ("uk", "Фланець", "Зебра-аналіз", "Дослідження руху"),
        ];
        for (lang, flange, zebra, motion) in cases {
            let locale = Locale::for_language(lang);
            for (source, expected) in [("Flange", flange), ("Zebra Analysis", zebra), ("Motion Study", motion)] {
                assert_eq!(locale.label(source), expected, "{lang}: {source}");
            }
        }
    }

    #[test]
    fn catalogs_have_valid_ids_and_matching_placeholders() {
        install();
        let english: Messages = serde_json::from_str(ENGLISH.source).unwrap();
        let mut ids = BTreeSet::new();
        for catalog in LOCALES {
            assert!(ids.insert(catalog.id), "duplicate locale");
            let messages: Messages = serde_json::from_str(catalog.source).unwrap();
            assert!(!messages.is_empty());
            for (id, text) in messages {
                let original = english.get(&id).expect("unknown message ID");
                assert_eq!(placeholders(&text), placeholders(original), "{}: {id}", catalog.id);
            }
        }
    }

    /// A catalog is JSON, so a line break in a message is written `\n`. Written `\\n` it is the two
    /// characters backslash and n, and the tooltip shows them in the middle of its text. Two
    /// Brazilian Portuguese tooltips did that. English writes no such sequence, so no translation
    /// may either.
    #[test]
    fn no_translation_shows_an_escape_sequence_as_text() {
        install();
        let english: Messages = serde_json::from_str(ENGLISH.source).unwrap();
        let mut wrong = Vec::new();
        for catalog in LOCALES {
            let messages: Messages = serde_json::from_str(catalog.source).unwrap();
            for (id, text) in messages {
                let original = english.get(&id).map(String::as_str).unwrap_or_default();
                for escape in ["\\n", "\\r", "\\t", "\\\""] {
                    if text.contains(escape) && !original.contains(escape) {
                        wrong.push(format!("{} {id}: shows {escape} as text", catalog.id));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "translations that show an escape sequence as text:\n{}", wrong.join("\n"));
    }

    /// `label()` resolves a literal by its English text (or, failing that, an id); `text()` only
    /// by id. A literal neither reaches is shown verbatim in every locale and nothing fails, so
    /// every label and id literal the UI passes is read from the source and checked against the
    /// English catalog. The source is tokenised with `proc-macro2`, so comments, raw strings,
    /// escapes and test modules are handled, and calls inside macros count too. UI-kit calls that
    /// translate their label themselves (`row`, imported as `form_row`, and the rest of
    /// `KIT_CALLS`) are read at the same argument positions the kit translates.
    /// A command's label comes from its own entry, in every language (#20610). The English
    /// text of a command's label can be the text of other entries too ("Export": the
    /// command, the start page's button and two of Preferences'; "Ground": the command and
    /// a render scene's floor), and the label adapter takes one of them by id order, so the
    /// Spanish Export command read "Exportar perfil". For every command with an entry of
    /// its own (`cmd.<id>`, or with its dots as underscores) whose English text is the
    /// command's label, and every language that has that entry, `command` gives that
    /// entry's text; a command without one, a label shown in a command's place and an id
    /// that is no command's go by the label as before.
    #[test]
    fn a_command_is_labelled_from_its_own_entry_in_every_language() {
        install();
        let english = ENGLISH.messages();
        let own_entry = |id: &str, label: &str| {
            [format!("cmd.{id}"), format!("cmd.{}", id.replace('.', "_"))].into_iter().find(|key| english.get(key).is_some_and(|text| text == label))
        };
        let commands = solidcraft_engine_app::command_specs();
        let mut told_apart = Vec::new();
        for catalog in LOCALES {
            let locale = Locale::new(catalog);
            for command in &commands {
                match own_entry(command.id, command.label).filter(|key| catalog.messages().contains_key(key)) {
                    Some(key) => {
                        assert_eq!(locale.command(command.id, command.label), locale.text(&key), "{}: {}", catalog.id, command.id);
                        if locale.label(command.label) != locale.text(&key) {
                            told_apart.push((catalog.id, command.id));
                        }
                    }
                    None => assert_eq!(locale.command(command.id, command.label), locale.label(command.label), "{}: {}", catalog.id, command.id),
                }
            }
        }
        // the reported one, and that it is not the only one
        assert!(told_apart.contains(&("es", "file.export")), "{told_apart:?}");
        assert!(told_apart.len() > 100, "{}", told_apart.len());
        let spanish = Locale::for_language("es");
        assert_eq!(spanish.command("file.export", "Export"), "Exportar");
        assert_eq!(spanish.command("occurrence.ground", "Ground"), "Fijar");
        assert_eq!(spanish.command("file.export", "Preferences"), spanish.label("Preferences"));
        assert_eq!(spanish.command("no.such_command", "Export"), spanish.label("Export"));
        let _spanish = scope("es");
        assert_eq!(solidcraft_ui_text::tr_command("file.export", "Export"), "Exportar");
    }

    #[test]
    fn english_only_render_aliases_do_not_hide_existing_label_translations() {
        install();
        for language in ["de", "fr"] {
            let locale = Locale::for_language(language);
            for (label, stable_id) in [
                ("Library", "Library"),
                ("Favorites", "Favorites"),
                ("Center X", "Center X"),
                ("Move up", "Move up"),
                ("Appearance", "cmd.appearance_assign"),
                ("Checkpoint", "cmd.edit_checkpoint"),
                ("Pitch", "coupling.pitch"),
            ] {
                assert_eq!(locale.label(label), locale.text(stable_id), "{language}: {label}");
                assert_ne!(locale.label(label), label, "{language}: {label} must retain its existing translation");
            }
            assert_eq!(locale.label("render.camera_pitch"), locale.text("render.camera_pitch"));
            assert_eq!(locale.label("a custom untranslated caption"), "a custom untranslated caption");
        }
    }

    /// The weld panel reads its words by their ids. Many of their English texts are also the
    /// labels of commands and dialogs ("Fillet", "Arc", "Hole"), and as the later ids they took
    /// those labels' place: the Japanese Fillet command read 「すみ肉」, the fillet weld (#24054),
    /// and the German Arc tool "Lichtbogen", a welding arc. In every language a label shared
    /// with the weld panel reads as one of its other entries.
    #[test]
    fn weld_panel_words_do_not_replace_the_labels_they_share() {
        install();
        let english = ENGLISH.messages();
        let is_weld = |id: &str| id.starts_with("ui.weld.");
        // The joint plate's words are read by id too (#21885), so they're no label's other entry,
        // and a label one of them shares ("Edges", "Arc") must read as the label's own too.
        let by_id = |id: &str| is_weld(id) || id.starts_with("ui.joint_plate") || id.starts_with("ui.joint_rules");
        let mut shared: std::collections::BTreeMap<&str, (&str, Vec<&str>)> = std::collections::BTreeMap::new();
        for (id, text) in english.iter().filter(|(id, text)| by_id(id) && !text.contains('{')) {
            let others: Vec<&str> = english.iter().filter(|(other, t)| *t == text && !by_id(other)).map(|(other, _)| other.as_str()).collect();
            if !others.is_empty() {
                shared.entry(text.as_str()).or_insert((id.as_str(), others));
            }
        }
        assert!(shared.len() > 40, "{}", shared.len());
        for catalog in LOCALES {
            let locale = Locale::new(catalog);
            for (text, (read_id, others)) in &shared {
                let label = locale.label(text);
                assert!(others.iter().any(|other| locale.text(other) == label), "{}: {text:?} reads {label:?}, the panel's {read_id}", catalog.id);
            }
        }
        let japanese = Locale::for_language("ja");
        assert_eq!(japanese.label("Fillet"), "フィレット");
        assert_eq!(japanese.command("solid.fillet", "Fillet"), "フィレット");
        let german = Locale::for_language("de");
        assert_eq!(german.label("Arc"), german.text("ui.arc"));
        assert_ne!(german.label("Arc"), german.text("ui.weld.process.group.arc"));
        // the weld panel itself still reads its own words
        assert_eq!(japanese.text("ui.weld.type.fillet"), "すみ肉");
    }

    /// Narrow panel-specific keys read by id must not override generic English-text labels
    /// (Close, Web, Frame, Layout, Update), and sheet-metal flange bend direction keeps its
    /// own message separate from fillet turns.
    #[test]
    fn narrow_panel_words_do_not_replace_generic_labels() {
        install();
        let japanese = Locale::for_language("ja");
        assert_eq!(japanese.label("Close"), japanese.text("ui.close"));
        assert_ne!(japanese.label("Close"), japanese.text("ui.fit_close"));
        assert_eq!(japanese.label("Web"), japanese.text("cmd.solid_web"));
        assert_ne!(japanese.label("Web"), japanese.text("ui.cell_grid.web"));
        assert_eq!(japanese.label("Frame"), japanese.text("render.ribbon_frame"));
        assert_ne!(japanese.label("Frame"), japanese.text("ui.properties.frame"));
        assert_ne!(japanese.label("Frame"), japanese.text("render.stage_frame"));
        assert_eq!(japanese.label("Layout"), japanese.text("app_bar.layout"));
        assert_ne!(japanese.label("Layout"), japanese.text("ui.tab_slot.layout"));
        assert_eq!(japanese.label("Update"), japanese.text("plugin_update.update"));
        assert_ne!(japanese.label("Update"), japanese.text("update.button"));
        // Each narrow key still translates when read by its own id.
        assert_eq!(japanese.text("ui.fit_close"), "1級（小）");
        assert_eq!(japanese.text("ui.cell_grid.web"), "壁の厚さ");
        assert_eq!(japanese.text("ui.properties.frame"), "基準座標系");
        assert_eq!(japanese.text("sheet.flange.turn_direction"), "曲げ方向");
        assert_eq!(Locale::for_language("en").text("sheet.flange.turn_direction"), "Turns");
    }

    /// "Quantity" is the number of instances in the pattern dialogs and the plotted value in the
    /// motion study (#6538): each meaning has its own entry, and the label is the count.
    #[test]
    fn pattern_quantity_is_the_count_and_the_motion_plot_keeps_its_own() {
        install();
        for catalog in LOCALES {
            let locale = Locale::new(catalog);
            assert_eq!(locale.label("Quantity"), locale.text("ui.quantity"), "{}", catalog.id);
            assert_eq!(locale.label("Quantity 2"), locale.text("ui.quantity_2"), "{}", catalog.id);
        }
        let de = Locale::for_language("de");
        assert_eq!(de.label("Quantity"), "Anzahl");
        assert_eq!(de.label("motion.plot_quantity"), "Größe");
        assert_eq!(Locale::for_language("en").label("motion.plot_quantity"), "Quantity");
    }

    /// A catalog's table reads as its JSON does, in every language, whether a message is named
    /// by its id or by its place: the text as it is shown (a right-to-left catalog's in display
    /// order), and English where the language lacks it.
    #[test]
    fn a_table_reads_as_the_json_it_was_made_from_in_every_language() {
        install();
        let english: Messages = serde_json::from_str(ENGLISH.source).unwrap();
        let mut read = 0;
        for catalog in solidcraft_ui_text::locales() {
            let json: Messages = serde_json::from_str(catalog.source).unwrap();
            assert!(!json.is_empty(), "{}", catalog.id);
            let right_to_left = json.values().any(|text| solidcraft_ui_text::bidi::has_rtl(text));
            let locale = Locale::for_language(catalog.id);
            for (id, source) in &english {
                let own =
                    json.get(id).map(|text| if right_to_left { solidcraft_ui_text::bidi::visual_template(text).into_owned() } else { text.clone() });
                let expected = own.as_deref().unwrap_or(source);
                assert_eq!(locale.text(id), expected, "{}: {id}", catalog.id);
                assert_eq!(locale.message(solidcraft_ui_text::Msg::of(id).unwrap()), expected, "{}: {id}", catalog.id);
                read += 1;
            }
        }
        assert!(read > 200_000, "{read} messages read");
        assert!(solidcraft_ui_text::Msg::of("ui.no_such_message").is_none());
        // `msg!` names the same message, and fills it by the names, in any order.
        let japanese = Locale::for_language("ja");
        assert_eq!(japanese.message(msg!("ui.cancel")), japanese.text("ui.cancel"));
        let _scope = solidcraft_ui_text::scope("ja");
        assert_eq!(tr!("recovery.days_ago", count = "3"), tr!("recovery.days_ago", count = "3"));
        assert_eq!(tr!("recovery.restore_row", when = "today", name = "Plate"), tr!("recovery.restore_row", name = "Plate", when = "today"));
    }

    #[test]
    fn every_ui_label_literal_reaches_an_english_catalog_entry() {
        install();
        let english: Messages = serde_json::from_str(ENGLISH.source).unwrap();
        let ids: BTreeSet<&str> = english.keys().map(String::as_str).collect();
        let texts: BTreeSet<&str> = english.values().filter(|text| !text.contains('{')).map(String::as_str).collect();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        source_files(&root, &mut files);
        // The UI kit and its components, which SolidCraft mounts as `crate::ui_kit`.
        source_files(&crate::test_support::kit_src(), &mut files);
        files.sort();
        let sources: Vec<(std::path::PathBuf, String)> =
            files.into_iter().map(|path| (path.clone(), std::fs::read_to_string(&path).unwrap())).collect();
        let context = Context::new(&sources);
        // Test code like `*_tests.rs`, and the files a source declares as external test modules
        // (`#[cfg(test)] mod gallery;`). An inline `#[cfg(test)] mod tests { … }` includes no file
        // and is skipped in place by the scanner.
        let test_only: BTreeSet<std::path::PathBuf> = sources.iter().flat_map(|(path, source)| test_module_files(path, source)).collect();
        let mut missing: Vec<String> = Vec::new();
        for (path, source) in &sources {
            if test_only.contains(path) {
                continue;
            }
            let shown = path.strip_prefix(&root).unwrap_or(path).display().to_string();
            for (literal, id_only) in literals_in(&context, path, source) {
                // A literal with no letters (`×`, `↑`) has no language: there is nothing to
                // translate, and no entry to want. An empty literal is a blank spacer cell.
                if !literal.chars().any(char::is_alphabetic) {
                    continue;
                }
                if !ids.contains(literal.as_str()) && (id_only || !texts.contains(literal.as_str())) {
                    missing.push(format!("{shown}: `{literal}`"));
                }
            }
        }
        assert!(
            missing.is_empty(),
            "{} literal(s) would stay English in every locale because no English catalog entry reaches them:\n  {}",
            missing.len(),
            missing.join("\n  ")
        );
    }

    #[test]
    fn render_shell_labels_and_planned_reasons_translate_in_required_catalogs() {
        install();
        for language in ["ja", "zh", "de", "ko"] {
            let locale = Locale::for_language(language);
            for label in [
                "APPEARANCE",
                "SCENE",
                "LIGHTS",
                "STAGE",
                "CAMERA",
                "SHOTS",
                "LENS",
                "FRAME",
                "RESULT",
                "IMAGE",
                "BATCH",
                "Shots",
                "Shots Strip",
                "Pick",
                "Component",
                "The live preview shows direct light only and no shadows.",
            ] {
                assert_ne!(locale.label(label), label, "{language}: {label}");
            }
            assert_ne!(locale.text("render.stage_preview_note"), Locale::for_language("en").text("render.stage_preview_note"));
            // "Studio" is also the German word: require the translated catalog entry,
            // rather than requiring its spelling to differ from English.
            assert!(locale.catalog().messages().contains_key("toolbar.render_studio"));
            assert_eq!(locale.label("STUDIO"), locale.text("toolbar.render_studio"));
            let english: Messages = serde_json::from_str(ENGLISH.source).unwrap();
            for id in english.keys().filter(|id| id.starts_with("render.inspector_")) {
                assert!(locale.catalog().messages().contains_key(id), "{language}: {id}");
            }
            for id in [
                "render.pick_label",
                "render.pick_body",
                "render.pick_face",
                "render.pick_component",
                "render.pick_help",
                "render.tree_browser",
                "render.tree_search",
                "render.tree_more",
                "render.shots_save",
                "render.shots_name_help",
                "render.shots_no_result",
                "render.shots_result",
                "render.studios_environments",
                "render.frame_presets",
                "render.size_presets",
                "render.frame_presets_pending",
                "render.size_presets_pending",
                "render.search_appearances",
                "render.library_applicable",
                "render.library_other",
                "render.library_apply_hint",
                "render.studio_tiles_require_gpu",
                "render.environment_tiles_require_raytrace",
            ] {
                assert_ne!(locale.text(id), Locale::for_language("en").text(id), "{language}: {id}");
            }
            let session = solidcraft_engine_app::session();
            for command in solidcraft_engine_app::command_specs().into_iter().filter(|c| c.planned.is_some() && crate::workspace::render_tab(c.tab)) {
                assert_ne!(locale.label(command.label), command.label, "{language}: {}", command.id);
                let reason = command.info(&session).disabled_reason.unwrap();
                assert_ne!(locale.label(&reason), reason, "{language}: {} reason", command.id);
            }
        }
    }

    #[test]
    fn output_viewer_labels_exist_in_all_required_catalogs() {
        install();
        for language in ["en", "de", "ja", "ko", "zh"] {
            let locale = Locale::for_language(language);
            for key in [
                "cmd.render_output_size",
                "cmd.render_result_view",
                "cmd.render_result_close",
                "cmd.render_result_copy",
                "cmd.render_lights_add",
                "render.output_destination",
                "render.output_destination_help",
                "render.output_backend_ready",
                "render.output_dimensions",
                "render.output_effects",
                "render.output_advanced",
                "render.output_copy",
                "render.output_fit",
                "render.output_export",
                "render.output_view_image",
                "render.effects_gpu_only",
                "render.output_image",
                "render.output_check_summary",
                "render.output_presets_help",
                "render.size_preview",
                "render.size_full_hd",
                "render.size_4k",
                "render.size_square",
                "render.size_custom",
                "render.output_format",
                "render.output_exr_unavailable",
                "render.output_largest",
                "render.output_quality",
                "render.output_quality_waiting",
                "render.quality_draft",
                "render.quality_balanced",
                "render.quality_high",
                "render.quality_custom",
                "render.output_check",
                "render.output_check_help",
                "render.output_ready",
                "render.output_size_ok",
                "render.check_transmission",
                "render.check_opaque",
                "render.check_sorted_alpha",
                "render.state_model",
                "render.state_in_progress",
                "render.state_completed",
                "render.result_actual",
                "render.radial_assign",
                "render.radial_save",
                "render.radial_fit",
                "render.radial_compare",
                "render.wait_add_light",
            ] {
                assert!(locale.catalog().messages().contains_key(key), "{language}: {key}");
            }
        }
    }

    /// The mouse mapping picker shows its preset's help through `tr_label`, which the guard above
    /// can't see: the text sits in a struct field, not in a call. The picker also needs a
    /// translated label for each preset.
    #[test]
    fn navigation_preset_help_reaches_the_catalog() {
        install();
        let english = Locale::for_language("en");
        let mut labels = std::collections::BTreeSet::new();
        for preset in crate::prefs::NAV_PRESETS {
            let id = format!("nav.{}.help", preset.id);
            assert_eq!(english.text(&id), preset.help, "{id}");
            let label = english.text(preset.label_id);
            assert_ne!(label, preset.label_id, "missing label for {}", preset.id);
            assert!(labels.insert(label), "duplicate preset label: {label}");
        }
    }

    #[test]
    fn missing_sheet_metal_guidance_uses_the_message_catalog() {
        install();
        let _scope = scope("ja");
        let message = "there is no sheet metal body: start one with Flange > Base, or turn a plate into sheet metal with Convert to Sheet Metal (pick its large flat face)";
        let error = format!("invalid parameters for `sheet.flange`: {message}");
        let translated = tr_by_id("sheet.no_body");
        assert_ne!(translated, "sheet.no_body");
        assert_ne!(translated, message);
        assert_eq!(crate::friendly_error("sheet.flange", &error), format!("{}: {translated}", tr_label("Flange")));
    }

    #[test]
    fn keys_and_engine_labels_translate_with_english_fallback() {
        install();
        let ja = Locale::for_language("ja");
        assert_eq!(ja.text("ui.preferences"), "環境設定");
        assert_eq!(ja.label("Extrude"), "押し出し");
        assert_eq!(ja.label("CREATE SKETCH"), "スケッチを作成");
        assert_eq!(ja.label("New Component"), "新規コンポーネント");
        assert_eq!(ja.label("UTILITIES"), "ユーティリティ");
        assert_eq!(ja.label("CONFIGURE"), "構成");
        assert_eq!(ja.label("Drive Joints"), "ジョイントを駆動");
        assert_eq!(ja.label("Axis Through Cylinder/Cone/Torus"), "円柱/円錐/トーラスを通る軸");
        assert_eq!(ja.label("Filter commands or keys"), "コマンドまたはキーを検索");
        assert_eq!(ja.label("Context menu"), "コンテキスト メニュー");
        assert_eq!(ja.label("NonExistentKey"), "NonExistentKey");
        assert_eq!(Locale::for_language("unknown").text("ui.preferences"), "Preferences");
        static PARTIAL: Catalog = Catalog::new("test", "Test", r#"{"ui.preferences":"Prefs"}"#);
        assert_eq!(Locale::new(&PARTIAL).text("ui.preferences"), "Prefs");
        assert_eq!(Locale::new(&PARTIAL).text("ui.extrude"), "Extrude");
    }

    #[test]
    fn italian_labels_templates_and_names_preserve_technical_values() {
        install();
        assert!(is_supported("it"));
        let it = Locale::for_language("it");
        assert_eq!(it.name(), "Italiano");
        for (source, expected) in [
            ("Sketch", "Schizzo"),
            ("Extrude", "Estrusione"),
            ("Fillet", "Raccordo"),
            ("Chamfer", "Smusso"),
            ("Body", "Corpo"),
            ("New Component", "Nuovo componente"),
            ("CONSTRAINTS", "VINCOLI"),
            ("Draft", "Sformo"),
            ("Counterbore", "Lamatura"),
            ("Countersink", "Svasatura"),
        ] {
            assert_eq!(it.label(source), expected, "{source}");
        }
        assert_eq!(it.dynamic("Sketch12"), "Schizzo12");
        assert_eq!(it.dynamic("Body2"), "Corpo2");
        assert_eq!(it.dynamic("Component3"), "Componente3");
        assert_eq!(it.dynamic("Units: mm"), "Unità: mm");
        assert_eq!(it.dynamic("4 degrees of freedom"), "4 gradi di libertà");
        assert_eq!(it.given_name("Fillet"), "Fillet");
        assert_eq!(it.label("solid.extrude"), "solid.extrude");
        assert_eq!(tr!(it, "document.save_changes", name = "Staffa {v2}"), "Salvare le modifiche a Staffa {v2}?");
        // The bottom command-line hint retired with that surface. A live save prompt
        // still proves that a substituted value keeps literal JSON braces intact.
        assert_eq!(
            tr!(it, "document.save_changes", name = "solid.extrude {\"distance\": 20}"),
            "Salvare le modifiche a solid.extrude {\"distance\": 20}?"
        );
        assert_eq!(tr!(it, "ui.browser_bodies_other", count = "2"), "2 corpi");
    }

    /// Stable IDs and source labels share the same translations. A broken ID must not
    /// silently fall back to English in the sketch palette.
    #[test]
    fn id_labels_resolve_to_their_own_translation_not_an_english_fallback() {
        install();
        for (lang, profile, points) in [
            ("de", "Profil", "Punkte"),
            ("ja", "プロファイル", "点"),
            ("ko", "프로파일", "점"),
            ("ru", "Профиль", "Точки"),
            ("fr", "Profil", "Points"),
            ("uk", "Профіль", "Точки"),
        ] {
            let locale = Locale::for_language(lang);
            assert_eq!(locale.label("ui.profile"), profile, "{lang}");
            assert_eq!(locale.label("ui.points"), points, "{lang}");
        }
        // Dialog source labels still reach the same shared messages.
        assert_eq!(Locale::for_language("de").label("Profile"), Locale::for_language("de").text("ui.profile"));
        assert_eq!(Locale::for_language("de").label("Points"), Locale::for_language("de").text("ui.points"));
    }

    /// The Construction Geometries row passes its English text, like the other seven text
    /// rows. "Construction" on its own is already the line-type entry `ui.construction`, so
    /// the row's two-word text must reach its own entry rather than that one.
    #[test]
    fn the_construction_geometries_row_reaches_its_own_entry_not_the_line_type() {
        install();
        let rows = [
            ("de", "Konstruktionsgeometrien"),
            ("ja", "構築ジオメトリ"),
            ("ko", "구성 형상"),
            ("ru", "Вспомогательная геометрия"),
            ("fr", "Géométries de construction"),
            ("uk", "Конструкційна геометрія"),
        ];
        for (lang, want) in rows {
            let locale = Locale::for_language(lang);
            assert_eq!(locale.label("Construction Geometries"), want, "{lang}");
            assert_ne!(locale.label("Construction Geometries"), locale.text("ui.construction"), "{lang}");
        }
        assert_eq!(Locale::for_language("en").label("Construction Geometries"), "Construction Geometries");
    }

    #[test]
    fn templates_allow_reordering_and_literal_braces_in_values() {
        install();
        assert_eq!(Locale::for_language("ja").format("document.save_changes", &[("name", "My {design}")]), "My {design} への変更を保存しますか？");
        assert_eq!(Locale::for_language("en").format("dialog.selected_count", &[("count", "2")]), "↖ 2 selected");
    }

    #[test]
    fn browser_patterns_preserve_numbers_and_custom_names() {
        install();
        let ja = Locale::for_language("ja");
        assert_eq!(ja.dynamic("Sketch1"), "スケッチ1");
        assert_eq!(ja.dynamic("Body2"), "ボディ2");
        assert_eq!(ja.dynamic("Component12"), "コンポーネント12");
        assert_eq!(ja.dynamic("Body1 (1)"), "ボディ1（1）");
        assert_eq!(ja.dynamic("Sketch2 (3)"), "スケッチ2（3）");
        assert_eq!(ja.given_name("My part (1)"), "My part (1)", "a custom name stays as it is");
        assert_eq!(ja.dynamic("Units: mm"), "単位: mm");
        assert_eq!(ja.dynamic("Precision: 3"), "精度: 3");
        assert_eq!(ja.dynamic("Parameters (5)"), "パラメータ (5)");
        assert_eq!(ja.dynamic("4 degrees of freedom"), "自由度 4");
        assert_eq!(ja.dynamic("Section 2"), "断面 2");
        assert_eq!(ja.dynamic("Section View"), ja.label("Section View"), "a label, not a numbered section plane");
        assert_eq!(ja.dynamic("Sketch of bracket"), "Sketch of bracket");
        assert_eq!(Locale::for_language("en").dynamic("Sketch1"), "Sketch1");
    }

    #[test]
    fn given_names_are_not_translated_as_labels() {
        install();
        let de = Locale::for_language("de");
        // "Boss" and "Fillet" are also UI labels, which `dynamic` translates.
        assert_ne!(de.dynamic("Boss"), "Boss");
        assert_ne!(de.dynamic("Fillet"), "Fillet");
        assert_eq!(de.given_name("Boss"), "Boss");
        assert_eq!(de.given_name("Fillet"), "Fillet");
        assert_eq!(de.given_name("Sketch3"), de.dynamic("Sketch3"));
        assert_ne!(de.given_name("Sketch3"), "Sketch3");
    }

    #[test]
    fn spanish_catalog_is_registered_and_translates_cad_labels() {
        install();
        let es = Locale::for_language("es");
        assert_eq!(es.name(), "Español (España)");
        assert!(is_supported("es"));
        assert_eq!(es.text("ui.preferences"), "Preferencias");
        assert_eq!(es.label("Extrude"), "Extruir");
        assert_eq!(es.label("Fillet"), "Redondeo");
        assert_eq!(es.dynamic("Sketch1"), "Boceto1");
        assert_eq!(tr!(es, "document.save_changes", name = "Pieza"), "¿Guardar los cambios de Pieza?");
    }

    #[test]
    fn korean_catalog_translates_keys_labels_and_browser_patterns() {
        install();
        let ko = Locale::for_language("ko");
        assert_eq!(ko.name(), "한국어");
        assert!(is_supported("ko"));
        assert_eq!(ko.text("ui.preferences"), "환경 설정");
        assert_eq!(ko.label("Extrude"), "돌출");
        assert_eq!(ko.label("CREATE SKETCH"), "스케치 만들기");
        assert_eq!(ko.label("NonExistentKey"), "NonExistentKey");
        assert_eq!(tr!(ko, "document.save_changes", name = "My {design}"), "My {design}의 변경 사항을 저장하시겠습니까?");
        assert_eq!(tr!(ko, "dialog.selected_count", count = "2"), "↖ 2개 선택됨");
        assert_eq!(ko.dynamic("Sketch1"), "스케치1");
        assert_eq!(ko.dynamic("Body2"), "바디2");
        assert_eq!(ko.dynamic("Component12"), "컴포넌트12");
        assert_eq!(ko.dynamic("Units: mm"), "단위: mm");
        assert_eq!(ko.dynamic("Precision: 3"), "정밀도: 3");
        assert_eq!(ko.dynamic("Parameters (5)"), "매개변수 (5)");
        assert_eq!(ko.dynamic("4 degrees of freedom"), "자유도 4개");
        assert_eq!(ko.dynamic("Sketch of bracket"), "Sketch of bracket");
    }

    #[test]
    fn malay_catalog_translates_keys_labels_and_browser_patterns() {
        install();
        let ms = Locale::for_language("ms");
        assert!(is_supported("ms"));
        assert_eq!(ms.name(), "Bahasa Melayu");
        assert_eq!(ms.text("ui.preferences"), "Tetapan");
        assert_eq!(ms.label("Extrude"), "Semperit");
        assert_eq!(ms.label("CREATE SKETCH"), "CIPTA LAKARAN");
        assert_eq!(tr!(ms, "document.save_changes", name = "My {design}"), "Simpan perubahan pada My {design}?");
        assert_eq!(tr!(ms, "dialog.selected_count", count = "2"), "↖ 2 dipilih");
        assert_eq!(ms.dynamic("Sketch1"), "Lakaran1");
        assert_eq!(ms.dynamic("Body2"), "Jasad2");
        assert_eq!(ms.dynamic("Component12"), "Komponen12");
        assert_eq!(ms.dynamic("Units: mm"), "Unit: mm");
        assert_eq!(ms.dynamic("Precision: 3"), "Ketepatan: 3");
        assert_eq!(ms.dynamic("Parameters (5)"), "Parameter (5)");
        assert_eq!(ms.dynamic("4 degrees of freedom"), "4 darjah kebebasan");
        assert_eq!(ms.given_name("Sketch of bracket"), "Sketch of bracket");
        assert_eq!(ms.label("NonExistentKey"), "NonExistentKey");
    }

    #[test]
    fn russian_catalog_translates_keys_labels_and_browser_patterns() {
        install();
        let ru = Locale::for_language("ru");
        assert_eq!(ru.name(), "Русский");
        assert!(is_supported("ru"));
        assert_eq!(ru.text("ui.preferences"), "Настройки");
        assert_eq!(ru.label("Extrude"), "Выдавливание");
        assert_eq!(ru.label("CREATE SKETCH"), "СОЗДАТЬ ЭСКИЗ");
        assert_eq!(ru.label("NonExistentKey"), "NonExistentKey");
        assert_eq!(tr!(ru, "document.save_changes", name = "My {design}"), "Сохранить изменения в My {design}?");
        assert_eq!(tr!(ru, "dialog.selected_count", count = "2"), "↖ Выбрано: 2");
        assert_eq!(ru.dynamic("Sketch1"), "Эскиз1");
        assert_eq!(ru.dynamic("Body2"), "Тело2");
        assert_eq!(ru.dynamic("Component12"), "Компонент12");
        assert_eq!(ru.dynamic("Units: mm"), "Единицы: mm");
        assert_eq!(ru.dynamic("Precision: 3"), "Точность: 3");
        assert_eq!(ru.dynamic("Parameters (5)"), "Параметры (5)");
        assert_eq!(ru.dynamic("4 degrees of freedom"), "Степеней свободы: 4");
        assert_eq!(ru.dynamic("Sketch of bracket"), "Sketch of bracket");
    }

    #[test]
    fn french_catalog_translates_keys_labels_and_browser_patterns() {
        install();
        let fr = Locale::for_language("fr");
        assert_eq!(fr.name(), "Français");
        assert!(is_supported("fr"));
        assert_eq!(fr.text("ui.preferences"), "Préférences");
        assert_eq!(fr.label("Extrude"), "Extrusion");
        assert_eq!(fr.label("Fillet"), "Congé");
        assert_eq!(fr.label("CREATE SKETCH"), "CRÉER UNE ESQUISSE");
        assert_eq!(fr.label("NonExistentKey"), "NonExistentKey");
        // French puts a no-break space before the two-part punctuation marks.
        assert_eq!(tr!(fr, "document.save_changes", name = "My {design}"), "Enregistrer les modifications de My {design}\u{a0}?");
        assert_eq!(tr!(fr, "dialog.selected_count", count = "2"), "↖ 2 sélectionné(s)");
        assert_eq!(fr.dynamic("Sketch1"), "Esquisse1");
        assert_eq!(fr.dynamic("Body2"), "Corps2");
        assert_eq!(fr.dynamic("Component12"), "Composant12");
        assert_eq!(fr.dynamic("Units: mm"), "Unités\u{a0}: mm");
        assert_eq!(fr.dynamic("Precision: 3"), "Précision\u{a0}: 3");
        assert_eq!(fr.dynamic("Parameters (5)"), "Paramètres (5)");
        assert_eq!(fr.dynamic("4 degrees of freedom"), "4 degrés de liberté");
        assert_eq!(fr.dynamic("Sketch of bracket"), "Sketch of bracket");
    }

    #[test]
    fn default_feature_names_localize_across_locales_while_custom_names_stay_verbatim() {
        install();
        let fr = Locale::for_language("fr");
        for (raw, want) in [
            ("Sketch1", "Esquisse1"),
            ("Extrude1", "Extrusion1"),
            ("Chamfer1", "Chanfrein1"),
            ("Chamfer2", "Chanfrein2"),
            ("Fillet1", "Congé1"),
            ("Revolve1", "Révolution1"),
            ("Hole1", "Perçage1"),
            ("Box1", "Boîte1"),
            ("Cylinder1", "Cylindre1"),
            ("Sphere1", "Sphère1"),
            ("RectangularPattern1", "Répétition rectangulaire1"),
            ("Mirror1", "Symétrie1"),
            ("Plane1", "Plan1"),
        ] {
            assert_eq!(fr.given_name(raw), want, "fr: {raw}");
        }
        // User-renamed features (without the auto-generated `<Prefix><digits>` pattern) stay verbatim.
        for custom in ["CustomBox", "Boss", "Fillet", "Extrude 1", "Chamfer_top", "Sketch of bracket"] {
            assert_eq!(fr.given_name(custom), custom, "fr custom: {custom}");
        }
        // German separates default numbers with a space, matching `browser.sketch_name`.
        let de = Locale::for_language("de");
        assert_eq!(de.given_name("Extrude1"), "Extrudieren 1");
        assert_eq!(de.given_name("Chamfer2"), "Fase 2");
        // Japanese and RTL locales format default feature names cleanly.
        assert_eq!(Locale::for_language("ja").given_name("Extrude1"), "押し出し1");
        assert_eq!(Locale::for_language("ar").given_name("Extrude1"), "1 بثق");
        assert_eq!(Locale::for_language("he").given_name("Extrude1"), "1שליפה");
        // A Cable body's default name (`feature_name.Cable`) keeps its number, so Cable1 and Cable2
        // read apart, and a right-to-left one is put in display order once, as Extrude1 is.
        assert_eq!(fr.given_name("Cable2"), "Câble2");
        // A move that makes a copy (#41276), apart from one that doesn't.
        assert_eq!([de.given_name("Copy/Move2"), de.given_name("Move2")], ["Kopieren/Verschieben 2", "Verschieben 2"]);
        assert_eq!(de.given_name("Cable2"), "Kabel 2");
        assert_eq!(Locale::for_language("ja").given_name("Cable2"), "ケーブル2");
        assert_eq!(Locale::for_language("ar").given_name("Cable2"), "2 كابل");
        assert_eq!(Locale::for_language("he").given_name("Cable2"), "2כבל");
        // English preserves raw default names verbatim.
        for en_id in ["en", "en-GB"] {
            let en = Locale::for_language(en_id);
            for raw in ["Sketch1", "Extrude1", "Chamfer1", "CapturePosition1"] {
                assert_eq!(en.given_name(raw), raw, "{en_id}: {raw}");
            }
        }
    }

    #[test]
    fn feature_name_keys_exist_in_english_and_french_without_placeholders() {
        install();
        let english = ENGLISH.messages();
        let french = FRENCH.messages();
        for &kind in solidcraft_engine::doc::DefaultFeatureKind::ALL {
            let prefix = kind.prefix();
            if kind == solidcraft_engine::doc::DefaultFeatureKind::Sketch {
                assert_eq!(kind.message_id(), "browser.sketch_name");
            } else {
                assert_eq!(kind.message_id(), format!("feature_name.{prefix}"));
            }
            if let Some(id) = kind.fallback_ui_id() {
                assert!(id.contains('.'), "expected message key for {prefix}, got literal {id:?}");
                let text = english.get(id).unwrap_or_else(|| panic!("missing English key {id} for {prefix}"));
                assert!(!text.contains('{'), "unexpected placeholder in {id}: {text}");
                assert!(french.contains_key(id), "missing French key {id} for {prefix}");
            }
        }
        // Catalogs shipping `#23850`'s `feature_name.<Prefix>` messages take priority over fallback keys.
        static WITH_FEATURE_NAMES: Catalog = Catalog::new(
            "test-fr",
            "Test FR",
            r#"{"browser.sketch_name":"Esquisse{number}","feature_name.Groove":"Rainure{number}","feature_name.Draft":"Dépouille {number}","ui.extrude":"Extrusion"}"#,
        );
        let locale = Locale::new(&WITH_FEATURE_NAMES);
        assert_eq!(locale.given_name("Groove2"), "Rainure2");
        assert_eq!(locale.given_name("Draft1"), "Dépouille 1");
        // Every `feature_name.<Prefix>` message, in every language, places the number.
        for catalog in solidcraft_ui_text::locales() {
            for id in english.keys().filter(|id| id.starts_with("feature_name.")) {
                if let Some(text) = Locale::new(catalog).reading(id) {
                    assert!(text.contains("{number}"), "{}: `{id}` names no {{number}}: {text:?}", catalog.id);
                }
            }
        }
    }

    #[test]
    fn turkish_catalog_is_registered_and_translates_keys() {
        install();
        let tr = Locale::for_language("tr");
        assert_eq!(tr.name(), "Türkçe");
        assert!(is_supported("tr"));
        assert_eq!(tr.text("ui.preferences"), "Ayarlar");
        assert_eq!(tr!(tr, "document.save_changes", name = "My {design}"), "My {design} içindeki değişiklikler kaydedilsin mi?");
        assert_eq!(tr!(tr, "dialog.selected_count", count = "2"), "↖ 2 seçildi");
        assert_eq!(tr.label("NonExistentKey"), "NonExistentKey");
    }

    #[test]
    fn brazilian_portuguese_catalog_is_registered_and_translates_keys() {
        install();
        let pt = Locale::for_language("pt-BR");
        assert_eq!(pt.name(), "Português (Brasil)");
        assert!(is_supported("pt-BR"));
        assert_eq!(pt.text("ui.preferences"), "Preferências");
        assert_eq!(tr!(pt, "document.save_changes", name = "My {design}"), "Salvar as alterações em My {design}?");
        assert_eq!(tr!(pt, "dialog.selected_count", count = "2"), "↖ 2 selecionados");
        assert_eq!(pt.label("NonExistentKey"), "NonExistentKey");
    }

    #[test]
    fn european_portuguese_catalog_is_registered_and_translates_keys() {
        install();
        let pt = Locale::for_language("pt-PT");
        assert_eq!(pt.name(), "Português (Portugal)");
        assert!(is_supported("pt-PT"));
        assert_eq!(pt.text("ui.preferences"), "Preferências");
        assert_eq!(pt.text("ui.save"), "Guardar");
        assert_eq!(pt.text("ui.file"), "Ficheiro");
        assert_eq!(tr!(pt, "document.save_changes", name = "My {design}"), "Guardar as alterações em My {design}?");
        assert_eq!(tr!(pt, "dialog.selected_count", count = "2"), "↖ 2 selecionados");
        assert_eq!(pt.label("NonExistentKey"), "NonExistentKey");
    }

    /// Hebrew is stored in reading order; egui reverses each run of Hebrew letters but places
    /// the runs of a line left to right, so every message comes back with its words, numbers,
    /// units and placeholders in display order and brackets mirrored (#3457).
    /// Arabic goes through the same right-to-left path as Hebrew: its words, numbers, units and
    /// placeholders come back in display order, and each Arabic word's letters stay in reading
    /// order for the shaper, which joins and reverses them.
    #[test]
    fn arabic_catalog_is_registered_and_comes_back_in_display_order() {
        install();
        let ar = Locale::for_language("ar");
        assert!(is_supported("ar"));
        assert_eq!(ar.name(), "العربية");
        assert_eq!(ar.display_name(), "العربية");
        assert_eq!(ar.text("ui.preferences"), "التفضيلات");
        assert_eq!(ar.label("Extrude"), "بثق");
        // Two words: the second is drawn first, on the left.
        assert_eq!(ar.text("ui.new_design"), "جديد تصميم");
        assert_eq!(ar.dynamic("Units: mm"), "mm :الوحدات");
        assert_eq!(ar.dynamic("Sketch1"), "1 رسم");
        let saved = tr!(ar, "document.save_changes", name = "Bracket");
        assert!(saved.starts_with("؟Bracket "), "{saved}");
        let english: Messages = serde_json::from_str(ENGLISH.source).unwrap();
        for id in english.keys() {
            let text = ar.text(id);
            assert!(
                !text.chars().any(|c| matches!(c, '\u{200E}' | '\u{200F}' | '\u{061C}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')),
                "{id}: {text:?}"
            );
        }
    }

    #[test]
    fn persian_catalog_matches_system_tags_and_keeps_rtl_with_english_fallback() {
        use solidcraft_engine::panels::Direction;
        install();
        let tags = ["fa-IR".to_owned()];
        assert_eq!(solidcraft_ui_text::match_system_tags(&tags), "fa");
        let fa = Locale::for_language("fa");
        assert!(is_supported("fa"));
        assert_eq!(fa.name(), "فارسی");
        assert_eq!(fa.text("ui.new_design"), solidcraft_ui_text::bidi::visual_template("طراحی جدید"));
        assert_eq!(fa.text("unregistered.caption"), "unregistered.caption");
        assert_eq!(super::panel_direction("fa"), Direction::Rtl);
        let saved = tr!(fa, "document.save_changes", name = "Bracket.step");
        assert!(saved.contains("Bracket.step"), "{saved}");
        assert!(!saved.contains("{name}"), "{saved}");
        assert!(saved.contains("ذخیره"), "{saved}");
        let _scope = scope("fa");
        assert_eq!(super::panel_direction("system"), Direction::Ltr);
    }

    #[test]
    fn hebrew_catalog_is_registered_and_comes_back_in_display_order() {
        install();
        let he = Locale::for_language("he");
        assert!(is_supported("he"));
        assert_eq!(he.name(), "עברית");
        assert_eq!(he.display_name(), "עברית");
        assert_eq!(he.text("ui.preferences"), "העדפות");
        assert_eq!(he.label("Extrude"), "שליפה");
        assert_eq!(he.dynamic("Sketch1"), "1סקיצה");
        assert_eq!(he.dynamic("Units: mm"), "mm :יחידות");
        assert_eq!(he.dynamic("Parameters (5)"), "(5) פרמטרים");
        assert_eq!(tr!(he, "document.save_changes", name = "My {design}"), "?My {design}ב־ השינויים את לשמור");
        assert_eq!(he.given_name("Sketch of bracket"), "Sketch of bracket");
        assert_eq!(he.label("NonExistentKey"), "NonExistentKey");
        // No directional control characters reach egui, which would draw them as boxes.
        let english: Messages = serde_json::from_str(ENGLISH.source).unwrap();
        for id in english.keys() {
            let text = he.text(id);
            assert!(
                !text.chars().any(|c| matches!(c, '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')),
                "{id}: {text:?}"
            );
        }
    }

    #[test]
    fn galician_catalog_is_registered_and_translates_keys() {
        install();
        let gl = Locale::for_language("gl");
        assert_eq!(gl.name(), "Galego");
        assert!(is_supported("gl"));
        assert_eq!(gl.text("ui.preferences"), "Preferencias");
        assert_eq!(tr!(gl, "document.save_changes", name = "My {design}"), "Gardar os cambios en My {design}?");
        assert_eq!(tr!(gl, "dialog.selected_count", count = "2"), "↖ 2 seleccionados");
        assert_eq!(gl.label("Fillet"), "Arredondamento");
        assert_eq!(gl.label("NonExistentKey"), "NonExistentKey");
    }

    #[test]
    fn finnish_catalog_is_registered_and_translates_keys() {
        install();
        let fi = Locale::for_language("fi");
        assert_eq!(fi.name(), "Suomi");
        assert!(is_supported("fi"));
        assert_eq!(fi.text("ui.preferences"), "Asetukset");
        assert_eq!(tr!(fi, "document.save_changes", name = "My {design}"), "Tallennetaanko muutokset tiedostoon My {design}?");
        assert_eq!(tr!(fi, "dialog.selected_count", count = "2"), "↖ 2 valittu");
        assert_eq!(fi.label("Fillet"), "Pyöristys");
        assert_eq!(fi.label("NonExistentKey"), "NonExistentKey");
    }

    #[test]
    fn ukrainian_catalog_translates_keys_labels_and_browser_patterns() {
        install();
        let uk = Locale::for_language("uk");
        assert_eq!(uk.name(), "Українська");
        assert!(is_supported("uk"));
        assert_eq!(uk.text("ui.preferences"), "Налаштування");
        assert_eq!(uk.label("Extrude"), "Видавлювання");
        assert_eq!(uk.label("CREATE SKETCH"), "СТВОРИТИ ЕСКІЗ");
        assert_eq!(uk.label("NonExistentKey"), "NonExistentKey");
        assert_eq!(tr!(uk, "document.save_changes", name = "My {design}"), "Зберегти зміни в My {design}?");
        assert_eq!(tr!(uk, "dialog.selected_count", count = "2"), "↖ Вибрано: 2");
        assert_eq!(uk.dynamic("Sketch1"), "Ескіз1");
        assert_eq!(uk.dynamic("Body2"), "Тіло2");
        assert_eq!(uk.dynamic("Component12"), "Компонент12");
        assert_eq!(uk.dynamic("Units: mm"), "Одиниці: mm");
        assert_eq!(uk.dynamic("Precision: 3"), "Точність: 3");
        assert_eq!(uk.dynamic("Parameters (5)"), "Параметри (5)");
        assert_eq!(uk.dynamic("4 degrees of freedom"), "4 ступенів вільності");
        assert_eq!(uk.dynamic("Sketch of bracket"), "Sketch of bracket");
    }

    #[test]
    fn vietnamese_catalog_translates_keys_labels_and_browser_patterns() {
        install();
        let vi = Locale::for_language("vi");
        assert_eq!(vi.name(), "Tiếng Việt");
        assert!(is_supported("vi"));
        assert_eq!(vi.text("ui.preferences"), "Tùy chọn cài đặt");
        assert_eq!(vi.label("Extrude"), "Đùn khối");
        assert_eq!(vi.label("CREATE SKETCH"), "TẠO PHÁC THẢO");
        assert_eq!(vi.label("NonExistentKey"), "NonExistentKey");
        assert_eq!(tr!(vi, "document.save_changes", name = "My {design}"), "Lưu các thay đổi đối với My {design}?");
        assert_eq!(tr!(vi, "dialog.selected_count", count = "2"), "↖ 2 đã chọn");
        assert_eq!(vi.dynamic("Sketch1"), "Phác thảo1");
        assert_eq!(vi.dynamic("Body2"), "Thân khối2");
        assert_eq!(vi.dynamic("Component12"), "Cụm chi tiết12");
        assert_eq!(vi.dynamic("Units: mm"), "Đơn vị: mm");
        assert_eq!(vi.dynamic("Precision: 3"), "Độ chính xác: 3");
        assert_eq!(vi.dynamic("Parameters (5)"), "Bảng tham số (5)");
        assert_eq!(vi.dynamic("4 degrees of freedom"), "4 bậc tự do");
        assert_eq!(vi.dynamic("Sketch of bracket"), "Sketch of bracket");
    }

    /// Serbian in Latin script is built from the Cyrillic catalog, so it has every message the
    /// Cyrillic one has, in Latin letters only, with Lj, Nj and Dž in capitals inside capitals.
    #[test]
    fn serbian_latin_is_the_cyrillic_catalog_transliterated() {
        install();
        let cyrillic: Messages = serde_json::from_str(SERBIAN.source).unwrap();
        let latin: Messages = serde_json::from_str(SERBIAN_LATIN.source).unwrap();
        assert_eq!(cyrillic.keys().collect::<Vec<_>>(), latin.keys().collect::<Vec<_>>());
        let cyrillic_left: Vec<&String> = latin.values().filter(|text| text.chars().any(|c| ('\u{400}'..='\u{4ff}').contains(&c))).collect();
        assert!(cyrillic_left.is_empty(), "Cyrillic left in sr-Latn: {cyrillic_left:?}");
        let sr = Locale::for_language("sr-Latn");
        assert_eq!(sr.text("ui.shell"), "Ljuska");
        assert_eq!(sr.text("ui.heading_shell"), "LJUSKA");
        assert_eq!(sr.text("ui.tab_manage"), "Upravljanje");
    }

    #[test]
    fn new_languages_translate_keys_labels_and_default_names() {
        install();
        for (id, name, preferences, extrude, sketch1, save) in [
            ("bs", "Bosanski", "Postavke", "Ekstrudiraj", "Skica1", "Sačuvati promjene u My {design}?"),
            ("hr", "Hrvatski", "Postavke", "Ekstrudiraj", "Skica1", "Spremiti promjene u My {design}?"),
            ("sr", "Српски", "Подешавања", "Екструдирај", "Скица1", "Сачувати промене у My {design}?"),
            ("sr-Latn", "Srpski (latinica)", "Podešavanja", "Ekstrudiraj", "Skica1", "Sačuvati promene u My {design}?"),
            ("ka", "ქართული", "პარამეტრები", "ამოწევა", "ესკიზი1", "შევინახოთ ცვლილებები My {design}-ში?"),
            ("el", "Ελληνικά", "Προτιμήσεις", "Εξώθηση", "Σκίτσο1", "Αποθήκευση αλλαγών στο My {design};"),
            ("lv", "Latviešu", "Iestatījumi", "Izspiešana", "Skice1", "Saglabāt izmaiņas failā My {design}?"),
            ("hu", "Magyar", "Beállítások", "Kihúzás", "Vázlat1", "Menti a(z) My {design} módosításait?"),
            ("id", "Bahasa Indonesia", "Preferensi", "Ekstrusi", "Sketsa1", "Simpan perubahan ke My {design}?"),
            ("nl", "Nederlands", "Voorkeuren", "Extruderen", "Schets1", "Wijzigingen in My {design} opslaan?"),
            ("ro", "Română", "Preferințe", "Extrudare", "Schița1", "Salvați modificările în My {design}?"),
            ("sk", "Slovenčina", "Predvoľby", "Vysunutie", "Náčrt1", "Uložiť zmeny v návrhu My {design}?"),
            ("sv", "Svenska", "Inställningar", "Extrudera", "Skiss1", "Spara ändringar i My {design}?"),
            ("zh-TW", "繁體中文", "偏好設置", "拉伸", "草圖1", "儲存對 My {design} 的更改？"),
        ] {
            let locale = Locale::for_language(id);
            assert_eq!(locale.name(), name);
            assert!(is_supported(id));
            assert_eq!(locale.text("ui.preferences"), preferences);
            assert_eq!(locale.label("Extrude"), extrude);
            assert_eq!(locale.label("NonExistentKey"), "NonExistentKey");
            assert_eq!(tr!(locale, "document.save_changes", name = "My {design}"), save);
            assert_eq!(locale.dynamic("Sketch1"), sketch1);
            assert_eq!(locale.dynamic("Sketch of bracket"), "Sketch of bracket");
        }
    }

    #[test]
    fn render_scopes_restore_the_previous_language() {
        install();
        let _english = scope("en");
        {
            let _japanese = scope("ja");
            assert_eq!(tr_by_id("ui.preferences"), "環境設定");
            {
                let _nested = scope("en");
                assert_eq!(tr_by_id("ui.preferences"), "Preferences");
            }
            assert_eq!(tr_by_id("ui.preferences"), "環境設定");
        }
        assert_eq!(tr_by_id("ui.preferences"), "Preferences");
    }

    /// Every `.rs` file under `dir` except test modules (`*_tests.rs`, `tests.rs`).
    fn source_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                source_files(&path, out);
            } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
                if name != "tests.rs" && !name.ends_with("_tests.rs") {
                    out.push(path);
                }
            }
        }
    }

    /// A UI-kit call whose label or text argument reaches `tr_label` (shown text) or `tr` (id).
    /// `args` are zero-based positions without the receiver; `trim` names the positions the kit
    /// normalises at run time (the row label, whose leading indent it keeps). Only those may be
    /// matched with their indentation removed.
    struct KitCall {
        name: &'static str,
        args: &'static [usize],
        id: bool,
        trim: &'static [usize],
    }

    /// The kit functions that translate a label or text for display or announcement, read off
    /// `crates/ui-egui/src/ui_kit/`. Not here: the painters that expect an already translated
    /// string (`caption`, `list_row`, `panel::header`, `empty_box`, `checkbox`,
    /// `tool_choices`), `segmented` (it measures its options with `tr_label` but paints the raw
    /// option, so a catalog entry could not translate it — a wiring gap of its own) and the
    /// measurement helpers (`metrics::label_width`, `ContentWidth::*`). The `hint` arguments of
    /// `hint_field`/`text_field`/`password_field`/`message_field` go raw into
    /// `TextEdit::hint_text`, so they are not translated labels either.
    const KIT_CALLS: &[KitCall] = &[
        // layout.rs: `sized_row` draws `tr_label(text)`, and every row builder reaches it.
        KitCall { name: "row", args: &[1], id: false, trim: &[1] },
        KitCall { name: "status_line", args: &[1], id: false, trim: &[] },
        KitCall { name: "expr_row", args: &[1], id: false, trim: &[1] },
        KitCall { name: "hint_row", args: &[1], id: false, trim: &[1] },
        KitCall { name: "text_row", args: &[1], id: false, trim: &[1] },
        KitCall { name: "choice_row", args: &[1, 4], id: false, trim: &[1] },
        KitCall { name: "action_row", args: &[2], id: false, trim: &[] },
        KitCall { name: "section", args: &[2], id: false, trim: &[] },
        KitCall { name: "section_count", args: &[2], id: false, trim: &[] },
        // fields.rs
        KitCall { name: "multiline_text_field", args: &[1], id: false, trim: &[1] },
        KitCall { name: "dropdown", args: &[3], id: false, trim: &[] },
        KitCall { name: "cell_editor", args: &[3], id: false, trim: &[] },
        KitCall { name: "bounded_cell_editor", args: &[3], id: false, trim: &[] },
        KitCall { name: "search_field", args: &[3], id: false, trim: &[] },
        KitCall { name: "menu_filter", args: &[3], id: false, trim: &[] },
        KitCall { name: "placement_field", args: &[3], id: false, trim: &[] },
        KitCall { name: "canvas_value_field", args: &[4], id: false, trim: &[] },
        KitCall { name: "library_cell", args: &[3], id: false, trim: &[] },
        // actions.rs
        KitCall { name: "icon_button_at", args: &[3], id: false, trim: &[] },
        KitCall { name: "icon_button_colored", args: &[3], id: false, trim: &[] },
        KitCall { name: "footer", args: &[1, 2], id: false, trim: &[] },
        KitCall { name: "button", args: &[1], id: false, trim: &[] },
        KitCall { name: "primary_button", args: &[1], id: false, trim: &[] },
        KitCall { name: "wide_primary_button", args: &[1], id: false, trim: &[] },
        KitCall { name: "action_menu", args: &[1], id: false, trim: &[] },
        KitCall { name: "compact_button", args: &[2], id: false, trim: &[] },
        KitCall { name: "compact_toggle", args: &[2], id: false, trim: &[] },
        KitCall { name: "icon_label_button", args: &[1], id: false, trim: &[] },
        KitCall { name: "command_menu_button", args: &[2], id: false, trim: &[] },
        // choice.rs
        KitCall { name: "checkbox_grid", args: &[1], id: false, trim: &[] },
        KitCall { name: "options", args: &[2], id: false, trim: &[] },
        KitCall { name: "checkbox_row", args: &[2], id: false, trim: &[] },
        KitCall { name: "toggle_icon", args: &[2], id: false, trim: &[] },
        // table.rs
        KitCall { name: "Column::new", args: &[0], id: false, trim: &[] },
        KitCall { name: "plus_button", args: &[1], id: false, trim: &[] },
        KitCall { name: ".add_prompt", args: &[1, 2], id: false, trim: &[] },
        // every `Window`, `Confirm` and `Panel` action row ends in the kit footer
        KitCall { name: ".actions", args: &[0, 1, 2], id: false, trim: &[] },
        KitCall { name: "removable_header", args: &[1], id: false, trim: &[] },
        KitCall { name: "bin_button", args: &[1], id: false, trim: &[] },
        // menu.rs and search.rs; `CommandSearch::heading` passes its label to `tr`, an id.
        KitCall { name: "Menu::heading", args: &[1], id: false, trim: &[] },
        KitCall { name: "MenuItem::new", args: &[1], id: false, trim: &[] },
        KitCall { name: "button_enabled", args: &[1], id: false, trim: &[] },
        KitCall { name: "CommandSearch::heading", args: &[1], id: true, trim: &[] },
    ];

    /// A struct field the kit translates when it draws the value: `Footer { apply }`
    /// (actions.rs:116), `PairButton { label }` (actions.rs:217), `PopupOption { kind }`
    /// (choice.rs:379) and `WindowPage { label }` (panel.rs:561, an id).
    struct KitField {
        owner: &'static str,
        field: &'static str,
        id: bool,
    }

    const KIT_FIELDS: &[KitField] = &[
        KitField { owner: "Footer", field: "apply", id: false },
        KitField { owner: "PairButton", field: "label", id: false },
        KitField { owner: "PopupOption", field: "kind", id: false },
        KitField { owner: "WindowPage", field: "label", id: true },
    ];

    /// The kit's modules: only these may sit between `ui_kit` and a translated function in a path.
    const KIT_MODULES: &[&str] =
        &["layout", "fields", "actions", "choice", "table", "menu", "metrics", "text", "panel", "reports", "search", "status", "radial"];

    /// One leaf or glob of a `use` tree: the path it names (already made absolute against the
    /// file's module) and, for a leaf, the local name it binds.
    enum Import {
        Leaf { path: Vec<String>, local: String, public: bool },
        Glob { path: Vec<String> },
    }

    /// How one file's imports name the kit: function bindings, module bindings (`kit::row`,
    /// `l::row`) and glob imports (`use crate::ui_kit::*`).
    #[derive(Default)]
    struct Names {
        functions: BTreeMap<String, Target>,
        modules: BTreeMap<String, Vec<String>>,
        globs: Vec<Vec<String>>,
    }

    /// What a name or path resolves to: a kit function.
    #[derive(Clone, Copy)]
    enum Target {
        Kit(&'static str),
    }

    /// What the crate's files say about the kit: the names each file imports from it, and the
    /// public re-exports a module offers another (`dialogs::form_row` → `ui_kit::row`).
    struct Context {
        reexports: BTreeMap<Vec<String>, BTreeMap<String, Vec<String>>>,
        imports: BTreeMap<std::path::PathBuf, Vec<Import>>,
    }

    impl Context {
        fn new(files: &[(std::path::PathBuf, String)]) -> Self {
            let mut imports = BTreeMap::new();
            let mut reexports: BTreeMap<Vec<String>, BTreeMap<String, Vec<String>>> = BTreeMap::new();
            for (path, source) in files {
                let module = module_path(path);
                let file_imports = parsed_imports(source, &module);
                for import in &file_imports {
                    if let Import::Leaf { path: target, local, public: true } = import {
                        reexports.entry(module.clone()).or_default().insert(local.clone(), target.clone());
                    }
                }
                imports.insert(path.clone(), file_imports);
            }
            Self { reexports, imports }
        }

        /// How this file names the kit: bound functions, bound modules and glob imports.
        fn names(&self, path: &std::path::Path) -> Names {
            let mut names = Names::default();
            for import in self.imports.get(path).into_iter().flatten() {
                match import {
                    Import::Leaf { path: target, local, .. } => {
                        if let Some(found) = resolve_target(target, &self.reexports) {
                            names.functions.insert(local.clone(), found);
                        } else {
                            // Not a function target: the leaf may bind a module (`ui_kit as kit`).
                            names.modules.insert(local.clone(), target.clone());
                        }
                    }
                    Import::Glob { path } => names.globs.push(path.clone()),
                }
            }
            names
        }

        fn inside_kit(&self, path: &std::path::Path) -> bool {
            let module = module_path(path);
            module.get(1).is_some_and(|module| module == "ui_kit")
                && !module.get(2).is_some_and(|name| {
                    crate::test_support::KIT_COMPONENTS.contains(&name.as_str())
                        || crate::test_support::KIT_COMPONENTS.contains(&format!("{name}.rs").as_str())
                })
        }
    }

    /// The crate module path of a source file (`…/src/ui_kit/mod.rs` → `crate::ui_kit`).
    fn module_path(path: &std::path::Path) -> Vec<String> {
        let mut parts: Vec<String> = path.components().filter_map(|part| part.as_os_str().to_str().map(str::to_string)).collect();
        let start = parts.iter().rposition(|part| part == "src").map_or(0, |at| at + 1);
        // The kit crate's files sit under `crate::ui_kit`, where SolidCraft mounts the crate.
        let kit = start >= 2 && parts.get(start - 2).is_some_and(|dir| dir == "ui-kit");
        let mut relative: Vec<String> = parts.split_off(start);
        let file = relative.pop().unwrap_or_default();
        let stem = file.strip_suffix(".rs").unwrap_or(&file).to_string();
        let mut out = vec!["crate".to_string()];
        if kit {
            out.push("ui_kit".to_string());
        }
        out.extend(relative);
        if !matches!(stem.as_str(), "lib" | "main" | "mod") {
            out.push(stem);
        }
        out
    }

    /// The kit function or module text carrier a path names, following a module's public
    /// re-exports (`crate::dialogs::form_row` → `crate::ui_kit::row`). Only a path through
    /// `ui_kit` (or through a listed module) counts, so a same-named function elsewhere
    /// (`ContentWidth::button`, `other::button`) stays out.
    fn resolve_target(path: &[String], reexports: &BTreeMap<Vec<String>, BTreeMap<String, Vec<String>>>) -> Option<Target> {
        let mut path = path.to_vec();
        for _ in 0..4 {
            let (name, module) = path.split_last()?;
            if let Some(at) = module.iter().position(|segment| segment == "ui_kit")
                && (module.len() == at + 1 || KIT_MODULES.contains(&module[at + 1].as_str()))
                && let Some(kit) = free_kit(name)
            {
                return Some(Target::Kit(kit));
            }
            path = reexports.get(module)?.get(name)?.clone();
        }
        None
    }

    /// Make a `use`/call path absolute against the module of the file it appears in:
    /// `super::row` in `ui_kit/choice.rs` → `crate::ui_kit::row`, `self::x` → the file's own
    /// module, `crate::…` unchanged.
    fn normalize(module: &[String], path: &[String]) -> Vec<String> {
        match path.first().map(String::as_str) {
            // In the kit crate (`crate::ui_kit` here), `crate::` is the kit.
            Some("crate") if module.get(1).is_some_and(|m| m == "ui_kit") && path.get(1).is_none_or(|p| p != "ui_kit") => {
                let mut out = vec!["crate".to_string(), "ui_kit".to_string()];
                out.extend_from_slice(&path[1..]);
                out
            }
            Some("crate") => path.to_vec(),
            Some("solidcraft_ui_kit") => {
                let mut out = vec!["crate".to_string(), "ui_kit".to_string()];
                out.extend_from_slice(&path[1..]);
                out
            }
            Some("self") => {
                let mut out = module.to_vec();
                out.extend_from_slice(&path[1..]);
                out
            }
            Some("super") => {
                let supers = path.iter().take_while(|segment| segment.as_str() == "super").count();
                let mut out = module.to_vec();
                for _ in 0..supers {
                    out.pop();
                }
                out.extend_from_slice(&path[supers..]);
                out
            }
            _ => path.to_vec(),
        }
    }

    /// The target a qualified call names: through a module binding (`kit::row`, `l::row`) or a
    /// path relative to the file's module (`super::row`, `super::actions::…`).
    fn resolve_qualified(context: &Context, names: &Names, module: &[String], qualifier: &[String], name: &str) -> Option<Target> {
        if let Some(bound) = qualifier.first().and_then(|first| names.modules.get(first)) {
            let mut path = bound.clone();
            path.extend_from_slice(&qualifier[1..]);
            path.push(name.to_string());
            if let Some(target) = resolve_target(&path, &context.reexports) {
                return Some(target);
            }
        }
        let mut path = normalize(module, qualifier);
        path.push(name.to_string());
        resolve_target(&path, &context.reexports)
    }

    fn free_kit(name: &str) -> Option<&'static str> {
        KIT_CALLS.iter().find(|call| call.name == name).map(|call| call.name)
    }

    /// A standalone snippet, as if it were the file `src/live.rs`, for the scanner tests.
    fn literals(source: &str) -> Vec<(String, bool)> {
        literals_with(source, &[])
    }

    /// [`literals`] with extra files beside the snippet (a module whose re-exports it imports).
    fn literals_with(source: &str, extra: &[(&str, &str)]) -> Vec<(String, bool)> {
        let snippet = std::path::PathBuf::from("src/live.rs");
        let mut files = vec![(snippet.clone(), source.to_string())];
        files.extend(extra.iter().map(|(path, source)| (std::path::PathBuf::from(path), (*source).to_string())));
        literals_in(&Context::new(&files), &snippet, source)
    }

    /// [`literals`] for a snippet at a given crate path (for a file inside `ui_kit/`).
    fn literals_at(path: &str, source: &str) -> Vec<(String, bool)> {
        let path = std::path::PathBuf::from(path);
        literals_in(&Context::new(&[(path.clone(), source.to_string())]), &path, source)
    }

    /// Every label and id literal in `source` as `(text, id-only)`.
    fn literals_in(context: &Context, path: &std::path::Path, source: &str) -> Vec<(String, bool)> {
        // A file the tokenizer refuses would otherwise pass unchecked.
        let tokens = source.parse::<TokenStream>().expect("a UI source file tokenizes");
        // Which `tr` the file means, read from its tokens (no comments) with the spacing removed.
        let code: String = tokens.to_string().split_whitespace().collect();
        let label_file = code.contains("fntr(text:&str)->&str")
            || code.contains("lettr=crate::i18n::tr_label;")
            || code.contains("lettr=solidcraft_ui_text::tr_label;");
        let id_file = ["usecrate::i18n::tr;", "lettr=crate::i18n::tr;", "usesolidcraft_ui_text::tr;", "lettr=solidcraft_ui_text::tr_by_id;"]
            .iter()
            .any(|pattern| code.contains(pattern))
            || imports_i18n_tr(&code);
        let names = context.names(path);
        let mut out = Vec::new();
        scan(tokens.into_iter().collect(), label_file, id_file, &names, context, path, &mut out);
        out
    }

    /// Walk `tokens`, recording each call's literal; recurse into groups and skip `#[cfg(test)]`.
    fn scan(
        tokens: Vec<TokenTree>,
        label_file: bool,
        id_file: bool,
        names: &Names,
        context: &Context,
        path: &std::path::Path,
        out: &mut Vec<(String, bool)>,
    ) {
        let inside_kit = context.inside_kit(path);
        let module = module_path(path);
        let mut i = 0;
        while i < tokens.len() {
            if cfg_test(&tokens, i) {
                i = skip_item(&tokens, i + 2);
                continue;
            }
            if let TokenTree::Ident(ident) = &tokens[i] {
                let written = ident.to_string();
                let previous = tokens.get(i.wrapping_sub(1));
                let method = matches!(previous, Some(TokenTree::Punct(p)) if p.as_char() == '.');
                let qualified = matches!(previous, Some(TokenTree::Punct(p)) if p.as_char() == ':');
                let definition = matches!(previous, Some(TokenTree::Ident(id)) if id == "fn");
                if !definition {
                    if method {
                        // A receiver's type is unknown here, so a method is read by its name
                        // alone: a known limit (a foreign `.actions(…)` would be read as well).
                        kit_method(&written, &tokens, i, out);
                    } else {
                        match written.as_str() {
                            // The dialogs' own `tr` wraps `tr_label`; an imported `i18n::tr` keeps its id semantics.
                            "tr" if !qualified => push(&tokens, i + 1, &[0], id_file && !label_file, &[], out),
                            "tr_label" => push(&tokens, i + 1, &[0], false, &[], out),
                            "SelInput" if is_path(&tokens, i, "new") => push(&tokens, i + 4, &[0], false, &[], out),
                            "i18n" | "solidcraft_ui_text" if is_path(&tokens, i, "tr") => push(&tokens, i + 4, &[0], true, &[], out),
                            _ => {
                                // `Column::new`, `Menu::heading`, …: a type path, read by name (the
                                // same known limit as the methods).
                                kit_path(&written, &tokens, i, out);
                                // A free kit function counts from its origin only: called through
                                // `ui_kit::`, imported from `ui_kit` (or a module re-exporting it),
                                // or called inside `ui_kit/` itself.
                                let qualifier = qualifier(&tokens, i);
                                let resolved = if qualifier.is_empty() {
                                    names
                                        .functions
                                        .get(&written)
                                        .copied()
                                        .or_else(|| {
                                            // `use crate::ui_kit::*;` (or `use super::*;` in the kit)
                                            // makes the kit's functions callable unqualified.
                                            names.globs.iter().find_map(|glob| {
                                                let mut path = glob.clone();
                                                path.push(written.clone());
                                                resolve_target(&path, &context.reexports)
                                            })
                                        })
                                        .or_else(|| inside_kit.then(|| free_kit(&written)).flatten().map(Target::Kit))
                                } else {
                                    resolve_qualified(context, names, &module, &qualifier, &written)
                                };
                                match resolved {
                                    Some(Target::Kit(kit)) => kit_free(kit, &tokens, i, out),
                                    None => {}
                                }
                            }
                        }
                    }
                    kit_fields(&written, &tokens, i, out);
                }
            }
            if let TokenTree::Group(group) = &tokens[i] {
                scan(group.stream().into_iter().collect(), label_file, id_file, names, context, path, out);
            }
            i += 1;
        }
    }

    /// Record the label literals of a method call (`.actions`, `.add_prompt`), read by name.
    fn kit_method(written: &str, tokens: &[TokenTree], i: usize, out: &mut Vec<(String, bool)>) {
        for call in KIT_CALLS {
            if let Some(name) = call.name.strip_prefix('.')
                && written == name
            {
                push(tokens, i + 1, call.args, call.id, call.trim, out);
            }
        }
    }

    /// Record the label literals of a type-path call (`Column::new`, `Menu::heading`), read by the
    /// type's name — the same known limit as the methods.
    fn kit_path(written: &str, tokens: &[TokenTree], i: usize, out: &mut Vec<(String, bool)>) {
        for call in KIT_CALLS {
            if let Some((ty, name)) = call.name.split_once("::")
                && written == ty
                && is_path(tokens, i, name)
            {
                push(tokens, i + 4, call.args, call.id, call.trim, out);
            }
        }
    }

    /// Record the label literals of a free kit call that `resolve_kit` resolved to `kit`.
    fn kit_free(kit: &'static str, tokens: &[TokenTree], i: usize, out: &mut Vec<(String, bool)>) {
        for call in KIT_CALLS.iter().filter(|call| call.name == kit) {
            push(tokens, i + 1, call.args, call.id, call.trim, out);
        }
    }

    /// The translated field of a struct literal the kit draws (`Footer { apply: Some("Apply") }`).
    fn kit_fields(written: &str, tokens: &[TokenTree], i: usize, out: &mut Vec<(String, bool)>) {
        let Some(TokenTree::Group(braces)) = tokens.get(i + 1) else { return };
        if braces.delimiter() != Delimiter::Brace {
            return;
        }
        for spec in KIT_FIELDS.iter().filter(|spec| spec.owner == written) {
            for member in arguments(braces.stream().into_iter().collect()) {
                if !matches!(member.first(), Some(TokenTree::Ident(name)) if *name == spec.field)
                    || !matches!(member.get(1), Some(TokenTree::Punct(p)) if p.as_char() == ':')
                {
                    continue;
                }
                for literal in argument_literals(&member[2..]) {
                    out.push((literal, spec.id));
                }
            }
        }
    }

    /// The module path before a call's name (`crate::ui_kit::row` → `["crate", "ui_kit"]`).
    fn qualifier(tokens: &[TokenTree], i: usize) -> Vec<String> {
        let mut out = Vec::new();
        let mut k = i;
        while k >= 3
            && matches!(&tokens[k - 1], TokenTree::Punct(p) if p.as_char() == ':')
            && matches!(&tokens[k - 2], TokenTree::Punct(p) if p.as_char() == ':')
        {
            match &tokens[k - 3] {
                TokenTree::Ident(segment) => out.push(segment.to_string()),
                _ => break,
            }
            k -= 3;
        }
        out.reverse();
        out
    }

    /// Record the string literals that are argument `args` of the parenthesised group at `group`;
    /// `trim` drops the leading indent of the positions the kit normalises at run time.
    fn push(tokens: &[TokenTree], group: usize, args: &[usize], id_only: bool, trim: &[usize], out: &mut Vec<(String, bool)>) {
        let Some(TokenTree::Group(g)) = tokens.get(group) else { return };
        if g.delimiter() != Delimiter::Parenthesis {
            return;
        }
        let arguments = arguments(g.stream().into_iter().collect());
        for &arg in args {
            for value in arguments.get(arg).map_or_else(Vec::new, |tokens| argument_literals(tokens)) {
                out.push((if trim.contains(&arg) { value.trim_start().to_string() } else { value }, id_only));
            }
        }
    }

    /// Split a call's or a struct literal's tokens at its top-level commas. Nested calls, closures,
    /// blocks and lists are single groups, so their commas stay inside the member they belong to.
    fn arguments(tokens: Vec<TokenTree>) -> Vec<Vec<TokenTree>> {
        let mut out = vec![Vec::new()];
        for token in tokens {
            if matches!(&token, TokenTree::Punct(p) if p.as_char() == ',') {
                out.push(Vec::new());
            } else if let Some(argument) = out.last_mut() {
                argument.push(token);
            }
        }
        out
    }

    /// The label literal of one argument: `"A"`, `&"A"`, `&r#"A"#`, `Some("A")`, or every entry
    /// of a list (`&["A", "B"]`, `&mut [("A", a), ("B", b)]`). Anything else (a `match`, a
    /// `format!`, a variable) has no single label to read and contributes nothing.
    fn argument_literals(tokens: &[TokenTree]) -> Vec<String> {
        let tokens: Vec<&TokenTree> = tokens
            .iter()
            .filter(|token| !matches!(token, TokenTree::Punct(p) if p.as_char() == '&') && !matches!(token, TokenTree::Ident(id) if id == "mut"))
            .collect();
        match tokens.as_slice() {
            [TokenTree::Literal(lit)] => string_literal(lit).into_iter().collect(),
            [TokenTree::Ident(some), TokenTree::Group(group)] if *some == "Some" && group.delimiter() == Delimiter::Parenthesis => {
                argument_literals(&group.stream().into_iter().collect::<Vec<_>>())
            }
            [TokenTree::Group(group)] if group.delimiter() == Delimiter::Bracket => {
                arguments(group.stream().into_iter().collect()).iter().filter_map(|entry| list_entry_literal(entry)).collect()
            }
            _ => Vec::new(),
        }
    }

    /// One entry of a label list: `"A"` or the first literal of a tuple (`("A", &mut a)`).
    fn list_entry_literal(tokens: &[TokenTree]) -> Option<String> {
        match tokens {
            [TokenTree::Literal(lit)] => string_literal(lit),
            [TokenTree::Group(group)] if group.delimiter() == Delimiter::Parenthesis => match group.stream().into_iter().next() {
                Some(TokenTree::Literal(lit)) => string_literal(&lit),
                _ => None,
            },
            _ => None,
        }
    }

    fn string_literal(lit: &proc_macro2::Literal) -> Option<String> {
        syn::parse_str::<syn::LitStr>(&lit.to_string()).ok().map(|text| text.value())
    }

    /// Every `use` declaration in `source` as its leaves and globs, with paths made absolute
    /// against the module `module` of the file.
    fn parsed_imports(source: &str, module: &[String]) -> Vec<Import> {
        let mut out = Vec::new();
        if let Ok(tokens) = source.parse::<TokenStream>() {
            collect_imports(tokens.into_iter().collect(), module, &mut out);
        }
        out
    }

    fn collect_imports(tokens: Vec<TokenTree>, module: &[String], out: &mut Vec<Import>) {
        let mut i = 0;
        while i < tokens.len() {
            if cfg_test(&tokens, i) {
                i = skip_item(&tokens, i + 2);
                continue;
            }
            if matches!(&tokens[i], TokenTree::Ident(id) if id == "use") {
                let public = matches!(tokens.get(i.wrapping_sub(1)), Some(TokenTree::Ident(id)) if id == "pub")
                    || matches!(tokens.get(i.wrapping_sub(1)), Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Parenthesis)
                        && matches!(tokens.get(i.wrapping_sub(2)), Some(TokenTree::Ident(id)) if id == "pub");
                let mut j = i + 1;
                let mut tree = Vec::new();
                while j < tokens.len() && !matches!(&tokens[j], TokenTree::Punct(p) if p.as_char() == ';') {
                    tree.push(tokens[j].clone());
                    j += 1;
                }
                use_tree(&tree, &[], module, public, out);
                i = j;
            }
            if let TokenTree::Group(group) = &tokens[i] {
                collect_imports(group.stream().into_iter().collect(), module, out);
            }
            i += 1;
        }
    }

    /// Solve one `use` tree: a path with nested `{…}` groups, `as` aliases and `*` globs.
    fn use_tree(tokens: &[TokenTree], prefix: &[String], module: &[String], public: bool, out: &mut Vec<Import>) {
        let mut path = prefix.to_vec();
        let mut local = None;
        let mut i = 0;
        while i < tokens.len() {
            match &tokens[i] {
                TokenTree::Ident(id) if id == "as" => {
                    if let Some(TokenTree::Ident(alias)) = tokens.get(i + 1) {
                        local = Some(alias.to_string());
                    }
                    i += 2;
                    continue;
                }
                TokenTree::Ident(id) => path.push(id.to_string()),
                TokenTree::Punct(p) if p.as_char() == '*' => {
                    out.push(Import::Glob { path: normalize(module, &path) });
                    return;
                }
                TokenTree::Group(group) if group.delimiter() == Delimiter::Brace => {
                    for part in arguments(group.stream().into_iter().collect()) {
                        use_tree(&part, &path, module, public, out);
                    }
                    return;
                }
                _ => {}
            }
            i += 1;
        }
        if path.is_empty() {
            return;
        }
        let last = path.last().cloned().unwrap_or_default();
        if last == "self" {
            // `use crate::ui_kit::{self, …}` binds the module itself.
            let target = normalize(module, &path[..path.len() - 1]);
            let local = local.unwrap_or_else(|| target.last().cloned().unwrap_or_default());
            out.push(Import::Leaf { path: target, local, public });
        } else {
            let target = normalize(module, &path);
            out.push(Import::Leaf { path: target, local: local.unwrap_or(last), public });
        }
    }

    /// The files a source file includes as *external* test modules (`#[cfg(test)] mod gallery;`),
    /// resolved like rustc: `name.rs` or `name/mod.rs` in the module directory, or a `#[path]` file
    /// relative to the declaring file. An inline `#[cfg(test)] mod tests { … }` includes no file.
    fn test_module_files(declaring: &std::path::Path, source: &str) -> Vec<std::path::PathBuf> {
        let mut out = Vec::new();
        if let Ok(tokens) = source.parse::<TokenStream>() {
            collect_test_files(declaring, tokens.into_iter().collect(), &mut out);
        }
        out
    }

    fn collect_test_files(declaring: &std::path::Path, tokens: Vec<TokenTree>, out: &mut Vec<std::path::PathBuf>) {
        let mut i = 0;
        while i < tokens.len() {
            if cfg_test(&tokens, i) {
                // Only the annotated item counts. Further attributes and a `pub` may sit between
                // `#[cfg(test)]` and an external `mod name;`; a `fn`, a `struct` or an inline
                // `mod name { … }` includes no file (and a following `mod panel;` is production).
                let mut k = i + 2;
                let mut attribute = None;
                loop {
                    if let (Some(TokenTree::Punct(hash)), Some(TokenTree::Group(group))) = (tokens.get(k), tokens.get(k + 1))
                        && hash.as_char() == '#'
                        && group.delimiter() == Delimiter::Bracket
                    {
                        let inner: Vec<TokenTree> = group.stream().into_iter().collect();
                        if let [TokenTree::Ident(id), TokenTree::Punct(p), TokenTree::Literal(lit)] = inner.as_slice()
                            && id == "path"
                            && p.as_char() == '='
                            && let Some(text) = string_literal(lit)
                        {
                            attribute = Some(text);
                        }
                        k += 2;
                        continue;
                    }
                    if let Some(TokenTree::Ident(vis)) = tokens.get(k)
                        && vis == "pub"
                    {
                        k += if matches!(tokens.get(k + 1), Some(TokenTree::Group(group)) if group.delimiter() == Delimiter::Parenthesis) {
                            2
                        } else {
                            1
                        };
                        continue;
                    }
                    break;
                }
                if matches!(tokens.get(k), Some(TokenTree::Ident(id)) if id == "mod")
                    && let Some(TokenTree::Ident(name)) = tokens.get(k + 1)
                    && matches!(tokens.get(k + 2), Some(TokenTree::Punct(p)) if p.as_char() == ';')
                {
                    out.extend(module_file(declaring, &name.to_string(), attribute.as_deref()));
                }
                i = skip_item(&tokens, i + 2);
                continue;
            }
            if let TokenTree::Group(group) = &tokens[i] {
                collect_test_files(declaring, group.stream().into_iter().collect(), out);
            }
            i += 1;
        }
    }

    /// The files a `mod name;` declaration may name, from the declaring file.
    fn module_file(declaring: &std::path::Path, name: &str, attribute: Option<&str>) -> Vec<std::path::PathBuf> {
        let dir = declaring.parent().unwrap_or(std::path::Path::new("."));
        if let Some(path) = attribute {
            // A `#[path]` on a non-inline module is relative to the declaring file's directory.
            let mut candidates = vec![dir.join(path)];
            if !path.ends_with(".rs") {
                candidates.push(dir.join(path).join("mod.rs"));
            }
            return candidates;
        }
        let file = declaring.file_name().and_then(|name| name.to_str()).unwrap_or_default();
        let module_dir =
            if matches!(file, "mod.rs" | "lib.rs" | "main.rs") { dir.to_path_buf() } else { dir.join(declaring.file_stem().unwrap_or_default()) };
        vec![module_dir.join(format!("{name}.rs")), module_dir.join(name).join("mod.rs")]
    }

    fn is_path(tokens: &[TokenTree], i: usize, name: &str) -> bool {
        let colon = |k: usize| matches!(tokens.get(k), Some(TokenTree::Punct(p)) if p.as_char() == ':');
        colon(i + 1) && colon(i + 2) && matches!(tokens.get(i + 3), Some(TokenTree::Ident(id)) if *id == name)
    }

    /// Whether `tokens[i]` starts the attribute `#[cfg(test)]`.
    fn cfg_test(tokens: &[TokenTree], i: usize) -> bool {
        matches!(tokens.get(i), Some(TokenTree::Punct(p)) if p.as_char() == '#')
            && matches!(tokens.get(i + 1), Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Bracket
                && g.stream().to_string().split_whitespace().collect::<String>() == "cfg(test)")
    }

    /// Past the item starting at `i`: its first `{…}` body or `;`. `#[cfg(test)]` on a single field,
    /// array element or expression is not modelled (the UI sources have none).
    fn skip_item(tokens: &[TokenTree], mut i: usize) -> usize {
        while i < tokens.len()
            && !matches!(&tokens[i], TokenTree::Group(g) if g.delimiter() == Delimiter::Brace)
            && !matches!(&tokens[i], TokenTree::Punct(p) if p.as_char() == ';')
        {
            i += 1;
        }
        (i + 1).min(tokens.len())
    }

    /// Whether the file imports `tr` from `crate::i18n` or `solidcraft_ui_text` inside a use list,
    /// from the use list in `code` (spacing removed) under its own name.
    fn imports_i18n_tr(code: &str) -> bool {
        ["usecrate::i18n::{", "usesolidcraft_ui_text::{"].iter().any(|import| {
            code.split_once(import).is_some_and(|(_, rest)| rest.split_once('}').is_some_and(|(list, _)| list.split(',').any(|name| name == "tr")))
        })
    }

    /// The names the hand-written kit probes import, exactly as a UI file would.
    const KIT_IMPORTS: &str = concat!(
        "use crate::ui_kit::{row, status_line, expr_row, hint_row, text_row, choice_row, section, section_count, ",
        "multiline_text_field, dropdown, cell_editor, bounded_cell_editor, search_field, menu_filter, placement_field, ",
        "library_cell, icon_button_at, icon_button_colored, footer, button, primary_button, ",
        "wide_primary_button, action_menu, compact_button, compact_toggle, icon_label_button, command_menu_button, ",
        "checkbox_grid, options, checkbox_row, action_row, toggle_icon, removable_header, bin_button, ",
        "Column, Menu, MenuItem, CommandSearch};"
    );

    /// A snippet as a UI file: the kit imports, then the call under test.
    fn kit(source: &str) -> Vec<(String, bool)> {
        literals(&format!("{KIT_IMPORTS}\nfn live() {{ {source} }}"))
    }

    fn texts(found: &[(String, bool)]) -> Vec<&str> {
        found.iter().map(|(text, _)| text.as_str()).collect()
    }

    /// One call per kit function, written with the signature it really has. The guard must read
    /// the label where the kit translates it — including the six `(ui, label, …)` actions whose
    /// label is the second argument and `choice_row`'s options.
    #[test]
    fn every_kit_call_is_read_at_its_real_signature() {
        install();
        let cases: &[(&str, &[&str])] = &[
            ("row(ui, \"row\", |ui| {})", &["row"]),
            ("status_line(ui, \"status_line\", StatusTone::Dim)", &["status_line"]),
            ("expr_row(ui, \"expr_row\", value)", &["expr_row"]),
            ("hint_row(ui, \"hint_row\", value, hint)", &["hint_row"]),
            ("text_row(ui, \"text_row\", value, hint)", &["text_row"]),
            (
                "choice_row(ui, \"choice_row\", id, selected, &[\"First option\", \"Second option\"])",
                &["choice_row", "First option", "Second option"],
            ),
            ("section(ui, id, \"section\", true, |ui| {})", &["section"]),
            ("section_count(ui, id, \"section_count\", true, Some(2), |ui| {})", &["section_count"]),
            ("multiline_text_field(ui, \"multiline_text_field\", id, value)", &["multiline_text_field"]),
            ("dropdown(ui, id, selected, &[\"dropdown option\"])", &["dropdown option"]),
            ("cell_editor(ui, id, value, \"cell_editor\", invalid)", &["cell_editor"]),
            ("bounded_cell_editor(ui, id, value, \"bounded_cell_editor\", invalid, limit)", &["bounded_cell_editor"]),
            ("search_field(ui, id, value, \"search_field\")", &["search_field"]),
            ("menu_filter(ui, id, value, \"menu_filter\")", &["menu_filter"]),
            ("placement_field(ui, id, value, \"placement_field\")", &["placement_field"]),
            ("library_cell(ui, id, value, \"library_cell\", |ui| {})", &["library_cell"]),
            ("icon_button_at(ui, rect, icon, \"icon_button_at\")", &["icon_button_at"]),
            ("icon_button_colored(ui, rect, icon, \"icon_button_colored\", None)", &["icon_button_colored"]),
            ("footer(ui, \"footer ok\", \"footer cancel\", true, Footer::default())", &["footer ok", "footer cancel"]),
            ("button(ui, \"button\", Button::Normal)", &["button"]),
            ("primary_button(ui, \"primary_button\")", &["primary_button"]),
            ("wide_primary_button(ui, \"wide_primary_button\")", &["wide_primary_button"]),
            ("action_menu(ui, \"action_menu\", |ui| {})", &["action_menu"]),
            ("compact_button(ui, glyph, \"compact_button\", true, false)", &["compact_button"]),
            ("compact_toggle(ui, glyph, \"compact_toggle\", true, false)", &["compact_toggle"]),
            ("icon_label_button(ui, \"icon_label_button\", icon, true, false)", &["icon_label_button"]),
            ("command_menu_button(ui, id, \"command_menu_button\", icon, shortcut, true)", &["command_menu_button"]),
            ("checkbox_grid(ui, &mut [(\"checkbox_grid\", value)], 1)", &["checkbox_grid"]),
            ("options(ui, id, &mut [(\"options\", value)])", &["options"]),
            ("checkbox_row(ui, key, \"checkbox_row\", true)", &["checkbox_row"]),
            ("action_row(ui, key, \"action_row\")", &["action_row"]),
            ("toggle_icon(ui, row, \"toggle_icon\", selected, icon)", &["toggle_icon"]),
            ("Column::new(\"Column::new\", 1.0)", &["Column::new"]),
            ("table.add_prompt(ui, \"add_prompt\", \"add_prompt tooltip\")", &["add_prompt", "add_prompt tooltip"]),
            ("window.actions(\"actions ok\", \"actions cancel\", Some(\"actions apply\"))", &["actions ok", "actions cancel", "actions apply"]),
            ("removable_header(ui, \"removable_header\")", &["removable_header"]),
            ("bin_button(ui, \"bin_button\")", &["bin_button"]),
            ("Menu::heading(ui, \"Menu::heading\")", &["Menu::heading"]),
            ("MenuItem::new(id, \"MenuItem::new\", icon)", &["MenuItem::new"]),
        ];
        for (call, expected) in cases {
            assert_eq!(texts(&kit(call)), *expected, "{call}");
        }
        assert_eq!(kit("CommandSearch::heading(ui, \"search.commands\", 3)"), [("search.commands".to_string(), true)]);
    }

    /// `Footer { apply }` is drawn (and translated) by the kit footer (actions.rs:108–116).
    #[test]
    fn a_footer_apply_label_is_found() {
        install();
        let source = "footer(ui, \"OK\", \"Cancel\", true, Footer { apply: Some(\"Review apply\"), ..Default::default() })";
        assert_eq!(texts(&kit(source)), ["OK", "Cancel", "Review apply"]);
    }

    /// `PairButton { label }` is drawn translated by `button_pair` (actions.rs:217).
    #[test]
    fn a_pair_button_label_is_found() {
        install();
        let source = "button_pair(ui, key, [false, false], [PairButton { key: \"a\", label: \"Look At\", icon: None }, \
                      PairButton { key: \"b\", label: \"Slice\", icon: None }])";
        assert_eq!(texts(&kit(source)), ["Look At", "Slice"]);
    }

    /// `PopupOption { kind }` is drawn translated in the completion popup (choice.rs:379).
    #[test]
    fn a_popup_option_kind_is_found() {
        install();
        let source = "popup_list(ctx, id, anchor, 0, &[PopupOption { text: \"t\", detail: \"d\", kind: \"Parameter\", color }], hint)";
        assert_eq!(kit(source), [("Parameter".to_string(), false)]);
    }

    /// A preferences page's `label` reaches `tr`, an id (panel.rs:561).
    #[test]
    fn a_window_page_label_is_an_id() {
        install();
        let source = "const PAGES: [WindowPage<App>; 1] = [WindowPage { icon: \"settings\", label: \"ui.general\", scroll: true }];";
        assert_eq!(literals(source), [("ui.general".to_string(), true)]);
    }

    /// An inline `#[cfg(test)] mod … { … }` is skipped where it stands and excludes no file.
    #[test]
    fn an_inline_test_module_does_not_exclude_a_file() {
        install();
        let declaring = std::path::Path::new("/crate/src/ui_kit/mod.rs");
        assert!(test_module_files(declaring, "#[cfg(test)] mod panel { fn helper() {} }").is_empty());
        assert_eq!(
            test_module_files(declaring, "#[cfg(test)] mod gallery;"),
            [std::path::PathBuf::from("/crate/src/ui_kit/gallery.rs"), std::path::PathBuf::from("/crate/src/ui_kit/gallery/mod.rs")]
        );
    }

    /// Only the item `#[cfg(test)]` annotates counts: a following production `mod panel;` is not
    /// a test file (the old search ran past the test function).
    #[test]
    fn a_test_function_does_not_exclude_a_following_module() {
        install();
        let declaring = std::path::Path::new("/crate/src/ui_kit/mod.rs");
        assert!(test_module_files(declaring, "#[cfg(test)] fn helper() {}\nmod panel;").is_empty());
    }

    /// A test module with a `#[path]` attribute is still resolved (and excluded).
    #[test]
    fn a_test_module_with_a_path_attribute_is_still_excluded() {
        install();
        let files = test_module_files(std::path::Path::new("/crate/src/ui_kit/mod.rs"), "#[cfg(test)] #[path = \"x_tests.rs\"] mod x_tests;");
        assert_eq!(files, [std::path::PathBuf::from("/crate/src/ui_kit/x_tests.rs")]);
    }

    /// A `#[path]` attribute resolves relative to the declaring file's directory.
    #[test]
    fn a_path_attribute_resolves_beside_the_declaring_file() {
        install();
        let files = test_module_files(std::path::Path::new("/crate/src/ui_kit/layout.rs"), "#[cfg(test)] #[path = \"layout_tests.rs\"] mod tests;");
        assert_eq!(files, [std::path::PathBuf::from("/crate/src/ui_kit/layout_tests.rs")]);
    }

    /// `row` reaches the dialogs as `form_row`; the alias must not hide a label.
    #[test]
    fn a_kit_function_imported_under_an_alias_is_found() {
        install();
        let source = "use crate::ui_kit::{field, row as form_row}; fn live() { form_row(ui, \"missing\", |ui| {}); }";
        assert_eq!(literals(source), [("missing".to_string(), false)]);
    }

    /// A plain `use … as …` binds the kit function too.
    #[test]
    fn a_plain_import_alias_is_found() {
        install();
        let source = "use crate::ui_kit::row as custom_row; fn live() { custom_row(ui, \"missing\", |ui| {}); }";
        assert_eq!(literals(source), [("missing".to_string(), false)]);
    }

    /// A nested `use` group binds `layout::row` under its alias.
    #[test]
    fn a_nested_import_alias_is_found() {
        install();
        let source = "use crate::ui_kit::{layout::{row as r}, field}; fn live() { r(ui, \"missing\", |ui| {}); }";
        assert_eq!(literals(source), [("missing".to_string(), false)]);
    }

    /// An alias belongs to its file: the same name in another file is no kit call.
    #[test]
    fn an_alias_in_another_file_does_not_apply() {
        install();
        assert_eq!(
            literals("use crate::ui_kit::row as custom_row; fn live() { custom_row(ui, \"in file\", |ui| {}); }"),
            [("in file".to_string(), false)]
        );
        assert!(literals("fn live() { custom_row(ui, \"other file\", |ui| {}); }").is_empty());
    }

    /// `dialogs` re-exports `row` as `form_row`; importing that name still names the kit.
    #[test]
    fn a_reexported_kit_name_is_followed() {
        install();
        let source = "use crate::dialogs::form_row; fn live() { form_row(ui, \"missing\", |ui| {}); }";
        assert_eq!(
            literals_with(source, &[("src/dialogs.rs", "pub(crate) use crate::ui_kit::{field, row as form_row};")]),
            [("missing".to_string(), false)]
        );
    }

    /// A free function of another module is no kit call, even when it is named `row`.
    #[test]
    fn a_free_function_from_another_module_is_not_a_kit_call() {
        install();
        assert!(literals("fn live() { other::row(ui, \"Not a kit label\", |ui| {}); }").is_empty());
    }

    /// `use crate::ui_kit as kit;` keeps the module binding for qualified calls.
    #[test]
    fn a_kit_module_import_binds_qualified_calls() {
        install();
        assert_eq!(literals("use crate::ui_kit as kit; fn f() { kit::row(ui, \"Missing\", |ui| {}); }"), [("Missing".to_string(), false)]);
        assert_eq!(literals("use crate::ui_kit::layout as l; fn f() { l::row(ui, \"Missing\", |ui| {}); }"), [("Missing".to_string(), false)]);
    }

    /// A glob import of the kit makes its functions callable unqualified.
    #[test]
    fn a_kit_glob_import_binds_unqualified_calls() {
        install();
        assert_eq!(literals("use crate::ui_kit::*; fn f() { row(ui, \"Missing\", |ui| {}); }"), [("Missing".to_string(), false)]);
    }

    /// A relative alias import in a kit file resolves against the file's module path.
    #[test]
    fn a_relative_alias_import_is_resolved() {
        install();
        let source = "use super::{row as custom_row}; fn f() { custom_row(ui, \"Missing\", |ui| {}); }";
        assert_eq!(literals_at("src/ui_kit/choice.rs", source), [("Missing".to_string(), false)]);
    }

    /// A glob from another module does not make a same-named function a kit call.
    #[test]
    fn a_foreign_glob_import_is_not_a_kit_call() {
        install();
        assert!(literals("use crate::other::*; fn f() { row(ui, \"X\", |ui| {}); }").is_empty());
    }

    /// A call through the kit's own path is a kit call without an import.
    #[test]
    fn a_kit_path_through_ui_kit_is_found() {
        install();
        assert_eq!(literals("fn live() { ui_kit::row(ui, \"missing\", |ui| {}); }"), [("missing".to_string(), false)]);
    }

    /// A call inside `ui_kit/` counts without an import, as `ui_kit/choice.rs` calls `section`.
    #[test]
    fn a_call_inside_the_kit_is_found() {
        install();
        let source = "fn options(ui: &mut Ui, id: &str, items: &mut [(&str, &mut bool)]) { section(ui, id, \"missing\", true, |ui| {}); }";
        assert_eq!(literals_at("src/ui_kit/choice.rs", source), [("missing".to_string(), false)]);
    }

    /// Only the row label is normalised at run time (`sized_row`); everything else keeps its spaces.
    #[test]
    fn only_row_labels_are_trimmed() {
        install();
        assert_eq!(kit("expr_row(ui, \"  Minimum\", value)"), [("Minimum".to_string(), false)]);
        assert_eq!(literals("fn live() { tr_label(\"  Radius\"); }"), [("  Radius".to_string(), false)]);
        assert_eq!(kit("dropdown(ui, id, selected, &[\"  Option\"])"), [("  Option".to_string(), false)]);
        assert_eq!(
            kit("choice_row(ui, \"  Label\", id, selected, &[\"  Option\"])"),
            [("Label".to_string(), false), ("  Option".to_string(), false)]
        );
    }

    /// The reference cases from the review, kept as tests of the token scanner.
    #[test]
    fn ordinary_and_multiline_row_calls_are_found() {
        install();
        assert_eq!(literals("fn live() { row_label(\n ui, \n\"missing\"); }").len(), 0);
        assert_eq!(kit("row(\n ui, \n\"missing\", |ui| {});").len(), 1);
    }

    #[test]
    fn cfg_test_function_with_lifetime_preserves_production() {
        install();
        let found = literals("#[cfg(test)] fn helper<'a>(x: &'a str) { let c = '}'; } fn live() { tr_label(\"missing\"); }");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, "missing");
    }

    #[test]
    fn multiline_bare_tr_is_found() {
        install();
        let found = literals("use crate::i18n::tr; fn live() { tr(\n\"missing\"); }");
        assert_eq!(found.len(), 1);
        assert!(found[0].1, "tr imported from crate::i18n is an id");
    }

    #[test]
    fn raw_label_is_found() {
        install();
        assert_eq!(literals(r##"fn live() { tr_label(r#"missing"#); }"##).len(), 1);
    }

    #[test]
    fn comments_are_ignored() {
        install();
        assert_eq!(literals("// tr_label(\"missing\")\nfn live() {}").len(), 0);
    }

    #[test]
    fn raw_string_in_test_function_preserves_production() {
        install();
        let s = r###"#[cfg(test)] fn helper() { let s = r#"" { "#; } fn live() { tr_label("missing"); }"###;
        assert_eq!(literals(s).len(), 1);
    }

    #[test]
    fn cfg_marker_in_comment_preserves_production() {
        install();
        assert_eq!(literals("// #[cfg(test)]\nfn live() { tr_label(\"missing\"); }").len(), 1);
    }

    #[test]
    fn decoded_escape_matches_catalog_text() {
        install();
        assert_eq!(literals(r#"tr_label("Say \"hello\"")"#)[0].0, "Say \"hello\"");
    }

    #[test]
    fn a_call_inside_a_macro_is_found() {
        install();
        assert_eq!(literals("fn live() { format!(\"{}\", tr_label(\"missing\")); }").len(), 1);
    }

    #[test]
    fn a_row_label_after_a_longer_first_argument_is_found() {
        install();
        assert_eq!(
            kit("row(&mut ui, \"missing\", |ui| {}); row(self.ui, \"  other\", |ui| {});"),
            [("missing".to_string(), false), ("other".to_string(), false)]
        );
    }

    /// The kit's `menu::button` hands its label to `MenuItem::new` → `tr_label`; all three
    /// origins count: the `crate::ui_kit::menu::…` path, a `use` import and a call inside the kit.
    #[test]
    fn a_menu_button_label_is_found() {
        install();
        assert_eq!(
            literals("fn live() { crate::ui_kit::menu::button(ui, \"Add to New Folder\", \"folder\"); }"),
            [("Add to New Folder".to_string(), false)]
        );
        assert_eq!(
            literals("use crate::ui_kit::menu::button; fn live() { button(ui, \"Remove from Folder\", \"folder\"); }"),
            [("Remove from Folder".to_string(), false)]
        );
        assert_eq!(
            literals_at("src/ui_kit/menu.rs", "fn f() { button(ui, \"Roll Back Here\", \"history\"); }"),
            [("Roll Back Here".to_string(), false)]
        );
    }

    /// `menu::button_enabled` takes the same label at the same position.
    #[test]
    fn a_menu_button_enabled_label_is_found() {
        install();
        assert_eq!(
            literals("fn live() { crate::ui_kit::menu::button_enabled(ui, \"Rename Feature\", \"rename\", enabled); }"),
            [("Rename Feature".to_string(), false)]
        );
    }

    /// Another module's `button(…)` is still no text carrier, with or without a qualifier.
    #[test]
    fn a_foreign_button_is_still_not_a_text_carrier() {
        install();
        assert!(literals("fn live() { other::button(ui, \"Not a label\", icon); }").is_empty());
        assert!(literals("fn live() { button(ui, \"Not a label\", icon); }").is_empty());
    }

    /// `ui_kit::row_label(ui)` only reads the row's accessibility tag: it takes no literal, so the
    /// guard must not choke on it (the dialogs' own `row_label(ui, text)` is gone).
    #[test]
    fn reading_the_row_label_takes_no_literal() {
        install();
        assert_eq!(literals("fn live() { ui_kit::row_label(ui); row_label(ui); }").len(), 0);
    }

    #[test]
    fn a_comment_or_spacing_does_not_change_which_tr_a_file_means() {
        install();
        let id = [("Preferences".to_string(), true)];
        assert_eq!(literals("// fn tr(text: &str) -> &str\nuse crate::i18n::tr;\nfn live() { tr(\"Preferences\"); }"), id);
        assert_eq!(literals("use crate :: i18n :: tr;\nfn live() { tr(\"Preferences\"); }"), id);
        assert_eq!(literals("use crate::i18n::{format, tr};\nfn live() { tr(\"Preferences\"); }"), id);
        assert_eq!(literals("fn live() { let tr = crate::i18n::tr; tr(\"Preferences\"); }"), id);
    }

    #[test]
    fn lao_catalog_is_registered_and_translates_keys() {
        install();
        let lo = Locale::for_language("lo");
        assert_eq!(lo.name(), "ພາສາລາວ");
        assert!(is_supported("lo"));
    }

    #[test]
    fn hindi_catalog_is_registered_and_translates_keys() {
        install();
        let hi = Locale::for_language("hi");
        assert_eq!(hi.name(), "हिन्दी");
        assert!(is_supported("hi"));
        assert_eq!(solidcraft_ui_text::match_system_tags(&["hi-IN".to_string()]), "hi");
        assert_eq!(hi.text("ui.preferences"), "प्राथमिकताएँ");
        assert_eq!(hi.label("Extrude"), "एक्सट्रूड");
        assert_eq!(hi.command("cmd.file_export", "Export"), "निर्यात");
        assert_eq!(tr!(hi, "document.save_changes", name = "My {design}"), "क्या My {design} में बदलाव सहेजें?");
        assert_eq!(hi.dynamic("Sketch1"), "स्केच1");
        assert_eq!(hi.dynamic("Body2"), "बॉडी2");
    }

    #[test]
    fn inside_kit_excludes_directory_backed_kit_components() {
        let context = Context::new(&[]);
        assert!(!context.inside_kit(std::path::Path::new("crates/ui-kit/src/panel_runtime/workspace.rs")));
        assert!(context.inside_kit(std::path::Path::new("crates/ui-kit/src/choice.rs")));
    }
}
