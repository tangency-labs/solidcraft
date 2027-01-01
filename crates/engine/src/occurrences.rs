//! Exact placement identity and session view/authoring state.
use crate::{EngineError, Result, Sel, Session, Visibility};
use solidcraft_doc::{FeatureKind, IDENTITY, Mat, PlaneRef, mat_mul};

#[derive(Clone, Debug)]
pub struct OccurrenceBody {
    pub source: String,
    pub world: String,
}

#[derive(Clone, Debug)]
pub struct OccurrencePlacement {
    pub occurrence: u64,
    pub component: u64,
    pub path: Vec<u64>,
    pub name: String,
    pub world: Mat,
    pub local: Mat,
    pub parent_world: Mat,
    pub grounded: bool,
    pub bodies: Vec<OccurrenceBody>,
}

/// Apply the map at once so a swap does not lose either body.
fn rename_scope(scope: &mut solidcraft_doc::saved_sections::SectionScope, names: &std::collections::BTreeMap<String, String>) {
    use solidcraft_doc::saved_sections::SectionScope;
    if let SectionScope::Include(bodies) | SectionScope::Exclude(bodies) = scope {
        *bodies = std::mem::take(bodies).into_iter().map(|n| names.get(&n).cloned().unwrap_or(n)).collect();
    }
}

fn invalid(message: &str) -> EngineError {
    EngineError::Other(message.to_string())
}

/// The world names of the bodies inside disabled placements, for the paths and revision they were
/// worked out for ([`Session::body_disabled`]).
pub(crate) struct DisabledCache {
    revision: u64,
    paths: Vec<Vec<u64>>,
    bodies: std::sync::Arc<std::collections::HashSet<String>>,
}

/// The world names of the bodies hidden by a hidden placement, folder or group above them
/// ([`Session::body_visible`]), for the design, model and lists they were worked out from.
pub(crate) struct VisibilityCache {
    /// The design and the model the bodies were found in, as for [`OpacityCache`]: weak, so their
    /// addresses are not used again while the answer is kept, and an edit of either moves it to
    /// another address. A change of the view alone (a selection, a body's own eye, a section)
    /// keeps both, and so the answer (#28630).
    doc: std::sync::Weak<solidcraft_doc::Document>,
    model: std::sync::Weak<solidcraft_doc::ModelState>,
    paths: Vec<Vec<u64>>,
    folders: Vec<String>,
    bodies: HiddenByParents,
}

/// The world names of the bodies a hidden placement, folder or group above them hides, each with
/// the tree key of the hidden folder or group it is in (none when only a placement hides it).
type HiddenByParents = std::collections::BTreeMap<String, Option<String>>;

/// The hidden joints, folders and bodies of the view, as sets: the browser asks about every
/// joint and every folder of the design on every frame, the viewport about every body several
/// times a frame, and an answer that walked the hidden lists made a frame cost grow with the
/// size of the design (#3892). The sets are built when the view changes and are kept until it
/// changes again.
pub(crate) struct VisibilityIndex {
    /// The revision of the design the sets were built for.
    revision: u64,
    /// Where the hidden joints were when the sets were built: the list is replaced (the
    /// whole view is replaced) or written in place (a joint is hidden or shown), and this
    /// says whether the list the sets were built from is still the list of the view.
    joints_at: ListId,
    /// The hidden joint ids.
    joint_ids: std::collections::HashSet<u64>,
    /// The hidden joint origins, in their own namespace.
    joint_origins_at: ListId,
    joint_origin_names: std::collections::HashSet<String>,
    /// Where the hidden folders were when the sets were built.
    folders_at: ListId,
    /// The hidden folder keys.
    folder_keys: std::collections::HashSet<String>,
    /// Where the hidden bodies were when the sets were built.
    bodies_at: ListId,
    /// The names of the bodies hidden themselves.
    body_names: std::collections::HashSet<String>,
    /// The hidden joints and folders, as they were when the sets were built: they are
    /// compared with these to tell a change of the view from a change of the design alone
    /// (the design changes far more often than the view does).
    joints: Vec<u64>,
    joint_origins: Vec<String>,
    folders: Vec<String>,
    bodies: Vec<String>,
}

/// Where a list of hidden items was: the address of its buffer and how many items it held.
/// A list that is replaced gets a buffer of its own (the old one is still alive while the
/// new one is allocated, so the addresses differ), and a list that is written in place keeps
/// its buffer; the length then says how much of it is written.
#[derive(Clone, Copy, PartialEq, Eq)]
struct ListId {
    address: usize,
    length: usize,
}

impl ListId {
    fn of<T>(list: &[T]) -> ListId {
        ListId { address: list.as_ptr() as usize, length: list.len() }
    }
}

impl VisibilityIndex {
    /// The sets of the hidden joints and folders of a view.
    fn new(revision: u64, v: &Visibility) -> VisibilityIndex {
        let joint_ids: std::collections::HashSet<u64> = v.hidden_joints.iter().copied().collect();
        let joint_origin_names: std::collections::HashSet<String> = v.hidden_joint_origins.iter().cloned().collect();
        let folder_keys: std::collections::HashSet<String> = v.hidden_folders.iter().cloned().collect();
        let body_names: std::collections::HashSet<String> = v.hidden_bodies.iter().cloned().collect();
        visibility_work::built(joint_ids.len() as u64 + joint_origin_names.len() as u64 + folder_keys.len() as u64 + body_names.len() as u64);
        VisibilityIndex {
            revision,
            joints_at: ListId::of(&v.hidden_joints),
            joint_ids,
            joint_origins_at: ListId::of(&v.hidden_joint_origins),
            joint_origin_names,
            folders_at: ListId::of(&v.hidden_folders),
            folder_keys,
            bodies_at: ListId::of(&v.hidden_bodies),
            body_names,
            joints: v.hidden_joints.clone(),
            joint_origins: v.hidden_joint_origins.clone(),
            folders: v.hidden_folders.clone(),
            bodies: v.hidden_bodies.clone(),
        }
    }

    /// Do the sets still answer for this design and this view? The revision says the design
    /// changed; the lists say the view changed under it (the view is replaced outside the
    /// engine too, without a revision of its own).
    ///
    /// The first and last entries of each list are part of the answer: a buffer that was freed
    /// and handed out again holds another list, and the entries say so.
    fn matches(&self, revision: u64, v: &Visibility) -> bool {
        self.revision == revision
            && self.joints_at == ListId::of(&v.hidden_joints)
            && self.joint_origins_at == ListId::of(&v.hidden_joint_origins)
            && self.joint_origins.first() == v.hidden_joint_origins.first()
            && self.joint_origins.last() == v.hidden_joint_origins.last()
            && self.folders_at == ListId::of(&v.hidden_folders)
            && self.joints.first() == v.hidden_joints.first()
            && self.joints.last() == v.hidden_joints.last()
            && self.folders.first() == v.hidden_folders.first()
            && self.folders.last() == v.hidden_folders.last()
            && self.bodies_at == ListId::of(&v.hidden_bodies)
            && self.bodies.first() == v.hidden_bodies.first()
            && self.bodies.last() == v.hidden_bodies.last()
    }

    /// Are the hidden joints and folders the ones the sets were built from? A design that
    /// changed without touching the view leaves the sets alone.
    fn same_lists(&self, v: &Visibility) -> bool {
        self.joints == v.hidden_joints
            && self.joint_origins == v.hidden_joint_origins
            && self.folders == v.hidden_folders
            && self.bodies == v.hidden_bodies
    }

    /// The lists are the ones the sets were built from, at another revision.
    fn restamp(&mut self, revision: u64, v: &Visibility) {
        self.revision = revision;
        self.joints_at = ListId::of(&v.hidden_joints);
        self.joint_origins_at = ListId::of(&v.hidden_joint_origins);
        self.folders_at = ListId::of(&v.hidden_folders);
        self.bodies_at = ListId::of(&v.hidden_bodies);
    }
}

/// The bodies' names in the placed design, by body and placement ([`Session::placed_body_names`]).
pub(crate) type PlacedNames = std::collections::HashMap<(String, Vec<u64>), String>;

/// What marks bodies by their placed names: hidden, locked, drawn see-through (percent).
pub(crate) struct BodyMarks {
    pub hidden: Vec<String>,
    pub locked: Vec<String>,
    pub opacity: std::collections::BTreeMap<String, u8>,
}

impl BodyMarks {
    pub(crate) fn of(v: &Visibility) -> Self {
        BodyMarks { hidden: v.hidden_bodies.clone(), locked: v.locked_bodies.clone(), opacity: v.opacity.bodies().clone() }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.hidden.is_empty() && self.locked.is_empty() && self.opacity.is_empty()
    }
}

/// How much of their own opacity the bodies drawn below 100% keep ([`Session::display_opacity`]),
/// by name in the placed design.
pub(crate) struct OpacityCache {
    /// The design the bodies were placed by and the model they are of. Weak: their addresses are
    /// not used again while the answers are kept, and neither is kept alive or copied on an edit
    /// for them.
    doc: std::sync::Weak<solidcraft_doc::Document>,
    model: std::sync::Weak<solidcraft_doc::ModelState>,
    /// The percentages set, kept so that a change of them is another allocation.
    set: std::sync::Arc<solidcraft_doc::display_opacity::DisplayOpacity>,
    factors: std::collections::HashMap<String, f64>,
}

/// How many entries of the hidden lists a visibility answer had to walk, and how many the
/// index was built from. The browser asks about every joint of the design on every frame, so
/// the answer must not cost more as the design grows (#3892); the counters make that cost
/// visible to a test.
pub(crate) mod visibility_work {
    #[cfg(test)]
    use std::cell::Cell;

    // The counter of the thread that asks: the tests run beside each other, and each counts
    // its own work.
    #[cfg(test)]
    thread_local! {
        static WALKED: Cell<u64> = const { Cell::new(0) };
        static BUILT: Cell<u64> = const { Cell::new(0) };
    }

    /// The entries the answers of this thread walked since the last [`take`].
    #[cfg(test)]
    pub(crate) fn take() -> u64 {
        WALKED.with(|walked| walked.replace(0))
    }

    /// Count the entries an answer walked.
    pub(crate) fn add(walked: u64) {
        #[cfg(test)]
        WALKED.with(|count| count.set(count.get() + walked));
        #[cfg(not(test))]
        let _ = walked;
    }

    /// Count the entries the index was built from: the index is built once per change of the
    /// view, not once per answer, so this work is apart from the answers' own.
    pub(crate) fn built(built: u64) {
        #[cfg(test)]
        BUILT.with(|count| count.set(count.get() + built));
        #[cfg(not(test))]
        let _ = built;
    }

    /// The entries the index was built from since the last [`built_take`].
    #[cfg(test)]
    pub(crate) fn built_take() -> u64 {
        BUILT.with(|count| count.replace(0))
    }
}

/// [`Session::occurrence_bodies`] answers for one document, evaluated model and set of pending
/// moves. The document and model are kept alive with the answers, so neither a new document nor
/// a later allocation at the same address can reuse them.
pub(crate) struct OccurrenceBodiesCache {
    doc: std::sync::Arc<solidcraft_doc::Document>,
    model: std::sync::Arc<solidcraft_doc::ModelState>,
    pending_moves: std::collections::BTreeMap<u64, Mat>,
    pub(crate) bodies: std::collections::HashMap<(Vec<u64>, bool), std::sync::Arc<[String]>>,
}

/// How many placements' answers [`OccurrenceBodiesCache`] keeps before retiring one for each
/// new one.
const OCCURRENCE_BODIES_CACHED: usize = 256;

/// The design's name index ([`solidcraft_doc::WorldNames`]) for `doc` and `state`. Made once and
/// handed on: making it at every path named every body of the design again at each placement.
fn name_index<'a>(doc: &'a solidcraft_doc::Document, state: &'a solidcraft_doc::ModelState) -> solidcraft_doc::WorldNames<'a> {
    #[cfg(test)]
    NAME_INDEXES.with(|n| n.set(n.get() + 1));
    solidcraft_doc::WorldNames::new(doc, state)
}

/// Placement identity for one document and evaluated model, worked out once per design:
/// occurrences by (parent, id), children per parent, bodies per component, and each placement
/// path already named. Listing a subtree then costs the subtree, not the subtree times the
/// design (#7502). Pending moves change a placement's matrices but never its component or its
/// bodies' names, so the index is keyed on the document and model alone.
pub(crate) struct PlacementIndex {
    doc: std::sync::Arc<solidcraft_doc::Document>,
    state: std::sync::Arc<solidcraft_doc::ModelState>,
    /// The index into `doc.occurrences` of each (parent component, occurrence id).
    by_parent_id: std::collections::HashMap<(u64, u64), usize>,
    /// The parent component of each occurrence id in `doc.occurrences`.
    parent_by_id: std::collections::HashMap<u64, u64>,
    /// The occurrence ids of each parent component's children, in document order.
    children: std::collections::HashMap<u64, Vec<u64>>,
    /// Body slots by component, built only when a caller needs names.
    bodies: Option<std::collections::HashMap<u64, Vec<usize>>>,
    /// The ids of the design's components.
    components: std::collections::HashSet<u64>,
    /// Each placement path already named: its bodies' world names.
    placed: std::collections::HashMap<Vec<u64>, std::sync::Arc<[OccurrenceBody]>>,
    /// The design's name index, made when a placement asked for on its own is first named
    /// ([`PlacementIndex::bodies_alone`]).
    names: Option<solidcraft_doc::WorldNameIndex>,
}

