//! The words a drawing prints that SolidCraft gives it (#19884): its title blocks' labels, its
//! tables' headings, its view labels' words and a built-in template's note and document type, saved
//! as built-in messages ([`PaperText`]) and printed in the drawing's language wherever a sheet is
//! laid out, so a change of the language reprints them. Text someone typed prints as typed, in every
//! language.
//!
//! - [`resolve`] is the one rule every layout calls: typed text as it is; a message in the
//!   drawing's language, from the catalog the host installed for it ([`translated`]), in logical
//!   order, as paper sets right-to-left text itself.
//! - Without that catalog's word (the CLI and MCP install none yet) a message prints its English
//!   ([`MESSAGES`]), which a test keeps equal to the catalog's, as `plugin::messages` does.
//! - [`built_in_block`] says which built-in title block a block is, one the last release saved, its
//!   labels typed in English, among them.
//! - [`default_name`] is the one rule for the names SolidCraft gives a design and its parts
//!   (`Untitled`, `Sketch1`, `Body2`, `Component3`), which the screen and paper both ask: the
//!   screen in its display order, paper ([`given_name`]) in reading order. So a design never named
//!   prints "Sans titre" in a French drawing's Title cell and parts list, as its tab says.
//! - [`material_name`] and [`finish`] are the one rule for SolidCraft's own materials and the finishes
//!   its list offers, in a title block, a parts list and a note alike (#22084): the whole text, exactly
//!   one of them, prints in the drawing's language, and what the design saves never changes.
//!
//! **Cost:** a message is a search of the installed catalogs' list (about 40) and a map lookup, about
//! 40 a sheet, each time a sheet's text is laid out, never per frame. A name is three prefix checks,
//! and a lookup only when it is a default name. A finish is nine lookups in each catalog, once for each
//! finish a sheet shows.

use std::borrow::Cow;
use std::sync::LazyLock;

use solidcraft_doc::DEFAULT_MATERIAL;
use solidcraft_doc::bom::Unmade;
use solidcraft_doc::drawing::{Drawing, gost};
use solidcraft_doc::hardware_catalog::HardwareKind;
use solidcraft_doc::sheet::BendWords;
use solidcraft_geom::cell::{CellAlign, PaperText};
use solidcraft_geom::title_block::{self, CellKind, TitleBlock};

pub use solidcraft_doc::drawing::words::{MESSAGES, english};

/// What `text` prints in a drawing written in `language` (its BCP 47 tag): typed text as typed; a
/// built-in message in that language, else in English, else its id, which no catalog has.
pub fn resolve<'t>(language: &str, text: &'t PaperText) -> Cow<'t, str> {
    match (text.typed_text(), text.message()) {
        (Some(typed), _) => Cow::Borrowed(typed),
        // A later build's message, which this one doesn't know, prints the text its file has for it.
        (None, Some(id)) => Cow::Borrowed(translated(language, id).or_else(|| english(id)).or(text.otherwise()).unwrap_or(id)),
        (None, None) => Cow::Borrowed(""),
    }
}

/// Built-in message `id` as a drawing in `language` prints it: in that language, else in English,
/// else its id, which no catalog has.
pub fn word<'i>(language: &str, id: &'i str) -> &'i str {
    translated(language, id).or_else(|| english(id)).unwrap_or(id)
}

/// Message `id` in the installed catalog a drawing in `language` reads ([`catalog`]), in reading order;
/// none when that catalog lacks it. Read through
/// [`Locale::reading`](solidcraft_ui_text::Locale::reading): the app embeds most catalogs as a
/// table with no JSON, so the catalog's JSON alone would read as empty there. The app reads by it a
/// word it types onto a drawing for someone, a revision table's First Issue.
pub fn translated(language: &str, id: &str) -> Option<&'static str> {
    solidcraft_ui_text::Locale::new(catalog(language)?).reading(id)
}

