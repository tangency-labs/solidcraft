//! Text on paper (#4890 B1b): laid out by the rule sketch text measures with, in the drawing's
//! font, as runs the paper scene takes. Expected numbers come from the font's own tables
//! (Liberation Sans: 2048 units per em, a cap height of 1409) or from `TextMetrics`. Named families
//! are looked up in the repository's own fonts, never the computer's.

use cad_geom::det::DetMath;
use std::path::PathBuf;

use cad_values::Vec2;
use sha2::{Digest, Sha256};
use solidcraft_geom::paper::text::{Embed, Font, TextRun};
use solidcraft_geom::paper::{Group, Item, ObjectKind, Scene};
use solidcraft_geom::prelude::*;

use crate::fonts::fallback::{Han, Query};
use crate::fonts::font_data;
use crate::tests::v;
use crate::*;

const AT: Vec2 = Vec2 { x: 100.0, y: 50.0 };

fn set(text: &str, style: &TextStyle) -> (Vec<TextRun>, Font) {
    one(paper_text(text, None, "", AT, 5.0, 0.0, style).unwrap().unwrap())
}

/// The runs and their one font: the fonts come back once each, in order of id, each run's among them
/// and each holding exactly the glyphs its runs place.
fn one((runs, mut fonts): (Vec<TextRun>, Vec<Font>)) -> (Vec<TextRun>, Font) {
    assert!(fonts.windows(2).all(|w| w[0].id < w[1].id), "once each, in order of id");
    for font in &fonts {
        let placed: std::collections::BTreeSet<u16> = runs.iter().filter(|r| r.font == font.id).flat_map(|r| r.glyphs.iter().map(|g| g.id)).collect();
        assert!(font.glyphs.keys().copied().eq(placed), "{} holds exactly its runs' glyphs", font.postscript_name);
    }
    assert!(runs.iter().all(|r| fonts.iter().any(|f| f.id == r.font)), "each run's font is listed");
    assert_eq!(fonts.len(), 1, "one font");
    (runs, fonts.remove(0))
}

/// The runs and fonts of a text that falls back, each font holding exactly the glyphs its runs place,
/// and a scene that takes them.
fn mixed((runs, fonts): (Vec<TextRun>, Vec<Font>)) -> (Vec<TextRun>, Vec<Font>) {
    assert!(fonts.windows(2).all(|w| w[0].id < w[1].id), "once each, in order of id");
    for font in &fonts {
        let placed: std::collections::BTreeSet<u16> = runs.iter().filter(|r| r.font == font.id).flat_map(|r| r.glyphs.iter().map(|g| g.id)).collect();
        assert!(font.glyphs.keys().copied().eq(placed), "{} holds exactly its runs' glyphs", font.postscript_name);
    }
    let items = runs.iter().cloned().map(Item::Text).collect();
    let mut scene = Scene::new(v(420.0, 297.0), vec![Group { object: 1, kind: ObjectKind::TitleBlock, items }]);
    scene.add_fonts(fonts.iter().cloned());
    scene.validate().unwrap();
    (runs, fonts)
}

fn set_mixed(text: &str, family: Option<&str>, language: &str) -> (Vec<TextRun>, Vec<Font>) {
    mixed(paper_text_in(&repo_fonts(), text, family, language, AT, 5.0, 0.0, &TextStyle::default()).unwrap().unwrap())
}

/// A folder of its own for a search, emptied when dropped, holding copies of BIZ UDPGothic.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str, copies: &[&str]) -> Folder {
        let folder = std::env::temp_dir().join(format!("solidcraft-fallback-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        for copy in copies {
            std::fs::write(folder.join(copy), gothic()).unwrap();
        }
        Folder(folder)
    }

    fn dirs(&self) -> Vec<PathBuf> {
        vec![self.0.clone()]
    }

    /// The file the search finds for `ch`, by its name.
    fn found(&self, han: Han, ch: char) -> Option<String> {
        let answer = crate::fonts::fallback::answers(&[Query::new(&self.dirs(), han, false, false, ch)], true).unwrap().remove(0);
        answer.map(|(path, _)| path.file_name().unwrap().to_string_lossy().into_owned())
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn gothic() -> Vec<u8> {
    std::fs::read(repo_font("biz-udp-gothic/BIZUDPGothic-Regular.ttf")).unwrap()
}

/// The runs on an A3 sheet as one group, with their font: what `Scene::validate` holds them to.
fn scene(runs: &[TextRun], font: &Font) -> Scene {
    let items = runs.iter().cloned().map(Item::Text).collect();
    let mut scene = Scene::new(v(420.0, 297.0), vec![Group { object: 1, kind: ObjectKind::TitleBlock, items }]);
    scene.add_fonts([font.clone()]);
    scene
}

fn width(line: &str) -> f64 {
    TextMetrics::new(&font_data(None).unwrap(), &TextStyle::default()).unwrap().line_width(line, 5.0).unwrap()
}

fn err(text: &str, family: Option<&str>, style: &TextStyle) -> String {
    paper_text_in(&repo_fonts(), text, family, "", AT, 5.0, 0.0, style).unwrap_err().to_string()
}

/// The repository's fonts as the only installed ones: Liberation Sans (this crate's), IBM Plex
/// Mono and IBM Plex Sans (a variable face; the shared look crate's), and BIZ UDPGothic.
fn repo_fonts() -> Vec<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    vec![root.join("../../assets/fonts"), root.join("../look/fonts"), root.join("assets/fonts")]
}

/// A repository font file, `family-dir/file`, from whichever folder of [`repo_fonts`] holds it.
fn repo_font(file: &str) -> PathBuf {
    repo_fonts().into_iter().map(|dir| dir.join(file)).find(|p| p.exists()).unwrap_or_else(|| panic!("no repository font {file}"))
}

fn set_in(text: &str, family: &str) -> (Vec<TextRun>, Font) {
    one(paper_text_in(&repo_fonts(), text, Some(family), "", AT, 5.0, 0.0, &TextStyle::default()).unwrap().unwrap())
}

#[test]
fn a_line_is_one_run_as_long_as_sketch_text_measures_it() {
    let (runs, font) = set("Title 12", &TextStyle::default());
    let [run] = runs.as_slice() else { panic!("one run: {runs:?}") };
    assert_eq!((run.text.as_str(), run.font, run.origin, run.angle, run.slant, run.rtl), ("Title 12", font.id, AT, 0.0, 0.0, false));
    assert!((run.scale * 1409.0 - 5.0).abs() < 1e-12, "a cap height of 5 mm");
    assert_eq!(run.glyphs.len(), 8);
    let last = run.glyphs.last().unwrap();
    assert!((last.x + last.advance - width("Title 12")).abs() < 1e-12);
    // One character, one glyph, one cluster each.
    for (i, c) in run.clusters.iter().enumerate() {
        assert_eq!((c.glyphs.clone(), c.text.clone()), (i as u32..i as u32 + 1, i as u32..i as u32 + 1));
    }
    let ids: std::collections::BTreeSet<u16> = run.glyphs.iter().map(|g| g.id).collect();
    assert!(font.glyphs.keys().copied().eq(ids), "the font holds exactly the glyphs placed");
    scene(&runs, &font).validate().unwrap();
}

#[test]
fn the_drawing_font_is_admitted_with_what_a_pdf_needs() {
    let (_, font) = set("l", &TextStyle::default());
    let data = font_data(None).unwrap();
    assert_eq!((font.face, font.postscript_name.as_str()), (0, "LiberationSans"));
    assert_eq!((font.units_per_em, font.num_glyphs, font.metrics.cap_height), (2048, 2620, 1409));
    assert_eq!(font.metrics.bbox, [-1114, -621, 2666, 2007]);
    assert!(font.metrics.ascent > 1409 && font.metrics.descent < 0);
    assert_eq!((font.metrics.italic_angle, font.metrics.flags, font.embed), (0.0, Default::default(), Embed::Subset));
    assert_eq!(&*font.bytes, data.bytes());
    let id: [u8; 32] = Sha256::new().chain_update(data.bytes()).chain_update(0u32.to_le_bytes()).finalize().into();
    assert_eq!(font.id, id);
    // Liberation Sans' `l` is one upright stem: its stem width is its bounding box's.
    let face = ttf_parser::Face::parse(data.bytes(), 0).unwrap();
    let l = face.glyph_index('l').unwrap();
    let b = face.glyph_bounding_box(l).unwrap();
    assert_eq!(i32::from(font.metrics.stem_v), i32::from(b.x_max) - i32::from(b.x_min));
    let glyph = &font.glyphs[&l.0];
    assert_eq!(glyph.advance, face.glyph_hor_advance(l).unwrap());
    assert!(!glyph.outline.is_empty() && glyph.outline.iter().all(|lp| lp.is_closed(1e-9)));
    // A second text is set in the same font, admitted once.
    assert_eq!(set("T", &TextStyle::default()).1.id, font.id);
}

#[test]
fn a_space_has_its_advance_and_no_outline() {
    let (runs, font) = set("A B", &TextStyle::default());
    let space = runs[0].glyphs[1].id;
    assert!(font.glyphs[&space].outline.is_empty() && font.glyphs[&space].advance > 0);
    let outlines: Vec<_> = runs[0].outlines(&font).collect();
    assert!(outlines.len() >= 2, "A and B are drawn");
    scene(&runs, &font).validate().unwrap();
}

#[test]
fn lines_break_a_pitch_apart_and_align_as_sketch_text_does() {
    let style = TextStyle { align: TextAlign::Center, ..TextStyle::default() };
    let angle = std::f64::consts::FRAC_PI_2;
    let (runs, font) = one(paper_text("AB\nC", None, "", AT, 5.0, angle, &style).unwrap().unwrap());
    let pitch = TextMetrics::new(&font_data(None).unwrap(), &style).unwrap().line_pitch(5.0).unwrap();
    // Turned a quarter: along the baseline is up the sheet, down a line is to the right.
    for (run, along, down) in [(&runs[0], -width("AB") / 2.0, 0.0), (&runs[1], -width("C") / 2.0, pitch)] {
        let want = AT + v(down, along);
        assert!(run.origin.dist(want) < 1e-9, "{:?} {want:?}", run.origin);
        assert_eq!(run.angle, angle);
    }
    scene(&runs, &font).validate().unwrap();
}

#[test]
fn a_right_to_left_line_is_a_run_per_direction_with_marks_in_their_letters_clusters() {
    let line = "Plan \u{5e9}\u{5c1}\u{5b8}\u{5dc}\u{5d5}\u{5b9}\u{5dd} 12";
    let (runs, font) = set(line, &TextStyle::default());
    assert!(runs.iter().any(|r| r.rtl) && runs.iter().any(|r| !r.rtl), "{runs:?}");
    assert_eq!(runs.iter().map(|r| r.text.len()).sum::<usize>(), line.len(), "every byte in one run");
    let hebrew = runs.iter().find(|r| r.text.contains('\u{5e9}')).unwrap();
    assert!(hebrew.rtl);
    // Four letters carry three points: fewer clusters than characters.
    assert!(hebrew.clusters.len() < hebrew.text.chars().count(), "{:?}", hebrew.clusters);
    scene(&runs, &font).validate().unwrap();
}

#[test]
fn a_character_no_font_has_is_refused_by_name() {
    let e = err("Size \u{1200}", None, &TextStyle::default());
    assert!(e.contains("no glyph for '\u{1200}'") && !e.contains("the web"), "{e}");
    let e = err("a\tb", None, &TextStyle::default());
    assert!(e.contains("'\\t'"), "{e}");
}

#[test]
fn a_line_falls_back_per_character_at_the_same_em_on_its_baseline() {
    let (runs, fonts) = set_mixed("Size \u{30c6}\u{30b9}\u{30c8} 12 A", None, "");
    assert_eq!(fonts.len(), 2, "{runs:?}");
    let own = fonts.iter().find(|f| f.postscript_name.starts_with("Liberation")).unwrap();
    let other = fonts.iter().find(|f| f.id != own.id).unwrap();
    let texts: Vec<(&str, bool)> = runs.iter().map(|r| (r.text.as_str(), r.font == own.id)).collect();
    // A space and digits stay with the run they follow, when its font has them.
    assert_eq!(texts, [("Size ", true), ("\u{30c6}\u{30b9}\u{30c8} 12 ", false), ("A", true)]);
    let k = 5.0 / f64::from(own.metrics.cap_height);
    assert!((runs[0].scale - k).abs() < 1e-12);
    assert!((runs[1].scale - k * f64::from(own.units_per_em) / f64::from(other.units_per_em)).abs() < 1e-12);
    assert!(runs.iter().all(|r| r.origin == AT), "every run starts where the line does");
    // Along the whole line, one run after another.
    let end = |r: &TextRun| r.glyphs.last().map(|g| g.x + g.advance).unwrap();
    assert!((runs[1].glyphs[0].x - end(&runs[0])).abs() < 1e-9);
    assert!((runs[2].glyphs[0].x - end(&runs[1])).abs() < 1e-9);
    assert_eq!(runs.iter().map(|r| r.text.len()).sum::<usize>(), "Size \u{30c6}\u{30b9}\u{30c8} 12 A".len());
}

