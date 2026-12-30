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

use super::crossing_loops::BridgeCrossing;
use super::p1::{forget_seconds, OffsetExecutive, OffsetOperation};
use super::p2::OffsetNotifications;
use crate::curve::crv_on_surf::CrvOnSurf;
use crate::curve::curve::p1::GlobalPointSolveOptions;
use crate::curve::curve::p8::curves_stay_within;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::intersect::IntersectFailure;
use crate::error::offset::OffsetFailure;
use crate::error::{EntityRef, Failure, Result, Site, SolidError, TargetEdge, TargetFace};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::object::ObjectRef;
use crate::geom::tol::contact_reach;
use crate::heal::curve_cusps::{heal_trim_cusps, Growth, HealedTrim};
use crate::kernel::Kernel;
use crate::math::{det, max2, Point2, Point3, Vec2, Vec3, EFF_ZERO, EFF_ZERO_SQRT};
use crate::nurbs::b_spline_curve::p2::ControlPointForm;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface::p1::SurfParamType;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side;
use crate::nurbs::math::gamma;
use crate::offset::offset_geometry_creation::same_curve_within;
use crate::query::curve_surface_gap::{point_face_gap_bound, point_surface_gap_bound};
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
use crate::topology::brep::validation::{ball_clears_face, ball_meets_face, tube_clears_face};
use crate::topology::edge::{self, NotificationStores, NotifyState, SetCurveOptions};
use crate::topology::edgeuse::{p1 as eu, p3 as eu3};
use crate::topology::face::{p2 as face2, p3 as face3, p4 as face4};
use crate::topology::{
    vertexuse, Brep, EdgeId, EdgeuseId, FaceId, VertexId, VertexuseId, VertexuseOwner,
};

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
    /// (not upstream, #34749) The same as [`Self::PastTenTolerances`], each with a bridge however
    /// short, none by its vertex's grown tolerance: for a shell whose faces did not merge with a
    /// corner grown so. That is the closing of every gap without #34749, so a shell that builds
    /// with it is not lost to the growing.
    BridgedPastTenTolerances,
}

impl LoopGaps {
    /// The widest gap left open beside edges of tolerance `edge_tolerance`.
    fn left_open(self, edge_tolerance: f64) -> f64 {
        match self {
            Self::PastTenTolerances | Self::BridgedPastTenTolerances => 10.0 * edge_tolerance,
            Self::PastTolerance => edge_tolerance,
        }
    }

    /// Whether a gap past `tol` whose ends lie `to_vertex` from their vertex is left to the vertex's
    /// own tolerance `vertex_tolerance`: both ends within it. In the run that closes the narrow gaps
    /// too, one with an end at the vertex is bridged instead, and in the run that grows no corner
    /// every one is.
    fn covered(self, to_vertex: [f64; 2], tol: f64, vertex_tolerance: f64) -> bool {
        let [one, other] = to_vertex;
        let bridged = match self {
            Self::PastTenTolerances => false,
            Self::PastTolerance => (one <= tol) != (other <= tol),
            Self::BridgedPastTenTolerances => true,
        };
        !bridged && one <= vertex_tolerance && other <= vertex_tolerance
    }

    /// Whether the scan sees a joint's gap of length `gap` now and would pass it over once an edge's
    /// tolerance is raised: `tol` and `vertex_tolerance` before and after the raise.
    /// Pinned by `a_raise_that_covers_the_far_joint_hides_it`.
    fn hidden(
        self,
        gap: f64,
        to_vertex: [f64; 2],
        [before, after]: [f64; 2],
        [own, raised]: [f64; 2],
    ) -> bool {
        let covered = |tol, vertex_tolerance| self.covered(to_vertex, tol, vertex_tolerance);
        gap > before && !covered(before, own) && (gap <= after || covered(after, raised))
    }
}

/// How [`OffsetExecutive::close_loop_gap`] closed a gap.
enum GapClosed {
    /// By a segment added to the loop: its ends as the loop runs, and its curve where it is not
    /// straight.
    Bridged(Point3, Point3, Option<BSplineCurve>),
    /// By an edge cut back or squeezed out.
    Trimmed,
    /// By the vertex's grown tolerance: no edge changed.
    Covered,
}

