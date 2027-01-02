//! One-click updates (docs/book/src/guide/updates.md): download the package that fits this
//! installation, verify it, and put it in place.
//!
//! Verification is never skipped. The package's SHA-256 must match the release's
//! `SHA256SUMS.txt`, fetched over HTTPS from the same release. When SolidCraft is built with an
//! update signing key ([`PUBLIC_KEY`]), `SHA256SUMS.txt.minisig` must also be a valid minisign
//! signature by that key whose trusted comment names the release, so a compromised download host
//! alone can't push a package. Anything that doesn't verify is deleted and nothing is replaced.
//!
//! What "put in place" means per installation:
//! - AppImage: the new AppImage is written next to the old one and renamed over it (atomic on
//!   one file system; the running copy keeps its old inode), then SolidCraft offers a restart.
//! - Windows installer: the `.msi` uses `msiexec /i … /passive REBOOT=ReallySuppress`
//!   as SolidCraft exits, preventing an unattended system restart (#18774). A "just for me"
//!   install adds `ALLUSERS=2 MSIINSTALLPERUSER=1`, so the update stays in the user's own context.
//! - Windows portable `.zip` / standalone `.exe`: the running `solidcraft.exe` is renamed to
//!   `solidcraft.exe.old` (Windows allows renaming a running executable), the new one takes its
//!   name, and SolidCraft offers a restart; the `.old` file is deleted at the next start. A small
//!   record beside the program says which files were moved aside, so a `.old` file the user made
//!   is kept (the update then uses the next free name, `.old1`). A
//!   standalone `.exe` takes the new `solidcraft.exe` out of the portable zip (a smaller
//!   download), or the release's raw `.exe` when it has no zip; its CLI is not added beside it.
//! - macOS: the `.dmg` is verified and held until the user chooses Quit and update. The
//!   disk image opens after SolidCraft exits, then the user drags the app to Applications.
//!   The bundle is never replaced in place from the background (#18844).
//! - Flatpak, Snap, `.deb`, `.rpm`, `.tar.gz`: never replaced; the window shows the command.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use sha2::{Digest, Sha256};

use super::{FetchError, InstallKind, Release};

/// The minisign public key releases are signed with (the base64 line of `minisign.pub`), or None
/// while the project has no update signing key: then the SHA-256 check over HTTPS is what
/// guards an update. See docs/releasing.md, "Update signing".
pub const PUBLIC_KEY: Option<&str> = None;

/// The checksum list every release carries, and its signature.
pub const SUMS: &str = "SHA256SUMS.txt";
pub const SUMS_SIG: &str = "SHA256SUMS.txt.minisig";
/// No package is bigger than this (they are about 30 MB).
pub const MAX_PACKAGE: u64 = 1 << 30;
/// Nor a single file inside the portable zip.
const MAX_UNZIPPED: u64 = 1 << 30;

/// The host's HTTPS download to a file: calls `progress(done, total)` as it goes and stops when
/// that returns false.
pub use solidcraft_engine::plugin::github::HttpDownload;

/// How an installation is updated in place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Method {
    /// Replace this AppImage file.
    AppImage(PathBuf),
    /// Run the downloaded `.msi`; `per_user` for a "just for me" install.
    Msi { per_user: bool },
    /// Swap the running executable (at this path) for the portable zip's one.
    PortableZip(PathBuf),
    /// Swap the running executable (at this path) for the downloaded `.exe`, or for the
    /// `solidcraft.exe` in the downloaded portable zip.
    Exe(PathBuf),
    /// Open the downloaded disk image.
    Dmg,
}

/// The in-place update for an installation, if it has one. `exe` is the running executable.
pub fn method(kind: &InstallKind, exe: Option<&Path>) -> Option<Method> {
    match kind {
        InstallKind::AppImage(path) => Some(Method::AppImage(path.clone())),
        InstallKind::WindowsMsi => Some(Method::Msi { per_user: false }),
        InstallKind::WindowsMsiPerUser => Some(Method::Msi { per_user: true }),
        InstallKind::WindowsPortable => exe.map(|e| Method::PortableZip(e.to_path_buf())),
        InstallKind::WindowsExe => exe.map(|e| Method::Exe(e.to_path_buf())),
        InstallKind::MacApp(_) => Some(Method::Dmg),
        _ => None,
    }
}

