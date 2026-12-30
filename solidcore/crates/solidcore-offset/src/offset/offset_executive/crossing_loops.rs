//! Offset faces whose loops cross one another, rebuilt before the piecewise merge.
//!
//! Upstream: none at the pinned commit; ported from the SMLib fork (tangency-labs/smlib,
//! "SMLib: an offset face whose loops cross is rebuilt from the stretches that bound
//! it", `source/SMLib/src/SmOffsetExecutive.cpp`), tangency-labs/solidcore#854, WR-345.
//!
//! | Rust                                         | Fork                                           |
//! |----------------------------------------------|------------------------------------------------|
//! | [`OffsetExecutive::resolve_crossing_loops`]  | `SmOffsetExecutive::ResolveCrossingLoops`       |
//! | `resolve_crossing_loops_of_face` (private)   | `SmOffsetExecutive::ResolveCrossingLoopsOfFace` |
//! | `LoopStretch` (private)                      | `sm_LoopStretch`                               |
//! | `unresolved` (private)                       | `sm_UnresolvedCrossing`                        |
//! | `walls_touch` (private)                      | `sm_WallsTouch` (a759622)                      |
//! | `loop_directions_at` (private)               | `sm_LoopDirectionsAt` (a759622)                |
//! | `loop_touches_at` (private)                  | `sm_LoopTouchesAt` (a759622)                   |
//! | `LoopContact` (private)                      | `sm_LoopContact` (a759622)                     |
//! | `floor_is_cavity` (private)                  | `sm_FloorIsCavity` (1b016ca)                   |
//! | `outward_of_body` (private)                  | `sm_OutwardOfBody` (1b016ca)                   |
//!
//! Deviations: always on (it was the opt-in `Kernel::fixes.offset_resolve_crossing_loops`
//! until that flag was retired); called by `do_extended_offset`. The reason a crossing is
//! not resolved is the error's `operation` text instead of an `smos_ErrorMessage` report.
//! `SmBrep::MakeFaceFromLoopOnFace` is not ported: a face that comes apart is built with one
//! `MakeFaceWithCurves` per outer loop (each a sheet of its own, as the fork's
//! `SplitDisconnectedShells` leaves them), each with the holes that lie in it
//! (`pieces_with_their_holes`). No recursion; every loop is bounded by the
//! face's edge uses and crossings. The fork's later a759622 ("an offset whose walls would
//! meet is refused as such": every contact is examined before any crossing, and loops that
//! touch without crossing fail with `SM_ERR_OFFSET_WALLS_TOUCH`) is built in, not 6169ea1's
//! routine (contacts checked as they are found, a touch reported as whichever crossing
//! check fails first, `SM_ERR_BAD_INTERSECTIONS`).
//! The fork's 1b016ca (regions the loops wind round the other way under an opening are
//! kept, reversed, where they are the cavity's floor) is part of the routine (WR-345
//! addendum): it adds the original body to the routine's inputs for its point tests.
//!
//! Not in the fork: a loop of one edge use that no crossing cuts is not taken for a stretch
//! too short to build, though its closed curve's two ends meet (the fork refuses an uncut
//! hole circle beside a crossing as three loops at one point). Where the offset's results
//! are not merged (the local operation's included), a face whose loops cross is refused
//! ([`crate::error::offset::LoopCrossing::Unmerged`]): only the merge cuts the walls the
//! crossing loops come from where they pass through each other. In the local operation,
//! whose final gate refuses a body that is not sound, a face whose loops cross is rebuilt
//! where at every crossing the walls of the two loops leave it on opposite sides
//! (solidcraft#18374: a boss whose foot the drafted side now runs inside): they meet only
//! at the crossing, and each is split there before the stitch. A round tangent to the face
//! where the face's moved outer edge meets it is on neither side (solidcraft#38858): kept as
//! a boss is, it would thin to nothing along its rail, so it is refused unless its wall can be
//! cut (`round_at_crossing`). Where they leave it on one
//! side (solidcraft#18301: a hole's wall carried up with a moved top, out through the side
//! that narrows as it goes up), the two walls pass through each other between two
//! crossings, round a lens the loops wind the other way: each wall is cut along the curve
//! where the two faces meet, and its piece over the lens goes (`cut_passing_walls`).
//! Where the walls meet from this face's crossings through to another face's
//! (solidcraft#32075: a bore's wall moved through a side meets it along lines from the top to
//! the bottom), each wall is cut along both meetings, and the other face's lens finds its
//! walls cut already.
//! Where such loops cross at an angle below the tolerance for parallel directions (a hole
//! whose rim touched the outer rim, the two split apart before the offset), they still cross
//! where each passes through the other and they meet again away from there
//! (`crossed_again_apart`), and a stretch the lens leaves within the face's tolerance of the
//! other loop is placed by the side it leaves its crossing to (`side_left_at_crossing`).
//! (solidcraft#32230) So do the loops of a merged offset's face, whose walls the merge cuts
//! where they pass through each other: a shell's hole whose wall runs 2e-5 into the side wall
//! leaves the floor's offset with the two loops crossing at 0.13°, which was refused as walls
//! that touch. There a contact is a crossing where one loop's stretches either side of it lie
//! on the two sides of the other beyond the face's tolerance (`passes_through_at`); only the
//! local operation takes a lens no wider than the tolerance, and polishes its contacts onto
//! the edge curves.
//!
//! Not in the fork (solidcraft#16983): a face of one loop is resolved as well. Where the
//! offsets of the faces either side of a face cross over each other (a wall thicker than
//! half a rib between them), the face's offset turns inside out, wholly (the rib's top) or
//! in part (the end face across the rib, whose loop then crosses itself). The loop is cut
//! where it crosses itself and closed into simple loops (`classify_one_loop`); those whose
//! signed area is negative are regions turned inside out, kept reversed where they are the
//! cavity's floor and dropped otherwise, by the same rule as fork 1b016ca's.
//! Source correspondence follows the face builder's input-curve owners, so a
//! shortened stretch retains its source without a nearest-midpoint selection.
//!
//! Not in the fork (solidcore#3329): such a region is the cavity's floor only under an
//! opening. One that lies within a wall (every stretch round it bounds an offset wall) is
//! dropped, and the walls across it, which end on its edges, are carried on past it by a
//! strip on each wall's surface; the merge cuts them where they meet and the rest goes
//! with the excess faces.
//!
//! Not in the fork (solidcraft#19551): two holes that run along one another the same way (two
//! slots of one width in line, the bridge between them thinner than two walls) overlap, and
//! the face is bounded by their union: the stretch they share bounds it once
//! (`SharedRuns::join`), and the ends of the two holes inside one another go. Holes that run
//! along one another in opposite directions, or along the outer loop, are still refused.

use std::collections::BTreeMap;

use super::p1::{OffsetExecutive, OffsetOperation};
use super::p2::OffsetNotifications;
use crate::curve::curve::p3::local_curve_intersect;
use crate::curve::curve::p8::CurveIntersectOptions;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::{EntityRef, Result, SolidError, SM_ERR_ASSERT_FAILURE, SM_ERR_NULL_POINTER};
use crate::geom::extent1d::Extent1d;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::object::NotifyOperation;
use crate::geom::point_set::PointContainment;
use crate::geom::solution_array::SolutionType;
use crate::geom::tol::{are_same, brep_zone_tol_3d, SmallTopoType};
use crate::geom::tol::{ANG_TOL_DEG, USE_DEFAULT};
use crate::geom::vector2d::Point2;
use crate::intersect::api_intersectors::intersect_faces_read_only;
use crate::intersect::point_class::{live_owned_surface_global_point_solve, PointClassType};
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side;
use crate::query::brep::BrepQuery;
use crate::query::edge::closest_point;
use crate::query::r#loop::contains_uv_point;
use crate::surface::surface::exact_pieces::{common_trim_interval, trim_unsnapped};
use crate::surface::surface::p1::{map_to_2d, zone_tol_3d};
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p1 as bp1;
use crate::topology::brep::p2::ArenaNotifyState;
use crate::topology::brep::p3::{delete_face_with_body_identity, new_brep, DeleteFaceOptions};
use crate::topology::brep::p5::{make_edge_in_face, EdgeInFace};
use crate::topology::brep::p7::{
    make_face_with_curve_owners, make_face_with_curves, make_face_with_curves_with_kernel_context,
    FaceCurvesInput,
};
use crate::topology::brep::p9::{make_vertex_loop, make_vertex_split_edge_with_state};
use crate::topology::edge::{self, NotificationStores, NotifyState};
use crate::topology::edgeuse::{p1 as eu, p3 as eu3};
use crate::topology::face::p2 as face;
use crate::topology::face::p3 as face3;
use crate::topology::face::p3::uv_loop_orientation;
use crate::topology::topology;
use crate::topology::topology_traverser::face_edges;
use crate::topology::{
    loopuse, vertexuse, Brep, EdgeId, EdgeuseId, FaceId, LoopId, LoopuseStart, VertexId,
};

const OP: &str = "offset::offset_executive::crossing_loops::resolve_crossing_loops";

use crate::error::offset::{LoopCrossing, OffsetFailure, WallContact};
use crate::error::Failure;
// `SM_ERR_ASSERT_FAILURE`.

/// A stretch of a loop of an offset face between two of its crossings with other loops
/// or the ends of its edge use, in the loop's direction (`sm_LoopStretch`).
#[derive(Debug, Clone)]
pub(super) struct LoopStretch {
    /// `lLoop`: its loop, 0 the outer loop.
    loop_index: usize,
    /// `pEU`: the edge use (of the face's `SM_OT_SAME` face use) it is a stretch of.
    pub(super) edgeuse: EdgeuseId,
    /// `pUV`: the index of that edge use's UV trim curve.
    uv: usize,
    /// `dLo`, `dHi`: its edge-parameter interval.
    pub(super) lo: f64,
    pub(super) hi: f64,
    /// `lStart`, `lEnd`: the nodes it starts and ends at, a crossing (`>= 0`) or the
    /// vertex ending edge use `k` of the face (`-1 - k`).
    start: i64,
    end: i64,
    /// `bKeep`: it bounds the face.
    keep: bool,
    /// `bFloor` (fork 1b016ca): it bounds a region the loops wind round the other way.
    floor: bool,
    /// `sMid`: its middle point.
    mid: Point3,
    /// (not upstream) its edge use runs with its edge.
    same: bool,
    /// (not upstream) of a face of one loop, the stretch it goes on to in the loop it
    /// closes into (`classify_one_loop`), so that two loops through one crossing stay apart.
    follows: Option<usize>,
}

/// A crossing of the loops of an offset face that is not resolved
/// (`sm_UnresolvedCrossing`): the offset fails with `SM_ERR_BAD_INTERSECTIONS` rather
/// than merge a face whose loops cross; `crossing` names the configuration. The face is
/// named by `resolve_crossing_loops`, which knows the input face it comes from.
fn unresolved(crossing: LoopCrossing) -> SolidError {
    Failure::new(
        OP,
        OffsetFailure::LoopsCross {
            face: None,
            crossing,
        },
    )
    .into_error()
}

/// Loops of an offset face that touch without crossing (`sm_WallsTouch`, fork a759622):
/// the offset walls they come from meet there, so the offset would pinch to nothing
/// along a line (or over a stretch). No face is bounded there, and the offset is refused
/// with `SM_ERR_OFFSET_WALLS_TOUCH`; `contact` names the configuration.
fn walls_touch(contact: WallContact) -> SolidError {
    Failure::new(
        OP,
        OffsetFailure::WallsTouch {
            face: None,
            contact,
        },
    )
    .into_error()
}

/// Where edge uses `a` and `b` of different loops meet (`sm_LoopContact`, fork a759622):
/// their indices and their edge parameters there.
#[derive(Debug, Clone, Copy)]
struct LoopContact {
    a: usize,
    b: usize,
    t_a: f64,
    t_b: f64,
}

/// The first derivative of `curve` at `t` (`Evaluate(t, 1, from_left, aEval)`, `aEval[1]`).
fn curve_tangent(k: &Kernel, curve: &Curve, t: f64, from_left: bool) -> Result<Vec3> {
    let eval = curve.evaluate(k, t, 1, from_left, true)?;
    Ok(*present(eval.get(1), EVAL_1ST)?)
}

/// The directions in which a loop (its edge uses `loop_edgeuses`) leaves the point `p`
/// of its edge use `on` (at edge parameter `t`) (`sm_LoopDirectionsAt`, fork a759622):
/// both ways along `on`'s curve where `p` lies inside the edge; where `p` is a vertex of
/// the loop (within `tol_3d`), along each of the loop's edges from it.
fn loop_directions_at(
    k: &Kernel,
    b: &Brep,
    loop_edgeuses: &[EdgeuseId],
    on: EdgeuseId,
    t: f64,
    p: Point3,
    tol_3d: f64,
) -> Result<Vec<Vec3>> {
    let mut dirs = Vec::new();
    let on_edge = edge_of(b, on)?;
    if p.distance(vertex_point(b, edge::start_vertex(b, on_edge)?)?) > tol_3d
        && p.distance(vertex_point(b, edge::end_vertex(b, on_edge)?)?) > tol_3d
    {
        let d = curve_tangent(k, edge_curve(b, on_edge)?, t, true)?;
        dirs.push(d);
        dirs.push(-d);
        return Ok(dirs);
    }
    for &edgeuse in loop_edgeuses {
        let e = edge_of(b, edgeuse)?;
        let ivl = b.edge(e)?.interval;
        if p.distance(vertex_point(b, edge::start_vertex(b, e)?)?) <= tol_3d {
            dirs.push(curve_tangent(k, edge_curve(b, e)?, ivl.min(), true)?);
        }
        if p.distance(vertex_point(b, edge::end_vertex(b, e)?)?) <= tol_3d {
            dirs.push(-curve_tangent(k, edge_curve(b, e)?, ivl.max(), false)?);
        }
    }
    Ok(dirs)
}

/// Whether loop B touches loop A where they meet (`sm_LoopTouchesAt`, fork a759622;
/// `normal` the face's normal there, `dirs_a` and `dirs_b` the directions each leaves
/// that point in): it does when it leaves along one of A's directions (they are tangent
/// there, to SMLib's angle tolerance for parallel vectors), or when both its directions
/// lie on the same side of A, so that it comes up to A and goes back without passing
/// through it. A loop passing the point more than once is not told apart (`false`).
fn loop_touches_at(dirs_a: &[Vec3], dirs_b: &[Vec3], normal: Vec3) -> Result<bool> {
    let ([a0, a1], [b0, b1]) = (dirs_a, dirs_b) else {
        return Ok(false);
    };
    for &db in &[*b0, *b1] {
        for &da in &[*a0, *a1] {
            let (parallel, anti) = db.parallel_sense(da, ANG_TOL_DEG);
            if parallel && !anti.unwrap_or(false) {
                return Ok(true);
            }
        }
    }
    loop_turns_back_at(dirs_a, dirs_b, normal)
}

/// Whether loop B, leaving a point of loop A in directions `dirs_b`, leaves it on one side
/// of A (`dirs_a` about `normal`): it comes up to A and goes back without passing through
/// it ([`loop_touches_at`]'s test after its tangency one). Two directions each are needed
/// (`false` otherwise).
fn loop_turns_back_at(dirs_a: &[Vec3], dirs_b: &[Vec3], normal: Vec3) -> Result<bool> {
    let ([a0, a1], [b0, b1]) = (dirs_a, dirs_b) else {
        return Ok(false);
    };
    // The side of A from dirs_a[0] counterclockwise about the normal to dirs_a[1], and
    // where each of B's lies.
    let mut side = normal.ccw_angle_between(*a0, *a1)?;
    if side <= 0.0 {
        side += 2.0 * core::f64::consts::PI;
    }
    let mut on_side = [false; 2];
    for (slot, &db) in on_side.iter_mut().zip(&[*b0, *b1]) {
        let mut ang = normal.ccw_angle_between(*a0, db)?;
        if ang < 0.0 {
            ang += 2.0 * core::f64::consts::PI;
        }
        *slot = ang < side;
    }
    Ok(on_side[0] == on_side[1])
}

/// What [`cut_at_crossings_refusing_touch`] reads of `ResolveCrossingLoopsOfFace`'s
/// locals: the face's edge uses per loop, every edge use in loop order with its loop and
/// UV trim curve, where each loop's edge uses start, and the 3D and UV tolerances.
#[allow(clippy::struct_excessive_bools)] // Independent inputs, not exclusive states.
struct CrossingInputs<'a> {
    /// (not upstream, solidcraft#16983) a face of one loop: the contacts sought are that
    /// loop's with itself, of edge uses away from the vertices they share.
    one_loop: bool,
    loop_edgeuses: &'a [Vec<EdgeuseId>],
    loop_of: &'a [usize],
    edgeuses: &'a [EdgeuseId],
    uvs: &'a [Curve],
    first_of_loop: &'a [usize],
    tol_3d: f64,
    uv_tol: f64,
    /// (not upstream, solidcraft#18301) a face of more than one loop whose crossing loops' walls
    /// are cut where they pass through each other (by the merge, or by the local operation's
    /// `cut_passing_walls`; solidcraft#32230 the merged offset as well): loops tangent at a
    /// contact to the angle tolerance, but passing through each other there, cross
    /// ([`crossed_again_apart`]).
    shallow_crossings: bool,
    /// (not upstream, solidcraft#32075) a local operation's face: each contact is polished onto
    /// the two edges ([`polished_contact`]), as its walls cut where they pass through each other
    /// meet the face in one point.
    polish_contacts: bool,
    /// (not upstream, solidcraft#32230) a merged offset's face: a shallow contact is a
    /// crossing where one loop passes through the other there, as the sides of its stretches
    /// either side of the contact tell ([`passes_through_at`]); the local operation's
    /// ([`crossed_again_apart`]) takes a lens no wider than the tolerance as well.
    crossing_by_sides: bool,
    /// (solidcraft#32230) the face's loops, in the order of `loop_edgeuses`, and the 3D
    /// tolerance their containment tests take ([`passes_through_at`]).
    loops: &'a [LoopId],
    zone_tol: f64,
    /// (not upstream, #25013) a face of one loop no edge's trim marked inverted: only clear
    /// crossings of its loop with itself are taken; where it touches itself, runs along
    /// itself or crosses at a vertex of the loop, the face is left as it is (no crossing),
    /// not refused.
    only_clear_crossings: bool,
    /// When polishing shallow crossings, the offset executive and original body used to look
    /// up the wall surfaces across each edge use so a polish never moves a crossing farther
    /// off the walls (#33018).
    wall_context: Option<(&'a OffsetExecutive, &'a Brep)>,
    /// (not upstream, solidcraft#19551) two holes that run along one another the same way are
    /// joined ([`SharedRun`]); otherwise loops that run along one another are refused.
    join_holes: bool,
    /// (not upstream, solidcraft#40879) a face beside an open one: where its loops run along one
    /// another in opposite directions, nothing of the face is between them, and both stretches
    /// are left out ([`SharedRun::closes`]) if the kernel says so
    /// ([`crate::kernel::ClosedLedges`]) and the walls across them go on one from the other
    /// ([`walls_go_on`]).
    closing_ledge: bool,
    /// (not upstream, solidcraft#39735) of each edge use, whether it is the rail of a parted
    /// edge's round. Where the face has come to nothing between such a rail and another edge
    /// that falls on it, the two run along one another in opposite directions, and neither
    /// bounds the face there ([`SharedRun::closes`]).
    rails: &'a [bool],
}

/// (not upstream, solidcraft#19551) A stretch along which two holes of an offset face run
/// together the same way, so that the holes lie on one side of it and overlap there: two
/// slots of one width in line, each grown by the wall, once the bridge between them is
/// thinner than two walls. The holes' union has the stretch in its boundary once.
///
/// (not upstream, solidcraft#40879) Or one along which two loops, or two edges of one, run in
/// opposite directions: a part of the face closed there, to no width ([`Self::closes`]).
struct SharedRun {
    /// The edge use whose stretch bounds the union, then the one whose stretch goes.
    edgeuses: [usize; 2],
    /// The stretch in each one's edge parameter.
    spans: [Extent1d; 2],
    /// Nothing of the face is left between the two, and neither bounds it.
    closes: bool,
    /// (solidcraft#39735) One of the two is the rail of a parted edge's round.
    rail: bool,
}

impl SharedRun {
    /// (solidcraft#40879) Whether it closes a part of a face beside an open one: a part beside a
    /// parted edge's round is not one, whose walls end on the round.
    fn closes_ledge(&self) -> bool {
        self.closes && !self.rail
    }
}

/// Where the loops of an offset face are cut ([`cut_at_crossings_refusing_touch`]).
#[derive(Default)]
struct LoopCuts {
    /// How many nodes the loops are cut at or joined in: the ends of `shared` first, then the
    /// crossings.
    nodes: i64,
    /// How many of `nodes` are ends of `shared`.
    run_ends: i64,
    /// (not upstream, solidcraft#19551) the stretches two holes share.
    shared: Vec<SharedRun>,
    /// The vertices of the loops at an end of a shared stretch (as [`vertex_node`] numbers
    /// them), each with its node.
    at_vertex: BTreeMap<i64, i64>,
}

impl LoopCuts {
    /// The node of loop vertex `v` ([`vertex_node`]): the end of a shared stretch there, or
    /// itself.
    fn node(&self, v: i64) -> i64 {
        self.at_vertex.get(&v).copied().unwrap_or(v)
    }

    /// The place of `node` among the crossings ([`crossings_of`]), which are numbered after
    /// the ends of `shared`. `None` for such an end and for a loop's own vertex: no loop
    /// crosses another there.
    fn crossing(&self, node: i64) -> Option<usize> {
        usize::try_from(node.checked_sub(self.run_ends)?).ok()
    }

    /// Whether nothing of the face is left beside the stretch of edge use `edgeuse` about
    /// parameter `t` ([`SharedRun::closes`]).
    fn closed_at(&self, edgeuse: usize, t: f64) -> bool {
        self.shared.iter().filter(|run| run.closes).any(|run| {
            run.edgeuses
                .iter()
                .zip(&run.spans)
                .any(|(&own, span)| own == edgeuse && span.min() < t && t < span.max())
        })
    }

    /// (solidcraft#40879) Whether a stretch from `from` to `to`, `distance` apart, is the end of a
    /// part that closed: what is left of the edge between the two that run along one another.
    fn end_of_closed(&self, from: i64, to: i64, distance: f64, tol_3d: f64) -> bool {
        self.shared.iter().any(SharedRun::closes_ledge)
            && from == to
            && (0..self.run_ends).contains(&from)
            && distance <= tol_3d
    }

    /// Whether the stretch of edge use `edgeuse` about parameter `t` is shared with loop
    /// `other`, and then whether it is the one that bounds the holes' union.
    fn shared_with(
        &self,
        loop_of: &[usize],
        edgeuse: usize,
        t: f64,
        other: usize,
    ) -> Result<Option<bool>> {
        for run in self.shared.iter().filter(|run| !run.closes) {
            let ([kept, gone], [span_kept, span_gone]) = (run.edgeuses, &run.spans);
            for (own, span, with, bounds) in [
                (kept, span_kept, gone, true),
                (gone, span_gone, kept, false),
            ] {
                if own == edgeuse
                    && *at(loop_of, with)? == other
                    && span.min() < t
                    && t < span.max()
                {
                    return Ok(Some(bounds));
                }
            }
        }
        Ok(None)
    }
}

/// (not upstream, solidcraft#19551) The stretches two holes share, found one after another
/// ([`SharedRuns::join`]), and the points they end at.
struct SharedRuns<'a> {
    b: &'a Brep,
    inp: &'a CrossingInputs<'a>,
    cuts: LoopCuts,
    /// Each node's point and the two loops that share a stretch ending there.
    ends: Vec<(Point3, [usize; 2])>,
}

impl SharedRuns<'_> {
    /// Joins the holes of edge uses `uses`, which run along one another from the parameters
    /// `from` to `to` (each's own), and cuts either where the stretch ends inside its edge
    /// (`edge_cuts`). A stretch the holes run along in opposite directions has them on its two
    /// sides: the walls meet over it and nothing is left between them, as at a touch.
    /// (solidcraft#40879) Of a face beside an open one it is left out where the kernel says so, once
    /// the caller has asked on which sides of the face its walls stand.
    ///
    /// # Errors
    ///
    /// [`WallContact::RunAlong`] for such a stretch, for one that bounds the outer loop, and
    /// for one that ends at no vertex of either loop (two curves that part inside both edges);
    /// [`LoopCrossing::ThreeAtOnePoint`] where two stretches of different loops end at one point.
    fn join(
        &mut self,
        kernel: &Kernel,
        uses: [usize; 2],
        from: [f64; 2],
        to: [f64; 2],
        edge_cuts: &mut [Vec<(f64, i64)>],
    ) -> Result<()> {
        let refused = || walls_touch(WallContact::RunAlong);
        let loops = [
            *at(self.inp.loop_of, uses[0])?,
            *at(self.inp.loop_of, uses[1])?,
        ];
        let mut rail = false;
        for &gg in &uses {
            rail |= *at(self.inp.rails, gg)?;
        }
        // whether each loop runs from `from` to `to`
        let mut along = [false; 2];
        for (slot, ((&gg, t0), t1)) in along.iter_mut().zip(uses.iter().zip(from).zip(to)) {
            let same = eu::orientation(self.b, *at(self.inp.edgeuses, gg)?)? == OrientType::Same;
            match t0.partial_cmp(&t1) {
                Some(core::cmp::Ordering::Less) => *slot = same,
                Some(core::cmp::Ordering::Greater) => *slot = !same,
                _ => return Err(refused()),
            }
        }
        let closes = along[0] != along[1];
        if rail {
            if !closes || !self.inp.join_holes {
                return Err(refused());
            }
        } else if closes && self.inp.closing_ledge {
            if !kernel.closed_ledges.left_out() {
                kernel.closed_ledges.note();
                return Err(refused());
            }
        } else if closes || self.inp.one_loop || !self.inp.join_holes || loops.contains(&0) {
            return Err(refused());
        }
        for ts in [from, to] {
            let mut vertices = [None; 2];
            let mut point = None;
            for ((slot, &gg), t) in vertices.iter_mut().zip(&uses).zip(ts) {
                let e = edge_of(self.b, *at(self.inp.edgeuses, gg)?)?;
                let p = edge_curve(self.b, e)?.evaluate_point(kernel, t)?;
                *slot = self.vertex_at(gg, e, p)?;
                point = point.or(Some(p));
            }
            let (Some(p), true) = (point, vertices.iter().any(Option::is_some)) else {
                return Err(refused());
            };
            let node = self.end_at(p, loops)?;
            for ((vertex, &gg), t) in vertices.into_iter().zip(&uses).zip(ts) {
                if let Some(v) = vertex {
                    self.cuts.at_vertex.insert(v, node);
                    continue;
                }
                let own = at_mut(edge_cuts, gg)?;
                if !own.iter().any(|&(_, n)| n == node) {
                    own.push((t, node));
                }
            }
        }
        self.cuts.shared.push(SharedRun {
            edgeuses: uses,
            spans: [
                Extent1d::from_min_max(from[0], to[0]),
                Extent1d::from_min_max(from[1], to[1]),
            ],
            closes,
            rail,
        });
        Ok(())
    }

    /// The vertex of its loop that `p`, a point of edge use `gg` (of edge `e`), lies at within
    /// the tolerance ([`vertex_node`]).
    fn vertex_at(&self, gg: usize, e: EdgeId, p: Point3) -> Result<Option<i64>> {
        let same = eu::orientation(self.b, *at(self.inp.edgeuses, gg)?)? == OrientType::Same;
        let first = *at(self.inp.first_of_loop, *at(self.inp.loop_of, gg)?)?;
        let before = if gg == first {
            *at(self.inp.first_of_loop, *at(self.inp.loop_of, gg)? + 1)? - 1
        } else {
            gg - 1
        };
        for (v, ends_use) in [
            (edge::start_vertex(self.b, e)?, !same),
            (edge::end_vertex(self.b, e)?, same),
        ] {
            if p.distance(vertex_point(self.b, v)?) <= self.inp.tol_3d {
                return Ok(Some(vertex_node(if ends_use { gg } else { before })?));
            }
        }
        Ok(None)
    }

    /// The node of `loops` at `p`, a new one where none is there yet.
    fn end_at(&mut self, p: Point3, loops: [usize; 2]) -> Result<i64> {
        for (i, (q, joined)) in self.ends.iter().enumerate() {
            if p.distance(*q) <= self.inp.tol_3d {
                return if *joined == loops {
                    index_i64(i)
                } else {
                    Err(unresolved(LoopCrossing::ThreeAtOnePoint))
                };
            }
        }
        self.ends.push((p, loops));
        index_i64(self.ends.len() - 1)
    }

    /// Whether contact `c` is an end of a stretch its two loops share: there one loop turns
    /// off the other, which crosses or touches nothing more.
    fn ends_at(&self, kernel: &Kernel, c: &LoopContact) -> Result<bool> {
        if self.ends.is_empty() {
            return Ok(false);
        }
        let loops = [*at(self.inp.loop_of, c.a)?, *at(self.inp.loop_of, c.b)?];
        let e = edge_of(self.b, *at(self.inp.edgeuses, c.a)?)?;
        let p = edge_curve(self.b, e)?.evaluate_point(kernel, c.t_a)?;
        Ok(self
            .ends
            .iter()
            .any(|(q, joined)| *joined == loops && p.distance(*q) <= self.inp.tol_3d))
    }
}

