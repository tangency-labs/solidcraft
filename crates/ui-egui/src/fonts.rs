//! The host part of the interface type: SolidCraft's bundled IBM Plex faces (from its look,
//! `solidcraft_look::fonts`), user overrides, and language-specific system fallbacks (CJK, Hangul,
//! Thai, Hebrew, Arabic, Georgian), installed under the names the kit's type API gives (see [`crate::ui_kit::type_face`]).
//! The same definitions are used on desktop and web; the web shell adds Japanese and Chinese
//! faces on demand.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

#[cfg(not(target_arch = "wasm32"))]
mod system_fallback;

use egui::{FontDefinitions, FontFamily};
#[cfg(not(target_arch = "wasm32"))]
use solidcraft_engine::sketch::fallback;

use crate::ui_kit::type_face::{
    CHINESE_FALLBACK, CJK_FALLBACK, HANGUL_FALLBACK, UI_FONT, any_painted_text, fallback_order, is_ideograph, is_kana, needs_cjk_font, sans_families,
};
use solidcraft_look::fonts::{self as look, with_symbol_fallback};
// The Thai, Hebrew and Arabic faces come only from the desktop's system font search (and the tests).
use crate::ui_kit::type_face::ARABIC_FALLBACK;
#[cfg(not(target_arch = "wasm32"))]
use crate::ui_kit::type_face::SYMBOL_FALLBACK;
#[cfg(any(test, not(target_arch = "wasm32")))]
use crate::ui_kit::type_face::{DEVANAGARI_FALLBACK, GEORGIAN_FALLBACK, HEBREW_FALLBACK, LAO_FALLBACK, THAI_FALLBACK};

fn all_families() -> impl Iterator<Item = FontFamily> {
    sans_families().into_iter().chain([FontFamily::Monospace])
}

// Keep pending definitions too: set_fonts takes effect on the next frame, while the web
// fetch and preference update can both finish before that frame starts.
fn installed_fonts_id() -> egui::Id {
    egui::Id::unique("solidcraft_interface_fonts")
}

fn install(ctx: &egui::Context, mut fonts: FontDefinitions) {
    // The Plex faces lack ⌀. Share the drawing face so even an offline sketch has the sign.
    // Web font updates may reinstall definitions that already include it.
    const SYMBOLS: &str = "drawing-symbols";
    if !fonts.font_data.contains_key(SYMBOLS) {
        let data = egui::FontData::from_static(solidcraft_engine::sketch::DRAWING_SYMBOL_FONT);
        fonts.font_data.insert(SYMBOLS.into(), Arc::new(data));
        for family in all_families() {
            fonts.families.entry(family).or_default().push(SYMBOLS.into());
        }
    }
    let fonts = with_symbol_fallback(fonts);
    ctx.data_mut(|d| d.insert_temp(installed_fonts_id(), fonts.clone()));
    look::apply(ctx, fonts);
}

/// Install only the bundled definitions (also used by the offscreen scenario shell).
pub fn setup_bundled_fonts(ctx: &egui::Context) {
    install(ctx, look::definitions());
}

/// The interface font a preference names (#1290): an installed family, a font file, or the
/// sketch text's built-in family. `None` for the default (empty) or a font that can't be read.
pub fn ui_font(name: &str) -> Option<egui::FontData> {
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    let data = solidcraft_engine::sketch::font_data(Some(name)).ok()?;
    ttf_parser::Face::parse(data.bytes(), data.index).ok()?;
    let mut font = egui::FontData::from_owned(data.bytes().to_vec());
    font.index = data.index;
    Some(font)
}

/// The family text in the installed font `name` is laid out in (a weld symbol's lettering), or none
/// while the font is being read, off the window thread, and where this computer has none of that
/// name. Asked each time the text is drawn: fonts installed afresh (another language chosen) drop
/// it, and it is added again.
pub(crate) fn installed_family(ctx: &egui::Context, name: &str) -> Option<FontFamily> {
    type Read = Arc<std::sync::OnceLock<Option<egui::FontData>>>;
    let entry = crate::ui_kit::type_face::installed_entry(name);
    let family = crate::ui_kit::type_face::installed_family(name);
    if ctx.fonts(|f| f.definitions().families.contains_key(&family)) {
        return Some(family);
    }
    let id = egui::Id::unique(&entry);
    let read = ctx.data(|d| d.get_temp::<Read>(id)).unwrap_or_else(|| {
        let read = Read::default();
        ctx.data_mut(|d| d.insert_temp(id, read.clone()));
        let (slot, name, ctx) = (read.clone(), name.to_owned(), ctx.clone());
        let work = move || {
            let _ = slot.set(ui_font(&name));
            ctx.request_repaint();
        };
        #[cfg(not(target_arch = "wasm32"))]
        // (with no thread to be had the font is not read: the view's own is drawn)
        let _ = std::thread::Builder::new().name("symbol font".into()).spawn(work);
        #[cfg(target_arch = "wasm32")]
        work();
        read
    });
    let font = read.get()?.clone()?;
    ctx.add_font(egui::FontInsert::new(&entry, font, vec![egui::InsertFontFamily { family, priority: egui::FontPriority::Highest }]));
    ctx.request_repaint();
    None
}

/// Names of the chosen font file's medium, semibold and bold siblings, each ahead of
/// [`UI_FONT`] in its weight family.
const UI_FONT_WEIGHTS: [&str; 3] = ["ui_font_medium", "ui_font_semibold", "ui_font_bold"];

fn is_ui_font_entry(entry: &str) -> bool {
    entry == UI_FONT || UI_FONT_WEIGHTS.contains(&entry)
}

/// Put a chosen interface face first in every sans family; keep Plex and language fallbacks.
/// A user-selected static face keeps its own weight (we never synthesize a bold face).
pub fn with_ui_font(fonts: FontDefinitions, font: egui::FontData) -> FontDefinitions {
    with_ui_font_faces(fonts, font, [None, None, None])
}

/// [`with_ui_font`], with the medium, semibold and bold families led by `heavier` faces.
pub fn with_ui_font_faces(mut fonts: FontDefinitions, font: egui::FontData, heavier: [Option<Arc<egui::FontData>>; 3]) -> FontDefinitions {
    fonts.font_data.insert(UI_FONT.to_owned(), Arc::new(with_half_leading(font)));
    for name in UI_FONT_WEIGHTS {
        fonts.font_data.remove(name);
    }
    let leads = std::iter::once(None).chain(heavier.into_iter().zip(UI_FONT_WEIGHTS).map(|(face, name)| face.map(|face| (name, face))));
    for (family, lead) in sans_families().into_iter().zip(leads) {
        let list = fonts.families.entry(family).or_default();
        list.retain(|entry| !is_ui_font_entry(entry));
        list.insert(0, UI_FONT.to_owned());
        if let Some((name, face)) = lead {
            fonts.font_data.insert(name.to_owned(), face);
            list.insert(0, name.to_owned());
        }
    }
    fonts
}

/// Most folder entries looked at for a chosen font file's sibling weights.
#[cfg(not(target_arch = "wasm32"))]
const MAX_SIBLING_ENTRIES: usize = 4096;

/// Weights tried, nearest first, for the medium, semibold and bold families.
#[cfg(not(target_arch = "wasm32"))]
const WEIGHT_PREFERENCES: [&[u16]; 3] = [&[500, 600, 700], &[600, 700, 500], &[700, 600, 800, 900, 500]];

/// The weight a font file's suffix names (`SemiBold` → 600), case-insensitively.
#[cfg(not(target_arch = "wasm32"))]
fn suffix_weight(suffix: &str) -> Option<u16> {
    let suffix: String = suffix.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect();
    Some(match suffix.as_str() {
        "thin" | "hairline" => 100,
        "extralight" | "ultralight" => 200,
        "light" => 300,
        "regular" | "normal" | "book" => 400,
        "medium" => 500,
        "semibold" | "demibold" => 600,
        "bold" => 700,
        "extrabold" | "ultrabold" => 800,
        "black" | "heavy" => 900,
        _ => return None,
    })
}

/// `Family-Weight.ttf` (or `.otf`) as its family stem and weight.
#[cfg(not(target_arch = "wasm32"))]
fn family_and_weight(path: &std::path::Path) -> Option<(String, u16)> {
    let extension = path.extension()?.to_str()?;
    if !(extension.eq_ignore_ascii_case("ttf") || extension.eq_ignore_ascii_case("otf")) {
        return None;
    }
    let (family, suffix) = path.file_stem()?.to_str()?.rsplit_once('-')?;
    Some((family.to_ascii_lowercase(), suffix_weight(suffix)?)).filter(|(family, _)| !family.is_empty())
}

/// For a chosen `Family-Weight` font file, the nearest heavier sibling file for the medium,
/// semibold and bold families; `None` keeps the chosen face. Never a lighter face.
#[cfg(not(target_arch = "wasm32"))]
fn heavier_faces(name: &str) -> [Option<Arc<egui::FontData>>; 3] {
    let mut faces = [None, None, None];
    let Some(chosen) = solidcraft_engine::sketch::font_file_path(name) else { return faces };
    let Some((family, weight)) = family_and_weight(&chosen) else { return faces };
    let dir = chosen.parent().filter(|dir| !dir.as_os_str().is_empty()).unwrap_or(std::path::Path::new("."));
    let Ok(entries) = std::fs::read_dir(dir) else { return faces };
    let mut paths: Vec<std::path::PathBuf> = entries.flatten().take(MAX_SIBLING_ENTRIES).map(|entry| entry.path()).collect();
    paths.sort();
    let mut siblings = std::collections::BTreeMap::new();
    for path in paths {
        if let Some((other, w)) = family_and_weight(&path)
            && other == family
            && w > weight
        {
            siblings.entry(w).or_insert(path);
        }
    }
    let mut loaded: std::collections::BTreeMap<u16, Option<Arc<egui::FontData>>> = std::collections::BTreeMap::new();
    for (face, preferences) in faces.iter_mut().zip(WEIGHT_PREFERENCES) {
        for &w in preferences.iter().filter(|w| **w >= weight).take_while(|w| **w > weight) {
            let Some(path) = siblings.get(&w) else { continue };
            if let Some(found) = loaded.entry(w).or_insert_with(|| path.to_str().and_then(ui_font).map(with_half_leading).map(Arc::new)) {
                *face = Some(found.clone());
                break;
            }
        }
    }
    faces
}

/// `font` with half of its line gap above the text and half below it, as CSS does
/// ("half-leading"). egui puts the whole gap below, so text centred in a button or a row sits high
/// when its first face has a large one: Hiragino Sans, the Japanese face on macOS, has half an em.
/// The gap moves into the ascent and the descent of this copy of the font, so the row height stays.
/// A face without a line gap (IBM Plex) is unchanged.
fn with_half_leading(mut font: egui::FontData) -> egui::FontData {
    // Where a table keeps its ascender, its descender and its line gap, one i16 after the other.
    const LINE_METRICS: [(&[u8; 4], usize); 2] = [(b"hhea", 4), (b"OS/2", 68)];
    let edits: Vec<(usize, [u8; 6])> = {
        let bytes = font.bytes();
        let Ok(face) = ttf_parser::RawFace::parse(bytes, font.index) else { return font };
        let split = |(tag, at): (&[u8; 4], usize)| {
            let record = face.table_records.into_iter().find(|record| record.tag == ttf_parser::Tag::from_bytes(tag))?;
            if usize::try_from(record.length).ok()? < at + 6 {
                return None;
            }
            let start = usize::try_from(record.offset).ok()?.checked_add(at)?;
            let &[a, b, c, d, e, f] = bytes.get(start..start.checked_add(6)?)? else { return None };
            let (ascender, descender, gap) = (i16::from_be_bytes([a, b]), i16::from_be_bytes([c, d]), i16::from_be_bytes([e, f]));
            if gap <= 0 {
                return None;
            }
            let above = gap / 2;
            let below = gap - above;
            let ascender = ascender.checked_add(above)?.to_be_bytes();
            // Some fonts give the descender without its minus sign.
            let descender = if descender > 0 { descender.checked_add(below)? } else { descender.checked_sub(below)? }.to_be_bytes();
            Some((start, [ascender[0], ascender[1], descender[0], descender[1], 0, 0]))
        };
        LINE_METRICS.into_iter().filter_map(split).collect()
    };
    if !edits.is_empty() {
        let mut bytes = font.bytes().to_vec();
        for (start, metrics) in edits {
            if let Some(place) = bytes.get_mut(start..start + metrics.len()) {
                place.copy_from_slice(&metrics);
            }
        }
        font.font = egui::FontData::from_owned(bytes).font;
    }
    font
}

/// `fonts` with `bytes` appended as the last fallback of every interface
/// family, after the Latin UI font. `None` when the bytes are not a font.
pub fn with_cjk_fallback(fonts: egui::FontDefinitions, bytes: Vec<u8>) -> Option<egui::FontDefinitions> {
    with_fallback(fonts, CJK_FALLBACK, bytes)
}

/// `fonts` with `bytes` appended under `name` as the last fallback of every interface
/// family. `None` when the bytes are not a font.
fn with_fallback(mut fonts: egui::FontDefinitions, name: &str, bytes: Vec<u8>) -> Option<egui::FontDefinitions> {
    ttf_parser::Face::parse(&bytes, 0).ok()?;
    fonts.font_data.insert(name.to_owned(), Arc::new(with_half_leading(egui::FontData::from_owned(bytes))));
    for family in all_families() {
        let list = fonts.families.entry(family).or_default();
        list.retain(|entry| entry != name);
        list.push(name.to_owned());
    }
    Some(fonts)
}

/// `fonts` with the Georgian fallback moved ahead of Hack in a Georgian interface. Hack (egui's
/// built-in last resort, see [`with_symbol_fallback`]) has Mkhedruli in a monospace design, so a
/// fallback after it would only ever draw the Asomtavruli and Mtavruli letters Hack lacks. Other
/// interfaces keep Hack first: the system Georgian face can be a broad one (Sylfaen, Segoe UI,
/// DejaVu Sans) that would otherwise take over every symbol Plex lacks. The monospace family keeps
/// Hack's own design.
#[cfg(not(target_arch = "wasm32"))]
fn georgian_before_symbols(mut fonts: egui::FontDefinitions, language: &str) -> egui::FontDefinitions {
    if language != "ka" {
        return fonts;
    }
    for family in sans_families() {
        let Some(list) = fonts.families.get_mut(&family) else { continue };
        if let Some(georgian) = list.iter().position(|name| name == GEORGIAN_FALLBACK)
            && let Some(hack) = list.iter().position(|name| name == SYMBOL_FALLBACK)
            && georgian > hack
        {
            let item = list.remove(georgian);
            list.insert(hack, item);
        }
    }
    fonts
}

