//! Toolkit-free module descriptions and the shrinking inventory of Classic surfaces.
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::process::Command;
use syn::ext::IdentExt;
use syn::visit::{self, Visit};

const INVENTORY: &str = "xtask/ui-in-situ.txt";
// Enforce the ceiling even in the initial worktree, before git has a copy to compare.
const INITIAL_SURFACES: usize = 203;

#[derive(Default)]
struct ToolkitCheck {
    toolkit: Option<String>,
}

impl ToolkitCheck {
    fn check_ident(&mut self, ident: &syn::Ident) {
        let name = ident.unraw().to_string();
        if is_toolkit(&name) {
            self.toolkit = Some(name);
        }
    }
}

fn is_toolkit(name: &str) -> bool {
    matches!(name, "ui_kit" | "solidcraft_ui_kit" | "Painter")
        || crate::layers::UI_CRATES.iter().any(|pattern| match pattern.strip_suffix('*') {
            Some(prefix) => name.starts_with(prefix),
            None => name == *pattern || name.replace('_', "-") == *pattern,
        })
}

impl<'ast> Visit<'ast> for ToolkitCheck {
    fn visit_use_tree(&mut self, tree: &'ast syn::UseTree) {
        match tree {
            syn::UseTree::Path(path) => self.check_ident(&path.ident),
            syn::UseTree::Name(name) => self.check_ident(&name.ident),
            syn::UseTree::Rename(rename) => self.check_ident(&rename.ident),
            _ => {}
        }
        visit::visit_use_tree(self, tree);
    }

    fn visit_path_segment(&mut self, segment: &'ast syn::PathSegment) {
        self.check_ident(&segment.ident);
        visit::visit_path_segment(self, segment);
    }
}

// Macro arguments can contain arbitrary syntax. Match the receiver and member as tokens
// so the context boundary applies inside them too, without inspecting literal contents.
fn check_context_access(tokens: proc_macro2::TokenStream) -> Result<(), String> {
    use proc_macro2::TokenTree;
    let mut tokens = tokens.into_iter().peekable();
    while let Some(token) = tokens.next() {
        match token {
            TokenTree::Group(group) => check_context_access(group.stream())?,
            TokenTree::Ident(ident) if ident.unraw() == "ctx" => {
                if tokens.next_if(|t| matches!(t, TokenTree::Punct(p) if p.as_char() == '.')).is_some()
                    && let Some(TokenTree::Ident(member)) = tokens.peek()
                {
                    let name = member.unraw().to_string();
                    if name.starts_with("data") || name.starts_with("memory") {
                        return Err(format!("module source accesses ctx.{name}"));
                    }
                }
            }
            // syn leaves macro arguments as tokens: a toolkit path there is `name ::`.
            TokenTree::Ident(ident)
                if is_toolkit(&ident.unraw().to_string())
                    && tokens.peek().is_some_and(|t| matches!(t, TokenTree::Punct(p) if p.as_char() == ':')) =>
            {
                return Err(format!("module source uses {}", ident.unraw()));
            }
            _ => {}
        }
    }
    Ok(())
}

fn toolkit_free(source: &str) -> Result<(), String> {
    let file = syn::parse_file(source).map_err(|e| e.to_string())?;
    let mut check = ToolkitCheck::default();
    check.visit_file(&file);
    if let Some(name) = check.toolkit {
        return Err(format!("module source uses {name}"));
    }
    check_context_access(source.parse().map_err(|e: proc_macro2::LexError| e.to_string())?)
}

fn check_modules(dir: &Path) -> Result<(), String> {
    for entry in fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        if entry.file_type().map_err(|e| e.to_string())?.is_dir() {
            check_modules(&path)?;
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            let source = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            toolkit_free(&source).map_err(|e| format!("{}: {e}", path.display()))?;
        }
    }
    Ok(())
}

fn entries(source: &str) -> Result<BTreeSet<&str>, String> {
    let mut entries = BTreeSet::new();
    for line in source.lines().map(str::trim).filter(|s| !s.is_empty() && !s.starts_with('#')) {
        if !entries.insert(line) {
            return Err(format!("{INVENTORY}: duplicate {line}"));
        }
    }
    Ok(entries)
}

fn check_growth(current: &BTreeSet<&str>, previous: &str) -> Result<(), String> {
    let previous = entries(previous)?;
    if let Some(added) = current.difference(&previous).next() {
        return Err(format!("{INVENTORY} may only shrink: added {added}"));
    }
    Ok(())
}

fn check_revision(root: &Path, rev: &str, current: &BTreeSet<&str>) -> Result<(), String> {
    let git = |args: &[&str]| {
        let out = Command::new("git").current_dir(root).args(args).output().map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).into_owned());
        }
        String::from_utf8(out.stdout).map_err(|e| e.to_string())
    };
    // The base of the seeding PR predates the inventory.
    if !git(&["ls-tree", "--name-only", rev, "--", INVENTORY])?.trim().is_empty() {
        check_growth(current, &git(&["show", &format!("{rev}:{INVENTORY}")])?)?;
    }
    Ok(())
}

fn test_only(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|a| a.path().is_ident("test") || (a.path().is_ident("cfg") && a.parse_args::<syn::Meta>().is_ok_and(|m| requires_test(&m))))
}

