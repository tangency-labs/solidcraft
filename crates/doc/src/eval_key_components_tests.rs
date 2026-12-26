//! `EvalKey` reads the design's feature-to-component map from the pass's one [`FeatureComponents`]
//! instead of building a set for each feature; a key of the capture stepper's copy of the design
//! still maps that copy itself. `EvalKey::new`, which builds its own set as the key always did, is
//! the reference the keys are compared with.

use cad_values::Vec3;

use super::cost_tests::counted;
use super::{CaptureStepper, ComponentDigests, EvalKey, FeatureComponents, ImportDigests, ModelState, construction_indices, evaluation_values};
use crate::*;

struct Lcg(u64);

impl Lcg {
    fn next(&mut self, bound: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) % bound
    }
}

fn boxes(doc: &mut Document, seed: u64, count: usize, components: usize) {
    let mut rng = Lcg(seed);
    let mut comps = vec![0u64];
    for k in 0..components {
        let parent = comps[rng.next(comps.len() as u64) as usize];
        comps.push(doc.add_component(Some(&format!("C{k}")), parent).unwrap());
    }
    for k in 0..count {
        let cut = k > 0 && rng.next(5) == 0;
        let kind = FeatureKind::Box {
            corner: point_expr(Vec3::new(12.0 * k as f64, 0.0, if cut { -1.0 } else { 0.0 })),
            length: "10".into(),
            width: "10".into(),
            height: "4".into(),
            operation: if cut { Operation::Cut } else { Operation::NewBody },
            centred: false,
            turn: None,
        };
        let id = doc.add_feature(kind, None).unwrap();
        let f = doc.feature_mut(id).unwrap();
        f.component = comps[rng.next(comps.len() as u64) as usize];
        if cut {
            f.participants = vec![format!("B{}", rng.next(k as u64))];
        }
        f.body_names = vec![format!("B{k}")];
    }
}

type Fields = (u64, u64, Option<u64>, Option<u64>);

/// Every key field of feature `i`, built with `components` when given, else as `EvalKey::new` does,
/// and the timelines mapped building the key alone (the chain fingerprint it needs comes before).
fn key(doc: &Document, model: &Model, i: usize, components: Option<&FeatureComponents>) -> (Fields, usize) {
    let vals = evaluation_values(doc).0;
    let (steps, comps, constructions) = (ImportDigests::default(), ComponentDigests::of(doc), construction_indices(doc));
    let f = &doc.features[i];
    let default = ModelState::default();
    let st: &ModelState = if i == 0 { &default } else { &model.results[i - 1].state };
    let fp = super::chain_fingerprint(doc, &vals, f, 0, false, &steps, Some(st), &constructions, &FeatureComponents::new(doc));
    let mut built = None;
    let maps = counted(|| {
        built = Some(match components {
            Some(c) => EvalKey::with_components(doc, &vals, f, fp, 11, 22, st, &steps, &constructions, &comps, c),
            None => EvalKey::new(doc, &vals, f, fp, 11, 22, st, &steps, &constructions, &comps),
        })
    })
    .feature_maps;
    let k = built.expect("the key is built");
    ((k.whole, k.reached, k.reads_key(doc, f, st), k.relative), maps)
}

fn keys(doc: &Document, model: &Model, i: usize, components: Option<&FeatureComponents>) -> Fields {
    key(doc, model, i, components).0
}

#[test]
fn keys_match_the_key_that_builds_its_own_set() {
    for (seed, count, components) in [(1, 12, 0), (2, 40, 3), (3, 40, 9), (4, 1, 2), (5, 25, 1)] {
        let mut doc = Document::new("eval key components");
        boxes(&mut doc, seed, count, components);
        let mut model = Model::new();
        model.evaluate(&doc);
        let shared = FeatureComponents::new(&doc);
        for i in 0..doc.features.len() {
            assert_eq!(keys(&doc, &model, i, Some(&shared)), keys(&doc, &model, i, None), "seed {seed} feature {i}");
        }
    }
}

/// The keys of `copy`, a copy of the design the pass's `set` maps, built with that set and as
/// `EvalKey::new` builds them: the same fields, and the same timelines mapped (the key maps the
/// copy itself rather than searching it for each body it reads). Returns the timelines mapped.
fn assert_keys_of_a_copy(copy: &Document, model: &Model, set: &FeatureComponents) -> usize {
    let mut maps = 0;
    for i in 0..copy.features.len() {
        let (shared, own) = (key(copy, model, i, Some(set)), key(copy, model, i, None));
        assert_eq!(shared, own, "feature {i}");
        maps += own.1;
    }
    maps
}

