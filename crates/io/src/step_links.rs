//! Inspect a Part 21 assembly without opening any of its documents. The record
//! reader owns STEP syntax, units, placements and the bounded assembly walk.
//! Keep one definition per product version and one row per occurrence, even
//! when two branches use the same subassembly.

use std::collections::{BTreeMap, BTreeSet};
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
    /// Expanded instances and document references in the parent and each member read.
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

/// Reports to the watch over this thread's work, and stops with it.
pub(crate) struct Progress;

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
pub struct Assembly<'a> {
    // Preserve the complete parent, including unsupported data and dangling
    // references. Serializing only the resolved tree would silently lose both.
    source: &'a [u8],
    limits: Limits,
    structure: ProductStructure,
    warnings: Vec<String>,
    instances: Vec<Instance>,
    depths: Vec<usize>,
    remaining: Limits,
    revisions: BTreeMap<u64, String>,
    documents: BTreeMap<u64, Document>,
    by_definition: BTreeMap<u64, Vec<u64>>,
}

impl Assembly<'_> {
    /// The unmodified parent with all document references and occurrence overrides.
    pub fn source(&self) -> &[u8] {
        self.source
    }

    /// Warnings from reading the parent. See [`StepFeature::warnings`] for each loaded part.
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// Products, definitions, roots, representations and per-occurrence placements.
    pub fn structure(&self) -> &ProductStructure {
        &self.structure
    }

    /// Rows in depth-first order. A row with no parent is a selectable root.
    pub fn instances(&self) -> &[Instance] {
        &self.instances
    }

    /// Occurrence paths in tree order, omitting the root rows. Each item
    /// gives its row for [`Self::load_branches`] and the occurrence at that row.
    pub fn paths(&self) -> impl Iterator<Item = (usize, &Instance)> {
        self.instances.iter().enumerate().filter(|(_, instance)| instance.occurrence.is_some())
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
pub fn inspect(bytes: &[u8], limits: Limits) -> Result<Assembly<'_>> {
    let mut budget = limits;
    budget.depth = budget.depth.min(product::MAX_ASSEMBLY_DEPTH);
    checkpoint()?;
    design::check_step_importable_bytes(bytes.len())?;
    spend(&mut budget.bytes, bytes.len(), "expanded bytes")?;
    let text = step_text(bytes);
    design::check_step_importable(&text)?;
    spend(&mut budget.bytes, text.len().saturating_sub(bytes.len()), "expanded bytes")?;
    let ex = parse(&text, &mut budget)?.map_err(IoError::Invalid)?;
    let structure = guard("STEP assembly", || product::read(&ex).map_err(KernelError::Invalid))?;
    let mut depths = Vec::new();
    let instances = expand(&structure, 0, &mut budget, |depth| depths.push(depth))?;
    let mut warnings = Vec::new();
    if let Some(first) = ex.duplicates.first() {
        let count = ex.duplicates.len();
        warnings.push(format!("Duplicate STEP definitions ({count}, starting with #{first}). The first definition of each id was used."));
    }
    let mut assembly = Assembly {
        source: bytes,
        limits,
        structure,
        warnings,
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
        let ids = document_references(&ex, d.entity, &mut assembly.remaining)?;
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

// Charge the whole list, including unresolved references. Only the parent
// needs a document index. A member never causes another file to be opened.
fn document_references<'a>(ex: &'a Exchange, definition: u64, budget: &mut Limits) -> Result<&'a [Param]> {
    let ids = ex
        .get(definition)
        .and_then(|e| e.record("PRODUCT_DEFINITION_WITH_ASSOCIATED_DOCUMENTS"))
        .and_then(|p| p.get(4))
        .and_then(Param::as_list)
        .unwrap_or_default();
    spend(&mut budget.references, ids.len(), "references")?;
    Ok(ids)
}

