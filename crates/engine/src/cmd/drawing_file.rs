//! Drawing files (`.scdwg`): a drawing kept in a file of its own beside the design it draws, the
//! Linked design way of working, where a Unified design keeps its drawings in its own `.sc`.
//!
//! A drawing file is a drawing container ([`solidcraft_io::write_drawing_container`]): its
//! `drawing.json` names the design it draws as a source with a path, relative to the drawing
//! file's folder. Opening one (`doc.open`, or `drawing.open_file` on that design) opens the design
//! it draws with the drawing in it, the source rebound to the design itself, so its views draw as
//! any drawing's do. The session remembers the drawing's file ([`Session::drawing_files`]): saving
//! the design writes the drawing back there, its source the design's file again, and leaves it out
//! of the design's own file. A drawing file is guarded as the design's file is
//! ([`Session::changed_files`]), replaced only when its drawing changed, and kept as `.bak` then.
//! `drawing.save_file` puts a drawing of the design in a file of its own the same way. Saving the
//! design to another file (Save As) leaves the drawing files with the design they draw, changed by
//! something else or not: the new file holds the drawings itself ([`Session::writes_drawing_files`]).

use std::path::Path;
use std::sync::Arc;

use serde_json::Value;
use solidcraft_doc::drawing::Drawing;
use solidcraft_doc::ids;
use solidcraft_io::design_lock::FileStamp;

use super::CommandSpec;
use super::design_link::{absolute, resolve, same_file, stored};
use crate::params::bad;
use crate::schema::drawing_file::{OpenFileParams, OpenFileResult, SaveFileParams, SaveFileResult};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

/// The longest drawing file path taken, in bytes, as a template's.
const MAX_PATH_BYTES: usize = 4096;
const OPEN_FILE_CONTRACT: TypedContract<OpenFileParams> = TypedContract::new();
const SAVE_FILE_CONTRACT: TypedContract<SaveFileParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("drawing.open_file", "Open Drawing File", crate::checked!("drawing.open_file", open_file))
        .any_part()
        .icon("open")
        .noundo()
        .doc_only()
        .contract(&OPEN_FILE_CONTRACT)
        .output(output_schema_for::<OpenFileResult>)
        .params(
            "path: a .scdwg drawing file of this design → {path, drawing: its id, now the drawing open, name, design: the design file it draws}. The drawing joins this design and opens; saving the design writes it back to its own file and leaves it out of the design's. The design must be saved: a drawing file names the design file it draws, and that must be this one (doc.open with the drawing file opens the design it draws first).",
        ),
    CommandSpec::new("drawing.save_file", "Save Drawing to File", crate::checked!("drawing.save_file", save_file))
        .any_part()
        .icon("save")
        .noundo()
        .doc_only()
        .contract(&SAVE_FILE_CONTRACT)
        .output(output_schema_for::<SaveFileResult>)
        .params(
            "path: a .scdwg file; drawing?: id or name (default: the drawing open); overwrite?: bool (as file.save, when `path` is the file the drawing is kept in already) → {path, bytes, drawing, design: the design file it draws, moved_out?: true when it was in the design's own file, which keeps it until the design is saved again}. Writes the drawing as a drawing file of its own beside the design it draws, and keeps it there: later saves of the design write it to that file and leave it out of the design's. The design must be saved first, as the drawing file names it.",
        ),
];

fn to_reply<T: serde::Serialize>(cmd: &str, reply: T) -> Result<Value> {
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

/// A drawing file's path as given: a `.scdwg` name, at most [`MAX_PATH_BYTES`] long.
fn drawing_path<'a>(cmd: &str, given: &'a str) -> Result<&'a str> {
    if given.trim().is_empty() || given.len() > MAX_PATH_BYTES || !solidcraft_io::is_drawing_path(given) {
        return Err(bad(cmd, format!("`path` must be a .{} file of at most {MAX_PATH_BYTES} bytes", solidcraft_io::DRAWING_EXT)));
    }
    Ok(given)
}

/// The design file a drawing file draws: its first source with a path, whole, read against the
/// drawing file's folder.
pub(crate) fn drawn_design(drawing: &Drawing, file: &str) -> Option<String> {
    drawing.sources.iter().find_map(|source| source.path.as_deref()).map(|path| absolute(&resolve(Some(file), path)).to_string_lossy().into_owned())
}

