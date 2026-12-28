//! An agent's export while every answering place is taken (`control_job::MAX_ANSWERING`): it
//! waits held, as a reading does since #28030, instead of running on the window thread.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::mpsc::{Receiver, Sender, TryRecvError};

use serde_json::{Value, json};

use crate::control_job::MAX_ANSWERING;
use crate::scenario::Harness;

/// The desktop app (`apply_off_thread` set) with a box, its checks ended, and a folder with
/// `here/part.stl` exported from it by the window. The path where the test's request is to
/// export `held/part.stl`.
fn box_exported_here(name: &str) -> (Harness, std::path::PathBuf, String) {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.apply_off_thread = Some(std::time::Duration::ZERO);
    assert!(h.app.preferences.agent_off_thread, "an agent's export runs on a copy by default");
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).expect("box");
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("sc-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for sub in ["here", "held"] {
        std::fs::create_dir_all(dir.join(sub)).expect("export folder");
    }
    h.app.run("file.export_stl", json!({"path": dir.join("here/part.stl").to_string_lossy()})).expect("export here");
    // Its checks ended: the export does not wait for them (#29136).
    h.app.session.settle_feature_checks(true);
    h.frames(1);
    let held = dir.join("held/part.stl").to_string_lossy().into_owned();
    (h, dir, held)
}

/// Every answering place taken by a reading computing on a copy, each until the test sends on
/// its sender.
fn answering_places_taken(h: &mut Harness) -> Vec<(Sender<Option<Value>>, Receiver<Value>)> {
    (0..MAX_ANSWERING).map(|_| h.app.hold_form_answer_for_test(None)).collect()
}

