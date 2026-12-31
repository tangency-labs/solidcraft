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

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use syn::visit::{self, Visit};

use crate::mesh_decisions::{declared_modules_fast, may_have_out_of_line_mod, modules_of, parse_non_test_file, relative, test_only, type_name};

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

/// `DetMath` method spellings (`det_sin` -> `"sin"`) checked without heap allocation per call.
const DET_ON_COORDINATES: &[(&str, &str)] = &[
    ("det_sqrt", "sqrt"),
    ("det_cbrt", "cbrt"),
    ("det_sin", "sin"),
    ("det_cos", "cos"),
    ("det_tan", "tan"),
    ("det_sin_cos", "sin_cos"),
    ("det_asin", "asin"),
    ("det_acos", "acos"),
    ("det_atan", "atan"),
    ("det_exp", "exp"),
    ("det_ln", "ln"),
    ("det_powi", "powi"),
    ("det_powf", "powf"),
];

/// The coordinate fields.
const COORDINATES: &[&str] = &["x", "y", "z"];

/// The graded name of `ident` when it is a vector method called with `args` arguments.
fn vector_method_ident(ident: &syn::Ident, args: usize) -> Option<&'static str> {
    VECTOR_METHODS.iter().find(|(n, a)| *a == args && ident == n).map(|(n, _)| *n)
}

