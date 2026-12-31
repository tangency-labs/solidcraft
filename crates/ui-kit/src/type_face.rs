//! The kit's type API: interface weights, the family and fallback names a host installs its faces
//! under, the script checks and the on-demand CJK font state. It holds no font data and loads
//! nothing: the host embeds and installs the faces.
//!
//! Host contract: before the kit draws, the context's fonts bind the weight families. A host with
//! faces of its own binds them in its definitions (see [`with_weight_families`]); a host with none
//! calls [`install_weight_families`] once, and the kit draws every weight with egui's default
//! faces.

use egui::{FontDefinitions, FontFamily, FontId, RichText};

/// Name of the medium (500) interface family, and of its face in a host's definitions.
pub const MEDIUM_FAMILY: &str = "ui-medium";

/// Name of the semibold (600) interface family, and of its face in a host's definitions.
pub const SEMIBOLD_FAMILY: &str = "ui-semibold";

/// Name of the bold (700) interface family, and of its face in a host's definitions.
pub const BOLD_FAMILY: &str = "ui-bold";

/// The family a font installed by name at run time is laid out in (a weld symbol's lettering in
/// one of the computer's fonts), named `installed:<name>` in the host's definitions.
pub fn installed_family(name: &str) -> FontFamily {
    FontFamily::Name(installed_entry(name).into())
}

/// The definitions entry of the installed font `name`: its face and its family ([`installed_family`]).
pub fn installed_entry(name: &str) -> String {
    format!("installed:{name}")
}

fn medium_family() -> FontFamily {
    FontFamily::Name(MEDIUM_FAMILY.into())
}

fn semibold_family() -> FontFamily {
    FontFamily::Name(SEMIBOLD_FAMILY.into())
}

fn bold_family() -> FontFamily {
    FontFamily::Name(BOLD_FAMILY.into())
}

/// The interface families, regular first: Proportional, then medium, semibold and bold.
pub fn sans_families() -> [FontFamily; 4] {
    [FontFamily::Proportional, medium_family(), semibold_family(), bold_family()]
}

/// `fonts` with each weight family it lacks bound to its Proportional list, so the kit's weights
/// draw with whatever regular faces the definitions have. A family already bound is kept.
pub fn with_weight_families(mut fonts: FontDefinitions) -> FontDefinitions {
    let regular = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    for family in [medium_family(), semibold_family(), bold_family()] {
        fonts.families.entry(family).or_insert_with(|| regular.clone());
    }
    fonts
}

/// Make `ctx` ready for the kit's type with egui's default faces: the one call a host that installs
/// no faces of its own makes before the kit draws. It replaces the context's font definitions with
/// egui's defaults: egui offers no way to read the definitions a context will use (those set this
/// frame stay private until the next one), so it cannot merge into them. A host that installs
/// faces passes its own definitions through [`with_weight_families`] (or binds the weight families
/// itself) instead.
/// Without either, egui finds no face for a weight family (it logs the family as not bound) and
/// draws no glyphs for the kit's weighted text.
pub fn install_weight_families(ctx: &egui::Context) {
    ctx.set_fonts(with_weight_families(FontDefinitions::default()));
}

/// Medium (500) interface text, retaining the language fallbacks and user override.
pub fn medium(size: f32) -> FontId {
    FontId::new(size, medium_family())
}

/// Semibold (600) interface text, retaining the language fallbacks and user override.
pub fn semibold(size: f32) -> FontId {
    FontId::new(size, semibold_family())
}

/// Bold (700) interface text, retaining the language fallbacks and user override.
pub fn bold(size: f32) -> FontId {
    FontId::new(size, bold_family())
}

/// Select a real interface weight without changing the text's size or colour.
pub trait RichTextExt {
    fn medium(self) -> Self;
    fn semibold(self) -> Self;
    fn bold_face(self) -> Self;
}

impl RichTextExt for RichText {
    fn medium(self) -> Self {
        self.family(medium_family())
    }
    fn semibold(self) -> Self {
        self.family(semibold_family())
    }
    fn bold_face(self) -> Self {
        self.family(bold_family())
    }
}

