//! Bounded self-intersection probe for non-adjacent faces of one B-rep.
//!
//! Upstream: none (solidcore-native, tangency-labs/solidcraft#32736).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`find_non_adjacent_crossing`] | none |
//! | [`face_boxes`] | none |
//! | [`SelfIntersectionProbeOptions`], [`FaceSelfIntersection`] | none |
//!
//! Used on Boolean refusal paths to tell a self-intersecting operand apart from a kernel
//! defect without adding any work on the success path: two faces of one operand that share no
//! edge and cross transversely strictly inside both trimmed faces are reported by their face
//! ids and a point on the crossing.
//!
//! Deviations: bounded work ([`SelfIntersectionProbeOptions::with_max_pair_tests`] and
//! `MAX_CANDIDATE_PAIRS`); no recursion.

use std::collections::{BTreeMap, HashMap};
use std::sync::PoisonError;

use crate::curve::curve::Curve;
use crate::geom::content::{Content, ContentId, Digest};
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::tol::{brep_zone_tol_3d, SmallTopoType};
use crate::geom::vector2d::Point2;
use crate::intersect::point_class::PointClassType;
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::nurbs::knots::Side;
use crate::query::api_queries::{face_bounding_box, face_classify_uv};
use crate::query::edge as query_edge;
use crate::query::face::bounds_memo;
use crate::query::face::p1::linear_face_surface_box;
use crate::surface::surface::p11::LocalSurfaceIntersectOptions;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::p6::COINCIDENT_TANGENT_SINE;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::edge as topo_edge;
use crate::topology::face;
use crate::topology::face::p3::{
    face_intersect_breps_cached, FaceBreps, FaceIntersectCaches, FaceIntersectOptions,
};
use crate::topology::{Brep, EdgeId, FaceId};
use crate::Result;

const OP: &str = "query::self_intersection::find_non_adjacent_crossing";

/// Default maximum number of candidate non-adjacent face pairs whose surfaces are intersected.
pub const DEFAULT_MAX_PAIR_TESTS: usize = 512;

/// Maximum number of overlapping non-adjacent pairs collected per priority bucket in the broad
/// phase, so pathological inputs cannot grow memory without bound.
const MAX_CANDIDATE_PAIRS: usize = 65_536;

/// Bound the sweep even when nearly every face overlaps on its chosen axis and few pairs
/// make it into either bucket.
const MAX_SWEEP_VISITS: usize = 16 * MAX_CANDIDATE_PAIRS;

const MAX_FOCUS_BOXES: usize = 64;

/// Minimum multiple of the local boundary tolerance that a crossing point must stand clear of
/// every boundary edge of both faces, so shared vertices and boundary touches never read as
/// interior self-intersections.
const BOUNDARY_CLEARANCE_FACTOR: f64 = 4.0;

/// Curve parameters used to seed a local root solve on both surfaces.
const SAMPLE_FRACTIONS: [f64; 7] = [0.5, 0.25, 0.75, 0.125, 0.375, 0.625, 0.875];

/// Default curve angular tolerance (degrees) passed to [`face_intersect`] on the fallback path.
const DEFAULT_CRV_ANG_TOL_DEG: f64 = 15.0;

/// Options bounding [`find_non_adjacent_crossing`].
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct SelfIntersectionProbeOptions {
    /// Maximum number of overlapping non-adjacent face pairs whose surfaces are intersected.
    max_pair_tests: usize,
    /// When set, only faces whose arena index is strictly below this limit are considered
    /// (used after a Boolean begins editing, so faces added from the other operand or split
    /// copies are never read as the original operand's faces).
    max_face_slot: Option<u32>,
    /// Optional 3D boxes (for instance, the other operand's face boxes) used to prioritize
    /// candidate pairs whose joint overlap box meets the cut region before scanning the rest of
    /// the body.
    focus_boxes: Vec<Extent3d>,
    /// The caller's marks on the faces, each face's ascending: two faces with a mark in common
    /// are not paired. Empty for a caller that marks none.
    marks: BTreeMap<FaceId, Vec<u32>>,
}

impl Default for SelfIntersectionProbeOptions {
    fn default() -> Self {
        Self {
            max_pair_tests: DEFAULT_MAX_PAIR_TESTS,
            max_face_slot: None,
            focus_boxes: Vec::new(),
            marks: BTreeMap::new(),
        }
    }
}

impl SelfIntersectionProbeOptions {
    /// Sets the maximum number of pairs sent to surface intersection.
    #[must_use]
    pub fn with_max_pair_tests(mut self, max_pair_tests: usize) -> Self {
        self.max_pair_tests = max_pair_tests;
        self
    }

    /// Sets the exclusive upper bound on the face slots considered.
    #[must_use]
    pub fn with_max_face_slot(mut self, max_face_slot: Option<u32>) -> Self {
        self.max_face_slot = max_face_slot;
        self
    }

    /// Sets the boxes whose overlapping pairs get priority. Uses the first 64 boxes.
    #[must_use]
    pub fn with_focus_boxes(mut self, focus_boxes: Vec<Extent3d>) -> Self {
        self.focus_boxes = focus_boxes;
        self
    }

    /// Marks the faces: two faces with a mark in common are not paired, as two that share an edge
    /// are not. For a B-rep made face by face from another, whose faces no longer share the
    /// corners the faces they came from did (an offset's, marked with those corners).
    #[must_use]
    pub fn with_marks(mut self, marks: impl IntoIterator<Item = (FaceId, Vec<u32>)>) -> Self {
        self.marks = marks
            .into_iter()
            .map(|(face, mut marks)| {
                marks.sort_unstable();
                marks.dedup();
                (face, marks)
            })
            .collect();
        self
    }
}

/// A proved transverse interior crossing between two non-adjacent faces of one B-rep.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct FaceSelfIntersection {
    /// The first face (lower arena index).
    face_a: FaceId,
    /// The second face (higher arena index).
    face_b: FaceId,
    /// A point on the transverse crossing in the B-rep's coordinate frame.
    at: Point3,
}

impl FaceSelfIntersection {
    /// The two crossing faces, in ascending arena index order.
    #[must_use]
    pub const fn faces(self) -> [FaceId; 2] {
        [self.face_a, self.face_b]
    }

