//! Resolving sketch links against the model: projecting edges, faces, body silhouettes, other
//! sketches and the origin onto a sketch plane, and intersecting bodies with it.
//!
//! Model geometry is found again on every recompute: a face or an edge by the persistent name
//! its link keeps, anything else (and a link saved without a name) from the reference point
//! stored in the link. An edge of a solid lying in a plane parallel to the sketch's comes in as
//! its exact curve (a line, an arc, the Bézier pieces of a free-form curve such as a letter
//! cut from a font), so a profile drawn round it meets the solid's faces exactly.
//! Spline edges also project exactly between nonparallel planes, keeping their knots, weights
//! and selected interval. Straight edges stay lines, and tilted circles become ellipses or
//! conics. Unsupported native curves fail explicitly; mesh bodies retain polyline fitting.

use cad_geom::det::DetMath;
use cad_geom::split_curve::{self, ArcPiece, JoinedArcs};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::eval::{CurveEval as _, RecordEval as _};
use std::collections::BTreeMap;

use cad_values::{Plane, Seg2, Vec2, Vec3};
use solidcraft_geom::Mesh;
use solidcraft_sketch::{
    CurveKind, FaceOffsetSide, Link, LinkGeom, LinkKind, LinkPlacement, LinkSource, NameNow, PickedSide, Sketch, SurfaceDirection, WireCurve,
};

use crate::eval::ModelState;
use crate::expr::Value;
use crate::kernel::{CurveSide, OffsetToward};
use crate::{DocError, Document, Mat, PlaneRef, Result};

/// Half length of the line an axis or plane projects to.
const AXIS_HALF: f64 = 100.0;
/// Points in one fitted chain at most (longer chains are thinned).
const MAX_CHAIN: usize = 4000;
pub(crate) const MAX_SKETCH_PLACEMENTS: usize = 1_000;

#[path = "project_merged_face.rs"]
mod merged_face;

#[path = "project_order.rs"]
mod order;
// Pierce constraints read their curve again with the links.
#[path = "project_pierce.rs"]
mod pierce;

#[path = "project_sampled.rs"]
mod sampled;
pub use pierce::pierced_curve;
pub(crate) use sampled::mark as mark_sampled_sections;

/// Apply the paste offset after resolving the support plane, so picks and evaluation
/// use the same sketch coordinates even when the support moves.
pub fn translated_sketch_plane(mut plane: Plane, sketch: &Sketch) -> Result<Plane> {
    if let Some(delta) = sketch.plane_translation {
        plane.origin = cad_geom::affine::translated_point(plane.origin.into(), delta.into()).into();
        if !plane.origin.is_finite() {
            return Err(DocError::Invalid("invalid sketch plane translation".into()));
        }
    }
    Ok(plane)
}

/// Sketch definitions read by one link, including the two sides of an intersection.
pub fn source_sketches(source: &LinkSource) -> Result<std::collections::BTreeSet<u64>> {
    let mut sketches = std::collections::BTreeSet::new();
    let mut pending = vec![(source, 0)];
    let mut work = 0;
    while let Some((source, depth)) = pending.pop() {
        work += 1;
        if depth > 64 || work > MAX_SKETCH_PLACEMENTS {
            return Err(DocError::Invalid("too many nested sketch projection references".into()));
        }
        match source {
            LinkSource::SketchCurve { sketch, .. } | LinkSource::SketchPoint { sketch, .. } | LinkSource::OnSurface { sketch, .. } => {
                sketches.insert(*sketch);
            }
            LinkSource::Intersection { a, b } => pending.extend([(a.as_ref(), depth + 1), (b.as_ref(), depth + 1)]),
            LinkSource::FaceOffset { from, .. } => pending.push((from.as_ref(), depth + 1)),
            _ => {}
        }
    }
    Ok(sketches)
}

/// Keep foreign sketch references in the assembly context in which an independently placed
/// part was drawn. Root and same-component references continue to use their live placements.
pub fn capture_link_sketch_placements(
    doc: &Document,
    author: u64,
    frame: &crate::Mat,
    source: &LinkSource,
) -> Result<Vec<solidcraft_sketch::SketchPlacement>> {
    if author == 0 {
        return Ok(Vec::new());
    }
    let inverse = crate::mat_inverse(frame).ok_or_else(|| DocError::Invalid("projection author frame is invalid".into()))?;
    let mut placements = Vec::new();
    for sketch in source_sketches(source)? {
        let Some(feature) = doc.feature(sketch).filter(|f| f.component != author) else { continue };
        let placement = crate::mat_mul(&inverse, &doc.component_transform(feature.component));
        if !crate::is_placement(&placement) {
            return Err(DocError::Invalid("captured sketch projection placement is invalid".into()));
        }
        placements.push(solidcraft_sketch::SketchPlacement { sketch, placement });
    }
    Ok(placements)
}

/// A copy or feature move can make a formerly local reference foreign. Capture only the new
/// relationships after reframing existing captures; a saved context is never replaced here.
pub fn capture_missing_sketch_references(doc: &mut Document, id: u64, frame: Option<crate::Mat>) -> Result<()> {
    let Some(feature) = doc.feature(id).filter(|feature| feature.component != 0) else { return Ok(()) };
    let crate::FeatureKind::Sketch { plane, sketch } = &feature.kind else { return Ok(()) };
    let frame = frame.unwrap_or_else(|| doc.component_transform(feature.component));
    let mut additions = Vec::new();
    for link in &sketch.links {
        let mut pins = capture_link_sketch_placements(doc, feature.component, &frame, &link.source)?;
        pins.retain(|pin| !link.sketch_placements.iter().any(|saved| saved.sketch == pin.sketch));
        if !pins.is_empty() {
            additions.push((link.id.clone(), pins));
        }
    }
    let mut base = plane;
    let mut next_plane = None;
    for _ in 0..=64 {
        match base {
            PlaneRef::Construction { feature: source, placement: None }
                if doc.feature(source.0).is_some_and(|source| source.component != feature.component) =>
            {
                let mut captured = plane.clone();
                crate::capture_sketch_plane_placement(doc, &mut captured, feature.component, &frame)?;
                next_plane = Some(captured);
                break;
            }
            PlaneRef::Offset { base: inner, .. }
            | PlaneRef::Flipped { base: inner, .. }
            | PlaneRef::AtAngle { base: inner, .. }
            | PlaneRef::Attached { base: inner, .. }
            | PlaneRef::ThroughPoint { base: inner, .. } => base = inner,
            _ => break,
        }
    }
    if let Some(crate::Feature { kind: crate::FeatureKind::Sketch { plane, sketch }, .. }) = doc.feature_mut(id) {
        if let Some(captured) = next_plane {
            *plane = captured;
        }
        for (id, pins) in additions {
            if let Some(link) = sketch.links.iter_mut().find(|link| link.id == id) {
                link.sketch_placements.extend(pins);
            }
        }
    }
    Ok(())
}

pub(crate) fn validate_link_sketch_placements(link: &Link) -> Result<()> {
    if link.sketch_placements.is_empty() {
        return Ok(());
    }
    let invalid = || DocError::Invalid("invalid captured sketch projection placement".into());
    if link.sketch_placements.len() > MAX_SKETCH_PLACEMENTS {
        return Err(invalid());
    }
    let sources = source_sketches(&link.source)?;
    let mut seen = std::collections::BTreeSet::new();
    for pin in &link.sketch_placements {
        if pin.sketch == 0 || !sources.contains(&pin.sketch) || !seen.insert(pin.sketch) || !crate::is_placement(&pin.placement) {
            return Err(invalid());
        }
    }
    Ok(())
}

/// Re-express saved relationships when definitions are copied or moved into another frame.
pub fn reframe_link_sketch_placements(sketch: &mut Sketch, author: &crate::Mat, source: impl Fn(u64) -> crate::Mat) -> Result<()> {
    for link in &mut sketch.links {
        validate_link_sketch_placements(link)?;
        for pin in &mut link.sketch_placements {
            let inverse = crate::mat_inverse(&source(pin.sketch)).ok_or_else(|| DocError::Invalid("projection source frame is invalid".into()))?;
            let placement = crate::mat_mul(&crate::mat_mul(author, &pin.placement), &inverse);
            if !crate::is_placement(&placement) {
                return Err(DocError::Invalid("reframed sketch projection placement is invalid".into()));
            }
            pin.placement = placement;
        }
    }
    Ok(())
}

/// A sketch in the root reads every source at its live placement. A sketch that is moved or pasted
/// there gives up the relationships captured in the part it came from. A link made on one placement
/// of a part keeps reading that placement, now from the root. `author` takes the sketch's old frame
/// to the root, and `came_along` tells the links whose source is now in the root too: that source
/// has left the placement the link names.
pub fn release_link_sketch_placements(sketch: &mut Sketch, author: &crate::Mat, came_along: impl Fn(&Link) -> bool) {
    for link in &mut sketch.links {
        // While a link holds captured frames, its geometry was last read with them.
        let pins = std::mem::take(&mut link.sketch_placements);
        if came_along(link) {
            link.placement = None;
        } else if let Some(placement) = &mut link.placement {
            placement.author.clear();
            placement.seen = pins.first().map(|pin| pin.placement).or(placement.seen).map(|seen| crate::mat_mul(author, &seen));
        }
    }
}

/// `st` is already in the author's current frame. Correct only the source planes read by this
/// link, from their current relative placement to the one captured with the link. Their solved
/// curves and points remain live. Each link starts from `st`, so separately picked contexts do
/// not change one another.
pub fn state_for_link<'a>(
    doc: &Document,
    st: &'a ModelState,
    link: &Link,
    frame: Option<&(u64, crate::Mat)>,
) -> Result<std::borrow::Cow<'a, ModelState>> {
    use std::borrow::Cow;
    validate_link_sketch_placements(link)?;
    let mut result = Cow::Borrowed(st);
    if link.sketch_placements.is_empty() {
        return Ok(result);
    }
    let (author, frame) = frame.ok_or_else(|| DocError::Invalid("captured sketch projection requires its author frame".into()))?;
    let inverse = crate::mat_inverse(frame).ok_or_else(|| DocError::Invalid("projection author frame is invalid".into()))?;
    for pin in &link.sketch_placements {
        let Some(feature) = doc.feature(pin.sketch) else { continue };
        let current =
            if feature.component == *author { crate::IDENTITY } else { crate::mat_mul(&inverse, &doc.component_transform(feature.component)) };
        let undo = crate::mat_inverse(&current).ok_or_else(|| DocError::Invalid("projection source frame is invalid".into()))?;
        let correction = crate::mat_mul(&pin.placement, &undo);
        if crate::is_identity(&correction) || st.sketch(pin.sketch).is_none() {
            continue;
        }
        if let Some(source) = result.to_mut().sketches.iter_mut().find(|sketch| sketch.feature == pin.sketch) {
            let source = std::sync::Arc::make_mut(source);
            source.plane = crate::eval::placed_plane(&correction, &source.plane)?;
            // The whole 3D curve: its points, and the fit or control points and exact curves an
            // offset or include reads (a control point spline is its controls, with no exact).
            for wire in source.sketch.wires.iter_mut().filter(|wire| wire.space == solidcraft_sketch::WireSpace::Component) {
                wire.map(|p| crate::apply_point(&correction, p), |v| crate::apply_vector(&correction, v));
            }
        }
    }
    Ok(result)
}

/// A resolved link: its geometry in sketch coordinates and the (possibly moved) reference.
#[derive(Clone, Debug)]
pub struct Resolved {
    /// Number of exact faces whose section had to use the display mesh.
    pub section_mesh_faces: usize,
    pub geom: Vec<LinkGeom>,
    /// 3D curves (world coordinates).
    pub wires: Vec<Vec<Vec3>>,
    /// Each wire's exact curve where its source has one (an included edge or sketch curve),
    /// one list per wire, empty for a curve known only as points ([`solidcraft_sketch::Wire::exact`]).
    pub exact: Vec<Vec<WireCurve>>,
    pub source: LinkSource,
    /// The reference was not exactly where it was and was re-found on the nearest geometry.
    pub moved: bool,
    /// Exact face selected during this resolution, before its closest point is
    /// projected onto an edge shared with another face. Computed metadata only.
    pub face_index: Option<usize>,
    /// The face each side of an intersection curve was taken on, whose persistent names the link
    /// keeps ([`resolved_side_names`]). Computed metadata only.
    pub side_faces: [Option<usize>; 2],
    /// The edge an `Edge` reference resolved to (its index in the body's mesh), whose
    /// persistent name the link keeps ([`resolved_edge_name`]). Computed metadata only.
    pub edge_index: Option<usize>,
    /// The vertex a `Vertex` reference resolved to (its index in the body's B-rep record),
    /// whose persistent name the link keeps ([`resolved_vertex_name`]). Computed metadata only.
    pub vertex_index: Option<usize>,
    /// For a face's projection, the persistent name of the edge each piece of `geom` comes from
    /// (empty for an edge no name follows exactly); empty when the pieces do not stand one for
    /// one for edges. The link records them ([`Link::curve_edges`]) and is matched by them when
    /// it is read again (#18711).
    pub edge_names: Vec<String>,
    /// Whether this resolution fitted a flat-shaded mesh section with [`ChainFit::Scan`].
    pub scan_fit: bool,
    /// Whether this resolution projected a closed control-point spline in its closed mode (#41738).
    pub closed_control_spline: bool,
    /// A projection onto a face continued past the face's edge stopped short of the curve's end
    /// where the face's surface could not be continued further. Computed metadata only.
    pub cut_at_edge: bool,
}

impl Default for Resolved {
    fn default() -> Self {
        Self {
            section_mesh_faces: 0,
            geom: Vec::new(),
            wires: Vec::new(),
            exact: Vec::new(),
            source: LinkSource::Body { body: String::new() },
            moved: false,
            face_index: None,
            side_faces: [None; 2],
            edge_index: None,
            vertex_index: None,
            edge_names: Vec::new(),
            scan_fit: false,
            closed_control_spline: false,
            cut_at_edge: false,
        }
    }
}

/// Resolutions of body-based references, keyed by the query, the sketch plane, and the O(1)
/// identity of only the 1-2 referenced bodies (without tessellating or scanning unrelated
/// bodies): re-resolving an unchanged model (every sketch edit does) is O(1).
const CACHE_SIZE: usize = 1024;
/// Byte budget for cached resolved projection geometry in [`CACHE`].
const CACHE_BYTES: usize = 32 * 1024 * 1024;
static CACHE: std::sync::LazyLock<std::sync::Mutex<ProjectionCache>> = std::sync::LazyLock::new(Default::default);

#[cfg(test)]
mod cache_test_hooks {
    use std::cell::Cell;

    thread_local! {
        static HITS: Cell<usize> = const { Cell::new(0) };
        static MISSES: Cell<usize> = const { Cell::new(0) };
        static BYPASS: Cell<bool> = const { Cell::new(false) };
        static STRETCHES: Cell<usize> = const { Cell::new(0) };
        static WALL_SILHOUETTES: Cell<usize> = const { Cell::new(0) };
    }

    pub(super) fn bypassed() -> bool {
        BYPASS.with(Cell::get)
    }

    pub(super) fn note_hit() {
        HITS.with(|c| c.set(c.get() + 1));
    }

    pub(super) fn note_miss() {
        MISSES.with(|c| c.set(c.get() + 1));
    }

    /// A whole body's outline traced the stretches of its edges ([`super::exact_silhouette_traced`]).
    pub(super) fn note_stretches() {
        STRETCHES.with(|c| c.set(c.get() + 1));
    }

    /// `f`'s result, and how many times it traced the stretches of a body's edges.
    pub(super) fn stretches_traced<T>(f: impl FnOnce() -> T) -> (T, usize) {
        STRETCHES.with(|c| c.set(0));
        let out = f();
        (out, STRETCHES.with(Cell::get))
    }

    /// The kernel gave `count` silhouettes for one face ([`super::closed_by_silhouettes`]).
    pub(super) fn note_wall_silhouettes(count: usize) {
        WALL_SILHOUETTES.with(|c| c.set(c.get() + count));
    }

    /// `f`'s result, and how many silhouettes it was given for the faces it asked for.
    pub(super) fn wall_silhouettes<T>(f: impl FnOnce() -> T) -> (T, usize) {
        WALL_SILHOUETTES.with(|c| c.set(0));
        let out = f();
        (out, WALL_SILHOUETTES.with(Cell::get))
    }

    pub(super) fn counted<T>(f: impl FnOnce() -> T) -> (T, usize, usize) {
        HITS.with(|c| c.set(0));
        MISSES.with(|c| c.set(0));
        let out = f();
        (out, HITS.with(Cell::get), MISSES.with(Cell::get))
    }

    pub(super) fn without_cache<T>(f: impl FnOnce() -> T) -> T {
        let prev = BYPASS.with(|b| b.replace(true));
        struct Reset(bool);
        impl Drop for Reset {
            fn drop(&mut self) {
                BYPASS.with(|b| b.set(self.0));
            }
        }
        let _guard = Reset(prev);
        f()
    }
}

fn vec3_bits(v: Vec3) -> [u64; 3] {
    [v.x.to_bits(), v.y.to_bits(), v.z.to_bits()]
}

fn plane_bits(plane: &Plane) -> [[u64; 3]; 3] {
    [vec3_bits(plane.origin), vec3_bits(plane.x), vec3_bits(plane.y)]
}

fn hash_body(b: &crate::ModelBody, state: &mut impl std::hash::Hasher) {
    use std::hash::Hash;
    b.name.hash(state);
    b.sheet.hash(state);
    b.mesh_cell_id().hash(state);
    b.names.id().hash(state);
    b.placement_cell_id().hash(state);
}

fn hash_skip(skip: &std::collections::BTreeSet<usize>, state: &mut impl std::hash::Hasher) {
    use std::hash::Hash;
    skip.len().hash(state);
    for edge in skip {
        edge.hash(state);
    }
}

fn skip_matches(stored: &[usize], live: &std::collections::BTreeSet<usize>) -> bool {
    stored.len() == live.len() && stored.iter().eq(live.iter())
}

/// O(1) identity of a referenced [`crate::ModelBody`] without forcing tessellation or retaining
/// computed display meshes, B-rep records, or kernel forms. Holding weak handles to the body and
/// its lazy mesh, naming, and rigid placement cells prevents pointer reuse (ABA) while the entry
/// lives in [`CACHE`], without keeping dead bodies alive after their owning [`crate::Model`] drops.
struct BodyIdentity {
    name: String,
    body: solidcraft_kernel::WeakBodyIdentity,
    sheet: bool,
    mesh_cell: std::sync::Weak<crate::eval::MeshCell>,
    names_cell: std::sync::Weak<std::sync::OnceLock<std::sync::Arc<crate::history_names::Names>>>,
    placement_cell: crate::eval::PlacementCell,
}

impl BodyIdentity {
    fn of(b: &crate::ModelBody) -> Self {
        Self {
            name: b.name.clone(),
            body: b.body.weak_identity(),
            sheet: b.sheet,
            mesh_cell: b.mesh_cell(),
            names_cell: b.names.names_cell(),
            placement_cell: b.placement_cell(),
        }
    }

    fn is_alive(&self) -> bool {
        self.body.is_alive() && self.mesh_cell.strong_count() > 0 && self.names_cell.strong_count() > 0 && self.placement_cell.is_alive()
    }

    fn matches(&self, b: &crate::ModelBody) -> bool {
        self.name == b.name
            && self.sheet == b.sheet
            && std::sync::Weak::ptr_eq(&self.mesh_cell, &b.mesh_cell())
            && std::sync::Weak::ptr_eq(&self.names_cell, &b.names.names_cell())
            && self.placement_cell.matches(b)
            && self.body.matches(&b.body)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum CacheKind {
    Project,
    Include,
    Intersect,
    Text,
}

impl From<LinkKind> for CacheKind {
    fn from(kind: LinkKind) -> Self {
        match kind {
            LinkKind::Project => Self::Project,
            LinkKind::Include => Self::Include,
            LinkKind::Intersect => Self::Intersect,
            LinkKind::Text => Self::Text,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum CachedSide {
    Body,
    Face { at: [u64; 3], on: Option<usize> },
}

enum CacheQuery {
    Edge { at: [u64; 3] },
    Face { at: [u64; 3], skip: Vec<usize> },
    Body,
    Vertex { at: [u64; 3] },
    Iso { at: [u64; 3], dir: String, on: Option<usize> },
    Spun { origin: [u64; 3], dir: [u64; 3] },
    Intersection { a: CachedSide, b: CachedSide },
    NamedEdge { index: usize, near: [u64; 3] },
    NamedFace { index: usize, at: [u64; 3], skip: Vec<usize> },
    FaceIndices { indices: Vec<usize>, skip: Vec<usize> },
    FaceOffset { at: [u64; 3], edge: [u64; 3], distance: u64, tolerance: Option<u64> },
    Sampled { face: Option<usize>, by_name: bool },
}

/// `Sampled`: the section of the body, or of one face, as [`sampled`] reads it.
enum CacheQueryRef<'a> {
    Edge { at: [u64; 3] },
    Face { at: [u64; 3], skip: &'a std::collections::BTreeSet<usize> },
    Body,
    Vertex { at: [u64; 3] },
    Iso { at: [u64; 3], dir: &'a str, on: Option<usize> },
    Spun { origin: [u64; 3], dir: [u64; 3] },
    Intersection { a: CachedSide, b: CachedSide },
    NamedEdge { index: usize, near: [u64; 3] },
    NamedFace { index: usize, at: [u64; 3], skip: &'a std::collections::BTreeSet<usize> },
    FaceIndices { indices: &'a [usize], skip: &'a std::collections::BTreeSet<usize> },
    FaceOffset { at: [u64; 3], edge: [u64; 3], distance: u64, tolerance: Option<u64> },
    Sampled { face: Option<usize>, by_name: bool },
}

impl CacheQuery {
    fn matches(&self, query: &CacheQueryRef<'_>) -> bool {
        match (self, query) {
            (Self::Edge { at }, CacheQueryRef::Edge { at: q_at }) => at == q_at,
            (Self::Face { at, skip }, CacheQueryRef::Face { at: q_at, skip: q_skip }) => at == q_at && skip_matches(skip, q_skip),
            (Self::Body, CacheQueryRef::Body) => true,
            (Self::Vertex { at }, CacheQueryRef::Vertex { at: q_at }) => at == q_at,
            (Self::Iso { at, dir, on }, CacheQueryRef::Iso { at: q_at, dir: q_dir, on: q_on }) => at == q_at && dir.as_str() == *q_dir && on == q_on,
            (Self::Spun { origin, dir }, CacheQueryRef::Spun { origin: q_origin, dir: q_dir }) => origin == q_origin && dir == q_dir,
            (Self::Intersection { a, b }, CacheQueryRef::Intersection { a: q_a, b: q_b }) => a == q_a && b == q_b,
            (Self::NamedEdge { index, near }, CacheQueryRef::NamedEdge { index: q_index, near: q_near }) => index == q_index && near == q_near,
            (Self::NamedFace { index, at, skip }, CacheQueryRef::NamedFace { index: q_index, at: q_at, skip: q_skip }) => {
                index == q_index && at == q_at && skip_matches(skip, q_skip)
            }
            (Self::FaceIndices { indices, skip }, CacheQueryRef::FaceIndices { indices: q_indices, skip: q_skip }) => {
                indices.as_slice() == *q_indices && skip_matches(skip, q_skip)
            }
            (
                Self::FaceOffset { at, edge, distance, tolerance },
                CacheQueryRef::FaceOffset { at: q_at, edge: q_edge, distance: q_distance, tolerance: q_tolerance },
            ) => at == q_at && edge == q_edge && distance == q_distance && tolerance == q_tolerance,
            (Self::Sampled { face, by_name }, CacheQueryRef::Sampled { face: q_face, by_name: q_by_name }) => face == q_face && by_name == q_by_name,
            _ => false,
        }
    }
}

impl CacheQueryRef<'_> {
    fn hash_into(&self, state: &mut impl std::hash::Hasher) {
        use std::hash::Hash;
        match self {
            Self::Edge { at } => {
                0u8.hash(state);
                at.hash(state);
            }
            Self::Face { at, skip } => {
                1u8.hash(state);
                at.hash(state);
                hash_skip(skip, state);
            }
            Self::Body => 2u8.hash(state),
            Self::Vertex { at } => {
                3u8.hash(state);
                at.hash(state);
            }
            Self::Iso { at, dir, on } => {
                4u8.hash(state);
                at.hash(state);
                dir.hash(state);
                on.hash(state);
            }
            Self::Spun { origin, dir } => {
                5u8.hash(state);
                origin.hash(state);
                dir.hash(state);
            }
            Self::Intersection { a, b } => {
                6u8.hash(state);
                a.hash(state);
                b.hash(state);
            }
            Self::NamedEdge { index, near } => {
                7u8.hash(state);
                index.hash(state);
                near.hash(state);
            }
            Self::NamedFace { index, at, skip } => {
                8u8.hash(state);
                index.hash(state);
                at.hash(state);
                hash_skip(skip, state);
            }
            Self::FaceIndices { indices, skip } => {
                9u8.hash(state);
                indices.hash(state);
                hash_skip(skip, state);
            }
            Self::FaceOffset { at, edge, distance, tolerance } => {
                10u8.hash(state);
                at.hash(state);
                edge.hash(state);
                distance.hash(state);
                tolerance.hash(state);
            }
            Self::Sampled { face, by_name } => {
                11u8.hash(state);
                face.hash(state);
                by_name.hash(state);
            }
        }
    }

    fn to_owned_query(&self) -> CacheQuery {
        match self {
            Self::Edge { at } => CacheQuery::Edge { at: *at },
            Self::Face { at, skip } => CacheQuery::Face { at: *at, skip: skip.iter().copied().collect() },
            Self::Body => CacheQuery::Body,
            Self::Vertex { at } => CacheQuery::Vertex { at: *at },
            Self::Iso { at, dir, on } => CacheQuery::Iso { at: *at, dir: (*dir).to_string(), on: *on },
            Self::Spun { origin, dir } => CacheQuery::Spun { origin: *origin, dir: *dir },
            Self::Intersection { a, b } => CacheQuery::Intersection { a: *a, b: *b },
            Self::NamedEdge { index, near } => CacheQuery::NamedEdge { index: *index, near: *near },
            Self::NamedFace { index, at, skip } => CacheQuery::NamedFace { index: *index, at: *at, skip: skip.iter().copied().collect() },
            Self::FaceIndices { indices, skip } => CacheQuery::FaceIndices { indices: indices.to_vec(), skip: skip.iter().copied().collect() },
            Self::FaceOffset { at, edge, distance, tolerance } => {
                CacheQuery::FaceOffset { at: *at, edge: *edge, distance: *distance, tolerance: *tolerance }
            }
            Self::Sampled { face, by_name } => CacheQuery::Sampled { face: *face, by_name: *by_name },
        }
    }
}

struct CacheLookup<'a> {
    plane: [[u64; 3]; 3],
    kind: CacheKind,
    /// An Include link that keeps its source in 3D space reads geometry the same source gives a
    /// planar link otherwise, so the two are not one cache entry (#27440).
    in_space: bool,
    /// A newly linked flat-shaded mesh section uses [`ChainFit::Scan`], while one saved before
    /// keeps the older fit so downstream features still follow edits (#34018).
    scan_fit: bool,
    first: &'a crate::ModelBody,
    second: Option<&'a crate::ModelBody>,
    query: CacheQueryRef<'a>,
}

impl CacheLookup<'_> {
    fn hash_value(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.plane.hash(&mut h);
        self.kind.hash(&mut h);
        self.in_space.hash(&mut h);
        self.scan_fit.hash(&mut h);
        hash_body(self.first, &mut h);
        self.second.is_some().hash(&mut h);
        if let Some(second) = self.second {
            hash_body(second, &mut h);
        }
        self.query.hash_into(&mut h);
        h.finish()
    }

    fn to_owned_key(&self) -> CacheKey {
        CacheKey {
            plane: self.plane,
            kind: self.kind,
            in_space: self.in_space,
            scan_fit: self.scan_fit,
            first: BodyIdentity::of(self.first),
            second: self.second.map(BodyIdentity::of),
            query: self.query.to_owned_query(),
        }
    }
}

struct CacheKey {
    plane: [[u64; 3]; 3],
    kind: CacheKind,
    in_space: bool,
    scan_fit: bool,
    first: BodyIdentity,
    second: Option<BodyIdentity>,
    query: CacheQuery,
}

impl CacheKey {
    fn is_alive(&self) -> bool {
        self.first.is_alive() && self.second.as_ref().is_none_or(BodyIdentity::is_alive)
    }

    fn matches(&self, lookup: &CacheLookup<'_>) -> bool {
        self.plane == lookup.plane
            && self.kind == lookup.kind
            && self.in_space == lookup.in_space
            && self.scan_fit == lookup.scan_fit
            && self.query.matches(&lookup.query)
            && self.first.matches(lookup.first)
            && match (&self.second, lookup.second) {
                (Some(stored), Some(live)) => stored.matches(live),
                (None, None) => true,
                _ => false,
            }
    }
}

fn resolved_bytes(value: &Resolved) -> usize {
    let geom = value.geom.capacity().saturating_mul(std::mem::size_of::<LinkGeom>()).saturating_add(
        value
            .geom
            .iter()
            .map(|g| match g {
                LinkGeom::Spline { pts, nurbs, .. } => {
                    pts.capacity().saturating_mul(std::mem::size_of::<Vec2>()).saturating_add(nurbs.as_ref().map_or(0, |n| {
                        n.knots
                            .capacity()
                            .saturating_mul(std::mem::size_of::<f64>())
                            .saturating_add(n.weights.capacity().saturating_mul(std::mem::size_of::<f64>()))
                    }))
                }
                _ => 0,
            })
            .sum::<usize>(),
    );
    let wires = value
        .wires
        .capacity()
        .saturating_mul(std::mem::size_of::<Vec<Vec3>>())
        .saturating_add(value.wires.iter().map(|w| w.capacity().saturating_mul(std::mem::size_of::<Vec3>())).sum::<usize>());
    let exact = value.exact.capacity().saturating_mul(std::mem::size_of::<Vec<WireCurve>>()).saturating_add(
        value
            .exact
            .iter()
            .map(|list| {
                list.capacity()
                    .saturating_mul(std::mem::size_of::<WireCurve>())
                    .saturating_add(list.iter().map(|wc| crate::kernel::record_curve_heap_bytes(&wc.curve)).sum::<usize>())
            })
            .sum::<usize>(),
    );
    let edge_names = value
        .edge_names
        .capacity()
        .saturating_mul(std::mem::size_of::<String>())
        .saturating_add(value.edge_names.iter().map(String::capacity).sum::<usize>());
    geom.saturating_add(wires).saturating_add(exact).saturating_add(edge_names)
}

struct CacheNode {
    hash: u64,
    key: CacheKey,
    value: Resolved,
    bytes: usize,
    prev: Option<usize>,
    next: Option<usize>,
}

struct ProjectionCache {
    buckets: std::collections::HashMap<u64, Vec<usize>>,
    nodes: Vec<Option<CacheNode>>,
    free: Vec<usize>,
    live: usize,
    bytes: usize,
    max_entries: usize,
    max_bytes: usize,
    head: Option<usize>,
    tail: Option<usize>,
}

impl Default for ProjectionCache {
    fn default() -> Self {
        Self::with_limits(CACHE_SIZE, CACHE_BYTES)
    }
}

impl ProjectionCache {
    fn with_limits(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            buckets: std::collections::HashMap::new(),
            nodes: Vec::new(),
            free: Vec::new(),
            live: 0,
            bytes: 0,
            max_entries,
            max_bytes,
            head: None,
            tail: None,
        }
    }

    fn find(&self, hash: u64, lookup: &CacheLookup<'_>) -> Option<usize> {
        self.buckets
            .get(&hash)?
            .iter()
            .copied()
            .find(|&idx| self.nodes.get(idx).and_then(Option::as_ref).is_some_and(|node| node.key.matches(lookup)))
    }

    fn remove_slot(&mut self, idx: usize) {
        self.detach(idx);
        let Some(node) = self.nodes.get_mut(idx).and_then(Option::take) else {
            return;
        };
        self.live = self.live.saturating_sub(1);
        self.bytes = self.bytes.saturating_sub(node.bytes);
        if let std::collections::hash_map::Entry::Occupied(mut entry) = self.buckets.entry(node.hash) {
            entry.get_mut().retain(|&slot| slot != idx);
            if entry.get().is_empty() {
                entry.remove();
            }
        }
        self.free.push(idx);
    }

    fn prune_dead_in_bucket(&mut self, hash: u64) {
        let Some(slots) = self.buckets.get(&hash) else {
            return;
        };
        let dead: Vec<usize> =
            slots.iter().copied().filter(|&idx| self.nodes.get(idx).and_then(Option::as_ref).is_some_and(|node| !node.key.is_alive())).collect();
        for idx in dead {
            self.remove_slot(idx);
        }
    }

    fn prune_dead(&mut self) {
        let dead: Vec<usize> =
            self.nodes.iter().enumerate().filter_map(|(idx, slot)| slot.as_ref().is_some_and(|node| !node.key.is_alive()).then_some(idx)).collect();
        for idx in dead {
            self.remove_slot(idx);
        }
    }

    fn get(&mut self, lookup: &CacheLookup<'_>) -> Option<Resolved> {
        let hash = lookup.hash_value();
        let Some(idx) = self.find(hash, lookup) else {
            self.prune_dead_in_bucket(hash);
            return None;
        };
        self.move_to_front(idx);
        self.nodes.get(idx).and_then(Option::as_ref).map(|node| node.value.clone())
    }

    fn insert(&mut self, lookup: &CacheLookup<'_>, value: Resolved) {
        let entry_bytes = resolved_bytes(&value).saturating_add(std::mem::size_of::<CacheNode>());
        let hash = lookup.hash_value();
        if let Some(idx) = self.find(hash, lookup) {
            if entry_bytes > self.max_bytes {
                self.remove_slot(idx);
                return;
            }
            if let Some(node) = self.nodes.get_mut(idx).and_then(Option::as_mut) {
                self.bytes = self.bytes.saturating_sub(node.bytes).saturating_add(entry_bytes);
                node.bytes = entry_bytes;
                node.value = value;
            }
            self.move_to_front(idx);
            if self.bytes > self.max_bytes {
                self.prune_dead();
                while self.bytes > self.max_bytes {
                    let Some(victim) = self.tail else { break };
                    if victim == idx {
                        break;
                    }
                    self.remove_slot(victim);
                }
            }
            return;
        }
        if self.max_entries == 0 || entry_bytes > self.max_bytes {
            return;
        }
        if self.live >= self.max_entries || self.bytes.saturating_add(entry_bytes) > self.max_bytes {
            self.prune_dead();
            while self.live >= self.max_entries || self.bytes.saturating_add(entry_bytes) > self.max_bytes {
                let Some(victim) = self.tail else { break };
                self.remove_slot(victim);
            }
        }
        let key = lookup.to_owned_key();
        let node = CacheNode { hash, key, value, bytes: entry_bytes, prev: None, next: None };
        let idx = if let Some(slot) = self.free.pop() {
            if let Some(entry) = self.nodes.get_mut(slot) {
                *entry = Some(node);
            }
            slot
        } else {
            let idx = self.nodes.len();
            self.nodes.push(Some(node));
            idx
        };
        self.live += 1;
        self.bytes = self.bytes.saturating_add(entry_bytes);
        self.push_front(idx);
        self.buckets.entry(hash).or_default().push(idx);
    }

    fn move_to_front(&mut self, idx: usize) {
        if self.head == Some(idx) {
            return;
        }
        self.detach(idx);
        self.push_front(idx);
    }

    fn detach(&mut self, idx: usize) {
        let Some((prev, next)) = self.nodes.get_mut(idx).and_then(Option::as_mut).map(|n| (n.prev.take(), n.next.take())) else {
            return;
        };
        match prev {
            Some(p) => {
                if let Some(node) = self.nodes.get_mut(p).and_then(Option::as_mut) {
                    node.next = next;
                }
            }
            None => self.head = next,
        }
        match next {
            Some(n) => {
                if let Some(node) = self.nodes.get_mut(n).and_then(Option::as_mut) {
                    node.prev = prev;
                }
            }
            None => self.tail = prev,
        }
    }

    fn push_front(&mut self, idx: usize) {
        let old_head = self.head;
        if let Some(node) = self.nodes.get_mut(idx).and_then(Option::as_mut) {
            node.prev = None;
            node.next = old_head;
        }
        match old_head {
            Some(h) => {
                if let Some(node) = self.nodes.get_mut(h).and_then(Option::as_mut) {
                    node.prev = Some(idx);
                }
            }
            None => self.tail = Some(idx),
        }
        self.head = Some(idx);
    }
}

fn cache_get(lookup: &CacheLookup<'_>) -> Option<Resolved> {
    #[cfg(test)]
    if cache_test_hooks::bypassed() {
        cache_test_hooks::note_miss();
        return None;
    }
    let hit = CACHE.lock().ok().and_then(|mut cache| cache.get(lookup));
    #[cfg(test)]
    if hit.is_some() {
        cache_test_hooks::note_hit();
    } else {
        cache_test_hooks::note_miss();
    }
    hit
}

fn cache_insert(lookup: &CacheLookup<'_>, value: Resolved) {
    #[cfg(test)]
    if cache_test_hooks::bypassed() {
        return;
    }
    if let Ok(mut cache) = CACHE.lock() {
        cache.insert(lookup, value);
    }
}

fn intersection_side<'a>(st: &'a ModelState, src: &LinkSource, on: Option<usize>) -> Option<(&'a crate::ModelBody, CachedSide)> {
    match src {
        LinkSource::Body { body } => Some((st.body(body)?, CachedSide::Body)),
        LinkSource::Face { body, at } => Some((st.body(body)?, CachedSide::Face { at: vec3_bits(*at), on })),
        _ => None,
    }
}

/// Build an O(1) body-scoped cache lookup for `src` when every referenced body exists by name in
/// `st`. Sources that depend on sketches/datums or fall back to searching across all bodies skip
/// caching without tessellating unrelated bodies.
fn cache_lookup<'a>(
    st: &'a ModelState,
    plane: &Plane,
    kind: LinkKind,
    in_space: bool,
    scan_fit: bool,
    src: &'a LinkSource,
    skip: &'a std::collections::BTreeSet<usize>,
    on_faces: [Option<usize>; 2],
) -> Option<CacheLookup<'a>> {
    let (first, second, query) = match src {
        LinkSource::Edge { body, at } => (st.body(body)?, None, CacheQueryRef::Edge { at: vec3_bits(*at) }),
        LinkSource::Face { body, at } => (st.body(body)?, None, CacheQueryRef::Face { at: vec3_bits(*at), skip }),
        LinkSource::Body { body } => (st.body(body)?, None, CacheQueryRef::Body),
        LinkSource::Vertex { body, at } => (st.body(body)?, None, CacheQueryRef::Vertex { at: vec3_bits(*at) }),
        LinkSource::Iso { body, at, dir } => (st.body(body)?, None, CacheQueryRef::Iso { at: vec3_bits(*at), dir: dir.as_str(), on: on_faces[0] }),
        LinkSource::Spun { body, origin, dir } => (st.body(body)?, None, CacheQueryRef::Spun { origin: vec3_bits(*origin), dir: vec3_bits(*dir) }),
        // An intersection with a sketch curve (#11048) changes with that sketch, not with body identity.
        LinkSource::Intersection { a, b } => {
            let (first, side_a) = intersection_side(st, a, on_faces[0])?;
            let (second, side_b) = intersection_side(st, b, on_faces[1])?;
            (first, Some(second), CacheQueryRef::Intersection { a: side_a, b: side_b })
        }
        // An offset from a sketch curve changes with that sketch; one from an edge of the face's
        // own body changes only with that body. Flip is refused from an edge: never cached, so the
        // refusal is not hidden by an unflipped offset's cached curves.
        LinkSource::FaceOffset { body, at, from, distance, tolerance, flip, .. } => {
            let LinkSource::Edge { body: of, at: edge } = from.as_ref() else { return None };
            if *flip || (!of.is_empty() && of != body) {
                return None;
            }
            let query = CacheQueryRef::FaceOffset {
                at: vec3_bits(*at),
                edge: vec3_bits(*edge),
                distance: distance.to_bits(),
                tolerance: tolerance.map(f64::to_bits),
            };
            (st.body(body)?, None, query)
        }
        _ => return None,
    };
    let scan_fit = scan_fit && kind == LinkKind::Intersect && shaded_flat(first);
    Some(CacheLookup { plane: plane_bits(plane), kind: kind.into(), in_space, scan_fit, first, second, query })
}

/// Resolve a link source against the model state before the sketch.
pub fn resolve(doc: &Document, vals: &BTreeMap<String, Value>, st: &ModelState, plane: &Plane, kind: LinkKind, src: &LinkSource) -> Result<Resolved> {
    resolve_at(doc, vals, st, plane, kind, src, None)
}

/// [`resolve`] for a sketch evaluated in `frame`: its author component and that component's
/// world placement, including the author path of a face-attached sketch. A construction point
/// is kept in its own component's frame and is brought into this one (#12075); without a frame
/// it is taken in the root's.
pub fn resolve_at(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    st: &ModelState,
    plane: &Plane,
    kind: LinkKind,
    src: &LinkSource,
    frame: Option<&(u64, crate::Mat)>,
) -> Result<Resolved> {
    resolve_at_fit(doc, vals, st, plane, kind, src, frame, true)
}

/// [`resolve_at`] choosing whether a flat-shaded mesh section uses [`ChainFit::Scan`] (`scan_fit`).
#[allow(clippy::too_many_arguments)]
pub fn resolve_at_fit(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    st: &ModelState,
    plane: &Plane,
    kind: LinkKind,
    src: &LinkSource,
    frame: Option<&(u64, crate::Mat)>,
    scan_fit: bool,
) -> Result<Resolved> {
    resolve_omitting_in_space(doc, vals, st, plane, kind, src, frame, &std::collections::BTreeSet::new(), false, scan_fit, true, [None; 2])
}

/// [`resolve_at`] leaving out the face edges `skip` (indices in the source body's mesh): the
/// members deleted from a face link ([`omitted_edges`]).
#[allow(clippy::too_many_arguments)]
pub fn resolve_omitting(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    st: &ModelState,
    plane: &Plane,
    kind: LinkKind,
    src: &LinkSource,
    frame: Option<&(u64, crate::Mat)>,
    skip: &std::collections::BTreeSet<usize>,
) -> Result<Resolved> {
    resolve_omitting_in_space(doc, vals, st, plane, kind, src, frame, skip, false, true, true, [None; 2])
}

/// [`resolve_omitting`] for a link that keeps its source in 3D space (`in_space`): an Include
/// link that already owns 3D wires stays 3D wherever its source goes, so a point a joint carries
/// onto the sketch plane keeps its wire and its id (#27440). The source is read again at where it
/// is now, so the wire moves with it. `scan_fit`: whether a flat-shaded mesh section uses
/// [`ChainFit::Scan`] (`true` for newly linked sections, `Link::scan_fit` on refresh). `on_faces`:
/// the face of its body a curve made on one face ([`LinkSource::on_one_face`]) lies on, with the
/// source's point on it, or the face of each side of an intersection curve ([`LinkSource::sides`]);
/// without it the face is the one nearest the point.
#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve_omitting_in_space(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    st: &ModelState,
    plane: &Plane,
    kind: LinkKind,
    src: &LinkSource,
    frame: Option<&(u64, crate::Mat)>,
    skip: &std::collections::BTreeSet<usize>,
    in_space: bool,
    scan_fit: bool,
    closed_control_spline: bool,
    on_faces: [Option<usize>; 2],
) -> Result<Resolved> {
    let lookup = cache_lookup(st, plane, kind, in_space, scan_fit, src, skip, on_faces);
    if let Some(lookup) = &lookup
        && let Some(hit) = cache_get(lookup)
    {
        return Ok(hit);
    }
    let r = resolve_uncached(doc, vals, st, plane, kind, src, frame, skip, in_space, scan_fit, closed_control_spline, on_faces)?;
    if let Some(lookup) = &lookup {
        cache_insert(lookup, r.clone());
    }
    Ok(r)
}

#[allow(clippy::too_many_arguments)]
fn resolve_uncached(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    st: &ModelState,
    plane: &Plane,
    kind: LinkKind,
    src: &LinkSource,
    frame: Option<&(u64, crate::Mat)>,
    skip: &std::collections::BTreeSet<usize>,
    in_space: bool,
    scan_fit: bool,
    closed_control_spline: bool,
    on_faces: [Option<usize>; 2],
) -> Result<Resolved> {
    let lost = |what: &str| DocError::Invalid(format!("{what} no longer exists"));
    let (on_face, mut side_faces) = (on_faces[0], [None; 2]);
    let mut section_mesh_faces = 0;
    let mut used_scan_fit = false;
    let mut used_closed_control_spline = false;
    let mut moved = false;
    let mut face_index = None;
    let mut edge_index = None;
    let mut vertex_index = None;
    let mut edge_names = Vec::new();
    let mut cut_at_edge = false;
    let mut source = src.clone();
    let mut wires: Vec<Vec<Vec3>> = Vec::new();
    let mut exact: Vec<Vec<WireCurve>> = Vec::new();
    let geom = match src {
        LinkSource::Edge { body, at } => {
            let (bi, mesh) = body_mesh(st, body, *at)?;
            let (e, q, d) = nearest_edge(&mesh, *at).ok_or_else(|| lost("the edge"))?;
            let size = mesh.bounds().diagonal().max(1e-9);
            if d > size * 0.25 {
                return Err(lost("the edge"));
            }
            moved = d > (size * 2e-3).max(1e-3);
            let name = st.bodies.get(bi).map(|b| b.name.clone()).unwrap_or_else(|| body.clone());
            // The mesh found the edge; a solid's own curve has the point the link keeps (#41339).
            let solid = st.bodies.get(bi).filter(|b| !b.body.is_mesh());
            let at = solid.map(|b| point_on_edge(b, e, *at)).transpose()?.flatten().unwrap_or(q);
            source = LinkSource::Edge { body: name, at };
            edge_index = Some(e);
            // One edge per call: no budget to share, and a fresh one per link would reset per edge. `&mut 0`
            // reads no net over 4096 controls, exactly as before the cap rose.
            let planar = || match st.bodies.get(bi) {
                Some(b) => Ok(exact_edges_within(b, plane, &[e], &mut 0)?.pop().flatten()),
                None => Ok(None),
            };
            let section = || match st.bodies.get(bi) {
                Some(b) => edge_section(b, e, plane),
                None => Err(lost("the edge")),
            };
            // Only a solid's 3D wire is drawn by points, the ones a rebuild gives it.
            let own = solid.filter(|_| kind == LinkKind::Include).and_then(|b| edge_wire_points(b, e));
            let pts = own.unwrap_or_else(|| mesh.edges.get(e).cloned().unwrap_or_default());
            edge_geom(plane, kind, in_space, planar, section, (pts, || edge_curves(st.bodies.get(bi), e)), &mut wires, &mut exact)?
        }
        LinkSource::Face { body, at } => {
            let (bi, mesh) = body_mesh(st, body, *at)?;
            let (f, q, d) = nearest_face(&mesh, *at).ok_or_else(|| lost("the face"))?;
            face_index = Some(usize::try_from(f).map_err(|_| DocError::Invalid("face index exceeds platform limit".into()))?);
            let size = mesh.bounds().diagonal().max(1e-9);
            if d > size * 0.25 {
                return Err(lost("the face"));
            }
            moved = d > (size * 2e-3).max(1e-3);
            let name = st.bodies.get(bi).map(|b| b.name.clone()).unwrap_or_else(|| body.clone());
            source = LinkSource::Face { body: name, at: q };
            match kind {
                LinkKind::Intersect => match st.bodies.get(bi).map(|b| exact_face_section(b, plane, f)).transpose()?.flatten() {
                    Some(exact) => exact,
                    None => {
                        section_mesh_faces = usize::from(st.bodies.get(bi).is_some_and(|b| !b.body.is_mesh()));
                        let flat = st.bodies.get(bi).is_some_and(shaded_flat);
                        used_scan_fit = flat && scan_fit;
                        section(plane, &mesh, Some(f), flat, scan_fit)
                    }
                },
                _ => {
                    let target = st.bodies.get(bi).ok_or_else(|| lost("the projection body"))?;
                    // A mesh body is one face with no edges: the flat patch of triangles picked,
                    // traced (#13464).
                    if target.body.is_mesh() {
                        let outlines = crate::project3d::flat_outline(&mesh, q);
                        if kind == LinkKind::Include && (in_space || outlines.iter().any(|outline| outline.len() >= 2 && off_plane(plane, outline))) {
                            for outline in outlines.into_iter().filter(|outline| outline.len() >= 2) {
                                wires.push(outline);
                                exact.push(Vec::new());
                            }
                            Vec::new()
                        } else {
                            outlines.iter().flat_map(|outline| fit_mesh_outline(plane, outline)).collect()
                        }
                    } else {
                        // Members deleted from the projection stay out by their source edge.
                        let edges: Vec<usize> = projection_face_edges(target, &mesh, f, plane)?.into_iter().filter(|e| !skip.contains(e)).collect();
                        if kind == LinkKind::Include
                            && let Some((face_wires, face_exact)) = include_face_edges(target, &mesh, &edges, plane, in_space)
                        {
                            wires.extend(face_wires);
                            exact.extend(face_exact);
                            Vec::new()
                        } else {
                            let (g, names) = projected_edges_named(target, &mesh, plane, &edges)?;
                            let (g, names) = closed_by_silhouettes(target, plane, f as usize, g, names);
                            let before = g.len();
                            let g = if certified_planar_construction(target, f as usize) { merge_family_lines(g)? } else { g };
                            edge_names = names_kept(names, before, &g);
                            g
                        }
                    }
                }
            }
        }
        LinkSource::Body { body } => {
            let b = st.body(body).ok_or_else(|| lost(&format!("body {body}")))?;
            match kind {
                LinkKind::Intersect => {
                    let (geometry, fallback_faces) = body_section(b, plane, || b.mesh(), scan_fit)?;
                    section_mesh_faces = fallback_faces;
                    used_scan_fit = scan_fit && shaded_flat(b);
                    geometry
                }
                _ => {
                    let mesh = b.mesh();
                    match exact_silhouette(b, plane) {
                        Some(g) if !g.is_empty() => g,
                        _ => silhouette(plane, &mesh, Some(&b.body)),
                    }
                }
            }
        }
        LinkSource::FeatureBodies { feature } => {
            let src_feat = doc.feature(*feature).ok_or_else(|| lost(&format!("feature #{feature}")))?;
            if src_feat.suppressed {
                return Err(lost(&format!("suppressed feature {}", src_feat.name)));
            }
            let names: Vec<String> = st.feature_body_names(*feature).into_iter().map(str::to_string).collect();
            if names.is_empty() {
                return Err(lost(&format!("bodies of {}", src_feat.name)));
            }
            let mut all_geom = Vec::new();
            for name in &names {
                let Some(b) = st.body(name) else { continue };
                match kind {
                    LinkKind::Intersect => {
                        let (geometry, fallback_faces) = body_section(b, plane, || b.mesh(), scan_fit)?;
                        section_mesh_faces += fallback_faces;
                        used_scan_fit |= scan_fit && shaded_flat(b);
                        all_geom.extend(geometry);
                    }
                    _ => {
                        let mesh = b.mesh();
                        let g = match exact_silhouette(b, plane) {
                            Some(g) if !g.is_empty() => g,
                            _ => silhouette(plane, &mesh, Some(&b.body)),
                        };
                        all_geom.extend(g);
                    }
                }
            }
            all_geom
        }
        LinkSource::Vertex { body, at } => {
            let (bi, mesh) = body_mesh(st, body, *at)?;
            let size = mesh.bounds().diagonal().max(1e-9);
            let v = mesh
                .edges
                .iter()
                .flat_map(|e| [e.first().copied(), e.last().copied()])
                .flatten()
                .min_by(|a, b| a.dist(*at).total_cmp(&b.dist(*at)))
                .ok_or_else(|| lost("the vertex"))?;
            let d = v.dist(*at);
            if d > size * 0.25 {
                return Err(lost("the vertex"));
            }
            moved = d > (size * 2e-3).max(1e-3);
            let body_ref = st.bodies.get(bi);
            vertex_index = body_ref.and_then(|b| crate::naming::vertex_index_at(b, v));
            let name = body_ref.map(|b| b.name.clone()).unwrap_or_else(|| body.clone());
            source = LinkSource::Vertex { body: name, at: v };
            include_point(plane, kind, v, in_space, &mut wires, &mut exact)
        }
        // A drawing view's sketch resolves its view edges itself, on the state its view draws.
        LinkSource::ViewEdge { .. } => return Err(DocError::Invalid("a view edge is projected only in its drawing view's sketch".into())),
        LinkSource::SketchCurve { sketch, curve } => {
            let ss = st.sketch(*sketch).ok_or_else(|| lost(&format!("sketch {sketch}")))?;
            if let Some(ci) = ss.sketch.curve_index(curve) {
                match kind {
                    LinkKind::Intersect => {
                        let curves = sketch_curves(ss, ci);
                        let pieces: Vec<_> = curves.iter().map(|piece| (&piece.curve, piece.interval)).collect();
                        let hits = solidcraft_kernel::curves::piece_plane_crossings(&pieces, plane).map_err(|e| DocError::Invalid(e.to_string()))?;
                        hits.into_iter().map(LinkGeom::Point).collect()
                    }
                    LinkKind::Include => {
                        let pts: Vec<Vec3> = ss.sketch.polyline(ci).iter().map(|p| ss.plane.to_world(*p)).collect();
                        if in_space || off_plane(plane, &pts) {
                            wires.push(pts);
                            exact.push(sketch_curves(ss, ci));
                            Vec::new()
                        } else {
                            used_closed_control_spline = closed_control_spline
                                && matches!(ss.sketch.curves.get(ci).map(|c| &c.kind), Some(CurveKind::Spline { control: true, periodic: true, .. }));
                            project_sketch_curve(&ss.sketch, &ss.plane, ci, plane, closed_control_spline)?
                        }
                    }
                    _ => {
                        used_closed_control_spline = closed_control_spline
                            && matches!(ss.sketch.curves.get(ci).map(|c| &c.kind), Some(CurveKind::Spline { control: true, periodic: true, .. }));
                        project_sketch_curve(&ss.sketch, &ss.plane, ci, plane, closed_control_spline)?
                    }
                }
            } else if let Some(wire) = ss.sketch.wire_index(curve).and_then(|wi| ss.sketch.wires.get(wi)) {
                match kind {
                    LinkKind::Intersect => {
                        if let [p] = wire.pts.as_slice() {
                            if off_plane(plane, &wire.pts) { Vec::new() } else { vec![LinkGeom::Point(plane.to_local(*p))] }
                        } else {
                            let curves = wire_exact_curves(wire)?;
                            if !curves.is_empty() {
                                let pieces: Vec<_> = curves.iter().map(|piece| (&piece.curve, piece.interval)).collect();
                                let hits =
                                    solidcraft_kernel::curves::piece_plane_crossings(&pieces, plane).map_err(|e| DocError::Invalid(e.to_string()))?;
                                hits.into_iter().map(LinkGeom::Point).collect()
                            } else {
                                section_of_polyline(plane, &wire.pts)
                            }
                        }
                    }
                    LinkKind::Include => {
                        if let [p] = wire.pts.as_slice() {
                            include_point(plane, kind, *p, in_space, &mut wires, &mut exact)
                        } else if in_space || off_plane(plane, &wire.pts) {
                            wires.push(wire.pts.clone());
                            exact.push(wire_exact_curves(wire)?);
                            Vec::new()
                        } else {
                            project_sketch_wire(wire, plane)?
                        }
                    }
                    _ => project_sketch_wire(wire, plane)?,
                }
            } else {
                return Err(lost(&format!("sketch curve {curve}")));
            }
        }
        LinkSource::OnSurface { sketch, curve, body, at, direction, past_edge, whole, fitted_turns } => {
            let ss = st.sketch(*sketch).ok_or_else(|| lost(&format!("sketch {sketch}")))?;
            // The curve: a curve of the sketch's plane, or a 3D curve of the sketch (its exact
            // pieces in space), each as path spans, with its points for a mesh's face.
            let (path, pts, in_space) = if let Some(ci) = ss.sketch.curve_index(curve) {
                let segs = ss.sketch.exact_segs(ci).unwrap_or_else(|| ss.sketch.segs(ci));
                let path: Vec<crate::kernel::PathSeg> = segs.iter().map(|s| crate::kernel::PathSeg::of_sketch(&ss.plane, s)).collect();
                (path, ss.sketch.polyline(ci).iter().map(|p| ss.plane.to_world(*p)).collect::<Vec<Vec3>>(), false)
            } else if let Some(wire) = ss.sketch.wire_index(curve).and_then(|wi| ss.sketch.wires.get(wi)) {
                let mut path = Vec::new();
                for piece in wire_exact_curves(wire)? {
                    path.extend(crate::kernel::curve_path(&piece.curve, piece.interval)?);
                }
                (path, wire.pts.clone(), true)
            } else {
                return Err(lost(&format!("sketch curve {curve}")));
            };
            let (bi, mesh) = body_mesh(st, body, *at)?;
            let (f, q, d) = match on_face {
                Some(face) => (u32::try_from(face).map_err(|_| lost("the face"))?, *at, 0.0),
                None => nearest_face(&mesh, *at).ok_or_else(|| lost("the face"))?,
            };
            let size = mesh.bounds().diagonal().max(1e-9);
            if d > size * 0.25 {
                return Err(lost("the face"));
            }
            // The kernel takes the exact face at the point. Near an edge the display mesh's can be
            // the one beside it: then neither is told to the link, which stays with its point.
            face_index = on_face.or_else(|| {
                let (_, exact) = st.bodies.get(bi).filter(|b| !b.body.is_mesh())?.body.nearest_face(q)?;
                (u32::try_from(exact) == Ok(f)).then_some(exact)
            });
            let name = st.bodies.get(bi).map(|b| b.name.clone()).unwrap_or_else(|| body.clone());
            source = LinkSource::OnSurface {
                sketch: *sketch,
                curve: curve.clone(),
                body: name,
                at: q,
                direction: *direction,
                past_edge: *past_edge,
                whole: *whole,
                fitted_turns: *fitted_turns,
            };
            // Along the normal of the sketch holding the link, or of the curve's own sketch; or
            // none, square to the face.
            let along = match direction {
                SurfaceDirection::Sketch => Some(plane.normal()),
                // A 3D curve is drawn in no plane: there is no normal of its own to go along.
                SurfaceDirection::Curve if in_space => {
                    return Err(DocError::Invalid(format!(
                        "3D curve {curve} has no sketch plane to project along; use direction sketch or face_normal"
                    )));
                }
                SurfaceDirection::Curve => Some(ss.plane.normal()),
                SurfaceDirection::FaceNormal => None,
                SurfaceDirection::X => Some(Vec3::X),
                SurfaceDirection::Y => Some(Vec3::Y),
                SurfaceDirection::Z => Some(Vec3::Z),
            };
            let target = st.bodies.get(bi).filter(|b| !b.body.is_mesh());
            if target.is_some() && path.is_empty() {
                return Err(DocError::Invalid(format!(
                    "3D curve {curve} has no exact curve to project (a point, or a curve known only by its points)"
                )));
            }
            match (target, along) {
                // A solid's face: SMLib's projection of the curve itself.
                (Some(target), Some(along)) => {
                    let turns_told = match (*whole, *fitted_turns) {
                        (true, _) => TurnsTold::None,
                        (false, true) => TurnsTold::OnTheFit,
                        (false, false) => TurnsTold::WithTheSource,
                    };
                    (wires, exact, cut_at_edge) =
                        projected_wires(target, f, q, &path, (!in_space).then_some(&ss.plane), along, size, *past_edge, turns_told)?;
                }
                // Square to a solid's face: SMLib's drop of the curve onto its surface.
                (Some(target), None) => {
                    (wires, exact) = dropped_wires(target, f, q, &path, size)?;
                }
                // A mesh body has only its triangles: the curve projected onto them.
                (None, Some(along)) => {
                    wires = crate::project3d::onto_face(&mesh, f, &pts, along);
                    exact = vec![Vec::new(); wires.len()];
                }
                (None, None) => {
                    return Err(DocError::Invalid(
                        "projecting along the face's normal needs a face of a solid or a surface; a mesh body has no exact surface".into(),
                    ));
                }
            }
            Vec::new()
        }
        LinkSource::Intersection { a, b } => {
            // Where the bodies, faces or other sketches' curves meet, as the edges SMLib's imprint
            // of one by the other makes: each its exact record curve, its points at the display
            // tolerance.
            let (curves, on) = crate::project3d::meeting(st, [a, b], on_faces)?;
            for (pts, curves) in curves {
                wires.push(pts);
                exact.push(curves);
            }
            for ((side, on), face) in source.sides_mut().into_iter().flatten().zip(on).zip(&mut side_faces) {
                let (LinkSource::Face { body, .. }, Some((name, index))) = (side, on) else { continue };
                // A pick that names no body is on the one it was found on.
                if body.is_empty() {
                    *body = name;
                }
                *face = Some(index);
            }
            Vec::new()
        }
        LinkSource::Iso { body, at, dir } => {
            let (bi, mesh) = body_mesh(st, body, *at)?;
            let target = st.bodies.get(bi).ok_or_else(|| lost("the body"))?;
            let size = target.body.size().max(1e-9);
            let (f, q, d) = if let Some(face) = on_face {
                let q = target.body.point_lies_on_face(face, *at, size * 0.25)?.unwrap_or(*at);
                (u32::try_from(face).map_err(|_| lost("the face"))?, q, 0.0)
            } else if target.body.is_mesh() {
                nearest_face(&mesh, *at).ok_or_else(|| lost("the face"))?
            } else {
                let exact = target.body.face_within(*at, size * 0.25).and_then(|face| match face {
                    Some(face) => Ok(target.body.point_lies_on_face(face, *at, size * 0.25)?.map(|q| (face, q))),
                    None => Ok(None),
                });
                match exact {
                    Ok(Some((face, q))) => (u32::try_from(face).map_err(|_| lost("the face"))?, q, 0.0),
                    Ok(None) => return Err(lost("the face")),
                    // A stop is the user's: it ends the Intersect.
                    Err(e @ solidcraft_kernel::api::KernelError::Stopped(_)) => return Err(e.into()),
                    // Any other kernel error picks the face from the display mesh, as main did;
                    // its curve below still comes from the exact face.
                    Err(_) => nearest_face(&mesh, *at).ok_or_else(|| lost("the face"))?,
                }
            };
            if d > size * 0.25 {
                return Err(lost("the face"));
            }
            let name = st.bodies.get(bi).map(|b| b.name.clone()).unwrap_or_else(|| body.clone());
            source = LinkSource::Iso { body: name, at: q, dir: dir.clone() };
            match st.bodies.get(bi).filter(|b| !b.body.is_mesh()) {
                Some(target) => {
                    let face = usize::try_from(f).map_err(|_| DocError::Invalid("face index exceeds platform limit".into()))?;
                    face_index = Some(face);
                    let curves = match dir.trim().to_ascii_lowercase().as_str() {
                        // Along the face's own parameter: the surface's isoparametric curve.
                        "u" => crate::kernel::iso_curves(&target.body, face, q, true)?,
                        "v" => crate::kernel::iso_curves(&target.body, face, q, false)?,
                        // Along a direction: the face cut by the plane through the point that
                        // holds the face's normal there and the direction.
                        other => {
                            let v: Vec<f64> = other.split([',', ' ']).filter_map(|x| x.trim().parse().ok()).collect();
                            let [x, y, z] = v[..] else { return Err(DocError::Invalid(format!("iso direction `{dir}`"))) };
                            crate::kernel::face_section_along(&target.body, face, q, Vec3::new(x, y, z))?
                        }
                    };
                    (wires, exact) = joined_wires(curves, size * 1e-6)?;
                }
                // A mesh body has only its triangles: their section.
                None => {
                    wires = crate::project3d::iso_curve(&mesh, f, q, dir);
                    exact = vec![Vec::new(); wires.len()];
                }
            }
            Vec::new()
        }
        LinkSource::Helix { .. } => {
            let (found, size, face, _, made) = helix_on(st, src, on_face)?;
            source = found;
            face_index = Some(face);
            (wires, exact) = joined_wires(vec![(made.curve, made.interval)], size * 1e-6)?;
            Vec::new()
        }
        LinkSource::FaceOffset { .. } => {
            let (found, size, offset) = face_offset(st, src)?;
            source = found;
            (wires, exact) = joined_wires(offset.curves, size * 1e-6)?;
            Vec::new()
        }
        LinkSource::Spun { body, origin, dir } => {
            let b = st.body(body).ok_or_else(|| lost(&format!("body {body}")))?;
            crate::project3d::spun_outline(b, *origin, *dir, plane)?
        }
        LinkSource::SketchPoint { sketch, point } => {
            let ss = st.sketch(*sketch).ok_or_else(|| lost(&format!("sketch {sketch}")))?;
            let world = if let Some(pi) = ss.sketch.resolve_point(point) {
                ss.plane.to_world(ss.sketch.point(pi).unwrap_or_default())
            } else if let Some(&p) =
                ss.sketch.wire_index(point).and_then(|i| ss.sketch.wires.get(i)).filter(|w| w.pts.len() == 1).and_then(|w| w.pts.first())
            {
                p
            } else {
                return Err(lost(&format!("sketch point {point}")));
            };
            include_point(plane, kind, world, in_space, &mut wires, &mut exact)
        }
        LinkSource::Origin => include_point(plane, kind, Vec3::ZERO, in_space, &mut wires, &mut exact),
        // A construction point, by id (#12075, #28953), where the timeline so far puts it, in
        // the sketch's frame.
        LinkSource::ConstructionPoint { feature } => {
            let (author, frame) = frame.copied().unwrap_or((0, crate::IDENTITY));
            let p = crate::eval::construction_point_in(doc, st, crate::FeatureId(*feature), author, &frame)
                .map_err(|_| lost(&format!("point {}", doc.feature_label(*feature))))?;
            include_point(plane, kind, p, in_space, &mut wires, &mut exact)
        }
        LinkSource::Axis { .. } | LinkSource::ConstructionAxis { .. } => {
            let (o, d) = match src {
                // A construction axis, by id (#9324, #28953), where the timeline so far puts it, in
                // the sketch's frame.
                LinkSource::ConstructionAxis { feature } => {
                    let (author, frame_mat) = frame.copied().unwrap_or((0, crate::IDENTITY));
                    crate::eval::construction_axis_in_frame(doc, st, crate::FeatureId(*feature), author, &frame_mat)?
                }
                LinkSource::Axis { name } => origin_axis_line(doc, name, frame).map_err(|_| lost(&format!("axis {name}")))?,
                _ => return Err(lost("the axis")),
            };
            let o = plane.to_local(o);
            let d2 = Vec2::new(d.dot(plane.x), d.dot(plane.y));
            match d2.normalized() {
                Some(u) if d2.len() > 1e-9 => vec![LinkGeom::Line(o - u * AXIS_HALF, o + u * AXIS_HALF)],
                _ => vec![LinkGeom::Point(o)],
            }
        }
        LinkSource::SketchAxis { name } => {
            vec![solidcraft_sketch::sketch_axis_geom(name).ok_or_else(|| DocError::Unknown(format!("sketch axis `{name}`")))?]
        }
        LinkSource::Text { text, at, height, angle, font, style, .. } if style.path.is_none() => {
            solidcraft_sketch::text_geometry_styled(font.as_deref(), text, *at, *height, *angle, style, None)?
        }
        // Its path is a curve of its own sketch: set with the sketch (`Sketch::text_source_geometry`).
        LinkSource::Text { .. } => return Err(DocError::Invalid("a text on a path is set with its sketch".into())),
        LinkSource::Plane { .. } | LinkSource::ConstructionPlane { .. } => {
            let (pr, label) = link_plane(doc, src).ok_or_else(|| lost("the plane"))?;
            let other = doc.resolve_plane_in(vals, &pr, 0, 0, Some(st)).map_err(|_| lost(&format!("plane {label}")))?;
            // A plane of another component is in that component's frame: brought into the
            // sketch's, the trace of the two planes is where they meet (#17534).
            let other = plane_in_sketch_frame(doc, &pr, other, st, frame)?;
            plane_trace(plane, &other).into_iter().collect()
        }
    };
    if geom.is_empty() && wires.is_empty() {
        return Err(DocError::Invalid(format!("the {} projects to nothing on this sketch plane", src.describe_with(&|id| doc.feature_label(id)))));
    }
    let edge_names = names_kept(edge_names, geom.len(), &geom);
    let edge_names = if kind == LinkKind::Intersect && edge_names.is_empty() {
        match &source {
            LinkSource::Body { body } | LinkSource::Face { body, .. } => {
                st.body(body).map(|b| intersect_face_names(b, plane, &geom)).unwrap_or_default()
            }
            _ => Vec::new(),
        }
    } else {
        edge_names
    };
    Ok(Resolved {
        section_mesh_faces,
        geom: merge_split_circles(geom),
        wires,
        exact,
        source,
        moved,
        face_index,
        side_faces,
        edge_index,
        vertex_index,
        edge_names,
        scan_fit: used_scan_fit,
        closed_control_spline: used_closed_control_spline,
        cut_at_edge,
    })
}

/// An origin axis (`X`, `Y`, `Z`) or a component origin's axis by its datum key (#15086), where
/// that component now stands, in the sketch's frame: a point on it and its direction.
fn origin_axis_line(doc: &Document, name: &str, frame: Option<&(u64, crate::Mat)>) -> Result<(Vec3, Vec3)> {
    match name.to_ascii_uppercase().as_str() {
        "X" => return Ok((Vec3::ZERO, Vec3::X)),
        "Y" => return Ok((Vec3::ZERO, Vec3::Y)),
        "Z" => return Ok((Vec3::ZERO, Vec3::Z)),
        _ => {}
    }
    let datum = crate::construct::DatumRef::parse_key(name).ok_or_else(|| DocError::Unknown(format!("axis `{name}`")))?;
    let resolved = crate::construct::resolve_datum(doc, &datum)?;
    let geom = match frame {
        Some((_, frame_mat)) => {
            let inverse = crate::mat_inverse(frame_mat).ok_or_else(|| DocError::Invalid("the sketch's frame cannot be inverted".into()))?;
            resolved.placed(&inverse)
        }
        None => resolved,
    };
    match geom {
        crate::construct::ConstructGeom::Axis { origin, dir } => Ok((origin, dir)),
        _ => Err(DocError::Invalid(format!("`{name}` is not an axis"))),
    }
}

/// The plane a plane link names, with how a message names it: an origin plane by its name, a
/// construction plane by its id (#28953). Another name finds no plane.
fn link_plane(doc: &Document, src: &LinkSource) -> Option<(PlaneRef, String)> {
    match src {
        LinkSource::Plane { name } if Plane::named(name).is_some() => Some((PlaneRef::Origin { name: name.clone() }, name.clone())),
        LinkSource::ConstructionPlane { feature } => {
            Some((PlaneRef::Construction { feature: crate::FeatureId(*feature), placement: None }, doc.feature_label(*feature)))
        }
        _ => None,
    }
}

/// Whether `src` is a plane with no line on the sketch plane `plane`: one parallel to it, the
/// sketch's own plane among them, which [`resolve_at`] refuses as projecting to nothing (#34442).
/// False for any other source and for a plane that does not resolve (its resolve says why).
pub fn plane_has_no_trace(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    st: &ModelState,
    plane: &Plane,
    src: &LinkSource,
    frame: Option<&(u64, crate::Mat)>,
) -> bool {
    let Some((pr, _)) = link_plane(doc, src) else { return false };
    let Ok(other) = doc.resolve_plane_in(vals, &pr, 0, 0, Some(st)) else { return false };
    let Ok(other) = plane_in_sketch_frame(doc, &pr, other, st, frame) else { return false };
    plane_trace(plane, &other).is_none()
}

/// Whether a curve (world points) leaves the sketch plane: included, it then stays 3D.
fn off_plane(plane: &Plane, pts: &[Vec3]) -> bool {
    let size = pts.iter().fold(1.0_f64, |m, p| m.max(p.len()));
    pts.iter().any(|p| plane.height(*p).abs() > size * 1e-7)
}

/// What a single 3D point gives a sketch: itself as a 1-point 3D wire when included off-plane (or
/// when the link keeps its source in 3D space, `in_space`), else its projection onto the sketch
/// plane (#25287).
fn include_point(
    plane: &Plane,
    kind: LinkKind,
    p: Vec3,
    in_space: bool,
    wires: &mut Vec<Vec<Vec3>>,
    exact: &mut Vec<Vec<WireCurve>>,
) -> Vec<LinkGeom> {
    if kind == LinkKind::Include && (in_space || off_plane(plane, &[p])) {
        wires.push(vec![p]);
        exact.push(Vec::new());
        Vec::new()
    } else {
        vec![LinkGeom::Point(plane.to_local(p))]
    }
}

/// Boundary edges of a face included in 3D space when the face leaves the sketch plane, or when
/// the link keeps its source in 3D space (`in_space`) (#25287, #27440). Returns `None` when every
/// boundary edge lies in `plane` (coplanar faces stay 2D planar).
fn include_face_edges(
    target: &crate::ModelBody,
    mesh: &Mesh,
    edges: &[usize],
    plane: &Plane,
    in_space: bool,
) -> Option<(Vec<Vec<Vec3>>, Vec<Vec<WireCurve>>)> {
    let mut pairs: Vec<(usize, Vec<Vec3>)> = Vec::with_capacity(edges.len());
    for &e in edges {
        if let Some(pts) = mesh.edges.get(e)
            && pts.len() >= 2
        {
            pairs.push((e, pts.clone()));
        }
    }
    if !in_space && !pairs.iter().any(|(_, pts)| off_plane(plane, pts)) {
        return None;
    }
    let mut wires = Vec::with_capacity(pairs.len());
    let mut exact = Vec::with_capacity(pairs.len());
    for (e, pts) in pairs {
        wires.push(pts);
        exact.push(edge_curves(Some(target), e));
    }
    Some((wires, exact))
}

/// What a body edge (its `exact` curve when read, and its polyline `pts`) gives a sketch: its
/// section with the sketch plane (`section`: where its exact curve crosses it, the whole edge
/// when it lies in the plane, a mesh body's polyline crossings), itself as a 3D curve (its
/// points into `wires`, its exact curve into `exact`) when it is included and leaves the plane,
/// else its projection (the exact planar curve `planar`, or the polyline fitted).
#[allow(clippy::too_many_arguments)]
fn edge_geom(
    plane: &Plane,
    kind: LinkKind,
    in_space: bool,
    planar: impl FnOnce() -> Result<Option<Vec<LinkGeom>>>,
    section: impl FnOnce() -> Result<EdgeSection>,
    (pts, curves): (Vec<Vec3>, impl FnOnce() -> Vec<WireCurve>),
    wires: &mut Vec<Vec<Vec3>>,
    exact: &mut Vec<Vec<WireCurve>>,
) -> Result<Vec<LinkGeom>> {
    Ok(match kind {
        LinkKind::Intersect => match section()? {
            EdgeSection::Meets(geom) => geom,
            EdgeSection::InPlane => planar()?.unwrap_or_else(|| fit_world(plane, &pts)),
            EdgeSection::Mesh => section_of_polyline(plane, &pts),
        },
        LinkKind::Include if in_space || off_plane(plane, &pts) => {
            wires.push(pts);
            exact.push(curves());
            Vec::new()
        }
        _ => planar()?.unwrap_or_else(|| fit_world(plane, &pts)),
    })
}

/// Edge `e` of `body` (its index in the body's edge order) as its exact curve, asked of the kernel
/// that holds the body; none for a mesh body or an intersection curve, which has no curve of its own.
fn edge_curves(body: Option<&crate::ModelBody>, e: usize) -> Vec<WireCurve> {
    use solidcraft_kernel::api::{EdgeExact, record::brep::Curve};
    let Some(body) = body.filter(|b| !b.body.is_mesh()) else { return Vec::new() };
    let Some(EdgeExact { curve, form, interval }) = body.body.edge_exact(e) else { return Vec::new() };
    if matches!(curve, Curve::SurfaceIntersection { .. }) {
        return Vec::new();
    }
    if matches!(curve, Curve::Circle { .. })
        && let Some(interval) = solidcraft_kernel::curves::curve_interval(&curve, form.as_ref(), interval)
    {
        return vec![WireCurve { curve, interval }];
    }
    vec![WireCurve { curve: form.unwrap_or(curve), interval }]
}

/// Where a body edge meets a sketch plane.
enum EdgeSection {
    /// The points where its exact curve crosses or touches the plane, and the parts of it lying
    /// in the plane, in the plane's coordinates.
    Meets(Vec<LinkGeom>),
    /// It lies in the plane: it meets the plane along its whole length.
    InPlane,
    /// A mesh body's edge: its display polyline is the edge.
    Mesh,
}

/// Where edge `e` of `body` meets `plane`: the kernel's section of the curve it evaluates the
/// edge on (an intersection curve's NURBS form), which tells an edge lying in the plane from
/// one crossing it and counts a contact at either end of the edge. A part of the edge lying in
/// the plane is projected exactly, as a whole edge lying in it is.
fn edge_section(body: &crate::ModelBody, e: usize, plane: &Plane) -> Result<EdgeSection> {
    use solidcraft_kernel::curves::PlaneSection;
    if body.body.is_mesh() {
        return Ok(EdgeSection::Mesh);
    }
    let edge = body.body.edge_exact(e).ok_or_else(|| lost("the edge"))?;
    let curve = edge.parameters();
    let (points, parts) = match solidcraft_kernel::curves::plane_section(curve, edge.interval, plane).map_err(|e| DocError::Invalid(e.to_string()))? {
        PlaneSection::InPlane => return Ok(EdgeSection::InPlane),
        PlaneSection::Meets { points, in_plane } => (points, in_plane),
    };
    let mut geom: Vec<LinkGeom> = points.into_iter().map(LinkGeom::Point).collect();
    for part in parts {
        let projected = solidcraft_kernel::projection::projected_part(
            curve,
            part.interval,
            part.ends,
            plane,
            body.body.planar_edges_tolerance(),
            solidcraft_sketch::MAX_SPLINE_POINTS,
            solidcraft_sketch::MAX_COORD,
        )
        .map_err(|e| DocError::Invalid(e.to_string()))?
        .ok_or_else(|| DocError::Invalid(format!("exact projection is not supported for the part of native edge {e} in the sketch plane")))?;
        geom.extend(projection_links(projected)?);
    }
    Ok(EdgeSection::Meets(geom))
}

/// How the turns a projected curve is cut at ([`first_hits`]) are told: where it runs on past the
/// face's outline, from the side the projection meets first to the side behind.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TurnsTold {
    /// On the fitted projection and the curve projected together.
    WithTheSource,
    /// On the fitted projection alone, as 0.70.0 did: a turn the fit does not run exactly along is
    /// missed. Its designs keep the curves it made ([`LinkSource::OnSurface`]'s `fitted_turns`).
    OnTheFit,
    /// Not at all, as 0.69.0 and before did: each curve is judged whole (`whole`).
    None,
}

/// The curve `path` (a sketch curve on `plane`, or a 3D curve, on none) projected along `normal`,
/// a sketch normal (turned toward the face) onto the face of `target` at `at` (face `face` of its
/// mesh): SMLib's projection, the side of the face the projection meets first ([`first_hits`]),
/// the pieces that meet end to end joined into one wire each, every wire its points (for display)
/// and its exact curves.
///
/// With `past_edge` (#34823), each curve that runs past the face's edge is continued on the face's
/// surface beyond it until the curve ends (`crate::kernel::project_past_face`): the pieces on the
/// face are judged as without it, and where all a continuation holds are
/// kept, it stands for them. The last value says whether a continuation stopped short of its curve's end, where the
/// surface could not be continued further (always false without `past_edge`).
/// Where what stands in front hides all of it, the curve is projected as without `past_edge`,
/// which keeps it whole. `turns` says how the turns the curves are cut at are told.
#[allow(clippy::too_many_arguments)]
fn projected_wires(
    target: &crate::ModelBody,
    face: u32,
    at: Vec3,
    path: &[crate::kernel::PathSeg],
    plane: Option<&Plane>,
    normal: Vec3,
    size: f64,
    past_edge: bool,
    turns: TurnsTold,
) -> Result<(Vec<Vec<Vec3>>, Vec<Vec<WireCurve>>, bool)> {
    let from = path.first().map(crate::kernel::PathSeg::start).unwrap_or(at);
    let toward = if (at - from).dot(normal) < 0.0 { normal * -1.0 } else { normal };
    // The plane the projecting lines start from: the sketch's, or for a 3D curve, the plane
    // through its start square to the projection.
    let source = match plane {
        Some(p) => *p,
        None => Plane::from_normal(from, toward).ok_or_else(|| DocError::Invalid("the projection has no direction".into()))?,
    };
    // Each curve without the joints it runs through smoothly: the same curve on fewer control
    // points (the projection gives its rational pieces in Bézier form), the moves within rounding
    // of the body's size, as an intersection curve's pieces are.
    let tolerance = 1e-9 * size.max(1.0);
    let smooth =
        |(c, interval): (solidcraft_kernel::api::record::brep::Curve, [f64; 2])| (crate::project3d::without_smooth_joints(&c, tolerance), interval);
    let plain = || -> Result<(Vec<Vec<Vec3>>, Vec<Vec<WireCurve>>)> {
        let curves = match turns {
            TurnsTold::WithTheSource => crate::kernel::project_onto_face_with_turns(&target.body, at, path, toward)?
                .into_iter()
                .map(|t| (smooth((t.curve, t.interval)), t.turns))
                .collect(),
            TurnsTold::OnTheFit | TurnsTold::None => {
                let mut curves = uncut(crate::kernel::project_path_onto_face(&target.body, at, path, toward)?, &smooth);
                if turns == TurnsTold::OnTheFit {
                    for ((curve, interval), folds) in &mut curves {
                        // Turns that could not all be found left the curve whole.
                        *folds = crate::kernel::projection_folds(curve, *interval, toward).unwrap_or_default();
                    }
                }
                curves
            }
        };
        joined_wires(first_hits(target, face, curves, toward, &source, turns == TurnsTold::WithTheSource)?, size * 1e-6)
    };
    if !past_edge {
        let (wires, exact) = plain()?;
        return Ok((wires, exact, false));
    }
    // A continuation that fails for any reason but a stop leaves the projection as it is without
    // `past_edge`, cut at the face's edge, and says so.
    match past_face_wires(target, face, at, path, &source, toward, size, &smooth) {
        Ok((wires, exact, cut)) if !wires.is_empty() => Ok((wires, exact, cut)),
        // Every part is hidden at its middle: judged whole, as without `past_edge`. A closed ring
        // round the face passes no edge; any other curve stops at the ones it meets.
        Ok(_) => {
            let (wires, exact) = plain()?;
            let open = wires.iter().any(|w| matches!((w.first(), w.last()), (Some(a), Some(b)) if a.dist(*b) > size * 1e-6));
            Ok((wires, exact, open))
        }
        Err(e @ DocError::Kernel(solidcraft_kernel::api::KernelError::Stopped(_))) => Err(e),
        Err(_) => {
            let (wires, exact) = plain()?;
            Ok((wires, exact, true))
        }
    }
}

/// The past-edge arm of [`projected_wires`]: each piece on the face continued on its surface.
#[allow(clippy::too_many_arguments)]
fn past_face_wires(
    target: &crate::ModelBody,
    face: u32,
    at: Vec3,
    path: &[crate::kernel::PathSeg],
    source: &Plane,
    toward: Vec3,
    size: f64,
    smooth: &dyn Fn((solidcraft_kernel::api::record::brep::Curve, [f64; 2])) -> (solidcraft_kernel::api::record::brep::Curve, [f64; 2]),
) -> Result<(Vec<Vec<Vec3>>, Vec<Vec<WireCurve>>, bool)> {
    #[cfg(test)]
    if past_edge_tests::FAIL_PAST_FACE.get() {
        return Err(DocError::Invalid("continuation failed (test)".into()));
    }
    let mut curves = Vec::new();
    let mut cut = false;
    // The pieces on the face come cut at the face's outline already, each part of a curve that
    // turns behind it on its own, so each is judged as it is and what is kept compares with what
    // was made.
    for piece in crate::kernel::project_past_face(&target.body, at, path, toward)? {
        let made = piece.on_face.len();
        let mut kept = Vec::with_capacity(made);
        for c in first_hits(target, face, uncut(piece.on_face, smooth), toward, source, true)? {
            let hidden = hidden_behind(target, face, &c, toward, source)?;
            if !hidden {
                kept.push(c);
            }
        }
        if kept.is_empty() {
            continue;
        }
        match piece.whole {
            Some(whole) if kept.len() == made => {
                curves.push(smooth(whole));
                cut |= piece.cut;
            }
            // Something of the body hides a part of the curve from the projection: the parts seen
            // stand as they are, since the continuation would bring the hidden one back.
            Some(_) => {
                curves.extend(kept);
                cut = true;
            }
            None => {
                curves.extend(kept);
                cut |= piece.cut;
            }
        }
    }
    let (wires, exact) = joined_wires(curves, size * 1e-6)?;
    Ok((wires, exact, cut))
}

/// `curves` with no turns, for [`first_hits`] to judge each whole.
#[allow(clippy::type_complexity)]
fn uncut(
    curves: Vec<(solidcraft_kernel::api::record::brep::Curve, [f64; 2])>,
    smooth: &dyn Fn((solidcraft_kernel::api::record::brep::Curve, [f64; 2])) -> (solidcraft_kernel::api::record::brep::Curve, [f64; 2]),
) -> Vec<((solidcraft_kernel::api::record::brep::Curve, [f64; 2]), Vec<f64>)> {
    curves.into_iter().map(|c| (smooth(c), Vec::new())).collect()
}

/// Whether the body hides the middle of `piece`, a part of a projected curve on one side of the
/// face's outline, decided on the exact faces: the display mesh [`first_hits`] reads says nothing
/// near that outline, where a short piece of the far side lies within the mesh's own tolerance of
/// the near one.
fn hidden_behind(
    target: &crate::ModelBody,
    face: u32,
    piece: &(solidcraft_kernel::api::record::brep::Curve, [f64; 2]),
    toward: Vec3,
    source: &Plane,
) -> Result<bool> {
    match crate::kernel::projection_hidden(&target.body, face as usize, source, piece, toward, 4.0 * target.display_tol()) {
        Ok(hidden) => Ok(hidden),
        Err(e @ solidcraft_kernel::api::KernelError::Stopped(_)) => Err(e.into()),
        Err(_) => Ok(false),
    }
}

/// The curve `path` dropped onto face `face` of `target` (the face at `at`) along the face's own
/// normal: each point to its foot on the face's surface (SMLib's surface drop), joined into
/// wires as a projection's are. A point has one foot on the face, so there is no near or far
/// side to keep. The drop runs over the face's whole surface, its trims aside, so a piece that
/// lands outside the face (in a hole of it, or past its edge) is left out, as a projection's
/// pieces that miss the face are ([`on_face`]); none left is refused.
fn dropped_wires(
    target: &crate::ModelBody,
    face: u32,
    at: Vec3,
    path: &[crate::kernel::PathSeg],
    size: f64,
) -> Result<(Vec<Vec<Vec3>>, Vec<Vec<WireCurve>>)> {
    let curves = crate::kernel::drop_path_onto_face(&target.body, at, path)?;
    let curves = on_face(target, face, curves, size)?;
    if curves.is_empty() {
        return Err(DocError::Invalid("no curve on the face: the curve drops onto the face's surface only outside the face".into()));
    }
    let tolerance = 1e-9 * size.max(1.0);
    let curves = curves.into_iter().map(|(c, interval)| (crate::project3d::without_smooth_joints(&c, tolerance), interval)).collect();
    joined_wires(curves, size * 1e-6)
}

/// Of the curves dropped onto the surface of face `face` of `target`, the ones on the face
/// itself, decided exactly on its surface and trims (the kernel's `point_lies_on_face`) within a
/// few millionths of the body's size `size`. Each piece is cut where it crosses the curve of an
/// edge bounding the face (the kernel's exact `crossings`), so each part between two cuts lies on
/// the face or off it throughout, and its middle says which. A piece with every part off the face
/// (in a hole, past the face's edge) is left out. A piece with some parts on the face and some off
/// it, or an end off it, crosses the face's edge, which the drop does not cut at: it is refused
/// rather than kept running off the face or across a hole. An edge whose crossings the kernel
/// does not give (an intersection curve it cannot meet with this one) leaves the piece
/// unchecked there, so the piece is refused as one running off the face: a crossing the kernel
/// cannot find is never taken for none. (A pole is a vertex loop, not an edge, and a seam is a
/// circle or spline the kernel always crosses, so a sphere's or cylinder's own edges cut as any
/// other.)
fn on_face(
    target: &crate::ModelBody,
    face: u32,
    curves: Vec<(solidcraft_kernel::api::record::brep::Curve, [f64; 2])>,
    size: f64,
) -> Result<Vec<(solidcraft_kernel::api::record::brep::Curve, [f64; 2])>> {
    let tolerance = 4e-6 * size;
    let lies_on = |p: Vec3| -> Result<bool> {
        Ok(target.body.point_lies_on_face(face as usize, p, tolerance).map_err(|e| DocError::Invalid(format!("dropped curve: {e}")))?.is_some())
    };
    if target.body.is_mesh() {
        let why = solidcraft_kernel::api::KernelError::Invalid("native B-rep: mesh bodies are source blobs, not B-rep".into());
        return Err(DocError::Invalid(format!("dropped curve: {why}")));
    }
    // An edge that can't be read is refused, never left out: a curve that crosses it would be kept.
    let unread = || DocError::Invalid("dropped curve: an edge of the face can't be read".into());
    let loops = target.body.topology().face_edge_loops(face as usize).ok_or_else(unread)?;
    let edges: std::collections::BTreeSet<u32> = loops.into_iter().flatten().map(|(e, _)| e).collect();
    // Each edge as the curve `crossings` searches: that query takes a curve over its record's own
    // range, which is a line's t in [0, 1] between its two points, so a line edge is given as the
    // line between its own ends (its interval can run past 1, and the part past 1 would go
    // unsearched). A circle's own range is its whole turn and a spline's its whole knot range,
    // which hold the edge: a crossing past the edge only cuts a part in two, which changes no
    // answer.
    let boundary = edges
        .into_iter()
        .map(|e| {
            let solidcraft_kernel::api::EdgeExact { curve, form, interval } = target.body.edge_exact(e as usize).ok_or_else(unread)?;
            Ok(match form.unwrap_or(curve) {
                solidcraft_kernel::api::record::brep::Curve::Line { start, end } => {
                    let at = |t: f64| std::array::from_fn::<f64, 3, _>(|i| start[i] + t * (end[i] - start[i]));
                    solidcraft_kernel::api::record::brep::Curve::Line { start: at(interval[0]), end: at(interval[1]) }
                }
                curve => curve,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let mut kept = Vec::with_capacity(curves.len());
    for (curve, interval) in curves {
        let eval = solidcraft_kernel::record_eval().curve(&curve).map_err(|e| DocError::Invalid(format!("dropped curve: {e}")))?;
        let point = |t: f64| eval.point(t).ok_or_else(|| DocError::Invalid("dropped curve: a point it does not give".into()));
        let (lo, hi) = (interval[0].min(interval[1]), interval[0].max(interval[1]));
        let mut cuts = vec![lo, hi];
        for edge in &boundary {
            let hits = solidcraft_kernel::curves::crossings(&curve, edge, None, tolerance).map_err(|e| {
                DocError::Invalid(format!(
                    "the curve dropped along the face's normal can't be checked against an edge of the face ({}), so it may run off the face's edge; project it along a direction, or pick a face it lies over",
                    e.0
                ))
            })?;
            cuts.extend(hits.iter().map(|hit| hit.a).filter(|t| *t > lo && *t < hi));
        }
        cuts.sort_by(f64::total_cmp);
        let apart = 1e-12 * (hi - lo).max(1.0);
        cuts.dedup_by(|a, b| (*a - *b).abs() <= apart);
        let mut parts_on = Vec::with_capacity(cuts.len());
        for pair in cuts.windows(2) {
            parts_on.push(lies_on(point(0.5 * (pair[0] + pair[1]))?)?);
        }
        if !parts_on.iter().any(|on| *on) {
            continue;
        }
        if !(parts_on.iter().all(|on| *on) && lies_on(point(lo)?)? && lies_on(point(hi)?)?) {
            return Err(DocError::Invalid(
                "the curve dropped along the face's normal runs off the face's edge; project it along a direction, or pick a face it lies over"
                    .into(),
            ));
        }
        kept.push((curve, interval));
    }
    Ok(kept)
}

/// Of the curves a parallel projection along `toward` made on a face of `target`, the ones the
/// projection meets first: SMLib gives every curve where the projecting lines cross the face
/// (both sides of a sphere), and a projection onto a surface is where they first hit it, going
/// on from the projected curve. The line through a curve's middle starts where it crosses
/// `source`, the plane of the sketch the projected curve is drawn in. A curve is kept when it
/// lies ahead of that start and the first hit from there, on the body's mesh, is the curve
/// itself (within the mesh's chord tolerance, a few times over), not a point of the body
/// between. A source on the body or inside it (a sketch on a pocket's floor, projected onto a
/// face beyond it) is not hidden by the body behind it. A face of the mesh other than `face` (the
/// picked one) met at the source is the face the source lies on, and the line goes on through it;
/// the picked face met there is the projection's first hit, so a source just outside a wall keeps
/// only that wall's curve. A line that runs in the source's plane has no start there: it is
/// followed from outside the body, as when the source is out of reach. A curve that runs on past
/// the face's outline seen along `toward` is cut where it turns there
/// (the parameters it comes with, [`crate::kernel::project_onto_face_with_turns`]) and each piece
/// judged on its own, so the half of a line across a whole cylinder that lies behind it is not kept
/// with the half in front. A curve that comes with no turns is judged whole, and so is one no piece
/// of which is kept: something hanging in front of the near piece's middle hides that piece, not
/// the curve. `exact` judges each piece on the exact faces as well ([`hidden_behind`]).
fn first_hits(
    target: &crate::ModelBody,
    face: u32,
    curves: Vec<((solidcraft_kernel::api::record::brep::Curve, [f64; 2]), Vec<f64>)>,
    toward: Vec3,
    source: &Plane,
    exact: bool,
) -> Result<Vec<(solidcraft_kernel::api::record::brep::Curve, [f64; 2])>> {
    let Some(dir) = toward.normalized() else { return Ok(curves.into_iter().map(|(c, _)| c).collect()) };
    let mesh = target.mesh();
    let reach = 2.0 * mesh.bounds().diagonal().max(1e-9);
    let slack = 4.0 * target.display_tol();
    // Whether the projection meets `curve` first, over `interval`, judged by its middle.
    let first = |curve: &solidcraft_kernel::api::record::brep::Curve, interval: [f64; 2]| -> Result<bool> {
        let eval = solidcraft_kernel::record_eval().curve(curve).map_err(|e| DocError::Invalid(format!("projected curve: {e}")))?;
        let mid = eval.point(0.5 * (interval[0] + interval[1])).ok_or_else(|| DocError::Invalid("projected curve: no middle point".into()))?;
        // How far the curve lies past the source along the projection; from outside the body when
        // the line runs in the source's plane or the source is out of the body's reach.
        let distance = match solidcraft_kernel::points::line_plane_point(source, mid, dir) {
            Some(start) => {
                let apart = solidcraft_kernel::points::point_distance(start.into(), mid.into())
                    .map_err(|e| DocError::Invalid(format!("projected curve: {e}")))?
                    .value;
                // A curve behind the source, on the other side from the picked face, is not
                // where the projection goes.
                if apart > slack && !solidcraft_kernel::points::same_direction((mid - start).into(), dir.into()) {
                    return Ok(false);
                }
                apart.min(reach)
            }
            None => reach,
        };
        // The line is followed from just before the source, or from just past it when the source
        // lies on another face than the picked one; `back` is how far before the source it starts.
        let start = mid - dir * distance;
        let on_other_face = nearest_face(&mesh, start).is_some_and(|(f, _, d)| d < slack && f != face);
        let back = if on_other_face { -slack } else { slack };
        Ok(mesh.raycast(start - dir * back, dir).is_none_or(|(t, _)| t >= distance + back - slack))
    };
    let mut kept = Vec::with_capacity(curves.len());
    // A curve that runs on round the face, past its outline seen along the projection (a line
    // across a whole cylinder, which SMLib gives as one circle), is one piece on the near side
    // and one behind: each piece between the turns is judged on its own.
    for ((curve, interval), folds) in curves {
        let before = kept.len();
        if !folds.is_empty() {
            let forward = interval[0] <= interval[1];
            let mut cuts = Vec::with_capacity(folds.len() + 2);
            cuts.push(interval[0].min(interval[1]));
            cuts.extend(folds);
            cuts.push(interval[0].max(interval[1]));
            for w in cuts.windows(2) {
                let &[a, b] = w else { continue };
                let piece = if forward { [a, b] } else { [b, a] };
                if first(&curve, piece)? {
                    let piece = (curve.clone(), piece);
                    if !(exact && hidden_behind(target, face, &piece, dir, source)?) {
                        kept.push(piece);
                    }
                }
            }
        }
        if kept.len() == before && first(&curve, interval)? {
            kept.push((curve, interval));
        }
    }
    Ok(kept)
}

/// Record curves as wires: curves that meet end to end (within `tol`) one wire, in any order and
/// direction they come (a projection split at a sphere's pole into two pieces that both end there
/// joins again there, the second run the other way), each wire its points (for display) and its
/// exact curves.
fn joined_wires(curves: Vec<(solidcraft_kernel::api::record::brep::Curve, [f64; 2])>, tol: f64) -> Result<(Vec<Vec<Vec3>>, Vec<Vec<WireCurve>>)> {
    let (mut wires, mut exact): (Vec<Vec<Vec3>>, Vec<Vec<WireCurve>>) = (Vec::new(), Vec::new());
    for (curve, interval) in curves {
        let pts = crate::kernel::piece_points(&crate::kernel::PointPiece::Spans(crate::kernel::curve_path(&curve, interval)?));
        if pts.is_empty() {
            continue;
        }
        wires.push(pts);
        exact.push(vec![WireCurve { curve, interval }]);
    }
    // Join a wire onto the one that ends where it starts (or ends, turned round), until no two
    // meet: each join removes a wire.
    'join: loop {
        for i in 0..wires.len() {
            for j in 0..wires.len() {
                let (Some(a), Some(b)) = (wires.get(i), wires.get(j)) else { continue };
                let (Some(end), Some(start), Some(last)) = (a.last(), b.first(), b.last()) else { continue };
                let turned = if i == j {
                    continue;
                } else if end.dist(*start) <= tol {
                    false
                } else if end.dist(*last) <= tol && exact.get(j).is_some_and(|e| e.iter().all(|c| reversed(c).is_some())) {
                    true
                } else {
                    continue;
                };
                let (mut w, mut e) = (wires.remove(j), exact.remove(j));
                if turned {
                    w.reverse();
                    e = e.iter().rev().filter_map(reversed).collect();
                }
                let i = if j < i { i - 1 } else { i };
                if let (Some(into), Some(curves)) = (wires.get_mut(i), exact.get_mut(i)) {
                    into.extend(w.into_iter().skip(1));
                    curves.extend(e);
                }
                continue 'join;
            }
        }
        break;
    }
    Ok((wires, exact))
}

/// `c` run the other way: negate its spline/angle parameter (with reversed controls
/// or a turned y axis), or use `1 - t` for a line. Knot negation preserves narrow spans.
fn reversed(c: &WireCurve) -> Option<WireCurve> {
    use solidcraft_kernel::api::record::brep::{Curve, Frame};
    let [t0, t1] = c.interval;
    let flip = |frame: &Frame| Frame { origin: frame.origin, x_axis: frame.x_axis, y_axis: frame.y_axis.map(|v| -v) };
    let (curve, interval) = match &c.curve {
        Curve::Line { start, end } => (Curve::Line { start: *end, end: *start }, [1.0 - t1, 1.0 - t0]),
        Curve::Circle { frame, radius } => (Curve::Circle { frame: flip(frame), radius: *radius }, [-t1, -t0]),
        Curve::Ellipse { frame, radii } => (Curve::Ellipse { frame: flip(frame), radii: *radii }, [-t1, -t0]),
        Curve::Spline { knots, points } => {
            (Curve::Spline { knots: knots.iter().rev().map(|k| -k).collect(), points: points.iter().rev().copied().collect() }, [-t1, -t0])
        }
        Curve::RationalSpline { knots, homogeneous } => (
            Curve::RationalSpline { knots: knots.iter().rev().map(|k| -k).collect(), homogeneous: homogeneous.iter().rev().copied().collect() },
            [-t1, -t0],
        ),
        _ => return None,
    };
    Some(WireCurve { curve, interval })
}

/// The offset a [`LinkSource::FaceOffset`] gives in `st` ([`crate::kernel::offset_on_face_to`]):
/// the source as found again (the face's point moved onto it, the body named), the size of the
/// face's body, and the kernel's result: its curves, how far they may be from the true offset,
/// whether they are exact and whether the face's boundary cut them.
pub fn face_offset(st: &ModelState, src: &LinkSource) -> Result<(LinkSource, f64, crate::kernel::FaceOffset)> {
    let LinkSource::FaceOffset { body, at, from, distance, tolerance, flip, side } = src else {
        return Err(DocError::Invalid("not an offset curve".into()));
    };
    let lost = |what: &str| DocError::Invalid(format!("{what} no longer exists"));
    let (bi, mesh) = body_mesh(st, body, *at)?;
    let (f, q, d) = nearest_face(&mesh, *at).ok_or_else(|| lost("the face"))?;
    let size = mesh.bounds().diagonal().max(1e-9);
    if d > size * 0.25 {
        return Err(lost("the face"));
    }
    let target = st
        .bodies
        .get(bi)
        .filter(|b| !b.body.is_mesh())
        .ok_or_else(|| DocError::Invalid("an offset curve needs a face of a solid or surface body, not a mesh".into()))?;
    let face = usize::try_from(f).map_err(|_| DocError::Invalid("face index exceeds platform limit".into()))?;
    let tol = tolerance.unwrap_or(solidcraft_sketch::FACE_OFFSET_TOLERANCE);
    let (from, offset) = match from.as_ref() {
        LinkSource::Edge { body: of, at: e } => {
            if !of.is_empty() && *of != target.name {
                return Err(DocError::Invalid(format!("the edge must be an edge of the face, on {}, not of {of}", target.name)));
            }
            let r = crate::kernel::offset_on_face_to(&target.body, face, crate::kernel::OffsetFrom::Edge(*e), *distance, q, tol, *flip)?;
            // The edge's point moved onto it, as an edge link's is: the link follows the edge.
            let at = r.edge_at.unwrap_or(*e);
            (LinkSource::Edge { body: target.name.clone(), at }, r)
        }
        LinkSource::SketchCurve { sketch, curve } => {
            let ss = st.sketch(*sketch).ok_or_else(|| lost(&format!("sketch {sketch}")))?;
            let pieces = match ss.sketch.curve_index(curve) {
                Some(ci) => sketch_curves(ss, ci),
                // A 3D curve of that sketch (a wire): its stored exact pieces, else those of the curve
                // drawn (a line, an arc or a spline).
                None => {
                    let wi = ss.sketch.wire_index(curve).ok_or_else(|| lost(&format!("sketch curve {curve}")))?;
                    let wire = ss.sketch.wires.get(wi).ok_or_else(|| lost(&format!("sketch curve {curve}")))?;
                    if wire.exact.is_empty() { wire_exact_curves(wire)? } else { wire.exact.clone() }
                }
            };
            if pieces.is_empty() {
                return Err(DocError::Invalid(format!("sketch curve {curve} has no exact form to offset")));
            }
            let curves: Vec<(solidcraft_kernel::api::record::brep::Curve, [f64; 2])> = pieces.into_iter().map(|w| (w.curve, w.interval)).collect();
            // The side kept from when the point was picked (the link's point, or a new one that
            // lands on it); without one, or with another point, the side the point is on now.
            let same = |p: Vec3| cad_geom::loop_flatten::within(p, *at, size * 1e-6) || cad_geom::loop_flatten::within(p, q, size * 1e-6);
            let toward = match side.filter(|kept| same(kept.at)).map(|kept| kept.side) {
                Some(FaceOffsetSide::Left) => OffsetToward::Side(CurveSide::Left),
                Some(FaceOffsetSide::Right) => OffsetToward::Side(CurveSide::Right),
                None => OffsetToward::Point(q),
            };
            let r = crate::kernel::offset_on_face_to(&target.body, face, crate::kernel::OffsetFrom::Curves(&curves), *distance, toward, tol, *flip)?;
            (from.as_ref().clone(), r)
        }
        _ => return Err(DocError::Invalid("an offset curve is taken from an edge of the face or a curve of another sketch lying on it".into())),
    };
    let side = offset.side.map(|side| PickedSide {
        side: match side {
            CurveSide::Left => FaceOffsetSide::Left,
            CurveSide::Right => FaceOffsetSide::Right,
        },
        at: q,
    });
    let found = LinkSource::FaceOffset {
        body: target.name.clone(),
        at: q,
        from: Box::new(from),
        distance: *distance,
        tolerance: *tolerance,
        flip: *flip,
        side,
    };
    Ok((found, size, offset))
}

/// Give `src`, the new values of the offset curve `old`, the side `old` keeps, when both are taken
/// from the same curve: a change of the distance alone must not pick the side again from a point
/// the curve has since moved past (#37146). [`face_offset`] uses it only if `src` has the face
/// point it was picked by; a point picked elsewhere, or another curve, picks its own side.
pub fn keep_offset_side(old: &LinkSource, src: &mut LinkSource) {
    let LinkSource::FaceOffset { body: old_body, from: old_from, side: kept, .. } = old else { return };
    if let LinkSource::FaceOffset { body, from, side, .. } = src
        && from == old_from
        && (body.is_empty() || body == old_body)
    {
        *side = *kept;
    }
}

/// Curve `curve` of sketch `sketch` now runs the other way along the same path: the offset curves
/// taken from it keep their place. The side they keep is left or right along the curve, so it is
/// swapped. A curve that follows this one (projected, included or offset from it) turns round with
/// it, and so do the ones that follow that.
pub fn turn_offset_sides(doc: &mut Document, sketch: u64, curve: &str) {
    let mut turned = std::collections::BTreeSet::from([(sketch, curve.to_string())]);
    let mut pending = vec![(sketch, curve.to_string())];
    let mut swapped = Vec::new();
    while let Some(source) = pending.pop() {
        let is_source = |sketch: u64, curve: &str| sketch == source.0 && curve == source.1;
        for feature in &doc.features {
            let crate::FeatureKind::Sketch { sketch: reader, .. } = &feature.kind else { continue };
            for link in &reader.links {
                let follows = match &link.source {
                    LinkSource::SketchCurve { sketch, curve } | LinkSource::OnSurface { sketch, curve, .. } => is_source(*sketch, curve),
                    LinkSource::FaceOffset { from, .. } => {
                        let from_it = matches!(from.as_ref(), LinkSource::SketchCurve { sketch, curve } if is_source(*sketch, curve));
                        if from_it {
                            swapped.push((feature.id, link.id.clone()));
                        }
                        from_it
                    }
                    _ => false,
                };
                if !follows {
                    continue;
                }
                let curves = reader.link_curves(&link.id).into_iter().filter_map(|c| reader.curves.get(c)).map(|c| &c.id);
                let wires = reader.link_wires(&link.id).into_iter().filter_map(|w| reader.wires.get(w)).map(|w| &w.id);
                for id in curves.chain(wires) {
                    let made = (feature.id, id.clone());
                    if turned.insert(made.clone()) {
                        pending.push(made);
                    }
                }
            }
        }
    }
    for (id, link) in swapped {
        let Ok(reader) = doc.sketch_mut(id) else { continue };
        if let Some(LinkSource::FaceOffset { side: Some(kept), .. }) = reader.links.iter_mut().find(|l| l.id == link).map(|l| &mut l.source) {
            kept.side = match kept.side {
                FaceOffsetSide::Left => FaceOffsetSide::Right,
                FaceOffsetSide::Right => FaceOffsetSide::Left,
            };
        }
    }
}

/// A helix a [`LinkSource::Helix`] gives in `st`: the source as found again (the face's point
/// moved onto it, the body named), the size of the face's body, the placement solved for the
/// helix ([`cad_geom::helix::place_helix`]) and its exact curve on its interval. The face is
/// picked exactly (the B-rep face nearest the point); its extent along its axis is that of its
/// generator through the point (the face's isoparametric curve along its axis).
///
/// # Errors
/// [`DocError::Invalid`] for a face that is gone or not a cylinder or a cone, a mesh body, the
/// helix's refusals ([`cad_geom::helix::HelixRefusal`]) and the kernel's.
pub fn helix_on_face(st: &ModelState, src: &LinkSource) -> Result<(LinkSource, f64, cad_geom::helix::HelixPlacement, WireCurve)> {
    helix_on(st, src, None).map(|(found, size, _, placement, curve)| (found, size, placement, curve))
}

/// [`helix_on_face`] on face `on_face` of the source's body when given, also telling the face.
fn helix_on(
    st: &ModelState,
    src: &LinkSource,
    on_face: Option<usize>,
) -> Result<(LinkSource, f64, usize, cad_geom::helix::HelixPlacement, WireCurve)> {
    use cad_geom::helix::{HelixAsk, HelixEnd as End, HelixInput as Input, RoundSurface};
    use solidcraft_sketch::{HelixDirection, HelixEnd, HelixInput};
    let LinkSource::Helix { body, at, helix } = src else {
        return Err(DocError::Invalid("not a helix".into()));
    };
    let lost = |what: &str| DocError::Invalid(format!("{what} no longer exists"));
    // The face given, else the B-rep face nearest the point, of the named body or of any solid or
    // surface body.
    let given = on_face.and_then(|face| Some((0.0, st.body(body).filter(|b| !b.body.is_mesh())?, face)));
    let mut best: Option<(f64, &crate::ModelBody, usize)> = given;
    for b in st.bodies.iter().filter(|b| given.is_none() && !b.body.is_mesh() && (body.is_empty() || b.name == *body)) {
        if let Some((d, f)) = b.body.nearest_face(*at)
            && best.is_none_or(|(bd, _, _)| d < bd)
        {
            best = Some((d, b, f));
        }
    }
    let (d, target, face) = best.ok_or_else(|| {
        if st.bodies.iter().any(|b| b.name == *body && b.body.is_mesh()) {
            DocError::Invalid("a helix needs a face of a solid or surface body, not a mesh".into())
        } else {
            lost("the face")
        }
    })?;
    let size = target.body.size().max(1e-9);
    if d > size * 0.25 {
        return Err(lost("the face"));
    }
    let surface = match crate::kernel::face_surface(&target.body, face) {
        Some(crate::kernel::FaceSurface::Cylinder { origin, axis, radius }) => RoundSurface::cylinder(origin.into(), axis.vec().into(), radius),
        Some(crate::kernel::FaceSurface::Cone { apex, axis, half_angle }) => RoundSurface::cone(apex.into(), axis.vec().into(), half_angle),
        _ => return Err(DocError::Invalid("a helix is wound on a cylindrical or conical face: pick one".into())),
    };
    let q = crate::kernel::face_surface(&target.body, face).and_then(|f| f.nearest(*at)).unwrap_or(*at);
    // The face's extent along its axis: where its generator through the point meets its edges.
    let generator = crate::kernel::iso_curves(&target.body, face, q, false)?;
    let (wires, _) = joined_wires(generator, size * 1e-6)?;
    let points: Vec<[f64; 3]> = wires.iter().flatten().map(|p| (*p).into()).collect();
    let extent = cad_geom::helix::axial_extent(surface.origin, surface.axis, &points).ok_or_else(|| lost("the face"))?;
    let end = |e: HelixEnd| match e {
        HelixEnd::Angle(a) => End::Angle(a),
        HelixEnd::Point(p) => End::Point(p.into()),
    };
    let ask = HelixAsk {
        surface,
        extent,
        input: match helix.input {
            HelixInput::Turns => Input::Turns,
            HelixInput::Pitch => Input::Pitch,
            HelixInput::TurnsAndPitch => Input::TurnsAndPitch,
        },
        turns: helix.turns,
        pitch: helix.pitch,
        start: end(helix.start),
        end: end(helix.end),
        clockwise: helix.direction == HelixDirection::Clockwise,
    };
    let placement = cad_geom::helix::place_helix(&ask).map_err(|e| DocError::Invalid(e.to_string()))?;
    let (curve, interval) = crate::kernel::helix_curve(&placement)?;
    let found = LinkSource::Helix { body: target.name.clone(), at: q, helix: helix.clone() };
    Ok((found, size, face, placement, WireCurve { curve, interval }))
}

/// Curve `ci` of the solved sketch `ss` as its exact pieces in space, in the order its polyline
/// runs; none where a piece has no record curve.
pub(crate) fn sketch_curves(ss: &crate::eval::SolvedSketch, ci: usize) -> Vec<WireCurve> {
    let segs = ss.sketch.exact_segs(ci).unwrap_or_else(|| ss.sketch.segs(ci));
    segs.iter()
        .map(|s| crate::kernel::sketch_record_curve(&ss.plane, s).map(|(curve, interval)| WireCurve { curve, interval }))
        .collect::<Option<_>>()
        .unwrap_or_default()
}

/// The exact record curves of a 3D sketch wire, in order, where the wire has an exact form:
/// an arc, a control point spline, a fit spline (joined into one C1 cubic B-spline), a line,
/// or a linked curve's own exact pieces. Empty for a point or a polyline-only wire.
pub(crate) fn wire_exact_curves(wire: &solidcraft_sketch::Wire) -> Result<Vec<WireCurve>> {
    use solidcraft_kernel::api::record::brep::Curve;
    if let Some(arc) = &wire.arc {
        let sweep = solidcraft_sketch::arc_sweep(arc);
        let (curve, interval) = crate::kernel::datum::arc_curve(arc.center, arc.normal, arc.radius, arc.start, sweep)?;
        return Ok(vec![WireCurve { curve, interval }]);
    }
    if let Some(c) = wire.control_curve() {
        return Ok(vec![c]);
    }
    if wire.fit.len() >= 3
        && let Some(spline) = through_points(&wire.fit)?
    {
        return Ok(vec![spline]);
    }
    if let [a, b] = wire.fit.as_slice()
        && a.dist(*b) > 1e-9
    {
        return Ok(vec![WireCurve { curve: Curve::Line { start: (*a).into(), end: (*b).into() }, interval: [0.0, 1.0] }]);
    }
    Ok(wire.exact.clone())
}

/// The centripetal Catmull–Rom spline through three or more points as one C1 cubic B-spline, a span
/// between each two of them; `None` for fewer points.
pub(crate) fn through_points(fit: &[Vec3]) -> Result<Option<WireCurve>> {
    use solidcraft_kernel::api::record::brep::Curve;
    let spans = solidcraft_geom::catmull_rom::beziers(fit).ok_or_else(|| DocError::Invalid("the 3D sketch spline is not finite".into()))?;
    let Some(first) = spans.first() else { return Ok(None) };
    let mut points = Vec::with_capacity(spans.len() * 3 + 1);
    let mut knots = Vec::with_capacity(spans.len() * 3 + 5);
    points.push([first[0].x, first[0].y, first[0].z]);
    let mut u = 0.0;
    knots.extend([u; 4]);
    for (i, span) in spans.iter().enumerate() {
        for p in &span[1..] {
            points.push([p.x, p.y, p.z]);
        }
        u += span[0].dist(span[3]).sqrt().max(1e-9);
        let mult = if i + 1 == spans.len() { 4 } else { 3 };
        knots.extend(std::iter::repeat_n(u, mult));
    }
    Ok(Some(WireCurve { curve: Curve::Spline { knots, points }, interval: [0.0, u] }))
}

/// Project a 3D sketch wire onto `plane`, keeping its exact analytic or spline image when the
/// kernel certifies every exact piece of the wire, and falling back to fitting its polyline
/// otherwise.
fn project_sketch_wire(wire: &solidcraft_sketch::Wire, plane: &Plane) -> Result<Vec<LinkGeom>> {
    if wire.pts.is_empty() {
        return Ok(Vec::new());
    }
    if let [p] = wire.pts.as_slice() {
        return Ok(vec![LinkGeom::Point(plane.to_local(*p))]);
    }
    let curves = wire_exact_curves(wire)?;
    if !curves.is_empty() {
        let size = wire.pts.iter().fold(1.0_f64, |m, p| m.max(p.len()));
        let tol = (size * 1e-7).max(1e-9) * 10.0;
        let mut out = Vec::new();
        let mut all_exact = true;
        for piece in &curves {
            let Some(start) = solidcraft_kernel::curves::curve_point(&piece.curve, piece.interval[0]) else {
                all_exact = false;
                break;
            };
            let Some(end) = solidcraft_kernel::curves::curve_point(&piece.curve, piece.interval[1]) else {
                all_exact = false;
                break;
            };
            match solidcraft_kernel::projection::projected_part(
                &piece.curve,
                piece.interval,
                [start, end],
                plane,
                tol,
                solidcraft_sketch::MAX_SPLINE_POINTS,
                solidcraft_sketch::MAX_COORD,
            )
            .map_err(|e| DocError::Invalid(e.to_string()))?
            {
                Some(geometry) => out.extend(projection_links(geometry)?),
                None => {
                    all_exact = false;
                    break;
                }
            }
        }
        if all_exact {
            return Ok(out);
        }
    }
    Ok(fit_world(plane, &wire.pts))
}

/// Exact native edge projections. Only mesh bodies may use the polyline fallback;
/// unsupported native curves report an error rather than silently changing shape.
///
/// The big spline nets (more than 4096 controls) of `edges` share one budget, so a body whose edges
/// share one big curve costs no more than that budget; an edge past it is refused.
fn exact_edges(body: &crate::ModelBody, plane: &Plane, edges: &[usize]) -> Result<Vec<Option<Vec<LinkGeom>>>> {
    exact_edges_within(body, plane, edges, &mut { solidcraft_kernel::projection::NET_WORK })
}

/// [`exact_edges`] drawing the big nets on `nets`, the body's budget a caller that reads its edges
/// in several calls starts at the kernel's `NET_WORK`. `&mut 0` reads no big net (one edge per
/// call, nothing to share).
fn exact_edges_within(body: &crate::ModelBody, plane: &Plane, edges: &[usize], nets: &mut usize) -> Result<Vec<Option<Vec<LinkGeom>>>> {
    if body.body.is_mesh() {
        return Ok(vec![None; edges.len()]);
    }
    edges
        .iter()
        .map(|e| {
            let projected = body
                .body
                .projected_edge_within(plane, *e, solidcraft_sketch::MAX_SPLINE_POINTS, solidcraft_sketch::MAX_COORD, nets)
                .map_err(|e| DocError::Invalid(e.to_string()))?;
            match projected {
                Some(geometry) => projection_links(geometry).map(Some),
                None => Err(DocError::Invalid(format!("exact projection is not supported for native edge {e}"))),
            }
        })
        .collect()
}

/// `geom` with each spline that link `id` holds whole, as the same curve with more copies of its
/// knots, given back with the copies it was saved with. A projected spline is read without the
/// knot copies it loses exactly (#23883: a rim of Hermite pieces, every interior knot three
/// times, comes out with two); a sketch saved before that holds it with all of them. Its curves
/// are matched to the fresh reading by their geometry when the edges have no names (edges a
/// coil cut, numbered by place), so a rim read on fewer control points came back as a new curve
/// under a new id, and every profile picked by its old id was lost. The same curve keeps its id:
/// the saved knots and control points, the ends the fresh reading's own, bit for bit. Only for the
/// same curve: of one degree, unweighted, on one knot domain, every knot of the fresh reading one
/// of the held spline's with no more copies, and on each held span the two within
/// `SAME_SPLINE_REL (1 + size)` at degree + 2 evenly spread parameters. On that span both are
/// polynomials of the degree (it lies within one span of the fresh reading, whose knots are among
/// the held ones), and a polynomial of degree d that small at d + 1 distinct points stays within
/// that times the Lebesgue constant of those points over the whole span. Any other spline (one an
/// edit moved, one cut in pieces, a new sketch's reading, which holds what it read) comes back as
/// read.
fn saved_spline_copies(sk: &Sketch, id: &str, geom: Vec<LinkGeom>) -> Vec<LinkGeom> {
    let held: Vec<(Vec<Vec2>, u8, solidcraft_sketch::Nurbs)> = sk
        .link_curves(id)
        .into_iter()
        .filter_map(|ci| match sk.curve_link_geom(ci)? {
            LinkGeom::Spline { pts, control: true, degree, periodic: false, nurbs: Some(n) } => Some((pts, degree, n)),
            _ => None,
        })
        .collect();
    if held.is_empty() {
        return geom;
    }
    let mut taken = vec![false; held.len()];
    geom.into_iter()
        .map(|g| {
            let LinkGeom::Spline { pts, control: true, degree, periodic: false, nurbs: Some(n) } = &g else { return g };
            let mut same = held
                .iter()
                .enumerate()
                .filter(|(k, (hp, hd, hn))| taken.get(*k) == Some(&false) && same_spline_more_copies((pts, *degree, n), (hp, *hd, hn)));
            let (Some((k, (hp, hd, hn))), None) = (same.next(), same.next()) else { return g };
            let (Some(first), Some(last)) = (pts.first(), pts.last()) else { return g };
            if let Some(t) = taken.get_mut(k) {
                *t = true;
            }
            let mut kept = hp.clone();
            if let Some(a) = kept.first_mut() {
                *a = *first;
            }
            if let Some(b) = kept.last_mut() {
                *b = *last;
            }
            LinkGeom::Spline { pts: kept, control: true, degree: *hd, periodic: false, nurbs: Some(hn.clone()) }
        })
        .collect()
}

/// The part of an unchanged circular edge that an older design projected as one numbered arc.
/// Keeping its span lets downstream offsets and profiles keep their original curve IDs.
fn saved_numbered_arc(st: &ModelState, plane: &Plane, sk: &Sketch, link: &Link, pick: Vec3, fresh: &Resolved) -> Option<LinkGeom> {
    let [LinkGeom::Circle(center, radius)] = fresh.geom.as_slice() else { return None };
    let whole = crate::name_lookup::numbered_edge_whole_faces(link.edge_name.as_deref()?)?.join("|");
    let current = resolved_edge_name(st, fresh)?;
    if !crate::persistent_name::same_edge(&whole, &current) {
        return None;
    }
    saved_arc_on_circle(sk, link, plane.to_local(pick), *center, *radius)
}

fn saved_arc_on_circle(sk: &Sketch, link: &Link, pick: Vec2, center: Vec2, radius: f64) -> Option<LinkGeom> {
    let [index] = sk.link_curves(&link.id)[..] else { return None };
    let LinkGeom::Arc { c, a, b } = sk.curve_link_geom(index)? else { return None };
    let tol = 1e-8 * (1.0 + radius);
    if radius.is_finite() && c.dist(center) <= tol && [a, b, pick].iter().all(|p| (p.dist(c) - radius).abs() <= tol) {
        let start = (a - c).angle();
        let turn = |p: Vec2| ((p - c).angle() - start).rem_euclid(std::f64::consts::TAU);
        return (a.dist(b) > tol && (turn(pick) <= turn(b) || a.dist(pick) <= tol)).then_some(LinkGeom::Arc { c, a, b });
    }
    None
}

/// Whether nothing in the history up to sketch `sketch_id` (all of it without one) turns a body:
/// the other features are sketches on fixed planes and extrusions, all in the root component. A
/// Move, Mirror, pattern, component or plane at an angle can, and the line a sketch holds does not
/// say how the body lay when it was read, so a line now running another way is then no sign of
/// another edge (#37144). Suppressed features count: suppressing a Move turns its body back.
fn history_turns_no_body(doc: &Document, sketch_id: Option<u64>) -> bool {
    fn fixed(plane: &PlaneRef) -> bool {
        match plane {
            PlaneRef::Offset { base, .. } => fixed(base),
            other => matches!(other, PlaneRef::Origin { .. } | PlaneRef::Custom { .. }),
        }
    }
    let end = sketch_id.and_then(|id| doc.feature_index(id)).map_or(doc.features.len(), |i| i.saturating_add(1));
    doc.features.iter().take(end).all(|f| {
        f.component == 0
            && (sketch_id == Some(f.id)
                || matches!(&f.kind, crate::FeatureKind::Sketch { plane, .. } if fixed(plane))
                || matches!(f.kind, crate::FeatureKind::Extrude { .. } | crate::FeatureKind::SurfaceExtrude { .. }))
    })
}

/// What a numbered edge link of sketch `sketch_id` keeps to know that its source still lies as
/// it did ([`solidcraft_sketch::Link::read_planes`]): a digest of the planes of that sketch and
/// of the sketches extruded before it. Putting one of them on another plane turns a body, or the
/// direction the link holds, without leaving anything that turns in the history. `None` when the
/// history turns a body.
pub fn unturned_planes(doc: &Document, sketch_id: Option<u64>) -> Option<String> {
    if !history_turns_no_body(doc, sketch_id) {
        return None;
    }
    let end = sketch_id.and_then(|id| doc.feature_index(id)).map_or(doc.features.len(), |i| i.saturating_add(1));
    let extruded: std::collections::BTreeSet<u64> = doc
        .features
        .iter()
        .take(end)
        .filter_map(|f| match &f.kind {
            crate::FeatureKind::Extrude { sketch, .. } | crate::FeatureKind::SurfaceExtrude { sketch, .. } => Some(sketch.0),
            _ => None,
        })
        .collect();
    let planes: Vec<&PlaneRef> = doc
        .features
        .iter()
        .take(end)
        .filter_map(|f| match &f.kind {
            crate::FeatureKind::Sketch { plane, .. } if sketch_id == Some(f.id) || extruded.contains(&f.id) => Some(plane),
            _ => None,
        })
        .collect();
    serde_json::to_string(&planes).ok().map(|text| crate::config::payload_digest(&text))
}

/// The edge a numbered edge name meant when its number now finds edge `found`, which does not
/// run the way the link's straight line does. Numbers follow the axis along which the pieces
/// spread most, so a change of proportions renumbers them (#37144). It is the one edge with that
/// number along another axis that runs the way the line does. `None`, keeping `found`, when
/// `found` runs that way, when the link is not one straight line, or when no one edge does.
#[allow(clippy::too_many_arguments)]
fn edge_numbered_before_spread_turned(
    st: &ModelState,
    plane: &Plane,
    sk: &Sketch,
    link: &Link,
    body: &str,
    name: &str,
    found: usize,
    at: Vec3,
) -> Option<usize> {
    let wires: Vec<Vec<Vec3>> = sk.link_wires(&link.id).into_iter().filter_map(|i| sk.wires.get(i).map(|w| w.pts.clone())).collect();
    let geom: Vec<LinkGeom> = sk.link_curves(&link.id).into_iter().filter_map(|i| sk.curve_link_geom(i)).collect();
    let held = straight_direction(&wires, &geom)?;
    let in_space = link.kind == LinkKind::Include && !wires.is_empty();
    let runs_as_held = |edge: usize| {
        resolve_named_edge(st, plane, link.kind, body, edge, at, in_space)
            .ok()
            .and_then(|r| straight_direction(&r.wires, &r.geom))
            .is_some_and(|d| cad_geom::affine::directions_parallel(d.into(), held.into(), cad_geom::affine::PARALLEL_ANGLE))
    };
    if runs_as_held(found) {
        return None;
    }
    let target = st.body(body)?;
    let mut others = crate::naming::edges_numbered_along_any_axis(target, name).into_iter().filter(|e| *e != found && runs_as_held(*e));
    let one = others.next()?;
    others.next().is_none().then_some(one)
}

/// The direction of a link's reading that is one straight line: a 3D wire, or a line on the
/// sketch plane (in its coordinates). `None` for anything else.
fn straight_direction(wires: &[Vec<Vec3>], geom: &[LinkGeom]) -> Option<Vec3> {
    let d = match (wires, geom) {
        ([wire], []) => {
            let (a, b) = (*wire.first()?, *wire.last()?);
            let d = b - a;
            let tol = 1e-9 * d.len() * (1.0 + d.len());
            wire.iter().all(|p| cad_geom::vector::length(cad_geom::vector::cross((*p - a).into(), d.into())) <= tol).then_some(d)?
        }
        ([], [LinkGeom::Line(a, b)]) => {
            let d = *b - *a;
            Vec3::new(d.x, d.y, 0.0)
        }
        _ => return None,
    };
    (d.len() > 0.0).then_some(d)
}

/// A numbered revolve rim may have moved normal to the projection plane since it was
/// picked. Recover only the unique whole edge with the same verified face names, and only
/// when its exact projection still carries the saved arc. Distance in 3D is deliberately
/// not evidence here: projection discards that coordinate.
fn recover_projected_numbered_arc(doc: &Document, st: &ModelState, plane: &Plane, sk: &Sketch, link: &Link) -> Option<(Resolved, LinkGeom)> {
    let LinkSource::Edge { body, at } = &link.source else { return None };
    if !at.is_finite() {
        return None;
    }
    use crate::persistent_name::{Base, EdgeName, Role, Suffix};
    let read = EdgeName::parse(link.edge_name.as_deref()?).ok()?;
    let [left, right] = read.faces.as_slice() else { return None };
    let feature = left.made_by()?;
    if read.tie.is_some()
        || right.made_by() != Some(feature)
        || ![left, right]
            .iter()
            .all(|face| matches!(face.base, Base::Made { role: Role::Side { .. }, .. }) && matches!(face.suffixes.as_slice(), [Suffix::Numbered(_)]))
        || !matches!(doc.feature(feature.0)?.kind, crate::FeatureKind::Revolve { operation: crate::Operation::NewBody, .. })
    {
        return None;
    }
    let target = st.body(body).filter(|b| !b.body.is_mesh())?;
    let whole = crate::name_lookup::numbered_edge_whole_faces(link.edge_name.as_deref()?)?.join("|");
    let names = crate::naming::edge_name_index(target);
    let mut candidates = names.names.iter().enumerate().filter(|(_, name)| crate::persistent_name::same_edge(name, &whole));
    let (edge, _) = candidates.next()?;
    if candidates.next().is_some() {
        return None;
    }
    let hit = crate::naming::locate_edge(target, &whole, *at).ok()?;
    if !hit.verified || hit.edge != edge {
        return None;
    }
    let fresh = resolve_named_edge(st, plane, LinkKind::Project, body, edge, *at, false).ok()?;
    let arc = saved_numbered_arc(st, plane, sk, link, *at, &fresh)?;
    Some((fresh, arc))
}

/// Old extrusions could give pieces of a round wall the wrong profile curve's name. Recover
/// a projected arc only when its saved cap still meets a side from the same extrusion and
/// profile, through the exact saved pick, on one full circle carrying the saved arc.
fn recover_old_extruded_rim(
    doc: &Document,
    st: &ModelState,
    plane: &Plane,
    sk: &Sketch,
    link: &Link,
    source: &LinkSource,
) -> Option<(Resolved, LinkGeom)> {
    use crate::persistent_name::{Base, EdgeName, Role, Suffix};
    use solidcraft_kernel::EdgeCurveKind;

    let LinkSource::Edge { body, at } = source else { return None };
    let at = *at;
    let name = link.edge_name.as_deref()?;
    let read = EdgeName::parse(name).ok()?;
    let [left, right] = read.faces.as_slice() else { return None };
    let (side, cap) = if matches!(left.base, Base::Made { role: Role::Side { .. }, .. }) { (left, right) } else { (right, left) };
    let Base::Made { feature, role: Role::Side { profile, .. } } = &side.base else { return None };
    if read.tie.is_some()
        || !matches!(side.suffixes.as_slice(), [Suffix::Numbered(_)])
        || !matches!(cap.base, Base::Made { role: Role::Top | Role::Bottom | Role::Start | Role::End, .. })
        || !matches!(doc.feature(feature.0)?.kind, crate::FeatureKind::Extrude { operation: crate::Operation::Join, .. })
        || !at.is_finite()
    {
        return None;
    }
    let target = st.body(body).filter(|b| !b.body.is_mesh())?;
    let names = crate::naming::edge_name_index(target);
    if names.find_exact(name).is_some() {
        return None;
    }
    let cap = cap.stem();
    let mut candidates = names.names.iter().enumerate().filter_map(|(edge, name)| {
        let current = EdgeName::parse(name).ok()?;
        let [left, right] = current.faces.as_slice() else { return None };
        let (side, other) = if left.stem() == cap { (right, left) } else { (left, right) };
        let Base::Made { feature: made_by, role: Role::Side { profile: current_profile, .. } } = &side.base else { return None };
        if current.tie.is_some() || other.stem() != cap || made_by != feature || current_profile != profile || !side.suffixes.is_empty() {
            return None;
        }
        let EdgeCurveKind::Circle { radius, span, .. } = target.body.edge_curve(edge)?.kind() else { return None };
        let tol = 1e-8 * (1.0 + radius);
        let distance = solidcraft_kernel::edge_distance(&target.body, edge, at).ok().flatten()?;
        if (span - std::f64::consts::TAU).abs() > 1e-8 || !distance.is_finite() || distance > tol {
            return None;
        }
        let resolved = resolve_named_edge(st, plane, LinkKind::Project, body, edge, at, false).ok()?;
        let [LinkGeom::Circle(center, radius)] = resolved.geom.as_slice() else { return None };
        let arc = saved_arc_on_circle(sk, link, plane.to_local(at), *center, *radius)?;
        Some((resolved, arc))
    });
    candidates.next().filter(|_| candidates.next().is_none())
}

/// How far (times 1 + the spline's size) a held spline may lie from a fresh reading and still be
/// it with more knot copies: a removed copy moves the curve by at most 1e-12 (1 + size) (solidcore's
/// `EFF_ZERO`, certified), and a rim has hundreds; an edge an edit moved lies well outside.
const SAME_SPLINE_REL: f64 = 1e-9;

/// Whether `held` is `fresh` with more copies of its knots (see [`saved_spline_copies`]).
fn same_spline_more_copies(fresh: (&[Vec2], u8, &solidcraft_sketch::Nurbs), held: (&[Vec2], u8, &solidcraft_sketch::Nurbs)) -> bool {
    let ((fp, fd, fnu), (hp, hd, hnu)) = (fresh, held);
    let unweighted = |n: &solidcraft_sketch::Nurbs| n.weights.iter().all(|w| *w == 1.0);
    if fd != hd || fd < 2 || fp.len() >= hp.len() || !unweighted(fnu) || !unweighted(hnu) {
        return false;
    }
    if fnu.check(fp.len(), fd).is_err() || hnu.check(hp.len(), hd).is_err() {
        return false;
    }
    let d = usize::from(fd);
    // The knots within the domain with their copies, in order.
    let distinct = |knots: &[f64], n: usize| -> Option<Vec<(f64, usize)>> {
        let (lo, hi) = (*knots.get(d)?, *knots.get(n)?);
        let mut out: Vec<(f64, usize)> = Vec::new();
        for &u in knots.get(d..=n)? {
            match out.last_mut() {
                Some((v, m)) if *v == u => *m += 1,
                _ => out.push((u, 1)),
            }
        }
        (hi > lo).then_some(out)
    };
    let (Some(fk), Some(hk)) = (distinct(&fnu.knots, fp.len()), distinct(&hnu.knots, hp.len())) else { return false };
    let (Some(&(lo, _)), Some(&(hi, _))) = (hk.first(), hk.last()) else { return false };
    let ktol = 1e-12 * (hi - lo).max(lo.abs()).max(hi.abs());
    let (Some(&(flo, _)), Some(&(fhi, _))) = (fk.first(), fk.last()) else { return false };
    if (flo - lo).abs() > ktol || (fhi - hi).abs() > ktol {
        return false;
    }
    // Every fresh interior knot is a held one, with no more copies.
    let interior = |k: &[(f64, usize)]| k.get(1..k.len().saturating_sub(1)).unwrap_or_default().to_vec();
    let held_inner = interior(&hk);
    if !interior(&fk).iter().all(|(u, m)| held_inner.iter().any(|(v, c)| (u - v).abs() <= ktol && m <= c)) {
        return false;
    }
    let (min, max) = hp.iter().fold((Vec2::new(f64::INFINITY, f64::INFINITY), Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY)), |(a, b), p| {
        (Vec2::new(a.x.min(p.x), a.y.min(p.y)), Vec2::new(b.x.max(p.x), b.y.max(p.y)))
    });
    let tol = SAME_SPLINE_REL * (1.0 + (max.x - min.x).max(max.y - min.y));
    if !tol.is_finite() {
        return false;
    }
    hk.windows(2).all(|w| {
        let [(a, _), (b, _)] = *w else { return false };
        let steps = f64::from(fd) + 1.0;
        (0..=fd.saturating_add(1)).all(|j| {
            let t = ((a + (b - a) * f64::from(j) / steps) - lo) / (hi - lo);
            match (fnu.point(fp, fd, t), hnu.point(hp, hd, t)) {
                (Some(p), Some(q)) => p.dist(q) <= tol,
                _ => false,
            }
        })
    })
}

/// `geom` with each spline cut where link `id` holds it in pieces, and `names` with each cut
/// piece's name repeated for its pieces. A sketch saved before a projected edge was read as one
/// spline (a fillet's rail was hundreds of Hermite pieces, split by the sketch's control budget)
/// holds it as two or more splines meeting end to end, and names them from outside the link: a
/// profile's loop names `s1` and `s2`. The fresh reading is cut at its knot nearest each end the
/// held pieces meet at (it is the same curve, its knot copies fewer, so a knot is there), within
/// a thousandth of the spline's size: the saved pieces and everything built on them stay, as a
/// saved circle's halves do, also after an edit moved the edge a little. `geom` as it is when the
/// link holds fewer than two splines, when no spline passes through their ends at a knot, and
/// for a spline that would come out in more pieces than the link holds. With them, which held
/// curve each cut piece is (held index among the link's curves, piece index in the result): the
/// held pieces of that edge in order, when there are as many. They share the edge's name, which
/// alone cannot tell them apart, so they keep their ids by this.
fn saved_spline_pieces(sk: &Sketch, id: &str, geom: Vec<LinkGeom>, names: &[String]) -> (Vec<LinkGeom>, Vec<String>, Vec<(usize, usize)>) {
    let held_curves = sk.link_curves(id);
    let held_names = sk.link(id).map(|l| l.curve_edges.clone()).unwrap_or_default();
    // The held splines, by their index among the link's curves, with their ends.
    let held: Vec<(usize, [Vec2; 2])> = held_curves
        .iter()
        .enumerate()
        .filter_map(|(k, ci)| match &sk.curves.get(*ci)?.kind {
            CurveKind::Spline { pts, control: true, periodic: false, nurbs: Some(_), .. } => {
                Some((k, [sk.point(*pts.first()?)?, sk.point(*pts.last()?)?]))
            }
            _ => None,
        })
        .collect();
    if held.len() < 2 {
        return (geom, names.to_vec(), Vec::new());
    }
    let named = names.len() == geom.len();
    let mut out = Vec::with_capacity(geom.len());
    let mut out_names = Vec::with_capacity(names.len());
    let mut pieces_of = Vec::new();
    for (i, g) in geom.into_iter().enumerate() {
        let name = names.get(i).cloned().unwrap_or_default();
        // Only the held pieces of this edge (by its name) cut it: another edge's end near one
        // of its knots is no place to cut it.
        let ends: Vec<Vec2> = held.iter().filter(|(k, _)| !name.is_empty() && held_names.get(*k) == Some(&name)).flat_map(|(_, e)| *e).collect();
        let cut = match &g {
            LinkGeom::Spline { pts, control: true, degree, periodic: false, nurbs: Some(n) } if ends.len() >= 4 => {
                let spline = solidcraft_kernel::projection::PlanarSpline {
                    degree: usize::from(*degree),
                    knots: n.knots.clone(),
                    points: pts.clone(),
                    weights: n.weights.clone(),
                };
                solidcraft_kernel::projection::split_spline_at(&spline, &ends, 1e-3).ok().flatten().filter(|pieces| pieces.len() <= held.len())
            }
            _ => None,
        };
        let Some(pieces) = cut else {
            out.push(g);
            out_names.push(name);
            continue;
        };
        // The held pieces of the same edge, in the link's order (the order along the edge the
        // saved reading cut them in): the cut pieces are those, one for one, when as many.
        let same_edge: Vec<usize> = held.iter().map(|(k, _)| *k).filter(|k| !name.is_empty() && held_names.get(*k) == Some(&name)).collect();
        if same_edge.len() == pieces.len() {
            pieces_of.extend(same_edge.iter().enumerate().map(|(n, k)| (*k, out.len() + n)));
        }
        for p in pieces {
            out.push(LinkGeom::Spline {
                pts: p.points,
                control: true,
                degree: u8::try_from(p.degree).unwrap_or(3),
                periodic: false,
                nurbs: Some(solidcraft_sketch::Nurbs { knots: p.knots, weights: p.weights }),
            });
            out_names.push(name.clone());
        }
    }
    if !named {
        out_names = names.to_vec();
    }
    (out, out_names, pieces_of)
}

/// The curves a link to `source` `held`, each with the name of its edge ([`Sketch::curves_by_edge`]),
/// with the names those edges have on the model now, `names` being the ones just read: an edge beside
/// a round is named after the side it rounds, which can be drawn on other curves since (#26530).
/// `None` when no edge was renamed.
fn held_edges_now(st: &ModelState, source: &LinkSource, held: Vec<(String, String)>, names: &[String]) -> Option<Vec<(String, String)>> {
    use std::collections::BTreeSet;
    let read: BTreeSet<&str> = names.iter().map(String::as_str).collect();
    let gone: BTreeSet<String> =
        held.iter().filter(|(_, edge)| !edge.is_empty() && !read.contains(edge.as_str())).map(|(_, edge)| edge.clone()).collect();
    if gone.is_empty() {
        return None;
    }
    let mut now: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for body in source.bodies().into_iter().filter_map(|body| st.body(body)) {
        for (edge, name) in crate::name_lookup::edges_renamed(body, &gone) {
            if read.contains(name.as_str()) {
                now.entry(edge).or_default().insert(name);
            }
        }
    }
    if now.is_empty() {
        return None;
    }
    let renamed = held.into_iter().flat_map(|(curve, edge)| match now.get(&edge) {
        Some(named) => named.iter().map(|n| (curve.clone(), n.clone())).collect(),
        None => vec![(curve, edge)],
    });
    Some(renamed.collect())
}

/// Store the modelling operation's geometric images as document link state.
fn projection_links(geometry: Vec<solidcraft_kernel::projection::Projection>) -> Result<Vec<LinkGeom>> {
    use solidcraft_kernel::projection::Projection;
    geometry
        .into_iter()
        .map(|g| {
            Ok(match g {
                Projection::Segment(s) => {
                    LinkGeom::from_seg(&s).ok_or_else(|| DocError::Invalid("exact edge degree is not supported by a sketch".into()))?
                }
                Projection::Point(p) => LinkGeom::Point(p),
                Projection::Line(a, b) => LinkGeom::Line(a, b),
                Projection::Spline { spline, degree, implicit } => LinkGeom::Spline {
                    pts: spline.points,
                    control: true,
                    degree: u8::try_from(degree).map_err(|_| DocError::Invalid("exact edge degree is not supported by a sketch".into()))?,
                    periodic: false,
                    nurbs: (!implicit).then_some(solidcraft_sketch::Nurbs { knots: spline.knots, weights: spline.weights }),
                },
                Projection::Conic { a, apex, b, rho } => LinkGeom::Conic { a, apex, b, rho },
                Projection::Ellipse { center, major, minor } => LinkGeom::Ellipse { c: center, major, minor },
            })
        })
        .collect()
}

/// `edges` of `body` projected on `plane`: each exactly ([`exact_edges`]) or fitted to its
/// polyline in `mesh`.
///
/// With each piece, the persistent name of the edge it comes from, when
/// that name follows exact history (the faces it separates do, and it is not one of several edges
/// between them numbered by where they lie); empty otherwise, and for a mesh body.
fn projected_edges_named(body: &crate::ModelBody, mesh: &Mesh, plane: &Plane, edges: &[usize]) -> Result<(Vec<LinkGeom>, Vec<String>)> {
    let (mut out, owners) = projected_edges_owned(body, mesh, plane, edges)?;
    if body.body.is_mesh() {
        meet_at_shared_ends(&mut out, order::join_tolerance(mesh));
    }
    let named = (!body.body.is_mesh()).then(|| crate::name_lookup::BodyEdges::new(body));
    let name = |e: usize| named.as_ref().filter(|n| n.verified(e)).and_then(|n| n.name(e)).unwrap_or_default().to_string();
    let names = owners.into_iter().map(name).collect();
    Ok((out, names))
}

/// The names of `geom`'s pieces (see [`Resolved::edge_names`]) after a pass that keeps each piece
/// where it was unless it joins pieces together: kept while the pass gave as many pieces back.
fn names_kept(names: Vec<String>, before: usize, geom: &[LinkGeom]) -> Vec<String> {
    if names.len() == before && geom.len() == before { names } else { Vec::new() }
}

/// The persistent name of the model face each piece of an Intersect section `geom` lies on, in
/// the order of `geom` (empty where a piece lies on no one face, or the body is a mesh, which has
/// no named faces). The piece's midpoint is placed on the exact trimmed faces of `body`
/// ([`solidcraft_kernel::Body::face_at`]), no mesh, and only a name that follows exact history
/// is kept, as a projected edge's is. A face holding two pieces gives both the same
/// name, which a link then does not match by (see `Sketch::update_link_named_pieces`). All empty
/// when no piece is named, so a link with nothing to match by is read as before.
fn intersect_face_names(body: &crate::ModelBody, plane: &Plane, geom: &[LinkGeom]) -> Vec<String> {
    if body.body.is_mesh() || geom.is_empty() || geom.len() > 512 {
        return Vec::new();
    }
    let names: Vec<String> = geom
        .iter()
        .map(|g| g.curve_middle().and_then(|p| crate::naming::exact_face_name_at_body(body, plane.to_world(p))).unwrap_or_default())
        .collect();
    if names.iter().all(String::is_empty) { Vec::new() } else { names }
}

/// Where curve ends lie within `gap` of each other, moves them onto the first of them. A fitted
/// round's edges end a few 1e-5 mm short of their neighbours (#8284); the sketch only shares a
/// point between ends 1e-7 apart, and without it the outline has no closed profile.
fn meet_at_shared_ends(geom: &mut [LinkGeom], gap: f64) {
    let met = solidcraft_kernel::projection::meet_at_shared_ends(geom.iter().cloned().map(outline_piece).collect(), gap);
    for (g, m) in geom.iter_mut().zip(met) {
        *g = link_of_piece(m);
    }
}

/// Link geometry as an outline piece of the kernel's ([`solidcraft_kernel::projection::OutlinePiece`]), field
/// by field.
fn outline_piece(g: LinkGeom) -> solidcraft_kernel::projection::OutlinePiece {
    use solidcraft_kernel::projection::OutlinePiece as Piece;
    match g {
        LinkGeom::Point(p) => Piece::Point(p),
        LinkGeom::Line(a, b) => Piece::Line(a, b),
        LinkGeom::Circle(c, r) => Piece::Circle(c, r),
        LinkGeom::Arc { c, a, b } => Piece::Arc { c, a, b },
        LinkGeom::Conic { a, apex, b, rho } => Piece::Conic { a, apex, b, rho },
        LinkGeom::Ellipse { c, major, minor } => Piece::Ellipse { c, major, minor },
        LinkGeom::Spline { pts, control, degree, periodic, nurbs } => {
            Piece::Spline { pts, control, degree, periodic, nurbs: nurbs.map(|n| (n.knots, n.weights)) }
        }
    }
}

/// An outline piece of the kernel's as link geometry, field by field.
fn link_of_piece(g: solidcraft_kernel::projection::OutlinePiece) -> LinkGeom {
    use solidcraft_kernel::projection::OutlinePiece as Piece;
    match g {
        Piece::Point(p) => LinkGeom::Point(p),
        Piece::Line(a, b) => LinkGeom::Line(a, b),
        Piece::Circle(c, r) => LinkGeom::Circle(c, r),
        Piece::Arc { c, a, b } => LinkGeom::Arc { c, a, b },
        Piece::Conic { a, apex, b, rho } => LinkGeom::Conic { a, apex, b, rho },
        Piece::Ellipse { c, major, minor } => LinkGeom::Ellipse { c, major, minor },
        Piece::Spline { pts, control, degree, periodic, nurbs } => {
            LinkGeom::Spline { pts, control, degree, periodic, nurbs: nurbs.map(|(knots, weights)| solidcraft_sketch::Nurbs { knots, weights }) }
        }
    }
}

/// Each of `edges` projected on its own ([`projected_edges_named`] without the ends brought together).
/// A piece's two ends that [`at_vertices`] may move: a line's, an arc's or a conic's, and a
/// control spline's first and last point.
fn movable_ends(piece: &LinkGeom) -> [Option<Vec2>; 2] {
    match piece {
        LinkGeom::Line(a, b) | LinkGeom::Arc { a, b, .. } | LinkGeom::Conic { a, b, .. } => [Some(*a), Some(*b)],
        LinkGeom::Spline { pts, control: true, periodic: false, .. } if pts.len() >= 2 => [pts.first().copied(), pts.last().copied()],
        _ => [None, None],
    }
}

/// End `end` (0 or 1) of [`movable_ends`], to move.
fn movable_end_mut(piece: &mut LinkGeom, end: usize) -> Option<&mut Vec2> {
    match piece {
        LinkGeom::Line(a, b) | LinkGeom::Arc { a, b, .. } | LinkGeom::Conic { a, b, .. } => Some(if end == 0 { a } else { b }),
        LinkGeom::Spline { pts, control: true, periodic: false, .. } if pts.len() >= 2 => {
            if end == 0 {
                pts.first_mut()
            } else {
                pts.last_mut()
            }
        }
        _ => None,
    }
}

/// Which piece end (`(piece, end, point, tolerance)` of `candidates`) each vertex moves: the
/// nearest pairs within the end's tolerance first, each vertex and each end at most once.
/// Returns `(vertex, piece, end)`.
fn vertex_end_pairs(vertices: &[Vec2], candidates: &[(usize, usize, Vec2, f64)]) -> Vec<(usize, usize, usize)> {
    let mut pairs: Vec<(f64, usize, usize, usize)> = Vec::new();
    for &(k, end, p, tol) in candidates {
        for (vi, v) in vertices.iter().enumerate() {
            let d = p.dist(*v);
            if d <= tol {
                pairs.push((d, vi, k, end));
            }
        }
    }
    pairs.sort_by(|x, y| x.0.total_cmp(&y.0));
    let mut out: Vec<(usize, usize, usize)> = Vec::new();
    for (_, vi, k, end) in pairs {
        if !out.iter().any(|&(v, pk, pe)| v == vi || (pk, pe) == (k, end)) {
            out.push((vi, k, end));
        }
    }
    out
}

/// With each piece, the edge (of `edges`) it comes from.
fn projected_edges_owned(body: &crate::ModelBody, mesh: &Mesh, plane: &Plane, edges: &[usize]) -> Result<(Vec<LinkGeom>, Vec<usize>)> {
    let mut out = Vec::new();
    let mut owners = Vec::new();
    for (e, exact) in edges.iter().zip(exact_edges(body, plane, edges)?) {
        let before = out.len();
        match exact {
            Some(mut g) => {
                at_vertices(body, plane, *e, &mut g);
                out.extend(g);
            }
            None => {
                if let Some(pts) = mesh.edges.get(*e) {
                    out.extend(fit_world(plane, pts));
                }
            }
        }
        owners.resize(out.len().max(before), *e);
    }
    Ok((out, owners))
}

/// Edge `e`'s exact pieces `g` with their outer ends on the edge's vertices, where they lie
/// within the edge's and the reading's tolerance of them. An edge's curve need only pass within
/// its tolerance of its vertices, and an arc is read off a NURBS within the planar-edge
/// tolerance: one SMLib made (a shell's offset corner) ended 2e-6 mm from the line it meets, and
/// the two ends, not taken for one point, left the loop open, so an offset of one curve found
/// no chain to follow. The vertex is the point both edges share.
fn at_vertices(body: &crate::ModelBody, plane: &Plane, e: usize, g: &mut [LinkGeom]) {
    let Some(mut ends) = body.body.topology().edge_vertices(e).map(|v| v.to_vec()) else { return };
    // A closed edge starts and ends at one vertex: it moves one end, as any vertex does, and
    // the other stays where the curve has it (a fillet rim saved as one spline keeps its shape).
    ends.dedup();
    let vertices: Option<Vec<_>> = ends.iter().map(|v| body.body.vertex_point(*v as usize)).collect();
    let Some(vertices) = vertices else { return };
    let Some(edge_tolerance) = body.body.edge_tolerance(e) else { return };
    // The pieces are read within the planar-edge tolerance of the edge's curve, which passes
    // within its own tolerance of the vertices.
    let source_tolerance = ends.iter().filter_map(|v| body.body.vertex_tolerance(*v as usize)).fold(edge_tolerance, f64::max);
    let straight = body
        .body
        .edge_curve(e)
        .is_some_and(|c| matches!(c.kind(), solidcraft_kernel::EdgeCurveKind::Line | solidcraft_kernel::EdgeCurveKind::Polyline));
    let roundoff = vertices.iter().fold(plane.origin.len().max(1.), |s, v| s.max(v.len())) * f64::EPSILON * 256.;
    // Where the edge's curve itself ends, in the sketch: a free-form edge read as a line moves
    // only such an end. A STEP sliver's curve ended 4e-3 mm from its vertex (within its 1e-2 mm
    // tolerance), was read as a line, and with that end kept the face's loop stayed open.
    let curve_ends: Vec<Vec2> = if straight {
        Vec::new()
    } else {
        body.body
            .edge_curve(e)
            .map(|c| {
                let [t0, t1] = c.interval();
                [t0, t1].into_iter().filter_map(|t| c.point(t)).map(|p| plane.to_local(p)).collect()
            })
            .unwrap_or_default()
    };
    let at_curve_end = |p: Vec2| curve_ends.iter().any(|c| c.dist(p) <= body.body.planar_edges_tolerance() + roundoff);
    // Each vertex moves a piece end near it (the pieces' order and direction need not be the
    // edge's), nearest pairs first, and no end moves to two vertices: on a line shorter than the
    // tolerance, the second vertex would otherwise take back the end the first one moved.
    let vertices: Vec<Vec2> = vertices.into_iter().map(|v| plane.to_local(v)).collect();
    let mut candidates: Vec<(usize, usize, Vec2, f64)> = Vec::new();
    for (k, piece) in g.iter().enumerate() {
        let tol = source_tolerance + if matches!(piece, LinkGeom::Spline { .. }) { roundoff } else { body.body.planar_edges_tolerance() };
        // A collapsed free-form curve may attain a bound in its interior. Moving it to a nearby
        // source vertex could cut that extremum off again; an end where the curve itself ends is
        // its end, and moves.
        let curve_line = !straight && matches!(piece, LinkGeom::Line(..));
        for (end, p) in movable_ends(piece).into_iter().enumerate() {
            if let Some(p) = p.filter(|p| !curve_line || at_curve_end(*p)) {
                candidates.push((k, end, p, tol));
            }
        }
    }
    for (vi, k, end) in vertex_end_pairs(&vertices, &candidates) {
        if let (Some(v), Some(p)) = (vertices.get(vi), g.get_mut(k).and_then(|piece| movable_end_mut(piece, end))) {
            *p = *v;
        }
    }
    // An arc is its centre and two ends on one circle: with its ends moved, its centre moves to
    // the nearest point equally far from both (on their bisector), or the sketch would move an
    // end back off the vertex onto the circle through the other.
    for piece in g.iter_mut() {
        if let LinkGeom::Arc { c, a, b } = piece
            && let Some(across) = Vec2::new(a.y - b.y, b.x - a.x).normalized()
        {
            let mid = (*a + *b) * 0.5;
            *c = mid + across * (*c - mid).dot(across);
        }
    }
}

/// The persistent name of the edge an `Edge` reference resolved to, for its link to keep and
/// be found by from then on. None on a mesh body, whose edges have no names.
pub fn resolved_edge_name(st: &ModelState, r: &Resolved) -> Option<String> {
    let (LinkSource::Edge { body, at }, Some(index)) = (&r.source, r.edge_index) else { return None };
    st.body(body).filter(|body| !body.body.is_mesh())?.picked_edge_name(index, *at)
}

/// Whether the edge name `name` holds a face told apart from others by a number (`F2:top#2`). An
/// edge link keeps that the body had that piece when it was read ([`solidcraft_sketch::Link::numbered_piece`]).
pub fn names_numbered_piece(name: &str) -> bool {
    use crate::persistent_name::{EdgeName, Suffix};
    EdgeName::parse(name).is_ok_and(|edge| edge.faces.iter().any(|face| face.suffixes.iter().any(|s| matches!(s, Suffix::Numbered(_)))))
}

/// The persistent name of the face a curve made on one face resolved to
/// ([`LinkSource::on_one_face`]), for its link to keep ([`Link::keep_face`]) and be found by from
/// then on. None on a mesh body, for a name that does not find this very face again, and for one
/// that goes by a face's place in the kernel's order: such a link stays with its point.
pub fn resolved_curve_face_name(doc: &Document, st: &ModelState, r: &Resolved) -> Option<String> {
    let ((body, at), index) = (r.source.on_one_face()?, r.face_index?);
    let body = st.body(body).filter(|body| !body.body.is_mesh())?;
    let name = crate::naming::face_names(body).get(index).filter(|name| !name.is_empty()).cloned()?;
    if crate::name_lookup::names_place_in_order(doc, &name) {
        return None;
    }
    crate::naming::face_on_body(body, &name, at).is_some_and(|(found, _)| found == index).then_some(name)
}

/// A side of an intersection curve that is a face, as a curve made on that face alone, for what
/// names and finds the face of one ([`resolved_curve_face_name`], [`named_curve_face`]).
fn on_side(side: &LinkSource) -> Option<LinkSource> {
    let LinkSource::Face { body, at } = side else { return None };
    Some(LinkSource::Iso { body: body.clone(), at: *at, dir: String::new() })
}

/// The persistent names of the faces the sides of an intersection curve resolved to, for its link to
/// keep ([`Link::keep_sides`]) and be found by from then on. None for a side that is no face, and
/// for a face that gives no name to keep ([`resolved_curve_face_name`]).
pub fn resolved_side_names(doc: &Document, st: &ModelState, r: &Resolved) -> [Option<String>; 2] {
    let Some([a, b]) = r.source.sides() else { return [None, None] };
    [(a, r.side_faces[0]), (b, r.side_faces[1])].map(|(side, face_index)| {
        let on = Resolved { source: on_side(side)?, face_index: Some(face_index?), ..Default::default() };
        resolved_curve_face_name(doc, st, &on)
    })
}

/// The persistent name of the vertex a `Vertex` reference resolved to, for its link to keep and
/// be found by from then on. None on a mesh body, whose vertices have no names.
pub fn resolved_vertex_name(st: &ModelState, r: &Resolved) -> Option<String> {
    let (LinkSource::Vertex { body, at }, Some(index)) = (&r.source, r.vertex_index) else { return None };
    let body = st.body(body).filter(|body| !body.body.is_mesh())?;
    let names = crate::naming::vertex_name_index(body);
    names.names.get(index).filter(|name| !name.is_empty()).map(|name| crate::merged_side_names::named_by_line_at(body, name, *at))
}

/// What `name`, saved with a curve that `link` projected, finds on the link's bodies now, for
/// [`Sketch::find_kept_dimensions`]: an edge, or the face a section's curve lies on. A split or a
/// merge since then is followed, and so is a name written in an older form, by the faces the name
/// holds and never by where they lie. A numbered name (`~k`) was one of several edges between its
/// faces, told apart only by where they lay: the one edge left there may be another of them, so it is
/// a piece. `None` where nothing has the name any more, and on a mesh body.
pub fn saved_name_now(st: &ModelState, link: &Link, name: &str) -> Option<NameNow> {
    use crate::name_lookup::{BodyEdges, EdgeMatch};
    link.source.bodies().into_iter().find_map(|body| {
        let body = st.body(body).filter(|body| !body.body.is_mesh())?;
        let (names, one): (Vec<String>, bool) = if link.kind == LinkKind::Intersect {
            let (faces, one) = crate::drawing::dimension::faces_named(body, name);
            let names = crate::naming::face_names(body);
            (faces.into_iter().filter_map(|f| names.get(f).cloned()).collect(), one)
        } else {
            let edges = BodyEdges::new(body);
            let (found, one) = match edges.matching(name)? {
                EdgeMatch::Edge(edge) => {
                    let numbered = crate::piece_names::strip_edge_number(name).len() != name.len();
                    (vec![edge], !numbered || edges.name(edge) == Some(name))
                }
                EdgeMatch::Pieces(pieces) => (pieces, false),
            };
            (found.into_iter().filter_map(|e| edges.name(e).map(str::to_owned)).collect(), one)
        };
        match names.as_slice() {
            [] => None,
            [name] if one => Some(NameNow::One(name.clone())),
            _ => Some(NameNow::Pieces(names)),
        }
    })
}

fn lost(reference: &str) -> DocError {
    DocError::Unknown(format!("{reference} no longer exists"))
}

/// What `locate` finds of a link, and the body it is on: the link's body, or, when no body has that
/// name any more (it was joined into another), the one body it finds something on. `again` is asked
/// only when `locate` finds nothing on any body.
fn on_link_body<H>(
    st: &ModelState,
    body: &str,
    locate: impl Fn(&crate::ModelBody) -> Option<H>,
    again: impl Fn(&crate::ModelBody) -> Option<H>,
) -> Option<(String, H)> {
    if let Some(b) = st.body(body) {
        return locate(b).or_else(|| again(b)).map(|hit| (b.name.clone(), hit));
    }
    let solids = || st.bodies.iter().filter(|b| !b.body.is_mesh());
    let mut found: Vec<_> = solids().filter_map(|b| Some((b.name.clone(), locate(b)?))).take(2).collect();
    if found.is_empty() {
        found = solids().filter_map(|b| Some((b.name.clone(), again(b)?))).take(2).collect();
    }
    if found.len() == 1 { found.pop() } else { None }
}

/// The edge a link's stored name finds, and the body it is on ([`on_link_body`]).
fn locate_named_edge(st: &ModelState, kind: LinkKind, body: &str, name: &str, at: Vec3) -> Option<(String, crate::naming::EdgeHit)> {
    let project = matches!(kind, LinkKind::Project);
    let locate = |b: &crate::ModelBody| {
        let found = if project { crate::name_lookup::locate_projected_edge_from(b, body, name, at) } else { crate::naming::locate_edge(b, name, at) };
        found.ok()
    };
    on_link_body(st, body, locate, |b| project.then(|| crate::name_lookup::edge_of_face_whole_again(b, name, at)).flatten())
}

/// The vertex a link's stored name finds, and the body it is on ([`on_link_body`]).
fn locate_named_vertex(st: &ModelState, kind: LinkKind, body: &str, name: &str, at: Vec3) -> Option<(String, crate::naming::VertexHit)> {
    let project = matches!(kind, LinkKind::Project);
    let locate = |b: &crate::ModelBody| {
        let found = if project { crate::name_lookup::locate_projected_vertex(b, name, at) } else { crate::naming::locate_vertex(b, name, at) };
        found.ok()
    };
    on_link_body(st, body, locate, |b| project.then(|| crate::name_lookup::vertex_of_face_whole_again(b, name, at)).flatten())
}

/// The point of edge `index` of the solid `body` nearest `near`, on the edge's exact curve. Where
/// no one point is nearest, as from a circle's axis, or the kernel finds none, it is the edge's
/// middle, which no other edge shares. `None` for an edge that is not there or whose curve does not
/// evaluate.
fn point_on_edge(body: &crate::ModelBody, index: usize, near: Vec3) -> Result<Option<Vec3>> {
    match solidcraft_kernel::edge_closest_point(&body.body, index, near) {
        Ok(Some(at)) => Ok(Some(at)),
        // A stop is the user's: it ends the projection.
        Err(e @ solidcraft_kernel::api::KernelError::Stopped(_)) => Err(e.into()),
        Ok(None) | Err(_) => Ok(solidcraft_kernel::edge_middle(&body.body, index).ok().flatten()),
    }
}

/// The points a 3D wire of edge `index` of the solid `body` runs through: on the edge's exact
/// curve, at the tolerance the body is displayed at, from vertex to vertex.
fn edge_wire_points(body: &crate::ModelBody, index: usize) -> Option<Vec<Vec3>> {
    let shown = solidcraft_kernel::MeshTolerance { chord: body.display_tol(), angle: Some(crate::kernel::DISPLAY_ANGLE) };
    body.body.edge_polyline(index, &shown).ok()
}

/// An edge found by its persistent name: edge `index` of `body`, with the link's point `near`
/// moved onto it. A solid's edge is its exact curve; a mesh body's is a line of its mesh.
#[allow(clippy::too_many_arguments)]
fn resolve_named_edge(st: &ModelState, plane: &Plane, kind: LinkKind, body: &str, index: usize, near: Vec3, in_space: bool) -> Result<Resolved> {
    let target = st.body(body).ok_or_else(|| lost("named projection body"))?;
    let lookup = CacheLookup {
        plane: plane_bits(plane),
        kind: kind.into(),
        in_space,
        scan_fit: false,
        first: target,
        second: None,
        query: CacheQueryRef::NamedEdge { index, near: vec3_bits(near) },
    };
    if let Some(hit) = cache_get(&lookup) {
        return Ok(hit);
    }
    let (at, pts) = match crate::name_lookup::mesh_body_edges(target) {
        Some(mesh) => {
            let pts = mesh.edges.get(index).cloned().unwrap_or_default();
            let nearest = pts
                .windows(2)
                .filter_map(|w| Some(closest_on_segment(near, *w.first()?, *w.get(1)?)))
                .min_by(|a, b| a.dist(near).total_cmp(&b.dist(near)));
            (nearest, Some(pts))
        }
        // Only a 3D wire is drawn by points: a projection and a section read the exact curve.
        None if kind == LinkKind::Include => (point_on_edge(target, index, near)?, edge_wire_points(target, index)),
        None => (point_on_edge(target, index, near)?, Some(Vec::new())),
    };
    let (Some(at), Some(pts)) = (at, pts) else { return Err(lost("named projection edge")) };
    let (mut wires, mut exact) = (Vec::new(), Vec::new());
    // One edge per call: no budget to share, and a fresh one per link would reset per edge. `&mut 0`
    // reads no net over 4096 controls, exactly as before the cap rose.
    let planar = || Ok(exact_edges_within(target, plane, &[index], &mut 0)?.pop().flatten());
    let section = || edge_section(target, index, plane);
    let geom = edge_geom(plane, kind, in_space, planar, section, (pts, || edge_curves(Some(target), index)), &mut wires, &mut exact)?;
    if geom.is_empty() && wires.is_empty() {
        return Err(DocError::Invalid("named edge projects to nothing on this sketch plane".into()));
    }
    let source = LinkSource::Edge { body: body.into(), at };
    let resolved = Resolved { geom: merge_split_circles(geom), wires, exact, source, edge_index: Some(index), ..Default::default() };
    cache_insert(&lookup, resolved.clone());
    Ok(resolved)
}

/// An edge whose saved name finds nothing because a later cut put a vertex on it, read as the one
/// curve it still is (#22522). A cut whose tool only touches a round side leaves a vertex where
/// they touch: the edge is then two edges between the same two faces, named `…~1` and `…~2`, and
/// its own name answers to neither. The pieces are the ones a fillet takes for such a name
/// ([`crate::name_lookup::recover_split_edge`]): all the edges between those faces, in one
/// unbranched chain. Their projections must join into the one curve the whole edge projected to
/// ([`joined_pieces`]), so the link keeps that curve and everything built on it; where they do
/// not, the link stays lost.
///
/// Pinned by `a_projected_edge_keeps_its_curve_where_a_cut_put_a_vertex_on_it`: without it the
/// sketch fails, with every feature built on it.
fn resolve_split_edge(st: &ModelState, plane: &Plane, body: &str, name: &str, near: Vec3) -> Option<Resolved> {
    let split = |b: &crate::ModelBody| crate::name_lookup::recover_split_edge(b, name, near).map(|pieces| (b.name.clone(), pieces));
    // The link's body, or the one body that has the edge since it was joined into another, as
    // [`locate_named_edge`] looks for a whole one.
    let (body, pieces) = match st.body(body) {
        Some(b) => split(b)?,
        None => {
            let mut found = st.bodies.iter().filter(|b| !b.body.is_mesh()).filter_map(split);
            let one = found.next()?;
            found.next().is_none().then_some(one)?
        }
    };
    let mut curves = Vec::with_capacity(pieces.len());
    let mut nearest: Option<(f64, LinkSource)> = None;
    for piece in &pieces {
        let read = resolve_named_edge(st, plane, LinkKind::Project, &body, piece.edge, near, false).ok()?;
        let [curve] = read.geom.as_slice() else { return None };
        curves.push(curve.clone());
        let LinkSource::Edge { at, .. } = &read.source else { return None };
        let away = at.dist(near);
        if nearest.as_ref().is_none_or(|(least, _)| away < *least) {
            nearest = Some((away, read.source));
        }
    }
    Some(Resolved { geom: vec![joined_pieces(&curves)?], source: nearest?.1, ..Default::default() })
}

/// The one curve that `pieces`, the projections of one edge's pieces in any order, make together:
/// a line, an arc, a circle, or the spline they were cut from. `None` where they are of another
/// kind, lie on different curves or do not run end to end: a curve fitted over them would not be
/// the edge's own.
pub(crate) fn joined_pieces(pieces: &[LinkGeom]) -> Option<LinkGeom> {
    match pieces.first()? {
        LinkGeom::Line(..) => joined_lines(pieces),
        LinkGeom::Arc { .. } => joined_arcs(pieces),
        LinkGeom::Spline { .. } => joined_splines(pieces),
        _ => None,
    }
}

/// [`joined_pieces`] of straight pieces: the line they cover together, the way the first one runs.
fn joined_lines(pieces: &[LinkGeom]) -> Option<LinkGeom> {
    let ends = pieces.iter().map(|piece| if let LinkGeom::Line(a, b) = piece { Some((*a, *b)) } else { None }).collect::<Option<Vec<_>>>()?;
    split_curve::joined_segments(&ends).map(|(a, b)| LinkGeom::Line(a, b))
}

/// [`joined_pieces`] of arcs of one circle: the arc they make, or the whole circle.
fn joined_arcs(pieces: &[LinkGeom]) -> Option<LinkGeom> {
    let arc = |piece: &LinkGeom| if let &LinkGeom::Arc { c, a, b } = piece { Some(ArcPiece { centre: c, from: a, to: b }) } else { None };
    Some(match split_curve::joined_arcs(&pieces.iter().map(arc).collect::<Option<Vec<_>>>()?)? {
        JoinedArcs::Arc(ArcPiece { centre: c, from: a, to: b }) => LinkGeom::Arc { c, a, b },
        JoinedArcs::Circle { centre, radius } => LinkGeom::Circle(centre, radius),
    })
}

/// [`joined_pieces`] of an open spline cut at the vertex, such as a slanted circle's arc: the
/// kernel joins the pieces and takes the joints out again where the spline runs on through them,
/// so it comes back on as many control points as it had, each within the gap at the vertex.
/// Pieces that turn at the vertex are not one spline.
fn joined_splines(pieces: &[LinkGeom]) -> Option<LinkGeom> {
    use solidcraft_kernel::api::record::brep::Curve;
    let mut ends = Vec::with_capacity(pieces.len());
    let mut curves = Vec::with_capacity(pieces.len());
    let mut weighted = false;
    for piece in pieces {
        let LinkGeom::Spline { pts, control: true, periodic: false, nurbs: Some(nurbs), .. } = piece else { return None };
        ends.push((*pts.first()?, *pts.last()?));
        weighted |= !nurbs.weights.is_empty();
        let weights = nurbs.weights.iter().copied().chain(std::iter::repeat(1.0));
        let homogeneous = pts.iter().zip(weights).map(|(p, w)| [p.x * w, p.y * w, 0.0, w]).collect();
        curves.push((pts, Curve::RationalSpline { knots: nurbs.knots.clone(), homogeneous }));
    }
    let (order, closed) = split_curve::end_to_end(&ends)?;
    if closed {
        return None;
    }
    let near = split_curve::end_gap(ends.iter().flat_map(|(a, b)| [a.len(), b.len()]).fold(0.0, f64::max));
    let mut order = order.into_iter().filter_map(|i| curves.get(i));
    let mut last = order.next()?;
    let mut whole = last.1.clone();
    for next in order {
        if !split_curve::runs_on(last.0, next.0) {
            return None;
        }
        whole = solidcraft_kernel::curves::join_curves(&whole, &next.1, near).ok()?;
        last = next;
    }
    let Curve::RationalSpline { knots, homogeneous } = crate::project3d::without_smooth_joints(&whole, near) else { return None };
    let degree = u8::try_from(knots.len().checked_sub(homogeneous.len() + 1)?).ok()?;
    let (pts, weights): (Vec<_>, Vec<_>) = homogeneous.into_iter().map(|[x, y, _, w]| (Vec2::new(x / w, y / w), w)).unzip();
    let nurbs = solidcraft_sketch::Nurbs { knots, weights: if weighted { weights } else { Vec::new() } };
    nurbs.check(pts.len(), degree).ok()?;
    Some(LinkGeom::Spline { pts, control: true, degree, periodic: false, nurbs: Some(nurbs) })
}

/// A vertex found by its persistent name: vertex `index` of `body` at its evaluated point `at`.
/// No `index` for a saved vertex that is now a point inside a whole edge
/// ([`crate::name_lookup::vertex_inside_whole_edge`]).
fn resolve_named_vertex(plane: &Plane, kind: LinkKind, body: &str, index: Option<usize>, at: Vec3, in_space: bool) -> Result<Resolved> {
    if !at.is_finite() {
        return Err(lost("named projection vertex"));
    }
    let (mut wires, mut exact) = (Vec::new(), Vec::new());
    let geom = include_point(plane, kind, at, in_space, &mut wires, &mut exact);
    Ok(Resolved { geom, wires, exact, source: LinkSource::Vertex { body: body.into(), at }, vertex_index: index, ..Default::default() })
}

#[allow(clippy::too_many_arguments)]
fn resolve_named_face(
    st: &ModelState,
    plane: &Plane,
    kind: LinkKind,
    body: &str,
    index: usize,
    at: Vec3,
    skip: &std::collections::BTreeSet<usize>,
    in_space: bool,
    scan_fit: bool,
) -> Result<Resolved> {
    let target = st.body(body).ok_or_else(|| lost("named projection body"))?;
    let lookup = CacheLookup {
        plane: plane_bits(plane),
        kind: kind.into(),
        in_space,
        scan_fit: scan_fit && kind == LinkKind::Intersect && shaded_flat(target),
        first: target,
        second: None,
        query: CacheQueryRef::NamedFace { index, at: vec3_bits(at), skip },
    };
    if let Some(hit) = cache_get(&lookup) {
        return Ok(hit);
    }
    let mesh = target.mesh();
    if mesh.triangles.len() > 2_000_000 || mesh.edges.len() > 2_000_000 {
        return Err(DocError::Invalid("named face projection work limit exceeded".into()));
    }
    let face_index = Some(index);
    let index = u32::try_from(index).map_err(|_| DocError::Invalid("named projection face index exceeds limit".into()))?;
    let mut section_mesh_faces = 0;
    let mut used_scan_fit = false;
    let mut edge_names = Vec::new();
    let mut wires = Vec::new();
    let mut exact = Vec::new();
    let geom = if kind == LinkKind::Intersect {
        match exact_face_section(target, plane, index)? {
            Some(exact) => exact,
            None => {
                section_mesh_faces = usize::from(!target.body.is_mesh());
                let flat = shaded_flat(target);
                used_scan_fit = flat && scan_fit;
                section(plane, &mesh, Some(index), flat, scan_fit)
            }
        }
    } else {
        let edges: Vec<usize> = projection_face_edges(target, &mesh, index, plane)?.into_iter().filter(|e| !skip.contains(e)).collect();
        if kind == LinkKind::Include
            && let Some((face_wires, face_exact)) = include_face_edges(target, &mesh, &edges, plane, in_space)
        {
            wires = face_wires;
            exact = face_exact;
            Vec::new()
        } else {
            let (geom, names) = projected_edges_named(target, &mesh, plane, &edges)?;
            let (geom, names) = closed_by_silhouettes(target, plane, index as usize, geom, names);
            let before = geom.len();
            let geom = merge_split_circles(geom);
            let geom = if certified_planar_construction(target, index as usize) { merge_family_lines(geom)? } else { geom };
            edge_names = names_kept(names, before, &geom);
            geom
        }
    };
    if geom.is_empty() && wires.is_empty() {
        return Err(DocError::Invalid("named face projects to nothing on this sketch plane".into()));
    }
    let resolved = Resolved {
        section_mesh_faces,
        geom,
        wires,
        exact,
        source: LinkSource::Face { body: body.into(), at },
        face_index,
        edge_names,
        scan_fit: used_scan_fit,
        ..Default::default()
    };
    cache_insert(&lookup, resolved.clone());
    Ok(resolved)
}

/// Whether `edge` of `body` has one face on both its sides ([`order::face_edges`]).
fn is_slit(body: &crate::ModelBody, edge: usize) -> bool {
    body.body.topology().edge_face_pair(edge).is_some_and(|[a, b]| a == b)
}

fn projection_face_edges(body: &crate::ModelBody, mesh: &Mesh, index: u32, plane: &Plane) -> Result<Vec<usize>> {
    let shell_plane = body
        .body
        .face_sources()
        .and_then(|sources| sources.get(index as usize))
        .is_some_and(|source| matches!(source, Some(solidcraft_kernel::FaceSource::ShellPlanar { .. })));
    let slit = |edge: usize| is_slit(body, edge);
    if shell_plane { order::raw_face_edges(mesh, index, plane, &slit) } else { order::face_edges(mesh, index, plane, &slit) }
}

fn certified_planar_construction(body: &crate::ModelBody, index: usize) -> bool {
    body.body.face_sources().and_then(|sources| sources.get(index)).is_some_and(|source| {
        matches!(
            source,
            Some(
                solidcraft_kernel::FaceSource::ShellPlanar { producer: Some(_), .. }
                    | solidcraft_kernel::FaceSource::Box { producer: Some(_), .. }
                    | solidcraft_kernel::FaceSource::CylinderCap { .. }
                    | solidcraft_kernel::FaceSource::CertifiedExtrudeSide { plane: Some(_), .. }
                    | solidcraft_kernel::FaceSource::CertifiedExtrudeCap { .. }
            )
        )
    })
}

pub fn resolve_anchored_face(doc: &Document, st: &ModelState, plane: &Plane, kind: LinkKind, anchor: &crate::FaceAnchor) -> Result<Resolved> {
    resolve_anchored_face_omitting(doc, st, plane, kind, anchor, &std::collections::BTreeSet::new(), false)
}

#[allow(clippy::too_many_arguments)]
fn resolve_anchored_face_omitting(
    doc: &Document,
    st: &ModelState,
    plane: &Plane,
    kind: LinkKind,
    anchor: &crate::FaceAnchor,
    skip: &std::collections::BTreeSet<usize>,
    in_space: bool,
) -> Result<Resolved> {
    let body = doc.anchored_body(st, &anchor.target).ok_or_else(|| lost("anchored projection body"))?;
    // The sketch's plane says when the face was found by fallback; its projection follows it.
    let (indices, _) = doc.anchored_face_indices_in(st, body, &anchor.target, plane)?;
    let mut resolved = resolve_face_indices(st, plane, kind, &body.name, &indices, skip, None, in_space)?;
    // The link keeps the body it was attached on: a face a join split off with a piece of it is
    // found there again, and back on that body once the piece rejoins it.
    if let LinkSource::Face { body, .. } = &mut resolved.source {
        body.clone_from(&anchor.target.body);
    }
    Ok(resolved)
}

/// The one piece of an attached face, among the pieces its anchor finds, that holds the point the
/// link `source` saved (a point inside the face when the link was last read), read alone. A cut
/// that splits the face leaves each piece with its name and certificate; when their outline
/// together no longer matches the link, the piece it was read at is the face. The point is laid
/// on each piece's exact plane (the face may have moved along its normal) and must lie inside that
/// piece's exact trim: the nearest piece is not taken for it. `None` when the anchor finds one
/// piece or none, or when no piece or several hold the point.
#[allow(clippy::too_many_arguments)]
fn anchored_picked_piece(
    doc: &Document,
    st: &ModelState,
    plane: &Plane,
    kind: LinkKind,
    anchor: &crate::FaceAnchor,
    source: &LinkSource,
    skip: &std::collections::BTreeSet<usize>,
    in_space: bool,
) -> Option<Resolved> {
    let LinkSource::Face { at: pick, .. } = source else { return None };
    let pick = *pick;
    let body = doc.anchored_body(st, &anchor.target)?;
    let (indices, _) = doc.anchored_face_indices_in(st, body, &anchor.target, plane).ok()?;
    if indices.len() < 2 || indices.len() > 10_000 || !pick.is_finite() || body.body.is_mesh() {
        return None;
    }
    let tolerance = (body.body.size() * 1e-7).max(1e-6);
    let holds = |i: usize| {
        body.body
            .planar_face(i)
            .is_some_and(|face| matches!(body.body.point_lies_on_face(i, face.to_world(face.to_local(pick)), tolerance), Ok(Some(_))))
    };
    let mut holding = indices.iter().copied().filter(|i| holds(*i));
    let (Some(piece), None) = (holding.next(), holding.next()) else { return None };
    let mut resolved = resolve_face_indices(st, plane, kind, &body.name, &[piece], skip, None, in_space).ok()?;
    if let LinkSource::Face { body, .. } = &mut resolved.source {
        body.clone_from(&anchor.target.body);
    }
    Some(resolved)
}

/// Project explicitly selected current face indices, without claiming persistent provenance.
/// Callers retaining a link must supply their own replay identity policy. The edges in `skip`
/// (a face link's deleted members) are left out. `pieces`, when given, receives each projected
/// source edge with the geometry it gives the sketch ([`face_link_edges`]). `in_space` is a link
/// that keeps its source in 3D space: its edges stay 3D wires even where they lie in the sketch
/// plane (#27440).
#[allow(clippy::too_many_arguments)]
pub fn resolve_face_indices(
    st: &ModelState,
    plane: &Plane,
    kind: LinkKind,
    body_name: &str,
    indices: &[usize],
    skip: &std::collections::BTreeSet<usize>,
    pieces: Option<&mut Vec<EdgePieces>>,
    in_space: bool,
) -> Result<Resolved> {
    let body = st.body(body_name).ok_or_else(|| lost("projection body"))?;
    let lookup = pieces.is_none().then(|| CacheLookup {
        plane: plane_bits(plane),
        kind: kind.into(),
        in_space,
        scan_fit: kind == LinkKind::Intersect && shaded_flat(body),
        first: body,
        second: None,
        query: CacheQueryRef::FaceIndices { indices, skip },
    });
    if let Some(lookup) = &lookup
        && let Some(hit) = cache_get(lookup)
    {
        return Ok(hit);
    }
    let mesh = body.mesh();
    if mesh.triangles.len() > 2_000_000 || indices.len() > 10_000 {
        return Err(DocError::Invalid("anchored projection work limit exceeded".into()));
    }
    let work = mesh.triangles.len().saturating_add(mesh.edges.len()).saturating_mul(indices.len());
    if work > 10_000_000 {
        return Err(DocError::Invalid("anchored projection aggregate work limit exceeded".into()));
    }
    let selected: std::collections::BTreeSet<_> = indices.iter().copied().collect();
    let mut section_mesh_faces = 0;
    let mut geometry = Vec::new();
    let mut edge_names = Vec::new();
    let mut wires = Vec::new();
    let mut exact = Vec::new();
    if kind == LinkKind::Intersect {
        let faces = indices
            .iter()
            .map(|index| u32::try_from(*index).map_err(|_| DocError::Invalid("anchored face index exceeds format bounds".into())))
            .collect::<Result<Vec<_>>>()?;
        for (index, exact) in faces.iter().zip(exact_face_sections(body, plane, &faces)?) {
            match exact {
                Some(exact) => geometry.extend(exact),
                None => {
                    section_mesh_faces += usize::from(!body.body.is_mesh());
                    geometry.extend(section(plane, &mesh, Some(*index), shaded_flat(body), true));
                }
            }
        }
    } else {
        let edges = if let [index] = indices {
            projection_face_edges(
                body,
                &mesh,
                u32::try_from(*index).map_err(|_| DocError::Invalid("face index exceeds format bounds".into()))?,
                plane,
            )?
        } else {
            order::family_edges(&mesh, &selected, plane, &|edge| is_slit(body, edge))?
        };
        let edges: Vec<usize> = edges.into_iter().filter(|e| !skip.contains(e)).collect();
        if kind == LinkKind::Include
            && pieces.is_none()
            && let Some((face_wires, face_exact)) = include_face_edges(body, &mesh, &edges, plane, in_space)
        {
            wires = face_wires;
            exact = face_exact;
        } else {
            if let Some(out) = pieces {
                // Each edge's pieces as the link has them: a circle whose two edges fit to the same
                // half is made whole again across all of them (`merge_split_circles`), keeping which
                // edge each is of. Each edge is read as `projected_edges_named` reads it.
                let edges_named = crate::naming::edge_name_index(body);
                let mut owner = Vec::new();
                let mut flat = Vec::new();
                for (k, (e, exact)) in edges.iter().zip(exact_edges(body, plane, &edges)?).enumerate() {
                    let fitted = || mesh.edges.get(*e).map(|pts| fit_world(plane, pts)).unwrap_or_default();
                    // With the ends on the edge's vertices as the link's own pieces have them
                    // ([`projected_edges_owned`]), so a piece is the link's geometry to the digit.
                    let edge_geom = match exact {
                        Some(mut g) => {
                            at_vertices(body, plane, *e, &mut g);
                            g
                        }
                        None => fitted(),
                    };
                    for g in edge_geom {
                        owner.push(k);
                        flat.push(g);
                    }
                }
                *out = edges
                    .iter()
                    .map(|e| {
                        let name = edges_named.names.get(*e).cloned().unwrap_or_default();
                        let faces_exact =
                            mesh.edge_faces.get(*e).is_some_and(|fs| fs.iter().all(|f| crate::naming::face_name_exact(body, *f as usize)));
                        EdgePieces { exact: !name.is_empty() && faces_exact, name, geom: Vec::new() }
                    })
                    .collect();
                for (k, g) in owner.into_iter().zip(merge_split_circles(flat)) {
                    if let Some(edge) = out.get_mut(k) {
                        edge.geom.push(g);
                    }
                }
            }
            let (pieces, names) = projected_edges_named(body, &mesh, plane, &edges)?;
            // Only a single face's pieces are named: a family's edges are its outline, not one face's.
            let pieces = if let [index] = indices {
                let (pieces, names) = closed_by_silhouettes(body, plane, *index, pieces, names);
                edge_names = names;
                pieces
            } else {
                pieces
            };
            geometry.extend(pieces);
        }
    }
    if kind != LinkKind::Intersect
        && !geometry.is_empty()
        && (indices.len() > 1 || indices.first().is_some_and(|index| certified_planar_construction(body, *index)))
    {
        let before = geometry.len();
        geometry = merge_family_lines(geometry)?;
        edge_names = names_kept(edge_names, before, &geometry);
    }
    let point = mesh
        .triangles
        .iter()
        .zip(&mesh.tri_face)
        .find_map(|(triangle, face)| selected.contains(&(*face as usize)).then(|| mesh.tri(triangle)).flatten().map(|[a, b, c]| (a + b + c) / 3.0))
        .ok_or_else(|| lost("anchored projection face"))?;
    if geometry.is_empty() && wires.is_empty() {
        return Err(lost("anchored projection boundaries"));
    }
    let resolved = Resolved {
        section_mesh_faces,
        geom: merge_split_circles(geometry),
        wires,
        exact,
        source: LinkSource::Face { body: body.name.clone(), at: point },
        moved: false,
        face_index: if indices.len() == 1 { indices.first().copied() } else { None },
        side_faces: [None; 2],
        edge_index: None,
        vertex_index: None,
        edge_names,
        scan_fit: kind == LinkKind::Intersect && shaded_flat(body),
        closed_control_spline: false,
        cut_at_edge: false,
    };
    if let Some(lookup) = &lookup {
        cache_insert(lookup, resolved.clone());
    }
    Ok(resolved)
}

/// Diagnostic metadata only: it never changes the section or its matching policy.
fn section_mesh_warning(faces: usize, source: &LinkSource, doc: &Document) -> Option<String> {
    (faces > 0).then(|| {
        format!(
            "projected {}: {faces} faces were cut from the display mesh because their exact section could not be made",
            source.describe_with(&|id| doc.feature_label(id))
        )
    })
}

/// Whether nothing outside sketch `id` names its curves: every feature built from it takes the
/// faces its links outline (a face extrude's sketch), and no sketch projects its curves.
pub(crate) fn sketch_curves_unnamed(doc: &Document, id: u64) -> bool {
    doc.features.iter().filter(|g| g.id != id).all(|g| {
        if let crate::FeatureKind::Sketch { sketch, .. } = &g.kind
            && sketch.links.iter().any(|l| source_sketches(&l.source).is_ok_and(|ids| ids.contains(&id)))
        {
            return false;
        }
        let refs = g.kind.input_sketches().into_iter().filter(|s| *s == id).count();
        let sels: Vec<_> = g.kind.profile_sels().into_iter().filter(|(s, _)| *s == id).collect();
        sels.len() == refs && sels.iter().all(|(_, sel)| matches!(sel, crate::ProfileSel::LinkedFaces { .. }))
    })
}

/// Whether a feature's profile is picked by a curve that sketch `id` had `before` and has no more
/// in `now`.
fn profile_curves_dropped(doc: &Document, id: u64, before: &Sketch, now: &Sketch) -> bool {
    let kept: std::collections::BTreeSet<&str> = now.curves.iter().map(|curve| curve.id.as_str()).collect();
    let dropped: Vec<&str> = before.curves.iter().map(|curve| curve.id.as_str()).filter(|curve| !kept.contains(curve)).collect();
    !dropped.is_empty()
        && doc
            .features
            .iter()
            .flat_map(|feature| feature.kind.profile_sels())
            .any(|(sketch, profiles)| sketch == id && profile_names_curve(profiles, &|curve| dropped.contains(&curve)))
}

/// Whether `profiles` finds a profile by a curve `is` takes. The forms that name no curve (every
/// profile, an index, a point, a link of the sketch) are found without one.
fn profile_names_curve(profiles: &crate::ProfileSel, is: &dyn Fn(&str) -> bool) -> bool {
    use crate::ProfileSel as Sel;
    match profiles {
        Sel::Curves { loops, .. } => loops.iter().flatten().any(|curve| is(curve)),
        Sel::SidedCurves { loops } => loops.iter().flatten().any(|sided| is(&sided.curve)),
        Sel::WholeBoundaries { profiles } => {
            profiles.iter().any(|profile| profile.outer.iter().chain(profile.holes.iter().flatten()).any(|curve| is(curve)))
        }
        Sel::Mixed { picks } => picks.iter().any(|pick| profile_names_curve(pick, is)),
        Sel::All
        | Sel::DrawnMaterial
        | Sel::DrawnMaterialFilled
        | Sel::Indices { .. }
        | Sel::OffsetBoundaries { .. }
        | Sel::Points { .. }
        | Sel::TextRegions { .. }
        | Sel::LinkedFaces { .. } => false,
    }
}

/// [`refresh_links`] for a sketch attached to a face by `anchor`.
pub fn refresh_face_anchor_links(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    st: &ModelState,
    plane: &Plane,
    sk: &mut Sketch,
    anchor: &crate::FaceAnchor,
) -> Result<Vec<String>> {
    refresh_links_in(doc, vals, st, plane, sk, Some(anchor), LostNames::Fail, None)
}

/// What a link kept by the name of a face or edge does when the name finds nothing any more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LostNames {
    /// The sketch fails, naming every such link ([`DocError::LostProjections`]). Only a link the
    /// design was saved with as lost already keeps the geometry it was saved with, and says so:
    /// the features after it were built from that geometry (#11675).
    Fail,
    /// The link is marked lost and keeps its last geometry, with a warning naming it.
    /// No other face or edge is taken for it. Only for a failed sketch built to be shown, or to
    /// check what it fails for (#12085), never for the evaluation the features after it build from.
    Mark,
}

/// [`refresh_links`] (or [`refresh_face_anchor_links`] with `anchor`) for a sketch evaluated in
/// `frame`, as [`resolve_at`] takes it.
pub fn refresh_links_at(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    st: &ModelState,
    plane: &Plane,
    sk: &mut Sketch,
    anchor: Option<&crate::FaceAnchor>,
    frame: Option<&(u64, crate::Mat)>,
) -> Result<Vec<String>> {
    refresh_links_in(doc, vals, st, plane, sk, anchor, LostNames::Fail, frame)
}

/// [`refresh_sketch_links_with`] for a caller that has only the model before the sketch: a link
/// to an exact placement reads that same model, in the component of `frame` (the root without one).
#[allow(clippy::too_many_arguments)]
fn refresh_links_in(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    st: &ModelState,
    plane: &Plane,
    sk: &mut Sketch,
    anchor: Option<&crate::FaceAnchor>,
    lost_names: LostNames,
    frame: Option<&(u64, crate::Mat)>,
) -> Result<Vec<String>> {
    let placed = Placed { raw: st, component: frame.map_or(0, |(component, _)| *component) };
    refresh_sketch_links_with(doc, vals, placed, st, plane, sk, anchor, lost_names, frame, None)
}

/// Remove degree-two straight stations introduced by coplanar face subdivision.
/// The walk uses endpoint incidence; geometric sorting does not imply adjacency.
fn merge_family_lines(geom: Vec<LinkGeom>) -> Result<Vec<LinkGeom>> {
    let ends = |curve: &LinkGeom| match curve {
        LinkGeom::Line(a, b) | LinkGeom::Arc { a, b, .. } | LinkGeom::Conic { a, b, .. } => Some((*a, *b)),
        LinkGeom::Spline { pts, periodic: false, .. } => pts.first().zip(pts.last()).map(|(a, b)| (*a, *b)),
        _ => None,
    };
    let scale = geom.iter().filter_map(&ends).flat_map(|(a, b)| [a.len(), b.len()]).fold(1., f64::max);
    let tol = scale * f64::EPSILON * 512.;
    let stations = cad_geom::endpoint_incidence::EndpointIncidence2::new(
        geom.iter().enumerate().filter_map(|(index, curve)| ends(curve).map(|(a, b)| (index, [a, b]))),
        tol,
    );
    let mut used = vec![false; geom.len()];
    let mut result = Vec::new();
    for (index, curve) in geom.iter().enumerate() {
        if used.get(index).copied().unwrap_or(true) {
            continue;
        }
        if let Some(slot) = used.get_mut(index) {
            *slot = true;
        }
        let LinkGeom::Line(a, b) = curve else {
            result.push(curve.clone());
            continue;
        };
        let mut endpoints = [*a, *b];
        for side in 0..2 {
            let mut current = index;
            for _ in 0..geom.len() {
                let Some(point) = endpoints.get(side).copied() else { break };
                let Some([one, two]) = stations.degree_two(point) else { break };
                let other = if one == current {
                    two
                } else if two == current {
                    one
                } else {
                    break;
                };
                if used.get(other).copied().unwrap_or(true) {
                    break;
                }
                let Some(LinkGeom::Line(a, b)) = geom.get(other) else { break };
                let next = if a.dist(point) <= tol { *b } else { *a };
                let Some(opposite) = endpoints.get(1 - side).copied() else { break };
                let (Some(incoming), Some(outgoing)) = ((point - opposite).normalized(), (next - point).normalized()) else { break };
                if incoming.dot(outgoing) <= 0. || incoming.cross(outgoing).abs() > f64::EPSILON * 512. {
                    break;
                }
                if let Some(slot) = used.get_mut(other) {
                    *slot = true;
                }
                if let Some(slot) = endpoints.get_mut(side) {
                    *slot = next;
                }
                current = other;
            }
        }
        if let (Some(a), Some(b)) = (endpoints.first(), endpoints.get(1)) {
            result.push(LinkGeom::Line(*a, *b));
        }
    }
    Ok(result)
}

/// Re-resolve the links of a sketch in a design without placed components: `st` is both the
/// model before the sketch and its component's view of it. Returns warnings for lost, moved or
/// rebuilt links; lost links keep their last geometry. A link kept by the name of a face or edge
/// that no longer finds exactly that face or edge is not lost: the sketch fails, naming every such
/// link ([`DocError::LostProjections`]).
pub fn refresh_links(doc: &Document, vals: &BTreeMap<String, Value>, st: &ModelState, plane: &Plane, sk: &mut Sketch) -> Result<Vec<String>> {
    refresh_links_in(doc, vals, st, plane, sk, None, LostNames::Fail, None)
}

/// Lay every text that runs along a curve of its sketch along that curve as the solve left it.
/// The texts are laid out with the other links, before the solve, which can move their path (a
/// path dimensioned from a parameter): without this a text followed its path one evaluation
/// late. The warnings for texts that no longer lay out.
pub(crate) fn relay_path_texts(sk: &mut Sketch) -> Vec<String> {
    let texts: Vec<(String, LinkSource)> = sk
        .links
        .iter()
        .filter(|l| !l.lost && matches!(&l.source, LinkSource::Text { style, .. } if style.path.is_some()))
        .map(|l| (l.id.clone(), l.source.clone()))
        .collect();
    let mut warn = Vec::new();
    for (id, source) in texts {
        match sk.saved_text_source_geometry_for(&id, &source) {
            Ok((geom, _)) if geom.is_empty() => warn.push(format!("the {} makes no outline", source.describe())),
            Ok((_, Some(note))) if !sk.link_curves(&id).is_empty() => {
                warn.push(format!("{}: kept saved outlines: {}", source.describe(), note.reason()));
            }
            // (A missing font was told when the links were set, before the solve.)
            Ok((geom, _)) => match sk.update_link(&id, &geom) {
                Ok(_) => {
                    if sk.is_closed_group_text_link(&id) {
                        sk.recapture_group_text(&id);
                    }
                }
                Err(e) => warn.push(format!("{}: {e}", source.describe())),
            },
            Err(e) => warn.push(format!("{}: {e}", source.describe())),
        }
    }
    warn
}

/// What links to an exact placement of another component are resolved with: the model before
/// the sketch in each component's own frame (`raw`, as evaluation builds it) and the sketch's
/// component. Other links read the model as that component sees it.
#[derive(Clone, Copy)]
pub struct Placed<'a> {
    pub raw: &'a ModelState,
    pub component: u64,
}

/// "A:2/B:1": the names of a placement path's occurrences (an unknown id as `#id`).
pub fn path_label(doc: &Document, path: &[u64]) -> String {
    if path.is_empty() {
        return "the design".into();
    }
    path.iter()
        .take(solidcraft_sketch::MAX_PLACEMENT_PATH + 1)
        .map(|id| doc.occurrences.iter().find(|o| o.id == *id).map(|o| o.name.clone()).unwrap_or_else(|| format!("#{id}")))
        .collect::<Vec<_>>()
        .join("/")
}

/// World transform of placement `path` of `component` (empty: the root). An error names the
/// placement when it no longer exists or no longer places that component.
fn placement_frame(doc: &Document, component: u64, path: &[u64], what: &str) -> Result<Mat> {
    if path.len() > solidcraft_sketch::MAX_PLACEMENT_PATH || doc.occurrences.len() > crate::MAX_PLACEMENTS {
        return Err(DocError::Invalid(format!("{what} placement path exceeds work limits")));
    }
    let mut frame = crate::IDENTITY;
    let mut at = 0;
    for id in path {
        let o = doc
            .occurrences
            .iter()
            .find(|o| o.id == *id && o.parent == at)
            .ok_or_else(|| DocError::Unknown(format!("{what} placement {} no longer exists", path_label(doc, path))))?;
        frame = crate::mat_mul(&frame, &o.transform);
        at = o.component;
    }
    if at != component {
        return Err(DocError::Invalid(format!("{what} placement {} no longer holds its geometry", path_label(doc, path))));
    }
    if frame.iter().flatten().any(|x| !x.is_finite()) {
        return Err(DocError::Invalid(format!("{what} placement {} is not finite", path_label(doc, path))));
    }
    Ok(frame)
}

/// Is `m`, the product of `placements` placements, a rotation (or a reflection) and a
/// translation? The document takes each placement within [`crate::ROTATION_TOLERANCE`] of a
/// rotation (a design file's rotation written to a few decimals), so their product is taken
/// within that much for each of them.
fn is_rigid(m: &Mat, placements: usize) -> bool {
    let tolerance = crate::ROTATION_TOLERANCE * placements.saturating_add(1) as f64;
    solidcraft_kernel::affine::is_rigid(m, tolerance, 1e-12)
}

/// The transform from the source's own frame (its body's frame, or its sketch's component
/// frame) into the frame of the sketch's component `author`: `inverse(author placement) ·
/// source placement · body offset`.
pub fn placement_relative(doc: &Document, author: u64, placement: &LinkPlacement, source_component: u64, offset: Option<&Mat>) -> Result<Mat> {
    placement.validate()?;
    if author != 0 && placement.author.is_empty() {
        return Err(DocError::Invalid("the link does not record the placement of its sketch".into()));
    }
    let author_frame = placement_frame(doc, author, &placement.author, "sketch")?;
    let mut source = placement_frame(doc, source_component, &placement.source, "source")?;
    if let Some(offset) = offset {
        source = crate::mat_mul(&source, offset);
    }
    let inverse = crate::mat_inverse(&author_frame).ok_or_else(|| DocError::Invalid("the sketch's placement is singular".into()))?;
    let relative = crate::mat_mul(&inverse, &source);
    if !is_rigid(&relative, placement.author.len() + placement.source.len()) {
        return Err(DocError::Invalid("the placements between the source and the sketch are not rigid".into()));
    }
    Ok(relative)
}

/// The source of a placed link as it is now (a named edge followed into another body of its
/// component), and the transform from its frame into the sketch's ([`placement_relative`]).
/// Never another placement or another component's body: a source that is not found is lost.
pub fn placed_source(
    doc: &Document,
    placed: Placed,
    source: &LinkSource,
    edge_name: Option<&str>,
    placement: &LinkPlacement,
) -> Result<(LinkSource, Mat)> {
    placement.validate()?;
    let mut source = source.clone();
    let (component, offset) = match &mut source {
        LinkSource::Edge { body, at } | LinkSource::Face { body, at } | LinkSource::Vertex { body, at } => {
            let found = match placed.raw.body(body) {
                Some(b) => Some(b),
                // A named edge whose body was joined into another body of the same component is
                // that edge of the joined body; nothing outside the placement's component is searched.
                None => {
                    // An empty path is the root component (0).
                    let leaf = match placement.source.last() {
                        None => Some(0),
                        Some(id) => doc.occurrences.iter().find(|o| o.id == *id).map(|o| o.component),
                    };
                    edge_name.and_then(|name| {
                        placed
                            .raw
                            .bodies
                            .iter()
                            .filter(|b| !b.body.is_mesh() && Some(doc.model_body_component(b)) == leaf)
                            .filter_map(|b| crate::naming::locate_edge(b, name, *at).ok().map(|hit| (b, hit.point.dist(*at))))
                            .min_by(|a, b| a.1.total_cmp(&b.1))
                            .map(|(b, _)| b)
                    })
                }
            };
            let b = found.ok_or_else(|| lost(&format!("body {body}")))?;
            *body = b.name.clone();
            (doc.model_body_component(b), doc.model_body_offset(b).copied())
        }
        LinkSource::Body { body } => {
            let b = placed.raw.body(body).ok_or_else(|| lost(&format!("body {body}")))?;
            (doc.model_body_component(b), doc.model_body_offset(b).copied())
        }
        LinkSource::SketchCurve { sketch, .. } | LinkSource::SketchPoint { sketch, .. } => {
            placed.raw.sketch(*sketch).ok_or_else(|| lost(&format!("sketch {sketch}")))?;
            (doc.feature(*sketch).map(|f| f.component).ok_or_else(|| lost(&format!("sketch {sketch}")))?, None)
        }
        other => return Err(DocError::Invalid(format!("not supported yet: the {} from another component's placement", other.describe()))),
    };
    let relative = placement_relative(doc, placed.component, placement, component, offset.as_ref())?;
    Ok((source, relative))
}

/// `plane` (in the sketch's component frame) seen from the source's frame, given the transform
/// from the source's frame into the sketch's. Projecting the source onto it gives the same
/// sketch coordinates as projecting the placed source onto `plane`, without moving the source.
fn plane_in_source(relative: &Mat, plane: &Plane) -> Result<Plane> {
    let inverse = crate::mat_inverse(relative).ok_or_else(|| DocError::Invalid("singular placement".into()))?;
    Plane::new(crate::apply_point(&inverse, plane.origin), crate::apply_vector(&inverse, plane.x), crate::apply_vector(&inverse, plane.y))
        .ok_or_else(|| DocError::Invalid("the sketch plane is degenerate in the source's frame".into()))
}

/// Resolve a new link to an exact placement of another component's geometry: its geometry in
/// the sketch, its 3D curves in the sketch's component frame and its source (points in the
/// source's own frame).
pub fn resolve_placed(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    placed: Placed,
    plane: &Plane,
    kind: LinkKind,
    source: &LinkSource,
    placement: &LinkPlacement,
) -> Result<(Resolved, Mat)> {
    resolve_placed_fit(doc, vals, placed, plane, kind, source, placement, true)
}

/// [`resolve_placed`] choosing whether a flat-shaded mesh section uses [`ChainFit::Scan`]
/// (`scan_fit`).
#[allow(clippy::too_many_arguments)]
pub fn resolve_placed_fit(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    placed: Placed,
    plane: &Plane,
    kind: LinkKind,
    source: &LinkSource,
    placement: &LinkPlacement,
    scan_fit: bool,
) -> Result<(Resolved, Mat)> {
    let (source, relative) = placed_source(doc, placed, source, None, placement)?;
    let mut r = resolve_at_fit(doc, vals, placed.raw, &plane_in_source(&relative, plane)?, kind, &source, None, scan_fit)?;
    map_wires(&mut r, &relative);
    Ok((r, relative))
}

/// A rigid motion of sketch coordinates: `p -> a·p + b` (`a` a rotation).
#[derive(Clone, Copy, Debug)]
struct Motion2 {
    a: [[f64; 2]; 2],
    b: Vec2,
}

impl Motion2 {
    fn point(&self, p: Vec2) -> Vec2 {
        Vec2::new(self.a[0][0] * p.x + self.a[0][1] * p.y, self.a[1][0] * p.x + self.a[1][1] * p.y) + self.b
    }

    /// The motion back (`a` is orthonormal, so its inverse is its transpose).
    fn inverse(&self) -> Motion2 {
        let a = [[self.a[0][0], self.a[1][0]], [self.a[0][1], self.a[1][1]]];
        let turned = Motion2 { a, b: Vec2::ZERO }.point(self.b);
        Motion2 { a, b: Vec2::ZERO - turned }
    }

    fn geom(&self, g: &LinkGeom) -> LinkGeom {
        let f = |p: &Vec2| self.point(*p);
        match g {
            LinkGeom::Point(p) => LinkGeom::Point(f(p)),
            LinkGeom::Line(a, b) => LinkGeom::Line(f(a), f(b)),
            LinkGeom::Circle(c, r) => LinkGeom::Circle(f(c), *r),
            LinkGeom::Arc { c, a, b } => LinkGeom::Arc { c: f(c), a: f(a), b: f(b) },
            LinkGeom::Conic { a, apex, b, rho } => LinkGeom::Conic { a: f(a), apex: f(apex), b: f(b), rho: *rho },
            LinkGeom::Ellipse { c, major, minor } => LinkGeom::Ellipse { c: f(c), major: f(major), minor: *minor },
            // Knots and weights don't change under a rigid motion.
            LinkGeom::Spline { pts, control, degree, periodic, nurbs } => {
                LinkGeom::Spline { pts: pts.iter().map(f).collect(), control: *control, degree: *degree, periodic: *periodic, nurbs: nurbs.clone() }
            }
        }
    }
}

/// How a source read with transform `seen` and now with `now` (each from its frame into the
/// sketch's component frame) has moved in sketch coordinates, when that is a rigid motion of
/// the sketch plane: a turn about the plane's normal and any shift. `None` when it has not
/// moved, or when it tilts against the plane (its projection then changes shape).
fn in_plane_motion(seen: &Mat, now: &Mat, plane: &Plane) -> Option<Motion2> {
    let coordinates = |v: Vec3| [v.x, v.y, v.z];
    let (a, [x, y]) = solidcraft_kernel::affine::projection_motion(seen, now, coordinates(plane.origin), coordinates(plane.x), coordinates(plane.y))?;
    Some(Motion2 { a, b: Vec2::new(x, y) })
}

/// One source edge of a face link: its persistent name, whether the names of the faces it
/// separates follow exact history (else the name is found again by geometry), and the
/// geometry it gives the sketch. Edges whose names differ only by numbers (a position number
/// among several edges between the same two faces, or the piece number of a split face) are
/// one family: their [`omit_name`] is the same, and the numbers may pass between them.
#[derive(Clone, Debug)]
pub struct EdgePieces {
    pub name: String,
    pub exact: bool,
    pub geom: Vec<LinkGeom>,
}

/// The name a deleted source edge is kept by in [`solidcraft_sketch::Link::omit_edges`]: its
/// family's (its name without position and piece numbers). Only a whole family is ever left
/// out, so numbers passing between its edges, or a later split of one of them, cannot leave out
/// another edge instead. A name saved in the older nested form (`F5:blend:A|B`) is read as it is
/// written now (`F5:blend(A|B)`, #5857), so a member deleted before that change stays deleted.
pub fn omit_name(name: &str) -> String {
    let name = crate::persistent_name::written_now(name);
    crate::naming::strip_edge_piece(crate::piece_names::strip_edge_number(&name))
}

/// The edges of `body` a face link leaves out: those of the families the `omit` names name. A
/// family no edge belongs to any more is an error (the link is lost; nothing else is left out
/// instead).
pub fn omitted_edges(body: &crate::ModelBody, omit: &[String]) -> Result<std::collections::BTreeSet<usize>> {
    if omit.len() > solidcraft_sketch::MAX_LINK_OMIT {
        return Err(DocError::Invalid("too many deleted projection members".into()));
    }
    let names = crate::naming::edge_name_index(body);
    let families = |names: &[String]| -> Vec<String> { names.iter().map(|n| omit_name(n)).collect() };
    let (keys, by_numbers) = (families(&names.names), families(&names.by_numbers));
    let mut skip = std::collections::BTreeSet::new();
    for name in omit {
        let key = omit_name(name);
        let of = |keys: &[String]| -> Vec<usize> { keys.iter().enumerate().filter(|(_, k)| **k == key).map(|(i, _)| i).collect() };
        let mut hits = of(&keys);
        if hits.is_empty() {
            hits = of(&by_numbers);
        }
        if hits.is_empty() {
            return Err(DocError::Unknown(format!("deleted projected edge `{name}` no longer exists")));
        }
        skip.extend(hits);
    }
    Ok(skip)
}

/// The source edges a face link (Project or Include of a face) is made of now, each with its
/// geometry in the sketch: what deleting some of the link's curves leaves out by identity.
/// `st` and `plane` are as [`refresh_sketch_links`] takes them; `anchor` is the sketch's face
/// attachment (an automatically projected face's edges are those of the attachment).
pub fn face_link_edges(
    doc: &Document,
    placed: Placed,
    st: &ModelState,
    plane: &Plane,
    link: &solidcraft_sketch::Link,
    anchor: Option<&crate::FaceAnchor>,
) -> Result<Vec<EdgePieces>> {
    if link.kind == LinkKind::Intersect || !matches!(link.source, LinkSource::Face { .. }) {
        return Err(DocError::Invalid("only a projected face is made of source edges".into()));
    }
    let (st, plane, source) = match &link.placement {
        None => (st, *plane, link.source.clone()),
        Some(placement) => {
            let (source, relative) = placed_source(doc, placed, &link.source, None, placement)?;
            (placed.raw, plane_in_source(&relative, plane)?, source)
        }
    };
    let LinkSource::Face { body, at } = &source else { return Err(DocError::Invalid("not a face".into())) };
    // An attached sketch's own face follows the attachment ([`Document::anchored_body`]).
    let target = match anchor.filter(|_| link.auto_face) {
        Some(anchor) => doc.anchored_body(st, &anchor.target),
        None => st.body(body),
    }
    .ok_or_else(|| lost(&format!("body {body}")))?;
    if target.body.is_mesh() {
        return Err(DocError::Invalid("a mesh body's edges have no names to keep deleted members by".into()));
    }
    let indices = match anchor.filter(|_| link.auto_face) {
        Some(anchor) => doc.anchored_face_indices_in(st, target, &anchor.target, &plane)?.0,
        None => vec![
            match &link.face_name {
                Some(name) => crate::naming::face_on_body(target, name, *at).map(|(i, ..)| i),
                None => crate::appearance::nearest_face(target, *at).map(|(_, f)| f),
            }
            .ok_or_else(|| lost("the projected face"))?,
        ],
    };
    // The face's edges as the link resolves them, so a member is the same edge both ways.
    let mut out = Vec::new();
    resolve_face_indices(st, &plane, link.kind, &target.name, &indices, &std::collections::BTreeSet::new(), Some(&mut out), false)?;
    Ok(out)
}

/// Carry a resolution's 3D wires, and their exact curves, by the rigid motion `m`. A curve the
/// motion can't carry (an intersection curve) leaves its wire known by its points alone.
fn map_wires(r: &mut Resolved, m: &Mat) {
    if crate::is_identity(m) {
        return;
    }
    for p in r.wires.iter_mut().flatten() {
        *p = crate::apply_point(m, *p);
    }
    let point = |p: Vec3| crate::apply_point(m, p);
    let vector = |v: Vec3| crate::apply_vector(m, v);
    for curves in &mut r.exact {
        *curves = curves.iter().map(|c| c.mapped(&point, &vector)).collect::<Option<Vec<_>>>().unwrap_or_default();
    }
}

/// Re-resolve every link of a sketch (in place): `st` is the model before it as its component
/// sees it, `placed` what links to an exact placement read, `anchor` the face the sketch is
/// attached to, `frame` as [`resolve_at`] takes it. Returns warnings for lost, moved or rebuilt
/// links; lost links keep their last geometry, and frozen ones are left as they are. A link kept
/// by a face or edge name that finds nothing fails the sketch ([`LostNames::Fail`]). `sketch_id`,
/// the sketch's feature, lets a face link whose curves nothing outside the sketch names be read
/// again from the piece of its face it was read at, or made again from an outline it cannot be
/// matched to, as evaluation does ([`sketch_curves_unnamed`]).
#[allow(clippy::too_many_arguments)]
pub fn refresh_sketch_links(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    placed: Placed,
    st: &ModelState,
    plane: &Plane,
    sk: &mut Sketch,
    anchor: Option<&crate::FaceAnchor>,
    frame: Option<&(u64, crate::Mat)>,
    sketch_id: Option<u64>,
) -> Result<Vec<String>> {
    refresh_sketch_links_with(doc, vals, placed, st, plane, sk, anchor, LostNames::Fail, frame, sketch_id)
}

/// [`refresh_sketch_links`] with what a lost face or edge name does (`lost_names`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn refresh_sketch_links_with(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    placed: Placed,
    st: &ModelState,
    plane: &Plane,
    sk: &mut Sketch,
    anchor: Option<&crate::FaceAnchor>,
    lost_names: LostNames,
    frame: Option<&(u64, crate::Mat)>,
    sketch_id: Option<u64>,
) -> Result<Vec<String>> {
    let mut warn = Vec::new();
    let mut lost_by_name = Vec::new();
    let links = sk.links.clone();
    let as_saved = links.iter().any(|l| l.lost).then(|| sk.clone());
    let sketch_plane = plane;
    for l in &links {
        if l.frozen {
            continue;
        }
        // A link carrying the source-sketch frames captured when it was made (#17980) is read as
        // those frames say: the sketch stays where it was relative to the author through
        // assembly motion. Otherwise a link with a placement reads its source at that placement.
        let (framed, plane, relative, mut source) = match l.placement.as_ref().filter(|_| l.sketch_placements.is_empty()) {
            None => (state_for_link(doc, st, l, frame)?, *sketch_plane, None, l.source.clone()),
            Some(placement) => match placed_source(doc, placed, &l.source, l.edge_name.as_deref(), placement)
                .and_then(|(source, relative)| Ok((plane_in_source(&relative, sketch_plane)?, relative, source)))
            {
                Ok((plane, relative, source)) => (std::borrow::Cow::Borrowed(placed.raw), plane, Some(relative), source),
                Err(e) => {
                    sk.set_link_lost(&l.id, true);
                    warn.push(format!("projected reference lost: {e}; last geometry retained"));
                    continue;
                }
            },
        };
        let st = framed.as_ref();
        let plane = &plane;
        let mut named_face = None;
        if !l.auto_face
            && let (Some(name), LinkSource::Face { body, at }) = (&l.face_name, &mut source)
        {
            let found = st.body(body).and_then(|target| {
                if l.kind == LinkKind::Project {
                    crate::name_lookup::locate_projected_face(target, name, *at)
                } else {
                    crate::naming::face_on_body(target, name, *at)
                }
            });
            let found = found.or_else(|| {
                if !crate::name_lookup::refound_at_saved_point(name, *at, st.body(body)) {
                    return None;
                }
                let hit = unchanged_face_at_saved_point(st, plane, l, sk, body, *at)?;
                warn.push(format!("projected face `{name}` has a new name; it was found again at its saved point, with the same edges"));
                Some(hit)
            });
            let Some((index, p)) = found else {
                lost_by_name.extend(lose_named(doc, sk, l, name, lost_names, &mut warn));
                continue;
            };
            // The name keeps its face. Where the link's own pick lies on another feature's face
            // now (a join that made one face of two parted again), say so.
            if let Some(other) = st.body(body).and_then(|b| {
                let other = crate::name_lookup::face_at_pick_instead(b, &[index], *at)?;
                crate::naming::face_names(b).get(other).cloned()
            }) {
                warn.push(format!("projected {}", crate::name_lookup::picked_on_another("face", name, &other)));
            }
            *at = p;
            named_face = Some((body.clone(), index, p));
        }
        // The face a curve was made on (Helix, Isoparametric Curve, Project to Surface) is found
        // by its name, wherever it went. When no face has the name any more no other face is taken
        // for it: the sketch fails.
        let mut on_face = None;
        if let Some(name) = l.kept_face()
            && let Some((body, _)) = source.on_one_face()
            && st.body(body).is_none_or(|b| !b.body.is_mesh())
        {
            let found = named_curve_face(st, &source, name).or_else(|| {
                let (index, p) = unchanged_curve_face_at_saved_point(doc, vals, st, plane, sk, l, &source, name)?;
                warn.push(format!("the face `{name}` a curve lies on has a new name; it was found again at its saved point, with the same curve"));
                Some((body.to_string(), index, p))
            });
            let Some((on, index, p)) = found else {
                lost_by_name.extend(lose_named(doc, sk, l, name, lost_names, &mut warn));
                continue;
            };
            if let Some((body, at)) = source.on_one_face_mut() {
                (*body, *at) = (on, p);
            }
            on_face = Some(index);
        }
        // So are the faces the sides of an intersection curve were picked on.
        let mut sides = NamedSides::default();
        if l.kept_sides().iter().any(Option::is_some) {
            match named_sides(doc, vals, st, plane, sk, l, &mut source) {
                Ok(found) => sides = found,
                Err(name) => {
                    lost_by_name.extend(lose_named(doc, sk, l, &name, lost_names, &mut warn));
                    continue;
                }
            }
            warn.append(&mut sides.notes);
        }
        let on_faces = if on_face.is_some() { [on_face, None] } else { sides.on };
        // An edge the link keeps by name is that edge of its body, wherever it went. When no
        // edge has the name any more no other edge is taken for it: the sketch fails.
        let mut named_edge = None;
        let mut recovered_rim = None;
        let mut keep_numbered_pick = false;
        if let (Some(name), LinkSource::Edge { body, at }) = (&l.edge_name, &source) {
            let found = locate_named_edge(st, l.kind, body, name, *at).or_else(|| {
                let edge = relative.is_none().then(|| unchanged_edge_at_saved_point(st, plane, l, sk, body, name, *at)).flatten()?;
                warn.push(format!("projected edge `{name}` has a new name; it was found again at its saved point, with the same geometry"));
                Some((body.clone(), crate::naming::EdgeHit { edge, point: *at, verified: false, on_point: true }))
            });
            if l.kind == LinkKind::Project
                && relative.is_none()
                && !l.numbered_piece
                && !found.as_ref().is_some_and(|(_, hit)| hit.verified && hit.on_point)
            {
                recovered_rim = recover_projected_numbered_arc(doc, st, plane, sk, l)
                    .or_else(|| recover_old_extruded_rim(doc, st, plane, sk, l, &source))
                    .map(|(edge, arc)| (edge, Some(arc)));
            }
            if recovered_rim.is_none() && found.is_none() && l.kind == LinkKind::Project {
                recovered_rim = resolve_split_edge(st, plane, body, name, *at).map(|edge| (edge, None));
            }
            if recovered_rim.is_none() {
                let Some((body, mut hit)) = found else {
                    // An edge between two pieces of a face its feature now builds whole (#25084)
                    // lies inside that face: no edge is taken for it, the projection keeps the
                    // curve it had, and the sketch builds.
                    if l.kind == LinkKind::Project
                        && relative.is_none()
                        && let Some(face) = st.body(body).and_then(|b| crate::name_lookup::edge_inside_whole_face(b, name, *at))
                    {
                        sk.set_link_lost(&l.id, true);
                        warn.push(format!("projected edge `{name}` now lies inside face `{face}`; last geometry retained"));
                        continue;
                    }
                    lost_by_name.extend(lose_named(doc, sk, l, name, lost_names, &mut warn));
                    continue;
                };
                if relative.is_none()
                    && !hit.on_point
                    && l.read_planes.is_some()
                    && l.read_planes == unturned_planes(doc, sketch_id)
                    && let Some(edge) = edge_numbered_before_spread_turned(st, plane, sk, l, &body, name, hit.edge, *at)
                {
                    hit.edge = edge;
                }
                // Recovery depends on the saved point. Keep the old name and its evidence
                // through edits.
                keep_numbered_pick = l.kind == LinkKind::Project
                    && relative.is_none()
                    && st
                        .body(&body)
                        .and_then(|b| crate::name_lookup::recover_numbered_projected_edge(b, name, *at))
                        .is_some_and(|saved| saved.edge == hit.edge);
                match hit.note(name) {
                    Some(note) => warn.push(format!("projected {note}")),
                    // The name keeps its edge. Where the link's own pick lies on another
                    // feature's edge now (a join that made one edge of two parted again), say so.
                    None if !hit.on_point => warn.extend(
                        st.body(&body)
                            .and_then(|b| {
                                let other = crate::name_lookup::edge_at_pick_instead(b, hit.edge, *at)?;
                                crate::naming::edge_name_index(b).names.get(other).cloned()
                            })
                            .map(|other| format!("projected {}", crate::name_lookup::picked_on_another("edge", name, &other))),
                    ),
                    None => {}
                }
                named_edge = Some((body, hit.edge, *at, hit.verified && hit.on_point));
            }
        }
        // The body has the numbered piece the link names: its number is no older build's.
        let on_numbered_piece = l.edge_name.as_deref().filter(|name| names_numbered_piece(name)).is_some_and(|name| {
            let found = named_edge.as_ref().and_then(|(body, index, ..)| Some((st.body(body)?, *index)));
            found.is_some_and(|(body, index)| crate::naming::edge_name_index(body).find_exact(name) == Some(index))
        });
        let (recovered_edge, recovered_arc) = recovered_rim.map_or((None, None), |(edge, arc)| (Some(edge), arc));
        // A vertex the link keeps by name is that vertex of its body, wherever it went. When no
        // vertex has the name any more no other vertex is taken for it: the sketch fails.
        let mut named_vertex = None;
        if let (Some(name), LinkSource::Vertex { body, at }) = (&l.vertex_name, &source) {
            if let Some((body, hit)) = locate_named_vertex(st, l.kind, body, name, *at) {
                warn.extend(hit.note(name).map(|note| format!("projected {note}")));
                named_vertex = Some((body, Some(hit.vertex), hit.point));
            } else if l.kind == LinkKind::Project
                && let Some(edge) = st.body(body).and_then(|b| crate::name_lookup::vertex_inside_whole_edge(b, name, *at))
            {
                // A vertex between two pieces of a face its feature now builds whole (#16806)
                // is a point inside that face's edge: the projection keeps that exact point.
                warn.push(format!("projected vertex `{name}` now lies inside edge `{edge}`; its saved point is kept"));
                named_vertex = Some((body.clone(), None, *at));
            } else {
                lost_by_name.extend(lose_named(doc, sk, l, name, lost_names, &mut warn));
                continue;
            }
        }
        // Members deleted from a face link are left out by the persistent names of their source
        // edges. A name no longer found makes the link lost: nothing else is left out instead.
        let skip = if l.omit_edges.is_empty() {
            std::collections::BTreeSet::new()
        } else {
            let body = match (&source, anchor.filter(|_| l.auto_face)) {
                (_, Some(anchor)) => doc.anchored_body(st, &anchor.target).map_or_else(|| anchor.target.body.clone(), |body| body.name.clone()),
                (LinkSource::Face { body, .. }, None) => body.clone(),
                _ => String::new(),
            };
            match st.body(&body).ok_or_else(|| lost("the projected face's body")).and_then(|b| omitted_edges(b, &l.omit_edges)) {
                Ok(skip) => skip,
                Err(e) => {
                    sk.set_link_lost(&l.id, true);
                    warn.push(format!("projected reference lost: {e}; last geometry retained (repair or remove the projection)"));
                    continue;
                }
            }
        };
        // An Include link that already owns 3D wires was made in 3D space and stays there, wherever
        // its source goes: reading the kind again from where the source is now would drop the wire,
        // and every constraint naming it, the moment a joint carries the source onto the sketch
        // plane (#27440). A link that owns no wire is read as before, so a planar include that
        // leaves the plane still becomes 3D.
        let in_space = l.kind == LinkKind::Include && !sk.link_wires(&l.id).is_empty();
        let by_name = named_face.is_some();
        let resolved = if let LinkSource::Text { font, style, exprs, .. } = &source {
            let outlines = sk.saved_text_source_geometry_with_missing_for(&l.id, &source);
            // A static text's stored source describes its stored curves, and so does a text whose
            // only expression is a font parameter resolving to the same saved family. Explicit edits
            // generate new curves before recording a new source. Keep the old curve IDs only when
            // this refresh is for the same source and would otherwise substitute a font (#23843).
            let same_saved_source = exprs.is_empty()
                || (exprs.has_only_font()
                    && sketch_id
                        .and_then(|id| doc.sketch(id).ok())
                        .and_then(|stored| stored.link(&l.id))
                        .is_some_and(|stored| stored.source == source));
            // Bold made up here would replace them too, by letters of another shape (#5004).
            let missing_glyphs = |out: &solidcraft_sketch::SavedTextGeometry| {
                let active_font = if out.used_builtin { None } else { font.as_deref() };
                solidcraft_sketch::missing_glyph_warning(active_font, &out.missing)
                    .map(|w| format!("{}: {w}", source.describe_with(&|id| doc.feature_label(id))))
            };
            if let Ok(out) = &outlines
                && (out.note.is_some() || out.heavier)
                && source == l.source
                && style.path.is_none()
                && same_saved_source
                && !l.lost
                && !sk.link_curves(&l.id).is_empty()
            {
                match &out.note {
                    Some(note) => {
                        warn.push(format!("{}: kept saved outlines: {}", source.describe_with(&|id| doc.feature_label(id)), note.reason()));
                    }
                    None => warn.extend(missing_glyphs(out)),
                }
                continue;
            }
            outlines.map_err(DocError::from).and_then(|out| {
                if out.geom.is_empty() {
                    return Err(DocError::Invalid(format!("the {} makes no outline", source.describe_with(&|id| doc.feature_label(id)))));
                }
                warn.extend(out.note.as_ref().map(|note| format!("{}: {note}", source.describe_with(&|id| doc.feature_label(id)))));
                warn.extend(missing_glyphs(&out));
                Ok(Resolved { geom: out.geom, source: source.clone(), ..Default::default() })
            })
        } else if l.auto_face {
            anchor
                .filter(|anchor| {
                    // Either spelling of the face's name (a design saved before `blend(…)`).
                    l.face_name.as_deref().is_some_and(|name| crate::persistent_name::same_face(name, &anchor.target.name))
                        && matches!(&l.source,LinkSource::Face {body,..} if *body==anchor.target.body)
                })
                .ok_or_else(|| lost("exact auto-projected attachment"))
                .and_then(|anchor| match resolve_anchored_face_omitting(doc, st, plane, l.kind, anchor, &skip, in_space) {
                    // The attached face can lose what told it apart while staying the same face: a
                    // cut that removes nothing, its tool touching the face, leaves the kernel unable
                    // to tell the face from the tool's cap on its plane (#6065). It is found again
                    // as its saved point's face only when that face projects to exactly the
                    // geometry the link holds, as a named face link is (#22919).
                    Err(error) => {
                        let LinkSource::Face { body, at } = &source else { return Err(error) };
                        let (index, at) = unchanged_face_at_saved_point(st, plane, l, sk, body, *at).ok_or(error)?;
                        warn.push("the outline of the face this sketch sits on was found again at its saved point, with the same edges".into());
                        resolve_named_face(st, plane, l.kind, body, index, at, &skip, in_space, l.scan_fit)
                    }
                    found => found,
                })
        } else if let Some((body, index, at)) = named_face {
            resolve_named_face(st, plane, l.kind, &body, index, at, &skip, in_space, l.scan_fit)
        } else if let Some(edge) = recovered_edge {
            Ok(edge)
        } else if let Some((body, index, at, _)) = &named_edge {
            resolve_named_edge(st, plane, l.kind, body, *index, *at, in_space)
        } else if let Some((body, index, at)) = named_vertex {
            resolve_named_vertex(plane, l.kind, &body, index, at, in_space)
        } else {
            resolve_omitting_in_space(doc, vals, st, plane, l.kind, &source, frame, &skip, in_space, l.scan_fit, l.closed_control_spline, on_faces)
        };
        match resolved {
            Ok(mut r) => {
                // A face of the old kernel that is part of a wider one now is read as that part.
                if l.auto_face
                    && let Some(anchor) = anchor
                {
                    match merged_face::sketched_part(doc, st, plane, l.kind, anchor, &r) {
                        merged_face::Part::Whole => {}
                        merged_face::Part::Own(geom, edge_names) => (r.geom, r.edge_names) = (geom, edge_names),
                        merged_face::Part::Unknown => warn.push(format!(
                            "the face this sketch was made on, `{}`, is one face with its neighbour now and the sketch takes all of it; check what is built from it",
                            anchor.target.name
                        )),
                    }
                }
                // A section link made before sections were exact keeps its curves (#40999).
                let (reading, section) = sampled::read(doc, sketch_id, st, plane, sk, l, &r, by_name);
                let sampled_now = section.is_some();
                if let Some(section) = section {
                    r = section;
                }
                if reading != l.section
                    && let Some(link) = sk.links.iter_mut().find(|link| link.id == l.id)
                {
                    link.section = reading;
                }
                if let Some(relative) = &relative {
                    map_wires(&mut r, relative);
                }
                // An edge or vertex link saved without a name takes the name of the geometry it was
                // found on. A sketch that is edited stores it; evaluation leaves the design as it is.
                let new_edge_name = l.edge_name.is_none().then(|| resolved_edge_name(st, &r)).flatten();
                if l.vertex_name.is_none()
                    && let Some(name) = resolved_vertex_name(st, &r)
                    && let Some(link) = sk.links.iter_mut().find(|link| link.id == l.id)
                {
                    link.vertex_name = Some(name);
                }
                let saved_arc = recovered_arc.or_else(|| match &named_edge {
                    Some((_, _, at, true)) if relative.is_none() && l.kind == LinkKind::Project && !l.numbered_piece => {
                        saved_numbered_arc(st, plane, sk, l, *at, &r)
                    }
                    _ => None,
                });
                // A source that turned or moved within the sketch plane since the link was read
                // is matched where it was, then moved: its curves keep their ids.
                let motion = relative.as_ref().and_then(|now| {
                    let placement = l.placement.as_ref()?;
                    let seen = placement.seen.filter(|m| is_rigid(m, placement.author.len() + placement.source.len()))?;
                    in_plane_motion(&seen, now, sketch_plane)
                });
                let read_into = |sk: &mut Sketch, r: &Resolved, warn: &mut Vec<String>, renew: bool| {
                    // Retain the arc's saved pick.
                    if saved_arc.is_none() && !keep_numbered_pick {
                        sk.set_link_source(&l.id, r.source.clone());
                    }
                    if on_numbered_piece && let Some(link) = sk.links.iter_mut().find(|link| link.id == l.id) {
                        link.numbered_piece = true;
                    }
                    // What is stored from here on was read with the planes as they are now. A link
                    // without the digest keeps reading by its number.
                    if l.read_planes.is_some()
                        && let Some(link) = sk.links.iter_mut().find(|link| link.id == l.id)
                    {
                        link.read_planes = unturned_planes(doc, sketch_id);
                    }
                    if let Err(e) = sk.set_link_wires(&l.id, &r.wires).and_then(|()| sk.set_link_wire_curves(&l.id, &r.exact)) {
                        warn.push(format!("projected {}: {e}", l.source.describe_with(&|id| doc.feature_label(id))));
                    }
                    let mut geom = saved_arc.clone().map_or_else(|| r.geom.clone(), |arc| vec![arc]);
                    if let Some(m) = &motion {
                        let back = m.inverse();
                        geom = geom.iter().map(|g| back.geom(g)).collect();
                    }
                    let geom = saved_spline_copies(sk, &l.id, geom);
                    let (geom, edge_names, pieces) = saved_spline_pieces(sk, &l.id, geom, &r.edge_names);
                    // Match a face by its saved model-edge names while retaining the occurrence
                    // motion and the exact list of constraints a rebuild removed.
                    let held = sk.curves_by_edge(&l.id);
                    let update = if renew {
                        sk.renew_unheld_link(&l.id, &geom, &edge_names)
                    } else if matches!(l.kind, LinkKind::Project | LinkKind::Intersect) {
                        sk.update_link_named_pieces(&l.id, &geom, &edge_names, &pieces)
                    } else {
                        sk.update_link_detail(&l.id, &geom)
                    };
                    if update.as_ref().is_ok_and(|update| update.rebuilt)
                        && let Some(held) = held_edges_now(st, &r.source, held, &edge_names)
                    {
                        sk.note_earlier_curves(&l.id, &held);
                    }
                    update
                };
                // An attached face whose fresh outline cannot be matched to the link's (#9001's checks
                // find its loops too changed to tell apart) is still the face its anchor finds.
                let before = (l.lost || (l.auto_face && anchor.is_some())).then(|| sk.clone());
                let mut updated = read_into(sk, &r, &mut warn, false);
                // A link the design was saved with as lost is found again, but as another outline,
                // with curves of its own: what was picked by the saved ones would lose them, so it
                // stays as it was saved until it is projected again (#9011).
                if let Some(saved) = before.as_ref().filter(|_| l.lost)
                    && updated.as_ref().is_ok_and(|update| update.rebuilt)
                    && sketch_id.is_some_and(|id| profile_curves_dropped(doc, id, saved, sk))
                {
                    sk.clone_from(saved);
                    warn.push(format!(
                        "projected {} was lost when the design was saved and has another shape now; last geometry retained (project it again to update it)",
                        l.source.describe_with(&|id| doc.feature_label(id))
                    ));
                    continue;
                }
                // Both readings below make the link from another outline than the one it was
                // matched to, so its curves may change: they are taken only while nothing outside
                // the sketch names them (the features built from the sketch take the face its link
                // outlines, and no sketch projects its curves). Otherwise the link keeps its last
                // outline, as a profile picked by its curves needs.
                if updated.is_err()
                    && let Some(before) = before.filter(|_| l.auto_face && anchor.is_some())
                    && sketch_id.is_some_and(|id| sketch_curves_unnamed(doc, id))
                {
                    // Read as several pieces (a cut split it, and each piece keeps its name and
                    // certificate): the face is the piece the link was read at, read alone.
                    if r.face_index.is_none()
                        && let Some(mut piece) =
                            anchor.and_then(|anchor| anchored_picked_piece(doc, st, plane, l.kind, anchor, &l.source, &skip, in_space))
                    {
                        if let Some(relative) = &relative {
                            map_wires(&mut piece, relative);
                        }
                        sk.clone_from(&before);
                        updated = read_into(sk, &piece, &mut warn, false);
                        r = piece;
                    }
                    // One face, and nothing in the sketch holds the link's curves either (no
                    // constraint or curve of it): the link is that face's outline, made again.
                    if updated.is_err() && r.face_index.is_some() {
                        sk.clone_from(&before);
                        updated = read_into(sk, &r, &mut warn, true);
                    }
                }
                // A name captured from a point on this rebuild did not identify
                // the saved curve. Publish it only after matching the old link.
                if let Some(name) = new_edge_name
                    && let Some(link) = sk.links.iter_mut().find(|link| link.id == l.id)
                {
                    link.numbered_piece = names_numbered_piece(&name);
                    link.edge_name = Some(name);
                }
                // The face's name counts with the point the link has now. A curve saved without it
                // takes the name of the face it was found on, as an edge link does.
                if updated.is_ok()
                    && r.source.on_one_face().is_some()
                    && let Some(link) = sk.links.iter_mut().find(|link| link.id == l.id)
                {
                    link.keep_face(if on_face.is_some() { l.face_name.clone() } else { resolved_curve_face_name(doc, st, &r) });
                }
                if updated.is_ok()
                    && r.source.sides().is_some()
                    && let Some(link) = sk.links.iter_mut().find(|link| link.id == l.id)
                {
                    let ([kept_a, kept_b], [a, b]) = (sides.names, resolved_side_names(doc, st, &r));
                    link.keep_sides([kept_a.or(a), kept_b.or(b)]);
                }
                match updated {
                    Ok(update) => {
                        if l.kind == LinkKind::Text && sk.is_closed_group_text_link(&l.id) {
                            sk.recapture_group_text(&l.id);
                        }
                        warn.extend(section_mesh_warning(r.section_mesh_faces, &l.source, doc));
                        if r.cut_at_edge {
                            warn.push(format!(
                                "projected {} stops at the face's edge, short of the curve's end",
                                l.source.describe_with(&|id| doc.feature_label(id))
                            ));
                        }
                        if let Some(m) = &motion {
                            for i in sk.link_points(&l.id) {
                                if let Some(p) = sk.points.get_mut(i) {
                                    p.pos = m.point(p.pos);
                                }
                            }
                        }
                        if sampled_now {
                            sampled::join_ends(sk, &l.id);
                        }
                        if let (Some(now), Some(link)) = (relative, sk.links.iter_mut().find(|link| link.id == l.id))
                            && let Some(placement) = link.placement.as_mut()
                        {
                            placement.seen = Some(now);
                        }
                        if update.rebuilt && !update.dropped.is_empty() {
                            warn.push(format!(
                                "projected {} changed shape; removed {} on geometry that is gone ({})",
                                l.source.describe_with(&|id| doc.feature_label(id)),
                                if update.dropped.len() == 1 { "1 constraint".to_string() } else { format!("{} constraints", update.dropped.len()) },
                                update.dropped.join(", ")
                            ));
                        } else if r.moved {
                            warn.push(format!(
                                "projected {} was re-found on the nearest geometry",
                                l.source.describe_with(&|id| doc.feature_label(id))
                            ));
                        }
                    }
                    Err(e) => {
                        sk.set_link_lost(&l.id, true);
                        warn.push(format!("projected {}: {e}", l.source.describe_with(&|id| doc.feature_label(id))));
                    }
                }
            }
            Err(e @ DocError::Kernel(solidcraft_kernel::api::KernelError::Stopped(_))) if matches!(l.source, LinkSource::Spun { .. }) => {
                return Err(e);
            }
            // The outline of the face the sketch is attached to that can't be read again fails the
            // sketch, as a projection lost by its name does: kept at its last geometry, it would
            // hand the features after it the face as it was, not as it is. A sketch saved without
            // its attachment (a design from before attachments) keeps its last outline as before.
            Err(_) if l.auto_face && anchor.is_some() => {
                let name = l.face_name.clone().or_else(|| anchor.map(|anchor| anchor.target.name.clone())).unwrap_or_default();
                lost_by_name.extend(lose_named(doc, sk, l, &name, lost_names, &mut warn));
            }
            Err(e) => {
                sk.set_link_lost(&l.id, true);
                warn.push(format!("projected reference lost: {e}"));
            }
        }
    }
    if lost_names == LostNames::Fail && !lost_by_name.is_empty() {
        return Err(DocError::LostProjections { feature: String::new(), links: lost_by_name });
    }
    if let Some(as_saved) = &as_saved {
        keep_points_on_lost_outlines(doc, as_saved, sk, &mut warn);
    }
    warn.extend(refresh_wire_targets(doc, vals, st, plane, sk, frame));
    // Pierce constraints follow their curve, read from the model in each sketch's own frame
    // (`placed.raw`) and placed in this one.
    let author = frame.map_or((placed.component, crate::IDENTITY), |(c, m)| (*c, *m));
    warn.extend(pierce::refresh_pierces(doc, placed.raw, (author.0, &author.1), sketch_plane, sk));
    Ok(warn)
}

/// A projected vertex without a name is found by its place, so it can move a hair when the design
/// is opened. One held on a point of an outline that stays as it was saved, the design having been
/// saved with that projection lost, stays there with it: moved on its own it leaves a sliver of a
/// face, or none, where the saved profile was closed (#11675, #9011).
fn keep_points_on_lost_outlines(doc: &Document, saved: &Sketch, sk: &mut Sketch, warn: &mut Vec<String>) {
    let kept_lost = |link: &str| saved.link(link).is_some_and(|l| l.lost) && sk.link(link).is_some_and(|l| l.lost);
    let on_kept_outline = |l: &Link| {
        saved.constraints.iter().any(|constraint| {
            let solidcraft_sketch::ConstraintKind::Coincident { p, q } = constraint.kind else { return false };
            let (Some(p), Some(q)) = (saved.points.get(p), saved.points.get(q)) else { return false };
            let own = |link: &Option<String>| link.as_deref() == Some(l.id.as_str());
            let outline = |link: &Option<String>| link.as_deref().is_some_and(kept_lost);
            p.pos == q.pos && ((own(&p.link) && outline(&q.link)) || (own(&q.link) && outline(&p.link)))
        })
    };
    let by_place = |l: &&Link| matches!(l.source, LinkSource::Vertex { .. }) && l.vertex_name.is_none() && !l.lost && !l.frozen;
    let held: Vec<&Link> = saved.links.iter().filter(by_place).filter(|l| on_kept_outline(l)).collect();
    for l in held {
        let mut moved = false;
        for was in saved.points.iter().filter(|point| point.link.as_deref() == Some(l.id.as_str())) {
            if let Some(point) = sk.points.iter_mut().find(|point| point.id == was.id && point.pos != was.pos) {
                point.pos = was.pos;
                moved = true;
            }
        }
        if moved {
            if let Some(link) = sk.links.iter_mut().find(|link| link.id == l.id) {
                link.clone_from(l);
            }
            let what = l.source.describe_with(&|id| doc.feature_label(id));
            warn.push(format!("projected {what} is kept where it was saved, on an outline whose projection was lost already"));
        }
    }
}

/// A face link whose stored `name` finds no face of `body` now, found again as the one face its
/// saved point `at` lies on, when projecting that face gives exactly the geometry the link holds
/// (#22919). A name worked out from geometry when the design was saved (an Align that kept no
/// history named the faces it moved by guesswork, #20308) finds nothing once the same face has
/// its exact name, although nothing about the face changed. The projected edges being the same
/// curves at the same places is what proves it the same face: a face that changed shape, moved,
/// or is not the only face under the point is still lost, and the sketch fails as before. A link
/// with members left out (`omit_edges`) keeps them by edge names, so it is not re-found this way.
fn unchanged_face_at_saved_point(st: &ModelState, plane: &Plane, l: &Link, sk: &Sketch, body: &str, at: Vec3) -> Option<(usize, Vec3)> {
    if !l.omit_edges.is_empty() || l.kind == LinkKind::Intersect {
        return None;
    }
    let target = st.body(body)?;
    let tolerance = (target.body.size() * 1e-6).max(1e-6);
    let unchanged = |index: usize, p: Vec3| {
        resolve_named_face(st, plane, l.kind, body, index, p, &std::collections::BTreeSet::new(), false, l.scan_fit)
            .is_ok_and(|r| holds_geometry(sk, l, &r.geom, tolerance))
    };
    let mut same = crate::name_lookup::faces_at_saved_point(target, at).into_iter().filter(|(index, p)| unchanged(*index, *p));
    let found = same.next()?;
    same.next().is_none().then_some(found)
}

/// The face the curve of `source` was made on, by its stored `name`: the body it is on, its index
/// there and the point of it that stands for the pick. On the body the link names; on any other only
/// when that body is gone (joined into another).
///
/// The point also says where on the face the curve lies, so it is the pick itself while that is on
/// the face, else the face's nearest point ([`crate::name_lookup::place_on`]), clear of its edges
/// where that is on one ([`crate::name_lookup::FaceHit::pick_point`]), never just any point inside
/// the face. For Project to Surface it says only the face and the side of it, and the kernel finds
/// the face by it: a pick on an edge of the face moves clear of it too.
fn named_curve_face(st: &ModelState, source: &LinkSource, name: &str) -> Option<(String, usize, Vec3)> {
    let (body, at) = source.on_one_face()?;
    let hit = if st.body(body).is_some() {
        crate::name_lookup::locate_owned_face(st, body, name, at)?
    } else {
        crate::name_lookup::locate_face(st, name, at)?
    };
    let on = st.bodies.get(hit.body).filter(|b| !b.body.is_mesh())?;
    let place = if matches!(source, LinkSource::OnSurface { .. }) { None } else { crate::name_lookup::place_on(on, hit.face, at).flatten() };
    Some((on.name.clone(), hit.face, place.unwrap_or_else(|| hit.pick_point(st, at))))
}

/// [`unchanged_face_at_saved_point`] for a curve made on a face: the one face its saved point lies
/// on, when the curve made on that face is exactly the one the link holds.
#[allow(clippy::too_many_arguments)]
fn unchanged_curve_face_at_saved_point(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    st: &ModelState,
    plane: &Plane,
    sk: &Sketch,
    l: &Link,
    source: &LinkSource,
    name: &str,
) -> Option<(usize, Vec3)> {
    let (body, at) = source.on_one_face()?;
    let target = st.body(body)?;
    if !crate::name_lookup::refound_at_saved_point(name, at, Some(target)) {
        return None;
    }
    let tolerance = (target.body.size() * 1e-6).max(1e-6);
    let held: Vec<&Vec<Vec3>> = sk.link_wires(&l.id).into_iter().filter_map(|i| sk.wires.get(i).map(|w| &w.pts)).collect();
    let unchanged = |index: usize| {
        let none = std::collections::BTreeSet::new();
        resolve_uncached(doc, vals, st, plane, l.kind, source, None, &none, true, l.scan_fit, l.closed_control_spline, [Some(index), None]).is_ok_and(
            |r| {
                !held.is_empty()
                    && r.wires.len() == held.len()
                    && r.wires
                        .iter()
                        .zip(&held)
                        .all(|(now, was)| now.len() == was.len() && now.iter().zip(*was).all(|(a, b)| a.dist(*b) <= tolerance))
            },
        )
    };
    let mut same = crate::name_lookup::faces_at_saved_point(target, at).into_iter().filter(|(index, _)| unchanged(*index));
    let found = same.next()?;
    same.next().is_none().then_some(found)
}

/// The faces the sides of an intersection curve are on by their names ([`named_sides`]).
#[derive(Default)]
struct NamedSides {
    /// Each side's face on its body; `None` for a side that goes by its point.
    on: [Option<usize>; 2],
    /// The name each side was found by, for the link to keep.
    names: [Option<String>; 2],
    notes: Vec<String>,
}

/// The faces the sides of the intersection curve `l` were picked on, by the names it keeps for them
/// ([`Link::kept_sides`]), with each such side of `source` put on its face ([`named_curve_face`]). A
/// face whose name finds nothing is, as in [`unchanged_curve_face_at_saved_point`], the one its
/// saved point lies on, when the curve made with it is exactly the one the link holds. An error is
/// the name of a face that is gone.
fn named_sides(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    st: &ModelState,
    plane: &Plane,
    sk: &Sketch,
    l: &Link,
    source: &mut LinkSource,
) -> std::result::Result<NamedSides, String> {
    let mut found = NamedSides::default();
    // What a side can be: the face found by its name, or those at its point when that finds none.
    let mut can_be: [Vec<(Option<usize>, Option<Vec3>)>; 2] = [vec![(None, None)], vec![(None, None)]];
    let mut missing: Option<(&str, f64)> = None;
    for (k, (side, name)) in source.sides_mut().into_iter().flatten().zip(l.kept_sides()).enumerate() {
        let (Some(name), Some(on)) = (name, on_side(side)) else { continue };
        let LinkSource::Face { body, at } = side else { continue };
        let target = st.body(body);
        if target.is_some_and(|b| b.body.is_mesh()) {
            continue;
        }
        if let Some((holder, index, p)) = named_curve_face(st, &on, name) {
            (*body, *at) = (holder, p);
            (found.on[k], found.names[k]) = (Some(index), Some(name.to_string()));
            can_be[k] = vec![(Some(index), None)];
            continue;
        }
        let Some(target) = target.filter(|b| crate::name_lookup::refound_at_saved_point(name, *at, Some(*b))) else {
            return Err(name.to_string());
        };
        // Faces of one freeform surface stand for the same side: the first of them is tried.
        let mut tried = std::collections::BTreeSet::new();
        can_be[k].clear();
        for (index, p) in crate::name_lookup::faces_at_saved_point(target, *at) {
            if !tried.contains(&index) {
                tried.extend(crate::project3d::smooth_patch(&target.body, index));
                can_be[k].push((Some(index), Some(p)));
            }
        }
        missing = Some((name, missing.map_or(0.0, |(_, size)| size).max(target.body.size())));
        found.notes.push(format!(
            "the face `{name}` an intersection curve was picked on has a new name; it was found again at its saved point, with the same curve"
        ));
    }
    let Some((name, size)) = missing else { return Ok(found) };
    let tolerance = (size * 1e-6).max(1e-6);
    let held: Vec<&Vec<Vec3>> = sk.link_wires(&l.id).into_iter().filter_map(|i| sk.wires.get(i).map(|w| &w.pts)).collect();
    let mut same = None;
    for a in &can_be[0] {
        for b in &can_be[1] {
            let on = [a.0, b.0];
            let none = std::collections::BTreeSet::new();
            let unchanged = resolve_uncached(doc, vals, st, plane, l.kind, source, None, &none, true, l.scan_fit, l.closed_control_spline, on)
                .is_ok_and(|r| {
                    !held.is_empty()
                        && r.wires.len() == held.len()
                        && r.wires
                            .iter()
                            .zip(&held)
                            .all(|(now, was)| now.len() == was.len() && now.iter().zip(*was).all(|(a, b)| a.dist(*b) <= tolerance))
                });
            if unchanged && same.replace((on, [a.1, b.1])).is_some() {
                return Err(name.to_string());
            }
        }
    }
    let Some((on, at)) = same else { return Err(name.to_string()) };
    found.on = on;
    for (side, p) in source.sides_mut().into_iter().flatten().zip(at) {
        if let (LinkSource::Face { at, .. }, Some(p)) = (side, p) {
            *at = p;
        }
    }
    Ok(found)
}

/// An edge link whose stored `name` finds no edge of `body` now, found again as the one edge its
/// saved point `at` lies on, when that is an edge 0.30.1 named from geometry after a later extrude
/// ([`crate::name_lookup::edge_named_by_height`], #15891) and projecting it gives exactly the
/// geometry the link holds, as for a face ([`unchanged_face_at_saved_point`]).
fn unchanged_edge_at_saved_point(st: &ModelState, plane: &Plane, l: &Link, sk: &Sketch, body: &str, name: &str, at: Vec3) -> Option<usize> {
    if l.kind != LinkKind::Project {
        return None;
    }
    let target = st.body(body)?;
    let edge = crate::name_lookup::edge_named_by_height(target, name, at)?;
    let tolerance = (target.body.size() * 1e-6).max(1e-6);
    let r = resolve_named_edge(st, plane, l.kind, body, edge, at, false).ok()?;
    holds_geometry(sk, l, &r.geom, tolerance).then_some(edge)
}

/// Whether link `l` of `sk`, read again as `geom`, keeps exactly the curves it holds: the same
/// curves, their points within `tolerance` of where they were.
fn holds_geometry(sk: &Sketch, l: &Link, geom: &[LinkGeom], tolerance: f64) -> bool {
    let held: Vec<Vec2> = sk.link_points(&l.id).iter().filter_map(|i| sk.points.get(*i).map(|p| p.pos)).collect();
    if held.is_empty() {
        return false;
    }
    let mut probe = sk.clone();
    let Ok(update) = probe.update_link_detail(&l.id, geom) else { return false };
    let now: Vec<Vec2> = probe.link_points(&l.id).iter().filter_map(|i| probe.points.get(*i).map(|p| p.pos)).collect();
    // A circle's radius, a conic's rho or a spline's knots are kept on the curve, not on a
    // point: a read that moved none of the points can still have changed them.
    let same_values = sk.link_curves(&l.id).iter().all(|i| match (sk.curves.get(*i), probe.curves.get(*i)) {
        (Some(held), Some(now)) => held.kind.same_values(&now.kind),
        _ => false,
    });
    !update.rebuilt && now.len() == held.len() && now.iter().zip(&held).all(|(a, b)| a.dist(*b) <= tolerance) && same_values
}

/// A link whose face or edge `name` finds nothing, keeping its geometry. The sketch fails naming
/// every such link; or, built to be shown, the link is marked lost and gets a warning. `None` for a
/// link saved as lost already: it keeps the geometry it was saved with, with a warning
/// ([`LostNames::Fail`]). The outline of the face the sketch is attached to always fails the sketch.
fn lose_named(doc: &Document, sk: &mut Sketch, l: &Link, name: &str, lost_names: LostNames, warn: &mut Vec<String>) -> Option<crate::LostProjection> {
    let what = match l.kind {
        LinkKind::Intersect => format!("intersected {}", l.source.describe_with(&|id| doc.feature_label(id))),
        LinkKind::Include => format!("included {}", l.source.describe_with(&|id| doc.feature_label(id))),
        _ => format!("projected {}", l.source.describe_with(&|id| doc.feature_label(id))),
    };
    let lost = crate::LostProjection {
        link: l.id.clone(),
        what,
        curves: sk.link_curves(&l.id).into_iter().filter_map(|i| sk.curves.get(i)).map(|c| c.id.clone()).collect(),
        points: sk.link_points(&l.id).into_iter().filter_map(|i| sk.points.get(i)).map(|p| p.id.clone()).collect(),
        name: name.to_string(),
        from: features_named_in(doc, name),
    };
    if lost_names == LostNames::Mark {
        sk.set_link_lost(&l.id, true);
        warn.push(lost.warning());
    } else if l.lost && !l.auto_face {
        warn.push(format!("{} was lost already when the design was saved; last geometry retained", lost.label()));
        return None;
    }
    Some(lost)
}

/// The names of the design's features that a face, edge or vertex name `name` refers to, each
/// once, in timeline order. Nothing for a name that does not read, or that names no feature
/// (`Body1:face:3`); a feature no longer in the design is left out.
fn features_named_in(doc: &Document, name: &str) -> Vec<String> {
    use crate::persistent_name::EdgeName;
    let Ok(read) = EdgeName::parse(name) else { return Vec::new() };
    let ids: std::collections::BTreeSet<u64> = read.faces.iter().flat_map(|f| f.features()).map(|f| f.0).collect();
    doc.features.iter().filter(|f| ids.contains(&f.id)).map(|f| f.name.clone()).collect()
}

/// Where the fixed geometry the sketch's 3D constraints are held to is now (#10616): the sketch's
/// own plane, through which a 3D point is held to a 2D point or curve, and each model plane a 3D
/// constraint is held to. A named plane is resolved like any plane reference; a face by its
/// persistent face name, then its exact plane (`Body::planar_face`). A model plane that cannot be
/// resolved stays unresolved, its constraint does not solve, and a warning says why.
pub fn refresh_wire_targets(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    st: &ModelState,
    plane: &Plane,
    sk: &mut Sketch,
    frame: Option<&(u64, crate::Mat)>,
) -> Vec<String> {
    sk.frame = solidcraft_sketch::SketchFrame(Some(*plane));
    let mut warn = Vec::new();
    for c in &mut sk.wire_constraints {
        let id = c.id.clone();
        let Some(solidcraft_sketch::PlaneOf::Model(m)) = c.kind.plane_mut() else { continue };
        if let Err(why) = resolve_model_plane(doc, vals, st, m, frame) {
            warn.push(format!("3D constraint {id}: {why}"));
        }
    }
    warn
}

/// Resolve a model plane a 3D constraint is held to (see [`refresh_wire_targets`]); an error
/// says why it could not be, and leaves it unresolved.
pub fn resolve_model_plane(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    st: &ModelState,
    m: &mut solidcraft_sketch::ModelPlane,
    frame: Option<&(u64, crate::Mat)>,
) -> std::result::Result<(), String> {
    {
        let (source, face_name) = (m.source.clone(), m.face_name.clone());
        let mut resolved_face = None;
        let resolved = match &source {
            LinkSource::Plane { .. } | LinkSource::ConstructionPlane { .. } => match link_plane(doc, &source) {
                Some((pr, label)) => {
                    let owner = match &pr {
                        PlaneRef::Construction { feature, .. } => doc.feature(feature.0).map(|f| f.component).unwrap_or(0),
                        _ => 0,
                    };
                    doc.resolve_plane_in(vals, &pr, 0, owner, Some(st))
                        .and_then(|plane| plane_in_sketch_frame(doc, &pr, plane, st, frame))
                        .map_err(|e| format!("the plane {label} cannot be resolved: {e}"))
                }
                None => Err("the plane cannot be resolved: it is not an origin or construction plane".to_string()),
            },
            LinkSource::Face { body, at } => match &face_name {
                Some(name) => st
                    .body(body.as_str())
                    .and_then(|target| {
                        let (index, _) = crate::naming::face_on_body(target, name, *at)?;
                        let plane = target.body.planar_face(index)?;
                        resolved_face = Some(index);
                        Some(plane)
                    })
                    .ok_or_else(|| format!("the planar face {name} of {body} no longer exists")),
                None => Err(format!("the face of {body} has no name to find it by")),
            },
            other => Err(format!("{} is not a plane", other.describe())),
        };
        m.resolved = resolved.as_ref().ok().copied();
        m.resolved_face = resolved_face;
        resolved.map(|_| ())
    }
}

/// The planar face of the model a 3D constraint is held to, picked through `at` (#10616): of
/// the bodies (`body`, or all), the planar faces whose exact trimmed surface contains `at`.
/// The kernel checks the B-rep's surface and trim curves, then compares the support planes:
/// every face found must lie on one plane, else the pick is refused (a point on an edge between
/// two planar faces). Returns the body, the face's persistent name and its plane.
pub fn pick_planar_face(st: &ModelState, body: Option<&str>, at: Vec3) -> std::result::Result<(String, String, Plane), String> {
    let mut found: Vec<(String, usize, Plane, &crate::ModelBody)> = Vec::new();
    for b in st.bodies.iter().filter(|b| body.is_none_or(|n| b.name == n) && !b.body.is_mesh()) {
        let tol = (b.body.size() * 1e-9).max(1e-6);
        let query = solidcraft_kernel::query::Query::of(&b.body);
        for (_, i) in query.faces_at(at, tol) {
            if let Some(p) = b.body.planar_face(i) {
                found.push((b.name.clone(), i, p, b));
            }
        }
    }
    let Some((name, index, plane, b)) = found.first() else {
        return Err("no planar face of the model passes through that point".into());
    };
    if !found.iter().all(|(_, _, p, _)| solidcraft_kernel::planar::same_plane(p, plane)) {
        return Err("that point lies where faces on different planes meet: pick a point inside one planar face".into());
    }
    let face = b.picked_face_name(*index, at).ok_or_else(|| "that face has no name to keep it by".to_string())?;
    Ok((name.clone(), face, *plane))
}

// ---------------------------------------------------------------------------------------------
// Model lookups

/// The body by name (or, when it is gone or unnamed, the one with geometry nearest `at`) and
/// its display mesh.
fn body_mesh(st: &ModelState, name: &str, at: Vec3) -> Result<(usize, std::sync::Arc<Mesh>)> {
    if let Some(i) = st.bodies.iter().position(|b| b.name == name)
        && let Some(b) = st.bodies.get(i)
    {
        return Ok((i, b.mesh()));
    }
    let mut best: Option<(usize, f64)> = None;
    for (i, b) in st.bodies.iter().enumerate() {
        let m = b.mesh();
        if let Some((_, _, d)) = nearest_face(&m, at)
            && best.is_none_or(|(_, bd)| d < bd)
        {
            best = Some((i, d));
        }
    }
    let (i, _) = best.ok_or_else(|| DocError::Invalid(format!("body {name} no longer exists")))?;
    let b = st.bodies.get(i).ok_or_else(|| DocError::Invalid(format!("body {name} no longer exists")))?;
    Ok((i, b.mesh()))
}

fn closest_on_segment(p: Vec3, a: Vec3, b: Vec3) -> Vec3 {
    let ab = b - a;
    let l2 = ab.len2();
    let t = if l2 > 0.0 { ((p - a).dot(ab) / l2).clamp(0.0, 1.0) } else { 0.0 };
    a + ab * t
}

/// Nearest non-seam edge: (index, closest point, distance).
pub(crate) fn nearest_edge(m: &Mesh, p: Vec3) -> Option<(usize, Vec3, f64)> {
    let mut best: Option<(usize, Vec3, f64)> = None;
    for (i, e) in m.edges.iter().enumerate() {
        // A hidden seam is not picked; an authored split on one smooth surface (a Split Face
        // edge across a cylinder) is a seam too, but drawn and picked, so it projects (#31921).
        if m.seams.get(i).copied().unwrap_or(false) && !m.sharp_edges.get(i).copied().unwrap_or(false) {
            continue;
        }
        for w in e.windows(2) {
            let (Some(a), Some(b)) = (w.first(), w.get(1)) else { continue };
            let q = closest_on_segment(p, *a, *b);
            let d = q.dist(p);
            if best.is_none_or(|(_, _, bd)| d < bd) {
                best = Some((i, q, d));
            }
        }
    }
    best
}

/// Faces considered when a click asks which hole opening it passed through.
const HOLE_MAX_FACES: usize = 8_000;
/// Edges of one body considered for that same question.
const HOLE_MAX_EDGES: usize = 20_000;
/// Edges in one opening. A circular rim is one circle or two semicircles; more is not one hole.
const HOLE_MAX_LOOP_EDGES: usize = 128;

/// The rim of a hole whose opening a ray passes through: each edge named by a point on it,
/// in world space.
#[derive(Clone, Debug, PartialEq)]
pub struct HoleRim {
    /// Name of the body whose face the hole is cut through.
    pub body: String,
    /// Where the ray crosses the opening.
    pub at: Vec3,
    /// One point on each boundary edge of that opening.
    pub edges: Vec<Vec3>,
}

/// The nearest hole opening `origin + t·dir` (t > 0) passes through.
///
/// A click in the dark centre of a hole hits no face: the opening is outside the trimmed B-rep.
/// The rim is the inner loop of the exact planar face the hole is cut through. `visible` skips
/// hidden bodies. `None` when the ray misses every opening, the inputs are not finite, or the
/// body is past the work limits above.
pub fn hole_rim_along_ray(st: &ModelState, origin: Vec3, dir: Vec3, visible: impl Fn(&str) -> bool) -> Option<HoleRim> {
    if !origin.is_finite() || !dir.is_finite() || dir.len2() < 1e-24 {
        return None;
    }
    let mut best: Option<(f64, HoleRim)> = None;
    for body in &st.bodies {
        // `body.body` is already placed exactly. A display mesh's reuse of a definition's pose
        // is not a reason to un-transform the B-rep.
        if !visible(&body.name) || body.body.is_mesh() || body.body.face_count() > HOLE_MAX_FACES || body.body.edge_count() > HOLE_MAX_EDGES {
            continue;
        }
        let Some((t, at, edges)) = opening_along_ray(&body.body, origin, dir) else { continue };
        let along = t * dir.len();
        if !(along > 1e-9) || edges.is_empty() || edges.len() > HOLE_MAX_LOOP_EDGES || edges.iter().any(|p| !p.is_finite()) {
            continue;
        }
        let rim = HoleRim { body: body.name.clone(), at, edges };
        if best.as_ref().is_none_or(|(d, _)| along < *d) {
            best = Some((along, rim));
        }
    }
    best.map(|(_, rim)| rim)
}

/// Distance along `dir` (not necessarily unit) to the nearest opening, the point there, and one
/// exact point on each of its full edges. All in the body's own coordinates.
fn opening_along_ray(body: &solidcraft_kernel::Body, origin: Vec3, dir: Vec3) -> Option<(f64, Vec3, Vec<Vec3>)> {
    let planes = planar_faces(body)?;
    let span = ray_bounds(origin, dir, &body.exact_bounds().ok()?)?;
    let mut best: Option<(f64, Vec3, Vec<Vec3>)> = None;
    for (face, plane) in planes.iter().enumerate() {
        let Some(plane) = plane else { continue };
        let den = dir.dot(plane.normal());
        if den.abs() < 1e-12 * dir.len().max(1.0) {
            continue;
        }
        let t = (plane.origin - origin).dot(plane.normal()) / den;
        if !(t.is_finite() && t >= span.0 && t <= span.1) || best.as_ref().is_some_and(|(d, _, _)| t >= *d) {
            continue;
        }
        let at = origin + dir * t;
        if !at.is_finite() || !matches!(body.classify_point(at), Ok(solidcraft_kernel::PointClass::Outside)) {
            continue;
        }
        let Some(edges) = hole_edges(body, face, at) else { continue };
        best = Some((t, at, edges));
    }
    best
}

/// The forward interval where a ray overlaps a body's exact box.
fn ray_bounds(origin: Vec3, dir: Vec3, bounds: &solidcraft_geom::Aabb3) -> Option<(f64, f64)> {
    let mut range: (f64, f64) = (0.0, f64::INFINITY);
    for (o, d, lo, hi) in
        [(origin.x, dir.x, bounds.min.x, bounds.max.x), (origin.y, dir.y, bounds.min.y, bounds.max.y), (origin.z, dir.z, bounds.min.z, bounds.max.z)]
    {
        if d.abs() <= 1e-14 * dir.len().max(1.0) {
            if o < lo || o > hi {
                return None;
            }
            continue;
        }
        let a = (lo - o) / d;
        let b = (hi - o) / d;
        range = (range.0.max(a.min(b)), range.1.min(a.max(b)));
    }
    let t = (range.0 > 1e-6).then_some(range.0).or_else(|| (range.1 > 1e-6).then_some(1e-6))?;
    (t.is_finite() && range.1.is_finite() && t <= range.1).then_some((t, range.1))
}

/// The exact plane of each B-rep face that has one, `None` for every other face.
fn planar_faces(body: &solidcraft_kernel::Body) -> Option<Vec<Option<Plane>>> {
    (!body.is_mesh() && body.face_count() <= HOLE_MAX_FACES).then(|| (0..body.face_count()).map(|face| body.planar_face(face)).collect())
}

/// One exact point on each edge of the innermost hole boundary containing `at`. Canonical loop
/// winding distinguishes holes from material: outer loops are CCW, inner loops CW in the face's
/// natural B-rep frame. Neither a display triangle nor a display polyline decides this.
fn hole_edges(body: &solidcraft_kernel::Body, face: usize, at: Vec3) -> Option<Vec<Vec3>> {
    // Only a plane's native frame is read: a free-form surface is never copied for it.
    if solidcraft_kernel::face_label(body, face) != solidcraft_kernel::FaceLabel::Plane {
        return None;
    }
    let frame = match body.face_exact(face)?.surface {
        solidcraft_kernel::api::record::brep::Surface::Plane { origin, u_axis, v_axis } => {
            let o = Vec3::from(origin);
            (o, o + Vec3::from(u_axis), o + Vec3::from(v_axis))
        }
        solidcraft_kernel::api::record::brep::Surface::PlaneThrough { origin, u_point, v_point } => {
            (Vec3::from(origin), Vec3::from(u_point), Vec3::from(v_point))
        }
        _ => return None,
    };
    let native = Plane { origin: frame.0, x: frame.1 - frame.0, y: frame.2 - frame.0 };
    let (u, v) = plane_point(native, at)?;
    let mut loops = Vec::new();
    let mut work = 0usize;
    let shapes = body.topology().face_loops(face)?;
    let pcurves = body.face_pcurves(face).ok()?;
    for (shape, edges) in shapes.iter().zip(&pcurves) {
        if matches!(shape, solidcraft_kernel::api::topology::TopoLoop::Vertex(_)) {
            continue;
        }
        work = work.checked_add(edges.len())?;
        if work > HOLE_MAX_EDGES || edges.is_empty() || edges.len() > HOLE_MAX_LOOP_EDGES {
            return None;
        }
        // Body::exact_bounds gave the caller its ray interval. Loop orientation is independent
        // of exact body placement, including a reflected B-rep whose face frame changed.
        let area = loop_area(edges)?;
        loops.push((area, edges));
    }
    // The innermost containing negative loop is the hole, and its immediately larger
    // containing loop must be a positive material boundary. This also allows nested holes
    // and islands without relying on producer loop ordering.
    loops.sort_by(|a, b| a.0.abs().total_cmp(&b.0.abs()));
    let containing: Vec<(f64, &[solidcraft_kernel::api::body_values::UsePcurve])> =
        loops.iter().filter(|(_, edges)| loop_contains(edges, u, v)).map(|(area, edges)| (*area, edges.as_slice())).collect();
    let (&(area, edges), enclosing) = containing.split_first()?;
    if area >= 0.0 || enclosing.first().is_none_or(|(outer_area, _)| *outer_area <= 0.0) {
        return None;
    }

    edges
        .iter()
        .map(|used| {
            let curve = body.edge_curve(usize::try_from(used.edge).ok()?)?;
            let [t0, t1] = curve.interval();
            curve.point(t0.midpoint(t1)).filter(|p| p.is_finite())
        })
        .collect::<Option<Vec<_>>>()
        .filter(|points| !points.is_empty())
}

/// Point on a plane in its native B-rep surface coordinates. `PlaneThrough` axes are arbitrary
/// spanning vectors, whereas `Plane::new` orthonormalises them for sketch/body geometry.
fn plane_point(plane: Plane, at: Vec3) -> Option<(f64, f64)> {
    let d = at - plane.origin;
    let a = plane.x.len2();
    let b = plane.x.dot(plane.y);
    let c = plane.y.len2();
    let den = a * c - b * b;
    let x = d.dot(plane.x);
    let y = d.dot(plane.y);
    let (u, v) = ((x * c - y * b) / den, (y * a - x * b) / den);
    (den.abs() > 1e-24 && u.is_finite() && v.is_finite()).then_some((u, v))
}

/// Signed area of an ordered B-rep loop, evaluated on its exact pcurve geometry.
/// Homogeneous rational weights are retained: this does not flatten a rational circle to its
/// control polygon or consult the display tessellation.
pub(crate) fn loop_area(edges: &[solidcraft_kernel::api::body_values::UsePcurve]) -> Option<f64> {
    let mut work = HOLE_MAX_AREA_WORK;
    let mut area = 0.0;
    for used in edges {
        let oriented = if used.forward { 1.0 } else { -1.0 };
        area += oriented * pcurve_spans(used, &mut work)?.iter().sum::<f64>();
    }
    (area != 0.0 && area.is_finite()).then_some(area)
}

/// Total spline decomposition and integration across one loop.
const HOLE_MAX_AREA_WORK: usize = 2_000_000;

/// Area contributions of an edge's exact pcurve over its active parameter interval. Each
/// polynomial piece of that curve becomes one Bézier, with every rational weight retained.
fn pcurve_spans(used: &solidcraft_kernel::api::body_values::UsePcurve, work: &mut usize) -> Option<Vec<f64>> {
    use solidcraft_geom::bspline::{HPoint, insert_to_multiplicity, segment};
    let [t0, t1] = used.pcurve.interval()?;
    let (knots, control) = match &used.pcurve {
        solidcraft_kernel::api::record::brep::Curve2::Spline { knots, points } => {
            (knots.as_slice(), points.iter().map(|p| HPoint::weighted(Vec3::new(p[0], p[1], 0.0), 1.0)).collect::<Vec<_>>())
        }
        solidcraft_kernel::api::record::brep::Curve2::RationalSpline { knots, homogeneous } => {
            (knots.as_slice(), homogeneous.iter().map(|p| HPoint { x: p[0], y: p[1], z: 0.0, w: p[2] }).collect::<Vec<_>>())
        }
    };
    let degree = knots.len().checked_sub(control.len() + 1)?;
    *work = work.checked_sub(control.len().checked_mul(knots.len())?.checked_mul(degree + 1)?)?;
    let (k, c) = segment(degree, knots, &control, t0, t1).ok()?;
    let mut interior: Vec<f64> = k.iter().copied().filter(|t| *t > t0 && *t < t1).collect();
    interior.dedup();
    let (k, c) = insert_to_multiplicity(degree, &k, &c, &interior, degree).ok()?;
    let mut spans = Vec::new();
    for i in degree..c.len() {
        let (a, b) = (*k.get(i)?, *k.get(i + 1)?);
        if a < b {
            *work = work.checked_sub(1)?;
            spans.push(bezier_area(c.get(i - degree..=i)?)?);
        }
    }
    (!spans.is_empty()).then_some(spans)
}

fn bezier_area(control: &[solidcraft_geom::bspline::HPoint]) -> Option<f64> {
    let point = |p: solidcraft_geom::bspline::HPoint| {
        let q = p.project()?;
        Some(Vec2::new(q.x, q.y))
    };
    if control.len() == 2 {
        return Some(solidcraft_geom::bezier(&[point(*control.first()?)?, point(*control.last()?)?])?.area_term());
    }
    if let [a, apex, b] = control {
        let (wa, wb, wc) = (a.w, apex.w, b.w);
        let w = wb / (wa * wc).sqrt();
        if !(w.is_finite() && w > 0.0) {
            return None;
        }
        return Some(Seg2::Conic { a: point(*a)?, apex: point(*apex)?, b: point(*b)?, w }.area_term());
    }
    if control.iter().all(|p| p.w == 1.0) {
        let points = control.iter().copied().map(point).collect::<Option<Vec<_>>>()?;
        return Some(solidcraft_geom::bezier(&points)?.area_term());
    }
    rational_area(control)
}

/// An integral over a general rational Bézier. Homogeneous de Casteljau evaluates
/// (X,Y,W), while the quotient derivative gives ½(x y' - y x') = (X Y' - X' Y)/(2W²).
/// Bounded Gauss–Legendre quadrature evaluates that exact curve, not a fitted polygon.
fn rational_area(control: &[solidcraft_geom::bspline::HPoint]) -> Option<f64> {
    use solidcraft_geom::bspline::HPoint;
    if control.len() < 3 || control.iter().any(|p| !p.is_finite() || p.w <= 0.0) {
        return None;
    }
    let difference: Vec<HPoint> = control.windows(2).map(|w| (w[1] - w[0]) * (control.len() - 1) as f64).collect();
    let at = |control: &[HPoint], t: f64| -> Option<HPoint> {
        if !(0.0..=1.0).contains(&t) {
            return None;
        }
        let mut work = control.to_vec();
        while work.len() > 1 {
            work = work.windows(2).map(|w| w[0] * (1.0 - t) + w[1] * t).collect();
        }
        let p = *work.first()?;
        // W'(t) on the derivative net may be zero or negative on a valid curve; only
        // the curve's own W(t) must stay positive.
        p.is_finite().then_some(p)
    };
    const GL5: [(f64, f64); 5] = [
        (0.046_910_077_030_668, 0.118_463_442_528_095),
        (0.230_765_344_947_158, 0.239_314_335_249_683),
        (0.5, 0.284_444_444_444_444),
        (0.769_234_655_052_842, 0.239_314_335_249_683),
        (0.953_089_922_969_332, 0.118_463_442_528_095),
    ];
    let mut area = 0.0;
    for i in 0..16 {
        for (x, weight) in GL5 {
            let t = (i as f64 + x) / 16.0;
            let q = at(control, t).filter(|q| q.w > 0.0)?;
            let d = at(&difference, t)?;
            let part = weight * (q.x * d.y - q.y * d.x) / (2.0 * q.w * q.w * 16.0);
            if !part.is_finite() {
                return None;
            }
            area += part;
        }
    }
    area.is_finite().then_some(area)
}

/// Exact B-rep pcurve crossing containment. This follows the kernel's isoparametric face clipping:
/// samples only bracket crossings; bisection then solves each one on the pcurve itself.
fn loop_contains(edges: &[solidcraft_kernel::api::body_values::UsePcurve], u: f64, v: f64) -> bool {
    let mut cuts = Vec::new();
    for used in edges {
        let Some([t0, t1]) = used.pcurve.interval() else { return false };
        let samples = pcurve_levels(&used.pcurve, t0, t1);
        for pair in samples.windows(2) {
            let (Some(a), Some(b)) = (pair.first().copied(), pair.last().copied()) else { return false };
            let Some((qa, qb)) = solidcraft_kernel::curves::pcurve_eval(&used.pcurve, a).zip(solidcraft_kernel::curves::pcurve_eval(&used.pcurve, b))
            else {
                return false;
            };
            let above_a = qa[1] > v;
            if above_a == (qb[1] > v) {
                continue;
            }
            let (mut lo, mut hi) = (a, b);
            for _ in 0..80 {
                let mid = lo.midpoint(hi);
                let Some(q) = solidcraft_kernel::curves::pcurve_eval(&used.pcurve, mid) else { return false };
                if (q[1] > v) == above_a {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            let Some(q) = solidcraft_kernel::curves::pcurve_eval(&used.pcurve, lo.midpoint(hi)).filter(|q| q[0].is_finite()) else { return false };
            cuts.push(q[0]);
        }
    }
    let mut inside = false;
    cuts.sort_by(f64::total_cmp);
    let mut previous = None;
    for cut in cuts {
        if previous.is_none_or(|last| cut > last) && cut > u {
            inside = !inside;
        }
        previous = Some(cut);
    }
    inside
}

/// At least 64 levels of each exact record interval, with internal spline knots included. Limited
/// by solidcore-record's bounded knot and control-point counts.
fn pcurve_levels(curve: &solidcraft_kernel::api::record::brep::Curve2, lo: f64, hi: f64) -> Vec<f64> {
    const LEVELS: usize = 64;
    let knots = match curve {
        solidcraft_kernel::api::record::brep::Curve2::Spline { knots, .. }
        | solidcraft_kernel::api::record::brep::Curve2::RationalSpline { knots, .. } => knots.as_slice(),
    };
    let mut out: Vec<_> = (0..=LEVELS).map(|i| lo + (hi - lo) * i as f64 / LEVELS as f64).collect();
    out.extend(knots.iter().copied().filter(|t| *t > lo && *t < hi));
    out.sort_by(f64::total_cmp);
    out.dedup_by(|a, b| (*a - *b).abs() <= (lo.abs() + hi.abs() + 1.0) * f64::EPSILON * 8.0);
    out
}

/// Nearest face: (B-rep face index, closest point, distance).
pub(crate) fn nearest_face(m: &Mesh, p: Vec3) -> Option<(u32, Vec3, f64)> {
    let mut best: Option<(u32, Vec3, f64)> = None;
    for (t, f) in m.triangles.iter().zip(&m.tri_face) {
        let Some([a, b, c]) = m.tri(t) else { continue };
        let q = cad_geom::simplify::closest_on_triangle(p, a, b, c);
        let d = q.dist(p);
        if best.is_none_or(|(_, _, bd)| d < bd) {
            best = Some((*f, q, d));
        }
    }
    best
}

/// A full circle split by a seam comes out as two arcs between the same two points, but some
/// meshes give the same half twice. That is a circle too: turn the duplicate into the other half
/// so re-reading an unchanged face always gives the same two complementary arcs.
///
/// Only a half turn can be read as either half. Any other arc given twice is two edges on the same
/// arc, such as both rims of a rounded corner seen along its axis, and stays as it is.
fn merge_split_circles(geom: Vec<LinkGeom>) -> Vec<LinkGeom> {
    const TOL: f64 = 1e-6;
    /// How far off its centre a half turn's chord may pass, as a share of the chord: a half fitted
    /// to a mesh is not exact.
    const HALF: f64 = 1e-3;
    let near = |p: Vec2, q: Vec2| p.dist(q) <= TOL * (1.0 + p.len().max(q.len()));
    let mut out = geom.clone();
    for (i, first) in geom.iter().enumerate() {
        let LinkGeom::Arc { c, a, b } = *first else { continue };
        if a.lerp(b, 0.5).dist(c) > HALF * a.dist(b) {
            continue;
        }
        for (second, slot) in geom.iter().zip(out.iter_mut()).skip(i + 1) {
            if let LinkGeom::Arc { c: c2, a: a2, b: b2 } = *second
                && near(c, c2)
                && near(a, a2)
                && near(b, b2)
            {
                *slot = LinkGeom::Arc { c, a: b, b: a };
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Projection

fn project_sketch_curve(sk: &Sketch, from: &Plane, ci: usize, to: &Plane, closed_control_spline: bool) -> Result<Vec<LinkGeom>> {
    let map = |p: Vec2| to.to_local(from.to_world(p));
    let sampled = || {
        let pts: Vec<Vec3> = sk.polyline(ci).iter().map(|p| from.to_world(*p)).collect();
        fit_world(to, &pts)
    };
    let relation = solidcraft_kernel::projection::plane_relation(from, to);
    let parallel = relation.parallel;
    let edge_on = relation.edge_on;
    let flip = relation.flip;
    Ok(match sk.curves.get(ci).map(|c| &c.kind) {
        Some(CurveKind::Line { a, b }) => match (sk.point(*a), sk.point(*b)) {
            (Some(a), Some(b)) => {
                let (a, b) = (map(a), map(b));
                if a.dist(b) > 1e-7 { vec![LinkGeom::Line(a, b)] } else { vec![LinkGeom::Point(a)] }
            }
            _ => Vec::new(),
        },
        Some(CurveKind::Circle { c, r }) if parallel => sk.point(*c).map(|c| vec![LinkGeom::Circle(map(c), *r)]).unwrap_or_default(),
        Some(CurveKind::Arc { c, a, b }) if parallel => match (sk.point(*c), sk.point(*a), sk.point(*b)) {
            (Some(c), Some(a), Some(b)) => {
                let (c, a, b) = (map(c), map(a), map(b));
                vec![if flip { LinkGeom::Arc { c, a: b, b: a } } else { LinkGeom::Arc { c, a, b } }]
            }
            _ => Vec::new(),
        },
        // Free-form curves in a parallel plane map exactly through their defining points.
        Some(CurveKind::Ellipse { c, m, r }) if parallel => match (sk.point(*c), sk.point(*m)) {
            (Some(c), Some(m)) => vec![LinkGeom::Ellipse { c: map(c), major: map(m), minor: *r }],
            _ => Vec::new(),
        },
        Some(CurveKind::Spline { pts, control: false, periodic, nurbs: None, handles, .. }) if !handles.is_empty() => {
            let source: Vec<Vec2> =
                pts.iter().map(|p| sk.point(*p).ok_or_else(|| DocError::Invalid("missing source spline point".into()))).collect::<Result<_>>()?;
            let tangents: Vec<Vec2> = handles
                .iter()
                .map(|p| sk.point(*p).ok_or_else(|| DocError::Invalid("missing source spline handle".into())))
                .collect::<Result<_>>()?;
            let pieces = solidcraft_sketch::fit_beziers_with_handles(&source, &tangents, *periodic).map_err(|e| DocError::Invalid(e.to_string()))?;
            projection_links(
                solidcraft_kernel::projection::project_beziers(from, to, &pieces, edge_on, solidcraft_sketch::MAX_COORD)
                    .map_err(|e| DocError::Invalid(e.to_string()))?,
            )?
        }
        Some(CurveKind::Spline { pts, control, degree, periodic, nurbs, .. }) => {
            let source: Vec<Vec2> =
                pts.iter().map(|p| sk.point(*p).ok_or_else(|| DocError::Invalid("missing source spline point".into()))).collect::<Result<_>>()?;
            if *control && *periodic && closed_control_spline {
                if edge_on {
                    let Some(segs) = sk.exact_segs(ci) else {
                        return Ok(sampled());
                    };
                    let pieces: Vec<solidcraft_kernel::projection::PlanarPiece> = segs
                        .into_iter()
                        .map(|seg| {
                            solidcraft_kernel::projection::PlanarPiece::Seg(match seg {
                                Seg2::Cubic { p0, p1, p2, p3 } => Seg2::Cubic { p0: map(p0), p1: map(p1), p2: map(p2), p3: map(p3) },
                                Seg2::Bezier { n, mut p } => {
                                    for q in p.iter_mut().take(usize::from(n) + 1) {
                                        *q = map(*q);
                                    }
                                    Seg2::Bezier { n, p }
                                }
                                other => other,
                            })
                        })
                        .collect();
                    projection_links(
                        solidcraft_kernel::projection::classify_pieces(
                            to,
                            &pieces,
                            solidcraft_sketch::MAX_SPLINE_POINTS,
                            solidcraft_sketch::MAX_COORD,
                        )
                        .map_err(|e| DocError::Invalid(e.to_string()))?,
                    )?
                } else {
                    let projected = solidcraft_kernel::projection::project_points(from, to, &source);
                    if projected.len() != source.len() {
                        return Err(DocError::Invalid("exact projected spline points are unavailable without a kernel".into()));
                    }
                    if projected.iter().any(|p| {
                        !p.x.is_finite() || !p.y.is_finite() || p.x.abs() >= solidcraft_sketch::MAX_COORD || p.y.abs() >= solidcraft_sketch::MAX_COORD
                    }) {
                        return Err(DocError::Invalid("exact projected spline coordinates exceed sketch limits".into()));
                    }
                    vec![LinkGeom::Spline { pts: projected, control: true, degree: *degree, periodic: true, nurbs: None }]
                }
            } else if *control {
                let metadata = nurbs.as_ref().map(|n| (n.knots.as_slice(), n.weights.as_slice()));
                projection_links(
                    solidcraft_kernel::projection::project_control(
                        from,
                        to,
                        &source,
                        usize::from(*degree),
                        metadata,
                        edge_on,
                        solidcraft_sketch::MAX_COORD,
                    )
                    .map_err(|e| DocError::Invalid(e.to_string()))?,
                )?
            } else if parallel {
                vec![LinkGeom::Spline {
                    pts: solidcraft_kernel::projection::project_points(from, to, &source),
                    control: false,
                    degree: *degree,
                    periodic: *periodic,
                    nurbs: None,
                }]
            } else {
                projection_links(
                    solidcraft_kernel::projection::project_fit(
                        from,
                        to,
                        &source,
                        *periodic,
                        solidcraft_sketch::MAX_SPLINE_POINTS,
                        edge_on,
                        solidcraft_sketch::MAX_COORD,
                    )
                    .map_err(|e| DocError::Invalid(e.to_string()))?,
                )?
            }
        }
        // A circle or arc seen edge on is the line it covers, out to its own extremes: samples of
        // it fall short of them, by up to its chord tolerance (#17482).
        Some(CurveKind::Circle { .. } | CurveKind::Arc { .. }) if edge_on => {
            match solidcraft_kernel::projection::project_arcs(from, to, &sk.segs(ci), solidcraft_sketch::MAX_COORD)
                .map_err(|e| DocError::Invalid(e.to_string()))?
            {
                Some(geometry) => projection_links(geometry)?,
                None => sampled(),
            }
        }
        Some(CurveKind::Conic { a, b, apex, rho }) if parallel => match (sk.point(*a), sk.point(*apex), sk.point(*b)) {
            (Some(a), Some(x), Some(b)) => vec![LinkGeom::Conic { a: map(a), apex: map(x), b: map(b), rho: *rho }],
            _ => Vec::new(),
        },
        Some(_) => sampled(),
        None => Vec::new(),
    })
}

/// A circle in space (centre, unit normal, radius) through the polyline's points, and whether
/// the polyline closes. Its points lie on it within `within`, by default 1e-7 of the radius.
fn circle3(pts: &[Vec3], within: Option<f64>) -> Option<(Vec3, Vec3, f64, bool)> {
    let n = pts.len();
    if n < 4 {
        return None;
    }
    let closed = pts.first()?.dist(*pts.last()?) <= 1e-9 * pts.first()?.len().max(1.0);
    let (a, b, c) = if closed { (*pts.first()?, *pts.get(n / 3)?, *pts.get(2 * n / 3)?) } else { (*pts.first()?, *pts.get(n / 2)?, *pts.last()?) };
    let (ab, ac) = (b - a, c - a);
    let nrm = ab.cross(ac);
    let l2 = nrm.len2();
    if l2 < 1e-24 {
        return None;
    }
    // Circumcentre of the triangle a, b, c.
    let centre = a + (nrm.cross(ab) * ac.len2() + ac.cross(nrm) * ab.len2()) / (2.0 * l2);
    let r = centre.dist(a);
    let un = nrm.normalized()?;
    let tol = within.unwrap_or(1e-7 * r.max(1.0));
    pts.iter().all(|p| (p.dist(centre) - r).abs() < tol && (*p - centre).dot(un).abs() < tol).then_some((centre, un, r, closed))
}

/// A circle seen at a slant is an ellipse, exactly: a full circle becomes an ellipse; an arc
/// becomes conics (rational quadratic Béziers of at most 90 degrees each — parallel projection
/// keeps their weights).
fn tilted_circle(plane: &Plane, pts: &[Vec3], within: Option<f64>) -> Option<Vec<LinkGeom>> {
    let (c, n, r, closed) = circle3(pts, within)?;
    let sn = plane.normal();
    let cosang = n.dot(sn).abs();
    if !(1e-9..=1.0 - 1e-12).contains(&cosang) {
        return None;
    }
    if closed {
        let u = n.cross(sn).normalized()?;
        return Some(vec![LinkGeom::Ellipse { c: plane.to_local(c), major: plane.to_local(c + u * r), minor: r * cosang }]);
    }
    // Sweep from the first point along the polyline's direction.
    let p0 = *pts.first()?;
    let e1 = (p0 - c).normalized()?;
    let e2 = n.cross(e1);
    let ang = |p: Vec3| (p - c).dot(e2).det_atan2((p - c).dot(e1));
    let mut sweep = 0.0;
    for w in pts.windows(2) {
        let mut d = ang(w[1]) - ang(w[0]);
        while d > std::f64::consts::PI {
            d -= std::f64::consts::TAU;
        }
        while d < -std::f64::consts::PI {
            d += std::f64::consts::TAU;
        }
        sweep += d;
    }
    let k = ((sweep.abs() / std::f64::consts::FRAC_PI_2).ceil() as usize).clamp(1, 8);
    let h = sweep / k as f64;
    let at = |t: f64| c + (e1 * t.det_cos() + e2 * t.det_sin()) * r;
    let w = (h.abs() / 2.0).det_cos();
    let rho = w / (1.0 + w);
    let mut out = Vec::new();
    for i in 0..k {
        let (t0, t1) = (h * i as f64, h * (i + 1) as f64);
        let apex = c + (e1 * ((t0 + t1) / 2.0).det_cos() + e2 * ((t0 + t1) / 2.0).det_sin()) * (r / w);
        out.push(LinkGeom::Conic { a: plane.to_local(at(t0)), apex: plane.to_local(apex), b: plane.to_local(at(t1)), rho });
    }
    Some(out)
}

/// A smooth chain that fitting broke into many short lines is better as one fit spline (a
/// projected spline edge or elliptical arc): when a spline through a few of its points stays
/// within `tol` of all of them.
fn as_spline(pts: &[Vec2], tol: f64) -> Option<LinkGeom> {
    let n = pts.len();
    if n < 4 {
        return None;
    }
    // No sharp corners.
    for w in pts.windows(3) {
        let (Some(u), Some(v)) = ((w[1] - w[0]).normalized(), (w[2] - w[1]).normalized()) else { continue };
        if u.dot(v) < 30f64.to_radians().det_cos() {
            return None;
        }
    }
    for k in [8usize, 16, 32, 64] {
        let step = (n - 1) as f64 / k as f64;
        let mut fit: Vec<Vec2> = (0..=k).map(|i| pts[((i as f64 * step).round() as usize).min(n - 1)]).collect();
        fit.dedup_by(|a, b| a.dist(*b) < 1e-12);
        if fit.len() < 2 {
            return None;
        }
        let poly = solidcraft_sketch::spline_polyline(&fit, false, 3);
        let ok = pts.iter().all(|q| {
            poly.windows(2)
                .map(|w| {
                    let (a, b) = (w[0], w[1]);
                    let d = b - a;
                    let t = if d.len2() > 0.0 { ((*q - a).dot(d) / d.len2()).clamp(0.0, 1.0) } else { 0.0 };
                    q.dist(a + d * t)
                })
                .fold(f64::INFINITY, f64::min)
                <= tol
        });
        if ok {
            return Some(LinkGeom::Spline { pts: fit, control: false, degree: 3, periodic: false, nurbs: None });
        }
    }
    None
}

/// The line where another plane crosses the sketch plane (None when parallel).
fn plane_trace(sk: &Plane, other: &Plane) -> Option<LinkGeom> {
    let m = other.normal();
    let (a, b) = (sk.x.dot(m), sk.y.dot(m));
    let n2 = a * a + b * b;
    if n2 < 1e-12 {
        return None;
    }
    let c = (other.origin - sk.origin).dot(m);
    let p0 = Vec2::new(a, b) * (c / n2);
    let u = Vec2::new(-b, a).normalized()?;
    Some(LinkGeom::Line(p0 - u * AXIS_HALF, p0 + u * AXIS_HALF))
}

/// The plane `pr` names, in the frame the sketch is in. A construction plane of another
/// component is in that component's own frame: brought into the sketch's, the trace of the
/// two planes is where they meet, and not where the plane's own frame has it (#17534).
fn plane_in_sketch_frame(doc: &Document, pr: &PlaneRef, plane: Plane, st: &ModelState, frame: Option<&(u64, crate::Mat)>) -> Result<Plane> {
    let PlaneRef::Construction { feature, .. } = pr else { return Ok(plane) };
    // The sketch's own frame: the component it is authored in and where that component stands.
    let Some((author, author_frame)) = frame else { return Ok(plane) };
    if doc.occurrences.is_empty() {
        return Ok(plane);
    }
    // The component the construction plane belongs to: the frame its geometry is in.
    let owner = doc.features.iter().find(|f| f.id == feature.0).map(|f| f.component).unwrap_or(*author);
    if owner == *author {
        return Ok(plane);
    }
    // The plane as it was built, in its own component's frame.
    let built = match st.construct.iter().find(|c| c.feature == feature.0).map(|c| &c.geom) {
        Some(crate::construct::ConstructGeom::Plane(built)) => built,
        // The uncached resolver also returns the construction plane in its owner's frame.
        _ => &plane,
    };
    let inverse = crate::mat_inverse(author_frame).ok_or_else(|| DocError::Invalid("the sketch's frame cannot be inverted".into()))?;
    let m = crate::mat_mul(&inverse, &doc.component_transform(owner));
    crate::eval::placed_plane(&m, built)
}

/// Most corners a mesh face's outline has and is still taken for a polygon.
const MESH_POLYGON_CORNERS: usize = 12;

/// The outline of a mesh body's flat patch (a closed loop of its corners) as lines and arcs. Any
/// triangle's corners and any rectangle's lie on one circle, so only a loop of more corners than
/// [`MESH_POLYGON_CORNERS`], all on one circle, is a tessellated circle, an ellipse on a slanted
/// plane; and the sides of a polygon stay lines, never one fitted spline (#13464). A mesh file
/// keeps its corners in single precision, so they lie on the circle within about 1e-7 of their
/// distance from the origin, not of the circle's size; and never more loosely than 1e-4 of the
/// outline's own size, so a small outline far from the origin is not taken for a circle it misses.
fn fit_mesh_outline(plane: &Plane, pts: &[Vec3]) -> Vec<LinkGeom> {
    let (lo, hi) = pts.iter().fold(
        (Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY), Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY)),
        |(lo, hi), p| (lo.min(*p), hi.max(*p)),
    );
    let size = lo.dist(hi);
    let within = (pts.iter().map(|p| p.len()).fold(1.0, f64::max) * 1e-6).min(size * 1e-4);
    if pts.len() > MESH_POLYGON_CORNERS + 1
        && let Some(e) = tilted_circle(plane, pts, Some(within))
    {
        return e;
    }
    let p2: Vec<Vec2> = pts.iter().map(|p| plane.to_local(*p)).collect();
    let mut out = Vec::new();
    fit_chain(&p2, None, &mut out);
    out
}

/// Project a world polyline and fit lines and arcs to it.
fn fit_world(plane: &Plane, pts: &[Vec3]) -> Vec<LinkGeom> {
    if let Some(e) = tilted_circle(plane, pts, None) {
        return e;
    }
    let p2: Vec<Vec2> = pts.iter().map(|p| plane.to_local(*p)).collect();
    let mut out = Vec::new();
    fit_chain(&p2, None, &mut out);
    // Many little lines from one smooth edge: a spline instead.
    if out.len() > 4 && out.iter().all(|g| matches!(g, LinkGeom::Line(..))) {
        let ext = p2.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| (lo.min(p.x).min(p.y), hi.max(p.x).max(p.y)));
        if let Some(sp) = as_spline(&p2, (ext.1 - ext.0).abs().max(1e-9) * 1e-4) {
            return vec![sp];
        }
    }
    out
}

/// Where a world polyline crosses the plane.
fn section_of_polyline(plane: &Plane, pts: &[Vec3]) -> Vec<LinkGeom> {
    let mut out: Vec<LinkGeom> = Vec::new();
    for w in pts.windows(2) {
        let (Some(a), Some(b)) = (w.first(), w.get(1)) else { continue };
        let (ha, hb) = (plane.height(*a), plane.height(*b));
        if (ha > 0.0) != (hb > 0.0) || ha == 0.0 {
            let t = if (ha - hb).abs() < 1e-15 { 0.0 } else { ha / (ha - hb) };
            let p = plane.to_local(a.lerp(*b, t));
            if !out.iter().any(|g| matches!(g, LinkGeom::Point(q) if q.dist(p) < 1e-7)) {
                out.push(LinkGeom::Point(p));
            }
        }
    }
    out
}

/// Which way the surface faces at triangle `t`: its normals at the corners, added. A flat triangle
/// close to the outline can tip the other way from the surface it approximates (one whose far
/// corner lies inside the chord of its near edge), which would add spurs to the outline. The
/// triangle's own normal `flat` when a corner has none, or when they aren't that surface's: unit,
/// and close to `flat` (normals averaged across a crease, as an imported mesh may have, are not).
fn surface_facing(m: &Mesh, t: &[u32; 3], flat: Vec3) -> Vec3 {
    /// Least cosine between a corner's normal and the triangle's: about 26 degrees.
    const AGREES: f64 = 0.9;
    let mut sum = Vec3::ZERO;
    for i in t {
        match m.normals.get(*i as usize).and_then(|v| v.normalized()) {
            Some(v) if v.dot(flat) >= AGREES => sum += v,
            _ => return flat,
        }
    }
    sum.normalized().unwrap_or(flat)
}

/// Whole-body outlines already traced, newest first. Each is kept with what it was traced from,
/// which is all it depends on ([`exact_silhouette_traced`]): the body (kept, so its shared data
/// stays alive and no other body is taken for it), its record as written (JSON, which tells
/// `-0.0` from `0.0`), its size, whether it is a mesh, and the sketch plane as written. A re-evaluation that makes the
/// very same body ([`solidcraft_kernel::Body::same_shape`]), or one with the same record and
/// size (recomputing the timeline, opening the design again), reuses the outline.
struct TracedOutline {
    body: solidcraft_kernel::Body,
    record: String,
    size: u64,
    plane: String,
    outline: Option<Vec<LinkGeom>>,
}
static OUTLINES: std::sync::Mutex<Vec<TracedOutline>> = std::sync::Mutex::new(Vec::new());
const OUTLINES_KEPT: usize = 16;
/// Records written longer than this (bytes) are not kept: comparing them would cost more than
/// it saves, and they would hold too much memory.
const OUTLINE_RECORD_MAX: usize = 4 << 20;

/// [`exact_silhouette_traced`], kept for each body and plane ([`OUTLINES`]).
fn exact_silhouette(body: &crate::ModelBody, plane: &Plane) -> Option<Vec<LinkGeom>> {
    // A mesh body has no exact outline, whatever its record.
    let plane_text = format!("{plane:?}|{}", body.body.is_mesh());
    let size = body.body.size().to_bits();
    let mut record: Option<Option<String>> = None;
    let mut written = || {
        record
            .get_or_insert_with(|| body.body.try_record().ok().and_then(|r| serde_json::to_string(r).ok()).filter(|r| r.len() <= OUTLINE_RECORD_MAX))
            .clone()
    };
    if let Ok(kept) = OUTLINES.lock() {
        let mut hit = kept.iter().filter(|k| k.plane == plane_text && k.size == size).find(|k| k.body.same_shape(&body.body));
        if hit.is_none() && kept.iter().any(|k| k.plane == plane_text && k.size == size) {
            let now = written();
            hit = kept.iter().find(|k| k.plane == plane_text && k.size == size && now.as_ref() == Some(&k.record));
        }
        if let Some(k) = hit {
            return k.outline.clone();
        }
    }
    let outline = exact_silhouette_traced(body, plane);
    if let Some(written) = written()
        && let Ok(mut kept) = OUTLINES.lock()
    {
        kept.insert(0, TracedOutline { body: body.body.clone(), record: written, size, plane: plane_text, outline: outline.clone() });
        kept.truncate(OUTLINES_KEPT);
    }
    outline
}

/// Whether face `f` of `body` is a straight extrusion along `n`: a B-spline or NURBS surface of
/// degree 1 one way with two rows of controls, each control of the second row its partner of the
/// first moved by one vector parallel to `n` (with the same weight). Seen along `n`, such a face
/// is edge-on everywhere and shows only its edges.
fn extruded_along(body: &solidcraft_kernel::Body, f: usize, n: Vec3) -> bool {
    use solidcraft_kernel::api::record::brep::Surface;
    let Some(face) = body.face_exact(f) else { return false };
    // Each control as a point and its weight, by rows along u.
    let (u_knots, v_knots, rows): (&[f64], &[f64], Vec<Vec<(Vec3, f64)>>) = match &face.surface {
        Surface::Spline { u_knots, v_knots, points } => {
            (u_knots, v_knots, points.iter().map(|row| row.iter().map(|p| (Vec3::new(p[0], p[1], p[2]), 1.0)).collect()).collect())
        }
        Surface::RationalSpline { u_knots, v_knots, homogeneous } => (
            u_knots,
            v_knots,
            homogeneous
                .iter()
                .map(|row| {
                    row.iter()
                        .map(|h| if h[3] > 0.0 { (Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]), h[3]) } else { (Vec3::ZERO, 0.0) })
                        .collect()
                })
                .collect(),
        ),
        _ => return false,
    };
    if rows.iter().flatten().any(|(p, w)| !(*w > 0.0 && p.is_finite())) {
        return false;
    }
    // The pairs a straight extrusion moves by one vector: the two rows along u (degree 1 in u:
    // four knots), or the two controls of each row (degree 1 in v).
    let pairs: Vec<((Vec3, f64), (Vec3, f64))> = match rows.as_slice() {
        [first, second] if u_knots.len() == 4 && first.len() == second.len() => first.iter().copied().zip(second.iter().copied()).collect(),
        _ if v_knots.len() == 4 && rows.iter().all(|row| row.len() == 2) => {
            rows.iter().filter_map(|row| Some((*row.first()?, *row.get(1)?))).collect()
        }
        _ => return false,
    };
    let Some(&((p0, _), (q0, _))) = pairs.first() else { return false };
    let step = q0 - p0;
    let scale = pairs.iter().fold(step.len(), |s, ((p, _), (q, _))| s.max(p.len()).max(q.len())).max(1.0);
    let tol = 1e-9 * scale;
    let Some(dir) = step.normalized() else { return false };
    dir.cross(n).len() <= 1e-9 && pairs.iter().all(|((p, wp), (q, wq))| ((*q - *p) - step).len() <= tol && (wp - wq).abs() <= 1e-12 * wp.max(*wq))
}

#[cfg(not(target_arch = "wasm32"))]
const OUTLINE_HLR_THREADS: usize = 0;
#[cfg(target_arch = "wasm32")]
const OUTLINE_HLR_THREADS: usize = 1;

/// The outline of a solid seen along the sketch normal, from its exact faces and edges: the
/// stretches of its edges between a face that faces the sketch and one that does not (and of an
/// open sheet's border where its face faces the sketch; the kernel's
/// [`Query::outline_stretches`](solidcraft_kernel::query::Query::outline_stretches)), each projected exactly as an edge link
/// projects it ([`exact_edges`], or the kernel's projection of the stretch), and the silhouettes of
/// its curved faces as the drawing's hidden lines trace them ([`hlr::silhouettes`]). A face faces
/// the sketch where its normal out of the material leans toward it; edge-on is away, as in
/// [`silhouette`]. A circle seen at a slant is an ellipse: its stretches come out as exact
/// elliptical arcs, not lines and circular arcs fitted to the mesh (which bulged the wrong way and
/// ran to hundreds of curves on a sketch at 45 degrees).
///
/// `None` for a mesh body, a body hidden lines leave out (a freeform face that is not a straight
/// extrusion along the normal, [`extruded_along`]; a trim they cannot read), an edge or face
/// the kernel cannot read exactly here, or a body whose kernel gives no record to prepare the
/// hidden lines from: the mesh's outline is traced then ([`silhouette`]).
///
/// [`hlr::silhouettes`]: solidcraft_kernel::hlr::silhouettes
fn exact_silhouette_traced(body: &crate::ModelBody, plane: &Plane) -> Option<Vec<LinkGeom>> {
    use solidcraft_kernel::hlr;
    if body.body.is_mesh() {
        return None;
    }
    let q = solidcraft_kernel::query::Query::of(&body.body);
    let n = plane.normal();
    let size = body.body.size().max(1e-9);
    // The silhouettes of the curved faces, traced where they lie inside them.
    // Prepared once per body: every sketch that projects it, on any plane, shares it.
    // The kernel prepares it from the body's record, and not at all where there is none.
    let def = body.body.outline_prepared()?;
    let opts = hlr::Options { trim_samples: solidcraft_kernel::OUTLINE_TRIM_SAMPLES, threads: OUTLINE_HLR_THREADS, ..hlr::Options::default() };
    // A free-form face hidden lines leave out is no matter when it is a straight extrusion along
    // the sketch normal (the walls of an extruded letter or spline profile): seen edge-on all
    // over, its outline is its edges, which the stretches below hold. Falling back to the
    // mesh for it fitted arcs that missed each other by thousandths of a millimetre, so a
    // letter's outline made no profile and could not be offset (#14987).
    // Any other free-form face has its silhouette contoured by the kernel, and where that is an
    // exact spline (a revolved spline's turned profile) it is read exactly. The mesh's outline
    // was lines between its vertices: a revolved spline's outline came out as hundreds of short
    // lines (#27331).
    let freeform_matters = def.report.freeform_faces.iter().any(|f| !extruded_along(&body.body, *f, n));
    if !def.report.unsupported_trims.is_empty() {
        return None;
    }
    let opts = hlr::Options { freeform: freeform_matters, ..opts };
    let view = hlr::View { x: plane.x, y: plane.y, d: n };
    let placed = hlr::Placement { body: 0, rotation: [Vec3::X, Vec3::Y, Vec3::Z], translation: Vec3::ZERO - plane.origin };
    // Asked before the edges' stretches are traced: a free-form face's silhouette the kernel could
    // only trace leaves the outline to the mesh whatever the stretches find, and tracing them
    // first took seconds to be thrown away (#27809).
    let found = hlr::silhouettes(def, &placed, &view, &opts).ok()?;
    let traced = |s: &hlr::Silhouette| s.exact.is_none() && !matches!(s.accuracy, solidcraft_geom::section::CurveAccuracy::Analytic);
    if freeform_matters && found.iter().any(|s| traced(s) && def.report.freeform_faces.contains(&s.face)) {
        return None;
    }
    let mut edges = Vec::new();
    #[cfg(test)]
    cache_test_hooks::note_stretches();
    let stretches = q.outline_stretches(n, size).ok()?;
    // One budget for the big spline nets of the whole edges and of the partial stretches together,
    // however many of them share one curve; a stretch past it is not read exactly (the mesh's
    // outline is traced then).
    let mut nets = solidcraft_kernel::projection::NET_WORK;
    // The whole edges, read in one call in the stretches' order (an edge's result does not depend
    // on the others but for the budget, spent in that order).
    let whole: Vec<usize> = stretches.iter().filter(|s| s.whole).map(|s| s.edge).collect();
    let mut whole_read = exact_edges_within(body, plane, &whole, &mut nets).ok()?.into_iter();
    // The stretches of the edges on the outline, each projected as an edge link projects it.
    for stretch in stretches {
        let e = stretch.edge;
        let geom = if stretch.whole {
            let mut g = whole_read.next()??;
            at_vertices(body, plane, e, &mut g);
            g
        } else {
            // The stretch is an interval on the parameter of whoever answered `q`, so the curve is too.
            let curve = q.edge_parameters(e)?;
            let pieces = solidcraft_kernel::projection::project_curve_within(
                &curve,
                stretch.range,
                true,
                stretch.ends,
                plane,
                body.body.planar_edges_tolerance(),
                &mut 262_144,
                &mut nets,
            )?;
            // The merge of a big net's stretch is paid from the budget its read was; a small
            // net's is not charged.
            let classified = if solidcraft_kernel::projection::is_big_net(&curve) {
                solidcraft_kernel::projection::classify_pieces_within(
                    plane,
                    &pieces,
                    solidcraft_sketch::MAX_SPLINE_POINTS,
                    solidcraft_sketch::MAX_COORD,
                    &mut nets,
                )
            } else {
                solidcraft_kernel::projection::classify_pieces(plane, &pieces, solidcraft_sketch::MAX_SPLINE_POINTS, solidcraft_sketch::MAX_COORD)
            }
            .ok()?;
            projection_links(classified).ok()?
        };
        // Tidied by the kernel: an edge seen end on is a point of the outline, not a curve of it.
        edges.extend(solidcraft_kernel::projection::tidy_stretch(geom.into_iter().map(outline_piece).collect()));
    }
    let mut sils = Vec::new();
    let mut exact = Vec::new();
    for s in found {
        if let Some(e) = s.exact {
            exact.push(e);
            continue;
        }
        if matches!(s.accuracy, solidcraft_geom::section::CurveAccuracy::Analytic) {
            sils.extend(silhouette_pieces(&s, size, plane, body.body.planar_edges_tolerance())?);
            continue;
        }
        // A free-form face's silhouette the kernel could only trace: the outline comes from the
        // mesh, as for any free-form face before.
        if freeform_matters && def.report.freeform_faces.contains(&s.face) {
            return None;
        }
        let pts: Vec<Vec2> = s.points.iter().map(|p| Vec2::new(p[0], p[1])).collect();
        // A traced silhouette along an edge already in the outline (a round's end, where the
        // view grazes the round) is that edge.
        if pts.iter().all(|p| edges.iter().any(|g| solidcraft_kernel::projection::near(g, *p, size * 1e-6))) {
            continue;
        }
        sils.extend(fitted_run(&pts, size).into_iter().map(outline_piece));
    }
    // Exact spline silhouettes (a revolved spline's profile turned onto its outline), one per face
    // of its surface, read exactly in the plane and one curve again where they run on into each
    // other. Should one of them not be read exactly, the outline comes from the mesh.
    if !exact.is_empty() {
        sils.extend(exact_spline_outline(&exact.iter().collect::<Vec<_>>(), size, plane, body.body.planar_edges_tolerance())?);
    }
    // A silhouette ends where it meets an edge, on the face's trim: within its chords of the
    // edge's own end there. Edges come first, so their exact ends are the ones kept.
    let mut out = edges;
    out.extend(sils);
    let out = solidcraft_kernel::projection::meet_at_shared_ends(out, 8.0 * def.report.max_trim_chord + size * 1e-7);
    Some(solidcraft_kernel::projection::drop_coincident(out, (size * 1e-9).max(1e-7)).into_iter().map(link_of_piece).collect())
}

/// The pieces of silhouette `s` of a body of size `size`, as outline pieces: an exact spline as
/// its exact image in `plane` ([`exact_spline_silhouette`], read to `tol`); an analytic one as its
/// lines and conic arcs, tidied by the kernel. `None` for a traced one, or when an analytic piece
/// is not a sketch curve.
fn silhouette_pieces(
    s: &solidcraft_kernel::hlr::Silhouette,
    size: f64,
    plane: &Plane,
    tol: f64,
) -> Option<Vec<solidcraft_kernel::projection::OutlinePiece>> {
    if let Some(exact) = exact_spline_silhouette(s, size, plane, tol) {
        return Some(exact);
    }
    if matches!(s.accuracy, solidcraft_geom::section::CurveAccuracy::Analytic) {
        let pieces: Vec<LinkGeom> = s.geometry.iter().map(LinkGeom::from_seg).collect::<Option<_>>()?;
        return Some(solidcraft_kernel::projection::tidy_silhouette(pieces.into_iter().map(outline_piece).collect()));
    }
    None
}

/// A silhouette that is an exact spline in space ([`solidcraft_kernel::hlr::Silhouette::exact`]):
/// the curve, the part of its parameter it runs over, and its two end points.
type ExactSilhouette = (solidcraft_kernel::api::record::brep::Curve, [f64; 2], [Vec3; 2]);

/// A silhouette that is an exact spline in space (a revolved spline's profile turned onto its
/// outline) read exactly in `plane` to `tol`, as an edge is ([`exact_spline_outline`]). `None` for
/// any other silhouette, or one the reading does not certify.
fn exact_spline_silhouette(
    s: &solidcraft_kernel::hlr::Silhouette,
    size: f64,
    plane: &Plane,
    tol: f64,
) -> Option<Vec<solidcraft_kernel::projection::OutlinePiece>> {
    exact_spline_outline(&[s.exact.as_ref()?], size, plane, tol)
}

/// Exact spline silhouettes `exact` of a body of size `size` read exactly in `plane` to `tol`, as
/// edges are: the same control points under the projection. The kernel places each curve with
/// the plane's origin at its own, so it is read in the plane moved there. Their cubic Bézier
/// pieces that run on into each other are then one spline ([`joined_cubic_runs`]): a profile
/// split into faces, and a sketch spline kept as Bézier pieces, come out with as few control
/// points as their smoothness allows, not three per span. A spline is split at knots where it
/// holds more than a sketch spline does. `None` when one of them is not read exactly.
fn exact_spline_outline(exact: &[&ExactSilhouette], size: f64, plane: &Plane, tol: f64) -> Option<Vec<solidcraft_kernel::projection::OutlinePiece>> {
    use solidcraft_kernel::projection;
    let at_origin = Plane { origin: Vec3::ZERO, ..*plane };
    let mut pieces = Vec::new();
    for (curve, range, ends) in exact {
        pieces.extend(projection::project_curve(curve, *range, true, *ends, &at_origin, tol, &mut 262_144)?);
    }
    let mut out = Vec::new();
    for piece in joined_cubic_runs(pieces, (size * 1e-9).max(1e-9)) {
        let classified =
            projection::classify_pieces(&at_origin, &[piece], solidcraft_sketch::MAX_SPLINE_POINTS, solidcraft_sketch::MAX_COORD).ok()?;
        let geom = projection_links(classified).ok()?;
        out.extend(projection::tidy_stretch(geom.into_iter().map(outline_piece).collect()));
    }
    Some(out)
}

/// `pieces` read in a plane, with the runs of cubic Bézier pieces that run on into each other one
/// spline: the pieces handed to the kernel loose, which sorts them into the chains that run on
/// smoothly (ends within `tol`, never round a corner) and joins each
/// ([`solidcraft_kernel::curves::join_bezier_chains`]: the spans given the widths that keep the
/// speed across each joint, then the knots the curve does not need taken out, the certified
/// moves within `tol`). A spline whose every interior knot is held three times is its Bézier
/// pieces. Other pieces stay as they are; a chain of one piece, or one the kernel does not join,
/// stays its Bézier pieces.
fn joined_cubic_runs(pieces: Vec<solidcraft_kernel::projection::PlanarPiece>, tol: f64) -> Vec<solidcraft_kernel::projection::PlanarPiece> {
    use solidcraft_kernel::projection::{PlanarPiece, PlanarSpline};
    // A piece as its cubic Bézier pieces, when it is one or a chain of them.
    let beziers = |p: &PlanarPiece| -> Option<Vec<[Vec2; 4]>> {
        match p {
            PlanarPiece::Seg(Seg2::Cubic { p0, p1, p2, p3 }) => Some(vec![[*p0, *p1, *p2, *p3]]),
            PlanarPiece::Spline(sp) => {
                let n = sp.points.len();
                let unweighted = sp.weights.iter().all(|w| *w == 1.0);
                // Clamped, with each interior knot (knots[4..n]) held three times.
                let held_three = |k: &[f64]| k.windows(2).all(|w| w[0] == w[1]);
                let chain = sp.degree == 3
                    && unweighted
                    && n >= 4
                    && (n - 1) % 3 == 0
                    && sp.knots.len() == n + 4
                    && held_three(&sp.knots[..4])
                    && held_three(&sp.knots[n..])
                    && sp.knots[4..n].chunks(3).all(|k| k.len() == 3 && held_three(k));
                chain
                    .then(|| (0..(n - 1) / 3).map(|i| [sp.points[3 * i], sp.points[3 * i + 1], sp.points[3 * i + 2], sp.points[3 * i + 3]]).collect())
            }
            _ => None,
        }
    };
    let mut out = Vec::new();
    let mut loose: Vec<[Vec2; 4]> = Vec::new();
    for p in pieces {
        match beziers(&p) {
            Some(run) => loose.extend(run),
            None => out.push(p),
        }
    }
    let given: Vec<Vec<[f64; 2]>> = loose.iter().map(|b| b.iter().map(|p| [p.x, p.y]).collect()).collect();
    for chain in solidcraft_kernel::curves::join_bezier_chains(&given, tol) {
        match chain.curve {
            Ok(solidcraft_kernel::api::record::brep::Curve::Spline { knots, points }) if chain.pieces.len() > 1 => {
                out.push(PlanarPiece::Spline(PlanarSpline {
                    degree: 3,
                    knots,
                    points: points.iter().map(|p| Vec2::new(p[0], p[1])).collect(),
                    weights: Vec::new(),
                }));
            }
            _ => out.extend(
                chain
                    .pieces
                    .iter()
                    .filter_map(|(i, _)| loose.get(*i))
                    .map(|b| PlanarPiece::Seg(Seg2::Cubic { p0: b[0], p1: b[1], p2: b[2], p3: b[3] })),
            ),
        }
    }
    out
}

/// Curves through the points `pts` of a traced silhouette of a body of size `size`: one spline
/// where one fits them, lines and arcs otherwise.
fn fitted_run(pts: &[Vec2], size: f64) -> Vec<LinkGeom> {
    let tol = size * 1e-5;
    let mut fitted = Vec::new();
    match as_spline(pts, tol) {
        Some(sp) => fitted.push(sp),
        None => fit_chain(pts, Some(tol), &mut fitted),
    }
    fitted
}

/// The ends of `g` (none for a closed curve or a point).
fn piece_ends(g: &LinkGeom) -> Option<[Vec2; 2]> {
    match g {
        LinkGeom::Line(a, b) | LinkGeom::Arc { a, b, .. } | LinkGeom::Conic { a, b, .. } => Some([*a, *b]),
        LinkGeom::Spline { pts, periodic: false, .. } => Some([*pts.first()?, *pts.last()?]),
        _ => None,
    }
}

/// Indexes of the straight pieces of `geom` whose ends lie strictly inside two different other
/// pieces, in order. `None` when nothing is removed.
///
/// A partial cylinder seen edge-on projects each rim as the line between its true extremes, so
/// one real end of the wall sits across the inside of that outline. The sketch then refuses the
/// boundary and stops following the face (#32007). That line is removed. Which line that is, and
/// the distances that decide it, are the kernel's ([`solidcraft_kernel::projection::interior_line_indexes`]).
fn interior_line_drops(geom: &[LinkGeom], tol: f64) -> Option<Vec<usize>> {
    let pieces: Vec<_> = geom.iter().cloned().map(outline_piece).collect();
    solidcraft_kernel::projection::interior_line_indexes(&pieces, tol)
}

/// `geom` without the pieces [`interior_line_drops`] names, and those indexes when any were removed.
fn without_interior_lines(geom: Vec<LinkGeom>, tol: f64) -> (Vec<LinkGeom>, Option<Vec<usize>>) {
    let Some(dropped) = interior_line_drops(&geom, tol) else {
        return (geom, None);
    };
    let kept = geom.into_iter().enumerate().filter(|(index, _)| dropped.binary_search(index).is_err()).map(|(_, g)| g).collect();
    (kept, Some(dropped))
}

/// `names`, one per piece of a list `before` long, after the sorted `dropped` indexes are removed.
/// Empty when `names` is not one per piece: a name then cannot be put on the piece it came from.
fn names_after_drops(names: Vec<String>, before: usize, dropped: Option<&[usize]>) -> Vec<String> {
    if names.len() != before {
        return Vec::new();
    }
    let Some(dropped) = dropped else {
        return names;
    };
    names.into_iter().enumerate().filter(|(index, _)| dropped.binary_search(index).is_err()).map(|(_, name)| name).collect()
}

/// `geom`, the projected edges of curved face `face` of `body`, closed with the face's exact
/// silhouettes where its edges leave the outline open: a cylinder's side seen across its axis
/// projects its rims as two lines, and the silhouettes are the sides between them (#21295). Only
/// a silhouette both of whose ends close open ends of `geom` is taken: the kernel traces one
/// silhouette for all the faces on a surface, and one that lies on a neighbouring face meets
/// this face's edges nowhere. `geom` as it is when it has no open end, the face is planar or
/// meshed, or the kernel cannot trace its silhouette exactly. A line across the inside of the
/// outline is dropped on every path ([`without_interior_lines`]). `names` is one per piece of
/// `geom`, the edge each piece was projected from. A dropped line loses its name. A silhouette
/// is a new piece, and the pieces are then joined and drawn once, which can reorder them, so
/// that path keeps no names: a name indexed by the pieces that went in would land on another.
fn closed_by_silhouettes(
    body: &crate::ModelBody,
    plane: &Plane,
    face: usize,
    geom: Vec<LinkGeom>,
    names: Vec<String>,
) -> (Vec<LinkGeom>, Vec<String>) {
    use solidcraft_kernel::hlr;
    let size = body.body.size().max(1e-9);
    let tol = size * 1e-6;
    let outline = |geom: Vec<LinkGeom>, names: Vec<String>| {
        let before = geom.len();
        let (geom, dropped) = without_interior_lines(geom, tol);
        (geom, names_after_drops(names, before, dropped.as_deref()))
    };
    let ends: Vec<Vec2> = geom.iter().filter_map(piece_ends).flatten().collect();
    let open: Vec<Vec2> = ends.iter().copied().filter(|p| ends.iter().filter(|q| q.dist(*p) <= tol).count() == 1).collect();
    // A face bounded by seams alone (a sphere, a whole revolved spline) projects no edge: its
    // outline is its silhouettes, every one of them (#27331).
    let whole = geom.is_empty();
    if (open.is_empty() && !whole) || body.body.is_mesh() || body.body.planar_face(face).is_some() {
        return outline(geom, names);
    }
    let Some(def) = body.body.outline_prepared_for(face) else { return outline(geom, names) };
    // A free-form face's silhouette is contoured, its ends within the trim's chords of the edges.
    let freeform = def.report.freeform_faces.contains(&face);
    let opts =
        hlr::Options { trim_samples: solidcraft_kernel::OUTLINE_TRIM_SAMPLES, threads: OUTLINE_HLR_THREADS, freeform, ..hlr::Options::default() };
    let reach = if freeform { tol.max(8.0 * def.report.max_trim_chord + size * 1e-7) } else { tol };
    let view = hlr::View { x: plane.x, y: plane.y, d: plane.normal() };
    let placed = hlr::Placement { body: 0, rotation: [Vec3::X, Vec3::Y, Vec3::Z], translation: Vec3::ZERO - plane.origin };
    let Ok(silhouettes) = hlr::face_silhouettes(&def, face, &placed, &view, &opts) else { return outline(geom, names) };
    #[cfg(test)]
    cache_test_hooks::note_wall_silhouettes(silhouettes.len());
    let closes = |p: Vec2| open.iter().any(|q| q.dist(p) <= reach);
    let mut sides = Vec::new();
    for s in silhouettes {
        if s.face != face {
            continue;
        }
        let Some(pieces) = silhouette_pieces(&s, size, plane, body.body.planar_edges_tolerance()) else { continue };
        let pieces: Vec<LinkGeom> = pieces.into_iter().map(link_of_piece).collect();
        if whole {
            sides.extend(pieces);
            continue;
        }
        let (Some(first), Some(last)) = (pieces.first().and_then(piece_ends), pieces.last().and_then(piece_ends)) else { continue };
        if closes(first[0]) && closes(last[1]) {
            sides.extend(pieces);
        }
    }
    if sides.is_empty() {
        return outline(geom, names);
    }
    let mut out: Vec<_> = geom.into_iter().map(outline_piece).collect();
    out.extend(sides.into_iter().map(outline_piece));
    let out = solidcraft_kernel::projection::meet_at_shared_ends(out, reach);
    let (geom, _) = without_interior_lines(
        solidcraft_kernel::projection::drop_coincident(out, (size * 1e-9).max(1e-7)).into_iter().map(link_of_piece).collect(),
        tol,
    );
    (geom, Vec::new())
}

/// The outline of a body seen along the sketch normal: mesh edges between triangles facing the
/// sketch and triangles facing away (or edge-on), projected and fitted. A face of `body` that
/// faces one way all over ([`face_facing`]) does so in every triangle, though they lean a hair
/// either way: a round wall seen edge-on joins its two rims at different angles, and thin
/// slivers of a narrow chamfer can point the other way. Any other triangle faces as the surface
/// does at its corners ([`surface_facing`]).
fn silhouette(plane: &Plane, m: &Mesh, body: Option<&solidcraft_kernel::Body>) -> Vec<LinkGeom> {
    let n = plane.normal();
    let size = m.bounds().diagonal().max(1e-9);
    // Vertices welded within this: the copies of a vertex on the seam between two faces can lie
    // a few 1e-7 apart, and an edge used by one triangle only is outline.
    let weld = size * 1e-6;
    let cell = |p: Vec3| ((p.x / weld).floor() as i64, (p.y / weld).floor() as i64, (p.z / weld).floor() as i64);
    let mut grid: BTreeMap<(i64, i64, i64), Vec<usize>> = BTreeMap::new();
    let mut verts: Vec<Vec3> = Vec::new();
    let mut vertex = |p: Vec3| -> usize {
        let (x, y, z) = cell(p);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    let found = grid
                        .get(&(x + dx, y + dy, z + dz))
                        .and_then(|ids| ids.iter().copied().find(|i| verts.get(*i).is_some_and(|v| v.dist(p) <= weld)));
                    if let Some(i) = found {
                        return i;
                    }
                }
            }
        }
        verts.push(p);
        grid.entry((x, y, z)).or_default().push(verts.len() - 1);
        verts.len() - 1
    };
    let tris: Vec<([Vec3; 3], Vec3, Option<u32>, &[u32; 3])> = m
        .triangles
        .iter()
        .enumerate()
        .filter_map(|(ti, t)| {
            let [a, b, c] = m.tri(t)?;
            Some(([a, b, c], (b - a).cross(c - a), m.tri_face.get(ti).copied(), t))
        })
        .collect();
    // Each face's area-weighted facing, and whether any triangle of it is in doubt: near
    // edge-on, or facing against the rest of its face. Only those faces ask what they are.
    let mut faces: BTreeMap<u32, (f64, bool)> = BTreeMap::new();
    for (_, w, f, _) in &tris {
        if let Some(f) = f {
            faces.entry(*f).or_default().0 += w.dot(n);
        }
    }
    for (_, w, f, _) in &tris {
        let (Some(f), Some(un)) = (f, w.normalized()) else { continue };
        if let Some(face) = faces.get_mut(f) {
            face.1 |= un.dot(n).abs() < 0.5 || (un.dot(n) > 0.0) != (face.0 > 0.0);
        }
    }
    let facing: BTreeMap<u32, Facing> = match body {
        Some(body) => faces.iter().filter(|(_, (_, doubt))| *doubt).filter_map(|(f, (sum, _))| Some((*f, face_facing(body, *f, n, *sum)?))).collect(),
        None => BTreeMap::new(),
    };
    // Undirected mesh edge → facing flags of the triangles using it.
    let ids: Vec<[usize; 3]> = tris.iter().map(|([a, b, c], _, _, _)| [vertex(*a), vertex(*b), vertex(*c)]).collect();
    let mut edges: BTreeMap<(usize, usize), (Vec3, Vec3, Vec<(bool, Option<u32>)>)> = BTreeMap::new();
    for ((_, w, f, t), [ia, ib, ic]) in tris.iter().zip(ids) {
        let Some(un) = w.normalized() else { continue };
        let front = match f.and_then(|f| facing.get(&f)) {
            Some(Facing::Front) => true,
            Some(Facing::Away) => false,
            None => surface_facing(m, t, un).dot(n) > 1e-6,
        };
        for (p, r) in [(ia, ib), (ib, ic), (ic, ia)] {
            if p == r {
                continue;
            }
            let (Some(vp), Some(vr)) = (verts.get(p).copied(), verts.get(r).copied()) else { continue };
            edges.entry((p.min(r), p.max(r))).or_insert((vp, vr, Vec::new())).2.push((front, *f));
        }
    }
    let mut segs: Vec<(Vec2, Vec2)> = edges
        .values()
        .filter(|(_, _, f)| {
            let fronts = f.iter().filter(|x| x.0).count();
            fronts > 0 && fronts < f.len()
        })
        .map(|(a, b, _)| (plane.to_local(*a), plane.to_local(*b)))
        .collect();
    let singles: Vec<(Vec3, Vec3, bool, Option<u32>)> = edges
        .values()
        .filter_map(|(a, b, f)| match f.as_slice() {
            [(front, face)] => Some((*a, *b, *front, *face)),
            _ => None,
        })
        .collect();
    segs.extend(open_edges(&singles, size).into_iter().map(|(a, b)| (plane.to_local(a), plane.to_local(b))));
    fit_segments(&segs, size, true)
}

/// Of the mesh edges used by one triangle each (`a`, `b`, whether the triangle faces the sketch,
/// its face), those facing the sketch that are outline: an open sheet's border. Where two faces
/// meet, one face's triangles can split the seam at a vertex the other's run straight past, and
/// both sides are then used once; a seam whose other side faces the sketch too is no outline.
fn open_edges(singles: &[(Vec3, Vec3, bool, Option<u32>)], size: f64) -> Vec<(Vec3, Vec3)> {
    // The two sides of a seam stray from each other by at most a chord's sag.
    let seam = size * 2e-3;
    let cell = seam * 8.0;
    let at = |p: Vec3| ((p.x / cell).floor() as i64, (p.y / cell).floor() as i64, (p.z / cell).floor() as i64);
    let mut grid: BTreeMap<(i64, i64, i64), Vec<usize>> = BTreeMap::new();
    let mut long: Vec<usize> = Vec::new();
    for (i, (a, b, front, _)) in singles.iter().enumerate() {
        if !front {
            continue;
        }
        let (lo, hi) = (at(a.min(*b) - Vec3::new(seam, seam, seam)), at(a.max(*b) + Vec3::new(seam, seam, seam)));
        let cells = (hi.0 - lo.0 + 1).saturating_mul(hi.1 - lo.1 + 1).saturating_mul(hi.2 - lo.2 + 1);
        if cells > 512 {
            long.push(i);
            continue;
        }
        for x in lo.0..=hi.0 {
            for y in lo.1..=hi.1 {
                for z in lo.2..=hi.2 {
                    grid.entry((x, y, z)).or_default().push(i);
                }
            }
        }
    }
    singles
        .iter()
        .enumerate()
        .filter(|(i, (a, b, front, face))| {
            let m = (*a + *b) * 0.5;
            *front
                && !grid
                    .get(&at(m))
                    .into_iter()
                    .flatten()
                    .chain(&long)
                    .any(|j| singles.get(*j).is_some_and(|(p, q, _, other)| j != i && other != face && m.dist_to_segment(*p, *q) <= seam))
        })
        .map(|(_, (a, b, _, _))| (*a, *b))
        .collect()
}

/// Which way a whole face of a body faces, seen along a sketch normal.
#[derive(Clone, Copy)]
enum Facing {
    Front,
    /// Away from the sketch or edge-on.
    Away,
}

/// Which way face `face` of `body` faces seen along `n`, when it faces one way all over: a
/// plane (edge-on when it contains `n`), a cylinder about `n` (edge-on), a cone about `n`.
/// `sum` is the face's triangles' normals weighted by their areas, dotted with `n`: the side a
/// plane or such a cone faces. `None` for any other face: each triangle says.
fn face_facing(body: &solidcraft_kernel::Body, face: u32, n: Vec3, sum: f64) -> Option<Facing> {
    use solidcraft_kernel::FaceSurface;
    let side = if sum > 0.0 { Facing::Front } else { Facing::Away };
    match solidcraft_kernel::face_surface(body, face as usize)? {
        FaceSurface::Plane { normal, .. } if normal.vec().dot(n).abs() < 1e-9 => Some(Facing::Away),
        FaceSurface::Plane { .. } => Some(side),
        FaceSurface::Cylinder { axis, .. } if axis.vec().dot(n).abs() > 1.0 - 1e-12 => Some(Facing::Away),
        FaceSurface::Cone { axis, .. } if axis.vec().dot(n).abs() > 1.0 - 1e-12 => Some(side),
        _ => None,
    }
}

/// Convert exact axial section pieces from the kernel into sketch-plane [`LinkGeom`] curves.
fn axial_pieces_to_link_geom(pieces: Vec<solidcraft_kernel::AxialPiece>, plane: &Plane) -> Vec<LinkGeom> {
    use solidcraft_kernel::AxialPiece;
    let local = |[x, y, z]: [f64; 3]| plane.to_local(Vec3::new(x, y, z));
    pieces
        .into_iter()
        .map(|piece| match piece {
            AxialPiece::Line { start, end } => LinkGeom::Line(local(start), local(end)),
            AxialPiece::Arc { centre, start, end } => LinkGeom::Arc { c: local(centre), a: local(start), b: local(end) },
            AxialPiece::Circle { centre, radius } => LinkGeom::Circle(local(centre), radius),
        })
        .collect()
}

/// The section of face `face` of `body` by the sketch plane, exactly, when the face's surface is
/// one of revolution (a cylinder, cone, sphere or torus) and the plane holds its axis: lines
/// and circles from the kernel, trimmed at the face's edges ([`solidcraft_kernel::axial_face_section`],
/// #17496, #17498, #17499, #17500). `None` for any other face or plane, which [`section`] cuts.
fn axial_section(body: &crate::ModelBody, plane: &Plane, face: u32) -> Result<Option<Vec<LinkGeom>>> {
    let Some(pieces) = solidcraft_kernel::axial_face_section(&body.body, face as usize, plane).map_err(|e| DocError::Invalid(e.to_string()))? else {
        return Ok(None);
    };
    Ok(Some(axial_pieces_to_link_geom(pieces, plane)))
}

/// The section of face `face` of `body` by the sketch plane, exactly, when the face's surface is
/// a plane square to the cutting plane or one of revolution whose axis lies in the cutting plane
/// ([`solidcraft_kernel::revolved_face_section`]), in the model's space. `None` for any other
/// face or plane.
fn revolved_section(body: &crate::ModelBody, plane: &Plane, face: u32) -> Result<Option<Vec<solidcraft_kernel::AxialPiece>>> {
    solidcraft_kernel::revolved_face_section(&body.body, face as usize, plane).map_err(|e| DocError::Invalid(e.to_string()))
}

/// The section of face `face` of `body` by the sketch plane, from the face's exact surface and
/// trims ([`exact_face_sections`]). `None` when it has none: a mesh body, or a face whose exact
/// section the kernel cannot make or the sketch cannot hold, which [`section`] then cuts from the
/// display mesh as before.
pub(crate) fn exact_face_section(body: &crate::ModelBody, plane: &Plane, face: u32) -> Result<Option<Vec<LinkGeom>>> {
    Ok(exact_face_sections(body, plane, &[face])?.pop().flatten())
}

/// [`exact_face_section`] for each of `faces`, in order: [`axial_section`]'s lines and arcs when
/// the plane holds a face's axis, else the kernel's section curves with the arcs of one circle
/// joined. The body is sectioned once for all the faces that need the kernel's curves. A face
/// whose exact section fails is `None`, never an error, so a link main drew is not refused.
pub(crate) fn exact_face_sections(body: &crate::ModelBody, plane: &Plane, faces: &[u32]) -> Result<Vec<Option<Vec<LinkGeom>>>> {
    #[cfg(test)]
    if projection_cache_tests::FAIL_EXACT_SECTION.get() {
        return Ok(vec![None; faces.len()]);
    }
    if body.body.is_mesh() {
        return Ok(vec![None; faces.len()]);
    }
    let mut out = Vec::with_capacity(faces.len());
    for face in faces {
        out.push(axial_section(body, plane, *face).ok().flatten());
    }
    if out.iter().all(Option::is_some) {
        return Ok(out);
    }
    // A face the body does not have is left out, so it alone takes the display mesh's section
    // (with its warning) and the other faces stay exact.
    let count = body.body.face_count();
    let remaining: Vec<_> =
        faces.iter().zip(&out).filter(|(_, slot)| slot.is_none()).map(|(face, _)| *face as usize).filter(|face| *face < count).collect();
    let Ok(sections) = body.body.selected_plane_sections(plane, &remaining) else {
        return Ok(out);
    };
    let mut by_face = BTreeMap::<usize, Vec<_>>::new();
    for (face, curve, interval) in sections {
        by_face.entry(face).or_default().push((curve, interval));
    }
    for (slot, face) in out.iter_mut().zip(faces) {
        if slot.is_none() && (*face as usize) < count {
            let curves = by_face.get(&(*face as usize)).cloned().unwrap_or_default();
            *slot = section_curve_links(body, plane, curves).ok();
        }
    }
    Ok(out)
}

fn section_curve_links(
    body: &crate::ModelBody,
    plane: &Plane,
    curves: Vec<(solidcraft_kernel::api::record::brep::Curve, [f64; 2])>,
) -> Result<Vec<LinkGeom>> {
    let mut out = Vec::new();
    for (curve, interval) in curves {
        let eval = solidcraft_kernel::record_eval().curve(&curve).map_err(|e| DocError::Invalid(e.to_string()))?;
        let ends = [interval[0], interval[1]].map(|t| eval.point(t));
        let [Some(a), Some(b)] = ends else { return Err(DocError::Invalid("section curve does not evaluate".into())) };
        let projected = solidcraft_kernel::projection::projected_part(
            &curve,
            interval,
            [a, b],
            plane,
            body.body.planar_edges_tolerance(),
            solidcraft_sketch::MAX_SPLINE_POINTS,
            solidcraft_sketch::MAX_COORD,
        )
        .map_err(|e| DocError::Invalid(e.to_string()))?
        .ok_or_else(|| DocError::Invalid("section curve cannot be represented in the sketch".into()))?;
        out.extend(projection_links(projected)?);
    }
    // The kernel cuts a closed section where its curve closes and at the surface's seam.
    let joined = solidcraft_kernel::projection::round_conics(out.into_iter().map(outline_piece).collect());
    Ok(joined.into_iter().map(link_of_piece).collect())
}

/// Section of a whole body by `plane` (#29763), face by face from its exact geometry: the faces
/// [`revolved_section`] knows, with the ends they share welded, then every other face
/// ([`exact_face_section`]). Returns the number of exact faces cut from triangles as a fallback.
fn body_section(
    body: &crate::ModelBody,
    plane: &Plane,
    mesh: impl FnOnce() -> std::sync::Arc<Mesh>,
    scan_fit: bool,
) -> Result<(Vec<LinkGeom>, usize)> {
    if body.body.is_mesh() {
        return Ok((section(plane, &mesh(), None, shaded_flat(body), scan_fit), 0));
    }
    let mut section_mesh_faces = 0;
    let (mut revolved, mut others) = (Vec::new(), Vec::new());
    let mut remaining = Vec::new();
    for index in 0..body.body.face_count() {
        let face = u32::try_from(index).map_err(|_| DocError::Invalid("face index exceeds format bounds".into()))?;
        match revolved_section(body, plane, face).ok().flatten() {
            Some(pieces) => revolved.extend(pieces),
            None => match axial_section(body, plane, face).ok().flatten() {
                Some(pieces) => others.extend(pieces),
                None => remaining.push(index),
            },
        }
    }
    if !remaining.is_empty() {
        // A face whose exact section fails is cut from the display mesh, as before, rather than
        // refusing the whole section.
        let mut from_mesh = std::collections::BTreeSet::new();
        match body.body.selected_plane_sections(plane, &remaining) {
            Ok(sections) => {
                let mut by_face = BTreeMap::<_, Vec<_>>::new();
                for (face, curve, interval) in sections {
                    by_face.entry(face).or_default().push((curve, interval));
                }
                for index in remaining {
                    match section_curve_links(body, plane, by_face.remove(&index).unwrap_or_default()) {
                        Ok(links) => others.extend(links),
                        Err(_) => {
                            from_mesh.insert(u32::try_from(index).map_err(|_| DocError::Invalid("face index exceeds format bounds".into()))?);
                        }
                    }
                }
            }
            Err(_) => {
                for index in remaining {
                    from_mesh.insert(u32::try_from(index).map_err(|_| DocError::Invalid("face index exceeds format bounds".into()))?);
                }
            }
        }
        section_mesh_faces = from_mesh.len();
        if !from_mesh.is_empty() {
            others.extend(section_with_faces(plane, &mesh(), SectionFaces::Within(&from_mesh), shaded_flat(body), scan_fit));
        }
    }
    // The ends two faces' pieces share, found from each face's own edge, as one point.
    solidcraft_kernel::weld_section_ends(&body.body, &mut revolved);
    let pieces = axial_pieces_to_link_geom(revolved, plane).into_iter().chain(others).map(outline_piece).collect();
    Ok((solidcraft_kernel::projection::drop_coincident(pieces, body.body.tolerance()).into_iter().map(link_of_piece).collect(), section_mesh_faces))
}

/// Which B-rep faces of a display mesh [`section_with_faces`] emits section segments for.
#[derive(Clone, Copy)]
enum SectionFaces<'a> {
    All,
    Only(u32),
    Within(&'a std::collections::BTreeSet<u32>),
}

impl SectionFaces<'_> {
    fn includes(self, face: u32) -> bool {
        match self {
            Self::All => true,
            Self::Only(wanted) => face == wanted,
            Self::Within(faces) => faces.contains(&face),
        }
    }
}

/// Section of a mesh (or one of its faces) with the sketch plane.
/// Whether `b` is a mesh body without shading normals of its own (as an STL has none): its
/// display mesh is shaded flat, each triangle with its own normal.
fn shaded_flat(b: &crate::ModelBody) -> bool {
    b.body.triangle_corner_normals().is_some_and(<[_]>::is_empty)
}

/// How far two neighbouring facets of a mesh body shaded flat may turn and still be one smooth
/// surface to its sections: a coarsely tessellated round turns up to about 35 degrees from one
/// facet to the next, a chamfer 45.
const SMOOTH_TURN_DEGREES: f64 = 40.0;

/// How far an STL exported for CAD strays from its part, as a share of its size: SolidCraft's
/// own standard export's chord (`solidcraft_io::MeshQuality::Standard`).
const STL_CHORD: f64 = 2e-4;

/// `shaded_flat`: `m` is the display mesh of a mesh body without shading normals of its own
/// ([`shaded_flat`]), whose section takes the surface's normals from its facets. `scan_fit`: use
/// [`ChainFit::Scan`] for the loose fit of a flat-shaded mesh (kept off for older saved links).
pub(crate) fn section(plane: &Plane, m: &Mesh, face: Option<u32>, shaded_flat: bool, scan_fit: bool) -> Vec<LinkGeom> {
    let faces = match face {
        Some(f) => SectionFaces::Only(f),
        None => SectionFaces::All,
    };
    section_with_faces(plane, m, faces, shaded_flat, scan_fit)
}

fn section_with_faces(plane: &Plane, m: &Mesh, faces: SectionFaces<'_>, shaded_flat: bool, scan_fit: bool) -> Vec<LinkGeom> {
    let size = m.bounds().diagonal().max(1e-9);
    let (segs, exact, sag) = section_segments(plane, m, faces, shaded_flat);
    let segs: Vec<(Vec2, Vec2)> = segs.into_iter().map(|(a, b, _)| (a, b)).collect();
    let refine = |v: Vec<LinkGeom>| -> Vec<LinkGeom> { refine_rounds(v, &exact, size) };
    let loose = if shaded_flat && scan_fit { ChainFit::Scan } else { ChainFit::Standard };
    let lossy = refine(fit_segments_within(&segs, size, loose, size * 2e-3, shaded_flat));
    // Lines and arcs that follow the section closely (the corners of a rounded profile stay
    // where they are) are kept when they take no more curves than the loose fit. Closely: to a
    // hundred-thousandth of the size, where a display mesh's normals are its surface's. A mesh
    // body shaded flat only gives the surface its facets approximate, which the crossings taken
    // from them can miss by up to the facets' sag: as far as an STL exported for CAD strays from
    // its part, at most STL_CHORD of its size. Past that (a coarser or a noisy mesh, whose
    // normals make its sag look larger) the close fit would bend straight walls into wide arcs,
    // and the loose fit is the one to stand.
    let near = if shaded_flat { sag.min(size * STL_CHORD).max(size * 1e-5) } else { size * 1e-5 };
    let close = refine(fit_segments_within(&segs, size, ChainFit::Close, near, shaded_flat));
    let plain = |v: &[LinkGeom]| v.iter().all(|g| matches!(g, LinkGeom::Line(..) | LinkGeom::Arc { .. } | LinkGeom::Circle(..)));
    // A loose fit with fewer curves can still be wrong: short faces beside a small round (2 mm
    // walls each side of an R2 corner) fit within its tolerance as one larger arc. The exact
    // crossings (on planes and rulings) show it: one of them off every curve of the fit.
    // Any other curve counts as near, and past a work limit nothing is checked: the loose fit
    // stands, as before.
    let tight = size * 1e-4;
    let checkable = exact.len().saturating_mul(close.len()) <= 4_000_000;
    let strays = |v: &[LinkGeom]| exact.iter().any(|p| !v.iter().any(|g| plain_distance(g, *p).is_none_or(|d| d <= tight)));
    let (fitted, within) = if plain(&close) && (close.len() <= lossy.len() || (checkable && strays(&lossy) && !strays(&close))) {
        (close, near)
    } else {
        (lossy, size * 2e-3)
    };
    // A line ends on a point of the section, an arc on its circle nearest that point: they part
    // by up to the fit's tolerance. On a mesh body's facets (a scan's, noisy), by that much: so
    // there an arc's end joins only the curve end nearest it, when that is a line's, and not a
    // line of the outline beside it (a thin wall's other side). Two arcs that meet part by up to
    // twice that, and are stitched where they are each other's nearest.
    if shaded_flat {
        stitch_ends(join_rounds_nearest(fitted, within), 3.0 * within, |(_, p), (_, q)| p.lerp(q, 0.5))
    } else {
        join_rounds(fitted, size * 1e-5)
    }
}

/// A fit puts each arc's ends on its own circle, so two pieces that met at one point of the
/// section can end up to twice the fit's tolerance apart, and the outline does not close (a
/// sketch joins ends only 1e-4 mm apart). Ends that are each other's nearest, within `tol`, move:
/// each to the place `meet` gives for it, from its curve and place and the other's. A moved arc
/// takes the centre nearest its own that lies as far from both its ends (keeping the radius instead
/// moves the centre of a half circle far off).
fn stitch_ends(mut v: Vec<LinkGeom>, tol: f64, meet: impl Fn((&LinkGeom, Vec2), (&LinkGeom, Vec2)) -> Vec2) -> Vec<LinkGeom> {
    let ends: Vec<(usize, Vec2)> = v
        .iter()
        .enumerate()
        .flat_map(|(i, g)| match *g {
            LinkGeom::Line(a, b) | LinkGeom::Arc { a, b, .. } => vec![(i, a), (i, b)],
            _ => Vec::new(),
        })
        .collect();
    if !(tol > 0.0) {
        return v;
    }
    let cell = |p: Vec2| ((p.x / tol).floor() as i64, (p.y / tol).floor() as i64);
    let mut grid: BTreeMap<(i64, i64), Vec<usize>> = BTreeMap::new();
    for (k, (_, p)) in ends.iter().enumerate() {
        grid.entry(cell(*p)).or_default().push(k);
    }
    let nearest = |k: usize| -> Option<usize> {
        let &(i, p) = ends.get(k)?;
        let (cx, cy) = cell(p);
        let mut best: Option<(f64, usize)> = None;
        for dx in -1..=1 {
            for dy in -1..=1 {
                for &m in grid.get(&(cx + dx, cy + dy)).map(Vec::as_slice).unwrap_or_default() {
                    let Some(&(j, q)) = ends.get(m) else { continue };
                    let d = p.dist(q);
                    if j != i && d <= tol && best.is_none_or(|(e, _)| d < e) {
                        best = Some((d, m));
                    }
                }
            }
        }
        best.map(|(_, m)| m)
    };
    let mut moved: Vec<Vec2> = ends.iter().map(|(_, p)| *p).collect();
    for k in 0..ends.len() {
        let Some(m) = nearest(k).filter(|m| nearest(*m) == Some(k)) else { continue };
        if let (Some(&(i, p)), Some(&(j, q)), Some(slot)) = (ends.get(k), ends.get(m), moved.get_mut(k))
            && let (Some(own), Some(other)) = (v.get(i), v.get(j))
        {
            *slot = meet((own, p), (other, q));
        }
    }
    let mut at = moved.into_iter();
    for g in &mut v {
        match *g {
            LinkGeom::Line(..) => {
                if let (Some(a), Some(b)) = (at.next(), at.next()) {
                    *g = LinkGeom::Line(a, b);
                }
            }
            LinkGeom::Arc { c, a: a0, b: b0 } => {
                let (Some(a), Some(b)) = (at.next(), at.next()) else { continue };
                if a == a0 && b == b0 {
                    continue;
                }
                let mid = a.lerp(b, 0.5);
                let Some(across) = (b - a).normalized().map(|u| u.perp()) else { continue };
                *g = LinkGeom::Arc { c: mid + across * (c - mid).dot(across), a, b };
            }
            _ => {}
        }
    }
    v
}

/// [`join_rounds`], each arc end joining at most one line: the line whose end is the nearest
/// curve end to it (another arc's end nearer, it joins none), when that is within `tol`.
fn join_rounds_nearest(mut fitted: Vec<LinkGeom>, tol: f64) -> Vec<LinkGeom> {
    for i in 0..fitted.len() {
        let Some(&LinkGeom::Arc { c, mut a, mut b }) = fitted.get(i) else { continue };
        let r = c.dist(a);
        for end in [&mut a, &mut b] {
            let nearest = fitted
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != i)
                .filter_map(|(j, g)| match *g {
                    LinkGeom::Line(p, q) => Some((j, p.dist(*end).min(q.dist(*end)), true)),
                    LinkGeom::Arc { a: p, b: q, .. } => Some((j, p.dist(*end).min(q.dist(*end)), false)),
                    _ => None,
                })
                .min_by(|x, y| x.1.total_cmp(&y.1));
            let Some((j, gap, true)) = nearest else { continue };
            if gap > tol {
                continue;
            }
            if let Some(LinkGeom::Line(p, q)) = fitted.get_mut(j) {
                let (near, far) = if p.dist(*end) <= q.dist(*end) { (p, q) } else { (q, p) };
                let joint = line_meets_round(*far, *near, c, r, tol);
                *near = joint;
                *end = joint;
            }
        }
        if let Some(arc) = fitted.get_mut(i) {
            *arc = LinkGeom::Arc { c, a, b };
        }
    }
    fitted
}

/// Where the fit left a line and an arc ends apart by at most `tol`, both end at one point. A
/// line can swallow an arc's first chord (a mesh crossing just past the tangent line), and
/// [`refine_round`] moves an arc's ends but not the lines': the outline would not close.
fn join_rounds(mut fitted: Vec<LinkGeom>, tol: f64) -> Vec<LinkGeom> {
    for i in 0..fitted.len() {
        let Some(&LinkGeom::Arc { c, mut a, mut b }) = fitted.get(i) else { continue };
        let r = c.dist(a);
        for end in [&mut a, &mut b] {
            for curve in &mut fitted {
                let LinkGeom::Line(p, q) = curve else { continue };
                let (near, far) = if p.dist(*end) <= q.dist(*end) { (p, q) } else { (q, p) };
                if near.dist(*end) <= tol {
                    let joint = line_meets_round(*far, *near, c, r, tol);
                    *near = joint;
                    *end = joint;
                }
            }
        }
        if let Some(arc) = fitted.get_mut(i) {
            *arc = LinkGeom::Arc { c, a, b };
        }
    }
    fitted
}

/// Where a line from `far` ending near `near` meets the circle (`c`, `r`): the tangent point when
/// the line runs into the circle there, within `tol` of it over the arc's first chord, else its
/// crossing nearest `near`, else the circle's point nearest `near`.
fn line_meets_round(far: Vec2, near: Vec2, c: Vec2, r: f64, tol: f64) -> Vec2 {
    let nearest = |[x, y]: [Vec2; 2]| if x.dist(near) <= y.dist(near) { x } else { y };
    let to_centre = c - far;
    let span = to_centre.len();
    if let Some(unit) = to_centre.normalized().filter(|_| span > r) {
        let reach = (span * span - r * r).sqrt();
        let (along, side) = (unit * (reach * reach / span), unit.perp() * (reach * r / span));
        let tangent = nearest([far + along + side, far + along - side]);
        if tangent.dist(near) <= tol + (2.0 * r * tol).sqrt() {
            return tangent;
        }
    }
    let Some(dir) = (near - far).normalized() else { return near };
    let foot = far + dir * (c - far).dot(dir);
    let half = r * r - (foot - c).len2();
    if half >= 0.0 {
        return nearest([foot + dir * half.sqrt(), foot - dir * half.sqrt()]);
    }
    (near - c).normalized().map_or(near, |unit| c + unit * r)
}

/// How far `p` lies from a line, arc or circle; None for any other curve.
fn plain_distance(g: &LinkGeom, p: Vec2) -> Option<f64> {
    match *g {
        LinkGeom::Line(a, b) => {
            let d = b - a;
            let t = if d.len2() > 0.0 { ((p - a).dot(d) / d.len2()).clamp(0.0, 1.0) } else { 0.0 };
            Some(p.dist(a.lerp(b, t)))
        }
        LinkGeom::Circle(c, r) => Some((p.dist(c) - r).abs()),
        LinkGeom::Arc { c, a, b } => {
            let (s0, sw) = ((a - c).angle(), ((b - c).angle() - (a - c).angle()).rem_euclid(std::f64::consts::TAU));
            if ((p - c).angle() - s0).rem_euclid(std::f64::consts::TAU) <= sw + 1e-9 {
                Some((p.dist(c) - c.dist(a)).abs())
            } else {
                Some(p.dist(a).min(p.dist(b)))
            }
        }
        _ => None,
    }
}

/// The segments where the plane crosses the mesh's triangles (in plane coordinates, each with
/// its B-rep face), the crossings that lie exactly on the surface (on a ruling), and the
/// facets' sag there: the furthest the surface strays from a crossed edge, at its middle.
/// `shaded_flat`: the mesh is a mesh body's shaded flat ([`shaded_flat`]).
fn section_segments(plane: &Plane, m: &Mesh, faces: SectionFaces<'_>, shaded_flat: bool) -> (Vec<(Vec2, Vec2, u32)>, Vec<Vec2>, f64) {
    let size = m.bounds().diagonal().max(1e-9);
    let q = size * 1e-7;
    let key = |p: Vec3| ((p.x / q).round() as i64, (p.y / q).round() as i64, (p.z / q).round() as i64);
    // Surface normal at each mesh vertex where the surface is smooth (None at creases), over
    // all faces and per face.
    type Key = (i64, i64, i64);
    // A vertex this close to the plane is on it, and lies on the same side for every edge it
    // ends (so a plane through a vertex, or on a face, cuts every edge there alike): below when
    // the mesh lies on or above the plane (the cut at its bottom face), else above (at its top
    // face, through an apex). An edge with an end on the plane crosses it at that end.
    let snap = size * 1e-9;
    let zero_above = m.positions.iter().any(|p| plane.height(*p) < -snap);
    let above = |h: f64| if h.abs() <= snap { zero_above } else { h > 0.0 };
    // A mesh shaded flat gives each triangle its own normal, so every vertex of a curved surface
    // would be a crease and its crossings would fall on the chords, inside the surface by up to
    // the mesh's sag: too far for the close fit, which then breaks each round into lines. Its
    // surface normals are its facets' normals averaged by their angles at each vertex, over the
    // facets that turn less than SMOOTH_TURN_DEGREES from their neighbours (never across a crease).
    // Only the corners at the ends of the edges the plane crosses are asked for: those of the
    // triangles it crosses, smoothed over every facet around them (their whole fans).
    let smoothed: Option<std::collections::HashMap<u32, Vec3>> = shaded_flat
        .then(|| {
            let at = |k: &u32| m.positions.get(*k as usize).copied();
            let crossed = |t: &&[u32; 3]| {
                let sides: Vec<bool> = t.iter().filter_map(at).map(|p| above(plane.height(p))).collect();
                sides.len() == 3 && sides.contains(&true) && sides.contains(&false)
            };
            let ends: std::collections::HashSet<Key> = m.triangles.iter().filter(crossed).flat_map(|t| t.iter().filter_map(at).map(key)).collect();
            let around: Vec<&[u32; 3]> = m.triangles.iter().filter(|t| t.iter().filter_map(at).any(|p| ends.contains(&key(p)))).collect();
            let mut fans = Mesh::default();
            for t in &around {
                let base = u32::try_from(fans.positions.len()).ok()?;
                fans.positions.extend(t.iter().map(|k| at(k).unwrap_or(Vec3::ZERO)));
                fans.triangles.push([base, base.checked_add(1)?, base.checked_add(2)?]);
            }
            let normals = fans.crease_corner_normals(SMOOTH_TURN_DEGREES.to_radians(), None).ok()?;
            let mut out = std::collections::HashMap::new();
            for (t, fan) in around.iter().zip(normals) {
                for (k, n) in t.iter().zip(fan) {
                    if at(k).is_some_and(|p| ends.contains(&key(p))) {
                        out.insert(*k, n);
                    }
                }
            }
            Some(out)
        })
        .flatten();
    let corner_normal = |k: u32| smoothed.as_ref().and_then(|o| o.get(&k)).or_else(|| m.normals.get(k as usize)).copied();
    let mut normals: BTreeMap<Key, Option<Vec3>> = BTreeMap::new();
    let mut face_normals: BTreeMap<(u32, Key), Option<Vec3>> = BTreeMap::new();
    // Faces on either side of each mesh edge.
    let mut edge_faces: BTreeMap<(Key, Key), Vec<u32>> = BTreeMap::new();
    // A mesh body is one face, so a vertex on a round's rim (where it meets a flat) has no normal
    // of its own: its smoothed edges take the normals at their ends of the facets either side of
    // them (None where those differ, across a crease). Lower key's end first.
    let mut edge_ends: BTreeMap<(Key, Key), (Option<Vec3>, Option<Vec3>)> = BTreeMap::new();
    let merge = |e: &mut Option<Vec3>, n: Vec3| {
        if e.is_some_and(|o| o.dot(n) < 1.0 - 1e-6) {
            *e = None;
        }
    };
    for (t, f) in m.triangles.iter().zip(&m.tri_face) {
        for k in t {
            let (Some(p), Some(n)) = (m.positions.get(*k as usize), corner_normal(*k)) else { continue };
            let Some(n) = n.normalized() else { continue };
            normals.entry(key(*p)).and_modify(|e| merge(e, n)).or_insert(Some(n));
            face_normals.entry((*f, key(*p))).and_modify(|e| merge(e, n)).or_insert(Some(n));
        }
        for (i, j) in [(0usize, 1usize), (1, 2), (2, 0)] {
            let (Some(a), Some(b)) = (t.get(i).and_then(|k| m.positions.get(*k as usize)), t.get(j).and_then(|k| m.positions.get(*k as usize)))
            else {
                continue;
            };
            let (ka, kb) = (key(*a), key(*b));
            edge_faces.entry(if ka <= kb { (ka, kb) } else { (kb, ka) }).or_default().push(*f);
            if let Some(o) = &smoothed {
                let end = |k: usize| t.get(k).and_then(|v| o.get(v)).and_then(|n| n.normalized());
                let (Some(na), Some(nb)) = (end(i), end(j)) else { continue };
                let (edge, (n0, n1)) = if ka <= kb { ((ka, kb), (na, nb)) } else { ((kb, ka), (nb, na)) };
                edge_ends
                    .entry(edge)
                    .and_modify(|(e0, e1)| {
                        merge(e0, n0);
                        merge(e1, n1);
                    })
                    .or_insert((Some(n0), Some(n1)));
            }
        }
    }
    // Where the plane crosses a mesh edge: on a cubic through the end points whose end
    // tangents lie in the surface's tangent planes (so sections of curved faces land on the
    // surface, not on the chord), computed once per edge so neighbours agree.
    let exact: std::cell::RefCell<Vec<Vec2>> = std::cell::RefCell::new(Vec::new());
    let sag = std::cell::Cell::new(0.0_f64);
    let crossing = |a: Vec3, b: Vec3| -> Option<Vec3> {
        let (a, b) = if key(a) <= key(b) { (a, b) } else { (b, a) };
        let (ha, hb) = (plane.height(a), plane.height(b));
        if above(ha) == above(hb) {
            return None;
        }
        if let Some(p) = [(a, ha), (b, hb)].into_iter().find(|(_, h)| h.abs() <= snap).map(|(p, _)| p) {
            exact.borrow_mut().push(plane.to_local(p));
            return Some(p);
        }
        let d = b - a;
        // An edge inside one face takes that face's normals (its ends may lie on the face's
        // boundary, a crease for the whole mesh); an edge between faces, the merged ones, so
        // both faces agree on the crossing.
        let faces = edge_faces.get(&(key(a), key(b)));
        let inside = faces.and_then(|fs| fs.first().filter(|f| fs.len() == 2 && fs.iter().all(|x| x == *f)).copied());
        // An edge where a curved face meets another (a cylinder's rim on its cap) lies on the
        // curved face: its normals there put the crossing on the curve, not on the chord.
        let face_normal = |f: u32, p: Vec3| face_normals.get(&(f, key(p))).copied().flatten();
        let curved =
            || faces?.iter().copied().find(|f| matches!((face_normal(*f, a), face_normal(*f, b)), (Some(x), Some(y)) if x.dot(y) < 1.0 - 1e-12));
        let inside = inside.or_else(curved);
        let normal = |p: Vec3| match inside {
            Some(f) => face_normals.get(&(f, key(p))).copied().flatten(),
            None => normals.get(&key(p)).copied().flatten(),
        };
        // Tangent length: the arc length of a circle through both ends with these normals.
        let (na, nb) = edge_ends.get(&(key(a), key(b))).copied().unwrap_or_else(|| (normal(a), normal(b)));
        let l = match (na, nb) {
            (Some(x), Some(y)) => {
                let half = 0.5 * x.dot(y).clamp(-1.0, 1.0).det_acos();
                if half > 1e-9 { d.len() * half / half.det_sin() } else { d.len() }
            }
            _ => d.len(),
        };
        let tangent = |n: Option<Vec3>| -> Vec3 {
            match n {
                Some(n) => (d - n * d.dot(n)).normalized().map(|t| t * l).unwrap_or(d),
                None => d,
            }
        };
        // Along a ruling (same normal at both ends: planes, cylinder and cone generators) the
        // edge lies on the surface and the straight crossing is exact.
        if let (Some(x), Some(y)) = (na, nb)
            && x.dot(y) > 1.0 - 1e-12
        {
            let p = a.lerp(b, ha / (ha - hb));
            exact.borrow_mut().push(plane.to_local(p));
            return Some(p);
        }
        let (ta, tb) = (tangent(na), tangent(nb));
        let h = |t: f64| {
            let (t2, t3) = (t * t, t * t * t);
            a * (2.0 * t3 - 3.0 * t2 + 1.0) + ta * (t3 - 2.0 * t2 + t) + b * (-2.0 * t3 + 3.0 * t2) + tb * (t3 - t2)
        };
        // A mesh body's surface, taken from its facets, strays from an edge (at its middle) as
        // far as an STL exported for CAD strays from its part, at most STL_CHORD of its size.
        // Further is a guess, not a round (a noisy scan's normals, or a long flat edge whose
        // corner normals lean into the round beside it): the edge's straight crossing stands.
        let bow = h(0.5).dist(a.lerp(b, 0.5));
        if shaded_flat && bow > size * STL_CHORD {
            return Some(a.lerp(b, ha / (ha - hb)));
        }
        sag.set(sag.get().max(bow));
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..60 {
            let mid = 0.5 * (lo + hi);
            if (plane.height(h(mid)) > 0.0) == (ha > 0.0) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        Some(h(0.5 * (lo + hi)))
    };
    let mut segs: Vec<(Vec2, Vec2, u32)> = Vec::new();
    for (t, f) in m.triangles.iter().zip(&m.tri_face) {
        if !faces.includes(*f) {
            continue;
        }
        let Some(tri) = m.tri(t) else { continue };
        let mut pts: Vec<Vec3> = Vec::new();
        for (i, j) in [(0usize, 1usize), (1, 2), (2, 0)] {
            let (Some(&pi), Some(&pj)) = (tri.get(i), tri.get(j)) else { continue };
            if let Some(x) = crossing(pi, pj) {
                pts.push(x);
            }
        }
        if let [a, b] = pts[..] {
            let (a, b) = (plane.to_local(a), plane.to_local(b));
            if a.dist(b) > size * 1e-9 {
                segs.push((a, b, *f));
            }
        }
    }
    (segs, exact.into_inner(), sag.get())
}

/// Re-fit each circle and arc of a fitted section through the exact section points near it.
/// The outline stays closed: a line meeting an arc's end moves with it. Where two arcs meet,
/// their refits stand only while their ends stay within the distance a profile joins ends
/// across; else both keep their fits, since moving an arc's end would take it off its circle.
fn refine_rounds(mut v: Vec<LinkGeom>, exact: &[Vec2], size: f64) -> Vec<LinkGeom> {
    // Ends this close meet: the fit joins crossings this close into one point.
    let meet = size * 1e-7;
    let ends = |h: &LinkGeom| match *h {
        LinkGeom::Arc { a, b, .. } => Some([a, b]),
        _ => None,
    };
    let fitted = v.clone();
    // Each arc's refit, and whether it stands.
    let refits: Vec<Option<LinkGeom>> =
        fitted.iter().map(|g| matches!(g, LinkGeom::Arc { .. }).then(|| refine_round(g.clone(), exact, size * 2e-3))).collect();
    let mut stands: Vec<bool> = refits.iter().map(Option::is_some).collect();
    // Where two arcs met as fitted: (arc, its end, other arc, its end).
    let mut joints = Vec::new();
    for (i, gi) in fitted.iter().enumerate() {
        for (j, gj) in fitted.iter().enumerate().skip(i + 1) {
            let (Some(ei), Some(ej)) = (ends(gi), ends(gj)) else { continue };
            for (ki, pi) in ei.iter().enumerate() {
                for (kj, pj) in ej.iter().enumerate() {
                    if pi.dist(*pj) <= meet {
                        joints.push((i, ki, j, kj));
                    }
                }
            }
        }
    }
    // Take back both refits at a joint they would tear, until no joint tears.
    let end_now = |stands: &[bool], i: usize, k: usize| {
        let g = if stands.get(i).copied().unwrap_or(false) { refits.get(i).and_then(Option::as_ref) } else { fitted.get(i) };
        g.and_then(ends).and_then(|e| e.get(k).copied())
    };
    let mut changed = true;
    while changed {
        changed = false;
        for &(i, ki, j, kj) in &joints {
            let (Some(p), Some(q)) = (end_now(&stands, i, ki), end_now(&stands, j, kj)) else { continue };
            if p.dist(q) > solidcraft_sketch::ENDPOINT_JOIN_TOL {
                for k in [i, j] {
                    if let Some(s) = stands.get_mut(k).filter(|s| **s) {
                        *s = false;
                        changed = true;
                    }
                }
            }
        }
    }
    for (i, g) in fitted.iter().enumerate() {
        match g {
            LinkGeom::Arc { a: a0, b: b0, .. } => {
                let (true, Some(refined @ LinkGeom::Arc { a: a1, b: b1, .. })) =
                    (stands.get(i).copied().unwrap_or(false), refits.get(i).and_then(Option::as_ref))
                else {
                    continue;
                };
                for h in v.iter_mut() {
                    if let LinkGeom::Line(s, t) = h {
                        for end in [s, t] {
                            if end.dist(*a0) <= meet {
                                *end = *a1;
                            } else if end.dist(*b0) <= meet {
                                *end = *b1;
                            }
                        }
                    }
                }
                if let Some(slot) = v.get_mut(i) {
                    *slot = refined.clone();
                }
            }
            LinkGeom::Circle(..) => {
                if let Some(slot) = v.get_mut(i) {
                    *slot = refine_round(g.clone(), exact, size * 2e-3);
                }
            }
            // Lines have moved with the arcs they meet; nothing else is refitted.
            _ => {}
        }
    }
    v
}

/// Re-fit a circle or arc through the exact section points near it, when there are enough.
fn refine_round(g: LinkGeom, exact: &[Vec2], tol: f64) -> LinkGeom {
    let (c, r) = match g {
        LinkGeom::Circle(c, r) => (c, r),
        LinkGeom::Arc { c, a, .. } => (c, c.dist(a)),
        _ => return g,
    };
    let near: Vec<Vec2> = exact.iter().filter(|p| (p.dist(c) - r).abs() <= tol).copied().collect();
    // Arcs: only points within the arc's sweep.
    let near: Vec<Vec2> = match g {
        LinkGeom::Arc { c, a, b } => {
            let (s0, sw) = ((a - c).angle(), ((b - c).angle() - (a - c).angle()).rem_euclid(std::f64::consts::TAU));
            near.into_iter().filter(|p| ((*p - c).angle() - s0).rem_euclid(std::f64::consts::TAU) <= sw + 1e-9).collect()
        }
        _ => near,
    };
    let Some((c2, r2)) = (near.len() >= 4).then(|| ls_circle(&near)).flatten() else { return g };
    if c2.dist(c) > tol || (r2 - r).abs() > tol || near.iter().any(|p| (p.dist(c2) - r2).abs() > tol * 1e-3) {
        return g;
    }
    let on = |q: Vec2| c2 + (q - c).normalized().unwrap_or(Vec2::X) * r2;
    match g {
        LinkGeom::Arc { a, b, .. } => LinkGeom::Arc { c: c2, a: on(a), b: on(b) },
        _ => LinkGeom::Circle(c2, r2),
    }
}

/// Chain loose 2D segments into polylines (merging coincident ends) and fit each chain.
fn fit_segments(segs: &[(Vec2, Vec2)], size: f64, preserve_arcs: bool) -> Vec<LinkGeom> {
    // Mesh chords stray from the surface by up to the display tolerance (1/1000 of the size).
    // A silhouette's vertices lie on the surface, so it is fitted tightly: a loose fit lets a line
    // swallow the start of a tangent arc, or an arc run on into the straight edge after it.
    let (mode, tol) = if preserve_arcs { (ChainFit::Close, size * 1e-5) } else { (ChainFit::Standard, size * 2e-3) };
    fit_segments_within(segs, size, mode, tol, false)
}

/// [`fit_segments`], the curves within `tol` of the segments' ends. `rejoin`: a closed chain
/// that fits as several pieces is fitted again from a joint between them. A loop without
/// corners starts wherever the walk met it first, and a piece is cut in two there: on a mesh
/// body's section, the crossing furthest down and left, which can lie on a straight wall.
fn fit_segments_within(segs: &[(Vec2, Vec2)], size: f64, mode: ChainFit, tol: f64, rejoin: bool) -> Vec<LinkGeom> {
    let loose = Some(tol);
    let q = size * 1e-7;
    let key = |p: Vec2| ((p.x / q).round() as i64, (p.y / q).round() as i64);
    let mut nodes: BTreeMap<(i64, i64), (Vec2, Vec<usize>)> = BTreeMap::new();
    let mut uniq: Vec<((i64, i64), (i64, i64))> = Vec::new();
    for (a, b) in segs {
        let (ka, kb) = (key(*a), key(*b));
        if ka == kb {
            continue;
        }
        let k = if ka <= kb { (ka, kb) } else { (kb, ka) };
        if uniq.contains(&k) {
            continue;
        }
        let si = uniq.len();
        uniq.push(k);
        nodes.entry(ka).or_insert_with(|| (*a, Vec::new())).1.push(si);
        nodes.entry(kb).or_insert_with(|| (*b, Vec::new())).1.push(si);
        if uniq.len() > 200_000 {
            break;
        }
    }
    let mut used = vec![false; uniq.len()];
    let mut out = Vec::new();
    let walk = |start: (i64, i64), used: &mut Vec<bool>| -> Vec<Vec2> {
        let mut chain = vec![nodes.get(&start).map(|n| n.0).unwrap_or_default()];
        let mut cur = start;
        while let Some((_, adj)) = nodes.get(&cur) {
            let next = adj.iter().copied().find(|s| !used.get(*s).copied().unwrap_or(true));
            let Some(s) = next else { break };
            if let Some(u) = used.get_mut(s) {
                *u = true;
            }
            let Some(&(ka, kb)) = uniq.get(s) else { break };
            cur = if ka == cur { kb } else { ka };
            chain.push(nodes.get(&cur).map(|n| n.0).unwrap_or_default());
            // Stop at junctions so each chain is a simple path.
            if nodes.get(&cur).is_some_and(|n| n.1.len() != 2) {
                break;
            }
        }
        chain
    };
    // Open chains start at ends and junctions; what is left are closed loops.
    let starts: Vec<(i64, i64)> = nodes.iter().filter(|(_, n)| n.1.len() != 2).map(|(k, _)| *k).collect();
    for s in starts {
        while nodes.get(&s).is_some_and(|n| n.1.iter().any(|e| !used.get(*e).copied().unwrap_or(true))) {
            let c = walk(s, &mut used);
            fit_chain_with_arcs(&c, loose, &mut out, mode);
        }
    }
    let keys: Vec<(i64, i64)> = nodes.keys().copied().collect();
    for s in keys {
        while nodes.get(&s).is_some_and(|n| n.1.iter().any(|e| !used.get(*e).copied().unwrap_or(true))) {
            let c = walk(s, &mut used);
            let mut pieces = Vec::new();
            fit_chain_with_arcs(&c, loose, &mut pieces, mode);
            // The first run of a noisy loop can be a fragment of a wall or
            // round. A wall between two arcs has a fitted joint at both ends.
            let wall = |w: &[LinkGeom]| matches!(w, [LinkGeom::Arc { .. }, LinkGeom::Line(..), LinkGeom::Arc { .. }]);
            let joint = if mode == ChainFit::Scan { pieces.windows(3).find(|w| wall(w)).and_then(|w| w.get(1)) } else { None };
            if rejoin
                && pieces.len() > 1
                && let Some(c) = from_first_joint(&c, joint.or_else(|| pieces.first()))
            {
                pieces.clear();
                fit_chain_with_arcs(&c, loose, &mut pieces, mode);
            }
            out.append(&mut pieces);
        }
    }
    if mode == ChainFit::Close {
        snap_tangent_arcs(&mut out, size * 1e-3);
    }
    out
}

/// A closed chain (its last point its first) started again at the point nearest where `first`,
/// the first piece fitted to it, ends (never its first point); None for a chain of fewer than
/// three points or a first piece that is not a line or an arc.
fn from_first_joint(c: &[Vec2], first: Option<&LinkGeom>) -> Option<Vec<Vec2>> {
    let start = *c.first()?;
    let ends = match *first? {
        LinkGeom::Line(a, b) | LinkGeom::Arc { a, b, .. } => [a, b],
        _ => return None,
    };
    let joint = if ends[0].dist(start) >= ends[1].dist(start) { ends[0] } else { ends[1] };
    let n = c.len();
    let k = (1..n.saturating_sub(1)).min_by(|i, j| {
        let d = |k: &usize| c.get(*k).map_or(f64::MAX, |p| p.dist(joint));
        d(i).total_cmp(&d(j))
    })?;
    let mut q = c.get(k..n - 1)?.to_vec();
    q.extend(c.get(..=k)?);
    Some(q)
}

/// A fitted arc is only a least-squares circle: make it exactly tangent to the straight edges
/// it runs into, ending on them where they touch it, with one radius.
fn snap_tangent_arcs(out: &mut [LinkGeom], tol: f64) {
    for i in 0..out.len() {
        let Some(LinkGeom::Arc { c, a, b }) = out.get(i).cloned() else { continue };
        let r = (c.dist(a) + c.dist(b)) / 2.0;
        // Per arc end: (gap to the line's end, line index, line end index, tangent point, unit
        // normal towards the centre, centre distance)
        let mut hits: [Vec<(f64, usize, usize, Vec2, Vec2, f64)>; 2] = [Vec::new(), Vec::new()];
        for (end, e) in [a, b].into_iter().enumerate() {
            for (j, g) in out.iter().enumerate() {
                let LinkGeom::Line(p, q) = g else { continue };
                let Some(u) = (*q - *p).normalized() else { continue };
                let foot = *p + u * (c - *p).dot(u);
                let d = c.dist(foot);
                if (d - r).abs() > tol || foot.dist(e) > 0.5 * r {
                    continue;
                }
                let Some(n) = (c - foot).normalized() else { continue };
                // The end of the line nearest the arc, and the tangent point must lie before it.
                let (near, far) = if p.dist(e) <= q.dist(e) { (0, *q) } else { (1, *p) };
                let near_pt = if near == 0 { *p } else { *q };
                // The line must itself end next to the arc: not just lie on the same infinite line.
                if (foot - far).dot(near_pt - far) <= 0.0 || near_pt.dist(foot) > 0.25 * r {
                    continue;
                }
                // When this end of the arc already meets another piece of the outline and the line
                // doesn't end there, the line lies further along (past that piece, as along a
                // conic fitted with several arcs): moving the end onto it would leave a gap.
                let gap = near_pt.dist(e);
                let meets = |g: &LinkGeom| match *g {
                    LinkGeom::Line(s, t) | LinkGeom::Arc { a: s, b: t, .. } => s.dist(e) <= tol || t.dist(e) <= tol,
                    _ => false,
                };
                if gap > tol && out.iter().enumerate().any(|(k, g)| k != i && k != j && meets(g)) {
                    continue;
                }
                if let Some(h) = hits.get_mut(end) {
                    h.push((gap, j, near, foot, n, d));
                }
            }
        }
        for h in &mut hits {
            h.sort_by(|x, y| x.0.total_cmp(&y.0));
        }
        // Each end takes the line ending nearest it. Both ends on one line would pull the arc down
        // to a point: the end nearer that line's end keeps it, the other takes its next line.
        let [ha, hb] = &hits;
        let (ta, tb) = match (ha.first(), hb.first()) {
            (Some(x), Some(y)) if x.1 == y.1 => {
                if x.0 <= y.0 {
                    (Some(x), hb.iter().find(|h| h.1 != x.1))
                } else {
                    (ha.iter().find(|h| h.1 != y.1), Some(y))
                }
            }
            pair => pair,
        };
        let hits_by_end: [Option<(usize, usize, Vec2, Vec2, f64)>; 2] = [ta, tb].map(|h| h.map(|&(_, j, near, foot, n, d)| (j, near, foot, n, d)));
        let (mut c, mut r) = (c, r);
        if let [Some((_, _, _, n1, d1)), Some((_, _, _, n2, d2))] = hits_by_end {
            // One circle tangent to both lines: equal distance to each.
            let det = n1.cross(n2);
            if det.abs() > 1e-6 {
                let m = (d1 + d2) / 2.0;
                let (r1, r2) = (m - d1, m - d2);
                let delta = Vec2::new((r1 * n2.y - r2 * n1.y) / det, (n1.x * r2 - n2.x * r1) / det);
                c += delta;
                r = m;
            }
        } else if let [Some((_, _, _, _, d)), None] | [None, Some((_, _, _, _, d))] = hits_by_end {
            r = d;
        }
        let on = |q: Vec2| c + (q - c).normalized().unwrap_or(Vec2::X) * r;
        let (mut na, mut nb) = (on(a), on(b));
        for (end, hit) in hits_by_end.into_iter().enumerate() {
            let Some((j, near, _, n, _)) = hit else { continue };
            let t = c - n * r;
            if let Some(LinkGeom::Line(p, q)) = out.get_mut(j) {
                if near == 0 {
                    *p = t;
                } else {
                    *q = t;
                }
            }
            if end == 0 {
                na = t;
            } else {
                nb = t;
            }
        }
        if let Some(LinkGeom::Arc { c: cc, a: aa, b: bb }) = out.get_mut(i) {
            (*cc, *aa, *bb) = (c, na, nb);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Fitting

fn circumcircle(a: Vec2, b: Vec2, c: Vec2) -> Option<(Vec2, f64)> {
    let d = 2.0 * (a.x * (b.y - c.y) + b.x * (c.y - a.y) + c.x * (a.y - b.y));
    if d.abs() < 1e-18 {
        return None;
    }
    let (a2, b2, c2) = (a.len2(), b.len2(), c.len2());
    let o = Vec2::new((a2 * (b.y - c.y) + b2 * (c.y - a.y) + c2 * (a.y - b.y)) / d, (a2 * (c.x - b.x) + b2 * (a.x - c.x) + c2 * (b.x - a.x)) / d);
    let r = o.dist(a);
    (o.is_finite() && r.is_finite() && r < 1e7).then_some((o, r))
}

/// Least-squares circle (algebraic fit, in coordinates centred on the points' mean).
fn ls_circle(p: &[Vec2]) -> Option<(Vec2, f64)> {
    let n = p.len() as f64;
    if p.len() < 3 {
        return None;
    }
    let m = p.iter().fold(Vec2::ZERO, |a, q| a + *q) / n;
    // x² + y² + D x + E y + F = 0 → normal equations.
    let (mut a, mut r) = ([[0.0f64; 3]; 3], [0.0f64; 3]);
    for q in p {
        let (x, y) = (q.x - m.x, q.y - m.y);
        let row = [x, y, 1.0];
        let rhs = -(x * x + y * y);
        for i in 0..3 {
            for j in 0..3 {
                a[i][j] += row[i] * row[j];
            }
            r[i] += row[i] * rhs;
        }
    }
    let det = |m: [[f64; 3]; 3]| {
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    };
    let d0 = det(a);
    if d0.abs() < 1e-30 {
        return None;
    }
    let mut sol = [0.0; 3];
    for (k, s) in sol.iter_mut().enumerate() {
        let mut mk = a;
        for i in 0..3 {
            mk[i][k] = r[i];
        }
        *s = det(mk) / d0;
    }
    let c = Vec2::new(-sol[0] / 2.0, -sol[1] / 2.0);
    let rr = c.len2() - sol[2];
    let c = c + m;
    (rr > 0.0 && c.is_finite() && rr.sqrt() < 1e7).then(|| (c, rr.sqrt()))
}

fn fits_line(p: &[Vec2], tol: f64) -> bool {
    let (Some(a), Some(b)) = (p.first(), p.last()) else { return false };
    let d = *b - *a;
    let l = d.len();
    if l <= tol {
        return false;
    }
    let u = d / l;
    let mut last = -tol;
    p.iter().all(|q| {
        let t = (*q - *a).dot(u);
        let ok = u.cross(*q - *a).abs() <= tol && t >= last - tol && t <= l + tol;
        last = t;
        ok
    })
}

/// Circle through the chain (centre, radius, signed sweep from the first to the last point).
/// `exact`: the points lie on the curve (edge tessellation), else they are approximate
/// (mesh sections and silhouettes) and the circle is a least-squares fit.
fn fits_circle(p: &[Vec2], tol: f64, exact: bool, preserve_arcs: bool) -> Option<(Vec2, f64, f64)> {
    let n = p.len();
    if n < 3 || (!exact && !preserve_arcs && n < 5) {
        return None;
    }
    let closed = p.first()?.dist(*p.last()?) <= tol;
    let (c, r) = if exact {
        let (i1, i2) = if closed { (n / 3, 2 * n / 3) } else { (n / 2, n - 1) };
        circumcircle(*p.first()?, *p.get(i1)?, *p.get(i2)?)?
    } else {
        ls_circle(p)?
    };
    if r > 1e6 || p.iter().any(|q| (q.dist(c) - r).abs() > tol) {
        return None;
    }
    let mut sweep = 0.0;
    for w in p.windows(2) {
        let (Some(a), Some(b)) = (w.first(), w.get(1)) else { continue };
        let mut d = (*b - c).angle() - (*a - c).angle();
        while d > std::f64::consts::PI {
            d -= std::f64::consts::TAU;
        }
        while d < -std::f64::consts::PI {
            d += std::f64::consts::TAU;
        }
        // Chords of a tessellated circle are short; points jumping around the circle (a
        // polygon inscribed in it) are not an arc.
        if d.abs() > 1.0 || (sweep != 0.0 && d * sweep < 0.0) {
            return None;
        }
        sweep += d;
    }
    Some((c, r, sweep))
}

fn arc_geom(p: &[Vec2], c: Vec2, r: f64, sweep: f64, tol: f64) -> Option<LinkGeom> {
    let (a, b) = (*p.first()?, *p.last()?);
    if sweep.abs() >= std::f64::consts::TAU - 1e-3 || a.dist(b) <= tol {
        return Some(LinkGeom::Circle(c, r));
    }
    // Ends exactly on the circle.
    let on = |q: Vec2| c + (q - c).normalized().unwrap_or(Vec2::X) * r;
    let (a, b) = (on(a), on(b));
    Some(if sweep > 0.0 { LinkGeom::Arc { c, a, b } } else { LinkGeom::Arc { c, a: b, b: a } })
}

/// Fit lines and circular arcs to a 2D polyline: the whole chain when it is one line or arc,
/// else greedy maximal pieces. `loose`: the points are approximate (within `loose` mm), and
/// sharp corners always split the chain.
pub(crate) fn fit_chain(raw: &[Vec2], loose: Option<f64>, out: &mut Vec<LinkGeom>) {
    fit_chain_with_arcs(raw, loose, out, ChainFit::Standard);
}

pub(crate) fn fit_spun_chain(raw: &[Vec2], tolerance: f64, out: &mut Vec<LinkGeom>) {
    fit_chain_with_arcs(raw, Some(tolerance), out, ChainFit::Spun);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ChainFit {
    Standard,
    Close,
    /// Keep a small section run between the shoulders of a much larger body.
    Spun,
    /// Loose fit of a mesh body without shading normals.
    Scan,
}

fn fit_chain_with_arcs(raw: &[Vec2], loose: Option<f64>, out: &mut Vec<LinkGeom>, mode: ChainFit) {
    let mut p: Vec<Vec2> = Vec::with_capacity(raw.len());
    let scale = raw.iter().fold(0.0_f64, |m, q| m.max(q.x.abs()).max(q.y.abs())).max(1.0);
    let ext = match (
        raw.iter().map(|q| q.x).reduce(f64::min),
        raw.iter().map(|q| q.x).reduce(f64::max),
        raw.iter().map(|q| q.y).reduce(f64::min),
        raw.iter().map(|q| q.y).reduce(f64::max),
    ) {
        (Some(x0), Some(x1), Some(y0), Some(y1)) => (x1 - x0).max(y1 - y0),
        _ => return,
    };
    let exact = loose.is_none();
    let loose = if mode == ChainFit::Spun { loose.map(|tol| tol.min(ext * 2e-3)) } else { loose };
    let tol = loose.unwrap_or(1e-6 * scale.max(ext)).max(1e-9);
    for q in raw {
        if !q.is_finite() {
            return;
        }
        if p.last().is_none_or(|l| l.dist(*q) > tol * 1e-3) {
            p.push(*q);
        }
    }
    if p.len() > MAX_CHAIN {
        let step = p.len().div_ceil(MAX_CHAIN);
        let last = p.last().copied();
        p = p.iter().step_by(step).copied().collect();
        if let Some(l) = last
            && p.last() != Some(&l)
        {
            p.push(l);
        }
    }
    if p.len() < 2 || ext <= 1e-9 {
        return;
    }
    if !exact {
        // Split at corners (turns sharper than 30 degrees); a closed chain starts at one.
        let n = p.len();
        let closed = n > 3 && p.first().zip(p.last()).is_some_and(|(a, b)| a.dist(*b) <= tol);
        let angle = |a: Vec2, b: Vec2, c: Vec2| -> f64 {
            match ((b - a).normalized(), (c - b).normalized()) {
                (Some(u), Some(v)) => u.cross(v).det_atan2(u.dot(v)).abs(),
                _ => 0.0,
            }
        };
        let raw_turn = |i: usize| -> f64 {
            let prev = if i == 0 { if closed { n.saturating_sub(2) } else { return 0.0 } } else { i - 1 };
            let next = if i + 1 >= n { if closed { 1 } else { return 0.0 } } else { i + 1 };
            match (p.get(prev), p.get(i), p.get(next)) {
                (Some(a), Some(b), Some(c)) => angle(*a, *b, *c),
                _ => 0.0,
            }
        };
        // A coarsely tessellated round turns up to ~35 degrees per chord; keep those together.
        let corner_turn = if mode == ChainFit::Close { 50f64 } else { 30f64 }.to_radians();
        let corners: Vec<usize> = if mode != ChainFit::Scan {
            (0..n).filter(|&i| raw_turn(i) > corner_turn).collect()
        } else {
            let count = if closed { n.saturating_sub(1) } else { n };
            let prev_idx = |i: usize| -> Option<usize> { if closed { (count > 1).then(|| (i + count - 1) % count) } else { i.checked_sub(1) } };
            let next_idx =
                |i: usize| -> Option<usize> { if closed { (count > 1).then(|| (i + 1) % count) } else { (i + 1 < count).then_some(i + 1) } };
            let turn = |i: usize| -> f64 {
                match (prev_idx(i).and_then(|k| p.get(k)), p.get(i), next_idx(i).and_then(|k| p.get(k))) {
                    (Some(a), Some(b), Some(c)) => angle(*a, *b, *c),
                    _ => 0.0,
                }
            };
            // Walk along the chain until a sample lies at least `reach` away from `p[i]`.
            let far = |i: usize, forward: bool, reach: f64| -> Option<Vec2> {
                let here = *p.get(i)?;
                if closed {
                    if count == 0 {
                        return None;
                    }
                    let base = i % count;
                    for step in 1..=count / 2 {
                        let k = if forward { (base + step) % count } else { (base + count - step) % count };
                        let q = *p.get(k)?;
                        if q.dist(here) >= reach {
                            return Some(q);
                        }
                    }
                    None
                } else {
                    let mut k = i;
                    loop {
                        k = if forward { k.checked_add(1)? } else { k.checked_sub(1)? };
                        let q = *p.get(k)?;
                        if q.dist(here) >= reach {
                            return Some(q);
                        }
                    }
                }
            };
            let chord_offset = |i: usize| -> Option<f64> {
                let b = *p.get(i)?;
                let prev = *p.get(prev_idx(i)?)?;
                let next = *p.get(next_idx(i)?)?;
                plain_distance(&LinkGeom::Line(prev, next), b)
            };
            // Subtract smooth arc curvature on bending vertices (`turn > 1°`) so curved or faceted
            // rounds do not inflate the noise estimate on parts that also have small steps or notches.
            // When immediate neighbours are flat facet-chord crossings (`turn < 0.5 * turn(i)`), fit
            // the leave-one-out circle at stride 2 through the neighbouring facet vertices instead.
            let bend_min = 1f64.to_radians();
            let circle_residual = |i: usize| -> Option<f64> {
                let ti = turn(i);
                if count < 5 || ti <= bend_min {
                    return None;
                }
                let (p1, n1) = (prev_idx(i)?, next_idx(i)?);
                if turn(p1) > corner_turn || turn(n1) > corner_turn {
                    return None;
                }
                let (p2, n2) = (prev_idx(p1)?, next_idx(n1)?);
                let b = *p.get(i)?;
                let (ring, q1, q2) = if count >= 9 && turn(p1) < 0.5 * ti && turn(n1) < 0.5 * ti {
                    let (p4, n4) = (prev_idx(prev_idx(p2)?)?, next_idx(next_idx(n2)?)?);
                    let (vp4, vp2, vn2, vn4) = (*p.get(p4)?, *p.get(p2)?, *p.get(n2)?, *p.get(n4)?);
                    ([vp4, vp2, vn2, vn4], vp2, vn2)
                } else {
                    let (q0, q1, q2, q3) = (*p.get(p2)?, *p.get(p1)?, *p.get(n1)?, *p.get(n2)?);
                    ([q0, q1, q2, q3], q1, q2)
                };
                let (c, r) = ls_circle(&ring)?;
                if ring.iter().all(|q| (q.dist(c) - r).abs() <= tol) && b.dist(q1) < r && b.dist(q2) < r { Some((b.dist(c) - r).abs()) } else { None }
            };
            let median_of = |v: &mut [f64]| -> f64 {
                if v.is_empty() {
                    return 0.0;
                }
                v.sort_by(f64::total_cmp);
                let mid = v.len() / 2;
                if v.len().is_multiple_of(2) {
                    0.5 * (v.get(mid.saturating_sub(1)).copied().unwrap_or(0.0) + v.get(mid).copied().unwrap_or(0.0))
                } else {
                    v.get(mid).copied().unwrap_or(0.0)
                }
            };
            let smooth_far = |i: usize| -> bool {
                let Some(b) = p.get(i).copied() else { return false };
                let reach = 5.0 * tol;
                let (Some(a), Some(c)) = (far(i, false, reach), far(i, true, reach)) else {
                    return false;
                };
                angle(a, b, c) <= 25f64.to_radians()
            };
            // Reject a real corner whose neighbouring triangle-diagonal crossing lands very close to
            // it (shrinking the immediate offset to `t * step_height`): stepping one vertex past a
            // short leg recovers the full step height against `nt2`.
            let passes_leg = |i: usize, nt1: f64, nt2: f64| -> bool {
                let Some(b) = p.get(i).copied() else { return false };
                let (Some(p1), Some(n1)) = (prev_idx(i), next_idx(i)) else { return false };
                let (Some(pp1), Some(pn1)) = (p.get(p1).copied(), p.get(n1).copied()) else { return false };
                if !plain_distance(&LinkGeom::Line(pp1, pn1), b).is_some_and(|d| d <= nt1) {
                    return false;
                }
                if b.dist(pp1) <= 2.0 * nt1
                    && let Some(p2) = prev_idx(p1)
                    && p2 != n1
                    && let Some(&pp2) = p.get(p2)
                    && angle(pp2, b, pn1) > corner_turn
                    && plain_distance(&LinkGeom::Line(pp2, pn1), b).is_some_and(|d| d > nt2)
                {
                    return false;
                }
                if b.dist(pn1) <= 2.0 * nt1
                    && let Some(n2) = next_idx(n1)
                    && n2 != p1
                    && let Some(&pn2) = p.get(n2)
                    && angle(pp1, b, pn2) > corner_turn
                    && plain_distance(&LinkGeom::Line(pp1, pn2), b).is_some_and(|d| d > nt2)
                {
                    return false;
                }
                true
            };
            // Noise can turn two short segments sharply even on a flat wall, while a mesh cut crossing
            // a triangle diagonal can place a sample very close to a real corner. Estimate the chain's
            // noise from smooth vertices (`turn <= corner_turn`, using curvature-free circle residuals
            // on smooth bends) so corner-only meshes do not measure real corners, then fold confirmed
            // noise spikes back into a second pass so fine noisy scans are not right-truncated.
            let mut offs1: Vec<f64> = Vec::new();
            let mut d2_offs: Vec<f64> = Vec::new();
            for i in 0..count {
                if turn(i) > corner_turn {
                    continue;
                }
                let Some(d1) = chord_offset(i) else { continue };
                let cres = circle_residual(i);
                offs1.push(cres.unwrap_or(d1));
                if let Some(d2) = cres {
                    d2_offs.push(d2);
                } else if let (Some(p1), Some(n1)) = (prev_idx(i), next_idx(i))
                    && turn(p1) <= bend_min
                    && turn(n1) <= bend_min
                    && let (Some(p2), Some(n2)) = (prev_idx(p1), next_idx(n1))
                    && p2 != n2
                    && let (Some(&b), Some(&pp2), Some(&pn2)) = (p.get(i), p.get(p2), p.get(n2))
                    && let Some(d2) = plain_distance(&LinkGeom::Line(pp2, pn2), b)
                {
                    d2_offs.push(d2);
                }
            }
            let (noise_tol, noise_tol2) = if offs1.is_empty() {
                (0.0, 0.0)
            } else {
                let use_d2 = d2_offs.len() >= 10 && d2_offs.len() * 2 >= offs1.len();
                let med1 = median_of(&mut offs1);
                let med2 = if use_d2 { median_of(&mut d2_offs) } else { med1 };
                if med1 > 0.0 {
                    let gate1 = (12.0 * med1).min(tol);
                    let gate2 = (12.0 * med1.max(med2)).min(tol);
                    for i in 0..count {
                        if turn(i) > corner_turn && passes_leg(i, gate1, gate2) && smooth_far(i) {
                            if let Some(d1) = chord_offset(i) {
                                offs1.push(d1);
                            }
                            if use_d2
                                && let (Some(p1), Some(n1)) = (prev_idx(i), next_idx(i))
                                && let (Some(p2), Some(n2)) = (prev_idx(p1), next_idx(n1))
                                && p2 != n2
                                && let (Some(&b), Some(&pp2), Some(&pn2)) = (p.get(i), p.get(p2), p.get(n2))
                                && let Some(d2) = plain_distance(&LinkGeom::Line(pp2, pn2), b)
                            {
                                d2_offs.push(d2);
                            }
                        }
                    }
                }
                let m1 = median_of(&mut offs1);
                let m2 = if use_d2 { m1.max(median_of(&mut d2_offs)) } else { m1 };
                ((8.0 * m1).min(tol), (8.0 * m2).min(tol))
            };
            let noise = |i: usize| passes_leg(i, noise_tol, noise_tol2) && smooth_far(i);
            (0..count).filter(|&i| turn(i) > corner_turn && !noise(i)).collect()
        };
        let cut = |a: usize, b: usize, out: &mut Vec<LinkGeom>| {
            if let Some(s) = p.get(a..=b) {
                fit_piece(s, tol, exact, mode, out);
            }
        };
        if closed && let Some(&c0) = corners.first() {
            // Rotate so the loop starts and ends at a corner.
            let mut q: Vec<Vec2> = p.get(c0..n.saturating_sub(1)).unwrap_or_default().to_vec();
            q.extend(p.get(..=c0).unwrap_or_default());
            let m = q.len();
            let shift = |i: usize| (i + n - 1 - c0) % (n - 1);
            let mut cs: Vec<usize> = corners.iter().map(|c| shift(*c)).filter(|c| *c > 0 && *c < m - 1).collect();
            cs.sort_unstable();
            let mut start = 0;
            for c in cs.into_iter().chain([m - 1]) {
                if let Some(s) = q.get(start..=c) {
                    fit_piece(s, tol, exact, mode, out);
                }
                start = c;
            }
            return;
        }
        let mut start = 0;
        for c in corners.into_iter().filter(|c| *c > 0 && *c < n - 1).chain([n - 1]) {
            cut(start, c, out);
            start = c;
        }
        return;
    }
    fit_piece(&p, tol, exact, mode, out);
}

/// Require a bend that noise on a straight wall cannot explain. A long
/// straight side can have both ends on a circle while its middle cuts
/// far inside. Keep the whole segment within the circle fit's tolerance.
fn scan_bend(run: &[Vec2], c: Vec2, r: f64, sweep: f64, tol: f64) -> bool {
    sweep.abs() >= 20f64.to_radians()
        && !fits_line(run, 2.0 * tol)
        && run.windows(2).all(|w| {
            let [a, b] = w else { return false };
            plain_distance(&LinkGeom::Line(*a, *b), c).is_some_and(|d| d >= r - tol)
        })
}

/// A greedy run on a scan can swallow the first few samples of the next
/// curve. At a line/arc transition choose the split with the least combined
/// squared error, keeping both runs within the original tolerance.
fn scan_joint(p: &[Vec2], split: usize, line_first: bool, tol: f64) -> Option<(usize, LinkGeom, LinkGeom)> {
    let mut best = None;
    let mut score = f64::INFINITY;
    // Only reconsider the halves next to the joint. The outer halves anchor
    // the two fits and bound the work for a long wall between short arcs.
    let last = p.len().checked_sub(1)?;
    for j in split.div_ceil(2)..=split.midpoint(last) {
        let (left, right) = (p.get(..=j)?, p.get(j..)?);
        let (wall, round) = if line_first { (left, right) } else { (right, left) };
        if !fits_line(wall, tol) {
            continue;
        }
        let Some((c, r, sweep)) = fits_circle(round, tol, false, false) else { continue };
        if !scan_bend(round, c, r, sweep, tol) {
            continue;
        }
        let line = LinkGeom::Line(*wall.first()?, *wall.last()?);
        let error = |g: &LinkGeom, samples: &[Vec2]| samples.iter().filter_map(|q| plain_distance(g, *q)).map(|d| d * d).sum::<f64>();
        let cost = error(&line, wall) + error(&LinkGeom::Circle(c, r), round);
        if cost < score
            && let Some(arc @ LinkGeom::Arc { .. }) = arc_geom(round, c, r, sweep, tol)
        {
            score = cost;
            best = Some(if line_first { (j, line, arc) } else { (j, arc, line) });
        }
    }
    best
}

fn fit_piece(p: &[Vec2], tol: f64, exact: bool, mode: ChainFit, out: &mut Vec<LinkGeom>) {
    let preserve_arcs = mode == ChainFit::Close;
    if p.len() < 2 {
        return;
    }
    // A near-straight run is a line, not an arc of huge radius.
    let curved = |sw: f64| !preserve_arcs || exact || sw.abs() >= 20f64.to_radians();
    let make_arc = |points: &[Vec2], c, r, sweep| {
        let geom = arc_geom(points, c, r, sweep, tol)?;
        if mode == ChainFit::Spun && matches!(geom, LinkGeom::Circle(..)) {
            // A short open spun run can have ends closer than the fit tolerance.
            return None;
        }
        Some(geom)
    };
    let fitted_arc = || {
        fits_circle(p, tol, exact, preserve_arcs)
            .filter(|(_, _, sw)| curved(*sw) || (!fits_line(p, tol) && sw.abs() >= 2f64.to_radians()))
            .and_then(|(c, r, sw)| make_arc(p, c, r, sw))
    };
    if preserve_arcs
        && (exact || p.len() >= 4)
        && let Some(g) = fitted_arc()
    {
        out.push(g);
        return;
    }
    if fits_line(p, tol) {
        if let (Some(a), Some(b)) = (p.first(), p.last()) {
            out.push(LinkGeom::Line(*a, *b));
        }
        return;
    }
    if !preserve_arcs && let Some(g) = fitted_arc() {
        out.push(g);
        return;
    }
    // Greedy pieces.
    let first = out.len();
    let mut cuts = Vec::new();
    let mut i = 0;
    let n = p.len();
    let mut guard = 0;
    while i + 1 < n && guard < MAX_CHAIN * 2 {
        guard += 1;
        let mut jl = i + 1;
        for j in i + 2..n {
            let Some(run) = p.get(i..=j) else { break };
            if fits_line(run, tol) {
                jl = j;
            } else if mode != ChainFit::Scan || j - jl > jl - i || !fits_line(run, 2.0 * tol) {
                // On a scan the two endpoints can each be noisy. A later endpoint
                // may restore the fit, but only while the chord is within two errors.
                break;
            }
        }
        // A loose circle needs at least five samples. Starting at three stops the
        // search before the first possible fit. On scans, also wait until the arc
        // can beat the straight run by two samples: a short noisy prefix is unstable.
        let mut jc = if mode == ChainFit::Scan { (i + 3).max(jl + 1) } else { i + 1 };
        let mut arc = None;
        while jc + 1 < n {
            match p.get(i..=jc + 1).and_then(|s| fits_circle(s, tol, exact, preserve_arcs)) {
                Some(f) => {
                    arc = Some(f);
                    jc += 1;
                }
                None => break,
            }
        }
        if mode == ChainFit::Scan {
            cuts.push(i);
        }
        if jc >= jl + 2
            && jc - i >= 3
            && let Some((c, r, sw)) = arc.filter(|(_, _, sw)| curved(*sw))
            && let Some(run) = p.get(i..=jc)
            && (mode != ChainFit::Scan || scan_bend(run, c, r, sw, tol))
            && let Some(g) = make_arc(run, c, r, sw)
        {
            out.push(g);
            i = jc;
        } else {
            if let (Some(a), Some(b)) = (p.get(i), p.get(jl)) {
                out.push(LinkGeom::Line(*a, *b));
            }
            i = jl;
        }
    }
    if cuts.len() > 1
        && let Some(pieces) = out.get_mut(first..)
    {
        cuts.push(i);
        refine_scan_joints(p, pieces, &mut cuts, tol);
    }
}

fn refine_scan_joints(p: &[Vec2], pieces: &mut [LinkGeom], cuts: &mut [usize], tol: f64) {
    // First remove the greedy overshoot, then revisit each joint with
    // the corrected far end of its neighbour.
    for j in (1..pieces.len()).rev().chain(1..pieces.len()) {
        let Some([a, mid, b]) = cuts.get_mut(j - 1..=j + 1) else { continue };
        let Some([left, right]) = pieces.get_mut(j - 1..=j) else { continue };
        let line_first = match (&*left, &*right) {
            (LinkGeom::Line(..), LinkGeom::Arc { .. }) => true,
            (LinkGeom::Arc { .. }, LinkGeom::Line(..)) => false,
            _ => continue,
        };
        if let Some(pair) = p.get(*a..=*b)
            && let Some((offset, l, r)) = scan_joint(pair, *mid - *a, line_first, tol)
        {
            *mid = *a + offset;
            *left = l;
            *right = r;
        }
    }
}

#[cfg(test)]
mod exact_loop_tests {
    use super::*;
    use solidcraft_kernel::api::record::brep::Curve2;

    /// A line 1.5e-3 mm long whose ends are each 4e-3 mm off their vertices (tolerance 1e-2 mm):
    /// every end is within the tolerance of both vertices, and each vertex still takes its own
    /// end, so neither is left without one. Taking the nearest end per vertex in turn moved the
    /// second vertex onto the end the first had just taken.
    #[test]
    fn two_vertices_near_a_short_line_take_one_end_each() {
        let vertices = [Vec2::new(0., 0.), Vec2::new(1.5e-3, 0.)];
        let candidates = [(0, 0, Vec2::new(0., 4e-3), 1e-2), (0, 1, Vec2::new(1.5e-3, 4e-3), 1e-2)];
        let pairs = vertex_end_pairs(&vertices, &candidates);
        assert_eq!(pairs.len(), 2, "{pairs:?}");
        assert_ne!(pairs[0].0, pairs[1].0, "{pairs:?}");
        assert_ne!(pairs[0].2, pairs[1].2, "{pairs:?}");
        // Moving the first vertex's end onto it leaves the other end for the second vertex.
        let mut line = LinkGeom::Line(candidates[0].2, candidates[1].2);
        for (vi, _, end) in &pairs {
            if let Some(p) = movable_end_mut(&mut line, *end) {
                *p = vertices[*vi];
            }
        }
        let (a, b) = match line {
            LinkGeom::Line(a, b) => (a, b),
            other => panic!("unexpected piece {other:?}"),
        };
        for v in vertices {
            assert!(a.dist(v) < 1e-15 || b.dist(v) < 1e-15, "{a:?} {b:?} miss {v:?}");
        }
    }

    /// A STEP edge's curve need only pass within the edge's tolerance of its vertices. A box's
    /// top edge made a straight cubic that starts 4e-3 mm off its vertex, tolerance 1e-2 mm (as
    /// a sliver of an imported part had it): the top face's projection is read as a line from the
    /// curve's own end, which is moved onto the vertex, and the outline closes.
    #[test]
    fn a_curved_edge_read_as_a_line_off_its_vertex_still_closes_its_face() {
        use solidcraft_kernel::api::record::brep as rec;
        let solid = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10., 10., 10.)).unwrap();
        let mut brep = solid.try_record().unwrap().clone();
        let point = |r: &rec::Brep, v: u32| {
            let p = r.vertices[v as usize].point;
            Vec3::new(p[0], p[1], p[2])
        };
        let e = (0..brep.edges.len())
            .find(|e| {
                let edge = &brep.edges[*e];
                matches!(edge.curve, rec::Curve::Line { .. }) && edge.vertices.iter().all(|v| (point(&brep, *v).z - 10.).abs() < 1e-9)
            })
            .unwrap();
        let [s, t] = brep.edges[e].vertices.map(|v| point(&brep, v));
        let along = t - s;
        let start = s + Vec3::new(-along.y, along.x, 0.).normalized().unwrap() * 4e-3;
        let [a, b] = brep.edges[e].interval;
        let edge = &mut brep.edges[e];
        edge.curve = rec::Curve::Spline {
            knots: vec![a, a, a, a, b, b, b, b],
            points: (0..4).map(|k| start + (t - start) * (f64::from(k) / 3.)).map(|p| [p.x, p.y, p.z]).collect(),
        };
        edge.nurbs = None;
        edge.tolerance = 1e-2;
        let mut records = solidcraft_kernel::ImportRecords::new(
            vec![solidcraft_kernel::RecordBody {
                name: "B".into(),
                path: Vec::new(),
                instance: None,
                color: None,
                paint: None,
                hidden: false,
                placement: None,
                face_origin: (0..brep.faces.len() as u64).collect(),
                brep: Some(brep),
                mesh: None,
                copy_of: None,
                sheet: false,
                unchecked_faces: Vec::new(),
                own_form: None,
            }],
            Vec::new(),
            Vec::new(),
            String::new(),
        );
        records.native = true;
        let body = solidcraft_kernel::records_import(&records).unwrap().bodies.remove(0).body;
        let model = crate::ModelBody::new("B".into(), body, 1);
        let mesh = model.mesh();
        let top = (0..mesh.tri_face.iter().max().map_or(0, |f| f + 1))
            .find(|f| {
                let mut tris = mesh.triangles.iter().zip(&mesh.tri_face).filter(|(_, tf)| **tf == *f).filter_map(|(t, _)| mesh.tri(t)).peekable();
                tris.peek().is_some() && tris.all(|tri| tri.iter().all(|p| (p.z - 10.).abs() < 1e-6))
            })
            .unwrap();
        let mut state = crate::ModelState::default();
        state.bodies.push(model);
        let plane = Plane { origin: Vec3::new(0., 0., 10.), ..Plane::XY };
        let resolved = resolve_face_indices(&state, &plane, LinkKind::Project, "B", &[top as usize], &Default::default(), None, false).unwrap();
        let ends: Vec<Vec2> = resolved
            .geom
            .iter()
            .flat_map(|g| match g {
                LinkGeom::Line(a, b) | LinkGeom::Arc { a, b, .. } => vec![*a, *b],
                LinkGeom::Spline { pts, .. } => vec![pts[0], pts[pts.len() - 1]],
                other => panic!("unexpected piece {other:?}"),
            })
            .collect();
        assert_eq!(resolved.geom.len(), 4, "{:?}", resolved.geom);
        for p in &ends {
            assert_eq!(ends.iter().filter(|q| q.dist(*p) < 1e-9).count(), 2, "{p:?} is an open end of {:?}", resolved.geom);
        }
    }

    #[test]
    fn a_full_rational_circle_has_an_exact_signed_area() {
        let c = std::f64::consts::FRAC_1_SQRT_2;
        let edge = solidcraft_kernel::api::body_values::UsePcurve {
            edge: 0,
            forward: true,
            pcurve: Curve2::RationalSpline {
                knots: vec![0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0],
                homogeneous: vec![
                    [5., 0., 1.],
                    [5. * c, 5. * c, c],
                    [0., 5., 1.],
                    [-5. * c, 5. * c, c],
                    [-5., 0., 1.],
                    [-5. * c, -5. * c, c],
                    [0., -5., 1.],
                    [5. * c, -5. * c, c],
                    [5., 0., 1.],
                ],
            },
        };
        let spans = pcurve_spans(&edge, &mut 2_000_000).unwrap();
        assert_eq!(spans.len(), 4, "{spans:?}");
        let area = loop_area(core::slice::from_ref(&edge)).unwrap();
        assert!((area - std::f64::consts::PI * 25.).abs() < 1e-10, "{area}");
    }

    /// A standard quarter-circle, degree-elevated to a cubic rational Bézier. W'(t) changes
    /// sign on this curve, so `rational_area` must not require a positive derivative weight.
    #[test]
    fn a_degree_elevated_quarter_circle_has_the_expected_area() {
        let c = std::f64::consts::FRAC_1_SQRT_2;
        let p0 = solidcraft_geom::bspline::HPoint { x: 1.0, y: 0.0, z: 0.0, w: 1.0 };
        let p1 = solidcraft_geom::bspline::HPoint { x: c, y: c, z: 0.0, w: c };
        let p2 = solidcraft_geom::bspline::HPoint { x: 0.0, y: 1.0, z: 0.0, w: 1.0 };
        let cubic = [p0, p0 * (1.0 / 3.0) + p1 * (2.0 / 3.0), p1 * (2.0 / 3.0) + p2 * (1.0 / 3.0), p2];
        let area = rational_area(&cubic).expect("degree-elevated quarter circle");
        assert!((area - std::f64::consts::FRAC_PI_4).abs() < 1e-8, "{area}");
    }

    /// A shallow circular arc (e.g. 10 degrees on an R10 torus, #17498) is preserved as an arc
    /// rather than being flattened into a chord or discarded.
    #[test]
    fn shallow_ten_degree_arc_fits_as_an_arc_not_a_chord() {
        let pts = [
            Vec2::new(10.0, 20.0),
            Vec2::new(9.9996192306417, 20.087265354984),
            Vec2::new(9.9984769515639, 20.174524064373),
            Vec2::new(9.9965732497556, 20.261769483079),
            Vec2::new(9.993908270191, 20.348994967025),
            Vec2::new(9.9904822158186, 20.436193873653),
            Vec2::new(9.9862953475457, 20.523359562429),
            Vec2::new(9.9813479842187, 20.610485395349),
            Vec2::new(9.9756405025982, 20.697564737441),
            Vec2::new(9.9691733373313, 20.784590957278),
            Vec2::new(9.9619469809175, 20.871557427477),
            Vec2::new(9.9539619836718, 20.958457525202),
            Vec2::new(9.9452189536827, 21.045284632677),
            Vec2::new(9.9357185567659, 21.132032137679),
            Vec2::new(9.9254615164132, 21.218693434051),
            Vec2::new(9.9144486137381, 21.305261922201),
            Vec2::new(9.9026806874157, 21.391731009601),
            Vec2::new(9.8901586336192, 21.478094111296),
            Vec2::new(9.8768834059514, 21.564344650402),
            Vec2::new(9.8628560153723, 21.650476058607),
            Vec2::new(9.8480775301221, 21.736481776669),
        ];
        let mut out = Vec::new();
        fit_chain_with_arcs(&pts, Some(1e-4), &mut out, ChainFit::Close);
        assert!(matches!(out.as_slice(), [LinkGeom::Arc { .. }]), "expected 10-degree arc preserved, got {out:?}");
    }

    /// A sharp rectangle whose mesh section has a triangle-diagonal crossing 0.3 mm past a corner
    /// must still treat the corner as a real corner in `ChainFit::Scan`: the three neighbouring
    /// points fit a line within the loose tolerance, so only measuring the turn over a wider
    /// stretch keeps the corner from being taken for noise.
    #[test]
    fn sharp_rectangle_with_point_near_corner_keeps_all_four_corners_in_scan_fit() {
        let (w, h) = (147.4, 70.0);
        let step = 1.8;
        let side = |a: Vec2, b: Vec2, near_start: bool| -> Vec<Vec2> {
            let len = a.dist(b);
            let u = (b - a) / len;
            let mut pts = vec![a];
            if near_start {
                pts.push(a + u * 0.3);
            }
            let mut t = step;
            while t < len - 0.5 {
                pts.push(a + u * t);
                t += step;
            }
            pts
        };
        let mut pts = Vec::new();
        pts.extend(side(Vec2::new(0., 0.), Vec2::new(w, 0.), false));
        pts.extend(side(Vec2::new(w, 0.), Vec2::new(w, h), true));
        pts.extend(side(Vec2::new(w, h), Vec2::new(0., h), true));
        pts.extend(side(Vec2::new(0., h), Vec2::new(0., 0.), false));
        pts.push(Vec2::new(0., 0.));
        // Same tolerance scale as a ~165 mm box diagonal (`size * 2e-3`).
        let tol = 0.33;
        let mut out = Vec::new();
        fit_chain_with_arcs(&pts, Some(tol), &mut out, ChainFit::Scan);
        assert_eq!(out.len(), 4, "expected 4 straight sides, got {out:?}");
        let corners = [Vec2::new(0., 0.), Vec2::new(w, 0.), Vec2::new(w, h), Vec2::new(0., h)];
        for piece in &out {
            let LinkGeom::Line(a, b) = piece else { panic!("expected line, got {piece:?}") };
            for end in [a, b] {
                assert!(corners.iter().any(|c| c.dist(*end) < 1e-6), "tilted corner end {end:?} in {out:?}");
            }
        }
    }

    /// A small real step or notch (0.5 mm) on a large plate (300 × 200 mm) with 0.002 mm noise
    /// must not be flattened by the scan noise filter even though 0.5 mm is below the part-size
    /// tolerance (`size * 2e-3 ≈ 0.72 mm`).
    #[test]
    fn small_step_and_notch_stay_sharp_at_low_noise_in_scan_fit() {
        let jitter = |k: usize| -> f64 {
            let h = (k as f64 * 12.9898 + 78.233).det_sin() * 43758.5453;
            2.0 * (h - h.floor()) - 1.0
        };
        let sample = |verts: &[Vec2], amp: f64| -> Vec<Vec2> {
            let mut pts = Vec::new();
            let mut idx = 0usize;
            for w in verts.windows(2) {
                let (a, b) = (w[0], w[1]);
                let len = a.dist(b);
                let n = (len / 2.0).round().max(1.0) as usize;
                let d = (b - a) / len;
                let normal = Vec2::new(d.y, -d.x);
                for k in 0..n {
                    let t = k as f64 / n as f64;
                    let p = a.lerp(b, t) + normal * (amp * jitter(idx));
                    idx += 1;
                    pts.push(p);
                }
            }
            if let Some(&first) = pts.first() {
                pts.push(first);
            }
            pts
        };
        let tol = 360.555 * 2e-3;
        // 300 × 200 mm plate with a 0.5 mm step in its lower edge.
        let step_corners = [
            Vec2::new(0., 0.),
            Vec2::new(150., 0.),
            Vec2::new(150., 0.5),
            Vec2::new(300., 0.5),
            Vec2::new(300., 200.),
            Vec2::new(0., 200.),
            Vec2::new(0., 0.),
        ];
        let step_pts = sample(&step_corners, 0.002);
        let mut step_out = Vec::new();
        fit_chain_with_arcs(&step_pts, Some(tol), &mut step_out, ChainFit::Scan);
        assert_eq!(step_out.len(), 6, "expected 6 lines for 0.5 mm step, got {step_out:?}");
        for corner in &step_corners[..6] {
            assert!(
                step_out.iter().any(|g| matches!(g, LinkGeom::Line(a, b) if a.dist(*corner) <= 0.01 || b.dist(*corner) <= 0.01)),
                "missing step corner {corner:?} in {step_out:?}"
            );
        }

        // 300 × 200 mm plate with a 0.5 mm deep, 20 mm wide notch in its lower edge.
        let notch_corners = [
            Vec2::new(0., 0.),
            Vec2::new(140., 0.),
            Vec2::new(140., 0.5),
            Vec2::new(160., 0.5),
            Vec2::new(160., 0.),
            Vec2::new(300., 0.),
            Vec2::new(300., 200.),
            Vec2::new(0., 200.),
            Vec2::new(0., 0.),
        ];
        let notch_pts = sample(&notch_corners, 0.002);
        let mut notch_out = Vec::new();
        fit_chain_with_arcs(&notch_pts, Some(tol), &mut notch_out, ChainFit::Scan);
        assert_eq!(notch_out.len(), 8, "expected 8 lines for 0.5 mm notch, got {notch_out:?}");
        for corner in &notch_corners[..8] {
            assert!(
                notch_out.iter().any(|g| matches!(g, LinkGeom::Line(a, b) if a.dist(*corner) <= 0.01 || b.dist(*corner) <= 0.01)),
                "missing notch corner {corner:?} in {notch_out:?}"
            );
        }
    }

    /// Compares `section(..., shaded_flat = true, scan_fit = true)` directly against the 0.70.0
    /// baseline (`scan_fit = false`) across the full plate/detail/noise/sampling matrix:
    /// corner-only and 1–20 mm meshed walls on 60×40, 150×100 and 300×200 plates with 0.1–2 mm
    /// steps, notches, ribs and rows of teeth across 0.000001–0.005 mm noise (both normal and 3D
    /// noise, at multiple cut fractions), plus a mixed rounded-corner plate with a small notch and
    /// noisy rounded rectangles and slots up to 0.05 mm noise.
    #[test]
    fn scan_section_matches_or_beats_baseline_across_corner_only_meshed_and_curved_matrix() {
        let jitter = |x: f64, y: f64, z: f64, seed: u64| -> f64 {
            let s = seed as f64 * 0.713;
            let h = (x * 12.9898 + y * 78.233 + z * 37.719 + s).det_sin() * 43758.5453;
            2.0 * (h - h.floor()) - 1.0
        };
        let extrude_mesh = |outline: &[([f64; 2], [f64; 2])], height: f64, layers: usize, amp: f64, noise_3d: bool, seed: u64| -> Mesh {
            let n = outline.len();
            let rings = layers + 1;
            let mut positions = Vec::with_capacity(rings * n + 2);
            let mut cx = 0.0;
            let mut cy = 0.0;
            for &(p, _) in outline {
                cx += p[0];
                cy += p[1];
            }
            cx /= n as f64;
            cy /= n as f64;
            for r in 0..rings {
                let z = height * r as f64 / layers as f64;
                for &(p, normal) in outline {
                    if noise_3d {
                        let dx = amp * jitter(p[0], p[1], z, seed);
                        let dy = amp * jitter(p[0], p[1], z, seed + 17);
                        let dz = amp * jitter(p[0], p[1], z, seed + 31);
                        positions.push(Vec3::new(p[0] + dx, p[1] + dy, z + dz));
                    } else {
                        let off = amp * jitter(p[0], p[1], z, seed);
                        positions.push(Vec3::new(p[0] + normal[0] * off, p[1] + normal[1] * off, z));
                    }
                }
            }
            let bottom = (rings * n) as u32;
            let top = bottom + 1;
            positions.push(Vec3::new(cx, cy, 0.0));
            positions.push(Vec3::new(cx, cy, height));
            let mut triangles = Vec::new();
            for r in 0..layers {
                let a = (r * n) as u32;
                let b = ((r + 1) * n) as u32;
                for k in 0..n {
                    let k = k as u32;
                    let j = ((k as usize + 1) % n) as u32;
                    triangles.push([a + k, a + j, b + j]);
                    triangles.push([a + k, b + j, b + k]);
                }
            }
            let top_ring = (layers * n) as u32;
            for k in 0..n {
                let k = k as u32;
                let j = ((k as usize + 1) % n) as u32;
                triangles.push([bottom, j, k]);
                triangles.push([top, top_ring + k, top_ring + j]);
            }
            let mut normals = vec![Vec3::ZERO; positions.len()];
            for &[i0, i1, i2] in &triangles {
                let (a, b, c) = (positions[i0 as usize], positions[i1 as usize], positions[i2 as usize]);
                let fn_ = (b - a).cross(c - a);
                normals[i0 as usize] += fn_;
                normals[i1 as usize] += fn_;
                normals[i2 as usize] += fn_;
            }
            for n_ in &mut normals {
                *n_ = n_.normalized().unwrap_or(Vec3::Z);
            }
            let tri_face = vec![0u32; triangles.len()];
            Mesh { positions, normals, triangles, tri_face, ..Mesh::default() }
        };
        let poly_outline = |corners: &[[f64; 2]], spacing: Option<f64>| -> Vec<([f64; 2], [f64; 2])> {
            let mut out = Vec::new();
            for w in corners.windows(2) {
                let (a, b) = (w[0], w[1]);
                let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                let len = dx.det_hypot(dy);
                let normal = [dy / len, -dx / len];
                let steps = match spacing {
                    None => 1,
                    Some(s) => (len / s).round().max(1.0) as usize,
                };
                for k in 0..steps {
                    let t = k as f64 / steps as f64;
                    out.push(([a[0] + dx * t, a[1] + dy * t], normal));
                }
            }
            out
        };
        let poly_dist = |p: Vec2, corners: &[[f64; 2]]| -> f64 {
            corners
                .windows(2)
                .filter_map(|w| plain_distance(&LinkGeom::Line(Vec2::new(w[0][0], w[0][1]), Vec2::new(w[1][0], w[1][1])), p))
                .fold(f64::INFINITY, f64::min)
        };
        let geom_dist = |p: Vec2, geoms: &[LinkGeom]| -> f64 { geoms.iter().filter_map(|g| plain_distance(g, p)).fold(f64::INFINITY, f64::min) };
        let max_err = |geoms: &[LinkGeom], corners: &[[f64; 2]]| -> f64 {
            let mut worst = 0.0_f64;
            // Forward: sample each fitted curve against nominal outline.
            for g in geoms {
                match *g {
                    LinkGeom::Line(a, b) => {
                        for k in 0..=8 {
                            let q = a.lerp(b, k as f64 / 8.0);
                            worst = worst.max(poly_dist(q, corners));
                        }
                    }
                    LinkGeom::Arc { c, a, b } => {
                        let r = c.dist(a);
                        let s0 = (a - c).angle();
                        let sw = ((b - c).angle() - s0).rem_euclid(std::f64::consts::TAU);
                        for k in 0..=12 {
                            let ang = s0 + sw * k as f64 / 12.0;
                            let q = c + Vec2::new(ang.det_cos(), ang.det_sin()) * r;
                            worst = worst.max(poly_dist(q, corners));
                        }
                    }
                    _ => {}
                }
            }
            // Reverse: check every nominal corner and edge midpoint against fitted curves.
            for w in corners.windows(2) {
                let a = Vec2::new(w[0][0], w[0][1]);
                let b = Vec2::new(w[1][0], w[1][1]);
                worst = worst.max(geom_dist(a, geoms)).max(geom_dist(a.lerp(b, 0.5), geoms));
            }
            worst
        };
        #[derive(Clone, Copy, Debug)]
        enum Detail {
            Step,
            Notch,
            Rib,
            Teeth,
        }
        let make_plate = |w: f64, h: f64, kind: Detail, d: f64| -> Vec<[f64; 2]> {
            match kind {
                Detail::Step => vec![[0., 0.], [w * 0.5, 0.], [w * 0.5, d], [w, d], [w, h], [0., h], [0., 0.]],
                Detail::Notch => {
                    let bw = (w * 0.1).min(20.0);
                    vec![
                        [0., 0.],
                        [w * 0.5 - bw * 0.5, 0.],
                        [w * 0.5 - bw * 0.5, d],
                        [w * 0.5 + bw * 0.5, d],
                        [w * 0.5 + bw * 0.5, 0.],
                        [w, 0.],
                        [w, h],
                        [0., h],
                        [0., 0.],
                    ]
                }
                Detail::Rib => {
                    let bw = (w * 0.1).min(20.0);
                    vec![
                        [0., 0.],
                        [w * 0.5 - bw * 0.5, 0.],
                        [w * 0.5 - bw * 0.5, -d],
                        [w * 0.5 + bw * 0.5, -d],
                        [w * 0.5 + bw * 0.5, 0.],
                        [w, 0.],
                        [w, h],
                        [0., h],
                        [0., 0.],
                    ]
                }
                Detail::Teeth => {
                    let mut c = vec![[0., 0.]];
                    let x0 = w * 0.25;
                    let pitch = (w * 0.5) / 8.0;
                    for k in 0..8 {
                        let xa = x0 + k as f64 * pitch;
                        let xb = xa + pitch * 0.5;
                        c.extend([[xa, 0.], [xa, d], [xb, d], [xb, 0.]]);
                    }
                    c.extend([[w, 0.], [w, h], [0., h], [0., 0.]]);
                    c
                }
            }
        };

        // 1. Maintainer plate matrix: 60×40, 150×100, 300×200 × {step, notch, rib, teeth} ×
        //    depths 0.1..2.0 mm × {corner-only, 2 mm, 10 mm} × noises 1e-6..5e-3 mm (normal + 3D).
        let mut tested = 0usize;
        for &(w, h) in &[(60.0, 40.0), (150.0, 100.0), (300.0, 200.0)] {
            for kind in [Detail::Step, Detail::Notch, Detail::Rib, Detail::Teeth] {
                for &d in &[0.1, 0.3, 0.5, 0.7, 1.0, 2.0] {
                    let corners = make_plate(w, h, kind, d);
                    for &spacing in &[None, Some(2.0), Some(10.0)] {
                        let outline = poly_outline(&corners, spacing);
                        for &amp in &[1e-6, 1e-5, 1e-4, 5e-4, 2e-3, 5e-3] {
                            for &(z_cut, noise_3d) in &[(21.0, false), (20.1, true)] {
                                let mesh = extrude_mesh(&outline, 40.0, 8, amp, noise_3d, tested as u64 + 1);
                                let plane = Plane { origin: Vec3::new(0., 0., z_cut), ..Plane::XY };
                                let base = section(&plane, &mesh, None, true, false);
                                let scan = section(&plane, &mesh, None, true, true);
                                let base_err = max_err(&base, &corners);
                                let scan_err = max_err(&scan, &corners);
                                assert!(
                                    scan_err <= base_err + 0.005,
                                    "regression on {w}x{h} {kind:?} d={d} spacing={spacing:?} amp={amp} z={z_cut} 3d={noise_3d}: scan_err={scan_err:.4} vs base_err={base_err:.4} (scan_n={}, base_n={})",
                                    scan.len(),
                                    base.len()
                                );
                                tested += 1;
                            }
                        }
                    }
                }
            }
        }
        assert!(tested > 2000);

        // 2. Mixed curved + sharp: 200×100 R25 rounded plate with a 0.1 or 0.5 mm notch on a
        //    corner-only straight wall at 0.001–0.005 mm noise must keep the notch.
        for &nd in &[0.1, 0.5] {
            for &amp in &[0.001, 0.005] {
                let mut outline = Vec::new();
                let mut add_seg = |a: [f64; 2], b: [f64; 2]| {
                    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                    let len = dx.det_hypot(dy);
                    outline.push((a, [dy / len, -dx / len]));
                };
                add_seg([25., 0.], [90., 0.]);
                add_seg([90., 0.], [90., nd]);
                add_seg([90., nd], [110., nd]);
                add_seg([110., nd], [110., 0.]);
                add_seg([110., 0.], [175., 0.]);
                let arc = |out: &mut Vec<([f64; 2], [f64; 2])>, c: [f64; 2], from_deg: f64| {
                    for k in 0..12 {
                        let a = (from_deg + 90.0 * k as f64 / 12.0).to_radians();
                        let (ca, sa) = (a.det_cos(), a.det_sin());
                        out.push(([c[0] + 25.0 * ca, c[1] + 25.0 * sa], [ca, sa]));
                    }
                };
                arc(&mut outline, [175., 25.], -90.);
                outline.push(([200., 25.], [1., 0.]));
                arc(&mut outline, [175., 75.], 0.);
                outline.push(([175., 100.], [0., 1.]));
                arc(&mut outline, [25., 75.], 90.);
                outline.push(([0., 75.], [-1., 0.]));
                arc(&mut outline, [25., 25.], 180.);
                let mesh = extrude_mesh(&outline, 40.0, 8, amp, false, 77);
                let plane = Plane { origin: Vec3::new(0., 0., 21.0), ..Plane::XY };
                let scan = section(&plane, &mesh, None, true, true);
                for corner in [[90., 0.], [90., nd], [110., nd], [110., 0.]] {
                    let pt = Vec2::new(corner[0], corner[1]);
                    assert!(geom_dist(pt, &scan) <= 0.02, "mixed rounded+notch lost corner {corner:?} (nd={nd}, amp={amp}) in {scan:?}");
                }
            }
        }

        // 3. Curved outlines (noisy rounded rectangle + noisy slot at 0.01 and 0.05 mm noise,
        //    including fine 0.5 mm sampling) must still fit cleanly into arcs and straight walls.
        for &(step, amp, noise_3d) in &[(2.0, 0.01, false), (2.0, 0.05, false), (2.0, 0.05, true), (0.5, 0.05, false)] {
            let mut slot = Vec::new();
            let straight = |out: &mut Vec<([f64; 2], [f64; 2])>, a: [f64; 2], b: [f64; 2], normal: [f64; 2]| {
                let len = (b[0] - a[0]).det_hypot(b[1] - a[1]);
                let steps = (len / step).round().max(1.0) as usize;
                for k in 0..steps {
                    let t = k as f64 / steps as f64;
                    out.push(([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t], normal));
                }
            };
            let semi = |out: &mut Vec<([f64; 2], [f64; 2])>, c: [f64; 2], r: f64, from_deg: f64| {
                let steps = ((std::f64::consts::PI * r) / step).round().max(16.0) as usize;
                for k in 0..steps {
                    let a = (from_deg + 180.0 * k as f64 / steps as f64).to_radians();
                    let (ca, sa) = (a.det_cos(), a.det_sin());
                    out.push(([c[0] + r * ca, c[1] + r * sa], [ca, sa]));
                }
            };
            straight(&mut slot, [25., 0.], [125., 0.], [0., -1.]);
            semi(&mut slot, [125., 25.], 25.0, -90.);
            straight(&mut slot, [125., 50.], [25., 50.], [0., 1.]);
            semi(&mut slot, [25., 25.], 25.0, 90.);
            let mesh = extrude_mesh(&slot, 40.0, 20, amp, noise_3d, 99);
            let plane = Plane { origin: Vec3::new(0., 0., 21.0), ..Plane::XY };
            let scan = section(&plane, &mesh, None, true, true);
            let lines = scan.iter().filter(|g| matches!(g, LinkGeom::Line(..))).count();
            let arcs = scan.iter().filter(|g| matches!(g, LinkGeom::Arc { .. })).count();
            assert_eq!((lines, arcs, scan.len()), (2, 2, 4), "noisy slot regressed (step={step}, amp={amp}, 3d={noise_3d}): got {scan:?}");
        }
    }
}

#[cfg(test)]
mod projection_cache_tests {
    use super::*;
    use std::collections::BTreeSet;

    thread_local! {
        pub(super) static FAIL_EXACT_SECTION: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    /// A face index the body does not have, among the faces asked for, is left to the display
    /// mesh's section on its own: the box's real faces still come back exact, and the Intersect
    /// is not refused.
    #[test]
    fn a_face_the_body_lacks_falls_back_alone_and_the_others_stay_exact() {
        let mut doc = Document::new("section of a face the body lacks");
        doc.add_feature(box_feature(Vec3::ZERO, "10", "10", "10"), Some("Box")).unwrap();
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let state = model.state();
        let body = state.bodies.first().expect("the box");
        let plane = Plane { origin: Vec3::new(0., 0., 5.), ..Plane::XY };
        let count = u32::try_from(body.body.face_count()).unwrap();
        let faces: Vec<u32> = (0..count).chain([count + 7]).collect();
        let sections = exact_face_sections(body, &plane, &faces).unwrap();
        assert_eq!(sections.len(), faces.len());
        assert!(sections.last().unwrap().is_none(), "the missing face is left to the mesh");
        let cut = sections.iter().take(faces.len() - 1).filter(|s| s.as_ref().is_some_and(|links| !links.is_empty())).count();
        assert_eq!(cut, 4, "the plane at half height cuts the box's four side faces exactly");
    }

    #[test]
    fn single_face_section_fallback_note_reaches_link_refresh() {
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                FAIL_EXACT_SECTION.set(false);
            }
        }
        let mut doc = Document::new("single face section fallback warning");
        doc.add_feature(box_feature(Vec3::ZERO, "10", "10", "10"), Some("Box")).unwrap();
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let state = model.state();
        let source = LinkSource::Face { body: "Body1".into(), at: Vec3::new(0., 5., 5.) };
        let plane = Plane { origin: Vec3::new(0., 0., 5.), ..Plane::XY };
        let values = BTreeMap::new();
        // Reuse the box from the cache-warning test; force section failure independently of
        // kernel algorithms, but let the point pick, triangle cut and refresh run normally.
        FAIL_EXACT_SECTION.set(true);
        let _reset = Reset;
        cache_test_hooks::without_cache(|| {
            let resolved = resolve(&doc, &values, &state, &plane, LinkKind::Intersect, &source).unwrap();
            assert_eq!(resolved.section_mesh_faces, 1);
            let named = resolve_named_face(
                &state,
                &plane,
                LinkKind::Intersect,
                "Body1",
                resolved.face_index.unwrap(),
                Vec3::new(0., 5., 5.),
                &BTreeSet::new(),
                false,
                true,
            )
            .unwrap();
            assert_eq!(named.section_mesh_faces, 1);
            let mut sketch = Sketch::new();
            sketch.add_link(LinkKind::Intersect, source.clone(), &resolved.geom).unwrap();
            let expected = format!(
                "projected {}: 1 faces were cut from the display mesh because their exact section could not be made",
                source.describe_with(&|id| doc.feature_label(id))
            );
            assert_eq!(refresh_links(&doc, &values, &state, &plane, &mut sketch).unwrap(), vec![expected]);
        });
    }

    /// #36558: what the name saved with a curve finds on a 10 mm cube now, for an edge and for the face
    /// of a section. A piece of the top told apart by the front, which still bounds the top, is all of
    /// it now that it is whole; one told apart by a face that is gone may be any part of it. The second
    /// of two edges between the top and the side may be gone, and the one there now the first.
    #[test]
    fn a_saved_curves_name_finds_its_edge_or_face_by_the_faces_it_holds() {
        let mut doc = Document::new("saved names");
        doc.add_feature(box_feature(Vec3::ZERO, "10", "10", "10"), Some("Box")).unwrap();
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let state = model.state();
        let body = state.body("Body1").unwrap();
        let face = |at: Vec3| crate::naming::exact_face_name_at_body(body, at).unwrap();
        let [top, side, front] = [Vec3::new(5., 5., 10.), Vec3::new(10., 5., 5.), Vec3::new(5., 0., 5.)].map(face);
        let edges = crate::naming::edge_name_index(body);
        let edge = edges.names.iter().find(|name| name.contains(&top) && name.contains(&side)).unwrap();
        let one = |name: &str| Some(NameNow::One(name.to_owned()));
        for (kind, saved, now) in [
            (LinkKind::Project, edge.clone(), one(edge)),
            (LinkKind::Project, format!("{top}#[{front}]|{side}"), one(edge)),
            (LinkKind::Project, format!("{top}#[F9:side]|{side}"), Some(NameNow::Pieces(vec![edge.clone()]))),
            (LinkKind::Project, format!("{edge}~2"), Some(NameNow::Pieces(vec![edge.clone()]))),
            (LinkKind::Project, format!("F9:top|{side}"), None),
            (LinkKind::Intersect, top.clone(), one(&top)),
            (LinkKind::Intersect, format!("{top}#[{front}]"), one(&top)),
            (LinkKind::Intersect, "F9:top".to_owned(), None),
        ] {
            let mut sketch = Sketch::new();
            let across = LinkGeom::Line(Vec2::new(0., 0.), Vec2::new(10., 0.));
            let link = sketch.add_link(kind, LinkSource::Body { body: "Body1".into() }, &[across]).unwrap();
            assert_eq!(saved_name_now(&state, sketch.link(&link).unwrap(), &saved), now, "{kind:?}: {saved}");
        }
    }

    #[test]
    fn section_fallback_note_survives_cache_and_reaches_link_refresh() {
        let mut doc = Document::new("section fallback warning");
        doc.add_feature(box_feature(Vec3::ZERO, "10", "10", "10"), Some("Box")).unwrap();
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let state = model.state();
        let source = LinkSource::Body { body: "Body1".into() };
        let plane = Plane { origin: Vec3::new(0., 0., 5.), ..Plane::XY };
        let values = BTreeMap::new();
        let mut resolved = resolve(&doc, &values, &state, &plane, LinkKind::Intersect, &source).unwrap();
        let mut sketch = Sketch::new();
        sketch.add_link(LinkKind::Intersect, source.clone(), &resolved.geom).unwrap();
        assert!(refresh_links(&doc, &values, &state, &plane, &mut sketch).unwrap().is_empty());

        // Supply the diagnostic independently of kernel failure modes. The geometry stays exact;
        // this tests the note's cache and refresh plumbing without a fragile failing surface.
        resolved.section_mesh_faces = 2;
        let skip = BTreeSet::new();
        let lookup = cache_lookup(&state, &plane, LinkKind::Intersect, false, false, &source, &skip, [None; 2]).unwrap();
        cache_insert(&lookup, resolved);
        let expected = format!(
            "projected {}: 2 faces were cut from the display mesh because their exact section could not be made",
            source.describe_with(&|id| doc.feature_label(id))
        );
        for _ in 0..2 {
            assert_eq!(refresh_links(&doc, &values, &state, &plane, &mut sketch).unwrap(), vec![expected.clone()]);
        }
    }

    #[test]
    fn exact_sections_and_iso_curves_ignore_reference_tessellation() {
        let body = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap();
        let doc = Document::new("exact sections");
        let mut previous = None;
        for chord in [0.5, 0.01] {
            let mut mesh = body.mesh(&solidcraft_kernel::MeshTolerance { chord, angle: None }).unwrap();
            // Rotating this round body's reference sampling preserves its exact surface but
            // puts (10,0,10) between facets, so snapping to a chord changes the old iso line.
            let rotate = |p: Vec3| Vec3::new(0.6 * p.x - 0.8 * p.y, 0.8 * p.x + 0.6 * p.y, p.z);
            mesh.positions.iter_mut().for_each(|p| *p = rotate(*p));
            mesh.normals.iter_mut().for_each(|p| *p = rotate(*p));
            mesh.edges.iter_mut().flatten().for_each(|p| *p = rotate(*p));
            let model = crate::ModelBody::new("B".into(), body.clone(), 1).with_reference_mesh_for_test(mesh);
            // On y = 6, x² + 6² = 10² gives x = ±8 exactly; caps give z = 0,20.
            let plane = Plane { origin: Vec3::new(0., 6., 0.), x: Vec3::X, y: Vec3::Z };
            let (cut, fallback_faces) = body_section(&model, &plane, || model.mesh(), true).unwrap();
            assert_eq!(fallback_faces, 0);
            let mut ends = Vec::new();
            for piece in &cut {
                let LinkGeom::Line(a, b) = piece else { panic!("{cut:?}") };
                ends.extend([*a, *b]);
            }
            assert_eq!(ends.len(), 8);
            for end in ends {
                // Exact up to rounding; a chord of the finer mesh would be off by up to 0.01.
                assert!((end.x.abs() - 8.0).abs() < 1e-12, "{end:?}");
                assert!(((end.y - 10.0).abs() - 10.0).abs() < 1e-12, "{end:?}");
            }
            let mut state = crate::ModelState::default();
            state.bodies.push(model);
            let src = LinkSource::Iso { body: "B".into(), at: Vec3::new(10., 0., 10.), dir: "v".into() };
            let iso = resolve_uncached(
                &doc,
                &BTreeMap::new(),
                &state,
                &Plane::XY,
                LinkKind::Include,
                &src,
                None,
                &BTreeSet::new(),
                true,
                false,
                false,
                [None; 2],
            )
            .unwrap();
            // Angular parameter zero: the exact generator is (10,0,z), 0 ≤ z ≤ 20.
            assert_eq!(iso.wires.len(), 1);
            let wire = &iso.wires[0];
            let mut ends = [*wire.first().unwrap(), *wire.last().unwrap()];
            ends.sort_by(|a, b| a.z.total_cmp(&b.z));
            for (end, z) in ends.iter().zip([0.0, 20.0]) {
                assert!((*end - Vec3::new(10., 0., z)).len() < 1e-12, "{ends:?}");
            }
            if let Some(old) = previous {
                assert_resolved_bit_identical(&old, &iso);
            }
            previous = Some(iso);
        }
    }

    fn vec2_bits(v: Vec2) -> [u64; 2] {
        [v.x.to_bits(), v.y.to_bits()]
    }

    fn assert_geom_bit_identical(a: &LinkGeom, b: &LinkGeom) {
        match (a, b) {
            (LinkGeom::Point(pa), LinkGeom::Point(pb)) => assert_eq!(vec2_bits(*pa), vec2_bits(*pb)),
            (LinkGeom::Line(a0, a1), LinkGeom::Line(b0, b1)) => {
                assert_eq!(vec2_bits(*a0), vec2_bits(*b0));
                assert_eq!(vec2_bits(*a1), vec2_bits(*b1));
            }
            (LinkGeom::Circle(ca, ra), LinkGeom::Circle(cb, rb)) => {
                assert_eq!(vec2_bits(*ca), vec2_bits(*cb));
                assert_eq!(ra.to_bits(), rb.to_bits());
            }
            (LinkGeom::Arc { c: ca, a: aa, b: ba }, LinkGeom::Arc { c: cb, a: ab, b: bb }) => {
                assert_eq!(vec2_bits(*ca), vec2_bits(*cb));
                assert_eq!(vec2_bits(*aa), vec2_bits(*ab));
                assert_eq!(vec2_bits(*ba), vec2_bits(*bb));
            }
            (LinkGeom::Conic { a: aa, apex: pa, b: ba, rho: ra }, LinkGeom::Conic { a: ab, apex: pb, b: bb, rho: rb }) => {
                assert_eq!(vec2_bits(*aa), vec2_bits(*ab));
                assert_eq!(vec2_bits(*pa), vec2_bits(*pb));
                assert_eq!(vec2_bits(*ba), vec2_bits(*bb));
                assert_eq!(ra.to_bits(), rb.to_bits());
            }
            (LinkGeom::Ellipse { c: ca, major: ma, minor: ra }, LinkGeom::Ellipse { c: cb, major: mb, minor: rb }) => {
                assert_eq!(vec2_bits(*ca), vec2_bits(*cb));
                assert_eq!(vec2_bits(*ma), vec2_bits(*mb));
                assert_eq!(ra.to_bits(), rb.to_bits());
            }
            (
                LinkGeom::Spline { pts: pa, control: ca, degree: da, periodic: pera, nurbs: na },
                LinkGeom::Spline { pts: pb, control: cb, degree: db, periodic: perb, nurbs: nb },
            ) => {
                assert_eq!(pa.iter().copied().map(vec2_bits).collect::<Vec<_>>(), pb.iter().copied().map(vec2_bits).collect::<Vec<_>>());
                assert_eq!((ca, da, pera), (cb, db, perb));
                match (na, nb) {
                    (Some(a), Some(b)) => {
                        assert_eq!(a.knots.iter().map(|v| v.to_bits()).collect::<Vec<_>>(), b.knots.iter().map(|v| v.to_bits()).collect::<Vec<_>>());
                        assert_eq!(
                            a.weights.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                            b.weights.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
                        );
                    }
                    (None, None) => {}
                    _ => panic!("nurbs mismatch: {na:?} vs {nb:?}"),
                }
            }
            _ => panic!("LinkGeom variant mismatch: {a:?} vs {b:?}"),
        }
    }

    fn assert_resolved_bit_identical(a: &Resolved, b: &Resolved) {
        assert_eq!(a.geom.len(), b.geom.len(), "geom len mismatch");
        for (ga, gb) in a.geom.iter().zip(&b.geom) {
            assert_geom_bit_identical(ga, gb);
        }
        assert_eq!(a.wires.len(), b.wires.len(), "wires len mismatch");
        for (wa, wb) in a.wires.iter().zip(&b.wires) {
            assert_eq!(wa.iter().copied().map(vec3_bits).collect::<Vec<_>>(), wb.iter().copied().map(vec3_bits).collect::<Vec<_>>());
        }
        assert_eq!(format!("{:?}", a.exact), format!("{:?}", b.exact));
        assert_eq!(format!("{:?}", a.source), format!("{:?}", b.source));
        assert_eq!(a.moved, b.moved);
        assert_eq!(a.face_index, b.face_index);
        assert_eq!(a.edge_index, b.edge_index);
        assert_eq!(a.vertex_index, b.vertex_index);
        assert_eq!(a.edge_names, b.edge_names);
    }

    fn box_feature(corner: Vec3, length: &str, width: &str, height: &str) -> crate::FeatureKind {
        crate::FeatureKind::Box {
            corner: crate::point_expr(corner),
            length: length.into(),
            width: width.into(),
            height: height.into(),
            operation: crate::Operation::NewBody,
            centred: false,
            turn: None,
        }
    }

    #[test]
    fn projection_cache_leaves_unrelated_bodies_unmeshed_and_reuses_across_sketch_edits() {
        let mut doc = Document::new("multi-body projection cache");
        let mut first_feature = 0;
        for i in 0..40 {
            let id = doc.add_feature(box_feature(Vec3::new(i as f64 * 25.0, 0.0, 0.0), "10", "10", "10"), Some(&format!("Box{}", i + 1))).unwrap();
            if i == 0 {
                first_feature = id;
            }
        }
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let initial = model.state();
        assert_eq!(initial.bodies.len(), 40);
        assert!(initial.bodies.iter().all(|b| b.cached_mesh().is_none()), "bodies should start unmeshed before projection");
        let target_name = initial.bodies.iter().find(|b| b.feature == first_feature).unwrap().name.clone();
        assert_eq!(target_name, "Body1");

        let edge_src = LinkSource::Edge { body: target_name.clone(), at: Vec3::new(5.0, 0.0, 10.0) };
        let face_src = LinkSource::Face { body: target_name.clone(), at: Vec3::new(5.0, 5.0, 10.0) };
        let body_src = LinkSource::Body { body: target_name.clone() };
        let vals = BTreeMap::new();
        let edge_res = resolve(&doc, &vals, &initial, &Plane::XY, LinkKind::Project, &edge_src).unwrap();
        let face_res = resolve(&doc, &vals, &initial, &Plane::XY, LinkKind::Project, &face_src).unwrap();
        let body_res = resolve(&doc, &vals, &initial, &Plane::XY, LinkKind::Project, &body_src).unwrap();

        let target_body = initial.body(&target_name).unwrap();
        let edge_name = resolved_edge_name(&initial, &edge_res).expect("box edge should have a persistent name");
        let face_name = crate::naming::face_names(target_body).get(face_res.face_index.unwrap()).cloned().unwrap();

        let mut sketch = Sketch::new();
        sketch.add_link(LinkKind::Project, edge_res.source.clone(), &edge_res.geom).unwrap();
        sketch.add_link(LinkKind::Project, edge_res.source.clone(), &edge_res.geom).unwrap();
        sketch.links[1].edge_name = Some(edge_name);
        sketch.add_link(LinkKind::Project, face_res.source.clone(), &face_res.geom).unwrap();
        sketch.add_link(LinkKind::Project, face_res.source.clone(), &face_res.geom).unwrap();
        sketch.links[3].face_name = Some(face_name);
        sketch.add_link(LinkKind::Project, body_res.source.clone(), &body_res.geom).unwrap();

        let sketch_id = doc.add_feature(crate::FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch }, Some("Proj")).unwrap();
        model.evaluate(&doc);
        assert!(model.result(sketch_id).and_then(|r| r.error.as_deref()).is_none(), "{:?}", model.result(sketch_id));
        for body in model.state().bodies.iter().filter(|b| b.name != target_name) {
            assert!(body.cached_mesh().is_none(), "unrelated body {} must remain unmeshed after projection", body.name);
        }

        // Repeated edits to the sketch must hit the projection cache with zero misses and keep
        // every unrelated body unmeshed.
        for edit in 0..3 {
            let crate::FeatureKind::Sketch { sketch, .. } = &mut doc.feature_mut(sketch_id).unwrap().kind else {
                panic!("sketch feature");
            };
            let y = 20.0 + edit as f64 * 5.0;
            let p0 = sketch.add_point(Vec2::new(0.0, y), None).unwrap();
            let p1 = sketch.add_point(Vec2::new(10.0, y), None).unwrap();
            sketch.add_line_pts(p0, p1, None).unwrap();

            let ((), hits, misses) = cache_test_hooks::counted(|| model.evaluate(&doc));
            assert!(model.result(sketch_id).and_then(|r| r.error.as_deref()).is_none(), "{:?}", model.result(sketch_id));
            assert_eq!(misses, 0, "edit {edit}: expected zero projection cache misses, got hits={hits} misses={misses}");
            assert!(hits >= 5, "edit {edit}: expected all 5 links to hit projection cache, got hits={hits}");
            for body in model.state().bodies.iter().filter(|b| b.name != target_name) {
                assert!(body.cached_mesh().is_none(), "edit {edit}: unrelated body {} was unexpectedly meshed", body.name);
            }
        }
    }

    #[test]
    fn projection_cache_handles_over_64_links_named_and_auto_face_with_exact_results_and_invalidation() {
        let mut doc = Document::new("projection cache capacity and invalidation");
        let box_id = doc.add_feature(box_feature(Vec3::ZERO, "10", "10", "10"), Some("Box1")).unwrap();
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let state = model.state();
        let body = state.body("Body1").unwrap();
        let top_face = (0..body.body.face_count()).find(|&i| body.body.face_plane(i).is_some_and(|p| p.normal().z > 0.9)).unwrap();
        let picked = body.body.face_plane(top_face).unwrap();
        let anchor = doc.capture_face_anchor(body, top_face, &picked, &[], 0, &[]).unwrap();

        let vals = BTreeMap::new();
        let empty_skip = BTreeSet::new();
        let face_edges = projection_face_edges(body, &body.mesh(), u32::try_from(top_face).unwrap(), &Plane::XY).unwrap();
        let omitted_one = BTreeSet::from([face_edges[0]]);
        let edge_at = Vec3::new(5.0, 0.0, 10.0);
        let face_at = Vec3::new(5.0, 5.0, 10.0);
        let vertex_at = Vec3::new(10.0, 10.0, 10.0);
        let named_edge_idx = nearest_edge(&body.mesh(), edge_at).unwrap().0;

        let link_queries: Vec<(Plane, LinkKind, LinkSource)> = (0..70)
            .map(|i| {
                let plane = Plane::XY.offset(i as f64 * 0.25);
                let (kind, src) = match i % 4 {
                    0 => (LinkKind::Project, LinkSource::Edge { body: "Body1".into(), at: edge_at }),
                    1 => (LinkKind::Project, LinkSource::Face { body: "Body1".into(), at: face_at }),
                    2 => (LinkKind::Project, LinkSource::Body { body: "Body1".into() }),
                    _ => (LinkKind::Project, LinkSource::Vertex { body: "Body1".into(), at: vertex_at }),
                };
                (plane, kind, src)
            })
            .collect();

        let run_all = |st: &ModelState| -> Vec<Resolved> {
            let mut out = Vec::with_capacity(link_queries.len() + 4);
            for (plane, kind, src) in &link_queries {
                out.push(resolve_omitting(&doc, &vals, st, plane, *kind, src, None, &empty_skip).unwrap());
            }
            out.push(resolve_named_edge(st, &Plane::XY, LinkKind::Project, "Body1", named_edge_idx, edge_at, false).unwrap());
            out.push(resolve_named_face(st, &Plane::XY, LinkKind::Project, "Body1", top_face, face_at, &empty_skip, false, true).unwrap());
            out.push(resolve_named_face(st, &Plane::XY, LinkKind::Project, "Body1", top_face, face_at, &omitted_one, false, true).unwrap());
            out.push(resolve_anchored_face(&doc, st, &picked, LinkKind::Project, &anchor).unwrap());
            out
        };

        // Pass 1: prime >64 distinct entries (74 total: 70 link sources + named edge + 2 named faces + anchored auto_face).
        let (cold, cold_hits, cold_misses) = cache_test_hooks::counted(|| run_all(&state));
        assert_eq!((cold_hits, cold_misses), (0, 74));

        // Pass 2: every entry (>64!) must hit without thrashing.
        let (warm, warm_hits, warm_misses) = cache_test_hooks::counted(|| run_all(&state));
        assert_eq!((warm_hits, warm_misses), (74, 0));

        // Pass 3: compare cached output bit-for-bit against uncached resolution (bypassing cache).
        let uncached = cache_test_hooks::without_cache(|| run_all(&state));
        assert_eq!(cold.len(), warm.len());
        assert_eq!(warm.len(), uncached.len());
        for (idx, ((c, w), u)) in cold.iter().zip(&warm).zip(&uncached).enumerate() {
            assert_resolved_bit_identical(c, w);
            assert_resolved_bit_identical(w, u);
            assert!(!u.geom.is_empty(), "query {idx} produced empty geometry");
        }

        // Pass 4: auto_face sketch attached to the anchored face reuses cache across sketch edits.
        let anchored_res = warm.last().unwrap();
        let mut auto_sketch = Sketch::new();
        auto_sketch.add_link(LinkKind::Project, anchored_res.source.clone(), &anchored_res.geom).unwrap();
        auto_sketch.links[0].face_name = Some(anchor.target.name.clone());
        auto_sketch.links[0].auto_face = true;
        let auto_sketch_id = doc
            .add_feature(
                crate::FeatureKind::Sketch {
                    plane: PlaneRef::Face { plane: picked, at: picked.origin, name: None, anchor: Some(Box::new(anchor.clone())), centred: false },
                    sketch: auto_sketch,
                },
                Some("AutoFaceSketch"),
            )
            .unwrap();
        model.evaluate(&doc);
        assert!(model.result(auto_sketch_id).and_then(|r| r.error.as_deref()).is_none(), "{:?}", model.result(auto_sketch_id));
        {
            let crate::FeatureKind::Sketch { sketch, .. } = &mut doc.feature_mut(auto_sketch_id).unwrap().kind else {
                panic!("auto_face sketch feature");
            };
            let p0 = sketch.add_point(Vec2::new(2.0, 2.0), None).unwrap();
            let p1 = sketch.add_point(Vec2::new(4.0, 4.0), None).unwrap();
            sketch.add_line_pts(p0, p1, None).unwrap();
        }
        let ((), auto_hits, auto_misses) = cache_test_hooks::counted(|| model.evaluate(&doc));
        assert!(model.result(auto_sketch_id).and_then(|r| r.error.as_deref()).is_none(), "{:?}", model.result(auto_sketch_id));
        assert_eq!(auto_misses, 0, "auto_face sketch edit must not miss projection cache");
        assert!(auto_hits >= 1, "auto_face sketch edit must hit projection cache");

        // Pass 5: mutating the upstream body invalidates cached projections and returns updated geometry.
        {
            let crate::FeatureKind::Box { length, .. } = &mut doc.feature_mut(box_id).unwrap().kind else {
                panic!("box feature");
            };
            *length = "25".into();
        }
        let ((), eval_hits, eval_misses) = cache_test_hooks::counted(|| model.evaluate(&doc));
        assert!(model.result(auto_sketch_id).and_then(|r| r.error.as_deref()).is_none(), "{:?}", model.result(auto_sketch_id));
        assert_eq!(eval_hits, 0, "mutated upstream body must invalidate auto_face sketch cache");
        assert!(eval_misses >= 1, "mutated upstream body must re-resolve auto_face sketch");

        let updated = model.state();
        let updated_body = updated.body("Body1").unwrap();
        let updated_top = (0..updated_body.body.face_count()).find(|&i| updated_body.body.face_plane(i).is_some_and(|p| p.normal().z > 0.9)).unwrap();
        let updated_edge = nearest_edge(&updated_body.mesh(), edge_at).unwrap().0;

        let ((edge2, face2, named_edge2, named_face2, face_indices2), inv_hits, inv_misses) = cache_test_hooks::counted(|| {
            (
                resolve(&doc, &vals, &updated, &Plane::XY, LinkKind::Project, &LinkSource::Edge { body: "Body1".into(), at: edge_at }).unwrap(),
                resolve(&doc, &vals, &updated, &Plane::XY, LinkKind::Project, &LinkSource::Face { body: "Body1".into(), at: face_at }).unwrap(),
                resolve_named_edge(&updated, &Plane::XY, LinkKind::Project, "Body1", updated_edge, edge_at, false).unwrap(),
                resolve_named_face(&updated, &Plane::XY, LinkKind::Project, "Body1", updated_top, face_at, &empty_skip, false, true).unwrap(),
                resolve_face_indices(&updated, &Plane::XY, LinkKind::Project, "Body1", &[updated_top], &empty_skip, None, false).unwrap(),
            )
        });
        assert_eq!((inv_hits, inv_misses), (0, 5), "upstream body change must invalidate all 5 cached entries");
        let anchored2 = resolve_anchored_face(&doc, &updated, &picked, LinkKind::Project, &anchor).unwrap();

        let span = |r: &Resolved| -> f64 {
            let (mut min_x, mut max_x, mut min_y, mut max_y) = (f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY);
            for p in r.geom.iter().flat_map(|g| match g {
                LinkGeom::Point(p) => vec![*p],
                LinkGeom::Line(a, b) => vec![*a, *b],
                LinkGeom::Arc { a, b, .. } => vec![*a, *b],
                _ => Vec::new(),
            }) {
                min_x = min_x.min(p.x);
                max_x = max_x.max(p.x);
                min_y = min_y.min(p.y);
                max_y = max_y.max(p.y);
            }
            (max_x - min_x).max(max_y - min_y)
        };
        assert!((span(&face2) - 25.0).abs() < 1e-6, "updated face projection must reflect length=25: {:?}", face2.geom);
        assert!((span(&named_face2) - 25.0).abs() < 1e-6, "updated named face must reflect length=25: {:?}", named_face2.geom);
        assert!((span(&edge2) - 25.0).abs() < 1e-6, "updated edge projection must reflect length=25: {:?}", edge2.geom);
        assert!((span(&named_edge2) - 25.0).abs() < 1e-6, "updated named edge must reflect length=25: {:?}", named_edge2.geom);
        assert!((span(&face_indices2) - 25.0).abs() < 1e-6, "updated face_indices must reflect length=25: {:?}", face_indices2.geom);
        assert!((span(&anchored2) - 25.0).abs() < 1e-6, "updated anchored face must reflect length=25: {:?}", anchored2.geom);

        let uncached_updated = cache_test_hooks::without_cache(|| {
            (
                resolve(&doc, &vals, &updated, &Plane::XY, LinkKind::Project, &LinkSource::Edge { body: "Body1".into(), at: edge_at }).unwrap(),
                resolve(&doc, &vals, &updated, &Plane::XY, LinkKind::Project, &LinkSource::Face { body: "Body1".into(), at: face_at }).unwrap(),
                resolve_named_edge(&updated, &Plane::XY, LinkKind::Project, "Body1", updated_edge, edge_at, false).unwrap(),
                resolve_named_face(&updated, &Plane::XY, LinkKind::Project, "Body1", updated_top, face_at, &empty_skip, false, true).unwrap(),
                resolve_face_indices(&updated, &Plane::XY, LinkKind::Project, "Body1", &[updated_top], &empty_skip, None, false).unwrap(),
                resolve_anchored_face(&doc, &updated, &picked, LinkKind::Project, &anchor).unwrap(),
            )
        });
        assert_resolved_bit_identical(&edge2, &uncached_updated.0);
        assert_resolved_bit_identical(&face2, &uncached_updated.1);
        assert_resolved_bit_identical(&named_edge2, &uncached_updated.2);
        assert_resolved_bit_identical(&named_face2, &uncached_updated.3);
        assert_resolved_bit_identical(&face_indices2, &uncached_updated.4);
        assert_resolved_bit_identical(&anchored2, &uncached_updated.5);
    }

    #[test]
    fn curved_body_and_face_silhouette_projections_are_deterministic() {
        let mut doc = Document::new("deterministic silhouette projections");
        doc.add_feature(
            crate::FeatureKind::Cylinder {
                base: crate::point_expr(Vec3::ZERO),
                axis: crate::dir_expr(Vec3::X),
                radius: "5".into(),
                height: "20".into(),
                operation: crate::Operation::NewBody,
                references: Vec::new(),
            },
            Some("Cyl1"),
        )
        .unwrap();
        doc.add_feature(
            crate::FeatureKind::Sphere {
                center: crate::point_expr(Vec3::new(10.0, 0.0, 0.0)),
                radius: "7".into(),
                operation: crate::Operation::Join,
            },
            Some("BossSphere"),
        )
        .unwrap();
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let state = model.state();
        let body = state.body("Body1").unwrap();
        let vals = BTreeMap::new();
        let cyl_face_at = Vec3::new(1.0, 0.0, 5.0);
        let body_src = LinkSource::Body { body: "Body1".into() };
        let face_src = LinkSource::Face { body: "Body1".into(), at: cyl_face_at };

        let first = cache_test_hooks::without_cache(|| {
            (
                resolve(&doc, &vals, &state, &Plane::XY, LinkKind::Project, &body_src).unwrap(),
                resolve(&doc, &vals, &state, &Plane::XY, LinkKind::Project, &face_src).unwrap(),
            )
        });
        let second = cache_test_hooks::without_cache(|| {
            (
                resolve(&doc, &vals, &state, &Plane::XY, LinkKind::Project, &body_src).unwrap(),
                resolve(&doc, &vals, &state, &Plane::XY, LinkKind::Project, &face_src).unwrap(),
            )
        });
        assert!(!first.0.geom.is_empty());
        assert!(!first.1.geom.is_empty());
        assert_resolved_bit_identical(&first.0, &second.0);
        assert_resolved_bit_identical(&first.1, &second.1);
        assert!(body.body.outline_prepared().is_some());
    }

    /// The side of a cylinder seen across its axis is closed with its silhouettes, and only that
    /// face is prepared for them, not the body's other faces (#43737).
    #[test]
    fn a_curved_face_projected_alone_leaves_the_bodys_other_faces_unprepared() {
        let mut doc = Document::new("one curved face");
        doc.add_feature(
            crate::FeatureKind::Cylinder {
                base: crate::point_expr(Vec3::ZERO),
                axis: crate::dir_expr(Vec3::X),
                radius: "5".into(),
                height: "20".into(),
                operation: crate::Operation::NewBody,
                references: Vec::new(),
            },
            None,
        )
        .unwrap();
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let state = model.state();
        let body = &state.body("Body1").unwrap().body;
        let side = LinkSource::Face { body: "Body1".into(), at: Vec3::new(10.0, 0.0, 5.0) };
        let outline = cache_test_hooks::without_cache(|| resolve(&doc, &BTreeMap::new(), &state, &Plane::XY, LinkKind::Project, &side).unwrap());
        assert_eq!(outline.geom.len(), 4, "two rims and two silhouettes: {:?}", outline.geom);
        let curved: Vec<usize> = (0..body.face_count()).filter(|&f| body.planar_face(f).is_none()).collect();
        let [face] = curved.as_slice() else { panic!("{curved:?}") };
        let prepared = body.outline_prepared_for(*face).unwrap();
        assert_eq!((0..body.face_count()).filter(|&f| prepared.prepared_face(f)).collect::<Vec<_>>(), curved);
    }

    /// The walls of a stepped shaft projected one after the other: the body keeps the walls
    /// prepared before, and each is still given its own two silhouettes only (#45476).
    #[test]
    fn a_curved_face_is_given_no_silhouettes_of_the_faces_projected_before_it() {
        let mut doc = Document::new("stepped shaft");
        for (step, radius) in ["5", "4", "3"].into_iter().enumerate() {
            doc.add_feature(
                crate::FeatureKind::Cylinder {
                    base: crate::point_expr(Vec3::ZERO),
                    axis: crate::dir_expr(Vec3::X),
                    radius: radius.into(),
                    height: (20 * (step + 1)).to_string().into(),
                    operation: if step == 0 { crate::Operation::NewBody } else { crate::Operation::Join },
                    references: Vec::new(),
                },
                None,
            )
            .unwrap();
        }
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let state = model.state();
        for at in [Vec3::new(10.0, 0.0, 5.0), Vec3::new(30.0, 0.0, 4.0), Vec3::new(50.0, 0.0, 3.0)] {
            let wall = LinkSource::Face { body: "Body1".into(), at };
            let project = || resolve(&doc, &BTreeMap::new(), &state, &Plane::XY, LinkKind::Project, &wall).unwrap();
            let (outline, given) = cache_test_hooks::wall_silhouettes(|| cache_test_hooks::without_cache(project));
            assert_eq!(outline.geom.len(), 4, "two rims and two silhouettes at {at:?}: {:?}", outline.geom);
            assert_eq!(given, 2, "silhouettes for the wall at {at:?}");
        }
    }

    /// A body whose outline is left to the mesh for a free-form silhouette the kernel can only
    /// trace is found out before the stretches of its edges are traced: they took seconds on an
    /// imported part and were thrown away (#27809). A body that gets the exact outline has them
    /// traced once, as before.
    #[test]
    fn a_body_left_to_the_mesh_for_a_traced_freeform_silhouette_has_no_edge_stretches_traced() {
        use solidcraft_sketch::CurveKind;
        // A parabolic arch over the X axis (a conic of rho 0.5 from (-5, 0) over (0, 10) to (5, 0),
        // closed by a line), extruded 20 along Z: its curved wall is no cylinder.
        let mut doc = Document::new("arch");
        let mut sketch = solidcraft_sketch::Sketch::new();
        let a = sketch.add_point(Vec2::new(-5.0, 0.0), None).unwrap();
        let b = sketch.add_point(Vec2::new(5.0, 0.0), None).unwrap();
        let apex = sketch.add_point(Vec2::new(0.0, 10.0), None).unwrap();
        sketch.add_curve(CurveKind::Conic { a, b, apex, rho: 0.5 }, None).unwrap();
        sketch.add_line_pts(b, a, None).unwrap();
        let sk = doc.add_feature(crate::FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch }, None).unwrap();
        doc.add_feature(
            crate::FeatureKind::Extrude {
                thin: None,
                sketch: crate::SketchId(sk),
                profiles: crate::ProfileSel::All,
                extent: serde_json::from_value(serde_json::json!({"distance": "20"})).unwrap(),
                operation: crate::Operation::NewBody,
                targets: vec![],
                target_features: vec![],
            },
            Some("Arch"),
        )
        .unwrap();
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let state = model.state();
        let body = state.body("Body1").unwrap();

        // Seen along X the wall turns away at the arch's top, inside the face: a silhouette the
        // kernel traces, so the outline is the mesh's, and no edge was traced for it.
        let (side, traced) = cache_test_hooks::stretches_traced(|| exact_silhouette_traced(body, &Plane::YZ));
        assert!(side.is_none(), "the arch seen from the side takes the mesh's outline");
        assert_eq!(traced, 0, "stretches traced for an outline the body does not get");

        // Seen along Z, its extrusion, the wall is edge-on all over: the exact outline.
        let (along, traced) = cache_test_hooks::stretches_traced(|| exact_silhouette_traced(body, &Plane::XY));
        assert!(along.is_some_and(|g| !g.is_empty()), "the arch seen along its extrusion has an exact outline");
        assert_eq!(traced, 1);
    }

    /// A body, the plane it is seen from, and its outline as worked out by hand.
    #[cfg(feature = "solidcore")]
    struct Outlined {
        what: &'static str,
        body: crate::kernel::Body,
        plane: Plane,
        /// Where two of the outline's curves meet at an angle.
        corners: Vec<[f64; 2]>,
        /// Halves of ellipses 5 across and 4 up and down, each by the height of its centre and `1.0` for
        /// the half above it, `-1.0` for the one below: a rim of radius 5 seen at a slant.
        rims: Vec<[f64; 2]>,
    }

    #[cfg(feature = "solidcore")]
    fn outlined_bodies() -> Vec<Outlined> {
        use crate::kernel::{BoolOp, boolean, box_solid, cylinder, extrude, revolve};
        use cad_values::{Loop2, Region2};
        let at = Vec2::new;
        // Looked at against (0, 0.6, 0.8).
        let slant = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::new(0.0, 0.8, -0.6) };
        // The same, turned about Z: its x is no quarter turn from a rim's start, where a circle by its
        // angle and the same circle as a rational spline are at one parameter.
        let turned = Plane { origin: Vec3::ZERO, x: Vec3::new(0.6, 0.8, 0.0), y: Vec3::new(-0.64, 0.48, -0.6) };
        // The corners at `x` either side of the middle, at each height.
        let pairs = |at: &[(f64, f64)]| at.iter().flat_map(|&(x, y)| [[x, y], [-x, y]]).collect::<Vec<_>>();
        let case = |what, body: &crate::kernel::Body, plane, corners: &[(f64, f64)], rims: &[[f64; 2]]| Outlined {
            what,
            body: body.clone(),
            plane,
            corners: pairs(corners),
            rims: rims.to_vec(),
        };
        let arch = Loop2 {
            segs: vec![
                Seg2::Cubic { p0: at(5.0, 0.0), p1: at(4.0, 9.0), p2: at(-7.0, 12.0), p3: at(-5.0, 0.0) },
                Seg2::Line { a: at(-5.0, 0.0), b: at(5.0, 0.0) },
            ],
        };
        let arch = extrude(&Plane::XY, &[Region2 { outer: arch, holes: Vec::new() }], 0.0, 20.0).unwrap().remove(0);
        let vase = Loop2 {
            segs: vec![
                Seg2::Line { a: at(0.0, 0.0), b: at(5.0, 0.0) },
                Seg2::Cubic { p0: at(5.0, 0.0), p1: at(9.0, 5.0), p2: at(2.0, 10.0), p3: at(6.0, 15.0) },
                Seg2::Line { a: at(6.0, 15.0), b: at(0.0, 15.0) },
                Seg2::Line { a: at(0.0, 15.0), b: at(0.0, 0.0) },
            ],
        };
        let vase = revolve(&Plane::XZ, &[Region2 { outer: vase, holes: Vec::new() }], Vec2::ZERO, Vec2::Y, std::f64::consts::TAU).unwrap().remove(0);
        let shaft = cylinder(Vec3::ZERO, Vec3::Z, 5.0, 20.0).unwrap();
        let block = box_solid(Vec3::new(-10.0, -10.0, 0.0), Vec3::new(10.0, 10.0, 20.0)).unwrap();
        let bored = boolean(&block, &cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, 5.0, 22.0).unwrap(), BoolOp::Cut).unwrap().unwrap();
        vec![
            // Its top and the face towards +Y are seen, one above the other and as wide: a rectangle.
            case("a block at a slant", &block, slant, &[(10.0, 8.0), (10.0, -20.0)], &[]),
            // Two sides, the far half of the top rim and the near half of the bottom one.
            case("a shaft at a slant", &shaft, slant, &[(5.0, 0.0), (5.0, -12.0)], &[[0.0, 1.0], [-12.0, -1.0]]),
            case("a shaft at a turned slant", &shaft, turned, &[(5.0, 0.0), (5.0, -12.0)], &[[0.0, 1.0], [-12.0, -1.0]]),
            case("a shaft from its side", &shaft, Plane::XZ, &[(5.0, 0.0), (5.0, -20.0)], &[]),
            // A circle, which has no ends.
            case("a shaft from its end", &shaft, Plane::XY, &[], &[]),
            // A bore's wall faces its axis, so it has the other half of each rim.
            case("a bored block at a slant", &bored, slant, &[(10.0, 8.0), (10.0, -20.0), (5.0, 0.0), (5.0, -12.0)], &[[0.0, -1.0], [-12.0, 1.0]]),
            // Its curved wall runs along the view: only the cubic and the line are left.
            case("an arch along its extrusion", &arch, Plane::XY, &[(5.0, 0.0)], &[]),
            // Seen from the plane its profile is in: its two ends, and the profile on either side.
            case("a turned spline from its side", &vase, Plane::XZ, &[(5.0, 0.0), (6.0, 15.0)], &[]),
        ]
    }

    /// A whole body's exact outline, traced afresh.
    #[cfg(feature = "solidcore")]
    fn outline_of(body: &crate::kernel::Body, plane: &Plane) -> Option<Vec<LinkGeom>> {
        exact_silhouette_traced(&crate::ModelBody::new("Part".into(), body.clone(), 1), plane)
    }

    /// `outline` is closed, has every corner worked out by hand and no other, and where a curve ends
    /// elsewhere (a half ellipse is several conics) it is on one of the rims.
    #[cfg(feature = "solidcore")]
    fn assert_outline(of: &Outlined, outline: &[LinkGeom]) {
        const NEAR: f64 = 1e-6;
        let what = of.what;
        if of.corners.is_empty() {
            let round = matches!(outline, [LinkGeom::Circle(c, r)] if [c.x, c.y, r - 5.0].iter().all(|d| d.abs() < 1e-9));
            assert!(round, "{what}: {outline:?}");
            return;
        }
        let ends: Vec<Vec2> = outline.iter().filter_map(piece_ends).flatten().collect();
        assert_eq!(ends.len(), 2 * outline.len(), "{what}: {outline:?}");
        let meeting = |x: f64, y: f64| ends.iter().filter(|p| (p.x - x).abs() < NEAR && (p.y - y).abs() < NEAR).count();
        for [x, y] in &of.corners {
            assert_eq!(meeting(*x, *y), 2, "{what}, the corner {x}, {y}: {outline:?}");
        }
        for p in &ends {
            assert_eq!(meeting(p.x, p.y), 2, "{what}, open at {p:?}: {outline:?}");
            let corner = of.corners.iter().any(|[x, y]| (p.x - x).abs() < NEAR && (p.y - y).abs() < NEAR);
            let on_rim = |[centre, half]: &[f64; 2]| {
                let up = p.y - centre;
                (p.x * p.x / 25.0 + up * up / 16.0 - 1.0).abs() < NEAR && up * half > 0.0
            };
            assert!(corner || of.rims.iter().any(on_rim), "{what}, {p:?}: {outline:?}");
        }
    }

    /// Tracing the outline of a body another kernel holds gives the one of the same body in solidcore,
    /// to the last bit, and asks that kernel for its edges and free-form faces: only the hidden lines,
    /// prepared once, read the record (#42580).
    #[test]
    #[cfg(feature = "solidcore")]
    fn the_outline_of_a_body_another_kernel_holds_takes_only_the_hidden_lines_from_its_record() {
        for of in outlined_bodies() {
            let Outlined { what, body, plane, .. } = &of;
            let outline = outline_of(body, plane).unwrap_or_else(|| panic!("{what}: no exact outline"));
            assert_outline(&of, &outline);
            let held = crate::sheet_surface_shadow::tests::sampled_once::hold(body, true);
            assert!(held.outline_prepared().is_some(), "{what}");
            let prepared = held.held_record_reads();
            let read = outline_of(&held, plane).unwrap_or_else(|| panic!("{what}, held: no exact outline"));
            assert_eq!(format!("{read:?}"), format!("{outline:?}"), "{what}");
            assert_eq!(held.held_record_reads(), prepared, "{what}: {:?}", crate::kernel::record_reads().sites);
        }
    }

    /// A kernel may give the curves of a body's edges on a parameter of its own and leave the queries to
    /// the record. An edge that is only partly on the outline is still cut where the outline turns.
    #[test]
    #[cfg(feature = "solidcore")]
    fn the_outline_of_a_body_whose_kernel_gives_no_queries_ends_where_its_edges_turn() {
        use crate::sheet_surface_shadow::tests::sampled_once::{Gives, hold_giving};
        for of in outlined_bodies() {
            let held = hold_giving(&of.body, Gives { queries: false, ..Gives::ALL });
            let outline = outline_of(&held, &of.plane).unwrap_or_else(|| panic!("{}: no exact outline", of.what));
            assert_outline(&of, &outline);
        }
    }

    /// A kernel that answers for the edges on the outline but gives no exact curves: the parameter of its
    /// answers need not be the record's, so an edge partly on the outline isn't cut on the record's curve.
    /// The outline is left to the mesh then. One of whole edges is exact.
    #[test]
    #[cfg(feature = "solidcore")]
    fn an_edge_partly_on_the_outline_is_not_cut_on_a_curve_its_kernel_did_not_give() {
        use crate::sheet_surface_shadow::tests::sampled_once::{Gives, hold_giving};
        let mut cut = 0;
        for Outlined { what, body, plane, .. } in outlined_bodies() {
            let stretches = solidcraft_kernel::query::Query::of(&body).outline_stretches(plane.normal(), body.size()).unwrap();
            let partly = stretches.iter().any(|s| !s.whole);
            cut += usize::from(partly);
            let held = hold_giving(&body, Gives { curves: false, ..Gives::ALL });
            assert_eq!(outline_of(&held, &plane).is_none(), partly, "{what}");
        }
        assert!(cut >= 3, "the slanted shafts and the bored block each have such an edge: {cut}");
    }

    /// Hidden lines are prepared from the record, so there are none of a body whose kernel gives no
    /// record. The outline is left to the mesh, as before, and never comes without the silhouettes.
    #[test]
    #[cfg(feature = "solidcore")]
    fn the_outline_of_a_body_whose_kernel_gives_no_record_is_left_to_the_mesh() {
        use crate::sheet_surface_shadow::tests::sampled_once::{Gives, hold_giving};
        for Outlined { what, body, plane, .. } in outlined_bodies() {
            let held = hold_giving(&body, Gives { record: false, ..Gives::ALL });
            assert_eq!(outline_of(&held, &plane), None, "{what}");
        }
    }

    /// Each edge's curve, its interval on it included, is the one its vertices are the ends of, and a
    /// body another kernel holds gives the same to the last bit, with no record made of it (#42580). A
    /// circle stays a circle by its angle. A traced intersection curve and a mesh body give none.
    #[test]
    #[cfg(feature = "solidcore")]
    fn an_edges_curve_is_read_from_the_kernel_that_holds_its_body() {
        use crate::midsurface::tests::no_record;
        use crate::sheet_surface_shadow::tests::sampled_once::{Gives, hold_giving};
        use solidcraft_kernel::api::{EdgeExact, record::brep::Curve};
        let named = |body: &crate::kernel::Body| crate::ModelBody::new("Part".into(), body.clone(), 1);
        let bodies = outlined_bodies();
        let (mut lines, mut circles, mut splines) = (0, 0, 0);
        for Outlined { what, body, .. } in &bodies {
            let own = named(body);
            let held = hold_giving(body, Gives { record: false, ..Gives::ALL });
            let read = named(&held);
            let before = held.held_record_reads();
            let q = solidcraft_kernel::query::Query::of(body);
            for e in 0..body.edge_count() {
                let curves = edge_curves(Some(&own), e);
                assert_eq!(edge_curves(Some(&read), e), curves, "{what}, edge {e}");
                let [WireCurve { curve, interval }] = curves.as_slice() else { panic!("{what}, edge {e}: {curves:?}") };
                match curve {
                    Curve::Line { .. } => lines += 1,
                    Curve::Circle { .. } => {
                        // Every round edge here is a whole circle.
                        assert!((interval[1] - interval[0] - std::f64::consts::TAU).abs() < 1e-9, "{what}, edge {e}: {interval:?}");
                        circles += 1;
                    }
                    Curve::Spline { .. } | Curve::RationalSpline { .. } => splines += 1,
                    other => panic!("{what}, edge {e}: {other:?}"),
                }
                let ends = body.topology().edge_vertices(e).unwrap().map(|v| body.vertex_point(v as usize).unwrap());
                for (t, end) in interval.iter().zip(ends) {
                    let at = solidcraft_kernel::curves::curve_point(curve, *t).unwrap();
                    assert!(at.dist(end) < 1e-6, "{what}, edge {e} at {t}: {at:?}, not {end:?}");
                }
                // Between them it runs along the edge.
                for part in [0.2, 0.5, 0.7] {
                    let at = solidcraft_kernel::curves::curve_point(curve, interval[0] + part * (interval[1] - interval[0])).unwrap();
                    let off = q.edge_distance(e, at, 1e-3);
                    assert!(off.is_some_and(|d| d < 1e-6), "{what}, edge {e} at {part}: {off:?}");
                }
            }
            assert!(edge_curves(Some(&read), body.edge_count()).is_empty(), "{what}: past the last edge");
            assert_eq!(held.held_record_reads(), before, "{what}: {:?}", crate::kernel::record_reads().sites);
        }
        // The block has 12 edges; each of four shafts a seam and two rims; the bored block 12, a seam and
        // two rims; the arch six, two of them cubics; the vase two rims and its cubic profile as the seam.
        // The kernel may hold a straight edge as a spline, but no cubic as a line.
        assert_eq!((lines + splines, circles), (36, 12), "{lines} lines, {splines} splines");
        assert!(lines > 0 && splines >= 3, "{lines} lines, {splines} splines");
        // An edge known only as where two surfaces meet has no curve of its own to give.
        let block = &bodies[0].body;
        let side = block.face_exact(0).unwrap().surface;
        let met = |e: usize| {
            let EdgeExact { curve, form, interval } = block.edge_exact(e).unwrap();
            let surfaces = [Box::new(side.clone()), Box::new(side.clone())];
            EdgeExact { curve: Curve::SurfaceIntersection { surfaces, leader: Box::new(curve), tolerance: 1e-6 }, form, interval }
        };
        let traced = named(&no_record::hold_along(block, (0..block.edge_count()).map(met).collect()));
        assert!((0..block.edge_count()).all(|e| edge_curves(Some(&traced), e).is_empty()));
        let at = [Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z];
        let mesh = solidcraft_kernel::mesh_body(&at, &[[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]]).unwrap();
        assert!(edge_curves(Some(&named(&mesh)), 0).is_empty());
        assert!(edge_curves(None, 0).is_empty());
    }

    /// Lines dropped onto the top of a 20 mm block with a bore of radius 5 through its middle: one is
    /// kept, left out or refused by the edges it crosses. A body another kernel holds answers the same
    /// from its own edges, with no record made of it (#42580), however its kernel measures along them.
    #[test]
    #[cfg(feature = "solidcore")]
    fn a_dropped_line_is_checked_against_the_edges_of_a_body_from_any_kernel() {
        use crate::kernel::{Body, BoolOp, boolean, box_solid, cylinder};
        use crate::midsurface::tests::no_record;
        use crate::sheet_surface_shadow::tests::sampled_once::{Gives, hold_giving};
        use solidcraft_kernel::api::{EdgeExact, record::brep::Curve};
        #[derive(Clone, Copy, Debug, PartialEq)]
        enum Now {
            Kept,
            LeftOut,
            Refused,
        }
        let block = box_solid(Vec3::new(-10.0, -10.0, 0.0), Vec3::new(10.0, 10.0, 20.0)).unwrap();
        let bore = cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, 5.0, 22.0).unwrap();
        let bored = boolean(&block, &bore, BoolOp::Cut).unwrap().unwrap();
        let top = (0..bored.face_count()).find(|f| matches!(bored.point_lies_on_face(*f, Vec3::new(8.0, 8.0, 20.0), 1e-6), Ok(Some(_)))).unwrap();
        // Its outline of four lines and the bore's rim.
        assert_eq!(bored.topology().face_edge_loops(top).unwrap().iter().map(Vec::len).sum::<usize>(), 5);
        let line = |[x0, x1]: [f64; 2], y: f64| (Curve::Line { start: [x0, y, 20.0], end: [x1, y, 20.0] }, [0.0, 1.0]);
        let drop = |body: &Body, curve: &(Curve, [f64; 2])| {
            on_face(&crate::ModelBody::new("Part".into(), body.clone(), 1), top as u32, vec![curve.clone()], 40.0)
        };
        let runs = [
            ([-9.0, 9.0], 8.0, Now::Kept),
            ([6.0, 9.0], 0.0, Now::Kept),
            ([-4.0, 4.0], 0.0, Now::LeftOut),
            ([11.0, 15.0], 0.0, Now::LeftOut),
            // Across the bore, its middle in the bore; then with both ends and its middle on the face.
            ([-9.0, 9.0], 0.0, Now::Refused),
            ([-3.5, 9.9], 4.0, Now::Refused),
            // Over the side at x = 10, on either half of that edge, its middle off the face.
            ([9.0, 30.0], 8.0, Now::Refused),
            ([9.0, 30.0], -8.0, Now::Refused),
        ];
        // The outline's lines as another kernel may give them: from the start to the middle, the edge
        // running on to twice that.
        let half = |e: EdgeExact| match e {
            EdgeExact { curve: Curve::Line { start, end }, form: None, interval: [0.0, 1.0] } => {
                let middle = std::array::from_fn(|i| 0.5 * (start[i] + end[i]));
                EdgeExact { curve: Curve::Line { start, end: middle }, form: None, interval: [0.0, 2.0] }
            }
            other => other,
        };
        let given: Vec<EdgeExact> = (0..bored.edge_count()).map(|e| bored.edge_exact(e).unwrap()).collect();
        let halved: Vec<EdgeExact> = given.iter().cloned().map(half).collect();
        assert!(halved.iter().filter(|e| e.interval == [0.0, 2.0]).count() >= 4, "{given:?}");
        let (held, other) = (no_record::hold(&bored), no_record::hold_along(&bored, halved));
        for (what, body) in [("solidcore's", &bored), ("held", &held), ("held, its lines given to their middles", &other)] {
            for (span, y, want) in runs {
                let curve = line(span, y);
                let found = drop(body, &curve);
                let now = match &found {
                    Ok(kept) if kept.is_empty() => Now::LeftOut,
                    Ok(kept) => {
                        assert_eq!(kept.as_slice(), std::slice::from_ref(&curve), "{what}");
                        Now::Kept
                    }
                    Err(e) => {
                        assert!(e.to_string().contains("runs off the face's edge"), "{what}, {span:?} at {y}: {e}");
                        Now::Refused
                    }
                };
                assert_eq!(now, want, "{what}, {span:?} at {y}: {found:?}");
            }
        }
        for body in [&held, &other] {
            assert_eq!(body.held_record_reads(), Some((false, 0)), "{:?}", crate::kernel::record_reads().sites);
        }
        // A kernel that gives neither an edge's curve nor a record: the line is refused, never kept
        // unchecked. A mesh body has no exact edges.
        let across = line([-3.5, 9.9], 4.0);
        let unread = hold_giving(&bored, Gives { curves: false, record: false, ..Gives::ALL });
        let at = [Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z];
        let mesh = solidcraft_kernel::mesh_body(&at, &[[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]]).unwrap();
        for (body, why) in [(&unread, "can't be read"), (&mesh, "mesh bodies")] {
            let refused = drop(body, &across).unwrap_err().to_string();
            assert!(refused.contains("dropped curve: ") && refused.contains(why), "{refused}");
        }
    }

    #[test]
    fn projection_cache_uses_weak_body_keys_and_enforces_byte_budget() {
        // 1. Entries in global `CACHE` must hit while the model lives and drop the body cleanly
        //    once its owning `Model` is dropped (no strong `Body` retained in `CACHE`).
        let forms = {
            let mut doc = Document::new("weak projection key");
            doc.add_feature(box_feature(Vec3::ZERO, "10", "10", "10"), Some("Block")).unwrap();
            let mut model = crate::Model::new();
            model.evaluate(&doc);
            let state = model.state();
            let body = state.body("Body1").unwrap();
            let forms = body.body.kernel_forms();
            let vals = BTreeMap::new();
            let src = LinkSource::Edge { body: "Body1".into(), at: Vec3::new(5.0, 0.0, 10.0) };
            let (_, hits1, misses1) = cache_test_hooks::counted(|| resolve(&doc, &vals, &state, &Plane::XY, LinkKind::Project, &src).unwrap());
            assert_eq!((hits1, misses1), (0, 1));
            let (_, hits2, misses2) = cache_test_hooks::counted(|| resolve(&doc, &vals, &state, &Plane::XY, LinkKind::Project, &src).unwrap());
            assert_eq!((hits2, misses2), (1, 0));
            assert!(!forms.gone(), "body is still owned by live Model");
            forms
        };
        assert!(forms.gone(), "project::CACHE must not hold dead bodies alive after their Model drops");

        // 2. Standalone `ProjectionCache` enforces its byte cap and prunes dead entries before
        //    evicting live ones.
        let mut doc = Document::new("projection byte budget");
        doc.add_feature(box_feature(Vec3::ZERO, "10", "10", "10"), Some("LiveBlock")).unwrap();
        let mut live_model = crate::Model::new();
        live_model.evaluate(&doc);
        let live_state = live_model.state();
        let live_body = live_state.body("Body1").unwrap();

        let make_resolved = |wire_pts: usize, tag: f64| Resolved {
            geom: vec![LinkGeom::Line(Vec2::ZERO, Vec2::new(tag, 0.0))],
            wires: vec![vec![Vec3::new(tag, 0.0, 0.0); wire_pts]],
            source: LinkSource::Body { body: "Body1".into() },
            ..Default::default()
        };

        let sample = make_resolved(128, 1.0);
        let one_entry_bytes = resolved_bytes(&sample) + std::mem::size_of::<CacheNode>();
        let budget = one_entry_bytes * 2 + one_entry_bytes / 2;
        let mut cache = ProjectionCache::with_limits(16, budget);
        let plane = plane_bits(&Plane::XY);

        // Insert a dead-body entry first; dropping its owning model makes it eligible for pruning.
        {
            let mut dead_doc = Document::new("dead projection entry");
            dead_doc.add_feature(box_feature(Vec3::ZERO, "8", "8", "8"), Some("DeadBlock")).unwrap();
            let mut dead_model = crate::Model::new();
            dead_model.evaluate(&dead_doc);
            let dead_state = dead_model.state();
            let dead_body = dead_state.body("Body1").unwrap();
            let lookup = CacheLookup {
                plane,
                kind: CacheKind::Project,
                in_space: false,
                scan_fit: false,
                first: dead_body,
                second: None,
                query: CacheQueryRef::Body,
            };
            cache.insert(&lookup, make_resolved(128, 0.0));
            assert_eq!(cache.live, 1);
        }

        // Insert two live entries: dead entry is pruned so both live entries fit within budget.
        let lookup_a = CacheLookup {
            plane,
            kind: CacheKind::Project,
            in_space: false,
            scan_fit: false,
            first: live_body,
            second: None,
            query: CacheQueryRef::Edge { at: vec3_bits(Vec3::X) },
        };
        let lookup_b = CacheLookup {
            plane,
            kind: CacheKind::Project,
            in_space: false,
            scan_fit: false,
            first: live_body,
            second: None,
            query: CacheQueryRef::Edge { at: vec3_bits(Vec3::Y) },
        };
        let lookup_c = CacheLookup {
            plane,
            kind: CacheKind::Project,
            in_space: false,
            scan_fit: false,
            first: live_body,
            second: None,
            query: CacheQueryRef::Edge { at: vec3_bits(Vec3::Z) },
        };

        cache.insert(&lookup_a, make_resolved(128, 1.0));
        cache.insert(&lookup_b, make_resolved(128, 2.0));
        assert_eq!(cache.live, 2, "dead entry should be pruned so both live entries remain cached");
        assert!(cache.bytes <= cache.max_bytes);
        assert!(cache.get(&lookup_a).is_some());
        assert!(cache.get(&lookup_b).is_some());

        // Inserting a third live entry exceeds the 2.5-entry byte budget and evicts LRU (`lookup_a`).
        cache.insert(&lookup_c, make_resolved(128, 3.0));
        assert!(cache.bytes <= cache.max_bytes, "cache bytes {} must not exceed budget {}", cache.bytes, cache.max_bytes);
        assert!(cache.get(&lookup_a).is_none(), "LRU entry must be evicted when byte budget is exceeded");
        assert!(cache.get(&lookup_b).is_some());
        assert!(cache.get(&lookup_c).is_some());

        // Oversized entry larger than the entire budget is skipped without evicting live entries.
        let lookup_huge = CacheLookup {
            plane,
            kind: CacheKind::Project,
            in_space: false,
            scan_fit: false,
            first: live_body,
            second: None,
            query: CacheQueryRef::Body,
        };
        cache.insert(&lookup_huge, make_resolved(4096, 9.0));
        assert!(cache.bytes <= cache.max_bytes);
        assert!(cache.get(&lookup_huge).is_none());
        assert!(cache.get(&lookup_b).is_some());
        assert!(cache.get(&lookup_c).is_some());
    }

    /// An included closed circular model edge whose seam vertex does not lie on its `Curve::Circle`
    /// frame's `+x` axis must keep its own start parameter so construction geometry along it (at
    /// `t = 0` and along the loop) stays at the edge's vertex rather than shifting to `+x`.
    #[test]
    fn included_closed_circular_edge_preserves_vertex_start_for_construction_point() {
        use solidcraft_kernel::api::record::brep::Curve;

        let mut doc = Document::new("closed circular edge start");
        doc.add_feature(
            crate::FeatureKind::Cylinder {
                base: crate::point_expr(Vec3::ZERO),
                axis: crate::dir_expr(Vec3::Z),
                radius: "10".into(),
                height: "10".into(),
                operation: crate::Operation::NewBody,
                references: Vec::new(),
            },
            Some("Cyl1"),
        )
        .unwrap();
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let mut state = (*model.state()).clone();

        let mut record = crate::kernel::brep_record(&state.bodies[0].body).unwrap();
        let (edge_vertex, x_axis_pt, mid_pt) = {
            let vertices = &record.vertices;
            record
                .edges
                .iter_mut()
                .find_map(|e| {
                    if e.vertices[0] != e.vertices[1] {
                        return None;
                    }
                    let vtx = Vec3::from(vertices[e.vertices[0] as usize].point);
                    if (vtx.z - 10.0).abs() >= 1e-6 {
                        return None;
                    }
                    assert!(e.nurbs.is_some(), "expected NURBS-backed cylinder rim edge");
                    let len = crate::kernel::curves::arc_length(e.parameters(), Some(e.interval)).unwrap();
                    let sample = crate::kernel::curves::point_at_arc_length(e.parameters(), Some(e.interval), false, 0.25 * len).unwrap();
                    let Curve::Circle { frame, radius } = &mut e.curve else {
                        return None;
                    };
                    // Rotate only the circle label frame 60° in-plane so the seam vertex is off `+x`
                    // while keeping the exact NURBS curve, interval, vertices, and trims unchanged.
                    let (x, y) = (Vec3::from(frame.x_axis), Vec3::from(frame.y_axis));
                    let (c, s) = (0.5_f64, 0.75_f64.sqrt());
                    let (nx, ny) = (x * c + y * s, y * c - x * s);
                    frame.x_axis = [nx.x, nx.y, nx.z];
                    frame.y_axis = [ny.x, ny.y, ny.z];
                    let x_pt = Vec3::from(frame.origin) + nx * *radius;
                    Some((vtx, x_pt, Vec3::from(sample.point)))
                })
                .expect("expected top closed circular edge on cylinder")
        };
        assert!((edge_vertex - x_axis_pt).len() > 5.0, "vertex={edge_vertex:?} x_axis={x_axis_pt:?}");

        state.bodies[0].body = crate::kernel::Body::from_record(record).unwrap();
        let vals = BTreeMap::new();
        let src = LinkSource::Edge { body: "Body1".into(), at: mid_pt };
        let resolved = cache_test_hooks::without_cache(|| resolve(&doc, &vals, &state, &Plane::XY, LinkKind::Include, &src).unwrap());
        assert!(
            matches!(resolved.exact.as_slice(), [curves] if matches!(curves.as_slice(), [wc] if matches!(wc.curve, Curve::Circle { .. }))),
            "{:?}",
            resolved.exact
        );

        let mut sk = solidcraft_sketch::Sketch::new();
        let link_id = sk.add_link_with_wires(LinkKind::Include, resolved.source.clone(), &resolved.geom, &resolved.wires).unwrap();
        sk.set_link_wire_curves(&link_id, &resolved.exact).unwrap();
        let wire_id = sk.wires[0].id.clone();
        let report = solidcraft_sketch::solve(&mut sk);
        let ends = solidcraft_sketch::loose_ends(&sk);
        state.sketches.push(std::sync::Arc::new(crate::SolvedSketch {
            guessed_side_names: false,
            feature: 99,
            name: "Sketch3D".into(),
            plane: Plane::XY,
            sketch: sk,
            report,
            profiles: Vec::new(),
            profiles_3d: Vec::new(),
            ends,
        }));

        let pts = crate::construct::along_path_points(
            &doc,
            &state,
            &crate::construct::GeoRef::SketchCurve { sketch: 99, curve: wire_id },
            false,
            &[0.0, 0.25],
        )
        .unwrap();
        assert_eq!(pts.len(), 2, "{pts:?}");
        assert!(
            (pts[0].1 - edge_vertex).len() < 1e-6,
            "construction point at t=0 moved away from edge vertex: got={:?}, expected={edge_vertex:?}, x_axis={x_axis_pt:?}",
            pts[0].1
        );
        assert!((pts[1].1 - mid_pt).len() < 1e-6, "construction point at t=0.25 drifted: got={:?}, expected={mid_pt:?}", pts[1].1);
    }
}

#[cfg(test)]
mod past_edge_tests {
    use super::*;

    thread_local! {
        pub(super) static FAIL_PAST_FACE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    /// Project to Surface past the face's edge (#34823) onto a box's flat wall: a line at x = 5
    /// from z = 5 to z = 15, on the XZ plane, projected along the plane's normal onto the box's
    /// wall at y = 10, whose top edge is z = 10. Continued, it goes on along the wall's plane to
    /// z = 15. When the continuation fails for any reason but a stop, the projection is the one
    /// made without `past_edge`, stopping at the wall's top edge, z = 10, and says it was cut.
    #[test]
    fn a_failed_continuation_falls_back_to_the_plain_projection() {
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                FAIL_PAST_FACE.set(false);
            }
        }
        let mut doc = Document::new("project past the face's edge: fallback");
        doc.add_feature(
            crate::FeatureKind::Box {
                corner: crate::point_expr(Vec3::new(0.0, 10.0, 0.0)),
                length: "10".into(),
                width: "10".into(),
                height: "10".into(),
                operation: crate::Operation::NewBody,
                centred: false,
                turn: None,
            },
            Some("Box"),
        )
        .unwrap();
        let mut sketch = Sketch::new();
        // On XZ the sketch's y runs along world -z: this line is x = 5, z 5..15, at y = 0.
        let a = sketch.add_point(Vec2::new(5.0, -5.0), None).unwrap();
        let b = sketch.add_point(Vec2::new(5.0, -15.0), None).unwrap();
        let line = sketch.add_line_pts(a, b, None).unwrap();
        let curve = sketch.curves[line].id.clone();
        let src = doc.add_feature(crate::FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XZ".into() }, sketch }, Some("Src")).unwrap();
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let state = model.state();
        let ends = state.sketch(src).unwrap().plane;
        assert!((ends.to_world(Vec2::new(5.0, -15.0)) - Vec3::new(5.0, 0.0, 15.0)).len() < 1e-9, "{ends:?}");
        let vals = BTreeMap::new();
        let on_wall = |past_edge| LinkSource::OnSurface {
            sketch: src,
            curve: curve.clone(),
            body: "Body1".into(),
            at: Vec3::new(5.0, 10.0, 5.0),
            direction: SurfaceDirection::Curve,
            past_edge,
            whole: false,
            fitted_turns: false,
        };
        let z_span = |r: &Resolved| {
            assert_eq!(r.wires.len(), 1, "{:?}", r.wires);
            let w = &r.wires[0];
            for p in w {
                assert!((p.x - 5.0).abs() < 1e-3 && (p.y - 10.0).abs() < 1e-3, "{p:?}");
            }
            let mut z = [w.first().unwrap().z, w.last().unwrap().z];
            z.sort_by(f64::total_cmp);
            z
        };
        let tol = 1e-3;
        let plain = resolve(&doc, &vals, &state, &Plane::XY, LinkKind::Project, &on_wall(false)).unwrap();
        let [lo, hi] = z_span(&plain);
        assert!((lo - 5.0).abs() < tol && (hi - 10.0).abs() < tol, "plain: {lo} {hi}");
        assert!(!plain.cut_at_edge);
        let past = resolve(&doc, &vals, &state, &Plane::XY, LinkKind::Project, &on_wall(true)).unwrap();
        let [lo, hi] = z_span(&past);
        assert!((lo - 5.0).abs() < tol && (hi - 15.0).abs() < tol, "past the edge: {lo} {hi}");
        assert!(!past.cut_at_edge);
        FAIL_PAST_FACE.set(true);
        let _reset = Reset;
        let fell_back = resolve(&doc, &vals, &state, &Plane::XY, LinkKind::Project, &on_wall(true)).unwrap();
        let [lo, hi] = z_span(&fell_back);
        assert!((lo - 5.0).abs() < tol && (hi - 10.0).abs() < tol, "fallen back: {lo} {hi}");
        assert!(fell_back.cut_at_edge, "a fallen-back continuation is reported as cut at the edge");
    }
}
