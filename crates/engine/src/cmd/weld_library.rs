//! `weld.library.*` (#24180 W38): the user's own welding procedures and fillers, in one JSON file in
//! their settings folder, the same file they share (`docs/formats/weld-library.md`). There is no
//! file, and nothing about it is told, until they enter something. A design takes its own copy of a
//! procedure (`weld.library.apply`) and never follows the library by itself.
//!
//! The file belongs to the user, not to a design: changes to it are no undo step. One that cannot
//! be read is told and never written over.
use super::CommandSpec;
use super::markups::new_guid;
use super::weld_procedure::{apply_to, record, reply};
use crate::params::bad;
use crate::schema::weld_cover::{WeldCoverCheckParams, WeldCoverChecked};
use crate::schema::weld_library::{
    WeldLibrary, WeldLibraryApplyParams, WeldLibraryChanged, WeldLibraryCopy, WeldLibraryDeleteParams, WeldLibraryExportParams, WeldLibraryExported,
    WeldLibraryFile, WeldLibraryImportParams, WeldLibraryImported, WeldLibraryListParams, WeldLibraryProcedure, WeldLibrarySetParams,
};
use crate::schema::weld_procedure::WeldProcedureApplied;
use crate::schema::{TypedContract, output_schema_for, read};
use crate::{EngineError, Result, Session};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use solidcraft_doc::weld_procedure::{Filler, MAX_PROCEDURES, WeldProcedure, origin_valid};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write as _};
use std::path::{Path, PathBuf};

const FILE: &str = "weld-library.json";
const FORMAT: &str = "solidcraft-weld-library";
/// Goes up when a key is added, taken away or changes its meaning: an older build refuses the file
/// rather than losing what it cannot read when it writes it.
const VERSION: u32 = 3;
/// The version that has everything but origins, which a library without procedures is still written as.
const VERSION_WITHOUT_ORIGINS: u32 = 1;
/// Beside the library: the file as it was, before the first change to one that holds welders' certificates.
const KEPT: &str = "weld-library-with-certificates";
/// The names tried for that copy, for none that is there is written over.
const KEPT_NAMES: usize = 20;
/// The largest file read or written, as a sheet metal rule pack's.
const MAX_FILE_BYTES: usize = 1 << 20;

