//! `cargo xtask app-geometry [--print] [--base REF]`: apps compute no geometry
//! (`solidcore/docs/layers.md` §4, `docs/design/kernel-layer.md`, RFC 0003 row 0.1). Vector maths,
//! coordinate arithmetic, transcendentals on coordinates, solves and mesh queries belong in
//! solidcore, one maths library cut into crates; app crates hold state, make the choices and call
//! it. The check keeps a ledger of the functions that still compute geometry, [`LIST`], and the
//! ledger only shrinks: a refactor PR deletes its lines or lowers its counts, and no PR adds one.
//!
//! The crates: every workspace crate outside `solidcore/` and `xtask`, read from `cargo metadata`
//! ([`app_crates`]), so a new crate or a crate a site moves into is scanned like any other. The
//! check reads their non-test Rust, following each crate's module tree from its library and binary
//! roots (a `#[cfg(test)]` or `#[test]` item is left out), and counts, per function, the geometry
//! operations its body (closures, nested blocks and expression macros such as `format!` included)
//! uses, named by [`Finder`]:
//! - vector maths, as a method call: `.dot(v)`, `.cross(v)`, `.normalize()`, `.normalized()`,
//!   `.magnitude()`, `.magnitude2()`, `.distance(p)`, `.distance2(p)`, `.hypot(y)`, `.atan2(x)`,
//!   `.angle(v)`;
//! - component arithmetic, `components`: a `+`, `-`, `*` or `/` (or its assignment form) whose two
//!   sides both read a coordinate, a field named `x`, `y` or `z` (`a.x - b.x`, `u.y * v.z`);
//! - array arithmetic, `arrays`: a `+`, `-`, `*` or `/` (or its assignment form) on array data,
//!   an indexed element (`a[i]`) or an element an iterator adaptor's closure is given
//!   on data a method chain iterates (`a.iter().zip(b).map(|(x, y)| ..)`, [`ELEMENT_CLOSURES`],
//!   [`ITERATORS`]; an `Option`'s `.map` is not), where both sides read such data
//!   (`a[i] - b[i]`, `a[i] * t + b[i] * s`, `(t - u[i]) / (u[i + p] - u[i])`). Spline maths on
//!   coefficient arrays (knot insertion, #32372) passed the coordinate checks unseen. One side
//!   alone with a plain number (`w[i] * 0.5`, `x * k`) is not graded: by name it is as often
//!   layout, timing or index arithmetic;
//! - a transcendental or root on coordinates, by its name: `sqrt`, `cbrt`, `sin`, `cos`, `tan`,
//!   `sin_cos`, `asin`, `acos`, `atan`, `exp`, `ln`, `powi`, `powf`, as a method or a path call
//!   (`f64::sqrt`, `det::sin`), or the kernel's `DetMath` method of that name (`t.det_sin()`), when its receiver or an argument reads a coordinate or a vector op;
//! - solves: `.solve(..)`;
//! - mesh queries: `.raycast(..)`, `.tangent_chain(..)`, the `.triangles` field and
//!   `closest_on_triangle(..)`.
//!
//! A kind of operation the base's ledger grades nowhere (one a change starts grading) joins the
//! ledger as its baseline: its lines and counts are not growth against that base.
//!
//! It is by name, not by type: a method with one of those names counts whoever defines it, and a
//! coordinate is any field named `x`, `y` or `z`. Index and tuple components (`p[0]`, `p.0`) are
//! not graded, so the ledger is a floor of the sites, not a complete count. A function is
//! `<path>:<scope>`, the enclosing inline modules, impl type and function joined by `::`. Nested
//! functions and closures count toward the function they sit in; two functions with one name in
//! one impl type (trait impls) are one site.
//!
//! [`LIST`] holds one site a line, `<path>:<function> <op>=<count>,...`, sorted (the kernel rig's
//! known-failing format).
//!
//! The check judges a change by what it adds, so drift on main never fails a branch or a merge
//! group. It scans the tree at the base the change started from, [`base`]: `git merge-base HEAD
//! REF` with `--base REF` (as `cargo xtask ci --base REF` passes on, so a clone whose `origin` is a
//! fork that is behind is judged against `upstream/main`, #22688), else `git merge-base HEAD
//! origin/main`, else `HEAD~1` (a pull request's merge commit or a merge-queue group's merge or
//! squash commit, whose first parent is the code it lands on; CI fetches two commits for that), else,
//! with no git history at all, the ledger itself. A `--base` git can't find a merge base with fails
//! the check rather than judging against something else. Then:
//! - a site the tree has and the base does not FAILS, unless the ledger names it (a rename moves
//!   its line);
//! - a listed site that uses an operation more often than its line says FAILS: adding maths to a
//!   listed function is a new site too;
//! - a crate whose ledger has more lines, or more operations in all, than the base's ledger FAILS: a
//!   line moved to another crate (or added) is a new site, wherever the function went;
//! - a site the base already had and the ledger does not name is reported (it came from main);
//! - a listed site that no longer computes geometry or is gone, or that uses fewer operations than
//!   its line says, is a warning: its refactor removes or lowers its line.
//!
//! `--print` writes the current sites in the list's format, to regenerate the list or see what a
//! change did.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::{Command, Stdio};

use syn::visit::{self, Visit};

use crate::mesh_decisions::{module_files, relative, test_only, type_name};

pub const LIST: &str = "xtask/app-geometry.txt";

/// The operations of one site, by name, with how often each is used.
pub type Ops = BTreeMap<&'static str, usize>;

/// One app crate: its directory relative to the workspace root (`crates/doc`), and its library and
/// binary root files relative to the same root (`crates/doc/src/lib.rs`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppCrate {
    pub dir: String,
    pub roots: Vec<String>,
}

/// Every workspace crate outside `solidcore/`, `vendor/` and `xtask`, with its library and binary
/// roots, from `cargo metadata --no-deps` run in `root`.
pub fn app_crates(root: &Path) -> Result<Vec<AppCrate>, String> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let out = Command::new(cargo)
        .args(["metadata", "--format-version", "1", "--no-deps"])
        .current_dir(root)
        .output()
        .map_err(|e| format!("cargo metadata: {e}"))?;
    if !out.status.success() {
        return Err(format!("cargo metadata failed:\n{}", String::from_utf8_lossy(&out.stderr)));
    }
    let meta: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|e| format!("cargo metadata: bad JSON: {e}"))?;
    let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    app_crates_in(&meta, &root)
}

