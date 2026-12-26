//! Partdown 3 is the only design source in a version 2 package. A project
//! can be read and edited without attempting to execute any geometry.
//! Reading as a native Document additionally requires complete lowering.
use std::collections::BTreeMap;
use std::io::{Cursor, Read, Seek};
use std::sync::Arc;

use super::{ContainerContents, FORM_DRAFT_ENTRY, PackageReader, PackageWriter, invalid, part_assembly, part_contract, part_history, part_model};
use crate::{DesignCompression, Result};
use serde_json::{Value, json};
use solidcraft_doc::Document;
pub use solidcraft_doc::part_source::{ContractBinding, PartSource};
use solidcraft_format::container::digest;
use solidscript_lab::{DefinitionKind, Dialect, edit, links, parse_file, split_quantity};

pub(super) const VERSION: &str = "solidcraft-container/2";
pub(super) const ROOT: &str = "document.part";
const ASSETS: &str = "assets/";
pub const MAX_ASSETS: usize = 128 << 20;
pub const MAX_ASSET: usize = 64 << 20;
pub fn is_asset(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, suffix)| matches!(suffix.to_ascii_lowercase().as_str(), "step" | "stp" | "stl" | "svg" | "dxf"))
}
const MODULES: &str = "sources/";
const MAX_SOURCE: usize = 1 << 20;
const MAX_PROJECT: usize = 4 << 20;

pub(super) struct Opened {
    pub source: Arc<PartSource>,
    pub key: Arc<[u8]>,
}