/// The installed catalog for a drawing in `language`: the tag's own (`zh-TW`), else the one the app
/// would pick for a computer in that language ([`solidcraft_ui_text::match_system_tags`]: `fr` for
/// `fr-CA`, Traditional Chinese for `zh-HK` and `zh-Hant`, `he` for Hebrew's older `iw`), else the first
/// of the same language (`pt-BR` for `pt`). One catalog, never a second behind it: a word Traditional
/// Chinese lacks reads in English, not in Simplified.
fn catalog(language: &str) -> Option<&'static solidcraft_ui_text::Catalog> {
    let installed = solidcraft_ui_text::locales();
    let named = |id: &str| installed.iter().copied().find(|catalog| catalog.id.eq_ignore_ascii_case(id));
    let base = |tag: &str| tag.split(['-', '_']).next().unwrap_or_default().to_ascii_lowercase();
    named(&language.replace('_', "-")).or_else(|| {
        // English is also what it answers for a language no catalog has.
        let matched = named(solidcraft_ui_text::match_system_tags(&[language.to_string()]))?;
        if base(matched.id) != "en" || base(language) == "en" {
            return Some(matched);
        }
        installed.iter().copied().find(|catalog| base(catalog.id) == base(language))
    })
}

/// `text` in a language when it is a name SolidCraft gives by default, else none: `Untitled`, a new
/// design's name, as `ui.untitled`, and `Sketch1`, `Body2` and `Component3` as their kind's message
/// with the number. `message` reads a message in that language (the screen's display order, or
/// paper's reading order, [`given_name`]); none when the language lacks it leaves `text`, which is
/// its English, as it is. Only the whole name, exactly as SolidCraft gives it: "Untitled bracket",
/// "untitled" and another language's word for it ("Sans titre") are names someone typed. A name typed
/// as exactly "Untitled" reads as the default, as a design under it counts as never named.
pub fn default_name<'m>(text: &str, message: impl FnOnce(&'static str) -> Option<&'m str>) -> Option<String> {
    let (untitled, id) = UNTITLED;
    if text == untitled {
        return message(id).map(str::to_string);
    }
    for (prefix, id) in NUMBERED_NAMES {
        if let Some(number) = text.strip_prefix(prefix)
            && !number.is_empty()
            && number.chars().all(|c| c.is_ascii_digit())
        {
            // The number is digits only.
            return message(id).map(|template| template.replace(NUMBER, number));
        }
    }
    None
}

/// SolidCraft's own materials, each by the name its library gives it, which the design saves, and the
/// message that says it in a language (#22084).
const MATERIAL_NAMES: &[(&str, &str)] = &[
    ("Steel", "drawing.paper.material.steel"),
    ("Stainless Steel", "drawing.paper.material.stainless_steel"),
    ("Aluminum", "drawing.paper.material.aluminum"),
    ("Brass", "drawing.paper.material.brass"),
    ("Copper", "drawing.paper.material.copper"),
    ("Titanium", "drawing.paper.material.titanium"),
    ("Cast Iron", "drawing.paper.material.cast_iron"),
    ("ABS Plastic", "drawing.paper.material.abs"),
    ("PLA", "drawing.paper.material.pla"),
    ("Nylon", "drawing.paper.material.nylon"),
    ("Polycarbonate", "drawing.paper.material.polycarbonate"),
    ("Oak", "drawing.paper.material.oak"),
    ("Glass", "drawing.paper.material.glass"),
];

/// The common finishes the finish field offers, in its order: the messages that say each in a
/// language. A design saves the words picked, in the language SolidCraft showed then, so one reworded
/// here prints as saved in a design that has the old words.
pub const COMMON_FINISHES: [&str; 9] = [
    "ui.finish.common.powder_coat_matt",
    "ui.finish.common.powder_coat_gloss",
    "ui.finish.common.zinc_plate",
    "ui.finish.common.galvanized",
    "ui.finish.common.anodized_clear",
    "ui.finish.common.anodized_black",
    "ui.finish.common.passivated",
    "ui.finish.common.brushed",
    "ui.finish.common.mill",
];

/// Material `name` as drawing `d` prints it (#22084): one of SolidCraft's own in the drawing's language,
/// or as its library names it where that language has no word for it; any other name as given. Only the
/// whole name, as the library spells it: a design can't have a material of its own by such a name.
/// "Default", of a body with no material chosen, is none of them.
pub(crate) fn material_name<'t>(d: &Drawing, name: &'t str) -> Cow<'t, str> {
    let own = MATERIAL_NAMES.iter().find(|(own, _)| *own == name).filter(|_| !d.prints_as_saved);
    Cow::Borrowed(own.and_then(|(_, id)| translated(&d.language, id)).unwrap_or(name))
}