    /// A point on the crossing in the B-rep's coordinate frame.
    #[must_use]
    pub const fn point(self) -> Point3 {
        self.at
    }
}

/// Loose 3D bounding boxes of `brep`'s faces (up to `max_face_slot` when set), for building
/// [`SelfIntersectionProbeOptions::with_focus_boxes`] from the other Boolean operand.
///
/// # Errors
///
/// [`crate::SolidError::Cancelled`] or [`crate::SolidError::OutOfFuel`] when stopped.
pub fn face_boxes(
    k: &Kernel,
    brep: &Brep,
    max_face_slot: Option<u32>,
    max_boxes: usize,
) -> Result<Vec<Extent3d>> {
    let mut boxes = Vec::new();
    for &f in brep.face_list() {
        if boxes.len() >= max_boxes {
            break;
        }
        if max_face_slot.is_some_and(|limit| f.index() >= limit) {
            continue;
        }
        k.check_cancelled(OP)?;
        match probe_face_box(k, brep, f) {
            Ok(bb) if is_finite_extent(&bb) => boxes.push(bb),
            Err(e) if e.is_cancelled() => return Err(e),
            Ok(_) | Err(_) => {}
        }
    }
    Ok(boxes)
}

fn probe_face_box(k: &Kernel, brep: &Brep, f: FaceId) -> Result<Extent3d> {
    // A degree-one direction can contain interior knots. Its edges alone may miss a bulge.
    let bounds = match face::surface(brep, f)? {
        Some(surface) if !matches!(surface.kind(), SurfaceKind::Plane(_)) => {
            linear_face_surface_box(k, brep, f)?
        }
        _ => None,
    };
    bounds.map_or_else(|| face_bounding_box(k, brep, f, false), Ok)
}

/// Cap on kept answers; cleared on overflow so memory stays bounded.
const MOST_ANSWERS: usize = 1 << 12;

/// What [`find_non_adjacent_crossing`] found, by everything it reads ([`answer_key`]). A refused
/// join is tried again in several ways, and each refusal asks the same of the same bodies
/// (tangency-labs/solidcraft#42712).
#[derive(Debug, Default)]
struct CrossingMemo {
    answers: HashMap<ContentId, Option<FaceSelfIntersection>>,
}

/// `f` on the memo `k` holds, made empty where it holds none yet: the kernel's own layer cannot name
/// it.
fn with_memo<R>(k: &Kernel, f: impl FnOnce(&mut CrossingMemo) -> R) -> R {
    let mut slot = k
        .caches
        .crossing_memo
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let mut fresh = CrossingMemo::default();
    let memo = slot
        .get_or_insert_with(|| Box::new(CrossingMemo::default()))
        .downcast_mut::<CrossingMemo>()
        .unwrap_or(&mut fresh);
    f(memo)
}

/// The key of the answer for `brep` as it is now: the kernel's tolerances, context and fixes, its
/// settings `shift` and `on` ([`Kernel::asking_of_one_body`]), `options`, and every face, edge and vertex of the
/// body with its ID, geometry and tolerance. `None` where the memo is off or some face has no
/// digest: nothing is kept then.
fn answer_key(
    k: &Kernel,
    brep: &Brep,
    options: &SelfIntersectionProbeOptions,
    (shift, on): (f64, [bool; 17]),
) -> Option<ContentId> {
    let SelfIntersectionProbeOptions {
        max_pair_tests,
        max_face_slot,
        focus_boxes,
        marks,
    } = options;
    let salt = bounds_memo::salt(k, brep)?;
    let mut d = Digest::new();
    d.tag(0x5E1F);
    d.hashed(&salt);
    d.f64(shift);
    d.hashed(&on);
    d.bool(brep.editing_enabled());
    d.usize(*max_pair_tests);
    d.hashed(max_face_slot);
    d.usize(focus_boxes.len());
    for focus in focus_boxes {
        focus.min().content(&mut d)?;
        focus.max().content(&mut d)?;
    }
    d.hashed(marks);
    d.usize(brep.face_list().len());
    for &f in brep.face_list() {
        d.hashed(&f);
        d.hashed(&bounds_memo::face_digest(brep, f, salt)?);
        let edges = face::p4::edges(brep, f, None, false, None).ok()?;
        d.hashed(&edges);
    }
    d.usize(brep.edge_list().len());
    for &e in brep.edge_list() {
        d.hashed(&e);
        d.f64(brep.edge(e).ok()?.tolerance);
        d.hashed(&topo_edge::start_vertex(brep, e).ok()?);
        d.hashed(&topo_edge::end_vertex(brep, e).ok()?);
    }
    d.usize(brep.vertex_list().len());
    for &v in brep.vertex_list() {
        let vertex = brep.vertex(v).ok()?;
        d.hashed(&v);
        vertex.point.content(&mut d)?;
        d.f64(vertex.tolerance);
    }
    Some(d.finish())
}

/// Cached broad-phase data for one face.
struct FaceEntry {
    face: FaceId,
    bbox: Extent3d,
    edges: Vec<EdgeId>,
    /// The caller's marks ([`SelfIntersectionProbeOptions::with_marks`]).
    marks: Vec<u32>,
}

