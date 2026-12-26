//! Installing a plugin from a `.zip`. What the user reviews is read without unpacking the package:
//! its manifest and layout files come into memory, the rest is only listed or hashed. Once it is
//! approved the `.zip` is unpacked into a hidden folder beside the installed plugins, checked there
//! to be what was approved, and renamed into `plugins/<id>/`. A plugin already installed under that
//! id is replaced only when the caller says so.

use super::Manifest;
use craft_plugin::HostError;
use sha2::Digest as _;
use solidcraft_io::safe_zip;
use solidcraft_io::vfs::ReadSeek;
use std::io::Read as _;
use std::path::{Path, PathBuf};

/// From this size on, a `.zip`'s list of entries is read before the whole file is. Not a limit: a
/// plugin package of any size is read.
pub const LOOK_FIRST_BYTES: u64 = 80 << 20;

/// The `.zip` at `path`, of any size, open for reading. The error is the sentence to show. A large
/// file is first asked whether it is a plugin package at all, from the `.zip`'s list of entries alone, since a
/// large app or data `.zip` picked by mistake is the likelier case (#29468).
pub fn open_zip(path: &str) -> Result<Box<dyn ReadSeek + Send>, String> {
    if solidcraft_io::vfs::len(path).is_ok_and(|len| len > LOOK_FIRST_BYTES)
        && let Some(why) = not_a_package(path)
    {
        return Err(why);
    }
    solidcraft_io::vfs::open(path).map_err(|e| format!("could not read {path}: {e}"))
}

/// Why the file at `path` is no plugin package, when its list of entries shows that.
fn not_a_package(path: &str) -> Option<String> {
    let manifest = |name: &String| name == "plugin.json" || name.ends_with("/plugin.json");
    match solidcraft_io::vfs::with_reader(path, safe_zip::entry_names) {
        Ok(Err(safe_zip::Error::NotAZip(_))) => Some(format!("{path} is not a SolidCraft plugin package: it is not a .zip file")),
        Ok(Ok(names)) if !names.iter().any(manifest) => Some(format!("{path} is not a SolidCraft plugin package: the .zip has no plugin.json")),
        _ => None,
    }
}

/// Whether this build installs plugins from an address (`plugin.install` with `url`): false in the
/// Mac App Store build (the `mas` feature, issue #26091), where App Review guideline 2.5.2 bars
/// downloading code that adds features. A `.zip` the user picks installs in every build.
pub const NETWORK_INSTALLS: bool = !cfg!(feature = "mas");

/// The typed refusal of an install from an address in a build without them ([`NETWORK_INSTALLS`]).
pub fn network_install_refused() -> HostError {
    HostError::UnsupportedCapability {
        capability: "install_from_url".into(),
        reason: "this version installs plugins from a file only: download the plugin's .zip and pass its path".into(),
    }
}

/// Why a `.zip` was not installed.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum InstallError {
    #[error(transparent)]
    Archive(#[from] safe_zip::Error),
    #[error("the .zip has no plugin.json")]
    MissingManifest,
    #[error("the .zip must hold one plugin, at its top or in one folder")]
    NotOnePlugin,
    #[error("the .zip has no {0}, which plugin.json names")]
    MissingModule(String),
    #[error("the .zip has no {0}, which plugin.json names in themes")]
    MissingTheme(String),
    /// The module is missing and the .zip holds Rust sources: most likely the "Source code"
    /// archive that GitHub lists beside a release, not the plugin's own .zip (#16736).
    #[error(
        "the .zip has no {0}, which plugin.json names: it holds the plugin's source code. Install the plugin's own .zip from its release instead"
    )]
    SourceOnly(String),
    #[error("{0}")]
    Manifest(HostError),
    #[error("“{name}” {version} is already installed; confirm to replace it")]
    AlreadyInstalled { id: String, name: String, version: String },
    #[error("installing plugins needs the desktop app")]
    NoPluginsFolder,
    #[error("could not install the plugin: {0}")]
    Io(String),
    #[error(
        "the plugin needs {} on the disk, and {} is free",
        solidcraft_io::limits::describe(*needed),
        solidcraft_io::limits::describe(*free)
    )]
    DiskSpace { needed: u64, free: u64 },
    #[error("could not read `{file}`: {reason}")]
    Unreadable { file: String, reason: String },
    #[error("the package changed while it was installed; review it again")]
    Changed,
}