/// (not upstream, solidcraft#18301) Whether contact `c` (at `p`) of two loops that pass
/// through each other at an angle below the tolerance for parallel directions is a
/// crossing resolved within tolerance: the same two loops meet again farther than the 3D
/// tolerance from it, so between the two contacts each loop's stretch has its own length
/// and lies on one side of the other, as the stretches' classification decides (a stretch
/// it cannot place is refused there, [`LoopCrossing::StretchUnclassified`]). A hole's rim
/// that the moved outer rim of a cone's top passes at a shallow angle, the lens between
/// them no wider than the body's tolerance, is such a pair; a single tangent contact, or
/// two within the tolerance of each other, is still a touch.
fn crossed_again_apart(
    kernel: &Kernel,
    b: &Brep,
    inp: &CrossingInputs<'_>,
    contacts: &[LoopContact],
    c: &LoopContact,
    p: Point3,
) -> Result<bool> {
    let loops = (*at(inp.loop_of, c.a)?, *at(inp.loop_of, c.b)?);
    for other in contacts {
        if (*at(inp.loop_of, other.a)?, *at(inp.loop_of, other.b)?) != loops {
            continue;
        }
        let e = edge_of(b, *at(inp.edgeuses, other.a)?)?;
        let q = edge_curve(b, e)?.evaluate_point(kernel, other.t_a)?;
        if q.distance(p) > inp.tol_3d {
            return Ok(true);
        }
    }
    Ok(false)
}

/// (not upstream, solidcraft#32230) Whether at contact `c` the loop of edge use `c.b` passes
/// through the loop of `c.a` (a merged offset's test for loops tangent there to the angle
/// tolerance, [`CrossingInputs::crossing_by_sides`]): `c.b`'s stretches on either side of the
/// contact, each up to its next meeting with that loop or its edge use's end, lie one inside
/// the loop and one outside it. Neither stretch meets the loop between its ends, so its
/// middle tells its side. A middle within the face's tolerance of the loop decides nothing,
/// and the contact stays a touch. A hole's wall run 2e-5 into the side wall crosses the side
/// walls' loop at 0.13°: the tube's stretch between the two crossings lies outside it and
/// the rest inside. A hole's wall whose offset is tangent to the front wall's lies inside on
/// both sides, however the two loops cross elsewhere (tangency-labs/solidcore#1442).
///
/// # Errors
///
/// Those of the curve evaluations and of the loop's containment test.
fn passes_through_at(
    kernel: &Kernel,
    b: &mut Brep,
    inp: &CrossingInputs<'_>,
    contacts: &[LoopContact],
    c: &LoopContact,
) -> Result<bool> {
    let loop_a = *at(inp.loop_of, c.a)?;
    let uv_b = at(inp.uvs, c.b)?;
    let span = uv_b.natural_interval();
    let (mut lo, mut hi) = (span.min(), span.max());
    // the parameters at which `c.b`'s edge use meets loop A elsewhere
    for other in contacts {
        let t = if other.b == c.b && *at(inp.loop_of, other.a)? == loop_a {
            other.t_b
        } else if other.a == c.b && *at(inp.loop_of, other.b)? == loop_a {
            other.t_a
        } else {
            continue;
        };
        if t < c.t_b && t > lo {
            lo = t;
        }
        if t > c.t_b && t < hi {
            hi = t;
        }
    }
    let l = *at(inp.loops, loop_a)?;
    let mut sides = [PointContainment::Unknown; 2];
    for (side, t) in sides
        .iter_mut()
        .zip([0.5 * (lo + c.t_b), 0.5 * (c.t_b + hi)])
    {
        let uv = uv_b.evaluate_point(kernel, t)?;
        *side = contains_uv_point(kernel, b, l, None, Point2::new(uv.x, uv.y), inp.zone_tol)?
            .containment;
    }
    Ok(matches!(
        sides,
        [PointContainment::Inside, PointContainment::Outside]
            | [PointContainment::Outside, PointContainment::Inside]
    ))
}

/// What [`side_left_at_crossing`] reads of `ResolveCrossingLoopsOfFace`'s locals: every
/// edge use in loop order with its loop, UV trim curve and cuts (parameter, crossing).
struct StretchInputs<'a> {
    edgeuses: &'a [EdgeuseId],
    loop_of: &'a [usize],
    uvs: &'a [Curve],
    cuts: &'a [Vec<(f64, i64)>],
}

/// (not upstream, solidcraft#18301) Whether stretch `s` of a loop of offset face `f` lies
/// inside loop `other` (the region it encloses: on its left, where the face is, for the
/// outer loop, on its right for a hole), read from the way it leaves a crossing with
/// `other` at one of its ends (its start, else its end, going back along it): on the left
/// of `other`'s direction there where the face's normal turns `other`'s tangent towards the
/// stretch's. A stretch meets the other loop only at its crossings, so it lies on the side
/// it leaves one to; this places a stretch that lies within the face's tolerance of the
/// other loop all along, which containment cannot: the lens between two loops crossing at
/// a shallow angle, no wider than the tolerance. `None` where neither end is a crossing
/// with `other`, or the turn is not decided above the rounding of its product.
///
/// # Errors
///
/// Those of the curve and surface evaluations.
fn side_left_at_crossing(
    kernel: &Kernel,
    b: &Brep,
    f: FaceId,
    s: &LoopStretch,
    other: usize,
    inp: &StretchInputs<'_>,
) -> Result<Option<bool>> {
    // the crossing it starts at, else the one it ends at, and whether it is its start
    let (node, at_start) = if s.start >= 0 {
        (s.start, true)
    } else if s.end >= 0 {
        (s.end, false)
    } else {
        return Ok(None);
    };
    // the edge use of `other` cut at the crossing, and its parameter there
    let mut across = None;
    for (gg, edge_cuts) in inp.cuts.iter().enumerate() {
        if *at(inp.loop_of, gg)? != other {
            continue;
        }
        if let Some(&(t, _)) = edge_cuts.iter().find(|&&(_, c)| c == node) {
            across = Some((gg, t));
            break;
        }
    }
    let Some((gg, t)) = across else {
        return Ok(None);
    };
    // the direction from the crossing into the stretch (along its loop from its start, back
    // along it from its end), and the other loop's direction there along its loop
    let own = edge_curve(b, edge_of(b, s.edgeuse)?)?;
    // the stretch's edge parameter at the crossing: its loop runs from `lo` to `hi` where
    // its edge use runs with the edge
    let from_lo = s.same == at_start;
    let leaving = if from_lo {
        curve_tangent(kernel, own, s.lo, false)?
    } else {
        -curve_tangent(kernel, own, s.hi, true)?
    };
    let other_use = *at(inp.edgeuses, gg)?;
    let tangent = curve_tangent(kernel, edge_curve(b, edge_of(b, other_use)?)?, t, true)?;
    let along = if eu::orientation(b, other_use)? == OrientType::Same {
        tangent
    } else {
        -tangent
    };
    let uv3 = at(inp.uvs, gg)?.evaluate_point(kernel, t)?;
    let surface = present(b.face(f)?.surface.as_ref(), FACE_NO_SURFACE)?;
    let normal =
        surface.evaluate_normal(kernel, Point2::new(uv3.x, uv3.y), Side::Left, Side::Left)?;
    let turn = normal.dot(along.cross(leaving));
    // the triple product's rounding is within a few units in the last place of the
    // product of the lengths
    let scale = normal.length() * along.length() * leaving.length();
    if !(turn.is_finite() && scale.is_finite() && turn.abs() > 64.0 * f64::EPSILON * scale) {
        return Ok(None);
    }
    let left = turn > 0.0;
    Ok(Some(if other == 0 { left } else { !left }))
}

/// (not upstream, solidcraft#32232) `contacts` with those of two edge uses whose walls meet
/// only beyond offset face `f` made one, and which of the result are such touches.
///
/// A side drafted until its top edge touches a hole's rim meets the hole's wall in a curve
/// that touches the top from beyond. In the top's plane the edge and the rim then lie within
/// rounding of tangent: the intersection finds them touching at one point, or crossing at
/// two points far apart for the hair between them (`2 sqrt(2 r d)` for a rim of radius `r`
/// and a hair `d`: 7e-4 at radius 5000 for one rounding of its coordinates). Which of the
/// two it finds is not the body's doing, and the walls are the same in both: under the face
/// they stay apart. So where the walls are not proved to meet under the face
/// ([`OffsetExecutive::walls_meet_beyond`], asked through `inp.wall_context`), the contacts
/// of their two edge uses are one touch, at the middle of them along each edge, as the
/// boolean takes a line a hair inside a circle for one touching point at the chord's middle.
/// The two edges must pass within the face's tolerance of each other there (`inp.zone_tol`,
/// within which the face rebuilt from the loops' stretches joins their ends), inside both:
/// a touch at a vertex of a loop is left as found, and refused as before. Where the
/// intersection finds no contact, there is none to join, and the loops stay two.
///
/// The question is asked of every contact, most of which are crossings the routine cuts as
/// before. So it never fails one: an error of its evaluations (a cancellation or spent work
/// budget apart, which pass through) reads as walls that are not such, and the contacts
/// stay as found.
///
/// # Errors
///
/// Those of the contacts' own evaluations; a cancellation or spent work budget
/// ([`SolidError::is_cancelled`]).
fn touches_of_parting_walls(
    kernel: &Kernel,
    b: &mut Brep,
    f: FaceId,
    inp: &CrossingInputs<'_>,
    contacts: &[LoopContact],
) -> Result<(Vec<LoopContact>, Vec<bool>)> {
    let Some((executive, original)) = inp.wall_context else {
        return Ok((contacts.to_vec(), vec![false; contacts.len()]));
    };
    let mut merged: Vec<LoopContact> = Vec::new();
    let mut touching: Vec<bool> = Vec::new();
    for (first, c) in contacts.iter().enumerate() {
        kernel.check_cancelled(OP)?;
        let same = |other: &&LoopContact| other.a == c.a && other.b == c.b;
        if contacts.iter().take(first).any(|other| same(&other)) {
            continue;
        }
        let (mut t_a, mut t_b, mut count) = (0.0, 0.0, 0.0);
        for other in contacts.iter().filter(same) {
            t_a += other.t_a;
            t_b += other.t_b;
            count += 1.0;
        }
        let middle = LoopContact {
            a: c.a,
            b: c.b,
            t_a: t_a / count,
            t_b: t_b / count,
        };
        let edgeuses = [*at(inp.edgeuses, c.a)?, *at(inp.edgeuses, c.b)?];
        let edges = [edge_of(b, edgeuses[0])?, edge_of(b, edgeuses[1])?];
        let p_a = edge_curve(b, edges[0])?.evaluate_point(kernel, middle.t_a)?;
        let p_b = edge_curve(b, edges[1])?.evaluate_point(kernel, middle.t_b)?;
        let mut inside = p_a.distance(p_b) <= inp.zone_tol;
        for (p, e) in [(p_a, edges[0]), (p_b, edges[1])] {
            for v in [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?] {
                inside = inside && p.distance(vertex_point(b, v)?) > inp.tol_3d;
            }
        }
        let uv = at(inp.uvs, c.a)?.evaluate_point(kernel, middle.t_a)?;
        let touch = Crossing {
            point: p_a,
            uv: Point2::new(uv.x, uv.y),
            edgeuses,
        };
        let parting = inside
            && match executive.walls_meet_beyond(kernel, original, b, f, &touch, inp.tol_3d) {
                Ok(parting) => parting,
                Err(e) if e.is_cancelled() => return Err(e),
                Err(_) => false,
            };
        if parting {
            merged.push(middle);
            touching.push(true);
        } else {
            for other in contacts.iter().filter(same) {
                merged.push(*other);
                touching.push(false);
            }
        }
    }
    Ok((merged, touching))
}

/// The crossings of the loops of offset face `f` as fork a759622 finds them, cutting each
/// edge use's `cuts` there and returning their nodes: every contact of edge uses of
/// different loops is found first (in UV space, as `SmFace` test #38 finds them), loops
/// that touch at any of them are refused (`SM_ERR_OFFSET_WALLS_TOUCH`), then a crossing
/// at a loop vertex is refused (`SM_ERR_BAD_INTERSECTIONS`) and the rest cut the loops.
/// (not upstream, solidcraft#19551) Two holes that run along one another the same way are
/// joined there instead ([`SharedRuns::join`]).
///
/// (not upstream, solidcraft#32232) With `touches` given (a local operation's face of more
/// than one loop), the contacts of two edge uses whose walls are not proved to meet under
/// the face are one touch that is not refused ([`touches_of_parting_walls`]): it cuts both
/// edge uses as a crossing does, and its node is added to `touches`, for the caller to
/// join the two loops there.
fn cut_at_crossings_refusing_touch(
    kernel: &Kernel,
    b: &mut Brep,
    f: FaceId,
    inp: &CrossingInputs<'_>,
    cuts: &mut [Vec<(f64, i64)>],
    mut touches: Option<&mut Vec<i64>>,
) -> Result<LoopCuts> {
    let (edgeuses, uvs, loop_of, tol_3d) = (inp.edgeuses, inp.uvs, inp.loop_of, inp.tol_3d);
    // Where edge uses of different loops meet, in UV space; of a face of one loop, where
    // its edge uses meet away from the vertices they share.
    let mut contacts: Vec<LoopContact> = Vec::new();
    let mut runs = SharedRuns {
        b,
        inp,
        cuts: LoopCuts::default(),
        ends: Vec::new(),
    };
    // (of one loop taken alone, solidcraft#37404, its own edge uses, the first)
    let past = if inp.one_loop {
        *at(inp.first_of_loop, 1)?
    } else {
        edgeuses.len()
    };
    let leaves_out = inp.closing_ledge && kernel.closed_ledges.left_out();
    // (a closed end left in can be refused here before the part it ends is reached)
    if inp.closing_ledge && !leaves_out {
        for &eu in edgeuses {
            if is_closed_end(b, edge_of(b, eu)?, tol_3d)? {
                kernel.closed_ledges.note();
            }
        }
    }
    for aa in 0..past {
        let first_b = if inp.one_loop {
            aa + 1
        } else {
            *at(inp.first_of_loop, *at(loop_of, aa)? + 1)?
        };
        for bb in first_b..past {
            // (solidcraft#40879) the end of a part that closed bounds nothing
            if leaves_out
                && (is_closed_end(b, edge_of(b, *at(edgeuses, aa)?)?, tol_3d)?
                    || is_closed_end(b, edge_of(b, *at(edgeuses, bb)?)?, tol_3d)?)
            {
                continue;
            }
            let (uv_a, uv_b) = (at(uvs, aa)?, at(uvs, bb)?);
            let solutions = uv_a.global_curve_intersect(
                kernel,
                &uv_a.natural_interval(),
                uv_b,
                &uv_b.natural_interval(),
                inp.uv_tol,
                &CurveIntersectOptions::<NoObject>::default(),
            )?;
            let shared = if inp.one_loop {
                let ends: &[EdgeuseId] = if leaves_out { edgeuses } else { &[] };
                shared_vertex_points(b, *at(edgeuses, aa)?, *at(edgeuses, bb)?, ends, tol_3d)?
            } else {
                Vec::new()
            };
            for solution in solutions.as_slice() {
                // a single touch at a shared vertex is the loop's own corner, found as a
                // point or as a run no longer than the tolerance about it; a run along from
                // it still goes on to the refusal below
                if !shared.is_empty() {
                    let curve = edge_curve(b, edge_of(b, *at(edgeuses, aa)?)?)?;
                    let mut reach = vec![curve.evaluate_point(kernel, solution.start.param(0)?)?];
                    if solution.solution_type != SolutionType::SingleValue {
                        // (its middle too: two closed edges that run along one another
                        // all the way start and end at their vertex)
                        let (t0, t1) = (solution.start.param(0)?, solution.end.param(0)?);
                        reach.push(curve.evaluate_point(kernel, 0.5 * (t0 + t1))?);
                        reach.push(curve.evaluate_point(kernel, t1)?);
                    }
                    if shared
                        .iter()
                        .any(|v| reach.iter().all(|p| p.distance(*v) <= tol_3d))
                    {
                        continue;
                    }
                }
                if solution.solution_type != SolutionType::SingleValue {
                    let rail = *at(inp.rails, aa)? || *at(inp.rails, bb)?;
                    if inp.only_clear_crossings && !leaves_out && !rail {
                        return Ok(LoopCuts::default());
                    }
                    if solution.solution_type != SolutionType::RangeOfValues {
                        return Err(walls_touch(WallContact::RunAlong));
                    }
                    let (start, end) = (&solution.start, &solution.end);
                    runs.join(
                        kernel,
                        [aa, bb],
                        [start.param(0)?, start.param(1)?],
                        [end.param(0)?, end.param(1)?],
                        cuts,
                    )?;
                    continue;
                }
                let (mut t_a, mut t_b) = (solution.start.param(0)?, solution.start.param(1)?);
                if inp.polish_contacts {
                    let eu_a = *at(edgeuses, aa)?;
                    let eu_b = *at(edgeuses, bb)?;
                    let edges = [edge_of(b, eu_a)?, edge_of(b, eu_b)?];
                    let spans = [uv_a.natural_interval(), uv_b.natural_interval()];
                    let walls = inp.wall_context.map(|(exec, original)| PolishWalls {
                        exec,
                        original,
                        face: f,
                        edgeuses: [eu_a, eu_b],
                        uvs: [uv_a, uv_b],
                    });
                    (t_a, t_b) =
                        polished_contact(kernel, b, edges, spans, [t_a, t_b], tol_3d, walls)?;
                }
                contacts.push(LoopContact {
                    a: aa,
                    b: bb,
                    t_a,
                    t_b,
                });
            }
        }
    }
    // (solidcraft#19551) where two holes stop running along one another, one turns off the
    // other: the point the two meet in there is the stretch's end, not a contact of its own
    let mut apart = Vec::new();
    for c in contacts {
        if !runs.ends_at(kernel, &c)? {
            apart.push(c);
        }
    }
    let mut contacts = apart;
    let run_ends = index_i64(runs.ends.len())?;
    let mut found = runs.cuts;
    found.run_ends = run_ends;
    found.nodes = run_ends;
    for run in found.shared.iter().filter(|run| run.closes_ledge()) {
        if !walls_go_on(kernel, b, f, inp, run)? {
            return Err(walls_touch(WallContact::RunAlong));
        }
    }
    if contacts.is_empty() && run_ends == 0 {
        return Ok(LoopCuts::default());
    }
    let mut touching = vec![false; contacts.len()];
    if touches.is_some() {
        (contacts, touching) = touches_of_parting_walls(kernel, b, f, inp, &contacts)?;
    }

    // Loops that touch without crossing bound no face there, however the rest of it is
    // resolved.
    for (c, &touch) in contacts.iter().zip(&touching) {
        if touch {
            continue;
        }
        let (e_a, e_b) = (
            edge_of(b, *at(edgeuses, c.a)?)?,
            edge_of(b, *at(edgeuses, c.b)?)?,
        );
        let p_a = edge_curve(b, e_a)?.evaluate_point(kernel, c.t_a)?;
        let p_b = edge_curve(b, e_b)?.evaluate_point(kernel, c.t_b)?;
        let uv3 = at(uvs, c.a)?.evaluate_point(kernel, c.t_a)?;
        let surface = present(b.face(f)?.surface.as_ref(), FACE_NO_SURFACE)?;
        let normal =
            surface.evaluate_normal(kernel, Point2::new(uv3.x, uv3.y), Side::Left, Side::Left)?;
        let dirs_a = loop_directions_at(
            kernel,
            b,
            at(inp.loop_edgeuses, *at(loop_of, c.a)?)?,
            *at(edgeuses, c.a)?,
            c.t_a,
            p_a,
            tol_3d,
        )?;
        let dirs_b = loop_directions_at(
            kernel,
            b,
            at(inp.loop_edgeuses, *at(loop_of, c.b)?)?,
            *at(edgeuses, c.b)?,
            c.t_b,
            p_b,
            tol_3d,
        )?;
        if loop_touches_at(&dirs_a, &dirs_b, normal)?
            && !(inp.shallow_crossings
                && !loop_turns_back_at(&dirs_a, &dirs_b, normal)?
                && if inp.crossing_by_sides {
                    passes_through_at(kernel, b, inp, &contacts, c)?
                } else {
                    crossed_again_apart(kernel, b, inp, &contacts, c, p_a)?
                })
        {
            if inp.only_clear_crossings {
                return Ok(LoopCuts::default());
            }
            return Err(walls_touch(WallContact::Touch));
        }
    }

    // The crossings: where each edge use is cut.
    for (c, &touch) in contacts.iter().zip(&touching) {
        let (e_a, e_b) = (
            edge_of(b, *at(edgeuses, c.a)?)?,
            edge_of(b, *at(edgeuses, c.b)?)?,
        );
        let p_a = edge_curve(b, e_a)?.evaluate_point(kernel, c.t_a)?;
        let p_b = edge_curve(b, e_b)?.evaluate_point(kernel, c.t_b)?;
        if p_a.distance(vertex_point(b, edge::start_vertex(b, e_a)?)?) <= tol_3d
            || p_a.distance(vertex_point(b, edge::end_vertex(b, e_a)?)?) <= tol_3d
            || p_b.distance(vertex_point(b, edge::start_vertex(b, e_b)?)?) <= tol_3d
            || p_b.distance(vertex_point(b, edge::end_vertex(b, e_b)?)?) <= tol_3d
        {
            if inp.only_clear_crossings {
                return Ok(LoopCuts::default());
            }
            return Err(unresolved(LoopCrossing::AtLoopVertex));
        }
        at_mut(cuts, c.a)?.push((c.t_a, found.nodes));
        at_mut(cuts, c.b)?.push((c.t_b, found.nodes));
        if let (true, Some(touch_nodes)) = (touch, touches.as_deref_mut()) {
            touch_nodes.push(found.nodes);
        }
        found.nodes += 1;
    }
    Ok(found)
}

/// (not upstream, solidcraft#40879) Whether the walls across the two edge uses of `run`, between
/// which nothing of offset face `f` is left, stand on opposite sides of `f`: one ends where the
/// other starts, and the cavity goes on past the line they meet in. On one side of `f` they would
/// lie on one another, a wall of no thickness between two parts of the cavity.
///
/// # Errors
///
/// Those of [`OffsetExecutive::wall_sides_at`].
fn walls_go_on(
    kernel: &Kernel,
    b: &mut Brep,
    f: FaceId,
    inp: &CrossingInputs<'_>,
    run: &SharedRun,
) -> Result<bool> {
    let Some((executive, original)) = inp.wall_context else {
        return Ok(false);
    };
    let ([first, second], [span, _]) = (run.edgeuses, &run.spans);
    let edgeuses = [*at(inp.edgeuses, first)?, *at(inp.edgeuses, second)?];
    let uv = at(inp.uvs, first)?.evaluate_point(kernel, span.mid())?;
    let middle = Crossing {
        point: edge_curve(b, edge_of(b, edgeuses[0])?)?.evaluate_point(kernel, span.mid())?,
        uv: Point2::new(uv.x, uv.y),
        edgeuses,
    };
    let sides = executive.wall_sides_at(kernel, original, b, f, &middle, inp.tol_3d)?;
    Ok(sides.is_some_and(|[s, t]| s * t < 0.0))
}

/// Context used by [`polished_contact`] to verify that polishing a shallow loop crossing onto
/// the two 3D edge curves brings it closer to the face and adjacent wall surfaces rather than
/// drifting off them onto a slightly approximated 3D edge curve (#33018).
struct PolishWalls<'a> {
    exec: &'a OffsetExecutive,
    original: &'a Brep,
    face: FaceId,
    edgeuses: [EdgeuseId; 2],
    uvs: [&'a Curve; 2],
}

/// (not upstream, solidcraft#32075) Contact `t` of `edges` (their parameters, over `spans`,
/// their UV trims', found in UV space within the UV tolerance) where the two edge curves meet in 3D: a
/// crossing at a small angle is found within the tolerance across the curves, but along them
/// its error grows as the angle shrinks (a bore's wall moved to cross a side face at 3.6°
/// leaves it 1.5e-5 along the side). A local operation's walls cut where they pass through
/// each other meet the face in one point within the body's tolerance (`cut_passing_walls`),
/// so the contact is the curves' intersection near it (Newton's method,
/// [`local_curve_intersect`]), kept where it is closer than the contact found, neither
/// edge's point moves farther than `tol_3d`, and (when wall surfaces are known) it lies
/// strictly closer to the two wall surfaces than the UV crossing (#33018); otherwise the
/// contact found. The polish only improves a contact that the operation can use as found, so
/// it never fails it: an evaluation or solver error keeps the contact found
/// ([`polished_or_found`]).
///
/// # Errors
///
/// A cancellation or spent work budget ([`SolidError::is_cancelled`]); an edge with no
/// curve, which the contact's check after it reads as well.
fn polished_contact(
    kernel: &Kernel,
    b: &Brep,
    edges: [EdgeId; 2],
    spans: [Extent1d; 2],
    t: [f64; 2],
    tol_3d: f64,
    walls: Option<PolishWalls<'_>>,
) -> Result<(f64, f64)> {
    let curves = [edge_curve(b, edges[0])?, edge_curve(b, edges[1])?];
    polished_or_found(
        nearer_contact(kernel, b, curves, spans, t, tol_3d, walls),
        t,
    )
}

/// (not upstream, solidcraft#32075) The intersection of `curves` near `t` that
/// [`polished_contact`] keeps, or `None`.
fn nearer_contact(
    kernel: &Kernel,
    b: &Brep,
    [curve_a, curve_b]: [&Curve; 2],
    spans: [Extent1d; 2],
    t: [f64; 2],
    tol_3d: f64,
    walls: Option<PolishWalls<'_>>,
) -> Result<Option<(f64, f64)>> {
    let (p, q) = (
        curve_a.evaluate_point(kernel, t[0])?,
        curve_b.evaluate_point(kernel, t[1])?,
    );
    let gap = p.distance(q);
    let found = local_curve_intersect(
        kernel, curve_a, &spans[0], curve_b, &spans[1], tol_3d, t[0], t[1],
    )?;
    if let Some(x) = found {
        let pa = curve_a.evaluate_point(kernel, x.my_param)?;
        let qb = curve_b.evaluate_point(kernel, x.other_param)?;
        if x.deviation < gap && pa.distance(p) <= tol_3d && qb.distance(q) <= tol_3d {
            if let Some(w) = walls {
                let p_pol = Point3::new(
                    0.5 * (pa.x + qb.x),
                    0.5 * (pa.y + qb.y),
                    0.5 * (pa.z + qb.z),
                );
                if !polish_improves_wall_fit(kernel, b, &w, t, p_pol)? {
                    return Ok(None);
                }
            }
            return Ok(Some((x.my_param, x.other_param)));
        }
    }
    Ok(None)
}

/// Whether `p_pol` (the 3D-curve intersection point) lies strictly closer to `w.face` and the
/// two adjacent wall surfaces of `w` than the UV crossing point on `w.face` (#33018). When the
/// face has no surface, either side has no wall surface, or a surface drop does not succeed,
/// returns `false` so the caller keeps the found UV contact rather than accepting an unverified
/// polish.
fn polish_improves_wall_fit(
    kernel: &Kernel,
    b: &Brep,
    w: &PolishWalls<'_>,
    t: [f64; 2],
    p_pol: Point3,
) -> Result<bool> {
    let Some(surface_f) = b.face(w.face)?.surface.as_ref() else {
        return Ok(false);
    };
    let uv3_a = w.uvs[0].evaluate_point(kernel, t[0])?;
    let uv3_b = w.uvs[1].evaluate_point(kernel, t[1])?;
    let p_uv_a = surface_f.evaluate_point(kernel, Point2::new(uv3_a.x, uv3_a.y))?;
    let p_uv_b = surface_f.evaluate_point(kernel, Point2::new(uv3_b.x, uv3_b.y))?;
    let p_uv = Point3::new(
        0.5 * (p_uv_a.x + p_uv_b.x),
        0.5 * (p_uv_a.y + p_uv_b.y),
        0.5 * (p_uv_a.z + p_uv_b.z),
    );
    let mut surfaces = [vec![w.face], Vec::new(), Vec::new()];
    for (slot, eu) in surfaces[1..].iter_mut().zip(w.edgeuses) {
        for wall in w.exec.walls_across(w.original, b, w.face, eu)? {
            for wf in edge::faces(b, wall, None)? {
                if wf != w.face && !slot.contains(&wf) {
                    slot.push(wf);
                }
            }
        }
    }
    let Some(before) = surface_group_gap(kernel, b, &surfaces, p_uv)? else {
        return Ok(false);
    };
    let Some(after) = surface_group_gap(kernel, b, &surfaces, p_pol)? else {
        return Ok(false);
    };
    Ok(after < before)
}

/// Maximum over all face groups of the minimum 3D distance from `pt` to any surface in that
/// group; `None` if any group has no surface with a drop result.
fn surface_group_gap(
    kernel: &Kernel,
    b: &Brep,
    groups: &[Vec<FaceId>],
    pt: Point3,
) -> Result<Option<f64>> {
    let opts = DropPointOptions::default();
    let mut worst = 0.0_f64;
    for group in groups {
        if group.is_empty() {
            return Ok(None);
        }
        let mut best = f64::INFINITY;
        for &wf in group {
            let Some(surf) = b.face(wf)?.surface.as_ref() else {
                continue;
            };
            let dom = surf.natural_uv_domain_with_nurb(kernel)?;
            let dropped = surf.drop_point::<NoObject>(kernel, pt, &dom, &opts)?;
            if dropped.success && dropped.gap.is_finite() {
                best = best.min(dropped.gap);
            }
        }
        if !best.is_finite() {
            return Ok(None);
        }
        worst = worst.max(best);
    }
    Ok(Some(worst))
}

/// (not upstream, solidcraft#32075) The contact a polish gives (`polished`), or the contact
/// found (`found`) where it gives none or fails: a cancellation or spent work budget passes
/// through, any other error keeps the contact found.
fn polished_or_found(polished: Result<Option<(f64, f64)>>, found: [f64; 2]) -> Result<(f64, f64)> {
    match polished {
        Ok(Some(t)) => Ok(t),
        Err(e) if e.is_cancelled() => Err(e),
        Ok(None) | Err(_) => Ok((found[0], found[1])),
    }
}

