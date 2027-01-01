//! Checks the workspace's layering against `layers.toml` (docs/layers.md §3): a crate depends
//! only on lower layers, only the facade names the crates behind it, the uncut crate's module
//! references stay in the ratchet file, and the facade holds only re-exports.

mod scan;

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::Path;
use std::process::Command;

use serde_json::Value;

use scan::{ch, ident_at, lit, rel_name, rust_files, skip_ws, strip_comments, word, Violation};

const LAYERS_FILE: &str = "layers.toml";
const RATCHET_FILE: &str = "scripts/ci/layer-violations.tsv";
const RATCHET_HEADER: &str = "file\tto\trefs";
/// Facade modules nested deeper than this are refused: `check_items` recurses on each `pub mod`.
const MAX_FACADE_NESTING: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Normal,
    Build,
    Dev,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Kind::Normal => "normal",
            Kind::Build => "build",
            Kind::Dev => "dev",
        }
    }
}

/// A workspace crate and its dependencies, as `cargo metadata` names them.
pub(crate) struct Package {
    pub(crate) name: String,
    pub(crate) deps: Vec<(String, Kind)>,
}

/// The parsed `layers.toml`.
pub(crate) struct Layers {
    pub(crate) layer: BTreeMap<String, u32>,
    /// Crates not cut out of the uncut crate yet, with their layers.
    pub(crate) planned: BTreeMap<String, u32>,
    pub(crate) facade: String,
    pub(crate) behind: BTreeSet<String>,
    /// The workspace crate whose modules are cut into the planned crates, if any.
    pub(crate) uncut: Option<String>,
    /// (module prefix, planned or layered crate) pairs; the longest prefix wins.
    pub(crate) modules: Vec<(String, String)>,
}

impl Layers {
    /// The layer of every named crate, `[layers]` and `[planned]` together.
    pub(crate) fn all_layers(&self) -> BTreeMap<String, u32> {
        self.layer
            .iter()
            .chain(&self.planned)
            .map(|(name, level)| (name.clone(), *level))
            .collect()
    }
}

/// What `cargo xtask layers` does with the scan: check it, rewrite the ratchet, or print it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Check,
    Update,
    Print,
}

fn mode_of(args: &[OsString]) -> io::Result<Mode> {
    match args {
        [] => Ok(Mode::Check),
        [one] if one.to_str() == Some("--update") => Ok(Mode::Update),
        [one] if one.to_str() == Some("--print-violations") => Ok(Mode::Print),
        _ => Err(io::Error::other(
            "usage: cargo xtask layers [--update | --print-violations]",
        )),
    }
}

pub(crate) fn run(args: &[OsString]) -> io::Result<()> {
    let mode = mode_of(args)?;
    let root = fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))?;
    let text = fs::read_to_string(root.join(LAYERS_FILE))?;
    let layers = parse(&text).map_err(io::Error::other)?;
    if mode == Mode::Print {
        let rows = uncut_scan(&root, &layers)?
            .ok_or_else(|| io::Error::other("layers: --print-violations needs [uncut]"))?;
        for v in &rows {
            println!("{}\t{}\t{}", v.file, v.to, v.count);
        }
        return Ok(());
    }
    let packages = metadata(&root)?;
    let mut problems = check(&layers, &packages);
    problems.extend(facade_problems(&root, &layers.facade)?);
    let mut notices = Vec::new();
    if let Some(uncut) = &layers.uncut {
        let found = keyed(uncut, uncut_scan(&root, &layers)?.unwrap_or_default());
        let ratchet_path = root.join(RATCHET_FILE);
        let ratchet = parse_ratchet(&fs::read_to_string(&ratchet_path)?)?;
        if mode == Mode::Update {
            problems.extend(update(
                &ratchet_path,
                &ratchet.prefix,
                &ratchet.rows,
                &found,
            )?);
        } else {
            let (found_problems, stale) = judge(&found, &ratchet.rows);
            problems.extend(found_problems);
            notices = stale;
        }
    }
    for notice in &notices {
        eprintln!("{notice}");
    }
    if problems.is_empty() {
        let edges: usize = packages.iter().map(|p| p.deps.len()).sum();
        println!(
            "layers: {} crates, {} workspace edges, ok",
            packages.len(),
            edges
        );
        return Ok(());
    }
    for problem in &problems {
        eprintln!("{problem}");
    }
    Err(io::Error::other(format!(
        "layers: {} problem(s)",
        problems.len()
    )))
}

