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

#[test]
fn whose_a_certificate_is_stands_behind_a_click_and_in_no_picture_or_report() {
    crate::i18n::install();
    let folder = Folder(std::env::temp_dir().join(format!("solidcraft-panel-certificates-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&folder.0);
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.session.plugin_state.user.user_settings_dir = Some(folder.0.clone());
    for (welder, until) in [("W-07", "9999-12-31"), ("W-08", "2000-01-31")] {
        let certificate = json!({"welder_id": welder, "certificate_no": "EX-4711", "name": "Example Welder", "valid_until": until});
        app.run("weld.library.certificate.set", json!({"certificate": certificate})).unwrap();
    }
    let names = |seen: &[String]| seen.iter().any(|text| ["W-07", "W-08", "EX-4711", "Example Welder"].iter().any(|own| text.contains(own)));
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].items = tee(&mut app, 0);
    // nothing typed of what they cover: one is partly checked, the other has expired
    let seen = shown(&app, &mut d, Hand::default());
    let count = tr!("ui.weld.papers.certificates", covers = "0", partly = "1", expired = "1");
    assert!(seen.contains(&count) && !names(&seen), "{seen:?}");
    let seen = shown(&app, &mut d, Hand { press: Some("papers_whose"), ..Hand::default() });
    assert!(names(&seen), "{seen:?}");

    // a picture asked for, a problem report's or a markup's, and the Assistant's until it has come
    app.shots.queued.push((1, 0.0, 0));
    let seen = shown(&app, &mut d, Hand::default());
    assert!(seen.contains(&count) && !names(&seen), "{seen:?}");
    app.shots.queued.clear();
    let (reply, _answer) = std::sync::mpsc::channel();
    app.shots.pending.push((1, None, reply, f64::MAX));
    let seen = shown(&app, &mut d, Hand::default());
    assert!(!names(&seen), "{seen:?}");
    // what a problem report prints of the panel, the same with and without the picture under way
    let report = format!("{:#?}", d.kind);
    app.shots.pending.clear();
    assert!(names(&shown(&app, &mut d, Hand::default())), "back once the picture is there");
    assert_eq!(report, format!("{:#?}", d.kind));
    assert!(!names(&[report]));

    // the next panel does not show them
    let items = d.inputs[0].items.clone();
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].items = items;
    assert!(!names(&shown(&app, &mut d, Hand::default())));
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
    for procedure in [json!({"number": "WPS-1", "preheat": "min 100 °C", "cover": cover}), json!({"number": "WPS-2", "cover": cover})] {
        app.run("weld.library.set", json!({"procedure": procedure})).unwrap();
    }
    let boxes = |d: &Dialog| {
        let Kind::Weld(state) = &d.kind else { panic!() };
        [state.panel.preheat.clone(), state.panel.pwht.clone()]
    };
    let mut d = Dialog::for_command(&app, "weld.create").unwrap();
    d.inputs[0].items = tee(&mut app, 0);
    shown(&app, &mut d, Hand { choose: Some(("papers_procedure", 1)), ..Hand::default() });
    assert_eq!(boxes(&d), ["min 100 °C", ""]);
    let Kind::Weld(state) = &mut d.kind else { panic!() };
    state.panel.pwht = "580 °C 2 h".into();
    assert_eq!(request(&d).unwrap()["treatment"], json!({"preheat": "min 100 °C", "pwht": "580 °C 2 h"}));
    shown(&app, &mut d, Hand { choose: Some(("papers_procedure", 2)), ..Hand::default() });
    assert_eq!(boxes(&d), ["", "580 °C 2 h"]);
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