/// (not upstream, solidcraft#16983) The points of the vertices edge uses `a` and `b`
/// share (consecutive edge uses of a loop meet at one, a loop of two at both).
/// (solidcraft#40879) And those of the two a closed end of `ends` runs between ([`is_closed_end`]):
/// it bounds nothing, so the edge uses on either side of it are consecutive.
fn shared_vertex_points(
    b: &Brep,
    a: EdgeuseId,
    bb: EdgeuseId,
    ends: &[EdgeuseId],
    tol_3d: f64,
) -> Result<Vec<Point3>> {
    let (e_a, e_b) = (edge_of(b, a)?, edge_of(b, bb)?);
    let ends_a = [edge::start_vertex(b, e_a)?, edge::end_vertex(b, e_a)?];
    let ends_b = [edge::start_vertex(b, e_b)?, edge::end_vertex(b, e_b)?];
    let mut points = Vec::new();
    for v in ends_a.into_iter().flatten() {
        if ends_b.contains(&Some(v)) {
            points.push(b.vertex(v)?.point);
        }
    }
    for &end in ends {
        let e = edge_of(b, end)?;
        let (v, w) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?);
        let between = (ends_a.contains(&v) && ends_b.contains(&w))
            || (ends_a.contains(&w) && ends_b.contains(&v));
        if between && is_closed_end(b, e, tol_3d)? {
            for v in [v, w].into_iter().flatten() {
                points.push(b.vertex(v)?.point);
            }
        }
    }
    Ok(points)
}

/// (not upstream, solidcraft#16983) Sorts the stretches of a face of one loop into the
/// loops they close into, and marks each kept (`keep`) or wound the other way (`floor`).
/// The loop is cut where it crosses itself (`stretches`, in its order, each crossing
/// passed twice); at a crossing a stretch goes on to the stretch leaving it on the other
/// pass, so that each loop closed is simple, and each is kept where its certified signed
/// area in UV ([`uv_loop_orientation`]) is positive and wound the other way where it is
/// negative: a region of the face turned inside out, where the offsets of the faces
/// beside it crossed over each other (a wall thicker than half a rib). A loop that
/// crosses nowhere is one loop. (solidcraft#40879, #39735) The stretches between which nothing of
/// the face is left ([`LoopCuts::closed_at`]) bound none of them. Whether the loops so closed nest
/// is not examined: the offset of one loop turned inside out in places makes them side by side.
///
/// # Errors
///
/// [`LoopCrossing::StretchUnclassified`] for a loop whose area has no certified sign or
/// a stretch with no stretch to go on to; those of the trims.
fn classify_one_loop(
    kernel: &Kernel,
    stretches: &mut [LoopStretch],
    uvs: &[Curve],
    joined: &LoopCuts,
) -> Result<()> {
    let n = stretches.len();
    let closed: Vec<bool> = stretches
        .iter()
        .map(|s| joined.closed_at(s.uv, 0.5 * (s.lo + s.hi)))
        .collect();
    // each stretch's successor: past a vertex of the loop the stretch after it, at a
    // crossing the stretch leaving it on the other pass
    let mut next = Vec::new();
    // the stretch after each in the loop's order: the next one, the first after the last
    let followers = (1..n).chain(core::iter::once(0));
    for (stretch, follower) in stretches.iter().zip(followers) {
        if stretch.end < 0 {
            next.push(follower);
            continue;
        }
        let other = (0..n).find(|&tt| {
            tt != follower
                && closed.get(tt) == Some(&false)
                && stretches.get(tt).is_some_and(|t| t.start == stretch.end)
        });
        // (a closed stretch goes on to nothing)
        match other {
            Some(tt) => next.push(tt),
            None if closed.get(next.len()) == Some(&true) => next.push(follower),
            None => return Err(unresolved(LoopCrossing::StretchUnclassified)),
        }
    }
    let mut done = closed;
    for seed in 0..n {
        if *at(&done, seed)? {
            continue;
        }
        let mut chain = Vec::new();
        let mut ss = seed;
        while !*at(&done, ss)? {
            *at_mut(&mut done, ss)? = true;
            chain.push(ss);
            ss = *at(&next, ss)?;
        }
        if ss != seed {
            return Err(unresolved(LoopCrossing::StretchUnclassified));
        }
        let (keep, floor) = match chain_orientation(kernel, stretches, uvs, &chain)? {
            OrientType::Same => (true, false),
            OrientType::Opposite => (false, true),
            OrientType::Unknown => return Err(unresolved(LoopCrossing::StretchUnclassified)),
        };
        for &tt in &chain {
            let follows = Some(*at(&next, tt)?);
            let stretch = at_mut(stretches, tt)?;
            stretch.keep = keep;
            stretch.floor = floor;
            stretch.follows = follows;
        }
    }
    Ok(())
}

/// The orientation in UV ([`uv_loop_orientation`]) of the loop that `chain`'s stretches close
/// into, each its UV trim curve trimmed to the stretch.
fn chain_orientation(
    kernel: &Kernel,
    stretches: &[LoopStretch],
    uvs: &[Curve],
    chain: &[usize],
) -> Result<OrientType> {
    let mut pieces = Vec::new();
    let mut senses = Vec::new();
    for &tt in chain {
        let stretch = at(stretches, tt)?;
        let mut uv = at(uvs, stretch.uv)?.copy(kernel)?;
        let mut ivl = Extent1d::from_min_max(stretch.lo, stretch.hi);
        uv.trim(kernel, &mut ivl, TrimMode::Notify)?;
        pieces.push(uv);
        senses.push(stretch.same);
    }
    uv_loop_orientation(kernel, &pieces, &senses, None)
}

/// (solidcraft#18278) Refuses ([`LoopCrossing::ComesApartAroundHole`]) a face whose hole lies
/// inside one of its islands, `island_faces`, built from one loop each: the hole would be
/// the island's, and a face of loops on a face is not built (module notes). Each hole is
/// tested at the middle of its first stretch, which no island's loop passes through.
#[allow(clippy::too_many_arguments)]
fn holes_outside_islands(
    kernel: &Kernel,
    b: &mut Brep,
    stretches: &[LoopStretch],
    uvs: &[Curve],
    new_loops: &[Vec<usize>],
    hole_loops: &[usize],
    island_faces: &[FaceId],
    zone_tol: f64,
) -> Result<()> {
    if island_faces.is_empty() {
        return Ok(());
    }
    for &ll in hole_loops {
        let stretch = at(stretches, *present(at(new_loops, ll)?.first(), NO_STRETCH)?)?;
        let uv3 = at(uvs, stretch.uv)?.evaluate_point(kernel, 0.5 * (stretch.lo + stretch.hi))?;
        let uv = Point2::new(uv3.x, uv3.y);
        for &island_face in island_faces {
            let l = face_outer_loop(b, island_face)?;
            let found = contains_uv_point(kernel, b, l, None, uv, zone_tol)?.containment;
            if found != PointContainment::Outside {
                return Err(unresolved(LoopCrossing::ComesApartAroundHole));
            }
        }
    }
    Ok(())
}

/// The curves of the loops `chains` close into, each stretch its edge's curve and UV trim curve
/// trimmed to it, for a face built from them; with the edge use each comes from.
///
/// # Errors
///
/// Those of the copies and the trims.
fn loops_input(
    kernel: &Kernel,
    b: &Brep,
    stretches: &[LoopStretch],
    uvs: &[Curve],
    chains: &[&Vec<usize>],
) -> Result<(FaceCurvesInput, Vec<EdgeuseId>)> {
    let mut input = FaceCurvesInput::default();
    let mut curves_3d = Vec::new();
    let mut uv_curves = Vec::new();
    let mut sources = Vec::new();
    for chain in chains {
        input.loops.push(chain.len());
        for &ss in *chain {
            let stretch = at(stretches, ss)?;
            let e = edge_of(b, stretch.edgeuse)?;
            let mut curve_3d = edge_curve(b, e)?.copy(kernel)?;
            let mut uv_curve = at(uvs, stretch.uv)?.copy(kernel)?;
            let interval = common_trim_interval(
                kernel,
                &[&curve_3d, &uv_curve],
                Extent1d::from_min_max(stretch.lo, stretch.hi),
                OP,
            )?;
            trim_unsnapped(kernel, &mut curve_3d, interval, OP)?;
            trim_unsnapped(kernel, &mut uv_curve, interval, OP)?;
            curves_3d.push(Some(curve_3d));
            sources.push(stretch.edgeuse);
            uv_curves.push(uv_curve);
            input
                .orientations
                .push(eu::orientation(b, stretch.edgeuse)?);
        }
    }
    input.curves_3d = Some(curves_3d);
    input.uv_curves = Some(uv_curves);
    Ok((input, sources))
}

/// How many points of each of a hole's stretches [`pieces_with_their_holes`] places it by.
const HOLE_SAMPLES: u32 = 8;

/// (solidcraft#38170) The loops of each piece offset face `f` comes apart into: one of
/// `outer_loops`, then the holes of `hole_loops` that lie in it. A hole near a corner of a face,
/// grown by the wall, cuts that corner off; its offset is the corner and the rest, and another
/// hole in the rest is the rest's.
///
/// A hole lies in a piece where a point of it is inside the piece's loop
/// ([`contains_uv_point`], asked of the piece built alone in a B-rep of its own): one that runs
/// out of the piece is cut there afterwards, as a hole that runs out of a whole face is.
///
/// # Errors
///
/// [`LoopCrossing::ComesApartAroundHole`] for a hole in no piece or in more than one; those of
/// the pieces' construction and the point tests.
#[allow(clippy::too_many_arguments)]
fn pieces_with_their_holes(
    kernel: &mut Kernel,
    b: &Brep,
    f: FaceId,
    stretches: &[LoopStretch],
    uvs: &[Curve],
    new_loops: &[Vec<usize>],
    outer_loops: &[usize],
    hole_loops: &[usize],
    zone_tol: f64,
) -> Result<Vec<Vec<usize>>> {
    let mut pieces: Vec<Vec<usize>> = outer_loops.iter().map(|&ll| vec![ll]).collect();
    if hole_loops.is_empty() {
        return Ok(pieces);
    }
    // points of each hole
    let mut points: Vec<(usize, Vec<Point2>)> = Vec::new();
    for &hole in hole_loops {
        let mut on_hole = Vec::new();
        for &ss in at(new_loops, hole)? {
            let stretch = at(stretches, ss)?;
            for i in 0..HOLE_SAMPLES {
                let along = (f64::from(i) + 0.5) / f64::from(HOLE_SAMPLES);
                let t = stretch.lo + along * (stretch.hi - stretch.lo);
                let uv = at(uvs, stretch.uv)?.evaluate_point(kernel, t)?;
                on_hole.push(Point2::new(uv.x, uv.y));
            }
        }
        points.push((hole, on_hole));
    }
    let mut lies_in: Vec<Option<usize>> = vec![None; hole_loops.len()];
    for (at_piece, &outer) in outer_loops.iter().enumerate() {
        kernel.check_cancelled(OP)?;
        let mut alone = new_brep(kernel, USE_DEFAULT, USE_DEFAULT)?;
        alone.set_editing_enabled(true);
        alone.set_tolerance(b.tolerance());
        let (input, _) = loops_input(kernel, b, stretches, uvs, &[at(new_loops, outer)?])?;
        let surface = present(b.face(f)?.surface.as_ref(), FACE_NO_SURFACE)?.copy(kernel)?;
        let mut state = ArenaNotifyState::new(&alone);
        let region = alone.infinite_region();
        let made = make_face_with_curves(
            kernel,
            &mut alone,
            region,
            input,
            surface,
            &b.face(f)?.uv_domain,
            OrientType::Same,
            Some(true),
            &|face| loopuse::notify_ref(EntityRef::Face(face)),
            &mut state.env(None),
        )?;
        let l = face_outer_loop(&alone, present(made.face, NO_NEW_FACE)?)?;
        for ((_, on_hole), found) in points.iter().zip(&mut lies_in) {
            for &uv in on_hole {
                let inside = contains_uv_point(kernel, &mut alone, l, None, uv, zone_tol)?;
                if inside.containment == PointContainment::Inside {
                    if found.is_some() {
                        return Err(unresolved(LoopCrossing::ComesApartAroundHole));
                    }
                    *found = Some(at_piece);
                    break;
                }
            }
        }
    }
    for ((hole, _), found) in points.iter().zip(lies_in) {
        let Some(piece) = found else {
            return Err(unresolved(LoopCrossing::ComesApartAroundHole));
        };
        at_mut(&mut pieces, piece)?.push(*hole);
    }
    Ok(pieces)
}

/// The edge loop of `face` (its `SM_OT_SAME` face use's first), for a face of one loop.
fn face_outer_loop(b: &Brep, face: FaceId) -> Result<LoopId> {
    let mut fu = present(face::upward_faceuse(b, face)?, FACE_NO_FACEUSE)?;
    if eu::faceuse_orientation(b, fu)? != OrientType::Same {
        fu = present(eu::faceuse_mate(b, fu)?, FU_NO_MATE)?;
    }
    for lu in eu::faceuse_loopuses(b, fu, false, None)? {
        if let LoopuseStart::Vertexuse(_) = b.loopuse(lu)?.start {
            continue;
        }
        return present(b.loopuse(lu)?.loop_, LU_NO_LOOP);
    }
    Err(defect(FACE_NO_LOOP))
}

/// The UV trim curve of an edge use does not run over its edge's interval: a defect, with
/// the status `SM_ERR_ASSERT_FAILURE` of the check it replaces.
#[track_caller]
fn trim_interval_mismatch() -> SolidError {
    Failure::new(
        OP,
        OffsetFailure::Defect {
            why: "an offset edge use's UV trim curve does not span its edge's interval, though \
                  the kernel keeps an edge use's trim curve over its edge's interval",
        },
    )
    .with_status(SM_ERR_ASSERT_FAILURE)
    .into_error()
}

/// A defect of the offset's own data (`why` says what is missing), with the status
/// `SM_ERR_NULL_POINTER` of the `NER` it replaces.
#[track_caller]
fn defect(why: &'static str) -> SolidError {
    Failure::new(OP, OffsetFailure::Defect { why })
        .with_status(SM_ERR_NULL_POINTER)
        .into_error()
}

/// `value`, or the defect `why` ([`defect`]): a link or entity of the offset B-rep, or of
/// the routine's own data, that is not there.
#[track_caller]
pub(super) fn present<T>(value: Option<T>, why: &'static str) -> Result<T> {
    match value {
        Some(v) => Ok(v),
        None => Err(defect(why)),
    }
}

/// Why an index into the routine's own lists is past their end.
const INDEX_PAST_END: &str = "an index into the crossings' own lists is past their end, though \
                              every index is taken from those lists";

/// A wall strip's result, or whether one is needed: what cannot be made or told is `None`,
/// as [`crate::error::ignored`] reads it. A defect (the kernel's fault,
/// [`SolidError::is_defect`]) is passed on with its reason, never read as a strip that cannot
/// be made (`solidcore/docs/failure-codes-and-reproduction.md` §6, rule 5).
fn strip_result<T>(r: Result<T>) -> Result<Option<T>> {
    match r {
        Err(e) if e.is_defect() => Err(e),
        r => crate::error::ignored(r),
    }
}

/// Why a curve's evaluation to the first derivative gave no tangent (the words of
/// `intersect::curve_class::p1`).
const EVAL_1ST: &str = "the curve's evaluation to the first derivative returned fewer than two \
                        vectors, though it returns the point and each derivative asked for";

#[track_caller]
fn at<T>(v: &[T], i: usize) -> Result<&T> {
    present(v.get(i), INDEX_PAST_END)
}

#[track_caller]
fn at_mut<T>(v: &mut [T], i: usize) -> Result<&mut T> {
    present(v.get_mut(i), INDEX_PAST_END)
}

#[track_caller]
fn index_i64(i: usize) -> Result<i64> {
    match i64::try_from(i) {
        Ok(n) => Ok(n),
        Err(_) => Err(defect(
            "an edge use's index does not fit a node number, though a list holds no more \
             entries than an i64 counts",
        )),
    }
}

/// Why the offset B-rep is not there.
const NO_OFFSET: &str = "the offset B-rep is not there, though the executive builds it before \
                         it resolves crossing loops";
/// Why an offset face has no surface.
pub(super) const FACE_NO_SURFACE: &str =
    "an offset face has no surface, though the offset gives every face it builds one";
/// Why an offset face has no face use.
const FACE_NO_FACEUSE: &str =
    "an offset face has no face use, though the kernel makes every face with its face uses";
/// Why a face use has no mate.
const FU_NO_MATE: &str = "a face use has no mate, though the kernel makes face uses in mated pairs";
/// Why a vertex loop has no vertex use.
const VLOOP_NO_VU: &str = "a vertex loop use has no vertex use, though the kernel starts every \
                           vertex loop use with one";
/// Why a vertex use has no vertex.
const VU_NO_VERTEX: &str =
    "a vertex use has no vertex, though the kernel links every vertex use to its vertex";
/// Why a loop use has no loop.
const LU_NO_LOOP: &str =
    "a loop use has no loop, though the kernel links every loop use to its loop";
/// Why an edge use has no UV trim curve.
const EU_NO_UV: &str = "an edge use has no UV trim curve right after the curve was made for it \
                        without an error";
/// Why an edge use has no edge.
const EU_NO_EDGE: &str =
    "an edge use has no edge, though the kernel links every edge use to its edge";
/// Why an edge use has no mate.
const EU_NO_MATE: &str =
    "an edge use has no mate, though the kernel makes edge uses in mated pairs";
/// Why an edge use has no face use.
const EU_NO_FU: &str = "an edge use of an offset face has no face use, though the kernel makes \
                        every edge use of a face in a loop of its face use";
/// Why an edge has no edge use.
const EDGE_NO_EU: &str =
    "an offset edge has no edge use, though the kernel makes every edge with its uses";
/// Why an offset edge has no curve.
const EDGE_NO_CURVE: &str =
    "an offset edge has no curve, though the offset gives every edge it builds one";
/// Why an edge has no vertex at an end.
pub(super) const EDGE_NO_VERTEX: &str =
    "an offset edge has no vertex at an end, though the kernel bounds every edge by its vertices";
/// Why a face just built is not returned.
pub(super) const NO_NEW_FACE: &str =
    "the face built from the kept stretches was not returned, though its \
                           construction succeeded";

/// Why a new loop has no stretch.
const NO_STRETCH: &str =
    "a new loop has no stretch, though each is closed from at least one kept stretch";
/// Why a new face has no edge loop.
const FACE_NO_LOOP: &str =
    "a face just built from loops of stretches has no edge loop, though it was built from one";

/// The vertex node of edge use `k`: `-1 - k`.
fn vertex_node(k: usize) -> Result<i64> {
    Ok(-1 - index_i64(k)?)
}

