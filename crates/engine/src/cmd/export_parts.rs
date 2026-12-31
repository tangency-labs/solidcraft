//! `file.export_parts`: one STEP file per part of an assembly, named by a template (#39272). The
//! parts are those the bill of materials counts, each once however often it is placed, and each file
//! has the part in its own coordinates.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;

use serde_json::{Value, json};
use solidcraft_doc::bom::{self, Group, Request, Tree};
use solidcraft_doc::metadata::{Owner, keys};
use solidcraft_doc::{BomType, Component, ModelBody};
use solidcraft_io::{ComponentCurves, StepAssemblyOptions, StepAssemblyRoot};

use super::CommandSpec;
use super::file::{prove_for_export, publish_export_file, refuse_cancelled_export};
use super::split_files::{already_there, folder_for};
use crate::export_name::{COMPONENT, DESIGN, file_name, fill};
use crate::params::bad;
use crate::schema::TypedContract;
use crate::schema::export_parts::{ExportPartsParams, ExportPartsResult, PartFile, SkippedPart};
use crate::schema::output_schema_for;
use crate::{EngineError, Result, Session};

const EXPORT_PARTS_CONTRACT: TypedContract<ExportPartsParams> = TypedContract::new();

/// The file name when none is given.
const DEFAULT_NAME: &str = "{part_number}_rev{revision}";

pub static COMMANDS: &[CommandSpec] =
    &[CommandSpec::new("file.export_parts", "Export Each Part as STEP", crate::checked!("file.export_parts", export_parts))
        .icon("export")
        .noundo()
        .contract(&EXPORT_PARTS_CONTRACT)
        .output(output_schema_for::<ExportPartsResult>)
        .params(
            "folder: where the files go (made when missing); name?: the file name without extension (default \
             \"{part_number}_rev{revision}\"; {component}, {design} and the part properties in braces stand for their values); \
             components?: [ids or names] (default: every part); overwrite?: bool (default false: refused when a file is already \
             there); dry_run?: bool (default false; true writes nothing and gives the same list) → one STEP file for each part \
             the bill of materials counts as normal or inseparable, once however often it is placed, in the part's own \
             coordinates and with its part number and revision. A normal part's file has its own bodies (the parts placed in it \
             have files of their own), an inseparable one's everything placed inside it. Nothing is written when a part has no \
             value for a property its file name uses, or when two parts get one file name (overwrite doesn't change that): the \
             error names them, and a dry run lists them as problems. Never opens a dialog and leaves the design as it is. → \
             folder, dry_run, files: [{component, name, part_number?, revision?, quantity, path, bytes?}], skipped: [{component, \
             name, reason}] (purchased and reference parts, components without bodies or with mesh bodies only, and the design's \
             own bodies), problems?, warnings?",
        )];

/// What the bill of materials counts of one component.
#[derive(Default)]
struct Counted {
    /// Its placements that get a file.
    made: u64,
    /// One of them is inseparable: the file has what is placed inside it.
    contents: bool,
    purchased: bool,
}

/// A part to write: its row of the reply and what its file holds.
struct Part {
    file: PartFile,
    contents: bool,
    bodies: Vec<ModelBody>,
}

