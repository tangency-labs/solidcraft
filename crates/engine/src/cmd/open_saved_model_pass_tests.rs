//! The window taking the rebuild beside it ([`Session::settle_recheck`]) of a design whose
//! evaluation keeps no placement-only proof (a construction axis): the model it takes is the
//! rebuild's, evaluated once more on the window's thread for the design as it is now.

use std::sync::{Arc, mpsc};

use solidcraft_derive::json;
use solidcraft_doc::display_quality::DisplayQuality;

use crate::Session;

/// `n` boxes in a row, the first two overlapping and combined, then a construction axis: an axis
/// is not placement-local, so the evaluation keeps no proof that a later one could reuse.
fn combined_row(n: usize) -> Session {
    let mut s = Session::default();
    for k in 0..n {
        let x = if k == 1 { 2 } else { 6 * k };
        s.execute("solid.box", &json!({"length": 4, "width": 4, "height": 4, "corner": [x, 0, 0], "body_name": format!("B{k}")})).unwrap();
        if k == 1 {
            s.execute("solid.combine", &json!({"target": "B0", "tools": ["B1"]})).unwrap();
            s.execute("construct.axis.two_points", &json!({"a": {"point": [0, 0, 0]}, "b": {"point": [0, 0, 10]}, "name": "Axis"})).unwrap();
        }
    }
    s
}

/// A window showing `s`'s design and model, its rebuild beside it not started.
fn window_on(s: &Session) -> Session {
    let mut shown = Session::with_model(s.doc.clone(), solidcraft_doc::Visibility::default(), s.model.clone());
    shown.set_background_checks(true);
    shown.mark_saved();
    shown.recheck = super::open_saved_model::Recheck::start(shown.doc.clone(), None, shown.model.state(), shown.validation());
    shown
}

/// Run `shown`'s rebuild to its end, without taking it.
fn end_rebuild(shown: &Session) {
    let (ended, wait) = mpsc::channel();
    shown.on_recheck_end(Arc::new(move || {
        let _ = ended.send(());
    }));
    shown.begin_recheck();
    wait.recv().unwrap();
}

/// A window showing `s`'s design and model, its rebuild beside it ended and not taken yet.
fn rebuilt_beside(s: &Session) -> Session {
    let shown = window_on(s);
    end_rebuild(&shown);
    shown
}

/// Every body's name and volume.
fn bodies(s: &Session) -> Vec<(String, f64)> {
    s.model.state().bodies.iter().map(|b| (b.name.clone(), solidcraft_kernel::measure(&b.body).unwrap().volume)).collect()
}

/// Taking the rebuild of a design with a construction axis gives the design's model as it showed, nothing
/// unsaved, one evaluation counted, and the window's refreshes still leave their checks running.
#[test]
fn taking_the_rebuild_of_a_design_with_an_axis_keeps_its_model() {
    let s = combined_row(8);
    let mut shown = rebuilt_beside(&s);
    let doc = shown.doc.clone();
    assert!(shown.settle_recheck(true).is_empty(), "the same bodies: nothing to say");
    assert!(!shown.rechecking() && !shown.is_dirty());
    assert!(Arc::ptr_eq(&shown.doc, &doc), "the design is the one shown");
    assert_eq!(bodies(&shown), bodies(&s));
    assert_eq!(shown.model.state().bodies.len(), 7);
    assert!(shown.model.results.iter().all(|r| r.error.is_none()));
    assert_eq!(shown.model.results.len(), shown.doc.features.len());
    assert_eq!(shown.evaluation_count(), 1, "the model taken is evaluated once for the design");
    assert!(shown.already_refreshed(), "the model is refreshed for the design as it is");
    assert!(shown.background_checks(), "the window's refreshes leave their checks running again");
}

