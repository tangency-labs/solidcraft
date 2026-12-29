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
//! - Linux `.tar.gz`: the new archive is unpacked over the installed folder and SolidCraft offers
//!   a restart. Only a folder that is clearly an unpacked release is replaced: its name is
//!   `solidcraft-<version>-linux-<arch>`, or it holds only the files a release archive ships.
//!   Anything else (`~/.local`, a loose binary, a folder that also holds the user's files) keeps
//!   Download. The previous folder is kept beside it as `<name>.old` until the next start.
//! - Flatpak, Snap, `.deb`, `.rpm`: never replaced; the window shows the command.

use std::io::{Read, Seek, Write};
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
    /// Replace this unpacked `.tar.gz` install (the folder that contains the program).
    Tarball(PathBuf),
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
        InstallKind::LinuxTarball => exe.and_then(installable_tarball_prefix).map(Method::Tarball),
        _ => None,
    }
}

/// The folder an unpacked Linux install lives in: the parent of `bin/` when the program is
/// `…/bin/solidcraft`, otherwise the program's own folder. `/` is not an install folder.
/// This is only the path. Update now replaces it only when it is clearly an unpacked release.
pub fn tarball_prefix(exe: &Path) -> Option<PathBuf> {
    let parent = exe.parent()?;
    let prefix = if parent.file_name().is_some_and(|name| name == "bin") { parent.parent()?.to_path_buf() } else { parent.to_path_buf() };
    prefix.parent().is_some().then_some(prefix)
}

/// A `.tar.gz` folder Update now may replace. A copied `~/.local/bin/solidcraft`, a binary loose
/// in another folder, or a folder that also holds the user's own files is left alone.
fn installable_tarball_prefix(exe: &Path) -> Option<PathBuf> {
    let prefix = tarball_prefix(exe)?;
    may_replace_tarball_folder(&prefix).then_some(prefix)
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
    let mut file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    sha256_reader(&mut file, path)
}

/// The SHA-256 of an open file, in lowercase hex. The caller keeps the handle, so the bytes hashed
/// are the bytes later unpacked.
fn sha256_reader(file: &mut std::fs::File, label: &Path) -> Result<String, String> {
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = file.read(&mut buf).map_err(|e| format!("{}: {e}", label.display()))?;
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
) -> Result<Outcome, String> {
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
                return Err(format!("the update feed now names {}, which is not newer than this version", latest.tag));
            }
            (latest, false)
        }
        Ok(_) if release.from_feed => (release.clone(), true),
        Ok(latest) if super::approved(&latest, net.cap.as_ref()) && super::is_newer(&latest.tag, &release.tag) => (latest, false),
        Ok(_) => (release.clone(), false),
        Err(e) if net.feed_url.is_some() && net.feed.is_none() => return Err(format!("the update feed failed ({e}); nothing was installed")),
        Err(_) => (release.clone(), true),
    };
    if !super::approved(&release, net.cap.as_ref()) {
        return Err(tr!("update.exceeds_approval").to_string());
    }
    *progress.selected.lock().unwrap_or_else(|e| e.into_inner()) = Some((release.clone(), fallback));
    if progress.cancel.load(Ordering::Relaxed) {
        return Err("cancelled".into());
    }
    let asset = release.asset_for(kind, arch).ok_or_else(|| format!("this release has no package for a {} on {arch}", kind.label()))?;
    if asset.size > MAX_PACKAGE {
        return Err(format!("{} is too large ({} bytes)", asset.name, asset.size));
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
        Method::Tarball(prefix) => tarball_download_path(prefix, &asset.name)?,
    };
    let cleanup = |e: String| {
        let _ = std::fs::remove_file(&part);
        remove_tarball_download_dir(&part);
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
        return Err(cleanup("cancelled".into()));
    }
    // A `.tar.gz` is hashed and unpacked from the same open file, in a private folder beside the
    // install. Reopening the path would let another writer swap the bytes after the check.
    let outcome = if let Method::Tarball(prefix) = method {
        apply_tarball_checked(prefix, &part, &expected).map_err(|e| {
            remove_tarball_download_dir(&part);
            cleanup(e)
        })?
    } else {
        let actual = sha256_file(&part).map_err(cleanup)?;
        if actual != expected {
            return Err(cleanup(format!("{} doesn't match {SUMS} (got {actual}, expected {expected}); it was deleted", asset.name)));
        }
        apply(method, &part).map_err(cleanup)?
    };
    // Goes with the portable zip; an installer or a disk image still waits in its folder.
    remove_tarball_download_dir(&part);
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

