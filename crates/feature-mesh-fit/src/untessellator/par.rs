//! A little data parallelism, with results in the order a serial loop would give them, so that no pool and no
//! number of threads ever changes an answer.
//!
//! With the `parallel` feature (the default) the work runs on rayon, in whatever pool the caller runs it in:
//! `pool.install(|| auto_paint(..))` paints on that pool, else on rayon's global one (RAYON_NUM_THREADS, or every
//! core). The library builds no pool and reads no setting: choosing them is the application's. A pool of one thread,
//! or a platform that can start none (WebAssembly without threads), runs it all on the calling thread. Without the
//! feature everything runs on the calling thread, and the crate depends on nothing.

/// `(0..n).map(f)`, spread over the current pool's threads; results in index order.
#[cfg(feature = "parallel")]
pub(crate) fn par_map<T: Send>(n: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    use rayon::prelude::*;
    if n <= 1 || rayon::current_num_threads() <= 1 {
        return (0..n).map(f).collect();
    }
    (0..n).into_par_iter().map(&f).collect()
}

/// `(0..n).map(f)` (built without the `parallel` feature: on the calling thread).
#[cfg(not(feature = "parallel"))]
pub(crate) fn par_map<T: Send>(n: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    (0..n).map(f).collect()
}
