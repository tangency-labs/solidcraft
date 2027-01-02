//! Candidate geometry for automatic centre marks. This does not draw marks or decide which
//! features belong together: callers must first establish that the arcs are on the same rim.
//! A drawing's rule for them ([`AutoCentres`]) says which kinds and sizes its views draw, and
//! whether new views start with them.

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

use crate::kernel::PlanarPiece;
use cad_geom::circle_points::arc_cover;
use cad_values::{Plane, Seg2, Vec2, Vec3};
use serde::{Deserialize, Serialize};
use solidcraft_feature_drawing::round_axes::{EdgeShape, NotGiven, RoundBody, RoundEdge, round_axis, side_on_axes};
use solidcraft_geom::prelude::*;
use solidcraft_sketch::LinkGeom;

use super::dimension::{Lookup, ModelEdge, Status, check_edge, edge_candidates};
use super::view::{AutoMarks, MAX_MARK_EXCLUSIONS};
use super::{Drawing, require};
use crate::name_lookup::BodyEdges;
use crate::project::{exact_face_section, exact_face_sections};
use crate::{DocError, Document, MAX_PLACEMENT_DEPTH, Model, ModelBody, Result};

/// Maximum number of arc pieces considered for one candidate rim.
pub const MAX_RIM_ARCS: usize = 10_000;

/// Whether angular spans cover a complete rim, allowing at most `tolerance` radians in any gap.
/// Each pair is `(start, sweep)`, in radians, with negative sweeps running clockwise. The caller
/// establishes that every span is on the same circle; this function checks angular coverage only.
/// Invalid values, excessive input, an empty set, and sweeps exceeding one turn are refused.
/// The union is measured rather than the sum, so overlapping arcs cannot fabricate coverage.
///
/// `tolerance` must be finite, nonnegative and less than half a turn. Geometry-specific choice
/// of tolerance remains with the caller.
pub fn full_rim(spans: &[(f64, f64)], tolerance: f64) -> bool {
    if spans.is_empty() || spans.len() > MAX_RIM_ARCS || !tolerance.is_finite() || !(0.0..TAU / 2.0).contains(&tolerance) {
        return false;
    }
    let mut intervals = Vec::with_capacity(spans.len().saturating_mul(2));
    for &(start, sweep) in spans {
        if !start.is_finite() || !sweep.is_finite() || sweep == 0.0 || sweep.abs() > TAU + tolerance {
            return false;
        }
        let width = sweep.abs().min(TAU);
        let first = (start.rem_euclid(TAU) + if sweep < 0.0 { -width } else { 0.0 }).rem_euclid(TAU);
        let end = first + width;
        intervals.push((first, end.min(TAU)));
        if end > TAU {
            intervals.push((0.0, end - TAU));
        }
    }
    intervals.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let Some(&(first, mut end)) = intervals.first() else { return false };
    for &(start, next_end) in intervals.iter().skip(1) {
        if start - end > tolerance {
            return false;
        }
        end = end.max(next_end);
    }
    first + (TAU - end) <= tolerance
}

/// An exclusion looked up against one model evaluation. `edge_index` is valid only for that
/// evaluation and is never saved. A split name is ambiguous rather than silently choosing a piece.
#[derive(Clone, Debug, PartialEq)]
pub struct ExclusionResolution {
    pub status: Status,
    pub edge_index: Option<usize>,
    /// Whether the resolved edge's name follows verified history.
    pub exact: bool,
}

/// Resolve exclusions together, sharing each body's naming lookup. Lost, suppressed and ambiguous
/// entries remain in the returned list in the same order as the saved references. A missing edge
/// is not replaced with a nearby one. The caller must separately decide how an excluded edge
/// relates to a group of rims.
pub fn resolve_exclusions(doc: &Document, model: &Model, exclusions: &[ModelEdge]) -> Result<Vec<ExclusionResolution>> {
    if exclusions.len() > MAX_MARK_EXCLUSIONS {
        return Err(DocError::Invalid(format!("a view has at most {MAX_MARK_EXCLUSIONS} centre mark exclusions")));
    }
    exclusions.iter().try_for_each(check_edge)?;
    let mut lookup = Lookup::new(doc, model);
    Ok(exclusions
        .iter()
        .map(|edge| match lookup.edges(edge) {
            Ok(found) if !found.whole => {
                ExclusionResolution { status: Status::Ambiguous(edge_candidates(&edge.body, &found)), edge_index: None, exact: false }
            }
            Ok(found) => match found.pieces.first() {
                Some((index, _)) => ExclusionResolution { status: Status::Ok, edge_index: Some(*index), exact: found.exact },
                None => {
                    ExclusionResolution { status: Status::lost(format!("edge `{}` no longer exists", edge.name)), edge_index: None, exact: false }
                }
            },
            Err(status) => ExclusionResolution { status, edge_index: None, exact: false },
        })
        .collect())
}

/// The maximum edges read from one body in a single automatic-mark scan.
pub const MAX_SCANNED_EDGES: usize = 100_000;

/// One named, face-on circular edge before complete rims or features have been grouped. Indices
/// and adjacent faces belong to this evaluation only; `edge` is the persistent association.
#[derive(Clone, Debug, PartialEq)]
pub struct CircularEdge {
    pub edge: ModelEdge,
    pub index: usize,
    pub faces: Vec<u32>,
    pub center: Vec2,
    pub radius: f64,
    /// Signed model-space distance from the view plane, distinguishing front and back rims.
    pub depth: f64,
    pub spans: Vec<(f64, f64)>,
    pub exact: bool,
    /// The round hole (by its index in the kernel's bores of this body) whose wall this edge
    /// runs round, when it is one. A hole a keyway or notch interrupts has only partial arcs
    /// on its rims; the hole, not the arcs, then says they belong to one feature. A slot's end
    /// is not a round hole and has none.
    pub bore: Option<usize>,
}

/// Read one placed body's circular edges from the exact planar-edge facility, independently of
/// visibility. `body` must be the placed body in the same world frame as `basis`; `path` is its
/// occurrence path and is saved in each name. No index from this result may be persisted. This
/// finds candidate arcs only: it does not infer complete rims, features, or exclusions.
/// Mesh bodies and a body beyond the work limit are reported instead of silently guessed.
pub fn circular_edges(body: &ModelBody, path: &[u64], basis: &Plane) -> Result<Vec<CircularEdge>> {
    check_scan(body, path, basis)?;
    let named = BodyEdges::new(body);
    let count = named.mesh.edges.len();
    if count > MAX_SCANNED_EDGES {
        return Err(DocError::Invalid(format!("a body has more than {MAX_SCANNED_EDGES} edges to scan for centre marks")));
    }
    // The record's edge indices are the mesh's: a rim edge a bore names is one of `named`'s.
    // A body the kernel cannot read the bores of is marked by its complete rims alone.
    let mut bore_of = std::collections::BTreeMap::new();
    for (bore, found) in solidcraft_feature_holes::hole_stacks_route::hole_bores(&body.body).unwrap_or_default().into_iter().enumerate() {
        if found.slot.is_none() {
            for rim in found.rims {
                bore_of.insert(rim, bore);
            }
        }
    }
    let indices: Vec<usize> = (0..count).collect();
    let projected = body.body.planar_edges(basis, &indices);
    let mut out = Vec::new();
    for (index, segments) in indices.into_iter().zip(projected) {
        let Some(segments) = segments else { continue };
        let Some(PlanarPiece::Seg(Seg2::Arc { center, radius, .. })) = segments.first() else { continue };
        let (center, radius) = (*center, *radius);
        if !center.is_finite() || !radius.is_finite() || radius <= 0.0 || segments.len() > MAX_RIM_ARCS {
            continue;
        }
        let mut spans = Vec::with_capacity(segments.len());
        for segment in &segments {
            let PlanarPiece::Seg(Seg2::Arc { center: c, radius: r, start, sweep }) = segment else {
                spans.clear();
                break;
            };
            let (c, r, start, sweep) = (*c, *r, *start, *sweep);
            if !c.is_finite()
                || !r.is_finite()
                || !start.is_finite()
                || !sweep.is_finite()
                || c.dist(center) > radius * 1e-9
                || (r - radius).abs() > radius * 1e-9
                || sweep == 0.0
            {
                spans.clear();
                break;
            }
            spans.push((start, sweep));
        }
        if spans.is_empty() {
            continue;
        }
        let Some(point) = named.mesh.edges.get(index).and_then(|line| line.first()) else { continue };
        let depth = basis.height(*point);
        if !depth.is_finite() {
            continue;
        }
        let Some(name) = named.name(index) else { continue };
        let edge = ModelEdge { body: body.definition_name().to_string(), origin_feature: body.feature, name: name.to_string(), path: path.to_vec() };
        check_edge(&edge)?;
        let faces = named.mesh.edge_faces.get(index).cloned().unwrap_or_default();
        out.push(CircularEdge { edge, index, faces, center, radius, depth, spans, exact: named.verified(index), bore: bore_of.get(&index).copied() });
    }
    Ok(out)
}

/// The circle in which `plane` cuts each of `faces` of one placed body, by face, in the plane's
/// coordinates: its centre and radius, read from the face's own surface and trims, so a countersink's
/// wall gives its radius at that height. A face cut in an arc gives the arc's circle, and one cut in
/// several circles the largest. A flat face, one the plane misses or cuts in no circle, and one whose
/// cut the kernel can't make have none.
pub fn circles_across(body: &ModelBody, plane: &Plane, faces: &BTreeSet<u32>) -> Result<BTreeMap<u32, (Vec2, f64)>> {
    let walls: Vec<u32> = faces.iter().copied().filter(|face| body.body.planar_face(*face as usize).is_none()).collect();
    let mut out = BTreeMap::new();
    for (face, cut) in walls.iter().zip(exact_face_sections(body, plane, &walls)?) {
        // One face that can't be cut fails them all, so each is then asked by itself.
        let cut = match cut {
            Some(cut) => cut,
            None => exact_face_section(body, plane, *face)?.unwrap_or_default(),
        };
        let circles = cut.iter().filter_map(|curve| match *curve {
            LinkGeom::Circle(center, radius) => Some((center, radius)),
            LinkGeom::Arc { c, a, .. } => Some((c, a.dist(c))),
            _ => None,
        });
        if let Some(largest) = circles.max_by(|a, b| a.1.total_cmp(&b.1)) {
            out.insert(*face, largest);
        }
    }
    Ok(out)
}

/// What an automatic scan of `body` (placed through `path`) on a view through `basis` refuses: a
/// hostile path, a mesh body, a basis that isn't finite and orthonormal.
fn check_scan(body: &ModelBody, path: &[u64], basis: &Plane) -> Result<()> {
    if path.len() > MAX_PLACEMENT_DEPTH || path.contains(&0) {
        return Err(DocError::Invalid(format!("an occurrence path is at most {MAX_PLACEMENT_DEPTH} occurrences, none of them 0")));
    }
    if body.body.is_mesh() {
        return Err(DocError::Invalid("automatic centre marks cannot read a mesh body's circles".into()));
    }
    if !basis.origin.is_finite()
        || !basis.x.is_finite()
        || !basis.y.is_finite()
        || (basis.x.len2() - 1.0).abs() > 1e-9
        || (basis.y.len2() - 1.0).abs() > 1e-9
        || solidcraft_kernel::affine::distance_along([0.0; 3], basis.y.into(), basis.x.into()).abs() > 1e-9
    {
        return Err(DocError::Invalid("the view basis is not finite and orthonormal".into()));
    }
    Ok(())
}

/// A candidate automatic centre line, derived for this evaluation and never saved: the axis of a
/// round feature the view sees from the side, from end to end in the world frame, and the rims
/// that name it, by their edge index in this evaluation and their persistent names.
#[derive(Clone, Debug, PartialEq)]
pub struct LineCandidate {
    pub ends: [Vec3; 2],
    pub indices: Vec<usize>,
    pub sources: Vec<ModelEdge>,
    pub exact: bool,
}

/// A body as the scan for round features asks it ([`RoundBody`]), whichever kernel holds it.
struct Asked<'a>(&'a solidcraft_kernel::Body);

