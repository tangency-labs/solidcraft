//! Work items worked out on worker threads beside each other (not upstream).
//!
//! A query that does the same work for each of many entities (a face's tight box, a trim
//! piece's integral) can work the items out on worker threads and then take their answers
//! one after another, in item order, as it would have worked them out itself. Each worker
//! has a kernel of its own ([`Kernel::metadata_view`]: the caller's tolerances, options,
//! cancel token and shared memos), and each item's work is counted apart
//! ([`Kernel::work_counters`]), so the caller adds to its own counts the work of exactly
//! the items it takes ([`crate::kernel::WorkCounters::add_counted`]).
//!
//! The workers are started once and kept for the process ([`pool`]): the items are often
//! small (a trim piece is tens of microseconds), and starting threads for each call cost
//! more than the work it shared out.

use crate::kernel::{Counted, Kernel};

/// The most threads [`on_threads_started_now`] starts for one call (the cap the kept pool had
/// before it took every core): a call from a mesher's Rayon thread starts its threads anew,
/// and each of that pool's threads (one per core) may make such a call at once, so a cap per
/// call keeps the threads in flight to a few per core, where every core per call would start
/// cores x cores short-lived threads for items of tens of microseconds.
const MOST_STARTED: usize = 8;

/// A kept worker's stack, as `solidcore_par`'s threads take.
#[cfg(not(target_arch = "wasm32"))]
const WORKER_STACK: usize = 16 << 20;

std::thread_local! {
    /// Whether this thread is one of [`work_beside`]'s workers.
    static A_WORKER: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
}

/// The threads a call may share its items over ([`solidcore_par::threads`]: the cores on the
/// desktop, the worker pool's in the browser build with threads, else 1): the caller and the
/// pool's workers. Every core, not a fixed few: a call's answers are taken in item order
/// whatever the threads, so how many work them out changes only how soon they are ready (a
/// G^n section certificate's spans worked out ahead, a body's trim pieces' integrals).
fn cores() -> usize {
    solidcore_par::threads()
}

/// The items a caller that works its items out a round at a time hands over at once: one for
/// each thread a call shares them over (the caller and the kept workers), and never fewer
/// than 8, the most threads a call took before it took every core.
pub(crate) fn one_round() -> usize {
    cores().max(8)
}

/// Whether [`work_beside`] works nothing out beside each other for `k`, whatever the items:
/// with fewer than 2 threads (the browser build without its worker pool); for a cancel token whose polls are counted
/// or observed ([`crate::kernel::CancelToken::counts_polls`]: polls on several threads would
/// count in another order); or on one of its own workers (their items already beside each
/// other: a face's trim pieces within the faces). A caller asks first, before listing its
/// items, so that listing is not done for nothing.
pub(crate) fn declines(k: &Kernel) -> bool {
    cores() < 2
        || A_WORKER.with(core::cell::Cell::get)
        || k.cancel
            .as_ref()
            .is_some_and(crate::kernel::CancelToken::counts_polls)
}

/// The kept workers (one fewer than the [`cores`], the caller being the other), started on
/// the first call that shares items out; `None` when they cannot start (the items are then
/// worked out one after another). Their threads are marked as [`work_beside`]'s workers, so
/// an item that asks for items of its own works them out itself and never waits on the pool.
#[cfg(not(target_arch = "wasm32"))]
fn pool() -> Option<&'static rayon::ThreadPool> {
    static POOL: std::sync::OnceLock<Option<rayon::ThreadPool>> = std::sync::OnceLock::new();
    POOL.get_or_init(|| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(cores().saturating_sub(1).max(1))
            .thread_name(|i| format!("solidcore-beside-{i}"))
            .stack_size(WORKER_STACK)
            .start_handler(|_| A_WORKER.with(|w| w.set(true)))
            .build()
            .ok()
    })
    .as_ref()
}

/// The pool taken by one call ([`PoolHeld::take`]) until dropped, also by a panic.
#[cfg(not(target_arch = "wasm32"))]
struct PoolHeld;

