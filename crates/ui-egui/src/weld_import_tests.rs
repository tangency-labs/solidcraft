#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::json;

use super::*;
use crate::scenario::Harness;

/// Two 1 mm sheets, the upper one's outer face at z = 2, and a file with a point on it (row 2) and
/// one in the air (row 3).
fn sheets() -> (Harness, String) {
    let mut h = Harness::new();
    h.app.home.open = false;
    for (name, z) in [("Lower", 0), ("Upper", 1)] {
        h.app.run("solid.box", json!({"length": 100, "width": 60, "height": 1, "corner": [0, 0, z], "body_name": name})).unwrap();
    }
    let path = h.dir.join("points.csv");
    std::fs::write(&path, "external_id,x_mm,y_mm,z_mm,diameter_mm\nSP001,25,40,2,5\nSP002,45,40,9,5\n").unwrap();
    (h, path.to_string_lossy().to_string())
}

fn window(h: &mut Harness) -> &mut ImportWeldPoints {
    h.app.weld_import.as_mut().expect("the window is open")
}

fn press_ok(h: &mut Harness) {
    h.frames(2);
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.frames(2);
}

/// The Welds folder's menu opens the window, which imports nothing until the file and where its
/// points lie are chosen. A refusal says which row and keeps what was filled in; with the rows that
/// fit asked for, the list says what became of each.
#[test]
fn the_welds_folder_opens_the_window_and_its_list_tells_of_every_row() {
    let (mut h, path) = sheets();
    let item = crate::browser::folder_items(&h.app, 0, "welds", "c0").into_iter().find(|i| i.id == COMMAND).expect("on the Welds folder's menu");
    assert!(crate::browser::folder_items(&h.app, 0, "weld_symbols", "c0").iter().all(|i| i.id != COMMAND), "not on the symbols' folder");
    crate::context_menu::run_item(&mut h.app, &item, egui::pos2(0.0, 0.0));
    h.frames(2);
    window(&mut h).path = Some(path);
    assert!(window(&mut h).params().is_none(), "where the points lie is not guessed");
    window(&mut h).coordinates = 1;
    press_ok(&mut h);
    let error = window(&mut h).error.clone().expect("row 3 is on no body");
    assert!(error.contains("row 3"), "{error}");
    assert!(h.app.session.doc.welds.is_empty());
    let undo = h.app.session.undo.len();
    window(&mut h).partial = true;
    press_ok(&mut h);
    let done = window(&mut h).done.as_ref().expect("the list");
    let lines: Vec<_> = done.lines.iter().map(|l| (l.row.as_str(), l.id.as_str(), l.weld.as_str(), l.what)).collect();
    assert_eq!(lines, [("3", "", "", "weld_import.failed"), ("2", "SP001", "W1", "weld_import.imported")], "what needs a look first");
    assert_eq!((h.app.session.doc.welds.len(), h.app.session.undo.len()), (1, undo + 1));
    h.step(&json!({"click": {"handle": "dialog:cancel"}})).unwrap();
    h.frames(2);
    assert!(h.app.weld_import.is_none(), "Close closes it");
}

/// W898: the list calls a weld as the Browser does, by its label where it has one.
#[test]
fn the_list_calls_a_weld_by_its_label_w898() {
    let called = |item: serde_json::Value| Line::of(&item, "weld_import.skipped").weld;
    assert_eq!(called(json!({"row": 2, "number": "W1", "label": "Rib", "reason": ""})), "Rib");
    assert_eq!(called(json!({"row": 2, "number": "W1", "reason": ""})), "W1");
}

/// Beside the window: the design changes only when the result is taken, and a window closed
/// meanwhile takes nothing.
#[test]
fn an_import_beside_the_window_is_taken_when_it_is_ready_and_dropped_on_cancel() {
    let (mut h, path) = sheets();
    h.app.apply_off_thread = Some(std::time::Duration::ZERO);
    for cancel in [true, false] {
        h.step(&json!({"start": COMMAND})).unwrap();
        let w = window(&mut h);
        (w.path, w.coordinates, w.partial) = (Some(path.clone()), 1, true);
        let ctx = h.ctx.clone();
        let mut w = h.app.weld_import.take().unwrap();
        begin(&mut h.app, &ctx, &mut w);
        // wait for the worker here and hand its result on, so no frame depends on its speed
        let result = w.working.take().expect("worked out beside the window").recv().unwrap();
        let (tx, rx) = mpsc::channel();
        w.working = Some(rx);
        h.app.weld_import = Some(w);
        h.frames(2);
        assert!(h.app.session.doc.welds.is_empty(), "nothing is taken before it is ready");
        if cancel {
            h.step(&json!({"key": "Escape"})).unwrap();
            assert!(h.app.weld_import.is_none(), "Esc closes the window");
            assert!(tx.send(result).is_err(), "and nobody waits for the result");
        } else {
            tx.send(result).ok().unwrap();
            h.frames(2);
            assert!(window(&mut h).done.is_some(), "{:?}", window(&mut h).error);
        }
        assert_eq!(h.app.session.doc.welds.len(), usize::from(!cancel));
    }
}

/// A program that runs the command opens no window, and a window waits, hidden, for its own design.
#[test]
fn a_call_opens_no_window_and_the_window_waits_for_its_design() {
    let (mut h, path) = sheets();
    h.app.run(COMMAND, json!({"path": path, "coordinates": "top_face", "partial": true})).unwrap();
    h.app.run(COMMAND, json!({})).unwrap_err();
    assert!(h.app.weld_import.is_none());
    open(&mut h.app);
    let own = window(&mut h).owner;
    window(&mut h).owner = own.wrapping_add(1);
    h.step(&json!({"key": "Escape"})).unwrap();
    assert!(h.app.weld_import.is_some() && crate::scenario::handle_at("weld_import:file").is_none(), "hidden, and Esc is not its own");
}
