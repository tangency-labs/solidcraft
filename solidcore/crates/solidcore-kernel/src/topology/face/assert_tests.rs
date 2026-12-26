//! The level-2 `SmFace::AssertValid` tests: coincident face vertices (test 32),
//! coincident face edges (test 33) and face loops meeting in UV (test 38).
//! Beside them, not upstream: [`loop_crosses_itself`], test 38's comparison within one loop.
//!
//! Upstream: `source/SMLib/src/SmFace.cpp`, `source/SMLib/inc/SmFace.h`.
//!
//! | Rust                            | Upstream                         |
//! |---------------------------------|----------------------------------|
//! | [`has_coincident_vertices`]     | `SmFace::HasCoincidentVertices`  |
//! | [`has_coincident_edges`]        | `SmFace::HasCoincidentEdges`     |
//! | `find_coincident_verts` (private) | `sm_FindCoincidentVerts`       |
//! | [`assert_test_face32`]          | `sm_AssertTestFace32`            |
//! | [`assert_test_face33`]          | `sm_AssertTestFace33`            |
//! | [`assert_test_face38`]          | `sm_AssertTestFace38`            |
//! | `do_loops_intersect_in_uv` (private) | `sm_DoLoopsIntersectInUV`   |
//!
//! Deviations:
//! - Out-params become return values: [`CoincidentVertices`] and [`CoincidentEdges`]
//!   hold the "to survive" / "to delete" lists. `HasCoincidentVertices` quits after the
//!   first pair only when the caller passes no survive list (upstream tests
//!   `pOptToSurviveVerts == NULL` twice); [`has_coincident_vertices`] takes that as
//!   `quit_early`. `HasCoincidentEdges` always passes its own lists to
//!   `HasCoincidentVertices`, and quits early when no edge survive list is passed
//!   (`quit_early` again). `sm_AssertTestFace32/33` pass none, so both quit early.
//! - `GlobalCoincidenceChecker`'s status is ignored by `HasCoincidentEdges`: a failed
//!   check leaves `rbAdditionalWorkNeeded` at the `FALSE` it was set to on entry (every
//!   `SER` return of the checker precedes its assignment) and the solutions empty, so
//!   the edge pair counts as coincident. A failing [`Curve::global_coincidence_checker`]
//!   is read the same way; [`SolidError::Unported`] propagates.
//! - Edge ends are `Option`s: upstream compares `NULL` vertex pointers like any other.
//! - **Candidates (#431, fork `ef9041d`).** Both pair searches read their vertices or
//!   edges once, in the order the first outer pass reads them, and visit only the
//!   partners that can pass their test: vertices a box search finds within twice
//!   `SM_EFF_ZERO`, edges starting at a vertex coincident with either end. They run
//!   the test unchanged on those, in the all-pairs order, so the pairs and the first
//!   error are upstream's; the searches are linear in the face, not quadratic.
//! - `sm_AssertTestFace38` dereferences the face surface; a face without one is
//!   [`SolidError::InvalidInput`] (`SmFace::AssertValid` only calls it with a surface).
//!   The surface is copied before the UV trim curves are built (building them mutates
//!   the B-rep, not the surface).

use std::collections::BTreeMap;

use crate::curve::curve::{Curve, CurveKind};
use crate::error::{Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent3d::Extent3d;
use crate::geom::solution_array::{ObjectKind, SolutionArray, SolutionObject, SolutionType};
use crate::geom::tol::xsect_tol_3d_from_zones;
use crate::intersect::curve_class::p3::curve_runs_along;
use crate::kernel::Kernel;
use crate::math::{Vec3, EFF_ZERO, EFF_ZERO_SQ};
use crate::nurbs::b_spline_curve::BoundingBoxRequest;
use crate::topology::brep::validation::spatial::SpatialIndex;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::edgeuse::p3 as eu3;
use crate::topology::{edge, loopuse, vertex};
use crate::topology::{Brep, EdgeId, FaceId, LoopId, VertexId};

const OP: &str = "topology::face::assert_tests";

/// A failed geometric assertion solve is inconclusive only for an ordinary status.
pub fn ignored_assert_result<T>(result: Result<T>) -> Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.is_unported_or_cancelled() => Err(error),
        Err(_) => Ok(None),
    }
}

fn null(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

/// The coincident vertex pairs [`has_coincident_vertices`] found
/// (`pOptToSurviveVerts`, `pOptToDeleteVerts`): `to_delete[i]` lies within
/// `SM_EFF_ZERO` of `to_survive[i]`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CoincidentVertices {
    /// Whether any pair was found (the return value).
    pub found: bool,
    /// The vertices with coincident partners, once per partner.
    pub to_survive: Vec<VertexId>,
    /// Each pair's partner.
    pub to_delete: Vec<VertexId>,
}

/// The coincident edge pairs [`has_coincident_edges`] found (`pOptToSurviveEdges`,
/// `pOptToDeleteEdges`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CoincidentEdges {
    /// Whether any pair was found (the return value).
    pub found: bool,
    /// The edges with coincident partners, once per partner.
    pub to_survive: Vec<EdgeId>,
    /// Each pair's partner.
    pub to_delete: Vec<EdgeId>,
}

/// `SmFace::HasCoincidentVertices`: the pairs of face vertices (`GetVertices` order)
/// closer than `SM_EFF_ZERO`. A vertex already listed as a partner is not paired
/// again. With `quit_early` the search stops before the next outer vertex once a pair
/// was found (upstream: no survive list passed).
///
/// # Errors
///
/// Those of [`crate::topology::face::p4::vertices`] and [`vertex::point`].
pub fn has_coincident_vertices(
    b: &Brep,
    f: FaceId,
    quit_early: bool,
) -> Result<CoincidentVertices> {
    let vertices = crate::topology::face::p4::vertices(b, f, None, false, None)?;
    let mut out = CoincidentVertices::default();
    let mut done = false;

    // (#431) the first outer vertex reads every point in order, so they are read once
    // up front; only the vertices a box search finds within twice SM_EFF_ZERO of a
    // vertex can pass the distance test, and they are tested in the all-pairs order
    let points = vertices
        .iter()
        .map(|&v| vertex::point(b, v))
        .collect::<Result<Vec<_>>>()?;
    let search = SpatialIndex::new(points.iter().map(|&p| Some(Extent3d::from_point(p))));

    // for every Vertex
    for (ii, (&to_survive, &survive_point)) in vertices.iter().zip(&points).enumerate() {
        if done {
            break;
        }

        // skip Vertices already on the pToDeleteVerts list
        if out.to_delete.contains(&to_survive) {
            continue;
        }

        // for every other vertex - look for coincident partners
        for jj in search.near_point(survive_point, 2.0 * EFF_ZERO) {
            if jj <= ii {
                continue;
            }
            let (Some(&to_delete), Some(&delete_point)) = (vertices.get(jj), points.get(jj)) else {
                continue;
            };
            let dist_sq = survive_point.distance_squared(delete_point);
            if dist_sq < EFF_ZERO_SQ {
                out.found = true;
                done = quit_early;
                out.to_survive.push(to_survive);
                out.to_delete.push(to_delete);
            }
        }
    }
    Ok(out)
}