/// Use one primary CJK face for mixed-script labels in every sans weight family.
/// An explicit interface font stays first; Plex and the other fallbacks remain available.
fn promote_font_to_front(fonts: &mut FontDefinitions, name: &str) {
    for family in sans_families() {
        if let Some(list) = fonts.families.get_mut(&family)
            && let Some(pos) = list.iter().position(|entry| entry == name)
        {
            let item = list.remove(pos);
            let first = list.iter().take_while(|entry| is_ui_font_entry(entry)).count();
            list.insert(first, item);
        }
    }
}

/// Swaps the Chinese and the Japanese fallback in each family where the wrong one comes first.
/// Whether any moved.
fn order_chinese_and_japanese(fonts: &mut FontDefinitions, chinese_first: bool) -> bool {
    let mut moved = false;
    for list in fonts.families.values_mut() {
        if let Some(chinese) = list.iter().position(|entry| entry == CHINESE_FALLBACK)
            && let Some(japanese) = list.iter().position(|entry| entry == CJK_FALLBACK)
            && (chinese < japanese) != chinese_first
        {
            list.swap(chinese, japanese);
            moved = true;
        }
    }
    moved
}

/// Which of the Japanese and the Chinese fallback leads in a UI of another language (#37066).
///
/// Both have many of the same characters, and egui picks a face per character: a Chinese name took
/// the characters the Japanese face has from it and the rest from the Chinese one, two designs in
/// one word. The text on screen decides instead, for the whole window.
#[derive(Default)]
pub(crate) struct CjkLead {
    /// The Japanese and the Chinese face `chinese_only` is about.
    faces: Option<[Arc<egui::FontData>; 2]>,
    /// The characters seen so far: whether the Chinese face has it and the Japanese one lacks it.
    chinese_only: HashMap<char, bool>,
}

impl CjkLead {
    /// Called when the window is drawn. Text with a character only the Chinese face has puts that
    /// face first, from the next frame. With none, text with kana puts the Japanese face back.
    /// Text with neither changes nothing, so scrolling a name out of sight does not either.
    /// A Chinese, Japanese or Korean UI keeps the order of its language.
    pub(crate) fn follow_painted_text(&mut self, ctx: &egui::Context, language: &str) {
        if needs_cjk_font(language) {
            return;
        }
        let (mut ideographs, mut kana) = (BTreeSet::new(), false);
        any_painted_text(ctx, &mut |text| {
            for c in text.chars().filter(|c| !c.is_ascii()) {
                kana |= is_kana(c);
                if is_ideograph(c) {
                    ideographs.insert(c);
                }
            }
            false
        });
        if ideographs.is_empty() && !kana {
            return;
        }
        let Some(mut fonts) = ctx.data(|d| d.get_temp::<FontDefinitions>(installed_fonts_id())) else { return };
        let (Some(japanese), Some(chinese)) = (fonts.font_data.get(CJK_FALLBACK), fonts.font_data.get(CHINESE_FALLBACK)) else { return };
        let chinese_text = self.any_chinese_only(&ideographs, japanese, chinese);
        if (chinese_text || kana) && order_chinese_and_japanese(&mut fonts, chinese_text) {
            install(ctx, fonts);
            ctx.request_repaint();
        }
    }

    fn any_chinese_only(&mut self, ideographs: &BTreeSet<char>, japanese: &Arc<egui::FontData>, chinese: &Arc<egui::FontData>) -> bool {
        if !self.faces.as_ref().is_some_and(|[j, c]| Arc::ptr_eq(j, japanese) && Arc::ptr_eq(c, chinese)) {
            self.faces = Some([japanese.clone(), chinese.clone()]);
            self.chinese_only.clear();
        }
        let has =
            |font: &egui::FontData, c| ttf_parser::Face::parse((*font.font).as_ref(), font.index).is_ok_and(|face| face.glyph_index(c).is_some());
        ideographs.iter().any(|&c| *self.chinese_only.entry(c).or_insert_with(|| has(chinese, c) && !has(japanese, c)))
    }
}

/// Whether the UI language needs the Simplified or Traditional Chinese web font (#8894).
pub fn needs_chinese_font(language: &str) -> bool {
    matches!(language, "zh" | "zh-TW")
}

/// Which on-demand web face a script UI language loads: `"zh"`, `"zh-TW"`, `"ja"`, `"ko"` or `"fa"`.
/// `None` when the language uses only the bundled Latin faces.
pub fn web_script_font_kind(language: &str) -> Option<&'static str> {
    match language {
        "zh" => Some("zh"),
        "zh-TW" => Some("zh-TW"),
        "ja" => Some("ja"),
        "ko" => Some("ko"),
        "fa" => Some("fa"),
        _ => None,
    }
}

/// Install the Arabic-script face fetched for the Persian web interface.
pub fn install_web_arabic_font(ctx: &egui::Context, bytes: Vec<u8>, language: &str) -> bool {
    let Ok(face) = ttf_parser::Face::parse(&bytes, 0) else { return false };
    if !"پچژگیک".chars().all(|c| face.glyph_index(c).is_some()) {
        return false;
    }
    let fonts = ctx.data(|d| d.get_temp::<FontDefinitions>(installed_fonts_id())).unwrap_or_else(look::definitions);
    let Some(mut fonts) = with_fallback(fonts, ARABIC_FALLBACK, bytes) else { return false };
    for family in all_families() {
        let Some(list) = fonts.families.get_mut(&family) else { continue };
        list.retain(|name| name != ARABIC_FALLBACK);
        let primary = list.iter().position(|name| [CJK_FALLBACK, CHINESE_FALLBACK, HANGUL_FALLBACK].contains(&name.as_str()));
        let at = primary.map_or(list.len(), |at| if needs_cjk_font(language) { at + 1 } else { at });
        list.insert(at, ARABIC_FALLBACK.to_owned());
    }
    install(ctx, fonts);
    true
}

/// Install the downloaded Japanese font with the CJK UI's shared mixed-script baseline.
pub fn install_cjk_font_for(ctx: &egui::Context, bytes: Vec<u8>, language: &str) -> bool {
    install_web_script_fonts(ctx, Some(bytes), None, None, language)
}

/// Install the web shell's on-demand Japanese, Chinese and/or Korean faces, ordered for
/// `language`. Returns false only when at least one byte blob was supplied and none of them
/// parsed as a font.
pub fn install_web_script_fonts(
    ctx: &egui::Context,
    cjk: Option<Vec<u8>>,
    chinese: Option<Vec<u8>>,
    korean: Option<Vec<u8>>,
    language: &str,
) -> bool {
    if cjk.is_none() && chinese.is_none() && korean.is_none() {
        setup_fonts_for(ctx, language, "");
        return true;
    }
    let mut fonts = ctx.data(|d| d.get_temp::<FontDefinitions>(installed_fonts_id())).unwrap_or_else(look::definitions);
    // Drop prior script faces so a language change can replace them without stacking duplicates.
    for name in [CJK_FALLBACK, CHINESE_FALLBACK, HANGUL_FALLBACK] {
        fonts.font_data.remove(name);
        for family in all_families() {
            if let Some(list) = fonts.families.get_mut(&family) {
                list.retain(|entry| entry != name);
            }
        }
    }
    let mut any = false;
    for (name, bytes) in [(CJK_FALLBACK, cjk), (CHINESE_FALLBACK, chinese), (HANGUL_FALLBACK, korean)] {
        let Some(bytes) = bytes else { continue };
        any = true;
        if let Some(next) = with_fallback(fonts.clone(), name, bytes) {
            fonts = next;
        }
    }
    if any
        && !fonts.font_data.contains_key(CJK_FALLBACK)
        && !fonts.font_data.contains_key(CHINESE_FALLBACK)
        && !fonts.font_data.contains_key(HANGUL_FALLBACK)
    {
        return false;
    }
    if needs_cjk_font(language)
        && let Some(primary) = fallback_order(language)
            .into_iter()
            .find(|name| [CJK_FALLBACK, CHINESE_FALLBACK, HANGUL_FALLBACK].contains(name) && fonts.font_data.contains_key(*name))
    {
        promote_font_to_front(&mut fonts, primary);
    }
    install(ctx, fonts);
    true
}

/// Lower-case file-name fragments that identify CJK fonts. Deliberately specific: generic
/// words such as "noto" or "gothic" also match Latin-only fonts (NotoSans-Regular, Century Gothic).
pub const CJK_FONT_KEYWORDS: &[&str] = &[
    "cjk",
    "notosansjp",
    "notoserifjp",
    "bizud",
    "biz-ud",
    "yugoth",
    "meiryo",
    "msgothic",
    "hiragino",
    "pingfang",
    "songti",
    "arial unicode",
    "ipag",
    "ipaexg",
    "takao",
    "vlgothic",
    "droidsansfallback",
];

/// Whether a font file name looks like a CJK font.
pub fn is_cjk_font_name(file_name: &str) -> bool {
    let name = file_name.to_ascii_lowercase();
    CJK_FONT_KEYWORDS.iter().any(|k| name.contains(k))
}

/// Lower-case file-name fragments that identify fonts covering simplified Chinese. Deliberately
/// separate from [`CJK_FONT_KEYWORDS`]: many Japanese fonts (Hiragino Gothic, Meiryo, Yu Gothic)
/// match those but lack simplified characters, so a Chinese fallback searches these instead.
pub const CHINESE_FONT_KEYWORDS: &[&str] = &[
    "pingfang",
    "hiragino sans gb",
    "stheiti",
    "songti",
    "arial unicode",
    "msyh",
    "yahei",
    "simhei",
    "simsun",
    "wqy",
    "wenquanyi",
    "notosanscjk",
    "notosanssc",
    "notoserifcjk",
    "notoserifsc",
    "droidsansfallback",
    "sourcehansans",
    "sourcehanserif",
    "siyuan",
];

/// Whether a font file name looks like a font covering simplified Chinese.
pub fn is_chinese_font_name(file_name: &str) -> bool {
    let name = file_name.to_ascii_lowercase();
    CHINESE_FONT_KEYWORDS.iter().any(|k| name.contains(k))
}

/// Whether a font file name looks like an Arabic fallback face.
pub fn is_arabic_font_name(file_name: &str) -> bool {
    let name = file_name.to_ascii_lowercase();
    ["arabic", "naskh", "kufi", "kacst", "amiri", "scheherazade"].iter().any(|k| name.contains(k))
}

/// Whether a font file name looks like a Hebrew fallback face.
pub fn is_hebrew_font_name(file_name: &str) -> bool {
    let name = file_name.to_ascii_lowercase();
    ["hebrew", "frank", "david", "miriam", "heebo", "rubik", "assistant"].iter().any(|k| name.contains(k))
}

/// Whether the first face in `bytes` draws `c`: some candidates (an older Arial, a trimmed
/// DejaVu) may lack the script they are listed for.
#[cfg(not(target_arch = "wasm32"))]
fn covers(bytes: &[u8], c: char) -> bool {
    ttf_parser::Face::parse(bytes, 0).is_ok_and(|face| face.glyph_index(c).is_some())
}

#[cfg(not(target_arch = "wasm32"))]
fn try_read_font(path: &std::path::Path) -> Option<Vec<u8>> {
    if let Ok(bytes) = std::fs::read(path)
        && ttf_parser::Face::parse(&bytes, 0).is_ok()
    {
        Some(bytes)
    } else {
        None
    }
}

/// Recursively search for matching font files up to a bounded depth, testing names with `matches`.
#[cfg(not(target_arch = "wasm32"))]
fn scan_dir_for_font(dir: &std::path::Path, depth_remaining: usize, matches: fn(&str) -> bool) -> Option<Vec<u8>> {
    scan_dir_for_font_where(dir, depth_remaining, matches, |_| true)
}

/// [`scan_dir_for_font`] that also skips a font whose bytes `accept` refuses.
#[cfg(not(target_arch = "wasm32"))]
fn scan_dir_for_font_where(dir: &std::path::Path, depth_remaining: usize, matches: fn(&str) -> bool, accept: fn(&[u8]) -> bool) -> Option<Vec<u8>> {
    if depth_remaining == 0 {
        return None;
    }
    let rd = std::fs::read_dir(dir).ok()?;
    let mut subdirs = Vec::new();

    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_file() {
            let name = p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
            let is_font = name.ends_with(".ttc") || name.ends_with(".ttf") || name.ends_with(".otf");
            if is_font
                && matches(&name)
                && let Some(bytes) = try_read_font(&p)
                && accept(&bytes)
            {
                return Some(bytes);
            }
        } else if p.is_dir() {
            subdirs.push(p);
        }
    }

    for sub in subdirs {
        if let Some(bytes) = scan_dir_for_font_where(&sub, depth_remaining.saturating_sub(1), matches, accept) {
            return Some(bytes);
        }
    }

    None
}

/// The first of `candidates`' known files that parses as a font.
#[cfg(not(target_arch = "wasm32"))]
fn first_candidate(candidates: fallback::Candidates) -> Option<Vec<u8>> {
    fallback::candidate_files(candidates).find_map(|path| try_read_font(std::path::Path::new(path)))
}

