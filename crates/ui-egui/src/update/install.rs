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
//!   name, and SolidCraft offers a restart; the `.old` file is deleted at the next start. A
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
/// a plain process spawn, so PowerShell does the waiting; the installer's exit code is ignored on
/// purpose: when the user cancels it, the old version is still there to start.
pub fn relaunch_after(installer: &Path, args: &[String], exe: &Path) -> (PathBuf, Vec<String>) {
    // PowerShell single-quoted string: only `'` needs doubling.
    let q = |s: &str| format!("'{}'", s.replace('\'', "''"));
    // msiexec splits its command line itself, so an argument with spaces needs its own quotes.
    let list = args.iter().map(|a| if a.contains(' ') { q(&format!("\"{a}\"")) } else { q(a) }).collect::<Vec<_>>().join(",");
    let script = format!(
        "Start-Process -FilePath {} -ArgumentList {list} -Wait; Start-Process -FilePath {}",
        q(&installer.to_string_lossy()),
        q(&exe.to_string_lossy())
    );
    (
        PathBuf::from("powershell"),
        vec!["-NoProfile".into(), "-NonInteractive".into(), "-WindowStyle".into(), "Hidden".into(), "-Command".into(), script],
    )
}

/// The installer's `UpgradeCode` (assets/platforms/windows/solidcraft.wxs): every SolidCraft MSI
/// install, whatever its version, is a product related to it.
pub const MSI_UPGRADE_CODE: &str = "{6A145FD6-D285-428D-AE84-A69570CDF4DB}";

/// The file the [`msi_downgrade`] script leaves in the staging folder when a switch did not go
/// as planned; the next start reads it ([`read_switch_result`]) and says what happened.
pub const SWITCH_RESULT: &str = "switch-result.txt";

/// What [`msi_downgrade`] works with. Both packages are already downloaded and verified.
pub struct MsiSwitch<'a> {
    /// The verified `.msi` of the older version to install.
    pub target: &'a Path,
    /// The verified `.msi` of the installed version: the way back if the target fails to install.
    pub wayback: &'a Path,
    pub target_version: &'a str,
    pub current_version: &'a str,
    /// A "just for me" install.
    pub per_user: bool,
    /// Where SolidCraft is installed (the target goes to the same folder).
    pub folder: &'a Path,
    /// The program started at the end (the installed SolidCraft, whichever version it is).
    pub exe: &'a Path,
    /// Where a failure is written ([`SWITCH_RESULT`]).
    pub result: &'a Path,
}

