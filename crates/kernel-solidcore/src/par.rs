//! Ordered parallel map over independent items, on threads (`solidcore_par`: std threads on the
//! desktop, the browser build's worker pool, else the calling thread). Each item runs under [`crate::guard`], so a panic in
//! one item is that item's error and never reaches the pool.

use solidcraft_kernel_api::asked::thread_kernels;

use crate::{Result, guard};

/// The stack of a thread that runs kernel work: solidcore's algorithms recurse (subdivision,
/// intersection, filleting), and its README asks for 8 MiB, a native main thread's stack, where
/// Rust starts other threads with 2 MiB.
pub const KERNEL_STACK: usize = 8 << 20;

/// A thread named `name` with the kernel's stack ([`KERNEL_STACK`]), for a thread that runs
/// kernel work (an operation, an evaluation, a mesh).
pub fn kernel_thread(name: &str) -> std::thread::Builder {
    std::thread::Builder::new().name(name.to_owned()).stack_size(KERNEL_STACK)
}

/// Run `f` on every item, spread over plain threads (one per core, at most `max_threads`),
/// each pulling the next item ([`solidcore_par::map`]: the browser build's worker pool where it
/// has one); on the calling thread where there are no threads. Each call runs under [`crate::guard`] (a panic is that item's loss).
///
/// Plain threads rather than the worker pool: an item may wait on a lazily filled cell that
/// another item is filling, and a pool worker that picked up a second item while it waited
/// inside its own item's parallel work could wait on itself.
pub fn for_each_on_threads<T: Sync>(items: &[T], max_threads: usize, f: impl Fn(&T) + Sync) {
    let _ = map_on_threads(items, max_threads, f);
}

/// Independent kernel jobs, with one computation lane per native dispatcher. Each dispatcher
/// owns a single-thread Rayon pool: nested triangulation neither queues behind a common
/// one-thread pool nor multiplies the requested concurrency. No second body can be stolen by
/// a worker while it fills a shared lazy mesh cell. The browser runs serially.
pub fn map_with_local_pools<T: Sync, R: Send>(items: &[T], max_threads: usize, f: impl Fn(&T) -> Result<R> + Sync) -> Vec<Result<R>> {
    #[cfg(not(target_arch = "wasm32"))]
    let one = |item: &T| {
        use std::cell::OnceCell;
        thread_local! {
            static POOL: OnceCell<rayon::ThreadPool> = const { OnceCell::new() };
        }
        POOL.with(|cell| {
            if cell.get().is_none() {
                let pool = rayon::ThreadPoolBuilder::new()
                    .num_threads(1)
                    .stack_size(KERNEL_STACK)
                    .build()
                    .map_err(|e| crate::KernelError::Failed(format!("cannot start mesh worker: {e}")))?;
                let _ = cell.set(pool);
            }
            let pool = cell.get().ok_or_else(|| crate::KernelError::Failed("missing mesh worker".into()))?;
            let kernels = thread_kernels();
            let scope = crate::validation::current();
            let stop = solidcraft_smlib::stop::current();
            let traced = solidcraft_smlib::trace::current();
            let watch = crate::watch::current();
            let held_heal = crate::tolerance_heal::held_current();
            let rigor = crate::rigor::rigor();
            pool.install(|| {
                kernels.within(|| {
                    crate::rigor::with_rigor(rigor, || {
                        crate::tolerance_heal::within_held(held_heal, || {
                            crate::watch::scoped(watch, || {
                                solidcraft_smlib::trace::scoped(traced, || {
                                    solidcraft_smlib::stop::scoped(stop, || crate::validation::within(scope, || guard("mesh worker", || f(item))))
                                })
                            })
                        })
                    })
                })
            })
        })
    };
    #[cfg(target_arch = "wasm32")]
    let one = |item: &T| guard("mesh worker", || f(item));
    map_on_threads(items, max_threads, one)
        .into_iter()
        .map(|r| r.unwrap_or_else(|| Err(crate::KernelError::Internal("mesh worker failed".into()))))
        .collect()
}