/// What to do once the package is verified and in place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The new version replaced this one: start `program` after SolidCraft exits.
    Restart(PathBuf),
    /// Start this installer (program, arguments) after SolidCraft exits.
    Installer(PathBuf, Vec<String>),
    /// A verified disk image, waiting until the user quits to open in Finder (#18844).
    DmgReady(PathBuf),
}

/// `SHA256SUMS.txt` lines (`<hex>  <name>` or `<hex> *<name>`): the lowercase hex for `name`.
pub fn expected_sha256(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let (hash, file) = line.trim().split_once(char::is_whitespace)?;
        let file = file.trim_start().trim_start_matches('*');
        (file == name && hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit())).then(|| hash.to_ascii_lowercase())
    })
}

/// The SHA-256 of a file, in lowercase hex.
pub fn sha256_file(path: &Path) -> Result<String, String> {
    let mut f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf).map_err(|e| format!("{}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        h.update(buf.get(..n).unwrap_or_default());
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// The command that runs an installer, waits for it to finish and then starts `exe` (the
/// installed program), so the app comes back after an update. Windows has no `wait && start` in
/// a plain process spawn, so PowerShell does the waiting. The program starts whatever the
/// installer returned (when it fails or is cancelled, the old version is still there to start),
/// but the exit code is written to `result` first, so the next start can say why the version did
/// not change (#33082: a failed update used to restart the old version without a word). Beside
/// the code it writes the program file's time of last change after the installer, which ties the
/// result to the program that attempt left: a later install of another version (the MSI run by
/// hand) changes the file, and the old result is then dropped unread ([`take_install_result`]).
///
/// It starts while SolidCraft (process `app`) is still in front ([`super::take_installer`]), so it
/// first waits for that process to end: the installer replaces its files. The wait has no time
/// limit: `exe` started while SolidCraft still closes would hand over to it and end, and nothing
/// would be left open.
pub fn relaunch_after(installer: &Path, args: &[String], exe: &Path, result: &Path, app: u32) -> (PathBuf, Vec<String>) {
    // PowerShell single-quoted string: only `'` needs doubling.
    let q = |s: &str| format!("'{}'", s.replace('\'', "''"));
    // msiexec splits its command line itself, so an argument with spaces needs its own quotes.
    let list = args.iter().map(|a| if a.contains(' ') { q(&format!("\"{a}\"")) } else { q(a) }).collect::<Vec<_>>().join(",");
    let script = format!(
        "Wait-Process -Id {app} -ErrorAction SilentlyContinue; \
         $p = Start-Process -FilePath {} -ArgumentList {list} -Wait -PassThru; \
         Set-Content -LiteralPath {} -Value ('{{0}} {{1}}' -f $p.ExitCode, (Get-Item -LiteralPath {}).LastWriteTimeUtc.Ticks); \
         Start-Process -FilePath {}",
        q(&installer.to_string_lossy()),
        q(&result.to_string_lossy()),
        q(&exe.to_string_lossy()),
        q(&exe.to_string_lossy())
    );
    (
        PathBuf::from("powershell"),
        vec!["-NoProfile".into(), "-NonInteractive".into(), "-WindowStyle".into(), "Hidden".into(), "-Command".into(), script],
    )
}

/// The quarantine mark a browser puts on a download (`com.apple.quarantine`), set on the disk
/// image before Finder opens it. macOS carries it to the app dragged out of the image, so
/// Gatekeeper checks that app's signature and notarization on its first launch, as it does for the
/// same image downloaded from the website. `$2` is the image.
const DMG_QUARANTINE: &str = "/usr/bin/xattr -w com.apple.quarantine \"0081;$(printf %x \"$(date +%s)\");SolidCraft;\" \"$2\" || exit 1";

/// Start Finder only after the running process has fully exited. The native host spawns
/// this detached helper during App::drop, while its own process may still hold the old app
/// bundle open. Passing the path as an argument avoids interpreting it as shell source. The
/// image is marked as downloaded ([`DMG_QUARANTINE`]) first; if it can't be, it is not opened.
pub fn open_dmg_after_exit(dmg: &Path, parent_pid: u32) -> (PathBuf, Vec<String>) {
    (
        PathBuf::from("/bin/sh"),
        vec![
            "-c".into(),
            format!("while kill -0 \"$1\" 2>/dev/null; do sleep 0.2; done; {DMG_QUARANTINE}; exec /usr/bin/open \"$2\""),
            "solidcraft-dmg-update".into(),
            parent_pid.to_string(),
            dmg.to_string_lossy().to_string(),
        ],
    )
}

/// `sums` is signed by `key` (minisign, prehashed) with a trusted comment naming `tag`.
pub fn verify_signature(sums: &[u8], signature: &str, key: &str, tag: &str) -> Result<(), String> {
    let key = minisign_verify::PublicKey::from_base64(key.trim()).map_err(|e| format!("update signing key: {e}"))?;
    let sig = minisign_verify::Signature::decode(signature).map_err(|e| format!("{SUMS_SIG}: {e}"))?;
    key.verify(sums, &sig, false).map_err(|e| format!("{SUMS} isn't signed by SolidCraft's release key: {e}"))?;
    // The comment is covered by the signature: an older release's signed list can't stand in.
    let comment = sig.trusted_comment();
    if !comment.split_whitespace().any(|w| w == tag) {
        return Err(format!("{SUMS_SIG} is for `{comment}`, not {tag}"));
    }
    Ok(())
}

/// Progress of a running update, shared with the UI.
#[derive(Default)]
pub struct Progress {
    pub done: AtomicU64,
    pub total: AtomicU64,
    pub cancel: AtomicBool,
    /// Final release and whether the refresh failed; absent while checking.
    selected: Mutex<Option<(Release, bool)>>,
}

impl Progress {
    pub fn selection(&self) -> Option<(Release, bool)> {
        self.selected.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn message(&self) -> String {
        let selected = self.selected.lock().unwrap_or_else(|e| e.into_inner());
        match selected.as_ref() {
            None => tr!("update.refresh_checking").to_string(),
            Some((release, fallback)) => solidcraft_ui_text::format(
                if *fallback { "update.refresh_fallback" } else { "update.refresh_selected" },
                &[("version", release.version())],
            ),
        }
    }
}

/// What the update needs from the host.
pub struct Net {
    pub get: super::HttpGet,
    pub download: HttpDownload,
    pub feed: Option<PathBuf>,
    /// The organization's update feed (policy `UpdateFeedUrl`), the only place asked (GitHub is never asked while it is set).
    pub feed_url: Option<String>,
    pub cap: Option<semver::Version>,
}

/// GET `url` unless Cancel was pressed; check again after the response so a cancel during the
/// wait still ends the install without starting the package download (#8908).
fn get_unless_cancelled(net: &Net, progress: &Progress, url: &str) -> Result<Vec<u8>, FetchError> {
    if progress.cancel.load(Ordering::Relaxed) {
        return Err(FetchError::Failed("cancelled".into()));
    }
    let body = (net.get)(url)?;
    if progress.cancel.load(Ordering::Relaxed) {
        return Err(FetchError::Failed("cancelled".into()));
    }
    Ok(body)
}

/// Refresh the feed, then download, verify and apply the newest release for `method`, falling
/// back to `release` when the check fails. Runs on a background thread. Downloads that are not
/// written next to their target (the `.msi`, the `.dmg`, the portable zip) each get a new folder
/// in `staging`.
pub fn run(
    release: &Release,
    kind: &InstallKind,
    method: &Method,
    arch: &str,
    net: &Net,
    staging: &Path,
    progress: &Progress,
) -> Result<Outcome, Stopped> {
    // Honour Cancel before each network wait: feed refresh and checksum fetches used to run
    // without looking at the flag, so Cancel looked dead until the body download started (#8908).
    if progress.cancel.load(Ordering::Relaxed) {
        return Err("cancelled".into());
    }
    // The release shown may be stale by now: install the newest one the feed names, or the one
    // shown when the feed can't be read.
    // The organization's feed is authoritative when it answers: its release is installed when it
    // is newer than this build (even if older than the one shown: the administrator may have
    // rolled back). A release the feed offered is never swapped for one from GitHub, which the
    // organization has not approved and the user has not seen. When a feed is set and fails, the
    // install fails with a plain message and GitHub is never asked. Only a release GitHub offered
    // is refreshed from GitHub.
    let (release, fallback) = match super::fetch_approved(net.feed.as_deref(), Some(&net.get), net.feed_url.as_deref(), net.cap.as_ref()) {
        Ok(latest) if latest.from_feed => {
            if !super::is_newer(&latest.tag, super::current_version()) {
                return Err(format!("the update feed now names {}, which is not newer than this version", latest.tag).into());
            }
            (latest, false)
        }
        Ok(_) if release.from_feed => (release.clone(), true),
        Ok(latest) if super::approved(&latest, net.cap.as_ref()) && super::is_newer(&latest.tag, &release.tag) => (latest, false),
        Ok(_) => (release.clone(), false),
        Err(e) if net.feed_url.is_some() && net.feed.is_none() => return Err(format!("the update feed failed ({e}); nothing was installed").into()),
        Err(_) => (release.clone(), true),
    };
    if !super::approved(&release, net.cap.as_ref()) {
        return Err(tr!("update.exceeds_approval").to_string().into());
    }
    *progress.selected.lock().unwrap_or_else(|e| e.into_inner()) = Some((release.clone(), fallback));
    if progress.cancel.load(Ordering::Relaxed) {
        return Err("cancelled".into());
    }
    let asset = release.asset_for(kind, arch).ok_or_else(|| format!("this release has no package for a {} on {arch}", kind.label()))?;
    if asset.size > MAX_PACKAGE {
        return Err(format!("{} is too large ({} bytes)", asset.name, asset.size).into());
    }
    let sums_url = release.assets.iter().find(|a| a.name == SUMS).map(|a| a.url.clone()).ok_or_else(|| format!("this release has no {SUMS}"))?;
    let sums = get_unless_cancelled(net, progress, &sums_url).map_err(|e| format!("{SUMS}: {e}"))?;
    if let Some(key) = PUBLIC_KEY {
        let sig_url = release
            .assets
            .iter()
            .find(|a| a.name == SUMS_SIG)
            .map(|a| a.url.clone())
            .ok_or_else(|| format!("this release isn't signed (no {SUMS_SIG})"))?;
        let sig = get_unless_cancelled(net, progress, &sig_url).map_err(|e| format!("{SUMS_SIG}: {e}"))?;
        verify_signature(&sums, &String::from_utf8_lossy(&sig), key, &release.tag)?;
    }
    let sums = String::from_utf8_lossy(&sums);
    let expected = expected_sha256(&sums, &asset.name).ok_or_else(|| format!("{SUMS} doesn't list {}", asset.name))?;

    // Where the download goes: beside its target when it replaces a file (one file system, so
    // the final rename is atomic), else in a new folder of its own in the staging folder.
    let part = match method {
        Method::AppImage(target) => sibling(target, ".update")?,
        Method::Exe(exe) => sibling(exe, ".update")?,
        Method::Msi { .. } | Method::Dmg | Method::PortableZip(_) => {
            new_download_dir(staging).map_err(|e| format!("{}: {e}", staging.display()))?.join(&asset.name)
        }
    };
    let cleanup = |e: String| {
        let _ = std::fs::remove_file(&part);
        remove_empty_download_dir(&part, staging);
        e
    };
    progress.total.store(asset.size, Ordering::Relaxed);
    let report = |done: u64, total: Option<u64>| {
        progress.done.store(done, Ordering::Relaxed);
        if let Some(t) = total {
            progress.total.store(t, Ordering::Relaxed);
        }
        !progress.cancel.load(Ordering::Relaxed) && done <= MAX_PACKAGE
    };
    (net.download)(&asset.url, &part, &report).map_err(|e| cleanup(format!("{}: {e}", asset.name)))?;
    if progress.cancel.load(Ordering::Relaxed) {
        return Err(cleanup("cancelled".into()).into());
    }
    let actual = sha256_file(&part).map_err(cleanup)?;
    if actual != expected {
        return Err(cleanup(format!("{} doesn't match {SUMS} (got {actual}, expected {expected}); it was deleted", asset.name)).into());
    }
    let outcome = apply(method, &part).map_err(|stopped| Stopped { why: cleanup(stopped.why), left: stopped.left })?;
    // Goes with the portable zip; an installer or a disk image still waits in its folder.
    remove_empty_download_dir(&part, staging);
    Ok(match (method, outcome) {
        // Zsync-based tools (Gearlever, AppImageUpdate) find the update data by the release's file name.
        (Method::AppImage(_), Outcome::Restart(placed)) => {
            let named = release_named(&placed, release.version(), arch);
            // A failed rename leaves the new AppImage under its old name: it still works.
            Outcome::Restart(if named != placed && std::fs::rename(&placed, &named).is_ok() { named } else { placed })
        }
        (_, outcome) => outcome,
    })
}

/// Where updates are downloaded when they do not go beside the program: SolidCraft's own folder in
/// the user's cache, or the system's temporary folder when there is none.
pub fn staging_dir() -> PathBuf {
    solidcraft_engine::recovery::cache_dir().map_or_else(std::env::temp_dir, |dir| dir.join("update"))
}

/// How the name of one update's download folder starts.
const DOWNLOAD_DIR: &str = "solidcraft-update-";
/// A download folder this old is no longer in use: its installer has long run.
const DOWNLOAD_KEPT: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

/// A new folder in `staging` for one update's package, which only this user can read (on Unix).
/// Folders earlier updates left there (an installer has to outlive the program that starts it) go
/// first, once they are a day old.
fn new_download_dir(staging: &Path) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(staging)?;
    for entry in std::fs::read_dir(staging)?.filter_map(Result::ok) {
        let old = entry.metadata().ok().filter(std::fs::Metadata::is_dir).and_then(|m| m.modified().ok()?.elapsed().ok());
        if entry.file_name().to_string_lossy().starts_with(DOWNLOAD_DIR) && old.is_some_and(|age| age > DOWNLOAD_KEPT) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
    crate::workshop::fresh_dir(staging, DOWNLOAD_DIR)
}

/// Remove the folder [`new_download_dir`] made for `package` once nothing is in it. A package
/// downloaded beside the program has no such folder.
fn remove_empty_download_dir(package: &Path, staging: &Path) {
    if let Some(dir) = package.parent().filter(|dir| dir.parent() == Some(staging)) {
        let _ = std::fs::remove_dir(dir);
    }
}

/// Where an AppImage called `path` goes once it holds `version`: if its name is a release name
/// (`solidcraft-<version>-linux-<arch>.AppImage`), the new release's name
/// in the same folder; any other name (renamed by the user, or without a version) is kept.
pub fn release_named(path: &Path, version: &str, arch: &str) -> PathBuf {
    let name = path.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let rest = name.strip_prefix("solidcraft-");
    if rest.is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()) && r.contains("-linux-") && r.ends_with(".appimage")) {
        path.with_file_name(format!("solidcraft-{}-linux-{arch}.AppImage", version.trim_start_matches('v')))
    } else {
        path.to_path_buf()
    }
}

/// Why an update stopped. It reads as its reason.
#[derive(Clone, Debug, PartialEq)]
pub struct Stopped {
    pub why: String,
    /// The files that could not be put back, by name ([`put_back`]). Empty: nothing was changed.
    pub left: Vec<String>,
}

impl From<String> for Stopped {
    fn from(why: String) -> Self {
        Self { why, left: Vec::new() }
    }
}

impl From<&str> for Stopped {
    fn from(why: &str) -> Self {
        why.to_string().into()
    }
}

impl std::fmt::Display for Stopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.why)
    }
}

