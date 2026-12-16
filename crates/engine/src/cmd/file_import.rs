//! Where an imported file's bodies go (#1386). Every import (STEP, IGES, 3MF, STL, OBJ) becomes a
//! new component named after the file, placed in the active component at the file's origin, and
//! its feature belongs to that component. A STEP assembly keeps its structure as components
//! nested under it, named after the file's products; a part (or sub-assembly) the file places
//! more than once becomes one component with an occurrence per placement, its later instances
//! not built again by the Import feature (`skip`). The contents of an imported assembly are held
//! together by one rigid group (`RigidGroup`), so the import moves as one; `component.unlock`
//! releases them.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::{Hash, Hasher};

use solidcraft_doc::joints::{JointKind, RigidGroup};
use solidcraft_doc::kernel::{StepImport, StepMetadata, StepNode};
use solidcraft_doc::{Document, FeatureKind, IDENTITY, Mat};
use solidcraft_kernel::api::record::Vec3;

use crate::{EngineError, Result, Session};

/// Most components one import makes below its own (the rest of the file stays in the parent).
const MAX_COMPONENTS: usize = 5_000;
/// Deepest nesting followed (below the document's placement depth limit).
const MAX_DEPTH: usize = 32;

/// A component the import makes below its own.
struct Slot {
    name: String,
    /// The product metadata the file gives this slot's product.
    metadata: StepMetadata,
}

/// A placement of a slot in another.
struct Place {
    slot: usize,
    parent: Option<usize>,
    transform: Mat,
    /// The occurrence's own name, from the file (a STEP usage's name or id, a glTF node's name;
    /// `None`: the component's name and a number).
    name: Option<String>,
}

/// How a STEP file's tree becomes components.
#[derive(Default)]
struct Plan {
    slots: Vec<Slot>,
    places: Vec<Place>,
    /// Body index → the slot it goes to, and the transform from that slot's frame to the import
    /// component's (where the Import feature builds it).
    bodies: Vec<(usize, usize, Mat)>,
    /// Left-out record → the slot whose component owns the unbuilt body, and the transform a body
    /// built there would have, for the day its record reads.
    left_out: Vec<(usize, usize, Mat)>,
    /// True when the import came from records (so `LeftOut.item` is a record slot, not a STEP entity id).
    by_record: bool,
    /// Bodies not built: later instances.
    skip: Vec<u64>,
}

/// A placement STEP assemblies can carry over as an occurrence: finite, rigid, not mirrored.
fn rigid(m: &Mat) -> bool {
    crate::cmd::component::valid_position(m)
}

/// The occurrence names in use while one import names its placements. A file can give thousands
/// of placements one name, so a name is looked up in a map (of how many occurrences have it), and
/// each name remembers the next ` (k)` to try instead of counting up from ` (2)` again.
struct PlacementNames {
    used: HashMap<String, usize>,
    next: HashMap<String, usize>,
}

impl PlacementNames {
    fn new(occurrences: &[solidcraft_doc::Occurrence]) -> Self {
        let mut used = HashMap::new();
        for o in occurrences {
            *used.entry(o.name.clone()).or_insert(0usize) += 1;
        }
        Self { used, next: HashMap::new() }
    }

    fn in_use(&self, name: &str) -> bool {
        self.used.get(name).is_some_and(|n| *n > 0)
    }

    /// An occurrence made during the import: its name is taken too.
    fn note(&mut self, name: &str) {
        *self.used.entry(name.to_string()).or_insert(0) += 1;
    }

    /// The name an occurrence now named `own` (noted) is given when the file names it `wanted` (a
    /// KiCad footprint's reference): the file's name, cut to the 128 characters a rename allows,
    /// with ` (2)`, ` (3)`… when another occurrence has it; `own` is then free again. `None` keeps
    /// `own`: when it is the file's name already, and for an empty name or one of digits only,
    /// which a command would read as an occurrence id.
    fn take(&mut self, own: &str, wanted: &str) -> Option<String> {
        let wanted: String = wanted.trim().chars().take(128).collect();
        if wanted.is_empty() || wanted.bytes().all(|b| b.is_ascii_digit()) || wanted == own {
            return None;
        }
        let name = if self.in_use(&wanted) {
            let start = self.next.get(&wanted).copied().unwrap_or(2);
            let (k, name) = (start..).map(|k| (k, format!("{wanted} ({k})"))).find(|(_, name)| !self.in_use(name))?;
            self.next.insert(wanted, k.saturating_add(1));
            name
        } else {
            wanted
        };
        if let Some(n) = self.used.get_mut(own) {
            *n = n.saturating_sub(1);
        }
        self.note(&name);
        Some(name)
    }
}