/// The capture stepper evaluates a copy of the design: a key of the copy given the set of the
/// original is the key that builds its own set.
#[test]
fn a_key_of_another_copy_of_the_design_maps_that_copy() {
    let mut doc = Document::new("eval key components copy");
    boxes(&mut doc, 11, 64, 6);
    let mut model = Model::new();
    model.evaluate(&doc);
    let copy = doc.clone();
    let maps = assert_keys_of_a_copy(&copy, &model, &FeatureComponents::new(&doc));
    assert!(maps >= 1, "no key of the cuts found a body's part through its feature");
}

type Bodies = Vec<(String, u64, Option<i64>)>;
type Results = Vec<(u64, Option<String>, bool, Bodies)>;

/// Each result's feature, error, skip and bodies (name, feature, volume to the cubic micrometre).
fn results(model: &Model) -> Results {
    let body = |b: &super::ModelBody| (b.name.clone(), b.feature, b.volume().map(|v| (v * 1e9).round() as i64));
    model.results.iter().map(|r| (r.id, r.error.clone(), r.skipped, r.state.bodies.iter().map(body).collect())).collect()
}

/// A design with a captured position is evaluated on the capture stepper's copy of it. The keys of
/// that copy built with the pass's set of the design are the keys built with their own set, and a
/// pass taking earlier results by those keys gives the model a pass from scratch gives.
#[test]
fn keys_on_the_capture_steppers_copy_match_and_its_pass_matches_a_pass_from_scratch() {
    let mut doc = Document::new("eval key components stepper");
    boxes(&mut doc, 11, 64, 6);
    doc.occurrences.first_mut().expect("a component's occurrence").base_transform = Some(crate::IDENTITY);
    let mut model = Model::new();
    model.evaluate(&doc);
    let stepper = CaptureStepper::new(&doc, &evaluation_values(&doc).0).expect("the design steps its captured positions");
    let maps = assert_keys_of_a_copy(stepper.doc(), &model, &FeatureComponents::new(&doc));
    assert!(maps >= 1, "no key of the cuts found a body's part through its feature");

    // Editing the first feature changes every chain fingerprint after it: each later feature
    // reaches its key on the stepper's copy.
    let mut edited = doc.clone();
    let first = &mut edited.features[0].kind;
    assert!(matches!(first, FeatureKind::Box { .. }), "the first feature is a box");
    if let FeatureKind::Box { height, .. } = first {
        *height = "5".into();
    }
    model.evaluate(&edited);
    let mut cold = Model::new();
    cold.evaluate(&edited);
    assert_eq!(results(&model), results(&cold));
}

/// A feature of a component the design lacks, and a feature id repeated in the timeline: the
/// set answers as [`Document::feature`] does (the first feature with that id), whether it maps
/// its own design or searches another; an empty timeline knows no feature.
#[test]
fn a_feature_of_a_missing_component_a_repeated_id_and_an_empty_timeline_keep_their_keys() {
    let mut doc = Document::new("eval key components edge");
    boxes(&mut doc, 9, 6, 2);
    doc.features[3].component = 987_654;
    let mut model = Model::new();
    model.evaluate(&doc);
    let shared = FeatureComponents::new(&doc);
    for i in 0..doc.features.len() {
        assert_eq!(keys(&doc, &model, i, Some(&shared)), keys(&doc, &model, i, None), "feature {i}");
    }
    let id = doc.features[3].id;
    assert_eq!(shared.component(&doc, id), Some(987_654));
    let mut repeated = doc.clone();
    let mut again = repeated.features[3].clone();
    again.component = 0;
    repeated.features.push(again);
    assert_eq!(FeatureComponents::new(&repeated).component(&repeated, id), Some(987_654), "mapped");
    assert_eq!(shared.component(&repeated, id), Some(987_654), "searched");
    let empty = Document::new("empty");
    assert_eq!(FeatureComponents::new(&empty).component(&empty, id), None);
    assert_eq!(shared.component(&empty, id), None);
}

/// Timelines mapped by the keys of a pass where every feature reaches its key, built one set per
/// key (as each key did before), and by that whole pass now. Editing the first feature changes
/// every chain fingerprint after it, so no feature is taken from the last evaluation without a key.
fn counts(features: usize) -> (usize, usize) {
    let mut doc = Document::new("eval key components counts");
    boxes(&mut doc, 11, features, 6);
    let mut model = Model::new();
    model.evaluate(&doc);
    let mut edited = doc.clone();
    let first = &mut edited.features[0].kind;
    assert!(matches!(first, FeatureKind::Box { .. }), "the first feature is a box");
    if let FeatureKind::Box { height, .. } = first {
        *height = "5".into();
    }
    let pass = counted(|| model.evaluate(&edited)).feature_maps;
    let own: usize = (0..edited.features.len()).map(|i| key(&edited, &model, i, None).1).sum();
    (own, pass)
}