/// The design file `drawing`, read from the drawing file `file`, draws, whole, for opening it.
/// The path is stored in the file, so it is judged like a linked design's before anything looks
/// at it: as stored and as resolved against the drawing file, from its text, before any disk or
/// network call. A network location not allowed or a device is refused.
pub(crate) fn design_to_open(cmd: &str, drawing: &Drawing, file: &str) -> Result<String> {
    let design = drawn_design(drawing, file)
        .filter(|design| solidcraft_io::is_design_path(design))
        .ok_or_else(|| bad(cmd, format!("{file}: the drawing names no design file to draw")))?;
    let stored = drawing.sources.iter().find_map(|source| source.path.as_deref()).unwrap_or_default();
    for named in [stored, design.as_str()] {
        if solidcraft_io::vfs::design_path_refusal(named, Some(file)).is_some() {
            solidcraft_io::vfs::check_design_path(named, Some(file)).map_err(|e| bad(cmd, format!("{file}: the design it draws: {e}")))?;
        }
    }
    Ok(design)
}

/// The design file the drawing file at `file` draws, whole, when it can be read and may be
/// opened: where the app looks for a tab that has it open before opening it again, and for
/// another SolidCraft that has.
pub fn design_of(file: &str) -> Option<String> {
    let (drawing, _) = read("doc.open", file).ok()?;
    design_to_open("doc.open", &drawing, file).ok()
}

/// Read the drawing file at `file`, with its stamp.
pub(crate) fn read(cmd: &str, file: &str) -> Result<(Drawing, Option<FileStamp>)> {
    solidcraft_io::vfs::check(file).map_err(|e| EngineError::Other(e.to_string()))?;
    solidcraft_io::read_drawing_file_stamped(file).map_err(|e| bad(cmd, format!("{file}: {e}")))
}

fn open_file(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "drawing.open_file";
    let request: OpenFileParams = crate::schema::read(cmd, p)?;
    let file = drawing_path(cmd, &request.path)?;
    let (drawing, disk) = read(cmd, file)?;
    let reply = attach(cmd, s, file, drawing, disk)?;
    to_reply(cmd, reply)
}

/// Put `drawing`, read from the drawing file `file`, into the design `s` holds, which must be the
/// design it draws, and open it: [`Session::drawing_files`] keeps its file for the design's saves,
/// and [`Session::drawing_disks`] its stamp `disk`.
pub(crate) fn attach(cmd: &str, s: &mut Session, file: &str, mut drawing: Drawing, disk: Option<FileStamp>) -> Result<OpenFileResult> {
    let Some(design) = s.path.clone() else {
        return Err(bad(cmd, "save the design first: a drawing file names the design file it draws"));
    };
    let whole_file = absolute(Path::new(file)).to_string_lossy().into_owned();
    let drawn = drawn_design(&drawing, file).ok_or_else(|| bad(cmd, format!("{file}: the drawing names no design file to draw")))?;
    // Every source made whole against the drawing file's folder, as a design's are once it opens;
    // the design itself is the one it draws.
    let mut found = false;
    for source in &mut drawing.sources {
        let Some(path) = source.path.take() else { continue };
        let whole = absolute(&resolve(Some(file), &path));
        if same_file(&whole, Path::new(&design)) {
            found = true;
        } else {
            source.path = Some(whole.to_string_lossy().into_owned());
        }
    }
    if !found {
        return Err(bad(cmd, format!("{file} draws {drawn}, not this design: open the drawing file with doc.open to open the design it draws")));
    }
    // The same file open again: its drawing is the one already here.
    if let Some((&id, _)) =
        s.drawing_files.iter().find(|(id, path)| s.doc.drawing(**id).is_some() && same_file(Path::new(path), Path::new(&whole_file)))
    {
        s.open_drawing = Some(id);
        return Ok(opened(&whole_file, id, s, &design));
    }
    solidcraft_doc::drawing::check_count(s.doc.drawings.len() + 1).map_err(|e| bad(cmd, e.to_string()))?;
    // A drawing of this design with its id already (one saved to a file and still in the design's
    // own file) keeps its place: the file's gets an id of its own.
    if s.doc.drawing(drawing.id).is_some() {
        let taken = s.doc.drawings.iter().map(|d| d.id).collect();
        drawing.id = s.ids.next(&taken).map_err(|e| bad(cmd, e.to_string()))?;
    }
    drawing.validate().map_err(|e| bad(cmd, format!("{file}: {e}")))?;
    let id = drawing.id;
    // Not a change to the design: what it would ask to save is only what it asked before.
    s.join_saved_drawing(Arc::new(drawing));
    keep(s, id, &whole_file, disk);
    s.open_drawing = Some(id);
    Ok(opened(&whole_file, id, s, &design))
}

/// Keep the drawing `id` in the drawing file `file`, which was just read or written as `disk`.
/// Returns whether it was kept in a drawing file before.
fn keep(s: &mut Session, id: u64, file: &str, disk: Option<FileStamp>) -> bool {
    match disk {
        Some(disk) => s.drawing_disks.insert(id, disk),
        None => s.drawing_disks.remove(&id),
    };
    s.drawing_files.insert(id, file.to_owned()).is_some()
}