/// Find a CJK fallback font on the local system or in SOLIDCRAFT_FONT_DIRS / CRAFT_FONTS_DIR.
#[cfg(not(target_arch = "wasm32"))]
fn find_system_cjk_font() -> Option<Vec<u8>> {
    // 1. Check the font folders the user named.
    for dir in solidcraft_engine::sketch::font_override_dirs() {
        let names = ["BIZUDPGothic-Regular.ttf", "BIZ-UDGothicR.ttc", "NotoSansCJK-Regular.ttc", "NotoSansJP-Regular.ttf"];
        for name in names {
            if let Some(bytes) = try_read_font(&dir.join(name)) {
                return Some(bytes);
            }
        }
    }

    // 2. Check well-known candidate paths.
    if let Some(bytes) = first_candidate(fallback::JAPANESE) {
        return Some(bytes);
    }

    // 3. Platform-specific dynamic directory search.
    #[cfg(target_os = "windows")]
    {
        if let Ok(windir) = std::env::var("WINDIR").or_else(|_| std::env::var("SystemRoot")) {
            let fonts_dir = std::path::PathBuf::from(windir).join("Fonts");
            let names = fallback::candidate_files(fallback::JAPANESE).filter_map(|path| path.strip_prefix("C:\\Windows\\Fonts\\"));
            for name in names {
                if let Some(bytes) = try_read_font(&fonts_dir.join(name)) {
                    return Some(bytes);
                }
            }
        }
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            let user_fonts = std::path::PathBuf::from(local).join("Microsoft").join("Windows").join("Fonts");
            if let Some(bytes) = scan_dir_for_font(&user_fonts, 2, is_cjk_font_name) {
                return Some(bytes);
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        let mut dirs = vec![
            std::path::PathBuf::from("/System/Library/Fonts"),
            std::path::PathBuf::from("/System/Library/Fonts/Supplemental"),
            std::path::PathBuf::from("/Library/Fonts"),
        ];
        if let Ok(home) = std::env::var("HOME") {
            dirs.push(std::path::PathBuf::from(home).join("Library/Fonts"));
        }
        for d in &dirs {
            if let Some(bytes) = scan_dir_for_font(d, 2, is_cjk_font_name) {
                return Some(bytes);
            }
        }
    }

    #[cfg(target_os = "linux")]
    {
        let search_dirs = [
            std::path::PathBuf::from("/usr/share/fonts"),
            std::path::PathBuf::from("/usr/local/share/fonts"),
            std::path::PathBuf::from("/run/host/fonts"),
            std::path::PathBuf::from("/run/host/user-fonts"),
        ];
        for dir in &search_dirs {
            if let Some(bytes) = scan_dir_for_font(dir, 3, is_cjk_font_name) {
                return Some(bytes);
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            let user_fonts = std::path::PathBuf::from(home).join(".local/share/fonts");
            if let Some(bytes) = scan_dir_for_font(&user_fonts, 2, is_cjk_font_name) {
                return Some(bytes);
            }
        }
    }

    None
}

/// Configure font definitions with system CJK, Chinese, Hangul, Thai and Hebrew fallbacks where available,
/// ordered for the UI language (see [`fallback_order`]), after the interface font `ui_font`
/// when one is chosen (see [`ui_font`]).
#[cfg(not(target_arch = "wasm32"))]
pub fn setup_fonts_for(ctx: &egui::Context, language: &str, ui_font: &str) {
    install_fonts(ctx, language, ui_font, Some(system_fallbacks()));
}

/// The system fallback faces, searched for once and kept: reading them takes long on a system
/// with large CJK fonts, so the app starts that search on a thread and draws its first frame
/// with the bundled faces (see [`load_system_fonts_in_background`]).
#[cfg(not(target_arch = "wasm32"))]
struct SystemFonts {
    cjk: Option<Vec<u8>>,
    chinese: Option<Vec<u8>>,
    hangul: Option<Vec<u8>>,
    thai: Option<Vec<u8>>,
    hebrew: Option<Vec<u8>>,
    arabic: Option<Vec<u8>>,
    georgian: Option<Vec<u8>>,
    lao: Option<Vec<u8>>,
    devanagari: Option<Vec<u8>>,
}

#[cfg(not(target_arch = "wasm32"))]
static SYSTEM_FONTS: std::sync::OnceLock<SystemFonts> = std::sync::OnceLock::new();

#[cfg(not(target_arch = "wasm32"))]
fn system_fallbacks() -> &'static SystemFonts {
    SYSTEM_FONTS.get_or_init(|| {
        let cjk = find_system_cjk_font();
        let chinese = find_system_chinese_font().filter(|bytes| cjk.as_ref() != Some(bytes));
        let hangul = first_candidate(fallback::HANGUL).filter(|bytes| cjk.as_ref() != Some(bytes));
        let lao = lao_font();
        let thai = first_candidate(fallback::THAI);
        let hebrew = hebrew_font();
        let arabic = arabic_font();
        let georgian = fallback::candidate_files(fallback::GEORGIAN)
            .find_map(|path| try_read_font(std::path::Path::new(path)).filter(|bytes| covers(bytes, 'ა')));
        let devanagari = devanagari_font();
        SystemFonts { cjk, chinese, hangul, thai, hebrew, arabic, georgian, lao, devanagari }
    })
}

/// Whether the system fallback faces have been searched for.
#[cfg(not(target_arch = "wasm32"))]
pub fn system_fonts_ready() -> bool {
    SYSTEM_FONTS.get().is_some()
}

/// Draws a character none of the faces has with an installed font that has it (#20005), the
/// installed fonts listed on a thread of their own. Once per context.
#[cfg(not(target_arch = "wasm32"))]
pub fn add_system_font_fallback(ctx: &egui::Context) {
    system_fallback::install(ctx);
}

#[cfg(target_arch = "wasm32")]
pub fn add_system_font_fallback(_ctx: &egui::Context) {}

/// Search for the system fallback faces on a thread and repaint when they are found.
#[cfg(not(target_arch = "wasm32"))]
pub fn load_system_fonts_in_background(ctx: &egui::Context) {
    static STARTED: std::sync::Once = std::sync::Once::new();
    if SYSTEM_FONTS.get().is_some() {
        return;
    }
    let mut first = false;
    STARTED.call_once(|| first = true);
    if !first {
        return;
    }
    let ctx = ctx.clone();
    let spawned = std::thread::Builder::new().name("system-fonts".into()).spawn(move || {
        system_fallbacks();
        ctx.request_repaint();
    });
    // Without a thread the first frame waits for them, as it always did.
    if spawned.is_err() {
        system_fallbacks();
    }
}

/// [`setup_fonts_for`] with the system fallbacks that are there already, never waiting for the search.
#[cfg(not(target_arch = "wasm32"))]
pub fn setup_fonts_without_waiting(ctx: &egui::Context, language: &str, ui_font: &str) {
    install_fonts(ctx, language, ui_font, SYSTEM_FONTS.get());
}

#[cfg(not(target_arch = "wasm32"))]
fn install_fonts(ctx: &egui::Context, language: &str, ui_font: &str, system: Option<&SystemFonts>) {
    let (cjk, chinese, hangul, thai, hebrew, arabic, georgian, lao, devanagari) = match system {
        Some(f) => (
            f.cjk.clone(),
            f.chinese.clone(),
            f.hangul.clone(),
            f.thai.clone(),
            f.hebrew.clone(),
            f.arabic.clone(),
            f.georgian.clone(),
            f.lao.clone(),
            f.devanagari.clone(),
        ),
        None => (None, None, None, None, None, None, None, None, None),
    };
    let mut fonts = look::definitions();
    if let Some(font) = self::ui_font(ui_font) {
        fonts = with_ui_font_faces(fonts, font, heavier_faces(ui_font));
    }
    let order = fallback_order(language);
    for name in order {
        let bytes = match name {
            CJK_FALLBACK => cjk.clone(),
            CHINESE_FALLBACK => chinese.clone(),
            HANGUL_FALLBACK => hangul.clone(),
            THAI_FALLBACK => thai.clone(),
            HEBREW_FALLBACK => hebrew.clone(),
            ARABIC_FALLBACK => arabic.clone(),
            GEORGIAN_FALLBACK => georgian.clone(),
            LAO_FALLBACK => lao.clone(),
            _ => devanagari.clone(),
        };
        if let Some(bytes) = bytes
            && let Some(with_fallback) = with_fallback(fonts.clone(), name, bytes)
        {
            fonts = with_fallback;
        }
    }
    fonts = georgian_before_symbols(fonts, language);
    if needs_cjk_font(language) {
        // Select the first installed face in language order (a duplicate Chinese face may
        // already be installed as CJK_FALLBACK). Keep explicit interface choices ahead of it.
        if let Some(primary) = order.into_iter().find(|name| {
            ![THAI_FALLBACK, HEBREW_FALLBACK, ARABIC_FALLBACK, GEORGIAN_FALLBACK, LAO_FALLBACK, DEVANAGARI_FALLBACK].contains(name)
                && fonts.font_data.contains_key(*name)
        }) {
            promote_font_to_front(&mut fonts, primary);
        }
    }
    install(ctx, fonts);
}

/// Configure font definitions with system fallbacks for an English UI (all fallbacks are
/// installed whatever the language, so CJK text in a design still renders; only their order
/// follows the language, see [`setup_fonts_for`]).
#[cfg(not(target_arch = "wasm32"))]
pub fn setup_fonts(ctx: &egui::Context) {
    setup_fonts_for(ctx, "en", "");
}

/// Find a font covering simplified Chinese in the known candidate paths or by scanning the
/// system font directories for [`CHINESE_FONT_KEYWORDS`] names.
#[cfg(not(target_arch = "wasm32"))]
fn find_system_chinese_font() -> Option<Vec<u8>> {
    if let Some(bytes) = first_candidate(fallback::SIMPLIFIED_CHINESE) {
        return Some(bytes);
    }
    find_chinese_font_in(&system_font_dirs())
}

/// A character only fonts covering simplified Chinese draw: 设 (as in 设置, "settings"), boxed in
/// the report of #3376. Japanese fonts (Meiryo, Yu Gothic, BIZ UDPGothic, IPA) lack it.
#[cfg(not(target_arch = "wasm32"))]
const SIMPLIFIED_CHINESE_PROBE: char = '设';

/// Whether the font's first face draws simplified Chinese (see [`SIMPLIFIED_CHINESE_PROBE`]).
#[cfg(not(target_arch = "wasm32"))]
fn draws_simplified_chinese(bytes: &[u8]) -> bool {
    ttf_parser::Face::parse(bytes, 0).is_ok_and(|face| face.glyph_index(SIMPLIFIED_CHINESE_PROBE).is_some())
}

/// The system and per-user font folders searched when no candidate path has a script fallback,
/// on every desktop system (#3376, #12670: covers distro layouts like openSUSE, Flatpak, and per-user installs).
#[cfg(not(target_arch = "wasm32"))]
fn system_font_dirs() -> Vec<std::path::PathBuf> {
    let mut dirs = Vec::new();
    #[cfg(target_os = "windows")]
    {
        if let Ok(windir) = std::env::var("WINDIR").or_else(|_| std::env::var("SystemRoot")) {
            dirs.push(std::path::PathBuf::from(windir).join("Fonts"));
        }
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            dirs.push(std::path::PathBuf::from(local).join("Microsoft").join("Windows").join("Fonts"));
        }
    }
    #[cfg(target_os = "macos")]
    {
        for d in ["/System/Library/Fonts", "/System/Library/Fonts/Supplemental", "/Library/Fonts"] {
            dirs.push(std::path::PathBuf::from(d));
        }
        if let Ok(home) = std::env::var("HOME") {
            dirs.push(std::path::PathBuf::from(home).join("Library/Fonts"));
        }
    }
    #[cfg(target_os = "linux")]
    {
        dirs.push(std::path::PathBuf::from("/usr/share/fonts"));
        dirs.push(std::path::PathBuf::from("/usr/local/share/fonts"));
        dirs.push(std::path::PathBuf::from("/run/host/fonts"));
        dirs.push(std::path::PathBuf::from("/run/host/user-fonts"));
        if let Ok(home) = std::env::var("HOME") {
            dirs.push(std::path::PathBuf::from(&home).join(".local/share/fonts"));
            dirs.push(std::path::PathBuf::from(home).join(".fonts"));
        }
    }
    dirs
}

/// The first font in `dirs` (searched three folders deep, which reaches
/// `/usr/share/fonts/truetype/wqy/`) with a Chinese font's name that draws simplified Chinese.
/// The drawing check keeps out a Japanese-only file whose name matches, such as a
/// `SourceHanSansJP` subset, and Windows' SimSun extension fonts.
#[cfg(not(target_arch = "wasm32"))]
fn find_chinese_font_in(dirs: &[std::path::PathBuf]) -> Option<Vec<u8>> {
    dirs.iter().find_map(|dir| scan_dir_for_font_where(dir, 3, is_chinese_font_name, draws_simplified_chinese))
}

/// The first font in `dirs` (searched three folders deep) with an Arabic font's name that draws Arabic.
#[cfg(not(target_arch = "wasm32"))]
fn find_arabic_font_in(dirs: &[std::path::PathBuf]) -> Option<Vec<u8>> {
    dirs.iter().find_map(|dir| scan_dir_for_font_where(dir, 3, is_arabic_font_name, draws_arabic))
}

#[cfg(not(target_arch = "wasm32"))]
fn draws_arabic(bytes: &[u8]) -> bool {
    covers(bytes, 'ب')
}

/// The first Arabic font in `CRAFT_FONTS_DIR`, `SOLIDCRAFT_FONT_DIRS`, the fixed candidate paths,
/// or a scan of [`system_font_dirs`] that draws Arabic (#12670).
#[cfg(not(target_arch = "wasm32"))]
fn arabic_font() -> Option<Vec<u8>> {
    let pack = std::env::var_os("CRAFT_FONTS_DIR").into_iter().flat_map(|dir| {
        let base = std::path::PathBuf::from(dir);
        [base.join("NotoSansArabic-Regular.ttf"), base.join("NotoSansArabic[wdth,wght].ttf")]
    });
    pack.chain(fallback::candidate_files(fallback::ARABIC).map(std::path::PathBuf::from))
        .find_map(|path| try_read_font(&path).filter(|bytes| draws_arabic(bytes)))
        .or_else(|| find_arabic_font_in(&solidcraft_engine::sketch::font_override_dirs()))
        .or_else(|| find_arabic_font_in(&system_font_dirs()))
}

/// The first font in `dirs` (searched three folders deep) with a Hebrew font's name that draws Hebrew.
#[cfg(not(target_arch = "wasm32"))]
fn find_hebrew_font_in(dirs: &[std::path::PathBuf]) -> Option<Vec<u8>> {
    dirs.iter().find_map(|dir| scan_dir_for_font_where(dir, 3, is_hebrew_font_name, draws_hebrew))
}

#[cfg(not(target_arch = "wasm32"))]
fn draws_hebrew(bytes: &[u8]) -> bool {
    covers(bytes, 'א')
}

/// The first Hebrew font in `CRAFT_FONTS_DIR`, `SOLIDCRAFT_FONT_DIRS`, the fixed candidate paths,
/// or a scan of [`system_font_dirs`] that draws Hebrew (#12670).
#[cfg(not(target_arch = "wasm32"))]
fn hebrew_font() -> Option<Vec<u8>> {
    let pack = std::env::var_os("CRAFT_FONTS_DIR").into_iter().flat_map(|dir| {
        let base = std::path::PathBuf::from(dir);
        [base.join("NotoSansHebrew-Regular.ttf"), base.join("NotoSansHebrew[wdth,wght].ttf")]
    });
    pack.chain(fallback::candidate_files(fallback::HEBREW).map(std::path::PathBuf::from))
        .find_map(|path| try_read_font(&path).filter(|bytes| draws_hebrew(bytes)))
        .or_else(|| find_hebrew_font_in(&solidcraft_engine::sketch::font_override_dirs()))
        .or_else(|| find_hebrew_font_in(&system_font_dirs()))
}