/// What drawing `d` prints for `made_of`, the materials of what a mass counts (#22084), `unmade` being the
/// bodies in it with no material: nothing where a body has none, as the default one isn't a material anyone
/// makes a part of; and a material the design hasn't got, or that has no density, by the name assigned. A
/// material typed for the part stands for its bodies' and stays. A drawing that prints as saved says "Default".
pub(crate) fn materials(d: &Drawing, made_of: Vec<String>, unmade: &Unmade) -> Vec<String> {
    if d.prints_as_saved || !made_of.iter().any(|name| name == DEFAULT_MATERIAL) {
        return made_of;
    }
    let Some(assigned) = &unmade.materials else { return Vec::new() };
    let mut named: Vec<String> = made_of.into_iter().filter(|name| name != DEFAULT_MATERIAL).collect();
    for name in assigned {
        if !named.contains(name) {
            named.push(name.clone());
        }
    }
    named
}

/// Finish `text` as drawing `d` prints it (#22084): one of [`COMMON_FINISHES`], in whichever language it
/// was picked, in the drawing's language, or in English where that has no word for it; any other text
/// as typed.
pub(crate) fn finish<'t>(d: &Drawing, text: &'t str) -> Cow<'t, str> {
    let common = if d.prints_as_saved { None } else { common_finish(text) };
    Cow::Borrowed(common.and_then(|id| translated(&d.language, id).or_else(|| translated("en", id))).unwrap_or(text))
}

/// The one common finish that reads exactly `text` in an installed language; none when two do, as
/// nothing says which was picked.
fn common_finish(text: &str) -> Option<&'static str> {
    let reads = |id: &&str| solidcraft_ui_text::locales().iter().any(|catalog| solidcraft_ui_text::Locale::new(catalog).reading(id) == Some(text));
    let mut found = COMMON_FINISHES.into_iter().filter(reads);
    let id = found.next()?;
    found.next().is_none().then_some(id)
}

/// What a parts list in `language` calls press-in hardware of `kind`.
pub(crate) fn hardware_name(language: &str, kind: HardwareKind) -> &'static str {
    let id = match kind {
        HardwareKind::Nut => "drawing.paper.hardware.nut",
        HardwareKind::FlushNut => "drawing.paper.hardware.flush_nut",
        HardwareKind::Stud => "drawing.paper.hardware.stud",
        HardwareKind::Standoff => "drawing.paper.hardware.standoff",
    };
    word(language, id)
}

/// The words and the decimal mark drawing `d` writes a flat pattern's bend notes with.
pub(crate) fn bend_words(d: &Drawing) -> BendWords {
    let said = |id: &'static str| word(d.words_language(), id).to_string();
    BendWords { up: said("drawing.paper.bend.up"), down: said("drawing.paper.bend.down"), marker: d.decimal_marker() }
}

/// A new design's name and the message that says it in a language.
pub(crate) const UNTITLED: (&str, &str) = ("Untitled", "ui.untitled");
/// The default names SolidCraft numbers (`Sketch1`, `Body2`, `Component3`): the name before its
/// number, and the message that says it in a language, with [`NUMBER`] where the number goes.
const NUMBERED_NAMES: [(&str, &str); 3] = [("Sketch", "browser.sketch_name"), ("Body", "browser.body_name"), ("Component", "browser.component_name")];
/// The one placeholder of a [`NUMBERED_NAMES`] message.
const NUMBER: &str = "{number}";

/// A name of the design or a part of it as a drawing written in `language` prints it: a default
/// name ([`default_name`]) in that language, in reading order, as the screen shows it; any other
/// name as given.
pub fn given_name<'t>(language: &str, text: &'t str) -> Cow<'t, str> {
    default_name(text, |id| translated(language, id)).map_or(Cow::Borrowed(text), Cow::Owned)
}

