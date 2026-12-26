//! Inspect a Part 21 assembly without opening any of its documents. The record
//! reader owns STEP syntax, units, placements and the bounded assembly walk.
//! Keep one definition per product version and one row per occurrence, even
//! when two branches use the same subassembly.

use std::collections::BTreeMap;
use std::ops::Range;

use solidcraft_kernel::api::record::step::{
    p21::{self, Exchange, Param},
    product::{self, Instance, ProductStructure},
};
use solidcraft_kernel::{KernelError, guard, watch};

use crate::{IoError, Result, design, limits, step_text};

/// Limits shared by the parent and the members of one selection. Each file
/// also has to fit the ordinary STEP reader's limits.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub bytes: usize,
    pub entities: usize,
    /// Expanded instances and document references.
    pub references: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self { bytes: crate::MAX_STEP_BYTES, entities: p21::MAX_ENTITIES, references: product::MAX_VISITS }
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
    let mut assembly = Assembly { structure, instances, revisions: BTreeMap::new(), documents: BTreeMap::new(), by_definition: BTreeMap::new() };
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
        spend(&mut budget.references, ids.len(), "references")?;
        for id in ids.iter().filter_map(Param::as_ref_id) {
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
