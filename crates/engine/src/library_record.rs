//! What an installed parts library says about itself: a small record that the installer writes
//! beside the unpacked files, and that inserting a file from the library reads to note where the
//! part came from (`solidcraft_doc::part_origin`).
//!
//! The record is read as untrusted text, as anything else on the disk is: it is small, it must name
//! the folder it lies in, and one with a value an origin can't have gives no origin. No failure
//! here stops an insertion.

use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use solidcraft_doc::part_origin::{self, PartOrigin};

/// The record's name, beside the unpacked files in `<libraries>/<id>/<version>`. The leading dot
/// keeps it out of the Parts Library panel.
pub const FILE_NAME: &str = ".solidcraft-library.json";
/// The most bytes a record may have.
const MAX_BYTES: usize = 16 << 10;

/// Where a library's files were published, as the index it was installed from states it. What the
/// index doesn't state is left out.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryRecord {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    /// The SHA-256 of the archive it was unpacked from.
    pub zip_sha256: String,
}

impl LibraryRecord {
    /// The record as the installer saves it. A stated text that an origin can't hold is left out,
    /// so one odd text doesn't cost the rest.
    pub fn to_json(&self) -> serde_json::Result<Vec<u8>> {
        let mut record = self.clone();
        for text in [&mut record.name, &mut record.author, &mut record.license, &mut record.repository, &mut record.tag] {
            if text.as_ref().is_some_and(|t| !part_origin::is_text(t)) {
                *text = None;
            }
        }
        serde_json::to_vec_pretty(&record)
    }
}

#[cfg(test)]
thread_local! {
    /// Where this test's thread has its libraries, in place of the user's data folder.
    pub(crate) static TEST_ROOT: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// Where parts libraries are installed: `<data>/parts-libraries`, one folder per library and
/// version.
pub fn root() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(root) = TEST_ROOT.with_borrow(Clone::clone) {
        return Some(root);
    }
    crate::recovery::data_dir().map(|d| d.join("parts-libraries"))
}

/// The origin of `file`, whose bytes are `bytes`, when it lies in an installed library that has a
/// record; `None` for any other file.
pub fn origin_of(file: &Path, bytes: &[u8]) -> Option<PartOrigin> {
    origin_in(&root()?, file, bytes)
}

/// [`origin_of`] with the libraries installed under `root`.
pub fn origin_in(root: &Path, file: &Path, bytes: &[u8]) -> Option<PartOrigin> {
    let as_given = file.strip_prefix(root).ok().map(Path::to_path_buf);
    // The same place written another way: through a link, or in other letter case.
    let resolved = || {
        let real = |p: &Path| std::fs::canonicalize(p).ok();
        real(file)?.strip_prefix(real(root)?).ok().map(Path::to_path_buf)
    };
    let place = |relative: &Path| {
        let names = relative.components().map(|c| match c {
            Component::Normal(name) => name.to_str(),
            _ => None,
        });
        let names = names.collect::<Option<Vec<&str>>>()?;
        let [id, version, inside @ ..] = names.as_slice() else { return None };
        let record = read(root, id, version)?;
        PartOrigin {
            library: record.id,
            name: record.name,
            version: record.version,
            author: record.author,
            license: record.license,
            repository: record.repository,
            tag: record.tag,
            file: inside.join("/"),
            sha256: solidcraft_doc::DesignLink::file_digest(bytes),
        }
        .checked()
    };
    as_given.and_then(|p| place(&p)).or_else(|| place(&resolved()?))
}

/// The record of library `id` at `version`, when it has one that names that library and version.
fn read(root: &Path, id: &str, version: &str) -> Option<LibraryRecord> {
    let path = root.join(id).join(version).join(FILE_NAME);
    // Read as a library's file: whoever may insert the part may know where it came from, although
    // the record's own name is a hidden one.
    let bytes = solidcraft_io::vfs::read_in_library(path.to_str()?, &[root.to_path_buf()], &["json"], MAX_BYTES)?.ok()?;
    let record: LibraryRecord = serde_json::from_slice(&bytes).ok()?;
    (record.id == id && record.version == version).then_some(record)
}