#[cfg(not(target_arch = "wasm32"))]
static POOL_BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(not(target_arch = "wasm32"))]
impl PoolHeld {
    /// The pool, where no other call holds it.
    fn take() -> Option<Self> {
        use std::sync::atomic::Ordering;
        POOL_BUSY
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .ok()
            .map(|_| PoolHeld)
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for PoolHeld {
    fn drop(&mut self) {
        POOL_BUSY.store(false, std::sync::atomic::Ordering::Release);
    }
}

/// The calling thread marked as one of [`work_beside`]'s workers while it takes items, and
/// put back as it was (`.0`) when dropped, also by a panic.
struct MarkedWorker(bool);

impl Drop for MarkedWorker {
    fn drop(&mut self) {
        A_WORKER.with(|w| w.set(self.0));
    }
}

/// One worker's share of a call: the next item not yet taken, until none is left, each
/// answer kept with the work it counted on `wk`.
fn take_items<T>(
    wk: &Kernel,
    next: &std::sync::atomic::AtomicUsize,
    made: &[std::sync::Mutex<Option<(T, Counted)>>],
    work: &(impl Fn(&Kernel, usize) -> T + Sync),
) {
    loop {
        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let Some(slot) = made.get(i) else { break };
        let answer = work(wk, i);
        let counted = wk.work_counters.take_counted();
        *slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((answer, counted));
    }
}

/// `work(kernel, i)` for every `i` in `0..n`, on threads beside each other: each item's
/// answer with the work it counted, in item order. The caller and up to
/// `cores() - 1` of the kept workers ([`pool`]) each take the next item not yet taken
/// until none is left, each on a kernel of its own made from `k` ([`Kernel::metadata_view`])
/// whose counts start empty for each item. Called on a thread of another Rayon pool (the
/// mesher's), the items go to at most [`MOST_STARTED`] threads started for this call as before, so that thread never
/// waits inside the kept pool, where Rayon would have it take up its own pool's other work.
///
/// `None` where the items are not worked out beside each other, and the caller works them
/// out itself: where it [`declines`], for fewer than 2 items, where the workers cannot
/// start, while another thread's call holds the pool, or where an item panics (the pool
/// keeps its workers).
pub(crate) fn work_beside<T: Send>(
    k: &Kernel,
    n: usize,
    work: impl Fn(&Kernel, usize) -> T + Sync,
) -> Option<Vec<(T, Counted)>> {
    use std::sync::atomic::AtomicUsize;
    use std::sync::{Mutex, PoisonError};
    if declines(k) {
        return None;
    }
    let workers = cores().min(n);
    if workers < 2 {
        return None;
    }
    let next = AtomicUsize::new(0);
    let made: Vec<Mutex<Option<(T, Counted)>>> = (0..n).map(|_| Mutex::new(None)).collect();
    let (work, next, made) = (&work, &next, &made[..]);
    // (the browser build shares its items over its worker pool, through solidcore_par)
    #[cfg(target_arch = "wasm32")]
    let all_done = on_threads_started_now(k, workers, next, made, work);
    #[cfg(not(target_arch = "wasm32"))]
    let all_done = if rayon::current_thread_index().is_some() {
        on_threads_started_now(k, workers, next, made, work)
    } else {
        let pool = pool()?;
        // (one call at a time: a call from another thread while the pool is busy works its
        // items itself, as its calls are already beside each other, rather than wait for
        // the pool's workers behind the other call's items)
        let _held = PoolHeld::take()?;
        let helpers = (workers - 1).min(pool.current_num_threads());
        let caller = k.metadata_view(&k.context);
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            pool.in_place_scope(|scope| {
                for _ in 0..helpers {
                    let wk = k.metadata_view(&k.context);
                    scope.spawn(move |_| take_items(&wk, next, made, work));
                }
                // (the caller takes items too, as one of the workers: an item it works
                // out that asks for items of its own works them out itself)
                let _marked = MarkedWorker(A_WORKER.with(|w| w.replace(true)));
                take_items(&caller, next, made, work);
            });
        }))
        .is_ok()
    };
    if !all_done {
        return None;
    }
    made.iter()
        .map(|slot| slot.lock().unwrap_or_else(PoisonError::into_inner).take())
        .collect()
}

