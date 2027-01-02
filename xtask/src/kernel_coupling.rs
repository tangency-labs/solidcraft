//! The kernel-coupling ratchet (`cargo xtask layers`; docs/design/kernel-layer.md §3).
//!
//! The goal: SolidCraft still builds and runs with solidcore removed. The app talks to a kernel
//! only through `crates/kernel-api`, and only the kernel side names solidcore. This check freezes
//! the coupling of every app crate to solidcore so that a change can only lower it:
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
//! The check judges a change by what it adds, so main's drift since a branch started never fails
//! it (main gains references every hour; fixed numbers went stale before a PR reached a batch).
//! The base is [`find_base`]: `git merge-base HEAD REF` with `layers --base REF` (as `cargo xtask ci
//! --base REF` passes on, so a clone whose `origin` is a fork that is behind is judged against
//! `upstream/main`, #22688), else `git merge-base HEAD origin/main` (a pull request's CI merges it
//! onto today's main and has origin/main; a merge batch's checks fetch it), else HEAD~1. A `--base`
//! git has no merge base with fails rather than falling back. Against it:
//! - a crate's count above its count at the base FAILS, and the error lists the new references
//!   (`file:line path`). The base count is taken in today's layout: a file that moves to another
//!   crate takes its references with it;
//! - a solidcore dependency a changed Cargo.toml did not have at the base FAILS;
//! - on main itself (`GITHUB_REF` is `refs/heads/main`, or the merge base is HEAD) the last commit
//!   is judged against its parent and a rise is only a warning: it has landed already.
//!
//! [`ALLOWLIST`] is only the baseline for a tree with no git history: there a dependency it does
//! not list or a count above its line fails, and `cargo xtask layers --kernel-coupling-shrink`
//! lowers its lines (never raises one).

use std::collections::{BTreeMap, BTreeSet};

use crate::layers::Crate;

/// The baseline for a tree with no git history.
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

/// Whether `path`, named in a file of crate `krate`, is the cadmpeg boundary's use of
/// `solidcore-cadir` ([`crate::layers::CADIR_BOUNDARY`]), which the ratchet does not count.
fn is_boundary_path(krate: &str, path: &str) -> bool {
    let (boundary, dep) = crate::layers::CADIR_BOUNDARY;
    let ident = dep.replace('-', "_");
    krate == boundary && path.strip_prefix(ident.as_str()).is_some_and(|rest| rest.is_empty() || rest.starts_with("::"))
}

/// `sites` without the cadmpeg boundary's paths into `solidcore-cadir` ([`is_boundary_path`]).
pub fn without_boundary(sites: &BTreeMap<String, Vec<crate::solidcore_paths::Site>>) -> BTreeMap<String, Vec<crate::solidcore_paths::Site>> {
    sites
        .iter()
        .map(|(c, s)| (c.clone(), s.iter().filter(|s| !is_boundary_path(c, &s.path)).cloned().collect::<Vec<_>>()))
        .filter(|(_, s)| !s.is_empty())
        .collect()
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
            if (d.from_solidcore || crate::layers::is_solidcore_name(&d.name)) && !crate::layers::is_cadir_boundary(&c.path, &d.name) {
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

/// What a run judges against: a git base, or (with no git history) the committed allowlist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Base {
    /// The commit.
    pub rev: String,
    /// How it was found, for the log (`merge base with origin/main`).
    pub how: String,
    /// Whether a rise fails the run ([`Mode::Gate`]) or only warns ([`Mode::Warn`]).
    pub mode: Mode,
}

/// What a rise in coupling does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// A pull request, a merge batch or a local branch: new coupling fails.
    Gate,
    /// main itself (a push, the nightly): main has already landed it, so it only warns.
    Warn,
}

