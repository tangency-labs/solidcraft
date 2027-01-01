//! A round on the short edge of a thickened loft (#37091), where the round's surface was refused at
//! most radii.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::{Value, json};

use crate::Session;

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

/// The surface loft of #37091 through three splines on parallel planes, thickened 2.4 mm.
fn thickened() -> Session {
    let mut s = crate::session();
    let sections = [
        (-60, json!([[-50.92, 0], [-28.01, 11.01], [3.88, 15.28], [28.01, 10.38], [50.92, 0.24]])),
        (-10, json!([[-56.7, 0], [-31.19, 16.45], [-3.47, 22.26], [31.19, 13.98], [56.7, -1.25]])),
        (30, json!([[-44.7, 0], [-24.59, 18.79], [3.27, 24.68], [24.59, 20.8], [44.7, 0.12]])),
    ];
    for (y, points) in sections {
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, y, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
        run(&mut s, "sketch.spline.fit_point", json!({"points": points}));
        run(&mut s, "sketch.finish", json!({}));
    }
    let sections: Vec<Value> = (1..=3).map(|i| json!({"sketch": format!("Sketch{i}"), "curves": ["s1"]})).collect();
    run(&mut s, "surface.loft", json!({"sections": sections}));
    run(&mut s, "surface.thicken", json!({"bodies": ["Body1"], "thickness": 2.4, "symmetric": false}));
    s
}

/// The volume and the number of faces of the thickened loft, valid.
fn measured(s: &mut Session) -> (f64, u64) {
    let state = s.world_state().unwrap();
    let check = solidcraft_kernel::validity(&state.body("Body2").unwrap().body);
    assert!(check.ok(), "{check:?}");
    let m = run(s, "inspect.measure", json!({"bodies": ["Body2"]}))["bodies"][0].clone();
    (m["volume_mm3"].as_f64().unwrap(), m["faces"].as_u64().unwrap())
}

/// Its short edge takes a round at each of `radii`. A round of radius `r` along an edge takes off a
/// volume that grows as `r^2`; each of these does to 2 parts in 100 of the 0.1 mm one's, which was
/// never refused (the edge's two faces are slightly curved).
fn rounded_at(radii: &[f64], follow_designs: bool) {
    let mut base = if follow_designs { solidcraft_kernel::rigor::following_designs(thickened) } else { thickened() };
    let (sharp, faces) = measured(&mut base);
    let mut all_radii = Vec::with_capacity(radii.len() + 1);
    all_radii.push(0.1_f64);
    all_radii.extend_from_slice(radii);
    let results: Vec<std::sync::Mutex<Option<f64>>> = (0..all_radii.len()).map(|_| std::sync::Mutex::new(None)).collect();
    let workers = std::thread::available_parallelism().map_or(1, usize::from).min(all_radii.len()).clamp(1, 8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            handles.push(
                std::thread::Builder::new()
                    .stack_size(8 * 1024 * 1024)
                    .spawn_scoped(scope, || {
                        let work = || {
                            loop {
                                let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                let Some(&r) = all_radii.get(idx) else { break };
                                let mut s = base.scratch();
                                run(&mut s, "solid.fillet", json!({"edges": [{"body": "Body2", "index": 0}], "radius": r}));
                                let (volume, now) = measured(&mut s);
                                assert_eq!(now, faces + 1, "{r} mm: the round is one face more");
                                *results[idx].lock().unwrap() = Some((sharp - volume) / (r * r));
                            }
                        };
                        if follow_designs {
                            solidcraft_kernel::rigor::following_designs(work);
                        } else {
                            work();
                        }
                    })
                    .unwrap(),
            );
        }
        for h in handles {
            h.join().unwrap();
        }
    });
    let shares: Vec<f64> = results.into_iter().map(|m| m.into_inner().unwrap().unwrap()).collect();
    let least = shares[0];
    assert!(least > 0.1, "a round takes something off: {least}");
    for (&r, &got) in radii.iter().zip(&shares[1..]) {
        assert!((got - least).abs() < 0.02 * least, "{r} mm: {got} against {least}");
    }
}

/// As the app builds a design, with "Certify geometry" off.
#[test]
fn the_short_edge_of_a_thickened_loft_is_rounded() {
    rounded_at(&[0.3, 0.4, 0.54, 0.6, 0.9, 1.0, 1.5, 2.0], true);
}

/// With "Certify geometry" on.
#[test]
fn the_short_edge_of_a_thickened_loft_is_rounded_with_certified_geometry() {
    rounded_at(&[0.3, 0.54, 0.7, 0.9, 1.1, 1.5, 2.0], false);
}