/// Install an older `.msi` (Help ▸ Versions), run as SolidCraft exits like [`relaunch_after`].
/// Windows Installer refuses an older package over a newer SolidCraft (the package's
/// `DowngradeErrorMessage`), so the installed SolidCraft (every product of
/// [`MSI_UPGRADE_CODE`], found through Windows Installer itself) is removed first and the target
/// installed into the same folder, in the same context. Never left without SolidCraft: when the
/// target does not install (or SolidCraft is missing afterwards), the installed version's own
/// verified package puts it back, and [`SWITCH_RESULT`] says so for the next start. The way-back
/// package is deleted only after a switch that worked. A removal that fails changes nothing more.
/// Designs, settings and recovery copies live outside the install folder and are not touched.
pub fn msi_downgrade(s: &MsiSwitch<'_>) -> (PathBuf, Vec<String>) {
    // PowerShell single-quoted string: only `'` needs doubling.
    let q = |s: &str| format!("'{}'", s.replace('\'', "''"));
    let folder = s.folder.to_string_lossy().trim_end_matches(['\\', '/']).to_string();
    // msiexec splits its own command line: a path with spaces is quoted, a property as NAME="value".
    let install = |msi: &Path| {
        let mut args = vec![
            q("/i"),
            q(&format!("\"{}\"", msi.to_string_lossy())),
            q("/passive"),
            q("REBOOT=ReallySuppress"),
            q(&format!("INSTALLFOLDER=\"{folder}\"")),
        ];
        if s.per_user {
            args.extend([q("ALLUSERS=2"), q("MSIINSTALLPERUSER=1")]);
        }
        args.join(",")
    };
    let exe = q(&s.exe.to_string_lossy());
    let result = q(&s.result.to_string_lossy());
    let script = [
        // 1641 and 3010: installed, a restart finishes it.
        "$ok = @(0, 1641, 3010)".to_string(),
        "function Msi($a) { (Start-Process -FilePath msiexec -ArgumentList $a -Wait -PassThru).ExitCode }".into(),
        "$i = New-Object -ComObject WindowsInstaller.Installer".into(),
        "$state = 'switched'; $code = 0; $restore = ''".into(),
        format!(
            "foreach ($c in @($i.RelatedProducts({}))) {{ $x = Msi @('/x',$c,'/passive','REBOOT=ReallySuppress'); if ($ok -notcontains $x) {{ $state = 'uninstall_failed'; $code = $x }} }}",
            q(MSI_UPGRADE_CODE)
        ),
        format!("if ($state -eq 'switched') {{ $code = Msi @({}); if ($ok -notcontains $code) {{ $state = 'install_failed' }} }}", install(s.target)),
        format!("if ($state -eq 'install_failed' -or -not (Test-Path -LiteralPath {exe})) {{ $restore = Msi @({}) }}", install(s.wayback)),
        "if ($restore -ne '' -and $state -eq 'switched') { $state = 'missing' }".into(),
        format!(
            "if ($state -eq 'switched') {{ Remove-Item -LiteralPath {} -Force -ErrorAction SilentlyContinue }} else {{ Set-Content -LiteralPath {result} -Value @({},{},\"state=$state\",\"code=$code\",\"restore=$restore\") }}",
            q(&s.wayback.to_string_lossy()),
            q(&format!("target={}", s.target_version)),
            q(&format!("current={}", s.current_version)),
        ),
        format!("Start-Process -FilePath {exe}"),
    ]
    .join("; ");
    (
        PathBuf::from("powershell"),
        vec!["-NoProfile".into(), "-NonInteractive".into(), "-WindowStyle".into(), "Hidden".into(), "-Command".into(), script],
    )
}

/// A [`SWITCH_RESULT`] file's facts: the version tried, the one that was installed, how it ended
/// (`install_failed`, `uninstall_failed`, `missing`), Windows Installer's code and the way back's
/// (empty when it did not run).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SwitchResult {
    pub target: String,
    pub current: String,
    pub state: String,
    pub code: String,
    pub restore: String,
}

/// Read a [`SWITCH_RESULT`] file's `key=value` lines; anything else is ignored.
pub fn read_switch_result(text: &str) -> Option<SwitchResult> {
    let mut r = SwitchResult::default();
    for line in text.lines().take(16) {
        let Some((key, value)) = line.trim().split_once('=') else { continue };
        let value: String = value.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+')).take(64).collect();
        match key {
            "target" => r.target = value,
            "current" => r.current = value,
            "state" => r.state = value,
            "code" => r.code = value,
            "restore" => r.restore = value,
            _ => {}
        }
    }
    (!r.state.is_empty()).then_some(r)
}

impl SwitchResult {
    /// The way back installed the version that was there before.
    pub fn restored(&self) -> bool {
        matches!(self.restore.as_str(), "0" | "1641" | "3010")
    }
}

