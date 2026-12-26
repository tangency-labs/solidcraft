//! The check at the start of a refresh for a component Pattern looked every feature's id up in
//! the timeline (`is_component_pattern`), so a design of F features cost F²/2 id comparisons per
//! refresh. Only a Pattern can be a component pattern: the lookup now runs for Patterns alone.
//!
//! The bench prints the counts before and after:
//! `cargo test -p solidcraft-engine --lib refresh_pattern_bench -- --ignored --nocapture`

use std::cell::Cell;

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::{Document, FeatureKind, Operation, point_expr};

use crate::{Session, has_component_pattern};

thread_local! {
    static CHECKS: Cell<usize> = const { Cell::new(0) };
}

/// One `is_component_pattern` call made by the refresh check.
pub(crate) fn count_check() {
    CHECKS.with(|c| c.set(c.get() + 1));
}

/// The calls counted since the last call.
fn take_checks() -> usize {
    CHECKS.with(|c| c.replace(0))
}

/// The check as it was: every feature is looked up. Returns the answer, the number of
/// `is_component_pattern` calls and the number of feature ids compared by their lookups.
fn old_has_component_pattern(doc: &Document) -> (bool, usize, usize) {
    let (mut calls, mut compared) = (0, 0);
    for f in &doc.features {
        calls += 1;
        compared += doc.features.iter().position(|g| g.id == f.id).map_or(doc.features.len(), |i| i + 1);
        if doc.is_component_pattern(f.id) {
            return (true, calls, compared);
        }
    }
    (false, calls, compared)
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn boxes(doc: &mut Document, n: usize) {
    for i in 0..n {
        let kind = FeatureKind::Box {
            corner: point_expr(cad_values::Vec3::new(i as f64, 0.0, 0.0)),
            length: solidcraft_doc::Expr::new("1 mm".to_string()),
            width: solidcraft_doc::Expr::new("1 mm".to_string()),
            height: solidcraft_doc::Expr::new("1 mm".to_string()),
            operation: Operation::NewBody,
            centred: false,
            turn: None,
        };
        doc.add_feature(kind, None).unwrap();
    }
}

/// A design with one component Pattern (a count parameter `n`) and one Pattern of a body.
fn patterned() -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "2", "unit": ""}));
    run(&mut s, "component.create", json!({"name": "Unit"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "center": [0, 0, 5], "operation": "new", "body_name": "Block"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "operation": "new", "body_name": "Cube"}));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Cube"], "dir1": [0, 0, 1], "count1": 3, "spacing1": 20}));
    run(&mut s, "solid.pattern.rectangular", json!({"components": ["Unit"], "dir1": [1, 0, 0], "count1": "n", "spacing1": 30}));
    s
}

fn same_answer(doc: &Document) -> bool {
    let (old, _, _) = old_has_component_pattern(doc);
    has_component_pattern(doc) == old
}

fn lcg(seed: &mut u64) -> usize {
    *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    (*seed >> 33) as usize
}

#[test]
fn the_check_answers_as_before_along_a_component_pattern_edit() {
    let mut s = patterned();
    assert!(has_component_pattern(&s.doc), "the design has a component pattern");
    for n in ["4", "1", "3", "2"] {
        run(&mut s, "parameters.change", json!({"name": "n", "expression": n}));
        assert!(same_answer(&s.doc));
        let copies = s.doc.occurrences.iter().filter(|o| o.component != 0).count();
        assert_eq!(copies, n.parse::<usize>().unwrap(), "the copies follow the count");
    }
    // Suppressed, the Pattern is still a component pattern: the refresh keeps its copies' state.
    let pattern = s.doc.features.iter().rev().find(|f| matches!(f.kind, FeatureKind::Pattern { .. })).unwrap().id;
    run(&mut s, "timeline.suppress", json!({"feature": pattern, "suppressed": true}));
    assert!(same_answer(&s.doc) && has_component_pattern(&s.doc));
}

#[test]
fn the_check_answers_as_before_on_random_designs() {
    let mut seed = 0x5eed_u64;
    let base = (*patterned().doc).clone();
    for round in 0..60 {
        let mut doc = base.clone();
        let extra = lcg(&mut seed) % 6;
        boxes(&mut doc, extra);
        // Shuffle the timeline order, drop some features, and give some features a shared id.
        for _ in 0..(lcg(&mut seed) % 5) {
            let n = doc.features.len();
            let (a, b) = (lcg(&mut seed) % n, lcg(&mut seed) % n);
            doc.features.swap(a, b);
        }
        if round % 3 == 0 {
            let n = doc.features.len();
            let (a, b) = (lcg(&mut seed) % n, lcg(&mut seed) % n);
            doc.features[a].id = doc.features[b].id;
        }
        if round % 5 == 0 {
            let n = doc.features.len();
            let cut = lcg(&mut seed) % n;
            doc.features.remove(cut);
        }
        assert!(same_answer(&doc), "round {round}");
    }
}

