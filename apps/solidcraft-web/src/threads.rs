//! The browser build's worker pool: web workers sharing this wasm's memory, which run the
//! kernel's parallel work (`solidcore_par::run`) as std threads run it on the desktop.
//!
//! Only the threaded build has it (`+atomics`, built with `-Z build-std`; the page loads that build
//! when it is cross-origin isolated, `threads/` in the site). `thread-worker.js` starts each
//! worker on this page's own wasm-bindgen script, compiled module and memory, and calls
//! [`solidcraft_thread_run`], which never returns: the worker waits for copies of the work to
//! run.
//!
//! The page's thread may never wait (a browser traps `memory.atomic.wait` there), so it hands a
//! call's copies to the workers and spins until they have finished, running none itself: the
//! work it would share takes locks, and a lock it found taken would make it wait. It takes no
//! lock at all while copies run: the call is published with atomics and the workers are woken
//! with `memory.atomic.notify`, which never waits. A worker's own calls (work inside work) run
//! their copies on that worker.
//!
//! A worker whose work traps (a panic: the browser build aborts) reports that copy as failed
//! from `thread-worker.js` ([`solidcraft_thread_failed`]) and stops; when none are left, the
//! page's thread runs what is left itself.
#![allow(unsafe_code)]

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use wasm_bindgen::JsCast as _;
use wasm_bindgen::prelude::wasm_bindgen;

/// Each worker's wasm stack: the page's own (`build.rs`, `-zstack-size`), as the kernel recurses
/// as deep on a worker.
pub(crate) const STACK: u32 = 8 << 20;
/// The most workers: the kernel shares a call over at most 8 threads, and each worker's stack
/// is taken from the wasm's memory.
const MOST: u32 = 8;
/// The most copies one call hands out (`CLAIM` holds them in 16 bits).
const MOST_COPIES: usize = 0xFFFF;

/// The call being run: its generation (bits 32..), its copies (16..32) and the next copy not yet
/// taken (0..16). A worker takes a copy by bumping it, which fails once the call is replaced.
static CLAIM: AtomicU64 = AtomicU64::new(0);
/// The call's `Job` (its address), set before `CLAIM` names the call.
static JOB: AtomicUsize = AtomicUsize::new(0);
/// Copies of the current call that have finished or failed.
static DONE: AtomicU32 = AtomicU32::new(0);
/// Bumped with each new call; the word idle workers wait on.
static WAKE: AtomicU32 = AtomicU32::new(0);
/// Workers waiting for or running copies.
static LIVE: AtomicU32 = AtomicU32::new(0);
/// A failed worker's copy, waiting to be counted (`solidcraft_thread_failed`), one flag a worker.
static HOLDING: [AtomicBool; MOST as usize] = [const { AtomicBool::new(false) }; MOST as usize];
/// How many copies each worker has run (`solidcraft_thread_stats`).
static RAN: [AtomicU32; MOST as usize] = [const { AtomicU32::new(0) }; MOST as usize];
/// Calls handed to the workers, and the microseconds the page's thread waited on them in all.
static CALLS: AtomicU32 = AtomicU32::new(0);
static WAITED_US: AtomicU64 = AtomicU64::new(0);

thread_local! {
    /// Whether this thread is one of the pool's workers.
    static ON_WORKER: Cell<bool> = const { Cell::new(false) };
}

/// One call's work and each copy's outcome, on the calling thread's stack while it waits.
struct Job<'a> {
    work: &'a (dyn Fn(usize) + Sync),
    finished: Vec<AtomicBool>,
}

struct Workers;

impl solidcore_par::Pool for Workers {
    fn threads(&self) -> usize {
        if ON_WORKER.with(Cell::get) { 1 } else { LIVE.load(Ordering::Acquire) as usize }
    }

