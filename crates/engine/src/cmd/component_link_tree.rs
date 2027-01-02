//! A linked design's own components, kept as components of the design that links it (#5526).
//!
//! Insert Design used to put every body of the linked design into the one linked component, so
//! a linked assembly came in as one part: its parts could not be told apart, counted in a bill
//! of materials or joined to on their own. A link now keeps the linked design's components and
//! their placements below the linked component ([`LinkTree`]), as an imported STEP assembly
//! keeps the file's (`file_import`). The link's one Import feature still builds every body. Each
//! body belongs to the component that stands for its own in the linked design, and a part placed
//! several times is one component with a placement for each. The placements are the linked
//! design's as it was saved, with the poses it has for the flexible subassemblies inside it.
//!
//! An occurrence of the subassembly is rigid unless made flexible: it moves as one. Its
//! components follow the linked component as any occurrence no joint places does, and no
//! command moves one on its own, so they need no joint and cost the solver nothing, however
//! many they are. A joint of this design made to one of them is on the subassembly's occurrence
//! for the solver (`solidcraft_doc::joints::placed`), so the whole of it moves.
//!
//! Each occurrence of the linked component can be made flexible on its own ([`Keep`]). The
//! linked design's own joints are then joints here too, once for each flexible occurrence, on
//! that occurrence's own copy of the occurrences inside it (#1516), so two occurrences of one
//! subassembly can stand in different poses. The joints stay the linked design's (Update Links
//! writes them again); where they stand is this design's. The joints the linked design has for
//! the flexible occurrences inside it come with its own, level after level: a mechanism any
//! number of levels down moves from here when every occurrence on the way to it is flexible. The occurrences kept for the design
//! stay where it was saved with them, which is what a rigid occurrence shows.
//!
//! [`sync`] makes that tree, and makes it follow the linked design again on Update Links and
//! Relink Source. What the linked design still has keeps its component and placements here, so
//! what refers to them (a joint to a part of the subassembly, a hidden placement) stays.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use solidcraft_doc::ids::ObjectId;
use solidcraft_doc::joints::{Coupling, Joint, JointOrigin, MotionLink, Size, SolvedSide};
use solidcraft_doc::{BrowserEntry, BrowserGroup, Document, LinkFolder, LinkTree, MAX_GROUP_NESTING, Mat, Metadata, ModelState, PhysicalOverride};

use crate::{EngineError, Result, Session};

/// One of the linked design's components, as that design has it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct SourceComponent {
    pub id: u64,
    pub name: String,
    /// The component it was made in (0: the design itself).
    pub parent: u64,
    pub metadata: Metadata,
    pub properties: BTreeMap<String, String>,
    /// What robot exports use in place of the mass of its bodies.
    pub physical_override: Option<PhysicalOverride>,
}

/// One of the linked design's placements.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct SourceOccurrence {
    pub id: u64,
    pub component: u64,
    /// The component it sits in (0: the design itself).
    pub parent: u64,
    pub transform: Mat,
    /// How it counts in the design's bill of materials, in place of its component's type.
    pub bom_type: Option<solidcraft_doc::BomType>,
}

/// One of the folders the linked design keeps placements in.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct SourceFolder {
    pub id: ObjectId,
    /// The component whose placements it holds (0: the design itself).
    pub component: u64,
    pub parent: Option<ObjectId>,
    pub name: String,
    /// The placements directly in it, in its order.
    pub items: Vec<u64>,
}

/// Why one side of a linked design's joint could not be carried.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SideProblem {
    NotFound,
    SecondPlace,
}

/// Why a linked design's joint cannot be carried into a flexible occurrence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum UncarriedReason {
    BothSidesMoveAsOne,
    SideA(SideProblem),
    SideB(SideProblem),
    BothSides(SideProblem, SideProblem),
}

impl UncarriedReason {
    fn description(self) -> &'static str {
        match self {
            Self::BothSidesMoveAsOne => "both sides are on what moves as one",
            Self::SideA(SideProblem::NotFound) => "side a can't be found",
            Self::SideB(SideProblem::NotFound) => "side b can't be found",
            Self::BothSides(SideProblem::NotFound, SideProblem::NotFound) => "both sides can't be found",
            Self::SideA(SideProblem::SecondPlace) => "side a is on a second place of what a flexible occurrence's joints move",
            Self::SideB(SideProblem::SecondPlace) => "side b is on a second place of what a flexible occurrence's joints move",
            Self::BothSides(SideProblem::SecondPlace, SideProblem::SecondPlace) => {
                "both sides are on a second place of what a flexible occurrence's joints move"
            }
            Self::BothSides(SideProblem::NotFound, SideProblem::SecondPlace) => {
                "side a can't be found; side b is on a second place of what a flexible occurrence's joints move"
            }
            Self::BothSides(SideProblem::SecondPlace, SideProblem::NotFound) => {
                "side a is on a second place of what a flexible occurrence's joints move; side b can't be found"
            }
        }
    }
}

/// A joint of the linked design that a flexible link cannot carry, with its exact reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct UncarriedJoint {
    pub id: u64,
    pub name: String,
    pub reason: UncarriedReason,
}

/// The structure of a linked design: the components it places, where, and which of them each
/// linked body belongs to.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct SourceTree {
    /// The components the design places, at any depth.
    pub components: Vec<SourceComponent>,
    /// Placed components with a suppressed feature, including those in nested links.
    pub suppressing: BTreeSet<u64>,
    /// Their placements.
    pub occurrences: Vec<SourceOccurrence>,
    /// For each body the link's Import feature reads, in the file's order: the component of the
    /// linked design it belongs to (0: the design itself), and the inverse of that component's
    /// first placement in the design, which takes the body from where the feature builds it (in
    /// the design's frame) into the component's (`Document::body_offsets`).
    pub bodies: Vec<(u64, Mat)>,
    /// The same ownership and component-frame offset for each mesh body the link's Mesh Import
    /// feature holds, in the order that feature builds them (#25326).
    pub mesh_bodies: Vec<(u64, Mat)>,
    /// The design's joints as a flexible link carries them ([`Self::with_joints`]); their ids
    /// and their sides' occurrences are the design's (0: the design itself).
    pub joints: Vec<Joint>,
    /// The motion links between those joints, by the design's joint ids.
    pub links: Vec<MotionLink>,
    /// The placements the design's own solve holds still (its grounded ones).
    pub fixed: Vec<u64>,
    /// The poses the design has for the flexible subassemblies inside it, by its own occurrence
    /// ids: the occurrence a pose is for, the flexible occurrences inside that one which the
    /// copy is under, the occurrence inside, and that one's transform.
    pub poses: Vec<(u64, Vec<u64>, u64, Mat)>,
    /// The design's occurrences that are flexible in it, at any depth ([`Self::with_joints`]):
    /// a link's flexible occurrence has a copy of what is inside each of them.
    pub nested: Vec<u64>,
    /// The design's joints that a flexible link cannot carry, each with its id, name, and reason.
    pub uncarried: Vec<UncarriedJoint>,
    /// The placements the design shows hidden, as paths of its own occurrence ids: a new link
    /// hides them here too (#29358).
    pub hidden: Vec<Vec<u64>>,
    /// The folders of those placements, each after the folder that holds it (#43918).
    pub folders: Vec<SourceFolder>,
}

/// How a link is to keep its linked design, as a command asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Keep {
    /// The design's components are components inside the linked one. Without, every body is in
    /// the linked component itself: nothing of the design's structure.
    pub structure: bool,
    /// Flexible (the design's joints move its parts here) or rigid (they stay where the design
    /// was saved with them), for [`Self::occurrence`]. `None`: each occurrence as it is.
    pub flexible: Option<bool>,
    /// The occurrence of the linked component `flexible` is for. `None`: every one.
    pub occurrence: Option<u64>,
}

impl Keep {
    /// The design's components kept, each occurrence rigid or flexible as it is.
    pub(super) const STRUCTURE: Keep = Keep { structure: true, flexible: None, occurrence: None };

    /// Every body in the linked component itself, as a link was before links kept components.
    pub(super) const ONE_COMPONENT: Keep = Keep { structure: false, flexible: None, occurrence: None };

    /// As a link with this record keeps its design now.
    pub(super) fn of(tree: Option<&LinkTree>) -> Keep {
        Keep { structure: tree.is_some(), ..Keep::STRUCTURE }
    }

    /// Whether the design's components are kept.
    pub(super) fn structure(self) -> bool {
        self.structure
    }

    /// The occurrences of linked component `top` that are flexible once this is done.
    pub(super) fn flexible_in(self, d: &Document, top: u64) -> BTreeSet<u64> {
        if !self.structure {
            return BTreeSet::new();
        }
        let all: BTreeSet<u64> = d.occurrences.iter().filter(|o| o.component == top).map(|o| o.id).collect();
        let tree = d.links.get(&top).and_then(|link| link.tree.as_ref());
        let mut set: BTreeSet<u64> = tree.map(|tree| tree.flexible.keys().copied().filter(|o| all.contains(o)).collect()).unwrap_or_default();
        match (self.flexible, self.occurrence) {
            (None, _) => {}
            (Some(true), None) => set = all,
            (Some(false), None) => set.clear(),
            (Some(true), Some(o)) if all.contains(&o) => {
                set.insert(o);
            }
            (Some(_), Some(o)) => {
                set.remove(&o);
            }
        }
        set
    }
}

impl SourceTree {
    /// One warning for each joint that a flexible occurrence of linked component `top` can't have.
    fn uncarried_warnings(&self, top_name: &str, top: u64) -> Vec<String> {
        let line =
            |j: &UncarriedJoint| format!("{top_name} (component {top}): joint {} (id {}) is not carried: {}", j.name, j.id, j.reason.description());
        self.uncarried.iter().map(line).collect()
    }

    /// The components `doc` places and their placements, found from the design down: a
    /// component nothing places is not part of what the design shows. `bodies` is left empty.
    pub(super) fn of(doc: &Document) -> SourceTree {
        let mut inside: BTreeMap<u64, Vec<&solidcraft_doc::Occurrence>> = BTreeMap::new();
        for o in &doc.occurrences {
            inside.entry(o.parent).or_default().push(o);
        }
        let by_id: BTreeMap<u64, &solidcraft_doc::Component> = doc.components.iter().map(|c| (c.id, c)).collect();
        let mut tree = SourceTree::default();
        let (mut components, mut occurrences) = (BTreeSet::new(), BTreeSet::new());
        let mut queue = VecDeque::from([0u64]);
        while let Some(parent) = queue.pop_front() {
            for o in inside.get(&parent).into_iter().flatten() {
                let Some(c) = by_id.get(&o.component).filter(|c| c.id != 0) else { continue };
                // A design file is not trusted: an id used twice stands for one placement.
                if !occurrences.insert(o.id) {
                    continue;
                }
                tree.occurrences.push(SourceOccurrence { id: o.id, component: c.id, parent, transform: o.transform, bom_type: o.bom_type });
                if components.insert(c.id) {
                    tree.components.push(SourceComponent {
                        id: c.id,
                        name: c.name.clone(),
                        parent: c.parent,
                        metadata: c.metadata.clone(),
                        properties: c.properties.clone(),
                        // A design file is not trusted: numbers no command takes are no override.
                        physical_override: c.physical_override.filter(PhysicalOverride::is_sane),
                    });
                    queue.push_back(c.id);
                }
            }
        }
        tree.suppressing = solidcraft_doc::bom::suppressing_components(doc).filter(|id| components.contains(id)).collect();
        // In the design's own order: an occurrence inside a component is reached through that
        // component's first occurrence, which is to be the same one here as there.
        let mut order: HashMap<u64, usize> = HashMap::new();
        for (at, o) in doc.occurrences.iter().enumerate() {
            order.entry(o.id).or_insert(at);
        }
        tree.occurrences.sort_by_key(|o| order.get(&o.id).copied().unwrap_or(usize::MAX));
        // The linking design has none of these parameters.
        doc.settle_part_properties(tree.components.iter_mut().map(|c| &mut c.metadata));
        tree.poses = doc
            .assembly
            .poses
            .iter()
            .filter(|p| {
                occurrences.contains(&p.occurrence) && occurrences.contains(&p.inner) && p.through.iter().all(|under| occurrences.contains(under))
            })
            .map(|p| (p.occurrence, p.through.clone(), p.inner, p.transform))
            .collect();
        tree.folders = SourceTree::folders_of(doc, &components, &tree.occurrences);
        tree
    }

