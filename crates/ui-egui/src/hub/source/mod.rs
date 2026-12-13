//! Data sources: where a hub project's folders and files come from.
//!
//! A source type ([`SourceType`]) is one kind of storage: a folder on this computer or a share,
//! the Workshop's listing, and later a Git repository, an S3 bucket or a NAS. It names the settings
//! a project of its kind needs ([`Field`]) and makes the [`Source`] that reads and changes one
//! project. Adding a kind of storage is one new file in this folder and one row in [`TYPES`]:
//! `docs/hub-sources.md` walks through it.
//!
//! The panel never touches storage itself. It reads the project's [`Tree`] from
//! [`Source::scan`] and asks the source for every change, on a worker thread, then reads the
//! project again. What a source can do is in its [`Caps`]; the panel hides or greys out the rest.

pub mod context;
pub mod folder;
pub mod workshop;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub use context::SourceContext;

use super::tree::Tree;

/// Every kind of data source, in the order the hub's settings offer them.
pub static TYPES: &[&dyn SourceType] = &[&folder::FolderType, &workshop::WorkshopType];

/// The source type with id `id`.
pub fn source_type(id: &str) -> Option<&'static dyn SourceType> {
    TYPES.iter().copied().find(|t| t.id() == id)
}

/// What a source can do. The panel offers only what its source can.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Caps {
    /// New folders, renames, moves, copies, deletes and added files.
    pub write: bool,
    /// It keeps versions of a design. No source does yet: versioning is still being decided, and
    /// the panel shows its version controls disabled until a source turns this on.
    pub versions: bool,
    /// Its files can differ from another copy (sent, received): the panel shows sync marks.
    pub sync_remote: bool,
    /// It finds the designs and files an assembly uses.
    pub uses: bool,
    /// It finds the drawings of a design.
    pub drawings: bool,
}

/// Why a source could not do what it was asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceError {
    /// The source does not change its project.
    ReadOnly,
    /// The setting `0` is missing or unusable.
    Setting(String),
    /// Nothing is there (a folder that is gone, an item no longer listed).
    NotFound(String),
    /// Something of that name is there already.
    Exists(String),
    /// The disk or network failed.
    Io(String),
    /// The source refused it, for the reason given.
    Refused(String),
}

impl std::fmt::Display for SourceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SourceError::ReadOnly => f.write_str(tr!("hub.read_only")),
            SourceError::Setting(key) => f.write_str(&tr!("hub.error_setting", key = key)),
            SourceError::NotFound(what) => f.write_str(&tr!("hub.error_not_found", what = what)),
            SourceError::Exists(what) => f.write_str(&tr!("hub.error_exists", what = what)),
            SourceError::Io(why) | SourceError::Refused(why) => f.write_str(why),
        }
    }
}

impl From<std::io::Error> for SourceError {
    fn from(e: std::io::Error) -> Self {
        SourceError::Io(e.to_string())
    }
}

/// A file made ready to open or insert.
#[derive(Clone, Debug)]
pub enum Fetched {
    /// A file on this computer (or a share it can reach), opened in place.
    Local(PathBuf),
    /// A Workshop item: it goes through the Workshop's own question, download and checks.
    Workshop(Box<crate::workshop::index::Resolved>),
}

/// What to do when a file being added has the name of one already there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Conflict {
    /// Refuse with [`SourceError::Exists`].
    #[default]
    Refuse,
    Replace,
}

/// One project's storage. Every call may be slow (a share, the network): the panel makes them on
/// worker threads, never on the window's.
pub trait Source: Send + Sync {
    fn caps(&self) -> Caps;

    /// Read the whole project: its folders and files, with what the source knows of each.
    fn scan(&self) -> Result<Tree, SourceError>;

    /// Make the file at `location` ready to open or insert.
    fn fetch(&self, location: &str) -> Result<Fetched, SourceError>;

    /// The folder on this computer the project lives in, when it is one: the panel then saves the
    /// open design straight into it.
    fn local_root(&self) -> Option<PathBuf> {
        None
    }

    /// Make a folder `name` in `parent` (`None`: the top); give its location.
    fn create_folder(&self, parent: Option<&str>, name: &str) -> Result<String, SourceError> {
        let _ = (parent, name);
        Err(SourceError::ReadOnly)
    }

    /// Give `location` a new name (a file keeps its extension); give its new location.
    fn rename(&self, location: &str, name: &str) -> Result<String, SourceError> {
        let _ = (location, name);
        Err(SourceError::ReadOnly)
    }

    /// Move `location` into folder `to`; give its new location.
    fn move_to(&self, location: &str, to: Option<&str>) -> Result<String, SourceError> {
        let _ = (location, to);
        Err(SourceError::ReadOnly)
    }

    /// Copy `location` (a folder with all it holds) into `to` under a free name; give the copy's
    /// location.
    fn copy(&self, location: &str, to: Option<&str>) -> Result<String, SourceError> {
        let _ = (location, to);
        Err(SourceError::ReadOnly)
    }

    /// Delete `location` for good, a folder with all it holds.
    fn delete(&self, location: &str) -> Result<(), SourceError> {
        let _ = location;
        Err(SourceError::ReadOnly)
    }

    /// Write the local file `from` at `relative` (`/`-separated, folders made as needed) under
    /// folder `folder`; give the new file's location.
    fn write_file(&self, folder: Option<&str>, relative: &str, from: &Path, conflict: Conflict) -> Result<String, SourceError> {
        let _ = (folder, relative, from, conflict);
        Err(SourceError::ReadOnly)
    }

    /// Whether a file is at `relative` under `folder` (for the copy summary's conflicts).
    fn exists(&self, folder: Option<&str>, relative: &str) -> bool {
        let _ = (folder, relative);
        false
    }
}

/// How a setting is entered in the hub's settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldKind {
    /// A folder, typed or picked with the system's dialog.
    Folder,
    Text,
    /// Kept in the system keychain, never in the preferences; shown as dots.
    Secret,
}

/// One setting a source type needs.
#[derive(Clone, Copy, Debug)]
pub struct Field {
    /// The key in [`super::config::ProjectConfig::settings`] (or the keychain, for a secret).
    pub key: &'static str,
    pub label: fn() -> &'static str,
    pub kind: FieldKind,
    pub required: bool,
}

/// One kind of data source.
pub trait SourceType: Sync {
    /// Stable id kept in the preferences.
    fn id(&self) -> &'static str;
    /// Its name in the hub's settings.
    fn label(&self) -> &'static str;
    /// An icon of the kit.
    fn icon(&self) -> &'static str;
    /// The settings a project of this kind needs.
    fn fields(&self) -> &'static [Field];
    /// Whether this build can use it (a folder needs a file system: not in the browser).
    fn available(&self) -> bool;
    /// Whether the settings window offers to add a project of this kind. A kind that arrives
    /// another way (the Workshop, from a link in the browser) says no.
    fn offered(&self) -> bool {
        true
    }
    /// The name a new project of this kind takes from its settings.
    fn default_name(&self, settings: &BTreeMap<String, String>) -> String;
    /// Make the source for a project with these settings.
    fn create(&self, settings: &BTreeMap<String, String>, context: &SourceContext) -> Result<Arc<dyn Source>, SourceError>;
}