/// Probes `brep` within `options` for two non-edge-adjacent faces that cross transversely
/// strictly inside both trimmed faces.
///
/// Returns `Ok(Some(..))` for the first crossing found in deterministic ascending `(face_a,
/// face_b)` order (prioritizing pairs whose overlap meets `options.focus_boxes`), or
/// `Ok(None)` when none is found within the budget. Never returns an error for a single pair's
/// unsupported surface kind or failed solve: only cancellation / fuel exhaustion propagates.
///
/// The answer is kept for the body as it is ([`CrossingMemo`]), and leaves nothing in the records
/// that say how an operation may be tried again ([`Kernel::asking_of_one_body`]). A stopped search
/// has no answer, and none is kept.
///
/// # Errors
///
/// [`crate::SolidError::Cancelled`] or [`crate::SolidError::OutOfFuel`] when stopped.
pub fn find_non_adjacent_crossing(
    k: &Kernel,
    brep: &mut Brep,
    options: &SelfIntersectionProbeOptions,
) -> Result<Option<FaceSelfIntersection>> {
    if options.max_pair_tests == 0 {
        return Ok(None);
    }
    k.check_cancelled(OP)?;
    let (asking, shift, on) = k.asking_of_one_body();
    let key = answer_key(k, brep, options, (shift, on));
    if let Some(answer) = key.and_then(|key| with_memo(k, |memo| memo.answers.get(&key).copied())) {
        return Ok(answer);
    }
    let answer = search_non_adjacent_crossing(&asking, brep, options)?;
    // (a step of the search can take a stop for a failure of its own)
    let stopped = k
        .cancel
        .as_ref()
        .is_some_and(crate::kernel::CancelToken::is_cancelled);
    if let Some(key) = key.filter(|_| !stopped) {
        with_memo(k, |memo| {
            if memo.answers.len() >= MOST_ANSWERS {
                memo.answers.clear();
            }
            memo.answers.insert(key, answer);
        });
    }
    Ok(answer)
}

/// [`find_non_adjacent_crossing`], worked out.
fn search_non_adjacent_crossing(
    k: &Kernel,
    brep: &mut Brep,
    options: &SelfIntersectionProbeOptions,
) -> Result<Option<FaceSelfIntersection>> {
    let mut face_ids: Vec<FaceId> = brep
        .face_list()
        .iter()
        .copied()
        .filter(|f| options.max_face_slot.is_none_or(|limit| f.index() < limit))
        .collect();
    face_ids.sort_unstable();
    face_ids.dedup();
    if face_ids.len() < 2 {
        return Ok(None);
    }

    let mut entries = Vec::new();
    for f in face_ids {
        k.check_cancelled(OP)?;
        let has_surface = match face::surface(brep, f) {
            Ok(s) => s.is_some(),
            Err(e) if e.is_cancelled() => return Err(e),
            Err(_) => false,
        };
        if !has_surface {
            continue;
        }
        let bbox = match probe_face_box(k, brep, f) {
            Ok(bb) if is_finite_extent(&bb) => bb,
            Err(e) if e.is_cancelled() => return Err(e),
            Ok(_) | Err(_) => continue,
        };
        let mut edges = match face::p4::edges(brep, f, None, false, None) {
            Ok(es) => es,
            Err(e) if e.is_cancelled() => return Err(e),
            Err(_) => continue,
        };
        edges.sort_unstable();
        edges.dedup();
        entries.push(FaceEntry {
            face: f,
            bbox,
            edges,
            marks: options.marks.get(&f).cloned().unwrap_or_default(),
        });
    }
    if entries.len() < 2 {
        return Ok(None);
    }

    let candidates = collect_candidate_pairs(k, &entries, options)?;
    let body_tol = brep_zone_tol_3d(k, brep, SmallTopoType::NormalSize);
    let mut fi_caches = FaceIntersectCaches::new();

    for (idx_a, idx_b) in candidates {
        k.check_cancelled(OP)?;
        let (Some(ea), Some(eb)) = (entries.get(idx_a), entries.get(idx_b)) else {
            continue;
        };
        match pair_transverse_crossing(k, brep, &mut fi_caches, ea, eb, body_tol) {
            Ok(Some(at)) => {
                return Ok(Some(FaceSelfIntersection {
                    face_a: ea.face,
                    face_b: eb.face,
                    at,
                }));
            }
            Err(e) if e.is_cancelled() => return Err(e),
            Ok(None) | Err(_) => {}
        }
    }

    Ok(None)
}

/// Stations a direction of a face's domain is read at for [`stretches`].
const TURN_STATIONS: usize = 65;
/// Cosine of the turn of the normals (30 degrees) over which a stretch of a face ends. Two
/// stretches side by side then turn by 60 degrees at most in either direction, too little for
/// them to come round to each other, so only stretches further apart are intersected.
const STRETCH_TURN_COS: f64 = 0.866_025_403_784_438_6;

/// A point where `face` passes through itself inside its own trims: two places of its surface,
/// apart in its parameters, at one point and with their normals apart (solidcraft#40206). `None`
/// where the search gives no such point: a pair of stretches whose intersection fails gives none,
/// as in [`find_non_adjacent_crossing`]. The face is cut into stretches over which its normals
/// turn little ([`stretches`]), and those not side by side whose boxes meet are intersected, at
/// most [`DEFAULT_MAX_PAIR_TESTS`] pairs. Two places whose normals agree are not told from one
/// place, so a face that only touches itself, or meets itself along its seam, does not cross.
/// Only a B-spline is asked: no analytic surface crosses itself in its natural domain but a
/// torus wider than its ring, which this does not look at.
///
/// # Errors
///
/// [`crate::SolidError::Cancelled`] or [`crate::SolidError::OutOfFuel`] when stopped; those of
/// reading the face.
pub fn find_face_self_crossing(
    k: &Kernel,
    brep: &mut Brep,
    face: FaceId,
) -> Result<Option<Point3>> {
    k.check_cancelled(OP)?;
    let Some(surface) = face::surface(brep, face)? else {
        return Ok(None);
    };
    if !matches!(surface.kind(), SurfaceKind::BSpline(_)) {
        return Ok(None);
    }
    let mut surface = surface.clone_for_evaluation_keeping_definition()?;
    // The solves below are of the surface alone: one that still names its face asks for that
    // face's trims, which they are not given.
    surface.set_owner(None);
    let domain = face::uv_domain(brep, face)?;
    if !is_finite_extent2(&domain) {
        return Ok(None);
    }
    let body_tol = brep_zone_tol_3d(k, brep, SmallTopoType::NormalSize);
    let approx_tol = face::tolerance(brep, face)?.max(body_tol);
    if !(approx_tol.is_finite() && approx_tol > 0.0) {
        return Ok(None);
    }
    let mut edges = face::p4::edges(brep, face, None, false, None)?;
    edges.sort_unstable();
    edges.dedup();
    let entry = FaceEntry {
        face,
        bbox: Extent3d::new(),
        edges,
        marks: Vec::new(),
    };
    let [us, vs] = stretches(k, &surface, &domain)?;
    let mut cells = Vec::new();
    for (iu, u) in us.windows(2).enumerate() {
        for (iv, v) in vs.windows(2).enumerate() {
            let (&[u0, u1], &[v0, v1]) = (u, v) else {
                continue;
            };
            let cell = Extent2d::from_points(Point2::new(u0, v0), Point2::new(u1, v1));
            if let Some(bbox) = surface.certified_bounding_box(k, &cell)? {
                cells.push(([iu, iv], cell, bbox));
            }
        }
    }
    let mut asked = 0;
    for (n, (at_a, cell_a, box_a)) in cells.iter().enumerate() {
        for (at_b, cell_b, box_b) in cells.iter().skip(n + 1) {
            let beside = at_a.iter().zip(at_b).all(|(a, b)| a.abs_diff(*b) <= 1);
            if beside || box_a.are_disjoint(box_b, 0.0) {
                continue;
            }
            if asked == DEFAULT_MAX_PAIR_TESTS {
                return Ok(None);
            }
            asked += 1;
            let places = [cell_a, cell_b];
            if let Some(at) = cells_crossing(k, brep, &entry, &surface, places, approx_tol)? {
                return Ok(Some(at));
            }
        }
    }
    Ok(None)
}

