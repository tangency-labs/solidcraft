//! `inspect.clearance` keeps the nearest-neighbour search's exact distances and the bodies' boxes
//! with its pairs ([`super::super::PairCache`]): a call on a design that did not change since
//! measures none of them again, and answers exactly as a call that measures everything afresh.
//!
//! `clearance_kept_bench` (ignored; run with `--ignored --nocapture`) prints what
//! `inspect.free_occurrences` and `inspect.clearance` with `nearest` cost, called twice, on a grid
//! of placed parts.

use std::cell::Cell;

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

thread_local! {
    /// Exact distances the nearest-neighbour search measured, and bodies' boxes worked out, by
    /// `inspect.clearance` on this thread.
    pub(crate) static NEAREST_MEASURED: Cell<usize> = const { Cell::new(0) };
    pub(crate) static BOXES_MADE: Cell<usize> = const { Cell::new(0) };
}

fn run(s: &mut Session, id: &str, p: &Value) -> Value {
    match s.execute(id, p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// `id` run with `p`, with the distances the call measured and the boxes it worked out.
fn counted(s: &mut Session, id: &str, p: &Value) -> (Value, usize, usize) {
    NEAREST_MEASURED.with(|c| c.set(0));
    BOXES_MADE.with(|c| c.set(0));
    let v = run(s, id, p);
    (v, NEAREST_MEASURED.with(Cell::get), BOXES_MADE.with(Cell::get))
}

/// The answer, less what differs from one call to the next: the clock, and the count of pairs
/// taken from an earlier call.
fn answer(v: &Value) -> Value {
    let mut v = v.clone();
    if let Some(o) = v.as_object_mut() {
        for k in ["ms", "elapsed_ms", "pairs_reused"] {
            o.remove(k);
        }
    }
    v
}

/// `count` cubes along X, 4 to 6 mm and at least 2 mm apart, each in a component of its own:
/// the components' ids.
fn row_of_parts(s: &mut Session, count: usize) -> Vec<u64> {
    let mut components = Vec::new();
    for k in 0..count {
        run(s, "component.activate", &json!({"component": "root"}));
        let name = format!("P{k}");
        let id = run(s, "component.create", &json!({"name": name}))["component"].as_u64().unwrap();
        components.push(id);
        let side = 4.0 + 0.5 * k as f64;
        let x = 8.0 * k as f64;
        let body = format!("B{k}");
        run(s, "solid.box", &json!({"length": side, "width": side, "height": side, "corner": [x, 0.0, 0.0], "operation": "new", "body_name": body}));
    }
    run(s, "component.activate", &json!({"component": "root"}));
    components
}

/// A second call with nothing changed measures no distance and works out no box, and answers as
/// the first; after one part moves, only that part's distances and box are worked out again, and
/// the answer is the one a call with nothing kept gives, to the bit.
#[test]
fn nearest_distances_and_boxes_are_kept_until_a_body_moves() {
    let mut s = Session::default();
    let parts = row_of_parts(&mut s, 5);
    let p = json!({"nearest": 3});
    let (first, measured, boxes) = counted(&mut s, "inspect.clearance", &p);
    assert!(measured > 0, "the first call measures the neighbours' distances: {first}");
    assert_eq!(boxes, 5, "{first}");
    assert_eq!(first["nearest"]["B0"].as_array().map(Vec::len), Some(3), "{first}");

    let (again, again_measured, again_boxes) = counted(&mut s, "inspect.clearance", &p);
    assert_eq!((again_measured, again_boxes), (0, 0), "nothing changed since the first call: {again}");
    assert_eq!(answer(&again), answer(&first));

    // The middle part moves 1 mm along X: its distances and its box only are worked out again.
    let o = s.doc.occurrence_of(parts[2]).unwrap().id;
    run(&mut s, "occurrence.move", &json!({"occurrence": o, "translate": [1, 0, 0], "capture": true}));
    let (moved, moved_measured, moved_boxes) = counted(&mut s, "inspect.clearance", &p);
    assert_eq!(moved_boxes, 1, "{moved}");
    assert!(moved_measured > 0 && moved_measured < measured, "{moved_measured} of {measured}: {moved}");
    assert_ne!(answer(&moved), answer(&first), "the move changes the distances to B2");

    // A call that keeps nothing gives the same answer.
    s.clearance_cache.lock().unwrap().clear();
    let (fresh, fresh_measured, fresh_boxes) = counted(&mut s, "inspect.clearance", &p);
    assert!(fresh_measured > moved_measured, "{fresh_measured} against {moved_measured}: {fresh}");
    assert_eq!(fresh_boxes, 5, "{fresh}");
    assert_eq!(answer(&moved), answer(&fresh));
}

/// `inspect.free_occurrences` asks `inspect.clearance` for each free part's nearest neighbours:
/// asked again with nothing moved, it measures none of them again and answers as before.
#[test]
fn free_occurrences_asked_again_measures_no_distance_again() {
    let mut s = Session::default();
    row_of_parts(&mut s, 4);
    let (first, measured, _) = counted(&mut s, "inspect.free_occurrences", &json!({}));
    assert!(measured > 0, "{first}");
    assert!(first["occurrences"].as_array().is_some_and(|l| !l.is_empty()), "{first}");
    let (again, again_measured, again_boxes) = counted(&mut s, "inspect.free_occurrences", &json!({}));
    assert_eq!((again_measured, again_boxes), (0, 0), "{again}");
    assert_eq!(again, first);
}

/// Pins of six sizes, each placed 25 times on a 12 mm grid on a grounded plate, all free: 151
/// bodies.
fn pin_grid() -> Session {
    const KINDS: usize = 6;
    const COPIES: usize = 25;
    const ROW: usize = 15;
    let cell = |c: usize| [(c % ROW) as f64 * 12.0, (c / ROW) as f64 * 12.0];
    let mut s = Session::default();
    run(&mut s, "component.create", &json!({"name": "Base"}));
    run(&mut s, "solid.box", &json!({"length": 190, "width": 140, "height": 5, "corner": [-10, -10, -5], "body_name": "Plate"}));
    for k in 0..KINDS {
        let [x, y] = cell(k * COPIES);
        run(&mut s, "component.activate", &json!({"component": 0}));
        let name = format!("P{k}");
        run(&mut s, "component.create", &json!({"name": name}));
        let radius = 3.0 + 0.25 * k as f64;
        let body = format!("Pin{k}");
        run(&mut s, "solid.cylinder", &json!({"radius": radius, "height": 20, "base": [x, y, 0], "axis": "Z", "body_name": body}));
    }
    run(&mut s, "component.activate", &json!({"component": 0}));
    for k in 0..KINDS {
        let [x0, y0] = cell(k * COPIES);
        for j in 1..COPIES {
            let [x, y] = cell(k * COPIES + j);
            let name = format!("P{k}");
            run(&mut s, "occurrence.copy", &json!({"component": name, "translate": [x - x0, y - y0, 0.0]}));
        }
    }
    let base = s.doc.occurrence_of(s.doc.find_component("Base").unwrap()).unwrap().id;
    run(&mut s, "occurrence.ground", &json!({"occurrence": base, "grounded": true}));
    s
}

#[test]
#[ignore = "bench: prints what inspect.free_occurrences and inspect.clearance with nearest cost, called twice"]
fn clearance_kept_bench() {
    let mut s = pin_grid();
    let bodies = s.world_state().unwrap().bodies.len();
    let mut line = format!("CLEARANCE_KEPT bodies={bodies}");
    // A build that does not count (without the kept distances and boxes) prints n/a.
    let mut counts = true;
    let mut call = |s: &mut Session, label: &str, id: &str, p: &Value, line: &mut String| -> Value {
        let started = std::time::Instant::now();
        let (v, measured, boxes) = counted(s, id, p);
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        if label.ends_with('1') && measured == 0 && boxes == 0 {
            counts = false;
        }
        let (measured, boxes) = if counts { (measured.to_string(), boxes.to_string()) } else { ("n/a".to_string(), "n/a".to_string()) };
        line.push_str(&format!(" {label}_ms={ms:.0} {label}_exact={measured} {label}_boxes={boxes}"));
        v
    };
    let free = json!({});
    let first = call(&mut s, "free1", "inspect.free_occurrences", &free, &mut line);
    let again = call(&mut s, "free2", "inspect.free_occurrences", &free, &mut line);
    assert_eq!(again, first);
    // One pin moves up 1 mm.
    let moved = s.doc.occurrence_of(s.doc.find_component("P0").unwrap()).unwrap().id;
    run(&mut s, "occurrence.move", &json!({"occurrence": moved, "translate": [0, 0, 1], "capture": true}));
    call(&mut s, "free3", "inspect.free_occurrences", &free, &mut line);
    // Every body's 8 nearest, from nothing kept.
    s.clearance_cache.lock().unwrap().clear();
    let nearest = json!({"nearest": 8});
    let first = call(&mut s, "nearest1", "inspect.clearance", &nearest, &mut line);
    let again = call(&mut s, "nearest2", "inspect.clearance", &nearest, &mut line);
    assert_eq!(answer(&again), answer(&first));
    println!("{line}");
}
