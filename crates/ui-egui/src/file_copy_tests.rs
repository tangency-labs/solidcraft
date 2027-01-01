//! An agent's `file.copy`: made beside the window, on the design shown and in a background tab.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};

use serde_json::{Value, json};

use crate::scenario::Harness;

/// The desktop app with an assembly saved in `design/`, its part linked from `parts/`, and an empty
/// folder `backup/`.
struct Copying {
    h: Harness,
    dir: PathBuf,
    source: PathBuf,
    /// The assembly's design id and tab.
    document: String,
    tab: u64,
    background: bool,
    requests: Sender<crate::ControlRequest>,
    /// Lets the held copy go on.
    release: Option<Sender<()>>,
}

impl Copying {
    /// `background`: another tab is shown. `beside`: as in the app; else commands run on the
    /// window thread.
    fn new(name: &str, background: bool, beside: bool) -> Self {
        let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("sc-copy-{name}-{background}-{beside}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for sub in ["design", "parts", "backup"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        let part = dir.join("parts/Part.sc");
        let mut other = solidcraft_engine::Session::default();
        other.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        other.execute("file.save", &json!({"path": part})).unwrap();

        let mut h = Harness::new();
        h.app.home.open = false;
        let source = dir.join("design/Assembly.sc");
        h.app.run("component.insert_design", json!({"path": part})).unwrap();
        h.app.run("file.save", json!({"path": source})).unwrap();
        h.app.session.settle_feature_checks(true);
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        h.app.preferences.agent_off_thread = beside;
        let (document, tab) = (h.app.session.document_id.clone(), h.app.docs.current_tab());
        if background {
            crate::documents::new_tab(&mut h.app);
        }
        let (requests, rx) = std::sync::mpsc::channel();
        h.app.control_rx = Some(rx);
        h.frames(1);
        Self { h, dir, source, document, tab, background, requests, release: None }
    }

    fn send(&self, command: &str, params: Value) -> Receiver<Value> {
        let (req, reply) = crate::ControlRequest::new("engine.execute", json!({"document": self.document, "command": command, "params": params}));
        self.requests.send(req).unwrap();
        reply
    }

    fn copy(&self, from: &Path, to: &Path) -> Receiver<Value> {
        self.send("file.copy", json!({"path": from, "destination": to}))
    }

    /// Sends a copy that computes until [`Self::release`]; what is sent after it is not held.
    fn copy_held(&mut self, to: &Path) -> Receiver<Value> {
        let (release, gate) = std::sync::mpsc::channel();
        self.h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(gate)));
        self.release = Some(release);
        let reply = self.copy(&self.source, to);
        self.h.frames(3);
        self.h.app.apply_gate = None;
        assert_eq!(self.waiting(), (1, 0), "background {}: it computes beside the window", self.background);
        assert!(matches!(reply.try_recv(), Err(TryRecvError::Empty)));
        assert!(!to.exists(), "held");
        reply
    }

    fn release(&mut self) {
        self.release.take().unwrap().send(()).unwrap();
    }

    fn backup(&self, name: &str) -> PathBuf {
        self.dir.join("backup").join(name)
    }

    /// The requests of the assembly's design: how many compute beside the window, how many wait.
    fn waiting(&self) -> (usize, usize) {
        if self.background {
            let jobs = &self.h.app.docs.slot_for_tab(self.tab).unwrap().jobs.chat_jobs;
            (jobs.answering.len(), jobs.held.len())
        } else {
            (self.h.app.control_answering.len(), self.h.app.control_held.len())
        }
    }

    fn answer(&mut self, reply: &Receiver<Value>) -> Value {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            self.h.frames(1);
            if let Ok(v) = reply.try_recv() {
                return v;
            }
            assert!(std::time::Instant::now() < deadline, "no answer in time");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
}