/// [`app_crates`] on metadata already read.
pub fn app_crates_in(meta: &serde_json::Value, root: &Path) -> Result<Vec<AppCrate>, String> {
    let rel = |p: &str| -> Option<String> {
        let p = Path::new(p);
        let p = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        p.strip_prefix(root).ok().map(|r| r.to_string_lossy().replace('\\', "/"))
    };
    let mut out = Vec::new();
    for p in meta["packages"].as_array().ok_or("cargo metadata: no packages array")? {
        let Some(dir) = p["manifest_path"].as_str().and_then(|m| Path::new(m).parent()).and_then(|d| rel(&d.to_string_lossy())) else { continue };
        let top = dir.split('/').next().unwrap_or_default();
        if dir.is_empty() || top == "solidcore" || top == "vendor" || dir == "xtask" {
            continue;
        }
        let mut roots: Vec<String> = p["targets"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|t| {
                t["kind"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|k| k.as_str())
                    .any(|k| matches!(k, "lib" | "rlib" | "dylib" | "cdylib" | "staticlib" | "proc-macro" | "bin"))
            })
            .filter_map(|t| t["src_path"].as_str().and_then(rel))
            .collect();
        roots.sort();
        roots.dedup();
        if !roots.is_empty() {
            out.push(AppCrate { dir, roots });
        }
    }
    out.sort_by(|a, b| a.dir.cmp(&b.dir));
    Ok(out)
}

/// Names of the vector operations graded as calls of their own.
const VECTOR_METHODS: &[(&str, usize)] = &[
    ("dot", 1),
    ("cross", 1),
    ("normalize", 0),
    ("normalized", 0),
    ("magnitude", 0),
    ("magnitude2", 0),
    ("distance", 1),
    ("distance2", 1),
    ("hypot", 1),
    ("atan2", 1),
    ("angle", 1),
];

/// Transcendentals and roots, graded when they act on coordinates.
const ON_COORDINATES: &[&str] = &["sqrt", "cbrt", "sin", "cos", "tan", "sin_cos", "asin", "acos", "atan", "exp", "ln", "powi", "powf"];

/// The coordinate fields.
const COORDINATES: &[&str] = &["x", "y", "z"];

/// The graded name of `name` when it is a vector method called with `args` arguments.
fn vector_method(name: &str, args: usize) -> Option<&'static str> {
    VECTOR_METHODS.iter().find(|(n, a)| *n == name && *a == args).map(|(n, _)| *n)
}

/// Whether `e` reads a coordinate (a field `x`, `y` or `z`) or makes a vector call.
fn reads_coordinates(e: &syn::Expr) -> bool {
    struct Seen(bool);
    impl<'ast> Visit<'ast> for Seen {
        fn visit_expr_field(&mut self, f: &'ast syn::ExprField) {
            if let syn::Member::Named(n) = &f.member
                && COORDINATES.iter().any(|c| n == c)
            {
                self.0 = true;
            }
            visit::visit_expr_field(self, f);
        }
        fn visit_expr_method_call(&mut self, m: &'ast syn::ExprMethodCall) {
            if vector_method(&m.method.to_string(), m.args.len()).is_some() {
                self.0 = true;
            }
            visit::visit_expr_method_call(self, m);
        }
    }
    let mut seen = Seen(false);
    seen.visit_expr(e);
    seen.0
}

/// Iterator adaptors whose closure's parameters are the elements of the data iterated
/// (`.map(|x| x * w)`), read as array data by [`reads_array`].
const ELEMENT_CLOSURES: &[&str] = &["map", "for_each", "fold", "try_fold", "reduce", "filter_map", "flat_map", "scan", "inspect"];

/// Whether `e` reads array data: an indexed element (`a[i]`), or an element of the data an
/// iterator adaptor's closure is given (`elements`, the names its parameters bind).
fn reads_array(e: &syn::Expr, elements: &[BTreeSet<String>]) -> bool {
    struct Seen<'a>(bool, &'a [BTreeSet<String>]);
    impl<'ast> Visit<'ast> for Seen<'_> {
        fn visit_expr_index(&mut self, _: &'ast syn::ExprIndex) {
            // the element read, not the index computed (`a[i + 1]` reads `a`'s element)
            self.0 = true;
        }
        fn visit_expr_path(&mut self, p: &'ast syn::ExprPath) {
            if let Some(name) = p.path.get_ident()
                && self.1.iter().any(|set| set.contains(&name.to_string()))
            {
                self.0 = true;
            }
        }
    }
    let mut seen = Seen(false, elements);
    seen.visit_expr(e);
    seen.0
}

/// The methods that start iterating data (`a.iter()`, `pts.windows(2)`, `a.iter().zip(b)`).
const ITERATORS: &[&str] = &["iter", "into_iter", "iter_mut", "par_iter", "windows", "chunks", "chunks_exact", "array_windows", "zip"];

/// Whether `e` is a method chain that iterates data ([`ITERATORS`] somewhere along it): an
/// `Option`'s `.map(|v| ..)` is not one.
fn iterates(e: &syn::Expr) -> bool {
    let mut e = e;
    while let syn::Expr::MethodCall(m) = e {
        if ITERATORS.contains(&m.method.to_string().as_str()) {
            return true;
        }
        e = &m.receiver;
    }
    false
}

/// The names a closure parameter pattern binds (`x`, `(a, b)`, `&p`).
fn bound_names(p: &syn::Pat, out: &mut BTreeSet<String>) {
    match p {
        syn::Pat::Ident(i) => {
            out.insert(i.ident.to_string());
        }
        syn::Pat::Tuple(t) => t.elems.iter().for_each(|e| bound_names(e, out)),
        syn::Pat::Reference(r) => bound_names(&r.pat, out),
        syn::Pat::Type(t) => bound_names(&t.pat, out),
        syn::Pat::Slice(s) => s.elems.iter().for_each(|e| bound_names(e, out)),
        _ => {}
    }
}

const USAGE: &str = "usage: cargo xtask app-geometry [--print] [--base REF]";

/// `--print`, and the `--base` given.
fn parse(args: &[&str]) -> Result<(bool, Option<String>), String> {
    let (mut print, mut base) = (false, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match *a {
            "--print" => print = true,
            "--base" => base = Some(it.next().ok_or(USAGE)?.to_string()),
            other => return Err(format!("unknown argument `{other}`\n{USAGE}")),
        }
    }
    Ok((print, base))
}

/// The ops of a site in the list's format: `dot=2,sqrt=1`.
fn format_ops(ops: &Ops) -> String {
    ops.iter().map(|(op, n)| format!("{op}={n}")).collect::<Vec<_>>().join(",")
}

pub fn run(root: &Path, args: &[&str]) -> Result<(), String> {
    let (print, base_ref) = parse(args)?;
    let crates = app_crates(root)?;
    let found = scan(root, &crates, false)?;
    if print {
        for (site, ops) in &found {
            println!("{site} {}", format_ops(ops));
        }
        return Ok(());
    }
    let text = std::fs::read_to_string(root.join(LIST)).map_err(|e| format!("{LIST}: {e}"))?;
    let base = match base(root, base_ref.as_deref(), &crates) {
        Ok(b) => {
            println!("app-geometry: judging what this tree adds to {}", b.rev);
            Some(b)
        }
        // A base asked for by name is the one to judge against, or none.
        Err(e) if base_ref.is_some() => return Err(e),
        Err(e) => {
            println!("app-geometry: no git base ({e}); judging against {LIST}");
            None
        }
    };
    let dirs: Vec<&str> = crates.iter().map(|c| c.dir.as_str()).collect();
    let judged = Base { sites: base.as_ref().map(|b| &b.sites), list: base.as_ref().and_then(|b| b.list.as_deref()) };
    println!("{}", grade(&text, &found, judged, &dirs).map_err(|e| format!("{LIST}: {e}"))?);
    Ok(())
}

