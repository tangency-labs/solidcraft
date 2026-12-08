//! [`super::active_body`] answers from the last body when the active component owns it, and only
//! otherwise works out the owner of every body (#28117): parity with the search it replaced, and
//! the owners it no longer works out.

use std::cell::Cell;
use std::sync::Arc;

use solidcraft_engine::Sel;
use solidcraft_engine::doc::{Document, Feature, ModelBody, ModelState};

thread_local! {
    /// Bodies whose owner [`super::active_body`] worked out, and timeline features it indexed.
    static OWNERS: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
}

/// Counts `owners` bodies whose owner was worked out and `indexed` timeline features indexed.
pub(super) fn count_owners(owners: usize, indexed: usize) {
    OWNERS.with(|c| {
        let (o, i) = c.get();
        c.set((o + owners, i + indexed));
    });
}

/// The counts since the last call, reset.
fn take_counts() -> (usize, usize) {
    OWNERS.with(|c| c.replace((0, 0)))
}

/// The search before #28117, as it was, counting as the new one does: every body's owner, with
/// the timeline indexed once.
fn old_active_body<'a>(app: &'a crate::SolveApp, state: &'a ModelState, counts: &mut (usize, usize)) -> Option<&'a str> {
    let selected = app.session.selection.iter().find_map(|s| match s {
        Sel::Body { name } => Some(name.as_str()),
        Sel::Face { body, .. } | Sel::Edge { body, .. } => Some(body.as_str()),
        _ => None,
    });
    // The owners in one pass: asked body by body, each one searched the timeline, and the
    // ribbon asks this several times a frame.
    selected.or_else(|| {
        counts.0 += state.bodies.len();
        counts.1 += app.session.doc.features.len();
        let owners = app.session.doc.model_body_components(state);
        state.bodies.iter().zip(owners).rev().find(|(_, c)| *c == app.session.active_component).map(|(b, _)| b.name.as_str())
    })
}

/// A body of a made-up design and how its owner is found.
#[derive(Clone, Copy)]
struct BodySpec {
    /// The feature that made it (it may be missing from the timeline).
    feature: u64,
    /// The component the evaluation gave it.
    component: u64,
    /// A timeline transfer moved it: its owner is `component`.
    transferred: bool,
    /// A placement of a definition: its owner is `component`.
    placed: bool,
    /// Where the document says it was moved.
    moved_to: Option<u64>,
}

impl BodySpec {
    fn made_by(feature: u64) -> BodySpec {
        BodySpec { feature, component: 0, transferred: false, placed: false, moved_to: None }
    }
}

/// A harness with one box in it, the box's feature and the box's body: the copies of them make
/// up the designs below.
fn templates() -> (crate::scenario::Harness, Feature, ModelBody) {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", serde_json::json!({"body_name":"Box", "operation":"new", "length":10, "width":10, "height":10})).unwrap();
    let feature = h.app.session.doc.features.last().cloned().unwrap();
    let body = h.app.session.model.state().bodies.last().cloned().unwrap();
    (h, feature, body)
}

/// Puts a design in `h`: the timeline `features` (id, component) and the document's moves; returns
/// the evaluated state of `bodies`, each with its name.
fn install(h: &mut crate::scenario::Harness, tf: &Feature, tb: &ModelBody, features: &[(u64, u64)], bodies: &[(String, BodySpec)]) -> ModelState {
    let mut doc: Document = (*h.app.session.doc).clone();
    doc.features = features
        .iter()
        .map(|&(id, component)| {
            let mut f = tf.clone();
            f.id = id;
            f.component = component;
            f
        })
        .collect();
    doc.body_components.clear();
    let mut state = ModelState::default();
    for (name, spec) in bodies {
        if let Some(to) = spec.moved_to {
            doc.body_components.insert(name.clone(), to);
        }
        let mut b = tb.clone();
        b.name = name.clone();
        b.feature = spec.feature;
        b.component = spec.component;
        b.transferred = spec.transferred;
        b.source_name = spec.placed.then(|| "Definition".to_string());
        state.bodies.push(b);
    }
    h.app.session.doc = Arc::new(doc);
    state
}