const LIST: TypedContract<WeldLibraryListParams> = TypedContract::new();
const SET: TypedContract<WeldLibrarySetParams> = TypedContract::new();
const DELETE: TypedContract<WeldLibraryDeleteParams> = TypedContract::new();
const APPLY: TypedContract<WeldLibraryApplyParams> = TypedContract::new();
const IMPORT: TypedContract<WeldLibraryImportParams> = TypedContract::new();
const EXPORT: TypedContract<WeldLibraryExportParams> = TypedContract::new();
const CHECK: TypedContract<WeldCoverCheckParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("weld.library.list", "List Weld Library", crate::checked!("weld.library.list", list))
        .icon("weld")
        .noundo()
        .doc_only()
        .read_only()
        .contract(&LIST)
        .output(output_schema_for::<WeldLibrary>)
        .params(concat!(
            "→ procedures: [{procedure, in_design: none|same|different|another}], fillers: your own library, kept in your profile and ",
            "empty until you enter something; in_design: the design's own copy of that number, different: from this library and changed ",
            "here since, another: one from elsewhere, which counts in the design"
        )),
    CommandSpec::new("weld.library.set", "Enter Weld Procedure or Filler", crate::checked!("weld.library.set", set))
        .icon("weld")
        .noundo()
        .doc_only()
        .contract(&SET)
        .output(output_schema_for::<WeldLibraryChanged>)
        .params(concat!(
            "procedure?: as weld.procedure.set's; filler?: {designation, form?, product?, diameter_mm?, handling?, density?}; one or both ",
            "→ procedures, fillers: how many the library holds, warning?. In place of the one of its number or designation; no design is changed"
        )),
    CommandSpec::new("weld.library.delete", "Delete from Weld Library", crate::checked!("weld.library.delete", delete))
        .icon("delete")
        .noundo()
        .doc_only()
        .contract(&DELETE)
        .output(output_schema_for::<WeldLibraryChanged>)
        .params(
            "procedure?: number; filler?: designation; one or both → procedures, fillers: how many are left, warning?. Designs keep their copies",
        ),
    CommandSpec::new("weld.library.apply", "Apply from Weld Library", crate::checked!("weld.library.apply", apply))
        .icon("weld")
        .contract(&APPLY)
        .output(output_schema_for::<WeldProcedureApplied>)
        .params(concat!(
            "number: a procedure of your library; ids?: welds (left out: every weld that names it) → number, applied: ids. The design ",
            "takes its own copy, in place of the one of its number, and the welds what it says, as weld.procedure.apply; one undo step"
        )),
    CommandSpec::new("weld.library.check", "Check Against Weld Library", crate::checked!("weld.library.check", check))
        .icon("weld")
        .noundo()
        .read_only()
        .contract(&CHECK)
        .output(output_schema_for::<WeldCoverChecked>)
        .params(concat!(
            "ids?: welds (left out: all); number?: one of your library's procedures (left out: all) → welds, as weld.procedure.check gives ",
            "them, the best first: weld.library.apply gives a weld the one you choose. Nothing is changed"
        )),
    CommandSpec::new("weld.library.import", "Import Weld Library", crate::checked!("weld.library.import", import))
        .icon("import")
        .noundo()
        .doc_only()
        .contract(&IMPORT)
        .output(output_schema_for::<WeldLibraryImported>)
        .params(concat!(
            "path?|text?: a weld library file (JSON); replace?: true takes the file's where yours of that name says something else → ",
            "added, replaced, skipped, unchanged: numbers and designations, warning?. All of the file or, where it is not valid, nothing"
        )),
    CommandSpec::new("weld.library.export", "Export Weld Library", crate::checked!("weld.library.export", export))
        .icon("weld")
        .noundo()
        .doc_only()
        .contract(&EXPORT)
        .output(output_schema_for::<WeldLibraryExported>)
        .params(concat!("path?: the .json file to write (left out: the text comes back as text) → procedures, fillers, path?, text?")),
];

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Library {
    pub(super) procedures: Vec<WeldProcedure>,
    pub(super) fillers: Vec<Filler>,
    /// Each procedure's mark, by its number ([`Library::mark`]).
    pub(super) origins: BTreeMap<String, String>,
}

/// The library as its file holds it.
#[derive(Serialize)]
struct Written<'a> {
    format: &'static str,
    version: u32,
    procedures: &'a [WeldProcedure],
    fillers: &'a [Filler],
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    origins: &'a BTreeMap<String, String>,
}

/// What a file says it is, read before the rest so that a newer one is told as such.
#[derive(Deserialize)]
struct Head {
    #[serde(default)]
    format: String,
    #[serde(default)]
    version: u32,
}

impl Library {
    /// The library in a file's `bytes`: all of it, checked, or why not.
    fn parse(bytes: &[u8]) -> std::result::Result<Self, String> {
        if bytes.len() > MAX_FILE_BYTES {
            return Err("it is over 1 MiB".into());
        }
        let text = std::str::from_utf8(bytes).map_err(|_| "it is not UTF-8 text")?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let head: Head = serde_json::from_str(text).map_err(|e| e.to_string())?;
        if head.format != FORMAT {
            return Err(format!("it is not a weld library: its `format` is not `{FORMAT}`"));
        }
        if head.version > VERSION {
            return Err(format!("it is of version {}, from a newer SolidCraft; this one reads up to version {VERSION}", head.version));
        }
        let file: WeldLibraryFile = serde_json::from_str(text).map_err(|e| e.to_string())?;
        if file.version == 0 {
            return Err("its version is not valid".into());
        }
        if file.version < VERSION && !file.origins.is_empty() {
            return Err(format!("it holds origins, which only a file of version {VERSION} may"));
        }
        let own = |e: EngineError| e.to_string();
        let library = Self {
            procedures: record(FILE, &file.procedures).map_err(own)?,
            fillers: record(FILE, &file.fillers).map_err(own)?,
            origins: file.origins,
        };
        library.validate()?;
        Ok(library)
    }

