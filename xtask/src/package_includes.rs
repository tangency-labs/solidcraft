//! Package boundaries for compile-time source and data inclusion.
use std::path::{Component, Path, PathBuf};

use syn::visit::Visit;

fn normal(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        if part == Component::ParentDir {
            out.pop();
        } else if part != Component::CurDir {
            out.push(part);
        }
    }
    out
}

fn test_only(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|a| a.path().is_ident("test") || (a.path().is_ident("cfg") && a.parse_args::<syn::Path>().is_ok_and(|p| p.is_ident("test"))))
}

// Resolve the two supported build-time roots. OUT_DIR contains generated Rust; its
// generator's literal inputs are checked by scanning build.rs as well.
fn operand(expr: &syn::Expr, package: &Path) -> Result<Option<PathBuf>, String> {
    match expr {
        syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(s), .. }) => Ok(Some(PathBuf::from(s.value()))),
        syn::Expr::Macro(m) if m.mac.path.is_ident("env") => {
            let name = syn::parse2::<syn::LitStr>(m.mac.tokens.clone()).map_err(|e| e.to_string())?;
            match name.value().as_str() {
                "CARGO_MANIFEST_DIR" => Ok(Some(package.to_owned())),
                "OUT_DIR" => Ok(None),
                other => Err(format!("unsupported include root {other}")),
            }
        }
        syn::Expr::Macro(m) if m.mac.path.is_ident("concat") => {
            use syn::parse::Parser;
            let args =
                syn::punctuated::Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated.parse2(m.mac.tokens.clone()).map_err(|e| e.to_string())?;
            let mut text = String::new();
            for arg in args {
                let Some(part) = operand(&arg, package)? else { return Ok(None) };
                text.push_str(&part.to_string_lossy());
            }
            Ok(Some(PathBuf::from(text)))
        }
        _ => Err("unresolved include operand".into()),
    }
}

/// A `macro_rules!` body names its arguments as `$name`, which is not an expression. Each one becomes a
/// placeholder string, so the include's root (`OUT_DIR`, `CARGO_MANIFEST_DIR` or a relative path) is still
/// checked: `concat!(env!("OUT_DIR"), "/locales/", $locale, ".json")` passes, a relative path that leaves
/// the package still fails.
fn without_metavariables(tokens: proc_macro2::TokenStream) -> proc_macro2::TokenStream {
    use proc_macro2::{Group, Literal, TokenTree};
    let mut out = Vec::new();
    let mut iter = tokens.into_iter().peekable();
    while let Some(token) = iter.next() {
        match token {
            TokenTree::Punct(p) if p.as_char() == '$' && matches!(iter.peek(), Some(TokenTree::Ident(_))) => {
                iter.next();
                out.push(TokenTree::Literal(Literal::string("macro-argument")));
            }
            TokenTree::Group(g) => {
                let mut inner = Group::new(g.delimiter(), without_metavariables(g.stream()));
                inner.set_span(g.span());
                out.push(TokenTree::Group(inner));
            }
            other => out.push(other),
        }
    }
    out.into_iter().collect()
}

