//! The loop gaps an extended offset leaves and their closing edges (fork
//! tangency-labs/smlib 5d428ae, 7ff0a94, 34318f4, ccbf77a; the only path since #2981).
//!
//! Upstream: the SolidCraft fork's `source/SMLib/src/SmOffsetExecutive.cpp` (not in the
//! pinned SMLib).
//!
//! | Rust                                               | Upstream (fork)                                    |
//! |----------------------------------------------------|----------------------------------------------------|
//! | [`OffsetExecutive::close_loop_gaps`]               | `SmOffsetExecutive::CloseLoopGaps`                 |
//! | `close_loop_gap` (private)                         | `SmOffsetExecutive::CloseLoopGap`                  |
//! | [`OffsetExecutive::split_edges_at_step_corners`]   | `SmOffsetExecutive::SplitEdgesAtStepCorners`       |
//!
//! Deviations: the offset B-rep is taken out of the executive for the edits and put back
//! on every return. `MakeVertexSplitEdge`'s `SM_ERR` (a split refused near an end) is a
//! successful Rust return with `split == false`; it fails here as the fork's `SER` does.
//! `GetCreateExtendedSurface` keys the face's surface by the result identity of its face,
//! as the executive's edge offsets do. The fork's `m_sClosedEdgeFaces` /
//! `m_sClosedEdgeAcross` (ccbf77a), filled by `CloseLoopGap` and read once at the end of
//! the same `CloseLoopGaps`, are one local list of pairs. Bounds: each face's gap search stops with `SM_ERR`
//! after 64 passes (the fork's guard); the other loops run over finite lists.
//!
//! Not in the fork: `split_corner_vertices` (private, WR-657; the only path since
//! #2981), run by `close_loop_gaps` before it closes any gap; the splits of
//! `split_edges_at_step_corners` at the ends of the segments `close_loop_gaps` adds.

use std::collections::{BTreeMap, BTreeSet};

use super::p1::{forget_seconds, OffsetExecutive, OffsetOperation};
use super::p2::OffsetNotifications;
use crate::curve::curve::p1::GlobalPointSolveOptions;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::intersect::IntersectFailure;
use crate::error::offset::OffsetFailure;
use crate::error::{EntityRef, Failure, Result, Site, SolidError, TargetEdge, TargetFace};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::tol::contact_reach;
use crate::kernel::Kernel;
use crate::math::{det, max2, Point2, Point3, Vec2, Vec3, EFF_ZERO, EFF_ZERO_SQRT};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side;
use crate::nurbs::math::gamma;
use crate::query::edge::closest_point;
use crate::query::edge_turn;
use crate::surface::plane::Plane;
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::p4::{global_point_solve_starts, NoObject};
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;
use crate::topology::brep::p1 as bp1;
use crate::topology::brep::p3::{delete_face_with_body_identity, squeeze_edge, DeleteFaceOptions};
use crate::topology::brep::p9::make_vertex_split_edge_with_state;
use crate::topology::edge::{self, NotificationStores, NotifyState, SetCurveOptions};
use crate::topology::edgeuse::{p1 as eu, p3 as eu3};
use crate::topology::face::{p2 as face2, p3 as face3, p4 as face4};
use crate::topology::{vertexuse, Brep, EdgeId, EdgeuseId, FaceId, VertexId};

const OP: &str = "offset::offset_executive::step_gaps";

/// Which gaps in an offset face's loops the gap search closes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum LoopGaps {
    /// Those past ten times the edges' tolerance, as the fork does: a narrower one stays, and
    /// the edge's and its corner's tolerances grow over it.
    #[default]
    PastTenTolerances,
    /// (not upstream, solidcraft#37182) Those past the edges' tolerance, for a shell whose faces
    /// did not merge with the narrower ones left. Where a chamfer's edge turns slightly just as
    /// the face beside it bends into a round, the two corners of the inset lie apart by
    /// `wall tan(turn) tan(22.5 deg)` for a chamfer of 45 degrees, and the inset of the flat face
    /// has the short edge between them. A corner grown over both of them on the round's inset
    /// reaches that edge's other end, and the two faces do not merge.
    PastTolerance,
}

impl LoopGaps {
    /// The widest gap left open beside edges of tolerance `edge_tolerance`.
    fn left_open(self, edge_tolerance: f64) -> f64 {
        match self {
            Self::PastTenTolerances => 10.0 * edge_tolerance,
            Self::PastTolerance => edge_tolerance,
        }
    }
}

/// The gap search's passes per face (the fork's `lGuard`).
const MAX_GAP_PASSES: usize = 64;

/// Whether pass number `passes` (from 1) of a face's gap search is past the limit: the limit
/// bounds the passes that close something, so one more pass is allowed, to find nothing left.
fn gap_passes_exceeded(passes: usize) -> bool {
    passes > MAX_GAP_PASSES + 1
}

/// The fraction of a gap's tolerance below which the bound on its straight bridge's distance
/// from the face stops tightening (the scale `curve_surface_gap_bound_within` asks for: a
/// hundredth of the tolerance the bound is held to).
const CHORD_BOUND_FLOOR: f64 = 1.0e-2;

/// The fraction of a gap's tolerance that is its edges' own: the gap search takes ten times
/// the larger of the two edges' tolerances and the approximation tolerance
/// ([`OffsetExecutive::close_gaps_of_faces`]). Under [`LoopGaps::PastTolerance`] the two are
/// equal, and what is made to this fraction is ten times closer than the edges.
const EDGE_OF_GAP_TOL: f64 = 0.1;

