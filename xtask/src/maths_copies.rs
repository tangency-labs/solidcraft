//! `cargo xtask maths-copies`: an app crate defines no copy of solidcore's maths (one maths
//! library, solidcore's; `docs/design/kernel-layer.md`, `solidcore/docs/layers.md`). It fails when
//! a non-test function or type in an app crate (every workspace crate outside `solidcore/` and
//! `xtask`, as `cargo xtask app-geometry` finds them) has a name [`NAMES`] lists, unless
//! [`ALLOW`] names that definition. [`ALLOW`] holds today's copies and only shrinks: a listed
//! copy that is gone fails until its line goes.
//!
//! [`NAMES`] lines are `<name> <solidcore home>`: the name a copy goes by and the solidcore item it
//! copies, as `<path under solidcore/crates>:<item>`. Each home must define that item, so the list
//! can't name maths solidcore doesn't have. A copy under another name (`det3` for
//! `triple_product`) gets its own line. It is by name: a copy renamed past the list is not caught,
//! and `cargo xtask app-geometry` still counts its maths.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use syn::visit::{self, Visit};

use crate::app_geometry::{AppCrate, app_crates};
use crate::mesh_decisions::{module_files_many, parse_non_test_file, relative, strip_cfg_test_mods, test_only};

pub const NAMES: &str = "xtask/maths-names.txt";
pub const ALLOW: &str = "xtask/maths-copies.txt";

/// `(name, home file, home item)` from the names list, and errors for malformed lines.
fn parse_names(text: &str) -> Result<Vec<(&str, &str, &str)>, String> {
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut it = line.split_whitespace();
        let (Some(name), Some(home), None) = (it.next(), it.next(), it.next()) else {
            return Err(format!("{NAMES}:{}: expected `<name> <file under solidcore/crates>:<item>`", n + 1));
        };
        let Some((file, item)) = home.rsplit_once(':') else {
            return Err(format!("{NAMES}:{}: `{home}` is not `<file>:<item>`", n + 1));
        };
        out.push((name, file, item));
    }
    Ok(out)
}

/// The names of the functions and types `source` defines outside test code, with their lines.
fn defined(source: &str) -> Result<Vec<(String, usize)>, String> {
    struct Defs(Vec<(String, usize)>);
    impl Defs {
        fn add(&mut self, ident: &syn::Ident) {
            self.0.push((ident.to_string(), ident.span().start().line));
        }
    }
    impl<'ast> Visit<'ast> for Defs {
        fn visit_item_mod(&mut self, i: &'ast syn::ItemMod) {
            if !test_only(&i.attrs) {
                visit::visit_item_mod(self, i);
            }
        }
        fn visit_item_impl(&mut self, i: &'ast syn::ItemImpl) {
            // Methods are a type's own vocabulary (`dot`, `hull`); free functions and types are graded.
            let _ = i;
        }
        fn visit_item_fn(&mut self, i: &'ast syn::ItemFn) {
            if !test_only(&i.attrs) {
                self.add(&i.sig.ident);
                visit::visit_item_fn(self, i);
            }
        }
        fn visit_item_struct(&mut self, i: &'ast syn::ItemStruct) {
            if !test_only(&i.attrs) {
                self.add(&i.ident);
            }
        }
        fn visit_item_enum(&mut self, i: &'ast syn::ItemEnum) {
            if !test_only(&i.attrs) {
                self.add(&i.ident);
            }
        }
        fn visit_item_type(&mut self, i: &'ast syn::ItemType) {
            if !test_only(&i.attrs) {
                self.add(&i.ident);
            }
        }
        fn visit_item_trait(&mut self, i: &'ast syn::ItemTrait) {
            if !test_only(&i.attrs) {
                self.add(&i.ident);
            }
        }
    }
    let ast = parse_non_test_file(source).map_err(|e| format!("cannot parse Rust source: {e}"))?;
    let mut d = Defs(Vec::new());
    d.visit_file(&ast);
    Ok(d.0)
}