/// Put a verified package in place.
pub fn apply(method: &Method, package: &Path) -> Result<Outcome, String> {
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
                    Ok(false) if file == name => return Err(format!("the portable zip has no {file}")),
                    Ok(false) => {}
                    Err(e) => {
                        for (_, t) in &extracted {
                            let _ = std::fs::remove_file(t);
                        }
                        return Err(e);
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
        Method::Tarball(prefix) => apply_tarball(prefix, package),
    }
}

/// App ids a release archive has shipped under (`packaging/env.sh`, `docs/compatibility.md`).
const RELEASE_APP_IDS: &[&str] = &["io.tangencylabs.solidcraft", "ai.storyteller.solidcraft", "ai.storyteller.solvecraft"];
/// Files `copy_docs` puts in `share/doc/solidcraft/`.
const RELEASE_DOC_FILES: &[&str] = &["README.md", "LICENSE-MIT", "LICENSE-APACHE", "NOTICE", "THIRD-PARTY-LICENSES.txt"];
/// A release tree is a few dozen files. More than this is not one unpacked archive.
const MAX_RELEASE_ENTRIES: u32 = 256;

/// `solidcraft-<version>-linux-<arch>`, the top folder of a release `.tar.gz`.
fn is_release_folder_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("solidcraft-") else { return false };
    let Some((version, arch)) = rest.rsplit_once("-linux-") else { return false };
    if version.is_empty() || !version.contains('.') || !version.starts_with(|c: char| c.is_ascii_digit()) {
        return false;
    }
    if !version.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') {
        return false;
    }
    matches!(arch, "x86_64" | "aarch64" | "riscv64")
}

/// Home, and `~/.local` wherever it sits: that name is the per-user hierarchy, never a release folder.
fn is_protected_user_folder(prefix: &Path) -> bool {
    if prefix.file_name().is_some_and(|name| name == ".local") {
        return true;
    }
    std::env::var_os("HOME").into_iter().chain(std::env::var_os("USERPROFILE")).any(|dir| prefix == Path::new(&dir))
}

/// Replace `prefix` only when it is an unpacked release. A missing folder may still be one when
/// its name is the archive's top folder (the running program's directory exists in production).
/// A folder we cannot list, a symlink, or any path a release archive does not ship is refused,
/// so a user's own files are never renamed away.
fn may_replace_tarball_folder(prefix: &Path) -> bool {
    // A `<name>.old` or `<name>.update-new` that this updater did not make (a person's backup, a
    // link, or a folder with their own files) is left alone, and Update now stays Download.
    tarball_folder_is_replaceable(prefix) && !foreign_updater_sibling(prefix)
}

/// The install folder itself is an unpacked release. Sibling `.old` folders are checked separately.
fn tarball_folder_is_replaceable(prefix: &Path) -> bool {
    // `/opt` and `/usr` are one level under the root: renaming them would take the whole machine.
    if prefix.parent().is_none_or(|parent| parent.parent().is_none()) {
        return false;
    }
    if is_protected_user_folder(prefix) {
        return false;
    }
    match std::fs::symlink_metadata(prefix) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            prefix.file_name().and_then(|name| name.to_str()).is_some_and(is_release_folder_name)
        }
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => false,
        Ok(_) => release_tree_is_only_release_files(prefix),
        Err(_) => false,
    }
}

fn release_tree_is_only_release_files(prefix: &Path) -> bool {
    let mut saw_program = false;
    let mut count = 0u32;
    walk_release_tree(prefix, prefix, &mut saw_program, &mut count) && saw_program
}