fn null(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

/// The gap search's failure `failure` (a refusal, or a defect: a reviewed one or one of the
/// search's named defects; status `SM_ERR`), where the search stood (`site`).
#[track_caller]
fn gap_failure(failure: OffsetFailure, site: Site) -> SolidError {
    Failure::new(OP, failure).or_at(site).into_error()
}

/// The larger tolerance of edge `e`'s end vertices (0 for one it lacks).
fn end_vertex_tolerance(b: &Brep, e: EdgeId) -> Result<f64> {
    let mut largest = 0.0_f64;
    for v in [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?]
        .into_iter()
        .flatten()
    {
        largest = largest.max(b.vertex(v)?.tolerance);
    }
    Ok(largest)
}

/// The mate of an edge use.
fn required_mate(b: &Brep, u: EdgeuseId) -> Result<EdgeuseId> {
    eu::mate(b, u)?.ok_or_else(|| null("edge use without mate"))
}

/// The vertex of an edge use's vertex use (`GetVertexuse()->GetVertex()`).
fn edgeuse_vertex(b: &Brep, u: EdgeuseId) -> Result<VertexId> {
    let vu = eu::vertexuse(b, u)?.ok_or_else(|| null("edge use without vertex use"))?;
    vertexuse::vertex(b, vu)?.ok_or_else(|| null("vertex use without vertex"))
}

/// `pEU->NormalizedEvaluate(t, FALSE, rPoint)`.
fn point_at(k: &Kernel, b: &mut Brep, u: EdgeuseId, t: f64) -> Result<Point3> {
    Ok(eu3::normalized_evaluate(k, b, u, t, false, false, true)?.point)
}

/// The parameter and value of the first solution of `pCurve->GlobalPointSolve(ivl,
/// SM_SO_MINIMIZE, point, tol, NULL, NULL, SM_SR_SINGLE, ..)`.
fn closest_on(
    k: &Kernel,
    curve: &BSplineCurve,
    ivl: &Extent1d,
    point: Point3,
    tol: f64,
) -> Result<Option<(f64, f64)>> {
    let c = Curve::from(curve.clone());
    let sols = c.global_point_solve(
        k,
        ivl,
        SolverOperation::Minimize,
        point,
        tol,
        SolutionRequested::Single,
        &GlobalPointSolveOptions::<NoObject>::default(),
    )?;
    match sols.get(0) {
        Some(s) => Ok(Some((s.start.param(0)?, s.start.solution_value))),
        None => Ok(None),
    }
}

impl OffsetExecutive {
    /// Not upstream: in a local operation, each kept edge ([`Self::keep_unmoved_edges`])
    /// is the original edge on both of its faces. Each offset face lifts its edges from
    /// its own UV trim curves, so the two offset edges of one kept edge differ from the
    /// original's 3D curve, and from each other, by up to the original edge's tolerance
    /// (the merge, which no longer intersects their surfaces, cannot join them). Both
    /// offset edges get the original edge's 3D curve, interval and tolerance, and their
    /// edge uses its edge uses' orientations and UV trim curves (the faces keep copies of
    /// their surfaces, so the UV curves hold), and their vertices the original vertices'
    /// points: the same edge, copied, with no new approximation. No tolerance is lowered:
    /// an edge or vertex takes the original's where that is larger than what earlier steps
    /// gave it, and a moved vertex then grows to cover every edge end at it (an edge
    /// intersected again beside a kept one ends where it was found, not at the original
    /// point). This runs after the faces' surfaces are extended, just before the merge.
    ///
    /// Before it, in every local operation (kept edges or not), the offset B-rep takes the
    /// input body's tolerance (owner rule: the result's tolerance is the input's), which
    /// bounds the original edges it now holds; the executive's own is half of it.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for missing topology; [`SolidError::PortInvariant`]
    /// for a kept edge without a 3D curve, or an edge use of one that has no offset, nor
    /// its mate, on a face whose offset is there; those of the tolerance, curve and vertex
    /// edits and the edge ends' evaluations.
    pub(super) fn restore_kept_edges(
        &mut self,
        kernel: &mut Kernel,
        original: &Brep,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        if self.operation() != OffsetOperation::LocalOperation {
            return Ok(());
        }
        let mut b = self
            .take_offset_brep()
            .ok_or_else(|| null("no offset B-rep"))?;
        let r = crate::topology::brep::p2::set_tolerance(
            kernel,
            &mut b,
            original.tolerance(),
            true,
            true,
        )
        .and_then(|()| self.restore_kept_edges_in(kernel, original, &mut b, notifications));
        self.set_offset_brep(b);
        r
    }

    fn restore_kept_edges_in(
        &self,
        kernel: &mut Kernel,
        original: &Brep,
        b: &mut Brep,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        // the offset vertices moved back to the original points
        let mut moved = BTreeSet::new();
        for &e in &self.kept_edges {
            // a kept edge is restored from its 3D curve; one without (a degenerate edge)
            // would keep its two lifted offsets apart
            let curve = edge::curve(original, e)?
                .ok_or_else(|| SolidError::port_invariant(OP, "a kept edge without a 3D curve"))?
                .clone();
            let interval = edge::interval(original, e)?;
            let tolerance = edge::tolerance(original, e)?;
            for u in edge::edgeuses(original, e, None, None)? {
                let Some(offset_u) = self.offset_edgeuse(u) else {
                    // of an edge use and its mate (the two sides of one face), one is related
                    // to its offset, which restores both; neither is, only when the face's
                    // offset closed to nothing and was deleted with its edges
                    // (`remove_closed_faces`): the edge has no offset on that face
                    let mate = required_mate(original, u)?;
                    if self.offset_edgeuse(mate).is_none()
                        && !self.offset_face_deleted(original, [u, mate])?
                    {
                        return Err(SolidError::port_invariant(
                            OP,
                            "a kept edge use, nor its mate, has an offset, and its face's \
                             offset is there",
                        ));
                    }
                    continue;
                };
                let offset_e =
                    eu::edge(b, offset_u)?.ok_or_else(|| null("edge use without edge"))?;
                let offset_mate = required_mate(b, offset_u)?;
                let orientation = eu::orientation(original, u)?;
                let opposite = match orientation {
                    OrientType::Same => OrientType::Opposite,
                    OrientType::Opposite => OrientType::Same,
                    OrientType::Unknown => OrientType::Unknown,
                };
                eu::set_orientation(b, offset_u, orientation)?;
                eu::set_orientation(b, offset_mate, opposite)?;
                set_edge_curve(kernel, b, offset_e, curve.clone(), notifications)?;
                edge::set_interval(b, offset_e, &interval)?;
                edge::set_tolerance(b, offset_e, tolerance, true, false)?;
                let uv = eu::uv_trim_curve(original, u)?.0.cloned();
                if let Some(uv) = uv {
                    eu::set_uv_trim_curve(
                        b,
                        offset_u,
                        eu::UvTrimCurveArg::New(Box::new(uv)),
                        0.0,
                        true,
                        None,
                    )?;
                }
                for (ou, au) in [(u, offset_u), (required_mate(original, u)?, offset_mate)] {
                    let v = edgeuse_vertex(original, ou)?;
                    let offset_v = edgeuse_vertex(b, au)?;
                    let point = original.vertex(v)?.point;
                    let key_of = notifications.result_key_of;
                    crate::topology::vertex::set_point(
                        b,
                        offset_v,
                        point,
                        &mut *notifications.records,
                        &mut *notifications.attributes,
                        None,
                        key_of(EntityRef::Vertex(offset_v)),
                        &|vu| key_of(EntityRef::Vertexuse(vu)),
                    )?;
                    let vertex_tolerance = original.vertex(v)?.tolerance;
                    crate::topology::vertex::set_tolerance(
                        b,
                        offset_v,
                        vertex_tolerance,
                        true,
                        false,
                    )?;
                    moved.insert(offset_v);
                }
            }
        }
        // each moved vertex covers the ends of its edges (the kept ones all restored now)
        for v in moved {
            let point = b.vertex(v)?.point;
            let mut reach = 0.0_f64;
            for e in crate::topology::vertex::edges(b, v, None)? {
                for u in edge::edgeuses(b, e, None, None)? {
                    if edgeuse_vertex(b, u)? == v {
                        reach = reach.max((point_at(kernel, b, u, 0.0)? - point).length());
                    }
                }
            }
            crate::topology::vertex::set_tolerance(b, v, reach, true, false)?;
        }
        Ok(())
    }

    /// Whether the offset face of the original face of edge uses `uses` (an edge use and
    /// its mate) was deleted: neither side's face use is related to an offset face any
    /// more ([`OffsetExecutive::remove_closed_faces`] forgets them).
    fn offset_face_deleted(&self, original: &Brep, uses: [EdgeuseId; 2]) -> Result<bool> {
        for u in uses {
            let fu = eu::faceuse(original, u)?.ok_or_else(|| null("edge use without face use"))?;
            if !self.faceuse_to_faces.seconds(fu).is_empty() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// `CloseLoopGaps` (fork; run for every extended offset since #2981): where
    /// consecutive edge uses of an offset face no longer meet at their
    /// shared vertex (a local operation's step left an edge behind; a solid offset's two
    /// consecutive edges whose offsets run parallel), the edge whose end lies away from the
    /// vertex gets the straight segment to it (which must lie on the face's extended
    /// surface) and is split there, or is trimmed to it when the vertex moved into it.
    /// Each face is searched again after each gap closed.
    ///
    /// # Errors
    ///
    /// [`crate::error::offset::OffsetFailure::LoopGapEndsAmbiguous`] for a gap both or neither
    /// end of which is at the vertex,
    /// [`crate::error::offset::OffsetFailure::LoopGapPassLimit`] for a face still searched
    /// after [`MAX_GAP_PASSES`] passes that each closed something, and
    /// [`crate::error::offset::OffsetFailure::SplitAtEdgeEnd`] where the bridged edge is not
    /// split at the joint (each a defect of the search, `SM_ERR`);
    /// [`crate::error::offset::OffsetFailure::LoopGapUncertified`] where the straight
    /// segment to the gap could not be established within tolerance;
    /// [`crate::error::offset::OffsetFailure::LoopGapOpen`] where it was measured to miss the
    /// face's surface (not in a local operation, whose faces' own moves explain a gap);
    /// [`crate::error::offset::OffsetFailure::EdgeVanishes`] where the vertex moved to or past the edge's other
    /// end; those of the evaluations, solves, curve edits
    /// and the split; [`SolidError::InvalidInput`] for missing topology.
    ///
    /// In a local operation an edge closed to a point (fork ccbf77a, WR-566) is squeezed out
    /// instead, and once every gap is closed the faces that closed to nothing with such edges
    /// are deleted (see `remove_closed_faces`).
    ///
    /// Returns the ends of the segments added to the faces' loops (not in the fork): an edge
    /// of another face can run past one, and
    /// [`OffsetExecutive::split_edges_at_step_corners`] splits it there.
    pub(super) fn close_loop_gaps(
        &mut self,
        kernel: &mut Kernel,
        original: &Brep,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<Vec<Point3>> {
        let mut b = self
            .take_offset_brep()
            .ok_or_else(|| null("no offset B-rep"))?;
        let r = self.close_loop_gaps_in(kernel, original, &mut b, notifications);
        self.set_offset_brep(b);
        let segments = r?;
        self.cap_vertex_gaps(kernel, original, &segments, notifications)?;
        Ok(segments
            .iter()
            .filter(|s| !s.trimmed)
            .flat_map(|s| [s.from, s.to])
            .collect())
    }

    fn close_loop_gaps_in(
        &mut self,
        kernel: &mut Kernel,
        original: &Brep,
        b: &mut Brep,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<Vec<GapSegment>> {
        let approx_tol = self.approximation_tol_3d();
        let mut segments: Vec<GapSegment> = Vec::new();
        // (WR-657) the corners whose offset planes no longer meet in one point
        self.split_corner_vertices(kernel, original, b, approx_tol, notifications)?;
        // (fork ccbf77a) each edge that closed to a point: its offset face, and the original
        // edge and the original face across it
        let mut closed_edges: Vec<(FaceId, Option<(EdgeId, FaceId)>)> = Vec::new();
        // (#26099) the edges that closed to a point, on the faces that keep their surfaces
        let points = self.squeeze_edges_closed_at_points(kernel, original, b, notifications)?;
        let mut closing = self.close_gaps_of_faces(
            kernel,
            original,
            b,
            approx_tol,
            notifications,
            &mut closed_edges,
            &mut segments,
        );
        if closing.is_ok() {
            closing = self.squeeze_point_edges(
                kernel,
                original,
                b,
                &points,
                notifications,
                &mut closed_edges,
            );
        }
        if let Err(failure) = closing {
            // A cancelled pass is a cancellation, never a refusal.
            if failure.is_cancelled() {
                return Err(failure);
            }
            // (WR-566) a later gap failed after edges had closed to points: an edge closed
            // where no face (yet) closed to nothing is refused by name, ahead of the later
            // gap's failure. Mid-pass this can name a face (1043) that the remaining passes
            // would only have refused as their own failure (1001); either way it is refused.
            if !closed_edges.is_empty() {
                self.closed_faces(kernel, original, b, &closed_edges)?;
            }
            return Err(failure);
        }
        if !closed_edges.is_empty() {
            self.remove_closed_faces(kernel, original, b, &closed_edges, notifications)?;
        }
        let faces = bp1::faces(b, None)?;
        segments.retain(|s| faces.contains(&s.face));
        // a gap at a vertex of an open face is a step between that face's rim and the
        // offset faces, which the step walls close: no vertex polygon
        let mut kept: Vec<GapSegment> = Vec::new();
        for s in segments {
            let on_open = match s.vertex {
                Some(v) => on_a_face_of(original, v, self.shell_faces())?,
                None => false,
            };
            if !on_open {
                kept.push(s);
            }
        }
        Ok(kept)
    }

    /// Not upstream (#26099): the offset edges of the original edges whose offset closes to
    /// a point (`closed_edgeuses`, noted by `trim_extended_edge`, never mated), on the faces
    /// that keep their surfaces. Such an edge still has its old curve, which the edges
    /// beside it on its face meet, so the gap search finds nothing to close there: it is
    /// made a straight edge from the point, a hundredth of the gap tolerance long, with its
    /// vertices on it. The edges beside it then end away from its vertices and the gap
    /// search trims them back to the point; an edge whose other end is there closes with
    /// it (a notch's ceiling, every corner of which comes to the point, closes to
    /// nothing). On a moved face the edge's neighbours already end at the point, and the
    /// gap search squeezes the old curve out there, as before. Returns the edges made, which
    /// [`Self::squeeze_point_edges`] squeezes out once the gaps are closed.
    ///
    /// # Errors
    ///
    /// Those of the topology queries, the line's construction and the curve's setting.
    fn squeeze_edges_closed_at_points(
        &mut self,
        kernel: &mut Kernel,
        original: &Brep,
        b: &mut Brep,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<Vec<EdgeId>> {
        let mut made = Vec::new();
        if self.operation() != OffsetOperation::LocalOperation {
            return Ok(made);
        }
        let closed: Vec<(EdgeuseId, Point3)> =
            self.closed_edgeuses.iter().map(|(&u, &p)| (u, p)).collect();
        for (orig_u, point) in closed {
            if self.mated_edgeuses.contains(&orig_u) {
                continue;
            }
            let orig_e =
                eu::edge(original, orig_u)?.ok_or_else(|| null("edge use without edge"))?;
            for orig in edge::edgeuses(original, orig_e, None, None)? {
                let keeps =
                    eu::face(original, orig)?.is_some_and(|f| !self.moved_faces.contains(&f));
                if !keeps {
                    continue;
                }
                for off in self.edgeuse_to_edgeuses.seconds(orig) {
                    let e = eu::edge(b, off)?.ok_or_else(|| null("edge use without edge"))?;
                    let (Some(s), Some(t)) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?)
                    else {
                        continue;
                    };
                    if s == t || made.contains(&e) {
                        continue;
                    }
                    let (ps, pt) = (b.vertex(s)?.point, b.vertex(t)?.point);
                    let chord = pt - ps;
                    if chord.length() <= EFF_ZERO {
                        continue;
                    }
                    let tol = 10.0 * max2(b.edge(e)?.tolerance, self.approximation_tol_3d());
                    let end = point + chord * (1.0e-2 * tol / chord.length());
                    let line = BSplineCurve::create_line_segment(3, point, end)?;
                    let ivl = line.natural_interval();
                    set_edge_curve(kernel, b, e, line, notifications)?;
                    edge::set_interval(b, e, &ivl)?;
                    b.vertex_mut(s)?.point = point;
                    b.vertex_mut(t)?.point = end;
                    made.push(e);
                }
            }
        }
        Ok(made)
    }

    /// Not upstream (#26099): each edge [`Self::squeeze_edges_closed_at_points`] made that is
    /// still an open edge of a face once the gaps are closed is squeezed into its start,
    /// noted as closed with its face and the original face across it, as the gap search
    /// notes the edges it squeezes; so is every other edge lying wholly at a point where an
    /// edge closed, its two vertices and its curve's two ends within the gap tolerance of
    /// it (an edge between two faces that keep their surfaces, mated across a sliver of its
    /// curve between the two trim points there, which the gap search leaves as it meets its
    /// neighbours). One left on a face that did not close to nothing is refused by
    /// [`Self::closed_faces`] unless the face across closed.
    ///
    /// # Errors
    ///
    /// Those of the topology queries and `SqueezeEdge`.
    fn squeeze_point_edges(
        &mut self,
        kernel: &mut Kernel,
        original: &Brep,
        b: &mut Brep,
        made: &[EdgeId],
        notifications: &mut OffsetNotifications<'_>,
        closed_edges: &mut Vec<(FaceId, Option<(EdgeId, FaceId)>)>,
    ) -> Result<()> {
        let points: Vec<Point3> = self
            .closed_edgeuses
            .iter()
            .filter(|(u, _)| !self.mated_edgeuses.contains(u))
            .map(|(_, &p)| p)
            .collect();
        if points.is_empty() {
            return Ok(());
        }
        // a squeeze can leave another edge of its face lying at the point: passes until none
        // is left (each squeezes an edge out, so at most as many as the body has edges)
        let passes = bp1::edges(b, None)?.len();
        for _ in 0..passes {
            let mut squeezed = false;
            for f in bp1::faces(b, None)? {
                for e in face4::edges(b, f, None, false, None)? {
                    let (Some(s), Some(t)) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?)
                    else {
                        continue;
                    };
                    if s == t {
                        continue;
                    }
                    if !made.contains(&e) {
                        let tol = 10.0 * max2(b.edge(e)?.tolerance, self.approximation_tol_3d());
                        let Some(curve) = edge::curve(b, e)? else {
                            continue;
                        };
                        let ivl = edge::interval(b, e)?;
                        let ends = [
                            b.vertex(s)?.point,
                            b.vertex(t)?.point,
                            curve.evaluate_point(kernel, ivl.min())?,
                            curve.evaluate_point(kernel, ivl.max())?,
                        ];
                        let at_a_point = points
                            .iter()
                            .any(|p| ends.iter().all(|x| x.distance(*p) <= tol));
                        let first = ends[0];
                        let tiny = ends.iter().all(|x| x.distance(first) <= tol);
                        let beside_closed = closed_edges.iter().any(|&(g, _)| g == f)
                            || self.across_a_closed_face(original, b, e, closed_edges)?;
                        if !(at_a_point || (tiny && beside_closed)) {
                            continue;
                        }
                    }
                    let Some(u) = edge::edgeuses(b, e, None, None)?
                        .into_iter()
                        .find(|&u| eu::face(b, u).ok().flatten() == Some(f))
                    else {
                        continue;
                    };
                    let point = b.vertex(edgeuse_vertex(b, u)?)?.point;
                    let tol = 10.0 * max2(b.edge(e)?.tolerance, self.approximation_tol_3d());
                    squeezed |= self.squeeze_closed_edge(
                        kernel,
                        original,
                        b,
                        f,
                        u,
                        e,
                        true,
                        point,
                        None,
                        tol,
                        notifications,
                        closed_edges,
                    )?;
                }
            }
            if !squeezed {
                break;
            }
        }
        Ok(())
    }

    /// Not upstream (#26099): whether offset edge `e` is the offset of an original edge whose
    /// faces include the original face of an offset face with an edge noted closed in
    /// `closed_edges` (the edge's twin on that face may have been squeezed there).
    ///
    /// # Errors
    ///
    /// Those of the topology queries.
    fn across_a_closed_face(
        &self,
        original: &Brep,
        b: &Brep,
        e: EdgeId,
        closed_edges: &[(FaceId, Option<(EdgeId, FaceId)>)],
    ) -> Result<bool> {
        let closed: Vec<FaceId> = closed_edges
            .iter()
            .filter_map(|&(g, _)| self.original_face(original, g))
            .collect();
        for u in edge::edgeuses(b, e, None, None)? {
            for orig_u in self.edgeuse_to_edgeuses.firsts(u) {
                let Some(orig_e) = eu::edge(original, orig_u)? else {
                    continue;
                };
                for of in edge::faces(original, orig_e, None)? {
                    if closed.contains(&of) {
                        return Ok(true);
                    }
                }
            }
        }
        Ok(false)
    }

    /// The passes of [`OffsetExecutive::close_loop_gaps`] over the faces of `b`: each gap
    /// of each face's loops is closed (`close_loop_gap`), the edges closed to points noted
    /// in `closed_edges` and the straight segments added to the faces' loops in `segments`.
    ///
    /// # Errors
    ///
    /// Those of [`OffsetExecutive::close_loop_gaps`] before its faces are removed.
    #[allow(clippy::too_many_arguments)]
    fn close_gaps_of_faces(
        &mut self,
        kernel: &mut Kernel,
        original: &Brep,
        b: &mut Brep,
        approx_tol: f64,
        notifications: &mut OffsetNotifications<'_>,
        closed_edges: &mut Vec<(FaceId, Option<(EdgeId, FaceId)>)>,
        segments: &mut Vec<GapSegment>,
    ) -> Result<()> {
        for f in bp1::faces(b, None)? {
            // (not upstream, #27064) a kept face of a local operation has the input's loops,
            // its edges and vertices unmoved and none shared with a moved face: no gap.
            if self.is_kept_offset_face(f) {
                continue;
            }
            // Each gap closed changes the loop: look again until none is left (each gap
            // is closed once).
            let mut passes = 0;
            let mut closed = true;
            while closed {
                closed = false;
                passes += 1;
                if gap_passes_exceeded(passes) {
                    // one gap closed per pass: a face with this many gaps or more, or a gap
                    // not really closed found again; either is the search's limit, a defect
                    return Err(gap_failure(
                        OffsetFailure::LoopGapPassLimit {
                            face: self.original_face(original, f),
                            limit: MAX_GAP_PASSES,
                        },
                        self.gap_site(original, b, f, None, None),
                    ));
                }
                let fu =
                    face2::upward_faceuse(b, f)?.ok_or_else(|| null("face without face use"))?;
                let loopuses = b.faceuse(fu)?.loopuses.clone();
                'loops: for lu in loopuses {
                    let eus = eu::loopuse_edgeuses(b, lu)?;
                    for (kk, &this) in eus.iter().enumerate() {
                        // (solidcraft#25963) an edge the local operation shrank to within
                        // its vertices' tolerance closed to a point, as at a gap below
                        if self.operation() == OffsetOperation::LocalOperation
                            && self.squeeze_shrunk_edge(
                                kernel,
                                original,
                                b,
                                f,
                                this,
                                notifications,
                                closed_edges,
                            )?
                        {
                            closed = true;
                            break 'loops;
                        }
                        // the next use round the loop (the first after the last)
                        let next = *eus
                            .get(kk + 1)
                            .or_else(|| eus.first())
                            .ok_or_else(|| null("loop without edge uses"))?;
                        if this == next {
                            continue;
                        }
                        let v = edgeuse_vertex(b, next)?;
                        let mate =
                            eu::mate(b, this)?.ok_or_else(|| null("edge use without mate"))?;
                        if edgeuse_vertex(b, mate)? != v {
                            continue;
                        }
                        let tol_this = b
                            .edge(eu::edge(b, this)?.ok_or_else(|| null("edge use without edge"))?)?
                            .tolerance;
                        let tol_next = b
                            .edge(eu::edge(b, next)?.ok_or_else(|| null("edge use without edge"))?)?
                            .tolerance;
                        let tol = self
                            .loop_gaps
                            .left_open(max2(max2(tol_this, tol_next), approx_tol));
                        let end = point_at(kernel, b, this, 1.0)?;
                        let start = point_at(kernel, b, next, 0.0)?;
                        if end.distance(start) <= tol {
                            continue;
                        }
                        let sv = b.vertex(v)?.point;
                        // the original vertex the gap is the offset of: where the
                        // original edge use of `next` starts (the end of its mate's)
                        let vertex = match self.edgeuse_to_edgeuses.firsts(next).as_slice() {
                            [orig] => Some(edgeuse_vertex(original, *orig)?),
                            _ => match self
                                .edgeuse_to_edgeuses
                                .firsts(required_mate(b, next)?)
                                .as_slice()
                            {
                                [orig] => {
                                    Some(edgeuse_vertex(original, required_mate(original, *orig)?)?)
                                }
                                _ => None,
                            },
                        };
                        // (#21446 review) a face whose outline touches itself at the vertex
                        // is left to the steps before #21215 there
                        let pinched = match vertex {
                            Some(v0) => pinches_an_outline(original, v0)?,
                            None => false,
                        };
                        let segment = if end.distance(sv) <= tol && start.distance(sv) > tol {
                            self.close_loop_gap(
                                kernel,
                                original,
                                b,
                                f,
                                Gap {
                                    u: next,
                                    at_start: true,
                                    other: this,
                                    v,
                                    vertex_point: sv,
                                    tol,
                                    original_vertex: vertex,
                                    pinched,
                                },
                                notifications,
                                closed_edges,
                            )?
                        } else if start.distance(sv) <= tol && end.distance(sv) > tol {
                            self.close_loop_gap(
                                kernel,
                                original,
                                b,
                                f,
                                Gap {
                                    u: this,
                                    at_start: false,
                                    other: next,
                                    v,
                                    vertex_point: sv,
                                    tol,
                                    original_vertex: vertex,
                                    pinched,
                                },
                                notifications,
                                closed_edges,
                            )?
                        } else {
                            // both ends at the vertex, or neither: valid geometry near the
                            // tolerance (a gap between tol and 2 tol about the vertex) that the
                            // search does not handle, a defect
                            return Err(gap_failure(
                                OffsetFailure::LoopGapEndsAmbiguous {
                                    face: self.original_face(original, f),
                                    end_distance: end.distance(sv),
                                    start_distance: start.distance(sv),
                                    tolerance: tol,
                                },
                                self.gap_site(original, b, f, Some(next), Some(sv)),
                            ));
                        };
                        // (#38064) a thickened sheet's gap closed by a trim instead: the stretch
                        // cut off, which the face across can still run along
                        let trimmed = segment.is_none();
                        let stretch = segment.or_else(|| {
                            (self.create_offset_solid() && !pinched && vertex.is_some())
                                .then_some((end, start, None))
                        });
                        if let Some((from, to, bridge)) = stretch {
                            // (#21215) the segment as the face's offset face use runs: its
                            // loop here is the upward one, which runs the other way where
                            // the input's face use is not on its surface's normal side
                            let segment = if !pinched && self.loops_against_input(original, f)? {
                                GapSegment {
                                    face: f,
                                    from: to,
                                    to: from,
                                    bridge: reversed(bridge)?,
                                    tol,
                                    vertex,
                                    pinched,
                                    trimmed,
                                }
                            } else {
                                GapSegment {
                                    face: f,
                                    from,
                                    to,
                                    bridge,
                                    tol,
                                    vertex,
                                    pinched,
                                    trimmed,
                                }
                            };
                            segments.push(segment);
                        }
                        closed = true;
                        break 'loops;
                    }
                }
            }
        }
        Ok(())
    }

    /// The check of [`OffsetExecutive::remove_closed_faces`]: the offset faces that closed
    /// to nothing with `closed_edges` (`IsDegenerate`), in the order they closed, and the
    /// same as a set; every closed edge must be one of theirs or lie across from one.
    ///
    /// # Errors
    ///
    /// [`crate::error::offset::OffsetFailure::EdgeVanishes`] for a closed edge of a face
    /// that did not close to nothing and across from none that did; those of
    /// `IsDegenerate` and the face queries.
    fn closed_faces(
        &self,
        kernel: &Kernel,
        original: &Brep,
        b: &mut Brep,
        closed_edges: &[(FaceId, Option<(EdgeId, FaceId)>)],
    ) -> Result<(Vec<FaceId>, BTreeSet<FaceId>)> {
        if self.recharted_shell_triangles {
            self.check_closed_rim_edges(kernel, original, b, closed_edges)?;
            return Ok((Vec::new(), BTreeSet::new()));
        }
        // offset faces closed to nothing, in the order they closed, and the original faces
        // they were offset from
        let mut gone_list: Vec<FaceId> = Vec::new();
        let mut gone: BTreeSet<FaceId> = BTreeSet::new();
        let mut gone_orig: BTreeSet<FaceId> = BTreeSet::new();
        for &(face, _) in closed_edges {
            if gone.contains(&face) || !closes_to_nothing(kernel, b, face)? {
                continue;
            }
            gone.insert(face);
            gone_list.push(face);
            for fu in self.faceuse_to_faces.firsts(face) {
                if let Some(orig) = eu::faceuse_face(original, fu)? {
                    gone_orig.insert(orig);
                }
            }
        }
        for &(face, across) in closed_edges {
            let explained = gone.contains(&face)
                || across.is_some_and(|(_, a)| gone_orig.contains(&a))
                || self.closed_on_both_sides(original, b, closed_edges, face, across)?;
            if !explained {
                return Err(self.edge_vanishes(original, face, None));
            }
        }
        Ok((gone_list, gone))
    }

    /// An inward shell can close edges on its rim in distinct pairs. Check every
    /// source edge once for disjointness and every affected face once for surviving loops.
    fn check_closed_rim_edges(
        &self,
        kernel: &Kernel,
        original: &Brep,
        b: &mut Brep,
        closed_edges: &[(FaceId, Option<(EdgeId, FaceId)>)],
    ) -> Result<()> {
        let mut sides = BTreeMap::new();
        let mut paired = BTreeSet::new();
        let mut source_vertices = BTreeSet::new();
        let mut checked_faces = BTreeSet::new();
        for &(face, across) in closed_edges {
            kernel.check_cancelled(OP)?;
            let refusal = || self.edge_vanishes(original, face, None);
            let Some((edge, across)) = across else {
                return Err(refusal());
            };
            let source_uses = self.faceuse_to_faces.firsts(face);
            let [source_use] = source_uses.as_slice() else {
                return Err(refusal());
            };
            let Some(source) = eu::faceuse_face(original, *source_use)? else {
                return Err(refusal());
            };
            if let Some(&(first, first_source, first_across)) = sides.get(&edge) {
                if face == first
                    || source != first_across
                    || across != first_source
                    || !paired.insert(edge)
                {
                    return Err(refusal());
                }
            } else {
                let (Some(a), Some(z)) = edge::start_end_vertices(original, edge)? else {
                    return Err(refusal());
                };
                if !source_vertices.insert(a) || !source_vertices.insert(z) {
                    return Err(refusal());
                }
                sides.insert(edge, (face, source, across));
            }
            if checked_faces.insert(face) {
                let loops = face2::loops(b, face, false, None)?;
                if loops.is_empty() || face3::is_degenerate(kernel, b, face, false, None)? {
                    return Err(refusal());
                }
                for loop_id in loops {
                    kernel.check_cancelled(OP)?;
                    let edges = crate::topology::loopuse::loop_edges(b, loop_id)?;
                    if edges.iter().flatten().count() < 3 {
                        return Err(refusal());
                    }
                }
            }
        }
        for (edge, (face, _, _)) in sides {
            kernel.check_cancelled(OP)?;
            if !paired.contains(&edge) {
                return Err(self.edge_vanishes(original, face, Some(edge)));
            }
        }
        Ok(())
    }

    /// (#1126) A closed edge must close on both sides across the same original edge, once
    /// on each ([`closed_back_across`]), and both faces retain at least three edges.
    ///
    /// # Errors
    ///
    /// Those of the face and loop queries.
    fn closed_on_both_sides(
        &self,
        original: &Brep,
        b: &Brep,
        closed_edges: &[(FaceId, Option<(EdgeId, FaceId)>)],
        face: FaceId,
        across: Option<(EdgeId, FaceId)>,
    ) -> Result<bool> {
        let Some((edge, across)) = across else {
            return Ok(false);
        };
        let original_of = |f: FaceId| -> Result<Option<FaceId>> {
            match self.faceuse_to_faces.firsts(f).as_slice() {
                [fu] => eu::faceuse_face(original, *fu),
                _ => Ok(None),
            }
        };
        let Some(this_orig) = original_of(face)? else {
            return Ok(false);
        };
        let Some(other) =
            closed_back_across(closed_edges, face, (edge, across), this_orig, original_of)?
        else {
            return Ok(false);
        };
        for f in [face, other] {
            if face4::edges(b, f, None, false, None)?.len() < 3 {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The end of the fork's `CloseLoopGaps` (ccbf77a, WR-566): the offset faces that
    /// closed to nothing as their edges closed to points (`IsDegenerate`: a step's wall
    /// whose low top moved onto the high top's plane, its edges along the tops now
    /// coinciding) are deleted, in the order they closed, with their pairs in the
    /// executive's relations; the merge joins the faces either side along their
    /// coinciding edges. Every closed edge must be one of theirs or lie across from one of
    /// them (the sides' edges along the wall).
    ///
    /// # Errors
    ///
    /// [`crate::error::offset::OffsetFailure::EdgeVanishes`] for a closed edge of a face that did not close to
    /// nothing and across from none that did (a face turned inside out past it); those of
    /// `IsDegenerate`, the edge and face queries and `DeleteFace`.
    fn remove_closed_faces(
        &mut self,
        kernel: &mut Kernel,
        original: &Brep,
        b: &mut Brep,
        closed_edges: &[(FaceId, Option<(EdgeId, FaceId)>)],
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        let (gone_list, gone) = self.closed_faces(kernel, original, b, closed_edges)?;
        let mut gone_eus: BTreeSet<EdgeuseId> = BTreeSet::new();
        let body = notifications.result_brep;
        for &face in &gone_list {
            let next_to = self.faces_next_to(original, b, face, &gone)?;
            centre_closed_strip(kernel, b, face, &next_to, notifications)?;
        }
        for &face in &gone_list {
            for e in face4::edges(b, face, None, false, None)? {
                gone_eus.extend(edge::edgeuses(b, e, None, None)?);
            }
            let mut stores = NotificationStores {
                records: &mut *notifications.records,
                attributes: &mut *notifications.attributes,
                key_of: notifications.result_key_of,
            };
            NotifyState::from_kernel_stores(&mut stores).with_kernel_env(
                kernel,
                |kernel, env| {
                    delete_face_with_body_identity(
                        kernel,
                        b,
                        env,
                        face,
                        DeleteFaceOptions {
                            delete_edges_vertices: true,
                            do_region_nesting: true,
                            region_to_keep: None,
                        },
                        body,
                    )
                },
            )?;
        }
        forget_seconds(&mut self.edgeuse_to_edgeuses, &gone_eus, None)?;
        self.forget_faces(&gone)
    }

    /// The offset faces next to offset face `face`, without those in `gone`: each whose
    /// original face, or original edge for a step wall, has a vertex in common with `face`'s.
    /// The offset faces are separate sheets here, so the original tells which ones meet.
    ///
    /// # Errors
    ///
    /// Those of the topology queries.
    fn faces_next_to(
        &self,
        original: &Brep,
        b: &Brep,
        face: FaceId,
        gone: &BTreeSet<FaceId>,
    ) -> Result<Vec<FaceId>> {
        let source_vertices = |f: FaceId| -> Result<BTreeSet<VertexId>> {
            let mut found = BTreeSet::new();
            for fu in self.faceuse_to_faces.firsts(f) {
                if let Some(source) = eu::faceuse_face(original, fu)? {
                    found.extend(face4::vertices(original, source, None, false, None)?);
                }
            }
            for e in self.edge_to_faces.firsts(f) {
                found.extend(edge::start_vertex(original, e)?);
                found.extend(edge::end_vertex(original, e)?);
            }
            Ok(found)
        };
        let own = source_vertices(face)?;
        let mut next_to = Vec::new();
        for f in bp1::faces(b, None)? {
            if f != face && !gone.contains(&f) && !source_vertices(f)?.is_disjoint(&own) {
                next_to.push(f);
            }
        }
        Ok(next_to)
    }

    /// `CloseLoopGap(pFace, pEdgeuse, bAtStart, crVertexPoint, dTol)`: one gap closed
    /// (see [`OffsetExecutive::close_loop_gaps`]). Returns the segment added to the face's
    /// loop, its ends as the loop runs and, where it is no straight segment, its curve
    /// (see [`Self::section_bridge`]); `None` where an edge was trimmed instead.
    ///
    /// Not in the fork (#21215): where the gap's end lies on the other edge at the vertex,
    /// the two edges meet at the gap's end, and that edge is trimmed to it and the vertex
    /// moved there, instead of the gap's edge running on to the vertex and back along the
    /// other edge (a loop that doubles back on itself); not in a local operation, whose moved
    /// faces' edges can be left behind.
    #[allow(clippy::too_many_lines)] // one fork routine
    fn close_loop_gap(
        &mut self,
        kernel: &mut Kernel,
        original: &Brep,
        b: &mut Brep,
        f: FaceId,
        gap: Gap,
        notifications: &mut OffsetNotifications<'_>,
        closed_edges: &mut Vec<(FaceId, Option<(EdgeId, FaceId)>)>,
    ) -> Result<Option<(Point3, Point3, Option<BSplineCurve>)>> {
        let Gap {
            u,
            at_start,
            other,
            v,
            vertex_point,
            tol,
            original_vertex,
            pinched,
        } = gap;
        let close_edges =
            self.operation() == OffsetOperation::LocalOperation || self.recharted_shell_triangles;
        let e = eu::edge(b, u)?.ok_or_else(|| null("edge use without edge"))?;
        let surface = b
            .face(f)?
            .surface
            .as_ref()
            .ok_or_else(|| null("face without surface"))?
            .clone();

        // The edge curve's end at the gap: its start where the edge use runs with it and
        // starts there.
        let same = eu::orientation(b, u)? == OrientType::Same;
        let at_curve_start = at_start == same;
        let trimmed = edge::create_trimmed_nurbs_curve(kernel, b, e)?
            .ok_or_else(|| null("edge without NURBS curve"))?;
        let mut curve = match trimmed.kind() {
            CurveKind::BSpline(c) => c.clone(),
            _ => return Err(null("trimmed NURBS curve is not a B-spline")),
        };
        let ivl = curve.natural_interval();
        let gap_end = curve.evaluate_point(if at_curve_start { ivl.min() } else { ivl.max() })?;

        // A vertex that moved along the edge into it (a step down): the edge is trimmed to
        // it.
        if let Some((at, value)) = closest_on(kernel, &curve, &ivl, vertex_point, tol)? {
            if value <= tol {
                let mut keep = if at_curve_start {
                    Extent1d::from_min_max(at, ivl.max())
                } else {
                    Extent1d::from_min_max(ivl.min(), at)
                };
                let long_enough = keep.length() > EFF_ZERO * (1.0 + ivl.max_dimension());
                if !long_enough {
                    // (fork ccbf77a, WR-566) the vertex moved to the edge's other end, where
                    // the edge's other vertex is: the edge closed to a point. That is sound
                    // only where a face closes to nothing with it, which `close_loop_gaps`
                    // checks once every gap is closed. A local move can close a wall and
                    // an open inset can close an edge on both sides of the raised rim.
                    if close_edges
                        && self.squeeze_closed_edge(
                            kernel,
                            original,
                            b,
                            f,
                            u,
                            e,
                            at_start,
                            vertex_point,
                            None,
                            tol,
                            notifications,
                            closed_edges,
                        )?
                    {
                        return Ok(None);
                    }
                    // (fork 34318f4) elsewhere the vertex moved past the edge's end: the edge
                    // vanishes, the face turns inside out
                    let input_edge = self.original_edge(original, b, u).ok().flatten();
                    return Err(self.edge_vanishes(original, f, input_edge));
                }
                curve.trim(kernel, &mut keep, TrimMode::Notify)?;
                let new_ivl = curve.natural_interval();
                set_edge_curve(kernel, b, e, curve, notifications)?;
                edge::set_interval(b, e, &new_ivl)?;
                return Ok(None);
            }
        }

        // (#1126) The edge's two vertices met at the gap and its curve misses them: the
        // edge closed to a point where the faces either side meet (a draft that just
        // reaches where its neighbours converge). It is squeezed out like a closed edge
        // above; `closed_faces` takes it only where its edge on the face across closed
        // with it. Only a straight edge (`squeezes_to_its_vertex`).
        if close_edges
            && squeezes_to_its_vertex(&trimmed, tol)?
            && self.squeeze_closed_edge(
                kernel,
                original,
                b,
                f,
                u,
                e,
                at_start,
                vertex_point,
                None,
                tol,
                notifications,
                closed_edges,
            )?
        {
            return Ok(None);
        }

        // (#21215) The gap's end on the other edge at the vertex: the two edges cross
        // there, so the other edge is trimmed back to the gap's end and the vertex moved
        // to it. Not in a local operation: there a moved face's edge can be left behind
        // at its old place (`a_far_top_on_a_unit_square_plane_is_refused_as_not_sound`),
        // its end on the other edge where the two do not meet.
        if self.operation() != OffsetOperation::LocalOperation
            && !pinched
            && self.trim_other_to_gap_end(
                kernel,
                original,
                b,
                f,
                other,
                (v, vertex_point),
                gap_end,
                tol,
                notifications,
                closed_edges,
            )?
        {
            return Ok(None);
        }

        // (solidcraft#42828) At a corner of a thickened sheet's rim, the edge ends on the side
        // wall of the face beside it where that wall crosses it.
        let gap_end = match self.crossed_by_side_beside(
            kernel,
            original,
            b,
            u,
            original_vertex,
            (&curve, at_curve_start),
            [vertex_point, gap_end],
            tol,
        )? {
            Some(at) => {
                let mut keep = if at_curve_start {
                    Extent1d::from_min_max(at, ivl.max())
                } else {
                    Extent1d::from_min_max(ivl.min(), at)
                };
                curve.trim(kernel, &mut keep, TrimMode::Notify)?;
                let kept = curve.natural_interval();
                curve.evaluate_point(if at_curve_start {
                    kept.min()
                } else {
                    kept.max()
                })?
            }
            None => gap_end,
        };

        // The straight segment must lie on the face's surface (as extended for the offset:
        // the face's own surface ends at its old boundary). Its far end is no farther past
        // the face than its length.
        let key = (notifications.result_key_of)(EntityRef::Face(f)).key.0;
        let margin = self
            .offset_extension_margin(f)
            .max(vertex_point.distance(gap_end));
        let ext = self
            .extended_offset_face(kernel, key, f, &surface, margin)?
            .clone();
        let ext_domain = ext.natural_uv_domain_with_nurb(kernel)?;
        let chord = BSplineCurve::create_line_segment(3, vertex_point, gap_end)?;
        let exact = self.create_offset_solid();
        // At a corner a local operation opened beside a crossing tangent edge
        // (solidcraft#38166) the segment is the edge two of the four faces meet along, one of
        // them curved: a plane holds the chord, the other face does not, and closes its gap with
        // their section. Both take the section.
        let opened = original_vertex.is_some_and(|v| self.opened_corners.contains(&v));
        let straight = !opened && chord_on_surface(kernel, &ext, &ext_domain, &chord, tol, exact)?;

        // The segment, from the vertex to the gap end, joined at the gap end: the face's
        // section by the offset face that holds both ends (#21215), straight where the chord
        // lies on both within the gap's tolerance or no offset face holds both ends.
        //
        // The chord on this face alone is not enough (solidcore#3776): on a plane it always
        // lies. Where four faces meet at a vertex, the opened corner's edge is this face's and
        // the holding face's, and that face closes its own gap there with the section; on a
        // block's plane beside a loft's curved wall the chord stood 0.003 off it, two edges
        // where there is one. Both faces take the chord within the same tolerance, so that they
        // close the gap alike.
        //
        // Only by the rules of a shell's second try: without them the chord on this face is
        // taken.
        let section = if pinched || (straight && !kernel.touching_wall_rules()) {
            // (a face's outline touches itself at a pinched vertex: no section is sought there)
            None
        } else {
            let made = self.section_bridge(
                kernel,
                original,
                b,
                f,
                &ext,
                original_vertex,
                [vertex_point, gap_end],
                straight.then_some(&chord),
                tol,
                notifications,
            );
            match made {
                // a section that cannot be made is no reason against a segment proved on this
                // face: the result is judged with it. A defect is, and is passed on.
                Err(e) if straight && !e.is_cancelled() && !e.is_defect() => None,
                made => made?,
            }
        };
        let (mut segment, bridge) = 'bridge: {
            match section {
                Some(c) => (c.clone(), Some(c)),
                None if straight => (chord, None),
                // a face's outline touches itself at the vertex: refused as it stands
                None if pinched => return Err(self.loop_gap_uncertified(original, f)),
                None if crate::query::curve_surface_gap::offset_surface_points_cover_curve(
                    kernel,
                    &ext,
                    &ext_domain,
                    &chord,
                    tol,
                )? =>
                {
                    // the straight segment once more, by points of the surface along it
                    // (#37063): the face carried past its own edge beside a corner where it
                    // runs to a point, where the bound above encloses nothing
                    (chord, None)
                }
                None => {
                    // At a corner of a thickened sheet's rim, the section the corner's cap ends on
                    // (#41872): asked last, so that no gap closed another way changes.
                    if let Some(c) = self.rim_corner_bridge(
                        kernel,
                        original,
                        f,
                        &ext,
                        original_vertex,
                        [vertex_point, gap_end],
                        tol,
                    )? {
                        break 'bridge (c.clone(), Some(c));
                    }
                    // The bridge could not be established within tolerance. Refuse here,
                    // before the result is judged; where the segment is measured to miss the
                    // surface, by how much and beside which face (#37063).
                    if self.operation() != OffsetOperation::LocalOperation {
                        let off = farthest_quarter(kernel, &ext, &ext_domain, &chord, tol)?;
                        if let Some(off) = off.filter(|off| *off > tol) {
                            let face = self.original_face(original, f);
                            // the face across the edge that stops at the gap, else across the
                            // other edge there (diagnostic: one not found names nothing)
                            let across = |u: EdgeuseId| {
                                let e = self.original_edge(original, b, u).ok().flatten()?;
                                let faces = edge::faces(original, e, None).ok()?;
                                faces.into_iter().find(|g| Some(*g) != face)
                            };
                            let why = OffsetFailure::LoopGapOpen {
                                face,
                                beside: across(u).or_else(|| across(other)),
                                off,
                                tolerance: tol,
                            };
                            return Err(Failure::new(OP, why).into_error());
                        }
                    }
                    return Err(self.loop_gap_uncertified(original, f));
                }
            }
        };
        curve.join_with(kernel, !at_curve_start, &mut segment, true, Some(tol))?;

        // Where they join: the parameter of the gap end on the joined curve.
        let joined = curve.natural_interval();
        let joint = closest_on(kernel, &curve, &joined, gap_end, tol)?
            .ok_or_else(|| {
                gap_failure(
                    OffsetFailure::Defect {
                        why: "the nearest point of the gap end on the edge's curve, just joined \
                              through that end, was not found, though a point always has a \
                              nearest point on a bounded curve",
                    },
                    self.gap_site(original, b, f, Some(u), Some(gap_end)),
                )
            })?
            .0;
        // a bridge that is no straight segment meets the edge at a kink: its knot
        let joint = if bridge.is_some() {
            kink_at(&curve, joint, gap_end, tol)?
        } else {
            joint
        };

        // The edge takes the joined curve and is split at the joint.
        set_edge_curve(kernel, b, e, curve, notifications)?;
        edge::set_interval(b, e, &joined)?;
        let mut stores = NotificationStores {
            records: &mut *notifications.records,
            attributes: &mut *notifications.attributes,
            key_of: notifications.result_key_of,
        };
        let mut state = NotifyState::from_kernel_stores(&mut stores);
        let output = make_vertex_split_edge_with_state(
            kernel,
            b,
            e,
            joint,
            &mut state,
            notifications.result_curve_ref,
        )?;
        if !output.split {
            // the joint lies within an end vertex's tolerance along the edge, which only
            // the gap's length (more than `tol`) was checked against: two checks of the
            // kernel's own edge disagree, a defect
            return Err(gap_failure(
                OffsetFailure::SplitAtEdgeEnd {
                    face: self.original_face(original, f),
                    vertex_tolerance: end_vertex_tolerance(b, e)?,
                },
                self.gap_site(original, b, f, Some(u), Some(gap_end)),
            ));
        }
        output.vertex.ok_or_else(|| null("split without vertex"))?;
        // (#29124) the split keeps `e` for one part: where that is the segment (its end at the
        // vertex), the original edge uses `e`'s uses are the offset of go to the other part,
        // the offset edge a sheet's side wall is built on (a thickened sheet, and an opened
        // corner: the edge's other end can be one too, found by the edge it is the offset of)
        if let Some([kept, rest]) = output
            .edges
            .filter(|_| opened || self.create_offset_solid())
        {
            let mut kept_is_segment = false;
            for x in edge::vertices(b, kept, None)?.into_iter().flatten() {
                kept_is_segment |= b.vertex(x)?.point.distance(vertex_point) <= tol;
            }
            if kept_is_segment {
                self.move_edgeuse_sources(b, kept, rest)?;
            }
        }
        // the segment as the face's loop runs: from the vertex to the gap where the gap is
        // at the edge use's start, else from the gap to the vertex
        Ok(Some(if at_start {
            (vertex_point, gap_end, bridge)
        } else {
            (gap_end, vertex_point, reversed(bridge)?)
        }))
    }

    /// (#29124) The original edge uses related to the uses of offset edge `from`, related
    /// instead to the use of edge `to` on the same face with the same orientation (`from`
    /// and `to` the two parts of one split edge). A use with no such match keeps its
    /// relation.
    ///
    /// # Errors
    ///
    /// Those of the topology queries and the relation.
    fn move_edgeuse_sources(&mut self, b: &Brep, from: EdgeId, to: EdgeId) -> Result<()> {
        let to_uses = b.edge(to)?.edgeuses.clone();
        for old in b.edge(from)?.edgeuses.clone() {
            let sources = self.edgeuse_to_edgeuses.firsts(old);
            if sources.is_empty() {
                continue;
            }
            let face = eu::face(b, old)?;
            let orient = eu::orientation(b, old)?;
            let mut matched = None;
            for &new in &to_uses {
                if eu::face(b, new)? == face && eu::orientation(b, new)? == orient {
                    matched = Some(new);
                }
            }
            let Some(new) = matched else {
                continue;
            };
            for source in sources {
                self.edgeuse_to_edgeuses.remove_pair(source, old)?;
                self.edgeuse_to_edgeuses.relate_pair(source, new)?;
            }
        }
        Ok(())
    }

    /// Whether offset face `f`'s upward loops run against the loops of the input's face use
    /// it is the offset of (#21215): the input's face use is not the upward one of its face,
    /// so the result's face use of `f` is the one below its surface, whose loops run the
    /// other way. The segments of faces whose surfaces face opposite ways then still run
    /// one way round a gap between them. `false` where `f` is the offset of no single input
    /// face use.
    ///
    /// # Errors
    ///
    /// Those of the topology queries.
    fn loops_against_input(&self, original: &Brep, f: FaceId) -> Result<bool> {
        let [fu] = self.faceuse_to_faces.firsts(f)[..] else {
            return Ok(false);
        };
        let Some(face) = eu::faceuse_face(original, fu)? else {
            return Ok(false);
        };
        Ok(face2::upward_faceuse(original, face)? != Some(fu))
    }

    /// `close_loop_gap`'s trim of the `other` edge use at the gap's vertex `v` (#21215): where
    /// `gap_end`, the end of the gap's edge away from the vertex, lies on `other`'s curve
    /// within `tol`, the two edges meet there, not at the vertex. `other`'s curve is trimmed
    /// so that its end at the vertex (the end nearer the vertex's point, where `other`'s
    /// use ends or starts within the gap's tolerance) is at `gap_end`, and the vertex moved
    /// to `gap_end`. Without the trim the gap's edge would run
    /// on to the vertex along `other` and the loop come back over it.
    ///
    /// Returns whether it trimmed or closed the edge; `false` where `gap_end` is not on
    /// `other`'s curve. In an open inset, an edge whose end vertices meet takes the
    /// closed-edge path so the two incident loops are checked together.
    ///
    /// # Errors
    ///
    /// [`crate::error::offset::OffsetFailure::EdgeVanishes`] where `gap_end` is at or past
    /// `other`'s far end; those of the curve edits and the vertex move.
    #[allow(clippy::too_many_arguments)]
    fn trim_other_to_gap_end(
        &mut self,
        kernel: &mut Kernel,
        original: &Brep,
        b: &mut Brep,
        f: FaceId,
        other: EdgeuseId,
        (v, vertex_point): (VertexId, Point3),
        gap_end: Point3,
        tol: f64,
        notifications: &mut OffsetNotifications<'_>,
        closed_edges: &mut Vec<(FaceId, Option<(EdgeId, FaceId)>)>,
    ) -> Result<bool> {
        let e = eu::edge(b, other)?.ok_or_else(|| null("edge use without edge"))?;
        let Some(trimmed) = edge::create_trimmed_nurbs_curve(kernel, b, e)? else {
            return Ok(false);
        };
        let CurveKind::BSpline(curve) = trimmed.kind() else {
            return Ok(false);
        };
        let mut curve = curve.clone();
        let ivl = curve.natural_interval();
        let Some((at, value)) = closest_on(kernel, &curve, &ivl, gap_end, tol)? else {
            return Ok(false);
        };
        if value > tol {
            return Ok(false);
        }
        // the curve's end at the vertex
        let at_curve_start = curve.evaluate_point(ivl.min())?.distance(vertex_point)
            <= curve.evaluate_point(ivl.max())?.distance(vertex_point);
        let mut keep = if at_curve_start {
            Extent1d::from_min_max(at, ivl.max())
        } else {
            Extent1d::from_min_max(ivl.min(), at)
        };
        if keep.length() <= EFF_ZERO * (1.0 + ivl.max_dimension()) {
            if self.recharted_shell_triangles {
                let at_start = edgeuse_vertex(b, other)? == v;
                if self.squeeze_closed_edge(
                    kernel,
                    original,
                    b,
                    f,
                    other,
                    e,
                    at_start,
                    vertex_point,
                    Some(gap_end),
                    tol,
                    notifications,
                    closed_edges,
                )? {
                    return Ok(true);
                }
            }
            let input_edge = self.original_edge(original, b, other).ok().flatten();
            return Err(self.edge_vanishes(original, f, input_edge));
        }
        curve.trim(kernel, &mut keep, TrimMode::Notify)?;
        let new_ivl = curve.natural_interval();
        set_edge_curve(kernel, b, e, curve, notifications)?;
        edge::set_interval(b, e, &new_ivl)?;
        let key_of = notifications.result_key_of;
        crate::topology::vertex::set_point(
            b,
            v,
            gap_end,
            &mut *notifications.records,
            &mut *notifications.attributes,
            None,
            key_of(EntityRef::Vertex(v)),
            &|vu| key_of(EntityRef::Vertexuse(vu)),
        )?;
        Ok(true)
    }

    /// `close_loop_gap`'s bridge where the straight segment between `ends` (the vertex,
    /// then the gap's end) is not on the face's surface `ext` (as extended), #21215: the
    /// two ends are corners of the offset of `original_vertex` where the offsets of faces
    /// tangent along an edge cross a third face's offset at different points (a tube's
    /// rounded corner joined to a loft's at a crease: the tube's round and side and the
    /// loft's round and side meet the tube's side's offset at two points), and the gap runs
    /// along the third face. Where that face's surface is a plane holding both ends within
    /// `tol`, the bridge is the section of `ext` by that plane between the ends: an offset
    /// face of one of the faces at `original_vertex`, the plane extended as the face's own
    /// offset is. Its curve runs from the first end to the second, its ends within `tol` of
    /// them, and its control polygon lies within `tol` of the plane, which bounds the curve
    /// there. Then a non-planar offset face at the vertex holding both ends, and last
    /// (#35746) a planar cap of an original edge or of the vertex itself (a step wall from an
    /// open face's tangent edge to its offset: a round tangent to the open face between two
    /// curved walls, each wall's offset ending on its section by the step wall's plane).
    ///
    /// Where no plane does, a curved offset face of a face at `original_vertex` that holds
    /// both ends gives the section, its piece between them proved within `tol` of both.
    ///
    /// Returns `None` where no such face holds both ends, or no single held open section
    /// through both ends is found ([`held_section`]); a face whose section is empty
    /// (`IntersectFailure::NoIntersection`) is passed over for the next. Returns `None` too
    /// where `chord`, the straight segment between the ends, given where it lies on `ext`
    /// within `tol`, lies on the holding face within it: it is the section.
    ///
    /// # Errors
    ///
    /// Those of the topology queries, the extension, the curve solves and the trim; a
    /// cancelled intersection; [`OffsetFailure::LoopGapUncertified`] caused by the
    /// intersection's error where the intersection of a plane holding both ends fails other
    /// than by finding no section (whether that section is the bridge is not known).
    #[allow(clippy::too_many_arguments)]
    fn section_bridge(
        &mut self,
        kernel: &mut Kernel,
        original: &Brep,
        b: &Brep,
        f: FaceId,
        ext: &Surface,
        original_vertex: Option<VertexId>,
        ends: [Point3; 2],
        chord: Option<&BSplineCurve>,
        tol: f64,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<Option<BSplineCurve>> {
        let Some(v0) = original_vertex else {
            return Ok(None);
        };
        let at_vertex = crate::topology::vertex::faces(original, v0)?;
        let [from, to] = ends;
        // A gap's tolerance follows its edges', so the two faces beside one new edge can close
        // it by different ones: a chord 1.2e-4 off both was an edge of the one and the section
        // that of the other, and the merge left both open. The chord is taken, and the section
        // made, by the tolerance every gap has at least, by the rules of a shell's last try.
        let alike = if kernel.smooth_wall_rules() {
            tol.min(self.loop_gaps.left_open(self.approximation_tol_3d()))
        } else {
            tol
        };
        // The section is an edge of the face beside edges a tenth of `tol` wide. In the place of
        // a straight segment, whose ends are the gap's own, it is made as close as they are: at a
        // quarter of `tol` its ends stood 4.7e-5 beside corners of 2e-5, and the merge left the
        // edge open. By the rules of a shell's last try every section is made that close: the
        // two faces beside the new edge each make it from their own ends.
        let within = 0.25
            * if chord.is_some() || kernel.smooth_wall_rules() {
                EDGE_OF_GAP_TOL * alike
            } else {
                tol
            };
        for g in bp1::faces(b, None)? {
            if g == f {
                continue;
            }
            let mut of_vertex = false;
            for fu in self.faceuse_to_faces.firsts(g) {
                if eu::faceuse_face(original, fu)?.is_some_and(|o| at_vertex.contains(&o)) {
                    of_vertex = true;
                }
            }
            if !of_vertex {
                continue;
            }
            let Some(surface) = b.face(g)?.surface.as_ref() else {
                continue;
            };
            let SurfaceKind::Plane(plane) = surface.kind() else {
                continue;
            };
            let (origin, normal, _) = plane.is_planar();
            let Ok(normal) = normal.unitize() else {
                continue;
            };
            // The straight segment lies on this face: a plane that holds both ends holds it too,
            // and no section is sought. Any other plane is passed over.
            if chord.is_some() {
                let off = |p: Point3| (p - origin).dot(normal).abs();
                if off(from) > tol || off(to) > tol {
                    continue;
                }
                return Ok(None);
            }
            let surface = surface.clone();
            match self.held_plane_section(
                kernel,
                original,
                f,
                g,
                ext,
                &surface,
                (origin, normal),
                ends,
                tol,
                notifications,
            )? {
                Held::One(piece) => return Ok(Some(piece)),
                Held::Two => return Ok(None),
                Held::None => {}
            }
        }
        let at_edges = crate::topology::vertex::edges(original, v0, None)?;
        // Second pass: non-planar offset faces at `original_vertex` that hold both ends.
        for g in bp1::faces(b, None)? {
            if g == f {
                continue;
            }
            let mut of_vertex = false;
            for fu in self.faceuse_to_faces.firsts(g) {
                if eu::faceuse_face(original, fu)?.is_some_and(|o| at_vertex.contains(&o)) {
                    of_vertex = true;
                }
            }
            // (solidcraft#39735) the round of an inside edge there whose faces' insets part
            for e in self.edge_to_faces.firsts(g) {
                of_vertex |= self.parted_edges.contains(&e) && at_edges.contains(&e);
            }
            if !of_vertex {
                continue;
            }
            let Some(surface) = b.face(g)?.surface.as_ref() else {
                continue;
            };
            if matches!(surface.kind(), SurfaceKind::Plane(_)) {
                continue;
            }
            let surface = surface.clone();
            let key = (notifications.result_key_of)(EntityRef::Face(g)).key.0;
            let margin = self.offset_extension_margin(g).max(from.distance(to));
            let g_ext = self
                .extended_offset_face(kernel, key, g, &surface, margin)?
                .clone();
            let g_dom = g_ext.natural_uv_domain_with_nurb(kernel)?;
            let on_g = |p: Point3| -> Result<bool> {
                let sols = global_point_solve_starts(
                    kernel,
                    &g_ext,
                    &g_dom,
                    SolverOperation::Minimize,
                    p,
                    tol,
                    SolutionRequested::Single,
                )?;
                Ok(sols.first().is_some_and(|s| s.solution_value <= tol))
            };
            let og_from = on_g(from)?;
            let og_to = on_g(to)?;
            if !og_from || !og_to {
                continue;
            }
            if let Some(c) = chord {
                let exact = self.create_offset_solid();
                if chord_on_surface(kernel, &g_ext, &g_dom, c, alike, exact)? {
                    let ext_dom = ext.natural_uv_domain_with_nurb(kernel)?;
                    if alike >= tol || chord_on_surface(kernel, ext, &ext_dom, c, alike, exact)? {
                        return Ok(None);
                    }
                }
            }
            let (curves, status) = crate::intersect::api_intersectors::intersect_surfaces_within(
                kernel,
                ext,
                &g_ext,
                Some(within),
            );
            if let Err(e) = status {
                if e.is_cancelled() {
                    return Err(e);
                }
                if is_no_section(&e) {
                    continue;
                }
                return Err(Failure::new(
                    OP,
                    OffsetFailure::LoopGapUncertified {
                        face: self.original_face(original, f),
                    },
                )
                .caused_by(e)
                .into_error());
            }
            // Find unique open section piece connecting [from, to] certified on both ext and g_ext.
            let mut found: Option<BSplineCurve> = None;
            let mut ambiguous = false;
            for c in &curves {
                let CurveKind::BSpline(section) = c.kind() else {
                    continue;
                };
                let ivl = section.natural_interval();
                if section
                    .evaluate_point(ivl.min())?
                    .distance(section.evaluate_point(ivl.max())?)
                    <= tol
                {
                    continue;
                }
                let (Some((t0, d0)), Some((t1, d1))) = (
                    closest_on(kernel, section, &ivl, from, tol)?,
                    closest_on(kernel, section, &ivl, to, tol)?,
                ) else {
                    continue;
                };
                if d0 > tol || d1 > tol || (t1 - t0).abs() <= EFF_ZERO * (1.0 + ivl.max_dimension())
                {
                    continue;
                }
                let mut piece = section.clone();
                let mut keep = Extent1d::from_min_max(t0.min(t1), t0.max(t1));
                piece.trim(kernel, &mut keep, TrimMode::Notify)?;
                if t0 > t1 {
                    let whole = piece.natural_interval();
                    piece.reverse_parameterization(&whole)?;
                }
                let ext_dom = ext.natural_uv_domain_with_nurb(kernel)?;
                let exact = self.create_offset_solid();
                let ok_ext = chord_on_surface(kernel, ext, &ext_dom, &piece, tol, exact)?;
                let ok_g = chord_on_surface(kernel, &g_ext, &g_dom, &piece, tol, exact)?;
                if ok_ext && ok_g {
                    if found.is_some() {
                        ambiguous = true;
                        break;
                    }
                    found = Some(piece);
                }
            }
            if ambiguous {
                return Ok(None);
            }
            if let Some(piece) = found {
                return Ok(Some(piece));
            }
        }
        // (a cap that holds both ends holds the segment between them too)
        if chord.is_some() {
            return Ok(None);
        }
        // Third pass (#35746): a planar cap of an original edge at `original_vertex`, which
        // no face use maps: the step wall from an open face's tangent edge to its offset (a
        // round tangent to the open face, between two curved walls: each wall's offset
        // ends on the wall's section by the step wall's plane, an arc no straight segment
        // spans). Last, so that a face use's plane or surface found above is still taken.
        for g in bp1::faces(b, None)? {
            if g == f {
                continue;
            }
            let of_vertex = self.vertex_to_faces.firsts(g).contains(&v0)
                || self
                    .edge_to_faces
                    .firsts(g)
                    .iter()
                    .any(|e| at_edges.contains(e));
            if !of_vertex {
                continue;
            }
            let Some(surface) = b.face(g)?.surface.as_ref() else {
                continue;
            };
            // a plane within the gap's tolerance over the whole surface (its pseudo box)
            let planar = surface.is_planar(kernel, tol)?;
            if !planar.is_planar {
                continue;
            }
            let Ok(normal) = planar.normal.unitize() else {
                continue;
            };
            let surface = surface.clone();
            match self.held_plane_section(
                kernel,
                original,
                f,
                g,
                ext,
                &surface,
                (planar.point, normal),
                ends,
                tol,
                notifications,
            )? {
                Held::One(piece) => return Ok(Some(piece)),
                Held::Two => return Ok(None),
                Held::None => {}
            }
        }
        Ok(None)
    }

    /// [`Self::plane_section_bridge`]'s section of offset face `f`'s extended surface `ext`
    /// by the plane through `origin` with unit normal `normal`, the surface of offset face
    /// `g` (as extended): [`Held::None`] where the plane does not hold both `ends` within
    /// `tol` or has no section, else what [`held_section`] finds.
    ///
    /// # Errors
    ///
    /// Those of the extension and [`held_section`]; a cancelled intersection;
    /// [`OffsetFailure::LoopGapUncertified`] caused by the intersection's error where it
    /// fails other than by finding no section.
    #[allow(clippy::too_many_arguments)]
    fn held_plane_section(
        &mut self,
        kernel: &mut Kernel,
        original: &Brep,
        f: FaceId,
        g: FaceId,
        ext: &Surface,
        surface: &Surface,
        (origin, normal): (Point3, Vec3),
        ends: [Point3; 2],
        tol: f64,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<Held> {
        let [from, to] = ends;
        let off = |p: Point3| (p - origin).dot(normal).abs();
        if off(from) > tol || off(to) > tol {
            return Ok(Held::None);
        }
        let key = (notifications.result_key_of)(EntityRef::Face(g)).key.0;
        let margin = self.offset_extension_margin(g).max(from.distance(to));
        let plane_ext = self
            .extended_offset_face(kernel, key, g, surface, margin)?
            .clone();
        self.section_by_plane(kernel, original, f, ext, &plane_ext, &off, ends, tol)
    }

    /// [`Self::held_plane_section`]'s section by the plane `plane_ext`, already as wide as the
    /// gap asks for; `off` is a point's distance from it.
    ///
    /// # Errors
    ///
    /// As [`Self::held_plane_section`].
    #[allow(clippy::too_many_arguments)]
    fn section_by_plane(
        &self,
        kernel: &mut Kernel,
        original: &Brep,
        f: FaceId,
        ext: &Surface,
        plane_ext: &Surface,
        off: &dyn Fn(Point3) -> f64,
        ends: [Point3; 2],
        tol: f64,
    ) -> Result<Held> {
        let (curves, status) = crate::intersect::api_intersectors::intersect_surfaces_within(
            kernel,
            ext,
            plane_ext,
            Some(0.25 * tol),
        );
        if let Err(e) = status {
            if e.is_cancelled() {
                return Err(e);
            }
            if is_no_section(&e) {
                // no section of this plane: another plane may still hold both ends
                return Ok(Held::None);
            }
            // the intersection did not complete: whether this plane's section is the
            // bridge is not known, so the bridge is not established, for that cause
            return Err(Failure::new(
                OP,
                OffsetFailure::LoopGapUncertified {
                    face: self.original_face(original, f),
                },
            )
            .caused_by(e)
            .into_error());
        }
        held_section(kernel, &curves, ends, off, tol)
    }

    /// Not in the fork (#41872): the bridge between `ends` (the vertex, then the gap's end) of
    /// offset face `f` at a corner of a thickened sheet's rim, where `f` is curved and no offset
    /// face holds both ends: two sheets joined along an edge, one of which runs on past the
    /// other's end. The longer sheet's offset steps there from the crease of the two offsets to
    /// the offset of its own free edge. [`Self::cap_vertex_gaps`] fills the step with the plane
    /// face of the corner and the two ends, so the bridge is the section of `f`'s surface `ext`
    /// by that plane: an arc for a cylinder cut square, where the straight segment misses the
    /// surface by the arc's rise.
    ///
    /// `None` where the vertex is no such corner, the three points bound no more than the cap's
    /// own least area, or the plane has no one held section between the ends.
    ///
    /// # Errors
    ///
    /// Those of the topology queries and the plane's construction; a cancelled intersection and
    /// a defect. Any other failure of the section leaves the gap to the caller's refusal.
    #[allow(clippy::too_many_arguments)]
    fn rim_corner_bridge(
        &self,
        kernel: &mut Kernel,
        original: &Brep,
        f: FaceId,
        ext: &Surface,
        original_vertex: Option<VertexId>,
        ends: [Point3; 2],
        tol: f64,
    ) -> Result<Option<BSplineCurve>> {
        let Some(v) = original_vertex.filter(|_| self.create_offset_solid()) else {
            return Ok(None);
        };
        let Some(corner) = rim_corner(original, v)? else {
            return Ok(None);
        };
        let [from, to] = ends;
        let (gap, side) = (to - from, corner - from);
        let area = gap.cross(side);
        let perimeter = gap.length() + side.length() + corner.distance(to);
        // (as the cap's own area is judged)
        if area.length() <= tol * perimeter {
            return Ok(None);
        }
        let (Ok(normal), Ok(x_axis)) = (area.unitize(), gap.unitize()) else {
            return Ok(None);
        };
        // past the gap by its own size on every side, so that the section runs through both ends
        let reach = 2.0 * perimeter;
        let domain = Extent2d::from_points(Point2::new(-reach, -reach), Point2::new(reach, reach));
        let mut plane = Plane::new(
            from,
            x_axis,
            normal.cross(x_axis),
            Vec2::new(1.0, 1.0),
            &domain,
        );
        plane.make_nurb()?;
        let off = |p: Point3| (p - from).dot(normal).abs();
        match self.section_by_plane(
            kernel,
            original,
            f,
            ext,
            &Surface::from(plane),
            &off,
            ends,
            tol,
        ) {
            Ok(Held::One(piece)) => Ok(Some(piece)),
            Err(e) if e.is_cancelled() || e.is_defect() => Err(e),
            Ok(Held::None | Held::Two) | Err(_) => Ok(None),
        }
    }

    /// Not in the fork (solidcraft#42828): where the side wall of the face beside it crosses the
    /// offset of a thickened sheet's rim edge, as the parameter on that offset's `curve`. `u` is
    /// its edge use, whose end (at the curve's start or not) lies at the second of `ends`, off
    /// the vertex at the first.
    ///
    /// At a corner of the rim where two faces meet along a crease, one face runs on past the
    /// crease's end and the other stops there. On the side the two faces' offsets lean into each
    /// other, the material of the one that stops covers a part of the other's side wall: where
    /// its own side leans over the rim that runs on, all of it up to a line from the corner. The
    /// rim's offset starts straight above the corner, in that material; begun on the line
    /// instead, the two sides meet along it, and the triangle [`Self::cap_vertex_gaps`] closes
    /// the corner with lies in the side of the face that stops, as it does where that side stands
    /// square to the rim.
    ///
    /// Only for a flat face beside it with a straight rim edge, whose side wall is a plane, and a
    /// straight `curve`. `None` where the corner is no such corner, the offsets lean apart, or
    /// the plane does not cross the curve between its ends.
    ///
    /// # Errors
    ///
    /// Those of the topology queries, the evaluations and the closest point solve.
    #[allow(clippy::too_many_arguments)]
    fn crossed_by_side_beside(
        &self,
        kernel: &Kernel,
        original: &Brep,
        b: &Brep,
        u: EdgeuseId,
        original_vertex: Option<VertexId>,
        (curve, at_curve_start): (&BSplineCurve, bool),
        [vertex_point, gap_end]: [Point3; 2],
        tol: f64,
    ) -> Result<Option<f64>> {
        let Some(v) = original_vertex.filter(|_| self.create_offset_solid()) else {
            return Ok(None);
        };
        let edges = crate::topology::vertex::edges(original, v, None)?;
        let (Some(corner), Some(own)) = (
            rim_corner(original, v)?,
            self.original_edge(original, b, u)?,
        ) else {
            return Ok(None);
        };
        // the two lamina edges and one crease between them
        if edges.len() != 3 || !edges.contains(&own) || !eu::edge_is_lamina(original, own)? {
            return Ok(None);
        }
        let (mut beside, mut crease) = (None, None);
        for e in edges {
            if e != own && eu::edge_is_lamina(original, e)? {
                beside = Some(e);
            } else if e != own {
                crease = Some(e);
            }
        }
        let (Some(beside), Some(crease)) = (beside, crease) else {
            return Ok(None);
        };
        // The edge runs on straight past the crease's end: a step. Two rims that meet at one height
        // end each other where they cross, a hair off this line at a gentle bend.
        let (Some(on), Some(back)) = (
            edge_turn::leaving(kernel, original, own, v)?,
            edge_turn::leaving(kernel, original, crease, v)?,
        ) else {
            return Ok(None);
        };
        let (aside, reach) = (on.cross(back), corner.distance(gap_end));
        if on.dot(back) >= 0.0 || aside.dot(aside) * reach * reach > tol * tol {
            return Ok(None);
        }
        let [face] = edge::faces(original, beside, None)?[..] else {
            return Ok(None);
        };
        let Some(SurfaceKind::Plane(plane)) =
            original.face(face)?.surface.as_ref().map(Surface::kind)
        else {
            return Ok(None);
        };
        let straight = |c: &BSplineCurve| Ok::<_, SolidError>(c.is_line(5, tol)?.is_some());
        let Some(rim) = edge::create_trimmed_nurbs_curve(kernel, original, beside)? else {
            return Ok(None);
        };
        let CurveKind::BSpline(rim) = rim.kind() else {
            return Ok(None);
        };
        if !straight(rim)? || !straight(curve)? {
            return Ok(None);
        }
        let Some(along) = edge_turn::leaving(kernel, original, beside, v)? else {
            return Ok(None);
        };
        // (the offsets lean apart: the material beside the corner is on the other side)
        let leans_in = (gap_end - corner).dot(along) > tol;
        let (_, normal, _) = plane.is_planar();
        let Ok(across) = normal.cross(along).unitize() else {
            return Ok(None);
        };
        let off = |p: Point3| (p - corner).dot(across);
        if !leans_in || off(vertex_point).abs() > tol {
            return Ok(None);
        }
        let ivl = curve.natural_interval();
        let far = curve.evaluate_point(if at_curve_start { ivl.max() } else { ivl.min() })?;
        let (near_off, far_off) = (off(gap_end), off(far));
        let crosses = near_off.abs() > tol && far_off.abs() > tol && near_off * far_off < 0.0;
        if !crosses {
            return Ok(None);
        }
        let at = gap_end + (far - gap_end) * (near_off / (near_off - far_off));
        Ok(closest_on(kernel, curve, &ivl, at, tol)?
            .filter(|(_, away)| *away <= tol)
            .map(|(at, _)| at))
    }

    /// `CloseLoopGap`'s closed edge (fork ccbf77a): when the edge's other vertex is at
    /// `vertex_point`, the edge is squeezed into the vertex at the gap and noted with
    /// `face`, and the original edge and the original face across it. A trim can
    /// consume the whole edge when it reaches the far vertex of a mapped rim edge.
    #[allow(clippy::too_many_arguments)] // one fork branch
    fn squeeze_closed_edge(
        &mut self,
        kernel: &mut Kernel,
        original: &Brep,
        b: &mut Brep,
        face: FaceId,
        u: EdgeuseId,
        e: EdgeId,
        at_start: bool,
        vertex_point: Point3,
        trim_end: Option<Point3>,
        tol: f64,
        notifications: &mut OffsetNotifications<'_>,
        closed_edges: &mut Vec<(FaceId, Option<(EdgeId, FaceId)>)>,
    ) -> Result<bool> {
        let at = if at_start {
            edgeuse_vertex(b, u)?
        } else {
            edgeuse_vertex(
                b,
                eu::mate(b, u)?.ok_or_else(|| null("edge use without mate"))?,
            )?
        };
        let Some(far) = edge::other_vertex(b, e, Some(at))? else {
            return Ok(false);
        };
        if far == at {
            return Ok(false);
        }
        let far_point = b.vertex(far)?.point;
        let move_to_far = if let Some(trim_end) = trim_end {
            let delta = far_point - vertex_point;
            let meets = det::hypot(det::hypot(delta.x, delta.y), delta.z) <= tol;
            if !meets {
                let delta = far_point - trim_end;
                let trim_meets = det::hypot(det::hypot(delta.x, delta.y), delta.z) <= tol;
                if !trim_meets {
                    return Ok(false);
                }
            }
            !meets
        } else {
            if far_point.distance(vertex_point) > tol {
                return Ok(false);
            }
            false
        };
        let mut across = None;
        let mut orig_eus = self.edgeuse_to_edgeuses.firsts(u);
        if orig_eus.is_empty() {
            let mate = eu::mate(b, u)?.ok_or_else(|| null("edge use without mate"))?;
            orig_eus = self.edgeuse_to_edgeuses.firsts(mate);
        }
        if let [orig_eu] = orig_eus.as_slice() {
            let orig_edge =
                eu::edge(original, *orig_eu)?.ok_or_else(|| null("edge use without edge"))?;
            let orig_face = eu::face(original, *orig_eu)?;
            let adjacent = edge::faces(original, orig_edge, None)?;
            if self.operation() != OffsetOperation::LocalOperation
                && !adjacent.iter().any(|f| self.shell_faces().contains(f))
            {
                return Ok(false);
            }
            for of in adjacent {
                if Some(of) != orig_face {
                    across = Some((orig_edge, of));
                }
            }
        }
        if self.operation() != OffsetOperation::LocalOperation && across.is_none() {
            return Ok(false);
        }
        if move_to_far {
            let key_of = notifications.result_key_of;
            crate::topology::vertex::set_point(
                b,
                at,
                far_point,
                &mut *notifications.records,
                &mut *notifications.attributes,
                None,
                key_of(EntityRef::Vertex(at)),
                &|vu| key_of(EntityRef::Vertexuse(vu)),
            )?;
        }
        let mut stores = NotificationStores {
            records: &mut *notifications.records,
            attributes: &mut *notifications.attributes,
            key_of: notifications.result_key_of,
        };
        NotifyState::from_kernel_stores(&mut stores)
            .with_kernel_env(kernel, |kernel, env| squeeze_edge(kernel, b, env, e, at))?;
        closed_edges.push((face, across));
        Ok(true)
    }

    /// (solidcraft#25963) In a local operation, edge use `u` of offset face `f` whose edge
    /// the operation shrank to nothing the body can hold: its two vertices are distinct and
    /// within the edge's tolerance of each other (the larger of the edge's and its vertices'),
    /// its curve is straight to that tolerance, and the input edge it is the offset of was
    /// longer than that between two distinct vertices. A moved face that passes a hair (the
    /// sketch solver's rounding) above or below a kept edge's end, where it would have
    /// closed a wall exactly, cuts the wall's side edges there and leaves them that short.
    /// The edge closed to a point as at the exact closure, where the gap's vertex reaches
    /// the edge's other end (`close_loop_gap`): it is squeezed out (`squeeze_closed_edge`),
    /// but only where the offset of one of the input edge's faces already closes to nothing
    /// (`IsDegenerate`, as `close_loop_gaps` checks once every gap is closed); an edge whose
    /// faces all stay is left as it is, as before. Returns whether it squeezed.
    ///
    /// # Errors
    ///
    /// Those of the topology queries, the curve query and `squeeze_closed_edge`.
    #[allow(clippy::too_many_arguments)]
    fn squeeze_shrunk_edge(
        &mut self,
        kernel: &mut Kernel,
        original: &Brep,
        b: &mut Brep,
        f: FaceId,
        u: EdgeuseId,
        notifications: &mut OffsetNotifications<'_>,
        closed_edges: &mut Vec<(FaceId, Option<(EdgeId, FaceId)>)>,
    ) -> Result<bool> {
        let e = eu::edge(b, u)?.ok_or_else(|| null("edge use without edge"))?;
        let start = edgeuse_vertex(b, u)?;
        let end = edgeuse_vertex(b, required_mate(b, u)?)?;
        if start == end {
            return Ok(false);
        }
        let (p, q) = (b.vertex(start)?, b.vertex(end)?);
        // (#32548) as long as the tolerance, to rounding, is within it: read sharply, the four
        // sides of a square top that wide closed or stayed by their last digits
        let tol = contact_reach(
            max2(b.edge(e)?.tolerance, max2(p.tolerance, q.tolerance)),
            max2(p.point.max_dimension(), q.point.max_dimension()),
        );
        let at = p.point;
        // NaN refuses: a distance that is not finite is no closed edge
        let close = q.point.distance(at) <= tol;
        if !close {
            return Ok(false);
        }
        let Some(e0) = self.original_edge(original, b, u)? else {
            return Ok(false);
        };
        let ends0: Vec<VertexId> = edge::vertices(original, e0, None)?
            .into_iter()
            .flatten()
            .collect();
        let [a0, b0] = ends0[..] else {
            return Ok(false);
        };
        let (p0, q0) = (original.vertex(a0)?, original.vertex(b0)?);
        let tol0 = max2(
            original.edge(e0)?.tolerance,
            max2(p0.tolerance, q0.tolerance),
        );
        let longer = p0.point.distance(q0.point) > tol0;
        if a0 == b0 || !longer {
            return Ok(false);
        }
        let trimmed = edge::create_trimmed_nurbs_curve(kernel, b, e)?
            .ok_or_else(|| null("edge without NURBS curve"))?;
        if !squeezes_to_its_vertex(&trimmed, tol)? {
            return Ok(false);
        }
        // (#26541 review) squeezed only where an offset face of one of the input edge's
        // faces closes to nothing (`IsDegenerate`, the test `closed_faces` makes once the
        // gaps are closed, where such an edge is taken only on a face that closed or across
        // from one): the rib wall, whose side edges are that short and whose edges along
        // the tops coincide, and the side faces' edges along it. Elsewhere the edge is left
        // as it is, as before (#26099: a notch's short edge beside a moved wall, whose faces
        // all stay, would be refused as an edge closed with no face closed).
        let faces0 = edge::faces(original, e0, None)?;
        let mut closes_a_face = false;
        for g in bp1::faces(b, None)? {
            let mut of_e0 = false;
            for fu in self.faceuse_to_faces.firsts(g) {
                if eu::faceuse_face(original, fu)?.is_some_and(|o| faces0.contains(&o)) {
                    of_e0 = true;
                }
            }
            if of_e0 && closes_to_nothing(kernel, b, g)? {
                closes_a_face = true;
                break;
            }
        }
        if !closes_a_face {
            return Ok(false);
        }
        self.squeeze_closed_edge(
            kernel,
            original,
            b,
            f,
            u,
            e,
            true,
            at,
            None,
            tol,
            notifications,
            closed_edges,
        )
    }

    /// `SplitEdgesAtStepCorners` (fork 7ff0a94, the WR-530 addendum's step walls, local
    /// operations only): every edge of
    /// the offset B-rep that runs past a corner of a step wall (within ten times its
    /// tolerance or the approximation tolerance, and not at its own ends) is split there,
    /// so that each part meets its own neighbour. In a local operation the only cap faces
    /// are step walls.
    ///
    /// Not in the fork: an edge that runs past an end of a segment
    /// [`OffsetExecutive::close_loop_gaps`] added (`gap_ends`) is split there too, after
    /// the walls' corners. Two coplanar faces that touched at one vertex only can meet
    /// along an edge once a face beside the vertex moves (a boss's back face moved in
    /// under a plate whose own back face stood on its plane, touching it at a corner): the
    /// segment closes one face's loop along the other face's edge, which still runs on to
    /// the old vertex, and the edge beside it on the moved face's neighbour ends at the
    /// segment's far end. Split there, each part meets its own neighbour. A gap end is no
    /// split point of an edge where it lies off the edge between its vertices, on its curve
    /// run past a vertex that moved, or where the split takes it for an end of the edge
    /// (along the edge, within that end vertex's tolerance): it is that vertex.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for a refused split; those of the closest point and the split;
    /// [`SolidError::InvalidInput`] for missing topology.
    pub(super) fn split_edges_at_step_corners(
        &mut self,
        kernel: &mut Kernel,
        original: &Brep,
        gap_ends: &[Point3],
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        let mut b = self
            .take_offset_brep()
            .ok_or_else(|| null("no offset B-rep"))?;
        let r =
            self.split_edges_at_step_corners_in(kernel, original, &mut b, gap_ends, notifications);
        self.set_offset_brep(b);
        r
    }

    fn split_edges_at_step_corners_in(
        &mut self,
        kernel: &mut Kernel,
        original: &Brep,
        b: &mut Brep,
        gap_ends: &[Point3],
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        let approx_tol = self.approximation_tol_3d();
        let walls: Vec<FaceId> = self.edge_to_faces.all_seconds();
        let mut corners: Vec<VertexId> = Vec::new();
        for w in walls {
            for v in face4::vertices(b, w, None, false, None)? {
                if !corners.contains(&v) {
                    corners.push(v);
                }
            }
        }
        // each point, and whether it is a gap segment's end
        let mut points: Vec<(Point3, bool)> = Vec::new();
        for v in corners {
            points.push((b.vertex(v)?.point, false));
        }
        points.extend(gap_ends.iter().map(|&p| (p, true)));
        for (p, gap_end) in points {
            let edges: Vec<EdgeId> = bp1::edges(b, None)?;
            for e in edges {
                let tol = 10.0 * max2(b.edge(e)?.tolerance, approx_tol);
                let start = edge::start_vertex(b, e)?.ok_or_else(|| null("edge without vertex"))?;
                let end = edge::end_vertex(b, e)?.ok_or_else(|| null("edge without vertex"))?;
                if b.vertex(start)?.point.distance(p) <= tol
                    || b.vertex(end)?.point.distance(p) <= tol
                {
                    continue;
                }
                let Some(cp) = closest_point(kernel, b, e, p)? else {
                    continue;
                };
                let near = cp.distance <= tol;
                if !near
                    || (gap_end && !between_vertices(kernel, b, e, [start, end], cp.parameter)?)
                {
                    continue;
                }
                let mut stores = NotificationStores {
                    records: &mut *notifications.records,
                    attributes: &mut *notifications.attributes,
                    key_of: notifications.result_key_of,
                };
                let mut state = NotifyState::from_kernel_stores(&mut stores);
                let output = make_vertex_split_edge_with_state(
                    kernel,
                    b,
                    e,
                    cp.parameter,
                    &mut state,
                    notifications.result_curve_ref,
                )?;
                if !output.split && gap_end {
                    // the split takes the gap's end for an end of the edge (along the edge,
                    // within that end vertex's tolerance): it is that vertex, nothing to split
                    continue;
                }
                if !output.split {
                    // kept `tol` from the ends by distance, the point is within an end
                    // vertex's tolerance along the edge: two checks of the kernel's own edge
                    // disagree, a defect
                    return Err(gap_failure(
                        OffsetFailure::SplitAtEdgeEnd {
                            face: None,
                            vertex_tolerance: end_vertex_tolerance(b, e)?,
                        },
                        Site::point(p),
                    ));
                }
                // The old uses now belong to just one piece. Restoring their
                // source would give that piece the whole edge's interval again.
                for &u in &b.edge(e)?.edgeuses {
                    for source in self.edgeuse_to_edgeuses.firsts(u) {
                        if let Some(orig_e) = eu::edge(original, source)? {
                            self.unkeep_original_edge(original, orig_e)?;
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

/// (#1126) The offset face across from `face` that closed `face`'s closed edge with it:
/// the one offset face whose original face is `across`, where it closed the same original
/// `edge` exactly once, across onto `this_orig` (`face`'s original face), and `face` closed it
/// exactly once. Two faces whose originals share two edges, each closing a different one,
/// closed no edge between them. Either face may have closed others: a wall moved back to a
/// corner closes one at each end of the corner where both ends are folded there
/// (tangency-labs/solidcraft#39955), and each of those is matched by itself. `original_of` maps
/// an offset face to its original face.
///
/// # Errors
///
/// Those of `original_of`.
fn closed_back_across(
    closed_edges: &[(FaceId, Option<(EdgeId, FaceId)>)],
    face: FaceId,
    (edge, across): (EdgeId, FaceId),
    this_orig: FaceId,
    original_of: impl Fn(FaceId) -> Result<Option<FaceId>>,
) -> Result<Option<FaceId>> {
    let (mut own, mut back) = (0_usize, Vec::new());
    for &(other, other_across) in closed_edges {
        let Some((_, onto)) = other_across.filter(|&(e, _)| e == edge) else {
            continue;
        };
        if other == face {
            own += 1;
        } else if original_of(other)? == Some(across) {
            back.push((other, onto));
        }
    }
    let [(other, onto)] = back[..] else {
        return Ok(None);
    };
    Ok((own == 1 && onto == this_orig).then_some(other))
}

/// Whether offset face `f` closed to nothing: `IsDegenerate`, or (not upstream) a flat face that
/// `IsDegenerate` finds so with its edges' tolerances read as [`contact_reach`] reads them, the
/// smallest for the whole face: every edge that short (#32548), or the two sides of a strip that
/// close together (#33059). Read sharply, a face exactly as wide as the tolerance closed or
/// stayed by the last digits of its place, and one that stayed could fail the body's check, which
/// measures its own copies of the sides.
///
/// # Errors
///
/// Those of `IsDegenerate` and of the edge queries.
fn closes_to_nothing(kernel: &Kernel, b: &mut Brep, f: FaceId) -> Result<bool> {
    if face3::is_degenerate(kernel, b, f, false, None)? {
        return Ok(true);
    }
    let flat = b
        .face(f)?
        .surface
        .as_ref()
        .is_some_and(|s| matches!(s.kind(), SurfaceKind::Plane(_)));
    if !flat {
        return Ok(false);
    }
    let mut zone: Option<f64> = None;
    for e in face4::edges(b, f, None, false, None)? {
        let Some(v) = edge::start_vertex(b, e)? else {
            return Ok(false);
        };
        let reach = contact_reach(b.edge(e)?.tolerance, b.vertex(v)?.point.max_dimension());
        zone = Some(zone.map_or(reach, |least| least.min(reach)));
    }
    let Some(zone) = zone else {
        return Ok(false);
    };
    face3::is_degenerate(kernel, b, f, false, Some(zone))
}

/// Not upstream (#33059): the faces left round offset face `strip`, which closed to nothing
/// with its two short sides squeezed out (`next_to`: [`OffsetExecutive::faces_next_to`]), are
/// made to meet on its middle line. Its two long sides stand up to the tolerance apart, and each neighbour ends
/// at its own side: left there, the ridge they become is one neighbour's side, and lies the
/// whole width off the other one, and each end wall's corner is at either side by the order the
/// sides closed. The ridge's tolerance then grew past its length on a strip as short as
/// 0.0000149, and two end walls' corners on opposite sides were glued along the ridge. On the
/// middle line every neighbour is at most half the width off, inside the tolerance.
///
/// Every edge of those faces along one of the strip's sides becomes the middle line, and every
/// vertex of theirs at one of its corners the middle line's end there: at a side or a corner is within a quarter of the
/// width there, as the stitch reads a vertex standing on another. Nothing is done where the two
/// sides are one to rounding ([`contact_reach`]), where either is curved, or where the face has
/// other sides left.
///
/// # Errors
///
/// Those of the topology queries, the curve queries and the curve's setting.
fn centre_closed_strip(
    kernel: &mut Kernel,
    b: &mut Brep,
    strip: FaceId,
    next_to: &[FaceId],
    notifications: &mut OffsetNotifications<'_>,
) -> Result<()> {
    let sides = face4::edges(b, strip, None, false, None)?;
    let [one, other] = sides[..] else {
        return Ok(());
    };
    let (Some([a0, a1]), Some([c0, c1])) = (
        straight_ends(kernel, b, one)?,
        straight_ends(kernel, b, other)?,
    ) else {
        return Ok(());
    };
    // the other side's ends in the order of this one's
    let [c0, c1] = if (a1 - a0).dot(c1 - c0) < 0.0 {
        [c1, c0]
    } else {
        [c0, c1]
    };
    let ends = [
        (a0, c0, a0 + (c0 - a0) * 0.5),
        (a1, c1, a1 + (c1 - a1) * 0.5),
    ];
    let size = [a0, a1, c0, c1]
        .iter()
        .fold(0.0, |most, p| max2(most, p.max_dimension()));
    let one_to_rounding = ends
        .iter()
        .all(|(a, c, _)| a.distance(*c) <= contact_reach(0.0, size));
    if one_to_rounding {
        return Ok(());
    }
    move_to_middle_line(kernel, b, next_to, &ends, size, notifications)
}

/// The moves of [`centre_closed_strip`] in `faces`: `ends` holds, at each end of the strip, its
/// two corners and the middle line's end, and `size` is the largest coordinate among them.
///
/// # Errors
///
/// Those of the topology queries, the curve queries and the setting of the curve and the vertex.
fn move_to_middle_line(
    kernel: &mut Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    ends: &[(Point3, Point3, Point3); 2],
    size: f64,
    notifications: &mut OffsetNotifications<'_>,
) -> Result<()> {
    let middle = |p: Point3| {
        ends.iter()
            .find(|(a, c, _)| p.distance(*a).min(p.distance(*c)) < a.distance(*c) / 4.0)
            .map(|&(_, _, mid)| mid)
    };
    for &f in faces {
        for e in face4::edges(b, f, None, false, None)? {
            let Some([start, end]) = straight_ends(kernel, b, e)? else {
                continue;
            };
            let (Some(from), Some(to)) = (middle(start), middle(end)) else {
                continue;
            };
            if from.distance(to) <= EFF_ZERO {
                continue;
            }
            let line = BSplineCurve::create_line_segment(3, from, to)?;
            let ivl = line.natural_interval();
            set_edge_curve(kernel, b, e, line, notifications)?;
            edge::set_interval(b, e, &ivl)?;
        }
        for v in face4::vertices(b, f, None, false, None)? {
            let at = b.vertex(v)?.point;
            if let Some(mid) = middle(at) {
                let key_of = notifications.result_key_of;
                crate::topology::vertex::set_point(
                    b,
                    v,
                    mid,
                    &mut *notifications.records,
                    &mut *notifications.attributes,
                    None,
                    key_of(EntityRef::Vertex(v)),
                    &|vu| key_of(EntityRef::Vertexuse(vu)),
                )?;
                // a check holds an edge's end within half the vertex's tolerance: the end
                // walls' edges still end at the strip's corners
                let holds = 2.0 * contact_reach(at.distance(mid), size);
                crate::topology::vertex::set_tolerance(b, v, holds, true, true)?;
            }
        }
    }
    Ok(())
}

/// The ends of edge `e`'s curve over its interval, `None` where it is not straight to rounding
/// or has no curve.
///
/// # Errors
///
/// Those of the topology and the curve queries.
fn straight_ends(kernel: &Kernel, b: &Brep, e: EdgeId) -> Result<Option<[Point3; 2]>> {
    let Some(trimmed) = edge::create_trimmed_nurbs_curve(kernel, b, e)? else {
        return Ok(None);
    };
    let ivl = trimmed.natural_interval();
    let start = trimmed.evaluate_point(kernel, ivl.min())?;
    let end = trimmed.evaluate_point(kernel, ivl.max())?;
    let size = max2(start.max_dimension(), end.max_dimension());
    let straight = squeezes_to_its_vertex(&trimmed, contact_reach(EFF_ZERO, size))?;
    Ok(straight.then_some([start, end]))
}

/// (#1126) Whether an edge on `curve` whose two vertices met at a gap may be squeezed into
/// that point: only a straight one. Its curve keeps its old ends (the vertices moved, not
/// the curve), and a straight edge between two vertices at one point is that point, where a
/// curved one whose ends meet can still bound the face. Certified over the whole curve (its
/// control points within `tol` of one line, so the curve is), not at samples, between which
/// a curve can bend.
///
/// # Errors
///
/// Those of the control polygon query.
fn squeezes_to_its_vertex(curve: &Curve, tol: f64) -> Result<bool> {
    crate::topology::brep::trim_extend::is_straight(curve, tol)
}

/// Whether `parameter` on edge `e`'s curve lies strictly between the parameters of its
/// vertices `ends` (each its nearest point on the curve over the edge's interval). An edge
/// the offset left with its curve running past a vertex that moved can pass through a point
/// beyond that vertex: the point is then off the edge, though on its curve.
///
/// # Errors
///
/// Those of the closest point solves; [`SolidError::InvalidInput`] for a vertex the curve
/// has no nearest point to.
fn between_vertices(
    kernel: &Kernel,
    b: &Brep,
    e: EdgeId,
    ends: [VertexId; 2],
    parameter: f64,
) -> Result<bool> {
    let mut at = [0.0; 2];
    for (slot, v) in at.iter_mut().zip(ends) {
        let cp = closest_point(kernel, b, e, b.vertex(v)?.point)?
            .ok_or_else(|| null("an edge's vertex has no nearest point on its curve"))?;
        *slot = cp.parameter;
    }
    let [s, t] = at;
    Ok(s.min(t) < parameter && parameter < s.max(t))
}

/// The point where three planes `(point, normal)` meet; `None` where two are parallel.
fn three_planes(planes: [(Point3, Vec3); 3]) -> Option<Point3> {
    let [(p1, n1), (p2, n2), (p3, n3)] = planes;
    let det = n1.dot(n2.cross(n3));
    if det.abs() < EFF_ZERO {
        return None;
    }
    let sum = n2.cross(n3) * n1.dot(p1) + n3.cross(n1) * n2.dot(p2) + n1.cross(n2) * n3.dot(p3);
    Some(sum * (1.0 / det))
}

/// [`three_planes`] where the planes as they are stored fix the point within `tol`; `None` where
/// they do not, as where two of them are one plane but for the rounding of their coordinates.
///
/// The point is `Σ (n_j × n_k) (n_i · p_i) / det`. A stored plane lies across its normal only
/// to the rounding of the coordinates the normal reads, `u |n_i|·|p_i|` (componentwise) for
/// its point and again for its normal, and `n_i · p_i` is rounded by `γ_3` of that (Higham's
/// dot-product bound, `docs/definitions-and-certificates.md` §4.4). So the sum is known to a
/// few `u S`, `S = Σ |n_i|·|p_i|`. `det` is rounded too, by a few `u` for unit normals, which
/// moves the point `x` by that share of itself however near the origin the planes are stored:
/// a few `u R`, `R = |x| + |y| + |z|`. Both are divided by `det`. 64 roundings of `S + R` are
/// allowed for, as the plane check of a flat patch allows them (`PlanarTensor::of`): the point
/// is taken where `64 ε (S + R) ≤ tol |det|`.
///
/// `three_planes` alone asks `|det| ≥ 1e-12`, whatever the coordinates. Two pieces of one flat
/// face 12 m from the origin have normals 1e-12 to 6e-12 apart, the rounding of coordinates
/// near 8000 over an extent of a few mm, and with a face across them `det` is that small:
/// their point is known to about `ε (S + R) / det`, a millimetre and more.
fn three_planes_within(planes: [(Point3, Vec3); 3], tol: f64) -> Option<Point3> {
    let [(_, n1), (_, n2), (_, n3)] = planes;
    let det = n1.dot(n2.cross(n3));
    let read = |(p, n): (Point3, Vec3)| {
        n.x.abs() * p.x.abs() + n.y.abs() * p.y.abs() + n.z.abs() * p.z.abs()
    };
    let scale: f64 = planes.into_iter().map(read).sum();
    let point = three_planes(planes)?;
    let reach = point.x.abs() + point.y.abs() + point.z.abs();
    // (a value that is not a number fixes no point)
    (64.0 * f64::EPSILON * (scale + reach) <= tol * det.abs()).then_some(point)
}

/// An edge at a corner of four faces, as [`corner_edges`] reads it.
struct CornerEdge {
    /// Its two faces, as places in the corner's list of faces.
    of: [usize; 2],
    /// The unit direction it leaves the corner in, negated where the loop of its first face, seen
    /// from outside the body, runs into the corner on it.
    along: Vec3,
}

impl CornerEdge {
    /// Whether the edge is convex where its faces' normals out of the body are `normals` (one for
    /// each of the corner's faces); `None` where they lie within the angle of this `sine`, as at
    /// two tangent faces.
    fn convex(&self, normals: &[Vec3; 4], sine: f64) -> Option<bool> {
        let [first, second] = self.of;
        let across = normals.get(first)?.cross(*normals.get(second)?);
        (across.length() > sine).then(|| across.dot(self.along) > 0.0)
    }
}

/// The `edges` at the corner `v0` of `original` with their places in `faces`, and for each of the
/// `faces` the sign that turns its surface's normal out of the body. `None` where a face has no
/// use outside, or an edge no direction there.
///
/// # Errors
///
/// Those of the topology queries and the evaluations.
fn corner_edges(
    kernel: &Kernel,
    original: &Brep,
    v0: VertexId,
    edges: &[EdgeId],
    faces: &[FaceId],
) -> Result<Option<(Vec<CornerEdge>, Vec<f64>)>> {
    let mut outside = Vec::new();
    let mut signs = Vec::new();
    for &f in faces {
        let Some(fu) = face2::outer_faceuse(original, f)? else {
            return Ok(None);
        };
        outside.push(fu);
        signs.push(match original.faceuse(fu)?.orientation {
            OrientType::Opposite => -1.0,
            _ => 1.0,
        });
    }
    let mut read = Vec::new();
    for &e in edges {
        let Some(leaving) = edge_turn::leaving(kernel, original, e, v0)? else {
            return Ok(None);
        };
        let at = |f: FaceId| faces.iter().position(|&g| g == f);
        let [f1, f2] = edge::faces(original, e, None)?[..] else {
            return Ok(None);
        };
        let (Some(first), Some(second)) = (at(f1), at(f2)) else {
            return Ok(None);
        };
        let mut along = None;
        for u in edge::edgeuses(original, e, None, None)? {
            if eu::faceuse(original, u)?.as_ref() == outside.get(first) {
                along = Some(if edgeuse_vertex(original, u)? == v0 {
                    leaving
                } else {
                    leaving * -1.0
                });
            }
        }
        let Some(along) = along else {
            return Ok(None);
        };
        read.push(CornerEdge {
            of: [first, second],
            along,
        });
    }
    Ok(Some((read, signs)))
}

/// On which side of the face `other` a corner of the other three faces' offsets lies, `true`
/// inside: where the four offsets meet in two such corners and an edge between them, given
/// which of the corner's `edges` are `convex` there (`None` between tangent faces, which tells
/// neither way).
///
/// The offset near the corner is made of the four faces' inner sides, two that share a convex
/// edge by what is in both and two that share a concave one by what is in either:
///
/// - all edges convex, `A and B and C and D`: three faces meet on it inside the fourth;
/// - one edge concave, `(A or B) and C and D`: `A`, `C` and `D` meet on it where they are outside
///   `B`, which takes over from `A` there, and `A`, `B` and `C` inside `D`;
/// - the same with inside and outside exchanged where all are concave, or all but one.
///
/// `None` with two of each, where the four faces' sides do not say how the corner opens.
fn side_of_other(edges: &[CornerEdge], convex: &[Option<bool>], other: usize) -> Option<bool> {
    let count = |which: bool| convex.iter().filter(|&&c| c == Some(which)).count();
    let (most, odd) = match (count(true), count(false)) {
        (_, 0) | (2.., 1) => (true, false),
        (0, _) | (1, 2..) => (false, true),
        _ => return None,
    };
    let at_odd = edges
        .iter()
        .zip(convex)
        .any(|(e, &c)| c == Some(odd) && e.of.contains(&other));
    Some(if at_odd { odd } else { most })
}

/// Two walls that meet along a crease at a corner of four faces, each of them two faces that run
/// on smoothly into one another across an edge there (an oval's side of tangent arcs, extruded on
/// one side of a rim and lofted on the other). Faces and edges are places in the corner's lists.
struct SmoothWalls {
    /// Each wall's two faces: the first of each share a rim edge, and so do the second.
    across: [[usize; 2]; 2],
    /// The smooth edge in each wall.
    seams: [usize; 2],
    /// The rim's two edges: between the walls' first faces, and between their second.
    rims: [usize; 2],
}

impl SmoothWalls {
    /// The smooth walls of the corner whose edges lie between `pairs` of its `faces`, which have
    /// the unit `normals` out of the body there; `None` where it is no such corner. Two normals
    /// within the angle of this `sine` are one.
    fn at(pairs: &[[FaceId; 2]], faces: &[FaceId], normals: &[Vec3; 4], sine: f64) -> Option<Self> {
        let place = |f: FaceId| faces.iter().position(|&g| g == f);
        let mut smooth = Vec::new();
        let mut creased = Vec::new();
        for (e, &[f, g]) in pairs.iter().enumerate() {
            let of = [place(f)?, place(g)?];
            let (n, m) = (*normals.get(of[0])?, *normals.get(of[1])?);
            if n.dot(m) > 0.0 && n.cross(m).length() <= sine {
                smooth.push((e, of));
            } else {
                creased.push((e, of));
            }
        }
        let ([(first, [a, b]), (second, [c, d])], [_, _]) = (&smooth[..], &creased[..]) else {
            return None;
        };
        let rim = |x: usize, y: usize| {
            creased
                .iter()
                .find(|(_, of)| *of == [x, y] || *of == [y, x])
                .map(|&(e, _)| e)
        };
        let (across, rims) = match (rim(*a, *c), rim(*b, *d), rim(*a, *d), rim(*b, *c)) {
            (Some(r), Some(s), ..) => ([[*a, *b], [*c, *d]], [r, s]),
            (.., Some(r), Some(s)) => ([[*a, *b], [*d, *c]], [r, s]),
            _ => return None,
        };
        Some(Self {
            across,
            seams: [*first, *second],
            rims,
        })
    }
}

/// How a corner of the original splits in the offset (see
/// [`OffsetExecutive::split_corner_vertices`]): the edges on face `b` end where `a`,
/// `b` and `c` meet (`t_b`), the others where `c`, `d` and `a` meet (`t_d`).
struct CornerSplit {
    b: FaceId,
    t_b: Point3,
    t_d: Point3,
}

/// The split of the original's vertex `v0` (see
/// [`OffsetExecutive::split_corner_vertices`]), `None` where `v0` is no convex corner
/// of four plane faces, its four offset planes still meet in one point (to `tol`), or they do
/// not fix the two points of a split within `tol`.
fn corner_split(
    original: &Brep,
    b: &Brep,
    v0: VertexId,
    sheet_of: &BTreeMap<FaceId, FaceId>,
    tol: f64,
) -> Result<Option<CornerSplit>> {
    let mut edges = crate::topology::vertex::edges(original, v0, None)?;
    edges.sort_unstable();
    edges.dedup();
    if edges.len() != 4 {
        return Ok(None);
    }
    let p0 = original.vertex(v0)?.point;
    let mut faces: Vec<FaceId> = Vec::new();
    let mut dirs: Vec<Vec3> = Vec::new();
    let mut pairs: Vec<[FaceId; 2]> = Vec::new();
    for &e in &edges {
        let Some(other) = edge::other_vertex(original, e, Some(v0))? else {
            return Ok(None);
        };
        let Ok(dir) = (original.vertex(other)?.point - p0).unitize() else {
            return Ok(None);
        };
        let [f1, f2] = edge::faces(original, e, None)?[..] else {
            return Ok(None);
        };
        if f1 == f2 {
            return Ok(None);
        }
        for f in [f1, f2] {
            if !faces.contains(&f) {
                faces.push(f);
            }
        }
        dirs.push(dir);
        pairs.push([f1, f2]);
    }
    if faces.len() != 4 {
        return Ok(None);
    }
    // the offset planes, each normal turned out of the corner (the edges run into it)
    let inward = dirs
        .iter()
        .fold(Vec3::new(0.0, 0.0, 0.0), |sum, &d| sum + d);
    let mut planes: Vec<(Point3, Vec3)> = Vec::new();
    for f in &faces {
        let Some(sheet) = sheet_of.get(f) else {
            return Ok(None);
        };
        let Some(surface) = b.face(*sheet)?.surface.as_ref() else {
            return Ok(None);
        };
        let SurfaceKind::Plane(plane) = surface.kind() else {
            return Ok(None);
        };
        let (point, normal, _) = plane.is_planar();
        let side = normal.dot(inward);
        if side.abs() < EFF_ZERO {
            return Ok(None);
        }
        planes.push((point, if side > 0.0 { normal * -1.0 } else { normal }));
    }
    // a convex corner: every edge runs inside every face's plane
    if dirs
        .iter()
        .any(|&d| planes.iter().any(|&(_, n)| n.dot(d) > EFF_ZERO_SQRT))
    {
        return Ok(None);
    }
    // `a` and `c` across the corner (no edge between them), both ends inside the fourth
    // face
    let inside = |p: Point3, (at, n): (Point3, Vec3)| n.dot(p - at) < -tol;
    for (a, c, bb, d) in [
        (0, 1, 2, 3),
        (0, 2, 1, 3),
        (0, 3, 1, 2),
        (1, 2, 0, 3),
        (1, 3, 0, 2),
        (2, 3, 0, 1),
    ] {
        let (Some(&fa), Some(&fb), Some(&fc)) = (faces.get(a), faces.get(bb), faces.get(c)) else {
            return Ok(None);
        };
        let (Some(&pa), Some(&pb), Some(&pc), Some(&pd)) =
            (planes.get(a), planes.get(bb), planes.get(c), planes.get(d))
        else {
            return Ok(None);
        };
        if pairs.iter().any(|p| p.contains(&fa) && p.contains(&fc)) {
            continue;
        }
        // (each point where its three planes fix it within `tol`: two of a corner's faces can be
        // pieces of one flat face, whose planes meet a third in no point that is known)
        let (Some(t_b), Some(t_d)) = (
            three_planes_within([pa, pb, pc], tol),
            three_planes_within([pc, pd, pa], tol),
        ) else {
            continue;
        };
        if inside(t_b, pd) && inside(t_d, pb) {
            return Ok(Some(CornerSplit { b: fb, t_b, t_d }));
        }
    }
    Ok(None)
}

/// (#1126) An edge of the original whose offset ends cross (see
/// [`OffsetExecutive::split_corner_vertices`]): the edge between `wall` and the face
/// across it, whose end vertices `ends` each join exactly one more face. Its offset
/// vanishes: the wall's offset ends in `p` (where it meets the offsets of those two
/// faces), the face across's in `q`, and the two faces meet along `p`-`q`.
struct EdgeFlip {
    ends: [VertexId; 2],
    wall: FaceId,
    p: Point3,
    q: Point3,
}

/// (#31521) A corner of the original where a cone between two plane faces it is tangent to
/// (`a` and `b`, along its two rulings) ends on a plane floor, in an arc or in its apex, and
/// whose offset's apex lies on the near side of the floor's offset (see
/// [`cone_mitre`]): the offset's cone ends in its apex `p`, its arc gone, and past it the
/// offsets of `a` and `b` meet in a straight mitre from `p` to the floor's corner `m`.
struct ConeMitre {
    floor: FaceId,
    /// The arc between the cone and the floor, with its two ends; `None` where the cone ends
    /// in its apex, the corner's one vertex `ends[0] == ends[1]`.
    arc: Option<EdgeId>,
    ends: [VertexId; 2],
    m: Point3,
    p: Point3,
}

/// The mitre at cone face `cone` of the original (see [`ConeMitre`]), `None` where `cone` is
/// no such corner or its offset still meets the floor's, to `tol`.
///
/// Proved on the surfaces: the offset cone's apex lies on the offset planes of `a` and `b`
/// (to `tol`), and on the side of the floor's offset plane on which the cone's far edge lies
/// of the floor, farther than `tol`. The cone's kept part runs from its apex to that far side
/// and so does not reach the floor.
fn cone_mitre(
    kernel: &Kernel,
    original: &Brep,
    b: &Brep,
    cone: FaceId,
    sheet_of: &BTreeMap<FaceId, FaceId>,
    tol: f64,
) -> Result<Option<ConeMitre>> {
    let apex_of = |brep: &Brep, f: FaceId| -> Result<Option<Point3>> {
        let Some(SurfaceKind::Cone(c)) = brep.face(f)?.surface.as_ref().map(Surface::kind) else {
            return Ok(None);
        };
        let apex = c.apex(kernel)?;
        Ok((!apex.is_cylinder).then_some(apex.point))
    };
    let plane_of = |brep: &Brep, f: FaceId| -> Result<Option<(Point3, Vec3)>> {
        Ok(match brep.face(f)?.surface.as_ref().map(Surface::kind) {
            Some(SurfaceKind::Plane(plane)) => {
                let (point, normal, _) = plane.is_planar();
                Some((point, normal))
            }
            _ => None,
        })
    };
    let across = |e: EdgeId| -> Result<Option<FaceId>> {
        Ok(match edge::faces(original, e, None)?[..] {
            [f, g] if f == cone && g != cone => Some(g),
            [g, f] if f == cone && g != cone => Some(g),
            _ => None,
        })
    };
    let height = |x: Point3, (at, n): (Point3, Vec3)| n.dot(x - at);
    let Some(&sheet) = sheet_of.get(&cone) else {
        return Ok(None);
    };
    let (Some(apex), Some(p)) = (apex_of(original, cone)?, apex_of(b, sheet)?) else {
        return Ok(None);
    };
    // the rulings: the edges onto planes through the apex, with their ends near and far
    let mut rulings: Vec<(FaceId, VertexId, VertexId)> = Vec::new();
    let edges = face4::edges(original, cone, None, false, None)?;
    for &e in &edges {
        let Some(side) = across(e)? else {
            continue;
        };
        let (Some(v), Some(w)) = (
            edge::start_vertex(original, e)?,
            edge::end_vertex(original, e)?,
        ) else {
            continue;
        };
        if !plane_of(original, side)?.is_some_and(|f| height(apex, f).abs() <= tol) {
            continue;
        }
        let [dv, dw] = [v, w].map(|v| original.vertex(v).map(|v| v.point.distance(apex)));
        rulings.push(if dv? <= dw? {
            (side, v, w)
        } else {
            (side, w, v)
        });
    }
    let [(side_a, near_a, far), (side_b, near_b, _)] = rulings[..] else {
        return Ok(None);
    };
    // the floor, across the arc between the rulings' near ends, or the fourth face there
    let arc = if near_a == near_b {
        None
    } else {
        let between = edges.iter().copied().find(|&e| {
            let ends = (
                edge::start_vertex(original, e),
                edge::end_vertex(original, e),
            );
            matches!(ends, (Ok(Some(v)), Ok(Some(w)))
                if (v, w) == (near_a, near_b) || (w, v) == (near_a, near_b))
        });
        let Some(arc) = between else {
            return Ok(None);
        };
        Some(arc)
    };
    let mut faces: BTreeSet<FaceId> = BTreeSet::new();
    for v in [near_a, near_b] {
        let mut at = crate::topology::vertex::edges(original, v, None)?;
        at.sort_unstable();
        at.dedup();
        if at.len() != if arc.is_some() { 3 } else { 4 } {
            return Ok(None);
        }
        for e in at {
            faces.extend(edge::faces(original, e, None)?);
        }
    }
    faces.retain(|f| ![cone, side_a, side_b].contains(f));
    let mut rest = faces.into_iter();
    let (Some(floor), None) = (rest.next(), rest.next()) else {
        return Ok(None);
    };
    let Some(below) = plane_of(original, floor)? else {
        return Ok(None);
    };
    let mut planes = Vec::with_capacity(3);
    for f in [floor, side_a, side_b] {
        let plane = match sheet_of.get(&f) {
            Some(&sheet) => plane_of(b, sheet)?,
            None => None,
        };
        let Some(plane) = plane else {
            return Ok(None);
        };
        planes.push(plane);
    }
    let [floor_plane, a, c] = planes[..] else {
        return Ok(None);
    };
    let side = height(original.vertex(far)?.point, below);
    if side.abs() <= tol
        || height(p, floor_plane) * side.signum() <= tol
        || height(p, a).abs() > tol
        || height(p, c).abs() > tol
    {
        return Ok(None);
    }
    Ok(three_planes([floor_plane, a, c]).map(|m| ConeMitre {
        floor,
        arc,
        ends: [near_a, near_b],
        m,
        p,
    }))
}

/// The flip of the original's edge `e0` (see [`EdgeFlip`]), `None` where `e0` is not an
/// edge between two plane faces whose two end vertices each join one more plane face,
/// or its offset ends do not cross by more than `tol` (ends that meet are the closed
/// edge `close_loop_gap` squeezes).
fn edge_flip(
    original: &Brep,
    b: &Brep,
    e0: EdgeId,
    sheet_of: &BTreeMap<FaceId, FaceId>,
    tol: f64,
) -> Result<Option<EdgeFlip>> {
    let [fw, fb] = edge::faces(original, e0, None)?[..] else {
        return Ok(None);
    };
    if fw == fb {
        return Ok(None);
    }
    let (Some(v1), Some(v2)) = (
        edge::start_vertex(original, e0)?,
        edge::end_vertex(original, e0)?,
    ) else {
        return Ok(None);
    };
    if v1 == v2 {
        return Ok(None);
    }
    let plane_of = |f: FaceId| -> Result<Option<(Point3, Vec3)>> {
        let Some(sheet) = sheet_of.get(&f) else {
            return Ok(None);
        };
        let Some(surface) = b.face(*sheet)?.surface.as_ref() else {
            return Ok(None);
        };
        let SurfaceKind::Plane(plane) = surface.kind() else {
            return Ok(None);
        };
        let (point, normal, _) = plane.is_planar();
        Ok(Some((point, normal)))
    };
    // the one more face at an end where exactly three edges meet
    let third = |v: VertexId| -> Result<Option<FaceId>> {
        let mut edges = crate::topology::vertex::edges(original, v, None)?;
        edges.sort_unstable();
        edges.dedup();
        if edges.len() != 3 {
            return Ok(None);
        }
        let mut others: Vec<FaceId> = Vec::new();
        for e in edges {
            for f in edge::faces(original, e, None)? {
                if f != fw && f != fb && !others.contains(&f) {
                    others.push(f);
                }
            }
        }
        Ok(match others[..] {
            [s] => Some(s),
            _ => None,
        })
    };
    let (Some(s1), Some(s2)) = (third(v1)?, third(v2)?) else {
        return Ok(None);
    };
    if s1 == s2 {
        return Ok(None);
    }
    let (Some(w), Some(a), Some(n1), Some(n2)) =
        (plane_of(fw)?, plane_of(fb)?, plane_of(s1)?, plane_of(s2)?)
    else {
        return Ok(None);
    };
    let (Some(p1), Some(p2), Some(p), Some(q)) = (
        three_planes([w, a, n1]),
        three_planes([w, a, n2]),
        three_planes([w, n1, n2]),
        three_planes([a, n1, n2]),
    ) else {
        return Ok(None);
    };
    let Ok(d) = (original.vertex(v2)?.point - original.vertex(v1)?.point).unitize() else {
        return Ok(None);
    };
    if (p2 - p1).dot(d) >= -tol {
        return Ok(None);
    }
    Ok(Some(EdgeFlip {
        ends: [v1, v2],
        wall: fw,
        p,
        q,
    }))
}

/// The vertex the original's edges `e1` and `e2` share (one only).
fn common_vertex(original: &Brep, e1: EdgeId, e2: EdgeId) -> Result<Option<VertexId>> {
    let ends = |e| -> Result<[Option<VertexId>; 2]> {
        Ok([
            edge::start_vertex(original, e)?,
            edge::end_vertex(original, e)?,
        ])
    };
    let (a, c) = (ends(e1)?, ends(e2)?);
    let shared: Vec<VertexId> = a
        .iter()
        .flatten()
        .copied()
        .filter(|v| c.contains(&Some(*v)))
        .collect();
    Ok(match shared[..] {
        [v] => Some(v),
        _ => None,
    })
}

/// The ends of the straight edge `e` (its start and end), `None` where it is not
/// straight or closed.
fn straight_edge_ends(
    kernel: &mut Kernel,
    b: &mut Brep,
    e: EdgeId,
    tol: f64,
) -> Result<Option<(Point3, Point3)>> {
    if edge::start_vertex(b, e)? == edge::end_vertex(b, e)? {
        return Ok(None);
    }
    let Some(trimmed) = edge::create_trimmed_nurbs_curve(kernel, b, e)? else {
        return Ok(None);
    };
    let CurveKind::BSpline(curve) = trimmed.kind() else {
        return Ok(None);
    };
    if curve.is_line(5, tol)?.is_none() {
        return Ok(None);
    }
    let ivl = curve.natural_interval();
    Ok(Some((
        curve.evaluate_point(ivl.min())?,
        curve.evaluate_point(ivl.max())?,
    )))
}

/// Whether the straight `chord` (a gap's bridge from the vertex to the gap's end) lies on
/// `ext` (the face's extended surface, its parameters `ext_domain`) within `tol` over its
/// whole length. Three points of it, at its quarters, are dropped onto the surface first:
/// one farther than `tol` rules the chord out. They cannot rule it in, since a surface can
/// meet the chord at its ends and at every probe and leave it between them; the chord is on
/// the surface only where a proved bound on its distance from it over the whole chord,
/// every rounding counted, is within `tol` (`curve_surface_gap_bound_within`; on a plane the
/// chord's control points bound it at once, so a chord on a plane stays straight). `false`
/// where the bound is not proved. `exact_offset` (a thickened sheet, #29124) bounds an offset
/// surface through its base's exact net.
///
/// # Errors
///
/// Those of the probes' solves; the bound's unported and cancelled statuses.
fn chord_on_surface(
    kernel: &Kernel,
    ext: &Surface,
    ext_domain: &Extent2d,
    chord: &BSplineCurve,
    tol: f64,
    exact_offset: bool,
) -> Result<bool> {
    let ivl = chord.natural_interval();
    for ii in 1..4 {
        let pnt = chord.evaluate_point(ivl.evaluate(f64::from(ii) / 4.0))?;
        let sols = global_point_solve_starts(
            kernel,
            ext,
            ext_domain,
            SolverOperation::Minimize,
            pnt,
            tol,
            SolutionRequested::Single,
        )?;
        if !sols.first().is_some_and(|s| s.solution_value <= tol) {
            return Ok(false);
        }
    }
    let bound = crate::query::curve_surface_gap::curve_surface_gap_bound_within(
        kernel,
        ext,
        ext_domain,
        chord,
        [ivl.min(), ivl.max()],
        CHORD_BOUND_FLOOR * tol,
        [tol, tol],
        exact_offset,
    )?;
    Ok(bound.is_some_and(|g| g <= tol))
}

/// The largest distance from `ext` (its parameters `ext_domain`) of the three points at the
/// quarters of `chord`, each from its nearest point found; `None` where one has none.
///
/// # Errors
///
/// Those of the evaluations and the solves.
fn farthest_quarter(
    kernel: &Kernel,
    ext: &Surface,
    ext_domain: &Extent2d,
    chord: &BSplineCurve,
    tol: f64,
) -> Result<Option<f64>> {
    let ivl = chord.natural_interval();
    let mut farthest = 0.0_f64;
    for quarter in [0.25, 0.5, 0.75] {
        let point = chord.evaluate_point(ivl.evaluate(quarter))?;
        let nearest = global_point_solve_starts(
            kernel,
            ext,
            ext_domain,
            SolverOperation::Minimize,
            point,
            tol,
            SolutionRequested::Single,
        )?;
        let Some(nearest) = nearest.first() else {
            return Ok(None);
        };
        farthest = farthest.max(nearest.solution_value);
    }
    Ok(farthest.is_finite().then_some(farthest))
}

/// Whether intersection error `e` is the typed empty result
/// (`IntersectFailure::NoIntersection`: the surfaces were intersected and have no section),
/// not a failure to intersect them.
pub(super) fn is_no_section(e: &SolidError) -> bool {
    e.intersect_failure() == Some(&IntersectFailure::NoIntersection)
}

/// `section_bridge`'s pick among the sections `curves` of a face's surface by a plane
/// (#21215): the one piece between `ends` that the plane holds. A candidate is an open
/// B-spline section with both ends within `tol` of it at distinct parameters; its piece
/// between them, run from the first end to the second, is held where its control polygon
/// lies within `tol` of the plane (`off`, the distance from it), which bounds the piece
/// there. A candidate the plane does not hold is passed over wherever it comes; two held
/// pieces leave the bridge ambiguous ([`Held::Two`]).
///
/// # Errors
///
/// Those of the evaluations, the closest point solves, the trim and the reversal.
fn held_section(
    kernel: &Kernel,
    curves: &[Curve],
    [from, to]: [Point3; 2],
    off: &dyn Fn(Point3) -> f64,
    tol: f64,
) -> Result<Held> {
    let mut found: Option<BSplineCurve> = None;
    for c in curves {
        let CurveKind::BSpline(section) = c.kind() else {
            continue;
        };
        let ivl = section.natural_interval();
        if section
            .evaluate_point(ivl.min())?
            .distance(section.evaluate_point(ivl.max())?)
            <= tol
        {
            // a closed section has two ways between the ends
            continue;
        }
        let (Some((t0, d0)), Some((t1, d1))) = (
            closest_on(kernel, section, &ivl, from, tol)?,
            closest_on(kernel, section, &ivl, to, tol)?,
        ) else {
            continue;
        };
        if d0 > tol || d1 > tol || (t1 - t0).abs() <= EFF_ZERO * (1.0 + ivl.max_dimension()) {
            continue;
        }
        let mut piece = section.clone();
        let mut keep = Extent1d::from_min_max(t0.min(t1), t0.max(t1));
        piece.trim(kernel, &mut keep, TrimMode::Notify)?;
        if t0 > t1 {
            let whole = piece.natural_interval();
            piece.reverse_parameterization(&whole)?;
        }
        let (polygon, _) = piece.control_polygon()?;
        if polygon.iter().any(|&p| off(p) > tol) {
            continue;
        }
        if found.is_some() {
            // two held pieces through both ends: none is the bridge
            return Ok(Held::Two);
        }
        found = Some(piece);
    }
    Ok(found.map_or(Held::None, Held::One))
}

/// What [`held_section`] found among a plane's sections.
#[derive(Debug)]
enum Held {
    /// No piece between the ends that the plane holds.
    None,
    /// The one held piece, from the first end to the second.
    One(BSplineCurve),
    /// Two held pieces or more: the bridge is ambiguous.
    Two,
}

/// The parameter to split the joined `curve` at near `param`, the nearest point of `joint`
/// on it: the knot there where the curve is only continuous (a joint of two curves meeting
/// at an angle) and whose point is within `tol` of `joint`, else `param`. A split beside the
/// knot would leave the kink inside one piece.
///
/// # Errors
///
/// Those of the knot query and the evaluation.
fn kink_at(curve: &BSplineCurve, param: f64, joint: Point3, tol: f64) -> Result<f64> {
    let degree = curve.degree()?;
    let (knots, multiplicities) = curve.knots(None)?;
    let mut best: Option<f64> = None;
    for (&k, &m) in knots.iter().zip(&multiplicities) {
        if m < degree || curve.evaluate_point(k)?.distance(joint) > tol {
            continue;
        }
        if best.is_none_or(|b| (k - param).abs() < (b - param).abs()) {
            best = Some(k);
        }
    }
    Ok(best.unwrap_or(param))
}

/// `curve` run the other way, keeping its interval.
fn reversed(curve: Option<BSplineCurve>) -> Result<Option<BSplineCurve>> {
    let Some(mut c) = curve else {
        return Ok(None);
    };
    let ivl = c.natural_interval();
    c.reverse_parameterization(&ivl)?;
    Ok(Some(c))
}

/// One gap of an offset face's loop at vertex `v` (at `vertex_point`), as
/// `close_loop_gaps` found it: the edge use `u` whose end lies away from the vertex (its
/// start where `at_start`), the `other` edge use at the vertex, the gap's tolerance and the
/// original vertex the gap is the offset of, where known.
#[derive(Clone, Copy)]
struct Gap {
    u: EdgeuseId,
    at_start: bool,
    other: EdgeuseId,
    v: VertexId,
    vertex_point: Point3,
    tol: f64,
    original_vertex: Option<VertexId>,
    /// Whether `original_vertex` pinches an input face's outline ([`pinches_an_outline`]):
    /// the #21215 steps are then left out.
    pinched: bool,
}

/// A segment `close_loop_gap` added to an offset face's loop: the face, the segment's ends
/// in the direction the face's loop runs, its curve in that direction where it is no
/// straight segment (a plane's section of the face's surface, #21215), the gap's tolerance,
/// and the original vertex the gap is at (where the gap's edge use has one original edge
/// use).
#[derive(Clone)]
struct GapSegment {
    face: FaceId,
    from: Point3,
    to: Point3,
    bridge: Option<BSplineCurve>,
    tol: f64,
    vertex: Option<VertexId>,
    /// Whether `vertex` pinches an input face's outline ([`pinches_an_outline`]).
    pinched: bool,
    /// (#38064) Whether the gap was closed by trimming an edge: no segment was added, and this
    /// is the stretch cut off, run as the segment would have been.
    trimmed: bool,
}

/// A polygon of [`OffsetExecutive::cap_vertex_gaps`]: its corners in order, each side's
/// curve where it is a curved segment (`None`: straight), its tolerance, its original
/// vertex and the edge it is closed along.
struct CapPolygon {
    corners: Vec<Point3>,
    sides: Vec<Option<BSplineCurve>>,
    tol: f64,
    vertex: Option<VertexId>,
    /// The straight edge the polygon is closed along, from its last corner to its first,
    /// where its segments do not close it.
    along: Option<EdgeId>,
    /// Whether a segment of the polygon is at a vertex that pinches an input face's outline:
    /// the polygon is then not taken into a face (`widen_face_over_polygon`).
    pinched: bool,
}

impl GapSegment {
    /// Whether the segment runs between `a` and `b`, either way, within its tolerance.
    fn joins(&self, a: Point3, b: Point3) -> bool {
        (self.from.distance(a) <= self.tol && self.to.distance(b) <= self.tol)
            || (self.from.distance(b) <= self.tol && self.to.distance(a) <= self.tol)
    }
}

impl OffsetExecutive {
    /// Not in the fork (solidcraft#17469): the offset of an original vertex whose faces'
    /// offsets do not meet in one point. Where they stand apart, `close_loop_gaps` closes
    /// each face's loop at the vertex with its own straight segment, and where the two
    /// offsets of an edge at the vertex end at different points (faces tangent along the
    /// edge, one of whose offsets meets its next face lower than the other's), the longer
    /// one runs on past the shorter. A plane and a cylinder tangent along an edge that
    /// ends where a cone stands on a ledge: the plane's offset meets the ledge's at the
    /// ledge's height, the cylinder's meets the cone's above it, and the cone's and the
    /// ledge's offsets are joined by segments down to the ledge's offset and along it to
    /// the plane's. The segments, and the stretch where the edge's longer offset runs on,
    /// bound a polygon no face fills, and the body built is open there. The vertex's
    /// offset is that polygon: the plane face it bounds, run against the faces' loops, which
    /// the merge joins to each face along its side.
    ///
    /// A side is a segment no other face borders (a segment of a step wall or one two faces
    /// share is no side) at a vertex on no open face (`shell_faces`: there the gap is a step
    /// from the open face's rim, which the step walls close); the segments are chained end to end, each end meeting exactly
    /// one other within the larger of the two segments' tolerances. A chain that does not
    /// close is closed by the straight stretch from its last end to its first only where an
    /// offset edge runs along all of it: a straight edge with both its ends within the
    /// chain's tolerance, the largest of its segments' (`along_an_edge`). A chain at a corner
    /// of a sheet's rim, where a thickened sheet's side walls are built (`create_offset_solid`,
    /// the vertex of two lamina edges), is closed through the corner instead: the two walls
    /// end there on the straight lines from the corner to the ends of their offset edges,
    /// which the chain joins (a loft from a circle to a rectangle, whose faces' offsets meet
    /// the top edges' offsets at two points of their crease). A polygon of three or more corners on one plane within the
    /// chain's tolerance, twice its area more than that tolerance times its perimeter, is
    /// filled; any other chain is left as it is (the result is then judged as before). The
    /// face is kept out of the face extensions: it closes the gap exactly.
    ///
    /// At a corner of a thickened sheet's rim where two faces meet, the side walls of the two
    /// lamina edges end at two points of the faces' crease unless the faces lean alike (#38064).
    /// The crease is ended at the nearer of them. Where the other one lies beyond that end, the
    /// face it is on gets a segment to it, as above. Where it lies on the crease, that face's
    /// edge is trimmed back to it and the other face's edge runs on alone: the stretch cut off
    /// and the corner bound the same triangle, which is filled the same way
    /// (`runs_along_another_face`).
    ///
    /// Where a face's own surface was moved as a whole ([`Self::set_moved_whole`]), a polygon at a
    /// corner of three faces that all cross there at an angle is left open too
    /// (solidcraft#39008): their surfaces meet in one point, so a gap says that one of
    /// them ended before it. A cylinder ends at its own seam, and moved until its seam lies across
    /// the corner of a round top, it left the corner to a flat of its own, without a message. The
    /// body is then refused as open.
    ///
    /// # Errors
    ///
    /// Those of the topology queries, the closest point solves and the face's construction.
    fn cap_vertex_gaps(
        &mut self,
        kernel: &mut Kernel,
        original: &Brep,
        segments: &[GapSegment],
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        let (stretches, segments): (Vec<GapSegment>, Vec<GapSegment>) =
            segments.iter().cloned().partition(|s| s.trimmed);
        // (#29124) a thickened sheet's rim corner closes a single segment's chain
        if stretches.is_empty()
            && (segments.is_empty() || (segments.len() < 2 && !self.create_offset_solid()))
        {
            return Ok(());
        }
        let mut polygons: Vec<CapPolygon> = Vec::new();
        {
            let b = self.offset_brep().ok_or_else(|| null("no offset B-rep"))?;
            // (#38064) the stretches trimmed off at the rim's corners
            for s in &stretches {
                let Some(v) = s.vertex else { continue };
                let at_v = |o: &&GapSegment| o.vertex == Some(v);
                if segments.iter().any(|o| at_v(&o)) || stretches.iter().filter(at_v).count() > 1 {
                    continue;
                }
                // the two lamina edges and one crease between them: the side walls end at the
                // stretch's two ends
                if crate::topology::vertex::edges(original, v, None)?.len() != 3 {
                    continue;
                }
                let Some(corner) = rim_corner(original, v)? else {
                    continue;
                };
                if runs_along_another_face(kernel, b, s)? {
                    polygons.push(CapPolygon {
                        corners: vec![s.to, s.from, corner],
                        sides: vec![None, None, None],
                        tol: s.tol,
                        vertex: s.vertex,
                        along: None,
                        pinched: false,
                    });
                }
            }
            let mut open: Vec<GapSegment> = Vec::new();
            for s in &segments {
                if !bordered_elsewhere(b, s)? {
                    open.push(s.clone());
                }
            }
            let mut used: BTreeSet<usize> = BTreeSet::new();
            for (first, s) in open.iter().enumerate() {
                if !used.insert(first) {
                    continue;
                }
                // the polygon runs each segment backwards, from its `to` to its `from`:
                // `after` continues from `s`'s end, `before` leads into its start
                let mut after: Vec<GapSegment> = Vec::new();
                let mut before: Vec<GapSegment> = Vec::new();
                let (mut start, mut end) = (s.to, s.from);
                let mut closed = false;
                // two segments meet within the larger of their own tolerances
                let (mut first_tol, mut last_tol) = (s.tol, s.tol);
                while let Some(j) = only(&open, &used, |c| {
                    c.to.distance(end) <= max2(last_tol, c.tol)
                }) {
                    let Some(c) = open.get(j) else { break };
                    used.insert(j);
                    after.push(c.clone());
                    end = c.from;
                    last_tol = c.tol;
                    if end.distance(start) <= max2(first_tol, last_tol) {
                        closed = true;
                        break;
                    }
                }
                while !closed {
                    let Some(j) = only(&open, &used, |c| {
                        c.from.distance(start) <= max2(first_tol, c.tol)
                    }) else {
                        break;
                    };
                    let Some(c) = open.get(j) else { break };
                    used.insert(j);
                    before.push(c.clone());
                    start = c.to;
                    first_tol = c.tol;
                    closed = start.distance(end) <= max2(first_tol, last_tol);
                }
                let chain: Vec<GapSegment> = before
                    .into_iter()
                    .rev()
                    .chain(std::iter::once(s.clone()))
                    .chain(after)
                    .collect();
                // the polygon's own tolerance: the largest of its segments'
                let tol = chain.iter().fold(0.0, |t, c| max2(t, c.tol));
                let mut corners: Vec<Point3> = chain.iter().map(|c| c.to).collect();
                // side i runs from corner i to the next: segment i backwards
                let mut sides: Vec<Option<BSplineCurve>> = Vec::new();
                for c in &chain {
                    sides.push(reversed(c.bridge.clone())?);
                }
                let mut along = None;
                // (#29124) at a corner of a sheet's rim the side walls of its two edges end
                // on the original vertex: their ends close the chain through it
                let rim = match s
                    .vertex
                    .filter(|_| !closed && self.create_offset_solid())
                    .filter(|_| chain.iter().all(|c| c.vertex == s.vertex))
                {
                    Some(v) => rim_corner(original, v)?,
                    None => None,
                };
                if let Some(corner) = rim {
                    corners.push(end);
                    sides.push(None);
                    corners.push(corner);
                    sides.push(None);
                } else if !closed {
                    if chain.len() < 2 {
                        continue;
                    }
                    let Some(e) = along_an_edge(kernel, b, end, start, tol)? else {
                        continue;
                    };
                    corners.push(end);
                    sides.push(None);
                    along = Some(e);
                }
                let vertex = s
                    .vertex
                    .filter(|_| chain.iter().all(|c| c.vertex == s.vertex));
                let pinched = chain.iter().any(|c| c.pinched);
                if corners.len() >= 3 {
                    polygons.push(CapPolygon {
                        corners,
                        sides,
                        tol,
                        vertex,
                        along,
                        pinched,
                    });
                }
            }
        }
        for polygon in polygons {
            if self.moved_whole {
                let sine = det::sin(self.tangency_tol_degrees().to_radians());
                if let Some(v) = polygon.vertex {
                    if three_faces_cross(kernel, original, v, sine)? {
                        continue;
                    }
                }
            }
            if let Some(e) = polygon.along.filter(|_| !polygon.pinched) {
                let mut b = self
                    .take_offset_brep()
                    .ok_or_else(|| null("no offset B-rep"))?;
                let r = Self::widen_face_over_polygon(kernel, &mut b, &polygon, e, notifications);
                self.set_offset_brep(b);
                if r? {
                    continue;
                }
            }
            self.cap_gap_polygon(kernel, &polygon, notifications)?;
        }
        Ok(())
    }

    /// Not in the fork (#21215): a polygon of [`Self::cap_vertex_gaps`] closed along the
    /// straight edge `along` of an offset face whose plane holds the whole polygon, its
    /// corners and its curved sides' control polygons within its tolerance, with one end of
    /// the closing stretch at an end vertex `w` of `along` and the other inside it. The
    /// polygon is then part of that face: the stretch of its boundary along `along` gives
    /// way to the polygon's other sides. The face's other edge at `w` runs on through them
    /// (joined to them and split at each corner), `w` moves to the stretch's other end and
    /// `along` is trimmed to it. A plane face of its own there would meet the face across a
    /// stretch where the polygon's curved side runs tangent into `along` (the section of a
    /// round's offset by the plane, where the round is tangent to a plane that crosses it
    /// along `along`), which the merge cannot join.
    ///
    /// Returns whether the face took the polygon; `false` leaves the polygon to its own face.
    ///
    /// # Errors
    ///
    /// Those of the topology queries, the curve joins and edits, the vertex move and the
    /// splits.
    #[allow(clippy::too_many_lines)] // one edit of one loop
    fn widen_face_over_polygon(
        kernel: &mut Kernel,
        b: &mut Brep,
        polygon: &CapPolygon,
        along: EdgeId,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<bool> {
        let CapPolygon {
            corners,
            sides,
            tol,
            ..
        } = polygon;
        let tol = *tol;
        let (Some(&start), Some(&end)) = (corners.first(), corners.last()) else {
            return Ok(false);
        };
        if corners.len() < 3 || sides.len() != corners.len() {
            return Ok(false);
        }
        let [g] = crate::query::edge::edge_faces(b, along)?[..] else {
            return Ok(false);
        };
        let Some(surface) = b.face(g)?.surface.as_ref() else {
            return Ok(false);
        };
        let SurfaceKind::Plane(plane) = surface.kind() else {
            return Ok(false);
        };
        let (origin, normal, _) = plane.is_planar();
        let Ok(normal) = normal.unitize() else {
            return Ok(false);
        };
        let off = |p: Point3| (p - origin).dot(normal).abs();
        if corners.iter().any(|&p| off(p) > tol) {
            return Ok(false);
        }
        for curve in sides.iter().flatten() {
            let (points, _) = curve.control_polygon()?;
            if points.iter().any(|&p| off(p) > tol) {
                return Ok(false);
            }
        }
        // the stretch's end at an end vertex of `along`, and its other end inside it
        let ends = crate::query::edge::edge_vertices(b, along)?;
        let [v0, v1] = ends[..] else {
            return Ok(false);
        };
        let (p0, p1) = (b.vertex(v0)?.point, b.vertex(v1)?.point);
        let at_end = |p: Point3| {
            if p.distance(p0) <= tol {
                Some(v0)
            } else if p.distance(p1) <= tol {
                Some(v1)
            } else {
                None
            }
        };
        // the path from `w` to the stretch's other end over the polygon's other sides
        let n = corners.len();
        let side = |i: usize| -> Result<BSplineCurve> {
            match (
                sides.get(i),
                corners.get(i),
                corners.get(i.saturating_add(1)),
            ) {
                (Some(Some(c)), _, _) => Ok(c.clone()),
                (_, Some(&p), Some(&q)) => BSplineCurve::create_line_segment(3, p, q),
                _ => Err(null("polygon side without corners")),
            }
        };
        // the sides but the closing stretch, the last
        let sides_before_stretch = n.saturating_sub(1);
        let (w, inside, path, joints) = match (at_end(start), at_end(end)) {
            (Some(w), None) => {
                let mut path = Vec::new();
                for i in 0..sides_before_stretch {
                    path.push(side(i)?);
                }
                let joints: Vec<Point3> =
                    corners.iter().take(sides_before_stretch).copied().collect();
                (w, end, path, joints)
            }
            (None, Some(w)) => {
                let mut path = Vec::new();
                for i in (0..sides_before_stretch).rev() {
                    if let Some(c) = reversed(Some(side(i)?))? {
                        path.push(c);
                    }
                }
                let joints: Vec<Point3> = corners.iter().skip(1).rev().copied().collect();
                (w, start, path, joints)
            }
            _ => return Ok(false),
        };
        if inside.distance(p0) <= tol || inside.distance(p1) <= tol {
            return Ok(false);
        }
        let w_point = b.vertex(w)?.point;
        // the face's other edge at `w`
        let mut others = Vec::new();
        for e in face4::edges(b, g, None, false, None)? {
            if e != along && crate::query::edge::edge_vertices(b, e)?.contains(&w) {
                others.push(e);
            }
        }
        let [t] = others[..] else {
            return Ok(false);
        };
        let curve_of = |kernel: &Kernel, b: &mut Brep, e: EdgeId| -> Result<Option<BSplineCurve>> {
            let Some(trimmed) = edge::create_trimmed_nurbs_curve(kernel, b, e)? else {
                return Ok(None);
            };
            Ok(match trimmed.kind() {
                CurveKind::BSpline(c) => Some(c.clone()),
                _ => None,
            })
        };
        let (Some(mut joined), Some(mut trimmed_along)) =
            (curve_of(kernel, b, t)?, curve_of(kernel, b, along)?)
        else {
            return Ok(false);
        };
        // `along` keeps its part from `inside` to its far end
        let along_ivl = trimmed_along.natural_interval();
        let Some((at, value)) = closest_on(kernel, &trimmed_along, &along_ivl, inside, tol)? else {
            return Ok(false);
        };
        if value > tol {
            return Ok(false);
        }
        let along_starts_at_w = trimmed_along
            .evaluate_point(along_ivl.min())?
            .distance(w_point)
            <= trimmed_along
                .evaluate_point(along_ivl.max())?
                .distance(w_point);
        let mut keep = if along_starts_at_w {
            Extent1d::from_min_max(at, along_ivl.max())
        } else {
            Extent1d::from_min_max(along_ivl.min(), at)
        };
        if keep.length() <= EFF_ZERO * (1.0 + along_ivl.max_dimension()) {
            return Ok(false);
        }
        // the other edge runs on from `w` over the path
        let t_ivl = joined.natural_interval();
        let t_ends_at_w = joined.evaluate_point(t_ivl.max())?.distance(w_point)
            <= joined.evaluate_point(t_ivl.min())?.distance(w_point);
        for piece in path {
            if t_ends_at_w {
                let mut piece = piece;
                joined.join_with(kernel, true, &mut piece, false, Some(tol))?;
            } else if let Some(mut piece) = reversed(Some(piece))? {
                joined.join_with(kernel, false, &mut piece, true, Some(tol))?;
            }
        }
        trimmed_along.trim(kernel, &mut keep, TrimMode::Notify)?;
        let new_along = trimmed_along.natural_interval();
        set_edge_curve(kernel, b, along, trimmed_along, notifications)?;
        edge::set_interval(b, along, &new_along)?;
        let new_t = joined.natural_interval();
        set_edge_curve(kernel, b, t, joined, notifications)?;
        edge::set_interval(b, t, &new_t)?;
        let key_of = notifications.result_key_of;
        crate::topology::vertex::set_point(
            b,
            w,
            inside,
            &mut *notifications.records,
            &mut *notifications.attributes,
            None,
            key_of(EntityRef::Vertex(w)),
            &|vu| key_of(EntityRef::Vertexuse(vu)),
        )?;
        // a vertex at each corner the edge now runs through
        for joint in joints {
            let mut split = false;
            for e in face4::edges(b, g, None, false, None)? {
                if e == along {
                    continue;
                }
                let Some(c) = curve_of(kernel, b, e)? else {
                    continue;
                };
                let ivl = c.natural_interval();
                let Some((param, value)) = closest_on(kernel, &c, &ivl, joint, tol)? else {
                    continue;
                };
                let param = kink_at(&c, param, joint, tol)?;
                if value > tol
                    || c.evaluate_point(ivl.min())?.distance(joint) <= tol
                    || c.evaluate_point(ivl.max())?.distance(joint) <= tol
                {
                    continue;
                }
                let mut stores = NotificationStores {
                    records: &mut *notifications.records,
                    attributes: &mut *notifications.attributes,
                    key_of: notifications.result_key_of,
                };
                let mut state = NotifyState::from_kernel_stores(&mut stores);
                let output = make_vertex_split_edge_with_state(
                    kernel,
                    b,
                    e,
                    param,
                    &mut state,
                    notifications.result_curve_ref,
                )?;
                split = output.split;
                break;
            }
            if !split {
                // the corner lies within an end vertex's tolerance along the edge, which the
                // checks above put farther than the tolerance from both its ends: two checks
                // of the kernel's own edge disagree, a defect
                return Err(gap_failure(
                    OffsetFailure::SplitAtEdgeEnd {
                        face: None,
                        vertex_tolerance: end_vertex_tolerance(b, t)?,
                    },
                    Site::default(),
                ));
            }
        }
        Ok(true)
    }

    /// One polygon of [`Self::cap_vertex_gaps`], its corners in order: its plane face,
    /// made when the corners (and a curved side's control polygon) lie on one plane within
    /// its tolerance and its area is clear of zero, and related to its original vertex where
    /// one is known. A side is straight, or the curve of the segment it is.
    fn cap_gap_polygon(
        &mut self,
        kernel: &mut Kernel,
        polygon: &CapPolygon,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        let CapPolygon {
            corners,
            sides: curved,
            tol,
            vertex,
            ..
        } = polygon;
        let (tol, vertex) = (*tol, *vertex);
        let Some(&origin) = corners.first() else {
            return Ok(());
        };
        let sides = || corners.iter().zip(corners.iter().cycle().skip(1));
        let has_curved = curved.iter().any(Option::is_some);
        // Newell's normal: twice the polygon's area along its normal. A curved side gives its
        // own part (`curved_area_vector`), and the area test takes the parts' rounding off:
        // the corners alone can be collinear while a curved side bounds an area (an arc and
        // its chord). A cap of straight sides keeps the corners' sum.
        let mut normal = Vec3::ZERO;
        let mut perimeter = 0.0;
        let mut rounding = 0.0;
        let mut straight_size = 0.0;
        for (k, (&p, &q)) in sides().enumerate() {
            if let Some(Some(curve)) = curved.get(k) {
                let Some(part) = curved_area_vector(origin, curve)? else {
                    // the side's part is not bounded: its area is not known
                    return Ok(());
                };
                normal += part.twice_area;
                perimeter += part.length;
                rounding += part.rounding;
            } else {
                normal += (p - origin).cross(q - origin);
                perimeter += p.distance(q);
                straight_size += (p - origin).length() * (q - origin).length();
            }
        }
        if has_curved {
            // the straight parts' rounding (a cross product of two differences each) and the
            // sum's, counted on the parts' sizes
            rounding = (rounding
                + gamma(corners.len().saturating_add(8))
                    * (straight_size + normal.length() + rounding))
                * (1.0 + gamma(2));
        }
        if normal.length() - rounding <= tol * perimeter {
            return Ok(());
        }
        let n = normal.unitize()?;
        if corners.iter().any(|&p| (p - origin).dot(n).abs() > tol) {
            return Ok(());
        }
        let mut boundary: Vec<Point3> = corners.clone();
        for curve in curved.iter().flatten() {
            let (points, _) = curve.control_polygon()?;
            if points.iter().any(|&p| (p - origin).dot(n).abs() > tol) {
                return Ok(());
            }
            boundary.extend(points);
        }
        let Some(&second) = corners.get(1) else {
            return Ok(());
        };
        // (with a curved side the corners need not span the plane: the first side's direction
        // is taken square to the boundary's normal)
        let x_axis = if has_curved {
            let along = second - origin;
            (along - n * along.dot(n)).unitize()?
        } else {
            (second - origin).unitize()?
        };
        let y_axis = n.cross(x_axis);
        let (mut u_min, mut u_max, mut v_min, mut v_max) = (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
        for &p in &boundary {
            let (u, v) = ((p - origin).dot(x_axis), (p - origin).dot(y_axis));
            u_min = u_min.min(u);
            u_max = u_max.max(u);
            v_min = v_min.min(v);
            v_max = v_max.max(v);
        }
        // the plane reaches past the polygon by its own size, as a face's replaced plane does
        let margin = max2(u_max - u_min, v_max - v_min);
        let domain = Extent2d::from_points(
            Point2::new(u_min - margin, v_min - margin),
            Point2::new(u_max + margin, v_max + margin),
        );
        let mut plane = Plane::new(origin, x_axis, y_axis, Vec2::new(1.0, 1.0), &domain);
        plane.make_nurb()?;
        let mut curves = Vec::new();
        for (k, (&p, &q)) in sides().enumerate() {
            curves.push(Curve::from(match curved.get(k) {
                Some(Some(curve)) => curve.clone(),
                _ => BSplineCurve::create_line_segment(3, p, q)?,
            }));
        }
        let orientations = vec![OrientType::Same; curves.len()];
        let mut stores = NotificationStores {
            records: &mut *notifications.records,
            attributes: &mut *notifications.attributes,
            key_of: notifications.result_key_of,
        };
        let face = self.make_cap_face(
            kernel,
            Surface::from(plane),
            curves,
            orientations,
            &[],
            &mut NotifyState::from_kernel_stores(&mut stores),
        )?;
        self.push_closing_face(face);
        if let Some(vertex) = vertex {
            self.relate_vertex_face(vertex, face);
        }
        Ok(())
    }
}

/// A curved side's part of a cap's Newell normal ([`curved_area_vector`]).
struct CurvedArea {
    /// `∫ (C(t) - O) × C'(t) dt` over the side: its part of twice the cap's area vector.
    twice_area: Vec3,
    /// A bound on the rounding of `twice_area`, every coordinate error counted.
    rounding: f64,
    /// The length of the side's control polygon, no less than the side's own length.
    length: f64,
}

/// The part of curved side `curve` (a non-rational 3D B-spline) of a cap's Newell normal
/// about `origin`: `∫ (C(t) - O) × C'(t) dt` over its whole interval. A closed boundary's
/// parts sum to twice its area vector (Green's theorem; a straight side `p q` gives
/// `(p - O) × (q - O)`, Newell's term). The curve, moved by `-O`, is cut into its Bézier pieces
/// (`decompose_bez`); a piece of degree `n` with control points `Q_i` gives
///
/// `∫ Q × Q' dt = Σ_i Σ_k ½ C(n, i) C(n - 1, k) / C(2n - 1, i + k) · Q_i × (Q_(k+1) - Q_k)`,
///
/// from `Q' = n Σ_k (Q_(k+1) - Q_k) b_k^(n-1)` and the integral of a product of Bernstein
/// polynomials, `∫ b_i^n b_k^(n-1) dt = C(n, i) C(n - 1, k) / (2n C(2n - 1, i + k))`. A
/// degree-1 piece gives Newell's term.
///
/// Rounding (`docs/definitions-and-certificates.md` §4.4): the move rounds each coordinate
/// once (`γ_1` of the largest moved coordinate `M`) and the cut's `I` knot insertions carry
/// `γ_(12 (I + 1))` of `2 M` (as `nurbs::crv_deviation` counts them), so with `e` their sum
/// each control point is within `2 e` of its exact place and each difference within `4 e`.
/// A term `c Q × D` is then off by at most `c (2 e (|D| + 4 e) + 4 e |Q|)`, and the products,
/// the coefficients and the sum round within `γ_(12 + terms)` of the terms' sizes
/// `c (|Q| + 2 e) (|D| + 4 e)`.
///
/// `None` for a rational or 2D curve, a degree past the binomial table, and numbers not
/// finite: the side's part is then not bounded.
///
/// # Errors
///
/// Those of the moved form's construction and the cut.
fn curved_area_vector(origin: Point3, curve: &BSplineCurve) -> Result<Option<CurvedArea>> {
    use crate::nurbs::bezier::binomial;
    use crate::nurbs::crv_basic::Curve as Nurb;
    use crate::nurbs::math::CPoint;

    let Ok(nurb) = curve.nurb_ref() else {
        return Ok(None);
    };
    if nurb.is_rational() || !nurb.is_3d() {
        return Ok(None);
    }
    let n = nurb.degree();
    if n == 0 {
        return Ok(None);
    }
    let moved = Nurb::new(
        nurb.cpts()
            .iter()
            .map(|c| CPoint::from_point(Vec3::new(c.x - origin.x, c.y - origin.y, c.z - origin.z)))
            .collect(),
        n,
        nurb.knots().to_vec(),
    )?;
    let largest = moved.cpts().iter().fold(0.0_f64, |m, c| {
        m.max(c.x.abs()).max(c.y.abs()).max(c.z.abs())
    });
    let pieces = moved.decompose_bez()?;
    // knots inserted: those of the pieces' joined knot vector, 2 (n + 1) + (s - 1) n, past
    // the curve's
    let joined = pieces
        .len()
        .saturating_sub(1)
        .saturating_mul(n)
        .saturating_add(2 * (n + 1));
    let inserted = joined.saturating_sub(moved.knots().len());
    let e =
        gamma(1) * largest + gamma(inserted.saturating_add(1).saturating_mul(12)) * 2.0 * largest;
    let point = |c: &CPoint| Vec3::new(c.x, c.y, c.z);
    let mut twice_area = Vec3::ZERO;
    let (mut error, mut size, mut terms) = (0.0_f64, 0.0_f64, 0_usize);
    let mut length = 0.0;
    for piece in &pieces {
        let q = piece.cpts();
        if q.len() != n.saturating_add(1) {
            return Ok(None);
        }
        for (a, b) in q.iter().zip(q.iter().skip(1)) {
            length += point(b).distance(point(a));
        }
        for (i, qi) in q.iter().enumerate() {
            for (k, (qk, qk1)) in q.iter().zip(q.iter().skip(1)).enumerate() {
                let (Ok(cn), Ok(cm), Ok(cd)) = (
                    binomial(n, i),
                    binomial(n.saturating_sub(1), k),
                    binomial((2 * n).saturating_sub(1), i.saturating_add(k)),
                ) else {
                    return Ok(None);
                };
                let c = 0.5 * cn * cm / cd;
                let (qv, d) = (point(qi), point(qk1) - point(qk));
                twice_area += qv.cross(d) * c;
                let (ql, dl) = (qv.length(), d.length());
                error += c * (2.0 * e * (dl + 4.0 * e) + 4.0 * e * ql);
                size += c * (ql + 2.0 * e) * (dl + 4.0 * e);
                terms += 1;
            }
        }
    }
    let rounding = (error + gamma(terms.saturating_add(12)) * size) * (1.0 + gamma(2));
    let finite = twice_area.length().is_finite() && rounding.is_finite() && length.is_finite();
    Ok(finite.then_some(CurvedArea {
        twice_area,
        rounding,
        length,
    }))
}

/// Whether a face other than `s`'s has an edge between `s`'s ends (a step wall's, or the
/// same segment of a neighbour): such a segment is no side of a vertex's polygon. Shared ends
/// are the filter; a curved segment (a bridge) is bordered only by an edge whose curve is also
/// proved within the segment's tolerance of the bridge over both whole curves, either way round
/// ([`curved_side_coincides`]): two curves with the same ends can bow apart.
fn bordered_elsewhere(b: &Brep, s: &GapSegment) -> Result<bool> {
    for &e in b.edge_list() {
        let ends = crate::query::edge::edge_vertices(b, e)?;
        let [v0, v1] = ends.as_slice() else {
            continue;
        };
        if s.joins(b.vertex(*v0)?.point, b.vertex(*v1)?.point)
            && crate::query::edge::edge_faces(b, e)?
                .iter()
                .any(|&f| f != s.face)
        {
            let coincides = match &s.bridge {
                None => true,
                Some(bridge) => curved_side_coincides(b, e, bridge, s.tol)?,
            };
            if coincides {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// (#29124) The point of original vertex `v` where it is a corner of a sheet's rim: the
/// vertex of two lamina edges, the two side walls of a thickened sheet ending on it there.
///
/// # Errors
///
/// Those of the topology queries.
fn rim_corner(original: &Brep, v: VertexId) -> Result<Option<Point3>> {
    let mut lamina = 0_usize;
    for e in crate::topology::vertex::edges(original, v, None)? {
        if eu::edge_is_lamina(original, e)? {
            lamina += 1;
        }
    }
    if lamina != 2 {
        return Ok(None);
    }
    Ok(Some(original.vertex(v)?.point))
}

/// (#38064) Whether an edge of a face other than `s`'s runs along the whole of `s`, straight
/// between its ends, all within the gap's tolerance.
///
/// # Errors
///
/// Those of the topology queries, the closest point solves and the trim.
fn runs_along_another_face(k: &Kernel, b: &Brep, s: &GapSegment) -> Result<bool> {
    for &e in b.edge_list() {
        let faces = crate::query::edge::edge_faces(b, e)?;
        if faces.is_empty() || faces.contains(&s.face) {
            continue;
        }
        let Some(whole) = edge::create_trimmed_nurbs_curve(k, b, e)? else {
            continue;
        };
        let CurveKind::BSpline(curve) = whole.kind() else {
            continue;
        };
        let mut curve = curve.clone();
        let ivl = curve.natural_interval();
        let from = closest_on(k, &curve, &ivl, s.from, s.tol)?;
        let to = closest_on(k, &curve, &ivl, s.to, s.tol)?;
        let (Some((from, from_gap)), Some((to, to_gap))) = (from, to) else {
            continue;
        };
        if from_gap > s.tol || to_gap > s.tol {
            continue;
        }
        let mut between = Extent1d::from_min_max(from.min(to), from.max(to));
        if between.length() <= EFF_ZERO * (1.0 + ivl.max_dimension()) {
            continue;
        }
        curve.trim(k, &mut between, TrimMode::Notify)?;
        if crate::topology::brep::trim_extend::is_straight(&Curve::from(curve), s.tol)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the curve of edge `e` over its interval and `bridge` over its own are proved
/// within `tol` of each other, every point of each near a point of the other
/// ([`crate::nurbs::crv_deviation::certified_hausdorff`] of their B-spline forms, a bound over
/// both whole curves with every rounding counted, as
/// [`crate::boolean::api_brep::coincidence_bound`] takes it for two B-splines), with `bridge`
/// run either way ([`exactly_reversed`]). `false` where no bound is proved (an edge without a
/// B-spline curve, a rational or 2D form, intervals that share no more than a point, a
/// reversal that would round): the segment then stays a side.
///
/// # Errors
///
/// Those of the edge lookup and of the reversed form's construction.
fn curved_side_coincides(b: &Brep, e: EdgeId, bridge: &BSplineCurve, tol: f64) -> Result<bool> {
    use crate::nurbs::crv_deviation::certified_hausdorff;

    let rec = b.edge(e)?;
    let Some(CurveKind::BSpline(edge_curve)) = rec.curve.as_ref().map(Curve::kind) else {
        return Ok(false);
    };
    let (Ok(edge_nurb), Ok(ahead)) = (edge_curve.nurb_ref(), bridge.nurb_ref()) else {
        return Ok(false);
    };
    let (Some(&lo), Some(&hi)) = (ahead.knots().first(), ahead.knots().last()) else {
        return Ok(false);
    };
    let along = [rec.interval.min(), rec.interval.max()];
    if certified_hausdorff(ahead, [lo, hi], edge_nurb, along).is_ok_and(|d| d <= tol) {
        return Ok(true);
    }
    let Some(back) = exactly_reversed(ahead)? else {
        return Ok(false);
    };
    Ok(certified_hausdorff(&back, [lo, hi], edge_nurb, along).is_ok_and(|d| d <= tol))
}

/// `c` run the other way on its own domain `[lo, hi]`: its control points in reverse order on
/// the knots `lo + hi - u` taken in reverse, the curve `C(lo + hi - t)`, where every one of
/// those knots is exact in floating point (the sum `lo + hi` and each difference, checked by
/// the error-free transformation `TwoSum`: Knuth, TAOCP vol. 2, §4.2.2); `None` where one would
/// round, so the reversed form is the same point set and no rounding goes uncounted.
///
/// # Errors
///
/// Those of the reversed form's construction.
fn exactly_reversed(
    c: &crate::nurbs::crv_basic::Curve,
) -> Result<Option<crate::nurbs::crv_basic::Curve>> {
    // `a + b` with its rounding error (TwoSum): exact where the error is zero
    let exact_sum = |x: f64, y: f64| -> Option<f64> {
        let s = x + y;
        let yy = s - x;
        let err = (x - (s - yy)) + (y - yy);
        (s.is_finite() && err == 0.0).then_some(s)
    };
    let (Some(&lo), Some(&hi)) = (c.knots().first(), c.knots().last()) else {
        return Ok(None);
    };
    let Some(sum) = exact_sum(lo, hi) else {
        return Ok(None);
    };
    let mut knots = Vec::new();
    for &u in c.knots().iter().rev() {
        let Some(r) = exact_sum(sum, -u) else {
            return Ok(None);
        };
        knots.push(r);
    }
    Ok(Some(crate::nurbs::crv_basic::Curve::new(
        c.cpts().iter().rev().copied().collect(),
        c.degree(),
        knots,
    )?))
}

/// Whether vertex `v` of the input `original` pinches the outline of a face at it: a loop of
/// the face passes through `v` twice, and not as a seam's end (the seam's edge in the loop
/// twice, once each way). There the face's outline touches itself (a pad's corner on its
/// face's rim), the walls offset from the two meet at that point, and the steps added for
/// #21215 (the trim to the gap's end, the plane's section as bridge, the loops run by the
/// input's face use and the widened plane face) are left out, so such a body is refused as
/// before rather than built into a body that is not a manifold solid.
///
/// # Errors
///
/// Those of the topology queries.
fn pinches_an_outline(original: &Brep, v: VertexId) -> Result<bool> {
    for f in crate::topology::vertex::faces(original, v)? {
        let Some(fu) = original.face(f)?.faceuse else {
            continue;
        };
        for lu in eu::faceuse_loopuses(original, fu, false, None)? {
            let mut starts: Vec<(Option<EdgeId>, VertexId)> = Vec::new();
            for u in eu::loopuse_edgeuses(original, lu)? {
                if let Some(vu) = eu::vertexuse(original, u)? {
                    if let Some(w) = vertexuse::vertex(original, vu)? {
                        starts.push((eu::edge(original, u)?, w));
                    }
                }
            }
            if starts.iter().filter(|(_, w)| *w == v).count() < 2 {
                continue;
            }
            let seam_end = starts.iter().any(|&(e, w)| {
                w == v && e.is_some() && starts.iter().filter(|(g, _)| *g == e).count() > 1
            });
            if !seam_end {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether vertex `v` of `b` lies on one of `faces`: one of its edges borders one of them.
fn on_a_face_of(b: &Brep, v: VertexId, faces: &[FaceId]) -> Result<bool> {
    if faces.is_empty() {
        return Ok(false);
    }
    for &e in b.edge_list() {
        if crate::query::edge::edge_vertices(b, e)?.contains(&v)
            && crate::query::edge::edge_faces(b, e)?
                .iter()
                .any(|f| faces.contains(f))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether `v` of `original` is a corner of three faces whose surfaces cross there at an angle:
/// the volume of their unit normals more than `sine`. `false` where a normal is not told.
///
/// # Errors
///
/// Those of the topology queries; a cancelled or unported evaluation.
fn three_faces_cross(k: &Kernel, original: &Brep, v: VertexId, sine: f64) -> Result<bool> {
    let mut faces = crate::topology::vertex::faces(original, v)?;
    faces.sort_unstable();
    faces.dedup();
    if faces.len() != 3 {
        return Ok(false);
    }
    let corner = original.vertex(v)?.point;
    let mut normals = Vec::with_capacity(3);
    for f in faces {
        let Some(surface) = face2::surface(original, f)? else {
            return Ok(false);
        };
        let domain = surface.natural_uv_domain_with_nurb(k)?;
        let at = match surface.drop_point::<NoObject>(
            k,
            corner,
            &domain,
            &DropPointOptions::default(),
        ) {
            Ok(found) if found.success => found.result_uv,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            _ => return Ok(false),
        };
        match surface.evaluate_normal(k, at, Side::Left, Side::Left) {
            Ok(n) => match n.unitize() {
                Ok(n) => normals.push(n),
                Err(_) => return Ok(false),
            },
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Ok(false),
        }
    }
    let [a, b, c] = normals[..] else {
        return Ok(false);
    };
    Ok(a.cross(b).dot(c).abs() > sine)
}

/// The index of the one segment of `open` not `used` that `meets`, if exactly one does.
fn only(
    open: &[GapSegment],
    used: &BTreeSet<usize>,
    meets: impl Fn(&GapSegment) -> bool,
) -> Option<usize> {
    let mut found = open
        .iter()
        .enumerate()
        .filter(|(j, c)| !used.contains(j) && meets(c))
        .map(|(j, _)| j);
    let first = found.next()?;
    found.next().is_none().then_some(first)
}

/// The edge of `b` that runs along the straight stretch from `p` to `q`, if any: a straight edge
/// (its control points within `tol` of one line, so the whole curve is) with both ends of
/// the stretch within `tol` of it. The distance to a straight segment is convex, so the
/// whole stretch is then within `tol` of the edge.
fn along_an_edge(k: &Kernel, b: &Brep, p: Point3, q: Point3, tol: f64) -> Result<Option<EdgeId>> {
    for &e in b.edge_list() {
        let Some(curve) = b.edge(e)?.curve.as_ref() else {
            continue;
        };
        if !crate::topology::brep::trim_extend::is_straight(curve, tol)? {
            continue;
        }
        let near = |x: Point3| -> Result<bool> {
            Ok(closest_point(k, b, e, x)?.is_some_and(|cp| cp.distance <= tol))
        };
        if near(p)? && near(q)? {
            return Ok(Some(e));
        }
    }
    Ok(None)
}

/// One corner's planned edits (see [`OffsetExecutive::split_corner_vertices`]): the
/// offset edges' ends it moves (edge, its start or end, the new point) and the offset
/// vertices it moves.
#[derive(Default)]
struct CornerEdits {
    ends: Vec<(EdgeId, bool, Point3)>,
    curved_ends: Vec<(EdgeId, bool, Point3, FaceId, FaceId)>,
    vertices: Vec<(VertexId, Point3)>,
    /// One of its edges cannot be moved to its split target: the corner is left as it is.
    unusable: bool,
}

impl OffsetExecutive {
    /// Not in the fork (the only path since #2981; WR-657, before the gaps are
    /// closed): a convex corner of the
    /// original where four plane faces meet, whose four offset planes no longer meet in
    /// one point, becomes an edge between the two faces across the corner from each
    /// other (`a` and `c`; the other two are `b` and `d`). Its ends are where `a`, `b`
    /// and `c` meet and where `c`, `d` and `a` meet, for whichever pair leaves both
    /// points inside the fourth face. The edge offsets end the four edges at the same
    /// pair of those points whichever way the corner splits: right for an outset of two
    /// chamfers meeting at a corner, outside the offset solid for the inset or a shell
    /// open at one of the four faces. Here each offset face's two edges at the corner
    /// are moved to their own ends of the split (along their lines) and the vertex
    /// between them to the nearer; `close_loop_gaps` then closes `a`'s and `c`'s
    /// loops with the straight edge between the two ends.
    ///
    /// (#31521) So does the corner of a chamfered tray whose cone's offset ends in its apex
    /// before it reaches the floor's ([`cone_mitre`]): the flat chamfers either side are `a`
    /// and `c`, the floor `b` and the cone `d`. Where the cone ends in an arc on the floor,
    /// both its ends split alike, and the arc, a point on both faces, is squeezed out.
    ///
    /// The moves of every corner are planned first: an edge between two split corners
    /// moves at both ends. A corner one of whose edges would vanish (its ends meet or
    /// pass one another: more changes there than the one new edge, as where a small
    /// face is offset clear of the body) is left as it is, and the others planned again
    /// without it.
    ///
    /// # Errors
    ///
    /// Those of the topology queries and the curve evaluations and edits;
    /// [`SolidError::InvalidInput`] for missing topology.
    #[allow(clippy::too_many_lines)] // one pass over the offset faces, then the edits
    fn split_corner_vertices(
        &mut self,
        kernel: &mut Kernel,
        original: &Brep,
        b: &mut Brep,
        approx_tol: f64,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        // the offset face of each original face
        let mut sheet_of: BTreeMap<FaceId, FaceId> = BTreeMap::new();
        for f in bp1::faces(b, None)? {
            for fu in self.faceuse_to_faces.firsts(f) {
                if let Some(of) = eu::faceuse_face(original, fu)? {
                    sheet_of.insert(of, f);
                }
            }
        }
        let tol = 10.0 * max2(original.tolerance(), approx_tol);
        let mut corners: BTreeMap<VertexId, CornerSplit> = BTreeMap::new();
        for v0 in bp1::vertices(original, None)? {
            // a corner no face moves at stays one point, and testing it extends its faces, which
            // a corner patch may not allow (solidcraft#34784)
            if self.keeps_vertex(original, v0)? {
                continue;
            }
            // (solidcraft#38166) the mates of its edges ended them at its two new corners
            if self.opened_corners.contains(&v0) {
                continue;
            }
            if let Some(split) = corner_split(original, b, v0, &sheet_of, tol)? {
                corners.insert(v0, split);
            } else if let Some(split) =
                self.curved_corner_split(kernel, original, b, v0, &sheet_of, tol, notifications)?
            {
                corners.insert(v0, split);
            }
        }
        // (#1126) in a local operation, the edges whose offset ends cross: each end splits
        // as a corner whose new edge joins the faces at the edge's ends, and the edge
        // closes to a point on each of its two faces (`close_loop_gap` squeezes it). An
        // end shared by two such edges is left as it is (more changes there than one edge).
        let mut flips: BTreeMap<EdgeId, EdgeFlip> = BTreeMap::new();
        if self.operation() == OffsetOperation::LocalOperation {
            for e0 in bp1::edges(original, None)? {
                if let Some(flip) = edge_flip(original, b, e0, &sheet_of, tol)? {
                    flips.insert(e0, flip);
                }
            }
            let mut uses: BTreeMap<VertexId, usize> = BTreeMap::new();
            for flip in flips.values() {
                for v in flip.ends {
                    *uses.entry(v).or_default() += 1;
                }
            }
            flips.retain(|_, flip| flip.ends.iter().all(|v| uses.get(v) == Some(&1)));
            for flip in flips.values() {
                for v in flip.ends {
                    corners.insert(
                        v,
                        CornerSplit {
                            b: flip.wall,
                            t_b: flip.p,
                            t_d: flip.q,
                        },
                    );
                }
            }
        }
        // (#31521) a chamfered corner's cone, offset past its small rim: the corner splits
        // between the flat chamfers, and an arc closes to a point on the cone and the floor
        let mut arcs: Vec<(EdgeId, [VertexId; 2])> = Vec::new();
        for f in bp1::faces(original, None)? {
            kernel.check_cancelled(OP)?;
            let Some(mitre) = cone_mitre(kernel, original, b, f, &sheet_of, tol)? else {
                continue;
            };
            for v in mitre.ends {
                corners.insert(
                    v,
                    CornerSplit {
                        b: mitre.floor,
                        t_b: mitre.m,
                        t_d: mitre.p,
                    },
                );
            }
            if let Some(arc) = mitre.arc {
                arcs.push((arc, mitre.ends));
                flips.insert(
                    arc,
                    EdgeFlip {
                        ends: mitre.ends,
                        wall: mitre.floor,
                        p: mitre.m,
                        q: mitre.p,
                    },
                );
            }
        }
        if corners.is_empty() {
            return Ok(());
        }
        let mut plans: BTreeMap<VertexId, CornerEdits> = BTreeMap::new();
        let mut ends_of: BTreeMap<EdgeId, (Point3, Point3)> = BTreeMap::new();
        for f in bp1::faces(b, None)? {
            let Some(fu) = face2::upward_faceuse(b, f)? else {
                continue;
            };
            for lu in b.faceuse(fu)?.loopuses.clone() {
                let eus = eu::loopuse_edgeuses(b, lu)?;
                let num = eus.len();
                for (kk, &this) in eus.iter().enumerate() {
                    let next = *eus
                        .get((kk + 1) % num)
                        .ok_or_else(|| null("loop without edge uses"))?;
                    if this == next {
                        continue;
                    }
                    let v = edgeuse_vertex(b, next)?;
                    let mate = eu::mate(b, this)?.ok_or_else(|| null("edge use without mate"))?;
                    if edgeuse_vertex(b, mate)? != v {
                        continue;
                    }
                    let (Some(o_this), Some(o_next)) = (
                        self.original_edge(original, b, this)?,
                        self.original_edge(original, b, next)?,
                    ) else {
                        continue;
                    };
                    let Some(v0) = common_vertex(original, o_this, o_next)? else {
                        continue;
                    };
                    let Some(split) = corners.get(&v0) else {
                        continue;
                    };
                    let end_of = |e: EdgeId| -> Result<Point3> {
                        // a flipped edge ends where its own face's offset ends
                        if let Some(flip) = flips.get(&e) {
                            return Ok(if sheet_of.get(&flip.wall) == Some(&f) {
                                flip.p
                            } else {
                                flip.q
                            });
                        }
                        Ok(if edge::faces(original, e, None)?.contains(&split.b) {
                            split.t_b
                        } else {
                            split.t_d
                        })
                    };
                    let (t_this, t_next) = (end_of(o_this)?, end_of(o_next)?);
                    let plan = plans.entry(v0).or_default();
                    for (u, o, target) in [(this, o_this, t_this), (next, o_next, t_next)] {
                        // a flipped edge keeps its curve; its vertices move, and
                        // `close_loop_gap` squeezes it
                        if flips.contains_key(&o) {
                            continue;
                        }
                        let e = eu::edge(b, u)?.ok_or_else(|| null("edge use without edge"))?;
                        let at_start = edge::start_vertex(b, e)? == Some(v);
                        if let Some(ends) = straight_edge_ends(kernel, b, e, tol)? {
                            ends_of.insert(e, ends);
                            plan.ends.push((e, at_start, target));
                        } else {
                            let [of1, of2] = edge::faces(original, o, None)?[..] else {
                                plan.unusable = true;
                                continue;
                            };
                            let (Some(&sf1), Some(&sf2)) = (sheet_of.get(&of1), sheet_of.get(&of2))
                            else {
                                plan.unusable = true;
                                continue;
                            };
                            plan.curved_ends.push((e, at_start, target, sf1, sf2));
                        }
                    }
                    let here = b.vertex(v)?.point;
                    let anchor = if here.distance(t_this) <= here.distance(t_next) {
                        t_this
                    } else {
                        t_next
                    };
                    plan.vertices.push((v, anchor));
                }
            }
        }
        plans.retain(|_, plan| !plan.unusable);
        // drop the corners whose edges would vanish until none is left
        let lines = loop {
            let mut lines = ends_of.clone();
            for plan in plans.values() {
                for &(e, at_start, target) in &plan.ends {
                    if let Some(line) = lines.get_mut(&e) {
                        if at_start {
                            line.0 = target;
                        } else {
                            line.1 = target;
                        }
                    }
                }
            }
            let vanishing: BTreeSet<EdgeId> = lines
                .iter()
                .filter(|(e, (s, t))| {
                    ends_of.get(e).is_some_and(|&(s0, t0)| {
                        s.distance(*t) <= tol || (*t - *s).dot(t0 - s0) <= 0.0
                    })
                })
                .map(|(&e, _)| e)
                .collect();
            let before = plans.len();
            plans.retain(|_, plan| !plan.ends.iter().any(|(e, ..)| vanishing.contains(e)));
            if plans.len() == before {
                break lines;
            }
        };
        let mut moved: BTreeSet<EdgeId> = BTreeSet::new();
        let mut moved_curved: BTreeSet<(EdgeId, bool)> = BTreeSet::new();
        for plan in plans.values() {
            for &(e, ..) in &plan.ends {
                if !moved.insert(e) {
                    continue;
                }
                let (Some(&(s, t)), Some(&(s0, t0))) = (lines.get(&e), ends_of.get(&e)) else {
                    continue;
                };
                if s.distance(s0) <= tol && t.distance(t0) <= tol {
                    continue;
                }
                let line = BSplineCurve::create_line_segment(3, s, t)?;
                let ivl = line.natural_interval();
                set_edge_curve(kernel, b, e, line, notifications)?;
                edge::set_interval(b, e, &ivl)?;
            }
            for &(e, at_start, target, sf1, sf2) in &plan.curved_ends {
                if !moved_curved.insert((e, at_start)) {
                    continue;
                }
                self.move_curved_edge_end(
                    kernel,
                    b,
                    e,
                    at_start,
                    target,
                    sf1,
                    sf2,
                    tol,
                    notifications,
                )?;
            }
            for &(v, point) in &plan.vertices {
                if b.vertex(v)?.point.distance(point) <= tol {
                    continue;
                }
                let key_of = notifications.result_key_of;
                crate::topology::vertex::set_point(
                    b,
                    v,
                    point,
                    &mut *notifications.records,
                    &mut *notifications.attributes,
                    None,
                    key_of(EntityRef::Vertex(v)),
                    &|vu| key_of(EntityRef::Vertexuse(vu)),
                )?;
            }
        }
        // (#31521) the arcs closed to a point
        arcs.retain(|(_, ends)| ends.iter().all(|v| plans.contains_key(v)));
        let arcs: BTreeSet<EdgeId> = arcs.into_iter().map(|(arc, _)| arc).collect();
        if arcs.is_empty() {
            return Ok(());
        }
        for f in bp1::faces(b, None)? {
            for e in face4::edges(b, f, None, false, None)? {
                kernel.check_cancelled(OP)?;
                let uses = edge::edgeuses(b, e, None, None)?;
                let Some(&u) = uses.first() else {
                    continue;
                };
                if !self
                    .original_edge(original, b, u)?
                    .is_some_and(|o| arcs.contains(&o))
                {
                    continue;
                }
                let (Some(v), Some(w)) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?)
                else {
                    continue;
                };
                if v == w || b.vertex(v)?.point.distance(b.vertex(w)?.point) > tol {
                    continue;
                }
                forget_seconds(
                    &mut self.edgeuse_to_edgeuses,
                    &uses.into_iter().collect(),
                    None,
                )?;
                let mut stores = NotificationStores {
                    records: &mut *notifications.records,
                    attributes: &mut *notifications.attributes,
                    key_of: notifications.result_key_of,
                };
                NotifyState::from_kernel_stores(&mut stores)
                    .with_kernel_env(kernel, |kernel, env| squeeze_edge(kernel, b, env, e, v))?;
            }
        }
        Ok(())
    }

    /// The caller's topology identified by the executive's provenance. A lookup that
    /// fails or has no unique source leaves that slot empty: diagnostic context never
    /// changes the operation's outcome or names an intermediate body's ids.
    /// Generalization of [`corner_split`] to a 4-face, 4-edge corner where one or more
    /// faces are curved (e.g. a chamfer blend meeting a plane, cylinder, and cone).
    /// The two ends of the new edge lie inside their fourth face's offset, by the normals of the
    /// offset's own surfaces. By the rules of a shell's second try
    /// ([`Kernel::with_touching_wall_rules`]) they lie on the side of it that the corner's convex
    /// and concave edges ask for ([`side_of_other`]), read where the ends are: a loft wall turns
    /// along its edge, leaning in at the vertex and flaring out a wall's thickness beside it.
    #[allow(clippy::too_many_lines)]
    fn curved_corner_split(
        &mut self,
        kernel: &mut Kernel,
        original: &Brep,
        b: &Brep,
        v0: VertexId,
        sheet_of: &BTreeMap<FaceId, FaceId>,
        tol: f64,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<Option<CornerSplit>> {
        if pinches_an_outline(original, v0)? {
            return Ok(None);
        }
        let mut edges = crate::topology::vertex::edges(original, v0, None)?;
        edges.sort_unstable();
        edges.dedup();
        if edges.len() != 4 {
            return Ok(None);
        }
        let p0 = original.vertex(v0)?.point;
        let mut faces: Vec<FaceId> = Vec::new();
        let mut pairs: Vec<[FaceId; 2]> = Vec::new();
        for &e in &edges {
            let [f1, f2] = edge::faces(original, e, None)?[..] else {
                return Ok(None);
            };
            if f1 == f2 {
                return Ok(None);
            }
            for f in [f1, f2] {
                if !faces.contains(&f) {
                    faces.push(f);
                }
            }
            pairs.push([f1, f2]);
        }
        if faces.len() != 4 {
            return Ok(None);
        }
        let mut sheets = Vec::with_capacity(4);
        let mut all_planar = true;
        for &f in &faces {
            let Some(&sheet) = sheet_of.get(&f) else {
                return Ok(None);
            };
            let Some(srf) = b.face(sheet)?.surface.as_ref() else {
                return Ok(None);
            };
            if !matches!(srf.kind(), SurfaceKind::Plane(_)) {
                all_planar = false;
            }
            sheets.push(sheet);
        }
        if all_planar {
            return Ok(None);
        }
        // out of the body: the offset's surface runs as the input's, whose normal points either
        // way (solidcore#3776: a loft's walls, whose corner then split between the wrong two
        // faces)
        let sine = det::sin(self.tangency_tol_degrees().to_radians());
        let (corner, mut outward_signs) = if kernel.touching_wall_rules() {
            let Some((corner, signs)) = corner_edges(kernel, original, v0, &edges, &faces)? else {
                return Ok(None);
            };
            (Some(corner), signs)
        } else {
            (None, Vec::with_capacity(4))
        };

        let mut edge_end_pts: Vec<Point3> = Vec::new();
        let mut max_margin = 0.0_f64;
        for &sheet in &sheets {
            max_margin = max2(max_margin, self.offset_extension_margin(sheet));
            let Some(fu) = face2::upward_faceuse(b, sheet)? else {
                continue;
            };
            for lu in &b.faceuse(fu)?.loopuses {
                for u in eu::loopuse_edgeuses(b, *lu)? {
                    if let Some(oe) = self.original_edge(original, b, u)? {
                        if edges.contains(&oe) {
                            let e_id = eu::edge(b, u)?.ok_or_else(|| null("eu without edge"))?;
                            if let Some(c) = edge::create_trimmed_nurbs_curve(kernel, b, e_id)? {
                                let ivl = c.natural_interval();
                                let ps = c.evaluate_point(kernel, ivl.min())?;
                                let pe = c.evaluate_point(kernel, ivl.max())?;
                                let v_u = edgeuse_vertex(b, u)?;
                                edge_end_pts.push(b.vertex(v_u)?.point);
                                if ps.distance(p0) <= pe.distance(p0) {
                                    edge_end_pts.push(ps);
                                } else {
                                    edge_end_pts.push(pe);
                                }
                            }
                        }
                    }
                }
            }
        }
        if edge_end_pts.is_empty() {
            return Ok(None);
        }
        let ref_pt = edge_end_pts
            .iter()
            .copied()
            .min_by(|a, c| a.distance(p0).total_cmp(&c.distance(p0)))
            .unwrap_or(p0);
        let search_radius = max2(4.0 * max_margin, 4.0 * ref_pt.distance(p0) + 1.0);

        let mut exts = Vec::with_capacity(4);
        let mut doms = Vec::with_capacity(4);
        for &sheet in &sheets {
            let srf = b
                .face(sheet)?
                .surface
                .as_ref()
                .ok_or_else(|| null("sheet without surface"))?
                .clone();
            let key = (notifications.result_key_of)(EntityRef::Face(sheet)).key.0;
            let margin = max2(self.offset_extension_margin(sheet), 2.0);
            let ext = self
                .extended_offset_face(kernel, key, sheet, &srf, margin)?
                .clone();
            let dom = ext.natural_uv_domain_with_nurb(kernel)?;
            if corner.is_none() {
                let upward = face2::upward_faceuse(b, sheet)?;
                outward_signs.push(match upward {
                    Some(fu) if b.faceuse(fu)?.orientation == OrientType::Opposite => -1.0,
                    _ => 1.0,
                });
            }
            exts.push(ext);
            doms.push(dom);
        }

        let on_surf = |kernel: &Kernel, idx: usize, pt: Point3| -> Result<bool> {
            let (Some(ext), Some(dom)) = (exts.get(idx), doms.get(idx)) else {
                return Ok(false);
            };
            let sols = global_point_solve_starts(
                kernel,
                ext,
                dom,
                SolverOperation::Minimize,
                pt,
                tol,
                SolutionRequested::Single,
            )?;
            Ok(sols.first().is_some_and(|s| s.solution_value <= tol))
        };

        // how far `pt` lies outside an offset, and the offset's normal there, out of the body
        let outside_surf =
            |kernel: &Kernel, idx: usize, pt: Point3| -> Result<Option<(f64, Vec3)>> {
                let (Some(ext), Some(dom), Some(&sign)) =
                    (exts.get(idx), doms.get(idx), outward_signs.get(idx))
                else {
                    return Ok(None);
                };
                let sols = global_point_solve_starts(
                    kernel,
                    ext,
                    dom,
                    SolverOperation::Minimize,
                    pt,
                    tol,
                    SolutionRequested::Single,
                )?;
                let Some(sol) = sols.first() else {
                    return Ok(None);
                };
                let uv = Vec2::new(sol.parameters[0], sol.parameters[1]);
                let foot = ext.evaluate_point(kernel, uv)?;
                let n = ext.evaluate_normal(kernel, uv, Side::Left, Side::Left)?;
                Ok((n * sign).unitize().ok().map(|n| (n.dot(pt - foot), n)))
            };
        // whether the offset opens the corner into `t_b`, off the face `d`, and `t_d`, off `b`
        let opens =
            |kernel: &Kernel, [b, d]: [usize; 2], t_b: Point3, t_d: Point3| -> Result<bool> {
                let Some(corner) = &corner else {
                    let inside = |i: usize, p: Point3| -> Result<bool> {
                        Ok(outside_surf(kernel, i, p)?.is_some_and(|(far, _)| far < -tol))
                    };
                    return Ok(inside(d, t_b)? && inside(b, t_d)?);
                };
                // each edge is one of `b`'s or of `d`'s: the normals where it ends
                let mut at_b = [Vec3::new(0.0, 0.0, 0.0); 4];
                let mut at_d = at_b;
                let mut off = [0.0; 4];
                for i in 0..4 {
                    let (Some((far_b, n_b)), Some((far_d, n_d))) =
                        (outside_surf(kernel, i, t_b)?, outside_surf(kernel, i, t_d)?)
                    else {
                        return Ok(false);
                    };
                    if let (Some(b_n), Some(d_n), Some(o)) =
                        (at_b.get_mut(i), at_d.get_mut(i), off.get_mut(i))
                    {
                        (*b_n, *d_n) = (n_b, n_d);
                        *o = if i == d { far_b } else { far_d };
                    }
                }
                let convex: Vec<Option<bool>> = corner
                    .iter()
                    .map(|e| e.convex(if e.of.contains(&b) { &at_b } else { &at_d }, sine))
                    .collect();
                Ok([b, d].iter().all(|&other| {
                    let far = off.get(other).copied().unwrap_or_default();
                    side_of_other(corner, &convex, other).is_some_and(|inside| {
                        if inside {
                            far < -tol
                        } else {
                            far > tol
                        }
                    })
                }))
            };

        let triple_point =
            |kernel: &mut Kernel, i: usize, j: usize, k_idx: usize| -> Result<Option<Point3>> {
                let mut best: Option<(f64, Point3)> = None;
                for &pt in &edge_end_pts {
                    let d = pt.distance(ref_pt);
                    if d > search_radius {
                        continue;
                    }
                    if on_surf(kernel, i, pt)?
                        && on_surf(kernel, j, pt)?
                        && on_surf(kernel, k_idx, pt)?
                        && best.is_none_or(|(bd, _)| d < bd)
                    {
                        best = Some((d, pt));
                    }
                }
                if let Some((_, pt)) = best {
                    return Ok(Some(pt));
                }
                let cost = |idx: usize| -> u8 {
                    match exts.get(idx).map(Surface::kind) {
                        Some(SurfaceKind::Plane(_)) => 0,
                        Some(SurfaceKind::OffsetSurface(_) | SurfaceKind::ProceduralBlend(_)) => 3,
                        Some(SurfaceKind::BSpline(_)) => 2,
                        _ => 1,
                    }
                };
                let mut idxs = [i, j, k_idx];
                idxs.sort_by_key(|&x| cost(x));
                let [s1, s2, s3] = idxs;
                let (Some(e1), Some(e2), Some(e3)) = (exts.get(s1), exts.get(s2), exts.get(s3))
                else {
                    return Ok(None);
                };
                let (curves, status) =
                    crate::intersect::api_intersectors::intersect_surfaces_within(
                        kernel,
                        e1,
                        e2,
                        Some(0.25 * tol),
                    );
                if status.is_err() {
                    return Ok(None);
                }
                let mut best: Option<(f64, Point3)> = None;
                for c in &curves {
                    let Ok(hits) =
                        crate::intersect::api_intersectors::intersect_curve_surface(kernel, c, e3)
                    else {
                        continue;
                    };
                    for &pt in &hits.points {
                        let d = pt.distance(ref_pt);
                        if d > search_radius {
                            continue;
                        }
                        if on_surf(kernel, s1, pt)?
                            && on_surf(kernel, s2, pt)?
                            && on_surf(kernel, s3, pt)?
                            && best.is_none_or(|(bd, _)| d < bd)
                        {
                            best = Some((d, pt));
                        }
                    }
                }
                Ok(best.map(|(_, p)| p))
            };

        // two walls that each run on smoothly across an edge: three offsets, two of them tangent
        // along that edge's offset, fix no point, but the edge's offset crosses the third
        if kernel.smooth_wall_rules() {
            let mut normals = [Vec3::new(0.0, 0.0, 0.0); 4];
            for (i, n) in normals.iter_mut().enumerate() {
                let Some((_, at)) = outside_surf(kernel, i, p0)? else {
                    return Ok(None);
                };
                *n = at;
            }
            if let Some(walls) = SmoothWalls::at(&pairs, &faces, &normals, sine) {
                let mut leaving = [Vec3::new(0.0, 0.0, 0.0); 2];
                for (way, rim) in leaving.iter_mut().zip(walls.rims) {
                    let Some(&e) = edges.get(rim) else {
                        return Ok(None);
                    };
                    let Some(out) = edge_turn::leaving(kernel, original, e, v0)? else {
                        return Ok(None);
                    };
                    *way = out;
                }
                let [out_ac, out_bd] = leaving;
                if out_ac.dot(out_bd) >= 0.0 {
                    return Ok(None);
                }
                // the crossing of the offset of smooth edge `seam` with the offset of face `other`
                let crossing = |seam: usize, other: usize| -> Result<Option<Point3>> {
                    let (Some(&e), Some(surface)) = (edges.get(seam), exts.get(other)) else {
                        return Ok(None);
                    };
                    let mut best: Option<(f64, Point3)> = None;
                    let mut take = |p: Point3| -> Result<()> {
                        let d = p.distance(ref_pt);
                        if d <= search_radius
                            && best.is_none_or(|(bd, _)| d < bd)
                            && on_surf(kernel, other, p)?
                        {
                            best = Some((d, p));
                        }
                        Ok(())
                    };
                    for &sheet in &sheets {
                        for x in face4::edges(b, sheet, None, false, None)? {
                            let Some(&u) = b.edge(x)?.edgeuses.first() else {
                                continue;
                            };
                            if self.original_edge(original, b, u)? != Some(e) {
                                continue;
                            }
                            let Some(curve) = b.edge(x)?.curve.as_ref() else {
                                continue;
                            };
                            match crate::intersect::api_intersectors::intersect_curve_surface(
                                kernel, curve, surface,
                            ) {
                                Ok(hits) => {
                                    for &p in &hits.points {
                                        take(p)?;
                                    }
                                }
                                Err(e) if e.is_cancelled() => return Err(e),
                                Err(_) => {}
                            }
                        }
                    }
                    Ok(best.map(|(_, p)| p))
                };
                let [[a, bb], [c, d]] = walls.across;
                let [first, second] = walls.seams;
                // the opened corner's edge lies between `a` and `d`, or between `bb` and `c`: the
                // first smooth edge's offset ends on the wall its end lies toward
                for (x, y, own, toward) in
                    [(a, d, bb, out_bd - out_ac), (bb, c, a, out_ac - out_bd)]
                {
                    let (q1, q2) = (crossing(first, y)?, crossing(second, x)?);
                    let (Some(t_b), Some(t_d), Some(&fb)) = (q1, q2, faces.get(own)) else {
                        continue;
                    };
                    if t_b.distance(t_d) > tol && (t_b - t_d).dot(toward) > 0.0 {
                        return Ok(Some(CornerSplit { b: fb, t_b, t_d }));
                    }
                }
                return Ok(None);
            }
        }

        for (a, c, bb, d) in [
            (0, 1, 2, 3),
            (0, 2, 1, 3),
            (0, 3, 1, 2),
            (1, 2, 0, 3),
            (1, 3, 0, 2),
            (2, 3, 0, 1),
        ] {
            let (Some(&fa), Some(&fb), Some(&fc)) = (faces.get(a), faces.get(bb), faces.get(c))
            else {
                continue;
            };
            if pairs.iter().any(|p| p.contains(&fa) && p.contains(&fc)) {
                continue;
            }
            let (Some(t_b), Some(t_d)) = (
                triple_point(kernel, a, bb, c)?,
                triple_point(kernel, c, d, a)?,
            ) else {
                continue;
            };
            if t_b.distance(t_d) <= tol {
                continue;
            }
            if opens(kernel, [bb, d], t_b, t_d)? {
                return Ok(Some(CornerSplit { b: fb, t_b, t_d }));
            }
        }
        Ok(None)
    }

    #[allow(clippy::too_many_arguments)]
    fn move_curved_edge_end(
        &mut self,
        kernel: &mut Kernel,
        b: &mut Brep,
        e: EdgeId,
        at_start: bool,
        target: Point3,
        sf1: FaceId,
        sf2: FaceId,
        tol: f64,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        let Some(trimmed) = edge::create_trimmed_nurbs_curve(kernel, b, e)? else {
            return Ok(());
        };
        let CurveKind::BSpline(mut curve) = trimmed.kind().clone() else {
            return Ok(());
        };
        let ivl = curve.natural_interval();
        let end_pt = curve.evaluate_point(if at_start { ivl.min() } else { ivl.max() })?;
        let other_pt = curve.evaluate_point(if at_start { ivl.max() } else { ivl.min() })?;
        if end_pt.distance(target) <= tol || other_pt.distance(target) <= tol {
            return Ok(());
        }
        if let Some((at, dist)) = closest_on(kernel, &curve, &ivl, target, tol)? {
            if dist <= tol {
                let mut keep = if at_start {
                    Extent1d::from_min_max(at, ivl.max())
                } else {
                    Extent1d::from_min_max(ivl.min(), at)
                };
                if keep.length() > EFF_ZERO * (1.0 + ivl.max_dimension()) {
                    curve.trim(kernel, &mut keep, TrimMode::Notify)?;
                    let new_ivl = curve.natural_interval();
                    set_edge_curve(kernel, b, e, curve, notifications)?;
                    edge::set_interval(b, e, &new_ivl)?;
                    return Ok(());
                }
            }
        }
        let mid_pt = curve.evaluate_point(ivl.evaluate(0.5))?;
        let s1 = b
            .face(sf1)?
            .surface
            .as_ref()
            .ok_or_else(|| null("sf1 no srf"))?
            .clone();
        let s2 = b
            .face(sf2)?
            .surface
            .as_ref()
            .ok_or_else(|| null("sf2 no srf"))?
            .clone();
        let k1 = (notifications.result_key_of)(EntityRef::Face(sf1)).key.0;
        let k2 = (notifications.result_key_of)(EntityRef::Face(sf2)).key.0;
        let margin = max2(
            max2(
                self.offset_extension_margin(sf1),
                self.offset_extension_margin(sf2),
            ),
            end_pt.distance(target) + 1.0,
        );
        let ext1 = self
            .extended_offset_face(kernel, k1, sf1, &s1, margin)?
            .clone();
        let ext2 = self
            .extended_offset_face(kernel, k2, sf2, &s2, margin)?
            .clone();
        let (curves, status) = crate::intersect::api_intersectors::intersect_surfaces_within(
            kernel,
            &ext1,
            &ext2,
            Some(0.25 * tol),
        );
        if status.is_err() {
            return Ok(());
        }
        let (start_pt, stop_pt) = if at_start {
            (target, other_pt)
        } else {
            (other_pt, target)
        };
        for c in &curves {
            let CurveKind::BSpline(sec) = c.kind() else {
                continue;
            };
            let sivl = sec.natural_interval();
            let (Some((t0, d0)), Some((t1, d1)), Some((tm, dm))) = (
                closest_on(kernel, sec, &sivl, start_pt, tol)?,
                closest_on(kernel, sec, &sivl, stop_pt, tol)?,
                closest_on(kernel, sec, &sivl, mid_pt, tol)?,
            ) else {
                continue;
            };
            if d0 > tol || d1 > tol || dm > tol {
                continue;
            }
            let (lo, hi) = (t0.min(t1), t0.max(t1));
            if tm < lo - tol || tm > hi + tol || hi - lo <= EFF_ZERO * (1.0 + sivl.max_dimension())
            {
                continue;
            }
            let mut piece = sec.clone();
            let mut keep = Extent1d::from_min_max(lo, hi);
            piece.trim(kernel, &mut keep, TrimMode::Notify)?;
            if t0 > t1 {
                let whole = piece.natural_interval();
                piece.reverse_parameterization(&whole)?;
            }
            let new_ivl = piece.natural_interval();
            set_edge_curve(kernel, b, e, piece, notifications)?;
            edge::set_interval(b, e, &new_ivl)?;
            return Ok(());
        }
        Ok(())
    }

    fn gap_site(
        &self,
        original: &Brep,
        offset: &Brep,
        face: FaceId,
        edgeuse: Option<EdgeuseId>,
        at: Option<Point3>,
    ) -> Site {
        // `Site` is the kernel's and not exhaustive: filled field by field from outside it.
        let mut site = Site::default();
        site.edge = edgeuse.and_then(|u| {
            self.original_edge(original, offset, u)
                .ok()
                .flatten()
                .map(TargetEdge::of_target)
        });
        site.face = self
            .original_face(original, face)
            .map(TargetFace::of_target);
        site.at = at;
        site
    }

    /// The original face offset face `face` was made from, where it maps to one.
    /// This is diagnostic context only: an unreadable source names no caller face.
    pub(crate) fn original_face(&self, original: &Brep, face: FaceId) -> Option<FaceId> {
        match self.faceuse_to_faces.firsts(face).as_slice() {
            [faceuse] => eu::faceuse_face(original, *faceuse).ok().flatten(),
            _ => None,
        }
    }

    /// The refusal of an offset that moves a vertex of an edge of offset face `f` to or
    /// past the edge's other end ([`crate::error::offset::OffsetFailure::EdgeVanishes`]), naming `edge` of
    /// `original`, else the face of `original` that `f` comes from (error context only:
    /// a lookup that fails names nothing).
    fn edge_vanishes(&self, original: &Brep, f: FaceId, edge: Option<EdgeId>) -> SolidError {
        let face = if edge.is_none() {
            self.original_face(original, f)
        } else {
            None
        };
        Failure::new(OP, OffsetFailure::EdgeVanishes { edge, face }).into_error()
    }

    /// The refusal of a gap in the loops of offset face `f` that the straight bridge does
    /// not close ([`crate::error::offset::OffsetFailure::LoopGapUncertified`]), naming the
    /// face of `original` that `f` comes from (error context only: a lookup that fails or
    /// gives no single face names nothing).
    fn loop_gap_uncertified(&self, original: &Brep, f: FaceId) -> SolidError {
        let face = self.original_face(original, f);
        Failure::new(OP, OffsetFailure::LoopGapUncertified { face }).into_error()
    }

    /// The original edge offset edge use `u` (or its mate) was made from, where it maps
    /// to one.
    pub(crate) fn original_edge(
        &self,
        original: &Brep,
        b: &Brep,
        u: EdgeuseId,
    ) -> Result<Option<EdgeId>> {
        let mut orig = self.edgeuse_to_edgeuses.firsts(u);
        if orig.is_empty() {
            let mate = eu::mate(b, u)?.ok_or_else(|| null("edge use without mate"))?;
            orig = self.edgeuse_to_edgeuses.firsts(mate);
        }
        match orig.as_slice() {
            [ou] => eu::edge(original, *ou),
            _ => Ok(None),
        }
    }
}

/// `pEdge->SetCurve(pCurve, TRUE); pCurve->SetOwner(pEdge)` on the offset B-rep.
fn set_edge_curve(
    kernel: &mut Kernel,
    b: &mut Brep,
    e: EdgeId,
    curve: impl Into<Curve>,
    notifications: &mut OffsetNotifications<'_>,
) -> Result<()> {
    let mut stores = NotificationStores {
        records: &mut *notifications.records,
        attributes: &mut *notifications.attributes,
        key_of: notifications.result_key_of,
    };
    let mut state = NotifyState::from_kernel_stores(&mut stores);
    let options = SetCurveOptions {
        delete_old_curve: true,
        dbg_warn_leaks: true,
        call_notify: true,
    };
    state.with_env(kernel, |env| {
        edge::set_curve(b, e, Some(curve.into()), options, env, [None, None])?;
        let owner = (env.key_of)(EntityRef::Edge(e));
        if let Some(c) = b.edge_mut(e)?.curve.as_mut() {
            c.set_owner(Some(owner), None);
        }
        b.set_geometry_owner_key(EntityRef::Edge(e), Some(owner));
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::topology::{Edgeuse, EdgeuseOwner, Faceuse};

    /// A gap segment's end that the split takes for an end of an edge is that vertex and is
    /// skipped, while one inside the same edge splits it. The split measures along the edge
    /// from the end vertex against that vertex's tolerance: here 0.999 < 1, while the gap
    /// end is 1.00025 from the vertex in a straight line. A check by straight distance alone
    /// would try the split, get no split back and refuse the move (`SplitAtEdgeEnd`).
    #[test]
    fn a_gap_end_the_split_takes_for_an_edge_end_is_skipped_and_an_inner_one_splits() {
        use crate::geom::attribute::{AttributeStore, ObjectKey};
        use crate::geom::object::ObjectRef;
        use crate::primitive::api_primitives::create_box;
        use crate::topology::RegionId;

        let mut kernel = Kernel::default();
        let mut b = create_box(&mut kernel, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        // as in the offset, which edits its B-rep
        b.set_editing_enabled(true);
        let at = |b: &Brep, v: VertexId| b.vertex(v).unwrap().point;
        let edges = bp1::edges(&b, None).unwrap();
        // the edge from (0, 0, 0) to (10, 0, 0)
        let (e, start) = edges
            .iter()
            .find_map(|&e| {
                let s = edge::start_vertex(&b, e).unwrap().unwrap();
                let t = edge::end_vertex(&b, e).unwrap().unwrap();
                let ends = [at(&b, s), at(&b, t)];
                let origin = ends.iter().position(|p| p.distance(Point3::ZERO) < 1e-9)?;
                let far = ends[1 - origin];
                (far.distance(Point3::new(10.0, 0.0, 0.0)) < 1e-9).then_some((e, [s, t][origin]))
            })
            .unwrap();
        // a loose edge (its search reach is 10 x 0.01 = 0.1) and a loose vertex at its start
        b.edge_mut(e).unwrap().tolerance = 0.01;
        b.vertex_mut(start).unwrap().tolerance = 1.0;
        let near_end = Point3::new(0.999, 0.05, 0.0);
        assert!(near_end.distance(Point3::ZERO) > 1.0);
        let inner = Point3::new(5.0, 0.0, 0.0);

        let mut records = crate::topology::topology::NotifyRecords::new();
        let mut attributes = AttributeStore::default();
        let dummy = ObjectRef {
            key: ObjectKey(1),
            type_code: 0,
        };
        let key_of = |_: EntityRef| dummy;
        let curve_ref = |_: EdgeId, _: i64| dummy;
        let source_lists = |_: bool, _: RegionId| [dummy, dummy];
        let mut notifications = OffsetNotifications {
            records: &mut records,
            attributes: &mut attributes,
            original_key_of: &key_of,
            result_key_of: &key_of,
            original_curve_ref: &curve_ref,
            result_curve_ref: &curve_ref,
            boolean_source_lists: &source_lists,
            result_brep: dummy,
            merge_identities: None,
        };
        let mut exec = OffsetExecutive::new(OffsetOperation::LocalOperation, -0.2, b.tolerance());
        // Only one use on the copy needs to identify the stationary source.
        // A skipped split keeps it whole. An interior split disqualifies every use.
        let original = b.clone_for_trial().unwrap();
        let uses = edge::edgeuses(&original, e, None, None).unwrap();
        exec.kept_edges.insert(e);
        exec.kept_edgeuses.extend(uses.iter().copied());
        exec.relate_edgeuses(uses[1], uses[1]);
        exec.split_edges_at_step_corners_in(
            &mut kernel,
            &original,
            &mut b,
            &[near_end],
            &mut notifications,
        )
        .unwrap();
        assert!(exec.kept_edges.contains(&e));
        assert!(uses.iter().all(|&u| exec.keeps_edgeuse(u)));

        exec.split_edges_at_step_corners_in(
            &mut kernel,
            &original,
            &mut b,
            &[inner],
            &mut notifications,
        )
        .unwrap();
        assert!(!exec.kept_edges.contains(&e));
        assert!(uses.iter().all(|&u| !exec.keeps_edgeuse(u)));
        let piece = edge::interval(&b, e).unwrap();
        assert_ne!(piece, edge::interval(&original, e).unwrap());
        exec.restore_kept_edges_in(&mut kernel, &original, &mut b, &mut notifications)
            .unwrap();
        assert_eq!(edge::interval(&b, e).unwrap(), piece);
        assert_eq!(bp1::edges(&b, None).unwrap().len(), edges.len() + 1);
        assert!(bp1::vertices(&b, None)
            .unwrap()
            .iter()
            .any(|&v| at(&b, v).distance(inner) < 1e-9));
    }

    /// Review 6470677437 of #37141: only the faces next to a closed strip are made to meet on its
    /// middle line. On a box, the faces next to its top are its four sides, not its bottom, and
    /// not a side that closed too.
    #[test]
    fn the_faces_next_to_a_closed_face_are_those_that_met_it_in_the_input() {
        use crate::primitive::api_primitives::create_box;

        let mut kernel = Kernel::default();
        let original = create_box(&mut kernel, Point3::ZERO, 10.0, 1.0, 10.0).unwrap();
        let mut exec =
            OffsetExecutive::new(OffsetOperation::LocalOperation, -0.2, original.tolerance());
        let faces = bp1::faces(&original, None).unwrap();
        for &f in &faces {
            let (upper, lower) = face2::faceuses(&original, f).unwrap();
            for fu in [upper, lower].into_iter().flatten() {
                exec.relate_faceuse(fu, f);
            }
        }
        let level = |z: f64| {
            let whole = |f: &FaceId| {
                face4::vertices(&original, *f, None, false, None)
                    .unwrap()
                    .iter()
                    .all(|&v| (original.vertex(v).unwrap().point.z - z).abs() < 1e-9)
            };
            *faces.iter().find(|f| whole(f)).unwrap()
        };
        let (top, bottom) = (level(10.0), level(0.0));
        let sides: Vec<FaceId> = faces
            .iter()
            .copied()
            .filter(|&f| f != top && f != bottom)
            .collect();
        let next_to = |gone: &[FaceId]| {
            let gone = gone.iter().copied().collect();
            exec.faces_next_to(&original, &original, top, &gone)
                .unwrap()
        };
        assert_eq!(next_to(&[top]), sides);
        assert_eq!(next_to(&[top, sides[0]]), sides[1..]);
    }

    /// Review 6470677437 of #37141: a vertex at a closed strip's corner stays where it is on a
    /// face that is not next to the strip, and one that moves drops the gaps its uses had stored.
    #[test]
    fn only_the_given_faces_move_to_the_middle_line_and_their_stored_gaps_are_dropped() {
        use crate::geom::attribute::{AttributeStore, ObjectKey};
        use crate::geom::object::ObjectRef;
        use crate::primitive::api_primitives::create_box;
        use crate::topology::{vertex, RegionId};

        let mut kernel = Kernel::default();
        let mut b = create_box(&mut kernel, Point3::ZERO, 10.0, 1.0, 10.0).unwrap();
        b.set_editing_enabled(true);
        let mut records = crate::topology::topology::NotifyRecords::new();
        let mut attributes = AttributeStore::default();
        let dummy = ObjectRef {
            key: ObjectKey(1),
            type_code: 0,
        };
        let key_of = |_: EntityRef| dummy;
        let curve_ref = |_: EdgeId, _: i64| dummy;
        let source_lists = |_: bool, _: RegionId| [dummy, dummy];
        let mut notifications = OffsetNotifications {
            records: &mut records,
            attributes: &mut attributes,
            original_key_of: &key_of,
            result_key_of: &key_of,
            original_curve_ref: &curve_ref,
            result_curve_ref: &curve_ref,
            boolean_source_lists: &source_lists,
            result_brep: dummy,
            merge_identities: None,
        };
        // the box's top as the strip, 1 wide
        let end = |x: f64| {
            let at = |y: f64| Point3::new(x, y, 10.0);
            (at(0.0), at(1.0), at(0.5))
        };
        let ends = [end(0.0), end(10.0)];
        let vertices = bp1::vertices(&b, None).unwrap();
        let points = |b: &Brep| -> Vec<Point3> {
            vertices
                .iter()
                .map(|&v| b.vertex(v).unwrap().point)
                .collect()
        };
        let start = points(&b);
        let at = |i: usize| start[i];
        let corner = (0..start.len())
            .find(|&i| at(i).distance(ends[0].0) < 1e-9)
            .unwrap();
        let uses = vertex::vertexuses(&b, vertices[corner]).unwrap();
        for &vu in &uses {
            vertexuse::calc_vertex_face_gap(&kernel, &mut b, vu, false, true).unwrap();
        }
        let stored = |b: &Brep| {
            uses.iter()
                .filter(|&&vu| b.vertexuse(vu).unwrap().vertex_face_gap.is_init())
                .count()
        };
        assert!(stored(&b) > 0);

        move_to_middle_line(&mut kernel, &mut b, &[], &ends, 10.0, &mut notifications).unwrap();
        assert_eq!(points(&b), start, "no face next to the strip");
        assert!(stored(&b) > 0);

        let faces = bp1::faces(&b, None).unwrap();
        move_to_middle_line(&mut kernel, &mut b, &faces, &ends, 10.0, &mut notifications).unwrap();
        for (i, p) in points(&b).into_iter().enumerate() {
            let want = if at(i).z > 9.0 {
                Point3::new(at(i).x, 0.5, 10.0)
            } else {
                at(i)
            };
            assert!(p.distance(want) < 1e-9, "{p:?} for {want:?}");
        }
        assert_eq!(stored(&b), 0);
    }

    fn mapped_gap() -> (
        OffsetExecutive,
        Brep,
        Brep,
        FaceId,
        EdgeuseId,
        FaceId,
        EdgeId,
    ) {
        let mut original = Brep::new();
        let shell = original.add_shell().unwrap();
        original.add_face(shell).unwrap();
        let input_face = original.add_face(shell).unwrap();
        let input_faceuse = original
            .add_faceuse_record(Faceuse {
                face: Some(input_face),
                ..Faceuse::default()
            })
            .unwrap();
        let vertex = original.add_vertex(Vec3::ZERO).unwrap();
        original.add_edge(vertex, vertex).unwrap();
        let input_edge = original.add_edge(vertex, vertex).unwrap();
        original.add_edgeuse_record(Edgeuse::default()).unwrap();
        let input_edgeuse = original
            .add_edgeuse_record(Edgeuse {
                edge: Some(input_edge),
                ..Edgeuse::default()
            })
            .unwrap();

        let mut offset = Brep::new();
        let shell = offset.add_shell().unwrap();
        let face = offset.add_face(shell).unwrap();
        let vertex = offset.add_vertex(Vec3::ZERO).unwrap();
        let edge = offset.add_edge(vertex, vertex).unwrap();
        let first = offset
            .add_edgeuse_record(Edgeuse {
                edge: Some(edge),
                owner: EdgeuseOwner::Shell(Some(shell)),
                ..Edgeuse::default()
            })
            .unwrap();
        let mate = offset
            .add_edgeuse_record(Edgeuse {
                edge: Some(edge),
                owner: EdgeuseOwner::Shell(Some(shell)),
                ..Edgeuse::default()
            })
            .unwrap();
        offset.edge_mut(edge).unwrap().edgeuses = vec![first, mate];
        // Input and intermediate ids deliberately differ, so copying the intermediate
        // entity into Site fails the regression.
        assert_ne!(face, input_face);
        assert_ne!(edge, input_edge);
        assert_ne!(first, input_edgeuse);
        let mut executive =
            OffsetExecutive::new(OffsetOperation::SolidOffset, 1.0, original.tolerance());
        executive.relate_faceuse(input_faceuse, face);
        executive.relate_edgeuses(input_edgeuse, first);
        (
            executive, original, offset, face, first, input_face, input_edge,
        )
    }

    /// In a local operation, the gap search never reads an offset face whose source keeps its
    /// surface and every edge and vertex: its loops are the input's own and have no gap
    /// (#27064). Here the face has no face use, which the search reports for a face it reads;
    /// a kept one is passed over.
    #[test]
    fn the_gap_search_passes_over_kept_faces() {
        use crate::geom::attribute::{AttributeStore, ObjectKey};
        use crate::geom::object::ObjectRef;
        use crate::topology::{FaceuseId, RegionId};

        let mut kernel = Kernel::default();
        let original = Brep::new();
        let mut b = Brep::new();
        let shell = b.add_shell().unwrap();
        let face = b.add_face(shell).unwrap();
        let mut records = crate::topology::topology::NotifyRecords::new();
        let mut attributes = AttributeStore::default();
        let dummy = ObjectRef {
            key: ObjectKey(1),
            type_code: 0,
        };
        let key_of = |_: EntityRef| dummy;
        let curve_ref = |_: EdgeId, _: i64| dummy;
        let source_lists = |_: bool, _: RegionId| [dummy, dummy];
        let mut notifications = OffsetNotifications {
            records: &mut records,
            attributes: &mut attributes,
            original_key_of: &key_of,
            result_key_of: &key_of,
            original_curve_ref: &curve_ref,
            result_curve_ref: &curve_ref,
            boolean_source_lists: &source_lists,
            result_brep: dummy,
            merge_identities: None,
        };
        let source_fu = FaceuseId::from_index(0);
        let mut exec = OffsetExecutive::new(OffsetOperation::LocalOperation, 0.0, 1.0e-6);
        exec.relate_faceuse(source_fu, face);
        let mut search = |exec: &mut OffsetExecutive, b: &mut Brep| {
            let (mut closed, mut segments) = (Vec::new(), Vec::new());
            let r = exec.close_gaps_of_faces(
                &mut kernel,
                &original,
                b,
                1.0e-6,
                &mut notifications,
                &mut closed,
                &mut segments,
            );
            (r, closed.len(), segments.len())
        };
        // a face that is not kept is read
        assert!(search(&mut exec, &mut b).0.is_err());
        exec.kept_faceuses.insert(source_fu);
        assert_eq!(search(&mut exec, &mut b), (Ok(()), 0, 0));
    }

    /// A gap the search cannot close is a defect of the search (the gaps are in the offset
    /// loops the kernel built), naming the input's face and its numbers, with the status
    /// (`SM_ERR`) of the stage failure it replaced and where the search stood; a reviewed
    /// defect of the search keeps the same status and site.
    #[test]
    fn a_gap_the_search_cannot_close_is_a_defect_with_its_numbers_and_status() {
        let (executive, original, offset, face, edgeuse, input_face, input_edge) = mapped_gap();
        let point = Point3::new(1.0, 2.0, 3.0);
        let site = executive.gap_site(&original, &offset, face, Some(edgeuse), Some(point));
        let ambiguous = OffsetFailure::LoopGapEndsAmbiguous {
            face: executive.original_face(&original, face),
            end_distance: 2e-5,
            start_distance: 3e-5,
            tolerance: 1e-4,
        };
        let e = gap_failure(ambiguous, site);
        assert_eq!(e.offset_failure(), Some(&ambiguous));
        assert_eq!(e.kind(), crate::error::ErrorKind::StageFailed);
        assert!(e.is_defect());
        assert!(!e.is_refusal());
        assert_eq!(e.entity(), Some(EntityRef::Face(input_face)));
        assert_eq!(
            e.to_string(),
            format!(
                "{OP}: stage_failed: a gap in an offset face's loop has no one end at the vertex \
                 its edges share: its ends are 2e-5 and 3e-5 from it, against 1e-4 \
                 (face {}) at {}",
                input_face.index(),
                e.site().unwrap()
            )
        );
        let defect = gap_failure(OffsetFailure::Defect { why: "x" }, site);
        assert!(defect.is_defect());
        // the search's other named failures are defects too (#21059)
        for other in [
            OffsetFailure::LoopGapPassLimit {
                face: executive.original_face(&original, face),
                limit: MAX_GAP_PASSES,
            },
            OffsetFailure::SplitAtEdgeEnd {
                face: executive.original_face(&original, face),
                vertex_tolerance: 1e-5,
            },
        ] {
            let other = gap_failure(other, site);
            assert_eq!(other.kind(), crate::error::ErrorKind::StageFailed);
            assert!(other.is_defect() && !other.is_refusal(), "{other}");
            assert_eq!(other.upstream_status(), Some(crate::error::SM_ERR));
        }
        for failure in [&e, &defect] {
            assert_eq!(failure.operation(), OP);
            assert_eq!(failure.upstream_status(), Some(crate::error::SM_ERR));
            assert!(failure.is_status_answer());
            let site = failure.site().unwrap();
            assert_eq!(site.edge.map(TargetEdge::id), Some(input_edge));
            assert_eq!(site.face.map(TargetFace::id), Some(input_face));
            assert_eq!(site.at, Some(point));
        }
    }

    /// Review of #26541 (CodeRabbit): the limit bounds the passes that close something. A
    /// face that closes in exactly `MAX_GAP_PASSES` passes needs one more pass, to see that
    /// nothing is left, and that pass is not refused; only a pass past it that closes
    /// something again is.
    #[test]
    fn a_face_closed_in_the_last_allowed_pass_is_not_refused_for_the_pass_that_checks_it() {
        assert!(
            !gap_passes_exceeded(MAX_GAP_PASSES),
            "the last closing pass"
        );
        assert!(
            !gap_passes_exceeded(MAX_GAP_PASSES + 1),
            "the pass that finds nothing left"
        );
        assert!(gap_passes_exceeded(MAX_GAP_PASSES + 2));
    }

    #[test]
    fn a_gap_failure_maps_an_edgeuse_mate_to_the_input_edge() {
        let (mut executive, original, offset, face, edgeuse, _, input_edge) = mapped_gap();
        let source = executive.edgeuse_to_edgeuses.firsts(edgeuse)[0];
        executive
            .edgeuse_to_edgeuses
            .remove_pair(source, edgeuse)
            .unwrap();
        let mate = required_mate(&offset, edgeuse).unwrap();
        executive.relate_edgeuses(source, mate);
        let site = executive.gap_site(&original, &offset, face, Some(edgeuse), None);
        assert_eq!(site.edge.map(TargetEdge::id), Some(input_edge));
    }

    #[test]
    fn a_gap_failure_never_guesses_among_input_entities() {
        let (mut executive, mut original, offset, face, edgeuse, _, _) = mapped_gap();
        let shell = original.add_shell().unwrap();
        let other_face = original.add_face(shell).unwrap();
        let other_faceuse = original
            .add_faceuse_record(Faceuse {
                face: Some(other_face),
                ..Faceuse::default()
            })
            .unwrap();
        executive.relate_faceuse(other_faceuse, face);
        let vertex = original.add_vertex(Vec3::ZERO).unwrap();
        let other_edge = original.add_edge(vertex, vertex).unwrap();
        let other_edgeuse = original
            .add_edgeuse_record(Edgeuse {
                edge: Some(other_edge),
                ..Edgeuse::default()
            })
            .unwrap();
        executive.relate_edgeuses(other_edgeuse, edgeuse);
        let point = Point3::new(1.0, 2.0, 3.0);
        let site = executive.gap_site(&original, &offset, face, Some(edgeuse), Some(point));
        assert!(site.edge.is_none());
        assert!(site.face.is_none());
        assert_eq!(site.at, Some(point));
    }

    use crate::nurbs::crv_basic::Curve as NurbCurve;
    use crate::nurbs::math::{CPoint, NOW};

    /// A non-rational 3D B-spline of degree `p` through control points `points` on `knots`.
    fn spline(points: &[[f64; 3]], p: usize, knots: &[f64]) -> BSplineCurve {
        let pw = points
            .iter()
            .map(|&[x, y, z]| CPoint::new(x, y, z, NOW))
            .collect();
        BSplineCurve::from_nurb(NurbCurve::new(pw, p, knots.to_vec()).unwrap(), 3, false)
    }

    /// The surface `z = q(x)`, `q(x) = x (x - 1/4) (x - 1/2) (x - 3/4) (x - 1)`, extruded
    /// along y over `[0, 1] x [-1, 1]`: one Bézier patch of degree 5 by 1, its control points'
    /// heights `q`'s Bernstein coefficients `b_i = Σ_(j <= i) C(i, j) / C(5, j) a_j`.
    fn quintic_extrusion() -> Surface {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::srf_basic::Surface as NurbSurface;
        // q's power coefficients a_0..a_5, from its roots
        let mut a = vec![1.0_f64];
        for r in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let mut next = vec![0.0; a.len() + 1];
            for (j, &c) in a.iter().enumerate() {
                next[j + 1] += c;
                next[j] -= r * c;
            }
            a = next;
        }
        let choose = |n: usize, k: usize| -> f64 {
            (0..k).fold(1.0, |acc, i| acc * (n - i) as f64 / (i + 1) as f64)
        };
        let net: Vec<Vec<CPoint>> = (0..=5)
            .map(|i| {
                let b: f64 = (0..=i).map(|j| choose(i, j) / choose(5, j) * a[j]).sum();
                [-1.0, 1.0]
                    .iter()
                    .map(|&y| CPoint::new(i as f64 / 5.0, y, b, NOW))
                    .collect()
            })
            .collect();
        let nurb = NurbSurface::new(
            net,
            5,
            1,
            vec![0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        Surface::from(BSplineSurface::from_nurb(nurb, false))
    }

    /// Review r4674266684: the straight bridge along `z = 0` from `x = 0` to `x = 1` meets
    /// the quintic extrusion at both ends and at all three probes (its quarters, roots of
    /// `q`), yet leaves it between them by up to about `|q(0.1)| = 0.0035`: it is not on the
    /// surface. A chord along the extrusion's ruling at a root, and a chord in a plane, are.
    #[test]
    fn a_chord_on_a_surface_at_its_probes_only_is_not_a_straight_bridge() {
        let k = Kernel::default();
        let tol = 1.0e-3;
        let surface = quintic_extrusion();
        let domain = surface.natural_uv_domain_with_nurb(&k).unwrap();
        let chord = BSplineCurve::create_line_segment(
            3,
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
        )
        .unwrap();
        // every probe is on the surface: the probes alone took this chord
        for x in [0.25, 0.5, 0.75] {
            let sols = global_point_solve_starts(
                &k,
                &surface,
                &domain,
                SolverOperation::Minimize,
                Point3::new(x, 0.0, 0.0),
                tol,
                SolutionRequested::Single,
            )
            .unwrap();
            assert!(
                sols[0].solution_value <= 1.0e-9,
                "{x}: {}",
                sols[0].solution_value
            );
        }
        assert!(!chord_on_surface(&k, &surface, &domain, &chord, tol, false).unwrap());

        let ruling = BSplineCurve::create_line_segment(
            3,
            Point3::new(0.5, -0.5, 0.0),
            Point3::new(0.5, 0.5, 0.0),
        )
        .unwrap();
        assert!(chord_on_surface(&k, &surface, &domain, &ruling, tol, false).unwrap());

        let mut plane = Plane::new(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_points(Point2::new(-2.0, -2.0), Point2::new(2.0, 2.0)),
        );
        plane.make_nurb().unwrap();
        let plane = Surface::from(plane);
        let plane_domain = plane.natural_uv_domain_with_nurb(&k).unwrap();
        assert!(chord_on_surface(&k, &plane, &plane_domain, &chord, tol, false).unwrap());
    }

    /// Review r4674266697: of a plane's sections through both ends, one held by the plane
    /// and one whose piece leaves it, the held one is the bridge in either order; two held
    /// pieces leave it ambiguous.
    #[test]
    fn a_section_the_plane_does_not_hold_never_makes_the_bridge_ambiguous() {
        let k = Kernel::default();
        let tol = 1.0e-4;
        let ends = [Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)];
        let off = |p: Point3| p.z.abs();
        let held = Curve::from(spline(
            &[[-0.5, 0.0, 0.0], [1.5, 0.0, 0.0]],
            1,
            &[0.0, 0.0, 1.0, 1.0],
        ));
        // through both ends, bowing up off the plane between them
        let leaving = Curve::from(spline(
            &[
                [-0.5, 0.0, 0.0],
                [0.0, 0.0, 0.0],
                [0.5, 0.0, 0.5],
                [1.0, 0.0, 0.0],
                [1.5, 0.0, 0.0],
            ],
            1,
            &[0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0],
        ));
        let other_held = Curve::from(spline(
            &[[-1.0, 0.0, 0.0], [2.0, 0.0, 0.0]],
            1,
            &[0.0, 0.0, 1.0, 1.0],
        ));
        for curves in [
            vec![held.clone(), leaving.clone()],
            vec![leaving.clone(), held.clone()],
        ] {
            let Held::One(piece) = held_section(&k, &curves, ends, &off, tol).unwrap() else {
                panic!("the held section is the bridge");
            };
            let ivl = piece.natural_interval();
            assert!(piece.evaluate_point(ivl.min()).unwrap().distance(ends[0]) <= tol);
            assert!(piece.evaluate_point(ivl.max()).unwrap().distance(ends[1]) <= tol);
        }
        assert!(matches!(
            held_section(&k, std::slice::from_ref(&leaving), ends, &off, tol).unwrap(),
            Held::None
        ));
        assert!(matches!(
            held_section(&k, &[held, leaving, other_held], ends, &off, tol).unwrap(),
            Held::Two
        ));
    }

    /// Review r4674266691: only the typed empty result passes a plane over; any other
    /// failure of the intersection is no "no section".
    #[test]
    fn only_an_empty_intersection_is_no_section() {
        let op = "test";
        assert!(is_no_section(&SolidError::intersect(
            op,
            IntersectFailure::NoIntersection
        )));
        assert!(!is_no_section(&SolidError::intersect(
            op,
            IntersectFailure::UvPolygonNotInDomain
        )));
        assert!(!is_no_section(&SolidError::invalid_input(
            op,
            "not an intersection"
        )));
    }

    /// Review r4674266706: a curved gap segment is bordered by an edge with the same ends
    /// only where the edge's curve runs along it (here the same arc, run the other way); a
    /// straight edge between the same ends, 0.1 from the arc's middle, is no border.
    #[test]
    fn a_curved_segment_is_bordered_only_by_an_edge_along_it() {
        let tol = 1.0e-4;
        let knots = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let arc = spline(
            &[[0.0, 0.0, 0.0], [0.5, 0.2, 0.0], [1.0, 0.0, 0.0]],
            2,
            &knots,
        );
        let back = spline(
            &[[1.0, 0.0, 0.0], [0.5, 0.2, 0.0], [0.0, 0.0, 0.0]],
            2,
            &knots,
        );
        let chord = spline(
            &[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]],
            1,
            &[0.0, 0.0, 1.0, 1.0],
        );
        let mut b = Brep::new();
        let v0 = b.add_vertex(Vec3::new(0.0, 0.0, 0.0)).unwrap();
        let v1 = b.add_vertex(Vec3::new(1.0, 0.0, 0.0)).unwrap();
        let mut edge_of = |c: BSplineCurve| {
            let e = b.add_edge(v1, v0).unwrap();
            let rec = b.edge_mut(e).unwrap();
            rec.interval = c.natural_interval();
            rec.curve = Some(Curve::from(c));
            e
        };
        let (along, across) = (edge_of(back), edge_of(chord));
        assert!(curved_side_coincides(&b, along, &arc, tol).unwrap());
        assert!(!curved_side_coincides(&b, across, &arc, tol).unwrap());
    }

    /// Review r4674266724: an arc from `(0, 0)` to `(2, 0)` through height 1 (a parabola,
    /// control point `(1, 2)`), closed back along its chord, bounds `4/3` (two thirds of base
    /// times height), though its corners are collinear. A polyline's part is Newell's sum.
    #[test]
    fn a_curved_side_bounds_area_its_corners_do_not() {
        let origin = Point3::new(0.0, 0.0, 0.0);
        let arc = spline(
            &[[0.0, 0.0, 0.0], [1.0, 2.0, 0.0], [2.0, 0.0, 0.0]],
            2,
            &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        );
        let part = curved_area_vector(origin, &arc).unwrap().unwrap();
        // the arc runs clockwise about +z, and the chord back through the origin adds nothing
        assert!((part.twice_area - Vec3::new(0.0, 0.0, -8.0 / 3.0)).length() <= 1.0e-14);
        assert!(
            part.rounding > 0.0 && part.rounding < 1.0e-12,
            "{}",
            part.rounding
        );
        assert!(part.length >= 2.0 * 5.0_f64.sqrt() - 1.0e-12);
        let polyline = spline(
            &[[0.0, 0.0, 0.0], [1.0, 1.0, 0.0], [2.0, 0.0, 0.0]],
            1,
            &[0.0, 0.0, 0.5, 1.0, 1.0],
        );
        let part = curved_area_vector(origin, &polyline).unwrap().unwrap();
        assert!((part.twice_area - Vec3::new(0.0, 0.0, -2.0)).length() <= 1.0e-14);
    }

    /// Review r4712105664: an edge closed on both its sides is one original edge closed from
    /// both faces along it. Two offset faces whose original faces share two edges, each
    /// closing a different one, closed no edge between them; closing the same one, they did.
    #[test]
    fn a_closure_is_matched_across_only_by_its_own_original_edge() {
        let mut original = Brep::new();
        let shell = original.add_shell().unwrap();
        let (fa, fb) = (
            original.add_face(shell).unwrap(),
            original.add_face(shell).unwrap(),
        );
        let v = original.add_vertex(Vec3::ZERO).unwrap();
        let (e1, e2) = (
            original.add_edge(v, v).unwrap(),
            original.add_edge(v, v).unwrap(),
        );
        let mut offset = Brep::new();
        let shell = offset.add_shell().unwrap();
        let (oa, ob) = (
            offset.add_face(shell).unwrap(),
            offset.add_face(shell).unwrap(),
        );
        let original_of = |f: FaceId| -> Result<Option<FaceId>> {
            Ok([(oa, fa), (ob, fb)]
                .into_iter()
                .find_map(|(o, f0)| (o == f).then_some(f0)))
        };
        let same = [(oa, Some((e1, fb))), (ob, Some((e1, fa)))];
        let got = closed_back_across(&same, oa, (e1, fb), fa, original_of).unwrap();
        assert_eq!(
            got,
            Some(ob),
            "the same original edge closed from both sides"
        );
        let different = [(oa, Some((e1, fb))), (ob, Some((e2, fa)))];
        let got = closed_back_across(&different, oa, (e1, fb), fa, original_of).unwrap();
        assert_eq!(got, None, "two original edges, each closed from one side");
    }

    /// The plane curve `(t, y(t), 0)` on `[0, 1]` as one Bézier curve of `y`'s degree, `y`
    /// given by its power coefficients `a_0..a_n` (`n >= 1`): control points
    /// `(i / n, Σ_(j <= i) C(i, j) / C(n, j) a_j, 0)`.
    fn plane_bezier(a: &[f64]) -> BSplineCurve {
        let n = a.len() - 1;
        let choose = |n: usize, k: usize| -> f64 {
            (0..k).fold(1.0, |acc, i| acc * (n - i) as f64 / (i + 1) as f64)
        };
        let points: Vec<[f64; 3]> = (0..=n)
            .map(|i| {
                let y = (0..=i).map(|j| choose(i, j) / choose(n, j) * a[j]).sum();
                [i as f64 / n as f64, y, 0.0]
            })
            .collect();
        let knots: Vec<f64> = [0.0, 1.0]
            .iter()
            .flat_map(|&k| std::iter::repeat_n(k, n + 1))
            .collect();
        spline(&points, n, &knots)
    }

    /// The power coefficients of the product of the polynomials `factors` (each by its power
    /// coefficients).
    fn product(factors: &[Vec<f64>]) -> Vec<f64> {
        factors.iter().fold(vec![1.0], |acc, f| {
            let mut out = vec![0.0; acc.len() + f.len() - 1];
            for (i, &x) in acc.iter().enumerate() {
                for (j, &y) in f.iter().enumerate() {
                    out[i + j] += x * y;
                }
            }
            out
        })
    }

    /// Review r4712105683: straightness is certified over the whole curve, not at samples.
    /// With `q(t) = t (t - 1/4) (t - 1/2) (t - 3/4) (t - 1)`, `(t, 256 q, 0)` meets the chord at
    /// the quarters and `(t, 10^4 q^2, 0)` does too, tangent to it there, yet both leave it
    /// between (by about `0.82` and `0.10` at `t = 1/8`): neither is squeezed. A degree 1
    /// line and a cubic with collinear, unevenly spaced control points are straight.
    #[test]
    fn a_curve_bending_between_samples_is_not_squeezed() {
        let tol = 1.0e-6;
        let q: Vec<Vec<f64>> = [0.0, 0.25, 0.5, 0.75, 1.0]
            .iter()
            .map(|&r| vec![-r, 1.0])
            .collect();
        // `scale q^power`
        let scaled = |scale: f64, power: usize| {
            let mut factors = vec![vec![scale]];
            for _ in 0..power {
                factors.extend(q.iter().cloned());
            }
            product(&factors)
        };
        for (name, a, bulge) in [
            ("256 q", scaled(256.0, 1), 0.82),
            ("1e4 q^2", scaled(1.0e4, 2), 0.10),
        ] {
            let c = plane_bezier(&a);
            let y = c.evaluate_point(0.125).unwrap().y;
            assert!((y.abs() - bulge).abs() < 0.01, "{name}: {y} at t = 1/8");
            let straight = squeezes_to_its_vertex(&Curve::from(c), tol).unwrap();
            assert!(!straight, "{name} bends between its samples");
        }
        let line = spline(
            &[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]],
            1,
            &[0.0, 0.0, 1.0, 1.0],
        );
        let cubic = spline(
            &[
                [0.0, 0.0, 0.0],
                [0.1, 0.0, 0.0],
                [0.7, 0.0, 0.0],
                [1.0, 0.0, 0.0],
            ],
            3,
            &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        );
        for (name, c) in [("line", line), ("collinear cubic", cubic)] {
            let straight = squeezes_to_its_vertex(&Curve::from(c), tol).unwrap();
            assert!(straight, "a {name} is straight");
        }
    }

    /// Review r4712105664: an edge whose vertices met is squeezed out only where it is
    /// straight; an arc between the same ends can still bound the face.
    #[test]
    fn only_a_straight_edge_is_squeezed_into_its_vertex() {
        let tol = 1.0e-6;
        let arc = spline(
            &[[0.0, 0.0, 0.0], [0.5, 0.2, 0.0], [1.0, 0.0, 0.0]],
            2,
            &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        );
        let chord = spline(
            &[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]],
            1,
            &[0.0, 0.0, 1.0, 1.0],
        );
        assert!(!squeezes_to_its_vertex(&Curve::from(arc), tol).unwrap());
        assert!(squeezes_to_its_vertex(&Curve::from(chord), tol).unwrap());
    }

    /// solidcore#3776: three of a corner's four faces meet on its offset where each of them
    /// decides there what is inside. Tried on every corner with at most one edge unlike the
    /// others, the inside written out as what its faces' inner sides make.
    #[test]
    fn a_corner_opens_where_three_faces_each_decide_what_is_inside() {
        let edges: Vec<CornerEdge> = (0..4)
            .map(|i| CornerEdge {
                of: [i, (i + 1) % 4],
                along: Vec3::new(1.0, 0.0, 0.0),
            })
            .collect();
        for most in [true, false] {
            for odd in [None, Some(0), Some(1), Some(2), Some(3)] {
                let convex: Vec<Option<bool>> =
                    (0..4).map(|i| Some(most != (odd == Some(i)))).collect();
                // two faces at a convex edge keep what is in both, at a concave one what is in
                // either
                let inside = |sides: [bool; 4]| {
                    let join = |a: bool, b: bool, both: bool| if both { a && b } else { a || b };
                    let first = odd.unwrap_or(0);
                    let at = |i: usize| sides[(first + i) % 4];
                    let pair = join(at(0), at(1), most != odd.is_some());
                    join(join(pair, at(2), most), at(3), most)
                };
                for other in 0..4 {
                    let decides = |side: bool| {
                        (0..4).filter(|&i| i != other).all(|i| {
                            (0..16).any(|bits: u8| {
                                let mut a: [bool; 4] = std::array::from_fn(|k| bits >> k & 1 == 1);
                                a[other] = side;
                                let mut b = a;
                                b[i] = !a[i];
                                inside(a) != inside(b)
                            })
                        })
                    };
                    assert_ne!(decides(true), decides(false), "{convex:?} {other}");
                    let side = side_of_other(&edges, &convex, other);
                    assert_eq!(side, Some(decides(true)), "{convex:?} {other}");
                }
            }
        }
        let two = [Some(true), Some(false), Some(true), Some(false)];
        assert_eq!(side_of_other(&edges, &two, 0), None);
    }
    /// The plane z = 3, the plane through (c, 2, 3) leaning `lean` from it about x, and the
    /// plane x = c meet in (c, 2, 3), with `|det|` = `lean`: (0, 0, 1) · ((0, lean, 1) ×
    /// (1, 0, 0)) = (0, 0, 1) · (0, 1, -lean) = -lean. `S` is 3 + (2 lean + 3) + c and `R` is
    /// c + 5.
    ///
    /// 12 m out, c = 12000, 64 ε (S + R) = 64 × 2.22e-16 × 24011 = 3.4e-10, so within 1e-4 the
    /// point is fixed down to a lean of 3.4e-6: at 1e-5 it is taken, known to ε (S + R) / det
    /// = 5.3e-7, and at 1e-6 and at 2e-12, what rounding leaves between two pieces of one
    /// plane there, it is not, though `three_planes` gives one for both. At c = 1, 64 ε (S + R)
    /// = 64 × 2.22e-16 × 13 = 1.8e-13, and a lean of 1e-8 is taken where 2e-12 is still not.
    /// Planes square to each other are taken at any of these.
    ///
    /// The planes y = 0 and z = 0 are stored at the origin, and a third through (100, 0, 0)
    /// lies 1e-10 beside their line, its normal (1e-10, 1, 0): `|det|` = 1e-10 and `S` =
    /// 1e-10 × 100 = 1e-8, so by `S` alone the point (100, 0, 0) would be taken within 8e-5
    /// (1.4e-22 against 8e-15). But a rounding of 1e-16 in that normal is 1e-6 of `det` and
    /// moves the point by 1e-4. With `R` = 100, 64 ε (S + R) = 1.4e-12 and it is not taken.
    #[test]
    fn three_planes_fix_a_point_only_where_their_rounding_leaves_it_within_the_tolerance() {
        let planes = |c: f64, lean: f64| {
            let at = Point3::new(c, 2.0, 3.0);
            [
                (at, Vec3::new(0.0, 0.0, 1.0)),
                (at, Vec3::new(0.0, lean, 1.0)),
                (at, Vec3::new(1.0, 0.0, 0.0)),
            ]
        };
        for (c, taken, left) in [(12000.0, 1e-5, 1e-6), (1.0, 1e-8, 2e-12)] {
            let at = Point3::new(c, 2.0, 3.0);
            let found = three_planes_within(planes(c, taken), 1e-4).unwrap();
            assert!(found.distance(at) < 1e-6, "{c}: {found:?}");
            for lean in [left, 2e-12] {
                assert!(three_planes(planes(c, lean)).is_some(), "{c} {lean}");
                assert!(
                    three_planes_within(planes(c, lean), 1e-4).is_none(),
                    "{c} {lean}"
                );
            }
            let square = [
                (at, Vec3::new(0.0, 0.0, 1.0)),
                (at, Vec3::new(0.0, 1.0, 0.0)),
                (at, Vec3::new(1.0, 0.0, 0.0)),
            ];
            assert_eq!(three_planes_within(square, 1e-4), three_planes(square));
            assert!(three_planes(square).unwrap().distance(at) < 1e-12);
        }
        let far = [
            (Point3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)),
            (Point3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0)),
            (Point3::new(100.0, 0.0, 0.0), Vec3::new(1e-10, 1.0, 0.0)),
        ];
        assert!(three_planes(far).is_some());
        assert!(three_planes_within(far, 8e-5).is_none());
        // a plane that is not a number fixes no point
        let mut broken = planes(1.0, 1.0);
        broken[1].1 = Vec3::new(f64::NAN, 0.0, 1.0);
        assert!(three_planes_within(broken, 1e-4).is_none());
    }
}