/// How much memory reading a text file may take for each of its bytes: a JSON value of two bytes
/// is some thirty in memory, an object with one more than ten times that.
pub(super) const TEXT_MEMORY: u64 = 128;

/// A file of a package: its path in the plugin's folder and the size its package states.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageFile {
    pub path: String,
    pub size: u64,
    /// The file as its package lists it, above the plugin's own folder.
    listed: safe_zip::Entry,
}

/// Where a package's files are read from, one at a time.
enum Source {
    Zip { archive: std::sync::Mutex<safe_zip::Archive<Shared>>, whole: Shared },
    Folder(PathBuf),
}

/// One open `.zip`, read by its archive and hashed whole: the same open file for both, so another
/// file moved to its path is never taken for it.
#[derive(Clone)]
struct Shared(std::sync::Arc<std::sync::Mutex<std::io::BufReader<Box<dyn ReadSeek + Send>>>>);

impl Shared {
    fn with<T>(&self, f: impl FnOnce(&mut std::io::BufReader<Box<dyn ReadSeek + Send>>) -> T) -> T {
        f(&mut self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
    }
    /// The SHA-256 of the whole file, read in pieces.
    fn sha256(&self) -> Result<String, InstallError> {
        let unreadable = |e: std::io::Error| InstallError::Archive(safe_zip::Error::NotAZip(e.to_string()));
        self.with(|file| {
            let size = std::io::Seek::seek(file, std::io::SeekFrom::End(0)).map_err(unreadable)?;
            std::io::Seek::rewind(file).map_err(unreadable)?;
            let mut hash = Hash::default();
            safe_zip::copy(file, &safe_zip::Entry::outside("the .zip".into(), size), &mut hash)?;
            std::io::Seek::rewind(file).map_err(unreadable)?;
            Ok(format!("{:x}", hash.0.finalize()))
        })
    }
}
impl std::io::Read for Shared {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        self.with(|file| file.read(out))
    }
}
impl std::io::Seek for Shared {
    fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
        self.with(|file| file.seek(to))
    }
}

/// A hash that files are streamed into.
#[derive(Default)]
struct Hash(sha2::Sha256);
impl std::io::Write for Hash {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A plugin package whose manifest is read and whose files are listed; nothing else of it is in
/// memory or on the disk.
pub struct Unpacked {
    pub manifest: Manifest,
    /// Hash of the exact manifest and component that will be published.
    pub approval: String,
    /// SHA-256 of the whole `.zip`, so an install can insist on exactly the archive that was
    /// reviewed: `approval` covers only the manifest and component, not the plugin's other files.
    pub archive: String,
    files: Vec<PackageFile>,
    /// `plugin.json` as it will be published: [`with_repository`] adds to the package's own.
    text: Vec<u8>,
    source: Source,
}

impl std::fmt::Debug for Unpacked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Unpacked").field("id", &self.manifest.id).field("approval", &self.approval).field("files", &self.files.len()).finish()
    }
}

impl Source {
    fn copy(&self, file: &PackageFile, out: &mut dyn std::io::Write) -> Result<(), InstallError> {
        match self {
            Source::Zip { archive, .. } => {
                archive.lock().unwrap_or_else(std::sync::PoisonError::into_inner).copy(&file.listed, out)?;
            }
            Source::Folder(root) => safe_zip::copy(&mut open_file(root, file)?, &file.listed, out)?,
        }
        Ok(())
    }
    /// The whole file, for work that takes up to `times` its size of memory.
    fn bytes(&self, file: &PackageFile, times: u64) -> Result<Vec<u8>, InstallError> {
        safe_zip::check_memory(&file.path, file.size.saturating_mul(times))?;
        let mut bytes = Vec::new();
        usize::try_from(file.size)
            .ok()
            .and_then(|size| bytes.try_reserve_exact(size).ok())
            .ok_or_else(|| safe_zip::Error::OutOfMemory { entry: file.path.clone(), bytes: file.size })?;
        self.copy(file, &mut bytes)?;
        Ok(bytes)
    }
    fn start(&self, file: &PackageFile, most: u64) -> Result<Vec<u8>, InstallError> {
        match self {
            Source::Zip { archive, .. } => Ok(archive.lock().unwrap_or_else(std::sync::PoisonError::into_inner).start(&file.listed, most)?),
            Source::Folder(root) => {
                let mut bytes = Vec::new();
                open_file(root, file)?.take(most).read_to_end(&mut bytes).map_err(|e| unreadable(file, &e))?;
                Ok(bytes)
            }
        }
    }
}