/// #42133: a symbol the text's font lacks is set in another font alone. The spaces, digits and
/// marks after it are back in the text's own font, also where the other font has them; only a letter
/// keeps them in its font.
#[test]
fn a_symbol_from_another_font_does_not_keep_the_digits_after_it() {
    let own_first = |text: &str| {
        let (runs, fonts) = set_mixed(text, None, "");
        let own = fonts.iter().find(|f| f.postscript_name.starts_with("Liberation")).map(|f| f.id);
        runs.into_iter().map(|r| (r.text, Some(r.font) == own)).collect::<Vec<_>>()
    };
    let expect = |parts: &[(&str, bool)]| parts.iter().map(|(text, own)| ((*text).to_owned(), *own)).collect::<Vec<_>>();
    assert_eq!(
        own_first("\u{2605} 11.00 \u{2605}\u{3012} 6.50"),
        expect(&[("\u{2605}", false), (" 11.00 ", true), ("\u{2605}\u{3012}", false), (" 6.50", true)])
    );
    assert_eq!(own_first("M6 \u{3012} 10"), expect(&[("M6 ", true), ("\u{3012}", false), (" 10", true)]));
    assert_eq!(own_first("\u{30c6}\u{2605} 12"), expect(&[("\u{30c6}\u{2605} 12", false)]), "a letter leads");
    assert_eq!(own_first("\u{2605}\u{30c6} 12"), expect(&[("\u{2605}\u{30c6} 12", false)]), "a letter follows the symbol");
}

/// Fonts of different units per em: the same em on paper.
#[test]
fn a_fallback_takes_the_em_of_the_text_font() {
    let (runs, fonts) = set_mixed("A\u{30c6}", Some("IBM Plex Mono"), "");
    let em = |run: &TextRun, units: u16| run.scale * f64::from(fonts.iter().find(|f| f.units_per_em == units).unwrap().units_per_em);
    assert!((em(&runs[0], 1000) - em(&runs[1], 2048)).abs() < 1e-12, "{runs:?}");
}

/// Beside a fallback the text's own font stays as it is alone, as sketch text sets it: no pair
/// closed up by a shaper's kerning.
#[test]
fn the_own_font_beside_a_fallback_is_set_as_it_is_alone() {
    let (alone, _) = set("AVAV", &TextStyle::default());
    let (runs, _) = set_mixed("AVAV\u{30c6}", None, "");
    assert_eq!(runs[0].glyphs, alone[0].glyphs);
}

#[test]
fn letter_spacing_goes_between_the_runs_too() {
    let style = TextStyle { letter_spacing: 0.5, ..TextStyle::default() };
    let (runs, _) = mixed(paper_text_in(&repo_fonts(), "A\u{30c6}B", None, "", AT, 5.0, 0.0, &style).unwrap().unwrap());
    assert_eq!(runs.len(), 3);
    let end = |r: &TextRun| r.glyphs.last().map(|g| g.x + g.advance).unwrap();
    assert!((runs[1].glyphs[0].x - end(&runs[0]) - 0.5).abs() < 1e-9);
    assert!((runs[2].glyphs[0].x - end(&runs[1]) - 0.5).abs() < 1e-9);
}

#[test]
fn alignment_counts_every_run_of_the_line() {
    // Spaced, and ending in the text's own font: the width stops at the last glyph's advance.
    let spaced = TextStyle { letter_spacing: 0.5, ..TextStyle::default() };
    let left = mixed(paper_text_in(&repo_fonts(), "\u{30c6}A", None, "", AT, 5.0, 0.0, &spaced).unwrap().unwrap()).0;
    let width = left[1].glyphs.last().map(|g| g.x + g.advance).unwrap();
    let style = TextStyle { align: TextAlign::Right, ..spaced };
    let (runs, _) = mixed(paper_text_in(&repo_fonts(), "\u{30c6}A", None, "", AT, 5.0, 0.0, &style).unwrap().unwrap());
    assert!((runs[0].origin.x - (AT.x - width)).abs() < 1e-9, "{:?}", runs[0].origin);
}

/// Pieces of one right-to-left stretch in different fonts stand in display order: the last first.
#[test]
fn fonts_within_a_right_to_left_stretch_stand_in_display_order() {
    let (runs, fonts) = set_mixed("\u{5d0}\u{30fb}\u{5d1}", Some("BIZ UDPGothic"), "");
    assert_eq!(fonts.len(), 2);
    let texts: Vec<&str> = runs.iter().map(|r| r.text.as_str()).collect();
    assert_eq!(texts, ["\u{5d1}", "\u{30fb}", "\u{5d0}"]);
    assert!(runs.iter().all(|r| r.rtl), "{runs:?}");
}

/// The text's own font is set as sketch text sets it, glyph by glyph, beside a run that falls back.
#[test]
fn the_own_fonts_run_stays_unshaped_beside_a_fallback() {
    let (alone, _) = set("office", &TextStyle::default());
    let (runs, _) = set_mixed("office\u{30c6}", None, "");
    assert_eq!(runs[0].glyphs, alone[0].glyphs);
}

/// A text wholly in fonts fallen back to lists only those.
#[test]
fn a_font_no_run_uses_isnt_listed() {
    let (_, fonts) = set_mixed("\u{30c6}", None, "");
    assert_eq!(fonts.len(), 1);
    assert!(fonts[0].postscript_name.starts_with("BIZ"), "{}", fonts[0].postscript_name);
}

#[test]
fn each_script_has_its_list() {
    let han = Han::Korean;
    for (ch, script) in [
        ('\u{5d0}', "Hebrew"),
        ('\u{fb1d}', "Hebrew"),
        ('\u{628}', "Arabic"),
        ('\u{fefc}', "Arabic"),
        ('\u{0915}', "Devanagari"),
        ('\u{a8e0}', "Devanagari"),
        ('\u{11b00}', "Devanagari"),
        ('\u{0995}', "Bengali"),
        ('\u{0a15}', "Gurmukhi"),
        ('\u{0a95}', "Gujarati"),
        ('\u{0b15}', "Oriya"),
        ('\u{0b95}', "Tamil"),
        ('\u{11fc0}', "Tamil"),
        ('\u{0c15}', "Telugu"),
        ('\u{0c95}', "Kannada"),
        ('\u{0d15}', "Malayalam"),
        ('\u{0d95}', "Sinhala"),
        ('\u{111e1}', "Sinhala"),
        ('\u{e01}', "Thai"),
        ('\u{0e81}', "Lao"),
        ('\u{1100}', "Hangul"),
        ('\u{d55c}', "Hangul"),
        ('\u{3042}', "Kana"),
        ('\u{ff66}', "Kana"),
        ('\u{4e2d}', "Han"),
        ('\u{3001}', "Han"),
        ('\u{20000}', "Han"),
        ('\u{416}', "Other text"),
    ] {
        assert_eq!(crate::fonts::fallback::script_name(ch, han).0, script, "{ch}");
    }
    assert_eq!(crate::fonts::fallback::script_name('\u{4e2d}', han).1, Some("Korean"));
    assert_eq!(crate::fonts::fallback::script_name('\u{3042}', han).1, None);
}