/// `f` over `items` as [`for_each_on_threads`] runs it, results in item order (`None` where an
/// item panicked).
pub fn map_on_threads<T: Sync, R: Send>(items: &[T], max_threads: usize, f: impl Fn(&T) -> R + Sync) -> Vec<Option<R>> {
    // The threads ask the kernels the caller asks (`asked::ThreadKernels`), and run under the
    // caller's validation mode (`crate::validation`), rigor
    // (`crate::rigor`), stop token, watch (`crate::watch`), test heal preference and
    // traced run (`solidcraft_smlib::trace`), as a second try where it is one
    // (`crate::rigor::second_try`), with end bends cut where it cuts them
    // (`crate::rigor::cutting_end_bends`), and inside its certified-retry scope
    // (`crate::rigor::within_retry`): a refusal an item words by its rigor is noted on the
    // caller's thread once all items are done, and so are the end bends the items left whole.
    let kernels = thread_kernels();
    let scope = crate::validation::current();
    let stop = solidcraft_smlib::stop::current();
    let traced = solidcraft_smlib::trace::current();
    let watch = crate::watch::current();
    let held_heal = crate::tolerance_heal::held_current();
    let rigor = crate::rigor::rigor();
    let retried = crate::rigor::retry_follows();
    let second = crate::rigor::is_second_try();
    let cut_bends = solidcore_ops::session::cuts_end_bends();
    let bends_before = solidcore_ops::session::end_bends_left_whole();
    let bends_during = std::sync::atomic::AtomicU64::new(0);
    let worded = std::sync::atomic::AtomicBool::new(false);
    let one = |item: &T| {
        let bends = solidcore_ops::session::end_bends_left_whole();
        let (r, w) = kernels.within(|| {
            crate::rigor::within_retry(retried, || {
                crate::rigor::with_rigor(rigor, || {
                    crate::tolerance_heal::within_held(held_heal, || {
                        crate::watch::scoped(watch.clone(), || {
                            solidcraft_smlib::trace::scoped(traced.clone(), || {
                                solidcraft_smlib::stop::scoped(stop.clone(), || {
                                    crate::validation::within(scope.clone(), || {
                                        crate::rigor::second_try(second, || {
                                            crate::rigor::cutting_end_bends(cut_bends, || guard("parallel item", || Ok(f(item))).ok())
                                        })
                                    })
                                })
                            })
                        })
                    })
                })
            })
        });
        if w {
            worded.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        let bends = solidcore_ops::session::end_bends_left_whole().saturating_sub(bends);
        bends_during.fetch_add(bends, std::sync::atomic::Ordering::Relaxed);
        r
    };
    // Std threads on the desktop, the browser build's worker pool, or this thread
    // (solidcore_par); every item already runs under the guard, so `None` is only a lost worker.
    let out: Vec<Option<R>> = solidcore_par::map("solidcraft-each", items, max_threads, one).into_iter().map(Option::flatten).collect();
    if worded.load(std::sync::atomic::Ordering::Relaxed) {
        crate::rigor::worded_by_rigor();
    }
    solidcore_ops::session::carry_end_bends_left_whole(bends_before, bends_during.load(std::sync::atomic::Ordering::Relaxed));
    out
}

/// `here` on this thread and `there` on a kernel thread of its own ([`kernel_thread`]) under
/// the caller's kernels, validation mode, rigor, heal preference, watch, traced run and stop (as
/// [`map_on_threads`]' items), so the caller's Stop stops both; returns once both are done.
/// Where the thread cannot start (and in the browser build, which starts none), `there` runs
/// after `here` on this thread. A panic in `there` is caught wherever it runs (`crate::guard`).
pub fn join_beside(here: impl FnOnce(), there: impl FnOnce() + Send) {
    let there = || {
        let _ = guard("beside", || {
            there();
            Ok(())
        });
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        let kernels = thread_kernels();
        let scope = crate::validation::current();
        let stop = solidcraft_smlib::stop::current();
        let traced = solidcraft_smlib::trace::current();
        let watch = crate::watch::current();
        let held_heal = crate::tolerance_heal::held_current();
        let rigor = crate::rigor::rigor();
        let there = std::sync::Mutex::new(Some(there));
        std::thread::scope(|threads| {
            let run = || {
                let Some(there) = there.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take() else { return };
                kernels.within(|| {
                    crate::rigor::with_rigor(rigor, || {
                        crate::tolerance_heal::within_held(held_heal, || {
                            crate::watch::scoped(watch, || {
                                solidcraft_smlib::trace::scoped(traced, || {
                                    solidcraft_smlib::stop::scoped(stop, || crate::validation::within(scope, there))
                                })
                            })
                        })
                    })
                });
            };
            let started = kernel_thread("solidcraft-beside").spawn_scoped(threads, run);
            here();
            match started {
                Ok(handle) => {
                    let _ = handle.join();
                }
                // (the closure was not run: take it back and run it here)
                Err(_) => {
                    if let Some(there) = there.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
                        there();
                    }
                }
            }
        });
    }
    #[cfg(target_arch = "wasm32")]
    {
        here();
        there();
    }
}