    /// The folders of `doc` that hold placements of the design or of a placed component, from
    /// the top level down. A design file is not trusted: a folder whose holders loop, run too
    /// deep or are missing is left out.
    fn folders_of(doc: &Document, components: &BTreeSet<u64>, occurrences: &[SourceOccurrence]) -> Vec<SourceFolder> {
        if components.is_empty() {
            return Vec::new();
        }
        let mut inside: BTreeMap<(u64, Option<ObjectId>), Vec<&BrowserGroup>> = BTreeMap::new();
        for g in &doc.browser_groups {
            if g.folder == "components" && (g.component == 0 || components.contains(&g.component)) {
                inside.entry((g.component, g.parent)).or_default().push(g);
            }
        }
        if inside.is_empty() {
            return Vec::new();
        }
        let placed_in: HashMap<u64, u64> = occurrences.iter().map(|o| (o.id, o.parent)).collect();
        let mut queue: VecDeque<(&BrowserGroup, usize)> =
            inside.iter().filter(|((_, parent), _)| parent.is_none()).flat_map(|(_, groups)| groups.iter().map(|g| (*g, 1))).collect();
        let mut seen = BTreeSet::new();
        let mut listed = HashSet::new();
        let mut folders = Vec::new();
        while let Some((g, level)) = queue.pop_front() {
            if level > MAX_GROUP_NESTING || folders.len() >= MAX_KEPT_COMPONENTS || !seen.insert(g.id) {
                continue;
            }
            folders.push(SourceFolder {
                id: g.id,
                component: g.component,
                parent: g.parent,
                name: g.name.chars().take(128).collect(),
                items: g
                    .item_keys()
                    .filter_map(|key| key.parse().ok())
                    .filter(|occurrence| placed_in.get(occurrence) == Some(&g.component) && listed.insert(*occurrence))
                    .collect(),
            });
            queue.extend(inside.get(&(g.component, Some(g.id))).into_iter().flatten().map(|child| (*child, level + 1)));
        }
        folders
    }

    /// Whether the design has components to keep: without any, its bodies are the linked
    /// component's own.
    pub(super) fn is_empty(&self) -> bool {
        self.components.is_empty()
    }

    /// With the design's joints, for a link that has a flexible occurrence. Each side is a
    /// frame on what the design's own solve moves for it ([`Document::sides_as_solved`]), and
    /// each number what its expression comes to, so the joint needs none of the design's faces,
    /// sketches or parameters where it is carried to. The joints the design has for the
    /// flexible occurrences inside it are carried with its own: their sides are on those
    /// occurrences' copies (`{occurrence, inside}`). A motion link between two of them keeps
    /// the ratio last worked out; a cam, whose table follows a sketch of the design, is not
    /// carried.
    pub(super) fn with_joints(mut self, doc: &Document, st: &ModelState) -> SourceTree {
        let placed: BTreeSet<u64> = self.occurrences.iter().map(|o| o.id).collect();
        let known = |o: &JointOrigin| (o.occurrence == 0 || placed.contains(&o.occurrence)) && o.inside.iter().all(|id| placed.contains(id));
        // A design file is not trusted: an id used twice stands for one joint.
        let mut seen = BTreeSet::new();
        let joints: Vec<&Joint> = doc.assembly.joints.iter().take(solidcraft_doc::joints::MAX_JOINTS).filter(|j| seen.insert(j.id)).collect();
        let sides: Vec<&JointOrigin> = joints.iter().flat_map(|j| [&j.a, &j.b]).collect();
        let solved = doc.sides_as_solved_with_reason(st, &sides);
        for (k, j) in joints.iter().enumerate() {
            let side = |at: usize| match solved.get(at) {
                Some(SolvedSide::Resolved(o)) if known(o) => Ok(o.clone()),
                Some(SolvedSide::Elsewhere) => Err(SideProblem::SecondPlace),
                _ => Err(SideProblem::NotFound),
            };
            let reason = match (side(2 * k), side(2 * k + 1)) {
                // Both sides on what moves as one: nothing for the joint to move here.
                (Ok(a), Ok(b)) if a.occurrence == b.occurrence && a.inside == b.inside => Some(UncarriedReason::BothSidesMoveAsOne),
                (Ok(a), Ok(b)) => {
                    // A side read as a frame is no datum plane or axis any more, which is what
                    // `flip` counts from: it turns with that, so the joint does what it did.
                    let flip = j.flip != solidcraft_doc::joints::both_datums(&j.a.snap, &j.b.snap);
                    // What Capture Position saved in the linked design is that design's: here
                    // a joint has none until this design captures its own.
                    self.joints.push(Joint { a, b, flip, exprs: Default::default(), captured: None, ..(*j).clone() });
                    None
                }
                (Err(a), Ok(_)) => Some(UncarriedReason::SideA(a)),
                (Ok(_), Err(b)) => Some(UncarriedReason::SideB(b)),
                (Err(a), Err(b)) => Some(UncarriedReason::BothSides(a, b)),
            };
            if let Some(reason) = reason {
                self.uncarried.push(UncarriedJoint { id: j.id, name: j.name.clone(), reason });
            }
        }
        self.nested = doc.flexible_at_any_depth().into_iter().filter(|o| placed.contains(o)).collect();
        let carried: BTreeSet<u64> = self.joints.iter().map(|j| j.id).collect();
        for l in &doc.assembly.links {
            if !carried.contains(&l.a) || !carried.contains(&l.b) {
                continue;
            }
            // What a ratio or a cam's table is worked out from is the linked design's geometry,
            // so both are carried as that design last worked them out, and Update Links reads
            // them again. A cam keeps its table and says that it is one. An offset's expression
            // names that design's parameters, so the offset is carried as a number, like the
            // joints' expressions are.
            let cam = l.is_cam();
            self.links.push(MotionLink {
                coupling: None,
                lift: if cam { l.lift.clone() } else { Vec::new() },
                carried_cam: cam,
                offset_expr: None,
                ..l.clone()
            });
        }
        self.fixed = solidcraft_doc::joints::solve(doc, st).fixed.iter().copied().filter(|o| placed.contains(o)).collect();
        self
    }
}

/// What [`sync`] found and did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Synced {
    /// Something in this design changed.
    pub changed: bool,
    /// The components the link now keeps below the linked one.
    pub components: usize,
    /// The joints of the linked design that each of its flexible occurrences has.
    pub joints: usize,
}

/// What [`sync_doc`] found and changed on a [`Document`] before any refresh runs.
#[derive(Clone, Debug, Default)]
pub(super) struct SyncedDoc {
    pub synced: Synced,
    /// Joints removed from the document, whose ids must be pruned from `visibility.hidden_joints`.
    pub gone_joints: BTreeSet<u64>,
    /// Whether the document changes require a model/assembly refresh (`false` only when the link
    /// has no kept structure and at most its empty `LinkTree` marker changed).
    pub needs_refresh: bool,
}

/// Positions in the linking design while one link is updated. Components are only appended
/// until the ones lost from the link are removed. Read the parents from the design itself:
/// repairing one chain can put the next component back under the link.
struct ComponentIndex {
    first: HashMap<u64, usize>,
}

impl ComponentIndex {
    fn of(d: &Document) -> Self {
        let mut first = HashMap::with_capacity(d.components.len());
        for (at, c) in d.components.iter().enumerate() {
            first.entry(c.id).or_insert(at);
        }
        Self { first }
    }

    fn within(&self, d: &Document, id: u64, top: u64) -> bool {
        solidcraft_doc::created_within(id, top, |c| self.first.get(&c).and_then(|at| d.components.get(*at)).map(|x| x.parent))
    }

    fn any(&self, d: &Document, id: u64, test: impl Fn(&solidcraft_doc::Component) -> bool) -> bool {
        // A corrupt design can use an id twice. Changes are made on the first, but either
        // component can say that a name or parent differs.
        if self.first.len() != d.components.len() {
            return d.components.iter().any(|x| x.id == id && test(x));
        }
        self.first.get(&id).and_then(|at| d.components.get(*at)).is_some_and(test)
    }
}

/// Rename the component at `at` as `component.rename` does: its placements still named after it
/// ("Old:2") follow, and a name another placement of this design has already is not taken twice.
fn rename(d: &mut Document, at: usize, name: &str) {
    let Some(c) = d.components.get_mut(at) else { return };
    let id = c.id;
    let old = std::mem::replace(&mut c.name, name.to_string());
    crate::cmd::component::rename_placements(d, id, &old, name);
}

/// The most components and occurrences of a linked design that a link keeps as a subassembly.
/// A linked design is not trusted, and each of them is work here at every Update Links.
const MAX_KEPT_COMPONENTS: usize = 5_000;
const MAX_KEPT_OCCURRENCES: usize = 20_000;
/// The longest name of a component or joint of a linked design that a link takes, in bytes: a
/// name is written again here for every occurrence it is made for.
const MAX_KEPT_NAME: usize = 512;

/// Names for the occurrences a link makes, as `Document::add_occurrence` gives them
/// (`<component>:<number>`), with the names in use looked up in a set. That function searches
/// the design for every number it tries, which a linked design with thousands of components of
/// one name would turn into their cube.
struct OccurrenceNames {
    taken: HashSet<String>,
    /// The number to try next, by the component's name.
    next: HashMap<String, usize>,
}

impl OccurrenceNames {
    fn of(d: &Document) -> Self {
        OccurrenceNames { taken: d.occurrences.iter().map(|o| o.name.clone()).collect(), next: HashMap::new() }
    }

    /// A name for one more occurrence of the component named `component`, of which the design
    /// has `placed` already.
    fn next(&mut self, component: &str, placed: usize) -> String {
        let mut k = self.next.get(component).copied().unwrap_or(1).max(placed.saturating_add(1));
        for _ in 0..=self.taken.len() {
            let name = format!("{component}:{k}");
            k = k.saturating_add(1);
            if self.taken.insert(name.clone()) {
                self.next.insert(component.to_string(), k);
                return name;
            }
        }
        format!("{component}:{k}")
    }
}