#[test]
fn indic_and_lao_lists_precede_directory_scan_and_name_the_script() {
    let cases = [
        ('\u{0915}', "NotoSansDevanagari-Regular.ttf", "Devanagari"),
        ('\u{0995}', "NotoSansBengali-Regular.ttf", "Bengali"),
        ('\u{0a15}', "NotoSansGurmukhi-Regular.ttf", "Gurmukhi"),
        ('\u{0a95}', "NotoSansGujarati-Regular.ttf", "Gujarati"),
        ('\u{0b15}', "NotoSansOriya-Regular.ttf", "Oriya"),
        ('\u{0b95}', "NotoSansTamil-Regular.ttf", "Tamil"),
        ('\u{0c15}', "NotoSansTelugu-Regular.ttf", "Telugu"),
        ('\u{0c95}', "NotoSansKannada-Regular.ttf", "Kannada"),
        ('\u{0d15}', "NotoSansMalayalam-Regular.ttf", "Malayalam"),
        ('\u{0d95}', "NotoSansSinhala-Regular.ttf", "Sinhala"),
        ('\u{0e81}', "NotoSansLao-Regular.ttf", "Lao"),
    ];
    let glyphs: Vec<_> = cases
        .iter()
        .map(|(ch, _, _)| crate::font_tests::Glyph { ch: *ch, advance: 600, contours: vec![crate::font_tests::block(0, 0, 500, 700)] })
        .collect();
    let bytes = crate::font_tests::build_font("Test Indic", &glyphs);
    for (ch, file, name) in cases {
        let folder = std::env::temp_dir().join(format!("solidcraft-fallback-indic-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("aaa.ttf"), &bytes).unwrap();
        std::fs::write(folder.join(file), &bytes).unwrap();
        let dirs = vec![folder.clone()];
        let answer = crate::fonts::fallback::answers(&[Query::new(&dirs, Han::SimplifiedChinese, false, false, ch)], true).unwrap().remove(0);
        assert_eq!(answer.map(|(path, _)| path.file_name().unwrap().to_string_lossy().into_owned()).as_deref(), Some(file), "{name}");
        let text = ch.to_string();
        assert_eq!(paper_fallback_notes(&dirs, "", "", [text.as_str()]), [format!("{name} set in Test Indic")]);
        let (runs, fonts) = mixed(paper_text_in(&dirs, &text, None, "", AT, 5.0, 0.0, &TextStyle::default()).unwrap().unwrap());
        assert_eq!(runs.len(), 1, "{name}");
        assert_eq!(fonts.len(), 1, "{name}");
        let _ = std::fs::remove_dir_all(&folder);
    }
    // Web has no bundled Indic or Lao fonts: refused with WEB_COVERS instead of returning FontPending.
    let e = paper_text_in(&[], "\u{0915}", None, "hi", AT, 5.0, 0.0, &TextStyle::default()).unwrap_err().to_string();
    assert!(e.contains("no glyph for") && e.contains(crate::fonts::fallback::WEB_COVERS), "{e}");
}

/// A font's bytes with its `OS/2` style saying bold.
fn emboldened(mut bytes: Vec<u8>) -> Vec<u8> {
    let tables = usize::from(u16::from_be_bytes([bytes[4], bytes[5]]));
    let os2 = (0..tables).map(|table| 12 + 16 * table).find(|&record| &bytes[record..record + 4] == b"OS/2").unwrap();
    let at = u32::from_be_bytes(bytes[os2 + 8..os2 + 12].try_into().unwrap()) as usize;
    // The low byte of `fsSelection`: bold on, regular off.
    bytes[at + 63] = (bytes[at + 63] | 0x20) & !0x40;
    bytes
}

/// The file the search finds for `ch` in a style, by its name.
fn styled(folder: &Folder, han: Han, bold: bool, italic: bool, ch: char) -> Option<String> {
    let answer = crate::fonts::fallback::answers(&[Query::new(&folder.dirs(), han, bold, italic, ch)], true).unwrap().remove(0);
    answer.map(|(path, _)| path.file_name().unwrap().to_string_lossy().into_owned())
}

/// `Sans-Bold.ttf` sorts before `Sans.ttf`: the last resort still takes the face in the style asked
/// for, and another one only when that is all there is.
#[test]
fn the_last_resort_takes_a_face_in_the_style_asked_for() {
    let folder = Folder::new("style", &["Sans.ttf"]);
    std::fs::write(folder.0.join("Sans-Bold.ttf"), emboldened(gothic())).unwrap();
    assert_eq!(folder.found(Han::SimplifiedChinese, 'A').as_deref(), Some("Sans.ttf"));
    // No italic face: the upright Regular is nearer than the Bold that sorts first.
    assert_eq!(styled(&folder, Han::SimplifiedChinese, false, true, 'A').as_deref(), Some("Sans.ttf"));
    assert_eq!(styled(&folder, Han::SimplifiedChinese, true, true, 'A').as_deref(), Some("Sans-Bold.ttf"));
    let bold = Folder::new("style-bold-only", &[]);
    std::fs::write(bold.0.join("Sans-Bold.ttf"), emboldened(gothic())).unwrap();
    assert_eq!(bold.found(Han::SimplifiedChinese, 'A').as_deref(), Some("Sans-Bold.ttf"));
}

/// Linux's Noto Sans CJK is on the Hangul list: without it the search took the collection that
/// sorts first, the Bold one.
#[test]
fn hangul_is_set_from_noto_sans_cjk_regular() {
    let folder = Folder::new("noto-cjk", &[]);
    let korean = std::fs::read(repo_font("noto-sans-kr/NotoSansKR-Regular.otf")).unwrap();
    std::fs::write(folder.0.join("NotoSansCJK-Bold.ttc"), emboldened(korean.clone())).unwrap();
    std::fs::write(folder.0.join("NotoSansCJK-Regular.ttc"), korean).unwrap();
    assert_eq!(folder.found(Han::Korean, '\u{d55c}').as_deref(), Some("NotoSansCJK-Regular.ttc"));
    assert_eq!(styled(&folder, Han::Korean, true, false, '\u{d55c}').as_deref(), Some("NotoSansCJK-Bold.ttc"));
    assert_eq!(styled(&folder, Han::Korean, true, true, '\u{d55c}').as_deref(), Some("NotoSansCJK-Bold.ttc"));
}

/// A right-to-left line in a font with no Hebrew: its letters come from one that has them, shaped,
/// with their points, and the runs stand in display order.
#[test]
fn a_right_to_left_run_falls_back_shaped_and_in_display_order() {
    let line = "ab \u{5e9}\u{5c1}\u{5b8}\u{5dc}\u{5d5}\u{5b9}\u{5dd} cd";
    let (runs, fonts) = set_mixed(line, Some("IBM Plex Mono"), "");
    assert_eq!(fonts.len(), 2);
    let hebrew = runs.iter().find(|r| r.text.contains('\u{5e9}')).unwrap();
    assert!(hebrew.rtl);
    assert!(hebrew.clusters.len() < hebrew.text.chars().count(), "marks in their letters' clusters: {:?}", hebrew.clusters);
    let xs: Vec<f64> = runs.iter().map(|r| r.glyphs[0].x).collect();
    assert!(xs.windows(2).all(|w| w[0] < w[1]), "left to right along the line: {xs:?}");
    assert_eq!(runs.first().unwrap().text, "ab ");
    assert_eq!(runs.last().unwrap().text, "cd");
}

#[test]
fn hindi_text_on_paper_shapes_conjuncts_and_matras() {
    let families = ["Nirmala UI", "Mangal", "Noto Sans Devanagari", "Kohinoor Devanagari", "Lohit Devanagari"];
    let Some(family) = families.iter().copied().find(|name| font_data(Some(name)).is_ok()) else {
        return;
    };
    let line = "नमस्ते दुनिया क्षि क्रि त्र";
    let (runs, fonts) = paper_text(line, Some(family), "hi", AT, 5.0, 0.0, &TextStyle::default()).unwrap().unwrap();
    assert_eq!(runs.len(), 1);
    assert!(!runs[0].rtl);
    assert!(
        runs[0].glyphs.len() < line.chars().count(),
        "{family}: expected shaped Hindi glyphs ({} < {})",
        runs[0].glyphs.len(),
        line.chars().count()
    );
    assert!(runs[0].clusters.len() < line.chars().count(), "{family}: conjuncts/matras merge clusters: {:?}", runs[0].clusters);
    assert_eq!(fonts.len(), 1);
    scene(&runs, &fonts[0]).validate().unwrap();
}

/// A line its own font has all of is set as it always was, even beside one that falls back.
#[test]
fn a_line_with_nothing_lacking_is_set_as_before() {
    let (alone, _) = set("Size", &TextStyle::default());
    let (runs, _) = set_mixed("Size\n\u{30c6}", None, "");
    assert_eq!(runs[0].glyphs, alone[0].glyphs);
    assert_eq!(runs[0].clusters, alone[0].clusters);
}

/// A mark stays in its letter's font: one that font lacks is refused, not set apart.
#[test]
fn a_mark_never_leaves_its_letter() {
    let e = paper_text_in(&repo_fonts(), "\u{30c6}\u{5b8}", None, "", AT, 5.0, 0.0, &TextStyle::default()).unwrap_err().to_string();
    assert!(e.contains("no glyph for '\\u{5b8}'"), "{e}");
}

#[test]
fn han_takes_the_drawings_language_then_what_the_text_shows() {
    for (language, text, han) in [
        ("ja", "\u{4e2d}", Han::Japanese),
        ("ja-JP", "\u{4e2d}", Han::Japanese),
        ("ko", "\u{4e2d}", Han::Korean),
        ("zh", "\u{4e2d}", Han::SimplifiedChinese),
        ("zh-Hans", "\u{4e2d}", Han::SimplifiedChinese),
        ("zh-TW", "\u{4e2d}", Han::TraditionalChinese),
        ("zh-Hant-HK", "\u{4e2d}", Han::TraditionalChinese),
        ("zh_hk", "\u{4e2d}", Han::TraditionalChinese),
        ("en", "\u{4e2d}\u{30c6}", Han::Japanese),
        ("", "\u{4e2d}\u{d55c}", Han::Korean),
        ("de", "\u{4e2d}", Han::SimplifiedChinese),
        // The language wins over what the text shows.
        ("zh", "\u{4e2d}\u{30c6}", Han::SimplifiedChinese),
    ] {
        assert_eq!(Han::of(language, text), han, "{language} {text}");
    }
}

/// The script's list comes before the rest, in the list's order and by the language; then the first
/// file in sorted order.
#[test]
fn the_list_is_tried_first_then_the_first_file_in_order() {
    let both = Folder::new("list", &["aaa.ttf", "msyh.ttc", "msgothic.ttc", "msjh.ttc"]);
    assert_eq!(both.found(Han::Japanese, '\u{4e2d}').as_deref(), Some("msgothic.ttc"));
    assert_eq!(both.found(Han::SimplifiedChinese, '\u{4e2d}').as_deref(), Some("msyh.ttc"));
    assert_eq!(both.found(Han::TraditionalChinese, '\u{4e2d}').as_deref(), Some("msjh.ttc"));
    assert_eq!(both.found(Han::SimplifiedChinese, '\u{30c6}').as_deref(), Some("msgothic.ttc"), "kana is Japanese whatever the language");
    assert_eq!(both.found(Han::Japanese, 'A').as_deref(), Some("aaa.ttf"), "a script with no list goes straight to the rest");
    let lacking = Folder::new("lacking", &["malgun.ttf"]);
    assert_eq!(lacking.found(Han::Korean, '\u{d55c}'), None, "a known file without the character is no answer");
    let rest = Folder::new("rest", &["c.ttf", "b.ttf"]);
    assert_eq!(rest.found(Han::Japanese, '\u{30c6}').as_deref(), Some("b.ttf"));
}

/// A known file that can't be read as a font doesn't end the list.
#[test]
fn a_broken_known_file_is_passed_over() {
    let folder = Folder::new("broken", &["aaa.ttf", "msgothic.ttc"]);
    std::fs::write(folder.0.join("meiryo.ttc"), b"not a font").unwrap();
    assert_eq!(folder.found(Han::Japanese, '\u{30c6}').as_deref(), Some("msgothic.ttc"));
}

/// A file with a character it can't draw isn't an answer: a bitmap face, as an emoji font is.
#[test]
fn a_face_with_no_outlines_is_passed_over() {
    let folder = Folder::new("bitmap", &["b.ttf"]);
    let mut bitmap = gothic();
    without(&mut bitmap, b"glyf");
    std::fs::write(folder.0.join("a.ttf"), bitmap).unwrap();
    assert_eq!(folder.found(Han::Japanese, '\u{30c6}').as_deref(), Some("b.ttf"));
}

/// "None has it" is kept for the process, as an answer is: no second search of every font.
#[test]
fn a_miss_is_kept() {
    let folder = Folder::new("miss", &[]);
    assert_eq!(folder.found(Han::Japanese, '\u{30c6}'), None);
    std::fs::write(folder.0.join("a.ttf"), gothic()).unwrap();
    assert_eq!(folder.found(Han::Japanese, '\u{30c6}'), None);
    assert_eq!(folder.found(Han::Japanese, '\u{30b9}').as_deref(), Some("a.ttf"), "another character is another search");
}

/// What the window's way in `now` gives once the search has answered, failing the test if it hasn't
/// in 120 s.
fn answered<T>(now: impl Fn() -> std::result::Result<T, SketchError>) -> std::result::Result<T, SketchError> {
    let started = std::time::Instant::now();
    loop {
        match now() {
            Err(SketchError::FontPending) => assert!(started.elapsed().as_secs() < 120, "the search never answered"),
            other => return other,
        }
        std::thread::yield_now();
    }
}

/// Measuring lines for the window searches no more than setting text does: pending until the search
/// answers, then the lines the waiting way in measures.
#[test]
fn the_windows_lines_wait_for_no_search() {
    let folder = Folder::new("lines-now", &["a.ttf"]);
    let dirs = folder.dirs();
    let plain = TextStyle::default();
    let now = || paper_lines_now(&dirs, "A \u{30c6}", None, "", 5.0, Some(4.0), &plain);
    assert!(matches!(now(), Err(SketchError::FontPending)));
    assert!(paper_lines_now(&dirs, "A", None, "", 5.0, None, &plain).is_ok(), "nothing to fall back to is never pending");
    let answer = answered(now);
    let waited = paper_lines_in(&dirs, "A \u{30c6}", None, "", 5.0, Some(4.0), &plain).unwrap();
    assert_eq!(answer.unwrap().lines, waited.lines);
}

/// When a font worker cannot start, the caller searches the batch itself while it still owns the hold.
#[test]
fn an_inline_font_search_returns_while_its_answer_is_held() {
    use crate::fonts::fallback::{answered, answers, answers_with_worker, gate};

    let folder = Folder::new("held-inline", &["a.ttf"]);
    let query = |ch| Query::new(&folder.dirs(), Han::Japanese, false, false, ch);
    let held = '\u{30f9}';
    let queries = [query(held), query('A')];
    let face = Some((folder.0.join("a.ttf"), 0));
    let hold = gate::hold(held);

    let pending = answers_with_worker(&queries, false, || Err(std::io::ErrorKind::WouldBlock.into()));
    assert_eq!(pending, None);
    assert_eq!(answers(&queries, false), None);
    assert_eq!(answers(&queries, true), Some(vec![face.clone(), face.clone()]));
    assert_eq!(answers(&queries[1..], false), Some(vec![face.clone()]));
    assert_eq!(answered(&queries[0]), None);
    drop(hold);
    assert_eq!(answers(&queries, false), Some(vec![face.clone(), face]));
}

/// A search that stops part-way (a panic on its thread) leaves nothing waiting: what it held is
/// answered as a miss, and a character asked for while it ran is searched next, not missed.
#[test]
fn a_search_that_stops_part_way_leaves_nothing_waiting() {
    use crate::fonts::fallback::{Running, answers};
    let folder = Folder::new("stopped", &["a.ttf"]);
    let dirs = folder.dirs();
    let held = Query::new(&dirs, Han::Japanese, false, false, '\u{30c6}');
    let next = Query::new(&dirs, Han::Japanese, false, false, '\u{30b9}');
    let stopped = std::thread::spawn({
        let (held, next) = (held.clone(), next.clone());
        move || {
            let mut running = Running::start();
            running.held = vec![held];
            // Asked while the search runs, so it waits for it (the stop below is this thread's end, so
            // nothing here is asserted).
            let _ = answers(std::slice::from_ref(&next), false);
            std::panic::panic_any("a search stopped part-way")
        }
    });
    assert!(stopped.join().is_err());
    assert_eq!(answers(std::slice::from_ref(&held), false), Some(vec![None]), "a miss, not waiting");
    let started = std::time::Instant::now();
    let found = loop {
        match answers(std::slice::from_ref(&next), false) {
            Some(found) => break found,
            None => assert!(started.elapsed().as_secs() < 120, "nothing searched again"),
        }
        std::thread::yield_now();
    };
    assert_eq!(found[0].as_ref().and_then(|(path, _)| path.file_name()).map(|name| name.to_string_lossy().into_owned()).as_deref(), Some("a.ttf"));
}

/// The window's way in never searches: it says the fonts are being looked for until they are found.
#[test]
fn the_windows_way_in_waits_for_no_search() {
    let folder = Folder::new("thread", &["a.ttf"]);
    let dirs = folder.dirs();
    let plain = TextStyle::default();
    let now = || paper_text_now(&dirs, "A\u{30c6}", None, "", AT, 5.0, 0.0, &plain);
    assert!(matches!(now(), Err(SketchError::FontPending)));
    // Nothing to fall back to is never pending.
    assert!(paper_text_now(&dirs, "A", None, "", AT, 5.0, 0.0, &plain).unwrap().is_some());
    let answer = answered(now);
    let (runs, fonts) = mixed(answer.unwrap().unwrap());
    assert_eq!((runs.len(), fonts.len()), (2, 2));
}

/// A sheet's texts take one of three outcomes, the same rule whichever way in: asking is pending
/// until the search answers, then sets what waiting sets; waiting is never pending; a character no
/// font has is refused with why.
#[test]
fn a_sheets_text_is_set_pending_or_refused() {
    let folder = Folder::new("outcomes", &["a.ttf"]);
    let (asking, waiting) = (PaperFonts::in_dirs(folder.dirs(), "", "", false), PaperFonts::in_dirs(folder.dirs(), "", "", true));
    let plain = TextStyle::default();
    assert!(matches!(Outcome::from(asking.lines("A \u{30c6}", 5.0, None, &plain)), Outcome::Pending));
    let Outcome::Set(asked) = Outcome::from(answered(|| asking.lines("A \u{30c6}", 5.0, None, &plain))) else { panic!("not set") };
    let Outcome::Set(waited) = Outcome::from(waiting.lines("A \u{30c6}", 5.0, None, &plain)) else { panic!("not set") };
    assert_eq!(asked.lines, waited.lines);
    let set = |text: std::result::Result<Option<(Vec<TextRun>, Vec<Font>)>, SketchError>| match Outcome::from(text) {
        Outcome::Set(Some((runs, _))) => runs.len(),
        _ => 0,
    };
    assert_eq!(set(answered(|| asking.text("A\u{30c6}", AT, 5.0, 0.0, &plain))), 2);
    assert_eq!(set(waiting.text("A\u{30c6}", AT, 5.0, 0.0, &plain)), 2);
    let refused = |text: std::result::Result<Option<(Vec<TextRun>, Vec<Font>)>, SketchError>| match Outcome::from(text) {
        Outcome::Refused(why) => why,
        _ => String::new(),
    };
    assert!(refused(answered(|| asking.text("Size \u{1200}", AT, 5.0, 0.0, &plain))).contains("no glyph for '\u{1200}'"));
    assert!(refused(waiting.text("Size \u{1200}", AT, 5.0, 0.0, &plain)).contains("no glyph for '\u{1200}'"));
}

#[test]
fn a_font_fallen_back_to_takes_its_nearest_style() {
    // BIZ UDPGothic has no italic and no bold: it leans, and bold isn't refused for it.
    let style = TextStyle { italic: true, ..TextStyle::default() };
    let (runs, _) = mixed(paper_text_in(&repo_fonts(), "A\u{30c6}", None, "", AT, 5.0, 0.0, &style).unwrap().unwrap());
    assert!(runs.iter().all(|r| r.slant > 0.0), "{runs:?}");
    // Each font's own: a chosen face that is italic doesn't lean, the one fallen back to does.
    let leaning = Folder::new("italic", &["a.ttf"]);
    let mut mono = std::fs::read(repo_font("ibm-plex-mono/IBMPlexMono-Regular.ttf")).unwrap();
    os2(&mut mono, 62, 0x01);
    std::fs::write(leaning.0.join("mono.ttf"), mono).unwrap();
    let (runs, _) = mixed(paper_text_in(&leaning.dirs(), "A\u{30c6}", Some("IBM Plex Mono"), "", AT, 5.0, 0.0, &style).unwrap().unwrap());
    assert_eq!(runs[0].slant, 0.0);
    assert!(runs[1].slant > 0.0);
    let bold = TextStyle { bold: true, ..TextStyle::default() };
    // A bold face to choose: IBM Plex Mono, marked bold in its OS/2 fsSelection.
    let folder = Folder::new("bold", &["a.ttf"]);
    let mut mono = std::fs::read(repo_font("ibm-plex-mono/IBMPlexMono-Regular.ttf")).unwrap();
    os2(&mut mono, 62, 0x20);
    std::fs::write(folder.0.join("mono.ttf"), mono).unwrap();
    let (runs, fonts) = mixed(paper_text_in(&folder.dirs(), "A\u{30c6}", Some("IBM Plex Mono"), "", AT, 5.0, 0.0, &bold).unwrap().unwrap());
    assert_eq!((runs.len(), fonts.len()), (2, 2));
}

#[test]
fn the_status_names_what_fell_back_and_looks_for_nothing() {
    let folder = Folder::new("notes", &["a.ttf"]);
    let dirs = folder.dirs();
    // Nothing searched yet: nothing to say, and nothing was looked for.
    assert!(paper_fallback_notes(&dirs, "", "ja", ["\u{4e2d}\u{30c6}"]).is_empty());
    assert_eq!(folder.found(Han::Japanese, '\u{4e2d}').as_deref(), Some("a.ttf"));
    assert_eq!(folder.found(Han::Japanese, '\u{30c6}').as_deref(), Some("a.ttf"));
    assert_eq!(
        paper_fallback_notes(&dirs, "", "ja", ["A\u{4e2d}\u{30c6}", "B"]),
        ["Han set in BIZ UDPGothic for Japanese", "Kana set in BIZ UDPGothic"]
    );
}

#[test]
fn hole_callout_symbols_are_searchable_paper_text_without_installed_fonts() {
    let callout = "⌴ ⌀12 ↧ 4\n⌵ ⌀10 × 90°";
    let style = TextStyle::default();
    let (runs, fonts) = mixed(paper_text_in(&[], callout, None, "", AT, 5.0, 0.0, &style).unwrap().unwrap());
    let symbols = fonts.iter().find(|font| font.postscript_name == "SolidCraftDrawingSymbols").unwrap();
    assert_eq!(symbols.embed, Embed::Subset);
    assert_eq!(symbols.glyphs.len(), 4);
    assert!(symbols.glyphs.values().all(|glyph| !glyph.outline.is_empty()));
    let text: String = runs.iter().filter(|run| run.font == symbols.id).map(|run| run.text.as_str()).collect();
    assert_eq!(text, "⌴⌀↧⌵⌀");
    assert!(fonts.iter().any(|font| font.family == "Liberation Sans"));
}

#[test]
fn diameter_needs_no_font_search_and_keeps_the_letter_o_with_stroke_distinct() {
    let folder = Folder::new("diameter", &[]);
    let (runs, fonts) = mixed(paper_text_now(&folder.dirs(), "Ø ⌀12", None, "", AT, 5.0, 0.0, &TextStyle::default()).unwrap().unwrap());
    let symbols = fonts.iter().find(|font| font.postscript_name == "SolidCraftDrawingSymbols").unwrap();
    let text: String = runs.iter().filter(|run| run.font == symbols.id).map(|run| run.text.as_str()).collect();
    assert_eq!(text, "⌀");
    assert_eq!(runs.iter().map(|run| run.text.as_str()).collect::<String>(), "Ø ⌀12");
}

/// No font folders, as in the browser: each script the web covers waits for its own font, is set by
/// it once it comes, and is refused by name while its fetch has failed. Han takes the font of whose
/// Han the text wants, as on the desktop. A text in two scripts waits for both. The one test, as the
/// fonts' state is the process's.
#[test]
fn on_the_web_each_script_waits_for_its_own_font() {
    use crate::fonts::fallback::{WEB_COVERS, WebFont, provide_web_font, web_font_failed, web_fonts_wanted};
    let plain = TextStyle::default();
    let set = |text: &str, language: &str| paper_text_in(&[], text, None, language, AT, 5.0, 0.0, &plain);
    let pending = |text: &str, language: &str| matches!(set(text, language), Err(SketchError::FontPending));
    let refused = |text: &str, language: &str| set(text, language).unwrap_err().to_string();
    // The font each run is set in, by its PostScript name, in the runs' order.
    let fonts_of = |text: &str, language: &str| {
        let (runs, fonts) = mixed(set(text, language).unwrap().unwrap());
        runs.iter().map(|run| fonts.iter().find(|f| f.id == run.font).unwrap().postscript_name.clone()).collect::<Vec<_>>()
    };
    let provide = |font: WebFont| {
        let asset = if font == WebFont::Japanese { "biz-udp-gothic/BIZUDPGothic-Regular.ttf" } else { font.file() };
        provide_web_font(font, std::fs::read(repo_font(asset)).unwrap());
    };
    // A script the web has no font for asks for nothing, and text its own font sets neither.
    let e = refused("\u{e01}", "");
    assert!(e.contains("no glyph for") && e.contains(WEB_COVERS), "{e}");
    assert!(set("A", "").unwrap().is_some());
    assert!(web_fonts_wanted().is_empty());

    // Arabic and Hangul in one text wait for both fonts, whichever way it's asked.
    let both = "\u{644}\u{648}\u{62d} \u{d55c}";
    assert!(pending(both, ""));
    assert_eq!(web_fonts_wanted(), [WebFont::Korean, WebFont::Arabic]);
    assert!(matches!(paper_text_now(&[], both, None, "", AT, 5.0, 0.0, &plain), Err(SketchError::FontPending)));
    assert!(paper_fallback_notes(&[], "", "", [both]).is_empty(), "nothing to say yet");
    provide(WebFont::Korean);
    assert!(pending(both, ""), "still waiting for the Arabic font");
    assert_eq!(web_fonts_wanted(), [WebFont::Arabic]);
    // Its fetch failed: the Arabic is refused by name, and the Hangul alone sets.
    web_font_failed(WebFont::Arabic);
    assert!(web_fonts_wanted().is_empty());
    let e = refused(both, "");
    assert!(e.contains("'\u{644}'") && !e.contains("'\u{d55c}'") && e.contains(WEB_COVERS), "{e}");
    assert_eq!(fonts_of("\u{d55c}", ""), ["NotoSansKR-Regular"]);
    // It came (a later try): both set, the Arabic from right to left.
    provide(WebFont::Arabic);
    let (runs, fonts) = mixed(set(both, "").unwrap().unwrap());
    let arabic = fonts.iter().find(|f| f.postscript_name == "NotoSansArabic-Regular").unwrap();
    assert!(runs.iter().filter(|run| run.font == arabic.id).all(|run| run.rtl), "{runs:?}");
    let mut names = fonts_of(both, "");
    names.sort();
    names.dedup();
    assert_eq!(names, ["NotoSansArabic-Regular", "NotoSansKR-Regular"]);
    assert_eq!(paper_fallback_notes(&[], "", "", [both]), ["Arabic set in Noto Sans Arabic", "Hangul set in Noto Sans KR"]);

    // Han by the drawing's language: Chinese simplified or traditional, Japanese, and with no
    // language, the simplified Chinese a desktop picks too. Kana is Japanese's.
    let han =
        [("zh", WebFont::SimplifiedChinese), ("zh-TW", WebFont::TraditionalChinese), ("ja", WebFont::Japanese), ("en", WebFont::SimplifiedChinese)];
    for (language, _) in han {
        assert!(pending("\u{4e2d}", language), "{language}");
    }
    assert!(pending("\u{30c6}", ""));
    assert_eq!(web_fonts_wanted(), [WebFont::Japanese, WebFont::SimplifiedChinese, WebFont::TraditionalChinese]);
    // The Japanese fetch failed: its Han and kana are refused by name; Chinese still waits.
    web_font_failed(WebFont::Japanese);
    assert!(refused("\u{30c6}", "").contains(WEB_COVERS));
    assert!(pending("\u{4e2d}", "zh"));
    for font in [WebFont::Japanese, WebFont::SimplifiedChinese, WebFont::TraditionalChinese] {
        provide(font);
    }
    assert!(web_fonts_wanted().is_empty());
    let names = |font: WebFont| match font {
        WebFont::Japanese => "BIZUDPGothic-Regular",
        WebFont::SimplifiedChinese => "NotoSansSC-Regular",
        WebFont::TraditionalChinese => "NotoSansTC-Regular",
        WebFont::Korean => "NotoSansKR-Regular",
        WebFont::Arabic => "NotoSansArabic-Regular",
    };
    for (language, font) in han {
        assert_eq!(fonts_of("A\u{4e2d}", language)[1], names(font), "{language}");
    }
    assert_eq!(fonts_of("\u{30c6}", "")[0], names(WebFont::Japanese));
    assert_eq!(paper_fallback_notes(&[], "", "zh-TW", ["\u{4e2d}"]), ["Han set in Noto Sans TC for traditional Chinese"]);
}

/// The same text and fonts give the same runs and fonts, however the answers came.
#[test]
fn the_same_text_sets_the_same() {
    let text = "Size \u{4e2d}\u{6587} \u{5e9}\u{5dc}\u{5d5}\u{5dd} 12";
    let first = set_mixed(text, Some("IBM Plex Mono"), "ja");
    let again = set_mixed(text, Some("IBM Plex Mono"), "ja");
    assert_eq!(first.0, again.0);
    assert_eq!(
        first.1.iter().map(|f| (f.id, f.glyphs.len())).collect::<Vec<_>>(),
        again.1.iter().map(|f| (f.id, f.glyphs.len())).collect::<Vec<_>>()
    );
}

/// Random lines mixing what each font has: set into runs a scene accepts, every byte in a run, or
/// refused by name, never a panic.
#[test]
fn fuzz_fallback_is_a_scene_or_a_refusal() {
    let chars: Vec<char> = "Ab9 .(-\n\u{5e9}\u{5dc}\u{5b8}\u{5c1}\u{301}\u{200d}\u{30c6}\u{30b9}\u{4e2d}\u{3001}\u{d55c}\t".chars().collect();
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    for _ in 0..300 {
        let text: String = (0..next(24)).map(|_| chars[next(chars.len())]).collect();
        let family = [None, Some("IBM Plex Mono"), Some("BIZ UDPGothic")][next(3)];
        let style = TextStyle { italic: next(2) == 0, letter_spacing: [0.0, 0.5, -0.3][next(3)], ..TextStyle::default() };
        match paper_text_in(&repo_fonts(), &text, family, ["", "ja", "zh-TW"][next(3)], AT, 2.5 + next(4) as f64, 0.5, &style) {
            Ok(Some(set)) => {
                let (runs, _) = mixed(set);
                let bytes = text.bytes().filter(|b| *b != b'\n').count();
                assert_eq!(runs.iter().map(|r| r.text.len()).sum::<usize>(), bytes, "{text:?}");
            }
            Ok(None) => assert!(text.chars().all(|c| c == '\n'), "{text:?}"),
            Err(SketchError::Invalid(why)) => assert!(why.contains("no glyph for"), "{text:?}: {why}"),
            Err(e) => panic!("{text:?}: {e}"),
        }
    }
}

#[test]
fn a_family_is_found_by_name_among_the_installed_fonts() {
    let (runs, font) = set_in("Title 12", "ibm plex mono");
    let file = std::fs::read(repo_font("ibm-plex-mono/IBMPlexMono-Regular.ttf")).unwrap();
    let id: [u8; 32] = Sha256::new().chain_update(&file).chain_update(0u32.to_le_bytes()).finalize().into();
    assert_eq!((font.postscript_name.as_str(), font.id), ("IBMPlexMono-Regular", id));
    assert!(*font.bytes == *file, "the file's own bytes");
    assert!(font.metrics.flags.fixed_pitch && !font.metrics.flags.serif);
    scene(&runs, &font).validate().unwrap();
    assert_eq!(paper_font_note(&repo_fonts(), "IBM Plex Mono"), None);
    // Japanese in a Japanese family; the built-in font has no glyph for it.
    let (runs, font) = set_in("図面 A3", "BIZ UDPGothic");
    assert_eq!(font.postscript_name, "BIZUDPGothic-Regular");
    scene(&runs, &font).validate().unwrap();
    // The same text in the same font is the same runs and font, every time.
    assert_eq!(set_in("図面 A3", "BIZ UDPGothic"), (runs, font));
}

#[test]
fn a_family_paper_cant_use_is_set_in_the_built_in_font_and_named() {
    let builtin = set("Title", &TextStyle::default());
    for (family, note) in [
        ("Futura", "Futura isn't on this computer: set in Liberation Sans"),
        ("Liberation Serif", "Liberation Serif isn't on this computer: set in Liberation Sans"),
    ] {
        assert_eq!(set_in("Title", family), builtin, "{family}");
        assert_eq!(paper_font_note(&repo_fonts(), family).as_deref(), Some(note));
    }
    for family in ["", " ", "Liberation Sans", "liberation-sans"] {
        assert_eq!(paper_font_note(&repo_fonts(), family), None, "{family:?}");
    }
}

/// A font collection of `files`, one face each, in order: each file's table directory and tables
/// as they are, after the collection's header, their offsets moved to match.
fn collection(files: &[Vec<u8>]) -> Vec<u8> {
    let mut starts = Vec::new();
    let mut at = 12 + 4 * files.len();
    for file in files {
        starts.push(at);
        at += file.len().next_multiple_of(4);
    }
    let mut out = [*b"ttcf", 0x0001_0000u32.to_be_bytes(), (files.len() as u32).to_be_bytes()].concat();
    out.extend(starts.iter().flat_map(|&s| (s as u32).to_be_bytes()));
    for (file, &start) in files.iter().zip(&starts) {
        let mut file = file.clone();
        for r in (0..usize::from(u16::from_be_bytes([file[4], file[5]]))).map(|i| 12 + 16 * i) {
            let offset = u32::from_be_bytes(file[r + 8..r + 12].try_into().unwrap()) + start as u32;
            file[r + 8..r + 12].copy_from_slice(&offset.to_be_bytes());
        }
        file.resize(file.len().next_multiple_of(4), 0);
        out.extend(file);
    }
    out
}

/// A font's family is its own face's (#4890, for a DXF text style): in a collection the face's, not
/// the first one's, also when text is set in it by family; two faces of one family share it and
/// keep their own ids; the typographic family comes before the family; a face with no names has
/// none.
#[test]
fn a_fonts_family_is_its_own_faces() {
    let read = |file: &str| std::fs::read(repo_font(file)).unwrap();
    let mono = read("ibm-plex-mono/IBMPlexMono-Regular.ttf");
    // The collection alone in its folder: a family is looked for there.
    let folder = Patched::new("collection", |_| {});
    std::fs::remove_file(folder.0.join("patched.ttf")).unwrap();
    let path = folder.0.join("three.ttc");
    std::fs::write(&path, collection(&[read("liberation-sans/LiberationSans-Regular.ttf"), mono.clone(), mono])).unwrap();
    let face = |index: u32| {
        let mut data = font_data(Some(&path.to_string_lossy())).unwrap();
        data.index = index;
        super::admit(&data).unwrap()
    };
    let [sans, first, second] = [0, 1, 2].map(face);
    assert_eq!([sans.family.as_str(), &first.family, &second.family], ["Liberation Sans", "IBM Plex Mono", "IBM Plex Mono"]);
    assert!(sans.id != first.id && first.id != second.id);
    let set = paper_text_in(std::slice::from_ref(&folder.0), "Title", Some("IBM Plex Mono"), "", AT, 5.0, 0.0, &TextStyle::default());
    let (_, font) = one(set.unwrap().unwrap());
    assert_eq!((font.face, font.family.as_str(), font.id), (1, "IBM Plex Mono", first.id));
    // The subfamily's record renamed the typographic family's: it comes first.
    let typographic = Patched::new("typographic-family", |b| {
        let at = table(b, b"name");
        for i in 0..usize::from(u16::from_be_bytes([b[at + 2], b[at + 3]])) {
            let id = at + 6 + 12 * i + 6;
            if u16::from_be_bytes([b[id], b[id + 1]]) == 2 {
                b[id..id + 2].copy_from_slice(&16u16.to_be_bytes());
            }
        }
    });
    assert_eq!(typographic.admitted().unwrap().family, "Regular");
    assert_eq!(Patched::new("no-names", |b| without(b, b"name")).admitted().unwrap().family, "");
}

/// IBM Plex Mono's file with `patch` applied, alone in a folder of its own, removed at the end of
/// the test.
struct Patched(PathBuf);

impl Patched {
    fn new(name: &str, patch: impl FnOnce(&mut Vec<u8>)) -> Patched {
        let mut bytes = std::fs::read(repo_font("ibm-plex-mono/IBMPlexMono-Regular.ttf")).unwrap();
        patch(&mut bytes);
        let dir = std::env::temp_dir().join(format!("solidcraft-paper-fonts-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("patched.ttf"), bytes).unwrap();
        Patched(dir)
    }

    /// The face admitted for paper, or why it isn't.
    fn admitted(&self) -> std::result::Result<Font, String> {
        super::admit(&font_data(Some(&self.0.join("patched.ttf").to_string_lossy())).unwrap())
    }
}

impl Drop for Patched {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Where table `tag`'s record is in a font file's table directory.
fn record(bytes: &[u8], tag: &[u8; 4]) -> usize {
    let tables = usize::from(u16::from_be_bytes([bytes[4], bytes[5]]));
    (0..tables).map(|i| 12 + 16 * i).find(|&r| &bytes[r..r + 4] == tag).unwrap()
}

/// Where table `tag` starts in a font file.
fn table(bytes: &[u8], tag: &[u8; 4]) -> usize {
    let r = record(bytes, tag);
    u32::from_be_bytes(bytes[r + 8..r + 12].try_into().unwrap()) as usize
}

/// The font file without table `tag`: its record renamed, so no reader finds it.
fn without(bytes: &mut [u8], tag: &[u8; 4]) {
    let r = record(bytes, tag);
    bytes[r..r + 4].copy_from_slice(b"zzzz");
}

/// The font file with its OS/2 `field` (a 16-bit field at that byte) set to `value`.
fn os2(bytes: &mut [u8], field: usize, value: u16) {
    let at = table(bytes, b"OS/2") + field;
    bytes[at..at + 2].copy_from_slice(&value.to_be_bytes());
}

/// The font file with table `tag` in the place of its `post` table, which is long enough.
fn with_table(bytes: &mut [u8], tag: &[u8; 4], data: &[u8]) {
    let (r, at) = (record(bytes, b"post"), table(bytes, b"post"));
    bytes[at..at + data.len()].copy_from_slice(data);
    bytes[r + 12..r + 16].copy_from_slice(&(data.len() as u32).to_be_bytes());
    bytes[r..r + 4].copy_from_slice(tag);
}

/// The font file with its first `count` glyphs advancing `width`.
fn advances(bytes: &mut [u8], count: usize, width: u16) {
    let at = table(bytes, b"hmtx");
    (0..count).for_each(|g| bytes[at + 4 * g..at + 4 * g + 2].copy_from_slice(&width.to_be_bytes()));
}

/// A variable face is set at its default instance, which is what a PDF draws.
#[test]
fn a_variable_face_is_set_at_its_default_instance() {
    let (runs, font) = set_in("Title 12", "IBM Plex Sans");
    let face = ttf_parser::Face::parse(&font.bytes, 0).unwrap();
    assert!(face.is_variable() && font.postscript_name.starts_with("IBMPlexSans"), "{}", font.postscript_name);
    let t = face.glyph_index('T').unwrap();
    assert_eq!(font.glyphs[&t.0].advance, face.glyph_hor_advance(t).unwrap(), "the default instance's advance");
    scene(&runs, &font).validate().unwrap();
    assert_eq!(paper_font_note(&repo_fonts(), "IBM Plex Sans"), None);
}

/// #42134: a variable face whose default instance is its thinnest (as Windows ships Noto Sans JP)
/// is set on paper at Regular on its weight axis, not at that default.
#[test]
fn a_variable_face_with_a_thin_default_is_set_regular() {
    let mut bytes = std::fs::read(repo_font("ibm-plex-sans/IBMPlexSans-Variable.ttf")).unwrap();
    let fvar = table(&bytes, b"fvar");
    let be = |b: &[u8], at: usize| usize::from(u16::from_be_bytes([b[at], b[at + 1]]));
    let (axes, count, size) = (fvar + be(&bytes, fvar + 4), be(&bytes, fvar + 8), be(&bytes, fvar + 10));
    let weight = (0..count).map(|i| axes + i * size).find(|&a| &bytes[a..a + 4] == b"wght").unwrap();
    // The axis record is its tag, then minimum, default and maximum: the default becomes the minimum.
    bytes.copy_within(weight + 4..weight + 8, weight + 8);
    let dir = std::env::temp_dir().join(format!("solidcraft-thin-default-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("ThinDefault.ttf"), &bytes).unwrap();
    let set = paper_text_in(std::slice::from_ref(&dir), "l", Some("IBM Plex Sans"), "", AT, 5.0, 0.0, &TextStyle::default());
    // The file read with no weight set: its default instance.
    let default = font_data(Some(&dir.join("ThinDefault.ttf").to_string_lossy()));
    let _ = std::fs::remove_dir_all(&dir);
    let (_, font) = one(set.unwrap().unwrap());
    let default = default.unwrap();
    let face = ttf_parser::Face::parse(default.bytes(), 0).unwrap();
    let thin = super::stem(&face, &TextMetrics::new(&default, &TextStyle::default()).unwrap()).unwrap();
    // Setting the axis above its patched default adds to the strokes.
    assert!(font.metrics.stem_v > thin, "{} {thin}", font.metrics.stem_v);
}

/// A face whose tables lack what a PDF's font descriptor asks for is admitted with it made up for:
/// a cap height as sketch text scales by, no italic angle and a fixed pitch from the advances, and a
/// PostScript name from its family and style or its id.
#[test]
fn what_a_face_lacks_is_made_up_for() {
    let plain = Patched::new("plain", |_| {}).admitted().unwrap();
    assert_eq!((plain.postscript_name.as_str(), plain.embed, plain.metrics.flags.fixed_pitch), ("IBMPlexMono-Regular", Embed::Subset, true));
    // The cap height in OS/2 (`sCapHeight`, at byte 88) when it has one; version 1 has none: the
    // top of `H`.
    let face = ttf_parser::Face::parse(&plain.bytes, 0).unwrap();
    let h = face.glyph_bounding_box(face.glyph_index('H').unwrap()).unwrap().y_max;
    assert_ne!(h, 600);
    assert_eq!(Patched::new("cap-600", |b| os2(b, 88, 600)).admitted().unwrap().metrics.cap_height, 600);
    let v1 = Patched::new("os2-v1", |b| {
        os2(b, 88, 600);
        os2(b, 0, 1);
    });
    assert_eq!(v1.admitted().unwrap().metrics.cap_height, h);
    let no_post = Patched::new("no-post", |b| without(b, b"post"));
    let font = no_post.admitted().unwrap();
    assert_eq!((font.metrics.italic_angle, font.metrics.flags.fixed_pitch), (0.0, true));
    // Without `post`, a glyph of another width means no fixed pitch, and so does nothing advancing.
    let glyphs = usize::from(font.num_glyphs);
    let pitch = |name: &str, count, width| {
        let patched = Patched::new(name, |b| {
            without(b, b"post");
            advances(b, count, width);
        });
        patched.admitted().unwrap().metrics.flags.fixed_pitch
    };
    assert!(!pitch("one-wider", 1, 900));
    assert!(!pitch("no-advances", glyphs, 0));
    // Text set in either is text the scene takes.
    for patched in [&v1, &no_post] {
        let set = paper_text_in(std::slice::from_ref(&patched.0), "Title 12", Some("IBM Plex Mono"), "", AT, 5.0, 0.0, &TextStyle::default());
        let (runs, font) = one(set.unwrap().unwrap());
        scene(&runs, &font).validate().unwrap();
    }
    // No PostScript name or style: the family's name; no names at all: the id.
    let unnamed = Patched::new("no-postscript-name", |b| {
        let at = table(b, b"name");
        for i in 0..usize::from(u16::from_be_bytes([b[at + 2], b[at + 3]])) {
            let id = at + 6 + 12 * i + 6;
            if [2, 6, 17].contains(&u16::from_be_bytes([b[id], b[id + 1]])) {
                b[id..id + 2].copy_from_slice(&255u16.to_be_bytes());
            }
        }
    });
    assert_eq!(unnamed.admitted().unwrap().postscript_name, "IBMPlexMono");
    let nameless = Patched::new("no-names", |b| without(b, b"name")).admitted().unwrap();
    let hex: String = nameless.id[..4].iter().map(|b| format!("{b:02X}")).collect();
    assert_eq!(nameless.postscript_name, format!("Font-{hex}"));
    // A name longer than a PDF's: the whole of the name table's text, read as the PostScript name.
    let long = Patched::new("long-name", |b| {
        let at = table(b, b"name");
        let postscript = (0..usize::from(u16::from_be_bytes([b[at + 2], b[at + 3]])))
            .map(|i| at + 6 + 12 * i + 6)
            .find(|&id| u16::from_be_bytes([b[id], b[id + 1]]) == 6)
            .unwrap();
        b[postscript + 2..postscript + 4].copy_from_slice(&1000u16.to_be_bytes());
        b[postscript + 4..postscript + 6].copy_from_slice(&0u16.to_be_bytes());
    });
    assert_eq!(long.admitted().unwrap().postscript_name.len(), 127);
    // No `l` or `I` to measure: a fifth of the weight class per thousand units of em.
    let no_stem = Patched::new("no-stem", |b| {
        without(b, b"cmap");
        os2(b, 4, 700);
        let head = table(b, b"head");
        b[head + 18..head + 20].copy_from_slice(&2000u16.to_be_bytes());
    });
    assert_eq!(no_stem.admitted().unwrap().metrics.stem_v, 280);
}

/// Outlines needn't be TrueType ones, and a PDF can't hold CFF2's. No font in the repository has
/// either, so these are the smallest tables a reader takes: one glyph, empty.
#[test]
fn cff_outlines_are_outlines_and_a_pdf_cant_hold_cff2() {
    // Header; name, top dictionary (its charstrings at byte 23), string and subroutine indexes;
    // the charstrings.
    let cff = [1, 0, 4, 1, 0, 1, 1, 1, 2, b'A', 0, 1, 1, 1, 5, 28, 0, 23, 17, 0, 0, 0, 0, 0, 1, 1, 1, 2, 14];
    // Header; top dictionary (its charstrings at byte 13); subroutine index; the charstrings.
    let cff2 = [2, 0, 5, 0, 4, 28, 0, 13, 17, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 2, 14];
    for (name, tag, data, embed) in [("cff", b"CFF ", &cff[..], Embed::Subset), ("cff2", b"CFF2", &cff2[..], Embed::Outlines)] {
        let patched = Patched::new(name, |b| {
            without(b, b"glyf");
            with_table(b, tag, data);
        });
        assert_eq!(patched.admitted().unwrap().embed, embed, "{name}");
    }
}

/// How a PDF may carry a face comes from its embedding permissions (OS/2 `fsType`, at byte 8).
#[test]
fn a_faces_licence_says_how_a_pdf_carries_it() {
    for (fs_type, embed) in [
        (0x0000, Embed::Subset),
        (0x0008, Embed::Subset),
        (0x0002, Embed::Outlines),
        (0x0200, Embed::Outlines),
        (0x0100, Embed::Whole),
        (0x0102, Embed::Outlines),
    ] {
        let font = Patched::new(&format!("fs-type-{fs_type:x}"), |b| os2(b, 8, fs_type)).admitted().unwrap();
        assert_eq!(font.embed, embed, "{fs_type:#06x}");
    }
}

/// A face with no outlines to fill (a bitmap or colour-only font) is refused, and its family is
/// set in the built-in font, named.
#[test]
fn a_face_with_no_outlines_is_refused() {
    let bitmap = Patched::new("no-outlines", |b| without(b, b"glyf"));
    assert_eq!(bitmap.admitted().unwrap_err(), "it has no outlines: a bitmap or colour font");
    let note = paper_font_note(std::slice::from_ref(&bitmap.0), "IBM Plex Mono");
    assert_eq!(note.as_deref(), Some("IBM Plex Mono can't be set on paper (it has no outlines: a bitmap or colour font): set in Liberation Sans"));
}

#[test]
fn a_font_file_or_a_name_on_several_lines_is_refused() {
    for family in ["C:/Fonts/arial.ttf", "fonts\\a", "Futura.otf", "~/f.ttc"] {
        let e = err("A", Some(family), &TextStyle::default());
        assert!(e.contains("drawings name fonts by family, so they travel"), "{family}: {e}");
    }
    assert!(check_family("Futura\nBold").is_err() && check_family(&"F".repeat(1025)).is_err());
    assert!(check_family("").is_ok() && check_family("Noto Sans CJK JP").is_ok());
}

#[test]
fn bold_takes_a_bold_face_and_italic_leans_without_one() {
    let bold = TextStyle { bold: true, ..TextStyle::default() };
    let e = err("A", None, &bold);
    assert!(e.contains("the font Liberation Sans has no bold face"), "{e}");
    let e = err("A", Some("IBM Plex Mono"), &bold);
    assert!(e.contains("the font IBM Plex Mono has no bold face"), "{e}");
    let (runs, _) =
        paper_text("A", Some(" liberation sans "), "", AT, 5.0, 0.0, &TextStyle { italic: true, ..TextStyle::default() }).unwrap().unwrap();
    assert_eq!(runs[0].slant, 12f64.to_radians().det_tan(), "a made-up italic leans as sketch text's");
    let e = err("A", None, &TextStyle { path: Some("c1".into()), ..TextStyle::default() });
    assert!(e.contains("follows no path"), "{e}");
}

#[test]
fn empty_lines_set_nothing() {
    for text in ["", "\n", "\n\n"] {
        assert!(paper_text(text, None, "", AT, 5.0, 0.0, &TextStyle::default()).unwrap().is_none(), "{text:?}");
    }
    let (runs, _) = set("A\n\nB", &TextStyle::default());
    assert_eq!(runs.len(), 2);
}

#[test]
fn hostile_numbers_and_sizes_are_refused() {
    let plain = TextStyle::default();
    for (at, height, angle) in [(AT, f64::NAN, 0.0), (AT, 0.0, 0.0), (AT, 1e7, 0.0), (v(f64::NAN, 0.0), 5.0, 0.0), (AT, 5.0, f64::INFINITY)] {
        assert!(paper_text("A", None, "", at, height, angle, &plain).is_err(), "{at:?} {height} {angle}");
    }
    let refused = paper_text(&"A".repeat(MAX_PAPER_TEXT_CHARS + 1), None, "", AT, 5.0, 0.0, &plain).unwrap_err();
    assert!(refused.to_string().contains("a text on paper is at most 4096 characters"), "{refused}");
    assert!(paper_text("A", None, "", AT, 5.0, 0.0, &TextStyle { letter_spacing: f64::NAN, ..TextStyle::default() }).is_err());
}

/// Text on paper is held by its scene's records, not by a sketch text's character count: a note of
/// fifty lines (1,078 characters, past a sketch text's 1,000) is set, every character a glyph, and
/// so is one as long as a note can hold (4096 bytes of text).
#[test]
fn text_on_paper_is_set_past_a_sketch_texts_length() {
    let plain = TextStyle::default();
    let lines: Vec<String> = (0..50).map(|i| format!("H{} X{} Y{} DIA 1 THRU", i + 1, 2 + 2 * (i % 20), 2 + 2 * (i / 20))).collect();
    let note = lines.join("\n");
    assert_eq!(note.chars().count(), 1078);
    assert!(note.chars().count() > MAX_TEXT_CHARS);
    let (runs, _) = paper_text(&note, None, "", AT, 1.0, 0.0, &plain).unwrap().unwrap();
    assert_eq!(runs.len(), 50, "a run for each line");
    let glyphs: usize = runs.iter().map(|run| run.glyphs.len()).sum();
    assert!(glyphs >= note.chars().filter(|c| !c.is_whitespace()).count(), "{glyphs} glyphs");
    let full = format!("{}\n", "A".repeat(63)).repeat(MAX_PAPER_TEXT_CHARS / 64);
    assert_eq!(full.chars().count(), MAX_PAPER_TEXT_CHARS);
    assert!(paper_text(&full, None, "", AT, 1.0, 0.0, &plain).unwrap().is_some());
}

#[test]
fn a_long_right_to_left_run_splits_at_whole_clusters_without_moving_glyphs() {
    let text = format!("{}\u{05d1}", "\u{05e9}\u{05c1}\u{05b8}".repeat(667));
    let style = TextStyle { letter_spacing: 0.2, ..TextStyle::default() };
    let (runs, font) = set(&text, &style);
    scene(&runs, &font).validate().unwrap();
    assert_eq!(runs.len(), 2);
    assert!(runs.iter().all(|run| run.rtl && run.origin == AT));
    assert_eq!(runs.iter().rev().map(|run| run.text.as_str()).collect::<String>(), text);

    let data = font_data(None).unwrap();
    let metrics = TextMetrics::new(&data, &style).unwrap();
    let laid = metrics.laid_out(&text, metrics.scale(5.0).unwrap());
    let original = laid.glyphs.iter().map(|g| (g.id.0, g.x, g.rise, g.advance));
    let painted = runs.iter().flat_map(|run| run.glyphs.iter().map(|g| (g.id, g.x, g.rise, g.advance)));
    assert!(painted.eq(original));
    assert!(runs.iter().flat_map(|run| &run.clusters).any(|cluster| cluster.glyphs.len() > 1));
}

/// The built-in font still sets the Ø in older notes and the marks ° ± ′ ″ × ≤ ≥ (#4890 B3b).
#[test]
fn dimension_marks_are_the_built_in_fonts_own_glyphs() {
    let (runs, font) = set("\u{d8}12 30\u{b0} \u{b1}0.1 5\u{2032} 7\u{2033} 2\u{d7} \u{2264} \u{2265}", &TextStyle::default());
    assert!(runs.iter().flat_map(|r| &r.glyphs).all(|g| g.id != 0), "{runs:?}");
    scene(&runs, &font).validate().unwrap();
}

fn texts(lines: &PaperLines) -> Vec<&str> {
    lines.lines.iter().map(|(l, _)| l.as_str()).collect()
}

/// A text measured before it is set: broken at each line break, and given a width between words,
/// each line as many words as fit, a word never cut; set as measured (#4890 B3b).
#[test]
fn lines_wrap_between_words_to_a_width_and_never_cut_one() {
    let plain = TextStyle::default();
    let lines = |text: &str, wrap| paper_lines(text, None, "", 5.0, wrap, &plain).unwrap();
    let text = "Bracket for the left hand side";
    let wrapped = lines(text, Some(40.0));
    assert!(wrapped.lines.len() > 1, "{wrapped:?}");
    for (i, (line, w)) in wrapped.lines.iter().enumerate() {
        assert_eq!(*w, width(line), "{line}");
        assert!(*w <= 40.0, "{line}: {w}");
        // Each line holds as many words as fit: the next line's first word would take it past the width.
        if let Some((next, _)) = wrapped.lines.get(i + 1) {
            let first = next.split(' ').next().unwrap();
            assert!(width(&format!("{line} {first}")) > 40.0, "{line} | {first}");
        }
    }
    assert_eq!(texts(&wrapped).join(" "), text);
    assert_eq!(wrapped.pitch, TextMetrics::new(&font_data(None).unwrap(), &plain).unwrap().line_pitch(5.0).unwrap());
    // Set as measured: the runs `paper_text` sets for the same lines joined by breaks.
    let joined = texts(&wrapped).join("\n");
    assert_eq!(wrapped.set(AT, 0.3).unwrap(), paper_text(&joined, None, "", AT, 5.0, 0.3, &plain).unwrap());
    // A line exactly the width fits; a hair less and its last word moves down.
    let two = width("Bracket for");
    assert_eq!(texts(&lines("Bracket for", Some(two))), ["Bracket for"]);
    assert_eq!(texts(&lines("Bracket for", Some(two - 1e-9))), ["Bracket", "for"]);
    // A word wider than the width is a line of its own, whole.
    let long = lines("a Bracketforthelefthandside b", Some(20.0));
    assert_eq!(texts(&long), ["a", "Bracketforthelefthandside", "b"]);
    assert!(long.lines[1].1 > 20.0);
    // Line breaks always break; spaces between words become one; without a width only the breaks do.
    assert_eq!(texts(&lines("A  B\n\nC", Some(1000.0))), ["A B", "", "C"]);
    assert_eq!(lines("A  B\nC", None).lines, vec![("A  B".to_string(), width("A  B")), ("C".to_string(), width("C"))]);
    // No width to speak of: every word on its own line.
    for wrap in [0.0, -5.0] {
        assert_eq!(texts(&lines("A B C", Some(wrap))), ["A", "B", "C"], "{wrap}");
    }
}

/// A wrapped line with words the text's font lacks measures them in the font they fall back to, so
/// it is set as it was measured (#4890 B3b).
#[test]
fn a_wrapped_line_measures_its_fallback_words_in_their_font() {
    let plain = TextStyle::default();
    let text = "Plate \u{4e2d}\u{6587}\u{4e2d}\u{6587} for \u{4e2d}\u{6587} left side";
    let wrapped = paper_lines_in(&repo_fonts(), text, None, "ja", 5.0, Some(25.0), &plain).unwrap();
    assert!(wrapped.lines.len() > 1, "{wrapped:?}");
    assert_eq!(texts(&wrapped).join(" "), text);
    for (line, w) in &wrapped.lines {
        let alone = paper_lines_in(&repo_fonts(), line, None, "ja", 5.0, None, &plain).unwrap();
        assert_eq!(alone.lines, [(line.clone(), *w)], "{line}");
        assert!(*w <= 25.0 || !line.contains(' '), "{line}: {w}");
    }
    let joined = texts(&wrapped).join("\n");
    let measured = mixed(wrapped.set(AT, 0.0).unwrap().unwrap());
    assert_eq!(measured, mixed(paper_text_in(&repo_fonts(), &joined, None, "ja", AT, 5.0, 0.0, &plain).unwrap().unwrap()));
}

/// The next number below `n` of a repeatable random order.
fn next_of(seed: &mut u64, n: usize) -> usize {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    (*seed % n as u64) as usize
}

/// A title block's rows break Japanese and Chinese between any two characters (#22084), so a text with no
/// spaces fills the rows its cell has; none starts with a mark that closes or belongs to what it follows, nor
/// ends with one that opens. Notes and tables break between words only, as before.
#[test]
fn rows_break_between_chinese_and_japanese_characters_as_their_marks_allow() {
    let plain = TextStyle::default();
    let fonts = PaperFonts::in_dirs(repo_fonts(), "", "ja", true);
    for text in
        ["指示なき寸法の普通公差は、JIS B 0405-mによる。ショットの面は「Ra 6.3」とする。", "未注公差按GB/T 1804-m级；锐边去毛刺（0.2～0.5）。"]
    {
        let words = fonts.lines(text, 2.5, Some(30.0), &plain).unwrap();
        assert_eq!(
            texts(&words),
            paper_lines_in(&repo_fonts(), text, None, "ja", 2.5, Some(30.0), &plain)
                .unwrap()
                .lines
                .iter()
                .map(|(t, _)| t.as_str())
                .collect::<Vec<_>>()
        );
        assert!(words.lines.iter().any(|(_, wide)| *wide > 30.0), "between words only, a row is too wide: {words:?}");
        for width in [15.0, 20.0, 30.0, 45.0, 60.0] {
            let rows = fonts.rows(text, 2.5, width, &plain).unwrap();
            let letters = |t: &str| t.replace(' ', "");
            assert_eq!(letters(&texts(&rows).concat()), letters(text), "{width}");
            for (row, wide) in &rows.lines {
                assert!(*wide <= width, "{width}: `{row}` is {wide} wide");
                assert!(!row.starts_with(['、', '。', '；', '）', '」', 'ョ', 'ッ', '～']), "{width}: {row}");
                assert!(!row.ends_with(['「', '（']), "{width}: {row}");
            }
            // As full as they go: a row's rest and the next one's first word or character are too wide for it.
            for pair in rows.lines.windows(2) {
                let first = pair[1].0.chars().take_while(|c| *c != ' ').take(12).collect::<String>();
                assert!(fonts.lines(&format!("{}{first}", pair[0].0), 2.5, None, &plain).unwrap().lines[0].1 > width, "{width}: {pair:?}");
            }
            rows.set_with_flow(AT, 0.0).unwrap();
        }
    }
}

/// Where a language has spaces, a title block's rows are the ones notes and saved drawings have, however many
/// words a row takes (#22084). Lao has none and needs a dictionary: it isn't broken inside a word.
#[test]
fn rows_of_words_are_those_that_notes_have() {
    let plain = TextStyle::default();
    let words = ["A", "of", "bracket", "left-hand", "0.05", "\u{5e9}\u{5dc}\u{5d5}\u{5dd}", "\u{ac00}\u{ac01}", "Wm", "i"];
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let fonts = PaperFonts::in_dirs(repo_fonts(), "", "", true);
    for _ in 0..150 {
        let text: String = (0..next_of(&mut seed, 60))
            .map(|_| format!("{}{}", words[next_of(&mut seed, words.len())], [" ", "  ", "\n"][next_of(&mut seed, 9) / 4]))
            .collect();
        let width = [0.0, 6.0, 15.0, 40.0, 200.0][next_of(&mut seed, 5)];
        let (rows, lines) = (fonts.rows(&text, 2.5, width, &plain).unwrap(), fonts.lines(&text, 2.5, Some(width), &plain).unwrap());
        assert_eq!((rows.lines, rows.source_spans), (lines.lines, lines.source_spans), "{text:?} {width}");
    }
    assert!(!super::breaks_between('\u{e81}', '\u{e9a}') && !super::breaks_between('\u{ac00}', '\u{ac01}') && !super::breaks_between('a', 'b'));
    assert!(
        super::breaks_between('面', '粗')
            && super::breaks_between('。', 'A')
            && super::breaks_between('m', '级')
            && !super::breaks_between('a', '。')
            && !super::breaks_between('「', 'A')
    );
}

/// Measuring refuses what setting would, and a width that isn't a number (#4890 B3b).
#[test]
fn measuring_refuses_what_setting_would() {
    let plain = TextStyle::default();
    for wrap in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(paper_lines("A", None, "", 5.0, Some(wrap), &plain).is_err(), "{wrap}");
    }
    assert!(paper_lines("A", None, "", f64::NAN, None, &plain).is_err());
    assert!(paper_lines(&"A ".repeat(MAX_PAPER_TEXT_CHARS), None, "", 5.0, Some(10.0), &plain).is_err());
    assert!(paper_lines_in(&repo_fonts(), "A \u{e000}", None, "", 5.0, Some(40.0), &plain).unwrap_err().to_string().contains("no glyph for"));
    assert!(paper_lines("A", None, "", 5.0, None, &TextStyle { bold: true, ..plain.clone() }).is_err());
    assert!(paper_lines("A", None, "", 5.0, None, &plain).unwrap().set(AT, f64::NAN).is_err());
    assert_eq!(paper_lines("\n", None, "", 5.0, Some(10.0), &plain).unwrap().set(AT, 0.0).unwrap(), None);
}

/// Random lines of words in each font, wrapped to random widths: set as measured into runs a scene
/// takes, or refused by name, never a panic (#4890 B3b).
#[test]
fn fuzz_wrapped_lines_are_set_as_measured() {
    let chars: Vec<char> = "Ab9 .  \n\u{5e9}\u{5dc}\u{5b8}\u{301}\u{30c6}\u{4e2d}\u{d55c}\t".chars().collect();
    let mut seed = 0x51ed_270b_27c1_9f3du64;
    let mut next = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    let plain = TextStyle::default();
    for _ in 0..200 {
        let text: String = (0..next(32)).map(|_| chars[next(chars.len())]).collect();
        let wrap = [None, Some(-5.0), Some(0.0), Some(3.0), Some(12.0), Some(40.0)][next(6)];
        match paper_lines_in(&repo_fonts(), &text, None, ["", "ja"][next(2)], 3.5, wrap, &plain) {
            Ok(lines) => {
                let words = |t: &str| t.split([' ', '\n']).filter(|w| !w.is_empty()).map(str::to_string).collect::<Vec<_>>();
                assert_eq!(words(&texts(&lines).join("\n")), words(&text), "{text:?} {wrap:?}");
                match lines.set(AT, 0.5).unwrap() {
                    Some(set) => {
                        mixed(set);
                    }
                    None => assert!(lines.lines.iter().all(|(l, _)| l.is_empty()), "{text:?}"),
                }
            }
            Err(SketchError::Invalid(why)) => assert!(why.contains("no glyph for"), "{text:?}: {why}"),
            Err(e) => panic!("{text:?}: {e}"),
        }
    }
}

/// Random lines of Latin, Hebrew with its points, digits, spaces and breaks, in random styles:
/// each is set into runs the scene accepts, or refused, never a panic.
#[test]
fn fuzz_whatever_is_set_is_a_scene() {
    let chars: Vec<char> = "Ab9 .-\n\u{5e9}\u{5dc}\u{5d5}\u{5dd}\u{5b8}\u{5c1}\u{5bc}\u{301}".chars().collect();
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut next = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    for _ in 0..300 {
        let text: String = (0..next(24)).map(|_| chars[next(chars.len())]).collect();
        let style = TextStyle {
            align: [TextAlign::Left, TextAlign::Center, TextAlign::Right][next(3)],
            italic: next(2) == 0,
            letter_spacing: [0.0, 0.5, -0.3][next(3)],
            ..TextStyle::default()
        };
        let angle = next(8) as f64 * 0.7;
        match paper_text(&text, None, "", AT, 2.5 + next(4) as f64, angle, &style) {
            Ok(Some(set)) => {
                let (runs, font) = one(set);
                scene(&runs, &font).validate().unwrap_or_else(|e| panic!("{text:?} {style:?}: {e:?}"));
            }
            Ok(None) => assert!(text.chars().all(|c| c == '\n'), "{text:?}"),
            Err(e) => panic!("{text:?}: {e}"),
        }
    }
}

#[test]
fn source_flow_retains_logical_ranges_beside_unchanged_bidi_paint_records() {
    let source = "M \u{05e9}\u{05c1}\u{05b8}\u{05dd} 27";
    let style = TextStyle { italic: true, ..TextStyle::default() };
    let produced = paper_text_with_flow(source, None, "he", AT, 5.0, std::f64::consts::FRAC_PI_2, &style).unwrap();
    let original = paper_text(source, None, "he", AT, 5.0, std::f64::consts::FRAC_PI_2, &style).unwrap().unwrap();
    assert_eq!(produced.runs(), original.0);
    assert_eq!(produced.fonts(), original.1);
    assert_eq!(produced.runs().iter().map(|run| run.text.as_str()).collect::<Vec<_>>(), ["M ", "27", "\u{05e9}\u{05c1}\u{05b8}\u{05dd} "]);
    assert_eq!(produced.flow().text(), source);
    assert_eq!(produced.flow().run_ranges(), [0..2, 11..13, 2..11]);
    produced.flow().check_runs(produced.runs()).unwrap();
    let (runs, fonts, flow) = produced.into_parts();
    flow.check_runs(&runs).unwrap();
    mixed((runs, fonts));
}

#[test]
fn source_flow_retains_lf_empty_lines_and_all_empty_source_without_changing_the_old_api() {
    let source = "\nAV\n\nQ\n";
    let produced = paper_text_with_flow(source, None, "", AT, 5.0, 0.0, &TextStyle::default()).unwrap();
    assert_eq!(produced.flow().text(), source);
    assert_eq!(produced.flow().run_ranges(), [1..3, 5..6]);
    produced.flow().check_runs(produced.runs()).unwrap();
    assert_eq!(produced.runs(), paper_text(source, None, "", AT, 5.0, 0.0, &TextStyle::default()).unwrap().unwrap().0);
    for source in ["", "\n", "\n\n"] {
        let produced = paper_text_with_flow(source, None, "", AT, 5.0, 0.0, &TextStyle::default()).unwrap();
        assert_eq!(produced.flow().text(), source);
        assert!(produced.runs().is_empty() && produced.fonts().is_empty() && produced.flow().run_ranges().is_empty());
        produced.flow().check_runs(produced.runs()).unwrap();
        assert!(paper_text(source, None, "", AT, 5.0, 0.0, &TextStyle::default()).unwrap().is_none());
    }
}

#[test]
fn source_flow_keeps_actual_fallback_font_runs_and_source_ranges() {
    let source = "A\u{30c6}B";
    let dirs = repo_fonts();
    let produced = paper_text_with_flow_in(&dirs, source, Some("IBM Plex Mono"), "ja", AT, 5.0, 0.0, &TextStyle::default()).unwrap();
    let original = paper_text_in(&dirs, source, Some("IBM Plex Mono"), "ja", AT, 5.0, 0.0, &TextStyle::default()).unwrap().unwrap();
    assert_eq!(produced.runs(), original.0);
    assert_eq!(produced.fonts(), original.1);
    assert_eq!(produced.flow().text(), source);
    assert_eq!(produced.flow().run_ranges(), [0..1, 1..4, 4..5]);
    produced.flow().check_runs(produced.runs()).unwrap();
    assert_eq!(produced.fonts().len(), 2);
}

#[test]
fn source_flow_refuses_changed_glyph_cluster_font_placement_text_or_run_order() {
    let produced = paper_text_with_flow("AV", None, "", AT, 5.0, 0.0, &TextStyle::default()).unwrap();
    for field in 0..15 {
        let mut runs = produced.runs().to_vec();
        let run = &mut runs[0];
        match field {
            0 => run.font[0] ^= 1,
            1 => run.scale += 0.001,
            2 => run.origin.x += 1.0,
            3 => run.origin.y += 1.0,
            4 => run.angle += 0.25,
            5 => run.slant += 0.1,
            6 => run.rtl = !run.rtl,
            7 => run.text = "VA".into(),
            8 => run.glyphs[0].id ^= 1,
            9 => run.glyphs[0].x += 0.1,
            10 => run.glyphs[0].rise += 0.1,
            11 => run.glyphs[0].advance += 0.1,
            12 => run.clusters[0].glyphs.end += 1,
            13 => run.clusters[0].text.end += 1,
            _ => run.clusters.reverse(),
        }
        let error = produced.flow().check_runs(&runs).unwrap_err().to_string();
        assert!(error.contains("paper text source flow"), "{field}: {error}");
    }
    assert!(produced.flow().check_runs(std::iter::empty::<&TextRun>()).is_err());
    assert!(produced.flow().check_runs(produced.runs().iter().chain(produced.runs())).is_err());
    // Equal run strings do not make two different baseline records interchangeable.
    let produced = paper_text_with_flow("AA\nAA", None, "", AT, 5.0, 0.0, &TextStyle::default()).unwrap();
    let mut changed = produced.runs().to_vec();
    changed.swap(0, 1);
    assert!(produced.flow().check_runs(&changed).is_err());
    produced.flow().check_runs(produced.runs()).unwrap();
}

#[test]
fn source_flow_factory_refuses_non_utf8_overlapping_incomplete_or_mismatched_ranges() {
    let (runs, _) = set("AA", &TextStyle::default());
    for (text, ranges) in [
        ("AA", vec![]),
        ("AA", std::iter::once(0..0).collect()),
        ("AA", std::iter::once(0..1).collect()),
        ("AA", std::iter::once(0..3).collect()),
        ("AAA", std::iter::once(0..2).collect()),
        ("XAA", std::iter::once(1..3).collect()),
        ("AA\nX", std::iter::once(0..2).collect()),
    ] {
        let error = super::PaperTextFlow::issue(text, &runs, ranges).unwrap_err().to_string();
        assert!(error.contains("paper text source flow"), "{text:?}: {error}");
    }
    let repeated = [runs[0].clone(), runs[0].clone()];
    assert!(super::PaperTextFlow::issue("AAAA", &repeated, vec![0..2, 1..3]).is_err());
    let (runs, _) = set("\u{05d0}", &TextStyle::default());
    assert!(super::PaperTextFlow::issue("\u{05d0}", &runs, std::iter::once(0..1).collect()).is_err());
}

#[test]
fn source_flow_bounds_text_runs_and_cumulative_fingerprint_work() {
    let plain = TextStyle::default();
    let produced = paper_text_with_flow(&"A".repeat(MAX_TEXT_CHARS), None, "", AT, 5.0, 0.0, &plain).unwrap();
    produced.flow().check_runs(produced.runs()).unwrap();
    assert!(matches!(paper_text_with_flow(&"A".repeat(MAX_TEXT_CHARS + 1), None, "", AT, 5.0, 0.0, &plain), Err(SketchError::TooLarge)));
    let (mut runs, _) = set("A", &plain);
    let glyph = runs[0].glyphs[0];
    runs[0].glyphs.resize(solidcraft_geom::paper::text::MAX_RUN_GLYPHS + 1, glyph);
    assert!(super::PaperTextFlow::issue("A", &runs, std::iter::once(0..1).collect()).is_err());
    runs[0].glyphs.pop();
    let many = vec![runs[0].clone(); 26];
    let ranges = (0..26).map(|i| i..i + 1).collect();
    let error = super::PaperTextFlow::issue(&"A".repeat(26), &many, ranges).unwrap_err().to_string();
    assert!(error.contains("aggregate source-flow records"), "{error}");
}

#[test]
fn source_flow_nonblocking_builtin_path_matches_the_original_ready_producer() {
    let plain = TextStyle::default();
    let produced = paper_text_with_flow_now(&[], "AV", None, "", AT, 5.0, 0.0, &plain).unwrap();
    let original = paper_text_now(&[], "AV", None, "", AT, 5.0, 0.0, &plain).unwrap().unwrap();
    assert_eq!(produced.runs(), original.0);
    assert_eq!(produced.fonts(), original.1);
    produced.flow().check_runs(produced.runs()).unwrap();
}

#[test]
fn measured_wrapped_flow_keeps_original_spaces_and_exact_word_spans() {
    let source = "  AV   Q \n\n A  B  ";
    let fonts = PaperFonts::in_dirs(Vec::new(), "", "", true);
    let style = TextStyle::default();
    for (width, expected) in [
        (
            0.0,
            vec![
                std::iter::once(2..4).collect::<Vec<_>>(),
                std::iter::once(7..8).collect::<Vec<_>>(),
                std::iter::once(12..13).collect::<Vec<_>>(),
                std::iter::once(15..16).collect::<Vec<_>>(),
            ],
        ),
        (1000.0, vec![vec![2..5, 7..8], vec![12..14, 15..16]]),
    ] {
        let measured = fonts.lines(source, 5.0, Some(width), &style).unwrap();
        let produced = measured.set_with_flow(AT, 0.25).unwrap();
        let plain = measured.set(AT, 0.25).unwrap().unwrap();
        assert_eq!(produced.runs(), plain.0);
        assert_eq!(produced.fonts(), plain.1);
        assert_eq!(produced.flow().text(), source);
        assert_eq!(produced.flow().run_spans(), expected);
        produced.flow().check_runs(produced.runs()).unwrap();
        let mut moved = produced.runs().to_vec();
        moved[0].origin.x += 1.0;
        assert!(produced.flow().check_runs(&moved).is_err());
    }
    let measured = fonts.lines("  \n \n", 5.0, Some(0.0), &style).unwrap();
    let empty = measured.set_with_flow(AT, 0.0).unwrap();
    assert_eq!(empty.flow().text(), "  \n \n");
    assert!(empty.runs().is_empty() && empty.flow().run_spans().is_empty());
    empty.flow().check_runs(empty.runs()).unwrap();
}

#[test]
fn measured_wrapped_flow_preserves_utf8_and_bidi_paint_order() {
    let source = "  M   \u{05e9}\u{05c1}\u{05b8}\u{05dd}  27 ";
    let fonts = PaperFonts::in_dirs(Vec::new(), "", "he", true);
    let measured = fonts.lines(source, 5.0, Some(1000.0), &TextStyle::default()).unwrap();
    let produced = measured.set_with_flow(AT, 0.0).unwrap();
    assert_eq!(produced.flow().text(), source);
    assert_eq!(produced.runs(), measured.set(AT, 0.0).unwrap().unwrap().0);
    for (run, spans) in produced.runs().iter().zip(produced.flow().run_spans()) {
        let logical: String = spans.iter().map(|span| &source[span.start as usize..span.end as usize]).collect();
        assert_eq!(logical, run.text);
    }
    produced.flow().check_runs(produced.runs()).unwrap();
    assert!(produced.runs().iter().any(|run| run.rtl));
}

#[test]
fn wrapped_source_factory_refuses_lost_letters_overlaps_and_non_utf8_spans() {
    let (runs, _) = set("AA", &TextStyle::default());
    for (source, spans) in [
        ("AAA", vec![std::iter::once(0..2).collect::<Vec<_>>()]),
        ("XAA", vec![std::iter::once(1..3).collect::<Vec<_>>()]),
        ("AA", vec![vec![0..1, 0..1]]),
        ("AA", vec![std::iter::once(0..1).collect::<Vec<_>>()]),
        ("AA", vec![std::iter::once(0..3).collect::<Vec<_>>()]),
        ("AA", vec![Vec::new()]),
    ] {
        assert!(super::PaperSourceFlow::issue(source, &runs, spans, true).is_err());
    }
    let (runs, _) = set("A A", &TextStyle::default());
    assert!(super::PaperSourceFlow::issue("A  A", &runs, vec![vec![0..2, 3..4]], false).is_err());
    super::PaperSourceFlow::issue("A  A", &runs, vec![vec![0..2, 3..4]], true).unwrap();
    let (runs, _) = set("\u{05d0}", &TextStyle::default());
    assert!(super::PaperSourceFlow::issue("\u{05d0}", &runs, vec![std::iter::once(0..1).collect::<Vec<_>>()], true).is_err());
}

#[test]
fn paper_fonts_flow_uses_the_same_font_waiting_rule_as_text() {
    let fonts = PaperFonts::in_dirs(Vec::new(), "", "", false);
    let style = TextStyle::default();
    let produced = fonts.text_with_flow("AV", AT, 5.0, 0.0, &style).unwrap();
    let plain = fonts.text("AV", AT, 5.0, 0.0, &style).unwrap().unwrap();
    assert_eq!(produced.runs(), plain.0);
    assert_eq!(produced.fonts(), plain.1);
    assert_eq!(produced.flow().run_ranges(), std::slice::from_ref(&(0..2)));
    produced.flow().check_runs(produced.runs()).unwrap();
}
