//! [`Session::thickness_map`] answers a kept measurement before it works out the body's share of
//! the analysis's work: the same map as before, without reading every shown body's faces.

use std::sync::Arc;

use serde_json::{Value, json};
use solidcraft_doc::ModelBody;

use super::{SHARED_BODIES, ThicknessBudget, thickness_shares};
use crate::{Session, ThicknessMap};

/// [`Session::thickness_map`] as it was: the share worked out first, then a kept map answered.
fn thickness_map_before(s: &Session, b: &ModelBody) -> Option<Arc<ThicknessMap>> {
    if crate::on_window_thread() {
        return s.thickness_kept(b);
    }
    let (method, edge_margin) = s.thickness_settings();
    let budget = s.world_state().ok().and_then(|st| {
        let shown = s.thickness_bodies(&st);
        let k = shown.iter().position(|m| m.name == b.name)?;
        thickness_shares(&shown, method, edge_margin).get(k).copied()
    });
    let budget = budget.unwrap_or_else(|| ThicknessBudget::share(1));
    Some(s.thickness_map_within(b, budget))
}

/// #43834: in an inch design a limit typed as `1/4` is a quarter of an inch, as `0.25` is: the 0.2 in
/// walls of a tray are found. It looked for walls under 0.25 mm and found none. A bare number beside
/// a parameter is in inches too, and still is when the parameter changes.
#[test]
fn a_thickness_limit_typed_as_a_formula_is_in_the_designs_unit() {
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    let limits = |s: &Session| match s.analysis {
        Some(crate::SurfaceAnalysis::Thickness { min, max, edge_margin, .. }) => (min, max.unwrap_or(f64::NAN), edge_margin),
        _ => panic!("no thickness analysis"),
    };
    let close = |a: (f64, f64, f64), b: (f64, f64, f64)| (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9 && (a.2 - b.2).abs() < 1e-9;
    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "parameters.add", json!({"name": "p", "expression": "1/8"}));
    run(&mut s, "solid.box", json!({"length": "4", "width": "2", "height": "1"}));
    run(&mut s, "solid.shell", json!({"faces": [[50.8, 25.4, 25.4]], "thickness": "0.2"}));
    let thin = |s: &mut Session, min: &str| run(s, "inspect.thickness", json!({"min": min}))["bodies"][0]["below_min"].as_u64();
    let inches = thin(&mut s, "0.25 in");
    assert!(inches.is_some_and(|n| n > 0), "{inches:?}");
    for min in ["0.25", "1/4", "1/8 + 1/8", "p + 1/8"] {
        assert_eq!(thin(&mut s, min), inches, "{min}");
    }
    assert_eq!(thin(&mut s, "(1/4) * 1 mm"), Some(0));
    run(&mut s, "inspect.thickness", json!({"min": "p + 1/8", "max": "1/2", "edge_margin": "1/16"}));
    assert!(close(limits(&s), (6.35, 12.7, 1.5875)), "{:?}", limits(&s));
    run(&mut s, "parameters.change", json!({"name": "p", "expression": "1/4"}));
    assert!(close(limits(&s), (9.525, 12.7, 1.5875)), "{:?}", limits(&s));

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 4, "width": 2, "height": 1}));
    run(&mut s, "inspect.thickness", json!({"min": "1/4"}));
    assert!((limits(&s).0 - 0.25).abs() < 1e-12, "a millimetre design reads as before");
}

/// Bodies [`thickness_shares`] has read on this thread so far.
fn shared() -> usize {
    SHARED_BODIES.with(std::cell::Cell::get)
}