/// Whether the linked design's components place each other in a ring: such a design shows
/// nothing sound, and a link must not make its ring here.
fn rings(source: &SourceTree) -> bool {
    let mut inside: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for o in &source.occurrences {
        inside.entry(o.parent).or_default().push(o.component);
    }
    // Every component is reached from the design; one that comes back to itself rings.
    let (mut done, mut open) = (BTreeSet::new(), BTreeSet::new());
    let mut stack: Vec<(u64, usize)> = vec![(0, 0)];
    open.insert(0);
    while let Some((component, at)) = stack.pop() {
        let Some(next) = inside.get(&component).and_then(|children| children.get(at)).copied() else {
            open.remove(&component);
            done.insert(component);
            continue;
        };
        stack.push((component, at + 1));
        if open.contains(&next) {
            return true;
        }
        if !done.contains(&next) && open.insert(next) {
            stack.push((next, 0));
        }
    }
    false
}

/// Whether `source` has more components or occurrences than a link keeps.
pub(super) fn too_large(source: &SourceTree) -> bool {
    source.components.len() > MAX_KEPT_COMPONENTS || source.occurrences.len() > MAX_KEPT_OCCURRENCES
}

/// Whether [`sync_doc`] is guaranteed to make no changes and succeed for `top` (a flat link
/// with no components or joints before or after, whose `LinkTree` marker already matches `keep`),
/// so a batch caller can avoid cloning `Document` when every queued link is a no-op.
pub(super) fn is_noop_empty(doc: &Document, top: u64, source: &SourceTree, keep: Keep) -> bool {
    if !source.is_empty()
        || !source.occurrences.is_empty()
        || !source.joints.is_empty()
        || doc.assembly.joints.len() > solidcraft_doc::joints::MAX_JOINTS
        || doc.components.len() > 10_000
        || doc.occurrences.len() > 100_000
    {
        return false;
    }
    let Some(link) = doc.links.get(&top) else { return false };
    let nothing_kept = link.tree.as_ref().is_none_or(|kept| kept.components.is_empty() && kept.occurrences.is_empty() && kept.flexible.is_empty());
    let target = keep.structure().then(LinkTree::default);
    nothing_kept && link.tree == target
}

/// Whether `doc` can take `source` for its linked component `top`, kept as `keep` says: an error
/// says why not. Asked before a command changes anything of the link, and again by [`sync_doc`],
/// so a link is changed as a whole or not at all.
pub(super) fn fits_doc(doc: &Document, top: u64, source: &SourceTree, keep: Keep) -> Result<()> {
    let top_name = doc.components.iter().find(|c| c.id == top).map(|c| c.name.clone()).unwrap_or_default();
    admit(&top_name, source)?;
    let kept = doc.links.get(&top).and_then(|link| link.tree.as_ref());
    // Each flexible occurrence gets every joint the design has to carry.
    let flexible = if source.joints.is_empty() { 0 } else { keep.flexible_in(doc, top).len() };
    let recorded: BTreeSet<u64> = kept.iter().flat_map(|tree| tree.flexible.values()).flat_map(|joints| joints.values().copied()).collect();
    let others = doc.assembly.joints.iter().filter(|j| !recorded.contains(&j.id)).count();
    if others.saturating_add(flexible.saturating_mul(source.joints.len())) > solidcraft_doc::joints::MAX_JOINTS {
        return Err(EngineError::Other(format!(
            "{top_name}: {flexible} flexible occurrences with the {} joints of the linked design each are more joints than a design holds ({}): make fewer occurrences flexible",
            source.joints.len(),
            solidcraft_doc::joints::MAX_JOINTS
        )));
    }
    // A component the design no longer has goes, with every feature in it. A feature made
    // here in one is this design's work: it is not removed with the component.
    let still: BTreeSet<u64> = source.components.iter().map(|c| c.id).collect();
    let gone: BTreeSet<u64> =
        kept.iter().flat_map(|tree| tree.components.iter()).filter(|(design, _)| !still.contains(design)).map(|(_, here)| *here).collect();
    if !gone.is_empty() {
        let lost = doc.components_within(&gone);
        let made_here: Vec<&str> = doc.features.iter().filter(|f| lost.contains(&f.component)).map(|f| f.name.as_str()).take(4).collect();
        if !made_here.is_empty() {
            let more = if made_here.len() > 3 { " and more" } else { "" };
            let named = made_here.iter().take(3).map(|name| format!("`{name}`")).collect::<Vec<_>>().join(", ");
            return Err(EngineError::Other(format!(
                "{top_name}: the linked design no longer has a component that holds features made in this design ({named}{more}): move or delete them, then update again"
            )));
        }
        // A body moved out of such a component, or into it, is recorded in the timeline: the
        // component can't go while that record names it.
        let moved = |f: &solidcraft_doc::Feature| matches!(&f.kind, solidcraft_doc::FeatureKind::BodyTransfer { from, to, .. } if lost.contains(from) || lost.contains(to));
        if let Some(transfer) = doc.features.iter().find(|f| !lost.contains(&f.component) && moved(f)) {
            return Err(EngineError::Other(format!(
                "{top_name}: the linked design no longer has a component that `{}` moved a body out of or into: delete that step from the timeline, then update again",
                transfer.name
            )));
        }
    }
    // Room for what the design has gained.
    let (has_components, has_occurrences) = (kept.map_or(0, |tree| tree.components.len()), kept.map_or(0, |tree| tree.occurrences.len()));
    if doc.components.len().saturating_add(source.components.len().saturating_sub(has_components)) > 10_000
        || doc.occurrences.len().saturating_add(source.occurrences.len().saturating_sub(has_occurrences)) > 100_000
    {
        return Err(EngineError::Other(format!(
            "{top_name}: this design has no room for the linked design's components (10000 components, 100000 occurrences)"
        )));
    }
    Ok(())
}

/// Whether this design can take `source` for its linked component `top`, kept as `keep` says:
/// an error says why not. Asked before a command changes anything of the link, and again by
/// [`sync`], so a link is changed as a whole or not at all.
pub(super) fn fits(s: &Session, top: u64, source: &SourceTree, keep: Keep) -> Result<()> {
    fits_doc(&s.doc, top, source, keep)
}

/// Whether a link can keep `source` as a subassembly, whatever design links it: an error says
/// why not ([`fits`] asks this first).
pub(super) fn admit(top_name: &str, source: &SourceTree) -> Result<()> {
    if too_large(source) {
        return Err(EngineError::Other(format!(
            "{top_name}: the linked design has more components than a link keeps ({MAX_KEPT_COMPONENTS} components, {MAX_KEPT_OCCURRENCES} occurrences): link it with `structure: false`"
        )));
    }
    if source.components.iter().any(|c| c.name.len() > MAX_KEPT_NAME) || source.joints.iter().any(|j| j.name.len() > MAX_KEPT_NAME) {
        return Err(EngineError::Other(format!(
            "{top_name}: a component or a joint of the linked design has a name longer than {MAX_KEPT_NAME} bytes"
        )));
    }
    if rings(source) {
        return Err(EngineError::Other(format!("{top_name}: a component of the linked design contains itself")));
    }
    if source.occurrences.iter().any(|o| !solidcraft_doc::is_placement(&o.transform)) {
        return Err(EngineError::Other(format!("{top_name}: an occurrence in the linked design is not placed by a rigid motion within 1e9 mm")));
    }
    Ok(())
}

/// Kept measurements of parts in the occurrences `moved` inside linked component `top` take the
/// way down to them as it is now, where there was one way before and there is one now.
/// `moved_parents` has each one's place in the list, the component it was in and the one it is in.
/// The list has the occurrences gained and still those that go: the ways before are through those
/// that `was` there, the ways now through those `placed`. With several ways, or in a component with
/// more placements than are looked through, where one more way can be out of sight, which of the
/// placements was measured can't be told: the measurement keeps its way, which is no longer there,
/// and is lost.
pub(super) fn reroute_measurements(
    d: &mut Document,
    top: u64,
    moved: &BTreeSet<u64>,
    moved_parents: &[(usize, u64, u64)],
    was: &BTreeSet<u64>,
    placed: &BTreeSet<u64>,
) {
    if !d.measurements.iter().flat_map(|m| &m.items).any(|item| item.path.iter().any(|id| moved.contains(id))) {
        return;
    }
    let ways = |d: &Document, without: &BTreeSet<u64>| {
        let mut ways: BTreeMap<u64, Option<Vec<u64>>> = BTreeMap::new();
        for (_, path, _) in d.all_placements_within(top)? {
            if path.iter().any(|id| without.contains(id)) {
                continue;
            }
            if let Some(id) = path.last().copied().filter(|id| moved.contains(id)) {
                ways.entry(id).and_modify(|way| *way = None).or_insert(Some(path));
            }
        }
        Some(ways)
    };
    let now = ways(d, &(was - placed));
    let place = |d: &mut Document, old: bool| {
        for &(at, before, after) in moved_parents {
            if let Some(o) = d.occurrences.get_mut(at) {
                o.parent = if old { before } else { after };
            }
        }
    };
    place(d, true);
    let before = ways(d, &(placed - was));
    place(d, false);
    let (Some(before), Some(now)) = (before, now) else { return };
    for item in d.measurements.iter_mut().flat_map(|m| m.items.iter_mut()) {
        let Some(last) = item.path.iter().rposition(|id| moved.contains(id)) else { continue };
        let Some((down, below)) = item.path.split_at_checked(last + 1) else { continue };
        let Some((Some(Some(was)), Some(Some(is)))) = down.last().map(|id| (before.get(id), now.get(id))) else { continue };
        let Some(above) = down.strip_suffix(was.as_slice()) else { continue };
        item.path = above.iter().chain(is).chain(below).copied().collect();
    }
}

/// The way from linked component `top` down to occurrence `inner`: the occurrences from the one
/// placed in `top` to `inner`, each placed in the component of the one before. A component on
/// the way is reached through the occurrence of it among `named`, when there is one, else
/// through its first occurrence, which is the way a joint of the linked design reaches it
/// (`solidcraft_doc::joints::placed`). `at` has each occurrence's component and parent, and
/// `first` each component's first occurrence. `None` when `inner` is not inside `top`.
fn way_down(top: u64, at: &HashMap<u64, (u64, u64)>, first: &HashMap<u64, u64>, named: &[u64], inner: u64) -> Option<Vec<u64>> {
    let mut way = Vec::new();
    let mut cur = inner;
    for _ in 0..=solidcraft_doc::MAX_PLACEMENT_DEPTH {
        let (_, parent) = *at.get(&cur)?;
        way.push(cur);
        if parent == top {
            way.reverse();
            return Some(way);
        }
        let through = named.iter().copied().find(|id| at.get(id).is_some_and(|(component, _)| *component == parent));
        cur = match through {
            Some(id) => id,
            None => *first.get(&parent).filter(|_| parent != 0)?,
        };
    }
    None
}

/// Mutate `d` in place so linked component `top` keeps the structure of `source` (see [`sync`]),
/// without refreshing `Session`. Batch callers such as `component.update_links` call this across
/// all structured links on one cloned `Document`, then commit and refresh once.
///
/// Without `take_overrides` the components the link already keeps stay with the mass override they
/// have, and a link with no record of it stays so, for Update Links to read: opening a design has
/// no undo step, so it must not change what the design weighs.
#[allow(clippy::too_many_arguments)]
pub(super) fn sync_doc(
    d: &mut Document,
    state: &ModelState,
    top: u64,
    feature: u64,
    source: &SourceTree,
    keep: Keep,
    as_it_was: Option<&ModelState>,
    take_overrides: bool,
    warnings: &mut Vec<String>,
) -> Result<SyncedDoc> {
    sync_doc_inner(d, Some(state), top, feature, source, keep, as_it_was, take_overrides, &[], warnings)
}

