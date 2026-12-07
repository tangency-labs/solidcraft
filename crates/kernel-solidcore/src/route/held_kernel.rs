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
    static BYPASSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Registers `kernel` for the whole program: from now on the router asks it first for the
/// operations it takes. The composition root calls this once, at start.
pub fn register(kernel: Arc<dyn HeldKernel>) {
    *REGISTERED.write().unwrap_or_else(PoisonError::into_inner) = Some(kernel);
}

/// The environment variable that names the kernel a run asks first, as for the loopback and
/// Open CASCADE builds (`SOLIDCRAFT_KERNEL=probe`, say).
pub const KERNEL_ENV: &str = "SOLIDCRAFT_KERNEL";

/// The kernels the router itself handles by name, never registered: solidcore (the default),
/// and the loopback and Open CASCADE of builds with those features.
const BUILT_IN: &[&str] = &["solidcore", "loopback", "occt"];

/// Of the kernels a binary is built with (`compiled`), the one `name` asks for; `None` for no
/// name, a kernel the router handles itself ([`BUILT_IN`]), or one this binary does not have.
pub fn choose(name: Option<&str>, compiled: &[Arc<dyn HeldKernel>]) -> Option<Arc<dyn HeldKernel>> {
    let name = name.map(str::trim).filter(|n| !n.is_empty() && !BUILT_IN.contains(n))?;
    compiled.iter().find(|k| k.backend().0 == name).cloned()
}

/// The composition root's one call: of the kernels this binary is built with (`compiled`, none
/// in the builds we ship), registers the one [`KERNEL_ENV`] names, and says which. A name this
/// binary has no kernel for is logged and solidcore runs every operation.
pub fn install(compiled: Vec<Arc<dyn HeldKernel>>) -> Option<&'static str> {
    // The loopback's operations, asked first as a registered kernel's are, when a measurement
    // asks for them (`crate::loopback::operations_on`).
    #[cfg(feature = "backend-loopback")]
    if crate::loopback::operations_on() {
        log::info!("{KERNEL_ENV}={0} with its operations: the {0} kernel makes the bodies it takes; solidcore the rest", crate::loopback::NAME);
        register(Arc::new(crate::loopback::LoopbackKernel));
        return Some(crate::loopback::NAME);
    }
    let name = std::env::var(KERNEL_ENV).ok();
    match choose(name.as_deref(), &compiled) {
        Some(kernel) => {
            let chosen = kernel.backend().0;
            log::info!("{KERNEL_ENV}={chosen}: the kernel {chosen} makes the bodies it takes; solidcore the rest");
            register(kernel);
            Some(chosen)
        }
        None => {
            if let Some(name) = name.as_deref().map(str::trim).filter(|n| !n.is_empty() && !BUILT_IN.contains(n)) {
                let have: Vec<&str> = compiled.iter().map(|k| k.backend().0).collect();
                log::warn!("{KERNEL_ENV}={name}: this build has no such kernel (it has {have:?}); solidcore runs every operation");
            }
            None
        }
    }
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
/// for a kernel built on solidcore's own operations (the loopback) to run one without being
/// asked for it again. The thread's earlier state comes back after, even when `f` panics.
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
fn active() -> Option<Arc<dyn HeldKernel>> {
    if BYPASSED.with(std::cell::Cell::get) {
        return None;
    }
    SCOPED.with(|s| s.borrow().clone()).or_else(|| REGISTERED.read().unwrap_or_else(PoisonError::into_inner).clone())
}

/// The kernel registered for the whole program ([`register`]), whatever a thread set with
/// [`with`]: its name and version, for what a report records.
pub(crate) fn registered() -> Option<(solidcraft_kernel_api::BackendId, Option<String>)> {
    REGISTERED.read().unwrap_or_else(PoisonError::into_inner).as_ref().map(|k| (k.backend(), k.version()))
}

/// The active kernel's name: the one [`with`] set on this thread, else the registered one.
pub(crate) fn active_backend() -> Option<solidcraft_kernel_api::BackendId> {
    active().map(|k| k.backend())
}

/// The continuity orders the active kernel builds for `by`; `None` when solidcore is the kernel.
pub(crate) fn active_continuity_levels(by: solidcraft_kernel_api::Construction) -> Option<solidcraft_kernel_api::ContinuityLevels> {
    active().map(|k| k.continuity_levels(by))
}

/// [`active_continuity_levels`] with the kernel's name, for a refusal that names it.
pub(crate) fn active_kernel_levels(by: solidcraft_kernel_api::Construction) -> Option<(String, solidcraft_kernel_api::ContinuityLevels)> {
    active().map(|k| (k.backend().to_string(), k.continuity_levels(by)))
}