#[cfg(test)]
thread_local! {
    /// How many name indexes [`PlacementIndex::bodies_at`] and [`PlacementIndex::bodies_alone`] have
    /// made on this thread (tests).
    pub(crate) static NAME_INDEXES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
thread_local! {
    /// How many (placement, body) pairs [`Session::bodies_hidden_by_parents`] has looked at on
    /// this thread (tests).
    pub(crate) static HIDDEN_BY_PARENTS_CHECKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many times [`Session::design_hidden`] has worked its set out on this thread (tests).
    pub(crate) static DESIGN_HIDDEN_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The bodies the browser's eyes hide, as a drawing view that shows only what the design shows
/// leaves them out (#22107): each by the occurrences that place it and its definition's body name,
/// the pair a view's shown body carries ([`crate::drawing_view::Shown`]). A body's own eye, a hidden
/// placement above it and a hidden folder or group it is in hide it; an open sketch doesn't, so a
/// drawing doesn't change while someone sketches ([`Session::design_hidden`]).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct DesignHidden(std::collections::HashMap<Vec<u64>, std::collections::HashSet<String>>);

impl DesignHidden {
    /// Whether it hides body `body` placed by `path`.
    pub fn hides(&self, path: &[u64], body: &str) -> bool {
        self.0.get(path).is_some_and(|bodies| bodies.contains(body))
    }

    /// Whether it hides nothing.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// [`Session::design_hidden`]'s last answer, and what it was worked out from.
#[derive(Clone)]
pub(crate) struct DesignHiddenCache {
    revision: u64,
    bodies: Vec<String>,
    paths: Vec<Vec<u64>>,
    folders: Vec<String>,
    hidden: std::sync::Arc<DesignHidden>,
}

/// How many placement paths [`PlacementIndex`] names before it stops remembering more.
const PLACEMENT_PATHS_CACHED: usize = solidcraft_doc::MAX_PLACEMENTS;

impl PlacementIndex {
    fn new(doc: &std::sync::Arc<solidcraft_doc::Document>, state: &std::sync::Arc<solidcraft_doc::ModelState>) -> PlacementIndex {
        let mut by_parent_id = std::collections::HashMap::with_capacity(doc.occurrences.len());
        let mut parent_by_id = std::collections::HashMap::with_capacity(doc.occurrences.len());
        let mut children: std::collections::HashMap<u64, Vec<u64>> = std::collections::HashMap::new();
        let inactive = doc.inactive_pattern_occurrences();
        for (i, o) in doc.occurrences.iter().enumerate() {
            parent_by_id.entry(o.id).or_insert(o.parent);
            if inactive.contains(&o.id) {
                continue;
            }
            by_parent_id.insert((o.parent, o.id), i);
            children.entry(o.parent).or_default().push(o.id);
        }
        PlacementIndex {
            doc: doc.clone(),
            state: state.clone(),
            by_parent_id,
            parent_by_id,
            children,
            bodies: None,
            components: doc.components.iter().map(|c| c.id).collect(),
            placed: std::collections::HashMap::new(),
            names: None,
        }
    }

    fn source_bodies(doc: &solidcraft_doc::Document, state: &solidcraft_doc::ModelState) -> std::collections::HashMap<u64, Vec<usize>> {
        let mut bodies: std::collections::HashMap<u64, Vec<usize>> = std::collections::HashMap::new();
        // Charge only features inspected, and only when ownership really needs the timeline.
        // For a short timeline, or one much larger than the body list, keep the direct lookup.
        let count = doc.features.len();
        let mut left = if count >= 128 && count <= state.bodies.len().saturating_mul(4) { count.saturating_mul(32) } else { usize::MAX };
        let mut owners = std::collections::HashMap::new();
        let mut owner_for = |id| {
            if left == 0 {
                if owners.is_empty() {
                    if owners.try_reserve(count).is_err() {
                        left = usize::MAX;
                        return doc.feature(id).map(|f| f.component);
                    }
                    // The first feature of an id wins, as in Document::feature.
                    owners.extend(doc.features.iter().rev().map(|f| (f.id, f.component)));
                }
                return owners.get(&id).copied();
            }
            let mut iter = doc.features.iter();
            let found = iter.find(|f| f.id == id);
            left = left.saturating_sub(count - iter.len());
            found.map(|f| f.component)
        };
        for (slot, b) in state.bodies.iter().enumerate() {
            let owner = doc.model_body_component_with(b, &mut owner_for);
            bodies.entry(owner).or_default().push(slot);
        }
        bodies
    }

    fn matches(&self, session: &Session, model: &std::sync::Arc<solidcraft_doc::ModelState>) -> bool {
        std::sync::Arc::ptr_eq(&self.doc, &session.doc) && std::sync::Arc::ptr_eq(&self.state, model)
    }

    /// The component's bodies named at `path`, remembered until the index is replaced.
    /// `names` is the design's name index ([`solidcraft_doc::WorldNames`] of `doc` and `state`,
    /// the index's own), made at the first path not named yet and kept by the caller for the
    /// others: making it for every path made listing a subtree cost the subtree times the design
    /// (a 561-body assembly's active placement took about 70 ms at each model scene build).
    fn bodies_at<'n>(
        &mut self,
        path: &[u64],
        component: u64,
        names: &mut Option<solidcraft_doc::WorldNames<'n>>,
        doc: &'n solidcraft_doc::Document,
        state: &'n solidcraft_doc::ModelState,
    ) -> std::sync::Arc<[OccurrenceBody]> {
        if let Some(bodies) = self.placed.get(path) {
            return bodies.clone();
        }
        let names = names.get_or_insert_with(|| name_index(doc, state));
        let empty = Vec::new();
        let bodies: std::sync::Arc<[OccurrenceBody]> = self
            .bodies
            .get_or_insert_with(|| Self::source_bodies(&self.doc, &self.state))
            .get(&component)
            .unwrap_or(&empty)
            .iter()
            .filter_map(|&slot| self.state.bodies.get(slot).map(|b| &b.name))
            .map(|source| OccurrenceBody { source: source.clone(), world: names.name(source, component, path) })
            .collect();
        if self.placed.len() < PLACEMENT_PATHS_CACHED {
            self.placed.insert(path.to_vec(), bodies.clone());
        }
        bodies
    }

    /// [`PlacementIndex::bodies_at`] for one placement asked for on its own (each row of the
    /// Browser asks for its placement after a change): named with the index's own name index,
    /// made once for the index, where making one for each placement cost the placements times
    /// the design (a frame of over 120 ms on a 1000-body assembly).
    fn bodies_alone(&mut self, path: &[u64], component: u64) -> std::sync::Arc<[OccurrenceBody]> {
        if let Some(bodies) = self.placed.get(path) {
            return bodies.clone();
        }
        let names = self.names.get_or_insert_with(|| {
            #[cfg(test)]
            NAME_INDEXES.with(|n| n.set(n.get() + 1));
            solidcraft_doc::WorldNameIndex::new(&self.doc, &self.state)
        });
        let empty = Vec::new();
        let bodies: std::sync::Arc<[OccurrenceBody]> = self
            .bodies
            .get_or_insert_with(|| Self::source_bodies(&self.doc, &self.state))
            .get(&component)
            .unwrap_or(&empty)
            .iter()
            .filter_map(|&slot| self.state.bodies.get(slot).map(|b| &b.name))
            .map(|source| OccurrenceBody { source: source.clone(), world: names.name(&self.doc, source, component, path) })
            .collect();
        if self.placed.len() < PLACEMENT_PATHS_CACHED {
            self.placed.insert(path.to_vec(), bodies.clone());
        }
        bodies
    }

    /// The component the placement `path` ends in, when every step is an occurrence of a
    /// component of the design: what [`Session::occurrence_placement`] requires of a path. A
    /// path whose placement cannot be resolved is not named, as the session does not name it.
    fn component_at(&self, path: &[u64]) -> Option<u64> {
        let mut component = 0;
        let mut world = IDENTITY;
        for id in path {
            let i = *self.by_parent_id.get(&(component, *id))?;
            let o = self.doc.occurrences.get(i)?;
            if !self.components.contains(&o.component) {
                return None;
            }
            world = mat_mul(&world, &o.transform);
            if world.iter().flatten().any(|x| !x.is_finite()) {
                return None;
            }
            component = o.component;
        }
        Some(component)
    }
}

/// Placements a walk names at most, as the Browser's own walk did: a design that lists more is
/// not walked to its end (the cap keeps a runaway design bounded).
const MAX_BODY_PATHS_WALKED: usize = 100_000;

/// Each placed body's placement path, by its world name: the Browser's answer from the body under
/// the pointer to the rows above it. One name index serves the whole walk, where naming each
/// path on its own made the index again at every placement: on a 100-printer assembly that was
/// 14 s of one frame on the window thread. A caller may run it beside the window
/// (`crates/ui-egui/src/browser_model.rs`).
pub fn body_paths(
    doc: &std::sync::Arc<solidcraft_doc::Document>,
    state: &std::sync::Arc<solidcraft_doc::ModelState>,
) -> std::collections::HashMap<String, Vec<u64>> {
    let mut index = PlacementIndex::new(doc, state);
    let mut names = Some(name_index(doc, state));
    let mut paths: std::collections::HashMap<String, Vec<u64>> = std::collections::HashMap::new();
    let mut stack: Vec<Vec<u64>> = index.children.get(&0).into_iter().flatten().map(|id| vec![*id]).collect();
    let mut walked = 0usize;
    while let Some(path) = stack.pop() {
        walked += 1;
        if walked > MAX_BODY_PATHS_WALKED {
            break;
        }
        let Some(component) = index.component_at(&path) else { continue };
        for body in index.bodies_at(&path, component, &mut names, doc, state).iter() {
            paths.entry(body.world.clone()).or_insert_with(|| path.clone());
        }
        if path.len() < 64 {
            for child in index.children.get(&component).into_iter().flatten() {
                let mut next = path.clone();
                next.push(*child);
                stack.push(next);
            }
        }
    }
    paths
}

impl OccurrenceBodiesCache {
    fn matches(&self, session: &Session, model: &std::sync::Arc<solidcraft_doc::ModelState>) -> bool {
        std::sync::Arc::ptr_eq(&self.doc, &session.doc) && std::sync::Arc::ptr_eq(&self.model, model) && self.pending_moves == session.pending_moves
    }
}

/// [`Session::body_removed_later`] for one revision, sketch and history marker.
pub(crate) struct RemovedLaterCache {
    revision: u64,
    sketch: u64,
    marker: usize,
    bodies: std::collections::BTreeSet<String>,
}

impl Session {
    /// The bodies a delete command may take, as they are named now: each with the feature that
    /// made it, for [`Session::forget_deleted_bodies`].
    pub(crate) fn made_bodies(&self) -> Vec<(u64, String)> {
        self.world_state().map(|world| world.bodies.iter().map(|b| (b.feature, b.name.clone())).collect()).unwrap_or_default()
    }

    /// Forget how the deleted bodies `gone` were shown (hidden, locked, see-through), so a later
    /// body given one of their names starts shown. A name a body or a feature still holds stays.
    /// The delete's undo step keeps what it was.
    pub(crate) fn forget_deleted_bodies(&mut self, mut gone: std::collections::BTreeSet<String>) {
        // Which bodies still hold a name cannot be told: forget nothing.
        let Ok(world) = self.world_state() else { return };
        for body in &world.bodies {
            gone.remove(&body.name);
        }
        for name in self.doc.features.iter().flat_map(|f| f.stored_body_names()) {
            gone.remove(name);
        }
        self.forget_display_of(&gone);
    }

    /// The names the design before a delete (`doc`, with its model `state`) placed the bodies `gone`
    /// under, each given with the deleted feature that made it, for [`Session::forget_deleted_bodies`]. Found from the
    /// placements, as [`Session::made_bodies`] has no body that was not in the model at the delete
    /// (its feature suppressed, say). A body whose name a feature still holds is left out.
    pub(crate) fn placed_names_of_deleted(
        &self,
        (doc, state): (&solidcraft_doc::Document, &solidcraft_doc::ModelState),
        gone: &[(u64, String)],
    ) -> std::collections::BTreeSet<String> {
        let mut out = std::collections::BTreeSet::new();
        if gone.is_empty() || doc.occurrences.is_empty() {
            return out;
        }
        let held: std::collections::HashSet<&String> = self.doc.features.iter().flat_map(|f| f.stored_body_names()).collect();
        let mut by_component: std::collections::HashMap<u64, Vec<&str>> = std::collections::HashMap::new();
        for (feature, name) in gone.iter().filter(|(_, name)| !held.contains(name)) {
            by_component.entry(doc.body_component(name, *feature)).or_default().push(name);
        }
        let names = solidcraft_doc::WorldNames::new(doc, state);
        for (component, path, _) in doc.placements() {
            for body in by_component.get(&component).into_iter().flatten() {
                out.insert(names.name(body, component, &path));
            }
        }
        out
    }

    /// The same for bodies a Remove took out and placements a delete took, whose names their own
    /// features or components still list: only a body that is there now keeps its name. `moved`
    /// has the bodies the delete left under another name, old name to new: a component's first
    /// placement shows its bodies under their own names, so when it goes the next one takes them
    /// over, and what was hidden, locked or see-through follows each body to its new name.
    pub(crate) fn forget_removed_bodies(&mut self, mut gone: std::collections::BTreeSet<String>, moved: &std::collections::BTreeMap<String, String>) {
        let Ok(world) = self.world_state() else { return };
        for body in &world.bodies {
            gone.remove(&body.name);
        }
        // A name another body took over is there now, but what it marked is not that body.
        gone.extend(moved.values().cloned());
        self.follow_display_of(&gone, moved);
    }

    /// Whether a body named in `names` is hidden, locked or see-through, or was hidden or shown
    /// before Isolate: what [`Session::forget_deleted_bodies`] would forget of it.
    pub(crate) fn has_display_of(&self, names: &std::collections::BTreeSet<String>) -> bool {
        let visibility = &self.visibility;
        let listed = |list: &[String]| list.iter().any(|n| names.contains(n));
        if listed(&visibility.hidden_bodies)
            || listed(&visibility.locked_bodies)
            || visibility.before_isolate.as_ref().is_some_and(|before| listed(&before.hidden_bodies) || !before.shown_bodies.is_disjoint(names))
        {
            return true;
        }
        let mut opacity = (*visibility.opacity).clone();
        opacity.rename_bodies(&Default::default(), names);
        opacity != *visibility.opacity
    }

    /// Forget how the bodies shown under the names `gone` were shown, whoever has the names now.
    pub(crate) fn forget_display_of(&mut self, gone: &std::collections::BTreeSet<String>) {
        self.follow_display_of(gone, &Default::default());
    }

    /// What is hidden, locked or see-through by name goes with the bodies `gone` and follows those
    /// `moved` to another name.
    fn follow_display_of(&mut self, gone: &std::collections::BTreeSet<String>, moved: &std::collections::BTreeMap<String, String>) {
        if gone.is_empty() && moved.is_empty() {
            return;
        }
        let follow = |n: &mut String| match moved.get(n) {
            Some(new) => {
                n.clone_from(new);
                true
            }
            None => !gone.contains(n),
        };
        let visibility = &mut self.visibility;
        visibility.hidden_bodies.retain_mut(follow);
        visibility.locked_bodies.retain_mut(follow);
        let mut together: Vec<String> = std::mem::take(&mut self.bodies_hidden_together).into_iter().collect();
        together.retain_mut(follow);
        self.bodies_hidden_together = together.into_iter().collect();
        if let Some(before) = visibility.before_isolate.as_mut() {
            before.hidden_bodies.retain_mut(follow);
            let mut shown: Vec<String> = std::mem::take(&mut before.shown_bodies).into_iter().collect();
            shown.retain_mut(follow);
            before.shown_bodies = shown.into_iter().collect();
        }
        // Only the live percentages: a copy's start (`opacity_base`) keeps them, so that taking the
        // copy in sees the removal (`accept_computed`).
        {
            let set = &mut self.visibility.opacity;
            let mut opacity = (**set).clone();
            opacity.rename_bodies(moved, gone);
            if opacity != **set {
                *set = std::sync::Arc::new(opacity);
            }
        }
        self.refresh_display();
    }

    /// Simultaneous batch variant for `rename_import_bodies_batch`: updates hidden/isolated bodies,
    /// opacity, selection, locked bodies, and control-net faces by placed world name in a single
    /// pass so chains and cycles never clobber or swap entries.
    pub(crate) fn follow_body_renames_batch(
        &mut self,
        previous: &solidcraft_doc::Document,
        state: &solidcraft_doc::ModelState,
        renames: &std::collections::BTreeMap<String, String>,
    ) {
        if renames.is_empty() {
            return;
        }
        self.remap_hidden_bodies_map(previous, state, renames);
    }

    pub(crate) fn remap_inspection_bodies(
        &mut self,
        previous: &solidcraft_doc::Document,
        state: &solidcraft_doc::ModelState,
        renames: &std::collections::BTreeMap<String, String>,
    ) {
        self.rename_comb_bodies(renames);
        let wanted: std::collections::BTreeSet<&str> = self.control_nets.iter().map(|k| k.body.as_str()).collect();
        if wanted.is_empty() {
            return;
        }
        let (names, _) = Self::placed_body_renames(&self.doc, previous, state, renames, &wanted, false);
        self.rename_control_nets(&names);
    }

    fn rename_control_nets(&mut self, names: &std::collections::BTreeMap<String, String>) {
        for k in &mut self.control_nets {
            if let Some(new) = names.get(k.body.as_str()) {
                k.body.clone_from(new);
            }
        }
    }

    /// Keep both the live cut and named sections on the same placements.
    pub(crate) fn remap_section_bodies(
        &mut self,
        previous: &solidcraft_doc::Document,
        state: &solidcraft_doc::ModelState,
        renames: &std::collections::BTreeMap<String, String>,
    ) {
        let saved = self.doc.saved_sections.iter().flat_map(|s| &s.planes).map(|p| &p.scope);
        let names = Self::section_renames(previous, &self.doc, state, renames, self.section_scopes.values().chain(saved));
        if names.is_empty() {
            return;
        }
        for scope in self.section_scopes.values_mut() {
            rename_scope(scope, &names);
        }
        if !self.doc.saved_sections.is_empty() {
            for plane in self.doc_mut().saved_sections.iter_mut().flat_map(|s| &mut s.planes) {
                rename_scope(&mut plane.scope, &names);
            }
        }
    }

    /// Whether the section on show cuts the bodies `scopes` said in the design `previous`, under
    /// the names they have now.
    pub(crate) fn cuts_same_bodies(&self, scopes: &crate::SectionScopes, previous: &solidcraft_doc::Document) -> bool {
        if *scopes == self.section_scopes {
            return true;
        }
        let renames = previous.body_renames_to(&self.doc);
        let names = Self::section_renames(previous, &self.doc, &self.model.state(), &renames, scopes.values());
        let mut scopes = scopes.clone();
        for scope in scopes.values_mut() {
            rename_scope(scope, &names);
        }
        scopes == self.section_scopes
    }

    /// The worker has no live section. Translate the cut as it stands at acceptance
    /// into each step's names. Record only the steps that actually change its scope.
    pub(crate) fn accept_section_renames(
        &mut self,
        computed: &mut Self,
        state: &solidcraft_doc::ModelState,
        renames: &std::collections::BTreeMap<String, String>,
    ) {
        let translated = |doc: &solidcraft_doc::Document, changes: &_| {
            let names = Self::section_renames(&self.doc, doc, state, changes, self.section_scopes.values());
            let mut scopes = self.section_scopes.clone();
            for scope in scopes.values_mut() {
                rename_scope(scope, &names);
            }
            scopes
        };
        let latest = translated(&computed.doc, renames);
        let mut after = &latest;
        for step in computed.undo.iter_mut().rev() {
            if step.part.is_some() {
                continue;
            }
            let scopes = translated(&step.doc, &self.doc.body_renames_to(&step.doc));
            if &scopes != after {
                let before = step.section.insert(crate::SectionState { scopes, ..self.section_state() });
                after = &before.scopes;
            }
        }
        self.section_scopes = latest;
    }

    fn section_renames<'a>(
        previous: &solidcraft_doc::Document,
        current: &solidcraft_doc::Document,
        state: &solidcraft_doc::ModelState,
        renames: &std::collections::BTreeMap<String, String>,
        scopes: impl Iterator<Item = &'a solidcraft_doc::saved_sections::SectionScope>,
    ) -> std::collections::BTreeMap<String, String> {
        use solidcraft_doc::saved_sections::SectionScope;
        let wanted = scopes
            .filter_map(|scope| match scope {
                SectionScope::All => None,
                SectionScope::Include(bodies) | SectionScope::Exclude(bodies) => Some(bodies),
            })
            .flatten()
            .map(String::as_str)
            .collect::<std::collections::BTreeSet<_>>();
        if wanted.is_empty() {
            return Default::default();
        }
        Self::placed_body_renames(current, previous, state, renames, &wanted, true).0
    }

    fn rename_comb_bodies(&mut self, renames: &std::collections::BTreeMap<String, String>) {
        if renames.is_empty() {
            return;
        }
        if let Some(view) = &self.comb
            && view.picks.iter().filter_map(|p| p.body_target()).any(|target| renames.contains_key(&target.body))
        {
            let mut picks = view.picks.clone();
            for target in picks.iter_mut().filter_map(|p| p.body_target_mut()) {
                if let Some(new) = renames.get(&target.body) {
                    target.body.clone_from(new);
                }
            }
            self.comb = Some(std::sync::Arc::new(crate::CombView {
                picks,
                density: view.density,
                length: view.length,
                fixed_scale: view.fixed_scale,
                sampled: Default::default(),
            }));
        }
    }

    fn placed_body_renames(
        current: &solidcraft_doc::Document,
        previous: &solidcraft_doc::Document,
        state: &solidcraft_doc::ModelState,
        renames: &std::collections::BTreeMap<String, String>,
        wanted: &std::collections::BTreeSet<&str>,
        include_suppressed: bool,
    ) -> (std::collections::BTreeMap<String, String>, std::collections::BTreeSet<String>) {
        if renames.is_empty() {
            if previous.occurrences == current.occurrences {
                return (std::collections::BTreeMap::new(), std::collections::BTreeSet::new());
            }
            let old_names: std::collections::BTreeMap<_, _> = previous.occurrences.iter().map(|o| (o.id, &o.name)).collect();
            if !current.occurrences.iter().any(|o| old_names.get(&o.id).is_some_and(|name| **name != o.name)) {
                return (std::collections::BTreeMap::new(), std::collections::BTreeSet::new());
            }
        }
        let mut renamed = state.clone();
        if !renames.is_empty() {
            for body in &mut renamed.bodies {
                if let Some(new) = renames.get(body.name.as_str()) {
                    body.name.clone_from(new);
                }
            }
        }
        let mut names = std::collections::BTreeMap::new();
        let mut destinations = std::collections::BTreeSet::new();
        let (before, after) = (solidcraft_doc::WorldNames::new(previous, state), solidcraft_doc::WorldNames::new(current, &renamed));
        let owners = previous.model_body_components(state);
        let mut by_component: std::collections::HashMap<u64, Vec<&str>> = std::collections::HashMap::new();
        for (body, owner) in state.bodies.iter().zip(owners) {
            by_component.entry(owner).or_default().push(&body.name);
        }
        // A suppressed feature still owns its pinned names, but has no evaluated bodies.
        // Use the same placement paths and canonical names as for a live body. A name in
        // use by a live body always belongs to that body.
        if include_suppressed && previous.occurrences != current.occurrences {
            let live = state.bodies_by_name();
            for feature in previous.features.iter().filter(|f| f.suppressed) {
                for name in feature.body_names.iter().chain(&feature.kept_names) {
                    if !name.is_empty() && !live.contains_key(name.as_str()) {
                        let owner = previous.body_components.get(name).copied().unwrap_or(feature.component);
                        by_component.entry(owner).or_default().push(name);
                    }
                }
            }
        }
        for (component, path, _) in previous.placements() {
            for body in by_component.get(&component).into_iter().flatten().copied() {
                let old = before.name(body, component, &path);
                let source = renames.get(body).map_or(body, String::as_str);
                let new = after.name(source, component, &path);
                if old != new {
                    destinations.insert(new.clone());
                }
                if wanted.contains(old.as_str()) {
                    names.insert(old, new);
                }
            }
        }
        (names, destinations)
    }

    /// Hidden names and the bodies the selection names follow the same body and exact
    /// occurrence path through a rename (#9737: a selected body stays selected under its new
    /// name, so Delete hits the body the user actually selected, never one that later takes
    /// the old name). Undo history restores visibility separately. Never parse display labels:
    /// ambiguous labels and names containing slashes use the document's canonical naming.
    pub(crate) fn remap_hidden_bodies_map(
        &mut self,
        previous: &solidcraft_doc::Document,
        state: &solidcraft_doc::ModelState,
        renames: &std::collections::BTreeMap<String, String>,
    ) {
        self.rename_comb_bodies(renames);
        let selected: std::collections::BTreeSet<&str> = self.selection.iter().filter_map(|s| s.body_name()).collect();
        // The bodies Unisolate will hide again follow renames too (#8120).
        let before_isolate = self.visibility.before_isolate.as_ref().map_or(&[][..], |before| before.hidden_bodies.as_slice());
        let shown_before = self.visibility.before_isolate.as_ref().map(|before| &before.shown_bodies);
        let mut wanted: std::collections::BTreeSet<&str> = self
            .visibility
            .hidden_bodies
            .iter()
            .chain(before_isolate)
            .chain(shown_before.into_iter().flatten())
            .chain(self.visibility.opacity.bodies().keys())
            .chain(self.opacity_base.bodies().keys())
            .chain(self.visibility.locked_bodies.iter())
            .chain(&self.bodies_hidden_together)
            .chain(self.control_nets.iter().map(|k| &k.body))
            .map(String::as_str)
            .collect();
        wanted.extend(selected);
        if wanted.is_empty() {
            return;
        }
        let (names, destinations) = Self::placed_body_renames(&self.doc, previous, state, renames, &wanted, false);
        if names.is_empty() && destinations.is_empty() {
            return;
        }
        let remap = |hidden: &mut String| {
            if let Some(new) = names.get(hidden) {
                hidden.clone_from(new);
                true
            } else {
                // A deleted body's hidden name can be reused (#10163). Only a current
                // body's hide follows into that name; a stale entry must not hide it.
                !destinations.contains(hidden)
            }
        };
        self.visibility.hidden_bodies.retain_mut(remap);
        self.visibility.locked_bodies.retain_mut(remap);
        if let Some(before) = self.visibility.before_isolate.as_mut() {
            before.hidden_bodies.retain_mut(remap);
            let mut shown: Vec<String> = std::mem::take(&mut before.shown_bodies).into_iter().collect();
            shown.retain_mut(remap);
            before.shown_bodies = shown.into_iter().collect();
        }
        let mut together: Vec<String> = std::mem::take(&mut self.bodies_hidden_together).into_iter().collect();
        together.retain_mut(remap);
        self.bodies_hidden_together = together.into_iter().collect();
        for set in [&mut self.visibility.opacity, &mut self.opacity_base] {
            let mut opacity = (**set).clone();
            opacity.rename_bodies(&names, &destinations);
            if opacity != **set {
                *set = opacity.into();
            }
        }
        for sel in &mut self.selection {
            let name = match sel {
                Sel::Body { name } => name,
                Sel::Face { body, .. }
                | Sel::Edge { body, .. }
                | Sel::Vertex { body, .. }
                | Sel::CutFace { body, .. }
                | Sel::CutEdge { body, .. }
                | Sel::CutVertex { body, .. } => body,
                _ => continue,
            };
            if let Some(new) = names.get(name.as_str()) {
                name.clone_from(new);
            }
        }
        self.rename_control_nets(&names);
    }

    /// Every body's name in the placed design, by the body and the placement that shows it.
    pub(crate) fn placed_body_names(&self) -> PlacedNames {
        let st = self.model.state();
        let components = self.doc.model_body_components(&st);
        let names = solidcraft_doc::WorldNames::new(&self.doc, &st);
        // The bodies each placement shows, in the model's order: naming every placement reads
        // its own bodies once, not every body of the design for each placement (#1147).
        let mut by_component: std::collections::HashMap<u64, Vec<&str>> = std::collections::HashMap::new();
        for (body, component) in st.bodies.iter().zip(&components) {
            by_component.entry(*component).or_default().push(&body.name);
        }
        let mut out = PlacedNames::new();
        for (component, path, _) in self.doc.placements() {
            for body in by_component.get(&component).into_iter().flatten().copied() {
                out.insert((body.to_string(), path.clone()), names.name(body, component, &path));
            }
        }
        out
    }

    /// A copy of the placement `from` placed at `to` is marked as `from` is (#25107): each body
    /// hidden, locked or drawn see-through itself under `from` (`before`: the names then, `marks`:
    /// what marks them) marks its copy so, which `body` and `occurrence` name in the copy (`None`:
    /// not copied).
    pub(crate) fn mark_copied_bodies(
        &mut self,
        before: &PlacedNames,
        marks: &BodyMarks,
        (from, to): (&[u64], &[u64]),
        body: impl Fn(&str) -> Option<String>,
        occurrence: impl Fn(u64) -> Option<u64>,
    ) {
        if marks.is_empty() {
            return;
        }
        let after = self.placed_body_names();
        let mut opacity = (*self.visibility.opacity).clone();
        let (mut hid, mut changed) = (false, false);
        for ((source, path), world) in before {
            let Some(rest) = path.strip_prefix(from) else { continue };
            let percent = marks.opacity.get(world).copied();
            if !marks.hidden.contains(world) && !marks.locked.contains(world) && percent.is_none() {
                continue;
            }
            let Some(copy) = body(source) else { continue };
            let Some(rest) = rest.iter().map(|o| occurrence(*o)).collect::<Option<Vec<u64>>>() else { continue };
            let path = [to, &rest].concat();
            let Some(name) = after.get(&(copy, path)) else { continue };
            if marks.hidden.contains(world) && !self.visibility.hidden_bodies.contains(name) {
                self.visibility.hidden_bodies.push(name.clone());
                hid = true;
            }
            if marks.locked.contains(world) && !self.visibility.locked_bodies.contains(name) {
                self.visibility.locked_bodies.push(name.clone());
            }
            if let Some(percent) = percent.filter(|p| opacity.body(name) != *p) {
                opacity.set_body(name, percent);
                changed = true;
            }
        }
        if changed {
            self.visibility.opacity = opacity.into();
        }
        if hid || changed {
            self.refresh_display();
        }
    }

    /// The placements and browser folders hidden inside the placement `from` are hidden in its copy
    /// placed at `to` as well (#37526). `from` hidden itself does not hide the copy. `occurrence`
    /// names a placement in the copy (`None`: not copied); `groups`: the copy has the same browser
    /// groups, so a hidden one is hidden there too.
    pub(crate) fn hide_copied_placements(&mut self, (from, to): (&[u64], &[u64]), groups: bool, occurrence: impl Fn(u64) -> Option<u64>) {
        let copied = |path: &[u64]| -> Option<Vec<u64>> {
            let rest = path.strip_prefix(from)?.iter().map(|o| occurrence(*o)).collect::<Option<Vec<u64>>>()?;
            Some([to, &rest].concat())
        };
        let v = &self.visibility;
        let mut paths: Vec<Vec<u64>> = v.hidden_occurrences.iter().filter(|p| p.len() > from.len()).filter_map(|p| copied(p)).collect();
        let mut folders: Vec<String> = v
            .hidden_folders
            .iter()
            .filter_map(|key| {
                let (scope, folder) = key.strip_prefix("o:")?.rsplit_once('/')?;
                let group = folder.strip_prefix('g').is_some_and(|id| id.parse::<u64>().is_ok());
                let path = scope.split('/').map(|id| id.parse().ok()).collect::<Option<Vec<u64>>>()?;
                (groups || !group).then(|| copied(&path)).flatten().map(|path| format!("{}/{folder}", Self::folder_scope(&path)))
            })
            .collect();
        paths.retain(|p| !v.hidden_occurrences.contains(p));
        folders.retain(|k| !v.hidden_folders.contains(k));
        if paths.is_empty() && folders.is_empty() {
            return;
        }
        self.visibility.hidden_occurrences.extend(paths);
        self.visibility.hidden_folders.extend(folders);
        self.refresh_display();
    }

    /// The bodies' display opacity follows their names through a move of placements (`moves`: each
    /// one's path before and after), which can change how a body in them is told apart from its
    /// copies. `before`: their names before the move.
    pub(crate) fn follow_moved_body_opacity(&mut self, before: &PlacedNames, moves: &[(Vec<u64>, Vec<u64>)]) {
        if self.visibility.opacity.bodies().is_empty() {
            return;
        }
        let mut renamed = std::collections::BTreeMap::new();
        for ((body, path), new) in self.placed_body_names() {
            let mut was = path;
            for (old, new) in moves.iter().rev() {
                if let Some(rest) = was.strip_prefix(new.as_slice()) {
                    was = old.iter().chain(rest).copied().collect();
                }
            }
            if let Some(old) = before.get(&(body, was)).filter(|old| **old != new) {
                renamed.insert(old.clone(), new);
            }
        }
        if renamed.is_empty() {
            return;
        }
        let destinations = renamed.values().cloned().collect();
        let mut opacity = (*self.visibility.opacity).clone();
        opacity.rename_bodies(&renamed, &destinations);
        self.visibility.opacity = opacity.into();
    }

    /// Where component `component`'s first placement is shown: the design's own
    /// ([`solidcraft_doc::Document::component_transform`]) with a joint drag's shown frame over it
    /// ([`Session::drag_moves`]), so what is drawn in the component's frame (its construction
    /// geometry) follows the part while it is dragged. While the active configuration suppresses
    /// that placement, the first one placed now
    /// ([`solidcraft_doc::Document::first_placed_path`]): the world has the component's
    /// construction geometry there, and a feature that reads it finds it there.
    pub fn shown_component_transform(&self, component: u64) -> Mat {
        let moves = self.drag_moves();
        let path = self.doc.first_placed_path(component);
        if moves.is_empty() && path == self.doc.first_path(component) {
            return self.doc.component_transform(component);
        }
        let mut world = IDENTITY;
        for id in path {
            let Some(o) = self.doc.occurrences.iter().find(|o| o.id == id) else { return self.doc.component_transform(component) };
            world = mat_mul(&world, moves.get(&id).unwrap_or(&o.transform));
        }
        world
    }

    /// [`Session::occurrence_placement`] as the view shows it: with a joint drag's shown frame
    /// over the moves not captured yet.
    pub fn shown_occurrence_placement(&self, path: &[u64]) -> Result<OccurrencePlacement> {
        let drag = self.drag_moves();
        if drag.is_empty() {
            return self.occurrence_placement(path);
        }
        let mut moves = self.pending_moves.clone();
        moves.extend(drag.iter().map(|(o, m)| (*o, *m)));
        // A motion preview can move the parent and pose its inner part in the same frame.
        self.occurrence_placement_among(path, &moves, &self.shown_poses())
    }

    /// Document with uncaptured occurrence positions applied, without changing saved geometry.
    /// The document as it is shown, without changing the design: with the occurrence positions
    /// not captured yet, and with the poses a previewed motion shows in place of the design's
    /// own ([`Session::pending_poses`]).
    pub fn placed_document(&self) -> std::borrow::Cow<'_, solidcraft_doc::Document> {
        self.document_with(&self.pending_moves)
    }

    /// [`Session::placed_document`] with a joint drag's shown frame over it
    /// ([`Session::drag_moves`]): where [`Session::world_state`] has each placement.
    pub(crate) fn shown_document(&self) -> std::borrow::Cow<'_, solidcraft_doc::Document> {
        let drag = self.drag_moves();
        if drag.is_empty() {
            return self.placed_document();
        }
        self.document_with(&self.pending_moves.iter().chain(drag).map(|(o, m)| (*o, *m)).collect())
    }

    /// The document with the occurrences `moves` where those have them, and the poses a previewed
    /// motion shows.
    fn document_with(&self, moves: &std::collections::BTreeMap<u64, Mat>) -> std::borrow::Cow<'_, solidcraft_doc::Document> {
        if moves.is_empty() && self.pending_poses.is_none() {
            return std::borrow::Cow::Borrowed(&self.doc);
        }
        let mut doc = (*self.doc).clone();
        for o in &mut doc.occurrences {
            if let Some(transform) = moves.get(&o.id) {
                o.transform = *transform;
            }
        }
        if self.pending_poses.is_some() {
            doc.assembly.poses = self.shown_poses().into_owned();
        }
        // A move comes before the pose a flexible occurrence has for the part, as in the world.
        for pose in &mut doc.assembly.poses {
            if let Some(transform) = moves.get(&pose.inner) {
                pose.transform = *transform;
            }
        }
        std::borrow::Cow::Owned(doc)
    }

    /// The poses the world shows for the copies that flexible occurrences of linked
    /// subassemblies have of their parts: a previewed motion's ([`Session::pending_poses`]) in
    /// place of the design's own, in the order lookups search them, whoever listed them. What
    /// [`Self::placed_document`] has, for a lookup that needs no copy of the design.
    pub(crate) fn shown_poses(&self) -> std::borrow::Cow<'_, [solidcraft_doc::joints::PlacedPose]> {
        match &self.pending_poses {
            Some(poses) => solidcraft_doc::joints::Assembly::poses_in_order(poses),
            None => std::borrow::Cow::Borrowed(self.doc.assembly.poses.as_slice()),
        }
    }

    /// Whether an exploded view shows a part elsewhere than the design has it: not one whose parts were all moved
    /// since, whose placements stay in [`Session::exploded`] until the view is left.
    pub fn shown_apart(&self) -> bool {
        self.pending_moves.iter().any(|(id, m)| self.exploded.get(id) == Some(m))
    }

    /// The occurrence moves of the design not captured yet: `pending_moves` without the
    /// placements the exploded view shows ([`Session::exploded`]), which are display only. An
    /// entry the exploded view put there and nothing has moved since is left out; one moved since
    /// (dragged, played) is a move like any other.
    pub fn uncaptured_moves(&self) -> std::borrow::Cow<'_, std::collections::BTreeMap<u64, Mat>> {
        if !self.shown_apart() {
            return std::borrow::Cow::Borrowed(&self.pending_moves);
        }
        std::borrow::Cow::Owned(self.pending_moves.iter().filter(|(id, m)| self.exploded.get(id) != Some(*m)).map(|(id, m)| (*id, *m)).collect())
    }

    /// The document with the design's own uncaptured moves applied ([`Session::uncaptured_moves`]):
    /// [`Session::placed_document`] without the exploded view, for what reports the design's
    /// placements or works a new placement out from them.
    pub fn design_document(&self) -> std::borrow::Cow<'_, solidcraft_doc::Document> {
        let moves = self.uncaptured_moves();
        if moves.is_empty() {
            return std::borrow::Cow::Borrowed(&self.doc);
        }
        let mut doc = (*self.doc).clone();
        for o in &mut doc.occurrences {
            if let Some(transform) = moves.get(&o.id) {
                o.transform = *transform;
            }
        }
        std::borrow::Cow::Owned(doc)
    }

    /// Resolve only the supplied path, never an exponentially expanded assembly: placed where
    /// it is shown (uncaptured moves, the exploded view and the poses a previewed motion shows
    /// included, as [`Self::placed_document`] has them).
    /// The placement index answers from lookups; the plain walk stays as the fallback and the error reporter.
    pub fn occurrence_placement(&self, path: &[u64]) -> Result<OccurrencePlacement> {
        if !path.is_empty()
            && path.len() <= 64
            && let Some(placement) = self.occurrence_placement_indexed(path)
        {
            return Ok(placement);
        }
        self.occurrence_placement_walk(path)
    }

    /// [`Self::occurrence_placement`] through [`PlacementIndex`]: the path walk multiplies
    /// transforms as the plain walk does, but occurrences, components and body names are
    /// lookups. `None` for any path the index can't answer, so the walk reports the exact error.
    fn occurrence_placement_indexed(&self, path: &[u64]) -> Option<OccurrencePlacement> {
        let mut guard = self.placement_index()?;
        let index = guard.as_mut()?;
        let mut component = 0;
        let mut world = IDENTITY;
        let mut parent_world = IDENTITY;
        let mut leaf = None;
        // Where the world shows a copy: a previewed motion's poses in place of the design's own.
        let poses = self.shown_poses();
        for (k, id) in path.iter().enumerate() {
            let i = *index.by_parent_id.get(&(component, *id))?;
            let o = &index.doc.occurrences[i];
            if !index.components.contains(&o.component) {
                return None;
            }
            parent_world = world;
            // Inside a flexible occurrence of a linked subassembly: where that occurrence has it.
            let own = solidcraft_doc::Document::posed_local_among(&poses, path.get(..=k).unwrap_or_default(), o);
            world = mat_mul(&world, self.pending_moves.get(id).unwrap_or(&own));
            if world.iter().flatten().any(|x| !x.is_finite()) {
                return None;
            }
            leaf = Some(i);
            component = o.component;
        }
        let leaf = leaf?;
        let bodies = index.bodies_alone(path, component).to_vec();
        let leaf = &index.doc.occurrences[leaf];
        Some(OccurrencePlacement {
            occurrence: leaf.id,
            component,
            path: path.to_vec(),
            name: leaf.name.clone(),
            world,
            local: self.pending_moves.get(&leaf.id).copied().unwrap_or_else(|| solidcraft_doc::Document::posed_local_among(&poses, path, leaf)),
            parent_world,
            grounded: leaf.grounded,
            bodies,
        })
    }

    /// The placement index for the current document and model, built on first use.
    fn placement_index(&self) -> Option<std::sync::MutexGuard<'_, Option<PlacementIndex>>> {
        let model = self.model.state();
        let mut guard = self.placement_index_cache.lock().ok()?;
        let index = guard.get_or_insert_with(|| PlacementIndex::new(&self.doc, &model));
        if !index.matches(self, &model) {
            *index = PlacementIndex::new(&self.doc, &model);
        }
        Some(guard)
    }

    /// The plain walk over `doc.occurrences`, kept as the fallback for paths the index can't
    /// answer and as the reference the indexed answers are checked against (#7502).
    pub(crate) fn occurrence_placement_walk(&self, path: &[u64]) -> Result<OccurrencePlacement> {
        self.occurrence_placement_among(path, &self.pending_moves, &self.shown_poses())
    }

    /// [`Session::occurrence_placement`] with the occurrences moved by `moves` instead of
    /// `pending_moves` (the design's own, [`Session::uncaptured_moves`], for what reports the
    /// design's placements), and in the design's own poses whatever a previewed motion shows.
    /// The placement index holds `pending_moves`, so this walks the path.
    pub fn occurrence_placement_with(&self, path: &[u64], moves: &std::collections::BTreeMap<u64, Mat>) -> Result<OccurrencePlacement> {
        self.occurrence_placement_among(path, moves, &self.doc.assembly.poses)
    }

    /// The walk of `path` with the occurrences moved by `moves`, and with the copies that
    /// flexible occurrences of linked subassemblies have of their parts in `poses`: the ones
    /// shown, or the design's own.
    fn occurrence_placement_among(
        &self,
        path: &[u64],
        moves: &std::collections::BTreeMap<u64, Mat>,
        poses: &[solidcraft_doc::joints::PlacedPose],
    ) -> Result<OccurrencePlacement> {
        if path.is_empty() || path.len() > 64 {
            return Err(invalid("occurrence path must contain 1..64 ids"));
        }
        let mut component = 0;
        let mut world = IDENTITY;
        let mut parent_world = IDENTITY;
        let mut seen = std::collections::BTreeSet::new();
        let inactive = self.doc.inactive_pattern_occurrences();
        for (k, id) in path.iter().enumerate() {
            if !seen.insert(*id) {
                return Err(invalid("occurrence path repeats an id"));
            }
            let o = self
                .doc
                .occurrences
                .iter()
                .find(|o| o.id == *id && o.parent == component && !inactive.contains(id))
                .ok_or_else(|| invalid("occurrence path has a missing or mismatched parent"))?;
            if !self.doc.components.iter().any(|c| c.id == o.component) {
                return Err(invalid("occurrence path has a missing component"));
            }
            parent_world = world;
            // Inside a flexible occurrence of a linked subassembly: where that occurrence has it.
            let own = solidcraft_doc::Document::posed_local_among(poses, path.get(..=k).unwrap_or_default(), o);
            world = mat_mul(&world, moves.get(id).unwrap_or(&own));
            if world.iter().flatten().any(|x| !x.is_finite()) {
                return Err(invalid("occurrence path has a non-finite transform"));
            }
            component = o.component;
        }
        let leaf = self.doc.occurrences.iter().find(|o| Some(&o.id) == path.last()).ok_or_else(|| invalid("occurrence path has no leaf"))?;
        let state = self.model.state();
        let names = solidcraft_doc::WorldNames::new(&self.doc, &state);
        let bodies = state
            .bodies
            .iter()
            .filter(|b| self.doc.model_body_component(b) == component)
            .map(|b| OccurrenceBody { source: b.name.clone(), world: names.name(&b.name, component, path) })
            .collect();
        Ok(OccurrencePlacement {
            occurrence: leaf.id,
            component,
            path: path.to_vec(),
            name: leaf.name.clone(),
            world,
            local: moves.get(&leaf.id).copied().unwrap_or_else(|| solidcraft_doc::Document::posed_local_among(poses, path, leaf)),
            parent_world,
            grounded: leaf.grounded,
            bodies,
        })
    }

    /// Is the leaf of `path` placed inside a component that has more than one placement? Its
    /// transform lives in that shared definition, so moving it moves it in every placement.
    /// Top-level placements and unknown ids are never shared.
    pub fn occurrence_shared(&self, path: &[u64]) -> bool {
        let Some((_, ancestors)) = path.split_last() else { return false };
        ancestors.iter().take(64).any(|id| {
            self.doc
                .occurrences
                .iter()
                .find(|o| o.id == *id)
                .is_some_and(|a| self.doc.occurrences.iter().filter(|o| o.component == a.component).nth(1).is_some())
        })
    }

    /// Children are definitions shared by every placement of the parent component.
    pub fn occurrence_children(&self, path: &[u64]) -> Result<Vec<OccurrencePlacement>> {
        let component = if path.is_empty() { 0 } else { self.occurrence_placement(path)?.component };
        self.doc
            .active_occurrences()
            .filter(|o| o.parent == component)
            .map(|o| {
                let mut child = path.to_vec();
                child.push(o.id);
                self.occurrence_placement(&child)
            })
            .collect()
    }

    /// Bounded descendant expansion. Never return an incomplete selection or bounds list.
    pub fn occurrence_bodies(&self, path: &[u64], descendants: bool) -> Result<Vec<String>> {
        Ok(self.occurrence_bodies_shared(path, descendants)?.to_vec())
    }

    /// [`Self::occurrence_bodies`], shared and remembered until the document, the evaluated
    /// model or the pending moves change: a nested placement's subtree is walked once, not on
    /// every frame that lights it (a browser row under the pointer, the active placement; #3892).
    pub fn occurrence_bodies_shared(&self, path: &[u64], descendants: bool) -> Result<std::sync::Arc<[String]>> {
        let model = self.model.state();
        let key = (path.to_vec(), descendants);
        if let Ok(cache) = self.occurrence_bodies_cache.lock()
            && let Some(bodies) = cache.as_ref().filter(|c| c.matches(self, &model)).and_then(|c| c.bodies.get(&key))
        {
            return Ok(bodies.clone());
        }
        let bodies: std::sync::Arc<[String]> = self.expand_occurrence_bodies(path, descendants)?.into();
        if let Ok(mut cache) = self.occurrence_bodies_cache.lock() {
            if cache.as_ref().is_none_or(|c| !c.matches(self, &model)) {
                *cache = Some(OccurrenceBodiesCache {
                    doc: self.doc.clone(),
                    model,
                    pending_moves: self.pending_moves.clone(),
                    bodies: std::collections::HashMap::new(),
                });
            }
            if let Some(cache) = cache.as_mut() {
                if !cache.bodies.contains_key(&key) && cache.bodies.len() >= OCCURRENCE_BODIES_CACHED {
                    // Retire the deepest path first, preferring direct-body answers over
                    // subtree answers at equal depth, then the greatest full key for a
                    // stable tie break. Broader assembly listings survive bursts of per-copy
                    // queries (#7502). Selecting a victim scans at most 256 cached keys,
                    // avoiding extra eviction bookkeeping while keeping the cache bounded.
                    if let Some(evict) =
                        cache.bodies.keys().max_by(|a, b| a.0.len().cmp(&b.0.len()).then_with(|| b.1.cmp(&a.1)).then_with(|| a.cmp(b))).cloned()
                    {
                        cache.bodies.remove(&evict);
                    }
                }
                cache.bodies.insert(key, bodies.clone());
            }
        }
        Ok(bodies)
    }

    fn expand_occurrence_bodies(&self, path: &[u64], descendants: bool) -> Result<Vec<String>> {
        if let Some(out) = self.expand_occurrence_bodies_indexed(path, descendants) {
            return Ok(out);
        }
        let mut stack = vec![self.occurrence_placement(path)?];
        let mut out = Vec::new();
        let mut count = 0;
        while let Some(placement) = stack.pop() {
            count += 1;
            if count > 100_000 || out.len() + placement.bodies.len() > 100_000 {
                return Err(invalid("occurrence expansion exceeds 100000 placements or bodies"));
            }
            out.extend(placement.bodies.into_iter().map(|b| b.world));
            if descendants {
                stack.extend(self.occurrence_children(&placement.path)?);
            }
        }
        Ok(out)
    }

    /// [`Self::expand_occurrence_bodies`] through [`PlacementIndex`]: children and bodies are
    /// lookups and each path is named once, so a listing costs the subtree's size, not the
    /// subtree times the design (#7502). `None` when the index can't answer (a lock miss, an
    /// invalid path, a cycle or a design over the limits), so the walk reports the exact error.
    fn expand_occurrence_bodies_indexed(&self, path: &[u64], descendants: bool) -> Option<Vec<String>> {
        if path.is_empty() {
            return None;
        }
        let mut guard = self.placement_index()?;
        let index = guard.as_mut()?;
        let mut component = 0;
        let mut world = IDENTITY;
        for id in path {
            let i = *index.by_parent_id.get(&(component, *id))?;
            let o = &index.doc.occurrences[i];
            if !index.components.contains(&o.component) {
                return None;
            }
            world = mat_mul(&world, self.pending_moves.get(id).unwrap_or(&o.transform));
            if world.iter().flatten().any(|x| !x.is_finite()) {
                return None;
            }
            component = o.component;
        }
        let mut stack = vec![(path.to_vec(), component, world)];
        let mut out = Vec::new();
        let mut count = 0;
        // One name index for the whole subtree, made when a path first needs it.
        let (doc, state) = (index.doc.clone(), index.state.clone());
        let mut names = None;
        while let Some((path, component, world)) = stack.pop() {
            count += 1;
            let bodies = index.bodies_at(&path, component, &mut names, &doc, &state);
            if count > 100_000 || out.len() + bodies.len() > 100_000 {
                return None;
            }
            out.extend(bodies.iter().map(|b| b.world.clone()));
            if descendants && path.len() < 64 {
                for child in index.children.get(&component).into_iter().flatten() {
                    if path.contains(child) {
                        return None;
                    }
                    let i = *index.by_parent_id.get(&(component, *child))?;
                    let o = &index.doc.occurrences[i];
                    if !index.components.contains(&o.component) {
                        return None;
                    }
                    let child_world = mat_mul(&world, self.pending_moves.get(child).unwrap_or(&o.transform));
                    if child_world.iter().flatten().any(|x| !x.is_finite()) {
                        return None;
                    }
                    let mut next = path.clone();
                    next.push(*child);
                    stack.push((next, o.component, child_world));
                }
            }
        }
        Some(out)
    }

    /// The world names of the bodies `features` made (#5099), in every placement of their
    /// component, or only in `placement` (a component and the path of one of its placements).
    pub fn feature_bodies(&self, features: &[u64], placement: Option<(u64, &[u64])>) -> Vec<String> {
        let state = self.model.state();
        let made: Vec<_> = state.bodies.iter().filter(|b| features.contains(&b.feature)).collect();
        if made.is_empty() {
            return Vec::new();
        }
        let placements = match placement {
            Some((component, path)) => vec![(component, path.to_vec())],
            None => self.doc.placements().into_iter().map(|(component, path, _)| (component, path)).collect(),
        };
        let mut out = Vec::new();
        for (component, path) in &placements {
            for b in made.iter().filter(|b| self.doc.model_body_component(b) == *component) {
                let name = self.doc.world_body_name(&state, &b.name, *component, path);
                if !out.contains(&name) {
                    out.push(name);
                }
            }
        }
        out
    }

    /// Selected authoring placement, or the compatible first-placement frame: that of the
    /// component's first placement that is placed now
    /// ([`solidcraft_doc::Document::first_placed_path`]), which is where its sketches are drawn
    /// while the active configuration suppresses its first placement.
    pub fn active_component_frame(&self) -> Mat {
        if let Some(path) = &self.active_occurrence_path
            && let Ok(p) = self.occurrence_placement(path)
            && p.component == self.active_component
        {
            return p.world;
        }
        let path = self.doc.first_placed_path(self.active_component);
        match self.occurrence_placement(&path) {
            Ok(p) => p.world,
            Err(_) => self.suppressed_placement_frame(&path),
        }
    }

    /// The frame of the active component while the active configuration suppresses every
    /// placement of it: that of its first placement `path` as the design has it, so what is made
    /// meanwhile from world coordinates stands where it was asked once a row places the component
    /// again. The identity for a path that places nothing for any other reason.
    fn suppressed_placement_frame(&self, path: &[u64]) -> Mat {
        let inactive = self.doc.inactive_pattern_occurrences();
        if !path.iter().any(|id| inactive.contains(id)) {
            return IDENTITY;
        }
        let stored = self.placed_document().stored_path_placement(path);
        stored.filter(|(component, m)| *component == self.active_component && m.iter().flatten().all(|x| x.is_finite())).map_or(IDENTITY, |(_, m)| m)
    }

    /// Names the placement the active component is edited at while none is chosen and its first
    /// placement is not placed (the active configuration suppresses it): its first placement that
    /// is placed now, as [`Self::active_path`] gives it. A row that suppresses the placement being
    /// edited so leaves the edit in the component, as a deleted placement does, and every reader
    /// that takes "none chosen" as the design's first placement reads the one that is shown.
    /// Nothing changes while the first placement is placed, or while none is.
    pub(crate) fn settle_active_placement(&mut self) {
        if self.active_component == 0 || self.active_occurrence_path.is_some() {
            return;
        }
        let placed = self.doc.first_placed_path(self.active_component);
        if placed != self.doc.first_path(self.active_component) {
            self.active_occurrence_path = Some(placed);
        }
    }

    /// The active component's placement as occurrence ids from the top: the one it was activated
    /// at while that still leads to it, else its first that is placed now. Empty for the design.
    pub fn active_path(&self) -> Vec<u64> {
        match &self.active_occurrence_path {
            Some(path) if self.doc.path_placement(path).is_some_and(|(component, _)| component == self.active_component) => path.clone(),
            _ => self.doc.first_placed_path(self.active_component),
        }
    }

    pub fn occurrence_visible(&self, path: &[u64]) -> bool {
        !self.visibility.hidden_occurrences.iter().any(|hidden| path.starts_with(hidden)) && !self.occurrence_folder_hidden(path)
    }

    /// Is any occurrence along `path` hidden by a `"components"` browser group (or an ancestor
    /// group of it) in its parent placement's scope?
    pub fn occurrence_folder_hidden(&self, path: &[u64]) -> bool {
        if self.visibility.hidden_folders.is_empty() || !self.doc.browser_groups.iter().any(|g| g.folder == "components") {
            return false;
        }
        let parents: Vec<(usize, u64, u64)> = {
            let guard = self.placement_index();
            let parent_by_id = guard.as_ref().and_then(|g| g.as_ref()).map(|idx| &idx.parent_by_id);
            path.iter()
                .enumerate()
                .filter_map(|(depth, &occ_id)| {
                    let parent_comp = match parent_by_id {
                        Some(map) => map.get(&occ_id).copied(),
                        None => self.doc.occurrences.iter().find(|o| o.id == occ_id).map(|o| o.parent),
                    }?;
                    Some((depth, occ_id, parent_comp))
                })
                .collect()
        };
        for (depth, occ_id, parent_comp) in parents {
            let Some(parent_path) = path.get(..depth) else { continue };
            let scope = Self::folder_scope(parent_path);
            if self.item_folder_hidden(&scope, parent_comp, "components", &occ_id.to_string()) {
                return true;
            }
        }
        false
    }

    pub fn occurrence_hidden(&self, path: &[u64]) -> bool {
        self.visibility.hidden_occurrences.iter().any(|hidden| hidden == path)
    }

    /// Is this placement turned off itself (Enable/Disable)? A placement above it may still
    /// disable it: [`Session::occurrence_enabled`].
    pub fn occurrence_disabled(&self, path: &[u64]) -> bool {
        self.visibility.disabled_occurrences.iter().any(|off| off == path)
    }

    /// Is this placement enabled: neither it nor a placement above it turned off?
    pub fn occurrence_enabled(&self, path: &[u64]) -> bool {
        !self.visibility.disabled_occurrences.iter().any(|off| path.starts_with(off))
    }

    /// Is body `name` (its world name) inside a disabled placement? Such a body is drawn
    /// see-through, and a click on its faces goes through to an enabled body behind it.
    pub fn body_disabled(&self, name: &str) -> bool {
        !self.visibility.disabled_occurrences.is_empty() && self.disabled_bodies().contains(name)
    }

    /// The world names of every body inside a disabled placement, worked out once per design
    /// and list: the viewport asks about every body several times a frame.
    pub fn disabled_bodies(&self) -> std::sync::Arc<std::collections::HashSet<String>> {
        let paths = &self.visibility.disabled_occurrences;
        if paths.is_empty() {
            return Default::default();
        }
        let Ok(mut cache) = self.disabled_cache.lock() else {
            // The lock is poisoned: worked out each time.
            return std::sync::Arc::new(self.work_out_disabled_bodies());
        };
        if let Some(c) = cache.as_ref()
            && c.revision == self.revision
            && &c.paths == paths
        {
            return c.bodies.clone();
        }
        let bodies = std::sync::Arc::new(self.work_out_disabled_bodies());
        *cache = Some(DisabledCache { revision: self.revision, paths: paths.clone(), bodies: bodies.clone() });
        bodies
    }

    fn work_out_disabled_bodies(&self) -> std::collections::HashSet<String> {
        let paths = &self.visibility.disabled_occurrences;
        let st = self.model.state();
        self.doc
            .body_frames_with_source(&st)
            .into_iter()
            .filter(|(_, _, _, path, _)| !path.is_empty() && paths.iter().any(|off| path.starts_with(off)))
            .map(|(name, ..)| name)
            .collect()
    }

    /// Number of placements affected by editing this shared occurrence definition, capped at
    /// [`usize::MAX`] as in [`Self::occurrence_id_scope_count`].
    pub fn occurrence_scope_count(&self, path: &[u64]) -> Result<usize> {
        let id = self.occurrence_placement(path)?.occurrence;
        self.occurrence_id_scope_count(id)
    }

    /// How many times this occurrence is placed through its parents. Very large counts saturate
    /// at [`usize::MAX`] so the Move and Delete warnings still recognise a shared child.
    pub fn occurrence_id_scope_count(&self, id: u64) -> Result<usize> {
        use std::collections::HashMap;

        if !self.doc.occurrences.iter().any(|o| o.id == id) {
            return Err(invalid("no occurrence"));
        }
        // Editing affects the stored definition, including copies outside the current history
        // position. Each placement of a parent contributes one copy of each of its children.
        let mut children = HashMap::<u64, Vec<_>>::new();
        for o in &self.doc.occurrences {
            children.entry(o.parent).or_default().push(o);
        }
        // Combine paths reaching the same component at the same depth. It can also be reached
        // at another depth, where the remaining allowance for its descendants is different.
        let mut parents = HashMap::from([(0, 1usize)]);
        let mut count = 0usize;
        for _ in 0..solidcraft_doc::MAX_PLACEMENT_DEPTH {
            let mut next = HashMap::<u64, usize>::new();
            for (parent, copies) in parents {
                for o in children.get(&parent).into_iter().flatten() {
                    if o.id == id {
                        count = count.saturating_add(copies);
                    }
                    if children.contains_key(&o.component) {
                        let n = next.entry(o.component).or_default();
                        *n = n.saturating_add(copies);
                    }
                }
            }
            if next.is_empty() {
                return Ok(count);
            }
            parents = next;
        }
        Err(invalid("occurrence scope exceeds 64 levels"))
    }

    /// The hidden joints, folders and bodies of the view, as sets: the browser asks about every
    /// joint of the design on every frame, and an answer that walked the hidden lists made a
    /// frame cost grow with the size of the design (#3892). The sets are built when the view
    /// changes and are kept until it changes again.
    fn visibility_index(&self) -> Option<std::sync::MutexGuard<'_, Option<VisibilityIndex>>> {
        let mut cache = self.visibility_index_cache.lock().ok()?;
        let v = &self.visibility;
        if cache.as_ref().is_none_or(|c| !c.matches(self.revision, v)) {
            // The design or the view changed. The sets are rebuilt only when the hidden lists
            // themselves changed: a change of the design alone leaves them alone.
            if cache.as_ref().is_some_and(|c| c.same_lists(v)) {
                if let Some(c) = cache.as_mut() {
                    c.restamp(self.revision, v);
                }
            } else {
                *cache = Some(VisibilityIndex::new(self.revision, v));
            }
        }
        Some(cache)
    }

    /// Whether a joint's glyph is drawn (`browser.visibility`). Hiding a joint only hides its
    /// drawing: it still constrains and drives the parts.
    /// Is the joint shown itself (its own eye; the Joints folder may still hide it)?
    pub fn joint_visible(&self, id: u64) -> bool {
        if let Some(cache) = self.visibility_index() {
            return cache.as_ref().is_none_or(|c| !c.joint_ids.contains(&id));
        }
        // The lock is poisoned: answer from the list itself.
        visibility_work::add(self.visibility.hidden_joints.len() as u64);
        !self.visibility.hidden_joints.contains(&id)
    }

    /// The eye on a named joint origin. Its placement and folders may still hide the triad.
    pub fn joint_origin_visible(&self, name: &str) -> bool {
        if let Some(cache) = self.visibility_index() {
            return cache.as_ref().is_none_or(|c| !c.joint_origin_names.contains(name));
        }
        visibility_work::add(self.visibility.hidden_joint_origins.len() as u64);
        !self.visibility.hidden_joint_origins.iter().any(|hidden| hidden == name)
    }

    /// Is the joint's glyph drawn: shown itself, with the design's Joints folder shown, and the
    /// one of the subassembly that owns it?
    pub fn joint_drawn(&self, id: u64) -> bool {
        if !self.joint_visible(id) || self.folder_hidden("c0/joints") {
            return false;
        }
        if !self.placed_joints_hidden() {
            return true;
        }
        let owner = self.doc.assembly.joints.iter().find(|j| j.id == id).map(|j| j.owner_path(&self.doc)).unwrap_or_default();
        !self.folder_hidden(&Session::joints_folder(&owner))
    }

    /// The key of the Joints folder of the assembly placed at `path` (the design's own when empty).
    pub fn joints_folder(path: &[u64]) -> String {
        format!("{}/joints", Session::folder_scope(path))
    }

    /// Is the Joints folder of any placement hidden? While none is, no joint's owner has to be
    /// worked out to know whether the joint is drawn.
    pub fn placed_joints_hidden(&self) -> bool {
        self.visibility.hidden_folders.iter().any(|key| key.starts_with("o:") && key.ends_with("/joints"))
    }

    /// Is a named joint origin's triad drawn: shown itself, its occurrence shown (with its
    /// parents), and the Joints folder shown in the design and on that placement? Hidden hardware
    /// keeps no triad.
    pub fn joint_origin_drawn(&self, name: &str) -> bool {
        let Some(o) = self.doc.assembly.origins.iter().find(|o| o.name == name) else { return false };
        if !self.joint_origin_visible(name) || self.folder_hidden("c0/joints") {
            return false;
        }
        if o.origin.occurrence == 0 {
            return true;
        }
        let Some(path) = self.joint_origin_placement(name) else { return false };
        self.occurrence_visible(&path) && !self.folder_hidden(&Session::joints_folder(&path))
    }

    /// Do the Joints folders that hold a named joint origin show: the design's, and that of the
    /// placement it sits on?
    pub fn joint_origin_folders_shown(&self, name: &str) -> bool {
        !self.folder_hidden("c0/joints")
            && !(self.placed_joints_hidden()
                && self.joint_origin_placement(name).is_some_and(|path| self.folder_hidden(&Session::joints_folder(&path))))
    }

    /// The placement a named joint origin sits on: its own, not its component's first one (copies
    /// hide separately). `None` for one on the design's own bodies.
    fn joint_origin_placement(&self, name: &str) -> Option<Vec<u64>> {
        let at = self.doc.assembly.origins.iter().find(|o| o.name == name)?.origin.occurrence;
        let occ = self.doc.occurrences.iter().find(|x| x.id == at)?;
        let mut path = self.doc.first_path(occ.parent);
        path.push(occ.id);
        Some(path)
    }

    /// The scope of a placement's browser folders and groups: `c0` for the design (an empty
    /// path), `o:<ids joined by />` for a placement.
    pub fn folder_scope(path: &[u64]) -> String {
        if path.is_empty() { "c0".to_string() } else { format!("o:{}", path.iter().map(u64::to_string).collect::<Vec<_>>().join("/")) }
    }

    /// Is a browser folder or group hidden itself (by tree key, see `Visibility::hidden_folders`)?
    pub fn folder_hidden(&self, key: &str) -> bool {
        // A component Origin folder: hidden by default, shown only by name (`shown_component_origins`).
        if let Some(path) = crate::origins::folder_path(key) {
            return !self.visibility.shown_component_origins.contains(&path);
        }
        if let Some(cache) = self.visibility_index() {
            return cache.as_ref().is_none_or(|c| c.folder_keys.contains(key));
        }
        // The lock is poisoned: answer from the list itself.
        visibility_work::add(self.visibility.hidden_folders.len() as u64);
        self.visibility.hidden_folders.iter().any(|k| k == key)
    }

    /// Is an item (its browser key: body name, feature id) hidden by its folder, or by a group
    /// of that folder it is in, at a placement scope ([`Self::folder_scope`])?
    pub fn item_folder_hidden(&self, scope: &str, component: u64, folder: &str, item: &str) -> bool {
        self.item_hiding_folder(scope, component, folder, item).is_some()
    }

    /// The tree key of the hidden folder or group that hides an item
    /// ([`Self::item_folder_hidden`]): its folder first, else the nearest hidden group around it.
    pub fn item_hiding_folder(&self, scope: &str, component: u64, folder: &str, item: &str) -> Option<String> {
        if self.visibility.hidden_folders.is_empty() {
            return None;
        }
        let hidden = |key: String| self.folder_hidden(&key).then_some(key);
        hidden(format!("{scope}/{folder}")).or_else(|| {
            self.doc.browser_groups.iter().filter(|g| g.component == component && g.folder == folder && g.has_item(item)).find_map(|g| {
                // A hidden group hides the groups inside it.
                std::iter::successors(Some(g.id), |id| self.doc.browser_group(*id).and_then(|g| g.parent))
                    .take(solidcraft_doc::MAX_GROUP_NESTING + 1)
                    .find_map(|id| hidden(format!("{scope}/g{id}")))
            })
        })
    }

    /// The tree key of the hidden folder or group that hides a body, by its name in the world.
    pub fn body_hiding_folder(&self, name: &str) -> Option<String> {
        if self.visibility.hidden_folders.is_empty() {
            return None;
        }
        self.read_hidden_by_parents(|bodies| bodies.get(name).cloned().flatten())
    }

    /// The placement a sketch or construction feature is drawn at: the active one while its
    /// component is being edited, else the component's first that is placed now, where the world
    /// state has it (empty for the design's own).
    pub fn feature_path(&self, component: u64) -> Vec<u64> {
        match &self.active_occurrence_path {
            _ if component == 0 => Vec::new(),
            Some(p) if self.active_component == component => p.clone(),
            _ => self.doc.first_placed_path(component),
        }
    }

    /// Is the sketch's own eye hidden here, independent of its folders and placement?
    /// Without a path, use the placement where the sketch itself is drawn.
    pub fn sketch_hidden(&self, id: u64, path: Option<&[u64]>) -> bool {
        self.visibility.hidden_sketches.contains(&id)
            || self.visibility.hidden_sketch_copies.get(&id).is_some_and(|paths| match path {
                Some(path) => paths.contains(path),
                None => paths.contains(&self.feature_path(self.doc.feature(id).map_or(0, |f| f.component))),
            })
    }

    /// Is the placement a sketch or construction feature is drawn at shown?
    pub fn feature_placement_visible(&self, id: u64) -> bool {
        if self.visibility.hidden_occurrences.is_empty() && self.visibility.hidden_folders.is_empty() {
            return true;
        }
        let component = self.doc.feature(id).map_or(0, |f| f.component);
        component == 0 || self.occurrence_visible(&self.feature_path(component))
    }

    /// Is a sketch or construction feature hidden by its folder or group, at the placement it
    /// is drawn at?
    pub fn feature_folder_hidden(&self, id: u64, folder: &str) -> bool {
        if self.visibility.hidden_folders.is_empty() {
            return false;
        }
        let component = self.doc.feature(id).map_or(0, |f| f.component);
        self.feature_folder_hidden_at(id, &self.feature_path(component), folder)
    }

    /// [`Self::feature_folder_hidden`] at the placement `path` of the feature's component: a
    /// part placed more than once has a folder of its own under each copy.
    pub fn feature_folder_hidden_at(&self, id: u64, path: &[u64], folder: &str) -> bool {
        if self.visibility.hidden_folders.is_empty() {
            return false;
        }
        let component = self.doc.feature(id).map_or(0, |f| f.component);
        self.item_folder_hidden(&Self::folder_scope(path), component, folder, &id.to_string())
    }

    /// Is construction geometry or an origin item (by name) shown: not hidden itself, nor by
    /// its folder or a group it is in, nor by a hidden placement of its component?
    pub fn construction_visible(&self, name: &str) -> bool {
        if self.visibility.hidden_origin.iter().any(|h| h == name) {
            return false;
        }
        // A feature first, so one named like a datum key still reaches it; then a component
        // origin item, gated by its placement (a hidden placement hides its origin too) and its
        // folder's own eye.
        if let Some(f) = self.doc.features.iter().find(|f| f.name == name) {
            return self.feature_placement_visible(f.id) && !self.feature_folder_hidden(f.id, "construction");
        }
        if let Some((path, _)) = crate::origins::item(name) {
            return self.visibility.shown_component_origins.contains(&path) && self.occurrence_visible(&path);
        }
        true
    }

    /// Whether an occurrence shows in the world: its own eye and every ancestor placement's
    /// eye along its path. A hidden placement hides its Origin folder and items too (#7313).
    ///
    /// Inlined, so that while nothing can hide a body the answer costs the caller no call: the
    /// viewport asks about every body in several passes a frame, and in an assembly of tens of
    /// thousands of bodies the calls alone took two fifths of the window thread.
    #[inline]
    pub fn body_visible(&self, name: &str) -> bool {
        self.shows_every_body() || self.body_shown_among_hidden(name)
    }

    /// Nothing can hide a body: no body, placement or folder is hidden and no sketch is open
    /// (an open sketch's model leaves out bodies that later features remove).
    #[inline]
    fn shows_every_body(&self) -> bool {
        let v = &self.visibility;
        v.hidden_bodies.is_empty() && v.hidden_occurrences.is_empty() && v.hidden_folders.is_empty() && self.active_sketch.is_none()
    }

    /// [`Session::body_visible`] when something may hide the body.
    fn body_shown_among_hidden(&self, name: &str) -> bool {
        if self.body_hidden_itself(name) || self.body_removed_later(name) {
            return false;
        }
        let v = &self.visibility;
        if v.hidden_occurrences.is_empty() && v.hidden_folders.is_empty() {
            return true;
        }
        !self.read_hidden_by_parents(|bodies| bodies.contains_key(name))
    }

    /// Reads [`Session::bodies_hidden_by_parents`], worked out once for a design, its model and
    /// what is hidden.
    fn read_hidden_by_parents<R>(&self, read: impl FnOnce(&HiddenByParents) -> R) -> R {
        let v = &self.visibility;
        let model = self.model.state();
        if let Ok(mut cache) = self.occurrence_visibility_cache.lock() {
            // The bodies are worked out from the design, its model and these two lists alone.
            let current = |c: &VisibilityCache| {
                std::ptr::eq(c.doc.as_ptr(), std::sync::Arc::as_ptr(&self.doc))
                    && std::ptr::eq(c.model.as_ptr(), std::sync::Arc::as_ptr(&model))
                    && c.paths == v.hidden_occurrences
                    && c.folders == v.hidden_folders
            };
            if let Some(cached) = cache.as_ref().filter(|c| current(c)) {
                return read(&cached.bodies);
            }
            let bodies = self.bodies_hidden_by_parents(&model);
            let answer = read(&bodies);
            *cache = Some(VisibilityCache {
                doc: std::sync::Arc::downgrade(&self.doc),
                model: std::sync::Arc::downgrade(&model),
                paths: v.hidden_occurrences.clone(),
                folders: v.hidden_folders.clone(),
                bodies,
            });
            return answer;
        }
        read(&self.bodies_hidden_by_parents(&model))
    }

    /// How much of its appearance's opacity a body is drawn with in the modelling view, 0 to 1
    /// (`browser.opacity`): its own percentage times those of the placements above it. 0 is not
    /// drawn. The one answer for every view that draws with it; renders, exports and modelling
    /// commands read appearances and [`Session::body_visible`], never this.
    ///
    /// Inlined, so that with nothing set the answer costs the caller no call (as for
    /// [`Session::body_visible`]).
    #[inline]
    pub fn display_opacity(&self, name: &str) -> f64 {
        if self.visibility.opacity.is_empty() { 1.0 } else { self.display_opacity_set(name) }
    }

    fn display_opacity_set(&self, name: &str) -> f64 {
        use std::sync::Arc;
        let model = self.model.state();
        let Ok(mut cache) = self.opacity_cache.lock() else {
            return self.display_opacities(&model).get(name).copied().unwrap_or(1.0);
        };
        let set = &self.visibility.opacity;
        let current = |c: &OpacityCache| {
            Arc::ptr_eq(&c.set, set) && std::ptr::eq(c.doc.as_ptr(), Arc::as_ptr(&self.doc)) && std::ptr::eq(c.model.as_ptr(), Arc::as_ptr(&model))
        };
        if !cache.as_ref().is_some_and(current) {
            let factors = self.display_opacities(&model);
            *cache = Some(OpacityCache { doc: Arc::downgrade(&self.doc), model: Arc::downgrade(&model), set: set.clone(), factors });
        }
        cache.as_ref().and_then(|c| c.factors.get(name).copied()).unwrap_or(1.0)
    }

    /// [`Session::display_opacity`] of every body below 1. The bodies are grouped by component
    /// once, as for [`Session::bodies_hidden_by_parents`].
    fn display_opacities(&self, st: &solidcraft_doc::ModelState) -> std::collections::HashMap<String, f64> {
        let set = &self.visibility.opacity;
        let mut out = std::collections::HashMap::new();
        let mut by_component: std::collections::HashMap<u64, Vec<&str>> = std::collections::HashMap::new();
        for (b, component) in st.bodies.iter().zip(self.doc.model_body_components(st)) {
            by_component.entry(component).or_default().push(&b.name);
        }
        let names = solidcraft_doc::WorldNames::new(&self.doc, st);
        for (component, path, _) in self.doc.placements() {
            let Some(bodies) = by_component.get(&component) else { continue };
            let placed = set.placement_factor(&path);
            // With no body of its own below 100% a placement at 100% has nothing to name.
            if placed >= 1.0 && set.bodies().is_empty() {
                continue;
            }
            for &body in bodies {
                let name = names.name(body, component, &path);
                let factor = placed * f64::from(set.body(&name)) / 100.0;
                if factor < 1.0 {
                    out.insert(name, factor);
                }
            }
        }
        out
    }

    /// The bodies the design shows hidden, for a drawing view that follows the browser's eyes
    /// (#22107): [`Session::body_visible`]'s rule less what is about an open sketch (its rolled-off
    /// bodies, [`Session::body_removed_later`]), so a drawing doesn't flicker while someone sketches.
    ///
    /// Kept until the design or its hidden lists change, and handed back as the same `Arc` while the
    /// set is the same, so a view drawn from it stays up to date through a selection or any other
    /// change that moves the revision alone.
    pub fn design_hidden(&self) -> std::sync::Arc<DesignHidden> {
        let v = &self.visibility;
        let Ok(mut cache) = self.design_hidden_cache.lock() else {
            // The lock is poisoned: worked out each time.
            return std::sync::Arc::new(self.work_out_design_hidden());
        };
        if let Some(c) = cache.as_ref()
            && c.revision == self.revision
            && c.bodies == v.hidden_bodies
            && c.paths == v.hidden_occurrences
            && c.folders == v.hidden_folders
        {
            return c.hidden.clone();
        }
        let now = self.work_out_design_hidden();
        let hidden = match cache.as_ref() {
            Some(c) if *c.hidden == now => c.hidden.clone(),
            _ => std::sync::Arc::new(now),
        };
        *cache = Some(DesignHiddenCache {
            revision: self.revision,
            bodies: v.hidden_bodies.clone(),
            paths: v.hidden_occurrences.clone(),
            folders: v.hidden_folders.clone(),
            hidden: hidden.clone(),
        });
        hidden
    }

    /// [`Session::design_hidden`]'s set, worked out: every body the design places that its own eye,
    /// a hidden placement above it or a hidden folder or group hides.
    fn work_out_design_hidden(&self) -> DesignHidden {
        #[cfg(test)]
        DESIGN_HIDDEN_BUILDS.with(|n| n.set(n.get() + 1));
        let v = &self.visibility;
        if v.hidden_bodies.is_empty() && v.hidden_occurrences.is_empty() && v.hidden_folders.is_empty() {
            return DesignHidden::default();
        }
        let st = self.model.state();
        let by_parents =
            if v.hidden_occurrences.is_empty() && v.hidden_folders.is_empty() { Default::default() } else { self.bodies_hidden_by_parents(&st) };
        let mut out: std::collections::HashMap<Vec<u64>, std::collections::HashSet<String>> = std::collections::HashMap::new();
        for (name, body, _, path, _) in self.doc.body_frames_with_source(&st) {
            if by_parents.contains_key(&name) || self.body_hidden_itself(&name) {
                out.entry(path).or_default().insert(body);
            }
        }
        DesignHidden(out)
    }

    /// Is the body hidden itself (its own eye; a placement, folder or group may still hide it)?
    fn body_hidden_itself(&self, name: &str) -> bool {
        if let Some(cache) = self.visibility_index() {
            return cache.as_ref().is_some_and(|c| c.body_names.contains(name));
        }
        // The lock is poisoned: answer from the list itself.
        visibility_work::add(self.visibility.hidden_bodies.len() as u64);
        self.visibility.hidden_bodies.iter().any(|n| n == name)
    }

    /// World names of the bodies a hidden placement, folder or group above them hides (their
    /// own state aside).
    ///
    /// The bodies are grouped by component once: asking every body's component at every
    /// placement cost the placements times the bodies, each time a design change or a joint
    /// drag frame found something hidden.
    fn bodies_hidden_by_parents(&self, st: &solidcraft_doc::ModelState) -> HiddenByParents {
        let mut out = HiddenByParents::new();
        let mut by_component: std::collections::HashMap<u64, Vec<&str>> = std::collections::HashMap::new();
        for (b, component) in st.bodies.iter().zip(self.doc.model_body_components(st)) {
            by_component.entry(component).or_default().push(&b.name);
        }
        let mut names = None;
        for (component, path, _) in self.doc.placements() {
            let Some(bodies) = by_component.get(&component) else { continue };
            #[cfg(test)]
            HIDDEN_BY_PARENTS_CHECKS.with(|n| n.set(n.get() + bodies.len()));
            let placement_hidden = !path.is_empty() && !self.occurrence_visible(&path);
            let scope = Self::folder_scope(&path);
            for &body in bodies {
                let folder = self.item_hiding_folder(&scope, component, "bodies", body);
                if placement_hidden || folder.is_some() {
                    let names = names.get_or_insert_with(|| solidcraft_doc::WorldNames::new(&self.doc, st));
                    out.insert(names.name(body, component, &path), folder);
                }
            }
        }
        out
    }

    /// Is this body deleted by a feature the history marker has rolled off, while a sketch is
    /// being edited? Edit Sketch rolls the timeline back to the sketch, so a body made before the
    /// sketch and removed after it is part of the shown model again; it stays out of the view,
    /// as it does once the timeline runs to the end. Nothing else changes: the model, its state
    /// and every command still see the history as it was rolled to. A body the sketch is
    /// built on (the face it sits on, an edge it projects) stays.
    pub fn body_removed_later(&self, name: &str) -> bool {
        let (Some(sketch), Some(marker)) = (self.active_sketch, self.doc.marker) else { return false };
        if marker >= self.doc.features.len() {
            return false;
        }
        let Ok(mut cache) = self.removed_later_cache.lock() else { return false };
        if cache.as_ref().is_none_or(|c| c.revision != self.revision || c.sketch != sketch || c.marker != marker) {
            *cache = Some(RemovedLaterCache { revision: self.revision, sketch, marker, bodies: self.removed_later_bodies(sketch, marker) });
        }
        cache.as_ref().is_some_and(|c| c.bodies.contains(name))
    }

    /// The names (as shown in the world) of the bodies that features from `marker` on remove
    /// without a later feature building them again, leaving out the bodies `sketch` is built on.
    fn removed_later_bodies(&self, sketch: u64, marker: usize) -> std::collections::BTreeSet<String> {
        let none = std::collections::BTreeSet::new();
        let Some(FeatureKind::Sketch { plane, sketch: made }) = self.doc.feature(sketch).map(|f| &f.kind) else { return none };
        let shown = self.model.state();
        let mut kept: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
        let mut plane = plane;
        loop {
            match plane {
                PlaneRef::Attached { base, attachment } => {
                    kept.extend(attachment.supporting_bodies(&shown));
                    plane = base;
                }
                PlaneRef::Offset { base, .. }
                | PlaneRef::ThroughPoint { base, .. }
                | PlaneRef::AtAngle { base, .. }
                | PlaneRef::Flipped { base, .. } => plane = base,
                // A face attachment that names no exact source: which body it sits on is unknown,
                // so none is taken from the view.
                PlaneRef::Face { anchor: None, .. } => return none,
                PlaneRef::Face { anchor: Some(anchor), .. } => {
                    kept.insert(anchor.target.body.as_str());
                    break;
                }
                _ => break,
            }
        }
        for link in &made.links {
            kept.extend(link.source.bodies());
        }
        let mut removed = std::collections::BTreeSet::new();
        // A feature from `marker` on takes a body away with a Remove, or with a Combine that does
        // not keep its tools.
        let takes_away = |name: &str, removed: &mut std::collections::BTreeSet<String>| {
            if !kept.contains(name) && shown.body(name).is_some() {
                removed.insert(name.to_string());
            }
        };
        for feature in self.doc.features.iter().skip(marker).filter(|f| !f.suppressed) {
            match &feature.kind {
                FeatureKind::Remove { bodies, body_features } => {
                    bodies.iter().for_each(|b| takes_away(&b.0, &mut removed));
                    for fid in body_features {
                        if self.doc.feature(fid.0).is_some_and(|f| f.suppressed) {
                            continue;
                        }
                        removed.extend(shown.feature_body_names(fid.0).into_iter().filter(|name| !kept.contains(name)).map(str::to_string));
                    }
                }
                FeatureKind::Combine { tools, keep_tools: false, .. } => tools.iter().for_each(|b| takes_away(&b.0, &mut removed)),
                _ => {
                    // A feature that builds a body again after a Remove took it away — Remove
                    // History's base import does, right after its Remove — leaves the body in
                    // the design at the end of the timeline, so it is not removed later and stays
                    // shown. An import's `skip` names the bodies it does not build: those stay
                    // removed.
                    let skip: &[u64] = match &feature.kind {
                        FeatureKind::Import { skip, .. } => skip,
                        _ => &[],
                    };
                    for (index, name) in feature.body_names.iter().enumerate() {
                        if !name.is_empty() && !skip.contains(&(index as u64)) {
                            removed.remove(name);
                        }
                    }
                }
            }
        }
        if removed.is_empty() || self.doc.occurrences.is_empty() {
            return removed;
        }
        // A component's bodies are shown once per placement, each under its own name.
        self.doc
            .body_frames_with_source(&shown)
            .into_iter()
            .filter(|(_, source, _, _, _)| removed.contains(source))
            .map(|(world, ..)| world)
            .collect()
    }

    /// Drops occurrence `id`'s pending move, its records and an exploded view's record of it, as
    /// [`Session::clear_pending_moves_of`] does for several.
    pub(crate) fn clear_pending_move(&mut self, id: u64) {
        self.pending_moves.remove(&id);
        self.exploded.remove(&id);
        self.pending_move_records.retain(|r| r.occurrence != id);
    }

    /// Drops the pending moves of the occurrences `gone` names, and with them an exploded view's
    /// record of them ([`Session::exploded`]): a move made later is the user's own, even one that
    /// lands where the view would show the part (#31065).
    pub(crate) fn clear_pending_moves_of(&mut self, gone: impl Fn(u64) -> bool) {
        self.pending_moves.retain(|id, _| !gone(*id));
        self.exploded.retain(|id, _| !gone(*id));
        self.pending_move_records.retain(|r| !gone(r.occurrence));
    }

    /// Sets occurrence `id`'s pending move to `m`, a move of the user's own: it replaces an
    /// exploded view's placement of it, so the view's record of `id` goes
    /// ([`Session::clear_pending_moves_of`]).
    pub(crate) fn set_pending_move(&mut self, id: u64, m: Mat) {
        self.pending_moves.insert(id, m);
        self.exploded.remove(&id);
    }

    /// Drops every pending move, and a shown exploded view's record of them with it.
    pub(crate) fn clear_pending_moves(&mut self) {
        self.pending_moves.clear();
        self.exploded.clear();
        self.pending_move_records.clear();
    }

    pub(crate) fn record_pending_move(
        &mut self,
        id: u64,
        doc_transform: Mat,
        prior_uncaptured: Option<Mat>,
        base_transform: Option<Mat>,
        next: Mat,
        step: solidcraft_doc::CapturedOccurrenceMove,
    ) {
        let close = |a: &Mat, b: &Mat| a.iter().flatten().zip(b.iter().flatten()).all(|(x, y)| (x - y).abs() < 1e-9);
        if let Some(base) = base_transform {
            if let Some(k) = self.pending_move_records.iter().rposition(|r| r.occurrence == id && close(&r.after, &base)) {
                let mut idx = 0usize;
                self.pending_move_records.retain(|r| {
                    let keep = idx <= k || r.occurrence != id;
                    idx += 1;
                    keep
                });
                self.pending_move_records.push(crate::PendingMoveRecord { occurrence: id, step, after: next });
            } else if close(&base, &doc_transform) {
                self.pending_move_records.retain(|r| r.occurrence != id);
                self.pending_move_records.push(crate::PendingMoveRecord { occurrence: id, step, after: next });
            } else {
                self.pending_move_records.retain(|r| r.occurrence != id);
                if let Some(delta_step) = captured_delta_move(id, &doc_transform, &next) {
                    self.pending_move_records.push(crate::PendingMoveRecord { occurrence: id, step: delta_step, after: next });
                }
            }
        } else {
            if let Some(prev) = prior_uncaptured
                && !self.pending_move_records.iter().any(|r| r.occurrence == id)
                && !close(&prev, &doc_transform)
                && let Some(delta_step) = captured_delta_move(id, &doc_transform, &prev)
            {
                self.pending_move_records.push(crate::PendingMoveRecord { occurrence: id, step: delta_step, after: prev });
            }
            self.pending_move_records.push(crate::PendingMoveRecord { occurrence: id, step, after: next });
        }
        if self.pending_move_records.len() > crate::MAX_PENDING_MOVE_RECORDS {
            self.pending_move_records.retain(|r| r.occurrence != id);
            if let Some(delta_step) = captured_delta_move(id, &doc_transform, &next) {
                self.pending_move_records.push(crate::PendingMoveRecord { occurrence: id, step: delta_step, after: next });
            }
        }
    }

    pub(crate) fn prune_occurrence_state(&mut self) {
        // Every refresh: the placements are looked up in one set, not by a look through the
        // design for each move (an exploded view moves every placement).
        if !(self.pending_moves.is_empty() && self.pending_move_records.is_empty() && self.exploded.is_empty()) {
            let placed: std::collections::HashSet<u64> = self.doc.occurrences.iter().map(|o| o.id).collect();
            self.pending_moves.retain(|id, _| placed.contains(id));
            self.pending_move_records.retain(|r| placed.contains(&r.occurrence));
            self.exploded.retain(|id, _| placed.contains(id));
        }
        if !self.pending_joint_bases.is_empty() {
            let joints: std::collections::HashSet<u64> = self.doc.assembly.joints.iter().map(|j| j.id).collect();
            self.pending_joint_bases.retain(|id, _| joints.contains(id));
        }
        if self.active_component != 0 && !self.doc.components.iter().any(|c| c.id == self.active_component) {
            self.active_component = 0;
            self.active_occurrence_path = None;
        }
        if self.active_occurrence_path.as_ref().is_some_and(|p| self.occurrence_placement(p).map_or(true, |p| p.component != self.active_component)) {
            self.active_occurrence_path = None;
        }
        self.settle_active_placement();
        let selection = std::mem::take(&mut self.selection);
        self.selection = selection.into_iter().filter(|s| !matches!(s, Sel::Occurrence {path} if self.occurrence_placement(path).is_err())).collect();
        // A selected body that is gone cannot be deleted, measured or shown: drop it, so a
        // later body taking its name is never deleted in its place (#9737).
        if self.selection.iter().any(|s| s.body_name().is_some())
            && let Ok(world) = self.world_state()
        {
            self.selection.retain(|s| match s.body_name() {
                Some(name) => world.body(name).is_some(),
                None => true,
            });
        }
        let hidden = std::mem::take(&mut self.visibility.hidden_occurrences);
        // Keep the view flags for a live occurrence that a pattern has temporarily taken out
        // of the model, while still pruning paths that were actually deleted.
        let shown = std::mem::take(&mut self.visibility.shown_component_origins);
        let opacity = self.visibility.opacity.clone();
        let disabled = std::mem::take(&mut self.visibility.disabled_occurrences);
        let mut copies = std::mem::take(&mut self.visibility.hidden_sketch_copies);
        let mut orders = std::mem::take(&mut self.visibility.placement_orders);
        if hidden.is_empty()
            && shown.is_empty()
            && opacity.placements().next().is_none()
            && disabled.is_empty()
            && copies.is_empty()
            && !orders.has_tracked_paths()
        {
            return;
        }
        let inactive = self.doc.inactive_pattern_occurrences();
        let kept = |path: &Vec<u64>| {
            if path.iter().any(|id| inactive.contains(id)) {
                path.len() <= solidcraft_doc::MAX_PLACEMENT_DEPTH && self.doc.stored_path_placement(path).is_some()
            } else {
                self.occurrence_placement(path).is_ok()
            }
        };
        let hidden = hidden.into_iter().filter(&kept).collect();
        let shown = shown.into_iter().filter(&kept).collect();
        let disabled = disabled.into_iter().filter(&kept).collect();
        copies.retain(|id, paths| {
            paths.retain(&kept);
            !paths.is_empty() && self.doc.feature(*id).is_some()
        });
        let mut pruned = (*opacity).clone();
        orders.retain(kept);
        pruned.retain_placements(kept);
        self.visibility.placement_orders = orders;
        self.visibility.hidden_occurrences = hidden;
        self.visibility.hidden_sketch_copies = copies;
        self.visibility.shown_component_origins = shown;
        self.visibility.disabled_occurrences = disabled;
        if pruned != *opacity {
            self.visibility.opacity = pruned.into();
        }
    }
}