/// Every entry under `dir` is something a release `.tar.gz` ships (`packaging/linux/package.sh`),
/// including older app ids. Symlinks are refused. False means stop: this is not that tree.
fn walk_release_tree(root: &Path, dir: &Path, saw_program: &mut bool, count: &mut u32) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else { return false };
    for entry in entries {
        let Ok(entry) = entry else { return false };
        *count = count.saturating_add(1);
        if *count > MAX_RELEASE_ENTRIES {
            return false;
        }
        let path = entry.path();
        let Ok(rel) = path.strip_prefix(root) else { return false };
        if !is_release_relative(rel) {
            return false;
        }
        let Ok(kind) = entry.file_type() else { return false };
        if kind.is_symlink() {
            return false;
        } else if kind.is_dir() {
            if !walk_release_tree(root, &path, saw_program, count) {
                return false;
            }
        } else if kind.is_file() {
            if rel == Path::new("bin").join("solidcraft") {
                *saw_program = true;
            }
        } else {
            return false;
        }
    }
    true
}

fn is_release_relative(rel: &Path) -> bool {
    let mut parts = Vec::new();
    for component in rel.components() {
        let std::path::Component::Normal(part) = component else { return false };
        let Some(part) = part.to_str() else { return false };
        parts.push(part);
    }
    is_release_parts(&parts)
}

fn is_release_parts(parts: &[&str]) -> bool {
    match parts {
        ["bin"] => true,
        ["bin", "solidcraft" | "solidcraft-cli" | "solvecraft-cli"] => true,
        ["lib"] | ["lib", "solidcraft"] => true,
        ["lib", "solidcraft", "SolidCraft.sym.gz"] => true,
        ["share"] | ["share", "applications"] | ["share", "mime"] | ["share", "mime", "packages"] | ["share", "metainfo"] => true,
        ["share", "icons"] | ["share", "icons", "hicolor"] => true,
        ["share", "doc"] | ["share", "doc", "solidcraft"] => true,
        ["share", "applications", file] => is_desktop_file(file),
        ["share", "mime", "packages", file] => app_id_file(file, ".xml"),
        ["share", "metainfo", file] => app_id_file(file, ".metainfo.xml"),
        ["share", "icons", "hicolor", size] | ["share", "icons", "hicolor", size, "apps"] | ["share", "icons", "hicolor", size, "mimetypes"] => {
            is_icon_size(size)
        }
        ["share", "icons", "hicolor", size, "apps", file] => is_icon_size(size) && app_id_file(file, ".png"),
        ["share", "icons", "hicolor", size, "mimetypes", file] => is_icon_size(size) && is_mimetype_icon(file),
        ["share", "doc", "solidcraft", file] => RELEASE_DOC_FILES.contains(file),
        [BACKUP_MARK] => true,
        _ => false,
    }
}

/// Written into a `<name>.old` or `<name>.update-new` this updater creates, and nowhere else.
const BACKUP_MARK: &str = ".solidcraft-update-backup";
const BACKUP_MARK_BODY: &str = "solidcraft-update-backup\n";

/// `path` is a real directory this updater made: it carries the marker, it is not a link, and it
/// holds nothing a release archive does not ship.
fn updater_made(path: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else { return false };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return false;
    }
    let mark = path.join(BACKUP_MARK);
    let Ok(mark_meta) = std::fs::symlink_metadata(&mark) else { return false };
    if mark_meta.file_type().is_symlink() || !mark_meta.is_file() {
        return false;
    }
    if std::fs::read(&mark).ok().as_deref() != Some(BACKUP_MARK_BODY.as_bytes()) {
        return false;
    }
    let mut saw_program = false;
    let mut count = 0u32;
    walk_release_tree(path, path, &mut saw_program, &mut count) && saw_program
}

fn write_backup_mark(dir: &Path) -> Result<(), String> {
    std::fs::write(dir.join(BACKUP_MARK), BACKUP_MARK_BODY).map_err(|e| format!("{}: {e}", dir.display()))
}

