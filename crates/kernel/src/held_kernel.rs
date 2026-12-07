//! A kernel the composition root hands the router ([`register`], [`install`]): its bodies are held
//! in its own form ([`solidcraft_kernel_api::HeldBody`]) and read through the kernel interface
//! alone, so a kernel built outside this tree makes bodies with no type the router names
//! (`docs/design/kernel-layer.md` §12, "Decoupling stages").
//!
//! The router asks the kernel first for each operation it routes this way; one the kernel does
//! not take, or answers with an error or a panic (logged), runs on solidcore as it would with no
//! kernel registered, and is counted ([`fallbacks`]). Builds we ship register none.
//!
//! The choice itself and the counts are kept in the kernel interface
//! ([`solidcraft_kernel_api::asked`]): solidcore's adapter asks the kernel from inside its own
//! operations, and it cannot depend on this crate.

use std::sync::Arc;

use solidcraft_kernel_api::HeldKernel;
pub use solidcraft_kernel_api::asked::{bypassed, fallbacks, register, with};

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
    // asks for them (`loopback::operations_on`).
    #[cfg(feature = "backend-loopback")]
    if solidcraft_kernel_solidcore::loopback::operations_on() {
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME};
        log::info!("{KERNEL_ENV}={NAME} with its operations: the {NAME} kernel makes the bodies it takes; solidcore the rest");
        register(Arc::new(LoopbackKernel));
        return Some(NAME);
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
}