fn unreadable(file: &PackageFile, e: &std::io::Error) -> InstallError {
    InstallError::Unreadable { file: file.path.clone(), reason: e.to_string() }
}

fn open_file(root: &Path, file: &PackageFile) -> Result<std::fs::File, InstallError> {
    std::fs::File::open(root.join(&file.listed.path)).map_err(|e| unreadable(file, &e))
}

/// Finds a file of a package by its path in the plugin's folder.
fn find<'a>(files: &'a [PackageFile], path: &str) -> Option<&'a PackageFile> {
    files.iter().find(|f| f.path == path)
}

impl Unpacked {
    /// The package's files: their paths and the sizes the package states.
    pub fn files(&self) -> &[PackageFile] {
        &self.files
    }

    /// The whole of the file at `path`, when the free memory holds `times` its size.
    pub fn bytes(&self, path: &str, times: u64) -> Result<Vec<u8>, InstallError> {
        let file = find(&self.files, path).ok_or_else(|| InstallError::MissingModule(path.into()))?;
        if path == "plugin.json" { Ok(self.text.clone()) } else { self.source.bytes(file, times) }
    }

    /// A text file of the package, whole, with the memory to parse it.
    pub fn text(&self, path: &str) -> Result<Vec<u8>, InstallError> {
        self.bytes(path, TEXT_MEMORY)
    }

    /// What is wrong with the optional artwork, for the review: nothing is decoded, so a picture
    /// broken past its first bytes is found by [`Unpacked::swatch_warnings`] only.
    pub fn review_warnings(&self) -> Vec<String> {
        let Some(runtime) = &self.manifest.runtime else { return Vec::new() };
        craft_plugin::swatches::check_starts(&runtime.entries, |path| {
            let file = find(&self.files, path).ok_or_else(|| "not found in the package".to_string())?;
            self.source.start(file, craft_plugin::swatches::START).map_err(|e| e.to_string())
        })
    }

    /// Optional artwork never prevents installation. Decodes every picture the options name.
    pub fn swatch_warnings(&self) -> Vec<String> {
        let Some(runtime) = &self.manifest.runtime else { return Vec::new() };
        craft_plugin::swatches::check(
            &runtime.entries,
            |path| {
                let file = find(&self.files, path).ok_or_else(|| "not found in the package".to_string())?;
                self.source.bytes(file, 1).map_err(|e| e.to_string())
            },
            solidcraft_kernel::available_memory_bytes,
        )
        .warnings
    }

    /// Reads the theme and shader files, which the review only lists: a package whose theme is no
    /// theme or whose shader can never draw is refused. The app compiles a shader again when it
    /// draws.
    pub fn check_contents(&self) -> Result<(), InstallError> {
        for theme in &self.manifest.themes {
            craft_plugin::theme::check_file(&theme.id, &self.text(&theme.source)?).map_err(InstallError::Manifest)?;
        }
        for shader in &self.manifest.shaders {
            let bytes = self.text(&shader.source)?;
            let text = std::str::from_utf8(&bytes).map_err(|_| {
                InstallError::Manifest(HostError::InvalidManifest {
                    field: format!("shaders.{}", shader.id),
                    reason: format!("{} is not UTF-8 text", shader.source),
                })
            })?;
            craft_plugin::shader::compile(shader, text).map_err(InstallError::Manifest)?;
        }
        Ok(())
    }
}

