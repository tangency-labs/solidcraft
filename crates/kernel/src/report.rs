//! What the router tells a report, a design and the model cache about the kernels this process
//! runs (`docs/design/kernel-layer.md` §5): the backend that makes its bodies
//! ([`active_backend`]), whose caches it trusts ([`persistent_cache_backend`]), and the route
//! with the kernel the composition root registered ([`kernel_route`], [`route_spelling`]).

/// The stub build's backend: no kernel ([`crate::stub`]), so a design it saves records that no
/// kernel built it, and a report says so.
#[cfg(not(feature = "solidcore"))]
pub const STUB_BACKEND: &str = "stub";

/// The selected geometry backend for this process, including the opt-in measurement backend and
/// the loopback (`SOLIDCRAFT_KERNEL=loopback`): its bodies are stored in its own form, so the
/// caches it writes are its own, never solidcore's. In the stub build, `"stub"`.
pub fn active_backend() -> &'static str {
    #[cfg(not(feature = "solidcore"))]
    return STUB_BACKEND;
    #[cfg(feature = "backend-occt")]
    {
        crate::foreign::kernel().name()
    }
    #[cfg(all(feature = "solidcore", not(feature = "backend-occt")))]
    {
        #[cfg(feature = "backend-loopback")]
        if solidcraft_kernel_solidcore::loopback::on() {
            return solidcraft_kernel_solidcore::loopback::NAME;
        }
        "solidcore"
    }
}

/// Which kernels make this process's bodies, as a bug report, a crash report and the
/// diagnostics record it (`docs/design/kernel-layer.md` §5, "Bug and crash reports record the
/// kernel too"), the default route included: so triage knows which kernel made a body.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct KernelRoute {
    /// The route in words: "all solidcore" on the route every build we ship runs, else which
    /// kernel makes the bodies ("loopback", or "probe first, solidcore the rest"; "all probe" in
    /// a design that runs on that kernel alone).
    pub route: String,
    /// Each kernel on the route by name, with its version (the app's, for solidcore and the
    /// kernels the router builds in; the commit the report gives names their source).
    pub versions: std::collections::BTreeMap<String, String>,
}

impl KernelRoute {
    /// One line of a report's text: `Kernel: all solidcore (solidcore 0.57.0)`.
    pub fn line(&self) -> String {
        let versions: Vec<String> = self.versions.iter().map(|(name, version)| format!("{name} {version}")).collect();
        format!("Kernel: {} ({})", self.route, versions.join(", "))
    }
}

/// This process's [`KernelRoute`]: the backend it runs ([`active_backend`]) and the kernel the
/// composition root registered, if any. In a design that runs on a kernel of its own
/// ([`crate::held_kernel::WorkKernel::run`]), that design's.
pub fn kernel_route() -> KernelRoute {
    let built_in = env!("CARGO_PKG_VERSION").to_owned();
    let backend = active_backend();
    // The stub build has no solidcore to name; every other build has it, as the kernel that
    // makes what the route sends nowhere else.
    let mut versions = std::collections::BTreeMap::new();
    if cfg!(feature = "solidcore") {
        versions.insert("solidcore".to_owned(), built_in.clone());
    }
    if backend != "solidcore" {
        versions.insert(backend.to_owned(), built_in);
    }
    let routed = solidcraft_kernel_api::asked::route();
    let registered = solidcraft_kernel_api::asked::registered().map(|k| (k.backend(), k.version()));
    let route = match registered {
        Some((name, version)) => {
            versions.insert(name.0.to_owned(), version.unwrap_or_else(|| "unknown".to_owned()));
            // The route in words (which operations go where), its rest on this backend. Work held to
            // this kernel has no rest: what the kernel does not take is refused.
            let words = if solidcraft_kernel_api::asked::work().is_some() {
                format!("all {}", name.0)
            } else if routed.is_all_solidcore() {
                format!("{} first, solidcore the rest", name.0)
            } else {
                routed.words()
            };
            match words.strip_suffix("solidcore the rest") {
                Some(head) => format!("{head}{backend} the rest"),
                None => words,
            }
        }
        None if backend == "solidcore" => "all solidcore".to_owned(),
        // The stub build: nothing makes bodies.
        None if !cfg!(feature = "solidcore") => "no kernel".to_owned(),
        // The loopback holds every body; Open CASCADE takes only the operations it supports.
        None if backend == "loopback" => backend.to_owned(),
        None => format!("{backend} first, solidcore the rest"),
    };
    KernelRoute { route, versions }
}

