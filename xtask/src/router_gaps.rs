//! Body makers the kernel router passes on unguarded (`cargo xtask layers`;
//! docs/design/kernel-layer.md §3).
//!
//! `crates/kernel` re-exports solidcore's adapter as it is (`pub use solidcraft_kernel_solidcore::*`,
//! and the same for some of its modules), so a function added to the adapter reaches the app without
//! a facade. That is right for a question about a body. A function that *makes* a body has to pass
//! the router: there the kernel that holds the body answers, or refuses
//! (`held_kernel::only_solidcore`), so solidcore's body never slips into a design on another kernel.
//!
//! This check lists every function of the adapter that gives a body back and that a `pub use` in the
//! router passes on without a definition of the router's own in its place. Each fails unless
//! [`ALLOWED`] names it with why it may. The fix is a facade in `crates/kernel/src/unrouted.rs` or a
//! method of the kernel interface. A name that is allowed and no longer passed on fails too, so the
//! list only holds what is there.
//!
//! What counts as giving a body back: the return type names `Body`, or a type of the adapter that
//! holds one. A method is not seen, nor is a body given back through an argument.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const ADAPTER: &str = "crates/kernel-solidcore/src";
const ROUTER: &str = "crates/kernel/src";
const ADAPTER_IDENT: &str = "solidcraft_kernel_solidcore";

/// Why the readers of a file may pass: no kernel is asked to read one yet.
const READS: &str = "solidcore reads every file; a design on another kernel refuses the body where it would come in";

/// Why the drawing's hidden lines may pass.
const LINES: &str = "a body read for its drawn lines, which gives no body to the design";

/// Why a kept check may pass.
const CHECKS: &str = "a check of the body handed in, which gives no body back";

/// Why the tools of 3D curves may pass.
const CURVES: &str = "curves with no body, for a split the router runs";

/// The makers the router may pass on as they are: the path the app would call them by, and why.
pub const ALLOWED: &[(&str, &str)] = &[
    ("curves3d_on_faces", CURVES),
    ("curves3d_tool", CURVES),
    ("detach_kept", CHECKS),
    ("encoded_identity", "a body's weak identity, which holds no body"),
    ("exact::body_from_exact", "measures the exact exchange: the CLI's `exact_corpus` example"),
    ("hlr::prepare", LINES),
    ("hlr::prepare_body_unless_freeform", LINES),
    ("hlr::prepare_cancellable", LINES),
    ("hlr::prepare_face", LINES),
    ("hlr::prepare_unless_freeform", LINES),
    ("iges_import", READS),
    ("loopback::hold", "solidcore again behind the interface, in builds with its feature only"),
    ("mesh_body_with_fan_diagonals", "a mesh is no kernel's body: every design takes one in"),
    ("mesh_body_with_normals", "a mesh is no kernel's body: every design takes one in"),
    ("noted_folds", CHECKS),
    ("patch_parts", "picks among the bodies handed in, and makes none"),
    ("place_matrix", "asks the kernel that holds the body itself, as `transform_matrix`"),
    ("records_from_bodies", READS),
    ("records_import", READS),
    ("records_import_shared", READS),
    ("records_import_shared_with_workers", READS),
    ("records_noted", READS),
    ("splitface::curves3d_on_faces", CURVES),
    ("splitface::curves3d_tool", CURVES),
    ("step_import", READS),
    ("step_import_of_design", READS),
    ("step_import_selection_shared", READS),
    ("step_import_selection_shared_mode", READS),
    ("step_import_shared", READS),
    ("step_import_shared_with_workers", READS),
    ("step_import_shared_with_workers_mode", READS),
    ("step_import_unchecked", READS),
    ("transform_matrix", "asks the kernel that holds the body itself"),
];

/// One file of a crate: its module path (`""` for the root) and its parsed items.
struct Module {
    path: String,
    items: Vec<syn::Item>,
}