/// A window that asked for it takes the rebuild with its bodies' display meshes and plans made,
/// at the quality it draws at, the placed copies' too: taken without them, it made every body's
/// on its own thread, in the one frame that took the rebuild. A rebuild no window draws makes none.
#[test]
fn a_window_takes_the_rebuild_with_its_display_made() {
    let mut s = combined_row(3);
    s.execute("component.create", &json!({"name": "Part"})).unwrap();
    s.execute("solid.cylinder", &json!({"radius": 3, "height": 5, "base": [0, 0, 0], "body_name": "Pin"})).unwrap();
    s.execute("component.activate", &json!({"component": 0})).unwrap();
    s.execute("occurrence.copy", &json!({"component": "Part", "translate": [100, 0, 0]})).unwrap();
    let quality = DisplayQuality::Fine;
    for asked in [true, false] {
        let mut shown = window_on(&s);
        if asked {
            shown.draw_recheck_at(quality);
        }
        let before = shown.world_state().unwrap();
        end_rebuild(&shown);
        assert!(shown.settle_recheck(false).is_empty(), "the same bodies: nothing to say");
        assert!(!shown.rechecking(), "taken");
        let world = shown.world_state().unwrap();
        assert!(!Arc::ptr_eq(&before, &world), "the bodies drawn are the rebuild's");
        assert_eq!(world.bodies.len(), 4);
        assert!(world.bodies.iter().any(|b| b.placed_definition().is_some()), "one is a placed copy");
        for b in &world.bodies {
            assert_eq!(b.plan_mesh_in_place_made(quality), asked, "{}: its plan and the plan's mesh", b.name);
            assert!(!asked || b.mesh_in_place_made(), "{}: its reference mesh", b.name);
        }
    }
}

/// How many passes over the timeline taking the rebuild costs the window's thread, and how
/// long: `cargo test -p solidcraft-engine --lib settle_recheck_passes -- --ignored --nocapture`
/// (sizes in `SETTLE_SIZES`, comma separated).
#[test]
#[ignore = "bench: prints the passes and time of taking the rebuild"]
fn settle_recheck_passes() {
    let sizes: Vec<usize> =
        std::env::var("SETTLE_SIZES").ok().map(|v| v.split(',').filter_map(|n| n.trim().parse().ok()).collect()).unwrap_or_else(|| vec![100, 400]);
    for n in sizes {
        let s = combined_row(n);
        let mut shown = rebuilt_beside(&s);
        solidcraft_profile::set_enabled(true);
        solidcraft_profile::reset();
        let t = std::time::Instant::now();
        let said = shown.settle_recheck(true);
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        let report = solidcraft_profile::report();
        solidcraft_profile::set_enabled(false);
        let passes = report.rows.iter().find(|r| r.category == "doc" && r.name == "evaluate").map_or(0, |r| r.count);
        let volume: f64 = bodies(&shown).iter().map(|(_, v)| v).sum();
        assert!(said.is_empty() && !shown.is_dirty());
        assert_eq!(bodies(&shown), bodies(&s));
        println!(
            "SETTLE_RECHECK features={} bodies={} passes={passes} evaluations={} volume={volume} ms={ms:.1}",
            shown.doc.features.len(),
            shown.model.state().bodies.len(),
            shown.evaluation_count()
        );
    }
}

/// A save beside a rebuild that never ends (#46033): it writes the design as it is now without
/// waiting for long, and one that is cancelled ends at once and writes nothing.
#[test]
fn a_save_beside_a_rebuild_that_never_ends_is_written_and_can_be_cancelled() {
    use solidcraft_doc::progress::{Progress, watch};
    use std::time::Duration;
    let dir = tempfile::tempdir().unwrap();
    let mut shown = window_on(&combined_row(3));
    shown.recheck.as_ref().unwrap().never_ends();
    shown.execute("solid.box", &json!({"length": 1, "width": 1, "height": 1, "corner": [50, 0, 0], "body_name": "Edit"})).unwrap();
    assert!(shown.rechecking());
    // What the save gave, or `None` when it has not ended `wait` seconds after it began or was cancelled.
    let save = |file: &str, cancel: bool, wait: u64| {
        let (mut copy, path) = (shown.scratch(), dir.path().join(file));
        let progress = Arc::new(Progress::default());
        let (watched, (tx, rx)) = (progress.clone(), mpsc::channel());
        std::thread::spawn(move || {
            let saved = watch(watched, || copy.execute("file.save_as", &json!({"path": path})));
            let _ = tx.send(saved.map(|_| ()).map_err(|e| e.to_string()));
        });
        if cancel {
            std::thread::sleep(Duration::from_millis(100));
            progress.cancel();
        }
        rx.recv_timeout(Duration::from_secs(wait)).ok()
    };
    let (cancelled, saved) = (save("cancelled.sc", true, 2), save("saved.sc", false, 15));
    assert!(matches!(cancelled, Some(Err(_))) && saved == Some(Ok(())), "cancelled: {cancelled:?}, saved: {saved:?}");
    assert!(!dir.path().join("cancelled.sc").exists());
    let mut again = Session::default();
    again.execute("doc.open", &json!({"path": dir.path().join("saved.sc")})).unwrap();
    assert_eq!(again.doc.features, shown.doc.features, "every step is in the file");
}
