//! The Parts Library's saved choices and the rules shared by the cards and their folder counts.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::{COUNT_DEPTH, COUNT_FOLDERS, Kind, MAX_ENTRIES};

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct LibraryFilter {
    pub enabled: bool,
    pub designs_only: bool,
    pub exclude: bool,
    pub extensions: String,
    pub hidden_folders: String,
    pub hide_empty: bool,
}

#[derive(Default)]
pub(super) struct Rules {
    designs_only: bool,
    exclude: bool,
    extensions: HashSet<String>,
    hidden_folders: HashSet<String>,
}

impl Rules {
    pub(super) fn new(filter: &LibraryFilter) -> Self {
        if !filter.enabled {
            return Self::default();
        }
        Self {
            designs_only: filter.designs_only,
            exclude: filter.exclude,
            extensions: filter
                .extensions
                .split(',')
                .map(|s| s.trim().trim_start_matches('.'))
                .filter(|s| !s.is_empty())
                .map(str::to_ascii_lowercase)
                .collect(),
            hidden_folders: filter.hidden_folders.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_lowercase).collect(),
        }
    }

    pub(super) fn file(&self, path: &Path, kind: Kind) -> bool {
        if self.designs_only {
            return kind == Kind::Design;
        }
        if self.extensions.is_empty() {
            return true;
        }
        // A packed STEP file has a compound extension such as step.gz.
        let matches = solidcraft_engine::io::cad_extension(&path.to_string_lossy()).is_some_and(|ext| self.extensions.contains(&ext));
        matches != self.exclude
    }

    pub(super) fn folder(&self, name: &str) -> bool {
        self.hidden_folders.is_empty() || !self.hidden_folders.contains(&name.to_lowercase())
    }

    /// The visible part count and whether we know the folder is empty. Keep a folder reachable
    /// when the scan stopped short or could not read everything inside it.
    pub(super) fn count(&self, dir: &Path) -> (usize, bool) {
        let mut scan = Scan::default();
        scan.walk(dir, 0, self);
        (scan.parts, scan.parts == 0 && !scan.incomplete)
    }
}

#[derive(Default)]
struct Scan {
    seen: HashSet<PathBuf>,
    reads: usize,
    parts: usize,
    incomplete: bool,
}

impl Scan {
    fn walk(&mut self, dir: &Path, depth: usize, rules: &Rules) {
        if dir.join("generator.toml").is_file() {
            return;
        }
        // A link back to a folder already counted adds nothing.
        let key = std::fs::canonicalize(dir).unwrap_or_else(|_| {
            self.incomplete = true;
            dir.to_path_buf()
        });
        if !self.seen.insert(key) {
            return;
        }
        let Ok(mut read) = std::fs::read_dir(dir) else {
            self.incomplete = true;
            return;
        };
        // Count direct parts first, then spend the remaining folder budget on descendants.
        let mut folders = Vec::new();
        for item in read.by_ref().take(MAX_ENTRIES) {
            let Ok(item) = item else {
                self.incomplete = true;
                continue;
            };
            let name = item.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.') || name.starts_with('~') {
                continue;
            }
            let path = item.path();
            let is_dir = item
                .file_type()
                .and_then(|t| if t.is_symlink() { path.metadata().map(|m| m.is_dir()) } else { Ok(t.is_dir()) })
                .unwrap_or_else(|_| {
                    self.incomplete = true;
                    false
                });
            if is_dir {
                if rules.folder(&name) {
                    folders.push(path);
                }
            } else if Kind::of(&path).is_some_and(|kind| rules.file(&path, kind)) {
                self.parts += 1;
            }
        }
        self.incomplete |= read.next().is_some();
        for folder in folders {
            if depth >= COUNT_DEPTH || self.reads >= COUNT_FOLDERS {
                self.incomplete = true;
                break;
            }
            self.reads += 1;
            self.walk(&folder, depth + 1, rules);
        }
    }
}