    /// Bounded, every entry valid, every number and designation there once.
    fn validate(&self) -> std::result::Result<(), String> {
        if [self.procedures.len(), self.fillers.len()].into_iter().any(|held| held > MAX_PROCEDURES) {
            return Err(format!("a weld library holds at most {MAX_PROCEDURES} each of procedures and fillers"));
        }
        let mut seen = BTreeSet::new();
        for (n, procedure) in self.procedures.iter().enumerate() {
            procedure.validate().map_err(|why| format!("procedure {}: {why}", n + 1))?;
            if !seen.insert(&procedure.number) {
                return Err(format!("procedure `{}` is there twice", procedure.number));
            }
        }
        seen.clear();
        for (n, filler) in self.fillers.iter().enumerate() {
            filler.validate().map_err(|why| format!("filler {}: {why}", n + 1))?;
            if !seen.insert(&filler.designation) {
                return Err(format!("filler `{}` is there twice", filler.designation));
            }
        }
        if let Some((number, _)) = self.origins.iter().find(|(number, origin)| !origin_valid(origin) || !self.has(number)) {
            return Err(format!("the origin of `{number}` is no mark of a procedure here"));
        }
        Ok(())
    }

    fn text(&self) -> std::result::Result<String, String> {
        let written = Written {
            format: FORMAT,
            version: if self.origins.is_empty() { VERSION_WITHOUT_ORIGINS } else { VERSION },
            procedures: &self.procedures,
            fillers: &self.fillers,
            origins: &self.origins,
        };
        serde_json::to_string_pretty(&written).map_err(|e| e.to_string())
    }

    fn has(&self, number: &str) -> bool {
        self.procedures.iter().any(|own| own.number == number)
    }

    /// Gives every procedure a mark of its own, which it keeps while it is changed here, and forgets those of
    /// procedures that are gone: a design's copy with that mark came from here. Random, so it names nobody.
    fn mark(&mut self) {
        let mut origins = std::mem::take(&mut self.origins);
        origins.retain(|number, _| self.has(number));
        for own in &self.procedures {
            origins.entry(own.number.clone()).or_insert_with(new_guid);
        }
        self.origins = origins;
    }

    /// The library in the file at `path`; an empty one where there is none.
    pub(super) fn load(path: &Path) -> std::result::Result<Self, String> {
        Self::bytes(path)?.map_or_else(|| Ok(Self::default()), |bytes| Self::parse(&bytes))
    }

    /// The file at `path` as it is, up to a little over the most a library may have; none where there is none.
    fn bytes(path: &Path) -> std::result::Result<Option<Vec<u8>>, String> {
        match std::fs::symlink_metadata(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.to_string()),
            // (a link neither: it is not followed on writing)
            Ok(meta) if !meta.is_file() => return Err("it is not a regular file".into()),
            Ok(_) => {}
        }
        let mut bytes = Vec::new();
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        file.take(MAX_FILE_BYTES as u64 + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        Ok(Some(bytes))
    }

    fn counts(&self) -> WeldLibraryChanged {
        WeldLibraryChanged { procedures: self.procedures.len(), fillers: self.fillers.len(), warning: None, param_warnings: Vec::new() }
    }
}

/// A trouble with the library's file, not with what the caller gave. The file is told by its name alone: its
/// folder has the user's own name in it, and whoever ran the command, an outside program perhaps, reads this.
pub(super) fn trouble(path: &Path, why: impl std::fmt::Display) -> EngineError {
    let name = path.file_name().map_or(path, Path::new);
    let mut why = why.to_string();
    // (the words of a write that fails may hold the whole path)
    if let Some(folder) = path.parent().map(|folder| folder.display().to_string()).filter(|folder| !folder.is_empty()) {
        why = why.replace(&folder, "…");
    }
    EngineError::Other(format!("your weld library {}: {why}", name.display()))
}

/// Where the library is kept: beside the app's own settings, whatever folders a caller's files are
/// held to (plugins need the `app` permission, `crate::plugin::command_group`).
pub(super) fn place(s: &Session) -> Result<PathBuf> {
    let folder = s.plugin_state.user_settings_dir().filter(|folder| folder.is_absolute());
    folder.map(|folder| folder.join(FILE)).ok_or_else(|| EngineError::Other("there is no user profile here to keep a weld library in".into()))
}

/// What kinds of papers a library has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WeldLibraryKinds {
    pub procedures: bool,
    pub fillers: bool,
}

