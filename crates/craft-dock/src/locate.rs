//! Finding another Craft app, to start it as a guest: its program on the desktop, its page in the
//! browser ([`Known::page`]).
//!
//! The first place that holds the program wins:
//!
//! 1. the environment variable the app names ([`Known::env`]), for a build of your own;
//! 2. beside the running program (a cargo `target` folder, or two apps unpacked side by side);
//! 3. on macOS, wherever LaunchServices knows the app by its bundle identifier;
//! 4. the folders of `PATH` (Linux packages put the program in `/usr/bin`).
//!
//! Not yet: the Windows registry's App Paths (SolidCraft's installer writes one; the Windows side of
//! this crate has not been built yet), and Flatpak installs, whose sandbox has not been shown to
//! keep the inherited channel and texture handles.

#[cfg(not(target_arch = "wasm32"))]
use std::ffi::OsString;
#[cfg(not(target_arch = "wasm32"))]
use std::path::{Path, PathBuf};

/// A Craft app another can open inside it.
#[derive(Clone, Copy, Debug)]
pub struct Known {
    /// The name people see.
    pub label: &'static str,
    /// The environment variable that names its program, ahead of every other place.
    pub env: &'static str,
    /// Its program's file name, without the platform's suffix (`.exe`).
    pub binary: &'static str,
    /// Its macOS bundle identifier (the app id of its packages).
    pub bundle_id: &'static str,
    /// The program inside its macOS bundle (`Contents/MacOS/`).
    pub mac_executable: &'static str,
    /// Its web app's page, which a host page docks in an `iframe`. Fixed by the host's build, never
    /// by its page's address, so no link can make the host hand its port to another site.
    pub page: &'static str,
}

/// SolidCraft, as its packages install it (packaging/ in SolidCraft's repository).
pub const SOLIDCRAFT: Known = Known {
    label: "SolidCraft",
    env: "CRAFT_DOCK_SOLIDCRAFT",
    binary: "solidcraft",
    bundle_id: "io.tangencylabs.solidcraft",
    mac_executable: "SolidCraft",
    page: "https://app.solidcraft.io/",
};

/// FieldCraft, as its packages install it (packaging/ in FieldCraft's repository).
pub const FIELDCRAFT: Known = Known {
    label: "FieldCraft",
    env: "CRAFT_DOCK_FIELDCRAFT",
    binary: "fieldcraft",
    bundle_id: "io.github.tangencylabs.fieldcraft",
    mac_executable: "FieldCraft",
    // A SolidCraft web build for a local pair of servers names another page.
    page: match option_env!("SOLIDCRAFT_WEB_FIELDCRAFT_URL") {
        Some(url) => url,
        None => "https://tangency-labs.github.io/fieldcraft/app/",
    },
};

/// The program of `app` on this computer, if it can be found.
#[cfg(not(target_arch = "wasm32"))]
pub fn locate(app: &Known) -> Option<PathBuf> {
    let beside = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf));
    find(app, std::env::var_os(app.env), beside.as_deref(), || installed(app), std::env::var_os("PATH"))
}

/// [`locate`] on given inputs: the environment variable's value, the running program's folder,
/// the platform's install lookup and `PATH`.
#[cfg(not(target_arch = "wasm32"))]
fn find(
    app: &Known,
    env_value: Option<OsString>,
    beside: Option<&Path>,
    installed: impl FnOnce() -> Option<PathBuf>,
    path_var: Option<OsString>,
) -> Option<PathBuf> {
    let file_name = format!("{}{}", app.binary, std::env::consts::EXE_SUFFIX);
    env_value
        .map(PathBuf::from)
        .filter(|path| is_program(path))
        .or_else(|| beside.map(|dir| dir.join(&file_name)).filter(|path| is_program(path)))
        .or_else(|| installed().filter(|path| is_program(path)))
        .or_else(|| path_var.and_then(|dirs| std::env::split_paths(&dirs).map(|dir| dir.join(&file_name)).find(|path| is_program(path))))
}

/// A file this process could start: a regular file, and on Unix one with an execute bit.
#[cfg(not(target_arch = "wasm32"))]
fn is_program(path: &Path) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else { return false };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        metadata.is_file()
    }
}

/// macOS: the app wherever LaunchServices has it (`/Applications`, `~/Applications`, a disk image
/// the user ran it from), by its bundle identifier.
#[cfg(target_os = "macos")]
fn installed(app: &Known) -> Option<PathBuf> {
    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::NSString;

    let workspace = NSWorkspace::sharedWorkspace();
    let url = workspace.URLForApplicationWithBundleIdentifier(&NSString::from_str(app.bundle_id))?;
    let bundle = PathBuf::from(url.path()?.to_string());
    Some(bundle.join("Contents").join("MacOS").join(app.mac_executable))
}

#[cfg(not(any(target_os = "macos", target_arch = "wasm32")))]
fn installed(_app: &Known) -> Option<PathBuf> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const APP: Known = Known {
        label: "Test",
        env: "CRAFT_DOCK_TEST",
        binary: "testcraft",
        bundle_id: "test.craft",
        mac_executable: "Test",
        page: "https://test.example/",
    };

    /// A fresh folder for one test.
    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("craft-dock-locate-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("test folder");
        dir
    }

    /// A program file named as the app's in `dir`.
    fn program(dir: &Path) -> PathBuf {
        let path = dir.join(format!("{}{}", APP.binary, std::env::consts::EXE_SUFFIX));
        std::fs::write(&path, b"#!/bin/sh\n").expect("write program");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("make it executable");
        }
        path
    }

    #[test]
    fn the_environment_wins_over_every_other_place() {
        let (env_dir, beside_dir) = (folder("env"), folder("env-beside"));
        let named = program(&env_dir);
        program(&beside_dir);
        let found = find(&APP, Some(named.clone().into()), Some(&beside_dir), || None, None);
        assert_eq!(found, Some(named));
    }

    #[test]
    fn a_missing_named_program_falls_through_to_the_next_place() {
        let beside_dir = folder("missing");
        let beside = program(&beside_dir);
        let found = find(&APP, Some(beside_dir.join("nothing-here").into()), Some(&beside_dir), || None, None);
        assert_eq!(found, Some(beside));
    }

    #[test]
    fn beside_the_running_program_then_installed_then_path() {
        let (installed_dir, path_dir, empty) = (folder("installed"), folder("path"), folder("empty"));
        let installed = program(&installed_dir);
        let on_path = program(&path_dir);
        let path_var = std::env::join_paths([empty.clone(), path_dir.clone()]).expect("PATH");
        assert_eq!(find(&APP, None, Some(&empty), || Some(installed.clone()), Some(path_var.clone())), Some(installed));
        assert_eq!(find(&APP, None, Some(&empty), || None, Some(path_var)), Some(on_path));
        assert_eq!(find(&APP, None, Some(&empty), || None, None), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_that_cannot_run_is_not_a_program() {
        let dir = folder("not-executable");
        let path = dir.join(APP.binary);
        std::fs::write(&path, b"data").expect("write");
        assert_eq!(find(&APP, Some(path.into()), None, || None, None), None);
    }
}
