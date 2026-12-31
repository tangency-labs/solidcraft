//! Work shared out over threads: the one way solidcore and its applications start threads that a
//! call waits for.
//!
//! [`run`] runs copies of a piece of work at once and returns when every copy has finished:
//!
//! - where a [`Pool`] is installed (a platform where std cannot start threads: a browser build
//!   with web workers), on the pool's workers;
//! - on the desktop, the first copy on the calling thread and each other on a thread of its own
//!   (std's scoped threads, with [`STACK`]);
//! - elsewhere (a browser build without threads, or where threads cannot start), one after
//!   another on the calling thread.
//!
//! A caller asks [`threads`] first and shares its work out over that many copies, or works it out
//! itself where it is 1. [`map`] does that for a list of independent items.

use std::cell::Cell;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

/// The stack of a thread [`run`] starts: solidcore's algorithms recurse (subdivision,
/// intersection, filleting), and its blend workers ask for 16 MiB.
pub const STACK: usize = 16 << 20;

/// Workers another crate provides, for a platform where std cannot start threads (the browser:
/// its web workers). Installed once with [`install`].
pub trait Pool: Sync {
    /// How many copies the pool runs at once for a call from the current thread; 1 on one of the
    /// pool's own workers, where a call runs its copies itself.
    fn threads(&self) -> usize;

    /// `work(i)` for every `i` in `0..copies`, each copy `true` where it finished. It returns
    /// only once every copy has finished or can no longer run (`false`: its worker failed), as
    /// `work` borrows from the caller's stack.
    fn run(&self, copies: usize, work: &(dyn Fn(usize) + Sync)) -> Vec<bool>;
}

static POOL: OnceLock<&'static dyn Pool> = OnceLock::new();

/// Install `pool` as the workers [`run`] uses from now on; `false` where one is installed already.
pub fn install(pool: &'static dyn Pool) -> bool {
    POOL.set(pool).is_ok()
}

/// The pool [`install`] installed, if any.
fn pool() -> Option<&'static dyn Pool> {
    POOL.get().copied()
}

std::thread_local! {
    /// Whether this thread's calls are to start no other threads ([`alone`]).
    static ALONE: Cell<bool> = const { Cell::new(false) };
}

/// `f` with every call it makes on this thread kept to this thread, as on a machine with one core:
/// for work beside what a person waits for. No result depends on it.
pub fn alone<R>(f: impl FnOnce() -> R) -> R {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            ALONE.with(|alone| alone.set(self.0));
        }
    }
    let _restore = Restore(ALONE.with(|alone| alone.replace(true)));
    f()
}

/// `f` within [`alone`] where `alone` says so: for a thread that works for one that is.
pub fn alone_if<R>(alone: bool, f: impl FnOnce() -> R) -> R {
    if alone {
        self::alone(f)
    } else {
        f()
    }
}

/// Whether this thread is within [`alone`].
#[must_use]
pub fn is_alone() -> bool {
    ALONE.with(Cell::get)
}

/// The cores this thread's calls may use (`available_parallelism`, asked once, 1 where unknown), 1
/// within [`alone`].
#[cfg(not(target_arch = "wasm32"))]
fn cores() -> usize {
    static CORES: OnceLock<usize> = OnceLock::new();
    if is_alone() {
        return 1;
    }
    *CORES.get_or_init(|| std::thread::available_parallelism().map_or(1, usize::from))
}

/// How many copies of a call's work [`run`] runs at once from the current thread: the installed
/// pool's, else the cores on the desktop, else 1 (a browser build without threads).
#[must_use]
pub fn threads() -> usize {
    if is_alone() {
        return 1;
    }
    if let Some(pool) = pool() {
        return pool.threads().max(1);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        cores()
    }
    #[cfg(target_arch = "wasm32")]
    {
        1
    }
}