/// True when `<name>.old` or `<name>.update-new` is present and is not a folder this updater made.
fn foreign_updater_sibling(prefix: &Path) -> bool {
    let Some(parent) = prefix.parent() else { return true };
    let Some(name) = prefix.file_name().and_then(|n| n.to_str()) else { return true };
    [".old", ".update-new"].iter().any(|suffix| {
        let path = parent.join(format!("{name}{suffix}"));
        std::fs::symlink_metadata(&path).is_ok() && !updater_made(&path)
    })
}

/// A new folder beside the install, readable and writable by this user only, for one download.
fn tarball_download_path(prefix: &Path, asset: &str) -> Result<PathBuf, String> {
    let parent = prefix.parent().ok_or_else(|| format!("{} has no folder", prefix.display()))?;
    let dir = crate::workshop::fresh_dir(parent, ".solidcraft-update-").map_err(|e| format!("{}: {e}", parent.display()))?;
    Ok(dir.join(asset))
}

fn remove_tarball_download_dir(package: &Path) {
    let Some(dir) = package.parent() else { return };
    if dir.file_name().is_some_and(|name| name.to_string_lossy().starts_with(".solidcraft-update-")) {
        let _ = std::fs::remove_file(package);
        let _ = std::fs::remove_dir(dir);
    }
}

fn app_id_file(file: &str, suffix: &str) -> bool {
    RELEASE_APP_IDS.iter().any(|id| file.strip_prefix(id).is_some_and(|rest| rest == suffix))
}

fn is_desktop_file(file: &str) -> bool {
    app_id_file(file, ".desktop") || app_id_file(file, ".workshop-links.desktop")
}

fn is_icon_size(name: &str) -> bool {
    let Some((width, height)) = name.split_once('x') else { return false };
    !width.is_empty() && width.chars().all(|c| c.is_ascii_digit()) && width == height
}

fn is_mimetype_icon(file: &str) -> bool {
    RELEASE_APP_IDS.iter().any(|id| {
        file.strip_prefix(id)
            .and_then(|rest| rest.strip_prefix('.'))
            .and_then(|rest| rest.strip_suffix(".png"))
            .is_some_and(|kind| !kind.is_empty() && kind.chars().all(|c| c.is_ascii_lowercase() || c == '-'))
    })
}

/// Hash `package` and unpack that same open file over `prefix`.
fn apply_tarball_checked(prefix: &Path, package: &Path, expected: &str) -> Result<Outcome, String> {
    let mut file = std::fs::File::open(package).map_err(|e| format!("{}: {e}", package.display()))?;
    let actual = sha256_reader(&mut file, package)?;
    if actual != expected {
        return Err(format!("{} doesn't match {SUMS} (got {actual}, expected {expected}); it was deleted", package.display()));
    }
    file.seek(std::io::SeekFrom::Start(0)).map_err(|e| format!("{}: {e}", package.display()))?;
    apply_tarball_from(prefix, &mut file, package)
}

/// Unpack a verified release `.tar.gz` over `prefix`. The archive's top folder is stripped.
/// The previous tree is renamed to `<name>.old` and removed at the next start, so a running
/// program keeps its files until then. A failure puts the previous tree back. A `<name>.old`
/// this updater did not make is left as it was.
fn apply_tarball(prefix: &Path, package: &Path) -> Result<Outcome, String> {
    let mut file = std::fs::File::open(package).map_err(|e| format!("{}: {e}", package.display()))?;
    apply_tarball_from(prefix, &mut file, package)
}