/// The base from what git knows: `merge_base` is `git merge-base HEAD <against>` (`origin/main`
/// unless `--base` names another ref), `parent` is HEAD~1. A merge base other than HEAD is a
/// branch's or a batch's fork point and gates. On main (`on_main`, or the merge base is HEAD itself)
/// the run judges the last commit against its parent and only warns. Without a merge base, HEAD~1
/// is what a pull request's merge commit lands on. With neither, `None`: the allowlist is the
/// baseline.
pub fn pick_base(head: &str, merge_base: Option<&str>, parent: Option<&str>, on_main: bool, against: &str) -> Option<Base> {
    let base = |rev: &str, how: String, mode| Some(Base { rev: rev.to_owned(), how, mode });
    match (merge_base, parent) {
        (Some(mb), _) if mb != head && !on_main => base(mb, format!("merge base with {against}"), Mode::Gate),
        (Some(mb), _) if mb != head => base(mb, format!("merge base with {against}, on main"), Mode::Warn),
        (Some(_), Some(p)) => base(p, "HEAD~1, on main".to_owned(), Mode::Warn),
        (Some(_), None) => None,
        (None, Some(p)) => base(p, "HEAD~1".to_owned(), if on_main { Mode::Warn } else { Mode::Gate }),
        (None, None) => None,
    }
}

fn git(root: &std::path::Path, args: &[&str]) -> Option<Vec<u8>> {
    let out = std::process::Command::new("git").arg("-C").arg(root).args(args).stderr(std::process::Stdio::null()).output().ok()?;
    out.status.success().then_some(out.stdout)
}

fn git_line(root: &std::path::Path, args: &[&str]) -> Option<String> {
    git(root, args).map(|o| String::from_utf8_lossy(&o).trim().to_owned()).filter(|s| !s.is_empty())
}

/// The base of the tree at `root` (see [`pick_base`]); `on_main` is set on main's own CI runs.
/// `base_ref` is `--base REF`: the merge base with it, which must exist (#22688); without it,
/// the merge base with origin/main, else HEAD~1.
pub fn find_base(root: &std::path::Path, on_main: bool, base_ref: Option<&str>) -> Result<Option<Base>, String> {
    let Some(head) = git_line(root, &["rev-parse", "--verify", "-q", "HEAD^{commit}"]) else { return Ok(None) };
    let parent = git_line(root, &["rev-parse", "--verify", "-q", "HEAD~1^{commit}"]);
    let against = base_ref.unwrap_or("origin/main");
    let merge_base = git_line(root, &["merge-base", "HEAD", against]);
    if merge_base.is_none() && base_ref.is_some() {
        return Err(format!("layers: `git merge-base HEAD {against}` found no merge base: is `{against}` a commit git has (fetched)?"));
    }
    Ok(pick_base(&head, merge_base.as_deref(), parent.as_deref(), on_main, against))
}

/// `layers` arguments after the subcommand: `--base REF` names the base the kernel-coupling ratchet
/// judges against (as `ci --base REF` passes it on); nothing else is taken.
pub fn parse_base<'a>(args: &[&'a str]) -> Result<Option<&'a str>, String> {
    const USAGE: &str = "usage: cargo xtask layers [--base REF]";
    match args {
        [] => Ok(None),
        ["--base", r] => Ok(Some(r)),
        ["--base"] => Err(format!("`--base` needs a ref\n{USAGE}")),
        [a, ..] => Err(format!("unknown argument `{a}`\n{USAGE}")),
    }
}

/// One Rust file that differs from the base: the crate it belongs to in today's layout (where its
/// new path is, or where it was for a deleted file), the solidcore paths it named at the base and
/// the ones it names now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Touched {
    pub krate: String,
    pub file: String,
    pub base: Vec<String>,
    pub head: Vec<crate::solidcore_paths::Site>,
}

/// One Cargo.toml that differs from the base: its crate and the solidcore packages it depends on,
/// then and now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TouchedManifest {
    pub krate: String,
    pub base: BTreeSet<String>,
    pub head: BTreeSet<String>,
}

