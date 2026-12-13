//! The stub build's process-level kernel calls, under the solidcore build's names: the guard and
//! crash checks around a native call, the worker pools kernel jobs run on, the machine's memory a
//! job may take, a work limit, the kernel's start, and its time in a command (`profile`) and
//! random robustness checks (`fuzz`). The stub runs no native call, so nothing is guarded or in
//! flight and every crash check refuses; jobs run one after another on the calling thread.

use super::NO_KERNEL;
use crate::{KernelError, Result};

/// Independent kernel jobs, each answered in order: the stub has no worker pools, so they run on
/// this thread one after another, whatever `max_threads` allows.
pub fn map_with_local_pools<T: Sync, R: Send>(items: &[T], max_threads: usize, f: impl Fn(&T) -> Result<R> + Sync) -> Vec<Result<R>> {
    let _ = max_threads;
    items.iter().map(f).collect()
}

/// The memory a kernel job may take: `None`, as where the platform cannot report it (the stub
/// runs no kernel job to size).
#[must_use]
pub fn available_memory_bytes() -> Option<u64> {
    None
}

/// Whether this thread is inside a guarded native call: the stub makes none.
#[must_use]
pub fn guarded() -> bool {
    false
}

/// The native kernel call running right now, for crash reports: none in the stub build.
#[must_use]
pub fn native_call_in_flight() -> Option<String> {
    None
}

/// Whether this thread is one of the kernel's pool workers: the stub has no pool.
#[must_use]
pub fn on_pool_thread() -> bool {
    false
}

/// Run `f` with a limit on its kernel work: the stub does none, so the limit never stops it.
/// Returns `f`'s answer and `false` (the limit did not stop it).
pub fn within_polls<R>(polls: u64, f: impl FnOnce() -> R) -> (R, bool) {
    let _ = polls;
    (f(), false)
}

/// Start the kernel: the stub has none to start.
pub fn start() {}

/// Where the record of held bodies was read, and one line that read it: kernel-api's values.
pub use solidcraft_kernel_api::held::{RecordReadSite, RecordReads};

/// Where the record of held bodies was read: the stub makes no body's record, so none.
#[must_use]
pub fn record_reads() -> solidcraft_kernel_api::held::RecordReads {
    solidcraft_kernel_api::held::RecordReads::default()
}

/// The crash-report check of a panic inside a native call: refused, as the stub makes none.
///
/// # Errors
/// Always, in the stub build.
pub fn crash_test() -> Result<()> {
    Err(KernelError::Failed(format!("crash test: {NO_KERNEL}")))
}

/// The crash-report check of a panic on a kernel worker: refused, as the stub has none.
///
/// # Errors
/// Always, in the stub build.
#[doc(hidden)]
pub fn crash_test_worker_panic(message: &str) -> Result<()> {
    let _ = message;
    Err(KernelError::Failed(format!("crash test: {NO_KERNEL}")))
}

/// [`crash_test_worker_panic`], outside the guard: refused, as the stub has no worker.
///
/// # Errors
/// Always, in the stub build.
#[doc(hidden)]
pub fn crash_test_worker_panic_raw(message: &str) -> Result<()> {
    let _ = message;
    Err(KernelError::Failed(format!("crash test: {NO_KERNEL}")))
}

/// Whether `err` is a refusal by the kernel's check of a result alone: the stub checks none.
#[must_use]
pub fn is_result_only_check_refusal(err: &KernelError) -> bool {
    let _ = err;
    false
}

/// The kernel's time in a command, as `solidcraft_kernel::profile`: the stub spends none.
pub mod profile {
    pub use solidcraft_kernel_api::profile::KernelTimes;

    /// Run `f`, and the kernel time it spent: none in the stub build.
    pub fn capture<T>(f: impl FnOnce() -> T) -> (T, KernelTimes) {
        (f(), KernelTimes::default())
    }

    /// Count kernel time spent on other threads for this thread's capture: the stub counts none.
    pub fn credit(times: KernelTimes) {
        let _ = times;
    }
}

/// Robustness checks on random inputs, as `solidcraft_kernel::fuzz`: the generator and the
/// primitives are kernel-api's; the stub builds no primitive, so every boolean check is an error.
pub mod fuzz {
    pub use solidcraft_kernel_api::fuzz::{BoolCase, Rng, Shape, boolean_shapes};

    use super::NO_KERNEL;

    /// The boolean check of seed `seed`'s primitives: an error, as the stub builds none.
    #[must_use]
    pub fn boolean_case(seed: u64) -> BoolCase {
        let (a, b) = boolean_shapes(seed);
        BoolCase { seed, a, b, outcome: "error".into(), detail: format!("a primitive could not be built: {NO_KERNEL}") }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stub_runs_jobs_in_order_and_guards_nothing() {
        let doubled = map_with_local_pools(&[1, 2, 3], 8, |x| Ok(x * 2));
        assert_eq!(doubled.into_iter().collect::<Result<Vec<_>>>(), Ok(vec![2, 4, 6]));
        assert_eq!(within_polls(1, || 7), (7, false));
        assert!(!guarded() && !on_pool_thread() && native_call_in_flight().is_none() && available_memory_bytes().is_none());
        assert!(crash_test().is_err() && crash_test_worker_panic("x").is_err() && crash_test_worker_panic_raw("x").is_err());
        assert!(!is_result_only_check_refusal(&KernelError::Failed(NO_KERNEL.into())));
        assert_eq!(profile::capture(|| 5), (5, profile::KernelTimes::default()));
        let case = fuzz::boolean_case(1);
        assert_eq!(case.outcome, "error");
        let (a, b) = fuzz::boolean_shapes(1);
        assert_eq!((format!("{:?}", case.a), format!("{:?}", case.b)), (format!("{a:?}"), format!("{b:?}")));
    }
}