struct Scanner<'a> {
    package: &'a Path,
    file: &'a Path,
    module_dir: PathBuf,
    inline_root: PathBuf,
    errors: Vec<String>,
}
impl Scanner<'_> {
    fn check(&mut self, expr: &syn::Expr, line: usize, base: &Path) {
        let result = operand(expr, self.package).and_then(|path| {
            if let Some(path) = path {
                let resolved = normal(&base.join(path));
                let resolved = resolved.canonicalize().unwrap_or(resolved);
                if !resolved.starts_with(self.package) {
                    return Err(format!("include resolves outside package: {}", resolved.display()));
                }
            }
            Ok(())
        });
        if let Err(error) = result {
            self.errors.push(format!("{}:{line}: {error}", self.file.display()));
        }
    }
    fn tokens(&mut self, tokens: proc_macro2::TokenStream) {
        use proc_macro2::TokenTree;
        let tokens: Vec<_> = tokens.into_iter().collect();
        for (i, token) in tokens.iter().enumerate() {
            if let TokenTree::Ident(name) = token
                && (name == "include_str" || name == "include_bytes" || name == "include")
                && matches!(tokens.get(i + 1), Some(TokenTree::Punct(p)) if p.as_char() == '!')
                && let Some(TokenTree::Group(group)) = tokens.get(i + 2)
            {
                match syn::parse2::<syn::Expr>(without_metavariables(group.stream())) {
                    Ok(expr) => self.check(&expr, name.span().start().line, self.file.parent().unwrap_or(self.package)),
                    Err(e) => self.errors.push(format!("{}:{}: {e}", self.file.display(), name.span().start().line)),
                }
            }
            if let TokenTree::Group(group) = token {
                self.tokens(group.stream());
            }
        }
    }
}
impl<'ast> Visit<'ast> for Scanner<'_> {
    fn visit_item_mod(&mut self, item: &'ast syn::ItemMod) {
        if !test_only(&item.attrs) {
            let old_dir = self.module_dir.clone();
            let old_root = self.inline_root.clone();
            if item.content.is_some() {
                // Inline modules add their name (and a non-mod.rs file's stem).
                self.module_dir = self.inline_root.join(item.ident.to_string());
                self.inline_root = self.module_dir.clone();
            }
            syn::visit::visit_item_mod(self, item);
            self.module_dir = old_dir;
            self.inline_root = old_root;
        }
    }
    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        if !test_only(&item.attrs) {
            syn::visit::visit_item_fn(self, item);
        }
    }
    fn visit_attribute(&mut self, attr: &'ast syn::Attribute) {
        if attr.path().is_ident("path")
            && let syn::Meta::NameValue(value) = &attr.meta
        {
            use syn::spanned::Spanned;
            self.check(&value.value, attr.span().start().line, &self.module_dir.clone());
        }
    }
    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        if mac.path.is_ident("include_str") || mac.path.is_ident("include_bytes") || mac.path.is_ident("include") {
            use syn::spanned::Spanned;
            match syn::parse2::<syn::Expr>(mac.tokens.clone()) {
                Ok(expr) => self.check(&expr, mac.span().start().line, self.file.parent().unwrap_or(self.package)),
                Err(e) => self.errors.push(e.to_string()),
            }
        } else {
            self.tokens(mac.tokens.clone());
        }
    }
}

/// Lossless pre-filter: `Scanner` only reports `include_str!`/`include_bytes!`/`include!` macros
/// and `#[path = ...]` / `#![path = ...]` attributes.
fn may_have_include_or_path_attr(source: &str) -> bool {
    if source.contains("include_str") || source.contains("include_bytes") || source.contains("include!") {
        return true;
    }
    let bytes = source.as_bytes();
    let mut i = 0;
    let mut prev_non_ws = 0u8;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let tok = &bytes[start..i];
            if tok == b"include" || (tok == b"path" && (prev_non_ws == b'[' || prev_non_ws == b'/')) {
                let mut j = i;
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if (tok == b"include" && bytes.get(j) == Some(&b'!')) || (tok == b"path" && bytes.get(j) == Some(&b'=')) {
                    return true;
                }
            }
            prev_non_ws = bytes[i - 1];
        } else {
            prev_non_ws = b;
            i += 1;
        }
    }
    false
}

pub(super) fn scan(package: &Path, file: &Path, source: &str) -> Result<Vec<String>, String> {
    if !may_have_include_or_path_attr(source) {
        return Ok(Vec::new());
    }
    let stripped = crate::mesh_decisions::strip_cfg_test_mods(source);
    if !may_have_include_or_path_attr(&stripped) {
        return Ok(Vec::new());
    }
    let syntax = crate::mesh_decisions::parse_stripped_or_full(&stripped, source).map_err(|e| format!("{}: {e}", file.display()))?;
    let module_dir = file.parent().unwrap_or(package).to_owned();
    let inline_root = match file.file_stem().and_then(|s| s.to_str()) {
        Some("lib" | "main" | "mod") | None => module_dir.clone(),
        Some(stem) => module_dir.join(stem),
    };
    let mut scanner = Scanner { package, file, module_dir, inline_root, errors: Vec::new() };
    scanner.visit_file(&syntax);
    Ok(scanner.errors)
}

fn collect_files(dir: &Path, package: Option<&Path>, files: &mut Vec<(PathBuf, PathBuf)>) -> Result<(), String> {
    let manifest = dir.join("Cargo.toml");
    let package = if manifest.exists() {
        let text = std::fs::read_to_string(&manifest).map_err(|e| e.to_string())?;
        let value: toml::Table = toml::from_str(&text).map_err(|e| format!("{}: {e}", manifest.display()))?;
        if let Some(info) = value.get("package") {
            if info.get("publish").and_then(toml::Value::as_bool) == Some(false) {
                return Ok(());
            }
            Some(dir)
        } else {
            package
        }
    } else {
        package
    };
    for entry in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if entry.file_type().map_err(|e| e.to_string())?.is_dir() {
            if !name.starts_with('.')
                && !["target", "vendor", "solidcore", "tests", "examples", "benches"].contains(&name.as_ref())
                && !name.starts_with("target-")
            {
                collect_files(&path, package, files)?;
            }
        } else if path.extension().is_some_and(|e| e == "rs")
            && name != "tests.rs"
            && !name.ends_with("_tests.rs")
            && let Some(package) = package
        {
            files.push((package.to_path_buf(), path));
        }
    }
    Ok(())
}