/// `sm_FindCoincidentVerts`: `vertex` and every vertex the coincident pairs make it
/// coincident with (its surviving partner when it is a partner, then that vertex's
/// partners).
pub fn find_coincident_verts(
    vertex: Option<VertexId>,
    pairs: &CoincidentVertices,
) -> Vec<Option<VertexId>> {
    // init output
    let mut out = vec![vertex];
    let mut tgt = vertex;

    // See if pVertex is in the pToDeleteVerts
    if let Some(indx) = pairs.to_delete.iter().position(|&v| Some(v) == tgt) {
        // Make the surviving partner the TgtVertex
        tgt = pairs.to_survive.get(indx).copied();
        out.push(tgt);
    }

    // for every pToSurviveVerts vertex
    for (ii, &this_vertex) in pairs.to_survive.iter().enumerate() {
        if Some(this_vertex) == tgt {
            out.push(pairs.to_delete.get(ii).copied());
        }
    }
    out
}

/// The curve objects of the coincidence solutions (upstream names the edge curves):
/// their natural intervals.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CurveHandle(pub Extent1d);

impl SolutionObject for CurveHandle {
    fn kind(&self) -> ObjectKind {
        ObjectKind::Curve
    }
    fn natural_interval(&self) -> Option<Extent1d> {
        Some(self.0)
    }
}

/// The edge curve (`GetCurve()`), dereferenced only by the coincidence check.
fn edge_curve(b: &Brep, e: EdgeId) -> Result<Option<&Curve>> {
    Ok(b.edge(e)?.curve.as_ref())
}

fn deref(c: Option<&Curve>) -> Result<&Curve> {
    c.ok_or_else(|| null("HasCoincidentEdges: edge without curve"))
}

/// `SmFace::HasCoincidentEdges`: the pairs of face edges (`GetEdges` order) whose end
/// vertices are the same or coincident ([`has_coincident_vertices`]) in either
/// orientation and whose curves `GlobalCoincidenceChecker` (snapping to the ends)
/// finds coincident within the edges' cross-section tolerance: no more work needed,
/// or one or two range solutions. An edge already listed as a partner is not paired
/// again. With `quit_early` the search stops before the next outer edge once a pair
/// was found (upstream: no survive list passed).
///
/// # Errors
///
/// Those of the face, edge and vertex accessors; [`SolidError::InvalidInput`] for an
/// edge without curve; [`SolidError::Unported`] from the coincidence check.
pub fn has_coincident_edges(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    quit_early: bool,
) -> Result<CoincidentEdges> {
    let edges = crate::topology::face::p4::edges(b, f, None, false, None)?;
    let mut out = CoincidentEdges::default();

    // look for coincident vertices
    let verts = has_coincident_vertices(b, f, false)?;

    let mut done = false;

    // (#431) the first outer edge reads every edge in order, so the edges are read
    // once up front, and an edge is compared only with the later edges whose start
    // vertex is one of the vertices coincident with its start or end (as the test
    // below requires), in the all-pairs order
    let mut data = Vec::new();
    for (ii, &e) in edges.iter().enumerate() {
        let curve = edge_curve(b, e)?;
        let ivl = b.edge(e)?.interval;
        // the outer loop reads the tolerance before the ends, the inner one after
        let (zone_tol, start, end) = if ii == 0 {
            let zone_tol = edge::tolerance(b, e)?;
            (zone_tol, edge::start_vertex(b, e)?, edge::end_vertex(b, e)?)
        } else {
            let (start, end) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?);
            (edge::tolerance(b, e)?, start, end)
        };
        data.push((curve, ivl, zone_tol, start, end));
    }
    let mut edges_starting_at: BTreeMap<Option<VertexId>, Vec<usize>> = BTreeMap::new();
    for (jj, &(_, _, _, start, _)) in data.iter().enumerate() {
        edges_starting_at.entry(start).or_default().push(jj);
    }

    // for every Edge
    for (ii, (&to_survive, &(survive_curve, survive_ivl, survive_zone_tol, start, end))) in
        edges.iter().zip(&data).enumerate()
    {
        if done {
            break;
        }

        // skip edges already on the pToDeleteEdges list
        if out.to_delete.contains(&to_survive) {
            continue;
        }

        // Get list of all vertices coincident with pToSurviveEdge Start and End Vertices
        let start_verts = find_coincident_verts(start, &verts);
        let end_verts = find_coincident_verts(end, &verts);

        // for every other Edge - look for coincident partners
        let mut candidates: Vec<usize> = start_verts
            .iter()
            .chain(&end_verts)
            .filter_map(|v| edges_starting_at.get(v))
            .flatten()
            .copied()
            .filter(|&jj| jj > ii)
            .collect();
        candidates.sort_unstable();
        candidates.dedup();
        for jj in candidates {
            let (
                Some(&to_delete),
                Some(&(delete_curve, delete_ivl, delete_zone_tol, start_vertex, end_vertex)),
            ) = (edges.get(jj), data.get(jj))
            else {
                continue;
            };

            // only check edges which share common endPoint vertices
            if (start_verts.contains(&start_vertex) && end_verts.contains(&end_vertex))
                || (end_verts.contains(&start_vertex) && start_verts.contains(&end_vertex))
            {
                let xsect_tol = xsect_tol_3d_from_zones(k, survive_zone_tol, delete_zone_tol);
                let survive_curve = deref(survive_curve)?;
                let delete_curve = deref(delete_curve)?;
                let found = ignored_assert_result(survive_curve.global_coincidence_checker(
                    k,
                    &survive_ivl,
                    delete_curve,
                    &delete_ivl,
                    xsect_tol,
                    true,
                    [
                        Some(CurveHandle(survive_curve.natural_interval())),
                        Some(CurveHandle(delete_curve.natural_interval())),
                    ],
                ))?;
                // status ignored: a failed check leaves bAdditionalWorkNeeded FALSE
                let (additional_work_needed, types) = match found {
                    Some(c) => (
                        c.additional_work_needed,
                        c.solutions
                            .iter()
                            .map(|s| s.solution_type)
                            .collect::<Vec<_>>(),
                    ),
                    None => (false, Vec::new()),
                };

                // check for coincidence
                let range = |i: usize| types.get(i) == Some(&SolutionType::RangeOfValues);
                if (!additional_work_needed
                    || (types.len() == 1 && range(0))
                    || (types.len() == 2 && range(0) && range(1)))
                    && !enclosures_part(
                        k,
                        (survive_curve, &survive_ivl),
                        (delete_curve, &delete_ivl),
                        xsect_tol,
                    )?
                {
                    out.found = true;
                    done = quit_early;
                    out.to_survive.push(to_survive);
                    out.to_delete.push(to_delete);
                }
            }
        }
    }
    Ok(out)
}

/// Not upstream (#30012): whether two edge curves the sampled coincidence check read as one
/// place are not one by the enclosures the boolean decides it with. Both curves have certified
/// hulls over their intervals ([`Curve::piece_hull_points`]: lines, B-splines and the conics
/// on them), and [`curve_runs_along`] does not prove them within `tol` of each other as wholes.
///
/// The check samples the gap between the curves at a few points
/// ([`Curve::curve_max_distance_between`]) and finds the curves coincident when no sample is
/// past `tol`; a sample beside the largest gap reads it short. The boolean merges an
/// intersection curve into an edge only when [`curve_runs_along`] proves it (the run along an
/// edge of `classify_edge_interval`), so the edges it keeps apart are the ones that proof
/// refuses. A boss overhanging a block's edge by 2e-5 at a tolerance sum of 2e-5 left the
/// sliver of its bottom face (the arc 2.0000000000131e-5 from the block's edge at its apex),
/// and the check, whose samples missed the apex by 1.7e-6 along the edge, read the gap as
/// 1.99999997e-5 and refused the face (`SmFace` test 33). A pair either curve has no hull
/// for keeps the sampled answer.
///
/// # Errors
///
/// Those of the evaluations and of the drops of [`curve_runs_along`].
fn enclosures_part(
    k: &Kernel,
    (a, a_ivl): (&Curve, &Extent1d),
    (b, b_ivl): (&Curve, &Extent1d),
    tol: f64,
) -> Result<bool> {
    if a.piece_hull_points(a_ivl).is_none() || b.piece_hull_points(b_ivl).is_none() {
        return Ok(false);
    }
    Ok(!curve_runs_along(k, a, a_ivl, b, b_ivl, tol)?)
}