// A syntax error belongs to the individual document. Cancellation and
// exhaustion of the shared budget must instead stop the entire selection.
fn parse(text: &str, budget: &mut Limits) -> Result<std::result::Result<Exchange, String>> {
    checkpoint()?;
    let parsed = guard("STEP records", || Ok(p21::parse_counted(text, Some(&Progress), limits::max_step_bytes(), &mut budget.entities)))?;
    checkpoint()?;
    match parsed {
        Err(p21::Error::TooManyEntities { .. }) if budget.entities == 0 => {
            Err(IoError::Invalid("STEP assembly exceeds the limit for entities".into()))
        }
        Err(e) => Ok(Err(e.to_string())),
        // Part 21 keeps the first definition. The inventory and the ordinary
        // geometry import each report duplicates to their caller.
        Ok(ex) => Ok(Ok(ex)),
    }
}

fn expand(structure: &ProductStructure, base: usize, budget: &mut Limits, mut record: impl FnMut(usize)) -> Result<Vec<Instance>> {
    let total = budget.references;
    let watch = watch::current();
    Ok(guard("STEP expansion", || {
        structure
            .instances_with(|depth| {
                let done = total - budget.references;
                if let Some(w) = &watch {
                    if done.is_multiple_of(256) {
                        w.progress("expanding STEP assembly", done, total);
                    }
                    if w.cancelled() {
                        return Err("STEP import cancelled".into());
                    }
                }
                if base.saturating_add(depth) > budget.depth {
                    return Err("STEP assembly exceeds the depth limit".into());
                }
                budget.references = budget.references.checked_sub(1).ok_or("STEP assembly exceeds the limit for references")?;
                record(depth);
                Ok(())
            })
            .map_err(KernelError::Invalid)
    })?)
}

/// Geometry stays in the member's local coordinates. Placements and styles
/// belong to the parent structure, including for unavailable parts.
#[derive(Clone)]
pub enum Geometry {
    Pending,
    Missing,
    Unreadable(String),
    /// Includes the ordinary STEP reader's warnings, including duplicate ids.
    Loaded(Arc<StepFeature>),
}

/// Counts for one job, including the parent in the byte and record totals.
/// No extrapolation to physical disk traffic or process memory.
#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
pub struct Usage {
    pub member_reads: usize,
    /// File bytes read from member streams, excluding the parent.
    pub member_bytes: usize,
    pub definitions_loaded: usize,
    pub expanded_bytes: usize,
    pub entities: usize,
    pub references: usize,
    pub geometry_bytes: usize,
}

/// A completed selection. Callers can keep the original inventory on failure.
pub struct Selection<'a> {
    assembly: &'a Assembly<'a>,
    rows: Vec<bool>,
    members: BTreeMap<(usize, u64), Geometry>,
    // UTF-8 members already retain their exact bytes in the import feature.
    // Share one original across all interpretations of a legacy-encoded file.
    #[cfg(not(target_arch = "wasm32"))]
    originals: BTreeMap<u64, Arc<Vec<u8>>>,
    usage: Usage,
}

// Keep positional indices scoped to one exact Part 21 snapshot. The sidecar
// carries no member paths. Only the inspected parent can supply those.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u8,
    parent: String,
    parent_sha256: String,
    excluded_rows: Vec<usize>,
    excluded_paths: Vec<usize>,
    documents: Vec<SavedDocument>,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedDocument {
    definition: u64,
    document: u64,
    state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    sha256: Option<String>,
}

fn stale() -> IoError {
    IoError::Invalid("stale or invalid STEP selection".into())
}

fn fingerprint(bytes: &[u8]) -> Result<String> {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    for block in bytes.chunks(16 * 1024) {
        checkpoint()?;
        hash.update(block);
    }
    Ok(format!("{:x}", hash.finalize()))
}