/// Where `domain` is cut in either direction, its ends among them, so that the normals of
/// `surface` turn by less than [`STRETCH_TURN_COS`] says along each stretch, read on a grid of
/// [`TURN_STATIONS`] by as many.
fn stretches(k: &Kernel, surface: &Surface, domain: &Extent2d) -> Result<[Vec<f64>; 2]> {
    let [u, v] = [domain.u_interval(), domain.v_interval()];
    let station = |ivl: &crate::geom::extent1d::Extent1d, i: usize| {
        let share = i as f64 / (TURN_STATIONS - 1) as f64;
        (1.0 - share) * ivl.min() + share * ivl.max()
    };
    // The normals by rows along v, unit; none where the surface has none.
    let mut normals = Vec::with_capacity(TURN_STATIONS);
    for i in 0..TURN_STATIONS {
        k.check_cancelled(OP)?;
        let mut row = Vec::with_capacity(TURN_STATIONS);
        for j in 0..TURN_STATIONS {
            let at = Point2::new(station(&u, i), station(&v, j));
            row.push(
                match surface.evaluate_normal(k, at, Side::Left, Side::Left) {
                    Ok(n) => n.unitize().ok(),
                    Err(e) if e.is_cancelled() => return Err(e),
                    Err(_) => None,
                },
            );
        }
        normals.push(row);
    }
    let normal = |i: usize, j: usize| normals.get(i).and_then(|row| *row.get(j)?);
    let cut = |ivl: &crate::geom::extent1d::Extent1d, along_u: bool| {
        let last = TURN_STATIONS - 1;
        let mut cuts = vec![ivl.min()];
        let mut from = 0;
        for to in 1..last {
            let turned = (0..TURN_STATIONS).any(|across| {
                let of = |i: usize| {
                    let (iu, iv) = if along_u { (i, across) } else { (across, i) };
                    normal(iu, iv)
                };
                matches!((of(from), of(to + 1)), (Some(a), Some(b)) if a.dot(b) < STRETCH_TURN_COS)
            });
            if turned {
                cuts.push(station(ivl, to));
                from = to;
            }
        }
        cuts.push(ivl.max());
        cuts
    };
    Ok([cut(&u, true), cut(&v, false)])
}

/// A point where the two places `cells` of the domain of `entry`'s `surface` cross inside the face.
fn cells_crossing(
    k: &Kernel,
    brep: &mut Brep,
    entry: &FaceEntry,
    surface: &Surface,
    [a, b]: [&Extent2d; 2],
    approx_tol: f64,
) -> Result<Option<Point3>> {
    k.check_cancelled(OP)?;
    let edges = [false, false];
    let found =
        match surface.global_surface_intersect(k, a, surface, b, edges, Some(approx_tol), None) {
            Ok(found) => found,
            Err(e) if e.is_cancelled() || e.is_out_of_fuel() => return Err(e),
            Err(_) => return Ok(None),
        };
    for (idx, curve) in found.curves_3d.iter().enumerate() {
        let uv1 = found.surface1_uv_curves.get(idx).and_then(Option::as_ref);
        let uv2 = found.surface2_uv_curves.get(idx).and_then(Option::as_ref);
        if let Some(at) = verify_curve_crossing(
            k,
            brep,
            entry,
            entry,
            surface,
            a,
            surface,
            b,
            curve,
            uv1,
            uv2,
            approx_tol,
            &SAMPLE_FRACTIONS,
        )? {
            return Ok(Some(at));
        }
    }
    Ok(None)
}