/// Bodies [`thickness_shares`] reads while `f` runs.
fn counted<R>(f: impl FnOnce() -> R) -> (R, usize) {
    let before = shared();
    let r = f();
    (r, shared() - before)
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn block(s: &mut Session, name: &str, size: [f64; 3], x: f64) {
    run(s, "solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "corner": [x, 0, 0], "operation": "new", "body_name": name}));
}

/// `n` blocks of `sizes[k]`, side by side along X.
fn blocks(sizes: &[[f64; 3]]) -> Session {
    let mut s = Session::default();
    for (k, size) in sizes.iter().enumerate() {
        block(&mut s, &format!("B{k}"), *size, k as f64 * 50.0);
    }
    s
}

/// A surface body, open: not measured, its map says why.
fn strip(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "Line"}));
    let line = run(s, "sketch.line", json!({"points": [[0, -20], [10, -20]]}));
    let line = line["created"]["curves"][0].as_str().unwrap_or_default().to_string();
    run(s, "sketch.finish", json!({}));
    run(s, "surface.extrude", json!({"sketch": "Line", "curves": [line], "distance": 20, "body_name": "Strip"}));
}

fn hide(s: &mut Session, name: &str) {
    run(s, "browser.visibility", json!({"items": [name], "visible": false}));
}

/// Two maps are the same measurement, bit for bit (their meshes may be two sessions' alike).
fn same_map(a: &ThicknessMap, b: &ThicknessMap) -> bool {
    let bits = |v: &[f64]| v.iter().map(|t| t.to_bits()).collect::<Vec<_>>();
    let bits32 = |v: &[f32]| v.iter().map(|t| t.to_bits()).collect::<Vec<_>>();
    a.body == b.body
        && format!("{:?}", a.mesh.positions) == format!("{:?}", b.mesh.positions)
        && bits(&a.thickness) == bits(&b.thickness)
        && a.face == b.face
        && bits32(&a.values) == bits32(&b.values)
        && a.skipped == b.skipped
        && a.over_budget == b.over_budget
        && a.spent == b.spent
        && a.stopped == b.stopped
        && a.request == b.request
}

/// Body `b`'s map with nothing measured, stopped, for run `request` of the analysis.
fn stopped(b: &ModelBody, request: u64) -> Arc<ThicknessMap> {
    let mesh = b.mesh();
    let n = mesh.positions.len();
    Arc::new(ThicknessMap {
        body: b.name.clone(),
        source_mesh: Arc::downgrade(&mesh),
        thickness: vec![f64::NAN; n],
        face: vec![u32::MAX; n],
        values: Arc::new(vec![f32::NAN; n]),
        mesh,
        method: crate::ThicknessMethod::Ray,
        edge_margin: 0.0,
        centers: vec![None; n],
        near_edge: 0,
        unsettled: 0,
        skipped: None,
        over_budget: 0,
        spent: [0; 3],
        stopped: true,
        request,
    })
}

fn keep(s: &Session, map: Arc<ThicknessMap>) {
    s.thickness.lock().unwrap().push(map);
}

/// What `s` keeps, body by body: whether each of `bodies` has a map kept, and how many maps.
fn kept_state(s: &Session, bodies: &[ModelBody]) -> (Vec<bool>, usize, u64) {
    let each = bodies.iter().map(|b| s.thickness_kept(b).is_some()).collect();
    (each, s.thickness.lock().unwrap().len(), s.thickness_generation())
}

/// The answer for body `k` of `a` (the old way) and of `b` (the new) are the same, and the
/// answer of each is what its session keeps.
fn ask_both(a: &Session, b: &Session, k: usize) {
    let (sa, sb) = (a.model.state(), b.model.state());
    let (ba, bb) = (&sa.bodies[k], &sb.bodies[k]);
    let old = thickness_map_before(a, ba).expect("measured off the window's thread");
    let new = b.thickness_map(bb).expect("measured off the window's thread");
    assert!(same_map(&old, &new), "{}: the same measurement", ba.name);
    assert!(Arc::ptr_eq(&a.thickness_kept(ba).unwrap(), &old), "{}: the kept map answered", ba.name);
    assert!(Arc::ptr_eq(&b.thickness_kept(bb).unwrap(), &new), "{}: the kept map answered", bb.name);
    assert_eq!(kept_state(a, &sa.bodies), kept_state(b, &sb.bodies), "{}: the same maps kept", ba.name);
}

/// A small fixed-seed generator.
struct Lcg(u64);

impl Lcg {
    fn step(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }
    fn below(&mut self, n: usize) -> usize {
        (self.step() % n as u64) as usize
    }
}