fn test_only(attrs: &[syn::Attribute]) -> bool {
    attrs
        .iter()
        .any(|a| a.path().is_ident("test") || (a.path().is_ident("cfg") && matches!(&a.meta, syn::Meta::List(l) if asks_for_tests(l.tokens.clone()))))
}

/// Whether an item is there only in the build without solidcore: its stand-ins hide nothing in the
/// build that has it.
fn stub_only(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|a| match &a.meta {
        syn::Meta::List(l) if l.path.is_ident("cfg") => {
            l.tokens.to_string().chars().filter(|c| !c.is_whitespace()).eq("not(feature=\"solidcore\")".chars())
        }
        _ => false,
    })
}

/// Whether the `cfg` predicate `tokens` asks for a test build; `not(test)` asks for any other.
fn asks_for_tests(tokens: proc_macro2::TokenStream) -> bool {
    let mut negated = false;
    tokens.into_iter().any(|t| match t {
        proc_macro2::TokenTree::Ident(i) => {
            negated = i == "not";
            i == "test"
        }
        proc_macro2::TokenTree::Group(g) => !std::mem::take(&mut negated) && asks_for_tests(g.stream()),
        _ => false,
    })
}

/// Whether any identifier in `tokens` is one `wanted` takes.
fn names(tokens: proc_macro2::TokenStream, wanted: &dyn Fn(&str) -> bool) -> bool {
    tokens.into_iter().any(|t| match t {
        proc_macro2::TokenTree::Ident(i) => wanted(&i.to_string()),
        proc_macro2::TokenTree::Group(g) => names(g.stream(), wanted),
        _ => false,
    })
}

fn is_pub(vis: &syn::Visibility) -> bool {
    matches!(vis, syn::Visibility::Public(_))
}

/// The modules of the crate whose source is `files` (`path relative to src`, text), test modules
/// left out, inline modules as modules of their own.
fn modules(files: &[(String, String)]) -> Result<Vec<Module>, String> {
    let mut out = Vec::new();
    let mut tests = BTreeSet::new();
    for (rel, text) in files {
        let file = syn::parse_file(text).map_err(|e| format!("{rel}: {e}"))?;
        let path = rel.trim_end_matches(".rs").trim_end_matches("/mod").replace('/', "::");
        let path = if path == "lib" { String::new() } else { path };
        split(path, file.items, &mut out, &mut tests);
    }
    out.retain(|m| !tests.iter().any(|t: &String| m.path == *t || m.path.starts_with(&format!("{t}::"))));
    Ok(out)
}

fn split(path: String, items: Vec<syn::Item>, out: &mut Vec<Module>, tests: &mut BTreeSet<String>) {
    let mut own = Vec::new();
    for item in items {
        if let syn::Item::Mod(m) = item {
            let inner = join(&path, &m.ident.to_string());
            if test_only(&m.attrs) {
                tests.insert(inner);
                continue;
            }
            own.push(syn::Item::Mod(syn::ItemMod { content: None, ..m.clone() }));
            if let Some((_, items)) = m.content {
                split(inner, items, out, tests);
            }
        } else {
            own.push(item);
        }
    }
    out.push(Module { path, items: own });
}

fn join(path: &str, name: &str) -> String {
    if path.is_empty() { name.to_owned() } else { format!("{path}::{name}") }
}

/// The leaves of a `use` tree: `(path, name it goes by)`, a glob as `(path, "*")`.
fn leaves(tree: &syn::UseTree, at: &str, out: &mut Vec<(String, String)>) {
    match tree {
        syn::UseTree::Path(p) => {
            let ident = p.ident.to_string();
            let at = if ident == "crate" || ident == "self" { at.to_owned() } else { join(at, &ident) };
            leaves(&p.tree, &at, out);
        }
        syn::UseTree::Name(n) if n.ident == "self" => out.push((at.to_owned(), at.rsplit("::").next().unwrap_or(at).to_owned())),
        syn::UseTree::Name(n) => out.push((join(at, &n.ident.to_string()), n.ident.to_string())),
        syn::UseTree::Rename(r) => out.push((join(at, &r.ident.to_string()), r.rename.to_string())),
        syn::UseTree::Glob(_) => out.push((at.to_owned(), "*".to_owned())),
        syn::UseTree::Group(g) => g.items.iter().for_each(|t| leaves(t, at, out)),
    }
}