fn named(bodies: &[BodySpec]) -> Vec<(String, BodySpec)> {
    bodies.iter().enumerate().map(|(i, b)| (format!("Body{i}"), *b)).collect()
}

/// Both searches on the installed design: the answers, then the counts (old, new).
fn both(h: &crate::scenario::Harness, state: &ModelState) -> (Option<String>, Option<String>, (usize, usize), (usize, usize)) {
    let mut old_counts = (0, 0);
    let old = old_active_body(&h.app, state, &mut old_counts).map(str::to_owned);
    take_counts();
    let new = super::active_body(&h.app, state).map(str::to_owned);
    (old, new, old_counts, take_counts())
}

/// Fixed-seed splitmix64.
struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }

    fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }
}

/// Random small designs: repeated and missing feature ids, transfers, placements, moved bodies,
/// repeated body names, an active component that owns nothing, a picked body or none.
#[test]
fn random_designs_find_the_same_active_body() {
    let (mut h, tf, tb) = templates();
    let mut rng = Rng(0x2811_7000_0000_0001);
    let mut fast = 0;
    for case in 0..3000 {
        let features: Vec<(u64, u64)> = (0..rng.below(12)).map(|_| (1 + rng.below(10), rng.below(4))).collect();
        let count = rng.below(10);
        let bodies: Vec<(String, BodySpec)> = (0..count)
            .map(|i| {
                let name = if rng.one_in(6) { format!("Body{}", rng.below(count + 1)) } else { format!("Body{i}") };
                let spec = BodySpec {
                    feature: rng.below(12),
                    component: rng.below(4),
                    transferred: rng.one_in(5),
                    placed: rng.one_in(5),
                    moved_to: rng.one_in(5).then(|| rng.below(4)),
                };
                (name, spec)
            })
            .collect();
        let state = install(&mut h, &tf, &tb, &features, &bodies);
        h.app.session.active_component = rng.below(5);
        h.app.session.selection = if rng.one_in(4) { vec![Sel::Body { name: format!("Body{}", rng.below(10)) }] } else { Vec::new() };
        let (old, new, old_counts, new_counts) = both(&h, &state);
        assert_eq!(new, old, "case {case}");
        assert!(new_counts.0 <= old_counts.0 + 1 && new_counts.1 <= old_counts.1, "case {case}: {new_counts:?} against {old_counts:?}");
        if new_counts == (1, 0) {
            fast += 1;
        }
    }
    assert!(fast > 250, "the last body settles it in many cases ({fast})");
}

#[test]
fn edge_cases_find_the_same_active_body() {
    let (mut h, tf, tb) = templates();
    h.app.session.selection = Vec::new();
    let check = |h: &mut crate::scenario::Harness, features: &[(u64, u64)], bodies: &[BodySpec], active: u64, expected: Option<&str>| {
        let state = install(h, &tf, &tb, features, &named(bodies));
        h.app.session.active_component = active;
        let (old, new, old_counts, new_counts) = both(h, &state);
        assert_eq!(old.as_deref(), expected, "the old search on {features:?}");
        assert_eq!(new, old, "on {features:?}, active {active}");
        (old_counts, new_counts)
    };
    // No body at all: nothing worked out.
    assert_eq!(check(&mut h, &[(1, 0)], &[], 0, None).1, (0, 0));
    // The last body is the active component's: it alone is asked.
    let root = [BodySpec::made_by(1), BodySpec::made_by(1)];
    assert_eq!(check(&mut h, &[(1, 0)], &root, 0, Some("Body1")).1, (1, 0));
    // A later body in another component: the earlier one, through every owner.
    let mixed = [BodySpec::made_by(1), BodySpec::made_by(2), BodySpec::made_by(3)];
    let (_, new) = check(&mut h, &[(1, 0), (2, 0), (3, 7)], &mixed, 0, Some("Body1"));
    assert_eq!(new, (1 + 3, 3));
    // The active component owns nothing.
    check(&mut h, &[(1, 0), (2, 0), (3, 7)], &mixed, 5, None);
    // A feature id the timeline repeats: its first feature's component, in both.
    let repeated = [BodySpec::made_by(5)];
    check(&mut h, &[(5, 2), (5, 0)], &repeated, 2, Some("Body0"));
    check(&mut h, &[(5, 2), (5, 0)], &repeated, 0, None);
    // A feature missing from the timeline: the root.
    check(&mut h, &[(1, 3)], &[BodySpec::made_by(9)], 0, Some("Body0"));
    // Moved, transferred and placed bodies keep the owner they were given.
    let moved = BodySpec { moved_to: Some(4), ..BodySpec::made_by(1) };
    check(&mut h, &[(1, 0)], &[moved], 4, Some("Body0"));
    check(&mut h, &[(1, 0)], &[moved], 0, None);
    let transferred = BodySpec { transferred: true, component: 6, moved_to: Some(4), ..BodySpec::made_by(1) };
    check(&mut h, &[(1, 0)], &[transferred], 6, Some("Body0"));
    let placed = BodySpec { placed: true, component: 6, ..BodySpec::made_by(1) };
    check(&mut h, &[(1, 0)], &[BodySpec::made_by(1), placed], 0, Some("Body0"));
    check(&mut h, &[(1, 0)], &[BodySpec::made_by(1), placed], 6, Some("Body1"));
    // A picked body wins without any owner worked out.
    let state = install(&mut h, &tf, &tb, &[(1, 0)], &named(&root));
    h.app.session.selection = vec![Sel::Body { name: "Picked".into() }];
    let (old, new, _, new_counts) = both(&h, &state);
    assert_eq!((old.as_deref(), new.as_deref(), new_counts), (Some("Picked"), Some("Picked"), (0, 0)));
}

