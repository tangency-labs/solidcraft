//! The other files a STEP file may take its parts from: those in its own folder and below it, or
//! those in the archive it came in. Names in a file are untrusted: nothing outside is opened, by
//! a path or by a link in the folder, and nothing on a network.

use std::borrow::Cow;
use std::path::Path;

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
                let folder = Path::new(file).parent().filter(|f| !f.as_os_str().is_empty()).unwrap_or(Path::new("."));
                let path = folder.join(below);
                let named = path.to_string_lossy();
                let failed = |e: std::io::Error| match e.kind() {
                    std::io::ErrorKind::NotFound => (Refused::Missing, None),
                    _ => (Refused::Broken, Some(e.to_string())),
                };
                // As any other path a file names, and what an agent may not read stays refused.
                vfs::check_design_path(&named, Some(file)).map_err(failed)?;
                // A link in the folder can lead out of it. The file the links lead to now is the one
                // that is read, so a link changed after this check changes nothing.
                #[cfg(not(target_arch = "wasm32"))]
                let found = {
                    let folder = vfs::canonicalize(&folder.to_string_lossy()).map_err(failed)?;
                    let found = vfs::canonicalize(&named).map_err(failed)?;
                    if !found.starts_with(folder) {
                        return Err((Refused::Outside, Some("a link to a file outside the folder".into())));
                    }
                    found
                };
                #[cfg(target_arch = "wasm32")]
                let found = &path;
                let Some(found) = found.to_str() else {
                    return Err((Refused::Broken, Some("its path is not Unicode text".into())));
                };
                limits::read(found, limits::Kind::Step).map(Cow::Owned).map_err(failed)
            }
        }
    }
}