/// `block` as it prints in English, each label typed and each start or end at the side English puts
/// it (#22084): two blocks that print the same in English are the same block, whichever of them
/// types its labels and whichever names built-in messages, and whichever saves its words at their
/// start and whichever at the left, as a block saved before starts did. A cell's image is the
/// sheet's own picture, not part of the block's words, so it is left out of this comparison too.
pub(crate) fn in_english(block: &TitleBlock) -> TitleBlock {
    let in_english = |align: CellAlign| CellAlign::from(align.on_paper(false));
    let mut english = block.clone();
    for cell in &mut english.cells {
        if let Some(label) = cell.label.as_mut() {
            label.text = PaperText::typed(resolve("en", &label.text));
            label.align = in_english(label.align);
        }
        if let CellKind::Text(text) = &mut cell.kind {
            text.align = in_english(text.align);
            text.image = None;
        }
    }
    english
}

/// A title block SolidCraft offers by name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuiltInBlock {
    Standard,
    /// The built-in one until #22084, with every ISO 7200 cell.
    Iso7200,
    Compact,
    /// GOST 2.104's Form 1 for a part.
    GostForm1,
    /// GOST 2.104's Form 1 for an assembly, without the material.
    GostForm1Assembly,
    /// GOST 2.104's Form 2 for a text document's first sheet.
    GostForm2,
    /// GOST 2.104's Form 2a for a later sheet.
    GostForm2a,
}

/// Which built-in block `block` is, as a drawing has it now or as the last release saved it: its words
/// as messages or as their English. None for a block of someone's own.
pub fn built_in_block(block: &TitleBlock) -> Option<BuiltInBlock> {
    static BLOCKS: LazyLock<[(BuiltInBlock, TitleBlock); 7]> = LazyLock::new(|| {
        [
            (BuiltInBlock::Standard, in_english(&title_block::default_block())),
            (BuiltInBlock::Iso7200, in_english(&title_block::iso_7200_block())),
            (BuiltInBlock::Compact, in_english(&title_block::compact_block())),
            (BuiltInBlock::GostForm1, in_english(&gost::form_1(false))),
            (BuiltInBlock::GostForm1Assembly, in_english(&gost::form_1(true))),
            (BuiltInBlock::GostForm2, in_english(&gost::form_2())),
            (BuiltInBlock::GostForm2a, in_english(&gost::form_2a())),
        ]
    });
    // Most blocks of someone's own differ in their size or their cells already.
    let alike = |known: &TitleBlock| known.size_mm == block.size_mm && known.cells.len() == block.cells.len();
    if !BLOCKS.iter().any(|(_, known)| alike(known)) {
        return None;
    }
    let english = in_english(block);
    BLOCKS.iter().find(|(_, known)| *known == english).map(|(name, _)| *name)
}

/// The pseudo-language of the engine's test catalogs (G2, #19884): every paper message and default
/// name ([`default_name`]) is its English between [`PSEUDO_OPEN`] and [`PSEUDO_CLOSE`], so a word on
/// paper that isn't wrapped didn't come through [`resolve`] or [`given_name`]. `qps-ploc` is a pseudo-locale tag (`qps` is in BCP 47's
/// private-use range).
#[cfg(test)]
pub(crate) const PSEUDO: &str = "qps-ploc";
/// The marks round a pseudo-language word: Liberation Sans has them, so a wrapped word stays one run
/// in the built-in font with no font to fall back to (it has no `⟦` or `⟧`).
#[cfg(test)]
pub(crate) const PSEUDO_OPEN: char = '‹';
#[cfg(test)]
pub(crate) const PSEUDO_CLOSE: char = '›';

