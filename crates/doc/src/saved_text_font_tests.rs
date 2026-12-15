//! A saved text whose font this computer lacks (#19230): it keeps its outlines, set in the
//! built-in font, and the sketch says which font stood in.

use crate::{Document, ModelState};
use cad_values::{Plane, Vec2};
use solidcraft_sketch::{LinkGeom, LinkSource, Sketch, find_profiles};
use std::collections::BTreeMap;

/// A sketch as a design saves it: one text link and no curves yet (they are rebuilt on open).
fn saved(font: &str, bold: bool) -> Sketch {
    let json = format!(
        r#"{{"points": [], "curves": [], "constraints": [], "links": [{{"id": "j1", "kind": "text", "source": {{"type": "text", "text": "ABC", "at": [0, 0], "height": 6, "angle": 0,
            "font": "{font}", "style": {{"bold": {bold}}}}}}}]}}"#
    );
    serde_json::from_str(&json).unwrap()
}

fn refresh(sk: &mut Sketch) -> Vec<String> {
    crate::project::refresh_links(&Document::default(), &BTreeMap::new(), &ModelState::default(), &Plane::XY, sk).unwrap()
}

#[test]
fn a_saved_text_in_a_font_that_is_not_installed_keeps_its_outlines_in_the_built_in_font() {
    let mut sk = saved("NoSuchFamily", true);
    let warnings = refresh(&mut sk);
    assert!(!sk.curves.is_empty(), "the text lost its outlines: {warnings:?}");
    assert!(!find_profiles(&sk).is_empty(), "no closed profiles to extrude");
    assert!(sk.links.iter().all(|l| !l.lost), "the text was marked lost");
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("NoSuchFamily") && warnings[0].contains("built-in font"), "{warnings:?}");
    // The text still names its own font, to be set in it where it is installed.
    assert!(matches!(&sk.links[0].source, LinkSource::Text { font: Some(f), style, .. } if f == "NoSuchFamily" && style.bold));
}

#[test]
fn a_saved_bold_text_in_the_built_in_font_falls_back_to_its_regular_face() {
    let mut sk = saved("", true);
    let warnings = refresh(&mut sk);
    assert!(!sk.curves.is_empty(), "the text lost its outlines: {warnings:?}");
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("no bold face") && warnings[0].contains("regular face"), "{warnings:?}");
    // In a font it has, nothing to say.
    let mut plain = saved("", false);
    assert_eq!(refresh(&mut plain), Vec::<String>::new());
    assert!(!plain.curves.is_empty());
}

#[test]
fn a_missing_font_keeps_saved_static_outlines_and_their_curve_ids() {
    let mut sk = saved("NoSuchFamily", false);
    // A simple rectangular glyph outline stored by the computer that had the font.
    let [a, b, c, d] = [Vec2::ZERO, Vec2::new(2.0, 0.0), Vec2::new(2.0, 6.0), Vec2::new(0.0, 6.0)];
    sk.update_link("j1", &[LinkGeom::Line(a, b), LinkGeom::Line(b, c), LinkGeom::Line(c, d), LinkGeom::Line(d, a)]).unwrap();
    let mut reopened: Sketch = serde_json::from_value(serde_json::to_value(sk).unwrap()).unwrap();
    let curve_ids = |sk: &Sketch| sk.curves.iter().map(|c| c.id.clone()).collect::<Vec<_>>();
    let saved_ids = curve_ids(&reopened);

    let warnings = refresh(&mut reopened);
    assert_eq!(curve_ids(&reopened), saved_ids);
    let profiles = find_profiles(&reopened);
    assert_eq!(profiles.len(), 1);
    assert!((profiles[0].area - 12.0).abs() < 1e-9);
    assert!(warnings[0].contains("NoSuchFamily") && warnings[0].contains("saved outlines"), "{warnings:?}");
}

fn saved_with_text(text: &str, font: Option<&str>, bold: bool) -> Sketch {
    let text_json = serde_json::to_string(text).unwrap();
    let font_json = serde_json::to_string(&font).unwrap();
    let json = format!(
        r#"{{"points": [], "curves": [], "constraints": [], "links": [{{"id": "j1", "kind": "text", "source": {{"type": "text", "text": {text_json}, "at": [0, 0], "height": 6, "angle": 0,
            "font": {font_json}, "style": {{"bold": {bold}}}}}}}]}}"#
    );
    serde_json::from_str(&json).unwrap()
}

#[test]
fn refresh_links_warns_on_missing_glyphs_and_stays_silent_for_supported_text() {
    let mut missing = saved_with_text("A \u{2161} B", None, false);
    let warnings = refresh(&mut missing);
    assert!(!missing.curves.is_empty(), "the text lost its outlines: {warnings:?}");
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("Liberation Sans") && warnings[0].contains("'Ⅱ'"), "{warnings:?}");

    let mut supported = saved_with_text("ABC", None, false);
    assert_eq!(refresh(&mut supported), Vec::<String>::new());
    assert!(!supported.curves.is_empty());
}

#[test]
fn bold_regular_fallback_keeps_requested_font_and_missing_font_reports_liberation_sans() {
    let regular_only = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../look/fonts/ibm-plex-mono/IBMPlexMono-Regular.ttf");
    let regular_only = regular_only.to_str().unwrap();

    let mut reg_fallback = saved_with_text("A \u{2161} B", Some(regular_only), true);
    let reg_warnings = refresh(&mut reg_fallback);
    assert!(!reg_fallback.curves.is_empty(), "the text lost its outlines: {reg_warnings:?}");
    assert_eq!(reg_warnings.len(), 2, "{reg_warnings:?}");
    assert!(reg_warnings[0].contains("regular face"), "{reg_warnings:?}");
    assert!(
        reg_warnings[1].contains("IBMPlexMono-Regular.ttf") && reg_warnings[1].contains("'Ⅱ'") && !reg_warnings[1].contains("Liberation Sans"),
        "{reg_warnings:?}"
    );

    let mut builtin_fallback = saved_with_text("A \u{2161} B", Some("NoSuchFamily"), false);
    let builtin_warnings = refresh(&mut builtin_fallback);
    assert!(!builtin_fallback.curves.is_empty(), "the text lost its outlines: {builtin_warnings:?}");
    assert_eq!(builtin_warnings.len(), 2, "{builtin_warnings:?}");
    assert!(builtin_warnings[0].contains("NoSuchFamily") && builtin_warnings[0].contains("built-in font"), "{builtin_warnings:?}");
    assert!(builtin_warnings[1].contains("Liberation Sans") && builtin_warnings[1].contains("'Ⅱ'"), "{builtin_warnings:?}");
}