/// The first Lao font in `CRAFT_FONTS_DIR`, Windows per-user fonts, or the candidate
/// paths that draws Lao (`Noto Sans Lao` ahead of system Lao faces).
#[cfg(not(target_arch = "wasm32"))]
fn lao_font() -> Option<Vec<u8>> {
    let pack = std::env::var_os("CRAFT_FONTS_DIR").map(|dir| std::path::PathBuf::from(dir).join("NotoSansLao-Regular.ttf"));
    let user_win = std::env::var_os("LOCALAPPDATA").into_iter().flat_map(|dir| {
        let base = std::path::PathBuf::from(dir).join("Microsoft").join("Windows").join("Fonts");
        [
            base.join("NotoSansLao-Regular.ttf"),
            base.join("NotoSansLaoUI-Regular.ttf"),
            base.join("NotoSansLao[wdth,wght].ttf"),
            base.join("NotoSansLao-VariableFont_wdth,wght.ttf"),
        ]
    });
    pack.into_iter()
        .chain(user_win)
        .chain(fallback::candidate_files(fallback::LAO).map(std::path::PathBuf::from))
        .find_map(|path| try_read_font(&path).filter(|bytes| covers(bytes, 'ກ')))
}

/// Whether a font file name looks like a Devanagari fallback face.
#[cfg(not(target_arch = "wasm32"))]
fn is_devanagari_font_name(file_name: &str) -> bool {
    let name = file_name.to_ascii_lowercase();
    ["devanagari", "nirmala", "mangal", "kohinoor", "lohit", "kokila", "aparajita"].iter().any(|k| name.contains(k))
}

#[cfg(not(target_arch = "wasm32"))]
fn draws_devanagari(bytes: &[u8]) -> bool {
    covers(bytes, 'अ') && covers(bytes, 'क') && covers(bytes, '्')
}

#[cfg(not(target_arch = "wasm32"))]
fn find_devanagari_font_in(dirs: &[std::path::PathBuf]) -> Option<Vec<u8>> {
    dirs.iter().find_map(|dir| scan_dir_for_font_where(dir, 3, is_devanagari_font_name, draws_devanagari))
}

/// The first Devanagari font in `CRAFT_FONTS_DIR`, `SOLIDCRAFT_FONT_DIRS`, Windows per-user fonts,
/// the candidate paths, or a scan of [`system_font_dirs`] that draws Devanagari.
#[cfg(not(target_arch = "wasm32"))]
fn devanagari_font() -> Option<Vec<u8>> {
    let pack = std::env::var_os("CRAFT_FONTS_DIR").into_iter().flat_map(|dir| {
        let base = std::path::PathBuf::from(dir);
        [base.join("NotoSansDevanagari-Regular.ttf"), base.join("NotoSansDevanagari[wdth,wght].ttf"), base.join("NotoSansDevanagari[wght].ttf")]
    });
    let user_win = std::env::var_os("LOCALAPPDATA").into_iter().flat_map(|dir| {
        let base = std::path::PathBuf::from(dir).join("Microsoft").join("Windows").join("Fonts");
        [base.join("NotoSansDevanagari-Regular.ttf"), base.join("NotoSansDevanagari[wdth,wght].ttf"), base.join("NotoSansDevanagari[wght].ttf")]
    });
    pack.chain(user_win)
        .chain(fallback::candidate_files(fallback::DEVANAGARI).map(std::path::PathBuf::from))
        .find_map(|path| try_read_font(&path).filter(|bytes| draws_devanagari(bytes)))
        .or_else(|| find_devanagari_font_in(&solidcraft_engine::sketch::font_override_dirs()))
        .or_else(|| find_devanagari_font_in(&system_font_dirs()))
}

/// Web installs the bundled faces synchronously; Japanese and Chinese are fetched by the shell
/// on demand. Preserve those downloaded faces when preferences change later in the session.
#[cfg(target_arch = "wasm32")]
pub fn load_system_fonts_in_background(_ctx: &egui::Context) {}

#[cfg(target_arch = "wasm32")]
pub fn system_fonts_ready() -> bool {
    true
}

#[cfg(target_arch = "wasm32")]
pub fn setup_fonts_without_waiting(ctx: &egui::Context, language: &str, ui_font: &str) {
    setup_fonts_for(ctx, language, ui_font);
}

#[cfg(target_arch = "wasm32")]
pub fn setup_fonts_for(ctx: &egui::Context, language: &str, ui_font: &str) {
    let previous = ctx.data(|d| d.get_temp::<FontDefinitions>(installed_fonts_id()));
    let mut fonts = web_font_definitions(ui_font, previous);
    if needs_cjk_font(language)
        && let Some(primary) = fallback_order(language)
            .into_iter()
            .find(|name| [CJK_FALLBACK, CHINESE_FALLBACK, HANGUL_FALLBACK].contains(name) && fonts.font_data.contains_key(*name))
    {
        promote_font_to_front(&mut fonts, primary);
    }
    install(ctx, fonts);
}

#[cfg(any(test, target_arch = "wasm32"))]
fn web_font_definitions(ui_font: &str, previous: Option<FontDefinitions>) -> FontDefinitions {
    let mut fonts = look::definitions();
    if let Some(font) = self::ui_font(ui_font) {
        fonts = with_ui_font(fonts, font);
    }
    if let Some(prev) = previous {
        for name in [ARABIC_FALLBACK, CJK_FALLBACK, CHINESE_FALLBACK, HANGUL_FALLBACK] {
            if let Some(data) = prev.font_data.get(name).cloned() {
                fonts.font_data.insert(name.to_owned(), data);
                for family in all_families() {
                    fonts.families.entry(family).or_default().push(name.to_owned());
                }
            }
        }
    }
    with_symbol_fallback(fonts)
}

/// Web starts with the bundled faces and symbol fallback; script fonts load on demand.
#[cfg(target_arch = "wasm32")]
pub fn setup_fonts(ctx: &egui::Context) {
    setup_fonts_for(ctx, "en", "");
}

/// A context with the production bundled faces, for isolated widget tests.
#[cfg(test)]
pub(crate) fn test_context() -> egui::Context {
    crate::test_support::host_data();
    let ctx = egui::Context::default();
    setup_bundled_fonts(&ctx);
    ctx
}

