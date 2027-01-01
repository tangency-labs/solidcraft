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
//! - array arithmetic, `arrays`: the same operators when both sides read indexed values or
//!   iterator elements (`p[i] * a + p[i - 1] * (1.0 - a)`, `xs.iter().zip(ys).map(|(x, y)| x - y)`);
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
//! coordinate is any field named `x`, `y` or `z`. It does not follow aliases or infer the type of
//! an indexed value. Tuple fields alone (`p.0`) do not count. A function is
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

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use syn::visit::{self, Visit};

use crate::mesh_decisions::{modules_of, relative, test_only, type_name};

mod iterators;

pub const LIST: &str = "xtask/app-geometry.txt";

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

const USAGE: &str = "usage: cargo xtask app-geometry [--print] [--base REF]";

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
    let dirs: Vec<&str> = crates.iter().map(|c| c.dir.as_str()).collect();
    let judged = Base { sites: base.as_ref().map(|b| &b.sites), list: base.as_ref().and_then(|b| b.list.as_deref()) };
    println!("{}", grade(&text, &found, judged, &dirs, &ceilings).map_err(|e| format!("{LIST}: {e}"))?);
    Ok(())
}

/// The base a change is judged against.
struct BaseTree {
    /// The revision and how it was picked, for the report.
    rev: String,
    sites: Sites,
    /// The ledger at the base, when it has one.
    list: Option<String>,
}

/// What [`grade`] compares with: the base's sites and its ledger, each when known.
#[derive(Clone, Copy, Default)]
struct Base<'a> {
    sites: Option<&'a Sites>,
    list: Option<&'a str>,
}

/// The base's Rust, extracted and not scanned yet.
struct ExtractedBase {
    rev: String,
    list: Option<String>,
    dir: TempDir,
}

impl ExtractedBase {
    fn scan(self, crates: &[AppCrate], parsed: &Parsed) -> Result<BaseTree, String> {
        let sites = scan(&self.dir.0, crates, true, parsed)?;
        Ok(BaseTree { rev: self.rev, sites, list: self.list })
    }
}

/// A directory removed when it goes out of scope.
struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The base this tree started from and its ledger: `git merge-base HEAD <base_ref>` when a base is
/// given, else the first of `git merge-base HEAD origin/main` and `HEAD~1` that git has, its crates
/// read with `git archive`.
fn extract_base(root: &Path, base_ref: Option<&str>, crates: &[AppCrate]) -> Result<ExtractedBase, String> {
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
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    let call = CALLS.fetch_add(1, Ordering::Relaxed);
    let dir = TempDir(std::env::temp_dir().join(format!("xtask-app-geometry-{}-{call}", std::process::id())));
    extract(root, &rev, &dir.0, crates)?;
    let list = git(&["show", &format!("{rev}:{LIST}")]);
    Ok(ExtractedBase { rev: format!("{} ({how})", &rev[..rev.len().min(10)]), list, dir })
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
    let mut finder = Finder::default();
    finder.visit_file(ast);
    finder.found
}

#[derive(Default)]
struct Finder {
    /// The enclosing inline modules, impl type and function, outermost first.
    scope: Vec<String>,
    /// How many functions enclose the code being visited: a use belongs to the outermost one.
    fns: usize,
    found: Sites,
    /// Iterator elements visible here. Locals and nested patterns can hide them.
    elements: Vec<syn::Ident>,
    /// Snapshot this count on each side of an operator to include reads in subexpressions.
    array_reads: usize,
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

    fn with_scope(&mut self, visit: impl FnOnce(&mut Self)) {
        let outer = self.elements.clone();
        visit(self);
        self.elements = outer;
    }

    fn shadow(&mut self, pat: &syn::Pat) {
        if !self.elements.is_empty() {
            let names = iterators::bindings(pat);
            self.elements.retain(|name| !names.contains(name));
        }
    }

