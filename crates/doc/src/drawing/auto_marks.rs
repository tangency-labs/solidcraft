//! Candidate geometry for automatic centre marks. This does not draw marks or decide which
//! features belong together: callers must first establish that the arcs are on the same rim.

use std::f64::consts::TAU;

use crate::kernel::PlanarPiece;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::{Plane, Seg2, Vec2, Vec3};

use super::dimension::{Lookup, ModelEdge, Status, check_edge, edge_candidates};
use super::view::MAX_MARK_EXCLUSIONS;
use crate::name_lookup::BodyEdges;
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
    let named = BodyEdges::new(body);
    let count = named.mesh.edges.len();
    if count > MAX_SCANNED_EDGES {
        return Err(DocError::Invalid(format!("a body has more than {MAX_SCANNED_EDGES} edges to scan for centre marks")));
    }
    // The record's edge indices are the mesh's: a rim edge a bore names is one of `named`'s.
    // A body the kernel cannot read the bores of is marked by its complete rims alone.
    let mut bore_of = std::collections::BTreeMap::new();
    for (bore, found) in solidcraft_feature_holes::hole_stacks_route::hole_bores(body.body.record()).unwrap_or_default().into_iter().enumerate() {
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

/// Maximum circular edges accepted by one grouping operation. Grouping performs pairwise
/// topological comparisons, so its input and total span count are bounded separately from scanning.
pub const MAX_GROUP_EDGES: usize = 2048;
const MAX_GROUP_SPANS: usize = 100_000;
const MAX_EDGE_FACES: usize = 64;
const RIM_GAP_RADIANS: f64 = 1e-6;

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

fn root(parents: &[usize], mut i: usize) -> usize {
    while let Some(&next) = parents.get(i) {
        if next == i {
            break;
        }
        i = next;
    }
    i
}

fn join(parents: &mut [usize], a: usize, b: usize) {
    let (a, b) = (root(parents, a), root(parents, b));
    if a != b
        && let Some(slot) = parents.get_mut(b)
    {
        *slot = a;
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

/// Group face-on arcs conservatively. Split edges first form a complete rim only when they share
/// a face and have the same circle and depth. Complete coaxial rims then join only through shared
/// model faces, within the same placed body; projected coincidence alone never joins features.
/// The largest rim determines the paper size. Tolerances are provisional pending issue #9462's
/// interface decision. Invalid or excessively large input is refused rather than guessed.
pub fn group_candidates(edges: &[CircularEdge]) -> Result<Vec<MarkCandidate>> {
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
                join(&mut parents, i, j);
            }
        }
    }
    let mut components = std::collections::BTreeMap::<usize, Vec<&CircularEdge>>::new();
    for (i, edge) in ordered.iter().enumerate() {
        components.entry(root(&parents, i)).or_default().push(edge);
    }
    let mut rims = Vec::new();
    for members in components.into_values() {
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
                join(&mut parents, i, j);
            }
        }
    }
    let mut components = std::collections::BTreeMap::<usize, Vec<&Rim>>::new();
    for (i, rim) in rims.iter().enumerate() {
        components.entry(root(&parents, i)).or_default().push(rim);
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
    type Owner = Option<(String, u64, Vec<u64>)>;
    let axis: [f64; 3] = basis.normal().into();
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
    let run = |items: &[&Centre]| -> Result<Spaced> {
        let items: Vec<([f64; 3], [f64; 3])> = items.iter().map(|c| (c.world, axis)).collect();
        let found = spacing(&items).map_err(|e| DocError::Invalid(format!("bolt circle: {e}")))?;
        let circle = found.circle.filter(|_| found.pattern == Pattern::Circle);
        Ok(Spaced { circle: circle.map(|c| (c.centre, c.diameter)), even: found.even })
    };
    let mut out = BoltCircles::default();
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
        if centres.len() < 3 {
            out.absent.push(NoBoltCircle { body, holes: centres.len(), why: FEWER_THAN_THREE });
            continue;
        }
        // The proposers: each size's hole centres, then all of them.
        let mut sized: Vec<&Centre> = centres.iter().collect();
        sized.sort_by(|a, b| a.radius.total_cmp(&b.radius));
        let mut proposers: Vec<Vec<&Centre>> = Vec::new();
        for c in sized {
            match proposers.last_mut() {
                Some(class) if class.first().is_some_and(|first| close_length(first.radius, c.radius)) => class.push(c),
                _ => proposers.push(vec![c]),
            }
        }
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