/// The characters of `text` that a family has in none of its faces that are always loaded: there
/// they show as an empty box where the system has no font for them, as in the browser version.
/// Read from the font data, since `Fonts::has_glyph` misses a glyph in the face that also gives the
/// replacement glyph.
#[cfg(test)]
pub(crate) fn missing_from_bundled_faces(text: &str) -> BTreeSet<char> {
    let fonts = test_context().data(|d| d.get_temp::<FontDefinitions>(installed_fonts_id())).unwrap();
    let drawn = |family: &FontFamily, c: char| {
        fonts.families[family].iter().any(|name| {
            let data = &fonts.font_data[name];
            ttf_parser::Face::parse(data.bytes(), data.index).unwrap().glyph_index(c).is_some()
        })
    };
    let characters: BTreeSet<char> = text.chars().filter(|c| !c.is_control()).collect();
    characters.into_iter().filter(|c| !all_families().all(|family| drawn(&family, *c))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui_kit::type_face::{RichTextExt as _, SYMBOL_FALLBACK, bold, medium, semibold};
    use egui::{FontId, RichText};

    #[cfg(target_os = "linux")]
    #[test]
    fn chinese_font_folders_include_flatpak_host_fonts() {
        for dir in ["/run/host/fonts", "/run/host/user-fonts"] {
            assert!(system_font_dirs().contains(&std::path::PathBuf::from(dir)), "missing {dir}");
        }
    }

    /// The system faces are searched for on a thread; installing fonts before they are found does
    /// not wait for the search and still gives the bundled faces.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn system_fonts_load_in_the_background_and_installing_does_not_wait() {
        let ctx = egui::Context::default();
        setup_fonts_without_waiting(&ctx, "en", "");
        assert!(ctx.data(|d| d.get_temp::<FontDefinitions>(installed_fonts_id())).is_some());
        load_system_fonts_in_background(&ctx);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while !system_fonts_ready() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(system_fonts_ready());
    }

    /// Whether a face of the Proportional family has `c`. Checked in the font data:
    /// `Fonts::has_glyph` misses a glyph in the face that also gives the replacement glyph.
    fn proportional_draws(fonts: &egui::FontDefinitions, c: char) -> bool {
        fonts.families[&egui::FontFamily::Proportional]
            .iter()
            .filter_map(|name| fonts.font_data.get(name))
            .any(|data| ttf_parser::Face::parse(data.bytes(), data.index).unwrap().glyph_index(c).is_some())
    }

    #[test]
    fn the_bundled_interface_draws_diameters_in_every_weight_and_monospace() {
        let ctx = egui::Context::default();
        setup_bundled_fonts(&ctx);
        let fonts = ctx.data(|d| d.get_temp::<FontDefinitions>(installed_fonts_id())).unwrap();
        for family in all_families() {
            let face = |c| {
                fonts.families[&family].iter().find(|name| {
                    let data = &fonts.font_data[*name];
                    ttf_parser::Face::parse(data.bytes(), data.index).unwrap().glyph_index(c).is_some()
                })
            };
            assert_eq!(face('⌀').map(String::as_str), Some("drawing-symbols"), "{family:?}");
            assert_eq!(face('Ø'), fonts.families[&family].first(), "{family:?}");
        }
    }

    /// Every character of an English message is in a face that is always loaded (#40335). The signs
    /// of the Command and the Option key are left out: macOS has them in a system font, and egui's
    /// emoji faces, which only some builds of these tests have, draw one of the two.
    #[test]
    fn the_bundled_faces_have_every_character_of_the_english_catalog() {
        const MAC_KEYS: [char; 2] = ['⌘', '⌥'];
        let english: std::collections::BTreeMap<String, String> =
            serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/locales/en.json"))).unwrap();
        let mut missing = missing_from_bundled_faces(&english.values().map(String::as_str).collect::<String>());
        missing.retain(|c| !MAC_KEYS.contains(c));
        let shown: Vec<(&str, char)> =
            english.iter().flat_map(|(id, text)| missing.iter().filter(|c| text.contains(**c)).map(|c| (id.as_str(), *c))).collect();
        assert!(shown.is_empty(), "{shown:?}");
        let mac: Vec<&str> = english.iter().filter(|(_, text)| text.contains(MAC_KEYS)).map(|(id, _)| id.as_str()).collect();
        assert_eq!(mac, ["prefs.trackpad_zoom_modifier.alt", "prefs.trackpad_zoom_modifier.cmd", "⌘Enter continues on GitHub."]);
        assert_eq!(
            missing_from_bundled_faces("ⓘ −×±°…·≤≥≠⌀π⁰¹²³⁴⁵⁶⁷⁸⁹⁻"),
            BTreeSet::from(['ⓘ']),
            "only the faces loaded on demand have the circled i"
        );
    }

    /// The symbols the built-in Latin faces lack draw through the built-in Hack (#2955), which
    /// comes last and once, after the system fallbacks, and goes in with the desktop's fonts.
    #[test]
    fn symbols_fall_back_to_the_built_in_hack() {
        let fonts = with_symbol_fallback(look::definitions());
        for family in sans_families() {
            let list = &fonts.families[&family];
            assert_eq!(list.last().map(String::as_str), Some(SYMBOL_FALLBACK));
            assert_eq!(list.iter().filter(|name| *name == SYMBOL_FALLBACK).count(), 1);
        }
        for c in "▲▼↑↓→⁻".chars() {
            assert!(proportional_draws(&fonts, c), "{c:?} (U+{:04X}) has a face", c as u32);
        }
        let mut with_cjk = egui::FontDefinitions::default();
        with_cjk.families.entry(egui::FontFamily::Proportional).or_default().push(CJK_FALLBACK.to_owned());
        let fonts = with_symbol_fallback(with_symbol_fallback(with_cjk));
        let list = &fonts.families[&egui::FontFamily::Proportional];
        assert_eq!(list.last().map(String::as_str), Some(SYMBOL_FALLBACK), "{list:?}");
        assert_eq!(list.iter().filter(|name| *name == SYMBOL_FALLBACK).count(), 1, "{list:?}");
        assert_ne!(list.first().map(String::as_str), Some(SYMBOL_FALLBACK), "{list:?}");
        let ctx = egui::Context::default();
        setup_fonts_for(&ctx, "en", "");
        ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
        let installed = ctx.fonts(|f| f.definitions().families[&egui::FontFamily::Proportional].clone());
        assert_eq!(installed.last().map(String::as_str), Some(SYMBOL_FALLBACK), "{installed:?}");
    }

    #[test]
    fn the_interface_font_comes_first_and_keeps_the_fallbacks() {
        // #1290: the chosen font leads the Proportional family; the default face stays after it.
        assert!(ui_font("").is_none());
        assert!(ui_font("No Such Font 1290").is_none());
        let font = ui_font(solidcraft_engine::sketch::DEFAULT_FONT_FAMILY).expect("the built-in sketch font reads");
        let defaults = look::definitions();
        let fonts = with_ui_font(defaults.clone(), font.clone());
        let again = with_ui_font(fonts, font);
        for family in sans_families() {
            let list = &again.families[&family];
            assert_eq!(list[0], UI_FONT);
            assert_eq!(&list[1..], defaults.families[&family]);
            assert_eq!(list.iter().filter(|n| *n == UI_FONT).count(), 1);
        }
        assert_eq!(again.families[&FontFamily::Monospace], defaults.families[&FontFamily::Monospace]);
    }

    /// The bundled fonts the sibling-weight tests copy, by the name each test gives it.
    fn bundled_faces() -> [(&'static str, Vec<u8>); 3] {
        let read = |path: &str| std::fs::read(format!("{}/../../{path}", env!("CARGO_MANIFEST_DIR"))).unwrap();
        [
            ("light", read("crates/sketch/assets/fonts/liberation-sans/LiberationSans-Regular.ttf")),
            ("medium", read("crates/look/fonts/ibm-plex-mono/IBMPlexMono-Regular.ttf")),
            ("bold", read("crates/look/fonts/ibm-plex-sans/IBMPlexSans-Variable.ttf")),
        ]
    }

    /// Which of `faces` leads each installed sans family, regular to bold.
    #[cfg(not(target_arch = "wasm32"))]
    fn leading_faces<'a>(ui_font: &str, faces: &[(&'a str, Vec<u8>)]) -> [&'a str; 4] {
        let ctx = egui::Context::default();
        setup_fonts_without_waiting(&ctx, "en", ui_font);
        let fonts = ctx.data(|d| d.get_temp::<FontDefinitions>(installed_fonts_id())).unwrap();
        sans_families().map(|family| {
            let lead = fonts.font_data[&fonts.families[&family][0]].bytes();
            // As installed: a face with a line gap (Liberation Sans) has it split on the way in.
            let installed = |bytes: &Vec<u8>| with_half_leading(egui::FontData::from_owned(bytes.clone()));
            faces.iter().find(|(_, bytes)| installed(bytes).bytes() == lead).map_or("other", |(name, _)| *name)
        })
    }

    /// A light font file chosen for the interface drew bold labels light too: the heavier
    /// weight files beside it now lead the medium, semibold and bold families.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_chosen_font_file_takes_its_heavier_weights_from_its_siblings() {
        let faces = bundled_faces();
        let [(_, light), (_, medium), (_, bold)] = &faces;
        let folder = FontFolder::new("sibling-weights");
        let file = |name: &str| folder.0.join(name).to_string_lossy().into_owned();
        let chosen = file("Foo-Extralight.ttf");
        std::fs::write(&chosen, light).unwrap();
        assert_eq!(leading_faces(&chosen, &faces), ["light"; 4], "no siblings: the chosen face everywhere");

        std::fs::write(file("Foo-Medium.ttf"), medium).unwrap();
        std::fs::write(file("Foo-Thin.ttf"), bold).unwrap();
        std::fs::write(file("Foo-MediumItalic.ttf"), bold).unwrap();
        std::fs::write(file("Bar-Bold.ttf"), bold).unwrap();
        std::fs::write(file("Foo-Black.ttf"), b"not a font").unwrap();
        assert_eq!(leading_faces(&chosen, &faces), ["light", "medium", "medium", "medium"], "bold falls back to Medium");
        assert_eq!(leading_faces(&file("Foo-Medium.ttf"), &faces), ["medium"; 4], "never a lighter face");

        std::fs::write(file("foo-DEMIBOLD.otf"), bold).unwrap();
        assert_eq!(leading_faces(&chosen, &faces), ["light", "medium", "bold", "bold"]);

        let fonts = with_ui_font_faces(look::definitions(), egui::FontData::from_owned(light.clone()), heavier_faces(&chosen));
        let fonts = with_ui_font(fonts, egui::FontData::from_owned(light.clone()));
        for family in sans_families() {
            assert_eq!(fonts.families[&family][0], UI_FONT, "a plain choice drops the siblings");
            assert_eq!(fonts.families[&family].iter().filter(|name| is_ui_font_entry(name)).count(), 1);
        }
        assert!(UI_FONT_WEIGHTS.iter().all(|name| !fonts.font_data.contains_key(*name)));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_font_family_name_keeps_one_face_for_every_weight() {
        let family = solidcraft_engine::sketch::DEFAULT_FONT_FAMILY;
        assert!(heavier_faces(family).iter().all(Option::is_none));
        assert_eq!(leading_faces(family, &bundled_faces()), ["light"; 4], "Liberation Sans, as the built-in family");
        for (suffix, weight) in [
            ("SemiBold", Some(600)),
            ("Semi Bold", Some(600)),
            ("DemiBold", Some(600)),
            ("extrabold", Some(800)),
            ("Heavy", Some(900)),
            ("Italic", None),
        ] {
            assert_eq!(suffix_weight(suffix), weight, "{suffix}");
        }
    }

    #[test]
    fn semibold_has_distinct_metrics_and_rich_text_preserves_size_and_colour() {
        let h = crate::scenario::Harness::new();
        let ink = solidcraft_theme::Tokens::get().accent;
        let (regular, heavier) = h.ctx.fonts_mut(|f| {
            let regular = f.layout_no_wrap("Chamfer Revolve New Sketch".into(), FontId::proportional(16.0), ink);
            let heavier = f.layout_no_wrap("Chamfer Revolve New Sketch".into(), semibold(16.0), ink);
            (regular.size().x, heavier.size().x)
        });
        assert!(heavier > regular + 0.1, "real semibold metrics differ: {regular} -> {heavier}");
        let mut output = h.ctx.run_ui(egui::RawInput::default(), |ui| {
            for (text, expected) in [
                (RichText::new("Medium").color(ink).size(16.0).medium(), medium(16.0)),
                (RichText::new("Semibold").color(ink).size(16.0).semibold(), semibold(16.0)),
                (RichText::new("Bold").color(ink).size(16.0).bold_face(), bold(16.0)),
            ] {
                let galley = egui::WidgetText::from(text).into_galley(ui, None, f32::INFINITY, egui::TextStyle::Body);
                assert_eq!(galley.job.sections[0].format.font_id, expected);
                assert_eq!(galley.job.sections[0].format.color, ink);
            }
        });
        output.textures_delta.clear();
    }

    #[test]
    fn web_download_and_preference_changes_compose_without_losing_plex_or_japanese() {
        let ctx = test_context();
        let chosen = solidcraft_engine::sketch::DEFAULT_FONT_FAMILY;
        install(&ctx, web_font_definitions(chosen, None));
        // Both installations happen before the first frame, like a fast cached web fetch.
        assert!(install_cjk_font_for(
            &ctx,
            include_bytes!(concat!(env!("OUT_DIR"), "/package-inputs/assets/fonts/biz-udp-gothic/BIZUDPGothic-Regular.ttf")).to_vec(),
            "ja",
        ));
        let installed = ctx.data(|d| d.get_temp::<FontDefinitions>(installed_fonts_id())).unwrap();
        for family in sans_families() {
            assert_eq!(installed.families[&family][0], UI_FONT);
            assert_eq!(installed.families[&family].get(1).map(String::as_str), Some(CJK_FALLBACK));
        }
        let reset = web_font_definitions("", Some(installed));
        for ((name, _), family) in look::WEIGHTS.into_iter().zip(sans_families()) {
            assert_eq!(reset.families[&family][0], name);
            let list = &reset.families[&family];
            assert_eq!(list.get(list.len() - 2).map(String::as_str), Some(CJK_FALLBACK));
            assert_eq!(list.last().map(String::as_str), Some(SYMBOL_FALLBACK));
        }
        install(&ctx, reset);
        let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
        output.textures_delta.clear();
        assert!(ctx.fonts_mut(|f| f.has_glyphs(&semibold(14.0), "日本語テスト")));
    }

    #[test]
    fn japanese_and_chinese_fallbacks_cover_semibold_text() {
        let japanese = include_bytes!(concat!(env!("OUT_DIR"), "/package-inputs/assets/fonts/biz-udp-gothic/BIZUDPGothic-Regular.ttf"));
        let chinese = find_system_chinese_font();
        for language in ["ja", "zh"] {
            let mut fonts = look::definitions();
            for name in fallback_order(language) {
                let bytes = match name {
                    CJK_FALLBACK => Some(japanese.to_vec()),
                    CHINESE_FALLBACK => chinese.clone(),
                    _ => None,
                };
                if let Some(bytes) = bytes {
                    fonts = with_fallback(fonts, name, bytes).unwrap();
                }
            }
            let ctx = test_context();
            install(&ctx, fonts);
            let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
            output.textures_delta.clear();
            assert!(ctx.fonts_mut(|f| f.has_glyphs(&semibold(14.0), "日本語テスト")));
            if chinese.is_some() {
                assert!(ctx.fonts_mut(|f| f.has_glyphs(&semibold(14.0), "简体中文")));
            }
        }
    }

    fn latin_font_bytes() -> Vec<u8> {
        let defaults = look::definitions();
        let name = &defaults.families[&egui::FontFamily::Proportional][0];
        defaults.font_data[name].bytes().to_vec()
    }

    #[test]
    fn default_ui_language_follows_the_system() {
        // A first start follows the system (#10138); English, the fallback it lands on when
        // nothing matches, needs no CJK face.
        assert_eq!(crate::prefs::Prefs::default().language, solidcraft_ui_text::SYSTEM);
        assert!(!needs_cjk_font("en"));
    }

    #[test]
    fn cjk_font_is_a_fallback_after_the_latin_ui_font() {
        let defaults = look::definitions();
        let fonts = with_cjk_fallback(defaults.clone(), latin_font_bytes()).unwrap();
        for family in all_families() {
            let list = &fonts.families[&family];
            assert_eq!(list.first(), defaults.families[&family].first(), "the Latin UI font stays first");
            assert_eq!(list.last().map(String::as_str), Some(CJK_FALLBACK), "CJK is the last fallback");
        }
        assert!(with_cjk_fallback(defaults, b"not a font".to_vec()).is_none());
    }

    /// `font` with the line metrics of Hiragino Sans W3, the Japanese face on macOS, in the tables
    /// they can come from: ascender 0.88, descender -0.12 and line gap `gap`, in ems.
    fn with_hiragino_metrics(font: &[u8], gap: f32) -> Vec<u8> {
        let mut font = font.to_vec();
        let raw = ttf_parser::RawFace::parse(&font, 0).unwrap();
        let em = f32::from(ttf_parser::Face::parse(&font, 0).unwrap().units_per_em());
        let at = |tag: &[u8; 4], field: usize| {
            raw.table_records.into_iter().find(|r| r.tag == ttf_parser::Tag::from_bytes(tag)).map(|r| r.offset as usize + field).unwrap()
        };
        for start in [at(b"hhea", 4), at(b"OS/2", 68)] {
            for (i, value) in [0.88, -0.12, gap].into_iter().enumerate() {
                font[start + 2 * i..start + 2 * i + 2].copy_from_slice(&((value * em).round() as i16).to_be_bytes());
            }
        }
        font
    }

    /// The row height and the baseline of `text` at 14 points in the sans family.
    fn row_height_and_baseline(fonts: egui::FontDefinitions, text: &str) -> (f32, f32) {
        let ctx = egui::Context::default();
        ctx.set_fonts(fonts);
        let _ = ctx.run_ui(egui::RawInput::default(), |_| {});
        let galley = ctx.fonts_mut(|f| f.layout_no_wrap(text.to_owned(), egui::FontId::proportional(14.0), egui::Color32::WHITE));
        (galley.size().y, galley.rows[0].glyphs[0].pos.y)
    }

    /// Half of a face's line gap goes above its text and half below, so a Japanese label drawn with
    /// Hiragino Sans (line gap half an em) is centred in its button. With all of it below, it sat a
    /// quarter of an em high.
    #[test]
    fn a_leading_face_with_a_line_gap_keeps_its_text_in_the_middle_of_the_row() {
        let japanese = |gap: f32, half_leading: bool| {
            let bytes = with_hiragino_metrics(look::PLEX_SANS, gap);
            let mut fonts = with_cjk_fallback(look::definitions(), bytes.clone()).unwrap();
            if !half_leading {
                fonts.font_data.insert(CJK_FALLBACK.to_owned(), Arc::new(egui::FontData::from_owned(bytes)));
            }
            promote_font_to_front(&mut fonts, CJK_FALLBACK);
            row_height_and_baseline(fonts, "a")
        };
        let (height, baseline) = japanese(0.0, true);
        let (as_is_height, as_is_baseline) = japanese(0.5, false);
        let (gap_height, gap_baseline) = japanese(0.5, true);
        assert!((as_is_height - height - 7.0).abs() <= 0.1, "half an em at 14 points: {height} -> {as_is_height}");
        assert!((as_is_baseline - baseline).abs() <= 0.1, "egui puts the whole gap below: {baseline} -> {as_is_baseline}");
        assert!((gap_height - as_is_height).abs() <= 0.1, "the row keeps its height: {as_is_height} -> {gap_height}");
        // Glyphs are placed on whole pixels, so 3.5 points is 3 or 4.
        assert!((gap_baseline - baseline - 3.5).abs() <= 0.6, "half the gap is above the text: {baseline} -> {gap_baseline}");
    }

    /// Japanese words in an English interface stay on the Latin baseline, whatever the line gap of
    /// the face that draws them.
    #[test]
    fn a_fallback_face_with_a_line_gap_stays_on_the_first_faces_baseline() {
        let fallback = |gap: f32| {
            let mut fonts = with_cjk_fallback(look::definitions(), with_hiragino_metrics(look::PLEX_SANS, gap)).unwrap();
            // The first face is egui's icons, which have no "a", so the face with the gap draws it.
            fonts.families.insert(egui::FontFamily::Proportional, vec!["egui-icons".to_owned(), CJK_FALLBACK.to_owned()]);
            row_height_and_baseline(fonts, "a")
        };
        assert_eq!(fallback(0.5), fallback(0.0));
    }

    /// A face without a line gap, and bytes that are no font, pass through untouched.
    #[test]
    fn half_leading_leaves_a_face_without_a_line_gap_alone() {
        let plain = with_hiragino_metrics(look::PLEX_SANS, 0.0);
        assert_eq!(with_half_leading(egui::FontData::from_owned(plain.clone())).bytes(), plain.as_slice());
        assert_eq!(with_half_leading(egui::FontData::from_static(look::PLEX_SANS)).bytes(), look::PLEX_SANS);
        assert_eq!(with_half_leading(egui::FontData::from_static(b"not a font")).bytes(), b"not a font");
        let gap = with_half_leading(egui::FontData::from_owned(with_hiragino_metrics(look::PLEX_SANS, 0.5)));
        assert_eq!(with_half_leading(gap.clone()).bytes(), gap.bytes(), "a second pass changes nothing");
    }

    #[test]
    fn a_chinese_ui_puts_the_chinese_face_before_the_japanese_one() {
        assert_eq!(
            fallback_order("zh"),
            [
                CHINESE_FALLBACK,
                CJK_FALLBACK,
                HANGUL_FALLBACK,
                THAI_FALLBACK,
                HEBREW_FALLBACK,
                ARABIC_FALLBACK,
                GEORGIAN_FALLBACK,
                LAO_FALLBACK,
                DEVANAGARI_FALLBACK,
            ]
        );
        assert_eq!(fallback_order("zh-TW"), fallback_order("zh"));
        assert_eq!(
            fallback_order("ko"),
            [
                HANGUL_FALLBACK,
                CJK_FALLBACK,
                CHINESE_FALLBACK,
                THAI_FALLBACK,
                HEBREW_FALLBACK,
                ARABIC_FALLBACK,
                GEORGIAN_FALLBACK,
                LAO_FALLBACK,
                DEVANAGARI_FALLBACK,
            ]
        );
        assert_eq!(fallback_order("ar")[0], ARABIC_FALLBACK);
        assert_eq!(fallback_order("lo")[0], LAO_FALLBACK);
        assert_eq!(fallback_order("hi")[0], DEVANAGARI_FALLBACK);
        for lang in ["en", "ja", "de", "he"] {
            assert_eq!(
                fallback_order(lang),
                [
                    CJK_FALLBACK,
                    CHINESE_FALLBACK,
                    HANGUL_FALLBACK,
                    THAI_FALLBACK,
                    HEBREW_FALLBACK,
                    ARABIC_FALLBACK,
                    GEORGIAN_FALLBACK,
                    LAO_FALLBACK,
                    DEVANAGARI_FALLBACK,
                ],
                "{lang} keeps the Japanese font first"
            );
        }
        let defaults = look::definitions();
        let mut fonts = defaults.clone();
        for name in fallback_order("zh") {
            fonts = with_fallback(fonts, name, latin_font_bytes()).unwrap();
        }
        for family in all_families() {
            let list = &fonts.families[&family];
            assert_eq!(list.first(), defaults.families[&family].first(), "the Latin UI font stays first");
            assert_eq!(
                &list[list.len() - 9..],
                [
                    CHINESE_FALLBACK,
                    CJK_FALLBACK,
                    HANGUL_FALLBACK,
                    THAI_FALLBACK,
                    HEBREW_FALLBACK,
                    ARABIC_FALLBACK,
                    GEORGIAN_FALLBACK,
                    LAO_FALLBACK,
                    DEVANAGARI_FALLBACK,
                ]
            );
        }
    }

    /// Thai typed into the agent chat drew as empty boxes (#1902): every Thai candidate this
    /// machine has must parse and cover Thai, and the fonts set up must then draw it.
    #[test]
    fn a_thai_fallback_draws_thai() {
        let found: Vec<Vec<u8>> = fallback::candidate_files(fallback::THAI).filter_map(|path| try_read_font(std::path::Path::new(path))).collect();
        for bytes in &found {
            let face = ttf_parser::Face::parse(bytes, 0).unwrap();
            for c in "สวัสดี".chars() {
                assert!(face.glyph_index(c).is_some(), "{c:?} is in the Thai font");
            }
        }
        let thai = |fonts: egui::FontDefinitions| {
            let ctx = egui::Context::default();
            ctx.set_fonts(fonts);
            ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
            ctx.fonts_mut(|f| f.has_glyphs(&egui::FontId::proportional(14.0), "สวัสดี"))
        };
        assert!(!thai(egui::FontDefinitions::default()), "the built-in faces have no Thai");
        let Some(bytes) = found.into_iter().next() else { return };
        assert!(thai(with_fallback(egui::FontDefinitions::default(), THAI_FALLBACK, bytes).unwrap()), "Thai draws with the fallback");
    }

    /// The search reads each script's own list: what it found for Thai draws Thai, and what it found
    /// for Hangul draws Hangul. A machine without one finds none, which says nothing.
    #[test]
    fn the_system_search_finds_each_script_in_its_own_list() {
        let has = |bytes: &Vec<u8>, text: &str| {
            let face = ttf_parser::Face::parse(bytes, 0).unwrap();
            text.chars().all(|c| face.glyph_index(c).is_some())
        };
        let found = system_fallbacks();
        assert!(found.thai.as_ref().is_none_or(|bytes| has(bytes, "สวัสดี")));
        assert!(found.hangul.as_ref().is_none_or(|bytes| has(bytes, "안녕")));
        // One collection serving both is kept once, as the Japanese fallback.
        assert!(found.hangul.is_none() || found.hangul != found.cjk, "the Hangul fallback repeats the Japanese one");
    }

    /// The Hebrew interface (#3457): every Hebrew candidate this machine has that passes the
    /// coverage check draws Hebrew, and the fonts set up must then draw it.
    #[test]
    fn a_hebrew_fallback_draws_hebrew() {
        let found: Vec<Vec<u8>> = fallback::candidate_files(fallback::HEBREW)
            .filter_map(|path| try_read_font(std::path::Path::new(path)))
            .filter(|bytes| covers(bytes, 'א'))
            .collect();
        for bytes in &found {
            let face = ttf_parser::Face::parse(bytes, 0).unwrap();
            for c in "שלום עולם".chars().filter(|c| !c.is_whitespace()) {
                assert!(face.glyph_index(c).is_some(), "{c:?} is in the Hebrew font");
            }
        }
        let hebrew = |fonts: egui::FontDefinitions| {
            let ctx = egui::Context::default();
            ctx.set_fonts(fonts);
            ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
            ctx.fonts_mut(|f| f.has_glyphs(&egui::FontId::proportional(14.0), "שלום"))
        };
        assert!(!hebrew(look::definitions()), "the bundled faces have no Hebrew");
        let Some(bytes) = found.into_iter().next() else { return };
        assert!(hebrew(with_fallback(look::definitions(), HEBREW_FALLBACK, bytes).unwrap()), "Hebrew draws with the fallback");
    }

    /// Georgian: every Georgian candidate this machine has that passes the coverage check draws
    /// Mkhedruli, and the fonts set up must then draw it.
    #[test]
    fn a_georgian_fallback_draws_georgian() {
        let found: Vec<Vec<u8>> = fallback::candidate_files(fallback::GEORGIAN)
            .filter_map(|path| try_read_font(std::path::Path::new(path)))
            .filter(|bytes| covers(bytes, 'ა'))
            .collect();
        for bytes in &found {
            let face = ttf_parser::Face::parse(bytes, 0).unwrap();
            for c in "გამარჯობა მსოფლიო".chars().filter(|c| !c.is_whitespace()) {
                assert!(face.glyph_index(c).is_some(), "{c:?} is in the Georgian font");
            }
        }
        let georgian = |fonts: egui::FontDefinitions| {
            let ctx = egui::Context::default();
            ctx.set_fonts(fonts);
            ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
            ctx.fonts_mut(|f| f.has_glyphs(&egui::FontId::proportional(14.0), "გამარჯობა"))
        };
        // Hack draws Mkhedruli too, so the system face must come before it to be the one used.
        let Some(bytes) = found.into_iter().next() else { return };
        let installed = with_fallback(look::definitions(), GEORGIAN_FALLBACK, bytes).unwrap();
        let at = |fonts: &egui::FontDefinitions, family: &egui::FontFamily, name: &str| {
            fonts.families[family].iter().position(|entry| entry == name).unwrap()
        };
        // Any other interface keeps Hack ahead of it, so symbols Plex lacks still come from Hack.
        let english = georgian_before_symbols(installed.clone(), "en");
        for family in sans_families() {
            assert!(at(&english, &family, SYMBOL_FALLBACK) < at(&english, &family, GEORGIAN_FALLBACK), "an English interface keeps Hack's place");
        }
        let fonts = georgian_before_symbols(installed, "ka");
        for family in sans_families() {
            assert!(at(&fonts, &family, GEORGIAN_FALLBACK) < at(&fonts, &family, SYMBOL_FALLBACK), "the Georgian face comes before Hack");
        }
        assert!(georgian(fonts), "Georgian draws with the fallback");
    }

    /// Devanagari: every Devanagari candidate this machine has that passes the coverage check
    /// draws Hindi, and egui shapes conjuncts and matras through `harfrust` rather than drawing
    /// unshaped codepoints.
    #[test]
    fn a_devanagari_fallback_draws_and_shapes_hindi() {
        let found: Vec<Vec<u8>> = fallback::candidate_files(fallback::DEVANAGARI)
            .filter_map(|path| try_read_font(std::path::Path::new(path)))
            .filter(|bytes| draws_devanagari(bytes))
            .collect();
        for bytes in &found {
            let face = ttf_parser::Face::parse(bytes, 0).unwrap();
            for c in "हिन्दी नमस्ते".chars().filter(|c| !c.is_whitespace()) {
                assert!(face.glyph_index(c).is_some(), "{c:?} is in the Devanagari font");
            }
        }
        let ctx_without = egui::Context::default();
        ctx_without.set_fonts(look::definitions());
        ctx_without.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
        assert!(!ctx_without.fonts_mut(|f| f.has_glyphs(&egui::FontId::proportional(14.0), "हिन्दी")), "the bundled faces have no Devanagari");

        let Some(bytes) = found.into_iter().next().or_else(devanagari_font) else { return };
        let ctx = egui::Context::default();
        ctx.set_fonts(with_symbol_fallback(with_fallback(look::definitions(), DEVANAGARI_FALLBACK, bytes).unwrap()));
        ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
        assert!(ctx.fonts_mut(|f| f.has_glyphs(&egui::FontId::proportional(14.0), "हिन्दी नमस्ते")), "Hindi draws with the fallback");

        for sample in ["नमस्ते", "क्षि", "हिन्दी"] {
            let galley = ctx.fonts_mut(|f| f.layout_no_wrap(sample.to_owned(), egui::FontId::proportional(14.0), egui::Color32::WHITE));
            let advancing_count: usize = galley.rows.iter().flat_map(|r| r.row.glyphs.iter()).filter(|g| g.advance_width > 0.0).count();
            let isolated_width: f32 = sample
                .chars()
                .map(|c| ctx.fonts_mut(|f| f.layout_no_wrap(c.to_string(), egui::FontId::proportional(14.0), egui::Color32::WHITE)).size().x)
                .sum();
            assert!(
                advancing_count < sample.chars().count() || galley.size().x < isolated_width,
                "expected harfrust conjunct/matra shaping for {sample:?} (advancing {advancing_count}/{}, width {} < {isolated_width})",
                sample.chars().count(),
                galley.size().x
            );
        }
    }

    /// What a Hebrew interface shows depends on egui's own shaping as much as on `solidcraft_ui_text::bidi::visual`:
    /// lay messages out with a real Hebrew font and read the glyphs left to right, as they land on
    /// screen. They must come out in the order the line has on screen (#3457).
    #[test]
    fn hebrew_messages_land_on_screen_in_display_order() {
        let Some(bytes) =
            fallback::candidate_files(fallback::HEBREW).filter_map(|path| try_read_font(std::path::Path::new(path))).find(|bytes| covers(bytes, 'א'))
        else {
            return;
        };
        let ctx = egui::Context::default();
        ctx.set_fonts(with_symbol_fallback(with_fallback(look::definitions(), HEBREW_FALLBACK, bytes).unwrap()));
        ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
        let on_screen = |text: &str| {
            let galley = ctx.fonts_mut(|f| f.layout_no_wrap(text.to_owned(), egui::FontId::proportional(14.0), egui::Color32::WHITE));
            let mut glyphs: Vec<(f32, char)> =
                galley.rows.iter().flat_map(|row| row.row.glyphs.iter()).filter(|g| g.advance_width > 0.0).map(|g| (g.pos.x, g.chr)).collect();
            glyphs.sort_by(|a, b| a.0.total_cmp(&b.0));
            glyphs.into_iter().map(|(_, c)| c).collect::<String>()
        };
        for text in ["עץ התכן", "שמירה בשם", "יחידות: mm", "ייצוא STEP", "פרמטרים (5)", "עומק 20.5 mm", "לשמור את השינויים ב־Bracket?"]
        {
            assert_eq!(on_screen(&solidcraft_ui_text::bidi::visual(text)), solidcraft_ui_text::bidi::screen_order(text), "{text}");
        }
        let he = solidcraft_ui_text::Locale::for_language("he");
        for id in ["ui.preferences", "ui.new_design", "ui.feature_history", "ui.needs_design"] {
            let logical = he.text(id).to_owned();
            assert_eq!(
                on_screen(&logical).chars().filter(|c| !c.is_whitespace()).count(),
                logical.chars().filter(|c| !c.is_whitespace()).count(),
                "{id}"
            );
        }
    }

    /// The Arabic interface: lay messages out with a real Arabic font and read the glyphs left to
    /// right, as they land on screen. The words come out in display order and each word is shaped
    /// whole (joined forms, so fewer visible glyphs is fine, but never a stray letter order).
    #[test]
    fn arabic_messages_land_on_screen_in_display_order() {
        let Some(bytes) = arabic_font() else { return };
        let ctx = egui::Context::default();
        ctx.set_fonts(with_symbol_fallback(with_fallback(egui::FontDefinitions::default(), ARABIC_FALLBACK, bytes).unwrap()));
        ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
        // Each space-separated word as the set of its characters (the shaper orders and joins a
        // word's glyphs, and a glyph's character comes from its cluster), placed by its leftmost
        // glyph, left to right.
        let words_left_to_right = |drawn: &str| {
            let galley = ctx.fonts_mut(|f| f.layout_no_wrap(drawn.to_owned(), egui::FontId::proportional(14.0), egui::Color32::WHITE));
            let mut words: Vec<(f32, Vec<char>)> = vec![(f32::MAX, Vec::new())];
            for glyph in galley.rows.iter().flat_map(|row| row.row.glyphs.iter()) {
                if glyph.chr == ' ' {
                    words.push((f32::MAX, Vec::new()));
                } else if let Some((x, word)) = words.last_mut() {
                    *x = x.min(glyph.pos.x);
                    word.push(glyph.chr);
                }
            }
            words.retain(|(_, word)| !word.is_empty());
            words.sort_by(|a, b| a.0.total_cmp(&b.0));
            words.into_iter().map(|(_, word)| char_set(word)).collect::<Vec<_>>()
        };
        fn char_set(mut chars: Vec<char>) -> Vec<char> {
            chars.sort_unstable();
            chars.dedup();
            chars
        }
        // Read right to left, the screen shows the sentence's words in reading order.
        for text in ["حفظ باسم", "تحليل خطوط المعامِل", "إعادة تعيين الكل", "تصدير STEP"] {
            let mut read = words_left_to_right(&solidcraft_ui_text::bidi::visual(text));
            read.reverse();
            let expected: Vec<Vec<char>> = text.split(' ').map(|word| char_set(word.chars().collect())).collect();
            assert_eq!(read, expected, "{text}");
        }
    }

    #[test]
    fn persian_web_font_draws_persian_letters_and_survives_preferences_changes() {
        let bytes = include_bytes!(concat!(env!("OUT_DIR"), "/package-inputs/assets/fonts/noto-sans-arabic/NotoSansArabic-Regular.ttf")).to_vec();
        let face = ttf_parser::Face::parse(&bytes, 0).unwrap();
        for c in "پچژگیک".chars() {
            assert!(face.glyph_index(c).is_some(), "Persian letter {c}");
        }
        let ctx = test_context();
        assert!(!install_web_arabic_font(&ctx, vec![0, 1, 2], "fa"));
        assert!(install_web_arabic_font(&ctx, bytes, "fa"));
        assert_eq!(web_script_font_kind("fa"), Some("fa"));
        assert_eq!(fallback_order("fa")[0], ARABIC_FALLBACK);
        let installed = ctx.data(|d| d.get_temp::<FontDefinitions>(installed_fonts_id())).unwrap();
        let preserved = web_font_definitions("", Some(installed));
        assert!(preserved.font_data.contains_key(ARABIC_FALLBACK));
        ctx.set_fonts(preserved);
        ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
        for sample in ["پچژگ", "طراحی جدید", "ذخیره می شود", "ذخیره می\u{200c}شود", "عمق 20.5 mm"] {
            let shown = solidcraft_ui_text::bidi::visual(sample);
            let galley = ctx.fonts_mut(|f| f.layout_no_wrap(shown.into_owned(), semibold(14.0), egui::Color32::WHITE));
            assert!(!galley.rows.is_empty(), "{sample}");
            assert!(galley.size().x > 0.0, "{sample}");
            assert!(ctx.fonts_mut(|f| f.has_glyphs(&semibold(14.0), sample)), "{sample}");
        }
        let joined = ctx.fonts_mut(|f| f.layout_no_wrap("پژوهش".to_owned(), semibold(14.0), egui::Color32::WHITE)).size().x;
        let separate: f32 =
            "پژوهش".chars().map(|c| ctx.fonts_mut(|f| f.layout_no_wrap(c.to_string(), semibold(14.0), egui::Color32::WHITE)).size().x).sum();
        assert!(joined < separate, "connected Persian letters use shaped forms");
    }

    #[test]
    fn cached_persian_font_keeps_the_active_cjk_face_first() {
        let ctx = test_context();
        let arabic = include_bytes!(concat!(env!("OUT_DIR"), "/package-inputs/assets/fonts/noto-sans-arabic/NotoSansArabic-Regular.ttf")).to_vec();
        let script = japanese_font_bytes();
        assert!(install_web_arabic_font(&ctx, arabic.clone(), "fa"));
        for (language, primary) in [("ja", CJK_FALLBACK), ("zh", CHINESE_FALLBACK), ("zh-TW", CHINESE_FALLBACK), ("ko", HANGUL_FALLBACK)] {
            assert!(install_web_script_fonts(&ctx, Some(script.clone()), Some(script.clone()), Some(script.clone()), language));
            assert!(install_web_arabic_font(&ctx, arabic.clone(), language));
            let fonts = ctx.data(|d| d.get_temp::<FontDefinitions>(installed_fonts_id())).unwrap();
            for family in sans_families() {
                let list = &fonts.families[&family];
                let cjk = list.iter().position(|name| name == primary).unwrap();
                let persian = list.iter().position(|name| name == ARABIC_FALLBACK).unwrap();
                assert!(cjk < persian, "{language}: the active script face keeps priority");
                assert_eq!(list.iter().filter(|name| name.as_str() == ARABIC_FALLBACK).count(), 1);
            }
            assert!(proportional_draws(&fonts, 'پ'), "Persian remains available as a fallback");
        }
    }

    #[test]
    fn cjk_ui_promotes_primary_cjk_font_to_front_for_consistent_baseline() {
        let defaults = look::definitions();
        let mut fonts = with_cjk_fallback(defaults.clone(), latin_font_bytes()).unwrap();
        promote_font_to_front(&mut fonts, CJK_FALLBACK);
        for family in sans_families() {
            let list = &fonts.families[&family];
            assert_eq!(list.first().map(String::as_str), Some(CJK_FALLBACK));
            assert!(list.contains(&defaults.families[&family][0]), "the bundled weight remains available");
        }
        assert_eq!(fonts.families[&FontFamily::Monospace][0], "plex-mono");
        let chosen = egui::FontData::from_static(look::PLEX_SANS);
        let mut fonts = with_ui_font(fonts, chosen);
        promote_font_to_front(&mut fonts, CJK_FALLBACK);
        for family in sans_families() {
            assert_eq!(fonts.families[&family][0], UI_FONT);
            assert_eq!(fonts.families[&family][1], CJK_FALLBACK);
        }
    }

    /// A Ukrainian UI drew Cyrillic wide and loose: the bundled CJK face (BIZ UDPGothic) sets every
    /// Cyrillic glyph in a full em, so it may only draw a non-CJK UI's text when nothing else has
    /// the glyph. A CJK UI still leads with it, so its digits share the CJK baseline.
    #[test]
    fn a_non_cjk_ui_keeps_the_cjk_face_as_a_fallback() {
        let installed = |language: &str| {
            let ctx = egui::Context::default();
            assert!(install_cjk_font_for(&ctx, latin_font_bytes(), language), "{language}: the font installs");
            ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
            ctx.fonts(|f| f.definitions().families[&egui::FontFamily::Proportional].clone())
        };
        let latin = look::definitions().families[&egui::FontFamily::Proportional][0].clone();
        for language in ["uk", "en", "de"] {
            let list = installed(language);
            assert_eq!(list.first(), Some(&latin), "{language} keeps the Latin face first: {list:?}");
            assert_eq!(list.last().map(String::as_str), Some(SYMBOL_FALLBACK), "{language} ends with the symbol fallback: {list:?}");
            assert!(list.iter().position(|name| name == CJK_FALLBACK).is_some_and(|at| at > 0), "{language} keeps CJK behind Latin: {list:?}");
        }
        for language in ["ja", "zh", "ko"] {
            let list = installed(language);
            assert_eq!(list.first().map(String::as_str), Some(CJK_FALLBACK), "{language} leads with the CJK face: {list:?}");
        }
    }

    #[test]
    fn hangul_font_falls_back_after_the_cjk_font() {
        let defaults = look::definitions();
        let cjk = with_cjk_fallback(defaults.clone(), latin_font_bytes()).unwrap();
        let fonts = with_fallback(cjk, HANGUL_FALLBACK, latin_font_bytes()).unwrap();
        for family in all_families() {
            let list = &fonts.families[&family];
            assert_eq!(list.first(), defaults.families[&family].first(), "the Latin UI font stays first");
            assert_eq!(&list[list.len() - 2..], [CJK_FALLBACK, HANGUL_FALLBACK], "Hangul follows the CJK fallback");
        }
    }

    #[test]
    fn directory_scan_matches_cjk_fonts_only() {
        for cjk in [
            "NotoSansCJK-Regular.ttc",
            "NotoSansJP-Regular.ttf",
            "BIZUDPGothic-Regular.ttf",
            "YuGothM.ttc",
            "meiryo.ttc",
            "msgothic.ttc",
            "Hiragino Sans W3.ttc",
            "ipag.ttf",
            "TakaoPGothic.ttf",
            "DroidSansFallbackFull.ttf",
        ] {
            assert!(is_cjk_font_name(cjk), "{cjk} is a CJK font");
        }
        for latin in ["NotoSans-Regular.ttf", "NotoSerif-Bold.ttf", "NotoMono-Regular.ttf", "GOTHIC.TTF", "DejaVuSans.ttf", "DroidSans.ttf"] {
            assert!(!is_cjk_font_name(latin), "{latin} is not a CJK font");
        }
    }

    #[test]
    fn chinese_font_names_match_the_files_distributions_install() {
        // #3376: Source Han Sans ships as SourceHanSans*.ttc/otf, which "sourcehanss" never matched.
        for chinese in [
            "msyh.ttc",
            "simsun.ttc",
            "wqy-microhei.ttc",
            "wqy-zenhei.ttc",
            "NotoSansCJK-Regular.ttc",
            "NotoSansCJK-VF.ttc",
            "NotoSansSC-Regular.otf",
            "NotoSerifCJK-Regular.ttc",
            "SourceHanSans.ttc",
            "SourceHanSansSC-Regular.otf",
            "SourceHanSerifSC-Regular.otf",
            "DroidSansFallbackFull.ttf",
        ] {
            assert!(is_chinese_font_name(chinese), "{chinese} is a Chinese font");
        }
        for other in ["meiryo.ttc", "YuGothM.ttc", "msgothic.ttc", "NotoSansJP-Regular.ttf", "BIZUDPGothic-Regular.ttf", "ipag.ttf", "DejaVuSans.ttf"]
        {
            assert!(!is_chinese_font_name(other), "{other} is not a Chinese font");
        }
    }

    /// A temporary font folder, removed when dropped.
    struct FontFolder(std::path::PathBuf);

    impl FontFolder {
        fn new(name: &str) -> FontFolder {
            let dir = std::env::temp_dir().join(format!("solidcraft-ui-font-tests-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            FontFolder(dir)
        }
    }

    impl Drop for FontFolder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn japanese_font_bytes() -> Vec<u8> {
        std::fs::read(concat!(env!("OUT_DIR"), "/package-inputs/assets/fonts/biz-udp-gothic/BIZUDPGothic-Regular.ttf")).unwrap()
    }

    #[test]
    fn a_japanese_font_does_not_count_as_the_chinese_fallback() {
        // #3376: characters Japanese shares with Chinese drew, simplified-only ones were boxes.
        let japanese = japanese_font_bytes();
        let face = ttf_parser::Face::parse(&japanese, 0).unwrap();
        for shared in "文件原点".chars() {
            assert!(face.glyph_index(shared).is_some(), "BIZ UDPGothic draws {shared}");
        }
        assert!(face.glyph_index(SIMPLIFIED_CHINESE_PROBE).is_none(), "BIZ UDPGothic lacks simplified 设");
        assert!(!draws_simplified_chinese(&japanese));
        assert!(!draws_simplified_chinese(&latin_font_bytes()));
        assert!(!draws_simplified_chinese(b"not a font"));
    }

    #[test]
    fn the_chinese_font_search_scans_font_folders_and_checks_what_the_font_draws() {
        // #3376: a Chinese font in a font folder but at none of the fixed paths, such as
        // /usr/share/fonts/truetype/wqy/wqy-microhei.ttc, is found by the folder scan, three
        // folders deep, on every desktop system.
        let folder = FontFolder::new("chinese-scan");
        let wqy = folder.0.join("truetype").join("wqy");
        std::fs::create_dir_all(&wqy).unwrap();
        std::fs::write(folder.0.join("notes.txt"), "not a font").unwrap();
        std::fs::write(wqy.join("wqy-broken.ttc"), "not a font either").unwrap();
        // The Japanese font under a Chinese font's name: the scan reaches it…
        let japanese = japanese_font_bytes();
        std::fs::write(wqy.join("wqy-microhei.ttc"), &japanese).unwrap();
        assert_eq!(scan_dir_for_font_where(&folder.0, 3, is_chinese_font_name, |_| true), Some(japanese.clone()));
        assert_eq!(scan_dir_for_font_where(&folder.0, 2, is_chinese_font_name, |_| true), None, "three folders deep, no deeper");
        // …but it doesn't draw simplified Chinese, so it isn't taken as the Chinese fallback.
        assert_eq!(find_chinese_font_in(std::slice::from_ref(&folder.0)), None);
        assert_eq!(find_chinese_font_in(&[folder.0.join("missing")]), None);
    }

    #[test]
    fn arabic_and_hebrew_folder_scans_check_names_and_glyph_coverage() {
        for name in ["NotoSansArabic-Regular.ttf", "NotoNaskhArabic-Regular.ttf", "KacstOne.ttf"] {
            assert!(is_arabic_font_name(name), "{name} should match Arabic keywords");
        }
        assert!(!is_arabic_font_name("DejaVuSans.ttf"));
        for name in ["NotoSansHebrew-Regular.ttf", "NotoSansHebrew[wdth,wght].ttf", "FrankRuhlLibre.ttf"] {
            assert!(is_hebrew_font_name(name), "{name} should match Hebrew keywords");
        }
        assert!(!is_hebrew_font_name("BIZUDPGothic-Regular.ttf"));

        // Non-covering font bytes under an Arabic/Hebrew filename must be rejected even when found.
        let folder = FontFolder::new("bidi-scan");
        let truetype = folder.0.join("truetype").join("noto");
        std::fs::create_dir_all(&truetype).unwrap();
        let non_bidi = japanese_font_bytes();
        std::fs::write(truetype.join("NotoSansArabic-Regular.ttf"), &non_bidi).unwrap();
        std::fs::write(truetype.join("NotoSansHebrew-Regular.ttf"), &non_bidi).unwrap();
        assert_eq!(scan_dir_for_font_where(&folder.0, 3, is_arabic_font_name, |_| true), Some(non_bidi.clone()));
        assert_eq!(find_arabic_font_in(std::slice::from_ref(&folder.0)), None);
        assert_eq!(scan_dir_for_font_where(&folder.0, 3, is_hebrew_font_name, |_| true), Some(non_bidi));
        assert_eq!(find_hebrew_font_in(std::slice::from_ref(&folder.0)), None);
        assert_eq!(find_arabic_font_in(&[folder.0.join("missing")]), None);
        assert_eq!(find_hebrew_font_in(&[folder.0.join("missing")]), None);
    }

    #[test]
    fn web_chinese_subset_draws_simplified_settings() {
        let bytes = include_bytes!(concat!(env!("OUT_DIR"), "/package-inputs/assets/fonts/craft-ui-sc/CraftUI-SC.otf")).to_vec();
        let ctx = test_context();
        assert!(install_web_script_fonts(&ctx, None, Some(bytes), None, "zh"));
        let installed = ctx.data(|d| d.get_temp::<FontDefinitions>(installed_fonts_id())).unwrap();
        for family in sans_families() {
            assert_eq!(installed.families[&family].first().map(String::as_str), Some(CHINESE_FALLBACK));
        }
        let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
        output.textures_delta.clear();
        assert!(ctx.fonts_mut(|f| f.has_glyphs(&semibold(14.0), "设置")));
    }

    /// The web shell fetches the Chinese face for a Chinese UI, the Japanese one for Japanese and
    /// the Korean one for Korean (#8894, #15208).
    #[test]
    fn the_web_shell_fetches_the_face_each_cjk_language_needs() {
        assert_eq!(web_script_font_kind("zh"), Some("zh"));
        assert_eq!(web_script_font_kind("zh-TW"), Some("zh-TW"));
        assert_eq!(web_script_font_kind("ja"), Some("ja"));
        assert_eq!(web_script_font_kind("ko"), Some("ko"));
        assert!(needs_chinese_font("zh"));
        assert!(!needs_chinese_font("ja"));
    }

    /// The Korean web face leads the sans families for a Korean UI and draws Hangul (#15208).
    #[test]
    fn web_korean_subset_draws_hangul_settings() {
        let bytes = include_bytes!(concat!(env!("OUT_DIR"), "/package-inputs/assets/fonts/craft-ui-kr/CraftUI-KR.otf")).to_vec();
        let ctx = test_context();
        assert!(install_web_script_fonts(&ctx, None, None, Some(bytes), "ko"));
        let installed = ctx.data(|d| d.get_temp::<FontDefinitions>(installed_fonts_id())).unwrap();
        for family in sans_families() {
            assert_eq!(installed.families[&family].first().map(String::as_str), Some(HANGUL_FALLBACK));
        }
        let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
        output.textures_delta.clear();
        assert!(ctx.fonts_mut(|f| f.has_glyphs(&semibold(14.0), "설정")));
    }

    /// Whether a character is Hangul: the conjoining and compatibility jamo, their extensions and
    /// the syllable block.
    fn is_hangul(c: char) -> bool {
        matches!(u32::from(c),
            0x1100..=0x11FF // Hangul jamo
            | 0x3130..=0x318F // Hangul compatibility jamo
            | 0xA960..=0xA97F // Hangul jamo extended-A
            | 0xAC00..=0xD7A3 // Hangul syllables
            | 0xD7B0..=0xD7FF // Hangul jamo extended-B
        )
    }

    /// The Korean face covers the whole Hangul syllable block and the conjoining and compatibility
    /// jamo, so Korean text a user types draws too, and every Hangul character of the Korean
    /// catalog has a glyph in it (#15208).
    #[test]
    fn the_korean_subset_covers_every_hangul_character() {
        let bytes = include_bytes!(concat!(env!("OUT_DIR"), "/package-inputs/assets/fonts/craft-ui-kr/CraftUI-KR.otf"));
        let face = ttf_parser::Face::parse(bytes, 0).unwrap();
        for code in 0xAC00..=0xD7A3 {
            let c = char::from_u32(code).unwrap();
            assert!(face.glyph_index(c).is_some(), "no glyph for {c} (U+{code:04X})");
        }
        let catalog = include_str!(concat!(env!("OUT_DIR"), "/locales/ko.json"));
        let mut hangul = 0;
        for c in catalog.chars().filter(|c| is_hangul(*c)) {
            assert!(face.glyph_index(c).is_some(), "the catalog's {c} (U+{:04X}) has no glyph", u32::from(c));
            hangul += 1;
        }
        assert!(hangul > 100, "the Korean catalog has Hangul to check");
    }

    /// In an English UI, mixed Chinese text like "草图" splits across two CJK fallbacks:
    /// shared kanji ('草') hits the Japanese fallback first, while simplified-only '图' falls
    /// through to the Chinese fallback. Whether the fallback faces differ by `hhea.lineGap`
    /// (like Windows' Yu Gothic at 0.5 em) or by ascent/descent alone (`lineGap == 0`), every
    /// character on the line must share one baseline and one logical y-range with Latin text.
    #[test]
    fn fallback_faces_with_different_vertical_metrics_share_a_baseline() {
        let mut japanese_with_gap = japanese_font_bytes();
        let num_tables = u16::from_be_bytes([japanese_with_gap[4], japanese_with_gap[5]]) as usize;
        let mut patched = false;
        for i in 0..num_tables {
            let record = 12 + i * 16;
            if &japanese_with_gap[record..record + 4] == b"hhea" {
                let offset = u32::from_be_bytes(japanese_with_gap[record + 8..record + 12].try_into().unwrap()) as usize;
                japanese_with_gap[offset + 8..offset + 10].copy_from_slice(&1024_i16.to_be_bytes());
                patched = true;
                break;
            }
        }
        assert!(patched, "BIZ UDPGothic has an hhea table");
        let chinese = include_bytes!(concat!(env!("OUT_DIR"), "/package-inputs/assets/fonts/craft-ui-sc/CraftUI-SC.otf")).to_vec();

        let old_baseline = |g: &egui::epaint::text::Glyph| g.font_face_ascent + 0.5 * (g.font_height - g.font_face_height);
        for (label, japanese, min_old_shift) in
            [("with half-em line gap", japanese_with_gap, 3.0), ("zero line gap, differing ascent", japanese_font_bytes(), 0.5)]
        {
            let mut fonts = look::definitions();
            for name in fallback_order("en") {
                let bytes = match name {
                    CJK_FALLBACK => Some(japanese.clone()),
                    CHINESE_FALLBACK => Some(chinese.clone()),
                    _ => None,
                };
                if let Some(bytes) = bytes {
                    fonts = with_fallback(fonts, name, bytes.clone()).unwrap();
                    // The face as its file has it, line gap and all: this is about egui's baseline
                    // for faces that differ, not about `with_half_leading`.
                    fonts.font_data.insert(name.to_owned(), Arc::new(egui::FontData::from_owned(bytes)));
                }
            }

            let ctx = test_context();
            install(&ctx, fonts);
            let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
            output.textures_delta.clear();

            let galley = ctx.fonts_mut(|f| f.layout_no_wrap("草图 Sketch".to_owned(), FontId::proportional(14.0), egui::Color32::WHITE));
            let glyphs = &galley.rows[0].row.glyphs;
            let find = |ch: char| glyphs.iter().find(|g| g.chr == ch).unwrap_or_else(|| panic!("{label}: missing glyph for {ch:?}"));
            let cao = find('草');
            let tu = find('图');
            let latin = find('S');
            assert!(
                (old_baseline(cao) - old_baseline(tu)).abs() > min_old_shift,
                "{label}: centering face heights would separate 草 ({}) and 图 ({}) by >{min_old_shift} pt",
                old_baseline(cao),
                old_baseline(tu),
            );
            assert_eq!(cao.pos.y, tu.pos.y, "{label}: 草 and 图 must sit on the same baseline");
            assert_eq!(cao.pos.y, latin.pos.y, "{label}: CJK fallbacks and Latin must sit on the same baseline");
            assert_eq!(cao.logical_rect().y_range(), tu.logical_rect().y_range(), "{label}");
            assert_eq!(cao.logical_rect().y_range(), latin.logical_rect().y_range(), "{label}");
        }
    }

    /// #37066: in an English UI, 中文文本测试 took 中文文本 from the Japanese face and 测试, which that
    /// face lacks, from the Chinese one. Chinese text on screen now puts the Chinese face first, and
    /// Japanese text alone puts the Japanese one back.
    #[test]
    fn chinese_text_on_screen_draws_with_one_face_in_an_english_ui() {
        let chinese = include_bytes!(concat!(env!("OUT_DIR"), "/package-inputs/assets/fonts/craft-ui-sc/CraftUI-SC.otf")).to_vec();
        let ctx = test_context();
        let mut fonts = look::definitions();
        for (name, bytes) in [(CJK_FALLBACK, japanese_font_bytes()), (CHINESE_FALLBACK, chinese)] {
            fonts = with_fallback(fonts, name, bytes).unwrap();
        }
        install(&ctx, fonts.clone());

        let mut lead = CjkLead::default();
        // Shows `text` for two frames, and returns the ascent of the face each character has then.
        let mut show = |text: &str, language: &str| -> Vec<f32> {
            for _ in 0..2 {
                let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                    ui.label(text);
                    lead.follow_painted_text(ui.ctx(), language);
                });
                output.textures_delta.clear();
            }
            ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
            let galley = ctx.fonts_mut(|f| f.layout_no_wrap(text.to_owned(), FontId::proportional(14.0), egui::Color32::WHITE));
            galley.rows[0].row.glyphs.iter().map(|g| g.font_face_ascent).collect()
        };
        let japanese = show("テスト", "en")[0];
        let chinese = show("测试", "en")[0];
        assert_ne!(japanese, chinese, "the two faces can be told apart");

        assert_eq!(show("部品テスト", "en"), [japanese; 5], "Japanese text has the Japanese face");
        assert_eq!(show("中文文本测试", "en"), [chinese; 6]);
        assert_eq!(show("中文", "en"), [chinese; 2], "characters both faces have change nothing");
        assert_eq!(show("部品テスト", "en"), [japanese; 5], "the Japanese face is back");
        assert_eq!(show("中文", "en"), [japanese; 2]);
        let mixed = show("テスト测试中", "en");
        assert_eq!(mixed, [japanese, japanese, japanese, chinese, chinese, chinese], "with both, Chinese leads");

        // A Japanese UI keeps its order.
        install(&ctx, fonts);
        show("测试", "ja");
        assert_eq!(show("中文", "ja"), [japanese; 2]);
    }

    /// The app follows the text of its own window: a body named in Chinese is enough.
    #[test]
    fn the_app_puts_the_chinese_face_first_for_a_chinese_body_name() {
        let chinese = include_bytes!(concat!(env!("OUT_DIR"), "/package-inputs/assets/fonts/craft-ui-sc/CraftUI-SC.otf")).to_vec();
        let mut h = crate::scenario::Harness::new();
        let first = |h: &crate::scenario::Harness| {
            let fonts = h.ctx.data(|d| d.get_temp::<FontDefinitions>(installed_fonts_id())).unwrap();
            let list = &fonts.families[&FontFamily::Proportional];
            list.iter().find(|name| [CJK_FALLBACK, CHINESE_FALLBACK].contains(&name.as_str())).cloned()
        };
        assert!(install_web_script_fonts(&h.ctx, Some(japanese_font_bytes()), Some(chinese), None, "en"));
        h.frames(2);
        assert_eq!(first(&h).as_deref(), Some(CJK_FALLBACK));
        h.app.set_status("中文文本测试", false);
        h.frames(2);
        assert_eq!(first(&h).as_deref(), Some(CHINESE_FALLBACK));
    }
}

