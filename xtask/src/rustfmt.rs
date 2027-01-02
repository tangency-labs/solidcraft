//! `cargo xtask fmt`: rustfmt over the files `cargo fmt --all` formats, a few at a time.
//!
//! `cargo fmt --all` hands the root file of every target of the workspace and of its local path
//! dependencies (solidcore's crates) to one `rustfmt` process per edition. Here that is several
//! hundred paths, and Windows starts no process whose command line is longer than 32,767
//! characters: `The filename or extension is too long. (os error 206)`, before any file is read.
//! Naming packages (`cargo fmt -p`) does not help, since one package's test files alone can be
//! too many.
//!
//! So this collects the same files the way `cargo fmt --all` does (`cargo metadata --no-deps`,
//! then the manifest of each path dependency) and runs `rustfmt` on as many at a time as fit,
//! on every platform.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The most characters of file arguments one `rustfmt` run is given. Windows allows a whole
/// command line 32,767 UTF-16 units (`CreateProcessW`); the rest is room for the program and
/// its options.
const ARGS_MAX: usize = 30_000;

/// The most runs one edition's roots are split into for `--check`, which runs them side by side.
/// With eight the run holding the largest crate already sets the time; more would only add
/// rustfmt processes, each holding a crate's syntax trees in memory.
const RUNS_MAX: usize = 8;

/// The root files to format, by edition. rustfmt follows each one's `mod` lines itself.
pub type Roots = BTreeMap<String, BTreeSet<PathBuf>>;

/// Threshold above which a crate root's module tree is split into smaller subtrees + branch files
/// during `--check`, so giant crates (`engine`, `doc`, `ui-egui`, `solidcore-kernel`) do not
/// monopolize a single core while avoiding hundreds of per-file stdin `rustfmt` spawns.
const SPLIT_BYTES: u64 = 2_000_000;

/// Whether an item carries `#[rustfmt::skip]` (directly or inside `#[cfg_attr(..., rustfmt::skip)]`).
fn has_rustfmt_skip(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|a| {
        let path_is_skip = |p: &syn::Path| {
            let mut segs = p.segments.iter().map(|s| s.ident.to_string());
            matches!((segs.next().as_deref(), segs.next().as_deref(), segs.next()), (Some("rustfmt"), Some("skip"), None))
        };
        if path_is_skip(a.path()) {
            return true;
        }
        if a.path().is_ident("cfg_attr")
            && let Ok(items) = a.parse_args_with(syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated)
        {
            return items.iter().skip(1).any(|m| path_is_skip(m.path()));
        }
        false
    })
}

/// Collects every literal `path = "..."` inside a `#[cfg_attr(pred, ...)]` meta list (including
/// nested `cfg_attr`). Returns `None` if a `path` attribute has a non-literal value so the caller
/// can fall back to checking the root unsplit.
fn collect_cfg_attr_paths(meta: &syn::Meta, out: &mut Vec<String>) -> Option<()> {
    let syn::Meta::List(list) = meta else { return Some(()) };
    if !list.path.is_ident("cfg_attr") {
        return Some(());
    }
    let items = list.parse_args_with(syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated).ok()?;
    for item in items.iter().skip(1) {
        if item.path().is_ident("path") {
            if let syn::Meta::NameValue(nv) = item
                && let syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(s), .. }) = &nv.value
            {
                out.push(s.value());
            } else {
                return None;
            }
        } else if item.path().is_ident("cfg_attr") {
            collect_cfg_attr_paths(item, out)?;
        }
    }
    Some(())
}

