//! `cargo xtask raw-files`: engine code reaches the disk through `solidcraft_io::vfs`, which holds
//! the rules on where a command may read and write and refuses network paths. It fails when a
//! non-test file of `crates/engine/src` calls the disk directly ([`raw_calls`]) and [`LIST`] does
//! not name it, and when a listed file no longer does.
//!
//! [`LIST`] lines are `<file> <what the file reaches directly>`: the app's own folders, installed
//! programs, or a check on a path that came through `vfs`. The list is by file, so a new direct
//! call in a listed file passes; it is by name, so a `std::fs` item under another name is reported
//! where it is renamed. `Path::exists`, `is_file`, `is_dir` and `metadata` are not looked for.

use std::collections::BTreeMap;
use std::path::Path;

use proc_macro2::{TokenStream, TokenTree};
use syn::visit::{self, Visit};

use crate::mesh_decisions::{module_files, relative, strip_cfg_test_mods, test_only};

pub const LIST: &str = "xtask/raw-files.txt";
const ENGINE: &str = "crates/engine/src/lib.rs";

/// The `std::fs` types whose functions open or make files.
const TYPES: [&str; 3] = ["File", "OpenOptions", "DirBuilder"];
/// `Path` methods that read a folder or follow links on disk, and are named like nothing else.
const METHODS: [&str; 4] = ["canonicalize", "read_dir", "read_link", "symlink_metadata"];

/// Whether `path` calls the disk: a function of an `fs` module (`std::fs::read`,
/// `std::os::unix::fs::symlink`) or of one of [`TYPES`] (`File::open`), or one of [`METHODS`]
/// named by its type (`Path::canonicalize`). A type alone (`std::fs::Metadata`) does not.
fn is_raw(path: &[String]) -> bool {
    path.windows(2).any(|w| match w[0].as_str() {
        "Path" | "PathBuf" => METHODS.contains(&w[1].as_str()),
        from => (from == "fs" || TYPES.contains(&from)) && w[1] != "self" && w[1].starts_with(|c: char| c.is_lowercase()),
    })
}

#[derive(Default)]
struct RawCalls(Vec<(usize, String)>);

impl RawCalls {
    fn path(&mut self, line: usize, path: &[String]) {
        if is_raw(path) {
            self.0.push((line, path.join("::")));
        }
    }

    /// The names a `use` brings in: a function of `fs`, all of it, or an item under another name.
    fn use_tree(&mut self, at: &mut Vec<String>, tree: &syn::UseTree) {
        let in_fs = at.last().is_some_and(|l| l == "fs");
        match tree {
            syn::UseTree::Path(p) => {
                at.push(p.ident.to_string());
                self.use_tree(at, &p.tree);
                at.pop();
            }
            syn::UseTree::Group(g) => g.items.iter().for_each(|t| self.use_tree(at, t)),
            syn::UseTree::Name(n) => {
                at.push(n.ident.to_string());
                self.path(n.ident.span().start().line, at);
                at.pop();
            }
            syn::UseTree::Rename(r) => {
                let std_fs = at.last().is_some_and(|l| l == "std") && r.ident == "fs";
                if std_fs || (in_fs && r.rename != "_") {
                    self.0.push((r.ident.span().start().line, format!("{}::{} as {}", at.join("::"), r.ident, r.rename)));
                }
            }
            syn::UseTree::Glob(g) => {
                if in_fs {
                    self.0.push((g.star_token.spans[0].start().line, format!("{}::*", at.join("::"))));
                }
            }
        }
    }

    /// Macro arguments are tokens, not paths: `matches!(std::fs::metadata(p), ..)`.
    fn tokens(&mut self, tokens: TokenStream) {
        let mut path: Vec<String> = Vec::new();
        let (mut line, mut colons, mut dot) = (0, 0, false);
        for t in tokens {
            match t {
                TokenTree::Ident(i) => {
                    if colons != 2 {
                        self.path(line, &path);
                        path.clear();
                        line = i.span().start().line;
                    }
                    if dot && METHODS.contains(&i.to_string().as_str()) {
                        self.0.push((i.span().start().line, format!(".{i}()")));
                    }
                    path.push(i.to_string());
                    (colons, dot) = (0, false);
                }
                TokenTree::Punct(p) => {
                    colons = if p.as_char() == ':' { colons + 1 } else { 0 };
                    dot = p.as_char() == '.';
                }
                TokenTree::Group(g) => {
                    self.tokens(g.stream());
                    (colons, dot) = (0, false);
                }
                TokenTree::Literal(_) => (colons, dot) = (0, false),
            }
        }
        self.path(line, &path);
    }
}

