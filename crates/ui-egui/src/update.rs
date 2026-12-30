//! Update notifications (docs/book/src/guide/updates.md). At every start, and once a day after
//! that while the app stays open, a background thread asks GitHub for the latest stable release (`releases/latest`; nightlies and
//! release candidates are never "latest"). When it is newer than this build, an Update button
//! appears in the application bar beside Report a bug; it opens a small window with the version,
//! the release notes and Download, Skip this version and Remind me later.
//!
//! A launcher (ArtCraft Launcher) can manage this copy: `SOLIDCRAFT_MANAGED_BY=<its name>`, or its
//! `installed.json` records this installation. The checks run as before, but the window only says
//! to update SolidCraft in that launcher: no Update now, no AppImage replacement, no Download.
//!
//! The request is the only thing sent: no identifiers, no usage data. A short timeout keeps it
//! from hanging, a failed check (offline, rate limited) stays silent and is retried later, and
//! development builds never check. Turning off Preferences ▸ General ▸ Check for updates
//! automatically stops the automatic checks; Check now still works.
//!
//! The host provides the HTTP client (`Services::http_get`), so this crate stays portable and
//! the browser build never checks (it updates itself through its service worker).

use crate::ui_kit::BackingTooltipExt as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};

use egui::{FontId, RichText, text::LayoutJob};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::SolveApp;
use crate::ui_kit;
use solidcraft_theme::Tokens;

/// The Mac App Store build (the `mas` cargo feature, issue #26091): the store updates the app, so
/// it never checks, offers, downloads or installs an update, and Help and Preferences leave the
/// update entries out (App Review guideline 2.4.5(vii)). Every other build leaves it false.
pub const STORE_BUILD: bool = cfg!(feature = "mas");

/// The repository releases come from.
pub const REPO: &str = "tangency-labs/solidcraft";
/// The one request an update check makes.
pub const LATEST_API: &str = "https://api.github.com/repos/tangency-labs/solidcraft/releases/latest";
/// Where Download goes when no package fits this installation.
pub const RELEASES_PAGE: &str = "https://github.com/tangency-labs/solidcraft/releases/latest";
/// Release pages and assets must be on GitHub, under this repository. The repository moved to the
/// `tangency-labs` organisation, so releases may still name either owner (older releases and the
/// links GitHub redirects keep the old one).
const RELEASE_PREFIXES: [&str; 2] = ["https://github.com/bherbruck/solidcraft/releases/", "https://github.com/tangency-labs/solidcraft/releases/"];

/// A release page or asset URL: github.com, one of the two owners, exactly `solidcraft`, then
/// `/releases/` (the trailing slash rules out look-alike names such as `solidcraft-evil`).
fn is_release_url(url: &str) -> bool {
    RELEASE_PREFIXES.iter().any(|p| url.starts_with(p))
}

/// While the app stays open, automatic checks run once a day (every start checks too).
pub const CHECK_INTERVAL_S: f64 = 24.0 * 3600.0;
/// Seconds between automatic checks while the app stays open: the policy's hours
/// (`UpdateCheckInterval`, 1 to 168), else [`CHECK_INTERVAL_S`]. Any other number counts as unset.
pub fn check_interval_s(policy_hours: Option<u32>) -> f64 {
    match policy_hours {
        Some(h) if (crate::policy::MIN_CHECK_HOURS..=crate::policy::MAX_CHECK_HOURS).contains(&h) => f64::from(h) * 3600.0,
        _ => CHECK_INTERVAL_S,
    }
}
/// Remind me later hides the button for three days.
pub const REMIND_DELAY_S: f64 = 3.0 * 24.0 * 3600.0;
/// Check now can't be pressed more often than this (GitHub allows 60 anonymous requests an hour).
pub const MANUAL_COOLDOWN_S: f64 = 30.0;
/// After a failed automatic check, the open app tries again after this long (an hour).
pub const RETRY_AFTER_FAILURE_S: f64 = 3600.0;
/// Caps on what a release response may hold (it comes from the network).
const MAX_NOTES: usize = 64 * 1024;
const MAX_RELEASE_BYTES: usize = 4 * 1024 * 1024;
const MAX_ASSETS: usize = 400;
/// The room the Update pill's long label leaves for the document tabs.
const TAB_ROOM: f32 = 300.0;

/// The Linux app ID (Flatpak, desktop files).
pub const APP_ID: &str = "io.tangencylabs.solidcraft";

pub use solidcraft_engine::plugin::github::{FetchError, HttpGet};

// ---- versions ---------------------------------------------------------------------------------

/// A version as SolidCraft's tags and builds spell it: `0.10.0`, `v0.11.0-rc.1`,
/// `0.9.0-nightly.20261014.36.1`.
pub fn parse_version(v: &str) -> Option<semver::Version> {
    let v = v.trim();
    semver::Version::parse(v.strip_prefix('v').unwrap_or(v)).ok()
}

/// What a build is compared as. A nightly is built from `main` after the release it is
/// numbered from (`0.9.0-nightly.…` contains everything in 0.9.0 and more), so it counts as that
/// release, not as something before it: it is offered only a strictly newer stable release.
pub fn comparable(v: &semver::Version) -> semver::Version {
    let mut v = v.clone();
    if v.pre.as_str().starts_with("nightly") {
        v.pre = semver::Prerelease::EMPTY;
    }
    v.build = semver::BuildMetadata::EMPTY;
    v
}

/// Where the release notes of `version` are: its own release page for a release build (stable,
/// candidate and nightly releases are all tagged `v<version>`), else, for a development build or
/// a string that is not a version, the release history.
pub fn release_notes_url(version: &str, release_build: bool) -> String {
    const HISTORY: &str = "https://github.com/tangency-labs/solidcraft/releases";
    if release_build && parse_version(version).is_some() && version.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+')) {
        format!("{HISTORY}/tag/v{version}")
    } else {
        HISTORY.to_string()
    }
}

/// `latest` (a release tag) is a stable release newer than the `current` build.
pub fn is_newer(latest: &str, current: &str) -> bool {
    let (Some(latest), Some(current)) = (parse_version(latest), parse_version(current)) else { return false };
    latest.pre.is_empty() && latest > comparable(&current)
}

/// This build's version: the release workflow's `SOLIDCRAFT_VERSION` (with any nightly suffix)
/// when it built this binary, else the crate version.
pub fn current_version() -> &'static str {
    option_env!("SOLIDCRAFT_VERSION").filter(|v| !v.is_empty()).unwrap_or(env!("CARGO_PKG_VERSION"))
}

/// The release workflow built this binary (`SOLIDCRAFT_VERSION` is set there). Anything else is a
/// development build, which never checks for updates.
pub fn release_build() -> bool {
    option_env!("SOLIDCRAFT_VERSION").is_some_and(|v| !v.is_empty() && !is_test_version(v)) && !cfg!(debug_assertions)
}

/// A one-off test build (`0.43.0-test+abc1234`, from test-build.yml): it is not a release, so it
/// is treated like a development build and never checks for or offers an update.
pub fn is_test_version(v: &str) -> bool {
    parse_version(v).is_some_and(|v| v.pre.as_str() == "test")
}

// ---- installations ----------------------------------------------------------------------------

/// How this copy of SolidCraft was installed: decides which file Download fetches and whether
/// the system's package manager is the way to update.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstallKind {
    /// Built from source (or by something other than the release workflow): never checks.
    Dev,
    /// The browser app (updates itself).
    Web,
    /// An AppImage, at this path.
    AppImage(PathBuf),
    /// A Flatpak, with this app ID. It has no network access and Flatpak updates it: never checks.
    Flatpak(String),
    /// A Snap: from the Snap Store (`store`), or a downloaded `.snap` installed with `--dangerous`.
    Snap {
        store: bool,
    },
    /// A `.deb`: installed from SolidCraft's apt repository (`repo`: its source is in
    /// /etc/apt/sources.list.d, so `apt upgrade` updates it), or from a downloaded file.
    Deb {
        repo: bool,
    },
    Rpm,
    /// The plain `.tar.gz`, unpacked somewhere.
    LinuxTarball,
    /// Installed by the `.msi` for all users (under Program Files, or in the folder the installer
    /// recorded).
    WindowsMsi,
    /// Installed by the `.msi` just for this user (`%LocalAppData%\Programs\SolidCraft` by default,
    /// recorded under HKCU): updates run in that per-user context, with no administrator.
    WindowsMsiPerUser,
    /// The portable `.zip`, unpacked somewhere.
    WindowsPortable,
    /// The lone `SolidCraft-<version>-windows-x64.exe`.
    WindowsExe,
    /// `SolidCraft.app`, at this path (the bundle).
    MacApp(PathBuf),
    /// A release build in a place none of the above explains (FreeBSD, a copied binary).
    Other,
}

/// What [`detect`] looks at, so tests can describe any machine.
pub struct Probe<'a> {
    /// `std::env::consts::OS`.
    pub os: &'a str,
    pub release_build: bool,
    pub env: &'a dyn Fn(&str) -> Option<String>,
    /// The running executable.
    pub exe: Option<PathBuf>,
    pub exists: &'a dyn Fn(&Path) -> bool,
    /// Where the Windows installer put SolidCraft (`HKLM\Software\SolidCraft`, `InstallDir`): a
    /// folder chosen in its wizard can be anywhere, not only under Program Files (#1870).
    pub msi_dir: Option<PathBuf>,
    /// The same record for a "just for me" install (`HKCU\Software\SolidCraft`, `InstallDir`).
    pub msi_user_dir: Option<PathBuf>,
}

pub fn detect(p: &Probe) -> InstallKind {
    if p.os == "unknown" || cfg!(target_arch = "wasm32") {
        return InstallKind::Web;
    }
    if !p.release_build {
        return InstallKind::Dev;
    }
    let env = |k: &str| (p.env)(k).filter(|v| !v.trim().is_empty());
    let Some(exe) = p.exe.clone() else { return InstallKind::Other };
    match p.os {
        "linux" => {
            if let Some(id) = env("FLATPAK_ID") {
                return InstallKind::Flatpak(id);
            }
            if is_snap(&env) {
                // Locally installed (unasserted) snaps have revisions x1, x2, …
                return InstallKind::Snap { store: !env("SNAP_REVISION").is_some_and(|r| r.starts_with('x')) };
            }
            if let Some(image) = env("APPIMAGE") {
                return InstallKind::AppImage(PathBuf::from(image));
            }
            if exe.starts_with("/usr") {
                // nfpm installs both packages under /usr; dpkg keeps a file list per package.
                if (p.exists)(Path::new("/var/lib/dpkg/info/solidcraft.list")) {
                    // The source file the install instructions add (one-line or deb822 format).
                    let repo = (p.exists)(Path::new("/etc/apt/sources.list.d/solidcraft.list"))
                        || (p.exists)(Path::new("/etc/apt/sources.list.d/solidcraft.sources"));
                    return InstallKind::Deb { repo };
                }
                if (p.exists)(Path::new("/var/lib/rpm")) || (p.exists)(Path::new("/usr/lib/sysimage/rpm")) {
                    return InstallKind::Rpm;
                }
                return InstallKind::Other;
            }
            InstallKind::LinuxTarball
        }
        "windows" => {
            let under = |k: &str| env(k).is_some_and(|dir| starts_with_ci(&exe, Path::new(&dir)));
            // The recorded folder holding the executable; when both do (one inside the other), the
            // deeper one is the install it belongs to.
            let holds = |dir: Option<&Path>| dir.filter(|d| starts_with_ci(&exe, d)).map(|d| d.to_string_lossy().trim_end_matches(['\\', '/']).len());
            let (machine, user) = (holds(p.msi_dir.as_deref()), holds(p.msi_user_dir.as_deref()));
            if user.is_some_and(|u| machine.is_none_or(|m| u > m)) {
                return InstallKind::WindowsMsiPerUser;
            }
            let installed = machine.is_some();
            if installed || under("ProgramFiles") || under("ProgramW6432") || under("ProgramFiles(x86)") {
                return InstallKind::WindowsMsi;
            }
            if exe.parent().is_some_and(|d| (p.exists)(&d.join("solidcraft-cli.exe"))) {
                return InstallKind::WindowsPortable;
            }
            InstallKind::WindowsExe
        }
        "macos" => app_bundle(&exe).map_or(InstallKind::Other, InstallKind::MacApp),
        _ => InstallKind::Other,
    }
}