/// Name of the CJK fallback entry in [`egui::FontDefinitions`].
pub const CJK_FALLBACK: &str = "cjk_fallback";

/// Name of the Chinese fallback entry in [`egui::FontDefinitions`], after [`CJK_FALLBACK`].
/// A Japanese-only CJK font (Meiryo, Hiragino Gothic) lacks simplified characters, so
/// Chinese falls through to this one per glyph.
pub const CHINESE_FALLBACK: &str = "chinese_fallback";

/// Name of the chosen interface font in [`egui::FontDefinitions`], first in every sans
/// family when one is set (#1290).
pub const UI_FONT: &str = "ui_font";

/// Name of the Hangul fallback entry in [`egui::FontDefinitions`], after the CJK ones. On the web
/// it holds the bundled Korean face (Craft UI KR); on the desktop a system Hangul font.
pub const HANGUL_FALLBACK: &str = "hangul_fallback";

/// Name of the Thai fallback entry in [`egui::FontDefinitions`], after the CJK ones (#1902).
pub const THAI_FALLBACK: &str = "thai_fallback";

/// Name of the Hebrew fallback entry in [`egui::FontDefinitions`], last (#3457).
pub const HEBREW_FALLBACK: &str = "hebrew_fallback";

/// Name of the Arabic fallback entry in [`egui::FontDefinitions`]: first of the fallbacks for an
/// Arabic UI, last otherwise. It stays after the Latin interface font, which keeps drawing spaces,
/// digits and Latin text, so each Arabic word is one shaped run (see [`solidcraft_ui_text::bidi`]).
pub const ARABIC_FALLBACK: &str = "arabic_fallback";

/// Name of the Georgian fallback entry in [`egui::FontDefinitions`], placed before Hack: egui's
/// built-in faces have no Asomtavruli or Mtavruli, and only Hack's monospace Mkhedruli.
pub const GEORGIAN_FALLBACK: &str = "georgian_fallback";

pub const LAO_FALLBACK: &str = "lao_fallback";

/// Name of the Devanagari fallback entry in [`egui::FontDefinitions`], placed first among script
/// fallbacks for Hindi (`hi`).
pub const DEVANAGARI_FALLBACK: &str = "devanagari_fallback";

/// egui's built-in monospace face, also the last fallback of every sans family (#2955).
pub const SYMBOL_FALLBACK: &str = "Hack";

/// UI languages whose text needs a CJK script font on the web.
pub const CJK_LANGUAGES: &[&str] = &["ja", "zh", "zh-TW", "ko"];

/// Whether the UI language needs a CJK font (the web app fetches one only then).
pub fn needs_cjk_font(language: &str) -> bool {
    CJK_LANGUAGES.contains(&language)
}

fn needs_downloaded_font(language: &str) -> bool {
    needs_cjk_font(language) || language == "fa"
}

/// Whether `text` has characters only the CJK fallback draws: kana, CJK ideographs and their
/// punctuation, and full-width forms. Hangul is left out: it needs the Korean face, not the
/// Japanese one this check asks for.
pub fn has_cjk(text: &str) -> bool {
    text.chars().any(|c| {
        matches!(u32::from(c),
            0x3000..=0x30FF // CJK punctuation, Hiragana, Katakana
            | 0x31F0..=0x31FF // Katakana phonetic extensions
            | 0x3400..=0x4DBF // CJK Extension A
            | 0x4E00..=0x9FFF // CJK Unified Ideographs
            | 0xF900..=0xFAFF // CJK Compatibility Ideographs
            | 0xFF00..=0xFFEF // Half-width and full-width forms
        )
    })
}

/// Whether `c` is a Chinese character: one that Chinese and Japanese fonts share, if they have it.
pub fn is_ideograph(c: char) -> bool {
    matches!(u32::from(c),
        0x3400..=0x4DBF // CJK Extension A
        | 0x4E00..=0x9FFF // CJK Unified Ideographs
        | 0xF900..=0xFAFF // CJK Compatibility Ideographs
        | 0x20000..=0x3FFFF // The later extensions
    )
}