impl RoundBody for Asked<'_> {
    fn face_count(&self) -> usize {
        self.0.face_count()
    }
    fn tolerance(&self) -> f64 {
        self.0.tolerance()
    }
    fn axis(&self, face: usize) -> std::result::Result<Option<(Vec3, Vec3)>, NotGiven> {
        self.0.face_exact(face).map(|exact| round_axis(&exact.surface)).ok_or(NotGiven)
    }
    fn face_edges(&self, face: usize) -> std::result::Result<Vec<u32>, NotGiven> {
        let loops = self.0.topology().face_edge_loops(face).ok_or(NotGiven)?;
        Ok(loops.into_iter().flatten().map(|(edge, _)| edge).collect())
    }
    fn edge(&self, edge: u32) -> std::result::Result<RoundEdge, NotGiven> {
        let index = usize::try_from(edge).map_err(|_| NotGiven)?;
        let [start, end] = self.0.topology().edge_vertices(index).ok_or(NotGiven)?;
        let point = |vertex: u32| usize::try_from(vertex).ok().and_then(|v| self.0.vertex_point(v)).ok_or(NotGiven);
        let shape = EdgeShape::of(&self.0.edge_exact(index).ok_or(NotGiven)?);
        Ok(RoundEdge { ends: [point(start)?, point(end)?], shape })
    }
}

/// The centre lines of one placed body's round features (its cylinder and cone faces on one axis,
/// more than half a turn round it) that the view through `basis` sees from the side, read from the
/// body's own faces and edges ([`solidcraft_feature_drawing::round_axes`]); arguments as [`circular_edges`]'s.
/// A line whose rims have no name is still drawn and cannot be excluded.
pub fn axis_lines(body: &ModelBody, path: &[u64], basis: &Plane) -> Result<Vec<LineCandidate>> {
    check_scan(body, path, basis)?;
    let axes = side_on_axes(&Asked(&body.body), basis.normal()).map_err(|e| DocError::Invalid(e.to_string()))?;
    if axes.is_empty() {
        return Ok(Vec::new());
    }
    // The body's edge indices are the mesh's, as `circular_edges` reads them.
    let named = BodyEdges::new(body);
    let mut out = Vec::with_capacity(axes.len());
    for axis in axes {
        let (mut indices, mut sources, mut exact) = (Vec::new(), Vec::new(), true);
        for index in axis.rims {
            let Some(name) = named.name(index) else { continue };
            let edge =
                ModelEdge { body: body.definition_name().to_string(), origin_feature: body.feature, name: name.to_string(), path: path.to_vec() };
            check_edge(&edge)?;
            exact &= named.verified(index);
            indices.push(index);
            sources.push(edge);
        }
        out.push(LineCandidate { ends: axis.ends, indices, sources, exact });
    }
    Ok(out)
}

/// Maximum circular edges accepted by one grouping operation. Grouping performs pairwise
/// topological comparisons, so its input and total span count are bounded separately from scanning.
pub const MAX_GROUP_EDGES: usize = 2048;
const MAX_GROUP_SPANS: usize = 100_000;
const MAX_EDGE_FACES: usize = 64;
const RIM_GAP_RADIANS: f64 = 1e-6;
const SMALL_GROUP_THRESHOLD: usize = 16;
const KD_LEAF_SIZE: usize = 16;
/// Slight multiplier above 1.0 on axis-aligned search box half-widths so floating-point
/// rounding in `Vec2::dist` or coordinate subtraction never misses a candidate pair. Every
/// candidate pair is still verified with the exact grouping predicate.
const BOX_TOL_SCALE: f64 = 1.0 + 1e-6;

/// A candidate automatic mark, derived for this evaluation. The source edges are persistent
/// associations, but this grouping is never written to the drawing file.
#[derive(Clone, Debug, PartialEq)]
pub struct MarkCandidate {
    pub center: Vec2,
    pub radius: f64,
    pub sources: Vec<ModelEdge>,
    pub exact: bool,
}

#[derive(Clone)]
struct Rim {
    center: Vec2,
    radius: f64,
    owner: ModelEdge,
    sources: Vec<ModelEdge>,
    faces: Vec<u32>,
    exact: bool,
}

fn root(parents: &mut [usize], mut i: usize) -> usize {
    let mut r = i;
    while let Some(&next) = parents.get(r) {
        if next == r {
            break;
        }
        r = next;
    }
    while let Some(&next) = parents.get(i) {
        if next == r {
            break;
        }
        if let Some(slot) = parents.get_mut(i) {
            *slot = r;
        }
        i = next;
    }
    r
}

fn join(parents: &mut [usize], a: usize, b: usize) {
    let (a, b) = (root(parents, a), root(parents, b));
    if a != b {
        let (lo, hi) = if a < b { (a, b) } else { (b, a) };
        if let Some(slot) = parents.get_mut(hi) {
            *slot = lo;
        }
    }
}

fn same_owner(a: &ModelEdge, b: &ModelEdge) -> bool {
    a.body == b.body && a.origin_feature == b.origin_feature && a.path == b.path
}

fn close_length(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-7 + a.abs().max(b.abs()) * 1e-9
}

fn same_center(a: Vec2, b: Vec2, radius: f64) -> bool {
    a.dist(b) <= 1e-7 + radius * 1e-9
}

fn same_rim_geometry(a: &CircularEdge, b: &CircularEdge) -> bool {
    let max_radius = a.radius.max(b.radius);
    same_center(a.center, b.center, max_radius) && close_length(a.radius, b.radius) && (a.depth - b.depth).abs() <= 1e-7 + max_radius * 1e-9
}

fn shares_face(a: &[u32], b: &[u32]) -> bool {
    let (mut i, mut j) = (0, 0);
    while let (Some(left), Some(right)) = (a.get(i), b.get(j)) {
        match left.cmp(right) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => return true,
        }
    }
    false
}

fn source_order(a: &ModelEdge, b: &ModelEdge) -> std::cmp::Ordering {
    (&a.body, a.origin_feature, &a.path, &a.name).cmp(&(&b.body, b.origin_feature, &b.path, &b.name))
}

fn norm_zero_bits(v: f64) -> u64 {
    if v == 0.0 { 0.0_f64.to_bits() } else { v.to_bits() }
}

fn for_each_owner_run<T>(items: &[T], owner_of: impl Fn(&T) -> &ModelEdge, mut f: impl FnMut(std::ops::Range<usize>)) {
    let mut start = 0;
    while let Some(first) = items.get(start) {
        let first_owner = owner_of(first);
        let mut end = start + 1;
        while let Some(next) = items.get(end) {
            if !same_owner(first_owner, owner_of(next)) {
                break;
            }
            end += 1;
        }
        f(start..end);
        start = end;
    }
}

struct KdItem<const D: usize> {
    coords: [f64; D],
    radius: f64,
    idx: usize,
}

enum KdNodeKind {
    Leaf { start: usize, end: usize },
    Branch { left: usize, right: usize },
}

struct KdNode<const D: usize> {
    min: [f64; D],
    max: [f64; D],
    kind: KdNodeKind,
}

fn build_kd_node<const D: usize>(items: &mut [KdItem<D>], start: usize, end: usize, nodes: &mut Vec<KdNode<D>>) -> usize {
    let Some(first) = items.get(start) else {
        let node_idx = nodes.len();
        nodes.push(KdNode { min: [0.0; D], max: [0.0; D], kind: KdNodeKind::Leaf { start, end } });
        return node_idx;
    };
    let mut min = first.coords;
    let mut max = first.coords;
    if let Some(slice) = items.get(start + 1..end) {
        for item in slice {
            for ((lo, hi), &coord) in min.iter_mut().zip(max.iter_mut()).zip(&item.coords) {
                *lo = lo.min(coord);
                *hi = hi.max(coord);
            }
        }
    }
    if end - start <= KD_LEAF_SIZE {
        let node_idx = nodes.len();
        nodes.push(KdNode { min, max, kind: KdNodeKind::Leaf { start, end } });
        return node_idx;
    }
    let mut axis = 0;
    let mut best_span = 0.0_f64;
    for (d, (&lo, &hi)) in min.iter().zip(&max).enumerate() {
        let span = hi - lo;
        if span > best_span {
            best_span = span;
            axis = d;
        }
    }
    if best_span == 0.0 {
        let node_idx = nodes.len();
        nodes.push(KdNode { min, max, kind: KdNodeKind::Leaf { start, end } });
        return node_idx;
    }
    let mid = start.midpoint(end);
    if let Some(slice) = items.get_mut(start..end) {
        slice.select_nth_unstable_by(mid - start, |a, b| {
            a.coords.get(axis).zip(b.coords.get(axis)).map_or(std::cmp::Ordering::Equal, |(x, y)| x.total_cmp(y))
        });
    }
    let left = build_kd_node(items, start, mid, nodes);
    let right = build_kd_node(items, mid, end, nodes);
    let node_idx = nodes.len();
    nodes.push(KdNode { min, max, kind: KdNodeKind::Branch { left, right } });
    node_idx
}

fn query_kd<const D: usize>(
    nodes: &[KdNode<D>],
    root_idx: usize,
    items: &[KdItem<D>],
    q_min: &[f64; D],
    q_max: &[f64; D],
    stack: &mut Vec<usize>,
    mut visit: impl FnMut(&KdItem<D>),
) {
    stack.clear();
    stack.push(root_idx);
    while let Some(node_idx) = stack.pop() {
        let Some(node) = nodes.get(node_idx) else { continue };
        let overlaps =
            node.min.iter().zip(&node.max).zip(q_min.iter().zip(q_max)).all(|((&n_lo, &n_hi), (&q_lo, &q_hi))| n_hi >= q_lo && n_lo <= q_hi);
        if !overlaps {
            continue;
        }
        match node.kind {
            KdNodeKind::Leaf { start, end } => {
                if let Some(slice) = items.get(start..end) {
                    for item in slice {
                        visit(item);
                    }
                }
            }
            KdNodeKind::Branch { left, right } => {
                stack.push(left);
                stack.push(right);
            }
        }
    }
}

fn join_kd_items<const D: usize>(
    items: &mut [KdItem<D>],
    parents: &mut [usize],
    nodes: &mut Vec<KdNode<D>>,
    stack: &mut Vec<usize>,
    mut matches: impl FnMut(usize, usize) -> bool,
) {
    if items.len() <= 1 {
        return;
    }
    if items.len() <= SMALL_GROUP_THRESHOLD {
        for (i, a) in items.iter().enumerate() {
            for b in items.iter().skip(i + 1) {
                if root(parents, a.idx) != root(parents, b.idx) && matches(a.idx, b.idx) {
                    join(parents, a.idx, b.idx);
                }
            }
        }
        return;
    }
    nodes.clear();
    let root_idx = build_kd_node(items, 0, items.len(), nodes);
    let items: &[KdItem<D>] = items;
    for p in items {
        let half = (1e-7 + p.radius * 1e-9) * BOX_TOL_SCALE;
        let q_min = p.coords.map(|c| c - half);
        let q_max = p.coords.map(|c| c + half);
        query_kd(nodes, root_idx, items, &q_min, &q_max, stack, |q| {
            if q.radius > p.radius || (q.radius == p.radius && q.idx >= p.idx) {
                return;
            }
            if root(parents, p.idx) != root(parents, q.idx) && matches(p.idx, q.idx) {
                join(parents, p.idx, q.idx);
            }
        });
    }
}

