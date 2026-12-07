//! The adapter's side of a kernel the composition root registers (`crates/kernel`'s
//! `held_kernel`): its bodies are held in its own form ([`solidcraft_kernel_api::HeldBody`]) and
//! read through the kernel interface alone, so a kernel built outside this tree makes bodies with
//! no type the router names (`docs/design/kernel-layer.md` §12, "Decoupling stages").
//!
//! The router chooses and registers the kernel, and asks it first for each operation it routes;
//! the choice and the fallback counts live in the kernel interface
//! ([`solidcraft_kernel_api::asked`]), because solidcore's operations count from inside (a body
//! another kernel holds, met mid-operation) and this crate cannot depend on the router. What is
//! left here is that count ([`fell_back`]) and the kernel a report names ([`registered`]). Builds
//! we ship register none.

#[cfg(feature = "backend-loopback")]
pub(crate) use solidcraft_kernel_api::asked::bypassed;
#[cfg(test)]
pub(crate) use solidcraft_kernel_api::asked::{fallbacks, with};

/// The kernel registered for the whole program, whatever a thread set with `with`: its name and
/// version, for what a report records ([`solidcraft_kernel_api::asked::registered`]).
pub(crate) fn registered() -> Option<(solidcraft_kernel_api::BackendId, Option<String>)> {
    solidcraft_kernel_api::asked::registered().map(|k| (k.backend(), k.version()))
}

/// Counts one fallback to solidcore, by what it was: an operation the active kernel did not
/// take, or solidcore's own operation reading the record of a body another kernel holds
/// ([`crate::Body`]'s op internals). The first of each kind is logged; the router's
/// `held_kernel::fallbacks` reports all.
pub(crate) fn fell_back(what: &str) {
    if solidcraft_kernel_api::asked::fell_back(what) {
        log::info!("fell back to solidcore: {what}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_kernel_api::{BackendId, HeldKernel};
    use std::sync::Arc;

    #[derive(Debug)]
    struct Named(&'static str);

    impl HeldKernel for Named {
        fn backend(&self) -> BackendId {
            BackendId(self.0)
        }
    }

    /// solidcore's own entry checks ask the active kernel first. A kernel that says nothing
    /// builds up to tangent (G1); a saved order it does not build goes to solidcore, counted as a
    /// fallback, and one solidcore does not build either is refused, naming the kernel and the
    /// order. (What a dialog offers is the router's query, `solidcraft_kernel::continuity`.)
    #[test]
    fn solidcores_entry_checks_ask_the_active_kernel_first() {
        use crate::continuity_order::built_by;
        use crate::{Construction, Continuity};
        with(Arc::new(Named("probe")), || {
            assert!(built_by(Continuity::G1, Construction::Bridge).is_ok());
            assert!(built_by(Continuity::G3, Construction::Bridge).is_ok(), "solidcore builds it");
            assert!(built_by(Continuity::G3, Construction::LoftEnds).is_ok(), "solidcore builds a loft's G3 ends");
            assert!(fallbacks().iter().any(|(what, _)| what.contains("at g3: probe does not build it")), "{:?}", fallbacks());
            let refused = built_by(Continuity::G4, Construction::Bridge).err().map(|e| e.to_string()).unwrap_or_default();
            assert!(refused.contains("probe") && refused.contains("g4") && refused.contains("not supported yet"), "{refused}");
        });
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
