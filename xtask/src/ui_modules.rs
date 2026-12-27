//! Toolkit-free module descriptions and the shrinking inventory of Classic surfaces.
use serde_json::Value;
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

fn previous_inventory(root: &Path, rev: &str, path: &str) -> Result<Option<String>, String> {
    let git = |args: &[&str]| {
        let out = Command::new("git").current_dir(root).args(args).output().map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).into_owned());
        }
        String::from_utf8(out.stdout).map_err(|e| e.to_string())
    };
    // The base of the seeding PR predates the inventory.
    if git(&["ls-tree", "--name-only", rev, "--", path])?.trim().is_empty() {
        return Ok(None);
    }
    git(&["show", &format!("{rev}:{path}")]).map(Some)
}

fn check_revision(root: &Path, rev: &str, current: &BTreeSet<&str>) -> Result<(), String> {
    if let Some(previous) = previous_inventory(root, rev, INVENTORY)? {
        check_growth(current, &previous)?;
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

/// The commit the inventory is judged against: the merge base with `base_ref` (`--base REF`), which
/// must exist; without it the merge base with origin/main, else HEAD~1; `None` with neither (no git
/// history) or when the merge base is HEAD itself and there is no parent.
fn find_base(root: &Path, base_ref: Option<&str>) -> Result<Option<String>, String> {
    let git = |args: &[&str]| -> Option<String> {
        let out = std::process::Command::new("git").arg("-C").arg(root).args(args).stderr(std::process::Stdio::null()).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned()).filter(|s| !s.is_empty())
    };
    let Some(head) = git(&["rev-parse", "--verify", "-q", "HEAD^{commit}"]) else { return Ok(None) };
    let parent = git(&["rev-parse", "--verify", "-q", "HEAD~1^{commit}"]);
    let against = base_ref.unwrap_or("origin/main");
    let merge_base = git(&["merge-base", "HEAD", against]);
    if merge_base.is_none() && base_ref.is_some() {
        return Err(format!("ui-modules: `git merge-base HEAD {against}` found no merge base: is `{against}` a commit git has (fetched)?"));
    }
    Ok(match merge_base {
        Some(mb) if mb != head => Some(mb),
        _ => parent,
    })
}

const LEGACY_COMMANDS: &str = "xtask/viewport-legacy.txt";
const LEGACY_SEED: &str = "e204b3c814ad7b9075078be393b88e651d18bdcd3d61ccfbd2621f4713f20848";

/// Tools that were already in review when definitions became required. They may land without one,
/// so work that was finished first doesn't wait for this check. A tool proposed later needs its
/// definition: nothing is added here, and a tool that gets a definition leaves the list.
const TOOLS_IN_REVIEW: &str = "xtask/viewport-tools-in-review.txt";
const TOOLS_IN_REVIEW_SEED: &str = "9fb2e299cbd69b94e304b1c64ab7379276e5b868c633c1ed7263d8c6da95e868";

/// The same for commands in review at that time that open no tool. The registry test checks that
/// each of them, once it is there, really opens none. An entry is removed by the pull request that
/// gives its command a definition. Until then it does no harm: the test passes over an entry whose
/// command isn't there (not landed yet, or its pull request was closed) or has a definition.
const COMMANDS_IN_REVIEW: &str = "xtask/viewport-commands-in-review.txt";
const COMMANDS_IN_REVIEW_SEED: &str = "378c0546b18ca2f33ba372604fd3d61d3131daa6f270ea7c22f7587fb4921039";

// Only the introducing change lacks a committed inventory at its base. Pin
// that one sorted registry snapshot, independent of checkout line endings.
fn check_seed(file: &str, source: &str, seed: &str) -> Result<(), String> {
    use sha2::{Digest, Sha256};
    let hash = Sha256::digest(source.replace("\r\n", "\n").as_bytes());
    if format!("{hash:x}") != seed {
        return Err(format!("{file}: base predates the list and the initial registry snapshot has changed"));
    }
    Ok(())
}

fn legacy_ids<'a>(file: &str, source: &'a str) -> Result<BTreeSet<&'a str>, String> {
    let ids: BTreeSet<_> = source.lines().collect();
    if !ids.iter().copied().eq(source.lines()) || ids.iter().any(|id| id.is_empty() || id.trim() != *id) {
        return Err(format!("{file}: expected one exact command ID per line, sorted and unique"));
    }
    Ok(ids)
}

fn check_legacy_ids(file: &str, current: &BTreeSet<&str>, previous: &str) -> Result<(), String> {
    if let Some(id) = current.difference(&legacy_ids(file, previous)?).next() {
        return Err(format!("{file} may only shrink: register {id} with a typed tool definition or an explicit non-interactive reason"));
    }
    Ok(())
}

const VIEWPORT_INVENTORY: &str = "docs/design/viewport-controls.json";

