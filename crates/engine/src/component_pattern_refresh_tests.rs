//! A refresh of a design with a component Pattern places the copies on a copy of the design,
//! then made that copy the design through `doc_mut`. Whenever anything else held the design (a
//! command's undo step, the model's placement proof), `doc_mut` first copied the whole design a
//! second time, only to overwrite that copy. `Session::replace_doc` makes it the design without
//! the second copy, with every effect of `*doc_mut() = doc`, the design's address included.
//!
//! The bench prints the counts before and after:
//! `cargo test -p solidcraft-engine --lib component_pattern_refresh_bench -- --ignored --nocapture`

use std::sync::{Arc, Weak};

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::{Document, FeatureKind, Operation, point_expr};

use crate::Session;
use crate::tests::doc_copies;

/// The design becomes `doc` as it did: through `doc_mut`.
fn old_replace(s: &mut Session, doc: Document) {
    *s.doc_mut() = doc;
}

/// The start of a refresh as it was, up to the copies placed: the model is evaluated, then the
/// copies are placed on a copy of the design, which becomes the design through `doc_mut`.
/// Returns whether the design changed.
fn old_refresh_step(s: &mut Session) -> bool {
    s.model.evaluate_shared(&s.doc);
    let state = s.model.state();
    let mut doc = (*s.doc).clone();
    if solidcraft_doc::reconcile_component_patterns(&mut doc, &state).is_ok() && doc != *s.doc {
        *s.doc_mut() = doc;
        return true;
    }
    false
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

/// A design with one component Pattern whose count is the parameter `n` (2), and `extra` boxes.
fn patterned(extra: usize) -> Document {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "2", "unit": ""}));
    run(&mut s, "component.create", json!({"name": "Unit"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "center": [0, 0, 5], "operation": "new", "body_name": "Block"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "solid.pattern.rectangular", json!({"components": ["Unit"], "dir1": [1, 0, 0], "count1": "n", "spacing1": 30}));
    let mut doc = (*s.doc).clone();
    boxes(&mut doc, extra);
    doc
}

/// The Pattern's count, changed in the design without placing the copies again.
fn set_count(s: &mut Session, n: &str) {
    let param = s.doc_mut().params.iter_mut().find(|p| p.name == "n").unwrap();
    param.expr = n.to_string();
}

fn copies(doc: &Document) -> usize {
    doc.occurrences.iter().filter(|o| o.component != 0).count()
}

fn lcg(seed: &mut u64) -> usize {
    *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    (*seed >> 33) as usize
}

/// What else holds the design when it is replaced.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Held {
    Nothing,
    Strong,
    Weak,
    Both,
}

const HELD: [Held; 4] = [Held::Nothing, Held::Strong, Held::Weak, Held::Both];

/// A session on `start` whose design nothing else holds (`doc_mut` gives it an allocation of
/// its own), then held as `held` says.
fn session(start: &Document, held: Held) -> (Session, Option<Arc<Document>>, Option<Weak<Document>>) {
    let mut s = Session::new(start.clone());
    s.doc_mut().name.push('*');
    let strong = matches!(held, Held::Strong | Held::Both).then(|| s.doc.clone());
    let weak = matches!(held, Held::Weak | Held::Both).then(|| Arc::downgrade(&s.doc));
    (s, strong, weak)
}

/// Replace the design of a session on `start` by `next`, the old way and the new way, and
/// check that the two sessions are left the same. Returns whether the address was kept.
fn same_replacement(start: &Document, next: &Document, held: Held) -> bool {
    let (mut a, strong_a, weak_a) = session(start, held);
    let (mut b, strong_b, weak_b) = session(start, held);
    let (ptr_a, ptr_b) = (Arc::as_ptr(&a.doc), Arc::as_ptr(&b.doc));
    let (gen_a, gen_b) = (a.doc_generation, b.doc_generation);
    let (rev_a, rev_b) = (a.revision, b.revision);

    doc_copies::take();
    old_replace(&mut a, next.clone());
    let old_copies = doc_copies::take();
    b.replace_doc(next.clone());
    let new_copies = doc_copies::take();

    assert!(*a.doc == *next && *b.doc == *next, "{held:?}: the design is `next`");
    let kept = Arc::as_ptr(&a.doc) == ptr_a;
    assert_eq!(kept, Arc::as_ptr(&b.doc) == ptr_b, "{held:?}: the address is kept alike");
    assert_eq!(kept, held == Held::Nothing, "{held:?}: kept only when nothing else holds the design");
    assert_eq!(a.doc_generation.wrapping_sub(gen_a), b.doc_generation.wrapping_sub(gen_b), "{held:?}: caches forgotten alike");
    assert_eq!(a.doc_generation.wrapping_sub(gen_a), 1, "{held:?}");
    assert_eq!((a.revision - rev_a, b.revision - rev_b), (0, 0), "{held:?}: the revision is the refresh's to bump");
    assert!(a.refreshed_doc.is_none() && b.refreshed_doc.is_none(), "{held:?}");
    assert_eq!((Arc::strong_count(&a.doc), Arc::weak_count(&a.doc)), (Arc::strong_count(&b.doc), Arc::weak_count(&b.doc)), "{held:?}");
    assert_eq!((Arc::strong_count(&b.doc), Arc::weak_count(&b.doc)), (1, 0), "{held:?}");
    match (&strong_a, &strong_b) {
        (Some(x), Some(y)) => {
            assert!(**x == **y && !Arc::ptr_eq(x, &a.doc) && !Arc::ptr_eq(y, &b.doc), "{held:?}: a holder keeps the old design");
            assert_eq!(Arc::strong_count(x), Arc::strong_count(y), "{held:?}");
        }
        (None, None) => {}
        _ => panic!("{held:?}: held alike"),
    }
    let (up_a, up_b) = (weak_a.and_then(|w| w.upgrade()), weak_b.and_then(|w| w.upgrade()));
    assert_eq!(up_a.is_some(), up_b.is_some(), "{held:?}: a weak handle upgrades alike");
    assert_eq!(up_b.is_some(), held == Held::Both, "{held:?}: only while another holder keeps the old design");
    if let (Some(x), Some(y)) = (&up_a, &up_b) {
        assert!(**x == **y && Arc::ptr_eq(x, strong_a.as_ref().unwrap()) && Arc::ptr_eq(y, strong_b.as_ref().unwrap()), "{held:?}");
    }
    assert_eq!(old_copies, usize::from(matches!(held, Held::Strong | Held::Both)), "{held:?}: `doc_mut` copied a shared design");
    assert_eq!(new_copies, 0, "{held:?}: nothing copied");
    kept
}