/// The SolidCraft Snap is running: `SNAP` is set and `SNAP_NAME`, when set, is ours. SolidCraft
/// started from a terminal inside another snap (a confined editor) sees that snap's variables.
pub(crate) fn is_snap(env: &dyn Fn(&str) -> Option<String>) -> bool {
    env("SNAP").is_some() && env("SNAP_NAME").is_none_or(|n| n.starts_with("solidcraft"))
}

/// `path` is inside `dir` (Windows paths: case-insensitive).
fn starts_with_ci(path: &Path, dir: &Path) -> bool {
    let (p, d) = (path.to_string_lossy().to_lowercase().replace('/', "\\"), dir.to_string_lossy().to_lowercase().replace('/', "\\"));
    let d = d.trim_end_matches('\\');
    !d.is_empty() && p.strip_prefix(d).is_some_and(|rest| rest.starts_with('\\'))
}

/// The `.app` bundle an executable at `…/X.app/Contents/MacOS/x` belongs to.
fn app_bundle(exe: &Path) -> Option<PathBuf> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let bundle = contents.parent()?;
    (macos.file_name()? == "MacOS" && contents.file_name()? == "Contents" && bundle.extension()? == "app").then(|| bundle.to_path_buf())
}

/// This machine's installation, looked up once.
pub fn this_install() -> InstallKind {
    #[cfg(target_arch = "wasm32")]
    {
        InstallKind::Web
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let env = |k: &str| std::env::var(k).ok();
        let exists = |p: &Path| p.exists();
        let msi_dir = msi_install_dir(true);
        let msi_user_dir = msi_install_dir(false);
        detect(&Probe {
            os: std::env::consts::OS,
            release_build: release_build(),
            env: &env,
            exe: std::env::current_exe().ok(),
            exists: &exists,
            msi_dir,
            msi_user_dir,
        })
    }
}

/// The folder the Windows installer recorded (solidcraft.wxs writes it for upgrades), if any:
/// under HKLM for an all-users install (`machine`), under HKCU for a "just for me" one.
#[cfg(windows)]
fn msi_install_dir(machine: bool) -> Option<PathBuf> {
    let hive = if machine { winreg::enums::HKEY_LOCAL_MACHINE } else { winreg::enums::HKEY_CURRENT_USER };
    let key = winreg::RegKey::predef(hive).open_subkey(r"Software\SolidCraft").ok()?;
    key.get_value::<String, _>("InstallDir").ok().map(PathBuf::from)
}

#[cfg(all(not(windows), not(target_arch = "wasm32")))]
fn msi_install_dir(_machine: bool) -> Option<PathBuf> {
    None
}

// ---- managed by a launcher --------------------------------------------------------------------

/// Set by a launcher that installed and updates this copy; the value is its display name
/// ("ArtCraft Launcher"). The window then points to it instead of replacing files itself.
pub const MANAGED_ENV: &str = "SOLIDCRAFT_MANAGED_BY";

/// The ArtCraft Launcher's name, shown when its install record (not the variable) says it manages this copy.
const LAUNCHER_NAME: &str = "ArtCraft Launcher";

/// The key the launcher files SolidCraft under in its `installed.json`.
const LAUNCHER_APP_ID: &str = "solidcraft";

/// The longest manager name shown (the variable is untrusted text).
const MAX_MANAGER_NAME: usize = 64;

/// A launcher's record file is a few KB; this is room for a hundred apps.
#[cfg(not(target_arch = "wasm32"))]
const MAX_RECORD_FILE: u64 = 1 << 20;

/// `a` is `b` or inside it. Slashes, a trailing separator and Windows' `\\?\` prefix don't count;
/// case counts only where the file system ignores it.
fn same_or_inside(a: &Path, b: &Path, ignore_case: bool) -> bool {
    let norm = |p: &Path| {
        let mut t = p.to_string_lossy().replace('\\', "/");
        if ignore_case {
            t = t.to_lowercase();
        }
        t.strip_prefix("//?/").map_or(t.clone(), str::to_string).trim_end_matches('/').to_string()
    };
    let (a, b) = (norm(a), norm(b));
    // The bare root (`/`, `C:\`) would hold every install.
    !b.is_empty() && !b.ends_with(':') && (a == b || a.strip_prefix(&b).is_some_and(|rest| rest.starts_with('/')))
}

/// Whether the launcher's `installed.json` (`bytes`) records this installation: its `solidcraft`
/// entry's `path` (the exe, the AppImage, the `.app`, or the folder of an unpacked tarball) is one
/// of `places` or contains one.
pub fn record_matches(bytes: &[u8], places: &[PathBuf], ignore_case: bool) -> bool {
    let Ok(json) = serde_json::from_slice::<Value>(bytes) else { return false };
    let Some(path) = json.get("apps").and_then(|a| a.get(LAUNCHER_APP_ID)).and_then(|r| r.get("path")).and_then(Value::as_str) else {
        return false;
    };
    // A relative path would claim whatever it is read against. (Not `Path::is_absolute`: a record
    // written on Windows has to read as absolute everywhere the tests run.)
    let absolute = path.starts_with(['/', '\\'])
        || path.as_bytes().get(1..3).is_some_and(|d| d.first() == Some(&b':') && d.get(1).is_some_and(|c| matches!(c, b'/' | b'\\')));
    absolute && places.iter().any(|p| same_or_inside(p, Path::new(path), ignore_case))
}

/// Where the launcher keeps `installed.json` for this user, as the launcher itself works it out
/// (`<local data>/artcraft-launcher`, or `ArtCraft Launcher` on Windows and macOS).
fn launcher_record_path(os: &str, env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let var = |k: &str| env(k).filter(|v| !v.trim().is_empty()).map(PathBuf::from);
    let (base, dir) = match os {
        "windows" => (var("LOCALAPPDATA")?, "ArtCraft Launcher"),
        "macos" => (var("HOME")?.join("Library/Application Support"), "ArtCraft Launcher"),
        _ => (var("XDG_DATA_HOME").or_else(|| var("HOME").map(|h| h.join(".local/share")))?, "artcraft-launcher"),
    };
    Some(base.join(dir).join("installed.json"))
}

/// What manages this copy, if anything: the variable's value, else "ArtCraft Launcher" when its
/// install record names this installation. Read-only: nothing is written or created.
/// `read` returns a file's bytes.
pub fn managed_by(
    os: &str,
    env: &dyn Fn(&str) -> Option<String>,
    exe: Option<&Path>,
    kind: &InstallKind,
    read: &dyn Fn(&Path) -> Option<Vec<u8>>,
) -> Option<String> {
    if let Some(name) = env(MANAGED_ENV) {
        let name: String = name.chars().filter(|c| !c.is_control()).take(MAX_MANAGER_NAME).collect();
        if !name.trim().is_empty() {
            return Some(name.trim().to_string());
        }
    }
    let mut places: Vec<PathBuf> = exe.map(Path::to_path_buf).into_iter().collect();
    if let InstallKind::AppImage(p) | InstallKind::MacApp(p) = kind {
        places.push(p.clone());
    }
    // The launcher runs an unpacked tarball with its own HOME, so the usual place is out of reach:
    // `<launcher data>/apps/solidcraft/…` has the record two levels up.
    let beside_apps = exe.into_iter().flat_map(Path::ancestors).find(|a| a.file_name().is_some_and(|n| n == "apps")).and_then(Path::parent);
    let records = beside_apps.map(|d| d.join("installed.json")).into_iter().chain(launcher_record_path(os, env));
    let ignore_case = matches!(os, "windows" | "macos");
    records.filter_map(|path| read(&path)).any(|bytes| record_matches(&bytes, &places, ignore_case)).then(|| LAUNCHER_NAME.to_string())
}

/// This machine's manager, looked up once.
#[cfg(not(target_arch = "wasm32"))]
fn this_managed_by(kind: &InstallKind) -> Option<String> {
    use std::io::Read;
    let env = |k: &str| std::env::var(k).ok();
    let read = |p: &Path| {
        let mut bytes = Vec::new();
        std::fs::File::open(p).ok()?.take(MAX_RECORD_FILE).read_to_end(&mut bytes).ok()?;
        Some(bytes)
    };
    managed_by(std::env::consts::OS, &env, std::env::current_exe().ok().as_deref(), kind, &read)
}

#[cfg(target_arch = "wasm32")]
fn this_managed_by(_kind: &InstallKind) -> Option<String> {
    None
}

impl InstallKind {
    /// The package manager updates it: Download isn't the way (the window shows the command).
    pub fn system_managed(&self) -> bool {
        matches!(self, InstallKind::Flatpak(_) | InstallKind::Snap { store: true } | InstallKind::Deb { repo: true })
    }

    /// A short name for Preferences and docs.
    pub fn label(&self) -> &'static str {
        match self {
            InstallKind::Dev => "development build",
            InstallKind::Web => "browser app",
            InstallKind::AppImage(_) => "AppImage",
            InstallKind::Flatpak(_) => "Flatpak",
            InstallKind::Snap { store: true } => "Snap",
            InstallKind::Snap { store: false } => "Snap (installed from a file)",
            InstallKind::Deb { .. } => ".deb package",
            InstallKind::Rpm => ".rpm package",
            InstallKind::LinuxTarball => ".tar.gz",
            InstallKind::WindowsMsi => "Windows installer (.msi)",
            InstallKind::WindowsMsiPerUser => "Windows installer (.msi), just for me",
            InstallKind::WindowsPortable => "portable .zip",
            InstallKind::WindowsExe => "standalone .exe",
            InstallKind::MacApp(_) => "macOS app",
            InstallKind::Other => "other",
        }
    }

    /// Release builds check; development builds, the browser app and the Flatpak (no network
    /// permission; Flatpak updates it) don't.
    pub fn checks(&self) -> bool {
        !matches!(self, InstallKind::Dev | InstallKind::Web | InstallKind::Flatpak(_))
    }

    /// The command that updates a package-managed installation, if there is one.
    pub fn update_command(&self, asset: Option<&str>) -> Option<String> {
        match self {
            InstallKind::Flatpak(id) => Some(format!("flatpak update {id}")),
            InstallKind::Snap { store: true } => Some("sudo snap refresh solidcraft".into()),
            InstallKind::Snap { store: false } => {
                Some(format!("sudo snap install --dangerous ./{}", asset.unwrap_or("solidcraft-linux-x86_64.snap")))
            }
            InstallKind::Deb { repo: true } => Some("sudo apt update && sudo apt upgrade".into()),
            InstallKind::Deb { repo: false } => Some(format!("sudo apt install ./{}", asset.unwrap_or("solidcraft-linux-x86_64.deb"))),
            InstallKind::Rpm => Some(format!("sudo dnf install ./{}", asset.unwrap_or("solidcraft-linux-x86_64.rpm"))),
            _ => None,
        }
    }
}

