//! Ordered parallel map over independent items (on the desktop a Rayon pool; the browser build
//! its worker pool through `solidcore_par`, or the calling thread without one).
//! Each item runs under [`guard`], so a panic in one item is that item's error and never reaches
//! the pool.

use crate::{Result, TessError};

/// The stack of a thread that plans faces: the kernel's evaluator and its projections recurse,
/// and the kernel asks for 8 MiB, a native main thread's stack, where Rust starts other threads
/// with 2 MiB.
#[cfg(not(target_arch = "wasm32"))]
const STACK: usize = 8 << 20;

thread_local! {
    /// How many [`guard`]s the current thread is inside.
    static GUARDED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Whether the current thread runs inside the mesher's [`guard`]: a panic there is caught and
/// becomes that item's error, so a panic hook may treat it as handled.
#[must_use]
pub fn guarded() -> bool {
    GUARDED.with(std::cell::Cell::get) > 0
}

struct Depth;
impl Drop for Depth {
    #[inline(never)]
    fn drop(&mut self) {
        GUARDED.with(|g| g.set(g.get().saturating_sub(1)));
    }
}

#[inline(never)]
fn guard_enter() -> Depth {
    GUARDED.with(|g| g.set(g.get() + 1));
    Depth
}

#[cfg(not(any(target_arch = "wasm32", panic = "abort")))]
#[cold]
#[inline(never)]
fn guard_panic(what: &str, p: &(dyn std::any::Any + Send)) -> TessError {
    let msg = p
        .downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| p.downcast_ref::<String>().cloned())
        .unwrap_or_default();
    TessError::Internal(format!("{what}: {msg}"))
}

/// `f`, with a panic in it caught and returned as [`TessError::Internal`] naming `what`.
pub(crate) fn guard<T>(what: &str, f: impl FnOnce() -> Result<T>) -> Result<T> {
    let depth = guard_enter();
    #[cfg(any(target_arch = "wasm32", panic = "abort"))]
    {
        let _ = what;
        let r = f();
        drop(depth);
        r
    }
    #[cfg(not(any(target_arch = "wasm32", panic = "abort")))]
    {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
        drop(depth);
        match r {
            Ok(r) => r,
            Err(p) => Err(guard_panic(what, &*p)),
        }
    }
}

/// The mesher's worker pool, its threads with [`STACK`]; `None` when it cannot start (the work
/// then runs on the calling thread).
#[cfg(not(target_arch = "wasm32"))]
fn pool() -> Option<&'static rayon::ThreadPool> {
    static POOL: std::sync::OnceLock<Option<rayon::ThreadPool>> = std::sync::OnceLock::new();
    POOL.get_or_init(|| {
        rayon::ThreadPoolBuilder::new()
            .thread_name(|i| format!("solidcore-tess-{i}"))
            .stack_size(STACK)
            .build()
            .ok()
    })
    .as_ref()
}

/// `f` over `items`, results in item order: on a pool when `parallel`, else on the calling
/// thread. Called on a worker of a pool (the caller's own), that pool's threads, as many as it
/// has; otherwise the mesher's pool. Waking workers costs tens of microseconds, so callers ask
/// for it only when the items carry more work than that.
pub(crate) fn map<T: Sync, R: Send>(
    what: &'static str,
    items: &[T],
    parallel: bool,
    f: impl Fn(&T) -> Result<R> + Sync,
) -> Vec<Result<R>> {
    let one = |item: &T| guard(what, || f(item));
    // The browser build: over its worker pool where it has one (solidcore_par), else here.
    #[cfg(target_arch = "wasm32")]
    if parallel && items.len() > 1 && solidcore_par::threads() > 1 {
        return solidcore_par::map(what, items, usize::MAX, &one)
            .into_iter()
            .map(|r| {
                r.unwrap_or_else(|| Err(TessError::Internal(format!("{what}: a worker failed"))))
            })
            .collect();
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        use rayon::prelude::*;
        if parallel && items.len() > 1 {
            if rayon::current_thread_index().is_some() {
                if rayon::current_num_threads() > 1 {
                    return items.par_iter().map(one).collect();
                }
            } else if let Some(pool) = pool()
                && pool.current_num_threads() > 1
            {
                return pool.install(|| items.par_iter().map(one).collect());
            }
        }
    }
    items.iter().map(one).collect()
}

/// Items from which [`runs`] shares one job's work out: a surface evaluation takes a good part of
/// a microsecond, so this many keep a thread busy for milliseconds, and waking the pool costs
/// tens of microseconds.
pub(crate) const SHARED: usize = 4096;

/// Items a thread takes at a time in [`runs`].
const RUN: usize = 1024;

/// `f` over the items `0..n` in runs of neighbours, the results in item order: on the pool where
/// there are at least [`SHARED`] of them, else as one run on the calling thread. For the many
/// small, independent questions of one big job (a face with a hundred thousand triangles), which
/// would otherwise keep one thread busy while the others have nothing left to do. A run that
/// panics on a worker is worked out again here, so the panic is the caller's own, as it would be
/// without the pool.
pub(crate) fn runs<R: Send>(
    what: &'static str,
    n: usize,
    f: impl Fn(std::ops::Range<usize>) -> R + Sync,
) -> Vec<R> {
    if n < SHARED {
        return vec![f(0..n)];
    }
    let mut parts = Vec::new();
    let mut from = 0usize;
    while from < n {
        let to = from.saturating_add(RUN).min(n);
        parts.push(from..to);
        from = to;
    }
    let done = map(what, &parts, true, |part| Ok(f(part.clone())));
    parts
        .iter()
        .zip(done)
        .map(|(part, r)| r.unwrap_or_else(|_| f(part.clone())))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The runs cover every item once and come back in order, below the shared count, at it and
    /// past a whole number of runs.
    #[test]
    fn runs_cover_every_item_once_in_order() {
        for n in [0, 1, SHARED - 1, SHARED, SHARED + 1, 5 * RUN + 7] {
            let seen: Vec<usize> = runs("test", n, Iterator::collect::<Vec<_>>).concat();
            assert_eq!(seen, (0..n).collect::<Vec<_>>(), "{n} items");
        }
    }

    #[test]
    fn keeps_order_and_errors() {
        let items: Vec<u32> = (0..1000).collect();
        let out = map("test", &items, true, |x| {
            if *x == 500 {
                Err(TessError::Invalid("five hundred".into()))
            } else {
                Ok(x * 2)
            }
        });
        assert_eq!(out.len(), 1000);
        for (i, r) in out.iter().enumerate() {
            match r {
                Ok(v) => assert_eq!(*v, 2 * u32::try_from(i).unwrap()),
                Err(_) => assert_eq!(i, 500),
            }
        }
    }

    #[test]
    fn a_panicking_item_is_that_items_error() {
        let out = map("test", &[1u32, 2, 3], true, |x| {
            assert!(*x != 2, "two");
            Ok(*x)
        });
        assert!(matches!(&out[1], Err(TessError::Internal(m)) if m.contains("two")));
        assert_eq!(out[0].as_ref().ok(), Some(&1));
        assert!(!guarded());
    }
}