/// The kit's CJK font loader over SolidCraft's languages (the catalogs decide which are CJK).
#[cfg(test)]
mod cjk_loader_tests {
    use crate::ui_kit::type_face::*;

    #[test]
    fn persian_interface_still_fetches_japanese_text_once() {
        crate::i18n::install();
        for installed in [true, false] {
            let mut loader = CjkFontLoader::default();
            let mut language = "fa".to_owned();
            assert!(loader.tick(&mut language, false));
            loader.finished_for("fa", true, &mut language);
            assert!(loader.watching_text(), "Persian does not supply Japanese glyphs");
            assert!(loader.text_needs_font());
            assert!(!loader.text_needs_font(), "Japanese starts only one request");
            assert!(!loader.tick(&mut language, true), "the ready Persian face does not release the Japanese request");
            assert_eq!(loader.status(), CjkFontStatus::Loading);
            loader.finished_for("ja", installed, &mut language);
            assert_eq!(language, "fa", "a Japanese result does not replace the Persian choice");
            assert!(!loader.watching_text());
            assert!(!loader.text_needs_font(), "success and failure both stop duplicate requests");
            assert_eq!(loader.status(), if installed { CjkFontStatus::Installed } else { CjkFontStatus::Failed });
        }
    }

    #[test]
    fn cached_language_does_not_release_an_inflight_download() {
        crate::i18n::install();
        let mut loader = CjkFontLoader::default();
        let mut language = "ko".to_owned();
        assert!(loader.tick(&mut language, false));
        loader.finished_for("ko", true, &mut language);
        language = "fa".to_owned();
        assert!(loader.tick(&mut language, false));
        language = "ko".to_owned();
        assert!(!loader.tick(&mut language, true));
        language = "ja".to_owned();
        assert!(!loader.tick(&mut language, false), "Persian is still downloading");
        loader.finished_for("fa", true, &mut language);
        assert!(loader.tick(&mut language, false), "Japanese starts after Persian finishes");
        loader.finished_for("fa", false, &mut language);
        assert_eq!(loader.status(), CjkFontStatus::Loading, "a stale Persian result cannot settle Japanese");
        assert_eq!(language, "ja");
        loader.finished_for("ja", true, &mut language);
        assert!(!loader.tick(&mut language, true));
        assert_eq!(loader.status(), CjkFontStatus::Installed);
    }

