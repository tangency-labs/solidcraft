//! Atomic command tests: the engine's transaction contract, checked on random designs.
//!
//! The contract (crates/engine/src/lib.rs, `Session::execute`):
//! 1. A command that returns an error leaves the design exactly as it was.
//! 2. Undo back to the start gives the empty design. Redo back to the end gives the final design.
//! 3. The same commands give the same design every time (no hidden state between runs).
//!
//! The designs come from the engine's own fuzzer (`fuzz::run`), so these tests cover every
//! command it can generate: sketches, extrudes, revolves, holes, patterns, fillets, shells.
//!
//! Seeds: `ATOMIC_SEEDS` (default 0..4). Pull requests skip this file (.config/nextest.toml); pushes
//! to main run it, and the nightly `property-tests` job uses more seeds. A long local run:
//! `ATOMIC_SEEDS=0..100`.

use solidcraft_doc::Document;
use solidcraft_engine::{Session, fuzz};

// Sessions with every command family installed: `crate::session()` and the like.
include!("support/session.rs");

fn seeds() -> std::ops::Range<u64> {
    let s = std::env::var("ATOMIC_SEEDS").unwrap_or_else(|_| "0..4".into());
    let (a, b) = s.split_once("..").expect("ATOMIC_SEEDS looks like 0..4");
    a.parse().unwrap()..b.parse().unwrap()
}

/// The commands a seed's design runs, flattened (memoized per process so running all three tests
/// in one binary computes each seed's fuzzed script once).
fn commands(seed: u64) -> std::sync::Arc<Vec<(String, serde_json::Value)>> {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, OnceLock};

    static CACHE: OnceLock<Mutex<HashMap<u64, Arc<Vec<(String, serde_json::Value)>>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(cmds) = cache.lock().unwrap().get(&seed).cloned() {
        return cmds;
    }
    // The fuzzer makes its own sessions: the command families go in first.
    solidcraft_engine_app::install();
    let cmds: Arc<Vec<_>> = Arc::new(fuzz::run(seed, 8).steps.into_iter().flat_map(|s| s.commands).collect());
    cache.lock().unwrap().entry(seed).or_insert_with(|| Arc::clone(&cmds));
    cmds
}

/// Run the commands. For each failed command, check the design did not change.
/// Returns the session and a list of contract breaks.
fn replay(seed: u64, cmds: &[(String, serde_json::Value)]) -> (Session, Vec<String>) {
    let mut s = crate::session();
    let mut broken = Vec::new();
    for (i, (id, p)) in cmds.iter().enumerate() {
        let before: Document = (*s.doc).clone();
        if let Err(e) = s.execute(id, p)
            && *s.doc != before
        {
            broken.push(format!("seed {seed} cmd {i} `{id}` failed ({e}) but changed the design"));
        }
    }
    (s, broken)
}

/// Replay `cmds` on a fresh session without per-command `Document` snapshots when the caller
/// only inspects the resulting session.
fn replay_session(cmds: &[(String, serde_json::Value)]) -> Session {
    let mut s = crate::session();
    for (id, p) in cmds {
        let _ = s.execute(id, p);
    }
    s
}

/// Run `f` across `items` on up to `available_parallelism()` worker threads, returning results in
/// input order.
fn run_parallel<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    use std::sync::atomic::{AtomicUsize, Ordering};

    if items.is_empty() {
        return Vec::new();
    }
    solidcraft_engine_app::install();
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(items.len());
    if workers <= 1 {
        return items.iter().map(f).collect();
    }
    let next = AtomicUsize::new(0);
    let mut results: Vec<Option<R>> = (0..items.len()).map(|_| None).collect();
    let slots = std::sync::Mutex::new(&mut results);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|i| {
                let next = &next;
                let f = &f;
                let slots = &slots;
                std::thread::Builder::new()
                    .name(format!("atomic-cmd-{i}"))
                    .stack_size(16 << 20)
                    .spawn_scoped(scope, move || {
                        loop {
                            let idx = next.fetch_add(1, Ordering::Relaxed);
                            let Some(item) = items.get(idx) else { break };
                            let value = f(item);
                            slots.lock().unwrap()[idx] = Some(value);
                        }
                    })
                    .unwrap()
            })
            .collect();
        for handle in handles {
            if let Err(panic) = handle.join() {
                std::panic::resume_unwind(panic);
            }
        }
    });
    results.into_iter().map(Option::unwrap).collect()
}

#[test]
fn failed_commands_leave_the_design_unchanged() {
    let seed_list: Vec<u64> = seeds().collect();
    let broken: Vec<String> = run_parallel(&seed_list, |&seed| replay(seed, &commands(seed)).1).into_iter().flatten().collect();
    assert!(broken.is_empty(), "{} contract breaks:\n{}", broken.len(), broken.join("\n"));
}

#[test]
fn undo_all_then_redo_all_round_trips() {
    let empty = (*crate::session().doc).clone();
    let seed_list: Vec<u64> = seeds().collect();
    let broken: Vec<String> = run_parallel(&seed_list, |&seed| {
        let mut broken = Vec::new();
        let mut s = replay_session(&commands(seed));
        let end: Document = (*s.doc).clone();
        let mut n = 0;
        while s.execute("edit.undo", &serde_json::Value::Null).is_ok() {
            n += 1;
            assert!(n < 10_000, "seed {seed}: undo never runs out");
        }
        if *s.doc != empty {
            broken.push(format!("seed {seed}: after {n} undos the design is not the empty design"));
        }
        for _ in 0..n {
            if let Err(e) = s.execute("edit.redo", &serde_json::Value::Null) {
                broken.push(format!("seed {seed}: redo failed: {e}"));
                break;
            }
        }
        if *s.doc != end {
            broken.push(format!("seed {seed}: after {n} redos the design is not the design before undo"));
        }
        broken
    })
    .into_iter()
    .flatten()
    .collect();
    assert!(broken.is_empty(), "{} contract breaks:\n{}", broken.len(), broken.join("\n"));
}

#[test]
fn same_commands_same_design() {
    let seed_list: Vec<u64> = seeds().collect();
    let broken: Vec<String> = run_parallel(&seed_list, |&seed| {
        let cmds = commands(seed);
        let (a, b) = std::thread::scope(|scope| {
            let b_handle = std::thread::Builder::new()
                .name(format!("atomic-replay-{seed}"))
                .stack_size(16 << 20)
                .spawn_scoped(scope, || {
                    let s = replay_session(&cmds);
                    ((*s.doc).clone(), volume(&s))
                })
                .unwrap();
            let sa = replay_session(&cmds);
            let a = ((*sa.doc).clone(), volume(&sa));
            let b = match b_handle.join() {
                Ok(val) => val,
                Err(panic) => std::panic::resume_unwind(panic),
            };
            (a, b)
        });
        let mut broken = Vec::new();
        if a.0 != b.0 {
            broken.push(format!("seed {seed}: two runs of the same commands gave different designs"));
        }
        if a.1.to_bits() != b.1.to_bits() {
            broken.push(format!("seed {seed}: two runs gave volumes {} and {}", a.1, b.1));
        }
        broken
    })
    .into_iter()
    .flatten()
    .collect();
    assert!(broken.is_empty(), "{} contract breaks:\n{}", broken.len(), broken.join("\n"));
}

fn volume(s: &Session) -> f64 {
    s.model.state().bodies.iter().filter_map(|b| solidcraft_kernel::measure(&b.body).ok()).map(|m| m.volume).sum()
}