/// `sm_AssertTestFace32` (no output lists): `true` when the face has no coincident
/// vertices.
///
/// # Errors
///
/// Those of [`has_coincident_vertices`].
pub fn assert_test_face32(b: &Brep, f: FaceId) -> Result<bool> {
    Ok(!has_coincident_vertices(b, f, true)?.found)
}

/// `sm_AssertTestFace33` (no output lists): `true` when the face has no coincident
/// edges.
///
/// # Errors
///
/// Those of [`has_coincident_edges`].
pub fn assert_test_face33(k: &Kernel, b: &Brep, f: FaceId) -> Result<bool> {
    Ok(!has_coincident_edges(k, b, f, true)?.found)
}

/// The UV trim curve `GetOrCreateUVTrimCurve(pUVCurve)` gives (built when missing);
/// `None` when the call fails or gives none (inconclusive).
pub fn uv_curve(k: &Kernel, b: &mut Brep, eu: crate::topology::EdgeuseId) -> Result<Option<Curve>> {
    let fetch = eu3::get_or_create_uv_trim_curve(k, b, eu, false, false, true)?;
    if fetch.status.is_err() {
        return Ok(None);
    }
    Ok(eu1::uv_trim_curve(b, eu)?.0.cloned())
}

/// A UV trim curve as test 38 compares it: the curve, its natural interval and the
/// box of a B-spline or line over that interval (`None`: always compared).
struct UvTrim {
    curve: Curve,
    interval: Extent1d,
    bbox: Option<Extent3d>,
}

/// [`uv_curve`] of `eu` with its interval and box.
fn uv_trim(k: &Kernel, b: &mut Brep, eu: crate::topology::EdgeuseId) -> Result<Option<UvTrim>> {
    let Some(curve) = uv_curve(k, b, eu)? else {
        return Ok(None);
    };
    Ok(Some(boxed_trim(k, curve)))
}

fn boxed_trim(k: &Kernel, curve: Curve) -> UvTrim {
    let interval = curve.natural_interval();
    let req = BoundingBoxRequest {
        normal: true,
        pseudo: false,
        polar: false,
    };
    let bbox = match curve.kind() {
        CurveKind::BSpline(_) | CurveKind::Line(_) => curve
            .calculate_bounding_box(k, &interval, req, true)
            .ok()
            .and_then(|found| found.normal),
        _ => None,
    };
    UvTrim {
        curve,
        interval,
        bbox,
    }
}

/// One face loop's edge uses and the UV trims test 38 has read for them, kept across
/// its loop pairs. `trims[i]` is `None` until edge use `i` is read, and stays `None`
/// when its trim does not build (read again wherever upstream reads it again).
struct LoopTrims {
    edgeuses: Vec<crate::topology::EdgeuseId>,
    trims: Vec<Option<UvTrim>>,
    /// Every edge use has been read once (in order).
    read: bool,
    /// The box index of the trims, once every edge use has been read (a trim that
    /// had not built then is unbounded: always a candidate).
    index: Option<SpatialIndex>,
    /// The union of the trims' boxes, once every edge use has been read and every
    /// trim has a box.
    bbox: Option<Extent3d>,
}

impl LoopTrims {
    fn new(b: &Brep, l: LoopId) -> Result<Self> {
        let edgeuses = loopuse::loop_edgeuses(b, l)?;
        let trims = edgeuses.iter().map(|_| None).collect();
        Ok(Self {
            edgeuses,
            trims,
            read: false,
            index: None,
            bbox: None,
        })
    }

    /// Marks every edge use read, and takes the loop's box when every trim has one.
    fn finish_read(&mut self) {
        self.read = true;
        let mut boxes = self.trims.iter().map(|t| t.as_ref().and_then(|t| t.bbox));
        self.bbox = boxes
            .next()
            .flatten()
            .and_then(|first| boxes.try_fold(first, |acc, b| Some(acc.union(&b?))));
    }

    /// Once all trims have been read, visit nearby boxes in loop order.
    /// Without a usable query box or margin the caller must visit every trim.
    fn indexed_candidates(
        &mut self,
        bbox: Option<Extent3d>,
        margin: Option<f64>,
    ) -> Option<Vec<usize>> {
        const EDGE_INDEX_THRESHOLD: usize = 8;
        if self.trims.len() <= EDGE_INDEX_THRESHOLD {
            return None;
        }
        let (bbox, margin) = (bbox?, margin?);
        let index = self.index.get_or_insert_with(|| {
            SpatialIndex::new(self.trims.iter().map(|t| t.as_ref().and_then(|t| t.bbox)))
        });
        Some(index.boxes_in_box(&bbox, margin))
    }

    /// Trim `i`, read now unless it already was (a trim, once built, reads back the
    /// same: `GetOrCreateUVTrimCurve` only builds a missing one).
    fn get(&mut self, k: &Kernel, b: &mut Brep, i: usize) -> Result<Option<&UvTrim>> {
        let Some(&eu) = self.edgeuses.get(i) else {
            return Ok(None);
        };
        let Some(slot) = self.trims.get_mut(i) else {
            return Ok(None);
        };
        if slot.is_none() {
            *slot = uv_trim(k, b, eu)?;
        }
        Ok(slot.as_ref())
    }
}

/// Whether two trims' boxes come within `margin`, or a box is unknown (always
/// compared).
fn trims_near(t1: &UvTrim, t2: &UvTrim, margin: Option<f64>) -> bool {
    match (t1.bbox, t2.bbox, margin) {
        (Some(b1), Some(b2), Some(m)) => !b1.are_disjoint(&b2, m),
        _ => true,
    }
}

/// `GlobalCurveIntersect` of two UV trims at `uv_tol`: whether it gives a solution
/// (`false` when it fails: status ignored).
fn trims_intersect(k: &Kernel, t1: &UvTrim, t2: &UvTrim, uv_tol: f64) -> Result<bool> {
    Ok(trim_contacts(k, t1, t2, uv_tol)?.is_some_and(|hits| !hits.is_empty()))
}

fn trim_contacts(
    k: &Kernel,
    t1: &UvTrim,
    t2: &UvTrim,
    uv_tol: f64,
) -> Result<Option<SolutionArray<CurveHandle>>> {
    ignored_assert_result(t1.curve.global_curve_intersect::<CurveHandle>(
        k,
        &t1.interval,
        &t2.curve,
        &t2.interval,
        uv_tol,
        &crate::curve::curve::p8::CurveIntersectOptions::default(),
    ))
}

/// The work test 38 did: loop pairs, trim pairs whose boxes were compared, and trim
/// pairs intersected.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Face38Counts {
    loop_pairs: usize,
    /// Trim pairs whose boxes were compared.
    pub trim_pairs: usize,
    /// Trim pairs intersected.
    pub intersections: usize,
}