/// The base a change is judged against.
struct BaseTree {
    /// The revision and how it was picked, for the report.
    rev: String,
    sites: BTreeSet<String>,
    /// The ledger at the base, when it has one.
    list: Option<String>,
}

/// What [`grade`] compares with: the base's sites and its ledger, each when known.
#[derive(Clone, Copy, Default)]
struct Base<'a> {
    sites: Option<&'a BTreeSet<String>>,
    list: Option<&'a str>,
}

/// The base this tree started from, its sites and its ledger: `git merge-base HEAD <base_ref>`
/// when a base is given, else the first of `git merge-base HEAD origin/main` and `HEAD~1` that git
/// has, its crates read with `git archive`.
fn base(root: &Path, base_ref: Option<&str>, crates: &[AppCrate]) -> Result<BaseTree, String> {
    let git = |args: &[&str]| -> Option<String> {
        let out = Command::new("git").arg("-C").arg(root).args(args).stderr(Stdio::null()).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned()).filter(|s| !s.is_empty())
    };
    let (rev, how) = match base_ref {
        Some(r) => git(&["merge-base", "HEAD", r])
            .map(|rev| (rev, format!("merge base with {r}")))
            .ok_or_else(|| format!("app-geometry: `git merge-base HEAD {r}` found no merge base: is `{r}` a commit git has (fetched)?"))?,
        None => git(&["merge-base", "HEAD", "origin/main"])
            .map(|r| (r, "merge base with origin/main".to_string()))
            .or_else(|| git(&["rev-parse", "--verify", "-q", "HEAD~1^{commit}"]).map(|r| (r, "HEAD~1".to_string())))
            .ok_or("neither `git merge-base HEAD origin/main` nor HEAD~1 is available")?,
    };
    // One directory per call: tests in one process call this side by side, and a shared directory
    // would be emptied under the other call.
    static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let call = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("xtask-app-geometry-{}-{call}", std::process::id()));
    let sites = sites_at(root, &rev, &dir, crates);
    let _ = std::fs::remove_dir_all(&dir);
    let list = git(&["show", &format!("{rev}:{LIST}")]);
    Ok(BaseTree { rev: format!("{} ({how})", &rev[..rev.len().min(10)]), sites: sites?, list })
}

/// The sites of revision `rev`, its Rust extracted into `dir`. The crates are today's: a crate the
/// revision does not have yet is skipped.
fn sites_at(root: &Path, rev: &str, dir: &Path, crates: &[AppCrate]) -> Result<BTreeSet<String>, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut tops: Vec<&str> = crates.iter().filter_map(|c| c.dir.split('/').next()).collect();
    // The assets' Rust that `#[path]` modules include.
    tops.push("assets");
    tops.sort_unstable();
    tops.dedup();
    // `git archive` fails on a pathspec that matches nothing.
    let present = |c: &&str| {
        Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["cat-file", "-e", &format!("{rev}:{c}")])
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    };
    let mut archive = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["archive", "--format=tar", rev, "--"])
        .args(tops.iter().copied().filter(present).map(|c| format!(":(glob){c}/**/*.rs")))
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("git archive: {e}"))?;
    let stdout = archive.stdout.take().ok_or("git archive: no output")?;
    let tar = Command::new("tar").arg("-x").arg("-C").arg(dir).stdin(stdout).status().map_err(|e| format!("tar: {e}"))?;
    let archived = archive.wait().map_err(|e| format!("git archive: {e}"))?;
    if !archived.success() || !tar.success() {
        return Err(format!("cannot read the crates at {rev}"));
    }
    Ok(scan(dir, crates, true)?.into_keys().collect())
}

/// Every site under `root`: `<path>:<function>` with the operations it uses. With `missing_ok` (an
/// older revision), a crate root that did not exist yet is skipped.
fn scan(root: &Path, crates: &[AppCrate], missing_ok: bool) -> Result<BTreeMap<String, Ops>, String> {
    let mut found = BTreeMap::new();
    let mut files = Vec::new();
    for krate in crates {
        for r in &krate.roots {
            let file = root.join(r);
            if missing_ok && !file.exists() {
                continue;
            }
            // A crate root's submodules sit beside it.
            module_files(&file, true, &mut files)?;
        }
    }
    files.sort();
    files.dedup();
    for path in files {
        let rel = relative(root, &path);
        let source = std::fs::read_to_string(&path).map_err(|e| format!("{rel}: {e}"))?;
        for (function, ops) in sites(&source).map_err(|e| format!("{rel}: {e}"))? {
            found.insert(format!("{rel}:{function}"), ops);
        }
    }
    Ok(found)
}

/// The functions of `source` that compute geometry, with the operations each uses (outside test
/// code).
pub fn sites(source: &str) -> Result<BTreeMap<String, Ops>, String> {
    let ast = syn::parse_file(source).map_err(|e| format!("cannot parse Rust source: {e}"))?;
    let mut finder = Finder { scope: Vec::new(), fns: 0, found: BTreeMap::new(), elements: Vec::new() };
    finder.visit_file(&ast);
    Ok(finder.found)
}

struct Finder {
    /// The enclosing inline modules, impl type and function, outermost first.
    scope: Vec<String>,
    /// How many functions enclose the code being visited: a use belongs to the outermost one.
    fns: usize,
    found: BTreeMap<String, Ops>,
    /// The names the closures of iterator adaptors enclosing the code bind: elements of the data
    /// iterated ([`ELEMENT_CLOSURES`]).
    elements: Vec<BTreeSet<String>>,
}

impl Finder {
    fn note(&mut self, what: &'static str) {
        // Outside any function (a const or static initialiser) the use belongs to that item.
        let site = if self.scope.is_empty() { "<module>".to_owned() } else { self.scope.join("::") };
        *self.found.entry(site).or_default().entry(what).or_default() += 1;
    }

    fn scoped(&mut self, name: String, f: impl FnOnce(&mut Self)) {
        self.scope.push(name);
        f(self);
        self.scope.pop();
    }

    /// A function: inside another function it joins that one (a nested `fn` is part of its
    /// parent's site), otherwise it is a site of its own.
    fn function(&mut self, name: String, f: impl FnOnce(&mut Self)) {
        if self.fns > 0 {
            f(self);
        } else {
            self.fns += 1;
            self.scoped(name, f);
            self.fns -= 1;
        }
    }

    /// A macro's arguments, when they are expressions (`format!`, `vec!`, `assert!`).
    fn macro_args(&mut self, mac: &syn::Macro) {
        let parser = syn::punctuated::Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated;
        if let Ok(args) = mac.parse_body_with(parser) {
            for e in &args {
                self.visit_expr(e);
            }
        } else if let Ok(block) = mac.parse_body_with(syn::Block::parse_within) {
            for s in &block {
                self.visit_stmt(s);
            }
        }
    }
}

