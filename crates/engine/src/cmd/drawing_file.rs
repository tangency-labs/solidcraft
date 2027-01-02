//! Drawing files (`.scdwg`): a drawing kept in a file of its own beside the design it draws, the
//! Linked design way of working, where a Unified design keeps its drawings in its own `.sc`.
//!
//! A drawing file is a drawing container ([`solidcraft_io::write_drawing_container`]): its
//! `drawing.json` names the design it draws as a source with a path, relative to the drawing
//! file's folder. Opening one (`doc.open`, or `drawing.open_file` on that design) opens the design
//! it draws with the drawing in it, the source rebound to the design itself, so its views draw as
//! any drawing's do. The session remembers the drawing's file ([`Session::drawing_files`]): saving
//! the design writes the drawing back there, its source the design's file again, and leaves it out
//! of the design's own file. `drawing.save_file` puts a drawing of the design in a file of its own
//! the same way. Saving the design to another file (Save As) leaves the drawing files with the
//! design they draw: the new file holds the drawings itself ([`Session::writes_drawing_files`]).

use std::path::Path;
use std::sync::Arc;

use serde_json::Value;
use solidcraft_doc::drawing::Drawing;
use solidcraft_doc::ids;
use solidcraft_io::design_lock::{FileStamp, changed_since};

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
            "path: a .scdwg file; drawing?: id or name (default: the drawing open) → {path, bytes, drawing, design: the design file it draws, moved_out?: true when it was in the design's own file, which keeps it until the design is saved again}. Writes the drawing as a drawing file of its own beside the design it draws, and keeps it there: later saves of the design write it to that file and leave it out of the design's. The design must be saved first, as the drawing file names it.",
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

/// The path of the design a drawing file draws is stored in the file, so it is judged as a linked
/// design's is, before any disk or network call: as stored, and as resolved (`design`) against the
/// drawing file. A network location not allowed or a device is refused.
pub(crate) fn check_drawn(drawing: &Drawing, design: &str, file: &str) -> std::io::Result<()> {
    let stored = drawing.sources.iter().find_map(|source| source.path.as_deref()).unwrap_or_default();
    for named in [stored, design] {
        if solidcraft_io::vfs::design_path_refusal(named, Some(file)).is_some() {
            solidcraft_io::vfs::check_design_path(named, Some(file))?;
        }
    }
    Ok(())
}

/// The design file the drawing file at `file` draws, whole, when it can be read: where the app
/// looks for a tab that has it open before opening it again. `None` for a path [`check_drawn`]
/// refuses, so the app asks the disk nothing about it and `doc.open` says why.
pub fn design_of(file: &str) -> Option<String> {
    let drawing = read("doc.open", file).ok()?;
    let design = drawn_design(&drawing, file).filter(|design| solidcraft_io::is_design_path(design))?;
    check_drawn(&drawing, &design, file).is_ok().then_some(design)
}

/// Read the drawing file at `file`.
pub(crate) fn read(cmd: &str, file: &str) -> Result<Drawing> {
    solidcraft_io::vfs::check(file).map_err(|e| EngineError::Other(e.to_string()))?;
    solidcraft_io::read_drawing_file(file).map_err(|e| bad(cmd, format!("{file}: {e}")))
}

fn open_file(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "drawing.open_file";
    let request: OpenFileParams = crate::schema::read(cmd, p)?;
    let file = drawing_path(cmd, &request.path)?;
    let drawing = read(cmd, file)?;
    let reply = attach(cmd, s, file, drawing)?;
    to_reply(cmd, reply)
}

