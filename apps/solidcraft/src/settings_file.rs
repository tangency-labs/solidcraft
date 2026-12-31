//! The settings file (`app.ron`, a RON map of strings) as the window runner (`own_runner`) reads and writes it.
//!
//! A save goes to a temporary file beside the settings, is synced and renamed over them, so the
//! file always holds one whole save, the last one written (#4164): two windows saving at once each
//! truncated and wrote the same file, and a shorter save left a longer one's tail behind it.

use std::collections::HashMap;
use std::io::Write as _;
use std::path::Path;

/// Writes `kv` to `path` as one whole save; whether `path` holds it now. Failures are logged; the
/// settings are never left half-written and no temporary file stays behind.
pub fn save(path: &Path, kv: &HashMap<String, String>) -> bool {
    if let Some(parent) = path.parent()
        && !parent.exists()
        && let Err(err) = std::fs::create_dir_all(parent)
    {
        log::warn!("Failed to create directory {}: {err}", parent.display());
    }
    // One temporary name per process and thread, so concurrent saves never share one.
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let thread = format!("{:?}", std::thread::current().id()).replace(|c: char| !c.is_ascii_alphanumeric(), "");
    let tmp = path.with_file_name(format!(".{name}.{}-{thread}.tmp", std::process::id()));
    let file = match std::fs::File::create(&tmp) {
        Ok(file) => file,
        Err(err) => {
            log::warn!("Failed to create file {}: {err}", tmp.display());
            return false;
        }
    };
    let mut writer = std::io::BufWriter::new(file);
    let written = ron::Options::default()
        .to_io_writer_pretty(&mut writer, kv, ron::ser::PrettyConfig::default())
        .map_err(|err| err.to_string())
        .and_then(|()| writer.flush().map_err(|err| err.to_string()))
        .and_then(|()| writer.get_ref().sync_all().map_err(|err| err.to_string()));
    drop(writer);
    if let Err(err) = written {
        log::warn!("Failed to serialize app state: {err}");
        std::fs::remove_file(&tmp).ok();
        false
    } else if let Err(err) = with_retries(|| std::fs::rename(&tmp, path), |_| true) {
        // Windows refuses to replace a file another process has open, as a second window does
        // while it reads or saves the settings; that passes in moments (150 ms at most here).
        log::warn!("Failed to replace {}: {err}", path.display());
        std::fs::remove_file(&tmp).ok();
        false
    } else {
        true
    }
}

/// Reads the settings file the way a starting window does. On Windows, opening it while another
/// window renames a fresh save over it can fail for a moment (the file being replaced is shared
/// out or pending delete). Read as "no settings", that started the window on defaults, and its
/// first save then wrote those defaults over the real settings. A missing file and any other
/// error are answered at once.
pub fn read(path: &Path) -> std::io::Result<String> {
    with_retries(|| std::fs::read_to_string(path), passes_in_moments)
}

/// Errors Windows gives while another process replaces the file: access denied (the old file is
/// pending delete) and sharing or lock violations.
fn passes_in_moments(err: &std::io::Error) -> bool {
    cfg!(windows) && matches!(err.raw_os_error(), Some(5 | 32 | 33))
}

/// Runs `op`, and again after 10, 20, 40 and 80 ms while it fails with an error `retry` accepts.
fn with_retries<T>(mut op: impl FnMut() -> std::io::Result<T>, retry: impl Fn(&std::io::Error) -> bool) -> std::io::Result<T> {
    let mut result = op();
    for wait_ms in [10, 20, 40, 80] {
        match &result {
            Err(err) if retry(err) => {}
            _ => break,
        }
        std::thread::sleep(std::time::Duration::from_millis(wait_ms));
        result = op();
    }
    result
}