impl<'ast> Visit<'ast> for Finder {
    fn visit_item_mod(&mut self, m: &'ast syn::ItemMod) {
        if !test_only(&m.attrs) && m.content.is_some() {
            self.scoped(m.ident.to_string(), |f| visit::visit_item_mod(f, m));
        }
    }

    fn visit_item_fn(&mut self, i: &'ast syn::ItemFn) {
        if !test_only(&i.attrs) {
            self.function(i.sig.ident.to_string(), |f| visit::visit_item_fn(f, i));
        }
    }

    fn visit_item_impl(&mut self, i: &'ast syn::ItemImpl) {
        if !test_only(&i.attrs) {
            self.scoped(type_name(&i.self_ty), |f| visit::visit_item_impl(f, i));
        }
    }

    fn visit_impl_item_fn(&mut self, i: &'ast syn::ImplItemFn) {
        if !test_only(&i.attrs) {
            self.function(i.sig.ident.to_string(), |f| visit::visit_impl_item_fn(f, i));
        }
    }

    fn visit_item_trait(&mut self, i: &'ast syn::ItemTrait) {
        if !test_only(&i.attrs) {
            self.scoped(i.ident.to_string(), |f| visit::visit_item_trait(f, i));
        }
    }

    fn visit_trait_item_fn(&mut self, i: &'ast syn::TraitItemFn) {
        if !test_only(&i.attrs) {
            self.function(i.sig.ident.to_string(), |f| visit::visit_trait_item_fn(f, i));
        }
    }

    fn visit_item_const(&mut self, i: &'ast syn::ItemConst) {
        if !test_only(&i.attrs) {
            self.scoped(i.ident.to_string(), |f| visit::visit_item_const(f, i));
        }
    }

    fn visit_item_static(&mut self, i: &'ast syn::ItemStatic) {
        if !test_only(&i.attrs) {
            self.scoped(i.ident.to_string(), |f| visit::visit_item_static(f, i));
        }
    }

    fn visit_stmt(&mut self, s: &'ast syn::Stmt) {
        if let syn::Stmt::Local(l) = s
            && test_only(&l.attrs)
        {
            return;
        }
        visit::visit_stmt(self, s);
    }

    fn visit_expr_method_call(&mut self, e: &'ast syn::ExprMethodCall) {
        let name = e.method.to_string();
        // `a.det_sin()` (the kernel's `DetMath`) is `a.sin()` with the same bits everywhere.
        let std_name = name.strip_prefix("det_").unwrap_or(&name);
        if let Some(what) = vector_method(&name, e.args.len()) {
            self.note(what);
        } else if let Some(what) = ON_COORDINATES.iter().find(|n| **n == std_name)
            && (reads_coordinates(&e.receiver) || e.args.iter().any(reads_coordinates))
        {
            self.note(what);
        } else {
            match name.as_str() {
                "solve" => self.note("solve"),
                "raycast" => self.note("raycast"),
                "tangent_chain" => self.note("tangent_chain"),
                _ => {}
            }
        }
        if !ELEMENT_CLOSURES.contains(&name.as_str()) || !iterates(&e.receiver) {
            visit::visit_expr_method_call(self, e);
            return;
        }
        // an adaptor's closure: its parameters are the data's elements inside it
        self.visit_expr(&e.receiver);
        for a in &e.args {
            if let syn::Expr::Closure(c) = a {
                let mut names = BTreeSet::new();
                c.inputs.iter().for_each(|p| bound_names(p, &mut names));
                self.elements.push(names);
                self.visit_expr(&c.body);
                self.elements.pop();
            } else {
                self.visit_expr(a);
            }
        }
    }

    fn visit_expr_call(&mut self, e: &'ast syn::ExprCall) {
        if let syn::Expr::Path(p) = e.func.as_ref()
            && let Some(last) = p.path.segments.last()
        {
            let name = last.ident.to_string();
            if name == "closest_on_triangle" {
                self.note("closest_on_triangle");
            } else if p.path.segments.len() > 1
                && let Some(what) = ON_COORDINATES.iter().find(|n| **n == name)
                && e.args.iter().any(reads_coordinates)
            {
                self.note(what);
            }
        }
        visit::visit_expr_call(self, e);
    }

    fn visit_expr_field(&mut self, e: &'ast syn::ExprField) {
        if let syn::Member::Named(name) = &e.member
            && name == "triangles"
        {
            self.note("triangles");
        }
        visit::visit_expr_field(self, e);
    }

    fn visit_expr_binary(&mut self, e: &'ast syn::ExprBinary) {
        use syn::BinOp::*;
        if matches!(e.op, Add(_) | Sub(_) | Mul(_) | Div(_) | AddAssign(_) | SubAssign(_) | MulAssign(_) | DivAssign(_))
            && reads_coordinates(&e.left)
            && reads_coordinates(&e.right)
        {
            self.note("components");
        } else if matches!(e.op, Add(_) | Sub(_) | Mul(_) | Div(_) | AddAssign(_) | SubAssign(_) | MulAssign(_) | DivAssign(_)) {
            // arithmetic between array data on both sides (`a[i] - b[i]`, `a[i] * t + b[i] * s`,
            // `.map(|(x, y)| x * y)`): one side alone with a plain number is too often layout or
            // timing to grade by name
            if reads_array(&e.left, &self.elements) && reads_array(&e.right, &self.elements) {
                self.note("arrays");
            }
        }
        visit::visit_expr_binary(self, e);
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        self.macro_args(mac);
        visit::visit_macro(self, mac);
    }
}

/// The crate directory of a site: the longest of `dirs` its path starts in.
fn crate_of<'a>(site: &str, dirs: &[&'a str]) -> &'a str {
    dirs.iter().filter(|d| site.starts_with(&format!("{d}/"))).max_by_key(|d| d.len()).copied().unwrap_or("?")
}

/// A ledger line: a site and the counts of its operations by name.
type Line<'a> = (&'a str, BTreeMap<String, usize>);

/// A ledger's lines: each site with its operations. A line whose operations are not
/// `<op>=<count>,...` is an error.
fn parse_list(text: &str) -> Result<Vec<Line<'_>>, String> {
    let mut out = Vec::new();
    for (site, ops) in crate::kernel_cases::known_failing(text)? {
        let mut m = BTreeMap::new();
        for op in ops.split(',') {
            let parsed = op.split_once('=').and_then(|(name, n)| Some((name.trim(), n.trim().parse::<usize>().ok()?)));
            let Some((name, n)) = parsed.filter(|(name, n)| !name.is_empty() && *n > 0) else {
                return Err(format!("{site}: `{op}` is not `<op>=<count>` (`cargo xtask app-geometry --print` writes the format)"));
            };
            m.insert(name.to_owned(), n);
        }
        out.push((site, m));
    }
    Ok(out)
}