impl std::ops::Deref for Stopped {
    type Target = str;

    fn deref(&self) -> &str {
        &self.why
    }
}

/// Put a verified package in place.
pub fn apply(method: &Method, package: &Path) -> Result<Outcome, Stopped> {
    match method {
        Method::AppImage(target) => {
            make_executable(package)?;
            std::fs::rename(package, target).map_err(|e| format!("replacing {}: {e}", target.display()))?;
            Ok(Outcome::Restart(target.clone()))
        }
        Method::Exe(exe) if is_zip(package) => {
            let new = sibling(exe, ".new")?;
            if !unzip_one(package, "solidcraft.exe", &new)? {
                return Err("the portable zip has no solidcraft.exe".into());
            }
            let _ = std::fs::remove_file(package);
            swap(exe, &new).inspect_err(|_| {
                let _ = std::fs::remove_file(&new);
            })?;
            Ok(Outcome::Restart(exe.clone()))
        }
        Method::Exe(exe) => {
            swap(exe, package)?;
            Ok(Outcome::Restart(exe.clone()))
        }
        Method::PortableZip(exe) => {
            let dir = exe.parent().ok_or_else(|| format!("{} has no folder", exe.display()))?;
            let name = exe.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "solidcraft.exe".into());
            let files = [name.as_str(), "solidcraft-cli.exe"];
            let mut extracted = Vec::new();
            for file in files {
                let to = dir.join(format!("{file}.update"));
                match unzip_one(package, file, &to) {
                    Ok(true) => extracted.push((dir.join(file), to)),
                    Ok(false) if file == name => return Err(format!("the portable zip has no {file}").into()),
                    Ok(false) => {}
                    Err(e) => {
                        for (_, t) in &extracted {
                            let _ = std::fs::remove_file(t);
                        }
                        return Err(e.into());
                    }
                }
            }
            let _ = std::fs::remove_file(package);
            swap_all(&extracted)?;
            Ok(Outcome::Restart(exe.clone()))
        }
        // /passive is non-interactive. Without REBOOT=ReallySuppress, Windows Installer may
        // restart the user's computer to replace a still-running solidcraft-cli.exe (#18774).
        // Windows Installer finds the installed version only in its own context, so a per-user
        // install is updated per-user; without the two properties the MSI defaults to all users.
        Method::Msi { per_user } => {
            let mut args = vec!["/i".into(), package.to_string_lossy().to_string(), "/passive".into(), "REBOOT=ReallySuppress".into()];
            if *per_user {
                args.extend(["ALLUSERS=2".into(), "MSIINSTALLPERUSER=1".into()]);
            }
            Ok(Outcome::Installer(PathBuf::from("msiexec"), args))
        }
        Method::Dmg => Ok(Outcome::DmgReady(package.to_path_buf())),
    }
}