pub(crate) fn format_mm_expr(v: f64) -> solidcraft_doc::Expr {
    if v == 0.0 { solidcraft_doc::Expr::new("0") } else { solidcraft_doc::Expr::new(format!("{v} mm")) }
}

pub(crate) fn captured_delta_move(occurrence: u64, from: &Mat, to: &Mat) -> Option<solidcraft_doc::CapturedOccurrenceMove> {
    let inv = solidcraft_doc::mat_inverse(from)?;
    let delta = mat_mul(to, &inv);
    if !solidcraft_doc::is_placement(&delta) {
        return None;
    }
    Some(captured_move_from_delta(occurrence, solidcraft_doc::MoveSpace::Local, &delta, None))
}

pub(crate) fn captured_move_from_delta(
    occurrence: u64,
    space: solidcraft_doc::MoveSpace,
    delta: &Mat,
    path: Option<Vec<u64>>,
) -> solidcraft_doc::CapturedOccurrenceMove {
    let mut rot = *delta;
    rot[3] = [0.0, 0.0, 0.0, 1.0];
    let rotation = (!solidcraft_doc::is_identity(&rot)).then_some(rot);
    solidcraft_doc::CapturedOccurrenceMove {
        occurrence,
        space,
        translate: [format_mm_expr(delta[3][0]), format_mm_expr(delta[3][1]), format_mm_expr(delta[3][2])],
        origin: None,
        rotate_axis: None,
        angle: None,
        rotation,
        path,
    }
}
