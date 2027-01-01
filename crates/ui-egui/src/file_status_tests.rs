//! What files, recovery, themes and libraries report in the status line, in the interface
//! language (#22114).

use serde_json::json;
use solidcraft_ui_text::scope;

use crate::SolveApp;

/// The app in German.
fn german() -> SolveApp {
    crate::i18n::install();
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.preferences.language = "de".into();
    app
}

/// The status line's text, and whether it is an error.
fn status(app: &SolveApp) -> (String, bool) {
    app.status.as_ref().map(|s| (s.0.clone(), s.2)).unwrap_or_default()
}

#[test]
fn importing_a_theme_reports_in_the_interface_language() {
    let mut app = german();
    let _scope = scope("de");
    let theme = r##"{"format":"solidcraft-theme/1","name":"Papier","base":"light","colors":{"panel":"#fffdf0"}}"##;
    super::import_theme_bytes(&mut app, theme.into());
    assert_eq!(status(&app), ("Designdatei importiert: Papier".into(), false));
    super::import_theme_bytes(&mut app, vec![0xff, 0xfe]);
    let (said, error) = status(&app);
    assert!(error && said.starts_with("Die Designdatei konnte nicht importiert werden: "), "{said}");
}

/// A theme named like an engine sentence keeps its name.
#[test]
fn an_imported_themes_name_is_shown_as_it_is() {
    let mut app = german();
    let _scope = scope("de");
    let sentence = "Stitch result A remains open";
    let theme = json!({"format": "solidcraft-theme/1", "name": sentence, "base": "dark"}).to_string();
    super::import_theme_bytes(&mut app, theme.into_bytes());
    assert_eq!(status(&app).0, format!("Designdatei importiert: {sentence}"));
}

#[test]
fn linked_designs_report_in_the_interface_language() {
    let mut app = german();
    let _scope = scope("de");
    crate::network_prompt::open_linked(&mut app, &json!({}));
    assert_eq!(status(&app), ("Das verknüpfte Design hat keinen Dateipfad".into(), true));
}

/// Recovering over unsaved work is refused, and says what to do first.
#[test]
fn recovering_over_unsaved_changes_reports_in_the_interface_language() {
    let mut app = german();
    let _scope = scope("de");
    app.run("solid.box", json!({"length": 2, "width": 2, "height": 2})).unwrap();
    assert!(app.session.is_dirty());
    let entry = solidcraft_engine::recovery::Entry { id: "e1".into(), path: None, name: "Halter".into(), saved_at: 0, features: 1 };
    crate::recovery_ui::apply(&mut app, entry, true);
    let said = "Vor dem Wiederherstellen eines anderen Designs die Änderungen am geöffneten Design speichern oder verwerfen";
    assert_eq!(status(&app), (said.into(), true));
    assert_eq!(app.recoverable.len(), 1, "the entry is still offered");
}
