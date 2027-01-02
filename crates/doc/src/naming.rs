//! Persistent names of faces and edges.
//!
//! A fillet stores the edges it rounds, a sketch the face it sits on: by name, so that an
//! upstream edit that adds, removes, splits or reorders faces does not move them to another
//! face. Every face of an evaluated body is named after how it was made: a face that came from a
//! face of the feature's input keeps that face's name; a face new to the feature is named by its
//! role (`F<feature>:side:<sketch curve>`, `F<feature>:start`/`top`/`bottom`/`end`,
//! `F<feature>:blend(<edge>)`, `F<feature>:inner(<face>)`, …). Pieces of a split face are told
//! apart by the faces around them (`F2:top#[F2:side:l4,F4:side:l4]`). Edges are named by the
//! faces they separate (`<face A>|<face B>`, `~k` for several edges between the same two).
//!
//! Where the feature that made a body reports exact history (`crate::lineage`), the names follow
//! it (`crate::history_names`). Bodies without history (made by operations that do not report
//! it yet, imported meshes, legacy chains) are named from geometry: sample points of each face
//! are looked up on the input's faces. Those names are marked unverified, and references that
//! resolve through them say so. Names are worked out lazily, on first request.

use solidcraft_geom::prelude::*;
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, OnceLock};

use cad_values::{Vec2, Vec3};
use solidcraft_geom::{Aabb3, Mesh};

use crate::history_names::Names;
use crate::lineage::Lineage;
use crate::{Feature, FeatureKind, ModelBody, ModelState};

/// How a body came to be: the feature and the model just before it.
#[derive(Debug)]
pub struct NamingOrigin {
    pub feature: Feature,
    pub before: Arc<ModelState>,
    pub depth: usize,
    /// Instance transforms of a pattern or mirror (its copies are named after their sources).
    pub mats: Vec<crate::Mat>,
}

impl NamingOrigin {
    /// The bodies the feature makes faces with that its history does not hold, by name: those a Split
    /// Body cuts with (a surface body, a body whose face is the tool, each whole body), the one a Solid
    /// Sweep carries, and the plates of a Tab Slot, as a tab ends level with the plate it goes through.
    /// None for any other feature, whose history names the faces of its tools.
    pub(crate) fn tools_without_history(&self) -> Vec<&str> {
        match &self.feature.kind {
            FeatureKind::Split { tool, tool_bodies, tool_body_features, .. } => {
                let named = tool.iter().map(|face| &face.body).chain(tool_bodies).map(AsRef::as_ref);
                named.chain(tool_body_features.iter().flat_map(|made| self.before.feature_body_names(made.0))).collect()
            }
            FeatureKind::SolidSweep { tool, .. } => vec![tool.as_ref()],
            FeatureKind::TabSlot { tab_plates, tab_plate_features, slot_plates, slot_plate_features, .. } => {
                let named = tab_plates.iter().chain(slot_plates).map(|plate| plate.body.as_ref());
                let made = tab_plate_features.iter().chain(slot_plate_features);
                named.chain(made.flat_map(|made| self.before.feature_body_names(made.0))).collect()
            }
            _ => Vec::new(),
        }
    }
}

/// Cached persistent edge names of a body, with an O(1) exact-name index.
#[derive(Debug)]
pub(crate) struct EdgeNameIndex {
    pub(crate) names: Vec<String>,
    pub(crate) by_name: HashMap<String, usize>,
    /// Additional names for picking sides of a sheet. The original names still resolve.
    rim: Vec<String>,
    /// Whether any cached edge name uses the older colon-nested form (`:blend:` / `:inner:`).
    has_old_form: bool,
    /// The names the edges had in designs saved while the body's faces were named by their numbers
    /// (see [`numbered_too`]), in the same order; empty on any other body.
    pub(crate) by_numbers: Vec<String>,
}

impl EdgeNameIndex {
    fn from_names(names: Vec<String>, rim: Vec<String>) -> Self {
        let mut by_name = HashMap::with_capacity(names.len());
        let mut has_old_form = false;
        for (i, n) in names.iter().enumerate() {
            has_old_form |= crate::persistent_name::in_old_form(n);
            by_name.entry(n.clone()).or_insert(i);
        }
        for (i, n) in rim.iter().enumerate() {
            by_name.insert(n.clone(), i);
        }
        Self { names, by_name, rim, has_old_form, by_numbers: Vec::new() }
    }

    /// The name of an edge by its place around the rim of a sheet, `None` where the sheet has no such rim.
    pub(crate) fn rim_name(&self, edge: usize) -> Option<&String> {
        self.rim.get(edge)
    }

    /// The first edge whose name matches `name` (in either text form), matching
    /// `names.iter().position(|n| same_edge(n, name))` in O(1) for current names; else the edge
    /// that had it while the body's faces were named by their numbers.
    pub(crate) fn find_exact(&self, name: &str) -> Option<usize> {
        self.find_current(name).or_else(|| self.by_numbers.iter().position(|n| n == name))
    }

    fn find_current(&self, name: &str) -> Option<usize> {
        if !self.has_old_form {
            if let Some(&i) = self.by_name.get(name) {
                return Some(i);
            }
            if crate::persistent_name::in_old_form(name)
                && let Ok(parsed) = crate::persistent_name::EdgeName::parse(name)
            {
                return self.by_name.get(&parsed.to_string()).copied();
            }
            return None;
        }
        self.names.iter().position(|n| crate::persistent_name::same_edge(n, name)).or_else(|| self.by_name.get(name).copied())
    }
}

/// Cached persistent vertex names of a body, with incident face lists and an O(1) exact-name index.
#[derive(Debug)]
pub(crate) struct VertexNameIndex {
    pub(crate) names: Vec<String>,
    pub(crate) by_name: HashMap<String, usize>,
    pub(crate) incident: Vec<Vec<u32>>,
    /// As [`EdgeNameIndex::by_numbers`].
    pub(crate) by_numbers: Vec<String>,
    /// Whether any cached vertex name uses the older colon-nested form (`:blend:` / `:inner:`).
    has_old_form: bool,
}

impl VertexNameIndex {
    fn empty() -> Self {
        Self { names: Vec::new(), by_name: HashMap::new(), incident: Vec::new(), by_numbers: Vec::new(), has_old_form: false }
    }

    fn from_parts(names: Vec<String>, incident: Vec<Vec<u32>>) -> Self {
        let mut by_name = HashMap::with_capacity(names.len());
        let mut has_old_form = false;
        for (i, n) in names.iter().enumerate() {
            if !n.is_empty() && incident.get(i).is_some_and(|fs| !fs.is_empty()) {
                has_old_form |= crate::persistent_name::in_old_form(n);
                by_name.entry(n.clone()).or_insert(i);
            }
        }
        Self { names, by_name, incident, by_numbers: Vec::new(), has_old_form }
    }

    /// The first non-orphan vertex whose name matches `name` (in either text form), matching
    /// the linear `same_edge` scan in O(1) for current names; else the vertex that had it while the
    /// body's faces were named by their numbers.
    pub(crate) fn find_exact(&self, name: &str) -> Option<usize> {
        if name.is_empty() {
            return None;
        }
        self.find_current(name).or_else(|| self.by_numbers.iter().position(|n| n == name))
    }

    fn find_current(&self, name: &str) -> Option<usize> {
        if !self.has_old_form {
            if let Some(&v) = self.by_name.get(name) {
                return Some(v);
            }
            if crate::persistent_name::in_old_form(name)
                && let Ok(parsed) = crate::persistent_name::EdgeName::parse(name)
            {
                return self.by_name.get(&parsed.to_string()).copied();
            }
            return None;
        }
        self.names
            .iter()
            .enumerate()
            .find(|(v, n)| !n.is_empty() && self.incident.get(*v).is_some_and(|fs| !fs.is_empty()) && crate::persistent_name::same_edge(n, name))
            .map(|(v, _)| v)
    }
}

/// Retired symmetric-Thicken skin spellings, rebuilt only by the reopen migration.
pub(crate) fn retired_thicken_skins(b: &ModelBody) -> Option<Names> {
    let origin = b.names.origin.as_ref()?;
    if !matches!(origin.feature.kind, FeatureKind::Thicken { symmetric: true, .. }) {
        return None;
    }
    crate::history_names::retired_skin_names(b, origin, b.names.lineage.as_deref()?)
}

/// Faces of a body with the sketch lines they were made from, and the motion from where those are drawn.
pub(crate) type LinesUnder = (Vec<usize>, crate::Mat, Arc<crate::lineage::DrawnLines>);

/// A timeline snapshot shares all three cells with one reference count. Project keeps
/// a weak handle to the face cell alone, which also identifies names in saved models.
#[derive(Debug, Default)]
struct NameCache {
    faces: Arc<OnceLock<Arc<Names>>>,
    /// Pair each index with its shape to guard in-place replacement of `ModelBody.body`.
    edges: OnceLock<(solidcraft_kernel::Body, Arc<EdgeNameIndex>)>,
    vertices: OnceLock<(solidcraft_kernel::Body, Arc<VertexNameIndex>)>,
}

/// The lazily computed names of a body, shared by its clones.
#[derive(Clone, Debug, Default)]
pub struct NameCell {
    pub origin: Option<Arc<NamingOrigin>>,
    /// Direct construction verified at stamp time or from identical cached body/name cells during
    /// adoption. Used only by manual Project compatibility, independently of general naming history.
    pub(crate) cached_construction: Option<u64>,
    /// What the body's faces came from, when the feature that made it reports it.
    lineage: Option<Arc<Lineage>>,
    cache: Arc<NameCache>,
    /// The body this one is a moved copy of (its names are that body's).
    copy_of: Option<Arc<ModelBody>>,
    /// The motion from that body, where it is known.
    /// Share the matrix across timeline snapshots. An unknown motion differs from a known identity.
    copy_moved: Option<Arc<crate::Mat>>,
    /// How deep the chain of features that named it is, for names taken from a saved model
    /// (which has no origin): see [`NameCell::depth`].
    saved_depth: Option<usize>,
    /// How many bodies in a row the names are worked out through: see [`NameCell::chain`].
    chain: usize,
    /// Whether the names came from a saved model, with nothing to work them out from again.
    saved: bool,
    /// Of names kept without their origin: the lines of the sides made from several
    /// ([`crate::merged_side_names::all_lines_under`]).
    lines_under: Vec<LinesUnder>,
}

impl NameCell {
    pub fn new(origin: Option<Arc<NamingOrigin>>) -> Self {
        Self::traced(origin, None)
    }
    /// Names of a body made by `origin`'s feature, following `lineage` where it is known.
    pub(crate) fn traced(origin: Option<Arc<NamingOrigin>>, lineage: Option<Arc<Lineage>>) -> Self {
        let chain = match (origin.as_deref(), lineage.as_deref()) {
            (Some(o), Some(lineage)) => chain_through(&o.before, lineage) + 1,
            // Named from any body before it, or, past the limit, by position: no chain of its own to
            // count, so what is made from it past the limit is named by position too.
            (Some(_), None) => MAX_DEPTH,
            (None, _) => 1,
        };
        NameCell {
            origin,
            cached_construction: None,
            chain,
            lineage,
            cache: Arc::default(),
            copy_of: None,
            copy_moved: None,
            saved_depth: None,
            saved: false,
            lines_under: Vec::new(),
        }
    }
    /// Names already known, taken as they are.
    pub fn known(names: Arc<Vec<String>>) -> Self {
        Self::shared(Arc::new(Names::given(names)))
    }
    /// The names of `body` (a moved copy of a body keeps its faces' names, and how sure they are).
    ///
    /// Worked out on first request, from the source: moving a body (a transfer into a
    /// component, a placed instance) does not name every face of every moved body up front.
    pub fn same(body: &ModelBody) -> Self {
        let mut cell = Self::traced(None, None);
        cell.chain = body.names.chain + 1;
        cell.copy_of = Some(Arc::new(body.clone()));
        cell
    }
    /// These names of a copy, which its source moved by `m` is.
    pub(crate) fn moved_by(mut self, m: &crate::Mat) -> Self {
        self.copy_moved = Some(Arc::new(*m));
        self
    }
    /// These names of a copy, moved from its source as the copy named by `before` was.
    pub(crate) fn moved_as(mut self, before: &NameCell) -> Self {
        self.copy_moved.clone_from(&before.copy_moved);
        self
    }
    /// The body this one is a moved copy of, with the motion from it.
    pub(crate) fn moved_source(&self) -> Option<(&ModelBody, &crate::Mat)> {
        Some((self.copy_of.as_deref()?, self.copy_moved.as_deref()?))
    }
    /// The body whose names a moved copy has.
    pub(crate) fn copied(&self) -> Option<&ModelBody> {
        self.copy_of.as_deref()
    }
    /// Names a saved model kept (worked out when it was saved), at `depth` in the chain of
    /// features that named them.
    pub(crate) fn saved(names: Arc<Names>, depth: Option<usize>) -> Self {
        let mut cell = Self::shared(names);
        cell.saved_depth = depth;
        cell.chain = depth.unwrap_or(1);
        cell.saved = true;
        cell
    }
    /// The sketch lines kept with the names.
    pub(crate) fn lines_under(&self) -> &[LinesUnder] {
        &self.lines_under
    }
    /// The same names, with the sketch lines a saved model kept with them.
    pub(crate) fn over_lines(mut self, lines: Vec<LinesUnder>) -> Self {
        self.lines_under = lines;
        self
    }
    /// Names a saved model kept, worked out through `chain` bodies ([`NameCell::chain`]).
    pub(crate) fn with_chain(mut self, chain: usize) -> Self {
        self.chain = chain;
        self
    }
    /// How many bodies in a row the body's names are worked out through, each made from the one
    /// before it. Unlike [`NameCell::depth`], which counts every feature before the body, it
    /// counts only what the body is made from: 1 for a box, however late it is made.
    pub(crate) fn chain(&self) -> usize {
        self.chain
    }
    /// How deep the chain of features that named the body is (`None`: not made by a feature).
    pub(crate) fn depth(&self) -> Option<usize> {
        self.origin.as_ref().map(|o| o.depth).or(self.saved_depth)
    }
    /// Saved names of a body made again with `depth` features before it now.
    pub(crate) fn saved_at(&mut self, depth: usize) {
        self.saved_depth = Some(depth);
    }
    /// What the body's faces came from, where the feature that made it said so.
    pub(crate) fn lineage(&self) -> Option<&Arc<Lineage>> {
        self.lineage.as_ref()
    }
    /// Identity of the names: clones of a cell share them.
    pub(crate) fn id(&self) -> usize {
        Arc::as_ptr(&self.cache.faces) as usize
    }
    /// Weak reference to the lazy names cell, for O(1) cache identity checks without computing
    /// or retaining names.
    pub(crate) fn names_cell(&self) -> std::sync::Weak<OnceLock<Arc<Names>>> {
        Arc::downgrade(&self.cache.faces)
    }
    /// The same origin, lineage and depth with nothing worked out yet: for a body given a new
    /// name, whose faces' names may be made from it. Names with nothing to work them out from
    /// again (a saved model's) are kept, only those made from the old name following it (#21192).
    pub(crate) fn renamed(&self, old: &str, new: &str) -> Self {
        if self.origin.is_none()
            && self.copy_of.is_none()
            && self.saved
            && let Some(names) = self.cache.faces.get()
        {
            let stem = format!("{old}:face:");
            let faces = names.faces.iter().map(|n| n.strip_prefix(&stem).map_or_else(|| n.clone(), |k| format!("{new}:face:{k}"))).collect();
            let mut info = names.info.clone();
            for synonym in info.iter_mut().flat_map(|i| &mut i.synonyms) {
                if let Some(k) = synonym.strip_prefix(&stem) {
                    *synonym = format!("{new}:face:{k}");
                }
            }
            let mut cell = Self::saved(Arc::new(crate::history_names::Names::new(faces, info)), self.saved_depth).with_chain(self.chain);
            cell.lineage = self.lineage.clone();
            cell.lines_under.clone_from(&self.lines_under);
            return cell;
        }
        let mut cell = Self::traced(self.origin.clone(), self.lineage.clone());
        cell.copy_of = self.copy_of.clone();
        cell.copy_moved = self.copy_moved.clone();
        cell.saved_depth = self.saved_depth;
        cell.chain = self.chain;
        cell
    }
    fn shared(names: Arc<Names>) -> Self {
        let cache = Arc::new(NameCache::default());
        let _ = cache.faces.set(names);
        NameCell {
            origin: None,
            cached_construction: None,
            lineage: None,
            cache,
            copy_of: None,
            copy_moved: None,
            saved_depth: None,
            chain: 1,
            saved: false,
            lines_under: Vec::new(),
        }
    }
}

// Origins retain older model states, whose bodies retain older origins. Default
// Arc destruction therefore recurses through the entire timeline when the last
// model/tab is closed. The naming-computation depth limit does not bound this
// destruction path. Reclaim only uniquely owned ancestors, using a heap worklist;
// shared snapshots and their naming data are never edited or prematurely freed.
enum NamingAncestor {
    State(Arc<ModelState>),
    Copy(Arc<ModelBody>),
}
impl NameCell {
    /// Whether these are names a saved model kept ([`NameCell::saved`]), not worked out here.
    pub(crate) fn is_saved(&self) -> bool {
        self.saved
    }
    /// Already-computed face names, without forcing lazy naming or meshing.
    pub(crate) fn cached_names(&self) -> Option<Arc<Names>> {
        self.cache.faces.get().cloned()
    }
    /// Already-computed edge names for `body`, without meshing.
    pub(crate) fn cached_edge_names(&self, body: &solidcraft_kernel::Body) -> Option<Arc<EdgeNameIndex>> {
        self.cache.edges.get().filter(|(cached, _)| cached.same_shape(body)).map(|(_, index)| index.clone())
    }
    /// Whether this cell retains an earlier `ModelState` or source `ModelBody`.
    pub(crate) fn retains_ancestors(&self) -> bool {
        self.origin.is_some() || self.copy_of.is_some()
    }
    /// The model state before the feature that made this body, if retained for naming.
    pub(crate) fn origin_before(&self) -> Option<&Arc<ModelState>> {
        self.origin.as_ref().map(|origin| &origin.before)
    }
    /// The body this cell copies its names from, if any.
    pub(crate) fn copy_source(&self) -> Option<&Arc<ModelBody>> {
        self.copy_of.as_ref()
    }
    fn detach_ancestors(&mut self, pending: &mut Vec<NamingAncestor>) {
        if let Some(origin) = self.origin.take().and_then(Arc::into_inner) {
            pending.push(NamingAncestor::State(origin.before));
        }
        if let Some(source) = self.copy_of.take() {
            pending.push(NamingAncestor::Copy(source));
        }
    }
    /// Release the history iteratively, both on drop and when keeping a detached snapshot.
    fn release_ancestors(&mut self) {
        if self.origin.is_none() && self.copy_of.is_none() {
            return;
        }
        let mut pending = Vec::new();
        // The live timeline normally still owns the copy source. Avoid allocating the
        // work list just to discover that we have no ancestors to release.
        if self.origin.is_none() {
            if let Some(mut source) = self.copy_of.take().and_then(Arc::into_inner) {
                source.names.detach_ancestors(&mut pending);
            }
        } else {
            self.detach_ancestors(&mut pending);
        }
        while let Some(ancestor) = pending.pop() {
            match ancestor {
                NamingAncestor::State(state) => {
                    if let Some(state) = Arc::into_inner(state) {
                        // (a body another state still holds goes with that one)
                        for mut body in state.bodies.into_shared().filter_map(Arc::into_inner) {
                            body.names.detach_ancestors(&mut pending);
                        }
                    }
                }
                NamingAncestor::Copy(body) => {
                    if let Some(mut body) = Arc::into_inner(body) {
                        body.names.detach_ancestors(&mut pending);
                    }
                }
            }
        }
        // Arc::into_inner, unlike try_unwrap(...).ok(), cannot accidentally
        // recursively drop the inner value after a racing final-owner release.
        // Ordinary naming caches/lineage remain governed by their original Arcs.
    }
}
impl Drop for NameCell {
    fn drop(&mut self) {
        self.release_ancestors();
    }
}

pub use crate::history_names::names_split_piece;
pub use crate::name_lookup::{
    EdgeHit, FaceHit, LEGACY_MARK, VertexHit, edge_called, face_called, face_has_look, face_has_name, faces_with_looks, faces_with_stem,
    is_split_piece_match, legacy_name, locate_edge, locate_face, locate_face_on_body, locate_level_face_on_body, locate_one, locate_vertex,
    merged_surface_face, successor_edge,
};
pub use crate::piece_names::parent_piece;

/// A body with this many features before it is named from its exact history alone, never from
/// geometry (which reads every body before it), and one whose own history is this long
/// ([`NameCell::chain`]) by position only: bounded work and stack.
pub(crate) const MAX_DEPTH: usize = 400;

/// The longest [`NameCell::chain`] of the bodies in `before` that `lineage` names a body after.
fn chain_through(before: &ModelState, lineage: &Lineage) -> usize {
    use crate::lineage::Operand;
    // Few bodies are looked for in their order, many (a pattern's sources) by name at once.
    let by_name = (lineage.operands.len() > 8).then(|| before.bodies_by_name());
    let of = |name: &str| match &by_name {
        Some(bodies) => bodies.get(name).copied(),
        None => before.bodies.iter().find(|b| b.name == name),
    };
    lineage
        .operands
        .iter()
        .map(|operand| match operand.as_ref() {
            Operand::Body(name) | Operand::Copy { body: name, .. } | Operand::Inner(name) | Operand::Grown { body: Some(name), .. } => {
                of(name).map_or(0, |b| b.names.chain)
            }
            Operand::Historical(body) => body.names.chain,
            Operand::Stage(stage) => chain_through(before, &stage.lineage),
            Operand::Halves { .. } | Operand::Made(_) | Operand::CopiedTool { .. } | Operand::Rebuilt { .. } | Operand::Grown { body: None, .. } => 0,
        })
        .max()
        .unwrap_or(0)
}

/// Whether a body named by `cell`, made by `o`'s feature, may take names from its history: past
/// [`MAX_DEPTH`] only while its own history is short of it.
fn follows_history(cell: &NameCell, o: &NamingOrigin) -> bool {
    o.depth < MAX_DEPTH || (cell.lineage.is_some() && cell.chain < MAX_DEPTH)
}

/// The name of face `k` of a body `body` by its number among the body's faces.
fn by_number(body: &str, k: usize) -> String {
    format!("{body}:face:{k}")
}

/// Whether `name` is a face's number on its body (see [`by_number`]), or on a copy of it.
pub(crate) fn is_number(name: &str) -> bool {
    name.contains(":face:")
        && crate::persistent_name::FaceName::parse(name).is_ok_and(|n| matches!(n.base, crate::persistent_name::Base::BodyFace { .. }))
}

/// Names of body `b`, made past [`MAX_DEPTH`], from its exact history (`names`): as any body's, and
/// each face answers to its number too. Every such face was named by its number alone in designs
/// saved before, so what they picked is found as it was picked. Numbers of the bodies it was made
/// from say nothing of its own faces. `None` where the history names a face by a number itself (it
/// starts at a body without one).
fn numbered_too(b: &ModelBody, names: Names) -> Option<Names> {
    if names.faces.iter().any(|name| is_number(name)) {
        return None;
    }
    let mut info = names.info;
    for (k, face) in info.iter_mut().enumerate() {
        face.synonyms.retain(|name| !is_number(name));
        face.aliases.retain(|name| !is_number(name));
        face.synonyms.push(by_number(&b.name, k));
    }
    Some(Names::new(Arc::unwrap_or_clone(names.faces), info))
}

/// The body whose name is in the numbers of `b`'s faces: `b`, or the one it is a moved copy of (a
/// component placed a second time has a name of its own, and its source's faces' names).
fn numbered_body(b: &ModelBody) -> &ModelBody {
    let mut at = b;
    while let Some(source) = at.names.copy_of.as_deref() {
        at = source;
    }
    at
}

