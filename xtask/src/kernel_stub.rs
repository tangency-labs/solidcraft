//! `cargo xtask kernel-stub`: the acceptance test of docs/design/kernel-layer.md §3 ("The
//! acceptance test"): a build with solidcore removed, and a stub kernel in its place, compiles.
//!
//! The composition roots ([`ROOTS`]) are built with `--no-default-features --features
//! kernel-stub` once they have that feature ([`STUB_FEATURE`]); until then their default build is
//! read. The check asks `cargo tree` for each root's normal and build dependency graph and finds
//! every edge from a crate outside solidcore into solidcore's side ([`is_solidcore_side`]): a
//! crate under `solidcore/` but the neutral ones ([`is_neutral`]), or solidcore's adapter crates
//! ([`ADAPTERS`]). Each such edge is one thing a stub build cannot have, so the report lists them,
//! each with the shortest chain from the root, and the command fails while any is left. With none
//! left it runs `cargo check` of the root's stub build, which is then the acceptance test.
//!
//! The crates between the roots and the router ([`TESTED`]) are read the same way for their tests:
//! each one's graph without its defaults, dev-dependencies included, so the stub build's `cargo
//! check --no-default-features --tests` pass compiles no solidcore crate either (a dev-dependency
//! that asks a feature needing solidcore, such as `mesh-convert` or `cadir`, turns it back on).
//!
//! Nothing runs this in CI (the owner's CI cost gate): run it by hand, or propose a job.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;

/// The composition roots: the app binaries, the only crates that name a kernel (§3).
pub const ROOTS: &[&str] = &["solidcraft", "solidcraft-cli"];

/// The crates between the roots and the router whose tests the stub build compiles (CI's stub
/// step: `cargo check -p ... --no-default-features --tests`). Without their defaults, their test
/// graph must reach no solidcore crate but the kept ones ([`test_blockers`]): a crate's own build
/// and tests take its defaults, solidcore and the features that need it included, and a
/// dev-dependency asks none of those itself.
pub const TESTED: &[&str] =
    &["solidcraft-kernel", "solidcraft-doc", "solidcraft-io", "solidcraft-exchange", "solidcraft-engine", "solidcraft-ui-egui"];

/// The root feature that builds the app with the stub kernel and without solidcore.
pub const STUB_FEATURE: &str = "kernel-stub";

/// Crates in the solidcore subtree that a stub build keeps beyond the open ones any crate may name
/// ([`crate::layers::NEUTRAL_CRATES`]: `cad-values`, `cad-mesh`, `cad-refusals`, `solidcore-failure`
/// and the open maths crates, which a build with no kernel still has, docs/design/kernel-layer.md §3).
/// `solidcore-record` is the exchange record, kept only until its schema moves to the neutral crate
/// (§3, the neutral crate's steps 4 and 5); then it leaves this list.
pub const KEPT: &[&str] = &["solidcore-record"];

/// Whether a stub build keeps this solidcore-subtree crate: an open crate or one of [`KEPT`].
pub fn is_neutral(name: &str) -> bool {
    crate::layers::NEUTRAL_CRATES.contains(&name) || KEPT.contains(&name)
}

/// SolidCraft crates on solidcore's side of the seam: its adapter and the crates that only wrap
/// solidcore (§1, "End state: the crates"). The router reaches them behind its solidcore build.
pub const ADAPTERS: &[&str] = &["solidcraft-kernel-solidcore", "solidcraft-smlib", "solidcraft-kernel-services"];

/// A package of the graph: its name and, for a path package, its directory.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Package {
    pub name: String,
    pub path: Option<String>,
}

/// The graph `cargo tree --prefix depth --format {p}` printed: every package, and each package's
/// direct dependencies (a package `cargo tree` dedupes with `(*)` still names its edge).
#[derive(Debug, Default)]
pub struct Graph {
    pub root: Option<String>,
    pub packages: BTreeMap<String, Package>,
    pub edges: BTreeSet<(String, String)>,
}

/// Parse `cargo tree --prefix depth --format {p}` output.
pub fn parse_tree(text: &str) -> Graph {
    let mut g = Graph::default();
    let mut stack: Vec<String> = Vec::new();
    for line in text.lines() {
        let digits = line.chars().take_while(char::is_ascii_digit).count();
        let Ok(depth) = line[..digits].parse::<usize>() else { continue };
        let rest = &line[digits..];
        let Some(name) = rest.split_whitespace().next() else { continue };
        let path = package_path(rest);
        let name = name.to_owned();
        g.packages.entry(name.clone()).or_insert_with(|| Package { name: name.clone(), path });
        stack.truncate(depth);
        if depth == 0 {
            g.root.get_or_insert_with(|| name.clone());
        } else if let Some(parent) = stack.last() {
            g.edges.insert((parent.clone(), name.clone()));
        }
        stack.push(name);
    }
    g
}