/// What the user's library has, for a menu drawn at every frame: its file is read again only where it is another one, or its
/// time or length changed. Nothing of what is in it is kept here. One that cannot be read has nothing.
pub(super) fn kinds(s: &Session) -> WeldLibraryKinds {
    type Seen = (PathBuf, std::time::SystemTime, u64, WeldLibraryKinds);
    static SEEN: std::sync::Mutex<Option<Seen>> = std::sync::Mutex::new(None);
    let look = || {
        let path = place(s).ok()?;
        // (before it is read: a change during that is seen the next time)
        let file = std::fs::symlink_metadata(&path).ok()?;
        let (when, length) = (file.modified().ok()?, file.len());
        let mut seen = SEEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((_, _, _, kinds)) = seen.as_ref().filter(|own| own.0 == path && own.1 == when && own.2 == length) {
            return Some(*kinds);
        }
        let library = Library::load(&path).ok()?;
        let kinds = WeldLibraryKinds { procedures: !library.procedures.is_empty(), fillers: !library.fillers.is_empty() };
        *seen = Some((path, when, length, kinds));
        Some(kinds)
    };
    look().unwrap_or_default()
}

pub(super) fn opened(s: &Session) -> Result<Library> {
    let path = place(s)?;
    Library::load(&path).map_err(|why| trouble(&path, why))
}

/// Whether the library file `bytes` holds welders' certificates, which this SolidCraft does not write again.
fn holds_certificates(bytes: &[u8]) -> bool {
    #[derive(Deserialize)]
    struct Old {
        #[serde(default)]
        certificates: Value,
    }
    let bytes = bytes.strip_prefix("\u{feff}".as_bytes()).unwrap_or(bytes);
    let old = serde_json::from_slice::<Old>(bytes).map(|old| old.certificates).unwrap_or_default();
    !old.is_null() && old.as_array().is_none_or(|own| !own.is_empty())
}

/// The library's file at `path`, whose content is `bytes`, kept as it is in a file beside it, and that file's name. None
/// that is there is written over; one with the same content, from a change that failed after it, is taken for the copy.
fn keep_as_it_was(path: &Path, bytes: &[u8]) -> std::result::Result<String, String> {
    for n in 1..=KEPT_NAMES {
        let name = if n == 1 { format!("{KEPT}.json") } else { format!("{KEPT}-{n}.json") };
        let copy = path.with_file_name(&name);
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&copy) {
            Ok(mut file) => {
                let written = std::fs::metadata(path)
                    .and_then(|own| file.set_permissions(own.permissions()))
                    .and_then(|()| file.write_all(bytes))
                    .and_then(|()| file.sync_all());
                if let Err(e) = written {
                    // (half a copy is none; it is this call's own file)
                    drop(file);
                    let _ = std::fs::remove_file(&copy);
                    return Err(e.to_string());
                }
                return Ok(name);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if Library::bytes(&copy).is_ok_and(|there| there.as_deref() == Some(bytes)) {
                    return Ok(name);
                }
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("there are too many such files already".into())
}

/// `edit` made to the library and written, whole or not at all, while no other SolidCraft changes it. The second is what
/// to tell the user: once, where the file held welders' certificates, that they are kept no more and where the old file is.
pub(super) fn change<T>(s: &Session, edit: impl FnOnce(&mut Library) -> Result<T>) -> Result<(T, Option<String>)> {
    if s.plugin_state.preview {
        return Err(EngineError::Other("a plugin's preview cannot change your weld library".into()));
    }
    let path = place(s)?;
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).map_err(|e| trouble(&path, e))?;
    }
    // a file of its own: the library's is replaced when written, and a lock on it with it
    let lock = path.with_extension("lock");
    match std::fs::symlink_metadata(&lock) {
        Ok(meta) if !meta.is_file() => return Err(trouble(&path, "its lock file is not a regular file")),
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(trouble(&path, e)),
        _ => {}
    }
    let lock = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(lock);
    let lock = lock.map_err(|e| trouble(&path, e))?;
    lock.try_lock().map_err(|e| match e {
        std::fs::TryLockError::WouldBlock => trouble(&path, "another SolidCraft is changing it now; try again"),
        std::fs::TryLockError::Error(e) => trouble(&path, e),
    })?;
    let held = Library::bytes(&path).map_err(|why| trouble(&path, why))?;
    let mut library = held.as_deref().map_or_else(|| Ok(Library::default()), Library::parse).map_err(|why| trouble(&path, why))?;
    let before = library.clone();
    let mut told = None;
    let made = edit(&mut library)?;
    if library != before {
        library.mark();
        library.validate().map_err(|why| trouble(&path, why))?;
        let text = library.text().map_err(|why| trouble(&path, why))?;
        if text.len() > MAX_FILE_BYTES {
            return Err(trouble(&path, "it would be over 1 MiB"));
        }
        if let Some(held) = held.filter(|held| holds_certificates(held)) {
            let kept = keep_as_it_was(&path, &held);
            let kept =
                kept.map_err(|why| trouble(&path, format!("nothing was changed, for the file with its certificates could not be copied: {why}")))?;
            told = Some(format!(
                "Welders' certificates are no longer kept in your weld library. The file as it was, with them, is {kept} in the same folder"
            ));
        }
        solidcraft_io::safe_write::write_atomic_no_follow(&path, text.as_bytes()).map_err(|e| trouble(&path, e))?;
    }
    Ok((made, told))
}