/// A part modelled at the top level: the last body settles it, where every owner was worked
/// out and the whole timeline indexed on every call.
#[test]
fn a_part_asks_only_its_last_body() {
    let (mut h, tf, tb) = templates();
    let features: Vec<(u64, u64)> = (1..=400).map(|id| (id, 0)).collect();
    let bodies: Vec<BodySpec> = (0..150).map(|i| BodySpec::made_by(1 + i * 2)).collect();
    let state = install(&mut h, &tf, &tb, &features, &named(&bodies));
    h.app.session.selection = Vec::new();
    h.app.session.active_component = 0;
    let (old, new, old_counts, new_counts) = both(&h, &state);
    assert_eq!((old.as_deref(), new.as_deref()), (Some("Body149"), Some("Body149")));
    assert_eq!(old_counts, (150, 400));
    assert_eq!(new_counts, (1, 0), "one owner, no timeline indexed");
    assert!(old_counts.0 >= 100 * new_counts.0);
}

/// Owners worked out and timeline features indexed per call, before and after.
#[test]
#[ignore = "bench: prints the counts"]
fn bench_active_body_counts() {
    let (mut h, tf, tb) = templates();
    let features: Vec<(u64, u64)> = (1..=400).map(|id| (id, if id > 300 { 7 } else { 0 })).collect();
    let part: Vec<BodySpec> = (0..150).map(|i| BodySpec::made_by(1 + i * 2)).collect();
    let mut assembly: Vec<BodySpec> = (0..150).map(|i| BodySpec::made_by(1 + i)).collect();
    assembly.extend((0..50).map(|i| BodySpec { placed: true, component: 7, ..BodySpec::made_by(301 + i) }));
    let scenarios: [(&str, &[BodySpec], Vec<Sel>); 3] = [
        ("Part: 400 features, 150 bodies, nothing picked", part.as_slice(), Vec::new()),
        ("Assembly: 150 top-level bodies, then 50 placed, nothing picked", assembly.as_slice(), Vec::new()),
        ("Part, a body picked", part.as_slice(), vec![Sel::Body { name: "Body3".into() }]),
    ];
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    for (label, bodies, selection) in scenarios {
        let state = install(&mut h, &tf, &tb, &features, &named(bodies));
        h.app.session.selection = selection;
        h.app.session.active_component = 0;
        let (old, new, (oo, oi), (no, ni)) = both(&h, &state);
        assert_eq!(new, old);
        let speedup = if no + ni == 0 { "1x (no owner)".to_string() } else { format!("{:.2}x", (oo + oi) as f64 / (no + ni) as f64) };
        println!("| {label} | {oo} owners, {oi} indexed | {no} owners, {ni} indexed | {speedup} |");
    }
}