impl Selection<'_> {
    pub fn usage(&self) -> Usage {
        self.usage
    }

    /// The selection belongs to an occurrence, even when the underlying
    /// definition or the selected document is shared by other branches.
    pub fn geometry(&self, row: usize, document: u64) -> Option<Geometry> {
        let definition = self.assembly.instances.get(row)?.definition;
        if self.rows.get(row).copied()?
            && let Some(state) = self.members.get(&(definition, document))
        {
            return Some(state.clone());
        }
        self.assembly.documents(definition).any(|d| d.entity == document).then_some(Geometry::Pending)
    }

    /// Save a filtered delivery into a new directory. Keep the parent intact:
    /// removing an occurrence from a shared definition would change its siblings.
    /// The sidecar names the exclusions, and an unavailable document stays a
    /// reference in the parent. Never reopen paths from the original delivery.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn save(&self, destination: &Path) -> Result<()> {
        use crate::safe_zip::{File, Names};
        use solidcraft_doc::FeatureKind;

        checkpoint()?;
        let io = |e: std::io::Error| IoError::Invalid(e.to_string());
        let target = destination.to_str().ok_or_else(|| IoError::Invalid("invalid STEP destination".into()))?;
        vfs::check_new(target).map_err(io)?;
        if destination.try_exists().map_err(io)? {
            return Err(IoError::Invalid("save the linked assembly to a new folder".into()));
        }
        let mut files = vec![File { path: "assembly.step".into(), bytes: self.assembly.source.to_vec() }];
        let mut names = Names::default();
        for name in ["assembly.step", "selection.json"] {
            names.insert(name, false).map_err(|e| IoError::Invalid(e.into()))?;
        }
        let mut saved = BTreeMap::<String, String>::new();
        let mut documents = Vec::new();
        let mut remaining = self.assembly.limits.bytes.saturating_sub(self.assembly.source.len());
        // One entry per definition/document, not the Cartesian product of
        // repeated placements and long document names.
        for (index, definition, id) in self.assembly.document_ids() {
            checkpoint()?;
            let (state, sha256) = match self.members.get(&(index, id)) {
                None | Some(Geometry::Pending) => ("pending", None),
                Some(Geometry::Missing) => ("missing", None),
                Some(Geometry::Unreadable(_)) => ("unreadable", None),
                Some(Geometry::Loaded(feature)) => {
                    let doc = self.assembly.documents.get(&id).ok_or_else(|| IoError::Invalid("missing STEP document".into()))?;
                    let path = relative_path(&doc.path).map_err(io)?;
                    let digest = if let Some(digest) = saved.get(&path) {
                        digest.clone()
                    } else {
                        names.insert(&path, false).map_err(|e| IoError::Invalid(e.into()))?;
                        let FeatureKind::Import { step, .. } = &feature.kind else {
                            return Err(IoError::Invalid("the STEP member has no source text".into()));
                        };
                        let bytes = self.originals.get(&id).map_or(step.as_bytes(), |raw| raw.as_slice());
                        spend(&mut remaining, bytes.len(), "exported bytes")?;
                        let digest = fingerprint(bytes)?;
                        saved.insert(path.clone(), digest.clone());
                        files.push(File { path, bytes: bytes.to_vec() });
                        digest
                    };
                    ("loaded", Some(digest))
                }
            };
            documents.push(SavedDocument { definition, document: id, state: state.into(), sha256 });
        }
        let manifest = Manifest {
            version: 1,
            parent: "assembly.step".into(),
            parent_sha256: fingerprint(self.assembly.source)?,
            excluded_rows: self.excluded().collect(),
            excluded_paths: self.excluded_paths().collect(),
            documents,
        };
        let bytes = serde_json::to_vec_pretty(&manifest).map_err(|e| IoError::Invalid(e.to_string()))?;
        if bytes.len() > self.assembly.manifest_limit() {
            return Err(IoError::Invalid("STEP selection exceeds the manifest size limit".into()));
        }
        files.push(File { path: "selection.json".into(), bytes });
        checkpoint()?;
        crate::safe_write::write_files_atomic(destination, &files, false).map_err(io)
    }

    /// Zero-based indices into [`Assembly::paths`] omitted from the selection.
    pub fn excluded_paths(&self) -> impl Iterator<Item = usize> + '_ {
        self.assembly.paths().enumerate().filter_map(|(path, (row, _))| self.rows.get(row).is_some_and(|selected| !selected).then_some(path))
    }

    /// Rows outside the selected branches, in tree order.
    pub fn excluded(&self) -> impl Iterator<Item = usize> + '_ {
        self.rows.iter().enumerate().filter_map(|(row, selected)| (!selected).then_some(row))
    }
}