/// Broad-phase sweep-and-prune over `entries`, returning at most `options.max_pair_tests`
/// non-edge-adjacent overlapping pairs `(idx_a, idx_b)` with `entries[idx_a].face <
/// entries[idx_b].face`.
fn collect_candidate_pairs(
    k: &Kernel,
    entries: &[FaceEntry],
    options: &SelfIntersectionProbeOptions,
) -> Result<Vec<(usize, usize)>> {
    let axis = widest_axis(entries);
    let mut order: Vec<usize> = (0..entries.len()).collect();
    order.sort_by(|&a, &b| {
        let (Some(ea), Some(eb)) = (entries.get(a), entries.get(b)) else {
            return core::cmp::Ordering::Equal;
        };
        axis_min(&ea.bbox, axis)
            .total_cmp(&axis_min(&eb.bbox, axis))
            .then_with(|| ea.face.cmp(&eb.face))
    });

    let mut focused: Vec<(usize, usize)> = Vec::new();
    let mut other: Vec<(usize, usize)> = Vec::new();
    let has_focus = !options.focus_boxes.is_empty();
    let mut inner_steps: usize = 0;

    'outer: for (pos, &i) in order.iter().enumerate() {
        if pos.trailing_zeros() >= 8 {
            k.check_cancelled(OP)?;
        }
        let Some(ei) = entries.get(i) else {
            continue;
        };
        let max_i = axis_max(&ei.bbox, axis);
        for &j in order.iter().skip(pos + 1) {
            if inner_steps == MAX_SWEEP_VISITS {
                break 'outer;
            }
            inner_steps += 1;
            if inner_steps.trailing_zeros() >= 8 {
                k.check_cancelled(OP)?;
            }
            let Some(ej) = entries.get(j) else {
                continue;
            };
            if axis_min(&ej.bbox, axis) > max_i {
                break;
            }
            if ei.bbox.are_disjoint(&ej.bbox, 0.0) {
                continue;
            }
            if shares_one(k, &ei.edges, &ej.edges)? || shares_one(k, &ei.marks, &ej.marks)? {
                continue;
            }
            let pair = if ei.face < ej.face { (i, j) } else { (j, i) };
            let in_focus = has_focus
                && overlap_box(&ei.bbox, &ej.bbox).is_some_and(|joint| {
                    options
                        .focus_boxes
                        .iter()
                        .take(MAX_FOCUS_BOXES)
                        .any(|fb| !joint.are_disjoint(fb, 0.0))
                });
            if in_focus {
                if focused.len() < MAX_CANDIDATE_PAIRS {
                    focused.push(pair);
                }
            } else if other.len() < MAX_CANDIDATE_PAIRS {
                other.push(pair);
            }
            let done = if has_focus {
                focused.len() >= MAX_CANDIDATE_PAIRS && other.len() >= MAX_CANDIDATE_PAIRS
            } else {
                other.len() >= MAX_CANDIDATE_PAIRS
            };
            if done {
                break 'outer;
            }
        }
    }

    let by_faces = |&(a1, b1): &(usize, usize), &(a2, b2): &(usize, usize)| {
        let k1 = entries
            .get(a1)
            .zip(entries.get(b1))
            .map(|(x, y)| (x.face, y.face));
        let k2 = entries
            .get(a2)
            .zip(entries.get(b2))
            .map(|(x, y)| (x.face, y.face));
        k1.cmp(&k2)
    };
    focused.sort_by(by_faces);
    other.sort_by(by_faces);

    let budget = options.max_pair_tests;
    if !has_focus || focused.is_empty() {
        other.truncate(budget);
        return Ok(other);
    }
    if other.is_empty() {
        focused.truncate(budget);
        return Ok(focused);
    }

    // Reserve half of the budget for non-focused pairs when both buckets are populated, so a
    // body whose cut plane hits an edge-adjacent fold still reports an interior non-adjacent
    // crossing elsewhere on the operand.
    let reserve_other = (budget / 2).min(other.len());
    let take_focused = budget.saturating_sub(reserve_other).min(focused.len());
    let take_other = budget.saturating_sub(take_focused).min(other.len());
    let mut out = Vec::new();
    out.extend(focused.into_iter().take(take_focused));
    out.extend(other.into_iter().take(take_other));
    Ok(out)
}