/// Catalogs for the engine's tests, which no host installs: English; French and German with the
/// paper words and default names they read (French a through hole's word too), a few materials and
/// finishes, two German finishes with the same words; Chinese with the
/// words a zh-CN drawing printed in English in 0.57.0 (#19884) and a through hole's word, and Traditional Chinese with a paper word;
/// Hebrew, right to left, with one name; and [`PSEUDO`] with every one of [`MESSAGES`], the
/// library's materials and the default names, made from them. One list, installed once per process, so tests running side by side agree; the system
/// language is pinned to English first, as the app's own tests pin it.
#[cfg(test)]
pub(crate) fn install_test_catalogs() {
    use std::collections::BTreeMap;
    use std::sync::OnceLock;

    use solidcraft_ui_text::Catalog;
    static ENGLISH: Catalog =
        Catalog::new("en", "English", r#"{"ui.finish.common.anodized_black": "Anodized, black", "ui.finish.common.brushed": "Brushed"}"#);
    static FRENCH: Catalog = Catalog::new(
        "fr",
        "Français",
        r#"{"drawing.paper.cell.title": "Titre", "drawing.paper.cell.legal_owner": "Propriétaire légal",
            "drawing.paper.heading.item": "REP", "drawing.paper.heading.quantity": "QTÉ",
            "drawing.paper.view_label.view": "VUE", "drawing.paper.view_label.detail": "DÉTAIL",
            "drawing.paper.view_label.scale": "ÉCHELLE", "ui.untitled": "Sans titre",
            "browser.component_name": "Composant{number}",
            "drawing.paper.template.part_type": "Plan de pièce", "drawing.paper.template.assembly_type": "Assemblage",
            "drawing.paper.template.part_note": "Sauf indication contraire : linéaire ±0.2 mm, angles ±0.5°. Casser les arêtes vives 0.2 mm.",
            "drawing.paper.template.assembly_note": "Sauf indication contraire : positions d'assemblage ±0.5 mm, angles ±1°. Les tolérances des pièces figurent sur les plans de pièces.",
            "drawing.paper.material.steel": "Acier", "drawing.paper.material.brass": "Laiton",
            "ui.finish.common.anodized_black": "Anodisation, noire",
            "drawing.paper.callout.through": "DÉBOUCHANT"}"#,
    );
    static GERMAN: Catalog = Catalog::new(
        "de",
        "Deutsch",
        r#"{"drawing.paper.cell.title": "Titel", "drawing.paper.bend.up": "NACH OBEN", "drawing.paper.cell.legal_owner": "Rechtlicher Eigentümer",
            "drawing.paper.heading.item": "POS.", "drawing.paper.heading.quantity": "MENGE",
            "drawing.paper.view_label.view": "ANSICHT", "drawing.paper.view_label.detail": "EINZELHEIT",
            "drawing.paper.view_label.scale": "MASSSTAB", "ui.untitled": "Ohne Titel",
            "drawing.paper.material.steel": "Stahl", "ui.finish.common.anodized_black": "Eloxiert, schwarz",
            "ui.finish.common.passivated": "Zweimal", "ui.finish.common.mill": "Zweimal", "ui.finish.common.brushed": "Gebürstet"}"#,
    );
    static HEBREW: Catalog = Catalog::new("he", "עברית", r#"{"ui.untitled": "ללא שם"}"#);
    static CHINESE: Catalog = Catalog::new(
        "zh",
        "中文",
        r#"{"drawing.paper.view_label.view": "视图", "drawing.paper.view_label.scale": "比例", "drawing.paper.cell.scale": "比例",
            "drawing.paper.template.part_note": "除非另有说明：线性 ±0.2 mm，角度 ±0.5°。去除锐边 0.2 mm。",
            "drawing.paper.callout.through": "通孔"}"#,
    );
    static CHINESE_TRADITIONAL: Catalog = Catalog::new("zh-TW", "繁體中文", r#"{"drawing.paper.view_label.view": "視圖"}"#);
    static RUSSIAN: Catalog = Catalog::new(
        "ru",
        "Русский",
        r#"{
            "drawing.paper.frame.duplicate_inventory": "Инв. № дубл.",
            "drawing.paper.frame.first_used": "Перв. примен.",
            "drawing.paper.frame.format": "Формат",
            "drawing.paper.frame.original_inventory": "Инв. № подл.",
            "drawing.paper.frame.reference_number": "Справ. №",
            "drawing.paper.frame.replacement_inventory": "Взам. инв. №",
            "drawing.paper.frame.signature_date": "Подп. и дата",
            "drawing.paper.gost.change.document": "№ докум.",
            "drawing.paper.gost.change.number": "Изм.",
            "drawing.paper.gost.change.signature": "Подп.",
            "drawing.paper.gost.date": "Дата",
            "drawing.paper.gost.letter": "Лит.",
            "drawing.paper.gost.role.approved": "Утв.",
            "drawing.paper.gost.role.checked": "Пров.",
            "drawing.paper.gost.role.developed": "Разраб.",
            "drawing.paper.gost.role.standards_check": "Н.контр.",
            "drawing.paper.gost.role.technical_check": "Т.контр.",
            "drawing.paper.gost.sheets": "Листов",
            "drawing.paper.cell.mass": "Масса",
            "drawing.paper.cell.scale": "Масштаб",
            "drawing.paper.cell.sheet": "Лист"
        }"#,
    );
    static WRAPPED: OnceLock<Catalog> = OnceLock::new();
    static LOCALES: OnceLock<[&Catalog; 8]> = OnceLock::new();
    let locales = LOCALES.get_or_init(|| {
        let numbered = NUMBERED_NAMES.map(|(prefix, id)| (id, format!("{prefix}{NUMBER}")));
        let english = MESSAGES.iter().map(|(id, english)| (*id, english.to_string())).chain([(UNTITLED.1, UNTITLED.0.to_string())]).chain(numbered);
        let english = english.chain(MATERIAL_NAMES.iter().map(|(name, id)| (*id, name.to_string())));
        let wrapped: BTreeMap<&str, String> = english.map(|(id, english)| (id, format!("{PSEUDO_OPEN}{english}{PSEUDO_CLOSE}"))).collect();
        let json = serde_json::to_string(&wrapped).unwrap_or_default();
        let pseudo = WRAPPED.get_or_init(|| Catalog::new(PSEUDO, "Pseudo", Box::leak(json.into_boxed_str())));
        [&ENGLISH, &FRENCH, &GERMAN, &HEBREW, &CHINESE, &CHINESE_TRADITIONAL, &RUSSIAN, pseudo]
    });
    solidcraft_ui_text::pin_system_language();
    solidcraft_ui_text::install(locales);
}