    fn run(&self, copies: usize, work: &(dyn Fn(usize) + Sync)) -> Vec<bool> {
        if ON_WORKER.with(Cell::get) || copies > MOST_COPIES || LIVE.load(Ordering::Acquire) == 0 {
            return (0..copies)
                .map(|i| {
                    work(i);
                    true
                })
                .collect();
        }
        let clock = web_sys::window().and_then(|w| w.performance());
        let started = clock.as_ref().map(web_sys::Performance::now);
        let job = Job { work, finished: (0..copies).map(|_| AtomicBool::new(false)).collect() };
        let generation = (CLAIM.load(Ordering::Acquire) >> 32).wrapping_add(1) & 0xFFFF_FFFF;
        JOB.store(&raw const job as usize, Ordering::Release);
        DONE.store(0, Ordering::Release);
        CLAIM.store((generation << 32) | ((copies as u64) << 16), Ordering::Release);
        WAKE.fetch_add(1, Ordering::Release);
        // SAFETY: WAKE is a live, aligned u32 in this wasm's shared memory; notify never waits.
        unsafe { core::arch::wasm32::memory_atomic_notify(WAKE.as_ptr().cast::<i32>(), u32::MAX) };
        while (DONE.load(Ordering::Acquire) as usize) < copies {
            if LIVE.load(Ordering::Acquire) == 0 {
                // No worker is left (each failed): the copies not taken run here, one by one.
                while take_as(None).is_some() {}
            }
            core::hint::spin_loop();
        }
        // (every copy has finished: no worker reads `job` any more)
        JOB.store(0, Ordering::Release);
        if let (Some(clock), Some(started)) = (clock, started) {
            let waited = ((clock.now() - started) * 1000.0).max(0.0) as u64;
            WAITED_US.fetch_add(waited, Ordering::Relaxed);
        }
        CALLS.fetch_add(1, Ordering::Relaxed);
        job.finished.iter().map(|f| f.load(Ordering::Acquire)).collect()
    }
}

