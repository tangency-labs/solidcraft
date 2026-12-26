//! Inspect a Part 21 assembly without opening any of its documents. The record
//! reader owns STEP syntax, units, placements and the bounded assembly walk.
//! Keep one definition per product version and one row per occurrence, even
//! when two branches use the same subassembly.

use std::collections::{BTreeMap, btree_map::Entry};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use solidcraft_kernel::api::record::step::{
    p21::{self, Exchange, Param},
    product::{self, Instance, ProductStructure},
};
use solidcraft_kernel::{KernelError, guard, watch};

use crate::{IoError, Result, StepFeature, design, limits, step_text, vfs};

/// Limits shared by the parent and the members of one selection. Each file
/// also has to fit the ordinary STEP reader's limits.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub bytes: usize,
    pub entities: usize,
    /// Expanded instances and document references.
    pub references: usize,
    /// Depth from the parent root through the selected member's own tree.
    pub depth: usize,
    /// Estimated retained bytes of the bodies, charged once per loaded definition.
    pub geometry_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            bytes: crate::MAX_STEP_BYTES,
            entities: p21::MAX_ENTITIES,
            references: product::MAX_VISITS,
            depth: product::MAX_ASSEMBLY_DEPTH,
            geometry_bytes: crate::MAX_STEP_BYTES,
        }
    }
}

fn spend(left: &mut usize, amount: usize, resource: &str) -> Result<()> {
    *left = left.checked_sub(amount).ok_or_else(|| IoError::Invalid(format!("STEP assembly exceeds the limit for {resource}")))?;
    Ok(())
}

struct Progress;

impl p21::Progress for Progress {
    fn cancelled(&self) -> bool {
        watch::cancelled()
    }

    fn progress(&self, stage: &'static str, done: usize, total: usize) {
        if let Some(w) = watch::current() {
            w.progress(stage, done, total);
        }
    }
}

fn checkpoint() -> Result<()> {
    if watch::cancelled() {
        return Err(IoError::Invalid("STEP import cancelled".into()));
    }
    Ok(())
}

/// Document names are untrusted metadata, never permission to read a file.
#[derive(Debug)]
pub struct Document {
    pub entity: u64,
    pub path: String,
}

#[derive(Debug)]
pub struct Assembly {
    structure: ProductStructure,
    instances: Vec<Instance>,
    depths: Vec<usize>,
    remaining: Limits,
    revisions: BTreeMap<u64, String>,
    documents: BTreeMap<u64, Document>,
    by_definition: BTreeMap<u64, Vec<u64>>,
}

impl Assembly {
    /// Products, definitions, roots, representations and per-occurrence placements.
    pub fn structure(&self) -> &ProductStructure {
        &self.structure
    }

    /// Rows in depth-first order. A row with no parent is a selectable root.
    pub fn instances(&self) -> &[Instance] {
        &self.instances
    }

    /// The selected row and its descendants. A repeated occurrence elsewhere
    /// in the tree stays outside the selection.
    pub fn branch(&self, row: usize) -> Result<Range<usize>> {
        let tail = self.instances.get(row..).filter(|s| !s.is_empty()).ok_or_else(|| IoError::Invalid(format!("no STEP assembly row {row}")))?;
        let descendants = tail.iter().skip(1).take_while(|i| i.parent.is_some_and(|parent| parent >= row)).count();
        Ok(row..row + 1 + descendants)
    }

    /// The formation's revision, distinct from the definition's own id.
    pub fn revision(&self, definition: usize) -> Option<&str> {
        self.revisions.get(&self.structure.definitions.get(definition)?.formation).map(String::as_str)
    }

    /// Direct document references of a definition, including unresolved ones.
    pub fn documents(&self, definition: usize) -> impl Iterator<Item = &Document> {
        let ids = self.structure.definitions.get(definition).and_then(|d| self.by_definition.get(&d.entity));
        ids.into_iter().flatten().filter_map(|id| self.documents.get(id))
    }
}

