//! Opening a file in the program the system opens its kind with (a drawing's PDF in the PDF
//! viewer, to print it): `open` on macOS, `xdg-open` on Linux and the BSDs, `cmd /C start` on
//! Windows. Each says when nothing could open the file, so the window never says it opened.
//!
//! The window never waits on a viewer: an opener can stay until the viewer it started closes, so
//! it is watched for a moment only. One that fails does so at once (nothing opens the file, or the
//! file is gone); one still running, or done without an error, has started a viewer.
//!
//! Also shows a file in its folder, in the system's file manager.

/// Opens `path` with the program the system opens its kind with, or says why it couldn't.
pub fn open_with_default_app(path: &str) -> Result<(), String> {
    if !std::path::Path::new(path).is_file() {
        return Err(format!("{path} isn't there"));
    }
    let mut command = opener(path)?;
    let mut child = command.spawn().map_err(|e| format!("{}: {e}", command.get_program().to_string_lossy()))?;
    let until = std::time::Instant::now() + std::time::Duration::from_millis(400);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(_)) => return Err(solidcraft_ui_egui::tr!("ui.drawing_print.no_viewer").to_string()),
            Ok(None) if std::time::Instant::now() < until => std::thread::sleep(std::time::Duration::from_millis(20)),
            Ok(None) => {
                // Reaped on a thread only when the system gives one: the viewer is open by then, and
                // a child nobody waits for costs less than an app that crashed on a busy machine.
                let _ = std::thread::Builder::new().name("open with reaper".into()).spawn(move || {
                    let _ = child.wait();
                });
                return Ok(());
            }
            Err(e) => return Err(e.to_string()),
        }
    }
}

/// The command that opens `path`. On Windows `start` is a `cmd` built-in: its first quoted
/// argument is the window title (empty here), and the path goes quoted after it. A path holding
/// a quote can't be quoted for `cmd`, so it is refused rather than mangled.
#[cfg(target_os = "windows")]
fn opener(path: &str) -> Result<std::process::Command, String> {
    use std::os::windows::process::CommandExt;
    if path.contains('"') {
        return Err(format!("{path} can't be opened: its name holds a quote"));
    }
    let mut command = std::process::Command::new("cmd");
    command.raw_arg(format!("/C start \"\" \"{path}\""));
    // No console window flashes up.
    command.creation_flags(0x08000000);
    Ok(command)
}

#[cfg(not(target_os = "windows"))]
fn opener(path: &str) -> Result<std::process::Command, String> {
    let mut command = std::process::Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" });
    command.arg(path);
    Ok(command)
}

/// Opens the folder of `path` in the system's file manager, with the file selected on macOS and
/// Windows. A relative path is taken from the working directory; a file that is gone still opens
/// its folder. A folder is opened itself, or on macOS selected in the one it is in where its name
/// has an ending.
pub fn show_in_folder(path: &str) {
    let path = path.to_string();
    // On a thread: looking for the file can wait on a slow drive, and the file manager's opener is
    // reaped there. A thread the system refuses must not crash the app.
    let _ = std::thread::Builder::new().name("show in folder".into()).spawn(move || {
        if let Ok(mut child) = folder_command(&path).spawn() {
            let _ = child.wait();
        }
    });
}

/// The command that shows `path` in its folder. Explorer splits its command line at commas and
/// equals signs itself, so the path is always quoted, and only the path: `Command::arg` would put a
/// path with spaces and the `/select,` before it in one pair of quotes, which Explorer misreads.
#[cfg(target_os = "windows")]
fn folder_command(path: &str) -> std::process::Command {
    use std::os::windows::process::CommandExt;
    let (shown, select) = shown_in_folder(path);
    // A Windows file name can't hold a quote; one in `path` would end the quoting early.
    let shown = shown.to_string_lossy().replace('"', "");
    let mut command = std::process::Command::new("explorer");
    command.raw_arg(format!("{}\"{shown}\"", if select { "/select," } else { "" }));
    // No console window flashes up.
    command.creation_flags(0x08000000);
    command
}

#[cfg(not(target_os = "windows"))]
fn folder_command(path: &str) -> std::process::Command {
    let (shown, select) = shown_in_folder(path);
    let mut command = std::process::Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" });
    if select {
        command.arg("-R");
    } else if cfg!(target_os = "macos") {
        // In Finder, whatever opens such a folder by default.
        command.args(["-a", "Finder"]);
    }
    command.arg(shown);
    command
}

/// What the file manager is given for `path`, in full, and whether it selects it: the file itself
/// where the file manager can select one that is there, else its folder. `xdg-open` can't select.
/// A folder is given as it is, and on macOS selected where its name has an ending.
fn shown_in_folder(path: &str) -> (std::path::PathBuf, bool) {
    let file = std::path::absolute(path).unwrap_or_else(|_| path.into());
    if cfg!(any(target_os = "windows", target_os = "macos")) && file.is_file() {
        return (file, true);
    }
    let folder = if file.is_dir() { file } else { file.parent().map(std::path::Path::to_path_buf).unwrap_or(file) };
    if cfg!(target_os = "macos") && has_an_ending(&folder) {
        // Without a slash at its end, so that a link is selected and not what it leads to.
        return (folder.components().collect(), true);
    }
    (folder, false)
}

