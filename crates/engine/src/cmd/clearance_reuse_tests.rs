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

/// When `exact_bounds` fails (such as under cancellation) on a body with an unmeshed face,
/// `resolve_boxes` returns the outline-bounds fallback without keeping it in `PairCache`: the
/// next call works the box out again, succeeds in `exact_bounds`, keeps the exact box, and a
/// third call reuses it.
#[test]
fn fallback_box_after_failed_exact_bounds_is_worked_out_again() {
    let mut s = Session::default();
    run(&mut s, "solid.sphere", &json!({"radius": 5, "center": [0, 0, 0], "operation": "new", "body_name": "Ball"}));
    let st = s.world_state().unwrap();
    let solid = &st.bodies;
    assert_eq!(solid.len(), 1);
    assert!(solid[0].geometry_key().is_some());
    let key = |i: usize| solid.get(i).and_then(|b| b.geometry_key());

    // Call 1 under a stopped token: `exact_bounds()` fails and `complete_unmeshed_box` falls back
    // to `outline_bounds()`, which must not be kept in `PairCache`.
    let stop = solidcraft_kernel::Stop::new();
    stop.stop();
    assert!(stop.within(|| solid[0].body.exact_bounds()).is_err(), "exact_bounds must fail under a stopped token");
    BOXES_MADE.with(|c| c.set(0));
    let (boxes_1, incomplete_1, exact_1) = stop.within(|| {
        super::super::resolve_boxes(1, &[0], None, &s.clearance_cache, key, |&i| {
            super::super::complete_unmeshed_box(&solid[i], solidcraft_geom::Aabb3::EMPTY)
        })
    });
    assert_eq!(BOXES_MADE.with(Cell::get), 1);
    assert_eq!((incomplete_1, exact_1), (vec![true], vec![false]));
    assert!(!boxes_1[0].is_empty());
    assert!(s.clearance_cache.lock().unwrap().1.boxes.is_empty(), "outline fallback box must not be kept");

    // Call 2 without stop: the box is worked out again, `exact_bounds()` succeeds, covers the
    // full radius-5 sphere, and is kept in `PairCache`.
    BOXES_MADE.with(|c| c.set(0));
    let (boxes_2, incomplete_2, exact_2) = super::super::resolve_boxes(1, &[0], None, &s.clearance_cache, key, |&i| {
        super::super::complete_unmeshed_box(&solid[i], solidcraft_geom::Aabb3::EMPTY)
    });
    assert_eq!(BOXES_MADE.with(Cell::get), 1, "next call must recompute after a failed exact_bounds");
    assert_eq!((incomplete_2, exact_2), (vec![true], vec![true]));
    assert!(
        boxes_2[0].min.x <= -5.0
            && boxes_2[0].max.x >= 5.0
            && boxes_2[0].min.y <= -5.0
            && boxes_2[0].max.y >= 5.0
            && boxes_2[0].min.z <= -5.0
            && boxes_2[0].max.z >= 5.0,
        "exact box must cover the sphere: {:?}",
        boxes_2[0]
    );
    assert_eq!(s.clearance_cache.lock().unwrap().1.boxes.len(), 1);

    // Call 3: now that the exact box is kept, no box is worked out again.
    BOXES_MADE.with(|c| c.set(0));
    let (boxes_3, incomplete_3, exact_3) = super::super::resolve_boxes(1, &[0], None, &s.clearance_cache, key, |&i| {
        super::super::complete_unmeshed_box(&solid[i], solidcraft_geom::Aabb3::EMPTY)
    });
    assert_eq!(BOXES_MADE.with(Cell::get), 0, "exact box must be reused once kept");
    assert_eq!(boxes_3, boxes_2);
    assert_eq!((incomplete_3, exact_3), (vec![true], vec![true]));
}