fn walk(dir: &Path, package: Option<&Path>, errors: &mut Vec<String>) -> Result<(), String> {
    let mut files = Vec::new();
    collect_files(dir, package, &mut files)?;
    let scanned = crate::parallel::map(&files, |(pkg, path)| {
        let source = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        scan(pkg, path, &source)
    })?;
    for errs in scanned {
        errors.extend(errs?);
    }
    Ok(())
}

pub fn run(root: &Path) -> Result<(), String> {
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let mut errors = Vec::new();
    walk(&root, None, &mut errors)?;
    errors.sort();
    if errors.is_empty() {
        println!("package-includes: all production includes stay inside their package");
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_includes_path_uses_module_directory_but_includes_use_source() {
        let package = Path::new("/package");
        for file in ["/package/src/lib.rs", "/package/src/mod.rs"] {
            let source = r#"mod assets { #[path="../../shared.rs"] mod shared; }"#;
            assert!(scan(package, Path::new(file), source).unwrap().is_empty());
        }
        assert!(scan(package, Path::new("/package/src/widget.rs"), r#"mod assets { #[path="../../../shared.rs"] mod shared; }"#).unwrap().is_empty());
        assert_eq!(
            scan(package, Path::new("/package/src/lib.rs"), r#"mod assets { const X: &str = include_str!("../../outside"); }"#).unwrap().len(),
            1
        );
        assert_eq!(scan(package, Path::new("/package/src/lib.rs"), r#"mod assets { #[path="../../../outside.rs"] mod shared; }"#).unwrap().len(), 1);
    }

    fn fixture(files: &[(&str, &str)]) -> Vec<String> {
        // A counter, not only the clock: tests run in parallel threads of one process, and two
        // fixtures made in the same clock tick shared a directory, so each saw the other's files.
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "package-includes-{}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("Cargo.toml"), "[package]\nname='fixture'\nversion='0.1.0'\n").unwrap();
        for (name, source) in files {
            let path = root.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, source).unwrap();
        }
        let mut errors = Vec::new();
        walk(&root, None, &mut errors).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        errors
    }

    #[test]
    fn package_includes_reads_macro_rules_bodies_with_metavariables() {
        let dir = std::env::temp_dir().join(format!("xtask-pkg-macro-{}", std::process::id()));
        let src = dir.join("src");
        std::fs::create_dir_all(&src).unwrap();
        let ok = "macro_rules! json { ($locale:literal) => { include_str!(concat!(env!(\"OUT_DIR\"), \"/locales/\", $locale, \".json\")) }; }\n";
        std::fs::write(src.join("lib.rs"), ok).unwrap();
        let mut scanner = Scanner { package: &dir, file: &src.join("lib.rs"), module_dir: src.clone(), inline_root: src.clone(), errors: Vec::new() };
        let file = syn::parse_file(ok).unwrap();
        syn::visit::visit_file(&mut scanner, &file);
        assert!(scanner.errors.is_empty(), "{:?}", scanner.errors);
        let outside = "macro_rules! leak { ($name:literal) => { include_str!(concat!(\"../../\", $name)) }; }\n";
        let mut scanner = Scanner { package: &dir, file: &src.join("lib.rs"), module_dir: src.clone(), inline_root: src.clone(), errors: Vec::new() };
        let file = syn::parse_file(outside).unwrap();
        syn::visit::visit_file(&mut scanner, &file);
        assert!(scanner.errors.iter().any(|e| e.contains("outside package")), "{:?}", scanner.errors);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn package_includes_scans_embedded_production_modules() {
        let errors = fixture(&[("embedded/assets/library.rs", r#"include!("../../../../outside.rs");"#)]);
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("library.rs"));
    }

    #[test]
    fn package_includes_latest_is_production_and_test_conventions_are_excluded() {
        let external = r#"include!("../../outside.rs");"#;
        let errors = fixture(&[
            ("src/latest.rs", external),
            ("src/tests.rs", external),
            ("src/widget_tests.rs", external),
            ("tests/arbitrary.rs", external),
            ("src/lib.rs", r#"#[cfg(test)] mod fixture { include!("../../outside.rs"); }"#),
        ]);
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("latest.rs"));
    }
}