/// Whether `c` is a kana letter, which only Japanese text has. The marks Chinese text uses too
/// (the middle dot of a foreign name) are left out.
pub fn is_kana(c: char) -> bool {
    matches!(u32::from(c),
        0x3041..=0x309F // Hiragana
        | 0x30A1..=0x30FA // Katakana
        | 0x31F0..=0x31FF // Katakana phonetic extensions
        | 0xFF66..=0xFF9D // Half-width katakana
    )
}

/// Whether any text painted so far this frame has CJK characters (see [`has_cjk`]). The web app
/// calls it after drawing the UI, until its CJK font is loaded, so a Japanese design name, file
/// name or typed text fetches the font whatever the UI language (#720).
pub fn painted_cjk(ctx: &egui::Context) -> bool {
    any_painted_text(ctx, &mut has_cjk)
}

/// Whether `test` holds for any text painted so far this frame in the current window. It looks no
/// further after the first that does. `test` must not use `ctx`, which is locked meanwhile.
pub fn any_painted_text(ctx: &egui::Context, test: &mut dyn FnMut(&str) -> bool) -> bool {
    let mut layers: Vec<egui::LayerId> = ctx.memory(|m| m.layer_ids().collect());
    layers.push(egui::LayerId::background());
    ctx.graphics(|g| layers.iter().filter_map(|l| g.get(*l)).any(|list| list.all_entries().any(|c| shape_has_text(&c.shape, test))))
}

/// [`any_painted_text`] for the finished shapes of a frame, which have every layer and window.
pub fn any_text_in(shapes: &[egui::epaint::ClippedShape], test: &mut dyn FnMut(&str) -> bool) -> bool {
    shapes.iter().any(|clipped| shape_has_text(&clipped.shape, test))
}

fn shape_has_text(shape: &egui::Shape, test: &mut dyn FnMut(&str) -> bool) -> bool {
    match shape {
        egui::Shape::Text(t) => test(&t.galley.job.text),
        egui::Shape::Vec(shapes) => shapes.iter().any(|s| shape_has_text(s, test)),
        _ => false,
    }
}

/// Session state of the web app's on-demand script fonts. Pure state so it can be tested off the
/// web: the shell does the fetch when [`CjkFontLoader::tick`] asks for it.
#[derive(Debug, Default)]
pub struct CjkFontLoader {
    states: std::collections::BTreeMap<&'static str, CjkFontStatus>,
    /// A cached language may become active during a fetch; it must not release this request.
    in_flight: Option<&'static str>,
    last_font: Option<&'static str>,
    /// The saved language while this session falls back to English after a failed load.
    saved_language: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CjkFontStatus {
    #[default]
    Unloaded,
    Loading,
    Installed,
    Failed,
}

impl CjkFontLoader {
    pub fn status(&self) -> CjkFontStatus {
        self.in_flight.or(self.last_font).and_then(|kind| self.states.get(kind)).copied().unwrap_or_default()
    }

    fn start(&mut self, kind: &'static str) {
        self.in_flight = Some(kind);
        self.last_font = Some(kind);
        self.states.insert(kind, CjkFontStatus::Loading);
    }

    /// Called every frame with the live language (a `system` preference resolves to its catalog
    /// via [`solidcraft_ui_text::effective_language`]). `ready` is true when the shell already has the
    /// on-demand face that language needs. Returns true when a fetch should start now. After a
    /// failed load a script language falls back to English for this session; the saved preference is
    /// kept (see [`Self::persisted_language`]). Switching to another script language that still needs
    /// a face starts another fetch (#8894).
    pub fn tick(&mut self, language: &mut String, ready: bool) -> bool {
        let kind = solidcraft_ui_text::effective_language(language);
        if self.saved_language.is_some() && language != "en" {
            // The user picked a language themselves since the fallback: retry its failed face.
            self.saved_language = None;
            if self.states.get(kind) == Some(&CjkFontStatus::Failed) {
                self.states.remove(kind);
            }
        }
        if !needs_downloaded_font(kind) {
            return false;
        }
        if ready {
            self.states.insert(kind, CjkFontStatus::Installed);
            self.last_font = Some(kind);
            return false;
        }
        if self.in_flight.is_some() {
            return false;
        }
        if self.states.get(kind) == Some(&CjkFontStatus::Failed) {
            self.fall_back(language);
            return false;
        }
        self.start(kind);
        true
    }

