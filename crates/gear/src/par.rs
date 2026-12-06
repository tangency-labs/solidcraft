//! Independent pieces of work (the mesh checks' probes and surfaces), done one after another.
//!
//! solidcore's library code runs on the calling thread (it builds for wasm32, which has no
//! threads), so these run in order. They are kept as the seams a caller with threads can split
//! the work at: each job is independent of the others, and the results keep the inputs' order.

/// `f` of each of `0..n`, in order.
pub fn map<R>(n: usize, f: impl Fn(usize) -> R) -> Vec<R> {
    (0..n).map(f).collect()
}

/// `a()` and `b()`, in that order.
pub fn join<A, B>(a: impl FnOnce() -> A, b: impl FnOnce() -> B) -> (A, B) {
    let a = a();
    (a, b())
}