fn export_parts(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.export_parts";
    let request: ExportPartsParams = crate::schema::read(cmd, p)?;
    if request.folder.trim().is_empty() {
        return Err(bad(cmd, "`folder` is empty: give the folder the files go in"));
    }
    let folder = folder_for(s, cmd, Some(&request.folder))?;
    let template = request.name.as_deref().map(str::trim).filter(|name| !name.is_empty()).unwrap_or(DEFAULT_NAME);
    let dry_run = request.dry_run.unwrap_or(false);
    let mut only = HashSet::new();
    for asked in request.components.iter().flatten() {
        only.insert(super::component_link::component_key(s, &json!({"component": asked.0}), "component", cmd)?);
    }
    let only = request.components.is_some().then_some(only);

    let (mut parts, skipped) = parts_of(s, cmd, only.as_ref())?;
    let overwrite = request.overwrite.unwrap_or(false);
    let mut problems = name_files(s, cmd, template, &folder, overwrite, &mut parts)?;
    if parts.is_empty() {
        problems.push("no part to export: the bill of materials counts none with an exact body".into());
    }
    let mut warnings = Vec::new();
    if !dry_run {
        if !problems.is_empty() {
            return Err(bad(cmd, format!("nothing was written: {}", problems.join("; "))));
        }
        warnings = write(s, &mut parts, overwrite)?;
    }
    let out = ExportPartsResult {
        folder: folder.to_string_lossy().into_owned(),
        dry_run,
        files: parts.into_iter().map(|part| part.file).collect(),
        skipped,
        problems,
        warnings,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(out).map_err(|e| bad(cmd, e.to_string()))
}

/// The parts that get a file, in the order of the bill of materials, and the components that get
/// none. With `only`, just those components.
fn parts_of(s: &Session, cmd: &str, only: Option<&HashSet<u64>>) -> Result<(Vec<Part>, Vec<SkippedPart>)> {
    let state = s.model.state();
    // By definition: two components of one part number are two parts here, and get told apart.
    let request = Request { group: Group::Definition, ..Request::default() };
    let mut tree = Tree::new(&s.doc, &state);
    let list = bom::list(&mut tree, &request).map_err(|e| bad(cmd, e.to_string()))?;
    let mut order = Vec::new();
    let mut counted: HashMap<u64, Counted> = HashMap::new();
    for (_, row) in list.rows_deep() {
        for &id in &row.components {
            let entry = counted.entry(id).or_insert_with(|| {
                order.push(id);
                Counted::default()
            });
            match row.bom_type {
                BomType::Purchased => entry.purchased = true,
                BomType::Reference => {}
                BomType::Normal | BomType::Phantom => entry.made += row.count,
                BomType::Inseparable => {
                    entry.made += row.count;
                    entry.contents = true;
                }
            }
        }
    }
    // One part's bodies: copies of them that the list counts as more of the part are left out.
    let own = |id: u64| tree.own_bodies(id);
    // Every body in a component, for what is placed inside an inseparable part: all its copies there
    // belong to that part.
    let mut every: HashMap<u64, Vec<&ModelBody>> = HashMap::new();
    for (body, owner) in state.bodies.iter().zip(s.doc.model_body_components(&state)) {
        every.entry(owner).or_default().push(body);
    }
    let painted = s.doc.painted(&state);
    let painted: HashMap<&str, &ModelBody> = painted.bodies.iter().map(|b| (b.name.as_str(), b)).collect();
    let mut inside: HashMap<u64, Vec<u64>> = HashMap::new();
    for placed in s.doc.active_occurrences() {
        inside.entry(placed.parent).or_default().push(placed.component);
    }
    let by_id: HashMap<u64, &Component> = s.doc.components.iter().map(|c| (c.id, c)).collect();
    let asked = |id: u64| only.is_none_or(|only| only.contains(&id));
    let (mut parts, mut skipped) = (Vec::new(), Vec::new());
    if only.is_none() && !own(0).is_empty() {
        skipped.push(SkippedPart { component: 0, name: s.doc.name.clone(), reason: "the design's own bodies are in no component".into() });
    }
    // The components of the list first, then those it doesn't count.
    order.extend(s.doc.components.iter().map(|c| c.id).filter(|id| !counted.contains_key(id) && (only.is_some() || !own(*id).is_empty())));
    for id in order.into_iter().filter(|id| *id != 0 && asked(*id)) {
        let Some(component) = by_id.get(&id) else { continue };
        let count = counted.remove(&id).unwrap_or_default();
        let placed = if count.contents { with_contents(id, &inside) } else { Vec::new() };
        let holds = own(id).iter().chain(placed.iter().filter_map(|id| every.get(id)).flatten());
        let bodies: Vec<ModelBody> = holds.filter_map(|b| painted.get(b.name.as_str())).map(|b| (*b).clone()).collect();
        let reason = if count.made == 0 && count.purchased {
            "a purchased part"
        } else if count.made == 0 && component.metadata.bom_type() == BomType::Reference {
            "a reference part"
        } else if count.made == 0 {
            "the bill of materials has no row for it: it isn't placed, or it is part of another component"
        } else if bodies.is_empty() {
            "it has no bodies of its own"
        } else if bodies.iter().all(|b| b.body.is_mesh()) {
            "it has mesh bodies only, which a STEP file doesn't hold"
        } else {
            let file = PartFile {
                component: id,
                name: component.name.clone(),
                part_number: component.metadata.part_number().unwrap_or_default().into(),
                revision: component.metadata.revision().unwrap_or_default().into(),
                quantity: count.made,
                path: String::new(),
                bytes: None,
            };
            parts.push(Part { file, contents: count.contents, bodies });
            continue;
        };
        skipped.push(SkippedPart { component: id, name: component.name.clone(), reason: reason.into() });
    }
    Ok((parts, skipped))
}

/// Every component placed inside `component` at any depth, each once.
fn with_contents(component: u64, inside: &HashMap<u64, Vec<u64>>) -> Vec<u64> {
    let mut seen = HashSet::from([component]);
    let mut all = vec![component];
    let mut at = 0;
    while let Some(id) = all.get(at) {
        for &child in inside.get(id).into_iter().flatten() {
            if seen.insert(child) {
                all.push(child);
            }
        }
        at += 1;
    }
    all.retain(|id| *id != component);
    all
}

/// Gives each part its path, and says what keeps the files from being written: a property without a
/// value, one name for two parts, a file that is already there.
fn name_files(s: &Session, cmd: &str, template: &str, folder: &std::path::Path, overwrite: bool, parts: &mut [Part]) -> Result<Vec<String>> {
    let mut problems = Vec::new();
    let mut taken: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, part) in parts.iter_mut().enumerate() {
        let Some(component) = s.doc.components.iter().find(|c| c.id == part.file.component) else { continue };
        let (mut unknown, mut empty) = (None, Vec::new());
        let named = fill(template, |name| {
            let value = match name {
                DESIGN => s.doc.name.as_str(),
                COMPONENT => component.name.as_str(),
                _ if keys(Owner::Component).any(|k| k.name == name) => component.metadata.text(name).unwrap_or_default(),
                _ => {
                    unknown.get_or_insert_with(|| name.to_string());
                    return None;
                }
            };
            if value.trim().is_empty() && !empty.iter().any(|e| e == name) {
                empty.push(name.to_string());
            }
            Some(value)
        });
        if let Some(name) = unknown {
            let known = keys(Owner::Component).map(|k| k.name).collect::<Vec<_>>().join(", ");
            return Err(bad(cmd, format!("`name` has {{{name}}}, which stands for nothing: use {COMPONENT}, {DESIGN}, {known}")));
        }
        if !empty.is_empty() {
            problems.push(format!("{} has no {}", component.name, empty.join(" and no ")));
        }
        let Some(stem) = file_name(&named) else {
            if empty.is_empty() {
                problems.push(format!("{}: `{named}` can't be a file name", component.name));
            }
            continue;
        };
        let path: PathBuf = folder.join(format!("{stem}.step"));
        part.file.path = path.to_string_lossy().into_owned();
        taken.entry(solidcraft_io::vfs::name_key(&part.file.path)).or_default().push(i);
        if let Some(why) = super::component_link::file_in_use(s, &path) {
            problems.push(format!("{}: {why}", part.file.path));
        } else if !overwrite && already_there(&path) {
            problems.push(format!("{} is already there (overwrite: true replaces it)", part.file.path));
        }
    }
    for same in taken.values().filter(|same| same.len() > 1) {
        let files: Vec<&PartFile> = same.iter().filter_map(|i| parts.get(*i)).map(|part| &part.file).collect();
        let names = files.iter().map(|f| format!("{} (id {})", f.name, f.component)).collect::<Vec<_>>().join(" and ");
        problems.push(format!("{names} get the same file name, {}", files.first().map(|f| f.path.as_str()).unwrap_or_default()));
    }
    Ok(problems)
}