/// The solidcore packages a Cargo.toml depends on, in any dependency table (target-specific ones
/// too): by package name, or by a tangency-labs/solidcore git source.
pub fn manifest_deps(text: &str) -> BTreeSet<String> {
    let Ok(doc) = text.parse::<toml::Table>() else { return BTreeSet::new() };
    let mut tables: Vec<&toml::Table> = Vec::new();
    let kinds = ["dependencies", "dev-dependencies", "build-dependencies"];
    tables.extend(kinds.iter().filter_map(|k| doc.get(*k).and_then(toml::Value::as_table)));
    for t in doc.get("target").and_then(toml::Value::as_table).into_iter().flat_map(|t| t.values()) {
        tables.extend(kinds.iter().filter_map(|k| t.get(*k).and_then(toml::Value::as_table)));
    }
    let mut out = BTreeSet::new();
    for (key, v) in tables.into_iter().flatten() {
        let name = v.get("package").and_then(toml::Value::as_str).unwrap_or(key);
        let git = v.get("git").and_then(toml::Value::as_str).unwrap_or_default();
        if crate::layers::is_solidcore_name(name) || git.contains("tangency-labs/solidcore") {
            out.insert(name.to_owned());
        }
    }
    out
}

/// Reads a set of paths at `rev` in a single `git cat-file --batch` call instead of spawning one
/// `git show` subprocess per file. Missing paths are omitted from the returned map.
fn read_at_base_batch(root: &std::path::Path, rev: &str, paths: &[String]) -> Result<std::collections::HashMap<String, String>, String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut out_map = std::collections::HashMap::new();
    if paths.is_empty() {
        return Ok(out_map);
    }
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
                for p in paths {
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
        return Err(format!("git cat-file --batch failed for {rev}"));
    }
    let buf = out.stdout;
    let mut pos = 0usize;
    for p in paths {
        let Some(nl) = buf[pos..].iter().position(|&b| b == b'\n') else {
            break;
        };
        let header = std::str::from_utf8(&buf[pos..pos + nl]).map_err(|e| format!("git cat-file: {e}"))?;
        pos += nl + 1;
        if header.ends_with(" missing") {
            continue;
        }
        let Some(size) = header.split_whitespace().nth(2).and_then(|s| s.parse::<usize>().ok()) else {
            return Err(format!("git cat-file: bad header `{header}`"));
        };
        if pos + size > buf.len() {
            return Err(format!("git cat-file: truncated body for {p}"));
        }
        out_map.insert(p.clone(), String::from_utf8_lossy(&buf[pos..pos + size]).into_owned());
        pos += size;
        if buf.get(pos) == Some(&b'\n') {
            pos += 1;
        }
    }
    Ok(out_map)
}