    #[test]
    fn obsolete_persian_failure_keeps_the_cached_japanese_choice() {
        crate::i18n::install();
        let mut loader = CjkFontLoader::default();
        let mut language = "ja".to_owned();
        assert!(loader.tick(&mut language, false));
        loader.finished_for("ja", true, &mut language);
        language = "fa".to_owned();
        assert!(loader.tick(&mut language, false));
        language = "ja".to_owned();
        assert!(!loader.tick(&mut language, true));
        loader.finished_for("fa", false, &mut language);
        assert_eq!(language, "ja");
        assert_eq!(loader.persisted_language(&language), "ja");
        assert!(!loader.tick(&mut language, true));
        assert!(!loader.watching_text(), "the real Japanese face is already installed");
    }

    #[test]
    fn failed_japanese_request_does_not_fail_a_new_persian_choice() {
        crate::i18n::install();
        let mut loader = CjkFontLoader::default();
        let mut language = "ja".to_owned();
        assert!(loader.tick(&mut language, false));
        language = "fa".to_owned();
        assert!(!loader.tick(&mut language, false));
        loader.finished_for("ja", false, &mut language);
        assert_eq!(language, "fa");
        assert!(loader.tick(&mut language, false));
        loader.finished_for("fa", true, &mut language);
        assert!(!loader.watching_text(), "Japanese failure keeps its own retry guard");
        assert!(!loader.text_needs_font());
        assert_eq!(loader.persisted_language(&language), "fa");
    }