/// `path` with `suffix` appended to its file name, in the same folder.
fn sibling(path: &Path, suffix: &str) -> Result<PathBuf, String> {
    let name = path.file_name().ok_or_else(|| format!("{} has no file name", path.display()))?;
    Ok(path.with_file_name(format!("{}{suffix}", name.to_string_lossy())))
}

/// Replace `target` (possibly the running executable) with `new`: `target` becomes
/// `target.old` (or the next free name, [`free_old_name`]), `new` takes its name; on failure the
/// old file is put back.
pub fn swap(target: &Path, new: &Path) -> Result<(), Stopped> {
    place(target, new)?;
    // Not running: no need to keep the old one (the running exe's `.old` goes at next start).
    remove_moved_aside(target);
    Ok(())
}

/// [`swap`] for the files of one update (target, new): all of them or none. When one can't be
/// replaced, those before it are put back and the new files are deleted.
fn swap_all(files: &[(PathBuf, PathBuf)]) -> Result<(), Stopped> {
    let mut placed = Vec::new();
    for (target, new) in files {
        match place(target, new) {
            Ok(old) => placed.push((target, old)),
            Err(mut e) => {
                for (target, old) in placed.into_iter().rev() {
                    // The old file takes its name back from the new one, which nothing runs yet.
                    e.left.extend(put_back(target, old.as_deref()));
                }
                for (_, new) in files {
                    let _ = std::fs::remove_file(new);
                }
                return Err(e);
            }
        }
    }
    for (target, _) in files {
        remove_moved_aside(target);
    }
    Ok(())
}