#[cfg(test)]
mod tests {
    use solidcraft_doc::drawing::SheetComponent;
    use solidcraft_doc::drawing::table::{Kind, MassFormat, PartsList};
    use solidcraft_doc::drawing::template::{BUILT_INS, built_in};
    use solidcraft_doc::drawing::view::{DETAIL_WORDS, ViewLabel};
    use solidcraft_geom::title_block::{default_block, iso_7200_block};

    use super::*;

    /// Every built-in message the built-in blocks, a new table, a new view label and the built-in
    /// templates' cells name has its English here (G1): a message without it would print its id in
    /// the CLI. The app's tests keep this English equal to the catalog's and check every language has
    /// the words.
    #[test]
    fn every_built_in_paper_word_has_its_english() {
        let list = Kind::PartsList(PartsList {
            of: SheetComponent { source: 1, component: 0 },
            view: Default::default(),
            group: Default::default(),
            fold: false,
            purchased_contents: false,
            mass: MassFormat::default(),
            hardware: false,
        });
        let label = ViewLabel::given("A".into());
        let mut named: Vec<PaperText> = Vec::new();
        named.extend(default_block().cells.into_iter().chain(iso_7200_block().cells).filter_map(|cell| cell.label).map(|label| label.text));
        named.extend([list, Kind::Revision].iter().flat_map(|kind| kind.default_table().columns).map(|column| column.heading));
        named.extend([label.words, label.scale_words, PaperText::built_in(DETAIL_WORDS)]);
        // Each template's note and document type, over its first sheet's cells.
        for name in BUILT_INS {
            let template = built_in(name).unwrap_or_else(|| panic!("no built-in {name}")).unwrap();
            named.extend(template.sheets.iter().flat_map(|sheet| sheet.title_block_overrides.values().cloned()));
        }
        // Every cell of both built-in blocks has a label, however many cells they come to hold.
        let cells = default_block().cells.len() + iso_7200_block().cells.len();
        assert_eq!(named.len(), cells + 12 + 3 + 10 * 2);
        for text in &named {
            let id = text.message().unwrap_or_else(|| panic!("{text:?} is typed: a built-in word is a message"));
            assert!(english(id).is_some(), "{id} has no English");
        }
        // And nothing here that nothing names.
        let mut ids: std::collections::BTreeSet<&str> = named.iter().filter_map(PaperText::message).collect();
        // And the words no record holds: a callout's, press-in hardware's, a bend's, First Issue,
        // and the GOST captions whose Russian form words are rendered as messages when laid out.
        let read =
            ["drawing.paper.bend.", "drawing.paper.callout.", "drawing.paper.frame.", "drawing.paper.gost.", "drawing.paper.hardware.", "revision."];
        ids.extend(MESSAGES.iter().map(|(id, _)| *id).filter(|id| read.iter().any(|start| id.starts_with(start))));
        assert!(ids.contains(crate::drawing_hardware_callout::THROUGH));
        assert_eq!(ids.len(), MESSAGES.len());
        assert!(MESSAGES.windows(2).all(|pair| pair[0].0 < pair[1].0), "sorted by id, once each");
    }