/// An answer [`work_out_beside`] worked out on a worker, with the work it counted there.
#[derive(Debug)]
pub struct Beside<T> {
    answer: T,
    counted: Counted,
}

impl<T> Beside<T> {
    /// The answer, its counts not yet added to any kernel.
    pub fn answer(&self) -> &T {
        &self.answer
    }

    /// The answer, its counts added to `k`'s, as if `k` had worked it out itself. A caller
    /// takes exactly the answers it would have worked out itself.
    pub fn take(self, k: &Kernel) -> T {
        k.work_counters.add_counted(&self.counted);
        self.answer
    }

    /// The answer changed by `f`, its counts kept with it.
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> Beside<U> {
        Beside {
            answer: f(self.answer),
            counted: self.counted,
        }
    }

    /// The answer, its counts dropped: for an item whose caller does the work it counted
    /// again itself, and which keeps the answers it may take with their own counts
    /// ([`count_apart`]).
    pub fn uncounted(self) -> T {
        self.answer
    }
}

/// `work_beside` for the kernel's other crates: each item's [`Beside`] answer, in item
/// order; `None` where the caller works the items out itself (as `work_beside`).
pub fn work_out_beside<T: Send>(
    k: &Kernel,
    n: usize,
    work: impl Fn(&Kernel, usize) -> T + Sync,
) -> Option<Vec<Beside<T>>> {
    Some(
        work_beside(k, n, work)?
            .into_iter()
            .map(|(answer, counted)| Beside { answer, counted })
            .collect(),
    )
}

/// Whether [`work_out_beside`] works nothing out beside each other for `k`
/// (as `declines`): a caller asks first, before it lists its items.
pub fn works_alone(k: &Kernel) -> bool {
    declines(k)
}

/// `work(k)` with the work it counts on `k` kept apart, as a [`Beside`] answer: an item
/// of [`work_out_beside`] that works out several answers, of which its caller may take
/// some and not others, keeps each one's counts with it. The counts `k` held before are
/// left on it.
pub fn count_apart<R>(k: &Kernel, work: impl FnOnce(&Kernel) -> R) -> Beside<R> {
    let before = k.work_counters.take_counted();
    let answer = work(k);
    let counted = k.work_counters.take_counted();
    k.work_counters.add_counted(&before);
    Beside { answer, counted }
}

