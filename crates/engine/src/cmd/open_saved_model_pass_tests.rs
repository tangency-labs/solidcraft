//! The window taking the rebuild beside it ([`Session::settle_recheck`]) of a design whose
//! evaluation keeps no placement-only proof (a construction axis): the model it takes is the
//! rebuild's, evaluated once more on the window's thread for the design as it is now.

use std::sync::{Arc, mpsc};

use solidcraft_derive::json;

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

/// A window showing `s`'s design and model, its rebuild beside it ended and not taken yet.
fn rebuilt_beside(s: &Session) -> Session {
    let mut shown = Session::with_model(s.doc.clone(), solidcraft_doc::Visibility::default(), s.model.clone());
    shown.set_background_checks(true);
    shown.mark_saved();
    shown.recheck = super::open_saved_model::Recheck::start(shown.doc.clone(), None, shown.model.state(), shown.validation());
    let (ended, wait) = mpsc::channel();
    shown.on_recheck_end(Arc::new(move || {
        let _ = ended.send(());
    }));
    shown.begin_recheck();
    wait.recv().unwrap();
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