/// The active kernel's answer to `ask`, `what` naming the operation, asked only where the
/// operation is the kernel's to make (its own bodies, or none). `None` when no kernel is active;
/// when it does not take the operation, or fails or panics (logged), solidcore runs it and the
/// fallback is counted ([`fallbacks`]).
pub(crate) fn run<T>(what: &str, ask: impl FnOnce(&dyn HeldKernel) -> Option<Result<T, BackendError>>) -> Option<T> {
    let kernel = active()?;
    match crate::guard(what, || ask(&*kernel).transpose().map_err(crate::KernelError::from)) {
        Ok(Some(made)) => Some(made),
        Ok(None) => {
            fell_back(&format!("{what}: {} does not take it", kernel.backend()));
            None
        }
        Err(e) => {
            log::warn!("{what}: the kernel {} failed ({e}); solidcore runs it", kernel.backend());
            fell_back(&format!("{what}: {} failed", kernel.backend()));
            None
        }
    }
}

static FALLBACKS: std::sync::Mutex<std::collections::BTreeMap<String, u64>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

/// Counts one fallback to solidcore, by what it was: an operation the active kernel did not
/// take, or solidcore's own operation reading the record of a body another kernel holds
/// ([`crate::Body`]'s op internals). The first of each kind is logged; [`fallbacks`] reports all.
pub(crate) fn fell_back(what: &str) {
    let mut all = FALLBACKS.lock().unwrap_or_else(PoisonError::into_inner);
    let count = all.entry(what.to_owned()).or_insert(0);
    if *count == 0 {
        log::info!("fell back to solidcore: {what}");
    }
    *count += 1;
}

/// Every fallback to solidcore since the program started ([`fell_back`]), by kind, with how many
/// times: what a run with another kernel registered reports, so no operation falls back
/// unseen.
pub fn fallbacks() -> Vec<(String, u64)> {
    FALLBACKS.lock().unwrap_or_else(PoisonError::into_inner).iter().map(|(k, &n)| (k.clone(), n)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_kernel_api::BackendId;

    #[derive(Debug)]
    struct Named(&'static str);

    impl HeldKernel for Named {
        fn backend(&self) -> BackendId {
            BackendId(self.0)
        }
    }

    /// The orders a construction offers come from the active kernel. A kernel that says nothing
    /// builds up to tangent (G1), so a dialog offers G0 and G1. A saved order it does not build
    /// goes to solidcore, counted as a fallback; one solidcore does not build either is refused,
    /// naming the kernel and the order. With no kernel active it is solidcore's table.
    #[test]
    fn continuity_levels_come_from_the_active_kernel() {
        use crate::{Builds, BuiltBy, Construction, Continuity};
        assert_eq!(Construction::Bridge.offered().last(), Some(&Continuity::G3), "solidcore's table");
        with(Arc::new(Named("probe")), || {
            assert_eq!(Construction::Bridge.offered(), [Continuity::G0, Continuity::G1]);
            assert_eq!(Construction::Match.offered(), [Continuity::G1]);
            assert!(Continuity::G1.built_by(Construction::Bridge).is_ok());
            assert!(Continuity::G3.built_by(Construction::Bridge).is_ok(), "solidcore builds it");
            assert!(fallbacks().iter().any(|(what, _)| what.contains("at g3: probe does not build it")), "{:?}", fallbacks());
            let refused = Continuity::G4.built_by(Construction::Bridge).err().map(|e| e.to_string()).unwrap_or_default();
            assert!(refused.contains("probe") && refused.contains("g4") && refused.contains("not supported yet"), "{refused}");
        });
    }

    /// The composition root picks the kernel the environment names from those it is built with;
    /// solidcore's own names and names it has no kernel for pick none.
    #[test]
    fn the_named_compiled_kernel_is_chosen() {
        let compiled: Vec<Arc<dyn HeldKernel>> = vec![Arc::new(Named("probe")), Arc::new(Named("other"))];
        let pick = |name: Option<&str>| choose(name, &compiled).map(|k| k.backend().0);
        assert_eq!(pick(Some("probe")), Some("probe"));
        assert_eq!(pick(Some(" other ")), Some("other"));
        for none in [None, Some(""), Some("solidcore"), Some("loopback"), Some("occt"), Some("missing")] {
            assert_eq!(pick(none), None, "{none:?}");
        }
        assert!(choose(Some("probe"), &[]).is_none(), "a build with no kernels compiled in picks none");
    }

    /// A report names the route: "all solidcore" when nothing else makes bodies, with
    /// solidcore's version, and a registered kernel by name and version (or "unknown").
    #[test]
    fn a_report_names_the_kernels_route() {
        let route = crate::kernel_route();
        assert_eq!(route.versions.get("solidcore").map(String::as_str), Some(env!("CARGO_PKG_VERSION")));
        if crate::active_backend() == "solidcore" && registered().is_none() {
            assert_eq!(route.route, "all solidcore");
            assert_eq!(route.line(), format!("Kernel: all solidcore (solidcore {})", env!("CARGO_PKG_VERSION")));
        }
        assert_eq!(
            serde_json::to_value(&route).unwrap(),
            serde_json::json!({"route": route.route, "versions": route.versions}),
            "a report's JSON names the route and the versions"
        );
    }
}