/// The items on `workers` threads started for this call ([`solidcore_par::run_beside`]: std
/// threads with [`solidcore_par::STACK`] on the desktop, the worker pool in the browser build),
/// all finished before it returns: whether every one finished without a panic. The calling
/// thread only waits: it may be a mesher's Rayon thread, whose 8 MiB stack is half a worker's,
/// and a stack overflow ends the process rather than failing the item. Each worker's kernel is
/// made here, on the calling thread, from `k`. At most [`MOST_STARTED`] threads, whatever
/// `workers` asks.
fn on_threads_started_now<T: Send>(
    k: &Kernel,
    workers: usize,
    next: &std::sync::atomic::AtomicUsize,
    made: &[std::sync::Mutex<Option<(T, Counted)>>],
    work: &(impl Fn(&Kernel, usize) -> T + Sync),
) -> bool {
    use std::sync::{Mutex, PoisonError};
    let workers = workers.min(MOST_STARTED);
    let kernels: Vec<Mutex<Option<Kernel>>> = (0..workers)
        .map(|_| Mutex::new(Some(k.metadata_view(&k.context))))
        .collect();
    let one = |copy: usize| {
        let wk = kernels
            .get(copy)
            .and_then(|slot| slot.lock().unwrap_or_else(PoisonError::into_inner).take());
        if let Some(wk) = wk {
            let _marked = MarkedWorker(A_WORKER.with(|w| w.replace(true)));
            take_items(&wk, next, made, work);
        }
    };
    solidcore_par::run_beside("solidcore-beside", workers, &one, || ())
        .1
        .into_iter()
        .all(|done| done)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    /// `work_beside`, asked again while another test's call holds the pool.
    fn beside_when_free<T: Send>(
        k: &Kernel,
        n: usize,
        work: impl Fn(&Kernel, usize) -> T + Sync,
    ) -> Vec<(T, Counted)> {
        loop {
            if let Some(made) = work_beside(k, n, &work) {
                return made;
            }
            std::thread::yield_now();
        }
    }

    /// Items started for a call work on threads of their own, with a worker's stack, never on
    /// the calling thread (a mesher's Rayon thread has half that stack).
    #[test]
    fn items_started_now_never_run_on_the_calling_thread() {
        let k = Kernel::default();
        if solidcore_par::threads() < 2 {
            return;
        }
        let caller = std::thread::current().id();
        let n = 16;
        let next = std::sync::atomic::AtomicUsize::new(0);
        let made: Vec<std::sync::Mutex<Option<(bool, Counted)>>> =
            (0..n).map(|_| std::sync::Mutex::new(None)).collect();
        let work = |_: &Kernel, _: usize| std::thread::current().id() != caller;
        assert!(on_threads_started_now(&k, 4, &next, &made, &work));
        for slot in &made {
            let elsewhere = slot.lock().unwrap().as_ref().map(|(away, _)| *away);
            assert_eq!(elsewhere, Some(true));
        }
    }

    /// Items started for a call go to at most [`MOST_STARTED`] threads, however many workers
    /// the call asks for (a mesher's Rayon thread asks for every core).
    #[test]
    fn items_started_now_go_to_at_most_the_capped_threads() {
        let k = Kernel::default();
        if solidcore_par::threads() < 2 {
            return;
        }
        let n = 256;
        let next = std::sync::atomic::AtomicUsize::new(0);
        let made: Vec<std::sync::Mutex<Option<(std::thread::ThreadId, Counted)>>> =
            (0..n).map(|_| std::sync::Mutex::new(None)).collect();
        let work = |_: &Kernel, _: usize| {
            // (long enough that every started thread takes items)
            std::thread::sleep(std::time::Duration::from_millis(1));
            std::thread::current().id()
        };
        let asked = 4 * MOST_STARTED;
        assert!(on_threads_started_now(&k, asked, &next, &made, &work));
        let threads: std::collections::BTreeSet<String> = made
            .iter()
            .map(|slot| format!("{:?}", slot.lock().unwrap().as_ref().unwrap().0))
            .collect();
        assert!(threads.len() <= MOST_STARTED, "{} threads", threads.len());
        assert!(threads.len() > 1, "{} threads", threads.len());
    }

    /// The kept workers and the caller are every core: none left idle by a fixed cap.
    #[test]
    fn the_pool_keeps_a_worker_for_every_core_but_the_callers() {
        if cores() < 2 {
            return;
        }
        let threads = pool().map(rayon::ThreadPool::current_num_threads);
        assert_eq!(threads, Some(cores() - 1));
    }

    #[test]
    fn answers_come_in_item_order_and_a_panic_leaves_the_pool_working() {
        let k = Kernel::default();
        if declines(&k) {
            return;
        }
        for _ in 0..3 {
            let made = beside_when_free(&k, 200, |_, i| i * 3);
            let answers: Vec<usize> = made.into_iter().map(|(a, _)| a).collect();
            assert_eq!(answers, (0..200).map(|i| i * 3).collect::<Vec<_>>());
            // (an item that panics: the call gives none, and the next call works as before)
            let panicked = work_beside(&k, 50, |_, i| {
                assert!(i != 17, "item 17 panics");
                i
            });
            assert!(panicked.is_none());
        }
        assert!(!A_WORKER.with(core::cell::Cell::get));
    }

    #[test]
    fn an_item_asking_for_items_of_its_own_works_them_out_itself() {
        let k = Kernel::default();
        if declines(&k) {
            return;
        }
        let made = beside_when_free(&k, 64, |wk, i| {
            (declines(wk), work_beside(wk, 8, |_, j| i + j).is_none())
        });
        assert!(made
            .iter()
            .all(|((declined, serial), _)| *declined && *serial));
        assert!(!declines(&k));
    }
}