static WRITE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Held while a package is written to or deleted from the plugins folder (an install's write and its
/// stored approvals, a removal's delete), so two writes never overlap: a job the app gave up on can
/// still be writing when the next one starts. Reading and checking a package takes no part in it, so a
/// worker stuck in a read holds nothing. A holder that panicked leaves nothing locked.
pub fn write_lock() -> std::sync::MutexGuard<'static, ()> {
    WRITE_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Files a desktop zip tool adds that are not part of the plugin.
fn is_junk(path: &str) -> bool {
    path.starts_with("__MACOSX/") || path.rsplit('/').next().is_some_and(|name| name == ".DS_Store" || name == "Thumbs.db")
}

/// Checks the `.zip` that `zip` reads: one plugin (`plugin.json` and its module) at the top or in
/// one top-level folder, a manifest the host accepts, safe paths, and every file the manifest needs.
/// No file is unpacked but the manifest and its layouts; the component is hashed as it streams past.
pub fn open(zip: Box<dyn ReadSeek + Send>) -> Result<Unpacked, InstallError> {
    let whole = Shared(std::sync::Arc::new(std::sync::Mutex::new(std::io::BufReader::new(zip))));
    let hash = whole.sha256()?;
    let archive = safe_zip::Archive::open(whole.clone())?;
    let files = archive.entries().to_vec();
    described(Source::Zip { archive: std::sync::Mutex::new(archive), whole }, files, hash, None)
}

/// [`open`] of a `.zip` held in memory.
pub fn unpack(zip: &[u8]) -> Result<Unpacked, InstallError> {
    open(Box::new(std::io::Cursor::new(zip.to_vec())))
}

/// The same checks of a package folder's `files`, their paths relative to `root` and already
/// checked: `plugin check` reads a folder as it would the `.zip` of it.
pub fn open_folder(root: &Path, files: Vec<safe_zip::Entry>) -> Result<Unpacked, InstallError> {
    described(Source::Folder(root.to_path_buf()), files, String::new(), None)
}

/// Reads the manifest of the package `source` holds and checks that the files it needs are listed.
/// `text` stands in for the package's own `plugin.json`.
fn described(source: Source, listed: Vec<safe_zip::Entry>, archive: String, text: Option<Vec<u8>>) -> Result<Unpacked, InstallError> {
    let listed: Vec<_> = listed.into_iter().filter(|f| !is_junk(&f.path)).collect();
    let manifests: Vec<&str> =
        listed.iter().filter(|f| f.path == "plugin.json" || f.path.ends_with("/plugin.json")).map(|f| f.path.as_str()).collect();
    let prefix = match manifests.as_slice() {
        [] => return Err(InstallError::MissingManifest),
        ["plugin.json"] => "",
        [one] => match one.strip_suffix("plugin.json") {
            Some(folder) if folder.matches('/').count() == 1 => folder,
            _ => return Err(InstallError::NotOnePlugin),
        },
        _ => return Err(InstallError::NotOnePlugin),
    }
    .to_string();
    // Everything belongs to that one plugin.
    let files = listed
        .into_iter()
        .map(|f| f.path.strip_prefix(&prefix).map(str::to_string).map(|path| PackageFile { path, size: f.size, listed: f }))
        .collect::<Option<Vec<_>>>()
        .ok_or(InstallError::NotOnePlugin)?;
    let text = match text {
        Some(text) => text,
        None => source.bytes(find(&files, "plugin.json").ok_or(InstallError::MissingManifest)?, TEXT_MEMORY)?,
    };
    // The folder it installs to is its id: the parser checks the id itself.
    let id = serde_json::from_slice::<serde_json::Value>(craft_plugin::without_byte_order_mark(&text))
        .ok()
        .and_then(|v| v.get("id").and_then(serde_json::Value::as_str).map(str::to_string))
        .unwrap_or_default();
    let manifest = craft_plugin::parse_manifest_with_layouts(&text, &id, "SolidCraft", env!("CARGO_PKG_VERSION"), |file| {
        let listed = find(&files, file).ok_or_else(|| super::layout_file_error(file, "file not found in the package"))?;
        source.bytes(listed, TEXT_MEMORY).map_err(|e| super::layout_file_error(file, &e.to_string()))
    })
    .map_err(crate::EngineError::from)
    .and_then(super::validate_manifest)
    .map_err(|e| match e {
        crate::EngineError::Plugin(e) => InstallError::Manifest(e),
        e => InstallError::Manifest(HostError::InvalidManifest { field: "manifest".into(), reason: e.to_string() }),
    })?;
    let mut approval = super::approval_of(&text, &manifest);
    if let Some(runtime) = &manifest.runtime {
        let Some(module) = find(&files, &runtime.module) else {
            let source = files.iter().any(|f| f.path == "Cargo.toml" || f.path.ends_with(".rs"));
            let module = runtime.module.clone();
            return Err(if source { InstallError::SourceOnly(module) } else { InstallError::MissingModule(module) });
        };
        check_named(&manifest, &files)?;
        let mut hash = Hash(approval);
        source.copy(module, &mut hash)?;
        approval = hash.0;
    } else {
        check_named(&manifest, &files)?;
    }
    Ok(Unpacked { approval: format!("{:x}", approval.finalize()), manifest, archive, files, text, source })
}

/// The theme and shader files the manifest names are in the package.
fn check_named(manifest: &Manifest, files: &[PackageFile]) -> Result<(), InstallError> {
    let missing = |name: &String| find(files, name).is_none();
    if let Some(theme) = manifest.themes.iter().find(|theme| missing(&theme.source)) {
        return Err(InstallError::MissingTheme(theme.source.clone()));
    }
    // A texture the person chooses may ship no file at all.
    let named = manifest.shaders.iter().flat_map(|s| std::iter::once(&s.source).chain(s.textures.iter().filter_map(|t| t.file.as_ref())));
    match named.into_iter().find(|name| missing(name)) {
        Some(name) => Err(InstallError::MissingModule(name.clone())),
        None => Ok(()),
    }
}

/// Record the reviewed source for subsequent updates, binding approvals to the published manifest.
/// A package naming another repository is refused instead of silently changing its update source.
pub fn with_repository(plugin: Unpacked, repository: &str) -> Result<Unpacked, InstallError> {
    if let Some(updates) = &plugin.manifest.updates {
        if !updates.github.eq_ignore_ascii_case(repository) {
            return Err(InstallError::Manifest(HostError::InvalidInput {
                field: "url".into(),
                reason: "the package names a different GitHub repository for updates".into(),
            }));
        }
        return Ok(plugin);
    }
    let mut manifest: serde_json::Value =
        serde_json::from_slice(craft_plugin::without_byte_order_mark(&plugin.text)).map_err(|e| InstallError::Io(e.to_string()))?;
    let fields = manifest.as_object_mut().ok_or(InstallError::MissingManifest)?;
    fields.insert("updates".into(), serde_json::json!({"github": repository}));
    let text = serde_json::to_vec(&manifest).map_err(|e| InstallError::Io(e.to_string()))?;
    described(plugin.source, plugin.files.into_iter().map(|f| f.listed).collect(), plugin.archive, Some(text))
}

/// The installed plugin of this id: its name and version, if its folder holds a readable manifest.
#[cfg(not(target_arch = "wasm32"))]
pub fn installed(plugins: &Path, id: &str) -> Option<(String, String)> {
    let folder = plugins.join(id);
    if !folder.exists() {
        return None;
    }
    let text = craft_plugin::read_file_all(&folder.join("plugin.json")).ok();
    Some(match text.and_then(|t| super::parse_package_manifest(&t, id, &folder).ok()) {
        Some(m) => (m.name, m.version),
        None => (id.to_string(), String::new()),
    })
}

/// [`install_locked`] under the write lock.
#[cfg(not(target_arch = "wasm32"))]
pub fn install(plugin: &Unpacked, plugins: &Path, replace: bool) -> Result<PathBuf, InstallError> {
    let _write = write_lock();
    install_locked(plugin, plugins, replace)
}

/// Whether `e` is Windows refusing to rename or remove a folder because something inside it is open
/// for a moment: `ERROR_ACCESS_DENIED` (5) or `ERROR_SHARING_VIOLATION` (32). Windows refuses to rename
/// a folder while any file or folder in it has an open handle, even one that allows deleting. The
/// app's plugin-folder watcher, the plugins scan, an antivirus or the search indexer each open files
/// there briefly (#23591).
#[cfg(not(target_arch = "wasm32"))]
fn held_for_a_moment(e: &std::io::Error) -> bool {
    cfg!(windows) && matches!(e.raw_os_error(), Some(5 | 32))
}

/// Runs `op` until it succeeds, it fails for another reason than `held`, or `tries` attempts have
/// failed, waiting `pause` between attempts. Returns the last result.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn retry_while_held(
    mut op: impl FnMut() -> std::io::Result<()>,
    held: impl Fn(&std::io::Error) -> bool,
    tries: u32,
    pause: std::time::Duration,
) -> std::io::Result<()> {
    let mut attempt = 1;
    loop {
        match op() {
            Err(e) if held(&e) && attempt < tries => {
                attempt += 1;
                std::thread::sleep(pause);
            }
            done => return done,
        }
    }
}

