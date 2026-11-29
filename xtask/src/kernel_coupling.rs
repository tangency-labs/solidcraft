//! The kernel-coupling ratchet (`cargo xtask layers`; docs/design/kernel-layer.md §3).
//!
//! The goal: SolidCraft still builds and runs with solidcore removed. The app talks to a kernel
//! only through `crates/kernel-api`, and only the kernel side names solidcore. This check freezes
//! today's coupling of every app crate to solidcore and lets it only fall:
//!
//! - **direct dependencies:** each `solidcore*` package an app crate's Cargo.toml depends on, in
//!   any dependency kind (`dep <crate path> <solidcore crate>` lines);
//! - **references in code:** each path into a `solidcore*` crate, counted per crate the way
//!   [`crate::solidcore_paths`] counts them (each `solidcore_record::brep::Brep`, each leaf of a
//!   `use solidcore_ops::{a, b}` tree), whether public or not (`refs <crate path> <count>` lines). An app crate may not
//!   rename a solidcore dependency, which would hide its uses from the count.
//!
//! App crates are every crate outside solidcore/ and the kernel side: `crates/kernel-api` (the
//! interface), and the solidcore adapter ([`crate::layers::ADAPTER_CRATES`], later
//! `crates/kernel-solidcore`). The composition-root binary is an app crate too.
//!
//! A new dependency or a count above its line fails. A dependency that is gone or a count below
//! its line passes, and prints "update the allowlist" with the line to write;
//! `cargo xtask layers --kernel-coupling-shrink` writes them. Nothing ever raises a line.

use std::collections::{BTreeMap, BTreeSet};

use crate::layers::Crate;

/// The committed allowlist.
pub const ALLOWLIST: &str = "xtask/kernel-coupling.txt";

/// The crates on the kernel side of the interface, which may name solidcore.
const KERNEL_SIDE: &[&str] = &["crates/kernel-api", "crates/kernel-solidcore", "crates/kernel/services"];

