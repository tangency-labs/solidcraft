//! The router's runtime ([`solidcraft_kernel_api::runtime::Runtime`]), as
//! `solidcraft_kernel::runtime`: the cancel token the kernel's work polls, for work outside the
//! kernel that stops with it (a sketch solve), and the code of the kernel's last failed call.

use solidcraft_kernel_api::OpKind;
#[cfg(feature = "solidcore")]
use solidcraft_kernel_api::runtime::Runtime;

pub use solidcraft_kernel_api::runtime::{ErrorClass, FailureCode};

#[cfg(not(feature = "solidcore"))]
use crate::stub::Stub;
use crate::{Which, which};
#[cfg(feature = "solidcore")]
use solidcraft_kernel_solidcore::backend::Solidcore;

/// The kernel whose runtime this is.
#[cfg(feature = "solidcore")]
fn kernel() -> Solidcore {
    match which(OpKind::Runtime) {
        Which::Solidcore => Solidcore,
    }
}

/// The stub kernel, whose runtime this is in the stub build.
#[cfg(not(feature = "solidcore"))]
fn kernel() -> Stub {
    match which(OpKind::Runtime) {
        Which::Stub => Stub,
    }
}

/// A shared, cooperative stop: clones share it, cancelling any clone stops every one, and work
/// polls it at points fixed by the work itself, never by a clock.
#[derive(Clone, Debug, Default)]
pub struct CancelToken(TokenForm);

#[cfg(feature = "solidcore")]
type TokenForm = <Solidcore as Runtime>::CancelToken;
#[cfg(not(feature = "solidcore"))]
type TokenForm = crate::stub::Token;

impl CancelToken {
    /// A token that is not cancelled.
    #[must_use]
    pub fn new() -> Self {
        CancelToken(kernel().new_token())
    }

    /// A token that counts its polls and is cancelled from its `n`-th on (0 or 1: from the
    /// first). Clones share the count.
    #[must_use]
    pub fn after_polls(n: u64) -> Self {
        CancelToken(kernel().token_after_polls(n))
    }

    /// Cancels this token and every clone of it.
    pub fn cancel(&self) {
        kernel().cancel(&self.0);
    }

    /// Whether the token is cancelled. A token that counts its polls counts this one.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        kernel().is_cancelled(&self.0)
    }

    /// A token cancelled when this one or `other` is. Cancelling it cancels this one, not `other`.
    #[must_use]
    pub fn either(&self, other: &CancelToken) -> CancelToken {
        CancelToken(kernel().either(&self.0, &other.0))
    }
}

/// Runs `f`, work that calls the kernel and may refuse its input, guarded as the kernel guards
/// its own calls: a refusal comes back as it is (the inner `Err`) and is this call's failure, its
/// failure code ([`take_failure_code`]) naming `call` with `kind` for the refusal; a panic in `f`
/// comes back as the kernel's error.
///
/// # Errors
/// The kernel's error for a panic in `f`.
pub fn guarded_refusable<T, R: std::fmt::Display>(
    call: &'static str,
    kind: &'static str,
    f: impl FnOnce() -> Result<T, R>,
) -> crate::Result<Result<T, R>> {
    kernel().guarded_refusable(call, kind, f)
}

/// The cancel token over the kernel's work on this thread (`crate::Stop::within`), for work
/// outside the kernel that stops with it (a sketch solve). None outside such work.
#[must_use]
pub fn stop_token() -> Option<CancelToken> {
    kernel().stop_token().map(CancelToken)
}

/// The code of the last kernel call that failed on this thread, taken: the next ask gives None
/// until another call fails, and a call that succeeds clears it.
#[must_use]
pub fn take_failure_code() -> Option<FailureCode> {
    kernel().take_failure_code()
}

/// `f` over `items`, results in item order (`None` where an item panicked), on up to
/// `max_threads` threads that run under this thread's rigor, watch and the kernel's other
/// thread settings. The result families the items used are marked on this thread, as if it had done
/// the work itself, also those of an item that failed ([`crate::result_versions`]). The build
/// without solidcore runs the items in turn on this thread.
#[cfg_attr(not(feature = "solidcore"), allow(unused_variables))]
pub fn map_on_threads<T: Sync, R: Send>(items: &[T], max_threads: usize, f: impl Fn(&T) -> R + Sync) -> Vec<Option<R>> {
    let used = crate::result_versions::Shared::default();
    let one = |item: &T| used.keep(|| f(item));
    let out = match which(OpKind::Runtime) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => solidcraft_kernel_solidcore::map_on_threads(items, max_threads, one),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => items.iter().map(|item| std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| one(item))).ok()).collect(),
    };
    used.land();
    out
}

/// Stops the kernel calls of work nobody waits for any more (a design that closed, a dialog
/// cancelled): work runs [`Stop::within`] its token, and once it is stopped, kernel operations
/// under it refuse to start or stop at their next check. solidcore's, in the build with it.
#[cfg(feature = "solidcore")]
pub use solidcraft_kernel_solidcore::Stop;