    /// Typed text prints as typed in every language, even when it reads like a message's id; a
    /// message prints its English with no catalog for the language, and an id nothing knows prints
    /// as itself. A block saved with English labels typed is the built-in block in English; one
    /// label typed otherwise isn't.
    #[test]
    fn typed_text_stays_and_a_message_falls_back_to_english() {
        for language in ["en", "xx", "fr-CA", ""] {
            assert_eq!(resolve(language, &PaperText::typed("Werkstoff")), "Werkstoff");
            assert_eq!(resolve(language, &PaperText::typed("drawing.paper.cell.title")), "drawing.paper.cell.title");
        }
        assert_eq!(resolve("xx", &PaperText::built_in("drawing.paper.heading.quantity")), "QTY");
        assert_eq!(resolve("en", &PaperText::built_in("drawing.paper.no_such_word")), "drawing.paper.no_such_word");
        let mut saved = default_block();
        for label in saved.cells.iter_mut().filter_map(|cell| cell.label.as_mut()) {
            label.text = PaperText::typed(english(label.text.message().unwrap_or_default()).unwrap_or_default());
        }
        assert_ne!(saved, default_block());
        assert_eq!(in_english(&saved), in_english(&default_block()));
        if let Some(label) = saved.cells.first_mut().and_then(|cell| cell.label.as_mut()) {
            label.text = PaperText::typed("Part name");
        }
        assert_ne!(in_english(&saved), in_english(&default_block()));
    }

    /// With catalogs installed, a message prints the drawing's language, by its exact tag or its base
    /// language; a word that language lacks prints English.
    #[test]
    fn a_message_prints_in_the_drawings_language() {
        install_test_catalogs();
        let title = PaperText::built_in("drawing.paper.cell.title");
        assert_eq!([resolve("fr", &title), resolve("fr-CA", &title), resolve("DE", &title)], ["Titre", "Titre", "Titel"]);
        let view = PaperText::built_in("drawing.paper.view_label.view");
        assert_eq!([resolve("zh-TW", &view), resolve("zh", &view)], ["視圖", "视图"], "the exact tag's word, not its base language's");
        assert_eq!(resolve("fr", &PaperText::built_in("drawing.paper.cell.mass")), "Mass", "the test catalog lacks it");
        assert_eq!(resolve("ja", &title), "Title", "no catalog: English");
    }

    /// Any tag of a language reads its catalog (#22084): the regions and the script of Traditional
    /// Chinese Traditional, any other Chinese Simplified, and Hebrew by its older code. A word Traditional
    /// Chinese lacks reads in English, never in Simplified.
    #[test]
    fn a_regional_tag_reads_its_languages_catalog() {
        install_test_catalogs();
        let view = PaperText::built_in("drawing.paper.view_label.view");
        for (language, word) in
            [("zh-HK", "視圖"), ("zh-Hant", "視圖"), ("zh_TW", "視圖"), ("zh-Hans-CN", "视图"), ("zh-SG", "视图"), ("fr-CH", "VUE"), ("sw", "VIEW")]
        {
            assert_eq!(resolve(language, &view), word, "{language}");
        }
        assert_eq!(given_name("iw", "Untitled"), given_name("he", "Untitled"));
        for language in ["zh-TW", "zh-HK"] {
            assert_eq!(resolve(language, &PaperText::built_in("drawing.paper.view_label.scale")), "SCALE", "{language}: not Simplified");
        }
    }

    /// A new drawing written in `language`.
    fn written_in(language: &str) -> Drawing {
        let mut d = built_in("iso-a3-part").unwrap().unwrap();
        d.language = language.into();
        d
    }

    /// Every material of SolidCraft's library but the one a body has by default has its message (#22084).
    #[test]
    fn every_library_material_has_its_message() {
        use solidcraft_doc::MATERIALS;
        let library: Vec<&str> = MATERIALS.iter().map(|(name, ..)| *name).filter(|name| *name != DEFAULT_MATERIAL).collect();
        assert_eq!(MATERIAL_NAMES.iter().map(|(name, _)| *name).collect::<Vec<_>>(), library);
        let ids: std::collections::BTreeSet<&str> = MATERIAL_NAMES.iter().map(|(_, id)| *id).collect();
        assert_eq!(ids.len(), MATERIAL_NAMES.len());
    }