fn apply_tarball_from(prefix: &Path, package: &mut std::fs::File, package_path: &Path) -> Result<Outcome, String> {
    if !tarball_folder_is_replaceable(prefix) {
        return Err(format!(
            "{} is not an unpacked release, so it was left as it was. Update now only replaces a folder named solidcraft-<version>-linux-<arch>, or one that holds only the files a release archive ships",
            prefix.display()
        ));
    }
    if foreign_updater_sibling(prefix) {
        return Err(format!("a folder beside {} was not made by this updater, so it was left as it was", prefix.display()));
    }
    let parent = prefix.parent().ok_or_else(|| format!("{} has no folder", prefix.display()))?;
    let name = prefix
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty() && *n != "." && *n != "..")
        .ok_or_else(|| format!("{} has no name", prefix.display()))?;
    let staging = parent.join(format!("{name}.update-new"));
    let backup = parent.join(format!("{name}.old"));
    if std::fs::symlink_metadata(&staging).is_ok() {
        if !updater_made(&staging) {
            return Err(format!("{} is not a folder this updater made, so it was left as it was", staging.display()));
        }
        std::fs::remove_dir_all(&staging).map_err(|e| format!("clearing {}: {e}", staging.display()))?;
    }
    std::fs::create_dir(&staging).map_err(|e| format!("{}: {e}", staging.display()))?;
    if let Err(error) = write_backup_mark(&staging) {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(error);
    }
    if let Err(error) = unpack_release_tarball_from(package, &staging) {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(error);
    }
    let relative = if staging.join("bin").join("solidcraft").is_file() {
        PathBuf::from("bin").join("solidcraft")
    } else if staging.join("solidcraft").is_file() {
        PathBuf::from("solidcraft")
    } else {
        let _ = std::fs::remove_dir_all(&staging);
        return Err("the archive has no solidcraft program".into());
    };
    for bin in ["bin/solidcraft", "bin/solidcraft-cli", "bin/solvecraft-cli", "solidcraft"] {
        let path = staging.join(bin);
        if path.is_file() {
            let _ = make_executable(&path);
        }
    }
    if std::fs::symlink_metadata(&backup).is_ok() {
        if !updater_made(&backup) {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(format!("{} is not a folder this updater made, so it was left as it was", backup.display()));
        }
        if let Err(e) = std::fs::remove_dir_all(&backup) {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(format!("removing the previous {}: {e}", backup.display()));
        }
    }
    if let Err(error) = std::fs::rename(prefix, &backup) {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(format!("moving {} aside: {error}", prefix.display()));
    }
    if let Err(error) = write_backup_mark(&backup) {
        let _ = std::fs::rename(&backup, prefix);
        let _ = std::fs::remove_dir_all(&staging);
        return Err(error);
    }
    // The marker must not travel into the installed folder.
    let _ = std::fs::remove_file(staging.join(BACKUP_MARK));
    if let Err(error) = std::fs::rename(&staging, prefix) {
        let _ = std::fs::remove_file(backup.join(BACKUP_MARK));
        let restored = std::fs::rename(&backup, prefix);
        let _ = std::fs::remove_dir_all(&staging);
        if let Err(restore) = restored {
            return Err(format!("putting the new {} in place: {error}; restoring the previous copy also failed: {restore}", prefix.display()));
        }
        return Err(format!("putting the new {} in place: {error}", prefix.display()));
    }
    let _ = std::fs::remove_file(package_path);
    remove_tarball_download_dir(package_path);
    Ok(Outcome::Restart(prefix.join(relative)))
}

/// Extract a release `.tar.gz` into `dest`, dropping the single top folder the release wraps
/// around `bin/` and `share/`. Absolute paths, `..` and links are refused. `package` is the file
/// already hashed, read from the start.
fn unpack_release_tarball_from(package: &mut std::fs::File, dest: &Path) -> Result<(), String> {
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(package));
    std::fs::create_dir_all(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let mut total = 0u64;
    let entries = archive.entries().map_err(|e| format!("archive: {e}"))?;
    for entry in entries {
        let mut entry = entry.map_err(|e| format!("archive: {e}"))?;
        let path = entry.path().map_err(|_| "unsafe path in archive".to_string())?.into_owned();
        let mut components = path.components();
        match components.next() {
            Some(std::path::Component::Normal(_)) => {}
            Some(_) => return Err(format!("unsafe path in archive: {}", path.display())),
            None => continue,
        }
        let relative: PathBuf = components.collect();
        if relative.as_os_str().is_empty() {
            continue;
        }
        if relative.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
            return Err(format!("unsafe path in archive: {}", path.display()));
        }
        let target = dest.join(&relative);
        match entry.header().entry_type() {
            tar::EntryType::Directory => {
                std::fs::create_dir_all(&target).map_err(|e| format!("{}: {e}", target.display()))?;
            }
            tar::EntryType::Regular => {
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
                }
                let claimed = entry.header().size().unwrap_or(0);
                if claimed > MAX_UNZIPPED {
                    return Err(format!("{} in the archive is too large", relative.display()));
                }
                #[cfg(unix)]
                let mode = entry.header().mode().unwrap_or(0o644);
                let mut out = std::fs::File::create(&target).map_err(|e| format!("{}: {e}", target.display()))?;
                let copied = std::io::copy(&mut (&mut entry).take(MAX_UNZIPPED + 1), &mut out).map_err(|e| format!("{}: {e}", target.display()))?;
                out.flush().map_err(|e| format!("{}: {e}", target.display()))?;
                if copied > MAX_UNZIPPED {
                    let _ = std::fs::remove_file(&target);
                    return Err(format!("{} in the archive is too large", relative.display()));
                }
                total = total.saturating_add(copied);
                if total > MAX_PACKAGE {
                    return Err("the unpacked archive is too large".into());
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(&target, std::fs::Permissions::from_mode(mode & 0o777));
                }
            }
            _ => return Err(format!("refusing {} in the archive", path.display())),
        }
    }
    Ok(())
}