/// The stub build's stop: a shared flag. No kernel work runs here to stop, so the work within it
/// runs as it is.
#[cfg(not(feature = "solidcore"))]
#[derive(Clone, Debug, Default)]
pub struct Stop(CancelToken);

#[cfg(not(feature = "solidcore"))]
impl Stop {
    /// A stop not stopped.
    #[must_use]
    pub fn new() -> Stop {
        Stop::default()
    }

    /// Stops it, now and from now on, for every clone.
    pub fn stop(&self) {
        self.0.cancel();
    }

    /// Whether it was stopped.
    #[must_use]
    pub fn is_stopped(&self) -> bool {
        self.0.is_cancelled()
    }

    /// Runs `f` under this stop. The stub build runs no kernel work, so `f` runs as it is.
    pub fn within<R>(&self, f: impl FnOnce() -> R) -> R {
        f()
    }
}

/// `f` on one thread, for work beside what a person does. The build without solidcore starts none.
#[cfg(not(feature = "solidcore"))]
pub fn alone<R: Send>(f: impl FnOnce() -> R + Send) -> R {
    f()
}

/// Whether this thread's work is to start no others ([`alone`]).
#[cfg(not(feature = "solidcore"))]
#[must_use]
pub fn is_alone() -> bool {
    true
}

/// `f` on every item as [`map_on_threads`] runs it, the results dropped.
pub fn for_each_on_threads<T: Sync>(items: &[T], max_threads: usize, f: impl Fn(&T) + Sync) {
    let _ = map_on_threads(items, max_threads, f);
}

/// A thread named `name` for kernel work (an operation, an evaluation, a mesh), with the stack the
/// kernel asks for. The build without solidcore asks for no stack of its own.
pub fn kernel_thread(name: &str) -> std::thread::Builder {
    match which(OpKind::Runtime) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => solidcraft_kernel_solidcore::kernel_thread(name),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => std::thread::Builder::new().name(name.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the items used is marked on the thread that shared them out, beside what it had marked
    /// before: also what an item that failed, one that panicked and one inside another used. No item
    /// sees the marks of another, or of that thread.
    #[test]
    fn the_families_items_used_are_marked_on_the_calling_thread() {
        use crate::result_versions::{Family, mark_family, take_used};
        let _ = take_used();
        mark_family(Family::Make);
        let out = map_on_threads(&[Family::Boolean, Family::Blend, Family::Offset, Family::Split], 4, |&family| {
            let clean = take_used().is_empty();
            mark_family(family);
            match family {
                Family::Blend => Err("refused"),
                Family::Offset => panic!("an item that panics"),
                Family::Split => {
                    for_each_on_threads(&[Family::Sketch], 1, |&f| mark_family(f));
                    Ok(clean)
                }
                _ => Ok(clean),
            }
        });
        assert_eq!(out, [Some(Ok(true)), Some(Err("refused")), None, Some(Ok(true))]);
        let used: Vec<_> = take_used().families().collect();
        assert_eq!(used, [Family::Make, Family::Boolean, Family::Blend, Family::Offset, Family::Split, Family::Sketch]);
    }

    /// A box built on a helper thread is marked on the thread that shared the work out. Each of the two
    /// items waits for the other to start, so one of them is on a helper thread, and only that one builds.
    #[cfg(feature = "solidcore")]
    #[test]
    fn a_box_built_on_a_helper_thread_is_marked_on_the_calling_thread() {
        use crate::result_versions::{Family, take_used};
        use cad_values::Vec3;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::{Duration, Instant};
        if std::thread::available_parallelism().map_or(1, usize::from) < 2 {
            return;
        }
        let _ = take_used();
        let caller = std::thread::current().id();
        let started = AtomicUsize::new(0);
        let built = map_on_threads(&[0, 1], 2, |_| {
            started.fetch_add(1, Ordering::SeqCst);
            let since = Instant::now();
            while started.load(Ordering::SeqCst) < 2 {
                assert!(since.elapsed() < Duration::from_secs(30), "the other item never started");
                std::thread::sleep(Duration::from_millis(1));
            }
            let helper = std::thread::current().id() != caller;
            if helper {
                crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 1.0)).unwrap();
            }
            helper
        });
        assert_eq!(built.iter().filter(|b| **b == Some(true)).count(), 1, "one item on a helper thread: {built:?}");
        assert!(take_used().has(Family::Make), "the box's mark is lost with the helper thread");
    }

    /// Cancelling `either` stops it and the token it was made from, never the other one; a
    /// counting token turns cancelled at its `n`-th poll.
    #[test]
    fn tokens_cancel_as_the_kernels_do() {
        let (a, b) = (CancelToken::new(), CancelToken::new());
        let both = a.either(&b);
        assert!(!both.is_cancelled());
        b.cancel();
        assert!(both.is_cancelled() && !a.is_cancelled());
        let c = CancelToken::new();
        let joined = c.either(&a);
        joined.cancel();
        assert!(c.is_cancelled() && !a.is_cancelled());
        let counted = CancelToken::after_polls(3);
        assert_eq!([counted.is_cancelled(), counted.is_cancelled(), counted.is_cancelled()], [false, false, true]);
        assert!(stop_token().is_none(), "no work runs on this thread");
    }
}
