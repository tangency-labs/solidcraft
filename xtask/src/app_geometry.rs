//! `cargo xtask app-geometry [--print] [--base REF]`: apps compute no geometry
//! (`docs/design/kernel-layer.md`, RFC 0003 row 0.1). Vector maths, coordinate arithmetic,
//! transcendentals on coordinates, solves and mesh queries belong in the kernel (scx); app crates
//! hold state, make the choices and call it through `solidcraft_kernel`. The check keeps a ledger of the functions that still compute geometry, [`LIST`], and the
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
//! - vector maths, as a free function (architecture audit c13, 7.5): a call named `dot`, `cross`,
//!   `length`, `unit`, `normalize` or `normalized` (counted under that name), and, as
//!   `vector_fn`, any other call through a `vector`, `vec` or `affine` module path
//!   (`vector::sub(a, b)`) or of a name the file `use`s from one;
//! - component arithmetic, `components`: a `+`, `-`, `*` or `/` (or its assignment form) whose two
//!   sides both read a coordinate, a field named `x`, `y` or `z` or an index component `[0]`,
//!   `[1]` or `[2]` (`a.x - b.x`, `u.y * v.z`, `a[0] * b[1]`);
//! - a transcendental or root on coordinates, by its name: `sqrt`, `cbrt`, `sin`, `cos`, `tan`,
//!   `sin_cos`, `asin`, `acos`, `atan`, `exp`, `ln`, `powi`, `powf`, as a method or a path call
//!   (`f64::sqrt`, `det::sin`), or the kernel's `DetMath` method of that name (`t.det_sin()`), when its receiver or an argument reads a coordinate or a vector op;
//! - solves: `.solve(..)`;
//! - mesh queries: `.raycast(..)`, `.tangent_chain(..)`, the `.triangles` field and
//!   `closest_on_triangle(..)`. Handing the whole triangle array on is no query and does not count:
//!   `Arc::ptr_eq(&a.triangles, &b.triangles)`, `a.triangles = ..`, and `a.triangles.clone()` stored
//!   as it is in a field (`b.triangles = a.triangles.clone()`, `Mesh { triangles: a.triangles.clone() }`).
//!   A clone put anywhere else can be walked, and counts.
//!
//! It is by name, not by type: a method with one of those names counts whoever defines it, and a
//! coordinate is any field named `x`, `y` or `z` or index `[0]`, `[1]`, `[2]` (any array or slice
//! indexed by those). Tuple components (`p.0`) are not graded, so the ledger is a floor of the
//! sites, not a complete count. A function is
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
//!
//! A baseline move (a new [`PROTOTYPE_BASE`]) is judged too ([`BASE_MOVES`]): each site the new
//! baseline has and the previous one does not must be named with its reason, unless main's own app
//! crates have it; `--print-moves` writes the sites still to name.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use syn::visit::{self, Visit};

use crate::mesh_decisions::{modules_of, relative, test_only, type_name};

pub const LIST: &str = "xtask/app-geometry.txt";

/// The scx prototype's own baseline (branch `scx-prototype` only, coordinator's ruling in round 25):
/// one commit, the start of the current integration round. With no `--base`, the prototype is judged
/// against this commit, NOT against its merge base with main: the port moved geometry between
/// SolidCraft and scx wholesale, so against main every such site reads as new (273 at round 25),
/// and those are debt to move into scx helpers over time, not this round's additions. Judged from
/// here, the prototype adds no new app geometry from one round to the next. Each round moves the
/// commit to its own start.
pub const PROTOTYPE_BASE: &str = "xtask/app-geometry-prototype-base.txt";

/// The named debt of the prototype's last baseline move (architecture audit c13, 7.1): `base <rev>`
/// (the commit [`PROTOTYPE_BASE`] names), `previous <rev>` (the baseline before the move), `main
/// <rev>` (main's commit the move caught up with), then one site a line, `<site> <reason>`. Every
/// site the base has and the previous baseline does not must be listed with its reason, or be in
/// main's own app crates at `main`: a hand-port of solidcore's cad-geom into crates/math is the
/// port's, not main's, whatever the merge carried. A listed site that is not new in the move fails
/// too, and so does a [`PROTOTYPE_BASE`] that moved without this file (`--print-moves` writes the
/// sites to give reasons for).
pub const BASE_MOVES: &str = "xtask/app-geometry-base-moves.txt";
/// Crates the owner let grow, each to a ceiling: one a line, `<crate dir> <lines> <operations>
/// owner <YYYY-MM-DD> #<PR> <why>`, `#` lines comments. A listed crate's lines in [`LIST`] may
/// grow up to its ceiling (and the all-crates total by as much); every other crate stays
/// shrink-only. Tracked debt: each line names the follow-up that moves the maths to solidcore.
pub const EXCEPTIONS: &str = "xtask/app_geometry_owner_exceptions.txt";

/// The owner's ceilings, [`EXCEPTIONS`]: each crate's most lines and operations.
type Ceilings = BTreeMap<String, (usize, usize)>;

/// Reads [`EXCEPTIONS`]: a line without a crate, two counts, `owner`, a date and a PR fails.
fn parse_exceptions(text: &str) -> Result<Ceilings, String> {
    let mut out = Ceilings::new();
    for (n, line) in text.lines().enumerate().map(|(n, l)| (n + 1, l.trim())) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let w: Vec<&str> = line.split_whitespace().collect();
        let count = |i: usize| w.get(i).and_then(|v| v.parse::<usize>().ok());
        let dated = w.get(4).is_some_and(|d| d.len() == 10 && d.as_bytes()[4] == b'-' && d.as_bytes()[7] == b'-');
        let (Some(lines), Some(ops), Some(&"owner"), true, Some(pr)) = (count(1), count(2), w.get(3), dated, w.get(5)) else {
            return Err(format!("{EXCEPTIONS}:{n}: want `<crate dir> <lines> <operations> owner <YYYY-MM-DD> #<PR> <why>`"));
        };
        if !pr.starts_with('#') || w.len() < 7 {
            return Err(format!("{EXCEPTIONS}:{n}: name the PR (`#123`) and why"));
        }
        if out.insert(w[0].to_string(), (lines, ops)).is_some() {
            return Err(format!("{EXCEPTIONS}:{n}: {} is listed twice", w[0]));
        }
    }
    Ok(out)
}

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

/// Free functions that are vector maths by their name, whatever module they come from
/// (`vector::dot(a, b)`, `cross(a, b)`), graded with one argument or more.
const VECTOR_FNS: &[&str] = &["dot", "cross", "length", "unit", "normalize", "normalized"];

/// The modules whose free functions are vector maths (crates/math's `vector`, `vec`, `affine`): a
/// call through a path with one of these segments, or of a name a file `use`s from one, counts.
const VECTOR_MODULES: &[&str] = &["vector", "vec", "affine"];

