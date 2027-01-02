//! The files sent to a slicer: a private per-user folder, a name that stays the same for the same
//! design and bodies (so sending again replaces the file and the slicer's "Reload from disk"
//! picks it up), writes that never leave half a file behind, and a sweep of old files.

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// How long a sent file is kept.
pub const KEEP: Duration = Duration::from_secs(7 * 24 * 3600);
/// Most numbered copies (`name-2.3mf`, …) tried when the file is locked.
const MAX_COPIES: u32 = 9;
/// Most temporary names tried when others are taken.
const MAX_TEMP_NAMES: u32 = 32;
/// Most version numbers tried when other sends took them first.
const MAX_VERSION_TRIES: u32 = 64;

/// The per-user folder: `%LOCALAPPDATA%\SolidCraft\slicer`, `~/Library/Caches/SolidCraft/slicer`
/// or `$XDG_CACHE_HOME/solidcraft/slicer` (`~/.cache/solidcraft/slicer`).
pub fn dir() -> Option<PathBuf> {
    // Tests never touch the user's real folder.
    if cfg!(test) {
        return Some(solidcraft_io::vfs::temp_dir().join(format!("solidcraft-test-slicer-{}", std::process::id())));
    }
    Some(crate::recovery::cache_dir()?.join("slicer"))
}

/// Make `dir`, readable by its owner only (on Unix).
pub(crate) fn make_private(dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// A file name (no extension) for `bodies` of a design: the design's name, then a hash of which
/// document it is and of the bodies, so two designs with the same name, or two selections of one
/// design, never share a file. A saved design is told apart by its path; one that was never saved
/// by this process and its `uid` (`Session::uid`), so two unsaved "Untitled" designs differ too.
/// At the first Save As the name changes to the path-based one: the slicer gets a new file once,
/// and the unsaved one is left to the seven-day sweep.
pub fn stem(design: &str, path: Option<&str>, uid: u64, bodies: &[String]) -> String {
    let mut names: Vec<&str> = bodies.iter().map(String::as_str).collect();
    names.sort_unstable();
    // FNV-1a: the same on every release, unlike `DefaultHasher`.
    let mut h: u64 = 0xcbf29ce484222325;
    let unsaved = format!("unsaved:{}:{uid}", std::process::id());
    for part in std::iter::once(path.unwrap_or(&unsaved)).chain(names) {
        for b in part.bytes().chain([0]) {
            h = (h ^ u64::from(b)).wrapping_mul(0x100000001b3);
        }
    }
    format!("{}-{:016x}", clean_name(shown_name(design, bodies)), h)
}

/// The name a sent file goes by: the body's when one body is sent (#24790), else the design's.
fn shown_name<'a>(design: &'a str, bodies: &'a [String]) -> &'a str {
    match bodies {
        [one] => one,
        _ => design,
    }
}

/// The design's name as a file name: letters, digits, `-`, `_` and spaces, at most 60 characters,
/// `design` when nothing is left.
fn clean_name(design: &str) -> String {
    let name: String = design.chars().take(60).map(|c| if c.is_alphanumeric() || "-_ ".contains(c) { c } else { '_' }).collect();
    let name = name.trim();
    if name.is_empty() { "design" } else { name }.to_string()
}

/// The name (no extension) of a copy saved in a folder the user chose (#18311): the design's name,
/// or the body's when one body is sent, with no hash, so the copies sit with the user's other files
/// under a name they know.
pub fn copy_stem(design: &str, bodies: &[String]) -> String {
    clean_name(shown_name(design, bodies))
}

/// The number of the next `<stem>-v<N>.<ext>` in `dir`: one more than the highest there, 1 when
/// there is none or the folder does not exist yet.
pub fn next_version(dir: &Path, stem: &str, ext: &str) -> u32 {
    let (head, tail) = (format!("{stem}-v"), format!(".{ext}"));
    let Ok(entries) = std::fs::read_dir(dir) else { return 1 };
    let highest = entries
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter_map(|name| name.strip_prefix(&head)?.strip_suffix(&tail)?.parse::<u32>().ok())
        .max();
    highest.map_or(1, |n| n.saturating_add(1))
}

/// Longest file name (no extension) a caller may give, in UTF-8 bytes: common file systems allow
/// 255 bytes for a file name, and this leaves room for the extension and a `-9` copy number.
pub const MAX_NAME_BYTES: usize = 240;

/// Whether `name` can be the file name (no extension) of a sent file, as the caller gave it; else
/// what is wrong with it. The name goes into the slicer folder as it is, so anything that could
/// leave that folder (a separator, `..`) or that a common file system refuses is turned down
/// rather than changed: the caller knows which file the slicer then shows.
pub fn check_name(name: &str) -> std::result::Result<(), &'static str> {
    if name.trim().is_empty() {
        return Err("it is empty");
    }
    if name.len() > MAX_NAME_BYTES {
        return Err("it is longer than 240 bytes");
    }
    if name.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')) {
        return Err("it has a character a file name can't hold (/ \\ : * ? \" < > | or a control character)");
    }
    let edge = |c: char| c.is_whitespace() || c == '.';
    if name.starts_with(edge) || name.ends_with(edge) {
        return Err("it starts or ends with a space or a dot");
    }
    if is_windows_device(name) {
        return Err("Windows keeps it for a device (CON, PRN, AUX, NUL, COM1 to COM9, LPT1 to LPT9)");
    }
    Ok(())
}