fn join_rim_edges(ordered: &[CircularEdge], parents: &mut [usize]) {
    let mut face_pairs: Vec<(u32, usize)> = Vec::new();
    let mut exact_keys: Vec<([u64; 4], usize)> = Vec::new();
    let mut kd_items: Vec<KdItem<4>> = Vec::new();
    let mut kd_nodes: Vec<KdNode<4>> = Vec::new();
    let mut kd_stack: Vec<usize> = Vec::new();

    for_each_owner_run(
        ordered,
        |e| &e.edge,
        |run| {
            if run.len() <= 1 {
                return;
            }
            if run.len() <= SMALL_GROUP_THRESHOLD {
                for i in run.clone() {
                    let Some(a) = ordered.get(i) else { continue };
                    for j in (i + 1)..run.end {
                        let Some(b) = ordered.get(j) else { continue };
                        if root(parents, i) != root(parents, j) && same_rim_geometry(a, b) && shares_face(&a.faces, &b.faces) {
                            join(parents, i, j);
                        }
                    }
                }
                return;
            }
            face_pairs.clear();
            for i in run {
                let Some(edge) = ordered.get(i) else { continue };
                for &face in &edge.faces {
                    face_pairs.push((face, i));
                }
            }
            face_pairs.sort_unstable();
            let mut start = 0;
            while let Some(&(face, _)) = face_pairs.get(start) {
                let mut end = start + 1;
                while let Some(&(next_face, _)) = face_pairs.get(end) {
                    if next_face != face {
                        break;
                    }
                    end += 1;
                }
                let bucket_len = end - start;
                if bucket_len > 1 {
                    if bucket_len <= SMALL_GROUP_THRESHOLD {
                        if let Some(bucket) = face_pairs.get(start..end) {
                            for (pos, &(_, i)) in bucket.iter().enumerate() {
                                let Some(a) = ordered.get(i) else { continue };
                                for &(_, j) in bucket.iter().skip(pos + 1) {
                                    let Some(b) = ordered.get(j) else { continue };
                                    if root(parents, i) != root(parents, j) && same_rim_geometry(a, b) {
                                        join(parents, i, j);
                                    }
                                }
                            }
                        }
                    } else {
                        exact_keys.clear();
                        if let Some(bucket) = face_pairs.get(start..end) {
                            for &(_, idx) in bucket {
                                let Some(e) = ordered.get(idx) else { continue };
                                let key = [norm_zero_bits(e.center.x), norm_zero_bits(e.center.y), norm_zero_bits(e.radius), norm_zero_bits(e.depth)];
                                exact_keys.push((key, idx));
                            }
                        }
                        exact_keys.sort_unstable();
                        kd_items.clear();
                        let mut k_start = 0;
                        while let Some(&(key, rep_idx)) = exact_keys.get(k_start) {
                            let mut k_end = k_start + 1;
                            while let Some(&(next_key, other_idx)) = exact_keys.get(k_end) {
                                if next_key != key {
                                    break;
                                }
                                join(parents, rep_idx, other_idx);
                                k_end += 1;
                            }
                            if let Some(e) = ordered.get(rep_idx) {
                                kd_items.push(KdItem { coords: [e.center.x, e.center.y, e.radius, e.depth], radius: e.radius, idx: rep_idx });
                            }
                            k_start = k_end;
                        }
                        join_kd_items(&mut kd_items, parents, &mut kd_nodes, &mut kd_stack, |i, j| {
                            ordered.get(i).zip(ordered.get(j)).is_some_and(|(a, b)| same_rim_geometry(a, b))
                        });
                    }
                }
                start = end;
            }
        },
    );
}

fn join_coaxial_rims(rims: &[Rim], parents: &mut [usize]) {
    let mut face_pairs: Vec<(u32, usize)> = Vec::new();
    let mut exact_keys: Vec<([u64; 2], usize)> = Vec::new();
    let mut kd_items: Vec<KdItem<2>> = Vec::new();
    let mut kd_nodes: Vec<KdNode<2>> = Vec::new();
    let mut kd_stack: Vec<usize> = Vec::new();

    for_each_owner_run(
        rims,
        |r| &r.owner,
        |run| {
            if run.len() <= 1 {
                return;
            }
            if run.len() <= SMALL_GROUP_THRESHOLD {
                for i in run.clone() {
                    let Some(a) = rims.get(i) else { continue };
                    for j in (i + 1)..run.end {
                        let Some(b) = rims.get(j) else { continue };
                        if root(parents, i) != root(parents, j)
                            && same_center(a.center, b.center, a.radius.max(b.radius))
                            && shares_face(&a.faces, &b.faces)
                        {
                            join(parents, i, j);
                        }
                    }
                }
                return;
            }
            face_pairs.clear();
            for i in run {
                let Some(rim) = rims.get(i) else { continue };
                for &face in &rim.faces {
                    face_pairs.push((face, i));
                }
            }
            face_pairs.sort_unstable();
            let mut start = 0;
            while let Some(&(face, _)) = face_pairs.get(start) {
                let mut end = start + 1;
                while let Some(&(next_face, _)) = face_pairs.get(end) {
                    if next_face != face {
                        break;
                    }
                    end += 1;
                }
                let bucket_len = end - start;
                if bucket_len > 1 {
                    if bucket_len <= SMALL_GROUP_THRESHOLD {
                        if let Some(bucket) = face_pairs.get(start..end) {
                            for (pos, &(_, i)) in bucket.iter().enumerate() {
                                let Some(a) = rims.get(i) else { continue };
                                for &(_, j) in bucket.iter().skip(pos + 1) {
                                    let Some(b) = rims.get(j) else { continue };
                                    if root(parents, i) != root(parents, j) && same_center(a.center, b.center, a.radius.max(b.radius)) {
                                        join(parents, i, j);
                                    }
                                }
                            }
                        }
                    } else {
                        exact_keys.clear();
                        if let Some(bucket) = face_pairs.get(start..end) {
                            for &(_, idx) in bucket {
                                let Some(r) = rims.get(idx) else { continue };
                                let key = [norm_zero_bits(r.center.x), norm_zero_bits(r.center.y)];
                                exact_keys.push((key, idx));
                            }
                        }
                        exact_keys.sort_unstable();
                        kd_items.clear();
                        let mut k_start = 0;
                        while let Some(&(key, first_idx)) = exact_keys.get(k_start) {
                            let mut best_idx = first_idx;
                            let mut best_radius = rims.get(first_idx).map_or(0.0, |r| r.radius);
                            let mut k_end = k_start + 1;
                            while let Some(&(next_key, other_idx)) = exact_keys.get(k_end) {
                                if next_key != key {
                                    break;
                                }
                                join(parents, first_idx, other_idx);
                                if let Some(r) = rims.get(other_idx)
                                    && r.radius > best_radius
                                {
                                    best_radius = r.radius;
                                    best_idx = other_idx;
                                }
                                k_end += 1;
                            }
                            if let Some(r) = rims.get(best_idx) {
                                kd_items.push(KdItem { coords: [r.center.x, r.center.y], radius: r.radius, idx: best_idx });
                            }
                            k_start = k_end;
                        }
                        join_kd_items(&mut kd_items, parents, &mut kd_nodes, &mut kd_stack, |i, j| {
                            rims.get(i).zip(rims.get(j)).is_some_and(|(a, b)| same_center(a.center, b.center, a.radius.max(b.radius)))
                        });
                    }
                }
                start = end;
            }
        },
    );
}

fn group_by_root<'a, T>(items: &'a [T], parents: &mut [usize]) -> Vec<Vec<&'a T>> {
    let mut root_to_slot = vec![usize::MAX; items.len()];
    let mut components: Vec<Vec<&'a T>> = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let r = root(parents, i);
        if let Some(slot_ref) = root_to_slot.get_mut(r) {
            if *slot_ref == usize::MAX {
                *slot_ref = components.len();
                components.push(vec![item]);
            } else if let Some(group) = components.get_mut(*slot_ref) {
                group.push(item);
            }
        }
    }
    components
}

/// Group face-on arcs conservatively. Split edges first form a complete rim only when they share
/// a face and have the same circle and depth. Complete coaxial rims then join only through shared
/// model faces, within the same placed body; projected coincidence alone never joins features.
/// The largest rim determines the paper size. Tolerances are provisional pending issue #9462's
/// interface decision. Invalid or excessively large input is refused rather than guessed.
pub fn group_candidates(edges: &[CircularEdge]) -> Result<Vec<MarkCandidate>> {
    group(edges, None)
}

/// The marks at the centres of arcs short of a whole circle that are no hole's and cover at least
/// `least` radians of it together ([`cad_geom::circle_points::arc_cover`]): a fillet's quarter
/// arc, a slot's end. Grouped as [`group_candidates`] groups rims, so a fillet's front and back
/// arcs, which share its face, are one mark. Whole rims and holes are [`group_candidates`]'s, never
/// these. A `least` that isn't 0 to a full turn is refused.
pub fn arc_candidates(edges: &[CircularEdge], least: f64) -> Result<Vec<MarkCandidate>> {
    if !(0.0..=TAU).contains(&least) {
        return Err(DocError::Invalid("an automatic centre mark's arc limit is 0 to a full turn".into()));
    }
    group(edges, Some(least))
}

/// Which of `marks` are round holes', in their order: those with a rim among `edges` that runs
/// round a hole the kernel reads ([`CircularEdge::bore`]).
pub fn hole_marks(marks: &[MarkCandidate], edges: &[CircularEdge]) -> Vec<bool> {
    let key = |edge: &ModelEdge| (edge.body.clone(), edge.origin_feature, edge.path.clone(), edge.name.clone());
    let bored: std::collections::BTreeSet<_> = edges.iter().filter(|edge| edge.bore.is_some()).map(|edge| key(&edge.edge)).collect();
    marks.iter().map(|mark| mark.sources.iter().any(|source| bored.contains(&key(source)))).collect()
}

/// [`group_candidates`] when `arcs_from` is none: whole rims and holes. With `Some(least)`, the
/// rims of no hole that are short of whole and cover at least `least` radians instead.
fn group(edges: &[CircularEdge], arcs_from: Option<f64>) -> Result<Vec<MarkCandidate>> {
    if edges.len() > MAX_GROUP_EDGES {
        return Err(DocError::Invalid(format!("more than {MAX_GROUP_EDGES} automatic-mark edges to group")));
    }
    let mut span_count = 0usize;
    for edge in edges {
        check_edge(&edge.edge)?;
        span_count = span_count.saturating_add(edge.spans.len());
        if !edge.center.is_finite()
            || !edge.radius.is_finite()
            || edge.radius <= 0.0
            || !edge.depth.is_finite()
            || edge.faces.len() > MAX_EDGE_FACES
            || edge.spans.is_empty()
            || edge.spans.len() > MAX_RIM_ARCS
            || edge
                .spans
                .iter()
                .any(|(start, sweep)| !start.is_finite() || !sweep.is_finite() || *sweep == 0.0 || sweep.abs() > TAU + RIM_GAP_RADIANS)
            || span_count > MAX_GROUP_SPANS
        {
            return Err(DocError::Invalid("invalid or excessive automatic-mark candidate geometry".into()));
        }
    }
    let mut ordered = edges.to_vec();
    for edge in &mut ordered {
        edge.faces.sort_unstable();
        edge.faces.dedup();
    }
    ordered.sort_by(|a, b| source_order(&a.edge, &b.edge).then(a.index.cmp(&b.index)));
    let mut parents: Vec<usize> = (0..ordered.len()).collect();
    join_rim_edges(&ordered, &mut parents);
    let components = group_by_root(&ordered, &mut parents);
    let mut rims = Vec::new();
    for members in components {
        let Some(first) = members.first() else { continue };
        let spans: Vec<_> = members.iter().flat_map(|edge| edge.spans.iter().copied()).collect();
        if spans.len() > MAX_RIM_ARCS {
            return Err(DocError::Invalid(format!("a rim has more than {MAX_RIM_ARCS} arcs")));
        }
        // A hole a keyway interrupts never closes its rim: its arcs are the whole rim there. Its
        // arcs name one bore; an arc of a wall piece the bore pass left out names none, but lies on
        // the same circle of the same face, so it is that hole's rim too.
        let mut bores = members.iter().filter_map(|edge| edge.bore);
        let one_bore = bores.next().is_some_and(|bore| bores.all(|other| other == bore));
        let whole = one_bore || full_rim(&spans, RIM_GAP_RADIANS);
        let kept = match arcs_from {
            None => whole,
            // An arc: no hole's, short of whole, covering enough of its circle.
            Some(least) => {
                !whole && members.iter().all(|edge| edge.bore.is_none()) && arc_cover(&spans).is_some_and(|cover| cover + RIM_GAP_RADIANS >= least)
            }
        };
        if !kept {
            continue;
        }
        let mut sources: Vec<_> = members.iter().map(|edge| edge.edge.clone()).collect();
        sources.sort_by(source_order);
        sources.dedup();
        let mut faces: Vec<_> = members.iter().flat_map(|edge| edge.faces.iter().copied()).collect();
        faces.sort_unstable();
        faces.dedup();
        rims.push(Rim {
            center: first.center,
            radius: first.radius,
            owner: first.edge.clone(),
            sources,
            faces,
            exact: members.iter().all(|edge| edge.exact),
        });
    }
    let mut parents: Vec<usize> = (0..rims.len()).collect();
    join_coaxial_rims(&rims, &mut parents);
    let components = group_by_root(&rims, &mut parents);
    let mut marks = Vec::new();
    for members in components {
        let Some(largest) = members.iter().max_by(|a, b| a.radius.total_cmp(&b.radius).then_with(|| source_order(&a.owner, &b.owner))) else {
            continue;
        };
        let mut sources: Vec<_> = members.iter().flat_map(|rim| rim.sources.iter().cloned()).collect();
        sources.sort_by(source_order);
        sources.dedup();
        marks.push(MarkCandidate { center: largest.center, radius: largest.radius, sources, exact: members.iter().all(|rim| rim.exact) });
    }
    marks.sort_by(|a, b| {
        a.sources
            .first()
            .zip(b.sources.first())
            .map_or(std::cmp::Ordering::Equal, |(a, b)| source_order(a, b))
            .then_with(|| a.center.x.total_cmp(&b.center.x))
            .then_with(|| a.center.y.total_cmp(&b.center.y))
            .then_with(|| a.radius.total_cmp(&b.radius))
    });
    Ok(marks)
}