/// What an import's file says about its structure.
pub(crate) enum Tree<'a> {
    /// Every body in the import's component, optionally already built by the reader.
    Flat(Option<solidcraft_doc::PreparedMeshImport>),
    /// A STEP file's products and placements.
    Step(&'a StepImport),
    /// A STEP file brought in flat (`file.insert_step`'s `flatten`): every solid a body of the
    /// import's component, each placement of a part a body of its own where the file places it,
    /// with no components below it and no joints.
    StepFlat(&'a StepImport),
    /// A mesh file's components (glTF nodes), bodies already in their component's frame
    /// (checked with [`mesh_plan_fits`] first).
    Mesh(&'a solidcraft_io::MeshPlan),
}

/// Add a STEP file's solids to an existing component: the exact part of an import whose other
/// bodies are meshes (a KiCad board's substrate next to its copper).
pub(crate) fn add_step_in_component(s: &mut Session, component: u64, file: &str, step: String, feature_name: &str) -> Result<u64> {
    let imp = solidcraft_kernel::step_import_shared(&step).map_err(|e| EngineError::Other(format!("import: {e}")))?;
    let kind = FeatureKind::Import {
        file: file.to_string(),
        step: step.into(),
        components: imp.tree.clone(),
        skip: Vec::new(),
        records: None,
        body_index: None,
    };
    let id = s.doc_mut().add_feature(kind, Some(feature_name))?;
    if let Some(f) = s.doc_mut().feature_mut(id) {
        f.component = component;
    }
    s.refresh();
    if let Some(e) = s.model.result(id).and_then(|r| r.error.clone()) {
        return Err(EngineError::Other(e));
    }
    let names: Vec<String> = s.model.state().bodies.iter().filter(|b| b.feature == id).map(|b| b.name.clone()).collect();
    let d = s.doc_mut();
    for name in names {
        d.body_components.insert(name, component);
    }
    s.refresh();
    Ok(id)
}

/// Can the components of `plan` be made as it says? (Otherwise its bodies are built in place.)
pub(crate) fn mesh_plan_fits(plan: &solidcraft_io::MeshPlan) -> bool {
    Plan::of_mesh(plan).is_some()
}

impl Plan {
    /// A glTF file's node plan, as it is; `None` when an occurrence can't hold it (a placement
    /// that isn't rigid, or components out of order), so the caller builds the bodies in place.
    fn of_mesh(plan: &solidcraft_io::MeshPlan) -> Option<Plan> {
        let mut made = 0usize;
        let mut places = Vec::with_capacity(plan.places.len());
        for p in &plan.places {
            // Components are made in the order of their first placement, inside one made before.
            if p.slot > made || p.slot >= plan.slots.len() || p.parent.is_some_and(|q| q >= made || q == p.slot) || !rigid(&p.transform) {
                return None;
            }
            if p.slot == made {
                made += 1;
            }
            places.push(Place { slot: p.slot, parent: p.parent, transform: p.transform, name: p.name.clone() });
        }
        if plan.bodies.iter().flatten().any(|s| *s >= made) {
            return None;
        }
        let slots = plan.slots.iter().take(made).map(|n| Slot { name: n.clone(), metadata: Default::default() }).collect();
        let bodies = plan.bodies.iter().enumerate().filter_map(|(b, slot)| slot.map(|s| (b, s, IDENTITY))).collect();
        Some(Plan { slots, places, bodies, left_out: Vec::new(), by_record: false, skip: Vec::new() })
    }

    /// `selected`: the import reads one body occurrence of the file (`body_index`), so a root it
    /// keeps is the import's own component only when the file had no other root.
    fn of(imp: &StepImport, selected: bool) -> Plan {
        let mut plan = Plan { by_record: imp.bodies.iter().any(|b| b.record_index.is_some()), ..Plan::default() };
        // One root product is the import's own component; several are components under it.
        // (A root whose solids all failed holds no component.)
        let roots: Vec<&StepNode> = imp.tree.iter().filter(|n| has_bodies(n, 0)).collect();
        let nodes: Vec<&StepNode> = match roots.as_slice() {
            [root] if !selected || imp.report.single_root => root.children.iter().collect(),
            roots => roots.to_vec(),
        };
        let mut seen: HashMap<u64, usize> = HashMap::new();
        for n in nodes {
            plan.walk(imp, n, None, &IDENTITY, &mut seen, 0);
        }
        plan.skip.sort_unstable();
        plan.skip.dedup();
        plan
    }

    /// The records below `node` that were not built belong to slot `slot`. Only an import kept as
    /// records: a STEP file's left-out item is an entity number, not a body's place.
    fn leave_out(&mut self, node: &StepNode, slot: usize, offset: Mat) {
        if self.by_record {
            let mut left = Vec::new();
            collect_left_out(node, &mut left, 0);
            self.left_out.extend(left.into_iter().map(|k| (k, slot, offset)));
        }
    }

    fn walk(&mut self, imp: &StepImport, node: &StepNode, parent: Option<usize>, parent_world: &Mat, seen: &mut HashMap<u64, usize>, depth: usize) {
        if !has_bodies(node, 0) {
            // No component is made for it: the nearest one above is told what is missing.
            if let (Some(parent), Some(inverse)) = (parent, solidcraft_doc::mat_inverse(parent_world)) {
                self.leave_out(node, parent, inverse);
            }
            return;
        }
        let world = solidcraft_doc::mat_mul(parent_world, &node.transform);
        let inverse = solidcraft_doc::mat_inverse(&world);
        // Too deep, too many, or placed in a way an occurrence can't be: the bodies stay where
        // the parent is (they are built in place, so nothing moves).
        let (Some(inverse), true, true, true) = (inverse, depth < MAX_DEPTH, self.slots.len() < MAX_COMPONENTS, subtree_rigid(node, depth)) else {
            self.flatten(node, parent, parent_world);
            return;
        };
        let key = node_key(imp, node, 0);
        if let Some(&slot) = seen.get(&key) {
            // Another placement of a part already made: an occurrence of its component, and the
            // file's copy of its bodies is not built.
            self.places.push(Place { slot, parent, transform: node.transform, name: node.occurrence.clone() });
            let mut skipped = Vec::new();
            collect_bodies(node, &mut skipped, 0);
            self.skip.extend(skipped.into_iter().map(|b| imp.bodies.get(b as usize).and_then(|x| x.record_index).map_or(b, |r| r as u64)));
            if self.by_record {
                let mut skipped_left = Vec::new();
                collect_left_out(node, &mut skipped_left, 0);
                self.skip.extend(skipped_left.into_iter().map(|l| l as u64));
            }
            return;
        }
        let slot = self.slots.len();
        self.slots.push(Slot { name: node.name.trim().to_string(), metadata: node.metadata.clone() });
        seen.insert(key, slot);
        self.places.push(Place { slot, parent, transform: node.transform, name: node.occurrence.clone() });
        for b in &node.bodies {
            self.bodies.push((*b, slot, inverse));
        }
        if self.by_record {
            for l in &node.left_out {
                self.left_out.push((l.item as usize, slot, inverse));
            }
        }
        for c in &node.children {
            self.walk(imp, c, Some(slot), &world, seen, depth + 1);
        }
    }

    /// Every body below `node` goes to `parent`.
    fn flatten(&mut self, node: &StepNode, parent: Option<usize>, parent_world: &Mat) {
        let Some(parent) = parent else { return };
        let Some(inverse) = solidcraft_doc::mat_inverse(parent_world) else { return };
        let mut all = Vec::new();
        collect_bodies(node, &mut all, 0);
        self.bodies.extend(all.into_iter().map(|b| (b as usize, parent, inverse)));
        self.leave_out(node, parent, inverse);
    }
}

fn has_bodies(node: &StepNode, depth: usize) -> bool {
    !node.bodies.is_empty() || (depth < 64 && node.children.iter().any(|c| has_bodies(c, depth + 1)))
}

fn subtree_rigid(node: &StepNode, depth: usize) -> bool {
    rigid(&node.transform) && (depth >= 64 || node.children.iter().all(|c| subtree_rigid(c, depth + 1)))
}

fn collect_bodies(node: &StepNode, out: &mut Vec<u64>, depth: usize) {
    out.extend(node.bodies.iter().map(|b| *b as u64));
    if depth < 64 {
        for c in &node.children {
            collect_bodies(c, out, depth + 1);
        }
    }
}

fn collect_left_out(node: &StepNode, out: &mut Vec<usize>, depth: usize) {
    out.extend(node.left_out.iter().map(|l| l.item as usize));
    if depth < 64 {
        for c in &node.children {
            collect_left_out(c, out, depth + 1);
        }
    }
}

/// What makes two placements the same part: the product's name, the file items its bodies come
/// from and, below it, the same parts placed the same way under the same names (the component's
/// occurrences carry those names). A placement's own name is not part of it: the same part placed
/// as `R1` and `R2` is one component.
fn node_key(imp: &StepImport, node: &StepNode, depth: usize) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    node.name.hash(&mut h);
    for b in &node.bodies {
        imp.bodies.get(*b).map(|b| b.source_item).hash(&mut h);
    }
    if depth < 64 {
        for c in &node.children {
            node_key(imp, c, depth + 1).hash(&mut h);
            c.occurrence.hash(&mut h);
            for v in c.transform.iter().flatten() {
                // Placements equal to within rounding are the same placement.
                ((v * 1e6).round() as i64).hash(&mut h);
            }
        }
    }
    h.finish()
}

/// How the bodies of a stored tree are the bodies of a read of the same file.
struct Matched {
    /// For each body the read gives, the stored index of the same body (`None`: a body the
    /// stored tree doesn't have).
    by_new: Vec<Option<usize>>,
    /// Stored bodies the read doesn't have (a solid this reader leaves out), each with the
    /// read's node it belongs to (child indices from the roots) and its STEP item: its slot,
    /// and with it its name, is kept for it.
    kept: Vec<(Vec<usize>, usize, u64)>,
}

/// The STEP item of each of `node`'s bodies, as the stored tree says (`None` for a tree saved
/// before items were kept, or one whose lists disagree).
fn stored_items(node: &StepNode) -> Option<&[u64]> {
    (!node.items.is_empty() && node.items.len() == node.bodies.len()).then_some(node.items.as_slice())
}

/// The product's solids in file order as the read has them: each one's body (`None`: left
/// out) and STEP item.
fn planned(node: &StepNode, imp: &StepImport) -> Vec<(Option<usize>, u64)> {
    let total = node.bodies.len() + node.left_out.len();
    let mut bodies = node.bodies.iter().enumerate();
    (0..total)
        .filter_map(|at| match node.left_out.iter().find(|l| l.at == at) {
            Some(l) => Some((None, l.item)),
            None => {
                let (j, b) = bodies.next()?;
                let item = node.items.get(j).copied().or_else(|| imp.bodies.get(*b).map(|b| b.source_item))?;
                Some((Some(*b), item))
            }
        })
        .collect()
}

/// Which body of `imp` each body of `stored` is (#13382, #16857). A body is the same one when it
/// is a solid of the same product (same name and place in both trees) read from the same STEP
/// item. A tree saved before items were kept says which solid each body was by its place among
/// the product's solids in file order, which is how its reader numbered them when it read every
/// one; when it read a different number of them, a body is the one with the same name, where
/// the name says. Never by a body's place among the bodies that happened to be read: one solid
/// that fails would give every later body the one before's name. `None` when the trees disagree
/// about their products (a name or a number of children), or a body index is out of range or
/// used twice: then nothing can be matched.
fn matched_bodies(stored: &[StepNode], imp: &StepImport, stored_names: &[String]) -> Option<Matched> {
    let count = imp.bodies.len();
    let mut m = Matched { by_new: vec![None; count], kept: Vec::new() };
    let mut taken = std::collections::HashSet::new();
    let mut pending: Vec<(&[StepNode], &[StepNode], Vec<usize>)> = vec![(stored, &imp.tree, Vec::new())];
    while let Some((was, is, path)) = pending.pop() {
        if was.len() != is.len() {
            return None;
        }
        for (k, (a, b)) in was.iter().zip(is).enumerate() {
            if a.name != b.name {
                return None;
            }
            let mut here = path.clone();
            here.push(k);
            for old in &a.bodies {
                if !taken.insert(*old) {
                    return None;
                }
            }
            let now = planned(b, imp);
            // Each stored body's solid, by its STEP item.
            let solids: Vec<(usize, Option<u64>)> = match stored_items(a) {
                Some(items) => a.bodies.iter().copied().zip(items.iter().copied().map(Some)).collect(),
                None if a.bodies.len() == now.len() => a.bodies.iter().copied().zip(now.iter().map(|(_, item)| Some(*item))).collect(),
                None => a.bodies.iter().map(|old| (*old, None)).collect(),
            };
            let mut used = std::collections::HashSet::new();
            let mut unnamed = Vec::new();
            for (old, item) in solids {
                match item {
                    Some(item) => match now.iter().find(|(_, i)| *i == item) {
                        Some((Some(new), _)) => {
                            let slot = m.by_new.get_mut(*new)?;
                            if slot.is_some() {
                                return None;
                            }
                            *slot = Some(old);
                            used.insert(*new);
                        }
                        // Not read now: its slot is kept for it.
                        _ => m.kept.push((here.clone(), old, item)),
                    },
                    None => unnamed.push(old),
                }
            }
            // By name, where one stored body and one body read have it.
            let name_of = |old: usize| stored_names.get(old).map(|n| n.trim()).filter(|n| !n.is_empty());
            for old in unnamed {
                let Some(name) = name_of(old) else { continue };
                let stored_with = a.bodies.iter().filter(|o| name_of(**o) == Some(name)).count();
                let mut read_with = b.bodies.iter().filter(|new| imp.bodies.get(**new).is_some_and(|x| x.name.trim() == name));
                let (Some(new), None) = (read_with.next(), read_with.next()) else { continue };
                if stored_with != 1 || used.contains(new) {
                    continue;
                }
                let slot = m.by_new.get_mut(*new)?;
                if slot.is_some() {
                    return None;
                }
                *slot = Some(old);
                used.insert(*new);
            }
            pending.push((&a.children, &b.children, here));
        }
    }
    Some(m)
}

/// Matches a stored `FeatureKind::Import::components` tree against `target`
/// (`records.component_tree()`, whose `bodies` are record indices `0..record_count`), returning
/// `old_for_record[k]` = the stored slot index in `f` that belonged to record `k` (`None` when
/// record `k` was omitted in a legacy dense-indexed file). Returns `None` if the trees cannot be
/// matched unambiguously (different product structure, out-of-range or duplicate indices, or
/// disagreeing items).
fn match_stored_to_records(stored: &[StepNode], target: &[StepNode], record_count: usize) -> Option<Vec<Option<usize>>> {
    let mut old_for_record = vec![None; record_count];
    let mut seen_records = vec![false; record_count];
    let mut taken_old = std::collections::HashSet::new();
    let mut pending: Vec<(&[StepNode], &[StepNode])> = vec![(stored, target)];
    while let Some((was, tgt)) = pending.pop() {
        if was.len() != tgt.len() {
            return None;
        }
        for (a, t) in was.iter().zip(tgt) {
            if a.name != t.name {
                return None;
            }
            let has_items = !a.items.is_empty();
            if has_items && a.items.len() != a.bodies.len() {
                return None;
            }
            // Positions already left out in `records.tree` itself (not in `t.bodies`).
            let base_left: std::collections::HashSet<usize> = t.left_out.iter().map(|l| l.at).collect();
            // Extra `left_out` entries added by `records_import`'s `renumbered` when records failed.
            let mut extra_left: HashMap<usize, u64> = HashMap::new();
            for l in &a.left_out {
                if base_left.contains(&l.at) {
                    continue;
                }
                if extra_left.insert(l.at, l.item).is_some() {
                    return None;
                }
            }
            let mut stored_iter = a.bodies.iter().copied().enumerate();
            let mut omitted_records: Vec<(usize, u64)> = Vec::new();
            let mut at = 0usize;
            for (&rec_idx, &expected_item) in t.bodies.iter().zip(&t.items) {
                while base_left.contains(&at) {
                    at = at.saturating_add(1);
                }
                if rec_idx >= record_count || seen_records[rec_idx] {
                    return None;
                }
                seen_records[rec_idx] = true;
                if let Some(left_item) = extra_left.remove(&at) {
                    if left_item != rec_idx as u64 {
                        return None;
                    }
                    omitted_records.push((rec_idx, expected_item));
                } else {
                    let (j, old) = stored_iter.next()?;
                    if has_items && a.items.get(j).copied() != Some(expected_item) {
                        return None;
                    }
                    if !taken_old.insert(old) {
                        return None;
                    }
                    old_for_record[rec_idx] = Some(old);
                }
                at = at.saturating_add(1);
            }
            if !extra_left.is_empty() {
                return None;
            }
            // Any remaining entries in `a.bodies` were appended by an earlier `#16857` realignment
            // for left-out solids (keeping their names past `imp.bodies.len()`). Match them back
            // to the omitted records by item when unambiguous.
            let remaining: Vec<(usize, usize)> = stored_iter.collect();
            if !remaining.is_empty() {
                if !has_items {
                    return None;
                }
                let mut used_rem = vec![false; remaining.len()];
                for &(rec_idx, expected_item) in &omitted_records {
                    let mut matches =
                        remaining.iter().enumerate().filter(|(ri, (j, _))| !used_rem[*ri] && a.items.get(*j).copied() == Some(expected_item));
                    let (Some((ri, &(_, old))), None) = (matches.next(), matches.next()) else {
                        continue;
                    };
                    if !taken_old.insert(old) {
                        return None;
                    }
                    used_rem[ri] = true;
                    old_for_record[rec_idx] = Some(old);
                }
                if !used_rem.iter().all(|u| *u) {
                    return None;
                }
            }
            pending.push((&a.children, &t.children));
        }
    }
    if !seen_records.iter().all(|s| *s) {
        return None;
    }
    Some(old_for_record)
}

/// Realigns a records-backed `Import` feature to canonical record indices (`0..records.bodies.len()`):
/// - no-op when `components` already matches `records.component_tree()`,
/// - reorders complete trees saved by an older reader with reversed/permuted body indices, and
/// - migrates legacy dense-indexed files saved when a record failed at insert time (or previously
///   rotated by `#16857` realignment) without guessing when trees cannot be matched unambiguously.
fn realign_records_import(f: &mut solidcraft_doc::Feature, records: &solidcraft_doc::kernel::ImportRecords, imp: &StepImport) -> bool {
    let FeatureKind::Import { components, skip, body_index, .. } = &f.kind else { return false };
    let target = records.component_tree();
    if components.is_empty() || target.is_empty() || *components == target {
        return false;
    }
    let Some(old_for_record) = match_stored_to_records(components, &target, records.bodies.len()) else {
        return false;
    };
    let old_skip: std::collections::HashSet<u64> = skip.iter().copied().collect();
    let mut new_skip: std::collections::HashSet<u64> = Plan::of(imp, body_index.is_some()).skip.into_iter().collect();
    let flat = new_skip.iter().any(|k| {
        usize::try_from(*k).ok().and_then(|k| old_for_record.get(k).copied().flatten()).is_some_and(|old| !old_skip.contains(&(old as u64)))
    });
    if flat {
        new_skip.clear();
    }
    let skip: Vec<u64> = (0..records.bodies.len())
        .filter(|&k| match old_for_record.get(k).copied().flatten() {
            Some(old) => old_skip.contains(&(old as u64)),
            None => new_skip.contains(&(k as u64)),
        })
        .map(|k| k as u64)
        .collect();
    let names = (!f.body_names.is_empty()).then(|| by_new_index(&old_for_record, &f.body_names));
    let links = (!f.link_faces.is_empty()).then(|| by_new_index(&old_for_record, &f.link_faces));
    let threads = (!f.link_threads.is_empty()).then(|| by_new_index(&old_for_record, &f.link_threads));
    let unchanged = names.as_ref().is_none_or(|n| *n == f.body_names)
        && links.as_ref().is_none_or(|l| *l == f.link_faces)
        && threads.as_ref().is_none_or(|t| *t == f.link_threads)
        && matches!(&f.kind, FeatureKind::Import { components, skip: stored, .. } if *components == target && *stored == skip);
    if unchanged {
        return false;
    }
    if let Some(names) = names {
        f.body_names = names;
    }
    if let Some(links) = links {
        f.link_faces = links;
    }
    if let Some(threads) = threads {
        f.link_threads = threads;
    }
    if let FeatureKind::Import { components, skip: stored, .. } = &mut f.kind {
        *components = target;
        *stored = skip;
    }
    true
}

/// An Import feature written against `imp`'s numbering of the file's bodies (#13382). The
/// feature keeps its body names, skipped bodies and linked face names by body index, as the
/// STEP reader that inserted the file numbered them. A later reader can number the same file's
/// bodies differently, for example when it reads a body an earlier one left out, or leaves out
/// one an earlier one read (#16857). Each name then went to the wrong body, which its name put
/// in another component: bodies opened moved and with another body's shape, and features
/// after the import worked on the wrong body. The stored tree says which body each index was,
/// so each stored value moves to the index `imp` gives that body. A body only `imp` has gets
/// the reader's name, and is skipped when a new insert would skip it. A stored body `imp`
/// doesn't have keeps its name in a slot after `imp`'s bodies, which nothing builds, so its
/// name goes to no other body and comes back with the solid when a reader reads it again.
/// Returns whether anything changed; the feature is left as it is when the trees can't be
/// matched.
pub(crate) fn realign_import(f: &mut solidcraft_doc::Feature, imp: &StepImport) -> bool {
    if let FeatureKind::Import { records: Some(records), .. } = &f.kind {
        let records = records.clone();
        return realign_records_import(f, &records, imp);
    }
    let FeatureKind::Import { components, skip, .. } = &f.kind else { return false };
    if components.is_empty() || *components == imp.tree {
        return false;
    }
    let count = imp.bodies.len();
    let Some(matched) = matched_bodies(components, imp, &f.body_names) else { return false };
    let stored_count = {
        let mut all = Vec::new();
        for n in components {
            collect_bodies(n, &mut all, 0);
        }
        all.len()
    };
    if stored_count == count && matched.kept.is_empty() && matched.by_new.iter().enumerate().all(|(k, m)| *m == Some(k)) {
        // The same numbering: only placements, names or items that don't move bodies differ.
        return false;
    }
    let old_skip: std::collections::HashSet<u64> = skip.iter().copied().collect();
    let mut new_skip: std::collections::HashSet<u64> =
        Plan::of(imp, matches!(f.kind, FeatureKind::Import { body_index: Some(_), .. })).skip.into_iter().collect();
    // A flat import (`flatten`) built the later instances a nested one skips: a body only `imp`
    // has is then built too.
    let flat = new_skip.iter().any(|k| matched.by_new.get(*k as usize).copied().flatten().is_some_and(|old| !old_skip.contains(&(old as u64))));
    if flat {
        new_skip.clear();
    }
    let skip: Vec<u64> = (0..count as u64)
        .filter(|k| match matched.by_new.get(*k as usize).copied().flatten() {
            Some(old) => old_skip.contains(&(old as u64)),
            None => new_skip.contains(k),
        })
        .collect();
    // The tree as read, with a slot after the read's bodies for each stored body it lacks.
    let mut tree = imp.tree.clone();
    let mut slots = matched.by_new.clone();
    for (path, old, item) in &matched.kept {
        let Some(n) = node_at(&mut tree, path) else { continue };
        if n.items.len() != n.bodies.len() {
            continue;
        }
        n.bodies.push(slots.len());
        n.items.push(*item);
        slots.push(Some(*old));
    }
    let names = by_new_index(&slots, &f.body_names);
    let links = (!f.link_faces.is_empty()).then(|| by_new_index(&slots, &f.link_faces));
    let threads = (!f.link_threads.is_empty()).then(|| by_new_index(&slots, &f.link_threads));
    let unchanged = names == f.body_names
        && links.as_ref().is_none_or(|l| *l == f.link_faces)
        && threads.as_ref().is_none_or(|t| *t == f.link_threads)
        && matches!(&f.kind, FeatureKind::Import { components, skip: stored, .. } if *components == tree && *stored == skip);
    if unchanged {
        return false;
    }
    f.body_names = names;
    if let Some(links) = links {
        f.link_faces = links;
    }
    if let Some(threads) = threads {
        f.link_threads = threads;
    }
    if let FeatureKind::Import { components, skip: stored, .. } = &mut f.kind {
        *components = tree;
        *stored = skip;
    }
    true
}

/// The node at `path` (child indices from the roots).
fn node_at<'a>(tree: &'a mut [StepNode], path: &[usize]) -> Option<&'a mut StepNode> {
    let (first, rest) = path.split_first()?;
    let n = tree.get_mut(*first)?;
    if rest.is_empty() { Some(n) } else { node_at(&mut n.children, rest) }
}