/// `path` with `suffix` appended to its file name, in the same folder.
fn sibling(path: &Path, suffix: &str) -> Result<PathBuf, String> {
    let name = path.file_name().ok_or_else(|| format!("{} has no file name", path.display()))?;
    Ok(path.with_file_name(format!("{}{suffix}", name.to_string_lossy())))
}

/// Replace `target` (possibly the running executable) with `new`: `target` becomes
/// `target.old` (or the next free name, [`free_old_name`]), `new` takes its name; on failure the
/// old file is put back.
pub fn swap(target: &Path, new: &Path) -> Result<(), String> {
    place(target, new)?;
    // Not running: no need to keep the old one (the running exe's `.old` goes at next start).
    remove_moved_aside(target);
    Ok(())
}

/// [`swap`] for the files of one update (target, new): all of them or none. When one can't be
/// replaced, those before it are put back and the new files are deleted.
fn swap_all(files: &[(PathBuf, PathBuf)]) -> Result<(), String> {
    let mut placed = Vec::new();
    for (target, new) in files {
        match place(target, new) {
            Ok(old) => placed.push((target, old)),
            Err(e) => {
                for (target, old) in placed.into_iter().rev() {
                    // The old file takes its name back from the new one, which nothing runs yet.
                    let _ = match old {
                        Some(old) => std::fs::rename(old, target),
                        None => std::fs::remove_file(target),
                    };
                    remove_moved_aside(target);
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

/// Move `target` aside and give `new` its name. Where the old file is now; `None`: there was none.
fn place(target: &Path, new: &Path) -> Result<Option<PathBuf>, String> {
    remove_moved_aside(target);
    let old = free_old_name(target)?;
    let had = target.exists();
    if had {
        record_moved_aside(target, &old)?;
        std::fs::rename(target, &old).map_err(|e| format!("moving {} aside: {e}", target.display()))?;
    }
    if let Err(e) = std::fs::rename(new, target) {
        if had {
            let _ = std::fs::rename(&old, target);
            remove_moved_aside(target);
        }
        return Err(format!("putting the new {} in place: {e}", target.display()));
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
    // Only the Linux archive's program is named `solidcraft` with no extension. An AppImage or
    // `solidcraft.exe` keeps its own `.old` file, handled above, and its folders are left alone.
    // A folder that is not an unpacked release (for example `~/.local`) is not removed either.
    let Some(exe) = exe.filter(|path| path.file_name().is_some_and(|name| name == "solidcraft")) else { return };
    let Some(prefix) = installable_tarball_prefix(exe) else { return };
    let Some(name) = prefix.file_name().and_then(|n| n.to_str()) else { return };
    let Some(backup) = prefix.parent().map(|parent| parent.join(format!("{name}.old"))) else { return };
    // Only a folder this updater made: it carries the marker, is not a link, and holds nothing
    // beyond a release. A person's `solidcraft.old` backup stays, designs and all.
    if updater_made(&backup) {
        let _ = std::fs::remove_dir_all(backup);
    }
}