/// Start Finder only after the running process has fully exited. The native host spawns
/// this detached helper during App::drop, while its own process may still hold the old app
/// bundle open. Passing the path as an argument avoids interpreting it as shell source.
pub fn open_dmg_after_exit(dmg: &Path, parent_pid: u32) -> (PathBuf, Vec<String>) {
    (
        PathBuf::from("/bin/sh"),
        vec![
            "-c".into(),
            "while kill -0 \"$1\" 2>/dev/null; do sleep 0.2; done; exec /usr/bin/open \"$2\"".into(),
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
/// back to `release` when the check fails. Runs on a background thread. `staging` holds downloads
/// that are not written next to their target (the `.msi`, the `.dmg`).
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
    let (release, fallback) = match super::fetch_latest(net.feed.as_deref(), Some(&net.get), net.feed_url.as_deref()) {
        Ok(latest) if latest.from_feed => {
            if !super::is_newer(&latest.tag, super::current_version()) {
                return Err(format!("the update feed now names {}, which is not newer than this version", latest.tag));
            }
            (latest, false)
        }
        Ok(_) if release.from_feed => (release.clone(), true),
        Ok(latest) if super::is_newer(&latest.tag, &release.tag) => (latest, false),
        Ok(_) => (release.clone(), false),
        Err(e) if net.feed_url.is_some() && net.feed.is_none() => return Err(format!("the update feed failed ({e}); nothing was installed")),
        Err(_) => (release.clone(), true),
    };
    *progress.selected.lock().unwrap_or_else(|e| e.into_inner()) = Some((release.clone(), fallback));
    install_release(&release, kind, method, arch, net, staging, progress)
}

/// Download, verify and apply exactly `release` for `method`: the shared second half of
/// [`run`], and what Help ▸ Versions runs for the version the user picked (older or newer than
/// this one), with no look for a newer release first. The same checks hold: the package's
/// SHA-256 must match the release's `SHA256SUMS.txt` (signed, when there is a key) or nothing is
/// replaced.
pub fn install_release(
    release: &Release,
    kind: &InstallKind,
    method: &Method,
    arch: &str,
    net: &Net,
    staging: &Path,
    progress: &Progress,
) -> Result<Outcome, String> {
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
    // the final rename is atomic), else in the staging folder.
    let part = match method {
        Method::AppImage(target) => sibling(target, ".update")?,
        Method::Exe(exe) => sibling(exe, ".update")?,
        Method::Msi { .. } | Method::Dmg | Method::PortableZip(_) => {
            std::fs::create_dir_all(staging).map_err(|e| format!("{}: {e}", staging.display()))?;
            staging.join(&asset.name)
        }
    };
    let cleanup = |e: String| {
        let _ = std::fs::remove_file(&part);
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
    let actual = sha256_file(&part).map_err(cleanup)?;
    if actual != expected {
        return Err(cleanup(format!("{} doesn't match {SUMS} (got {actual}, expected {expected}); it was deleted", asset.name)));
    }
    let outcome = apply(method, &part).map_err(cleanup)?;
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
            for (target, new) in &extracted {
                swap(target, new)?;
            }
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
/// `target.old`, `new` takes its name; on failure the old file is put back.
pub fn swap(target: &Path, new: &Path) -> Result<(), String> {
    let old = sibling(target, ".old")?;
    let _ = std::fs::remove_file(&old);
    let had = target.exists();
    if had {
        std::fs::rename(target, &old).map_err(|e| format!("moving {} aside: {e}", target.display()))?;
    }
    if let Err(e) = std::fs::rename(new, target) {
        if had {
            let _ = std::fs::rename(&old, target);
        }
        return Err(format!("putting the new {} in place: {e}", target.display()));
    }
    // Not running: no need to keep the old one (the running exe's `.old` goes at next start).
    let _ = std::fs::remove_file(&old);
    Ok(())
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

/// At start: delete the executable a previous update moved aside (`solidcraft.exe.old`).
pub fn clean_up_after_update(exe: Option<&Path>) {
    for file in [exe.map(Path::to_path_buf), exe.and_then(|e| e.parent()).map(|d| d.join("solidcraft-cli.exe"))].into_iter().flatten() {
        if let Ok(old) = sibling(&file, ".old")
            && old.exists()
        {
            let _ = std::fs::remove_file(old);
        }
    }
}