/// Makes every file first, so that a part that can't be written leaves nothing behind, and then
/// writes them. Gives what the files leave out.
fn write(s: &Session, parts: &mut [Part], overwrite: bool) -> Result<Vec<String>> {
    let (made, warnings) = make(s, parts).or_else(|e| refuse_cancelled_export().and(Err(e)))?;
    let mut written: Vec<&str> = Vec::new();
    for (part, bytes) in parts.iter_mut().zip(&made) {
        #[cfg(test)]
        tests::before_write(written.len());
        if let Err(e) = publish_export_file(&part.file.path, bytes, overwrite) {
            // Nothing written and cancelled: the plain reply to a Cancel says just that.
            let cancelled = matches!(e, EngineError::Cancelled(_));
            if cancelled && written.is_empty() {
                return Err(e);
            }
            let why = if cancelled { "the export was cancelled".to_string() } else { e.to_string() };
            let before = if written.is_empty() { "nothing".to_string() } else { written.join(", ") };
            return Err(EngineError::Other(format!("{why}; written before that: {before}; the rest was not written")));
        }
        part.file.bytes = Some(bytes.len());
        written.push(&part.file.path);
    }
    Ok(warnings)
}

/// The contents of each part's file, and what they leave out.
fn make(s: &Session, parts: &mut [Part]) -> Result<(Vec<Vec<u8>>, Vec<String>)> {
    let mut state = s.model.state().as_ref().clone();
    let mut made = Vec::new();
    let mut warnings = Vec::new();
    for part in parts.iter_mut() {
        refuse_cancelled_export()?;
        let name = &part.file.name;
        state.bodies = std::mem::take(&mut part.bodies).into();
        let bodies: Vec<String> = state.bodies.iter().map(|b| b.name.clone()).collect();
        let proof = prove_for_export(s, &bodies)?;
        let stem = std::path::Path::new(&part.file.path).file_stem().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
        let root = StepAssemblyRoot::Part { component: part.file.component, contents: part.contents };
        let (bytes, notes) = solidcraft_io::step_assembly_from(&s.doc, &state, &ComponentCurves::new(), &stem, root, StepAssemblyOptions::default())
            .map_err(|e| EngineError::Other(format!("nothing was written: {name}: {e}")))?;
        warnings.extend(notes.into_iter().chain(proof).map(|note| format!("{name}: {note}")));
        made.push(bytes);
    }
    Ok((made, warnings))
}

#[cfg(test)]
#[path = "export_parts_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
