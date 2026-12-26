//! A save that pinned body names evaluates nothing after its file is written: a refresh then
//! could change the design again (prune the browser, solve the joints) after it was marked
//! saved, leaving it unsaved, `document.close` refused, and the file without the change.

use std::path::PathBuf;

use solidcraft_derive::json;
use solidcraft_doc::BrowserEntry;

use crate::Session;

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-save-refresh-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A box saved to `path`, then left with what the next save pins (body names cleared) and with
/// what the next refresh changes in the design: a browser entry for a feature that is gone, set
/// by hand as nothing else leaves one. It stands for any change a refresh makes, such as a joint
/// solve moving a part.
fn saved_box_with_work_left(path: &str) -> Session {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
    s.execute("file.save_as", &json!({"path": path})).unwrap();
    assert!(!s.is_dirty());
    let doc = s.doc_mut();
    doc.features[0].body_names.clear();
    doc.reserved_body_names.clear();
    doc.browser_order.insert("0/sketches".into(), vec![BrowserEntry::item("999999")]);
    assert!(s.is_dirty());
    s
}

#[test]
fn a_save_that_pins_names_leaves_the_design_clean_and_closable() {
    let dir = folder("direct");
    let path = dir.join("saved.sc").to_string_lossy().to_string();
    let mut s = saved_box_with_work_left(&path);
    s.execute("file.save", &json!({})).unwrap();
    assert!(!s.doc.features[0].body_names.is_empty(), "the save pins the names");
    assert!(!s.is_dirty(), "nothing changes the design after the save writes it");
    let disk = solidcraft_io::read_design(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(disk.features[0].body_names, s.doc.features[0].body_names);
    s.execute("document.close", &json!({})).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_save_on_a_copy_that_pins_names_is_taken_up_clean_and_closable() {
    let dir = folder("copy");
    let path = dir.join("saved.sc").to_string_lossy().to_string();
    let mut s = saved_box_with_work_left(&path);
    // As the window saves: on a copy, taken up when it is written.
    let mut copy = s.scratch();
    copy.path.clone_from(&s.path);
    copy.execute("file.save", &json!({})).unwrap();
    assert!(!copy.is_dirty(), "nothing changes the copy's design after it is written");
    s.adopt_save(&copy);
    assert_eq!(s.doc.features[0].body_names, copy.doc.features[0].body_names);
    assert!(!s.is_dirty(), "the save taken up leaves nothing unsaved");
    s.execute("document.close", &json!({})).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}