/// Give `old`, moved aside from `target`, its name back; `None`: there was no file at `target`, so
/// the new one there goes. What could not be put back, for the message: `solidcraft.exe.old →
/// solidcraft.exe`. The file moved aside is then kept.
pub(super) fn put_back(target: &Path, old: Option<&Path>) -> Option<String> {
    let done = match old {
        Some(old) => std::fs::rename(old, target),
        None => std::fs::remove_file(target),
    };
    if done.is_ok() {
        remove_moved_aside(target);
        return None;
    }
    let name = |path: &Path| path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    Some(old.map_or_else(|| name(target), |old| format!("{} → {}", name(old), name(target))))
}

/// Move `target` aside and give `new` its name. Where the old file is now; `None`: there was none.
fn place(target: &Path, new: &Path) -> Result<Option<PathBuf>, Stopped> {
    remove_moved_aside(target);
    let old = free_old_name(target)?;
    let had = target.exists();
    if had {
        record_moved_aside(target, &old)?;
        std::fs::rename(target, &old).map_err(|e| format!("moving {} aside: {e}", target.display()))?;
    }
    if let Err(e) = std::fs::rename(new, target) {
        let left = if had { put_back(target, Some(&old)).into_iter().collect() } else { Vec::new() };
        return Err(Stopped { why: format!("putting the new {} in place: {e}", target.display()), left });
    }
    Ok(had.then_some(old))
}