/// `stored`, kept by the old body indices, as a list by the new ones (empty for a new body).
fn by_new_index<T: Clone + Default>(matched: &[Option<usize>], stored: &[T]) -> Vec<T> {
    matched.iter().map(|m| m.and_then(|old| stored.get(old)).cloned().unwrap_or_default()).collect()
}

/// [`realign_import`] for every Import feature of `doc` that is not suppressed, read with the
/// reader that will build it. The reads are returned so the caller can hold them while it
/// evaluates `doc`: the evaluation then finds each file read already instead of reading it again.
pub(crate) fn realign_imports(doc: &mut solidcraft_doc::Document) -> Vec<std::sync::Arc<StepImport>> {
    let targets: Vec<usize> = doc
        .features
        .iter()
        .enumerate()
        .filter_map(|(i, f)| match &f.kind {
            // A selected import keeps the tree and slots of its own read: it is not realigned with a whole one.
            FeatureKind::Import { step, components, records, body_index: None, .. }
                if !f.suppressed && !components.is_empty() && (!step.is_empty() || records.is_some()) =>
            {
                Some(i)
            }
            _ => None,
        })
        .collect();
    if targets.is_empty() {
        return Vec::new();
    }
    #[cfg(not(target_arch = "wasm32"))]
    let cores = std::thread::available_parallelism().map(usize::from).unwrap_or(1);
    #[cfg(target_arch = "wasm32")]
    let cores = 1usize;
    if targets.len() > 1 && cores > 1 && !solidcraft_doc::progress::cancelled() {
        enum RealignPayload {
            Step(std::sync::Arc<str>),
            Records(solidcraft_doc::SharedRecords),
        }
        // Deduplicate identical STEP or records payloads so shared imports decode once across worker threads.
        let mut unique: Vec<RealignPayload> = Vec::new();
        let mut by_key: HashMap<(u8, u64, usize), Vec<usize>> = HashMap::new();
        let mut target_job: Vec<usize> = Vec::with_capacity(targets.len());
        for &idx in &targets {
            let FeatureKind::Import { step, records, .. } = &doc.features[idx].kind else { continue };
            let (key, payload) = match records {
                Some(r) => {
                    let (hash, len) = solidcraft_doc::kernel::records_digest(r).map_or((0, 0), |d| (d.hash, d.bytes));
                    ((1u8, hash, len), RealignPayload::Records(r.clone()))
                }
                None => {
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    step.hash(&mut h);
                    ((0u8, h.finish(), step.len()), RealignPayload::Step(step.clone()))
                }
            };
            let found = by_key.get(&key).and_then(|jobs| {
                jobs.iter().copied().find(|&j| match (&unique[j], &payload) {
                    (RealignPayload::Step(a), RealignPayload::Step(b)) => std::sync::Arc::ptr_eq(a, b) || a.as_ref() == b.as_ref(),
                    (RealignPayload::Records(a), RealignPayload::Records(b)) => a == b,
                    _ => false,
                })
            });
            let job = match found {
                Some(j) => j,
                None => {
                    let j = unique.len();
                    unique.push(payload);
                    by_key.entry(key).or_default().push(j);
                    j
                }
            };
            target_job.push(job);
        }
        let decoded: Vec<Option<std::sync::Arc<StepImport>>> = if unique.len() > 1 {
            let outer = cores.min(16).min(unique.len());
            let inner = (cores / outer.max(1)).clamp(1, 8);
            solidcraft_kernel::map_on_threads(&unique, outer, |payload| {
                if solidcraft_kernel::watch::cancelled() {
                    return None;
                }
                match payload {
                    RealignPayload::Step(step) => solidcraft_doc::kernel::step_import_shared_with_workers(step, inner).ok(),
                    RealignPayload::Records(r) => solidcraft_doc::kernel::records_import_shared_with_workers(r, inner).ok(),
                }
            })
            .into_iter()
            .map(Option::flatten)
            .collect()
        } else {
            unique
                .iter()
                .map(|payload| match payload {
                    RealignPayload::Step(step) => solidcraft_doc::kernel::step_import_shared(step).ok(),
                    RealignPayload::Records(r) => solidcraft_doc::kernel::records_import_shared(r).ok(),
                })
                .collect()
        };
        let mut reads = Vec::with_capacity(targets.len());
        for (&idx, job) in targets.iter().zip(target_job) {
            // A file that doesn't read fails the feature when it is evaluated, which reports it.
            let Some(imp) = decoded.get(job).and_then(Option::as_ref).cloned() else { continue };
            let f = &mut doc.features[idx];
            if realign_import(f, &imp) {
                log::info!("{}: the stored body names follow this version's numbering of the file's bodies", f.name);
            }
            reads.push(imp);
        }
        return reads;
    }
    let mut reads = Vec::with_capacity(targets.len());
    for idx in targets {
        let f = &mut doc.features[idx];
        let FeatureKind::Import { step, records, .. } = &f.kind else { continue };
        // A file that doesn't read fails the feature when it is evaluated, which reports it.
        let Ok(imp) = (match records {
            Some(r) => solidcraft_doc::kernel::records_import_shared(r),
            None => solidcraft_doc::kernel::step_import_shared(step),
        }) else {
            continue;
        };
        if realign_import(f, &imp) {
            log::info!("{}: the stored body names follow this version's numbering of the file's bodies", f.name);
        }
        reads.push(imp);
    }
    reads
}

