//! Splitting a Unified design into a Linked design (owner, 2026-12-05). A design can stay one
//! Unified design (`.sc`, the default, holding anything) or keep its parts in `.scprt` files, its
//! assembly in a `.scasm` and its drawings in `.scdwg` files, which link each other. The extension
//! restricts nothing: a part file is a design file like `.sc`, and a design may mix its own
//! components with links to any of them.
//!
//! - `component.save_part`: one component's history moves to a part file and the component links
//!   it, as `component.extract` does it ([`super::component_link`]).
//! - `component.split_all`: the same for every component at the top of the design that isn't
//!   linked yet; the reply names the `.scasm` to save the design as.
//!
//! File › Package flattens a Linked design back into one Unified design.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::CommandSpec;
use super::design_link::absolute;
use crate::params::{bad, str_};
use crate::schema::TypedContract;
use crate::schema::component_link::ExtractResult;
use crate::schema::output_schema_for;
use crate::schema::split_files::{KeptComponent, SavePartParams, SplitAllParams, SplitAllResult, SplitPart};
use crate::{EngineError, Result, Session};

const SAVE_PART_CONTRACT: TypedContract<SavePartParams> = TypedContract::new();
const SPLIT_ALL_CONTRACT: TypedContract<SplitAllParams> = TypedContract::new();

/// The longest file path taken, in bytes, as `component.extract` takes it.
const MAX_PATH_BYTES: usize = 4096;

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("component.save_part", "Save as Part File", crate::checked!("component.save_part", save_part))
        .icon("export")
        .contract(&SAVE_PART_CONTRACT)
        .output(output_schema_for::<ExtractResult>)
        .params(
            "component: id or name of a component that is not linked; path?: the part file to write (default: the component's name \
             with .scprt, in the design's folder, refused when that file is already there; any design file name, .scprt as a rule) → its history, \
             sketches, the parameters it \
             uses, its materials and looks, its subcomponents and their joints move to that file, and the component links it at the \
             same placement, so joints and references to its faces and edges keep working (a Linked design). One undo step; the file \
             written stays. Returns as component.extract",
        ),
    CommandSpec::new("component.split_all", "Split into Part Files", crate::checked!("component.split_all", split_all))
        .icon("export")
        .contract(&SPLIT_ALL_CONTRACT)
        .output(output_schema_for::<SplitAllResult>)
        .params(
            "folder?: where the part files go (default: the design's folder); overwrite?: bool (default false: refused, with nothing \
             written, when a part file is already there; the design's own file and a file it links are never written over, \
             that part gets a ` (2)` name) → every component at the top of the design that is not linked becomes a \
             part file named after it (.scprt) and a link to it, as component.save_part makes each, as one undo step; parts: \
             [{component, name, path}], kept: [{component, name, why}] (the components that can't go, with the reason), assembly: \
             the .scasm file to save this design as with file.save_as, so the split design is a Linked design, warnings",
        ),
];

/// The component's name as a file name, as Insert STEP's split names its files
/// ([`super::file::split_step::sanitize_stem`]): what a file system refuses in one is a `_`, a long
/// name is cut short, and a Windows device name (`AUX`, `nul`) gets a leading `_`. A name with
/// nothing to keep is `Untitled`.
fn file_stem(name: &str) -> String {
    if name.trim().trim_end_matches('.').trim().is_empty() {
        return "Untitled".to_string();
    }
    super::file::split_step::sanitize_stem(name)
}

/// Whether something is at `file`: in the storage the save writes to (browser storage too), or a
/// link there, even a dangling one.
fn already_there(file: &Path) -> bool {
    let path = file.to_string_lossy();
    solidcraft_io::vfs::exists(&path)
        || (cfg!(not(target_arch = "wasm32")) && solidcraft_io::vfs::check(&path).is_ok() && std::fs::symlink_metadata(file).is_ok())
}