/// What `f` makes of the first of `items` it makes anything of, as `items.iter().find_map(f)`
/// answers: for items that are each a whole piece of kernel work sharing nothing. They are made
/// beside each other ([`map_on_threads`]), and one that is made stops those after it, never one
/// before. In turn where the kernel counts its work ([`solidcraft_smlib::stop::within_polls`]),
/// so that the count stays the same.
pub(crate) fn first_beside<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> Option<R> + Sync) -> Option<R> {
    use solidcraft_smlib::stop::{Stop, token};
    if token().is_some_and(|t| t.counts_polls()) {
        return items.iter().find_map(f);
    }
    let tries: Vec<(usize, &T, Stop)> = items.iter().enumerate().map(|(i, item)| (i, item, Stop::new())).collect();
    let made = map_on_threads(&tries, tries.len(), |(i, item, stop)| {
        let made = if stop.is_stopped() { None } else { stop.within(|| f(item)) };
        if made.is_some() {
            tries.iter().skip(i + 1).for_each(|(_, _, later)| later.stop());
        }
        made
    });
    made.into_iter().flatten().flatten().next()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::KernelError;

    #[test]
    fn local_pools_keep_order_and_errors_and_bound_nested_parallelism() {
        let items: Vec<usize> = (0..32).collect();
        let result = map_with_local_pools(&items, 8, |i| {
            #[cfg(not(target_arch = "wasm32"))]
            assert_eq!(rayon::current_num_threads(), 1);
            if *i == 7 { Err(KernelError::Invalid("seven".into())) } else { Ok(*i * 2) }
        });
        for (i, r) in result.iter().enumerate() {
            assert_eq!(r.as_ref().ok().copied(), (i != 7).then_some(i * 2));
        }
    }

    #[test]
    fn each_item_once_on_threads() {
        let items: Vec<u32> = (0..1000).collect();
        let seen: Vec<std::sync::atomic::AtomicU32> = (0..1000).map(|_| std::sync::atomic::AtomicU32::new(0)).collect();
        for_each_on_threads(&items, 8, |x| {
            seen[*x as usize].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            assert!(*x != 500, "a panicking item is that item's loss");
        });
        assert!(seen.iter().all(|s| s.load(std::sync::atomic::Ordering::Relaxed) == 1));
    }

    #[test]
    fn map_on_threads_keeps_order() {
        let items: Vec<u32> = (0..1000).collect();
        let out = map_on_threads(&items, 8, |x| {
            assert!(*x != 7, "a panicking item is that item's loss");
            x * 3
        });
        assert_eq!(out.len(), 1000);
        for (i, r) in out.iter().enumerate() {
            assert_eq!(*r, (i != 7).then_some(3 * i as u32));
        }
    }

    /// `depth` frames of recursion, each holding 64 KiB on the stack, summing their depths: 80 is
    /// 5 MiB, past the 2 MiB Rust gives a thread and within the kernel's 8 MiB.
    fn deep(depth: u8) -> u64 {
        let frame = std::hint::black_box([depth; 64 * 1024]);
        let here = u64::from(frame[usize::from(depth)]);
        if depth == 0 { here } else { here + deep(depth - 1) }
    }

    /// Kernel work recurses as deep as solidcore's algorithms do on every thread the kernel runs
    /// it on: a kernel thread and the helpers of `map_on_threads`.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn kernel_threads_have_the_kernels_stack() {
        let want: u64 = (0..=80).sum();
        let on_thread = kernel_thread("deep").spawn(|| deep(80)).unwrap().join().unwrap();
        assert_eq!(on_thread, want);
        let items = [80u8; 16];
        let on_helpers = kernel_thread("deep-helpers").spawn(move || map_on_threads(&items, 8, |&d| deep(d))).unwrap().join().unwrap();
        assert!(on_helpers.iter().all(|r| *r == Some(want)), "{on_helpers:?}");
    }

    #[test]
    fn map_on_threads_propagates_watch_and_heal_preference() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        struct FlagWatch(AtomicBool);
        impl crate::watch::Watch for FlagWatch {
            fn cancelled(&self) -> bool {
                self.0.load(Ordering::Relaxed)
            }
            fn progress(&self, _: &'static str, _: usize, _: usize) {}
        }

        let watch = Arc::new(FlagWatch(AtomicBool::new(true)));
        let items: Vec<usize> = (0..16).collect();
        let _hold = crate::heal_preference_for_tests(false);
        let seen = crate::watch::watching(watch, || map_on_threads(&items, 4, |_| (crate::watch::cancelled(), crate::heals_tolerance_defects())));
        assert_eq!(seen.len(), 16);
        assert!(seen.iter().all(|r| *r == Some((true, false))), "{seen:?}");
    }

    #[test]
    fn map_on_threads_propagates_watch_cancellation() {
        struct Flag(bool);
        impl crate::watch::Watch for Flag {
            fn cancelled(&self) -> bool {
                self.0
            }
            fn progress(&self, _stage: &'static str, _done: usize, _total: usize) {}
        }
        let items: Vec<u32> = (0..16).collect();
        let active = crate::watch::watching(std::sync::Arc::new(Flag(false)), || map_on_threads(&items, 4, |_| crate::watch::cancelled()));
        assert!(active.iter().all(|r| *r == Some(false)));
        let cancelled = crate::watch::watching(std::sync::Arc::new(Flag(true)), || map_on_threads(&items, 4, |_| crate::watch::cancelled()));
        assert!(cancelled.iter().all(|r| *r == Some(true)));
    }

    /// Work on one kernel hands it to the threads each helper starts, so two pieces of work side by
    /// side stay on their own kernels; a kernel's own work is not asked for again there either.
    #[test]
    fn worker_threads_ask_the_kernels_the_caller_asks() {
        use solidcraft_kernel_api::asked::{WorkKernel, active, bypassed};
        use solidcraft_kernel_api::{BackendId, HeldKernel};
        #[derive(Debug)]
        struct Named(&'static str);
        impl HeldKernel for Named {
            fn backend(&self) -> BackendId {
                BackendId(self.0)
            }
        }
        let asked = || {
            // Long enough that the caller does not run every item itself.
            std::thread::sleep(std::time::Duration::from_millis(1));
            active().map(|k| k.backend().0)
        };
        let items = [0u8; 32];
        let through_each_helper = || {
            let mut seen: Vec<Option<&str>> = map_on_threads(&items, 4, |_| asked()).into_iter().map(|r| r.expect("no item panics")).collect();
            seen.extend(map_with_local_pools(&items, 4, |_| Ok(asked())).into_iter().map(|r| r.expect("no item fails")));
            let mut beside = Some("not run");
            join_beside(|| (), || beside = asked());
            seen.push(beside);
            seen
        };
        std::thread::scope(|threads| {
            for name in ["alt", "probe"] {
                threads.spawn(move || {
                    WorkKernel::only(std::sync::Arc::new(Named(name))).run(|| {
                        assert!(through_each_helper().iter().all(|k| *k == Some(name)), "{name}");
                        assert!(bypassed(through_each_helper).iter().all(Option::is_none), "{name}'s own work");
                    });
                });
            }
        });
        assert!(through_each_helper().iter().all(Option::is_none), "and nothing of it stays");
    }

    /// Work tried again because the check refused its first result hands that to its worker threads,
    /// and a worker thread keeps nothing of it (#35484).
    #[test]
    fn map_on_threads_carries_a_second_try() {
        use crate::rigor::{is_second_try, second_try};
        let items: Vec<u32> = (0..64).collect();
        let seen = || map_on_threads(&items, 4, |_| is_second_try());
        assert!(second_try(true, seen).iter().all(|r| *r == Some(true)));
        assert!(!is_second_try());
        assert!(seen().iter().all(|r| *r == Some(false)));
    }

    /// An outline whose cubic turns tightly just inside its end, extruded on worker threads: each
    /// curve swept whole there is counted on the caller's thread, once, and with such curves cut
    /// none is (#15301). The cubic is `x = 3t - t^3`, `y = 0.01 t^3`, whose smallest radius of
    /// curvature is `1.5 * 0.01^2` = 1.5e-4, below its size, 2, over 1e4.
    #[test]
    fn map_on_threads_counts_the_end_bends_its_items_leave_whole() {
        use crate::rigor::{cutting_end_bends, end_bends_left_whole};
        use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
        let v = Vec2::new;
        let segs = vec![
            Seg2::Cubic { p0: v(0.0, 0.0), p1: v(1.0, 0.0), p2: v(2.0, 0.0), p3: v(2.0, 0.01) },
            Seg2::Line { a: v(2.0, 0.01), b: v(2.0, 1.0) },
            Seg2::Line { a: v(2.0, 1.0), b: v(0.0, 1.0) },
            Seg2::Line { a: v(0.0, 1.0), b: v(0.0, 0.0) },
        ];
        let outline = Region2 { outer: Loop2 { segs }, holes: Vec::new() };
        // (whether the body passes its check is not asked: only what the sweep did)
        let sweep = || drop(crate::extrude(&Plane::XY, std::slice::from_ref(&outline), 0.0, 2.0));
        let counted = |f: &dyn Fn()| {
            let before = end_bends_left_whole();
            f();
            end_bends_left_whole() - before
        };
        let one = counted(&sweep);
        assert!(one > 0, "the cubic is counted");
        let on_threads = || drop(map_on_threads(&[0_u8; 8], 4, |_| sweep()));
        assert_eq!(counted(&on_threads), 8 * one);
        assert_eq!(counted(&|| cutting_end_bends(true, on_threads)), 0);
    }

    /// A fast feature whose failure is run again certified hands that to its worker threads, and a
    /// refusal a worker words by its rigor (left to the certified run) reaches the feature's
    /// scope: a chamfer over two bodies blends each on its own thread (#25210).
    #[test]
    fn map_on_threads_carries_the_certified_retry_scope_and_its_wording() {
        use crate::rigor::{CertifiedRetry, Rigor, with_rigor};
        let caller = std::thread::current().id();
        let items: Vec<u32> = (0..64).collect();
        with_rigor(Rigor::Fast, || {
            let retry = CertifiedRetry::follows(true);
            let out = map_on_threads(&items, 4, |_| {
                std::thread::sleep(std::time::Duration::from_millis(1));
                let helper = std::thread::current().id() != caller;
                if helper {
                    crate::rigor::worded_by_rigor();
                }
                (crate::rigor::certified_retry_follows(), helper)
            });
            assert!(out.iter().all(|r| matches!(r, Some((true, _)))), "{out:?}");
            let helped = out.iter().any(|r| matches!(r, Some((_, true))));
            assert_eq!(retry.worded_by_rigor(), helped);
            drop(retry);
            // Outside the scope its items are not run again, and the caller's own setting is back.
            assert!(map_on_threads(&items, 4, |_| crate::rigor::certified_retry_follows()).iter().all(|r| *r == Some(false)));
        });
    }

    #[test]
    fn a_panic_beside_is_caught_and_the_callers_work_is_done() {
        let (mut here, mut there) = (false, false);
        join_beside(
            || here = true,
            || {
                there = true;
                panic!("beside");
            },
        );
        assert!(here && there);
    }
}