/// The release asset that installs or replaces this installation, by its fixed name
/// (docs/releasing.md: `solidcraft-windows-x64.msi`, `solidcraft-linux-x86_64.AppImage`, …), or
/// the versioned name for the packages without one. `arch` is `std::env::consts::ARCH`.
pub fn asset_name(kind: &InstallKind, arch: &str, version: &str) -> Option<String> {
    let unix = match arch {
        "x86_64" | "aarch64" => Some(arch),
        _ => None,
    };
    let windows = match arch {
        "x86_64" => Some("x64"),
        "aarch64" => Some("arm64"),
        "x86" => Some("x86"),
        _ => None,
    };
    let version = version.trim_start_matches('v');
    Some(match kind {
        InstallKind::AppImage(_) => format!("solidcraft-linux-{}.AppImage", unix?),
        InstallKind::Flatpak(_) => format!("solidcraft-linux-{}.flatpak", unix?),
        InstallKind::Snap { .. } => format!("solidcraft-linux-{}.snap", unix?),
        InstallKind::Deb { .. } => format!("solidcraft-linux-{}.deb", unix?),
        InstallKind::Rpm => format!("solidcraft-linux-{}.rpm", unix?),
        InstallKind::LinuxTarball => format!("solidcraft-{version}-linux-{}.tar.gz", unix?),
        InstallKind::WindowsMsi | InstallKind::WindowsMsiPerUser => format!("solidcraft-windows-{}.msi", windows?),
        InstallKind::WindowsPortable => format!("solidcraft-windows-{}-portable.zip", windows?),
        // The lone .exe updates from the portable zip: the same solidcraft.exe, compressed (the
        // raw x64 .exe is 2-3 times the download). Releases without the zip fall back to the .exe
        // (`Release::asset_for`).
        InstallKind::WindowsExe => format!("solidcraft-windows-{}-portable.zip", windows?),
        InstallKind::MacApp(_) => format!("solidcraft-macos-{}.dmg", unix?),
        InstallKind::Dev | InstallKind::Web | InstallKind::Other => return None,
    })
}

// ---- releases ---------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
}

/// The parts of a GitHub release an update needs.
#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub tag: String,
    pub name: String,
    /// Release notes (Markdown).
    pub notes: String,
    /// The release's page.
    pub page: String,
    pub assets: Vec<Asset>,
    /// Answered by the organization's update feed (policy `UpdateFeedUrl`), not by GitHub.
    pub from_feed: bool,
    /// The notes in the interface language, from the release's `release-notes.<lang>.md` asset
    /// (#7575). None when the release has no such asset for the language the check ran in.
    pub translated_notes: Option<TranslatedNotes>,
    /// The translated notes' download met GitHub's rate limit, which asked to wait this many
    /// seconds. The release itself came, and the window shows its English notes.
    pub notes_retry_after_s: Option<u64>,
}

/// Release notes in one interface language.
#[derive(Clone, Debug, PartialEq)]
pub struct TranslatedNotes {
    /// The interface language the notes were fetched for (a catalog id such as `pt-BR`).
    pub language: String,
    /// The notes (Markdown).
    pub notes: String,
}

/// English needs no translated notes: the release's own notes are English.
fn is_english(language: &str) -> bool {
    language == "en" || language.starts_with("en-")
}

/// The release assets that may hold the notes in `language`, most specific first: `pt-BR` looks
/// for `release-notes.pt-BR.md`, then `release-notes.pt.md`. English, and anything that isn't a
/// language tag, looks for none.
pub fn translated_notes_assets(language: &str) -> Vec<String> {
    let tag = !language.is_empty()
        && language.len() <= 35
        && language.split('-').all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric()));
    if !tag || is_english(language) {
        return Vec::new();
    }
    let mut names = vec![format!("release-notes.{language}.md")];
    if let Some((base, _)) = language.split_once('-') {
        names.push(format!("release-notes.{base}.md"));
    }
    names
}

/// Cut notes longer than [`MAX_NOTES`] at a character boundary and mark the cut.
fn bound_notes(mut notes: String) -> String {
    if notes.len() > MAX_NOTES {
        let mut cut = MAX_NOTES;
        while !notes.is_char_boundary(cut) {
            cut -= 1;
        }
        notes.truncate(cut);
        notes.push_str("\n\n…");
    }
    notes
}

impl Release {
    /// A `releases/latest` answer. Drafts and prereleases are refused (GitHub never returns them
    /// there, but the answer comes from the network).
    pub fn parse(json: &[u8]) -> Result<Release, FetchError> {
        Self::parse_as(json, false)
    }

    /// The answer of an organization's own update feed (policy `UpdateFeedUrl`): the same shape,
    /// but its pages and assets may live on any https server, and it must list `SHA256SUMS.txt`
    /// (nothing is installed without it).
    pub fn parse_feed(json: &[u8]) -> Result<Release, FetchError> {
        let mut release = Self::parse_as(json, true)?;
        if !release.assets.iter().any(|a| a.name == install::SUMS) {
            return Err(FetchError::Failed(format!("the feed's release lists no {}", install::SUMS)));
        }
        release.from_feed = true;
        Ok(release)
    }

    fn parse_as(json: &[u8], custom: bool) -> Result<Release, FetchError> {
        let ours = |url: &str| if custom { url.get(..8).is_some_and(|scheme| scheme.eq_ignore_ascii_case("https://")) } else { is_release_url(url) };
        if json.len() > MAX_RELEASE_BYTES {
            return Err(FetchError::Failed("release response is too large".into()));
        }
        let v: Value = serde_json::from_slice(json).map_err(|e| FetchError::Failed(format!("unexpected answer from GitHub: {e}")))?;
        let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        if v.get("draft").and_then(Value::as_bool).unwrap_or(false) || v.get("prerelease").and_then(Value::as_bool).unwrap_or(false) {
            return Err(FetchError::Failed("the latest release is a prerelease".into()));
        }
        let tag = s("tag_name");
        if parse_version(&tag).is_none() {
            return Err(FetchError::Failed(format!("the latest release's tag `{}` isn't a version", tag.chars().take(40).collect::<String>())));
        }
        let notes = bound_notes(s("body"));
        let page = Some(s("html_url")).filter(|u| ours(u)).unwrap_or_else(|| RELEASES_PAGE.to_string());
        let assets = v
            .get("assets")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(MAX_ASSETS)
            .filter_map(|a| {
                let name = a.get("name")?.as_str()?.to_string();
                let url = a.get("browser_download_url")?.as_str()?.to_string();
                ours(&url).then(|| Asset { name, url, size: a.get("size").and_then(Value::as_u64).unwrap_or(0) })
            })
            .collect();
        Ok(Release {
            name: Some(s("name")).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| format!("SolidCraft {tag}")),
            tag,
            notes,
            page,
            assets,
            from_feed: false,
            translated_notes: None,
            notes_retry_after_s: None,
        })
    }

    /// Fetch the notes in `language` when the release lists an asset for it
    /// ([`translated_notes_assets`]). English, and a release without such an asset, ask nothing
    /// more. A failed or unusable download leaves the English notes: the check itself succeeded.
    pub fn fetch_translated_notes(&mut self, language: &str, get: &HttpGet) {
        let names = translated_notes_assets(language);
        let Some(asset) = names.iter().find_map(|name| self.assets.iter().find(|a| &a.name == name)) else { return };
        if asset.size > MAX_RELEASE_BYTES as u64 {
            log::info!("update check: {} is too large; the notes stay in English", asset.name);
            return;
        }
        let bytes = match get(&asset.url) {
            Err(FetchError::RateLimited { retry_after_s }) => {
                log::info!("update check: {} met GitHub's rate limit; the notes stay in English", asset.name);
                self.notes_retry_after_s = Some(retry_after_s);
                return;
            }
            other => other,
        };
        let notes = bytes.map_err(|e| e.to_string()).and_then(|bytes| String::from_utf8(bytes).map_err(|e| e.to_string()));
        match notes {
            Ok(notes) if !notes.trim().is_empty() => {
                self.translated_notes = Some(TranslatedNotes { language: language.to_string(), notes: bound_notes(notes) })
            }
            Ok(_) => log::info!("update check: {} is empty; the notes stay in English", asset.name),
            Err(e) => log::info!("update check: {} failed ({e}); the notes stay in English", asset.name),
        }
    }

    /// The notes to show in `language`, and whether to say that they are English only: the
    /// translated notes when they were fetched for `language`, else the release's own notes.
    pub fn notes_in(&self, language: &str) -> (&str, bool) {
        match &self.translated_notes {
            Some(t) if t.language == language => (&t.notes, false),
            _ => (&self.notes, !is_english(language) && !self.notes.trim().is_empty()),
        }
    }

    /// The version without the `v`.
    pub fn version(&self) -> &str {
        self.tag.trim_start_matches('v')
    }

    /// The asset that fits `kind` on `arch`, if this release has it.
    pub fn asset_for(&self, kind: &InstallKind, arch: &str) -> Option<&Asset> {
        let name = asset_name(kind, arch, self.version())?;
        self.assets.iter().find(|a| a.name == name).or_else(|| {
            // A release without the portable zip: the raw x64 .exe it has always had.
            let lone = format!("SolidCraft-{}-windows-x64.exe", self.version());
            (*kind == InstallKind::WindowsExe && arch == "x86_64").then(|| self.assets.iter().find(|a| a.name == lone)).flatten()
        })
    }

    /// What Download opens: the fitting file, else the release page. Package-managed
    /// installations get the page (their package manager does the update).
    pub fn download_url(&self, kind: &InstallKind, arch: &str) -> &str {
        if kind.system_managed() {
            return &self.page;
        }
        self.asset_for(kind, arch).map_or(self.page.as_str(), |a| a.url.as_str())
    }
}

// ---- what is remembered -----------------------------------------------------------------------

/// Update bookkeeping, kept with the preferences (not design data). Times are Unix seconds.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Memo {
    /// When the last check finished (successfully or not).
    pub last_check: f64,
    /// The next automatic check while the app stays open: a day after a successful one, an hour
    /// after a failed one. A new start doesn't wait for it.
    pub next_check: f64,
    /// GitHub's rate limit was reached: no request at all before this, not even Check now.
    pub rate_limited_until: f64,
    /// Skip this version: its button never shows (a later version's does).
    pub skipped: String,
    /// Remind me later: no button before this time.
    pub remind_after: f64,
}

impl Memo {
    /// An automatic check is due. `launch`: no automatic check has run since SolidCraft started,
    /// so one is due whatever the daily schedule says (someone who started yesterday's version
    /// this morning hears about today's release at the next start). GitHub's rate limit always
    /// holds. A clock set back by more than a day counts as due.
    pub fn due(&self, now: f64, launch: bool) -> bool {
        self.due_every(now, launch, CHECK_INTERVAL_S)
    }