/// A circle through the centres of holes laid evenly round it: a bolt circle.
#[derive(Clone, Debug, PartialEq)]
pub struct BoltCircle {
    pub center: Vec2,
    pub diameter: f64,
    /// The marks it passes through, by their index in the marks given, ascending. The circle is
    /// drawn while any one of them is: excluding some of its marks keeps it.
    pub holes: Vec<usize>,
    /// Those marks' sources.
    pub sources: Vec<ModelEdge>,
}

/// One placed body's marks that make no bolt circle, and why.
#[derive(Clone, Debug, PartialEq)]
pub struct NoBoltCircle {
    /// The body's name and its occurrence path; `None` for marks that name no source.
    pub body: Option<(String, Vec<u64>)>,
    /// How many hole centres the body has in the view, holes on one centre counted once.
    pub holes: usize,
    pub why: &'static str,
}

/// The bolt circles of one view's marks, and the bodies whose marks make none.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BoltCircles {
    pub circles: Vec<BoltCircle>,
    pub absent: Vec<NoBoltCircle>,
}

/// Why a body's holes make no bolt circle.
pub const FEWER_THAN_THREE: &str = "fewer than three hole centres";
pub const ON_NO_CIRCLE: &str = "neither the holes of one size nor all of its holes lie on one circle";
pub const UNEVEN: &str = "the holes on its circle are not evenly spaced round it";
pub const TOO_MANY: &str = "more than 64 holes on one circle";

/// A view's hole centres beyond the world's limits are not holes the spacing can read.
const BOLT_LIMIT: f64 = 1.0e9;

/// One hole centre of one body in the view: the marks of holes that line up along the view's
/// direction (a stack of plates, the two walls of a box section) fold onto one centre.
struct Centre {
    at: Vec2,
    world: [f64; 3],
    radius: f64,
    marks: Vec<usize>,
}

/// The bolt circles of `marks`, all the marks of one view in `basis` before any is excluded, so
/// that excluding a mark keeps its circle ([`BoltCircle::holes`]).
///
/// Each placed body is read on its own. Its marks on one centre in the view fold to one hole
/// centre. A circle is proposed by the hole centres of each size (by the mark's radius) when there
/// are three or more of them, and by all of the body's hole centres together; the kernel's
/// `hole_spacing` decides what lies on a circle, to the zone tolerance for the body's size. A
/// proposed circle then takes every one of the body's hole centres that lies on it, whatever its
/// size, so a counterbored hole or a ring of alternating sizes keeps its circle, and is drawn when
/// they are three to 64 and evenly round it. A row, a scatter, an uneven ring and a body with two
/// rings of one size in other places draw none. Two bodies with the same circle in the view (two
/// plates bolted together) draw it once. Everything that could make the spacing refuse (too few or
/// too many items, a value out of range, two items on one centre) is decided here first, so a
/// refusal from it is a real error and is returned.
///
/// # Errors
/// The spacing's refusal of input this function has already checked.
pub fn bolt_circles(marks: &[MarkCandidate], basis: &Plane) -> Result<BoltCircles> {
    use solidcraft_feature_holes::ops::hole_spacing::{MAX_ITEMS, Pattern, spacing, tolerance};
    let axis: [f64; 3] = basis.normal().into();
    let run = |items: &[&Centre]| -> Result<Spaced> {
        let items: Vec<([f64; 3], [f64; 3])> = items.iter().map(|c| (c.world, axis)).collect();
        let found = spacing(&items).map_err(|e| DocError::Invalid(format!("bolt circle: {e}")))?;
        let circle = found.circle.filter(|_| found.pattern == Pattern::Circle);
        Ok(Spaced { circle: circle.map(|c| (c.centre, c.diameter)), even: found.even })
    };
    let mut out = BoltCircles::default();
    for BodyCentres { body, centres, tol } in body_centres(marks, basis) {
        if centres.len() < 3 {
            out.absent.push(NoBoltCircle { body, holes: centres.len(), why: FEWER_THAN_THREE });
            continue;
        }
        // The proposers: each size's hole centres, then all of them.
        let mut proposers = by_size(&centres);
        if proposers.len() > 1 {
            proposers.push(centres.iter().collect());
        }
        let mut why = if proposers.iter().any(|class| class.len() > MAX_ITEMS) { TOO_MANY } else { ON_NO_CIRCLE };
        let mut proposed: Vec<(Vec2, f64)> = Vec::new();
        for class in proposers.iter().filter(|class| (3..=MAX_ITEMS).contains(&class.len())) {
            if let Some((centre, diameter)) = run(class)?.circle {
                let centre = basis.to_local(Vec3::new(centre[0], centre[1], centre[2]));
                let radius = diameter / 2.0;
                if centre.is_finite()
                    && radius.is_finite()
                    && radius > 0.0
                    && !proposed.iter().any(|(at, r)| at.dist(centre) <= tol && (r - radius).abs() <= tol)
                {
                    proposed.push((centre, radius));
                }
            }
        }
        let mut drawn = false;
        for (centre, radius) in proposed {
            let on: Vec<&Centre> = centres.iter().filter(|c| (c.at.dist(centre) - radius).abs() <= tol).collect();
            if on.len() < 3 {
                continue;
            }
            if on.len() > MAX_ITEMS {
                why = TOO_MANY;
                continue;
            }
            let spaced = run(&on)?;
            let Some((at, diameter)) = spaced.circle.filter(|_| spaced.even) else {
                why = UNEVEN;
                continue;
            };
            let center = basis.to_local(Vec3::new(at[0], at[1], at[2]));
            if !center.is_finite() || !diameter.is_finite() || diameter <= 0.0 {
                continue;
            }
            let mut holes: Vec<usize> = on.iter().flat_map(|c| c.marks.iter().copied()).collect();
            holes.sort_unstable();
            let mut sources: Vec<_> = holes.iter().filter_map(|i| marks.get(*i)).flat_map(|m| m.sources.iter().cloned()).collect();
            sources.sort_by(source_order);
            sources.dedup();
            drawn = true;
            // Bodies with this circle in the view (two plates bolted together) share it.
            let same = |c: &BoltCircle| {
                let tol = tolerance(c.diameter.max(diameter));
                c.center.dist(center) <= tol && (c.diameter - diameter).abs() <= tol
            };
            match out.circles.iter_mut().find(|c| same(c)) {
                Some(c) => {
                    c.holes.extend(holes);
                    c.holes.sort_unstable();
                    c.holes.dedup();
                    c.sources.extend(sources);
                    c.sources.sort_by(source_order);
                    c.sources.dedup();
                }
                None => out.circles.push(BoltCircle { center, diameter, holes, sources }),
            }
        }
        if !drawn {
            out.absent.push(NoBoltCircle { body, holes: centres.len(), why });
        }
    }
    Ok(out)
}

/// What one spacing call says of a bolt circle: its centre and diameter where the centres lie on
/// one circle, and whether they are evenly spaced.
struct Spaced {
    circle: Option<([f64; 3], f64)>,
    even: bool,
}

/// One placed body's hole centres in a view ([`body_centres`]).
struct BodyCentres {
    /// The body's name and its occurrence path; `None` for marks that name no source.
    body: Option<(String, Vec<u64>)>,
    centres: Vec<Centre>,
    /// How far apart two of its centres may be and still be one place, or off a line or a circle.
    tol: f64,
}

/// The hole centres of each placed body among `marks` in `basis`, read for bolt circles and hole
/// grids: a mark that isn't finite, has no size or lies beyond the world's limits is left out, and
/// the marks on one centre in the view fold to one hole centre, of the smallest radius among them.
fn body_centres(marks: &[MarkCandidate], basis: &Plane) -> Vec<BodyCentres> {
    use solidcraft_feature_holes::ops::hole_spacing::tolerance;
    type Owner = Option<(String, u64, Vec<u64>)>;
    let mut owners = std::collections::BTreeMap::<Owner, Vec<(usize, [f64; 3])>>::new();
    for (index, mark) in marks.iter().enumerate() {
        let world: [f64; 3] = basis.to_world(mark.center).into();
        if !mark.center.is_finite() || !mark.radius.is_finite() || mark.radius <= 0.0 || world.iter().any(|x| !x.is_finite() || x.abs() > BOLT_LIMIT)
        {
            continue;
        }
        let owner = mark.sources.first().map(|edge| (edge.body.clone(), edge.origin_feature, edge.path.clone()));
        owners.entry(owner).or_default().push((index, world));
    }
    let mut out = Vec::new();
    for (owner, members) in owners {
        let body = owner.as_ref().map(|(name, _, path)| (name.clone(), path.clone()));
        let mut extent = 0.0f64;
        for (i, (a, _)) in members.iter().enumerate() {
            for (b, _) in members.iter().skip(i + 1) {
                if let (Some(a), Some(b)) = (marks.get(*a), marks.get(*b)) {
                    extent = extent.max(a.center.dist(b.center));
                }
            }
        }
        // The spacing's tolerance for any of these centres is at most this (it never falls as the
        // size grows, and no set of them is wider than twice the widest pair here, whatever the
        // rounding between the view's and the world's coordinates), so centres left apart are
        // never one place to it.
        let tol = tolerance(2.0 * extent);
        let mut centres: Vec<Centre> = Vec::new();
        for (index, world) in members {
            let Some(mark) = marks.get(index) else { continue };
            match centres.iter_mut().find(|c| c.at.dist(mark.center) <= tol) {
                Some(c) => {
                    c.radius = c.radius.min(mark.radius);
                    c.marks.push(index);
                }
                None => centres.push(Centre { at: mark.center, world, radius: mark.radius, marks: vec![index] }),
            }
        }
        out.push(BodyCentres { body, centres, tol });
    }
    out
}

/// `centres` in classes of one size, smallest first.
fn by_size(centres: &[Centre]) -> Vec<Vec<&Centre>> {
    let mut sized: Vec<&Centre> = centres.iter().collect();
    sized.sort_by(|a, b| a.radius.total_cmp(&b.radius));
    let mut classes: Vec<Vec<&Centre>> = Vec::new();
    for c in sized {
        match classes.last_mut() {
            Some(class) if class.first().is_some_and(|first| close_length(first.radius, c.radius)) => class.push(c),
            _ => classes.push(vec![c]),
        }
    }
    classes
}

/// A centre line through one row or one column of a hole grid ([`grid_lines`]).
#[derive(Clone, Debug, PartialEq)]
pub struct GridLine {
    /// Its ends: the centres of the first and the last hole on it, in the view's plane.
    pub ends: [Vec2; 2],
    /// The radius of the hole at each end, in model millimetres: the smallest rim on its centre.
    pub radii: [f64; 2],
    /// The marks on it, by their index in the marks given, ascending. It is drawn while any one of
    /// them is, as a bolt circle is.
    pub holes: Vec<usize>,
}