/// The types that hold a body: `Body` itself, each struct or enum with a field that names one, and
/// each alias of a type that names one (`type StepImport = import::StepImport<Body>`).
fn holders(adapter: &[Module]) -> BTreeSet<String> {
    let mut found = BTreeSet::from(["Body".to_owned()]);
    loop {
        let before = found.len();
        for item in adapter.iter().flat_map(|m| &m.items) {
            let (ident, types) = match item {
                syn::Item::Struct(s) => (&s.ident, s.fields.iter().map(|f| &f.ty).collect::<Vec<_>>()),
                syn::Item::Enum(e) => (&e.ident, e.variants.iter().flat_map(|v| v.fields.iter().map(|f| &f.ty)).collect()),
                syn::Item::Type(t) => (&t.ident, vec![&*t.ty]),
                _ => continue,
            };
            if types.iter().any(|ty| names_type(ty, &found)) {
                found.insert(ident.to_string());
            }
        }
        if found.len() == before {
            return found;
        }
    }
}

fn names_type(ty: &syn::Type, wanted: &BTreeSet<String>) -> bool {
    struct Seek<'a>(&'a BTreeSet<String>, bool);
    impl<'ast> syn::visit::Visit<'ast> for Seek<'_> {
        fn visit_path_segment(&mut self, s: &'ast syn::PathSegment) {
            self.1 |= self.0.contains(&s.ident.to_string());
            syn::visit::visit_path_segment(self, s);
        }
    }
    let mut seek = Seek(wanted, false);
    syn::visit::Visit::visit_type(&mut seek, ty);
    seek.1
}

/// What the adapter's modules give out by name: for each module path, the makers of a body
/// reachable as `module::name` (its own public functions and those it re-exports) and the public
/// modules inside it.
struct Adapter {
    makers: BTreeMap<String, BTreeSet<String>>,
    inside: BTreeMap<String, BTreeSet<String>>,
}

fn adapter_of(modules: &[Module]) -> Adapter {
    let holders = holders(modules);
    let mut makers: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut inside: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut uses = Vec::new();
    for m in modules {
        for item in &m.items {
            match item {
                syn::Item::Fn(f) if is_pub(&f.vis) && !test_only(&f.attrs) => {
                    if matches!(&f.sig.output, syn::ReturnType::Type(_, ty) if names_type(ty, &holders)) {
                        makers.entry(m.path.clone()).or_default().insert(f.sig.ident.to_string());
                    }
                }
                syn::Item::Mod(x) if is_pub(&x.vis) => {
                    inside.entry(m.path.clone()).or_default().insert(x.ident.to_string());
                }
                syn::Item::Use(u) if is_pub(&u.vis) && !test_only(&u.attrs) => {
                    let mut found = Vec::new();
                    leaves(&u.tree, "", &mut found);
                    uses.extend(found.into_iter().map(|(path, name)| (m.path.clone(), path, name)));
                }
                _ => {}
            }
        }
    }
    // Re-exports of re-exports settle in a few rounds.
    loop {
        let before: usize = makers.values().map(BTreeSet::len).sum();
        for (at, path, name) in &uses {
            // A path is relative to its module or to the crate's root: both are tried.
            for from in [path.clone(), join(at, path)] {
                if name == "*" {
                    let all = makers.get(&from).cloned().unwrap_or_default();
                    makers.entry(at.clone()).or_default().extend(all);
                } else if let Some((module, leaf)) = from.rsplit_once("::").or(Some(("", from.as_str())))
                    && makers.get(module).is_some_and(|m| m.contains(leaf))
                {
                    makers.entry(at.clone()).or_default().insert(name.clone());
                }
            }
        }
        if makers.values().map(BTreeSet::len).sum::<usize>() == before {
            return Adapter { makers, inside };
        }
    }
}