/// On random designs, asked in a random order between new runs of the analysis (kept maps
/// dropped) and stopped measurements (old runs' and this run's), the new way answers the same
/// map as the old, keeps the same maps and counts the same generations.
#[test]
fn thickness_map_matches_the_old_way_on_random_designs() {
    for seed in [1u64, 7, 42, 2024, 31_337] {
        let mut rng = Lcg(seed);
        let n = 2 + rng.below(6);
        let sizes: Vec<[f64; 3]> = (0..n).map(|_| [2.0 + rng.below(30) as f64, 2.0 + rng.below(30) as f64, 1.0 + rng.below(12) as f64]).collect();
        let (mut a, mut b) = (blocks(&sizes), blocks(&sizes));
        for k in 0..n {
            if rng.below(4) == 0 {
                hide(&mut a, &format!("B{k}"));
                hide(&mut b, &format!("B{k}"));
            }
        }
        for _ in 0..60 {
            match rng.below(10) {
                0 => {
                    a.thickness.lock().unwrap().clear();
                    b.thickness.lock().unwrap().clear();
                }
                1 => {
                    let k = rng.below(n);
                    let request = a.thickness_request + 1 - rng.below(2) as u64;
                    keep(&a, stopped(&a.model.state().bodies[k], request));
                    keep(&b, stopped(&b.model.state().bodies[k], request));
                }
                2 => {
                    a.thickness_request += 1;
                    b.thickness_request += 1;
                }
                _ => ask_both(&a, &b, rng.below(n)),
            }
        }
    }
}

/// The edge cases: a hidden body (no share, measured within one body's), an open surface body
/// (nothing to measure), a body another session holds (not among this one's), a stopped map of
/// this run (answered as it is) and of an earlier run (measured again).
#[test]
fn thickness_map_matches_the_old_way_on_edge_cases() {
    let build = || {
        let mut s = blocks(&[[40.0, 20.0, 4.0], [10.0, 10.0, 10.0], [3.0, 30.0, 8.0]]);
        strip(&mut s);
        hide(&mut s, "B2");
        s
    };
    let (a, b) = (build(), build());
    let n = a.model.state().bodies.len();
    assert_eq!(n, 4);
    for k in 0..n {
        // Measured, then kept.
        ask_both(&a, &b, k);
        ask_both(&a, &b, k);
    }
    let strip_at = a.model.state().bodies.iter().position(|m| m.name == "Strip").unwrap();
    assert!(a.thickness_kept(&a.model.state().bodies[strip_at]).unwrap().skipped.is_some());

    // A body this session does not show: measured within one body's share either way.
    let other = blocks(&[[7.0, 7.0, 7.0]]);
    let st = other.model.state();
    let (empty_a, empty_b) = (Session::default(), Session::default());
    let old = thickness_map_before(&empty_a, &st.bodies[0]).unwrap();
    let new = empty_b.thickness_map(&st.bodies[0]).unwrap();
    assert!(same_map(&old, &new));
    assert_eq!(empty_a.thickness_generation(), empty_b.thickness_generation());

    // A stopped map of this run is answered as it is; one of an earlier run is measured again.
    for request_back in [0u64, 1] {
        let (mut a, mut b) = (build(), build());
        a.thickness_request = 3;
        b.thickness_request = 3;
        let (sa, sb) = (a.model.state(), b.model.state());
        let (ma, mb) = (stopped(&sa.bodies[0], 3 - request_back), stopped(&sb.bodies[0], 3 - request_back));
        keep(&a, ma.clone());
        keep(&b, mb.clone());
        let old = thickness_map_before(&a, &sa.bodies[0]).unwrap();
        let new = b.thickness_map(&sb.bodies[0]).unwrap();
        assert!(same_map(&old, &new));
        assert_eq!(Arc::ptr_eq(&old, &ma), request_back == 0);
        assert_eq!(Arc::ptr_eq(&new, &mb), request_back == 0);
        assert_eq!(kept_state(&a, &sa.bodies), kept_state(&b, &sb.bodies));
    }
}