/// Take the current call's next copy and run it, as worker `index` (or the page's thread, for
/// `None`); the copy's number, or `None` when no copy is left to take.
fn take_as(index: Option<usize>) -> Option<usize> {
    loop {
        let claim = CLAIM.load(Ordering::Acquire);
        let (copies, next) = ((claim >> 16) & 0xFFFF, claim & 0xFFFF);
        if next >= copies {
            return None;
        }
        if CLAIM.compare_exchange_weak(claim, claim + 1, Ordering::AcqRel, Ordering::Acquire).is_err() {
            continue;
        }
        let copy = next as usize;
        // SAFETY: JOB was stored before CLAIM named this call, and the calling thread keeps the
        // `Job` alive until every copy it handed out is counted in DONE, this one included.
        let job = unsafe { &*(JOB.load(Ordering::Acquire) as *const Job<'static>) };
        if let Some(flag) = index.and_then(|i| HOLDING.get(i)) {
            flag.store(true, Ordering::Release);
        }
        (job.work)(copy);
        if let Some(finished) = job.finished.get(copy) {
            finished.store(true, Ordering::Release);
        }
        if let Some(flag) = index.and_then(|i| HOLDING.get(i)) {
            flag.store(false, Ordering::Release);
        }
        if let Some(ran) = index.and_then(|i| RAN.get(i)) {
            ran.fetch_add(1, Ordering::Relaxed);
        }
        DONE.fetch_add(1, Ordering::AcqRel);
        return Some(copy);
    }
}

/// A worker's life: run copies as calls hand them out, waiting between calls. Never returns.
#[wasm_bindgen]
pub fn solidcraft_thread_run(index: u32) {
    ON_WORKER.with(|w| w.set(true));
    LIVE.fetch_add(1, Ordering::AcqRel);
    let index = index as usize;
    loop {
        if take_as(Some(index)).is_some() {
            continue;
        }
        let seen = WAKE.load(Ordering::Acquire);
        // (a call published between the take above and this load is found here)
        if take_as(Some(index)).is_some() {
            continue;
        }
        // SAFETY: WAKE is a live, aligned u32 in this wasm's shared memory, and a worker may
        // wait (only the page's thread may not). Wakes when a call bumps WAKE past `seen`.
        unsafe { core::arch::wasm32::memory_atomic_wait32(WAKE.as_ptr().cast::<i32>(), seen as i32, -1) };
    }
}

/// How many copies each worker has run so far, one number a worker, then the calls handed to the
/// workers and the milliseconds the page's thread waited on them in all (for diagnostics and the
/// browser test: `window.wasmBindings.solidcraft_thread_stats()`).
#[wasm_bindgen]
pub fn solidcraft_thread_stats() -> Vec<u32> {
    let waited_ms = u32::try_from(WAITED_US.load(Ordering::Relaxed) / 1000).unwrap_or(u32::MAX);
    RAN.iter().map(|ran| ran.load(Ordering::Relaxed)).chain([CALLS.load(Ordering::Relaxed), waited_ms]).collect()
}

/// Worker `index` trapped and stops: its copy (if it ran one) counts as failed, and it no longer
/// counts as a worker. Called by `thread-worker.js`.
#[wasm_bindgen]
pub fn solidcraft_thread_failed(index: u32) {
    if HOLDING.get(index as usize).is_some_and(|flag| flag.swap(false, Ordering::AcqRel)) {
        DONE.fetch_add(1, Ordering::AcqRel);
    }
    LIVE.fetch_sub(1, Ordering::AcqRel);
}

/// Whether this wasm runs as one of the pool's workers (`thread-worker.js` marks its global
/// scope before it starts the wasm): its `main` then does nothing.
pub(crate) fn is_worker() -> bool {
    js_sys::Reflect::get(&js_sys::global(), &"solidcraftThread".into()).is_ok_and(|v| v.is_truthy())
}

/// How many workers to start: one fewer than the browser's cores (the page's thread spins while
/// they work), at most [`MOST`]; `?threads=N` asks for N (0: none).
fn wanted() -> u32 {
    let window = web_sys::window();
    let asked = window
        .as_ref()
        .and_then(|w| w.location().search().ok())
        .and_then(|q| q.trim_start_matches('?').split('&').find_map(|kv| kv.strip_prefix("threads=").and_then(|n| n.parse::<u32>().ok())));
    let cores = window.map_or(1.0, |w| w.navigator().hardware_concurrency());
    let cores = if cores.is_finite() && cores >= 1.0 { cores as u32 } else { 1 };
    asked.unwrap_or(cores.saturating_sub(1)).min(MOST)
}

/// Start the workers and install them as `solidcore_par`'s pool. Without at least two (a
/// two-core device, `?threads=1`), or where a worker cannot start, the work runs on the page's
/// thread as in the build without threads; nothing here fails the app.
pub(crate) fn start() {
    let n = wanted();
    if n < 2 {
        log::info!("web workers: none ({n} wanted)");
        return;
    }
    // (a build linked without a shared memory would start workers that share nothing)
    let shared = js_sys::Reflect::get(&wasm_bindgen::memory(), &"buffer".into()).is_ok_and(|b| b.is_instance_of::<js_sys::SharedArrayBuffer>());
    if !shared {
        log::warn!("web workers: this build's memory is not shared; running on one thread");
        return;
    }
    let Some(glue) = crate::form_check_worker::page_glue() else {
        log::warn!("web workers: the app's script isn't named on this page; running on one thread");
        return;
    };
    let mut started = 0;
    for index in 0..n {
        if start_worker(&glue, index).is_ok() {
            started += 1;
        }
    }
    if started > 0 {
        solidcore_par::install(&Workers);
    }
    log::info!("web workers: {started} of {n} started");
}

fn start_worker(glue: &str, index: u32) -> Result<(), wasm_bindgen::JsValue> {
    let options = web_sys::WorkerOptions::new();
    options.set_type(web_sys::WorkerType::Module);
    options.set_name(&format!("solidcraft-thread-{index}"));
    let worker = web_sys::Worker::new_with_options("thread-worker.js", &options)?;
    let start = js_sys::Object::new();
    js_sys::Reflect::set(&start, &"glue".into(), &glue.into())?;
    js_sys::Reflect::set(&start, &"module".into(), &wasm_bindgen::module())?;
    js_sys::Reflect::set(&start, &"memory".into(), &wasm_bindgen::memory())?;
    js_sys::Reflect::set(&start, &"index".into(), &index.into())?;
    js_sys::Reflect::set(&start, &"stack".into(), &STACK.into())?;
    worker.post_message(&start)
}