/// `sm_DoLoopsIntersectInUV`: whether any UV trim curve of `loop1` meets one of `loop2`
/// (`GlobalCurveIntersect` at `uv_tol`, the surface zone tolerance mapped to UV at the
/// domain middle, gives a solution). Missing trim curves are built; edge uses whose
/// curve does not build, and pairs whose intersection fails, are skipped.
///
/// Deviation (pruning only, never a different answer): a pair of B-spline or line
/// trims whose boxes are farther apart than `margin` is not intersected, nor a pair
/// of loops whose trims all have boxes, with the loops' boxes that far apart.
/// `GlobalCurveIntersect` gives such a pair no solution: two lines' boxes, one grown
/// by the tolerance, are disjoint (its first test); a curve's cache tree is built
/// from the control boxes of its Bézier spans, which lie inside the curve's control
/// box, so the root boxes are disjoint (its first test after the analytic one); and
/// the curves themselves are farther apart than the tolerance either way. `margin`
/// is twice the tolerance so that rounding in those tests cannot keep a pair this one
/// drops. The trims are read in upstream's order (each trim when upstream first reads
/// it, never one it would not reach before returning; one that did not build is read
/// again wherever upstream reads it again), so the trims built, the verdict and the
/// first error are upstream's. The work is linear in the loops' trims, not their
/// product.
fn do_loops_intersect_in_uv(
    k: &Kernel,
    b: &mut Brep,
    loop1: &mut LoopTrims,
    loop2: &mut LoopTrims,
    uv_tol: f64,
    counts: &mut Face38Counts,
) -> Result<bool> {
    let margin = (uv_tol.is_finite() && uv_tol >= 0.0).then_some(2.0 * uv_tol);

    // both loops read, every trim boxed, and the loops' boxes apart: no pair meets
    if let (Some(b1), Some(b2), Some(m)) = (loop1.bbox, loop2.bbox, margin) {
        if b1.are_disjoint(&b2, m) {
            return Ok(false);
        }
    }

    // for every Loop1 UVTrimCurve
    for i in 0..loop1.edgeuses.len() {
        let Some(t1) = loop1.get(k, b, i)? else {
            continue; // inconclusive - nothing to intersect
        };

        // Once loop2 has been read with a finite bbox, a trim of loop1 whose bbox is
        // disjoint from all of loop2 cannot meet any trim of loop2: skip loop2 in O(1)
        // so outer-vs-small-hole pairs stay linear in trims without building an index.
        if loop2.read
            && t1
                .bbox
                .zip(loop2.bbox)
                .zip(margin)
                .is_some_and(|((tb1, lb2), m)| tb1.are_disjoint(&lb2, m))
        {
            continue;
        }

        // the first time: every Loop2 UVTrimCurve in order, as upstream reads them;
        // later (for large loops) only those whose boxes come near this one, in order
        // (a trim without box, or one that did not build, is always visited)
        if loop2.read {
            if let Some(candidates) = loop2.indexed_candidates(t1.bbox, margin) {
                for j in candidates {
                    let Some(t2) = loop2.get(k, b, j)? else {
                        continue; // inconclusive - nothing to intersect
                    };
                    counts.trim_pairs += 1;
                    if !trims_near(t1, t2, margin) {
                        continue; // boxes apart: no solution
                    }
                    counts.intersections += 1;
                    if trims_intersect(k, t1, t2, uv_tol)? {
                        return Ok(true);
                    }
                }
                continue;
            }
        }
        for j in 0..loop2.edgeuses.len() {
            let Some(t2) = loop2.get(k, b, j)? else {
                continue; // inconclusive - nothing to intersect
            };
            counts.trim_pairs += 1;
            if !trims_near(t1, t2, margin) {
                continue; // boxes apart: no solution
            }
            counts.intersections += 1;
            if trims_intersect(k, t1, t2, uv_tol)? {
                return Ok(true);
            }
        }
        if !loop2.read {
            loop2.finish_read();
            if let (Some(b1), Some(b2), Some(m)) = (loop1.bbox, loop2.bbox, margin) {
                if b1.are_disjoint(&b2, m) {
                    return Ok(false);
                }
            }
        }
    }
    if !loop1.read {
        loop1.finish_read();
    }

    // arrive here when no intersection was found
    Ok(false)
}