/// What differs between `rev` and the working tree at `root` (commits since `rev`, uncommitted and
/// untracked files): its Rust files, with their solidcore paths then (read from git) and now (from
/// `all`, today's scan by crate), and its manifests.
pub fn touched(
    root: &std::path::Path,
    rev: &str,
    idents: &[String],
    all: &BTreeMap<String, Vec<crate::solidcore_paths::Site>>,
) -> Result<(Vec<Touched>, Vec<TouchedManifest>), String> {
    use crate::solidcore_paths::{file_paths, is_scanned, may_contain_ident_path, owning_crate};
    let diff = git(root, &["diff", "-M", "--name-status", "-z", "--no-ext-diff", rev, "--"]).ok_or_else(|| format!("git diff {rev} failed"))?;
    let untracked = git(root, &["ls-files", "-z", "--others", "--exclude-standard"]).unwrap_or_default();
    // (old path, new path) pairs.
    let mut pairs: Vec<(Option<String>, Option<String>)> = Vec::new();
    let mut words = diff.split(|b| *b == 0).filter(|w| !w.is_empty()).map(|w| String::from_utf8_lossy(w).into_owned());
    while let Some(status) = words.next() {
        let first = words.next().ok_or("git diff: truncated --name-status output")?;
        match status.chars().next() {
            Some('R') => pairs.push((Some(first), Some(words.next().ok_or("git diff: truncated rename")?))),
            Some('C') => pairs.push((None, Some(words.next().ok_or("git diff: truncated copy")?))),
            Some('A') => pairs.push((None, Some(first))),
            Some('D') => pairs.push((Some(first), None)),
            _ => pairs.push((Some(first.clone()), Some(first))),
        }
    }
    pairs.extend(untracked.split(|b| *b == 0).filter(|w| !w.is_empty()).map(|w| (None, Some(String::from_utf8_lossy(w).into_owned()))));

    let is_manifest = |p: &Option<String>| p.as_deref().is_some_and(|p| p == "Cargo.toml" || p.ends_with("/Cargo.toml"));
    let mut manifest_pairs: Vec<(Option<String>, Option<String>)> = Vec::new();
    let mut rs_pairs: Vec<(Option<String>, Option<String>, String)> = Vec::new();
    let mut need_from_base: Vec<String> = Vec::new();
    let mut seen_base = std::collections::HashSet::new();
    for (old, new) in pairs {
        if is_manifest(&new) || is_manifest(&old) {
            if let Some(p) = old.as_ref().filter(|_| is_manifest(&old))
                && seen_base.insert(p.clone())
            {
                need_from_base.push(p.clone());
            }
            manifest_pairs.push((old, new));
            continue;
        }
        let old = old.filter(|p| is_scanned(p));
        let new = new.filter(|p| is_scanned(p));
        let Some(file) = new.clone().or_else(|| old.clone()) else { continue };
        if let Some(p) = &old
            && seen_base.insert(p.clone())
        {
            need_from_base.push(p.clone());
        }
        rs_pairs.push((old, new, file));
    }

    let base_texts = read_at_base_batch(root, rev, &need_from_base)?;
    let mut manifests = Vec::new();
    for (old, new) in manifest_pairs {
        let at = new.as_deref().or(old.as_deref()).unwrap_or_default();
        let krate = at.strip_suffix("Cargo.toml").unwrap_or(at).trim_end_matches('/');
        let base = old.as_deref().filter(|_| is_manifest(&old)).and_then(|p| base_texts.get(p)).map(|t| manifest_deps(t)).unwrap_or_default();
        let head = new
            .as_deref()
            .filter(|_| is_manifest(&new))
            .and_then(|p| std::fs::read_to_string(root.join(p)).ok())
            .map(|t| manifest_deps(&t))
            .unwrap_or_default();
        if base != head {
            manifests.push(TouchedManifest { krate: if krate.is_empty() { ".".into() } else { krate.into() }, base, head });
        }
    }

    let mut head_by_file: BTreeMap<&str, Vec<crate::solidcore_paths::Site>> = BTreeMap::new();
    for s in all.values().flatten() {
        head_by_file.entry(s.file.as_str()).or_default().push(s.clone());
    }
    let ident_bytes: std::collections::HashSet<&[u8]> = idents.iter().map(|s| s.as_bytes()).collect();
    let scanned = crate::parallel::map(&rs_pairs, |(old, new, file)| {
        let base: Vec<String> = match old.as_deref().and_then(|p| base_texts.get(p)) {
            Some(text) if may_contain_ident_path(text, &ident_bytes) => {
                file_paths(text, idents, &[]).map_err(|e| format!("{file} at {rev}: {e}"))?.into_iter().map(|(_, p)| p).collect()
            }
            _ => Vec::new(),
        };
        let head: Vec<crate::solidcore_paths::Site> = new.as_deref().and_then(|p| head_by_file.get(p)).cloned().unwrap_or_default();
        if base.is_empty() && head.is_empty() {
            return Ok::<_, String>(None);
        }
        let krate = owning_crate(root, &root.join(file));
        let base: Vec<String> = base.into_iter().filter(|p| !is_boundary_path(&krate, p)).collect();
        let head: Vec<_> = head.into_iter().filter(|s| !is_boundary_path(&krate, &s.path)).collect();
        if base.is_empty() && head.is_empty() {
            return Ok(None);
        }
        Ok(Some(Touched { krate, file: file.clone(), base, head }))
    })?;
    let mut files = Vec::new();
    for item in scanned {
        if let Some(t) = item? {
            files.push(t);
        }
    }
    Ok((files, manifests))
}

/// How many new references an error lists before "and N more".
const LISTED: usize = 20;

