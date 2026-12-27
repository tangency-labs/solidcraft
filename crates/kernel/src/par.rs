//! Ordered parallel map over independent items, on the process-wide worker pool (desktop
//! only; the browser build runs serially). Each item runs under [`crate::guard`], so a panic in
//! one item is that item's error and never reaches the pool.

use crate::{Result, guard};

/// The stack of a thread that runs kernel work: the kernel's algorithms recurse (subdivision,
/// intersection, filleting), so it gets 8 MiB, a native main thread's stack, where Rust starts
/// other threads with 2 MiB.
pub const KERNEL_STACK: usize = 8 << 20;

/// A thread named `name` with the kernel's stack ([`KERNEL_STACK`]), for a thread that runs
/// kernel work (an operation, an evaluation, a mesh).
pub fn kernel_thread(name: &str) -> std::thread::Builder {
    std::thread::Builder::new().name(name.to_owned()).stack_size(KERNEL_STACK)
}

/// Run `f` on every item, spread over plain threads (one per core, at most `max_threads`),
/// each pulling the next item; on the calling thread in the browser build or when threads
/// cannot be started. Each call runs under [`crate::guard`] (a panic is that item's loss).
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
            let scope = crate::validation::current();
            let stop = crate::stop::current();
            let watch = crate::watch::current();
            let held_heal = crate::tolerance_heal::held_current();
            let rigor = crate::rigor::rigor();
            pool.install(|| {
                crate::rigor::with_rigor(rigor, || {
                    crate::tolerance_heal::within_held(held_heal, || {
                        crate::watch::scoped(watch, || {
                            crate::stop::scoped(stop, || crate::validation::within(scope, || guard("mesh worker", || f(item))))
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
    // The threads run under the caller's validation mode (`crate::validation`), rigor
    // (`crate::rigor`), watch (`crate::watch`), test heal preference, stop token and
    // certified-retry scope (`crate::rigor::CertifiedRetry`): a chamfer over two bodies blends
    // each on its own thread, and a fast failure there is still run again certified (#25210).
    let scope = crate::validation::current();
    let stop = crate::stop::current();
    let watch = crate::watch::current();
    let held_heal = crate::tolerance_heal::held_current();
    let rigor = crate::rigor::rigor();
    let retried = crate::rigor::certified_retry_follows();
    // And the fillet overflow scope (decision 87): a fillet over several bodies rolls past on each
    // body's thread as on the caller's, and the blends that kept an edge on a helper thread count
    // for the caller's scope (its keep-edges retry).
    let overflow = crate::scx::ops::blend::overflow_held();
    // And how equal chamfers close their corners (#14244), for a chamfer over several bodies.
    let corner = crate::scx::ops::blend::chamfer_corner_held();
    // And what two of its chamfers leave of a flat narrower than both (decision 168).
    let meet = crate::scx::ops::blend::chamfers_meet_held();
    // And how a Fillet's rounds end on a curved face that stops at the wall (decision 182).
    let end = crate::scx::ops::blend::round_end_held();
    // And the rules its ends are built by, with what each was built by (decision 206).
    let rules = crate::scx::ops::blend::ends::held();
    // And whether a blend may open a closed cavity (#34666).
    let voids = crate::scx::ops::blend::voids_kept();
    // And whether the work is a second try of work whose result the check refused (#35484).
    let second = crate::rigor::is_second_try();
    let caller = std::thread::current().id();
    let kept_elsewhere = std::sync::atomic::AtomicU64::new(0);
    let one = |item: &T| {
        let _retry = crate::rigor::CertifiedRetry::follows(retried);
        let _corner = crate::chamfer_corner_scope(corner);
        let _meet = crate::chamfers_meet_scope(meet);
        let _end = crate::round_end_scope(end);
        let (r, kept) = crate::scx::ops::blend::within_overflow(overflow, || {
            crate::rigor::with_rigor(rigor, || {
                crate::tolerance_heal::within_held(held_heal, || {
                    crate::watch::scoped(watch.clone(), || {
                        crate::stop::scoped(stop.clone(), || {
                            crate::validation::within(scope.clone(), || {
                                crate::rigor::second_try(second, || {
                                    guard("parallel item", || {
                                        Ok(crate::scx::ops::blend::ends::within(rules.clone(), || {
                                            crate::scx::ops::blend::within_voids(voids, || f(item))
                                        }))
                                    })
                                    .ok()
                                })
                            })
                        })
                    })
                })
            })
        });
        if std::thread::current().id() != caller {
            kept_elsewhere.fetch_add(kept, std::sync::atomic::Ordering::Relaxed);
        }
        r
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let threads = std::thread::available_parallelism().map(usize::from).unwrap_or(1).min(max_threads).min(items.len());
        if threads > 1 {
            let next = AtomicUsize::new(0);
            let work = || {
                let mut done = Vec::new();
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(item) = items.get(i) else { break };
                    done.push((i, one(item)));
                }
                done
            };
            let mut out: Vec<Option<R>> = std::iter::repeat_with(|| None).take(items.len()).collect();
            std::thread::scope(|scope| {
                // A thread that cannot start leaves its share to the others.
                let helpers: Vec<_> = (1..threads).filter_map(|_| kernel_thread("solidcraft-each").spawn_scoped(scope, work).ok()).collect();
                let mut all = work();
                for h in helpers {
                    // `work` never panics (every item runs under the guard).
                    if let Ok(done) = h.join() {
                        all.extend(done);
                    }
                }
                for (i, r) in all {
                    if let Some(slot) = out.get_mut(i) {
                        *slot = r;
                    }
                }
            });
            crate::scx::ops::blend::count_kept_elsewhere(kept_elsewhere.load(std::sync::atomic::Ordering::Relaxed));
            return out;
        }
    }
    let _ = max_threads;
    items.iter().map(one).collect()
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

    /// Kernel work recurses as deep as the kernel's algorithms do on every thread the kernel runs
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

    /// The fillet overflow scope reaches the worker threads (decision 87: each body of a fillet over
    /// several rolls past as the feature says), and is gone from them when the scope is dropped.
    #[test]
    fn map_on_threads_carries_the_fillet_overflow_scope() {
        use crate::FilletOverflow;
        use crate::scx::ops::blend::overflow_held;
        let items: Vec<u32> = (0..64).collect();
        let slow = |_: &u32| {
            std::thread::sleep(std::time::Duration::from_millis(1));
            overflow_held()
        };
        let rolling = crate::fillet_overflow_scope(FilletOverflow::RollPast);
        let out = map_on_threads(&items, 4, slow);
        assert!(out.iter().all(|r| *r == Some(Some(FilletOverflow::RollPast))), "{out:?}");
        drop(rolling);
        assert!(map_on_threads(&items, 4, slow).iter().all(|r| *r == Some(None)));
    }

    /// The chamfer corner scope reaches the worker threads (#14244), and is gone from them when it
    /// is dropped.
    #[test]
    fn map_on_threads_carries_the_chamfer_corner_scope() {
        use crate::ChamferCorner;
        use crate::scx::ops::blend::chamfer_corner_held;
        let items: Vec<u32> = (0..64).collect();
        let slow = |_: &u32| {
            std::thread::sleep(std::time::Duration::from_millis(1));
            chamfer_corner_held()
        };
        let facet = crate::chamfer_corner_scope(ChamferCorner::Facet);
        assert!(map_on_threads(&items, 4, slow).iter().all(|r| *r == Some(ChamferCorner::Facet)));
        drop(facet);
        assert!(map_on_threads(&items, 4, slow).iter().all(|r| *r == Some(ChamferCorner::Mitre)));
    }

    /// The rules a blend's ends are built by reach the worker threads (decision 206), and are gone
    /// from them when the scope is dropped.
    #[test]
    fn map_on_threads_carries_the_end_rules_scope() {
        use crate::{EndRules, EndStyle};
        let items: Vec<u32> = (0..64).collect();
        let slow = |_: &u32| {
            std::thread::sleep(std::time::Duration::from_millis(1));
            crate::scx::ops::blend::ends::held().is_some()
        };
        let held = crate::end_rules_scope(EndRules { all: EndStyle::RunOn, at: Vec::new() });
        assert!(map_on_threads(&items, 4, slow).iter().all(|r| *r == Some(true)));
        drop(held);
        assert!(map_on_threads(&items, 4, slow).iter().all(|r| *r == Some(false)));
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

    /// How two chamfers wider than their flat meet reaches the worker threads (decision 168), and is
    /// gone from them when the scope is dropped.
    #[test]
    fn map_on_threads_carries_the_chamfers_meet_scope() {
        use crate::ChamfersMeet;
        use crate::scx::ops::blend::chamfers_meet_held;
        let items: Vec<u32> = (0..64).collect();
        let slow = |_: &u32| {
            std::thread::sleep(std::time::Duration::from_millis(1));
            chamfers_meet_held()
        };
        let plane = crate::chamfers_meet_scope(ChamfersMeet::OnePlane);
        assert!(map_on_threads(&items, 4, slow).iter().all(|r| *r == Some(ChamfersMeet::OnePlane)));
        drop(plane);
        assert!(map_on_threads(&items, 4, slow).iter().all(|r| *r == Some(ChamfersMeet::Ridge)));
    }

    /// How rounds end on a curved face reaches the worker threads (decision 182), and is gone from them
    /// when the scope is dropped.
    #[test]
    fn map_on_threads_carries_the_round_end_scope() {
        use crate::RoundEnd;
        use crate::scx::ops::blend::round_end_held;
        let items: Vec<u32> = (0..64).collect();
        let slow = |_: &u32| {
            std::thread::sleep(std::time::Duration::from_millis(1));
            round_end_held()
        };
        let tangent = crate::round_end_scope(RoundEnd::Tangent);
        assert!(map_on_threads(&items, 4, slow).iter().all(|r| *r == Some(RoundEnd::Tangent)));
        drop(tangent);
        assert!(map_on_threads(&items, 4, slow).iter().all(|r| *r == Some(RoundEnd::UNSAID)));
    }

    /// Keeping closed cavities closed ([`crate::with_voids_kept`]) reaches the worker threads, and
    /// is gone from them after it.
    #[test]
    fn map_on_threads_carries_the_kept_voids() {
        use crate::scx::ops::blend::voids_kept;
        let items: Vec<u32> = (0..64).collect();
        let slow = |_: &u32| {
            std::thread::sleep(std::time::Duration::from_millis(1));
            voids_kept()
        };
        assert!(crate::with_voids_kept(|| map_on_threads(&items, 4, slow)).iter().all(|r| *r == Some(true)));
        assert!(map_on_threads(&items, 4, slow).iter().all(|r| *r == Some(false)));
    }

    /// A fast feature whose failure is run again certified hands that to its worker threads: a
    /// chamfer over two bodies blends each on its own thread (#25210). (Main's test also checks
    /// that a refusal a worker words by its rigor reaches the feature's scope; the port has no
    /// worded-by-rigor note, its fast refusals are dropped for the certified run as a whole.)
    #[test]
    fn map_on_threads_carries_the_certified_retry_scope() {
        use crate::rigor::{CertifiedRetry, Rigor, with_rigor};
        let items: Vec<u32> = (0..64).collect();
        with_rigor(Rigor::Fast, || {
            let retry = CertifiedRetry::follows(true);
            let out = map_on_threads(&items, 4, |_| {
                std::thread::sleep(std::time::Duration::from_millis(1));
                crate::rigor::certified_retry_follows()
            });
            assert!(out.iter().all(|r| *r == Some(true)), "{out:?}");
            drop(retry);
            // Outside the scope its items are not run again, and the caller's own setting is back.
            assert!(map_on_threads(&items, 4, |_| crate::rigor::certified_retry_follows()).iter().all(|r| *r == Some(false)));
        });
    }
}