/// Sync a structured link's component tree, occurrences, and body assignments onto `d` before
/// evaluation (used by `read_left_out_bodies` when opening a design saved with
/// `linked_bodies: false` so bodies or components added to a nested linked part reach every
/// reused placement, #29575).
pub(super) fn sync_doc_before_eval(
    d: &mut Document,
    top: u64,
    feature: u64,
    source: &SourceTree,
    keep: Keep,
    removed: &[String],
    warnings: &mut Vec<String>,
) -> Result<SyncedDoc> {
    sync_doc_inner(d, None, top, feature, source, keep, None, false, removed, warnings)
}

#[allow(clippy::too_many_arguments)]
fn sync_doc_inner(
    d: &mut Document,
    state: Option<&ModelState>,
    top: u64,
    feature: u64,
    source: &SourceTree,
    keep: Keep,
    as_it_was: Option<&ModelState>,
    take_overrides: bool,
    removed: &[String],
    warnings: &mut Vec<String>,
) -> Result<SyncedDoc> {
    let top_name = d.components.iter().find(|c| c.id == top).map(|c| c.name.clone()).unwrap_or_default();
    let fail = |e: solidcraft_doc::DocError| EngineError::Other(format!("{top_name}: {e}"));
    fits_doc(d, top, source, keep)?;
    let kept = d.links.get(&top).and_then(|link| link.tree.clone()).unwrap_or_default();
    let asked = keep.flexible_in(d, top);
    // Said also when no joint can be carried any more, which leaves the occurrence rigid.
    let uncarried = if asked.is_empty() { Vec::new() } else { source.uncarried_warnings(&top_name, top) };
    // An occurrence is flexible by the joints it has from the linked design: a design without
    // any that can be carried leaves every occurrence rigid.
    let flexible = if source.joints.is_empty() { BTreeSet::new() } else { asked };
    let recorded: BTreeSet<u64> = kept.flexible.values().flat_map(|joints| joints.values().copied()).collect();
    // A design without components, linked by a link that keeps none (a part): nothing to make
    // or to remove, and only whether the link keeps structure can change.
    let nothing_kept = kept.components.is_empty() && kept.occurrences.is_empty() && kept.flexible.is_empty();
    if source.is_empty() && source.joints.is_empty() && nothing_kept && flexible.is_empty() {
        let tree = keep.structure().then(LinkTree::default);
        let changed = d.links.get(&top).is_some_and(|link| link.tree != tree);
        if changed && let Some(link) = d.links.get_mut(&top) {
            link.tree = tree;
        }
        warnings.extend(uncarried);
        return Ok(SyncedDoc { synced: Synced { changed, ..Synced::default() }, gone_joints: BTreeSet::new(), needs_refresh: false });
    }
    let mut changed = false;
    // A link that kept its design in one component and now keeps its components: the bodies
    // leave the linked component for the ones kept inside it. A joint side or a joint origin
    // found on a face or an edge of those bodies stays where it is, as a frame on the linked
    // component's occurrence, and is named so it can be picked again.
    if kept.components.is_empty()
        && !source.is_empty()
        && let Some(found_on) = as_it_was.or(state)
    {
        let top_occs: HashSet<u64> = d.occurrences.iter().filter(|x| x.component == top).map(|x| x.id).collect();
        let on_top = |o: &JointOrigin| {
            o.inside.is_empty()
                && matches!(
                    o.snap,
                    solidcraft_doc::joints::Snap::FaceCenter { .. }
                        | solidcraft_doc::joints::Snap::CircleCenter { .. }
                        | solidcraft_doc::joints::Snap::Edge { .. }
                )
                && top_occs.contains(&o.occurrence)
        };
        // Where each stands is read from the bodies it was found on. The bodies just built
        // have only the first placement of a part the design places several times, so a side
        // on another placement would be read on the first one, or not be found.
        let frozen = |o: &JointOrigin| {
            let frame = solidcraft_doc::joints::resolve_origin(d, found_on, o).ok()?;
            Some(JointOrigin::new(o.occurrence, solidcraft_doc::joints::frame_snap(&frame)))
        };
        let joint_updates: Vec<(usize, Option<JointOrigin>, Option<JointOrigin>)> = d
            .assembly
            .joints
            .iter()
            .enumerate()
            .filter_map(|(i, j)| {
                let a = on_top(&j.a).then(|| frozen(&j.a)).flatten();
                let b = on_top(&j.b).then(|| frozen(&j.b)).flatten();
                (a.is_some() || b.is_some()).then_some((i, a, b))
            })
            .collect();
        let origin_updates: Vec<(usize, JointOrigin)> = d
            .assembly
            .origins
            .iter()
            .enumerate()
            .filter_map(|(i, origin)| on_top(&origin.origin).then(|| frozen(&origin.origin)).flatten().map(|frame| (i, frame)))
            .collect();
        let mut kept_in_place: Vec<String> = Vec::new();
        for (i, a, b) in joint_updates {
            if let Some(j) = d.assembly.joints.get_mut(i) {
                if let Some(frame) = a {
                    j.a = frame;
                }
                if let Some(frame) = b {
                    j.b = frame;
                }
                kept_in_place.push(format!("joint {}", j.name));
            }
        }
        for (i, frame) in origin_updates {
            if let Some(origin) = d.assembly.origins.get_mut(i) {
                origin.origin = frame;
                kept_in_place.push(format!("joint origin {}", origin.name));
            }
        }
        if !kept_in_place.is_empty() {
            changed = true;
            warnings.push(format!(
                "{top_name}: {} stay where they are, as frames on its occurrence, and no longer follow the faces they were picked on: pick those again on the component that now has them",
                kept_in_place.join(", ")
            ));
        }
    }

    // What the record names is trusted only where it still is what the link made: a component
    // inside the linked one, an occurrence of such a component in it or in another such.
    let mut positions = ComponentIndex::of(d);
    let ours = |id: &u64| *id != top && !d.links.contains_key(id) && positions.first.contains_key(id) && positions.within(d, *id, top);
    let was: BTreeSet<u64> = kept.components.values().copied().filter(ours).collect();
    let was_placed: BTreeSet<u64> = {
        let at: BTreeMap<u64, (u64, u64)> = d.occurrences.iter().map(|o| (o.id, (o.component, o.parent))).collect();
        kept.occurrences
            .values()
            .copied()
            .filter(|id| at.get(id).is_some_and(|(component, parent)| was.contains(component) && (*parent == top || was.contains(parent))))
            .collect()
    };

    // The components: the ones kept, and new ones for those the design has gained.
    let mut components: BTreeMap<u64, u64> = BTreeMap::new();
    let mut taken: BTreeSet<u64> = BTreeSet::new();
    let mut made: BTreeSet<u64> = BTreeSet::new();
    for c in &source.components {
        let here = kept.components.get(&c.id).copied().filter(|id| was.contains(id) && taken.insert(*id));
        let id = match here {
            Some(id) => id,
            None => {
                // Its occurrences are made below, where the design has them.
                let at = d.components.len();
                let id = d.add_component_unplaced(Some(&c.name), top).map_err(fail)?;
                positions.first.entry(id).or_insert(at);
                taken.insert(id);
                made.insert(id);
                changed = true;
                id
            }
        };
        components.insert(c.id, id);
    }
    let will_rename = source.components.iter().any(|c| {
        let name = c.name.trim();
        !name.is_empty() && components.get(&c.id).is_some_and(|&id| positions.any(d, id, |x| x.name != name))
    });
    let placed_before = state.filter(|_| will_rename).map(|st| d.body_frames_with_source(st));
    let mut parent_before: Vec<(u64, u64)> = Vec::new();
    for c in &source.components {
        let Some(&id) = components.get(&c.id) else { continue };
        let parent = components.get(&c.parent).copied().filter(|p| *p != id).unwrap_or(top);
        let name = c.name.trim();
        let Some(&at) = positions.first.get(&id) else { continue };
        if !name.is_empty() && positions.any(d, id, |x| x.name != name) {
            rename(d, at, name);
            changed = true;
        }
        // Taking a mutable reference would copy the whole component list even on an unchanged link.
        let Some(before) = d.components.get(at) else { continue };
        let metadata_changed = before.metadata != c.metadata;
        let properties_changed = before.properties != c.properties;
        if !metadata_changed && !properties_changed && before.parent == parent {
            continue;
        }
        if let Some(x) = d.components.get_mut(at) {
            if metadata_changed {
                x.metadata.clone_from(&c.metadata);
                changed = true;
            }
            if properties_changed {
                x.properties.clone_from(&c.properties);
                changed = true;
            }
            if x.parent != parent {
                parent_before.push((id, x.parent));
                x.parent = parent;
            }
        }
    }
    let (overrides, overrides_set_here) = inherit_overrides(d, source, &components, &made, &positions, &kept, take_overrides, &mut changed, warnings);
    // Every one of them is inside the linked component, so it goes when that one is deleted: a
    // design whose own components do not lead back to it hangs them from the linked one.
    for id in components.values() {
        if !positions.within(d, *id, top)
            && let Some(&at) = positions.first.get(id)
            && let Some(x) = d.components.get_mut(at)
            && x.parent != top
        {
            if !parent_before.iter().any(|(cid, _)| *cid == *id) {
                parent_before.push((*id, x.parent));
            }
            x.parent = top;
        }
    }
    if !changed {
        changed = parent_before.iter().any(|(id, old_parent)| positions.any(d, *id, |x| x.parent != *old_parent));
    }

    // The occurrences, each where the design has it. One the design has moved into another of
    // its components (Move to Component there) is the same occurrence here, in the component
    // kept for that one: what refers to it here stays.
    let mut occurrences: BTreeMap<u64, u64> = BTreeMap::new();
    let mut placed: BTreeSet<u64> = BTreeSet::new();
    let mut moved: BTreeSet<u64> = BTreeSet::new();
    let mut moved_parents: Vec<(usize, u64, u64)> = Vec::new();
    let mut names = OccurrenceNames::of(d);
    let named: HashMap<u64, String> = d.components.iter().map(|c| (c.id, c.name.clone())).collect();
    let mut counts: HashMap<u64, usize> = HashMap::new();
    for o in &d.occurrences {
        *counts.entry(o.component).or_default() += 1;
    }
    // Where each occurrence the design has is, found once: the loop below only appends, so the
    // places stay. The first of an id used twice, as `find` would take.
    let mut index: HashMap<u64, usize> = HashMap::with_capacity(d.occurrences.len());
    for (at, o) in d.occurrences.iter().enumerate() {
        index.entry(o.id).or_insert(at);
    }
    for o in &source.occurrences {
        let parent = if o.parent == 0 { Some(top) } else { components.get(&o.parent).copied() };
        let (Some(&component), Some(parent)) = (components.get(&o.component), parent) else { continue };
        if !solidcraft_doc::is_placement(&o.transform) {
            return Err(EngineError::Other(format!("{top_name}: an occurrence in the linked design is not placed by a rigid motion within 1e9 mm")));
        }
        let here = kept
            .occurrences
            .get(&o.id)
            .copied()
            .filter(|id| was_placed.contains(id) && index.get(id).and_then(|at| d.occurrences.get(*at)).is_some_and(|x| x.component == component))
            .filter(|id| placed.insert(*id));
        let id = match here {
            Some(id) => {
                if let Some(&at) = index.get(&id)
                    && let Some(x) = d.occurrences.get_mut(at)
                {
                    if x.parent != parent {
                        moved_parents.push((at, x.parent, parent));
                        x.parent = parent;
                        moved.insert(id);
                        changed = true;
                    }
                    if x.transform != o.transform {
                        x.transform = o.transform;
                        changed = true;
                    }
                    if x.bom_type != o.bom_type {
                        x.bom_type = o.bom_type;
                        changed = true;
                    }
                    // Grounded, it would hold the whole subassembly to the world.
                    if x.grounded {
                        x.grounded = false;
                        changed = true;
                    }
                }
                id
            }
            None => {
                if d.occurrences.len() >= 100_000 {
                    return Err(EngineError::Other(format!("{top_name}: too many occurrences")));
                }
                let id = d.allocate_id().map_err(fail)?;
                let count = counts.entry(component).or_default();
                let name = names.next(named.get(&component).map_or("", String::as_str), *count);
                *count += 1;
                d.occurrences.push(solidcraft_doc::Occurrence {
                    id,
                    component,
                    parent,
                    name,
                    transform: o.transform,
                    base_transform: None,
                    grounded: false,
                    bom_type: o.bom_type,
                    expressed_moves: Vec::new(),
                });
                placed.insert(id);
                changed = true;
                id
            }
        };
        occurrences.insert(o.id, id);
    }

    reroute_measurements(d, top, &moved, &moved_parents, &was_placed, &placed);
    // A joint side or a joint origin of this design that reaches a part through an occurrence
    // the design has moved names the way down to it, and that is another way now. It is given
    // the way there is: through the occurrences it named where they still lead there, else
    // through the first occurrence of each component on the way, as a side named by the part
    // alone is found (`Document::through_subassembly`). So the joint stays on the part it was
    // made to. Only what the design still has is on that way: what goes below is still here.
    if !moved.is_empty() {
        let at: HashMap<u64, (u64, u64)> = d.occurrences.iter().filter(|o| placed.contains(&o.id)).map(|o| (o.id, (o.component, o.parent))).collect();
        let mut first: HashMap<u64, u64> = HashMap::new();
        for o in d.occurrences.iter().filter(|o| placed.contains(&o.id)) {
            first.entry(o.component).or_insert(o.id);
        }
        let of_top: HashSet<u64> = d.occurrences.iter().filter(|o| o.component == top).map(|o| o.id).collect();
        let needs_through = |side: &JointOrigin| !of_top.contains(&side.occurrence) && side.inside.iter().any(|id| moved.contains(id));
        let any_through = d.assembly.joints.iter().any(|j| needs_through(&j.a) || needs_through(&j.b))
            || d.assembly.origins.iter().any(|o| needs_through(&o.origin))
            || d.assembly.links.iter().filter_map(|l| l.coupling.as_ref()).any(|coupling| {
                coupling.sizes().into_iter().any(|size| matches!(size, Size::Circle(o) if needs_through(o)))
                    || matches!(coupling, Coupling::Cam(cam) if cam.tip.as_ref().is_some_and(needs_through))
            });
        // Compute `through_subassembly` on the design as it was before the occurrences moved,
        // by temporarily restoring only the moved parents rather than cloning `Document`.
        let mut through_sides: VecDeque<JointOrigin> = VecDeque::new();
        if any_through {
            for &(idx, old_parent, _) in &moved_parents {
                if let Some(o) = d.occurrences.get_mut(idx) {
                    o.parent = old_parent;
                }
            }
            for j in &d.assembly.joints {
                for side in [&j.a, &j.b] {
                    if needs_through(side) {
                        through_sides.push_back(d.through_subassembly(side));
                    }
                }
            }
            for origin in &d.assembly.origins {
                if needs_through(&origin.origin) {
                    through_sides.push_back(d.through_subassembly(&origin.origin));
                }
            }
            for coupling in d.assembly.links.iter().filter_map(|l| l.coupling.as_ref()) {
                for size in coupling.sizes() {
                    if let Size::Circle(o) = size
                        && needs_through(o)
                    {
                        through_sides.push_back(d.through_subassembly(o));
                    }
                }
                if let Coupling::Cam(cam) = coupling
                    && let Some(tip) = &cam.tip
                    && needs_through(tip)
                {
                    through_sides.push_back(d.through_subassembly(tip));
                }
            }
            for &(idx, _, new_parent) in &moved_parents {
                if let Some(o) = d.occurrences.get_mut(idx) {
                    o.parent = new_parent;
                }
            }
        }
        // `path` with the way down to the last occurrence on it that the design has moved given
        // anew. The way starts below the occurrence of the linked component that `path` hangs
        // from (`on_top`), or that it passes through.
        let reroute = |path: &mut Vec<u64>, on_top: bool| {
            let Some(last) = path.iter().rposition(|id| moved.contains(id)) else { return };
            let from = if on_top {
                Some(0)
            } else {
                path.get(..last).and_then(|above| above.iter().rposition(|id| of_top.contains(id))).map(|through| through + 1)
            };
            let Some(from) = from else { return };
            let (Some(above), Some(old_way), Some(inner), Some(below)) =
                (path.get(..from), path.get(from..last), path.get(last), path.get(last + 1..))
            else {
                return;
            };
            let Some(way) = way_down(top, &at, &first, old_way, *inner) else { return };
            let rerouted: Vec<u64> = above.iter().chain(&way).chain(below).copied().collect();
            if rerouted.len() <= solidcraft_doc::MAX_PLACEMENT_DEPTH {
                *path = rerouted;
            }
        };
        // A side names two ways down, and either can pass through a moved occurrence whatever
        // the other does: the occurrences inside its own occurrence, and the placement of the
        // origin plane or axis it is on, which is named from the top of this design. A named
        // joint origin or a coupling's is on the placement it was picked on (`origin_anchor`),
        // which can be one inside the linked component, a later placement of its component, from
        // which the way down no longer leads to the part: that one is named through the linked
        // component's occurrence first, as a joint's side always is, on the design as it was.
        let mut reroute_side = |side: &mut JointOrigin| {
            if needs_through(side)
                && let Some(rewritten) = through_sides.pop_front()
            {
                *side = rewritten;
            }
            reroute(&mut side.inside, of_top.contains(&side.occurrence));
            if let Some(path) = super::super::joints::datum_path(&mut side.snap) {
                reroute(path, false);
            }
        };
        for j in &mut d.assembly.joints {
            reroute_side(&mut j.a);
            reroute_side(&mut j.b);
        }
        for origin in &mut d.assembly.origins {
            reroute_side(&mut origin.origin);
        }
        // A gear, a rack, a screw or a cam's roller reads its radius on a round face, and a cam
        // its follower's tip, at joint origins of their own. A cam finds its tip and its roller
        // where the way down leads, and keeps the travel it last worked out when it can't.
        for coupling in d.assembly.links.iter_mut().filter_map(|l| l.coupling.as_mut()) {
            for size in coupling.sizes_mut() {
                if let Size::Circle(o) = size {
                    reroute_side(o);
                }
            }
            if let Coupling::Cam(cam) = coupling
                && let Some(tip) = &mut cam.tip
            {
                reroute_side(tip);
            }
        }
    }

    // What the design no longer has goes, with what referred to it. The joints its flexible
    // occurrences have from it are its own: they are written again below, not lost. No feature
    // made here goes this way: a component that holds one is not let go ([`fits`]).
    let lost: BTreeSet<u64> = was.difference(&taken).copied().collect();
    let lost = d.components_within(&lost);
    let gone_placed: BTreeSet<u64> = was_placed.difference(&placed).copied().collect();
    let before_joints: Vec<(u64, String)> = if gone_placed.is_empty() && lost.is_empty() {
        Vec::new()
    } else {
        changed = true;
        d.assembly.joints.iter().filter(|j| !recorded.contains(&j.id)).map(|j| (j.id, j.name.clone())).collect()
    };
    let mut gone_joints = d.remove_occurrences(&gone_placed);
    if !lost.is_empty() {
        gone_joints.extend(d.remove_component_trees(&lost).map_err(fail)?.joints);
    }
    for (_, name) in before_joints.iter().filter(|(id, _)| gone_joints.contains(id)) {
        warnings.push(format!("joint {name} went with the component it was on, which {top_name}'s linked design no longer has"));
    }

    // Each body (solid from the link's Import feature and mesh from its sibling Mesh Import
    // feature, #25326) belongs to the component that stands for its own in the design. Each
    // feature keeps its bodies' names by body index, matching `source.bodies` / `source.mesh_bodies`:
    // a body that a later feature here removes or takes up shifts no other body's component,
    // and a feature that is suppressed or rolled back keeps its bodies' components.
    let slots_for = |d: &Document, feat: u64, expected: usize| -> (Vec<&str>, Vec<(String, usize)>) {
        let built: Vec<&str> = state.map_or_else(Vec::new, |st| st.bodies.iter().filter(|b| b.feature == feat).map(|b| b.name.as_str()).collect());
        let stored: Vec<String> = d.feature(feat).map(|f| f.body_names.clone()).unwrap_or_default();
        let named: BTreeSet<&str> = stored.iter().map(String::as_str).filter(|name| !name.is_empty()).collect();
        let by_slot: Vec<(String, usize)> = if stored.len() >= expected && !named.is_empty() && built.iter().all(|name| named.contains(name)) {
            stored.iter().enumerate().filter(|(_, name)| !name.is_empty()).map(|(slot, name)| (name.clone(), slot)).collect()
        } else if state.is_none()
            && let Some(solidcraft_doc::FeatureKind::MeshImport { meshes, .. }) = d.feature(feat).map(|f| &f.kind)
            && !meshes.is_empty()
        {
            meshes
                .iter()
                .enumerate()
                .map(|(slot, m)| {
                    let name = stored.get(slot).filter(|n| !n.is_empty()).cloned().unwrap_or_else(|| m.name.clone());
                    (name, slot)
                })
                .collect()
        } else {
            // Names the feature has not kept: the bodies it builds now, in the order it builds them.
            let slots = d.feature(feat).map(|f| f.body_name_slots(built.len())).unwrap_or_default();
            built.iter().map(|name| (*name).to_string()).zip(slots).collect()
        };
        // A suppressed feature builds nothing, so the names it kept may now be the names of bodies
        // another feature builds: those are not this link's to move or to re-place (#30982).
        let by_slot = by_slot.into_iter().filter(|(name, _)| state.is_none_or(|st| st.body(name).is_none_or(|b| b.feature == feat))).collect();
        (built, by_slot)
    };
    let (built, by_slot) = slots_for(d, feature, source.bodies.len());
    let mesh_feature = d.links.get(&top).and_then(|link| super::link_mesh_feature_in(d, top, link)).map(|(id, _)| id);
    let (mesh_built, mesh_by_slot) = mesh_feature.map_or_else(Default::default, |mf| slots_for(d, mf, source.mesh_bodies.len()));
    let linked: BTreeSet<&str> = built
        .iter()
        .copied()
        .chain(by_slot.iter().map(|(name, _)| name.as_str()))
        .chain(mesh_built.iter().copied())
        .chain(mesh_by_slot.iter().map(|(name, _)| name.as_str()))
        .chain(removed.iter().map(String::as_str))
        .collect();
    let all: BTreeSet<u64> = was.union(&taken).copied().collect();
    // A body the feature builds no more leaves no stale assignment behind.
    let stale = |name: &str, component: u64| linked.contains(name) || (all.contains(&component) && state.is_some_and(|st| st.body(name).is_none()));
    let dropped: Vec<String> = d.body_components.iter().filter(|(name, c)| stale(name.as_str(), **c)).map(|(name, _)| name.clone()).collect();
    let affected: Vec<String> = if changed {
        Vec::new()
    } else {
        dropped.iter().cloned().chain(linked.iter().map(|name| (*name).to_string())).collect::<BTreeSet<_>>().into_iter().collect()
    };
    let old_bc: Vec<(&str, Option<u64>)> = affected.iter().map(|n| (n.as_str(), d.body_components.get(n).copied())).collect();
    let old_bo: Vec<(&str, Option<Mat>)> = affected.iter().map(|n| (n.as_str(), d.body_offsets.get(n).copied())).collect();
    for name in dropped.iter().map(String::as_str).chain(linked.iter().copied()) {
        d.body_components.remove(name);
        d.body_offsets.remove(name);
    }
    for (by_slot, list) in [(&by_slot, &source.bodies), (&mesh_by_slot, &source.mesh_bodies)] {
        for (name, slot) in by_slot {
            let Some((component, offset)) = list.get(*slot) else { continue };
            let Some(&component) = components.get(component) else { continue };
            d.body_components.insert(name.clone(), component);
            if !solidcraft_doc::is_identity(offset) {
                d.body_offsets.insert(name.clone(), *offset);
            }
        }
    }
    if !changed {
        changed = old_bc.iter().any(|(n, prev)| d.body_components.get(*n).copied() != *prev)
            || old_bo.iter().any(|(n, prev)| d.body_offsets.get(*n).copied() != *prev);
    }

    // Each flexible occurrence of the linked component has the design's joints for itself. A
    // side is that occurrence and, inside it, the occurrences kept for the design's down to the
    // one the side is on, through the first occurrence of each component on the way
    // (`solidcraft_doc::joints::placed`). A side on the design's own bodies is on the
    // occurrence itself.
    let at: HashMap<u64, (u64, u64)> = d.occurrences.iter().map(|o| (o.id, (o.component, o.parent))).collect();
    let mut first: HashMap<u64, u64> = HashMap::new();
    for o in &d.occurrences {
        first.entry(o.component).or_insert(o.id);
    }
    // A side on a copy inside a flexible occurrence of the design (`inside` there) goes on down
    // through the occurrences kept for those.
    let side = |occurrence: u64, o: &JointOrigin| -> Option<JointOrigin> {
        let mut inside = if o.occurrence == 0 { Vec::new() } else { way_down(top, &at, &first, &[], *occurrences.get(&o.occurrence)?)? };
        for id in &o.inside {
            inside.push(*occurrences.get(id)?);
        }
        (inside.len() <= solidcraft_doc::MAX_PLACEMENT_DEPTH).then_some(JointOrigin { occurrence, inside, snap: o.snap.clone() })
    };
    let fixed: BTreeSet<u64> =
        if flexible.is_empty() { BTreeSet::new() } else { source.fixed.iter().filter_map(|o| occurrences.get(o).copied()).collect() };
    // The occurrences kept for ones that are flexible in the design: what a copy can be under.
    let nested: BTreeSet<u64> =
        if flexible.is_empty() { BTreeSet::new() } else { source.nested.iter().filter_map(|o| occurrences.get(o).copied()).collect() };
    let tops: BTreeMap<u64, String> = d.occurrences.iter().filter(|o| o.component == top).map(|o| (o.id, o.name.clone())).collect();
    let mut joint_names = JointNames::of(d);
    let mut joints: BTreeMap<u64, BTreeMap<u64, u64>> = BTreeMap::new();
    let mut carried: BTreeSet<u64> = BTreeSet::new();
    // Where each joint is in the list, which only grows from here on.
    let mut joint_at: HashMap<u64, usize> = d.assembly.joints.iter().enumerate().map(|(at, j)| (j.id, at)).collect();
    // The joints this link made for the design's own are in its record and on an occurrence of
    // the linked component: each is written again below, or goes. Every other joint stays, and
    // those with the ones carried so far are what the design will hold. A joint the design has
    // replaced by another still stands in the list here until it goes, and must not take the
    // room of the one that replaces it.
    let theirs = |j: &Joint| recorded.contains(&j.id) && tops.contains_key(&j.a.occurrence) && j.a.occurrence == j.b.occurrence;
    let staying = d.assembly.joints.iter().filter(|j| !theirs(j)).count();
    // The copies each flexible occurrence's joints move: the ones that keep a pose.
    let mut posed: HashSet<(u64, Vec<u64>, u64)> = HashSet::new();
    let mut full = false;
    for occurrence in &flexible {
        if full {
            break;
        }
        let before = kept.flexible.get(occurrence);
        let mut mine: BTreeMap<u64, u64> = BTreeMap::new();
        for j in &source.joints {
            let (Some(a), Some(b)) = (side(*occurrence, &j.a), side(*occurrence, &j.b)) else { continue };
            let moved: Vec<(u64, Vec<u64>, u64)> = [&a, &b]
                .into_iter()
                .filter_map(|x| x.inside.split_last())
                .filter(|(inner, _)| !fixed.contains(inner))
                .map(|(inner, above)| (*occurrence, above.iter().copied().filter(|id| nested.contains(id)).collect(), *inner))
                .collect();
            // A recorded joint is this occurrence's only when its sides are on it: a record
            // that names another joint does not get that one rewritten.
            let known = before.and_then(|joints| joints.get(&j.id)).copied().filter(|id| !carried.contains(id));
            let here = known
                .and_then(|id| joint_at.get(&id).copied())
                .filter(|at| d.assembly.joints.get(*at).is_some_and(|x| x.a.occurrence == *occurrence && x.b.occurrence == *occurrence));
            let id = match here {
                Some(at) => {
                    let Some(here) = d.assembly.joints.get_mut(at) else { continue };
                    // The joint is the design's; where it stands, its name and whether it is
                    // suppressed are this design's.
                    let mut values = if here.kind == j.kind && here.values.len() == j.values.len() { here.values.clone() } else { j.values.clone() };
                    solidcraft_doc::joints::clamp(j, &mut values);
                    let captured = here.captured.clone();
                    let next_joint = Joint { id: here.id, name: here.name.clone(), suppressed: here.suppressed, captured, a, b, values, ..j.clone() };
                    if *here != next_joint {
                        *here = next_joint;
                        changed = true;
                    }
                    here.id
                }
                None if staying.saturating_add(carried.len()) < solidcraft_doc::joints::MAX_JOINTS => {
                    let id = d.allocate_id().map_err(fail)?;
                    let name = joint_names.next(tops.get(occurrence).map_or(top_name.as_str(), String::as_str), &j.name);
                    joint_at.insert(id, d.assembly.joints.len());
                    d.assembly.joints.push(Joint { id, name, a, b, ..j.clone() });
                    changed = true;
                    id
                }
                None => {
                    full = true;
                    break;
                }
            };
            mine.insert(j.id, id);
            carried.insert(id);
            posed.extend(moved);
        }
        joints.insert(*occurrence, mine);
    }
    if full {
        warnings.push(format!("{top_name}: this design has no room for all of the linked design's joints"));
    }
    warnings.extend(uncarried);
    // A joint the design no longer has, or of an occurrence that is rigid again, goes: one the
    // record names that is on an occurrence of the linked component, and no other.
    let dropped: BTreeSet<u64> = d.assembly.joints.iter().filter(|j| theirs(j) && !carried.contains(&j.id)).map(|j| j.id).collect();
    if !dropped.is_empty() {
        changed = true;
        gone_joints.extend(dropped.iter().copied());
        remove_joints(d, &dropped);
    }
    // The motion links between an occurrence's joints are the design's. One made here between
    // the joints of two occurrences is this design's, and stays.
    let links_before = (!changed && !joints.is_empty()).then(|| d.assembly.links.clone());
    for mine in joints.values() {
        let own: BTreeSet<u64> = mine.values().copied().collect();
        d.assembly.links.retain(|l| !(own.contains(&l.a) && own.contains(&l.b)));
        for l in &source.links {
            if let (Some(a), Some(b)) = (mine.get(&l.a), mine.get(&l.b)) {
                d.assembly.links.push(MotionLink { a: *a, b: *b, ..l.clone() });
            }
        }
    }
    if let Some(before) = links_before
        && d.assembly.links != before
    {
        changed = true;
    }
    // A rigid occurrence shows the design as it was saved, and a flexible one keeps a pose only
    // for what its joints still move: an occurrence whose joint the design has dropped, or which
    // the design now holds still, is where the design has it again. The poses the design has
    // for the flexible subassemblies inside it are kept as it has them now, for the occurrences
    // that stand for its own, so those show here as it shows them.
    let ours: HashSet<u64> = occurrences.values().copied().collect();
    // The pose a flexible occurrence has for an occurrence the design has moved into another
    // component was in the component it was in: that copy stands where the design has it until
    // its joints are solved again.
    let poses_before = (!changed && (!d.assembly.poses.is_empty() || !source.poses.is_empty())).then(|| d.assembly.poses.clone());
    d.assembly.poses.retain(|p| {
        !ours.contains(&p.occurrence)
            && !moved.contains(&p.inner)
            && (!tops.contains_key(&p.occurrence) || posed.contains(&(p.occurrence, p.through.clone(), p.inner)))
    });
    for (occurrence, through, inner, transform) in &source.poses {
        let through: Option<Vec<u64>> = through.iter().map(|under| occurrences.get(under).copied()).collect();
        if let (Some(&occurrence), Some(through), Some(&inner)) = (occurrences.get(occurrence), through, occurrences.get(inner))
            && solidcraft_doc::is_placement(transform)
        {
            d.assembly.poses.push(solidcraft_doc::joints::PlacedPose { occurrence, through, inner, transform: *transform });
        }
    }
    d.assembly.order_poses();
    if let Some(before) = poses_before
        && d.assembly.poses != before
    {
        changed = true;
    }
    let carried_joints = joints.values().map(BTreeMap::len).max().unwrap_or(0);
    let (folders, folders_changed) = sync_folders(d, top, &source.folders, &components, &occurrences, &kept).map_err(fail)?;
    changed |= folders_changed;
    let tree = keep.structure().then(|| LinkTree {
        folders: (!components.is_empty()).then_some(folders),
        components: components.clone(),
        suppressing: (!components.is_empty()).then(|| source.suppressing.clone()),
        occurrences,
        flexible: joints,
        fixed,
        nested,
        overrides,
        overrides_set_here,
    });
    if let Some(link) = d.links.get_mut(&top)
        && link.tree != tree
    {
        link.tree = tree;
        changed = true;
    }
    if let (Some(st), Some(placed_before)) = (state, placed_before) {
        // A sketch that projects a body of one of the renamed occurrences keeps it.
        super::super::sketch_project::follow_placed_renames(d, st, &placed_before, None);
    }
    Ok(SyncedDoc { synced: Synced { changed, components: components.len(), joints: carried_joints }, gone_joints, needs_refresh: changed })
}

