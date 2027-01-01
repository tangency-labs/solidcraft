use serde_json::json;
use solidcraft_ui_egui::scenario::Harness;

use std::sync::atomic::{AtomicUsize, Ordering};

static ACTIVE_EXTRA_WORKERS: AtomicUsize = AtomicUsize::new(0);

struct ExtraWorkersGuard(usize);

impl Drop for ExtraWorkersGuard {
    fn drop(&mut self) {
        if self.0 > 0 {
            ACTIVE_EXTRA_WORKERS.fetch_sub(self.0, Ordering::AcqRel);
        }
    }
}

fn acquire_extra_workers(want_extra: usize, cap: usize) -> ExtraWorkersGuard {
    if want_extra == 0 {
        return ExtraWorkersGuard(0);
    }
    let budget = std::env::var("RUST_TEST_THREADS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|&n| n > 0)
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, usize::from))
        .clamp(1, cap);
    let max_extra_total = budget.saturating_sub(1);
    let want = want_extra.min(max_extra_total);
    let mut granted = 0usize;
    if want > 0 {
        let _ = ACTIVE_EXTRA_WORKERS.try_update(Ordering::AcqRel, Ordering::Acquire, |cur| {
            let avail = max_extra_total.saturating_sub(cur);
            let take = want.min(avail);
            granted = take;
            Some(cur + take)
        });
    }
    ExtraWorkersGuard(granted)
}

/// Run up to `max_workers` worker closures (including the caller thread), honoring
/// `RUST_TEST_THREADS` and sharing extra worker slots across concurrent tests in this binary.
#[allow(dead_code)]
pub fn run_workers<T: Send, F: Fn() -> T + Sync>(max_workers: usize, f: F) -> Vec<T> {
    if max_workers == 0 {
        return Vec::new();
    }
    let guard = acquire_extra_workers(max_workers.saturating_sub(1), 8);
    if guard.0 == 0 {
        return vec![f()];
    }
    let mut results = Vec::with_capacity(guard.0 + 1);
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(guard.0);
        for _ in 0..guard.0 {
            handles.push(std::thread::Builder::new().stack_size(8 * 1024 * 1024).spawn_scoped(scope, &f).unwrap());
        }
        results.push(f());
        for handle in handles {
            match handle.join() {
                Ok(value) => results.push(value),
                Err(panic) => std::panic::resume_unwind(panic),
            }
        }
    });
    results
}

/// Run independent test cases in parallel with bounded worker threads (8 MiB stack each),
/// honoring `RUST_TEST_THREADS`.
#[allow(dead_code)]
pub fn run_parallel<T: Sync, F: Fn(&T) + Sync>(items: &[T], f: F) {
    if items.len() <= 1 {
        for item in items {
            f(item);
        }
        return;
    }
    let next = AtomicUsize::new(0);
    run_workers(items.len(), || {
        loop {
            let idx = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(idx) else { break };
            f(item);
        }
    });
}

/// Run two independent tasks concurrently when the test thread budget allows, or inline when
/// constrained (e.g. `RUST_TEST_THREADS=1`).
#[allow(dead_code)]
pub fn run_pair<A: Send, B>(a: impl FnOnce() -> A + Send, b: impl FnOnce() -> B) -> (A, B) {
    let guard = acquire_extra_workers(1, 8);
    if guard.0 == 0 {
        return (a(), b());
    }
    std::thread::scope(|scope| {
        let handle = std::thread::Builder::new().stack_size(8 * 1024 * 1024).spawn_scoped(scope, a).unwrap();
        let b_res = b();
        let a_res = match handle.join() {
            Ok(v) => v,
            Err(panic) => std::panic::resume_unwind(panic),
        };
        (a_res, b_res)
    })
}

/// Identical tool-first line fixtures, retaining optional connect and scenario frame timing.
pub fn sketch_lines(points: &[[[i32; 2]; 2]], connect: Option<bool>) -> Harness {
    let mut h = Harness::new();
    let mut steps = vec![json!({"call":"engine.execute","params":{"command":"sketch.create","params":{"plane":"XY"}}})];
    for points in points {
        let mut params = json!({"points":points,"infer":false});
        if let Some(connect) = connect {
            params["connect"] = json!(connect);
        }
        steps.push(json!({"call":"engine.execute","params":{"command":"sketch.line","params":params}}));
    }
    steps.push(json!({"call":"ui.view","params":{"view":"top"}}));
    h.run(&json!(steps)).unwrap();
    h
}