/// This is the issue's case inventory, not a count of migrated commands. A single
/// command can appear in several modes, and host services have no command.
fn audit(rows: &[Value], registered: Option<&BTreeSet<&str>>) -> Result<String, String> {
    let mut routes = BTreeMap::<&str, Vec<String>>::new();
    let mut covered = BTreeSet::new();
    let mut report = String::new();
    for (index, row) in rows.iter().enumerate() {
        let id = index + 1;
        if row["id"].as_u64() != Some(id as u64) {
            return Err(format!("expected case {id} in {VIEWPORT_INVENTORY}"));
        }
        let field = |key: &str| row[key].as_str().filter(|s| !s.trim().is_empty()).ok_or_else(|| format!("case {id}: missing {key}"));
        for key in ["case", "mode", "input", "owner", "candidate", "preview", "fallback", "test", "acceptance"] {
            field(key)?;
        }
        let handlers = row["handler"].as_array().ok_or_else(|| format!("case {id}: missing handler list"))?;
        if handlers.iter().any(|h| h.as_str().is_none_or(|name| name.trim().is_empty())) {
            return Err(format!("case {id}: invalid handler"));
        }
        let route = field("route")?;
        if !matches!(route, "edit" | "mixed" | "annotation" | "selection" | "service" | "passive" | "inspection" | "navigation") {
            return Err(format!("case {id}: unknown route {route}"));
        }
        routes.entry(route).or_default().push(id.to_string());
        let commands = row["commands"].as_array().ok_or_else(|| format!("case {id}: missing commands"))?;
        if commands.is_empty() && matches!(route, "edit" | "annotation" | "mixed") {
            return Err(format!("case {id}: missing driver command"));
        }
        for command in commands {
            let key = command.as_str().ok_or_else(|| format!("case {id}: invalid command {command}"))?;
            if registered.is_some_and(|ids| !ids.contains(key)) {
                return Err(format!("case {id}: unregistered command {key}"));
            }
            covered.insert(key);
        }
        if let Some(gap) = row["gap"].as_str() {
            report.push_str(&format!("case {id}: {gap}\n"));
        }
    }
    for (route, cases) in routes {
        report.push_str(&format!("{route}: {}\n", cases.join(", ")));
    }
    let Some(registered) = registered else { return Ok(report) };
    let outside = registered.difference(&covered).copied().collect::<Vec<_>>();
    report.push_str(&format!(
        "{} distinct commands referenced. {} outside the audit (including non-interactive commands):\n{}",
        covered.len(),
        outside.len(),
        outside.join(", ")
    ));
    Ok(report)
}

fn legacy_handlers(rows: &[Value]) -> BTreeSet<(u64, &str)> {
    rows.iter()
        .filter_map(|row| Some((row["id"].as_u64()?, row["handler"].as_array()?)))
        .flat_map(|(id, handlers)| handlers.iter().filter_map(Value::as_str).map(move |handler| (id, handler)))
        .collect()
}

fn check_handlers(rows: &[Value], previous: &[Value]) -> Result<(), String> {
    if let Some((id, handler)) = legacy_handlers(rows).difference(&legacy_handlers(previous)).next() {
        return Err(format!("case {id}: new legacy handler {handler}"));
    }
    Ok(())
}

fn viewport_inventory(root: &Path, against: Option<&str>) -> Result<Vec<Value>, String> {
    let data = std::fs::read(root.join(VIEWPORT_INVENTORY)).map_err(|e| format!("{VIEWPORT_INVENTORY}: {e}"))?;
    let rows: Vec<Value> = serde_json::from_slice(&data).map_err(|e| format!("{VIEWPORT_INVENTORY}: {e}"))?;
    if rows.len() != 85 {
        return Err(format!("expected 85 viewport cases, found {}", rows.len()));
    }
    let base =
        find_base(root, against)?.ok_or_else(|| format!("{LEGACY_COMMANDS}: fetch the base or at least two commits to check for new exemptions"))?;
    for (file, seed) in [(LEGACY_COMMANDS, LEGACY_SEED), (TOOLS_IN_REVIEW, TOOLS_IN_REVIEW_SEED), (COMMANDS_IN_REVIEW, COMMANDS_IN_REVIEW_SEED)] {
        let source = fs::read_to_string(root.join(file)).map_err(|e| format!("{file}: {e}"))?;
        let ids = legacy_ids(file, &source)?;
        if let Some(previous) = previous_inventory(root, "HEAD", file)? {
            check_legacy_ids(file, &ids, &previous)?;
        }
        if let Some(previous) = previous_inventory(root, &base, file)? {
            check_legacy_ids(file, &ids, &previous)?;
        } else {
            check_seed(file, &source, seed)?;
            println!("{file}: initial snapshot, no list at {}", base);
        }
    }
    for rev in ["HEAD", base.as_str()] {
        if let Some(previous) = previous_inventory(root, rev, VIEWPORT_INVENTORY)? {
            let old: Vec<Value> = serde_json::from_str(&previous).map_err(|e| format!("{rev}:{VIEWPORT_INVENTORY}: {e}"))?;
            check_handlers(&rows, &old)?;
        }
    }
    Ok(rows)
}