/// Out-of-line module files declared anywhere in `items` (including `#[cfg(test)]` and
/// `#[cfg_attr(..., path = "...")]`), skipping `#[rustfmt::skip]` modules. Returns `None` if a
/// `#[path = ...]` cannot be resolved literally, so the caller can fall back to checking the root
/// unsplit.
fn declared_all_mods(items: &[syn::Item], here: &Path, dir: &Path, out: &mut Vec<(PathBuf, bool)>) -> Option<()> {
    for item in items {
        let syn::Item::Mod(m) = item else { continue };
        if has_rustfmt_skip(&m.attrs) {
            continue;
        }
        let mut custom_path: Option<String> = None;
        let mut cfg_paths: Vec<String> = Vec::new();
        for a in &m.attrs {
            if a.path().is_ident("path") {
                if let syn::Meta::NameValue(nv) = &a.meta
                    && let syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(s), .. }) = &nv.value
                {
                    custom_path = Some(s.value());
                } else {
                    return None;
                }
            } else if a.path().is_ident("cfg_attr") {
                collect_cfg_attr_paths(&a.meta, &mut cfg_paths)?;
            }
        }
        let name = m.ident.to_string();
        match &m.content {
            Some((_, inner)) => {
                if !cfg_paths.is_empty() {
                    return None;
                }
                let base = match &custom_path {
                    Some(p) => here.join(p),
                    None => dir.join(&name),
                };
                declared_all_mods(inner, &base, &base, out)?;
            }
            None => {
                let push_path = |out: &mut Vec<(PathBuf, bool)>, p: &str| {
                    let file = here.join(p);
                    let owns = matches!(file.file_name().and_then(|n| n.to_str()), Some("mod.rs" | "lib.rs" | "main.rs"));
                    if file.is_file() {
                        out.push((file, owns));
                    }
                };
                if let Some(p) = &custom_path {
                    push_path(out, p);
                } else {
                    let flat = dir.join(format!("{name}.rs"));
                    let nested = dir.join(&name).join("mod.rs");
                    if flat.is_file() {
                        out.push((flat, false));
                    } else if nested.is_file() {
                        out.push((nested, true));
                    }
                }
                for p in &cfg_paths {
                    push_path(out, p);
                }
            }
        }
    }
    Some(())
}

/// Splits a large crate root into `(subtree_files, branch_files)`: subtrees at or below
/// `split_bytes` (or leaf files with no out-of-line `mod` declarations) are passed directly to
/// `rustfmt --check` in balanced batches; only oversized branch files (`> split_bytes`) are
/// checked individually via stdin (`--emit stdout`) so `rustfmt` does not re-format their
/// children. Returns `None` on any parse/macro edge case so the caller falls back to passing
/// `root_file` whole.
fn split_large_root(root_file: &Path, split_bytes: u64, dir_cache: &mut HashMap<PathBuf, u64>) -> Option<(Vec<PathBuf>, Vec<PathBuf>)> {
    let mut subtrees = Vec::new();
    let mut branches = Vec::new();
    let mut seen = BTreeSet::new();
    let owns_root = matches!(root_file.file_name().and_then(|n| n.to_str()), Some("lib.rs" | "main.rs" | "mod.rs"));
    let mut stack = vec![(root_file.to_path_buf(), owns_root)];
    while let Some((file, owns)) = stack.pop() {
        if !seen.insert(file.clone()) {
            continue;
        }
        if file != root_file && tree_bytes_cached(&file, dir_cache) <= split_bytes {
            subtrees.push(file);
            continue;
        }
        let source = std::fs::read_to_string(&file).ok()?;
        if !crate::mesh_decisions::may_have_out_of_line_mod(&source) {
            subtrees.push(file);
            continue;
        }
        let ast = syn::parse_file(&source).ok()?;
        let here = file.parent().unwrap_or(Path::new("."));
        let dir = if owns { here.to_path_buf() } else { here.join(file.file_stem().unwrap_or_default()) };
        let mut children = Vec::new();
        declared_all_mods(&ast.items, here, &dir, &mut children)?;
        if children.is_empty() {
            subtrees.push(file);
        } else {
            branches.push(file);
            stack.extend(children);
        }
    }
    Some((subtrees, branches))
}

/// True when `bytes` uses consistent CRLF (`\r\n`) line endings with no bare `\r` or bare `\n`.
fn is_pure_crlf(bytes: &[u8]) -> bool {
    let mut has_crlf = false;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\r' => {
                if bytes.get(i + 1) != Some(&b'\n') {
                    return false;
                }
                has_crlf = true;
                i += 2;
            }
            b'\n' => return false,
            _ => i += 1,
        }
    }
    has_crlf
}