// Include every logical path as well as its exact bytes. Changing a contract
// target, revision or payload invalidates all geometry associated with the pin.
// A matching key never represents a verdict on the contract.
fn inputs(source: &PartSource) -> Result<(Vec<u8>, Arc<[u8]>)> {
    if source.modules.len().saturating_add(source.assets.len()) >= 256 {
        return Err(invalid("too many Partdown sources"));
    }
    let mut files = vec![(ROOT, source.root.as_str())];
    files.extend(source.modules.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    let mut remaining = MAX_PROJECT;
    for (name, text) in &files {
        remaining = remaining.checked_sub(text.len()).ok_or_else(|| invalid("Partdown project exceeds 4 MiB"))?;
        let file = parse_file(text).map_err(|e| invalid(format!("{name}: {e}")))?;
        if file.dialect != Dialect::Partdown3 {
            return Err(invalid(format!("{name}: expected partdown 3")));
        }
    }
    let mut available = MAX_ASSETS;
    for (name, bytes) in &source.assets {
        if !is_asset(name) || bytes.is_empty() || bytes.len() > MAX_ASSET {
            return Err(invalid(format!("invalid or oversized asset {name}")));
        }
        available = available.checked_sub(bytes.len()).ok_or_else(|| invalid("asset budget exceeded"))?;
    }
    let assets = source.assets.keys().map(String::as_str).collect::<Vec<_>>();
    links::analyze_project(&files, &assets).map_err(invalid)?;
    let mut manifest = json!({"format":VERSION, "source":ROOT});
    if let Some(pins) = part_contract::manifest(&source.contracts, &source.root)? {
        manifest["interspace"] = pins;
    }
    let header = serde_json::to_vec(&manifest).map_err(invalid)?;
    if header.len() > 4096 {
        return Err(invalid("Partdown container header exceeds 4096 bytes"));
    }
    let mut hashes: BTreeMap<_, _> = files.iter().map(|(k, v)| (*k, digest(v.as_bytes()))).collect();
    for (name, bytes) in &source.assets {
        if hashes.insert(name.as_str(), digest(bytes)).is_some() {
            return Err(invalid("source and asset paths collide"));
        }
    }
    let key = serde_json::to_vec(&(manifest, hashes)).map_err(invalid)?;
    Ok((header, key.into()))
}

fn open<R: Read + Seek>(reader: &mut PackageReader<R>) -> Result<Opened> {
    let header = part_contract::unique_json(&reader.limited_part("container.json", 4096)?)?;
    if !header.as_object().is_some_and(|o| o.keys().all(|k| matches!(k.as_str(), "format" | "source" | "interspace")))
        || header.get("format").and_then(Value::as_str) != Some(VERSION)
        || header.get("source").and_then(Value::as_str) != Some(ROOT)
    {
        return Err(invalid("expected a version 2 Partdown design"));
    }
    let root = String::from_utf8(reader.limited_part(ROOT, MAX_SOURCE)?).map_err(invalid)?;
    let mut remaining = MAX_PROJECT - root.len();
    let mut modules = BTreeMap::new();
    let mut assets = BTreeMap::new();
    let mut available = MAX_ASSETS;
    for name in reader.part_names() {
        if let Some(path) = name.strip_prefix(ASSETS) {
            if assets.len() >= 255 || !is_asset(path) {
                return Err(invalid("invalid Partdown asset"));
            }
            let bytes = reader.limited_part(&name, available.min(MAX_ASSET))?;
            available -= bytes.len();
            assets.insert(path.to_owned(), bytes);
        } else if let Some(path) = name.strip_prefix(MODULES) {
            if modules.len() >= 255 || path.is_empty() {
                return Err(invalid("invalid Partdown source list"));
            }
            let bytes = reader.limited_part(&name, remaining.min(MAX_SOURCE))?;
            remaining -= bytes.len();
            modules.insert(path.to_owned(), String::from_utf8(bytes).map_err(invalid)?);
        } else if !matches!(name.as_str(), ROOT | "container.json" | FORM_DRAFT_ENTRY)
            && !name.starts_with("cache/")
            && !(name.starts_with("blobs/") && name.ends_with(".interspace"))
        {
            return Err(invalid(format!("unrecognized authoritative entry in Partdown package: {name}")));
        }
    }
    let contracts = part_contract::read(&mut reader.0, header.get("interspace"), &root)?;
    let source = PartSource { root, modules, assets, contracts };
    let (_, key) = inputs(&source)?;
    Ok(Opened { source: Arc::new(source), key })
}

impl<R: Read + Seek> PackageReader<R> {
    fn source_snapshot(&mut self) -> Result<&Opened> {
        if self.1.is_none() {
            self.1 = Some(open(self)?);
        }
        self.1.as_ref().ok_or_else(|| invalid("missing source snapshot"))
    }

    pub(super) fn cache_input(&mut self, limit: usize) -> Result<Arc<[u8]>> {
        if !self.has_part(ROOT) {
            return Ok(self.document(limit)?);
        }
        Ok(self.source_snapshot()?.key.clone())
    }

    pub(super) fn source_document(&mut self) -> Result<Document> {
        let source = self.source_snapshot()?.source.clone();
        lower(source)
    }
}

fn is_assembly(source: &PartSource) -> Result<bool> {
    let file = parse_file(&source.root).map_err(invalid)?;
    Ok(file.definitions.first().is_some_and(|d| d.kind == DefinitionKind::Assembly))
}

fn lower(source: Arc<PartSource>) -> Result<Document> {
    let mut doc = if is_assembly(&source)? { part_assembly::document(&source) } else { part_history::document(&source) }.map_err(invalid)?;
    doc.part_source = Some(source);
    Ok(doc)
}

/// Read editable Partdown files, including assemblies that the native feature
/// evaluator cannot yet replay. No host paths are resolved.
pub fn read(bytes: &[u8]) -> Result<PartSource> {
    let mut reader = PackageReader::new(Cursor::new(bytes))?;
    let opened = open(&mut reader)?;
    Ok(Arc::unwrap_or_clone(opened.source))
}

fn write(source: &PartSource) -> Result<(PackageWriter, Arc<[u8]>)> {
    let (header, key) = inputs(source)?;
    let mut writer = PackageWriter::new();
    writer.part("container.json", &header, false)?;
    writer.part(ROOT, source.root.as_bytes(), true)?;
    for (name, text) in &source.modules {
        writer.part(&format!("{MODULES}{name}"), text.as_bytes(), true)?;
    }
    for (name, bytes) in &source.assets {
        writer.part(&format!("{ASSETS}{name}"), bytes, true)?;
    }
    for binding in &source.contracts {
        writer.blob(&binding.bytes, "interspace", true)?;
    }
    Ok((writer, key))
}

/// Save a self-contained source project. Old cache entries never follow an edit.
pub fn pack(source: &PartSource) -> Result<Vec<u8>> {
    let bytes = write(source)?.0.finish()?;
    if read(&bytes)? != *source {
        return Err(invalid("source package did not round-trip"));
    }
    Ok(bytes)
}

/// Recompute a project from its sources and verify every declared check.
/// Poses are evaluated for inspection only and never replace the saved rest pose.
pub fn check(source: &PartSource, pose: Option<&str>) -> Result<Vec<String>> {
    let (doc, model, mut reports) = evaluate(source, pose)?;
    reports.insert(0, format!("{}: {} bodies, {} features", doc.name, model.state().bodies.len(), doc.features.len()));
    Ok(reports)
}

fn evaluate(source: &PartSource, pose: Option<&str>) -> Result<(Document, solidcraft_doc::Model, Vec<String>)> {
    inputs(source)?;
    let doc = if let Some(name) = pose {
        if !is_assembly(source)? {
            return Err(invalid("only assemblies have poses"));
        }
        part_assembly::posed(source, name).map_err(invalid)?
    } else {
        lower(Arc::new(source.clone()))?
    };
    let mut model = solidcraft_doc::Model::new();
    model.evaluate(&doc);
    if let Some(error) = model.results.iter().find_map(|r| r.error.as_deref()) {
        return Err(invalid(error));
    }
    if !model.param_errors.is_empty() || model.state().bodies.is_empty() {
        return Err(invalid("Partdown model failed to evaluate"));
    }
    let reports = part_assembly::checks(source, &doc, &model).map_err(invalid)?;
    Ok((doc, model, reports))
}

/// Evaluate a supported source with the native kernel, then save the result
/// using the existing model-cache codec. No code or host file access from source.
pub fn build(source: &PartSource) -> Result<Vec<u8>> {
    let (doc, model, _) = evaluate(source, None)?;
    let saved = model.saved(&doc).ok_or_else(|| invalid("no current native model"))?;
    let bytes = super::write_design_container_with_cache(&doc, DesignCompression::Fast, None, Some(&saved))?;
    if !super::DesignContainerReader::new(Cursor::new(&bytes))?.has_model_cache() {
        return Err(invalid("model exceeds cache budget"));
    }
    Ok(bytes)
}

fn patch_parameters(doc: &Document, source: &PartSource, original: &Document) -> Result<PartSource> {
    let mut next = source.clone();
    let mut changes = 0;
    for parameter in original.params.iter().filter(|p| !p.model) {
        let current = doc.params.iter().find(|p| p.name == parameter.name && !p.model).ok_or_else(|| invalid("missing source parameter"))?;
        if current.expr == parameter.expr {
            continue;
        }
        changes += 1;
        if changes > 128 {
            return Err(invalid("too many simultaneous parameter edits"));
        }
        let (number, unit) = split_quantity(&current.expr).ok_or_else(|| invalid("edit the original Partdown expression"))?;
        if !unit.is_empty() && unit != parameter.unit {
            return Err(invalid("native edits must preserve the source unit"));
        }
        let path = format!("{}.{}", original.name, parameter.name);
        next.root = edit::set_literal(&next.root, &next.root, &path, number).map_err(invalid)?;
    }
    Ok(next)
}

/// Call inside the editor's parameter transaction. Some values drive computed
/// point lists, cross sections or topology. Recompile those before the next
/// evaluation. Refuse to replace a projection carrying any unrelated change.
pub fn refresh_parameters(doc: &mut Document) -> Result<()> {
    let Some(source) = doc.part_source.as_ref() else { return Ok(()) };
    if is_assembly(source)? {
        return Err(invalid("edit assembly parameters in their linked Partdown sources"));
    }
    let mut before = part_history::document(source).map_err(invalid)?;
    let next = patch_parameters(doc, source, &before)?;
    for p in before.params.iter_mut().filter(|p| !p.model) {
        if let Some(edit) = doc.params.iter().find(|q| q.name == p.name && !q.model) {
            p.expr.clone_from(&edit.expr);
        }
    }
    before.part_source = Some(source.clone());
    if before != *doc {
        return Err(invalid("edit the original Partdown source to preserve other changes"));
    }
    if next.root != source.root {
        inputs(&next)?;
        let fresh = lower(Arc::new(next))?;
        fresh.check_edit_limits().map_err(invalid)?;
        *doc = fresh;
    }
    Ok(())
}

// Only change numeric tokens. A second lowering must reproduce the complete
// native document, so an unsupported edit can never disappear on save.
fn revised(doc: &Document, source: &PartSource) -> Result<PartSource> {
    if is_assembly(source)? {
        let mut rebuilt = part_assembly::document(source).map_err(invalid)?;
        rebuilt.part_source = doc.part_source.clone();
        if rebuilt != *doc {
            return Err(invalid("edit this assembly through its Partdown source to preserve joints and linked inputs"));
        }
        return Ok(source.clone());
    }
    let original = part_history::document(source).map_err(invalid)?;
    let next = patch_parameters(doc, source, &original)?;
    let mut rebuilt = part_history::document(&next).map_err(invalid)?;
    for p in rebuilt.params.iter_mut().filter(|p| !p.model) {
        if let Some(current) = doc.params.iter().find(|parameter| parameter.name == p.name && !parameter.model)
            && let (Some((n, unit)), Some((m, given))) = (split_quantity(&p.expr), split_quantity(&current.expr))
            && n == m
            && (unit == given || given.is_empty() && unit == current.unit)
        {
            p.expr.clone_from(&current.expr);
        }
    }
    rebuilt.part_source = doc.part_source.clone();
    if !part_model::same_after_edit(&original, doc, &mut rebuilt) {
        return Err(invalid("cannot save this native edit losslessly in document.part. Edit the source and rebuild the package"));
    }
    Ok(next)
}

pub(super) fn prepare(doc: &Document, source: &PartSource, contents: ContainerContents<'_>) -> Result<(PackageWriter, Arc<[u8]>)> {
    let (mut writer, key) = write(&revised(doc, source)?)?;
    match contents {
        ContainerContents::Signed(_) => return Err(invalid("signed saves of Partdown packages are unsupported")),
        ContainerContents::Recovery(Some(draft)) => writer.part(FORM_DRAFT_ENTRY, draft, true)?,
        _ => {}
    }
    Ok((writer, key))
}