/// Fast lossless pre-filter: whether `source` contains `(fn|struct|enum|type|trait)` immediately
/// followed by an identifier in `names` (skipping whitespace/comments between the keyword and name).
fn may_define_any(source: &str, names: &std::collections::HashSet<&[u8]>) -> bool {
    let bytes = source.as_bytes();
    let mut i = 0;
    let mut after_def_kw = false;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            let mut depth = 1usize;
            while i + 1 < bytes.len() && depth > 0 {
                if bytes[i] == b'/' && bytes[i + 1] == b'*' {
                    depth += 1;
                    i += 2;
                } else if bytes[i] == b'*' && bytes[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            // Raw identifier `r#ident`: check `ident` after `r#`.
            let start = if b == b'r' && bytes.get(i + 1) == Some(&b'#') && bytes.get(i + 2).is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_') {
                i += 2;
                i
            } else {
                i
            };
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let tok = &bytes[start..i];
            if after_def_kw && names.contains(tok) {
                return true;
            }
            after_def_kw = matches!(tok, b"fn" | b"struct" | b"enum" | b"type" | b"trait");
        } else {
            after_def_kw = false;
            i += 1;
        }
    }
    false
}

/// Every definition in the app crates whose name `names` holds: `<file>:<name>` with its line.
fn copies(root: &Path, crates: &[AppCrate], names: &BTreeSet<&str>) -> Result<BTreeMap<String, usize>, String> {
    let roots: Vec<(std::path::PathBuf, bool)> = crates.iter().flat_map(|c| c.roots.iter().map(|r| (root.join(r), true))).collect();
    let mut files = Vec::new();
    module_files_many(&roots, &mut files)?;
    files.sort();
    files.dedup();
    let name_bytes: std::collections::HashSet<&[u8]> = names.iter().map(|s| s.as_bytes()).collect();
    let scanned = crate::parallel::map(&files, |path| {
        let rel = relative(root, path);
        let source = std::fs::read_to_string(path).map_err(|e| format!("{rel}: {e}"))?;
        if !may_define_any(&source, &name_bytes) {
            return Ok::<_, String>(Vec::new());
        }
        let stripped = strip_cfg_test_mods(&source);
        if !may_define_any(&stripped, &name_bytes) {
            return Ok(Vec::new());
        }
        let mut hits = Vec::new();
        for (name, line) in defined(&stripped).map_err(|e| format!("{rel}: {e}"))? {
            if names.contains(name.as_str()) {
                hits.push((format!("{rel}:{name}"), line));
            }
        }
        Ok(hits)
    })?;
    let mut out = BTreeMap::new();
    for hits in scanned {
        for (key, line) in hits? {
            out.entry(key).or_insert(line);
        }
    }
    Ok(out)
}

/// Whether `source` defines `item` as a function or type (any visibility, test code included: a
/// `pub(super)` helper is still solidcore's).
fn defines(source: &str, item: &str) -> bool {
    ["fn", "struct", "enum", "type", "trait"].iter().any(|kw| {
        let pat = format!("{kw} {item}");
        source.match_indices(&pat).any(|(i, _)| {
            let after = source[i + pat.len()..].chars().next();
            let before = source[..i].chars().next_back();
            !after.is_some_and(|c| c.is_alphanumeric() || c == '_') && !before.is_some_and(|c| c.is_alphanumeric() || c == '_')
        })
    })
}

/// The gate on what was found: every copy must be in `allow`, every line of `allow` must still be
/// a copy, and every home in `names` must define its item (`home` reads a file under
/// solidcore/crates).
fn grade(names: &str, allow: &str, found: &BTreeMap<String, usize>, home: impl Fn(&str) -> Option<String>) -> Result<String, String> {
    let names = parse_names(names)?;
    let mut errors = Vec::new();
    for (name, file, item) in &names {
        match home(file) {
            Some(src) if defines(&src, item) => {}
            Some(_) => errors.push(format!("{NAMES}: {name}: solidcore/crates/{file} defines no `{item}`")),
            None => errors.push(format!("{NAMES}: {name}: solidcore/crates/{file} does not exist")),
        }
    }
    let homes: BTreeMap<&str, String> = names.iter().map(|(n, f, i)| (*n, format!("solidcore/crates/{f}:{i}"))).collect();
    let listed = crate::kernel_cases::known_failing(allow).map_err(|e| format!("{ALLOW}: {e}"))?;
    for (site, line) in found {
        if !listed.iter().any(|(s, _)| s == site) {
            let name = site.rsplit(':').next().unwrap_or(site);
            let file = site.rsplit_once(':').map_or(site.as_str(), |(f, _)| f);
            errors.push(format!(
                "COPY: {file}:{line} defines `{name}`, a copy of solidcore's {}: call that instead (one maths library, docs/design/kernel-layer.md)",
                homes.get(name).map_or("maths", String::as_str)
            ));
        }
    }
    for (site, _) in &listed {
        if !found.contains_key(*site) {
            errors.push(format!("{ALLOW}: `{site}` is gone; remove its line"));
        }
    }
    if errors.is_empty() {
        Ok(format!("maths-copies: {} known copies of {} solidcore names; no new ones", listed.len(), names.len()))
    } else {
        errors.sort();
        Err(format!("{} problem(s):\n  {}", errors.len(), errors.join("\n  ")))
    }
}