/// The centre lines of the hole grids among `marks`, all the marks of one view in `basis` before
/// any is excluded: one through each row and each column of holes laid out as a full rectangular
/// grid, or along a row of three or more evenly spaced ([`cad_geom::circle_points::hole_grid`]).
///
/// Each placed body is read on its own, its marks on one centre folded as [`bolt_circles`] folds
/// them. All of the body's hole centres are tried as one grid first, so a counterbored hole or
/// rows of alternating sizes keep theirs; when they make none, the hole centres of each size are
/// tried on their own, so a grid of small holes round a large one still gets its lines. A place
/// missing, a stagger, a scatter or a ring make none. Two bodies with the same line in the view
/// (two plates bolted together) draw it once.
pub fn grid_lines(marks: &[MarkCandidate], basis: &Plane) -> Vec<GridLine> {
    use cad_geom::circle_points::hole_grid;
    let mut out: Vec<GridLine> = Vec::new();
    for BodyCentres { centres, tol, .. } in body_centres(marks, basis) {
        let all: Vec<&Centre> = centres.iter().collect();
        let points = |class: &[&Centre]| class.iter().map(|c| c.at).collect::<Vec<_>>();
        let grids: Vec<(Vec<&Centre>, _)> = match hole_grid(&points(&all), tol) {
            Some(grid) => vec![(all, grid)],
            None => by_size(&centres).into_iter().filter_map(|class| hole_grid(&points(&class), tol).map(|grid| (class, grid))).collect(),
        };
        for (class, grid) in grids {
            for (ends, on) in grid.lines() {
                let on: Vec<&Centre> = on.iter().filter_map(|k| class.get(*k).copied()).collect();
                let (Some(first), Some(last)) = (on.first(), on.last()) else { continue };
                let radii = [first.radius, last.radius];
                let mut holes: Vec<usize> = on.iter().flat_map(|c| c.marks.iter().copied()).collect();
                holes.sort_unstable();
                // Bodies with this line in the view (two plates bolted together) share it.
                let same = |line: &GridLine| {
                    let [a, b] = line.ends;
                    (a.dist(ends[0]) <= tol && b.dist(ends[1]) <= tol) || (a.dist(ends[1]) <= tol && b.dist(ends[0]) <= tol)
                };
                match out.iter_mut().find(|line| same(line)) {
                    Some(line) => {
                        line.holes.extend(holes);
                        line.holes.sort_unstable();
                        line.holes.dedup();
                    }
                    None => out.push(GridLine { ends, radii, holes }),
                }
            }
        }
    }
    out
}

/// The largest radius limit a drawing's automatic centre marks take, in model millimetres.
pub const MAX_RADIUS_LIMIT_MM: f64 = 1.0e6;

/// Which automatic centre marks and lines a view draws: the kinds, and the sizes of the marks seen
/// face on. A view sets its own ([`AutoMarks::kinds`]), or follows its parent's, then the drawing's
/// ([`Drawing::auto_kinds`]). [`AutoKinds::DEFAULT`] is what every view drew before it had any.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AutoKinds {
    /// Marks on round holes seen face on: rims that run round a hole the kernel reads.
    pub holes: bool,
    /// Marks on the other round edges seen face on (bosses, shaft ends, revolved parts) and on
    /// arcs ([`AutoKinds::min_arc_deg`]).
    pub rounds: bool,
    /// Centre lines along the round features seen from the side.
    pub axes: bool,
    /// Bolt circles through holes laid evenly round one circle.
    pub bolt_circles: bool,
    /// Centre lines through each row and column of holes laid out as a full rectangular grid,
    /// and along a row of three or more evenly spaced ([`grid_lines`]). Off unless a drawing or a
    /// view turns them on, so every view draws what it drew before.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub patterns: bool,
    /// The smallest radius a mark is drawn for, in model millimetres.
    pub min_radius_mm: f64,
    /// The largest radius a mark is drawn for, in model millimetres; none: no upper limit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_radius_mm: Option<f64>,
    /// How much of its circle, in degrees, an arc that isn't a hole's covers to get a mark at its
    /// centre: 90 takes a fillet's quarter arc, 180 a slot's end, 360 whole circles only.
    pub min_arc_deg: f64,
}

impl Default for AutoKinds {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl AutoKinds {
    /// What a view with no kinds of its own, its parents' or its drawing's draws, as every view did
    /// before: every kind but hole grids' lines, any radius, whole circles only.
    pub const DEFAULT: Self = Self {
        holes: true,
        rounds: true,
        axes: true,
        bolt_circles: true,
        patterns: false,
        min_radius_mm: 0.0,
        max_radius_mm: None,
        min_arc_deg: 360.0,
    };

    fn is_default(&self) -> bool {
        *self == Self::DEFAULT
    }

    /// Whether a mark seen face on, of `radius` model millimetres, is drawn: a round hole's when
    /// `hole`. A radius at a limit is within it.
    pub fn keeps_mark(&self, radius: f64, hole: bool) -> bool {
        let within = |limit: f64, inside: bool| inside || close_length(radius, limit);
        (if hole { self.holes } else { self.rounds })
            && within(self.min_radius_mm, radius >= self.min_radius_mm)
            && self.max_radius_mm.is_none_or(|max| within(max, radius <= max))
    }

    /// The least an arc that isn't a hole's covers to get a mark, in radians ([`arc_candidates`]).
    /// None when only whole circles get one, or when marks on round edges are off.
    pub fn min_arc(&self) -> Option<f64> {
        (self.rounds && self.min_arc_deg < 360.0).then(|| self.min_arc_deg.to_radians())
    }

    /// Refuses limits out of range: radii 0 to [`MAX_RADIUS_LIMIT_MM`], the largest above 0 and not
    /// below the smallest, and an arc of 0 to 360 degrees.
    pub fn check(&self) -> Result<()> {
        let radius = |r: f64| r.is_finite() && (0.0..=MAX_RADIUS_LIMIT_MM).contains(&r);
        let largest = |max: f64| radius(max) && max > 0.0 && max >= self.min_radius_mm;
        require(radius(self.min_radius_mm) && self.max_radius_mm.is_none_or(largest), || {
            format!("automatic centre mark radius limits are 0 to {MAX_RADIUS_LIMIT_MM} mm, the largest above 0 and not below the smallest")
        })?;
        let arc = self.min_arc_deg;
        require(arc.is_finite() && (0.0..=360.0).contains(&arc), || "automatic centre mark arc limit is 0 to 360 degrees".into())
    }
}

/// A drawing's rule for automatic centre marks ([`Drawing::auto_centres`]): the kinds its views
/// draw unless they or their parents set their own, and whether new views start with them. Each
/// view turns its marks on or off itself, and its hidden marks are its own ([`AutoMarks`]).
/// [`AutoCentres::DEFAULT`] is what every drawing drew before it had a rule.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AutoCentres {
    /// New views start with automatic marks: a base view with them on, a view made from another
    /// as its parent has them. Off: every new view starts without them.
    pub new_views: bool,
    /// The kinds and sizes its views draw unless they or their parents set their own.
    #[serde(skip_serializing_if = "AutoKinds::is_default")]
    pub kinds: AutoKinds,
}

impl AutoCentres {
    /// What a drawing with no rule of its own draws, as every drawing did before: every kind, any
    /// radius, whole circles only, and new views without automatic marks.
    pub const DEFAULT: Self = Self { new_views: false, kinds: AutoKinds::DEFAULT };
}

impl Drawing {
    /// Its rule for automatic centre marks: its own, else [`AutoCentres::DEFAULT`].
    pub fn auto_centres(&self) -> AutoCentres {
        self.auto_centres.unwrap_or(AutoCentres::DEFAULT)
    }

    /// Sets its rule for automatic centre marks. The default is kept as none, so a drawing set back
    /// to it saves as before.
    pub fn set_auto_centres(&mut self, rule: AutoCentres) {
        self.auto_centres = (rule != AutoCentres::DEFAULT).then_some(rule);
    }

    /// The kinds view `id` takes from itself or its parents: its own ([`AutoMarks::kinds`]), else
    /// those of its nearest parent that sets any. None when none of them does, and for a view the
    /// drawing doesn't have. Read live, so a view follows a change to its parent's.
    pub fn inherited_kinds(&self, id: u64) -> Option<AutoKinds> {
        let mut view = self.view(id)?;
        // A chain is at most MAX_VIEW_DEPTH views; the bound also ends a loop a damaged file could make.
        for _ in 0..=super::view::MAX_VIEW_DEPTH {
            if let Some(kinds) = view.centre_marks.as_ref().and_then(|rule| rule.kinds) {
                return Some(kinds);
            }
            view = self.view(view.kind.parent()?)?;
        }
        None
    }

    /// The kinds and sizes of automatic marks view `id` draws: its own or its parents'
    /// ([`Drawing::inherited_kinds`]), else the drawing's ([`Drawing::auto_centres`]).
    pub fn auto_kinds(&self, id: u64) -> AutoKinds {
        self.inherited_kinds(id).unwrap_or(self.auto_centres().kinds)
    }

    /// The automatic marks view `id` starts with as it is made: none unless the drawing's rule
    /// starts new views with them ([`AutoCentres::new_views`]); then a base view's are on, and a
    /// view made from another has them as its parent does. Either way with no hidden marks: those
    /// stay each view's own. Read once, when the view is made, so no saved view ever changes; the
    /// engine leaves out a view whose marks can't be read (another design, a flat pattern).
    pub fn auto_marks_for_new(&self, id: u64) -> Option<AutoMarks> {
        if !self.auto_centres().new_views {
            return None;
        }
        let on = match self.view(id)?.kind.parent() {
            None => true,
            Some(parent) => self.view(parent)?.centre_marks.is_some(),
        };
        on.then(AutoMarks::default)
    }

