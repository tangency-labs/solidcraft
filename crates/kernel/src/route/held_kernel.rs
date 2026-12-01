//! A kernel the composition root hands the router ([`register`]): its bodies are held in its own
//! form ([`solidcraft_kernel_api::HeldBody`]) and read through the kernel interface alone, so a
//! kernel built outside this tree makes bodies with no type the router names
//! (`docs/design/kernel-layer.md` §12, "Decoupling stages").
//!
//! The router asks the kernel first for each operation it routes this way; one the kernel does
//! not take (`None`), or answers with an error or a panic (logged), runs on solidcore as it would
//! with no kernel registered. Builds we ship register none.

use std::cell::RefCell;
use std::sync::{Arc, PoisonError, RwLock};

use solidcraft_kernel_api::{BackendError, HeldKernel};

static REGISTERED: RwLock<Option<Arc<dyn HeldKernel>>> = RwLock::new(None);

thread_local! {
    static SCOPED: RefCell<Option<Arc<dyn HeldKernel>>> = const { RefCell::new(None) };
}

/// Registers `kernel` for the whole program: from now on the router asks it first for the
/// operations it takes. The composition root calls this once, at start.
pub fn register(kernel: Arc<dyn HeldKernel>) {
    *REGISTERED.write().unwrap_or_else(PoisonError::into_inner) = Some(kernel);
}

/// `f` run with `kernel` asked first on this thread only, whatever is registered: for a test, or
/// work that compares kernels side by side. The thread's earlier choice comes back after, even
/// when `f` panics.
pub fn with<R>(kernel: Arc<dyn HeldKernel>, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<Arc<dyn HeldKernel>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0.take();
            SCOPED.with(|s| *s.borrow_mut() = before);
        }
    }
    let _restore = Restore(SCOPED.with(|s| s.borrow_mut().replace(kernel)));
    f()
}

/// The kernel asked first on this thread: the one [`with`] set, else the registered one.
fn active() -> Option<Arc<dyn HeldKernel>> {
    SCOPED.with(|s| s.borrow().clone()).or_else(|| REGISTERED.read().unwrap_or_else(PoisonError::into_inner).clone())
}

/// The active kernel's answer to `ask`, `what` naming the operation: `None` when no kernel is
/// active, it does not take the operation, or it fails or panics (logged): the caller then runs
/// solidcore's.
pub(crate) fn run<T>(what: &str, ask: impl FnOnce(&dyn HeldKernel) -> Option<Result<T, BackendError>>) -> Option<T> {
    let kernel = active()?;
    match crate::guard(what, || ask(&*kernel).transpose().map_err(crate::KernelError::from)) {
        Ok(Some(made)) => Some(made),
        Ok(None) => None,
        Err(e) => {
            log::warn!("{what}: the kernel {} failed ({e}); solidcore runs it", kernel.backend());
            None
        }
    }
}