pub fn viewport_controls(root: &Path) -> Result<(), String> {
    let rows = viewport_inventory(root, None)?;
    let commands = crate::features::registry(None)?;
    let registered = commands.iter().filter_map(|c| c["id"].as_str()).collect();
    let source = fs::read_to_string(root.join(LEGACY_COMMANDS)).map_err(|e| format!("{LEGACY_COMMANDS}: {e}"))?;
    let legacy = legacy_ids(LEGACY_COMMANDS, &source)?;
    if let Some(id) = legacy.difference(&registered).next() {
        return Err(format!("{LEGACY_COMMANDS}: removed command {id}"));
    }
    println!(
        "{} legacy registrations. The tool registration test checks all other commands: {:?}",
        legacy.len(),
        registered.difference(&legacy).collect::<Vec<_>>()
    );
    println!("{}", audit(&rows, Some(&registered))?);
    Ok(())
}

pub fn run(root: &Path, base: Option<&str>) -> Result<(), String> {
    audit(&viewport_inventory(root, base)?, None)?;
    check_modules(&root.join("crates/ui-egui/src/modules"))?;
    let source = fs::read_to_string(root.join(INVENTORY)).map_err(|e| format!("{INVENTORY}: {e}"))?;
    let current = entries(&source)?;
    if current.len() > INITIAL_SURFACES {
        return Err(format!("{INVENTORY} may only shrink: {} entries exceed the original {INITIAL_SURFACES}", current.len()));
    }
    check_revision(root, "HEAD", &current)?;
    if let Some(base) = find_base(root, base)? {
        check_revision(root, &base, &current)?;
    }
    check_owners(root, &current)?;
    println!("ui-modules: toolkit-free modules, {} in-situ surfaces", current.len());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewport_legacy_ids_reject_new_or_repeated_exceptions() {
        let before = "sketch.line\nsolid.extrude\n";
        let after = "solid.extrude\n";
        assert!(check_legacy_ids(LEGACY_COMMANDS, &legacy_ids(LEGACY_COMMANDS, after).unwrap(), before).is_ok());
        assert!(check_legacy_ids(LEGACY_COMMANDS, &legacy_ids(LEGACY_COMMANDS, before).unwrap(), after).is_err());
        assert!(legacy_ids(LEGACY_COMMANDS, "sketch.line\nsketch.line\n").is_err());
        assert!(legacy_ids(LEGACY_COMMANDS, "solid.extrude\nsketch.line\n").is_err());
        assert!(check_seed(LEGACY_COMMANDS, before, LEGACY_SEED).is_err());

        assert_eq!(
            check_legacy_ids(TOOLS_IN_REVIEW, &legacy_ids(TOOLS_IN_REVIEW, before).unwrap(), after).unwrap_err(),
            "xtask/viewport-tools-in-review.txt may only shrink: register sketch.line with a typed tool definition or an explicit non-interactive reason"
        );
    }

    #[test]
    fn viewport_cases_distinguish_host_services_from_missing_drivers() {
        let rows: Vec<Value> = serde_json::from_str(include_str!("../../docs/design/viewport-controls.json")).unwrap();
        assert_eq!(rows.len(), 85);
        let report = audit(&rows, None).unwrap();
        assert!(report.contains("navigation: 58, 67"));
        let known = BTreeSet::from(["plastic.rest", "view.fit"]);
        assert!(audit(&rows[..1], Some(&known)).unwrap().ends_with("view.fit"));
        let mut sample = rows[0].clone();
        sample["commands"] = serde_json::json!([]);
        assert!(audit(std::slice::from_ref(&sample), None).is_err());
        sample["route"] = serde_json::json!("service");
        assert!(audit(&[sample], None).is_ok());
        assert!(audit(&rows, Some(&BTreeSet::new())).unwrap_err().contains("plastic.rest"));
        assert!(audit(&[rows[0].clone(), rows[0].clone()], None).is_err());
    }

    #[test]
    fn viewport_legacy_handlers_can_only_retire_within_their_case() {
        let before = [serde_json::json!({"id":1, "handler":["a.rs","b.rs"]})];
        let after = [serde_json::json!({"id":1, "handler":["a.rs"]})];
        assert!(check_handlers(&after, &before).is_ok());
        assert!(check_handlers(&before, &after).is_err());
        assert!(check_handlers(&[serde_json::json!({"id":2, "handler":["a.rs"]})], &before).is_err());
    }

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