/// `sm_AssertTestFace38`: `true` when no two loops of the face meet in its UV space
/// (`sm_DoLoopsIntersectInUV` for every loop pair, `GetLoops` order). A face with
/// fewer than two loops passes.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a face without surface (upstream dereferences
/// it); those of the loop, trim curve, tolerance and intersection computations
/// ([`SolidError::Unported`] included).
pub fn assert_test_face38(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<bool> {
    Ok(assert_test_face38_counted(k, b, f)?.0)
}

/// Checks whether loops `ii` and `jj` of `f` intersect in UV, lazily initializing their
/// `LoopTrims` and the face's mapped UV tolerance on first use.
#[allow(clippy::too_many_arguments)]
fn check_face38_loop_pair(
    k: &Kernel,
    b: &mut Brep,
    surface: &crate::surface::surface::Surface,
    zone_tol_3d: f64,
    loops: &[LoopId],
    trims: &mut [Option<LoopTrims>],
    uv_tol: &mut Option<f64>,
    counts: &mut Face38Counts,
    ii: usize,
    jj: usize,
) -> Result<bool> {
    counts.loop_pairs += 1;
    for (slot, &l) in [(ii, loops.get(ii)), (jj, loops.get(jj))]
        .iter()
        .filter_map(|&(i, l)| l.map(|l| (i, l)))
    {
        if let Some(t @ None) = trims.get_mut(slot) {
            *t = Some(LoopTrims::new(b, l)?);
        }
    }
    let tol = if let Some(tol) = *uv_tol {
        tol
    } else {
        // UVTrimCurves are measured in UVSpace, so the 3d ZoneTol has to be mapped there
        let mid = surface.natural_uv_domain_with_nurb(k)?.mid();
        let tol = crate::surface::surface::p1::map_to_2d(k, zone_tol_3d, mid, surface)?;
        *uv_tol.insert(tol)
    };
    // the second loop is taken out while the first is borrowed, then put back
    let mut second = trims.get_mut(jj).and_then(Option::take);
    let (Some(Some(l1)), Some(l2)) = (trims.get_mut(ii), second.as_mut()) else {
        return Err(null("sm_AssertTestFace38: loop out of range"));
    };
    let met = do_loops_intersect_in_uv(k, b, l1, l2, tol, counts)?;
    if let Some(slot) = trims.get_mut(jj) {
        *slot = second;
    }
    Ok(met)
}

/// [`assert_test_face38`] with the work it did.
pub fn assert_test_face38_counted(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
) -> Result<(bool, Face38Counts)> {
    const INNER_LOOP_INDEX_THRESHOLD: usize = 8;

    let mut counts = Face38Counts::default();
    let loops = crate::topology::face::p2::loops(b, f, false, None)?;
    let (surface, zone_tol_3d) = {
        let s = crate::topology::face::p2::surface(b, f)?
            .ok_or_else(|| null("sm_AssertTestFace38: face without surface"))?;
        let copy = s.clone();
        // Use the face's own zone tolerance only when finer than the copy's (main's) zone, so
        // coarser-than-default imported parts do not get a stricter loop-touch check than main.
        let zt = crate::surface::surface::p1::zone_tol_3d(k, s)?
            .min(crate::surface::surface::p1::zone_tol_3d(k, &copy)?);
        (copy, zt)
    };

    // no work - a Face with fewer than 2 Loops has no Loop pair to intersect
    if loops.len() < 2 {
        return Ok((true, counts));
    }

    // each loop's edge uses and trims, read when upstream first reads them; the UV
    // tolerance, which depends on the surface alone, once
    let mut trims: Vec<Option<LoopTrims>> = loops.iter().map(|_| None).collect();
    let mut uv_tol = None;

    // Pass ii == 0 (outer loop vs every inner loop) in exact upstream order, lazily
    // populating every inner loop's trims and bounding box on first touch.
    for jj in 1..loops.len() {
        if check_face38_loop_pair(
            k,
            b,
            &surface,
            zone_tol_3d,
            &loops,
            &mut trims,
            &mut uv_tol,
            &mut counts,
            0,
            jj,
        )? {
            return Ok((false, counts));
        }
    }

    // For faces with many inner loops, index inner-loop bounding boxes once so inner-vs-inner
    // checks skip provably disjoint pairs (where `do_loops_intersect_in_uv` would immediately
    // return false on its loop-box check) while visiting all candidates in ascending order.
    let margin = uv_tol
        .filter(|&tol| tol.is_finite() && tol >= 0.0)
        .map(|tol| 2.0 * tol);
    let inner_index = if loops.len() > INNER_LOOP_INDEX_THRESHOLD + 1
        && margin.is_some()
        && trims
            .iter()
            .skip(1)
            .all(|t| t.as_ref().is_some_and(|t| t.read))
    {
        Some(SpatialIndex::new(
            trims
                .iter()
                .skip(1)
                .map(|t| t.as_ref().and_then(|t| t.bbox)),
        ))
    } else {
        None
    };

    // for every pair of inner Face Loops
    for ii in 1..loops.len() {
        if let (Some(index), Some(m), Some(b1)) = (
            inner_index.as_ref(),
            margin,
            trims.get(ii).and_then(Option::as_ref).and_then(|t| t.bbox),
        ) {
            for slot in index.boxes_in_box(&b1, m) {
                let jj = slot + 1;
                if jj <= ii {
                    continue;
                }
                if check_face38_loop_pair(
                    k,
                    b,
                    &surface,
                    zone_tol_3d,
                    &loops,
                    &mut trims,
                    &mut uv_tol,
                    &mut counts,
                    ii,
                    jj,
                )? {
                    return Ok((false, counts));
                }
            }
        } else {
            for jj in ii + 1..loops.len() {
                if check_face38_loop_pair(
                    k,
                    b,
                    &surface,
                    zone_tol_3d,
                    &loops,
                    &mut trims,
                    &mut uv_tol,
                    &mut counts,
                    ii,
                    jj,
                )? {
                    return Ok((false, counts));
                }
            }
        }
    }

    // arrive here when no two Face Loops intersect
    Ok((true, counts))
}

/// Whether a loop of face `f` runs across itself in the face's UV space: two of its edge uses
/// that are not neighbours in the loop meet (`GlobalCurveIntersect` at test 38's UV tolerance).
/// Test 38 compares the trims of two different loops only, so a single loop shaped like a bow
/// tie passes the check; this is the same comparison within one loop. Not upstream.
///
/// Pairs that may meet in a valid loop are not compared: neighbouring edge uses (they share a
/// vertex), two uses of one edge (a seam) and two uses with a vertex in common (a loop through
/// one vertex twice). Edge uses whose trim does not build, and pairs whose intersection fails,
/// are skipped, as in test 38: `false` is no proof that the loop is simple.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a face without surface; those of the loop, trim curve,
/// tolerance and intersection computations ([`SolidError::Unported`] included).
pub fn loop_crosses_itself(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<bool> {
    Ok(loop_contacts(k, b, f, Contact::Any)? != 0)
}

/// Number of boundary loops of `f` that pass through themselves. Isolated
/// touches and coincident stretches do not establish a crossing.
///
/// # Errors
///
/// Those of [`loop_crosses_itself`] and of evaluating the trims at a contact.
pub fn self_crossing_loop_count(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<usize> {
    loop_contacts(k, b, f, Contact::Crossing)
}

/// Boundary geometry for [`self_crossing_loop_count`] within one operation. A copied face
/// can have all new arena ids. Number edges by first use within each loop so
/// the key still distinguishes a seam from two different edges. Geometry
/// without a digest always requires a fresh check.
#[must_use]
pub fn self_crossing_key(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
) -> Option<crate::geom::content::ContentId> {
    use crate::geom::content::Digest;
    use crate::surface::surface::SurfaceKind;
    use crate::topology::face::p2;

    let surface = p2::surface(b, f).ok()??;
    let plane = matches!(surface.kind(), SurfaceKind::Plane(_));
    let mut key = Digest::new();
    key.u128(surface.content_id()?);
    key.f64(crate::surface::surface::p1::zone_tol_3d(k, surface).ok()?);
    for l in p2::loops(b, f, false, None).ok()? {
        let uses = loopuse::loop_edgeuses(b, l).ok()?;
        if uses.len() < 4 {
            continue;
        }
        key.usize(uses.len());
        let mut first = BTreeMap::new();
        for (i, eu) in uses.into_iter().enumerate() {
            let edge = eu1::edge(b, eu).ok()??;
            key.usize(*first.entry(edge).or_insert(i));
            key.hashed(&eu1::orientation(b, eu).ok()?);
            // Copying can discard cached planar trims. A plane has a unique
            // projection of each bounded edge. Elsewhere require the actual
            // UV trim, since e.g. a seam has two parameter-space images.
            if plane {
                let span = edge::interval(b, edge).ok()?;
                key.u128(edge::curve(b, edge).ok()??.content_id()?);
                key.f64(span.min());
                key.f64(span.max());
            } else {
                key.u128(eu1::uv_trim_curve(b, eu).ok()?.0?.content_id()?);
            }
        }
    }
    Some(key.finish())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Contact {
    Any,
    Crossing,
}

fn loop_contacts(k: &Kernel, b: &mut Brep, f: FaceId, kind: Contact) -> Result<usize> {
    let loops = crate::topology::face::p2::loops(b, f, false, None)?;
    let (surface, zone_tol_3d) = {
        let s = crate::topology::face::p2::surface(b, f)?
            .ok_or_else(|| null("loop_crosses_itself: face without surface"))?;
        let copy = s.clone();
        // Use the face's own zone tolerance only when finer than the copy's (main's) zone, so
        // coarser-than-default imported parts do not get a stricter loop-touch check than main.
        let zt = crate::surface::surface::p1::zone_tol_3d(k, s)?
            .min(crate::surface::surface::p1::zone_tol_3d(k, &copy)?);
        (copy, zt)
    };
    let mut uv_tol = None;
    let mut count = 0_usize;
    'loops: for l in loops {
        let mut trims = LoopTrims::new(b, l)?;
        let n = trims.edgeuses.len();
        if n < 4 {
            continue; // every pair is a pair of neighbours
        }
        let mut ends = Vec::new();
        for &eu in &trims.edgeuses {
            let e = eu1::edge(b, eu)?;
            let vs = match e {
                Some(e) => [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?],
                None => [None, None],
            };
            ends.push((e, vs));
        }
        let tol = if let Some(tol) = uv_tol {
            tol
        } else {
            let mid = surface.natural_uv_domain_with_nurb(k)?.mid();
            let tol = crate::surface::surface::p1::map_to_2d(k, zone_tol_3d, mid, &surface)?;
            *uv_tol.insert(tol)
        };
        let margin = (tol.is_finite() && tol >= 0.0).then_some(2.0 * tol);
        // every trim built once, before the pairs borrow them
        for i in 0..n {
            trims.get(k, b, i)?;
        }
        for i in 0..n {
            let Some(Some(trim)) = trims.trims.get(i) else {
                continue;
            };
            let candidates = match trims.indexed_candidates(trim.bbox, margin) {
                Some(near) => near,
                None => (i + 2..n).collect(),
            };
            for j in candidates {
                if j < i + 2 || (i == 0 && j == n - 1) {
                    continue; // already visited or neighbours, including across the start
                }
                let (Some((ei, vi)), Some((ej, vj))) = (ends.get(i), ends.get(j)) else {
                    continue;
                };
                if ei.is_some() && ei == ej {
                    continue; // one edge used twice: a seam
                }
                if kind == Contact::Any && vi.iter().flatten().any(|v| vj.contains(&Some(*v))) {
                    continue; // a vertex in common: the loop passes it twice
                }
                let (Some(Some(t1)), Some(Some(t2))) = (trims.trims.get(i), trims.trims.get(j))
                else {
                    continue; // inconclusive - nothing to intersect
                };
                if !trims_near(t1, t2, margin) {
                    continue;
                }
                let Some(hits) = trim_contacts(k, t1, t2, tol)? else {
                    continue;
                };
                if kind == Contact::Any && !hits.is_empty() {
                    return Ok(1);
                }
                for hit in hits.as_slice() {
                    if hit.solution_type != SolutionType::SingleValue {
                        continue;
                    }
                    let (Some(&eu_i), Some(&eu_j)) = (trims.edgeuses.get(i), trims.edgeuses.get(j))
                    else {
                        continue;
                    };
                    let (Some(first), Some(second)) = (
                        departure_rays(k, b, eu_i, t1, hit.start.param(0)?, tol)?,
                        departure_rays(k, b, eu_j, t2, hit.start.param(1)?, tol)?,
                    ) else {
                        continue;
                    };
                    if rays_alternate(first, second) {
                        count = count.saturating_add(1);
                        continue 'loops;
                    }
                }
            }
        }
    }
    Ok(count)
}

/// The two directions away from this visit to a contact in UV. At an interior
/// knot the one-sided tangents can differ. At a vertex follow the adjacent use in the
/// loop, so a second visit to the same vertex has its own pair of directions.
fn departure_rays(
    k: &Kernel,
    b: &Brep,
    eu: crate::topology::EdgeuseId,
    trim: &UvTrim,
    t: f64,
    tol: f64,
) -> Result<Option<[Vec3; 2]>> {
    use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
    let tangent = |curve: &Curve, at: f64, from_left: bool| -> Result<Option<Vec3>> {
        let eval = curve.evaluate(k, at, 1, from_left, false)?;
        Ok(eval.get(1).and_then(|v| v.unitize().ok()))
    };
    let point = trim.curve.evaluate_point(k, t)?;
    let (lo, hi) = (trim.interval.min(), trim.interval.max());
    let at_lo = point.distance(trim.curve.evaluate_point(k, lo)?) <= tol;
    let at_hi = point.distance(trim.curve.evaluate_point(k, hi)?) <= tol;
    if !at_lo && !at_hi {
        if !(lo < t && t < hi) {
            return Ok(None);
        }
        // Span selection is exact. A hit rounded just past a corner would
        // read both tangents from one span. Snap by UV distance, using
        // parameter distance only to distinguish visits to the same point.
        let mut at = t;
        if let CurveKind::BSpline(spline) = trim.curve.kind() {
            let knots = spline.nurb_ref()?.knots();
            let mut best = (tol, f64::INFINITY);
            for &u in knots.chunk_by(|a, b| a == b).filter_map(|run| run.first()) {
                if lo < u && u < hi {
                    let distance = point.distance(trim.curve.evaluate_point(k, u)?);
                    let candidate = (distance, (u - t).abs());
                    if candidate < best {
                        best = candidate;
                        at = u;
                    }
                }
            }
        }
        // The spline evaluator names the end of the span at t: Side::Right
        // (false) ends there, Side::Left (true) starts there.
        return Ok(tangent(&trim.curve, at, false)?
            .zip(tangent(&trim.curve, at, true)?)
            .map(|(incoming, outgoing)| [-incoming, outgoing]));
    }
    let at_start = at_lo == (eu1::orientation(b, eu)? == OrientType::Same);
    let neighbor = if at_start {
        eu1::cw_edgeuse(b, eu)?
    } else {
        eu1::ccw_edgeuse(b, eu)?
    };
    let Some(other) = neighbor else {
        return Ok(None);
    };
    let Some(curve) = eu1::uv_trim_curve(b, other)?.0 else {
        return Ok(None);
    };
    let other_lo = at_start != (eu1::orientation(b, other)? == OrientType::Same);
    let away = |c: &Curve, low: bool| -> Result<Option<Vec3>> {
        let span = c.natural_interval();
        let end = if low { span.min() } else { span.max() };
        Ok(tangent(c, end, !low)?.map(|v| if low { v } else { -v }))
    };
    Ok(away(&trim.curve, at_lo)?
        .zip(away(curve, other_lo)?)
        .map(|(a, b)| [a, b]))
}

/// A crossing has alternating rays in cyclic order. The smaller sector between
/// the first pair contains exactly one of the other pair. A shared ray is a
/// tangency. For a straight first branch this is the opposite-side test.
fn rays_alternate([a, b]: [Vec3; 2], [c, d]: [Vec3; 2]) -> bool {
    let side = |u: Vec3, v: Vec3| u.cross(v).z;
    for u in [a, b] {
        for v in [c, d] {
            if side(u, v).abs() <= crate::math::EFF_ZERO_SQRT && u.dot(v) > 0.0 {
                return false;
            }
        }
    }
    let (left, right) = if side(a, b) < 0.0 { (b, a) } else { (a, b) };
    let inside = |v| side(left, v) > 0.0 && side(v, right) > 0.0;
    inside(c) != inside(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_status_face_assertion_failures_are_not_inconclusive() {
        assert_eq!(ignored_assert_result(Ok(7)), Ok(Some(7)));
        assert_eq!(
            ignored_assert_result::<()>(Err(SolidError::sm_err("ordinary-solve"))),
            Ok(None)
        );
        for error in [
            SolidError::cancelled("face-assert-solve"),
            SolidError::unported("face-assert-solve", "unit"),
            SolidError::FaceTrimsUnavailable {
                operation: "face-assert-solve",
                entity: crate::error::EntityRef::Face(FaceId::from_index(0)),
            },
        ] {
            assert_eq!(ignored_assert_result::<()>(Err(error.clone())), Err(error));
        }
    }
    use crate::boolean::api_brep::boolean_difference;
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::math::{Point3, Vec3};
    use crate::primitive::api_primitives::{create_box, create_cylinder};
    use crate::topology::face::{p2, p4};

    /// Both spans meet AB at the spline's interior knot. Before rotation,
    /// the outgoing span crosses AB only when its end is below it.
    #[test]
    fn a_corner_inside_one_trim_can_touch_or_cross() {
        use crate::geom::certified::{next_down, next_up};
        use crate::math::det::{cos, sin};
        use crate::nurbs::b_spline_curve::BSplineCurveForm;
        use crate::primitive::api_curves::{
            create_canonical_curve, create_line_segment, CanonicalCurveParams,
        };
        use crate::primitive::api_trim_ops::create_planar_faces_with_edges;

        let mut k = Kernel::default();
        let mut check = |degree, u, x, angle, a: Point3, y, crossings| {
            let axis = Vec3::new(cos(angle), sin(angle), 0.0);
            let up = Vec3::new(-axis.y, axis.x, 0.0);
            let b = a + axis * 6.0;
            let c = b + up * 5.0;
            let d = a + up * y;
            let knot = a + axis * x;
            // Raising each straight span to degree two keeps the same C0 corner.
            let points: &[Point3] = if degree == 1 {
                &[c, knot, d]
            } else {
                &[c, (c + knot) * 0.5, knot, (knot + d) * 0.5, d]
            };
            let corner = create_canonical_curve(&CanonicalCurveParams {
                points,
                knots: &[0.0, u, 1.0],
                knot_multiplicities: &[degree + 1, degree, degree + 1],
                weights: None,
                degree,
                form: BSplineCurveForm::Unspecified,
            })
            .unwrap();
            let line = |p, q| Curve::from(create_line_segment(p, q).unwrap());
            let curves = [line(a, b), line(b, c), Curve::from(corner), line(d, a)];
            let (mut body, edges) = create_planar_faces_with_edges(&mut k, &curves).unwrap();
            // The intersector can round to either side of the knot.
            let &(edge, _) = edges.iter().find(|&&(_, i)| i == 2).unwrap();
            let eu = eu1::primary_edgeuse(&body, edge).unwrap().unwrap();
            let trim = boxed_trim(&k, curves[2].clone());
            for t in [u, next_down(u), next_up(u)] {
                let rays = departure_rays(&k, &body, eu, &trim, t, 1e-5)
                    .unwrap()
                    .unwrap();
                assert!(rays[0].distance((c - knot).unitize().unwrap()) < 1e-12);
                assert!(rays[1].distance((d - knot).unitize().unwrap()) < 1e-12);
                assert_eq!(rays_alternate([-axis, axis], rays), y < 0.0);
            }
            let faces = crate::topology::brep::p1::faces(&body, None).unwrap();
            let [face] = faces.as_slice() else {
                panic!("expected one planar face");
            };
            assert!(loop_crosses_itself(&k, &mut body, *face).unwrap());
            assert_eq!(
                self_crossing_loop_count(&k, &mut body, *face).unwrap(),
                crossings
            );
        };
        for (y, crossings) in [(2.0, 0), (-2.0, 1)] {
            check(1, 0.5, 3.0, 0.0, Point3::ZERO, y, crossings);
            for degree in [1, 2] {
                check(
                    degree,
                    0.8238147087027349,
                    2.577205353425347,
                    3.019533612652957,
                    Point3::new(120.0, -85.0, 0.0),
                    y,
                    crossings,
                );
            }
        }
    }

    /// In a regular polygon each box meets just itself and the two neighbours.
    /// Count candidates before any pair filtering, independent of machine speed.
    #[test]
    fn a_long_clean_outline_visits_only_nearby_trims() {
        use crate::primitive::api_curves::create_regular_polygon;

        let k = Kernel::default();
        let sides = create_regular_polygon(Point3::ZERO, 10_000, 100.0).unwrap();
        let mut outline = LoopTrims {
            edgeuses: Vec::new(),
            trims: sides
                .into_iter()
                .map(|line| Some(boxed_trim(&k, Curve::from(line))))
                .collect(),
            read: true,
            index: None,
            bbox: None,
        };
        let mut visits = 0;
        for i in 0..outline.trims.len() {
            let bbox = outline.trims[i].as_ref().unwrap().bbox;
            visits += outline.indexed_candidates(bbox, Some(2e-5)).unwrap().len();
        }
        assert_eq!(visits, 30_000);
    }

    fn all_pass(k: &Kernel, b: &mut Brep) {
        let faces = crate::topology::brep::p1::faces(b, None).unwrap();
        for f in faces {
            assert!(assert_test_face32(b, f).unwrap(), "{f:?} test 32");
            assert!(assert_test_face33(k, b, f).unwrap(), "{f:?} test 33");
            assert!(assert_test_face38(k, b, f).unwrap(), "{f:?} test 38");
        }
    }

    fn edge_between(b: &Brep, f: FaceId, v1: VertexId, v2: VertexId) -> EdgeId {
        p4::edges(b, f, None, false, None)
            .unwrap()
            .into_iter()
            .find(|&e| {
                let s = edge::start_vertex(b, e).unwrap();
                let t = edge::end_vertex(b, e).unwrap();
                (s, t) == (Some(v1), Some(v2)) || (s, t) == (Some(v2), Some(v1))
            })
            .unwrap()
    }

    /// A box passes tests 32, 33 and 38 on every face.
    #[test]
    fn box_faces_pass() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 2.0, 3.0, 4.0).unwrap();
        all_pass(&k, &mut b);
    }

    /// A box face whose third corner is moved onto its first and whose second edge is
    /// given the first edge's curve has one coincident vertex pair (test 32) and one
    /// coincident edge pair (test 33).
    #[test]
    fn coincident_vertices_and_edges_fail() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 2.0, 3.0, 4.0).unwrap();
        let f = b.faces().ids().next().unwrap();
        let vs = p4::vertices(&b, f, None, false, None).unwrap();
        let (v0, v1, v2) = (vs[0], vs[1], vs[2]);
        let e01 = edge_between(&b, f, v0, v1);
        let e12 = edge_between(&b, f, v1, v2);

        // test 32 only: the corner moved, the curves untouched
        let p0 = b.vertex(v0).unwrap().point;
        b.vertex_mut(v2).unwrap().point = p0;
        assert!(!assert_test_face32(&b, f).unwrap());
        let pairs = has_coincident_vertices(&b, f, false).unwrap();
        assert_eq!(
            pairs,
            CoincidentVertices {
                found: true,
                to_survive: vec![v0],
                to_delete: vec![v2],
            }
        );
        assert!(assert_test_face33(&k, &b, f).unwrap());

        // test 33: the edge from v1 to v2 (now at v0) on the curve from v0 to v1
        let (curve, interval) = {
            let e = b.edge(e01).unwrap();
            (e.curve.clone(), e.interval)
        };
        let e = b.edge_mut(e12).unwrap();
        e.curve = curve;
        e.interval = interval;
        assert!(!assert_test_face33(&k, &b, f).unwrap());
        let pairs = has_coincident_edges(&k, &b, f, false).unwrap();
        assert!(pairs.found);
        assert_eq!(pairs.to_survive.len(), 1);
        let pair = [pairs.to_survive[0], pairs.to_delete[0]];
        assert!(pair == [e01, e12] || pair == [e12, e01], "{pair:?}");
    }

    /// The top face of a box with a through hole has two disjoint loops (test 38
    /// passes); moving the hole across the face boundary makes them cross (fails).
    #[test]
    fn loops_crossing_in_uv_fail() {
        let mut k = Kernel::default();
        let a = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
        let c = create_cylinder(&mut k, Point3::new(5.0, 5.0, -1.0), 2.0, 12.0).unwrap();
        let mut b = boolean_difference(&mut k, a, c).unwrap();
        all_pass(&k, &mut b);

        let faces = crate::topology::brep::p1::faces(&b, None).unwrap();
        let mut two_loop_faces = 0;
        for f in faces {
            let loops = p2::loops(&b, f, false, None).unwrap();
            if loops.len() != 2 {
                continue;
            }
            two_loop_faces += 1;
            let mut b = b.clone_standing_for_self().unwrap();
            // move the inner loop's edge (and its vertex) 4 along x, dropping its UV
            // trims so they are rebuilt from the moved curve
            let inner = loopuse::loop_edges(&b, loops[1]).unwrap();
            let shift = Axis2Placement::new(
                Point3::new(4.0, 0.0, 0.0),
                Vec3::new(0.0, 0.0, 1.0),
                Vec3::new(1.0, 0.0, 0.0),
            );
            for e in inner.into_iter().flatten() {
                let mut curve = b.edge(e).unwrap().curve.clone().unwrap();
                curve.transform(&k, &shift, None).unwrap();
                b.edge_mut(e).unwrap().curve = Some(curve);
                for v in b.edge(e).unwrap().vertices {
                    let p = b.vertex(v).unwrap().point;
                    b.vertex_mut(v).unwrap().point = Point3::new(p.x + 4.0, p.y, p.z);
                }
                for eu in b.edge(e).unwrap().edgeuses.clone() {
                    b.edgeuse_mut(eu).unwrap().uv_trim_curve = None;
                }
            }
            assert!(!assert_test_face38(&k, &mut b, f).unwrap(), "{f:?}");
        }
        assert_eq!(two_loop_faces, 2);
    }

    #[test]
    fn assert_test_face38_indexed_prunes_multi_hole_and_catches_high_index_overlap() {
        use crate::primitive::api_curves::create_line_segment;
        use crate::primitive::api_trim_ops::create_planar_faces;

        let mut k = Kernel::default();
        let mut curves = Vec::new();
        let add_rect = |curves: &mut Vec<Curve>, x0: f64, y0: f64, x1: f64, y1: f64| {
            let pts = [
                Point3::new(x0, y0, 0.0),
                Point3::new(x1, y0, 0.0),
                Point3::new(x1, y1, 0.0),
                Point3::new(x0, y1, 0.0),
                Point3::new(x0, y0, 0.0),
            ];
            for w in pts.windows(2) {
                curves.push(Curve::from(create_line_segment(w[0], w[1]).unwrap()));
            }
        };
        add_rect(&mut curves, 0.0, 0.0, 100.0, 100.0);
        for ix in 0..4 {
            for iy in 0..4 {
                let cx = 12.5 + 25.0 * f64::from(ix);
                let cy = 12.5 + 25.0 * f64::from(iy);
                add_rect(&mut curves, cx - 5.0, cy - 5.0, cx + 5.0, cy + 5.0);
            }
        }
        let mut base = create_planar_faces(&mut k, &curves).unwrap();
        crate::topology::brep::p2::create_missing_uv_trim_curves(&k, &mut base).unwrap();
        let f = base.face_list()[0];
        let loops = p2::loops(&base, f, false, None).unwrap();
        assert_eq!(loops.len(), 17);

        // 1. Disjoint 16 holes: passes, and inner-loop SpatialIndex visits far fewer than
        //    all 17 * 16 / 2 = 136 loop pairs (only the 16 outer-vs-inner pairs).
        let mut b_ok = base.clone_standing_for_self().unwrap();
        let (ok, counts) = assert_test_face38_counted(&k, &mut b_ok, f).unwrap();
        assert!(ok);
        assert_eq!(counts.loop_pairs, 16, "expected only outer-vs-inner pairs");

        // 2. Shift hole #15 across adjacent hole #14 -> caught by inner-loop SpatialIndex.
        let mut b_overlap = base.clone_standing_for_self().unwrap();
        let center_of = |b: &Brep, l: LoopId| {
            let mut sx = 0.0;
            let mut sy = 0.0;
            let mut n = 0usize;
            for v in loopuse::loop_vertices(b, l).unwrap().into_iter().flatten() {
                let p = b.vertex(v).unwrap().point;
                sx += p.x;
                sy += p.y;
                n += 1;
            }
            (sx / n as f64, sy / n as f64)
        };
        let (cx14, cy14) = center_of(&b_overlap, loops[14]);
        let (cx15, cy15) = center_of(&b_overlap, loops[15]);
        let dx = cx14 - cx15 + 3.0;
        let dy = cy14 - cy15;
        let shift = Axis2Placement::new(
            Point3::new(dx, dy, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        let mut moved_verts = std::collections::BTreeSet::new();
        for e in loopuse::loop_edges(&b_overlap, loops[15])
            .unwrap()
            .into_iter()
            .flatten()
        {
            let mut curve = b_overlap.edge(e).unwrap().curve.clone().unwrap();
            curve.transform(&k, &shift, None).unwrap();
            b_overlap.edge_mut(e).unwrap().curve = Some(curve);
            for v in b_overlap.edge(e).unwrap().vertices {
                if moved_verts.insert(v) {
                    let p = b_overlap.vertex(v).unwrap().point;
                    b_overlap.vertex_mut(v).unwrap().point = Point3::new(p.x + dx, p.y + dy, p.z);
                }
            }
            for eu in b_overlap.edge(e).unwrap().edgeuses.clone() {
                b_overlap.edgeuse_mut(eu).unwrap().uv_trim_curve = None;
            }
        }
        assert!(!assert_test_face38(&k, &mut b_overlap, f).unwrap());

        // 3. Even if hole #14 has a non-finite trim control point (bbox -> None / unbounded in
        //    SpatialIndex), the inner-loop index still visits (14, 15) and catches the overlap.
        let mut b_unbounded = b_overlap.clone_standing_for_self().unwrap();
        let eu14 = loopuse::loop_edgeuses(&b_unbounded, loops[14]).unwrap()[0];
        if let Some(trim) = b_unbounded
            .edgeuse_mut(eu14)
            .unwrap()
            .uv_trim_curve
            .as_mut()
        {
            if let CurveKind::BSpline(bs) = trim.kind_mut() {
                if let Some(nurb) = bs.nurb.as_mut() {
                    if let Some(cp) = nurb.cpts_mut().first_mut() {
                        cp.x = f64::NAN;
                    }
                }
            }
        }
        assert!(!assert_test_face38(&k, &mut b_unbounded, f).unwrap());
    }

    /// Two disjoint face loops 5e-6 apart fail test 38 at the default 1e-5 zone tolerance
    /// and pass when the face's own zone tolerance is tightened to 1e-6 (cloning the face
    /// surface before reading `zone_tol_3d` drops `owner_zone_tol_3d` and fell back to 1e-5).
    #[test]
    fn face38_honors_tightened_face_zone_tolerance() {
        let mut k = Kernel::default();
        let a = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
        let c = create_cylinder(&mut k, Point3::new(5.0, 5.0, -1.0), 2.0, 12.0).unwrap();
        let b = boolean_difference(&mut k, a, c).unwrap();
        let two_loop: Vec<FaceId> = crate::topology::brep::p1::faces(&b, None)
            .unwrap()
            .into_iter()
            .filter(|&f| p2::loops(&b, f, false, None).unwrap().len() == 2)
            .collect();
        assert_eq!(two_loop.len(), 2);
        // Move the inner circle (radius 2 centred at x = 5) to x = 2.000005, leaving a
        // 5e-6 gap to the outer boundary x = 0.
        let dx = -2.999995;
        let shift = Axis2Placement::new(Point3::new(dx, 0.0, 0.0), Vec3::X, Vec3::Y);
        for f in two_loop {
            let mut b = b.clone_standing_for_self().unwrap();
            let loops = p2::loops(&b, f, false, None).unwrap();
            let inner = loopuse::loop_edges(&b, loops[1]).unwrap();
            for e in inner.into_iter().flatten() {
                let mut curve = b.edge(e).unwrap().curve.clone().unwrap();
                curve.transform(&k, &shift, None).unwrap();
                b.edge_mut(e).unwrap().curve = Some(curve);
                for v in b.edge(e).unwrap().vertices {
                    let p = b.vertex(v).unwrap().point;
                    b.vertex_mut(v).unwrap().point = Point3::new(p.x + dx, p.y, p.z);
                }
                for eu in b.edge(e).unwrap().edgeuses.clone() {
                    b.edgeuse_mut(eu).unwrap().uv_trim_curve = None;
                }
            }
            assert!(!assert_test_face38(&k, &mut b, f).unwrap(), "{f:?} at 1e-5");
            crate::topology::face::p3::set_tolerance(&mut b, f, 1e-6, false, false).unwrap();
            assert!(assert_test_face38(&k, &mut b, f).unwrap(), "{f:?} at 1e-6");
        }
    }
}