/// Whether the name of `folder`, or of the folder it is a link to, has an ending.
fn has_an_ending(folder: &std::path::Path) -> bool {
    let ending = |p: &std::path::Path| p.extension().is_some_and(|e| !e.is_empty());
    ending(folder) || std::fs::canonicalize(folder).is_ok_and(|real| ending(&real))
}

#[cfg(test)]
mod tests {
    /// The arguments the file manager is started with for `path`.
    fn arguments(path: &str) -> Vec<String> {
        super::folder_command(path).get_args().map(|a| a.to_string_lossy().into_owned()).collect()
    }

    fn opens_folder(folder: &std::path::Path) -> Vec<String> {
        let folder = folder.display().to_string();
        if cfg!(target_os = "windows") {
            vec![format!("\"{folder}\"")]
        } else if cfg!(target_os = "macos") {
            vec!["-a".to_string(), "Finder".to_string(), folder]
        } else {
            vec![folder]
        }
    }

    /// A folder whose name has an ending is selected in its parent folder on macOS.
    fn shows_folder_with_ending(folder: &std::path::Path) -> Vec<String> {
        if cfg!(target_os = "macos") { vec!["-R".to_string(), folder.display().to_string()] } else { opens_folder(folder) }
    }

    #[test]
    fn show_in_folder_selects_a_file_that_is_there_and_opens_the_folder_of_one_that_is_gone() {
        // Explorer reads spaces, commas and equals signs in its command line in its own way.
        let folder = std::env::temp_dir().join(format!("solidcraft show, in=folder {}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("My part, v=2.sc");
        std::fs::write(&file, "{}").unwrap();
        let there = arguments(&file.to_string_lossy());
        let gone = arguments(&folder.join("gone.sc").to_string_lossy());
        std::fs::remove_dir_all(&folder).unwrap();
        let selected = if cfg!(target_os = "windows") {
            vec![format!("/select,\"{}\"", file.display())]
        } else if cfg!(target_os = "macos") {
            vec!["-R".to_string(), file.display().to_string()]
        } else {
            opens_folder(&folder)
        };
        assert_eq!(there, selected);
        assert_eq!(gone, opens_folder(&folder));
    }

    /// #44883: a folder is opened itself, not the one it is in. One whose name has an ending is
    /// selected in its parent folder on macOS.
    #[test]
    fn show_in_folder_opens_a_folder_itself() {
        let base = std::env::temp_dir().join(format!("solidcraft open, a=folder {}", std::process::id()));
        let app = base.join("Parts.app");
        std::fs::create_dir_all(&app).unwrap();
        let [there, named_app, gone] = [&base, &app, &app.join("gone.sc")].map(|p| arguments(&p.to_string_lossy()));
        std::fs::remove_dir_all(&base).unwrap();
        assert_eq!(there, opens_folder(&base));
        assert_eq!(named_app, shows_folder_with_ending(&app));
        assert_eq!(gone, shows_folder_with_ending(&app));
    }

    #[test]
    fn a_folder_with_an_ending_is_told_by_its_name() {
        let has_an_ending = |p: &str| super::has_an_ending(std::path::Path::new(p));
        for named in ["/no-such/Parts.app", "/no-such/Parts.app/", "/no-such/PARTS.APP", "/no-such/Parts.v2", "/no-such/a.b.App//"] {
            assert!(has_an_ending(named), "{named}");
        }
        for other in ["/no-such/Parts", "/no-such/Partsapp", "/no-such/Parts.app/Screws", "/no-such/.parts", "/no-such/Parts.", "/"] {
            assert!(!has_an_ending(other), "{other}");
        }
    }

    /// A link to such a folder is selected itself, also given with a slash at its end.
    #[cfg(unix)]
    #[test]
    fn a_link_to_a_folder_with_an_ending_is_shown_as_one() {
        let base = std::env::temp_dir().join(format!("solidcraft link to a folder {}", std::process::id()));
        let (app, link) = (base.join("Parts.app"), base.join("Library"));
        std::fs::create_dir_all(&app).unwrap();
        std::os::unix::fs::symlink(&app, &link).unwrap();
        let has_an_ending = super::has_an_ending(&link);
        let [plain, slash] = ["", "/"].map(|end| arguments(&format!("{}{end}", link.display())));
        std::fs::remove_dir_all(&base).unwrap();
        assert!(has_an_ending);
        assert_eq!(plain, shows_folder_with_ending(&link));
        if cfg!(target_os = "macos") {
            assert_eq!(slash, plain);
        }
    }

    #[test]
    fn show_in_folder_takes_a_relative_path_from_the_working_directory() {
        let here = std::env::current_dir().unwrap();
        assert_eq!(arguments("no-such-part.sc"), opens_folder(&here));
        assert_eq!(arguments("no-such-folder/part.sc"), opens_folder(&here.join("no-such-folder")));
    }
}