#[test]
fn the_check_answers_as_before_at_the_edges() {
    // Nothing at all, and nothing but non-Patterns.
    let mut doc = Document::new("edges");
    assert!(same_answer(&doc) && !has_component_pattern(&doc));
    boxes(&mut doc, 3);
    assert!(same_answer(&doc) && !has_component_pattern(&doc));
    // The body Pattern takes the id of the Box first in the timeline: its lookup lands on the
    // Box, and the component Pattern still answers yes.
    let s = patterned();
    assert!(!matches!(s.doc.features[0].kind, FeatureKind::Pattern { .. }));
    let mut shared = (*s.doc).clone();
    let pattern = shared.features.iter().position(|f| matches!(f.kind, FeatureKind::Pattern { .. })).unwrap();
    shared.features[pattern].id = shared.features[0].id;
    assert!(same_answer(&shared) && has_component_pattern(&shared));
    // The first Box takes the component Pattern's id: the Pattern's lookup lands on the Box, so
    // nothing answers yes, before as now.
    let mut doubled = (*s.doc).clone();
    let last = doubled.features.iter().rposition(|f| matches!(f.kind, FeatureKind::Pattern { .. })).unwrap();
    doubled.features[0].id = doubled.features[last].id;
    assert!(same_answer(&doubled) && !has_component_pattern(&doubled));
}

#[test]
fn the_check_looks_up_patterns_only() {
    let mut doc = Document::new("plain");
    boxes(&mut doc, 200);
    take_checks();
    assert!(!has_component_pattern(&doc));
    assert_eq!(take_checks(), 0, "no Pattern, no lookup");
    let s = patterned();
    let patterns = s.doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::Pattern { .. })).count();
    take_checks();
    let (_, old_calls, _) = old_has_component_pattern(&s.doc);
    assert!(has_component_pattern(&s.doc));
    let new_calls = take_checks();
    assert!((1..=patterns).contains(&new_calls) && new_calls <= old_calls, "{new_calls} lookups for {patterns} Patterns, {old_calls} before");
}

#[test]
fn a_refresh_that_changes_nothing_copies_no_design() {
    let mut doc = Document::new("plain");
    boxes(&mut doc, 50);
    let mut s = Session::new(doc);
    s.refresh();
    crate::tests::doc_copies::take();
    s.refresh();
    assert_eq!(crate::tests::doc_copies::take(), 0, "a design without a component pattern is not copied");

    let mut s = patterned();
    s.refresh();
    let before = s.doc.clone();
    crate::tests::doc_copies::take();
    s.refresh();
    assert_eq!(crate::tests::doc_copies::take(), 0, "placements that do not move leave the document alone");
    assert!(std::sync::Arc::ptr_eq(&before, &s.doc), "the live document stays the same document");
}

/// The counts before and after on `features` features, with and without a component Pattern.
fn counts(features: usize) -> [(&'static str, usize, usize, usize); 2] {
    let mut plain = Document::new("plain");
    boxes(&mut plain, features);
    let mut late = (*patterned().doc).clone();
    boxes(&mut late, features);
    // The Patterns come last, as in a design that was patterned at the end.
    late.features.sort_by_key(|f| matches!(f.kind, FeatureKind::Pattern { .. }));
    let mut out = [("", 0, 0, 0); 2];
    for (slot, (name, doc)) in out.iter_mut().zip([("no Pattern", plain), ("Patterns last", late)]) {
        let (old_answer, old_calls, old_compared) = old_has_component_pattern(&doc);
        take_checks();
        assert_eq!(has_component_pattern(&doc), old_answer);
        *slot = (name, old_calls, take_checks(), old_compared);
    }
    out
}

#[test]
fn the_lookups_drop_by_a_large_factor() {
    for (name, old_calls, new_calls, old_compared) in counts(1000) {
        assert!(old_calls >= 1000, "{name}: {old_calls}");
        assert!(new_calls * 100 <= old_calls, "{name}: {old_calls} -> {new_calls}");
        assert!(old_compared >= 1000 * 1001 / 2, "{name}: {old_compared}");
    }
}

#[test]
#[ignore = "prints counts"]
fn refresh_pattern_bench() {
    println!("| Scenario | Lookups before | Lookups after | Id comparisons before |");
    for (name, old_calls, new_calls, old_compared) in counts(5000) {
        println!("| 5000 features, {name} | {old_calls} | {new_calls} | {old_compared} |");
    }
}

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-refresh-pattern-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    if cfg!(target_os = "macos") { dir.canonicalize().unwrap_or(dir) } else { dir }
}

