//! A second kernel compiled in beside solidcore, for measurement: which kernel runs the
//! operations Open CASCADE takes (`docs/design/kernel-layer.md` §3, §8). The router's choice; the
//! exchange that takes a body there and back as the record is the adapter's
//! (`solidcraft_kernel_solidcore::occt_exchange`).
//!
//! Only builds with the `backend-occt` feature have this module, and no build we ship turns it
//! on (`docs/kernel-support.md`). Without it the router is solidcore alone, and every call is
//! the call made before the router.
//!
//! With it, an operation goes to Open CASCADE when it is chosen ([`kernel`]) and takes the
//! operation; one it doesn't take, or answers with an error but a stop, runs on solidcore as it
//! would without the feature, logged and counted ([`fell_back`]).
//!
//! `SOLIDCRAFT_KERNEL=solidcore` keeps every operation on solidcore in such a build, and
//! [`set_kernel`] changes the choice while the program runs, so one build can compare both.

use std::sync::atomic::{AtomicU8, Ordering};

pub use solidcraft_kernel_solidcore::occt_exchange::{fell_back, occt_version};

/// Which kernel a build with another kernel compiled in sends the operations that kernel takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kernel {
    /// Every operation on solidcore, as in a build without the feature.
    Solidcore,
    /// The operations Open CASCADE takes on Open CASCADE, the rest on solidcore.
    Occt,
}

impl Kernel {
    /// The kernel's name, as `SOLIDCRAFT_KERNEL` spells it.
    pub const fn name(self) -> &'static str {
        match self {
            Kernel::Solidcore => "solidcore",
            Kernel::Occt => "occt",
        }
    }
}

const UNREAD: u8 = 0;
const SOLIDCORE: u8 = 1;
const OCCT: u8 = 2;
// An explicit override can leave geometry from an earlier choice alive in the process.
const EXPLICIT_CHOICE: u8 = 4;

static CHOICE: AtomicU8 = AtomicU8::new(UNREAD);

/// The kernel chosen: [`set_kernel`]'s, else `SOLIDCRAFT_KERNEL`'s, else Open CASCADE (the build
/// asked for it). An unknown name is logged and ignored.
pub fn kernel() -> Kernel {
    match CHOICE.load(Ordering::Relaxed) & !EXPLICIT_CHOICE {
        SOLIDCORE => Kernel::Solidcore,
        OCCT => Kernel::Occt,
        _ => {
            let chosen = match std::env::var("SOLIDCRAFT_KERNEL").ok().as_deref().map(str::trim) {
                Some("solidcore") => Kernel::Solidcore,
                None | Some("" | "occt") => Kernel::Occt,
                Some(other) => {
                    log::warn!("SOLIDCRAFT_KERNEL={other}: no such kernel in this build (solidcore, occt); using occt");
                    Kernel::Occt
                }
            };
            // A racing first read chooses the same, unless set_kernel came first: keep that.
            let _ = CHOICE.compare_exchange(UNREAD, code(chosen), Ordering::Relaxed, Ordering::Relaxed);
            kernel()
        }
    }
}

/// Chooses the kernel from now on, for every thread. Persistent geometry caches are
/// no longer trusted in this process: previously evaluated models may still be alive.
pub fn set_kernel(k: Kernel) {
    CHOICE.store(code(k) | EXPLICIT_CHOICE, Ordering::Relaxed);
}

/// The fixed process backend, if no experimental runtime override has been used.
pub(crate) fn cache_kernel() -> Option<Kernel> {
    let _ = kernel();
    match CHOICE.load(Ordering::Relaxed) {
        SOLIDCORE => Some(Kernel::Solidcore),
        OCCT => Some(Kernel::Occt),
        _ => None,
    }
}

/// Held by every test that chooses a kernel: the choice is the process's, so two such tests
/// running at once would change each other's choice.
#[cfg(test)]
pub(crate) fn choosing() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

const fn code(k: Kernel) -> u8 {
    match k {
        Kernel::Solidcore => SOLIDCORE,
        Kernel::Occt => OCCT,
    }
}

/// `run` (an operation on Open CASCADE, through the adapter's exchange) when Open CASCADE is
/// chosen, else `None`: solidcore runs it.
pub(crate) fn asked<T>(run: impl FnOnce() -> Option<T>) -> Option<T> {
    if kernel() == Kernel::Occt { run() } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_choice_can_change_while_the_program_runs() {
        let _chosen = choosing();
        set_kernel(Kernel::Solidcore);
        assert_eq!(kernel(), Kernel::Solidcore);
        assert!(cache_kernel().is_none());
        assert!(asked(|| Some(())).is_none(), "solidcore runs it");
        set_kernel(Kernel::Occt);
        assert_eq!(kernel(), Kernel::Occt);
        assert!(cache_kernel().is_none());
        assert!(asked(|| Some(())).is_some(), "Open CASCADE is asked");
    }

    #[test]
    fn kernels_are_named_as_the_variable_spells_them() {
        assert_eq!(Kernel::Solidcore.name(), "solidcore");
        assert_eq!(Kernel::Occt.name(), "occt");
    }
}
