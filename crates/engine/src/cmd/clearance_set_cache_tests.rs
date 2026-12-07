//! The triangle sets `inspect.clearance` keeps between calls ([`SetCache`], #28214): a body that
//! stays put while another moves, step after step as in a sweep, is indexed once, and every reply
//! is the one the code before (each set built anew at each call) gives, bit for bit.

use std::sync::{Arc, Mutex};

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_geom::Mesh;
use solidcraft_geom::mesh_distance::TriangleSet;

use super::{MAX_CLEARANCE, PairCache, SetCache};
use crate::Session;

/// The code before #28214, the reference: each body of a chunk without a shape had its set built
/// anew from its shared mesh and placement (`clearance.rs`, the chunk's missing shapes).
fn old_set(m: &Mesh, mat: Option<&solidcraft_doc::Mat>) -> TriangleSet {
    TriangleSet::try_from_indexed(&m.positions, &m.triangles, &m.tri_face, mat).unwrap()
}

/// Every field of a set, its hierarchy's included, written out: two sets print the same when
/// they hold the same values (an `f64` prints the shortest text that reads back to its bits).
fn fields(set: &TriangleSet) -> String {
    format!("{set:?}")
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn occurrence(s: &Session, name: &str) -> u64 {
    s.doc.occurrence_of(s.doc.find_component(name).unwrap()).unwrap().id
}

/// A component holding one box `body` of sides `size`, its corner at `corner`.
fn block(s: &mut Session, component: &str, body: &str, size: f64, corner: [f64; 3]) {
    run(s, "component.activate", json!({"component": 0}));
    run(s, "component.create", json!({"name": component}));
    run(s, "solid.box", json!({"length": size, "width": size, "height": size, "corner": corner, "body_name": body}));
}

/// Fixed-seed numbers in [0, 1).
struct Lcg(u64);

impl Lcg {
    fn unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// A moving 10 mm cube `M` and `fixed` cubes of random sizes along its path, some of which it
/// passes through.
fn scene(seed: u64, fixed: usize) -> (Session, Vec<String>) {
    let mut rng = Lcg(seed);
    let mut s = Session::default();
    block(&mut s, "Moving", "M", 10.0, [0.0, 0.0, 0.0]);
    let mut names = Vec::new();
    for k in 0..fixed {
        let size = 4.0 + 8.0 * rng.unit();
        let corner = [-120.0 + 240.0 * rng.unit(), -6.0 + 12.0 * rng.unit(), -6.0 + 12.0 * rng.unit()];
        let name = format!("F{k}");
        block(&mut s, &format!("Fixed{k}"), &name, size, corner);
        names.push(name);
    }
    (s, names)
}

/// A copy of `s` with `Moving` slid by `x` along X, its clearance pairs kept in `cache`, as a
/// sweep poses its copies.
fn at(s: &Session, x: f64, cache: &Arc<Mutex<PairCache>>) -> Session {
    let mut t = s.scratch();
    t.clearance_cache = cache.clone();
    let moving = occurrence(&t, "Moving");
    run(&mut t, "occurrence.move", json!({"occurrence": moving, "translate": [x, 0, 0], "space": "world", "move_grounded": true}));
    t
}

/// `inspect.clearance` of `M` against each fixed body, as a sweep step asks it, without the
/// times, written out (`-0.0` and `0.0` differ).
fn step(t: &mut Session, fixed: &[String]) -> String {
    let pairs: Vec<Value> = fixed.iter().map(|f| json!(["M", f])).collect();
    let mut reply = super::clearance(t, &json!({"pairs": pairs, "clearance": MAX_CLEARANCE})).unwrap();
    if let Some(o) = reply.as_object_mut() {
        o.remove("ms");
        o.remove("elapsed_ms");
    }
    reply.to_string()
}

/// What a sweep of `steps` positions comes to with the sets kept between its calls and with
/// every set built anew at each call (the code before), and the sets each built.
struct Sweep {
    kept: Vec<String>,
    anew: Vec<String>,
    built_kept: usize,
    reused_kept: usize,
    built_anew: usize,
    cache: Arc<Mutex<PairCache>>,
}

fn sweep(s: &Session, fixed: &[String], steps: usize) -> Sweep {
    let kept_cache: Arc<Mutex<PairCache>> = Arc::default();
    let anew_cache: Arc<Mutex<PairCache>> = Arc::default();
    let (mut kept, mut anew, mut built_anew) = (Vec::new(), Vec::new(), 0);
    for k in 0..steps {
        // Never 0: each position is a move.
        let x = -97.5 + 25.0 * k as f64;
        kept.push(step(&mut at(s, x, &kept_cache), fixed));
        anew_cache.lock().unwrap().1 = SetCache::default();
        anew.push(step(&mut at(s, x, &anew_cache), fixed));
        built_anew += anew_cache.lock().unwrap().1.built;
    }
    let (built_kept, reused_kept) = {
        let c = kept_cache.lock().unwrap();
        (c.1.built, c.1.reused)
    };
    Sweep { kept, anew, built_kept, reused_kept, built_anew, cache: kept_cache }
}

/// Fixed-seed scenes: the replies are those of the code before at every position, and the fixed
/// bodies are indexed once instead of at every position.
#[test]
fn a_sweep_indexes_the_fixed_bodies_once_with_the_same_replies() {
    for seed in [1, 7, 42] {
        let fixed = 3;
        let steps = 6;
        let (s, names) = scene(seed, fixed);
        let r = sweep(&s, &names, steps);
        for (k, (kept, anew)) in r.kept.iter().zip(&r.anew).enumerate() {
            assert_eq!(kept, anew, "seed {seed}, position {k}");
        }
        // Before: every body at every position. Now: the moving body at each, the fixed ones once.
        assert_eq!(r.built_anew, steps * (fixed + 1), "seed {seed}");
        assert_eq!(r.built_kept, steps + fixed, "seed {seed}");
        assert_eq!(r.reused_kept, fixed * (steps - 1), "seed {seed}");
        assert!(r.built_anew >= 2 * r.built_kept, "seed {seed}: {} builds before, {} now", r.built_anew, r.built_kept);
    }
}

/// Each set kept is, field for field, the set the code before builds from its mesh and placement.
#[test]
fn every_kept_set_is_the_set_a_new_build_makes() {
    let (s, names) = scene(3, 3);
    let r = sweep(&s, &names, 4);
    let cache = r.cache.lock().unwrap();
    let mut checked = 0;
    for ((_, bits), (held, set)) in &cache.1.sets {
        let Some(mesh) = held.upgrade() else { continue };
        let mat = bits.map(|m| m.map(|column| column.map(f64::from_bits)));
        assert_eq!(fields(set), fields(&old_set(&mesh, mat.as_ref())));
        checked += 1;
    }
    assert!(checked >= names.len(), "{checked} sets checked");
}

/// One triangle, as a body's shared mesh.
fn triangle(z: f64) -> Arc<Mesh> {
    Arc::new(Mesh {
        positions: vec![Vec3::new(0.0, 0.0, z), Vec3::new(1.0, 0.0, z), Vec3::new(0.0, 1.0, z)],
        triangles: vec![[0, 1, 2]],
        tri_face: vec![0],
        ..Mesh::default()
    })
}

/// A placement moving by `(x, 0, 0)`.
fn moved(x: f64) -> solidcraft_doc::Mat {
    let mut m = solidcraft_doc::IDENTITY;
    m[3][0] = x;
    m
}

fn keep_one(cache: &mut SetCache, mesh: &Arc<Mesh>, mat: Option<&solidcraft_doc::Mat>, budget: usize) {
    cache.keep([(mesh, mat, Arc::new(old_set(mesh, mat)))], budget);
}

/// Placements are told apart by their bits: no placement and the identity, `0.0` and `-0.0`, are
/// different keys, and a NaN placement finds its own set again. Each set is its own build's.
#[test]
fn placements_are_told_apart_by_their_bits() {
    let mesh = triangle(0.0);
    let placements = [None, Some(solidcraft_doc::IDENTITY), Some(moved(0.0)), Some(moved(-0.0)), Some(moved(f64::NAN)), Some(moved(1e300))];
    let mut cache = SetCache::default();
    // Only the unmoved one kept: the others are not found.
    keep_one(&mut cache, &mesh, None, usize::MAX);
    for p in placements.iter().skip(1) {
        assert!(cache.get(&mesh, p.as_ref()).is_none(), "{p:?}");
    }
    for p in &placements {
        keep_one(&mut cache, &mesh, p.as_ref(), usize::MAX);
    }
    // Identity and `moved(0.0)` are the same bits: one entry.
    assert_eq!(cache.sets.len(), placements.len() - 1);
    for p in &placements {
        let set = cache.get(&mesh, p.as_ref()).unwrap();
        assert_eq!(fields(&set), fields(&old_set(&mesh, p.as_ref())), "{p:?}");
    }
    // A NaN placement leaves no finite triangle: an empty set, as built.
    assert!(cache.get(&mesh, Some(&moved(f64::NAN))).unwrap().is_empty());
}

/// An empty mesh's set is kept and found as built.
#[test]
fn an_empty_mesh_has_its_set_kept_as_built() {
    let mesh = Arc::new(Mesh::default());
    let mut cache = SetCache::default();
    keep_one(&mut cache, &mesh, None, usize::MAX);
    let set = cache.get(&mesh, None).unwrap();
    assert!(set.is_empty());
    assert_eq!(fields(&set), fields(&old_set(&mesh, None)));
}

/// Another mesh is never taken for one that is gone, even with the same points; the set of a
/// mesh that is gone is dropped at the next keep.
#[test]
fn a_mesh_that_is_gone_is_never_matched() {
    let mut cache = SetCache::default();
    let first = triangle(0.0);
    keep_one(&mut cache, &first, None, usize::MAX);
    drop(first);
    let second = triangle(0.0);
    assert!(cache.get(&second, None).is_none());
    keep_one(&mut cache, &second, None, usize::MAX);
    assert_eq!(cache.sets.len(), 1);
    assert!(cache.get(&second, None).is_some());
}

/// It holds no more than its budget: it starts over when full, and a set larger than the budget
/// is not kept.
#[test]
fn the_cache_stays_within_its_budget() {
    let (a, b) = (triangle(0.0), triangle(1.0));
    let one = old_set(&a, None).estimated_bytes();
    let mut cache = SetCache::default();
    keep_one(&mut cache, &a, None, one);
    keep_one(&mut cache, &b, None, one);
    assert_eq!(cache.sets.len(), 1);
    assert!(cache.bytes <= one);
    assert!(cache.get(&b, None).is_some());
    assert!(cache.get(&a, None).is_none());
    let mut small = SetCache::default();
    keep_one(&mut small, &a, None, one - 1);
    assert!(small.sets.is_empty());
    assert_eq!(small.bytes, 0);
    // A set kept again under the same key is counted once.
    let mut again = SetCache::default();
    keep_one(&mut again, &a, None, usize::MAX);
    keep_one(&mut again, &a, None, usize::MAX);
    assert_eq!((again.sets.len(), again.bytes), (1, one));
}

/// `timeline.compute_all` forgets the sets with the pairs.
#[test]
fn clearing_the_pairs_forgets_the_sets() {
    let mesh = triangle(0.0);
    let mut cache = PairCache::default();
    keep_one(&mut cache.1, &mesh, None, usize::MAX);
    cache.clear();
    assert!(cache.1.sets.is_empty());
    assert_eq!(cache.1.bytes, 0);
}

/// Sets built over a sweep, before and after (`cargo test -p solidcraft-engine --lib
/// cmd::clearance::set_cache_tests -- --ignored --nocapture`).
#[test]
#[ignore]
fn bench_sets_built_over_a_sweep() {
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    for (fixed, steps) in [(4, 10), (8, 20)] {
        let (s, names) = scene(11, fixed);
        let r = sweep(&s, &names, steps);
        assert_eq!(r.kept, r.anew);
        let speedup = r.built_anew as f64 / r.built_kept.max(1) as f64;
        println!("| 1 moving, {fixed} fixed, {steps} positions: sets built | {} | {} | {speedup:.1}x |", r.built_anew, r.built_kept);
    }
}