impl<'ast> Visit<'ast> for RawCalls {
    fn visit_item_mod(&mut self, i: &'ast syn::ItemMod) {
        if !test_only(&i.attrs) {
            visit::visit_item_mod(self, i);
        }
    }
    fn visit_item_impl(&mut self, i: &'ast syn::ItemImpl) {
        if !test_only(&i.attrs) {
            visit::visit_item_impl(self, i);
        }
    }
    fn visit_item_fn(&mut self, i: &'ast syn::ItemFn) {
        if !test_only(&i.attrs) {
            visit::visit_item_fn(self, i);
        }
    }
    fn visit_impl_item_fn(&mut self, i: &'ast syn::ImplItemFn) {
        if !test_only(&i.attrs) {
            visit::visit_impl_item_fn(self, i);
        }
    }
    fn visit_item_use(&mut self, i: &'ast syn::ItemUse) {
        if !test_only(&i.attrs) {
            self.use_tree(&mut Vec::new(), &i.tree);
        }
    }
    fn visit_path(&mut self, p: &'ast syn::Path) {
        let names: Vec<String> = p.segments.iter().map(|s| s.ident.to_string()).collect();
        self.path(p.segments.first().map_or(0, |s| s.ident.span().start().line), &names);
        visit::visit_path(self, p);
    }
    fn visit_expr_method_call(&mut self, m: &'ast syn::ExprMethodCall) {
        if m.args.is_empty() && METHODS.contains(&m.method.to_string().as_str()) {
            self.0.push((m.method.span().start().line, format!(".{}()", m.method)));
        }
        visit::visit_expr_method_call(self, m);
    }
    fn visit_macro(&mut self, m: &'ast syn::Macro) {
        self.tokens(m.tokens.clone());
    }
}

/// Fast lossless pre-filter for `raw_calls`: matches standalone `fs`, `File`, `OpenOptions`,
/// `DirBuilder`, or any of `METHODS` as identifier tokens.
fn may_have_raw_call(source: &str) -> bool {
    let bytes = source.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            if matches!(
                &bytes[start..i],
                b"fs" | b"File" | b"OpenOptions" | b"DirBuilder" | b"canonicalize" | b"read_dir" | b"read_link" | b"symlink_metadata"
            ) {
                return true;
            }
        } else {
            i += 1;
        }
    }
    false
}

/// The direct disk calls of `source` outside test code, each with its line, in line order.
fn raw_calls(source: &str) -> Result<Vec<(usize, String)>, String> {
    if !may_have_raw_call(source) {
        return Ok(Vec::new());
    }
    let stripped = strip_cfg_test_mods(source);
    if !may_have_raw_call(&stripped) {
        return Ok(Vec::new());
    }
    let ast = crate::mesh_decisions::parse_stripped_or_full(&stripped, source).map_err(|e| format!("cannot parse Rust source: {e}"))?;
    let mut calls = RawCalls::default();
    calls.visit_file(&ast);
    calls.0.sort();
    Ok(calls.0)
}

/// Every non-test engine file with direct disk calls, and those calls.
fn found(root: &Path) -> Result<BTreeMap<String, Vec<(usize, String)>>, String> {
    let mut files = Vec::new();
    module_files(&root.join(ENGINE), true, &mut files)?;
    let scanned = crate::parallel::map(&files, |path| {
        let rel = relative(root, path);
        let source = std::fs::read_to_string(path).map_err(|e| format!("{rel}: {e}"))?;
        let calls = raw_calls(&source).map_err(|e| format!("{rel}: {e}"))?;
        Ok::<_, String>((rel, calls))
    })?;
    let mut out = BTreeMap::new();
    for item in scanned {
        let (rel, calls) = item?;
        if !calls.is_empty() {
            out.insert(rel, calls);
        }
    }
    Ok(out)
}

/// The gate: every file in `found` is in `list`, and every line of `list` is still such a file.
fn grade(list: &str, found: &BTreeMap<String, Vec<(usize, String)>>) -> Result<String, String> {
    let listed: BTreeMap<&str, &str> = crate::kernel_cases::known_failing(list).map_err(|e| format!("{LIST}: {e}"))?.into_iter().collect();
    let mut errors = Vec::new();
    for (file, calls) in found.iter().filter(|(f, _)| !listed.contains_key(f.as_str())) {
        for (line, call) in calls {
            errors.push(format!(
                "{file}:{line}: `{call}` reaches the disk directly: use solidcraft_io::vfs (`read`, `write`, `files_in`), which checks where a command may read and write"
            ));
        }
        errors.push(format!(
            "{file}: if it reaches only the app's own files, or looks at a path vfs has already allowed, add it to {LIST} with what it reaches"
        ));
    }
    for file in listed.keys().filter(|f| !found.contains_key(**f)) {
        errors.push(format!("{LIST}: `{file}` has no direct disk call any more; remove its line"));
    }
    if errors.is_empty() {
        Ok(format!("raw-files: {} listed engine files reach the disk directly; no new ones", listed.len()))
    } else {
        Err(errors.join("\n  "))
    }
}

