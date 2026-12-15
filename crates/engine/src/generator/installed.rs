//! Shared discovery for standalone and Parts Library generator packages.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::code_template::MAX_CODE_CHARS;
use super::package::Package;
use crate::schema::generator::GeneratorSummary;

/// The most packages listed from the folder.
const MAX_LISTED: usize = 256;

/// The folder installed packages live in.
pub fn dir() -> Option<PathBuf> {
    match std::env::var_os("SOLIDCRAFT_GENERATORS_DIR").filter(|d| !d.is_empty()) {
        Some(dir) => Some(PathBuf::from(dir)),
        None => crate::recovery::data_dir().map(|d| d.join("generators")),
    }
}

/// One installed package.
#[derive(Clone)]
pub struct Installed {
    pub path: PathBuf,
    pub package: Arc<Package>,
}

impl std::fmt::Debug for Installed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Installed").field("path", &self.path).field("id", &self.package.id).finish()
    }
}

/// A package folder, from what a command was given: the folder, its `generator.toml`, or the id
/// of an installed package.
pub fn locate(given: &str) -> Result<PathBuf, String> {
    locate_in(dir().as_deref(), given)
}

/// Like [`locate`], looking up package ids inside `base` when given.
pub fn locate_in(base: Option<&Path>, given: &str) -> Result<PathBuf, String> {
    let named_path = given.contains('/') || given.contains('\\') || given.starts_with('.');
    if named_path {
        let p = Path::new(given);
        let folder = if p.file_name().is_some_and(|n| n == "generator.toml") { p.parent().unwrap_or(p).to_path_buf() } else { p.to_path_buf() };
        return Ok(folder);
    }
    if given.is_empty() || given.len() > 64 || !given.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') {
        return Err(format!("`{given}` is neither a package folder nor an installed package id"));
    }
<<<<<<< HEAD
    list().0.into_iter().find(|p| p.package.id == given).map(|p| p.path).ok_or_else(|| format!("generator `{given}` is not installed"))
||||||| 860ba9eb00
    let base = dir().ok_or_else(|| "there is no folder for installed generators on this system".to_string())?;
    Ok(base.join(given))
=======
    let base = base.ok_or_else(|| "there is no folder for installed generators on this system".to_string())?;
    Ok(base.join(given))
>>>>>>> origin/main
}

/// Load the package `given` names.
pub fn load(given: &str) -> Result<Package, String> {
    load_in(dir().as_deref(), given)
}

/// Load the package `given` names, resolving installed ids inside `base`.
pub fn load_in(base: Option<&Path>, given: &str) -> Result<Package, String> {
    let folder = locate_in(base, given)?;
    Package::load(&folder).map_err(|e| e.to_string())
}

/// Indices into `packages` whose code prefixes match `code`.
pub fn matching_indices(packages: &[Installed], code: &str) -> Vec<usize> {
    packages.iter().enumerate().filter_map(|(i, p)| p.package.matches_code_prefix(code).then_some(i)).collect()
}

/// Find the unique installed package in `base` whose code prefixes match `code`.
pub fn find_by_code(base: Option<&Path>, code: &str) -> Result<Package, String> {
    let typed: String = code.trim().chars().take(MAX_CODE_CHARS).collect();
    let packages = match base.map(Path::to_path_buf).or_else(dir) {
        Some(folder) => {
            if let Ok(entries) = std::fs::read_dir(&folder)
                && entries.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.join("generator.toml").is_file()).nth(MAX_LISTED).is_some()
            {
                return Err(format!("more than {MAX_LISTED} installed generators; pass `generator` explicitly for ordering code `{typed}`"));
            }
            loaded_in(&folder).0
        }
        None => Vec::new(),
    };
    let matches = matching_indices(&packages, code);
    match matches.as_slice() {
        [] => Err(format!("no installed generator makes ordering code `{typed}`")),
        [only] => Package::load(&packages[*only].path).map_err(|e| e.to_string()),
        many => {
            let ids: Vec<&str> = many.iter().map(|&i| packages[i].package.id.as_str()).collect();
            Err(format!("ordering code `{typed}` matches more than one generator ({}); pass `generator` to pick one", ids.join(", ")))
        }
    }
}

/// The packages in the folder, by name, and a line for each folder that is not a valid one.
pub fn list() -> (Vec<Installed>, Vec<String>) {
    let mut found = Vec::new();
    let mut skipped = Vec::new();
    let mut ids = std::collections::BTreeSet::new();
    for (path, _) in search_roots() {
        match Package::load(&path) {
            Ok(p) if ids.insert(p.id.clone()) => found.push(Installed { path, package: Arc::new(p) }),
            Ok(_) => {}
            Err(e) => skipped.push(format!("{}: {e}", path.display())),
        }
    }
    (found, skipped)
}

/// Package folders in precedence order, with the originating library id when applicable.
/// An environment override replaces the standalone folder, as before; libraries follow it.
pub fn search_roots() -> Vec<(PathBuf, Option<String>)> {
    roots_in(dir().as_deref(), crate::recovery::data_dir().map(|d| d.join("parts-libraries")).as_deref())
}

/// Discover a library release recursively without following links or partial installs.
fn packages_under(base: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 32 || out.len() >= MAX_LISTED || base.is_symlink() {
        return;
    }
    if base.join("generator.toml").is_file() {
        out.push(base.to_path_buf());
        return;
    }
    for folder in folders(base) {
        packages_under(&folder, depth + 1, out);
    }
}