impl GapClosed {
    /// What the corner's cap is told of a gap between `ends`: the segment, or where `cut_off_counts`
    /// the stretch that a trim cut off. A gap that the vertex covers leaves neither: every edge
    /// still runs its full length (#39522 review).
    /// Pinned by `a_gap_the_vertex_covers_is_no_stretch_cut_off`.
    fn stretch(
        self,
        ends: (Point3, Point3),
        cut_off_counts: bool,
    ) -> Option<(Point3, Point3, Option<BSplineCurve>)> {
        match self {
            Self::Bridged(from, to, bridge) => Some((from, to, bridge)),
            Self::Trimmed => cut_off_counts.then_some((ends.0, ends.1, None)),
            Self::Covered => None,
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

/// (#35649 review) Whether `e` ends a gap's certification with itself: a stop, a defect of the
/// kernel or a part of it not written. The bridge tried instead would hide it, and the refusal
/// after that would name no cause. Any other error only leaves the gap without its proof.
/// Pinned by `a_defect_met_while_a_gap_is_certified_is_the_answer`.
fn ends_the_cover(e: &SolidError) -> bool {
    e.is_cancelled() || e.is_out_of_fuel() || e.is_defect() || e.is_unported()
}

/// Not upstream (#35649 review): the largest distance vertex `v`, at `p`, must cover once a loop
/// gap ending at `gap_end` is closed by its tolerance, each a bound worked out from computed
/// points as the boolean's `certified_vertex_gaps` takes them: the gap, the distance between
/// `p` and `gap_end` plus its rounding (`gamma(8)` of the two points' magnitudes); and `p`'s
/// distance from each face at `v`, bounded above at a witness, the face's surface at the
/// vertex's own UV point there (`compute_uv_point`, the projection the vertex's uses are given;
/// the surface's nearest point is no farther), enclosed with its rounding by
/// [`point_face_gap_bound`] (#35649 review: a bare evaluation carries no error radius). A face's
/// surface can end short of the vertex here, as its trims run on past it and the offset lengthens it
/// only once the loops are closed: there the witness is a trim's end at the vertex, on the lengthened
/// surface `extension` gives ([`gap_past_the_end`]). `None` when a face at `v` has no surface, its UV
/// point cannot be worked out or its distance cannot be enclosed: the gap is then not certified, and
/// the caller bridges it.
///
/// Pinned by `a_gap_cover_takes_the_vertex_off_its_face_into_account`: a vertex 0.0003 mm off
/// its face, at a gap of 0.0001 mm, needs a cover of 0.0003 mm; twice the gap alone would leave
/// the face outside half the vertex's tolerance.
///
/// # Errors
///
/// Those of the topology reads, and of the proof where they say nothing of the gap
/// ([`ends_the_cover`]).
fn certified_gap_cover(
    kernel: &Kernel,
    b: &mut Brep,
    v: VertexId,
    p: Point3,
    gap_end: Point3,
    extension: &mut dyn FnMut(&Brep, FaceId) -> Result<Option<Surface>>,
) -> Result<Option<f64>> {
    const OP: &str = "step_gaps::certified_gap_cover";
    let rounded = |q: Point3| p.distance(q) + gamma(8) * (p.length() + q.length());
    let mut cover = rounded(gap_end);
    for vu in crate::topology::vertex::vertexuses(b, v)? {
        kernel.check_cancelled(OP)?;
        if vertexuse::is_shell_vertexuse(b, vu)? {
            continue;
        }
        let Some(fu) = vertexuse::faceuse(b, vu)? else {
            continue;
        };
        let Some(g) = b.faceuse(fu)?.face else {
            return Ok(None);
        };
        let own = vertexuse::compute_uv_point(kernel, b, vu, false)
            .and_then(|uv| point_face_gap_bound(kernel, b, g, p, uv));
        let own = unless_it_ends(own)?;
        let past = unless_it_ends(gap_past_the_end(kernel, b, vu, g, p, extension))?;
        // (each bounds the distance from above, so the smaller one does)
        let face_gap = match (own, past) {
            (Some(own), Some(past)) => own.min(past),
            (Some(gap), None) | (None, Some(gap)) => gap,
            (None, None) => return Ok(None),
        };
        cover = max2(cover, face_gap);
    }
    Ok(Some(cover))
}

/// A bound for [`certified_gap_cover`], or `None` where it was refused; an error that ends the
/// certification ([`ends_the_cover`]) is passed on.
fn unless_it_ends(bound: Result<Option<f64>>) -> Result<Option<f64>> {
    match bound {
        Err(e) if ends_the_cover(&e) => Err(e),
        bound => Ok(bound.ok().flatten()),
    }
}

/// Not upstream (#35649): the distance of `p` from face `g`'s surface as lengthened, where the trims
/// that meet at the vertex use `vu` end past the surface's own domain; `None` where neither does. The
/// lengthened surface is the one the face is given once its loops are closed
/// (`extend_result_faces_prefix`), on the same parameters, so a trim's end is a point of it. The
/// surface as it stands ends short of the vertex, and its nearest point says nothing of the face: at a
/// corner of a crowned five-sided patch, offset by 15.8 mm, that point lies 0.65 mm away.
///
/// Pinned by `a_gap_cover_is_measured_on_the_surface_the_face_will_have` and the engine's
/// `walls_of_crowned_five_sided_patches_add_up`.
fn gap_past_the_end(
    kernel: &Kernel,
    b: &mut Brep,
    vu: VertexuseId,
    g: FaceId,
    p: Point3,
    extension: &mut dyn FnMut(&Brep, FaceId) -> Result<Option<Surface>>,
) -> Result<Option<f64>> {
    let VertexuseOwner::Edgeuse(Some(next)) = b.vertexuse(vu)?.owner else {
        return Ok(None);
    };
    let Some(surface) = b.face(g)?.surface.as_ref() else {
        return Ok(None);
    };
    let domain = surface.natural_uv_domain_with_nurb(kernel)?;
    let mut ends = [None; 2];
    let uses = [Some((next, 0.0)), b.edgeuse(next)?.cw.map(|u| (u, 1.0))];
    for (end, (u, t)) in ends.iter_mut().zip(uses.into_iter().flatten()) {
        let at = eu3::normalized_evaluate(kernel, b, u, t, true, false, false)?.point;
        let uv = Point2::new(at.x, at.y);
        *end = (!domain.contains_point(uv, 0.0)).then_some(uv);
    }
    if ends.iter().all(Option::is_none) {
        return Ok(None);
    }
    let Some(longer) = extension(b, g)? else {
        return Ok(None);
    };
    let domain = longer.natural_uv_domain_with_nurb(kernel)?;
    let mut least: Option<f64> = None;
    for uv in ends.into_iter().flatten() {
        if let Some(gap) = point_surface_gap_bound(kernel, &longer, &domain, p, uv)? {
            least = Some(least.map_or(gap, |l| l.min(gap)));
        }
    }
    Ok(least)
}

/// Not upstream (#34749 review): whether a ball of radius `r` about vertex `v` reaches nothing
/// `v` does not bound, so that `v`'s tolerance may grow to `r` (Jackson 1995, §3.2: a curve end
/// need only lie within its vertex's tolerance; §3.1: a tolerance region is the entity's own).
/// Every vertex other than `v` must lie farther than `r` plus its own tolerance, and every edge
/// not at `v` farther than `r` plus the edge's, proved by boxes ([`curve_clears`]); a far edge is
/// cleared by its first box. Two kinds of neighbour are left out:
/// - what the ball does not newly reach: a vertex already within `v`'s tolerance plus its own, or
///   an edge already within `v`'s tolerance plus the edge's, is identified with `v` before the
///   raise and stays so (refusing it refused the 5 mm wall of the loft in
///   `shells_of_a_loft_with_nearly_tangent_sides_build_at_every_wall`);
/// - a copy of `v`: the neighbouring offset faces each hold their own until the faces are merged,
///   0.00007 to 0.00009 mm from `v` at the #25995 dome's open wall. `copy_of_v` tells one by the
///   vertex of the input body it is the offset of, not by how near it lies (#35649 review).
///
/// An edge that ends at either of the two meets `v` there, and is left out with it. The curve of
/// such an edge can stop short of its own vertex, as the one does whose gap `v` is grown for: at
/// the dome's open wall that vertex lies 2e-6 mm from `v`, while the curve keeps outside both
/// tolerances. Refusing it refused 36 shells of the dome and the loft.
///
/// Pinned by `a_vertex_ball_that_reaches_another_vertex_is_not_clear`; with [`tolerance_gap`]
/// it lets the dome of #34749 shell with its side face or small end open at 1 and 2 mm, which
/// `main` refuses (#34749).
///
/// # Errors
///
/// A cancellation; those of the topology reads and the solves.
fn ball_is_clear(
    kernel: &Kernel,
    b: &Brep,
    v: VertexId,
    r: f64,
    copy_of_v: impl Fn(VertexId) -> Result<bool>,
) -> Result<bool> {
    moved_ball_is_clear(kernel, b, v, r, b.vertex(v)?.point, copy_of_v)
}

/// [`ball_is_clear`] for a vertex moved from `was`, where it had the tolerance it still has: what
/// it reached already, it reached from there.
///
/// # Errors
///
/// Those of [`ball_is_clear`].
pub(super) fn moved_ball_is_clear(
    kernel: &Kernel,
    b: &Brep,
    v: VertexId,
    r: f64,
    was: Point3,
    copy_of_v: impl Fn(VertexId) -> Result<bool>,
) -> Result<bool> {
    const OP: &str = "step_gaps::ball_is_clear";
    let p = b.vertex(v)?.point;
    let before = b.vertex(v)?.tolerance;
    let at_v = crate::topology::vertex::edges(b, v, None)?;
    // the vertices that are `v` to the merge: those it reached already, and its copies
    let mut same: Vec<VertexId> = Vec::new();
    for &w in b.vertex_list() {
        let x = b.vertex(w)?;
        if w == v || x.point.distance(p) > r + x.tolerance {
            continue;
        }
        kernel.check_cancelled(OP)?;
        if x.point.distance(was) > before + x.tolerance && !copy_of_v(w)? {
            return Ok(false);
        }
        same.push(w);
    }
    for &o in b.edge_list() {
        if at_v.contains(&o) {
            continue;
        }
        kernel.check_cancelled(OP)?;
        let Some(curve) = b.edge(o)?.curve.as_ref() else {
            continue;
        };
        let ivl = b.edge(o)?.interval;
        let reach = r + b.edge(o)?.tolerance;
        // an edge already within the old tolerances meets `v` there (a copy of one of its
        // edges, or an edge at a copy of `v`): not newly reached
        if curve_clears(kernel, curve, &ivl, was, before + b.edge(o)?.tolerance)? == Some(false) {
            continue;
        }
        // an edge that ends at one of those meets `v` there
        if edge::vertices(b, o, None)?
            .into_iter()
            .flatten()
            .any(|w| same.contains(&w))
        {
            continue;
        }
        // only a proof clears the edge: a closest point solve passes over the spans it fails
        // on, so a point it returns beyond the reach proves nothing (#34749 review)
        if curve_clears(kernel, curve, &ivl, p, reach)? != Some(true) {
            return Ok(false);
        }
    }
    // the inside of a face, which no edge or vertex of it says anything about (#35649 review)
    let mut scratch: Option<Brep> = None;
    for &f in b.face_list() {
        kernel.check_cancelled(OP)?;
        if ball_clears_face(kernel, b, &mut scratch, f, p, r)? {
            continue;
        }
        let corners = crate::topology::face::p4::vertices(b, f, None, false, None)?;
        if corners.iter().any(|w| same.contains(w) || *w == v) {
            continue;
        }
        // (a face the ball had reached already is found there; where that is not known, neither is
        // this face cleared)
        if !ball_meets_face(kernel, b, &mut scratch, f, was, before)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The points an edge is asked at, less one, for a face it already reaches ([`tube_is_clear`]).
const TOUCHES: u32 = 8;

/// Not upstream (#34749 review): whether a tube of radius `r` about `curve` over `ivl`, the
/// edge `e`'s new curve, reaches no vertex or edge of `b` that `e` does not bound, so that `e`'s
/// tolerance may grow to `r`. A vertex is cleared by [`curve_clears`] (a proof by boxes); an
/// edge not sharing a vertex with `e` by [`curves_apart`] (the two curves' certified boxes,
/// halved until every pair lies apart by more than `r` and the edge's tolerance). An edge whose
/// proof fails is not cleared: the raise is then not made and the edge keeps its curve. As in
/// [`ball_is_clear`], only what the raise newly reaches refuses it: a vertex within an end's
/// tolerance plus its own (the offset faces' copies of that end) or within `e`'s own tolerance
/// plus its own of `e`'s stored curve (already on `e`, as the copies of `e` the offset faces
/// hold until they are merged) is left out; the stored curve, not the new one, says what `e`
/// already reached (#34749 review). An edge with such a vertex meets `e` there: the stretches over
/// which the two only run apart ([`joints_at`]) are left out against each other, since over them it
/// leaves the tube for good, and everything else of the two is proved apart, however slowly they
/// part and wherever on `e` they meet (#34749 and #35649 review). One that parts from `e` nowhere is
/// passed over only where it is proved to lie on `e` as stored all along ([`runs_on`]: a copy of
/// `e`, or of a part of it, on a neighbouring offset face).
///
/// Pinned by `a_raised_edges_tube_that_reaches_another_edge_is_not_clear`,
/// `an_edge_that_comes_back_beside_its_joint_is_not_clear`,
/// `a_raised_edges_tube_reaches_an_edge_that_leaves_it_slowly` and, through the shell,
/// `shells_of_a_loft_with_nearly_tangent_sides_build_at_every_wall` (engine): without the copies
/// left out, the 5 mm wall is refused.
///
/// # Errors
///
/// A cancellation; those of the topology reads and the evaluations.
fn tube_is_clear(
    kernel: &Kernel,
    b: &Brep,
    e: EdgeId,
    curve: &Curve,
    ivl: &Extent1d,
    r: f64,
) -> Result<bool> {
    const OP: &str = "step_gaps::tube_is_clear";
    let mut ends: Vec<(Point3, f64)> = Vec::new();
    for w in edge::vertices(b, e, None)?.into_iter().flatten() {
        let x = b.vertex(w)?;
        ends.push((x.point, x.tolerance));
    }
    let before = b.edge(e)?.tolerance;
    let stored = b.edge(e)?.curve.clone();
    let stored_ivl = b.edge(e)?.interval;
    // the end of `e` that `w` is or is a copy of (the nearest), with the zone the raise takes it to
    let raised_end = |w: VertexId| -> Result<Option<(Point3, f64)>> {
        let x = b.vertex(w)?;
        let near = ends.iter().map(|&(q, t)| (x.point.distance(q), q, t));
        let near = near.filter(|&(d, _, t)| d <= t + x.tolerance);
        let nearest = near.min_by(|m, n| m.0.total_cmp(&n.0));
        Ok(nearest.map(|(_, q, t)| (q, t.max(r))))
    };
    // `w` is one of those, or already lies on `e` as stored (within its tolerance): what the new
    // curve reaches past that is checked below
    let at_an_end = |w: VertexId| -> Result<bool> {
        let x = b.vertex(w)?;
        let on_stored = match stored.as_ref() {
            Some(c) => {
                curve_clears(kernel, c, &stored_ivl, x.point, before + x.tolerance)? == Some(false)
            }
            None => false,
        };
        Ok(on_stored || raised_end(w)?.is_some())
    };
    for &w in b.vertex_list() {
        if at_an_end(w)? {
            continue;
        }
        kernel.check_cancelled(OP)?;
        let x = b.vertex(w)?;
        if curve_clears(kernel, curve, ivl, x.point, r + x.tolerance)? != Some(true) {
            return Ok(false);
        }
    }
    for &o in b.edge_list() {
        if o == e {
            continue;
        }
        let Some(other) = b.edge(o)?.curve.clone() else {
            continue;
        };
        let (o_ivl, o_tol) = (b.edge(o)?.interval, b.edge(o)?.tolerance);
        // where `o` meets `e`, the stretches over which the two only run apart
        let mut joints: Vec<Joint> = Vec::new();
        let mut parts = true;
        for w in edge::vertices(b, o, None)?.into_iter().flatten() {
            if !at_an_end(w)? {
                continue;
            }
            let x = b.vertex(w)?;
            let near = r + x.tolerance + o_tol;
            // where the two may cross: in the zone of the raised end, also at a copy of it, which the
            // raise gives nothing; at another vertex, in what it and `e` as stored reach
            let zone = raised_end(w)?.unwrap_or((x.point, before + x.tolerance));
            let (own, others) = ((curve, ivl), (&other, &o_ivl));
            match joints_at(kernel, own, others, (x.point, near), zone)? {
                Some(found) => joints.extend(found),
                None => parts = false,
            }
        }
        if !parts {
            let on_e = match stored.as_ref() {
                Some(c) => runs_on(kernel, (&other, &o_ivl), (c, &stored_ivl), before + o_tol)?,
                None => false,
            };
            if on_e {
                continue;
            }
            return Ok(false);
        }
        kernel.check_cancelled(OP)?;
        let room = r + o_tol;
        if curves_apart(kernel, curve, ivl, &other, &o_ivl, room, &joints)? != Some(true) {
            return Ok(false);
        }
    }
    // the inside of a face, as in `moved_ball_is_clear` (#35649 review)
    let mut scratch: Option<Brep> = None;
    for &f in b.face_list() {
        kernel.check_cancelled(OP)?;
        if tube_clears_face(kernel, b, &mut scratch, f, (curve, ivl), r)? {
            continue;
        }
        let mut met = crate::topology::face::p4::edges(b, f, None, false, None)?.contains(&e);
        for w in crate::topology::face::p4::vertices(b, f, None, false, None)? {
            met = met || at_an_end(w)?;
        }
        if met {
            continue;
        }
        // A face `e` as stored already reaches is not newly reached. It is found at a point of `e`;
        // where none is found, nothing shows that it did.
        let mut reached = false;
        if let Some(c) = stored.as_ref() {
            for i in 0..=TOUCHES {
                let at = stored_ivl.evaluate(f64::from(i) / f64::from(TOUCHES));
                let at = c.evaluate_point(kernel, at)?;
                reached = reached || ball_meets_face(kernel, b, &mut scratch, f, at, before)?;
            }
        }
        if !reached {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Two curves' stretches from the point where they meet, over which they only run apart
/// ([`joints_at`]).
struct Joint {
    a: [f64; 2],
    c: [f64; 2],
}

/// The least sine of the angle at which two edges are taken to leave the point where they meet
/// ([`joints_at`]): one that parts slower runs along the other, for a thousand times what the raised
/// edge reaches there and more.
const LEAVING_SINE: f64 = 1e-3;

/// How many times [`joints_at`] halves the two curves towards the point where they meet: past it a
/// stretch is a billionth of its curve.
const JOINT_HALVINGS: usize = 30;

/// Not upstream (#34749 review): where `c` over `ic` ends within `near` of `p`, a point of `a` over
/// `ia`: the longest halved stretches of the two from there over which every direction of the one is
/// at an angle to every direction of the other whose sine is at least [`LEAVING_SINE`]
/// ([`Curve::leaving_sine`]), so that over them `c` leaves any tube about `a` for good. A stretch
/// for each side of `a`, where they meet between its ends, and for each end of a closed curve.
/// `None` where `c` has no end there or `a` does not pass there, and where on one of those sides the
/// directions of the two meet however short the stretches, or the two start too far apart for the
/// angle between them to have them cross only in `zone`, about its own point ([`running_apart`]).
///
/// # Errors
///
/// A cancellation or a kernel defect of the evaluations.
fn joints_at(
    kernel: &Kernel,
    (a, ia): (&Curve, &Extent1d),
    (c, ic): (&Curve, &Extent1d),
    (p, near): (Point3, f64),
    zone: (Point3, f64),
) -> Result<Option<Vec<Joint>>> {
    let point = |curve: &Curve, t: f64| match curve.evaluate_point(kernel, t) {
        Err(e) if e.is_cancelled() || e.is_defect() => Err(e),
        q => Ok(q.ok()),
    };
    // the whole curve from each end it has within `near` of `p`
    let ends = |curve: &Curve, ivl: &Extent1d| -> Result<Vec<Stretch>> {
        let mut found = Vec::new();
        for (t, starts) in [(ivl.min(), true), (ivl.max(), false)] {
            let Some(from) = point(curve, t)? else {
                return Ok(Vec::new());
            };
            if from.distance(p) <= near {
                let over = [ivl.min(), ivl.max()];
                found.push(Stretch { over, starts, from });
            }
        }
        Ok(found)
    };
    let mut of_a = ends(a, ia)?;
    if of_a.is_empty() {
        let foot = a.drop_point(kernel, ia, p, None, near, None, SolverOperation::Minimize);
        let foot = match foot {
            Err(e) if e.is_cancelled() || e.is_defect() => return Err(e),
            foot => foot.ok().filter(|f| f.success && f.parameter.is_finite()),
        };
        let Some(at) = foot.map(|f| f.parameter) else {
            return Ok(None);
        };
        let Some(from) = point(a, at)? else {
            return Ok(None);
        };
        for (over, starts) in [([at, ia.max()], true), ([ia.min(), at], false)] {
            of_a.push(Stretch { over, starts, from });
        }
    }
    let of_c = ends(c, ic)?;
    let mut found = Vec::new();
    for &from_a in &of_a {
        for &from_c in &of_c {
            match running_apart(kernel, (a, from_a), (c, from_c), zone)? {
                Some(joint) => found.push(joint),
                None => return Ok(None),
            }
        }
    }
    Ok((!found.is_empty()).then_some(found))
}

/// A part of a curve looked at from one of its ends ([`joints_at`]).
#[derive(Clone, Copy)]
struct Stretch {
    over: [f64; 2],
    /// Whether that end is where the part starts.
    starts: bool,
    /// The curve's point there.
    from: Point3,
}

impl Stretch {
    /// The half of it at that end.
    fn nearer(self) -> Self {
        let [lo, hi] = self.over;
        let mid = 0.5 * (lo + hi);
        let over = if self.starts { [lo, mid] } else { [mid, hi] };
        Self { over, ..self }
    }
}

/// The longest halved stretches of `a` and `c` from their starts over which they run apart at a
/// sine of at least [`LEAVING_SINE`] ([`joints_at`]).
///
/// The sine speaks of two stretches from one point. Here each only starts near the vertex at `p`,
/// the two a distance `d` apart, so a point of `a` at `x` from its start and one of `c` at `y` from
/// its own are `sine * max(x, y) - d` apart at least: the two can still cross as far as `d / sine`
/// from either start. They are taken to run apart only where that lies within `zone` of `p`, the
/// zone of the vertex, which both edges meet in: a crossing past it would be one of its own.
/// Pinned by `two_curves_that_start_apart_are_not_left_out_where_they_cross`,
/// `an_edge_that_crosses_another_past_the_raised_corner_is_not_clear` and
/// `a_copy_of_a_raised_corner_is_given_none_of_the_raise`: with the two edges' tolerances counted
/// in, a crossing past the vertex was left out.
///
/// # Errors
///
/// The kernel's cancellation.
fn running_apart(
    kernel: &Kernel,
    (a, mut of_a): (&Curve, Stretch),
    (c, mut of_c): (&Curve, Stretch),
    (p, zone): (Point3, f64),
) -> Result<Option<Joint>> {
    let (from, to) = (of_a.from, of_c.from);
    // the starts' distance, with the rounding of the two points
    let size = [from.x, from.y, from.z, to.x, to.y, to.z]
        .iter()
        .fold(0.0_f64, |m, x| m.max(x.abs()));
    let between = from.distance(to) + 64.0 * f64::EPSILON * size;
    let room = zone - from.distance(p).min(to.distance(p));
    for _ in 0..JOINT_HALVINGS {
        let [own, theirs] = [of_a, of_c].map(|s| (s.over, s.starts));
        let sine = a.leaving_sine(kernel, own, c, theirs)?;
        if sine.is_some_and(|sine| sine >= LEAVING_SINE && between <= sine * room) {
            return Ok(Some(Joint {
                a: of_a.over,
                c: of_c.over,
            }));
        }
        of_a = of_a.nearer();
        of_c = of_c.nearer();
    }
    Ok(None)
}

/// Not upstream (#35649 review): whether `a` over `ia` lies on `c` over `ic` all along, within
/// `tol`, from where `a`'s ends are nearest on `c`: a proof ([`curves_stay_within`]), never a
/// sample.
///
/// # Errors
///
/// A cancellation or a kernel defect of the solves and the evaluations.
fn runs_on(
    kernel: &Kernel,
    (a, ia): (&Curve, &Extent1d),
    (c, ic): (&Curve, &Extent1d),
    tol: f64,
) -> Result<bool> {
    let proved = || -> Result<bool> {
        let foot = |t: f64| -> Result<Option<f64>> {
            let p = a.evaluate_point(kernel, t)?;
            let found = c.drop_point(kernel, ic, p, None, tol, None, SolverOperation::Minimize)?;
            Ok((found.success && found.parameter.is_finite()).then_some(found.parameter))
        };
        let (from, to) = (ia.min(), ia.max());
        let (Some(first), Some(last)) = (foot(from)?, foot(to)?) else {
            return Ok(false);
        };
        curves_stay_within(kernel, a, c, [from, first], [to, last], tol)
    };
    match proved() {
        Err(e) if !(e.is_cancelled() || e.is_defect()) => Ok(false),
        found => found,
    }
}

/// Not upstream (#34749 review): whether the curves `a` over `ia` and `c` over `ic` lie apart
/// by more than `gap` everywhere but over the stretches of their `joints` against each other,
/// proved with boxes that hold them
/// ([`Curve::certified_bounding_box`]): pairs of pieces are halved, the one with the larger box
/// first, until each pair's boxes lie apart by more than `gap` and the rounding of their
/// distance (`Some(true)`), or the pieces' middles lie within `gap` (`Some(false)`). `None` when
/// a piece has no certified box, a middle cannot be evaluated, or the proof takes more than
/// [`CLEAR_BOXES`] pairs: one count for the whole search.
///
/// Pinned by `a_raised_edges_tube_that_reaches_another_edge_is_not_clear` and
/// `a_curve_meeting_another_at_an_end_is_proved_apart_beyond_their_joint`.
///
/// # Errors
///
/// A cancellation, a kernel defect, and those of the boxes.
fn curves_apart(
    kernel: &Kernel,
    a: &Curve,
    ia: &Extent1d,
    c: &Curve,
    ic: &Extent1d,
    gap: f64,
    joints: &[Joint],
) -> Result<Option<bool>> {
    const OP: &str = "step_gaps::curves_apart";
    let point = |curve: &Curve, t: f64| -> Result<Option<Point3>> {
        match curve.evaluate_point(kernel, t) {
            Ok(q) => Ok(Some(q)),
            Err(e) if e.is_cancelled() || e.is_defect() => Err(e),
            Err(_) => Ok(None),
        }
    };
    // cut where a joint begins and ends, so that each piece lies inside it or outside
    let pieces = |ivl: &Extent1d, joints: Vec<f64>| -> Vec<(f64, f64)> {
        let within = joints
            .into_iter()
            .filter(|&t| ivl.min() < t && t < ivl.max());
        let mut at: Vec<f64> = within.chain([ivl.min(), ivl.max()]).collect();
        at.sort_by(f64::total_cmp);
        at.iter().copied().zip(at.iter().copied().skip(1)).collect()
    };
    let of_c = pieces(ic, joints.iter().flat_map(|j| j.c).collect());
    let mut pairs = Vec::new();
    for of_a in pieces(ia, joints.iter().flat_map(|j| j.a).collect()) {
        pairs.extend(of_c.iter().map(|&of_c| (of_a, of_c)));
    }
    let mut boxes = 0_usize;
    while let Some(((alo, ahi), (clo, chi))) = pairs.pop() {
        kernel.check_cancelled(OP)?;
        boxes += 1;
        if boxes > CLEAR_BOXES {
            return Ok(None);
        }
        let (Some(ba), Some(bc)) = (
            a.certified_bounding_box(kernel, &Extent1d::from_min_max(alo, ahi))?,
            c.certified_bounding_box(kernel, &Extent1d::from_min_max(clo, chi))?,
        ) else {
            return Ok(None);
        };
        let size = ba.max_length().max(bc.max_length()) + gap;
        // (a NaN distance is no proof either)
        let apart = ba.min_distance(&bc) - (gap + 64.0 * f64::EPSILON * size);
        if !apart.is_nan() && apart > 0.0 {
            continue;
        }
        let within = |[lo, hi]: [f64; 2], from: f64, to: f64| lo <= from && to <= hi;
        if joints
            .iter()
            .any(|j| within(j.a, alo, ahi) && within(j.c, clo, chi))
        {
            continue;
        }
        let (am, cm) = (0.5 * (alo + ahi), 0.5 * (clo + chi));
        match (point(a, am)?, point(c, cm)?) {
            (Some(p), Some(q)) if p.distance(q) <= gap => return Ok(Some(false)),
            (Some(_), Some(_)) => {}
            _ => return Ok(None),
        }
        if ba.max_length() >= bc.max_length() {
            pairs.push(((alo, am), (clo, chi)));
            pairs.push(((am, ahi), (clo, chi)));
        } else {
            pairs.push(((alo, ahi), (clo, cm)));
            pairs.push(((alo, ahi), (cm, chi)));
        }
    }
    Ok(Some(true))
}

/// Not upstream (#34749 review): whether the near trim of an edge, `curve` with its end at its start
/// (`at_start`) or at its other end moved to the vertex, keeps clear of the rest of the same edge.
/// The end pole weighs only on the first knot span from there, the head, and the rest is the edge as
/// it was. So only the head can come to meet the rest, and it does not where both of these hold:
///
/// - the legs of the control polygon, read from the moved end, go forward along the head's own chord
///   at least as far as the head reaches. A curve of positive weights crosses a plane no more often
///   than its polygon does, so over that stretch it only goes forward, and meets itself nowhere;
/// - what follows that stretch is proved apart from the head by more than `gap` with boxes
///   ([`curves_apart`]).
///
/// `false` also where a proof fails, and for an edge that ends where it starts: the trim is then not
/// made, and the gap is bridged as any other.
///
/// Pinned by `a_trimmed_end_that_meets_its_own_edge_is_not_clear`.
///
/// # Errors
///
/// Those of reading the curve and of [`curves_apart`].
fn trimmed_end_clears_its_edge(
    kernel: &Kernel,
    curve: &BSplineCurve,
    at_start: bool,
    gap: f64,
) -> Result<bool> {
    let (mut poles, weights) = curve.control_polygon()?;
    if weights.iter().any(|w| w.is_nan() || *w <= 0.0) {
        return Ok(false);
    }
    let (values, counts) = curve.knots(None)?;
    let mut knots: Vec<f64> = (values.iter().zip(&counts))
        .flat_map(|(&t, &n)| std::iter::repeat_n(t, n))
        .collect();
    let ivl = curve.natural_interval();
    let (from, to) = if at_start {
        (ivl.min(), ivl.max())
    } else {
        poles.reverse();
        knots.reverse();
        (ivl.max(), ivl.min())
    };
    let degree = curve.degree()?;
    let head_ends = (knots.iter().skip(degree).copied()).find(|t| (t - from).abs() > 0.0);
    let (Some(head_ends), Some((first, last))) = (head_ends, poles.first().zip(poles.get(degree)))
    else {
        return Ok(false);
    };
    let along = *last - *first;
    let forward = (poles.iter().zip(poles.iter().skip(1)))
        .take_while(|(p, q)| {
            let leg = **q - **p;
            leg.dot(along) > EFF_ZERO * leg.length() * along.length()
        })
        .count();
    if forward < degree {
        return Ok(false);
    }
    if forward + 1 == poles.len() {
        return Ok(true);
    }
    // the poles up to `forward` alone hold the curve as far as the knot after them
    let Some(&rest) = knots.get(forward + 1) else {
        return Ok(false);
    };
    let span = |a: f64, b: f64| Extent1d::from_min_max(a.min(b), a.max(b));
    let whole = Curve::from(curve.clone());
    let (head, rest) = (span(from, head_ends), span(rest, to));
    Ok(curves_apart(kernel, &whole, &head, &whole, &rest, gap, &[])? == Some(true))
}

/// Not upstream (#34749 review): whether edge `e`, on `curve` over `ivl`, may take the tolerance
/// `r` with nothing it does not bound coming to lie within it. Each end whose vertex the raise
/// grows keeps a clear ball of that size ([`ball_is_clear`]): an edge or vertex of a face round it
/// inside the new zone would be excused by it. The raise grows the zone along the whole edge, not
/// only at its ends, so every other vertex and edge is proved outside the new tube as well
/// ([`tube_is_clear`]). `same_vertex` tells whether two vertices are copies of one another.
///
/// # Errors
///
/// Those of the two.
fn raise_is_clear(
    kernel: &Kernel,
    b: &Brep,
    e: EdgeId,
    (curve, ivl): (&Curve, &Extent1d),
    r: f64,
    same_vertex: impl Fn(VertexId, VertexId) -> Result<bool>,
) -> Result<bool> {
    for v in edge::vertices(b, e, None)?.into_iter().flatten() {
        if b.vertex(v)?.tolerance < r && !ball_is_clear(kernel, b, v, r, |w| same_vertex(v, w))? {
            return Ok(false);
        }
    }
    tube_is_clear(kernel, b, e, curve, ivl, r)
}

/// Not upstream (#34749 review): whether `s` is an offset whose base's net is fitted to its
/// definition rather than exact. A bound taken through that net (`NetSurface::of_exact` when
/// the offset is exact) does not hold the net's gap to the definition, so a trim or a seam is
/// not sized through it.
///
/// The bound is worked out on evaluation copies, and those of a swept wall or of a corner's patch
/// are plain nets that only remember they were fitted (`Surface::net_is_fitted`), so the bound
/// would take them for exact. A blend that is evaluated by its definition
/// ([`SurfaceKind::ProceduralBlend`]) stays one in its copy and has no exact net there: its offset
/// is bounded from the definition itself (`NetSurface::of_definition_offset`, #20432), or not at
/// all, so the fit of its net does not count here. A plain net that keeps a blend's definition
/// beside it is a net, and refused where it is fitted.
///
/// Pinned by `no_bridge_is_taken_through_a_fitted_base`,
/// `a_bridge_on_a_blends_offset_is_bounded_by_its_definition` and
/// `a_coiled_rounded_square_with_a_chamfered_rim_shells_three_millimetres` (solidcore-ops), which
/// is refused at a gap on its chamfer's offset where the chamfer counts as fitted.
pub(super) fn fitted_base(s: &Surface) -> bool {
    match s.kind() {
        SurfaceKind::OffsetSurface(off) => {
            let base = off.base_surface();
            !matches!(base.kind(), SurfaceKind::ProceduralBlend(_)) && base.net_is_fitted()
        }
        _ => false,
    }
}

/// Not upstream (#34749 review): the bound the gap steps hold a curve to a surface by
/// ([`curve_surface_gap_bound_within`](crate::query::curve_surface_gap::curve_surface_gap_bound_within)):
/// an upper bound on the distance of `curve` over `interval` from `surface`, worked out no closer
/// than to a hundredth of `tol` ([`CHORD_BOUND_FLOOR`]), or `None` where none within `within` is
/// proved. None is where `exact_offset` (a thickened sheet, #29124) would take an offset surface
/// through a base net that is fitted to its definition ([`fitted_base`]) either: the net's own gap
/// to the definition is not in that bound, so a bridge or a moved edge end would pass that lies off
/// the surface by as much.
///
/// Pinned by `no_bridge_is_taken_through_a_fitted_base`.
///
/// # Errors
///
/// Those of the bound.
fn held_within(
    kernel: &Kernel,
    (surface, domain): (&Surface, &Extent2d),
    (curve, interval): (&BSplineCurve, [f64; 2]),
    tol: f64,
    within: f64,
    exact_offset: bool,
) -> Result<Option<f64>> {
    if exact_offset && fitted_base(surface) {
        return Ok(None);
    }
    crate::query::curve_surface_gap::curve_surface_gap_bound_within(
        kernel,
        surface,
        domain,
        curve,
        interval,
        CHORD_BOUND_FLOOR * tol,
        [within, within],
        exact_offset,
    )
}

/// The most certified boxes [`curve_clears`] takes for one edge before it gives up.
const CLEAR_BOXES: usize = 256;

/// Not upstream (#34749 review): whether every point of `curve` over `ivl` lies farther than
/// `reach` from `p`, proved with boxes that hold the curve ([`Curve::certified_bounding_box`]):
/// the interval is halved until each piece's box lies beyond `reach` (`Some(true)`), or the
/// curve at an end or at a piece's middle lies within it (`Some(false)`). `None` when a piece
/// has no certified box, the curve cannot be evaluated there (a composite curve), or the proof
/// takes more than [`CLEAR_BOXES`] boxes: one count for the whole search, so the work stays
/// bounded however the halves branch.
///
/// Pinned by `a_curve_is_cleared_only_by_its_boxes` and, through [`ball_is_clear`],
/// `a_vertex_ball_that_reaches_another_vertex_is_not_clear`.
///
/// # Errors
///
/// A cancellation, a kernel defect, and those of the boxes.
fn curve_clears(
    kernel: &Kernel,
    curve: &Curve,
    ivl: &Extent1d,
    p: Point3,
    reach: f64,
) -> Result<Option<bool>> {
    const OP: &str = "step_gaps::curve_clears";
    let at = Extent3d::from_points(p, p);
    let point = |t: f64| -> Result<Option<Point3>> {
        match curve.evaluate_point(kernel, t) {
            Ok(q) => Ok(Some(q)),
            Err(e) if e.is_cancelled() || e.is_defect() => Err(e),
            Err(_) => Ok(None),
        }
    };
    for t in [ivl.min(), ivl.max()] {
        match point(t)? {
            Some(q) if q.distance(p) <= reach => return Ok(Some(false)),
            Some(_) => {}
            None => return Ok(None),
        }
    }
    let mut pieces = vec![(ivl.min(), ivl.max())];
    let mut boxes = 0_usize;
    while let Some((lo, hi)) = pieces.pop() {
        kernel.check_cancelled(OP)?;
        boxes += 1;
        if boxes > CLEAR_BOXES {
            return Ok(None);
        }
        let Some(bounds) = curve.certified_bounding_box(kernel, &Extent1d::from_min_max(lo, hi))?
        else {
            return Ok(None);
        };
        // past the rounding of the box's distance, as in [`curves_apart`] (#34749 review)
        let size = bounds.max_length() + reach;
        let beyond = bounds.min_distance(&at) - (reach + 64.0 * f64::EPSILON * size);
        if !beyond.is_nan() && beyond > 0.0 {
            continue;
        }
        let mid = 0.5 * (lo + hi);
        match point(mid)? {
            Some(q) if q.distance(p) <= reach => return Ok(Some(false)),
            Some(_) => {}
            None => return Ok(None),
        }
        pieces.push((lo, mid));
        pieces.push((mid, hi));
    }
    Ok(Some(true))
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
                        // both ends within half the vertex's tolerance, as the tolerance pass
                        // asks of a vertex's edges (validity-and-tolerances.md): the joint is
                        // covered, as a gap of a few tolerances is closed in `close_loop_gap`
                        // (#34749, #35649 review). In the run that closes the narrow gaps too
                        // (#37182), one with an end at the vertex is bridged instead, as there,
                        // and in the run that grows no corner every one is
                        let vt = (0.5 * b.vertex(v)?.tolerance).min(tolerance_gap(b));
                        let to_v = [end.distance(sv), start.distance(sv)];
                        if self.loop_gaps.covered(to_v, tol, vt) {
                            continue;
                        }
                        // the original vertex the gap is the offset of: where the
                        // original edge use of `next` starts (the end of its mate's)
                        let vertex = self.original_start(original, b, next)?;
                        // (#21446 review) a face whose outline touches itself at the vertex
                        // is left to the steps before #21215 there
                        let pinched = match vertex {
                            Some(v0) => pinches_an_outline(original, v0)?,
                            None => false,
                        };
                        let closure = if end.distance(sv) <= tol && start.distance(sv) > tol {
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
                        // (one the vertex's tolerance covers cuts nothing off, #39522 review)
                        let trimmed = matches!(closure, GapClosed::Trimmed);
                        let stretch = closure.stretch(
                            (end, start),
                            self.create_offset_solid() && !pinched && vertex.is_some(),
                        );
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

    /// (#1126) A closed edge must close on both sides across the same original edge.
    /// Each face closes only that edge and both faces retain at least three edges.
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
    /// (see [`Self::section_bridge`]), or which other way it was closed.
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
    ) -> Result<GapClosed> {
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
                        return Ok(GapClosed::Trimmed);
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
                return Ok(GapClosed::Trimmed);
            }
            // (#34749) The vertex moved into the edge along the iso-parametric line the edge
            // runs on, but lies off the edge's curve by more than `tol` (0.0007 mm at the 2.5 mm
            // wall of #20595's test body, where the open face's plane cuts a lofted face's end
            // section 3.2 mm short of the edge's end): the edge is trimmed to the vertex's place
            // along it, and the short rest of the gap, across the line, is bridged below like
            // any gap. Only within a hundredth of the gap, and only on such a line (`iso_line`,
            // which only chooses to try this; the edit is installed on its own proofs below).
            // Not where every gap is bridged ([`OffsetEdges`](crate::kernel::OffsetEdges)).
            let near = max2(tol, 0.01 * vertex_point.distance(gap_end));
            let as_traced = kernel.contact_readings().offset_edges().are_as_traced();
            if !pinched && value <= near && !as_traced {
                let key = (notifications.result_key_of)(EntityRef::Face(f)).key.0;
                let margin = self
                    .offset_extension_margin(f)
                    .max(vertex_point.distance(gap_end));
                let ext = self
                    .get_create_extended_surface(kernel, key, &surface, margin)?
                    .clone();
                let ext_domain = ext.natural_uv_domain_with_nurb(kernel)?;
                let inside = iso_line(
                    kernel,
                    &ext,
                    &ext_domain,
                    &curve,
                    [vertex_point, gap_end],
                    tol,
                )?
                .iter()
                .any(|line| !line.beyond && line.off <= near);
                let mut keep = if at_curve_start {
                    Extent1d::from_min_max(at, ivl.max())
                } else {
                    Extent1d::from_min_max(ivl.min(), at)
                };
                if inside && keep.length() > EFF_ZERO * (1.0 + ivl.max_dimension()) {
                    let untrimmed = curve.clone();
                    curve.trim(kernel, &mut keep, TrimMode::Notify)?;
                    let kept = curve.natural_interval();
                    let end = curve.evaluate_point(if at_curve_start {
                        kept.min()
                    } else {
                        kept.max()
                    })?;
                    // the edge now ends `value` short of the vertex, across the line. Its end pole
                    // is its end point (a clamped end), so moving that pole to the vertex ends the
                    // edge there and moves no point of it by more than `value` (the basis sums to
                    // one), keeping its parameters: the edge of the face across, which runs to
                    // the vertex along the same line, still matches it where they are sewn. A
                    // straight piece joined on instead would take half of the parameter range
                    // for a length of `value`, and the two copies of the edge would not be sewn
                    // into one (#34749, a wall of 2.5 mm). A curve whose end is not its pole, or
                    // a rational one, keeps that join.
                    let (poles, weights) = curve.control_polygon()?;
                    let last = if at_curve_start {
                        Some(0)
                    } else {
                        poles.len().checked_sub(1)
                    };
                    let clamped = last
                        .and_then(|i| poles.get(i))
                        .is_some_and(|p| weights.is_empty() && p.distance(end) <= tol);
                    match last {
                        Some(i) if clamped => curve.set_control_point(
                            ControlPointForm::NonRational,
                            i,
                            vertex_point,
                            1.0,
                        )?,
                        _ => {
                            let mut piece =
                                BSplineCurve::create_line_segment(3, vertex_point, end)?;
                            curve.join_with(
                                kernel,
                                !at_curve_start,
                                &mut piece,
                                true,
                                Some(value),
                            )?;
                        }
                    }
                    let joined = curve.natural_interval();
                    // an end whose pole is not its point (an unclamped end whose pole only lies
                    // near it) is not moved onto the vertex by the pole: the new end is checked,
                    // not assumed (#34749 review)
                    let new_end = curve.evaluate_point(if at_curve_start {
                        joined.min()
                    } else {
                        joined.max()
                    })?;
                    let ends_there = new_end.distance(vertex_point) <= tol;
                    // the edit moves no point by more than `value`, which bounds its distance
                    // from the edge's old place, not from the face: it is installed only where a
                    // proved bound on its distance from the face over its whole length is within
                    // the tolerance it is given; else the edge stays as it was, for the gap's
                    // bridge below (#34749 review)
                    // (a fitted base's net is not its definition, and its gap to it is not in the
                    // bound: the edge then stays as it was, #34749 review)
                    let exact = self.create_offset_solid();
                    let within = max2(tol, value);
                    let part = (&curve, [joined.min(), joined.max()]);
                    let on_face =
                        held_within(kernel, (&ext, &ext_domain), part, tol, within, exact)?
                            .is_some_and(|g| g <= within);
                    // (#34749 review) and on every other face of the edge alike: the edit moves
                    // the curve every one of its faces holds, and the tolerance it raises is the
                    // edge's on each of them
                    let mut on_others = on_face;
                    if on_face {
                        for g in edge::faces(b, e, None)? {
                            if g == f {
                                continue;
                            }
                            let Some(surface_g) = b.face(g)?.surface.clone() else {
                                on_others = false;
                                break;
                            };
                            let key_g = (notifications.result_key_of)(EntityRef::Face(g)).key.0;
                            let margin_g = self
                                .offset_extension_margin(g)
                                .max(vertex_point.distance(gap_end));
                            let ext_g = self
                                .get_create_extended_surface(kernel, key_g, &surface_g, margin_g)?
                                .clone();
                            let domain_g = ext_g.natural_uv_domain_with_nurb(kernel)?;
                            let on = (&ext_g, &domain_g);
                            let held = held_within(kernel, on, part, tol, within, exact)?
                                .is_some_and(|d| d <= within);
                            if !held {
                                on_others = false;
                                break;
                            }
                        }
                    }
                    // the tolerance it is given stays one the B-rep's check accepts (test #59),
                    // or the edit would leave a body refused for that edge (#34749 review)
                    let allowed = value < crate::geom::tol::LARGE_SMALL_SIZE_RATIO * b.tolerance();
                    // the tolerance raised to `value` covers the edge's far end too: a gap there
                    // wider than the edge's own tolerance but within `value` would pass under the
                    // raised one, so it refuses the edit; a far gap wider than `value` stays seen,
                    // and is bridged on its own (#34749 review)
                    let far_vertex = if at_curve_start {
                        edge::end_vertex(b, e)?
                    } else {
                        edge::start_vertex(b, e)?
                    };
                    let far_end = curve.evaluate_point(if at_curve_start {
                        joined.max()
                    } else {
                        joined.min()
                    })?;
                    // on every face of the edge (the edit moves the curve each of them
                    // holds, #34749 review): the far joint stays seen, and the edited curve
                    // stays inside the face, crossing none of its other edges, a hole's included
                    let mut on_every_face = ends_there && on_others && allowed;
                    if on_every_face {
                        for g in edge::faces(b, e, None)? {
                            let far_meets = match far_vertex {
                                Some(w) => {
                                    self.far_joint_stays_seen(kernel, b, g, e, w, far_end, value)?
                                }
                                None => true,
                            };
                            if !far_meets
                                || Self::bridge_crosses_face(
                                    kernel, b, g, e, v, &curve, tol, false,
                                )?
                            {
                                on_every_face = false;
                                break;
                            }
                        }
                    }
                    let clear = on_every_face
                        && trimmed_end_clears_its_edge(kernel, &curve, at_curve_start, value)?
                        && raise_is_clear(
                            kernel,
                            b,
                            e,
                            (&Curve::from(curve.clone()), &joined),
                            value,
                            |v, w| self.are_copies(original, b, v, w),
                        )?;
                    if clear {
                        set_edge_curve(kernel, b, e, curve, notifications)?;
                        edge::set_interval(b, e, &joined)?;
                        // (its vertices' tolerances follow, so each still covers the edge's,
                        // #34749 review)
                        edge::set_tolerance(b, e, value, true, true)?;
                        kernel.contact_readings().offset_edges().note_changed();
                        return Ok(GapClosed::Trimmed);
                    }
                    curve = untrimmed;
                }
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
            return Ok(GapClosed::Trimmed);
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
            return Ok(GapClosed::Trimmed);
        }

        // (#34749) A gap of a few tolerances (0.00012 to 0.00023 mm against 0.00001 at the
        // open wall of the #25995 dome, the rounding of two intersections) is closed by the
        // vertex's tolerance, as a moved vertex covers the ends of its edges above: a bridge
        // that short would be a sliver edge, whose vertex the merge cannot grow over one end
        // without swallowing the other (`certified_vertex_gaps`), so it refused the shell.
        // The grown tolerance's ball must reach nothing the vertex does not bound (#34749
        // review): where another vertex or edge lies inside it, the gap is bridged as before.
        // It is twice the vertex's certified cover ([`certified_gap_cover`]: the gap and the
        // vertex's distance from each face at it, each a bound with its rounding), so every
        // gap the vertex covers lies within half its tolerance, as every body's vertex/edge
        // and vertex/face gaps must (docs/validity-and-tolerances.md, #34749 and #35649
        // review). A gap whose cover cannot be certified is bridged as before.
        // The next scan of the loop reads the stored edge's end, which the trimmed copy's end
        // may miss by the trim's own tolerance: the farther of the two is covered, or the
        // same gap would be found again (#35649 review).
        // Not in the run that closes the narrow gaps too (#37182): it is made because a corner
        // grown over both ends did not merge, so there every gap past the tolerance is bridged.
        // Where a corner grown here did not merge, the shell is made again with the bridge
        // ([`LoopGaps::BridgedPastTenTolerances`]); any other offset as traced
        // ([`OffsetEdges`](crate::kernel::OffsetEdges)), which grows none.
        let offset_edges = kernel.contact_readings().offset_edges();
        let stored_end = point_at(kernel, b, u, if at_start { 0.0 } else { 1.0 })?;
        let farther = if vertex_point.distance(stored_end) > vertex_point.distance(gap_end) {
            stored_end
        } else {
            gap_end
        };
        if self.loop_gaps == LoopGaps::PastTenTolerances
            && !offset_edges.are_as_traced()
            && vertex_point.distance(farther) <= tolerance_gap(b)
        {
            // (as `extend_result_faces_prefix` lengthens the faces: a kept face stays as it is)
            let mut extension = |b: &Brep, g: FaceId| -> Result<Option<Surface>> {
                if self.closing_faces().contains(&g) || self.is_kept_offset_face(g) {
                    return Ok(None);
                }
                let Some(surface) = b.face(g)?.surface.as_ref() else {
                    return Ok(None);
                };
                let key = (notifications.result_key_of)(EntityRef::Face(g)).key.0;
                // (the margin the bridge below asks for: the first ask makes the surface)
                let margin = self
                    .offset_extension_margin(g)
                    .max(vertex_point.distance(farther));
                self.extended_offset_face(kernel, key, g, surface, margin)
                    .map(|longer| Some(longer.clone()))
            };
            let cover = certified_gap_cover(kernel, b, v, vertex_point, farther, &mut extension)?;
            if let Some(cover) = cover {
                let grown = max2(2.0 * cover, b.tolerance());
                // (the cover keeps to the limit, and the vertex may have twice that. With the limit
                // on the vertex's tolerance itself, gaps of 0.0015 and 0.0017 mm at a corner of a
                // crowned five-sided patch stayed open, and its 0.196 mm wall was refused: pinned by
                // the engine's `walls_of_crowned_five_sided_patches_add_up`)
                if cover <= tolerance_gap(b)
                    && ball_is_clear(kernel, b, v, grown, |w| self.are_copies(original, b, v, w))?
                {
                    crate::topology::vertex::set_tolerance(b, v, grown, true, false)?;
                    self.corner_grown_over_gap = true;
                    offset_edges.note_changed();
                    return Ok(GapClosed::Covered);
                }
            }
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
                    if let Some(c) = iso_bridge(
                        kernel,
                        &ext,
                        &ext_domain,
                        &curve,
                        [vertex_point, gap_end],
                        tol,
                        exact,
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
        // (#34749 review) A bridge chosen by samples joins the right ends on the face, but it
        // could still cross another edge of the face between them; one that does is refused.
        if bridge.is_some() {
            match Self::bridge_crossing(kernel, b, f, e, v, &segment, tol, true)? {
                BridgeCrossing::Clear => {}
                BridgeCrossing::Crosses => return Err(self.loop_gap_uncertified(original, f)),
                // the failed search's error is the refusal's cause: its reason and class are
                // kept (#34749 review)
                BridgeCrossing::Unsearched(cause) => {
                    let face = self.original_face(original, f);
                    return Err(Failure::new(OP, OffsetFailure::LoopGapUncertified { face })
                        .caused_by(cause)
                        .into_error());
                }
            }
        }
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
        Ok(if at_start {
            GapClosed::Bridged(vertex_point, gap_end, bridge)
        } else {
            GapClosed::Bridged(gap_end, vertex_point, reversed(bridge)?)
        })
    }

    /// Whether a near trim of edge `e` to tolerance `value` leaves its far joint (at vertex
    /// `w`, where the edited curve ends at `far_end`) as the gap scan sees it: the scan skips a
    /// joint within ten times the larger tolerance of its two edges and the approximation's (or
    /// within it, [`LoopGaps::left_open`]), so a raised tolerance would hide a gap between the old
    /// threshold and the new one. The far vertex's tolerance grows with the edge's, and where the scan
    /// takes both ends of a joint as covered by it ([`LoopGaps::covered`]), one of up to twice the new
    /// tolerance would be hidden as well (#39522 review). Such a trim is refused, and the far gap is
    /// closed on its own (#34749 review).
    ///
    /// # Errors
    ///
    /// Those of the topology queries and the curves' evaluations.
    #[allow(clippy::too_many_arguments)]
    fn far_joint_stays_seen(
        &self,
        kernel: &Kernel,
        b: &Brep,
        f: FaceId,
        e: EdgeId,
        w: VertexId,
        far_end: Point3,
        value: f64,
    ) -> Result<bool> {
        let approx_tol = self.approximation_tol_3d();
        let fu = face2::upward_faceuse(b, f)?.ok_or_else(|| null("face without face use"))?;
        let own_tol = b.edge(e)?.tolerance;
        let (at_w_point, own_vt) = (b.vertex(w)?.point, b.vertex(w)?.tolerance);
        let most = tolerance_gap(b);
        for lu in b.faceuse(fu)?.loopuses.clone() {
            for other in eu::loopuse_edgeuses(b, lu)? {
                let Some(o) = eu::edge(b, other)? else {
                    continue;
                };
                if o == e {
                    continue;
                }
                let (starts, ends) = (
                    edge::start_vertex(b, o)? == Some(w),
                    edge::end_vertex(b, o)? == Some(w),
                );
                if !starts && !ends {
                    continue;
                }
                let Some(curve) = b.edge(o)?.curve.as_ref() else {
                    continue;
                };
                let ivl = b.edge(o)?.interval;
                // each end of it at `w` (both for a closed neighbour, #34749 review)
                let at_w = [(starts, ivl.min()), (ends, ivl.max())]
                    .into_iter()
                    .filter_map(|(at, t)| at.then_some(t));
                let o_tol = b.edge(o)?.tolerance;
                let left_open = |own| self.loop_gaps.left_open(max2(max2(own, o_tol), approx_tol));
                let (before, after) = (left_open(own_tol), left_open(value));
                for t in at_w {
                    // each joint as the scan judges it, with this pair's own tolerances: a gap
                    // the scan sees now and would skip after the raise is hidden (#34749 review)
                    let end = curve.evaluate_point(kernel, t)?;
                    let gap = end.distance(far_end);
                    let to_w = [end.distance(at_w_point), far_end.distance(at_w_point)];
                    // (half the tolerance, as the scan takes it)
                    let of_w = [own_vt, max2(own_vt, value)].map(|vt| (0.5 * vt).min(most));
                    let hidden = self.loop_gaps.hidden(gap, to_w, [before, after], of_w);
                    if hidden {
                        return Ok(false);
                    }
                }
            }
        }
        Ok(true)
    }

    /// Whether `segment`, joined to the loop of face `f` at the gap of edge `e` and vertex `v`,
    /// crosses or overlaps any edge of that face away from the joints the topology gives it.
    ///
    /// Pinned by `an_overlap_that_leaves_its_joint_and_returns_is_not_exempt` and
    /// `a_bridge_that_crosses_the_gaps_own_edge_away_from_their_joint_is_found`; a stricter
    /// check must still let every wall of the engine's
    /// `shells_of_a_loft_with_nearly_tangent_sides_build_at_every_wall` build (#34749).
    #[allow(clippy::too_many_arguments)]
    fn bridge_crosses_face(
        kernel: &Kernel,
        b: &Brep,
        f: FaceId,
        e: EdgeId,
        v: VertexId,
        segment: &BSplineCurve,
        tol: f64,
        check_own: bool,
    ) -> Result<bool> {
        match Self::bridge_crossing(kernel, b, f, e, v, segment, tol, check_own)? {
            // a defect of the kernel is no crossing: it is passed on (#35649 review)
            BridgeCrossing::Unsearched(cause) if cause.is_defect() || cause.is_unported() => {
                Err(cause)
            }
            found => Ok(found.crosses()),
        }
    }

    /// [`Self::bridge_crosses_face`], with the error of a crossing search that failed
    /// ([`BridgeCrossing::Unsearched`]), for the refusal that follows to keep as its cause.
    ///
    /// # Errors
    ///
    /// Those of [`Self::bridge_crosses_face`].
    #[allow(clippy::too_many_arguments)]
    fn bridge_crossing(
        kernel: &Kernel,
        b: &Brep,
        f: FaceId,
        e: EdgeId,
        v: VertexId,
        segment: &BSplineCurve,
        tol: f64,
        check_own: bool,
    ) -> Result<BridgeCrossing> {
        // any contact away from the joints is a crossing, however shallow: a transversal
        // crossing under the angle tolerance passes the edge as well, and a touch there is no
        // clearance either (#34749 review)
        let sine = 0.0;
        let bridge = Curve::from(segment.clone());
        let bridge_ivl = bridge.natural_interval();
        let bridge_ends = [
            bridge.evaluate_point(kernel, bridge_ivl.min())?,
            bridge.evaluate_point(kernel, bridge_ivl.max())?,
        ];
        let fu = face2::upward_faceuse(b, f)?.ok_or_else(|| null("face without face use"))?;
        // The bridge's two joints, by the topology: the gap's edge `e` meets it at the gap's
        // end (the bridge's end nearest that edge's ends), the edges at vertex `v` at the
        // vertex (its end nearest the vertex). The gap's own edge is checked too where
        // `check_own` (a separate bridge may cross it away from their joint, #34749 review);
        // not where `segment` is that edge's own edited curve.
        let v_point = b.vertex(v)?.point;
        let at_v = crate::topology::vertex::edges(b, v, None)?;
        // where `segment` is the gap's edge's own edited curve, its far end is a joint as well:
        // the edges at `e`'s other vertex meet it there (#34749 review)
        let far = if check_own {
            None
        } else {
            match edge::other_vertex(b, e, Some(v))? {
                Some(w) if w != v => Some((
                    crate::topology::vertex::edges(b, w, None)?,
                    b.vertex(w)?.point,
                )),
                _ => None,
            }
        };
        let nearest_end = |p: Point3| {
            if bridge_ends[0].distance(p) <= bridge_ends[1].distance(p) {
                bridge_ends[0]
            } else {
                bridge_ends[1]
            }
        };
        let mut seen: Vec<EdgeId> = Vec::new();
        for lu in b.faceuse(fu)?.loopuses.clone() {
            for other in eu::loopuse_edgeuses(b, lu)? {
                let Some(o) = eu::edge(b, other)? else {
                    continue;
                };
                if seen.contains(&o) || (o == e && !check_own) {
                    continue;
                }
                seen.push(o);
                let Some(curve) = b.edge(o)?.curve.as_ref() else {
                    continue;
                };
                let ivl = b.edge(o)?.interval;
                // a contact is exempt only at a joint this edge meets the bridge at in the
                // topology (#34749 review): an edge that merely ends near a joint has none
                let o_ends = [
                    curve.evaluate_point(kernel, ivl.min())?,
                    curve.evaluate_point(kernel, ivl.max())?,
                ];
                let mut joints: Vec<Point3> = Vec::new();
                if o == e {
                    let j = if o_ends[0]
                        .distance(bridge_ends[0])
                        .min(o_ends[1].distance(bridge_ends[0]))
                        <= o_ends[0]
                            .distance(bridge_ends[1])
                            .min(o_ends[1].distance(bridge_ends[1]))
                    {
                        bridge_ends[0]
                    } else {
                        bridge_ends[1]
                    };
                    joints.push(j);
                }
                if at_v.contains(&o) {
                    joints.push(nearest_end(v_point));
                }
                if let Some((at_w, w_point)) = &far {
                    if at_w.contains(&o) {
                        joints.push(nearest_end(*w_point));
                    }
                }
                let crossing = super::crossing_loops::curves_crossing(
                    kernel,
                    (&bridge, &bridge_ivl, tol),
                    (curve, &ivl, b.edge(o)?.tolerance),
                    &joints,
                    tol,
                    sine,
                    true,
                )?;
                if crossing.crosses() {
                    return Ok(crossing);
                }
            }
        }
        Ok(BridgeCrossing::Clear)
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
    /// Returns `None` where no such face holds both ends, or no held open section through both
    /// ends is found ([`held_section`]); a face whose section is empty
    /// (`IntersectFailure::NoIntersection`) is passed over for the next. Returns `None` too
    /// where `chord`, the straight segment between the ends, given where it lies on `ext`
    /// within `tol`, lies on the holding face within it: it is the section. Two held sections
    /// refuse the gap ([`OffsetFailure::LoopGapUncertified`]): which of them bridges it is not
    /// known, so no other bridge is tried in their place, but for a `chord` given, which the
    /// caller keeps.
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
        // The section is an edge of the face beside edges a tenth of `tol` wide. In the place of
        // a straight segment, whose ends are the gap's own, it is made as close as they are: at a
        // quarter of `tol` its ends stood 4.7e-5 beside corners of 2e-5, and the merge left the
        // edge open.
        let within = 0.25
            * if chord.is_some() {
                EDGE_OF_GAP_TOL * tol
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
                // two held sections: which one bridges is not known, so the gap is refused
                // here, not handed to another construction (#34749 review)
                Held::Two => return Err(self.loop_gap_uncertified(original, f)),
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
                if chord_on_surface(kernel, &g_ext, &g_dom, c, tol, exact)? {
                    return Ok(None);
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
                    if let Some(first) = &found {
                        // one section returned twice is one bridge (#34749)
                        if same_piece(kernel, first, &piece, tol)? {
                            continue;
                        }
                        ambiguous = true;
                        break;
                    }
                    found = Some(piece);
                }
            }
            if ambiguous {
                return Err(self.loop_gap_uncertified(original, f));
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
                // (as in the first pass: the gap is refused, not bridged some other way, #39522 review)
                Held::Two => return Err(self.loop_gap_uncertified(original, f)),
                Held::None => {}
            }
        }
        Ok(None)
    }

    /// [`Self::section_bridge`]'s section of offset face `f`'s extended surface `ext`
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
            // two ways round: no other bridge is to choose between them (#35649 review)
            Ok(Held::Two) => Err(self.loop_gap_uncertified(original, f)),
            Ok(Held::None) | Err(_) => Ok(None),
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
/// the one offset face whose original face is `across`, where it closed exactly one edge,
/// on the same original `edge`, across onto `this_orig` (`face`'s original face), and
/// `face` closed only this one. Two faces whose originals share two edges, each closing a
/// different one, closed no edge between them. `original_of` maps an offset face to its
/// original face.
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
    // the closed edges of the offset face across, and that face
    let mut across_closed = Vec::new();
    for &(other, other_across) in closed_edges {
        if other != face && original_of(other)? == Some(across) {
            across_closed.push((other, other_across));
        }
    }
    let once = closed_edges.iter().filter(|&&(f, _)| f == face).count() == 1;
    let [(other, Some((back_edge, back)))] = across_closed[..] else {
        return Ok(None);
    };
    Ok((once && back_edge == edge && back == this_orig).then_some(other))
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

/// Not upstream (#34749): `close_loop_gap`'s bridge where the edge at the gap runs along an
/// iso-parametric line of the face's surface `ext` (as extended) and the vertex lies on that
/// line's continuation: the piece of the line from the vertex to the gap's end (`ends`, in
/// that order). A lofted face's offset has such edges, the offsets of its end sections. Where
/// the shell's open face cuts one, the offset vertex is on the open face's plane, while the
/// edge's curve ends at the original vertex moved along the face's normal, short of the plane
/// by the normal's slant (0.65 mm at the 2.5 mm wall of #20595's test body). The straight
/// segment between the two leaves the curved surface, and no plane holds both ends
/// ([`OffsetExecutive::section_bridge`]), so without this the gap is refused.
///
/// The line is chosen by samples ([`iso_line`]: the edge's gap end and its points a quarter, a
/// half and three quarters of the way along lie within `tol` of it). The samples only choose
/// which line to try; they prove nothing of the edge between them, and nothing rests on that:
/// what is installed is the bridge, and its own properties are proved. It is built on `ext`,
/// a proved bound on its distance from `ext` over its whole length is within `tol`, and its ends
/// lie within `tol` of `ends`, the checks [`OffsetExecutive::section_bridge`] makes of
/// its section. A line the edge does not in fact follow gives a bridge on the face between the
/// gap's ends all the same.
///
/// Returns `None` where any of these does not hold.
///
/// Pinned by the engine's `shells_of_a_loft_with_nearly_tangent_sides_build_at_every_wall`:
/// without it the loft's 2.5 and 3 mm walls, and the #20595 file's, are refused.
///
/// # Errors
///
/// Those of the point solves, the evaluations and the iso-line's construction.
fn iso_bridge(
    kernel: &Kernel,
    ext: &Surface,
    ext_domain: &Extent2d,
    edge: &BSplineCurve,
    [from, to]: [Point3; 2],
    tol: f64,
    exact_offset: bool,
) -> Result<Option<BSplineCurve>> {
    // The vertex continues the line past the gap's end, away from the edge, and lies off it by
    // a hundredth of the gap at most: the line's own continuation, not a turn. Of the two
    // candidate lines (constant u, constant v), the one that meets this is taken.
    let lines = iso_line(kernel, ext, ext_domain, edge, [from, to], tol)?;
    let reach = max2(tol, 0.01 * from.distance(to));
    let Some(line) = lines
        .into_iter()
        .find(|line| line.beyond && line.off <= reach)
    else {
        return Ok(None);
    };
    // The rail starts at the vertex's own (u, v), not at its place on the line: the vertex may lie
    // off the line by more than `tol` (within a hundredth of the gap; so it does at the 3.5 mm wall
    // of #20595's test body), and a rail along the line would then end that far from it, leaving
    // the gap open. The rail is a (u, v) segment on `ext`, so the bridge is on the face (the
    // whole-length bound below) and its ends are held to the vertex and the gap's end.
    let mut rail = CrvOnSurf::from_uv_line(
        kernel,
        line.at_from,
        line.at_to,
        ext.clone(),
        Some(*ext_domain),
        0,
    )?;
    let knots = rail.uv_curve().knots(kernel, None)?.0;
    let (Some(&first), Some(&last)) = (knots.first(), knots.last()) else {
        return Ok(None);
    };
    let breaks: Vec<f64> = (0..=8)
        .map(|i| first + (last - first) * f64::from(i) / 8.0)
        .collect();
    let (bridge, gap) = rail.approximate_curve(kernel, &breaks, tol, true)?;
    let bridge_ivl = bridge.natural_interval();
    let ends_meet = bridge.evaluate_point(bridge_ivl.min())?.distance(from) <= tol
        && bridge.evaluate_point(bridge_ivl.max())?.distance(to) <= tol;
    if gap > tol || !ends_meet {
        return Ok(None);
    }
    // (#34749 review) the vertex and the gap's end are dropped onto `ext` one by one, so on a
    // periodic surface they may land on two branches of its period, and the rail between them
    // then runs the long way round the surface. A bridge across a gap follows the face between
    // two near points, so it is never longer than twice their chord. The bound is the control
    // polygon's length, which no non-rational B-spline exceeds (so no excursion between
    // samples escapes it); a rational bridge, which that does not bound, is not taken.
    let Ok(net) = bridge.nurb_ref() else {
        return Ok(None);
    };
    if net.is_rational() {
        return Ok(None);
    }
    let length: f64 = net
        .cpts()
        .windows(2)
        .map(|w| match w {
            [a, b] => Vec3::new(b.x - a.x, b.y - a.y, b.z - a.z).length(),
            _ => 0.0,
        })
        .sum();
    if length.is_nan() || length > 2.0 * from.distance(to) + tol {
        return Ok(None);
    }
    // the approximation's own deviation is sampled: the bridge is taken only where a proved
    // bound on its distance from `ext` over its whole length, rounding counted, is within `tol`
    let part = (&bridge, [bridge_ivl.min(), bridge_ivl.max()]);
    let bound = held_within(kernel, (ext, ext_domain), part, tol, tol, exact_offset)?;
    Ok(bound.is_some_and(|g| g <= tol).then_some(bridge))
}

/// (#34749) An iso-parametric line of `ext` the edge at a gap seems to run along: the edge's
/// gap end `to` and its points a quarter, a half and three quarters of the way lie within `tol`
/// of the line. A choice of which repair to try, not a proof about the edge between the
/// samples: each repair proves its own result ([`iso_bridge`], the near trim in
/// `close_loop_gap`). `from` is the vertex across the gap.
struct IsoLine {
    /// `from` and `to` in `ext`'s (u, v).
    at_from: Point2,
    at_to: Point2,
    /// Whether `from` lies past `to` along the line, away from the edge (else within the edge's
    /// side of `to`).
    beyond: bool,
    /// How far `from` lies off the line.
    off: f64,
}

/// The [`IsoLine`]s the edge at a gap may run along, the constant-u line first: each candidate
/// whose checked points lie on it, so a caller takes the one that also meets its own
/// conditions. None where a point does not drop onto `ext` within `tol`.
///
/// # Errors
///
/// Those of the point solves and the evaluations.
fn iso_line(
    kernel: &Kernel,
    ext: &Surface,
    ext_domain: &Extent2d,
    edge: &BSplineCurve,
    [from, to]: [Point3; 2],
    tol: f64,
) -> Result<Vec<IsoLine>> {
    let mut lines = Vec::new();
    let drop = |p: Point3| -> Result<Option<Point2>> {
        let sols = global_point_solve_starts(
            kernel,
            ext,
            ext_domain,
            SolverOperation::Minimize,
            p,
            tol,
            SolutionRequested::Single,
        )?;
        Ok(sols.first().filter(|s| s.solution_value <= tol).map(|s| {
            let [u, v, ..] = s.parameters;
            Point2::new(u, v)
        }))
    };
    let (Some(at_from), Some(at_to)) = (drop(from)?, drop(to)?) else {
        return Ok(lines);
    };
    let ivl = edge.natural_interval();
    let mut points = vec![(to, at_to)];
    for f in [0.25, 0.5, 0.75] {
        let p = edge.evaluate_point(ivl.evaluate(f))?;
        let Some(uv) = drop(p)? else {
            return Ok(lines);
        };
        points.push((p, uv));
    }
    for param in [SurfParamType::U, SurfParamType::V] {
        // the line's fixed parameter, at the gap's end; the other one runs along it
        let split = |uv: Point2| {
            if param == SurfParamType::U {
                (uv.x, uv.y)
            } else {
                (uv.y, uv.x)
            }
        };
        let (fixed, to_free) = split(at_to);
        let mut on_line = true;
        for &(p, uv) in &points {
            let (_, free) = split(uv);
            let moved = if param == SurfParamType::U {
                Point2::new(fixed, free)
            } else {
                Point2::new(free, fixed)
            };
            on_line &= ext.evaluate_point(kernel, moved)?.distance(p) <= tol;
        }
        if !on_line {
            continue;
        }
        let (_, from_free) = split(at_from);
        let (_, mid_free) = split(points.get(2).map_or(at_to, |&(_, uv)| uv));
        let on_line_at = if param == SurfParamType::U {
            Point2::new(fixed, from_free)
        } else {
            Point2::new(from_free, fixed)
        };
        lines.push(IsoLine {
            at_to,
            at_from,
            beyond: (from_free - to_free) * (mid_free - to_free) < 0.0,
            off: ext.evaluate_point(kernel, on_line_at)?.distance(from),
        });
    }
    Ok(lines)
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
    let part = (chord, [ivl.min(), ivl.max()]);
    let bound = held_within(kernel, (ext, ext_domain), part, tol, tol, exact_offset)?;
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

/// Whether bridge pieces `a` and `b` (each run between the same two ends, the same way) are
/// one section found twice: proved within `tol` of each other over their whole length, on
/// control points ([`same_curve_within`]); points sampled along them prove nothing between
/// the samples (#34749 review). The surface intersector can return a section as two overlapping
/// curves; on #20595's loft shelled 3.8 and 4 mm thick the two copies of a bridge lay
/// 5e-7 mm and 9e-5 mm apart against tolerances of 0.016 and 0.0002, and the gap was refused
/// as ambiguous although only one bridge exists (#34749). Two pieces that part by more than
/// `tol` anywhere, or that cannot be proved one, are still two bridges.
///
/// # Errors
///
/// Those of the proof's drops and piece extraction.
fn same_piece(kernel: &Kernel, a: &BSplineCurve, b: &BSplineCurve, tol: f64) -> Result<bool> {
    same_curve_within(
        kernel,
        &Curve::from(a.clone()),
        &Curve::from(b.clone()),
        false,
        tol,
    )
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
        if let Some(first) = &found {
            // one section returned twice is one bridge (#34749)
            if same_piece(kernel, first, &piece, tol)? {
                continue;
            }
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

/// The longest loop gap, in multiples of the body's tolerance, that [`OffsetExecutive::close_loop_gap`]
/// closes by the vertex's tolerance instead of a bridge edge (#34749): a gap this short is the
/// rounding of the two intersections that end there, and an edge that short is a sliver the
/// merge refuses. 64 tolerances is 0.00064 mm at the B-rep's usual 0.00001 mm.
const TOLERANCE_GAP_FACTOR: f64 = 64.0;

/// The longest loop gap closed by a vertex's tolerance: [`TOLERANCE_GAP_FACTOR`] times the
/// body's tolerance (6.4e-4 mm at 1e-5), never the loop's own working tolerance, which is ten
/// times its edges' or the approximation's and would let a vertex swallow millimetres (#34749).
/// Pinned by the engine's `shells_of_a_loft_with_nearly_tangent_sides_build_at_every_wall`: by
/// the loop's tolerance, the loft's 1, 3.8 and 4 mm walls were refused.
pub(crate) fn tolerance_gap(b: &Brep) -> f64 {
    TOLERANCE_GAP_FACTOR * b.tolerance()
}

/// Not upstream (#34749), asked for by [`Kernel::mate_parted_tangent_edges`]: mends the trims of a
/// shell that turn too sharply for the check (`SmBSplineCurve::Test #13`) or kink at a knot
/// (`Test #7`), and the curves of their edges with them.
///
/// Two offset walls that meet at a thousandth of a radian cross where the error of their fits
/// says, and the edge they meet in steps sideways by a few micrometres, within its tolerance: on
/// the loft of #20595, at 7 of 123 walls. The faces and the volume are right, and the check
/// refuses the body for the radius of that step.
/// [`heal_trim_cusps`](crate::heal::curve_cusps::heal_trim_cusps) bridges it within the edge's
/// tolerance, or within [`tolerance_gap`], which the edge then takes as its tolerance where
/// nothing else of the shell comes to lie within that ([`raise_is_clear`]).
///
/// Nothing is let through here: the caller's check judges the body as this leaves it. A shell
/// with no such trim is left as it is, and so is one the healing cannot mend.
///
/// Pinned by the engine's `a_lofted_shell_whose_edge_steps_sideways_builds`: without it, that
/// loft's walls of 3.8, 4.05, 4.15, 4.2 and 4.35 mm with both ends open, and of 4.05 and 4.3 mm
/// with the round end open, are refused.
///
/// # Errors
///
/// A cancellation or a kernel defect of the healing.
pub(super) fn mend_sharp_trims(k: &mut Kernel, shell: &mut Brep) -> Result<()> {
    let most = tolerance_gap(shell);
    let owners = curve_owners(shell);
    let mended = crate::topology::brep::p3::edit_brep(k, shell, |k, b, scope| {
        // the check reads the trims an edge has none of as it makes them itself: they are made
        // first, or the sharp ones among them are found only there
        crate::topology::brep::p2::create_missing_uv_trim_curves(k, b)?;
        heal_trims_where_clear(k, b, most, scope.env)
    });
    give_back_curves(shell, &owners)?;
    match mended {
        // a defect of the kernel is no refusal of the geometry: it is passed on (#34749 review)
        Err(e) if e.is_defect() => Err(e),
        mended => crate::error::ignored(mended).map(|_| ()),
    }
}

/// Who owns the curve of each edge of `shell`.
fn curve_owners(shell: &Brep) -> Vec<(EdgeId, Option<ObjectRef>)> {
    let owner = |e: &crate::topology::Edge| e.curve.as_ref().and_then(Curve::owner);
    shell
        .edges()
        .iter()
        .map(|(e, edge)| (e, owner(edge)))
        .collect()
}

/// Gives the curves made anew since `owners` was read ([`curve_owners`]) to the owners of those they
/// replace. An edit under the kernel's own names binds them to its name of the edge, which is given
/// back only where the B-rep's scheme names its entities: in a shell named by its caller the edge's
/// curve was then not the edge's own, and the check refused it (`CurveNotOwnedByEdge`, #40645 review).
/// Pinned by `a_curve_made_anew_goes_to_the_owner_of_the_one_it_replaces`.
fn give_back_curves(shell: &mut Brep, owners: &[(EdgeId, Option<ObjectRef>)]) -> Result<()> {
    for &(e, owner) in owners {
        let now = shell.edges().get(e).and_then(|edge| edge.curve.as_ref());
        if owner.is_none() || now.is_none_or(|curve| curve.owner() == owner) {
            continue;
        }
        if let Some(curve) = shell.edge_mut(e)?.curve.as_mut() {
            curve.set_owner(owner, None);
        }
        // (and the edge's own record of who owns its geometry, which the check compares with)
        shell.set_geometry_owner_key(EntityRef::Edge(e), owner);
    }
    Ok(())
}

/// [`heal_trim_cusps`] of a body whose faces are merged, so that no vertex of it has a copy: an
/// edge's tolerance grows to `most`, or to how far off it a trim lay before, only where nothing
/// else of the body comes to lie within that ([`raise_is_clear`]).
///
/// # Errors
///
/// Those of the healing and of the clearance's proof.
pub(crate) fn heal_trims_where_clear(
    k: &Kernel,
    b: &mut Brep,
    most: f64,
    env: &mut edge::NotifyEnv<'_>,
) -> Result<Vec<HealedTrim>> {
    let mut clear = |k: &Kernel, b: &Brep, e: EdgeId, curve: &Curve, r: f64| {
        let ivl = b.edge(e)?.interval;
        raise_is_clear(k, b, e, (curve, &ivl), r, |_, _| Ok(false))
    };
    let growth = Growth {
        most,
        clear: &mut clear,
    };
    heal_trim_cusps(k, b, Some(growth), env)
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

    /// The vertex of `original` that the start of offset edge use `u` is the offset of: where the
    /// edge use it was made from starts, or its mate's ends. `None` for an edge the offset added.
    fn original_start(&self, original: &Brep, b: &Brep, u: EdgeuseId) -> Result<Option<VertexId>> {
        if let [from] = self.edgeuse_to_edgeuses.firsts(u).as_slice() {
            return Ok(Some(edgeuse_vertex(original, *from)?));
        }
        match self
            .edgeuse_to_edgeuses
            .firsts(required_mate(b, u)?)
            .as_slice()
        {
            [from] => Ok(Some(edgeuse_vertex(
                original,
                required_mate(original, *from)?,
            )?)),
            _ => Ok(None),
        }
    }

    /// The vertex of `original` that offset vertex `v` is the offset of, by the edge uses that start
    /// there ([`Self::original_start`]); `None` where they name none, or more than one.
    fn original_vertex(&self, original: &Brep, b: &Brep, v: VertexId) -> Result<Option<VertexId>> {
        let mut found = None;
        for e in crate::topology::vertex::edges(b, v, None)? {
            for u in edge::edgeuses(b, e, None, None)? {
                if edgeuse_vertex(b, u)? != v {
                    continue;
                }
                let Some(from) = self.original_start(original, b, u)? else {
                    continue;
                };
                if *found.get_or_insert(from) != from {
                    return Ok(None);
                }
            }
        }
        Ok(found)
    }

    /// Whether offset vertices `v` and `w` are copies of one another on neighbouring offset faces
    /// ([`ball_is_clear`]): each is the offset of one vertex of `original`, the same one.
    fn are_copies(&self, original: &Brep, b: &Brep, v: VertexId, w: VertexId) -> Result<bool> {
        let of_v = self.original_vertex(original, b, v)?;
        Ok(of_v.is_some() && self.original_vertex(original, b, w)? == of_v)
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
pub(super) fn set_edge_curve(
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

    /// #40645 (review): in a box whose edges a caller names, an edit under the kernel's names gives an
    /// edge's new curve to the kernel's name of it, which no scheme gives back: the curve is not the
    /// edge's own, as the check asks. It goes to the owner of the one it replaces, in the curve and in
    /// the edge's own record of it; the others stay.
    #[test]
    fn a_curve_made_anew_goes_to_the_owner_of_the_one_it_replaces() {
        use crate::topology::brep::p3::edit_brep;
        use crate::topology::NamingScheme;
        let mut k = Kernel::default();
        let made =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0);
        let mut b = made.unwrap();
        let edges = b.edge_list().to_vec();
        for (i, &e) in edges.iter().enumerate() {
            let mut owner = b.owner_identity(EntityRef::Edge(e));
            owner.key = crate::geom::attribute::ObjectKey(7000 + i as u64);
            let curve = b.edge_mut(e).unwrap().curve.as_mut().unwrap();
            curve.set_owner(Some(owner), None);
            b.set_geometry_owner_key(EntityRef::Edge(e), Some(owner));
        }
        b.set_naming(NamingScheme::Caller);
        // the owner the curve names, and the one the edge has on record
        let named = |b: &Brep, e: EdgeId| {
            let owner = b.edge(e).unwrap().curve.as_ref().unwrap().owner();
            [owner, Some(b.owner_identity(EntityRef::Edge(e)))]
        };
        let owners = curve_owners(&b);
        let given = |e: EdgeId| owners.iter().find(|(at, _)| *at == e).unwrap().1;
        assert!(edges.iter().all(|&e| given(e).is_some()));
        assert!(edges.iter().all(|&e| named(&b, e) == [given(e); 2]));
        edit_brep(&mut k, &mut b, |_, b, scope| {
            let curve = b.edge(edges[3])?.curve.as_ref().unwrap();
            let curve = curve.clone_for_evaluation()?;
            edge::replace_3d_curve(b, edges[3], Some(curve), scope.env)
        })
        .unwrap();
        let anew = named(&b, edges[3]);
        assert!(
            anew.iter().all(|owner| *owner != given(edges[3])),
            "the kernel's name of the edge: {anew:?}"
        );
        give_back_curves(&mut b, &owners).unwrap();
        assert!(edges.iter().all(|&e| named(&b, e) == [given(e); 2]));
    }

    /// (solidcraft#39522 review) A near trim raises its edge to 2e-4, and with it the vertex of the
    /// far joint, whose two ends lie 1.02e-4 to either side of it. The gap of 2.04e-4 is wider than
    /// the raised tolerance, so the trim was let through; but both ends then lie within the vertex's,
    /// and the run that closes the narrow gaps passes the joint over. One end at the vertex, or a
    /// vertex that covered both before the raise, hides nothing.
    #[test]
    fn a_raise_that_covers_the_far_joint_hides_it() {
        let hidden = |gaps: LoopGaps, gap, to_vertex, own| {
            gaps.hidden(gap, to_vertex, [1e-5, 2e-4], [own, 2e-4])
        };
        let past = LoopGaps::PastTolerance;
        assert!(hidden(past, 2.04e-4, [1.02e-4; 2], 1e-5));
        assert!(
            hidden(past, 1.5e-4, [0.0, 1.5e-4], 1e-5),
            "within the raise"
        );
        assert!(!hidden(past, 2.04e-4, [0.0, 2.04e-4], 1e-5), "bridged");
        assert!(!hidden(past, 2.04e-4, [1.02e-4; 2], 2e-4), "covered before");
        assert!(!hidden(past, 4.1e-4, [2.05e-4; 2], 1e-5), "past the vertex");
        // (a gap within the raised tolerance that the vertex covered before was not seen before either,
        // #35649 review)
        let ten = LoopGaps::PastTenTolerances;
        assert!(!hidden(ten, 2e-4, [1e-4; 2], 2e-4), "covered before");
        assert!(hidden(ten, 2e-4, [1e-4; 2], 1e-5), "seen before");
        let bridged = LoopGaps::BridgedPastTenTolerances;
        assert!(!hidden(bridged, 2.04e-4, [1.02e-4; 2], 1e-5));
    }

    /// (solidcraft#39522 review) The cap of a thickened sheet's corner takes a trim for a stretch cut
    /// off. A gap left to the vertex's grown tolerance was told as one, though no edge was cut.
    #[test]
    fn a_gap_the_vertex_covers_is_no_stretch_cut_off() {
        let ends = [0.0, 1e-4].map(|x| Point3::new(x, 0.0, 0.0));
        let told = |closed: GapClosed, counts| {
            let stretch = closed.stretch((ends[0], ends[1]), counts);
            stretch.map(|(from, to, _)| [from.x, to.x])
        };
        assert_eq!(told(GapClosed::Covered, true), None);
        assert_eq!(told(GapClosed::Trimmed, true), Some([0.0, 1e-4]));
        assert_eq!(told(GapClosed::Trimmed, false), None);
        let bridged = GapClosed::Bridged(ends[1], ends[0], None);
        assert_eq!(told(bridged, false), Some([1e-4, 0.0]));
    }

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

    /// (#34749 review) Two bridge pieces between the same ends are one only where that is
    /// proved over their whole length. A line from (0, 0, 0) to (1, 0, 0), and a path between
    /// the same ends that rises to y = 0.1 at x = 1/16 and is back on the line at x = 1/8,
    /// agree at every eighth of either curve's parameter (the bump lies between the eighths of
    /// the path's), where the old check sampled them, yet part by 0.1: two pieces. The line and
    /// the same line as a cubic are one.
    #[test]
    fn a_bump_between_the_sample_points_keeps_two_bridge_pieces_apart() {
        let kernel = Kernel::default();
        let line = spline(
            &[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]],
            1,
            &[0.0, 0.0, 1.0, 1.0],
        );
        let bumped = spline(
            &[
                [0.0, 0.0, 0.0],
                [0.0625, 0.1, 0.0],
                [0.125, 0.0, 0.0],
                [1.0, 0.0, 0.0],
            ],
            1,
            &[0.0, 0.0, 0.05, 0.1, 1.0, 1.0],
        );
        assert!(!same_piece(&kernel, &line, &bumped, 1e-3).unwrap());
        assert!(!same_piece(&kernel, &bumped, &line, 1e-3).unwrap());
        let cubic = spline(
            &[
                [0.0, 0.0, 0.0],
                [1.0 / 3.0, 0.0, 0.0],
                [2.0 / 3.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
            ],
            3,
            &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        );
        assert!(same_piece(&kernel, &line, &cubic, 1e-3).unwrap());
    }

    /// (#34749) Two copies of one bridge need not share a parameterisation: a line from
    /// (0, 0, 0) to (1, 0, 0), and a cubic 2e-5 beside it whose x runs `0.96 s + 0.12 s² −
    /// 0.08 s³` (control points at x = 0, 0.32, 0.68, 1), are one piece within 1e-4. On the
    /// quarters of the line alone the control points part by more than 1e-3, as the cubic's
    /// parameter runs ahead of the line's; the pieces that bound is over 1e-4 are halved until it
    /// is under, as #20595's 4 mm walls need. The bump of the test above still keeps its pieces
    /// apart.
    #[test]
    fn copies_of_a_bridge_parametrised_differently_are_one_piece() {
        let kernel = Kernel::default();
        let line = spline(
            &[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]],
            1,
            &[0.0, 0.0, 1.0, 1.0],
        );
        let uneven = spline(
            &[
                [0.0, 2e-5, 0.0],
                [0.32, 2e-5, 0.0],
                [0.68, 2e-5, 0.0],
                [1.0, 2e-5, 0.0],
            ],
            3,
            &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        );
        assert!(same_piece(&kernel, &line, &uneven, 1e-4).unwrap());
        assert!(same_piece(&kernel, &uneven, &line, 1e-4).unwrap());
        // 2e-5 apart: not one piece within 1e-5, however finely it is halved
        assert!(!same_piece(&kernel, &line, &uneven, 1e-5).unwrap());
    }

    /// (#34749 review) A vertex's tolerance may grow over a sliver gap only where its ball
    /// reaches nothing else: on a 10 mm box, a ball of 9.9 mm about the corner (0, 0, 10) holds
    /// no other vertex or edge of the three faces round it, while one of 10.5 mm holds the
    /// corners 10 mm away and the edges through them.
    #[test]
    fn a_vertex_ball_that_reaches_another_vertex_is_not_clear() {
        use crate::primitive::api_primitives::create_box;

        let mut kernel = Kernel::default();
        let b = create_box(&mut kernel, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let v = bp1::vertices(&b, None)
            .unwrap()
            .into_iter()
            .find(|&v| {
                b.vertex(v)
                    .unwrap()
                    .point
                    .distance(Point3::new(0.0, 0.0, 10.0))
                    < 1e-9
            })
            .unwrap();
        let none = |_| Ok(false);
        assert!(ball_is_clear(&kernel, &b, v, 9.9, none).unwrap());
        assert!(!ball_is_clear(&kernel, &b, v, 10.5, none).unwrap());
    }

    /// A 10 mm box from the origin, and beside it in the same body one of the size given from its
    /// least corner.
    fn two_boxes(kernel: &mut Kernel, from: Point3, [x, y, z]: [f64; 3]) -> Brep {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::primitive::api_primitives::create_box;
        use crate::primitive::primitive_creation::p1::PrimitiveCreation;

        let mut b = create_box(kernel, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let mut frame = Axis2Placement::default();
        frame.set_canonical(from, Vec3::X, Vec3::Y).unwrap();
        PrimitiveCreation::new(b.infinite_region(), 0, true)
            .create_box(kernel, &mut b, x, y, z, &frame)
            .unwrap();
        b.refresh_cached_topology();
        b
    }

    /// The first edge of `b` whose middle is `at`.
    fn edge_about(kernel: &Kernel, b: &Brep, at: Point3) -> EdgeId {
        let found = b.edge_list().iter().copied().find(|&e| {
            let of = b.edge(e).unwrap();
            let middle = of.interval.evaluate(0.5);
            let p = of.curve.as_ref().unwrap().evaluate_point(kernel, middle);
            p.unwrap().distance(at) < 1e-9
        });
        found.unwrap()
    }

    /// (#35649 review) A ball that reaches a corner of a separate piece of the body is not clear,
    /// though the edges that come into it end there. Above the corner (0, 0, 10) of a 10 mm box
    /// stands a second box, its corner 0.5 mm away and on no face of the first one: a ball of
    /// 0.4 mm holds neither the corner nor its edges, one of 0.6 mm both, unless the corner is told
    /// to be a copy of the vertex, as a neighbouring offset face's own copy is. The check read
    /// only the vertices of the faces at the vertex and left out every edge that ends in the ball.
    #[test]
    fn a_vertex_ball_that_reaches_a_corner_of_another_piece_is_not_clear() {
        let mut kernel = Kernel::default();
        let b = two_boxes(&mut kernel, Point3::new(0.0, 0.0, 10.5), [1.0; 3]);
        let corner = |z: f64| {
            let at = Point3::new(0.0, 0.0, z);
            let mut all = b.vertex_list().iter().copied();
            all.find(|&v| b.vertex(v).unwrap().point.distance(at) < 1e-9)
                .unwrap()
        };
        let (v, other) = (corner(10.0), corner(10.5));
        let clear = |r: f64, copy: Option<VertexId>| {
            ball_is_clear(&kernel, &b, v, r, |w| Ok(Some(w) == copy)).unwrap()
        };
        assert!(clear(0.4, None));
        assert!(!clear(0.6, None), "the other box's corner is in the ball");
        assert!(clear(0.6, Some(other)));
    }

    /// (#35649 review) A face of another piece is reached by its inside alone: 0.0003 mm above the
    /// corner (0, 0, 10) of a 10 mm box lies the bottom of a second box, whose corners and edges are
    /// 5 mm away. A ball of 0.0002 mm about the corner is clear and so is that tube about the edge
    /// from it, and of 0.0004 mm neither is. Asked of vertices and edges only, all four were.
    #[test]
    fn a_raise_that_reaches_the_inside_of_a_face_of_another_piece_is_not_clear() {
        let mut kernel = Kernel::default();
        let from = Point3::new(-5.0, -5.0, 10.0003);
        let b = two_boxes(&mut kernel, from, [20.0, 10.0, 1.0]);
        let corner = Point3::new(0.0, 0.0, 10.0);
        let mut all = b.vertex_list().iter().copied();
        let v = all.find(|&v| b.vertex(v).unwrap().point.distance(corner) < 1e-9);
        let v = v.unwrap();
        let ball = |r: f64| ball_is_clear(&kernel, &b, v, r, |_| Ok(false)).unwrap();
        assert_eq!((ball(2e-4), ball(4e-4)), (true, false));
        let e = edge_about(&kernel, &b, Point3::new(5.0, 0.0, 10.0));
        let (curve, ivl) = (
            b.edge(e).unwrap().curve.clone().unwrap(),
            b.edge(e).unwrap().interval,
        );
        let tube = |r: f64| tube_is_clear(&kernel, &b, e, &curve, &ivl, r).unwrap();
        assert_eq!((tube(2e-4), tube(4e-4)), (true, false));
    }

    /// (#34749) An edge meets the vertex where its own vertex already lies on it, though its curve
    /// ends a gap away: that gap is what the vertex is grown for. The corner of the second box of
    /// `a_vertex_ball_that_reaches_a_corner_of_another_piece_is_not_clear` is moved onto the first
    /// one's, and its edges' curves still end 0.5 mm off: a ball of 0.6 mm is clear. Back at the
    /// curves' ends the same ball is not. Telling only copies apart, the check took those edges for
    /// strangers and refused 36 shells of the dome of #25995 and the loft of #20595.
    #[test]
    fn a_vertex_ball_is_clear_of_an_edge_whose_vertex_is_already_there() {
        let mut kernel = Kernel::default();
        let mut b = two_boxes(&mut kernel, Point3::new(0.0, 0.0, 10.5), [1.0; 3]);
        let at = |b: &Brep, z: f64| {
            let p = Point3::new(0.0, 0.0, z);
            let mut all = b.vertex_list().iter().copied();
            all.find(|&v| b.vertex(v).unwrap().point.distance(p) < 1e-9)
                .unwrap()
        };
        let (v, other) = (at(&b, 10.0), at(&b, 10.5));
        let clear = |b: &Brep| ball_is_clear(&kernel, b, v, 0.6, |_| Ok(false)).unwrap();
        assert!(!clear(&b), "the other box's corner is in the ball");
        b.vertex_mut(other).unwrap().point = b.vertex(v).unwrap().point;
        assert!(clear(&b), "its corner is the vertex, its edges meet it");
    }

    /// (#35649 review) A loop gap's close certifies what the vertex covers, not the gap alone:
    /// the box's corner (0, 0, 10) taken at 0.0003 mm above its top face, with a gap of
    /// 0.0001 mm along x, needs a cover of 0.0003 mm (the vertex's own projection onto each of
    /// its three faces is the corner), within the projection's rounding; on the gap alone the vertex would grow to 0.0002 mm and
    /// leave its top face 0.0003 mm away, past half of it. A point on all three faces needs
    /// just the gap.
    #[test]
    fn a_gap_cover_takes_the_vertex_off_its_face_into_account() {
        use crate::primitive::api_primitives::create_box;

        let mut kernel = Kernel::default();
        let mut b = create_box(&mut kernel, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let corner = Point3::new(0.0, 0.0, 10.0);
        let v = bp1::vertices(&b, None)
            .unwrap()
            .into_iter()
            .find(|&v| b.vertex(v).unwrap().point.distance(corner) < 1e-9)
            .unwrap();
        assert_eq!(crate::topology::vertex::faces(&b, v).unwrap().len(), 3);
        let (off, gap) = (3.0e-4, 1.0e-4);
        let p = Point3::new(0.0, 0.0, 10.0 + off);
        let end = Point3::new(gap, 0.0, 10.0 + off);
        let mut none = |_: &Brep, _: FaceId| Ok(None);
        let cover = certified_gap_cover(&kernel, &mut b, v, p, end, &mut none)
            .unwrap()
            .unwrap();
        // the height the point has: 10 + 0.0003 rounds, and the enclosure is exact on a plane
        // (the subtraction from 10 is exact), so the cover is that height, not 0.0003 itself
        let lift = p.z - 10.0;
        assert!(
            cover >= lift && cover <= lift + 1e-9,
            "cover {cover:e}, height {lift:e}"
        );
        assert!(
            2.0 * gap / 2.0 < off,
            "twice the gap alone leaves the face out"
        );
        let end = Point3::new(gap, 0.0, 10.0);
        let on = certified_gap_cover(&kernel, &mut b, v, corner, end, &mut none)
            .unwrap()
            .unwrap();
        assert!(on >= gap && on <= gap + 1e-9, "cover on the faces {on:e}");
    }

    /// #35649: a face's surface can end short of its corner while the loops are closed, its trims
    /// running on past it; the offset lengthens it afterwards. A box's top face is given a surface
    /// that ends 0.5 mm before the corner in both directions: by that surface alone the corner is
    /// 0.5 * sqrt(2) mm off the face and its gap of 0.0001 mm was never covered. On the surface the
    /// face will have, the box's own, it lies on the face and needs just the gap; one 0.0003 mm above
    /// it needs that height.
    #[test]
    fn a_gap_cover_is_measured_on_the_surface_the_face_will_have() {
        use crate::primitive::api_primitives::create_box;

        let mut kernel = Kernel::default();
        let mut b = create_box(&mut kernel, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let corner = Point3::new(0.0, 0.0, 10.0);
        let vertices = bp1::vertices(&b, None).unwrap();
        let near = |b: &Brep, v: VertexId, at: Point3| b.vertex(v).unwrap().point.distance(at);
        let v = vertices
            .iter()
            .copied()
            .find(|&v| near(&b, v, corner) < 1e-9);
        let v = v.unwrap();
        crate::topology::brep::p2::create_missing_uv_trim_curves(&kernel, &mut b).unwrap();
        let faces = crate::topology::vertex::faces(&b, v).unwrap();
        let top = faces.into_iter().find(|&f| {
            let on = crate::topology::face::p4::vertices(&b, f, None, false, None).unwrap();
            on.iter()
                .all(|&w| (b.vertex(w).unwrap().point.z - 10.0).abs() < 1e-9)
        });
        let top = top.unwrap();
        // the plane as a spline on its own parameters, then the part of it 0.5 short of the corner
        let whole = b.face(top).unwrap().surface.clone().unwrap();
        let domain = b.face(top).unwrap().uv_domain;
        let point = |u: f64, v: f64| whole.evaluate_point(&kernel, Point2::new(u, v)).unwrap();
        let (lo, hi) = (domain.min(), domain.max());
        let least = |along: f64, a: Point3, b: Point3| {
            let cut = 0.5 / a.distance(b) * along;
            if a.distance(corner) < b.distance(corner) {
                [cut, 0.0]
            } else {
                [0.0, cut]
            }
        };
        let mid = Point2::new(0.5 * (lo.x + hi.x), 0.5 * (lo.y + hi.y));
        let [u0, u1] = least(hi.x - lo.x, point(lo.x, mid.y), point(hi.x, mid.y));
        let [v0, v1] = least(hi.y - lo.y, point(mid.x, lo.y), point(mid.x, hi.y));
        let (u0, u1, v0, v1) = (lo.x + u0, hi.x - u1, lo.y + v0, hi.y - v1);
        let c = |u: f64, v: f64| {
            let p = point(u, v);
            CPoint::new(p.x, p.y, p.z, NOW)
        };
        let net = crate::nurbs::srf_basic::Surface::new(
            vec![vec![c(u0, v0), c(u0, v1)], vec![c(u1, v0), c(u1, v1)]],
            1,
            1,
            vec![u0, u0, u1, u1],
            vec![v0, v0, v1, v1],
        );
        let short = crate::nurbs::b_spline_surface::BSplineSurface::from_gw_nurb(&net.unwrap());
        let short = Surface::from(short);
        let face = b.face_mut(top).unwrap();
        face.uv_domain = short.natural_uv_domain_with_nurb(&kernel).unwrap();
        face.surface = Some(short);

        let (off, gap) = (3.0e-4, 1.0e-4);
        let end = Point3::new(gap, 0.0, 10.0);
        let mut none = |_: &Brep, _: FaceId| Ok(None);
        let as_it_stands = certified_gap_cover(&kernel, &mut b, v, corner, end, &mut none);
        let far = as_it_stands.unwrap().is_none_or(|cover| cover > 0.7);
        assert!(far, "the surface ends short of the corner");
        let mut longer = |_: &Brep, f: FaceId| Ok((f == top).then(|| whole.clone()));
        let on = certified_gap_cover(&kernel, &mut b, v, corner, end, &mut longer);
        let on = on.unwrap().unwrap();
        assert!(on >= gap && on <= gap + 1e-9, "cover {on:e}");
        let (p, end) = (
            Point3::new(0.0, 0.0, 10.0 + off),
            Point3::new(gap, 0.0, 10.0 + off),
        );
        let above = certified_gap_cover(&kernel, &mut b, v, p, end, &mut longer);
        let (above, lift) = (above.unwrap().unwrap(), p.z - 10.0);
        assert!(above >= lift && above <= lift + 1e-9, "cover {above:e}");
    }

    /// (#35649 review) A defect of the kernel, a part of it not written and a stop end a gap's
    /// certification as themselves. A geometric refusal, as of a vertex that has no foot on its face,
    /// only leaves the gap without a proof, to be bridged.
    #[test]
    fn a_defect_met_while_a_gap_is_certified_is_the_answer() {
        const OP: &str = "gap cover test";
        let defect = SolidError::offset(OP, OffsetFailure::Defect { why: "x" });
        assert!(defect.is_defect(), "{defect:?}");
        assert!(ends_the_cover(&defect));
        assert!(ends_the_cover(&SolidError::unported(OP, "a surface kind")));
        assert!(!ends_the_cover(&SolidError::invalid_input(OP, "no foot")));
    }

    /// (#34749 review) A raised edge's tube is clear only where every other vertex and every edge
    /// not at its ends lies outside it: on a 10 mm box the bottom front edge's parallel at the
    /// top lies 10 mm away (the nearest edge not at its ends), so a tube of 9.9 mm is clear and
    /// one of 10.5 mm is not.
    #[test]
    fn a_raised_edges_tube_that_reaches_another_edge_is_not_clear() {
        use crate::primitive::api_primitives::create_box;

        let mut kernel = Kernel::default();
        let b = create_box(&mut kernel, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let at = |p: Point3| {
            b.edge_list()
                .iter()
                .copied()
                .find(|&e| {
                    let c = b.edge(e).unwrap();
                    let ivl = c.interval;
                    let curve = c.curve.as_ref().unwrap();
                    let mid = curve.evaluate_point(&kernel, ivl.evaluate(0.5)).unwrap();
                    mid.distance(p) < 1e-9
                })
                .unwrap()
        };
        let e = at(Point3::new(5.0, 0.0, 0.0));
        let curve = b.edge(e).unwrap().curve.clone().unwrap();
        let ivl = b.edge(e).unwrap().interval;
        assert!(tube_is_clear(&kernel, &b, e, &curve, &ivl, 9.9).unwrap());
        assert!(!tube_is_clear(&kernel, &b, e, &curve, &ivl, 10.5).unwrap());
    }

    /// (#34749 review) Two curves that meet are left out against each other only over the stretches
    /// on which they run apart. From the line (0, 0, 0) to (10, 0, 0) a polyline rises 5 mm, at the
    /// line's end or from its middle, and comes on to 3 mm off the line: they lie more than 1 mm
    /// apart but for their joint, which has a stretch on each side of the line's middle. One that
    /// comes back to 0.5 mm off the line does not, far from the joint or just beside it.
    #[test]
    fn a_curve_meeting_another_at_an_end_is_proved_apart_beyond_their_joint() {
        let kernel = Kernel::default();
        let unit = Extent1d::from_min_max(0.0, 1.0);
        let ends = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]];
        let line = Curve::from(spline(&ends, 1, &[0.0, 0.0, 1.0, 1.0]));
        for from in [0.0, 5.0] {
            let rises_and_ends = |rise: f64, x: f64, y: f64| {
                let points = [[from, 0.0, 0.0], [from, rise, 0.0], [from + x, y, 0.0]];
                Curve::from(spline(&points, 1, &[0.0, 0.0, 0.5, 1.0, 1.0]))
            };
            let apart = |c: &Curve| {
                let at = Point3::new(from, 0.0, 0.0);
                let joints = joints_at(&kernel, (&line, &unit), (c, &unit), (at, 1e-6), (at, 1e-6));
                let joints = joints.unwrap().expect("they part");
                assert_eq!(joints.len(), if from > 0.0 { 2 } else { 1 });
                let proved = |joints: &[Joint]| {
                    curves_apart(&kernel, &line, &unit, c, &unit, 1.0, joints).unwrap()
                };
                assert_eq!(proved(&[]), Some(false), "they meet at {from}");
                proved(&joints)
            };
            assert_eq!(apart(&rises_and_ends(5.0, 4.0, 3.0)), Some(true));
            assert_eq!(apart(&rises_and_ends(5.0, 4.0, 0.5)), Some(false));
            assert_eq!(apart(&rises_and_ends(1.5, 0.5, 0.5)), Some(false));
        }
    }

    /// (#34749 review) Two curves whose ends lie within a tolerance of their joint, but not at one
    /// point, can cross far beyond it when they part slowly. The line (10 t, 0, 0) and the line from
    /// (0, -0.01, 0) to (10, 0.01, 0) part at a sine of 0.002, and cross at (5, 0, 0): within 0.02
    /// of the origin they have a joint only if that is seen, so there is none. Started as far apart
    /// but at a right angle, they cross 0.01 from the joint, inside its zone, and the joint stands.
    #[test]
    fn two_curves_that_start_apart_are_not_left_out_where_they_cross() {
        let kernel = Kernel::default();
        let unit = Extent1d::from_min_max(0.0, 1.0);
        let knots = [0.0, 0.0, 1.0, 1.0];
        let line = |a: [f64; 3], b: [f64; 3]| Curve::from(spline(&[a, b], 1, &knots));
        let a = line([0.0, 0.0, 0.0], [10.0, 0.0, 0.0]);
        let joints = |c: &Curve| {
            joints_at(
                &kernel,
                (&a, &unit),
                (c, &unit),
                (Point3::ZERO, 0.02),
                (Point3::ZERO, 0.02),
            )
            .unwrap()
            .map(|found| found.len())
        };
        assert_eq!(joints(&line([0.0, -0.01, 0.0], [10.0, 0.01, 0.0])), None);
        assert_eq!(joints(&line([0.0, -0.01, 0.0], [0.0, 9.0, 0.0])), Some(1));
        // from one point the slow pair is a joint, as before
        assert_eq!(joints(&line([0.0, 0.0, 0.0], [10.0, 0.02, 0.0])), Some(1));
    }

    /// (#34749 review) A curve of more spans than one question for a leaving angle reads is halved
    /// until it has few enough, and its joint is that part. A curve of 5000 spans runs up from the
    /// start of a line at a slope of 1/2: their joint is its first half, and past it their boxes hold
    /// them apart.
    #[test]
    fn a_curve_of_many_spans_has_its_joint_over_a_part_of_them() {
        let kernel = Kernel::default();
        let points: Vec<[f64; 3]> = (0..=5000)
            .map(|i| [f64::from(i), 0.5 * f64::from(i), 0.0])
            .collect();
        let knots = [0].into_iter().chain(0..=5000).chain([5000]);
        let knots: Vec<f64> = knots.map(f64::from).collect();
        let long = Curve::from(spline(&points, 1, &knots));
        let ends = [[0.0, 0.0, 0.0], [5000.0, 0.0, 0.0]];
        let line = Curve::from(spline(&ends, 1, &[0.0, 0.0, 1.0, 1.0]));
        let all = Extent1d::from_min_max(0.0, 5000.0);
        let unit = Extent1d::from_min_max(0.0, 1.0);
        let joints = joints_at(
            &kernel,
            (&line, &unit),
            (&long, &all),
            (Point3::ZERO, 1e-6),
            (Point3::ZERO, 1e-6),
        );
        let joints = joints.unwrap().expect("they part");
        let [joint] = joints.as_slice() else {
            panic!("{} joints", joints.len());
        };
        assert_eq!((joint.a, joint.c), ([0.0, 0.5], [0.0, 2500.0]));
        let apart = curves_apart(&kernel, &line, &unit, &long, &all, 1.0, &joints);
        assert_eq!(apart.unwrap(), Some(true));
    }

    /// The tube's answer for the 10 mm box's bottom right edge, from (10, 0, 0) to (10, 10, 0), on a
    /// new curve through `points`, raised to `r`.
    fn bottom_right_edge_on(points: &[[f64; 3]], knots: &[f64], r: f64) -> bool {
        let mut kernel = Kernel::default();
        let make = crate::primitive::api_primitives::create_box;
        let b = make(&mut kernel, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let e = edge_about(&kernel, &b, Point3::new(10.0, 5.0, 0.0));
        let curve = Curve::from(spline(points, 1, knots));
        let unit = Extent1d::from_min_max(0.0, 1.0);
        tube_is_clear(&kernel, &b, e, &curve, &unit, r).unwrap()
    }

    /// (#34749 review) A raised edge that comes back into its tube just beside the corner where it
    /// meets another edge is not clear. Raised to 0.01 mm, the box's bottom right edge leaves
    /// (10, 0, 0) square to the front edge, turns 0.015 mm off it and passes 0.005 mm from it 5
    /// micrometres on: that lies within twice the 0.01 mm of the corner, where the front edge was
    /// left out against the whole curve. With the same turn at 0.02 mm and no way back it is clear.
    #[test]
    fn an_edge_that_comes_back_beside_its_joint_is_not_clear() {
        let knots = [0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0];
        let end = [[8.0, 5.0, 0.0], [10.0, 10.0, 0.0]];
        let through = |turn: f64, next: [f64; 3]| {
            let points = [[10.0, 0.0, 0.0], [10.0, turn, 0.0], next, end[0], end[1]];
            bottom_right_edge_on(&points, &knots, 0.01)
        };
        assert!(!through(0.015, [9.995, 0.005, 0.0]));
        assert!(through(0.02, [9.995, 0.03, 0.0]));
    }

    /// (#35649 review) An edge that leaves a raised edge at a shallow angle is proved apart from
    /// its tube beyond their joint, not left out: the box's bottom right edge, from (10, 0, 0), is
    /// given a new curve that first runs beside the bottom front edge at a sine of 0.01 and comes
    /// back over it at (5, y, 0). A tube of 1e-3 mm reaches the front edge there at y = 8e-4 and not
    /// at y = 0.02, and near the corner in both. Left out, both passed.
    #[test]
    fn a_raised_edges_tube_reaches_an_edge_that_leaves_it_slowly() {
        let clear = |y: f64| {
            let points = [
                [10.0, 0.0, 0.0],
                [9.0, 0.01, 0.0],
                [5.0, y, 0.0],
                [8.0, 5.0, 0.0],
                [10.0, 10.0, 0.0],
            ];
            bottom_right_edge_on(&points, &[0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0], 1e-3)
        };
        assert!(!clear(8e-4), "the front edge lies in the tube at (5, 0, 0)");
        assert!(clear(0.02), "it lies outside the tube past the corner");
    }

    /// (#34749 review) Two edges that start apart at the corner they share may cross only within the
    /// zone the corner has once the edge is raised. The box's bottom right edge starts 0.01 mm beside
    /// the bottom front edge and crosses it, 0.21 mm from the corner where the slope is 1 in 21, on
    /// its way to the back. Raised to 0.2 mm, the edge takes the corner's vertex to 0.2 mm with it:
    /// the crossing lies past that, though within the 0.23 mm the two edges and the vertex reach
    /// together, so the raise is not clear. At a slope of 1 in 10 they cross 0.1 mm from the corner,
    /// within its zone, and it is.
    #[test]
    fn an_edge_that_crosses_another_past_the_raised_corner_is_not_clear() {
        let mut kernel = Kernel::default();
        let make = crate::primitive::api_primitives::create_box;
        let mut b = make(&mut kernel, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let e = edge_about(&kernel, &b, Point3::new(10.0, 5.0, 0.0));
        let front = edge_about(&kernel, &b, Point3::new(5.0, 0.0, 0.0));
        b.edge_mut(front).unwrap().tolerance = 0.01;
        for v in edge::vertices(&b, e, None).unwrap().into_iter().flatten() {
            b.vertex_mut(v).unwrap().tolerance = 0.02;
        }
        let unit = Extent1d::from_min_max(0.0, 1.0);
        let clear = |crosses_at: f64| {
            let turn = 0.01 * (5.0 - crosses_at) / crosses_at;
            let points = [
                [10.0, -0.01, 0.0],
                [5.0, turn, 0.0],
                [8.0, 5.0, 0.0],
                [10.0, 10.0, 0.0],
            ];
            let knots = [0.0, 0.0, 0.3, 0.6, 1.0, 1.0];
            let curve = Curve::from(spline(&points, 1, &knots));
            raise_is_clear(&kernel, &b, e, (&curve, &unit), 0.2, |_, _| Ok(false)).unwrap()
        };
        assert!(clear(0.1), "they cross in the raised corner's zone");
        assert!(!clear(0.21), "they cross past it");
    }

    /// (#34749 review) The raise goes to the edge's own end and not to a copy of it. A second box has
    /// a corner 0.09 mm from the one the bottom right edge starts at, within the 0.05 mm tolerances
    /// of the two: a copy of it. The edge, 0.05 mm off its own corner at the start, crosses the second
    /// box's edge from there to the front. Raised to 0.2 mm it is clear where they cross 0.14 mm from
    /// its corner, and not at 0.24 mm, though that is less than 0.2 mm from the copy.
    #[test]
    fn a_copy_of_a_raised_corner_is_given_none_of_the_raise() {
        let mut kernel = Kernel::default();
        let copy = Point3::new(10.07, -0.06, 0.0);
        let mut b = two_boxes(&mut kernel, copy - Vec3::new(4.0, 4.0, 0.0), [4.0; 3]);
        let e = edge_about(&kernel, &b, Point3::new(10.0, 5.0, 0.0));
        let mut wide = 0;
        for v in b.vertex_list().to_vec() {
            let p = b.vertex(v).unwrap().point;
            if p.distance(copy)
                .min(p.distance(Point3::new(10.0, 0.0, 0.0)))
                < 1e-9
            {
                b.vertex_mut(v).unwrap().tolerance = 0.05;
                wide += 1;
            }
        }
        assert_eq!(wide, 2);
        let unit = Extent1d::from_min_max(0.0, 1.0);
        let clear = |crosses_at: f64| {
            let slope = (0.05 - crosses_at) / 0.07;
            let points = [
                [10.0, -0.05, 0.0],
                [12.0, -0.05 + 2.0 * slope, 0.0],
                [16.0, 5.0, 0.0],
                [10.0, 10.0, 0.0],
            ];
            let knots = [0.0, 0.0, 0.3, 0.6, 1.0, 1.0];
            let curve = Curve::from(spline(&points, 1, &knots));
            tube_is_clear(&kernel, &b, e, &curve, &unit, 0.2).unwrap()
        };
        assert!(clear(0.12), "they cross in the raised corner's zone");
        assert!(!clear(0.225), "they cross past it");
    }

    /// What already lies on a raised edge is not newly reached. Under the 10 mm box stands a second
    /// one half as long, its top front edge along the first half of the first one's bottom front
    /// edge, as an offset face's own copy of a part of an edge lies until the faces are merged. Two
    /// more of its edges leave from the raised edge's middle. Raised to 1 mm on the curve it has,
    /// the edge is clear; the half edge moved 0.5 mm down is no copy, and it is not.
    #[test]
    fn a_copy_of_a_part_of_a_raised_edge_is_not_newly_reached() {
        let clear = |top: f64| {
            let mut kernel = Kernel::default();
            let from = Point3::new(0.0, 0.0, top - 10.0);
            let b = two_boxes(&mut kernel, from, [5.0, 10.0, 10.0]);
            let e = edge_about(&kernel, &b, Point3::new(5.0, 0.0, 0.0));
            let of = b.edge(e).unwrap();
            let (curve, ivl) = (of.curve.clone().unwrap(), of.interval);
            tube_is_clear(&kernel, &b, e, &curve, &ivl, 1.0).unwrap()
        };
        assert!(clear(0.0));
        assert!(!clear(-0.5));
    }

    /// (#34749 review) What a raised edge already reached is read on its stored curve, not on
    /// the new one: on a 10 mm box the bottom front edge, stored straight from (0, 0, 0) to
    /// (10, 0, 0), is given a new curve bent up through the corner (0, 0, 10). That corner lies
    /// on the new curve but 10 mm off the stored one, so it is newly reached and the 1 mm tube
    /// is not clear. Taken on the new curve, the corner and the edges at it were left out as
    /// already on the edge, and the tube passed while it runs along the box's left front edge.
    #[test]
    fn a_raised_edges_tube_reads_its_old_reach_on_the_stored_curve() {
        use crate::primitive::api_primitives::create_box;

        let mut kernel = Kernel::default();
        let b = create_box(&mut kernel, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let e = b
            .edge_list()
            .iter()
            .copied()
            .find(|&e| {
                let c = b.edge(e).unwrap();
                let curve = c.curve.as_ref().unwrap();
                let mid = curve
                    .evaluate_point(&kernel, c.interval.evaluate(0.5))
                    .unwrap();
                mid.distance(Point3::new(5.0, 0.0, 0.0)) < 1e-9
            })
            .unwrap();
        let stored = b.edge(e).unwrap().curve.clone().unwrap();
        let ivl = b.edge(e).unwrap().interval;
        let (from, to) = (
            stored.evaluate_point(&kernel, ivl.min()).unwrap(),
            stored.evaluate_point(&kernel, ivl.max()).unwrap(),
        );
        let bent = Curve::from(spline(
            &[
                [from.x, from.y, from.z],
                [0.0, 0.0, 10.0],
                [to.x, to.y, to.z],
            ],
            1,
            &[
                ivl.min(),
                ivl.min(),
                ivl.evaluate(0.5),
                ivl.max(),
                ivl.max(),
            ],
        ));
        assert!(tube_is_clear(&kernel, &b, e, &stored, &ivl, 1.0).unwrap());
        assert!(!tube_is_clear(&kernel, &b, e, &bent, &ivl, 1.0).unwrap());
    }

    /// (#34749 review) An edge whose trimmed end comes to meet the edge itself is not clear. A
    /// quadratic runs from the origin along x to 12, turns up and comes back over its own first
    /// span (x from 0 to 3). Ending 2 mm above that span it is clear at a tolerance of 0.01 mm and
    /// not at one of 2.5 mm; ending 3 mm below it, it crosses the span, and is not clear at any. The
    /// same holds read from its other end. A curve that only goes forward is clear, and a first span
    /// that turns back on itself is not.
    #[test]
    fn a_trimmed_end_that_meets_its_own_edge_is_not_clear() {
        let kernel = Kernel::default();
        let knots = [
            0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 8.0, 8.0,
        ];
        let hook = |end: f64| {
            [
                [0.0, 0.0, 0.0],
                [2.0, 0.0, 0.0],
                [4.0, 0.0, 0.0],
                [6.0, 0.0, 0.0],
                [8.0, 0.0, 0.0],
                [10.0, 0.0, 0.0],
                [12.0, 3.0, 0.0],
                [8.0, 6.0, 0.0],
                [1.0, 3.0, 0.0],
                [1.0, end, 0.0],
            ]
        };
        let clear = |points: &[[f64; 3]], knots: &[f64], gap: f64| {
            let mut back = points.to_vec();
            back.reverse();
            let from = |points: &[[f64; 3]], at_start: bool| {
                let curve = spline(points, 2, knots);
                trimmed_end_clears_its_edge(&kernel, &curve, at_start, gap).unwrap()
            };
            let (there, read_back) = (from(points, true), from(&back, false));
            assert_eq!(there, read_back, "the same edge read from its other end");
            there
        };
        assert!(clear(&hook(2.0), &knots, 0.01));
        assert!(!clear(&hook(2.0), &knots, 2.5));
        assert!(!clear(&hook(-3.0), &knots, 0.01));
        let one_span = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let onward = [[0.0, 0.0, 0.0], [5.0, 4.0, 0.0], [10.0, 0.0, 0.0]];
        assert!(clear(&onward, &one_span, 0.01));
        let turning_back = [[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [1.0, 0.5, 0.0]];
        assert!(!clear(&turning_back, &one_span, 0.01));
    }

    /// (#34749 review) An edge clears a ball only by a proof: the quadratic arc through
    /// (0, 0, 0), (5, 2, 0) and (10, 0, 0) (control point (5, 4, 0)) comes within 1 mm of
    /// (5, 3, 0) at its top and nowhere nearer, so a reach of 0.9 mm is cleared by boxes and one
    /// of 1.1 mm is not, while its ends lie 5.8 mm away; and a reach that only its end meets is
    /// not cleared either.
    #[test]
    fn a_curve_is_cleared_only_by_its_boxes() {
        let kernel = Kernel::default();
        let arc = Curve::from(spline(
            &[[0.0, 0.0, 0.0], [5.0, 4.0, 0.0], [10.0, 0.0, 0.0]],
            2,
            &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        ));
        let ivl = Extent1d::from_min_max(0.0, 1.0);
        let top = Point3::new(5.0, 3.0, 0.0);
        assert_eq!(
            curve_clears(&kernel, &arc, &ivl, top, 0.9).unwrap(),
            Some(true)
        );
        assert_eq!(
            curve_clears(&kernel, &arc, &ivl, top, 1.1).unwrap(),
            Some(false)
        );
        let past_end = Point3::new(10.5, 0.0, 0.0);
        assert_eq!(
            curve_clears(&kernel, &arc, &ivl, past_end, 0.6).unwrap(),
            Some(false)
        );
        assert_eq!(
            curve_clears(&kernel, &arc, &ivl, past_end, 0.4).unwrap(),
            Some(true)
        );
    }

    /// (#34749 review) An overlap of a bridge with another edge is exempt at a joint only where
    /// the whole overlapping piece lies near it, proved on its control points: a quadratic that
    /// runs from the origin out to x = 0.5 and back to x = 0.001 has both ends within 0.01 of
    /// the origin, the old test, yet its middle is 0.5 away. A piece of a line within 0.001 of
    /// the origin is near it throughout.
    #[test]
    fn an_overlap_that_leaves_its_joint_and_returns_is_not_exempt() {
        use super::super::crossing_loops::piece_within;

        let out_and_back = Curve::from(spline(
            &[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.001, 0.0, 0.0]],
            2,
            &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        ));
        assert!(!piece_within(&out_and_back, 0.0, 1.0, Point3::ZERO, 0.01));
        let line = Curve::from(spline(
            &[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]],
            1,
            &[0.0, 0.0, 1.0, 1.0],
        ));
        assert!(piece_within(&line, 0.0, 0.001, Point3::ZERO, 0.01));
    }

    /// (#34749 review) The rounding allowance counts the poles the cut combines, not only the
    /// piece it gives: a line with x poles `±2^40` on `[-1, 1]`, moved into the frame of a joint
    /// at `x = -2^-15`, loses the joint's `2^-15` to rounding, so the piece cut over
    /// `[0, 2^-52]` reads `[0, 2^-12]`, within 0.00025 of the joint, while it truly runs out to
    /// `2^-12 + 2^-15` (0.000275) from it. With the moved poles' size counted, the allowance
    /// (`γ(36) 2^40`, 0.0044) refuses the piece at 0.00025, and a ball of 0.01 still takes it,
    /// so the cut is made. An allowance at the piece's own poles' size alone took it at 0.00025.
    #[test]
    fn an_overlap_cut_from_far_poles_counts_their_rounding() {
        use super::super::crossing_loops::piece_within;

        let far = 1_099_511_627_776.0; // 2^40
        let line = Curve::from(spline(
            &[[-far, 0.0, 0.0], [far, 0.0, 0.0]],
            1,
            &[-1.0, -1.0, 1.0, 1.0],
        ));
        let joint = Point3::new(-1.0 / 32_768.0, 0.0, 0.0);
        assert!(!piece_within(&line, 0.0, f64::EPSILON, joint, 0.000_25));
        assert!(piece_within(&line, 0.0, f64::EPSILON, joint, 0.01));
    }

    /// A separate bridge is checked against the gap's own edge too (#34749 review): on a 10 mm
    /// box, the edge from (0, 0, 10) to (10, 0, 10) is the gap's edge, its joint the vertex at
    /// (0, 0, 10), and a bridge on the top face from (1, -1, 10) to (5, 1, 10) crosses that edge
    /// at (3, 0, 10), 3 mm from the joint, and the face's other edges not at all. With the gap's
    /// own edge checked the crossing is found; passed over, as before, it was not. A bridge that
    /// meets the edge only at the joint, (0, 0, 10) to (5, 5, 10), crosses nothing.
    #[test]
    fn a_bridge_that_crosses_the_gaps_own_edge_away_from_their_joint_is_found() {
        use crate::primitive::api_primitives::create_box;

        let mut kernel = Kernel::default();
        let b = create_box(&mut kernel, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let at = |v: VertexId| b.vertex(v).unwrap().point;
        let (e, v) = bp1::edges(&b, None)
            .unwrap()
            .into_iter()
            .find_map(|e| {
                let s = edge::start_vertex(&b, e).unwrap()?;
                let t = edge::end_vertex(&b, e).unwrap()?;
                let ends = [at(s), at(t)];
                let near =
                    |p: Point3, q: [f64; 3]| p.distance(Point3::new(q[0], q[1], q[2])) < 1e-9;
                let on = |q: [f64; 3]| ends.iter().any(|&p| near(p, q));
                (on([0.0, 0.0, 10.0]) && on([10.0, 0.0, 10.0])).then_some((
                    e,
                    if near(ends[0], [0.0, 0.0, 10.0]) {
                        s
                    } else {
                        t
                    },
                ))
            })
            .unwrap();
        // the top face (z = 10), on which the bridges lie
        let f = edge::faces(&b, e, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                let surface = b.face(f).unwrap().surface.clone().unwrap();
                let at = crate::query::api_queries::surface_closest_point(
                    &kernel,
                    &surface,
                    Point3::new(5.0, 5.0, 10.0),
                );
                at.unwrap()
                    .closest
                    .point
                    .distance(Point3::new(5.0, 5.0, 10.0))
                    < 1e-9
            })
            .unwrap();
        let crosses = |from: [f64; 3], to: [f64; 3], check_own: bool| {
            let segment = spline(&[from, to], 1, &[0.0, 0.0, 1.0, 1.0]);
            OffsetExecutive::bridge_crosses_face(&kernel, &b, f, e, v, &segment, 1e-6, check_own)
                .unwrap()
        };
        assert!(
            crosses([1.0, -1.0, 10.0], [5.0, 1.0, 10.0], true),
            "the crossing of the gap's own edge is found"
        );
        assert!(
            !crosses([1.0, -1.0, 10.0], [5.0, 1.0, 10.0], false),
            "no other edge of the face is crossed"
        );
        assert!(
            !crosses([0.0, 0.0, 10.0], [5.0, 5.0, 10.0], true),
            "a contact at the joint is the bridge's own"
        );
        // the gap's edge's own curve, as a near trim leaves it, meets the edges at its far
        // vertex (10, 0, 10) only there: a joint too, not a crossing (#34749 review)
        assert!(
            !crosses([0.0, 0.0, 10.0], [10.0, 0.0, 10.0], false),
            "the edited edge meets the edges at its far vertex at their joint"
        );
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

    /// (#34749 review) In a thickened sheet an offset is held to through its base's net. Where that
    /// net is only fitted to a definition, a chord on the net's offset may lie off the surface by
    /// the fit's gap, so none is taken there: a chord 0.5 above a flat patch is on the patch's
    /// offset, and is not proved on the offset of the same patch that says it was swept, though the
    /// copy the bound is worked out on has the same net and no definition. (In every other shell,
    /// `exact_offset` off, an offset has no net to be held to and no chord is taken, as before.)
    #[test]
    fn no_bridge_is_taken_through_a_fitted_base() {
        use crate::surface::offset_surface::OffsetSurface;
        use crate::surface::procedural_sweep::ProceduralSweep;
        let k = Kernel::default();
        let tol = 1.0e-5;
        let at = |x: f64, y: f64, z: f64| Point3::new(x, y, z);
        let line = |a, b| BSplineCurve::create_line_segment(3, a, b).unwrap();
        // the profile's `z` is the frame's normal, the world's `x` here (its `x` runs along the path)
        let (sweep, net) = ProceduralSweep::create_path_exact(
            &line(at(0.0, 0.0, 0.0), at(0.0, 0.0, 4.0)),
            &line(at(0.0, 0.0, 0.0), at(0.0, 4.0, 0.0)),
            Vec3::new(1.0, 0.0, 0.0),
        )
        .unwrap();
        let bare = Surface::from(net);
        let mut swept = bare.clone();
        swept.set_sweep_definition(sweep);
        assert!(swept.net_is_fitted() && !bare.net_is_fitted());
        let taken = |base: &Surface| {
            let s = Surface::from(OffsetSurface::new(&k, 0.5, base.clone(), true, 0).unwrap());
            let z = s.evaluate_point(&k, Point2::new(0.5, 0.5)).unwrap().z;
            assert!((z.abs() - 0.5).abs() < 1.0e-12, "{z}");
            let domain = s.natural_uv_domain_with_nurb(&k).unwrap();
            let chord = line(at(1.0, 1.0, z), at(3.0, 2.0, z));
            chord_on_surface(&k, &s, &domain, &chord, tol, true).unwrap()
        };
        assert!(taken(&bare), "through an exact net");
        assert!(!taken(&swept), "through a fitted net");
    }

    /// (#20432, #34749) A blend evaluated by its definition has a fitted net too, but its offset is
    /// never bounded through it: a straight line along a round's offset is proved on it, from the
    /// round itself or an evaluation copy, which is still the round. The same round's net alone,
    /// marked as fitted, is refused, and so is its evaluation copy, which has no definition left;
    /// unmarked, it is taken, so the mark alone refuses it.
    #[test]
    fn a_bridge_on_a_blends_offset_is_bounded_by_its_definition() {
        use crate::surface::offset_surface::OffsetSurface;
        use crate::surface::procedural_sweep::ProceduralSweep;
        let (k, round) = crate::surface::extend::test_support::round_blend(1, true);
        assert!(round.bound() > 0.0);
        let bare = Surface::from(round.net().copy());
        let round = Surface::from(round);
        let copy = round.clone_for_evaluation().unwrap();
        for s in [&round, &copy] {
            assert!(matches!(s.kind(), SurfaceKind::ProceduralBlend(_)) && s.net_is_fitted());
        }
        let at = |x: f64, y: f64, z: f64| Point3::new(x, y, z);
        let line = |a, b| BSplineCurve::create_line_segment(3, a, b).unwrap();
        // (any sweep: only the mark it leaves on the net counts here)
        let (sweep, _) = ProceduralSweep::create_path_exact(
            &line(at(0.0, 0.0, 0.0), at(0.0, 0.0, 4.0)),
            &line(at(0.0, 0.0, 0.0), at(0.0, 4.0, 0.0)),
            Vec3::new(1.0, 0.0, 0.0),
        )
        .unwrap();
        let mut marked = bare.clone();
        marked.set_sweep_definition(sweep);
        let marked_copy = marked.clone_for_evaluation().unwrap();
        for s in [&marked, &marked_copy] {
            assert!(matches!(s.kind(), SurfaceKind::BSpline(_)) && s.net_is_fitted());
        }
        assert!(!bare.net_is_fitted());
        let taken = |base: &Surface| {
            let s = Surface::from(OffsetSurface::new(&k, 0.5, base.clone(), true, 0).unwrap());
            let domain = s.natural_uv_domain_with_nurb(&k).unwrap();
            let on = |u: f64| s.evaluate_point(&k, domain.evaluate(u, 0.4)).unwrap();
            let (a, b) = (on(0.3), on(0.6));
            // a line of the round's cylinder (radius 2 about (x, 2, 2)), moved by 0.5
            let axis = det::hypot(a.y - 2.0, a.z - 2.0);
            assert!(((axis - 2.0).abs() - 0.5).abs() < 1.0e-9, "{a:?}");
            assert!(det::hypot(a.y - b.y, a.z - b.z) < 1.0e-9 && (a.x - b.x).abs() > 1.0);
            chord_on_surface(&k, &s, &domain, &line(a, b), 1.0e-5, true).unwrap()
        };
        assert!(taken(&round), "a round by its definition");
        assert!(taken(&copy), "its evaluation copy");
        assert!(taken(&bare), "its net, taken for exact");
        assert!(!taken(&marked), "a fitted net");
        assert!(!taken(&marked_copy), "a fitted net's evaluation copy");
    }

    /// Review r4674266697: of a plane's sections through both ends, one held by the plane
    /// and one whose piece leaves it, the held one is the bridge in either order; two held
    /// pieces on different paths leave it ambiguous, while the same piece returned twice is one
    /// bridge.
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
        // through both ends too, but bowing aside in the plane: held, and another bridge
        let other_held = Curve::from(spline(
            &[
                [-0.5, 0.0, 0.0],
                [0.0, 0.0, 0.0],
                [0.5, 0.5, 0.0],
                [1.0, 0.0, 0.0],
                [1.5, 0.0, 0.0],
            ],
            1,
            &[0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0],
        ));
        // the held line again, longer: the same section returned twice, one bridge
        let held_again = Curve::from(spline(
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
            held_section(
                &k,
                &[held.clone(), leaving.clone(), held_again],
                ends,
                &off,
                tol
            )
            .unwrap(),
            Held::One(_)
        ));
        assert!(matches!(
            held_section(&k, &[held, leaving, other_held], ends, &off, tol).unwrap(),
            Held::Two
        ));
    }

    /// #39522 review: a plane that holds both ends of a gap, and two sections of the offset face
    /// through them. Which one bridges the gap is not known, so the gap is refused there, whether the
    /// plane is a face's or a cap's: not left to the constructions that follow. The face is
    /// `z = y^2 - h(x)^2`, `h(x) = d + x (1 - x)`, so the plane `z = 0` cuts it in `y = h` and
    /// `y = -h`, each `d` from both ends (the tolerance is five times that) and half a millimetre
    /// apart between them.
    #[test]
    fn a_gap_that_two_held_sections_bridge_is_refused() {
        use crate::geom::attribute::{AttributeStore, ObjectKey};
        use crate::geom::object::ObjectRef;
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::srf_basic::Surface as NurbSurface;
        use crate::primitive::api_primitives::create_box;
        use crate::topology::RegionId;

        let (d, tol) = (0.002, 0.01);
        let m = d + 0.5;
        let heights = [d * d, d * m, (d * d + 2.0 * m * m) / 3.0, d * m, d * d];
        let net: Vec<Vec<CPoint>> = heights
            .iter()
            .zip([0.0, 0.25, 0.5, 0.75, 1.0])
            .map(|(&h, x)| {
                [(-1.0, 1.0), (0.0, -1.0), (1.0, 1.0)]
                    .iter()
                    .map(|&(y, z)| CPoint::new(x, y, z - h, NOW))
                    .collect()
            })
            .collect();
        let knots = |p: usize| [vec![0.0; p + 1], vec![1.0; p + 1]].concat();
        let nurb = NurbSurface::new(net, 4, 2, knots(4), knots(2)).unwrap();
        let ext = Surface::from(BSplineSurface::from_nurb(nurb, false));
        let ends = [Point3::ZERO, Point3::new(1.0, 0.0, 0.0)];

        let mut kernel = Kernel::default();
        let corner = Point3::new(-1.0, -2.0, 0.0);
        let original = create_box(&mut kernel, corner, 3.0, 4.0, 1.0).unwrap();
        let level = |f: FaceId, z: f64| {
            let vertices =
                crate::topology::face::p4::vertices(&original, f, None, false, None).unwrap();
            let at = |&v: &VertexId| original.vertex(v).unwrap().point.z;
            vertices.iter().all(|v| (at(v) - z).abs() < 1e-9)
        };
        let faces = bp1::faces(&original, None).unwrap();
        let [plane, f] = [0.0, 1.0].map(|z| *faces.iter().find(|&&f| level(f, z)).unwrap());
        let v0 =
            crate::topology::face::p4::vertices(&original, plane, None, false, None).unwrap()[0];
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
        for cap in [false, true] {
            let mut exec =
                OffsetExecutive::new(OffsetOperation::LocalOperation, -0.2, original.tolerance());
            if cap {
                exec.relate_vertex_face(v0, plane);
            } else {
                let fu = crate::topology::face::p2::upward_faceuse(&original, plane)
                    .unwrap()
                    .unwrap();
                exec.relate_faceuse(fu, plane);
            }
            let made = exec.section_bridge(
                &mut kernel,
                &original,
                &original,
                f,
                &ext,
                Some(v0),
                ends,
                None,
                tol,
                &mut notifications,
            );
            let refused = made.expect_err("no section is taken, and none is passed over");
            let is_gap = matches!(
                refused.failure().map(|f| &f.reason),
                Some(crate::error::Reason::Offset(
                    OffsetFailure::LoopGapUncertified { .. }
                ))
            );
            assert!(is_gap && refused.cause().is_none(), "cap {cap}: {refused}");
        }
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