/// On the window's thread neither way measures: each answers only what is kept.
#[test]
fn on_the_window_thread_both_answer_only_what_is_kept() {
    std::thread::spawn(|| {
        crate::mark_window_thread();
        let s = blocks(&[[10.0, 10.0, 10.0], [20.0, 5.0, 5.0]]);
        let st = s.model.state();
        let ((old, new), read) = counted(|| (thickness_map_before(&s, &st.bodies[0]), s.thickness_map(&st.bodies[0])));
        assert!(old.is_none() && new.is_none());
        assert_eq!(read, 0);
        let map = stopped(&st.bodies[1], s.thickness_request);
        keep(&s, map.clone());
        assert!(Arc::ptr_eq(&thickness_map_before(&s, &st.bodies[1]).unwrap(), &map));
        assert!(Arc::ptr_eq(&s.thickness_map(&st.bodies[1]).unwrap(), &map));
    })
    .join()
    .unwrap();
}

/// Each body's share read for each body asked: `n²` the first time, and again every time a
/// view asks for each body in turn (old), against none once every body's map is kept (new).
fn redraw_counts(n: usize) -> [(usize, usize); 2] {
    let sizes: Vec<[f64; 3]> = (0..n).map(|k| [10.0 + (k % 7) as f64, 12.0, 3.0 + (k % 5) as f64]).collect();
    let (a, b) = (blocks(&sizes), blocks(&sizes));
    let (sa, sb) = (a.model.state(), b.model.state());
    let (_, first_old) = counted(|| sa.bodies.iter().map(|m| thickness_map_before(&a, m)).collect::<Vec<_>>());
    let (_, first_new) = counted(|| sb.bodies.iter().map(|m| b.thickness_map(m)).collect::<Vec<_>>());
    let (old, again_old) = counted(|| sa.bodies.iter().map(|m| thickness_map_before(&a, m).unwrap()).collect::<Vec<_>>());
    let (new, again_new) = counted(|| sb.bodies.iter().map(|m| b.thickness_map(m).unwrap()).collect::<Vec<_>>());
    for ((ma, mb), (oa, ob)) in sa.bodies.iter().zip(&sb.bodies).zip(old.iter().zip(&new)) {
        assert!(Arc::ptr_eq(&a.thickness_kept(ma).unwrap(), oa) && Arc::ptr_eq(&b.thickness_kept(mb).unwrap(), ob));
        assert!(same_map(oa, ob), "{}", ma.name);
    }
    assert_eq!(a.thickness_generation(), b.thickness_generation());
    [(first_old, first_new), (again_old, again_new)]
}

/// Asking again for each of 16 kept bodies reads no share: before, it read all 16 bodies' faces
/// for each one asked, 256 in all.
#[test]
fn asking_for_kept_maps_reads_no_share() {
    let [(first_old, first_new), (again_old, again_new)] = redraw_counts(16);
    assert_eq!((first_old, first_new), (256, 256), "measuring still works each share out");
    assert_eq!(again_old, 256);
    assert_eq!(again_new, 0);
    assert!(again_old >= 100 * again_new.max(1));
}

/// Bodies whose share is read (faces counted, mesh read) as a view asks for every shown body's
/// map: `cargo test -p solidcraft-engine --lib thickness_tests -- --ignored --nocapture`.
#[test]
#[ignore = "bench: prints counts"]
fn bench_thickness_map_share_reads() {
    let speedup = |before: usize, after: usize| match (before, after) {
        (0, 0) => "1.0x".to_string(),
        (_, 0) => "none read".to_string(),
        _ => format!("{:.1}x", before as f64 / after as f64),
    };
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    for n in [8usize, 32, 64] {
        let [(first_old, first_new), (again_old, again_new)] = redraw_counts(n);
        println!("| {n} bodies, first ask (measures) | {first_old} | {first_new} | {} |", speedup(first_old, first_new));
        println!("| {n} bodies, ask again (all kept) | {again_old} | {again_new} | {} |", speedup(again_old, again_new));
    }
}