/// The first of `target.old`, `target.old1`, ... that no file has: one that is there was made by
/// someone else, or is still running.
fn free_old_name(target: &Path) -> Result<PathBuf, String> {
    for n in 0..100 {
        let old = sibling(target, &if n == 0 { ".old".into() } else { format!(".old{n}") })?;
        if std::fs::symlink_metadata(&old).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
            return Ok(old);
        }
    }
    Err(format!("moving {} aside: every name for it is taken", target.display()))
}

/// The first line of the record of moved-aside files, which tells it from a file of the user's.
const MOVED_ASIDE: &str = "Files the SolidCraft update moved aside, deleted at the next start (size, time, name):";

/// The record beside `target` of the files [`swap`] moved aside, and its lines. `Ok(None)`: there
/// is no record. An error: it can't be read, or is not ours.
fn moved_aside(target: &Path) -> Result<(PathBuf, Option<Vec<String>>), String> {
    let record = sibling(target, ".update-old")?;
    let failed = |e: String| format!("{}: {e}", record.display());
    let file = match std::fs::File::open(&record) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((record, None)),
        Err(e) => return Err(failed(e.to_string())),
    };
    let mut text = String::new();
    file.take(1 << 16).read_to_string(&mut text).map_err(|e| failed(e.to_string()))?;
    let mut lines = text.lines().map(str::to_string);
    if lines.next().as_deref() != Some(MOVED_ASIDE) {
        return Err(failed("not a record of an update".into()));
    }
    let lines = lines.collect();
    Ok((record, Some(lines)))
}