#[track_caller]
/// (not upstream, #25013) Whether two edges of the one loop in `loop_edgeuses` cross: their
/// curves, over their edges' intervals, meet at a single point (within `tol`, the offset's
/// approximation tolerance) more than ten times the larger of `tol` and both edges'
/// tolerances from every end of both edges, where their tangents make more than the angle
/// whose sine is `sine`. Only the edges' own curves are read: no UV trim is made. A search
/// that fails (other than by cancellation) finds no crossing.
///
/// # Errors
///
/// A cancellation; those of the topology lookups and the curves' evaluations.
fn loop_crosses_itself(
    kernel: &Kernel,
    b: &Brep,
    loop_edgeuses: &[Vec<EdgeuseId>],
    tol: f64,
    sine: f64,
) -> Result<bool> {
    let Some(list) = loop_edgeuses.first() else {
        return Ok(false);
    };
    let mut edges: Vec<(EdgeId, Extent1d, [Point3; 2], f64)> = Vec::new();
    for &edgeuse in list {
        let e = edge_of(b, edgeuse)?;
        if edges.iter().any(|(seen, ..)| *seen == e) {
            continue;
        }
        let interval = b.edge(e)?.interval;
        let curve = edge_curve(b, e)?;
        let ends = [
            curve.evaluate_point(kernel, interval.min())?,
            curve.evaluate_point(kernel, interval.max())?,
        ];
        edges.push((e, interval, ends, b.edge(e)?.tolerance));
    }
    for (i, (e_a, ivl_a, ends_a, tol_a)) in edges.iter().enumerate() {
        let curve_a = edge_curve(b, *e_a)?;
        for (e_b, ivl_b, ends_b, tol_b) in edges.iter().skip(i + 1) {
            let curve_b = edge_curve(b, *e_b)?;
            let ends: Vec<Point3> = ends_a.iter().chain(ends_b.iter()).copied().collect();
            if curves_cross(
                kernel,
                (curve_a, ivl_a, *tol_a),
                (curve_b, ivl_b, *tol_b),
                &ends,
                tol,
                sine,
                false,
            )? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// A curve over an interval and its edge's tolerance, as [`curves_cross`] reads it.
pub(super) type CurveSpan<'a> = (&'a Curve, &'a Extent1d, f64);

/// [`curves_crossing`] as a yes or no: a bridge whose search failed counts as crossing.
///
/// # Errors
///
/// Those of [`curves_crossing`].
pub(super) fn curves_cross(
    kernel: &Kernel,
    a: CurveSpan<'_>,
    b: CurveSpan<'_>,
    exempt: &[Point3],
    tol: f64,
    sine: f64,
    failed: bool,
) -> Result<bool> {
    Ok(curves_crossing(kernel, a, b, exempt, tol, sine, failed)?.crosses())
}

/// What [`curves_crossing`] found.
#[derive(Debug)]
pub(super) enum BridgeCrossing {
    /// No contact counts.
    Clear,
    /// A contact counts.
    Crosses,
    /// (#34749 review) A bridge's search failed: it counts as crossing, and the error is the
    /// cause of the refusal that follows, so its reason and class are kept.
    Unsearched(SolidError),
}

impl BridgeCrossing {
    /// Whether this counts as crossing: a failed bridge search does.
    pub(super) fn crosses(&self) -> bool {
        !matches!(self, Self::Clear)
    }
}

/// (not upstream, #25013; #34749) Whether two curves, each over its interval, cross: they
/// meet at a single point (within `tol`) more than ten times the larger of `tol` and both
/// tolerances from every point of `exempt` (the contacts the caller expects: a loop scan
/// passes both curves' ends, a bridge only its own two joints), where their tangents make
/// more than the angle whose sine is `sine`; a `sine` of zero (a bridge) counts every such
/// contact, a touch with parallel tangents too (#34749 review). A search that fails (other than by
/// cancellation) answers `failed`: a loop scan moves on to the next pair ([`BridgeCrossing::Clear`]), while a
/// bridge that could not be checked is [`BridgeCrossing::Unsearched`], with the search's error, so it
/// is not installed and its refusal keeps that cause (#34749 review).
///
/// # Errors
///
/// A cancellation; those of the curves' evaluations.
pub(super) fn curves_crossing(
    kernel: &Kernel,
    (curve_a, ivl_a, tol_a): CurveSpan<'_>,
    (curve_b, ivl_b, tol_b): CurveSpan<'_>,
    exempt: &[Point3],
    tol: f64,
    sine: f64,
    failed: bool,
) -> Result<BridgeCrossing> {
    let solutions = match curve_a.global_curve_intersect(
        kernel,
        ivl_a,
        curve_b,
        ivl_b,
        tol,
        &CurveIntersectOptions::<NoObject>::default(),
    ) {
        Ok(solutions) => solutions,
        Err(e) if e.is_cancelled() => return Err(e),
        Err(_) if !failed => return Ok(BridgeCrossing::Clear),
        Err(e) => return Ok(BridgeCrossing::Unsearched(e)),
    };
    let near = 10.0 * tol.max(tol_a).max(tol_b);
    let at_joint = |p: Point3| exempt.iter().any(|end| p.distance(*end) <= near);
    // The joint `p` lies at, if any ([`curves_cross`]'s `exempt`).
    let joint_of = |p: Point3| exempt.iter().position(|end| p.distance(*end) <= near);
    // A bridge check (`failed`) exempts at each joint only the contact nearest it, and only
    // where that contact is an end of the other edge, the edge meeting the bridge there: a
    // hit near the joint inside the other edge is tested like any (#34749 review).
    let mut own: Vec<Option<usize>> = vec![None; exempt.len()];
    if failed {
        let b_ends = [
            curve_b.evaluate_point(kernel, ivl_b.min())?,
            curve_b.evaluate_point(kernel, ivl_b.max())?,
        ];
        let mut best = vec![f64::INFINITY; exempt.len()];
        for (k, solution) in solutions.as_slice().iter().enumerate() {
            if solution.solution_type != SolutionType::SingleValue {
                continue;
            }
            let p = curve_a.evaluate_point(kernel, solution.start.param(0)?)?;
            // at the other edge's own end, to within the two curves' tolerances, not merely
            // near it: a crossing inside the other edge a few tolerances from its end is a
            // crossing (#34749 review)
            let at_end = tol.max(tol_a) + tol_b;
            if !b_ends.iter().any(|q| p.distance(*q) <= at_end) {
                continue;
            }
            for ((end, slot), d_best) in exempt.iter().zip(own.iter_mut()).zip(best.iter_mut()) {
                let d = p.distance(*end);
                if d <= near && d < *d_best {
                    *d_best = d;
                    *slot = Some(k);
                }
            }
        }
    }
    for (k, solution) in solutions.as_slice().iter().enumerate() {
        if solution.solution_type != SolutionType::SingleValue {
            // the loop scan leaves an overlap to its own pass; a bridge that runs along another
            // edge, anywhere but within one of its joints, is not clear of it: an overlap from
            // one joint to the other runs along the whole bridge (#34749 review)
            if failed {
                // the whole overlapping piece near one joint, proved on its control points, not
                // only its two ends (#34749 review)
                let (s0, s1) = (solution.start.param(0)?, solution.end.param(0)?);
                let from = curve_a.evaluate_point(kernel, s0)?;
                let within_one = match joint_of(from).and_then(|j| exempt.get(j)) {
                    Some(&joint) => piece_within(curve_a, s0, s1, joint, near),
                    None => false,
                };
                if !within_one {
                    return Ok(BridgeCrossing::Crosses);
                }
            }
            continue;
        }
        let (t_a, t_b) = (solution.start.param(0)?, solution.start.param(1)?);
        let p = curve_a.evaluate_point(kernel, t_a)?;
        let exempted = if failed {
            own.contains(&Some(k))
        } else {
            at_joint(p)
        };
        if exempted {
            continue;
        }
        let tangent = |c: &Curve, t: f64| -> Result<Option<Vec3>> {
            Ok(c.evaluate(kernel, t, 1, false, false)?.get(1).copied())
        };
        // (a bridge is not clear of a contact however shallow, #34749 review)
        if sine <= 0.0 {
            return Ok(BridgeCrossing::Crosses);
        }
        let (Some(d_a), Some(d_b)) = (tangent(curve_a, t_a)?, tangent(curve_b, t_b)?) else {
            continue;
        };
        let lengths = d_a.length() * d_b.length();
        if lengths > 0.0 && d_a.cross(d_b).length() > sine * lengths {
            return Ok(BridgeCrossing::Crosses);
        }
    }
    Ok(BridgeCrossing::Clear)
}

/// (not upstream, #34749 review) Whether `curve`'s piece between parameters `s` and `t` lies
/// within `near` of `joint`, proved on its control points: a non-rational B-spline piece lies in
/// their convex hull, and a ball is convex. Each pole's distance counts its rounding: the curve
/// is moved into the joint's frame (one rounding per coordinate, at the moved value's size) and
/// the piece cut out there, so the allowance (`γ` of the cut's and the distance's operations,
/// `8 p + 20` plus four per pole) follows the size of the poles the cut combines, not their
/// distance from the origin: the moved curve's poles as well as the piece's, since a cut rounds at
/// the size of what it combines, which can be far larger than the piece it gives (#34749 review);
/// a pole that is inside the ball only by rounding is not taken as inside. `false` (not proved)
/// for any other curve, or a piece that cannot be cut out.
pub(super) fn piece_within(curve: &Curve, s: f64, t: f64, joint: Point3, near: f64) -> bool {
    let CurveKind::BSpline(x) = curve.kind() else {
        return false;
    };
    let Ok(n) = x.nurb_ref() else {
        return false;
    };
    if n.is_rational() || !n.is_3d() {
        return false;
    }
    let (lo, hi) = if s <= t { (s, t) } else { (t, s) };
    let mut local = n.clone();
    for p in local.cpts_mut() {
        p.x -= joint.x;
        p.y -= joint.y;
        p.z -= joint.z;
    }
    let Ok(piece) = local.extract_seg(lo, hi) else {
        return false;
    };
    let poles = piece.cpts();
    let size = local
        .cpts()
        .iter()
        .chain(poles.iter())
        .fold(0.0_f64, |m, p| {
            m.max(p.x.abs()).max(p.y.abs()).max(p.z.abs())
        });
    let ops = 8 * piece.degree() + 20 + 4 * poles.len();
    let allowance = crate::nurbs::math::gamma(ops) * size;
    poles
        .iter()
        .all(|p| (p.x * p.x + p.y * p.y + p.z * p.z).sqrt() + allowance <= near)
}

/// (not upstream, solidcraft#40879) Whether two edges of the loop `list` run along one another
/// within `tol`, for longer than ten times the larger of `tol` and both edges' tolerances. Only
/// the edges' own curves are read, as in [`loop_crosses_itself`], and a search that fails finds
/// none.
///
/// # Errors
///
/// A cancellation; those of the topology lookups and the curves' evaluations.
fn loop_runs_along_itself(kernel: &Kernel, b: &Brep, list: &[EdgeuseId], tol: f64) -> Result<bool> {
    for (i, &first) in list.iter().enumerate() {
        let e_a = edge_of(b, first)?;
        for &second in list.iter().skip(i + 1) {
            let e_b = edge_of(b, second)?;
            if e_a == e_b {
                continue;
            }
            let curve = edge_curve(b, e_a)?;
            let solutions = match curve.global_curve_intersect(
                kernel,
                &b.edge(e_a)?.interval,
                edge_curve(b, e_b)?,
                &b.edge(e_b)?.interval,
                tol,
                &CurveIntersectOptions::<NoObject>::default(),
            ) {
                Ok(solutions) => solutions,
                Err(e) if e.is_cancelled() => return Err(e),
                Err(_) => continue,
            };
            let near = 10.0 * tol.max(b.edge(e_a)?.tolerance).max(b.edge(e_b)?.tolerance);
            for solution in solutions.as_slice() {
                if solution.solution_type != SolutionType::RangeOfValues {
                    continue;
                }
                let from = curve.evaluate_point(kernel, solution.start.param(0)?)?;
                let to = curve.evaluate_point(kernel, solution.end.param(0)?)?;
                if from.distance(to) > near {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// (not upstream, solidcraft#40879) Whether `e` runs between two vertices of its own no farther
/// apart than `tol_3d`: what is left of the end of a part of a face that closed.
fn is_closed_end(b: &Brep, e: EdgeId, tol_3d: f64) -> Result<bool> {
    let (start, end) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?);
    Ok(start != end && vertex_point(b, start)?.distance(vertex_point(b, end)?) <= tol_3d)
}

/// (not upstream, solidcraft#32440) Whether edge `e` of face `f` bounds no other face: a lamina
/// edge, or a seam of `f`, whose two uses both bound `f`.
fn bounds_only(b: &Brep, e: EdgeId, f: FaceId) -> Result<bool> {
    Ok(edge::faces(b, e, None)?.iter().all(|&g| g == f))
}

pub(super) fn edge_of(b: &Brep, edgeuse: EdgeuseId) -> Result<EdgeId> {
    present(eu::edge(b, edgeuse)?, EU_NO_EDGE)
}

/// Whether `e` is a seam of the face with these `edgeuses` alone: both its uses there are the
/// face's (each one of two on the edge, the other its mate's), and it bounds no other face.
///
/// # Errors
///
/// Those of the lookups of the edge uses' edges.
fn own_seam(b: &Brep, e: EdgeId, edgeuses: &[EdgeuseId]) -> Result<bool> {
    let mut uses = 0_usize;
    for &edgeuse in edgeuses {
        uses += usize::from(edge_of(b, edgeuse)? == e);
    }
    Ok(uses == 2 && edge::edgeuses(b, e, None, None)?.len() == 4)
}

#[track_caller]
pub(super) fn edge_curve(b: &Brep, e: EdgeId) -> Result<&Curve> {
    present(b.edge(e)?.curve.as_ref(), EDGE_NO_CURVE)
}

#[track_caller]
fn vertex_point(b: &Brep, v: Option<VertexId>) -> Result<Point3> {
    Ok(b.vertex(present(v, EDGE_NO_VERTEX)?)?.point)
}

/// (not in the fork, solidcraft#18374) A crossing of the loops of an offset face: where it
/// is, and the two edge uses of the face it cuts.
struct Crossing {
    point: Point3,
    uv: Point2,
    edgeuses: [EdgeuseId; 2],
}

/// (not in the fork, solidcraft#18374) The crossings `cuts` holds (per edge use of
/// `edgeuses`, whose UV trim curves are `uvs`: its parameter and node there), each at the
/// point of the first edge use cut there, in the order of their nodes: a node's crossing is
/// at [`LoopCuts::crossing`]. (solidcraft#19551) The cuts at the ends of a stretch two holes
/// share are not crossings and are passed over.
fn crossings_of(
    kernel: &Kernel,
    b: &Brep,
    edgeuses: &[EdgeuseId],
    uvs: &[Curve],
    cuts: &[Vec<(f64, i64)>],
    joined: &LoopCuts,
) -> Result<Vec<Crossing>> {
    let mut found: BTreeMap<i64, (Point3, Point2, Vec<EdgeuseId>)> = BTreeMap::new();
    for (gg, edge_cuts) in cuts.iter().enumerate() {
        let edgeuse = *at(edgeuses, gg)?;
        for &(t, node) in edge_cuts {
            if joined.crossing(node).is_none() {
                continue;
            }
            let entry = match found.entry(node) {
                std::collections::btree_map::Entry::Occupied(o) => o.into_mut(),
                std::collections::btree_map::Entry::Vacant(v) => {
                    let p = edge_curve(b, edge_of(b, edgeuse)?)?.evaluate_point(kernel, t)?;
                    let uv = at(uvs, gg)?.evaluate_point(kernel, t)?;
                    v.insert((p, Point2::new(uv.x, uv.y), Vec::new()))
                }
            };
            entry.2.push(edgeuse);
        }
    }
    found
        .into_values()
        .map(|(point, uv, uses)| match uses.as_slice() {
            [a, bb] => Ok(Crossing {
                point,
                uv,
                edgeuses: [*a, *bb],
            }),
            _ => Err(unresolved(LoopCrossing::Unmerged)),
        })
        .collect()
}

/// (not in the fork, solidcraft#18301) An edge of face `g` not among `except` that passes
/// within `tol_3d` of `p`.
fn edge_through(
    kernel: &Kernel,
    b: &Brep,
    g: FaceId,
    p: Point3,
    except: &[EdgeId],
    tol_3d: f64,
) -> Result<Option<EdgeId>> {
    for e in face_edges(b, g)? {
        if except.contains(&e) {
            continue;
        }
        let Some(cp) = closest_point(kernel, b, e, p)? else {
            continue;
        };
        if cp.distance.is_finite() && cp.distance <= tol_3d {
            return Ok(Some(e));
        }
    }
    Ok(None)
}

/// (not in the fork, solidcraft#18374) How far wall edge `wall`'s first face leaves the
/// surface with unit normal `normal` at `p`: its binormal there (into the wall, square to its
/// edge) along the normal. `None` where the wall does not pass `p` within `tol_3d`.
///
/// # Errors
///
/// Those of the closest point and the binormal.
fn wall_rise(
    kernel: &Kernel,
    b: &mut Brep,
    wall: EdgeId,
    p: Point3,
    normal: Vec3,
    tol_3d: f64,
) -> Result<Option<f64>> {
    let Some(cp) = closest_point(kernel, b, wall, p)? else {
        return Ok(None);
    };
    if !(cp.distance.is_finite() && cp.distance <= tol_3d) {
        return Ok(None);
    }
    let wall_use = present(b.edge(wall)?.edgeuses.first().copied(), EDGE_NO_EU)?;
    let into = eu3::evaluate_binormal(
        kernel,
        b,
        wall_use,
        cp.parameter,
        false,
        &eu3::BinormalOptions::default(),
    )?
    .binormal
    .dot(normal);
    Ok(Some(into))
}

/// (not in the fork, solidcraft#39735) The point of edge `e` nearest to `p`.
///
/// # Errors
///
/// Those of the closest point and the evaluation.
fn nearest_on(kernel: &Kernel, b: &Brep, e: EdgeId, p: Point3) -> Result<Option<Point3>> {
    closest_point(kernel, b, e, p)?
        .map(|on| edge_curve(b, e)?.evaluate_point(kernel, on.parameter))
        .transpose()
}

/// (not in the fork, solidcraft#39735) UV curve `c` moved `distance` to its right in its plane.
///
/// # Errors
///
/// Those of the curve's own offset, or an invalid input for a kind with none.
fn offset_in_plane(k: &Kernel, c: &Curve, distance: f64, tol: f64) -> Result<Curve> {
    let normal = Vec3::new(0.0, 0.0, 1.0);
    Ok(match c.kind() {
        CurveKind::Line(l) => Curve::from(l.create_simple_offset(normal, distance)?.0),
        CurveKind::Ellipse(e) => e.create_simple_offset(k, tol, normal, distance, false)?.0,
        CurveKind::BSpline(s) => {
            Curve::from(s.create_simple_offset(k, tol, normal, distance, false)?.0)
        }
        _ => {
            return Err(SolidError::invalid_input(
                OP,
                "a wall's edge has a curve with no offset",
            ))
        }
    })
}

/// (not in the fork, solidcraft#18301) A curve where two walls meet, over `ivl`, from
/// `ends[0]` to `ends[1]`.
struct Meeting {
    curve: Curve,
    ivl: Extent1d,
    ends: [Point3; 2],
}

/// Why a cut made in a wall has no edge.
const NO_CUT_EDGE: &str =
    "an edge made in a wall is not returned, though its construction succeeded";

/// (not in the fork, solidcraft#18301) The vertices of face `g`'s edges.
fn face_vertices(b: &Brep, g: FaceId) -> Result<Vec<VertexId>> {
    let mut vertices = Vec::new();
    for e in face_edges(b, g)? {
        for v in [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?]
            .into_iter()
            .flatten()
        {
            if !vertices.contains(&v) {
                vertices.push(v);
            }
        }
    }
    Ok(vertices)
}

/// (not in the fork) Whether a stretch whose ends are `distance` apart is too short to
/// build (`LoopCrossing::ThreeAtOnePoint`): its ends lie within `tol_3d`, unless it starts
/// and ends at the same node, a vertex (`< 0`). That is a loop of one edge use that no
/// crossing cuts, whole and as it was built, whose closed curve's two ends meet. A stretch
/// that ends at a crossing, or runs between two vertices, is tested as before. A NaN
/// (not in the fork, solidcore#3329) The parameters `[lo, hi]` of wall edge `wall` over the
/// stretch from `from` through `mid` to `to` (its points on the face across): each end's
/// closest parameter, taken at the other end of the edge's interval where it lies at one end
/// of a closed edge (a seam), so that the interval holds the middle's. `None` where an end
/// or the middle is not on the edge within `tol_3d`, or no such interval is found.
fn stretch_on_wall(
    kernel: &Kernel,
    b: &Brep,
    wall: EdgeId,
    from: Point3,
    mid: Point3,
    to: Point3,
    tol_3d: f64,
) -> Result<Option<(f64, f64)>> {
    let mut at = [0.0; 3];
    for (slot, p) in at.iter_mut().zip([from, mid, to]) {
        let Some(cp) = closest_point(kernel, b, wall, p)? else {
            return Ok(None);
        };
        if cp.distance.is_nan() || cp.distance > tol_3d {
            return Ok(None);
        }
        *slot = cp.parameter;
    }
    let [t0, tm, t1] = at;
    let ivl = b.edge(wall)?.interval;
    let closed = edge::start_vertex(b, wall)? == edge::end_vertex(b, wall)?;
    let eps = 1.0e-9 * (1.0 + ivl.max().abs().max(ivl.min().abs()));
    let ends = |t: f64| -> Vec<f64> {
        if closed && (t - ivl.min()).abs() <= eps {
            vec![t, ivl.max()]
        } else if closed && (t - ivl.max()).abs() <= eps {
            vec![t, ivl.min()]
        } else {
            vec![t]
        }
    };
    let mut best: Option<(f64, f64)> = None;
    for a in ends(t0) {
        for z in ends(t1) {
            let (lo, hi) = (a.min(z), a.max(z));
            if lo < tm && tm < hi && best.is_none_or(|(l, h)| hi - lo < h - l) {
                best = Some((lo, hi));
            }
        }
    }
    Ok(best)
}

/// distance or tolerance is too short, the whole loop's included.
fn stretch_too_short(from: i64, to: i64, distance: f64, tol_3d: f64) -> bool {
    let whole_loop = from < 0 && from == to;
    match distance.partial_cmp(&tol_3d) {
        None => true,
        Some(core::cmp::Ordering::Greater) => false,
        Some(_) => !whole_loop,
    }
}

impl OffsetExecutive {
    /// `ResolveCrossingLoops` (fork, not upstream): rebuilds every offset face whose
    /// loops cross one another. Each loop of an offset face is made of the offsets of
    /// its edges and is trimmed only where its own consecutive edges meet; nothing trims
    /// one loop of a face against another, so an inner loop whose offset grows past the
    /// outer loop's crosses it. Such a face is not valid (`SmFace` test #38) and the
    /// merge cannot use it.
    ///
    /// # Errors
    ///
    /// `SM_ERR_BAD_INTERSECTIONS` for crossings this does not resolve (see
    /// `resolve_crossing_loops_of_face`); `SM_ERR_OFFSET_WALLS_TOUCH` for loops that touch without crossing; those of the
    /// evaluations, intersections and face construction.
    pub(super) fn resolve_crossing_loops(
        &mut self,
        kernel: &mut Kernel,
        original: &mut Brep,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        let mut offset = present(self.take_offset_brep(), NO_OFFSET)?;
        let status = bp1::faces(&offset, None).and_then(|faces| {
            faces.into_iter().try_for_each(|f| {
                // (solidcraft#18301) a wall cut where it passes through another
                // (`cut_passing_walls`) loses the piece past it
                if !bp1::faces(&offset, None)?.contains(&f) {
                    return Ok(());
                }
                // (not upstream, #22806) a kept face of a local operation keeps its surface,
                // edges and vertices and is not extended: its loops are the input's own and
                // cannot cross. Its copied UV trims need not span their edges' intervals
                // exactly until `restore_kept_edges` puts the original edges and trims back,
                // so it is not read here.
                if self.is_kept_offset_face(f) {
                    return Ok(());
                }
                let mut faces = self
                    .cut_outer_loop_crossing_itself(kernel, original, &mut offset, f, notifications)
                    .map_err(|e| self.on_input_face(original, f, e))?;
                if faces.is_empty() {
                    faces.push(f);
                }
                faces.into_iter().try_for_each(|f| {
                    self.resolve_crossing_loops_of_face(
                        kernel,
                        original,
                        &mut offset,
                        f,
                        None,
                        notifications,
                    )
                    .map(|_| ())
                    .map_err(|e| self.on_input_face(original, f, e))
                })
            })
        });
        let status = status
            .and_then(|()| self.squeeze_closed_ends(kernel, original, &mut offset, notifications));
        // (solidcraft#32075) the two far ends of every meeting walked through to another face
        // are the crossings of one region of that face, which found its walls cut: ends on two
        // faces, or on no region's crossings, leave a face whose loops were never rebuilt
        let status = status.and_then(|()| {
            if self.walls_cut_through.iter().any(|(_, matched)| !matched) {
                return Err(unresolved(LoopCrossing::Unmerged));
            }
            Ok(())
        });
        self.set_offset_brep(offset);
        status
    }

    /// `e`, a refusal of offset face `f`, naming the face of `original` that
    /// `f` comes from where the refusal names no face and `f` comes from exactly one
    /// (not upstream, #2615: error context only; any other error is returned as it is).
    fn on_input_face(&self, original: &Brep, f: FaceId, e: SolidError) -> SolidError {
        let SolidError::Failed(mut failure) = e else {
            return e;
        };
        let crate::error::Reason::Offset(refusal) = failure.reason else {
            return SolidError::Failed(failure);
        };
        // a failed routine's status (not a refusal) is returned as it is, as it was before
        // the routine described it
        if refusal.replaces_upstream_status() {
            return SolidError::Failed(failure);
        }
        let input_face = match self.faceuse_to_faces.firsts(f).as_slice() {
            [fu] => eu::faceuse_face(original, *fu).ok().flatten(),
            _ => None,
        };
        if let Some(face) = input_face {
            failure.reason = crate::error::Reason::Offset(refusal.on_face(face));
            failure.entity = failure.entity.or(Some(EntityRef::Face(face)));
        }
        SolidError::Failed(failure)
    }

    /// (not upstream, solidcraft#37404) The faces that replace offset face `f`, where it has
    /// inner loops and its outer loop crosses itself: the same face with its outer loop cut
    /// there, as a face of one loop is. A slot's wall beside a leg thinner than two walls is
    /// one, with another slot as its hole. The routine below cuts different loops where they
    /// cross one another, so the part turned inside out stayed on the wall, joined at one
    /// corner; the merge took it off as a face with an open edge, the wall with it, and the
    /// hollow behind stayed solid.
    ///
    /// Empty where nothing was replaced: no such face, unmerged results, or an outer loop that
    /// cannot be cut into one region (left to the routine below, as before).
    ///
    /// # Errors
    ///
    /// A cancellation; those of the new face's construction.
    fn cut_outer_loop_crossing_itself(
        &mut self,
        kernel: &mut Kernel,
        original: &mut Brep,
        b: &mut Brep,
        f: FaceId,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<Vec<FaceId>> {
        if !self.merge_results() || self.operation() == OffsetOperation::LocalOperation {
            return Ok(Vec::new());
        }
        let mut building = false;
        let cut = self.resolve_crossing_loops_of_face(
            kernel,
            original,
            b,
            f,
            Some(&mut building),
            notifications,
        );
        match cut {
            Err(e) if !building && !e.is_cancelled() => Ok(Vec::new()),
            cut => {
                self.outer_loop_cut |= cut.as_ref().is_ok_and(|faces| !faces.is_empty());
                cut
            }
        }
    }

    /// `ResolveCrossingLoopsOfFace` (fork, not upstream): when the loops of offset face
    /// `f` cross one another, replaces it with the face(s) of its surface inside the
    /// outer loop and outside every inner one, bounded by the stretches of the loops
    /// between their crossings. (not in the fork, solidcraft#16983) A face of one loop
    /// that crosses itself, or winds round the other way, is replaced by the regions of
    /// it that wind round the right way (see the module notes).
    ///
    /// The crossings are found in the face's UV space as `SmFace` test #38 finds them;
    /// every loop is cut there. A stretch of the outer loop bounds the face where it lies
    /// outside every inner loop, a stretch of an inner loop where it lies inside the
    /// outer loop and outside the other inner ones (`SmLoop::ContainsUVPoint` at its
    /// middle). The kept stretches, in their loops' directions, close into loops at the
    /// crossings; a new loop holding a stretch of the old outer loop bounds the face
    /// from outside. The face is rebuilt from each stretch's edge curve and UV trim
    /// curve trimmed to it, on a copy of its surface; the new faces, edges and vertices
    /// take the attributes and offset-map places of those they come from.
    ///
    /// Returns the new faces, none where `f` stays. `outer_alone` (solidcraft#37404,
    /// [`Self::cut_outer_loop_crossing_itself`]) is given to cut only the outer loop of a face
    /// of several loops, where it crosses itself, and is set once the new face is being built.
    #[allow(clippy::too_many_lines)] // one fork routine
    pub(super) fn resolve_crossing_loops_of_face(
        &mut self,
        kernel: &mut Kernel,
        original: &mut Brep,
        b: &mut Brep,
        f: FaceId,
        outer_alone: Option<&mut bool>,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<Vec<FaceId>> {
        // (the face's tolerance model: SmTol::GetZoneTol3d reads the surface's face)
        let (zone_tol, uv_tol, orig_uv_tol) = {
            let surface = present(b.face(f)?.surface.as_ref(), FACE_NO_SURFACE)?;
            let zone_tol = zone_tol_3d(kernel, surface)?;
            let uv_mid = surface.natural_uv_domain_with_nurb(kernel)?.mid();
            let uv_tol = map_to_2d(kernel, zone_tol, uv_mid, surface)?;
            let orig_uv_tol = if self.operation() == OffsetOperation::LocalOperation
                && original.tolerance() > zone_tol
            {
                Some(map_to_2d(kernel, original.tolerance(), uv_mid, surface)?)
            } else {
                None
            };
            (zone_tol, uv_tol, orig_uv_tol)
        };
        let mut fu = present(face::upward_faceuse(b, f)?, FACE_NO_FACEUSE)?;
        if eu::faceuse_orientation(b, fu)? != OrientType::Same {
            fu = present(eu::faceuse_mate(b, fu)?, FU_NO_MATE)?;
        }

        // The face's edge loops (the outer loop first) and the points of its vertex loops.
        let mut loops: Vec<LoopId> = Vec::new();
        let mut loop_edgeuses: Vec<Vec<EdgeuseId>> = Vec::new();
        let mut loop_points: Vec<Point3> = Vec::new();
        for lu in eu::faceuse_loopuses(b, fu, false, None)? {
            if let LoopuseStart::Vertexuse(_) = b.loopuse(lu)?.start {
                let vus = loopuse::vertexuses(b, lu, None)?;
                let vu = present(vus.first().copied().flatten(), VLOOP_NO_VU)?;
                let v = present(vertexuse::vertex(b, vu)?, VU_NO_VERTEX)?;
                loop_points.push(b.vertex(v)?.point);
                continue;
            }
            loops.push(present(b.loopuse(lu)?.loop_, LU_NO_LOOP)?);
            loop_edgeuses.push(eu::loopuse_edgeuses(b, lu)?);
        }
        // (not upstream, solidcraft#16983) a face of one loop: the loop crosses itself, or
        // winds round the other way, where the face turned inside out
        // (#37404) or the outer one of several, taken alone
        let alone = outer_alone.is_some();
        let one_loop = loops.len() == 1 || alone;
        if loops.is_empty() || alone && loops.len() == 1 {
            return Ok(Vec::new());
        }
        // (not upstream) only a face with an edge whose offset is inverted turns inside
        // out as a whole (`TrimmedEdge`). (#25013) A face of one loop whose loop crosses
        // itself is resolved too: where the offsets of the faces on two sides of a band meet
        // again across it, the band's two edges with them cross, and its offset is the
        // pieces of the loop between the crossings that wind the right way. Only a loop two
        // of whose edges are proved to cross, transversally and away from their ends, is
        // taken on (`loop_crosses_itself`); any other face of one loop is left exactly as it
        // is, before its edge uses are given UV trims.
        //
        // (#26773) With the results merged, so is one with an edge it already shares with
        // another offset face (the step up from a round's offset to an open face, built along
        // their tangent edge): its loop is cut into stretches only where every edge bounds it
        // alone (below), and the merge resolves such a face, as it did before #25013. A notch
        // through a round under an open top makes one: the notch wall's offset runs on past
        // the round's offset into the step, so the round's offset loop crosses itself at its
        // step edge. An unmerged offset has no merge to resolve it and goes on to its refusal.
        //
        // (#36539) A seam is no such edge: both its uses are this face's, so the merge has
        // no other face to cut it with. The offset of a cone's band between a hole and a wall
        // that cuts it at a slant crosses itself at its two rims, on either side of the seam.
        //
        // (#32440) The seam of a closed wall is no such edge: both its uses bound this face.
        // Where a blind hole breaks into a through hole, the blind floor's inset can lie below
        // the cavity's floor. The notch in the through hole's inset then reaches below that
        // inset's own foot and crosses it twice. The merge does not cut a loop against itself,
        // so the pieces of the cavity's floor ended on the uncut foot and a part of the cavity
        // stayed open. Only an inset's face of one loop with no inverted edge is rebuilt with
        // its seam: other faces with a seam are still refused below, as rebuilding them can
        // lose a part of the cavity.
        // The outer loop of several, taken alone, keeps to edges that bound it alone.
        let inverted_edge = !alone && self.inverted_faces.contains(&f);
        let with_seam =
            one_loop && !alone && !inverted_edge && self.inset() && self.merge_results();
        // (solidcraft#40879) a flat beside an open face, as wide as the wall is thick there: its
        // inset has no width along that face, where the side beyond it has moved up to it
        let closing_ledge = self.inset()
            && self.merge_results()
            && self.operation() == OffsetOperation::SolidOffset
            && self.beside_open_face(original, f)?;
        // (solidcraft#39735) a face beside the round of a parted edge can come to nothing along
        // the round's rail, where another of its edges falls on it: no crossing tells
        let mut beside_round = false;
        if !alone {
            for &edgeuse in loop_edgeuses.iter().flatten() {
                beside_round |= self.parted_edge_of(original, b, edgeuse)?.is_some();
            }
        }
        if one_loop && !inverted_edge {
            if self.merge_results() {
                for list in &loop_edgeuses {
                    for &edgeuse in list {
                        let e = edge_of(b, edgeuse)?;
                        if !(eu::edge_is_lamina(b, e)?
                            || !alone && own_seam(b, e, list)?
                            || with_seam && bounds_only(b, e, f)?)
                        {
                            return Ok(Vec::new());
                        }
                    }
                }
            }
            let tol = self.approximation_tol_3d();
            let sine = crate::math::det::sin(ANG_TOL_DEG.to_radians());
            if !beside_round && !loop_crosses_itself(kernel, b, &loop_edgeuses, tol, sine)? {
                if !closing_ledge
                    || !loop_runs_along_itself(kernel, b, at(&loop_edgeuses, 0)?, zone_tol)?
                {
                    return Ok(Vec::new());
                }
                if !kernel.closed_ledges.left_out() {
                    kernel.closed_ledges.note();
                    return Ok(Vec::new());
                }
            }
        }

        // Every edge use, in loop order, with its UV trim curve.
        let mut loop_of: Vec<usize> = Vec::new();
        let mut edgeuses: Vec<EdgeuseId> = Vec::new();
        let mut uvs: Vec<Curve> = Vec::new();
        let mut first_of_loop: Vec<usize> = Vec::new();
        let mut tol_3d = self.approximation_tol_3d();
        for (ll, list) in loop_edgeuses.iter().enumerate() {
            first_of_loop.push(edgeuses.len());
            for &edgeuse in list {
                eu3::get_or_create_uv_trim_curve(kernel, b, edgeuse, false, false, true)?.status?;
                let uv = present(eu::uv_trim_curve(b, edgeuse)?.0.cloned(), EU_NO_UV)?;
                let e = edge_of(b, edgeuse)?;
                // (not upstream, solidcraft#31543) the trim spans its edge's interval as the
                // kernel compares a pcurve's interval with its edge's elsewhere
                // (`trim_curve_spans`: each end to the scaled zero), not bit for bit: a plate
                // edge of a bored part ran over [6.5e-16, 40] and its trim over [2e-31, 40]
                let (trim, edge) = (uv.natural_interval(), b.edge(e)?.interval);
                if !(are_same(trim.min(), edge.min()) && are_same(trim.max(), edge.max())) {
                    return Err(trim_interval_mismatch());
                }
                loop_of.push(ll);
                edgeuses.push(edgeuse);
                uvs.push(uv);
                tol_3d = tol_3d.max(b.edge(e)?.tolerance);
            }
        }
        first_of_loop.push(edgeuses.len());
        tol_3d *= 10.0;
        let mut rails = Vec::new();
        for &edgeuse in &edgeuses {
            rails.push(self.parted_edge_of(original, b, edgeuse)?.is_some());
        }

        // (not upstream, solidcraft#18301, #32230) where loops cross, the walls their edges bound
        // are cut or split where they pass through each other: by the merge, or, unmerged, by
        // the local operation (`split_walls_at_crossings`, `cut_passing_walls`); other unmerged
        // offsets are refused below
        let walls_cut = self.merge_results() || self.operation() == OffsetOperation::LocalOperation;

        // The crossings of edge uses of different loops, in UV space (as SmFace test
        // #38 finds them).
        // per edge use: (parameter, crossing)
        let mut cuts: Vec<Vec<(f64, i64)>> = vec![Vec::new(); edgeuses.len()];
        // Fork a759622: every contact is looked at before any crossing is resolved
        // or refused.
        // (not upstream, solidcraft#32232) loops of a local operation's face that touch
        // where the walls behind the two edges meet only beyond the face (a hole's wall and
        // a side drafted until its top edge touches the hole's rim): solid remains on both
        // sides of the touch, and the two loops are joined there (below)
        let joins_touches = !one_loop && self.operation() == OffsetOperation::LocalOperation;
        let mut touches: Vec<i64> = Vec::new();
        let joined = cut_at_crossings_refusing_touch(
            kernel,
            b,
            f,
            &CrossingInputs {
                one_loop,
                loop_edgeuses: &loop_edgeuses,
                loop_of: &loop_of,
                edgeuses: &edgeuses,
                uvs: &uvs,
                first_of_loop: &first_of_loop,
                tol_3d,
                shallow_crossings: !one_loop && walls_cut,
                polish_contacts: !one_loop && self.operation() == OffsetOperation::LocalOperation,
                crossing_by_sides: self.operation() != OffsetOperation::LocalOperation,
                loops: &loops,
                zone_tol,
                only_clear_crossings: one_loop && !inverted_edge,
                // (solidcraft#19551) only the merge joins the walls of two holes that overlap
                join_holes: self.merge_results(),
                closing_ledge,
                rails: &rails,
                uv_tol,
                wall_context: Some((self, original)),
            },
            &mut cuts,
            joins_touches.then_some(&mut touches),
        )?;
        if joined.nodes == 0 {
            // (not upstream, solidcraft#25317) in a local operation the offset face moves
            // back into `original`, whose check tests loops at `original.tolerance()`. Two
            // loops that do not cross at `zone_tol` but still approach within
            // `original.tolerance()` form a sub-tolerance pinch that would fail `SmFace`
            // test #38 after the stitch, so refuse it here as a typed wall touch.
            if !one_loop {
                if let Some(orig_uv_tol) = orig_uv_tol {
                    let mut orig_cuts: Vec<Vec<(f64, i64)>> = vec![Vec::new(); edgeuses.len()];
                    let orig_crossings = cut_at_crossings_refusing_touch(
                        kernel,
                        b,
                        f,
                        &CrossingInputs {
                            one_loop,
                            loop_edgeuses: &loop_edgeuses,
                            loop_of: &loop_of,
                            edgeuses: &edgeuses,
                            uvs: &uvs,
                            first_of_loop: &first_of_loop,
                            tol_3d,
                            shallow_crossings: false,
                            polish_contacts: false,
                            crossing_by_sides: false,
                            loops: &loops,
                            zone_tol,
                            only_clear_crossings: false,
                            join_holes: false,
                            closing_ledge: false,
                            rails: &rails,
                            uv_tol: orig_uv_tol,
                            wall_context: None,
                        },
                        &mut orig_cuts,
                        None,
                    )?;
                    if orig_crossings.nodes != 0 {
                        return Err(walls_touch(WallContact::Touch));
                    }
                }
            }
            // (not upstream) a loop crossing nowhere bounds the face unless it winds round
            // the other way: the whole face turned inside out
            let inverted = one_loop
                && inverted_edge
                && face3::compute_loop_orientation(kernel, b, f, *at(&loops, 0)?, None, false)?
                    == OrientType::Opposite;
            if !inverted {
                return Ok(Vec::new());
            }
        }

        // (not in the fork) Rebuilding this face trims it alone. Where its loops cross, an
        // offset wall a crossing loop's edges bound (the offset of the face across that
        // edge) is cut there only by the merge (`PiecewiseMerge` with merged results). The
        // unmerged path only stitches the offset faces, so where two such walls pass
        // through each other they stay whole: the stitch encloses no region (the face
        // rebuilt) or the face keeps loops that cross (`SmFace` test #38, the face left as
        // it is). Body type does not tell where that happens: an open sheet with a hole
        // through a face of its own has the same two walls as a solid. An unmerged offset
        // whose face's loops cross is therefore refused, unless it is the local operation.
        // There, where at every crossing the walls of the two loops leave the face on
        // opposite sides of it (solidcraft#18374:
        // a boss on a face whose drafted side now runs inside the boss's foot): there the
        // two walls meet only at the crossing, on their edges, and each wall's edge is
        // split at it (`split_walls_at_crossings`), so the stitch joins every stretch to
        // the wall it bounds. Elsewhere (solidcraft#18301) the two walls pass through each
        // other and are cut where they meet (`cut_passing_walls`), as the merge would cut
        // them. With the results merged the same offset is built either way. The local
        // operation (always unmerged) is no exception: its offset faces are stitched alike
        // before they are moved into the body. `passing` holds the crossings whose walls
        // are to be cut.
        let mut passing: Option<Vec<Crossing>> = None;
        // (solidcraft#38858) whether a round is tangent to the face at one of them
        let mut past_round = false;
        if !self.merge_results() {
            // (a face turned inside out whole, crossing nowhere, comes of walls that
            // passed each other; only the local operation's final gate holds the stitched
            // body to a sound solid, so the other unmerged offsets stay refused)
            // (no holes are joined without the merge, so each node is its crossing's place)
            let crossings = crossings_of(kernel, b, &edgeuses, &uvs, &cuts, &joined)?;
            if self.operation() != OffsetOperation::LocalOperation || crossings.is_empty() {
                return Err(unresolved(LoopCrossing::Unmerged));
            }
            // (solidcraft#18301) walls that do not part at the crossings pass through each
            // other there: a hole's wall, carried up with a moved top, leaving through the
            // side that narrows as it is carried up. The stitch alone cannot close them;
            // each is cut where the two meet once the face's stretches are sorted.
            // (solidcraft#32232) The walls at a touch meet only there, on their edges, as far
            // as their enclosed meeting tells, as walls that part do: each is split at it and
            // neither is cut
            let outer = loop_edgeuses.first().map_or(&[][..], Vec::as_slice);
            let mut parted = true;
            for (node, crossing) in crossings.iter().enumerate() {
                if touches.contains(&index_i64(node)?) {
                    continue;
                }
                let one = core::slice::from_ref(crossing);
                if self.round_at_crossing(kernel, original, b, f, one, outer, tol_3d)? {
                    past_round = true;
                    parted = false;
                    break;
                }
                if parted && !self.walls_part_at_crossings(kernel, original, b, f, one, tol_3d)? {
                    parted = false;
                }
            }
            self.split_walls_at_crossings(
                kernel,
                original,
                b,
                f,
                &crossings,
                tol_3d,
                notifications,
            )?;
            // the face is rebuilt from its stretches, each edge new (cut at a crossing, or
            // run the other way round a region turned over): no edge of it is kept as it
            // was ([`OffsetExecutive::keep_unmoved_edges`])
            for &edgeuse in &edgeuses {
                for offset_use in [Some(edgeuse), eu::mate(b, edgeuse)?].into_iter().flatten() {
                    for source in self.edgeuse_to_edgeuses.firsts(offset_use) {
                        let Some(e) = eu::edge(original, source)? else {
                            continue;
                        };
                        if self.kept_edges.remove(&e) {
                            for u in edge::edgeuses(original, e, None, None)? {
                                self.kept_edgeuses.remove(&u);
                            }
                        }
                    }
                }
            }
            if !parted {
                passing = Some(crossings);
            }
        }

        // Until the merge every offset face is a sheet of its own: its edges bound it
        // alone, as does the seam of a face rebuilt with it (above, #32440). (not in the
        // fork) A seam does too, of a wall that closes round its axis: both its uses are this
        // face's, and where no loop crosses it each is a stretch of its own, which the rebuilt
        // face joins at one edge again.
        for (gg, &edgeuse) in edgeuses.iter().enumerate() {
            let e = edge_of(b, edgeuse)?;
            if eu::edge_is_lamina(b, e)? {
                continue;
            }
            if with_seam && bounds_only(b, e, f)? {
                self.rebuilt_with_seam = true;
                continue;
            }
            for (hh, &other) in edgeuses.iter().enumerate() {
                if edge_of(b, other)? == e && !at(&cuts, hh)?.is_empty() {
                    return Err(unresolved(LoopCrossing::SharesEdge));
                }
            }
            if !(own_seam(b, e, &edgeuses)? && at(&cuts, gg)?.is_empty()) {
                return Err(unresolved(LoopCrossing::SharesEdge));
            }
            // (solidcraft#38155) Where the seam runs through a hole in the wall, the hole's rim
            // is part of the seam's loop. That loop can cross itself (the rim's offset reaching
            // past the wall's foot), which is not looked for in a face of several loops: the
            // cavity then stays open there, so the shell is tried for a lost pocket.
            self.rebuilt_beside_seam = true;
        }

        // Cut every edge use at its crossings into stretches, in the loop's direction.
        let mut stretches: Vec<LoopStretch> = Vec::new();
        for (gg, &edgeuse) in edgeuses.iter().enumerate() {
            let e = edge_of(b, edgeuse)?;
            let same = eu::orientation(b, edgeuse)? == OrientType::Same;
            let ivl = b.edge(e)?.interval;
            let edge_cuts = at_mut(&mut cuts, gg)?;
            edge_cuts.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
            if !same {
                edge_cuts.reverse();
            }
            let edge_cuts = edge_cuts.clone();
            let loop_index = *at(&loop_of, gg)?;
            let first = *at(&first_of_loop, loop_index)?;
            let prev = if gg == first {
                *at(&first_of_loop, loop_index + 1)? - 1
            } else {
                gg - 1
            };
            let mut from = if same { ivl.min() } else { ivl.max() };
            let mut from_node = joined.node(vertex_node(prev)?);
            for cc in 0..=edge_cuts.len() {
                let (to, to_node) = match edge_cuts.get(cc) {
                    Some(&(t, crossing)) => (t, crossing),
                    None => (
                        if same { ivl.max() } else { ivl.min() },
                        joined.node(vertex_node(gg)?),
                    ),
                };
                let lo = from.min(to);
                let hi = from.max(to);
                let curve = edge_curve(b, e)?;
                let from_pt = curve.evaluate_point(kernel, lo)?;
                let to_pt = curve.evaluate_point(kernel, hi)?;
                // (not in the fork) a rim that runs all round the wall, cut by no crossing,
                // ends where it starts, on the seam its loop comes and goes by
                let whole_rim =
                    edge_cuts.is_empty() && edge::start_vertex(b, e)? == edge::end_vertex(b, e)?;
                if joined.end_of_closed(from_node, to_node, from_pt.distance(to_pt), tol_3d) {
                    if edge_cuts.is_empty() {
                        for source in self.edgeuse_to_edgeuses.firsts(edgeuse) {
                            self.closed_ends.extend(eu::edge(original, source)?);
                        }
                    }
                    from = to;
                    from_node = to_node;
                    continue;
                }
                if hi.partial_cmp(&lo) != Some(core::cmp::Ordering::Greater)
                    || !whole_rim
                        && stretch_too_short(from_node, to_node, from_pt.distance(to_pt), tol_3d)
                {
                    return Err(unresolved(LoopCrossing::ThreeAtOnePoint));
                }
                let mid = curve.evaluate_point(kernel, 0.5 * (lo + hi))?;
                stretches.push(LoopStretch {
                    loop_index,
                    edgeuse,
                    uv: gg,
                    lo,
                    hi,
                    start: from_node,
                    end: to_node,
                    keep: false,
                    floor: false,
                    mid,
                    same,
                    follows: None,
                });
                from = to;
                from_node = to_node;
            }
        }

        // Which stretches bound the face: of the outer loop, those outside every inner
        // loop; of an inner loop, those inside the outer loop and outside the other
        // inner ones. (not upstream) Of a face of one loop, those of the loops it closes
        // into that wind round the right way (`classify_one_loop`).
        if one_loop {
            // (the outer loop's stretches come first; the inner loops stay whole)
            let outer = stretches.iter().take_while(|s| s.loop_index == 0).count();
            let own = stretches
                .get_mut(..outer)
                .ok_or_else(|| defect("a face has more outer stretches than stretches"))?;
            classify_one_loop(kernel, own, &uvs, &joined)?;
            for stretch in stretches.iter_mut().skip(outer) {
                stretch.keep = true;
            }
        } else {
            for ss in 0..stretches.len() {
                let stretch = at(&stretches, ss)?;
                let middle = 0.5 * (stretch.lo + stretch.hi);
                // (solidcraft#40879, #39735) nothing of the face is left beside it
                if joined.closed_at(stretch.uv, middle) {
                    continue;
                }
                let uv3 = at(&uvs, stretch.uv)?.evaluate_point(kernel, middle)?;
                let uv = Point2::new(uv3.x, uv3.y);
                let own_loop = stretch.loop_index;
                let mut keep = true;
                let mut in_outer = own_loop == 0;
                let mut in_inner = 0_usize;
                for (ll, &l) in loops.iter().enumerate() {
                    if ll == own_loop {
                        continue;
                    }
                    // (solidcraft#19551) a stretch two holes share bounds their union once: the
                    // one that bounds it lies outside the other hole, its twin inside
                    let mut found = match joined.shared_with(&loop_of, stretch.uv, middle, ll)? {
                        Some(true) => PointContainment::Outside,
                        Some(false) => PointContainment::Inside,
                        None => contains_uv_point(kernel, b, l, None, uv, zone_tol)?.containment,
                    };
                    // (solidcraft#18301) a stretch within the face's tolerance of the other
                    // loop all along (the lens between two shallow crossings no wider than
                    // the tolerance) lies on the side it leaves its crossing to
                    if found != PointContainment::Inside
                        && found != PointContainment::Outside
                        && self.operation() == OffsetOperation::LocalOperation
                    {
                        let side = side_left_at_crossing(
                            kernel,
                            b,
                            f,
                            stretch,
                            ll,
                            &StretchInputs {
                                edgeuses: &edgeuses,
                                loop_of: &loop_of,
                                uvs: &uvs,
                                cuts: &cuts,
                            },
                        )?;
                        if let Some(inside) = side {
                            found = if inside {
                                PointContainment::Inside
                            } else {
                                PointContainment::Outside
                            };
                        }
                    }
                    if found != PointContainment::Inside && found != PointContainment::Outside {
                        return Err(unresolved(LoopCrossing::StretchUnclassified));
                    }
                    let wanted = if ll == 0 {
                        PointContainment::Inside
                    } else {
                        PointContainment::Outside
                    };
                    if found != wanted {
                        keep = false;
                    }
                    if ll == 0 {
                        in_outer = found == PointContainment::Inside;
                    } else if found == PointContainment::Inside {
                        in_inner += 1;
                    }
                }
                let stretch = at_mut(&mut stretches, ss)?;
                stretch.keep = keep;
                // Fork 1b016ca: the stretches round a region the loops wind round once the
                // other way: a hole's stretch outside the outer loop and every other hole,
                // and the outer loop's stretch inside one hole (the region of a hole that ran
                // out past the moved outer loop).
                stretch.floor = if own_loop != 0 {
                    !in_outer && in_inner == 0
                } else {
                    in_inner == 1
                };
            }
        }

        // Fork 1b016ca: a region the loops wind round the other way is the offset face
        // turned inside out there, cavity on its other side (a lid shelled open at a
        // rib's outer side standing just in from the skirt's outer wall: the skirt top's
        // offset has the rib's foot as a hole, whose side along the open face stays while
        // the outer loop's side along the wall moves past it; between them, under the
        // opening, lies the cavity's floor). Dropped, the cavity was left open there.
        // Such a region is kept, as a reversed face, exactly when the cavity lies on its
        // other side (`floor_is_cavity`); otherwise it bounds nothing and is dropped as
        // before. Chain the floor stretches into loops.
        let mut next_floor: Vec<Option<usize>> = vec![None; stretches.len()];
        for ss in 0..stretches.len() {
            if !at(&stretches, ss)?.floor {
                continue;
            }
            let end = at(&stretches, ss)?.end;
            let follows = at(&stretches, ss)?.follows;
            for (tt, other) in stretches.iter().enumerate() {
                if other.floor && other.start == end && follows.is_none_or(|f| f == tt) {
                    *at_mut(&mut next_floor, ss)? = Some(tt);
                }
            }
            if at(&next_floor, ss)?.is_none() {
                at_mut(&mut stretches, ss)?.floor = false;
            }
        }
        let mut floor_loops: Vec<Vec<usize>> = Vec::new();
        {
            let mut seen: Vec<bool> = vec![false; stretches.len()];
            for ss in 0..stretches.len() {
                if !at(&stretches, ss)?.floor || *at(&seen, ss)? {
                    continue;
                }
                let mut chain = Vec::new();
                let mut closed = false;
                let mut tt = Some(ss);
                while let Some(t) = tt {
                    if !at(&stretches, t)?.floor {
                        break;
                    }
                    if *at(&seen, t)? {
                        closed = t == ss;
                        break;
                    }
                    *at_mut(&mut seen, t)? = true;
                    chain.push(t);
                    tt = *at(&next_floor, t)?;
                }
                if closed {
                    floor_loops.push(chain);
                } else {
                    for &t in &chain {
                        at_mut(&mut stretches, t)?.floor = false;
                    }
                }
            }
        }

        // (not in the fork, solidcraft#18301) walls that pass through each other are cut
        // where they meet, each region between two crossings the loops wind round the other
        // way going with the parts of the two walls above it
        if let Some(crossings) = &passing {
            self.cut_passing_walls(
                kernel,
                original,
                b,
                f,
                &stretches,
                &floor_loops,
                (crossings, past_round),
                tol_3d,
                notifications,
            )?;
            floor_loops.clear();
        }

        // (not upstream, solidcraft#32232) At a touch all four stretches bound the face:
        // each that ends there goes on along the other loop, so that the two loops close
        // into one through the touch twice. A stretch there that does not bound the face is
        // of loops that touch from the other side (a hole outside the outer loop): refused
        // as before.
        for &node in &touches {
            for ss in 0..stretches.len() {
                let stretch = at(&stretches, ss)?;
                if stretch.start == node && !stretch.keep {
                    return Err(walls_touch(WallContact::Touch));
                }
                if stretch.end != node {
                    continue;
                }
                let own = stretch.loop_index;
                let onward = stretches
                    .iter()
                    .position(|t| t.start == node && t.loop_index != own);
                if !stretch.keep || onward.is_none() {
                    return Err(walls_touch(WallContact::Touch));
                }
                at_mut(&mut stretches, ss)?.follows = onward;
            }
        }

        // Close the kept stretches into loops: each goes on to the one kept stretch that
        // starts where it ends (at a crossing, the stretch of the other loop that bounds
        // the face).
        let mut next: Vec<Option<usize>> = vec![None; stretches.len()];
        let mut prev_count: Vec<usize> = vec![0; stretches.len()];
        for (ss, stretch) in stretches.iter().enumerate() {
            if !stretch.keep {
                continue;
            }
            for (tt, other) in stretches.iter().enumerate() {
                if !other.keep
                    || other.start != stretch.end
                    || stretch.follows.is_some_and(|f| f != tt)
                {
                    continue;
                }
                if at(&next, ss)?.is_some() {
                    return Err(unresolved(LoopCrossing::LeaveMoreThanOneWay));
                }
                *at_mut(&mut next, ss)? = Some(tt);
                *at_mut(&mut prev_count, tt)? += 1;
            }
            if at(&next, ss)?.is_none() {
                return Err(unresolved(LoopCrossing::LeaveNoWay));
            }
        }
        let mut new_loops: Vec<Vec<usize>> = Vec::new();
        let mut new_loop_is_outer: Vec<bool> = Vec::new();
        let mut done: Vec<bool> = vec![false; stretches.len()];
        for ss in 0..stretches.len() {
            if !at(&stretches, ss)?.keep || *at(&done, ss)? {
                continue;
            }
            let mut chain = Vec::new();
            let mut outer = false;
            let mut tt = ss;
            while !*at(&done, tt)? {
                if *at(&prev_count, tt)? != 1 {
                    return Err(unresolved(LoopCrossing::ArriveMoreThanOneWay));
                }
                *at_mut(&mut done, tt)? = true;
                chain.push(tt);
                if at(&stretches, tt)?.loop_index == 0 {
                    outer = true;
                }
                tt = present(
                    *at(&next, tt)?,
                    "a kept stretch has no next stretch, though each kept stretch was given \
                     one or refused as leaving no way",
                )?;
            }
            new_loops.push(chain);
            new_loop_is_outer.push(outer);
        }

        // Outer loops first (MakeFaceWithCurves takes the first loop for the outer one).
        let outer_loops: Vec<usize> = (0..new_loops.len())
            .filter(|&ll| new_loop_is_outer.get(ll).copied().unwrap_or(false))
            .collect();
        // (not in the fork, solidcraft#18278) An island: a new loop of inner loops' stretches
        // only that winds round the way an outer loop does. Where the offsets of a ring of
        // holes overlap their neighbours but leave the ring's middle, the stretches of the
        // holes facing the middle close round it, and that region is a face of its own, not
        // a hole of the face around the ring (whose loop would wind the wrong way, `SmFace`
        // loop orientation test). An island stands whether or not a stretch of the outer
        // loop is left round it.
        let mut islands: Vec<usize> = Vec::new();
        if !one_loop {
            for (ll, chain) in new_loops.iter().enumerate() {
                if new_loop_is_outer.get(ll).copied().unwrap_or(false) {
                    continue;
                }
                if chain_orientation(kernel, &stretches, &uvs, chain)? == OrientType::Same {
                    islands.push(ll);
                }
            }
        }
        let hole_loops: Vec<usize> = (0..new_loops.len())
            .filter(|&ll| !new_loop_is_outer.get(ll).copied().unwrap_or(false))
            .filter(|ll| !islands.contains(ll))
            .collect();
        // (deviation: SmBrep::MakeFaceFromLoopOnFace is not ported, so a face that
        // comes apart is made one face per outer loop, each with the holes that lie in it
        // (solidcraft#38170, `pieces_with_their_holes`); an island is made first, a face of
        // its one loop, and the holes go to the face around it only where none lies inside
        // an island)
        if !hole_loops.is_empty()
            && (alone && outer_loops.is_empty() || outer_loops.len() > 1 && !islands.is_empty())
        {
            return Err(unresolved(LoopCrossing::ComesApartAroundHole));
        }
        let mut face_loops: Vec<(Vec<usize>, bool)> =
            islands.iter().map(|&ll| (vec![ll], true)).collect();
        if outer_loops.len() > 1 {
            let pieces = pieces_with_their_holes(
                kernel,
                b,
                f,
                &stretches,
                &uvs,
                &new_loops,
                &outer_loops,
                &hole_loops,
                zone_tol,
            )?;
            face_loops.extend(pieces.into_iter().map(|piece| (piece, false)));
        } else if !outer_loops.is_empty() {
            face_loops.push((
                outer_loops.iter().chain(&hole_loops).copied().collect(),
                false,
            ));
        }

        // The face(s) the old one becomes; none when no stretch of its outer loop bounds
        // it.
        if let Some(building) = outer_alone {
            *building = true;
        }
        let uv_domain = b.face(f)?.uv_domain;
        let mut new_faces: Vec<FaceId> = Vec::new();
        let mut island_faces: Vec<FaceId> = Vec::new();
        let mut edge_sources: BTreeMap<EdgeId, EdgeuseId> = BTreeMap::new();
        for (order, island) in &face_loops {
            if !*island && !island_faces.is_empty() {
                // every hole outside every island, else the face around the ring is not
                // the hole's (refused as before)
                holes_outside_islands(
                    kernel,
                    b,
                    &stretches,
                    &uvs,
                    &new_loops,
                    &hole_loops,
                    &island_faces,
                    zone_tol,
                )?;
                island_faces.clear();
            }
            let chains = order
                .iter()
                .map(|&ll| at(&new_loops, ll))
                .collect::<Result<Vec<_>>>()?;
            let (mut input, curve_sources) = loops_input(kernel, b, &stretches, &uvs, &chains)?;
            // (the first face takes the points of the vertex loops)
            if !*island {
                input.loop_points = std::mem::take(&mut loop_points);
            }
            let new_surface =
                present(b.face(f)?.surface.as_ref(), FACE_NO_SURFACE)?.copy(kernel)?;
            let region = b.infinite_region();
            let key_of = notifications.result_key_of;
            let mut stores = NotificationStores {
                records: &mut *notifications.records,
                attributes: &mut *notifications.attributes,
                key_of,
            };
            let mut owners = Vec::new();
            let made = NotifyState::from_kernel_stores(&mut stores).with_kernel_env(
                kernel,
                |kernel, env| {
                    make_face_with_curve_owners(
                        kernel,
                        b,
                        region,
                        input,
                        new_surface,
                        &uv_domain,
                        OrientType::Same,
                        Some(true),
                        &|face| key_of(EntityRef::Face(face)),
                        &mut owners,
                        env,
                    )
                },
            )?;
            if owners.len() != curve_sources.len() {
                return Err(unresolved(LoopCrossing::StretchUnclassified));
            }
            for (owner, source) in owners.into_iter().zip(curve_sources) {
                // Discarded degenerate slots own no edge. Every retained edge
                // is still required to have a source below.
                let Some(owner) = owner else { continue };
                if let Some(previous) = edge_sources.insert(owner, source) {
                    if edge_of(b, previous)? != edge_of(b, source)? {
                        return Err(unresolved(LoopCrossing::StretchUnclassified));
                    }
                }
            }
            let made_face = present(made.face, NO_NEW_FACE)?;
            if *island {
                island_faces.push(made_face);
            }
            new_faces.push(made_face);
        }
        // islands and no face round them: a hole inside one is still refused
        holes_outside_islands(
            kernel,
            b,
            &stretches,
            &uvs,
            &new_loops,
            &hole_loops,
            &island_faces,
            zone_tol,
        )?;

        // Fork 1b016ca: the regions the loops wind round the other way that are cavity,
        // each a face on the surface turned over (the loop runs round the region the
        // other way).
        let mut walled: Vec<Vec<usize>> = Vec::new();
        for chain in &floor_loops {
            let (input, curve_sources) = loops_input(kernel, b, &stretches, &uvs, &[chain])?;
            // (not in the fork, solidcore#3329) of an offset that opens faces (a shell), only a
            // region under an opening can be the cavity's floor; then a point inside the
            // region, just off it on the side the cavity would lie on. An offset that opens
            // nothing (a draft's local operation, solidcraft#18374) has no opening to ask
            // about: the point alone says.
            let opens = !self.shell_faces().is_empty();
            // (solidcraft#39735) nor is a region at the rail of an inside edge's round, which lies
            // within the wall of the face across it, though it can end at an opening
            if self.parted_rail(original, b, &stretches, chain)?.is_some()
                || opens && !self.under_an_opening(original, b, &stretches, chain)?
            {
                // the region lies within a wall: the walls across it are carried on past it so
                // the merge cuts them where they meet, unless they already pass through each
                // other from its ends (solidcraft#31742): a strip past such walls meets nothing,
                // and its ends lie beside the corners the walls meet in. Where the crossings do
                // not tell, the walls are carried on; a crossing is a point of a wall as far off
                // it as a strip's ends are
                let wall_tol = self.approximation_tol_3d().max(b.tolerance()) * 10.0;
                let passing = strip_result(
                    crossings_of(kernel, b, &edgeuses, &uvs, &cuts, &joined).and_then(
                        |crossings| {
                            self.walls_pass_round_region(
                                kernel, original, b, f, &crossings, &joined, &stretches, chain,
                                wall_tol,
                            )
                        },
                    ),
                )?
                .unwrap_or(false);
                if !passing {
                    walled.push(chain.clone());
                }
                continue;
            }
            if !self.floor_is_cavity(kernel, original, b, f, &stretches, chain)? {
                continue;
            }
            // (solidcraft#41714) beside an opening the region can lie within a wall all the same
            if self.close_beside_opening(
                kernel,
                original,
                b,
                f,
                &stretches,
                chain,
                notifications,
            )? {
                continue;
            }
            let new_surface =
                present(b.face(f)?.surface.as_ref(), FACE_NO_SURFACE)?.copy(kernel)?;
            let region = b.infinite_region();
            let key_of = notifications.result_key_of;
            let mut stores = NotificationStores {
                records: &mut *notifications.records,
                attributes: &mut *notifications.attributes,
                key_of,
            };
            let mut owners = Vec::new();
            let made = NotifyState::from_kernel_stores(&mut stores).with_kernel_env(
                kernel,
                |kernel, env| {
                    make_face_with_curve_owners(
                        kernel,
                        b,
                        region,
                        input,
                        new_surface,
                        &uv_domain,
                        OrientType::Opposite,
                        Some(true),
                        &|face| key_of(EntityRef::Face(face)),
                        &mut owners,
                        env,
                    )
                },
            )?;
            if owners.len() != curve_sources.len() {
                return Err(unresolved(LoopCrossing::StretchUnclassified));
            }
            for (owner, source) in owners.into_iter().zip(curve_sources) {
                // Discarded degenerate slots own no edge. Every retained edge
                // is still required to have a source below.
                let Some(owner) = owner else { continue };
                if let Some(previous) = edge_sources.insert(owner, source) {
                    if edge_of(b, previous)? != edge_of(b, source)? {
                        return Err(unresolved(LoopCrossing::StretchUnclassified));
                    }
                }
            }
            new_faces.push(present(made.face, NO_NEW_FACE)?);
            // its edges come from them
            for &ss in chain {
                at_mut(&mut stretches, ss)?.keep = true;
            }
        }

        for chain in &walled {
            self.extend_walls_across(kernel, original, b, f, &stretches, chain, notifications)?;
        }

        // The new faces, edges and vertices take the attributes of the face, edges and
        // vertices they come from, and the old edge uses' places in the edge use map go
        // to the new ones.
        let key_of = notifications.result_key_of;
        for &new_face in &new_faces {
            let mut stores = NotificationStores {
                records: &mut *notifications.records,
                attributes: &mut *notifications.attributes,
                key_of,
            };
            NotifyState::from_kernel_stores(&mut stores).with_kernel_env(kernel, |_, env| {
                topology::notify(
                    env.records,
                    env.attributes,
                    env.context.as_deref_mut(),
                    NotifyOperation::Copy,
                    key_of(EntityRef::Face(f)),
                    Some(key_of(EntityRef::Face(new_face))),
                    None,
                    None,
                )
            })?;
            for new_edge in face_edges(b, new_face)? {
                // The builder reports the edge that owns each input curve slot;
                // provenance is that slot's source, not a nearest midpoint.
                let old_eu = *present(
                    edge_sources.get(&new_edge),
                    "an edge of a rebuilt face has no source edge use, though the face builder \
                     reports the slot that owns every edge it makes",
                )?;
                let old_edge = edge_of(b, old_eu)?;
                let new_vertices = [
                    edge::start_vertex(b, new_edge)?,
                    edge::end_vertex(b, new_edge)?,
                ];
                let old_vertices = [
                    edge::start_vertex(b, old_edge)?,
                    edge::end_vertex(b, old_edge)?,
                ];
                let mut pairs = vec![(EntityRef::Edge(old_edge), EntityRef::Edge(new_edge))];
                for &new_v in &new_vertices {
                    for &old_v in &old_vertices {
                        let new_v = present(new_v, EDGE_NO_VERTEX)?;
                        let old_v = present(old_v, EDGE_NO_VERTEX)?;
                        if b.vertex(new_v)?.point.distance(b.vertex(old_v)?.point) <= tol_3d {
                            pairs.push((EntityRef::Vertex(old_v), EntityRef::Vertex(new_v)));
                        }
                    }
                }
                let mut stores = NotificationStores {
                    records: &mut *notifications.records,
                    attributes: &mut *notifications.attributes,
                    key_of,
                };
                NotifyState::from_kernel_stores(&mut stores).with_kernel_env(
                    kernel,
                    |_, env| {
                        for &(old, new) in &pairs {
                            topology::notify(
                                env.records,
                                env.attributes,
                                env.context.as_deref_mut(),
                                NotifyOperation::Copy,
                                key_of(old),
                                Some(key_of(new)),
                                None,
                                None,
                            )?;
                        }
                        Ok(())
                    },
                )?;
                self.relate_new_edge(b, new_edge, old_eu)?;
            }
        }

        // The new faces take the old one's places in the face maps; the old face, its
        // edge uses and their pairs go.
        for original in self.faceuse_to_faces.firsts(f) {
            self.faceuse_to_faces.remove_pair(original, f)?;
            for &new_face in &new_faces {
                self.faceuse_to_faces.relate_pair(original, new_face)?;
            }
        }
        for original in self.edge_to_faces.firsts(f) {
            self.edge_to_faces.remove_pair(original, f)?;
            for &new_face in &new_faces {
                self.edge_to_faces.relate_pair(original, new_face)?;
            }
        }
        for original in self.vertex_to_faces.firsts(f) {
            self.vertex_to_faces.remove_pair(original, f)?;
            for &new_face in &new_faces {
                self.vertex_to_faces.relate_pair(original, new_face)?;
            }
        }
        for blended in self.blend_to_faces.seconds(f) {
            self.blend_to_faces.remove_pair(f, blended)?;
            for &new_face in &new_faces {
                self.blend_to_faces.relate_pair(new_face, blended)?;
            }
        }
        for blend in self.blend_to_faces.firsts(f) {
            self.blend_to_faces.remove_pair(blend, f)?;
            for &new_face in &new_faces {
                self.blend_to_faces.relate_pair(blend, new_face)?;
            }
        }
        for &edgeuse in &edgeuses {
            for old in [Some(edgeuse), eu::mate(b, edgeuse)?] {
                let old = present(old, EU_NO_MATE)?;
                for original in self.edgeuse_to_edgeuses.firsts(old) {
                    self.edgeuse_to_edgeuses.remove_pair(original, old)?;
                }
            }
        }
        let body = notifications.result_brep;
        let mut stores = NotificationStores {
            records: &mut *notifications.records,
            attributes: &mut *notifications.attributes,
            key_of,
        };
        NotifyState::from_kernel_stores(&mut stores).with_kernel_env(kernel, |kernel, env| {
            delete_face_with_body_identity(
                kernel,
                b,
                env,
                f,
                DeleteFaceOptions {
                    delete_edges_vertices: true,
                    do_region_nesting: true,
                    region_to_keep: None,
                },
                body,
            )
        })?;
        Ok(new_faces)
    }

    /// (not in the fork, solidcraft#40879) Squeezes out what is left of the ends of the parts that
    /// closed, on the offsets of the faces across them: each is an edge no longer than the
    /// tolerance between two corners that are now one.
    ///
    /// # Errors
    ///
    /// Those of the topology edits.
    fn squeeze_closed_ends(
        &mut self,
        kernel: &mut Kernel,
        original: &Brep,
        b: &mut Brep,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        for e in core::mem::take(&mut self.closed_ends) {
            for source in edge::edgeuses(original, e, None, None)? {
                if let Some(end) = self.offset_edgeuse(source) {
                    self.squeeze_collapsed_end_edge_in(kernel, b, source, end, notifications)?;
                }
            }
        }
        Ok(())
    }

    /// (not in the fork, solidcraft#40879) The same for an end whose own offset was not trimmed: both
    /// neighbours meet it in one point, and an edge with no length has no trim. Its curve is still
    /// where it was before the inset, and the gap search would bridge the loop to it and back.
    /// Where the kernel leaves such parts in ([`crate::kernel::ClosedLedges`]), only notes one.
    ///
    /// # Errors
    ///
    /// Those of the topology lookups and edits.
    pub(super) fn squeeze_untrimmed_ends(
        &mut self,
        kernel: &mut Kernel,
        original: &Brep,
        b: &mut Brep,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        if !self.inset() || self.shell_faces().is_empty() {
            return Ok(());
        }
        let mut ends = Vec::new();
        for &source in &self.unmated_edgeuses {
            let Some(e) = eu::edge(original, source)? else {
                continue;
            };
            for source in edge::edgeuses(original, e, None, None)? {
                let Some(offset) = self.offset_edgeuse(source) else {
                    continue;
                };
                let Some(f) = eu::face(b, offset)? else {
                    continue;
                };
                let end = edge_of(b, offset)?;
                if is_closed_end(b, end, b.edge(end)?.tolerance)?
                    && self.beside_open_face(original, f)?
                    && !ends.contains(&(source, offset))
                {
                    ends.push((source, offset));
                }
            }
        }
        if ends.is_empty() {
            return Ok(());
        }
        if !kernel.closed_ledges.left_out() {
            kernel.closed_ledges.note();
            return Ok(());
        }
        for (source, end) in ends {
            self.squeeze_collapsed_end_edge_in(kernel, b, source, end, notifications)?;
        }
        Ok(())
    }

    /// (not in the fork, solidcraft#40879) Whether the face offset face `f` comes from shares an
    /// edge with one the shell opens.
    fn beside_open_face(&self, original: &Brep, f: FaceId) -> Result<bool> {
        let open = self.shell_faces();
        if open.is_empty() {
            return Ok(false);
        }
        for fu in self.faceuse_to_faces.firsts(f) {
            let Some(source) = eu::faceuse_face(original, fu)? else {
                continue;
            };
            if open.contains(&source) {
                return Ok(false);
            }
            for e in face_edges(original, source)? {
                if edge::faces(original, e, None)?
                    .iter()
                    .any(|g| open.contains(g))
                {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// (not in the fork, solidcraft#18374) The edges of the other offset faces across the
    /// edge of offset edge use `edgeuse` of face `f`: the offsets, on the faces beside it,
    /// of the original edge it comes from (the walls that edge bounds).
    pub(super) fn walls_across(
        &self,
        original: &Brep,
        b: &Brep,
        f: FaceId,
        edgeuse: EdgeuseId,
    ) -> Result<Vec<EdgeId>> {
        let mut walls = Vec::new();
        for offset_use in [Some(edgeuse), eu::mate(b, edgeuse)?].into_iter().flatten() {
            for source in self.edgeuse_to_edgeuses.firsts(offset_use) {
                let Some(e) = eu::edge(original, source)? else {
                    continue;
                };
                for across in edge::edgeuses(original, e, None, None)? {
                    for wall_use in self.edgeuse_to_edgeuses.seconds(across) {
                        let wall = edge_of(b, wall_use)?;
                        if eu::face(b, wall_use)? != Some(f) && !walls.contains(&wall) {
                            walls.push(wall);
                        }
                    }
                }
            }
        }
        Ok(walls)
    }

    /// (not in the fork, solidcraft#18374) Whether at every crossing of `crossings` the
    /// walls across the two edge uses it cuts leave offset face `f` on opposite sides of
    /// its surface ([`Self::wall_sides_at`]). Two such walls meet only at the crossing, on
    /// their edges, so the stitch closes the body there once their edges are split; walls on
    /// one side pass through each other, which only the merge cuts. An edge use with no
    /// offset face across it (a sheet's open edge) does not tell: a thickened sheet's wall is
    /// built along it later, so it is not proved apart.
    ///
    /// # Errors
    ///
    /// Those of [`Self::wall_sides_at`].
    fn walls_part_at_crossings(
        &self,
        kernel: &Kernel,
        original: &Brep,
        b: &mut Brep,
        f: FaceId,
        crossings: &[Crossing],
        tol_3d: f64,
    ) -> Result<bool> {
        for crossing in crossings {
            match self.wall_sides_at(kernel, original, b, f, crossing, tol_3d)? {
                Some([s, t]) if s * t < 0.0 => {}
                _ => return Ok(false),
            }
        }
        Ok(true)
    }

    /// (not in the fork, solidcraft#32232) Whether the walls across the two edge uses that
    /// touch at `crossing` hang from offset face `f` on one side of it and are not proved to
    /// meet on that side, under the face ([`super::reach::walls_meet_beyond_face`]): they
    /// stay apart there, so solid remains on both sides of the touch. One wall face across
    /// each edge use is asked for; `false` where that, the side or the decision fails.
    ///
    /// # Errors
    ///
    /// Those of [`Self::wall_sides_at`], the normal and the proof.
    fn walls_meet_beyond(
        &self,
        kernel: &Kernel,
        original: &Brep,
        b: &mut Brep,
        f: FaceId,
        crossing: &Crossing,
        tol_3d: f64,
    ) -> Result<bool> {
        let Some([s, t]) = self.wall_sides_at(kernel, original, b, f, crossing, tol_3d)? else {
            return Ok(false);
        };
        if s * t <= 0.0 {
            return Ok(false);
        }
        let mut walls = Vec::new();
        for &edgeuse in &crossing.edgeuses {
            // the one face its walls are of (`split_walls_at_crossings` reads them so)
            let mut wall_faces: Vec<FaceId> = Vec::new();
            for wall in self.walls_across(original, b, f, edgeuse)? {
                for wall_face in edge::faces(b, wall, None)? {
                    if !wall_faces.contains(&wall_face) {
                        wall_faces.push(wall_face);
                    }
                }
            }
            let [wall_face] = wall_faces.as_slice() else {
                return Ok(false);
            };
            walls.push(present(
                b.face(*wall_face)?.surface.as_ref(),
                FACE_NO_SURFACE,
            )?);
        }
        let [first, second] = walls.as_slice() else {
            return Ok(false);
        };
        let surface = present(b.face(f)?.surface.as_ref(), FACE_NO_SURFACE)?;
        let normal = surface.evaluate_normal(kernel, crossing.uv, Side::Left, Side::Left)?;
        // the walls hang on the side their binormals point to: beyond the face is the other
        let beyond = if s < 0.0 { normal } else { normal * -1.0 };
        super::reach::walls_meet_beyond_face(
            kernel,
            surface,
            beyond,
            [*first, *second],
            crossing.point,
            tol_3d,
        )
    }

    /// (not in the fork, solidcraft#31742) Whether the walls across the region `chain` of
    /// offset face `f` pass through each other from every crossing the region ends at: they
    /// leave `f` there on the same side of it, each more than the angle tolerance off its
    /// surface. Both walls hold the crossing on their edges, so the line their planes meet in
    /// runs from it into both. A crossing that does not tell, or none, is not proved.
    ///
    /// # Errors
    ///
    /// Those of [`Self::wall_sides_at`].
    #[allow(clippy::too_many_arguments)] // the crossing routine's state
    fn walls_pass_round_region(
        &self,
        kernel: &Kernel,
        original: &Brep,
        b: &mut Brep,
        f: FaceId,
        crossings: &[Crossing],
        joined: &LoopCuts,
        stretches: &[LoopStretch],
        chain: &[usize],
        tol_3d: f64,
    ) -> Result<bool> {
        let sine = crate::math::det::sin(ANG_TOL_DEG.to_radians());
        let mut passing = false;
        for &ss in chain {
            let Some(place) = joined.crossing(at(stretches, ss)?.start) else {
                // a vertex the two stretches of one loop share, or (solidcraft#19551) the end
                // of a stretch two holes share, where one hole's wall goes on as the other's
                continue;
            };
            let crossing = at(crossings, place)?;
            match self.wall_sides_at(kernel, original, b, f, crossing, tol_3d)? {
                Some([s, t]) if (s > sine && t > sine) || (s < -sine && t < -sine) => {
                    passing = true;
                }
                _ => return Ok(false),
            }
        }
        Ok(passing)
    }

    /// (not in the fork, solidcraft#18374) The side of offset face `f` the walls across each
    /// of the two edge uses `crossing` cuts leave it on there: the wall's binormal at the
    /// crossing (into the wall, square to its edge) along the face's unit normal, positive or
    /// negative. `None` where an edge use has no wall, a wall does not pass the crossing
    /// within `tol_3d`, runs along the face, or leaves it on the other side than another wall
    /// across the same edge use.
    ///
    /// # Errors
    ///
    /// Those of the closest points, binormals and normals.
    fn wall_sides_at(
        &self,
        kernel: &Kernel,
        original: &Brep,
        b: &mut Brep,
        f: FaceId,
        crossing: &Crossing,
        tol_3d: f64,
    ) -> Result<Option<[f64; 2]>> {
        let Ok(normal) = present(b.face(f)?.surface.as_ref(), FACE_NO_SURFACE)?
            .evaluate_normal(kernel, crossing.uv, Side::Left, Side::Left)?
            .unitize()
        else {
            return Ok(None);
        };
        let mut sides = [0.0_f64; 2];
        for (side, &edgeuse) in sides.iter_mut().zip(&crossing.edgeuses) {
            let walls = self.walls_across(original, b, f, edgeuse)?;
            if walls.is_empty() {
                return Ok(None);
            }
            for wall in walls {
                let Some(into) = wall_rise(kernel, b, wall, crossing.point, normal, tol_3d)? else {
                    return Ok(None);
                };
                // every wall across one edge use leaves the face the same way
                if !(into.is_finite() && into != 0.0 && *side * into >= 0.0) {
                    return Ok(None);
                }
                *side = into;
            }
        }
        Ok(Some(sides))
    }

    /// (not in the fork, solidcraft#38858) Whether, at a crossing of the outer loop of offset
    /// face `f` (its edge uses `outer`) with an inner one, the inner loop's wall leaves `f`
    /// within the angle tolerance of its surface: a round `f` meets, whose rail the moved outer
    /// loop crosses. Which side of `f` such a wall is on there ([`Self::wall_sides_at`]) is
    /// rounding only. What it bounds past the outer loop, kept with an underside on `f`'s surface
    /// as a boss is, would thin to nothing along the rail. A tangent wall across the outer loop
    /// (a hole's wall moved out under the round at the foot of a wall) is not asked about, nor a
    /// crossing of two inner loops (a hole's wall under the foot round of a boss), nor a round the outer loop passes only between crossings with walls that rise from `f` (a square
    /// boss's rounded top edge, the outer loop crossing its sides).
    ///
    /// # Errors
    ///
    /// Those of the closest points, binormals and normals.
    #[allow(clippy::too_many_arguments)] // the crossing routine's state
    fn round_at_crossing(
        &self,
        kernel: &Kernel,
        original: &Brep,
        b: &mut Brep,
        f: FaceId,
        crossings: &[Crossing],
        outer: &[EdgeuseId],
        tol_3d: f64,
    ) -> Result<bool> {
        let sine = crate::math::det::sin(ANG_TOL_DEG.to_radians());
        for crossing in crossings {
            let [x, y] = crossing.edgeuses;
            let inner = match (outer.contains(&x), outer.contains(&y)) {
                (true, false) => y,
                (false, true) => x,
                _ => continue,
            };
            let Ok(normal) = present(b.face(f)?.surface.as_ref(), FACE_NO_SURFACE)?
                .evaluate_normal(kernel, crossing.uv, Side::Left, Side::Left)?
                .unitize()
            else {
                continue;
            };
            for wall in self.walls_across(original, b, f, inner)? {
                let into = wall_rise(kernel, b, wall, crossing.point, normal, tol_3d)?;
                if into.is_some_and(|into| into.abs() <= sine) {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// (not in the fork, solidcraft#25317) Drops `orig_e` (and its edge uses) from the kept
    /// edge sets: once an offset edge is split or cut away, its input edge is no longer kept
    /// whole by `restore_kept_edges`.
    pub(super) fn unkeep_original_edge(&mut self, original: &Brep, orig_e: EdgeId) -> Result<()> {
        if self.kept_edges.remove(&orig_e) {
            for u in edge::edgeuses(original, orig_e, None, None)? {
                self.kept_edgeuses.remove(&u);
            }
        }
        Ok(())
    }

    /// (not in the fork, solidcraft#25317) Propagates `edgeuse_to_edgeuses` from `old_edge`
    /// onto `new_edge` after splitting a wall edge in offset B-rep `b`, so every surviving
    /// piece keeps its link to the input edge even after another piece is cut away, and drops
    /// the split input edge from `kept_edges`.
    fn relate_split_wall_edge(
        &mut self,
        original: &Brep,
        b: &Brep,
        old_edge: EdgeId,
        new_edge: EdgeId,
    ) -> Result<()> {
        let old_uses = b.edge(old_edge)?.edgeuses.clone();
        let new_uses = b.edge(new_edge)?.edgeuses.clone();
        for old_u in old_uses {
            let sources = self.edgeuse_to_edgeuses.firsts(old_u);
            if sources.is_empty() {
                continue;
            }
            let old_face = eu::face(b, old_u)?;
            let old_orient = eu::orientation(b, old_u)?;
            let mut matched = None;
            for &new_u in &new_uses {
                if eu::face(b, new_u)? == old_face && eu::orientation(b, new_u)? == old_orient {
                    matched = Some(new_u);
                    break;
                }
            }
            for orig_u in sources {
                if let Some(new_u) = matched {
                    self.edgeuse_to_edgeuses.relate_pair(orig_u, new_u)?;
                }
                if let Some(orig_e) = eu::edge(original, orig_u)? {
                    self.unkeep_original_edge(original, orig_e)?;
                }
            }
        }
        Ok(())
    }

    /// (not in the fork, solidcraft#18301) The vertex of the faces `faces` at `p` (within
    /// `tol_3d`); where there is none, the vertex an edge of theirs through `p` is split at
    /// (a seam or corner edge the cut crosses). `None` where no vertex or edge of the faces
    /// is at `p`: a point inside them (where the other wall's seam or corner crosses the cut).
    ///
    /// # Errors
    ///
    /// Those of the closest points and the split; [`LoopCrossing::Unmerged`] where an edge
    /// through `p` is not split there.
    fn vertex_on(
        &mut self,
        kernel: &mut Kernel,
        original: &Brep,
        b: &mut Brep,
        faces: &[FaceId],
        p: Point3,
        tol_3d: f64,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<Option<VertexId>> {
        for &g in faces {
            for v in face_vertices(b, g)? {
                if b.vertex(v)?.point.distance(p) <= tol_3d {
                    return Ok(Some(v));
                }
            }
        }
        let mut through = false;
        for &g in faces {
            let Some(e) = edge_through(kernel, b, g, p, &[], tol_3d)? else {
                continue;
            };
            let Some(cp) = closest_point(kernel, b, e, p)? else {
                continue;
            };
            through = true;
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
            if let (true, Some(v)) = (output.split, output.vertex) {
                if let Some([old_e, new_e]) = output.edges {
                    self.relate_split_wall_edge(original, b, old_e, new_e)?;
                }
                return Ok(Some(v));
            }
        }
        if through {
            return Err(unresolved(LoopCrossing::Unmerged));
        }
        Ok(None)
    }

    /// (not in the fork, solidcraft#18374) Splits each wall across the edge uses a
    /// crossing of offset face `f` cuts (`walls_across`) at the crossing, where it does not
    /// end there already, so that the stretches either side of the crossing each meet an
    /// edge of their own.
    ///
    /// # Errors
    ///
    /// [`LoopCrossing::Unmerged`] where a wall does not pass the crossing; those of the
    /// closest points and the splits.
    fn split_walls_at_crossings(
        &mut self,
        kernel: &mut Kernel,
        original: &Brep,
        b: &mut Brep,
        f: FaceId,
        crossings: &[Crossing],
        tol_3d: f64,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        for crossing in crossings {
            for &edgeuse in &crossing.edgeuses {
                // the faces of the walls across it; after a split the crossing may lie on
                // either part, so each face's edges are searched
                let mut wall_faces: Vec<FaceId> = Vec::new();
                for wall in self.walls_across(original, b, f, edgeuse)? {
                    for wf in edge::faces(b, wall, None)? {
                        if !wall_faces.contains(&wf) {
                            wall_faces.push(wf);
                        }
                    }
                }
                for wf in wall_faces {
                    let mut through = None;
                    for e in face_edges(b, wf)? {
                        let Some(cp) = closest_point(kernel, b, e, crossing.point)? else {
                            continue;
                        };
                        if !(cp.distance.is_finite() && cp.distance <= tol_3d) {
                            continue;
                        }
                        let ends = [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?];
                        if ends.iter().any(|&v| {
                            vertex_point(b, v).is_ok_and(|p| p.distance(crossing.point) <= tol_3d)
                        }) {
                            // the wall ends at the crossing already
                            through = None;
                            break;
                        }
                        through = Some((e, cp.parameter));
                    }
                    let Some((e, t)) = through else {
                        continue;
                    };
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
                        t,
                        &mut state,
                        notifications.result_curve_ref,
                    )?;
                    if !output.split {
                        return Err(unresolved(LoopCrossing::Unmerged));
                    }
                    if let Some([old_e, new_e]) = output.edges {
                        self.relate_split_wall_edge(original, b, old_e, new_e)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// (not in the fork, solidcraft#18301) Cuts the walls of offset face `f`'s crossing
    /// loops where they pass through each other: the walls across the two loops leave `f`
    /// on one side at its `crossings` (a hole's wall carried up with a moved top, leaving
    /// through the side that narrows as it is carried up), so between two crossings each
    /// runs on through the other, and only their meeting closes the body there.
    ///
    /// Every stretch that does not bound `f` lies on a region its loops wind round the
    /// other way (`floor_loops`), and each such region is a lens of two stretches, one of
    /// each loop, between the same two crossings: outside the one loop and inside the
    /// other. The walls across its two stretches meet along one curve from crossing to
    /// crossing (the intersection of the two faces, ending on both their edges at the
    /// crossings, which `split_walls_at_crossings` made vertices of). Each wall is split
    /// along that curve (`cut_wall`), and its piece bounded by the lens's stretch, the
    /// part beyond the other wall, goes; the stitch joins the two cut edges.
    /// (solidcraft#32075) Where the meeting from one crossing leaves both walls before it
    /// reaches the other (a bore's wall moved through a side: the two meet along lines from
    /// the top to the bottom), the meeting from the other crossing must leave them too,
    /// elsewhere and at no crossing of `f`: each wall is split along both, the part between
    /// them beyond the other wall goes, and the region of the face where the two end, whose
    /// walls are these, is left as cut (`walls_cut_through`). A region that
    /// is the cavity's floor ([`Self::floor_is_cavity`]), or any other shape, is not this
    /// case and is refused as before ([`LoopCrossing::Unmerged`]), a floor under a round the
    /// moved edge crosses (`past_round`, [`Self::round_at_crossing`]) by its own reason.
    ///
    /// # Errors
    ///
    /// [`LoopCrossing::Unmerged`] or [`LoopCrossing::RoundPastEdge`] where the regions or the
    /// walls are not as above; those of the intersection, the splits and the deletions.
    #[allow(clippy::too_many_arguments)] // the crossing routine's state
    fn cut_passing_walls(
        &mut self,
        kernel: &mut Kernel,
        original: &mut Brep,
        b: &mut Brep,
        f: FaceId,
        stretches: &[LoopStretch],
        floor_loops: &[Vec<usize>],
        (crossings, past_round): (&[Crossing], bool),
        tol_3d: f64,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        // every stretch that goes is on one of the regions
        for (ss, stretch) in stretches.iter().enumerate() {
            if !stretch.keep && !floor_loops.iter().any(|chain| chain.contains(&ss)) {
                return Err(unresolved(LoopCrossing::Unmerged));
            }
        }
        if floor_loops.is_empty() {
            return Err(unresolved(LoopCrossing::Unmerged));
        }
        let crossing_at = |node: i64| -> Result<&Crossing> {
            match usize::try_from(node) {
                Ok(i) => present(crossings.get(i), INDEX_PAST_END),
                Err(_) => Err(unresolved(LoopCrossing::Unmerged)),
            }
        };
        for chain in floor_loops {
            // the lens: a run of each loop's stretches (more than one where a loop's vertex
            // lies on it), the two runs meeting at the lens's two crossings, each run on one
            // wall
            let mut runs: Vec<Vec<&LoopStretch>> = Vec::new();
            for &ss in chain {
                let stretch = at(stretches, ss)?;
                match runs.last_mut() {
                    Some(run)
                        if run
                            .last()
                            .is_some_and(|r| r.loop_index == stretch.loop_index) =>
                    {
                        run.push(stretch);
                    }
                    _ => runs.push(vec![stretch]),
                }
            }
            // the chain closes: a last run of the first run's loop continues it
            if runs.len() == 3 {
                let joined = match (runs.first(), runs.last()) {
                    (Some(a), Some(z)) => match (a.first(), z.first()) {
                        (Some(x), Some(y)) => x.loop_index == y.loop_index,
                        _ => false,
                    },
                    _ => false,
                };
                if joined {
                    let mut last = runs.pop().unwrap_or_default();
                    if let Some(first) = runs.first_mut() {
                        last.append(first);
                        *first = last;
                    }
                }
            }
            let [run_s, run_t] = runs.as_slice() else {
                return Err(unresolved(LoopCrossing::Unmerged));
            };
            let (Some(s), Some(s_last), Some(t), Some(t_last)) =
                (run_s.first(), run_s.last(), run_t.first(), run_t.last())
            else {
                return Err(unresolved(LoopCrossing::Unmerged));
            };
            // the two runs between the same two crossings, round the lens
            if s.start < 0
                || s_last.end < 0
                || s.start == s_last.end
                || t.start != s_last.end
                || t_last.end != s.start
            {
                return Err(unresolved(LoopCrossing::Unmerged));
            }
            if self.floor_is_cavity(kernel, original, b, f, stretches, chain)? {
                return Err(unresolved(if past_round {
                    LoopCrossing::RoundPastEdge
                } else {
                    LoopCrossing::Unmerged
                }));
            }
            let (from, to) = (crossing_at(s.start)?.point, crossing_at(s_last.end)?.point);
            // the curves where the walls meet, joined from crossing to crossing (more than
            // one where the meeting passes a seam of a wall's surface, or crosses from one
            // wall to the next at a corner). Each joint and each end at a crossing must hold
            // within the B-rep's tolerance: there the two walls and the face meet in one
            // point, as the body's tolerance requires of a vertex. A meeting that reaches a
            // crossing only within the wider tolerance the crossings were found at is not
            // proved to close the body there (its end and the crossing are found by different
            // solves whose gap then decides the cut's topology), and is refused as before.
            // (solidcraft#18301) The tolerance is the body's the cut is made for, the input's,
            // which its vertices are held to: the offset's own is the approximation tolerance,
            // half of it. A meeting that leaves the moved face almost along it (a hole's wall
            // that touched the rim) ends at it with its error along the face magnified, and
            // still within the body's tolerance
            let fit = original.tolerance().max(b.tolerance());
            // (a NaN distance is never within the fit: a walk that cannot place its end stops
            // there, and the cut refuses at it)
            let near = |p: Point3, q: Point3| {
                matches!(
                    p.distance(q).partial_cmp(&fit),
                    Some(core::cmp::Ordering::Less | core::cmp::Ordering::Equal)
                )
            };
            // (solidcraft#32075) a region whose crossings are the far ends of a meeting walked
            // through from another face: its walls were cut along it there
            if let Some((_, matched)) = self.walls_cut_through.iter_mut().find(|([p, q], _)| {
                (near(*p, from) && near(*q, to)) || (near(*p, to) && near(*q, from))
            }) {
                *matched = true;
                continue;
            }
            let mut walls_s: Vec<(FaceId, Point3)> = Vec::new();
            for &r in run_s {
                let w = self.wall_through(kernel, original, b, f, r, tol_3d)?;
                if walls_s.last().is_none_or(|(last, _)| *last != w) {
                    if walls_s.iter().any(|(seen, _)| *seen == w) {
                        return Err(unresolved(LoopCrossing::Unmerged));
                    }
                    walls_s.push((w, r.mid));
                }
            }
            let mut walls_t: Vec<(FaceId, Point3)> = Vec::new();
            for &r in run_t {
                let w = self.wall_through(kernel, original, b, f, r, tol_3d)?;
                if walls_t.last().is_none_or(|(last, _)| *last != w) {
                    if walls_t.iter().any(|(seen, _)| *seen == w) {
                        return Err(unresolved(LoopCrossing::Unmerged));
                    }
                    walls_t.push((w, r.mid));
                }
            }
            if walls_s.is_empty()
                || walls_t.is_empty()
                || walls_s
                    .iter()
                    .any(|(ws, _)| walls_t.iter().any(|(wt, _)| ws == wt))
            {
                return Err(unresolved(LoopCrossing::Unmerged));
            }
            let mut pool: Vec<(Meeting, usize, usize)> = Vec::new();
            for (si, &(wall_s, _)) in walls_s.iter().enumerate() {
                for (ti, &(wall_t, _)) in walls_t.iter().enumerate() {
                    for curve in
                        intersect_faces_read_only(kernel, b, wall_s, b, wall_t, false)?.curves
                    {
                        let ivl = curve.natural_interval();
                        let ends = [
                            curve.evaluate_point(kernel, ivl.min())?,
                            curve.evaluate_point(kernel, ivl.max())?,
                        ];
                        pool.push((Meeting { curve, ivl, ends }, si, ti));
                    }
                }
            }
            let mut used = vec![false; pool.len()];
            // the walk along the meeting from `start`, over curves not walked yet, to `stop`
            // or, where no curve goes on, to the last curve's end: one way only, never two
            let mut walk = |start: Point3, stop: Option<Point3>| -> Result<(Vec<usize>, Point3)> {
                let mut path: Vec<usize> = Vec::new();
                let mut here = start;
                while path.is_empty() || !stop.is_some_and(|s| near(here, s)) {
                    kernel.check_cancelled(OP)?;
                    let next: Vec<usize> = (0..pool.len())
                        .filter(|&i| {
                            !used.get(i).copied().unwrap_or(true)
                                && pool
                                    .get(i)
                                    .is_some_and(|(m, _, _)| m.ends.iter().any(|&p| near(p, here)))
                        })
                        .collect();
                    let i = match next.as_slice() {
                        [i] => *i,
                        [] if !path.is_empty() => break,
                        _ => return Err(unresolved(LoopCrossing::Unmerged)),
                    };
                    *at_mut(&mut used, i)? = true;
                    let [p0, p1] = at(&pool, i)?.0.ends;
                    here = if p0.distance(here) <= p1.distance(here) {
                        p1
                    } else {
                        p0
                    };
                    path.push(i);
                }
                Ok((path, here))
            };
            let (path, end) = walk(from, Some(to))?;
            let mut paths = vec![path];
            if !near(end, to) {
                // (solidcraft#32075) the meeting leaves both walls before it comes back to `f`:
                // it runs through to another face's crossings (a bore's wall moved through a
                // side meets the side along two lines from the top to the bottom). The meeting
                // from the other crossing must leave them too, elsewhere; each wall is cut
                // along both, and the region between their far ends, on the other face, has
                // its walls cut with them
                let (path, far) = walk(to, None)?;
                if near(far, end)
                    || [end, far]
                        .iter()
                        .any(|&p| crossings.iter().any(|c| near(c.point, p)))
                {
                    return Err(unresolved(LoopCrossing::Unmerged));
                }
                paths.push(path);
                self.walls_cut_through.push(([end, far], false));
            }
            // of each path, the run along the walls that `want` picks: one run or none
            let run_for =
                |path: &[usize], want: &dyn Fn(usize, usize) -> bool| -> Result<Vec<usize>> {
                    let mut indices = Vec::new();
                    let mut started = false;
                    let mut ended = false;
                    for &i in path {
                        let &(_, si, ti) = at(&pool, i)?;
                        if want(si, ti) {
                            if ended {
                                return Err(unresolved(LoopCrossing::Unmerged));
                            }
                            started = true;
                            indices.push(i);
                        } else if started {
                            ended = true;
                        }
                    }
                    Ok(indices)
                };
            let runs_for = |want: &dyn Fn(usize, usize) -> bool| -> Result<Vec<Vec<usize>>> {
                let mut runs = Vec::new();
                for path in &paths {
                    let run = run_for(path, want)?;
                    if !run.is_empty() {
                        runs.push(run);
                    }
                }
                if runs.is_empty() {
                    return Err(unresolved(LoopCrossing::Unmerged));
                }
                Ok(runs)
            };
            let mut cuts_to_make: Vec<(FaceId, Point3, Vec<Vec<usize>>)> = Vec::new();
            for (si, &(wall_s, beyond)) in walls_s.iter().enumerate() {
                cuts_to_make.push((wall_s, beyond, runs_for(&|s, _| s == si)?));
            }
            for (ti, &(wall_t, beyond)) in walls_t.iter().enumerate() {
                cuts_to_make.push((wall_t, beyond, runs_for(&|_, t| t == ti)?));
            }
            for (wall, beyond, runs) in cuts_to_make {
                let mut meetings = Vec::new();
                for run in runs {
                    let mut meeting = Vec::new();
                    for i in run {
                        let (m, _, _) = at(&pool, i)?;
                        meeting.push(Meeting {
                            curve: m.curve.copy(kernel)?,
                            ivl: m.ivl,
                            ends: m.ends,
                        });
                    }
                    meetings.push(meeting);
                }
                self.cut_wall(
                    kernel,
                    original,
                    b,
                    wall,
                    &meetings,
                    beyond,
                    tol_3d,
                    notifications,
                )?;
            }
        }
        Ok(())
    }

    /// (not in the fork, solidcraft#18301) The one offset face across stretch `s` of offset
    /// face `f`'s loops: a face of the walls across its edge use ([`Self::walls_across`])
    /// with an edge through the stretch's middle.
    ///
    /// # Errors
    ///
    /// [`LoopCrossing::Unmerged`] where there is none, or more than one; those of the
    /// closest points.
    fn wall_through(
        &self,
        kernel: &Kernel,
        original: &Brep,
        b: &Brep,
        f: FaceId,
        s: &LoopStretch,
        tol_3d: f64,
    ) -> Result<FaceId> {
        let mut faces: Vec<FaceId> = Vec::new();
        for wall in self.walls_across(original, b, f, s.edgeuse)? {
            for wf in edge::faces(b, wall, None)? {
                if wf != f && !faces.contains(&wf) {
                    faces.push(wf);
                }
            }
        }
        let mut found = None;
        for wf in faces {
            if edge_through(kernel, b, wf, s.mid, &[], tol_3d)?.is_some() {
                if found.is_some() {
                    return Err(unresolved(LoopCrossing::Unmerged));
                }
                found = Some(wf);
            }
        }
        found.ok_or_else(|| unresolved(LoopCrossing::Unmerged))
    }

    /// (not in the fork, solidcraft#18301) Splits offset face `wall` along the curves of
    /// each meeting of `meetings` (solidcraft#32075: more than one where the wall is cut
    /// through), in the order they run (each from its vertex at one end to its vertex at
    /// the other; a point of the curves that is no vertex of the wall is one once the wall's
    /// edge through it, a seam, is split there, and a joint of two curves on neither, where
    /// the other wall's seam crosses the meeting inside this one, is a vertex made there
    /// that the first curve runs to and the next on from) and deletes the pieces past the
    /// wall it meets:
    /// the piece with an edge through `beyond` and those it shares an edge with other than
    /// the cuts (the pieces either side of a seam). The pieces that stay take the wall's
    /// places in the offset's maps; the edge uses of the pieces that go leave the edge use
    /// map.
    ///
    /// # Errors
    ///
    /// [`LoopCrossing::Unmerged`] where the meeting starts or ends on no vertex or edge of
    /// the wall, no one piece holds both ends of a run of curves between two of its
    /// boundary's points, or the cuts leave nothing either side;
    /// those of the splits and the deletion.
    #[allow(clippy::too_many_arguments)] // the crossing routine's state
    fn cut_wall(
        &mut self,
        kernel: &mut Kernel,
        original: &Brep,
        b: &mut Brep,
        wall: FaceId,
        meetings: &[Vec<Meeting>],
        beyond: Point3,
        tol_3d: f64,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        let key_of = notifications.result_key_of;
        let mut pieces = vec![wall];
        let mut cuts: Vec<EdgeId> = Vec::new();
        // (solidcraft#32075) the meetings' curves in one list, each meeting's first marked: a
        // wall cut through along two (a bore's wall moved through a side) has its pieces told
        // apart only once both are cut
        let meeting: Vec<&Meeting> = meetings.iter().flatten().collect();
        let mut opens: Vec<bool> = Vec::new();
        for m in meetings {
            opens.extend((0..m.len()).map(|i| i == 0));
        }
        let opens_at = |i: usize| opens.get(i).copied().unwrap_or(true);
        // each curve's way along its meeting, `true` where it runs from its end to its start:
        // the first from its end away from the second, each next from its end at the last
        let mut reversed: Vec<bool> = Vec::new();
        let mut here: Option<Point3> = None;
        for (i, m) in meeting.iter().enumerate() {
            if opens_at(i) {
                here = None;
            }
            let next = meeting.get(i + 1).filter(|_| !opens_at(i + 1));
            let back = match (here, next) {
                (Some(p), _) => m.ends[1].distance(p) < m.ends[0].distance(p),
                (None, Some(next)) => {
                    let near = |q: Point3| {
                        next.ends
                            .iter()
                            .fold(f64::INFINITY, |d, e| d.min(e.distance(q)))
                    };
                    near(m.ends[0]) < near(m.ends[1])
                }
                (None, None) => false,
            };
            here = Some(if back { m.ends[0] } else { m.ends[1] });
            reversed.push(back);
        }
        // runs of curves from a vertex on the wall's boundary to another, joined at points
        // inside it (where the other wall's seam crosses the meeting): each run is cut in the
        // one piece holding both its ends, from a vertex made at each inner joint, the curves
        // before the last running into the piece and the last closing the cut
        let mut first = 0usize;
        while first < meeting.len() {
            let ends_of = |i: usize| -> Result<[Point3; 2]> {
                let m = at(&meeting, i)?;
                Ok(if *at(&reversed, i)? {
                    [m.ends[1], m.ends[0]]
                } else {
                    m.ends
                })
            };
            let [entry, _] = ends_of(first)?;
            let from = self
                .vertex_on(kernel, original, b, &pieces, entry, tol_3d, notifications)?
                .ok_or_else(|| unresolved(LoopCrossing::Unmerged))?;
            let mut last = first;
            let mut inner: Vec<Point3> = Vec::new();
            let to = loop {
                let [_, exit] = ends_of(last)?;
                if let Some(v) =
                    self.vertex_on(kernel, original, b, &pieces, exit, tol_3d, notifications)?
                {
                    break v;
                }
                inner.push(exit);
                last += 1;
                if last >= meeting.len() || opens_at(last) {
                    return Err(unresolved(LoopCrossing::Unmerged));
                }
            };
            let mut holding = Vec::new();
            for &g in &pieces {
                let vertices = face_vertices(b, g)?;
                if vertices.contains(&from) && vertices.contains(&to) {
                    holding.push(g);
                }
            }
            let [face] = holding.as_slice() else {
                return Err(unresolved(LoopCrossing::Unmerged));
            };
            let face = *face;
            let mut joints = vec![from];
            for &p in &inner {
                let mut stores = NotificationStores {
                    records: &mut *notifications.records,
                    attributes: &mut *notifications.attributes,
                    key_of,
                };
                let (_, v) = NotifyState::from_kernel_stores(&mut stores)
                    .with_kernel_env(kernel, |_, env| {
                        make_vertex_loop(b, face, p, OrientType::Opposite, env)
                    })?;
                joints.push(v);
            }
            joints.push(to);
            for (j, i) in (first..=last).enumerate() {
                let m = at(&meeting, i)?;
                let (start, end) = (*at(&joints, j)?, *at(&joints, j + 1)?);
                let (v0, v1) = if *at(&reversed, i)? {
                    (end, start)
                } else {
                    (start, end)
                };
                let mut made = EdgeInFace::default();
                let mut stores = NotificationStores {
                    records: &mut *notifications.records,
                    attributes: &mut *notifications.attributes,
                    key_of,
                };
                let editing = b.editing_enabled();
                let curve = m.curve.copy(kernel)?;
                // (the edge's tolerance is the gap measured between the curve and its trim, at
                // least the B-rep's: not the crossings' search tolerance)
                let floor = b.tolerance();
                NotifyState::from_kernel_stores(&mut stores).with_kernel_env(
                    kernel,
                    |kernel, env| {
                        make_edge_in_face(
                            kernel,
                            b,
                            editing,
                            Some(face),
                            Some(v0),
                            Some(v1),
                            curve,
                            None,
                            m.ivl,
                            OrientType::Same,
                            floor,
                            &mut made,
                            Some(env),
                        )
                    },
                )?;
                cuts.push(present(made.edge, NO_CUT_EDGE)?);
                if let Some(piece) = made.face {
                    pieces.push(piece);
                }
            }
            first = last + 1;
        }
        // the pieces past the other wall: the one along `beyond`, and those joined to it
        // other than across a cut
        let mut gone: Vec<FaceId> = Vec::new();
        for &g in &pieces {
            if edge_through(kernel, b, g, beyond, &cuts, tol_3d)?.is_some() {
                gone.push(g);
            }
        }
        let mut grew = true;
        while grew {
            grew = false;
            for &g in &pieces {
                if gone.contains(&g) {
                    continue;
                }
                let edges = face_edges(b, g)?;
                let mut joined = false;
                for &h in &gone {
                    if face_edges(b, h)?
                        .iter()
                        .any(|e| !cuts.contains(e) && edges.contains(e))
                    {
                        joined = true;
                    }
                }
                if joined {
                    gone.push(g);
                    grew = true;
                }
            }
        }
        let stays: Vec<FaceId> = pieces
            .iter()
            .copied()
            .filter(|g| !gone.contains(g))
            .collect();
        if gone.is_empty() || stays.is_empty() {
            return Err(unresolved(LoopCrossing::Unmerged));
        }
        // the pieces split off that stay take the wall's attributes and places in the maps
        for &piece in &stays {
            if piece == wall {
                continue;
            }
            let mut stores = NotificationStores {
                records: &mut *notifications.records,
                attributes: &mut *notifications.attributes,
                key_of,
            };
            NotifyState::from_kernel_stores(&mut stores).with_kernel_env(kernel, |_, env| {
                topology::notify(
                    env.records,
                    env.attributes,
                    env.context.as_deref_mut(),
                    NotifyOperation::Copy,
                    key_of(EntityRef::Face(wall)),
                    Some(key_of(EntityRef::Face(piece))),
                    None,
                    None,
                )
            })?;
        }
        self.share_face_places(wall, &stays)?;
        // the edge uses of the pieces that go leave the edge use map (even where the edge
        // itself is shared with a face not in `gone`, `delete_face_with_body_identity`
        // deletes `g`'s edge use on it)
        for &g in &gone {
            for e in face_edges(b, g)? {
                let all_gone = !edge::faces(b, e, None)?.iter().any(|h| !gone.contains(h));
                for u in b.edge(e)?.edgeuses.clone() {
                    if !all_gone && !eu::face(b, u)?.is_some_and(|h| gone.contains(&h)) {
                        continue;
                    }
                    for original_use in self.edgeuse_to_edgeuses.firsts(u) {
                        self.edgeuse_to_edgeuses.remove_pair(original_use, u)?;
                        if let Some(orig_e) = eu::edge(original, original_use)? {
                            self.unkeep_original_edge(original, orig_e)?;
                        }
                    }
                }
            }
        }
        let body = notifications.result_brep;
        for g in gone {
            let mut stores = NotificationStores {
                records: &mut *notifications.records,
                attributes: &mut *notifications.attributes,
                key_of,
            };
            NotifyState::from_kernel_stores(&mut stores).with_kernel_env(
                kernel,
                |kernel, env| {
                    delete_face_with_body_identity(
                        kernel,
                        b,
                        env,
                        g,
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
        Ok(())
    }

    /// (not in the fork, solidcraft#18301) Gives offset faces `to`, the pieces of `from`
    /// that stay, `from`'s places in the face maps; `from` keeps its own only where it is
    /// one of them.
    fn share_face_places(&mut self, from: FaceId, to: &[FaceId]) -> Result<()> {
        let drop_from = !to.contains(&from);
        let new: Vec<FaceId> = to.iter().copied().filter(|&g| g != from).collect();
        for original in self.faceuse_to_faces.firsts(from) {
            if drop_from {
                self.faceuse_to_faces.remove_pair(original, from)?;
            }
            for &g in &new {
                self.faceuse_to_faces.relate_pair(original, g)?;
            }
        }
        for original in self.edge_to_faces.firsts(from) {
            if drop_from {
                self.edge_to_faces.remove_pair(original, from)?;
            }
            for &g in &new {
                self.edge_to_faces.relate_pair(original, g)?;
            }
        }
        for original in self.vertex_to_faces.firsts(from) {
            if drop_from {
                self.vertex_to_faces.remove_pair(original, from)?;
            }
            for &g in &new {
                self.vertex_to_faces.relate_pair(original, g)?;
            }
        }
        for blended in self.blend_to_faces.seconds(from) {
            if drop_from {
                self.blend_to_faces.remove_pair(from, blended)?;
            }
            for &g in &new {
                self.blend_to_faces.relate_pair(g, blended)?;
            }
        }
        for blend in self.blend_to_faces.firsts(from) {
            if drop_from {
                self.blend_to_faces.remove_pair(blend, from)?;
            }
            for &g in &new {
                self.blend_to_faces.relate_pair(blend, g)?;
            }
        }
        Ok(())
    }

    /// `sm_OutwardOfBody` (fork 1b016ca): the sign (`+1` or `-1`) that turns
    /// `surface_normal`, the normal of offset face `offset_face` at `at`, to the body's
    /// outward normal at the face it was offset or copied from (the normal of that face's
    /// face use the offset was built from, which points into the region it bounds: out
    /// of the body where that is void); `None` (unknown) for a face with no face of the
    /// body behind it (caps, walls built along edges), or where the body's face is not
    /// found within twice the wall or has no normal.
    fn outward_of_body(
        &self,
        kernel: &Kernel,
        original: &mut Brep,
        offset_face: FaceId,
        at: Point3,
        surface_normal: Vec3,
        wall: f64,
    ) -> Result<Option<f64>> {
        let Some(&fu) = self.faceuse_to_faces.firsts(offset_face).first() else {
            return Ok(None);
        };
        let orig = present(
            original.faceuse(fu)?.face,
            "a face use of the body has no face, though the kernel links every face use to \
             its face",
        )?;
        let Some(shell) = original.faceuse(fu)?.shell else {
            return Ok(None);
        };
        let Some(region) = original.shell(shell)?.region else {
            return Ok(None);
        };
        // the body as the caller gave it
        let Some(surface) = face::surface(original, orig)? else {
            return Err(SolidError::offset(
                OP,
                OffsetFailure::FaceHasNoSurface { face: orig },
            ));
        };
        let surface = surface.clone_for_evaluation()?;
        let domain = surface.natural_uv_domain_with_nurb(kernel)?;
        let solutions = live_owned_surface_global_point_solve(
            kernel,
            &surface,
            original,
            orig,
            &domain,
            SolverOperation::Minimize,
            at,
            2.0 * wall,
            SolutionRequested::Single,
        )?;
        let Some(first) = solutions.first() else {
            return Ok(None);
        };
        let uv = Point2::new(first.param(0)?, first.param(1)?);
        let Ok(mut normal) = surface
            .evaluate_normal(kernel, uv, Side::Left, Side::Left)?
            .unitize()
        else {
            return Ok(None);
        };
        // the face use's normal points into the region it bounds: out of the body where
        // that is void
        if eu::faceuse_orientation(original, fu)? != OrientType::Same {
            normal *= -1.0;
        }
        if original.region(region)?.is_void() == 0 {
            normal *= -1.0;
        }
        Ok(Some(if normal.dot(surface_normal) >= 0.0 {
            1.0
        } else {
            -1.0
        }))
    }

    /// (not in the fork, solidcore#3329) Whether the region of an offset face that the
    /// stretches `chain` wind round the other way lies under an opening: one of its
    /// stretches is the offset of an edge of a face the shell opens. Such a stretch does
    /// not move with the wall across it (there is none: the opening), so the loop it is on
    /// can run past the other loop's moved side with the cavity reaching through between
    /// them (fork 1b016ca's floor). Where every stretch bounds an offset wall, the loops
    /// cross because those walls pass through each other (the merge cuts them where they
    /// do), and the region they wind round the other way lies within one of the walls: not
    /// cavity. [`Self::floor_is_cavity`]'s point just off such a region can miss the wall
    /// it lies within, whose face ends at the region's own level (a concave round's offset
    /// running past the moved outer wall below it, solidcore#3329), and the region was kept
    /// as a fold-back sliver of floor. Such a region is dropped and the walls across it
    /// carried on until they meet ([`Self::extend_walls_across`]).
    ///
    /// # Errors
    ///
    /// Those of the topology queries.
    fn under_an_opening(
        &self,
        original: &Brep,
        b: &Brep,
        stretches: &[LoopStretch],
        chain: &[usize],
    ) -> Result<bool> {
        let open = self.shell_faces();
        for &ss in chain {
            let edgeuse = at(stretches, ss)?.edgeuse;
            for offset_use in [Some(edgeuse), eu::mate(b, edgeuse)?].into_iter().flatten() {
                for source in self.edgeuse_to_edgeuses.firsts(offset_use) {
                    let Some(e) = eu::edge(original, source)? else {
                        continue;
                    };
                    for across in edge::edgeuses(original, e, None, None)? {
                        if eu::face(original, across)?.is_some_and(|g| open.contains(&g)) {
                            return Ok(true);
                        }
                    }
                }
            }
        }
        Ok(false)
    }

    /// The original edge uses that lead to offset edge use `old` or its mate also lead to the uses
    /// of `new_edge` on the same side.
    pub(super) fn relate_new_edge(
        &mut self,
        b: &Brep,
        new_edge: EdgeId,
        old: EdgeuseId,
    ) -> Result<()> {
        let new_eus = b.edge(new_edge)?.edgeuses.clone();
        for old in [Some(old), eu::mate(b, old)?] {
            let old = present(old, EU_NO_MATE)?;
            let old_orientation =
                eu::faceuse_orientation(b, present(eu::faceuse(b, old)?, EU_NO_FU)?)?;
            let originals = self.edgeuse_to_edgeuses.firsts(old);
            for &new_eu in &new_eus {
                let new_fu = present(eu::faceuse(b, new_eu)?, EU_NO_FU)?;
                if eu::faceuse_orientation(b, new_fu)? != old_orientation {
                    continue;
                }
                for &original in &originals {
                    self.edgeuse_to_edgeuses.relate_pair(original, new_eu)?;
                }
            }
        }
        Ok(())
    }

    /// (not in the fork, solidcraft#39735) The inside edge of the original whose faces' insets
    /// part ([`Self::find_parted_edges`]) and the rail of the round that closes it, where a
    /// stretch of `chain` is that rail. The rail stays level with the edge, so what winds round
    /// the other way beside it is where the moved wall across the face has passed it: the face
    /// is gone there, and that wall ends on the round.
    ///
    /// # Errors
    ///
    /// Those of the topology queries.
    fn parted_rail(
        &self,
        original: &Brep,
        b: &Brep,
        stretches: &[LoopStretch],
        chain: &[usize],
    ) -> Result<Option<(EdgeId, EdgeId)>> {
        for &ss in chain {
            let edgeuse = at(stretches, ss)?.edgeuse;
            if let Some(e) = self.parted_edge_of(original, b, edgeuse)? {
                return Ok(Some((e, edge_of(b, edgeuse)?)));
            }
        }
        Ok(None)
    }

    /// (not in the fork, solidcraft#39735) The parted edge of the original
    /// ([`Self::find_parted_edges`]) whose offset on this face edge use `edgeuse` is.
    ///
    /// # Errors
    ///
    /// Those of the topology queries.
    fn parted_edge_of(
        &self,
        original: &Brep,
        b: &Brep,
        edgeuse: EdgeuseId,
    ) -> Result<Option<EdgeId>> {
        if self.parted_edges.is_empty() {
            return Ok(None);
        }
        for offset_use in [Some(edgeuse), eu::mate(b, edgeuse)?].into_iter().flatten() {
            for source in self.edgeuse_to_edgeuses.firsts(offset_use) {
                if let Some(e) = eu::edge(original, source)? {
                    if self.parted_edges.contains(&e) {
                        return Ok(Some(e));
                    }
                }
            }
        }
        Ok(None)
    }

    /// (not in the fork, solidcore#3329) Carries each wall across a region of offset face
    /// `f` that its loops wind round the other way and that lies within a wall
    /// ([`Self::under_an_opening`] false) on past the region: on a copy of the wall's
    /// surface, a strip beyond the stretch of the wall's edge that bounds the region, as
    /// wide as the offset's wall. Where every stretch bounds an offset wall, the walls
    /// end on the region's edges and do not meet; carried on, they pass through each
    /// other above the region and the merge cuts them there (the strip is related to its
    /// wall, which it continues, so the two are not intersected). What lies past the cut
    /// is within the wall of the original and goes with the excess faces.
    ///
    /// # Errors
    ///
    /// Those of the evaluations, point solves and face construction.
    #[allow(clippy::too_many_arguments)] // the crossing routine's state
    fn extend_walls_across(
        &mut self,
        kernel: &mut Kernel,
        original: &mut Brep,
        b: &mut Brep,
        f: FaceId,
        stretches: &[LoopStretch],
        chain: &[usize],
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        let reach = self.offset_distance().abs();
        let past = self.walls_past_deep_corners(kernel, original, f)?;
        let tol_3d = self.approximation_tol_3d().max(b.tolerance()) * 10.0;
        let round = self.parted_rail(original, b, stretches, chain)?;
        for &ss in chain {
            let stretch = at(stretches, ss)?;
            let (from, to) = {
                let curve = edge_curve(b, edge_of(b, stretch.edgeuse)?)?;
                (
                    curve.evaluate_point(kernel, stretch.lo)?,
                    curve.evaluate_point(kernel, stretch.hi)?,
                )
            };
            for wall in self.walls_across(original, b, f, stretch.edgeuse)? {
                let Some((lo, hi)) =
                    stretch_on_wall(kernel, b, wall, from, stretch.mid, to, tol_3d)?
                else {
                    continue;
                };
                // (solidcraft#39735) beside a round, the walls that come from the other side of
                // `f` end on it; those on its own side hold its ends already
                if let Some((edge, rail)) = round {
                    let outward = match nearest_on(kernel, original, edge, stretch.mid)? {
                        Some(on) => nearest_on(kernel, b, rail, on)?.map(|foot| on - foot),
                        None => None,
                    };
                    let rise = match outward {
                        Some(n) => wall_rise(kernel, b, wall, stretch.mid, n, tol_3d)?,
                        None => None,
                    };
                    if !rise.is_some_and(|rise| rise < 0.0) {
                        continue;
                    }
                }
                for wf in edge::faces(b, wall, None)? {
                    let mut reach = reach;
                    for faceuse in self.faceuse_to_faces.firsts(wf) {
                        let source = original.faceuse(faceuse)?.face;
                        for &(_, needed) in past.iter().filter(|&&(w, _)| Some(w) == source) {
                            reach = reach.max(needed);
                        }
                    }
                    // a strip that cannot be made leaves the walls apart, which the
                    // shell's gate refuses; a defect is passed on
                    let strip = strip_result(self.wall_strip(
                        kernel,
                        b,
                        wf,
                        wall,
                        lo,
                        hi,
                        reach,
                        round.is_some(),
                        notifications,
                    ))?
                    .flatten();
                    if let Some(strip) = strip {
                        for original_use in self.faceuse_to_faces.firsts(wf) {
                            self.faceuse_to_faces.relate_pair(original_use, strip)?;
                        }
                        self.wall_extensions.push((wf, strip));
                    }
                }
            }
        }
        Ok(())
    }

    /// (solidcraft#41122) The walls of the body that a corner of a deeper pocket passes beside
    /// the floor offset face `f` was made from, each with the reach its strip needs to cut that
    /// corner all the way down ([`super::reach::walls_past_deep_corners`]). None in a local
    /// operation or an outward offset.
    ///
    /// # Errors
    ///
    /// Those of [`super::reach::walls_past_deep_corners`].
    fn walls_past_deep_corners(
        &self,
        kernel: &Kernel,
        original: &mut Brep,
        f: FaceId,
    ) -> Result<Vec<(FaceId, f64)>> {
        let mut past = Vec::new();
        if !self.inset() || self.operation() == OffsetOperation::LocalOperation {
            return Ok(past);
        }
        let tangent_sine = crate::math::det::sin(self.tangency_tol_degrees().to_radians().abs());
        for faceuse in self.faceuse_to_faces.firsts(f) {
            let Some(floor) = original.faceuse(faceuse)?.face else {
                continue;
            };
            past.extend(super::reach::walls_past_deep_corners(
                kernel,
                original,
                floor,
                faceuse,
                self.offset_distance().abs(),
                self.shell_faces(),
                tangent_sine,
            )?);
        }
        Ok(past)
    }

    /// (not in the fork, solidcore#3329) The strip that carries wall face `wf` on past
    /// `[lo, hi]` of its edge `wall`, `reach` wide, on a copy of its surface: in UV, the
    /// edge use's trim curve over `[lo, hi]`, the same moved off the face by the UV step
    /// that measures `reach` on the surface at the middle, and the two lines between their
    /// ends. `None` where the face has no edge use of `wall` or the step is not found.
    #[allow(clippy::too_many_arguments)] // the crossing routine's state
    fn wall_strip(
        &mut self,
        kernel: &mut Kernel,
        b: &mut Brep,
        wf: FaceId,
        wall: EdgeId,
        lo: f64,
        hi: f64,
        reach: f64,
        onto_round: bool,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<Option<FaceId>> {
        let mut fu = present(face::upward_faceuse(b, wf)?, FACE_NO_FACEUSE)?;
        if eu::faceuse_orientation(b, fu)? != OrientType::Same {
            fu = present(eu::faceuse_mate(b, fu)?, FU_NO_MATE)?;
        }
        let Some(edgeuse) = b
            .edge(wall)?
            .edgeuses
            .iter()
            .copied()
            .find(|&u| eu::faceuse(b, u).ok().flatten() == Some(fu))
        else {
            return Ok(None);
        };
        eu3::get_or_create_uv_trim_curve(kernel, b, edgeuse, false, false, true)?.status?;
        let uv = present(eu::uv_trim_curve(b, edgeuse)?.0.cloned(), EU_NO_UV)?;
        // a strip onto a round is cut by the walls at the round's ends, which it has to reach:
        // it starts and ends as far past the stretch as it is wide, where its edge goes on
        let (lo, hi) = if onto_round {
            let plane = matches!(
                b.face(wf)?.surface.as_ref().map(Surface::kind),
                Some(SurfaceKind::Plane(_))
            );
            let curve = edge_curve(b, wall)?;
            let run = curve
                .evaluate_point(kernel, lo)?
                .distance(curve.evaluate_point(kernel, 0.5 * (lo + hi))?);
            let past = 0.5 * (hi - lo) * reach / run;
            if !(plane && past.is_finite()) {
                return Ok(None);
            }
            let whole = b.edge(wall)?.interval;
            ((lo - past).max(whole.min()), (hi + past).min(whole.max()))
        } else {
            (lo, hi)
        };
        let same = eu::orientation(b, edgeuse)? == OrientType::Same;
        // the wall's surface carried on past its sides, its parameters kept (a bounded
        // surface can end where the wall does)
        let surface = super::reach::extended_by_margin(
            kernel,
            present(b.face(wf)?.surface.as_ref(), FACE_NO_SURFACE)?,
            2.0 * reach,
            &[],
        )?;
        let uv_at = |t: f64| -> Result<Point2> {
            let p = uv.evaluate_point(kernel, t)?;
            Ok(Point2::new(p.x, p.y))
        };
        // the edge use runs from `a` to `z` with the face on its left; the strip lies on
        // its right
        let (a, z) = if same { (lo, hi) } else { (hi, lo) };
        let mid = 0.5 * (lo + hi);
        let dt = 1.0e-3 * (hi - lo);
        let m = uv_at(mid)?;
        let ahead = uv_at(if same { mid + dt } else { mid - dt })?;
        let behind = uv_at(if same { mid - dt } else { mid + dt })?;
        let (du, dv) = (ahead.x - behind.x, ahead.y - behind.y);
        let len = (du * du + dv * dv).sqrt();
        if !(len.is_finite() && len > 0.0) {
            return Ok(None);
        }
        // right of the direction of travel
        let (nu, nv) = (dv / len, -du / len);
        let start = uv_at(a)?;
        let end = uv_at(z)?;
        let mut along = uv.copy(kernel)?;
        along.trim(
            kernel,
            &mut Extent1d::from_min_max(lo, hi),
            TrimMode::Notify,
        )?;
        // Cap the UV step to `surface`'s actual extended natural domain so the lifted
        // strip edges never exit the surface's evaluation domain (for example on a small-
        // radius cylinder whose circumferential extension stops before a full turn), where
        // out-of-bounds clamping would stall curve approximation into a kinked spline.
        let mut along_uv = crate::geom::extent2d::Extent2d::from_point(start);
        along_uv.add_point(m);
        along_uv.add_point(end);
        let box_req = crate::nurbs::b_spline_curve::p2::BoundingBoxRequest {
            normal: true,
            ..Default::default()
        };
        if let Some(trim_box) = along
            .calculate_bounding_box(kernel, &along.natural_interval(), box_req, true)?
            .normal
        {
            let tb = crate::geom::extent2d::Extent2d::from_extent3d(&trim_box);
            along_uv.add_point(tb.min());
            along_uv.add_point(tb.max());
        }
        let nat = surface.natural_uv_domain_with_nurb(kernel)?;
        let Some(max_step) = capped_strip_step(&along_uv, &nat, nu, nv) else {
            return Ok(None);
        };
        let p = surface.evaluate_point(kernel, m)?;
        let h = (1.0e-6 * (1.0 + m.x.abs().max(m.y.abs()))).min(0.5 * max_step);
        let q = surface.evaluate_point(kernel, Point2::new(m.x + h * nu, m.y + h * nv))?;
        let per_uv = p.distance(q) / h;
        if !(per_uv.is_finite() && per_uv > 0.0) {
            return Ok(None);
        }
        let raw_step = reach / per_uv;
        if !(raw_step.is_finite() && raw_step > 0.0) {
            return Ok(None);
        }
        let step = raw_step.min(max_step);
        let (su, sv) = (nu * step, nv * step);
        let lift = |p: Point2| Point3::new(p.x + su, p.y + sv, 0.0);
        let flat = |p: Point2| Point3::new(p.x, p.y, 0.0);

        let (beyond, out_start, out_end) = if onto_round {
            // level with the edge's own curve (a plane's parameters are lengths, all one scale)
            let right = if same { step } else { -step };
            let beyond = offset_in_plane(kernel, &along, right, 1.0e-3 * step)?;
            let ivl = beyond.natural_interval();
            let ends = [ivl.min(), ivl.max()].map(|t| beyond.evaluate_point(kernel, t));
            let [lo_end, hi_end] = ends;
            let (lo_end, hi_end) = (lo_end?, hi_end?);
            let (out, back) = if same {
                (lo_end, hi_end)
            } else {
                (hi_end, lo_end)
            };
            (beyond, out, back)
        } else {
            let mut beyond = along.copy(kernel)?;
            beyond.transform(
                kernel,
                &crate::geom::axis2_placement::Axis2Placement::new(
                    Point3::new(su, sv, 0.0),
                    Vec3::new(1.0, 0.0, 0.0),
                    Vec3::new(0.0, 1.0, 0.0),
                ),
                None,
            )?;
            (beyond, lift(start), lift(end))
        };
        let mut beyond = beyond;
        let mut along_3d = edge_curve(b, wall)?.copy(kernel)?;
        along_3d.trim(
            kernel,
            &mut Extent1d::from_min_max(lo, hi),
            TrimMode::Notify,
        )?;
        let mut rail_out = Curve::from(BSplineCurve::create_line_segment(
            2,
            flat(start),
            out_start,
        )?);
        let mut rail_back = Curve::from(BSplineCurve::create_line_segment(2, out_end, flat(end))?);
        let (back, on) = if same {
            (OrientType::Opposite, OrientType::Same)
        } else {
            (OrientType::Same, OrientType::Opposite)
        };
        let mut uv_domain = b.face(wf)?.uv_domain;
        for p in [start, end, along_uv.min(), along_uv.max()] {
            let shifted = Point2::new(
                (p.x + su).max(nat.min().x).min(nat.max().x),
                (p.y + sv).max(nat.min().y).min(nat.max().y),
            );
            uv_domain.add_point(shifted);
        }
        if onto_round {
            for p in [out_start, out_end] {
                uv_domain.add_point(Point2::new(p.x, p.y));
            }
        }
        // the new sides on the surface (the stretch keeps its edge's curve)
        let tol = self.approximation_tol_3d();
        let mut lifted = Vec::new();
        for c in [&mut rail_out, &mut beyond, &mut rail_back] {
            c.convert_to_2d(kernel)?;
            let ivl = c.natural_interval();
            let on = surface
                .lift_curve(
                    kernel,
                    &uv_domain,
                    &c.clone_for_evaluation()?,
                    &ivl,
                    tol,
                    false,
                )?
                .curve;
            lifted.push(Some(on));
        }
        let mut curves_3d = vec![Some(along_3d)];
        curves_3d.extend(lifted);
        // the edge's stretch run back (z to a), out at a, beyond (a to z), back at z
        let input = FaceCurvesInput {
            loops: vec![4],
            curves_3d: Some(curves_3d),
            uv_curves: Some(vec![along, rail_out, beyond, rail_back]),
            orientations: vec![back, OrientType::Same, on, OrientType::Same],
            loop_points: Vec::new(),
        };
        let region = b.infinite_region();
        let key_of = notifications.result_key_of;
        let mut stores = NotificationStores {
            records: &mut *notifications.records,
            attributes: &mut *notifications.attributes,
            key_of,
        };
        let made = make_face_with_curves_with_kernel_context(
            kernel,
            b,
            region,
            input,
            surface,
            &uv_domain,
            OrientType::Same,
            None,
            &|face| key_of(EntityRef::Face(face)),
            &mut stores,
        )?;
        Ok(made.face)
    }

    /// `sm_FloorIsCavity` (fork 1b016ca): whether the region of offset face `f` that the
    /// stretches `chain` wind round the other way is the cavity's face, reversed. The
    /// cavity would lie on the side of the region the face's own cavity side is not, so
    /// the point just beyond the region on that side must be cavity by the offset's own
    /// rule: inside the body, and on the cavity side of every other offset face whose
    /// wall it lies within (its foot on that face is inside the face, less than the wall
    /// from it). A face's cavity side is opposite the body's outward normal at the face
    /// it was offset from ([`Self::outward_of_body`]). (not in the fork, solidcraft#18252)
    /// In a local operation a face that keeps its surface has no wall
    /// ([`Self::offset_face_keeps_surface`]) and is not asked.
    fn floor_is_cavity(
        &self,
        kernel: &Kernel,
        original: &mut Brep,
        b: &mut Brep,
        f: FaceId,
        stretches: &[LoopStretch],
        chain: &[usize],
    ) -> Result<bool> {
        let wall = self.offset_distance();
        let surface = present(face::surface(b, f)?, FACE_NO_SURFACE)?.clone_for_evaluation()?;
        // a point of the region: the middle of its stretches' middles, on the surface
        let mut mid = Point3::new(0.0, 0.0, 0.0);
        for &ss in chain {
            mid += at(stretches, ss)?.mid - Point3::new(0.0, 0.0, 0.0);
        }
        #[allow(clippy::cast_precision_loss)] // a loop's stretch count
        let count = chain.len() as f64;
        mid = Point3::new(0.0, 0.0, 0.0) + (mid - Point3::new(0.0, 0.0, 0.0)) * (1.0 / count);
        let domain = surface.natural_uv_domain_with_nurb(kernel)?;
        let solutions = live_owned_surface_global_point_solve(
            kernel,
            &surface,
            b,
            f,
            &domain,
            SolverOperation::Minimize,
            mid,
            wall,
            SolutionRequested::Single,
        )?;
        let Some(first) = solutions.first() else {
            return Ok(false);
        };
        let uv = Point2::new(first.param(0)?, first.param(1)?);
        let p = surface.evaluate_point(kernel, uv)?;
        let Ok(n) = surface
            .evaluate_normal(kernel, uv, Side::Left, Side::Left)?
            .unitize()
        else {
            return Ok(false);
        };
        let Some(sign) = self.outward_of_body(kernel, original, f, p, n, wall)? else {
            return Ok(false);
        };
        // the face's cavity side is against the body's outward normal; the region's the
        // other one
        let step = 1.0e-3 * wall;
        let q = p + n * (sign * step);
        let zone = brep_zone_tol_3d(kernel, original, SmallTopoType::NormalSize);
        let classified =
            BrepQuery::of_brep(original).point_3d_classify(kernel, original, q, zone, true)?;
        let in_body = classified.point_class() == PointClassType::Region
            && match classified.object() {
                Some(EntityRef::Region(r)) => original.region(r)?.is_void() == 0,
                _ => false,
            };
        if !in_body {
            return Ok(false);
        }
        for other in bp1::faces(b, None)? {
            if other == f {
                continue;
            }
            // (not in the fork, solidcraft#18252) in a local operation a face that keeps its
            // surface is offset by nothing: it has no wall for the point to lie within, and
            // which side of it the point is on says nothing about the cavity (two pins whose
            // feet the drafted side now runs inside: each pin's underside is cavity, though
            // the point under it is outside the other pin's wall, nearer than `wall`)
            if self.offset_face_keeps_surface(original, other)? {
                continue;
            }
            let (other_surface, other_domain) = {
                let record = b.face(other)?;
                let Some(os) = record.surface.as_ref() else {
                    continue;
                };
                (os.clone_for_evaluation()?, record.uv_domain)
            };
            let solutions = live_owned_surface_global_point_solve(
                kernel,
                &other_surface,
                b,
                other,
                &other_domain,
                SolverOperation::Minimize,
                q,
                wall,
                SolutionRequested::Single,
            )?;
            let Some(first) = solutions.first() else {
                continue;
            };
            if first.solution_value.partial_cmp(&wall) != Some(core::cmp::Ordering::Less) {
                continue;
            }
            let other_uv = Point2::new(first.param(0)?, first.param(1)?);
            // its foot inside the face
            let loops = face::loops(b, other, false, None)?;
            let mut inside = !loops.is_empty();
            let other_zone = zone_tol_3d(kernel, &other_surface)?;
            for (ll, &l) in loops.iter().enumerate() {
                if !inside {
                    break;
                }
                let found =
                    contains_uv_point(kernel, b, l, None, other_uv, other_zone)?.containment;
                let wanted = if ll == 0 {
                    PointContainment::Inside
                } else {
                    PointContainment::Outside
                };
                if found != wanted {
                    inside = false;
                }
            }
            if !inside {
                continue;
            }
            let on = other_surface.evaluate_point(kernel, other_uv)?;
            let Ok(other_normal) = other_surface
                .evaluate_normal(kernel, other_uv, Side::Left, Side::Left)?
                .unitize()
            else {
                continue;
            };
            let Some(other_sign) =
                self.outward_of_body(kernel, original, other, on, other_normal, wall)?
            else {
                continue;
            };
            // the cavity side is against the outward normal
            if (q - on).dot(other_normal * other_sign) >= 0.0 {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// Largest positive UV step along `(nu, nv)` for which shifting `along_uv` by `(nu * step, nv * step)`
/// stays inside `nat` after accounting for floating-point rounding at each finite domain bound.
/// Returns `None` when the direction is non-finite or no positive step fits inside `nat`.
fn capped_strip_step(
    along_uv: &crate::geom::extent2d::Extent2d,
    nat: &crate::geom::extent2d::Extent2d,
    nu: f64,
    nv: f64,
) -> Option<f64> {
    if !(nu.is_finite() && nv.is_finite() && (nu != 0.0 || nv != 0.0)) {
        return None;
    }
    let eps = crate::nurbs::math::gamma(8);
    let pad = |bound: f64, coord: f64| eps * (1.0 + bound.abs().max(coord.abs()));
    let mut max_step = f64::INFINITY;
    if nu > 0.0 {
        let hi = nat.max().x - pad(nat.max().x, along_uv.max().x);
        max_step = max_step.min((hi - along_uv.max().x) / nu);
    } else if nu < 0.0 {
        let lo = nat.min().x + pad(nat.min().x, along_uv.min().x);
        max_step = max_step.min((along_uv.min().x - lo) / (-nu));
    }
    if nv > 0.0 {
        let hi = nat.max().y - pad(nat.max().y, along_uv.max().y);
        max_step = max_step.min((hi - along_uv.max().y) / nv);
    } else if nv < 0.0 {
        let lo = nat.min().y + pad(nat.min().y, along_uv.min().y);
        max_step = max_step.min((along_uv.min().y - lo) / (-nv));
    }
    (max_step > 0.0).then_some(max_step)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #34749 review: a bridge check (`failed` = true) exempts a contact only at a joint where
    /// the other edge ends. An edge that ends at the joint is clear of the bridge; an edge that
    /// runs on through the joint crosses it there, and one lying along the bridge from one
    /// joint to the other overlaps it: both refuse the bridge. On the old check both were
    /// exempt, the first as the contact nearest the joint, the second as an overlap whose two
    /// ends each lay at a joint.
    #[test]
    fn a_bridge_is_exempt_only_where_another_edge_ends_at_its_joint() {
        let kernel = Kernel::default();
        let line =
            |a: Point3, b: Point3| Curve::from(BSplineCurve::create_line_segment(3, a, b).unwrap());
        let (p0, p1) = (Point3::new(0.0, 0.0, 0.0), Point3::new(10.0, 0.0, 0.0));
        let bridge = line(p0, p1);
        let bi = bridge.natural_interval();
        let (tol, sine) = (1e-4, 0.01);
        let crosses = |other: &Curve, joints: &[Point3]| {
            let oi = other.natural_interval();
            curves_cross(
                &kernel,
                (&bridge, &bi, tol),
                (other, &oi, tol),
                joints,
                tol,
                sine,
                true,
            )
            .unwrap()
        };
        // the kinds of contact the solver finds, so a failed search (which a bridge check
        // takes as a crossing) cannot pass for one (#34749 review)
        let kinds = |other: &Curve| -> Vec<SolutionType> {
            let oi = other.natural_interval();
            bridge
                .global_curve_intersect(
                    &kernel,
                    &bi,
                    other,
                    &oi,
                    tol,
                    &CurveIntersectOptions::<NoObject>::default(),
                )
                .unwrap()
                .as_slice()
                .iter()
                .map(|s| s.solution_type)
                .collect()
        };
        let ends_there = line(p0, Point3::new(0.0, 5.0, 0.0));
        assert!(
            !crosses(&ends_there, &[p0, p1]),
            "an edge that ends at the joint is clear"
        );
        let runs_through = line(Point3::new(0.0, -5.0, 0.0), Point3::new(0.0, 5.0, 0.0));
        assert_eq!(
            kinds(&runs_through),
            [SolutionType::SingleValue],
            "one point contact"
        );
        assert!(
            crosses(&runs_through, &[p0, p1]),
            "an edge running on through the joint crosses"
        );
        let along = line(p0, p1);
        assert!(
            kinds(&along)
                .iter()
                .any(|k| *k != SolutionType::SingleValue),
            "an overlap is found"
        );
        assert!(
            crosses(&along, &[p0, p1]),
            "an edge along the whole bridge overlaps it"
        );
    }

    /// #35649 review: a bridge that crosses another edge at a shallow angle, away from their
    /// joints, crosses it. An edge from (0, -0.05) to (10, 0.05) runs through the bridge
    /// (0, 0) to (10, 0) at its middle, 0.57 degrees apart, under the angle (1 degree here) from
    /// which the loop scan takes a contact for a crossing: the scan still passes it, a bridge
    /// check, which asks no angle (a sine of zero), does not. Before, both read the angle and the
    /// bridge was installed.
    #[test]
    fn a_bridge_that_crosses_another_edge_at_a_shallow_angle_is_not_clear() {
        let kernel = Kernel::default();
        let line =
            |a: Point3, b: Point3| Curve::from(BSplineCurve::create_line_segment(3, a, b).unwrap());
        let (p0, p1) = (Point3::new(0.0, 0.0, 0.0), Point3::new(10.0, 0.0, 0.0));
        let bridge = line(p0, p1);
        let bi = bridge.natural_interval();
        let shallow = line(Point3::new(0.0, -0.05, 0.0), Point3::new(10.0, 0.05, 0.0));
        let oi = shallow.natural_interval();
        let tol = 1e-5;
        let sine = crate::math::det::sin(1.0_f64.to_radians());
        let crosses = |as_bridge: bool| {
            curves_cross(
                &kernel,
                (&bridge, &bi, tol),
                (&shallow, &oi, tol),
                &[p0, p1],
                tol,
                if as_bridge { 0.0 } else { sine },
                as_bridge,
            )
            .unwrap()
        };
        assert!(crosses(true), "a bridge is not clear of an edge it crosses");
        assert!(!crosses(false), "the loop scan keeps its angle");
    }

    /// #34749 review: a bridge counts a touch as a contact. The bridge (0, 0) to (10, 0) and the
    /// quadratic arc with control points (0, 2), (5, -2) and (10, 2) touch at (5, 0), where the
    /// arc's tangent (10, 0) is parallel to the bridge: with the zero sine of a bridge the touch
    /// refuses it, where the angle test passed over it (a cross product of 0 is not above 0).
    #[test]
    fn a_bridge_that_touches_an_edge_with_parallel_tangents_is_not_clear() {
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::{CPoint, NOW};

        let kernel = Kernel::default();
        let (p0, p1) = (Point3::new(0.0, 0.0, 0.0), Point3::new(10.0, 0.0, 0.0));
        let bridge = Curve::from(BSplineCurve::create_line_segment(3, p0, p1).unwrap());
        let bi = bridge.natural_interval();
        let pw = [[0.0, 2.0], [5.0, -2.0], [10.0, 2.0]]
            .iter()
            .map(|&[x, y]| CPoint::new(x, y, 0.0, NOW))
            .collect();
        let arc = Curve::from(BSplineCurve::from_nurb(
            NurbCurve::new(pw, 2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).unwrap(),
            3,
            false,
        ));
        let ai = arc.natural_interval();
        let tol = 1e-4;
        let cross = |sine: f64| {
            curves_cross(
                &kernel,
                (&bridge, &bi, tol),
                (&arc, &ai, tol),
                &[p0, p1],
                tol,
                sine,
                true,
            )
            .unwrap()
        };
        assert!(cross(0.0), "a bridge touching the arc is not clear");
    }

    /// #34749 review: a contact a few tolerances from the other edge's end, inside both curves,
    /// is a crossing, not the joint. With the tolerance 0.0001, the bridge (0, 0) to (10, 0) and
    /// an edge from (0.0005, -0.0005) to (0.0005, 5) cross at (0.0005, 0), 0.0005 from that
    /// edge's end: within the old ten-tolerance margin, so the old check took it for the joint at
    /// (0, 0) and passed the bridge; the end must now lie within the curves' tolerances.
    #[test]
    fn a_crossing_a_few_tolerances_from_another_edge_end_is_not_its_joint() {
        let kernel = Kernel::default();
        let line =
            |a: Point3, b: Point3| Curve::from(BSplineCurve::create_line_segment(3, a, b).unwrap());
        let (p0, p1) = (Point3::new(0.0, 0.0, 0.0), Point3::new(10.0, 0.0, 0.0));
        let bridge = line(p0, p1);
        let bi = bridge.natural_interval();
        let tol = 1e-4;
        let near_end = line(
            Point3::new(0.0005, -0.0005, 0.0),
            Point3::new(0.0005, 5.0, 0.0),
        );
        let oi = near_end.natural_interval();
        let found = bridge
            .global_curve_intersect(
                &kernel,
                &bi,
                &near_end,
                &oi,
                tol,
                &CurveIntersectOptions::<NoObject>::default(),
            )
            .unwrap();
        assert!(
            found
                .as_slice()
                .iter()
                .any(|s| s.solution_type == SolutionType::SingleValue),
            "the solver finds the crossing point (#34749 review)"
        );
        let crosses = curves_cross(
            &kernel,
            (&bridge, &bi, tol),
            (&near_end, &oi, tol),
            &[p0, p1],
            tol,
            0.01,
            true,
        )
        .unwrap();
        assert!(
            crosses,
            "a crossing 0.0005 from the other edge's end refuses the bridge"
        );
    }

    /// The length test still refuses what it is for: a stretch ending at a crossing, or
    /// running between two vertices, whose ends lie within the tolerance, and NaN. Only an
    /// uncut loop of one edge use (the same vertex node at both ends) passes over it.
    #[test]
    fn only_an_uncut_loop_of_one_edge_passes_the_length_test() {
        let tol = 0.01;
        // a loop of one closed edge use, uncut: its ends meet
        assert!(!stretch_too_short(-3, -3, 0.0, tol));
        // a real defect still caught: ends at crossings, a crossing and a vertex, two
        // vertices of an open edge, all within the tolerance
        assert!(stretch_too_short(0, 1, 0.005, tol));
        assert!(stretch_too_short(-3, 2, 0.01, tol));
        assert!(stretch_too_short(2, -3, 0.0, tol));
        assert!(stretch_too_short(-2, -3, 0.005, tol));
        assert!(stretch_too_short(0, 1, f64::NAN, tol));
        // NaN is refused before the whole-loop exemption
        assert!(stretch_too_short(-3, -3, f64::NAN, tol));
        assert!(stretch_too_short(-3, -3, 0.0, f64::NAN));
        // long enough
        assert!(!stretch_too_short(0, 1, 0.02, tol));
        assert!(!stretch_too_short(-2, -3, 0.02, tol));
    }

    /// The helpers' defects keep the status of the check each replaces and say their own
    /// reason: the trim interval mismatch `SM_ERR_ASSERT_FAILURE`, a missing link, a list
    /// index past the end and a missing tangent `SM_ERR_NULL_POINTER`; all are defects of
    /// this routine with no entity.
    #[test]
    fn the_helpers_defects_keep_the_status_they_replace() {
        use crate::error::ErrorKind;
        let short = [0_u8];
        let cases = [
            (
                trim_interval_mismatch(),
                SM_ERR_ASSERT_FAILURE,
                "an offset edge use's UV trim curve does not span its edge's interval, though \
                 the kernel keeps an edge use's trim curve over its edge's interval",
            ),
            (
                present(None::<u8>, FU_NO_MATE).unwrap_err(),
                SM_ERR_NULL_POINTER,
                FU_NO_MATE,
            ),
            (
                at(&short, 1).unwrap_err(),
                SM_ERR_NULL_POINTER,
                INDEX_PAST_END,
            ),
            (
                present(None::<u8>, EVAL_1ST).unwrap_err(),
                SM_ERR_NULL_POINTER,
                EVAL_1ST,
            ),
        ];
        for (error, status, why) in cases {
            assert_eq!(error.upstream_status(), Some(status), "{error:?}");
            assert_eq!(error.kind(), ErrorKind::StageFailed, "{error:?}");
            assert!(error.is_defect(), "{error:?}");
            assert_eq!(error.operation(), OP, "{error:?}");
            assert_eq!(error.entity(), None, "{error:?}");
            assert_eq!(
                error.offset_failure(),
                Some(&OffsetFailure::Defect { why }),
                "{error:?}"
            );
        }
        assert_eq!(at(&short, 0).ok(), Some(&0));
        assert_eq!(present(Some(7_u8), FU_NO_MATE).ok(), Some(7));
    }

    /// A wall strip's defect reaches the caller with its reason; a strip that cannot be made
    /// for any other reason is skipped, and a strip that is made is kept.
    #[test]
    fn a_wall_strip_defect_is_passed_on_and_other_failures_skip_the_strip() {
        let defect = strip_result::<u8>(present(None, FACE_NO_FACEUSE)).unwrap_err();
        assert!(defect.is_defect(), "{defect:?}");
        assert_eq!(
            defect.offset_failure(),
            Some(&OffsetFailure::Defect {
                why: FACE_NO_FACEUSE
            })
        );
        let failed = SolidError::invalid_input(OP, "no step found");
        assert!(!failed.is_defect());
        assert_eq!(strip_result::<u8>(Err(failed)).ok(), Some(None));
        assert_eq!(strip_result(Ok(7_u8)).ok(), Some(Some(7)));
    }

    /// #32075 (review): the polish of a loop contact never fails the contact it polishes. A
    /// cancellation and a spent work budget pass through; an evaluation or solver failure, a
    /// defect among them, keeps the contact found, as does a polish that finds nothing
    /// nearer; a polish that finds one gives it.
    #[test]
    fn a_failed_polish_keeps_the_contact_found_and_a_cancellation_passes() {
        let found = [0.25, 0.75];
        let cancelled = SolidError::cancelled(OP);
        assert_eq!(
            polished_or_found(Err(cancelled.clone()), found),
            Err(cancelled)
        );
        let spent = SolidError::OutOfFuel {
            operation: OP,
            spent: 2,
            limit: 1,
        };
        assert_eq!(polished_or_found(Err(spent.clone()), found), Err(spent));
        let failures = [
            SolidError::invalid_input(OP, "no step found"),
            at(&[0_u8], 1).unwrap_err(),
            present(None::<u8>, EVAL_1ST).unwrap_err(),
        ];
        for failure in failures {
            assert!(!failure.is_cancelled(), "{failure:?}");
            assert_eq!(polished_or_found(Err(failure), found), Ok((0.25, 0.75)));
        }
        assert_eq!(polished_or_found(Ok(None), found), Ok((0.25, 0.75)));
        assert_eq!(
            polished_or_found(Ok(Some((0.25 + 1e-6, 0.75 - 1e-6))), found),
            Ok((0.25 + 1e-6, 0.75 - 1e-6))
        );
    }

    /// #22806, #27064: in a local operation, `resolve_crossing_loops` passes over a kept
    /// offset face (its loops are the input's own, and `extend_result_faces_prefix` leaves it
    /// as it is until `restore_kept_edges` restores the original edges and trims) and reads a
    /// face that is not kept. `resolve_crossing_loops_of_face` itself, which the periodic
    /// boundary step calls on the face it rebuilds, reads a kept face too. Here the face has
    /// no surface, which a read reports.
    #[test]
    fn crossing_loops_skip_kept_faces_of_a_local_operation() {
        use crate::geom::attribute::{AttributeStore, ObjectKey};
        use crate::geom::object::ObjectRef;
        use crate::topology::{FaceuseId, RegionId};

        let mut kernel = Kernel::default();
        let mut original = Brep::new();
        let build = || {
            let mut b = Brep::new();
            let shell = b.add_shell().unwrap();
            let face = b.add_face(shell).unwrap();
            (b, face)
        };
        let (mut offset, face_id) = build();
        let mut records = topology::NotifyRecords::new();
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
        exec.relate_faceuse(source_fu, face_id);
        exec.set_offset_brep(build().0);

        // A face that is not kept is read.
        assert!(exec
            .resolve_crossing_loops(&mut kernel, &mut original, &mut notifications)
            .is_err());

        // A kept face is passed over by the pass, not by the face's own resolution.
        exec.kept_faceuses.insert(source_fu);
        exec.set_offset_brep(build().0);
        assert_eq!(
            exec.resolve_crossing_loops(&mut kernel, &mut original, &mut notifications),
            Ok(())
        );
        assert!(exec
            .resolve_crossing_loops_of_face(
                &mut kernel,
                &mut original,
                &mut offset,
                face_id,
                None,
                &mut notifications,
            )
            .is_err());
    }

    #[test]
    fn capped_strip_step_stays_inside_natural_domain_with_rounding() {
        use crate::geom::extent2d::Extent2d;

        // Plane-like huge domain does not clamp an ordinary strip step.
        let plane_nat = Extent2d::from_bounds(-1.0e100, -1.0e100, 1.0e100, 1.0e100);
        let along = Extent2d::from_bounds(0.0, 0.0, 1.0, 0.0);
        let plane_cap = capped_strip_step(&along, &plane_nat, 0.0, -1.0).unwrap();
        assert!(plane_cap > 1.0e50, "plane_cap={plane_cap}");

        // Cylinder-like bounded domain caps the step cleanly inside [-0.75, 1.75].
        let cyl_nat = Extent2d::from_bounds(-0.75, -2.0, 1.75, 12.0);
        let cyl_along = Extent2d::from_bounds(0.0, 0.0, 0.0, 8.0);
        let cyl_cap = capped_strip_step(&cyl_along, &cyl_nat, -1.0, 0.0).unwrap();
        assert!(cyl_cap > 0.74 && cyl_cap <= 0.75, "cyl_cap={cyl_cap}");
        assert!(cyl_along.min().x - cyl_cap >= cyl_nat.min().x);

        // Large UV coordinates still stay strictly inside `nat` after rounding.
        let large_nat = Extent2d::from_bounds(1.0e6, 0.0, 1.0e6 + 0.5, 10.0);
        let large_along = Extent2d::from_bounds(1.0e6 + 0.5, 0.0, 1.0e6 + 0.5, 5.0);
        let large_cap = capped_strip_step(&large_along, &large_nat, -1.0, 0.0).unwrap();
        assert!(large_cap > 0.49 && large_cap < 0.5, "large_cap={large_cap}");
        assert!(large_along.min().x - large_cap >= large_nat.min().x);

        // Already on or beyond the domain boundary returns None.
        let at_edge = Extent2d::from_bounds(-0.75, 0.0, -0.75, 8.0);
        assert_eq!(capped_strip_step(&at_edge, &cyl_nat, -1.0, 0.0), None);
        let past_edge = Extent2d::from_bounds(-0.8, 0.0, -0.8, 8.0);
        assert_eq!(capped_strip_step(&past_edge, &cyl_nat, -1.0, 0.0), None);

        // Non-finite direction returns None.
        assert_eq!(capped_strip_step(&cyl_along, &cyl_nat, f64::NAN, 0.0), None);
    }
}