    pub(super) fn check_auto_centres(&self) -> Result<()> {
        let Some(rule) = &self.auto_centres else { return Ok(()) };
        rule.kinds.check().map_err(|e| DocError::Invalid(format!("the drawing's {e}")))
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;
    use std::hint::black_box;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Instant;

    use solidcraft_kernel::api::{BackendError, BackendId, EdgeExact, Exported, FaceExact, HeldBody, HeldCurve, HeldMesh, HeldTopology};

    use super::*;

    fn ref_root(parents: &[usize], mut i: usize) -> usize {
        while let Some(&next) = parents.get(i) {
            if next == i {
                break;
            }
            i = next;
        }
        i
    }

    fn ref_join(parents: &mut [usize], a: usize, b: usize) {
        let (a, b) = (ref_root(parents, a), ref_root(parents, b));
        if a != b
            && let Some(slot) = parents.get_mut(b)
        {
            *slot = a;
        }
    }

    /// Verbatim original `O(E^2)` pairwise reference implementation of `group_candidates`.
    fn group_candidates_quadratic_reference(edges: &[CircularEdge]) -> Result<Vec<MarkCandidate>> {
        if edges.len() > MAX_GROUP_EDGES {
            return Err(DocError::Invalid(format!("more than {MAX_GROUP_EDGES} automatic-mark edges to group")));
        }
        let mut span_count = 0usize;
        for edge in edges {
            check_edge(&edge.edge)?;
            span_count = span_count.saturating_add(edge.spans.len());
            if !edge.center.is_finite()
                || !edge.radius.is_finite()
                || edge.radius <= 0.0
                || !edge.depth.is_finite()
                || edge.faces.len() > MAX_EDGE_FACES
                || edge.spans.is_empty()
                || edge.spans.len() > MAX_RIM_ARCS
                || edge
                    .spans
                    .iter()
                    .any(|(start, sweep)| !start.is_finite() || !sweep.is_finite() || *sweep == 0.0 || sweep.abs() > TAU + RIM_GAP_RADIANS)
                || span_count > MAX_GROUP_SPANS
            {
                return Err(DocError::Invalid("invalid or excessive automatic-mark candidate geometry".into()));
            }
        }
        let mut ordered = edges.to_vec();
        for edge in &mut ordered {
            edge.faces.sort_unstable();
            edge.faces.dedup();
        }
        ordered.sort_by(|a, b| source_order(&a.edge, &b.edge).then(a.index.cmp(&b.index)));
        let mut parents: Vec<usize> = (0..ordered.len()).collect();
        for (i, a) in ordered.iter().enumerate() {
            for (j, b) in ordered.iter().enumerate().skip(i + 1) {
                if same_owner(&a.edge, &b.edge)
                    && same_center(a.center, b.center, a.radius.max(b.radius))
                    && close_length(a.radius, b.radius)
                    && (a.depth - b.depth).abs() <= 1e-7 + a.radius.max(b.radius) * 1e-9
                    && shares_face(&a.faces, &b.faces)
                {
                    ref_join(&mut parents, i, j);
                }
            }
        }
        let mut components = std::collections::BTreeMap::<usize, Vec<&CircularEdge>>::new();
        for (i, edge) in ordered.iter().enumerate() {
            components.entry(ref_root(&parents, i)).or_default().push(edge);
        }
        let mut rims = Vec::new();
        for members in components.into_values() {
            let Some(first) = members.first() else { continue };
            let spans: Vec<_> = members.iter().flat_map(|edge| edge.spans.iter().copied()).collect();
            if spans.len() > MAX_RIM_ARCS {
                return Err(DocError::Invalid(format!("a rim has more than {MAX_RIM_ARCS} arcs")));
            }
            let mut bores = members.iter().filter_map(|edge| edge.bore);
            let one_bore = bores.next().is_some_and(|bore| bores.all(|other| other == bore));
            if !one_bore && !full_rim(&spans, RIM_GAP_RADIANS) {
                continue;
            }
            let mut sources: Vec<_> = members.iter().map(|edge| edge.edge.clone()).collect();
            sources.sort_by(source_order);
            sources.dedup();
            let mut faces: Vec<_> = members.iter().flat_map(|edge| edge.faces.iter().copied()).collect();
            faces.sort_unstable();
            faces.dedup();
            rims.push(Rim {
                center: first.center,
                radius: first.radius,
                owner: first.edge.clone(),
                sources,
                faces,
                exact: members.iter().all(|edge| edge.exact),
            });
        }
        let mut parents: Vec<usize> = (0..rims.len()).collect();
        for (i, a) in rims.iter().enumerate() {
            for (j, b) in rims.iter().enumerate().skip(i + 1) {
                if same_owner(&a.owner, &b.owner) && same_center(a.center, b.center, a.radius.max(b.radius)) && shares_face(&a.faces, &b.faces) {
                    ref_join(&mut parents, i, j);
                }
            }
        }
        let mut components = std::collections::BTreeMap::<usize, Vec<&Rim>>::new();
        for (i, rim) in rims.iter().enumerate() {
            components.entry(ref_root(&parents, i)).or_default().push(rim);
        }
        let mut marks = Vec::new();
        for members in components.into_values() {
            let Some(largest) = members.iter().max_by(|a, b| a.radius.total_cmp(&b.radius).then_with(|| source_order(&a.owner, &b.owner))) else {
                continue;
            };
            let mut sources: Vec<_> = members.iter().flat_map(|rim| rim.sources.iter().cloned()).collect();
            sources.sort_by(source_order);
            sources.dedup();
            marks.push(MarkCandidate { center: largest.center, radius: largest.radius, sources, exact: members.iter().all(|rim| rim.exact) });
        }
        marks.sort_by(|a, b| {
            a.sources
                .first()
                .zip(b.sources.first())
                .map_or(std::cmp::Ordering::Equal, |(a, b)| source_order(a, b))
                .then_with(|| a.center.x.total_cmp(&b.center.x))
                .then_with(|| a.center.y.total_cmp(&b.center.y))
                .then_with(|| a.radius.total_cmp(&b.radius))
        });
        Ok(marks)
    }

    fn assert_marks_bit_identical(actual: &[MarkCandidate], expected: &[MarkCandidate]) {
        assert_eq!(actual.len(), expected.len(), "mark count mismatch");
        for (idx, (a, e)) in actual.iter().zip(expected).enumerate() {
            assert_eq!(a.center.x.to_bits(), e.center.x.to_bits(), "mark {idx} center.x bits");
            assert_eq!(a.center.y.to_bits(), e.center.y.to_bits(), "mark {idx} center.y bits");
            assert_eq!(a.radius.to_bits(), e.radius.to_bits(), "mark {idx} radius bits");
            assert_eq!(a.sources, e.sources, "mark {idx} sources");
            assert_eq!(a.exact, e.exact, "mark {idx} exact");
        }
    }

    fn push_edge(
        edges: &mut Vec<CircularEdge>,
        body: &str,
        origin_feature: u64,
        path: &[u64],
        name: &str,
        faces: &[u32],
        center: Vec2,
        radius: f64,
        depth: f64,
        spans: Vec<(f64, f64)>,
        exact: bool,
        bore: Option<usize>,
    ) {
        let index = edges.len();
        edges.push(CircularEdge {
            edge: ModelEdge { body: body.into(), origin_feature, name: name.into(), path: path.to_vec() },
            index,
            faces: faces.to_vec(),
            center,
            radius,
            depth,
            spans,
            exact,
            bore,
        });
    }

    #[test]
    fn group_candidates_matches_quadratic_reference() {
        let mut edges = Vec::new();

        // 1. Large owner ("Plate", feature 1, path []) exceeding SMALL_GROUP_THRESHOLD and KD_LEAF_SIZE:
        //    - 2D grid + vertical column + horizontal row sharing top face 0 and bottom face 1.
        for h in 0..24usize {
            let col = (h % 6) as f64;
            let row = (h / 6) as f64;
            let center = Vec2::new(col * 15.0, row * 15.0);
            let wall = 100 + h as u32;
            let r = 3.0 + (h % 4) as f64;
            if h.is_multiple_of(3) {
                // Split top rim (2 half-arcs) + full bottom rim + larger coaxial counterbore.
                push_edge(&mut edges, "Plate", 1, &[], &format!("grid_{h}_top_a"), &[0, wall], center, r, 0.0, vec![(0.0, PI)], true, None);
                push_edge(
                    &mut edges,
                    "Plate",
                    1,
                    &[],
                    &format!("grid_{h}_top_b"),
                    &[0, wall],
                    center,
                    r,
                    0.0,
                    vec![(PI, PI)],
                    h.is_multiple_of(2),
                    None,
                );
                push_edge(&mut edges, "Plate", 1, &[], &format!("grid_{h}_bot"), &[1, wall], center, r, -10.0, vec![(0.0, TAU)], true, None);
                push_edge(&mut edges, "Plate", 1, &[], &format!("grid_{h}_cbore"), &[0, wall], center, r + 2.5, 0.0, vec![(0.0, TAU)], true, None);
            } else {
                push_edge(&mut edges, "Plate", 1, &[], &format!("grid_{h}_top"), &[0, wall], center, r, 0.0, vec![(0.0, TAU)], true, None);
                push_edge(&mut edges, "Plate", 1, &[], &format!("grid_{h}_bot"), &[1, wall], center, r, -10.0, vec![(0.0, TAU)], true, None);
            }
        }

        // Vertical column (constant x = 200.0) and horizontal row (constant y = 200.0) on shared face 0.
        for k in 0..20usize {
            push_edge(
                &mut edges,
                "Plate",
                1,
                &[],
                &format!("vcol_{k}"),
                &[0, 300 + k as u32],
                Vec2::new(200.0, k as f64 * 12.0),
                4.0,
                0.0,
                vec![(0.0, TAU)],
                true,
                None,
            );
            push_edge(
                &mut edges,
                "Plate",
                1,
                &[],
                &format!("hrow_{k}"),
                &[0, 350 + k as u32],
                Vec2::new(k as f64 * 12.0, 200.0),
                4.0,
                0.0,
                vec![(0.0, TAU)],
                true,
                None,
            );
        }

        // 2. Concentric circles (20 distinct radii at identical center on shared face 2)
        //    and stacked coaxial depths (20 distinct depths at identical center/radius on shared face 3).
        for k in 0..20usize {
            push_edge(
                &mut edges,
                "Plate",
                1,
                &[],
                &format!("concentric_{k}"),
                &[2],
                Vec2::new(-50.0, -50.0),
                1.0 + k as f64,
                0.0,
                vec![(0.0, TAU)],
                true,
                None,
            );
            push_edge(
                &mut edges,
                "Plate",
                1,
                &[],
                &format!("stacked_{k}"),
                &[3],
                Vec2::new(-80.0, -80.0),
                5.0,
                -(k as f64) * 3.0,
                vec![(0.0, TAU)],
                true,
                None,
            );
        }

        // 3. Exact duplicate arcs on one rim (24 pieces at identical geometry on face 0) + -0.0 / +0.0 mix.
        let piece_sweep = TAU / 24.0;
        for k in 0..24usize {
            let cx = if k.is_multiple_of(2) { -0.0 } else { 0.0 };
            let depth = if k.is_multiple_of(2) { -0.0 } else { 0.0 };
            push_edge(
                &mut edges,
                "Plate",
                1,
                &[],
                &format!("dup_rim_{k}"),
                &[0, 500],
                Vec2::new(cx, -120.0),
                7.5,
                depth,
                vec![(k as f64 * piece_sweep, piece_sweep)],
                true,
                None,
            );
        }

        // 4. Huge radius + tiny coaxial hole separated by 5e-4 (inside huge's 1e-3 tol, outside tiny's 1e-7 tol).
        push_edge(&mut edges, "Plate", 1, &[], "huge_flange", &[0, 600], Vec2::new(500.0, 500.0), 1.0e6, 0.0, vec![(0.0, TAU)], true, None);
        push_edge(&mut edges, "Plate", 1, &[], "tiny_pilot", &[0, 600], Vec2::new(500.0 + 5.0e-4, 500.0), 2.0, -5.0, vec![(0.0, TAU)], true, None);

        // 5. Borderline center, radius, and depth tolerances (just inside vs just outside).
        let base_c = Vec2::new(300.0, -300.0);
        let r_b = 10.0;
        let tol_b = 1e-7 + r_b * 1e-9;
        push_edge(&mut edges, "Plate", 1, &[], "border_a", &[0, 700], base_c, r_b, 0.0, vec![(0.0, PI)], true, None);
        push_edge(
            &mut edges,
            "Plate",
            1,
            &[],
            "border_in_center",
            &[0, 700],
            Vec2::new(base_c.x + tol_b * 0.95, base_c.y),
            r_b + tol_b * 0.9,
            tol_b * 0.9,
            vec![(PI, PI)],
            true,
            None,
        );
        push_edge(
            &mut edges,
            "Plate",
            1,
            &[],
            "border_out_center",
            &[0, 700],
            Vec2::new(base_c.x + tol_b * 1.05, base_c.y),
            r_b,
            0.0,
            vec![(0.0, TAU)],
            true,
            None,
        );
        push_edge(&mut edges, "Plate", 1, &[], "border_out_depth", &[0, 700], base_c, r_b, tol_b * 1.05, vec![(0.0, TAU)], true, None);
        // Isolated strictly-outside center pair (must remain separate marks).
        let sep_c = Vec2::new(350.0, -300.0);
        push_edge(&mut edges, "Plate", 1, &[], "border_sep_a", &[0, 701], sep_c, r_b, 0.0, vec![(0.0, TAU)], true, None);
        push_edge(
            &mut edges,
            "Plate",
            1,
            &[],
            "border_sep_out",
            &[0, 701],
            Vec2::new(sep_c.x + tol_b * 1.05, sep_c.y),
            r_b,
            0.0,
            vec![(0.0, TAU)],
            true,
            None,
        );

        // 6. Multi-hop face chain across rims (710-711, 711-712, 712-713) + disjoint-face coincident singleton.
        let chain_c = Vec2::new(-200.0, 200.0);
        push_edge(&mut edges, "Plate", 1, &[], "chain_0", &[710, 711], chain_c, 4.0, 0.0, vec![(0.0, TAU)], true, None);
        push_edge(&mut edges, "Plate", 1, &[], "chain_1", &[711, 712], chain_c, 6.0, -5.0, vec![(0.0, TAU)], true, None);
        push_edge(&mut edges, "Plate", 1, &[], "chain_2", &[712, 713], chain_c, 8.0, -10.0, vec![(0.0, TAU)], true, None);
        push_edge(&mut edges, "Plate", 1, &[], "disjoint_same_pos", &[799], chain_c, 8.0, -10.0, vec![(0.0, TAU)], true, None);

        // 7. Singletons, incomplete rims, keyway bores (matching & conflicting).
        push_edge(&mut edges, "Plate", 1, &[], "incomplete_none", &[800], Vec2::new(11.0, -11.0), 3.0, 0.0, vec![(0.0, PI / 2.0)], true, None);
        push_edge(&mut edges, "Plate", 1, &[], "keyway_a", &[801], Vec2::new(22.0, -22.0), 3.0, 0.0, vec![(0.2, PI - 0.2)], true, Some(4));
        push_edge(&mut edges, "Plate", 1, &[], "keyway_b", &[801], Vec2::new(22.0, -22.0), 3.0, 0.0, vec![(PI, PI - 0.2)], true, None);
        push_edge(&mut edges, "Plate", 1, &[], "conflict_a", &[802], Vec2::new(33.0, -33.0), 3.0, 0.0, vec![(0.2, PI - 0.2)], true, Some(5));
        push_edge(&mut edges, "Plate", 1, &[], "conflict_b", &[802], Vec2::new(33.0, -33.0), 3.0, 0.0, vec![(PI, PI - 0.2)], true, Some(6));

        // 8. Mixed owners (different body, different origin_feature, different occurrence paths) at coincident coordinates.
        push_edge(&mut edges, "Plate", 1, &[1], "inst1_a", &[0, 100], Vec2::new(0.0, 0.0), 3.0, 0.0, vec![(0.0, TAU)], true, None);
        push_edge(&mut edges, "Plate", 1, &[1], "inst1_b", &[1, 100], Vec2::new(0.0, 0.0), 5.0, -10.0, vec![(0.0, TAU)], true, None);
        push_edge(&mut edges, "Plate", 1, &[1, 2], "inst12", &[0, 100], Vec2::new(0.0, 0.0), 3.0, 0.0, vec![(0.0, TAU)], true, None);
        push_edge(&mut edges, "Plate", 2, &[], "feat2", &[0, 100], Vec2::new(0.0, 0.0), 3.0, 0.0, vec![(0.0, TAU)], true, None);
        push_edge(&mut edges, "Cover", 1, &[], "cover_a", &[0, 100], Vec2::new(0.0, 0.0), 3.0, 0.0, vec![(0.0, PI)], true, None);
        push_edge(&mut edges, "Cover", 1, &[], "cover_b", &[0, 100], Vec2::new(0.0, 0.0), 3.0, 0.0, vec![(PI, PI)], false, None);

        // 9. Exact duplicate ModelEdge entries on the same rim.
        push_edge(&mut edges, "Cover", 1, &[], "cover_dup", &[9, 10], Vec2::new(40.0, 40.0), 2.5, 0.0, vec![(0.0, PI)], true, None);
        push_edge(&mut edges, "Cover", 1, &[], "cover_dup", &[9, 11], Vec2::new(40.0, 40.0), 2.5, 0.0, vec![(PI, PI)], true, None);

        let expected = group_candidates_quadratic_reference(&edges).unwrap();
        let actual = group_candidates(&edges).unwrap();
        assert_marks_bit_identical(&actual, &expected);
        assert!(!actual.is_empty());

        // Deterministic shuffle must produce the exact same bit-identical result.
        let mut shuffled = edges.clone();
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        for i in (1..shuffled.len()).rev() {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            let j = (seed as usize) % (i + 1);
            shuffled.swap(i, j);
        }
        let actual_shuffled = group_candidates(&shuffled).unwrap();
        assert_marks_bit_identical(&actual_shuffled, &expected);

        // Empty input and validation errors match reference.
        assert_marks_bit_identical(&group_candidates(&[]).unwrap(), &group_candidates_quadratic_reference(&[]).unwrap());
        let mut bad = edges[..1].to_vec();
        bad[0].center.x = f64::NAN;
        assert!(group_candidates(&bad).is_err());
        assert!(group_candidates_quadratic_reference(&bad).is_err());
    }

    fn build_plate_hole_workload(edge_count: usize) -> Vec<CircularEdge> {
        assert!(edge_count.is_multiple_of(16));
        let full_holes = (edge_count * 3) / 8;
        let split_holes = edge_count / 16;
        let mut edges = Vec::with_capacity(edge_count);
        let cols = 32usize;
        for h in 0..full_holes {
            let center = Vec2::new((h % cols) as f64 * 10.0, (h / cols) as f64 * 10.0);
            let wall = 10 + h as u32;
            let r = 2.0 + (h % 5) as f64 * 0.5;
            push_edge(&mut edges, "Plate", 1, &[], &format!("h{h:04}_t"), &[0, wall], center, r, 0.0, vec![(0.0, TAU)], true, None);
            push_edge(&mut edges, "Plate", 1, &[], &format!("h{h:04}_b"), &[1, wall], center, r, -12.0, vec![(0.0, TAU)], true, None);
        }
        for s in 0..split_holes {
            let h = full_holes + s;
            let center = Vec2::new((h % cols) as f64 * 10.0, (h / cols) as f64 * 10.0);
            let wall = 10 + h as u32;
            let r = 3.5 + (s % 3) as f64;
            push_edge(&mut edges, "Plate", 1, &[], &format!("s{s:04}_ta"), &[0, wall], center, r, 0.0, vec![(0.0, PI)], true, None);
            push_edge(&mut edges, "Plate", 1, &[], &format!("s{s:04}_tb"), &[0, wall], center, r, 0.0, vec![(PI, PI)], true, None);
            push_edge(&mut edges, "Plate", 1, &[], &format!("s{s:04}_ba"), &[1, wall], center, r, -12.0, vec![(0.0, PI)], true, None);
            push_edge(&mut edges, "Plate", 1, &[], &format!("s{s:04}_bb"), &[1, wall], center, r, -12.0, vec![(PI, PI)], true, None);
        }
        assert_eq!(edges.len(), edge_count);
        edges
    }

    /// Arcs short of a whole circle get a mark at their centre when they cover at least the limit
    /// (#32487): a fillet's front and back quarter arcs, which share its face, are one mark at 90
    /// degrees and none at 120; a slot's half circle is one at either. Whole rims and holes (a hole
    /// a keyway interrupts too) are never arcs, and a limit outside 0 to a full turn is refused.
    #[test]
    fn arc_candidates_keep_partial_rims_from_the_arc_limit() {
        let mut edges = Vec::new();
        let (corner, slot) = (Vec2::new(10.0, 10.0), Vec2::new(50.0, 50.0));
        push_edge(&mut edges, "Plate", 1, &[], "fillet_front", &[0, 5], corner, 10.0, 0.0, vec![(PI, PI / 2.0)], true, None);
        push_edge(&mut edges, "Plate", 1, &[], "fillet_back", &[1, 5], corner, 10.0, -20.0, vec![(PI, PI / 2.0)], true, None);
        push_edge(&mut edges, "Plate", 1, &[], "slot_end", &[0, 6], slot, 4.0, 0.0, vec![(-PI / 2.0, PI)], true, None);
        push_edge(&mut edges, "Plate", 1, &[], "rim", &[0, 7], Vec2::new(80.0, 20.0), 3.0, 0.0, vec![(0.0, TAU)], true, None);
        push_edge(&mut edges, "Plate", 1, &[], "keyway", &[0, 8], Vec2::new(80.0, 80.0), 6.0, 0.0, vec![(0.4, TAU - 0.8)], true, Some(0));
        let found = |marks: Vec<MarkCandidate>| marks.into_iter().map(|m| (m.center, m.radius, m.sources.len())).collect::<Vec<_>>();
        assert_eq!(found(arc_candidates(&edges, PI / 2.0).unwrap()), vec![(corner, 10.0, 2), (slot, 4.0, 1)], "the fillet once, and the slot's end");
        assert_eq!(found(arc_candidates(&edges, 120f64.to_radians()).unwrap()), vec![(slot, 4.0, 1)]);
        assert!(arc_candidates(&edges, TAU).unwrap().is_empty(), "nothing short of whole covers a full turn");
        assert_eq!(group_candidates(&edges).unwrap().len(), 2, "the rim and the keyed hole stay whole-rim marks");
        for bad in [-0.1, TAU + 0.1, f64::NAN] {
            assert!(arc_candidates(&edges, bad).is_err(), "{bad}");
        }
    }

    /// Which marks a view's kinds keep (#32487). The default keeps every one, as before. The kinds
    /// tell holes from other round edges by the kernel's bores. A radius at a limit is within it.
    /// Arcs are read only when the kinds take them and take round edges.
    #[test]
    fn marks_are_kept_by_kind_and_radius() {
        let mut edges = Vec::new();
        push_edge(&mut edges, "Plate", 1, &[], "hole", &[0, 5], Vec2::new(0.0, 0.0), 3.0, 0.0, vec![(0.0, TAU)], true, Some(0));
        push_edge(&mut edges, "Plate", 1, &[], "boss", &[0, 6], Vec2::new(40.0, 0.0), 8.0, 0.0, vec![(0.0, TAU)], true, None);
        let marks = group_candidates(&edges).unwrap();
        let kinds: Vec<(f64, bool)> = marks.iter().map(|m| m.radius).zip(hole_marks(&marks, &edges)).collect();
        assert_eq!(kinds, vec![(8.0, false), (3.0, true)], "the boss, then the hole");
        let kept = |rule: AutoKinds| kinds.iter().filter(|(r, hole)| rule.keeps_mark(*r, *hole)).map(|(r, _)| *r).collect::<Vec<_>>();
        assert_eq!(kept(AutoKinds::DEFAULT), vec![8.0, 3.0], "every mark, as before");
        assert_eq!(kept(AutoKinds { holes: false, ..AutoKinds::DEFAULT }), vec![8.0]);
        assert_eq!(kept(AutoKinds { rounds: false, ..AutoKinds::DEFAULT }), vec![3.0]);
        let exactly = AutoKinds { min_radius_mm: 3.0, max_radius_mm: Some(3.0), ..AutoKinds::DEFAULT };
        assert_eq!(kept(exactly), vec![3.0], "a limit holds its own radius");
        assert_eq!(kept(AutoKinds { min_radius_mm: 3.0 + 1e-6, ..AutoKinds::DEFAULT }), vec![8.0]);
        assert_eq!(kept(AutoKinds { max_radius_mm: Some(7.999), ..AutoKinds::DEFAULT }), vec![3.0]);
        assert!(!AutoKinds::DEFAULT.keeps_mark(f64::NAN, true));
        assert_eq!(AutoKinds::DEFAULT.min_arc(), None, "whole circles only");
        let quarter = AutoKinds { min_arc_deg: 90.0, ..AutoKinds::DEFAULT };
        assert!(quarter.min_arc().is_some_and(|least| (least - PI / 2.0).abs() < 1e-12));
        assert_eq!(AutoKinds { rounds: false, ..quarter }.min_arc(), None, "no arcs without round edges");
        assert!(AutoKinds::DEFAULT.check().is_ok() && quarter.check().is_ok());
        for bad in [
            AutoKinds { min_radius_mm: -1.0, ..AutoKinds::DEFAULT },
            AutoKinds { min_radius_mm: f64::NAN, ..AutoKinds::DEFAULT },
            AutoKinds { max_radius_mm: Some(0.0), ..AutoKinds::DEFAULT },
            AutoKinds { max_radius_mm: Some(MAX_RADIUS_LIMIT_MM + 1.0), ..AutoKinds::DEFAULT },
            AutoKinds { min_radius_mm: 5.0, max_radius_mm: Some(4.0), ..AutoKinds::DEFAULT },
            AutoKinds { min_arc_deg: -1.0, ..AutoKinds::DEFAULT },
            AutoKinds { min_arc_deg: 361.0, ..AutoKinds::DEFAULT },
            AutoKinds { min_arc_deg: f64::INFINITY, ..AutoKinds::DEFAULT },
        ] {
            assert!(bad.check().unwrap_err().to_string().contains("automatic centre mark"), "{bad:?}");
        }
    }

    #[test]
    #[ignore = "benchmark: run explicitly with -- --ignored --nocapture"]
    fn bench_drawing_auto_marks_group_candidates_scaling() {
        const ITERS: usize = 10;
        for edge_count in [512usize, 1024, MAX_GROUP_EDGES] {
            let edges = build_plate_hole_workload(edge_count);
            let expected_groups = (edge_count * 7) / 16;
            // Warmup once before timing.
            let warm = group_candidates(black_box(&edges)).unwrap();
            assert_eq!(warm.len(), expected_groups);

            let start = Instant::now();
            let mut checksum = 0u64;
            let mut last_groups = 0usize;
            for _ in 0..ITERS {
                let marks = group_candidates(black_box(&edges)).unwrap();
                last_groups = marks.len();
                for m in &marks {
                    checksum = checksum
                        .wrapping_mul(1_099_511_628_211)
                        .wrapping_add(m.center.x.to_bits() ^ m.center.y.to_bits().rotate_left(17) ^ m.radius.to_bits().rotate_left(33))
                        .wrapping_add(m.sources.len() as u64);
                }
            }
            let total_ms = start.elapsed().as_secs_f64() * 1e3;
            let per_iter_ms = total_ms / ITERS as f64;
            assert_eq!(last_groups, expected_groups);
            println!(
                "bench_drawing_auto_marks_group_candidates_scaling E={edge_count} iters={ITERS} total_ms={total_ms:.3} per_iter_ms={per_iter_ms:.3} groups={last_groups} checksum={checksum:#018x}"
            );
        }
    }

    /// A body in a kernel that answers for its faces, edges, vertices and mesh, and gives no record. It
    /// gives no curve for the edge `without`.
    #[derive(Debug)]
    struct NoRecord {
        body: solidcraft_kernel::Body,
        topology: HeldTopology,
        without: Option<usize>,
        asked: Arc<AtomicUsize>,
    }

    /// An edge's exact curve, as [`NoRecord`] gives it.
    #[derive(Debug)]
    struct Exact(EdgeExact);

    impl HeldCurve for Exact {
        fn interval(&self) -> [f64; 2] {
            self.0.interval
        }
        fn point(&self, _t: f64) -> Option<[f64; 3]> {
            None
        }
        fn tangent(&self, _t: f64) -> Option<[f64; 3]> {
            None
        }
        fn exact(&self) -> Option<EdgeExact> {
            Some(self.0.clone())
        }
    }

    impl HeldBody for NoRecord {
        fn backend(&self) -> BackendId {
            BackendId("no record")
        }
        fn export(&self) -> std::result::Result<Exported, BackendError> {
            self.asked.fetch_add(1, Ordering::Relaxed);
            Err(BackendError::Failed("this kernel gives no record".into()))
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn tolerance(&self) -> Option<f64> {
            Some(self.body.tolerance())
        }
        fn topology(&self) -> Option<std::result::Result<HeldTopology, BackendError>> {
            Some(Ok(self.topology.clone()))
        }
        fn face_exact(&self, face: u64) -> Option<std::result::Result<FaceExact, BackendError>> {
            self.body.face_exact(usize::try_from(face).ok()?).map(Ok)
        }
        fn edge_curve(&self, edge: u64) -> Option<std::result::Result<Box<dyn HeldCurve>, BackendError>> {
            let edge = usize::try_from(edge).ok().filter(|e| Some(*e) != self.without)?;
            Some(Ok(Box::new(Exact(self.body.edge_exact(edge)?))))
        }
        fn vertex_point(&self, vertex: u64) -> Option<std::result::Result<[f64; 3], BackendError>> {
            self.body.vertex_point(usize::try_from(vertex).ok()?).map(|p| Ok(p.into()))
        }
        fn tessellate(&self, chord: f64, _angle: Option<f64>) -> Option<std::result::Result<HeldMesh, BackendError>> {
            let mesh = self.body.mesh(&solidcraft_kernel::MeshTolerance::chord(chord)).ok()?;
            Some(Ok(HeldMesh {
                positions: mesh.positions.into_iter().map(Into::into).collect(),
                normals: mesh.normals.into_iter().map(Into::into).collect(),
                triangles: mesh.triangles,
                tri_face: mesh.tri_face.into_iter().map(u64::from).collect(),
                edges: mesh.edges.into_iter().map(|line| line.into_iter().map(Into::into).collect()).collect(),
                edge_faces: mesh.edge_faces.iter().map(|faces| faces.iter().map(|&f| u64::from(f)).collect()).collect(),
                edge_ids: self.topology.edges.iter().map(|edge| edge.id).collect(),
                ..HeldMesh::default()
            }))
        }
    }

    /// `body` held by [`NoRecord`], and how often its record was asked for.
    fn without_record(body: &solidcraft_kernel::Body, without: Option<usize>) -> (solidcraft_kernel::Body, Arc<AtomicUsize>) {
        let topology = solidcraft_kernel::api::topology::of_record(body.try_record().unwrap());
        let asked = Arc::new(AtomicUsize::new(0));
        let held = NoRecord { body: body.clone(), topology, without, asked: asked.clone() };
        (solidcraft_kernel::Body::held(Arc::new(held)), asked)
    }

    /// The centre lines of `body`, its faces named by their numbers, seen along -Y.
    fn lines_from_the_front(body: &solidcraft_kernel::Body) -> Result<Vec<LineCandidate>> {
        let mut b = ModelBody::new("Part".into(), body.clone(), 1);
        b.names = crate::naming::NameCell::known(Arc::new((0..body.face_count()).map(|i| format!("F1:face:{i}")).collect()));
        axis_lines(&b, &[], &Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z })
    }

    /// A shaft of `radius` along Z from `from` to `to`.
    fn shaft(radius: f64, from: f64, to: f64) -> solidcraft_kernel::Body {
        solidcraft_kernel::cylinder(Vec3::new(0.0, 0.0, from), Vec3::Z, radius, to - from).unwrap()
    }

    fn made(a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body, op: solidcraft_kernel::BoolOp) -> solidcraft_kernel::Body {
        solidcraft_kernel::boolean(a, b, op).unwrap().unwrap()
    }

    /// Bodies with round features, and for each feature the two ends of its axis, how far past them its
    /// line may go, and how many rims name it.
    #[allow(clippy::type_complexity)]
    fn round_bodies() -> Vec<(&'static str, solidcraft_kernel::Body, Vec<([Vec3; 2], f64, usize)>)> {
        use solidcraft_kernel::BoolOp::{Cut, Union};
        let up = |to: f64| [Vec3::ZERO, Vec3::new(0.0, 0.0, to)];
        let section = cad_values::Loop2::polygon(&[Vec2::ZERO, Vec2::new(4.0, 0.0), Vec2::new(1.0, 6.0), Vec2::new(0.0, 6.0)]);
        let region = cad_values::Region2 { outer: section, holes: vec![] };
        let cone = solidcraft_kernel::revolve(&Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z }, &[region], Vec2::ZERO, Vec2::Y, TAU);
        let beside = solidcraft_kernel::box_solid(Vec3::new(3.0, -10.0, -1.0), Vec3::new(12.0, 10.0, 9.0)).unwrap();
        // Everything above the plane z = x + 10.
        let above = solidcraft_kernel::box_solid(Vec3::new(-30.0, -30.0, 0.0), Vec3::new(30.0, 30.0, 60.0)).unwrap();
        let above = solidcraft_kernel::transform(&above, Vec3::new(0.0, 0.0, 10.0), Vec3::ZERO, Vec3::Y, -PI / 4.0).unwrap();
        let across = solidcraft_kernel::cylinder(Vec3::new(-20.0, 0.0, 20.0), Vec3::X, 4.0, 40.0).unwrap();
        let hole = [Vec3::new(-10.0, 0.0, 20.0), Vec3::new(10.0, 0.0, 20.0)];
        let block = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        vec![
            ("a cylinder", shaft(5.0, 0.0, 8.0), vec![(up(8.0), 0.0, 2)]),
            ("a cone", cone.unwrap().pop().unwrap(), vec![(up(6.0), 0.0, 2)]),
            ("a stepped shaft", made(&shaft(5.0, 0.0, 8.0), &shaft(3.0, 8.0, 20.0), Union), vec![(up(20.0), 0.0, 4)]),
            // Its two rims are arcs of 254 degrees.
            ("a shaft with a flat", made(&shaft(5.0, 0.0, 8.0), &beside, Cut), vec![(up(8.0), 0.0, 2)]),
            // An ellipse from z = 5 to z = 15 ends it, which isn't a rim.
            ("a shaft cut at a slant", made(&shaft(5.0, 0.0, 20.0), &above, Cut), vec![(up(15.0), 0.0, 1)]),
            // The hole ends on the shaft's own wall, on free-form curves: a line to the hull of their points.
            ("a shaft with a cross hole", made(&shaft(10.0, 0.0, 40.0), &across, Cut), vec![(up(40.0), 0.0, 2), (hole, 0.5, 0)]),
            ("a block", block, vec![]),
        ]
    }

