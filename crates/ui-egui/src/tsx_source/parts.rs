//! Only exact, explicitly selected file names may be sent to code.apply.
//! Never search a source directory for missing parts or retain a previous grant.
use solidcraft_engine::{io as design_io, solid_code};
use std::collections::BTreeMap;
use std::io;
use std::path::Path;

#[derive(Clone, Debug, Default)]
pub(crate) struct Parts(BTreeMap<String, String>);

impl Parts {
    /// Called on the revision worker. Incomplete source must still open in
    /// the editor; code.apply will report any malformed link when built.
    pub(crate) fn index(text: &str) -> Self {
        if !solid_code::is_history(text) {
            return Self::default();
        }
        let Ok(history) = solid_code::parse_history(text) else { return Self::default() };
        let Some(links) = history.document["links"].as_object() else { return Self::default() };
        let mut map = BTreeMap::new();
        for link in links.values() {
            let (Some(name), Some(digest)) = (link["path"].as_str(), link["file_sha256"].as_str()) else { return Self::default() };
            if name.contains([':', '/', '\\'])
                || name.chars().any(char::is_control)
                || !Path::new(name).extension().is_some_and(|e| e.eq_ignore_ascii_case("sc") || e.eq_ignore_ascii_case("scprt"))
                || !digest.strip_prefix("content-v1:").is_some_and(|d| d.len() == 64 && d.bytes().all(|b| b.is_ascii_hexdigit()))
                || map.insert(name.to_owned(), digest.to_owned()).is_some_and(|previous| previous != digest)
            {
                return Self::default();
            }
        }
        Self(map)
    }

    pub(crate) fn count(&self) -> usize {
        self.0.len()
    }

    /// No filesystem work here. Also used on the window thread to decide
    /// whether another selection is needed for parts in different folders.
    pub(crate) fn selected(&self, paths: &[String]) -> Option<BTreeMap<String, String>> {
        let mut map = BTreeMap::new();
        for path in paths {
            let file = Path::new(path);
            let key = file.file_name()?.to_str()?;
            if !file.is_absolute()
                || design_io::vfs::remote(path).is_some()
                || !self.0.contains_key(key)
                || map.insert(key.to_owned(), path.clone()).is_some()
            {
                return None;
            }
        }
        Some(map)
    }

    /// The engine checks each digest before building the part. Check them
    /// again before publication in case a long assembly build raced a save.
    pub(crate) fn verify(&self, assets: &BTreeMap<String, String>) -> io::Result<()> {
        for (name, digest) in &self.0 {
            let path = assets.get(name).ok_or_else(|| io::Error::other("Missing part selection"))?;
            let bytes = design_io::vfs::read_design_path(path, None, design_io::limits::max_design_bytes())?;
            let actual = design_io::design_content_sha256(&bytes).map_err(io::Error::other)?;
            if digest.strip_prefix("content-v1:") != Some(actual.as_str()) {
                return Err(io::Error::other(format!("{name} changed while the assembly was being built")));
            }
        }
        Ok(())
    }
}
