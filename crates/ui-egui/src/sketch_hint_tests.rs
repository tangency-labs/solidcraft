//! The hints of the sketch and analysis tools, and what the analysis buttons report, in the
//! interface language (#22114).

use super::*;
use solidcraft_ui_text::scope;

/// The app in German, with a box to look at.
fn german() -> crate::scenario::Harness {
    let mut h = crate::scenario::Harness::new();
    h.app.preferences.language = "de".into();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20})).unwrap();
    h.settle();
    h
}

fn status(h: &crate::scenario::Harness) -> String {
    h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default()
}

/// A hint written in the code instead of the catalogs stays English in every language.
#[test]
fn every_tool_shows_its_hint_in_the_interface_language() {
    crate::i18n::install();
    let said = |tool: &str, language: &str| {
        let _scope = scope(language);
        crate::tools::hint(tool)
    };
    // Repair Link's hint is still written in the code: #29667 replaces it.
    for tool in MODIFIERS.iter().map(|m| m.tool).filter(|tool| *tool != "sketch.repair_link") {
        assert_ne!(said(tool, "de"), said(tool, "en"), "{tool}");
    }
}

/// Curvature and Polygon say what they need. The other constraints share the general hint.
#[test]
fn curvature_and_polygon_show_a_hint_of_their_own() {
    let mut h = german();
    let _scope = scope("de");
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    for (tool, hint) in [
        ("sketch.constraint.curvature", "Krümmung: Zwei Kurven anklicken, die ein gemeinsames Ende haben"),
        ("sketch.constraint.polygon", "Polygon: Die Linien eines geschlossenen Linienzugs anklicken; Rechtsklick zum Anwenden"),
    ] {
        h.step(&json!({"start": tool})).unwrap();
        assert_eq!(status(&h), hint, "{tool}");
    }
    h.step(&json!({"start": "sketch.constraint.parallel"})).unwrap();
    assert_eq!(status(&h), tr!("sketch.hint.constraint.generic"));
}

#[test]
fn the_analysis_buttons_report_in_the_interface_language() {
    let mut h = german();
    let _scope = scope("de");
    let (on, off) = ("Analyse eingeschaltet (zum Ausschalten erneut anklicken)", "Analyse ausgeschaltet");
    for expected in [on, off] {
        h.step(&json!({"start": "inspect.zebra"})).unwrap();
        assert_eq!(status(&h), expected);
    }
    h.step(&json!({"start": "inspect.continuity"})).unwrap();
    let summary = "Kontinuitätsprüfung: 12 Knick (zum Ausschalten die Schaltfläche erneut anklicken)";
    let said: Vec<&str> = h.app.messages.iter().map(|m| m.text.as_str()).collect();
    assert!(said.contains(&summary), "{said:?}");
    h.step(&json!({"start": "inspect.continuity"})).unwrap();
    assert_eq!(status(&h), off);
}

#[test]
fn minimum_radius_on_a_straight_edge_reports_in_the_interface_language() {
    let mut h = german();
    let _scope = scope("de");
    h.step(&json!({"start": "inspect.minimum_radius"})).unwrap();
    assert_eq!(status(&h), "Mindestradius: Skizzenkurven, Kanten oder Flächen anklicken");
    h.step(&json!({"click": {"world": [10, 0, 20]}})).unwrap();
    assert_eq!(status(&h), "Mindestradius: Das Element ist gerade (keine Krümmung)");
}