/// Gives each component kept for one of `source`'s the mass override it has there, unless
/// `component.physical_override` set it in this design (the rule `inherit_mass` has for a body's
/// mass), and passes a change on to the opposite-hand parts made of it. `components` has the
/// component here by the linked design's id, `made` the ones this update has just made, and `kept`
/// the record of the last update. Returns [`LinkTree::overrides`] and
/// [`LinkTree::overrides_set_here`] for the new record.
#[allow(clippy::too_many_arguments)]
fn inherit_overrides(
    d: &mut Document,
    source: &SourceTree,
    components: &BTreeMap<u64, u64>,
    made: &BTreeSet<u64>,
    positions: &ComponentIndex,
    kept: &LinkTree,
    take: bool,
    changed: &mut bool,
    warnings: &mut Vec<String>,
) -> (Option<BTreeMap<u64, PhysicalOverride>>, BTreeSet<u64>) {
    let mut given: BTreeMap<u64, PhysicalOverride> = BTreeMap::new();
    let mut set_here: BTreeSet<u64> = BTreeSet::new();
    // A link with no record yet stays without one until an update takes them all.
    let recorded = take || kept.overrides.is_some();
    for c in &source.components {
        let Some((&id, &at)) = components.get(&c.id).and_then(|id| Some((id, positions.first.get(id)?))) else { continue };
        let Some(here) = d.components.get(at).map(|x| x.physical_override) else { continue };
        let new = made.contains(&id);
        let was = kept.overrides.as_ref().and_then(|given| given.get(&c.id)).copied().filter(|_| !new);
        let mut own = !new && kept.overrides_set_here.contains(&c.id);
        // A component this update made comes whole, also when a design is opened.
        let now = if take || (new && recorded) { c.physical_override } else { was };
        if take {
            // An earlier version kept no record of a choice made here: an override that differs from
            // what the link last took was set by hand, whatever the linked design says now.
            own |= here != was;
        }
        if own {
            set_here.insert(c.id);
        }
        if let Some(now) = now {
            given.insert(c.id, now);
        }
        if own || here == now || !(take || (new && recorded)) {
            continue;
        }
        if let Some(x) = d.components.get_mut(at) {
            x.physical_override = now;
        }
        *changed = true;
        for part in d.opposite_hands_follow_override(id, here) {
            warnings.push(crate::cmd::component::mirror::no_mirrored_override(d, part));
        }
    }
    ((recorded && !components.is_empty()).then_some(given), set_here)
}