/// The import's component, as the command reports it. The reply types in `schema/insert_mesh.rs`
/// and `schema/insert_step.rs` are what the commands answer with these fields.
pub(crate) struct Placed {
    pub component: u64,
    pub occurrence: Option<u64>,
    pub name: String,
    /// Components made below it (an assembly's parts and sub-assemblies).
    pub components: usize,
    /// The rigid group holding its contents together, with how many occurrences it holds.
    pub rigid_group: Option<(u64, usize)>,
}

/// The component an import makes: named `name`, in the active component at its origin.
fn new_component(s: &mut Session, name: &str) -> Result<(u64, Option<u64>)> {
    let parent = s.active_component;
    let id = s.doc_mut().add_component(Some(name), parent)?;
    Ok((id, s.doc.occurrence_of(id).map(|o| o.id)))
}

/// The name of an imported file's component: `name` if given, else the file's name without its
/// extension (`bracket.step` → "bracket").
pub(crate) fn component_name(path: &str, name: Option<&str>) -> String {
    if let Some(n) = name.map(str::trim).filter(|n| !n.is_empty()) {
        return n.chars().take(128).collect();
    }
    file_stem_name(std::path::Path::new(path)).map(|s| s.chars().take(128).collect()).unwrap_or_else(|| "Import".into())
}

/// The name a component made from the file at `path` takes: the file's name without its
/// extension (`B.sc` → "B"), or `None` when that is empty. A component inserted from or
/// extracted to a design file is named after the file, not the name stored inside it: a copy
/// of `A.sc` saved as `B.sc` comes in as "B".
pub(crate) fn file_stem_name(path: &std::path::Path) -> Option<String> {
    path.file_stem().map(|s| s.to_string_lossy().trim().to_string()).filter(|s| !s.is_empty())
}

/// Add an import feature `kind` (named `feature_name`, with the file's `body_names`) inside a
/// new component named `name`, and for a STEP assembly (`imp`) the components of its tree.
/// By body, `hidden` says which start hidden, `layers` which folder of the Bodies folder each
/// goes into (the file's layer) and `materials` the physical material the file states for it
/// ([`assign_materials`]). Evaluates the design. Returns the feature and the component.
#[allow(clippy::too_many_arguments)]
pub(crate) fn add_in_component(
    s: &mut Session,
    kind: FeatureKind,
    feature_name: &str,
    body_names: Vec<String>,
    hidden: &[bool],
    layers: &[Option<String>],
    materials: &[Option<solidcraft_kernel::FileMaterial>],
    name: &str,
    tree: Tree<'_>,
    seed_metadata: bool,
) -> Result<(u64, Placed)> {
    let (top, top_occ) = new_component(s, name)?;
    // A single root product is the import's own component; seed it with the root's metadata.
    if seed_metadata
        && let Tree::Step(imp) = &tree
        && let [root] = imp.tree.as_slice()
    {
        seed_component_metadata(s.doc_mut(), top, &root.metadata);
    }
    add_into_component(s, top, top_occ, kind, feature_name, body_names, hidden, layers, materials, tree, seed_metadata)
}