/// How long a rename or a removal in the plugins folder waits for a file that is open for a moment:
/// 40 attempts 50 ms apart, about 2 s.
#[cfg(not(target_arch = "wasm32"))]
const HELD_TRIES: u32 = 40;
#[cfg(not(target_arch = "wasm32"))]
const HELD_PAUSE: std::time::Duration = std::time::Duration::from_millis(50);

#[cfg(not(target_arch = "wasm32"))]
fn rename_when_free(from: &Path, to: &Path) -> std::io::Result<()> {
    retry_while_held(|| std::fs::rename(from, to), held_for_a_moment, HELD_TRIES, HELD_PAUSE)
}

/// Writes `plugin` to `plugins/<id>/`. An installed plugin of that id is replaced only when
/// `replace`; the old folder is kept until the new one is in place. The caller holds [`write_lock`].
#[cfg(not(target_arch = "wasm32"))]
pub fn install_locked(plugin: &Unpacked, plugins: &Path, replace: bool) -> Result<PathBuf, InstallError> {
    let io = |e: std::io::Error| InstallError::Io(e.to_string());
    let id = &plugin.manifest.id;
    let target = plugins.join(id);
    if !replace && let Some((name, version)) = installed(plugins, id) {
        return Err(InstallError::AlreadyInstalled { id: id.clone(), name, version });
    }
    // Preflight logical destinations before the staging folder writes or a replacement deletes.
    // Checking only the plugin folder would bypass a scoped caller's hidden-file restrictions.
    for path in std::iter::once(target.clone()).chain(plugin.files.iter().map(|file| target.join(&file.path))) {
        solidcraft_io::vfs::check_new(&path.to_string_lossy()).map_err(|e| InstallError::Io(e.to_string()))?;
    }
    if target.exists() {
        super::package::check_remove_tree(&target).map_err(|e| InstallError::Io(e.to_string()))?;
    }
    let needed = plugin.files.iter().fold(0u64, |sum, file| sum.saturating_add(file.size));
    if let Some(free) = solidcraft_io::disk_space::free_disk_bytes(plugins)
        && needed > free
    {
        return Err(InstallError::DiskSpace { needed, free });
    }
    std::fs::create_dir_all(plugins).map_err(io)?;
    // A hidden name: the plugins list skips it while it is written.
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default();
    let staging = plugins.join(format!(".install-{id}-{}-{stamp}", std::process::id()));
    std::fs::create_dir(&staging).map_err(io)?;
    let ready = unpack_to(plugin, &staging).and_then(|()| {
        // From here on the installed folder changes: Cancel comes too late, or it stops this now.
        if solidcraft_kernel::watch::current().is_some_and(|watch| !watch.begin_commit()) {
            return Err(safe_zip::Error::Cancelled.into());
        }
        Ok(())
    });
    if let Err(e) = ready {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(e);
    }
    // Each step names the folder it could not move, so a refusal says where it happened.
    let step = |what: &str, folder: &Path, e: std::io::Error| InstallError::Io(format!("{what} ({}): {e}", folder.display()));
    let old = target.exists().then(|| plugins.join(format!(".replaced-{id}-{}-{stamp}", std::process::id())));
    if let Some(old) = &old
        && let Err(e) = rename_when_free(&target, old)
    {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(step("could not move the installed plugin aside", &target, e));
    }
    if let Err(e) = rename_when_free(&staging, &target) {
        if let Some(old) = &old {
            let _ = rename_when_free(old, &target);
        }
        let _ = std::fs::remove_dir_all(&staging);
        return Err(step("could not move the new plugin into place", &target, e));
    }
    if let Some(old) = old {
        let _ = retry_while_held(|| std::fs::remove_dir_all(&old), held_for_a_moment, HELD_TRIES, HELD_PAUSE);
    }
    Ok(target)
}