/// Record that `component.physical_override` set `component` in this design, on the link that keeps
/// it for its linked design's own: Update Links then keeps the choice, also one that is what the
/// linked design says today. Nothing for any other component.
pub(in crate::cmd) fn keep_override_set_here(d: &mut Document, component: u64) {
    for tree in d.links.values_mut().filter_map(|link| link.tree.as_mut()) {
        if let Some((&source, _)) = tree.components.iter().find(|(_, here)| **here == component) {
            tree.overrides_set_here.insert(source);
        }
    }
}

/// Put each folder of `moves` into the folder named with it (`None`: the top level), and return
/// whether one that was there before the move ended up elsewhere. All leave their old places
/// first, so a folder on its way elsewhere neither counts against the nesting limit nor stands
/// in the way. One that still cannot go in, for what was made or moved here, goes back where it
/// was, or stays at the top level if that place no longer takes it either.
fn move_folders(d: &mut Document, live: &HashMap<ObjectId, usize>, moves: &[(ObjectId, Option<ObjectId>)]) -> bool {
    fn put(d: &mut Document, live: &HashMap<ObjectId, usize>, group: ObjectId, parent: Option<ObjectId>) -> bool {
        let fits = parent.is_none_or(|p| !d.group_within(p, group) && d.group_level(p) + d.group_height(group) <= MAX_GROUP_NESTING);
        if fits && let Some(g) = live.get(&group).and_then(|at| d.browser_groups.get_mut(*at)) {
            g.parent = parent;
        }
        fits
    }
    let from: Vec<Option<ObjectId>> =
        moves.iter().map(|(group, _)| live.get(group).and_then(|at| d.browser_groups.get_mut(*at)).and_then(|g| g.parent.take())).collect();
    let mut refused = Vec::new();
    for (&(group, parent), &old) in moves.iter().zip(&from) {
        if !put(d, live, group, parent) {
            refused.push((group, old));
        }
    }
    for (group, old) in refused {
        put(d, live, group, old);
    }
    moves.iter().zip(&from).any(|((group, _), old)| d.browser_group(*group).is_some_and(|g| g.parent != *old))
}