/// [`add_in_component`] into the component `top` that already exists (placed by `top_occ`), empty
/// of the file's contents: a linked board read again fills the component it had.
#[allow(clippy::too_many_arguments)]
pub(crate) fn add_into_component(
    s: &mut Session,
    top: u64,
    top_occ: Option<u64>,
    mut kind: FeatureKind,
    feature_name: &str,
    body_names: Vec<String>,
    hidden: &[bool],
    layers: &[Option<String>],
    materials: &[Option<solidcraft_kernel::FileMaterial>],
    tree: Tree<'_>,
    seed_metadata: bool,
) -> Result<(u64, Placed)> {
    let (plan, imp, prepared) = match tree {
        Tree::Flat(prepared) => (Plan::default(), None, prepared),
        Tree::Step(imp) => (Plan::of(imp, matches!(kind, FeatureKind::Import { body_index: Some(_), .. })), Some(imp), None),
        // The Import feature builds every body where the file places it, in the import's frame:
        // with nothing to move and nothing skipped, that is the flat import.
        Tree::StepFlat(imp) => (Plan::default(), Some(imp), None),
        Tree::Mesh(m) => (Plan::of_mesh(m).ok_or_else(|| EngineError::Other("import: the file's node tree can't be placed".into()))?, None, None),
    };
    // The components, each made at its first placement; the others are further occurrences.
    let mut comps: Vec<u64> = Vec::with_capacity(plan.slots.len());
    // The occurrences made: what the import's rigid group holds.
    let mut made: Vec<u64> = Vec::with_capacity(plan.places.len());
    let mut names = PlacementNames::new(&s.doc.occurrences);
    let mut batch = solidcraft_doc::OccurrenceBatch::new(&s.doc);
    for place in &plan.places {
        let parent_comp = place.parent.and_then(|p| comps.get(p).copied()).unwrap_or(top);
        let occ = if let Some(&comp) = comps.get(place.slot) {
            batch.add(s.doc_mut(), comp, parent_comp, place.transform)?
        } else {
            let slot = plan.slots.get(place.slot).ok_or_else(|| EngineError::Other("import: component plan".into()))?;
            // A translator's made-up name gives way to the component holding this one (#30206).
            let holder = solidcraft_io::translator_name(&slot.name)
                .then(|| s.doc.components.iter().find(|c| c.id == parent_comp).map(|c| c.name.clone()))
                .flatten();
            let label = holder.as_deref().or(Some(slot.name.as_str()).filter(|n| !n.is_empty()));
            let comp = s.doc_mut().add_component(label, parent_comp)?;
            if seed_metadata {
                seed_component_metadata(s.doc_mut(), comp, &slot.metadata);
            }
            comps.push(comp);
            let occ = s.doc.occurrence_of(comp).map(|o| o.id).ok_or_else(|| EngineError::Other("import: occurrence".into()))?;
            if let Some(o) = s.doc_mut().occurrences.iter_mut().find(|o| o.id == occ) {
                o.transform = place.transform;
            }
            occ
        };
        batch.sync(&s.doc);
        // The occurrence was just made, so it is at the end of the list.
        if let Some(o) = s.doc_mut().occurrences.iter_mut().rev().find(|o| o.id == occ) {
            names.note(&o.name);
            if let Some(name) = place.name.as_deref().and_then(|wanted| names.take(&o.name, wanted)) {
                batch.rename(&o.name, &name);
                o.name = name;
            }
        }
        made.push(occ);
    }
    if let FeatureKind::Import { skip, .. } = &mut kind {
        // Bodies the reader already leaves out (a FreeCAD body's hidden intermediate shapes),
        // and later instances of a part placed more than once.
        skip.extend_from_slice(&plan.skip);
        skip.sort_unstable();
        skip.dedup();
    }
    // Give left-out records unique free names and record their owning components before
    // `s.refresh()` so they never steal an existing body's name or stale the evaluated model.
    let mut body_names = body_names;
    if !plan.left_out.is_empty() {
        let left: std::collections::HashSet<usize> = plan.left_out.iter().map(|(k, ..)| *k).collect();
        let mut taken: std::collections::HashSet<String> =
            s.model.state().bodies.iter().map(|b| b.name.clone()).chain(s.doc.body_components.keys().cloned()).collect();
        taken.extend(body_names.iter().enumerate().filter(|(k, _)| !left.contains(k)).map(|(_, n)| n.trim().to_string()));
        for (k, ..) in &plan.left_out {
            let Some(name) = body_names.get_mut(*k).filter(|n| !n.trim().is_empty()) else { continue };
            let base = name.trim().to_string();
            let free = if taken.contains(&base) { (2..).map(|i| format!("{base} ({i})")).find(|n| !taken.contains(n)) } else { Some(base) };
            if let Some(free) = free {
                taken.insert(free.clone());
                *name = free;
            }
        }
    }
    let left_owners: Vec<(String, usize, Mat)> = plan
        .left_out
        .iter()
        .filter_map(|(k, slot, offset)| Some((body_names.get(*k)?.trim().to_string(), *slot, *offset)))
        .filter(|(n, ..)| !n.is_empty())
        .collect();
    // The bodies' names, as the feature will give them (checked once it is built).
    let names = match (&kind, imp) {
        (FeatureKind::Import { skip, .. }, Some(imp)) => solidcraft_doc::import_body_names(&s.model.state(), &body_names, imp, skip),
        // Mesh bodies keep their names unless taken (then they are put right once built).
        (FeatureKind::MeshImport { .. }, _) => body_names.iter().cloned().map(Some).collect(),
        _ => Vec::new(),
    };
    let names_to_hide = |names: &[Option<String>]| -> Vec<String> {
        names.iter().enumerate().filter(|(k, _)| hidden.get(*k).copied().unwrap_or(false)).filter_map(|(_, name)| name.clone()).collect()
    };
    let mut hidden_names = names_to_hide(&names);
    let mut built_names = names.clone();
    let id = s.doc_mut().add_feature(kind, Some(feature_name))?;
    if let Some(f) = s.doc_mut().feature_mut(id) {
        f.component = top;
        f.body_names = body_names;
        f.made_component = Some(top);
    }
    let moves: Vec<(usize, u64, Mat)> = plan.bodies.iter().filter_map(|(b, slot, offset)| comps.get(*slot).map(|c| (*b, *c, *offset))).collect();
    // A mesh body's forecast name may be an earlier body's (the same file inserted again): what
    // that body has is put back if this one is built under another name.
    let earlier: Vec<(String, Option<u64>, Option<Mat>)> =
        names.iter().flatten().map(|n| (n.clone(), s.doc.body_components.get(n).copied(), s.doc.body_offsets.get(n).copied())).collect();
    put_bodies(s, &names, &moves);
    for (name, slot, offset) in left_owners {
        if let Some(&comp) = comps.get(slot) {
            let d = s.doc_mut();
            if !solidcraft_doc::is_identity(&offset) {
                d.body_offsets.insert(name.clone(), offset);
            }
            d.body_components.insert(name, comp);
        }
    }
    let rigid_group = if plan.places.is_empty() { None } else { Some(add_rigid_group(s, top, made)?) };
    s.active_sketch = None;
    if let Some(prepared) = prepared {
        s.model.prime_mesh_import(id, prepared);
    }
    s.sketching_view = None;
    s.refresh();
    if let Some(e) = s.model.result(id).and_then(|r| r.error.clone()) {
        return Err(EngineError::Other(e));
    }
    // The names as built (they differ from the forecast only when the timeline was not up to
    // date): the bodies go by those.
    if !moves.is_empty() {
        let built: Vec<String> = s.model.state().bodies.iter().filter(|b| b.feature == id).map(|b| b.name.clone()).collect();
        let forecast: Vec<String> = names.iter().flatten().cloned().collect();
        if built != forecast {
            let mut it = built.into_iter();
            let actual: Vec<Option<String>> = names.iter().map(|n| n.as_ref().and_then(|_| it.next())).collect();
            let d = s.doc_mut();
            for (n, component, offset) in earlier {
                match component {
                    Some(c) => d.body_components.insert(n.clone(), c),
                    None => d.body_components.remove(&n),
                };
                match offset {
                    Some(m) => d.body_offsets.insert(n, m),
                    None => d.body_offsets.remove(&n),
                };
            }
            put_bodies(s, &actual, &moves);
            s.refresh();
            hidden_names = names_to_hide(&actual);
            built_names = actual;
        }
    }
    // The file's invisible bodies start hidden; they are still in the model, so Show brings
    // them back like any other body.
    hidden_names.retain(|name| s.model.state().bodies.iter().any(|b| &b.name == name));
    if !hidden_names.is_empty() {
        for name in hidden_names {
            if !s.visibility.hidden_bodies.contains(&name) {
                s.visibility.hidden_bodies.push(name);
            }
        }
        s.refresh_display();
    }
    let layered: Vec<(&str, &str)> = built_names.iter().zip(layers).filter_map(|(name, layer)| Some((name.as_deref()?, layer.as_deref()?))).collect();
    put_in_folders(s, id, &layered)?;
    let stated: Vec<(&str, &solidcraft_kernel::FileMaterial)> =
        built_names.iter().zip(materials).filter_map(|(name, m)| Some((name.as_deref()?, m.as_ref()?))).collect();
    assign_materials(s, id, &stated);
    let name = s.doc.components.iter().find(|c| c.id == top).map(|c| c.name.clone()).unwrap_or_default();
    Ok((id, Placed { component: top, occurrence: top_occ, name, components: comps.len(), rigid_group }))
}

/// Give each of the feature's bodies named in `stated` the physical material its file states
/// (#25169), as [`file_material`] finds or makes it in the design. A body whose material is the
/// default, or for which none can be found or made, is left with the default. Each material is
/// noted as the file's (`file_materials`), so that the body's file colour shows over its look
/// until another material is assigned; a body of the feature the file gives none has no such note.
fn assign_materials(s: &mut Session, feature: u64, stated: &[(&str, &solidcraft_kernel::FileMaterial)]) {
    let built: Vec<String> = s.model.state().bodies.iter().filter(|b| b.feature == feature).map(|b| b.name.clone()).collect();
    for name in &built {
        if s.doc.file_materials.contains_key(name) {
            s.doc_mut().file_materials.remove(name);
        }
    }
    for (name, m) in stated {
        if !built.iter().any(|b| b == name) {
            continue;
        }
        if let Some(material) = file_material(s.doc_mut(), m).filter(|m| m != solidcraft_doc::DEFAULT_MATERIAL) {
            s.doc_mut().materials.insert((*name).to_string(), material.clone());
            s.doc_mut().file_materials.insert((*name).to_string(), material);
        }
    }
}

