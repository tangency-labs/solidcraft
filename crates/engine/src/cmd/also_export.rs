//! Also save as STL, 3MF or STEP, per design: once a design is saved, the same design exported
//! beside it, `<folder>/<design's file name>.stl`, `.3mf` or `.step`, for each format asked for.
//! The design keeps its own choice in its properties (`metadata.also_export`, set in Design
//! Properties or with `document.metadata.set`); `file.save` and `file.save_as` follow it, and a
//! save that names its own `also_export` (an empty list for none) wins.
//!
//! Each file is written by `file.export` with nothing selected and its default options, the
//! same export File › Export writes, except where the window passes a choice of its own
//! ([`export_beside`]). It goes to a private folder beside the design first and
//! then replaces the file at its name in one atomic write, so a failed or half-written export
//! never takes the place of a good one, and a file the design links is never replaced. A failed
//! export is reported, never the save's failure:
//! the design is already safely written when the exports start.

use serde_json::{Value, json};

use crate::params::bad;
use crate::schema::save::AlsoExported;
use crate::{Result, Session};

/// The formats a save can also write, as `also_export` names them, with their file extension.
pub const FORMATS: [(&str, &str); 3] = [("stl", "stl"), ("3mf", "3mf"), ("step", "step")];

/// `also_export` as `cmd` reads it: a list of `stl`, `3mf` and `step` (any case, each once),
/// in the order [`FORMATS`] lists them; an empty list is none. Left out or `null`: the design's
/// own choice (`metadata.also_export`), none when it has none.
pub(crate) fn formats(cmd: &str, p: &Value, s: &Session) -> Result<Vec<&'static str>> {
    let list = match p.get("also_export") {
        None | Some(Value::Null) => return Ok(s.doc.metadata.also_export()),
        Some(Value::Array(list)) => list,
        Some(_) => return Err(bad(cmd, "`also_export` must be a list of formats: stl, 3mf, step")),
    };
    let mut asked = Vec::new();
    for item in list {
        let name = item.as_str().map(str::to_ascii_lowercase);
        let Some((format, _)) = FORMATS.iter().find(|(f, _)| name.as_deref() == Some(*f)) else {
            return Err(bad(cmd, format!("`also_export` takes stl, 3mf and step, not {item}")));
        };
        if !asked.contains(format) {
            asked.push(*format);
        }
    }
    Ok(FORMATS.iter().map(|(f, _)| *f).filter(|f| asked.contains(f)).collect())
}

/// The file `format` goes to beside the design file `design`: the same folder and base name,
/// with the format's extension (`part.sc` → `part.stl`). Only a design's own extension is
/// replaced: the `.2` of a design saved as `rev 1.2` is part of its name (`rev 1.2.stl`).
pub fn sibling_path(design: &str, format: &str) -> String {
    let extension = FORMATS.iter().find(|(f, _)| *f == format).map_or(format, |(_, e)| *e);
    if solidcraft_io::is_design_path(design) {
        std::path::Path::new(design).with_extension(extension).to_string_lossy().into_owned()
    } else {
        format!("{design}.{extension}")
    }
}

/// Export the design in `s` beside its saved file `design`, once for each of `formats` (as
/// [`formats`] reads them). `writer` is `file.export`'s `writer` for STEP (`cadmpeg` while the
/// window's Export STEP and IGES with cadmpeg preference is on); `None` keeps SolidCraft's own.
/// `flat_faces` is `file.export`'s `flat_faces` for STL and 3MF (`compact` while that is Save As
/// Mesh's last choice); `None` keeps `file.export`'s default, shaped.
/// One entry for each format, its `error` set when that file was not written. A design with no
/// bodies writes nothing and returns no entries: there is nothing to export yet.
pub fn export_beside(s: &mut Session, design: &str, formats: &[&str], writer: Option<&str>, flat_faces: Option<&str>) -> Vec<AlsoExported> {
    if formats.is_empty() || s.world_state().is_ok_and(|state| state.bodies.is_empty()) {
        return Vec::new();
    }
    formats
        .iter()
        .map(|format| {
            let path = sibling_path(design, format);
            // Each choice goes only to the formats it is for: `file.export` refuses compact for STEP.
            let option = if *format == "step" { ("writer", writer) } else { ("flat_faces", flat_faces) };
            let error = export_one(s, design, &path, option).err();
            AlsoExported { format: (*format).to_string(), path, error }
        })
        .collect()
}

/// One export beside the design: written in a private folder beside `path`, then moved over
/// `path` in one atomic write. `option` is a `file.export` parameter and its value, left out when
/// `None`. The error leaves out `path`, which the caller reports with it.
fn export_one(s: &mut Session, design: &str, path: &str, option: (&str, Option<&str>)) -> std::result::Result<(), String> {
    if cfg!(target_arch = "wasm32") {
        return Err("the browser keeps only the design file".into());
    }
    // Local only: a design on a network share has its exports written nowhere else.
    if solidcraft_io::vfs::remote(design).is_some() || solidcraft_io::vfs::remote(path).is_some() {
        return Err("exports beside a design are written only on this computer, not to a network location".into());
    }
    // The same folders the save itself may write to.
    solidcraft_io::vfs::check(path).map_err(|e| e.to_string())?;
    let target = std::path::Path::new(path);
    if target.is_dir() {
        return Err("a folder has that name".into());
    }
    if solidcraft_io::safe_write::name_too_long(target) {
        let name = target.file_name().unwrap_or_default().to_string_lossy();
        return Err(format!("the file name {name} is longer than a file system allows"));
    }
    // A file the design links is a source of the design: an export never takes its place.
    let linked = |link: &str| solidcraft_io::vfs::same_file(&super::design_link::resolve(Some(design), link).to_string_lossy(), path);
    if s.doc.links.values().any(|link| linked(&link.path)) {
        return Err("the design links the file of that name, so it was not replaced".into());
    }
    let staging = Staging::new(target).map_err(|e| e.to_string())?;
    let staged = staging.dir.join(target.file_name().unwrap_or_default());
    let staged = staged.to_string_lossy().into_owned();
    let mut params = json!({"path": staged});
    if let (key, Some(value)) = option {
        params[key] = json!(value);
    }
    super::file::export(s, &params).map_err(|e| e.to_string())?;
    let bytes = std::fs::read(&staged).map_err(|e| e.to_string())?;
    solidcraft_io::write_atomic(target, &bytes, false).map_err(|e| e.to_string())
}

/// The private folder an export is written in before it replaces the file beside the design;
/// removed with what is left in it when dropped.
struct Staging {
    dir: std::path::PathBuf,
}

impl Staging {
    fn new(target: &std::path::Path) -> std::io::Result<Self> {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
        // The design's name may fill a file name: the folder's then repeats only its start.
        let dir = solidcraft_io::safe_write::name_beside(target, ".", &format!(".{}.{nanos}.export", std::process::id()));
        // A new folder only, never one already there.
        std::fs::create_dir(&dir)?;
        Ok(Self { dir })
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[cfg(test)]
#[path = "also_export_tests.rs"]
mod tests;
