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
fn a_saved_bold_text_in_the_built_in_font_is_drawn_heavier() {
    let mut sk = saved("", true);
    let warnings = refresh(&mut sk);
    assert!(!sk.curves.is_empty(), "the text lost its outlines: {warnings:?}");
    assert_eq!(warnings, Vec::<String>::new());
    let mut plain = saved("", false);
    assert_eq!(refresh(&mut plain), Vec::<String>::new());
    let area = |sk: &Sketch| find_profiles(sk).iter().map(|p| p.area).sum::<f64>();
    assert!(area(&sk) > 1.15 * area(&plain), "{} {}", area(&sk), area(&plain));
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

/// Bold letters saved by a computer that had the bold font, or by a version that had no bold for the
/// built-in one, are not replaced by letters drawn heavier here; the same for a diameter sign the
/// font borrows, also in a font with a bold of its own.
#[test]
fn saved_bold_outlines_are_not_replaced_by_heavier_letters() {
    let variable = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../look/fonts/ibm-plex-sans/IBMPlexSans-Variable.ttf");
    let variable = variable.to_str().unwrap();
    let curve_ids = |sk: &Sketch| sk.curves.iter().map(|c| c.id.clone()).collect::<Vec<_>>();
    for mut sk in [saved("", true), saved_with_text("⌀12", Some(variable), true)] {
        let [a, b, c, d] = [Vec2::ZERO, Vec2::new(2.0, 0.0), Vec2::new(2.0, 6.0), Vec2::new(0.0, 6.0)];
        sk.update_link("j1", &[LinkGeom::Line(a, b), LinkGeom::Line(b, c), LinkGeom::Line(c, d), LinkGeom::Line(d, a)]).unwrap();
        let mut reopened: Sketch = serde_json::from_value(serde_json::to_value(sk).unwrap()).unwrap();
        let saved_ids = curve_ids(&reopened);
        assert_eq!(refresh(&mut reopened), Vec::<String>::new());
        assert_eq!(curve_ids(&reopened), saved_ids);
        let profiles = find_profiles(&reopened);
        assert_eq!(profiles.len(), 1);
        assert!((profiles[0].area - 12.0).abs() < 1e-9);
    }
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
fn heavier_letters_keep_the_requested_font_and_a_missing_font_reports_liberation_sans() {
    let regular_only = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../look/fonts/ibm-plex-mono/IBMPlexMono-Regular.ttf");
    let regular_only = regular_only.to_str().unwrap();

    let mut reg_fallback = saved_with_text("A \u{2161} B", Some(regular_only), true);
    let reg_warnings = refresh(&mut reg_fallback);
    assert!(!reg_fallback.curves.is_empty(), "the text lost its outlines: {reg_warnings:?}");
    assert_eq!(reg_warnings.len(), 1, "{reg_warnings:?}");
    assert!(
        reg_warnings[0].contains("IBMPlexMono-Regular.ttf") && reg_warnings[0].contains("'Ⅱ'") && !reg_warnings[0].contains("Liberation Sans"),
        "{reg_warnings:?}"
    );

    let mut builtin_fallback = saved_with_text("A \u{2161} B", Some("NoSuchFamily"), false);
    let builtin_warnings = refresh(&mut builtin_fallback);
    assert!(!builtin_fallback.curves.is_empty(), "the text lost its outlines: {builtin_warnings:?}");
    assert_eq!(builtin_warnings.len(), 2, "{builtin_warnings:?}");
    assert!(builtin_warnings[0].contains("NoSuchFamily") && builtin_warnings[0].contains("built-in font"), "{builtin_warnings:?}");
    assert!(builtin_warnings[1].contains("Liberation Sans") && builtin_warnings[1].contains("'Ⅱ'"), "{builtin_warnings:?}");
}

#[test]
fn missing_font_static_with_curves_keeps_saved_outlines_while_expr_and_path_warn_once() {
    // Static saved text with existing curves and a missing font preserves its saved outlines and
    // does not emit a spurious Liberation Sans missing-glyph warning.
    let mut static_saved = saved_with_text("A \u{2161} B", Some("NoSuchFamily"), false);
    let [a, b, c, d] = [Vec2::ZERO, Vec2::new(2.0, 0.0), Vec2::new(2.0, 6.0), Vec2::new(0.0, 6.0)];
    static_saved.update_link("j1", &[LinkGeom::Line(a, b), LinkGeom::Line(b, c), LinkGeom::Line(c, d), LinkGeom::Line(d, a)]).unwrap();
    let static_warnings = refresh(&mut static_saved);
    assert_eq!(static_warnings.len(), 1, "{static_warnings:?}");
    assert!(static_warnings[0].contains("kept saved outlines"), "{static_warnings:?}");

    // Dynamic text_expression with a missing font and existing curves rebuilds in the built-in
    // font and warns about both the font substitution and the missing glyph in Liberation Sans.
    let expr_json = r#"{"points": [], "curves": [], "constraints": [], "links": [{"id": "j1", "kind": "text", "source": {"type": "text", "text": "A \u2161 B", "at": [0, 0], "height": 6, "angle": 0, "font": "NoSuchFamily", "exprs": {"text": "lbl"}}}]}"#;
    let mut expr_saved: Sketch = serde_json::from_str(expr_json).unwrap();
    expr_saved.update_link("j1", &[LinkGeom::Line(a, b), LinkGeom::Line(b, c), LinkGeom::Line(c, d), LinkGeom::Line(d, a)]).unwrap();
    let expr_warnings = refresh(&mut expr_saved);
    assert_eq!(expr_warnings.len(), 2, "{expr_warnings:?}");
    assert!(expr_warnings[0].contains("NoSuchFamily") && expr_warnings[0].contains("built-in font"), "{expr_warnings:?}");
    assert!(expr_warnings[1].contains("Liberation Sans") && expr_warnings[1].contains("'Ⅱ'"), "{expr_warnings:?}");

    // Path text rebuilt via refresh_links + relay_path_texts reports the missing glyph only once.
    let mut pathed = Sketch::new();
    let ci = pathed.add_line(Vec2::ZERO, Vec2::new(80.0, 0.0), None, None, Some("p1")).unwrap();
    let path_id = pathed.curves[ci].id.clone();
    let path_src = LinkSource::Text {
        text: "A \u{2161} B".into(),
        at: Vec2::ZERO,
        height: 6.0,
        angle: 0.0,
        font: None,
        color: None,
        style: solidcraft_sketch::TextStyle { path: Some(path_id), ..Default::default() },
        exprs: Default::default(),
    };
    let geom = pathed.text_source_geometry(&path_src).unwrap();
    pathed.add_link(solidcraft_sketch::LinkKind::Text, path_src, &geom).unwrap();
    let mut total_warnings = refresh(&mut pathed);
    total_warnings.extend(crate::project::relay_path_texts(&mut pathed));
    assert_eq!(total_warnings.len(), 1, "{total_warnings:?}");
    assert!(total_warnings[0].contains("Liberation Sans") && total_warnings[0].contains("'Ⅱ'"), "{total_warnings:?}");
}

#[test]
fn adopting_saved_model_restores_missing_glyph_warning_without_reevaluation_or_duplication() {
    let mut doc = Document::new("saved missing glyph");
    let mut sketch = Sketch::default();
    let source = LinkSource::Text {
        text: "A \u{2161} B".into(),
        at: Vec2::ZERO,
        height: 6.0,
        angle: 0.0,
        font: None,
        color: None,
        style: Default::default(),
        exprs: Default::default(),
    };
    let outline = sketch.text_source_geometry(&source).unwrap();
    sketch.add_link(solidcraft_sketch::LinkKind::Text, source, &outline).unwrap();
    let sketch_id = doc.add_feature(crate::FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch }, None).unwrap();
    doc.add_feature(
        crate::FeatureKind::Extrude {
            sketch: crate::SketchId(sketch_id),
            profiles: crate::ProfileSel::All,
            extent: serde_json::from_str(r#"{"distance":"2"}"#).unwrap(),
            operation: crate::Operation::NewBody,
            targets: Vec::new(),
            target_features: Vec::new(),
            thin: None,
        },
        None,
    )
    .unwrap();

    let mut model = crate::Model::new();
    model.evaluate(&doc);
    let eval_warning = model.result(sketch_id).and_then(|r| r.warning.clone()).expect("fresh evaluation warns");
    assert!(eval_warning.contains("Liberation Sans") && eval_warning.contains("'Ⅱ'"), "{eval_warning}");
    let eval_curves = model.state().sketch(sketch_id).unwrap().sketch.curves.clone();
    let eval_bodies: Vec<String> = model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert!(!eval_bodies.is_empty());

    // Simulate a design cache saved before missing-glyph warnings were stored on sketch results.
    let mut legacy_saved = model.saved(&doc).expect("saved model");
    legacy_saved.records["features"][0].as_object_mut().unwrap().remove("warning");
    let mut adopted_legacy = crate::Model::adopt(&doc, &legacy_saved).unwrap();
    assert_eq!(adopted_legacy.last_recomputed, 0);
    assert_eq!(adopted_legacy.result(sketch_id).and_then(|r| r.warning.as_deref()), Some(eval_warning.as_str()));
    assert_eq!(adopted_legacy.state().sketch(sketch_id).unwrap().sketch.curves, eval_curves);
    assert_eq!(adopted_legacy.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>(), eval_bodies);

    // Re-evaluating the adopted model hits the populated cache with zero recomputation and keeps the warning.
    adopted_legacy.evaluate(&doc);
    assert_eq!(adopted_legacy.last_recomputed, 0);
    assert_eq!(adopted_legacy.result(sketch_id).and_then(|r| r.warning.as_deref()), Some(eval_warning.as_str()));

    // Adopting a cache that already stores the missing-glyph warning does not duplicate it.
    let current_saved = model.saved(&doc).expect("saved model");
    let adopted_current = crate::Model::adopt(&doc, &current_saved).unwrap();
    assert_eq!(adopted_current.last_recomputed, 0);
    assert_eq!(adopted_current.result(sketch_id).and_then(|r| r.warning.as_deref()), Some(eval_warning.as_str()));
}

#[test]
fn a_linked_font_parameter_giving_an_uninstalled_family_rebuilds_with_warning_and_keeps_outlines() {
    let mut doc = Document::new("linked missing font");
    doc.text_params.push(crate::text_params::TextParam {
        name: "LabelFont".into(),
        text: "NoSuchFamily".into(),
        comment: String::new(),
        built: false,
    });

    let mut sketch = Sketch::default();
    let [a, b, c, d] = [Vec2::ZERO, Vec2::new(2.0, 0.0), Vec2::new(2.0, 6.0), Vec2::new(0.0, 6.0)];
    let source = LinkSource::Text {
        text: "ABC".into(),
        at: Vec2::ZERO,
        height: 6.0,
        angle: 0.0,
        font: Some("NoSuchFamily".into()),
        color: None,
        style: Default::default(),
        exprs: Box::new(solidcraft_sketch::TextExprs { font: Some("LabelFont".into()), ..Default::default() }),
    };
    let link_id = sketch
        .add_link(
            solidcraft_sketch::LinkKind::Text,
            source,
            &[LinkGeom::Line(a, b), LinkGeom::Line(b, c), LinkGeom::Line(c, d), LinkGeom::Line(d, a)],
        )
        .unwrap();
    let saved_ids: Vec<String> = sketch.curves.iter().map(|curve| curve.id.clone()).collect();
    let sketch_id = doc.add_feature(crate::FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch }, None).unwrap();
    let extrude_id = doc
        .add_feature(
            crate::FeatureKind::Extrude {
                sketch: crate::SketchId(sketch_id),
                profiles: crate::ProfileSel::All,
                extent: serde_json::from_str(r#"{"distance":"2"}"#).unwrap(),
                operation: crate::Operation::NewBody,
                targets: Vec::new(),
                target_features: Vec::new(),
                thin: None,
            },
            None,
        )
        .unwrap();

    // Opening and rebuilding on a computer without the linked family preserves the saved outlines
    // and curve IDs, warns about the missing family, and lets downstream features succeed.
    let mut model = crate::Model::new();
    model.evaluate(&doc);
    let sketch_res = model.result(sketch_id).expect("sketch result");
    assert_eq!(sketch_res.error, None, "unexpected error: {:?}", sketch_res.error);
    let warning = sketch_res.warning.as_deref().expect("missing font warning");
    assert!(warning.contains("NoSuchFamily") && warning.contains("kept saved outlines"), "{warning}");
    let state = model.state();
    let evaluated = state.sketch(sketch_id).expect("evaluated sketch");
    let eval_ids: Vec<String> = evaluated.sketch.curves.iter().map(|curve| curve.id.clone()).collect();
    assert_eq!(eval_ids, saved_ids);
    assert_eq!(evaluated.profiles.len(), 1);
    assert!((evaluated.profiles[0].area - 12.0).abs() < 1e-9);
    assert!(matches!(
        &evaluated.sketch.link(&link_id).unwrap().source,
        LinkSource::Text { font: Some(f), exprs, .. } if f == "NoSuchFamily" && exprs.font.as_deref() == Some("LabelFont")
    ));
    assert_eq!(model.result(extrude_id).and_then(|r| r.error.as_deref()), None);
    assert!(!model.state().bodies.is_empty());

    // Changing the parameter to another uninstalled family still rebuilds without error using the
    // built-in font fallback and names the missing family in the sketch warning.
    doc.text_params[0].text = "OtherMissingFamily".into();
    model.evaluate(&doc);
    let changed_res = model.result(sketch_id).expect("changed sketch result");
    assert_eq!(changed_res.error, None, "unexpected error: {:?}", changed_res.error);
    let changed_warning = changed_res.warning.as_deref().expect("fallback warning");
    assert!(changed_warning.contains("OtherMissingFamily") && changed_warning.contains("built-in font"), "{changed_warning}");
    let changed_state = model.state();
    let changed = changed_state.sketch(sketch_id).expect("rebuilt sketch");
    assert!(!changed.sketch.curves.is_empty());
    assert!(!changed.profiles.is_empty());
    assert!(matches!(
        &changed.sketch.link(&link_id).unwrap().source,
        LinkSource::Text { font: Some(f), exprs, .. } if f == "OtherMissingFamily" && exprs.font.as_deref() == Some("LabelFont")
    ));
    assert_eq!(model.result(extrude_id).and_then(|r| r.error.as_deref()), None);

    // Non-family values (empty, file path, missing parameter) still fail sketch evaluation.
    for invalid in ["", "fonts/custom.ttf"] {
        doc.text_params[0].text = invalid.into();
        model.evaluate(&doc);
        assert!(model.result(sketch_id).and_then(|r| r.error.as_deref()).is_some(), "expected error for invalid font parameter value `{invalid}`");
    }
    doc.text_params.clear();
    model.evaluate(&doc);
    assert!(model.result(sketch_id).and_then(|r| r.error.as_deref()).is_some(), "expected error when linked font parameter is missing");
}