/// The route this process runs, as a design records it (`docs/design/kernel-layer.md` §5): each
/// operation not on solidcore by name, `*` for the kernel asked first for the rest
/// ([`solidcraft_kernel_api::route::Route::spelling`]). Empty on the all-solidcore route, so a
/// design built on it records nothing; a backend the router runs itself (the loopback, Open
/// CASCADE) is `*` then.
pub fn route_spelling() -> std::collections::BTreeMap<String, String> {
    let spelling = solidcraft_kernel_api::asked::route().spelling();
    match active_backend() {
        backend if spelling.is_empty() && backend != "solidcore" => std::collections::BTreeMap::from([("*".to_owned(), backend.to_owned())]),
        _ => spelling,
    }
}

/// A route a design records ([`route_spelling`]) in words, for what a report says: `all
/// solidcore` for an empty one.
pub fn route_spelling_words(spelling: &std::collections::BTreeMap<String, String>) -> String {
    solidcraft_kernel_api::route::Route::from_spelling(spelling).0.words()
}

/// The backend whose persistent geometry caches can be trusted. An experimental
/// process that explicitly changes kernels cannot safely label older geometry.
pub fn persistent_cache_backend() -> Option<&'static str> {
    #[cfg(feature = "backend-occt")]
    {
        crate::foreign::cache_kernel().map(|k| k.name())
    }
    #[cfg(not(feature = "backend-occt"))]
    {
        Some(active_backend())
    }
}

/// The kernel a persistent geometry cache records as the one that computed it, and is taken only
/// under: [`persistent_cache_backend`], with the route when the route asks a registered kernel
/// first for any operation (`route:*=other`), so a model computed while another kernel made the
/// bodies is not taken for this one's, nor this one's for it (Preferences' Kernel switches the
/// route while the program runs). On the all-solidcore route it is the backend's name alone, the
/// name every cache has today. `None` as [`persistent_cache_backend`].
pub fn persistent_cache_kernel() -> Option<String> {
    let backend = persistent_cache_backend()?;
    Some(cache_kernel_name(backend, &solidcraft_kernel_api::asked::route().spelling()))
}

/// [`persistent_cache_kernel`] of `backend` on the route `spelling` spells.
fn cache_kernel_name(backend: &str, spelling: &std::collections::BTreeMap<String, String>) -> String {
    if spelling.is_empty() {
        return backend.to_owned();
    }
    let spelled: Vec<String> = spelling.iter().map(|(op, k)| format!("{op}={k}")).collect();
    format!("{backend} route:{}", spelled.join(","))
}

#[cfg(all(test, feature = "solidcore"))]
mod tests {
    use super::*;

    /// A cache made on the all-solidcore route keeps the name every cache has; one made while a
    /// registered kernel was asked first names that route, so neither is taken for the other.
    #[test]
    fn a_cache_names_the_route_that_made_it_when_another_kernel_is_asked() {
        assert_eq!(cache_kernel_name("solidcore", &std::collections::BTreeMap::new()), "solidcore");
        let other = std::collections::BTreeMap::from([("*".to_owned(), "other".to_owned())]);
        assert_eq!(cache_kernel_name("solidcore", &other), "solidcore route:*=other");
        let fillet = std::collections::BTreeMap::from([("fillet".to_owned(), "other".to_owned())]);
        assert_eq!(cache_kernel_name("solidcore", &fillet), "solidcore route:fillet=other");
    }

    /// A report names the route: "all solidcore" when nothing else makes bodies, with
    /// solidcore's version, and a registered kernel by name and version (or "unknown").
    #[test]
    fn a_report_names_the_kernels_route() {
        let route = kernel_route();
        assert_eq!(route.versions.get("solidcore").map(String::as_str), Some(env!("CARGO_PKG_VERSION")));
        if active_backend() == "solidcore" && solidcraft_kernel_api::asked::registered().is_none() {
            assert_eq!(route.route, "all solidcore");
            assert_eq!(route.line(), format!("Kernel: all solidcore (solidcore {})", env!("CARGO_PKG_VERSION")));
        }
        assert_eq!(
            serde_json::to_value(&route).unwrap(),
            serde_json::json!({"route": route.route, "versions": route.versions}),
            "a report's JSON names the route and the versions"
        );
    }

    /// In work that runs on one kernel a report names that kernel for everything, whatever the
    /// program's route: nothing falls back to solidcore there.
    #[cfg(feature = "solidcore")]
    #[test]
    fn a_report_names_the_kernel_of_the_work() {
        use crate::held_kernel::WorkKernel;
        use solidcraft_kernel_probe::{NAME, ProbeKernel};
        let route = WorkKernel::only(std::sync::Arc::new(ProbeKernel)).run(kernel_route);
        assert_eq!(route.route, format!("all {NAME}"));
        assert!(route.versions.contains_key(NAME), "{route:?}");
        if active_backend() == "solidcore" {
            assert_eq!(WorkKernel::solidcore().run(kernel_route).route, "all solidcore");
        }
    }
}