/// The uncut crate's module references, or `None` when `layers.toml` names no uncut crate.
fn uncut_scan(root: &Path, layers: &Layers) -> io::Result<Option<Vec<Violation>>> {
    let Some(uncut) = &layers.uncut else {
        return Ok(None);
    };
    let src = root.join("crates").join(uncut).join("src");
    scan::scan(&src, &layers.modules, &layers.all_layers()).map(Some)
}

/// The scan keyed by its repo-relative file (`crates/<uncut>/src/<file>`) and target module.
fn keyed(uncut: &str, rows: Vec<Violation>) -> BTreeMap<(String, String), Violation> {
    rows.into_iter()
        .map(|v| ((format!("crates/{uncut}/src/{}", v.file), v.to.clone()), v))
        .collect()
}

/// The ratchet file: its leading lines (kept verbatim on `--update`) and its rows.
struct Ratchet {
    prefix: String,
    rows: BTreeMap<(String, String), u32>,
}

fn parse_ratchet(text: &str) -> io::Result<Ratchet> {
    let mut prefix = String::new();
    let mut rows = BTreeMap::new();
    let mut in_rows = false;
    for line in text.lines() {
        if !in_rows {
            if line == RATCHET_HEADER {
                in_rows = true;
            } else {
                prefix.push_str(line);
                prefix.push('\n');
            }
            continue;
        }
        if line.is_empty() {
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        let [file, to, refs] = fields.as_slice() else {
            return Err(io::Error::other(format!(
                "{RATCHET_FILE}: row {line:?} is not file, to, refs"
            )));
        };
        let count: u32 = refs.parse().map_err(io::Error::other)?;
        if rows
            .insert((file.to_string(), to.to_string()), count)
            .is_some()
        {
            return Err(io::Error::other(format!(
                "{RATCHET_FILE}: duplicate row {file} -> {to}"
            )));
        }
    }
    if !in_rows {
        return Err(io::Error::other(format!(
            "{RATCHET_FILE}: no `{RATCHET_HEADER}` header"
        )));
    }
    Ok(Ratchet { prefix, rows })
}

fn render_ratchet(prefix: &str, rows: &BTreeMap<(String, String), u32>) -> String {
    let mut out = String::from(prefix);
    out.push_str(RATCHET_HEADER);
    out.push('\n');
    for ((file, to), count) in rows {
        out.push_str(file);
        out.push('\t');
        out.push_str(to);
        out.push('\t');
        out.push_str(&count.to_string());
        out.push('\n');
    }
    out
}

/// Check 2: the scan against the ratchet. A reference the ratchet does not cover (a new pair, or
/// a count above the row's) is a problem; a row that shrank or vanished is a notice.
fn judge(
    found: &BTreeMap<(String, String), Violation>,
    ratchet: &BTreeMap<(String, String), u32>,
) -> (Vec<String>, Vec<String>) {
    let mut problems = Vec::new();
    let mut notices = Vec::new();
    for ((file, to), v) in found {
        let allowed = ratchet
            .get(&(file.clone(), to.clone()))
            .copied()
            .unwrap_or(0);
        if v.count > allowed {
            problems.push(format!(
                "layers: {file} -> {to}: {} references, {allowed} allowed ({} layer {} -> {} layer {})",
                v.count, v.from_crate, v.from_layer, v.to_crate, v.to_layer
            ));
        }
    }
    for ((file, to), allowed) in ratchet {
        let now = found
            .get(&(file.clone(), to.clone()))
            .map_or(0, |v| v.count);
        if now < *allowed {
            notices.push(format!(
                "layers: {file} -> {to}: row allows {allowed}, {now} found; run `cargo xtask layers --update`"
            ));
        }
    }
    (problems, notices)
}

/// `--update`: rewrites the ratchet from the scan, unless a pair is new or a count grew; then the
/// file is untouched and the refusals are returned.
fn update(
    path: &Path,
    prefix: &str,
    ratchet: &BTreeMap<(String, String), u32>,
    found: &BTreeMap<(String, String), Violation>,
) -> io::Result<Vec<String>> {
    let mut refusals = Vec::new();
    let mut counts = BTreeMap::new();
    for ((file, to), v) in found {
        let key = (file.clone(), to.clone());
        match ratchet.get(&key) {
            None => refusals.push(format!(
                "layers: --update refuses: {file} -> {to} is a new reference ({} references)",
                v.count
            )),
            Some(&allowed) if v.count > allowed => refusals.push(format!(
                "layers: --update refuses: {file} -> {to} grew from {allowed} to {}",
                v.count
            )),
            Some(_) => {}
        }
        counts.insert(key, v.count);
    }
    if refusals.is_empty() {
        fs::write(path, render_ratchet(prefix, &counts))?;
    }
    Ok(refusals)
}

/// Every problem with the dependency graph, sorted; empty when the layering holds.
pub(crate) fn check(layers: &Layers, packages: &[Package]) -> Vec<String> {
    let members: BTreeSet<&str> = packages.iter().map(|p| p.name.as_str()).collect();
    let mut problems = Vec::new();
    for p in packages {
        if !layers.layer.contains_key(&p.name) {
            problems.push(format!("layers: {} has no layer in layers.toml", p.name));
        }
    }
    for name in layers.layer.keys() {
        if !members.contains(name.as_str()) {
            problems.push(format!(
                "layers: layers.toml names {name}, which is not a workspace crate"
            ));
        }
    }
    for name in layers.planned.keys() {
        if members.contains(name.as_str()) {
            problems.push(format!(
                "layers: layers.toml plans {name}, which is already a workspace crate"
            ));
        }
    }

    for named in std::iter::once(&layers.facade).chain(&layers.behind) {
        if !layers.layer.contains_key(named) {
            problems.push(format!(
                "layers: layers.toml names {named} in [facade], but gives it no layer"
            ));
        }
    }
    for p in packages {
        for (dep, kind) in &p.deps {
            if !members.contains(dep.as_str()) {
                continue;
            }
            if let (Some(&own), Some(&below)) = (layers.layer.get(&p.name), layers.layer.get(dep)) {
                // A dev-dependency may stay in its own layer: tests are not part of the layering.
                let refused = match kind {
                    Kind::Dev => below > own,
                    Kind::Normal | Kind::Build => below >= own,
                };
                if refused {
                    problems.push(format!(
                        "layers: {} (layer {own}) depends on {dep} (layer {below}) [{}]",
                        p.name,
                        kind.label()
                    ));
                }
            }
            let facade = layers.facade.as_str();
            if layers.behind.contains(dep) && p.name != facade && !layers.behind.contains(&p.name) {
                problems.push(format!(
                    "layers: {} depends on {dep}, which only the facade {facade} may name",
                    p.name
                ));
            }
        }
    }
    problems.sort();
    problems
}

/// Runs `cargo metadata` in the workspace root and reads its workspace packages.
fn metadata(root: &Path) -> io::Result<Vec<Package>> {
    let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let out = Command::new(cargo)
        .args(["metadata", "--no-deps", "--format-version", "1"])
        .current_dir(root)
        .output()?;
    if !out.status.success() {
        return Err(io::Error::other(format!(
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    let text = String::from_utf8(out.stdout).map_err(io::Error::other)?;
    let value: Value = serde_json::from_str(&text).map_err(io::Error::other)?;
    packages_from(&value)
}

fn packages_from(value: &Value) -> io::Result<Vec<Package>> {
    let list = value
        .get("packages")
        .and_then(Value::as_array)
        .ok_or_else(|| io::Error::other("cargo metadata: no packages array"))?;
    list.iter()
        .map(|p| -> io::Result<Package> {
            let name = p
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| io::Error::other("cargo metadata: a package has no name"))?;
            let deps = p
                .get("dependencies")
                .and_then(Value::as_array)
                .ok_or_else(|| io::Error::other("cargo metadata: no dependencies array"))?;
            let deps = deps
                .iter()
                .map(|d| -> io::Result<(String, Kind)> {
                    let dep = d.get("name").and_then(Value::as_str).ok_or_else(|| {
                        io::Error::other("cargo metadata: a dependency has no name")
                    })?;
                    let kind = match d.get("kind") {
                        None | Some(Value::Null) => Kind::Normal,
                        Some(Value::String(s)) if s == "dev" => Kind::Dev,
                        Some(Value::String(s)) if s == "build" => Kind::Build,
                        Some(other) => {
                            return Err(io::Error::other(format!(
                                "cargo metadata: unknown dependency kind {other:?}"
                            )))
                        }
                    };
                    Ok((dep.to_string(), kind))
                })
                .collect::<io::Result<Vec<_>>>()?;
            Ok(Package {
                name: name.to_string(),
                deps,
            })
        })
        .collect()
}

/// Reads the strict subset of TOML that `layers.toml` uses; any other syntax is an error.
pub(crate) fn parse(text: &str) -> Result<Layers, String> {
    let mut section: Option<&str> = None;
    let mut seen: BTreeSet<(&str, String)> = BTreeSet::new();
    let mut layer = BTreeMap::new();
    let mut planned = BTreeMap::new();
    let mut facade: Option<String> = None;
    let mut behind = BTreeSet::new();
    let mut uncut: Option<String> = None;
    let mut modules = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        let line_no = index + 1;
        let fail = |what: &str| format!("{LAYERS_FILE}:{line_no}: {what}");
        let line = strip_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        if let Some(inner) = line.strip_prefix('[') {
            let name = inner
                .strip_suffix(']')
                .ok_or_else(|| fail("unterminated section header"))?
                .trim();
            section = match name {
                "layers" => Some("layers"),
                "planned" => Some("planned"),
                "uncut" => Some("uncut"),
                "modules" => Some("modules"),
                "facade" => Some("facade"),
                other => return Err(fail(&format!("unknown section [{other}]"))),
            };
            continue;
        }
        let current = section.ok_or_else(|| fail("key before any section"))?;
        let (raw_key, raw_value) = line
            .split_once('=')
            .ok_or_else(|| fail("expected `key = value`"))?;
        let key = parse_key(raw_key.trim()).ok_or_else(|| fail("invalid key"))?;
        if !seen.insert((current, key.clone())) {
            return Err(fail(&format!("duplicate key {key} in [{current}]")));
        }
        let value = parse_value(raw_value.trim()).ok_or_else(|| fail("invalid value"))?;
        match (current, key.as_str(), value) {
            ("layers", _, Literal::Int(n)) => {
                layer.insert(key, n);
            }
            ("planned", _, Literal::Int(n)) => {
                planned.insert(key, n);
            }
            ("uncut", "crate", Literal::Str(name)) => uncut = Some(name),
            ("modules", _, Literal::Str(name)) => modules.push((key, name)),
            ("facade", "crate", Literal::Str(name)) => facade = Some(name),
            ("facade", "behind", Literal::Strs(names)) => behind.extend(names),
            (_, _, _) => return Err(fail(&format!("unexpected key {key} in [{current}]"))),
        }
    }
    let facade = facade.ok_or_else(|| format!("{LAYERS_FILE}: [facade] needs crate = \"...\""))?;
    for name in planned.keys() {
        if layer.contains_key(name) {
            return Err(format!(
                "{LAYERS_FILE}: {name} is in both [layers] and [planned]"
            ));
        }
    }
    if let Some(name) = &uncut {
        if !layer.contains_key(name) {
            return Err(format!("{LAYERS_FILE}: [uncut] crate {name} has no layer"));
        }
    }
    for (prefix, name) in &modules {
        if !layer.contains_key(name) && !planned.contains_key(name) {
            return Err(format!(
                "{LAYERS_FILE}: [modules] {prefix} names {name}, which has no layer"
            ));
        }
    }
    Ok(Layers {
        layer,
        planned,
        facade,
        behind,
        uncut,
        modules,
    })
}

/// Check 3: the facade's sources hold only attributes, `pub use` and `pub mod NAME { … }` of
/// the same, so every item a caller names is defined in a crate behind it.
fn facade_problems(root: &Path, facade: &str) -> io::Result<Vec<String>> {
    let src = root.join("crates").join(facade).join("src");
    let mut problems = Vec::new();
    for path in rust_files(&src)? {
        let rel = rel_name(&src, &path)?;
        for line in facade_holes(&fs::read_to_string(&path)?)? {
            problems.push(format!(
                "layers: crates/{facade}/src/{rel}:{line}: the facade holds only re-exports"
            ));
        }
    }
    Ok(problems)
}

/// The lines of `text` (a facade source) holding an item other than a re-export.
fn facade_holes(text: &str) -> io::Result<Vec<usize>> {
    let stripped: Vec<char> = strip_comments(text).chars().collect();
    let mut bad = Vec::new();
    check_items(&stripped, 0, stripped.len(), 0, &mut bad)?;
    let lines = bad
        .into_iter()
        .map(|at| stripped.iter().take(at).filter(|&&c| c == '\n').count() + 1)
        .collect();
    Ok(lines)
}

/// Pushes the offset of every item in `s[i..end]` that is not an attribute, a `pub use`, or a
/// `pub mod NAME { … }` whose body holds only those.
fn check_items(
    s: &[char],
    mut i: usize,
    end: usize,
    depth: usize,
    bad: &mut Vec<usize>,
) -> io::Result<()> {
    if depth > MAX_FACADE_NESTING {
        return Err(io::Error::other(format!(
            "layers: the facade nests modules deeper than {MAX_FACADE_NESTING}"
        )));
    }
    loop {
        i = skip_ws(s, i);
        if i >= end {
            return Ok(());
        }
        if lit(s, i, "#![") || lit(s, i, "#[") {
            let open = if lit(s, i, "#![") { i + 2 } else { i + 1 };
            let Some(close) = close_of(s, open, '[', ']', end) else {
                bad.push(i);
                return Ok(());
            };
            i = close + 1;
            continue;
        }
        if word(s, i, "pub") {
            let j = skip_ws(s, i + 3);
            if word(s, j, "use") {
                if let Some(semi) = (j + 3..end).find(|&k| ch(s, k) == Some(';')) {
                    i = semi + 1;
                    continue;
                }
            } else if word(s, j, "mod") {
                if let Some((name_end, _)) = ident_at(s, skip_ws(s, j + 3)) {
                    let brace = skip_ws(s, name_end);
                    if ch(s, brace) == Some('{') {
                        if let Some(close) = close_of(s, brace, '{', '}', end) {
                            check_items(s, brace + 1, close, depth + 1, bad)?;
                            i = close + 1;
                            continue;
                        }
                    }
                }
            }
        }
        bad.push(i);
        return Ok(());
    }
}

/// The offset of the bracket closing the one at `open`, within `s[..end]`.
fn close_of(s: &[char], open: usize, open_c: char, close_c: char, end: usize) -> Option<usize> {
    let mut depth = 0usize;
    for k in open..end {
        match ch(s, k) {
            Some(c) if c == open_c => depth += 1,
            Some(c) if c == close_c => {
                depth -= 1;
                if depth == 0 {
                    return Some(k);
                }
            }
            _ => {}
        }
    }
    None
}

/// Removes a `#` comment that is outside a string.
fn strip_comment(line: &str) -> &str {
    let mut in_string = false;
    for (i, c) in line.char_indices() {
        match c {
            '"' => in_string = !in_string,
            '#' if !in_string => return line.get(..i).unwrap_or(line),
            _ => {}
        }
    }
    line
}

/// A bare key (ASCII letters, digits, `-`, `_`) or a quoted string key.
fn parse_key(raw: &str) -> Option<String> {
    if let Some(quoted) = unquote(raw) {
        return Some(quoted.to_string());
    }
    let bare = !raw.is_empty()
        && raw
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    bare.then(|| raw.to_string())
}

enum Literal {
    Int(u32),
    Str(String),
    Strs(Vec<String>),
}

fn parse_value(raw: &str) -> Option<Literal> {
    if let Some(inner) = raw.strip_prefix('[') {
        let inner = inner.strip_suffix(']')?.trim();
        if inner.is_empty() {
            return Some(Literal::Strs(Vec::new()));
        }
        let items = inner
            .split(',')
            .map(|item| unquote(item.trim()).map(str::to_string))
            .collect::<Option<Vec<_>>>()?;
        return Some(Literal::Strs(items));
    }
    if let Some(s) = unquote(raw) {
        return Some(Literal::Str(s.to_string()));
    }
    if !raw.is_empty() && raw.chars().all(|c| c.is_ascii_digit()) {
        return raw.parse::<u32>().ok().map(Literal::Int);
    }
    None
}

/// The text of a `"string"` with no quote inside it; `None` for anything else.
fn unquote(raw: &str) -> Option<&str> {
    let inner = raw.strip_prefix('"')?.strip_suffix('"')?;
    (!inner.contains('"')).then_some(inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pkg(name: &str, deps: &[(&str, Kind)]) -> Package {
        Package {
            name: name.to_string(),
            deps: deps.iter().map(|(d, k)| (d.to_string(), *k)).collect(),
        }
    }

    fn layers(rows: &[(&str, u32)], facade: &str, behind: &[&str]) -> Layers {
        Layers {
            layer: rows.iter().map(|(n, l)| (n.to_string(), *l)).collect(),
            planned: BTreeMap::new(),
            facade: facade.to_string(),
            behind: behind.iter().map(ToString::to_string).collect(),
            uncut: None,
            modules: Vec::new(),
        }
    }

    fn ratchet_rows(rows: &[(&str, &str, u32)]) -> BTreeMap<(String, String), u32> {
        rows.iter()
            .map(|(f, t, n)| ((f.to_string(), t.to_string()), *n))
            .collect()
    }

    fn found_rows(rows: &[(&str, &str, u32)]) -> BTreeMap<(String, String), Violation> {
        rows.iter()
            .map(|(f, t, n)| {
                (
                    (f.to_string(), t.to_string()),
                    Violation {
                        file: f.to_string(),
                        from_crate: "a".to_string(),
                        from_layer: 1,
                        to: t.to_string(),
                        to_crate: "b".to_string(),
                        to_layer: 2,
                        count: *n,
                    },
                )
            })
            .collect()
    }

    #[test]
    fn upward_normal_dependency_is_refused() {
        let l = layers(&[("a", 1), ("b", 2)], "a", &[]);
        let problems = check(&l, &[pkg("a", &[("b", Kind::Normal)]), pkg("b", &[])]);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("a (layer 1) depends on b (layer 2) [normal]"));
    }

    #[test]
    fn dev_dependency_may_stay_in_its_layer() {
        let l = layers(&[("a", 1), ("b", 1)], "a", &[]);
        let dev = check(&l, &[pkg("a", &[("b", Kind::Dev)]), pkg("b", &[])]);
        assert!(dev.is_empty(), "{dev:?}");
        let normal = check(&l, &[pkg("a", &[("b", Kind::Normal)]), pkg("b", &[])]);
        assert_eq!(normal.len(), 1, "{normal:?}");
    }

    #[test]
    fn unlisted_crate_is_refused() {
        let l = layers(&[("a", 1)], "a", &[]);
        let problems = check(&l, &[pkg("a", &[]), pkg("c", &[])]);
        assert_eq!(
            problems,
            vec!["layers: c has no layer in layers.toml".to_string()]
        );
    }

    #[test]
    fn listed_non_member_is_refused() {
        let l = layers(&[("a", 1), ("gone", 2)], "a", &[]);
        let problems = check(&l, &[pkg("a", &[])]);
        assert_eq!(
            problems,
            vec!["layers: layers.toml names gone, which is not a workspace crate".to_string()]
        );
    }

    #[test]
    fn behind_crate_only_named_by_facade() {
        let l = layers(&[("f", 3), ("k", 1), ("o", 4)], "f", &["k"]);
        let other = check(
            &l,
            &[
                pkg("o", &[("k", Kind::Normal)]),
                pkg("k", &[]),
                pkg("f", &[]),
            ],
        );
        assert_eq!(other.len(), 1, "{other:?}");
        assert!(other[0].contains("o depends on k, which only the facade f may name"));
        let facade = check(
            &l,
            &[
                pkg("f", &[("k", Kind::Normal)]),
                pkg("k", &[]),
                pkg("o", &[]),
            ],
        );
        assert!(facade.is_empty(), "{facade:?}");
    }

    #[test]
    fn duplicate_key_is_refused() {
        let err = parse("[layers]\n\"a\" = 1\n\"a\" = 2\n[facade]\ncrate = \"a\"\n").err();
        assert!(err.is_some_and(|e| e.contains(":3: duplicate key a")));
    }

    #[test]
    fn unknown_section_is_refused() {
        let err = parse("[bogus]\n[facade]\ncrate = \"a\"\n").err();
        assert!(err.is_some_and(|e| e.contains(":1: unknown section [bogus]")));
    }

    #[test]
    fn trailing_comment_is_accepted() {
        let l = parse("[layers]\n\"a\" = 1 # the kernel\n[facade]\ncrate = \"a\" # why\n")
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(l.layer.get("a"), Some(&1));
        assert_eq!(l.facade, "a");
    }

    #[test]
    fn repo_layers_toml_parses() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../layers.toml");
        let text = fs::read_to_string(path).unwrap_or_else(|e| panic!("{e}"));
        let l = parse(&text).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(l.layer.get("cad-values"), Some(&0));
        assert!(l.behind.contains("solidcore-blend"));
    }

    #[test]
    fn planned_and_uncut_sections_parse() {
        let text = "[layers]\n\"k\" = 1\n[planned]\n\"p\" = 0\n[uncut]\ncrate = \"k\"\n\
                    [modules]\n\"a::b\" = \"p\"\n[facade]\ncrate = \"f\"\n";
        let l = parse(text).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(l.planned.get("p"), Some(&0));
        assert_eq!(l.uncut.as_deref(), Some("k"));
        assert_eq!(l.modules, [("a::b".to_string(), "p".to_string())]);
    }

    #[test]
    fn module_naming_an_unknown_crate_is_refused() {
        let text = "[layers]\n\"k\" = 1\n[modules]\n\"a\" = \"ghost\"\n[facade]\ncrate = \"k\"\n";
        let err = parse(text).err();
        assert!(err.is_some_and(|e| e.contains("[modules] a names ghost, which has no layer")));
    }

    #[test]
    fn facade_of_re_exports_passes() {
        let text = "#![forbid(unsafe_code)]\npub use a::b;\npub mod x { pub use y::*; }\n";
        assert_eq!(
            facade_holes(text).unwrap_or_else(|e| panic!("{e}")),
            Vec::<usize>::new()
        );
    }

    #[test]
    fn facade_with_a_fn_or_a_file_module_names_its_line() {
        let fn_text = "pub use a::b;\nfn f() {}\n";
        assert_eq!(facade_holes(fn_text).unwrap_or_else(|e| panic!("{e}")), [2]);
        let mod_text = "pub use a::b;\n\nmod z;\n";
        assert_eq!(
            facade_holes(mod_text).unwrap_or_else(|e| panic!("{e}")),
            [3]
        );
    }

    #[test]
    fn ratchet_refuses_a_new_pair_and_a_grown_count() {
        let ratchet = ratchet_rows(&[("crates/k/src/a.rs", "x", 2)]);
        let grown = found_rows(&[("crates/k/src/a.rs", "x", 3)]);
        let (problems, notices) = judge(&grown, &ratchet);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("3 references, 2 allowed (a layer 1 -> b layer 2)"));
        assert_eq!(notices, Vec::<String>::new());
        let new_pair = found_rows(&[("crates/k/src/b.rs", "y", 1)]);
        let (problems, _) = judge(&new_pair, &ratchet);
        assert!(problems[0].contains("crates/k/src/b.rs -> y: 1 references, 0 allowed"));
    }

    #[test]
    fn ratchet_gives_a_notice_for_a_shrunk_or_gone_row() {
        let ratchet = ratchet_rows(&[("crates/k/src/a.rs", "x", 2), ("crates/k/src/c.rs", "z", 1)]);
        let shrunk = found_rows(&[("crates/k/src/a.rs", "x", 1)]);
        let (problems, notices) = judge(&shrunk, &ratchet);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(notices.len(), 2, "{notices:?}");
        assert!(notices[0].contains("a.rs -> x: row allows 2, 1 found"));
    }

    #[test]
    fn update_refuses_growth_and_leaves_the_file() {
        let ratchet = ratchet_rows(&[("crates/k/src/a.rs", "x", 2)]);
        let grown = found_rows(&[("crates/k/src/a.rs", "x", 3)]);
        let refusals =
            update(Path::new(""), "", &ratchet, &grown).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(refusals.len(), 1, "{refusals:?}");
        let new_pair = found_rows(&[("crates/k/src/b.rs", "y", 1)]);
        let refusals =
            update(Path::new(""), "", &ratchet, &new_pair).unwrap_or_else(|e| panic!("{e}"));
        assert!(refusals[0].contains("is a new reference"));
    }

    #[test]
    fn ratchet_round_trips_with_its_header() {
        let text = "# keep me\nfile\tto\trefs\ncrates/k/src/a.rs\tx\t2\n";
        let ratchet = parse_ratchet(text).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(ratchet.prefix, "# keep me\n");
        assert_eq!(render_ratchet(&ratchet.prefix, &ratchet.rows), text);
    }
}