/// Put `drawing`, read from the drawing file `file`, into the design `s` holds, which must be the
/// design it draws, and open it: [`Session::drawing_files`] keeps its file for the design's saves.
pub(crate) fn attach(cmd: &str, s: &mut Session, file: &str, mut drawing: Drawing) -> Result<OpenFileResult> {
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
        s.open_sheet = s.doc.drawing(id).and_then(|drawing| drawing.sheets.first()).map(|sheet| sheet.id);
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
    s.drawing_files.insert(id, whole_file.clone());
    s.open_drawing = Some(id);
    s.open_sheet = s.doc.drawing(id).and_then(|drawing| drawing.sheets.first()).map(|sheet| sheet.id);
    Ok(opened(&whole_file, id, s, &design))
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
    let bytes = file_bytes(s, id, &design, &whole_file).map_err(|e| bad(cmd, e))?;
    solidcraft_io::vfs::check(file).map_err(|e| EngineError::Other(e.to_string()))?;
    if !holds(&whole_file, &bytes) {
        check_not_read_only(&whole_file)?;
        solidcraft_io::write_atomic(Path::new(&whole_file), &bytes, false).map_err(|e| EngineError::Other(format!("{file}: {e}")))?;
    }
    let was_kept = s.drawing_files.insert(id, whole_file.clone()).is_some();
    let in_design_file = s.drawing_kept_in_its_file(id);
    let moved_out = !was_kept && in_design_file;
    to_reply(cmd, SaveFileResult { path: whole_file, bytes: bytes.len(), drawing: ids::encode(id), design, moved_out, param_warnings: Vec::new() })
}

/// Whether the drawing file at `file` already holds `bytes`: a save leaves such a file alone,
/// read-only or not.
fn holds(file: &str, bytes: &[u8]) -> bool {
    solidcraft_io::vfs::read(file, bytes.len()).is_ok_and(|disk| disk == bytes)
}

/// A drawing file marked read-only on disk is never replaced, as a design's file is not: Unix
/// would let the rename through.
fn check_not_read_only(file: &str) -> Result<()> {
    if solidcraft_io::safe_write::is_read_only_on_disk(Path::new(file)) {
        return Err(EngineError::Other(format!(
            "{file}: the drawing file is read-only on disk; save the drawing to another file with drawing.save_file"
        )));
    }
    Ok(())
}

/// [`check_not_read_only`] for every drawing file a save of the design to `design` changes: asked
/// before the save writes anything.
pub(crate) fn check_writable(s: &Session, design: &str) -> Result<()> {
    if !s.writes_drawing_files(design) {
        return Ok(());
    }
    for (&id, file) in &s.drawing_files {
        if s.doc.drawing(id).is_none() {
            continue;
        }
        solidcraft_io::vfs::check(file).map_err(|e| EngineError::Other(e.to_string()))?;
        if let Err(refused) = check_not_read_only(file) {
            let bytes = file_bytes(s, id, design, file).map_err(|e| EngineError::Other(format!("{file}: {e}")))?;
            if !holds(file, &bytes) {
                return Err(refused);
            }
        }
    }
    Ok(())
}

/// The bytes of the drawing file at `file` for the design's drawing `id`, with the design saved at
/// `design`: the drawing as the design's file would keep it, its own source that file, every source
/// kept relative to the drawing file's folder.
pub(crate) fn file_bytes(s: &Session, id: u64, design: &str, file: &str) -> std::result::Result<Vec<u8>, String> {
    let saved = crate::as_saved(&s.doc, &s.visibility, &s.dimension_values);
    let drawing = saved.drawing(id).ok_or_else(|| format!("the design has no drawing {}", ids::encode(id)))?;
    let mut drawing = (**drawing).clone();
    for source in &mut drawing.sources {
        let whole = source.path.as_deref().map_or_else(|| absolute(Path::new(design)), |path| absolute(Path::new(path)));
        source.path = Some(stored(Some(file), &whole));
    }
    let bytes = solidcraft_io::write_drawing_container(&drawing).map_err(|e| format!("{}: {e}", drawing.name))?;
    if bytes.len() > solidcraft_io::MAX_DESIGN_BYTES {
        return Err(format!("{} is over {} MiB, more than a drawing file may be", drawing.name, solidcraft_io::MAX_DESIGN_BYTES >> 20));
    }
    Ok(bytes)
}

/// What each drawing file held before a save wrote to it (`None`: there was no file), to put back
/// when the save goes no further: a drawing file already written names the design where it was
/// being saved, which may not be there. Last, the stamp of the file the save wrote (`None`: that
/// write failed, or the browser), as another program may have written it since.
pub(crate) struct Written<'a>(Vec<(&'a str, Option<Vec<u8>>, Option<FileStamp>)>);