    /// One of the library's materials prints in the drawing's language (#22084), and in English where that
    /// has no word for it. "Default", and any name that isn't exactly one of them, prints as it is, and
    /// all of them do in a drawing that prints as saved.
    #[test]
    fn a_library_material_prints_in_the_drawings_language_and_any_other_as_named() {
        install_test_catalogs();
        for (language, name, printed) in
            [("fr", "Steel", "Acier"), ("fr-CA", "Brass", "Laiton"), ("de", "Steel", "Stahl"), ("de", "Brass", "Brass"), ("en", "Steel", "Steel")]
        {
            assert_eq!(material_name(&written_in(language), name), printed, "{language}");
        }
        for name in ["Default", "steel", "Steel ", "Steel 4140", "Stahl", "5052-H32", ""] {
            assert_eq!(material_name(&written_in("fr"), name), name);
        }
        let saved = Drawing { prints_as_saved: true, ..written_in("fr") };
        assert_eq!(material_name(&saved, "Steel"), "Steel");
    }

    /// A finish of the list, picked in any language, prints in the drawing's (#22084), and in English where
    /// that has no word for it. Words two finishes share, and text that isn't exactly one of them, print as
    /// they are, and all of them do in a drawing that prints as saved.
    #[test]
    fn a_common_finish_prints_in_the_drawings_language_and_a_typed_one_as_typed() {
        install_test_catalogs();
        let black = ["Anodized, black", "Anodisation, noire", "Eloxiert, schwarz"];
        for picked in black {
            for (language, printed) in [("en", black[0]), ("fr", black[1]), ("de", black[2]), ("he", black[0])] {
                assert_eq!(finish(&written_in(language), picked), printed, "{picked} in {language}");
            }
            assert_eq!(finish(&Drawing { prints_as_saved: true, ..written_in("fr") }, picked), picked);
        }
        assert_eq!(finish(&written_in("fr"), "Gebürstet"), "Brushed", "French has no word for it");
        for typed in ["Zweimal", "Anodised 15 µm, black", "anodized, black", "Anodized, black ", "Anodized", ""] {
            for language in ["en", "fr", "de"] {
                assert_eq!(finish(&written_in(language), typed), typed, "{language}");
            }
        }
    }

    /// A name SolidCraft gives by default prints in the drawing's language (#19884), by its exact tag
    /// or its base language, a number in its kind's word, and right-to-left text in reading order, not
    /// the screen's display order. With no word for it, it prints as given, which is its English. Only
    /// the whole name, exactly: another language's word for Untitled, Untitled in other capitals or
    /// with more words, and a kind with no number are names someone typed, and print as typed.
    #[test]
    fn a_default_name_prints_in_the_drawings_language_and_a_typed_one_as_typed() {
        install_test_catalogs();
        assert_eq!(
            [given_name("fr", "Untitled"), given_name("fr-CA", "Untitled"), given_name("de", "Untitled")],
            ["Sans titre", "Sans titre", "Ohne Titel"]
        );
        assert_eq!(given_name("fr", "Component3"), "Composant3");
        assert_eq!(given_name("he", "Untitled"), "ללא שם", "reading order");
        for language in ["en", "ja", "xx", ""] {
            for name in ["Untitled", "Component3", "Sketch1"] {
                assert_eq!(given_name(language, name), name, "{language}: no word for it, so its English");
            }
        }
        for typed in ["Sans titre", "Ohne Titel", "untitled", "UNTITLED", "Untitled bracket", " Untitled", "Component", "Component3a", "Bracket"] {
            for language in ["fr", "de", "he", "en"] {
                assert_eq!(given_name(language, typed), typed, "{language}: `{typed}` is typed");
            }
        }
        assert_eq!(default_name("Body2", |id| (id == "browser.body_name").then_some("Corps {number}")).as_deref(), Some("Corps 2"));
        assert_eq!(default_name("Body2", |_| None), None, "a language without the word");
    }
}