/// Whether `e` reads a coordinate (a field `x`, `y` or `z`) or makes a vector call.
fn reads_coordinates(e: &syn::Expr) -> bool {
    struct Seen(bool);
    impl<'ast> Visit<'ast> for Seen {
        fn visit_expr(&mut self, e: &'ast syn::Expr) {
            if !self.0 {
                visit::visit_expr(self, e);
            }
        }
        fn visit_expr_field(&mut self, f: &'ast syn::ExprField) {
            if let syn::Member::Named(n) = &f.member
                && COORDINATES.iter().any(|c| n == c)
            {
                self.0 = true;
                return;
            }
            visit::visit_expr_field(self, f);
        }
        fn visit_expr_method_call(&mut self, m: &'ast syn::ExprMethodCall) {
            if vector_method_ident(&m.method, m.args.len()).is_some() {
                self.0 = true;
                return;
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
    // Validate an explicitly named `--base REF` before parsing the whole workspace so a missing
    // ref fails immediately rather than after scanning every crate. Only read the base revision's
    // ledger now; extracting and re-parsing modified base `.rs` files is deferred and only done if
    // the working tree actually has an unlisted site not already in `LIST`.
    let base_rev = match resolve_base_rev(root, base_ref.as_deref()) {
        Ok(b) => Ok(b),
        Err(e) if base_ref.is_some() => return Err(e),
        Err(e) => Err(e),
    };
    let mut parsed = Parsed::read(&[(root, false)], &crates);
    let found = scan(root, &crates, false, &parsed)?;
    let text = std::fs::read_to_string(root.join(LIST)).map_err(|e| format!("{LIST}: {e}"))?;
    let ceilings = match std::fs::read_to_string(root.join(EXCEPTIONS)) {
        Ok(t) => parse_exceptions(&t)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ceilings::new(),
        Err(e) => return Err(format!("{EXCEPTIONS}: {e}")),
    };
    let has_unlisted = parse_list(&text).ok().is_none_or(|listed| {
        let listed_sites: HashSet<&str> = listed.iter().map(|(s, _)| *s).collect();
        found.keys().any(|site| !listed_sites.contains(site.as_str()))
    });
    let base = match base_rev.and_then(|b| {
        if has_unlisted {
            let extracted = b.extract(root, &crates)?;
            parsed.extend_with_base(root, &extracted, &crates);
            extracted.scan(root, &crates, &parsed)
        } else {
            Ok(BaseTree { rev: b.label, sites: BTreeSet::new(), list: b.list })
        }
    }) {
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

/// A directory removed when it goes out of scope.
#[cfg(test)]
struct TempDir(PathBuf);

#[cfg(test)]
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The base's Rust differences against the working tree, held in memory without extracting
/// unchanged files to disk.
struct ExtractedBase {
    rev: String,
    list: Option<String>,
    /// Files that differ between the working tree and `rev`, keyed by `/`-separated path relative
    /// to `root`: `Some(text)` is the content at `rev`; `None` means the file did not exist at
    /// `rev` (added or untracked in the working tree). Every `.rs` path absent from `overlay` is
    /// identical to the working tree.
    overlay: HashMap<String, Option<String>>,
}

impl ExtractedBase {
    fn scan(self, root: &Path, crates: &[AppCrate], parsed: &Parsed) -> Result<BaseTree, String> {
        let sites = scan_base(root, &self.overlay, crates, parsed)?.into_keys().collect();
        Ok(BaseTree { rev: self.rev, sites, list: self.list })
    }
}

/// The resolved base commit and its ledger, before reading modified `.rs` files from git.
struct BaseRev {
    sha: String,
    label: String,
    list: Option<String>,
}

impl BaseRev {
    fn extract(self, root: &Path, crates: &[AppCrate]) -> Result<ExtractedBase, String> {
        let overlay = read_base_overlay(root, &self.sha, crates)?;
        Ok(ExtractedBase { rev: self.label, list: self.list, overlay })
    }
}

/// Resolves the base revision and reads its ledger (`LIST`) without extracting `.rs` blobs.
fn resolve_base_rev(root: &Path, base_ref: Option<&str>) -> Result<BaseRev, String> {
    let git = |args: &[&str]| -> Option<String> {
        let out = Command::new("git").arg("-C").arg(root).args(args).stderr(Stdio::null()).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned()).filter(|s| !s.is_empty())
    };
    let (sha, how) = match base_ref {
        Some(r) => git(&["merge-base", "HEAD", r])
            .map(|rev| (rev, format!("merge base with {r}")))
            .ok_or_else(|| format!("app-geometry: `git merge-base HEAD {r}` found no merge base: is `{r}` a commit git has (fetched)?"))?,
        None => git(&["merge-base", "HEAD", "origin/main"])
            .map(|r| (r, "merge base with origin/main".to_string()))
            .or_else(|| git(&["rev-parse", "--verify", "-q", "HEAD~1^{commit}"]).map(|r| (r, "HEAD~1".to_string())))
            .ok_or("neither `git merge-base HEAD origin/main` nor HEAD~1 is available")?,
    };
    let list = git(&["show", &format!("{sha}:{LIST}")]);
    let label = format!("{} ({how})", &sha[..sha.len().min(10)]);
    Ok(BaseRev { sha, label, list })
}

/// The base this tree started from and its ledger: `git merge-base HEAD <base_ref>` when a base is
/// given, else the first of `git merge-base HEAD origin/main` and `HEAD~1` that git has. Reads only
/// the `.rs` files that differ between the base revision and the working tree via `git diff` +
/// `git cat-file --batch`, avoiding full-tree archive extraction.
#[cfg(test)]
fn extract_base(root: &Path, base_ref: Option<&str>, crates: &[AppCrate]) -> Result<ExtractedBase, String> {
    resolve_base_rev(root, base_ref)?.extract(root, crates)
}

/// Builds an in-memory map of `.rs` files under `crates`'s top-level dirs + `assets` whose content
/// at `rev` differs from the working tree.
fn read_base_overlay(root: &Path, rev: &str, crates: &[AppCrate]) -> Result<HashMap<String, Option<String>>, String> {
    use std::io::Write;
    let mut tops: Vec<&str> = crates.iter().filter_map(|c| c.dir.split('/').next()).collect();
    tops.push("assets");
    tops.sort_unstable();
    tops.dedup();

    let mut diff_cmd = Command::new("git");
    diff_cmd.arg("-C").arg(root).args(["diff", "--name-status", "--no-renames", "-z", rev, "--"]).args(&tops).stderr(Stdio::null());
    let diff_out = diff_cmd.output().map_err(|e| format!("git diff: {e}"))?;
    if !diff_out.status.success() {
        return Err(format!("cannot diff against {rev}"));
    }

    let mut overlay: HashMap<String, Option<String>> = HashMap::new();
    let mut need_from_git: Vec<String> = Vec::new();
    let mut parts = diff_out.stdout.split(|&b| b == 0);
    while let Some(status) = parts.next() {
        if status.is_empty() {
            break;
        }
        let Some(path_bytes) = parts.next() else { break };
        let path = String::from_utf8_lossy(path_bytes).replace('\\', "/");
        if !path.ends_with(".rs") {
            continue;
        }
        if status == b"A" {
            overlay.insert(path, None);
        } else {
            need_from_git.push(path);
        }
    }

    // Untracked `.rs` files in the working tree do not exist at `rev`.
    let untracked_out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["ls-files", "--others", "--exclude-standard", "-z", "--"])
        .args(&tops)
        .stderr(Stdio::null())
        .output()
        .map_err(|e| format!("git ls-files: {e}"))?;
    if untracked_out.status.success() {
        for p in untracked_out.stdout.split(|&b| b == 0).filter(|b| !b.is_empty()) {
            let path = String::from_utf8_lossy(p).replace('\\', "/");
            if path.ends_with(".rs") {
                overlay.insert(path, None);
            }
        }
    }

    if !need_from_git.is_empty() {
        let mut child = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["cat-file", "--batch"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("git cat-file: {e}"))?;
        let stdin = child.stdin.take();
        let out = std::thread::scope(|s| {
            let writer = s.spawn(|| -> Result<(), String> {
                if let Some(mut stdin) = stdin {
                    for p in &need_from_git {
                        writeln!(stdin, "{rev}:{p}").map_err(|e| format!("git cat-file write: {e}"))?;
                    }
                }
                Ok(())
            });
            let out = child.wait_with_output().map_err(|e| format!("git cat-file: {e}"))?;
            writer.join().map_err(|_| "git cat-file writer panicked".to_string())??;
            Ok::<_, String>(out)
        })?;
        if !out.status.success() {
            return Err(format!("cannot read files at {rev}"));
        }
        let buf = out.stdout;
        let mut pos = 0usize;
        for p in need_from_git {
            let Some(nl) = buf[pos..].iter().position(|&b| b == b'\n') else {
                return Err(format!("git cat-file: truncated header for {p}"));
            };
            let header = std::str::from_utf8(&buf[pos..pos + nl]).map_err(|e| format!("git cat-file: {e}"))?;
            pos += nl + 1;
            if header.ends_with(" missing") {
                overlay.insert(p, None);
                continue;
            }
            let size: usize =
                header.split_whitespace().nth(2).and_then(|s| s.parse().ok()).ok_or_else(|| format!("git cat-file: bad header `{header}`"))?;
            if pos + size > buf.len() {
                return Err(format!("git cat-file: truncated body for {p}"));
            }
            let text = String::from_utf8(buf[pos..pos + size].to_vec()).map_err(|e| format!("{p} at {rev}: {e}"))?;
            pos += size;
            if buf.get(pos) == Some(&b'\n') {
                pos += 1;
            }
            overlay.insert(p, Some(text));
        }
    }
    Ok(overlay)
}

/// How many threads parse: bounded to avoid over-subscribing large CI runners.
const PARSE_THREADS: usize = 8;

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
    /// Separate parsed entries for base-revision files whose text differs from the working tree.
    base_files: HashMap<(String, bool), FileResult>,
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
        if trees.len() == 1 {
            // Fast lossless discovery of the full module graph via the byte lexer (falling back to
            // `syn` only on ambiguous attributes/unparseable files), followed by one single
            // LPT-sorted parallel parse across all files so giant depth-1 files (`eval.rs`,
            // `viewport.rs`) never stall discovery of depth-2/3 modules.
            let mut to_parse: Vec<(PathBuf, bool, String, Option<Modules>)> = Vec::new();
            while !next.is_empty() {
                let mut batch_files: Modules = Vec::new();
                for (file, owns) in next.drain(..) {
                    if seen.insert((file.clone(), owns)) {
                        batch_files.push((file, owns));
                    }
                }
                if batch_files.is_empty() {
                    break;
                }
                enum Discovered {
                    Fast { key: ModuleFile, text: String, children: Modules },
                    Parsed { key: ModuleFile, result: FileResult },
                }
                let discovered = crate::parallel::map(&batch_files, |(file, owns)| {
                    let key = (file.clone(), *owns);
                    let text = match std::fs::read_to_string(file) {
                        Ok(t) => t,
                        Err(e) => return Discovered::Parsed { key, result: Err(format!("{}: {e}", file.display())) },
                    };
                    if !may_have_out_of_line_mod(&text) {
                        return Discovered::Fast { key, text, children: Vec::new() };
                    }
                    if let Some(children) = declared_modules_fast(&text, file, *owns) {
                        return Discovered::Fast { key, text, children };
                    }
                    let result = match parse_non_test_file(&text) {
                        Ok(ast) => Ok((modules_of(&ast, file, *owns), Arc::new(sites_in(&ast)))),
                        Err(e) => Err(format!("{}: cannot parse Rust source: {e}", file.display())),
                    };
                    Discovered::Parsed { key, result }
                })
                .unwrap_or_default();
                for item in discovered {
                    match item {
                        Discovered::Fast { key, text, children } => {
                            next.extend(children.iter().cloned());
                            to_parse.push((key.0, key.1, text, Some(children)));
                        }
                        Discovered::Parsed { key, result } => {
                            if let Ok((modules, _)) = &result {
                                next.extend(modules.iter().cloned());
                            }
                            out.files.insert(key, result);
                        }
                    }
                }
            }
            to_parse.sort_unstable_by_key(|(_, _, text, _)| std::cmp::Reverse(text.len()));
            let parsed_all = crate::parallel::map(&to_parse, |(file, owns, text, known_children)| {
                let res = match parse_non_test_file(text) {
                    Ok(ast) => {
                        let mods = match known_children {
                            Some(c) => c.clone(),
                            None => modules_of(&ast, file, *owns),
                        };
                        Ok((mods, Arc::new(sites_in(&ast))))
                    }
                    Err(e) => Err(format!("{}: cannot parse Rust source: {e}", file.display())),
                };
                ((file.clone(), *owns), res)
            })
            .unwrap_or_default();
            for (key, res) in parsed_all {
                out.files.insert(key, res);
            }
            return out;
        }
        // One round per depth of the module trees: a round's files name the next round's.
        while !next.is_empty() {
            let mut batch_files: Modules = Vec::new();
            for (file, owns) in next.drain(..) {
                if seen.insert((file.clone(), owns)) {
                    batch_files.push((file, owns));
                }
            }
            if batch_files.is_empty() {
                break;
            }
            let read_results =
                crate::parallel::map(&batch_files, |(file, _)| std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display())))
                    .unwrap_or_default();
            let mut by_text: HashMap<String, Modules> = HashMap::new();
            for ((file, owns), res) in batch_files.into_iter().zip(read_results) {
                match res {
                    Ok(text) => by_text.entry(text).or_default().push((file, owns)),
                    Err(e) => {
                        out.files.insert((file, owns), Err(e));
                    }
                }
            }
            let mut batch: Vec<(String, Modules)> = by_text.into_iter().collect();
            batch.sort_unstable_by_key(|a| std::cmp::Reverse(a.0.len()));
            for (key, result) in parse_all(&batch) {
                if let Ok((modules, _)) = &result {
                    next.extend(modules.iter().cloned());
                }
                out.files.insert(key, result);
            }
        }
        out
    }

    /// Reads only the base-revision files that differ from the working tree into `self.base_files`.
    fn extend_with_base(&mut self, root: &Path, base: &ExtractedBase, crates: &[AppCrate]) {
        if base.overlay.is_empty() {
            return;
        }
        // Walk the base module graph; unchanged files reuse `self.files`, changed files come from
        // `base.overlay` (and any deleted subtrees whose files only exist in `base.overlay`).
        let mut seen = HashSet::new();
        let mut next: Vec<(String, bool)> =
            crates.iter().flat_map(|c| c.roots.iter()).filter(|r| base_exists(root, &base.overlay, r)).map(|r| (r.clone(), true)).collect();
        while !next.is_empty() {
            let mut to_parse: Vec<(String, Modules)> = Vec::new();
            let mut by_text: HashMap<String, Vec<(String, bool)>> = HashMap::new();
            for (rel, owns) in std::mem::take(&mut next) {
                if !seen.insert((rel.clone(), owns)) {
                    continue;
                }
                if let Some(entry) = base.overlay.get(&rel) {
                    if let Some(text) = entry {
                        by_text.entry(text.clone()).or_default().push((rel, owns));
                    }
                } else {
                    let full = root.join(&rel);
                    if let Some(Ok((modules, _))) = self.files.get(&(full.clone(), owns)) {
                        for (child, c_owns) in modules {
                            let c_rel = relative(root, child);
                            if base_exists(root, &base.overlay, &c_rel) {
                                next.push((c_rel, *c_owns));
                            }
                        }
                    } else if full.is_file() {
                        // A file present in both working tree and base that was only reached through
                        // a modified/deleted parent module at `rev`.
                        match std::fs::read_to_string(&full) {
                            Ok(text) => by_text.entry(text).or_default().push((rel, owns)),
                            Err(e) => {
                                self.base_files.insert((rel, owns), Err(format!("{}: {e}", full.display())));
                            }
                        }
                    }
                }
            }
            for (text, rels) in by_text {
                let mods: Modules = rels.into_iter().map(|(r, o)| (root.join(r), o)).collect();
                to_parse.push((text, mods));
            }
            to_parse.sort_unstable_by_key(|a| std::cmp::Reverse(a.0.len()));
            for ((full, owns), result) in parse_all(&to_parse) {
                let rel = relative(root, &full);
                if let Ok((modules, _)) = &result {
                    for (child, c_owns) in modules {
                        let c_rel = relative(root, child);
                        if base_exists(root, &base.overlay, &c_rel) {
                            next.push((c_rel, *c_owns));
                        }
                    }
                }
                self.base_files.insert((rel, owns), result);
            }
        }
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

    fn base_module_files(
        &self,
        root: &Path,
        overlay: &HashMap<String, Option<String>>,
        rel: &str,
        owns_dir: bool,
        out: &mut Vec<(String, bool)>,
    ) -> Result<(), String> {
        let key = (rel.to_owned(), owns_dir);
        let res = if let Some(r) = self.base_files.get(&key) {
            r
        } else {
            self.files.get(&(root.join(rel), owns_dir)).ok_or_else(|| format!("{rel}: not read"))?
        };
        let (modules, _) = res.as_ref().map_err(Clone::clone)?;
        out.push(key);
        for (child, owns) in modules {
            let c_rel = relative(root, child);
            if base_exists(root, overlay, &c_rel) {
                self.base_module_files(root, overlay, &c_rel, *owns, out)?;
            }
        }
        Ok(())
    }
}