/// `new` in `list`, in place of the one `same` as it.
pub(super) fn put<T>(list: &mut Vec<T>, new: T, same: impl Fn(&T, &T) -> bool) {
    match list.iter_mut().find(|own| same(own, &new)) {
        Some(own) => *own = new,
        None => list.push(new),
    }
}

fn same_number(a: &WeldProcedure, b: &WeldProcedure) -> bool {
    a.number == b.number
}

fn same_designation(a: &Filler, b: &Filler) -> bool {
    a.designation == b.designation
}

fn list(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.library.list";
    let WeldLibraryListParams {} = read(CMD, p)?;
    let Library { procedures, fillers, origins, .. } = opened(s)?;
    let entry = |procedure: WeldProcedure| {
        let in_design = match s.doc.weld_procedures.iter().find(|own| same_number(&own.procedure, &procedure)) {
            None => WeldLibraryCopy::None,
            Some(own) if own.procedure == procedure => WeldLibraryCopy::Same,
            // (told apart by where the design's copy came from, not by its number: two shops both have a WPS-017)
            Some(own) if own.origin.is_some() && own.origin.as_ref() == origins.get(&procedure.number) => WeldLibraryCopy::Different,
            Some(_) => WeldLibraryCopy::Another,
        };
        WeldLibraryProcedure { procedure, in_design }
    };
    let procedures = procedures.into_iter().map(entry).collect();
    reply(CMD, &WeldLibrary { procedures, fillers, param_warnings: Vec::new() })
}

fn set(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.library.set";
    let params: WeldLibrarySetParams = read(CMD, p)?;
    let procedure: Option<WeldProcedure> = params.procedure.as_ref().map(|given| record(CMD, given)).transpose()?;
    let filler: Option<Filler> = params.filler.as_ref().map(|given| record(CMD, given)).transpose()?;
    if procedure.is_none() && filler.is_none() {
        return Err(bad(CMD, "give a procedure, a filler or both"));
    }
    if let Some(procedure) = &procedure {
        procedure.validate().map_err(|why| bad(CMD, why))?;
    }
    if let Some(filler) = &filler {
        filler.validate().map_err(|why| bad(CMD, why))?;
    }
    let (counts, warning) = change(s, |library| {
        if let Some(procedure) = procedure {
            put(&mut library.procedures, procedure, same_number);
        }
        if let Some(filler) = filler {
            put(&mut library.fillers, filler, same_designation);
        }
        Ok(library.counts())
    })?;
    reply(CMD, &WeldLibraryChanged { warning, ..counts })
}

fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.library.delete";
    let params: WeldLibraryDeleteParams = read(CMD, p)?;
    if params.procedure.is_none() && params.filler.is_none() {
        return Err(bad(CMD, "give a procedure's number, a filler's designation or both"));
    }
    let remove = |library: &mut Library| -> Result<WeldLibraryChanged> {
        if let Some(number) = &params.procedure {
            let at = library.procedures.iter().position(|own| own.number == *number);
            library.procedures.remove(at.ok_or_else(|| bad(CMD, format!("your weld library has no procedure `{number}`")))?);
        }
        if let Some(designation) = &params.filler {
            let at = library.fillers.iter().position(|own| own.designation == *designation);
            library.fillers.remove(at.ok_or_else(|| bad(CMD, format!("your weld library has no filler `{designation}`")))?);
        }
        Ok(library.counts())
    };
    // looked for first: a refusal leaves no folder and no lock file behind
    remove(&mut opened(s)?)?;
    let (counts, warning) = change(s, remove)?;
    reply(CMD, &WeldLibraryChanged { warning, ..counts })
}