/// `cargo xtask raw-files [--print]`: `--print` lists today's calls instead, `<file>:<line> <call>`.
pub fn run(root: &Path, args: &[&str]) -> Result<(), String> {
    let found = found(root)?;
    match args {
        [] => {
            let list = std::fs::read_to_string(root.join(LIST)).map_err(|e| format!("{LIST}: {e}"))?;
            println!("{}", grade(&list, &found)?);
        }
        ["--print"] => {
            for (file, calls) in &found {
                calls.iter().for_each(|(line, call)| println!("{file}:{line} {call}"));
            }
        }
        _ => return Err("usage: cargo xtask raw-files [--print]".into()),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn calls(source: &str) -> Vec<String> {
        raw_calls(source).unwrap().into_iter().map(|(_, c)| c).collect()
    }

    /// A new command file that reads a path directly fails, by line; through `vfs` it passes; the
    /// listed file passes; a listed file without such a call must leave the list.
    #[test]
    fn a_new_direct_call_fails_until_it_goes_through_vfs() {
        let list = "# files\ncrates/engine/src/recovery.rs the app's own recovery folder\n";
        let grade_new = |source: &str| {
            let mut found = BTreeMap::from([("crates/engine/src/recovery.rs".to_owned(), vec![(3, "fs::read".to_owned())])]);
            let new = raw_calls(source).unwrap();
            if !new.is_empty() {
                found.insert("crates/engine/src/cmd/tool_file.rs".to_owned(), new);
            }
            grade(list, &found)
        };
        let e = grade_new("fn load(p: &str) {\n    let text = std::fs::read_to_string(p);\n}").unwrap_err();
        assert!(e.contains("crates/engine/src/cmd/tool_file.rs:2: `std::fs::read_to_string`") && e.contains("solidcraft_io::vfs"), "{e}");
        assert!(!e.contains("recovery.rs"), "{e}");
        grade_new("fn load(p: &str) { let bytes = solidcraft_io::vfs::read(p, MAX); }").unwrap();
        let e = grade(list, &BTreeMap::new()).unwrap_err();
        assert!(e.contains("recovery.rs") && e.contains("remove its line"), "{e}");
    }

    #[test]
    fn direct_calls_are_found_however_they_are_written() {
        for (source, call) in [
            ("fn f() { std::fs::write(p, b); }", "std::fs::write"),
            ("use std::fs; fn f() { fs::copy(a, b); }", "fs::copy"),
            ("use std::fs::File; fn f() { p.and_then(File::open); }", "File::open"),
            ("fn f() { std::fs::OpenOptions::new().append(true); }", "std::fs::OpenOptions::new"),
            ("fn f() { std::os::unix::fs::symlink(a, b); }", "std::os::unix::fs::symlink"),
            ("use std::fs::{self, read as get};", "std::fs::read as get"),
            ("use std::fs as disk;", "std::fs as disk"),
            ("use std::fs::*;", "std::fs::*"),
            ("fn f() { matches!(std::fs::metadata(p), Err(_)); }", "std::fs::metadata"),
            ("fn f() { assert!(ok && { p.read_link().is_ok() }); }", ".read_link()"),
            ("fn f(dir: &Path) { dir.read_dir(); }", ".read_dir()"),
            ("fn f() { p.map(Path::canonicalize); }", "Path::canonicalize"),
            ("fn f() { std::path::PathBuf::read_link(&p); }", "std::path::PathBuf::read_link"),
        ] {
            assert_eq!(calls(source), [call], "{source}");
        }
    }

    #[test]
    fn types_vfs_and_tests_are_no_direct_calls() {
        for source in [
            "use std::fs::{self, File, Metadata}; fn f(m: &fs::Metadata, f: File) {}",
            "use std::os::unix::fs::PermissionsExt;",
            "use solidcraft_io::vfs; fn f() { vfs::read(p, 9); vfs::canonicalize(p); }",
            "fn f() { Path::new(p); PathBuf::from(p); p.map(Path::to_path_buf); }",
            "fn f() { println!(\"std::fs::read\"); } // std::fs::read(p)",
            "#[cfg(test)] mod tests { fn f() { std::fs::read(p); } }",
            "#[test] fn f() { std::fs::read(p); }",
            "impl A { #[cfg(test)] fn f() { std::fs::read(p); } }",
        ] {
            assert_eq!(calls(source), [""; 0], "{source}");
        }
    }

    #[test]
    fn every_engine_file_with_direct_calls_is_listed() {
        run(Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap(), &[]).unwrap();
    }
}