<<<<<<< HEAD
fn folders(base: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<_> = std::fs::read_dir(base)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .filter(|p| !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')))
        .collect();
    paths.sort();
    paths
}

/// Explicit locations also let tests exercise discovery without changing process environment.
pub fn roots_in(standalone: Option<&Path>, libraries: Option<&Path>) -> Vec<(PathBuf, Option<String>)> {
    let mut out = Vec::new();
    if let Some(base) = standalone {
        out.extend(folders(base).into_iter().filter(|p| p.join("generator.toml").is_file()).take(MAX_LISTED).map(|p| (p, None)));
||||||| 860ba9eb00
/// Load packages for the dialog, which needs to resolve codes interactively.
fn loaded_in(base: &Path) -> (Vec<Installed>, Vec<String>) {
    let mut folders: Vec<PathBuf> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(base) {
        folders = entries.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.join("generator.toml").is_file()).take(MAX_LISTED).collect();
        folders.sort();
=======
/// Load packages from `base`, which the dialog and prefix lookup use to resolve codes.
pub fn loaded_in(base: &Path) -> (Vec<Installed>, Vec<String>) {
    let mut folders: Vec<PathBuf> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(base) {
        folders = entries.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.join("generator.toml").is_file()).take(MAX_LISTED).collect();
        folders.sort();
>>>>>>> origin/main
    }
    if let Some(base) = libraries {
        for library in folders(base) {
            let mut versions = folders(&library);
            versions.sort_by_key(|p| {
                p.file_name().map(|n| n.to_string_lossy().split('.').map(|n| n.parse::<u64>().unwrap_or_default()).collect::<Vec<_>>())
            });
            if let Some(version) = versions.last() {
                let mut packages = Vec::new();
                packages_under(version, 0, &mut packages);
                let id = library.file_name().map(|n| n.to_string_lossy().into_owned());
                out.extend(packages.into_iter().map(|p| (p, id.clone())));
            }
        }
    }
    out
}

/// A cheap cache key: package paths and manifest timestamps. Install/update/remove change it.
pub fn fingerprint() -> Vec<(PathBuf, Option<std::time::SystemTime>)> {
    search_roots()
        .into_iter()
        .map(|(p, _)| {
            let modified = std::fs::metadata(p.join("generator.toml")).and_then(|m| m.modified()).ok();
            (p, modified)
        })
        .collect()
}

/// Installed package summaries, without retaining their tables or script engines.
pub fn summaries() -> (Vec<GeneratorSummary>, Vec<String>) {
    let libraries: std::collections::BTreeMap<_, _> = search_roots().into_iter().collect();
    let (installed, skipped) = list();
    let found = installed
        .into_iter()
        .map(|p| {
            let g = &p.package;
            GeneratorSummary {
                id: g.id.clone(),
                name: g.name.clone(),
                description: g.description.clone(),
                license: g.license.clone(),
                author: g.author.clone(),
                library: libraries.get(&p.path).cloned().flatten(),
                path: p.path.to_string_lossy().into_owned(),
                templates: g.templates.iter().map(|t| t.template.source().to_string()).collect(),
                prefixes: g.templates.iter().flat_map(|t| t.template.prefixes()).collect(),
            }
        })
        .collect();
    (found, skipped)
}

/// Validate each package in `base` and retain only its listing fields.
pub fn list_in(base: &Path) -> (Vec<GeneratorSummary>, Vec<String>) {
    let mut folders: Vec<PathBuf> = match std::fs::read_dir(base) {
        Ok(entries) => entries.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.join("generator.toml").is_file()).take(MAX_LISTED).collect(),
        Err(_) => Vec::new(),
    };
    folders.sort();
    let mut found = Vec::new();
    let mut skipped = Vec::new();
    for path in folders {
        match Package::load(&path) {
<<<<<<< HEAD
            Ok(g) => found.push(GeneratorSummary {
                library: None,
                id: g.id,
                name: g.name,
                description: g.description,
                license: g.license,
                author: g.author,
                path: path.to_string_lossy().into_owned(),
                templates: g.templates.iter().map(|t| t.template.source().to_string()).collect(),
                prefixes: g.templates.iter().flat_map(|t| t.template.prefixes()).collect(),
            }),
||||||| 860ba9eb00
            Ok(g) => found.push(GeneratorSummary {
                id: g.id,
                name: g.name,
                description: g.description,
                license: g.license,
                author: g.author,
                path: path.to_string_lossy().into_owned(),
                templates: g.templates.iter().map(|t| t.template.source().to_string()).collect(),
                prefixes: g.templates.iter().flat_map(|t| t.template.prefixes()).collect(),
            }),
=======
            Ok(g) => {
                let prefixes = g.prefixes();
                found.push(GeneratorSummary {
                    id: g.id,
                    name: g.name,
                    description: g.description,
                    license: g.license,
                    author: g.author,
                    path: path.to_string_lossy().into_owned(),
                    templates: g.templates.iter().map(|t| t.template.source().to_string()).collect(),
                    prefixes,
                });
            }
>>>>>>> origin/main
            Err(e) => skipped.push(format!("{}: {e}", path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())),
        }
    }
    (found, skipped)
}