/// Unpacks `plugin` into the empty folder `staging`, one piece at a time, and checks that what lies
/// there is the approved package and can be used.
#[cfg(not(target_arch = "wasm32"))]
fn unpack_to(plugin: &Unpacked, staging: &Path) -> Result<(), InstallError> {
    let unwritten = |file: &PackageFile, e: &std::io::Error| InstallError::Io(format!("{}: {e}", file.path));
    let mut written = Vec::new();
    for file in &plugin.files {
        let path = staging.join(&file.path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| unwritten(file, &e))?;
        }
        let mut out = std::fs::OpenOptions::new().write(true).create_new(true).open(&path).map_err(|e| unwritten(file, &e))?;
        let size = if file.path == "plugin.json" {
            std::io::Write::write_all(&mut out, &plugin.text).map_err(|e| unwritten(file, &e))?;
            plugin.text.len() as u64
        } else {
            plugin.source.copy(file, &mut out)?;
            file.size
        };
        written.push(safe_zip::Entry::outside(file.path.clone(), size));
    }
    let staged = open_folder(staging, written)?;
    let same_archive = match &plugin.source {
        Source::Zip { whole, .. } => whole.sha256()? == plugin.archive,
        Source::Folder(_) => true,
    };
    if staged.approval != plugin.approval || !same_archive {
        return Err(InstallError::Changed);
    }
    staged.check_contents()
}