/// Whether Windows reserves `name` for a device, with any extension: its part before the first
/// dot, without trailing spaces, is CON, PRN, AUX, NUL, COM1 to COM9 or LPT1 to LPT9 in any case
/// (`con`, `NUL.tar`, `Com1 .x`). A file of that name can't be made there, so the name is refused
/// on every system: a design's script then names the same file wherever it runs.
fn is_windows_device(name: &str) -> bool {
    let base = name.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    let numbered = |port: &str| base.strip_prefix(port).is_some_and(|n| matches!(n, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9"));
    matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL") || numbered("COM") || numbered("LPT")
}

/// Most bytes of the file's name that the temporary file's name repeats: with the dot, the
/// extension, the process id and `.tmp` around them, the temporary name stays under the 255 bytes
/// a file system allows, however long the file's own name is.
const TMP_STEM_BYTES: usize = 200;

/// Write `bytes` as `<stem>.<ext>` in `dir`: to a temporary name first, then renamed over the
/// file, so the slicer never reads half a file. When the name can't be replaced (Windows keeps a
/// file the slicer has open locked) the next free `<stem>-2.<ext>`, … is used; the flag says so.
/// The file at `keep` is never replaced, its name is passed over: a slicer project someone saved over
/// the file they were sent, whose print settings this one takes (#34951), keeps its own objects.
pub fn write(dir: &Path, stem: &str, ext: &str, bytes: &[u8], keep: Option<&str>) -> io::Result<(PathBuf, bool)> {
    write_with(dir, stem, ext, bytes, true, keep)
}

/// [`write`] into a folder the user chose: made if it is missing, and left with the permissions it
/// has or is given by the system, not readable by its owner only.
pub fn write_copy(dir: &Path, stem: &str, ext: &str, bytes: &[u8], keep: Option<&str>) -> io::Result<(PathBuf, bool)> {
    write_with(dir, stem, ext, bytes, false, keep)
}

fn write_with(dir: &Path, stem: &str, ext: &str, bytes: &[u8], private: bool, keep: Option<&str>) -> io::Result<(PathBuf, bool)> {
    if private {
        make_private(dir)?;
    } else {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = write_tmp(dir, stem, ext, bytes)?;
    let mut failure = None;
    for n in 1..=MAX_COPIES {
        let target = dir.join(if n == 1 { format!("{stem}.{ext}") } else { format!("{stem}-{n}.{ext}") });
        if keep.is_some_and(|keep| solidcraft_io::vfs::same_file(keep, &target.to_string_lossy())) {
            continue;
        }
        match std::fs::rename(&tmp, &target) {
            // (only a name that was locked makes it a numbered copy, not one passed over)
            Ok(()) => return Ok((target, failure.is_some())),
            Err(e) => failure = Some(e),
        }
    }
    let _ = std::fs::remove_file(&tmp);
    Err(failure.unwrap_or_else(|| io::Error::other("no free file name")))
}

/// Write `bytes` to a temporary file in `dir` that did not exist: made exclusively, so a name
/// another user left there (a link to a file of ours, in a folder others can write to) is never
/// followed or truncated; a taken name moves on to the next.
fn write_tmp(dir: &Path, stem: &str, ext: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    use std::io::Write as _;
    // The temporary name repeats at most TMP_STEM_BYTES of the file's name, cut between characters.
    let mut cut = stem.len().min(TMP_STEM_BYTES);
    while !stem.is_char_boundary(cut) {
        cut -= 1;
    }
    let short = stem.get(..cut).unwrap_or_default();
    for attempt in 0..MAX_TEMP_NAMES {
        let tmp = dir.join(format!(".{}.{ext}.{}.{attempt}.tmp", short, std::process::id()));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp) {
            Ok(mut file) => {
                if let Err(e) = file.write_all(bytes) {
                    let _ = std::fs::remove_file(&tmp);
                    return Err(e);
                }
                return Ok(tmp);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("no free temporary file name"))
}

/// Write `bytes` as the next `<stem>-v<N>.<ext>` in a folder the user chose, made if it is
/// missing, and say which `N`. A name that exists is never replaced: the file is made exclusively,
/// and when another send took the number first the next one is tried.
pub fn write_version(dir: &Path, stem: &str, ext: &str, bytes: &[u8]) -> io::Result<(PathBuf, u32)> {
    use std::io::Write as _;
    std::fs::create_dir_all(dir)?;
    let mut version = next_version(dir, stem, ext);
    for _ in 0..MAX_VERSION_TRIES {
        let target = dir.join(format!("{stem}-v{version}.{ext}"));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&target) {
            Ok(mut file) => {
                if let Err(e) = file.write_all(bytes) {
                    let _ = std::fs::remove_file(&target);
                    return Err(e);
                }
                return Ok((target, version));
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => version = version.saturating_add(1),
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("no free version number"))
}

/// [`write_version`] into this user's private send folder: for a file an app may edit (a design
/// copy), which is never replaced, so a send never takes work from under the app.
pub fn write_private_version(dir: &Path, stem: &str, ext: &str, bytes: &[u8]) -> io::Result<(PathBuf, u32)> {
    make_private(dir)?;
    write_version(dir, stem, ext, bytes)
}

/// Whether a file was last changed before `now - keep`.
fn old(m: &std::fs::Metadata, now: SystemTime, keep: Duration) -> bool {
    m.is_file() && m.modified().is_ok_and(|t| now.duration_since(t).is_ok_and(|age| age > keep))
}

/// Locks `held`, opened at `path` to be deleted, and says whether the file there stays: another program holds it, or it is
/// not old any more. Nor is it `held` when another window deleted that one before the lock and made its own in
/// its place: the lock and the age are those of the deleted file then, and say nothing of the new one (#36829 review).
fn in_use(held: &std::fs::File, path: &Path, now: SystemTime, keep: Duration) -> bool {
    matches!(held.try_lock(), Err(std::fs::TryLockError::WouldBlock))
        || !held.metadata().is_ok_and(|m| old(&m, now, keep))
        || !solidcraft_io::vfs::is_at(held, path)
}

/// Delete the files in `dir` last changed before `now - keep`; how many went. One that another
/// program holds locked is in use, however old, and one changed since the folder was read is not
/// old any more: both stay. Asked with the file locked here, so nobody takes it in between ([`in_use`]).
pub fn sweep(dir: &Path, now: SystemTime, keep: Duration) -> usize {
    sweep_but(dir, now, keep, &[])
}

/// [`sweep`] that leaves the files at `wanted`, however old they are.
fn sweep_but(dir: &Path, now: SystemTime, keep: Duration, wanted: &[&str]) -> usize {
    // Compared by name first, so a path on a drive that answers slowly is not read for every old file.
    let is_wanted = |file: &Path| {
        let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_lowercase());
        wanted.iter().any(|w| name(Path::new(w)) == name(file) && solidcraft_io::vfs::same_file(w, &file.to_string_lossy()))
    };
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    let mut gone = 0;
    for e in entries.flatten().take(5_000) {
        if !e.metadata().is_ok_and(|m| old(&m, now, keep)) || is_wanted(&e.path()) {
            continue;
        }
        let held = std::fs::File::open(e.path());
        let used = held.as_ref().is_ok_and(|f| in_use(f, &e.path(), now, keep));
        if !used && std::fs::remove_file(e.path()).is_ok() {
            gone += 1;
        }
    }
    gone
}

/// Delete the sent files older than [`KEEP`]. Run at startup, never right after a send. The slicer projects
/// at `projects` stay: someone may have saved theirs over the file they were sent, and a design takes its
/// print settings from there (#34951).
pub fn clean_old(projects: &[&str]) {
    if let Some(dir) = dir() {
        sweep_but(&dir, SystemTime::now(), KEEP, projects);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("solidcraft-slicer-files-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn the_name_is_stable_per_design_and_bodies() {
        let a = |names: &[&str]| stem("Bracket", Some("/d/bracket.solidcraft"), 1, &names.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(a(&["Arm", "Base"]), a(&["Base", "Arm"]));
        assert_ne!(a(&["Arm", "Base"]), a(&["Arm"]));
        assert_ne!(a(&["Arm"]), stem("Bracket", Some("/other/bracket.solidcraft"), 1, &["Arm".to_string()]));
        assert!(a(&["Arm", "Base"]).starts_with("Bracket-"));
        assert_eq!(stem("a/b:c", None, 1, &[]).split('-').next(), Some("a_b_c"));
        assert!(stem("", None, 1, &[]).starts_with("design-"));
    }

    #[test]
    fn one_body_sent_is_named_after_the_body() {
        // #24790: "Base test 2" of "Card clip" goes to the slicer as "Base test 2", made safe.
        let one = ["Base test 2".to_string()];
        assert!(stem("Card clip", Some("/d/clip.solidcraft"), 1, &one).starts_with("Base test 2-"));
        assert_eq!(copy_stem("Card clip", &one), "Base test 2");
        assert_eq!(copy_stem("Card clip", &["Arm/1:a".to_string()]), "Arm_1_a");
        assert_eq!(copy_stem("Card clip", &[" ".to_string()]), "design");
        // Two designs with a body of the same name still get different files in the slicer folder.
        assert_ne!(stem("Card clip", Some("/d/a.solidcraft"), 1, &one), stem("Card clip", Some("/d/b.solidcraft"), 1, &one));
    }

    #[test]
    fn unsaved_designs_with_the_same_name_get_different_files() {
        let bodies = ["Arm".to_string()];
        let (a, b) = (stem("Untitled", None, 1, &bodies), stem("Untitled", None, 2, &bodies));
        assert_ne!(a, b);
        assert_eq!(a, stem("Untitled", None, 1, &bodies), "one document keeps one file");
        assert_eq!(a.len(), "Arm-".len() + 16);
    }

    #[test]
    fn a_given_name_must_be_a_plain_file_name() {
        for fine in ["Bracket", "Bracket-Base rev C", "RV-102_revC", "v1.2", "設計", "{design}"] {
            assert_eq!(check_name(fine), Ok(()), "{fine}");
        }
        assert_eq!(check_name(&"a".repeat(MAX_NAME_BYTES)), Ok(()));
        let refused = ["", "   ", "a/b", "..\\up", "C:part", "what?", "a\nb", "..", ".hidden", "part.", " part", "part "];
        for bad in refused.into_iter().chain([&*"a".repeat(MAX_NAME_BYTES + 1)]) {
            assert!(check_name(bad).is_err(), "{bad:?}");
        }
        // A name Windows keeps for a device, with any extension, can't be a file there.
        for device in ["CON", "con", "Nul", "PRN", "aux", "COM1", "lpt9", "NUL.v2", "Com1 .x"] {
            assert!(check_name(device).is_err(), "{device}");
        }
        for fine in ["CONSOLE", "COM10", "COM0", "LPT", "Bracket-CON", "_CON", "v2.NUL"] {
            assert_eq!(check_name(fine), Ok(()), "{fine}: only the exact device names");
        }
    }

    /// The longest name `check_name` takes is written and replaced like any other: the temporary
    /// file beside it has a name of its own length to fit in.
    #[test]
    fn the_longest_name_is_written_and_replaced() {
        let dir = scratch("longest");
        // Four-byte characters: the temporary name is cut between two of them.
        for stem in ["a".repeat(MAX_NAME_BYTES), "🔧".repeat(MAX_NAME_BYTES / 4)] {
            assert_eq!(check_name(&stem), Ok(()));
            let (first, numbered) = write(&dir, &stem, "3mf", b"one", None).unwrap();
            let (second, numbered_again) = write(&dir, &stem, "3mf", b"two", None).unwrap();
            assert_eq!((first.clone(), numbered, numbered_again), (second, false, false));
            assert_eq!(first.file_name().unwrap().to_string_lossy(), format!("{stem}.3mf"));
            assert_eq!(std::fs::read(&first).unwrap(), b"two");
        }
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2, "no temporary file is left");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_second_send_replaces_the_file_and_leaves_no_temporary_one() {
        let dir = scratch("replace");
        let (first, numbered) = write(&dir, "part", "3mf", b"one", None).unwrap();
        let (second, numbered_again) = write(&dir, "part", "3mf", b"two", None).unwrap();
        assert_eq!((first.clone(), numbered, numbered_again), (second, false, false));
        assert_eq!(std::fs::read(&first).unwrap(), b"two");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// #36829 review: a file another program holds locked is in use, so the sweep leaves it however
    /// old it is, and takes it once it is let go.
    #[test]
    fn the_sweep_leaves_a_file_that_is_held() {
        let dir = scratch("held");
        let (file, _) = write(&dir, "mark", "none", b"1", None).unwrap();
        let later = SystemTime::now() + KEEP + Duration::from_secs(60);
        let held = std::fs::File::options().read(true).write(true).open(&file).unwrap();
        held.try_lock().unwrap();
        assert_eq!((sweep(&dir, later, KEEP), file.exists()), (0, true));
        drop(held);
        assert_eq!((sweep(&dir, later, KEEP), file.exists()), (1, false));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// #36103 review: a slicer project saved over the sent file is remembered for its design, and stays
    /// when it is old, also where its path is spelt another way. The other old files go, one of the
    /// same name as a project kept elsewhere too.
    #[test]
    fn the_sweep_leaves_a_remembered_slicer_project() {
        let (dir, elsewhere) = (scratch("project"), scratch("project-elsewhere"));
        let [project, same_name, other] = ["plate", "lid", "old"].map(|stem| write(&dir, stem, "3mf", b"1", None).unwrap().0);
        let kept_elsewhere = write(&elsewhere, "lid", "3mf", b"1", None).unwrap().0;
        let spelt = dir.join(".").join("plate.3mf");
        let wanted = [spelt.to_str().unwrap(), kept_elsewhere.to_str().unwrap()];
        let later = SystemTime::now() + KEEP + Duration::from_secs(60);
        assert_eq!(sweep_but(&dir, later, KEEP, &wanted), 2);
        assert_eq!([&project, &same_name, &other].map(|f| f.exists()), [true, false, false]);
        assert_eq!((sweep(&dir, later, KEEP), project.exists()), (1, false), "once no design takes its settings from it");
        std::fs::remove_dir_all(dir).unwrap();
        std::fs::remove_dir_all(elsewhere).unwrap();
    }

    /// #36829 review: two windows can sweep one old file at once. While the first is between opening and locking it, the
    /// second deletes it and makes a new one there, which it holds: that one is in use, though the file the first has
    /// locked is old and nobody else's. Before, the new one was deleted under the window that had made it.
    #[test]
    fn a_file_made_in_place_of_the_one_opened_is_in_use() {
        let dir = scratch("replaced");
        let (file, _) = write(&dir, "mark", "none", b"1", None).unwrap();
        let later = SystemTime::now() + KEEP + Duration::from_secs(60);
        let opened = std::fs::File::open(&file).unwrap();
        assert!(!in_use(&opened, &file, later, KEEP), "old, and the one there");
        opened.unlock().unwrap();
        std::fs::remove_file(&file).unwrap();
        std::fs::write(&file, b"2").unwrap();
        let other = std::fs::File::open(&file).unwrap();
        other.try_lock().unwrap();
        assert!(in_use(&opened, &file, later, KEEP), "the one there is another window's");
        drop((opened, other));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_name_that_can_not_be_replaced_gets_a_numbered_copy() {
        let dir = scratch("locked");
        // A folder in the way stands in for a file the slicer holds open.
        std::fs::create_dir_all(dir.join("part.3mf/inside")).unwrap();
        let (path, numbered) = write(&dir, "part", "3mf", b"data", None).unwrap();
        assert!(numbered);
        assert_eq!(path.file_name().unwrap(), "part-2.3mf");
        assert_eq!(std::fs::read(&path).unwrap(), b"data");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// (#34951) The slicer project the print settings come from is not written over, in either folder,
    /// also by another spelling of its path, and the file beside it is not said to be a numbered copy,
    /// which is what a name the slicer holds open gives. The next file replaces the one beside it.
    #[test]
    fn the_project_the_settings_come_from_is_passed_over() {
        for (tag, private) in [("keep-sent", true), ("keep-copy", false)] {
            let dir = scratch(tag);
            std::fs::create_dir_all(dir.join("sub")).unwrap();
            std::fs::write(dir.join("part.3mf"), b"the project").unwrap();
            for keep in [dir.join("part.3mf"), dir.join("sub").join("..").join("part.3mf")] {
                for bytes in [b"one", b"two"] {
                    let (path, numbered) = write_with(&dir, "part", "3mf", bytes, private, Some(&keep.to_string_lossy())).unwrap();
                    assert_eq!((path.file_name().unwrap().to_string_lossy().as_ref(), numbered), ("part-2.3mf", false), "{}", keep.display());
                    assert_eq!(std::fs::read(&path).unwrap(), bytes);
                }
            }
            assert_eq!(std::fs::read(dir.join("part.3mf")).unwrap(), b"the project");
            let (path, _) = write_with(&dir, "part", "3mf", b"new", private, Some(&dir.join("other.3mf").to_string_lossy())).unwrap();
            assert_eq!(path.file_name().unwrap(), "part.3mf", "another project's file is none of these names");
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn a_copy_is_named_after_the_design_and_numbered_past_the_highest_version() {
        let two = ["Arm".to_string(), "Base".to_string()];
        assert_eq!(copy_stem("Mount plate", &two), "Mount plate");
        assert_eq!(copy_stem("a/b:c", &[]), "a_b_c");
        assert_eq!(copy_stem("", &two), "design");
        let dir = scratch("versions");
        assert_eq!(next_version(&dir, "plate", "3mf"), 1, "no folder yet");
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["plate-v1.3mf", "plate-v7.3mf", "plate-v2.stl", "plate-vx.3mf", "other-v9.3mf", "plate.3mf"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        assert_eq!(next_version(&dir, "plate", "3mf"), 8);
        assert_eq!(next_version(&dir, "plate", "stl"), 3);
        assert_eq!(next_version(&dir, "other", "stl"), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_copy_makes_its_folder_and_does_not_make_it_private() {
        let root = scratch("copy");
        let dir = root.join("deeper");
        let (path, numbered) = write_copy(&dir, "plate", "3mf", b"data", None).unwrap();
        assert!(!numbered);
        assert_eq!(std::fs::read(&path).unwrap(), b"data");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // A folder made the ordinary way, whatever the process umask: the copy's is no stricter.
            let control = root.join("control");
            std::fs::create_dir_all(&control).unwrap();
            let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&dir), mode(&control));
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_version_is_never_replaced_and_a_taken_number_moves_on() {
        let dir = scratch("version");
        let (one, n1) = write_version(&dir, "plate", "stl", b"first").unwrap();
        let (two, n2) = write_version(&dir, "plate", "stl", b"second").unwrap();
        assert_eq!((n1, n2), (1, 2));
        assert_eq!((std::fs::read(&one).unwrap(), std::fs::read(&two).unwrap()), (b"first".to_vec(), b"second".to_vec()));
        // A send that read the folder before the others wrote would pick 1 again: make that happen by
        // taking the number it would find, and see it go to the next free one.
        std::fs::write(dir.join("plate-v3.stl"), b"taken").unwrap();
        let (_, n) = write_version(&dir, "plate", "stl", b"third").unwrap();
        assert_eq!(n, 4);
        assert_eq!(std::fs::read(dir.join("plate-v3.stl")).unwrap(), b"taken");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_planted_link_in_the_copy_folder_is_not_followed() {
        let dir = scratch("link");
        std::fs::create_dir_all(&dir).unwrap();
        let precious = dir.join("precious");
        std::fs::write(&precious, b"keep me").unwrap();
        // The temporary name a replacing send would try first, planted as a link to a file of ours.
        std::os::unix::fs::symlink(&precious, dir.join(format!(".plate.stl.{}.0.tmp", std::process::id()))).unwrap();
        let (path, _) = write_copy(&dir, "plate", "stl", b"mesh", None).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"mesh");
        assert_eq!(std::fs::read(&precious).unwrap(), b"keep me");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_old_files_are_swept() {
        let dir = scratch("sweep");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.3mf"), b"x").unwrap();
        let now = SystemTime::now();
        assert_eq!(sweep(&dir, now, KEEP), 0);
        assert_eq!(sweep(&dir, now + KEEP + Duration::from_secs(60), KEEP), 1);
        assert!(!dir.join("a.3mf").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