/// Read only the parent. No file names in its contents are resolved at this stage.
pub fn inspect(bytes: &[u8], mut budget: Limits) -> Result<Assembly> {
    checkpoint()?;
    design::check_step_importable_bytes(bytes.len())?;
    spend(&mut budget.bytes, bytes.len(), "expanded bytes")?;
    let text = step_text(bytes);
    design::check_step_importable(&text)?;
    spend(&mut budget.bytes, text.len().saturating_sub(bytes.len()), "expanded bytes")?;
    let ex = parse(&text)?;
    spend(&mut budget.entities, ex.entities.len(), "entities")?;
    let (structure, instances) = guard("STEP assembly", || {
        let structure = product::read(&ex).map_err(KernelError::Invalid)?;
        let instances = structure.instances().map_err(KernelError::Invalid)?;
        Ok((structure, instances))
    })?;
    spend(&mut budget.references, instances.len(), "references")?;
    budget.depth = budget.depth.min(product::MAX_ASSEMBLY_DEPTH);
    let depths = depths(&instances, budget.depth)?;
    let mut assembly = Assembly {
        structure,
        instances,
        depths,
        remaining: budget,
        revisions: BTreeMap::new(),
        documents: BTreeMap::new(),
        by_definition: BTreeMap::new(),
    };
    for d in &assembly.structure.definitions {
        checkpoint()?;
        assembly
            .revisions
            .entry(d.formation)
            .or_insert_with(|| ex.get(d.formation).and_then(|e| e.params().first()).and_then(Param::as_str).unwrap_or_default().to_owned());
        let Some(ids) =
            ex.get(d.entity).and_then(|e| e.record("PRODUCT_DEFINITION_WITH_ASSOCIATED_DOCUMENTS")).and_then(|p| p.get(4)).and_then(Param::as_list)
        else {
            continue;
        };
        spend(&mut assembly.remaining.references, ids.len(), "references")?;
        for id in ids.iter().filter_map(Param::as_ref_id) {
            checkpoint()?;
            assembly.by_definition.entry(d.entity).or_default().push(id);
            assembly.documents.entry(id).or_insert_with(|| {
                let path = ex.get(id).and_then(|e| e.record("DOCUMENT_FILE")).and_then(|p| p.first()).and_then(Param::as_str).unwrap_or_default();
                Document { entity: id, path: path.to_owned() }
            });
        }
    }
    checkpoint()?;
    Ok(assembly)
}

fn parse(text: &str) -> Result<Exchange> {
    let ex = guard("STEP records", || {
        p21::parse_with_max_bytes(text, Some(&Progress), limits::max_step_bytes()).map_err(|e| KernelError::Invalid(e.to_string()))
    })?;
    if let Some(id) = ex.duplicates.first() {
        return Err(IoError::Invalid(format!("duplicate STEP entity #{id}")));
    }
    Ok(ex)
}

fn depths(instances: &[Instance], limit: usize) -> Result<Vec<usize>> {
    let mut out: Vec<usize> = Vec::new();
    for instance in instances {
        checkpoint()?;
        let depth = match instance.parent {
            None => 0,
            Some(i) => out.get(i).copied().ok_or_else(|| IoError::Invalid("missing STEP parent".into()))? + 1,
        };
        if depth > limit {
            return Err(IoError::Invalid("STEP assembly exceeds the depth limit".into()));
        }
        out.push(depth);
    }
    Ok(out)
}

/// Geometry stays in the member's local coordinates. Placements and styles
/// belong to the parent structure, including for unavailable parts.
#[derive(Clone)]
pub enum Geometry {
    Pending,
    Missing,
    Unreadable(String),
    Loaded(Arc<StepFeature>),
}

/// A completed selection. Callers can keep the original inventory on failure.
pub struct Selection<'a> {
    assembly: &'a Assembly,
    rows: Range<usize>,
    members: BTreeMap<(usize, u64), Geometry>,
}

impl Selection<'_> {
    /// State of a row's document. Even if a sibling shares the definition, an
    /// occurrence outside the selected branch has no geometry in this result.
    pub fn geometry(&self, row: usize, document: u64) -> Option<Geometry> {
        let definition = self.assembly.instances.get(row)?.definition;
        if !self.rows.contains(&row) {
            return self.assembly.documents(definition).any(|d| d.entity == document).then_some(Geometry::Pending);
        }
        self.members.get(&(definition, document)).cloned()
    }

    /// Rows a consumer must leave out when exporting just this selection.
    pub fn excluded(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.assembly.instances.len()).filter(|row| !self.rows.contains(row))
    }
}

impl Assembly {
    /// Load only the direct STEP documents in a branch, relative to a folder
    /// supplied by the caller. Never follow further external links implicitly.
    /// No design is touched. A cancellation or a spent budget drops the result.
    pub fn load_branch(&self, folder: &str, row: usize) -> Result<Selection<'_>> {
        checkpoint()?;
        let rows = self.branch(row)?;
        let mut budget = self.remaining;
        // A shared definition must fit even at its deepest selected use.
        let mut selected = BTreeMap::<usize, usize>::new();
        for (instance, depth) in self.instances.iter().zip(&self.depths).skip(rows.start).take(rows.len()) {
            checkpoint()?;
            let max = selected.entry(instance.definition).or_default();
            *max = (*max).max(*depth);
        }
        let mut members = BTreeMap::new();
        for (definition, depth) in selected {
            // The definition index fixes its formation, representations and unit
            // contexts in this inventory. Never reuse a result across versions.
            let mut files: BTreeMap<String, Geometry> = BTreeMap::new();
            for doc in self.documents(definition) {
                checkpoint()?;
                let state = match member_path(folder, &doc.path) {
                    Err(e) => file_error(e),
                    Ok(path) => match files.entry(path) {
                        Entry::Occupied(entry) => entry.get().clone(),
                        Entry::Vacant(entry) => {
                            let state = load_member(entry.key(), depth, &mut budget)?;
                            entry.insert(state).clone()
                        }
                    },
                };
                members.insert((definition, doc.entity), state);
            }
        }
        checkpoint()?;
        Ok(Selection { assembly: self, rows, members })
    }
}

