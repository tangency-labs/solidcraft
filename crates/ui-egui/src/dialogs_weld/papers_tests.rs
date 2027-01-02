//! The user's own weld papers in the Weld panel: nothing for one who keeps none, a procedure picked is
//! saved with the weld in one undo step, and one that changed is marked until it is applied. Whose the
//! certificates are is told on a click alone, and in no picture or report. Every name here is made up.
use super::super::tests::tee;
use super::super::{edit, place};
use super::*;
use crate::dialogs::tool_body::{Picks, ToolBody};
use crate::tool_form::{Element, Field};

/// A settings folder that is gone again after the test.
struct Folder(std::path::PathBuf);
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The panel drawn with no window: the fields shown, one of them chosen from or clicked.
#[derive(Default)]
struct Hand {
    choose: Option<(&'static str, usize)>,
    press: Option<&'static str>,
    /// The ids of the fields, and the texts of the lines.
    seen: Vec<String>,
}
impl ToolBody for Hand {
    fn picks(&mut self, _: Picks<'_>) {}
    fn fields(&mut self, fields: Vec<Field<'_>>) {
        for field in fields {
            self.seen.push(field.id.to_owned());
            match field.element {
                Element::Choice { selected, .. } => {
                    if let Some((_, row)) = self.choose.filter(|(id, _)| *id == field.id) {
                        *selected = row;
                    }
                }
                Element::Action { clicked, enabled, .. } => *clicked |= enabled && self.press == Some(field.id),
                Element::Hint(text) | Element::Status(text, _) => self.seen.push(text.to_owned()),
                _ => {}
            }
        }
    }
}

/// The papers read for the panel as it is, then shown to `hand`, and what that did taken in.
fn shown(app: &SolveApp, d: &mut Dialog, mut hand: Hand) -> Vec<String> {
    while read(app, d) {}
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.papers_group(&mut hand);
    while read(app, d) {}
    hand.seen
}

#[test]
fn a_procedure_is_picked_saved_with_the_weld_and_marked_once_it_changes() {
    crate::i18n::install();
    let folder = Folder(std::env::temp_dir().join(format!("solidcraft-panel-papers-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&folder.0);
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.session.plugin_state.user.user_settings_dir = Some(folder.0.clone());

    // nothing entered: no row, nothing sent, no file
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].items = tee(&mut app, 0);
    assert!(shown(&app, &mut d, Hand::default()).is_empty());
    assert!(request(&d).unwrap().get("treatment").is_none() && !folder.0.exists());

    // the plates are 8 mm: WPS-9 covers them not
    let wps = |process: &str| {
        let cover = json!({"processes": [process], "positions": ["PB"], "thickness_mm": {"min": 3, "max": 12}});
        json!({"number": "WPS-017", "preheat": "min 100 °C", "cover": cover})
    };
    let thin = json!({"number": "WPS-9", "cover": {"thickness_mm": {"max": 5}}});
    let filler = json!({"designation": "ISO 14341-A G 3Si1", "density": 7850});
    app.run("weld.library.set", json!({"procedure": thin, "filler": filler})).unwrap();
    app.run("weld.library.set", json!({"procedure": wps("141")})).unwrap();
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].items = tee(&mut app, 1);
    let seen = shown(&app, &mut d, Hand { choose: Some(("papers_procedure", 1)), ..Hand::default() });
    assert!(seen.iter().any(|id| id == "papers_left_out") && !seen.iter().any(|id| id == "papers_apply"), "{seen:?}");
    let seen = shown(&app, &mut d, Hand { choose: Some(("papers_filler", 1)), ..Hand::default() });
    assert!(seen.iter().any(|id| id == "papers_preheat") && !seen.iter().any(|id| id == "papers_apply"), "{seen:?}");
    let undo = app.session.undo.len();
    place(&mut app, &mut d).unwrap();
    let saved = app.session.doc.welds[0].settings.clone();
    assert_eq!((saved.wps.as_deref(), saved.process.as_deref(), saved.position.as_deref()), (Some("WPS-017"), Some("141"), Some("PB")));
    assert_eq!((saved.filler.as_deref(), saved.density), (Some("ISO 14341-A G 3Si1"), Some(7850.0)));
    assert_eq!(saved.treatment.and_then(|t| t.preheat).as_deref(), Some("min 100 °C"));
    assert_eq!((app.session.doc.weld_procedures.len(), app.session.undo.len()), (1, undo + 1), "the design's copy, in the weld's own step");
    app.run("edit.undo", json!({})).unwrap();
    assert!(app.session.doc.welds.is_empty() && app.session.doc.weld_procedures.is_empty());
    app.run("edit.redo", json!({})).unwrap();

    // changed in the library: marked, and not changed until Apply is clicked
    app.run("weld.library.set", json!({"procedure": wps("135")})).unwrap();
    let id = app.session.doc.welds[0].id;
    edit(&mut app, id);
    let mut d = app.dialog.take().expect("Edit Weld opens the Weld panel");
    let seen = shown(&app, &mut d, Hand::default());
    assert!(seen.iter().any(|id| id == "papers_apply"), "{seen:?}");
    let process = |d: &Dialog| if let Kind::Weld(state) = &d.kind { state.panel.process.clone() } else { String::new() };
    assert_eq!(process(&d), "141");
    shown(&app, &mut d, Hand { press: Some("papers_apply"), ..Hand::default() });
    assert_eq!(process(&d), "135");
    let seen = shown(&app, &mut d, Hand::default());
    assert!(!seen.iter().any(|id| id == "papers_apply"), "{seen:?}");
    place(&mut app, &mut d).unwrap();
    assert_eq!(app.session.doc.welds[0].settings.process.as_deref(), Some("135"));
    assert_eq!(app.session.doc.weld_procedures[0].procedure.cover.processes, ["135"]);

    // another WPS-017, as a design from elsewhere holds it: it counts, and one line says so
    let mut theirs = wps("135");
    theirs["note"] = json!("another shop's");
    app.run("weld.procedure.set", json!({"procedure": theirs})).unwrap();
    edit(&mut app, id);
    let mut d = app.dialog.take().expect("Edit Weld opens the Weld panel");
    let seen = shown(&app, &mut d, Hand::default());
    assert!(seen.iter().any(|id| id == "papers_another") && !seen.iter().any(|id| id == "papers_apply"), "{seen:?}");
}

/// The treatment of a procedure picked stands in the boxes, where it can be added to. Another procedure picked takes
/// back the parts the first one gave, and leaves what was typed.
#[test]
fn a_procedures_treatment_stands_in_the_boxes_f038m() {
    crate::i18n::install();
    let folder = Folder(std::env::temp_dir().join(format!("solidcraft-panel-treatment-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&folder.0);
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.session.plugin_state.user.user_settings_dir = Some(folder.0.clone());
    let cover = json!({"processes": ["135"]});
    for procedure in [
        json!({"number": "WPS-1", "preheat": "min 100 °C", "interpass": "max 250 °C", "cover": cover}),
        json!({"number": "WPS-2", "interpass": "max 200 °C", "cover": cover}),
        json!({"number": "WPS-3", "cover": cover}),
    ] {
        app.run("weld.library.set", json!({"procedure": procedure})).unwrap();
    }
    let boxes = |d: &Dialog| {
        let Kind::Weld(state) = &d.kind else { panic!() };
        [state.panel.preheat.clone(), state.panel.interpass.clone(), state.panel.pwht.clone()]
    };
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].items = tee(&mut app, 0);
    shown(&app, &mut d, Hand { choose: Some(("papers_procedure", 1)), ..Hand::default() });
    assert_eq!(boxes(&d), ["min 100 °C", "max 250 °C", ""]);
    let seen = shown(&app, &mut d, Hand::default());
    assert!(seen.iter().any(|id| id == "papers_preheat") && seen.iter().any(|id| id == "papers_interpass"), "{seen:?}");
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.pwht = "580 °C 2 h".into();
    assert_eq!(request(&d).unwrap()["treatment"], json!({"preheat": "min 100 °C", "interpass": "max 250 °C", "pwht": "580 °C 2 h"}));
    // switching to an interpass-only procedure takes back WPS-1's preheat and replaces interpass, keeping manual PWHT
    shown(&app, &mut d, Hand { choose: Some(("papers_procedure", 2)), ..Hand::default() });
    assert_eq!(boxes(&d), ["", "max 200 °C", "580 °C 2 h"]);
    // adding a manual preheat and switching to WPS-3 takes back WPS-2's interpass and keeps manual preheat & PWHT
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.preheat = "shop 120 °C".into();
    shown(&app, &mut d, Hand { choose: Some(("papers_procedure", 3)), ..Hand::default() });
    assert_eq!(boxes(&d), ["shop 120 °C", "", "580 °C 2 h"]);
}

/// Switching an older (v0.80.0) weld with a legacy combined preheat string from WPS-1 to an interpass-only WPS-2
/// splits the legacy string against WPS-1 first so the old combined text is not left beside the new interpass.
#[test]
fn switching_a_legacy_weld_to_an_interpass_only_procedure_cleans_preheat() {
    crate::i18n::install();
    let folder = Folder(std::env::temp_dir().join(format!("solidcraft-panel-legacy-switch-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&folder.0);
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.session.plugin_state.user.user_settings_dir = Some(folder.0.clone());
    let cover = json!({"processes": ["135"]});
    app.run("weld.procedure.set", json!({"procedure": {"number": "WPS-1", "preheat": "min 100 °C", "interpass": "max 250 °C", "cover": cover}}))
        .unwrap();
    app.run("weld.procedure.set", json!({"procedure": {"number": "WPS-OLD-IP", "interpass": "max 250 °C", "cover": cover}})).unwrap();
    app.run("weld.procedure.set", json!({"procedure": {"number": "WPS-2", "interpass": "max 200 °C", "cover": cover}})).unwrap();
    for (n, wps, preheat, want_preheat) in
        [(0, "WPS-1", "min 100 °C, interpass max 250 °C", "min 100 °C"), (1, "WPS-OLD-IP", "interpass max 250 °C", "")]
    {
        let mut d = Dialog::for_command(&app, "weld.create").unwrap();
        d.inputs[0].items = tee(&mut app, n);
        let Kind::Weld(state) = &mut d.kind else { panic!() };
        state.panel.wps = wps.into();
        state.panel.preheat = preheat.into();
        place(&mut app, &mut d).unwrap();

        let id = app.session.doc.welds.last().unwrap().id;
        edit(&mut app, id);
        let mut d = app.dialog.take().expect("Edit Weld opens the Weld panel");
        // index 1: WPS-1, index 2: WPS-OLD-IP, index 3: WPS-2
        shown(&app, &mut d, Hand { choose: Some(("papers_procedure", 3)), ..Hand::default() });
        let Kind::Weld(state) = &d.kind else { panic!() };
        assert_eq!(
            (state.panel.wps.as_str(), state.panel.preheat.as_str(), state.panel.interpass.as_str()),
            ("WPS-2", want_preheat, "max 200 °C"),
            "{wps}"
        );
    }

    // 1) picking "None of these" then WPS-2 on the v0.80.0 combined weld still splits the legacy preheat
    let first_id = app.session.doc.welds[0].id;
    edit(&mut app, first_id);
    let mut d = app.dialog.take().expect("Edit Weld opens the Weld panel");
    shown(&app, &mut d, Hand { choose: Some(("papers_procedure", 0)), ..Hand::default() });
    shown(&app, &mut d, Hand { choose: Some(("papers_procedure", 3)), ..Hand::default() });
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert_eq!((state.panel.wps.as_str(), state.panel.preheat.as_str(), state.panel.interpass.as_str()), ("WPS-2", "min 100 °C", "max 200 °C"));

    // 2) retyping wps to WPS-2 then clicking Apply splits the legacy preheat cleanly
    edit(&mut app, first_id);
    let mut d = app.dialog.take().expect("Edit Weld opens the Weld panel");
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.wps = "WPS-2".into();
    shown(&app, &mut d, Hand { press: Some("papers_apply"), ..Hand::default() });
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert_eq!((state.panel.wps.as_str(), state.panel.preheat.as_str(), state.panel.interpass.as_str()), ("WPS-2", "min 100 °C", "max 200 °C"));

    // 3) revising WPS-1 (moving legacy combined text into taken_out) then picking WPS-2 still splits it cleanly
    app.run("weld.procedure.set", json!({"procedure": {"number": "WPS-1", "cover": cover}})).unwrap();
    edit(&mut app, first_id);
    let mut d = app.dialog.take().expect("Edit Weld opens the Weld panel");
    shown(&app, &mut d, Hand { choose: Some(("papers_procedure", 3)), ..Hand::default() });
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert_eq!((state.panel.wps.as_str(), state.panel.preheat.as_str(), state.panel.interpass.as_str()), ("WPS-2", "min 100 °C", "max 200 °C"));

    // 4) Case B: library-only WPS-1 in a fresh design (no design procedures) -> picking WPS-2 splits via library fallback
    let lib_folder = Folder(std::env::temp_dir().join(format!("solidcraft-panel-legacy-lib-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&lib_folder.0);
    let mut fresh = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    fresh.session.plugin_state.user.user_settings_dir = Some(lib_folder.0.clone());
    fresh
        .run("weld.library.set", json!({"procedure": {"number": "WPS-1", "preheat": "min 100 °C", "interpass": "max 250 °C", "cover": cover}}))
        .unwrap();
    fresh.run("weld.library.set", json!({"procedure": {"number": "WPS-2", "interpass": "max 200 °C", "cover": cover}})).unwrap();
    assert!(fresh.session.doc.weld_procedures.is_empty());
    let mut d = Dialog::for_command(&fresh, "weld.create").unwrap();
    d.inputs[0].items = tee(&mut fresh, 0);
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.wps = "WPS-1".into();
    state.panel.preheat = "min 100 °C, interpass max 250 °C".into();
    place(&mut fresh, &mut d).unwrap();
    assert!(fresh.session.doc.weld_procedures.is_empty());

    let id = fresh.session.doc.welds[0].id;
    edit(&mut fresh, id);
    let mut d = fresh.dialog.take().expect("Edit Weld opens the Weld panel");
    // index 1: library WPS-1, index 2: library WPS-2
    shown(&fresh, &mut d, Hand { choose: Some(("papers_procedure", 2)), ..Hand::default() });
    let Kind::Weld(state) = &d.kind else { panic!() };
    assert_eq!((state.panel.wps.as_str(), state.panel.preheat.as_str(), state.panel.interpass.as_str()), ("WPS-2", "min 100 °C", "max 200 °C"));
}

#[test]
fn a_procedure_picked_in_place_of_another_leaves_nothing_of_it() {
    crate::i18n::install();
    let folder = Folder(std::env::temp_dir().join(format!("solidcraft-panel-another-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&folder.0);
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.session.plugin_state.user.user_settings_dir = Some(folder.0.clone());
    let filler = json!({"designation": "ISO 14341-A G 3Si1", "density": 7850});
    app.run("weld.library.set", json!({"procedure": {"number": "WPS-1", "cover": {"processes": ["141"]}, "filler": filler}})).unwrap();
    app.run("weld.library.set", json!({"procedure": {"number": "WPS-2", "cover": {"positions": ["PB"]}}})).unwrap();
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].items = tee(&mut app, 0);
    let boxes = |d: &Dialog| {
        let Kind::Weld(state) = &d.kind else { panic!() };
        let panel = &state.panel;
        [&panel.wps, &panel.process, &panel.position, &panel.filler, &panel.density].map(String::clone)
    };
    let before = boxes(&d);
    // (neither says everything, so they stand in the library's order; the new weld is in 135)
    shown(&app, &mut d, Hand { choose: Some(("papers_procedure", 1)), ..Hand::default() });
    assert_eq!(boxes(&d), ["WPS-1", "141", before[2].as_str(), "ISO 14341-A G 3Si1", "7850"]);
    shown(&app, &mut d, Hand { choose: Some(("papers_procedure", 2)), ..Hand::default() });
    assert_eq!(boxes(&d), ["WPS-2", before[1].as_str(), "PB", before[3].as_str(), before[4].as_str()]);

    // a weld that cannot be made says why, not that a procedure is still being read
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.papers.wanted = Some("WPS-1".into());
    let good = request(&d).unwrap();
    assert_eq!(run(&mut app, &d, "weld.create", good).unwrap_err(), tr!("ui.weld.papers.reading"));
    assert_ne!(run(&mut app, &d, "weld.create", json!({"weld_type": "no such weld"})).unwrap_err(), tr!("ui.weld.papers.reading"));

    // a reading that broke off is told once, and is not waited for
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.papers.wanted = None;
    state.papers.job = Some(Slot::default());
    let seen = shown(&app, &mut d, Hand::default());
    assert!(seen.iter().any(|id| id == "papers_unread"), "{seen:?}");
}