    /// [`Memo::due`] with `interval_s` between checks (see [`check_interval_s`]).
    pub fn due_every(&self, now: f64, launch: bool, interval_s: f64) -> bool {
        let limited = now < self.rate_limited_until && self.rate_limited_until - now <= CHECK_INTERVAL_S;
        !limited && (launch || now >= self.next_check || self.next_check - now > interval_s)
    }

    /// The Update button shows for `release`.
    pub fn offers(&self, release: &Release, current: &str, now: f64) -> bool {
        is_newer(&release.tag, current) && !same_version(&self.skipped, &release.tag) && now >= self.remind_after
    }

    pub fn skip(&mut self, release: &Release) {
        self.skipped = release.version().to_string();
    }

    pub fn remind_later(&mut self, now: f64) {
        self.remind_after = now + REMIND_DELAY_S;
    }

    /// A check finished: the next one is a day later after a success, an hour after a failure,
    /// and after a rate limit as long as GitHub said (at least a minute, at most a day).
    pub fn checked(&mut self, now: f64, result: &Result<Release, FetchError>) {
        self.checked_every(now, result, CHECK_INTERVAL_S);
    }

    /// [`Memo::checked`] with `interval_s` after a success; a failure and a rate limit wait as before.
    pub fn checked_every(&mut self, now: f64, result: &Result<Release, FetchError>, interval_s: f64) {
        let wait = |retry_after_s: u64| (retry_after_s as f64).clamp(60.0, CHECK_INTERVAL_S);
        self.last_check = now;
        self.next_check = now
            + match result {
                Ok(release) => release.notes_retry_after_s.map_or(interval_s, |s| interval_s.max(wait(s))),
                Err(FetchError::Failed(_)) => RETRY_AFTER_FAILURE_S,
                Err(FetchError::RateLimited { retry_after_s }) => wait(*retry_after_s),
            };
        match result {
            Err(FetchError::RateLimited { retry_after_s }) => self.rate_limited_until = now + wait(*retry_after_s),
            // The release came, but its translated notes met the rate limit: honour it too.
            Ok(Release { notes_retry_after_s: Some(s), .. }) => self.rate_limited_until = now + wait(*s),
            _ => {}
        }
    }
}

fn same_version(a: &str, b: &str) -> bool {
    !a.is_empty() && a.trim_start_matches('v') == b.trim_start_matches('v')
}

/// Now, in Unix seconds (works in the browser too).
pub fn unix_now() -> f64 {
    web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

// ---- the running state ------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Status {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Failed(String),
}

#[derive(Default)]
pub struct Updater {
    /// The installation, looked up at the first frame.
    pub kind: Option<InstallKind>,
    /// What manages this copy (`SOLIDCRAFT_MANAGED_BY`, or a launcher's record), looked up with
    /// the installation: Some(None) is "nothing does".
    pub managed: Option<Option<String>>,
    pub status: Status,
    /// The newest release found (whether or not it is offered).
    pub release: Option<Release>,
    /// The Update window is open.
    pub open: bool,
    /// The check in flight, and whether Check now started it.
    rx: Option<(Receiver<Result<Release, FetchError>>, bool)>,
    started: bool,
    /// An automatic check has started since launch (until then one is due at once).
    launch_checked: bool,
    /// `SOLIDCRAFT_UPDATE_CHECK=0`: no checks at all.
    off: bool,
    /// When Check now was last pressed (Unix seconds).
    last_manual: f64,
    /// A release given by `SOLIDCRAFT_UPDATE_FEED` (a file), for tests and screenshots.
    feed: Option<PathBuf>,
    /// The one-click update in progress (`install`).
    job: Option<(Receiver<Result<install::Outcome, String>>, Arc<install::Progress>)>,
    /// The last one-click update's result.
    pub installed: Option<Result<install::Outcome, String>>,
    /// The version on disk when another program put it there while this one runs ([`look_for_replaced`]).
    replaced: Option<String>,
    /// A program for the host to start as SolidCraft exits (restart, installer).
    launch: Option<(PathBuf, Vec<String>)>,
    /// The host should drop process-local graphics fallback overrides for this restart.
    graphics_restart: bool,
    /// The program to start once the other SolidCraft programs are closed ([`hand_off`]).
    pending: Option<(PathBuf, Vec<String>)>,
    /// Closing them, in the background: what still runs afterwards.
    closing: Option<Receiver<Vec<others::Other>>>,
    /// Still running after closing: the update waits for them, and the Update window says so.
    pub blocked: Vec<others::Other>,
    /// What quitting does about the other programs from this installation (at_quit.rs).
    pub at_quit: at_quit::AtQuit,
}

impl Updater {
    /// The installation (looked up on first use).
    pub fn kind(&mut self) -> &InstallKind {
        self.kind.get_or_insert_with(this_install)
    }

    /// The launcher that updates this copy, if one does (looked up on first use).
    pub fn managed_by(&mut self) -> Option<&str> {
        if self.managed.is_none() {
            let kind = self.kind().clone();
            self.managed = Some(this_managed_by(&kind));
        }
        self.managed.as_ref()?.as_deref()
    }
}

/// The Update button shows.
pub fn offered(app: &SolveApp) -> Option<&Release> {
    let r = app.updater.release.as_ref()?;
    (approved(r, app.policy.update_max_version()) && app.preferences.update.offers(r, current_version(), unix_now())).then_some(r)
}

/// Checks may run here: a release build with the host's HTTP client, or a test feed, unless the
/// organization's policy turned checks off.
pub fn available(app: &mut SolveApp) -> bool {
    !STORE_BUILD
        && !app.updater.off
        && app.policy.mandatory.check_for_updates() != Some(false)
        && (app.updater.feed.is_some() || (app.services.http_get.is_some() && app.updater.kind().checks()))
}

/// Quitting to restart or install was cancelled (a "save changes?" answered Cancel): the next quit
/// starts nothing. A store build restarts for a graphics setting too, though it installs nothing.
fn forget_cancelled_restart(app: &mut SolveApp) {
    if app.updater.launch.is_some() && app.docs.quitting.is_none() && !app.quit_requested {
        app.updater.launch = None;
        app.updater.graphics_restart = false;
    }
}

/// The version of the `.app` on disk, when it is not the one that runs: on macOS a user can drag a
/// new version over an open one, and the system then may not make its file dialogs any more (#37497).
/// The bundle has the version without a nightly's or candidate's suffix, so only the numbers count.
/// The store build has no Update window: the store replaces the app and says so itself.
fn version_on_disk(app: &mut SolveApp) -> Option<String> {
    if STORE_BUILD {
        return None;
    }
    let InstallKind::MacApp(bundle) = app.updater.kind() else { return None };
    let found = solidcraft_engine::slicers::bundle_version(bundle)?;
    let numbers = |v: &str| parse_version(v).map(|v| (v.major, v.minor, v.patch));
    (numbers(&found)? != numbers(current_version())?).then_some(found)
}

/// Look whether the app on disk was replaced, and return its version. The Update window opens for it
/// once, with Restart now.
pub(crate) fn look_for_replaced(app: &mut SolveApp) -> Option<&str> {
    let found = version_on_disk(app);
    if found != app.updater.replaced {
        app.updater.open |= found.is_some();
        app.updater.replaced = found;
    }
    app.updater.replaced.as_deref()
}

/// Per frame: the first frame of each launch starts an automatic check, the open app checks
/// again once a day (an hour after a failure), and a finished check is collected.
pub fn tick(app: &mut SolveApp, ctx: &egui::Context) {
    if STORE_BUILD {
        forget_cancelled_restart(app);
        return;
    }
    poll_install(app);
    poll_closing(app);
    at_quit::tick(app, ctx);
    if app.updater.closing.is_some() {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
    forget_cancelled_restart(app);
    // The user comes back from Finder, or from whatever else installs a new version.
    if ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::WindowFocused(true)))) {
        look_for_replaced(app);
    }
    if !app.updater.started {
        app.updater.started = true;
        #[cfg(not(target_arch = "wasm32"))]
        {
            install::clean_up_after_update(std::env::current_exe().ok().as_deref());
            // Only the Windows relaunch writes the installer's exit code; elsewhere the shared
            // temporary folder is not read at all (another user could put a FIFO there).
            #[cfg(windows)]
            if let Some(why) = std::env::current_exe()
                .ok()
                .and_then(|exe| install::take_install_result(&install::install_result_file(&exe), &exe))
                .and_then(install::not_installed)
            {
                let message = match why {
                    install::NotInstalled::InstallerBusy => tr!("update.not_installed_busy").to_string(),
                    install::NotInstalled::Failed(code) => tr!("update.not_installed", code = &code.to_string()).to_string(),
                };
                app.set_status(message, true);
            }
            if std::env::var("SOLIDCRAFT_UPDATE_CHECK").is_ok_and(|v| v == "0") {
                app.updater.off = true;
                return;
            }
            app.updater.feed = std::env::var_os("SOLIDCRAFT_UPDATE_FEED").map(PathBuf::from);
        }
    }
    poll(app);
    let now = unix_now();
    let launch = !app.updater.launch_checked;
    if app.updater.job.is_none()
        && app.updater.rx.is_none()
        && crate::policy::check_updates(app)
        && app.preferences.update.due_every(now, launch, check_interval_s(app.policy.mandatory.update_check_hours()))
        && available(app)
    {
        app.updater.launch_checked = true;
        start(app, ctx, false);
    }
}

/// Check now (Help or Preferences): show progress and the result, ignoring the daily interval,
/// but not GitHub's rate limit. A check already in flight serves the manual request too.
pub fn check_now(app: &mut SolveApp, ctx: &egui::Context) {
    if STORE_BUILD {
        return;
    }
    app.updater.open = true;
    // Keep a download or a completed installation on screen without starting another check.
    if app.updater.job.is_some() || app.updater.installed.as_ref().is_some_and(Result::is_ok) || !available(app) {
        return;
    }
    if let Some((_, manual)) = &mut app.updater.rx {
        *manual = true;
        app.updater.last_manual = unix_now();
        return;
    }
    let now = unix_now();
    if now - app.updater.last_manual < MANUAL_COOLDOWN_S {
        return;
    }
    if now < app.preferences.update.rate_limited_until {
        let wait = (app.preferences.update.rate_limited_until - now).max(0.0) as u64;
        app.updater.status = Status::Failed(FetchError::RateLimited { retry_after_s: wait }.to_string());
        return;
    }
    app.updater.last_manual = now;
    start(app, ctx, true);
}

/// Fetch the same bounded feed for automatic checks and an explicit installation. With the
/// organization's `feed_url` (policy `UpdateFeedUrl`) only that feed is asked; when it fails for
/// any reason (down, unusable answer, no `SHA256SUMS.txt`) the check fails with one log line and
/// GitHub is never asked. The next check tries the feed again.
fn fetch_latest(feed: Option<&Path>, http: Option<&HttpGet>, feed_url: Option<&str>) -> Result<Release, FetchError> {
    if let (None, Some(url), Some(get)) = (feed, feed_url, http) {
        return get(url)
            .and_then(|body| Release::parse_feed(&body))
            .inspect_err(|e| log::warn!("update feed {url} failed ({e}); this check fails and is retried at the next check"));
    }
    use std::io::Read;
    let body = match (feed, http) {
        (Some(path), _) => {
            let file = std::fs::File::open(path).map_err(|e| FetchError::Failed(e.to_string()))?;
            let mut body = Vec::new();
            file.take(MAX_RELEASE_BYTES as u64 + 1).read_to_end(&mut body).map_err(|e| FetchError::Failed(e.to_string()))?;
            body
        }
        (None, Some(get)) => get(LATEST_API)?,
        (None, None) => return Err(FetchError::Failed("no network client".into())),
    };
    Release::parse(&body)
}