/// Finds the nearest `rustfmt.toml` or `.rustfmt.toml` walking upward from `file`.
fn nearest_config(file: &Path, stop: &Path) -> Option<PathBuf> {
    let mut dir = file.parent();
    while let Some(d) = dir {
        for name in ["rustfmt.toml", ".rustfmt.toml"] {
            let candidate = d.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        if d == stop {
            break;
        }
        dir = d.parent();
    }
    None
}

/// Checks one branch file via stdin (`rustfmt --emit stdout`) so child `mod` files are not
/// re-walked. Returns `Ok(None)` when formatted, `Ok(Some(diff))` when unformatted.
fn check_branch_stdin(program: &std::ffi::OsStr, root: &Path, edition: &str, file: &Path) -> Result<Option<String>, String> {
    use std::io::Write;
    use std::process::Stdio;
    let orig = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let mut c = Command::new(program);
    c.current_dir(root).args(["--edition", edition, "--emit", "stdout"]);
    if let Some(cfg) = nearest_config(file, root) {
        c.arg("--config-path").arg(cfg);
    }
    let mut child = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("rustfmt: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(&orig).map_err(|e| format!("{}: {e}", file.display()))?;
    }
    let out = child.wait_with_output().map_err(|e| format!("rustfmt: {e}"))?;
    if !out.status.success() {
        return Err(format!("{}: rustfmt failed: {}", file.display(), String::from_utf8_lossy(&out.stderr)));
    }
    let matches = if out.stdout == orig {
        true
    } else if is_pure_crlf(&orig) {
        // `rustfmt --check <file>` preserves consistent CRLF under default `newline_style = Auto`,
        // while `--emit stdout` writes LF. Compare after normalizing LF to CRLF.
        let mut crlf = Vec::with_capacity(orig.len());
        for &b in &out.stdout {
            if b == b'\n' {
                crlf.push(b'\r');
            }
            crlf.push(b);
        }
        crlf == orig
    } else {
        false
    };
    if matches { Ok(None) } else { Ok(Some(format!("Diff in {} (not formatted; run `cargo xtask fmt`)\n", file.display()))) }
}

/// Formats the workspace and its path dependencies, or with `check` only reports what is not
/// formatted. Every run is made, so one failure does not hide the others.
pub fn run(root: &Path, check: bool) -> Result<(), String> {
    let roots = roots(&root.join("Cargo.toml"), &mut |manifest| {
        if !manifest.exists() {
            return Ok(None);
        }
        let mut c = crate::cargo();
        c.args(["metadata", "--format-version", "1", "--no-deps", "--manifest-path"]).arg(manifest);
        let out = c.output().map_err(|e| format!("cargo metadata: {e}"))?;
        if !out.status.success() {
            return Err(format!("cargo metadata --manifest-path {}: {}", manifest.display(), String::from_utf8_lossy(&out.stderr).trim()));
        }
        serde_json::from_slice(&out.stdout).map(Some).map_err(|e| format!("cargo metadata --manifest-path {}: {e}", manifest.display()))
    })?;
    // As `cargo fmt` finds it: `RUSTFMT`, else the toolchain's `rustfmt`.
    let program = std::env::var_os("RUSTFMT").filter(|p| !p.is_empty()).unwrap_or_else(|| "rustfmt".into());
    if check {
        // Checking only reads, so split giant crate roots into leaf files (batched across cores)
        // plus branch files (checked individually on stdin) so no single crate dominates wall time.
        let side_by_side = crate::parallel::threads().min(RUNS_MAX);
        let mut dir_cache: HashMap<PathBuf, u64> = HashMap::new();
        let all_roots: Vec<(&str, &PathBuf, u64)> = roots
            .iter()
            .flat_map(|(edition, ed_roots)| ed_roots.iter().map(move |r| (edition.as_str(), r)))
            .map(|(ed, r)| (ed, r, tree_bytes_cached(r, &mut dir_cache)))
            .collect();
        // Split oversized crate roots in parallel so `syn::parse_file` on branch files does not
        // serialize startup.
        let split_results = crate::parallel::map(&all_roots, |(_, r, bytes)| {
            if *bytes > SPLIT_BYTES {
                let mut local_cache = HashMap::new();
                split_large_root(r, SPLIT_BYTES, &mut local_cache)
            } else {
                None
            }
        })?;
        let mut batch_by_ed: BTreeMap<&str, Vec<PathBuf>> = BTreeMap::new();
        let mut branch_checks: Vec<(&str, PathBuf)> = Vec::new();
        let mut seen_paths = BTreeSet::new();
        for ((edition, r, _), split) in all_roots.into_iter().zip(split_results) {
            let batch_files = batch_by_ed.entry(edition).or_default();
            if let Some((leaves, branches)) = split {
                for leaf in leaves {
                    if seen_paths.insert(leaf.clone()) {
                        batch_files.push(leaf);
                    }
                }
                for br in branches {
                    if seen_paths.insert(br.clone()) {
                        branch_checks.push((edition, br));
                    }
                }
            } else if seen_paths.insert(r.clone()) {
                batch_files.push(r.clone());
            }
        }
        // Compute accurate per-file weights once (in parallel): a `main.rs` / leaf file without
        // out-of-line `mod` lines weighs only its own bytes, not the sibling `lib.rs`'s directory.
        let batch_files_by_ed: Vec<(&str, Vec<PathBuf>)> = batch_by_ed.into_iter().collect();
        let flat_files: Vec<&PathBuf> = batch_files_by_ed.iter().flat_map(|(_, f)| f.iter()).collect();
        let computed_weights = crate::parallel::map(&flat_files, |f| effective_tree_bytes(f))?;
        let weight_map: HashMap<&Path, u64> = flat_files.into_iter().zip(computed_weights).map(|(p, w)| (p.as_path(), w)).collect();
        let weight_of = |p: &Path| weight_map.get(p).copied().unwrap_or(0);
        let mut runs: Vec<(u64, &str, Vec<&PathBuf>)> = Vec::new();
        for (edition, files) in &batch_files_by_ed {
            runs.extend(balanced(files, ARGS_MAX, side_by_side, &weight_of).into_iter().map(|(weight, run)| (weight, *edition, run)));
        }
        // The heaviest runs start first, so the longest does not start last.
        runs.sort_by_key(|run| std::cmp::Reverse(run.0));
        let total_files: usize = batch_files_by_ed.iter().map(|(_, f)| f.len()).sum::<usize>() + branch_checks.len();
        eprintln!("$ rustfmt --check ({total_files} files in {} batch runs + {} branch files)", runs.len(), branch_checks.len());
        enum CheckJob<'a> {
            Batch { edition: &'a str, files: Vec<&'a PathBuf> },
            Branch { edition: &'a str, file: &'a PathBuf },
        }
        let mut jobs: Vec<(u64, CheckJob<'_>)> = Vec::with_capacity(runs.len() + branch_checks.len());
        for (weight, edition, files) in runs {
            jobs.push((weight, CheckJob::Batch { edition, files }));
        }
        for (edition, file) in &branch_checks {
            let size = std::fs::metadata(file).map_or(0, |m| m.len());
            jobs.push((size, CheckJob::Branch { edition, file }));
        }
        // Heaviest batch/branch jobs start first in one unified queue (no barrier between batches
        // and branch checks).
        jobs.sort_by_key(|(w, _)| std::cmp::Reverse(*w));
        enum JobOutcome {
            Batch(std::io::Result<std::process::Output>),
            Branch(Result<Option<String>, String>),
        }
        let mut failed = 0usize;
        let mut spawn_error = None;
        for outcome in crate::parallel::map(&jobs, |(_, job)| match job {
            CheckJob::Batch { edition, files } => {
                let mut c = Command::new(&program);
                c.current_dir(root).args(["--edition", edition, "--check"]).args(files);
                JobOutcome::Batch(c.output())
            }
            CheckJob::Branch { edition, file } => JobOutcome::Branch(check_branch_stdin(&program, root, edition, file)),
        })? {
            match outcome {
                JobOutcome::Batch(Ok(out)) => {
                    print!("{}", String::from_utf8_lossy(&out.stdout));
                    eprint!("{}", String::from_utf8_lossy(&out.stderr));
                    failed += usize::from(!out.status.success());
                }
                JobOutcome::Batch(Err(e)) => spawn_error = spawn_error.or(Some(format!("rustfmt --check: failed to spawn: {e}"))),
                JobOutcome::Branch(Ok(Some(msg))) => {
                    print!("{msg}");
                    failed += 1;
                }
                JobOutcome::Branch(Ok(None)) => {}
                JobOutcome::Branch(Err(e)) => spawn_error = spawn_error.or(Some(e)),
            }
        }
        if let Some(e) = spawn_error {
            return Err(e);
        }
        return if failed == 0 {
            Ok(())
        } else {
            Err(format!("rustfmt --check: {failed} run(s) found files that are not formatted (`cargo xtask fmt` formats them)"))
        };
    }

    let files: Vec<(&str, Vec<PathBuf>)> = roots.iter().map(|(edition, files)| (edition.as_str(), files.iter().cloned().collect())).collect();
    // Writing goes one run at a time, since a file two roots reach (one `mod common;` of several
    // tests) would otherwise be written by two processes at once.
    let mut runs: Vec<(&str, Vec<&PathBuf>)> = Vec::new();
    for (edition, files) in &files {
        runs.extend(batches(files, ARGS_MAX).into_iter().map(|run| (*edition, run.iter().collect())));
    }
    eprintln!("$ rustfmt ({} files in {} runs)", files.iter().map(|(_, f)| f.len()).sum::<usize>(), runs.len());
    let mut failed = 0;
    for (edition, run) in &runs {
        let mut c = Command::new(&program);
        c.current_dir(root).args(["--edition", edition]).args(run);
        let status = c.status().map_err(|e| format!("rustfmt: failed to spawn: {e}"))?;
        failed += usize::from(!status.success());
    }
    if failed == 0 { Ok(()) } else { Err(format!("rustfmt: {failed} of {} runs failed", runs.len())) }
}

/// The root files `cargo fmt --all` formats from `manifest`: every target of every package its
/// workspace has, and the same for each dependency given by `path`, however deep. `metadata` is
/// `cargo metadata --no-deps` for a manifest, or `None` where there is no such file (a path
/// dependency that is not checked out). A registry or git dependency has no `path` and is left
/// alone, as is a `[patch]` (the vendored crates): its dependents name it without one.
fn roots(manifest: &Path, metadata: &mut dyn FnMut(&Path) -> Result<Option<serde_json::Value>, String>) -> Result<Roots, String> {
    let mut roots = Roots::new();
    let mut taken = BTreeSet::new();
    let mut todo = vec![manifest.to_path_buf()];
    while let Some(manifest) = todo.pop() {
        if taken.contains(&manifest) {
            continue;
        }
        let Some(meta) = metadata(&manifest)? else { continue };
        let odd = |what: &str| format!("cargo metadata for {}: no {what}", manifest.display());
        for package in meta["packages"].as_array().ok_or_else(|| odd("packages"))? {
            let own = PathBuf::from(package["manifest_path"].as_str().ok_or_else(|| odd("manifest_path"))?);
            if !taken.insert(own) {
                continue;
            }
            for target in package["targets"].as_array().ok_or_else(|| odd("targets"))? {
                let edition = target["edition"].as_str().ok_or_else(|| odd("target edition"))?;
                let file = target["src_path"].as_str().ok_or_else(|| odd("target src_path"))?;
                roots.entry(edition.to_string()).or_default().insert(PathBuf::from(file));
            }
            for dependency in package["dependencies"].as_array().ok_or_else(|| odd("dependencies"))? {
                if let Some(dir) = dependency["path"].as_str() {
                    todo.push(Path::new(dir).join("Cargo.toml"));
                }
            }
        }
    }
    Ok(roots)
}

/// `files` in order, cut into runs whose arguments stay within `max` characters. A file longer
/// than `max` is a run of its own, so none is dropped.
fn batches(files: &[PathBuf], max: usize) -> Vec<&[PathBuf]> {
    let mut out = Vec::new();
    let (mut start, mut used) = (0, 0);
    for (i, file) in files.iter().enumerate() {
        let cost = argument_chars(file);
        if i > start && used + cost > max {
            out.push(&files[start..i]);
            (start, used) = (i, 0);
        }
        used += cost;
    }
    if start < files.len() {
        out.push(&files[start..]);
    }
    out
}

/// `files` packed into `count` runs, or more, to be run side by side, each with its weight: the
/// heaviest file first, each into the lightest run that still has room under `max` characters, so
/// the runs end at about the same time and none overflows a Windows command line. A file longer
/// than `max` gets a run of its own.
fn balanced<'a>(files: &'a [PathBuf], max: usize, count: usize, weight: &dyn Fn(&Path) -> u64) -> Vec<(u64, Vec<&'a PathBuf>)> {
    let mut order: Vec<(u64, &PathBuf)> = files.iter().map(|file| (weight(file), file)).collect();
    order.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(b.1)));
    // Each run's weight, characters and files.
    let mut runs: Vec<(u64, usize, Vec<&PathBuf>)> = (0..count.max(1)).map(|_| (0, 0, Vec::new())).collect();
    for (w, file) in order {
        let cost = argument_chars(file);
        match runs.iter_mut().filter(|(_, used, run)| run.is_empty() || used + cost <= max).min_by_key(|(load, _, _)| *load) {
            Some((load, used, run)) => {
                *load += w;
                *used += cost;
                run.push(file);
            }
            None => runs.push((w, cost, vec![file])),
        }
    }
    runs.into_iter().filter(|(_, _, run)| !run.is_empty()).map(|(load, _, run)| (load, run)).collect()
}

