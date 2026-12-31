//! The other files a STEP file may take its parts from: those in its own folder and below it, or
//! those in the archive it came in. Names in a file are untrusted: nothing outside is opened, by
//! a path or by a link in the folder, and nothing on a network.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use crate::{limits, step_package::Package, vfs};

/// Where the files beside a STEP file are.
#[derive(Clone, Copy, Debug)]
pub enum Files<'a> {
    /// In the folder of this file on the disk.
    Beside(&'a str),
    /// In the archive the file came in.
    Packed(&'a Package),
    /// There are none: only the file itself is at hand.
    None,
}

/// A file on the disk that was asked for, and its time and size then: `None` when it was not there, or
/// where no times are kept.
pub type Asked = (PathBuf, Option<(std::time::SystemTime, u64)>);

/// Why a file is not read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Refused {
    Missing,
    Outside,
    Broken,
}

impl<'a> Files<'a> {
    /// The path of the STEP file itself as [`Self::read`] takes one: in the archive, or its bare
    /// name in the folder.
    pub fn main_file(&self) -> String {
        match self {
            Self::Beside(file) => Path::new(file).file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default(),
            Self::Packed(package) => package.root.clone(),
            Self::None => String::new(),
        }
    }

    /// Where [`Self::read`] looks on the disk for `below`, and what is there now. `None` in an archive.
    pub fn on_disk(&self, below: &str) -> Option<Asked> {
        let Self::Beside(file) = self else { return None };
        let path = folder_of(file).join(below);
        let stamp = vfs::design_path_stamp(&path.to_string_lossy(), Some(file));
        Some((path, stamp))
    }

    /// The bytes of the file at `below`, a path [`crate::safe_zip::checked_path`] made, below the
    /// folder or in the archive.
    ///
    /// # Errors
    /// Why it was not read, with what is known of it.
    pub fn read(&self, below: &str) -> Result<Cow<'a, [u8]>, (Refused, Option<String>)> {
        match self {
            Self::Packed(package) => package.file(below).map(Cow::Borrowed).ok_or((Refused::Missing, None)),
            Self::None => Err((Refused::Missing, None)),
            Self::Beside(file) => {
                let folder = folder_of(file);
                let path = folder.join(below);
                let named = path.to_string_lossy();
                let failed = |e: std::io::Error| match e.kind() {
                    std::io::ErrorKind::NotFound => (Refused::Missing, None),
                    _ => (Refused::Broken, Some(e.to_string())),
                };
                // As any other path a file names, and what an agent may not read stays refused.
                vfs::check_design_path(&named, Some(file)).map_err(failed)?;
                #[cfg(not(target_arch = "wasm32"))]
                let read = {
                    let folder = vfs::canonicalize(&folder.to_string_lossy()).map_err(failed)?;
                    let found = vfs::canonicalize(&named).map_err(failed)?;
                    let Ok(inside) = found.strip_prefix(&folder) else {
                        return Err((Refused::Outside, Some("a link to a file outside the folder".into())));
                    };
                    vfs::check(&found.to_string_lossy()).and_then(|()| read_inside(&folder, inside))
                };
                #[cfg(target_arch = "wasm32")]
                let read = limits::read(&named, limits::Kind::Step);
                read.map(Cow::Owned).map_err(failed)
            }
        }
    }
}

fn folder_of(file: &str) -> &Path {
    Path::new(file).parent().filter(|f| !f.as_os_str().is_empty()).unwrap_or(Path::new("."))
}

/// The bytes of the regular file `inside`, a path below `folder`. The file is opened from the folder,
/// so no link on the way leads out of it.
#[cfg(not(target_arch = "wasm32"))]
fn read_inside(folder: &Path, inside: &Path) -> std::io::Result<Vec<u8>> {
    use std::io::{Error, ErrorKind, Read as _};
    let kind = limits::Kind::Step;
    let usable = |meta: cap_std::fs::Metadata| {
        if !meta.is_file() {
            return Err(Error::new(ErrorKind::InvalidInput, "not a regular file"));
        }
        limits::check(kind, meta.len()).map_err(|e| Error::new(ErrorKind::InvalidData, e))?;
        Ok(meta.len())
    };
    let folder = cap_std::fs::Dir::open_ambient_dir(folder, cap_std::ambient_authority())?;
    // Before it is opened too: opening a pipe waits for a writer.
    usable(folder.metadata(inside)?)?;
    let file = folder.open(inside)?;
    let len = usable(file.metadata()?)?;
    let mut bytes = Vec::with_capacity(len.min(16 << 20) as usize);
    // One more byte than allowed tells a file that grew over the limit.
    file.take(kind.limit().saturating_add(1)).read_to_end(&mut bytes).inspect_err(vfs::unread)?;
    limits::check(kind, bytes.len() as u64).map_err(|e| Error::new(ErrorKind::InvalidData, e))?;
    Ok(bytes)
}

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_read_from_its_folder_and_not_from_outside() {
        let outer = tempfile::tempdir().unwrap();
        let folder = outer.path().join("in");
        std::fs::create_dir_all(folder.join("sub")).unwrap();
        std::fs::write(folder.join("sub/part.stp"), "part").unwrap();
        std::fs::write(outer.path().join("part.stp"), "outside").unwrap();
        assert_eq!(read_inside(&folder, Path::new("sub/part.stp")).unwrap(), b"part");
        std::os::unix::fs::symlink(outer.path().join("part.stp"), folder.join("file.stp")).unwrap();
        std::os::unix::fs::symlink(outer.path(), folder.join("way")).unwrap();
        for inside in ["file.stp", "way/part.stp", "../part.stp", "sub", "none.stp"] {
            assert!(read_inside(&folder, Path::new(inside)).is_err(), "{inside}");
        }
    }
}