fn random_doc(seed: &mut u64, name: &str) -> Document {
    let mut doc = Document::new(name);
    boxes(&mut doc, lcg(seed) % 4);
    doc
}

#[test]
fn the_design_is_replaced_as_before_on_random_designs() {
    let mut seed = 0x5eed_u64;
    let (mut kept, mut moved) = (0, 0);
    for round in 0..48 {
        let start = random_doc(&mut seed, "start");
        let next = match round % 4 {
            // `start` again, renamed as `session` renames it.
            0 => {
                let mut same = start.clone();
                same.name.push('*');
                same
            }
            1 => Document::new(""),
            _ => random_doc(&mut seed, "next"),
        };
        let held = HELD[lcg(&mut seed) % HELD.len()];
        if same_replacement(&start, &next, held) {
            kept += 1;
        } else {
            moved += 1;
        }
    }
    assert!(kept > 0 && moved > 0, "both ways taken: {kept} kept, {moved} moved");
}

#[test]
fn the_design_is_replaced_as_before_at_the_edges() {
    let empty = Document::new("");
    let mut one = Document::new("one");
    boxes(&mut one, 1);
    let mut same = one.clone();
    same.name.push('*');
    let pattern = patterned(0);
    for held in HELD {
        // The same design again, an empty one, one from an empty one, and a component Pattern.
        same_replacement(&one, &same, held);
        same_replacement(&one, &empty, held);
        same_replacement(&empty, &one, held);
        same_replacement(&one, &pattern, held);
        same_replacement(&pattern, &one, held);
    }
}

#[test]
fn a_refresh_places_the_copies_as_before() {
    let base = patterned(3);
    let mut old = Session::new(base.clone());
    let mut new = Session::new(base);
    for n in ["4", "1", "3"] {
        set_count(&mut old, n);
        set_count(&mut new, n);
        assert!(old_refresh_step(&mut old), "the copies move for {n}");
        new.refresh();
        assert_eq!(old.doc.occurrences, new.doc.occurrences, "same copies for {n}");
        assert_eq!(copies(&new.doc), n.parse::<usize>().unwrap(), "the copies follow the count");
    }
}

#[test]
fn a_refresh_that_moves_the_copies_copies_the_design_once() {
    let mut s = Session::new(patterned(3));
    set_count(&mut s, "4");
    // What a command's undo step holds.
    let held = s.doc.clone();
    doc_copies::take();
    s.refresh();
    assert_eq!(doc_copies::take(), 0, "the placed copies are not copied again");
    assert!(!Arc::ptr_eq(&held, &s.doc), "the design changed");
    assert_eq!((copies(&held), copies(&s.doc)), (2, 4), "the holder keeps the design it held");
}

/// Whole-design copies made to place the copies once, before and after, on a design of
/// `features` boxes that a command's undo step holds: the copy the copies are placed on, and
/// those `doc_mut` makes. Also the number of features each copy copies.
fn counts(features: usize) -> (usize, usize, usize) {
    let base = patterned(features);
    let all = base.features.len();
    let mut old = Session::new(base.clone());
    let mut new = Session::new(base);
    set_count(&mut old, "5");
    set_count(&mut new, "5");
    let (_held_old, _held_new) = (old.doc.clone(), new.doc.clone());
    doc_copies::take();
    assert!(old_refresh_step(&mut old));
    let before = 1 + doc_copies::take();
    new.refresh();
    let after = 1 + doc_copies::take();
    assert_eq!(old.doc.occurrences, new.doc.occurrences);
    (before, after, all)
}

#[test]
fn the_design_copies_halve() {
    let (before, after, _) = counts(20);
    assert_eq!((before, after), (2, 1), "one whole-design copy, not two");
}

#[test]
#[ignore = "prints counts"]
fn component_pattern_refresh_bench() {
    println!("| Scenario | Before | After | Speedup |");
    for features in [100, 500] {
        let (before, after, all) = counts(features);
        println!("| {features} boxes, held by undo: design copies | {before} | {after} | {:.1}x |", before as f64 / after as f64);
        println!("| {features} boxes, held by undo: features copied | {} | {} | {:.1}x |", before * all, after * all, before as f64 / after as f64);
    }
}