/// An absent policy preserves the existing offer rules.
fn approved(release: &Release, cap: Option<&semver::Version>) -> bool {
    cap.is_none_or(|cap| parse_version(&release.tag).is_some_and(|v| v.cmp_precedence(cap).is_le()))
}

fn fetch_approved(feed: Option<&Path>, http: Option<&HttpGet>, url: Option<&str>, cap: Option<&semver::Version>) -> Result<Release, FetchError> {
    let latest = fetch_latest(feed, http, url)?;
    if !approved(&latest, cap)
        && feed.is_none()
        && url.is_none()
        && let (Some(get), Some(cap)) = (http, cap)
    {
        let tag_url = format!("https://api.github.com/repos/tangency-labs/solidcraft/releases/tags/v{cap}");
        match get(&tag_url).and_then(|body| Release::parse(&body)) {
            Ok(release) if approved(&release, Some(cap)) => return Ok(release),
            Err(e @ FetchError::RateLimited { .. }) => return Err(e),
            _ => {}
        }
    }
    Ok(latest)
}

fn approval_notice(app: &SolveApp) -> Option<String> {
    let cap = app.policy.update_max_version()?;
    let release = app.updater.release.as_ref()?;
    if approved(release, Some(cap)) {
        return None;
    }
    Some(tr!("update.approved_up_to", version = &cap.to_string()))
}

/// Shared by the bar's measurement and renderer.
pub(crate) fn pill_text(app: &SolveApp) -> Option<String> {
    approval_notice(app).or_else(|| offered(app).map(|release| tr!("update.button_version", version = release.version())))
}

