//! #27260: what Update Links reads for many links, on the paths it took before they were made
//! cheaper and on the paths it takes now: an evaluation shared by several links is handed to the
//! last of them instead of copied, and the design's occurrences are read once for each link that
//! changed instead of once for each joint.

use std::cell::Cell;
use std::path::{Path, PathBuf};

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

/// What an update reads, counted on this thread only.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Counts {
    /// Evaluated links copied for a link that shares their source.
    pub(super) eval_clones: usize,
    /// Passes over the design's occurrences made to find which joints sit on a link.
    pub(super) occurrence_scans: usize,
}

thread_local! {
    static COUNTS: Cell<Counts> = const { Cell::new(Counts { eval_clones: 0, occurrence_scans: 0 }) };
    static OLD: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn count(f: impl FnOnce(&mut Counts)) {
    COUNTS.with(|c| {
        let mut counts = c.get();
        f(&mut counts);
        c.set(counts);
    });
}

/// The counts since the last call.
fn take() -> Counts {
    COUNTS.with(|c| c.replace(Counts::default()))
}

/// Whether this thread reads as an update did before #27260.
pub(super) fn old_paths() -> bool {
    OLD.with(Cell::get)
}

/// Runs `f` taking the old paths when `old`.
fn with_paths<R>(old: bool, f: impl FnOnce() -> R) -> R {
    let before = OLD.with(|o| o.replace(old));
    let out = f();
    OLD.with(|o| o.set(before));
    out
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn scratch(case: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-link-reads-{case}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn save_box(path: &Path, height: f64) {
    let mut part = Session::default();
    run(&mut part, "solid.box", json!({"length": 10, "width": 20, "height": height, "body_name": "Plate"}));
    run(&mut part, "file.save", json!({"path": path}));
}

/// #3330's part: a plate 60 × 40 × 5 with a Ø 6 hole at x = `hx` (10 mm), saved at `path`. The
/// session stays open to edit the part as a user would.
fn plate(path: &Path) -> Session {
    let mut part = Session::default();
    run(&mut part, "parameters.add", json!({"name": "hx", "expression": "10 mm"}));
    run(&mut part, "solid.box", json!({"length": 60, "width": 40, "height": 5, "corner": [-30, -20, 0], "body_name": "Plate"}));
    run(&mut part, "solid.cylinder", json!({"diameter": 6, "height": 7, "base": ["hx", 0, -1], "operation": "cut", "name": "Hole"}));
    run(&mut part, "file.save", json!({"path": path}));
    part
}

/// Another Ø 6 hole through the plate at `x`.
fn hole(part: &mut Session, x: f64, name: &str) {
    run(part, "solid.cylinder", json!({"diameter": 6, "height": 7, "base": [x, 0, -1], "operation": "cut", "name": name}));
}

/// The plate at `file` linked in as `Plate<i>`, 200 mm × `i` along x, and grounded, with a pin
/// `Pin<i>` jointed into its hole.
fn pin_plate(s: &mut Session, file: &Path, i: usize) {
    let dx = 200.0 * i as f64;
    let name = format!("Plate{i}");
    run(s, "component.insert_design", json!({"path": file, "name": name, "translate": [dx, 0, 0]}));
    run(s, "occurrence.ground", json!({"occurrence": format!("{name}:1"), "grounded": true}));
    run(s, "solid.cylinder", json!({"diameter": 6, "height": 20, "base": [dx, 50, 0], "operation": "new", "body_name": format!("PinBody{i}")}));
    run(s, "component.create", json!({"name": format!("Pin{i}"), "parent": "root", "activate": false}));
    run(s, "component.move_bodies", json!({"bodies": [format!("PinBody{i}")], "component": format!("Pin{i}")}));
    let joint = json!({"type": "rigid", "name": format!("PinInHole{i}"), "flip": true,
        "a": {"occurrence": format!("{name}:1"), "circle": [13.0 + dx, 0, 5]},
        "b": {"occurrence": format!("Pin{i}:1"), "circle": [3.0 + dx, 50, 0]}});
    run(s, "joint.create", joint);
}

/// `links` plates, each its own file, each pinned, with a sketch attached to the top face of every
/// third one.
fn many_plates(dir: &Path, links: usize) -> (Session, Vec<Session>, Vec<PathBuf>) {
    let mut s = Session::default();
    let (mut parts, mut files) = (Vec::new(), Vec::new());
    for i in 0..links {
        let path = dir.join(format!("plate{i}.solidcraft"));
        parts.push(plate(&path));
        files.push(path.clone());
        pin_plate(&mut s, &path, i);
        if i % 3 == 0 {
            let dx = 200.0 * i as f64;
            run(&mut s, "sketch.create", json!({"plane": {"face": [dx + 25.0, 10, 5]}}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [dx + 20.0, 5], "p1": [dx + 24.0, 9]}));
            run(&mut s, "sketch.finish", json!({}));
        }
    }
    (s, parts, files)
}

/// What an update did: the reply or its error, the whole design, the joints as they solved, and
/// the counts.
fn update_result(s: &mut Session, old: bool) -> (String, String, Value, Counts, usize) {
    take();
    crate::tests::doc_copies::take();
    let reply = with_paths(old, || s.execute("component.update_links", &json!({})));
    let (counts, copies) = (take(), crate::tests::doc_copies::take());
    let reply = match reply {
        Ok(reply) => reply.to_string(),
        Err(e) => format!("error: {e}"),
    };
    (reply, s.doc.to_json(), run(s, "joint.list", json!({})), counts, copies)
}

fn reply_field(reply: &str, field: &str) -> Value {
    serde_json::from_str::<Value>(reply).unwrap_or_else(|e| panic!("{reply}: {e}"))[field].clone()
}

/// Many links, a few of them changed, with joints on their faces and sketches attached to them:
/// the same design, joints and notes come of the old paths and the new ones, with the occurrences
/// read once for each link that changed.
#[test]
fn many_plates_give_the_same_design_with_fewer_occurrence_reads() {
    let dir = scratch("many-plates");
    let links = 9;
    let (mut old_session, mut parts, files) = many_plates(&dir, links);
    let (mut new_session, ..) = many_plates(&dir, links);
    assert_eq!(old_session.doc.to_json(), new_session.doc.to_json(), "the two assemblies start alike");
    // Three of them gain a hole that takes the first one's place in the file; one of those has a sketch.
    let changed = [0usize, 4, 5];
    for &i in &changed {
        hole(&mut parts[i], -10.0, "Hole2");
        run(&mut parts[i], "file.save", json!({"path": files[i], "overwrite": true}));
    }
    let (old_reply, old_doc, old_joints, old, old_copies) = update_result(&mut old_session, true);
    let (new_reply, new_doc, new_joints, new, new_copies) = update_result(&mut new_session, false);
    assert_eq!(reply_field(&old_reply, "updated").as_array().map(Vec::len), Some(changed.len()), "{old_reply}");
    assert_eq!(old_reply, new_reply);
    assert_eq!(old_doc, new_doc, "the design differs");
    assert_eq!(old_joints, new_joints);
    println!("many plates, {links} links, {} changed: old {old:?} copies {old_copies}; new {new:?} copies {new_copies}", changed.len());
    assert_eq!(new.occurrence_scans, changed.len(), "the occurrences are read once for each link that changed: {new:?}");
    assert!(old.occurrence_scans >= 10 * new.occurrence_scans, "one read for each side of each of the {links} joints before: {old:?} {new:?}");
    assert_eq!((old.eval_clones, new.eval_clones), (changed.len(), 0), "each design is its own source: {old:?} {new:?}");
    assert_eq!(new_copies, old_copies);
    // Nothing changed since: nothing is read, copied or written.
    let (again, _, _, counts, copies) = update_result(&mut new_session, false);
    assert_eq!(reply_field(&again, "updated"), json!([]), "{again}");
    assert_eq!((counts, copies), (Counts::default(), 0), "{counts:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Five links to two designs, in turn: each design is read once, each link but the last of its
/// design takes a copy of what was read, and the last takes it: the same design as when each took
/// a copy.
#[test]
fn a_shared_source_goes_to_its_last_link() {
    let dir = scratch("shared-source");
    let (plate_file, block_file) = (dir.join("plate.solidcraft"), dir.join("block.solidcraft"));
    save_box(&plate_file, 30.0);
    save_box(&block_file, 10.0);
    let assemble = || {
        let mut s = Session::default();
        for (i, file) in [&plate_file, &plate_file, &block_file, &plate_file, &block_file].into_iter().enumerate() {
            run(&mut s, "component.insert_design", json!({"path": file, "name": format!("Link{i}"), "translate": [50 * i, 0, 0]}));
        }
        s
    };
    let (mut old_session, mut new_session) = (assemble(), assemble());
    assert_eq!(old_session.doc.to_json(), new_session.doc.to_json());
    save_box(&plate_file, 45.0);
    save_box(&block_file, 12.0);
    let (old_reply, old_doc, old_joints, old, _) = update_result(&mut old_session, true);
    let (new_reply, new_doc, new_joints, new, _) = update_result(&mut new_session, false);
    assert_eq!(reply_field(&old_reply, "updated").as_array().map(Vec::len), Some(5), "{old_reply}");
    assert_eq!(old_reply, new_reply);
    assert_eq!(old_doc, new_doc);
    assert_eq!(old_joints, new_joints);
    assert_eq!((old.eval_clones, new.eval_clones), (5, 3), "two designs shared by 3 and 2 links: {old:?} {new:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A design shared by three links that can no longer be read, beside one that changed: the three
/// keep their bodies and are named in `failed` with the same error, in the same order, on both
/// paths; the one that changed comes in.
#[test]
fn a_shared_source_that_fails_fails_every_link_alike() {
    let dir = scratch("shared-failure");
    let (plate_file, block_file) = (dir.join("plate.solidcraft"), dir.join("block.solidcraft"));
    save_box(&plate_file, 30.0);
    save_box(&block_file, 10.0);
    let assemble = || {
        let mut s = Session::default();
        for (i, file) in [&plate_file, &block_file, &plate_file, &plate_file].into_iter().enumerate() {
            run(&mut s, "component.insert_design", json!({"path": file, "name": format!("Link{i}"), "translate": [50 * i, 0, 0]}));
        }
        s
    };
    let (mut old_session, mut new_session) = (assemble(), assemble());
    std::fs::write(&plate_file, b"not a design").unwrap();
    save_box(&block_file, 12.0);
    let (old_reply, old_doc, old_joints, ..) = update_result(&mut old_session, true);
    let (new_reply, new_doc, new_joints, ..) = update_result(&mut new_session, false);
    assert_eq!(reply_field(&old_reply, "failed").as_array().map(Vec::len), Some(3), "{old_reply}");
    assert_eq!(reply_field(&old_reply, "updated"), json!(["Link1"]), "{old_reply}");
    assert_eq!(old_reply, new_reply);
    assert_eq!(old_doc, new_doc);
    assert_eq!(old_joints, new_joints);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Bench B of #27260, in the dev profile (the counts are the same in any profile):
/// `cargo test -p solidcraft-engine --lib bench_update_links_of_many_links -- --ignored --nocapture`
/// Update Links of `L` links over five plate files that all changed, the first ten of them pinned,
/// on the old paths and the new ones. The counts are what it measures; the times are only
/// indicative.
#[test]
#[ignore = "bench: prints the counts before and after"]
fn bench_update_links_of_many_links() {
    for links in [10usize, 50, 200] {
        let dir = scratch(&format!("bench-{links}"));
        let files: Vec<PathBuf> = (0..5).map(|i| dir.join(format!("plate{i}.solidcraft"))).collect();
        let mut parts: Vec<Session> = files.iter().map(|f| plate(f)).collect();
        let assemble = || {
            let mut s = Session::default();
            for i in 0..links {
                let path = &files[i % files.len()];
                if i < 10 {
                    pin_plate(&mut s, path, i);
                } else {
                    let dx = 200.0 * i as f64;
                    run(&mut s, "component.insert_design", json!({"path": path, "name": format!("Plate{i}"), "translate": [dx, 0, 0]}));
                }
            }
            s
        };
        let (mut old_session, mut new_session) = (assemble(), assemble());
        for (part, file) in parts.iter_mut().zip(&files) {
            hole(part, -10.0, "Hole2");
            run(part, "file.save", json!({"path": file}));
        }
        let time = |s: &mut Session, old: bool| {
            take();
            crate::tests::doc_copies::take();
            let start = std::time::Instant::now();
            let reply = with_paths(old, || run(s, "component.update_links", json!({})));
            (reply, start.elapsed().as_secs_f64() * 1e3, take(), crate::tests::doc_copies::take())
        };
        let (old_reply, old_ms, old, old_copies) = time(&mut old_session, true);
        let (new_reply, new_ms, new, new_copies) = time(&mut new_session, false);
        assert_eq!(old_reply, new_reply);
        assert_eq!(old_session.doc.to_json(), new_session.doc.to_json());
        println!(
            "B update_links L={links:<3} evaluated-link copies {}->{}  occurrence scans {}->{}  design copies by doc_mut {old_copies}->{new_copies}  time {old_ms:.1} ms -> {new_ms:.1} ms",
            old.eval_clones, new.eval_clones, old.occurrence_scans, new.occurrence_scans
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