/// `cargo xtask maths-copies [--print]`: `--print` writes today's copies in [`ALLOW`]'s format.
pub fn run(root: &Path, args: &[&str]) -> Result<(), String> {
    let print = match args {
        [] => false,
        ["--print"] => true,
        _ => return Err("usage: cargo xtask maths-copies [--print]".into()),
    };
    let names_text = std::fs::read_to_string(root.join(NAMES)).map_err(|e| format!("{NAMES}: {e}"))?;
    let names = parse_names(&names_text)?;
    let set: BTreeSet<&str> = names.iter().map(|(n, _, _)| *n).collect();
    let found = copies(root, &app_crates(root)?, &set)?;
    if print {
        for site in found.keys() {
            let name = site.rsplit(':').next().unwrap_or(site);
            let home = names.iter().find(|(n, _, _)| *n == name).map(|(_, f, i)| format!("{f}:{i}")).unwrap_or_default();
            println!("{site} named like {home}");
        }
        return Ok(());
    }
    let allow = std::fs::read_to_string(root.join(ALLOW)).map_err(|e| format!("{ALLOW}: {e}"))?;
    let home = |file: &str| std::fs::read_to_string(root.join("solidcore/crates").join(file)).ok();
    println!("{}", grade(&names_text, &allow, &found, home)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAMES_TXT: &str = "# names\nIvl solidcore-kernel/src/blend/fillet_section/interval.rs:Ivl\ndet3 cad-geom/src/vector.rs:triple_product\n";

    fn home(file: &str) -> Option<String> {
        match file {
            "solidcore-kernel/src/blend/fillet_section/interval.rs" => Some("pub struct Ivl { lo: f64 }".into()),
            "cad-geom/src/vector.rs" => Some("pub fn triple_product(a: V) -> f64".into()),
            _ => None,
        }
    }

    fn found(sites: &[&str]) -> BTreeMap<String, usize> {
        sites.iter().map(|s| (s.to_string(), 7)).collect()
    }

    #[test]
    fn definitions_outside_tests_and_impls_are_found() {
        let d = defined(
            "pub struct Ivl; fn det3() {} impl V { fn dot(&self) {} } mod m { pub type Rigid2 = (); } \
             #[cfg(test)] mod tests { fn circumcircle() {} } #[test] fn closest_on_triangle() {}",
        )
        .unwrap();
        let names: Vec<&str> = d.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["Ivl", "det3", "Rigid2"]);
    }

    #[test]
    fn a_new_copy_fails_and_a_listed_one_passes() {
        let e = grade(NAMES_TXT, "", &found(&["crates/math/src/interval.rs:Ivl"]), home).unwrap_err();
        assert!(e.contains("COPY: crates/math/src/interval.rs:7 defines `Ivl`") && e.contains("fillet_section/interval.rs:Ivl"), "{e}");
        let allow = "crates/math/src/interval.rs:Ivl copies the kernel's Ivl\n";
        assert!(grade(NAMES_TXT, allow, &found(&["crates/math/src/interval.rs:Ivl"]), home).is_ok());
    }

    #[test]
    fn a_gone_copy_must_leave_the_list() {
        let allow = "crates/math/src/interval.rs:Ivl copies the kernel's Ivl\n";
        let e = grade(NAMES_TXT, allow, &found(&[]), home).unwrap_err();
        assert!(e.contains("is gone; remove its line"), "{e}");
    }

    #[test]
    fn every_name_has_a_real_home() {
        let e = grade("x cad-geom/src/vector.rs:nope\n", "", &found(&[]), home).unwrap_err();
        assert!(e.contains("defines no `nope`"), "{e}");
        let e = grade("x cad-geom/src/missing.rs:y\n", "", &found(&[]), home).unwrap_err();
        assert!(e.contains("does not exist"), "{e}");
        assert!(!defines("fn triple_products()", "triple_product"));
        assert!(parse_names("Ivl\n").is_err());
    }

    #[test]
    fn the_workspace_has_no_new_maths_copies() {
        run(Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap(), &[]).unwrap();
    }
}