fn start(app: &mut SolveApp, ctx: &egui::Context, manual: bool) {
    let (tx, rx) = std::sync::mpsc::channel();
    app.updater.status = Status::Checking;
    app.updater.rx = Some((rx, manual));
    let feed = app.updater.feed.clone();
    let http = app.services.http_get.clone();
    let feed_url = app.policy.update_feed_url().map(str::to_string);
    let cap = app.policy.update_max_version().cloned();
    // The worker has no language scope: carry the interface language to it.
    let language = solidcraft_ui_text::effective_language(&app.preferences.language);
    let fetch = move || -> Result<Release, FetchError> {
        let mut release = fetch_approved(feed.as_deref(), http.as_ref(), feed_url.as_deref(), cap.as_ref())?;
        if let Some(get) = &http {
            release.fetch_translated_notes(language, get);
        }
        Ok(release)
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        let ctx = ctx.clone();
        let spawned = std::thread::Builder::new().name("update-check".into()).spawn(move || {
            let _ = tx.send(fetch());
            ctx.request_repaint();
        });
        if let Err(error) = spawned {
            app.updater.rx = None;
            app.updater.status = if manual { Status::Failed(error.to_string()) } else { Status::Idle };
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (ctx, tx, fetch);
        app.updater.rx = None;
        app.updater.status = Status::Idle;
    }
}

fn poll(app: &mut SolveApp) {
    let Some((rx, manual)) = &app.updater.rx else { return };
    let manual = *manual;
    let result = match rx.try_recv() {
        Ok(r) => r,
        Err(TryRecvError::Empty) => return,
        Err(TryRecvError::Disconnected) => Err(FetchError::Failed("the check stopped".into())),
    };
    app.updater.rx = None;
    let interval = check_interval_s(app.policy.mandatory.update_check_hours());
    app.preferences.update.checked_every(unix_now(), &result, interval);
    match result {
        Ok(release) => {
            let newer = is_newer(&release.tag, current_version());
            app.updater.status = if newer { Status::Idle } else { Status::UpToDate };
            if newer && manual {
                // Asked for: offer it even if it was skipped or put off. check_now already
                // opened the window; don't reopen it if the user closed it while checking.
                app.preferences.update.skipped.clear();
                app.preferences.update.remind_after = 0.0;
            }
            // The verified DMG belongs to the release selected when it was downloaded.
            // A later automatic check must not replace its version or notes while the
            // Quit and update action still opens that older prepared image (#18844).
            if app.updater.job.is_none()
                && !matches!(&app.updater.installed, Some(Ok(install::Outcome::DmgReady(_))))
                && app.updater.release.as_ref().is_none_or(|known| {
                    !is_newer(&known.tag, &release.tag)
                        || (!approved(known, app.policy.update_max_version()) && approved(&release, app.policy.update_max_version()))
                })
            {
                app.updater.release = Some(release);
            }
        }
        Err(e) => {
            log::info!("update check: {e}");
            app.updater.status = if manual { Status::Failed(e.to_string()) } else { Status::Idle };
        }
    }
}

// ---- one-click updates ------------------------------------------------------------------------

/// How this installation updates in place, when the host can download (None: Download only).
pub fn install_method(app: &mut SolveApp) -> Option<install::Method> {
    if STORE_BUILD {
        return None;
    }
    // A launcher updates its copies itself: no Update now, no replacing the AppImage under it.
    if app.updater.managed_by().is_some() {
        return None;
    }
    if app.services.http_get.is_none() || app.services.http_download.is_none() {
        return None;
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let exe = std::env::current_exe().ok();
        install::method(app.updater.kind(), exe.as_deref())
    }
    #[cfg(target_arch = "wasm32")]
    {
        None
    }
}

/// Re-check the feed, then download, verify and apply the newest release (Update now).
pub fn start_install(app: &mut SolveApp, ctx: &egui::Context) {
    let (Some(release), Some(method), Some(get), Some(download)) =
        (app.updater.release.clone(), install_method(app), app.services.http_get.clone(), app.services.http_download.clone())
    else {
        return;
    };
    if app.updater.job.is_some() {
        return;
    }
    if !approved(&release, app.policy.update_max_version()) || !is_newer(&release.tag, current_version()) {
        return;
    }
    let cap = app.policy.update_max_version().cloned();
    let kind = app.updater.kind().clone();
    let feed = app.updater.feed.clone();
    let feed_url = app.policy.update_feed_url().map(str::to_string);
    let progress = Arc::new(install::Progress::default());
    let (tx, rx) = std::sync::mpsc::channel();
    app.updater.installed = None;
    app.updater.job = Some((rx, progress.clone()));
    #[cfg(not(target_arch = "wasm32"))]
    {
        let ctx = ctx.clone();
        let staging = install::staging_dir();
        let net = install::Net { get, download, feed, feed_url, cap };
        let spawned = std::thread::Builder::new().name("update-install".into()).spawn(move || {
            let result = install::run(&release, &kind, &method, std::env::consts::ARCH, &net, &staging, &progress);
            let _ = tx.send(result);
            ctx.request_repaint();
        });
        if let Err(e) = spawned {
            app.updater.job = None;
            app.updater.installed = Some(Err(e.to_string()));
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (ctx, tx, release, method, get, download, kind, feed, feed_url, cap);
        app.updater.job = None;
    }
}

fn poll_install(app: &mut SolveApp) {
    let Some((rx, progress)) = &app.updater.job else { return };
    let received = rx.try_recv();
    if let Some((release, _)) = progress.selection() {
        app.updater.release = Some(release);
    }
    let result = match received {
        Ok(r) => r,
        Err(TryRecvError::Empty) => return,
        Err(TryRecvError::Disconnected) => Err("the update stopped".into()),
    };
    app.updater.job = None;
    // Cancel already cleared the job in the UI; ignore a late "cancelled" result so Offer returns
    // without an error banner (#8908).
    if matches!(&result, Err(e) if e == "cancelled" || e.contains("cancelled")) {
        app.updater.installed = None;
        return;
    }
    match &result {
        Ok(install::Outcome::Installer(program, args)) => {
            // The installer replaces this program: start it once SolidCraft has closed. On
            // Windows the installer is followed by the new version (see install::relaunch_after).
            let launch = match std::env::current_exe() {
                #[cfg(windows)]
                Ok(exe) => install::relaunch_after(program, args, &exe, &install::install_result_file(&exe), std::process::id()),
                _ => (program.clone(), args.clone()),
            };
            hand_off(app, launch);
        }
        // A verified macOS disk image waits for an explicit Quit and update action.
        // Starting Finder while the old app is running makes dragging the new bundle fail.
        Ok(install::Outcome::DmgReady(_)) => {}
        Ok(install::Outcome::Restart(_)) => {}
        Err(e) => log::warn!("update: {e}"),
    }
    app.updater.installed = Some(result);
}

/// Quit using the normal save/Discard/Cancel prompts and open the verified macOS disk
/// image only after the old executable has fully exited (#18844). Cancellation clears the
/// pending launch, while the verified DMG remains available for a later attempt.
pub fn quit_and_open_dmg(app: &mut SolveApp) {
    if let Some(Ok(install::Outcome::DmgReady(dmg))) = &app.updater.installed {
        if !dmg.is_file() {
            // The staged image can disappear while the Update window is open.
            // Never quit the app for an installer that is no longer available.
            app.updater.installed = None;
            return;
        }
        let launch = install::open_dmg_after_exit(dmg, std::process::id());
        hand_off(app, launch);
    }
}

/// Hand over to the installer or the disk image (`launch`, started as SolidCraft exits), once no
/// other SolidCraft program runs from the installation it replaces (#33082, #30745, #22835): MCP
/// servers that AI apps keep running are closed first, in the background; another SolidCraft
/// window stops the update until the user closes it or chooses Close them and update.
fn hand_off(app: &mut SolveApp, launch: (PathBuf, Vec<String>)) {
    app.updater.pending = Some(launch);
    close_others(app, false);
}

/// Close the other programs (the programs at work and the windows too when `windows`), then go on
/// with the hand-off.
fn close_others(app: &mut SolveApp, windows: bool) {
    if app.updater.closing.is_some() || app.updater.pending.is_none() {
        return;
    }
    app.updater.blocked.clear();
    let exe = std::env::current_exe().ok();
    let root = exe.as_deref().and_then(|exe| others::installation(&install::method(app.updater.kind(), Some(exe))?, exe));
    let Some(root) = root else {
        // Nothing here holds the installation's files (an AppImage, a portable folder, a test).
        finish_hand_off(app);
        return;
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new().name("update-close-others".into()).spawn(move || {
        let reports = solidcraft_engine::io::at_work::read();
        let found = others::find(&solidcraft_engine::io::processes::list(), std::process::id(), &root, &reports);
        let still = if found.is_empty() { found } else { others::close(&found, windows, &others::system()) };
        let _ = tx.send(still);
    });
    match spawned {
        Ok(_) => app.updater.closing = Some(rx),
        Err(e) => {
            // Without the check, the update goes on as before: the installer closes what it can.
            log::warn!("update: cannot look for other SolidCraft programs: {e}");
            finish_hand_off(app);
        }
    }
}

fn poll_closing(app: &mut SolveApp) {
    let Some(rx) = &app.updater.closing else { return };
    let still = match rx.try_recv() {
        Ok(still) => still,
        Err(TryRecvError::Empty) => return,
        Err(TryRecvError::Disconnected) => Vec::new(),
    };
    app.updater.closing = None;
    if still.is_empty() {
        finish_hand_off(app);
    } else {
        log::info!("update: waiting for other SolidCraft programs: {}", others::describe(&still));
        app.updater.blocked = still;
        app.updater.open = true;
    }
}

/// Quit (asking about unsaved designs) and start the pending installer or disk image.
fn finish_hand_off(app: &mut SolveApp) {
    if let Some(launch) = app.updater.pending.take() {
        app.updater.launch = Some(launch);
        app.updater.graphics_restart = false;
        crate::documents::request_quit(app);
    }
}

/// Close them and update: end the programs at work and ask the other SolidCraft windows to close
/// too, then go on.
pub fn close_others_and_update(app: &mut SolveApp) {
    close_others(app, true);
}

/// Restart now: close (asking about unsaved designs), then start the new version.
pub fn restart(app: &mut SolveApp) {
    if let Some(Ok(install::Outcome::Restart(program))) = &app.updater.installed {
        app.updater.launch = Some((program.clone(), Vec::new()));
        app.updater.graphics_restart = false;
        crate::documents::request_quit(app);
    }
}

/// Restart now, when the app on disk was replaced: macOS opens the new one as it does from Finder.
fn restart_replaced(app: &mut SolveApp) {
    // Gone since it was offered: quitting would open nothing.
    if look_for_replaced(app).is_none() {
        app.updater.open = false;
        return;
    }
    if let InstallKind::MacApp(bundle) = app.updater.kind().clone() {
        app.updater.launch = Some(("/usr/bin/open".into(), vec!["-n".into(), bundle.display().to_string()]));
        app.updater.graphics_restart = false;
        crate::documents::request_quit(app);
    }
}

/// Apply a saved graphics choice through the ordinary quit/save flow. Cancellation
/// leaves the app open and tick clears the scheduled relaunch.
pub fn restart_graphics(app: &mut SolveApp) {
    if let Some(launch) = app.services.graphics_restart.clone() {
        app.updater.launch = Some(launch);
        app.updater.graphics_restart = true;
        crate::documents::request_quit(app);
    }
}

/// Whether the pending launch applies graphics settings, consumed by the native host.
pub fn take_graphics_restart(app: &mut SolveApp) -> bool {
    std::mem::take(&mut app.updater.graphics_restart) && app.updater.launch.is_some()
}

/// For the Windows host, as SolidCraft closes and its window still shows: the command that runs the
/// downloaded installer, if that is what comes next. Windows opens the installer's permission
/// prompt behind other windows unless it is started by the program in front. The command waits for
/// this process to end ([`install::relaunch_after`]). Every other start is left to [`take_launch`].
pub fn take_installer(app: &mut SolveApp) -> Option<(PathBuf, Vec<String>)> {
    if app.updater.graphics_restart || !matches!(app.updater.installed, Some(Ok(install::Outcome::Installer(..)))) {
        return None;
    }
    app.updater.launch.take()
}

/// For the host, as SolidCraft exits: the program to start (the new version, an installer).
pub fn take_launch(app: &mut SolveApp) -> Option<(PathBuf, Vec<String>)> {
    app.updater.launch.take()
}

// ---- user interface ---------------------------------------------------------------------------

/// The application bar's Update pill ("Update to 0.14.0"), at the right of `span`: it opens and
/// closes the Update window. Returns its rect (None: not shown).
pub fn button(app: &mut SolveApp, ui: &mut egui::Ui, span: egui::Rect, labeled: bool) -> Option<egui::Rect> {
    let version = offered(app)?.version().to_string();
    // "Update to 0.14.0" while the document tabs keep room; a short "Update" when they would be
    // squeezed; the icon alone in a narrow bar.
    let full = tr!("update.button_version", version = &version);
    let labels = [full.as_str(), tr!("update.button")];
    let (rect, response) = crate::toolbar::offer_pill(ui, span, labeled, &labels, TAB_ROOM, "update", "titlebar:update", false)?;
    if response.backing_on_hover_text(tr!("update.available", version = &version)).clicked() {
        app.updater.open = !app.updater.open;
    }
    Some(rect)
}

/// How often the Update card shows how far the download is. Each time draws the whole window: on
/// the software renderer ten times a second took every core for as long as it lasted (#30323).
const PROGRESS_EVERY: std::time::Duration = std::time::Duration::from_secs(1);

/// The Update card.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    if !app.updater.open {
        return;
    }
    if let Some(version) = app.updater.replaced.clone() {
        show_replaced(app, ctx, &version);
        return;
    }
    // The verified DMG can be gone: another instance's update clears downloads
    // older than a day, and the user can empty the cache. Then offer a fresh download
    // instead of promising a Quit and update action that cannot open anything (#18844).
    if matches!(&app.updater.installed, Some(Ok(install::Outcome::DmgReady(path))) if !path.is_file()) {
        app.updater.installed = None;
    }
    if app.updater.job.is_none()
        && !app.updater.installed.as_ref().is_some_and(Result::is_ok)
        && (matches!(app.updater.status, Status::Checking | Status::Failed(_)) || offered_or_newer(app).is_none())
    {
        show_check_status(app, ctx);
        return;
    }
    let Some(release) = app.updater.release.clone() else { return };
    let kind = app.updater.kind().clone();
    let install = install_method(app);
    let managed = app.updater.managed_by().map(str::to_string);
    let arch = std::env::consts::ARCH;
    let t = Tokens::get();
    let language = solidcraft_ui_text::effective_language(&app.preferences.language);
    let one_click = install.is_some() && !matches!(app.updater.installed, Some(Err(_)));
    let downloading = app.updater.job.is_some();
    let state = match &app.updater.installed {
        _ if downloading => State::Downloading,
        Some(Ok(install::Outcome::Restart(_))) => State::Restart,
        Some(Ok(install::Outcome::Installer(..))) => State::Started,
        Some(Ok(install::Outcome::DmgReady(_))) => State::ReadyDmg,
        _ => State::Offer,
    };
    let primary = match (&install, one_click) {
        (Some(install::Method::Msi { .. }), true) => tr!("update.install_msi"),
        (Some(install::Method::Dmg), true) => tr!("update.prepare_dmg"),
        (Some(_), true) => tr!("update.update_now"),
        _ if kind.system_managed() => tr!("update.release_page"),
        _ => tr!("update.download"),
    };
    let download = if kind.system_managed() { tr!("update.release_page") } else { tr!("update.download") };
    // Other SolidCraft programs from this installation being closed, or still open (#33082).
    let closing = app.updater.closing.is_some();
    let blocked = (!app.updater.blocked.is_empty()).then(|| others::describe(&app.updater.blocked));
    // Where windows are not asked to close (macOS, Linux), the user closes them: the card says
    // so, and its button waits for them.
    let user_closes = !others::ASKS_WINDOWS && app.updater.blocked.iter().any(|o| o.role == others::Role::Window);
    let handing_off = matches!(state, State::Started | State::ReadyDmg);
    let (ok, cancel, apply) = match state {
        _ if handing_off && closing => ("", tr!("ui.close"), None),
        _ if handing_off && blocked.is_some() && user_closes => (tr!("update.update_when_closed"), tr!("ui.close"), None),
        _ if handing_off && blocked.is_some() => (tr!("update.close_others_and_update"), tr!("ui.close"), None),
        State::Downloading => ("", tr!("ui.cancel"), None),
        State::Restart => (tr!("update.restart"), tr!("update.restart_later"), None),
        State::ReadyDmg => (tr!("update.quit_and_update"), tr!("ui.close"), None),
        State::Started => ("", tr!("ui.close"), None),
        // Managed: nothing here installs or downloads; the launcher does.
        State::Offer if managed.is_some() => ("", tr!("update.later"), Some(tr!("update.skip"))),
        State::Offer => (primary, tr!("update.later"), Some(tr!("update.skip"))),
    };
    let id = egui::Id::unique("sc_update");
    let mut also_download = false;
    let (closed, answer) =
        ui_kit::Window::new(id, "update", tr!("update.title")).cards(1.7).actions(ok, cancel, apply).wrap_actions().show(ctx, true, |ui| {
            ui_kit::text(ui, &tr!("update.available", version = release.version()), ui_kit::Text::Report("available", false));
            ui_kit::text(ui, &tr!("update.you_have", version = current_version()), ui_kit::Text::Note("have"));
            if let Some(message) = approval_notice(app) {
                ui_kit::text(ui, &message, ui_kit::Text::Note("approval"));
            }
            let (notes, english_only) = release.notes_in(language);
            if english_only {
                ui_kit::text(ui, tr!("update.notes_english_only"), ui_kit::Text::Note("notes_english_only"));
            }
            ui_kit::list_frame(ui, "release_notes", |ui| {
                ui.set_width(ui.available_width());
                egui::ScrollArea::vertical().max_height(260.0).auto_shrink([false, true]).show(ui, |ui| {
                    if notes.trim().is_empty() {
                        ui_kit::text(ui, tr!("update.no_notes"), ui_kit::Text::Note("no_notes"));
                    } else {
                        markdown(ui, notes, &t);
                    }
                });
            });
            let asset = release.asset_for(&kind, arch).map(|a| a.name.clone());
            if let Some(manager) = &managed {
                ui_kit::text(ui, &tr!("update.managed", manager = manager), ui_kit::Text::Report("managed", false));
            } else if let Some(cmd) = kind.update_command(asset.as_deref()) {
                let how = match kind {
                    InstallKind::Deb { repo: false } | InstallKind::Rpm | InstallKind::Snap { store: false } => "update.package_hint",
                    _ => "update.system_hint",
                };
                ui_kit::text(ui, &solidcraft_ui_text::format(how, &[("kind", kind.label())]), ui_kit::Text::Report("how", false));
                ui_kit::label_actions(ui, &cmd, |ui| {
                    if ui_kit::button(ui, tr!("update.copy"), ui_kit::Button::Small).clicked() {
                        ui.ctx().copy_text(cmd.clone());
                    }
                });
            } else if let Some(name) = asset.as_ref().filter(|_| app.updater.installed.as_ref().is_none_or(|r| r.is_err())) {
                ui_kit::text(ui, &tr!("update.file", file = name), ui_kit::Text::Note("file"));
            }
            match (&state, &app.updater.installed, &app.updater.job) {
                (State::Downloading, _, Some((_, progress))) => {
                    ui_kit::text(ui, &progress.message(), ui_kit::Text::Report("selection", false));
                    let done = progress.done.load(std::sync::atomic::Ordering::Relaxed);
                    let total = progress.total.load(std::sync::atomic::Ordering::Relaxed).max(1);
                    let mb = |b: u64| format!("{:.1}", b as f64 / 1_048_576.0);
                    ui_kit::text(ui, &tr!("update.downloading", done = &mb(done), total = &mb(total)), ui_kit::Text::Report("downloading", false));
                    ui_kit::progress(ui, "download", done as f32 / total as f32);
                    ui.ctx().request_repaint_after(PROGRESS_EVERY);
                }
                (State::Restart, ..) => {
                    ui_kit::text(ui, &tr!("update.installed", version = release.version()), ui_kit::Text::Report("installed", false));
                }
                (_, Some(Ok(install::Outcome::Installer(..))), _) => {
                    ui_kit::text(ui, tr!("update.installer_started"), ui_kit::Text::Report("installer", false));
                }
                (State::ReadyDmg, Some(Ok(install::Outcome::DmgReady(_))), _) => {
                    // The disk image stays closed until the app has quit. Show the actual
                    // order of operations, with the first step as the primary button.
                    ui_kit::text(ui, tr!("update.dmg_ready"), ui_kit::Text::Report("dmg_ready", false));
                    for (text, name) in [
                        (tr!("update.dmg_step_quit"), "dmg_step_quit"),
                        (tr!("update.dmg_step_copy"), "dmg_step_copy"),
                        (tr!("update.dmg_step_reopen"), "dmg_step_reopen"),
                    ] {
                        ui_kit::text(ui, text, ui_kit::Text::Note(name));
                    }
                }
                (_, Some(Err(e)), _) => {
                    ui_kit::text(ui, &tr!("update.install_failed", error = e), ui_kit::Text::Report("failed", true));
                }
                _ => {}
            }
            if handing_off && closing {
                ui_kit::text(ui, tr!("update.closing_others"), ui_kit::Text::Note("closing_others"));
            } else if let Some(what) = blocked.as_deref().filter(|_| handing_off) {
                let said =
                    if user_closes { tr!("update.others_running_close_yourself", what = what) } else { tr!("update.others_running", what = what) };
                ui_kit::text(ui, &said, ui_kit::Text::Report("others_running", true));
                if app.updater.blocked.iter().any(|o| o.busy) {
                    ui_kit::text(ui, tr!("update.others_at_work"), ui_kit::Text::Note("others_at_work"));
                }
            }
            // With a one-click install the footer's main action installs; the download stays one click away.
            if state == State::Offer && one_click {
                also_download = ui_kit::button(ui, download, ui_kit::Button::Normal).clicked();
            }
        });
    if let Some(area) = ctx.memory(|m| m.area_rect(id)) {
        crate::scenario::publish_rect("update:window", area);
    }
    let action = match (&state, answer) {
        (State::Offer, ui_kit::Action::Ok) if one_click => Some("install"),
        (State::Offer, ui_kit::Action::Ok) => Some("download"),
        (State::Offer, ui_kit::Action::Apply) => Some("skip"),
        (State::Offer, ui_kit::Action::Cancel) => Some("later"),
        (State::Offer, _) if also_download => Some("download"),
        (State::Started | State::ReadyDmg, ui_kit::Action::Ok) if blocked.is_some() => Some("close_others"),
        (State::Restart, ui_kit::Action::Ok) => Some("restart"),
        (State::ReadyDmg, ui_kit::Action::Ok) => Some("quit_dmg"),
        (State::Restart | State::ReadyDmg | State::Started, ui_kit::Action::Cancel) => Some("close"),
        (State::Downloading, ui_kit::Action::Cancel) => Some("cancel_download"),
        _ => None,
    };
    let now = unix_now();
    match action {
        Some("download") => {
            let url = release.download_url(&kind, arch).to_string();
            ctx.open_url(egui::OpenUrl::new_tab(url));
            app.updater.open = false;
        }
        Some("skip") => {
            app.preferences.update.skip(&release);
            app.updater.open = false;
        }
        Some("later") => {
            app.preferences.update.remind_later(now);
            app.updater.open = false;
        }
        Some("install") => start_install(app, ctx),
        Some("restart") => restart(app),
        Some("quit_dmg") => quit_and_open_dmg(app),
        Some("close_others") => close_others_and_update(app),
        Some("close") => app.updater.open = false,
        Some("cancel_download") => {
            // Drop the job from the UI at once so Cancel leaves "Downloading" immediately; the
            // worker still sees the flag and stops at the next feed/checksum/chunk check (#8908).
            if let Some((_, progress)) = app.updater.job.take() {
                progress.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            app.updater.installed = None;
        }
        _ if closed => app.updater.open = false,
        _ => {}
    }
}

/// The Update card when the app on disk is another version than the one that runs.
fn show_replaced(app: &mut SolveApp, ctx: &egui::Context, version: &str) {
    let id = egui::Id::unique("sc_update");
    let (closed, action) = ui_kit::Window::new(id, "update", tr!("update.title"))
        .cards(1.7)
        .actions(tr!("update.restart"), tr!("update.restart_later"), None)
        .wrap_actions()
        // It can open while a tool or a text field has the keys.
        .leave_keys_to_view()
        .no_default()
        .show(ctx, true, |ui| {
            ui_kit::text(ui, &tr!("update.installed", version = version), ui_kit::Text::Report("installed", false));
            ui_kit::text(ui, &tr!("update.you_have", version = current_version()), ui_kit::Text::Note("have"));
        });
    if let Some(area) = ctx.memory(|m| m.area_rect(id)) {
        crate::scenario::publish_rect("update:window", area);
    }
    match action {
        ui_kit::Action::Ok => restart_replaced(app),
        ui_kit::Action::Cancel => app.updater.open = false,
        _ if closed => app.updater.open = false,
        _ => {}
    }
}

/// Manual checks also have a visible result when no update can be offered.
fn check_status_message(app: &mut SolveApp) -> (String, bool) {
    if app.policy.mandatory.check_for_updates() == Some(false) {
        (tr!("policy.updates_off").to_string(), false)
    } else if !available(app) {
        (tr!("update.check_unavailable").to_string(), false)
    } else {
        match &app.updater.status {
            Status::Checking => (tr!("update.checking").to_string(), false),
            Status::UpToDate => (tr!("update.up_to_date").to_string(), false),
            Status::Failed(error) => (tr!("update.failed", error = error), true),
            Status::Idle => (tr!("update.check_unavailable").to_string(), false),
        }
    }
}

fn show_check_status(app: &mut SolveApp, ctx: &egui::Context) {
    let (message, warning) = check_status_message(app);
    let id = egui::Id::unique("sc_update");
    let (closed, action) =
        ui_kit::Window::new(id, "update", tr!("update.check_for_updates")).cards(1.7).actions("", tr!("ui.close"), None).show(ctx, true, |ui| {
            ui_kit::text(ui, &message, ui_kit::Text::Report("check_status", warning));
            if let Some(notice) = approval_notice(app) {
                ui_kit::text(ui, &notice, ui_kit::Text::Note("approval"));
            }
            ui_kit::text(ui, &tr!("update.you_have", version = current_version()), ui_kit::Text::Note("have"));
        });
    if let Some(area) = ctx.memory(|m| m.area_rect(id)) {
        crate::scenario::publish_rect("update:window", area);
    }
    if closed || action == ui_kit::Action::Cancel {
        app.updater.open = false;
    }
}

/// What the Update card shows below the notes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    /// A newer release: install or download it, skip it or be reminded.
    Offer,
    /// The package is downloading.
    Downloading,
    /// The update is installed and waits for a restart.
    Restart,
    /// An installer is waiting for SolidCraft to close.
    Started,
    /// A verified macOS disk image waits for Quit and update before Finder opens.
    ReadyDmg,
}

/// Preferences ▸ General: the automatic check and Check now.
pub fn prefs_rows(app: &mut SolveApp, ui: &mut egui::Ui) {
    let can = available(app);
    let kind = app.updater.kind().clone();
    let policy = app.policy.mandatory.check_for_updates();
    let note = if kind == InstallKind::Web {
        tr!("update.prefs_web").to_string()
    } else if policy == Some(false) {
        tr!("policy.updates_off").to_string()
    } else if can && let Some(manager) = app.updater.managed_by().map(str::to_string) {
        tr!("update.prefs_managed", version = current_version(), manager = &manager)
    } else if can {
        tr!("update.prefs_note", version = current_version(), kind = kind.label())
    } else if let InstallKind::Flatpak(id) = &kind {
        tr!("update.prefs_flatpak", version = current_version(), command = &format!("flatpak update {id}"))
    } else {
        tr!("update.prefs_dev", version = current_version())
    };
    ui.horizontal_wrapped(|ui| {
        if can {
            let (status, warning) = match (&app.updater.status, offered_or_newer(app)) {
                (Status::Checking, _) => (tr!("update.checking").to_string(), false),
                (Status::Failed(e), _) => (tr!("update.failed", error = e), true),
                (_, Some(v)) => (tr!("update.available", version = &v), false),
                (Status::UpToDate, None) => (tr!("update.up_to_date").to_string(), false),
                (Status::Idle, None) => (String::new(), false),
            };
            if !status.is_empty() {
                ui_kit::settings_badge(ui, &status, warning);
            }
            let last = app.preferences.update.last_check;
            if last.is_finite() && last > 0.0 {
                let time = solidcraft_engine::crash::utc(last as u64);
                let checked = tr!("prefs.general.last_check", time = &time);
                ui_kit::settings_inline_note(ui, &checked);
            }
        } else {
            let why = if policy == Some(false) { "policy.updates_off" } else { "update.check_unavailable" };
            ui_kit::settings_inline_note(ui, solidcraft_ui_text::tr_by_id(why));
        }
        let busy = app.updater.status == Status::Checking;
        let r = ui_kit::button(ui, tr!("update.check_now"), ui_kit::Button::Enabled(can && !busy));
        crate::scenario::publish_target("prefs:check_now", r.rect);
        if can && r.clicked() {
            let ctx = ui.ctx().clone();
            check_now(app, &ctx);
        }
        let help = ui_kit::help_icon(ui, &note);
        crate::scenario::publish_target("prefs:updates_help", help.rect);
    });
    match policy {
        // The organization's answer shows in place of the person's, which is kept for when the policy goes.
        Some(mut set) => {
            ui.horizontal_wrapped(|ui| {
                ui.add_enabled_ui(false, |ui| {
                    // Switched off by the organization nothing is looked for, asked or not: the tip
                    // says that, not what the setting would do.
                    let tip = if set { tr!("update.check_automatically_tip") } else { solidcraft_ui_text::tr_by_id("policy.updates_off") };
                    let check = ui_kit::checkbox(ui, tr!("update.check_automatically"), &mut set).backing_on_disabled_hover_text(tip);
                    crate::scenario::publish_target("prefs:check_updates", check.rect);
                });
                ui_kit::settings_inline_note(ui, tr!("policy.set_by_organization"));
            });
        }
        None => {
            ui.add_enabled_ui(can, |ui| {
                // Disabled where this build cannot look for updates: the help shows then too.
                let check = ui_kit::checkbox(ui, tr!("update.check_automatically"), &mut app.preferences.check_updates)
                    .backing_on_hover_text(tr!("update.check_automatically_tip"))
                    .backing_on_disabled_hover_text(tr!("update.check_automatically_tip"));
                crate::scenario::publish_target("prefs:check_updates", check.rect);
            });
        }
    }
    if let Some(v) = offered_or_newer(app)
        && offered(app).is_none()
        && ui_kit::button(ui, tr!("update.show", version = &v), ui_kit::Button::Normal).clicked()
    {
        app.updater.open = true;
    }
}

/// The newer version found, if any (offered or skipped).
fn offered_or_newer(app: &SolveApp) -> Option<String> {
    app.updater
        .release
        .as_ref()
        .filter(|r| approved(r, app.policy.update_max_version()) && is_newer(&r.tag, current_version()))
        .map(|r| r.version().to_string())
}

// ---- release notes ----------------------------------------------------------------------------

/// A span of inline Markdown.
#[derive(Clone, Debug, PartialEq)]
pub enum Span {
    Text(String),
    Strong(String),
    Code(String),
    /// A link's text and, for a web address (`https://`, `http://`), where it goes (#2943).
    Link {
        text: String,
        url: Option<String>,
    },
}

/// A link target the notes may open: web addresses only.
fn web_url(url: &str) -> Option<String> {
    let url = url.trim();
    (url.starts_with("https://") || url.starts_with("http://")).then(|| url.to_string())
}

/// A block of the release notes.
#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Heading(Vec<Span>),
    Paragraph(Vec<Span>),
    /// A list item, at a nesting depth.
    Item(usize, Vec<Span>),
    /// A row of a `|` table, its cells in order; `header` for the row above the `|---|` line.
    Row {
        header: bool,
        cells: Vec<Vec<Span>>,
    },
}