/// World `(x, y)` translations of every occurrence of `component_name`, sorted by `(x, y)`.
fn component_xy_positions(s: &Session, component_name: &str) -> Vec<(f64, f64)> {
    let comp = s.doc.components.iter().find(|c| c.name == component_name).unwrap_or_else(|| panic!("component `{component_name}` not found")).id;
    let mut pts: Vec<(f64, f64)> = s
        .doc
        .occurrences
        .iter()
        .filter(|o| o.component == comp)
        .map(|o| {
            let m = solidcraft_doc::joints::occurrence_world(&s.doc, o.id);
            (m[3][0], m[3][1])
        })
        .collect();
    pts.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    pts
}

fn assert_xy_close(actual: &[(f64, f64)], expected: &[(f64, f64)], context: &str) {
    assert_eq!(actual.len(), expected.len(), "{context}: expected {expected:?}, got {actual:?}");
    for (a, e) in actual.iter().zip(expected) {
        assert!((a.0 - e.0).abs() < 1e-4 && (a.1 - e.1).abs() < 1e-4, "{context}: expected {expected:?}, got {actual:?}");
    }
}

/// Design with parameter `S = 126 mm`, a `Seed` box held at `y = +S / 2` by a rigid joint,
/// and a rectangular component pattern spacing `Seed` along `-Y` by `S`.
fn jointed_seed_pattern(count2: Option<u32>) -> (Session, u64) {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "S", "expression": "126 mm"}));
    let made = run(&mut s, "component.create", json!({"name": "Seed", "grounded": false}));
    let seed_occ = made["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "center": [0, 0, 5], "operation": "new", "body_name": "Block"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(
        &mut s,
        "joint.create",
        json!({
            "type": "rigid",
            "a": {"occurrence": 0, "plane": "XY"},
            "b": {"occurrence": seed_occ, "plane": "XY"},
            "flip": true,
            "offset_y": "S / 2",
        }),
    );
    let mut pat = json!({
        "components": ["Seed"],
        "dir1": [0, -1, 0],
        "count1": 2,
        "spacing1": "S",
    });
    if let Some(c2) = count2 {
        pat["dir2"] = json!([1, 0, 0]);
        pat["count2"] = json!(c2);
        pat["spacing2"] = json!("40 mm");
    }
    run(&mut s, "solid.pattern.rectangular", pat);
    (s, seed_occ)
}

fn set_s_and_single_refresh(s: &mut Session, expr: &str) {
    let mut next = (*s.doc).clone();
    next.set_parameters_within_limits(&[("S".to_string(), expr.to_string())]).unwrap();
    s.set_doc(next);
    s.refresh();
}

