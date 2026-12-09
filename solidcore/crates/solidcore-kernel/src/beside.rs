//! Work items worked out on worker threads beside each other (not upstream).
//!
//! A query that does the same work for each of many entities (a face's tight box, a trim
//! piece's integral) can work the items out on worker threads and then take their answers
//! one after another, in item order, as it would have worked them out itself. Each worker
//! has a kernel of its own ([`Kernel::metadata_view`]: the caller's tolerances, options,
//! cancel token and shared memos), and each item's work is counted apart
//! ([`Kernel::work_counters`]), so the caller adds to its own counts the work of exactly
//! the items it takes ([`crate::kernel::WorkCounters::add_all_of`]).

use crate::kernel::{Kernel, WorkCounters};

/// The most worker threads [`work_beside`] starts.
const MOST_WORKERS: usize = 8;

/// A worker's stack, as the kernel's other workers take (`blend_setback`'s).
const WORKER_STACK: usize = 16 << 20;

#[cfg(not(target_arch = "wasm32"))]
std::thread_local! {
    /// Whether this thread is one of [`work_beside`]'s workers.
    static A_WORKER: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
}

/// `work(kernel, i)` for every `i` in `0..n`, on worker threads beside each other: each
/// item's answer with the work it counted, in item order. A worker takes the next item not
/// yet taken until none is left, on a kernel of its own made from `k`
/// ([`Kernel::metadata_view`]) whose counts start empty for each item.
///
/// `None` where the items are not worked out beside each other, and the caller works them
/// out itself: in the browser build; for fewer than 2 workers (one item, or one core); for
/// a cancel token whose polls are counted or observed
/// ([`crate::kernel::CancelToken::counts_polls`]: polls on several threads would count in
/// another order); on a worker of another call (its items already beside each other: a
/// face's trim pieces within the faces); or a worker that does not start or panics.
pub(crate) fn work_beside<T: Send>(
    k: &Kernel,
    n: usize,
    work: impl Fn(&Kernel, usize) -> T + Sync,
) -> Option<Vec<(T, WorkCounters)>> {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (k, n, work);
        None
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Mutex, PoisonError};
        if A_WORKER.with(core::cell::Cell::get)
            || k.cancel
                .as_ref()
                .is_some_and(crate::kernel::CancelToken::counts_polls)
        {
            return None;
        }
        let workers = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(MOST_WORKERS)
            .min(n);
        if workers < 2 {
            return None;
        }
        let next = AtomicUsize::new(0);
        let made: Vec<Mutex<Option<(T, WorkCounters)>>> =
            (0..n).map(|_| Mutex::new(None)).collect();
        let (work, next, made) = (&work, &next, &made);
        let all_done = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..workers)
                .map(|_| {
                    let mut wk = k.metadata_view(&k.context);
                    std::thread::Builder::new()
                        .stack_size(WORKER_STACK)
                        .spawn_scoped(scope, move || {
                            A_WORKER.with(|w| w.set(true));
                            loop {
                                let i = next.fetch_add(1, Ordering::Relaxed);
                                let Some(slot) = made.get(i) else { break };
                                let answer = work(&wk, i);
                                let counted = std::mem::take(&mut wk.work_counters);
                                *slot.lock().unwrap_or_else(PoisonError::into_inner) =
                                    Some((answer, counted));
                            }
                        })
                })
                .collect();
            let mut all = true;
            for h in handles {
                match h {
                    Ok(h) => all &= h.join().is_ok(),
                    Err(_) => all = false,
                }
            }
            all
        });
        if !all_done {
            return None;
        }
        made.iter()
            .map(|slot| slot.lock().unwrap_or_else(PoisonError::into_inner).take())
            .collect()
    }
}