/// The Markdown GitHub release notes use, enough to read them: headings, paragraphs (soft line
/// breaks joined), `-`/`*` lists, `|` tables, `**strong**`, `` `code` ``, `[links](…)` and bare
/// pull-request URLs (shown as `#123`, linking to them). Disclosure tags are displayed as
/// an expanded section, with the summary as a heading. Other HTML shows as written.
pub fn parse_markdown(src: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut para = String::new();
    let mut item: Option<(usize, String)> = None;
    let flush = |blocks: &mut Vec<Block>, para: &mut String, item: &mut Option<(usize, String)>| {
        if !para.trim().is_empty() {
            blocks.push(Block::Paragraph(inline(para.trim())));
        }
        para.clear();
        if let Some((depth, text)) = item.take() {
            blocks.push(Block::Item(depth, inline(text.trim())));
        }
    };
    for line in src.lines() {
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        if trimmed.is_empty() || matches!(trimmed.trim_end(), "<details>" | "</details>") {
            flush(&mut blocks, &mut para, &mut item);
        } else if let Some(s) = trimmed.trim_end().strip_prefix("<summary>").and_then(|s| s.strip_suffix("</summary>")) {
            flush(&mut blocks, &mut para, &mut item);
            blocks.push(Block::Heading(inline(s.trim())));
        } else if let Some(row) = trimmed.strip_prefix('|') {
            flush(&mut blocks, &mut para, &mut item);
            let row = row.trim_end().strip_suffix('|').unwrap_or(row);
            if row.contains('-') && row.chars().all(|c| matches!(c, '-' | ':' | '|' | ' ')) {
                // The `|---|` line under a header row.
                if let Some(Block::Row { header, .. }) = blocks.last_mut() {
                    *header = true;
                }
            } else {
                blocks.push(Block::Row { header: false, cells: row.split('|').map(|cell| inline(cell.trim())).collect() });
            }
        } else if let Some(h) = trimmed.strip_prefix('#') {
            flush(&mut blocks, &mut para, &mut item);
            blocks.push(Block::Heading(inline(h.trim_start_matches('#').trim())));
        } else if let Some(rest) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")).or_else(|| trimmed.strip_prefix("+ ")) {
            flush(&mut blocks, &mut para, &mut item);
            item = Some((indent / 2, rest.to_string()));
        } else if let Some((_, text)) = &mut item {
            text.push(' ');
            text.push_str(trimmed);
        } else {
            if !para.is_empty() {
                para.push(' ');
            }
            para.push_str(trimmed);
        }
    }
    flush(&mut blocks, &mut para, &mut item);
    blocks
}