/// Whether a `cfg` predicate holds only in test builds: `test` itself, an `all` with such a
/// part, or an `any` whose parts all are. `not(..)` and other predicates can hold in production.
fn requires_test(meta: &syn::Meta) -> bool {
    match meta {
        syn::Meta::Path(path) => path.is_ident("test"),
        syn::Meta::List(list) => {
            let parts = list.parse_args_with(syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated);
            let Ok(parts) = parts else { return false };
            if list.path.is_ident("all") {
                parts.iter().any(requires_test)
            } else if list.path.is_ident("any") {
                !parts.is_empty() && parts.iter().all(requires_test)
            } else {
                false
            }
        }
        syn::Meta::NameValue(_) => false,
    }
}

fn functions(items: &[syn::Item], names: &mut BTreeSet<String>) {
    for item in items {
        match item {
            syn::Item::Fn(f) if !test_only(&f.attrs) => {
                names.insert(f.sig.ident.to_string());
            }
            syn::Item::Impl(i) if !test_only(&i.attrs) => {
                for item in &i.items {
                    if let syn::ImplItem::Fn(f) = item
                        && !test_only(&f.attrs)
                    {
                        names.insert(f.sig.ident.to_string());
                    }
                }
            }
            syn::Item::Mod(m) if !test_only(&m.attrs) => {
                if let Some((_, items)) = &m.content {
                    functions(items, names);
                }
            }
            _ => {}
        }
    }
}

fn check_owners(root: &Path, entries: &BTreeSet<&str>) -> Result<(), String> {
    let mut files = BTreeMap::<_, Vec<_>>::new();
    for &entry in entries {
        let (file, name) = entry.split_once("::").ok_or_else(|| format!("{INVENTORY}: expected file.rs::function, got {entry}"))?;
        files.entry(file).or_default().push(name);
    }
    for (file, owners) in files {
        let source = fs::read_to_string(root.join(file)).map_err(|e| format!("{INVENTORY}: {file}: {e}"))?;
        let parsed = syn::parse_file(&source).map_err(|e| format!("{file}: {e}"))?;
        let mut names = BTreeSet::new();
        functions(&parsed.items, &mut names);
        for owner in owners {
            if !names.contains(owner) {
                return Err(format!("{INVENTORY}: remove retired surface {file}::{owner}"));
            }
        }
    }
    Ok(())
}

pub fn run(root: &Path, base: Option<&str>) -> Result<(), String> {
    check_modules(&root.join("crates/ui-egui/src/modules"))?;
    let source = fs::read_to_string(root.join(INVENTORY)).map_err(|e| format!("{INVENTORY}: {e}"))?;
    let current = entries(&source)?;
    if current.len() > INITIAL_SURFACES {
        return Err(format!("{INVENTORY} may only shrink: {} entries exceed the original {INITIAL_SURFACES}", current.len()));
    }
    check_revision(root, "HEAD", &current)?;
    if let Some(base) = crate::kernel_coupling::find_base(root, false, base)? {
        check_revision(root, &base.rev, &current)?;
    }
    check_owners(root, &current)?;
    println!("ui-modules: toolkit-free modules, {} in-situ surfaces", current.len());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toolkit_boundary_includes_macros_and_spaced_method_calls() {
        for source in [
            "use egui as e;",
            "use eframe::*;",
            "use solidcraft_ui_kit;",
            "use wgpu::*;",
            "use winit::*;",
            "use {egui_wgpu as backend, std::fmt};",
            "use bevy_ecs::*;",
            "type P = Painter;",
            "fn draw() { egui::Color32::default(); }",
            "egui::widget!();",
            "m!(ctx /*host*/ . data());",
            "fn draw() { m!(egui::paint()); }",
            "fn draw() { ctx . memory_mut(); }",
        ] {
            assert!(toolkit_free(source).is_err(), "{source}");
        }
        for source in [
            "use crate::ui_intent::Node;",
            "use crate::ui_intent::*;",
            "// Unlike egui, this module returns data.",
            "/// Unlike egui, this module returns data.\nstruct Module;",
            r#"const NOTE: &str = "egui uses ctx.data and ctx.memory";"#,
        ] {
            assert!(toolkit_free(source).is_ok(), "{source}");
        }
    }

    #[test]
    fn inventory_may_only_lose_entries() {
        let previous = "a.rs::show\nb.rs::show";
        assert!(check_growth(&entries("b.rs::show").unwrap(), previous).is_ok());
        for current in ["a.rs::show\nb.rs::show\nc.rs::show", "c.rs::show"] {
            assert!(check_growth(&entries(current).unwrap(), previous).is_err());
        }
        assert!(entries("a.rs::show\na.rs::show").is_err());
    }

    #[test]
    fn a_retired_owner_cannot_survive_as_a_comment_or_test() {
        let parsed = syn::parse_file("/* fn old() {} */ #[cfg(test)] mod tests { fn old() {} } impl App { fn bar(&self) {} }").unwrap();
        let composite = syn::parse_file(
            "#[cfg(all(test, not(target_arch = \"wasm32\")))] fn gone() {} #[cfg(any(test, feature = \"production\"))] fn kept() {} #[cfg(any(test, all(test, unix)))] fn also_gone() {}",
        )
        .unwrap();
        let mut found = BTreeSet::new();
        functions(&composite.items, &mut found);
        assert_eq!(found.into_iter().collect::<Vec<_>>(), vec!["kept".to_string()]);
        let mut names = BTreeSet::new();
        functions(&parsed.items, &mut names);
        assert_eq!(names, BTreeSet::from(["bar".into()]));
    }
}
