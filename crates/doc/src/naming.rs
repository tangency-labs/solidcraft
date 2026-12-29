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
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use solidcraft_geom::{Aabb3, Mesh};
use solidcraft_values::{Vec2, Vec3};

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

/// Cached persistent edge names of a body, with an O(1) exact-name index.
#[derive(Debug)]
pub(crate) struct EdgeNameIndex {
    pub(crate) names: Vec<String>,
    pub(crate) by_name: HashMap<String, usize>,
    /// Whether any cached edge name uses the older colon-nested form (`:blend:` / `:inner:`).
    has_old_form: bool,
    /// The names the edges had in designs saved while the body's faces were named by their numbers
    /// (see [`numbered_too`]), in the same order; empty on any other body.
    pub(crate) by_numbers: Vec<String>,
}

impl EdgeNameIndex {
    fn from_names(names: Vec<String>) -> Self {
        let mut by_name = HashMap::with_capacity(names.len());
        let mut has_old_form = false;
        for (i, n) in names.iter().enumerate() {
            has_old_form |= crate::persistent_name::in_old_form(n);
            by_name.entry(n.clone()).or_insert(i);
        }
        Self { names, by_name, has_old_form, by_numbers: Vec::new() }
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
        self.names.iter().position(|n| crate::persistent_name::same_edge(n, name))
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

/// The lazily computed names of a body, shared by its clones.
#[derive(Clone, Debug, Default)]
pub struct NameCell {
    pub origin: Option<Arc<NamingOrigin>>,
    /// Direct construction verified at stamp time or from identical cached body/name cells during
    /// adoption. Used only by manual Project compatibility, independently of general naming history.
    pub(crate) cached_construction: Option<u64>,
    /// What the body's faces came from, when the feature that made it reports it.
    lineage: Option<Arc<Lineage>>,
    names: Arc<OnceLock<Arc<Names>>>,
    /// Cached edge names paired with the body shape they were computed from (guards in-place `ModelBody.body` replacement).
    edge_names: Arc<OnceLock<(solidcraft_kernel::Body, Arc<EdgeNameIndex>)>>,
    /// Cached vertex names paired with the body shape they were computed from (guards in-place `ModelBody.body` replacement).
    vertex_names: Arc<OnceLock<(solidcraft_kernel::Body, Arc<VertexNameIndex>)>>,
    /// The body this one is a moved copy of (its names are that body's).
    copy_of: Option<Arc<ModelBody>>,
    /// The motion from that body, where it is known.
    copy_moved: Option<crate::Mat>,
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
            names: Arc::new(OnceLock::new()),
            edge_names: Arc::new(OnceLock::new()),
            vertex_names: Arc::new(OnceLock::new()),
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
        self.copy_moved = Some(*m);
        self
    }
    /// These names of a copy, moved from its source as the copy named by `before` was.
    pub(crate) fn moved_as(mut self, before: &NameCell) -> Self {
        self.copy_moved = before.copy_moved;
        self
    }
    /// The body this one is a moved copy of, with the motion from it.
    pub(crate) fn moved_source(&self) -> Option<(&ModelBody, &crate::Mat)> {
        Some((self.copy_of.as_deref()?, self.copy_moved.as_ref()?))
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
        Arc::as_ptr(&self.names) as usize
    }
    /// Weak reference to the lazy names cell, for O(1) cache identity checks without computing
    /// or retaining names.
    pub(crate) fn names_cell(&self) -> std::sync::Weak<OnceLock<Arc<Names>>> {
        Arc::downgrade(&self.names)
    }
    /// The same origin, lineage and depth with nothing worked out yet: for a body given a new
    /// name, whose faces' names may be made from it. Names with nothing to work them out from
    /// again (a saved model's) are kept, only those made from the old name following it (#21192).
    pub(crate) fn renamed(&self, old: &str, new: &str) -> Self {
        if self.origin.is_none()
            && self.copy_of.is_none()
            && self.saved
            && let Some(names) = self.names.get()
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
        cell.copy_moved = self.copy_moved;
        cell.saved_depth = self.saved_depth;
        cell.chain = self.chain;
        cell
    }
    pub(crate) fn shared(names: Arc<Names>) -> Self {
        let cell = OnceLock::new();
        let _ = cell.set(names);
        NameCell {
            origin: None,
            cached_construction: None,
            lineage: None,
            names: Arc::new(cell),
            edge_names: Arc::new(OnceLock::new()),
            vertex_names: Arc::new(OnceLock::new()),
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
        self.names.get().cloned()
    }
    /// Already-computed edge names for `body`, without meshing.
    pub(crate) fn cached_edge_names(&self, body: &solidcraft_kernel::Body) -> Option<Arc<EdgeNameIndex>> {
        self.edge_names.get().filter(|(cached, _)| cached.same_shape(body)).map(|(_, index)| index.clone())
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
}
impl Drop for NameCell {
    fn drop(&mut self) {
        if self.origin.is_none() && self.copy_of.is_none() {
            return;
        }
        let mut pending = Vec::new();
        self.detach_ancestors(&mut pending);
        while let Some(ancestor) = pending.pop() {
            match ancestor {
                NamingAncestor::State(state) => {
                    if let Some(mut state) = Arc::into_inner(state) {
                        for body in &mut state.bodies {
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

pub use crate::history_names::names_split_piece;
pub use crate::name_lookup::{
    EdgeHit, FaceHit, LEGACY_MARK, Marked, VertexHit, edge_called, face_called, face_has_look, face_has_name, faces_with_looks, faces_with_stem,
    is_split_piece_match, legacy_name, locate_edge, locate_face, locate_face_on_body, locate_one, locate_vertex, merged_surface_face, plain_name,
    successor_edge,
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
            Operand::Made(_) | Operand::CopiedTool { .. } | Operand::Rebuilt { .. } | Operand::Grown { body: None, .. } => 0,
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

/// How deep the bodies a feature makes on `before` are in the chain of features that named them.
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

/// Triangle centroids spread over each face: face → points.
fn samples(m: &Mesh, nf: usize) -> Vec<Vec<Vec3>> {
    samples_up_to(m, nf, SAMPLES)
}

/// [`samples`] with up to `most` points per face.
fn samples_up_to(m: &Mesh, nf: usize, most: usize) -> Vec<Vec<Vec3>> {
    let mut per: Vec<Vec<Vec3>> = vec![Vec::new(); nf];
    for (t, f) in m.triangles.iter().zip(&m.tri_face) {
        if let (Some(v), Some([a, b, c])) = (per.get_mut(*f as usize), m.tri(t)) {
            v.push((a + b + c) * (1.0 / 3.0));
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
        let mut best: Option<(f64, usize)> = None;
        for (i, (bounds, tris)) in self.faces.iter().enumerate() {
            if !bounds.inflated(tol).contains(p) {
                continue;
            }
            let d = tris.iter().map(|[a, b, c]| closest(p, *a, *b, *c).dist(p)).fold(f64::MAX, f64::min);
            if d <= tol && best.is_none_or(|(bd, _)| d < bd) {
                best = Some((d, i));
            }
        }
        best
    }

    /// The face a point lies on (within `tol`).
    fn face_at(&self, p: Vec3, tol: f64) -> Option<usize> {
        self.face_and_dist_at(p, tol).map(|(_, i)| i)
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
        if let Some(known) = at.names.names.get() {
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
    /// The edge, by mesh edge index (the body's edge order).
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
    for (edge, faces) in b.mesh().edge_faces.iter().enumerate() {
        let [f, g] = faces.as_slice() else { continue };
        let (f, g) = (*f as usize, *g as usize);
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
    let bodies: Vec<_> = bodies.filter(|b| b.names.names.get().is_none()).collect();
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

/// Materializes `b`'s exact face names without meshing, caching them into `b.names.names`.
fn resolve_names_no_mesh(b: &ModelBody, limit: usize) -> Option<Arc<Names>> {
    if let Some(known) = b.names.names.get() {
        return Some(known.clone());
    }
    if limit == 0 {
        return None;
    }
    if let Some(source) = b.names.copy_of.as_ref() {
        let known = resolve_names_no_mesh(source, limit - 1)?;
        let _ = b.names.names.set(known.clone());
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
        let _ = b.names.names.set(names.clone());
        return Some(names);
    }
    let lineage = b.names.lineage.as_ref()?;
    let derived = Arc::new(crate::history_names::derive_exact_no_mesh(b, o, lineage)?);
    let _ = b.names.names.set(derived.clone());
    Some(derived)
}

/// Whether a feature of this kind makes a new body on its own, so that the body, until a later
/// feature changes it, carries only that feature's faces: a box, an extrusion or a solid loft
/// (#25084). [`NameCell::cached_construction`] keeps it for a body the cache detaches.
pub(crate) fn makes_body_alone(kind: &FeatureKind) -> bool {
    matches!(
        kind,
        FeatureKind::Box { operation: crate::Operation::NewBody, .. }
            | FeatureKind::Extrude { operation: crate::Operation::NewBody, .. }
            | FeatureKind::Loft { operation: crate::Operation::NewBody, .. }
    )
}

/// Returns a detached `NameCell` for storing `b` inside `EvalCache` without pinning
/// `NamingOrigin::before` or `copy_of` chains, when `b`'s exact names can be materialized
/// without meshing and no downstream compatibility path needs its live `origin`.
pub(crate) fn try_detach_for_cache(b: &ModelBody) -> Option<NameCell> {
    if !b.names.retains_ancestors() || b.frame_member_line.is_some() {
        return None;
    }
    if let Some(o) = b.names.origin.as_ref()
        && matches!(o.feature.kind, FeatureKind::FrameMember { .. } | FeatureKind::Align { .. } | FeatureKind::Move { copy: false, .. })
    {
        return None;
    }
    resolve_names_no_mesh(b, 16)?;
    let cached_construction = b.names.cached_construction.or_else(|| {
        let o = b.names.origin.as_ref()?;
        (o.feature.id == b.feature && makes_body_alone(&o.feature.kind) && o.before.body(&b.name).is_none()).then_some(o.feature.id)
    });
    Some(NameCell {
        origin: None,
        cached_construction,
        lineage: None,
        names: b.names.names.clone(),
        edge_names: b.names.edge_names.clone(),
        vertex_names: b.names.vertex_names.clone(),
        copy_of: None,
        copy_moved: None,
        saved_depth: b.names.depth(),
        chain: b.names.chain,
        saved: true,
        lines_under: crate::merged_side_names::all_lines_under(b),
    })
}

/// A body's names, with what finding them again needs: from the history of the feature that
/// made it where it reports one, else from geometry (unverified).
pub(crate) fn names(b: &ModelBody) -> Arc<Names> {
    if let Some(known) = b.names.names.get() {
        return known.clone();
    }
    warm_chain(
        b,
        |x| x.names.names.get().is_some(),
        |x| {
            let _ = names(x);
        },
    );
    // A moved copy has its source's names (the source's cell keeps them for both).
    if let Some(source) = &b.names.copy_of {
        return b.names.names.get_or_init(|| names(source)).clone();
    }
    b.names
        .names
        .get_or_init(|| {
            // Exact history needs no mesh; geometry does (its face count is the mesh's).
            let names = match b.names.origin.as_ref() {
                Some(o) if o.depth < MAX_DEPTH => b.names.lineage.as_ref().and_then(|l| crate::history_names::derive(b, o, l)).unwrap_or_else(|| {
                    let order = |tied: Vec<usize>| piece_order(b, tied);
                    Names::unverified(geometric_names(b, o, face_count(b)), &mesh_adjacency(b), crate::history_names::by_place(&o.feature, &order))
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
    geometric_names_from(b, o, nf, &face_names)
}

/// [`geometric_names`] with the input bodies' faces named as `named` says.
pub(crate) fn geometric_names_from(b: &ModelBody, o: &NamingOrigin, nf: usize, named: &dyn Fn(&ModelBody) -> Arc<Vec<String>>) -> Vec<String> {
    // A rigid Move changes coordinates, not topology or face ownership. Geometric
    // overlap with the unmoved input cannot recover the names at the new position.
    if matches!(o.feature.kind, FeatureKind::Move { .. })
        && let Some(input) = o.before.body(&b.name)
    {
        return named(input).as_ref().clone();
    }
    let m = b.mesh();
    let size = b.body.size().max(1e-6);
    let tol = (size * 1e-4).max(1e-6);
    let pts = samples(&m, nf);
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
    let inputs: Vec<(&ModelBody, FaceIndex, Arc<Vec<String>>)> = o
        .before
        .bodies
        .iter()
        .filter(|x| !independent_solid && !x.body.is_mesh() && overlaps(x))
        .take(64)
        .map(|x| {
            let n = face_count(x);
            (x, FaceIndex::new(&x.mesh(), n), named(x))
        })
        .collect();
    let fid = o.feature.id;
    let ns = normals(&m, nf);
    let mut names: Vec<Option<String>> = pts.iter().map(|ps| vote(ps, &inputs, tol, None)).collect();
    // A pattern or mirror copy: its faces lie on its source's faces moved by one instance.
    let found = names.iter().filter(|n| n.is_some()).count();
    if !o.mats.is_empty() && found * 2 < nf.max(1) {
        let all: Vec<(&ModelBody, FaceIndex, Arc<Vec<String>>)> =
            o.before.bodies.iter().filter(|x| !x.body.is_mesh()).take(64).map(|x| (x, FaceIndex::new(&x.mesh(), face_count(x)), named(x))).collect();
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
    // A feature that built a tool and reported no history. Two meshes of one curved face are only
    // as close as their chord tolerances, which follow the body's size: a tool that makes the body
    // bigger divides its round walls differently, and those walls miss their own faces at `tol`.
    // Named by role they would become faces of this feature, nowhere near what it built.
    if matches!(o.feature.kind, FeatureKind::Extrude { .. } | FeatureKind::Revolve { .. } | FeatureKind::Sweep { .. } | FeatureKind::Loft { .. }) {
        let chord = b.display_tol() + inputs.iter().map(|(x, _, _)| x.display_tol()).fold(0.0, f64::max);
        for (fi, name) in names.iter_mut().enumerate().filter(|(_, name)| name.is_none()) {
            let curved = ns.get(fi).is_some_and(|n| n.windows(2).any(|w| w[0].cross(w[1]).len() > 1e-6));
            if curved && let Some(ps) = pts.get(fi) {
                *name = vote(ps, &inputs, chord, None);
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
    let mut names: Vec<String> = names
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
    if matches!(o.feature.kind, FeatureKind::SurfaceBlend { .. }) {
        name_blend_strips(&mut names, fid);
    }
    names
}

/// The faces Blend Surface `fid` made, named by their place in the blend and how many it has
/// (`F3:strip:2of4`), where it made several: one for each side of the outlines it runs between (decision
/// 227). Builds before made one face of any blend and named it by its number (`F3:face:0`), which may not
/// come to mean one of the sides: no face has that name now, so the saved point decides (see
/// [`crate::name_lookup::blend_strip_at`]), and so it does once the number of sides changes.
fn name_blend_strips(names: &mut [String], fid: u64) {
    let own: Vec<usize> = names.iter().enumerate().filter(|(fi, name)| **name == format!("F{fid}:face:{fi}")).map(|(fi, _)| fi).collect();
    if own.len() < 2 {
        return;
    }
    for (k, fi) in own.iter().enumerate() {
        if let Some(name) = names.get_mut(*fi) {
            *name = format!("F{fid}{BLEND_STRIP}{}of{}", k + 1, own.len());
        }
    }
}

/// What stands between a Blend Surface and the place of one of its several faces in a name.
pub(crate) const BLEND_STRIP: &str = ":strip:";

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
    let mut votes: Vec<(String, usize)> = Vec::new();
    for p in ps {
        let p = match map {
            Some(m) => crate::apply_point(m, *p),
            None => *p,
        };
        for (_, idx, nm) in inputs {
            if let Some(f) = idx.face_at(p, tol)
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
    number_groups(names, mark, skip_empty, |same| along_spread(same.iter().map(|&j| (j, centre(j))).collect()));
}

/// Items sharing a name (`skip_empty`: not the empty one) numbered `{mark}1`, `{mark}2`, … in the
/// order `order` puts each group's indices in.
fn number_groups(names: &mut [String], mark: char, skip_empty: bool, order: impl Fn(&[usize]) -> Vec<usize>) {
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
        for (k, j) in order(&same).into_iter().enumerate() {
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
    let bucket = spread_key_of(cs.iter().map(|(_, c)| *c).collect::<Aabb3>().size());
    let mut order = cs;
    order.sort_by_key(|a| bucket(a.1));
    order.into_iter().map(|(j, _)| j).collect()
}

/// [`along_spread`] by two points each (index, first, then): along the spread of the first
/// points, and among items whose first points fall together, along the spread of their second
/// points. Same-named edges are numbered so (decision 27): by the midpoint of their end vertices,
/// then by their curve's point at the middle of its parameter, for a closed edge or edges sharing
/// both ends.
pub(crate) fn along_spread_then(cs: Vec<(usize, Vec3, Vec3)>) -> Vec<usize> {
    along_axis_then(cs, None)
}

/// [`along_spread_then`], along `axis` first where one is given.
fn along_axis_then(cs: Vec<(usize, Vec3, Vec3)>, axis: Option<Axis>) -> Vec<usize> {
    let first = exact_key_along(cs.iter().map(|c| c.1).collect(), axis);
    let then = exact_key_along(cs.iter().map(|c| c.2).collect(), axis);
    let mut order = cs;
    order.sort_by_key(|c| (first(c.1), then(c.2)));
    order.into_iter().map(|(j, ..)| j).collect()
}

/// The sort key exact points are numbered along (decisions 27 and 28), for a spread `points`:
/// along its longest side, then the next two in turn, each rounded onto a grid of a millionth of
/// that side, measured from the spread's low corner. The grid is coarser than the points' own
/// error (an area centroid is good to about 1e-8 of the face), so points that differ only by
/// that fall together and go to the next key rather than to rounding noise. The longest side is
/// chosen by the sides rounded onto the grid, x before y before z where they tie, so a square
/// spread is read the same way on every run.
fn exact_spread_key(points: Vec<Vec3>) -> impl Fn(Vec3) -> (i64, i64, i64) {
    exact_key_along(points, None)
}

/// [`exact_spread_key`], sorted along `axis` first where one is given rather than the longest side.
fn exact_key_along(points: Vec<Vec3>, axis: Option<Axis>) -> impl Fn(Vec3) -> (i64, i64, i64) {
    let spread: Aabb3 = points.into_iter().collect();
    let (low, ext) = if spread.min.is_finite() && spread.max.is_finite() { (spread.min, spread.size()) } else { (Vec3::ZERO, Vec3::ZERO) };
    let side = ext.x.max(ext.y).max(ext.z);
    let grid = if side > 0.0 { side * 1e-6 } else { 1.0 };
    let (rx, ry, rz) = ((ext.x / grid).round(), (ext.y / grid).round(), (ext.z / grid).round());
    let axis = axis.unwrap_or(if rx >= ry && rx >= rz {
        Axis::X
    } else if ry >= rz {
        Axis::Y
    } else {
        Axis::Z
    });
    move |c: Vec3| {
        let d = c - low;
        let k = match axis {
            Axis::X => (d.x, d.y, d.z),
            Axis::Y => (d.y, d.z, d.x),
            Axis::Z => (d.z, d.x, d.y),
        };
        ((k.0 / grid).round() as i64, (k.1 / grid).round() as i64, (k.2 / grid).round() as i64)
    }
}

/// The axis pieces are sorted along first (see [`exact_spread_key`]).
#[derive(Clone, Copy)]
enum Axis {
    X,
    Y,
    Z,
}

/// Tied face pieces `tied` of body `b` in the order they are numbered (decision 28): along the
/// spread of their exact area centroids ([`solidcraft_kernel::Body::face_centroid`]), or of their
/// tight boxes' centres for the whole group when scx_mass refuses any of them; then, among those
/// that fall together on the grid ([`exact_spread_key`]), by the mean of their vertices, their
/// surface point at the middle of their parameter box, and their loop and edge counts. No mesh.
/// Pieces still alike keep the order they came in (the caller leaves them unverified).
pub(crate) fn exact_face_order(b: &solidcraft_kernel::Body, tied: Vec<usize>) -> Vec<usize> {
    if tied.len() < 2 {
        return tied;
    }
    let centroids: Option<Vec<Vec3>> = tied.iter().map(|&f| b.face_centroid(f).ok().flatten().map(|(_, c)| c)).collect();
    let centres: Vec<Option<Vec3>> = match centroids {
        Some(cs) => cs.into_iter().map(Some).collect(),
        None => tied.iter().map(|&f| b.face_tight_centre(f).ok().flatten()).collect(),
    };
    let ties: Vec<Option<solidcraft_kernel::FaceOrderTies>> = tied.iter().map(|&f| b.face_order_ties(f)).collect();
    let first = exact_spread_key(centres.iter().flatten().copied().collect());
    let mean = exact_spread_key(ties.iter().flatten().filter_map(|t| t.vertex_mean).collect());
    let middle = exact_spread_key(ties.iter().flatten().filter_map(|t| t.uv_middle).collect());
    let mut keyed: Vec<_> = tied
        .iter()
        .zip(centres.iter().zip(&ties))
        .map(|(&f, (c, t))| {
            let key =
                (c.map(&first), t.and_then(|t| t.vertex_mean).map(&mean), t.and_then(|t| t.uv_middle).map(&middle), t.map(|t| (t.loops, t.edges)));
            (key, f)
        })
        .collect();
    keyed.sort_by_key(|a| a.0);
    keyed.into_iter().map(|(_, f)| f).collect()
}

/// How tied face pieces of `b` are numbered: by [`exact_face_order`], or for a mesh body (which
/// has no exact faces) along the spread of its mesh's face centres.
pub(crate) fn piece_order(b: &ModelBody, tied: Vec<usize>) -> Vec<usize> {
    if !b.body.is_mesh() {
        return exact_face_order(&b.body, tied);
    }
    let at = face_centres(b).unwrap_or_default();
    if at.len() != face_count(b) {
        return tied;
    }
    along_spread(tied.into_iter().filter_map(|i| Some((i, *at.get(i)?))).collect())
}

/// What tells body `b`'s names apart from another body's without working them out: its clones
/// share one cell of names (an unchanged body in each later state), so they share this.
pub(crate) fn names_identity(b: &ModelBody) -> usize {
    Arc::as_ptr(&b.names.names) as usize
}

/// How a build numbered the edges and face pieces that share a name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum Numbering {
    /// Before decisions 27 and 28: by the display mesh and sampled polylines, no pole counted.
    #[default]
    Sampled,
    /// As [`Numbering::Sampled`], a pole counted as an edge: builds on scx before those decisions.
    SampledWithPoles,
    /// By exact points, a pole counted as an edge: builds on scx before decision 57 left it out.
    ExactWithPoles,
    /// Today's.
    Today,
}

impl Numbering {
    fn counts_poles(self) -> bool {
        matches!(self, Numbering::SampledWithPoles | Numbering::ExactWithPoles)
    }
}

/// The names a build before decisions 27 and 28 gave bodies, worked out over a whole history
/// for an older design as it opens: tied face pieces numbered by the display mesh's face centres
/// ([`former_piece_order`]), same-named edges by the means of their sampled polylines (only the
/// edges in groups that share a name are sampled), and every body's pieces named after its
/// operands' former names, so a piece of a renumbered piece is named as it was then too. Each
/// body's names are kept by its cell of names ([`names_identity`]), worked out once however many
/// states hold it. It meshes and samples: only the upgrade asks it.
///
/// Given [`Numbering::Exact`], the names of a build after those decisions that still counted a
/// pole as an edge (decision 57): today's order, with the poles in it. A body no pole reaches,
/// itself or through its operands, has today's names, and nothing is worked out for it.
#[derive(Default)]
pub(crate) struct Former {
    numbering: Numbering,
    clean: std::cell::RefCell<HashMap<usize, bool>>,
    faces: std::cell::RefCell<HashMap<usize, Arc<Names>>>,
    edges: std::cell::RefCell<HashMap<usize, Arc<Vec<String>>>>,
}

impl Former {
    pub(crate) fn of(numbering: Numbering) -> Former {
        Former { numbering, ..Former::default() }
    }

    /// The order the tied face pieces `tied` of `b` were numbered in.
    pub(crate) fn order(&self, b: &ModelBody, tied: Vec<usize>) -> Vec<usize> {
        match self.numbering {
            Numbering::Sampled | Numbering::SampledWithPoles => former_piece_order(b, tied),
            Numbering::ExactWithPoles | Numbering::Today => piece_order(b, tied),
        }
    }

    /// Whether body `b` has today's names: exact numbers, and no pole on it or on any body it was
    /// made from.
    fn as_today(&self, b: &ModelBody) -> bool {
        match self.numbering {
            Numbering::Sampled | Numbering::SampledWithPoles => return false,
            Numbering::Today => return true,
            Numbering::ExactWithPoles => {}
        }
        let key = names_identity(b);
        if let Some(&known) = self.clean.borrow().get(&key) {
            return known;
        }
        let source = b.names.copy_of.as_deref().unwrap_or(b);
        let clean = source.body.poles().is_empty()
            && match (source.names.origin.as_ref(), source.names.lineage.as_ref()) {
                (Some(o), Some(l)) if o.depth < MAX_DEPTH => self.made_as_today(o, l),
                _ => true,
            };
        self.clean.borrow_mut().insert(key, clean);
        clean
    }

    /// [`Former::as_today`] of every body `lineage` names its faces after.
    fn made_as_today(&self, o: &NamingOrigin, lineage: &crate::lineage::Lineage) -> bool {
        use crate::lineage::Operand;
        lineage.operands.iter().all(|operand| match operand.as_ref() {
            Operand::Body(name) | Operand::Copy { body: name, .. } | Operand::Inner(name) | Operand::Grown { body: Some(name), .. } => {
                o.before.body(name).is_none_or(|b| self.as_today(b))
            }
            Operand::Historical(body) => self.as_today(body),
            Operand::Stage(stage) => stage.body.body.poles().is_empty() && self.made_as_today(o, &stage.lineage),
            Operand::Made(_) | Operand::CopiedTool { .. } | Operand::Rebuilt { .. } | Operand::Grown { body: None, .. } => true,
        })
    }

    /// Work out what naming the bodies made from `b` asks of it.
    pub(crate) fn learn(&self, b: &ModelBody) {
        if !self.as_today(b) {
            self.faces(b);
        }
    }

    /// Body `b`'s former face names.
    pub(crate) fn faces(&self, b: &ModelBody) -> Arc<Names> {
        if self.as_today(b) {
            return names(b);
        }
        let key = names_identity(b);
        if let Some(n) = self.faces.borrow().get(&key) {
            return n.clone();
        }
        let source = b.names.copy_of.as_deref().unwrap_or(b);
        let geometric = |o: &NamingOrigin| {
            let order = |tied: Vec<usize>| self.order(source, tied);
            Names::unverified(
                geometric_names(source, o, face_count(source)),
                &mesh_adjacency(source),
                crate::history_names::by_place(&o.feature, &order),
            )
        };
        let got = if b.body.is_mesh() {
            names(b)
        } else {
            match (source.names.origin.as_ref(), source.names.lineage.as_ref()) {
                (Some(o), Some(l)) if o.depth < MAX_DEPTH => {
                    Arc::new(crate::history_names::derive_by(source, o, l, Some(self)).unwrap_or_else(|| geometric(o)))
                }
                (Some(o), None) if o.depth < MAX_DEPTH => Arc::new(geometric(o)),
                _ => names(b),
            }
        };
        self.faces.borrow_mut().insert(key, got.clone());
        got
    }

    /// Body `b`'s former edge names.
    pub(crate) fn edges(&self, b: &ModelBody) -> Arc<Vec<String>> {
        let key = names_identity(b);
        if let Some(n) = self.edges.borrow().get(&key) {
            return n.clone();
        }
        let got = Arc::new(if self.as_today(b) { edge_names(b) } else { self.edges_from(b, &self.faces(b).faces) });
        self.edges.borrow_mut().insert(key, got.clone());
        got
    }

    /// The former names of body `b`'s edges from its faces' former names `faces`.
    pub(crate) fn edges_from(&self, b: &ModelBody, faces: &[String]) -> Vec<String> {
        self.edges_and_poles(b, faces).0
    }

    /// The names the poles of `b` had as edges, each with its point.
    pub(crate) fn pole_names(&self, b: &ModelBody) -> Vec<(String, Vec3)> {
        if self.numbering.counts_poles() { self.edges_and_poles(b, &self.faces(b).faces).1 } else { Vec::new() }
    }

    /// The former names of body `b`'s edges, and of its poles where they counted as edges.
    fn edges_and_poles(&self, b: &ModelBody, faces: &[String]) -> (Vec<String>, Vec<(String, Vec3)>) {
        if b.body.is_mesh() {
            return (edge_names(b), Vec::new());
        }
        let poles = if self.numbering.counts_poles() { b.body.poles() } else { Vec::new() };
        // Every edge the B-rep has, in its order: its index (none for a pole's point), its name
        // before any number.
        let lists = b.body.edge_face_lists();
        let mut of: Vec<std::result::Result<usize, Vec3>> = Vec::with_capacity(lists.len() + poles.len());
        let mut out: Vec<String> = Vec::with_capacity(lists.len() + poles.len());
        let mut waiting = poles.iter().peekable();
        for i in 0..=lists.len() {
            while let Some((_, fs, p)) = waiting.next_if(|p| p.0 <= i) {
                of.push(Err(*p));
                out.push(faces_name(faces, fs));
            }
            if let Some(fs) = lists.get(i) {
                of.push(Ok(i));
                out.push(faces_name(faces, fs));
            }
        }
        if matches!(self.numbering, Numbering::Sampled | Numbering::SampledWithPoles) {
            let mut count: HashMap<&str, usize> = HashMap::new();
            for n in &out {
                *count.entry(n.as_str()).or_default() += 1;
            }
            let shared = |slot: usize| out.get(slot).is_some_and(|n| count.get(n.as_str()).is_some_and(|&c| c > 1));
            let grouped: Vec<(usize, usize)> =
                of.iter().enumerate().filter(|(slot, _)| shared(*slot)).filter_map(|(slot, e)| Some((slot, *e.as_ref().ok()?))).collect();
            let mut pts: Vec<Vec<Vec3>> = of.iter().map(|e| e.err().map_or_else(Vec::new, |p| vec![p])).collect();
            let edges: Vec<usize> = grouped.iter().map(|(_, e)| *e).collect();
            for ((slot, _), line) in grouped.iter().zip(b.body.edge_polylines_of(&edges)) {
                if let Some(at) = pts.get_mut(*slot) {
                    *at = line;
                }
            }
            number_pieces(&mut out, &pts, '~');
        } else {
            let at = b.body.edge_order_points();
            let point = |slot: usize| match of.get(slot) {
                Some(Err(p)) => (*p, *p),
                Some(Ok(e)) => at.get(*e).copied().flatten().unwrap_or((Vec3::ZERO, Vec3::ZERO)),
                None => (Vec3::ZERO, Vec3::ZERO),
            };
            number_groups(&mut out, '~', false, |same| {
                along_spread_then(
                    same.iter()
                        .map(|&j| {
                            let (first, second) = point(j);
                            (j, first, second)
                        })
                        .collect(),
                )
            });
        }
        let (mut edges, mut poles) = (Vec::with_capacity(lists.len()), Vec::new());
        for (name, of) in out.into_iter().zip(of) {
            match of {
                Ok(_) => edges.push(name),
                Err(point) => poles.push((name, point)),
            }
        }
        (edges, poles)
    }
}

/// How tied face pieces of `b` were numbered before decision 28: along the spread of the
/// centroids of its display mesh's faces ([`face_centres`]). Only for working out the names a
/// design saved then holds.
pub(crate) fn former_piece_order(b: &ModelBody, tied: Vec<usize>) -> Vec<usize> {
    let at = face_centres(b).unwrap_or_default();
    if at.len() != face_count(b) {
        return tied;
    }
    along_spread(tied.into_iter().filter_map(|i| Some((i, *at.get(i)?))).collect())
}

/// The sort key [`along_spread`] orders points by, for a spread of points of size `ext`: along
/// its longest axis, then the next, each rounded onto a grid of a billionth of the spread's
/// largest side (at least 1 mm).
fn spread_key_of(ext: Vec3) -> impl Fn(Vec3) -> (i64, i64, i64) {
    let key = move |c: Vec3| {
        if ext.x >= ext.y && ext.x >= ext.z {
            (c.x, c.y, c.z)
        } else if ext.y >= ext.z {
            (c.y, c.z, c.x)
        } else {
            (c.z, c.x, c.y)
        }
    };
    // Pieces lying almost level along the sort axis differ only in the last bits of their centre:
    // the centre is the mean of a tessellated boundary, and that depends on where the loop's
    // polyline starts, which can differ between processes. Comparing the keys with a tolerance
    // makes those pieces equal, so the stable sort keeps the order they arrived in and a name
    // keeps its number across runs (solidcraft#569).
    let tol = ext.x.max(ext.y).max(ext.z).max(1.0) * 1e-9;
    move |c: Vec3| {
        let k = key(c);
        // Rounding onto the grid, rather than comparing with a tolerance, is what keeps this a
        // total order: `a` and `b` in one bucket and `b` and `c` in the next must not leave `a`
        // and `c` in different ones, or the sort has no order to work with. Since Rust 1.81
        // `sort_by` may panic on a comparator that is not one. Two pieces can still flip when
        // they straddle a bucket edge; that is the price of a key that ignores their low bits.
        ((k.0 / tol).round() as i64, (k.1 / tol).round() as i64, (k.2 / tol).round() as i64)
    }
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
    // The points the edges are numbered by (decision 27).
    let at = b.body.edge_order_points();
    let pieces: Vec<(usize, Vec3, Vec3)> = names
        .names
        .iter()
        .enumerate()
        .filter(|(_, n)| n.rsplit_once('~').is_some_and(|(s, _)| s == stem))
        .filter_map(|(i, _)| at.get(i).copied().flatten().map(|(first, then)| (i, first, then)))
        .collect();
    for axis in [Axis::X, Axis::Y, Axis::Z] {
        if let Some(&i) = along_axis_then(pieces.clone(), Some(axis)).get(k)
            && !out.contains(&i)
        {
            out.push(i);
        }
    }
    out
}

/// Each face's centre: its area centroid from the kernel, exact (behaviour decision 28; main
/// orders the pieces of a face by the centres of their meshes instead, #34710). A face the kernel
/// cannot measure is its error, never a centre at the origin.
pub(crate) fn face_centres(b: &ModelBody) -> solidcraft_kernel::Result<Vec<Vec3>> {
    if b.body.is_mesh() {
        return Ok(b.body.faces(0.01)?.into_iter().map(|f| f.centroid).collect());
    }
    (0..b.body.face_count()).map(|f| Ok(b.body.face_centroid(f)?.map_or(Vec3::ZERO, |(_, centre)| centre))).collect()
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

/// Cached names and exact-lookup index of a body's edges (by mesh edge index).
pub(crate) fn edge_name_index(b: &ModelBody) -> Arc<EdgeNameIndex> {
    let build = || {
        let faces = face_names(b);
        let mut index = EdgeNameIndex::from_names(edge_names_from(b, &faces));
        if let Some(numbers) = answering_numbers(b) {
            index.by_numbers = edge_names_from(b, &numbers);
        }
        Arc::new(index)
    };
    let (body, index) = b.names.edge_names.get_or_init(|| (b.body.clone(), build()));
    if body.same_shape(&b.body) { index.clone() } else { build() }
}

/// Names of a body's edges (by mesh edge index): `<face A>|<face B>`, numbered when repeated.
pub fn edge_names(b: &ModelBody) -> Vec<String> {
    edge_name_index(b).names.clone()
}

/// An edge's name before any number: the names of its faces `fs` (by index into `faces`), sorted
/// and joined by `|`.
fn faces_name(faces: &[String], fs: &[u32]) -> String {
    let mut n: Vec<&str> = fs.iter().filter_map(|f| faces.get(*f as usize).map(String::as_str)).collect();
    n.sort();
    n.join("|")
}

/// Names of a body's edges from its faces' names `faces`.
pub(crate) fn edge_names_from(b: &ModelBody, faces: &[String]) -> Vec<String> {
    let name = |fs: &[u32]| faces_name(faces, fs);
    if b.body.is_mesh() {
        // An imported mesh body has no exact edges: its display mesh's edges keep the names its
        // saved references use.
        let m = b.mesh();
        let mut names: Vec<String> = m.edge_faces.iter().map(|fs| name(fs)).collect();
        number_pieces(&mut names, &m.edges, '~');
        return names;
    }
    let mut names: Vec<String> = b.body.edge_face_lists().iter().map(|fs| name(fs)).collect();
    // Edges sharing a name are numbered by exact points of each, nothing sampled (decision 27).
    let at = b.body.edge_order_points();
    let point = |j: usize| at.get(j).copied().flatten().unwrap_or((Vec3::ZERO, Vec3::ZERO));
    number_groups(&mut names, '~', false, |same| {
        along_spread_then(
            same.iter()
                .map(|&j| {
                    let (first, then) = point(j);
                    (j, first, then)
                })
                .collect(),
        )
    });
    names
}

/// The names [`edge_names`] gives `b`'s edges, in no particular order: each edge's faces' name,
/// numbered by how many share it. Which edge of a group takes which number needs their places,
/// but the names the group takes do not, so no edge geometry is read (the save stamp's
/// [`crate::kernel_stamp::name_digests`] hashes them sorted).
pub fn edge_name_set(b: &ModelBody) -> Vec<String> {
    if b.body.is_mesh() {
        return edge_names(b);
    }
    let faces = face_names(b);
    let mut names: Vec<String> = b.body.edge_face_lists().iter().map(|fs| faces_name(&faces, fs)).collect();
    number_groups(&mut names, '~', false, <[usize]>::to_vec);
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
    let (body, index) = b.names.vertex_names.get_or_init(|| (b.body.clone(), build()));
    if body.same_shape(&b.body) { index.clone() } else { build() }
}

/// Names of a body's vertices (by B-rep record vertex index): `<face A>|<face B>|…`, numbered
/// with `~k` when repeated along the longest axis of their spread. Empty for a mesh body.
pub fn vertex_names(b: &ModelBody) -> Vec<String> {
    vertex_name_index(b).names.clone()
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

/// Index in `the body's vertices` of the vertex at `at`, within the body's pick reach.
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
        let bytes = |b: &solidcraft_kernel::Body| solidcraft_kernel::encode_native_body(b).ok();
        let read_bytes = bytes(&read.body);
        let same = |b: &&&ModelBody| b.body.same_shape(&read.body) || read_bytes.is_some() && bytes(&b.body) == read_bytes;
        if let Some(exact) = solids.iter().filter(same).max_by_key(|b| b.name == read.name) {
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
    if bodies.next().is_some() || b.body.held_elsewhere() {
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
    let hit = crate::name_lookup::locate_on(body, name, p).map(|hit| (hit.face, hit.point));
    // A saved index name (`F2:face:7`) of a thread built in half-turn pieces may now name another
    // face (scx builds each flank whole, so the indices moved): where the named face does not
    // hold the saved pick, the flank that does is taken (sc-911 G21 [162]).
    let tolerance = (body.body.size() * 1e-3).max(1e-3);
    match hit {
        Some((_, q)) if q.dist(p) <= tolerance => hit,
        _ => crate::name_lookup::recover_segmented_flank_face(body, name, p).or(hit),
    }
}

/// [`face_on_body`] on the body called `body` in `st`, with a point that picks the face found
/// again by itself: `p` while it still lies on the face, else the face's nearest point clear of
/// its edges (`FaceHit::exact_pick`). The nearest point of a face that moved
/// off `p` is on its edge, which the face beside it shares, and a pick there finds either face.
pub fn face_pick_on_body(st: &ModelState, body: &str, name: &str, p: Vec3) -> Option<(usize, Vec3)> {
    let hit = crate::name_lookup::locate_owned_face(st, body, name, p)?;
    Some((hit.face, hit.exact_pick(st, p).unwrap_or(hit.point)))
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
            plane: solidcraft_values::Plane::XY,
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
        for (i, n) in out.iter().take(b.body.vertex_count()).enumerate() {
            if !n.is_empty() {
                groups.entry(n.clone()).or_default().push(i);
            }
        }
        for (n, same) in groups {
            if same.len() < 2 {
                continue;
            }
            let order = along_spread(same.iter().filter_map(|&j| Some((j, b.body.vertex_point(j)?))).collect());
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
                for (v, name) in expected_vertices.iter().enumerate() {
                    if name.is_empty() {
                        continue;
                    }
                    let p = body.body.vertex_point(v).unwrap();
                    let hit = locate_vertex(body, name, p).unwrap_or_else(|e| panic!("{label}: vertex `{name}` failed: {e}"));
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
        assert_eq!(v2.incident.len(), body.body.vertex_count());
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
        assert_eq!(mv2.incident.len(), from_mesh.body.vertex_count());
        assert_eq!(locate_vertex(&from_mesh, &mv2.names[0], Vec3::ZERO).unwrap().vertex, 0);
    }

    /// Same-named edges are numbered by the midpoint of their end vertices (decision 27): on a
    /// box whose faces all share one name, every edge straight, the numbers are the ones the
    /// mean of each edge's sampled polyline gave before, and naming reads no polyline.
    #[test]
    fn same_named_straight_edges_keep_their_numbers() {
        let mut dup = ModelBody::new("Dup".into(), solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(8., 4., 2.)).unwrap(), 1);
        let nf = face_count(&dup);
        dup.names = NameCell::known(Arc::new(vec!["shared".into(); nf]));
        let faces = face_names(&dup).to_vec();
        let names = edge_names_from(&dup, &faces);
        // As the names were numbered before: by each edge's sampled polyline's mean.
        let edges = dup.body.edge_faces_and_points();
        let mut before: Vec<String> = edges.iter().map(|(fs, _)| faces_name(&faces, fs)).collect();
        let pts: Vec<Vec<Vec3>> = edges.into_iter().map(|(_, p)| p).collect();
        number_pieces(&mut before, &pts, '~');
        assert_eq!(names, before, "straight edges keep their numbers");
        assert!(names.iter().all(|n| n.contains('~')));
    }

    /// Body `b`'s faces split from `face` by the vertical planes through `cuts` (each a point and
    /// a direction in the plane, square to z), and the pieces of it.
    fn split_up(b: &solidcraft_kernel::Body, face: usize, cuts: &[(Vec3, Vec3)]) -> (solidcraft_kernel::Body, Vec<usize>) {
        let mut body = b.clone();
        let mut pieces = vec![face];
        for &(at, along) in cuts {
            let plane = solidcraft_values::Plane::new(at, along, Vec3::Z).unwrap();
            let (split, map) = solidcraft_kernel::split_faces_with_map(&body, &pieces, &solidcraft_kernel::SplitTool::Plane(plane)).unwrap();
            pieces = (0..split.face_count()).filter(|i| map.get(*i).is_some_and(|f| pieces.contains(f))).collect();
            body = split;
        }
        (body, pieces)
    }

    fn centroid(b: &solidcraft_kernel::Body, f: usize) -> Vec3 {
        b.face_centroid(f).unwrap().unwrap().1
    }

    /// Tied face pieces are numbered by their exact area centroids (decision 28), the same
    /// whatever order they come in: a rectangle split along its diagonal is two triangles, at a
    /// third of the way in from each corner, the nearer the low x side first.
    #[test]
    fn a_diagonal_split_rectangle_numbers_its_triangles_by_their_centroids() {
        let block = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(20., 10., 2.)).unwrap();
        let top = block.face_at(Vec3::new(5., 5., 2.), 1e-6).unwrap();
        let (b, pieces) = split_up(&block, top, &[(Vec3::ZERO, Vec3::new(2., 1., 0.))]);
        assert_eq!(pieces.len(), 2);
        let want = [Vec3::new(20. / 3., 20. / 3., 2.), Vec3::new(40. / 3., 10. / 3., 2.)];
        let order = exact_face_order(&b, pieces.clone());
        for (f, w) in order.iter().zip(want) {
            assert!(centroid(&b, *f).dist(w) < 1e-6, "{:?} vs {w:?}", centroid(&b, *f));
        }
        assert_eq!(exact_face_order(&b, pieces.iter().rev().copied().collect()), order);
    }

    /// A cylinder's side split by a plane through its axis and its seam (found from the body,
    /// as the cylinder's seam lies at an odd angle): the two halves' centroids lie 2r/pi either
    /// side of the axis, across the plane, and come in the order of the coordinate they differ
    /// most in, from either order.
    #[test]
    fn a_cylinder_split_through_its_axis_numbers_its_halves_by_their_centroids() {
        let rod = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 5., 10.).unwrap();
        let side = (0..rod.face_count())
            .find(|&f| matches!(solidcraft_kernel::face_surface(&rod, f), Some(solidcraft_kernel::FaceSurface::Cylinder { .. })))
            .unwrap();
        let seam = rod.edge_order_points().into_iter().flatten().map(|(mid, _)| mid).find(|m| (m.z - 5.).abs() < 1e-9).unwrap();
        let along = Vec3::new(seam.x, seam.y, 0.);
        assert!((along.len() - 5.).abs() < 1e-9);
        let (b, pieces) = split_up(&rod, side, &[(Vec3::ZERO, along)]);
        assert_eq!(pieces.len(), 2);
        let order = exact_face_order(&b, pieces.clone());
        let across = Vec3::new(-seam.y, seam.x, 0.) * (2. / std::f64::consts::PI);
        let (c0, c1) = (centroid(&b, order[0]), centroid(&b, order[1]));
        let mid = Vec3::new(0., 0., 5.);
        assert!(
            (c0.dist(mid + across) < 1e-6 && c1.dist(mid - across) < 1e-6) || (c0.dist(mid - across) < 1e-6 && c1.dist(mid + across) < 1e-6),
            "{c0:?} {c1:?}"
        );
        let d = c1 - c0;
        assert!(if d.x.abs() >= d.y.abs() { d.x > 0. } else { d.y > 0. }, "{c0:?} before {c1:?}");
        assert_eq!(exact_face_order(&b, pieces.iter().rev().copied().collect()), order);
    }

    /// The key is the area centroid, not a mean of corners: an L-shaped top beside the ledge cut
    /// out of its corner has its centroid at 25/3 mm, where its corners' mean is at 10 mm; the
    /// L comes before the ledge, whose centroid is at 15 mm.
    #[test]
    fn an_l_and_its_ledge_are_numbered_by_area_centroids() {
        let block = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(20., 20., 10.)).unwrap();
        let corner = solidcraft_kernel::box_solid(Vec3::new(10., 10., 5.), Vec3::new(20., 20., 15.)).unwrap();
        let b = solidcraft_kernel::boolean(&block, &corner, solidcraft_kernel::BoolOp::Cut).unwrap().unwrap();
        let l = b.face_at(Vec3::new(2., 2., 10.), 1e-6).unwrap();
        let ledge = b.face_at(Vec3::new(15., 15., 5.), 1e-6).unwrap();
        assert!(centroid(&b, l).dist(Vec3::new(25. / 3., 25. / 3., 10.)) < 1e-6, "{:?}", centroid(&b, l));
        let ties = b.face_order_ties(l).unwrap();
        assert!(ties.vertex_mean.unwrap().dist(Vec3::new(10., 10., 10.)) < 1e-9, "{ties:?}");
        assert_eq!(exact_face_order(&b, vec![ledge, l]), vec![l, ledge]);
        // Tight boxes' centres, the key of a group scx_mass refuses, order these alike.
        let tight = |f: usize| b.face_tight_centre(f).unwrap().unwrap();
        assert!(tight(l).x < tight(ledge).x);
    }

    /// Four equal squares of a split face: their centroids spread as far along x as along y, and
    /// x is read first; centroids moved by a few ulps (as a different evaluation can leave them)
    /// keep the same numbers rather than swapping #2 and #3.
    #[test]
    fn a_two_by_two_pattern_keeps_its_numbers_under_rounding_noise() {
        let block = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(20., 20., 2.)).unwrap();
        let top = block.face_at(Vec3::new(5., 5., 2.), 1e-6).unwrap();
        let (b, pieces) = split_up(&block, top, &[(Vec3::new(10., 0., 0.), Vec3::Y), (Vec3::new(0., 10., 0.), Vec3::X)]);
        assert_eq!(pieces.len(), 4);
        let order = exact_face_order(&b, pieces.clone());
        let at: Vec<Vec3> = order.iter().map(|&f| centroid(&b, f)).collect();
        let want = [Vec3::new(5., 5., 2.), Vec3::new(5., 15., 2.), Vec3::new(15., 5., 2.), Vec3::new(15., 15., 2.)];
        for (a, w) in at.iter().zip(want) {
            assert!(a.dist(w) < 1e-6, "{at:?}");
        }
        // The key itself, over the centroids and over them nudged by 1e-12 mm either way.
        for nudge in [0.0, 1e-12, -1e-12] {
            let moved: Vec<Vec3> = want.iter().enumerate().map(|(i, w)| *w + Vec3::new(nudge * i as f64, -nudge, nudge)).collect();
            let key = exact_spread_key(moved.clone());
            let mut idx: Vec<usize> = (0..4).collect();
            idx.sort_by_key(|&i| key(moved[i]));
            assert_eq!(idx, vec![0, 1, 2, 3], "nudged by {nudge}");
        }
    }

    /// A design saved before decisions 27 and 28 holds an edge by its former number: as it
    /// opens, the reference is rewritten to the name that edge has now, and so is a reference to
    /// an edge of a round made on it, whose name holds the first edge's name one level down. The
    /// former names are what the whole-history pass ([`Former`]) works out: where they are
    /// today's (no construction tried, the torus here among them, renumbers an edge: names
    /// qualify pieces by the tools' sides, so few pieces are left to number by place), opening
    /// leaves the references as they are; where they differ, they become today's.
    #[test]
    fn an_old_designs_numbered_edge_references_follow_their_edges_at_every_depth() {
        let kind = |v: serde_json::Value| -> crate::FeatureKind { serde_json::from_value(v).unwrap() };
        let mut doc = crate::Document::new("aliases");
        doc.add_feature(kind(serde_json::json!({"type": "box", "corner": [-20.0, -20.0, 0.0], "length": "40", "width": "40", "height": "10", "operation": "new_body"})), None).unwrap();
        doc.add_feature(kind(serde_json::json!({"type": "torus", "center": [0.0, 0.0, 10.0], "major": "8", "minor": "3", "operation": "cut"})), None)
            .unwrap();
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let body = model.state().bodies[0].clone();
        let on = |b: &ModelBody, e: usize| b.body.edge_order_points()[e].unwrap().0;
        // The torus's inner circle on the plate's top (its seam point at radius 5, z 10).
        let circle = (0..body.body.edge_count()).find(|&e| {
            let p = on(&body, e);
            (p.z - 10.).abs() < 1e-9 && ((p.x * p.x + p.y * p.y).sqrt() - 5.).abs() < 1e-9
        });
        let circle = circle.unwrap();
        let (old, new) = (Former::default().edges(&body)[circle].clone(), edge_names(&body)[circle].clone());

        // A round on that circle, then a round on the edge where the first round meets the top.
        let at = on(&body, circle);
        doc.add_feature(kind(serde_json::json!({"type": "fillet", "edges": [[at.x, at.y, at.z]], "radius": "0.5"})), None).unwrap();
        doc.features.last_mut().unwrap().edge_names = vec![new.clone()];
        model.evaluate(&doc);
        assert!(model.results.last().unwrap().error.is_none(), "{:?}", model.results.last().unwrap().error);
        let rounded = model.state().bodies[0].clone();
        let now2 = edge_names(&rounded);
        let e2 = (0..now2.len()).find(|&e| now2[e] != new && now2[e].contains(&new)).expect("an edge of the round names the circle");
        let (old2, new2) = (Former::default().edges(&rounded)[e2].clone(), now2[e2].clone());
        assert!(old2.contains(&old), "{old2} holds {old}");
        let at2 = on(&rounded, e2);
        doc.add_feature(kind(serde_json::json!({"type": "fillet", "edges": [[at2.x, at2.y, at2.z]], "radius": "0.2"})), None).unwrap();
        doc.features.last_mut().unwrap().edge_names = vec![new2.clone()];

        // The design as the build before this change saved it: both rounds hold former names.
        let n = doc.features.len();
        doc.features[n - 2].edge_names = vec![old.clone()];
        doc.features[n - 1].edge_names = vec![old2.clone()];
        let mut file: serde_json::Value = serde_json::from_str(&doc.to_json()).unwrap();
        let pending: Vec<String> = crate::format::pending_names().into_iter().filter(|n| n != "exact-piece-numbers").collect();
        file["format_pending"] = serde_json::json!(pending);
        let built = crate::features_built_here();
        let opened = crate::Document::from_json(&file.to_string()).unwrap();
        assert_eq!(opened.features[n - 2].edge_names, vec![new.clone()], "{old}");
        assert_eq!(opened.features[n - 1].edge_names, vec![new2.clone()], "{old2}");
        // Its evaluation takes what the rewrite built before the first feature it rewrote; that
        // feature and the ones after it are built on the rewritten references.
        let first = (0..n).find(|&i| opened.features[i].edge_names != doc.features[i].edge_names).unwrap_or(n);
        assert_opens_building(&opened, built, n + (n - 1).saturating_sub(first));
        // A file saved now keeps its names as they are.
        let again = crate::Document::from_json(&doc.to_json()).unwrap();
        assert_eq!(again.features[n - 1].edge_names, vec![old2]);
    }

    /// Evaluate `opened`, read from a file when [`features_built_here`] was `built`: it builds
    /// `features` in all, the upgrade's evaluation as it opened included, and comes out as the
    /// design evaluated from scratch does, feature for feature, body for body, name for name.
    fn assert_opens_building(opened: &crate::Document, built: usize, features: usize) {
        let mut model = crate::Model::new();
        model.evaluate(opened);
        assert_eq!(crate::features_built_here() - built, features, "features built opening the design");
        let mut fresh = crate::Model::new();
        fresh.no_cache = true;
        fresh.evaluate(opened);
        let errors = |m: &crate::Model| m.results.iter().map(|r| r.error.clone()).collect::<Vec<_>>();
        assert_eq!(errors(&model), errors(&fresh));
        let looks = |m: &crate::Model| {
            m.state()
                .bodies
                .iter()
                .map(|b| (b.name.clone(), (*face_names(b)).clone(), edge_names(b), solidcraft_kernel::measure(&b.body).unwrap().volume))
                .collect::<Vec<_>>()
        };
        let (got, want) = (looks(&model), looks(&fresh));
        assert_eq!(got.len(), want.len());
        for (g, w) in got.iter().zip(&want) {
            assert_eq!((&g.0, &g.1, &g.2), (&w.0, &w.1, &w.2));
            assert!((g.3 - w.3).abs() <= 1e-12 * w.3.abs(), "{} {} {}", g.0, g.3, w.3);
        }
    }

    /// An older design holding a name with a number in it (`#2`): the rewrite that opening it
    /// runs evaluates the features before the last such name to work out the former names, and
    /// the design's own evaluation takes those results ([`crate::UpgradeEvaluation`]), so opening
    /// it builds each feature once, that feature and the one after it included, and gives what a
    /// fresh evaluation gives. Without a numbered name nothing is evaluated as it opens. (With a
    /// reference rewritten, the features from it on are built again on the rewritten reference:
    /// [`an_old_designs_numbered_edge_references_follow_their_edges_at_every_depth`].)
    #[test]
    fn opening_an_old_design_with_numbered_references_builds_each_feature_once() {
        use serde_json::json;
        let kind = |v: serde_json::Value| -> crate::FeatureKind { serde_json::from_value(v).unwrap() };
        let mut doc = crate::Document::new("numbered");
        let add = |doc: &mut crate::Document, v: serde_json::Value| {
            doc.add_feature(kind(v), None).unwrap();
        };
        add(&mut doc, json!({"type": "box", "corner": [-20.0, -20.0, 0.0], "length": "40", "width": "40", "height": "10", "operation": "new_body"}));
        add(&mut doc, json!({"type": "torus", "center": [0.0, 0.0, 10.0], "major": "8", "minor": "3", "operation": "cut"}));
        add(&mut doc, json!({"type": "fillet", "edges": [[20.0, 20.0, 5.0]], "radius": "0.5"}));
        add(&mut doc, json!({"type": "box", "corner": [30.0, 0.0, 0.0], "length": "5", "width": "5", "height": "5", "operation": "new_body"}));
        let n = doc.features.len();
        let pending: Vec<String> = crate::format::pending_names().into_iter().filter(|n| n != "exact-piece-numbers").collect();
        // As a build before the rewrite saved it, with the round named "Round #2" on an edge
        // saved as one of several.
        let saved = |doc: &crate::Document| {
            let mut file: serde_json::Value = serde_json::from_str(&doc.to_json()).unwrap();
            file["format_pending"] = json!(pending);
            file.to_string()
        };
        doc.features[2].name = "Round #2".into();
        doc.features[2].edge_names = vec!["F1:+x|F1:+y~2".into()];
        let built = crate::features_built_here();
        let opened = crate::Document::from_json(&saved(&doc)).unwrap();
        assert!(crate::features_built_here() > built, "the rewrite evaluated the design as it opened");
        assert_eq!(opened.features[2].name, "Round #2");
        assert_opens_building(&opened, built, n);
        // A design whose references hold no number is not evaluated as it opens: a feature's own
        // name is no reference.
        doc.features[2].edge_names = vec!["F1:+x|F1:+y".into()];
        let built = crate::features_built_here();
        let opened = crate::Document::from_json(&saved(&doc)).unwrap();
        assert_eq!(crate::features_built_here(), built, "nothing is built reading it");
        assert_opens_building(&opened, built, n);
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
        use solidcraft_math::det::DetMath;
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