/// The ratchet against a git base: each app crate's count now against its count at the base (in
/// today's layout, so a file that moves takes its references with it), and each changed
/// manifest's solidcore dependencies. Drift on main since the base does not count; a rise names
/// the new references.
pub fn judge(now: &Coupling, files: &[Touched], manifests: &[TouchedManifest]) -> Verdict {
    let mut errors = Vec::new();
    let mut shrunk = Vec::new();
    for m in manifests.iter().filter(|m| is_app_crate(&m.krate)) {
        for d in m.head.difference(&m.base).filter(|d| !crate::layers::is_cadir_boundary(&m.krate, d)) {
            errors.push(format!(
                "{} has a new direct dependency on {d}: app crates reach a kernel only through crates/kernel-api \
                 (docs/design/kernel-layer.md §3); take what it needs from solidcraft-kernel or kernel-api instead",
                m.krate
            ));
        }
        for d in m.base.difference(&m.head) {
            shrunk.push(format!("{} no longer depends on {d}", m.krate));
        }
    }
    let mut by_crate: BTreeMap<&str, Vec<&Touched>> = BTreeMap::new();
    for t in files.iter().filter(|t| is_app_crate(&t.krate)) {
        by_crate.entry(t.krate.as_str()).or_default().push(t);
    }
    for (c, touched) in by_crate {
        let have = now.refs.get(c).copied().unwrap_or(0);
        let gone: usize = touched.iter().map(|t| t.head.len()).sum();
        let back: usize = touched.iter().map(|t| t.base.len()).sum();
        let was = (have + back).saturating_sub(gone);
        if have > was {
            // The new ones: each file's paths now, less as many of each as it had at the base.
            let mut new = Vec::new();
            for t in &touched {
                let mut left: BTreeMap<&str, usize> = BTreeMap::new();
                for p in &t.base {
                    *left.entry(p.as_str()).or_default() += 1;
                }
                for s in &t.head {
                    match left.get_mut(s.path.as_str()) {
                        Some(n) if *n > 0 => *n -= 1,
                        _ => new.push(format!("{}:{} {}", s.file, s.line, s.path)),
                    }
                }
            }
            let mut msg = format!(
                "{c} names {have} paths into solidcore crates, {} more than at the base ({was}): app crates reach a kernel \
                 only through crates/kernel-api (docs/design/kernel-layer.md §3). New here:",
                have - was
            );
            for n in new.iter().take(LISTED) {
                msg.push_str(&format!("\n      {n}"));
            }
            if new.len() > LISTED {
                msg.push_str(&format!("\n      and {} more", new.len() - LISTED));
            }
            errors.push(msg);
        } else if have < was {
            shrunk.push(format!("{c} names {have} paths into solidcore crates (was {was})"));
        }
    }
    errors.sort();
    shrunk.sort();
    Verdict { errors, shrunk }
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
            krate("crates/kernel-solidcore", &["solidcore-ops"]),
            krate("crates/smlib", &["solidcore"]),
            krate("crates/kernel-api", &["solidcore-record"]),
            krate("apps/solidcraft", &["solidcore-record"]),
            krate("crates/theme", &["serde"]),
        ];
        measure(&crates, &refs(&[("crates/doc", 40), ("crates/kernel-solidcore", 900), ("crates/kernel-api", 30), ("apps/solidcraft", 2)]))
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
    fn the_cadir_boundary_is_not_coupling() {
        let crates = [krate("crates/cadmpeg", &["solidcore-cadir", "solidcore-ops"]), krate("crates/io", &["solidcore-cadir"])];
        let c = measure(&crates, &refs(&[]));
        let deps: Vec<_> = c.deps.iter().map(|(k, d)| format!("{k} {d}")).collect();
        assert_eq!(deps, ["crates/cadmpeg solidcore-ops", "crates/io solidcore-cadir"]);

        let sites: BTreeMap<String, Vec<crate::solidcore_paths::Site>> = [
            (
                "crates/cadmpeg",
                vec![site("a.rs", 1, "solidcore_cadir::read_bodies"), site("a.rs", 2, "solidcore_cadir"), site("a.rs", 3, "solidcore_ops::x")],
            ),
            ("crates/io", vec![site("b.rs", 1, "solidcore_cadir::write_body")]),
        ]
        .into_iter()
        .map(|(k, s)| (k.to_owned(), s))
        .collect();
        let kept = without_boundary(&sites);
        assert_eq!(crate::solidcore_paths::counts(&kept), refs(&[("crates/cadmpeg", 1), ("crates/io", 1)]));

        let manifest = |krate: &str, head: &[&str]| TouchedManifest {
            krate: krate.into(),
            base: BTreeSet::new(),
            head: head.iter().map(|d| (*d).to_owned()).collect(),
        };
        let v = judge(&Coupling::default(), &[], &[manifest("crates/cadmpeg", &["solidcore-cadir"])]);
        assert!(v.errors.is_empty(), "{v:?}");
        let v = judge(&Coupling::default(), &[], &[manifest("crates/cadmpeg", &["solidcore-ops"]), manifest("crates/io", &["solidcore-cadir"])]);
        assert_eq!(v.errors.len(), 2, "{v:?}");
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
            {"manifest_path": "/w/crates/kernel-solidcore/Cargo.toml", "dependencies": [{"name": "solidcore-ops", "rename": "ops"}]}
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
    #[test]
    fn the_base_is_the_merge_base_and_main_only_warns() {
        let gate = pick_base("h", Some("mb"), Some("p"), false, "origin/main").unwrap();
        assert_eq!((gate.rev.as_str(), gate.mode), ("mb", Mode::Gate));
        // On main the merge base is HEAD: the last commit against its parent, warning only.
        let main = pick_base("h", Some("h"), Some("p"), false, "origin/main").unwrap();
        assert_eq!((main.rev.as_str(), main.mode), ("p", Mode::Warn));
        assert_eq!(pick_base("h", Some("mb"), Some("p"), true, "origin/main").unwrap().mode, Mode::Warn);
        // No origin/main: a pull request's merge commit lands on HEAD~1.
        let pr = pick_base("h", None, Some("p"), false, "origin/main").unwrap();
        assert_eq!((pr.rev.as_str(), pr.mode), ("p", Mode::Gate));
        assert_eq!(pick_base("h", None, None, false, "origin/main"), None);
    }

    fn site(file: &str, line: usize, path: &str) -> crate::solidcore_paths::Site {
        crate::solidcore_paths::Site { file: file.into(), line, path: path.into() }
    }

    #[test]
    fn against_the_base_an_added_reference_fails_and_is_named() {
        let mut now = today();
        now.refs.insert("crates/doc".into(), 42);
        let files = [Touched {
            krate: "crates/doc".into(),
            file: "crates/doc/src/a.rs".into(),
            base: vec!["solidcore_record::Vec3".into()],
            head: vec![site("crates/doc/src/a.rs", 3, "solidcore_record::Vec3"), site("crates/doc/src/a.rs", 9, "solidcore_ops::fillet")],
        }];
        let v = judge(&now, &files, &[]);
        assert_eq!(v.errors.len(), 1, "{v:?}");
        assert!(v.errors[0].contains("crates/doc names 42") && v.errors[0].contains("1 more than at the base (41)"), "{v:?}");
        assert!(v.errors[0].contains("crates/doc/src/a.rs:9 solidcore_ops::fillet"), "{v:?}");
        assert!(!v.errors[0].contains(":3 "), "an old reference is not new: {v:?}");
    }

    #[test]
    fn against_the_base_drift_on_main_passes_and_moves_carry_their_references() {
        // Main took crates/doc far over the allowlist; the change touches none of its references.
        let mut now = today();
        now.refs.insert("crates/doc".into(), 900);
        now.refs.insert("crates/engine".into(), 7);
        let moved = Touched {
            krate: "crates/engine".into(),
            file: "crates/engine/src/b.rs".into(),
            base: vec!["solidcore_record::Vec3".into(); 7],
            head: (1..=7).map(|l| site("crates/engine/src/b.rs", l, "solidcore_record::Vec3")).collect(),
        };
        let v = judge(&now, &[moved], &[]);
        assert!(v.errors.is_empty() && v.shrunk.is_empty(), "{v:?}");
        assert!(!check(&now, LIST).errors.is_empty(), "the stale allowlist would have failed it");
    }

    #[test]
    fn against_the_base_a_new_manifest_dependency_fails() {
        let toml = "[dependencies]\nserde = \"1\"\nsolidcore-record = { workspace = true }\n[target.'cfg(unix)'.dev-dependencies]\nk = { git = \"https://github.com/tangency-labs/solidcore\", package = \"solidcore-tess\" }\n";
        assert_eq!(manifest_deps(toml), ["solidcore-record", "solidcore-tess"].map(String::from).into());
        let m = TouchedManifest { krate: "crates/theme".into(), base: BTreeSet::new(), head: manifest_deps(toml) };
        let kernel = TouchedManifest { krate: "crates/kernel-api".into(), base: BTreeSet::new(), head: manifest_deps(toml) };
        let v = judge(&today(), &[], &[m, kernel]);
        assert_eq!(v.errors.len(), 2, "{v:?}");
        assert!(v.errors.iter().all(|e| e.starts_with("crates/theme has a new direct dependency")), "{v:?}");
    }

    /// A scratch git repository with one app crate, `crates/a`.
    struct Repo(std::path::PathBuf);

    impl Repo {
        fn new(tag: &str) -> Repo {
            let dir = std::env::temp_dir().join(format!("xtask-kernel-coupling-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("crates/a/src")).unwrap();
            let r = Repo(dir);
            r.write("crates/a/Cargo.toml", "[package]\nname = \"a\"\n[dependencies]\nsolidcore-record = \"1\"\n");
            r.write("crates/a/src/lib.rs", "use solidcore_record::Vec3;\n");
            r
        }
        fn write(&self, path: &str, text: &str) {
            std::fs::write(self.0.join(path), text).unwrap();
        }
        fn git(&self, args: &[&str]) -> String {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(&self.0)
                .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"])
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8_lossy(&out.stdout).trim().to_owned()
        }
        fn commit(&self, msg: &str) {
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "-m", msg]);
        }
        /// The verdict `cargo xtask layers` reaches here, and the base it used.
        fn verdict(&self) -> (Option<Base>, Verdict) {
            self.verdict_against(None)
        }
        /// The same with `layers --base REF`.
        fn verdict_against(&self, base_ref: Option<&str>) -> (Option<Base>, Verdict) {
            let idents = vec!["solidcore".to_owned(), "solidcore_record".to_owned()];
            let all = crate::solidcore_paths::scan(&self.0, &idents, &[]).unwrap();
            let now = measure(&[krate("crates/a", &["solidcore-record"])], &crate::solidcore_paths::counts(&all));
            match find_base(&self.0, false, base_ref).unwrap() {
                Some(b) => {
                    let (files, manifests) = touched(&self.0, &b.rev, &idents, &all).unwrap();
                    (Some(b), judge(&now, &files, &manifests))
                }
                None => (None, check(&now, "dep crates/a solidcore-record\nrefs crates/a 1\n")),
            }
        }
    }

    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// main at M0; a branch off M0; main gains three references (M1); the branch merged onto M1
    /// the way CI's merge-main does, with origin/main at M1.
    fn pr_onto_drifted_main(tag: &str, branch_file: &str) -> Repo {
        let r = Repo::new(tag);
        r.git(&["init", "-q", "-b", "main"]);
        r.commit("M0");
        r.git(&["checkout", "-q", "-b", "pr"]);
        r.write("crates/a/src/pr.rs", branch_file);
        r.commit("the change");
        r.git(&["checkout", "-q", "main"]);
        r.write("crates/a/src/drift.rs", "use solidcore_record::{A, B};\nfn f(_: solidcore_record::C) {}\n");
        r.commit("M1");
        r.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        r.git(&["checkout", "-q", "--detach"]);
        r.git(&["merge", "-q", "--no-ff", "--no-edit", "pr"]);
        r
    }

    #[test]
    fn in_git_main_drift_does_not_fail_a_change_that_adds_none() {
        let r = pr_onto_drifted_main("drift", "fn g() {}\n");
        let (base, v) = r.verdict();
        let base = base.unwrap();
        assert_eq!((base.rev, base.mode), (r.git(&["rev-parse", "origin/main"]), Mode::Gate));
        // crates/a is at 4 against a baseline of 1, all of it from main.
        assert!(v.errors.is_empty(), "{v:?}");
    }

    /// A fork clone: `origin/main` is the fork's old main (M0), `upstream/main` has moved on (M1),
    /// and the branch started from M1 adding nothing. Against origin/main main's drift counts as
    /// the branch's; `--base upstream/main` judges only what the branch adds. A `--base` git has no
    /// merge base with fails rather than falling back (#22688).
    #[test]
    fn in_git_base_names_the_ref_a_fork_clone_is_judged_against() {
        let r = Repo::new("fork");
        r.git(&["init", "-q", "-b", "main"]);
        r.commit("M0");
        r.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        r.write("crates/a/src/drift.rs", "use solidcore_record::{A, B};\nfn f(_: solidcore_record::C) {}\n");
        r.commit("M1");
        r.git(&["update-ref", "refs/remotes/upstream/main", "HEAD"]);
        r.git(&["checkout", "-q", "-b", "pr"]);
        r.write("crates/a/src/pr.rs", "fn g() {}\n");
        r.commit("the change");
        let (stale, v) = r.verdict();
        assert_eq!(stale.map(|b| b.how), Some("merge base with origin/main".to_owned()));
        assert_eq!(v.errors.len(), 1, "main's drift counted against the fork's old main: {v:?}");
        let (base, v) = r.verdict_against(Some("upstream/main"));
        let base = base.unwrap();
        assert_eq!((base.rev, base.how.as_str(), base.mode), (r.git(&["rev-parse", "upstream/main"]), "merge base with upstream/main", Mode::Gate));
        assert!(v.errors.is_empty(), "{v:?}");
        let e = find_base(&r.0, false, Some("no-such-ref-22688")).unwrap_err();
        assert!(e.contains("no-such-ref-22688") && e.contains("no merge base"), "{e}");
        assert_eq!(parse_base(&[]), Ok(None));
        assert_eq!(parse_base(&["--base", "upstream/main"]), Ok(Some("upstream/main")));
        assert!(parse_base(&["--base"]).is_err());
        assert!(parse_base(&["--bse", "x"]).unwrap_err().contains("unknown argument `--bse`"));
    }

    #[test]
    fn in_git_an_added_reference_fails_and_is_named() {
        let r = pr_onto_drifted_main("added", "fn g(_: solidcore_record::Vec3) {}\n");
        let (_, v) = r.verdict();
        assert_eq!(v.errors.len(), 1, "{v:?}");
        assert!(v.errors[0].contains("crates/a names 5") && v.errors[0].contains("at the base (4)"), "{v:?}");
        assert!(v.errors[0].contains("crates/a/src/pr.rs:1 solidcore_record::Vec3"), "{v:?}");
        // Uncommitted work counts too.
        r.write("crates/a/src/pr.rs", "fn g() {}\n");
        assert!(r.verdict().1.errors.is_empty());
        r.write("crates/a/src/new.rs", "use solidcore_record::D;\n");
        assert_eq!(r.verdict().1.errors.len(), 1);
    }

    #[test]
    fn with_no_git_base_the_allowlist_is_the_baseline() {
        let r = Repo::new("nogit");
        assert_eq!(find_base(&r.0, false, None), Ok(None));
        assert!(r.verdict().1.errors.is_empty());
        r.write("crates/a/src/x.rs", "use solidcore_record::D;\n");
        let (base, v) = r.verdict();
        assert!(base.is_none());
        assert_eq!(v.errors.len(), 1, "{v:?}");
        assert!(v.errors[0].contains("1 more than xtask/kernel-coupling.txt allows (1)"), "{v:?}");
    }
}