/// Per crate: how many ledger lines, and how many operations in all.
fn per_crate(listed: &[Line<'_>], dirs: &[&str]) -> BTreeMap<String, (usize, usize)> {
    let mut n: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for (site, ops) in listed {
        let e = n.entry(crate_of(site, dirs).to_owned()).or_default();
        e.0 += 1;
        e.1 += ops.values().sum::<usize>();
    }
    n
}

/// A site's name without its directories: its file and function (`weld_groove.rs:lerp`).
fn site_name(site: &str) -> &str {
    site.rsplit_once('/').map_or(site, |(_, name)| name)
}

/// Per crate: the lines of `listed` that moved in with their file from another crate. Each is a
/// line `before` lacks whose site name ([`site_name`]) a line of `before` in another crate has, that
/// line gone from `listed`; each line of `before` moves once. Also a failure for each moved line
/// that counts an operation more often than its line at the base.
fn moved_in(listed: &[Line<'_>], before: &[Line<'_>], dirs: &[&str]) -> (BTreeMap<String, (usize, usize)>, Vec<String>) {
    let mut taken = BTreeSet::new();
    let mut n: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut raised = Vec::new();
    for (site, ops) in listed {
        if before.iter().any(|(b, _)| b == site) {
            continue;
        }
        let krate = crate_of(site, dirs);
        // A line still listed where it was has not moved: its copy is a new line.
        let from = before.iter().find(|(b, _)| {
            site_name(b) == site_name(site) && crate_of(b, dirs) != krate && !taken.contains(b) && !listed.iter().any(|(l, _)| l == b)
        });
        if let Some((b, was)) = from {
            taken.insert(*b);
            let e = n.entry(krate.to_owned()).or_default();
            e.0 += 1;
            e.1 += ops.values().sum::<usize>();
            let gained: Vec<String> = ops
                .iter()
                .filter_map(|(op, k)| {
                    let had = was.get(op).copied().unwrap_or(0);
                    (*k > had).then(|| format!("{op} {k} (was {had})"))
                })
                .collect();
            if !gained.is_empty() {
                raised.push(format!("GREW: {site} moved in from {b} with more operations: {}", gained.join(", ")));
            }
        }
    }
    (n, raised)
}

/// The gate. A site in `found` that the base lacks and `list` does not name fails: this change
/// added it. A listed site that uses an operation more than its line says fails. A crate whose
/// lines or operations in `list` outnumber those in the base's ledger fails, unless the extra lines
/// moved in with their files, site names unchanged ([`moved_in`]); then the lines and operations of
/// all crates together must not outnumber the base's. A site the base
/// already had that `list` does not name is reported, and a listed site that is not found or does
/// less than its line says is a warning; neither fails. Without a base, the list is the base.
fn grade(list: &str, found: &BTreeMap<String, Ops>, base: Base<'_>, dirs: &[&str]) -> Result<String, String> {
    let listed = parse_list(list)?;
    let by_site: BTreeMap<&str, &BTreeMap<String, usize>> = listed.iter().map(|(s, o)| (*s, o)).collect();
    let (mut failures, mut from_main, mut notes) = (Vec::new(), Vec::new(), Vec::new());
    for (site, ops) in found {
        if let Some(line) = by_site.get(site.as_str()) {
            let gained: Vec<String> = ops
                .iter()
                .filter_map(|(op, n)| {
                    let had = line.get(*op).copied().unwrap_or(0);
                    (*n > had).then(|| format!("{op} {n} (listed {had})"))
                })
                .collect();
            if !gained.is_empty() {
                failures.push(format!(
                    "GAINED: {site} computes more geometry than its line lists: {}; move the maths into solidcore instead",
                    gained.join(", ")
                ));
            } else if line.iter().any(|(op, n)| ops.get(op.as_str()).copied().unwrap_or(0) < *n) {
                notes.push(format!("warning: LOWER: {site} now does {}; lower its line (`--print`)", format_ops(ops)));
            }
            continue;
        }
        if base.sites.is_some_and(|b| b.contains(site)) {
            from_main.push(format!(
                "UNLISTED: {site} ({}) was already at the base; `cargo xtask app-geometry --print` regenerates the list",
                format_ops(ops)
            ));
        } else {
            failures.push(format!(
                "NEW: {site} computes geometry ({}): call solidcore for it instead; app crates hold state and compute no geometry",
                format_ops(ops)
            ));
        }
    }
    for (site, _) in &listed {
        if !found.contains_key(*site) {
            notes.push(format!("warning: STALE: {site} no longer computes geometry (or is gone): remove its line"));
        }
    }
    let now = per_crate(&listed, dirs);
    // A base ledger in the format before counts (`dot,cross`) gives no crate totals to hold to.
    if let Some(before) = base.list.and_then(|b| parse_list(b).ok()) {
        // An operation the base's ledger grades nowhere is one this change starts grading: its
        // counts join the ledger as the baseline, not as growth (the next change is held to them).
        let graded: BTreeSet<&str> = before.iter().flat_map(|(_, o)| o.keys().map(String::as_str)).collect();
        let known: Vec<Line<'_>> = listed
            .iter()
            .map(|(site, ops)| {
                (*site, ops.iter().filter(|(op, _)| graded.contains(op.as_str())).map(|(op, n)| (op.clone(), *n)).collect::<BTreeMap<_, _>>())
            })
            .filter(|(_, ops)| !ops.is_empty())
            .collect();
        let now = per_crate(&known, dirs);
        let (moved, raised) = moved_in(&known, &before, dirs);
        failures.extend(raised);
        let before = per_crate(&before, dirs);
        for (krate, (lines, ops)) in &now {
            let (was_lines, was_ops) = before.get(krate).copied().unwrap_or_default();
            let (in_lines, in_ops) = moved.get(krate).copied().unwrap_or_default();
            if *lines > was_lines + in_lines || *ops > was_ops + in_ops {
                failures.push(format!(
                    "GREW: {krate}'s lines in {LIST} went from {was_lines} lines and {was_ops} operations to {lines} and {ops}: a line may not move to another crate (unless with its file, its site name unchanged) or be added"
                ));
            }
        }
        let total = |n: &BTreeMap<String, (usize, usize)>| n.values().fold((0, 0), |(l, o), (a, b)| (l + a, o + b));
        let ((lines, ops), (was_lines, was_ops)) = (total(&now), total(&before));
        if lines > was_lines || ops > was_ops {
            failures.push(format!(
                "GREW: all crates' lines in {LIST} went from {was_lines} lines and {was_ops} operations to {lines} and {ops}: a line that moves with its file leaves its old crate"
            ));
        }
    }
    let by_crate = now.iter().map(|(c, (l, _))| format!("{} {l}", c.trim_start_matches("crates/"))).collect::<Vec<_>>().join(", ");
    let notes: Vec<String> = from_main.into_iter().chain(notes).collect();
    let notes = if notes.is_empty() { String::new() } else { format!("\n  {}", notes.join("\n  ")) };
    if failures.is_empty() {
        Ok(format!("app-geometry: {} sites compute geometry ({by_crate}); no new ones{notes}", listed.len()))
    } else {
        Err(format!("{} problem(s) (listed: {by_crate}):\n  {}{notes}", failures.len(), failures.join("\n  ")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ops(pairs: &[(&'static str, usize)]) -> Ops {
        pairs.iter().copied().collect()
    }

    #[test]
    fn geometry_is_found_per_function_outside_tests() {
        let s = sites(
            r#"
            fn tilt(n: V, u: V) -> f64 { n.dot(u).acos() }
            struct Rig;
            impl Rig {
                fn frame(&self, a: V, b: V) -> V { let f = |x: V| x.cross(b); f(a).normalized().cross(a) }
                fn nested(&self) { fn inner(a: V) -> f64 { a.magnitude() } let _ = inner; }
                fn plain(&self, a: f64) -> f64 { a.sqrt() + a.sin() }
                fn arity(&self, a: V) -> f64 { a.dot() }
            }
            fn in_macro(a: V, b: V) -> String { format!("{}", a.distance(b)) }
            fn mesh(m: &Mesh) -> usize { m.triangles.len() }
            #[cfg(test)] mod tests { fn fixture(a: V, b: V) { a.dot(b); } }
            #[test] fn t(a: V, b: V) { a.dot(b); }
            mod inner { fn nearest(p: V) -> V { closest_on_triangle(p, p, p, p) } }
            "#,
        )
        .unwrap();
        let keys: Vec<&str> = s.keys().map(String::as_str).collect();
        assert_eq!(keys, ["Rig::frame", "Rig::nested", "in_macro", "inner::nearest", "mesh", "tilt"]);
        assert_eq!(s["Rig::frame"], ops(&[("cross", 2), ("normalized", 1)]));
        assert_eq!(s["Rig::nested"], ops(&[("magnitude", 1)]), "a nested fn counts toward its parent");
        assert_eq!(s["tilt"], ops(&[("acos", 1), ("dot", 1)]), "acos of a dot is on coordinates");
        assert!(sites("invalid Rust {{").is_err(), "unparseable source fails closed");
    }

    #[test]
    fn component_arithmetic_and_transcendentals_on_coordinates_count() {
        let s = sites(
            r#"
            fn cross2(a: P, b: P) -> f64 { a.x * b.y - a.y * b.x }
            fn len(p: P, q: P) -> f64 { ((p.x - q.x).powi(2) + (p.y - q.y).powi(2)).sqrt() }
            fn turn(p: P, t: f64) -> f64 { f64::cos(t) * p.x + det::sin(p.y) }
            fn layout(r: R) -> f64 { r.x + 4.0 * r.w }
            fn grow(a: &mut P, b: P) { a.x += b.x; }
            fn scalar(a: f64) -> f64 { a.sqrt() * a.cos() }
            fn det_turn(p: P, t: f64) -> f64 { t.det_cos() * p.x + p.y.det_sin() + (p.x - t).det_powi(2) }
            fn det_scalar(a: f64) -> f64 { a.sqrt() * a.det_cos() }
            fn det_angle(u: P) -> f64 { u.y.det_atan2(u.x) }
            fn det_len(v: P) -> f64 { v.x.det_hypot(v.y) }
            "#,
        )
        .unwrap();
        assert_eq!(s["cross2"], ops(&[("components", 3)]));
        assert_eq!(s["len"], ops(&[("components", 3), ("powi", 2), ("sqrt", 1)]));
        assert_eq!(s["turn"], ops(&[("components", 1), ("sin", 1)]), "cos of a plain angle is not on coordinates; sin of one is");
        assert_eq!(s["grow"], ops(&[("components", 1)]));
        assert!(!s.contains_key("layout"), "one side without a coordinate is layout, not geometry");
        assert!(!s.contains_key("scalar"));
        assert_eq!(s["det_turn"], ops(&[("components", 2), ("powi", 1), ("sin", 1)]), "DetMath methods count as the std method they replace");
        assert!(!s.contains_key("det_scalar"), "det_cos of a plain angle is not on coordinates");
        assert!(
            !s.contains_key("det_angle") && !s.contains_key("det_len"),
            "det_atan2 and det_hypot are not graded, as `det::atan2` and `f64::hypot` were not"
        );
    }

    /// Arithmetic between array data counts (#32372: Boehm knot insertion on coefficient arrays
    /// in an app crate passed unseen): both sides read indexed or iterated elements. One element
    /// with plain numbers, and integer index arithmetic, do not.
    #[test]
    fn arithmetic_on_array_data_counts() {
        let s = sites(
            r#"
            fn insert(p: &[f64], u: &[f64], t: f64, i: usize) -> Vec<f64> {
                let a = (t - u[i]) / (u[i + 3] - u[i]);
                vec![p[i] * a + p[i - 1] * (1.0 - a)]
            }
            fn lerp_rows(a: &[f64], b: &[f64], t: f64, i: usize) -> f64 { a[i] * t + b[i] * (1.0 - t) }
            fn blend(a: &[f64], b: &[f64]) -> Vec<f64> { a.iter().zip(b).map(|(x, y)| x - y).collect() }
            fn grow(c: &mut [f64], d: &[f64], i: usize) { c[i] += d[i]; }
            fn scale(w: &[f64], k: f64) -> Vec<f64> { w.iter().map(|x| x * k * 0.5).collect() }
            fn offsets(o: &[usize], n: usize) -> usize { o[n] + 1 + o.len() }
            fn tally(v: &[u32]) -> u32 { v.iter().map(|x| x + 1).sum() }
            fn layout(w: f64, h: f64) -> f64 { w * 0.5 + h }
            fn shift(o: Option<P>, r: R) -> Option<R> { o.map(|item| r.min + (item.drawn - item.target)) }
            "#,
        )
        .unwrap();
        assert_eq!(s["insert"], ops(&[("arrays", 3)]), "the knot span, the ratio and the blend of two coefficients");
        assert_eq!(s["lerp_rows"], ops(&[("arrays", 1)]), "`a[i] * t + b[i] * (1.0 - t)`: the sum of two coefficients");
        assert_eq!(s["blend"], ops(&[("arrays", 1)]), "two adaptor elements");
        assert_eq!(s["grow"], ops(&[("arrays", 1)]));
        assert!(!s.contains_key("scale"), "one element with plain numbers is not graded");
        assert!(!s.contains_key("offsets") && !s.contains_key("tally"), "integer index arithmetic is not graded");
        assert!(!s.contains_key("layout"), "plain scalars without array data are not graded");
        assert!(!s.contains_key("shift"), "an Option's map gives no array elements");
    }

    /// A kind of operation the base's ledger grades nowhere joins the ledger as its baseline:
    /// its new lines and counts are not growth. A kind the base grades still may not grow.
    #[test]
    fn a_newly_graded_operation_joins_the_ledger_without_growing_it() {
        let dirs = ["crates/doc"];
        let before = "crates/doc/src/a.rs:tilt dot=1\n";
        let list = "crates/doc/src/a.rs:tilt arrays=2,dot=1\ncrates/doc/src/b.rs:knots arrays=7\n";
        let mut found = BTreeMap::new();
        found.insert("crates/doc/src/a.rs:tilt".to_owned(), ops(&[("arrays", 2), ("dot", 1)]));
        found.insert("crates/doc/src/b.rs:knots".to_owned(), ops(&[("arrays", 7)]));
        let at_base: BTreeSet<String> = found.keys().cloned().collect();
        assert!(grade(list, &found, Base { sites: Some(&at_base), list: Some(before) }, &dirs).is_ok());
        let grown = "crates/doc/src/a.rs:tilt arrays=2,dot=2\ncrates/doc/src/b.rs:knots arrays=7\n";
        let mut more = found.clone();
        more.insert("crates/doc/src/a.rs:tilt".to_owned(), ops(&[("arrays", 2), ("dot", 2)]));
        let err = grade(grown, &more, Base { sites: Some(&at_base), list: Some(before) }, &dirs).unwrap_err();
        assert!(err.contains("GREW"), "{err}");
    }

    const DIRS: [&str; 4] = ["crates/doc", "crates/kernel", "crates/kernel/services", "crates/ui-egui"];
    const LISTED: &str = "# comment\ncrates/doc/src/a.rs:tilt dot=1\ncrates/ui-egui/src/b.rs:near dot=1\n";

    fn found(names: &[&str]) -> BTreeMap<String, Ops> {
        names.iter().map(|n| (n.to_string(), ops(&[("dot", 1)]))).collect()
    }

    fn base(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    fn at<'a>(sites: &'a BTreeSet<String>, list: Option<&'a str>) -> Base<'a> {
        Base { sites: Some(sites), list }
    }

    const BOTH: [&str; 2] = ["crates/doc/src/a.rs:tilt", "crates/ui-egui/src/b.rs:near"];

    #[test]
    fn listed_sites_pass_and_counts_are_per_crate() {
        let ok = grade(LISTED, &found(&BOTH), at(&base(&BOTH), Some(LISTED)), &DIRS).unwrap();
        assert!(ok.contains("doc 1, ui-egui 1"), "{ok}");
        assert_eq!(crate_of("crates/kernel/services/src/a.rs:f", &DIRS), "crates/kernel/services");
        assert_eq!(crate_of("crates/kernel/src/a.rs:f", &DIRS), "crates/kernel");
    }

    #[test]
    fn a_site_the_branch_adds_fails() {
        let now = found(&["crates/doc/src/a.rs:tilt", "crates/ui-egui/src/b.rs:near", "crates/doc/src/a.rs:pick"]);
        let e = grade(LISTED, &now, at(&base(&BOTH), None), &DIRS).unwrap_err();
        assert!(e.contains("NEW: crates/doc/src/a.rs:pick"), "{e}");
        let e = grade(LISTED, &now, Base::default(), &DIRS).unwrap_err();
        assert!(e.contains("NEW: crates/doc/src/a.rs:pick"), "without a base the list is the base: {e}");
    }

    #[test]
    fn a_listed_site_that_gains_operations_fails() {
        let mut now = found(&BOTH);
        now.insert("crates/doc/src/a.rs:tilt".into(), ops(&[("dot", 2)]));
        let e = grade(LISTED, &now, at(&base(&BOTH), Some(LISTED)), &DIRS).unwrap_err();
        assert!(e.contains("GAINED: crates/doc/src/a.rs:tilt") && e.contains("dot 2 (listed 1)"), "{e}");
        now.insert("crates/doc/src/a.rs:tilt".into(), ops(&[("dot", 1), ("sqrt", 1)]));
        let e = grade(LISTED, &now, at(&base(&BOTH), Some(LISTED)), &DIRS).unwrap_err();
        assert!(e.contains("sqrt 1 (listed 0)"), "{e}");
        // doing less only asks for a lower line
        let listed = "crates/doc/src/a.rs:tilt dot=3\ncrates/ui-egui/src/b.rs:near dot=1\n";
        let ok = grade(listed, &found(&BOTH), at(&base(&BOTH), Some(listed)), &DIRS).unwrap();
        assert!(ok.contains("warning: LOWER: crates/doc/src/a.rs:tilt"), "{ok}");
    }

    #[test]
    fn a_line_that_moves_to_another_crate_fails() {
        // the function moved from doc to ui-egui, and its line with it
        let moved = "crates/ui-egui/src/b.rs:near dot=1\ncrates/ui-egui/src/b.rs:tilt dot=1\n";
        let now = found(&["crates/ui-egui/src/b.rs:near", "crates/ui-egui/src/b.rs:tilt"]);
        let e = grade(moved, &now, at(&base(&BOTH), Some(LISTED)), &DIRS).unwrap_err();
        assert!(e.contains("GREW: crates/ui-egui's lines") && e.contains("from 1 lines"), "{e}");
        // a rename inside its crate keeps the crate's count
        let renamed = "crates/doc/src/a.rs:tilt_to dot=1\ncrates/ui-egui/src/b.rs:near dot=1\n";
        let now = found(&["crates/doc/src/a.rs:tilt_to", "crates/ui-egui/src/b.rs:near"]);
        assert!(grade(renamed, &now, at(&base(&BOTH), Some(LISTED)), &DIRS).is_ok());
        // raising a line's count in the ledger fails too
        let raised = "crates/doc/src/a.rs:tilt dot=2\ncrates/ui-egui/src/b.rs:near dot=1\n";
        let e = grade(raised, &found(&BOTH), at(&base(&BOTH), Some(LISTED)), &DIRS).unwrap_err();
        assert!(e.contains("GREW: crates/doc's"), "{e}");
        // a base ledger in the old format holds no totals
        assert!(
            grade(moved, &found(&["crates/ui-egui/src/b.rs:near", "crates/ui-egui/src/b.rs:tilt"]), at(&base(&BOTH), Some("a.rs:x dot\n")), &DIRS)
                .is_ok()
        );
    }

    #[test]
    fn a_line_that_moves_with_its_file_keeps_it() {
        // a.rs moved from doc to ui-egui, its function's name and line unchanged
        let moved = "crates/ui-egui/src/a.rs:tilt dot=1\ncrates/ui-egui/src/b.rs:near dot=1\n";
        let now = found(&["crates/ui-egui/src/a.rs:tilt", "crates/ui-egui/src/b.rs:near"]);
        let ok = grade(moved, &now, at(&base(&BOTH), Some(LISTED)), &DIRS).unwrap();
        assert!(ok.contains("ui-egui 2"), "{ok}");
        // a new site in the crate it moved to still fails
        let added = "crates/ui-egui/src/a.rs:tilt dot=1\ncrates/ui-egui/src/b.rs:near dot=1\ncrates/ui-egui/src/c.rs:pick dot=1\n";
        let now = found(&["crates/ui-egui/src/a.rs:tilt", "crates/ui-egui/src/b.rs:near", "crates/ui-egui/src/c.rs:pick"]);
        let e = grade(added, &now, at(&base(&BOTH), Some(LISTED)), &DIRS).unwrap_err();
        assert!(e.contains("GREW: crates/ui-egui's lines") && e.contains("GREW: all crates'"), "{e}");
        // so does a copy whose line also stays where it was, even when another line goes to pay for it
        let kept = "crates/doc/src/a.rs:tilt dot=1\ncrates/ui-egui/src/a.rs:tilt dot=1\ncrates/ui-egui/src/b.rs:near dot=1\n";
        let now = found(&["crates/doc/src/a.rs:tilt", "crates/ui-egui/src/a.rs:tilt", "crates/ui-egui/src/b.rs:near"]);
        let e = grade(kept, &now, at(&base(&BOTH), Some(LISTED)), &DIRS).unwrap_err();
        assert!(e.contains("GREW: all crates'"), "{e}");
        let three = "crates/doc/src/a.rs:tilt dot=1\ncrates/doc/src/c.rs:pick dot=1\ncrates/ui-egui/src/b.rs:near dot=1\n";
        let at_base = base(&["crates/doc/src/a.rs:tilt", "crates/doc/src/c.rs:pick", "crates/ui-egui/src/b.rs:near"]);
        let e = grade(kept, &now, at(&at_base, Some(three)), &DIRS).unwrap_err();
        assert!(e.contains("GREW: crates/ui-egui's lines"), "{e}");
        // and a moved line with more operations, even when another line in its new crate goes
        let raised = "crates/ui-egui/src/a.rs:tilt dot=2\n";
        let now: BTreeMap<String, Ops> = [("crates/ui-egui/src/a.rs:tilt".to_string(), ops(&[("dot", 2)]))].into();
        let e = grade(raised, &now, at(&base(&BOTH), Some(LISTED)), &DIRS).unwrap_err();
        assert!(e.contains("GREW: crates/ui-egui/src/a.rs:tilt moved in from crates/doc/src/a.rs:tilt") && e.contains("dot 2 (was 1)"), "{e}");
    }

    #[test]
    fn a_site_already_at_the_base_only_reports() {
        let now = found(&["crates/doc/src/a.rs:tilt", "crates/ui-egui/src/b.rs:near", "crates/doc/src/c.rs:merged"]);
        let ok = grade(LISTED, &now, at(&base(&["crates/doc/src/c.rs:merged"]), None), &DIRS).unwrap();
        assert!(ok.contains("UNLISTED: crates/doc/src/c.rs:merged"), "{ok}");
    }

    #[test]
    fn a_stale_listed_site_warns_but_passes() {
        let ok = grade(LISTED, &found(&["crates/doc/src/a.rs:tilt"]), at(&base(&BOTH), None), &DIRS).unwrap();
        assert!(ok.contains("warning: STALE: crates/ui-egui/src/b.rs:near"), "{ok}");
        assert!(grade(LISTED, &found(&["crates/doc/src/a.rs:tilt"]), Base::default(), &DIRS).is_ok());
    }

    #[test]
    fn the_list_is_sorted_with_counted_operations() {
        assert!(grade("b.rs:near dot=1\na.rs:tilt dot=1\n", &found(&["a.rs:tilt", "b.rs:near"]), Base::default(), &DIRS).is_err());
        assert!(grade("a.rs:tilt\n", &found(&["a.rs:tilt"]), Base::default(), &DIRS).is_err());
        let e = grade("a.rs:tilt dot\n", &found(&["a.rs:tilt"]), Base::default(), &DIRS).unwrap_err();
        assert!(e.contains("is not `<op>=<count>`"), "{e}");
        assert!(grade("a.rs:tilt dot=0\n", &found(&["a.rs:tilt"]), Base::default(), &DIRS).is_err());
    }

    #[test]
    fn app_crates_come_from_metadata_without_solidcore_or_xtask() {
        let root = Path::new("/w");
        let meta: serde_json::Value = serde_json::from_str(
            r#"{"packages":[
                {"manifest_path":"/w/crates/doc/Cargo.toml","targets":[{"kind":["lib"],"src_path":"/w/crates/doc/src/lib.rs"},{"kind":["test"],"src_path":"/w/crates/doc/tests/a.rs"}]},
                {"manifest_path":"/w/apps/cli/Cargo.toml","targets":[{"kind":["bin"],"src_path":"/w/apps/cli/src/main.rs"}]},
                {"manifest_path":"/w/crates/kernel/services/Cargo.toml","targets":[{"kind":["lib"],"src_path":"/w/crates/kernel/services/src/lib.rs"}]},
                {"manifest_path":"/w/solidcore/crates/cad-geom/Cargo.toml","targets":[{"kind":["lib"],"src_path":"/w/solidcore/crates/cad-geom/src/lib.rs"}]},
                {"manifest_path":"/w/xtask/Cargo.toml","targets":[{"kind":["bin"],"src_path":"/w/xtask/src/main.rs"}]}]}"#,
        )
        .unwrap();
        let got = app_crates_in(&meta, root).unwrap();
        let dirs: Vec<&str> = got.iter().map(|c| c.dir.as_str()).collect();
        assert_eq!(dirs, ["apps/cli", "crates/doc", "crates/kernel/services"]);
        assert_eq!(got[1].roots, ["crates/doc/src/lib.rs"], "test targets are not roots");
    }

    /// Judged against the base this tree started from (in a merge-queue group, the code it lands
    /// on), so only this change's own additions can fail it, never drift on main.
    #[test]
    fn the_workspace_has_no_new_app_geometry() {
        run(Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap(), &[]).unwrap();
    }

    /// #22688: `--base REF` names the base (as `ci --base REF` passes it on); a base git has no merge
    /// base with fails rather than falling back to origin/main or HEAD~1; anything else is refused.
    #[test]
    fn a_base_is_taken_by_name_and_one_git_lacks_fails() {
        assert_eq!(parse(&[]).unwrap(), (false, None));
        assert_eq!(parse(&["--print", "--base", "upstream/main"]).unwrap(), (true, Some("upstream/main".into())));
        assert!(parse(&["--base"]).is_err());
        assert!(parse(&["--bse", "x"]).unwrap_err().contains("unknown argument `--bse`"));
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let crates = app_crates(root).unwrap();
        let e = super::base(root, Some("no-such-ref-22688"), &crates).map(|_| ()).unwrap_err();
        assert!(e.contains("no-such-ref-22688") && e.contains("no merge base"), "{e}");
        let e = run(root, &["--base", "no-such-ref-22688"]).unwrap_err();
        assert!(e.contains("no-such-ref-22688"), "{e}");
        // HEAD itself is a base git always has: its merge base with HEAD is HEAD.
        if let Ok(b) = super::base(root, Some("HEAD"), &crates) {
            assert!(b.rev.contains("merge base with HEAD"), "{}", b.rev);
        }
    }
}