fn file_error(error: std::io::Error) -> Geometry {
    if error.kind() == std::io::ErrorKind::NotFound { Geometry::Missing } else { Geometry::Unreadable(error.to_string()) }
}

/// Only ordinary local names below the supplied folder. Check both kinds of
/// separator on every host and reject links before following any component.
fn member_path(folder: &str, name: &str) -> std::io::Result<String> {
    let refused = || std::io::Error::new(std::io::ErrorKind::PermissionDenied, "expected a local STEP part inside the assembly folder");
    if folder.is_empty()
        || name.len() > 4096
        || name.contains(':')
        || vfs::windows_refusal(name).is_some()
        || vfs::remote(folder).is_some()
        || !Path::new(name).extension().and_then(|s| s.to_str()).is_some_and(|s| s.eq_ignore_ascii_case("step") || s.eq_ignore_ascii_case("stp"))
    {
        return Err(refused());
    }
    let parts = name.split(['/', '\\']).filter(|p| *p != ".");
    if parts.clone().any(|part| part.is_empty() || part.starts_with('.') || part.ends_with([' ', '.']) || part.chars().any(char::is_control)) {
        return Err(refused());
    }
    let mut path = PathBuf::from(folder);
    for part in parts {
        path.push(part);
        vfs::check(path.to_str().ok_or_else(refused)?)?;
        #[cfg(not(target_arch = "wasm32"))]
        {
            let meta = std::fs::symlink_metadata(&path)?;
            if meta.is_symlink() || !(meta.is_dir() || meta.is_file()) {
                return Err(refused());
            }
        }
    }
    let path = path.to_str().ok_or_else(refused)?;
    #[cfg(not(target_arch = "wasm32"))]
    {
        let resolved = vfs::canonicalize(path)?;
        if !resolved.starts_with(vfs::canonicalize(folder)?) {
            return Err(refused());
        }
        resolved.into_os_string().into_string().map_err(|_| refused())
    }
    #[cfg(target_arch = "wasm32")]
    Ok(path.to_owned())
}

fn load_member(path: &str, depth: usize, budget: &mut Limits) -> Result<Geometry> {
    let size = match vfs::len(path) {
        Ok(size) => size,
        Err(e) => return Ok(file_error(e)),
    };
    limits::check(limits::Kind::Step, size).map_err(IoError::Invalid)?;
    if size > budget.bytes as u64 {
        return Err(IoError::Invalid("STEP assembly exceeds the limit for expanded bytes".into()));
    }
    let mut bytes = Vec::new();
    let read = vfs::with_reader(path, |file| -> Result<Option<std::io::Error>> {
        let mut block = [0; 16 * 1024];
        loop {
            checkpoint()?;
            let n = match file.read(&mut block) {
                Ok(0) => return Ok(None),
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Ok(Some(e)),
            };
            spend(&mut budget.bytes, n, "expanded bytes")?;
            design::check_step_importable_bytes(bytes.len().saturating_add(n))?;
            bytes.extend_from_slice(block.get(..n).ok_or_else(|| IoError::Invalid("invalid STEP block size".into()))?);
            if let Some(watch) = watch::current() {
                watch.progress("reading STEP member", bytes.len(), size as usize);
            }
        }
    });
    match read {
        Err(e) | Ok(Ok(Some(e))) => return Ok(file_error(e)),
        Ok(Err(e)) => return Err(e),
        Ok(Ok(None)) => {}
    }
    let text = step_text(&bytes);
    design::check_step_importable(&text)?;
    spend(&mut budget.bytes, text.len().saturating_sub(bytes.len()), "expanded bytes")?;
    // Check the shared limits before the ordinary importer starts building any
    // body. Release the temporary exchange before it allocates the geometry.
    {
        let ex = match parse(&text) {
            Ok(ex) => ex,
            Err(e) => return Ok(Geometry::Unreadable(e.to_string())),
        };
        spend(&mut budget.entities, ex.entities.len(), "entities")?;
        let instances = guard("STEP member", || product::read(&ex).and_then(|s| s.instances()).map_err(KernelError::Invalid));
        let instances = match instances {
            Ok(rows) => rows,
            Err(e) => return Ok(Geometry::Unreadable(e.to_string())),
        };
        spend(&mut budget.references, instances.len(), "references")?;
        depths(&instances, budget.depth.saturating_sub(depth))?;
    }
    checkpoint()?;
    if budget.geometry_bytes == 0 {
        return Err(IoError::Invalid("STEP assembly exceeds the limit for resident geometry".into()));
    }
    let feature = match crate::restated_import_feature(text, Vec::new(), &bytes, path, Default::default(), None) {
        Ok(feature) => feature,
        Err(e) => return Ok(Geometry::Unreadable(e.to_string())),
    };
    for body in &feature.import.bodies {
        checkpoint()?;
        let retained = guard("STEP body size", || Ok(body.body.retained_bytes()))?;
        spend(&mut budget.geometry_bytes, retained, "resident geometry")?;
    }
    Ok(Geometry::Loaded(Arc::new(feature)))
}