/// The makers a `pub use` of the router passes on, by the path the app calls them.
fn passed_on(router: &[Module], adapter: &Adapter) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for m in router {
        let mut own = BTreeSet::new();
        let mut from_adapter = Vec::new();
        for item in &m.items {
            match item {
                syn::Item::Fn(f) if !stub_only(&f.attrs) => _ = own.insert(f.sig.ident.to_string()),
                syn::Item::Mod(x) if !stub_only(&x.attrs) => _ = own.insert(x.ident.to_string()),
                syn::Item::Use(u) if !stub_only(&u.attrs) => {
                    let mut found = Vec::new();
                    leaves(&u.tree, "", &mut found);
                    for (path, name) in found {
                        match path.strip_prefix(ADAPTER_IDENT) {
                            Some(rest) if is_pub(&u.vis) => from_adapter.push((rest.trim_start_matches("::").to_owned(), name)),
                            // Named without `pub`, it hides the glob's: the app cannot reach it.
                            Some(_) if name != "*" => _ = own.insert(name),
                            Some(_) => {}
                            None => _ = own.insert(name),
                        }
                    }
                }
                _ => {}
            }
        }
        for (path, name) in from_adapter {
            if name == "*" {
                glob(adapter, &path, &m.path, &own, &mut out);
            } else {
                let (module, leaf) = path.rsplit_once("::").unwrap_or(("", &path));
                if adapter.makers.get(module).is_some_and(|m| m.contains(leaf)) {
                    out.insert(join(&m.path, &name));
                }
                // A whole module by its name, not a private one a function shares its name with.
                if adapter.inside.get(module).is_some_and(|m| m.contains(leaf)) {
                    glob(adapter, &path, &join(&m.path, &name), &BTreeSet::new(), &mut out);
                }
            }
        }
    }
    out
}

/// Everything module `from` of the adapter gives out, seen as `at`, but for the names in `own`.
fn glob(adapter: &Adapter, from: &str, at: &str, own: &BTreeSet<String>, out: &mut BTreeSet<String>) {
    for name in adapter.makers.get(from).into_iter().flatten().filter(|n| !own.contains(*n)) {
        out.insert(join(at, name));
    }
    for inner in adapter.inside.get(from).into_iter().flatten().filter(|n| !own.contains(*n)) {
        glob(adapter, &join(from, inner), &join(at, inner), &BTreeSet::new(), out);
    }
}

/// The violations against `allowed`: each maker passed on that it does not name, and each line of
/// it for a maker that is not passed on.
fn check_with(adapter: &[(String, String)], router: &[(String, String)], allowed: &[(&str, &str)]) -> Result<Vec<String>, String> {
    let found = passed_on(&modules(router)?, &adapter_of(&modules(adapter)?));
    let mut out: Vec<String> = found
        .iter()
        .filter(|f| !allowed.iter().any(|(a, _)| a == f))
        .map(|f| {
            format!(
                "solidcraft_kernel::{f} makes a body and goes past the router: give it a facade in crates/kernel/src/unrouted.rs, or name it in ALLOWED in xtask/src/router_gaps.rs with why it may"
            )
        })
        .collect();
    out.extend(
        allowed
            .iter()
            .filter(|(a, _)| !found.contains(*a))
            .map(|(a, _)| format!("solidcraft_kernel::{a} no longer goes past the router: remove its line from ALLOWED in xtask/src/router_gaps.rs")),
    );
    Ok(out)
}

/// The check on the tree at `root`.
pub fn check(root: &Path) -> Result<Vec<String>, String> {
    check_with(&sources(root, ADAPTER)?, &sources(root, ROUTER)?, ALLOWED)
}