/// The directory of a path package in a `{p}` line (`name v1.0 (/w/crates/x)`, with `(*)` or
/// `(proc-macro)` after it), `None` for a registry package. The path runs from its opening
/// parenthesis to the matching closing one, so a folder named with parentheses stays whole; a
/// Windows path (`D:\\w`) reads with forward slashes.
fn package_path(rest: &str) -> Option<String> {
    let bytes = rest.as_bytes();
    let start = (0..bytes.len().saturating_sub(2)).find(|&i| {
        bytes[i] == b' '
            && bytes[i + 1] == b'('
            && (bytes[i + 2] == b'/' || bytes[i + 2] == b'\\' || (bytes[i + 2].is_ascii_alphabetic() && bytes.get(i + 3) == Some(&b':')))
    })? + 2;
    let mut depth = 1usize;
    for (j, ch) in rest[start..].char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(rest[start..start + j].replace('\\', "/"));
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether a package is on solidcore's side of the seam: a crate of the solidcore subtree (but
/// the neutral ones) or one of solidcore's adapter crates.
pub fn is_solidcore_side(p: &Package, repo: &str) -> bool {
    if is_neutral(&p.name) {
        return false;
    }
    if ADAPTERS.contains(&p.name.as_str()) {
        return true;
    }
    let solidcore = format!("{}/solidcore/", repo.trim_end_matches('/'));
    p.path.as_deref().is_some_and(|d| d.starts_with(&solidcore) || d.contains("/solidcore/crates/"))
}

/// One edge a stub build cannot have, with the shortest chain from the root to it.
#[derive(Debug, PartialEq, Eq)]
pub struct Blocker {
    pub from: String,
    pub to: String,
    pub chain: Vec<String>,
}

/// Every edge from a crate outside solidcore's side into it, each with the shortest chain from the
/// root (breadth first, the root's own side only), sorted by chain length then name.
pub fn blockers(g: &Graph, repo: &str) -> Vec<Blocker> {
    let Some(root) = g.root.clone() else { return Vec::new() };
    let side = |n: &str| g.packages.get(n).is_some_and(|p| is_solidcore_side(p, repo));
    let mut children: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (a, b) in &g.edges {
        children.entry(a.as_str()).or_default().push(b.as_str());
    }
    let mut prev: BTreeMap<String, String> = BTreeMap::new();
    let mut seen = BTreeSet::from([root.clone()]);
    let mut queue = VecDeque::from([root.clone()]);
    while let Some(n) = queue.pop_front() {
        for c in children.get(n.as_str()).into_iter().flatten() {
            if !side(c) && seen.insert((*c).to_owned()) {
                prev.insert((*c).to_owned(), n.clone());
                queue.push_back((*c).to_owned());
            }
        }
    }
    let chain_to = |n: &str| {
        let mut chain = vec![n.to_owned()];
        while let Some(p) = prev.get(chain.last().map(String::as_str).unwrap_or_default()) {
            chain.push(p.clone());
        }
        chain.reverse();
        chain
    };
    let mut out: Vec<Blocker> = g
        .edges
        .iter()
        .filter(|(a, b)| seen.contains(a) && !side(a) && side(b))
        .map(|(a, b)| {
            let mut chain = chain_to(a);
            chain.push(b.clone());
            Blocker { from: a.clone(), to: b.clone(), chain }
        })
        .collect();
    out.sort_by(|x, y| (x.chain.len(), &x.from, &x.to).cmp(&(y.chain.len(), &y.from, &y.to)));
    out
}

/// Whether a root package declares the stub feature (read from `cargo metadata`).
fn has_stub_feature(root: &Path, package: &str) -> Result<bool, String> {
    let out = crate::cargo()
        .current_dir(root)
        .args(["metadata", "--format-version", "1", "--no-deps"])
        .output()
        .map_err(|e| format!("cargo metadata: {e}"))?;
    if !out.status.success() {
        return Err(format!("cargo metadata failed: {}", String::from_utf8_lossy(&out.stderr)));
    }
    let meta: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|e| format!("cargo metadata: {e}"))?;
    Ok(meta["packages"].as_array().into_iter().flatten().any(|p| p["name"] == package && p["features"].get(STUB_FEATURE).is_some()))
}

fn stub_args(stub: bool) -> Vec<&'static str> {
    if stub { vec!["--no-default-features", "--features", STUB_FEATURE] } else { Vec::new() }
}