    /// CJK text is on screen (whatever the UI language). Returns true when the Japanese font fetch
    /// should start now: once, and never again after a failed load (the UI language stays as it is).
    pub fn text_needs_font(&mut self) -> bool {
        if self.watching_text() {
            self.start("ja");
            true
        } else {
            false
        }
    }

    /// Watch for CJK text until a CJK face is installed or Japanese has already been requested.
    /// Persian's Arabic-script face does not settle this watch.
    pub fn watching_text(&self) -> bool {
        self.in_flight.is_none()
            && !self.states.contains_key("ja")
            && !CJK_LANGUAGES.iter().any(|kind| self.states.get(kind) == Some(&CjkFontStatus::Installed))
    }

    /// Record the outcome of the only in-flight fetch. Hosts with tagged completions use
    /// [`Self::finished_for`] to reject a late or mismatched result.
    pub fn finished(&mut self, installed: bool, language: &mut String) {
        if let Some(kind) = self.in_flight {
            self.finished_for(kind, installed, language);
        }
    }

    /// Settle this request only. A failed face changes the session's language only while that
    /// face is still required; a newer language choice is preserved.
    pub fn finished_for(&mut self, kind: &str, installed: bool, language: &mut String) {
        let Some(requested) = self.in_flight.filter(|requested| *requested == kind) else { return };
        self.in_flight = None;
        self.last_font = Some(requested);
        self.states.insert(requested, if installed { CjkFontStatus::Installed } else { CjkFontStatus::Failed });
        if !installed && solidcraft_ui_text::effective_language(language) == requested {
            self.fall_back(language);
        }
    }

    fn fall_back(&mut self, language: &mut String) {
        self.saved_language = Some(std::mem::replace(language, "en".to_owned()));
    }