fn sources(root: &Path, dir: &str) -> Result<Vec<(String, String)>, String> {
    let base = root.join(dir);
    let mut files = Vec::new();
    crate::solidcore_paths::walk(root, &base, &mut files)?;
    files.sort();
    files
        .into_iter()
        .map(|f| {
            let rel = f.strip_prefix(&base).unwrap_or(&f).to_string_lossy().replace('\\', "/");
            std::fs::read_to_string(&f).map(|text| (rel, text)).map_err(|e| format!("{}: {e}", f.display()))
        })
        .filter(|f| !matches!(f, Ok((rel, _)) if rel.starts_with("stub/") || rel == "stub.rs"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter().map(|(p, t)| ((*p).to_owned(), (*t).to_owned())).collect()
    }

    /// Seen: a maker re-exported at the adapter's root, one that gives a struct holding a body, one
    /// that gives an alias of a type of the interface made with a body, one in a public module, and one the router names itself. Not seen: a question, a private
    /// function, a test's, a maker the router has a facade for and one it names without `pub`. The stub build's
    /// stand-ins of the same names (`sew`, `read`) hide none.
    #[test]
    fn a_maker_left_out_of_test_builds_is_no_tests() {
        let adapter =
            src(&[("lib.rs", "#[cfg(not(test))] pub fn made() -> Body {} #[cfg(all(test, unix))] pub fn block() -> Body {} pub struct Body;")]);
        let router = src(&[("lib.rs", "pub use solidcraft_kernel_solidcore::*;")]);
        let found = passed_on(&modules(&router).unwrap(), &adapter_of(&modules(&adapter).unwrap()));
        assert_eq!(found.iter().map(String::as_str).collect::<Vec<_>>(), ["made"]);
    }

    #[test]
    fn a_maker_past_the_router_is_found() {
        let adapter = src(&[
            (
                "lib.rs",
                "mod sew; pub use sew::{sew, area, Sewn, sewn as made, read, guarded, hidden}; pub mod prism; #[cfg(test)] mod sew_tests; pub struct Body;",
            ),
            (
                "sew.rs",
                "pub struct Sewn { pub body: Option<Body> } pub fn sew() -> Result<Body> {} pub fn sewn() -> Sewn {} pub fn area(b: &Body) -> f64 {}
                 pub type Read = api::Read<Body>; pub fn read() -> Result<Read> {}
                 pub fn guarded() -> Vec<Body> {} pub fn hidden() -> Body {} fn private() -> Body {}",
            ),
            ("sew_tests.rs", "pub fn block() -> Body {}"),
            ("prism.rs", "pub fn prism() -> Body {} pub fn planes() -> usize {}"),
        ]);
        let lib =
            "pub use solidcraft_kernel_solidcore::*; mod unrouted; pub use unrouted::guarded; pub mod named; use solidcraft_kernel_solidcore::hidden;
             #[cfg(not(feature = \"solidcore\"))] pub use stub::{sew, read};";
        let router = src(&[
            ("lib.rs", lib),
            ("unrouted.rs", "use solidcraft_kernel_solidcore::*; pub fn guarded() -> Vec<Body> {}"),
            ("named.rs", "pub use solidcraft_kernel_solidcore::sew;"),
        ]);
        let found = passed_on(&modules(&router).unwrap(), &adapter_of(&modules(&adapter).unwrap()));
        assert_eq!(found.iter().map(String::as_str).collect::<Vec<_>>(), ["made", "named::sew", "prism::prism", "read", "sew"]);
        let why = "a reason";
        let all = [("made", why), ("named::sew", why), ("prism::prism", why), ("read", why), ("sew", why)];
        assert!(check_with(&adapter, &router, &all).unwrap().is_empty());
        let new = check_with(&adapter, &router, &all[1..]).unwrap();
        assert!(new.len() == 1 && new[0].contains("solidcraft_kernel::made makes a body"), "{new:?}");
        let stale = check_with(&adapter, &router, &[&all[..], &[("guarded", why)]].concat()).unwrap();
        assert!(stale.len() == 1 && stale[0].contains("guarded no longer goes past the router"), "{stale:?}");
    }
}