/// App crates that rename a solidcore dependency (`sc = { package = "solidcore-record" }`): the
/// reference count reads solidcore's own crate names, so a renamed key would hide its uses. Each
/// is an error; the crate uses the dependency under its own name instead.
pub fn renamed(meta: &serde_json::Value, root: &std::path::Path) -> Vec<String> {
    let mut out = Vec::new();
    for p in meta["packages"].as_array().into_iter().flatten() {
        let manifest = std::path::Path::new(p["manifest_path"].as_str().unwrap_or_default());
        let path = manifest.parent().and_then(|d| d.strip_prefix(root).ok()).map(|d| d.to_string_lossy().replace('\\', "/")).unwrap_or_default();
        if !is_app_crate(&path) {
            continue;
        }
        for d in p["dependencies"].as_array().into_iter().flatten() {
            let (Some(name), Some(key)) = (d["name"].as_str(), d["rename"].as_str()) else { continue };
            if crate::layers::is_solidcore_name(name) || d["source"].as_str().is_some_and(|u| u.contains("tangency-labs/solidcore")) {
                out.push(format!("{path} renames its {name} dependency to `{key}`: use it under its own name, so {ALLOWLIST} can count its uses"));
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Whether a crate path is an app crate.
pub fn is_app_crate(path: &str) -> bool {
    !(path == "solidcore"
        || path.starts_with("solidcore/")
        || path == "vendor"
        || path.starts_with("vendor/")
        || KERNEL_SIDE.contains(&path)
        || crate::layers::ADAPTER_CRATES.contains(&path))
}

/// What app crates use of solidcore today.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Coupling {
    /// `(crate path, solidcore package)` direct dependencies.
    pub deps: BTreeSet<(String, String)>,
    /// References in code, by crate path.
    pub refs: BTreeMap<String, usize>,
}

/// The coupling of the app crates: their solidcore dependencies (from `cargo metadata`) and
/// their reference counts (from a scan of every solidcore path, public or not).
pub fn measure(crates: &[Crate], refs_by_crate: &BTreeMap<String, usize>) -> Coupling {
    let mut out = Coupling::default();
    for c in crates.iter().filter(|c| is_app_crate(&c.path)) {
        for d in &c.deps {
            if d.from_solidcore || crate::layers::is_solidcore_name(&d.name) {
                out.deps.insert((c.path.clone(), d.name.clone()));
            }
        }
    }
    out.refs = refs_by_crate.iter().filter(|(c, n)| is_app_crate(c) && **n > 0).map(|(c, n)| (c.clone(), *n)).collect();
    out
}

/// The allowlist's `dep` and `refs` lines, and messages for malformed ones.
pub fn parse(text: &str) -> (Coupling, Vec<String>) {
    let mut out = Coupling::default();
    let mut errors = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let at = format!("{ALLOWLIST}:{}", n + 1);
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.as_slice() {
            ["dep", c, d] => {
                if !out.deps.insert(((*c).to_owned(), (*d).to_owned())) {
                    errors.push(format!("{at}: `{line}` is listed twice"));
                }
            }
            ["refs", c, k] => match k.parse::<usize>() {
                Ok(0) => errors.push(format!("{at}: `{c}` has a count of 0: remove its line")),
                Ok(k) => {
                    if out.refs.insert((*c).to_owned(), k).is_some() {
                        errors.push(format!("{at}: `refs {c}` is listed twice"));
                    }
                }
                Err(_) => errors.push(format!("{at}: expected `refs <crate path> <count>`")),
            },
            _ => errors.push(format!("{at}: expected `dep <crate path> <solidcore crate>` or `refs <crate path> <count>`")),
        }
    }
    (out, errors)
}

/// The result of checking today's coupling against the allowlist.
#[derive(Debug, Default)]
pub struct Verdict {
    /// Failures: new coupling, or a malformed allowlist.
    pub errors: Vec<String>,
    /// Coupling that is gone: the allowlist lines to lower or remove. Not a failure.
    pub shrunk: Vec<String>,
}

/// The ratchet.
pub fn check(now: &Coupling, allowlist: &str) -> Verdict {
    let (allowed, mut errors) = parse(allowlist);
    let mut shrunk = Vec::new();
    for (c, d) in now.deps.difference(&allowed.deps) {
        errors.push(format!(
            "{c} has a new direct dependency on {d}: app crates reach a kernel only through crates/kernel-api \
             (docs/design/kernel-layer.md §3); take what it needs from solidcraft-kernel or kernel-api instead"
        ));
    }
    for (c, d) in allowed.deps.difference(&now.deps) {
        shrunk.push(format!("{c} no longer depends on {d}: remove `dep {c} {d}`"));
    }
    let crates: BTreeSet<&String> = now.refs.keys().chain(allowed.refs.keys()).collect();
    for c in crates {
        let have = now.refs.get(c).copied().unwrap_or(0);
        let was = allowed.refs.get(c).copied().unwrap_or(0);
        if have > was {
            errors.push(format!(
                "{c} names {have} paths into solidcore crates, {} more than {ALLOWLIST} allows ({was}): app crates reach a kernel \
                 only through crates/kernel-api (docs/design/kernel-layer.md §3); `cargo xtask layers --paths {c}` lists the non-public ones",
                have - was
            ));
        } else if have < was && have == 0 {
            shrunk.push(format!("{c} no longer names solidcore: remove `refs {c} {was}`"));
        } else if have < was {
            shrunk.push(format!("{c} names {have} paths into solidcore crates (was {was}): write `refs {c} {have}`"));
        }
    }
    errors.sort();
    shrunk.sort();
    Verdict { errors, shrunk }
}

/// The allowlist lowered to today's coupling: each line at the smaller of its count and today's,
/// lines that are gone dropped, the comment header kept. Never adds or raises a line.
pub fn shrink(now: &Coupling, allowlist: &str) -> String {
    let (allowed, _) = parse(allowlist);
    let deps: BTreeSet<(String, String)> = allowed.deps.intersection(&now.deps).cloned().collect();
    let refs: BTreeMap<String, usize> =
        allowed.refs.iter().filter_map(|(c, was)| now.refs.get(c).map(|have| (c.clone(), (*have).min(*was)))).collect();
    let header: String = allowlist.lines().take_while(|l| l.trim().is_empty() || l.trim_start().starts_with('#')).map(|l| format!("{l}\n")).collect();
    header + &render(&Coupling { deps, refs })
}

/// The allowlist lines of a coupling, sorted: the `dep` lines, then the `refs` lines.
pub fn render(c: &Coupling) -> String {
    let mut out = String::new();
    for (k, d) in &c.deps {
        out.push_str(&format!("dep {k} {d}\n"));
    }
    for (k, n) in &c.refs {
        out.push_str(&format!("refs {k} {n}\n"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::{Dep, DepKind};

    fn krate(path: &str, deps: &[&str]) -> Crate {
        Crate {
            name: path.rsplit('/').next().unwrap_or(path).to_owned(),
            path: path.to_owned(),
            deps: deps
                .iter()
                .map(|d| Dep { name: (*d).to_owned(), kind: DepKind::Normal, workspace: false, from_solidcore: d.starts_with("solidcore") })
                .collect(),
        }
    }

    fn refs(pairs: &[(&str, usize)]) -> BTreeMap<String, usize> {
        pairs.iter().map(|(c, n)| ((*c).to_owned(), *n)).collect()
    }

    fn today() -> Coupling {
        let crates = [
            krate("crates/doc", &["solidcore-record", "solidcore-ops", "serde"]),
            krate("crates/kernel", &["solidcore-ops"]),
            krate("crates/smlib", &["solidcore"]),
            krate("crates/kernel-api", &["solidcore-record"]),
            krate("apps/solidcraft", &["solidcore-record"]),
            krate("crates/theme", &["serde"]),
        ];
        measure(&crates, &refs(&[("crates/doc", 40), ("crates/kernel", 900), ("crates/kernel-api", 30), ("apps/solidcraft", 2)]))
    }

    const LIST: &str = "# header\n\ndep apps/solidcraft solidcore-record\ndep crates/doc solidcore-ops\ndep crates/doc solidcore-record\nrefs apps/solidcraft 2\nrefs crates/doc 40\n";

    #[test]
    fn only_app_crates_are_measured() {
        let c = today();
        assert_eq!(render(&c), LIST.trim_start_matches("# header\n\n"));
    }

    #[test]
    fn passes_at_the_allowlist() {
        let v = check(&today(), LIST);
        assert!(v.errors.is_empty() && v.shrunk.is_empty(), "{v:?}");
    }

    #[test]
    fn a_new_dependency_fails() {
        let mut c = today();
        c.deps.insert(("crates/theme".into(), "solidcore-record".into()));
        let v = check(&c, LIST);
        assert_eq!(v.errors.len(), 1, "{v:?}");
        assert!(v.errors[0].contains("crates/theme has a new direct dependency on solidcore-record"), "{v:?}");
    }

    #[test]
    fn a_new_reference_fails_even_in_a_crate_with_none() {
        let mut c = today();
        *c.refs.get_mut("crates/doc").unwrap() += 1;
        c.refs.insert("crates/theme".into(), 1);
        let v = check(&c, LIST);
        assert_eq!(v.errors.len(), 2, "{v:?}");
        assert!(v.errors.iter().any(|e| e.contains("crates/doc names 41") && e.contains("1 more")), "{v:?}");
        assert!(v.errors.iter().any(|e| e.contains("crates/theme names 1") && e.contains("allows (0)")), "{v:?}");
    }

    #[test]
    fn shrinking_passes_and_asks_for_the_lower_line() {
        let mut c = today();
        c.refs.insert("crates/doc".into(), 35);
        c.refs.remove("apps/solidcraft");
        c.deps.remove(&("crates/doc".into(), "solidcore-ops".into()));
        let v = check(&c, LIST);
        assert!(v.errors.is_empty(), "{v:?}");
        assert_eq!(v.shrunk.len(), 3, "{v:?}");
        assert!(v.shrunk.iter().any(|s| s.contains("write `refs crates/doc 35`")), "{v:?}");
        let lowered = shrink(&c, LIST);
        assert_eq!(lowered, "# header\n\ndep apps/solidcraft solidcore-record\ndep crates/doc solidcore-record\nrefs crates/doc 35\n");
        let v = check(&c, &lowered);
        assert!(v.errors.is_empty() && v.shrunk.is_empty(), "{v:?}");
    }

    #[test]
    fn shrink_never_adds_or_raises() {
        let mut c = today();
        c.refs.insert("crates/doc".into(), 50);
        c.deps.insert(("crates/theme".into(), "solidcore-record".into()));
        let lowered = shrink(&c, LIST);
        assert_eq!(lowered, LIST);
        assert_eq!(check(&c, &lowered).errors.len(), 2);
    }

    #[test]
    fn renaming_a_solidcore_dependency_in_an_app_crate_fails() {
        let meta = serde_json::json!({"packages": [
            {"manifest_path": "/w/crates/doc/Cargo.toml", "dependencies": [
                {"name": "solidcore-record", "rename": "sc_record"},
                {"name": "serde", "rename": "serde1"},
                {"name": "solidcore-tess"}
            ]},
            {"manifest_path": "/w/crates/kernel/Cargo.toml", "dependencies": [{"name": "solidcore-ops", "rename": "ops"}]}
        ]});
        let got = renamed(&meta, std::path::Path::new("/w"));
        assert_eq!(got.len(), 1, "{got:?}");
        assert!(got[0].starts_with("crates/doc renames its solidcore-record dependency to `sc_record`"), "{got:?}");
    }

    #[test]
    fn malformed_lines_fail() {
        let v = check(&Coupling::default(), "dep crates/doc\nrefs crates/doc x\nrefs crates/doc 0\nrefs crates/a 1\nrefs crates/a 1\nwhat\n");
        // five malformed or doubled lines; crates/a (1) is gone, which only shrinks
        assert_eq!(v.errors.len(), 5, "{v:?}");
        assert_eq!(v.shrunk.len(), 1, "{v:?}");
    }
}