fn base_exists(root: &Path, overlay: &HashMap<String, Option<String>>, rel: &str) -> bool {
    match overlay.get(rel) {
        Some(Some(_)) => true,
        Some(None) => false,
        None => root.join(rel).is_file(),
    }
}

/// Every site at the base revision, using `parsed.base_files` for modified/deleted files and
/// `parsed.files` directly for unchanged files.
fn scan_base(root: &Path, overlay: &HashMap<String, Option<String>>, crates: &[AppCrate], parsed: &Parsed) -> Result<BTreeMap<String, Ops>, String> {
    let mut files = Vec::new();
    for r in crates.iter().flat_map(|c| c.roots.iter()) {
        if base_exists(root, overlay, r) {
            parsed.base_module_files(root, overlay, r, true, &mut files)?;
        }
    }
    files.sort();
    files.dedup();
    let mut found = BTreeMap::new();
    for key in files {
        let res = parsed.base_files.get(&key).or_else(|| parsed.files.get(&(root.join(&key.0), key.1)));
        if let Some(Ok((_, sites))) = res {
            found.extend(sites.iter().map(|(function, ops)| (format!("{}:{function}", key.0), ops.clone())));
        }
    }
    Ok(found)
}

/// Parses each text once, on up to [`PARSE_THREADS`] threads, for every file that holds it.
fn parse_all(texts: &[(String, Modules)]) -> Vec<(ModuleFile, FileResult)> {
    let next = AtomicUsize::new(0);
    let work = || {
        let mut out = Vec::new();
        while let Some((text, files)) = texts.get(next.fetch_add(1, Ordering::Relaxed)) {
            match parse_non_test_file(text) {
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
    let threads = crate::parallel::threads().min(PARSE_THREADS).min(texts.len()).max(1);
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
    let mut finder = Finder { scope: Vec::new(), fns: 0, found: BTreeMap::new() };
    finder.visit_file(ast);
    finder.found
}

struct Finder {
    /// The enclosing inline modules, impl type and function, outermost first.
    scope: Vec<String>,
    /// How many functions enclose the code being visited: a use belongs to the outermost one.
    fns: usize,
    found: BTreeMap<String, Ops>,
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

    /// Lossless fast-path: every graded operation in `Finder` requires at least one of these
    /// identifiers (coordinate field, vector/solve/mesh method, transcendental, or
    /// `closest_on_triangle`). Skip `syn` macro-body reparsing when none appear.
    fn macro_may_have_geometry(tokens: &proc_macro2::TokenStream) -> bool {
        for tt in tokens.clone() {
            match tt {
                proc_macro2::TokenTree::Ident(id) => {
                    if id == "x"
                        || id == "y"
                        || id == "z"
                        || id == "triangles"
                        || id == "solve"
                        || id == "raycast"
                        || id == "tangent_chain"
                        || id == "closest_on_triangle"
                        || VECTOR_METHODS.iter().any(|(n, _)| id == n)
                        || ON_COORDINATES.iter().any(|n| id == n)
                        || DET_ON_COORDINATES.iter().any(|(d, _)| id == d)
                    {
                        return true;
                    }
                }
                proc_macro2::TokenTree::Group(g) if Self::macro_may_have_geometry(&g.stream()) => return true,
                _ => {}
            }
        }
        false
    }

    /// A macro's arguments, when they are expressions (`format!`, `vec!`, `assert!`).
    fn macro_args(&mut self, mac: &syn::Macro) {
        if !Self::macro_may_have_geometry(&mac.tokens) {
            return;
        }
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
        if let Some(what) = vector_method_ident(&e.method, e.args.len()) {
            self.note(what);
        } else if e.method == "solve" {
            self.note("solve");
        } else if e.method == "raycast" {
            self.note("raycast");
        } else if e.method == "tangent_chain" {
            self.note("tangent_chain");
        } else if let Some(&what) = ON_COORDINATES.iter().find(|n| e.method == *n) {
            if reads_coordinates(&e.receiver) || e.args.iter().any(reads_coordinates) {
                self.note(what);
            }
        } else if let Some(&(_, std_name)) = DET_ON_COORDINATES.iter().find(|(det, _)| e.method == *det)
            && (reads_coordinates(&e.receiver) || e.args.iter().any(reads_coordinates))
        {
            self.note(std_name);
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
            if last.ident == "closest_on_triangle" {
                self.note("closest_on_triangle");
            } else if p.path.segments.len() > 1
                && let Some(&what) = ON_COORDINATES.iter().find(|n| last.ident == *n)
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