    /// `lines` run along `want`, in any order and either way.
    fn assert_lines(what: &str, lines: &[LineCandidate], want: &[([Vec3; 2], f64, usize)]) {
        assert_eq!(lines.len(), want.len(), "{what}: {lines:?}");
        for ([a, b], over, rims) in want {
            let way = (*b - *a).normalized().unwrap();
            let runs = |line: &&LineCandidate| {
                let [p, q] = line.ends;
                let [p, q] = if (q - p).dot(way) > 0.0 { [p, q] } else { [q, p] };
                let (before, after) = ((*a - p).dot(way), (q - *b).dot(way));
                let straight = [(p, a), (q, b)].iter().all(|(end, at)| (*end - **at).cross(way).len() < 1e-9);
                straight && [before, after].iter().all(|past| (-1e-9..=over + 1e-9).contains(past)) && line.indices.len() == *rims
            };
            assert_eq!(lines.iter().filter(runs).count(), 1, "{what}: {a:?} to {b:?} in {lines:?}");
        }
    }

    /// Each round feature seen from the side has its centre line, from end to end: a cylinder, a cone, a
    /// step, a shaft whose rims are arcs, one that ends on an ellipse and a hole that ends on free-form
    /// curves. A block has none.
    #[test]
    fn a_round_feature_has_its_centre_line_from_end_to_end() {
        for (what, body, want) in round_bodies() {
            assert_lines(what, &lines_from_the_front(&body).unwrap(), &want);
        }
        let mesh = shaft(5.0, 0.0, 8.0).mesh(&solidcraft_kernel::MeshTolerance::chord(0.1)).unwrap();
        let mesh = solidcraft_kernel::mesh_body(&mesh.positions, &mesh.triangles).unwrap();
        assert!(mesh.is_mesh());
        assert!(lines_from_the_front(&mesh).unwrap_err().to_string().contains("mesh body"));
    }