/// The design's material for one a STEP file states, by name and density (g/cm³):
/// - with a name and a density: the built-in material of that name when its density is the
///   file's, else this design's material of that name, or a copy named `<name> (imported N)` for
///   that very name, with the file's density; else a new design material with the file's name
///   and density, named `<name> (imported N)` (the first N free) when the name is taken by a
///   material of another density;
/// - with a name alone: the built-in or design material of that name, if there is one;
/// - with a density alone, or a density no material may have: none (nothing names it).
///
/// Names are compared without regard to ASCII case; a name is cut to 128 characters, and trimmed
/// again after the cut, as the design trims a name it looks up ([`solidcraft_doc::Document::user_material`]).
fn file_material(doc: &mut solidcraft_doc::Document, m: &solidcraft_kernel::FileMaterial) -> Option<String> {
    let cut: String = m.name.as_deref()?.trim().chars().take(128).collect();
    let name = cut.trim_end().to_string();
    if name.is_empty() {
        return None;
    }
    let Some(density) = m.density else { return doc.material_name(&name) };
    if !solidcraft_doc::valid_density(density) {
        return None;
    }
    // A copy keeps the whole name, so a copy made for one name is never taken for another that
    // begins the same way.
    let copy = |n: &str| {
        n.get(..name.len())
            .filter(|head| head.eq_ignore_ascii_case(&name))
            .and_then(|_| n.get(name.len()..))
            .and_then(|rest| rest.strip_prefix(" (imported "))
            .and_then(|rest| rest.strip_suffix(')'))
            .is_some_and(|k| !k.is_empty() && k.bytes().all(|b| b.is_ascii_digit()))
    };
    if solidcraft_doc::material_density(&name) == Some(density) {
        return doc.material_name(&name);
    }
    if let Some(same) = doc.user_materials.iter().find(|u| (u.name.eq_ignore_ascii_case(&name) || copy(&u.name)) && u.density == density) {
        return Some(same.name.clone());
    }
    if doc.user_materials.len() >= solidcraft_doc::MAX_USER_MATERIALS {
        return None;
    }
    let new = if doc.material_name(&name).is_none() {
        name
    } else {
        (1..=solidcraft_doc::MAX_USER_MATERIALS + 1).map(|k| format!("{name} (imported {k})")).find(|n| doc.material_name(n).is_none())?
    };
    doc.user_materials.push(solidcraft_doc::UserMaterial { name: new.clone(), density, appearance: None, physical_card: None });
    Some(new)
}

/// Seed a component with the product metadata the STEP file gave it: SolidCraft's known keys in
/// `metadata`, and the free properties in `properties` and under `metadata["step.properties"]`.
fn seed_component_metadata(doc: &mut Document, component: u64, meta: &StepMetadata) {
    let Some(c) = doc.components.iter_mut().find(|c| c.id == component) else { return };
    let mut map = serde_json::Map::new();
    for (key, value) in [
        ("part_number", &meta.part_number),
        ("description", &meta.description),
        ("revision", &meta.revision),
        ("material", &meta.material),
        ("finish", &meta.finish),
    ] {
        if !value.is_empty() {
            map.insert(key.to_string(), serde_json::Value::String(value.clone()));
        }
    }
    let mut metadata = solidcraft_doc::Metadata(map);
    if !meta.properties.is_empty() {
        let props: serde_json::Map<String, serde_json::Value> =
            meta.properties.iter().map(|(k, v)| (k.clone(), serde_json::Value::String(v.clone()))).collect();
        // The mirror is a namespaced object, so it is limited to 64 KiB; a larger one is left out
        // and the free properties stay on the component.
        let _ = metadata.set(solidcraft_doc::metadata::Owner::Component, "step.properties", serde_json::Value::Object(props));
        c.properties = meta.properties.clone();
    }
    c.metadata = metadata;
}

/// Put each of the feature's bodies named in `layered` into the group its layer names in its
/// component's Bodies folder, so a file's layers come in as folders; `/` in a layer's name nests
/// groups (`Frame/Rails`), as a nested folder is exported. A group of that name already there,
/// under the same parent, is used; others are made.
fn put_in_folders(s: &mut Session, feature: u64, layered: &[(&str, &str)]) -> Result<()> {
    if layered.is_empty() {
        return Ok(());
    }
    let state = s.model.state();
    let placed: Vec<(&str, u64, &str)> = layered
        .iter()
        .filter_map(|(name, layer)| {
            let body = state.bodies.iter().find(|b| b.feature == feature && b.name == *name)?;
            Some((*name, s.doc.model_body_component(body), *layer))
        })
        .collect();
    for (name, component, layer) in placed {
        let mut parent = None;
        for part in layer.split('/').map(str::trim).filter(|p| !p.is_empty()).take(solidcraft_doc::MAX_GROUP_NESTING) {
            let part: String = part.chars().take(128).collect();
            let found = s
                .doc
                .browser_groups
                .iter()
                .find(|g| g.component == component && g.folder == "bodies" && g.parent == parent && g.name == part)
                .map(|g| g.id);
            let id = match found {
                Some(id) => id,
                None => {
                    let d = s.doc_mut();
                    let id = d.new_object_id()?;
                    d.browser_groups.push(solidcraft_doc::BrowserGroup {
                        id,
                        name: part,
                        component,
                        folder: "bodies".into(),
                        parent,
                        items: Vec::new(),
                    });
                    id
                }
            };
            parent = Some(id);
        }
        if let Some(g) = parent.and_then(|id| s.doc_mut().browser_groups.iter_mut().find(|g| g.id == id))
            && !g.has_item(name)
        {
            g.items.push(solidcraft_doc::BrowserEntry::item(name));
        }
    }
    Ok(())
}

/// Move an import to the origin of the component it was inserted into (#12543): the box around
/// its bodies, where they are placed, comes to sit centred on X and Y with its lowest point on
/// Z = 0. The import's occurrence moves; the file's coordinates in the feature are kept, so the
/// move is its placement and Move Occurrence takes it on from there. Returns the shift, in that
/// component's frame; `None` when the import has no bodies to place.
pub(crate) fn move_to_origin(s: &mut Session, placed: &Placed) -> Result<Option<Vec3>> {
    let occ = placed.occurrence.ok_or_else(|| EngineError::Other("the import has no placement to move".into()))?;
    // A component activated without a path is shown at its first placement, as elsewhere.
    let active = s.active_occurrence_path.clone().unwrap_or_else(|| s.doc.first_path(s.active_component));
    // The frame the import was placed in: the origin it goes to.
    let parent = s.doc.path_transform(s.active_component, &active).unwrap_or(IDENTITY);
    let to_parent =
        solidcraft_doc::mat_inverse(&parent).ok_or_else(|| EngineError::Other("the active component's placement can't be inverted".into()))?;
    // This placement of the import only: the bodies whose path runs through its occurrence
    // where it sits in the active component.
    let ours: Vec<String> = s
        .doc
        .body_frames(&s.model.state())
        .into_iter()
        .filter(|(_, _, path, _)| path.starts_with(&active) && path.get(active.len()) == Some(&occ))
        .map(|(name, ..)| name)
        .collect();
    let world = s.world_state()?;
    let mut bounds = solidcraft_geom::Aabb3::EMPTY;
    for body in world.bodies.iter().filter(|b| ours.contains(&b.name)) {
        // Each body's own box in the active component's frame: a turned component's frame would
        // only take a larger box around the world box's corners, leaving the mesh off Z = 0.
        let b = if solidcraft_doc::is_identity(&to_parent) {
            body.body.exact_bounds()?
        } else {
            solidcraft_doc::kernel::place_matrix(&body.body, to_parent)?.exact_bounds()?
        };
        if b.is_empty() {
            continue;
        }
        bounds = bounds.union(&b);
    }
    if bounds.is_empty() {
        return Ok(None);
    }
    let shift = Vec3::new(-(bounds.min.x + bounds.max.x) / 2.0, -(bounds.min.y + bounds.max.y) / 2.0, -bounds.min.z);
    if ![shift.x, shift.y, shift.z].iter().all(|v| v.is_finite()) {
        return Err(EngineError::Other("the import's bounds can't be placed at the origin".into()));
    }
    let mut by = IDENTITY;
    by[3] = [shift.x, shift.y, shift.z, 1.0];
    if let Some(o) = s.doc_mut().occurrences.iter_mut().find(|o| o.id == occ) {
        let moved = solidcraft_doc::mat_mul(&by, &o.transform);
        if !solidcraft_doc::is_placement(&moved) {
            return Err(EngineError::Other("moving the import to the origin takes it out of a placement within 1e9 mm".into()));
        }
        o.transform = moved;
    }
    s.refresh();
    Ok(Some(shift))
}

/// Add a design rebuilt from a file's feature history (a FreeCAD file's sketches and the
/// features that use them) inside a new component named `name`. Each sketch dimension gets a
/// parameter of its own, and a body named like one the design already has is numbered.
/// Evaluates the design. Returns the features made and the component.
pub(crate) fn add_design(s: &mut Session, design: &solidcraft_io::NativeDesign, name: &str) -> Result<(Vec<u64>, Placed)> {
    let (top, top_occ) = new_component(s, name)?;
    let made = add_design_in(s, design, top)?;
    let name = s.doc.components.iter().find(|c| c.id == top).map(|c| c.name.clone()).unwrap_or_default();
    Ok((made, Placed { component: top, occurrence: top_occ, name, components: 0, rigid_group: None }))
}