/// `work(i)` for every `i` in `0..copies`, at once where the platform has threads (the module
/// docs), returning when all have finished: for each copy, whether it finished without a panic.
///
/// On the desktop the first copy runs on the calling thread, and a panic in it goes on to the
/// caller once the others have finished; a copy whose thread cannot start runs on the calling
/// thread after it. Elsewhere every copy's panic is caught and is that copy's `false`.
pub fn run(name: &str, copies: usize, work: &(dyn Fn(usize) + Sync)) -> Vec<bool> {
    if copies == 0 {
        return Vec::new();
    }
    if let Some(pool) = pool().filter(|p| !is_alone() && p.threads() > 1) {
        return pool.run(copies, work);
    }
    #[cfg(not(target_arch = "wasm32"))]
    if copies > 1 && cores() > 1 {
        return std::thread::scope(|scope| {
            let helpers: Vec<_> = (1..copies)
                .map(|i| {
                    std::thread::Builder::new()
                        .name(name.to_owned())
                        .stack_size(STACK)
                        .spawn_scoped(scope, move || work(i))
                        .ok()
                })
                .collect();
            work(0);
            let mut done = vec![true];
            for (i, helper) in (1..copies).zip(helpers) {
                done.push(match helper {
                    Some(h) => h.join().is_ok(),
                    None => catch_unwind(AssertUnwindSafe(|| work(i))).is_ok(),
                });
            }
            done
        });
    }
    let _ = name;
    (0..copies)
        .map(|i| catch_unwind(AssertUnwindSafe(|| work(i))).is_ok())
        .collect()
}

/// `here()` on the calling thread beside `work(i)` for every `i` in `0..copies`, run as [`run`]
/// runs them (each on a thread of its own on the desktop), returning when all have finished:
/// `here`'s answer and, for each copy, whether it finished without a panic. For work the
/// calling thread must do itself (it holds what cannot go to another thread).
///
/// Where a [`Pool`] runs the copies (the browser, whose page thread may not wait on a lock the
/// workers hold), `here` runs after them rather than beside them.
pub fn run_beside<R>(
    name: &str,
    copies: usize,
    work: &(dyn Fn(usize) + Sync),
    here: impl FnOnce() -> R,
) -> (R, Vec<bool>) {
    if let Some(pool) = pool().filter(|p| !is_alone() && p.threads() > 1) {
        let done = pool.run(copies, work);
        return (here(), done);
    }
    #[cfg(not(target_arch = "wasm32"))]
    if copies > 0 && cores() > 1 {
        return std::thread::scope(|scope| {
            let helpers: Vec<_> = (0..copies)
                .map(|i| {
                    std::thread::Builder::new()
                        .name(name.to_owned())
                        .stack_size(STACK)
                        .spawn_scoped(scope, move || work(i))
                        .ok()
                })
                .collect();
            let answer = here();
            let done = helpers
                .into_iter()
                .enumerate()
                .map(|(i, helper)| match helper {
                    Some(h) => h.join().is_ok(),
                    None => catch_unwind(AssertUnwindSafe(|| work(i))).is_ok(),
                })
                .collect();
            (answer, done)
        });
    }
    let _ = name;
    let answer = here();
    let done = (0..copies)
        .map(|i| catch_unwind(AssertUnwindSafe(|| work(i))).is_ok())
        .collect();
    (answer, done)
}

/// Run `work(i)` for every `i` in `0..len`, spread over up to `most` copies ([`run`], at most
/// [`threads`]), each taking the next index not yet taken; panics per item are caught.
#[inline(never)]
pub fn run_indexed(name: &str, len: usize, most: usize, work: &(dyn Fn(usize) + Sync)) {
    let copies = threads().min(most).min(len);
    if copies < 2 {
        for i in 0..len {
            let _ = catch_unwind(AssertUnwindSafe(|| work(i)));
        }
        return;
    }
    let next = AtomicUsize::new(0);
    let take = |_copy: usize| loop {
        let i = next.fetch_add(1, Ordering::Relaxed);
        if i >= len {
            break;
        }
        let _ = catch_unwind(AssertUnwindSafe(|| work(i)));
    };
    let _ = run(name, copies, &take);
}