    /// The language to write to storage: the user's own choice, not this session's fallback.
    pub fn persisted_language<'a>(&'a self, live: &'a str) -> &'a str {
        self.saved_language.as_deref().unwrap_or(live)
    }
}

/// The fallback entries in the order they join each family for a UI language.
///
/// Chinese goes first for `zh`: a Japanese font (Meiryo, Yu Gothic) lacks the simplified
/// characters, so the rest of the word falls through to the Chinese font per glyph — and
/// epaint centres each face's own line height in the row, so glyphs from two faces of very
/// different height (Meiryo ≈ 2.0 em, Microsoft YaHei ≈ 1.4 em) sit at different heights
/// inside one word. One face for the whole word keeps them on one baseline.
/// Thai, Hebrew, Arabic and Georgian come last whatever the language: no other face draws them. Arabic
/// goes first for `ar` and `fa` instead: a CJK font such as Arial Unicode also has Arabic letters, without
/// the shaping data that joins them.
/// Japanese goes before Chinese for the other languages, until a window shows Chinese text (the
/// host moves the two then).
pub fn fallback_order(language: &str) -> [&'static str; 9] {
    match language {
        "zh" | "zh-TW" => [
            CHINESE_FALLBACK,
            CJK_FALLBACK,
            HANGUL_FALLBACK,
            THAI_FALLBACK,
            HEBREW_FALLBACK,
            ARABIC_FALLBACK,
            GEORGIAN_FALLBACK,
            LAO_FALLBACK,
            DEVANAGARI_FALLBACK,
        ],
        "ko" => [
            HANGUL_FALLBACK,
            CJK_FALLBACK,
            CHINESE_FALLBACK,
            THAI_FALLBACK,
            HEBREW_FALLBACK,
            ARABIC_FALLBACK,
            GEORGIAN_FALLBACK,
            LAO_FALLBACK,
            DEVANAGARI_FALLBACK,
        ],
        "ar" | "fa" => [
            ARABIC_FALLBACK,
            CJK_FALLBACK,
            CHINESE_FALLBACK,
            HANGUL_FALLBACK,
            THAI_FALLBACK,
            HEBREW_FALLBACK,
            GEORGIAN_FALLBACK,
            LAO_FALLBACK,
            DEVANAGARI_FALLBACK,
        ],
        "lo" => [
            LAO_FALLBACK,
            CJK_FALLBACK,
            CHINESE_FALLBACK,
            HANGUL_FALLBACK,
            THAI_FALLBACK,
            HEBREW_FALLBACK,
            ARABIC_FALLBACK,
            GEORGIAN_FALLBACK,
            DEVANAGARI_FALLBACK,
        ],
        "hi" => [
            DEVANAGARI_FALLBACK,
            CJK_FALLBACK,
            CHINESE_FALLBACK,
            HANGUL_FALLBACK,
            THAI_FALLBACK,
            HEBREW_FALLBACK,
            ARABIC_FALLBACK,
            GEORGIAN_FALLBACK,
            LAO_FALLBACK,
        ],
        _ => [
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The kit sets every weight on a bare context with no host faces: binding the weight
    /// families to egui's own faces is enough, and the weights keep size and colour.
    #[test]
    fn the_kit_sets_type_with_egui_faces_when_no_host_fonts_are_installed() {
        let ctx = egui::Context::default();
        install_weight_families(&ctx);
        let ink = egui::Color32::from_rgb(10, 20, 30);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            for (text, expected) in [
                (egui::RichText::new("Medium").color(ink).size(16.0).medium(), medium(16.0)),
                (egui::RichText::new("Semibold").color(ink).size(16.0).semibold(), semibold(16.0)),
                (egui::RichText::new("Bold").color(ink).size(16.0).bold_face(), bold(16.0)),
            ] {
                ui.label(text.clone());
                let galley = egui::WidgetText::from(text).into_galley(ui, None, f32::INFINITY, egui::TextStyle::Body);
                assert_eq!(galley.job.sections[0].format.font_id, expected);
                assert_eq!(galley.job.sections[0].format.color, ink);
            }
        });
        output.textures_delta.clear();
        let defaults = egui::FontDefinitions::default();
        let installed = ctx.fonts(|f| f.definitions().families.clone());
        for family in sans_families() {
            assert_eq!(installed[&family], defaults.families[&egui::FontFamily::Proportional], "{family:?} draws with egui's faces");
        }
        let width = |font: egui::FontId| ctx.fonts_mut(|f| f.layout_no_wrap("Chamfer".into(), font, ink).size().x);
        assert_eq!(width(semibold(16.0)), width(egui::FontId::proportional(16.0)), "no host face: every weight is egui's regular face");
        assert!(ctx.fonts_mut(|f| f.has_glyphs(&bold(14.0), "Chamfer")));
    }

    /// A kit widget that sets its name in semibold draws it on a bare context after only
    /// [`install_weight_families`]; without that call the weight family is unbound and egui has no
    /// face to draw the name with.
    #[test]
    fn a_kit_widget_draws_on_a_bare_context_once_the_weights_are_bound() {
        let ctx = egui::Context::default();
        install_weight_families(&ctx);
        let mut name = None;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let status = crate::StatusHeader { icon: "", text: "Fully constrained", complete: true, fraction: 1.0 };
            crate::status_header(ui, "type_face", "Bracket", status);
            name = painted_text(&ctx).into_iter().find(|(text, _)| text == "Bracket").map(|(_, font)| font);
        });
        output.textures_delta.clear();
        let Some(font) = name else { panic!("the name is painted") };
        assert_eq!(font.family, semibold(1.0).family, "the name is set in semibold");
        assert!(ctx.fonts_mut(|f| f.has_glyphs(&font, "Bracket")), "a face draws the semibold name");
        let bare = egui::Context::default();
        bare.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
        assert!(!bare.fonts(|f| f.definitions().families.contains_key(&font.family)), "a bare context has no semibold family");
        assert!(!bare.fonts_mut(|f| f.has_glyphs(&font, "Bracket")), "without the binding no face draws the name");
    }

    fn painted_text(ctx: &egui::Context) -> Vec<(String, FontId)> {
        let layers: Vec<egui::LayerId> = ctx.memory(|m| m.layer_ids().collect());
        let mut found = Vec::new();
        ctx.graphics(|g| {
            for list in layers.iter().filter_map(|l| g.get(*l)) {
                for clipped in list.all_entries() {
                    if let egui::Shape::Text(t) = &clipped.shape
                        && let Some(section) = t.galley.job.sections.first()
                    {
                        found.push((t.galley.job.text.clone(), section.format.font_id.clone()));
                    }
                }
            }
        });
        found
    }

    /// A family the host already bound keeps its own list.
    #[test]
    fn weight_families_keep_what_the_host_bound() {
        let mut fonts = egui::FontDefinitions::default();
        fonts.families.insert(semibold(1.0).family, vec!["host-semibold".to_owned()]);
        let bound = with_weight_families(fonts);
        assert_eq!(bound.families[&semibold(1.0).family], ["host-semibold"]);
        assert_eq!(bound.families[&medium(1.0).family], bound.families[&egui::FontFamily::Proportional]);
    }

    #[test]
    fn persian_web_font_is_loaded_once_and_failure_preserves_the_saved_choice() {
        crate::test_support::install_catalog();
        let mut loader = CjkFontLoader::default();
        let mut language = "fa".to_owned();
        assert!(loader.tick(&mut language, false));
        assert!(!loader.tick(&mut language, false), "one fetch stays in flight");
        loader.finished(false, &mut language);
        assert_eq!(language, "en");
        assert_eq!(loader.persisted_language(&language), "fa");
        language = "fa".to_owned();
        assert!(loader.tick(&mut language, false), "choosing Persian again retries");
        loader.finished(true, &mut language);
        assert!(!loader.tick(&mut language, true));
        assert_eq!(language, "fa");
        assert_eq!(loader.status(), CjkFontStatus::Installed);
    }

    #[test]
    fn installed_cjk_faces_stop_text_downloads_but_persian_does_not() {
        crate::test_support::install_catalog();
        for kind in ["zh", "zh-TW", "ko", "fa"] {
            let mut loader = CjkFontLoader::default();
            let mut language = kind.to_owned();
            assert!(loader.tick(&mut language, false), "{kind}");
            loader.finished_for(kind, true, &mut language);
            assert_eq!(loader.watching_text(), kind == "fa", "{kind}");
            assert_eq!(loader.text_needs_font(), kind == "fa", "{kind}");
            assert!(!loader.text_needs_font(), "no repeated Japanese request for {kind}");
        }
    }

    #[test]
    fn cjk_text_is_recognised() {
        for cjk in ["テスト", "ひらがな", "部品", "ﾃｽﾄ", "Bracket（改）", "Plate 板"] {
            assert!(has_cjk(cjk), "{cjk} has CJK characters");
        }
        for other in ["", "Bracket", "Ø12 × 3 mm", "Größe", "Привет", "한국어", "émoji ✓"] {
            assert!(!has_cjk(other), "{other} has no CJK characters the fallback draws");
        }
    }

    /// The painted-text check finds CJK in the frame's labels and nothing else.
    #[test]
    fn painted_cjk_sees_labels_in_the_frame() {
        let ctx = egui::Context::default();
        let run = |text: &'static str| {
            let mut seen = false;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.label(text);
                seen = painted_cjk(ui.ctx());
            });
            out.textures_delta.clear();
            seen
        };
        assert!(!run("Untitled"));
        assert!(run("テスト"));
    }
}