/// Before, the pass built each key's own set: its maps were at least the keys' own maps. Now the
/// keys read the pass's one set, mapped once for the whole walk.
#[test]
fn a_pass_maps_the_timeline_once_not_for_each_key() {
    let (own, pass) = counts(64);
    assert!(own >= 1, "no key of the cuts found a body's part through its feature");
    assert!(pass < own, "the pass mapped the timeline {pass} times, its keys alone {own} times on their own sets");
    assert!(pass <= 1, "the pass mapped the timeline {pass} times, more than once");
}

/// `cargo test -p solidcraft-doc --lib eval_key_components_bench -- --ignored --nocapture`
#[test]
#[ignore]
fn eval_key_components_bench() {
    println!("| Features | Timelines mapped before (at least) | Timelines mapped after | Reduction |");
    for features in [64, 256, 1024] {
        let (own, pass) = counts(features);
        println!("| {features} | {own} + {pass} | {pass} | {:.1}x |", (own + pass) as f64 / pass.max(1) as f64);
    }
}

/// The keys an adopted (or evaluated) model's cache holds: those of the whole models and of the
/// changes, sorted, and each feature's reached digest by feature id.
type CacheKeys = (Vec<u64>, Vec<u64>, Vec<(u64, u64)>);

fn cache_keys(model: &Model) -> CacheKeys {
    let cache = model.cache.lock().expect("the cache");
    let mut states: Vec<u64> = cache.states.map.keys().copied().collect();
    let mut changes: Vec<u64> = cache.changes.map.keys().copied().collect();
    states.sort_unstable();
    changes.sort_unstable();
    let mut reached: Vec<(u64, u64)> = model.component_keys.iter().map(|(&id, &k)| (id, k)).collect();
    reached.sort_unstable();
    (states, changes, reached)
}

/// A design of `features` boxes and cuts over six parts, evaluated, its saved model adopted:
/// the adopted model, the evaluated one, and the timelines the adoption mapped.
fn adopted(features: usize) -> (Model, Model, usize) {
    let mut doc = Document::new("adopt key components");
    boxes(&mut doc, 11, features, 6);
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
    let saved = model.saved(&doc).expect("the model is saved");
    let mut taken = None;
    let maps = counted(|| taken = Some(Model::adopt(&doc, &saved).expect("the saved model is adopted"))).feature_maps;
    (taken.expect("adopted"), model, maps)
}

/// Adopting a saved model stores each result under the key an evaluation gives it, reading the
/// pass's one map of the timeline: a key building its own set for each feature mapped the whole
/// timeline again for every feature that read a body.
#[test]
fn adopting_a_saved_model_maps_the_timeline_once_and_keeps_its_keys() {
    let (adopted, evaluated, maps) = adopted(96);
    let ((states, changes, reached), (evaluated_states, evaluated_changes, evaluated_reached)) = (cache_keys(&adopted), cache_keys(&evaluated));
    // An evaluation keeps more whole models than the adoption stores; each one stored is one of them.
    assert!(!states.is_empty() && states.iter().all(|k| evaluated_states.binary_search(k).is_ok()), "a whole model stored under another key");
    assert_eq!(changes, evaluated_changes, "the changes are stored under the keys an evaluation gives them");
    assert_eq!(reached, evaluated_reached);
    // One map for the adoption's own walk, one more when it evaluates a feature the file left out.
    assert!(maps <= 2, "the adoption mapped the timeline {maps} times");
}

/// `cargo test -p solidcraft-doc --lib adopt_cost_ -- --ignored --nocapture`
#[test]
#[ignore]
fn adopt_cost_maps() {
    for features in [256, 1024] {
        let mut doc = Document::new("adopt key components cost");
        boxes(&mut doc, 11, features, 6);
        let mut model = Model::new();
        model.evaluate(&doc);
        let saved = model.saved(&doc).expect("the model is saved");
        let start = std::time::Instant::now();
        let mut taken = None;
        let maps = counted(|| taken = Some(Model::adopt(&doc, &saved).expect("the saved model is adopted"))).feature_maps;
        let adopt_ms = start.elapsed().as_secs_f64() * 1e3;
        let (states, changes, _) = cache_keys(&taken.expect("adopted"));
        // What mapping the timeline that many times costs on its own.
        let id = doc.features.last().expect("a feature").id;
        let start = std::time::Instant::now();
        for _ in 0..maps {
            std::hint::black_box(FeatureComponents::new(&doc).component(&doc, id));
        }
        let map_ms = start.elapsed().as_secs_f64() * 1e3;
        let stored = states.len() + changes.len();
        println!("ADOPT_COST_MAPS features={features} feature_maps={maps} stored={stored} adopt_ms={adopt_ms:.2} map_ms={map_ms:.2}");
    }
}