/// Make the folders of placements below linked component `top` follow those of its linked
/// design (#43918), and return the new record and whether a folder changed. `components` and
/// `occurrences` map the design's ids to the ones here; `kept` is the record from the last read.
/// Only what the design has changed since then is applied: a folder renamed or dissolved here,
/// or a placement taken out of one, stays so, and a placement in a folder made here stays there.
fn sync_folders(
    d: &mut Document,
    top: u64,
    source: &[SourceFolder],
    components: &BTreeMap<u64, u64>,
    occurrences: &BTreeMap<u64, u64>,
    kept: &LinkTree,
) -> solidcraft_doc::Result<(Vec<LinkFolder>, bool)> {
    let record = kept.folders.as_deref().unwrap_or_default();
    if source.is_empty() && record.is_empty() {
        return Ok((Vec::new(), false));
    }
    let ours: BTreeSet<u64> = components.values().chain(kept.components.values()).copied().chain([top]).collect();
    // The groups a record or a new folder may stand for. A design file is not trusted: a record
    // that names any other group is not acted on.
    let mut live: HashMap<ObjectId, usize> = d
        .browser_groups
        .iter()
        .enumerate()
        .filter(|(_, g)| g.folder == "components" && ours.contains(&g.component))
        .map(|(at, g)| (g.id, at))
        .collect();
    let was: BTreeMap<ObjectId, &LinkFolder> = record.iter().map(|f| (f.source, f)).collect();
    let mut claimed: HashSet<ObjectId> = record.iter().map(|f| f.group).collect();
    let mut next: Vec<LinkFolder> = Vec::with_capacity(source.len());
    let mut group_of: BTreeMap<ObjectId, ObjectId> = BTreeMap::new();
    // The folders to put elsewhere, parents before what they hold, and where each is to go.
    let mut moves: Vec<(ObjectId, Option<ObjectId>)> = Vec::new();
    let mut changed = false;
    for folder in source {
        let component = if folder.component == 0 { Some(top) } else { components.get(&folder.component).copied() };
        let Some(component) = component else { continue };
        let parent = folder.parent.and_then(|p| group_of.get(&p).copied()).filter(|g| live.contains_key(g));
        // A record whose group is in another component stands for another folder: after Relink
        // Source, the new design may use the same id for one of its own.
        let known =
            was.get(&folder.id).filter(|f| live.get(&f.group).and_then(|at| d.browser_groups.get(*at)).is_none_or(|g| g.component == component));
        let group = match known {
            Some(before) => {
                let group = before.group;
                if let Some(g) = live.get(&group).and_then(|at| d.browser_groups.get_mut(*at)) {
                    if before.name != folder.name && g.name != folder.name {
                        g.name.clone_from(&folder.name);
                        changed = true;
                    }
                    if before.parent != folder.parent {
                        moves.push((group, parent));
                    }
                }
                group
            }
            None => {
                // A folder of the same name made here in the same place is taken for it.
                let same = d
                    .browser_groups
                    .iter()
                    .find(|g| {
                        live.contains_key(&g.id)
                            && !claimed.contains(&g.id)
                            && g.component == component
                            && g.parent == parent
                            && g.name == folder.name
                    })
                    .map(|g| g.id);
                match same {
                    Some(id) => {
                        claimed.insert(id);
                        id
                    }
                    None => {
                        let id = d.new_object_id()?;
                        live.insert(id, d.browser_groups.len());
                        claimed.insert(id);
                        d.browser_groups.push(BrowserGroup {
                            id,
                            name: folder.name.clone(),
                            component,
                            folder: "components".into(),
                            parent: None,
                            items: Vec::new(),
                        });
                        if parent.is_some() {
                            moves.push((id, parent));
                        }
                        changed = true;
                        id
                    }
                }
            }
        };
        group_of.insert(folder.id, group);
        next.push(LinkFolder { source: folder.id, group, name: folder.name.clone(), parent: folder.parent, items: folder.items.clone() });
    }
    changed |= move_folders(d, &live, &moves);

    // The placements the design has put into, taken out of or moved between folders.
    let held_in = |folders: &[LinkFolder]| -> BTreeMap<u64, (ObjectId, ObjectId)> {
        folders.iter().flat_map(|f| f.items.iter().map(|item| (*item, (f.source, f.group)))).collect()
    };
    let (before, now) = (held_in(record), held_in(&next));
    let here = |design: &u64| occurrences.get(design).or_else(|| kept.occurrences.get(design)).map(u64::to_string);
    // A placement made again, as when the design replaces its component, takes the place its old
    // one had. One the design moved into another of its components leaves the folder it was in.
    let remade: HashMap<String, String> = kept
        .occurrences
        .iter()
        .filter_map(|(design, old)| Some((old, occurrences.get(design)?)))
        .filter(|(old, new)| old != new)
        .map(|(old, new)| (old.to_string(), new.to_string()))
        .collect();
    let parents: HashMap<String, u64> = {
        let ids: HashSet<u64> = occurrences.values().copied().collect();
        d.occurrences.iter().filter(|o| ids.contains(&o.id)).map(|o| (o.id.to_string(), o.parent)).collect()
    };
    for &at in live.values() {
        let Some(g) = d.browser_groups.get_mut(at) else { continue };
        let component = g.component;
        g.items.retain_mut(|e| {
            let BrowserEntry::Item(key) = e else { return true };
            if let Some(new) = remade.get(key.as_str()) {
                key.clone_from(new);
                changed = true;
            }
            let stays = parents.get(key.as_str()).is_none_or(|parent| *parent == component);
            changed |= !stays;
            stays
        });
    }
    let mut leaving: HashMap<ObjectId, HashSet<String>> = HashMap::new();
    for (design, (folder, group)) in &before {
        if now.get(design).is_none_or(|(to, _)| to != folder)
            && let Some(key) = here(design)
        {
            leaving.entry(*group).or_default().insert(key);
        }
    }
    for (group, keys) in &leaving {
        if let Some(g) = live.get(group).and_then(|at| d.browser_groups.get_mut(*at)) {
            let held = g.items.len();
            g.items.retain(|e| e.as_item().is_none_or(|key| !keys.contains(key)));
            changed |= g.items.len() != held;
        }
    }
    let grouped: HashSet<&str> = live.values().filter_map(|at| d.browser_groups.get(*at)).flat_map(BrowserGroup::item_keys).collect();
    let joining: Vec<(ObjectId, String)> = next
        .iter()
        .flat_map(|folder| folder.items.iter().map(move |design| (folder, design)))
        .filter(|(folder, design)| before.get(design).is_none_or(|(from, _)| *from != folder.source))
        .filter_map(|(folder, design)| Some((folder.group, here(design)?)))
        // One the design lists but that was not made here has nothing to list.
        .filter(|(_, key)| parents.contains_key(key))
        .filter(|(_, key)| !grouped.contains(key.as_str()))
        .collect();
    for (group, key) in joining {
        if let Some(g) = live.get(&group).and_then(|at| d.browser_groups.get_mut(*at)) {
            g.items.push(BrowserEntry::Item(key));
            changed = true;
        }
    }

    // Folders the design has dissolved. What was put into one here moves up a level.
    let still: HashSet<ObjectId> = next.iter().map(|f| f.group).collect();
    let gone: HashMap<ObjectId, Option<ObjectId>> = record
        .iter()
        .filter(|f| !still.contains(&f.group))
        .filter_map(|f| live.get(&f.group).and_then(|at| d.browser_groups.get(*at)).map(|g| (g.id, g.parent)))
        .collect();
    if !gone.is_empty() {
        // The nearest folder above that stays.
        let above = |mut parent: Option<ObjectId>| {
            for _ in 0..MAX_GROUP_NESTING {
                let Some(up) = parent.and_then(|p| gone.get(&p)) else { break };
                parent = *up;
            }
            parent
        };
        let mut left: Vec<(ObjectId, BrowserEntry)> = Vec::new();
        for g in &d.browser_groups {
            if gone.contains_key(&g.id)
                && let Some(up) = above(g.parent)
            {
                left.extend(g.items.iter().filter(|e| e.as_item().is_some()).map(|e| (up, e.clone())));
            }
        }
        d.browser_groups.retain(|g| !gone.contains_key(&g.id));
        for g in &mut d.browser_groups {
            g.parent = above(g.parent);
            g.items.retain(|e| !matches!(e, BrowserEntry::Group(id) if gone.contains_key(id)));
            g.items.extend(left.iter().filter(|(up, _)| *up == g.id).map(|(_, e)| e.clone()));
        }
        for list in d.browser_order.values_mut() {
            list.retain(|e| !matches!(e, BrowserEntry::Group(id) if gone.contains_key(id)));
        }
        changed = true;
    }
    Ok((next, changed))
}