/// Cached recursive `.rs` byte total under `dir`.
fn dir_bytes_cached(dir: &Path, cache: &mut HashMap<PathBuf, u64>) -> u64 {
    if let Some(&cached) = cache.get(dir) {
        return cached;
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    let total: u64 = entries
        .filter_map(Result::ok)
        .map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() && entry.file_name() != "target" => dir_bytes_cached(&entry.path(), cache),
            Ok(kind) if kind.is_file() && entry.path().extension().is_some_and(|e| e == "rs") => entry.metadata().map_or(0, |m| m.len()),
            _ => 0,
        })
        .sum();
    cache.insert(dir.to_path_buf(), total);
    total
}

/// About how much rustfmt reads from a root: the file, and the .rs files under the directory its
/// `mod` lines reach (beside a lib.rs, main.rs or mod.rs; in `name/` beside `name.rs`).
fn tree_bytes_cached(file: &Path, cache: &mut HashMap<PathBuf, u64>) -> u64 {
    let own = std::fs::metadata(file).map_or(0, |m| m.len());
    let below = match file.file_name().and_then(|n| n.to_str()) {
        Some("lib.rs" | "main.rs" | "mod.rs") => file.parent().map_or(0, |d| dir_bytes_cached(d, cache)),
        _ => {
            let dir = file.with_extension("");
            if dir.is_dir() { dir_bytes_cached(&dir, cache) } else { 0 }
        }
    };
    own + below
}