fn opened(file: &str, id: u64, s: &Session, design: &str) -> OpenFileResult {
    OpenFileResult {
        path: file.to_string(),
        drawing: ids::encode(id),
        name: s.doc.drawing(id).map(|d| d.name.clone()).unwrap_or_default(),
        design: design.to_string(),
        param_warnings: Vec::new(),
    }
}

fn save_file(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "drawing.save_file";
    let request: SaveFileParams = crate::schema::read(cmd, p)?;
    let file = drawing_path(cmd, &request.path)?;
    solidcraft_io::vfs::check(file).map_err(|e| EngineError::Other(e.to_string()))?;
    let id = match request.drawing.as_deref() {
        Some(given) => super::drawing::named(cmd, s, &serde_json::json!({ "drawing": given }))?,
        None => s.open_drawing.ok_or_else(|| bad(cmd, "open a drawing first (drawing.open), or name one with `drawing`"))?,
    };
    let Some(design) = s.path.clone() else {
        return Err(bad(cmd, "save the design first: a drawing file names the design file it draws"));
    };
    let whole_file = absolute(Path::new(file)).to_string_lossy().into_owned();
    if same_file(Path::new(&whole_file), Path::new(&design)) {
        return Err(bad(cmd, "`path` is the design's own file"));
    }
    if let Some((other, _)) = s.drawing_files.iter().find(|(other, path)| **other != id && same_file(Path::new(path), Path::new(&whole_file))) {
        return Err(bad(cmd, format!("{file} is the file of another drawing of this design ({})", ids::encode(*other))));
    }
    // Its own file again: guarded as the design's saves guard it.
    let own = s.drawing_files.get(&id).is_some_and(|kept| same_file(Path::new(kept), Path::new(&whole_file)));
    // Opened read-only, that file stays as it is too. A design only marked read-only on disk (a PDM
    // does, checked in) leaves its drawing file, checked out on its own, to be saved.
    if own && s.read_only && !solidcraft_io::safe_write::is_read_only_on_disk(Path::new(&design)) {
        return Err(bad(cmd, format!("{file}: the design was opened read-only; save the drawing to another file")));
    }
    if own && request.overwrite != Some(true) && s.changed_drawings().contains(&id) {
        return Err(EngineError::FileChangedOnDisk(vec![whole_file]));
    }
    let bytes = file_drawing(s, id, &design, &whole_file).and_then(|drawing| file_bytes(&drawing)).map_err(|e| bad(cmd, e))?;
    solidcraft_io::vfs::check(file).map_err(|e| EngineError::Other(e.to_string()))?;
    let disk =
        solidcraft_io::safe_write::write_design_atomic(Path::new(&whole_file), &bytes).map_err(|e| EngineError::Other(format!("{file}: {e}")))?;
    let was_kept = keep(s, id, &whole_file, disk);
    let in_design_file = s.drawing_kept_in_its_file(id);
    let moved_out = !was_kept && in_design_file;
    to_reply(cmd, SaveFileResult { path: whole_file, bytes: bytes.len(), drawing: ids::encode(id), design, moved_out, param_warnings: Vec::new() })
}

/// What the drawing file at `file` holds for the design's drawing `id`, with the design saved at
/// `design`: the drawing as the design's file would keep it, its own source that file, every source
/// kept relative to the drawing file's folder.
fn file_drawing(s: &Session, id: u64, design: &str, file: &str) -> std::result::Result<Drawing, String> {
    let saved = crate::as_saved(&s.doc, &s.visibility, &s.dimension_values);
    let drawing = saved.drawing(id).ok_or_else(|| format!("the design has no drawing {}", ids::encode(id)))?;
    let mut drawing = (**drawing).clone();
    for source in &mut drawing.sources {
        let whole = source.path.as_deref().map_or_else(|| absolute(Path::new(design)), |path| absolute(Path::new(path)));
        source.path = Some(stored(Some(file), &whole));
    }
    Ok(drawing)
}

/// The bytes of the drawing file that holds `drawing` ([`file_drawing`]).
fn file_bytes(drawing: &Drawing) -> std::result::Result<Vec<u8>, String> {
    let bytes = solidcraft_io::write_drawing_container(drawing).map_err(|e| format!("{}: {e}", drawing.name))?;
    if bytes.len() > solidcraft_io::MAX_DESIGN_BYTES {
        return Err(format!("{} is over {} MiB, more than a drawing file may be", drawing.name, solidcraft_io::MAX_DESIGN_BYTES >> 20));
    }
    Ok(bytes)
}

/// What each drawing file held before a save wrote to it (`None`: there was no file), with the
/// drawing it keeps and the stamp the session had of it, to put back when the save goes no
/// further: a drawing file already written names the design where it was being saved, which may
/// not be there.
pub(crate) struct Written(Vec<(u64, String, Option<Vec<u8>>, Option<FileStamp>)>);