/// Make the components and occurrences linked component `top` keeps those of `source`, its
/// linked design, whose bodies the link's Import feature `feature` has just built (the design
/// is evaluated). With an empty `source` whatever the link kept goes, and the bodies are the
/// linked component's own again.
///
/// A component or occurrence the link already keeps for one the design still has stays the
/// same one here, and takes the design's name, part properties and transform. An occurrence the
/// design has moved into another of its components stays the same one too, in the component
/// kept for that one, and a joint origin of this design that reaches a part through it is given
/// the way there is to it now: a joint's side, a named origin, the round face or the tip a gear
/// or a cam reads, and the placement of the origin plane or axis any of them is on. One the
/// design has gained is made, one it has lost is removed, with what referred to it; `warnings`
/// names the joints that go that way. The record of what stands for what ([`LinkTree`]) is
/// written to the link unless `keep` asks for no structure, which drops it. For each occurrence
/// of the linked component that is flexible once `keep` is done, the design's joints are made,
/// written again or removed in the same way, each keeping the values it has here; an occurrence
/// made rigid loses its joints and its pose.
///
/// `as_it_was` is the model as it stood before the link's bodies were replaced, from a caller
/// that replaced them in the same command: a joint that stays where it is when the link starts
/// to keep components is found on those bodies. `None`: the model as it is now.
pub(super) fn sync(
    s: &mut Session,
    top: u64,
    feature: u64,
    source: &SourceTree,
    keep: Keep,
    as_it_was: Option<&ModelState>,
    on_faces: Option<&super::faces::LinkFaces>,
    warnings: &mut Vec<String>,
) -> Result<Synced> {
    if is_noop_empty(&s.doc, top, source, keep) {
        return Ok(Synced::default());
    }
    let top_name = s.doc.components.iter().find(|c| c.id == top).map(|c| c.name.clone()).unwrap_or_default();
    let state = s.model.state();
    let mut d: Document = (*s.doc).clone();
    let out = sync_doc(&mut d, state.as_ref(), top, feature, source, keep, as_it_was, true, warnings)?;
    // What is attached to the linked bodies' faces, or reads the bodies by name, stays on them where
    // the link has started or stopped keeping components, which gave the bodies to other components.
    if let (Some(on_faces), Some(made)) = (on_faces, s.model.result(feature)) {
        for (reader, body) in on_faces.keep(&mut d, &made.state, top) {
            warnings.push(format!("{top_name}: {reader} reads `{body}`, which is not where it was in the linked design: check what it reads now"));
        }
    }
    if out.synced.changed {
        if out.needs_refresh {
            // From before the bodies were replaced, when known: a feature that already fails on the
            // new ones is said too.
            let failing: BTreeSet<u64> = on_faces
                .map_or_else(|| s.model.results.iter().filter(|r| r.error.is_some()).map(|r| r.id).collect(), |on_faces| on_faces.failing.clone());
            s.set_doc(d);
            s.visibility.hidden_joints.retain(|h| !out.gone_joints.contains(h));
            s.refresh();
            // A feature of this design that read the linked bodies and now fails says so here.
            for r in s.model.results.iter().filter(|r| !failing.contains(&r.id)) {
                if let Some(e) = &r.error {
                    warnings.push(format!("{top_name}: feature {} now fails: {e}", r.name));
                }
            }
            // So does one that reads them otherwise now: a Combine keeps a tool that is one of several
            // placements, and a projection whose body is gone keeps its last shape.
            for r in s.model.results.iter().filter(|r| r.id != feature && r.error.is_none()) {
                if let (Some(on_faces), Some(w)) = (on_faces, &r.warning)
                    && on_faces.warned.get(&r.id) != Some(w)
                {
                    warnings.push(format!("{top_name}: feature {} now warns: {w}", r.name));
                }
            }
        } else {
            s.set_doc(d);
        }
    }
    Ok(out.synced)
}

/// Names for the joints carried from a linked design: a joint's own where no joint here has
/// it, else with the name of the occurrence it is for in front (`hinge:2: Hinge`), and a number
/// behind when that is in use too.
struct JointNames {
    taken: HashSet<String>,
    /// The number to try next behind a name.
    next: HashMap<String, usize>,
}

impl JointNames {
    fn of(d: &Document) -> Self {
        JointNames { taken: d.assembly.joints.iter().map(|j| j.name.clone()).collect(), next: HashMap::new() }
    }

    /// A name for the joint named `name` in the linked design, carried for occurrence `top`.
    fn next(&mut self, top: &str, name: &str) -> String {
        if self.taken.insert(name.to_string()) {
            return name.to_string();
        }
        let base = format!("{top}: {name}");
        if self.taken.insert(base.clone()) {
            return base;
        }
        let mut k = self.next.get(&base).copied().unwrap_or(2);
        for _ in 0..=self.taken.len() {
            let candidate = format!("{base} ({k})");
            k = k.saturating_add(1);
            if self.taken.insert(candidate.clone()) {
                self.next.insert(base, k);
                return candidate;
            }
        }
        base
    }
}

/// Remove joints, with the motion links and motion study keys that name them and their places
/// in history folders.
fn remove_joints(d: &mut Document, gone: &BTreeSet<u64>) {
    if gone.is_empty() {
        return;
    }
    d.assembly.joints.retain(|j| !gone.contains(&j.id));
    d.assembly.links.retain(|l| !gone.contains(&l.a) && !gone.contains(&l.b));
    for study in &mut d.assembly.studies {
        study.keys.retain(|k| !gone.contains(&k.joint));
    }
    for group in &mut d.timeline_groups {
        group.joints.retain(|id| !gone.contains(id));
    }
}

/// Occurrence `to` of a linked component was made as a copy of its occurrence `from`: when
/// `from` is flexible, `to` is too, with joints of its own at the same values and its parts in
/// the same pose. Nothing for a rigid `from`, or one that is no occurrence of a linked subassembly.
pub(super) fn copy_placement(d: &mut Document, from: u64, to: u64) -> Result<()> {
    let at = |d: &Document, id: u64| d.occurrences.iter().find(|o| o.id == id).map(|o| (o.component, o.name.clone()));
    let (Some((top, from_name)), Some((to_top, to_name))) = (at(d, from), at(d, to)) else { return Ok(()) };
    let Some(mine) = d.links.get(&top).and_then(|link| link.tree.as_ref()).and_then(|tree| tree.flexible.get(&from)).cloned() else { return Ok(()) };
    if top != to_top || from == to {
        return Ok(());
    }
    let fail = |e: solidcraft_doc::DocError| EngineError::Other(format!("{to_name}: {e}"));
    let moved = |side: &JointOrigin| JointOrigin { occurrence: if side.occurrence == from { to } else { side.occurrence }, ..side.clone() };
    let mut made: BTreeMap<u64, u64> = BTreeMap::new();
    let mut theirs: BTreeMap<u64, u64> = BTreeMap::new();
    let mut names = JointNames::of(d);
    // The copy is flexible with every joint or not at all.
    if d.assembly.joints.len().saturating_add(mine.len()) > solidcraft_doc::joints::MAX_JOINTS {
        return Err(EngineError::Other(format!(
            "{to_name}: the design has no room for the joints of a flexible copy (at most {} joints): make `{from_name}` rigid first",
            solidcraft_doc::joints::MAX_JOINTS
        )));
    }
    let joint_at: HashMap<u64, usize> = d.assembly.joints.iter().enumerate().map(|(at, j)| (j.id, at)).collect();
    for (design, joint) in &mine {
        let Some(j) = joint_at.get(joint).and_then(|at| d.assembly.joints.get(*at)).cloned() else { continue };
        // The design's own name for it: `from`'s joint has it bare or behind `from`'s name.
        let own = j.name.strip_prefix(&format!("{from_name}: ")).unwrap_or(&j.name).to_string();
        let id = d.allocate_id().map_err(fail)?;
        let name = names.next(&to_name, &own);
        d.assembly.joints.push(Joint { id, name, a: moved(&j.a), b: moved(&j.b), ..j });
        made.insert(*design, id);
        theirs.insert(*joint, id);
    }
    let links: Vec<MotionLink> =
        d.assembly.links.iter().filter_map(|l| Some(MotionLink { a: *theirs.get(&l.a)?, b: *theirs.get(&l.b)?, ..l.clone() })).collect();
    d.assembly.links.extend(links);
    let poses: Vec<solidcraft_doc::joints::PlacedPose> = d
        .assembly
        .poses
        .iter()
        .filter(|p| p.occurrence == from)
        .map(|p| solidcraft_doc::joints::PlacedPose { occurrence: to, ..p.clone() })
        .collect();
    d.assembly.poses.retain(|p| p.occurrence != to);
    d.assembly.poses.extend(poses);
    d.assembly.order_poses();
    if let Some(tree) = d.links.get_mut(&top).and_then(|link| link.tree.as_mut()) {
        tree.flexible.insert(to, made);
    }
    Ok(())
}

/// Occurrence `occurrence` no longer shows linked component `top`: the joints and the pose it
/// had there for itself go. Returns the joints removed.
pub(super) fn forget_placement(d: &mut Document, top: u64, occurrence: u64) -> BTreeSet<u64> {
    let tree = d.links.get_mut(&top).and_then(|link| link.tree.as_mut());
    let mine = tree.and_then(|tree| {
        let mine = tree.flexible.remove(&occurrence);
        // What the linked design holds still is kept for the flexible occurrences only.
        if tree.flexible.is_empty() {
            tree.fixed.clear();
        }
        mine
    });
    let gone: BTreeSet<u64> = mine.into_iter().flat_map(BTreeMap::into_values).collect();
    remove_joints(d, &gone);
    d.assembly.poses.retain(|p| p.occurrence != occurrence);
    gone
}