/// The names of `b`'s faces as builds before #38347 gave them: by their numbers where the body is
/// past [`MAX_DEPTH`], else as today. A body kept from an earlier evaluation or in a saved model
/// may not know that any more (a moved copy has neither its source nor a depth of its own): there
/// each face says it itself, by the number it answers to ([`numbered_too`]).
pub(crate) fn names_with_numbers(b: &ModelBody) -> Arc<Vec<String>> {
    let body = numbered_body(b);
    if !body.names.is_saved() && body.names.depth().is_some_and(|depth| depth >= MAX_DEPTH) {
        return Arc::new((0..face_count(body)).map(|k| by_number(&body.name, k)).collect());
    }
    let names = names(b);
    let number = |face: usize| names.info.get(face).and_then(|info| info.synonyms.iter().find(|name| is_number(name)));
    Arc::new(names.faces.iter().enumerate().map(|(face, name)| number(face).unwrap_or(name).clone()).collect())
}

/// Whether `name` is the number of a face of `b` (see [`by_number`]).
pub(crate) fn is_own_number(b: &ModelBody, name: &str) -> bool {
    let number = name.strip_prefix(numbered_body(b).name.as_str()).and_then(|rest| rest.strip_prefix(":face:"));
    number.is_some_and(|k| !k.is_empty() && k.bytes().all(|c| c.is_ascii_digit()))
}

/// The numbers of `b`'s faces, in their order, for a reference made by them while `b` was past
/// [`MAX_DEPTH`]: with fewer features before it now (Extract to File takes a component's history
/// out, or early features are deleted), its faces are named as any body's, and say nothing of their
/// numbers. `None` where a face is named by its number today: that is what a number means there.
pub(crate) fn former_numbers(b: &ModelBody) -> Option<Vec<String>> {
    let faces = face_names(b);
    if faces.iter().any(|name| is_own_number(b, name)) {
        return None;
    }
    let body = &numbered_body(b).name;
    Some((0..faces.len()).map(|k| by_number(body, k)).collect())
}

/// The numbers `b`'s faces answer to beside their names (see [`numbered_too`]), in their order;
/// `None` for a body whose faces do not.
fn answering_numbers(b: &ModelBody) -> Option<Vec<String>> {
    let (names, body) = (names(b), numbered_body(b));
    let number = |(k, face): (usize, &crate::history_names::FaceInfo)| Some(by_number(&body.name, k)).filter(|own| face.synonyms.contains(own));
    if names.info.is_empty() { None } else { names.info.iter().enumerate().map(number).collect() }
}

/// The edge of `b` with exactly the name `name`, or with it in a design saved while the body's faces
/// were named by their numbers. [`locate_edge`] finds an edge by less than that.
pub fn edge_named(b: &ModelBody, name: &str) -> Option<usize> {
    edge_name_index(b).find_exact(name)
}

/// How deep the bodies a feature makes on `before` are in the chain of features that named them: what
/// the evaluation keeps for its state ([`crate::eval`]'s `Along`), worked out from every body.
pub(crate) fn depth_after(before: &ModelState) -> usize {
    before.bodies.iter().filter_map(|b| b.names.depth()).max().unwrap_or(0) + 1
}

/// Whether the bodies a feature makes on `before` are past [`MAX_DEPTH`]: named from their exact
/// history alone, or by position.
pub(crate) fn past_limit(before: &ModelState) -> bool {
    depth_after(before) >= MAX_DEPTH
}

/// Up to this many sample points per face.
const SAMPLES: usize = 9;

/// Unit normals of each face's triangles.
fn normals(m: &Mesh, nf: usize) -> Vec<Vec<Vec3>> {
    let mut per: Vec<Vec<Vec3>> = vec![Vec::new(); nf];
    for (t, f) in m.triangles.iter().zip(&m.tri_face) {
        if let (Some(v), Some([a, b, c])) = (per.get_mut(*f as usize), m.tri(t))
            && let Some(n) = (b - a).cross(c - a).normalized()
        {
            v.push(n);
        }
    }
    per
}

/// Triangle centroids (with unit normals) spread over each face: face → samples.
fn samples(m: &Mesh, nf: usize) -> Vec<Vec<(Vec3, Option<Vec3>)>> {
    samples_up_to(m, nf, SAMPLES)
}

/// [`samples`] with up to `most` points per face.
fn samples_up_to(m: &Mesh, nf: usize, most: usize) -> Vec<Vec<(Vec3, Option<Vec3>)>> {
    let mut per: Vec<Vec<(Vec3, Option<Vec3>)>> = vec![Vec::new(); nf];
    for (t, f) in m.triangles.iter().zip(&m.tri_face) {
        if let (Some(v), Some([a, b, c])) = (per.get_mut(*f as usize), m.tri(t)) {
            v.push(((a + b + c) * (1.0 / 3.0), cad_geom::retained_triangle::triangle_unit_normal([a, b, c])));
        }
    }
    per.into_iter()
        .map(|v| {
            if v.len() <= most {
                return v;
            }
            let step = v.len() as f64 / most as f64;
            (0..most).filter_map(|i| v.get((i as f64 * step) as usize).copied()).collect()
        })
        .collect()
}

/// The point of triangle `abc` nearest `p`. A zero-length edge (a cone's tip repeats its apex
/// vertex) has no interior to project onto, so its branch is skipped rather than dividing 0 by 0.
pub(crate) fn closest(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Vec3 {
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 && d1 - d3 > 0.0 {
        return a + ab * (d1 / (d1 - d3));
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 && d2 - d6 > 0.0 {
        return a + ac * (d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 && (d4 - d3) + (d5 - d6) > 0.0 {
        return b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6)));
    }
    let den = va + vb + vc;
    if den.abs() < 1e-300 {
        return a;
    }
    a + ab * (vb / den) + ac * (vc / den)
}

/// A body's faces as triangle lists with bounding boxes, for "does this point lie on face f".
struct FaceIndex {
    faces: Vec<(Aabb3, Vec<[Vec3; 3]>)>,
}

impl FaceIndex {
    fn new(m: &Mesh, nf: usize) -> FaceIndex {
        let mut faces: Vec<(Aabb3, Vec<[Vec3; 3]>)> = vec![(Aabb3::EMPTY, Vec::new()); nf];
        for (t, f) in m.triangles.iter().zip(&m.tri_face) {
            if let (Some(slot), Some(tri)) = (faces.get_mut(*f as usize), m.tri(t)) {
                slot.0.extend(tri);
                slot.1.push(tri);
            }
        }
        FaceIndex { faces }
    }

    /// The face a point lies on (within `tol`) and its distance to the point.
    fn face_and_dist_at(&self, p: Vec3, tol: f64) -> Option<(f64, usize)> {
        self.face_and_dist_at_with_normal(p, None, tol)
    }

    /// The face a point lies on (within `tol`) and its distance to the point, preferring a face
    /// whose triangle normal agrees with `normal` when candidates tie within coplanar tolerance
    /// (for example back-to-back zero-width sheet-metal tear-relief walls).
    fn face_and_dist_at_with_normal(&self, p: Vec3, normal: Option<Vec3>, tol: f64) -> Option<(f64, usize)> {
        let tie_tol = (tol * 1e-4).max(1e-9);
        let mut best_any: Option<(f64, usize)> = None;
        let mut best_aligned: Option<(f64, usize)> = None;
        for (i, (bounds, tris)) in self.faces.iter().enumerate() {
            if !bounds.inflated(tol).contains(p) {
                continue;
            }
            for tri in tris {
                let d = closest(p, tri[0], tri[1], tri[2]).dist(p);
                if d > tol {
                    continue;
                }
                if best_any.is_none_or(|(bd, _)| d < bd) {
                    best_any = Some((d, i));
                }
                if let Some(n) = normal
                    && cad_geom::retained_triangle::triangle_unit_normal(*tri).is_some_and(|tn| cad_geom::facing::normals_agree(tn, n, 0.5))
                    && best_aligned.is_none_or(|(bd, _)| d < bd)
                {
                    best_aligned = Some((d, i));
                }
            }
        }
        match (best_aligned, best_any) {
            (Some((da, ia)), Some((d, _))) if da <= d + tie_tol => Some((da, ia)),
            (_, any) => any,
        }
    }

    /// The face a point lies on (within `tol`).
    fn face_at(&self, p: Vec3, tol: f64) -> Option<usize> {
        self.face_and_dist_at(p, tol).map(|(_, i)| i)
    }

    /// The face a point lies on (within `tol`), breaking near-ties using `normal`.
    fn face_at_with_normal(&self, p: Vec3, normal: Option<Vec3>, tol: f64) -> Option<usize> {
        self.face_and_dist_at_with_normal(p, normal, tol).map(|(_, i)| i)
    }
}

fn face_count(b: &ModelBody) -> usize {
    b.mesh().tri_face.iter().map(|f| *f as usize + 1).max().unwrap_or(0)
}

/// Names of a body's faces (by B-rep face index).
pub fn face_names(b: &ModelBody) -> Arc<Vec<String>> {
    names(b).faces.clone()
}

/// Names of a body's faces when they are already worked out, else `None`. It computes nothing, so
/// the pointer passing over a face can ask without walking the history of a body nobody has
/// named yet (that takes seconds on a large assembly opened just now). A moved copy has its
/// source's names.
pub fn face_names_ready(b: &ModelBody) -> Option<Arc<Vec<String>>> {
    let mut at = b;
    loop {
        if let Some(known) = at.names.cache.faces.get() {
            return Some(known.faces.clone());
        }
        at = at.names.copy_of.as_deref()?;
    }
}

/// Whether face `index`'s name follows exact history (`false`: worked out from geometry, which an
/// upstream edit can fool).
pub fn face_name_exact(b: &ModelBody, index: usize) -> bool {
    names(b).verified(index)
}

/// What a face a fillet or chamfer made (a round, a chamfer face or a corner patch: named
/// `F<feature>:blend(<edge>)`) meets across one of its seams.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlendSeamKind {
    /// A face either side of an edge the blend replaced: what it was made to meet along its
    /// length (a round is tangent to it, a chamfer meets it at its angle).
    Contact,
    /// Another blend face: the next round of a chain, or a corner patch and the rounds it joins.
    Blend,
}

/// A seam of a blend face ([`blend_seams`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlendSeam {
    /// The edge, by its index in the body's edge order.
    pub edge: usize,
    pub kind: BlendSeamKind,
    /// Whether one side is a corner patch: a blend face made from several replaced edges (its
    /// name and its aliases each name one), where the rounds of those edges meet.
    pub corner: bool,
}

/// The seams of a body's blend faces with what they were made to meet: the faces either side of
/// each edge a blend replaced, and other blend faces. A blend's seam with any other face (an end
/// face its round runs into) is not one. Read from the faces' names, so a body named from
/// geometry ([`face_name_exact`] false) gives its blends' nearest edges.
pub fn blend_seams(b: &ModelBody) -> Vec<BlendSeam> {
    let n = names(b);
    // Per face: the names it answers to, and the edges a blend face replaced (each as
    // `<face>|<face>`, without qualifiers or numbers).
    let all = |i: usize| -> Vec<&str> {
        let (aliases, synonyms) = n.info.get(i).map(|f| (f.aliases.as_slice(), f.synonyms.as_slice())).unwrap_or_default();
        n.faces.get(i).map(String::as_str).into_iter().chain(synonyms.iter().chain(aliases).map(String::as_str)).collect()
    };
    let replaced: Vec<Vec<(String, String)>> = (0..n.faces.len())
        .map(|i| {
            all(i)
                .into_iter()
                .filter_map(|name| {
                    let (core, instance) = split_instance(name);
                    let edge = blend_edge(core)?;
                    Some((crate::piece_names::strip_edge_piece(edge), instance.to_string()))
                })
                .collect()
        })
        .collect();
    let blend = |i: usize| replaced.get(i).is_some_and(|r| !r.is_empty());
    let corner = |i: usize| replaced.get(i).is_some_and(|r| r.len() > 1);
    // Whether face `j` is a side of an edge blend face `i` replaced.
    let contact = |i: usize, j: usize| -> bool {
        let Some(edges) = replaced.get(i) else { return false };
        all(j).into_iter().any(|name| {
            let (core, instance) = split_instance(name);
            let face = crate::piece_names::strip_qualifiers(core);
            edges.iter().any(|(edge, at)| at == instance && edge_sides(edge).is_some_and(|(a, b)| a == face || b == face))
        })
    };
    let mut out = Vec::new();
    let topology = b.body.topology();
    for edge in 0..topology.edge_count() {
        let &[f, g] = topology.edge_faces(edge).as_slice() else { continue };
        let kind = if blend(f) && blend(g) {
            BlendSeamKind::Blend
        } else if (blend(f) && contact(f, g)) || (blend(g) && contact(g, f)) {
            BlendSeamKind::Contact
        } else {
            continue;
        };
        out.push(BlendSeam { edge, kind, corner: corner(f) || corner(g) });
    }
    out
}

/// The two faces of the edge a blend face replaced (`F<feature>:blend(<face>|<face>)`, or the
/// older form's `F<feature>:blend:<face>|<face>`), `None` for any other name (its copy's
/// instance is not part of them). A fillet or chamfer face is named after the edge it rounds, so
/// its name is what tells the two faces it now separates instead of that edge. The mark may sit
/// inside another role (`F5:inner(F4:blend(A|B))`).
pub(crate) fn blend_sides(name: &str) -> Option<(&str, &str)> {
    let (name, _) = split_instance(name);
    let (at, edge) = blend_mark(name)?;
    // The role right before the mark is the feature that made the blend (`F4`).
    let feature = name.get(..at)?.rsplit([':', '(']).next()?;
    if !feature.strip_prefix('F').is_some_and(|k| !k.is_empty() && k.bytes().all(|b| b.is_ascii_digit())) {
        return None;
    }
    edge_sides(edge)
}

/// Which of a blend's picked edges, saved as `edge_names`, the round at `point` on body `b` was
/// made from: the one whose two faces the round runs into tangentially. `None` when no edge or
/// more than one is. The round's own name cannot tell: rounds that meet are named after one edge.
pub fn blend_face_pick(b: &ModelBody, point: Vec3, edge_names: &[String]) -> Option<usize> {
    if b.body.is_mesh() || !point.is_finite() {
        return None;
    }
    let face = b.body.face_at(point, (b.body.size() * 1e-3).max(1e-3))?;
    let names = names(b);
    // A face as the pick named it, whatever later split or copied it.
    let plain = |n: &str| strip_piece(&crate::piece_names::strip_qualifiers(split_instance(n).0)).to_string();
    let topology = b.body.topology();
    // Whether the face and `other` share a tangent plane half way along `edge`.
    let tangent = |edge: usize, other: usize| {
        let Some(curve) = b.body.edge_curve(edge) else { return false };
        let [t0, t1] = curve.interval();
        let Some(at) = curve.point(0.5 * (t0 + t1)) else { return false };
        let normal = |f: usize| b.body.face_normal_at(f, at).ok().flatten();
        // Parallel within about half a degree.
        matches!((normal(face), normal(other)), (Some(m), Some(n)) if m.dot(n).abs() > 0.999_96)
    };
    let beside: Vec<String> = topology
        .face_edge_loops(face)?
        .into_iter()
        .flatten()
        .map(|(e, _)| e as usize)
        .flat_map(|e| topology.edge_faces(e).into_iter().map(move |f| (e, f)))
        .filter(|(e, f)| *f != face && tangent(*e, *f))
        .flat_map(|(_, f)| names.faces.get(f).into_iter().chain(names.info.get(f).into_iter().flat_map(|i| &i.synonyms)))
        .map(|n| plain(n))
        .collect();
    let mut found = edge_names
        .iter()
        .enumerate()
        .filter(|(_, edge)| edge_sides(edge).is_some_and(|(c, d)| beside.contains(&plain(c)) && beside.contains(&plain(d))));
    let (i, _) = found.next()?;
    found.next().is_none().then_some(i)
}

/// The blend face a name names, whole again since: the blend of the edge's sides without their
/// qualifiers (`F3:blend(side|start)` for `F3:blend(side#[start]|start)`), in the name's own form.
pub(crate) fn blend_stem(name: &str) -> Option<String> {
    let (name, _) = split_instance(name);
    let (a, b) = blend_sides(name)?;
    let sides = format!("{}|{}", strip_piece(a), strip_piece(b));
    let (at, _) = blend_mark(name)?;
    let prefix = name.get(..at)?;
    if name.get(at..)?.starts_with(":blend(") { Some(format!("{prefix}:blend({sides})")) } else { Some(format!("{prefix}:blend:{sides}")) }
}

/// A shell's inner wall's name split at the face the wall offsets: the text up to that face
/// (`F4:inner(`) and the face (`F1:side#[F1:top]` for `F4:inner(F1:side#[F1:top])`). `None` for a
/// name of another kind, in the older form, or with a suffix after the wall's own `)` (a piece or
/// a copy of the wall).
pub(crate) fn inner_offset(name: &str) -> Option<(&str, &str)> {
    const MARK: &str = ":inner(";
    let at = name.find(MARK)?;
    // The role right before the mark is the shell that made the wall (`F4`).
    let feature = name.get(..at)?;
    if !feature.strip_prefix('F').is_some_and(|k| !k.is_empty() && k.bytes().all(|b| b.is_ascii_digit())) {
        return None;
    }
    let open = at + MARK.len();
    let rest = name.get(open..)?;
    let close = matching_close(rest)?;
    if close + 1 != rest.len() {
        return None;
    }
    Some((name.get(..open)?, rest.get(..close)?))
}

/// The inner wall over the whole face that a shell's inner wall over a piece of it offsets
/// (`F4:inner(F1:side)` for `F4:inner(F1:side#[F1:top])`: an earlier feature split `F1:side`, and the
/// shell offset one of its pieces). `None` for a wall over a whole face, and for a name
/// [`inner_offset`] does not read.
pub(crate) fn inner_stem(name: &str) -> Option<String> {
    let (wall, offsets) = inner_offset(name)?;
    let whole = strip_piece(offsets);
    (whole.len() != offsets.len()).then(|| format!("{wall}{whole})"))
}

/// The edge a blend face's name holds, and where its mark is: inside its parentheses in today's
/// form (`F5:blend(A|B)`), or after the mark of the older form (`F5:blend:A|B`). The outermost
/// mark is the one that names the face.
fn blend_mark(name: &str) -> Option<(usize, &str)> {
    const PARENS: &str = ":blend(";
    const COLON: &str = ":blend:";
    let (at, parens) = match (name.find(PARENS), name.find(COLON)) {
        (Some(a), Some(b)) if a < b => (a, true),
        (Some(a), None) => (a, true),
        (Some(_), Some(b)) => (b, false),
        (None, Some(b)) => (b, false),
        (None, None) => return None,
    };
    if parens {
        let rest = name.get(at + PARENS.len()..)?;
        let close = matching_close(rest)?;
        Some((at, rest.get(..close)?))
    } else {
        Some((at, name.get(at + COLON.len()..)?))
    }
}

/// The two faces an edge name `<face A>|<face B>` joins. A blend face's own name holds the edge it
/// replaced (`F<feature>:blend(<face>|<face>)`), so a side's name can hold `|` too: the split is the
/// one `|` outside every blend face's edge (`F1:+y` and `F3:blend(F1:+z|F2:side)` for
/// `F1:+y|F3:blend(F1:+z|F2:side)`). `None` for a name that is not two faces.
fn edge_sides(edge: &str) -> Option<(&str, &str)> {
    let first = face_name_end(edge, 0)?;
    if edge.as_bytes().get(first) != Some(&b'|') || face_name_end(edge, first + 1)? != edge.len() {
        return None;
    }
    Some((edge.get(..first)?, edge.get(first + 1..)?))
}