    #[test]
    fn web_font_is_fetched_only_for_a_cjk_language() {
        crate::i18n::install();
        let mut loader = CjkFontLoader::default();
        for lang in ["en", "de"] {
            let mut language = lang.to_owned();
            assert!(!loader.tick(&mut language, false), "no CJK font fetch for {lang}");
        }
        let mut language = "ja".to_owned();
        assert!(loader.tick(&mut language, false), "Japanese starts the fetch");
        assert!(!loader.tick(&mut language, false), "the fetch starts once");
        loader.finished(true, &mut language);
        assert_eq!(loader.status(), CjkFontStatus::Installed);
        assert_eq!(language, "ja");
        assert!(!loader.tick(&mut language, true), "ready face needs no fetch");
    }

    #[test]
    fn chinese_ui_fetches_again_after_japanese_is_installed() {
        crate::i18n::install();
        let mut loader = CjkFontLoader::default();
        let mut language = "ja".to_owned();
        assert!(loader.tick(&mut language, false));
        loader.finished(true, &mut language);
        language = "zh".to_owned();
        assert!(loader.tick(&mut language, false), "Chinese needs its own face (#8894)");
        loader.finished(true, &mut language);
        assert!(!loader.tick(&mut language, true));
    }

    /// An English UI fetches the font once CJK text is painted (#720), and a failed fetch leaves
    /// the language alone.
    #[test]
    fn cjk_text_fetches_the_font_with_an_english_ui() {
        crate::i18n::install();
        let mut loader = CjkFontLoader::default();
        let mut language = "en".to_owned();
        assert!(!loader.tick(&mut language, false));
        assert!(loader.watching_text());
        assert!(loader.text_needs_font(), "CJK text starts the fetch");
        assert!(!loader.text_needs_font(), "the fetch starts once");
        assert!(!loader.tick(&mut language, false), "no second fetch from the language");
        assert!(!loader.watching_text());
        loader.finished(false, &mut language);
        assert_eq!(loader.status(), CjkFontStatus::Failed);
        assert_eq!(language, "en");
        assert!(!loader.text_needs_font(), "no retry loop after a failure");

        let mut loader = CjkFontLoader::default();
        assert!(loader.text_needs_font());
        loader.finished(true, &mut language);
        assert_eq!(loader.status(), CjkFontStatus::Installed);
        // Switching to Japanese afterwards needs no second fetch when the face is ready.
        let mut ja = "ja".to_owned();
        assert!(!loader.tick(&mut ja, true));
    }

    #[test]
    fn failed_font_fetch_falls_back_for_the_session_without_changing_the_saved_language() {
        crate::i18n::install();
        let mut loader = CjkFontLoader::default();
        let mut language = "ja".to_owned();
        assert!(loader.tick(&mut language, false));
        loader.finished(false, &mut language);
        assert_eq!(language, "en", "this session shows English instead of tofu");
        assert_eq!(loader.persisted_language(&language), "ja", "the saved preference stays Japanese");
        assert!(!loader.tick(&mut language, false));
        assert_eq!(loader.persisted_language(&language), "ja");

        // Choosing a language afterwards makes that the saved preference.
        language = "de".to_owned();
        assert!(!loader.tick(&mut language, false));
        assert_eq!(loader.persisted_language(&language), "de");
    }
}
