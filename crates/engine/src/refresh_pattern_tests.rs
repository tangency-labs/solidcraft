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