/// Where the face name starting at byte `from` of `s` ends: at the `|` that separates it from the
/// next face, or at the end of the text. A `|` inside a blend's own edge (in its parentheses, or
/// after the mark of the older form) belongs to that edge, not to this name.
fn face_name_end(s: &str, from: usize) -> Option<usize> {
    const MARK: &str = ":blend:";
    // The faces still to read: a blend face's name is read as the two of its edge.
    let mut pending = 1usize;
    let mut depth = 0usize;
    // The text is walked by character: a curve id may hold a character outside ASCII, and a byte
    // at a time would cut it in half.
    let mut chars = s.get(from..)?.char_indices();
    while let Some((i, c)) = chars.next() {
        let at = from + i;
        // The older form: the text after the mark holds an edge of its own.
        if depth == 0 && c == ':' && s.get(at..)?.starts_with(MARK) {
            pending += 1;
            // The mark is ASCII: it is as many characters as it is bytes.
            for _ in 1..MARK.len() {
                let _ = chars.next();
            }
            continue;
        }
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            '|' if depth == 0 => {
                pending -= 1;
                if pending == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
    }
    (pending == 1).then_some(s.len())
}

/// The edge a blend face's name holds: inside its parentheses (`F5:blend(F2:side:l2|F2:top)`), or
/// after the colon of the older form (`F5:blend:F2:side:l2|F2:top`).
fn blend_edge(name: &str) -> Option<&str> {
    let rest = name.split_once(':')?.1.strip_prefix("blend")?;
    if let Some(rest) = rest.strip_prefix('(') {
        let close = matching_close(rest)?;
        Some(&rest[..close])
    } else {
        rest.strip_prefix(':')
    }
}

/// The byte of the `)` closing the `(` that opens `s`.
fn matching_close(s: &str) -> Option<usize> {
    let mut depth = 1usize;
    for (i, b) in s.bytes().enumerate() {
        match b {
            b'(' => depth += 1,
            b')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// A name and the copy it names (`@F<feature>.<instance>`, a pattern's or a paste's copy of a
/// tool face; empty for the original).
pub(crate) fn split_instance(name: &str) -> (&str, &str) {
    match name.rfind('@') {
        Some(i) if name.get(i + 1..).is_some_and(|t| t.starts_with('F') && t.bytes().skip(1).all(|c| c.is_ascii_digit() || c == b'.')) => {
            (name.get(..i).unwrap_or(name), name.get(i..).unwrap_or(""))
        }
        _ => (name, ""),
    }
}

/// Prepare only names not yet known before a lookup reads several bodies. A ready cell is
/// shared by snapshots and poses: dispatching threads just to read it costs more than a lookup.
pub(crate) fn warm_names<'a>(bodies: impl Iterator<Item = &'a ModelBody>) {
    let bodies: Vec<_> = bodies.filter(|b| b.names.cache.faces.get().is_none()).collect();
    #[cfg(test)]
    tests::record_warm_jobs(bodies.len());
    match bodies.as_slice() {
        [] => {}
        [body] => {
            let _ = names(body);
        }
        _ => solidcraft_kernel::for_each_on_threads(&bodies, 16, |b| {
            let _ = names(b);
        }),
    }
}

/// Bodies whose names are worked out one from the other, oldest first, at most this many apart
/// (see [`warm_chain`]).
const WARM_STEP: usize = 16;

/// Up to this many earlier versions of a body are walked to name it from the oldest up.
const MAX_CHAIN: usize = 100_000;

/// The body `b`'s names are worked out from first: the body it is a moved copy of, else the
/// body of its name before the feature that made it (`None`: none, or named by position).
fn predecessor(b: &ModelBody) -> Option<&ModelBody> {
    if let Some(source) = &b.names.copy_of {
        return Some(source);
    }
    let o = b.names.origin.as_ref().filter(|o| follows_history(&b.names, o))?;
    o.before.body(&b.name)
}

/// The input of a non-copy rigid transform whose exact history keeps every face and edge
/// one-to-one. Compatibility names may cross these steps, never a copy or a topology edit.
pub(crate) fn rigid_predecessor(b: &ModelBody) -> Option<&ModelBody> {
    use solidcraft_kernel::history::{EdgeOrigin, FaceOrigin};

    let origin = b.names.origin.as_ref()?;
    let (bodies, body_features) = match &origin.feature.kind {
        FeatureKind::Move { bodies, body_features, copy: false, .. } | FeatureKind::Align { bodies, body_features, .. } => (bodies, body_features),
        _ => return None,
    };
    if !bodies.iter().any(|name| *name == b.name) && !body_features.iter().any(|id| origin.before.feature_has_body(id.0, &b.name)) {
        return None;
    }
    let lineage = b.names.lineage.as_ref()?;
    let [operand] = lineage.operands.as_slice() else { return None };
    let crate::lineage::Operand::Body(name) = operand.as_ref() else { return None };
    let source = origin.before.body(name)?;
    let history = &lineage.history;
    if history.operands != 1 || history.faces.len() != b.body.face_count() || history.edges.len() != b.body.edge_count() {
        return None;
    }
    fn permutation(indices: impl Iterator<Item = Option<usize>>, count: usize) -> bool {
        let mut seen = vec![false; count];
        for index in indices {
            let Some(slot) = index.and_then(|i| seen.get_mut(i)) else { return false };
            if std::mem::replace(slot, true) {
                return false;
            }
        }
        seen.into_iter().all(|found| found)
    }
    let faces = history.faces.iter().map(|face| match face.origins.as_slice() {
        [FaceOrigin::Face { operand: 0, face }] => Some(*face),
        _ => None,
    });
    let edges = history.edges.iter().map(|edge| match edge.origins.as_slice() {
        [EdgeOrigin::Edge { operand: 0, edge }] => Some(*edge),
        _ => None,
    });
    (permutation(faces, source.body.face_count()) && permutation(edges, source.body.edge_count())).then_some(source)
}

/// An edge's direct source through a non-copy rigid transform or join. Like exact naming,
/// follow only Body and intermediate Stage operands, never Copy, Inner or newly made geometry.
pub(crate) fn inherited_edge_predecessor(b: &ModelBody, edge: usize) -> Option<(&ModelBody, usize)> {
    use crate::Operation;
    use crate::lineage::Operand;
    use solidcraft_kernel::history::EdgeOrigin;

    let origin = b.names.origin.as_ref()?;
    match &origin.feature.kind {
        FeatureKind::Move { copy: false, .. } | FeatureKind::Align { .. } => {
            rigid_predecessor(b)?;
        }
        FeatureKind::Combine { operation: Operation::Join | Operation::NewBody, .. }
        | FeatureKind::Box { operation: Operation::Join, .. }
        | FeatureKind::Cylinder { operation: Operation::Join, .. }
        | FeatureKind::Cone { operation: Operation::Join, .. }
        | FeatureKind::Sphere { operation: Operation::Join, .. }
        | FeatureKind::Torus { operation: Operation::Join, .. }
        | FeatureKind::Wedge { operation: Operation::Join, .. }
        | FeatureKind::Extrude { operation: Operation::Join, .. }
        | FeatureKind::Revolve { operation: Operation::Join, .. }
        | FeatureKind::Sweep { operation: Operation::Join, .. }
        | FeatureKind::Loft { operation: Operation::Join, .. }
        | FeatureKind::Pipe { operation: Operation::Join, .. }
        | FeatureKind::Coil { operation: Operation::Join, .. }
        | FeatureKind::BoundaryFill { operation: Operation::Join, .. }
        | FeatureKind::Thicken { operation: Operation::Join, .. }
        | FeatureKind::SurfaceNetwork { operation: Operation::Join, .. } => {}
        _ => return None,
    }
    let mut lineage = b.names.lineage.as_deref()?;
    let mut edge = edge;
    for _ in 0..MAX_DEPTH {
        let [EdgeOrigin::Edge { operand, edge: source_edge }] = lineage.history.edges.get(edge)?.origins.as_slice() else { return None };
        match lineage.operands.get(*operand)?.as_ref() {
            Operand::Body(name) => {
                let source = origin.before.body(name)?;
                return (*source_edge < source.body.edge_count()).then_some((source, *source_edge));
            }
            Operand::Stage(stage) => {
                edge = *source_edge;
                lineage = &stage.lineage;
            }
            _ => return None,
        }
    }
    None
}

/// Work out the names of the earlier versions of `b` that are not known yet, oldest first and
/// every [`WARM_STEP`]th, so that naming `b` never recurses through more than that many of them.
/// A body's names are found from the names of the body it was made from, which are found the
/// same way: a body moved or changed by a few hundred features in a row whose names nothing
/// asked for overflowed the window thread's stack the first time something did (a fillet after
/// them evaluated again when an earlier feature is reordered or moved: #7587, #7926). `ready` says whether a
/// body's names are known, `name` works them out. The names are the same either way.
fn warm_chain(b: &ModelBody, ready: fn(&ModelBody) -> bool, name: fn(&ModelBody)) {
    let mut chain: Vec<&ModelBody> = Vec::new();
    let mut at = b;
    while chain.len() < MAX_CHAIN
        && let Some(p) = predecessor(at)
        && !ready(p)
    {
        chain.push(p);
        at = p;
    }
    if chain.len() <= WARM_STEP {
        return;
    }
    for p in chain.iter().rev().step_by(WARM_STEP) {
        name(p);
    }
}

/// Materializes `b`'s exact face names without meshing, caching them into `b.names.cache.faces`.
fn resolve_names_no_mesh(b: &ModelBody, limit: usize) -> Option<Arc<Names>> {
    if let Some(known) = b.names.cache.faces.get() {
        return Some(known.clone());
    }
    if limit == 0 {
        return None;
    }
    if let Some(source) = b.names.copy_of.as_ref() {
        let known = resolve_names_no_mesh(source, limit - 1)?;
        let _ = b.names.cache.faces.set(known.clone());
        return Some(known);
    }
    let o = b.names.origin.as_ref()?;
    if o.depth >= MAX_DEPTH {
        if b.body.is_mesh() {
            return None;
        }
        let by_position = || Names::unverified((0..b.body.face_count()).map(|k| by_number(&b.name, k)).collect(), &[], None);
        let names = match b.names.lineage.as_ref().filter(|_| follows_history(&b.names, o)) {
            // What this can't work out here, [`names`] may still.
            Some(lineage) => numbered_too(b, crate::history_names::derive_exact_no_mesh(b, o, lineage)?).unwrap_or_else(by_position),
            None => by_position(),
        };
        let names = Arc::new(names);
        let _ = b.names.cache.faces.set(names.clone());
        return Some(names);
    }
    let lineage = b.names.lineage.as_ref()?;
    let derived = Arc::new(crate::history_names::derive_exact_no_mesh(b, o, lineage)?);
    let _ = b.names.cache.faces.set(derived.clone());
    Some(derived)
}

/// Whether a feature of this kind makes a new body on its own, so that the body, until a later
/// feature changes it, carries only that feature's faces: a box, an extrusion, a revolve (#6870) or
/// a solid loft (#25084). [`NameCell::cached_construction`] keeps it for a body the cache detaches.
pub(crate) fn makes_body_alone(kind: &FeatureKind) -> bool {
    matches!(
        kind,
        FeatureKind::Box { operation: crate::Operation::NewBody, .. }
            | FeatureKind::Extrude { operation: crate::Operation::NewBody, .. }
            | FeatureKind::Revolve { operation: crate::Operation::NewBody, .. }
            | FeatureKind::Loft { operation: crate::Operation::NewBody, .. }
    )
}

/// Detaches the names of the cache copy `b` in place without pinning
/// `NamingOrigin::before` or `copy_of` chains, when `b`'s exact names can be materialized
/// without meshing and no downstream compatibility path needs its live `origin`.
pub(crate) fn try_detach_for_cache(b: &mut ModelBody) -> Option<()> {
    resolve_for_cache(b).then(|| detach_resolved(b))
}

/// Decide once, in body order. Resolving a later copy can fill a shared cell, so
/// retrying this decision while copying could change which ancestors stay pinned.
pub(crate) fn resolve_for_cache(b: &ModelBody) -> bool {
    if !b.names.retains_ancestors() || b.frame_member_line.is_some() {
        return false;
    }
    if let Some(o) = b.names.origin.as_ref()
        && matches!(o.feature.kind, FeatureKind::FrameMember { .. } | FeatureKind::Align { .. } | FeatureKind::Move { copy: false, .. })
    {
        return false;
    }
    resolve_names_no_mesh(b, 16).is_some()
}

/// Apply a successful [`resolve_for_cache`] to the cache copy of the same body.
pub(crate) fn detach_resolved(b: &mut ModelBody) {
    let cached_construction = b.names.cached_construction.or_else(|| {
        let o = b.names.origin.as_ref()?;
        (o.feature.id == b.feature && makes_body_alone(&o.feature.kind) && o.before.body(&b.name).is_none()).then_some(o.feature.id)
    });
    // Resolve everything that reads the source before releasing it. Keep the existing
    // face, edge and vertex cells and chain length of this snapshot.
    let lines = crate::merged_side_names::all_lines_under(b);
    let cell = &mut b.names;
    cell.saved_depth = cell.depth();
    cell.cached_construction = cached_construction;
    cell.lines_under = lines;
    cell.release_ancestors();
    cell.lineage = None;
    cell.copy_moved = None;
    cell.saved = true;
}

/// A body's names, with what finding them again needs: from the history of the feature that
/// made it where it reports one, else from geometry (unverified).
pub(crate) fn names(b: &ModelBody) -> Arc<Names> {
    if let Some(known) = b.names.cache.faces.get() {
        return known.clone();
    }
    warm_chain(
        b,
        |x| x.names.cache.faces.get().is_some(),
        |x| {
            let _ = names(x);
        },
    );
    // A moved copy has its source's names (the source's cell keeps them for both).
    if let Some(source) = &b.names.copy_of {
        return b.names.cache.faces.get_or_init(|| names(source)).clone();
    }
    b.names
        .cache
        .faces
        .get_or_init(|| {
            // Exact history needs no mesh; geometry does (its face count is the mesh's).
            let names = match b.names.origin.as_ref() {
                Some(o) if o.depth < MAX_DEPTH => b.names.lineage.as_ref().and_then(|l| crate::history_names::derive(b, o, l)).unwrap_or_else(|| {
                    let centres = PieceCentres::of(b);
                    Names::unverified(
                        geometric_names(b, o, face_count(b)),
                        &mesh_adjacency(b),
                        crate::history_names::by_place(&o.feature, b, &centres),
                    )
                }),
                past => past
                    .filter(|o| follows_history(&b.names, o))
                    .and_then(|o| crate::history_names::derive(b, o, b.names.lineage.as_ref()?))
                    .and_then(|names| numbered_too(b, names))
                    .unwrap_or_else(|| Names::unverified((0..face_count(b)).map(|k| by_number(&b.name, k)).collect(), &[], None)),
            };
            Arc::new(names)
        })
        .clone()
}

/// Pairs of faces of a body that share an edge (from its exact B-rep edges).
pub(crate) fn mesh_adjacency(b: &ModelBody) -> Vec<(usize, usize)> {
    let topology = b.body.topology();
    crate::history_names::face_pairs((0..topology.edge_count()).map(|e| topology.edge_faces(e).into_iter()))
}

/// Work out a body's face names from the feature that made it and the model before it, by
/// geometry: where each face's sample points lie on the input's faces. Faces sharing a name are
/// pieces of one, told apart afterwards.
pub(crate) fn geometric_names(b: &ModelBody, o: &NamingOrigin, nf: usize) -> Vec<String> {
    geometric_names_from(b, o, nf, &face_names, None).0
}

/// [`geometric_names`] after the faces of the bodies of the model before that `among` names alone,
/// and whether that can give other names than [`geometric_names`]: whether a body it leaves out
/// could lend a face its name.
pub(crate) fn geometric_names_among(b: &ModelBody, o: &NamingOrigin, nf: usize, among: &BTreeSet<&str>) -> (Vec<String>, bool) {
    geometric_names_from(b, o, nf, &face_names, Some(among))
}

/// [`geometric_names`] with the input bodies' faces named as `named` says, after the faces of the
/// bodies `among` names alone (`None`: of any body), and whether a body it leaves out so could lend
/// a face its name.
pub(crate) fn geometric_names_from(
    b: &ModelBody,
    o: &NamingOrigin,
    nf: usize,
    named: &dyn Fn(&ModelBody) -> Arc<Vec<String>>,
    among: Option<&BTreeSet<&str>>,
) -> (Vec<String>, bool) {
    // A rigid Move changes coordinates, not topology or face ownership. Geometric
    // overlap with the unmoved input cannot recover the names at the new position.
    if matches!(o.feature.kind, FeatureKind::Move { .. })
        && let Some(input) = o.before.body(&b.name)
    {
        return (named(input).as_ref().clone(), false);
    }
    let m = b.mesh();
    let size = b.body.size().max(1e-6);
    let tol = (size * 1e-4).max(1e-6);
    let sample_pairs = samples(&m, nf);
    let pts: Vec<Vec<Vec3>> = sample_pairs.iter().map(|v| v.iter().map(|&(p, _)| p).collect()).collect();
    let sample_ns: Vec<Vec<Option<Vec3>>> = sample_pairs.iter().map(|v| v.iter().map(|&(_, n)| n).collect()).collect();
    let bb = m.bounds();
    // Inputs that overlap this body.
    let overlaps = |x: &ModelBody| {
        let xb = x.mesh().bounds();
        !(xb.max.x < bb.min.x - tol
            || xb.min.x > bb.max.x + tol
            || xb.max.y < bb.min.y - tol
            || xb.min.y > bb.max.y + tol
            || xb.max.z < bb.min.z - tol
            || xb.min.z > bb.max.z + tol)
    };
    // Independently created solids own their faces even when another body
    // occupies the same coordinates. Boolean operations still inherit inputs.
    let independent_solid = matches!(
        o.feature.kind,
        FeatureKind::Box { operation: crate::Operation::NewBody, .. }
            | FeatureKind::Cylinder { operation: crate::Operation::NewBody, .. }
            | FeatureKind::Sphere { operation: crate::Operation::NewBody, .. }
            | FeatureKind::Torus { operation: crate::Operation::NewBody, .. }
            | FeatureKind::Wedge { operation: crate::Operation::NewBody, .. }
            | FeatureKind::CableBody { .. }
            | FeatureKind::Cone { operation: crate::Operation::NewBody, .. }
            | FeatureKind::Extrude { operation: crate::Operation::NewBody, .. }
            | FeatureKind::Revolve { operation: crate::Operation::NewBody, .. }
    );
    // Whether a body lends its faces' names: never a mesh, and only one of those asked for.
    let lends = |x: &ModelBody| !x.body.is_mesh() && among.is_none_or(|own| own.contains(x.name.as_str()));
    let left_out = |x: &ModelBody| !x.body.is_mesh() && !lends(x);
    let inputs: Vec<(&ModelBody, FaceIndex, Arc<Vec<String>>)> = o
        .before
        .bodies
        .iter()
        .filter(|x| !independent_solid && lends(x) && overlaps(x))
        .take(64)
        .map(|x| {
            let n = face_count(x);
            (x, FaceIndex::new(&x.mesh(), n), named(x))
        })
        .collect();
    let mut others = !independent_solid && o.before.bodies.iter().any(|x| left_out(x) && overlaps(x));
    let fid = o.feature.id;
    let ns = normals(&m, nf);
    let mut names: Vec<Option<String>> = pts.iter().zip(&sample_ns).map(|(ps, sns)| vote_with_normals(ps, sns, &inputs, tol, None)).collect();
    // A pattern or mirror copy: its faces lie on its source's faces moved by one instance.
    let found = names.iter().filter(|n| n.is_some()).count();
    if !o.mats.is_empty() && found * 2 < nf.max(1) {
        let all: Vec<(&ModelBody, FaceIndex, Arc<Vec<String>>)> =
            o.before.bodies.iter().filter(|x| lends(x)).take(64).map(|x| (x, FaceIndex::new(&x.mesh(), face_count(x)), named(x))).collect();
        others |= o.before.bodies.iter().any(left_out);
        let mut best: Option<(usize, usize, Vec<Option<String>>)> = None;
        for (k, mat) in o.mats.iter().enumerate() {
            let Some(inv) = crate::mat_inverse(mat) else { continue };
            let got: Vec<Option<String>> = pts.iter().map(|ps| vote(ps, &all, tol, Some(&inv))).collect();
            let n = got.iter().filter(|x| x.is_some()).count();
            if n > found && best.as_ref().is_none_or(|(bn, _, _)| n > *bn) {
                best = Some((n, k, got));
            }
        }
        if let Some((_, k, got)) = best {
            names = got.into_iter().map(|n| n.map(|n| format!("{n}@F{fid}.{}", k + 1))).collect();
        }
    }
    if matches!(o.feature.kind, FeatureKind::SurfaceMatch { keep_other_faces: true, .. }) {
        name_matched_sheet(b, o, named, &mut names);
    }
    // A feature that built a tool and reported no history. Two meshes of one curved face are only
    // as close as their chord tolerances, which follow the body's size: a tool that makes the body
    // bigger divides its round walls differently, and those walls miss their own faces at `tol`.
    // Named by role they would become faces of this feature, nowhere near what it built.
    if matches!(o.feature.kind, FeatureKind::Extrude { .. } | FeatureKind::Revolve { .. } | FeatureKind::Sweep { .. } | FeatureKind::Loft { .. }) {
        let chord = b.display_tol() + inputs.iter().map(|(x, _, _)| x.display_tol()).fold(0.0, f64::max);
        for (fi, name) in names.iter_mut().enumerate().filter(|(_, name)| name.is_none()) {
            let curved = ns.get(fi).is_some_and(|n| n.windows(2).any(|w| w[0].cross(w[1]).len() > 1e-6));
            if curved && let (Some(ps), Some(sns)) = (pts.get(fi), sample_ns.get(fi)) {
                *name = vote_with_normals(ps, sns, &inputs, chord, None);
            }
        }
    }
    // A rounded clearance creates new surfaces very close to the target's walls.
    // Proximity of display triangles is not evidence that a spherical cap came
    // from a plane. Require the proposed analytic source to have the same exact
    // support before it can lend its name; otherwise this is a new Combine face.
    if matches!(o.feature.kind, FeatureKind::Combine { offset_edges: crate::OffsetEdges::Round, .. }) {
        let bounds = b.body.exact_bounds().ok();
        for (fi, name) in names.iter_mut().enumerate() {
            // A lemon (a turned barrel's side, #34092) keeps its name, as before it was read as a torus.
            let (Some(proposed), Some(surface)) = (name.as_ref(), solidcraft_kernel::face_surface(&b.body, fi).filter(|s| !s.is_lemon())) else {
                continue;
            };
            let inherited = inputs.iter().any(|(input, _, source_names)| {
                source_names.iter().enumerate().any(|(source, source_name)| {
                    source_name == proposed
                        && solidcraft_kernel::face_surface(&input.body, source).is_some_and(|support| {
                            bounds.as_ref().is_some_and(|bounds| {
                                solidcraft_kernel::same_surface(&surface, &support, b.body.tolerance().max(input.body.tolerance()), bounds)
                            })
                        })
                })
            });
            if !inherited {
                *name = None;
            }
        }
    }
    let empty = Vec::new();
    let curves = std::cell::OnceCell::new();
    let names: Vec<String> = names
        .into_iter()
        .enumerate()
        .map(|(fi, n)| {
            n.unwrap_or_else(|| {
                let (ps, nn) = (pts.get(fi).map(Vec::as_slice).unwrap_or(&[]), ns.get(fi).unwrap_or(&empty));
                // A shell's inner face: the face its wall runs back to.
                if matches!(o.feature.kind, FeatureKind::Shell { .. })
                    && let Some(n) = behind(ps, nn, &inputs)
                {
                    return format!("F{fid}:inner({})", strip_piece(&n));
                }
                role_name(&o.feature, &o.before, ps, nn, fi, fid, &curves)
            })
        })
        .collect();
    (names, others)
}

/// The faces of a sheet Match Surface kept beside the face it rebuilt, by the match's history: each
/// has the name it had. The rebuilt face, where it lies on no face of the model before (a curved one
/// with another end), is `F<match>:face:0`, as it is where the match gives that face alone: a feature
/// saved on it so still finds it once the match keeps the others, wherever it comes among them.
/// Without a history that tells the one rebuilt face the names stay as geometry gave them.
fn name_matched_sheet(b: &ModelBody, o: &NamingOrigin, named: &dyn Fn(&ModelBody) -> Arc<Vec<String>>, names: &mut [Option<String>]) {
    use solidcraft_kernel::history::{Change, FaceOrigin};
    let (Some(input), Some(history)) = (o.before.body(&b.name), b.body.history()) else { return };
    let rebuilt = history.faces.iter().filter(|f| f.change == Change::Modified).count();
    if history.faces.len() != names.len() || rebuilt != 1 {
        return;
    }
    let had = named(input);
    for (name, face) in names.iter_mut().zip(&history.faces) {
        match (face.change, face.origins.as_slice()) {
            (Change::Kept, [FaceOrigin::Face { operand: 0, face }]) => {
                if let Some(n) = had.get(*face) {
                    *name = Some(strip_piece(n).to_string());
                }
            }
            (Change::Modified, _) if name.is_none() => *name = Some(format!("F{}:face:0", o.feature.id)),
            _ => {}
        }
    }
}

/// The input face a face looks back at through the material (along minus its normal): the
/// face a shell wall's inner side offsets.
fn behind(ps: &[Vec3], ns: &[Vec3], inputs: &[(&ModelBody, FaceIndex, Arc<Vec<String>>)]) -> Option<String> {
    let n = ns.first().copied()?;
    let d = n * -1.0;
    let mut votes: Vec<(String, usize)> = Vec::new();
    for p in ps {
        let mut best: Option<(f64, String)> = None;
        for (_, idx, nm) in inputs {
            for (fi, (_, tris)) in idx.faces.iter().enumerate() {
                for [a, b, c] in tris {
                    if let Some(t) = ray_hit(*p, d, *a, *b, *c)
                        && t > 1e-9
                        && best.as_ref().is_none_or(|(bt, _)| t < *bt)
                        && let Some(name) = nm.get(fi)
                    {
                        best = Some((t, name.clone()));
                    }
                }
            }
        }
        if let Some((_, n)) = best {
            match votes.iter_mut().find(|(v, _)| *v == n) {
                Some(v) => v.1 += 1,
                None => votes.push((n, 1)),
            }
        }
    }
    votes.sort_by_key(|v| std::cmp::Reverse(v.1));
    votes.first().filter(|(_, k)| *k * 2 >= ps.len().max(1)).map(|(n, _)| n.clone())
}

pub(crate) fn ray_hit(o: Vec3, d: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Option<f64> {
    let (e1, e2) = (b - a, c - a);
    let h = d.cross(e2);
    let det = e1.dot(h);
    if det.abs() < 1e-14 {
        return None;
    }
    let f = 1.0 / det;
    let s = o - a;
    let u = f * s.dot(h);
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = f * d.dot(q);
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    Some(f * e2.dot(q))
}

/// The input face most of a face's sample points lie on (mapped by `map` first), if it holds
/// at least half of them.
fn vote(ps: &[Vec3], inputs: &[(&ModelBody, FaceIndex, Arc<Vec<String>>)], tol: f64, map: Option<&crate::Mat>) -> Option<String> {
    vote_with_normals(ps, &[], inputs, tol, map)
}

/// [`vote`] with each sample's unit normal (`sample_ns`, empty when unavailable) used only to break
/// near-ties between coplanar faces (such as opposite-facing walls of a zero-width tear relief).
fn vote_with_normals(
    ps: &[Vec3],
    sample_ns: &[Option<Vec3>],
    inputs: &[(&ModelBody, FaceIndex, Arc<Vec<String>>)],
    tol: f64,
    map: Option<&crate::Mat>,
) -> Option<String> {
    let mut votes: Vec<(String, usize)> = Vec::new();
    for (k, p) in ps.iter().enumerate() {
        let (p, n) = match map {
            Some(m) => (crate::apply_point(m, *p), None),
            None => (*p, sample_ns.get(k).copied().flatten()),
        };
        for (_, idx, nm) in inputs {
            if let Some(f) = idx.face_at_with_normal(p, n, tol)
                && let Some(n) = nm.get(f)
            {
                // A later operation may merge several pieces of the same input face.
                // Count their shared ancestry before testing the majority; a piece
                // number identifies topology subdivision, not a different source.
                let n = strip_piece(n);
                match votes.iter_mut().find(|(v, _)| v == n) {
                    Some(v) => v.1 += 1,
                    None => votes.push((n.to_string(), 1)),
                }
                break;
            }
        }
    }
    votes.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    votes.first().filter(|(_, n)| *n * 2 >= ps.len().max(1) && votes.get(1).is_none_or(|(_, other)| n > other)).map(|(n, _)| n.clone())
}

/// A face name without its piece qualifiers: the face it is a piece of (`F2:top` for
/// `F2:top#[F4:side:l1]`, for pieces of pieces, and for the numbered pieces of older designs).
pub fn strip_piece(n: &str) -> &str {
    let mut stem = n;
    while let Some(parent) = parent_piece(stem) {
        stem = parent;
    }
    stem
}

/// An edge name without piece numbers: its own (`~k`) and its faces' (`#[…]`, and the numbered
/// pieces of older designs), so pieces of a split edge, or of an edge between split faces, match.
pub fn strip_edge_piece(n: &str) -> String {
    crate::piece_names::strip_edge_piece(n)
}

/// Items sharing a name: number them along the longest axis of their spread.
fn number_pieces_by(names: &mut [String], centre: impl Fn(usize) -> Vec3, mark: char, skip_empty: bool) {
    use std::collections::hash_map::Entry;
    use std::fmt::Write as _;

    // The pieces of each name, gathered in one pass (a faceted body has thousands of names).
    let duplicates: Vec<Vec<usize>> = {
        let mut seen: HashMap<&str, Result<usize, usize>> = HashMap::with_capacity(names.len());
        let mut dups: Vec<Vec<usize>> = Vec::new();
        for (i, n) in names.iter().enumerate() {
            if skip_empty && n.is_empty() {
                continue;
            }
            match seen.entry(n.as_str()) {
                Entry::Vacant(e) => {
                    e.insert(Ok(i));
                }
                Entry::Occupied(mut e) => match *e.get() {
                    Ok(first) => {
                        let slot = dups.len();
                        dups.push(vec![first, i]);
                        let _ = e.insert(Err(slot));
                    }
                    Err(slot) => {
                        if let Some(group) = dups.get_mut(slot) {
                            group.push(i);
                        }
                    }
                },
            }
        }
        dups
    };
    for same in duplicates {
        let order = along_spread(same.iter().map(|&j| (j, centre(j))).collect());
        for (k, j) in order.into_iter().enumerate() {
            if let Some(slot) = names.get_mut(j) {
                let _ = write!(slot, "{mark}{}", k + 1);
            }
        }
    }
}

/// Edges sharing a name: number them along the longest axis of their spread.
fn number_pieces(names: &mut [String], pts: &[Vec<Vec3>], mark: char) {
    number_pieces_by(
        names,
        |j| {
            let ps = pts.get(j).map(Vec::as_slice).unwrap_or(&[]);
            ps.iter().fold(Vec3::ZERO, |a, p| a + *p) * (1.0 / ps.len().max(1) as f64)
        },
        mark,
        false,
    );
}

/// The items of `cs` (index, centre) ordered along the longest axis of their centres' spread,
/// then the next: how the pieces of one face or edge are numbered, the same on every run
/// whatever order the kernel gives them in.
pub(crate) fn along_spread(cs: Vec<(usize, Vec3)>) -> Vec<usize> {
    let axes = spread_axes(&cs);
    ordered_along(cs, axes)
}

/// The world axes, each first in its turn, as [`ordered_along`] takes them.
pub(crate) const WORLD_AXES: [[[f64; 3]; 3]; 3] = [
    [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
    [[0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]],
    [[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
];

/// The one of [`WORLD_AXES`] with the longest spread of the centres `cs` first.
pub(crate) fn spread_axes(cs: &[(usize, Vec3)]) -> [[f64; 3]; 3] {
    let ext = cs.iter().map(|(_, c)| *c).collect::<Aabb3>().size();
    let [x, y, z] = WORLD_AXES;
    if ext.x >= ext.y && ext.x >= ext.z {
        x
    } else if ext.y >= ext.z {
        y
    } else {
        z
    }
}

/// The items of `cs` (index, centre) ordered along the first of `axes`, then the next.
pub(crate) fn ordered_along(cs: Vec<(usize, Vec3)>, axes: [[f64; 3]; 3]) -> Vec<usize> {
    let ext = cs.iter().map(|(_, c)| *c).collect::<Aabb3>().size();
    let mut order = cs;
    // Pieces lying almost level along the sort axis differ only in the last bits of their centre:
    // the centre is the mean of a tessellated boundary, and that depends on where the loop's
    // polyline starts, which can differ between processes. Comparing the keys with a tolerance
    // makes those pieces equal, so the stable sort keeps the order they arrived in and a name
    // keeps its number across runs (solidcraft#569).
    let tol = ext.x.max(ext.y).max(ext.z).max(1.0) * 1e-9;
    let bucket = |c: Vec3| {
        // Rounding onto the grid, rather than comparing with a tolerance, is what keeps this a
        // total order: `a` and `b` in one bucket and `b` and `c` in the next must not leave `a`
        // and `c` in different ones, or the sort has no order to work with. Since Rust 1.81
        // `sort_by` may panic on a comparator that is not one. Two pieces can still flip when
        // they straddle a bucket edge; that is the price of a key that ignores their low bits.
        axes.map(|axis| (cad_geom::vector::dot(c.into(), axis) / tol).round() as i64)
    };
    order.sort_by_key(|a| bucket(a.1));
    order.into_iter().map(|(j, _)| j).collect()
}

/// The edges the numbered edge name `name` (`…~k`) finds when its pieces are sorted along each
/// axis in turn: the axis of their widest spread changes with a design's proportions (#37144),
/// so the edge a saved number meant is one of these. Empty for a name without a number and for
/// a mesh body.
pub(crate) fn edges_numbered_along_any_axis(b: &ModelBody, name: &str) -> Vec<usize> {
    let mut out = Vec::new();
    if b.body.is_mesh() {
        return out;
    }
    let Some((stem, number)) = name.rsplit_once('~') else { return out };
    let Some(k) = number.parse::<usize>().ok().and_then(|k| k.checked_sub(1)) else { return out };
    let names = edge_name_index(b);
    let edges = b.body.edge_faces_and_points();
    let pieces: Vec<(usize, Vec3)> = names
        .names
        .iter()
        .zip(&edges)
        .enumerate()
        .filter(|(_, (n, _))| n.rsplit_once('~').is_some_and(|(s, _)| s == stem))
        .map(|(i, (_, (_, ps)))| (i, ps.iter().fold(Vec3::ZERO, |a, p| a + *p) * (1.0 / ps.len().max(1) as f64)))
        .collect();
    for axes in WORLD_AXES {
        if let Some(&i) = ordered_along(pieces.clone(), axes).get(k)
            && !out.contains(&i)
        {
            out.push(i);
        }
    }
    out
}

/// The chord of the mesh whose face centres number the pieces of a face ([`face_centres`]).
const PIECE_CHORD: f64 = 0.01;

/// Each face's centre on its mesh, which only orders the pieces of a face ([`along_spread`]). Saved
/// designs hold the numbers these centres gave, and where two axes tie the last bits decide them, so
/// they stay the mesh's: the exact centroids ([`solidcraft_kernel::Body::faces`]) would renumber the
/// pieces and move a saved feature to another one (#34710). [`PieceCentres`] asks for them only then.
pub(crate) fn face_centres(b: &ModelBody) -> solidcraft_kernel::Result<Vec<Vec3>> {
    b.body.mesh_face_centres(PIECE_CHORD)
}

/// The order of a body's face pieces that nothing but their place tells apart: the order
/// [`along_spread`] gives their [`face_centres`]. Those take a mesh of the whole body at a chord
/// that does not grow with it, seconds on a part metres long, so they are only worked out for
/// pieces whose order the exact centroids leave open.
pub(crate) struct PieceCentres<'a> {
    /// `None`: a caller that must not measure, told by [`PieceCentres::needed`].
    body: Option<&'a ModelBody>,
    mesh: std::cell::OnceCell<Vec<Vec3>>,
    needed: std::cell::Cell<bool>,
}

impl<'a> PieceCentres<'a> {
    pub(crate) fn of(body: &'a ModelBody) -> Self {
        PieceCentres { body: Some(body), mesh: std::cell::OnceCell::new(), needed: std::cell::Cell::new(false) }
    }

    /// Centres that are never worked out: pieces keep the order they came in.
    pub(crate) fn unmeasured() -> Self {
        PieceCentres { body: None, mesh: std::cell::OnceCell::new(), needed: std::cell::Cell::new(false) }
    }

    /// Whether an order was asked for.
    pub(crate) fn needed(&self) -> bool {
        self.needed.get()
    }

    /// The faces `tied`, of a body of `count` faces, in the order of their spread; as they are
    /// when the body cannot tell where they are.
    pub(crate) fn order(&self, tied: Vec<usize>, count: usize) -> Vec<usize> {
        self.needed.set(true);
        let Some(b) = self.body.filter(|_| tied.len() > 1) else { return tied };
        if self.mesh.get().is_none()
            && b.body.face_count() == count
            && let Some(balls) = b.body.mesh_face_centre_balls(&tied, PIECE_CHORD)
            && let Some(order) = clear_order(&tied.iter().copied().zip(balls).map(|(i, (c, r))| (i, c, r)).collect::<Vec<_>>())
        {
            return order;
        }
        let at = self.mesh.get_or_init(|| face_centres(b).unwrap_or_default());
        if at.len() != count {
            return tied;
        }
        along_spread(tied.into_iter().filter_map(|i| Some((i, *at.get(i)?))).collect())
    }

    /// [`PieceCentres::order`] along the first of `axes`, then the next, instead of along their
    /// spread (see `piece_axes`).
    pub(crate) fn order_along(&self, tied: Vec<usize>, count: usize, axes: [[f64; 3]; 3]) -> Vec<usize> {
        self.needed.set(true);
        let Some(b) = self.body.filter(|_| tied.len() > 1) else { return tied };
        let at = self.mesh.get_or_init(|| face_centres(b).unwrap_or_default());
        if at.len() != count {
            return tied;
        }
        ordered_along(tied.into_iter().filter_map(|i| Some((i, *at.get(i)?))).collect(), axes)
    }
}

/// The order [`along_spread`] gives items whose centres lie anywhere in the balls `cs` (index,
/// middle, radius), when it is the same wherever in them they lie; else `None`.
fn clear_order(cs: &[(usize, Vec3, f64)]) -> Option<Vec<usize>> {
    let reach = cs.iter().map(|c| c.2).fold(0.0, f64::max);
    let ext = cs.iter().map(|c| c.1).collect::<Aabb3>().size();
    // One axis is the widest: each spread can be off by a radius at both of its ends.
    let sides = [ext.x, ext.y, ext.z];
    let widest = (0..3).max_by(|&a, &b| sides[a].total_cmp(&sides[b]))?;
    if (0..3).any(|k| k != widest && sides[widest] - sides[k] <= 4.0 * reach) {
        return None;
    }
    // Far enough out, `ordered_along`'s grid numbers end at the largest whole number they are held in:
    // pieces there share it, and keep the order they came in. (`grid`: the finest it can be.)
    let grid = (sides[widest] - 2.0 * reach).max(1.0) * 1e-9;
    if !cs.iter().all(|&(_, c, r)| [c.x, c.y, c.z][widest].abs() + r < 9e18 * grid) {
        return None;
    }
    // And no two pieces can change places along it, or share a step of that grid.
    let mut along: Vec<(usize, f64)> = cs.iter().map(|&(i, c, _)| (i, [c.x, c.y, c.z][widest])).collect();
    along.sort_by(|a, b| a.1.total_cmp(&b.1));
    let step = (sides[widest] + 2.0 * reach).max(1.0) * 1e-9;
    let apart = along.windows(2).all(|w| matches!(w, [a, b] if b.1 - a.1 > 2.0 * reach + 2.0 * step));
    apart.then(|| along.into_iter().map(|(i, _)| i).collect())
}

/// The name of a face new to `f` (a feature that went through `eval::naming_feature`).
fn role_name(f: &Feature, before: &ModelState, ps: &[Vec3], ns: &[Vec3], fi: usize, fid: u64, curves: &std::cell::OnceCell<Curves>) -> String {
    let c = ps.iter().fold(Vec3::ZERO, |a, p| a + *p) * (1.0 / ps.len().max(1) as f64);
    match &f.kind {
        FeatureKind::Extrude { sketch, .. } | FeatureKind::SheetBase { sketch, .. } => {
            let Some(ss) = before.sketch(sketch.0) else { return format!("F{fid}:face:{fi}") };
            let n = ss.plane.normal();
            // A face across the extrusion is a cap; others sweep a sketch curve.
            let flat = !ns.is_empty() && ns.iter().all(|m| m.cross(n).len() < 1e-6);
            if flat {
                // On the sketch plane, above it or below it.
                return format!("F{fid}:{}", crate::lineage::extrude_cap_role((c - ss.plane.origin).dot(n)));
            }
            let q = ss.plane.to_local(c);
            curves
                .get_or_init(|| Curves::of(ss))
                .nearest(Vec2::new(q.x, q.y))
                .map(|(_, id)| id)
                .map(|id| format!("F{fid}:side:{id}"))
                .unwrap_or_else(|| format!("F{fid}:face:{fi}"))
        }
        FeatureKind::Revolve { sketch, axis, .. } => {
            let Some(ss) = before.sketch(sketch.0) else { return format!("F{fid}:face:{fi}") };
            // The origin was written as its values when the feature was evaluated (`naming_feature`).
            let Ok((o2, d2)) = crate::eval::revolve_axis(
                None,
                0,
                &Default::default(),
                ss,
                axis,
                before,
                &|name| crate::eval::construction_axis_in(None, before, name, 0),
                &|owner, curve| {
                    before
                        .sketch(owner)
                        .ok_or_else(|| crate::DocError::Unknown(format!("sketch {owner}")))
                        .and_then(|os| crate::eval::sketch_line_world(os, curve))
                },
            ) else {
                return format!("F{fid}:face:{fi}");
            };
            let (o, d) = (ss.plane.to_world(o2), (ss.plane.to_world(o2 + d2) - ss.plane.to_world(o2)).normalized().unwrap_or(Vec3::Z));
            // A flat face holding the axis is an angle cap: on the sketch plane, or the far one.
            let flat = !ns.is_empty() && ns.windows(2).all(|w| w[0].cross(w[1]).len() < 1e-6) && ns.iter().all(|m| m.dot(d).abs() < 1e-6);
            if flat {
                let on_plane = ps.iter().all(|p| (*p - ss.plane.origin).dot(ss.plane.normal()).abs() < 1e-6 * (1.0 + p.len()));
                return format!("F{fid}:{}", if on_plane { "start" } else { "end" });
            }
            // A swept face: turn its centre back into the sketch plane and find the curve.
            let q = c - o;
            let t = q.dot(d);
            let r = (q - d * t).len();
            let u3 = ss.plane.normal().cross(d).normalized().unwrap_or(Vec3::X);
            let best = [u3, u3 * -1.0]
                .iter()
                .filter_map(|u| {
                    let w = ss.plane.to_local(o + d * t + *u * r);
                    let q2 = Vec2::new(w.x, w.y);
                    curves.get_or_init(|| Curves::of(ss)).nearest(q2)
                })
                .min_by(|a, b| a.0.total_cmp(&b.0));
            best.map(|(_, id)| format!("F{fid}:side:{id}")).unwrap_or_else(|| format!("F{fid}:face:{fi}"))
        }
        FeatureKind::Sweep { .. } | FeatureKind::Loft { .. } => {
            let sk = match &f.kind {
                FeatureKind::Sweep { sketch, .. } => Some(*sketch),
                // A first section on a flat 3D sketch loop is not in its sketch's plane: its faces
                // are not found from that plane (#32026).
                FeatureKind::Loft { sections, .. } => sections.first().filter(|x| x.loop_3d.is_empty()).map(|x| x.sketch),
                _ => None,
            };
            let Some(ss) = sk.and_then(|k| before.sketch(k.0)) else { return format!("F{fid}:face:{fi}") };
            let n = ss.plane.normal();
            let h = |p: &Vec3| (*p - ss.plane.origin).dot(n);
            let flat = !ns.is_empty() && ns.windows(2).all(|w| w[0].cross(w[1]).len() < 1e-6);
            if flat && ps.iter().all(|p| h(p).abs() < 1e-6 * (1.0 + p.len())) {
                return format!("F{fid}:start");
            }
            if flat && ns.iter().all(|m| m.cross(n).len() < 1e-6) {
                return format!("F{fid}:end");
            }
            // A side: the profile curve under its sample nearest the start.
            let Some(p0) = ps.iter().min_by(|a, b| h(a).abs().total_cmp(&h(b).abs())) else { return format!("F{fid}:face:{fi}") };
            let q = ss.plane.to_local(*p0);
            curves
                .get_or_init(|| Curves::of(ss))
                .nearest(Vec2::new(q.x, q.y))
                .map(|(_, id)| id)
                .map(|id| format!("F{fid}:side:{id}"))
                .unwrap_or_else(|| format!("F{fid}:face:{fi}"))
        }
        FeatureKind::Box { .. } => {
            let n = ns.first().copied().unwrap_or(Vec3::Z);
            let axis = |v: f64, p: &str, m: &str| {
                if v > 0.5 {
                    Some(p.to_string())
                } else if v < -0.5 {
                    Some(m.to_string())
                } else {
                    None
                }
            };
            let role =
                axis(n.x, "+x", "-x").or_else(|| axis(n.y, "+y", "-y")).or_else(|| axis(n.z, "+z", "-z")).unwrap_or_else(|| format!("face:{fi}"));
            format!("F{fid}:{role}")
        }
        FeatureKind::Cylinder { axis, .. } => {
            // The axis is numbers here: `naming_feature` evaluated it.
            let Some(axis) = crate::literal_dir(axis) else { return format!("F{fid}:face:{fi}") };
            let flat = !ns.is_empty() && ns.iter().all(|m| m.cross(axis).len() < 1e-6);
            let role = if !flat {
                "side"
            } else if ns.first().is_some_and(|m| m.dot(axis) > 0.0) {
                "top"
            } else {
                "bottom"
            };
            format!("F{fid}:{role}")
        }
        FeatureKind::Fillet { edges, .. } | FeatureKind::Chamfer { edges, .. } => {
            let k = edges.iter().enumerate().min_by(|a, b| a.1.dist(c).total_cmp(&b.1.dist(c))).map(|(k, _)| k).unwrap_or(0);
            match f.edge_names.get(k) {
                Some(e) => format!("F{fid}:blend({e})"),
                None => format!("F{fid}:blend({k})"),
            }
        }
        _ => format!("F{fid}:face:{fi}"),
    }
}

/// A sketch's (non-construction) curves as the polylines a face's name is looked up on, each with
/// its box: a face swept from one of many curves (a sheet of holes) is named without measuring
/// its distance to every curve.
struct Curves {
    segs: Vec<(String, Vec<Vec2>, (Vec2, Vec2))>,
}

impl Curves {
    fn of(ss: &crate::SolvedSketch) -> Self {
        let mut segs = Vec::new();
        for (ci, c) in ss.sketch.curves.iter().enumerate() {
            if c.construction {
                continue;
            }
            for s in ss.sketch.segs(ci) {
                let pts = s.polyline(1e-3);
                let Some(&first) = pts.first() else { continue };
                let b =
                    pts.iter().fold((first, first), |(lo, hi), p| (Vec2::new(lo.x.min(p.x), lo.y.min(p.y)), Vec2::new(hi.x.max(p.x), hi.y.max(p.y))));
                segs.push((c.id.clone(), pts, b));
            }
        }
        Self { segs }
    }

    /// The curve (id) nearest `q`, and how near: the first of the nearest in the sketch's order.
    /// A curve whose box is farther than the nearest so far (by more than rounding) can't be nearer.
    fn nearest(&self, q: Vec2) -> Option<(f64, String)> {
        let mut best: Option<(f64, &str)> = None;
        for (id, pts, b) in &self.segs {
            let (lo, hi) = b;
            let out = Vec2::new((lo.x - q.x).max(q.x - hi.x).max(0.0), (lo.y - q.y).max(q.y - hi.y).max(0.0));
            if best.is_some_and(|(bd, _)| out.len() > bd + 1e-9 * (1.0 + q.len())) {
                continue;
            }
            let d = polyline_dist(pts, q);
            if best.is_none_or(|(bd, _)| d < bd) {
                best = Some((d, id));
            }
        }
        best.map(|(d, id)| (d, id.to_string()))
    }
}

fn polyline_dist(pts: &[Vec2], q: Vec2) -> f64 {
    pts.windows(2)
        .map(|w| {
            let (a, b) = (w[0], w[1]);
            let d = b - a;
            let t = if d.len2() > 0.0 { ((q - a).dot(d) / d.len2()).clamp(0.0, 1.0) } else { 0.0 };
            (a + d * t).dist(q)
        })
        .fold(f64::MAX, f64::min)
}

/// An input curve or construction role and its edge in this particular build of the sheet.
/// The edge index is local to the body. Only the source identity goes into a saved pick.
#[derive(Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub(crate) struct RimAnchor {
    pub source: String,
    pub edge: usize,
    /// Whether the sides are counted against the way this body's loop runs, as after a move that
    /// mirrors it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub turned: bool,
}

/// The anchor of `from` on `to`, its body moved by `m`, so each side keeps its name. A move may number
/// the edges anew and run the loop the other way, so both are found by the moved middles of the
/// anchor's edge and of the one after it. `None` where they aren't found.
pub(crate) fn moved_rim_anchor(from: &ModelBody, to: &solidcraft_kernel::Body, m: &crate::Mat) -> Option<Arc<RimAnchor>> {
    let anchor = from.rim_anchor.as_ref()?;
    let (was, now) = (simple_rim(&from.body)?, simple_rim(to)?);
    let first = was.iter().position(|&(e, _)| e as usize == anchor.edge)?;
    let after = was.get((first + 1) % was.len())?.0;
    let place = |edge: usize| {
        let at = crate::apply_point(m, solidcraft_kernel::edge_middle(&from.body, edge).ok()??);
        let (distance, edge) = solidcraft_kernel::comb_edge_near(to, at).ok()??;
        now.iter().position(|&(e, _)| e as usize == edge).filter(|_| distance <= to.tolerance())
    };
    let (first, second) = (place(anchor.edge)?, place(after as usize)?);
    let follows = |a: usize, b: usize| (a + 1) % now.len() == b;
    let other_way = follows(second, first);
    if now.len() != was.len() || !(other_way || follows(first, second)) {
        return None;
    }
    let edge = now.get(first)?.0 as usize;
    Some(Arc::new(RimAnchor { source: anchor.source.clone(), edge, turned: anchor.turned != other_way }))
}

/// The anchor of `from` on `to`, the same sheet after a step that keeps its sides: some of them
/// lengthened or pushed out (Surface Extend), or its face turned over (Reverse Normal). A side that
/// isn't pushed out still runs through its old middle, so those sides tell where each of the others
/// is now, the anchor's too when it is the one pushed out (#40636). `None` where the sheet has
/// another number of sides, or those found don't follow one another as they did.
pub(crate) fn kept_rim_anchor(from: &ModelBody, to: &solidcraft_kernel::Body) -> Option<Arc<RimAnchor>> {
    let anchor = from.rim_anchor.as_ref()?;
    let (was, now) = (simple_rim(&from.body)?, simple_rim(to)?);
    let sides = was.len();
    if now.len() != sides {
        return None;
    }
    let place = |edge: u32| {
        let at = solidcraft_kernel::edge_middle(&from.body, edge as usize).ok()??;
        let (distance, edge) = solidcraft_kernel::comb_edge_near(to, at).ok()??;
        now.iter().position(|&(e, _)| e as usize == edge).filter(|_| distance <= to.tolerance())
    };
    let found: Vec<(usize, usize)> = was.iter().enumerate().filter_map(|(k, &(edge, _))| Some((k, place(edge)?))).collect();
    let &(k0, at0) = found.first()?;
    // Where side `k` is, counted from the first one found the way the loop ran, or against it.
    let there = |k: usize, back: bool| if back { (at0 + k0 + sides - k) % sides } else { (at0 + sides + k - k0) % sides };
    let back = [false, true].into_iter().find(|&back| found.iter().all(|&(k, at)| there(k, back) == at))?;
    let first = was.iter().position(|&(e, _)| e as usize == anchor.edge)?;
    let edge = now.get(there(first, back))?.0 as usize;
    Some(Arc::new(RimAnchor { source: anchor.source.clone(), edge, turned: anchor.turned != back }))
}

/// The single cycle of free edges. A seam, pole or hole has no such order.
fn simple_rim(body: &solidcraft_kernel::Body) -> Option<Vec<(u32, bool)>> {
    if body.is_mesh() || body.face_count() != 1 {
        return None;
    }
    let topology = body.topology();
    let [rim] = <[_; 1]>::try_from(topology.face_edge_loops(0)?).ok()?;
    if rim.len() < 3 || rim.len() != topology.edge_count() || rim.iter().any(|&(e, _)| topology.edge_uses(e as usize).is_none_or(|u| u.len() != 1)) {
        return None;
    }
    Some(rim)
}

/// Count from the same input edge on each rebuild, independent of the kernel's loop start
/// and the order of the corners in space. A change of anchor or side count retires the name.
fn rim_names(b: &ModelBody, faces: &[String]) -> Option<Vec<String>> {
    let anchor = b.rim_anchor.as_ref()?;
    let [face] = faces else { return None };
    if face.is_empty() {
        return None;
    }
    let mut rim = simple_rim(&b.body)?;
    if anchor.turned {
        rim.reverse();
    }
    let first = rim.iter().position(|&(e, _)| e as usize == anchor.edge)?;
    let (before, after) = rim.split_at_checked(first)?;
    let mut names = vec![String::new(); rim.len()];
    for (k, &(edge, _)) in after.iter().chain(before).enumerate() {
        *names.get_mut(edge as usize)? = format!("{face}#[rim:{}:{}]~{}", rim.len(), anchor.source, k + 1);
    }
    Some(names)
}

/// Read the first draft's coordinate-ordered rim names only for compatibility. Resolve them
/// on the original sheet so settlement can replace them before the first edit.
pub(crate) fn legacy_rim_edge(b: &ModelBody, name: &str) -> Option<usize> {
    let (base, number) = name.rsplit_once('~')?;
    let (face, size) = base.rsplit_once("#[rim:")?;
    let count = size.strip_suffix(']')?.parse::<usize>().ok()?;
    let k = number.parse::<usize>().ok()?.checked_sub(1)?;
    let rim = simple_rim(&b.body)?;
    if count != rim.len() || k >= count || face_names(b).first()? != face {
        return None;
    }
    let mut corners = Vec::with_capacity(count);
    for (place, &(edge, forward)) in rim.iter().enumerate() {
        let [from, to] = b.body.topology().edge_vertices(edge as usize)?;
        let start = if forward { from } else { to };
        corners.push((place, b.body.vertex_point(start as usize)?));
    }
    let [x, ..] = WORLD_AXES;
    let first = *ordered_along(corners, x).first()?;
    Some(rim.get((first + k) % count)?.0 as usize)
}

/// Cached names and exact-lookup index of a body's edges (by mesh edge index).
pub(crate) fn edge_name_index(b: &ModelBody) -> Arc<EdgeNameIndex> {
    let build = || {
        let faces = face_names(b);
        let mut index = EdgeNameIndex::from_names(edge_names_from(b, &faces), rim_names(b, &faces).unwrap_or_default());
        if let Some(numbers) = answering_numbers(b) {
            index.by_numbers = edge_names_from(b, &numbers);
        }
        Arc::new(index)
    };
    let (body, index) = b.names.cache.edges.get_or_init(|| (b.body.clone(), build()));
    if body.same_shape(&b.body) { index.clone() } else { build() }
}

/// Names of a body's edges (by mesh edge index): `<face A>|<face B>`, numbered when repeated.
pub fn edge_names(b: &ModelBody) -> Vec<String> {
    edge_name_index(b).names.clone()
}

/// Names of a body's edges from its faces' names `faces`.
pub(crate) fn edge_names_from(b: &ModelBody, faces: &[String]) -> Vec<String> {
    let name = |fs: &[u32]| {
        let mut n: Vec<&str> = fs.iter().filter_map(|f| faces.get(*f as usize).map(String::as_str)).collect();
        n.sort();
        n.join("|")
    };
    if b.body.is_mesh() {
        // An imported mesh body has no exact edges: its display mesh's edges keep the names its
        // saved references use.
        let m = b.mesh();
        let mut names: Vec<String> = m.edge_faces.iter().map(|fs| name(fs)).collect();
        number_pieces(&mut names, &m.edges, '~');
        return names;
    }
    let edges = b.body.edge_faces_and_points();
    let mut names: Vec<String> = edges.iter().map(|(fs, _)| name(fs)).collect();
    let pts: Vec<Vec<Vec3>> = edges.into_iter().map(|(_, p)| p).collect();
    number_pieces(&mut names, &pts, '~');
    names
}

/// A point on the edge of a body this name finds (see [`locate_edge`]; `Err` explains when there
/// is none).
pub fn find_edge(b: &ModelBody, name: &str, near: Vec3) -> Result<Vec3, String> {
    locate_edge(b, name, near).map(|hit| hit.point)
}

/// Names of the edges nearest each point on a body (for storing references): of an edge of a side
/// made from several sketch lines, by the one under the point ([`crate::merged_side_names::named_by_line_at`]).
pub fn edge_names_at(b: &ModelBody, pts: &[Vec3]) -> Vec<String> {
    own_edge_names_at(b, pts).iter().zip(pts).map(|(name, p)| crate::merged_side_names::named_by_line_at(b, name, *p)).collect()
}

/// [`edge_names_at`], with each edge's own name wherever it is picked.
pub(crate) fn own_edge_names_at(b: &ModelBody, pts: &[Vec3]) -> Vec<String> {
    let edges = edge_name_index(b);
    let lines = b.edge_lines();
    pts.iter().map(|p| lines.nearest(*p).and_then(|i| edges.names.get(i).cloned()).unwrap_or_default()).collect()
}

/// Incident face indices (sorted, deduplicated) for each B-rep vertex in `record`.
pub(crate) fn vertex_incident_faces(topology: solidcraft_kernel::topology::BodyTopology<'_>) -> Vec<Vec<u32>> {
    let mut per_vertex = vec![Vec::new(); topology.vertex_count()];
    for e in 0..topology.edge_count() {
        for v in topology.edge_vertices(e).into_iter().flatten() {
            if let Some(fs) = per_vertex.get_mut(v as usize) {
                fs.extend(topology.edge_uses(e).into_iter().flatten().map(|u| u.face));
            }
        }
    }
    for fs in &mut per_vertex {
        fs.sort_unstable();
        fs.dedup();
    }
    per_vertex
}

/// Cached names, incident faces, and exact-lookup index of a body's vertices. Empty for a mesh body.
pub(crate) fn vertex_name_index(b: &ModelBody) -> Arc<VertexNameIndex> {
    let build = || {
        if b.body.is_mesh() {
            return Arc::new(VertexNameIndex::empty());
        }
        let incident = vertex_incident_faces(b.body.topology());
        let faces = face_names(b);
        let names = vertex_names_of(&b.body, &incident, &faces);
        let by_numbers = answering_numbers(b).map(|numbers| vertex_names_of(&b.body, &incident, &numbers));
        let mut index = VertexNameIndex::from_parts(names, incident);
        index.by_numbers = by_numbers.unwrap_or_default();
        Arc::new(index)
    };
    let (body, index) = b.names.cache.vertices.get_or_init(|| (b.body.clone(), build()));
    if body.same_shape(&b.body) { index.clone() } else { build() }
}

/// Names of a body's vertices (by B-rep record vertex index): `<face A>|<face B>|…`, numbered
/// with `~k` when repeated along the longest axis of their spread. Empty for a mesh body.
pub fn vertex_names(b: &ModelBody) -> Vec<String> {
    vertex_name_index(b).names.clone()
}

/// Capture the name of the one vertex exactly at the picked point. A name can
/// distinguish two corners here even when it cannot follow them through edits.
pub fn exact_vertex_name_at(b: &ModelBody, point: Vec3) -> Option<String> {
    if !point.is_finite() {
        return None;
    }
    let vertices = vertex_name_index(b);
    let mut at = vertices.names.iter().enumerate().filter(|(i, _)| b.body.vertex_point(*i) == Some(point));
    let (index, name) = at.next()?;
    (at.next().is_none() && vertices.by_name.get(name) == Some(&index)).then(|| name.clone())
}

/// Check the current name itself, without aliases, successors or a pick radius.
/// A numbered corner can keep its name while moving to a different point.
pub fn vertex_has_name_at(b: &ModelBody, name: &str, point: Vec3) -> bool {
    point.is_finite() && vertex_name_index(b).by_name.get(name).is_some_and(|&i| b.body.vertex_point(i) == Some(point))
}

/// Names of `body`'s vertices from `incident` face indices and face names `faces`.
pub(crate) fn vertex_names_of(body: &solidcraft_kernel::Body, incident: &[Vec<u32>], faces: &[String]) -> Vec<String> {
    let mut names: Vec<String> = incident
        .iter()
        .map(|fs| {
            let mut n: Vec<&str> = fs.iter().filter_map(|f| faces.get(*f as usize).map(String::as_str)).filter(|s| !s.is_empty()).collect();
            n.sort();
            n.join("|")
        })
        .collect();
    let limit = names.len().min(body.topology().vertex_count());
    if let Some(prefix) = names.get_mut(..limit) {
        number_pieces_by(prefix, |j| body.vertex_point(j).unwrap_or(Vec3::ZERO), '~', true);
    }
    names
}

/// Index in `b.body.record().vertices` of the vertex at `at`, within the body's pick reach.
/// `None` for a mesh body, an orphan vertex with no incident faces, or a non-finite point.
pub fn vertex_index_at(b: &ModelBody, at: Vec3) -> Option<usize> {
    vertex_near(b, at).map(|(i, _)| i)
}

/// [`vertex_index_at`] with how far that vertex is from `at`, for callers that rank bodies by it.
pub fn vertex_near(b: &ModelBody, at: Vec3) -> Option<(usize, f64)> {
    if b.body.is_mesh() || !at.is_finite() {
        return None;
    }
    let incident = vertex_incident_faces(b.body.topology());
    let reach = (b.body.size() * 2e-3).max(1e-3);
    (0..b.body.topology().vertex_count())
        .filter(|i| incident.get(*i).is_some_and(|fs| !fs.is_empty()))
        .filter_map(|i| Some((b.body.vertex_point(i)?.dist(at), i)))
        .filter(|(d, _)| d.is_finite() && *d <= reach)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(d, i)| (i, d))
}

/// The faces that meet at the vertex of `b` nearest `at`, within the body's pick reach; empty when
/// none is, and for a mesh body. Reads the edges alone and names nothing, so what follows the
/// pointer can ask it at every frame.
pub fn faces_at_vertex(b: &ModelBody, at: Vec3) -> Vec<usize> {
    if b.body.is_mesh() || !at.is_finite() {
        return Vec::new();
    }
    let topology = b.body.topology();
    let ends = |e: usize| topology.edge_vertices(e).into_iter().flatten().map(|v| v as usize);
    let used = |e: &usize| !topology.edge_faces(*e).is_empty();
    let reach = (b.body.size() * 2e-3).max(1e-3);
    let nearest = (0..topology.edge_count())
        .flat_map(|e| ends(e).map(move |v| (e, v)))
        .filter_map(|(e, v)| Some((b.body.vertex_point(v)?.dist(at), e, v)))
        .filter(|(d, e, _)| d.is_finite() && *d <= reach && used(e))
        .min_by(|a, b| a.0.total_cmp(&b.0));
    let Some((_, _, vertex)) = nearest else { return Vec::new() };
    let mut faces: Vec<usize> = (0..topology.edge_count()).filter(|e| ends(*e).any(|v| v == vertex)).flat_map(|e| topology.edge_faces(e)).collect();
    faces.sort_unstable();
    faces.dedup();
    faces
}

/// Names of the faces holding each point within modelling tolerance (any body; empty when none
/// does). Resolve against the exact trimmed faces: a display chord can put a point near a round
/// rim nearer the adjacent wall and save that wall's name instead. A side made from several sketch
/// lines is named by the one under the point ([`ModelBody::picked_face_name`]).
pub fn face_names_at(st: &ModelState, pts: &[Vec3]) -> Vec<String> {
    // Exact distances of a point on two faces at once (walls touching along a line) differ
    // only by rounding: within `ON` the first body's face is the one, as it is at 0.
    const ON: f64 = 1e-9;
    // Each point goes through the bodies in order until one settles it, as it would alone. The
    // points still open at a body are measured on it in one kernel call rather than one each (a
    // point's distances depend on that point alone); should that call fail, each point is
    // measured alone, as before.
    let mut best: Vec<Option<(f64, String)>> = vec![None; pts.len()];
    let mut open: Vec<(usize, Vec3)> = pts.iter().copied().enumerate().collect();
    for b in st.bodies.iter().filter(|b| !b.body.is_mesh()) {
        if open.is_empty() {
            break;
        }
        let name = |f: usize, p: Vec3| b.picked_face_name(f, p).unwrap_or_default();
        // A point on a body's face, found by exact geometry, names that face (#20260).
        let at: Vec<Vec3> = open.iter().map(|(_, p)| *p).collect();
        #[cfg(test)]
        tests::record_face_calls(1);
        let held = b.body.faces_at_points(&at).unwrap_or_else(|_| {
            #[cfg(test)]
            tests::record_face_calls(at.len());
            at.iter().map(|p| b.body.face_at_point(*p).ok().flatten()).collect()
        });
        let mut rest = Vec::new();
        for ((i, p), f) in open.into_iter().zip(held) {
            match (f, best.get_mut(i)) {
                (Some(f), Some(slot)) => *slot = Some((0.0, name(f, p))),
                _ => rest.push((i, p)),
            }
        }
        open = Vec::new();
        if rest.is_empty() {
            continue;
        }
        let tol = (b.body.size() * 1e-3).max(1e-3);
        let at: Vec<Vec3> = rest.iter().map(|(_, p)| *p).collect();
        #[cfg(test)]
        tests::record_face_calls(1);
        let near = b.body.faces_and_dists_at(&at, tol).unwrap_or_else(|_| {
            #[cfg(test)]
            tests::record_face_calls(at.len());
            at.iter().map(|p| b.body.face_and_dist_at(*p, tol)).collect()
        });
        for ((i, p), hit) in rest.into_iter().zip(near) {
            if let (Some((d, f)), Some(slot)) = (hit, best.get_mut(i))
                && slot.as_ref().is_none_or(|(bd, _)| d < *bd - ON)
            {
                *slot = Some((d, name(f, p)));
                if d <= ON {
                    continue;
                }
            }
            open.push((i, p));
        }
    }
    best.into_iter().map(|b| b.map(|(_, name)| name).unwrap_or_default()).collect()
}

/// [`face_names_at`] for the pick of a face to thread. A pick on a rim of a cylinder lies on the
/// cylinder and on the face beside it (a boss's top, its chamfer, the body under it), each at a
/// distance of a rounding error; which one [`face_names_at`] names comes down to the record's
/// order. The cylinder is the face meant: a thread named after the face beside it moves its pick
/// into that face, where no cylinder is (#24989). So of the faces that hold the point, each
/// measured exactly as it is trimmed to within its body's modelling tolerance, the nearest
/// cylinder over every body is named. A point that no cylinder holds is named as
/// [`face_names_at`] names it.
pub fn cylinder_face_names_at(st: &ModelState, pts: &[Vec3]) -> Vec<String> {
    pts.iter()
        .map(|p| {
            let mut best: Option<(f64, &ModelBody, usize)> = None;
            for b in st.bodies.iter().filter(|b| !b.body.is_mesh()) {
                let Ok(faces) = b.body.faces_within(*p, b.body.tolerance()) else { continue };
                for (f, d) in faces {
                    if matches!(solidcraft_kernel::face_surface(&b.body, f), Some(solidcraft_kernel::FaceSurface::Cylinder { .. }))
                        && best.is_none_or(|(bd, _, _)| d < bd)
                    {
                        best = Some((d, b, f));
                    }
                }
            }
            match best {
                Some((_, b, f)) => face_names(b).get(f).cloned().unwrap_or_default(),
                None => face_names_at(st, std::slice::from_ref(p)).pop().unwrap_or_default(),
            }
        })
        .collect()
}

/// Capture a face name from the recorded projection body only: of a side made from several sketch
/// lines, by the one under `point` ([`ModelBody::picked_face_name`]).
pub fn face_name_at_body(body: &ModelBody, point: Vec3) -> Option<String> {
    if body.body.is_mesh() || !point.is_finite() {
        return None;
    }
    if body.body.face_count() > 50_000 {
        return None;
    }
    let tolerance = (body.body.size() * 1e-3).max(1e-3);
    body.picked_face_name(body.body.face_at(point, tolerance)?, point)
}

/// [`face_name_at_body`], only when that name follows exact history ([`face_name_exact`]): a name
/// worked out from geometry, or numbered by where faces lie, can move to another face when an
/// upstream edit changes the model, so a link matching by it would swap its curves.
pub fn exact_face_name_at_body(body: &ModelBody, point: Vec3) -> Option<String> {
    if body.body.is_mesh() || !point.is_finite() || body.body.face_count() > 50_000 {
        return None;
    }
    let tolerance = (body.body.size() * 1e-3).max(1e-3);
    let index = body.body.face_at(point, tolerance)?;
    face_name_exact(body, index).then(|| face_names(body).get(index).filter(|name| !name.is_empty()).cloned()).flatten()
}

/// Whether `name` is a linked face of Import feature `feature` disambiguated by a positional tie
/// number (`F<feature>:link:<digest>#<k>` or `F<feature>:link:<digest>#[…]#<k>`), which can shift
/// onto a different sibling face when faces are added or removed.
pub fn is_tie_numbered_link_face(name: &str, feature: u64) -> bool {
    let clean = name.trim_start_matches(crate::name_lookup::LEGACY_MARK);
    let prefix = format!("F{feature}:link:");
    if !clean.starts_with(&prefix) {
        return false;
    }
    clean.rsplit_once('#').is_some_and(|(_, digits)| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
}

/// Whether `name` (a face name, or an edge/vertex name joining face names with `|`) references a
/// positional tie-numbered linked face of Import feature `feature`.
pub fn has_tie_numbered_link_face(name: &str, feature: u64) -> bool {
    let clean = crate::piece_names::strip_edge_number(name.trim_start_matches(crate::name_lookup::LEGACY_MARK));
    clean.split('|').any(|part| is_tie_numbered_link_face(part, feature))
}

/// The names the faces of `imported` have in `part`, by body, then face (empty where not known):
/// `imported` are the bodies read back from the STEP text `part`'s solid bodies were written to
/// (a linked design), where they stand in it. Each takes the names of the solid of `part` that
/// most of its faces lie on, face by face: the same geometry, so a point well inside a face lies
/// on the face it was written from (and on a face of another solid only where two touch). Of
/// solids that hold as many (two alike in one place), the one the file names it after.
pub fn carried_face_names(part: &ModelState, imported: &[solidcraft_kernel::ImportedBody]) -> Vec<Vec<String>> {
    let solids: Vec<&ModelBody> = part.bodies.iter().filter(|b| !b.body.is_mesh()).collect();
    let indices: Vec<OnceLock<Option<FaceIndex>>> = solids.iter().map(|_| OnceLock::new()).collect();
    let carry = |read: &solidcraft_kernel::ImportedBody| -> Vec<String> {
        // Exact B-rep match: when records were preserved directly without a STEP round-trip,
        // face indices agree 1:1 with no tessellation or spatial lookup needed.
        if let Some(exact) = solids.iter().filter(|b| b.body.same_content(&read.body)).max_by_key(|b| b.name == read.name) {
            if exact.names.cached_names().is_none() && exact.names.origin.is_none() && exact.names.copy_of.is_none() {
                return (0..exact.body.face_count()).map(|k| format!("{}:face:{k}", exact.name)).collect();
            }
            return face_names(exact).as_ref().clone();
        }
        let probe = ModelBody::new(String::new(), read.body.clone(), 0);
        let points: Vec<Option<Vec3>> = face_spots(&probe).into_iter().map(|s| s.map(|s| s.point)).collect();
        let best = solids
            .iter()
            .zip(&indices)
            .filter_map(|(b, index)| {
                let tol = (b.body.size() * 2e-3).max(1e-3);
                let near = b.outline_bounds().inflated(tol);
                if !points.iter().flatten().any(|p| near.contains(*p)) {
                    return None;
                }
                // Like face_name_at_body, a body too large to index is left unnamed.
                let index = index
                    .get_or_init(|| {
                        let mesh = b.mesh();
                        (mesh.triangles.len() <= 2_000_000 && face_count(b) <= 50_000).then(|| FaceIndex::new(&mesh, face_count(b)))
                    })
                    .as_ref()?;
                let hits: Vec<Option<usize>> = points.iter().map(|p| p.and_then(|p| index.face_at(p, tol))).collect();
                Some((hits.iter().flatten().count(), *b, hits))
            })
            .filter(|(n, ..)| *n > 0)
            .max_by_key(|(n, b, _)| (*n, b.name == read.name));
        let Some((_, b, hits)) = best else { return Vec::new() };
        let names = face_names(b);
        hits.into_iter().map(|h| h.and_then(|i| names.get(i).cloned()).unwrap_or_default()).collect()
    };
    // By the number the import names each face by.
    let carry = |read: &solidcraft_kernel::ImportedBody| -> Vec<String> {
        let names = carry(read);
        let Some(numbers) = read.face_numbers.as_ref().filter(|n| n.len() == names.len()) else { return names };
        // (a face the import left out leaves its number unused)
        let mut listed = vec![String::new(); numbers.iter().max().map_or(0, |last| last.saturating_add(1))];
        for (name, &number) in names.into_iter().zip(numbers) {
            if let Some(slot) = listed.get_mut(number) {
                *slot = name;
            }
        }
        listed
    };
    if imported.len() <= 1 {
        return imported.iter().map(carry).collect();
    }
    solidcraft_kernel::map_on_threads(imported, 16, carry).into_iter().map(Option::unwrap_or_default).collect()
}

/// Where a face is, for a script: a point that lies on it and picks it, and the plane, cylinder,
/// cone, sphere or torus it is part of (when it is one).
#[derive(Clone, Copy, Debug)]
pub struct FaceSpot {
    pub point: Vec3,
    pub surface: Option<solidcraft_kernel::FaceSurface>,
}

/// The incentre and inradius of the roomiest triangle (greatest inradius) of each face of a mesh,
/// of face `only` alone if given.
fn roomiest(m: &Mesh, only: Option<usize>) -> Vec<Option<(f64, Vec3)>> {
    let mut best = vec![None; m.tri_face.iter().map(|f| *f as usize + 1).max().unwrap_or(0)];
    for (t, f) in m.triangles.iter().zip(&m.tri_face) {
        let f = *f as usize;
        if only.is_some_and(|i| i != f) {
            continue;
        }
        let Some([a, b, c]) = m.tri(t) else { continue };
        // The incentre weighs each corner by the side opposite it; the inradius is area / half the perimeter.
        let (la, lb, lc) = (b.dist(c), c.dist(a), a.dist(b));
        let perimeter = la + lb + lc;
        let radius = (b - a).cross(c - a).len() / perimeter;
        let centre = (a * la + b * lb + c * lc) / perimeter;
        if let Some(slot) = best.get_mut(f)
            && radius.is_finite()
            && centre.is_finite()
            && slot.is_none_or(|(old, _)| radius > old)
        {
            *slot = Some((radius, centre));
        }
    }
    best
}

/// Keep the established roomiest-triangle point where a face has display triangles: saved
/// picks and named-face lookup use it, including on long, narrow swept faces. Move it onto an
/// analytic surface only while it stays well inside that triangle. A B-rep face without a
/// usable triangle still exists and gets the kernel's trim-aware interior point instead.
fn spot(b: &ModelBody, index: usize, roomiest: Option<(f64, Vec3)>) -> Option<FaceSpot> {
    let surface = solidcraft_kernel::face_surface(&b.body, index);
    if let Some((radius, centre)) = roomiest {
        let point = surface.and_then(|s| s.nearest(centre)).filter(|q| q.dist(centre) <= radius * 0.5).unwrap_or(centre);
        return Some(FaceSpot { point, surface });
    }
    if !b.body.is_mesh() {
        let point = b.body.point_inside_face(index).ok().filter(|p| p.is_finite())?;
        return Some(FaceSpot { point, surface });
    }
    None
}

/// [`face_spot`] of every face of a body, in canonical order.
pub fn face_spots(b: &ModelBody) -> Vec<Option<FaceSpot>> {
    let best = roomiest(&b.mesh(), None);
    let count = if b.body.is_mesh() { best.len() } else { b.body.face_count() };
    (0..count).map(|i| spot(b, i, best.get(i).copied().flatten())).collect()
}

/// Where face `index` of `b` is (`None`: no usable triangle or kernel interior point).
pub fn face_spot(b: &ModelBody, index: usize) -> Option<FaceSpot> {
    spot(b, index, roomiest(&b.mesh(), Some(index)).get(index).copied().flatten())
}

/// Picks from the names listed by `model.faces` on one solid. The caller resolves any
/// names missing from this table in order with `locate_one`, including ambiguous names
/// and names from an older version of the design.
pub fn named_face_picks<'a>(st: &ModelState, body: Option<&str>, requested: &[&'a str]) -> HashMap<&'a str, (String, Vec3)> {
    if requested.len() < 2 {
        return HashMap::new();
    }
    let mut bodies = st.bodies.iter().filter(|b| !b.body.is_mesh() && body.is_none_or(|n| b.name == n));
    let Some(b) = bodies.next() else { return HashMap::new() };
    if bodies.next().is_some() || b.body.held_body().is_some() {
        return HashMap::new();
    }
    let names = names(b);
    let lookup = crate::name_lookup::FaceNameLookup::new(&names);
    let mut faces = HashMap::new();
    for &name in requested {
        if faces.contains_key(name) || crate::sheet::split_sheet_face_name(name).is_some() {
            continue;
        }
        // An exact name can also be a former name or a synonym of another face.
        let matches = lookup.matching_faces(name, names.faces.len());
        if let &[face] = matches.as_slice()
            && names.faces.get(face).is_some_and(|current| current == name)
        {
            faces.insert(name, face);
        }
    }
    if faces.is_empty() {
        return HashMap::new();
    }
    let spots = face_spots(b);
    // Check the analytic spots against the actual trimmed faces in one kernel session.
    // A spot off the face or without an analytic surface still needs named_face_point's
    // full projection. Never call back into the kernel while holding the probe.
    solidcraft_kernel::probe::probe(&b.body, "named face picks", |probe| {
        let mut picks = HashMap::new();
        for (name, face) in faces {
            if let Some(Some(spot)) = spots.get(face)
                && spot.surface.is_some()
                && probe.lies_on_face(face, spot.point.into(), 1e-12)
            {
                picks.insert(name, (b.name.clone(), spot.point));
            }
        }
        picks
    })
    .unwrap_or_default()
}

/// A point on the face with this name, the name `model.faces` lists for it, on the body called
/// `body` or, without one, on any body (see [`locate_one`]): what a command that takes a face as
/// a point is given instead when the face is named.
pub fn named_face_point(st: &ModelState, body: Option<&str>, name: &str) -> Result<Vec3, String> {
    let hit = locate_one(st, body, name)?;
    let b = st.bodies.get(hit.body).ok_or_else(|| format!("no face is named `{name}`"))?;
    face_pick(b, hit.face).ok_or_else(|| format!("face `{name}` has no surface to pick"))
}

/// A point on face `face` of `b` that picks it (`None`: it has no triangles). The spot starts on a
/// display triangle. Project it onto the known face before exact face-name capture; a non-analytic
/// curved face has no analytic projection in `spot`. When the exact projection finds nothing, the
/// spot itself is returned.
pub(crate) fn face_pick(b: &ModelBody, face: usize) -> Option<Vec3> {
    let spot = face_spot(b, face)?;
    match solidcraft_kernel::point_closest(spot.point, &b.body, solidcraft_kernel::Members::Faces(&[face])) {
        Ok(Some(nearest)) => Some(nearest.to),
        _ => Some(spot.point),
    }
}

/// The point on the face this name finds nearest `p`; `None` when the name finds no face (see
/// [`locate_face`]).
pub fn point_on_face(st: &ModelState, name: &str, p: Vec3) -> Option<Vec3> {
    locate_face(st, name, p).map(|hit| hit.point)
}

/// Resolve a legacy named face only on its recorded source body. Return the
/// selected face index as well as the closest point, which may lie on a shared
/// edge and therefore must not be used to pick the face a second time.
pub fn face_on_body(body: &ModelBody, name: &str, p: Vec3) -> Option<(usize, Vec3)> {
    if body.body.is_mesh() {
        return None;
    }
    crate::name_lookup::locate_on(body, name, p).map(|hit| (hit.face, hit.point))
}

/// [`face_on_body`] on the body called `body` in `st`, with a point that picks the face found
/// again by itself: `p` while it still lies on the face, else the face's nearest point clear of
/// its edges (`FaceHit::exact_pick`). The nearest point of a face that moved
/// off `p` is on its edge, which the face beside it shares, and a pick there finds either face.
pub fn face_pick_on_body(st: &ModelState, body: &str, name: &str, p: Vec3) -> Option<(usize, Vec3)> {
    let hit = crate::name_lookup::locate_owned_face(st, body, name, p)?;
    Some((hit.face, hit.exact_pick(st, p).unwrap_or(hit.point)))
}

/// [`face_pick_on_body`] for a command that edits one face and refuses a pick on an edge: the
/// point picks this face and no other (`FaceHit::sole_pick`), so a `p` that lies on an edge the
/// face shares now is moved into the face. Where no point does (a face within the tolerance of
/// another), [`face_pick_on_body`]'s point, which the command then refuses in its own words.
pub fn sole_face_pick_on_body(st: &ModelState, body: &str, name: &str, p: Vec3) -> Option<(usize, Vec3)> {
    let hit = crate::name_lookup::locate_owned_face(st, body, name, p)?;
    Some((hit.face, hit.sole_pick(st, p).or_else(|| hit.exact_pick(st, p)).unwrap_or(hit.point)))
}

/// The face named `name` of `body` for a feature that only needs the surface it lies on (the tool
/// face of a Surface Trim, say), with the point the feature takes on it: found on that body alone, as
/// the feature finds it, so a piece of a face that was split since stands for the whole face. The
/// point keeps clear of the face's edges, so a pick there finds this face again and not its neighbour.
pub fn level_face_pick_on_body(body: &ModelBody, name: &str, p: Vec3) -> Option<(usize, Vec3)> {
    if body.body.is_mesh() {
        return None;
    }
    let mut st = ModelState::default();
    st.bodies.push(body.clone());
    let hit = crate::name_lookup::locate_level_face_on_body(&st, Some(body.name.as_str()), name, p)?;
    Some((hit.face, hit.pick_point(&st, p)))
}

#[cfg(test)]
mod tests {
    thread_local! {
        static WARM_JOBS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    pub(super) fn record_warm_jobs(n: usize) {
        WARM_JOBS.with(|jobs| jobs.set(jobs.get() + n));
    }

    fn take_warm_jobs() -> usize {
        WARM_JOBS.with(|jobs| jobs.replace(0))
    }

    thread_local! {
        static FACE_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// Kernel calls [`face_names_at`] makes to find the faces at its points.
    pub(super) fn record_face_calls(n: usize) {
        FACE_CALLS.with(|calls| calls.set(calls.get() + n));
    }

    fn take_face_calls() -> usize {
        FACE_CALLS.with(|calls| calls.replace(0))
    }

    fn lookup_bodies() -> ModelState {
        let body = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(4., 2., 1.)).unwrap();
        let mut st = ModelState::default();
        st.bodies = (0..13).map(|i| ModelBody::new(format!("Part{i}"), body.clone(), i + 1)).collect();
        st
    }

    // A saved pick that lies on an edge now: where one face must be picked it moves into the face
    // it names; `face_pick_on_body` keeps it, as the features that follow a pick there need.
    #[test]
    fn a_pick_on_a_shared_edge_moves_into_its_face_only_for_a_sole_pick() {
        use crate::appearance::one_face_at;
        let st = lookup_bodies();
        let b = &st.bodies[0];
        let top = one_face_at(b, Vec3::new(2., 1., 1.)).unwrap();
        let name = face_names(b)[top].clone();
        let inside = Vec3::new(1.5, 0.5, 1.);
        assert_eq!(sole_face_pick_on_body(&st, &b.name, &name, inside), Some((top, inside)), "a pick inside the face stays");
        for (at, held) in [(Vec3::new(2., 0., 1.), 2), (Vec3::new(4., 1., 1.), 2), (Vec3::new(0., 0., 1.), 3)] {
            assert_eq!(one_face_at(b, at).unwrap_err().len(), held, "{at:?}");
            assert_eq!(face_pick_on_body(&st, &b.name, &name, at), Some((top, at)), "{at:?} stays for the other callers");
            let (face, point) = sole_face_pick_on_body(&st, &b.name, &name, at).unwrap();
            assert_eq!((face, one_face_at(b, point)), (top, Ok(top)), "{at:?} moved to {point:?}");
            assert!(point.dist(at) < 0.5, "{at:?} moved to {point:?}, near where it was picked");
        }
    }

    // #31540: picking six faces should not compare each name with all six faces.
    #[test]
    fn named_face_picks_share_the_body_lookup() {
        let st = lookup_bodies();
        let b = &st.bodies[0];
        let names = face_names(b);
        let asked: Vec<_> = names.iter().map(String::as_str).collect();
        let expected: Vec<_> = asked.iter().map(|n| named_face_point(&st, Some(&b.name), n).unwrap()).collect();
        let compared = || crate::history_names::COMPARED.with(|n| n.get());
        let before = compared();
        let picks = named_face_picks(&st, Some(&b.name), &asked);
        for (name, point) in asked.iter().zip(expected) {
            let (body, picked) = &picks[name];
            assert_eq!(body, &b.name);
            assert!(picked.dist(point) < 1e-12);
        }
        let work = compared() - before;
        assert!(work <= asked.len(), "{work} comparisons for {} names", asked.len());
    }

    #[test]
    fn named_face_picks_leave_ambiguous_and_historical_names_to_locate_one() {
        let mut st = lookup_bodies();
        let b = &mut st.bodies[0];
        let faces = face_names(b).to_vec();
        let mut info = vec![crate::history_names::FaceInfo::default(); faces.len()];
        info[1].synonyms.push(faces[0].clone());
        info[2].former = Some("F99:top".into());
        b.names = NameCell::saved(Arc::new(Names::new(faces.clone(), info)), None);
        let asked = [faces[0].as_str(), "F99:top", faces[3].as_str()];
        assert!(named_face_picks(&st, None, &asked).is_empty());
        let picks = named_face_picks(&st, Some("Part0"), &asked);
        assert_eq!(picks.len(), 1);
        assert!(picks.contains_key(asked[2]));
        assert!(locate_one(&st, Some("Part0"), asked[0]).unwrap_err().contains("more than one face"));
        assert_eq!(locate_one(&st, Some("Part0"), asked[1]).unwrap().face, 2);
    }

    fn same_hit(a: &FaceHit, b: &FaceHit) {
        assert_eq!((a.body, a.face, a.point), (b.body, b.face, b.point));
        assert_eq!((a.verified, a.on_point), (b.verified, b.on_point));
    }

    #[test]
    fn snapshots_share_one_name_cache_and_keep_the_face_identity_until_the_last_drop() {
        let saved = NameCell::saved(Arc::new(Names::given(Arc::new(vec!["Box:face:0".into()]))), Some(4));
        let identity = saved.names_cell();
        let snapshot = saved.clone();
        assert_eq!(snapshot.id(), saved.id());
        assert_eq!(identity.as_ptr() as usize, saved.id());
        assert!(std::sync::Weak::ptr_eq(&identity, &snapshot.names_cell()));
        assert_eq!(Arc::strong_count(&saved.cache), 2);
        assert_eq!(identity.strong_count(), 1, "cloning the snapshot only clones the outer handle");
        let renamed = snapshot.renamed("Box", "Plate");
        assert_ne!(renamed.id(), saved.id());
        assert_eq!(renamed.cached_names().unwrap().faces[0], "Plate:face:0");
        assert_eq!(renamed.depth(), Some(4));
        drop(saved);
        assert_eq!(identity.upgrade().unwrap().get().unwrap().faces[0], "Box:face:0");
        drop(snapshot);
        assert!(identity.upgrade().is_none());
    }

    #[test]
    fn detaching_a_copy_keeps_its_name_cells_and_leaves_the_live_source_intact() {
        let mut source = ModelBody::new("Box".into(), solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(4., 2., 1.)).unwrap(), 1);
        let mut live = source.clone();
        live.names = NameCell::same(&source).moved_by(&crate::IDENTITY);
        let mut unresolved = live.clone();
        assert!(try_detach_for_cache(&mut unresolved).is_none());
        assert!(unresolved.names.moved_source().is_some());
        source.names = NameCell::known(Arc::new((0..6).map(|i| format!("F1:face:{i}")).collect()));
        live.names = NameCell::same(&source).moved_by(&crate::IDENTITY);
        live.names.saved_at(7);
        let mut cached = live.clone();
        try_detach_for_cache(&mut cached).unwrap();
        assert!(cached.names.is_saved());
        assert!(!cached.names.retains_ancestors());
        assert!(live.names.moved_source().is_some());
        assert_eq!(cached.names.depth(), Some(7));
        assert_eq!(cached.names.chain(), live.names.chain());
        assert_eq!(face_names(&cached), face_names(&source));
        assert!(Arc::ptr_eq(&cached.names.cache, &live.names.cache));
    }

    #[test]
    fn copied_names_share_the_exact_motion_across_snapshots_and_renames() {
        let body = ModelBody::new("Box".into(), solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(4., 2., 1.)).unwrap(), 1);
        let unknown = NameCell::same(&body);
        assert!(unknown.moved_source().is_none());
        let mut shifted = crate::IDENTITY;
        shifted[3][0] = 12.5;
        shifted[3][1] = -0.0;
        for motion in [crate::IDENTITY, shifted] {
            let names = unknown.clone().moved_by(&motion);
            let (_, original) = names.moved_source().unwrap();
            assert_eq!(original.map(|col| col.map(f64::to_bits)), motion.map(|col| col.map(f64::to_bits)));
            for snapshot in [names.clone(), names.renamed("Box", "Plate"), unknown.clone().moved_as(&names)] {
                let (source, kept) = snapshot.moved_source().unwrap();
                assert_eq!(source.name, "Box");
                assert!(std::ptr::eq(original, kept));
            }
        }
        assert!(unknown.moved_source().is_none());
    }

    #[test]
    fn rigid_predecessor_requires_a_non_copy_transform_and_bijective_history() {
        use crate::lineage::Operand;
        let body = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(4., 2., 1.)).unwrap();
        let source = ModelBody::new("Box".into(), body.clone(), 1);
        let before = Arc::new(ModelState::default().with_bodies(vec![source.clone()]));
        let feature: Feature = serde_json::from_value(serde_json::json!({
            "id": 2, "name": "Move", "type": "move", "bodies": ["Box"], "translate": ["0 mm", "0 mm", "0 mm"]
        }))
        .unwrap();
        let mut lineage = Lineage::of(&body, Operand::Body("Box".into()));
        // A rigid transform is allowed to reorder entities: the map must be bijective,
        // rather than requiring that every index remain at its old position.
        lineage.history.faces.swap(0, 1);
        lineage.history.edges.swap(0, 1);
        let made = |feature: Feature, lineage: Option<Lineage>| {
            let mut moved = source.clone();
            let origin = Arc::new(NamingOrigin { feature, before: before.clone(), depth: 1, mats: Vec::new() });
            moved.names = NameCell::traced(Some(origin), lineage.map(Arc::new));
            moved
        };
        assert!(rigid_predecessor(&made(feature.clone(), Some(lineage.clone()))).is_some());
        assert!(rigid_predecessor(&made(feature.clone(), None)).is_none(), "no history is no proof");
        let mut copied = feature.clone();
        let FeatureKind::Move { copy, .. } = &mut copied.kind else { panic!("Move") };
        *copy = true;
        assert!(rigid_predecessor(&made(copied, Some(lineage.clone()))).is_none(), "a copy has its own names");
        let mut duplicate = lineage.clone();
        duplicate.history.faces[1].origins = duplicate.history.faces[0].origins.clone();
        assert!(rigid_predecessor(&made(feature.clone(), Some(duplicate))).is_none(), "two faces from one source are not a rigid move");
        let mut missing = lineage.clone();
        missing.history.edges[0].origins.clear();
        assert!(rigid_predecessor(&made(feature, Some(missing))).is_none(), "an edge with no source is not a rigid move");
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn a_lost_blend_edge_prepares_each_cold_solid_name_cell_once() {
        let doc = crate::Document::new("Missing edge");
        let lost = "Gone:face:1|Gone:face:4";
        let feature: Feature = serde_json::from_value(serde_json::json!({
            "id": 20, "name": "Round", "type": "fillet", "radius": "1",
            "edges": [[0., 0., 0.5]], "edge_names": [lost]
        }))
        .unwrap();
        let mut st = lookup_bodies();
        let ready = names(&st.bodies[0]);
        let cold = st.bodies.len() - 1;
        st.bodies.push(st.bodies[1].clone());
        let mesh = solidcraft_kernel::mesh_body(&[Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z], &[[0, 1, 2], [0, 1, 3], [1, 2, 3], [0, 2, 3]]).unwrap();
        st.bodies.push(ModelBody::new("Mesh".into(), mesh, 18));
        take_warm_jobs();
        for expected in [cold, 0] {
            let error = crate::lost_blend_picks(&doc, &st, &feature).unwrap_err();
            assert!(matches!(error, crate::DocError::Reselect { reference, .. } if reference == lost));
            assert_eq!(take_warm_jobs(), expected);
            assert!(Arc::ptr_eq(&ready, &names(&st.bodies[0])));
            assert!(st.bodies.last().unwrap().names.cached_names().is_none());
        }
    }

    #[test]
    fn cached_face_lookups_schedule_no_name_warmup() {
        let st = lookup_bodies();
        for b in &st.bodies {
            let _ = face_names(b);
        }
        let name = face_names(&st.bodies[0])[0].clone();
        let picked = locate_face(&st, &name, Vec3::ZERO).unwrap();
        let unique = locate_one(&st, None, &name).unwrap();
        take_warm_jobs();
        // The two public lookup paths used by picked origins and named-face commands.
        for _ in 0..145 {
            same_hit(&locate_face(&st, &name, Vec3::ZERO).unwrap(), &picked);
            same_hit(&locate_one(&st, None, &name).unwrap(), &unique);
        }
        assert!(locate_face(&st, "absent:face:0", Vec3::ZERO).is_none());
        assert!(locate_one(&st, None, "absent:face:0").is_err());
        assert_eq!(take_warm_jobs(), 0, "cached names must not dispatch preparation work");
    }

    #[test]
    fn face_lookup_warms_only_cold_and_invalidated_names() {
        // Exercise both entry points as the first reader of a partly named model.
        for picked in [false, true] {
            let mut st = lookup_bodies();
            let name = face_names(&st.bodies[0])[0].clone();
            let lookup = |st: &ModelState, name: &str| {
                if picked { locate_face(st, name, Vec3::ZERO).unwrap() } else { locate_one(st, None, name).unwrap() }
            };
            take_warm_jobs();
            let hit = lookup(&st, &name);
            assert_eq!(take_warm_jobs(), 12, "only the other bodies need names");
            let snapshot = st.clone();
            same_hit(&lookup(&snapshot, &name), &hit);
            assert_eq!(take_warm_jobs(), 0, "snapshots share ready names");

            st.bodies[0].name = "Renamed".into();
            st.bodies[0].names = st.bodies[0].names.renamed("", "Renamed");
            let renamed = lookup(&st, "Renamed:face:0");
            same_hit(&renamed, &hit);
            assert_eq!(take_warm_jobs(), 1, "a rename invalidates only its own names");
            assert!(locate_face(&st, &name, Vec3::ZERO).is_none());
            same_hit(&lookup(&snapshot, &name), &hit);
            assert_eq!(take_warm_jobs(), 0, "the retained snapshot stays ready");

            let source = st.bodies[1].clone();
            st.bodies[1].names = NameCell::same(&source);
            same_hit(&lookup(&st, "Renamed:face:0"), &renamed);
            assert_eq!(take_warm_jobs(), 1, "a lazy moved copy is prepared once");
            assert!(Arc::ptr_eq(&names(&st.bodies[1]), &names(&source)));
            same_hit(&lookup(&st, "Renamed:face:0"), &renamed);
            assert_eq!(take_warm_jobs(), 0);
        }
    }

    /// Pieces lying almost level along the sort axis must keep the order they arrived in, whatever
    /// the low bits of their centres do. The centre is the mean of a tessellated boundary, so those
    /// bits depend on where the loop's polyline starts and can differ between processes — which is
    /// how a name's number used to swap between runs (solidcraft#569).
    #[test]
    fn level_pieces_keep_their_input_order() {
        let piece = |dx: f64| vec![Vec3::new(10.0 + dx, 0.0, 0.0), Vec3::new(10.0 + dx, 0.0, 5.0)];
        for (first, second) in [(0.0, 1e-12), (1e-12, 0.0)] {
            let mut names = vec!["f".to_string(), "f".to_string()];
            let pts = vec![piece(first), piece(second)];
            number_pieces(&mut names, &pts, '#');
            assert_eq!(names, vec!["f#1".to_string(), "f#2".to_string()], "input order not kept for {first} then {second}");
        }
    }

    /// Three pieces spaced just under the tolerance apart: `a` and `b` in one bucket and `b` and `c`
    /// in the next, so a tolerance comparison would call `a≈b` and `b≈c` while `a<c` — the
    /// non-transitivity that leaves `sort_by` without a total order to work with. The key must order
    /// them by bucket, and within a bucket by the order they arrived in.
    #[test]
    fn pieces_just_under_the_tolerance_apart_still_have_a_total_order() {
        let piece = |dx: f64| vec![Vec3::new(10.0 + dx, 0.0, 0.0), Vec3::new(10.0 + dx, 0.0, 5.0)];
        // The grid is the spread of the centres floored at 1e-9; these centres span under 1.0, so it
        // is 1e-9 and the three offsets below sit in buckets 0, 0 and 1.
        let grid = 1e-9;
        let step = grid * 0.4;
        for ((a, b, c), want) in [
            ((0.0, step, 2.0 * step), ["f#1", "f#2", "f#3"]),
            ((2.0 * step, step, 0.0), ["f#3", "f#1", "f#2"]),
            ((0.0, 2.0 * step, step), ["f#1", "f#3", "f#2"]),
            ((step, 0.0, 2.0 * step), ["f#1", "f#2", "f#3"]),
        ] {
            let mut names = vec!["f".to_string(); 3];
            let pts = [a, b, c].iter().map(|d| piece(*d)).collect::<Vec<_>>();
            number_pieces(&mut names, &pts, '#');
            assert_eq!(names, want, "wrong order for offsets {a} {b} {c}");
        }
    }

    use super::*;

    /// Two rods of one radius crossing, the second cut from the first and leaving two pieces far
    /// apart: their faces are put in the order of their mesh centres at every size, turned too,
    /// and without that mesh, whose chord does not grow with the part.
    #[test]
    fn pieces_well_apart_are_numbered_without_a_mesh() {
        for (s, along, across) in [(1.0, Vec3::X, Vec3::Y), (100.0, Vec3::Z, Vec3::X), (100.0, Vec3::new(0.6, 0.8, 0.0), Vec3::Z)] {
            let rod = |axis: Vec3, r: f64| solidcraft_kernel::cylinder(axis * (-15.0 * s), axis, r * s, 30.0 * s).unwrap();
            let cut = solidcraft_kernel::boolean(&rod(along, 5.0), &rod(across, 5.0001), solidcraft_kernel::BoolOp::Cut).unwrap().unwrap();
            let b = ModelBody::new("Rod".into(), cut, 1);
            let centres = face_centres(&b).unwrap();
            // The pieces of the first rod's wall: the faces whose centre is on its axis, off the origin.
            let wall: Vec<usize> = (0..centres.len())
                .filter(|&i| matches!(solidcraft_kernel::face_surface(&b.body, i), Some(solidcraft_kernel::FaceSurface::Cylinder { axis, .. }) if axis.vec().cross(along).len() < 1e-6))
                .collect();
            assert!(wall.len() >= 2, "{wall:?} of {}", centres.len());
            let by_mesh = along_spread(wall.iter().map(|&i| (i, centres[i])).collect());
            for tied in [wall.clone(), wall.iter().rev().copied().collect()] {
                let pieces = PieceCentres::of(&b);
                assert_eq!(pieces.order(tied, centres.len()), by_mesh, "size {s} along {along}");
                assert!(pieces.mesh.get().is_none(), "size {s} along {along} was meshed");
            }
        }
    }

    /// Four posts on the corners of a square tie along two axes, so the last bits of their mesh
    /// centres number them, as they always did.
    #[test]
    fn pieces_that_tie_are_numbered_by_their_mesh_centres() {
        let bar = |lo: Vec3, hi: Vec3| solidcraft_kernel::box_solid(lo, hi).unwrap();
        let cut = |a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body| {
            solidcraft_kernel::boolean(a, b, solidcraft_kernel::BoolOp::Cut).unwrap().unwrap()
        };
        let block = bar(Vec3::ZERO, Vec3::new(30.0, 30.0, 10.0));
        let once = cut(&block, &bar(Vec3::new(10.0, -1.0, 5.0), Vec3::new(20.0, 31.0, 11.0)));
        let posts = cut(&once, &bar(Vec3::new(-1.0, 10.0, 5.0), Vec3::new(31.0, 20.0, 11.0)));
        let b = ModelBody::new("Posts".into(), posts, 1);
        let centres = face_centres(&b).unwrap();
        let tops: Vec<usize> = (0..centres.len()).filter(|&i| (centres[i].z - 10.0).abs() < 1e-9).collect();
        assert_eq!(tops.len(), 4);
        let pieces = PieceCentres::of(&b);
        assert_eq!(pieces.order(tops.clone(), centres.len()), along_spread(tops.iter().map(|&i| (i, centres[i])).collect()));
        assert!(pieces.mesh.get().is_some(), "their exact centres leave the order open");
        let unmeasured = PieceCentres::unmeasured();
        assert!(!unmeasured.needed());
        assert_eq!(unmeasured.order(tops.clone(), centres.len()), tops);
        assert!(unmeasured.needed());
    }

    /// Whenever [`clear_order`] gives an order, centres anywhere in the balls sort that way.
    #[test]
    fn a_clear_order_holds_anywhere_in_the_balls() {
        let mut seed: u64 = 34710;
        let mut next = move || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
        };
        let mut clear = 0;
        for _ in 0..2000 {
            let size = [1e-3, 1.0, 1e4][((next() + 1.0) * 1.5) as usize % 3];
            let flat = next().abs();
            let count = 2 + ((next() + 1.0) * 2.0) as usize;
            let balls: Vec<(usize, Vec3, f64)> =
                (0..count).map(|i| (i, Vec3::new(next() * flat, next(), next() * flat) * size, next().abs() * 0.1 * size)).collect();
            let Some(order) = clear_order(&balls) else { continue };
            clear += 1;
            for _ in 0..8 {
                let moved = balls
                    .iter()
                    .map(|&(i, c, r)| (i, c + Vec3::new(next().signum(), next().signum(), next().signum()) * (r / 3f64.sqrt())))
                    .collect();
                assert_eq!(along_spread(moved), order, "{balls:?}");
            }
        }
        assert!(clear > 300, "only {clear} were clear");
    }

    /// Pieces so far out that the numbers of [`ordered_along`]'s grid run out keep the order they came
    /// in: that is left to it, and a little nearer, where the numbers still tell them apart, is not.
    #[test]
    fn pieces_past_the_grids_numbers_are_left_to_the_mesh() {
        for (far, clear) in [(1e12, false), (-1e12, false), (1e10, false), (8.9e9, true), (-8.9e9, true)] {
            for step in [Vec3::X, Vec3::Y, Vec3::Z] {
                let balls = [(0, step * far, 0.1), (1, step * (far - 1.0), 0.1)];
                let old = along_spread(balls.iter().map(|&(i, c, _)| (i, c)).collect());
                assert_eq!(clear_order(&balls), clear.then(|| vec![1, 0]), "{far} along {step}");
                assert!(!clear || old == [1, 0], "{far} along {step}: {old:?}");
            }
        }
        // 100 mm apart, as reported: the two numbers are one.
        let at = [(0, Vec3::X * 1e12), (1, Vec3::X * (1e12 - 100.0))];
        assert_eq!(along_spread(at.to_vec()), [0, 1]);
        assert_eq!(clear_order(&at.map(|(i, c)| (i, c, 1.0))), None);
    }

    /// A curve id may hold a character outside ASCII (`F2:side:曲`), and the name of a blend face
    /// holds the curve id of the edge it replaced. The name was read a byte at a time, which cut
    /// that character in half and panicked.
    #[test]
    fn test_face_name_end_handles_non_ascii_curve_id() {
        let read = |name: &str| std::panic::catch_unwind(|| face_name_end(name, 0)).expect("a name with a non-ASCII curve id must not panic");
        // The name of a blend face holds the whole edge it replaced: the `|` inside it is its own.
        let name = "F5:blend(F2:side:曲|F2:top)";
        let end = read(name).expect("the name of one face ends at the end of the text");
        assert_eq!(&name[..end], name, "the whole name is the one face name");
        // A `|` outside the blend's own edge separates two faces.
        let pair = "F5:blend(F2:side:曲|F2:top)|F6:+y";
        let end = read(pair).expect("the first face of a pair ends at its bar");
        assert_eq!(&pair[..end], "F5:blend(F2:side:曲|F2:top)", "the first face of a pair is the blend face");
        assert_eq!(face_name_end(pair, end + 1), Some(pair.len()), "the second face of a pair ends at the end of the text");
    }

    /// A curve id may hold a character outside ASCII (`F2:side:曲`), and the name of a blend face
    /// holds the curve id of the edge it replaced (`F5:blend(F2:side:曲|F2:top)`). The name was
    /// read a byte at a time, which cut that character in half and panicked; `blend_seams` reads
    /// the name of every blend face, so it panicked on any body that had one.
    #[test]
    fn blend_seams_reads_a_face_name_with_a_non_ascii_curve_id() {
        for curve in ["曲", "é"] {
            let body = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(4., 2., 1.)).unwrap();
            let mut body = ModelBody::new("Blend".into(), body, 1);
            let faces = face_count(&body);
            // The blend face names the edge it replaced; the other faces are the sides of it.
            let mut names = vec![format!("F2:side:{curve}"); faces];
            names[0] = format!("F5:blend(F2:side:{curve}|F2:top)");
            body.names = NameCell::known(Arc::new(names));
            let seams = blend_seams(&body);
            assert!(!seams.is_empty(), "the blend face meets the faces it rounded");
            assert!(seams.iter().all(|s| s.kind == BlendSeamKind::Contact), "a blend face meets the face it rounded: {seams:?}");
        }
    }

    /// Which faces an edge separates is the body's topology, so the seams are the same on a body
    /// without display triangles. A box's front face and a cylinder's wall are each named as a
    /// blend between the bottom and the top: two seams, at height 0 and at the full height. The
    /// box's two side edges are ends of the blend, and the wall's own seam bounds one face.
    #[test]
    fn blend_seams_do_not_need_the_display_mesh() {
        let block = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(4., 2., 1.)).unwrap();
        let round = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 4., 9.).unwrap();
        let cases = [
            (block, [6, 12, 8], 1., [Vec3::new(2., 0., 0.5), Vec3::new(2., 1., 0.), Vec3::new(2., 1., 1.)]),
            (round, [3, 3, 2], 9., [Vec3::new(4., 0., 4.5), Vec3::new(1., 0., 0.), Vec3::new(1., 0., 9.)]),
        ];
        for (body, [faces, edges, vertices], height, points) in cases {
            assert_eq!([body.face_count(), body.edge_count(), body.vertex_count()], [faces, edges, vertices]);
            let [blend, bottom, top] = points.map(|p| body.face_at_point(p).unwrap().unwrap());
            let mut names: Vec<String> = (0..faces).map(|f| format!("F2:side:l{f}")).collect();
            names[blend] = "F5:blend(F2:bottom|F2:top)".into();
            names[bottom] = "F2:bottom".into();
            names[top] = "F2:top".into();
            let mut body = ModelBody::new("Part".into(), body, 1);
            body.names = NameCell::known(Arc::new(names));
            let bare = body.clone().with_reference_mesh_for_test(Mesh::default());
            assert!(!body.mesh().triangles.is_empty() && bare.mesh().triangles.is_empty());
            assert_eq!(blend_seams(&bare), blend_seams(&body), "the same edges, in the same order");
            for (what, body) in [("with triangles", &body), ("without triangles", &bare)] {
                let seams = blend_seams(body);
                assert!(seams.iter().all(|s| s.kind == BlendSeamKind::Contact && !s.corner), "{what}: {seams:?}");
                let mut heights: Vec<f64> = seams
                    .iter()
                    .map(|s| {
                        let curve = body.body.edge_curve(s.edge).unwrap();
                        let [t0, t1] = curve.interval();
                        let middle = curve.point(0.5 * (t0 + t1)).unwrap();
                        assert!(body.body.point_lies_on_face(blend, middle, 1e-8).unwrap().is_some(), "{what}: {middle:?} is off the blend");
                        middle.z
                    })
                    .collect();
                heights.sort_by(f64::total_cmp);
                assert_eq!(heights.len(), 2, "{what}: the blend's seams with the bottom and the top");
                assert!(heights[0].abs() < 1e-8 && (heights[1] - height).abs() < 1e-8, "{what}: {heights:?}");
            }
        }
        // A mesh body has no edges, whatever its one face is called.
        let corners = [Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z];
        let mesh = solidcraft_kernel::mesh_body(&corners, &[[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]]).unwrap();
        let mut mesh = ModelBody::new("Scan".into(), mesh, 1);
        mesh.names = NameCell::known(Arc::new(vec!["F5:blend(F2:bottom|F2:top)".into()]));
        assert_eq!(blend_seams(&mesh), []);
    }

    /// The `:blend` mark is the outer face's role. A name that holds a blend inside it (an inner
    /// face naming a blend) is not a blend face, and the edge it holds is not one it replaced.
    #[test]
    fn test_blend_edge_is_read_at_the_outer_face_role_only() {
        assert_eq!(blend_edge("F5:blend(F4:+y|F4:+z)"), Some("F4:+y|F4:+z"));
        assert_eq!(blend_edge("F5:blend:F4:+y|F4:+z"), Some("F4:+y|F4:+z"));
        assert_eq!(blend_edge("F3:inner(F5:blend(F4:+y|F4:+z))"), None);
        assert_eq!(blend_edge("F4:+x|F5:blend(F4:+y|F4:+z)"), None);
    }

    /// A cone's tip repeats its apex vertex, so a triangle can have a zero-length edge. The nearest
    /// point on it must still be a real point (it used to be NaN, which broke picking the tip).
    #[test]
    fn closest_point_on_a_degenerate_triangle_is_finite() {
        let (a, c) = (Vec3::new(0., 0., 0.), Vec3::new(2., 0., 0.));
        for (b, c) in [(a, c), (c, c), (a, a)] {
            for p in [Vec3::new(1., 1., 0.), Vec3::new(-1., 0.5, 0.), Vec3::new(3., -2., 1.), a] {
                let q = closest(p, a, b, c);
                assert!(q.x.is_finite() && q.y.is_finite() && q.z.is_finite(), "{a:?} {b:?} {c:?} {p:?} -> {q:?}");
            }
        }
        assert_eq!(closest(Vec3::new(1., 1., 0.), a, a, c), Vec3::new(1., 0., 0.));
    }

    #[test]
    fn merged_face_votes_collectively_for_pieces_of_one_source() {
        let body = ModelBody::new("Input".into(), solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(4., 1., 1.)).unwrap(), 1);
        let mut mesh = Mesh::default();
        let mut points = Vec::new();
        for i in 0..3u32 {
            let x = f64::from(i);
            mesh.positions.extend([Vec3::new(x, 0., 0.), Vec3::new(x + 0.8, 0., 0.), Vec3::new(x, 0.8, 0.)]);
            mesh.triangles.push([i * 3, i * 3 + 1, i * 3 + 2]);
            mesh.tri_face.push(i);
            points.push(Vec3::new(x + 0.2, 0.2, 0.));
        }
        let pieces = Arc::new(vec!["F1:side:wall#1".into(), "F1:side:wall#2".into(), "F1:side:wall#3".into()]);
        assert_eq!(vote(&points, &[(&body, FaceIndex::new(&mesh, 3), pieces)], 1e-8, None).as_deref(), Some("F1:side:wall"));
        let distinct = Arc::new(vec!["F1:side:wall#1".into(), "F2:side:wall#2".into(), "F3:side:wall#3".into()]);
        let inputs = [(&body, FaceIndex::new(&mesh, 3), distinct)];
        assert_eq!(vote(&points, &inputs, 1e-8, None), None);
        assert_eq!(vote(&points[..2], &inputs, 1e-8, None), None, "equal different-source votes must not pick a lexicographic winner");
    }

    #[test]
    fn vote_breaks_coplanar_opposite_normal_ties_and_keeps_sole_opposite_hit() {
        let body = ModelBody::new("Input".into(), solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(1., 1., 1.)).unwrap(), 1);
        let mut mesh = Mesh::default();
        // Face 0 faces +X, face 1 lies in the exact same x = 0 plane facing -X (as across a
        // zero-width tear relief).
        mesh.positions.extend([
            Vec3::new(0., 0., 0.),
            Vec3::new(0., 1., 0.),
            Vec3::new(0., 0., 1.),
            Vec3::new(0., 0., 0.),
            Vec3::new(0., 0., 1.),
            Vec3::new(0., 1., 0.),
        ]);
        mesh.triangles.push([0, 1, 2]);
        mesh.tri_face.push(0);
        mesh.triangles.push([3, 4, 5]);
        mesh.tri_face.push(1);
        let names = Arc::new(vec!["F7:bend.end0".into(), "F2:far:l2".into()]);
        let inputs = [(&body, FaceIndex::new(&mesh, 2), names)];
        let pts = [Vec3::new(0., 0.25, 0.25), Vec3::new(0., 0.2, 0.3)];
        let neg_x = [Some(Vec3::new(-1., 0., 0.)), Some(Vec3::new(-1., 0., 0.))];
        let pos_x = [Some(Vec3::new(1., 0., 0.)), Some(Vec3::new(1., 0., 0.))];
        // Even with +X listed first, -X sample normals match F2:far:l2.
        assert_eq!(vote_with_normals(&pts, &neg_x, &inputs, 1e-4, None).as_deref(), Some("F2:far:l2"));
        assert_eq!(vote_with_normals(&pts, &pos_x, &inputs, 1e-4, None).as_deref(), Some("F7:bend.end0"));
        // A sole opposite-facing hit (such as a cut tool wall) still matches.
        let mut sole = Mesh::default();
        sole.positions.extend([Vec3::new(0., 0., 0.), Vec3::new(0., 1., 0.), Vec3::new(0., 0., 1.)]);
        sole.triangles.push([0, 1, 2]);
        sole.tri_face.push(0);
        let sole_inputs = [(&body, FaceIndex::new(&sole, 1), Arc::new(vec!["F3:tool".into()]))];
        assert_eq!(vote_with_normals(&pts, &neg_x, &sole_inputs, 1e-4, None).as_deref(), Some("F3:tool"));
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn release_fixture(count: usize) -> (Arc<ModelState>, Vec<std::sync::Weak<ModelState>>) {
        let body = ModelBody::new("Original release fixture".into(), solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(1., 1., 1.)).unwrap(), 1);
        let feature: Feature = serde_json::from_value(serde_json::json!({
            "id":1,"name":"Original naming boundary","type":"body_transfer","bodies":[],
            "from":0,"to":1,"transform":crate::IDENTITY
        }))
        .unwrap();
        let mut state = Arc::new(ModelState::default());
        let mut weak = vec![Arc::downgrade(&state)];
        for depth in 0..count {
            let mut next = body.clone();
            next.names = NameCell::new(Some(Arc::new(NamingOrigin { feature: feature.clone(), before: state, depth, mats: Vec::new() })));
            let mut next_state = ModelState::default();
            next_state.bodies.push(next);
            state = Arc::new(next_state);
            weak.push(Arc::downgrade(&state));
        }
        (state, weak)
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn deep_naming_ancestry_releases_without_timeline_sized_call_stack() {
        let (state, weak) = release_fixture(20_000);
        let held = state.clone();
        drop(state);
        assert!(weak.iter().all(|node| node.upgrade().is_some()), "a live shared model retains its complete ancestry");
        std::thread::Builder::new().stack_size(256 * 1024).spawn(move || drop(held)).unwrap().join().unwrap();
        assert!(weak.iter().all(|node| node.upgrade().is_none()), "no ancestor or geometry is leaked after the last owner closes");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn long_placed_copy_chain_reclaims_every_source_on_a_small_stack() {
        let mut body = ModelBody::new("Original copied fixture".into(), solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(1., 1., 1.)).unwrap(), 1);
        let mut weak = Vec::new();
        for _ in 0..20_000 {
            let names = NameCell::same(&body);
            weak.push(Arc::downgrade(names.copy_of.as_ref().unwrap()));
            body.names = names;
        }
        std::thread::Builder::new().stack_size(256 * 1024).spawn(move || drop(body)).unwrap().join().unwrap();
        assert!(weak.iter().all(|node| node.upgrade().is_none()));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn concurrent_final_naming_owners_do_not_leak_or_mutate_shared_ancestors() {
        let (state, weak) = release_fixture(8_000);
        let owner = NameCell::same(&state.bodies[0]);
        let other = owner.clone();
        drop(state);
        let barrier = Arc::new(std::sync::Barrier::new(2));
        let gate = barrier.clone();
        let first = std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(move || {
                gate.wait();
                drop(owner);
            })
            .unwrap();
        let second = std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(move || {
                barrier.wait();
                drop(other);
            })
            .unwrap();
        first.join().unwrap();
        second.join().unwrap();
        assert!(weak.iter().all(|node| node.upgrade().is_none()));
    }

    /// A face is named after the nearest sketch curve; skipping curves by their boxes finds the
    /// same curve as measuring every one, the first of equally near ones included.
    #[test]
    fn the_curve_index_finds_the_curve_a_full_scan_finds() {
        use solidcraft_sketch::{Sketch, find_profiles, solve};
        let mut sketch = Sketch::new();
        for i in 0..6 {
            for j in 0..4 {
                sketch.add_circle(Vec2::new(10. * f64::from(i), 10. * f64::from(j)), 2.5, None, Some(&format!("c{i}_{j}"))).unwrap();
            }
        }
        sketch.add_line(Vec2::new(-5., -5.), Vec2::new(55., -5.), None, None, Some("bottom")).unwrap();
        sketch.add_arc(Vec2::new(25., 15.), Vec2::new(45., 15.), Vec2::new(5., 15.), [None; 3], Some("arc")).unwrap();
        let hidden = sketch.add_line(Vec2::new(-5., 12.), Vec2::new(60., 12.), None, None, Some("guide")).unwrap();
        sketch.curves[hidden].construction = true;
        let report = solve(&mut sketch);
        let profiles = find_profiles(&sketch);
        let ss = crate::SolvedSketch {
            guessed_side_names: false,
            feature: 1,
            name: "S".into(),
            plane: cad_values::Plane::XY,
            sketch,
            report,
            profiles,
            profiles_3d: Vec::new(),
            ends: Default::default(),
        };
        let full_scan = |q: Vec2| {
            let mut best: Option<(f64, String)> = None;
            for (ci, c) in ss.sketch.curves.iter().enumerate().filter(|(_, c)| !c.construction) {
                for s in ss.sketch.segs(ci) {
                    let d = polyline_dist(&s.polyline(1e-3), q);
                    if best.as_ref().is_none_or(|(bd, _)| d < *bd) {
                        best = Some((d, c.id.clone()));
                    }
                }
            }
            best
        };
        let curves = Curves::of(&ss);
        // A grid of points over and around the sketch; x = 5, 15, ... lie midway between circles.
        for x in -16..=124 {
            for y in -16..=84 {
                let q = Vec2::new(f64::from(x) * 0.5, f64::from(y) * 0.5);
                assert_eq!(curves.nearest(q), full_scan(q), "at {q:?}");
            }
        }
        assert_eq!(curves.nearest(Vec2::new(5., 0.)).map(|(_, id)| id).as_deref(), Some("c0_0"), "a tie keeps the first curve");
        assert!(curves.segs.iter().all(|(id, ..)| id != "guide"), "construction curves name nothing");
    }

    #[test]
    fn mesh_adjacency_uses_exact_brep_edges() {
        let body = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(4., 2., 1.)).unwrap();
        let body = ModelBody::new("Cube".into(), body, 1);
        let pairs = mesh_adjacency(&body);
        assert_eq!(pairs.len(), 12);
    }

    /// #18013: saved edge references keep their names on a design with one solid body and one
    /// imported mesh body. The solid's edges are named from its exact edges and each name still
    /// finds its edge; the mesh body (no exact edges) is named from its display mesh, unchanged.
    #[test]
    fn saved_edge_names_stay_on_a_solid_and_an_imported_mesh_body() {
        let solid = ModelBody::new("Block".into(), solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(4., 2., 1.)).unwrap(), 1);
        // An imported mesh box: 12 triangles.
        let c = |i: u32| Vec3::new(10. + (i & 1) as f64 * 3., ((i >> 1) & 1) as f64 * 2., ((i >> 2) & 1) as f64);
        let quads = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
        let (mut pos, mut tris) = (Vec::new(), Vec::new());
        for q in quads {
            for t in [[q[0], q[2], q[1]], [q[0], q[3], q[2]]] {
                let n = pos.len() as u32;
                pos.extend(t.iter().map(|i| c(*i)));
                tris.push([n, n + 1, n + 2]);
            }
        }
        let mesh = ModelBody::new("MeshPart".into(), solidcraft_kernel::mesh_body(&pos, &tris).unwrap(), 2);
        assert!(mesh.body.is_mesh());
        let st = ModelState::default().with_bodies(vec![solid, mesh]);
        for b in &st.bodies {
            let names = edge_names(b);
            let mut before = naive_edge_names(b);
            if b.body.is_mesh() {
                // The display mesh of a mesh body carries no face pairs per edge, so the names
                // are the same as before (empty) and there is no saved reference to find.
                assert_eq!(names, before, "{}: edge names changed", b.name);
                continue;
            } else {
                assert!(!before.is_empty(), "{}: no edges to name", b.name);
                let mut now = names.clone();
                now.sort();
                before.sort();
                assert_eq!(now, before, "{}: edge names changed", b.name);
            }
            for (i, ps) in b.mesh().edges.iter().enumerate() {
                let mid = ps[ps.len() / 2];
                let saved = edge_names_at(b, &[mid]);
                assert_eq!(saved.len(), 1);
                assert!(!saved[0].is_empty(), "{}: edge {i} has no name", b.name);
                assert!(find_edge(b, &saved[0], mid).is_ok(), "{}: saved edge {} is lost", b.name, saved[0]);
            }
        }
    }

    #[test]
    fn face_names_at_chooses_nearest_face_across_all_bodies() -> Result<(), Box<dyn std::error::Error>> {
        let body1 = solidcraft_kernel::box_solid(Vec3::new(-22.3, 0.0, 0.0), Vec3::new(-22.3 + 200.0, 100.0, 20.0))?;
        let mb1 = ModelBody::new("Body1".into(), body1, 1);

        let body2 = solidcraft_kernel::box_solid(Vec3::new(-37.5, 0.0, 0.0), Vec3::new(-37.5 + 15.0, 100.0, 20.0))?;
        let mb2 = ModelBody::new("Body2".into(), body2, 2);

        let st = ModelState::default().with_bodies(vec![mb1.clone(), mb2.clone()]);

        let pt = Vec3::new(-22.5, 50.0, 10.0);
        let names = face_names_at(&st, &[pt]);
        assert_eq!(names.len(), 1);
        let body2_faces = face_names(&mb2);
        assert!(body2_faces.contains(&names[0]), "expected a face belonging to Body2, got '{}'", names[0]);
        Ok(())
    }

    #[test]
    fn carried_face_names_matches_exact_brep_records_without_meshing() {
        let a = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 5.0)).unwrap();
        let b = solidcraft_kernel::cylinder(Vec3::new(30.0, 0.0, 0.0), Vec3::Z, 4.0, 12.0).unwrap();
        let mut plate = ModelBody::new("Plate".into(), a.clone(), 1);
        plate.names = NameCell::known(Arc::new((0..a.face_count()).map(|k| format!("F1:face:{k}")).collect()));
        let mut pin = ModelBody::new("Pin".into(), b.clone(), 2);
        pin.names = NameCell::known(Arc::new((0..b.face_count()).map(|k| format!("F2:face:{k}")).collect()));
        let st = ModelState::default().with_bodies(vec![plate, pin]);
        assert!(st.bodies.iter().all(|mb| mb.cached_mesh().is_none()));
        let inputs = [
            solidcraft_kernel::NativeRecordBody { name: "Plate".into(), body: &a, issues: Vec::new() },
            solidcraft_kernel::NativeRecordBody { name: "Pin".into(), body: &b, issues: Vec::new() },
        ];
        let (_, imp) = solidcraft_kernel::records_from_bodies("Part", &inputs).unwrap();
        let carried = carried_face_names(&st, &imp.bodies);
        assert_eq!(carried.len(), 2);
        assert_eq!(carried[0], *face_names(&st.bodies[0]));
        assert_eq!(carried[1], *face_names(&st.bodies[1]));
        assert!(st.bodies.iter().all(|mb| mb.cached_mesh().is_none()), "exact-record matching must not trigger reference meshing");
    }

    /// #42564: the names stand at the faces' numbers in the file, also where the import left one out.
    #[test]
    fn carried_names_stand_at_the_numbers_of_the_file() {
        let a = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 5.0)).unwrap();
        let mut plate = ModelBody::new("Plate".into(), a.clone(), 1);
        plate.names = NameCell::known(Arc::new((0..6).map(|k| format!("F1:face:{k}")).collect()));
        let st = ModelState::default().with_bodies(vec![plate]);
        let inputs = [solidcraft_kernel::NativeRecordBody { name: "Plate".into(), body: &a, issues: Vec::new() }];
        let (_, imp) = solidcraft_kernel::records_from_bodies("Part", &inputs).unwrap();
        let mut bodies = imp.bodies.to_vec();
        bodies[0].face_numbers = Some(vec![4, 5, 7, 0, 1, 2]);
        let carried = carried_face_names(&st, &bodies);
        assert_eq!(carried[0], ["F1:face:3", "F1:face:4", "F1:face:5", "", "F1:face:0", "F1:face:1", "", "F1:face:2"]);
    }

    fn naive_edge_names(b: &ModelBody) -> Vec<String> {
        let m = b.mesh();
        let faces = face_names(b);
        let mut out: Vec<String> = m
            .edge_faces
            .iter()
            .map(|fs| {
                let mut n: Vec<&str> = fs.iter().filter_map(|f| faces.get(*f as usize).map(String::as_str)).collect();
                n.sort();
                n.join("|")
            })
            .collect();
        let mut groups: std::collections::BTreeMap<String, Vec<usize>> = std::collections::BTreeMap::new();
        for (i, n) in out.iter().enumerate() {
            groups.entry(n.clone()).or_default().push(i);
        }
        for (n, same) in groups {
            if same.len() < 2 {
                continue;
            }
            let order = along_spread(
                same.iter()
                    .map(|&j| {
                        let ps = m.edges.get(j).cloned().unwrap_or_default();
                        let c = ps.iter().fold(Vec3::ZERO, |a, p| a + *p) * (1.0 / ps.len().max(1) as f64);
                        (j, c)
                    })
                    .collect(),
            );
            for (k, j) in order.iter().enumerate() {
                if let Some(slot) = out.get_mut(*j) {
                    *slot = format!("{n}~{}", k + 1);
                }
            }
        }
        out
    }

    fn naive_vertex_names(b: &ModelBody) -> Vec<String> {
        if b.body.is_mesh() {
            return Vec::new();
        }
        let record = b.body.try_record().unwrap();
        let incident = vertex_incident_faces(b.body.topology());
        let faces = face_names(b);
        let mut out: Vec<String> = incident
            .iter()
            .map(|fs| {
                let mut n: Vec<&str> = fs.iter().filter_map(|f| faces.get(*f as usize).map(String::as_str)).filter(|s| !s.is_empty()).collect();
                n.sort();
                n.join("|")
            })
            .collect();
        let mut groups: std::collections::BTreeMap<String, Vec<usize>> = std::collections::BTreeMap::new();
        for (i, (n, _)) in out.iter().zip(&record.vertices).enumerate() {
            if !n.is_empty() {
                groups.entry(n.clone()).or_default().push(i);
            }
        }
        for (n, same) in groups {
            if same.len() < 2 {
                continue;
            }
            let order = along_spread(
                same.iter()
                    .map(|&j| {
                        let p = record.vertices[j].point;
                        (j, Vec3::new(p[0], p[1], p[2]))
                    })
                    .collect(),
            );
            for (k, j) in order.iter().enumerate() {
                if let Some(slot) = out.get_mut(*j) {
                    *slot = format!("{n}~{}", k + 1);
                }
            }
        }
        out
    }

    #[test]
    fn cached_edge_and_vertex_names_match_uncached_across_fillets_cuts_renames_and_resets() {
        let doc = crate::Document {
            features: serde_json::from_value(serde_json::json!([
                {
                    "id": 1, "name": "Box1", "type": "box", "body_names": ["Block"],
                    "corner": [0.0, 0.0, 0.0], "length": "20 mm", "width": "10 mm", "height": "10 mm", "operation": "new_body"
                },
                {
                    "id": 2, "name": "Cut1", "type": "box",
                    "corner": [5.0, -1.0, 4.0], "length": "10 mm", "width": "12 mm", "height": "10 mm", "operation": "cut"
                },
                {
                    "id": 3, "name": "Fillet1", "type": "fillet",
                    "edges": [[0.0, 5.0, 10.0], [20.0, 5.0, 10.0]], "radius": "1 mm", "body": "Block"
                }
            ]))
            .unwrap(),
            ..crate::Document::default()
        };
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().map(|r| (&r.name, &r.error)).collect::<Vec<_>>());

        let verify_body = |label: &str, body: &ModelBody| {
            let expected_edges = naive_edge_names(body);
            let expected_vertices = naive_vertex_names(body);
            assert_eq!(edge_names(body), expected_edges, "{label}: cached edge_names mismatch");
            assert_eq!(edge_names_from(body, &face_names(body)), expected_edges, "{label}: edge_names_from mismatch");
            assert_eq!(vertex_names(body), expected_vertices, "{label}: cached vertex_names mismatch");

            let m = body.mesh();
            for (i, name) in expected_edges.iter().enumerate() {
                if name.is_empty() {
                    continue;
                }
                let near = m.edges.get(i).and_then(|pts| pts.first()).copied().unwrap_or(Vec3::ZERO);
                let hit = locate_edge(body, name, near).unwrap_or_else(|e| panic!("{label}: edge `{name}` failed: {e}"));
                assert_eq!(hit.edge, i, "{label}: edge `{name}` resolved to wrong index");
            }
            if !body.body.is_mesh() {
                let rec = body.body.try_record().unwrap();
                for (v, name) in expected_vertices.iter().enumerate() {
                    if name.is_empty() {
                        continue;
                    }
                    let p = rec.vertices[v].point;
                    let hit =
                        locate_vertex(body, name, Vec3::new(p[0], p[1], p[2])).unwrap_or_else(|e| panic!("{label}: vertex `{name}` failed: {e}"));
                    assert_eq!(hit.vertex, v, "{label}: vertex `{name}` resolved to wrong index");
                }
            }
        };

        for (label, st) in [("box", model.state_before(2)), ("cut", model.state_before(3)), ("fillet", model.state())] {
            let body = st.body("Block").unwrap();
            verify_body(label, body);
        }

        // Duplicate face names trigger `~1`/`~2` numbering on both edges and vertices.
        let mut dup = ModelBody::new("Dup".into(), solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(8., 4., 2.)).unwrap(), 1);
        let nf = face_count(&dup);
        dup.names = NameCell::known(Arc::new(vec!["shared".into(); nf]));
        assert!(edge_names(&dup).iter().any(|n| n.contains('~')), "duplicate edge names should be disambiguated");
        assert!(vertex_names(&dup).iter().any(|n| n.contains('~')), "duplicate vertex names should be disambiguated");
        verify_body("duplicate_known", &dup);

        // `NameCell::same` on a rotated copy shares face names, but computes its own geometry-dependent edge/vertex caches.
        let rot_z: crate::Mat = [[0.0, -1.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let rotated = solidcraft_kernel::transform_matrix(&dup.body, rot_z).unwrap();
        let mut moved = ModelBody::new("Moved".into(), rotated, 1);
        moved.names = NameCell::same(&dup);
        assert!(Arc::ptr_eq(&names(&moved), &names(&dup)));
        assert!(!Arc::ptr_eq(&edge_name_index(&moved), &edge_name_index(&dup)));
        assert!(!Arc::ptr_eq(&vertex_name_index(&moved), &vertex_name_index(&dup)));
        verify_body("moved_same", &moved);

        // Non-saved body rename invalidates cached edge and vertex names.
        let mut plain = ModelBody::new("Plain".into(), solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(6., 3., 2.)).unwrap(), 1);
        verify_body("plain_before_rename", &plain);
        plain.name = "RenamedPlain".into();
        plain.names = plain.names.renamed("Plain", "RenamedPlain");
        assert!(edge_names(&plain).iter().all(|n| n.contains("RenamedPlain:face:")));
        assert!(vertex_names(&plain).iter().all(|n| n.contains("RenamedPlain:face:")));
        verify_body("plain_after_rename", &plain);

        // Saved body rename rewrites face names and invalidates cached edge and vertex names.
        let saved_faces = Arc::new(Names::given(face_names(&plain)));
        plain.names = NameCell::saved(saved_faces, Some(1));
        verify_body("saved_before_rename", &plain);
        plain.name = "RenamedSaved".into();
        plain.names = plain.names.renamed("RenamedPlain", "RenamedSaved");
        assert!(edge_names(&plain).iter().all(|n| n.contains("RenamedSaved:face:")));
        assert!(vertex_names(&plain).iter().all(|n| n.contains("RenamedSaved:face:")));
        verify_body("saved_after_rename", &plain);

        // NameCell resets (`traced`, `new`, `default`, `known`) each clear edge/vertex caches cleanly.
        for (label, cell) in [
            ("reset_traced", NameCell::traced(None, None)),
            ("reset_new", NameCell::new(None)),
            ("reset_default", NameCell::default()),
            ("reset_known", NameCell::known(Arc::new((0..face_count(&plain)).map(|k| format!("F9:face:{k}")).collect()))),
        ] {
            plain.names = cell;
            verify_body(label, &plain);
        }
    }

    #[test]
    fn edge_and_vertex_name_caches_reuse_arc_and_invalidate_on_mutation() {
        let mut body = ModelBody::new("Part".into(), solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(5., 3., 2.)).unwrap(), 1);
        let e1 = edge_name_index(&body);
        let e2 = edge_name_index(&body);
        assert!(Arc::ptr_eq(&e1, &e2), "repeated edge_name_index must hit OnceLock cache");

        let v1 = vertex_name_index(&body);
        let v2 = vertex_name_index(&body);
        assert!(Arc::ptr_eq(&v1, &v2), "repeated vertex_name_index must hit OnceLock cache");

        let first_edge = e1.names[0].clone();
        let first_vertex = v1.names[0].clone();
        assert_eq!(locate_edge(&body, &first_edge, Vec3::ZERO).unwrap().edge, 0);
        assert_eq!(locate_vertex(&body, &first_vertex, Vec3::ZERO).unwrap().vertex, 0);
        assert!(Arc::ptr_eq(&edge_name_index(&body), &e1), "locate_edge must reuse cached EdgeNameIndex");
        assert!(Arc::ptr_eq(&vertex_name_index(&body), &v1), "locate_vertex must reuse cached VertexNameIndex");

        // Cloned snapshots share the same populated caches.
        let snapshot = body.clone();
        assert!(Arc::ptr_eq(&edge_name_index(&snapshot), &e1));
        assert!(Arc::ptr_eq(&vertex_name_index(&snapshot), &v1));

        // Renaming invalidates this body's caches without disturbing the snapshot.
        body.name = "Renamed".into();
        body.names = body.names.renamed("Part", "Renamed");
        let e3 = edge_name_index(&body);
        let v3 = vertex_name_index(&body);
        assert!(!Arc::ptr_eq(&e3, &e1), "rename must invalidate edge_names cache");
        assert!(!Arc::ptr_eq(&v3, &v1), "rename must invalidate vertex_names cache");
        assert!(locate_edge(&body, &first_edge, Vec3::ZERO).is_err());
        assert_eq!(locate_edge(&body, &e3.names[0], Vec3::ZERO).unwrap().edge, 0);
        assert!(Arc::ptr_eq(&edge_name_index(&snapshot), &e1), "snapshot edge cache must stay intact");
        assert!(Arc::ptr_eq(&vertex_name_index(&snapshot), &v1), "snapshot vertex cache must stay intact");
        assert_eq!(locate_edge(&snapshot, &first_edge, Vec3::ZERO).unwrap().edge, 0);

        // Replacing face names via NameCell::known invalidates both caches.
        body.names = NameCell::known(Arc::new((0..face_count(&body)).map(|k| format!("F7:face:{k}")).collect()));
        let e4 = edge_name_index(&body);
        let v4 = vertex_name_index(&body);
        assert!(!Arc::ptr_eq(&e4, &e3));
        assert!(!Arc::ptr_eq(&v4, &v3));
        assert!(e4.names.iter().all(|n| n.contains("F7:face:")));
        assert!(v4.names.iter().all(|n| n.contains("F7:face:")));

        // Mesh bodies cache an empty VertexNameIndex and reuse the same Arc.
        let mesh_body = ModelBody::new(
            "Mesh".into(),
            solidcraft_kernel::mesh_body(&[Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z], &[[0, 1, 2], [0, 1, 3], [1, 2, 3], [0, 2, 3]]).unwrap(),
            1,
        );
        let mv1 = vertex_name_index(&mesh_body);
        let mv2 = vertex_name_index(&mesh_body);
        assert!(mv1.names.is_empty());
        assert!(Arc::ptr_eq(&mv1, &mv2));
    }

    #[test]
    fn edge_and_vertex_name_caches_guard_in_place_body_replacement() {
        let mut body = ModelBody::new("Part".into(), solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(8., 4., 2.)).unwrap(), 1);
        let nf = face_count(&body);
        body.names = NameCell::known(Arc::new(vec!["shared".into(); nf]));
        let e1 = edge_name_index(&body);
        let v1 = vertex_name_index(&body);
        let snapshot = body.clone();

        // Colour-only changes preserve the shape identity, so both caches stay warm.
        body.body = body.body.clone().with_color(Some([0.2, 0.4, 0.6]));
        assert!(Arc::ptr_eq(&edge_name_index(&body), &e1));
        assert!(Arc::ptr_eq(&vertex_name_index(&body), &v1));

        // Replacing `ModelBody.body` in place with a rotated shape bypasses the stale cache
        // while keeping cloned snapshots intact.
        let rot_z: crate::Mat = [[0.0, -1.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        body.body = solidcraft_kernel::transform_matrix(&body.body, rot_z).unwrap();
        let e2 = edge_name_index(&body);
        let v2 = vertex_name_index(&body);
        assert!(!Arc::ptr_eq(&e2, &e1));
        assert!(!Arc::ptr_eq(&v2, &v1));
        assert_eq!(v2.names, naive_vertex_names(&body));
        assert_eq!(v2.incident.len(), body.body.try_record().unwrap().vertices.len());
        assert!(Arc::ptr_eq(&edge_name_index(&snapshot), &e1));
        assert!(Arc::ptr_eq(&vertex_name_index(&snapshot), &v1));

        // Replacing a B-rep body in place with a mesh body rebuilds an empty vertex index.
        let mesh = solidcraft_kernel::mesh_body(&[Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z], &[[0, 1, 2], [0, 1, 3], [1, 2, 3], [0, 2, 3]]).unwrap();
        body.body = mesh.clone();
        let v_mesh = vertex_name_index(&body);
        assert!(v_mesh.names.is_empty());
        assert!(v_mesh.incident.is_empty());
        assert!(Arc::ptr_eq(&vertex_name_index(&snapshot), &v1));

        // Replacing a mesh body in place with a B-rep body rebuilds full vertex names.
        let mut from_mesh = ModelBody::new("FromMesh".into(), mesh, 1);
        let mv1 = vertex_name_index(&from_mesh);
        assert!(mv1.names.is_empty());
        from_mesh.body = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(5., 3., 2.)).unwrap();
        let mv2 = vertex_name_index(&from_mesh);
        assert!(!Arc::ptr_eq(&mv2, &mv1));
        assert_eq!(mv2.names, naive_vertex_names(&from_mesh));
        assert_eq!(mv2.incident.len(), from_mesh.body.try_record().unwrap().vertices.len());
        assert_eq!(locate_vertex(&from_mesh, &mv2.names[0], Vec3::ZERO).unwrap().vertex, 0);
    }

    /// [`face_names_at`] as it was before #28832: each point asked of each body on its own.
    fn face_names_at_one_by_one(st: &ModelState, pts: &[Vec3]) -> Vec<String> {
        const ON: f64 = 1e-9;
        let name = |b: &ModelBody, f: usize| face_names(b).get(f).cloned().unwrap_or_default();
        let one = |p: &Vec3| {
            let mut best: Option<(f64, String)> = None;
            for b in st.bodies.iter().filter(|b| !b.body.is_mesh()) {
                record_face_calls(1);
                if let Some(f) = b.body.face_at_point(*p).ok().flatten() {
                    return name(b, f);
                }
                record_face_calls(1);
                let tol = (b.body.size() * 1e-3).max(1e-3);
                if let Some((d, f)) = b.body.face_and_dist_at(*p, tol)
                    && best.as_ref().is_none_or(|(bd, _)| d < *bd - ON)
                {
                    best = Some((d, name(b, f)));
                    if d <= ON {
                        break;
                    }
                }
            }
            best.map(|(_, n)| n).unwrap_or_default()
        };
        pts.iter().map(one).collect()
    }

    const HOLES: [(f64, f64); 9] = [(15., 15.), (15., 45.), (15., 75.), (45., 15.), (45., 45.), (45., 75.), (75., 15.), (75., 45.), (75., 75.)];

    /// A 90 x 90 x 10 plate with a through hole of radius 4 at each of [`HOLES`].
    fn holed_plate() -> solidcraft_kernel::Body {
        let mut plate = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(90., 90., 10.)).unwrap();
        for (x, y) in HOLES {
            let hole = solidcraft_kernel::cylinder(Vec3::new(x, y, -1.), Vec3::Z, 4., 12.).unwrap();
            plate = solidcraft_kernel::boolean(&plate, &hole, solidcraft_kernel::BoolOp::Cut).unwrap().unwrap();
        }
        plate
    }

    /// #28832: the walls picked in a body's holes are found in one kernel call, where each pick
    /// took one of its own, and named as before; picks just off the walls take a second call.
    #[test]
    fn face_names_at_asks_a_body_once_for_all_its_picks() {
        let st = ModelState::default().with_bodies(vec![ModelBody::new("Plate".into(), holed_plate(), 1)]);
        let walls: Vec<Vec3> = HOLES.iter().map(|&(x, y)| Vec3::new(x + 4., y, 5.)).collect();
        let near: Vec<Vec3> = HOLES.iter().map(|&(x, y)| Vec3::new(x + 3.995, y, 5.)).collect();
        for (pts, calls) in [(&walls, (9, 1)), (&near, (18, 2))] {
            take_face_calls();
            let old = face_names_at_one_by_one(&st, pts);
            let old_calls = take_face_calls();
            assert_eq!(face_names_at(&st, pts), old);
            assert_eq!((old_calls, take_face_calls()), calls);
            let named: std::collections::HashSet<&String> = old.iter().filter(|n| !n.is_empty()).collect();
            assert_eq!(named.len(), 9, "a wall each: {old:?}");
        }
    }

    /// #28832: over bodies that share a wall, overlap and skip a mesh, points on, near and off
    /// their faces, repeated, at corners and not finite are named as one at a time names them.
    #[test]
    fn face_names_at_names_many_points_as_one_at_a_time() {
        use cad_geom::det::DetMath;
        let side = solidcraft_kernel::box_solid(Vec3::new(90., 0., 0.), Vec3::new(120., 30., 10.)).unwrap();
        let pin = solidcraft_kernel::cylinder(Vec3::new(15., 15., -5.), Vec3::Z, 4., 20.).unwrap();
        let mesh = solidcraft_kernel::mesh_body(&[Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z], &[[0, 1, 2], [0, 1, 3], [1, 2, 3], [0, 2, 3]]).unwrap();
        let st = ModelState::default().with_bodies(vec![
            ModelBody::new("Plate".into(), holed_plate(), 1),
            ModelBody::new("Mesh".into(), mesh, 2),
            ModelBody::new("Side".into(), side, 3),
            ModelBody::new("Pin".into(), pin, 4),
        ]);
        let mut seed: u64 = 28832;
        let mut next = move || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        let mut pts = Vec::new();
        for k in 0..120 {
            // A point on a face (the plate's top, a hole's wall, the shared wall) or anywhere,
            // moved off it by about one of the tolerances in play.
            let on = match k % 4 {
                0 => Vec3::new(next() * 120., next() * 30., 10.),
                1 => {
                    let (x, y) = HOLES[(next() * 9.) as usize % 9];
                    let a = next() * std::f64::consts::TAU;
                    Vec3::new(x + 4. * a.det_cos(), y + 4. * a.det_sin(), next() * 10.)
                }
                2 => Vec3::new(90., next() * 30., next() * 10.),
                _ => Vec3::new(next() * 130. - 5., next() * 100. - 5., next() * 20. - 5.),
            };
            let step = [0., 1e-12, 1e-9, 1e-6, 1e-3, 0.05, 0.2, 1.][(next() * 8.) as usize % 8];
            pts.push(Vec3::new(on.x + (next() - 0.5) * step, on.y + (next() - 0.5) * step, on.z + (next() - 0.5) * step));
        }
        pts.extend([Vec3::ZERO, Vec3::new(90., 0., 10.), Vec3::new(45., 0., 10.), Vec3::new(90., 30., 0.), Vec3::new(19., 15., 10.)]);
        pts.extend_from_within(..10);
        let finite = face_names_at_one_by_one(&st, &pts);
        assert_eq!(face_names_at(&st, &pts), finite);
        // What `face_point_names` relies on to name its points in one call: each alone, the same.
        let alone: Vec<String> = pts.iter().flat_map(|p| face_names_at(&st, std::slice::from_ref(p))).collect();
        assert_eq!(alone, finite);
        assert!(finite.iter().filter(|n| !n.is_empty()).count() > pts.len() / 3, "too few points on a face: {finite:?}");
        // A point that is not finite fails the pass for the face holding each point (each is then
        // asked alone); the pass for the nearest face within reach answers it with none.
        pts.extend([Vec3::new(f64::NAN, 0., 5.), Vec3::new(f64::INFINITY, 1., 1.), Vec3::new(1e300, 0., 0.)]);
        assert_eq!(face_names_at(&st, &pts), face_names_at_one_by_one(&st, &pts));
    }
}