/// Scoped to one parent. Formation ids identify product revisions and each
/// representation index identifies both the shape and its own unit context.
/// A placement or a style on a usage must never enter this key.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Context<'a> {
    formation: u64,
    representations: &'a [usize],
}

#[derive(Default)]
struct Plan<'a> {
    depth: usize,
    expected: Option<&'a str>,
    contexts: BTreeMap<Context<'a>, Vec<(usize, u64)>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SavedMember<'a> {
    Pending,
    Missing,
    Unreadable,
    Loaded(&'a str),
}

impl Assembly<'_> {
    // Bound the JSON before parsing it. Allow for the header, two indices per
    // row and a pretty-printed document with two u64 ids and a SHA-256 digest.
    fn manifest_limit(&self) -> usize {
        let references = self.limits.references - self.remaining.references;
        512 + 256 * references.min(product::MAX_VISITS)
    }

    // ProductStructure keeps definitions in entity id order.
    fn document_ids(&self) -> impl Iterator<Item = (usize, u64, u64)> + '_ {
        self.structure
            .definitions
            .iter()
            .enumerate()
            .flat_map(move |(index, definition)| self.documents(index).map(move |doc| (index, definition.entity, doc.entity)))
    }

    /// Restore a filtered delivery from its `selection.json` bytes. Call
    /// [`inspect`] on the supplied `assembly.step` first. The caller authorizes
    /// reads of direct STEP members below `folder`, as in [`Self::load_branches`].
    /// A legacy manifest or a change to any supplied file leaves the inventory
    /// available and returns an error. Digests compare content, not authorship.
    pub fn reopen_selection(&self, folder: &str, manifest: &[u8]) -> Result<Selection<'_>> {
        checkpoint()?;
        if manifest.len() > self.manifest_limit() {
            return Err(stale());
        }
        let saved: Manifest = serde_json::from_slice(manifest).map_err(|_| stale())?;
        if saved.version != 1 || saved.parent != "assembly.step" || saved.parent_sha256 != fingerprint(self.source)? {
            return Err(stale());
        }
        if saved.excluded_rows.len() >= self.instances.len() || !saved.excluded_rows.is_sorted_by(|a, b| a < b) {
            return Err(stale());
        }
        let mut rows = vec![true; self.instances.len()];
        for &row in &saved.excluded_rows {
            *rows.get_mut(row).ok_or_else(stale)? = false;
        }
        let paths = self.paths().enumerate().filter_map(|(path, (row, _))| (rows.get(row) == Some(&false)).then_some(path));
        if paths.ne(saved.excluded_paths) {
            return Err(stale());
        }
        self.load_selected(folder, rows, None, Some(&saved.documents))
    }

    // Match every association in the parent's order, including repeated ids.
    // A document filter applies across all selected uses of the same id.
    fn saved_members<'a>(&self, documents: &'a [SavedDocument], selected: &BTreeMap<usize, usize>) -> Result<BTreeMap<u64, SavedMember<'a>>> {
        let mut members = BTreeMap::new();
        let mut entries = documents.iter();
        for (index, definition, id) in self.document_ids() {
            checkpoint()?;
            let doc = entries.next().ok_or_else(stale)?;
            if (doc.definition, doc.document) != (definition, id) {
                return Err(stale());
            }
            let state = match (doc.state.as_str(), doc.sha256.as_deref()) {
                ("pending", None) => SavedMember::Pending,
                ("missing", None) => SavedMember::Missing,
                ("unreadable", None) => SavedMember::Unreadable,
                ("loaded", Some(hash)) if hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) => SavedMember::Loaded(hash),
                _ => return Err(stale()),
            };
            if selected.contains_key(&index) {
                if members.insert(id, state).is_some_and(|previous| previous != state) {
                    return Err(stale());
                }
            } else if state != SavedMember::Pending {
                return Err(stale());
            }
        }
        if entries.next().is_some() {
            return Err(stale());
        }
        Ok(members)
    }

    /// Load the direct STEP documents in a branch relative to a folder
    /// supplied by the caller. Never follow further external links implicitly.
    pub fn load_branch(&self, folder: &str, row: usize) -> Result<Selection<'_>> {
        self.load_branches(folder, &[row], None)
    }

    /// Union of the requested roots or branches in one job. Pass document
    /// entity ids to choose particular representations, or None for all.
    /// No design is touched. A cancellation or a spent budget drops the result.
    pub fn load_branches(&self, folder: &str, branches: &[usize], documents: Option<&[u64]>) -> Result<Selection<'_>> {
        checkpoint()?;
        if branches.is_empty() || branches.len() > product::MAX_VISITS || documents.is_some_and(|ids| ids.len() > self.limits.references) {
            return Err(IoError::Invalid("invalid STEP selection size".into()));
        }
        let mut rows = vec![false; self.instances.len()];
        for &row in branches {
            *rows.get_mut(row).ok_or_else(|| IoError::Invalid(format!("no STEP assembly row {row}")))? = true;
        }
        self.load_selected(folder, rows, documents, None)
    }

    fn load_selected(&self, folder: &str, mut rows: Vec<bool>, documents: Option<&[u64]>, saved: Option<&[SavedDocument]>) -> Result<Selection<'_>> {
        let mut budget = self.remaining;
        // Preorder guarantees that a parent has already been seen. Overlapping
        // branches cost a single pass even when every row is selected.
        let mut selected = BTreeMap::<usize, usize>::new();
        for (row, (instance, depth)) in self.instances.iter().zip(&self.depths).enumerate() {
            checkpoint()?;
            let parent = instance.parent.and_then(|i| rows.get(i)).copied().unwrap_or(false);
            if let Some(include) = rows.get_mut(row) {
                if saved.is_some() && parent && !*include {
                    // A branch always includes all its descendants.
                    return Err(stale());
                }
                *include |= parent;
                if *include {
                    let max = selected.entry(instance.definition).or_default();
                    *max = (*max).max(*depth);
                }
            }
        }
        let wanted = documents.map(|ids| ids.iter().copied().collect::<BTreeSet<_>>());
        let restored = saved.map(|docs| self.saved_members(docs, &selected)).transpose()?;
        let mut found = BTreeSet::new();
        let mut members = BTreeMap::new();
        let mut plans = BTreeMap::<String, Plan<'_>>::new();
        for (definition, depth) in selected {
            let Some(d) = self.structure.definitions.get(definition) else { continue };
            for doc in self.documents(definition) {
                checkpoint()?;
                if wanted.as_ref().is_some_and(|ids| !ids.contains(&doc.entity)) {
                    continue;
                }
                found.insert(doc.entity);
                let key = (definition, doc.entity);
                // Never probe files omitted from the saved delivery, even if a
                // different file has since appeared under the same name.
                let expected = if let Some(states) = &restored {
                    match states.get(&doc.entity).ok_or_else(stale)? {
                        SavedMember::Pending => continue,
                        SavedMember::Missing => {
                            members.insert(key, Geometry::Missing);
                            continue;
                        }
                        SavedMember::Unreadable => {
                            members.insert(key, Geometry::Unreadable("unreadable when the STEP selection was saved".into()));
                            continue;
                        }
                        SavedMember::Loaded(hash) => Some(*hash),
                    }
                } else {
                    None
                };
                match member_path(folder, &doc.path) {
                    Err(_) if expected.is_some() => return Err(stale()),
                    Err(e) => {
                        members.insert(key, file_error(e));
                    }
                    Ok(path) => {
                        let plan = plans.entry(path).or_default();
                        if plan.expected.is_some() && plan.expected != expected {
                            return Err(stale());
                        }
                        plan.expected = expected;
                        plan.depth = plan.depth.max(depth);
                        let context = Context { formation: d.formation, representations: &d.shapes };
                        plan.contexts.entry(context).or_default().push(key);
                    }
                }
            }
        }
        if wanted.is_some_and(|ids| ids != found) {
            return Err(IoError::Invalid("unknown STEP document in the selected branches".into()));
        }
        #[cfg(not(target_arch = "wasm32"))]
        let mut originals = BTreeMap::new();
        let mut usage = Usage::default();
        let total = plans.values().map(|plan| plan.contexts.len()).sum();
        for (path, plan) in plans {
            checkpoint()?;
            let source = read_member(&path, plan.depth, plan.expected, &mut budget, &mut usage)?;
            for (i, keys) in plan.contexts.into_values().enumerate() {
                checkpoint()?;
                let state = match &source {
                    Ok(source) => {
                        // Each distinct interpretation keeps its own import text.
                        if i > 0 {
                            spend(&mut budget.bytes, source.text.len(), "expanded bytes")?;
                        }
                        build_member(&path, source, &mut budget, &mut usage)?
                    }
                    Err(state) => state.clone(),
                };
                if plan.expected.is_some() && !matches!(&state, Geometry::Loaded(_)) {
                    return Err(stale());
                }
                if matches!(&state, Geometry::Loaded(_))
                    && let Some(watch) = watch::current()
                {
                    watch.progress("loaded STEP definition", usage.definitions_loaded, total);
                }
                for (definition, id) in keys {
                    #[cfg(not(target_arch = "wasm32"))]
                    if let (Geometry::Loaded(_), Ok(MemberSource { original: Some(raw), .. })) = (&state, &source) {
                        originals.entry(id).or_insert_with(|| raw.clone());
                    }
                    members.insert((definition, id), state.clone());
                }
            }
        }
        checkpoint()?;
        usage.expanded_bytes = self.limits.bytes - budget.bytes;
        usage.entities = self.limits.entities - budget.entities;
        usage.references = self.limits.references - budget.references;
        usage.geometry_bytes = self.limits.geometry_bytes - budget.geometry_bytes;
        Ok(Selection {
            assembly: self,
            rows,
            members,
            #[cfg(not(target_arch = "wasm32"))]
            originals,
            usage,
        })
    }
}