/// Add a design rebuilt from a file (as [`add_design`] does) inside component `top`, which
/// already exists. Evaluates the design. Returns the features made.
pub(crate) fn add_design_in(s: &mut Session, design: &solidcraft_io::NativeDesign, top: u64) -> Result<Vec<u64>> {
    let source = &design.doc;
    let mut sketches: BTreeMap<u64, u64> = BTreeMap::new();
    let mut names: BTreeMap<String, String> = BTreeMap::new();
    let mut bodies: BTreeMap<String, String> = BTreeMap::new();
    let mut used: BTreeSet<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    let mut made = Vec::new();
    for f in &source.features {
        let mut kind = f.kind.clone();
        kind.remap_refs(&sketches, &names);
        kind.remap_bodies(&bodies);
        if let FeatureKind::Sketch { sketch, .. } = &mut kind {
            for c in &mut sketch.constraints {
                if let Some(pn) = c.param.clone() {
                    let (e, u) = source
                        .param(&pn)
                        .map(|x| (x.expr.clone(), x.unit.clone()))
                        .ok_or_else(|| EngineError::Other(format!("import: no parameter {pn}")))?;
                    c.param = Some(s.doc_mut().new_model_param(&e, &u)?);
                }
            }
        }
        let body_names: Vec<String> = f
            .body_names
            .iter()
            .map(|b| {
                let n = if used.contains(b) { solidcraft_doc::copy_name(b, |n| used.contains(n)) } else { b.clone() };
                used.insert(n.clone());
                bodies.insert(b.clone(), n.clone());
                n
            })
            .collect();
        // A fillet's or chamfer's edges are pinned by name, as the commands pin them, so they
        // are found again after an upstream edit moves them.
        let (edge_refs, edge_names) = match &kind {
            FeatureKind::Fillet { edges, body, .. } | FeatureKind::Chamfer { edges, body, .. } => {
                s.refresh();
                let st = s.model.state();
                (
                    solidcraft_doc::edge_refs(&st, body, &solidcraft_doc::plain(edges)),
                    solidcraft_doc::edge_names_for(&st, body, &solidcraft_doc::plain(edges)),
                )
            }
            _ => (Vec::new(), Vec::new()),
        };
        // A sketch or plane named like one the design has is numbered, as a paste numbers it.
        // The features after it reach it by id or through `names`, so they follow the new name.
        // The copies of a file are numbered in the whole design, each in its own component.
        let feature_name = if s.doc.name_clash_anywhere(&kind, &f.name) {
            solidcraft_doc::copy_name(&f.name, |n| s.doc.name_clash_anywhere(&kind, n))
        } else {
            f.name.clone()
        };
        let id = s.doc_mut().add_feature(kind, Some(&feature_name))?;
        if let Some(nf) = s.doc_mut().feature_mut(id) {
            nf.component = top;
            nf.body_names = body_names;
            nf.suppressed = f.suppressed;
            nf.edge_refs = edge_refs;
            nf.edge_names = edge_names;
        }
        let new_name = s.doc.feature(id).map(|x| x.name.clone()).unwrap_or_default();
        sketches.insert(f.id, id);
        names.insert(f.name.clone(), new_name);
        made.push(id);
    }
    s.active_sketch = None;
    s.sketching_view = None;
    s.refresh();
    if let Some(e) = made.iter().find_map(|id| s.model.result(*id).and_then(|r| r.error.clone())) {
        return Err(EngineError::Other(e));
    }
    Ok(made)
}

/// Record that body `names[b]` lives in component `c`, placed by `offset`.
fn put_bodies(s: &mut Session, names: &[Option<String>], moves: &[(usize, u64, Mat)]) {
    if moves.is_empty() {
        return;
    }
    let d = s.doc_mut();
    for (b, comp, offset) in moves {
        let Some(Some(name)) = names.get(*b) else { continue };
        d.body_components.insert(name.clone(), *comp);
        if !solidcraft_doc::is_identity(offset) {
            d.body_offsets.insert(name.clone(), *offset);
        }
    }
}

/// One rigid group holding the contents of `component` (an imported assembly's parts) where
/// they are. Returns its id and how many occurrences it holds.
fn add_rigid_group(s: &mut Session, component: u64, members: Vec<u64>) -> Result<(u64, usize)> {
    let id = s.doc_mut().allocate_id()?;
    let name = s.doc.components.iter().find(|c| c.id == component).map(|c| c.name.clone()).unwrap_or_default();
    let group = RigidGroup { id, name, component, members };
    let members = s.doc.rigid_group_members(&group).len();
    s.doc_mut().assembly.rigid_groups.push(group);
    Ok((id, members))
}

impl Session {
    /// The component whose contents hold occurrence `occ` where it is: a rigid group holds the
    /// contents of a component it sits in, a rigid joint ties it to a placement of the component
    /// it sits in (an imported assembly's part, in a design saved before rigid groups), or it is
    /// a part of a linked assembly, which sits where that assembly's design has it. `None` when
    /// it is free to move on its own.
    pub fn held_by_rigid_group(&self, occ: u64) -> Option<u64> {
        let parent = self.doc.occurrences.iter().find(|o| o.id == occ)?.parent;
        if parent == 0 {
            return None;
        }
        if self.doc.rigid_group_holding(occ).is_some() || self.doc.link_keeping_occurrence(occ).is_some() {
            return Some(parent);
        }
        let of_parent = |o: u64| self.doc.occurrences.iter().any(|x| x.id == o && x.component == parent);
        self.doc
            .assembly
            .joints
            .iter()
            .any(|j| {
                j.kind == JointKind::Rigid
                    && !j.suppressed
                    && ((j.b.occurrence == occ && of_parent(j.a.occurrence)) || (j.a.occurrence == occ && of_parent(j.b.occurrence)))
            })
            .then_some(parent)
    }

    /// The rigid joints that hold `component`'s contents together (an imported assembly's rigid
    /// group): both ends at its own occurrences or at occurrences inside it. `component.unlock`
    /// removes them.
    pub fn contents_joints(&self, component: u64) -> Vec<u64> {
        if component == 0 {
            return Vec::new();
        }
        let inside = |occ: u64| {
            self.doc
                .occurrences
                .iter()
                .find(|o| o.id == occ)
                .is_some_and(|o| o.component == component || self.doc.component_within(o.parent, component))
        };
        // A rigid joint a flexible occurrence of a linked subassembly has from its design is
        // that design's, not what holds an imported assembly together.
        let linked: std::collections::BTreeSet<u64> = self
            .doc
            .links
            .values()
            .filter_map(|link| link.tree.as_ref())
            .flat_map(|tree| tree.flexible.values())
            .flat_map(|joints| joints.values().copied())
            .collect();
        self.doc
            .assembly
            .joints
            .iter()
            .filter(|j| j.kind == JointKind::Rigid && !linked.contains(&j.id) && inside(j.a.occurrence) && inside(j.b.occurrence))
            .map(|j| j.id)
            .collect()
    }

    /// Is something holding `component`'s contents together: a rigid group, or the rigid joints
    /// an import made before rigid groups ([`Self::contents_joints`])? `component.unlock` releases it.
    pub fn contents_held(&self, component: u64) -> bool {
        self.doc.rigid_group_of(component).is_some() || !self.contents_joints(component).is_empty()
    }
}