/// Whether `i` is an index component, `p[0]`, `p[1]` or `p[2]`: graded like a field `x`, `y`, `z`
/// (architecture audit c13, 7.5).
fn is_component_index(i: &syn::ExprIndex) -> bool {
    matches!(i.index.as_ref(), syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Int(n), .. }) if matches!(n.base10_digits(), "0" | "1" | "2"))
}

/// The names a file `use`s from a vector module ([`VECTOR_MODULES`]), outside `std`, `core` and
/// `alloc`: `use solidcraft_math::vector::{dot, sub as minus}` gives `dot` and `minus`.
fn vector_uses(file: &syn::File) -> BTreeSet<String> {
    fn walk(tree: &syn::UseTree, in_module: bool, out: &mut BTreeSet<String>) {
        match tree {
            syn::UseTree::Path(p) => walk(&p.tree, in_module || VECTOR_MODULES.contains(&p.ident.to_string().as_str()), out),
            syn::UseTree::Name(n) if in_module => {
                out.insert(n.ident.to_string());
            }
            syn::UseTree::Rename(r) if in_module => {
                out.insert(r.rename.to_string());
            }
            syn::UseTree::Group(g) => g.items.iter().for_each(|t| walk(t, in_module, out)),
            _ => {}
        }
    }
    struct Uses(BTreeSet<String>);
    impl<'ast> Visit<'ast> for Uses {
        fn visit_item_use(&mut self, u: &'ast syn::ItemUse) {
            let std = matches!(&u.tree, syn::UseTree::Path(p) if ["std", "core", "alloc"].contains(&p.ident.to_string().as_str()));
            if !std {
                walk(&u.tree, false, &mut self.0);
            }
        }
    }
    let mut u = Uses(BTreeSet::new());
    u.visit_file(file);
    // Types and modules (`Vec3`, `vector`) are not functions.
    u.0.retain(|n| n.starts_with(|c: char| c.is_lowercase()) && !VECTOR_MODULES.contains(&n.as_str()));
    u.0
}