fn file_error(error: std::io::Error) -> Geometry {
    if error.kind() == std::io::ErrorKind::NotFound { Geometry::Missing } else { Geometry::Unreadable(error.to_string()) }
}

/// Only ordinary local names below the supplied folder. Check both kinds of
/// separator on every host and reject links before following any component.
fn relative_path(name: &str) -> std::io::Result<String> {
    let refused = || std::io::Error::new(std::io::ErrorKind::PermissionDenied, "expected a local STEP part inside the assembly folder");
    if name.len() > 4096
        || vfs::windows_refusal(name).is_some()
        || !Path::new(name).extension().and_then(|s| s.to_str()).is_some_and(|s| ["step", "stp", "p21"].iter().any(|ext| s.eq_ignore_ascii_case(ext)))
    {
        return Err(refused());
    }
    let parts = name.split(['/', '\\']).filter(|p| *p != ".");
    if parts.clone().any(|part| part.starts_with('.')) {
        return Err(refused());
    }
    crate::safe_zip::checked_path(&parts.collect::<Vec<_>>().join("/")).map_err(|_| refused())
}

fn member_path(folder: &str, name: &str) -> std::io::Result<String> {
    let refused = || std::io::Error::new(std::io::ErrorKind::PermissionDenied, "expected a local STEP part inside the assembly folder");
    if folder.is_empty() || vfs::remote(folder).is_some() {
        return Err(refused());
    }
    let relative = relative_path(name)?;
    let mut path = PathBuf::from(folder);
    for part in relative.split('/') {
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

struct MemberSource {
    text: String,
    original: Option<Arc<Vec<u8>>>,
}

fn read_member(
    path: &str,
    depth: usize,
    expected: Option<&str>,
    budget: &mut Limits,
    usage: &mut Usage,
) -> Result<std::result::Result<MemberSource, Geometry>> {
    let size = match vfs::len(path) {
        Ok(size) => size,
        Err(e) => return Ok(Err(file_error(e))),
    };
    limits::check(limits::Kind::Step, size).map_err(IoError::Invalid)?;
    if size > budget.bytes as u64 {
        return Err(IoError::Invalid("STEP assembly exceeds the limit for expanded bytes".into()));
    }
    let mut bytes = Vec::new();
    let read = vfs::with_reader(path, |file| -> Result<Option<std::io::Error>> {
        usage.member_reads += 1;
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
            usage.member_bytes += n;
            design::check_step_importable_bytes(bytes.len().saturating_add(n))?;
            bytes.extend_from_slice(block.get(..n).ok_or_else(|| IoError::Invalid("invalid STEP block size".into()))?);
            if let Some(watch) = watch::current() {
                watch.progress("reading STEP member", bytes.len(), size as usize);
            }
        }
    });
    match read {
        Err(e) | Ok(Ok(Some(e))) => return Ok(Err(file_error(e))),
        Ok(Err(e)) => return Err(e),
        Ok(Ok(None)) => {}
    }
    // Verify the exact buffer used to build the geometry, before decoding it.
    if let Some(hash) = expected
        && fingerprint(&bytes)? != hash
    {
        return Err(stale());
    }
    // Move UTF-8 bytes straight into the text without copying. Only decoding
    // a legacy encoding needs a separate snapshot of the file as delivered.
    let (text, original) = match String::from_utf8(bytes) {
        Ok(text) => (text, None),
        Err(e) => {
            let raw = e.into_bytes();
            let text = step_text(&raw);
            spend(&mut budget.bytes, text.len().saturating_sub(raw.len()), "expanded bytes")?;
            (text, Some(Arc::new(raw)))
        }
    };
    design::check_step_importable(&text)?;
    let ex = match parse(&text, budget)? {
        Ok(ex) => ex,
        Err(reason) => return Ok(Err(Geometry::Unreadable(reason))),
    };
    let structure = match guard("STEP member", || product::read(&ex).map_err(KernelError::Invalid)) {
        Ok(s) => s,
        Err(e) => return Ok(Err(Geometry::Unreadable(e.to_string()))),
    };
    expand(&structure, depth, budget, |_| {})?;
    for definition in &structure.definitions {
        checkpoint()?;
        document_references(&ex, definition.entity, budget)?;
    }
    Ok(Ok(MemberSource { text, original }))
}

// The temporary record index has been dropped before geometry allocation.
fn build_member(path: &str, source: &MemberSource, budget: &mut Limits, usage: &mut Usage) -> Result<Geometry> {
    if budget.geometry_bytes == 0 {
        return Err(IoError::Invalid("STEP assembly exceeds the limit for resident geometry".into()));
    }
    let bytes = source.original.as_ref().map_or(source.text.as_bytes(), |raw| raw.as_slice());
    let feature = match crate::restated_import_feature(source.text.clone(), Vec::new(), bytes, path, Default::default(), None, Default::default()) {
        Ok(feature) => feature,
        Err(e) => return Ok(Geometry::Unreadable(e.to_string())),
    };
    for body in &feature.import.bodies {
        checkpoint()?;
        let retained = guard("STEP body size", || Ok(body.body.retained_bytes()))?;
        spend(&mut budget.geometry_bytes, retained, "resident geometry")?;
    }
    usage.definitions_loaded += 1;
    Ok(Geometry::Loaded(Arc::new(feature)))
}
