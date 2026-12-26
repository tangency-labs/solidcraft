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
use solidcraft_doc::{Document, FeatureKind, IDENTITY, Mat, Model};
use solidcraft_kernel::api::record::Vec3;

use crate::cmd::materials::{NAME_BYTES, cut_name};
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
    let mut body_names = Vec::new();
    avoid_stale_body_names(s, &kind, Some(&imp), &[], &Default::default(), &mut body_names);
    let id = s.doc_mut().add_feature(kind, Some(feature_name))?;
    if let Some(f) = s.doc_mut().feature_mut(id) {
        f.component = component;
        f.body_names = body_names;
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
        Some(Plan { slots, places, bodies, skip: Vec::new() })
    }

    /// The root product of the file's tree that is the import's own component: the only one with
    /// bodies. `selected`: the import reads one body occurrence of the file (`body_index`), so a
    /// root it keeps is that only when the file had no other root.
    fn own_root(imp: &StepImport, selected: bool) -> Option<&StepNode> {
        let mut roots = imp.tree.iter().filter(|n| has_bodies(n, 0));
        roots.next().filter(|_| roots.next().is_none() && (!selected || imp.report.single_root))
    }

    /// `selected`: as for [`Self::own_root`].
    fn of(imp: &StepImport, selected: bool) -> Plan {
        let mut plan = Plan::default();
        // One root product is the import's own component; several are components under it.
        // (A root whose solids all failed holds no component.)
        let nodes: Vec<&StepNode> = match Plan::own_root(imp, selected) {
            Some(root) => root.children.iter().collect(),
            None => imp.tree.iter().collect(),
        };
        let mut seen: HashMap<u64, usize> = HashMap::new();
        for n in nodes {
            plan.walk(imp, n, None, &IDENTITY, &mut seen, 0);
        }
        plan.skip.sort_unstable();
        plan.skip.dedup();
        plan
    }

    fn walk(&mut self, imp: &StepImport, node: &StepNode, parent: Option<usize>, parent_world: &Mat, seen: &mut HashMap<u64, usize>, depth: usize) {
        if !has_bodies(node, 0) {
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
            collect_bodies(node, &mut self.skip, 0);
            return;
        }
        let slot = self.slots.len();
        self.slots.push(Slot { name: node.name.trim().to_string(), metadata: node.metadata.clone() });
        seen.insert(key, slot);
        self.places.push(Place { slot, parent, transform: node.transform, name: node.occurrence.clone() });
        for b in &node.bodies {
            self.bodies.push((*b, slot, inverse));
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

/// Whether an import with the tree `components` skips one of its tree's bodies: a later placement
/// of a part that its component shows, or a body whose component was deleted. The places
/// [`realign_by_solid`] doesn't build are not in the tree.
pub(crate) fn skips_a_tree_body(components: &[StepNode], skip: &[u64]) -> bool {
    let mut bodies = Vec::new();
    for n in components {
        collect_bodies(n, &mut bodies, 0);
    }
    let bodies: std::collections::HashSet<u64> = bodies.into_iter().collect();
    skip.iter().any(|k| bodies.contains(k))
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

/// One body of a file's tree: its index and where the file places it.
pub(crate) struct PlacedBody {
    index: usize,
    world: Mat,
}

/// The bodies of `tree` by their STEP items, each item's in index order. `None` when a node
/// doesn't say its bodies' items (a tree saved before items were kept).
pub(crate) fn placed_bodies(tree: &[StepNode]) -> Option<HashMap<u64, Vec<PlacedBody>>> {
    let mut out: HashMap<u64, Vec<PlacedBody>> = HashMap::new();
    for (index, item, world) in solidcraft_doc::import_tree_bodies(tree)? {
        out.entry(item).or_default().push(PlacedBody { index, world });
    }
    for bodies in out.values_mut() {
        bodies.sort_by_key(|b| b.index);
    }
    Some(out)
}

/// The index now of each body `was` has, of the bodies `free` the file has of the same solid: the
/// first one placed where it is, else the first one left. The bodies the design builds (`is_built`)
/// choose first: one that shows must not lose its solid to one that doesn't.
pub(crate) fn pairs_by_solid(
    was: &HashMap<u64, Vec<PlacedBody>>,
    free: HashMap<u64, Vec<PlacedBody>>,
    is_built: impl Fn(usize) -> bool,
) -> BTreeMap<usize, usize> {
    let mut free: HashMap<u64, FreePlaces> = free.into_iter().map(|(item, bodies)| (item, FreePlaces::new(bodies))).collect();
    let mut pairs: BTreeMap<usize, usize> = BTreeMap::new();
    for (built, in_place) in [(true, true), (true, false), (false, true), (false, false)] {
        for (item, bodies) in was {
            let Some(left) = free.get_mut(item) else { continue };
            for b in bodies.iter().filter(|b| is_built(b.index) == built) {
                if pairs.contains_key(&b.index) {
                    continue;
                }
                let Some(new) = (if in_place { left.take_at(&b.world) } else { left.take_first() }) else { continue };
                pairs.insert(b.index, new);
            }
        }
    }
    pairs
}

/// The bodies a file has of one solid, taken one at a time. An assembly can place a solid tens of
/// thousands of times, so neither a place nor the next one left is looked for among all of them.
struct FreePlaces {
    /// Each body with the number of its place ([`Self::number`]), by that number, then by index.
    bodies: Vec<(f64, PlacedBody)>,
    /// For each of `bodies`, itself while it is left, else one after it to go on from; one more at
    /// the end.
    next: Vec<usize>,
    /// Where in `bodies` each one is, by index, from the first that can be left.
    by_index: std::vec::IntoIter<usize>,
}

impl FreePlaces {
    fn new(bodies: Vec<PlacedBody>) -> FreePlaces {
        let mut bodies: Vec<(f64, PlacedBody)> = bodies.into_iter().map(|b| (Self::number(&b.world), b)).collect();
        bodies.sort_by(|(a, x), (b, y)| a.total_cmp(b).then(x.index.cmp(&y.index)));
        let mut by_index: Vec<usize> = (0..bodies.len()).collect();
        by_index.sort_by_key(|k| bodies.get(*k).map(|(_, b)| b.index));
        FreePlaces { next: (0..=bodies.len()).collect(), bodies, by_index: by_index.into_iter() }
    }

    /// One number for a placement, which other placements hardly share: the same for equal ones,
    /// and within [`Self::REACH`] for two that [`same_placement`] takes for one.
    fn number(world: &Mat) -> f64 {
        world.iter().flatten().fold(0.0, |sum, v| sum * 0.739_085_133_215_160_6 + v)
    }

    /// More than sixteen numbers a millionth apart add up to in [`Self::number`].
    const REACH: f64 = 5e-6;

    /// The first body left from `k` on.
    fn left_from(&mut self, mut k: usize) -> usize {
        while let Some(after) = self.next.get(k).copied().filter(|after| *after != k) {
            let further = self.next.get(after).copied().unwrap_or(after);
            if let Some(slot) = self.next.get_mut(k) {
                *slot = further;
            }
            k = further;
        }
        k
    }

    fn take(&mut self, k: usize) -> Option<usize> {
        *self.next.get_mut(k)? = k + 1;
        self.bodies.get(k).map(|(_, b)| b.index)
    }

    /// The index of the first body placed at `world`.
    fn take_at(&mut self, world: &Mat) -> Option<usize> {
        let at = Self::number(world);
        let mut k = self.left_from(self.bodies.partition_point(|(n, _)| n.total_cmp(&(at - Self::REACH)).is_lt()));
        while let Some((n, b)) = self.bodies.get(k)
            && *n <= at + Self::REACH
        {
            if same_placement(&b.world, world) {
                return self.take(k);
            }
            k = self.left_from(k + 1);
        }
        None
    }

    /// The first index left.
    fn take_first(&mut self) -> Option<usize> {
        loop {
            let k = self.by_index.next()?;
            if self.next.get(k) == Some(&k) {
                return self.take(k);
            }
        }
    }
}

/// The places `tree` has for solids that don't read: each one's STEP item and where it is.
fn left_out_places(tree: &[StepNode]) -> Vec<(u64, Mat)> {
    let mut out = Vec::new();
    let mut pending: Vec<(&StepNode, Mat)> = tree.iter().rev().map(|n| (n, IDENTITY)).collect();
    while let Some((n, parent)) = pending.pop() {
        let world = solidcraft_doc::mat_mul(&parent, &n.transform);
        out.extend(n.left_out.iter().map(|l| (l.item, world)));
        pending.extend(n.children.iter().rev().map(|c| (c, world)));
    }
    out
}

/// Give the bodies of `n` their numbers in `pairs`, and leave out the ones without. The solids
/// that weren't read keep their places among the ones left.
fn renumber(n: &mut StepNode, pairs: &BTreeMap<usize, usize>) {
    let mut bodies = n.bodies.iter().zip(&n.items);
    let (mut kept, mut items, mut gone) = (Vec::new(), Vec::new(), 0);
    let mut left_out = n.left_out.iter_mut().peekable();
    for at in 0.. {
        if let Some(l) = left_out.next_if(|l| l.at <= at) {
            l.at = l.at.saturating_sub(gone);
        } else if let Some((old, item)) = bodies.next() {
            match pairs.get(old) {
                Some(new) => {
                    kept.push(*new);
                    items.push(*item);
                }
                None => gone += 1,
            }
        } else {
            break;
        }
    }
    for l in left_out {
        l.at = l.at.saturating_sub(gone);
    }
    (n.bodies, n.items) = (kept, items);
}

/// An Import feature whose stored tree has other products than `imp`, the same file read now, or
/// has them in other places (#40820): an older reader took a record that only names a part for one
/// more part, or missed that a part sits in an assembly. The design keeps the components, places
/// and bodies it made then, so its tree stays too, with each body at the index `imp` gives the same
/// solid: the one the file places where the tree has it, else another place of that solid. A place
/// of a solid the design has, but no body for, is not built. A solid that doesn't read now has
/// places in the file too: a body paired with one keeps its name and settings in a slot after
/// `imp`'s bodies, as in [`realign_import`]. Where the file has a body elsewhere than the tree
/// does, the tree says so and the import builds it where the tree has it. `model` says which names
/// the bodies before the import have ([`state_before`]). Returns whether anything changed; the
/// feature at `idx` is left as it is when its tree doesn't say which solids its bodies are.
fn realign_by_solid(doc: &mut Document, idx: usize, imp: &StepImport, model: &mut Model) -> bool {
    use std::collections::HashSet;
    let Some(f) = doc.features.get(idx) else { return false };
    let FeatureKind::Import { components, skip, body_index, .. } = &f.kind else { return false };
    let (Some(was), Some(mut free)) = (placed_bodies(components), placed_bodies(&imp.tree)) else { return false };
    let count = imp.bodies.len();
    for (k, (item, world)) in left_out_places(&imp.tree).into_iter().enumerate() {
        free.entry(item).or_default().push(PlacedBody { index: count + k, world });
    }
    let skipped: HashSet<u64> = skip.iter().copied().collect();
    let is_built = |old: usize| !skipped.contains(&(old as u64));
    let mut pairs = pairs_by_solid(&was, free, is_built);
    // The slots of the bodies that don't read now follow the others without a gap.
    let mut slots = count..;
    for new in pairs.values_mut().filter(|new| **new >= count) {
        *new = slots.next().unwrap_or(*new);
    }
    let mut old_index: Vec<Option<usize>> = vec![None; slots.start];
    for (old, new) in &pairs {
        match old_index.get_mut(*new) {
            Some(slot @ None) => *slot = Some(*old),
            _ => return false,
        }
    }
    let later: HashSet<u64> = Plan::of(imp, body_index.is_some()).skip.into_iter().collect();
    let new_skip: Vec<u64> = old_index
        .iter()
        .enumerate()
        .filter(|(k, old)| match old {
            Some(old) => !is_built(*old),
            None => imp.bodies.get(*k).is_some_and(|b| was.contains_key(&b.source_item)) || later.contains(&(*k as u64)),
        })
        .map(|(k, _)| k as u64)
        .collect();
    let mut tree = components.clone();
    let mut pending: Vec<&mut StepNode> = tree.iter_mut().collect();
    while let Some(n) = pending.pop() {
        renumber(n, &pairs);
        pending.extend(n.children.iter_mut());
    }
    let mut aligned = f.clone();
    if !f.link_faces.is_empty() {
        aligned.link_faces = by_new_index(&old_index, &f.link_faces).into();
    }
    if !f.link_threads.is_empty() {
        aligned.link_threads = by_new_index(&old_index, &f.link_threads);
    }
    aligned.body_names = by_new_index(&old_index, &f.body_names);
    if let FeatureKind::Import { components, skip, .. } = &mut aligned.kind {
        (*components, *skip) = (tree, new_skip.clone());
    }
    // The bodies by the design's index, each with its index now, then the ones it never had.
    let mut order: Vec<(Option<usize>, Option<usize>)> = was.values().flatten().map(|b| (Some(b.index), pairs.get(&b.index).copied())).collect();
    order.sort_unstable();
    order.dedup();
    let not_built: HashSet<u64> = new_skip.iter().copied().collect();
    let added = |(k, old): &(usize, &Option<usize>)| old.is_none() && !not_built.contains(&(*k as u64));
    order.extend(old_index.iter().enumerate().filter(added).map(|(k, _)| (None, Some(k))));
    let builds = |old: Option<usize>| old.is_none_or(is_built);
    let mut gone: HashSet<String> = HashSet::new();
    if order.iter().any(|(old, new)| builds(*old) && old != new) {
        // The rest of the design knows a body by its name, so each keeps the one it had: the one
        // stored for it, else the file's, numbered where another body has it. The names are
        // stored where by this numbering they would be others.
        let Some(before) = state_before(doc, idx, model) else { return false };
        // A body with no place left, or that doesn't read now, had the file's name for it too, and
        // the others were numbered after it: that of the same solid elsewhere, else of its part.
        let mut named: HashMap<u64, &str> = HashMap::new();
        for b in &imp.bodies {
            named.entry(b.source_item).or_insert(b.name.as_str());
        }
        let mut dropped: HashMap<usize, &str> = HashMap::new();
        let mut pending: Vec<&StepNode> = components.iter().collect();
        while let Some(n) = pending.pop() {
            for (old, item) in n.bodies.iter().zip(&n.items).filter(|(old, _)| pairs.get(old).is_none_or(|new| *new >= count)) {
                dropped.insert(*old, named.get(item).copied().unwrap_or(n.name.as_str()));
            }
            pending.extend(n.children.iter());
        }
        let stored: Vec<String> = order.iter().map(|(old, _)| old.and_then(|old| f.body_names.get(old)).cloned().unwrap_or_default()).collect();
        let own = order.iter().map(|(old, new)| {
            let read = new.and_then(|new| imp.bodies.get(new)).map(|b| b.name.as_str());
            read.or_else(|| old.and_then(|old| dropped.get(&old).copied())).unwrap_or_default()
        });
        let unbuilt: Vec<u64> = order.iter().zip(0..).filter(|((old, _), _)| !builds(*old)).map(|(_, k)| k).collect();
        let had = solidcraft_doc::numbered_body_names(&before, &stored, own, &unbuilt);
        let mut names: Vec<Option<String>> = vec![None; old_index.len()];
        for ((_, new), name) in order.iter().zip(had) {
            match new {
                Some(new) => {
                    if let Some(slot) = names.get_mut(*new) {
                        *slot = name;
                    }
                }
                None => gone.extend(name),
            }
        }
        let mut by_now = solidcraft_doc::import_body_names(&before, &aligned.body_names, imp, &new_skip);
        by_now.extend(aligned.body_names.iter().skip(count).cloned().map(Some));
        if names != by_now {
            for (stored, name) in aligned.body_names.iter_mut().zip(names) {
                if let Some(name) = name {
                    *stored = name;
                }
            }
        }
    }
    let changed = *f != aligned;
    if let Some(f) = doc.features.get_mut(idx) {
        *f = aligned;
    }
    leave_out_removals(doc, idx, gone);
    changed
}

/// Have no Remove step after the feature at `idx` name one of the bodies `gone`, which the import
/// there no longer builds: the step would fail, and bring back the others it takes away. One that
/// took away nothing else is suppressed. No two bodies have one name at a time, so the first step
/// that took a body away, or a feature that makes one of its name, ends that: from there on the
/// name is another body's.
fn leave_out_removals(doc: &mut Document, idx: usize, mut gone: std::collections::HashSet<String>) {
    for f in doc.features.iter_mut().skip(idx + 1) {
        if gone.is_empty() {
            return;
        }
        let FeatureKind::Remove { bodies, body_features } = &mut f.kind else {
            if !f.suppressed {
                for name in f.body_names.iter().chain(&f.kept_names) {
                    gone.remove(name);
                }
            }
            continue;
        };
        let (named, others): (Vec<_>, Vec<_>) = bodies.iter().cloned().partition(|b| gone.contains(&b.0));
        if named.is_empty() {
            continue;
        }
        if !f.suppressed {
            for name in &named {
                gone.remove(&name.0);
            }
        }
        if others.is_empty() && body_features.is_empty() {
            f.suppressed = true;
        } else {
            *bodies = others;
        }
    }
}

/// The bodies of `doc` before the feature at `idx`, evaluated on `model`. The caller evaluates
/// the whole design on it next, which takes these results up. `None` when it was stopped.
fn state_before(doc: &Document, idx: usize, model: &mut Model) -> Option<std::sync::Arc<solidcraft_doc::ModelState>> {
    let id = doc.features.get(idx)?.id;
    if doc.features.iter().take(idx).any(|f| !f.suppressed) {
        let mut until = doc.clone();
        until.marker = Some(idx);
        model.evaluate(&until);
    }
    (!solidcraft_doc::progress::cancelled()).then(|| model.state_before(id))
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
/// Returns whether anything changed, or `None` when the trees have other products, or a product
/// of the same name in another place, for [`realign_by_solid`].
fn realign_import(f: &mut solidcraft_doc::Feature, imp: &StepImport) -> Option<bool> {
    let FeatureKind::Import { components, skip, .. } = &f.kind else { return Some(false) };
    if components.is_empty() || *components == imp.tree {
        return Some(false);
    }
    let count = imp.bodies.len();
    let matched = matched_bodies(components, imp, &f.body_names)?;
    if !in_place(components, imp, &matched) {
        return None;
    }
    let stored_count = {
        let mut all = Vec::new();
        for n in components {
            collect_bodies(n, &mut all, 0);
        }
        all.len()
    };
    if stored_count == count && matched.kept.is_empty() && matched.by_new.iter().enumerate().all(|(k, m)| *m == Some(k)) {
        // The same numbering: only placements, names or items that don't move bodies differ.
        return Some(false);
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
        && links.as_ref().is_none_or(|l| *l == *f.link_faces)
        && threads.as_ref().is_none_or(|t| *t == f.link_threads)
        && matches!(&f.kind, FeatureKind::Import { components, skip: stored, .. } if *components == tree && *stored == skip);
    if unchanged {
        return Some(false);
    }
    f.body_names = names;
    if let Some(links) = links {
        f.link_faces = links.into();
    }
    if let Some(threads) = threads {
        f.link_threads = threads;
    }
    if let FeatureKind::Import { components, skip: stored, .. } = &mut f.kind {
        *components = tree;
        *stored = skip;
    }
    Some(true)
}

/// Whether each body `matched` pairs is where the stored tree has it. One product can stand in the
/// tree for another's usage: an older reader placed a part for a record that only names one
/// deeper down, and missed another of the same name (#40820).
fn in_place(stored: &[StepNode], imp: &StepImport, matched: &Matched) -> bool {
    let (Some(was), Some(now)) = (solidcraft_doc::import_tree_bodies(stored), solidcraft_doc::import_tree_bodies(&imp.tree)) else {
        return true;
    };
    let was: HashMap<usize, Mat> = was.into_iter().map(|(index, _, at)| (index, at)).collect();
    now.iter().all(|(new, _, at)| {
        let old = matched.by_new.get(*new).copied().flatten().and_then(|old| was.get(&old));
        old.is_none_or(|old| same_placement(old, at))
    })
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

/// The file's bodies as `body_index` counts them, with the ones the reader left out: a product's
/// own, then those of its components. Each one's STEP item and place.
fn body_slots(imp: &StepImport) -> Vec<(u64, Mat)> {
    let mut out = Vec::new();
    let mut pending: Vec<(&StepNode, Mat)> = imp.tree.iter().rev().map(|n| (n, IDENTITY)).collect();
    while let Some((n, parent)) = pending.pop() {
        let world = solidcraft_doc::mat_mul(&parent, &n.transform);
        out.extend(planned(n, imp).into_iter().map(|(_, item)| (item, world)));
        pending.extend(n.children.iter().rev().map(|c| (c, world)));
    }
    out
}

/// An import of one body of its file (`body_index`), read as `imp`, which is `None` when the file
/// has no such body. A reader that counts the file's bodies otherwise than the one that inserted
/// it (#40820) gives another body for the same index. The stored tree holds the chosen body
/// alone, so it says which one that is: the one of its STEP item where the tree has it, else
/// another place of that solid, kept in its place by [`realign_by_solid`]. Returns the read that
/// builds the feature, and whether anything changed.
fn realign_selected(
    doc: &mut Document,
    idx: usize,
    imp: Option<std::sync::Arc<StepImport>>,
    model: &mut Model,
) -> (Option<std::sync::Arc<StepImport>>, bool) {
    let only = |tree: &[StepNode]| {
        let bodies = placed_bodies(tree)?;
        let mut all = bodies.iter().flat_map(|(item, bodies)| bodies.iter().map(|b| (*item, b.world)));
        all.next().filter(|_| all.next().is_none())
    };
    let Some(f) = doc.features.get(idx) else { return (imp, false) };
    let FeatureKind::Import { step, components, .. } = &f.kind else { return (imp, false) };
    let Some((item, world)) = only(components) else { return (imp, false) };
    let is_it = |(i, at): &(u64, Mat), in_place: bool| *i == item && (!in_place || same_placement(at, &world));
    if imp.as_ref().and_then(|imp| only(&imp.tree)).is_some_and(|read| is_it(&read, true)) {
        return (imp, false);
    }
    let read = |body_index| solidcraft_doc::kernel::step_import_selection_shared_mode(step, body_index, f.closed_surface_models).ok();
    let slots = read(None).map(|whole| body_slots(&whole)).unwrap_or_default();
    let found = [true, false].iter().find_map(|in_place| slots.iter().position(|slot| is_it(slot, *in_place)));
    let Some((index, now)) = found.and_then(|index| Some((index, read(Some(index))?))) else { return (imp, false) };
    let mut changed = false;
    if let Some(FeatureKind::Import { body_index, .. }) = doc.features.get_mut(idx).map(|f| &mut f.kind) {
        changed = body_index.replace(index) != Some(index);
    }
    changed |= realign_by_solid(doc, idx, &now, model);
    (Some(now), changed)
}

/// [`realign_import`], [`realign_by_solid`] or [`realign_selected`] for the feature at `idx`, read
/// as `imp` (`None`: the file doesn't read, which fails the feature when it is evaluated, and
/// reports it). Returns the read that builds it.
fn realign_feature(doc: &mut Document, idx: usize, imp: Option<std::sync::Arc<StepImport>>, model: &mut Model) -> Option<std::sync::Arc<StepImport>> {
    let f = doc.features.get_mut(idx)?;
    let (imp, changed) = if matches!(f.kind, FeatureKind::Import { body_index: Some(_), .. }) {
        realign_selected(doc, idx, imp, model)
    } else {
        let imp = imp?;
        let changed = realign_import(f, &imp).unwrap_or_else(|| realign_by_solid(doc, idx, &imp, model));
        (Some(imp), changed)
    };
    if changed && let Some(f) = doc.features.get(idx) {
        log::info!("{}: the stored body names follow this version's numbering of the file's bodies", f.name);
    }
    imp
}

/// The records this reader takes otherwise than an older one did, so that a file with one of them
/// can have other products or places now (#40820).
const READ_OTHERWISE: [&str; 3] =
    ["SPECIFIED_HIGHER_USAGE_OCCURRENCE", "QUANTIFIED_ASSEMBLY_COMPONENT_USAGE", "PRODUCT_DEFINITION_WITH_ASSOCIATED_DOCUMENTS"];

/// [`realign_feature`] for every Import feature of `doc`, read with the reader that will build it.
/// One that is suppressed builds nothing yet, but nothing realigns it when a configuration, a rule
/// or an undo brings it back: it is read too, only when its file has one of [`READ_OTHERWISE`].
/// The reads are returned so the caller can hold them while it evaluates `doc` on `model`: the
/// evaluation then finds each file read already instead of reading it again.
pub(crate) fn realign_imports(doc: &mut solidcraft_doc::Document, model: &mut Model) -> Vec<std::sync::Arc<StepImport>> {
    let targets: Vec<usize> = doc
        .features
        .iter()
        .enumerate()
        .filter_map(|(i, f)| match &f.kind {
            // Records hold one chosen body itself, whatever its index in the file.
            FeatureKind::Import { step, components, records, body_index, .. }
                if !components.is_empty()
                    && if records.is_some() { body_index.is_none() } else { !step.is_empty() }
                    && (!f.suppressed || READ_OTHERWISE.iter().any(|name| step.contains(name))) =>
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
            /// The text, the one body the feature reads (`body_index`), and how it reads it
            /// (`Feature::closed_surface_models`).
            Step(std::sync::Arc<str>, Option<usize>, bool),
            Records(solidcraft_doc::SharedRecords),
        }
        // Deduplicate identical STEP or records payloads so shared imports decode once across worker threads.
        let mut unique: Vec<RealignPayload> = Vec::new();
        let mut by_key: HashMap<(u8, u64, usize), Vec<usize>> = HashMap::new();
        let mut target_job: Vec<usize> = Vec::with_capacity(targets.len());
        for &idx in &targets {
            let FeatureKind::Import { step, records, body_index, .. } = &doc.features[idx].kind else { continue };
            let closed_surface_models = doc.features[idx].closed_surface_models;
            let (key, payload) = match records {
                Some(r) => {
                    let (hash, len) = solidcraft_doc::kernel::records_digest(r).map_or((0, 0), |d| (d.hash, d.bytes));
                    ((1u8, hash, len), RealignPayload::Records(r.clone()))
                }
                None => {
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    step.hash(&mut h);
                    body_index.hash(&mut h);
                    (
                        (if closed_surface_models { 2u8 } else { 0u8 }, h.finish(), step.len()),
                        RealignPayload::Step(step.clone(), *body_index, closed_surface_models),
                    )
                }
            };
            let found = by_key.get(&key).and_then(|jobs| {
                jobs.iter().copied().find(|&j| match (&unique[j], &payload) {
                    (RealignPayload::Step(a, ia, ca), RealignPayload::Step(b, ib, cb)) => {
                        ia == ib && ca == cb && (std::sync::Arc::ptr_eq(a, b) || a.as_ref() == b.as_ref())
                    }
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
                    RealignPayload::Step(step, None, closed) => {
                        solidcraft_doc::kernel::step_import_shared_with_workers_mode(step, inner, *closed).ok()
                    }
                    RealignPayload::Step(step, one, closed) => solidcraft_doc::kernel::step_import_selection_shared_mode(step, *one, *closed).ok(),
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
                    RealignPayload::Step(step, one, closed) => solidcraft_doc::kernel::step_import_selection_shared_mode(step, *one, *closed).ok(),
                    RealignPayload::Records(r) => solidcraft_doc::kernel::records_import_shared(r).ok(),
                })
                .collect()
        };
        let mut reads = Vec::with_capacity(targets.len());
        for (&idx, job) in targets.iter().zip(target_job) {
            reads.extend(realign_feature(doc, idx, decoded.get(job).cloned().flatten(), model));
        }
        return reads;
    }
    let mut reads = Vec::with_capacity(targets.len());
    for idx in targets {
        let f = &doc.features[idx];
        let FeatureKind::Import { step, records, body_index, .. } = &f.kind else { continue };
        let imp = match records {
            Some(r) => solidcraft_doc::kernel::records_import_shared(r),
            None => solidcraft_doc::kernel::step_import_selection_shared_mode(step, *body_index, f.closed_surface_models),
        };
        reads.extend(realign_feature(doc, idx, imp.ok(), model));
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
    /// Component ids in the source plan's slot order, for hybrid exact/mesh imports.
    pub slot_components: Vec<u64>,
    /// The rigid group holding its contents together, with how many occurrences it holds.
    pub rigid_group: Option<(u64, usize)>,
    /// The file's bodies (by index) that have the material it states for them.
    pub with_material: std::collections::BTreeSet<usize>,
    /// The products of the file's tree (by their place in [`solidcraft_kernel::tree_nodes`]) whose
    /// metadata went to components, with these. A product that is no component's, because its
    /// placement can't be an occurrence or it has no body, is not among them, unless one of the
    /// same name and metadata is.
    pub with_metadata: BTreeMap<usize, Vec<u64>>,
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
/// extension (`B.sc` → "B", a Creo `plate.prt.3` → "plate", a packed `plate.step.gz` → "plate"),
/// or `None` when that is empty. A component inserted from or extracted to a design file is named
/// after the file, not the name stored inside it: a copy of `A.sc` saved as `B.sc` comes in as "B".
pub(crate) fn file_stem_name(path: &std::path::Path) -> Option<String> {
    let path = path.to_string_lossy();
    let path = solidcraft_io::creo_unversioned(solidcraft_io::step_package::unpacked_name(&path));
    std::path::Path::new(&path).file_stem().map(|s| s.to_string_lossy().trim().to_string()).filter(|s| !s.is_empty())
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
    let selected = matches!(kind, FeatureKind::Import { body_index: Some(_), .. });
    let own = match &tree {
        Tree::Step(imp) if seed_metadata => match imp.tree.as_slice() {
            [root] => Some((*imp, root)),
            _ => Plan::own_root(imp, selected).map(|root| (*imp, root)),
        },
        _ => None,
    };
    if let Some((_, root)) = own {
        seed_component_metadata(s.doc_mut(), top, &root.metadata);
    }
    let (id, mut placed) = add_into_component(s, top, top_occ, kind, feature_name, body_names, hidden, layers, materials, tree, seed_metadata)?;
    if let Some((imp, root)) = own {
        note_metadata(&mut placed.with_metadata, imp, [(root.name.as_str(), &root.metadata, top)]);
    }
    Ok((id, placed))
}

/// Note in `with` the products of `imp`'s tree whose metadata is on a component: `made` gives each
/// component with the name and metadata of the product it was made for.
fn note_metadata<'a>(with: &mut BTreeMap<usize, Vec<u64>>, imp: &'a StepImport, made: impl IntoIterator<Item = (&'a str, &'a StepMetadata, u64)>) {
    let mut components: HashMap<(&str, &StepMetadata), Vec<u64>> = HashMap::new();
    for (name, metadata, component) in made {
        components.entry((name.trim(), metadata)).or_default().push(component);
    }
    for (k, node) in solidcraft_kernel::tree_nodes(&imp.tree).into_iter().enumerate() {
        // Only the first product of one name and metadata is asked for.
        if let Some(components) = components.remove(&(node.name.trim(), &node.metadata)) {
            with.entry(k).or_default().extend(components);
        }
    }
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
    mut body_names: Vec<String>,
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
    avoid_stale_body_names(s, &kind, imp, &[], &Default::default(), &mut body_names);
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
    let stated: Vec<(usize, &str, &solidcraft_kernel::FileMaterial)> =
        built_names.iter().zip(materials).enumerate().filter_map(|(k, (name, m))| Some((k, name.as_deref()?, m.as_ref()?))).collect();
    let with_material = assign_materials(s, id, &stated);
    let mut with_metadata = BTreeMap::new();
    if let Some(imp) = imp.filter(|_| seed_metadata) {
        note_metadata(
            &mut with_metadata,
            imp,
            plan.slots.iter().zip(&comps).map(|(slot, component)| (slot.name.as_str(), &slot.metadata, *component)),
        );
    }
    let name = s.doc.components.iter().find(|c| c.id == top).map(|c| c.name.clone()).unwrap_or_default();
    let components = comps.len();
    Ok((id, Placed { component: top, occurrence: top_occ, name, components, slot_components: comps, rigid_group, with_material, with_metadata }))
}

/// Give each of the feature's bodies named in `stated` the physical material its file states
/// (#25169), as [`file_material`] finds or makes it in the design. A body whose material is the
/// default, or for which none can be found or made, is left with the default. Each material is
/// noted as the file's (`file_materials`), so that the body's file colour shows over its look
/// until another material is assigned; a body of the feature the file gives none has no such note.
/// Each comes with its index among the file's bodies; the ones that have their material now are
/// returned.
fn assign_materials(s: &mut Session, feature: u64, stated: &[(usize, &str, &solidcraft_kernel::FileMaterial)]) -> std::collections::BTreeSet<usize> {
    let mut given = std::collections::BTreeSet::new();
    let built: Vec<String> = s.model.state().bodies.iter().filter(|b| b.feature == feature).map(|b| b.name.clone()).collect();
    for name in &built {
        if s.doc.file_materials.contains_key(name) {
            s.doc_mut().file_materials.remove(name);
        }
    }
    for (k, name, m) in stated {
        if !built.iter().any(|b| b == name) {
            continue;
        }
        let Some(material) = file_material(s.doc_mut(), m) else { continue };
        given.insert(*k);
        if material != solidcraft_doc::DEFAULT_MATERIAL {
            s.doc_mut().materials.insert((*name).to_string(), material.clone());
            s.doc_mut().file_materials.insert((*name).to_string(), material);
        }
    }
    given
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
/// Names are compared without regard to ASCII case. A name is made one a material library can
/// carry: a control character reads as a space, and it is cut to [`NAME_BYTES`] bytes (the stem of
/// an ` (imported N)` copy to what leaves room for the suffix) and trimmed again after the cut, as
/// the design trims a name it looks up ([`solidcraft_doc::Document::user_material`]).
fn file_material(doc: &mut solidcraft_doc::Document, m: &solidcraft_kernel::FileMaterial) -> Option<String> {
    let clean: String = m.name.as_deref()?.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let name = cut_name(clean.trim(), NAME_BYTES).to_string();
    if name.is_empty() {
        return None;
    }
    let Some(density) = m.density else { return doc.material_name(&name) };
    if !solidcraft_doc::valid_density(density) {
        return None;
    }
    // A copy keeps as much of the name as fits before its suffix: all of it, unless the name is
    // within a suffix of the limit. So a copy made for one name is not taken for another that only
    // begins the same way.
    let copy = |n: &str| {
        n.rsplit_once(" (imported ").is_some_and(|(head, rest)| {
            rest.strip_suffix(')').is_some_and(|k| !k.is_empty() && k.bytes().all(|b| b.is_ascii_digit()))
                && head.eq_ignore_ascii_case(cut_name(&name, NAME_BYTES.saturating_sub(n.len() - head.len())))
        })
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
        (1..=solidcraft_doc::MAX_USER_MATERIALS + 1)
            .map(|k| {
                let suffix = format!(" (imported {k})");
                format!("{}{suffix}", cut_name(&name, NAME_BYTES.saturating_sub(suffix.len())))
            })
            .find(|n| doc.material_name(n).is_none())?
    };
    doc.user_materials.push(solidcraft_doc::UserMaterial { name: new.clone(), density, appearance: None, physical_card: None, origin: None });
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
    Ok((
        made,
        Placed {
            component: top,
            occurrence: top_occ,
            name,
            components: 0,
            slot_components: Vec::new(),
            rigid_group: None,
            with_material: Default::default(),
            with_metadata: Default::default(),
        },
    ))
}

/// Add a design rebuilt from a file (as [`add_design`] does) inside component `top`, which
/// already exists. Evaluates the design. Returns the features made.
pub(crate) fn add_design_in(s: &mut Session, design: &solidcraft_io::NativeDesign, top: u64) -> Result<Vec<u64>> {
    let source = &design.doc;
    let mut sketches: BTreeMap<u64, u64> = BTreeMap::new();
    let mut names: BTreeMap<String, String> = BTreeMap::new();
    let mut bodies: BTreeMap<String, String> = BTreeMap::new();
    let mut used: BTreeSet<String> = s
        .model
        .state()
        .bodies
        .iter()
        .map(|b| b.name.clone())
        .chain(s.doc.body_components.keys().cloned())
        .chain(s.doc.body_offsets.keys().cloned())
        .collect();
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

/// The requested name for slot `index` (`body_names[index]` when non-empty, else `fallback`,
/// trimmed, falling back to `"Body"` as `BodyNames::unique` does).
fn slot_base_name<'a>(body_names: &'a [String], index: usize, fallback: &'a str) -> &'a str {
    let base = body_names.get(index).map(String::as_str).filter(|n| !n.trim().is_empty()).unwrap_or(fallback).trim();
    if base.is_empty() { "Body" } else { base }
}

/// Give a fresh name (`copy_name`) to any body this import will build whose name has an entry in
/// `body_components` or `body_offsets`. Those maps are design-wide and keyed by name, so removing
/// or overwriting an entry would change the ownership or frame of an earlier body of that name at
/// earlier points in the timeline. Naming the new body past those entries keeps earlier timeline
/// states unchanged and puts the new body in this import's component and frame. `also_taken`
/// are names of bodies added before these that the model does not have yet. `also_held` are
/// names to number past like those with an entry: a caller that is about to write entries passes
/// the names older bodies have without one.
pub(crate) fn avoid_stale_body_names(
    s: &Session,
    kind: &FeatureKind,
    imp: Option<&StepImport>,
    also_taken: &[String],
    also_held: &std::collections::HashSet<String>,
    body_names: &mut Vec<String>,
) {
    if s.doc.body_components.is_empty() && s.doc.body_offsets.is_empty() && also_held.is_empty() {
        return;
    }
    let slots: Vec<(usize, String)> = match (kind, imp) {
        (FeatureKind::Import { skip, .. }, Some(imp)) => {
            let skipped: std::collections::HashSet<u64> = skip.iter().copied().collect();
            imp.bodies
                .iter()
                .enumerate()
                .filter(|(k, _)| !skipped.contains(&(*k as u64)))
                .map(|(k, b)| (k, slot_base_name(body_names, k, &b.name).to_string()))
                .collect()
        }
        (FeatureKind::MeshImport { meshes, .. }, _) => {
            meshes.iter().enumerate().map(|(k, m)| (k, slot_base_name(body_names, k, &m.name).to_string())).collect()
        }
        _ => return,
    };
    if slots.is_empty() {
        return;
    }
    let state = s.model.state();
    // Names the evaluator sees as taken before this import (live bodies plus trailing kept names),
    // updated as each slot claims a name so later slots see the same numbering as `BodyNames`.
    let mut eval_taken: std::collections::HashSet<String> = state.bodies.iter().map(|b| b.name.clone()).collect();
    eval_taken.extend(also_taken.iter().cloned());
    if let Some(imp) = imp {
        for kept in body_names.iter().skip(imp.bodies.len()).map(|n| n.trim()).filter(|n| !n.is_empty()) {
            eval_taken.insert(kept.to_string());
        }
    }
    let mut next: HashMap<String, u64> = HashMap::new();
    let has_owner = |name: &str| s.doc.body_components.contains_key(name) || s.doc.body_offsets.contains_key(name) || also_held.contains(name);
    for (k, base) in slots {
        let (natural, next_i) = if !eval_taken.contains(&base) {
            (base.clone(), None)
        } else {
            let mut i = next.get(&base).copied().unwrap_or(2);
            let chosen = loop {
                let candidate = format!("{base} ({i})");
                i += 1;
                if !eval_taken.contains(&candidate) {
                    break candidate;
                }
            };
            (chosen, Some(i))
        };
        if !has_owner(&natural) {
            eval_taken.insert(natural);
            if let Some(i) = next_i {
                next.insert(base, i);
            }
            continue;
        }
        let fresh = solidcraft_doc::copy_name(&base, |n| eval_taken.contains(n) || has_owner(n));
        eval_taken.insert(fresh.clone());
        if body_names.len() <= k {
            body_names.resize(k + 1, String::new());
        }
        body_names[k] = fresh;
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

/// What a linked STEP import built from the file it last read, for [`sync_step_structure`].
pub(crate) struct OldStep {
    /// The file's products and placements, as the feature kept them.
    pub(crate) tree: Vec<StepNode>,
    /// The feature's body names, by body index.
    pub(crate) names: Vec<String>,
    /// The bodies not built: later instances.
    pub(crate) skip: Vec<u64>,
}

/// A placement the file last read gave: the component it was in, the product's name, where and
/// the file's name for it.
struct FilePlace {
    parent: u64,
    product: String,
    at: Mat,
    name: Option<String>,
}

/// The components below `top` that a linked STEP import made, and what its file said of them.
#[derive(Default)]
struct Made {
    /// Component → its product's name in the file.
    products: BTreeMap<u64, String>,
    /// Component → the names of the bodies it held.
    bodies: BTreeMap<u64, BTreeSet<String>>,
    places: Vec<FilePlace>,
}

impl Made {
    /// Was `o` where the file last read put it? (`false` for a copy of the user's, or a
    /// placement moved since.)
    fn as_filed(&self, o: &solidcraft_doc::Occurrence) -> bool {
        self.products
            .get(&o.component)
            .is_some_and(|product| self.places.iter().any(|p| p.parent == o.parent && p.product == *product && same_placement(&p.at, &o.transform)))
    }

    /// The file's placements that none of `occurrences` stands for any more, by name or by
    /// place: the design deleted them. `grouped` are those the import's rigid group still holds,
    /// which have not moved by themselves: one stands for a placement even where the design an
    /// earlier release updated has it elsewhere.
    fn lost(&self, occurrences: &[solidcraft_doc::Occurrence], grouped: &BTreeSet<u64>) -> Vec<&FilePlace> {
        let mut used: BTreeSet<u64> = BTreeSet::new();
        let mut left: Vec<&FilePlace> = self.places.iter().collect();
        for pass in 0..4 {
            left.retain(|p| {
                let found = occurrences.iter().find(|o| {
                    let named = p.name.as_deref().is_some_and(|n| n.trim() == o.name);
                    let there = same_placement(&p.at, &o.transform);
                    o.parent == p.parent
                        && !used.contains(&o.id)
                        && self.products.get(&o.component) == Some(&p.product)
                        && match pass {
                            0 => named && there,
                            1 => named,
                            2 => there,
                            _ => grouped.contains(&o.id),
                        }
                });
                found.is_none_or(|o| !used.insert(o.id))
            });
        }
        left
    }

    /// The places of `plan` that are placements the design deleted (`lost`), which are not made
    /// again. `comps` are the plan's components and `at` the places that made theirs. A place is
    /// known by the file's name for it, else by where it is, unless that name is another
    /// placement's.
    fn deleted(&self, mut lost: Vec<&FilePlace>, plan: &Plan, top: u64, comps: &[u64], at: &[Option<u64>]) -> BTreeSet<usize> {
        let new: Vec<Option<(u64, &String)>> = plan
            .places
            .iter()
            .map(|p| {
                let parent = p.parent.and_then(|q| comps.get(q).copied()).unwrap_or(top);
                comps.get(p.slot).and_then(|c| self.products.get(c)).map(|product| (parent, product))
            })
            .collect();
        // How many placements of a product in a component each name has, before and now.
        let mut was: BTreeMap<(u64, &String, Option<&String>), usize> = BTreeMap::new();
        for p in &self.places {
            *was.entry((p.parent, &p.product, p.name.as_ref())).or_default() += 1;
        }
        let mut now: BTreeMap<(u64, &String, Option<&String>), usize> = BTreeMap::new();
        for (p, key) in plan.places.iter().zip(&new) {
            if let Some((parent, product)) = *key {
                *now.entry((parent, product, p.name.as_ref())).or_default() += 1;
            }
        }
        let mut deleted: BTreeSet<usize> = BTreeSet::new();
        for pass in 0..3 {
            lost.retain(|d| {
                let name = (d.parent, &d.product, d.name.as_ref());
                let named_once = d.name.is_some() && was.get(&name) == Some(&1) && now.get(&name) == Some(&1);
                let found = plan.places.iter().zip(&new).zip(at).enumerate().find(|(k, ((p, key), a))| {
                    let there = same_placement(&d.at, &p.transform);
                    a.is_none()
                        && !deleted.contains(k)
                        && **key == Some((d.parent, &d.product))
                        && match pass {
                            0 => p.name == d.name && there,
                            1 => named_once && p.name == d.name,
                            _ => there && (p.name.is_none() || !was.contains_key(&(d.parent, &d.product, p.name.as_ref()))),
                        }
                });
                found.is_none_or(|(k, _)| !deleted.insert(k))
            });
        }
        deleted
    }

    /// The component `node`'s product became: the one holding its bodies or, for a product with
    /// none of its own, the one its parts' components sit in.
    fn component(doc: &Document, top: u64, old: &OldStep, node: &StepNode, depth: usize) -> Option<u64> {
        let below = |c: u64| c != top && doc.component_within(c, top);
        let own = node
            .bodies
            .iter()
            .filter(|b| !old.skip.contains(&(**b as u64)))
            .filter_map(|b| old.names.get(*b))
            .find_map(|name| doc.body_components.get(name).copied().filter(|c| below(*c)));
        if own.is_some() || !node.bodies.is_empty() || depth >= MAX_DEPTH {
            return own;
        }
        node.children.iter().find_map(|child| {
            let inner = Self::component(doc, top, old, child, depth + 1)?;
            doc.components.iter().find(|c| c.id == inner).map(|c| c.parent).filter(|c| below(*c))
        })
    }

    fn walk(&mut self, doc: &Document, top: u64, old: &OldStep, node: &StepNode, parent: u64, depth: usize) {
        if !has_bodies(node, 0) {
            return;
        }
        let product = node.name.trim().to_string();
        self.places.push(FilePlace { parent, product: product.clone(), at: node.transform, name: node.occurrence.clone() });
        let Some(component) = Self::component(doc, top, old, node, depth) else { return };
        let names = node.bodies.iter().filter(|b| !old.skip.contains(&(**b as u64))).filter_map(|b| old.names.get(*b));
        self.bodies.entry(component).or_default().extend(names.cloned());
        self.products.entry(component).or_insert(product);
        if depth < MAX_DEPTH {
            for child in &node.children {
                self.walk(doc, top, old, child, component, depth + 1);
            }
        }
    }
}

/// The body of a selected import's kept tree, which is pruned to it, and how many products deep
/// its own product is (the root: 1).
fn selected_body(node: &StepNode, depth: usize) -> Option<(usize, usize)> {
    if let Some(body) = node.bodies.first() {
        return Some((*body, depth));
    }
    if depth > MAX_DEPTH {
        return None;
    }
    node.children.iter().find_map(|child| selected_body(child, depth + 1))
}

/// Was `root` the import's own component when a selected import last read its file, that is, had
/// the file one root? The kept tree is pruned to the body's path, so the body says: it sits as
/// many components below `top` as its product is deep in a file of several roots, and one fewer
/// under a single root. `None` when the body says nothing (deleted, or moved out of the import).
fn selected_root_was_top(doc: &Document, top: u64, old: &OldStep, root: &StepNode) -> Option<bool> {
    let (body, depth) = selected_body(root, 1)?;
    if old.skip.contains(&(body as u64)) {
        return None;
    }
    let mut component = doc.body_components.get(old.names.get(body)?).copied().unwrap_or(top);
    let mut levels = 0;
    while component != top {
        component = doc.components.iter().find(|c| c.id == component)?.parent;
        levels += 1;
        if levels > MAX_DEPTH {
            return None;
        }
    }
    Some(levels < depth)
}

/// Does `plan` put slot `inner` somewhere below slot `outer`?
fn planned_below(plan: &Plan, outer: usize, inner: usize) -> bool {
    let mut seen = BTreeSet::new();
    let mut todo = vec![inner];
    while let Some(slot) = todo.pop() {
        for parent in plan.places.iter().filter(|p| p.slot == slot).filter_map(|p| p.parent) {
            if parent == outer {
                return true;
            }
            if seen.insert(parent) {
                todo.push(parent);
            }
        }
    }
    false
}

fn same_placement(a: &Mat, b: &Mat) -> bool {
    a.iter().flatten().zip(b.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-6)
}

/// Make the components and placements a linked STEP import made under `top` those a new insert
/// of the file read now (`imp`) would make, `built` being the feature's bodies now, by body
/// index. A part the file still has keeps its component and placements (and so its joints and
/// what the design says of it). A placement the design deleted, of a part that still has its
/// component, is not made again. Placements and parts the file no longer has are removed; a part
/// where the design has features, components or placements of its own stays, placed. Returns
/// what was removed or left, for warnings. A flattened import has no components: only its bodies
/// are placed as the file has them.
pub(crate) fn sync_step_structure(
    doc: &mut Document,
    top: u64,
    old: &OldStep,
    imp: &StepImport,
    selected: bool,
    built: &BTreeMap<usize, String>,
) -> Result<Vec<String>> {
    let mut made = Made::default();
    let roots: Vec<&StepNode> = old.tree.iter().filter(|n| has_bodies(n, 0)).collect();
    let nodes: Vec<&StepNode> = match roots.as_slice() {
        [root] if !selected || selected_root_was_top(doc, top, old, root).unwrap_or(imp.report.single_root) => root.children.iter().collect(),
        roots => roots.to_vec(),
    };
    for node in &nodes {
        made.walk(doc, top, old, node, top, 0);
    }
    if made.products.is_empty() {
        // No component holds a part: either the import made none, and is left as it is, or the
        // design deleted every one (which skips their bodies), and the file's parts come back.
        let mut below = Vec::new();
        for node in &nodes {
            collect_bodies(node, &mut below, 0);
        }
        if below.is_empty() || !below.iter().all(|b| old.skip.contains(b)) {
            return Ok(Vec::new());
        }
    }
    let plan = Plan::of(imp, selected);
    let grouped: BTreeSet<u64> = doc.rigid_group_of(top).map(|g| g.members.iter().copied().collect()).unwrap_or_default();
    let before: Vec<solidcraft_doc::Occurrence> = doc.occurrences.clone();
    let mut names = PlacementNames::new(&doc.occurrences);
    let mut comps: Vec<u64> = Vec::with_capacity(plan.slots.len());
    let mut taken: BTreeSet<u64> = BTreeSet::new();
    let mut claimed: BTreeSet<u64> = BTreeSet::new();
    let mut at: Vec<Option<u64>> = vec![None; plan.places.len()];
    // The components: the one the same product had, else a new one, placed by its first place.
    for (k, place) in plan.places.iter().enumerate() {
        if place.slot != comps.len() {
            continue;
        }
        let parent = place.parent.and_then(|p| comps.get(p).copied()).unwrap_or(top);
        let slot = plan.slots.get(place.slot).ok_or_else(|| EngineError::Other("import: component plan".into()))?;
        let product = slot.name.trim();
        let wanted: BTreeSet<&String> = plan.bodies.iter().filter(|(_, s, _)| *s == place.slot).filter_map(|(b, ..)| built.get(b)).collect();
        let shares = |c: u64| made.bodies.get(&c).is_some_and(|held| held.iter().any(|n| wanted.contains(n)));
        let sits_in = |c: u64| doc.components.iter().any(|x| x.id == c && x.parent == parent);
        let found = made
            .products
            .iter()
            .filter(|(c, was)| {
                // A translator's made-up name may be numbered anew: then the bodies say.
                !taken.contains(*c)
                    && (was.as_str() == product || (solidcraft_io::translator_name(product) && solidcraft_io::translator_name(was) && shares(**c)))
            })
            .map(|(c, _)| *c)
            .max_by_key(|c| (sits_in(*c), shares(*c), std::cmp::Reverse(*c)));
        let component = match found {
            Some(c) => {
                if let Some(x) = doc.components.iter_mut().find(|x| x.id == c) {
                    x.parent = parent;
                }
                c
            }
            None => {
                let holder =
                    solidcraft_io::translator_name(product).then(|| doc.components.iter().find(|c| c.id == parent).map(|c| c.name.clone())).flatten();
                let label = holder.as_deref().or(Some(product).filter(|n| !n.is_empty()));
                let c = doc.add_component(label, parent)?;
                seed_component_metadata(doc, c, &slot.metadata);
                let first = doc.occurrence_of(c).map(|o| o.id).ok_or_else(|| EngineError::Other("import: occurrence".into()))?;
                if let Some(o) = doc.occurrences.iter_mut().find(|o| o.id == first) {
                    o.transform = place.transform;
                    names.note(&o.name);
                    if let Some(name) = place.name.as_deref().and_then(|wanted| names.take(&o.name, wanted)) {
                        o.name = name;
                    }
                }
                if let Some(a) = at.get_mut(k) {
                    *a = Some(first);
                }
                claimed.insert(first);
                c
            }
        };
        taken.insert(component);
        comps.push(component);
    }
    // What the design deleted stays deleted: no occurrence is matched with it or made for it.
    let deleted = made.deleted(made.lost(&before, &grouped), &plan, top, &comps, &at);
    // The placements each place keeps: first those that are just where and what it says, then by
    // place alone, by name, and last any other the file had made.
    for pass in 0..4 {
        for (k, (place, a)) in plan.places.iter().zip(at.iter_mut()).enumerate() {
            if a.is_some() || deleted.contains(&k) {
                continue;
            }
            let parent = place.parent.and_then(|p| comps.get(p).copied()).unwrap_or(top);
            let Some(&component) = comps.get(place.slot) else { continue };
            let found = before.iter().find(|o| {
                let named = place.name.as_deref().is_some_and(|n| n.trim() == o.name);
                let there = same_placement(&place.transform, &o.transform);
                o.component == component
                    && !claimed.contains(&o.id)
                    // A part that moved into another sub-assembly is placed anew.
                    && o.parent == parent
                    && match pass {
                        0 => there && (named || place.name.is_none()),
                        // By place alone, never one the user moved there.
                        1 => there && made.as_filed(o),
                        2 => named,
                        _ => grouped.contains(&o.id) || made.as_filed(o),
                    }
            });
            if let Some(o) = found {
                claimed.insert(o.id);
                *a = Some(o.id);
            }
        }
    }
    let mut warnings = Vec::new();
    // Placements the file no longer has go before new ones are added: where the file now nests two
    // parts the other way round, the old placement would make the new one a component in itself.
    let ours = |c: u64| c == top || made.products.contains_key(&c);
    let slot_of = |c: u64| comps.iter().position(|x| *x == c);
    let reversed = |o: &solidcraft_doc::Occurrence| {
        slot_of(o.component).zip(slot_of(o.parent)).is_some_and(|(child, parent)| planned_below(&plan, child, parent))
    };
    let mut stale: BTreeSet<u64> = before
        .iter()
        .filter(|o| made.products.contains_key(&o.component) && ours(o.parent) && !claimed.contains(&o.id))
        .filter(|o| grouped.contains(&o.id) || made.as_filed(o) || reversed(o))
        .map(|o| o.id)
        .collect();
    // A part the file no longer has keeps a placement while it holds something of the design's
    // own, or nothing would show it.
    let dropped: BTreeSet<u64> = made.products.keys().copied().filter(|c| !taken.contains(c)).collect();
    let mut holding: BTreeSet<u64> = BTreeSet::new();
    loop {
        let more: Vec<u64> = dropped
            .iter()
            .copied()
            .filter(|c| !holding.contains(c))
            .filter(|c| {
                doc.features.iter().any(|f| f.component == *c)
                    || doc.components.iter().any(|x| x.parent == *c && (!dropped.contains(&x.id) || holding.contains(&x.id)))
                    || doc.occurrences.iter().any(|o| o.parent == *c && (!stale.contains(&o.id) || holding.contains(&o.component)))
            })
            .collect();
        if more.is_empty() {
            break;
        }
        holding.extend(more);
    }
    for c in &holding {
        if before.iter().any(|o| o.component == *c && !stale.contains(&o.id)) {
            continue;
        }
        if let Some(o) = before.iter().find(|o| o.component == *c) {
            stale.remove(&o.id);
        }
    }
    let joints: Vec<(u64, String)> = doc.assembly.joints.iter().map(|j| (j.id, j.name.clone())).collect();
    if !stale.is_empty() {
        let gone: Vec<&str> = before.iter().filter(|o| stale.contains(&o.id)).map(|o| o.name.as_str()).collect();
        warnings.push(format!("the linked file no longer has these placements, so they were removed: {}", gone.join(", ")));
        doc.remove_pattern_seeds(&stale)?;
        doc.remove_occurrences(&stale);
        names = PlacementNames::new(&doc.occurrences);
    }

    let mut new_members: Vec<u64> = Vec::new();
    for (k, (place, a)) in plan.places.iter().zip(&at).enumerate() {
        if deleted.contains(&k) {
            continue;
        }
        let parent = place.parent.and_then(|p| comps.get(p).copied()).unwrap_or(top);
        let Some(&component) = comps.get(place.slot) else { continue };
        match a {
            Some(id) if before.iter().any(|o| o.id == *id) => {
                // A placement the user moved stays where the user put it.
                let filed = before.iter().any(|o| o.id == *id && made.as_filed(o));
                if filed && let Some(o) = doc.occurrences.iter_mut().find(|o| o.id == *id) {
                    o.transform = place.transform;
                }
            }
            Some(id) => new_members.push(*id),
            None => {
                let id = doc.add_occurrence(component, parent, place.transform)?;
                if let Some(o) = doc.occurrences.iter_mut().find(|o| o.id == id) {
                    names.note(&o.name);
                    if let Some(name) = place.name.as_deref().and_then(|wanted| names.take(&o.name, wanted)) {
                        o.name = name;
                    }
                }
                new_members.push(id);
            }
        }
    }
    if let Some(group) = doc.assembly.rigid_groups.iter_mut().find(|g| g.component == top) {
        group.members.extend(new_members);
    }

    // Each body to its part's component, in that component's frame.
    let ownable = |doc: &Document, name: &str| doc.body_components.get(name).is_none_or(|c| ours(*c) || comps.contains(c));
    for (b, name) in built {
        if !ownable(&*doc, name) {
            continue;
        }
        match plan.bodies.iter().find(|(body, ..)| body == b).and_then(|(_, slot, offset)| Some((*comps.get(*slot)?, *offset))) {
            Some((component, offset)) => {
                doc.body_components.insert(name.clone(), component);
                if solidcraft_doc::is_identity(&offset) {
                    doc.body_offsets.remove(name);
                } else {
                    doc.body_offsets.insert(name.clone(), offset);
                }
            }
            None => {
                doc.body_components.remove(name);
                doc.body_offsets.remove(name);
            }
        }
    }
    let kept_names: BTreeSet<&String> = built.values().chain(doc.features.iter().flat_map(|f| f.body_names.iter())).collect();
    let gone: BTreeSet<String> = old.names.iter().filter(|n| !n.is_empty() && !kept_names.contains(n) && ownable(&*doc, n)).cloned().collect();
    doc.body_components.retain(|name, _| !gone.contains(name));
    doc.forget_bodies(&gone);

    // Parts the file no longer has, parts inside before what holds them.
    let mut dropped: Vec<u64> = dropped.into_iter().collect();
    let depth = |doc: &Document, mut c: u64| {
        let mut n = 0;
        while n <= MAX_DEPTH {
            let Some(x) = doc.components.iter().find(|x| x.id == c) else { break };
            c = x.parent;
            n += 1;
        }
        n
    };
    dropped.sort_by_key(|c| std::cmp::Reverse(depth(&*doc, *c)));
    let (mut removed, mut left) = (Vec::new(), Vec::new());
    for c in dropped {
        let Some(name) = doc.components.iter().find(|x| x.id == c).map(|x| x.name.clone()) else { continue };
        let used = doc.features.iter().any(|f| f.component == c)
            || doc.components.iter().any(|x| x.parent == c)
            || doc.occurrences.iter().any(|o| o.component == c || o.parent == c);
        if !used && doc.remove_component_tree(c).is_ok() {
            removed.push(name);
        } else {
            left.push(name);
        }
    }
    if !removed.is_empty() {
        warnings.push(format!("the linked file no longer has these parts, so their components were removed: {}", removed.join(", ")));
    }
    if !left.is_empty() {
        warnings.push(format!(
            "the linked file no longer has these parts; their components stay, without the linked bodies, because the design has features or placements of its own there: {}",
            left.join(", ")
        ));
    }
    let lost: Vec<&str> = joints.iter().filter(|(id, _)| !doc.assembly.joints.iter().any(|j| j.id == *id)).map(|(_, name)| name.as_str()).collect();
    if !lost.is_empty() {
        warnings.push(format!("joints on removed placements were removed: {}", lost.join(", ")));
    }
    Ok(warnings)
}
