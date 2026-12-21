//! Kernel modules inside solidcore's open maths crates (`cargo xtask layers`;
//! docs/design/kernel-layer.md §3).
//!
//! App crates may name solidcore's open maths crates (`solidcore-nurbs`, `solidcore-numerics`,
//! `solidcore-geom`: [`crate::layers::NEUTRAL_CRATES`]) directly, so neither the seam rules nor the
//! kernel-coupling ratchet look inside them. Some modules there are kernel work all the same: a
//! kind of surface a kernel builds, edits and makes sheets of, which another kernel answers its own
//! way or refuses. The app reaches those through the kernel interface, never the module itself, so a
//! swapped kernel can route them. [`KERNEL_MODULES`] names each such module with the router module
//! that takes its calls; this check fails on any path into one from an app crate
//! ([`crate::kernel_coupling::is_app_crate`]: the router `crates/kernel` included, which reaches
//! them through the solidcore adapter). [`ALLOWED`] lists the few old uses, each by file and path;
//! it only shrinks.
//!
//! It exists because #32745 had `crates/doc` save and edit T-splines with
//! `solidcore_nurbs::tspline` directly: the crate was open maths, so no check saw it.

use std::collections::BTreeMap;

use crate::solidcore_paths::Site;

/// Each kernel module in an open maths crate, as a path prefix, and where app code reaches it.
pub const KERNEL_MODULES: &[(&str, &str)] = &[("solidcore_nurbs::tspline", "solidcraft_kernel::tspline (kernel-api's TSplines family)")];

/// Old uses of a kernel module that stay for now: `(file, path)`, each with why.
pub const ALLOWED: &[(&str, &str, &str)] = &[];

/// The crate names [`KERNEL_MODULES`] are in, as code spells them (`solidcore_nurbs`).
pub fn idents() -> Vec<String> {
    let mut out: Vec<String> = KERNEL_MODULES.iter().filter_map(|(m, _)| m.split("::").next()).map(str::to_owned).collect();
    out.sort();
    out.dedup();
    out
}

fn module_of(path: &str) -> Option<&'static (&'static str, &'static str)> {
    KERNEL_MODULES.iter().find(|(m, _)| path == *m || path.starts_with(&format!("{m}::")))
}

/// The violations in `sites` (every path into the crates [`idents`] names, by crate path): each
/// path into a kernel module from an app crate that [`ALLOWED`] does not list, and each
/// [`ALLOWED`] line no longer used.
pub fn check(sites: &BTreeMap<String, Vec<Site>>) -> Vec<String> {
    check_with(sites, ALLOWED)
}

/// [`check`] against the old uses in `allowed`.
fn check_with(sites: &BTreeMap<String, Vec<Site>>, allowed: &[(&str, &str, &str)]) -> Vec<String> {
    let mut out = Vec::new();
    let mut used = vec![false; allowed.len()];
    for (krate, list) in sites {
        if !crate::kernel_coupling::is_app_crate(krate) {
            continue;
        }
        for s in list {
            let Some((module, route)) = module_of(&s.path) else { continue };
            if let Some(k) = allowed.iter().position(|(f, p, _)| *f == s.file && *p == s.path) {
                used[k] = true;
                continue;
            }
            out.push(format!(
                "{}:{} names `{}`: {module} is kernel work inside an open maths crate; app crates reach it through {route} so another kernel can answer it (xtask/src/kernel_modules.rs)",
                s.file, s.line, s.path
            ));
        }
    }
    for (k, (f, p, _)) in allowed.iter().enumerate() {
        if !used[k] {
            out.push(format!("{f} no longer names `{p}`: remove its line from ALLOWED in xtask/src/kernel_modules.rs"));
        }
    }
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site(file: &str, path: &str) -> Site {
        Site { file: file.to_owned(), line: 1, path: path.to_owned() }
    }

    fn sites(list: &[(&str, &str, &str)]) -> BTreeMap<String, Vec<Site>> {
        let mut out: BTreeMap<String, Vec<Site>> = BTreeMap::new();
        for (krate, file, path) in list {
            out.entry((*krate).to_owned()).or_default().push(site(file, path));
        }
        out
    }

    /// An app crate naming the T-spline module fails, the router included; the kernel side and
    /// other modules of the open crate pass; the allowed use passes, and a missing one is reported.
    #[test]
    fn app_crates_reach_kernel_modules_only_through_the_router() {
        let old = ("crates/geom/src/bspline.rs", "solidcore_nurbs::tspline::weighted_points", "a test's old use");
        let check = |s: &BTreeMap<String, Vec<Site>>| check_with(s, &[old]);
        let allowed = ("crates/geom", old.0, old.1);
        assert!(check(&sites(&[allowed])).is_empty());
        let bad = check(&sites(&[allowed, ("crates/doc", "crates/doc/src/tspline_surface.rs", "solidcore_nurbs::tspline::TSpline")]));
        assert_eq!(bad.len(), 1, "{bad:?}");
        assert!(bad[0].contains("crates/doc/src/tspline_surface.rs") && bad[0].contains("solidcraft_kernel::tspline"));
        let router = check(&sites(&[allowed, ("crates/kernel", "crates/kernel/src/unrouted.rs", "solidcore_nurbs::tspline::TSpline")]));
        assert_eq!(router.len(), 1, "the router reaches kernel modules through the adapter: {router:?}");
        assert!(
            check(&sites(&[allowed, ("crates/kernel-solidcore", "crates/kernel-solidcore/src/tspline.rs", "solidcore_nurbs::tspline::TSpline")]))
                .is_empty()
        );
        assert!(check(&sites(&[allowed, ("crates/doc", "crates/doc/src/x.rs", "solidcore_nurbs::basis::local_basis")])).is_empty());
        assert!(
            check(&sites(&[allowed, ("crates/doc", "crates/doc/src/x.rs", "solidcore_nurbs::tsplinex")])).is_empty(),
            "a module only by prefix of its name"
        );
        let stale = check(&BTreeMap::new());
        assert!(stale.len() == 1 && stale[0].contains("remove its line"), "{stale:?}");
    }
}