/// The folder new files go in: `folder` when given, else the design's own; refused for a design
/// with no file, whose folder isn't known.
fn folder_for(s: &Session, cmd: &str, folder: Option<&str>) -> Result<PathBuf> {
    if let Some(folder) = folder.filter(|f| !f.trim().is_empty()) {
        if folder.len() >= MAX_PATH_BYTES {
            return Err(bad(cmd, "`folder` is too long"));
        }
        return Ok(absolute(Path::new(folder)));
    }
    let own = s.path.as_deref().ok_or_else(|| bad(cmd, "save the design first: the new files go beside its file (or give a folder)"))?;
    Ok(absolute(Path::new(own)).parent().map(Path::to_path_buf).unwrap_or_default())
}

/// The file `component.save_part` writes a component named `name` to when the call names none.
fn default_part_file(folder: &Path, name: &str) -> PathBuf {
    folder.join(format!("{}.{}", file_stem(name), solidcraft_io::PART_EXT))
}

/// The file `component.split_all` writes the next component, named `name`, to: two components of
/// one name get files of their own, `Plate.scprt`, `Plate (2).scprt`. One name is what a disk that
/// ignores case and Unicode form takes it for. Never a file `in_use` (the design's own, or one it
/// links): those get another name.
fn next_part_file(folder: &Path, name: &str, taken: &mut BTreeSet<String>, in_use: impl Fn(&Path) -> bool) -> PathBuf {
    let stem = file_stem(name);
    let mut n = 1;
    loop {
        let file =
            folder.join(if n == 1 { format!("{stem}.{}", solidcraft_io::PART_EXT) } else { format!("{stem} ({n}).{}", solidcraft_io::PART_EXT) });
        if taken.insert(solidcraft_io::vfs::name_key(&file.to_string_lossy())) && !in_use(&file) {
            return file;
        }
        n += 1;
    }
}

/// The components `component.split_all` takes, but for those that can't go: at the top, not linked.
fn splittable(s: &Session) -> impl Iterator<Item = &solidcraft_doc::Component> {
    s.doc.components.iter().filter(move |c| c.id != 0 && c.parent == 0 && !s.doc.links.contains_key(&c.id))
}

/// Every part file `component.save_part` or `component.split_all` (`id`) may write in `s` under a
/// name the call `p` does not give, so a caller can tell beforehand what would be written over. It
/// asks nothing of the disk; a component that turns out not to go only makes the files fewer.
pub fn unnamed_part_files(s: &Session, id: &str, p: &Value) -> Vec<PathBuf> {
    match id {
        "component.save_part" if str_(p, "path").is_none_or(|x| x.trim().is_empty()) => {
            let (Ok(folder), Ok(comp)) = (folder_for(s, id, None), super::component_link::component_key(s, p, "component", id)) else {
                return Vec::new();
            };
            s.doc.components.iter().filter(|c| c.id == comp).map(|c| default_part_file(&folder, &c.name)).collect()
        }
        "component.split_all" => {
            let Ok(folder) = folder_for(s, id, str_(p, "folder")) else { return Vec::new() };
            let own = s.path.as_deref();
            let key = |file: &Path| solidcraft_io::vfs::name_key(&absolute(file).to_string_lossy());
            let links = s.doc.links.values().map(|link| key(&super::design_link::resolve(own, &link.path)));
            let in_use: BTreeSet<String> = own.map(|own| key(Path::new(own))).into_iter().chain(links).collect();
            let mut taken = BTreeSet::new();
            splittable(s).map(|c| next_part_file(&folder, &c.name, &mut taken, |file| in_use.contains(&key(file)))).collect()
        }
        _ => Vec::new(),
    }
}

/// `component.save_part`: `component.extract` to a part file.
fn save_part(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "component.save_part";
    let comp = super::component_link::component_key(s, p, "component", cmd)?;
    let path = match str_(p, "path").filter(|x| !x.trim().is_empty()) {
        Some(given) => given.to_string(),
        None => {
            let name = s.doc.components.iter().find(|c| c.id == comp).map(|c| c.name.clone()).unwrap_or_default();
            let file = default_part_file(&folder_for(s, cmd, None)?, &name);
            // The caller never saw this name: whatever is there is not theirs to have replaced.
            if already_there(&file) {
                return Err(bad(cmd, format!("{} is already there (nothing was written; give `path` to write it, or another name)", file.display())));
            }
            file.to_string_lossy().into_owned()
        }
    };
    super::component_link::extract_component(s, &json!({"component": comp, "path": path})).map_err(|e| renamed(e, cmd))
}