impl Drop for Copying {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The design in the file without its links, and where those find their parts.
fn design_in(path: &Path) -> (Value, Vec<PathBuf>) {
    let doc = solidcraft_engine::io::read_design(&std::fs::read(path).unwrap()).unwrap();
    let linked = doc.links.values().map(|link| std::fs::canonicalize(path.parent().unwrap().join(&link.path)).unwrap()).collect();
    let mut design: Value = serde_json::from_str(&doc.to_json()).unwrap();
    design["links"] = Value::Null;
    (design, linked)
}

/// A copy of a large design with its links changed held the window 12 to 26 s. It is made beside
/// the window: frames go on, a design change sent after it runs, and the reply and the file are those
/// of a copy made on the window thread, as is the refusal to replace a file.
#[test]
fn an_agents_file_copy_is_made_beside_the_window() {
    for background in [false, true] {
        let mut c = Copying::new("beside", background, true);
        let to = c.backup("Assembly.sc");
        let undo = c.h.app.session.undo.len();
        let reply = c.copy_held(&to);
        let change = c.send("solid.box", json!({"corner": [50, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new_body"}));
        let changed = c.answer(&change);
        assert_eq!(changed["ok"], true, "a design change does not wait for the copy: {changed}");
        assert_eq!(c.h.app.session.undo.len(), if background { undo } else { undo + 1 });
        c.release();
        let got = c.answer(&reply);
        assert_eq!(got["ok"], true, "{got}");

        let mut here = Copying::new("beside", background, false);
        let to_here = here.backup("Assembly.sc");
        let reply = here.copy(&here.source, &to_here);
        let got_here = here.answer(&reply);
        let named = |reply: &Value, c: &Copying| {
            let dir = json!(c.dir).to_string();
            let mut v = serde_json::from_str::<Value>(&reply.to_string().replace(dir.trim_matches('"'), "<dir>")).unwrap();
            if let Some(o) = v.as_object_mut() {
                o.remove("revisions");
            }
            v
        };
        assert_eq!(named(&got, &c), named(&got_here, &here), "background {background}: the same reply");
        let ((copied, parts), (source, source_parts)) = (design_in(&to), design_in(&c.source));
        assert_eq!(parts, source_parts, "its links find the same parts");
        assert_eq!(parts.len(), 1);
        assert_eq!(copied, source, "the same design");
        assert_eq!(design_in(&to_here).1.len(), 1);

        // Never replaces a file, and says so as before.
        let before = std::fs::read(&to).unwrap();
        let reply = c.copy(&c.source, &to);
        let refused = c.answer(&reply);
        let reply = here.copy(&here.source, &to_here);
        let refused_here = here.answer(&reply);
        assert_eq!(refused["ok"], false, "{refused}");
        assert_eq!(named(&refused, &c), named(&refused_here, &here), "background {background}: the same refusal");
        assert_eq!(std::fs::read(&to).unwrap(), before);
    }
}

/// A save sent after a copy waits for it, so the copy holds the design as it was, and a copy of the
/// copy waits for the first one.
#[test]
fn a_save_sent_after_a_file_copy_waits_for_it() {
    for background in [false, true] {
        let mut c = Copying::new("order", background, true);
        let (to, again) = (c.backup("Before.sc"), c.backup("Again.sc"));
        let (before, _) = design_in(&c.source);
        let copy = c.copy_held(&to);
        let change = c.send("solid.box", json!({"corner": [50, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new_body"}));
        assert_eq!(c.answer(&change)["ok"], true);
        let save = c.send("file.save", json!({}));
        let second = c.copy(&to, &again);
        c.h.frames(5);
        assert_eq!(c.waiting(), (1, 2), "background {background}: the save and the second copy wait");
        assert!(matches!(save.try_recv(), Err(TryRecvError::Empty)));
        assert_eq!(design_in(&c.source).0, before, "not saved yet");
        c.release();
        for reply in [&copy, &save, &second] {
            let got = c.answer(reply);
            assert_eq!(got["ok"], true, "background {background}: {got}");
        }
        let features = |path: &Path| solidcraft_engine::io::read_design(&std::fs::read(path).unwrap()).unwrap().features.len();
        let saved = features(&c.source);
        assert_eq!((features(&to), features(&again)), (saved - 1, saved - 1), "the copies are the design before the change");
    }
}

/// A save sent after a copy still waits for it when another tab is shown in between, so the copy
/// keeps the design before the save — while a save on the newly shown tab does not wait for the
/// first tab's copy.
#[test]
fn a_save_sent_after_a_file_copy_still_waits_across_a_tab_switch() {
    let mut c = Copying::new("switch", false, true);
    let to = c.backup("BeforeSwitch.sc");
    let other_path = c.dir.join("design/Other.sc");
    let (before, _) = design_in(&c.source);
    let copy = c.copy_held(&to);
    let change = c.send("solid.box", json!({"corner": [50, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new_body"}));
    assert_eq!(c.answer(&change)["ok"], true);

    // Switch to a fresh tab while the first design's copy is still running in `control_answering`.
    crate::documents::new_tab(&mut c.h.app);
    c.h.app.run("solid.box", json!({"length": 4, "width": 4, "height": 4})).unwrap();
    c.h.app.session.settle_feature_checks(true);
    let other_doc = c.h.app.session.document_id.clone();

    // A save for the first (now background) design must wait for its copy in `control_answering`.
    let save = c.send("file.save", json!({}));
    // Meanwhile a save for the unrelated newly shown design must NOT wait for the first tab's copy.
    let (other_req, other_save) =
        crate::ControlRequest::new("engine.execute", json!({"document": other_doc, "command": "file.save", "params": {"path": other_path}}));
    c.requests.send(other_req).unwrap();
    c.h.frames(5);
    assert_eq!(c.answer(&other_save)["ok"], true, "unrelated tab's save must not wait for first tab's copy");
    assert!(matches!(save.try_recv(), Err(TryRecvError::Empty)), "first design's save must wait for its copy");
    assert_eq!(c.h.app.docs.slot_for_tab(c.tab).unwrap().jobs.chat_jobs.held.len(), 1);
    assert_eq!(design_in(&c.source).0, before, "first design not saved yet");

    c.release();
    for reply in [&copy, &save] {
        let got = c.answer(reply);
        assert_eq!(got["ok"], true, "{got}");
    }
    let features = |path: &Path| solidcraft_engine::io::read_design(&std::fs::read(path).unwrap()).unwrap().features.len();
    let saved = features(&c.source);
    assert_eq!(features(&to), saved - 1, "the copy holds the design before the save");
}

/// Its tab closed while it is made, a copy is answered with an error that says so.
#[test]
fn a_file_copy_whose_tab_closes_is_answered() {
    let mut c = Copying::new("closed", true, true);
    let reply = c.copy_held(&c.backup("Assembly.sc"));
    let index = c.h.app.docs.tab_index(c.tab).unwrap();
    crate::documents::close(&mut c.h.app, index, true);
    let got = c.answer(&reply);
    assert_eq!(got["ok"], false, "{got}");
    assert!(got["error"].as_str().is_some_and(|e| e.contains("the design tab was closed")), "{got}");
    c.release();
}