/// Inline spans of one block's text.
pub fn inline(text: &str) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::new();
    let mut plain = String::new();
    let mut rest = text;
    let push_plain = |out: &mut Vec<Span>, plain: &mut String| {
        if !plain.is_empty() {
            out.push(Span::Text(std::mem::take(plain)));
        }
    };
    while let Some(c) = rest.chars().next() {
        if let Some(after) = rest.strip_prefix("**")
            && let Some(end) = after.find("**")
            && end > 0
        {
            push_plain(&mut out, &mut plain);
            let inner = after.get(..end).unwrap_or_default();
            out.push(Span::Strong(strip_links(inner)));
            rest = after.get(end + 2..).unwrap_or_default();
        } else if let Some(after) = rest.strip_prefix('`')
            && let Some(end) = after.find('`')
        {
            push_plain(&mut out, &mut plain);
            out.push(Span::Code(after.get(..end).unwrap_or_default().to_string()));
            rest = after.get(end + 1..).unwrap_or_default();
        } else if let Some(after) = rest.strip_prefix('[')
            && let Some(close) = after.find("](")
            && let Some(end) = after.get(close + 2..).and_then(|s| s.find(')'))
        {
            push_plain(&mut out, &mut plain);
            let url = after.get(close + 2..close + 2 + end).and_then(web_url);
            out.push(Span::Link { text: strip_links(after.get(..close).unwrap_or_default()), url });
            rest = after.get(close + 2 + end + 1..).unwrap_or_default();
        } else if rest.starts_with("https://github.com/") {
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            let url = rest.get(..end).unwrap_or_default();
            let tail = url.trim_end_matches(['.', ',', ')', ';']);
            let number = tail.rsplit('/').next().filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
            let kind = tail.rsplit('/').nth(1);
            match (number, kind) {
                (Some(n), Some("pull" | "issues")) => {
                    push_plain(&mut out, &mut plain);
                    out.push(Span::Link { text: format!("#{n}"), url: web_url(tail) });
                    rest = rest.get(tail.len()..).unwrap_or_default();
                }
                _ => {
                    plain.push_str(url);
                    rest = rest.get(end..).unwrap_or_default();
                }
            }
        } else {
            plain.push(c);
            rest = rest.get(c.len_utf8()..).unwrap_or_default();
        }
    }
    push_plain(&mut out, &mut plain);
    out
}

/// Link text inside bold: `**[x](y)**` → `x`.
fn strip_links(s: &str) -> String {
    inline(s)
        .into_iter()
        .map(|span| match span {
            Span::Text(t) | Span::Strong(t) | Span::Code(t) | Span::Link { text: t, .. } => t,
        })
        .collect()
}

/// One table row as a line of text: the cells in order, between ` · `, empty ones left out. A
/// row of a long table reads as an entry led by its first cell (bold), so it wraps to a narrow
/// window instead of widening it (#7776).
pub fn row_spans(cells: &[Vec<Span>], header: bool) -> Vec<Span> {
    let mut out = Vec::new();
    for (i, cell) in cells.iter().filter(|cell| !cell.is_empty()).enumerate() {
        if i > 0 {
            out.push(Span::Text(" · ".into()));
        }
        out.extend(cell.iter().cloned().map(|span| match span {
            Span::Text(s) if i == 0 && !header => Span::Strong(s),
            span => span,
        }));
    }
    out
}

fn markdown(ui: &mut egui::Ui, src: &str, t: &Tokens) {
    show_markdown_blocks(ui, &parse_markdown(src), t, true);
}

/// Parsed Markdown, for a text shown every frame that is parsed once (the About dialog's
/// attributions, #7776).
pub fn markdown_blocks(ui: &mut egui::Ui, blocks: &[Block], t: &Tokens) {
    show_markdown_blocks(ui, blocks, t, false);
}

fn show_markdown_blocks(ui: &mut egui::Ui, blocks: &[Block], t: &Tokens, inline_links: bool) {
    let body = ui.visuals().text_color();
    let job = |spans: &[Span], size: f32, strong: bool, wrap: f32| {
        let mut job = LayoutJob::default();
        job.wrap.max_width = wrap;
        for span in spans {
            let (text, font, color) = match span {
                Span::Text(s) => (s.as_str(), FontId::proportional(size), if strong { t.text } else { body }),
                Span::Strong(s) => (s.as_str(), FontId::proportional(size), t.text),
                Span::Code(s) => (s.as_str(), FontId::monospace(size - (t.font_body - t.font_small)), body),
                Span::Link { text, .. } => (text.as_str(), FontId::proportional(size), t.accent),
            };
            job.append(text, 0.0, egui::TextFormat { font_id: font, color, ..Default::default() });
        }
        job
    };
    let draw = |ui: &mut egui::Ui, spans: &[Span], size: f32, strong: bool, wrap: f32| {
        if !inline_links || !spans.iter().any(|span| matches!(span, Span::Link { url: Some(_), .. })) {
            ui.add(egui::Label::new(job(spans, size, strong, wrap)).wrap());
            return;
        }

        // Egui's wrapping horizontal layout lets a label continue on the next line. Draw each
        // text run up to the next link, then its native hyperlink in the same flow.
        let layout = egui::Layout::left_to_right(egui::Align::Min).with_main_wrap(true);
        ui.allocate_ui_with_layout(egui::vec2(wrap.max(0.0), 0.0), layout, |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            ui.visuals_mut().hyperlink_color = t.accent;
            let mut start = 0;
            for (index, span) in spans.iter().enumerate() {
                if let Span::Link { text, url: Some(url) } = span {
                    if index > start {
                        ui.add(egui::Label::new(job(&spans[start..index], size, strong, wrap)).wrap());
                    }
                    ui.hyperlink_to(RichText::new(text).size(size).color(t.accent), url).backing_on_hover_text(url);
                    start = index + 1;
                }
            }
            if let Some(trailing) = spans.get(start..).filter(|trailing| !trailing.is_empty()) {
                ui.add(egui::Label::new(job(trailing, size, strong, wrap)).wrap());
            }
        });
    };
    // The About tables retain their separate link row (#2943).
    let links = |ui: &mut egui::Ui, spans: &[Span], indent: f32| {
        if inline_links {
            return;
        }
        let targets: Vec<(&str, &str)> = spans
            .iter()
            .filter_map(|s| match s {
                Span::Link { text, url: Some(url) } => Some((text.as_str(), url.as_str())),
                _ => None,
            })
            .collect();
        if targets.is_empty() {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.add_space(indent);
            for (text, url) in targets {
                ui.hyperlink_to(RichText::new(text).size(t.font_caption), url).backing_on_hover_text(url);
            }
        });
    };
    // The notes wrap to the card; they never widen it, whatever their lines.
    let width = (ui.available_width() - 2.0 * t.space_8).max(60.0);
    for block in blocks {
        match block {
            Block::Heading(spans) => {
                ui.add_space(4.0);
                draw(ui, spans, t.font_heading, true, width);
            }
            Block::Paragraph(spans) => {
                draw(ui, spans, t.font_label, false, width);
                links(ui, spans, 0.0);
                ui.add_space(3.0);
            }
            Block::Row { header, cells } => {
                let spans = row_spans(cells, *header);
                let size = if *header { t.font_caption } else { t.font_label };
                draw(ui, &spans, size, false, width);
                links(ui, &spans, 0.0);
                ui.add_space(2.0);
            }
            Block::Item(depth, spans) => {
                let indent = 6.0 + 12.0 * (*depth).min(4) as f32;
                ui.horizontal_top(|ui| {
                    ui.add_space(indent);
                    ui.label(RichText::new("•").size(solidcraft_theme::Tokens::get().font_label));
                    draw(ui, spans, t.font_label, false, width - indent - 14.0);
                });
                links(ui, spans, indent + 14.0);
            }
        }
    }
}

pub mod at_quit;
pub mod install;
pub mod others;

#[cfg(test)]
mod install_tests;
// The updater's behaviour, in a build that has it: the store build (`mas`) leaves it out.
// (Two attributes: clippy counts a module as tests only under a plain `cfg(test)`.)
#[cfg(test)]
#[cfg(not(feature = "mas"))]
mod tests;
// What the store build leaves out, and that every other build keeps it.
#[cfg(test)]
mod store_tests;