/// An error of `component.extract` as the command that called it says it.
fn renamed(e: EngineError, cmd: &str) -> EngineError {
    match e {
        EngineError::BadParams { msg, .. } => bad(cmd, msg),
        other => other,
    }
}

/// What went wrong, without the command's name in front.
fn message(e: EngineError) -> String {
    match e {
        EngineError::BadParams { msg, .. } => msg,
        other => other.to_string(),
    }
}

/// `component.split_all`: every top-level component not linked yet to a part file of its own.
fn split_all(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "component.split_all";
    let request: SplitAllParams = crate::schema::read(cmd, p)?;
    let folder = folder_for(s, cmd, request.folder.as_deref())?;
    let overwrite = request.overwrite.unwrap_or(false);
    let mut chosen: Vec<(u64, String, PathBuf)> = Vec::new();
    let mut kept = Vec::new();
    let mut taken = BTreeSet::new();
    let own = s.path.as_deref().map(|own| absolute(Path::new(own)));
    for c in splittable(s) {
        if let Some(why) = s.extract_refusal(c.id) {
            kept.push(KeptComponent { component: c.id, name: c.name.clone(), why });
            continue;
        }
        let file = next_part_file(&folder, &c.name, &mut taken, |file| super::component_link::file_in_use(s, file).is_some());
        chosen.push((c.id, c.name.clone(), file));
    }
    if chosen.is_empty() {
        let why = if kept.is_empty() {
            "the design has no component of its own at the top to split: they are linked already, or there are none".to_string()
        } else {
            kept.iter().map(|k| format!("{}: {}", k.name, k.why)).collect::<Vec<_>>().join("; ")
        };
        return Err(bad(cmd, why));
    }
    if !overwrite {
        let there: Vec<String> = chosen.iter().filter(|(_, _, f)| already_there(f)).map(|(_, _, f)| f.display().to_string()).collect();
        if !there.is_empty() {
            return Err(bad(cmd, format!("already there (nothing was written; overwrite: true replaces them): {}", there.join(", "))));
        }
    }
    let mut parts = Vec::new();
    let mut warnings = Vec::new();
    // A part that fails puts the design back as it was: the part files written before it go too,
    // so trying again is not refused as "already there" (as a split STEP import does).
    let (mut created, mut replaced) = (Vec::new(), Vec::new());
    for (component, name, file) in chosen {
        let path = file.to_string_lossy().into_owned();
        // Listed before the save: a failed write can still leave a partial file. Only a file
        // surely absent is the run's own to take back: one in the storage the save writes to
        // (browser storage too), a link there (even a dangling one), or a lookup that fails is
        // left alone.
        let absent = !solidcraft_io::vfs::exists(&path)
            && (cfg!(target_arch = "wasm32") || matches!(std::fs::symlink_metadata(&file), Err(e) if e.kind() == std::io::ErrorKind::NotFound));
        if absent {
            created.push(file)
        } else {
            replaced.push(file)
        }
        // The reply has no copies: they are not searched for (#28831).
        let done = super::component_link::extract_for_split(s, &json!({"component": component, "path": path}))
            .map_err(|e| super::file::split_step::with_rollback(&created, &replaced, bad(cmd, format!("{name}: {}", message(e)))))?;
        warnings.extend(done["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|w| format!("{name}: {w}")));
        parts.push(SplitPart { component, name, path });
    }
    let stem = own.as_ref().and_then(|own| own.file_stem()).map(|x| x.to_string_lossy().into_owned()).unwrap_or_else(|| file_stem(&s.doc.name));
    let assembly = folder.join(format!("{stem}.{}", solidcraft_io::ASSEMBLY_EXT)).to_string_lossy().into_owned();
    reply(cmd, SplitAllResult { parts, kept, assembly, warnings, param_warnings: Vec::new() })
}

fn reply(cmd: &str, out: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(out).map_err(|e| bad(cmd, e.to_string()))
}

#[cfg(test)]
#[path = "split_files_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