/// Whether `e` reads a coordinate (a field `x`, `y` or `z`, or an index component `p[0]`) or makes
/// a vector call.
fn reads_coordinates(e: &syn::Expr) -> bool {
    struct Seen(bool);
    impl<'ast> Visit<'ast> for Seen {
        fn visit_expr_index(&mut self, i: &'ast syn::ExprIndex) {
            if is_component_index(i) {
                self.0 = true;
            }
            visit::visit_expr_index(self, i);
        }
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

const USAGE: &str = "usage: cargo xtask app-geometry [--print | --print-moves] [--base REF]";

/// `--print`, and the `--base` given.
/// The `x` of `x.triangles`, when `e` is that field itself, borrowed or not.
fn triangles_of(e: &syn::Expr) -> Option<&syn::Expr> {
    match e {
        syn::Expr::Reference(r) => triangles_of(&r.expr),
        syn::Expr::Paren(p) => triangles_of(&p.expr),
        syn::Expr::Field(f) if matches!(&f.member, syn::Member::Named(name) if name == "triangles") => Some(&f.base),
        _ => None,
    }
}

/// The `x` of `x.triangles.clone()`, when `e` is that call itself.
fn triangles_clone_of(e: &syn::Expr) -> Option<&syn::Expr> {
    match e {
        syn::Expr::MethodCall(m) if m.method == "clone" && m.args.is_empty() => triangles_of(&m.receiver),
        _ => None,
    }
}

/// Whether `path` is `Arc::ptr_eq` or `Rc::ptr_eq`, however it is reached.
fn is_ptr_eq(path: &syn::Path) -> bool {
    let mut last = path.segments.iter().rev();
    last.next().is_some_and(|s| s.ident == "ptr_eq") && last.next().is_some_and(|s| s.ident == "Arc" || s.ident == "Rc")
}

fn parse(args: &[&str]) -> Result<(bool, Option<String>), String> {
    let (mut print, mut base) = (false, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match *a {
            "--print" => print = true,
            "--print-moves" => {}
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
    if print {
        let found = scan(root, &crates, false, &Parsed::read(&[(root, false)], &crates))?;
        for (site, ops) in &found {
            println!("{site} {}", format_ops(ops));
        }
        return Ok(());
    }
    // Both trees are parsed together: most files are the same in both. What the base has to say
    // waits until this tree and its lists are read, so a failure is reported in that order.
    let extracted = extract_base(root, base_ref.as_deref(), &crates);
    let mut trees = vec![(root, false)];
    trees.extend(extracted.iter().map(|b| (b.dir.0.as_path(), true)));
    let parsed = Parsed::read(&trees, &crates);
    let found = scan(root, &crates, false, &parsed)?;
    let text = std::fs::read_to_string(root.join(LIST)).map_err(|e| format!("{LIST}: {e}"))?;
    let ceilings = match std::fs::read_to_string(root.join(EXCEPTIONS)) {
        Ok(t) => parse_exceptions(&t)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ceilings::new(),
        Err(e) => return Err(format!("{EXCEPTIONS}: {e}")),
    };
    let base = match extracted.and_then(|b| b.scan(&crates, &parsed)) {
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
    let moves = match (&base, base_ref.is_none()) {
        (Some(b), true) if b.prototype => Some(base_moves(root, b, &crates)?),
        _ => None,
    };
    if args.contains(&"--print-moves") {
        let (_, unlisted) = moves.ok_or("app-geometry --print-moves: the tree has no prototype baseline to explain")?;
        for site in unlisted {
            println!("{site} <reason>");
        }
        return Ok(());
    }
    let moves = moves.map(|(r, _)| r).transpose()?;
    let dirs: Vec<&str> = crates.iter().map(|c| c.dir.as_str()).collect();
    if let Some(m) = moves {
        println!("{m}");
    }
    let judged = Base { sites: base.as_ref().map(|b| &b.sites), list: base.as_ref().and_then(|b| b.list.as_deref()) };
    println!("{}", grade(&text, &found, judged, &dirs, &ceilings).map_err(|e| format!("{LIST}: {e}"))?);
    Ok(())
}

/// The base a change is judged against.
struct BaseTree {
    /// The revision and how it was picked, for the report.
    rev: String,
    sites: BTreeSet<String>,
    /// The ledger at the base, when it has one.
    list: Option<String>,
    /// Whether the base is the prototype's round baseline ([`PROTOTYPE_BASE`]).
    prototype: bool,
    /// The full commit id.
    full: String,
}

/// What [`grade`] compares with: the base's sites and its ledger, each when known.
#[derive(Clone, Copy, Default)]
struct Base<'a> {
    sites: Option<&'a BTreeSet<String>>,
    list: Option<&'a str>,
}

const PROTOTYPE_HOW: &str = "the prototype's round baseline (xtask/app-geometry-prototype-base.txt), not main";

/// The sites of revision `rev` (anything git can resolve), read like the base's.
fn sites_of(root: &Path, rev: &str, crates: &[AppCrate]) -> Result<BTreeSet<String>, String> {
    let dir = TempDir::new("moves");
    extract(root, rev, &dir.0, crates)?;
    let parsed = Parsed::read(&[(&dir.0, true)], crates);
    Ok(scan(&dir.0, crates, true, &parsed)?.into_keys().collect())
}

/// [`BASE_MOVES`] parsed: `(base, previous, main, [(site, reason)])`.
type Moves<'a> = (&'a str, &'a str, &'a str, Vec<(&'a str, &'a str)>);

/// The parsed [`BASE_MOVES`].
fn parse_moves(text: &str) -> Result<Moves<'_>, String> {
    let mut heads: [Option<&str>; 3] = [None; 3];
    let mut body = String::new();
    let mut sites = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let l = line.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        let (key, rest) = l.split_once(char::is_whitespace).map_or((l, ""), |(k, r)| (k, r.trim()));
        match key {
            "base" => heads[0] = Some(rest),
            "previous" => heads[1] = Some(rest),
            "main" => heads[2] = Some(rest),
            _ => {
                body.push_str(l);
                body.push('\n');
                if rest.is_empty() || rest == "<reason>" {
                    return Err(format!("{BASE_MOVES}:{}: `{key}` gives no reason (`<site> <why it is debt>`)", n + 1));
                }
                if sites.last().is_some_and(|(s, _): &(&str, &str)| *s >= key) {
                    return Err(format!("{BASE_MOVES}:{}: `{key}` is out of order or repeated: keep the list sorted", n + 1));
                }
                sites.push((key, rest));
            }
        }
    }
    match heads {
        [Some(b), Some(p), Some(m)] if !b.is_empty() && !p.is_empty() && !m.is_empty() => Ok((b, p, m, sites)),
        _ => Err(format!("{BASE_MOVES}: needs a `base <rev>`, a `previous <rev>` and a `main <rev>` line")),
    }
}

/// The 7.1 gate on a baseline move, given the sites of the base, the previous baseline and main:
/// every new site is listed or main's own; every listed site is new.
fn grade_moves(listed: &[(&str, &str)], base: &BTreeSet<String>, previous: &BTreeSet<String>, main: &BTreeSet<String>) -> (Vec<String>, Vec<String>) {
    let new: BTreeSet<&String> = base.difference(previous).collect();
    let mut errors = Vec::new();
    let mut unlisted = Vec::new();
    for site in &new {
        if !main.contains(*site) && !listed.iter().any(|(s, _)| s == site) {
            unlisted.push((*site).clone());
            errors.push(format!(
                "BASE MOVE: `{site}` is new at the baseline against the previous one and is not in main's own app crates: \
                 list it in {BASE_MOVES} with its reason (named debt), or take it out"
            ));
        }
    }
    for (site, _) in listed {
        if !new.iter().any(|s| s == site) {
            errors.push(format!("{BASE_MOVES}: `{site}` is not new in this baseline move (or is main's own); remove its line"));
        }
    }
    (errors, unlisted)
}

/// The 7.1 gate for this tree: the result, and the new sites [`BASE_MOVES`] does not list.
fn base_moves(root: &Path, b: &BaseTree, crates: &[AppCrate]) -> Result<(Result<String, String>, Vec<String>), String> {
    let text = std::fs::read_to_string(root.join(BASE_MOVES)).map_err(|e| format!("{BASE_MOVES}: {e}"))?;
    let (base, previous, main, listed) = parse_moves(&text)?;
    if !b.full.starts_with(base) {
        return Ok((
            Err(format!(
                "{BASE_MOVES}: names base {base}, but {PROTOTYPE_BASE} is {}: a baseline move must list its new sites \
                 (set `base`, `previous`, `main`, then `cargo xtask app-geometry --print-moves`)",
                &b.full[..b.full.len().min(10)]
            )),
            Vec::new(),
        ));
    }
    let previous_sites = sites_of(root, previous, crates)?;
    let main_sites = sites_of(root, main, crates)?;
    let (errors, unlisted) = grade_moves(&listed, &b.sites, &previous_sites, &main_sites);
    let verdict = if errors.is_empty() {
        Ok(format!("app-geometry: the baseline move {previous}..{base} names its {} new sites (main {main})", listed.len()))
    } else {
        Err(format!("{} problem(s):\n  {}", errors.len(), errors.join("\n  ")))
    };
    Ok((verdict, unlisted))
}

/// The base's Rust, extracted and not scanned yet.
struct ExtractedBase {
    rev: String,
    list: Option<String>,
    dir: TempDir,
    /// Whether the base is the prototype's round baseline ([`PROTOTYPE_BASE`]).
    prototype: bool,
    /// The full commit id.
    full: String,
}

impl ExtractedBase {
    fn scan(self, crates: &[AppCrate], parsed: &Parsed) -> Result<BaseTree, String> {
        let sites = scan(&self.dir.0, crates, true, parsed)?.into_keys().collect();
        Ok(BaseTree { rev: self.rev, sites, list: self.list, prototype: self.prototype, full: self.full })
    }
}

/// A directory removed when it goes out of scope.
struct TempDir(PathBuf);

impl TempDir {
    /// One directory per call: tests in one process call this side by side, and a shared directory
    /// would be emptied under the other call.
    fn new(what: &str) -> TempDir {
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        let call = CALLS.fetch_add(1, Ordering::Relaxed);
        TempDir(std::env::temp_dir().join(format!("xtask-app-geometry-{what}-{}-{call}", std::process::id())))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The base this tree started from and its ledger: `git merge-base HEAD <base_ref>` when a base is
/// given, else the scx prototype's round baseline ([`PROTOTYPE_BASE`]) when the tree has one, else
/// the first of `git merge-base HEAD origin/main` and `HEAD~1` that git has, its crates read with
/// `git archive`.
fn extract_base(root: &Path, base_ref: Option<&str>, crates: &[AppCrate]) -> Result<ExtractedBase, String> {
    let git = |args: &[&str]| -> Option<String> {
        let out = Command::new("git").arg("-C").arg(root).args(args).stderr(Stdio::null()).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned()).filter(|s| !s.is_empty())
    };
    let (rev, how) = match base_ref {
        Some(r) => git(&["merge-base", "HEAD", r])
            .map(|rev| (rev, format!("merge base with {r}")))
            .ok_or_else(|| format!("app-geometry: `git merge-base HEAD {r}` found no merge base: is `{r}` a commit git has (fetched)?"))?,
        None => std::fs::read_to_string(root.join(PROTOTYPE_BASE))
            .ok()
            .and_then(|text| text.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#')).map(str::to_owned))
            .and_then(|r| git(&["rev-parse", "--verify", "-q", &format!("{r}^{{commit}}")]))
            .map(|r| (r, PROTOTYPE_HOW.to_string()))
            .or_else(|| git(&["merge-base", "HEAD", "origin/main"]).map(|r| (r, "merge base with origin/main".to_string())))
            .or_else(|| git(&["rev-parse", "--verify", "-q", "HEAD~1^{commit}"]).map(|r| (r, "HEAD~1".to_string())))
            .ok_or("neither `git merge-base HEAD origin/main` nor HEAD~1 is available")?,
    };
    let dir = TempDir::new("base");
    extract(root, &rev, &dir.0, crates)?;
    let list = git(&["show", &format!("{rev}:{LIST}")]);
    let prototype = how == PROTOTYPE_HOW;
    Ok(ExtractedBase { rev: format!("{} ({how})", &rev[..rev.len().min(10)]), list, dir, prototype, full: rev })
}

/// Extracts the Rust of revision `rev` into `dir`. The crates are today's: a crate the revision does
/// not have yet is skipped.
fn extract(root: &Path, rev: &str, dir: &Path, crates: &[AppCrate]) -> Result<(), String> {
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
    Ok(())
}

/// How many threads parse: several pushes check at once on one machine.
const PARSE_THREADS: usize = 4;

/// The out-of-line modules a file declares, each with whether it owns its directory.
type Modules = Vec<ModuleFile>;

/// The geometry sites of one source text.
type Sites = BTreeMap<String, Ops>;

/// A module file and whether it owns its directory.
type ModuleFile = (PathBuf, bool);

/// What one file holds, or why it cannot be read or parsed.
type FileResult = Result<(Modules, Arc<Sites>), String>;

/// Every module file of the trees given, each distinct text parsed once. An error is kept for its
/// file and reported when [`scan`] comes to it, so what is reported does not depend on the threads.
#[derive(Default)]
struct Parsed {
    files: HashMap<ModuleFile, FileResult>,
}

impl Parsed {
    /// Reads the module trees of `crates` under each `(root, missing_ok)`, as [`scan`] walks them.
    fn read(trees: &[(&Path, bool)], crates: &[AppCrate]) -> Parsed {
        let mut out = Parsed::default();
        let mut seen = HashSet::new();
        let mut next: Modules = trees
            .iter()
            .flat_map(|&(root, missing_ok)| crates.iter().flat_map(move |c| root_files(root, c, missing_ok)))
            .map(|file| (file, true))
            .collect();
        // One round per depth of the module trees: a round's files name the next round's.
        while !next.is_empty() {
            let mut by_text: BTreeMap<String, Modules> = BTreeMap::new();
            for (file, owns) in next.drain(..) {
                if !seen.insert((file.clone(), owns)) {
                    continue;
                }
                match std::fs::read_to_string(&file) {
                    Ok(text) => by_text.entry(text).or_default().push((file, owns)),
                    Err(e) => {
                        let e = format!("{}: {e}", file.display());
                        out.files.insert((file, owns), Err(e));
                    }
                }
            }
            for (key, result) in parse_all(&by_text.into_iter().collect::<Vec<_>>()) {
                if let Ok((modules, _)) = &result {
                    next.extend(modules.iter().cloned());
                }
                out.files.insert(key, result);
            }
        }
        out
    }

    /// The files of `file`'s module tree, `file` first, or the first error on the way.
    fn module_files(&self, file: &Path, owns_dir: bool, out: &mut Modules) -> Result<(), String> {
        let key = (file.to_path_buf(), owns_dir);
        let (modules, _) = self.files.get(&key).ok_or_else(|| format!("{}: not read", file.display()))?.as_ref().map_err(Clone::clone)?;
        out.push(key);
        for (child, owns) in modules {
            self.module_files(child, *owns, out)?;
        }
        Ok(())
    }
}

/// Parses each text once, on up to [`PARSE_THREADS`] threads, for every file that holds it.
fn parse_all(texts: &[(String, Modules)]) -> Vec<(ModuleFile, FileResult)> {
    let next = AtomicUsize::new(0);
    let work = || {
        let mut out = Vec::new();
        while let Some((text, files)) = texts.get(next.fetch_add(1, Ordering::Relaxed)) {
            match syn::parse_file(text) {
                Ok(ast) => {
                    let sites = Arc::new(sites_in(&ast));
                    out.extend(files.iter().map(|(f, owns)| ((f.clone(), *owns), Ok((modules_of(&ast, f, *owns), sites.clone())))));
                }
                Err(e) => {
                    out.extend(files.iter().map(|(f, owns)| ((f.clone(), *owns), Err(format!("{}: cannot parse Rust source: {e}", f.display())))))
                }
            }
        }
        out
    };
    let threads = std::thread::available_parallelism().map_or(1, usize::from).min(PARSE_THREADS).min(texts.len());
    std::thread::scope(|s| {
        let workers: Vec<_> = (0..threads).map(|_| s.spawn(work)).collect();
        workers.into_iter().flat_map(|w| w.join().unwrap_or_else(|p| std::panic::resume_unwind(p))).collect()
    })
}

/// The root files of `krate` under `root`. With `missing_ok`, those that do not exist are left out.
fn root_files(root: &Path, krate: &AppCrate, missing_ok: bool) -> Vec<PathBuf> {
    krate.roots.iter().map(|r| root.join(r)).filter(|f| !missing_ok || f.exists()).collect()
}

/// Every site under `root`: `<path>:<function>` with the operations it uses. With `missing_ok` (an
/// older revision), a crate root that did not exist yet is skipped.
fn scan(root: &Path, crates: &[AppCrate], missing_ok: bool, parsed: &Parsed) -> Result<BTreeMap<String, Ops>, String> {
    let mut files = Vec::new();
    for file in crates.iter().flat_map(|c| root_files(root, c, missing_ok)) {
        // A crate root's submodules sit beside it.
        parsed.module_files(&file, true, &mut files)?;
    }
    files.sort();
    files.dedup();
    let mut found = BTreeMap::new();
    for key in files {
        let rel = relative(root, &key.0);
        if let Some(Ok((_, sites))) = parsed.files.get(&key) {
            found.extend(sites.iter().map(|(function, ops)| (format!("{rel}:{function}"), ops.clone())));
        }
    }
    Ok(found)
}

/// The functions of a file that compute geometry, with the operations each uses (outside test code).
fn sites_in(ast: &syn::File) -> Sites {
    let mut finder = Finder { scope: Vec::new(), fns: 0, found: BTreeMap::new(), vector_fns: vector_uses(ast) };
    finder.visit_file(ast);
    finder.found
}

struct Finder {
    /// The enclosing inline modules, impl type and function, outermost first.
    scope: Vec<String>,
    /// How many functions enclose the code being visited: a use belongs to the outermost one.
    fns: usize,
    found: BTreeMap<String, Ops>,
    /// The functions the file `use`s from a vector module ([`vector_uses`]).
    vector_fns: BTreeSet<String>,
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
        visit::visit_expr_method_call(self, e);
    }

    fn visit_expr_assign(&mut self, e: &'ast syn::ExprAssign) {
        self.visit_expr(triangles_of(&e.left).unwrap_or(&e.left));
        self.visit_expr(triangles_clone_of(&e.right).unwrap_or(&e.right));
    }

    fn visit_field_value(&mut self, v: &'ast syn::FieldValue) {
        self.visit_expr(triangles_clone_of(&v.expr).unwrap_or(&v.expr));
    }

    fn visit_expr_call(&mut self, e: &'ast syn::ExprCall) {
        if matches!(e.func.as_ref(), syn::Expr::Path(p) if is_ptr_eq(&p.path)) {
            for arg in &e.args {
                self.visit_expr(triangles_of(arg).unwrap_or(arg));
            }
            return;
        }
        if let syn::Expr::Path(p) = e.func.as_ref()
            && let Some(last) = p.path.segments.last()
        {
            let name = last.ident.to_string();
            let through_module = p.path.segments.iter().rev().skip(1).any(|s| VECTOR_MODULES.contains(&s.ident.to_string().as_str()))
                && !p.path.segments.first().is_some_and(|s| ["std", "core", "alloc", "Vec"].contains(&s.ident.to_string().as_str()));
            if name == "closest_on_triangle" {
                self.note("closest_on_triangle");
            } else if !e.args.is_empty()
                && let Some(what) = VECTOR_FNS.iter().find(|n| **n == name)
            {
                self.note(what);
            } else if !e.args.is_empty() && (through_module || (p.path.segments.len() == 1 && self.vector_fns.contains(&name))) {
                self.note("vector_fn");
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
/// less than its line says is a warning; neither fails. Without a base, the list is the base. A
/// crate in `ceilings` ([`EXCEPTIONS`]) may hold up to its ceiling, and the total grows by as much.
fn grade(list: &str, found: &BTreeMap<String, Ops>, base: Base<'_>, dirs: &[&str], ceilings: &Ceilings) -> Result<String, String> {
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
                    "GAINED: {site} computes more geometry than its line lists: {}; move the maths into the kernel (scx) instead",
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
                "NEW: {site} computes geometry ({}): call the kernel (solidcraft_kernel, on scx) for it instead; app crates hold state and compute no geometry",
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
        let (moved, raised) = moved_in(&listed, &before, dirs);
        failures.extend(raised);
        let before = per_crate(&before, dirs);
        let (mut extra_lines, mut extra_ops) = (0, 0);
        for (krate, (max_lines, max_ops)) in ceilings {
            let (was_lines, was_ops) = before.get(krate).copied().unwrap_or_default();
            extra_lines += max_lines.saturating_sub(was_lines);
            extra_ops += max_ops.saturating_sub(was_ops);
        }
        for (krate, (lines, ops)) in &now {
            let (was_lines, was_ops) = before.get(krate).copied().unwrap_or_default();
            let (in_lines, in_ops) = moved.get(krate).copied().unwrap_or_default();
            let (max_lines, max_ops) = ceilings.get(krate).copied().unwrap_or_default();
            if *lines > (was_lines + in_lines).max(max_lines) || *ops > (was_ops + in_ops).max(max_ops) {
                failures.push(format!(
                    "GREW: {krate}'s lines in {LIST} went from {was_lines} lines and {was_ops} operations to {lines} and {ops}: a line may not move to another crate (unless with its file, its site name unchanged) or be added"
                ));
            }
        }
        let total = |n: &BTreeMap<String, (usize, usize)>| n.values().fold((0, 0), |(l, o), (a, b)| (l + a, o + b));
        let ((lines, ops), (was_lines, was_ops)) = (total(&now), total(&before));
        if lines > was_lines + extra_lines || ops > was_ops + extra_ops {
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
    use crate::mesh_decisions::module_files;

    fn sites(source: &str) -> Result<Sites, String> {
        Ok(sites_in(&syn::parse_file(source).map_err(|e| e.to_string())?))
    }

    /// Two trees of one crate: `a.rs` the same in both, `deep/b.rs` changed, `new.rs` only in the
    /// second, and a module kept to tests that has no file.
    #[test]
    fn two_trees_parsed_together_read_as_each_alone() {
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        let call = CALLS.fetch_add(1, Ordering::Relaxed);
        let top = TempDir(std::env::temp_dir().join(format!("xtask-app-geometry-trees-{}-{call}", std::process::id())));
        let write = |tree: &str, file: &str, text: &str| {
            let path = top.0.join(tree).join("crates/doc/src").join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        let tilt = "fn tilt(n: V, u: V) -> f64 { n.dot(u) }";
        write("old", "lib.rs", "mod a; mod deep; #[cfg(test)] mod only_tests;");
        write("new", "lib.rs", "mod a; mod deep; mod new; #[cfg(test)] mod only_tests;");
        for tree in ["old", "new"] {
            write(tree, "a.rs", tilt);
            write(tree, "deep/mod.rs", "mod b;");
        }
        write("old", "deep/b.rs", "fn near(p: V, q: V) -> f64 { p.distance(q) }");
        write("new", "deep/b.rs", "fn near(p: V, q: V) -> f64 { p.distance(q); p.dot(q) }");
        write("new", "new.rs", tilt);
        let crates = [
            AppCrate { dir: "crates/doc".into(), roots: vec!["crates/doc/src/lib.rs".into()] },
            AppCrate { dir: "crates/later".into(), roots: vec!["crates/later/src/lib.rs".into()] },
        ];
        let (old, new) = (top.0.join("old"), top.0.join("new"));
        let parsed = Parsed::read(&[(&new, true), (&old, true)], &crates);
        for tree in [&old, &new] {
            let mut files = Vec::new();
            module_files(&tree.join("crates/doc/src/lib.rs"), true, &mut files).unwrap();
            let mut want = BTreeMap::new();
            for f in &files {
                let rel = relative(tree, f);
                want.extend(sites(&std::fs::read_to_string(f).unwrap()).unwrap().into_iter().map(|(s, o)| (format!("{rel}:{s}"), o)));
            }
            assert_eq!(scan(tree, &crates, true, &parsed).unwrap(), want);
        }
        assert_eq!(scan(&old, &crates, true, &parsed).unwrap().len(), 2);
        let now = scan(&new, &crates, true, &parsed).unwrap();
        assert_eq!(now["crates/doc/src/new.rs:tilt"], ops(&[("dot", 1)]), "a text both trees hold counts for each file");
        assert_eq!(now["crates/doc/src/deep/b.rs:near"], ops(&[("distance", 1), ("dot", 1)]));

        // A tree that cannot be read fails with the first bad file on the way, whatever the other holds.
        let e = scan(&new, &crates, false, &Parsed::read(&[(&new, false)], &crates)).unwrap_err();
        assert!(e.contains("crates/later/src/lib.rs"), "{e}");
        write("new", "deep/b.rs", "fn near( {");
        std::fs::remove_file(new.join("crates/doc/src/new.rs")).unwrap();
        let parsed = Parsed::read(&[(&new, true), (&old, true)], &crates);
        let e = scan(&new, &crates, true, &parsed).unwrap_err();
        let bad_file = new.join("crates/doc/src/deep/b.rs");
        let expected = format!("{}: cannot parse Rust source", bad_file.display()).replace('\\', "/");
        assert!(e.replace('\\', "/").contains(&expected), "{e}");
        assert!(scan(&old, &crates, true, &parsed).is_ok());
    }

    fn ops(pairs: &[(&'static str, usize)]) -> Ops {
        pairs.iter().copied().collect()
    }

    fn set(sites: &[&str]) -> BTreeSet<String> {
        sites.iter().map(|s| s.to_string()).collect()
    }

    /// Audit c13 7.1: c13's merge carried crates/math's copy of main's cad_geom::symmetry into the
    /// baseline as "main's own". Main keeps it in solidcore, not an app crate, so the move must
    /// name it; a site main's app crates have passes unlisted.
    #[test]
    fn a_baseline_move_names_its_new_sites() {
        let sym = "crates/math/src/symmetry.rs:MirrorPlane::height";
        let sketch = "crates/sketch/src/canvas.rs:mirror_drag";
        let previous = set(&["crates/doc/src/a.rs:f"]);
        let base = set(&["crates/doc/src/a.rs:f", sym, sketch]);
        let main = set(&[sketch, "solidcore/crates/cad-geom/src/symmetry.rs:MirrorPlane::height"]);
        let (e, unlisted) = grade_moves(&[], &base, &previous, &main);
        assert_eq!(unlisted, [sym]);
        assert!(e.len() == 1 && e[0].contains(&format!("BASE MOVE: `{sym}` is new")), "{e:?}");
        assert!(grade_moves(&[(sym, "c13 copy of cad_geom")], &base, &previous, &main).0.is_empty());
        let (e, _) = grade_moves(&[(sym, "c13"), ("crates/doc/src/a.rs:f", "old")], &base, &previous, &main);
        assert!(e.len() == 1 && e[0].contains("`crates/doc/src/a.rs:f` is not new"), "{e:?}");
    }

    #[test]
    fn base_moves_parse() {
        let (b, p, m, l) = parse_moves("# c\nbase 4efc\nprevious 7c41\nmain 3c52\na.rs:f why\nb.rs:g why\n").unwrap();
        assert_eq!((b, p, m, l), ("4efc", "7c41", "3c52", vec![("a.rs:f", "why"), ("b.rs:g", "why")]));
        assert!(parse_moves("base 1\nprevious 2\nmain 3\na.rs:f <reason>\n").is_err());
        assert!(parse_moves("base 1\nprevious 2\nmain 3\nb.rs:f x\na.rs:f x\n").is_err());
        assert!(parse_moves("base 1\nmain 3\n").is_err());
    }

    /// Audit c13 7.5: crates/math's `[f64; 3]` maths (vector.rs, affine.rs, iges_in.rs,
    /// cylinder_clear.rs) was invisible: free-function vector calls and index components count.
    #[test]
    fn free_vector_functions_and_index_components_are_found() {
        let s = sites(
            r#"
            use crate::vector::{sub, scale as times};
            use std::vec::IntoIter;
            fn reflect(p: [f64; 3], n: [f64; 3]) -> [f64; 3] { sub(p, times(n, 2.0 * vector::dot(p, n))) }
            fn normal(a: [f64; 3], b: [f64; 3]) -> [f64; 3] { unit(cross(a, b)) }
            fn det2(a: [f64; 2], b: [f64; 2]) -> f64 { a[0] * b[1] - a[1] * b[0] }
            fn not_maths(v: Vec<u8>, args: &[usize]) -> usize { let w = Vec::new(); drop(w); v.len() + args[3] * args[4] }
            "#,
        )
        .unwrap();
        assert_eq!(s.get("reflect"), Some(&ops(&[("dot", 1), ("vector_fn", 2)])));
        assert_eq!(s.get("normal"), Some(&ops(&[("cross", 1), ("unit", 1)])));
        assert_eq!(s.get("det2"), Some(&ops(&[("components", 3)])));
        assert_eq!(s.get("not_maths"), None);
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

    /// Comparing, sharing and setting the whole triangle array is no mesh query; reading it is.
    #[test]
    fn a_triangle_array_handed_on_whole_does_not_count() {
        let s = sites(
            r#"
            fn same(a: &Mesh, b: &Mesh) -> bool { Arc::ptr_eq(&a.triangles, &b.triangles) && std::sync::Arc::ptr_eq(&(a.triangles), &b.triangles) }
            fn share(a: &mut Mesh, b: &Mesh) { a.triangles = b.triangles.clone(); }
            fn built(m: &Mesh) -> Mesh { Mesh { triangles: m.triangles.clone(), ..Mesh::default() } }
            fn set(m: &mut Mesh, t: Arc<[u32]>) { m.triangles = t; }
            fn counted(m: &Mesh) -> usize { m.triangles.len() }
            fn walked(m: &Mesh) -> u32 { m.triangles.clone().iter().sum() }
            fn cut(all: &[T], r: &Region) -> usize { all[r.triangles.clone()].len() }
            fn local(m: &Mesh) -> u32 { let t = m.triangles.clone(); t[0] }
            fn one(m: &mut Mesh) { m.triangles[0] = 1; }
            fn grown(m: &mut Mesh, n: usize) { m.triangles = m.triangles.repeat(n); }
            fn equal(a: &Mesh, b: &Mesh) -> bool { a.triangles == b.triangles }
            fn near(a: &Mesh, b: &Mesh) -> bool { Arc::ptr_eq(&pick(a.triangles.len()), &b.triangles) }
            fn other(a: &Mesh, b: &Mesh) -> bool { mine::ptr_eq(&a.triangles, &b.triangles) }
            fn based(a: &mut Mesh, p: V, q: V) { at(p.dot(q)).triangles = a.held(p.distance(q)).triangles.clone(); }
            "#,
        )
        .unwrap();
        for free in ["same", "share", "built", "set"] {
            assert!(!s.contains_key(free), "{free}: {:?}", s[free]);
        }
        for (reads, n) in [("counted", 1), ("walked", 1), ("cut", 1), ("local", 1), ("one", 1), ("grown", 1), ("equal", 2), ("near", 1), ("other", 2)]
        {
            assert_eq!(s.get(reads), Some(&ops(&[("triangles", n)])), "{reads}");
        }
        assert_eq!(s["based"], ops(&[("distance", 1), ("dot", 1)]), "what the array is taken from still counts");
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
        let ok = grade(LISTED, &found(&BOTH), at(&base(&BOTH), Some(LISTED)), &DIRS, &Ceilings::new()).unwrap();
        assert!(ok.contains("doc 1, ui-egui 1"), "{ok}");
        assert_eq!(crate_of("crates/kernel/services/src/a.rs:f", &DIRS), "crates/kernel/services");
        assert_eq!(crate_of("crates/kernel/src/a.rs:f", &DIRS), "crates/kernel");
    }

    #[test]
    fn a_site_the_branch_adds_fails() {
        let now = found(&["crates/doc/src/a.rs:tilt", "crates/ui-egui/src/b.rs:near", "crates/doc/src/a.rs:pick"]);
        let e = grade(LISTED, &now, at(&base(&BOTH), None), &DIRS, &Ceilings::new()).unwrap_err();
        assert!(e.contains("NEW: crates/doc/src/a.rs:pick"), "{e}");
        let e = grade(LISTED, &now, Base::default(), &DIRS, &Ceilings::new()).unwrap_err();
        assert!(e.contains("NEW: crates/doc/src/a.rs:pick"), "without a base the list is the base: {e}");
    }

    #[test]
    fn a_listed_site_that_gains_operations_fails() {
        let mut now = found(&BOTH);
        now.insert("crates/doc/src/a.rs:tilt".into(), ops(&[("dot", 2)]));
        let e = grade(LISTED, &now, at(&base(&BOTH), Some(LISTED)), &DIRS, &Ceilings::new()).unwrap_err();
        assert!(e.contains("GAINED: crates/doc/src/a.rs:tilt") && e.contains("dot 2 (listed 1)"), "{e}");
        now.insert("crates/doc/src/a.rs:tilt".into(), ops(&[("dot", 1), ("sqrt", 1)]));
        let e = grade(LISTED, &now, at(&base(&BOTH), Some(LISTED)), &DIRS, &Ceilings::new()).unwrap_err();
        assert!(e.contains("sqrt 1 (listed 0)"), "{e}");
        // doing less only asks for a lower line
        let listed = "crates/doc/src/a.rs:tilt dot=3\ncrates/ui-egui/src/b.rs:near dot=1\n";
        let ok = grade(listed, &found(&BOTH), at(&base(&BOTH), Some(listed)), &DIRS, &Ceilings::new()).unwrap();
        assert!(ok.contains("warning: LOWER: crates/doc/src/a.rs:tilt"), "{ok}");
    }

    #[test]
    fn an_owner_ceiling_lets_only_its_crate_grow_and_only_to_it() {
        // ui-egui gains a line the base did not have
        let grown = "crates/doc/src/a.rs:tilt dot=1\ncrates/ui-egui/src/b.rs:aim dot=1\ncrates/ui-egui/src/b.rs:near dot=1\n";
        let now = found(&["crates/doc/src/a.rs:tilt", "crates/ui-egui/src/b.rs:near", "crates/ui-egui/src/b.rs:aim"]);
        let all = base(&["crates/doc/src/a.rs:tilt", "crates/ui-egui/src/b.rs:near", "crates/ui-egui/src/b.rs:aim"]);
        let ceilings = parse_exceptions("# why\ncrates/ui-egui 2 2 owner 2026-12-20 #35311 tracked debt: move to solidcore\n").unwrap();
        let r = grade(grown, &now, at(&all, Some(LISTED)), &DIRS, &ceilings);
        assert!(r.is_ok(), "within its ceiling: {r:?}");
        let e = grade(grown, &now, at(&all, Some(LISTED)), &DIRS, &Ceilings::new()).unwrap_err();
        assert!(e.contains("GREW: crates/ui-egui's") && e.contains("GREW: all crates'"), "{e}");
        // past the ceiling fails
        let low = parse_exceptions("crates/ui-egui 1 1 owner 2026-12-20 #35311 tracked debt\n").unwrap();
        let e = grade(grown, &now, at(&all, Some(LISTED)), &DIRS, &low).unwrap_err();
        assert!(e.contains("GREW: crates/ui-egui's"), "{e}");
        // an unlisted crate still fails GREW, with another crate's ceiling in place
        let doc_grown = "crates/doc/src/a.rs:pick dot=1\ncrates/doc/src/a.rs:tilt dot=1\ncrates/ui-egui/src/b.rs:near dot=1\n";
        let now = found(&["crates/doc/src/a.rs:tilt", "crates/doc/src/a.rs:pick", "crates/ui-egui/src/b.rs:near"]);
        let all = base(&["crates/doc/src/a.rs:tilt", "crates/doc/src/a.rs:pick", "crates/ui-egui/src/b.rs:near"]);
        let e = grade(doc_grown, &now, at(&all, Some(LISTED)), &DIRS, &ceilings).unwrap_err();
        assert!(e.contains("GREW: crates/doc's"), "{e}");
        assert!(!e.contains("GREW: crates/ui-egui's"), "{e}");
        // a line without owner, date, PR and why is refused
        assert!(parse_exceptions("crates/ui-egui 2 2\n").is_err());
        assert!(parse_exceptions("crates/ui-egui 2 2 owner today #1 x\n").is_err());
        assert!(parse_exceptions("crates/ui-egui 2 2 owner 2026-12-20 35311 x\n").is_err());
        assert!(parse_exceptions("crates/ui-egui 2 2 owner 2026-12-20 #35311\n").is_err());
    }

    #[test]
    fn a_line_that_moves_to_another_crate_fails() {
        // the function moved from doc to ui-egui, and its line with it
        let moved = "crates/ui-egui/src/b.rs:near dot=1\ncrates/ui-egui/src/b.rs:tilt dot=1\n";
        let now = found(&["crates/ui-egui/src/b.rs:near", "crates/ui-egui/src/b.rs:tilt"]);
        let e = grade(moved, &now, at(&base(&BOTH), Some(LISTED)), &DIRS, &Ceilings::new()).unwrap_err();
        assert!(e.contains("GREW: crates/ui-egui's lines") && e.contains("from 1 lines"), "{e}");
        // a rename inside its crate keeps the crate's count
        let renamed = "crates/doc/src/a.rs:tilt_to dot=1\ncrates/ui-egui/src/b.rs:near dot=1\n";
        let now = found(&["crates/doc/src/a.rs:tilt_to", "crates/ui-egui/src/b.rs:near"]);
        assert!(grade(renamed, &now, at(&base(&BOTH), Some(LISTED)), &DIRS, &Ceilings::new()).is_ok());
        // raising a line's count in the ledger fails too
        let raised = "crates/doc/src/a.rs:tilt dot=2\ncrates/ui-egui/src/b.rs:near dot=1\n";
        let e = grade(raised, &found(&BOTH), at(&base(&BOTH), Some(LISTED)), &DIRS, &Ceilings::new()).unwrap_err();
        assert!(e.contains("GREW: crates/doc's"), "{e}");
        // a base ledger in the old format holds no totals
        assert!(
            grade(
                moved,
                &found(&["crates/ui-egui/src/b.rs:near", "crates/ui-egui/src/b.rs:tilt"]),
                at(&base(&BOTH), Some("a.rs:x dot\n")),
                &DIRS,
                &Ceilings::new()
            )
            .is_ok()
        );
    }

    #[test]
    fn a_line_that_moves_with_its_file_keeps_it() {
        // a.rs moved from doc to ui-egui, its function's name and line unchanged
        let moved = "crates/ui-egui/src/a.rs:tilt dot=1\ncrates/ui-egui/src/b.rs:near dot=1\n";
        let now = found(&["crates/ui-egui/src/a.rs:tilt", "crates/ui-egui/src/b.rs:near"]);
        let ok = grade(moved, &now, at(&base(&BOTH), Some(LISTED)), &DIRS, &Ceilings::new()).unwrap();
        assert!(ok.contains("ui-egui 2"), "{ok}");
        // a new site in the crate it moved to still fails
        let added = "crates/ui-egui/src/a.rs:tilt dot=1\ncrates/ui-egui/src/b.rs:near dot=1\ncrates/ui-egui/src/c.rs:pick dot=1\n";
        let now = found(&["crates/ui-egui/src/a.rs:tilt", "crates/ui-egui/src/b.rs:near", "crates/ui-egui/src/c.rs:pick"]);
        let e = grade(added, &now, at(&base(&BOTH), Some(LISTED)), &DIRS, &Ceilings::new()).unwrap_err();
        assert!(e.contains("GREW: crates/ui-egui's lines") && e.contains("GREW: all crates'"), "{e}");
        // so does a copy whose line also stays where it was, even when another line goes to pay for it
        let kept = "crates/doc/src/a.rs:tilt dot=1\ncrates/ui-egui/src/a.rs:tilt dot=1\ncrates/ui-egui/src/b.rs:near dot=1\n";
        let now = found(&["crates/doc/src/a.rs:tilt", "crates/ui-egui/src/a.rs:tilt", "crates/ui-egui/src/b.rs:near"]);
        let e = grade(kept, &now, at(&base(&BOTH), Some(LISTED)), &DIRS, &Ceilings::new()).unwrap_err();
        assert!(e.contains("GREW: all crates'"), "{e}");
        let three = "crates/doc/src/a.rs:tilt dot=1\ncrates/doc/src/c.rs:pick dot=1\ncrates/ui-egui/src/b.rs:near dot=1\n";
        let at_base = base(&["crates/doc/src/a.rs:tilt", "crates/doc/src/c.rs:pick", "crates/ui-egui/src/b.rs:near"]);
        let e = grade(kept, &now, at(&at_base, Some(three)), &DIRS, &Ceilings::new()).unwrap_err();
        assert!(e.contains("GREW: crates/ui-egui's lines"), "{e}");
        // and a moved line with more operations, even when another line in its new crate goes
        let raised = "crates/ui-egui/src/a.rs:tilt dot=2\n";
        let now: BTreeMap<String, Ops> = [("crates/ui-egui/src/a.rs:tilt".to_string(), ops(&[("dot", 2)]))].into();
        let e = grade(raised, &now, at(&base(&BOTH), Some(LISTED)), &DIRS, &Ceilings::new()).unwrap_err();
        assert!(e.contains("GREW: crates/ui-egui/src/a.rs:tilt moved in from crates/doc/src/a.rs:tilt") && e.contains("dot 2 (was 1)"), "{e}");
    }

    #[test]
    fn a_site_already_at_the_base_only_reports() {
        let now = found(&["crates/doc/src/a.rs:tilt", "crates/ui-egui/src/b.rs:near", "crates/doc/src/c.rs:merged"]);
        let ok = grade(LISTED, &now, at(&base(&["crates/doc/src/c.rs:merged"]), None), &DIRS, &Ceilings::new()).unwrap();
        assert!(ok.contains("UNLISTED: crates/doc/src/c.rs:merged"), "{ok}");
    }

    #[test]
    fn a_stale_listed_site_warns_but_passes() {
        let ok = grade(LISTED, &found(&["crates/doc/src/a.rs:tilt"]), at(&base(&BOTH), None), &DIRS, &Ceilings::new()).unwrap();
        assert!(ok.contains("warning: STALE: crates/ui-egui/src/b.rs:near"), "{ok}");
        assert!(grade(LISTED, &found(&["crates/doc/src/a.rs:tilt"]), Base::default(), &DIRS, &Ceilings::new()).is_ok());
    }

    #[test]
    fn the_list_is_sorted_with_counted_operations() {
        assert!(grade("b.rs:near dot=1\na.rs:tilt dot=1\n", &found(&["a.rs:tilt", "b.rs:near"]), Base::default(), &DIRS, &Ceilings::new()).is_err());
        assert!(grade("a.rs:tilt\n", &found(&["a.rs:tilt"]), Base::default(), &DIRS, &Ceilings::new()).is_err());
        let e = grade("a.rs:tilt dot\n", &found(&["a.rs:tilt"]), Base::default(), &DIRS, &Ceilings::new()).unwrap_err();
        assert!(e.contains("is not `<op>=<count>`"), "{e}");
        assert!(grade("a.rs:tilt dot=0\n", &found(&["a.rs:tilt"]), Base::default(), &DIRS, &Ceilings::new()).is_err());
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
        let e = extract_base(root, Some("no-such-ref-22688"), &crates).map(|_| ()).unwrap_err();
        assert!(e.contains("no-such-ref-22688") && e.contains("no merge base"), "{e}");
        let e = run(root, &["--base", "no-such-ref-22688"]).unwrap_err();
        assert!(e.contains("no-such-ref-22688"), "{e}");
        // HEAD itself is a base git always has: its merge base with HEAD is HEAD.
        if let Ok(b) = extract_base(root, Some("HEAD"), &crates) {
            assert!(b.rev.contains("merge base with HEAD"), "{}", b.rev);
        }
    }
}