    fn closure(&mut self, c: &syn::ExprClosure, elements: Vec<syn::Ident>) {
        self.with_scope(|f| {
            for pat in &c.inputs {
                f.shadow(pat);
            }
            f.elements.extend(elements);
            visit::visit_expr_closure(f, c);
        });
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
    fn visit_item(&mut self, item: &'ast syn::Item) {
        // A nested item cannot capture the enclosing closure's parameters.
        let outer = std::mem::take(&mut self.elements);
        visit::visit_item(self, item);
        self.elements = outer;
    }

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

    fn visit_block(&mut self, block: &'ast syn::Block) {
        self.with_scope(|f| visit::visit_block(f, block));
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        visit::visit_local(self, local);
        self.shadow(&local.pat);
    }

    fn visit_arm(&mut self, arm: &'ast syn::Arm) {
        self.with_scope(|f| {
            f.shadow(&arm.pat);
            visit::visit_arm(f, arm);
        });
    }

    fn visit_expr_for_loop(&mut self, e: &'ast syn::ExprForLoop) {
        self.visit_expr(&e.expr);
        self.with_scope(|f| {
            f.shadow(&e.pat);
            iterators::bind_loop(&e.expr, &e.pat, &mut f.elements);
            f.visit_block(&e.body);
        });
    }

    fn visit_expr_let(&mut self, e: &'ast syn::ExprLet) {
        visit::visit_expr_let(self, e);
        self.shadow(&e.pat);
    }

    fn visit_expr_if(&mut self, e: &'ast syn::ExprIf) {
        self.with_scope(|f| {
            f.visit_expr(&e.cond);
            f.visit_block(&e.then_branch);
        });
        if let Some((_, other)) = &e.else_branch {
            self.visit_expr(other);
        }
    }

    fn visit_expr_while(&mut self, e: &'ast syn::ExprWhile) {
        self.with_scope(|f| visit::visit_expr_while(f, e));
    }

    fn visit_expr_closure(&mut self, c: &'ast syn::ExprClosure) {
        self.closure(c, Vec::new());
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
        if let Some((c, elements)) = iterators::elements(e) {
            self.visit_expr(&e.receiver);
            if let Some(args) = &e.turbofish {
                self.visit_angle_bracketed_generic_arguments(args);
            }
            for arg in e.args.iter().take(e.args.len() - 1) {
                self.visit_expr(arg);
            }
            self.closure(c, elements);
        } else {
            visit::visit_expr_method_call(self, e);
        }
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

    fn visit_expr_index(&mut self, e: &'ast syn::ExprIndex) {
        self.array_reads += 1;
        visit::visit_expr_index(self, e);
    }

    fn visit_expr_path(&mut self, e: &'ast syn::ExprPath) {
        if e.path.get_ident().is_some_and(|name| self.elements.contains(name)) {
            self.array_reads += 1;
        }
        visit::visit_expr_path(self, e);
    }

    fn visit_expr_binary(&mut self, e: &'ast syn::ExprBinary) {
        use syn::BinOp::*;
        if matches!(e.op, Add(_) | Sub(_) | Mul(_) | Div(_) | AddAssign(_) | SubAssign(_) | MulAssign(_) | DivAssign(_)) {
            if reads_coordinates(&e.left) && reads_coordinates(&e.right) {
                self.note("components");
            }
            let before = self.array_reads;
            self.visit_expr(&e.left);
            let middle = self.array_reads;
            self.visit_expr(&e.right);
            if before < middle && middle < self.array_reads {
                self.note("arrays");
            }
        } else {
            visit::visit_expr_binary(self, e);
        }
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

/// Match lines that moved with their file, each source used at most once.
fn moved_from<'a>(
    listed: &[Line<'a>],
    before: &'a [Line<'a>],
    found: &Sites,
    dirs: &[&str],
    initial_arrays: Option<&Sites>,
) -> BTreeMap<&'a str, &'a Line<'a>> {
    let mut taken = BTreeSet::new();
    let mut moves = BTreeMap::new();
    for (site, _) in listed {
        if before.iter().any(|(b, _)| b == site) {
            continue;
        }
        let krate = crate_of(site, dirs);
        // A site still present or listed at its source has not moved.
        let mut candidates = before.iter().filter(|(b, _)| {
            site_name(b) == site_name(site)
                && (initial_arrays.is_some() || crate_of(b, dirs) != krate)
                && !taken.contains(b)
                && !found.contains_key(*b)
                && !listed.iter().any(|(l, _)| l == b)
        });
        // Before the first array ledger, unrelated removed helpers can have the same
        // file and function name. Prefer the same measured operations, then a source
        // that covers them. Never take array credit from a helper without arrays.
        let from = if let (Some(sites), Some(current)) = (initial_arrays, found.get(*site)) {
            candidates.filter(|(b, _)| !current.contains_key("arrays") || sites.get(*b).is_some_and(|old| old.contains_key("arrays"))).min_by_key(
                |(b, _)| {
                    let old = sites.get(*b);
                    let covers = current.iter().all(|(op, n)| old.and_then(|o| o.get(op)).is_some_and(|k| k >= n));
                    (old != Some(current), !covers)
                },
            )
        } else {
            candidates.next()
        };
        if let Some(line) = from {
            taken.insert(line.0);
            moves.insert(*site, line);
        }
    }
    moves
}

/// Count incoming lines and operations per crate, rejecting any increase on a moved line.
fn moved_in(listed: &[Line<'_>], moves: &BTreeMap<&str, &Line<'_>>, dirs: &[&str]) -> (BTreeMap<String, (usize, usize)>, Vec<String>) {
    let mut n: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut raised = Vec::new();
    for (site, ops) in listed {
        if let Some((b, was)) = moves.get(site) {
            let krate = crate_of(site, dirs);
            if crate_of(b, dirs) == krate {
                continue;
            }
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
    let mut listed = parse_list(list)?;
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
        if base.sites.is_some_and(|b| b.contains_key(site)) {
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
    let count = listed.len();
    let now = per_crate(&listed, dirs);
    // A base ledger in the format before counts (`dot,cross`) gives no crate totals to hold to.
    if let Some(mut sources) = base.list.and_then(|b| parse_list(b).ok()) {
        let before = per_crate(&sources, dirs);
        let initial_arrays = base.sites.filter(|_| !sources.iter().any(|(_, ops)| ops.contains_key("arrays")));
        if let Some(sites) = initial_arrays {
            // Array-only functions had no ledger line. Match their moves too, without
            // giving the old ledger any extra lines or operations to spend.
            let known: BTreeSet<_> = sources.iter().map(|(site, _)| *site).collect();
            for (site, ops) in sites {
                if ops.contains_key("arrays") && !known.contains(site.as_str()) {
                    sources.push((site, BTreeMap::new()));
                }
            }
        }
        let moves = moved_from(&listed, &sources, found, dirs, initial_arrays);
        // When introducing arrays, discount only reads already measured at the same base
        // site. An operation absent from the ledger (e.g. tan) is still subject to growth.
        let mut growth = now.clone();
        if let Some(sites) = initial_arrays {
            listed.retain_mut(|(site, ops)| {
                if let Some(n) = ops.get_mut("arrays") {
                    let source = moves.get(site).map_or(*site, |line| line.0);
                    let old = sites.get(source).and_then(|o| o.get("arrays")).copied().unwrap_or(0);
                    *n = n.saturating_sub(old);
                    if *n == 0 {
                        ops.remove("arrays");
                    }
                }
                !ops.is_empty()
            });
            growth = per_crate(&listed, dirs);
        }
        let (moved, raised) = moved_in(&listed, &moves, dirs);
        failures.extend(raised);
        let (mut extra_lines, mut extra_ops) = (0, 0);
        for (krate, (max_lines, max_ops)) in ceilings {
            let (was_lines, was_ops) = before.get(krate).copied().unwrap_or_default();
            extra_lines += max_lines.saturating_sub(was_lines);
            extra_ops += max_ops.saturating_sub(was_ops);
        }
        for (krate, (lines, ops)) in &growth {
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
        let ((lines, ops), (was_lines, was_ops)) = (total(&growth), total(&before));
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
        Ok(format!("app-geometry: {count} sites compute geometry ({by_crate}); no new ones{notes}"))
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

    #[test]
    fn array_arithmetic_needs_data_on_both_sides() {
        let s = sites(
            r#"
            fn insert(t: f64, u: &[f64], p: &[f64], i: usize, degree: usize) -> f64 {
                let a = (t - u[i]) / (u[i + degree] - u[i]);
                p[i] * a + p[i - 1] * (1.0 - a)
            }
            fn dot(a: &[f64], b: &[f64]) -> f64 { a.iter().zip(b).map(|(&x, &y)| x * y).sum() }
            fn rest(a: &[f64], b: &[f64]) { a.iter().zip(b).map(|(x, .., y)| *x * *y); }
            fn bound(a: &[f64]) { a.iter().enumerate().map(|pair @ (_, x)| (pair.0 * pair.0, *x * *x)); }
            fn converted(a: [f64; 2]) { a.into_iter().map(|x| x * x); }
            fn range(n: usize) { (0..n).into_iter().map(|i| i * i); }
            fn numbered(a: &[f64]) { a.iter().enumerate().into_iter().map(|(i, x)| (i * i, x * x)); }
            fn wrapped(a: &[f64]) { a.iter().map((|x| *x * *x)); }
            fn add(a: &mut [f64], b: &[f64]) { a.iter_mut().enumerate().for_each(|(i, x)| *x += b[i]); }
            fn sum(a: &[f64]) -> f64 { a.iter().fold(0.0, |acc, x| acc + x * x) }
            fn scalar(a: &[f64], i: usize) -> f64 { a[i + 1] * 0.5 }
            fn indices(a: &[f64]) { a.iter().enumerate().map(|(i, _)| i * i); a.iter().fold(1, |n, _| n + n); }
            fn options(a: Option<f64>, b: Option<f64>) { a.zip(b).map(|(x, y)| x - y); }
            fn terminal(a: &[f64]) { a.iter().count().checked_sub(1).map(|n| n * n); }
            "#,
        )
        .unwrap();
        assert_eq!(s["insert"], ops(&[("arrays", 3)]), "the division, the knot difference and the weighted sum");
        for name in ["dot", "rest", "bound", "converted", "numbered", "wrapped", "add", "sum"] {
            assert_eq!(s[name], ops(&[("arrays", 1)]), "{name}");
        }
        assert_eq!(s.len(), 9, "{s:?}");
    }

    #[test]
    fn mapped_array_values_are_elements_but_indices_stay_indices() {
        let s = sites(
            r#"
            fn direct(a: &[f64]) { a.iter().copied().map(|x| x * x); }
            fn mapped(a: &[f64]) { (0..a.len()).map(|i| a[i]).map(|x| x * x); }
            fn pairs(a: &[f64]) {
                for (i, x) in (0..a.len()).map((|i| { (i, &a[i]) })) { let _ = (i * i, *x * *x); }
            }
            fn indices(a: &[f64]) {
                (0..a.len()).map(|i| i + 1).map(|j| j * j);
                (0..a.len()).map(|i| { let _ = a[i]; i }).map(|j| j * j);
            }
            "#,
        )
        .unwrap();
        for name in ["direct", "mapped", "pairs"] {
            assert_eq!(s.get(name), Some(&ops(&[("arrays", 1)])), "{name}");
        }
        assert!(!s.contains_key("indices"));
    }

    #[test]
    fn array_elements_in_loops_exclude_indices_and_stay_in_scope() {
        let s = sites(
            r#"
            fn pair(a: &[f64], b: &[f64], x: f64, y: f64) {
                for (x, y) in a.iter().zip(b) { let _ = *x * *y; }
                let _ = x * y;
            }
            fn nested(a: &mut [f64], b: &[f64]) {
                for (i, x) in a.iter_mut().enumerate() {
                    for y in b.iter() { *x += *y * *y; }
                    for x in 0..i { let _ = x * x; }
                    let _ = i * i;
                }
            }
            "#,
        )
        .unwrap();
        assert_eq!(s.get("pair"), Some(&ops(&[("arrays", 1)])));
        assert_eq!(s.get("nested"), Some(&ops(&[("arrays", 2)])));
    }

    #[test]
    fn iterator_elements_respect_nested_bindings() {
        let s = sites(
            r#"
            fn f(a: &[f64]) {
                a.iter().for_each(|&x| {
                    Some(2.0).map(|x| x * x);
                    if let Some(x) = Some(2.0) { let _ = x * x; }
                    let x = x * x;
                    let _ = x * x;
                });
            }
            "#,
        )
        .unwrap();
        assert_eq!(s["f"], ops(&[("arrays", 1)]), "only the local initializer reads the iterator element");
    }

    const DIRS: [&str; 4] = ["crates/doc", "crates/kernel", "crates/kernel/services", "crates/ui-egui"];
    const LISTED: &str = "# comment\ncrates/doc/src/a.rs:tilt dot=1\ncrates/ui-egui/src/b.rs:near dot=1\n";

    fn found(names: &[&str]) -> BTreeMap<String, Ops> {
        names.iter().map(|n| (n.to_string(), ops(&[("dot", 1)]))).collect()
    }

    fn base(names: &[&str]) -> Sites {
        found(names)
    }

    fn at<'a>(sites: &'a Sites, list: Option<&'a str>) -> Base<'a> {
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
    fn only_array_operations_present_at_the_base_join_the_ledger() {
        let mut old = found(&BOTH);
        old.get_mut(BOTH[0]).unwrap().insert("arrays", 2);
        old.insert("crates/doc/src/a.rs:blend".into(), ops(&[("arrays", 1)]));
        let list = "crates/doc/src/a.rs:blend arrays=1\ncrates/doc/src/a.rs:tilt arrays=2,dot=1\ncrates/ui-egui/src/b.rs:near dot=1\n";
        let check = |text: &str, before| grade(text, &old, at(&old, Some(before)), &DIRS, &Ceilings::new());
        assert!(check(list, LISTED).unwrap().contains("3 sites"));
        for raised in [list.replace("arrays=2", "arrays=3"), list.replace("arrays=2", "arrays=2,tan=1")] {
            assert!(check(&raised, LISTED).unwrap_err().contains("GREW: crates/doc"));
        }
        let previous = list.replace("arrays=2", "arrays=1");
        assert!(check(list, &previous).unwrap_err().contains("GREW: crates/doc"));
    }

    #[test]
    fn the_first_array_count_follows_a_moved_file_only_once() {
        let old = Sites::from([(BOTH[0].to_owned(), ops(&[("arrays", 1), ("dot", 1)]))]);
        let before = "crates/doc/src/a.rs:tilt dot=1\n";
        let moved = "crates/ui-egui/src/a.rs:tilt arrays=1,dot=1\n";
        let now = Sites::from([("crates/ui-egui/src/a.rs:tilt".to_owned(), old[BOTH[0]].clone())]);
        let check = |list: &str| grade(list, &now, at(&old, Some(before)), &DIRS, &Ceilings::new());
        assert!(check(moved).is_ok());
        assert!(check(&moved.replace("arrays=1", "arrays=2")).unwrap_err().contains("more operations"));
        assert!(check(&format!("{before}{moved}")).unwrap_err().contains("GREW: crates/ui-egui"));
    }

    #[test]
    fn array_only_moves_use_the_base_scan_without_allowing_copies() {
        let old = Sites::from([(BOTH[0].to_owned(), ops(&[("arrays", 1)]))]);
        let moved = "crates/ui-egui/src/a.rs:tilt arrays=1\n";
        let mut now = Sites::from([("crates/ui-egui/src/a.rs:tilt".to_owned(), old[BOTH[0]].clone())]);
        let check = |list: &str, sites: &Sites| grade(list, sites, at(&old, Some("")), &DIRS, &Ceilings::new());
        let local = Sites::from([("crates/doc/src/new/a.rs:tilt".to_owned(), old[BOTH[0]].clone())]);
        assert!(check("crates/doc/src/new/a.rs:tilt arrays=1", &local).is_ok());
        assert!(check("crates/doc/src/new/a.rs:tilt arrays=2", &local).unwrap_err().contains("GREW: crates/doc"));
        assert!(check(moved, &now).is_ok());
        assert!(check(&format!("crates/kernel/src/a.rs:tilt arrays=1\n{moved}"), &now).unwrap_err().contains("GREW"));
        now.extend(old.clone());
        assert!(check(moved, &now).unwrap_err().contains("GREW"));
    }

    #[test]
    fn array_moves_distinguish_removed_helpers_with_the_same_name() {
        let before = "crates/doc/src/old/a.rs:f dot=1\n";
        let old =
            Sites::from([("crates/doc/src/old/a.rs:f".into(), ops(&[("dot", 1)])), ("crates/ui-egui/src/old/a.rs:f".into(), ops(&[("arrays", 2)]))]);
        let now = Sites::from([("crates/doc/src/new/a.rs:f".into(), ops(&[("arrays", 2)]))]);
        let check = |list: &str| grade(list, &now, at(&old, Some(before)), &DIRS, &Ceilings::new());
        check("crates/doc/src/new/a.rs:f arrays=2").unwrap();
        assert!(check("crates/doc/src/new/a.rs:f arrays=3").unwrap_err().contains("GREW"));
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