impl Written<'_> {
    /// Put the files back as they were. Returns what to add to the save's error: the files that
    /// could not be.
    pub(crate) fn put_back(self) -> String {
        let mut left = String::new();
        // Also after a cancelled save, whose watch would stop these writes too.
        solidcraft_kernel::watch::scoped(None, || {
            for (file, before, ours) in self.0 {
                if let Err(e) = restore(file, before, ours.as_ref()) {
                    left.push_str(&format!("; {file} was written and could not be put back: {e}"));
                }
            }
        });
        left
    }
}

/// `file` as it was before the save: its earlier bytes, or nothing there. A file the save did not
/// get to change is left alone, and so is one that is no longer `ours`: another program's work.
fn restore(file: &str, before: Option<Vec<u8>>, ours: Option<&FileStamp>) -> std::io::Result<()> {
    let Some(before) = before else {
        if ours.is_some_and(|ours| changed_since(file, ours)) {
            return Ok(());
        }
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
    match solidcraft_io::safe_write::write_expected_atomic(Path::new(file), &before, false, ours) {
        Err(e) if !solidcraft_io::safe_write::is_changed_on_disk(&e) => Err(e),
        _ => Ok(()),
    }
}

/// Write each of the design's drawings kept in a file of its own ([`Session::drawing_files`]) to
/// that file, for the design saved at `design`: before the design's own file, which leaves them
/// out ([`Session::design_saved`]). A drawing deleted since is not written, and none is when
/// `design` is another file than the one they draw ([`Session::writes_drawing_files`]). When one
/// can't be written, those written before it are put back.
pub(crate) fn write_all<'a>(s: &'a Session, design: &str) -> Result<Written<'a>> {
    let mut written = Written(Vec::new());
    if !s.writes_drawing_files(design) {
        return Ok(written);
    }
    for (&id, file) in &s.drawing_files {
        if s.doc.drawing(id).is_none() {
            continue;
        }
        if let Err(e) = write_one(s, id, design, file, &mut written) {
            return Err(EngineError::Other(format!("{e}{}", written.put_back())));
        }
        // This drawing is complete. A portal replacement cannot be interrupted, but
        // the next drawing and the design's own file can still be stopped.
        if let Some(progress) = solidcraft_doc::progress::current() {
            progress.next_save();
        }
    }
    Ok(written)
}

fn write_one<'a>(s: &Session, id: u64, design: &str, file: &'a str, written: &mut Written<'a>) -> std::result::Result<(), String> {
    solidcraft_io::vfs::check(file).map_err(|e| e.to_string())?;
    let bytes = file_bytes(s, id, design, file).map_err(|e| format!("{file}: {e}"))?;
    if holds(file, &bytes) {
        return Ok(());
    }
    let before = match solidcraft_io::vfs::read(file, solidcraft_io::MAX_DESIGN_BYTES) {
        Ok(before) => Some(before),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        // A file that can't be read could not be put back, so it is not written over.
        Err(e) => return Err(format!("{file}: {e}")),
    };
    // Kept before the write: one made in place (a document portal) can fail part way.
    written.0.push((file, before, None));
    let ours = solidcraft_io::safe_write::write_expected_atomic(Path::new(file), &bytes, false, None).map_err(|e| format!("{file}: {e}"))?;
    if let Some(last) = written.0.last_mut() {
        last.2 = ours;
    }
    Ok(())
}

impl Session {
    /// Whether saving the design to `path` writes its drawing files ([`Session::drawing_files`]):
    /// only its own file, however it is spelt, is the one they draw. A copy saved to another file
    /// holds its drawings itself, and the drawing files stay the original's (#39388).
    pub(crate) fn writes_drawing_files(&self, path: &str) -> bool {
        !self.drawing_files.is_empty() && self.own_file_save.unwrap_or_else(|| self.saves_own_file(path))
    }

    /// Whether `path` is the design's own file, or its first one. A [`Session::scratch`] copy
    /// without a path goes by the file of the design it copies. A running save keeps the answer
    /// ([`Session::own_file_save`]): a link changed meanwhile could give another one, and a
    /// drawing would then be in neither file.
    pub(crate) fn saves_own_file(&self, path: &str) -> bool {
        self.design_path().is_none_or(|own| solidcraft_io::vfs::same_file(own, path))
    }
}