/// When a shape is missing (`shapes[i]` is `None`), `measure_nearest_pair` returns `Ok(None)` and
/// `resolve_nearest` does not keep that `None` in `PairCache`: the next call with both shapes
/// present measures the pair again, returns its exact distance, and caches it for later calls.
#[test]
fn missing_shape_nearest_distance_is_worked_out_again() {
    let mut s = Session::default();
    run(&mut s, "solid.box", &json!({"length": 4, "width": 4, "height": 4, "corner": [0, 0, 0], "operation": "new", "body_name": "A"}));
    run(&mut s, "solid.box", &json!({"length": 4, "width": 4, "height": 4, "corner": [10, 0, 0], "operation": "new", "body_name": "B"}));
    let st = s.world_state().unwrap();
    let solid = &st.bodies;
    assert_eq!(solid.len(), 2);
    let tol = 1e-6_f64;
    let distance_key =
        |i: usize, j: usize| Some((solid.get(i)?.geometry_key()?, solid.get(j)?.geometry_key()?, [tol.to_bits(), super::super::certifies()]));
    assert!(distance_key(0, 1).is_some());

    let mesh_a = solid[0].mesh();
    let mesh_b = solid[1].mesh();
    let shape_b = solidcraft_kernel::DistanceShape::new(&solid[1].body, &mesh_b, solid[1].display_tol());

    // Call 1 with body 0's shape missing: returns `Ok(None)` and must not cache it.
    let missing_shapes: [Option<solidcraft_kernel::DistanceShape<'_>>; 2] = [None, Some(shape_b)];
    NEAREST_MEASURED.with(|c| c.set(0));
    let first = super::super::resolve_nearest(&[(0, 1)], &s.clearance_cache, distance_key, |pairs| {
        Some(pairs.iter().map(|&(i, j)| super::super::measure_nearest_pair(&missing_shapes, i, j, tol)).collect())
    });
    assert_eq!(NEAREST_MEASURED.with(Cell::get), 1);
    assert!(matches!(first.as_slice(), [Ok(None)]), "missing shape must yield Ok(None)");
    assert!(s.clearance_cache.lock().unwrap().1.distances.is_empty(), "Ok(None) from a missing shape must not be kept");

    // Call 2 with both shapes present: the pair is measured again and yields the exact 6 mm gap.
    let shape_a = solidcraft_kernel::DistanceShape::new(&solid[0].body, &mesh_a, solid[0].display_tol());
    let shape_b = solidcraft_kernel::DistanceShape::new(&solid[1].body, &mesh_b, solid[1].display_tol());
    let present_shapes = [Some(shape_a), Some(shape_b)];
    NEAREST_MEASURED.with(|c| c.set(0));
    let second = super::super::resolve_nearest(&[(0, 1)], &s.clearance_cache, distance_key, |pairs| {
        Some(pairs.iter().map(|&(i, j)| super::super::measure_nearest_pair(&present_shapes, i, j, tol)).collect())
    });
    assert_eq!(NEAREST_MEASURED.with(Cell::get), 1, "next call must measure the pair again");
    match second.as_slice() {
        [Ok(Some(d))] => assert!((*d - 6.0).abs() < 1e-6, "expected 6.0 mm, got {d}"),
        other => panic!("expected Ok(Some(6.0)), got {other:?}"),
    }
    assert_eq!(s.clearance_cache.lock().unwrap().1.distances.len(), 1);

    // Call 3: the measured distance is now kept and reused without re-measuring.
    NEAREST_MEASURED.with(|c| c.set(0));
    let third = super::super::resolve_nearest(&[(0, 1)], &s.clearance_cache, distance_key, |pairs| {
        Some(pairs.iter().map(|&(i, j)| super::super::measure_nearest_pair(&present_shapes, i, j, tol)).collect())
    });
    assert_eq!(NEAREST_MEASURED.with(Cell::get), 0, "measured distance must be reused once kept");
    match third.as_slice() {
        [Ok(Some(d))] => assert!((*d - 6.0).abs() < 1e-6, "expected 6.0 mm, got {d}"),
        other => panic!("expected Ok(Some(6.0)), got {other:?}"),
    }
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