/// The graph `cargo tree` gives for one package and these `cargo tree` arguments.
fn tree(root: &Path, package: &str, edges: &str, args: &[&str]) -> Result<Graph, String> {
    let out = crate::cargo()
        .current_dir(root)
        .args(["tree", "-p", package, "-e", edges, "--prefix", "depth", "--format", "{p}"])
        .args(args)
        .output()
        .map_err(|e| format!("cargo tree -p {package}: {e}"))?;
    if !out.status.success() {
        return Err(format!("cargo tree -p {package} failed: {}", String::from_utf8_lossy(&out.stderr)));
    }
    Ok(parse_tree(&String::from_utf8_lossy(&out.stdout)))
}

/// What keeps a [`TESTED`] crate's tests, built without its defaults, from leaving solidcore out:
/// the edges into solidcore's side of its normal, build and dev graph.
pub fn test_blockers(root: &Path, package: &str) -> Result<Vec<Blocker>, String> {
    let repo = root.to_string_lossy().replace('\\', "/");
    Ok(blockers(&tree(root, package, "normal,build,dev", &["--no-default-features"])?, &repo))
}

/// `cargo xtask kernel-stub`: report what keeps each root's stub build from leaving solidcore out;
/// with nothing left, `cargo check` the stub build. Fails until the stub build compiles.
pub fn run(root: &Path) -> Result<(), String> {
    let repo = root.to_string_lossy().replace('\\', "/");
    let mut failures = Vec::new();
    for package in ROOTS {
        let stub = has_stub_feature(root, package)?;
        let found = blockers(&tree(root, package, "normal,build", &stub_args(stub))?, &repo);
        if stub {
            println!("{package}, built with --no-default-features --features {STUB_FEATURE}:");
        } else {
            println!("{package} has no `{STUB_FEATURE}` feature yet; its default build:");
            failures.push(format!("{package}: no `{STUB_FEATURE}` feature (the router's stub build is not there yet)"));
        }
        if found.is_empty() {
            let kept: Vec<&str> = crate::layers::NEUTRAL_CRATES.iter().chain(KEPT).copied().collect();
            println!("  reaches no solidcore crate but {}", kept.join(", "));
        } else {
            let edges: BTreeSet<(&str, &str)> = found.iter().map(|b| (b.from.as_str(), b.to.as_str())).collect();
            println!("  {} edges into solidcore's side, each a step of the stub build:", edges.len());
            for b in &found {
                println!("  {} -> {}    ({})", b.from, b.to, b.chain.join(" -> "));
            }
            failures.push(format!("{package}: {} edges into solidcore's side", edges.len()));
        }
        if stub && found.is_empty() {
            let mut check = crate::cargo();
            check.current_dir(root).args(["check", "-p", package]).args(stub_args(true));
            let status = check.status().map_err(|e| format!("cargo check -p {package}: {e}"))?;
            if status.success() {
                println!("  cargo check -p {package} --no-default-features --features {STUB_FEATURE}: ok");
            } else {
                failures.push(format!("{package}: the stub build does not compile"));
            }
        }
    }
    for package in TESTED {
        let found = test_blockers(root, package)?;
        if found.is_empty() {
            println!("{package}'s tests, built with --no-default-features: reach no solidcore crate but the kept ones");
        } else {
            println!("{package}'s tests, built with --no-default-features, reach solidcore's side:");
            for b in &found {
                println!("  {} -> {}    ({})", b.from, b.to, b.chain.join(" -> "));
            }
            failures.push(format!("{package}'s tests: {} edges into solidcore's side", found.len()));
        }
    }
    if failures.is_empty() {
        println!("kernel-stub: every composition root builds with the stub kernel and without solidcore (§3)");
        Ok(())
    } else {
        Err(format!("kernel-stub: the §3 acceptance build does not pass yet:\n  {}", failures.join("\n  ")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TREE: &str = "\
0solidcraft v0.57.0 (/w/apps/solidcraft)
1solidcraft-engine v0.57.0 (/w/crates/engine)
2solidcraft-kernel v0.57.0 (/w/crates/kernel)
3solidcraft-kernel-api v0.57.0 (/w/crates/kernel-api)
4cad-values v0.1.0 (/w/solidcore/crates/cad-values)
4serde v1.0.228
4solidcore-record v0.1.0 (/w/solidcore/crates/solidcore-record)
3solidcraft-kernel-solidcore v0.57.0 (/w/crates/kernel-solidcore)
4solidcore-ops v0.1.0 (/w/solidcore/crates/solidcore-ops)
5solidcore-record v0.1.0 (/w/solidcore/crates/solidcore-record) (*)
4solidcraft-geom v0.57.0 (/w/crates/geom)
5solidcore-tess v0.1.0 (/w/solidcore/crates/solidcore-tess)
2solidcraft-geom v0.57.0 (/w/crates/geom) (*)
1solidcraft-derive v0.57.0 (/w/crates/derive) (proc-macro)
";

    /// The stub build's `--tests` pass compiles the tested crates' tests with no solidcore crate:
    /// read from this workspace's own graph (`cargo tree`, no build). Before the engine, io and
    /// ui-egui took `mesh-convert` and `cadir` as defaults, their dev-dependencies asked them and
    /// turned solidcraft-kernel's `solidcore` and solidcore-cadir on in those tests.
    #[test]
    fn the_tested_crates_tests_reach_no_solidcore_crate_without_their_defaults() {
        let root = crate::root();
        let results = crate::parallel::map(TESTED, |&package| (package, test_blockers(&root, package))).unwrap();
        for (package, found) in results {
            let found = found.unwrap();
            let edges: Vec<String> = found.iter().map(|b| b.chain.join(" -> ")).collect();
            assert!(edges.is_empty(), "{package}'s tests without its defaults reach solidcore:\n  {}", edges.join("\n  "));
        }
    }

    /// #34335: a program that only runs commands, through engine-app or engine-cam, compiles no
    /// plugin runtime. The workspace dependency on the engine leaves `plugins` off and the crates
    /// that load plugins ask for it themselves; before that, these graphs reached wasmtime.
    #[test]
    fn the_headless_command_crates_reach_no_plugin_runtime() {
        let root = crate::root();
        let pkgs = ["solidcraft-engine-app", "solidcraft-engine-cam"];
        let results = crate::parallel::map(&pkgs, |&package| (package, tree(&root, package, "normal,build", &[]))).unwrap();
        for (package, g) in results {
            let g = g.unwrap();
            let runtime: Vec<&str> = ["craft-plugin-wasm", "wasmtime"].into_iter().filter(|name| g.packages.contains_key(*name)).collect();
            assert!(runtime.is_empty(), "{package} reaches the plugin runtime: {runtime:?}");
        }
    }

    #[test]
    fn the_tree_is_read_with_every_edge() {
        let g = parse_tree(TREE);
        assert_eq!(g.root.as_deref(), Some("solidcraft"));
        assert!(g.edges.contains(&("solidcraft-engine".into(), "solidcraft-geom".into())), "a deduped package keeps its edge");
        assert!(g.edges.contains(&("solidcore-ops".into(), "solidcore-record".into())));
        assert_eq!(g.packages["serde"].path, None);
        assert_eq!(g.packages["solidcraft-derive"].path.as_deref(), Some("/w/crates/derive"));
    }

    #[test]
    fn edges_into_solidcore_are_the_blockers_with_their_shortest_chain() {
        let b = blockers(&parse_tree(TREE), "/w");
        let got: Vec<(&str, &str)> = b.iter().map(|b| (b.from.as_str(), b.to.as_str())).collect();
        // the router's edge to the adapter, and geom's to tess (reached through engine directly);
        // the neutral crates and anything inside the adapter are not edges a stub build sees
        assert_eq!(got, [("solidcraft-geom", "solidcore-tess"), ("solidcraft-kernel", "solidcraft-kernel-solidcore")]);
        assert_eq!(b[0].chain, ["solidcraft", "solidcraft-engine", "solidcraft-geom", "solidcore-tess"]);
    }

    #[test]
    fn paths_with_parentheses_and_any_drive_letter_stay_whole() {
        assert_eq!(package_path(" v1 (/w/solidcraft (copy)/crates/geom) (*)").as_deref(), Some("/w/solidcraft (copy)/crates/geom"));
        assert_eq!(package_path(" v1 (D:\\w\\crates\\geom)").as_deref(), Some("D:/w/crates/geom"));
        assert_eq!(package_path(" v1.0.228"), None);
        assert_eq!(package_path(" v1 (/w/crates/derive) (proc-macro)").as_deref(), Some("/w/crates/derive"));
    }

    #[test]
    fn a_graph_with_only_neutral_crates_has_no_blockers() {
        let tree = "0solidcraft v1 (/w/apps/solidcraft)\n1solidcraft-kernel-api v1 (/w/crates/kernel-api)\n2cad-values v1 (/w/solidcore/crates/cad-values)\n";
        assert!(blockers(&parse_tree(tree), "/w").is_empty());
    }

    #[test]
    fn the_open_maths_crates_are_kept_like_any_neutral_crate() {
        // solidcore-nurbs' rim gap bound rounds with solidcore-numerics' next_up/next_down; any crate may
        // name the open maths crates, so a stub build keeps them (kernel-layer.md §3)
        let tree = "0solidcraft v1 (/w/apps/solidcraft)\n1solidcore-nurbs v1 (/w/solidcore/crates/solidcore-nurbs)\n2solidcore-numerics v1 (/w/solidcore/crates/solidcore-numerics)\n";
        assert!(blockers(&parse_tree(tree), "/w").is_empty());
    }
}
