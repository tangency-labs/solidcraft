//! Save and Save As where the host has no save dialog, as the web app in Firefox and Safari.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use serde_json::json;

use super::*;
use crate::scenario::Harness;

type Files = Rc<RefCell<BTreeMap<String, Vec<u8>>>>;

/// A window on a browser's storage: `pick_save` shows no dialog and replaces the own files only.
fn browser() -> (Harness, Files) {
    let mut h = Harness::new();
    h.app.home.open = false;
    let files = Files::default();
    let (own, taken) = (h.app.services.save_dialog_own.clone(), files.clone());
    h.app.services.pick_save = Some(Box::new(move |name, _| {
        let mut path = format!("/opfs/{name}");
        if taken.borrow().contains_key(&path) && !own.borrow().contains(&path) {
            path = path.replace(".sc", " (numbered).sc");
        }
        Box::pin(std::future::ready(Some(path)))
    }));
    let looked = files.clone();
    h.app.services.stored_file = Some(Box::new(move |name| {
        let path = format!("/opfs/{name}");
        Stored { taken: looked.borrow().contains_key(&path), path }
    }));
    let writes = files.clone();
    h.app.services.persist_design = Some(Box::new(move |path, bytes| {
        writes.borrow_mut().insert(path, bytes);
        let (done, reply) = std::sync::mpsc::channel();
        let _ = done.send(Ok(()));
        reply
    }));
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
    (h, files)
}

fn typed(h: &mut Harness, text: &str) {
    h.app.save_name.as_mut().expect("the window asks for the name").text = text.into();
    h.frames(2);
}

fn click(h: &mut Harness, handle: &str) {
    h.step(&json!({"click": {"handle": handle}})).unwrap();
    h.frames(3);
    h.settle();
}

/// Enter while the name has the keyboard, as after typing it.
fn enter(h: &mut Harness) {
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(3);
    h.settle();
}

fn names(files: &Files) -> Vec<String> {
    files.borrow().keys().cloned().collect()
}

#[test]
fn a_typed_name_keeps_an_extension_the_save_can_write() {
    let extensions: Vec<String> = solidcraft_engine::io::formats::DESIGN_SAVE_EXTS.iter().map(|e| e.to_string()).collect();
    for (text, file) in [
        ("Bracket", Some("Bracket.sc")),
        ("  Bracket ", Some("Bracket.sc")),
        ("Bracket v1.2", Some("Bracket v1.2.sc")),
        ("Bracket.SC", Some("Bracket.SC")),
        ("Bracket.json", Some("Bracket.json")),
        (".sc", Some(".sc.sc")),
        ("", None),
        ("   ", None),
    ] {
        assert_eq!(file_name(text, "sc", &extensions).as_deref(), file, "`{text}`");
    }
}

/// #10683: the first Save asks for the name, and the design is stored under it, not as Untitled.
#[test]
fn the_first_save_asks_for_the_name_and_stores_the_design_under_it() {
    let (mut h, files) = browser();
    crate::toolbar::save(&mut h.app);
    h.frames(3);
    assert!(names(&files).is_empty(), "nothing is stored before the answer");
    assert_eq!(h.app.save_name.as_ref().map(|ask| ask.text.as_str()), Some("Untitled"));
    typed(&mut h, "");
    click(&mut h, "dialog:ok");
    assert!(h.app.save_name.is_some() && names(&files).is_empty(), "a save needs a name");
    enter(&mut h);
    assert!(h.app.save_name.is_some() && names(&files).is_empty(), "nor does Enter save without one");
    typed(&mut h, "my_present project");
    enter(&mut h);
    assert_eq!(names(&files), ["/opfs/my_present project.sc"]);
    assert_eq!(h.app.session.path.as_deref(), Some("/opfs/my_present project.sc"));
    assert!(!h.app.session.is_dirty());

    // Saved once, Save writes the same file and asks nothing.
    h.app.run("solid.sphere", json!({"diameter": 4})).unwrap();
    let before = files.borrow().clone();
    crate::toolbar::save(&mut h.app);
    h.frames(3);
    h.settle();
    assert!(h.app.save_name.is_none());
    assert_eq!(names(&files), ["/opfs/my_present project.sc"]);
    assert_ne!(*files.borrow(), before, "the file holds the sphere too");
}

#[test]
fn cancel_stores_nothing_and_leaves_the_design_unsaved() {
    let (mut h, files) = browser();
    crate::toolbar::save_as(&mut h.app);
    h.frames(3);
    click(&mut h, "dialog:cancel");
    assert!(h.app.save_name.is_none() && names(&files).is_empty());
    assert!(h.app.session.is_dirty() && h.app.session.path.is_none());
}