/// `f` on every item, spread over up to `most` copies ([`run`], at most [`threads`]), each
/// taking the next item not yet taken; results in item order, `None` where an item panicked.
pub fn map<T: Sync, R: Send>(
    name: &str,
    items: &[T],
    most: usize,
    f: impl Fn(&T) -> R + Sync,
) -> Vec<Option<R>> {
    let copies = threads().min(most).min(items.len());
    if copies < 2 {
        return items
            .iter()
            .map(|item| catch_unwind(AssertUnwindSafe(|| f(item))).ok())
            .collect();
    }
    let made: Vec<Mutex<Option<R>>> = items.iter().map(|_| Mutex::new(None)).collect();
    run_indexed(name, items.len(), most, &|i| {
        if let (Some(item), Some(slot)) = (items.get(i), made.get(i)) {
            let answer = f(item);
            *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(answer);
        }
    });
    made.into_iter()
        .map(|slot| slot.into_inner().unwrap_or_else(PoisonError::into_inner))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;

    /// Within `alone` a call's copies and items all run on the calling thread, and only there.
    #[test]
    fn alone_starts_no_thread() {
        let here = std::thread::current().id();
        let on = || std::thread::current().id();
        let seen = Mutex::new(Vec::new());
        let note = |_: usize| seen.lock().unwrap().push(on());
        alone(|| {
            assert_eq!((threads(), is_alone()), (1, true));
            assert_eq!(run("alone", 3, &note), [true; 3]);
            assert_eq!(run_beside("alone", 2, &note, on), (here, vec![true; 2]));
            assert_eq!(map("alone", &[0u8; 4], 4, |_| on()), [Some(here); 4]);
        });
        assert_eq!(*seen.lock().unwrap(), [here; 5]);
        assert_eq!(
            [true, false].map(|on| alone_if(on, is_alone)),
            [true, false]
        );
        assert!(!is_alone());
    }

    #[test]
    fn every_copy_runs_once() {
        let seen: Vec<AtomicU32> = (0..6).map(|_| AtomicU32::new(0)).collect();
        let done = run("test", 6, &|i| {
            seen[i].fetch_add(1, Ordering::Relaxed);
        });
        assert_eq!(done, vec![true; 6]);
        assert!(seen.iter().all(|s| s.load(Ordering::Relaxed) == 1));
        assert!(run("test", 0, &|_| {}).is_empty());
    }

    #[test]
    fn a_helper_copys_panic_is_its_own() {
        let done = run("test", 3, &|i| assert!(i != 2, "two"));
        assert_eq!(done, vec![true, true, false]);
    }

    #[test]
    fn here_runs_beside_the_copies() {
        let seen: Vec<AtomicU32> = (0..3).map(|_| AtomicU32::new(0)).collect();
        let (answer, done) = run_beside(
            "test",
            3,
            &|i| {
                seen[i].fetch_add(1, Ordering::Relaxed);
            },
            || 7,
        );
        assert_eq!((answer, done), (7, vec![true; 3]));
        assert!(seen.iter().all(|s| s.load(Ordering::Relaxed) == 1));
    }

    #[test]
    fn map_keeps_order_and_loses_only_a_panicking_item() {
        let items: Vec<u32> = (0..1000).collect();
        let out = map("test", &items, 8, |x| {
            assert!(*x != 7, "a panicking item is that item's loss");
            x * 3
        });
        assert_eq!(out.len(), 1000);
        for (i, r) in out.iter().enumerate() {
            assert_eq!(*r, (i != 7).then_some(3 * u32::try_from(i).unwrap()));
        }
    }

    /// `depth` frames of recursion, each holding 64 KiB on the stack: 60 is 3.75 MiB (twice that
    /// unoptimised), past the 2 MiB Rust gives a thread and within [`STACK`].
    #[allow(clippy::large_stack_arrays)]
    fn deep(depth: u8) -> u64 {
        let frame = std::hint::black_box([depth; 64 * 1024]);
        let here = u64::from(frame[usize::from(depth)]);
        if depth == 0 {
            here
        } else {
            here + deep(depth - 1)
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn helper_threads_have_the_kernels_stack() {
        let want: u64 = (0..=60).sum();
        let got = std::thread::Builder::new()
            .stack_size(STACK)
            .spawn(|| map("deep", &[60u8; 4], 4, |&d| deep(d)))
            .unwrap()
            .join()
            .unwrap();
        assert!(got.iter().all(|r| *r == Some(want)), "{got:?}");
    }
}