/// Accurate weight for `balanced`: a file without out-of-line `mod` declarations (such as a binary
/// `main.rs` sitting beside a large `lib.rs` module tree) only formats its own bytes.
fn effective_tree_bytes(file: &Path) -> u64 {
    let own = std::fs::metadata(file).map_or(0, |m| m.len());
    let may_recurse = match file.file_name().and_then(|n| n.to_str()) {
        Some("lib.rs" | "main.rs" | "mod.rs") => true,
        _ => file.with_extension("").is_dir(),
    };
    if !may_recurse {
        return own;
    }
    let has_mods = std::fs::read_to_string(file).ok().is_some_and(|s| crate::mesh_decisions::may_have_out_of_line_mod(&s));
    if !has_mods {
        return own;
    }
    let mut cache = HashMap::new();
    tree_bytes_cached(file, &mut cache)
}

/// What `file` takes of a Windows command line: its UTF-16 units, the quotes it gets when it
/// has a space, and the space after it.
fn argument_chars(file: &Path) -> usize {
    file.to_string_lossy().encode_utf16().count() + 3
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn package(dir: &str, targets: &[(&str, &str)], path_dependencies: &[&str]) -> serde_json::Value {
        let targets: Vec<_> = targets.iter().map(|(file, edition)| json!({ "src_path": format!("{dir}/{file}"), "edition": edition })).collect();
        let mut dependencies = vec![json!({ "name": "serde", "path": null })];
        dependencies.extend(path_dependencies.iter().map(|d| json!({ "name": "local", "path": d })));
        json!({ "manifest_path": format!("{dir}/Cargo.toml"), "targets": targets, "dependencies": dependencies })
    }

    /// A workspace `/ws` (`app`, `lib`) whose `app` uses `/core/a` by path; `/core` is a second
    /// workspace (`a`, `b`, `b` is not used from `/ws`) and `a` points back at `/ws/lib`.
    fn two_workspaces(manifest: &Path) -> Option<serde_json::Value> {
        let ws = json!({ "packages": [
            package("/ws/app", &[("src/main.rs", "2024"), ("build.rs", "2024")], &["/core/a", "/gone"]),
            package("/ws/lib", &[("src/lib.rs", "2024")], &[]),
        ] });
        let core = json!({ "packages": [
            package("/core/a", &[("src/lib.rs", "2021"), ("tests/one.rs", "2021")], &["/ws/lib"]),
            package("/core/b", &[("src/lib.rs", "2021")], &["/core/a"]),
        ] });
        match manifest.to_str()?.replace('\\', "/").as_str() {
            "/ws/Cargo.toml" | "/ws/app/Cargo.toml" | "/ws/lib/Cargo.toml" => Some(ws),
            "/core/Cargo.toml" | "/core/a/Cargo.toml" | "/core/b/Cargo.toml" => Some(core),
            _ => None,
        }
    }

    #[test]
    fn path_dependencies_are_followed_and_each_workspace_is_asked_once() {
        let mut asked = Vec::new();
        let roots = roots(Path::new("/ws/Cargo.toml"), &mut |m| {
            asked.push(m.to_string_lossy().replace('\\', "/"));
            Ok(two_workspaces(m))
        })
        .unwrap();
        let files = |edition: &str| roots[edition].iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>();
        assert_eq!(files("2024"), ["/ws/app/build.rs", "/ws/app/src/main.rs", "/ws/lib/src/lib.rs"]);
        // All of the dependency's workspace, as `cargo fmt --all` takes it.
        assert_eq!(files("2021"), ["/core/a/src/lib.rs", "/core/a/tests/one.rs", "/core/b/src/lib.rs"]);
        // The registry dependency is not asked about, the missing one is skipped, and the
        // dependencies that point back are packages already taken.
        assert_eq!(asked, ["/ws/Cargo.toml", "/gone/Cargo.toml", "/core/a/Cargo.toml"]);
    }

    #[test]
    fn metadata_without_its_fields_is_an_error_not_an_empty_check() {
        let err = roots(Path::new("/ws/Cargo.toml"), &mut |_| Ok(Some(json!({ "packages": [{ "manifest_path": "/ws/Cargo.toml" }] })))).unwrap_err();
        assert!(err.contains("no targets"), "{err}");
        assert!(roots(Path::new("/ws/Cargo.toml"), &mut |_| Err("cargo metadata: failed".into())).is_err());
    }

    /// The fault: this workspace's files as one command line are past what Windows starts.
    #[test]
    fn six_hundred_files_are_cut_into_runs_windows_can_start() {
        let files: Vec<PathBuf> = (0..600)
            .map(|i| PathBuf::from(format!(r"C:\Users\someone\solidcraft\solidcore\crates\solidcore\tests\issue_{i:04}_a_long_test_name.rs")))
            .collect();
        assert!(files.iter().map(|f| argument_chars(f)).sum::<usize>() > 32_767, "one run would fit; this no longer covers the fault");
        let runs = batches(&files, ARGS_MAX);
        assert!(runs.len() > 1);
        for run in &runs {
            assert!(run.iter().map(|f| argument_chars(f)).sum::<usize>() <= ARGS_MAX);
        }
        assert_eq!(runs.concat(), files, "every file once, in order");
        // Side by side too: every file once, and no run past the limit.
        let side_by_side = balanced(&files, ARGS_MAX, 2, &|_| 1);
        assert!(side_by_side.iter().all(|(_, run)| run.iter().map(|f| argument_chars(f)).sum::<usize>() <= ARGS_MAX));
        let mut packed: Vec<&PathBuf> = side_by_side.iter().flat_map(|(_, run)| run.iter().copied()).collect();
        packed.sort();
        assert_eq!(packed, files.iter().collect::<Vec<_>>());
    }

    #[test]
    fn side_by_side_runs_balance_the_trees_and_keep_a_file_longer_than_the_limit() {
        let files: Vec<PathBuf> = (0..40).map(|i| PathBuf::from(format!("/ws/f{i:02}.rs"))).collect();
        // f00 reaches as much code as the other 39 together.
        let weight = |file: &Path| if file.ends_with("f00.rs") { 39 } else { 1 };
        let runs = balanced(&files, ARGS_MAX, 4, &weight);
        assert_eq!(runs.len(), 4);
        assert!(runs.iter().any(|(load, run)| *load == 39 && run.as_slice() == [&files[0]]), "the heavy root runs alone: {runs:?}");
        let light: Vec<u64> = runs.iter().filter(|(load, _)| *load != 39).map(|(load, _)| *load).collect();
        assert_eq!(light, [13, 13, 13]);
        assert_eq!(runs.iter().map(|(_, run)| run.len()).sum::<usize>(), 40);
        let long = [PathBuf::from("x".repeat(ARGS_MAX + 1)), PathBuf::from("short.rs")];
        let runs = balanced(&long, ARGS_MAX, 1, &|_| 1);
        assert_eq!(runs.iter().map(|(_, run)| run.len()).collect::<Vec<_>>(), [1, 1], "the long file is alone: {runs:?}");
    }

    #[test]
    fn split_large_root_separates_leaves_branches_and_respects_rustfmt_skip() {
        let dir = std::env::temp_dir().join(format!("solidcraft-xtask-rustfmt-split-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src/sub")).unwrap();
        std::fs::write(
            dir.join("src/lib.rs"),
            "#[cfg_attr(target_arch = \"wasm32\", path = \"a_wasm.rs\")]\nmod a;\nmod sub;\n#[rustfmt::skip]\nmod skipped;\n#[cfg(test)]\nmod t;\n",
        )
        .unwrap();
        std::fs::write(dir.join("src/a.rs"), "pub fn a() {}\n").unwrap();
        std::fs::write(dir.join("src/a_wasm.rs"), "pub fn a() {}\n").unwrap();
        std::fs::write(dir.join("src/sub/mod.rs"), "mod leaf;\n").unwrap();
        std::fs::write(dir.join("src/sub/leaf.rs"), "pub fn leaf() {}\n").unwrap();
        std::fs::write(dir.join("src/skipped.rs"), "pub fn   ugly( ) {}\n").unwrap();
        std::fs::write(dir.join("src/t.rs"), "#[test] fn ok() {}\n").unwrap();
        let names = |v: &[PathBuf]| -> Vec<String> {
            let mut n: Vec<_> = v.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
            n.sort();
            n
        };
        // Full split (`split_bytes = 0`): splits `sub/mod.rs` too, and keeps `cfg_attr(..., path = "a_wasm.rs")`.
        let mut cache = HashMap::new();
        let (leaves, branches) = split_large_root(&dir.join("src/lib.rs"), 0, &mut cache).unwrap();
        assert_eq!(names(&branches), ["lib.rs", "mod.rs"]);
        assert_eq!(names(&leaves), ["a.rs", "a_wasm.rs", "leaf.rs", "t.rs"]);
        // Threshold split: keeps `sub/mod.rs` whole as a subtree leaf rather than spawning stdin checks.
        let (subtrees, branches) = split_large_root(&dir.join("src/lib.rs"), 10_000, &mut cache).unwrap();
        assert_eq!(names(&branches), ["lib.rs"]);
        assert_eq!(names(&subtrees), ["a.rs", "a_wasm.rs", "mod.rs", "t.rs"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pure_crlf_detection_handles_crlf_lf_and_mixed() {
        assert!(is_pure_crlf(b"a\r\nb\r\n"));
        assert!(!is_pure_crlf(b"a\nb\n"));
        assert!(!is_pure_crlf(b"a\r\nb\n"));
        assert!(!is_pure_crlf(b"a\rb\r\n"));
        assert!(!is_pure_crlf(b"no newlines"));
    }

    #[test]
    fn batches_cut_at_the_limit_and_keep_a_file_longer_than_it() {
        let files: Vec<PathBuf> = ["aa", "bb", "a_long_one", "cc"].iter().map(PathBuf::from).collect();
        // Each short file costs 5 (2 + quotes and a space).
        assert_eq!(batches(&files, 10), [&files[..2], &files[2..3], &files[3..]]);
        assert_eq!(batches(&files, 1), [&files[..1], &files[1..2], &files[2..3], &files[3..]]);
        assert_eq!(batches(&files, 1000), [&files[..]]);
        assert!(batches(&[], 10).is_empty());
    }
}