/// Repeated STEP assembly placements omitted by the Import feature.
pub(crate) fn step_skip(import: &StepImport) -> Vec<u64> {
    Plan::of(import, false).skip
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample_records_with_missing_sub_body() -> (solidcraft_kernel::SharedRecords, std::sync::Arc<solidcraft_kernel::StepImport>) {
        sample_records(IDENTITY, false)
    }

    /// `MainComp` with a body, `SubComp` placed by `sub` with a body, and a record no body comes
    /// from: in the file's root product with `at_root`, else in `SubComp`.
    fn sample_records(sub: Mat, at_root: bool) -> (solidcraft_kernel::SharedRecords, std::sync::Arc<solidcraft_kernel::StepImport>) {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "body_name": "BuiltMain"})).unwrap();
        let sample = s.model.state().bodies[0].body.clone();
        let (base, _) = solidcraft_kernel::records_from_bodies(
            "Src",
            &[solidcraft_kernel::NativeRecordBody { name: "BuiltMain".into(), body: &sample, issues: Vec::new() }],
        )
        .unwrap();
        let mut v = serde_json::to_value(&*base.0).unwrap();
        let mut sub_good = v["bodies"][0].clone();
        sub_good["name"] = json!("BuiltSub");
        let mut broken = v["bodies"][0].clone();
        let obj = broken.as_object_mut().unwrap();
        obj["name"] = json!("MissingSub");
        obj.remove("brep");
        obj.remove("mesh");
        obj.remove("face_origin");
        v["bodies"].as_array_mut().unwrap().push(sub_good);
        v["bodies"].as_array_mut().unwrap().push(broken);
        let (root, below): (&[usize], &[usize]) = if at_root { (&[2], &[1]) } else { (&[], &[1, 2]) };
        v["tree"] = json!([{
            "name": "AsmRoot",
            "transform": IDENTITY,
            "bodies": root,
            "items": root,
            "children": [
                {"name": "MainComp", "transform": IDENTITY, "bodies": [0], "items": [0], "children": []},
                {"name": "SubComp", "transform": sub, "bodies": below, "items": below, "children": []}
            ]
        }]);
        let records = solidcraft_kernel::SharedRecords::new(serde_json::from_value(v).unwrap());
        let imp = solidcraft_kernel::records_import_shared(&records).unwrap();
        (records, imp)
    }

    #[test]
    fn add_into_component_records_component_for_left_out_body() {
        let (records, imp) = sample_records_with_missing_sub_body();
        assert_eq!(imp.bodies.len(), 2);

        let body_names = vec!["BuiltMain".to_string(), "BuiltSub".to_string(), "MissingSub".to_string()];
        let kind = FeatureKind::Import {
            file: "two_comps.FCStd".into(),
            step: "".into(),
            components: imp.tree.clone(),
            skip: Vec::new(),
            records: Some(records),
            body_index: None,
        };
        let mut s2 = Session::default();
        let top2 = s2.doc_mut().add_component(Some("ImportedAsm"), 0).unwrap();
        let top2_occ = s2.doc.occurrence_of(top2).unwrap().id;
        let (_id, placed) =
            add_into_component(&mut s2, top2, Some(top2_occ), kind, "TwoComps", body_names, &[], &[], &[], Tree::Step(&imp), false).unwrap();
        assert_eq!(placed.components, 2);

        let sub_comp = s2.doc.components.iter().find(|c| c.name == "SubComp").expect("SubComp created").id;
        assert_eq!(s2.doc.body_components.get("MissingSub").copied(), Some(sub_comp));
        let sub_occ = s2.doc.occurrences.iter().find(|o| o.component == sub_comp).expect("SubComp occurrence").id;
        let props = s2.execute("occurrence.properties", &json!({"occurrence": sub_occ, "path": [top2_occ, sub_occ]})).unwrap();
        let warnings: Vec<&str> = props["warnings"].as_array().expect("SubComp warning").iter().filter_map(|w| w.as_str()).collect();
        assert!(warnings.iter().any(|w| w.contains("MissingSub") && w.contains("not imported")), "{warnings:?}");
    }

    /// The import put in a component of its own: the session, the component's occurrence, and
    /// `SubComp`'s.
    fn placed_sample(sub: Mat, at_root: bool) -> (Session, u64, u64) {
        let (records, imp) = sample_records(sub, at_root);
        let kind = FeatureKind::Import {
            file: "two_comps.FCStd".into(),
            step: "".into(),
            components: imp.tree.clone(),
            skip: Vec::new(),
            records: Some(records),
            body_index: None,
        };
        let names = vec!["BuiltMain".to_string(), "BuiltSub".to_string(), "MissingSub".to_string()];
        let mut s = Session::default();
        let top = s.doc_mut().add_component(Some("ImportedAsm"), 0).unwrap();
        let top_occ = s.doc.occurrence_of(top).unwrap().id;
        add_into_component(&mut s, top, Some(top_occ), kind, "TwoComps", names, &[], &[], &[], Tree::Step(&imp), false).unwrap();
        let sub_comp = s.doc.components.iter().find(|c| c.name == "SubComp").unwrap().id;
        let sub_occ = s.doc.occurrences.iter().find(|o| o.component == sub_comp).unwrap().id;
        (s, top_occ, sub_occ)
    }

    /// A missing body of the import's own component has a known place: a subcomponent that is
    /// whole doesn't name it, and the import doesn't call its component unknown.
    #[test]
    fn a_body_missing_from_the_imports_own_component_is_not_named_by_a_whole_subcomponent() {
        let (mut s, top_occ, sub_occ) = placed_sample(IDENTITY, true);
        let sub = s.execute("occurrence.properties", &json!({"occurrence": sub_occ, "path": [top_occ, sub_occ]})).unwrap();
        assert!(sub["warnings"].as_array().is_none_or(|w| w.is_empty()), "SubComp is whole: {sub}");
        let top = s.execute("occurrence.properties", &json!({"occurrence": top_occ})).unwrap();
        let warnings: Vec<&str> = top["warnings"].as_array().expect("the import warns").iter().filter_map(|w| w.as_str()).collect();
        assert!(warnings.iter().any(|w| w.contains("MissingSub") && !w.contains("unknown")), "{warnings:?}");
    }

    /// A missing body keeps the place a built one of its component has, for the day it reads.
    #[test]
    fn a_missing_body_keeps_the_offset_of_the_built_ones_of_its_component() {
        let mut moved = IDENTITY;
        moved[3][0] = 40.0;
        let (s, ..) = placed_sample(moved, false);
        let built = s.doc.body_offsets.get("BuiltSub").expect("SubComp is off the origin");
        assert_eq!(s.doc.body_offsets.get("MissingSub"), Some(built));
        assert_eq!(s.doc.body_components.get("MissingSub"), s.doc.body_components.get("BuiltSub"));
    }

    #[test]
    fn user_body_keeps_its_component_when_import_has_unreadable_same_name() {
        let (records, imp) = sample_records_with_missing_sub_body();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "body_name": "Plate"})).unwrap();
        let body_names = vec!["BuiltMain".to_string(), "BuiltSub".to_string(), "Plate".to_string()];
        let kind = FeatureKind::Import {
            file: "plate_clash.FCStd".into(),
            step: "".into(),
            components: imp.tree.clone(),
            skip: Vec::new(),
            records: Some(records),
            body_index: None,
        };
        let top = s.doc_mut().add_component(Some("ImportedAsm"), 0).unwrap();
        let top_occ = s.doc.occurrence_of(top).unwrap().id;
        let (fid, _) =
            add_into_component(&mut s, top, Some(top_occ), kind, "PlateClash", body_names, &[], &[], &[], Tree::Step(&imp), false).unwrap();

        // The user's `Plate` in root (component 0) must not be reassigned to SubComp.
        assert_ne!(s.doc.body_components.get("Plate").copied(), Some(s.doc.components.iter().find(|c| c.name == "SubComp").unwrap().id));
        let sub_comp = s.doc.components.iter().find(|c| c.name == "SubComp").unwrap().id;
        assert_eq!(s.doc.feature(fid).unwrap().body_names[2], "Plate (2)");
        assert_eq!(s.doc.body_components.get("Plate (2)").copied(), Some(sub_comp));
        // Measuring root still reports properties of root's own Plate.
        let root_props = s.execute("component.properties", &json!({"component": 0})).unwrap();
        assert_eq!(root_props["body_count"].as_u64(), Some(3), "{root_props}");
    }

    #[test]
    fn importing_same_broken_design_twice_warns_each_subcomponent() {
        let (records, imp) = sample_records_with_missing_sub_body();
        let body_names = vec!["BuiltMain".to_string(), "BuiltSub".to_string(), "MissingSub".to_string()];
        let mut s = Session::default();
        let mut sub_occs = Vec::new();
        let mut top_occs = Vec::new();
        for n in 1..=2 {
            let top = s.doc_mut().add_component(Some(&format!("Imp{n}")), 0).unwrap();
            let top_occ = s.doc.occurrence_of(top).unwrap().id;
            let kind = FeatureKind::Import {
                file: format!("two_{n}.FCStd"),
                step: "".into(),
                components: imp.tree.clone(),
                skip: Vec::new(),
                records: Some(records.clone()),
                body_index: None,
            };
            add_into_component(&mut s, top, Some(top_occ), kind, &format!("Imp{n}"), body_names.clone(), &[], &[], &[], Tree::Step(&imp), false)
                .unwrap();
            let sub_comp = s.doc.components.iter().rfind(|c| c.name == "SubComp").unwrap().id;
            let sub_occ = s.doc.occurrences.iter().find(|o| o.component == sub_comp).unwrap().id;
            top_occs.push(top_occ);
            sub_occs.push(sub_occ);
        }
        for i in 0..2 {
            let props = s.execute("occurrence.properties", &json!({"occurrence": sub_occs[i], "path": [top_occs[i], sub_occs[i]]})).unwrap();
            let warnings: Vec<&str> = props["warnings"].as_array().expect("each SubComp warns").iter().filter_map(|w| w.as_str()).collect();
            assert!(warnings.iter().any(|w| w.contains("MissingSub") && w.contains("not imported")), "import {i}: {warnings:?}");
        }
    }

    #[test]
    fn repeated_part_with_missing_body_shares_one_component_and_builds_good_body_once() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "body_name": "Good"})).unwrap();
        let sample = s.model.state().bodies[0].body.clone();
        let (base, _) = solidcraft_kernel::records_from_bodies(
            "Part",
            &[solidcraft_kernel::NativeRecordBody { name: "Good".into(), body: &sample, issues: Vec::new() }],
        )
        .unwrap();
        let mut v = serde_json::to_value(&*base.0).unwrap();
        let mut broken = v["bodies"][0].clone();
        broken["name"] = json!("Broken");
        let obj = broken.as_object_mut().unwrap();
        obj.remove("brep");
        obj.remove("mesh");
        obj.remove("face_origin");
        let good_copy = json!({
            "name": "Good",
            "source_item": v["bodies"][0]["source_item"],
            "hidden": false,
            "placement": [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [40.0, 0.0, 0.0, 1.0]],
            "brep": null,
            "face_origin": [],
            "sheet": false,
            "copy_of": 0,
            "mesh": null,
            "unchecked_faces": []
        });
        let broken_copy = json!({
            "name": "Broken",
            "source_item": 0,
            "hidden": false,
            "placement": [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [40.0, 0.0, 0.0, 1.0]],
            "brep": null,
            "face_origin": [],
            "sheet": false,
            "copy_of": 1,
            "mesh": null,
            "unchecked_faces": []
        });
        v["bodies"] = json!([v["bodies"][0].clone(), broken, good_copy, broken_copy]);
        v["tree"] = json!([{
            "name": "Asm",
            "transform": IDENTITY,
            "bodies": [],
            "items": [],
            "children": [
                {"name": "Bolt", "occurrence": "R1", "transform": IDENTITY, "bodies": [0, 1], "items": [0, 1], "children": []},
                {"name": "Bolt", "occurrence": "R2", "transform": IDENTITY, "bodies": [2, 3], "items": [2, 3], "children": []}
            ]
        }]);
        let records = solidcraft_kernel::SharedRecords::new(serde_json::from_value(v).unwrap());
        let imp = solidcraft_kernel::records_import_shared(&records).unwrap();
        let plan = Plan::of(&imp, false);
        assert_eq!(plan.slots.len(), 1, "both placements must share one Bolt component");
        assert_eq!(plan.places.len(), 2, "must create two Bolt occurrences");
        assert_eq!(plan.bodies.len(), 1, "only the first placement's good body must be built");
    }

    #[test]
    fn step_plan_skip_never_includes_left_out_entity_numbers() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "body_name": "Good"})).unwrap();
        let sample = s.model.state().bodies[0].body.clone();
        let (base, _) = solidcraft_kernel::records_from_bodies(
            "Part",
            &[solidcraft_kernel::NativeRecordBody { name: "Good".into(), body: &sample, issues: Vec::new() }],
        )
        .unwrap();
        let mut v = serde_json::to_value(&*base.0).unwrap();
        v["tree"] = json!([{
            "name": "Asm",
            "transform": IDENTITY,
            "bodies": [],
            "items": [],
            "children": [
                {"name": "Part", "occurrence": "P1", "transform": IDENTITY, "bodies": [0], "items": [101], "left_out": [{"at": 1, "item": 999}], "children": []},
                {"name": "Part", "occurrence": "P2", "transform": IDENTITY, "bodies": [0], "items": [101], "left_out": [{"at": 1, "item": 999}], "children": []}
            ]
        }]);
        let records = solidcraft_kernel::SharedRecords::new(serde_json::from_value(v).unwrap());
        let mut imp = (*solidcraft_kernel::records_import_shared(&records).unwrap()).clone();
        for b in &mut imp.bodies {
            b.record_index = None;
        }
        let plan = Plan::of(&imp, false);
        assert!(!plan.skip.contains(&999), "STEP LeftOut.item entity number must never enter plan.skip: {:?}", plan.skip);
    }
}
