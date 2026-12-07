//! The kernel asked first ([`active`]) and the count of operations that fell back to the kernel
//! we ship ([`fell_back`]): the one piece of state the router and the adapters share
//! (`docs/design/kernel-layer.md` §12, step 10).
//!
//! The router (`crates/kernel`'s `held_kernel`) chooses and registers the kernel; an adapter asks
//! it from inside its own operations (a body another kernel holds, met mid-operation), and an
//! adapter cannot depend on the router, which depends on it. So the slot lives here, beside the
//! interface both name, and holds nothing but the choice and the counts.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use crate::HeldKernel;

static REGISTERED: RwLock<Option<Arc<dyn HeldKernel>>> = RwLock::new(None);

static FALLBACKS: Mutex<BTreeMap<String, u64>> = Mutex::new(BTreeMap::new());

thread_local! {
    static SCOPED: RefCell<Option<Arc<dyn HeldKernel>>> = const { RefCell::new(None) };
    static BYPASSED: Cell<bool> = const { Cell::new(false) };
}

/// Registers `kernel` for the whole program: from now on it is asked first for the operations it
/// takes. The composition root calls this once, at start, through the router.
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

/// `f` run with no kernel asked first on this thread, whatever is registered or [`with`] set:
/// for a kernel built on the shipped kernel's own operations (the loopback) to run one without
/// being asked for it again. The thread's earlier state comes back after, even when `f` panics.
pub fn bypassed<R>(f: impl FnOnce() -> R) -> R {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0;
            BYPASSED.with(|b| b.set(before));
        }
    }
    let _restore = Restore(BYPASSED.with(|b| b.replace(true)));
    f()
}

/// The kernel asked first on this thread: none while [`bypassed`], else the one [`with`] set,
/// else the registered one.
pub fn active() -> Option<Arc<dyn HeldKernel>> {
    if BYPASSED.with(Cell::get) {
        return None;
    }
    SCOPED.with(|s| s.borrow().clone()).or_else(|| REGISTERED.read().unwrap_or_else(PoisonError::into_inner).clone())
}

/// The kernel registered for the whole program ([`register`]), whatever a thread set with
/// [`with`]: what a report records.
pub fn registered() -> Option<Arc<dyn HeldKernel>> {
    REGISTERED.read().unwrap_or_else(PoisonError::into_inner).clone()
}

/// Counts one fallback to the kernel we ship, by what it was: an operation the active kernel did
/// not take, or the shipped kernel's own operation reading the record of a body another kernel
/// holds. True for the first of its kind, which the caller logs; [`fallbacks`] reports all.
pub fn fell_back(what: &str) -> bool {
    let mut all = FALLBACKS.lock().unwrap_or_else(PoisonError::into_inner);
    let count = all.entry(what.to_owned()).or_insert(0);
    *count += 1;
    *count == 1
}

/// Every fallback since the program started ([`fell_back`]), by kind, with how many times: what
/// a run with another kernel registered reports, so no operation falls back unseen.
pub fn fallbacks() -> Vec<(String, u64)> {
    FALLBACKS.lock().unwrap_or_else(PoisonError::into_inner).iter().map(|(k, &n)| (k.clone(), n)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BackendId;

    #[derive(Debug)]
    struct Named(&'static str);

    impl HeldKernel for Named {
        fn backend(&self) -> BackendId {
            BackendId(self.0)
        }
    }

    fn active_name() -> Option<&'static str> {
        active().map(|k| k.backend().0)
    }

    /// A scoped kernel is asked on its thread only while `with` runs, and `bypassed` asks none,
    /// both restoring the earlier state after.
    #[test]
    fn scoped_and_bypassed_restore_the_earlier_choice() {
        assert_eq!(active_name(), None);
        with(Arc::new(Named("probe")), || {
            assert_eq!(active_name(), Some("probe"));
            bypassed(|| assert_eq!(active_name(), None));
            assert_eq!(active_name(), Some("probe"));
            with(Arc::new(Named("inner")), || assert_eq!(active_name(), Some("inner")));
            assert_eq!(active_name(), Some("probe"));
        });
        assert_eq!(active_name(), None);
    }

    /// The first fallback of a kind says so (the caller logs it once); all are counted.
    #[test]
    fn fallbacks_count_every_one_and_flag_the_first() {
        let what = "asked::tests: an operation the probe does not take";
        assert!(fell_back(what));
        assert!(!fell_back(what));
        assert_eq!(fallbacks().into_iter().find(|(k, _)| k == what).map(|(_, n)| n), Some(2));
    }
}