/// Tests whether two non-adjacent faces cross transversely strictly inside both trimmed faces.
fn pair_transverse_crossing(
    k: &Kernel,
    brep: &mut Brep,
    fi_caches: &mut FaceIntersectCaches,
    ea: &FaceEntry,
    eb: &FaceEntry,
    body_tol: f64,
) -> Result<Option<Point3>> {
    let (Some(s1_ref), Some(s2_ref)) =
        (face::surface(brep, ea.face)?, face::surface(brep, eb.face)?)
    else {
        return Ok(None);
    };
    let s1 = s1_ref.clone_for_evaluation_keeping_definition()?;
    let s2 = s2_ref.clone_for_evaluation_keeping_definition()?;
    let dom1 = face::uv_domain(brep, ea.face)?;
    let dom2 = face::uv_domain(brep, eb.face)?;
    if !is_finite_extent2(&dom1) || !is_finite_extent2(&dom2) {
        return Ok(None);
    }

    let tol1 = face::tolerance(brep, ea.face)?.max(body_tol);
    let tol2 = face::tolerance(brep, eb.face)?.max(body_tol);
    let approx_tol = tol1.max(tol2);
    if !(approx_tol.is_finite() && approx_tol > 0.0) {
        return Ok(None);
    }

    let opts = FaceIntersectOptions {
        want_this_uv_curves: true,
        want_other_uv_curves: true,
        coincidence: None,
        ..FaceIntersectOptions::default()
    };
    let fi = match face_intersect_breps_cached(
        k,
        FaceBreps::One(brep),
        ea.face,
        eb.face,
        approx_tol,
        DEFAULT_CRV_ANG_TOL_DEG,
        &opts,
        [Some(fi_caches), None],
    ) {
        Ok(r) => r,
        Err(e) if e.is_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    for (idx, curve) in fi.curves_3d.iter().enumerate() {
        let uv1_curve = fi
            .this_uv_curves
            .as_ref()
            .and_then(|v| v.get(idx))
            .and_then(Option::as_ref);
        let uv2_curve = fi
            .other_uv_curves
            .as_ref()
            .and_then(|v| v.get(idx))
            .and_then(Option::as_ref);
        if let Some(at) = verify_curve_crossing(
            k,
            brep,
            ea,
            eb,
            &s1,
            &dom1,
            &s2,
            &dom2,
            curve,
            uv1_curve,
            uv2_curve,
            approx_tol,
            &SAMPLE_FRACTIONS,
        )? {
            return Ok(Some(at));
        }
    }

    Ok(None)
}

/// Refines an intersection curve's seeds to roots on both definitions, and checks for a
/// transverse crossing in the interior of both trims.
#[allow(clippy::too_many_arguments)]
fn verify_curve_crossing(
    k: &Kernel,
    brep: &mut Brep,
    ea: &FaceEntry,
    eb: &FaceEntry,
    s1: &Surface,
    dom1: &Extent2d,
    s2: &Surface,
    dom2: &Extent2d,
    curve: &Curve,
    uv1_curve: Option<&Curve>,
    uv2_curve: Option<&Curve>,
    approx_tol: f64,
    fractions: &[f64],
) -> Result<Option<Point3>> {
    let ivl = curve.natural_interval();
    let (t0, t1) = (ivl.min(), ivl.max());
    if !t0.is_finite() || !t1.is_finite() || t1 <= t0 {
        return Ok(None);
    }

    for &frac in fractions {
        k.check_cancelled(OP)?;
        let t = (1.0 - frac) * t0 + frac * t1;
        let Ok(p) = curve.evaluate_point(k, t) else {
            continue;
        };
        if !is_finite_point(p) {
            continue;
        }
        let Some(seed1) = surface_uv_at(k, s1, dom1, uv1_curve, t, p, approx_tol)? else {
            continue;
        };
        let Some(seed2) = surface_uv_at(k, s2, dom2, uv2_curve, t, p, approx_tol)? else {
            continue;
        };
        let root = match s1.local_surface_intersect(
            k,
            dom1,
            s2,
            dom2,
            approx_tol,
            seed1,
            seed2,
            &LocalSurfaceIntersectOptions::default(),
        ) {
            Ok(Some(root)) => root,
            Err(error) if error.is_cancelled() => return Err(error),
            Ok(None) | Err(_) => continue,
        };
        let (uv1, uv2) = (root.uv, root.other_uv);
        if !((0.0..=approx_tol).contains(&root.deviation)
            && dom1.contains_point(uv1, 0.0)
            && dom2.contains_point(uv2, 0.0))
        {
            continue;
        }
        if !normals_cross_transversely(k, s1, uv1, s2, uv2)? {
            continue;
        }
        match face_classify_uv(k, brep, ea.face, uv1) {
            Ok(PointClassType::Face) => {}
            Err(e) if e.is_cancelled() => return Err(e),
            Ok(_) | Err(_) => continue,
        }
        match face_classify_uv(k, brep, eb.face, uv2) {
            Ok(PointClassType::Face) => {}
            Err(e) if e.is_cancelled() => return Err(e),
            Ok(_) | Err(_) => continue,
        }
        let Ok(at) = s1.evaluate_point(k, uv1) else {
            continue;
        };
        if is_finite_point(at)
            && clear_of_boundary_edges(k, brep, &ea.edges, at, approx_tol)?
            && clear_of_boundary_edges(k, brep, &eb.edges, at, approx_tol)?
        {
            return Ok(Some(at));
        }
    }

    Ok(None)
}

/// Evaluates or drops `p` onto `surface` over `domain`, preferring `uv_curve` when it agrees
/// with `p` within `2 * approx_tol` and refining by `drop_point` otherwise.
fn surface_uv_at(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    uv_curve: Option<&Curve>,
    t: f64,
    p: Point3,
    approx_tol: f64,
) -> Result<Option<Point2>> {
    let mut guess = None;
    if let Some(uvc) = uv_curve {
        let uiv = uvc.natural_interval();
        if uiv.min().is_finite() && uiv.max().is_finite() && t >= uiv.min() && t <= uiv.max() {
            if let Ok(q) = uvc.evaluate_point(k, t) {
                if q.x.is_finite() && q.y.is_finite() {
                    let uv = Point2::new(q.x, q.y);
                    if domain.contains_point(uv, 0.0) {
                        if let Ok(sp) = surface.evaluate_point(k, uv) {
                            if is_finite_point(sp) && sp.distance(p) <= 0.5 * approx_tol {
                                return Ok(Some(uv));
                            }
                        }
                        guess = Some(uv);
                    }
                }
            }
        }
    }
    let opts = DropPointOptions {
        guess_uv: guess,
        ..DropPointOptions::default()
    };
    match surface.drop_point::<NoObject>(k, p, domain, &opts) {
        Ok(drop)
            if drop.success
                && drop.gap.is_finite()
                && drop.gap <= approx_tol
                && drop.result_uv.x.is_finite()
                && drop.result_uv.y.is_finite() =>
        {
            Ok(Some(drop.result_uv))
        }
        Err(e) if e.is_cancelled() => Err(e),
        Ok(_) | Err(_) => Ok(None),
    }
}

/// True when `s1` at `uv1` and `s2` at `uv2` have finite unit normals meeting at least
/// [`COINCIDENT_TANGENT_SINE`] apart, using the intersection code's existing tangency band.
fn normals_cross_transversely(
    k: &Kernel,
    s1: &Surface,
    uv1: Point2,
    s2: &Surface,
    uv2: Point2,
) -> Result<bool> {
    let n1 = match s1.evaluate_normal(k, uv1, Side::Left, Side::Left) {
        Ok(n) => n,
        Err(e) if e.is_cancelled() => return Err(e),
        Err(_) => return Ok(false),
    };
    let n2 = match s2.evaluate_normal(k, uv2, Side::Left, Side::Left) {
        Ok(n) => n,
        Err(e) if e.is_cancelled() => return Err(e),
        Err(_) => return Ok(false),
    };
    let l1 = n1.length();
    let l2 = n2.length();
    if !(l1.is_finite() && l2.is_finite() && l1 > 0.0 && l2 > 0.0) {
        return Ok(false);
    }
    let sin_angle = (n1 * (1.0 / l1)).cross(n2 * (1.0 / l2)).length();
    Ok(sin_angle.is_finite() && sin_angle >= COINCIDENT_TANGENT_SINE)
}

/// True when `point` stands strictly farther than [`BOUNDARY_CLEARANCE_FACTOR`] times the local
/// tolerance from every edge in `edges`. Any edge whose distance cannot be measured returns
/// `Ok(false)` (conservative: never produces a false positive).
fn clear_of_boundary_edges(
    k: &Kernel,
    brep: &Brep,
    edges: &[EdgeId],
    point: Point3,
    approx_tol: f64,
) -> Result<bool> {
    for &edge_id in edges {
        k.check_cancelled(OP)?;
        let edge_tol = brep.edge(edge_id)?.tolerance;
        let tol = if edge_tol.is_finite() && edge_tol > 0.0 {
            edge_tol.max(approx_tol)
        } else {
            approx_tol
        };
        let clearance = BOUNDARY_CLEARANCE_FACTOR * tol;
        if !clearance.is_finite() {
            return Ok(false);
        }
        match query_edge::closest_point(k, brep, edge_id, point) {
            Ok(Some(hit)) => {
                if !hit.distance.is_finite() || hit.distance <= clearance {
                    return Ok(false);
                }
            }
            Err(e) if e.is_cancelled() => return Err(e),
            Ok(None) | Err(_) => return Ok(false),
        }
    }
    Ok(true)
}

/// Two-pointer check whether two sorted lists (edges, or marks) share any item.
fn shares_one<T: Ord>(k: &Kernel, a: &[T], b: &[T]) -> Result<bool> {
    let (mut i, mut j) = (0usize, 0usize);
    while let (Some(ea), Some(eb)) = (a.get(i), b.get(j)) {
        let steps = i.wrapping_add(j);
        if steps != 0 && steps.trailing_zeros() >= 8 {
            k.check_cancelled(OP)?;
        }
        match ea.cmp(eb) {
            core::cmp::Ordering::Equal => return Ok(true),
            core::cmp::Ordering::Less => i = i.saturating_add(1),
            core::cmp::Ordering::Greater => j = j.saturating_add(1),
        }
    }
    Ok(false)
}

/// Chooses the coordinate axis (0 = X, 1 = Y, 2 = Z) with the widest spread of box midpoints.
fn widest_axis(entries: &[FaceEntry]) -> usize {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for e in entries {
        let mid = e.bbox.mid();
        let [lo_x, lo_y, lo_z] = &mut lo;
        let [hi_x, hi_y, hi_z] = &mut hi;
        *lo_x = lo_x.min(mid.x);
        *lo_y = lo_y.min(mid.y);
        *lo_z = lo_z.min(mid.z);
        *hi_x = hi_x.max(mid.x);
        *hi_y = hi_y.max(mid.y);
        *hi_z = hi_z.max(mid.z);
    }
    let [lo_x, lo_y, lo_z] = lo;
    let [hi_x, hi_y, hi_z] = hi;
    let sx = hi_x - lo_x;
    let sy = hi_y - lo_y;
    let sz = hi_z - lo_z;
    if sy >= sx && sy >= sz {
        1
    } else if sz >= sx && sz >= sy {
        2
    } else {
        0
    }
}

fn axis_min(bb: &Extent3d, axis: usize) -> f64 {
    let p = bb.min();
    match axis {
        1 => p.y,
        2 => p.z,
        _ => p.x,
    }
}

fn axis_max(bb: &Extent3d, axis: usize) -> f64 {
    let p = bb.max();
    match axis {
        1 => p.y,
        2 => p.z,
        _ => p.x,
    }
}

fn overlap_box(a: &Extent3d, b: &Extent3d) -> Option<Extent3d> {
    let (amin, amax) = (a.min(), a.max());
    let (bmin, bmax) = (b.min(), b.max());
    let lo = Point3::new(amin.x.max(bmin.x), amin.y.max(bmin.y), amin.z.max(bmin.z));
    let hi = Point3::new(amax.x.min(bmax.x), amax.y.min(bmax.y), amax.z.min(bmax.z));
    if lo.x <= hi.x && lo.y <= hi.y && lo.z <= hi.z {
        Some(Extent3d::from_points(lo, hi))
    } else {
        None
    }
}

fn is_finite_point(p: Point3) -> bool {
    p.x.is_finite() && p.y.is_finite() && p.z.is_finite()
}

fn is_finite_extent(bb: &Extent3d) -> bool {
    bb.is_defined() && is_finite_point(bb.min()) && is_finite_point(bb.max())
}

fn is_finite_extent2(bb: &Extent2d) -> bool {
    let (lo, hi) = (bb.min(), bb.max());
    lo.x.is_finite() && lo.y.is_finite() && hi.x.is_finite() && hi.y.is_finite()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::tol::USE_DEFAULT;
    use crate::math::Vec3;
    use crate::primitive::api_primitives::{create_box, create_cylinder};
    use crate::surface::plane::Plane;
    use crate::topology::brep::p2::ArenaNotifyState;
    use crate::topology::brep::p3::new_brep;
    use crate::topology::brep::p8::{create_face_from_surface, FaceBuildEnv};
    use crate::topology::brep_cache::{arena_identity, CacheObject};
    use crate::topology::topology_traverser::Marks;

    #[test]
    fn focused_broad_phase_stays_within_its_sweep_budget() {
        let bbox = Extent3d::from_points(Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 1.0, 1.0));
        let entries: Vec<_> = (0..2048)
            .map(|face| FaceEntry {
                face: FaceId::from_index(face),
                bbox,
                edges: Vec::new(),
                marks: Vec::new(),
            })
            .collect();
        let options = SelfIntersectionProbeOptions::default()
            .with_focus_boxes(vec![bbox])
            .with_max_pair_tests(1);
        // Every pair is focused. An unbounded scan would keep going because the other bucket is empty.
        let polls = u64::try_from((MAX_SWEEP_VISITS + entries.len()) / 256 + 2).unwrap();
        let mut kernel = Kernel::default();
        kernel.set_cancel_token(crate::kernel::CancelToken::after_polls(polls));
        assert_eq!(
            collect_candidate_pairs(&kernel, &entries, &options)
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn clean_block_and_cylinder_have_no_self_intersection() {
        let mut k = Kernel::default();
        let mut block = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 8.0, 6.0).unwrap();
        assert_eq!(
            find_non_adjacent_crossing(&k, &mut block, &SelfIntersectionProbeOptions::default())
                .unwrap(),
            None
        );

        let mut cyl = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 5.0, 12.0).unwrap();
        assert_eq!(
            find_non_adjacent_crossing(&k, &mut cyl, &SelfIntersectionProbeOptions::default())
                .unwrap(),
            None
        );
    }

    /// A body of two flat faces that cross in the middle.
    fn crossing_planes(k: &mut Kernel) -> (Brep, [FaceId; 2]) {
        let mut brep = new_brep(k, USE_DEFAULT, USE_DEFAULT).unwrap();
        let p1 = Plane::from_normal(Point3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
        let p2 = Plane::from_normal(Point3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        let domain = Extent2d::from_bounds(-5.0, -5.0, 5.0, 5.0);
        let (f1, f2) = {
            let mut state = ArenaNotifyState::new(&brep);
            let mut env = state.env(None);
            let mut marks = Marks::default();
            let keys = |f| arena_identity(CacheObject::Face(f));
            let mut fenv = FaceBuildEnv {
                env: &mut env,
                marks: &mut marks,
                this_face: &keys,
            };
            let f1 =
                create_face_from_surface(k, &mut brep, Some(Surface::from(p1)), &domain, &mut fenv)
                    .unwrap();
            let f2 =
                create_face_from_surface(k, &mut brep, Some(Surface::from(p2)), &domain, &mut fenv)
                    .unwrap();
            (f1, f2)
        };
        brep.refresh_cached_topology();
        (brep, [f1.min(f2), f1.max(f2)])
    }

    #[test]
    fn crossing_non_adjacent_planar_faces_are_reported_and_respect_budget_and_slot_cap() {
        let mut k = Kernel::default();
        let (mut brep, [f1, f2]) = crossing_planes(&mut k);

        let hit =
            find_non_adjacent_crossing(&k, &mut brep, &SelfIntersectionProbeOptions::default())
                .unwrap()
                .expect("crossing faces must be detected");
        assert_eq!((hit.face_a, hit.face_b), (f1, f2));
        assert!(
            hit.at.y.abs() <= 1e-5 && hit.at.z.abs() <= 1e-5,
            "{:?}",
            hit.at
        );
        assert!(hit.at.x.abs() < 5.0, "{:?}", hit.at);

        // Zero budget skips all pair tests.
        let zero = SelfIntersectionProbeOptions::default().with_max_pair_tests(0);
        assert_eq!(
            find_non_adjacent_crossing(&k, &mut brep, &zero).unwrap(),
            None
        );

        // Slot cap excluding f2 skips the pair.
        let capped = SelfIntersectionProbeOptions::default().with_max_face_slot(Some(f2.index()));
        assert_eq!(
            find_non_adjacent_crossing(&k, &mut brep, &capped).unwrap(),
            None
        );

        // Faces with a mark in common are not paired; other marks change nothing.
        let marked = |a: Vec<u32>, b: Vec<u32>| {
            SelfIntersectionProbeOptions::default().with_marks([(f1, a), (f2, b)])
        };
        assert_eq!(
            find_non_adjacent_crossing(&k, &mut brep, &marked(vec![7, 3], vec![5, 7])).unwrap(),
            None
        );
        assert_eq!(
            find_non_adjacent_crossing(&k, &mut brep, &marked(vec![3], vec![5])).unwrap(),
            Some(hit)
        );

        // Cancellation propagates immediately as Cancelled rather than Ok(None).
        let token = crate::kernel::CancelToken::new();
        token.cancel();
        k.set_cancel_token(token);
        let err =
            find_non_adjacent_crossing(&k, &mut brep, &SelfIntersectionProbeOptions::default())
                .unwrap_err();
        assert!(err.is_cancelled(), "expected Cancelled, got {err:?}");
    }

    /// tangency-labs/solidcraft#42712: every try of a refused join asks this of the same bodies.
    #[test]
    fn an_answer_is_kept_for_exactly_that_body_and_never_from_a_stopped_search() {
        let kept = |k: &Kernel| with_memo(k, |memo| memo.answers.len());
        let options = SelfIntersectionProbeOptions::default();
        let mut k = Kernel::default();
        let (brep, faces) = crossing_planes(&mut k);
        let copy = || brep.clone_for_trial_keeping_definitions().unwrap();

        // Stopped after each number of polls until the search ends: a stop keeps nothing.
        let mut polls = 0;
        let first = loop {
            k.set_cancel_token(crate::kernel::CancelToken::after_polls(polls));
            match find_non_adjacent_crossing(&k, &mut copy(), &options) {
                Err(e) => assert!(e.is_cancelled(), "{e}"),
                Ok(found) if kept(&k) > 0 => break found,
                Ok(_) => {}
            }
            assert_eq!(kept(&k), 0, "after {polls} polls");
            polls += 1;
        };
        assert!(polls > 1);
        k.cancel = None;
        assert_eq!(first.unwrap().faces(), faces);

        // A copy of the body has the same answer, and is not searched again.
        let again = find_non_adjacent_crossing(&k, &mut copy(), &options).unwrap();
        assert_eq!((again, kept(&k)), (first, 1));
        // So has another way to read contacts: it is the operation's, not the body's.
        k.set_contact_readings(crate::kernel::ContactReadings::default().along_all_over());
        let again = find_non_adjacent_crossing(&k, &mut copy(), &options).unwrap();
        assert_eq!((again, kept(&k)), (first, 1));

        // A body that was changed is asked again: here its second face moved off the first.
        let mut moved = copy();
        let away = Plane::from_normal(Point3::new(0.0, 50.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        moved.face_mut(faces[1]).unwrap().surface = Some(Surface::from(away));
        let moved = find_non_adjacent_crossing(&k, &mut moved, &options).unwrap();
        assert_eq!((moved, kept(&k)), (None, 2));
        // And so are other limits.
        let capped = options.with_max_face_slot(Some(faces[1].index()));
        let capped = find_non_adjacent_crossing(&k, &mut copy(), &capped).unwrap();
        assert_eq!((capped, kept(&k)), (None, 3));
    }

    /// What is in doubt between two faces of one operand must not start another try of the
    /// operation (tangency-labs/solidcraft#42712).
    #[test]
    fn a_question_about_one_body_leaves_the_operations_notes_alone() {
        let k = Kernel::default();
        let before = format!("{:?}", k.caches);
        let (asking, ..) = k.asking_of_one_body();
        let readings = asking.contact_readings();
        readings.note(true);
        assert!(readings.coincides_in_part());
        readings.crossings().note();
        readings.crossings().note_withheld(&[crate::kernel::Dip {
            at: [0.0; 3],
            middle: [0.0; 3],
            tolerances: 1.0,
        }]);
        assert!(readings.along_in_part() && readings.others().next().is_some());
        asking.caches.trace_ends.note_left_short();
        assert_eq!(format!("{:?}", k.caches), before);
    }
}
