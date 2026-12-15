//! The parts folder and its recent list: every STEP saved from McMaster-Carr stays in one folder,
//! and `recent.json` beside them lists the last ones, newest first, so a part can go in again
//! without downloading it again.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// How many parts the recent list keeps.
pub const RECENT: usize = 15;

/// One saved part.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Part {
    /// The file's name in the parts folder.
    pub file: String,
    /// The part's name in the design.
    pub name: String,
    #[serde(default)]
    pub part_number: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
}

/// The parts folder.
#[derive(Clone, Debug)]
pub struct Library {
    dir: PathBuf,
}

impl Library {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn list_path(&self) -> PathBuf {
        self.dir.join("recent.json")
    }

    /// The file of a part, if it is still there (a name is taken as a name in the folder only).
    pub fn path_of(&self, part: &Part) -> Option<PathBuf> {
        let name = crate::partinfo::safe_file_name(&part.file);
        let path = self.dir.join(name);
        path.is_file().then_some(path)
    }

    /// The recent parts, newest first. A missing or unreadable list is an empty one.
    pub fn recent(&self) -> Vec<Part> {
        let Ok(text) = std::fs::read_to_string(self.list_path()) else { return Vec::new() };
        let mut parts: Vec<Part> = serde_json::from_str(&text).unwrap_or_default();
        parts.truncate(RECENT);
        parts
    }

    /// Put `part` first in the recent list (once: the same file saved again moves up).
    pub fn remember(&self, part: Part) -> std::io::Result<Vec<Part>> {
        let mut parts = self.recent();
        parts.retain(|p| p.file != part.file);
        parts.insert(0, part);
        parts.truncate(RECENT);
        std::fs::create_dir_all(&self.dir)?;
        let text = serde_json::to_string_pretty(&parts).map_err(std::io::Error::other)?;
        // Write beside it, then rename: a crash leaves the old list or the new one.
        let tmp = self.dir.join("recent.json.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, self.list_path())?;
        Ok(parts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(file: &str) -> Part {
        Part { file: file.into(), name: file.into(), part_number: None, description: None }
    }

    #[test]
    fn the_newest_part_is_first_and_kept_once() {
        let dir = std::env::temp_dir().join(format!("solidcraft-mcmaster-test-{}", std::process::id()));
        let lib = Library::new(&dir);
        assert!(lib.recent().is_empty());
        lib.remember(part("a.step")).unwrap();
        lib.remember(part("b.step")).unwrap();
        let parts = lib.remember(part("a.step")).unwrap();
        assert_eq!(parts.iter().map(|p| p.file.as_str()).collect::<Vec<_>>(), ["a.step", "b.step"]);
        for i in 0..RECENT + 3 {
            lib.remember(part(&format!("{i}.step"))).unwrap();
        }
        assert_eq!(lib.recent().len(), RECENT);
        std::fs::write(dir.join("ok.step"), "ISO-10303-21;").unwrap();
        assert_eq!(lib.path_of(&part("../ok.step")), Some(dir.join("ok.step")));
        assert_eq!(lib.path_of(&part("gone.step")), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