/// Frames until `reply` comes.
fn frames_until(h: &mut Harness, reply: &Receiver<Value>) -> Value {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        h.frames(1);
        if let Ok(v) = reply.try_recv() {
            return v;
        }
        assert!(std::time::Instant::now() < deadline, "no answer once an answering place freed");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// With four readings computing on copies, an agent's export waits held (it ran on the window
/// thread: minutes for a large assembly's STEP). Once a place frees, it runs on a copy and
/// writes the same file as an export here.
#[test]
fn an_export_waits_held_while_every_answering_place_is_taken() {
    let (mut h, dir, path) = box_exported_here("export-held");
    let mut places = answering_places_taken(&mut h);
    let (tx, rx) = std::sync::mpsc::channel();
    h.app.control_rx = Some(rx);
    let (req, reply) = crate::ControlRequest::new("engine.execute", json!({"command": "file.export_stl", "params": {"path": path}}));
    tx.send(req).unwrap();
    h.frames(3);
    assert_eq!(h.app.control_answering.len(), MAX_ANSWERING);
    assert_eq!(h.app.control_held.len(), 1, "the export waits held, not run on the window thread");
    assert!(matches!(reply.try_recv(), Err(TryRecvError::Empty)));
    assert!(!std::path::Path::new(&path).exists(), "nothing written while it waits");

    let _ = places.remove(0).0.send(Some(json!({"ok": true})));
    let got = frames_until(&mut h, &reply);
    assert_eq!(got["ok"], true, "{got}");
    assert!(h.app.control_held.is_empty());
    assert_eq!(std::fs::read(&path).unwrap(), std::fs::read(dir.join("here/part.stl")).unwrap(), "the same file as an export here");
    for (done, _) in places {
        let _ = done.send(Some(json!({"ok": true})));
    }
    h.frames(1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// What waits for an answering place still goes to the design it names once the person turned to
/// another one: a measurement, an export and a batch's dry run (#42338).
#[test]
fn what_waits_for_an_answering_place_goes_to_the_design_it_names() {
    let (mut h, dir, path) = box_exported_here("held-named");
    let named = h.app.session.document_id.clone();
    h.app.run("file.new", json!({"new_tab": true})).unwrap();
    h.app.run("solid.box", json!({"length": 3, "width": 3, "height": 3})).unwrap();
    h.app.session.settle_feature_checks(true);
    crate::documents::switch(&mut h.app, 0);
    h.frames(1);
    let places = answering_places_taken(&mut h);
    let (tx, rx) = std::sync::mpsc::channel();
    h.app.control_rx = Some(rx);
    let measure = json!({"command": "inspect.measure", "params": {}});
    let replies = [
        ("engine.execute", measure.clone()),
        ("engine.execute", json!({"command": "file.export_stl", "params": {"path": path}})),
        ("engine.batch", json!({"commands": [measure], "discard": true})),
    ]
    .map(|(method, mut params)| {
        params["document"] = json!(named);
        let (req, reply) = crate::ControlRequest::new(method, params);
        tx.send(req).unwrap();
        reply
    });
    h.frames(3);
    assert_eq!(h.app.control_held.len(), 3, "all wait");
    crate::documents::switch(&mut h.app, 1);
    assert_ne!(h.app.session.document_id, named);
    for (done, _) in places {
        let _ = done.send(Some(json!({"ok": true})));
    }
    let [measured, exported, tried] = replies.map(|reply| frames_until(&mut h, &reply));
    assert_eq!(exported["ok"], true, "{exported}");
    assert_eq!(std::fs::read(&path).unwrap(), std::fs::read(dir.join("here/part.stl")).unwrap(), "the named design's file");
    for reply in [&measured["result"], &tried["result"]["results"][0]] {
        let volume = reply["total"]["volume_mm3"].as_f64().unwrap_or_default();
        assert!((volume - 1000.0).abs() < 1e-6, "the named design's box: {reply}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// An export cancelled while it waits held for an answering place is answered at once: a design
/// change sent after it runs without waiting for a place to free.
#[test]
fn a_cancelled_held_export_does_not_keep_a_design_change_waiting() {
    let (mut h, dir, path) = box_exported_here("export-held-cancelled");
    let places = answering_places_taken(&mut h);
    let (tx, rx) = std::sync::mpsc::channel();
    h.app.control_rx = Some(rx);
    let (export, export_reply) = crate::ControlRequest::new("engine.execute", json!({"command": "file.export_stl", "params": {"path": path}}));
    let ticket = std::sync::Arc::clone(&export.ticket);
    tx.send(export).unwrap();
    h.frames(3);
    assert_eq!(h.app.control_held.len(), 1, "the export waits held");
    ticket.cancel();
    let (change, change_reply) = crate::ControlRequest::new(
        "engine.execute",
        json!({"command": "solid.box", "params": {"corner": [20, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new_body"}}),
    );
    tx.send(change).unwrap();
    let got = frames_until(&mut h, &change_reply);
    assert_eq!(got["ok"], true, "{got}");
    let cancelled = export_reply.try_recv().expect("the cancelled export was answered");
    assert_eq!(cancelled["cancelled"], true, "{cancelled}");
    assert_eq!(h.app.control_answering.len(), MAX_ANSWERING, "no answering place freed meanwhile");
    assert!(h.app.control_held.is_empty());
    assert!(!std::path::Path::new(&path).exists(), "the cancelled export wrote nothing");
    for (done, _) in places {
        let _ = done.send(Some(json!({"ok": true})));
    }
    h.frames(1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The same for a design in a background tab: its export waits in the tab's queue while the
/// tab's answering places are taken, then runs on a copy.
#[test]
fn an_export_for_a_background_tab_waits_held_while_its_answering_places_are_taken() {
    let (mut h, dir, path) = box_exported_here("export-held-background");
    let (doc_a, tab_a) = (h.app.session.document_id.clone(), h.app.docs.current_tab());
    crate::documents::new_tab(&mut h.app);
    assert_ne!(h.app.docs.current_tab(), tab_a);
    let mut places = answering_places_taken(&mut h);
    let taken = std::mem::take(&mut h.app.control_answering);
    h.app.docs.slot_for_tab_mut(tab_a).unwrap().jobs.chat_jobs.answering.extend(taken);
    let (tx, rx) = std::sync::mpsc::channel();
    h.app.control_rx = Some(rx);
    let (req, reply) =
        crate::ControlRequest::new("engine.execute", json!({"document": doc_a, "command": "file.export_stl", "params": {"path": path}}));
    tx.send(req).unwrap();
    h.frames(3);
    let slot = h.app.docs.slot_for_tab(tab_a).unwrap();
    assert_eq!(slot.jobs.chat_jobs.answering.len(), MAX_ANSWERING);
    assert_eq!(slot.jobs.chat_jobs.held.len(), 1, "the export waits in the tab's queue, not run on the window thread");
    assert!(matches!(reply.try_recv(), Err(TryRecvError::Empty)));
    assert!(!std::path::Path::new(&path).exists(), "nothing written while it waits");

    let _ = places.remove(0).0.send(Some(json!({"ok": true})));
    let got = frames_until(&mut h, &reply);
    assert_eq!(got["ok"], true, "{got}");
    assert!(h.app.docs.slot_for_tab(tab_a).unwrap().jobs.chat_jobs.held.is_empty());
    assert_eq!(std::fs::read(&path).unwrap(), std::fs::read(dir.join("here/part.stl")).unwrap(), "the same file as an export here");
    for (done, _) in places {
        let _ = done.send(Some(json!({"ok": true})));
    }
    h.frames(1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The same for a design in a background tab: its cancelled export, held while the tab's answering
/// places are taken, does not keep a design change for that design waiting.
#[test]
fn a_cancelled_held_export_for_a_background_tab_does_not_keep_a_design_change_waiting() {
    let (mut h, dir, path) = box_exported_here("export-held-cancelled-background");
    let (doc_a, tab_a) = (h.app.session.document_id.clone(), h.app.docs.current_tab());
    crate::documents::new_tab(&mut h.app);
    assert_ne!(h.app.docs.current_tab(), tab_a);
    let places = answering_places_taken(&mut h);
    let taken = std::mem::take(&mut h.app.control_answering);
    h.app.docs.slot_for_tab_mut(tab_a).unwrap().jobs.chat_jobs.answering.extend(taken);
    let (tx, rx) = std::sync::mpsc::channel();
    h.app.control_rx = Some(rx);
    let (export, export_reply) =
        crate::ControlRequest::new("engine.execute", json!({"document": doc_a, "command": "file.export_stl", "params": {"path": path}}));
    let ticket = std::sync::Arc::clone(&export.ticket);
    tx.send(export).unwrap();
    h.frames(3);
    assert_eq!(h.app.docs.slot_for_tab(tab_a).unwrap().jobs.chat_jobs.held.len(), 1, "the export waits in the tab's queue");
    ticket.cancel();
    let (change, change_reply) = crate::ControlRequest::new(
        "engine.execute",
        json!({
            "document": doc_a,
            "command": "solid.box",
            "params": {"corner": [20, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new_body"}
        }),
    );
    tx.send(change).unwrap();
    let got = frames_until(&mut h, &change_reply);
    assert_eq!(got["ok"], true, "{got}");
    let cancelled = export_reply.try_recv().expect("the cancelled export was answered");
    assert_eq!(cancelled["cancelled"], true, "{cancelled}");
    let slot = h.app.docs.slot_for_tab(tab_a).unwrap();
    assert_eq!(slot.jobs.chat_jobs.answering.len(), MAX_ANSWERING, "no answering place freed meanwhile");
    assert!(slot.jobs.chat_jobs.held.is_empty());
    assert!(!std::path::Path::new(&path).exists(), "the cancelled export wrote nothing");
    for (done, _) in places {
        let _ = done.send(Some(json!({"ok": true})));
    }
    h.frames(1);
    let _ = std::fs::remove_dir_all(&dir);
}