/// What the record says of `file` under the name `name`: a rename changes neither its size nor its
/// time. `None`: not a plain file.
fn moved_aside_line(file: &Path, name: &str) -> Option<String> {
    let found = std::fs::symlink_metadata(file).ok().filter(|m| m.file_type().is_file())?;
    Some(format!("{} {} {name}", found.len(), file_ticks(file)?))
}

/// Record that `target` is about to be moved aside to `old`. A target that is no plain file (a
/// link) is not recorded: it stays under the old name.
fn record_moved_aside(target: &Path, old: &Path) -> Result<(), String> {
    let (record, lines) = moved_aside(target)?;
    let name = old.file_name().unwrap_or_default().to_string_lossy();
    let Some(line) = moved_aside_line(target, &name) else { return Ok(()) };
    let mut lines = lines.unwrap_or_default();
    lines.push(line);
    write_moved_aside(&record, &lines).map_err(|e| format!("{}: {e}", record.display()))
}

/// Replace the record in one step, so a full disk never leaves a part of one: that would not be
/// taken for a record any more, and would stop every later update.
fn write_moved_aside(record: &Path, lines: &[String]) -> std::io::Result<()> {
    let mut new = record.as_os_str().to_owned();
    new.push(".new");
    std::fs::write(&new, format!("{MOVED_ASIDE}\n{}\n", lines.join("\n"))).and_then(|()| std::fs::rename(&new, record)).inspect_err(|_| {
        let _ = std::fs::remove_file(&new);
    })
}

/// Delete the files updates of `target` moved aside, as far as the record knows them and they have
/// not changed since. One that still runs stays recorded for the next start. While there is no
/// program at `target` (an update was cut off, or could not be undone) they are its last copy:
/// they stay until an update has put one there.
fn remove_moved_aside(target: &Path) {
    if !target.is_file() {
        return;
    }
    let Ok((record, Some(lines))) = moved_aside(target) else { return };
    let Some(prefix) = target.file_name().map(|n| format!("{}.old", n.to_string_lossy())) else { return };
    let mut kept = lines.clone();
    kept.retain(|line| {
        let Some(name) = line.splitn(3, ' ').nth(2).filter(|n| n.starts_with(&prefix) && !n.contains(['/', '\\'])) else { return false };
        let old = target.with_file_name(name);
        moved_aside_line(&old, name).as_ref() == Some(line) && std::fs::remove_file(&old).is_err()
    });
    if kept.is_empty() {
        let _ = std::fs::remove_file(&record);
    } else if kept != lines {
        let _ = write_moved_aside(&record, &kept);
    }
}

/// Whether `path` starts like a zip archive (an `.exe` starts with `MZ`).
fn is_zip(path: &Path) -> bool {
    let mut magic = [0u8; 4];
    std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut magic)).is_ok() && magic == *b"PK\x03\x04"
}