/// A stored design is replaced only once that is agreed to; the first offer is a free name.
#[test]
fn a_stored_design_is_replaced_only_after_the_question() {
    let (mut h, files) = browser();
    files.borrow_mut().insert("/opfs/Untitled.sc".into(), b"other".to_vec());
    files.borrow_mut().insert("/opfs/Project.sc".into(), b"old".to_vec());
    crate::toolbar::save_as(&mut h.app);
    h.frames(3);
    assert_eq!(h.app.save_name.as_ref().map(|ask| ask.text.as_str()), Some("Untitled (2)"));
    typed(&mut h, "Project");
    click(&mut h, "dialog:ok");
    assert!(h.app.save_name.as_ref().is_some_and(|ask| ask.replacing));
    assert_eq!(files.borrow().get("/opfs/Project.sc").map(Vec::as_slice), Some(&b"old"[..]));
    // Enter, held from the name, keeps the stored design and goes back to the name.
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(2);
    assert_eq!(files.borrow().get("/opfs/Project.sc").map(Vec::as_slice), Some(&b"old"[..]));
    assert!(h.app.save_name.as_ref().is_some_and(|ask| !ask.replacing && ask.text == "Project"));
    click(&mut h, "dialog:ok");
    click(&mut h, "dialog:ok");
    assert_eq!(names(&files), ["/opfs/Project.sc", "/opfs/Untitled.sc"], "no numbered copy");
    let stored = files.borrow().get("/opfs/Project.sc").cloned().unwrap();
    assert_eq!(solidcraft_engine::io::read_design(&stored).unwrap().features.len(), 1);
    assert_eq!(files.borrow().get("/opfs/Untitled.sc").map(Vec::as_slice), Some(&b"other"[..]));
}

/// Text and Enter that come in one frame (a slow frame, a paste, an input method) save under that
/// text, not under the name shown before: Save As then leaves the original as it was.
#[test]
fn text_typed_in_the_frame_of_enter_is_the_name() {
    let press = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    let (mut h, files) = browser();
    crate::toolbar::save(&mut h.app);
    h.frames(3);
    typed(&mut h, "First");
    enter(&mut h);
    let original = files.borrow().clone();
    assert_eq!(names(&files), ["/opfs/First.sc"]);
    h.app.run("solid.sphere", json!({"diameter": 4})).unwrap();
    for (text, stored) in [("Second", 2), ("First", 2)] {
        crate::toolbar::save_as(&mut h.app);
        h.frames(3);
        h.frame_with(vec![egui::Event::Text(text.into()), press(egui::Key::Enter)]);
        h.frames(3);
        h.settle();
        assert_eq!(names(&files).len(), stored, "{text}");
        assert_eq!(files.borrow().get("/opfs/First.sc"), original.get("/opfs/First.sc"), "{text}: the original is as it was");
    }
    assert_eq!(names(&files), ["/opfs/First.sc", "/opfs/Second.sc"]);
    assert!(h.app.save_name.as_ref().is_some_and(|ask| ask.replacing), "the name of the first design asks before it is replaced");
}

/// The file of a design in another tab is not replaced under it.
#[test]
fn a_design_open_in_another_tab_is_not_replaced() {
    let (mut h, files) = browser();
    crate::toolbar::save(&mut h.app);
    h.frames(3);
    typed(&mut h, "First");
    click(&mut h, "dialog:ok");
    let first = files.borrow().clone();
    crate::documents::open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
    h.app.run("solid.sphere", json!({"diameter": 4})).unwrap();
    crate::toolbar::save(&mut h.app);
    h.frames(3);
    typed(&mut h, "First");
    click(&mut h, "dialog:ok");
    assert!(h.app.save_name.as_ref().is_some_and(|ask| !ask.replacing), "still asks for another name");
    assert_eq!(*files.borrow(), first);
    typed(&mut h, "Second");
    click(&mut h, "dialog:ok");
    assert_eq!(names(&files), ["/opfs/First.sc", "/opfs/Second.sc"]);
}

/// Closing an unsaved design with Save waits for the name, and Cancel there keeps the tab.
#[test]
fn closing_with_save_waits_for_the_name() {
    let (mut h, files) = browser();
    crate::documents::open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
    h.app.run("solid.sphere", json!({"diameter": 4})).unwrap();
    for (answer, tabs) in [("dialog:cancel", 2), ("dialog:ok", 1)] {
        crate::documents::control(&mut h.app, &json!({"action": "close", "index": 1}));
        crate::documents::control(&mut h.app, &json!({"answer": "save"}));
        h.frames(3);
        assert!(h.app.save_name.is_some());
        assert_eq!(h.app.docs.count(), 2, "the tab waits");
        click(&mut h, answer);
        assert_eq!(h.app.docs.count(), tabs, "{answer}");
    }
    assert_eq!(names(&files).len(), 1);
}

/// An export is a download: it takes its name as before.
#[test]
fn an_export_is_not_asked_for_a_name() {
    let (mut h, _) = browser();
    h.app.pick_save("part.step", &["step"], |_, _| {});
    assert!(h.app.save_name.is_none() && h.app.file_picker_busy());
}