impl Written {
    /// Put the files back as they were, and their stamps: one that something else changed before
    /// the save still counts as changed. Returns what to add to the save's error: the files that
    /// could not be put back.
    pub(crate) fn put_back(self, s: &mut Session) -> String {
        let mut left = String::new();
        // Also after a cancelled save, whose watch would stop these writes too.
        solidcraft_kernel::watch::scoped(None, || {
            for (id, file, before, disk) in self.0 {
                match restore(&file, before) {
                    Ok(()) => _ = keep(s, id, &file, disk),
                    Err(e) => left.push_str(&format!("; {file} was written and could not be put back: {e}")),
                }
            }
        });
        left
    }
}

/// `file` as it was before the save: its earlier bytes, or nothing there. A file the save did not
/// get to change is left alone.
fn restore(file: &str, before: Option<Vec<u8>>) -> std::io::Result<()> {
    let Some(before) = before else {
        // The file the write made: where a link at `file` leads, not the link. When the link
        // can't be followed, the write could not follow it either.
        let Ok(made) = solidcraft_io::safe_write::atomic_write_path(Path::new(file)) else { return Ok(()) };
        return match solidcraft_io::vfs::remove(&made.to_string_lossy()) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    };
    if solidcraft_io::vfs::read(file, solidcraft_io::MAX_DESIGN_BYTES).is_ok_and(|now| now == before) {
        return Ok(());
    }
    solidcraft_io::write_atomic(Path::new(file), &before, false)
}

/// Write each of the design's drawings kept in a file of its own ([`Session::drawing_files`]) to
/// that file, for the design saved at `design`: before the design's own file, which leaves them
/// out ([`Session::design_saved`]). A drawing deleted since is not written, nor one its file
/// holds as it is, and none is when `design` is another file than the one they draw
/// ([`Session::writes_drawing_files`]). A file that is replaced is kept as `.bak`, as the design's
/// is. When one can't be written, those written before it are put back.
pub(crate) fn write_all(s: &mut Session, design: &str) -> Result<Written> {
    let mut written = Written(Vec::new());
    if !s.writes_drawing_files(design) {
        return Ok(written);
    }
    let kept: Vec<(u64, String)> =
        s.drawing_files.iter().filter(|(id, _)| s.doc.drawing(**id).is_some()).map(|(id, file)| (*id, file.clone())).collect();
    for (id, file) in kept {
        match write_one(s, id, design, file, &mut written) {
            Ok(true) => {}
            Ok(false) => continue,
            Err(e) => return Err(EngineError::Other(format!("{e}{}", written.put_back(s)))),
        }
        // This drawing is complete. A portal replacement cannot be interrupted, but
        // the next drawing and the design's own file can still be stopped.
        if let Some(progress) = solidcraft_doc::progress::current() {
            progress.next_save();
        }
    }
    Ok(written)
}

/// Write the drawing `id` to its drawing file `file`. `false`: the file holds it as it is.
fn write_one(s: &mut Session, id: u64, design: &str, file: String, written: &mut Written) -> std::result::Result<bool, String> {
    solidcraft_io::vfs::check(&file).map_err(|e| e.to_string())?;
    let drawing = file_drawing(s, id, design, &file).map_err(|e| format!("{file}: {e}"))?;
    if let Ok((held, disk)) = solidcraft_io::read_drawing_file_stamped(&file)
        && held == drawing
    {
        keep(s, id, &file, disk);
        return Ok(false);
    }
    let bytes = file_bytes(&drawing).map_err(|e| format!("{file}: {e}"))?;
    let before = match solidcraft_io::vfs::read(&file, solidcraft_io::MAX_DESIGN_BYTES) {
        Ok(before) => Some(before),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        // A file that can't be read could not be put back, so it is not written over.
        Err(e) => return Err(format!("{file}: {e}")),
    };
    // Kept before the write: one made in place (a document portal) can fail part way.
    written.0.push((id, file.clone(), before, s.drawing_disks.get(&id).copied()));
    let disk = solidcraft_io::safe_write::write_design_atomic(Path::new(&file), &bytes).map_err(|e| format!("{file}: {e}"))?;
    keep(s, id, &file, disk);
    Ok(true)
}

impl Session {
    /// Whether saving the design to `path` writes its drawing files ([`Session::drawing_files`]):
    /// only its own file, however it is spelt, is the one they draw. A copy saved to another file
    /// holds its drawings itself, and the drawing files stay the original's (#39388).
    pub(crate) fn writes_drawing_files(&self, path: &str) -> bool {
        !self.drawing_files.is_empty() && self.path.as_deref().is_none_or(|own| solidcraft_io::vfs::same_file(own, path))
    }
}