#[test]
fn linked_pattern_copies_follow_seed_solved_pose_across_all_parameter_paths() {
    let dir = scratch("all-paths");
    let unit_126 = dir.join("unit_126.sc");
    let unit_150 = dir.join("unit_150.sc");

    let (mut source, _) = jointed_seed_pattern(None);
    assert_xy_close(&component_xy_positions(&source, "Seed"), &[(0.0, -63.0), (0.0, 63.0)], "initial S=126");
    run(&mut source, "file.save", json!({"path": unit_126}));

    // Direct single refresh after updating S (the exact path evaluate_parsed_design runs).
    let mut single = Session::new(Document::from_json(&source.doc.to_json()).unwrap());
    single.refresh();
    set_s_and_single_refresh(&mut single, "150 mm");
    assert_xy_close(&component_xy_positions(&single, "Seed"), &[(0.0, -75.0), (0.0, 75.0)], "single refresh at S=150");

    // Row 1: parameters.change inside the design.
    run(&mut source, "parameters.change", json!({"name": "S", "expression": "150 mm"}));
    assert_xy_close(&component_xy_positions(&source, "Seed"), &[(0.0, -75.0), (0.0, 75.0)], "parameters.change inside design");
    run(&mut source, "file.save", json!({"path": unit_150}));

    // Row 2: saved at 150 mm, then inserted.
    let mut host_saved_150 = Session::default();
    run(&mut host_saved_150, "component.insert_design", json!({"path": unit_150, "name": "Unit", "structure": true}));
    assert_xy_close(&component_xy_positions(&host_saved_150, "Seed"), &[(0.0, -75.0), (0.0, 75.0)], "saved at 150 then inserted");

    // Row 3: component.insert_design { path, parameters: { S: "150 mm" } } (structure: true and false).
    let mut host_insert_param = Session::default();
    run(
        &mut host_insert_param,
        "component.insert_design",
        json!({"path": unit_126, "name": "Unit", "structure": true, "parameters": {"S": "150 mm"}}),
    );
    assert_xy_close(
        &component_xy_positions(&host_insert_param, "Seed"),
        &[(0.0, -75.0), (0.0, 75.0)],
        "insert_design with link parameters (structure: true)",
    );

    let mut host_flat = Session::default();
    run(&mut host_flat, "component.insert_design", json!({"path": unit_126, "name": "Unit", "structure": false, "parameters": {"S": "150 mm"}}));
    let mut body_ys: Vec<f64> = host_flat.world_state().unwrap().bodies.iter().map(|b| b.body.exact_bounds().unwrap().center().y).collect();
    body_ys.sort_by(f64::total_cmp);
    assert_eq!(body_ys.len(), 2, "flattened linked design should have two boxes: {body_ys:?}");
    assert!(
        (body_ys[0] - (-75.0)).abs() < 1e-4 && (body_ys[1] - 75.0).abs() < 1e-4,
        "insert_design with link parameters (structure: false): expected [-75, 75], got {body_ys:?}"
    );

    // Row 4: inserted at 126 mm, then component.set_link_parameters { S: "150 mm" }.
    let mut host_set_param = Session::default();
    run(&mut host_set_param, "component.insert_design", json!({"path": unit_126, "name": "Unit", "structure": true}));
    assert_xy_close(&component_xy_positions(&host_set_param, "Seed"), &[(0.0, -63.0), (0.0, 63.0)], "before set_link_parameters");
    run(&mut host_set_param, "component.set_link_parameters", json!({"component": "Unit", "parameters": {"S": "150 mm"}}));
    assert_xy_close(&component_xy_positions(&host_set_param, "Seed"), &[(0.0, -75.0), (0.0, 75.0)], "set_link_parameters to S=150");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn linked_2x2_component_pattern_stays_on_two_symmetric_rows() {
    let dir = scratch("2x2-rows");
    let unit = dir.join("unit_2x2.sc");

    let (mut source, _) = jointed_seed_pattern(Some(2));
    assert_xy_close(&component_xy_positions(&source, "Seed"), &[(0.0, -63.0), (0.0, 63.0), (40.0, -63.0), (40.0, 63.0)], "initial 2x2 at S=126");
    run(&mut source, "file.save", json!({"path": unit}));

    let expected = [(0.0, -75.0), (0.0, 75.0), (40.0, -75.0), (40.0, 75.0)];

    let mut host_insert = Session::default();
    run(&mut host_insert, "component.insert_design", json!({"path": unit, "name": "Unit", "structure": true, "parameters": {"S": "150 mm"}}));
    assert_xy_close(&component_xy_positions(&host_insert, "Seed"), &expected, "2x2 insert_design with S=150");

    let mut host_set = Session::default();
    run(&mut host_set, "component.insert_design", json!({"path": unit, "name": "Unit", "structure": true}));
    run(&mut host_set, "component.set_link_parameters", json!({"component": "Unit", "parameters": {"S": "150 mm"}}));
    assert_xy_close(&component_xy_positions(&host_set, "Seed"), &expected, "2x2 set_link_parameters S=150");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn component_pattern_copies_follow_expressed_move_seed_in_one_refresh() {
    let dir = scratch("expressed-move");
    let unit = dir.join("expressed.sc");

    let mut source = Session::default();
    run(&mut source, "parameters.add", json!({"name": "S", "expression": "126 mm"}));
    let made = run(&mut source, "component.create", json!({"name": "Seed", "grounded": false}));
    let seed_occ = made["occurrence"].as_u64().unwrap();
    run(&mut source, "solid.box", json!({"length": 20, "width": 10, "height": 10, "center": [0, 0, 5], "operation": "new", "body_name": "Block"}));
    run(&mut source, "component.activate", json!({"component": "root"}));
    run(&mut source, "occurrence.move", json!({"occurrence": seed_occ, "translate": [0, "S / 2", 0], "capture": true}));
    run(&mut source, "solid.pattern.rectangular", json!({"components": ["Seed"], "dir1": [0, -1, 0], "count1": 2, "spacing1": "S"}));
    assert!(source.doc.assembly.joints.is_empty(), "test verifies expressed move without joints");
    assert_xy_close(&component_xy_positions(&source, "Seed"), &[(0.0, -63.0), (0.0, 63.0)], "initial expressed move S=126");
    run(&mut source, "file.save", json!({"path": unit}));

    let mut single = Session::new(Document::from_json(&source.doc.to_json()).unwrap());
    single.refresh();
    set_s_and_single_refresh(&mut single, "150 mm");
    assert_xy_close(&component_xy_positions(&single, "Seed"), &[(0.0, -75.0), (0.0, 75.0)], "single refresh after expressed move");

    let mut host = Session::default();
    run(&mut host, "component.insert_design", json!({"path": unit, "name": "Unit", "structure": true, "parameters": {"S": "150 mm"}}));
    assert_xy_close(&component_xy_positions(&host, "Seed"), &[(0.0, -75.0), (0.0, 75.0)], "linked expressed move S=150");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn joint_on_component_pattern_copy_converges_in_one_refresh() {
    let dir = scratch("joint-on-copy");
    let unit = dir.join("rider.sc");

    let (mut source, seed_occ) = jointed_seed_pattern(None);
    let seed_comp = source.doc.components.iter().find(|c| c.name == "Seed").unwrap().id;
    let copy_occ = source.doc.occurrences.iter().find(|o| o.component == seed_comp && o.id != seed_occ).unwrap().id;

    // Two plane datums with `flip: true` mate via `diag(1, -1, -1, 1)` (180 deg around X in
    // `solidcraft_doc::joints::flip_of`), so Seed and its copy have local +Y along world -Y.
    let copy_world = solidcraft_doc::joints::occurrence_world(&source.doc, copy_occ);
    assert!((copy_world[1][1] - (-1.0)).abs() < 1e-9, "copy local +Y should point along world -Y: {copy_world:?}");

    let rider = run(&mut source, "component.create", json!({"name": "Rider", "grounded": false}));
    let rider_occ = rider["occurrence"].as_u64().unwrap();
    run(&mut source, "solid.box", json!({"length": 10, "width": 10, "height": 10, "center": [0, 0, 5], "operation": "new", "body_name": "Peg"}));
    run(&mut source, "component.activate", json!({"component": "root"}));
    run(
        &mut source,
        "joint.create",
        json!({
            "type": "rigid",
            "a": {"occurrence": copy_occ, "plane": "XY"},
            "b": {"occurrence": rider_occ, "plane": "XY"},
            "flip": true,
            "offset_x": "25 mm",
            "offset_y": "-10 mm",
        }),
    );

    let assert_rider_offset = |s: &Session, expected_copy_y: f64, context: &str| {
        let seeds = component_xy_positions(s, "Seed");
        let riders = component_xy_positions(s, "Rider");
        assert_xy_close(&seeds, &[(0.0, expected_copy_y), (0.0, -expected_copy_y)], context);
        // `offset_y: -10 mm` in Copy's flipped frame (`local +Y = world -Y`) yields world `+10 mm`.
        let expected_rider = (25.0, expected_copy_y + 10.0);
        assert_xy_close(&riders, &[expected_rider], context);
        let delta = (riders[0].0 - seeds[0].0, riders[0].1 - seeds[0].1);
        assert!(
            (delta.0 - 25.0).abs() < 1e-4 && (delta.1 - 10.0).abs() < 1e-4,
            "{context}: Rider - Copy must stay constant (25, +10), got {delta:?}"
        );
    };

    assert_rider_offset(&source, -63.0, "initial Rider at S=126");
    run(&mut source, "file.save", json!({"path": unit}));

    let mut single = Session::new(Document::from_json(&source.doc.to_json()).unwrap());
    single.refresh();
    set_s_and_single_refresh(&mut single, "150 mm");
    assert_rider_offset(&single, -75.0, "single refresh Rider converges on copy at S=150");

    let mut host = Session::default();
    run(&mut host, "component.insert_design", json!({"path": unit, "name": "Unit", "structure": true, "parameters": {"S": "150 mm"}}));
    assert_rider_offset(&host, -75.0, "linked Rider converges on copy at S=150");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn unchanged_refresh_with_joint_and_component_pattern_preserves_doc_arc() {
    let (mut s, _) = jointed_seed_pattern(None);
    set_s_and_single_refresh(&mut s, "150 mm");
    // Ensure placement reuse and settled state are warm, then verify a no-op refresh keeps the Arc.
    s.refresh();
    let doc_before = s.doc.clone();
    crate::tests::doc_copies::take();
    s.refresh();
    assert!(std::sync::Arc::ptr_eq(&doc_before, &s.doc), "no-change refresh must preserve the exact Arc<Document>");
    assert_eq!(crate::tests::doc_copies::take(), 0, "no-change refresh must not copy the document");
}

#[test]
fn chained_component_pattern_and_subassembly_seed_follow_solved_pose_in_one_refresh() {
    // Part A: Chained component pattern (pattern 2 references pattern 1 by name).
    let (mut chained, _) = jointed_seed_pattern(None);
    let pat1 = chained.doc.features.iter().rev().find(|f| matches!(f.kind, FeatureKind::Pattern { .. })).unwrap().name.clone();
    run(&mut chained, "solid.pattern.rectangular", json!({"features": [pat1], "dir1": [1, 0, 0], "count1": 2, "spacing1": "40 mm"}));
    assert_xy_close(&component_xy_positions(&chained, "Seed"), &[(0.0, -63.0), (0.0, 63.0), (40.0, -63.0), (40.0, 63.0)], "chained initial at S=126");
    set_s_and_single_refresh(&mut chained, "150 mm");
    assert_xy_close(
        &component_xy_positions(&chained, "Seed"),
        &[(0.0, -75.0), (0.0, 75.0), (40.0, -75.0), (40.0, 75.0)],
        "chained single refresh at S=150",
    );

    // Part B: Seed inside a sub-assembly moved by a joint inside that sub-assembly.
    let mut nested = Session::default();
    run(&mut nested, "parameters.add", json!({"name": "S", "expression": "126 mm"}));
    let sub = run(&mut nested, "component.create", json!({"name": "Sub", "grounded": true}));
    let sub_occ = sub["occurrence"].as_u64().unwrap();
    let seed = run(&mut nested, "component.create", json!({"name": "Seed", "parent": "Sub", "grounded": false}));
    let seed_occ = seed["occurrence"].as_u64().unwrap();
    run(&mut nested, "solid.box", json!({"length": 20, "width": 10, "height": 10, "center": [0, 0, 5], "operation": "new", "body_name": "Block"}));
    run(&mut nested, "component.activate", json!({"component": "root"}));
    run(
        &mut nested,
        "joint.create",
        json!({
            "type": "rigid",
            "a": {"occurrence": sub_occ, "plane": "XY"},
            "b": {"occurrence": seed_occ, "plane": "XY"},
            "flip": true,
            "offset_y": "S / 2",
        }),
    );
    run(&mut nested, "solid.pattern.rectangular", json!({"components": ["Seed"], "dir1": [0, -1, 0], "count1": 2, "spacing1": "S"}));
    assert_xy_close(&component_xy_positions(&nested, "Seed"), &[(0.0, -63.0), (0.0, 63.0)], "subassembly seed initial at S=126");
    set_s_and_single_refresh(&mut nested, "150 mm");
    assert_xy_close(&component_xy_positions(&nested, "Seed"), &[(0.0, -75.0), (0.0, 75.0)], "subassembly seed single refresh at S=150");
}

#[test]
fn a_copy_held_by_its_own_joint_stays_where_the_joint_puts_it() {
    let world_xyz = |s: &Session, occ: u64| -> (f64, f64, f64) {
        let m = solidcraft_doc::joints::occurrence_world(&s.doc, occ);
        (m[3][0], m[3][1], m[3][2])
    };
    let assert_xyz = |actual: (f64, f64, f64), expected: (f64, f64, f64), ctx: &str| {
        assert!(
            (actual.0 - expected.0).abs() < 1e-4 && (actual.1 - expected.1).abs() < 1e-4 && (actual.2 - expected.2).abs() < 1e-4,
            "{ctx}: expected {expected:?}, got {actual:?}"
        );
    };

    // Part A: Direct rigid joint from grounded `Base` to pattern copy 1 (count = 3, spacing D).
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "D", "expression": "30 mm"}));
    let base_occ = run(&mut s, "component.create", json!({"name": "Base", "grounded": true}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "center": [0, 0, -5], "operation": "new", "body_name": "Plate"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let pin_occ = run(&mut s, "component.create", json!({"name": "Pin", "grounded": true}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 6, "width": 6, "height": 10, "center": [0, 0, 5], "operation": "new", "body_name": "Shaft"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "solid.pattern.rectangular", json!({"components": ["Pin"], "dir1": [1, 0, 0], "count1": 3, "spacing1": "D"}));

    let pin_comp = s.doc.components.iter().find(|c| c.name == "Pin").unwrap().id;
    let mut copies: Vec<u64> = s.doc.occurrences.iter().filter(|o| o.component == pin_comp && o.id != pin_occ).map(|o| o.id).collect();
    copies.sort_by(|&a, &b| world_xyz(&s, a).0.total_cmp(&world_xyz(&s, b).0));
    assert_eq!(copies.len(), 2, "expected two pattern copies");
    let (copy1, copy2) = (copies[0], copies[1]);

    let joint_id = run(&mut s, "joint.as_built", json!({"type": "rigid", "a": base_occ, "b": copy1, "name": "HoldCopy"}))["joint"].as_u64().unwrap();
    run(&mut s, "joint.edit", json!({"joint": joint_id, "offset": 10}));

    assert_xyz(world_xyz(&s, pin_occ), (0.0, 0.0, 0.0), "seed stays at z=0");
    assert_xyz(world_xyz(&s, copy1), (30.0, 0.0, 10.0), "jointed copy moves to z=10");
    assert_xyz(world_xyz(&s, copy2), (60.0, 0.0, 0.0), "unjointed copy stays at pattern spacing");

    // Second refresh keeps the jointed copy where its joint holds it.
    s.refresh();
    assert_xyz(world_xyz(&s, pin_occ), (0.0, 0.0, 0.0), "second refresh keeps seed at z=0");
    assert_xyz(world_xyz(&s, copy1), (30.0, 0.0, 10.0), "second refresh keeps jointed copy at z=10");
    assert_xyz(world_xyz(&s, copy2), (60.0, 0.0, 0.0), "second refresh keeps unjointed copy at pattern spacing");

    // Changing spacing moves copy2 while the jointed copy stays where its joint holds it.
    run(&mut s, "parameters.change", json!({"name": "D", "expression": "45 mm"}));
    assert_xyz(world_xyz(&s, pin_occ), (0.0, 0.0, 0.0), "seed stays at origin after spacing edit");
    assert_xyz(world_xyz(&s, copy1), (30.0, 0.0, 10.0), "jointed copy resists spacing edit");
    assert_xyz(world_xyz(&s, copy2), (90.0, 0.0, 0.0), "unjointed copy follows new spacing");

    // Part B: Copy reached through an intermediate part (`Base` -> `Link` -> `copy`).
    let mut s2 = Session::default();
    let base2 = run(&mut s2, "component.create", json!({"name": "Base", "grounded": true}))["occurrence"].as_u64().unwrap();
    run(&mut s2, "solid.box", json!({"length": 10, "width": 10, "height": 10, "center": [0, 0, -5], "operation": "new", "body_name": "Plate"}));
    run(&mut s2, "component.activate", json!({"component": "root"}));
    let link = run(&mut s2, "component.create", json!({"name": "Link", "grounded": false}))["occurrence"].as_u64().unwrap();
    run(&mut s2, "solid.box", json!({"length": 10, "width": 10, "height": 10, "center": [15, 0, 5], "operation": "new", "body_name": "Arm"}));
    run(&mut s2, "component.activate", json!({"component": "root"}));
    let pin2 = run(&mut s2, "component.create", json!({"name": "Pin", "grounded": true}))["occurrence"].as_u64().unwrap();
    run(&mut s2, "solid.box", json!({"length": 6, "width": 6, "height": 10, "center": [0, 0, 5], "operation": "new", "body_name": "Shaft"}));
    run(&mut s2, "component.activate", json!({"component": "root"}));
    run(&mut s2, "solid.pattern.rectangular", json!({"components": ["Pin"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 30}));

    let pin2_comp = s2.doc.components.iter().find(|c| c.name == "Pin").unwrap().id;
    let copy_via_link = s2.doc.occurrences.iter().find(|o| o.component == pin2_comp && o.id != pin2).unwrap().id;
    let j_base_link = run(&mut s2, "joint.as_built", json!({"type": "rigid", "a": base2, "b": link, "name": "BaseLink"}))["joint"].as_u64().unwrap();
    run(&mut s2, "joint.as_built", json!({"type": "rigid", "a": link, "b": copy_via_link, "name": "LinkCopy"}));
    run(&mut s2, "joint.edit", json!({"joint": j_base_link, "offset": 12}));

    assert_xyz(world_xyz(&s2, pin2), (0.0, 0.0, 0.0), "seed stays at z=0 in indirect chain");
    assert_xyz(world_xyz(&s2, link), (0.0, 0.0, 12.0), "intermediate link moves to z=12");
    assert_xyz(world_xyz(&s2, copy_via_link), (30.0, 0.0, 12.0), "copy held via intermediate part moves to z=12");
    s2.refresh();
    assert_xyz(world_xyz(&s2, pin2), (0.0, 0.0, 0.0), "second refresh keeps seed at z=0 in indirect chain");
    assert_xyz(world_xyz(&s2, copy_via_link), (30.0, 0.0, 12.0), "indirectly jointed copy stays at z=12");
}

/// #34422 review: following a sketch pattern's copies takes only the thin extrudes on that sketch
/// mutably; every other feature stays shared with a copy of the list taken before (an undo step
/// holds one), instead of being copied. On the old walk over every feature mutably, each shared
/// feature was copied before its kind was read.
#[test]
fn following_pattern_copies_leaves_unrelated_features_shared() {
    let mut doc = Document::new("thin copies");
    for k in 0..3 {
        let x = 20.0 * f64::from(k);
        let b = serde_json::json!({"type": "box", "corner": [x, 0.0, 0.0], "length": "10", "width": "10", "height": "5", "operation": "new_body"});
        doc.add_feature(serde_json::from_value(b).unwrap(), None).unwrap();
    }
    let before = doc.features.clone();
    crate::follow_thin_copies(&mut doc.features, 999, &[], &solidcraft_sketch::Sketch::new());
    let shared = doc.features.as_slice().iter().zip(before.as_slice()).filter(|(a, b)| std::sync::Arc::ptr_eq(a, b)).count();
    assert_eq!(shared, 3, "every feature stays shared with the copy taken before");
}

/// #34422 review: the thin extrudes on the sketch whose pattern changed follow it, and only they
/// are taken mutably. Sketch 7's pattern had one copy, `c2`, that is no longer made: the wall on
/// sketch 7 that ran along `c1` and `c2` keeps `c1`, while a box and a wall on sketch 8 with the
/// same curves stay shared with the copy of the list taken before (an undo step holds one). A
/// walk that took every feature mutably once one matched would copy those two as well.
#[test]
fn following_pattern_copies_changes_only_the_walls_on_that_sketch() {
    let mut doc = Document::new("thin copies");
    let wall = |sketch: u64| serde_json::json!({"type": "extrude", "sketch": sketch, "profiles": {"type": "all"}, "extent": {"distance": "5"}, "thin": {"curves": ["c1", "c2"], "thickness": "1"}});
    let boxed = serde_json::json!({"type": "box", "corner": [0.0, 0.0, 0.0], "length": "10", "width": "10", "height": "5", "operation": "new_body"});
    for f in [boxed, wall(7), wall(8)] {
        doc.add_feature(serde_json::from_value(f).unwrap(), None).unwrap();
    }
    let before = doc.features.clone();
    let pattern: solidcraft_sketch::SketchPattern = serde_json::from_value(serde_json::json!({
        "id": "p1", "entities": ["c1"], "kind": {"type": "circular", "center": "o", "count": 2, "angle": 360.0},
        "instances": [{"index": [1, 0], "curves": ["c2"], "points": [], "constraints": []}]
    }))
    .unwrap();
    crate::follow_thin_copies(&mut doc.features, 7, &[pattern], &solidcraft_sketch::Sketch::new());
    let curves = |i: usize| match doc.features.as_slice().get(i).map(|f| &f.kind) {
        Some(solidcraft_doc::FeatureKind::Extrude { thin: Some(t), .. }) => t.curves.clone(),
        _ => Vec::new(),
    };
    assert_eq!(curves(1), ["c1"], "the wall on sketch 7 leaves the copy no longer made");
    assert_eq!(curves(2), ["c1", "c2"], "the wall on sketch 8 keeps its curves");
    let shared: Vec<bool> = doc.features.as_slice().iter().zip(before.as_slice()).map(|(a, b)| std::sync::Arc::ptr_eq(a, b)).collect();
    assert_eq!(shared, [true, false, true], "only the wall on sketch 7 is copied");
}