fn check(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.library.check";
    let params: WeldCoverCheckParams = read(CMD, p)?;
    super::weld_cover::check(s, CMD, params, opened(s)?.procedures, "your weld library")
}

fn apply(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.library.apply";
    let params: WeldLibraryApplyParams = read(CMD, p)?;
    let library = opened(s)?;
    let origin = library.origins.get(&params.number).cloned();
    let procedure = library.procedures.into_iter().find(|own| own.number == params.number);
    let procedure = procedure.ok_or_else(|| bad(CMD, format!("your weld library has no procedure `{}`", params.number)))?;
    apply_to(s, CMD, &procedure, origin, params.ids)
}

/// `theirs` into `own` one by one, in place of the one `same` as it, each named in the list of `told`
/// it belongs to.
fn merge<T: PartialEq>(
    own: &mut Vec<T>,
    theirs: Vec<T>,
    same: impl Fn(&T, &T) -> bool,
    name: impl Fn(&T) -> String,
    replace: bool,
    told: &mut WeldLibraryImported,
) {
    for new in theirs {
        let called = name(&new);
        match own.iter_mut().find(|old| same(old, &new)) {
            None => {
                own.push(new);
                told.added.push(called);
            }
            Some(old) if *old == new => told.unchanged.push(called),
            Some(old) if replace => {
                *old = new;
                told.replaced.push(called);
            }
            Some(_) => told.skipped.push(called),
        }
    }
}

fn import(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.library.import";
    let params: WeldLibraryImportParams = read(CMD, p)?;
    let bytes = match (params.text, params.path) {
        (Some(text), None) => text.into_bytes(),
        (None, Some(path)) => solidcraft_io::vfs::read(&path, MAX_FILE_BYTES).map_err(|e| EngineError::Other(format!("{path}: {e}")))?,
        _ => return Err(bad(CMD, "give `path` or `text`, one of them")),
    };
    let theirs = Library::parse(&bytes).map_err(|why| bad(CMD, format!("nothing was imported: {why}")))?;
    if theirs == Library::default() {
        // nothing to take, nothing written
        return reply(CMD, &WeldLibraryImported::default());
    }
    let (told, warning) = change(s, |library| {
        let mut told = WeldLibraryImported::default();
        merge(&mut library.procedures, theirs.procedures, same_number, |procedure| procedure.number.clone(), params.replace, &mut told);
        // (a procedure that was here keeps the mark it has)
        for (number, origin) in theirs.origins {
            library.origins.entry(number).or_insert(origin);
        }
        merge(&mut library.fillers, theirs.fillers, same_designation, |filler| filler.designation.clone(), params.replace, &mut told);
        Ok(told)
    })?;
    reply(CMD, &WeldLibraryImported { warning, ..told })
}

fn export(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.library.export";
    let params: WeldLibraryExportParams = read(CMD, p)?;
    if params.path.as_ref().is_some_and(|path| !path.to_ascii_lowercase().ends_with(".json")) {
        return Err(bad(CMD, "`path` must end in .json"));
    }
    let library = opened(s)?;
    let text = library.text().map_err(|why| bad(CMD, why))?;
    let mut told = WeldLibraryExported {
        procedures: library.procedures.len(),
        fillers: library.fillers.len(),
        path: None,
        text: None,
        param_warnings: Vec::new(),
    };
    match params.path {
        Some(path) => {
            // as weld.export: checked just before, then written whole or not at all
            solidcraft_io::vfs::check(&path).map_err(|e| EngineError::Other(e.to_string()))?;
            solidcraft_io::write_atomic(Path::new(&path), text.as_bytes(), false).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
            told.path = Some(path);
        }
        None => told.text = Some(text),
    }
    reply(CMD, &told)
}

#[cfg(test)]
#[path = "weld_library_tests.rs"]
mod tests;