    /// A body whose kernel gives no record (#42580) has the centre lines the same body has in solidcore:
    /// the same ends to the last bit, rims, names and order. Its record isn't asked for.
    #[test]
    fn a_body_whose_kernel_gives_no_record_has_the_same_centre_lines() {
        for (what, body, want) in round_bodies() {
            let (held, asked) = without_record(&body, None);
            let lines = lines_from_the_front(&held).unwrap();
            assert_lines(what, &lines, &want);
            let ours = lines_from_the_front(&body).unwrap();
            assert_eq!(lines, ours, "{what}");
            let bits = |lines: &[LineCandidate]| lines.iter().map(|l| l.ends.map(|p| [p.x, p.y, p.z].map(f64::to_bits))).collect::<Vec<_>>();
            assert_eq!(bits(&lines), bits(&ours), "{what}");
            assert_eq!(asked.load(Ordering::Relaxed), 0, "{what}: its record was asked for");
        }
    }

    /// A round feature with an edge its kernel gives no curve for has no centre line, rather than one that
    /// may end short of it. The other features keep theirs.
    #[test]
    fn a_feature_with_an_edge_its_kernel_does_not_give_has_no_centre_line() {
        let pin = solidcraft_kernel::cylinder(Vec3::new(3.0, 0.0, 20.0), Vec3::X, 3.0, 12.0).unwrap();
        let body = made(&shaft(5.0, 0.0, 40.0), &pin, solidcraft_kernel::BoolOp::Union);
        let shaft_line = ([Vec3::ZERO, Vec3::new(0.0, 0.0, 40.0)], 0.0, 2);
        // The pin's wall starts on the shaft's: 4 from its axis at y = 3, 5 at y = 0.
        let pin_line = ([Vec3::new(4.0, 0.0, 20.0), Vec3::new(15.0, 0.0, 20.0)], 0.5, 1);
        let ours = lines_from_the_front(&body).unwrap();
        assert_lines("both", &ours, &[shaft_line, pin_line]);
        let rim = ours.iter().find(|line| line.indices.len() == 1).unwrap().indices[0];
        let (held, _) = without_record(&body, Some(rim));
        assert_lines("without the pin's end", &lines_from_the_front(&held).unwrap(), &[shaft_line]);
    }
}