/// Copy the zip entry whose file name is `name` (in any folder) to `to`. False: no such entry.
fn unzip_one(zip: &Path, name: &str, to: &Path) -> Result<bool, String> {
    let file = std::fs::File::open(zip).map_err(|e| format!("{}: {e}", zip.display()))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("{}: {e}", zip.display()))?;
    let index = (0..archive.len()).find(|&i| {
        archive
            .name_for_index(i)
            .and_then(Result::ok)
            .is_some_and(|n| n.rsplit(['/', '\\']).next().is_some_and(|f| f.eq_ignore_ascii_case(name)) && !n.ends_with('/'))
    });
    let Some(index) = index else { return Ok(false) };
    let mut entry = archive.by_index(index).map_err(|e| format!("{}: {e}", zip.display()))?;
    if entry.size() > MAX_UNZIPPED {
        return Err(format!("{name} in the zip is too large"));
    }
    // The file is closed at the end of this block (before it may be deleted below).
    let copied = {
        let mut out = std::fs::File::create(to).map_err(|e| format!("{}: {e}", to.display()))?;
        let copied = std::io::copy(&mut (&mut entry).take(MAX_UNZIPPED + 1), &mut out).map_err(|e| format!("{}: {e}", to.display()))?;
        out.flush().map_err(|e| format!("{}: {e}", to.display()))?;
        copied
    };
    if copied > MAX_UNZIPPED {
        let _ = std::fs::remove_file(to);
        return Err(format!("{name} in the zip is too large"));
    }
    Ok(true)
}

#[cfg(unix)]
fn make_executable(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(not(unix))]
fn make_executable(_: &Path) -> Result<(), String> {
    Ok(())
}

/// Where the Windows update of the program at `exe` writes the installer's exit code for that
/// program's next start ([`relaunch_after`]). The name carries a digest of the program's path
/// (case folded, as Windows paths are), so two installations side by side (one per user, one for
/// all users) that share a temporary folder each read only their own result (#34881 review).
pub fn install_result_file(exe: &Path) -> PathBuf {
    std::env::temp_dir().join(format!("solidcraft-update-result-{:016x}.txt", path_digest(exe)))
}

/// FNV-1a over the lower-cased path: the same in the version that writes the result and the one
/// that reads it, which `std`'s hashers do not promise.
fn path_digest(path: &Path) -> u64 {
    path.to_string_lossy().to_lowercase().bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// Why an update did not install, read from the installer's exit code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotInstalled {
    /// Windows Installer was still busy with another installation (1618, `ERROR_INSTALL_ALREADY_RUNNING`),
    /// as when an earlier attempt left `msiexec` running (#33082).
    InstallerBusy,
    /// Any other failure, with the installer's exit code.
    Failed(i32),
}

/// The meaning of a Windows Installer exit code for the user: `None` when the update installed
/// (0; 3010 and 1641 also install, with a restart of Windows pending or started) or when the user
/// cancelled it (1602), since both need no message.
pub fn not_installed(code: i32) -> Option<NotInstalled> {
    match code {
        0 | 1602 | 1641 | 3010 => None,
        1618 => Some(NotInstalled::InstallerBusy),
        other => Some(NotInstalled::Failed(other)),
    }
}

/// At start: the exit code a previous Windows update left in `file`, read once (the file is
/// deleted, so the message is shown at one start only). `None` when there is no readable code,
/// when the file cannot be deleted (its message would then come back at every start), and when
/// the program at `exe` is no longer the file that attempt left (its recorded time of last change
/// differs): the result then speaks of a version that was replaced since (#34881 review).
pub fn take_install_result(file: &Path, exe: &Path) -> Option<i32> {
    let text = std::fs::read_to_string(file).ok()?;
    std::fs::remove_file(file).ok()?;
    let mut parts = text.split_whitespace();
    let code = parts.next()?.parse().ok()?;
    let stamp: u64 = parts.next()?.parse().ok()?;
    (parts.next().is_none() && file_ticks(exe) == Some(stamp)).then_some(code)
}

/// A file's time of last change in .NET ticks (100 ns since 0001-01-01 UTC), the unit of
/// PowerShell's `LastWriteTimeUtc.Ticks`; NTFS keeps the same 100 ns resolution.
pub(super) fn file_ticks(path: &Path) -> Option<u64> {
    const UNIX_EPOCH_TICKS: u64 = 621_355_968_000_000_000;
    let since = std::fs::metadata(path).ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
    u64::try_from(since.as_nanos() / 100).ok()?.checked_add(UNIX_EPOCH_TICKS)
}

/// At start: delete the executables a previous update moved aside (`solidcraft.exe.old`), and no
/// other file of such a name.
pub fn clean_up_after_update(exe: Option<&Path>) {
    for file in [exe.map(Path::to_path_buf), exe.and_then(|e| e.parent()).map(|d| d.join("solidcraft-cli.exe"))].into_iter().flatten() {
        remove_moved_aside(&file);
    }
}
