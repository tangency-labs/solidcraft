//! A round rolls over a smooth far edge of its face, the whole length (not upstream;
//! solidcore-native), and a chamfer the same way (#3465: its linear section joins the feet of
//! the point a fixed offset from each face, so it rolls as the ball does): before its trace, a
//! round's solver rolls its ball on the face beyond on
//! each side where the ball's contact lies past the face's smooth far edge all along the
//! round's edge. A lone round is decided in closed form, along a straight edge between faces
//! each a plane or a circular cylinder parallel to it only
//! ([`crate::blend::fillet_tangent_rollover::tangent_rollover_supports`]), and so is a round of
//! several along such an edge that no other round meets (#18411), another round's edge on
//! the face it rolls onto counting only at the rolled edge's ends or where that round rolls
//! over the same edge (#18830: the two sides of a slot beside a hole's seam; the bands' check
//! then compares the two rounds on that face, #19242); any other round of
//! several, such as one of a chain, from its ball's sections along its edge
//! (`rails_wholly_past`, upstream's unimplemented tangent case of
//! `SmFilletSolver::ProcessFullRollOver`).
//!
//! | Rust                                     | Upstream |
//! |------------------------------------------|----------|
//! | `FilletSession::roll_over_tangent_edges`, `round_apart`, `rounds_ends`, `face_vertices` (private) | none |
//! | `rails_wholly_past`, `sides_wholly_off`, `carried` (private) | none (the tangent case `ProcessFullRollOver` refuses as "Unimplemented Tangent Rollover Case") |
//! | `is_ball_at`, `contact_at`, `offset_proved_regular`, `nurb_offset_unfolded` (private) | none |
//! | `SessionObjects::rolled_rails_on_their_faces`, `rail_within_face`, `rail_clear_of` (private) | none |
//!
//! The sections only propose such a rollover: it is accepted after the trace, once each rolled
//! rail, as trimmed, is proved on the face beyond (`rail_within_face`: a point of it on the
//! face, and the whole rail farther than the solver's fit tolerance and twice the face's
//! largest edge tolerance (each at least the body's tolerance) from every other face across an
//! edge of the face, by the certified distance bounds of [`crate::query::distance_bound`] on
//! the rail's Bézier pieces). At a tangent grid a separating plane through the straight
//! shared edge can instead prove departure from that edge, including a contact at the grid.
//! Without a proof the blend is refused. The proposal's "the face beyond's offset
//! by the ball does not fold" is a bound too (`nurb_offset_unfolded`: `I - d II` positive
//! definite at every point of the face's parameter box, by rounded interval arithmetic).
//!
//! Deviations: none of upstream's; there is no recursion (the rail's pieces wait on a stack, at
//! most `RAIL_PIECES` of them for each face, each halved at most `RAIL_DEPTH` times; the fold
//! bound's boxes likewise, at most `FOLD_BOXES`, each halved at most `FOLD_DEPTH` times).

use super::ball_regular::{ball_section_at, set_ball_radius};
use super::{FilletObject, FilletSession, SessionObjects, SolverObject};
use crate::blend::edge_support::{
    edge_support, EdgeSupport, FanParameter, CURVE_TOL, LINE_SAMPLES,
};
use crate::blend::fillet_custom_solver::{OffsetSurface, SurfaceId};
use crate::blend::fillet_geom::p1::{FilletBrep, FilletSolverId};
use crate::blend::fillet_solver::p1::{
    test_manifold_tangent_rollover, FilletSolver, FilletSurfaceGenerator,
    FilletSurfaceGeneratorType, GridJoin, OffsetSurfaceSlot, RolledEdge, RolloverProof, SeamDomain,
};
use crate::blend::fillet_solver::p5::{edge_bounds_material, is_concave_edge};
use crate::blend::fillet_tangent_rollover::{tangent_rollover_supports, Rollover};
use crate::curve::curve::Curve;
use crate::error::blend::BlendFailure;
use crate::error::{EntityRef, Failure, Result, SolidError, SM_ERR, SM_ERR_NULL_POINTER};
use crate::geom::extent2d::Extent2d;
use crate::geom::tol::ANG_TOL_RAD;
use crate::intersect::point_class::{PointClassType, PointClassification};
use crate::intersect::surface_intersector::p1::{SrfIndex, TsectPnt};
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec3, EFF_ZERO};
use crate::nurbs::knots::Side as KnotSide;
use crate::query::api_queries::face_normal_at_uv;
use crate::surface::offset_surface::SS_UNKNOWN;
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::p1 as face_p1;
use crate::topology::face::p4 as face_p4;
use crate::topology::{edge, Brep, EdgeId, FaceId, FaceuseId, VertexId};

const OP: &str = "blend::fillet_executive::session::tangent_rollover";

/// A reviewed defect of the roll-over ([`BlendFailure::Defect`]), `why` saying why, with
/// `status` (`SM_ERR`, or `SM_ERR_NULL_POINTER` for upstream's `NER`). Its origin is the
/// caller's line.
#[track_caller]
fn defect(why: &'static str, status: i32) -> SolidError {
    Failure::new(OP, BlendFailure::Defect { why })
        .with_status(status)
        .into_error()
}

/// Why a constant round's solver has both offset surfaces: the solver is set up with one on
/// each side, and a roll-over replaces one, never removes it.
const SOLVER_OFFSETS: &str = "a round's solver has no offset surface on a side: the solver is set \
     up with one on each side, and a roll-over replaces one, never removes it";

/// Whether `edge` is geometrically curved along its interval (rather than a straight line
/// segment, regardless of curve kind or parameterization speed), so the closed-form straight-edge
/// rollover [`tangent_rollover_supports`] does not cover it.
///
/// # Errors
/// Those of the curve lookup, interval lookup, and evaluations.
fn edge_is_curved(k: &Kernel, target: &Brep, edge: EdgeId) -> Result<bool> {
    let Some(curve) = edge::evaluation_curve(target, edge)? else {
        return Ok(false);
    };
    if probe(curve.is_line(k, LINE_SAMPLES, CURVE_TOL))?
        .flatten()
        .is_some()
    {
        return Ok(false);
    }
    let ivl = edge::interval(target, edge)?;
    let (t0, t1) = (ivl.min(), ivl.max());
    if !t0.is_finite() || !t1.is_finite() || t0 >= t1 {
        return Ok(false);
    }
    let p0 = curve.evaluate_point(k, t0)?;
    let p1 = curve.evaluate_point(k, t1)?;
    let chord = p1 - p0;
    let len = chord.length();
    let tol = target.tolerance().max(1.0e-6);
    if !len.is_finite() || len <= tol {
        for frac in [0.25, 0.5, 0.75] {
            let pt = curve.evaluate_point(k, ivl.evaluate(frac))?;
            if pt.distance(p0) > tol {
                return Ok(true);
            }
        }
        return Ok(false);
    }
    let dir = chord * (1.0 / len);
    for i in 1..10_u32 {
        let t = ivl.evaluate(f64::from(i) / 10.0);
        let pt = curve.evaluate_point(k, t)?;
        let v = pt - p0;
        let off_line = (v - dir * v.dot(dir)).length();
        if off_line > tol {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The vertices of the edges of `face`.
///
/// # Errors
/// Those of the topology queries.
fn face_vertices(target: &Brep, face: FaceId) -> Result<Vec<VertexId>> {
    let mut out = Vec::new();
    for e in face_p4::edges(target, face, None, false, None)? {
        out.extend(edge::vertices(target, e, None)?.into_iter().flatten());
    }
    Ok(out)
}

/// A round's closed-form decision ([`tangent_rollover_supports`]): the face it rolls onto on
/// each side, or `None` for a round outside the sections it decides.
type Decision = Option<[Option<Rollover>; 2]>;

/// Whether a round of several is apart from the others ([`FilletSession::round_apart`]).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Apart {
    /// Another round meets it where its rollover would not be checked: decided by its ball's
    /// sections.
    No,
    /// No other round's edge has a vertex on a face it may roll off, nor on a face it may
    /// roll onto other than away from the edge it rolls over (where the bands' check compares
    /// that round's band with this round's rolled rail).
    Clear,
}

/// The intervals a round's edge is cut into to tell where its ball's contacts lie: the ball's
/// section is solved at each cut, the edge's ends among them.
const SAMPLES: u32 = 16;

/// What a solver rolls over with: its filleted edge, the face of each rail's edge use, each
/// rail's signed offset and the tangency tolerance.
pub(super) struct Inputs {
    pub(super) edge: EdgeId,
    pub(super) faces: [FaceId; 2],
    pub(super) offsets: [f64; 2],
    pub(super) tangency: f64,
    /// A chamfer's linear section: it rolls over a smooth far edge only, never onto a sharp
    /// one, where a concave chamfer keeps the cliff edge and ends flush with the wall continued
    /// (docs/generic-blend.md §3.4).
    pub(super) chamfer: bool,
}

/// The topology tested in `grid_rollover`, independent of how far
/// the ball rolls. Across a triangular support two tangent edges
/// meet at the four-way vertex opposite the selected edge.
fn borders_grid(k: &Kernel, target: &mut Brep, input: &Inputs) -> Result<bool> {
    for face in input.faces {
        let edges = face_p4::edges(target, face, None, false, None)?;
        if edges.len() != 3 {
            continue;
        }
        let mut sides = edges.into_iter().filter(|&e| e != input.edge);
        let (Some(a), Some(b)) = (sides.next(), sides.next()) else {
            continue;
        };
        let ((Some(u), Some(v)), (Some(w), Some(x))) = (
            edge::start_end_vertices(target, a)?,
            edge::start_end_vertices(target, b)?,
        ) else {
            continue;
        };
        let Some(grid) = [u, v].into_iter().find(|p| [w, x].contains(p)) else {
            continue;
        };
        if crate::topology::vertex::edges(target, grid, None)?.len() != 4 {
            continue;
        }
        let mut tangent = true;
        for e in [a, b] {
            tangent &= probe(test_manifold_tangent_rollover(k, target, e, input.tangency))?
                .is_some_and(|(smooth, _)| smooth);
        }
        if tangent {
            return Ok(true);
        }
    }
    Ok(false)
}

/// A short rail shares its endpoints only with rounds in the same
/// connected selection. A separate pick keeps its own fit.
fn connected_rounds<V: Copy + Ord>(ends: &[Vec<V>], at: V) -> Vec<usize> {
    let mut reached = std::collections::BTreeSet::from([at]);
    loop {
        let before = reached.len();
        for pair in ends {
            if pair.iter().any(|v| reached.contains(v)) {
                reached.extend(pair.iter().copied());
            }
        }
        if reached.len() == before {
            break;
        }
    }
    ends.iter()
        .enumerate()
        .filter_map(|(i, pair)| pair.iter().any(|v| reached.contains(v)).then_some(i))
        .collect()
}

impl FilletSession<'_> {
    /// Trace a uniform open round from its interior out. At a grid, the
    /// first trace seeds its neighbour and the first incident edge at
    /// the corner supplies the shared trim vertex. Give the through
    /// edges priority over the end edges in *both* traversals. Otherwise
    /// an end can move the grid vertex before its neighbour reaches it.
    fn order_grid_chains(
        &mut self,
        k: &Kernel,
        ids: &[FilletSolverId],
        ends: &[Vec<VertexId>],
        inputs: &[Option<Inputs>],
    ) -> Result<()> {
        use crate::blend::fillet_executive::p3::VertexEntry;
        use std::collections::BTreeMap;
        let mut links = BTreeMap::<VertexId, Vec<_>>::new();
        for ((&id, pair), input) in ids.iter().zip(ends).zip(inputs) {
            let (Some(input), &[a, b]) = (input, pair.as_slice()) else {
                continue;
            };
            if a == b {
                continue;
            }
            let solver = FilletObject::Solver(id);
            links.entry(a).or_default().push((b, solver, input));
            links.entry(b).or_default().push((a, solver, input));
        }
        let mut ranks = BTreeMap::new();
        // A chain ends at a free end or a branch. Follow only degree-two
        // vertices, so an unrelated rim meeting the chain is never traced
        // as part of it. Ignore closed loops and visit each path just once.
        for (&start, choices) in links.iter().filter(|(_, l)| l.len() != 2) {
            for &(mut at, solver, first) in choices {
                let mut path = vec![(solver, first)];
                let mut prev = start;
                while let Some([a, b]) = links.get(&at).map(Vec::as_slice) {
                    let &(to, next, input) = if a.0 == prev { b } else { a };
                    if path.len() >= ids.len() {
                        return Err(defect("open round traversal revisited an edge", SM_ERR));
                    }
                    path.push((next, input));
                    prev = at;
                    at = to;
                }
                // The sign of an offset follows the orientation of its
                // supporting face. Only its magnitude is the ball radius.
                if start >= at
                    || path.len() < 3
                    || path.iter().any(|(_, input)| {
                        input.chamfer || input.offsets.map(f64::abs) != first.offsets.map(f64::abs)
                    })
                {
                    continue;
                }
                // Identify the grid by the support topology even when a
                // small round has yet to roll past the triangular face.
                let [_, interior @ .., _] = path.as_slice() else {
                    continue;
                };
                let mut grid = false;
                for &(_, input) in interior {
                    if borders_grid(k, self.objects.target, input)? {
                        grid = true;
                        break;
                    }
                }
                if !grid {
                    continue;
                }
                let indices = 0..path.len();
                for ((solver, input), (left, right)) in
                    path.into_iter().zip(indices.clone().zip(indices.rev()))
                {
                    // Depth is independent of which end we walked from.
                    ranks.insert(
                        solver,
                        (start, at, std::cmp::Reverse(left.min(right)), input.edge),
                    );
                }
            }
        }
        if ranks.is_empty() {
            return Ok(());
        }
        let exec = &mut self.executive;
        // Reorder only the chain slots. Keep every solver handle and
        // leave branch corner incidences and other picks in place.
        let mut ordered: Vec<_> = ranks.keys().copied().collect();
        ordered.sort_by_key(|s| ranks.get(s));
        let slots = exec.solvers.iter_mut().filter(|s| ranks.contains_key(s));
        for (slot, solver) in slots.zip(ordered) {
            *slot = solver;
        }
        for entry in exec.vertex_corner_map.values_mut() {
            if let VertexEntry::SolverEdgeuses(pending) = entry {
                if pending.len() == 2 {
                    pending.sort_by_key(|eu| {
                        exec.edgeuse_solver_map.get(eu).and_then(|s| ranks.get(s))
                    });
                }
            }
        }
        if ranks.len() == exec.solvers.len() {
            exec.filleted_vertices.sort();
        }
        Ok(())
    }

    /// A constant round of circular section, or a chamfer (the linear section on the same two
    /// offsets, #3465), whose ball's contact lies past a smooth far edge
    /// of a face beside it, all along its edge, rolls on the face beyond: that side's solver
    /// offset surface is replaced by one of the same offset (its sign following the faces'
    /// normals across the edge) on the face beyond's surface, owned by that face, in the solver
    /// and in its fillet geometries, so the rail is traced, classified and trimmed on the face it
    /// lies on. A lone round is decided in closed form, along a straight edge between faces each
    /// a plane or a circular cylinder parallel to it only ([`tangent_rollover_supports`]). So is
    /// a round of several along such an edge that no other round meets ([`Self::round_apart`];
    /// #18411: both rims of a pocket; #18830: the two sides of a slot beside a hole's seam,
    /// one rolling onto the wall the other stands on), its rollover not proved again after the trace
    /// ([`RolloverProof::ClosedForm`]) where each face it rolls onto is a plane or a cylinder
    /// parallel to the edge ([`Rollover::prismatic_beyond`]); any other round of several, such as one of a chain, from
    /// its ball's sections ([`rails_wholly_past`]). A rail that lies past the edge only partway
    /// is left to the rollover recovery after the trace (`ProcessRollOver`).
    ///
    /// # Errors
    /// Those of the topology queries, of the tangency test, of [`tangent_rollover_supports`] and
    /// of [`rails_wholly_past`].
    pub(super) fn roll_over_tangent_edges(&mut self, k: &Kernel) -> Result<()> {
        let lone = self.executive.solvers.len() == 1;
        let ids: Vec<FilletSolverId> = self
            .executive
            .solvers
            .iter()
            .filter_map(|object| match object {
                FilletObject::Solver(id) => Some(*id),
                _ => None,
            })
            .collect();
        let ends = self.rounds_ends(&ids)?;
        let mut grids = Vec::new();
        self.objects.rolled_ends_unbuilt.clear();
        // each round's closed-form decision, made once on the faces as they are before any
        // round rolls (rolling changes a solver's offset surfaces, not the body): the round's
        // own where it is lone or apart, and for the others' apart test, where a decision
        // that is `None` (outside the sections it decides, or no inputs) or fails is taken
        // as a round that may roll anywhere. A round that is not apart rolls by its ball's
        // sections instead; on the faces the closed form decides (planes and cylinders
        // parallel to a straight edge) every section across the edge is the same, so for a
        // smooth far edge that spans the round's edge the sections find the contact on the
        // same side of it as the closed form's one section does. The closed form looks only at
        // far edges that span the round's edge and takes the first it rolls over; the
        // sections take the first smooth far edge with no span test, so a far edge split into
        // pieces along the round's edge (a seam cut in two) may be decided differently.
        let all_inputs: Vec<Option<Inputs>> = ids
            .iter()
            .map(|&id| self.rollover_inputs(id))
            .collect::<Result<_>>()?;
        let mut own_decisions: Vec<Option<Result<Decision>>> = all_inputs
            .iter()
            .map(|own| {
                own.as_ref().map(|own| {
                    tangent_rollover_supports(
                        k,
                        &mut *self.objects.target,
                        own.edge,
                        own.faces,
                        own.offsets,
                        own.tangency,
                    )
                })
            })
            .collect();
        for decision in &mut own_decisions {
            // only a cancellation or an unported step stops here, as `probe` lets through;
            // any other failure is the round's own to report where it is decided
            if let Some(Err(error)) = decision.as_ref() {
                if error.is_unported_or_cancelled() {
                    if let Some(Err(error)) = decision.take() {
                        return Err(error);
                    }
                }
            }
        }
        let decided: Vec<Decision> = own_decisions
            .iter()
            .map(|d| match d {
                Some(Ok(sides)) => *sides,
                _ => None,
            })
            .collect();
        for (i, &id) in ids.iter().enumerate() {
            self.objects.solver_mut(id)?.base_mut().rollover_proof = RolloverProof::AfterTrace;
            let Some(inputs) = all_inputs.get(i).and_then(Option::as_ref) else {
                continue;
            };
            let apart = if lone {
                Apart::No
            } else {
                self.round_apart(k, i, ends.as_deref(), inputs, &decided)?
            };
            let closed = if lone || apart != Apart::No {
                match own_decisions.get_mut(i).and_then(Option::take) {
                    Some(decision) => decision?,
                    None => {
                        return Err(defect(
                            "a round's own roll-over decision is not there: one is made for \
                             each round with inputs, and each is taken once",
                            SM_ERR,
                        ));
                    }
                }
            } else {
                None
            };
            // a round main leaves unrolled (its closed form rolls no side, or a straight
            // edge it does not decide) goes to its sections only by a sharp far edge
            let sharp = !self.executive.classify_only
                && !inputs.chamfer
                && (lone || apart != Apart::No)
                && match &closed {
                    Some(r) => r.iter().all(Option::is_none),
                    None => !edge_is_curved(k, &*self.objects.target, inputs.edge)?,
                }
                && sharp_far_edge(k, &*self.objects.target, inputs)?;
            let onto_edge_only = sharp && closed.is_some();
            let rollovers = if let Some(rollovers) = closed.filter(|_| !sharp) {
                // the section is every section only on a face beyond that is prismatic
                // along the edge too; elsewhere the rolled rails are proved after the trace
                // (a lone round's as on main)
                let exact = rollovers.iter().flatten().all(|r| r.prismatic_beyond);
                if lone || exact {
                    self.objects.solver_mut(id)?.base_mut().rollover_proof =
                        RolloverProof::ClosedForm;
                }
                // the other round's band on the face this one rolls onto is compared
                // with its rolled rail by the bands' check (#19242)
                rollovers
            } else if lone
                && (self.executive.classify_only
                    || (!sharp && !edge_is_curved(k, &*self.objects.target, inputs.edge)?))
            {
                [None, None]
            } else {
                // a round main leaves unrolled is probed on a copy: the probe's tests build edge
                // uses' UV trims
                let mut copy = if sharp {
                    Some(self.objects.target.clone_standing_for_self()?)
                } else {
                    None
                };
                let Some(solver) = self
                    .objects
                    .solvers
                    .get_mut(id.0 as usize)
                    .and_then(Option::as_mut)
                else {
                    return Err(defect(
                        "a rolling round's solver is not held by the session: it was \
                         read at the same id at the start of the step",
                        SM_ERR,
                    ));
                };
                let on: &mut Brep = match copy.as_mut() {
                    Some(copy) => copy,
                    None => &mut *self.objects.target,
                };
                // where the closed form decided, it rolls onto an edge only
                // (T-4583) a round of several whose rail lies past its face all along, over a
                // smooth edge onto a face that no face at an open end of its edge meets: noted
                // with the largest radius whose rail does not
                if !lone && !onto_edge_only {
                    if let Some(limit) =
                        rolled_end_unbuilt(k, on, solver, inputs, i, ends.as_deref())?
                    {
                        self.objects.rolled_ends_unbuilt.push((id, limit));
                    }
                }
                rails_wholly_past(
                    k,
                    on,
                    solver,
                    inputs,
                    onto_edge_only,
                    ends.as_deref(),
                    &mut grids,
                )?
            };
            for (rail, rollover) in rollovers.into_iter().enumerate() {
                if let Some(rollover) = rollover {
                    self.roll_rail_over(k, id, rail, rollover)?;
                }
            }
        }
        // Adjacent solvers share the contacts. A coarser fit on either
        // side would let insertion identify the two ends of the short rail.
        if let Some(ends) = ends {
            if ids.len() >= 3 {
                self.order_grid_chains(k, &ids, &ends, &all_inputs)?;
            }
            for (&id, pair) in ids.iter().zip(&ends) {
                let base = self.objects.solver_mut(id)?.base_mut();
                base.grid_end = None;
                base.trace_across_grid = false;
                for g in &grids {
                    if pair.contains(&g.at) {
                        base.grid_end = Some(g.grid);
                        base.trace_across_grid |= !pair.contains(&g.far);
                    }
                }
            }
            for g in grids.iter().filter(|g| g.near) {
                let members = connected_rounds(&ends, g.at);
                if members.iter().any(|&i| {
                    all_inputs
                        .get(i)
                        .and_then(Option::as_ref)
                        .is_none_or(|input| input.chamfer)
                }) {
                    continue;
                }
                let selected: std::collections::BTreeSet<_> = members
                    .iter()
                    .filter_map(|&i| ids.get(i))
                    .map(|id| id.0 as usize)
                    .collect();
                self.objects.fit_rounds(|i| selected.contains(&i));
                self.grid_zones
                    .refine(k, self.objects.target, g.grid, g.shared)?;
            }
        }
        Ok(())
    }

    /// Whether the round `i` of a blend of several, of `ends` (each round's edge's vertices,
    /// [`Self::rounds_ends`]), is apart from the others: no other round's edge has a vertex on
    /// its edge, nor on a face beside it that has a smooth far edge T (one tangent to the face
    /// beyond within `inputs.tangency`, a side it may roll off). On the face beyond T (one it
    /// may roll onto) another round's edge may have a vertex only where that round touches the
    /// face beyond as a face of its own, away from T: it has no vertex at T's ends, where this
    /// round's rolled rail ends, and `decided` (each round's closed-form decision,
    /// [`tangent_rollover_supports`]) shows it does not roll over T itself. Nothing of another
    /// round then lies at its ends or on the face it may roll off, and another round's band
    /// on the face beyond is a band on a face both rounds' rails lie on, which the bands'
    /// check (`geometry_bands_clear_other_rails`) compares with this round's rolled rail.
    /// [`Apart::No`] where `ends` is `None`.
    ///
    /// # Errors
    /// Those of the topology queries and of the tangency test.
    fn round_apart(
        &mut self,
        k: &Kernel,
        i: usize,
        ends: Option<&[Vec<VertexId>]>,
        inputs: &Inputs,
        decided: &[Decision],
    ) -> Result<Apart> {
        let Some(ends) = ends else {
            return Ok(Apart::No);
        };
        let others: Vec<VertexId> = ends
            .iter()
            .enumerate()
            .filter(|&(j, _)| j != i)
            .flat_map(|(_, own)| own.iter().copied())
            .collect();
        let met = |vertices: &[VertexId]| vertices.iter().any(|v| others.contains(v));
        if ends.get(i).is_none_or(|own| met(own)) {
            return Ok(Apart::No);
        }
        let target = &mut *self.objects.target;
        for &face in &inputs.faces {
            for e in face_p4::edges(target, face, None, false, None)? {
                if e == inputs.edge {
                    continue;
                }
                // a tangency test that fails (an edge with no mate, as on a sheet) finds no
                // smooth edge, as in the sections' probe ([`sides_wholly_off`])
                let tangent = probe(test_manifold_tangent_rollover(
                    k,
                    target,
                    e,
                    inputs.tangency,
                ))?;
                if !tangent.is_some_and(|(tangent, _)| tangent) {
                    continue;
                }
                let t_ends: Vec<VertexId> = edge::vertices(target, e, None)?
                    .into_iter()
                    .flatten()
                    .collect();
                for f in edge::faces(target, e, None)? {
                    let on_face = face_vertices(target, f)?;
                    if f == face {
                        if met(&on_face) {
                            return Ok(Apart::No);
                        }
                        continue;
                    }
                    for (j, own) in ends.iter().enumerate() {
                        if j == i || !own.iter().any(|v| on_face.contains(v)) {
                            continue;
                        }
                        let rolls_over_t = match decided.get(j).copied().flatten() {
                            Some(sides) => sides.iter().flatten().any(|r| r.edge == e),
                            None => true,
                        };
                        if rolls_over_t || own.iter().any(|v| t_ends.contains(v)) {
                            return Ok(Apart::No);
                        }
                    }
                }
            }
        }
        Ok(Apart::Clear)
    }

    /// The vertices of each solver's edge of `ids`, in order; `None` where a solver has no
    /// edge.
    ///
    /// # Errors
    /// Those of the topology queries.
    fn rounds_ends(&self, ids: &[FilletSolverId]) -> Result<Option<Vec<Vec<VertexId>>>> {
        let target = &*self.objects.target;
        let mut ends: Vec<Vec<VertexId>> = Vec::new();
        for &id in ids {
            let base = self.objects.solver(id)?.base();
            let Some(edge) = base
                .edgeuses
                .into_iter()
                .flatten()
                .next()
                .map(|u| eu1::edge(target, u))
                .transpose()?
                .flatten()
            else {
                return Ok(None);
            };
            ends.push(
                edge::vertices(target, edge, None)?
                    .into_iter()
                    .flatten()
                    .collect(),
            );
        }
        Ok(Some(ends))
    }

    /// The edge, faces, offsets and tangency of solver `id` when it is a constant round of
    /// circular section, or a chamfer's linear one, with an edge use on each side, else `None`.
    pub(super) fn rollover_inputs(&self, id: FilletSolverId) -> Result<Option<Inputs>> {
        let object = self.objects.solver(id)?;
        let base = object.base();
        // a chamfer is the linear section between the feet of the same point, a fixed offset
        // from each face (`ChamferDefinition::offsets`), so it rolls over as a round does
        // (#3465)
        let section = base
            .fsg
            .as_ref()
            .map(FilletSurfaceGenerator::fillet_surface_generator_type);
        let rolls = matches!(
            section,
            Some(FilletSurfaceGeneratorType::Circular | FilletSurfaceGeneratorType::Linear)
        );
        if !matches!(object, SolverObject::ConstantRadius(_)) || !rolls {
            return Ok(None);
        }
        let tangency = base.tangency_tolerance;
        let uses = base.edgeuses;
        let mut offsets = [0.0; 2];
        for (offset, rail) in offsets.iter_mut().zip(0..2) {
            *offset = base
                .surface(rail)?
                .ok_or_else(|| defect(SOLVER_OFFSETS, SM_ERR_NULL_POINTER))?
                .surface
                .offset_distance();
        }
        let target = &*self.objects.target;
        let [Some(u0), Some(u1)] = uses else {
            return Ok(None);
        };
        let Some(edge) = eu1::edge(target, u0)? else {
            return Ok(None);
        };
        let face_of = |u| -> Result<FaceId> {
            eu1::faceuse(target, u)?
                .map(|fu| eu1::faceuse_face(target, fu))
                .transpose()?
                .flatten()
                .ok_or_else(|| {
                    defect(
                        "an edge use a round's solver rolls on has no face: the solver is set \
                         up on the edge uses of the two faces it blends",
                        SM_ERR_NULL_POINTER,
                    )
                })
        };
        let faces = [face_of(u0)?, face_of(u1)?];
        Ok(Some(Inputs {
            edge,
            faces,
            offsets,
            tangency,
            chamfer: section == Some(FilletSurfaceGeneratorType::Linear),
        }))
    }

    /// Solver `id`'s rail `rail` rolls on `rollover.face`: its offset surface there, in the
    /// solver and in its fillet geometries, of the same offset, its sign (and the solver's
    /// orientation on that side) following the faces' normals across the edge.
    fn roll_rail_over(
        &mut self,
        k: &Kernel,
        id: FilletSolverId,
        rail: usize,
        rollover: Rollover,
    ) -> Result<()> {
        let geoms = self.objects.solver(id)?.base().fillet_geoms();
        // a rail rolled onto an edge takes the support its trial carried, from the same inputs
        let (support, rollover, fan) = if rollover.onto_edge {
            let inputs = self.rollover_inputs(id)?.ok_or_else(|| {
                defect(
                    "a round rolled onto an edge has no roll-over inputs: its sections were \
                     solved from them",
                    SM_ERR,
                )
            })?;
            let (surface, fan, rolled) =
                onto_edge_roll(k, &*self.objects.target, &inputs, rail, rollover)?.ok_or_else(
                    || {
                        defect(
                            "a round rolled onto an edge has no support: its trial built one",
                            SM_ERR,
                        )
                    },
                )?;
            (surface, rolled, Some(fan))
        } else {
            let face_surface =
                crate::topology::face::p2::surface(self.objects.target, rollover.face)?
                    .ok_or_else(|| {
                        Failure::new(OP, BlendFailure::FaceHasNoSurface)
                            .with_status(SM_ERR_NULL_POINTER)
                            .at(EntityRef::Face(rollover.face))
                            .into_error()
                    })?
                    .clone_for_evaluation()?;
            (face_surface, rollover, None)
        };
        let solver = self.objects.solver_mut(id)?.base_mut();
        roll_solver_surface(k, solver, rail, &support, rollover, fan)?;
        let sign = if rollover.opposite_normals { -1.0 } else { 1.0 };
        for &g in &geoms {
            let Some(slot) = self.objects.pseudo.geom_mut(g)?.off_surfs.get_mut(rail) else {
                continue;
            };
            let Some(own) = slot.as_ref() else {
                continue;
            };
            let (distance, extends) = (
                own.surface.offset_distance() * sign,
                own.surface.allow_extension(),
            );
            let mut copy = OffsetSurface::new(
                k,
                distance,
                support.clone_for_evaluation()?,
                SurfaceId::Face(rollover.face),
                SS_UNKNOWN,
            )?;
            copy.surface.set_allow_extension(extends);
            *slot = Some(copy);
        }
        Ok(())
    }
}

/// `solver`'s offset surface on side `rail` replaced by one of the same offset on `support`,
/// the surface of `rollover.face`, owned by that face (its sign, and the solver's orientation on
/// that side, turned where the faces' normals are opposite across the edge), and that face
/// noted as the one the rail rolls on, with the edge and its `fan` parameter for a roll onto an
/// edge.
fn roll_solver_surface(
    k: &Kernel,
    solver: &mut FilletSolver,
    rail: usize,
    support: &Surface,
    rollover: Rollover,
    fan: Option<FanParameter>,
) -> Result<()> {
    let sign = if rollover.opposite_normals { -1.0 } else { 1.0 };
    let old = solver
        .surface(rail)?
        .ok_or_else(|| defect(SOLVER_OFFSETS, SM_ERR_NULL_POINTER))?;
    let (distance, extends) = (
        old.surface.offset_distance() * sign,
        old.surface.surface.allow_extension(),
    );
    let key = solver
        .surfaces
        .iter()
        .flatten()
        .chain(solver.detached.iter())
        .map(|s| s.key)
        .max()
        .unwrap_or(0)
        .checked_add(1)
        .ok_or_else(|| SolidError::invalid_input(OP, "offset identity exhausted"))?;
    let mut surface = OffsetSurface::new(
        k,
        distance,
        support.clone_for_evaluation()?,
        SurfaceId::Face(rollover.face),
        SS_UNKNOWN,
    )?;
    surface.surface.set_allow_extension(extends);
    solver.set_surface(rail, Some(OffsetSurfaceSlot { key, surface }))?;
    if let Some(slot) = solver.rolled_faces.get_mut(rail) {
        *slot = Some(rollover.face);
    }
    if let Some(slot) = solver.rolled_edges.get_mut(rail) {
        *slot = fan.map(|fan| RolledEdge {
            edge: rollover.edge,
            fan,
        });
    }
    if rollover.opposite_normals {
        if let Some(o) = solver.orientations.get_mut(rail) {
            *o *= -1.0;
        }
    }
    Ok(())
}

/// A Join that moves onto the continuation of a seam. The new face
/// must carry a connected span from the fixed end through the middle
/// of the edge. A face carrying only a tip is not the support of the
/// round, even if it is the first neighbour in the face's edge order.
#[derive(Clone, Copy)]
struct GridSpan {
    rail: usize,
    face: FaceId,
    join_at_start: bool,
}

impl GridSpan {
    /// An off-face section may be in the tail replaced by the Join.
    /// Keep the middle and reject a gap followed by a return to the face.
    fn trim(
        self,
        kept: &mut core::ops::Range<usize>,
        i: usize,
        middle: usize,
        outside: bool,
    ) -> bool {
        if !outside {
            return kept.contains(&i);
        }
        if self.join_at_start && i == kept.start && i < middle {
            kept.start += 1;
            true
        } else if !self.join_at_start && i > middle {
            kept.end = kept.end.min(i);
            true
        } else {
            false
        }
    }
}

/// The ball's sections of `solver` along its filleted edge on the retained span
/// (each solved from the one before as its fallback guess), or `None` where one is not found
/// or is not the ball of radii `offsets` there ([`is_ball_at`], each rail's contact read past
/// its base's domain where `past_domain` says).
fn sections(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    offsets: &[f64; 2],
    past_domain: [bool; 2],
    sides: &Sides,
    grid: Option<GridSpan>,
) -> Result<Option<Vec<TsectPnt>>> {
    let curve = &sides.curve;
    let middle = sides.ts.len() / 2;
    let mut kept = 0..sides.ts.len();
    // The Join's old endpoint belongs to the neighbouring round.
    if let Some(span) = grid {
        if span.join_at_start {
            let _ = kept.next();
        } else {
            let _ = kept.next_back();
        }
    }
    let mut out: Vec<TsectPnt> = Vec::new();
    let mut previous_outside = None;
    for (i, &t) in sides.ts.iter().enumerate().take(kept.end).skip(kept.start) {
        k.check_cancelled(OP)?;
        // on the trace's domain, extended past a closed surface's seam, as on main: a proposal
        // that fires and is not accepted after the trace is refused (`RailLeavesFace`), not
        // left to the rollover recovery after the trace, and the acceptance
        // ([`rail_within_face`]) refuses a rolled rail that comes within the gap of a face
        // across its face's edges, as one does that ends on such a face; wrapped, the sections
        // would propose rails rolled across a seam onto the rest of their surface, which the
        // recovery builds on main
        let Some(section) = ball_section_at(
            k,
            target,
            solver,
            curve,
            t,
            previous_outside.as_ref().or_else(|| out.last()),
            SeamDomain::Extended,
        )?
        else {
            return Ok(None);
        };
        let mut read_past = past_domain;
        if let Some(span) = grid {
            let uv = section.uv_pos(side_of(span.rail));
            let outside = off(classify(k, target, span.face, uv, target.tolerance())?);
            if !span.trim(&mut kept, i, middle, outside) {
                return Ok(None);
            }
            if outside {
                // Check the discarded section against the continued surface.
                // Clamping its contact to the face would test a different ball.
                let Some(past) = read_past.get_mut(span.rail) else {
                    return Err(defect(SOLVER_OFFSETS, SM_ERR_NULL_POINTER));
                };
                *past = true;
            }
        }
        if !is_ball_at(k, target, solver, offsets, read_past, curve, t, &section)? {
            return Ok(None);
        }
        // A discarded section can seed the next solve, but is never
        // a witness for coverage or offset regularity.
        if kept.contains(&i) {
            previous_outside = None;
            out.push(section);
        } else {
            previous_outside = Some(section);
        }
    }
    Ok(Some(out))
}

/// Whether `section`, solved by `solver` at `t` along `curve` (its filleted edge's curve), is
/// the ball there: the two sides' offset points at its contacts (the ball's centre as each
/// side's offset gives it) agree, the centre lies on the plane through the edge's point square
/// to the edge, and each contact lies the ball's radius `|offsets[rail]|` from the centre, all
/// within the solver's fit tolerance (at least the body's). A solve can stop where the faces'
/// offsets, extended as the trace extends them, are no longer the offsets by the ball (a side
/// round about as wide as the ball, as on #2652's twisted disc); the section it returns then
/// misses the plane and the radius, and nothing is judged from it.
///
/// Each rail's contact is read as [`contact_at`] reads it, past its base's domain where
/// `past_domain` says.
///
/// # Errors
/// Those of the evaluations.
#[allow(clippy::too_many_arguments)]
pub(super) fn is_ball_at(
    k: &Kernel,
    target: &Brep,
    solver: &mut SolverObject,
    offsets: &[f64; 2],
    past_domain: [bool; 2],
    curve: &Curve,
    t: f64,
    section: &TsectPnt,
) -> Result<bool> {
    let pv = curve.evaluate(k, t, 1, true, false)?;
    let (Some(&point), Some(&tangent)) = (pv.first(), pv.get(1)) else {
        return Ok(false);
    };
    let length = tangent.length();
    if length.is_nan() || length <= EFF_ZERO {
        return Ok(false);
    }
    let normal = tangent.unitize()?;
    let tol = solver.base().approx_tol_3d.max(target.tolerance());
    if !tol.is_finite() {
        return Ok(false);
    }
    let mut centres = [Point3::default(); 2];
    for (rail, centre) in centres.iter_mut().enumerate() {
        let uv = section.uv_pos(side_of(rail));
        let Some(slot) = solver.base().surface(rail)? else {
            return Ok(false);
        };
        let contact = contact_at(
            k,
            &slot.surface.surface,
            uv,
            past_domain.get(rail) == Some(&true),
        )?;
        *centre = crate::blend::fillet_solver::p2::eval_offset(k, solver.base_mut(), rail, uv)?;
        let radius = offsets.get(rail).map_or(f64::NAN, |o| o.abs());
        let miss = ((*centre - contact).length() - radius).abs();
        if miss.is_nan() || miss > tol {
            return Ok(false);
        }
    }
    let [c0, c1] = centres;
    Ok((c0 - c1).length() <= tol && (c0 - point).dot(normal).abs() <= tol)
}

/// A rail's contact: its offset surface's base point at `uv`, read past the base's domain as
/// the offset is extended. Where the rail may roll onto a sharp far edge (`onto_edge`) every
/// way: a ball held past the sharp end of its face touches the base's extension there.
/// Otherwise only round a periodic direction (`OffsetSurface::is_periodic`), which the
/// extension wraps, so past the seam the base is itself; in any other direction `uv` is held to
/// the domain, so a contact past the surface's end is read at the end and a ball touching the
/// extension there misses it ([`is_ball_at`]). A closed surface whose seam is only C0 is not
/// periodic: the extension does not wrap it but runs on past the seam, as past an open end.
/// That extension is no face of the body: a round of a chain can touch an open round's
/// extension a hair past the smooth edge it ends at, where the next round of the chain crosses
/// back onto the round itself; rolled onto the face beyond, its rail would end at that round,
/// which the acceptance ([`rail_within_face`]) refuses, while the trace on the extension builds
/// it (#26014).
///
/// # Errors
/// Those of the domain and the evaluation.
pub(super) fn contact_at(
    k: &Kernel,
    offset: &crate::surface::offset_surface::OffsetSurface,
    uv: Point2,
    onto_edge: bool,
) -> Result<Point3> {
    let mut at = uv;
    if !onto_edge {
        let domain = offset.base_surface().natural_uv_domain_with_nurb(k)?;
        let [periodic_u, periodic_v] = offset.is_periodic();
        if periodic_u == 0 {
            at.x = at.x.max(domain.min().x).min(domain.max().x);
        }
        if periodic_v == 0 {
            at.y = at.y.max(domain.min().y).min(domain.max().y);
        }
    }
    offset.base_point_extending_for_call(k, at)
}

/// How `uv` on `face`'s surface classifies against the face, within `tolerance`: in it, on its
/// boundary, or off it (`Unknown` or `Nothing`).
pub(super) fn classify(
    k: &Kernel,
    target: &mut Brep,
    face: FaceId,
    uv: Point2,
    tolerance: f64,
) -> Result<PointClassType> {
    let mut class = PointClassification::<EntityRef>::new(tolerance);
    crate::query::face::p2::point_classify(
        k,
        target,
        face,
        uv,
        &mut class,
        crate::query::face::p2::PointClassifyOptions {
            src_zone_tol_3d: tolerance,
            do_boundary_intersections: true,
            use_uv_classification: true,
            ..crate::query::face::p2::PointClassifyOptions::default()
        },
    )?;
    Ok(class.point_class())
}

/// The section side of rail `rail` (0 the first).
pub(super) fn side_of(rail: usize) -> SrfIndex {
    if rail == 0 {
        SrfIndex::First
    } else {
        SrfIndex::Second
    }
}

/// Whether a point classified `class` lies off the face.
pub(super) fn off(class: PointClassType) -> bool {
    matches!(class, PointClassType::Unknown | PointClassType::Nothing)
}

/// A probe's result: a failure (a solve, a classification or a query that errs) finds nothing,
/// and only [`SolidError::Unported`] and a cancellation are passed on.
fn probe<T>(result: Result<T>) -> Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// Not upstream (T-4583): whether a rail of a round of several lies past its face all along
/// the round's edge ([`sides_wholly_off`]), beyond a smooth far edge of that face, while it would
/// end at an open end of the round's edge (a vertex no other round's edge has, `ends` being each
/// round's edge's vertices and `i` this round's) where no face but the round's own two meets any
/// face beyond such an edge (shares an edge with it; a face beyond at the vertex itself counts as
/// met). A convex round only. Rolled onto the face beyond, or not, the round then has no face to
/// end on there: the faces that cut its end off do not reach the face its rail lies over (it
/// would have to roll on that face and back onto the face it rolled off past the vertex, which
/// is not built yet). Then the largest radius of the ball at which that rail does not lie past
/// its face all along the edge (by bisection on the ball's radius, [`LIMIT_BISECTIONS`] steps of
/// [`sides_wholly_off`]); `None` otherwise. The solver is as before after.
///
/// # Errors
/// Those of the topology queries; [`SolidError::Unported`] and a cancellation from the probes;
/// those of setting the ball's radius.
fn rolled_end_unbuilt(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    inputs: &Inputs,
    i: usize,
    ends: Option<&[Vec<VertexId>]>,
) -> Result<Option<f64>> {
    let Some(ends) = ends else {
        return Ok(None);
    };
    if inputs.chamfer {
        return Ok(None);
    }
    let own = inputs.offsets.iter().fold(0.0_f64, |m, d| m.max(d.abs()));
    if own.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
        return Ok(None);
    }
    let mut open_ends: Vec<(VertexId, Vec<FaceId>, Vec<FaceId>)> = Vec::new();
    for v in edge::vertices(target, inputs.edge, None)?
        .into_iter()
        .flatten()
    {
        let shared = ends
            .iter()
            .enumerate()
            .any(|(j, others)| j != i && others.contains(&v));
        if shared {
            continue;
        }
        let at_v = crate::topology::vertex::faces(target, v)?;
        let end_faces: Vec<FaceId> = at_v
            .iter()
            .copied()
            .filter(|f| !inputs.faces.contains(f))
            .collect();
        if !end_faces.is_empty() {
            open_ends.push((v, at_v, end_faces));
        }
    }
    if open_ends.is_empty() {
        return Ok(None);
    }
    // the sides whose face has a smooth far edge onto a face that no end face meets, found from
    // the topology before any section is solved
    let mut sides_unbuilt = [false; 2];
    for (rail, &face) in inputs.faces.iter().enumerate() {
        let mut beyond: Vec<FaceId> = Vec::new();
        for e in face_p4::edges(target, face, None, false, None)? {
            if e == inputs.edge {
                continue;
            }
            let Some((true, _)) = probe(test_manifold_tangent_rollover(
                k,
                target,
                e,
                inputs.tangency,
            ))?
            else {
                continue;
            };
            beyond.extend(
                edge::faces(target, e, None)?
                    .into_iter()
                    .filter(|&f| f != face),
            );
        }
        if beyond.is_empty() {
            continue;
        }
        for (_, at_v, end_faces) in &open_ends {
            if beyond.iter().any(|f| at_v.contains(f)) {
                continue;
            }
            let mut meets = false;
            for &f in end_faces {
                for e in face_p4::edges(target, f, None, false, None)? {
                    if edge::faces(target, e, None)?
                        .iter()
                        .any(|g| beyond.contains(g))
                    {
                        meets = true;
                    }
                }
            }
            if !meets {
                if let Some(side) = sides_unbuilt.get_mut(rail) {
                    *side = true;
                }
            }
        }
    }
    if !sides_unbuilt.contains(&true) {
        return Ok(None);
    }
    // a convex round only: a concave one whose contact runs off over a sharp cliff is the cliff
    // overflow's (its test builds edge uses' UV trims: asked on a copy)
    let mut copy = target.clone_standing_for_self()?;
    if !edge_bounds_material(&copy, inputs.edge)? || is_concave_edge(k, &mut copy, inputs.edge)? {
        return Ok(None);
    }
    // a side so placed whose rail lies past its face all along the edge
    let saved = solver.base().clone();
    let off = probe(sides_wholly_off(k, target, solver, inputs, false));
    *solver.base_mut() = saved.clone();
    let Some(Some(sides)) = off? else {
        return Ok(None);
    };
    let unbuilt = (0..2).find(|&rail| {
        sides_unbuilt.get(rail) == Some(&true) && sides.wholly_off.get(rail) == Some(&true)
    });
    let Some(rail) = unbuilt else {
        return Ok(None);
    };
    let mut lo = 0.0_f64;
    let mut hi = own;
    for _ in 0..LIMIT_BISECTIONS {
        let mid = 0.5 * (lo + hi);
        if !set_ball_radius(solver, mid)? {
            break;
        }
        let trial = Inputs {
            edge: inputs.edge,
            faces: inputs.faces,
            offsets: inputs.offsets.map(|d| d * (mid / own)),
            tangency: inputs.tangency,
            chamfer: inputs.chamfer,
        };
        let off = probe(sides_wholly_off(k, target, solver, &trial, false));
        *solver.base_mut() = saved.clone();
        let rolls = matches!(off?, Some(Some(ref s)) if s.wholly_off.get(rail) == Some(&true));
        if rolls {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    set_ball_radius(solver, own)?;
    *solver.base_mut() = saved;
    Ok(Some(lo))
}

/// The bisection steps of [`rolled_end_unbuilt`] on the ball's radius.
const LIMIT_BISECTIONS: usize = 40;

/// The faces `solver`'s ball rolls onto across a smooth far edge of the face on each side, the
/// whole length of its edge, or `None` on a side where it touches its own face.
///
/// The ball's section is solved at the ends of the edge and [`SAMPLES`] - 1 points between
/// ([`ball_section_at`], on the faces' surfaces extended as the trace extends them). A side
/// rolls over when its contact lies off its face (`inputs.faces`) at every one, and some edge of
/// that face, tangent to the face beyond within `inputs.tangency`
/// (`sm_TestManifoldTangentRollover`), has a face beyond that carries the ball at every one
/// ([`carried`]). At a grid the Join can move and shorten that span ([`grid_rollover`]).
/// The first such edge in the face's edge order is taken. Where both sides roll
/// over, the ball rolled on both faces beyond together must be carried too, or neither side
/// rolls. The ball is solved only while a side with a tangent edge may still roll over (none
/// where neither face has one), a probe that fails finds no rollover ([`probe`]), and the solver
/// is as before after.
///
/// # Errors
/// [`SolidError::Unported`] and a cancellation from the probes; those of restoring the solver
/// after a trial.
fn rails_wholly_past(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    inputs: &Inputs,
    onto_edge_only: bool,
    ends: Option<&[Vec<VertexId>]>,
    grids: &mut Vec<GridEnd>,
) -> Result<[Option<Rollover>; 2]> {
    let none = [None, None];
    // the section solves set the solver's trace state: it is put back after the probe
    solver.base_mut().grid_join = None;
    let saved = solver.base().clone();
    let probed = probe(sides_wholly_off(k, target, solver, inputs, onto_edge_only));
    *solver.base_mut() = saved;
    let Some(Some(sides)) = probed? else {
        return Ok(none);
    };
    // a trial rolling onto an edge runs on a copy: its classifications build edge uses' UV trims
    let mut copy: Option<Brep> = None;
    let mut out = none;
    for (rail, (slot, found)) in out.iter_mut().zip(&sides.candidates).enumerate() {
        if sides.wholly_off.get(rail) != Some(&true) {
            continue;
        }
        for &rollover in found {
            let mut trial = none;
            if let Some(side) = trial.get_mut(rail) {
                *side = Some(rollover);
            }
            let on: &mut Brep = if rollover.onto_edge {
                copy_of(&mut copy, target)?
            } else {
                &mut *target
            };
            if carried(k, on, solver, inputs, &sides, None, trial)? {
                *slot = Some(rollover);
                break;
            }
        }
    }
    if out.iter().all(Option::is_some) {
        let on: &mut Brep = if out.iter().flatten().any(|r| r.onto_edge) {
            copy_of(&mut copy, target)?
        } else {
            &mut *target
        };
        if !carried(k, on, solver, inputs, &sides, None, out)? {
            return Ok(none);
        }
    }
    if out.iter().all(Option::is_none) && !inputs.chamfer && !onto_edge_only {
        if let Some(ends) = ends {
            if let Some((trial, join)) =
                grid_rollover(k, target, solver, inputs, &sides, ends, grids)?
            {
                solver.base_mut().grid_join = Some(join);
                return Ok(trial);
            }
        }
    }
    Ok(out)
}

/// A round on the triangle runs from `at` to `far`. The round
/// attached at `at` crosses the other seam.
struct GridEnd {
    grid: VertexId,
    at: VertexId,
    far: VertexId,
    near: bool,
    shared: bool,
}

/// Temporary query zones belong to this session. A failed operation
/// or preview must give the borrowed body back with its original zones.
#[derive(Debug, Default)]
pub(super) struct GridZones {
    applied: f64,
    vertices: Vec<(VertexId, f64)>,
    edges: Vec<(EdgeId, f64)>,
}

impl GridZones {
    pub(super) fn restore(&mut self, b: &mut Brep) {
        let tol = self.applied;
        for (v, old) in self.vertices.drain(..) {
            if let Ok(rec) = b.vertex_mut(v) {
                if rec.tolerance == tol {
                    rec.tolerance = old;
                }
            }
        }
        for (e, old) in self.edges.drain(..) {
            if let Ok(rec) = b.edge_mut(e) {
                if rec.tolerance == tol {
                    rec.tolerance = old;
                }
            }
        }
    }

    fn refine(&mut self, k: &Kernel, b: &mut Brep, grid: VertexId, shared: bool) -> Result<()> {
        use crate::topology::{edgeuse::p3::edge_faces_within, vertex};
        let tol = b.tolerance();
        let grid_tol = vertex::tolerance(b, grid)?;
        if self.applied != 0. && self.applied != tol {
            return Ok(());
        }
        self.applied = tol;
        if vertex::max_gap_3d(k, b, grid, None, Some(tol / 2.))?
            .is_none_or(|m| !m.gap.length().is_finite() || m.gap.length() > tol / 2.)
        {
            return Ok(());
        }
        let edges = vertex::edges(b, grid, None)?;
        for &e in &edges {
            if edge::tolerance(b, e)? <= tol {
                continue;
            }
            if !edge_faces_within(k, b, e, tol)? {
                return Ok(());
            }
            let (Some(a), Some(z)) = edge::start_end_vertices(b, e)? else {
                return Ok(());
            };
            let Some(curve) = edge::curve(b, e)? else {
                return Ok(());
            };
            let ivl = edge::interval(b, e)?;
            for (v, param) in [(a, ivl.min()), (z, ivl.max())] {
                let Some(err) = curve.point_error_bound(param) else {
                    return Ok(());
                };
                let gap = curve
                    .evaluate_point(k, param)?
                    .distance(vertex::point(b, v)?)
                    + 3_f64.sqrt() * err;
                let zone = if v == grid && !shared {
                    grid_tol.min(tol)
                } else {
                    vertex::tolerance(b, v)?
                };
                if !gap.is_finite() || gap > tol + zone {
                    return Ok(());
                }
            }
        }
        if !shared && grid_tol > tol {
            self.vertices.push((grid, grid_tol));
            vertex::set_tolerance(b, grid, tol, false, false)?;
        }
        for e in edges {
            let old = edge::tolerance(b, e)?;
            if old > tol {
                self.edges.push((e, old));
                edge::set_tolerance(b, e, tol, false, false)?;
            }
        }
        Ok(())
    }
}

/// The derivatives `0..=order` of `curve` at `t`, read on the piece
/// ahead in the direction of travel `sense`: toward higher parameters
/// where it is positive, toward lower ones otherwise. They only differ
/// where `t` is a knot the curve is not smooth across. There
/// `Curve::evaluate`'s `from_left` takes the span that *starts* at `t`
/// ([`KnotSide::Left`]: the knot is the span's left end), the one
/// toward higher parameters. The derivatives are not turned: multiply
/// the odd ones by `sense` for the direction of travel.
pub(super) fn derivatives_ahead(
    k: &Kernel,
    curve: &Curve,
    t: f64,
    order: usize,
    sense: f64,
) -> Result<Vec<Vec3>> {
    curve.evaluate(k, t, order, sense > 0., false)
}

/// The last sample on a short rail can miss the part on the original
/// support just before a four-edge crossing. Check which side owns the
/// Join at the grid itself. Place the ball there on the original support
/// and measure its centre against the other offset. Return the signed
/// distance and its slope along the continuation. Away from the grid
/// the magnitude must decrease in the proposed direction. This is only
/// a direction test. The end solve and the trimmed-rail check still have
/// to prove the proposed rollover.
fn grid_contact(
    k: &Kernel,
    target: &Brep,
    inputs: &Inputs,
    rail: usize,
    grid: VertexId,
    continuation: EdgeId,
) -> Result<Option<(f64, f64, f64)>> {
    let Some(curve) = edge::evaluation_curve(target, continuation)? else {
        return Ok(None);
    };
    let ivl = edge::interval(target, continuation)?;
    let (a, b) = edge::start_end_vertices(target, continuation)?;
    let (t, sense) = if a == Some(grid) {
        (ivl.min(), 1.0)
    } else if b == Some(grid) {
        (ivl.max(), -1.0)
    } else {
        return Ok(None);
    };
    let values = derivatives_ahead(k, &curve, t, 2, sense)?;
    let derivative = values
        .get(1)
        .ok_or_else(|| defect("the continuation returned no tangent", SM_ERR))?;
    let Some(tangent) = crate::geom::certified::unit(*derivative * sense) else {
        return Ok(None);
    };
    let project = |side: usize, p: Point3| -> Result<Option<(Point3, Vec3)>> {
        let (Some(&face), Some(&offset)) = (inputs.faces.get(side), inputs.offsets.get(side))
        else {
            return Err(defect(SOLVER_OFFSETS, SM_ERR_NULL_POINTER));
        };
        let Some(surface) = crate::topology::face::p2::surface(target, face)? else {
            return Ok(None);
        };
        let domain = surface.natural_uv_domain_with_nurb(k)?;
        let foot = surface.drop_point::<NoObject>(k, p, &domain, &DropPointOptions::default())?;
        if !foot.success {
            return Ok(None);
        }
        let normal = surface.evaluate_normal(k, foot.result_uv, KnotSide::Left, KnotSide::Left)?;
        let base = surface.evaluate_point(k, foot.result_uv)?;
        Ok(Some((base + normal * offset, normal)))
    };
    let point = crate::topology::vertex::point(target, grid)?;
    let Some((centre, base_normal)) = project(rail, point)? else {
        return Ok(None);
    };
    let Some((opposite, normal)) = project(1 - rail, centre)? else {
        return Ok(None);
    };
    // Estimate the travel of the contact on the seam, not the
    // travel of the ball centre. In the seam direction the speed
    // of the offset is scaled by 1 - offset * normal curvature.
    let second = values
        .get(2)
        .ok_or_else(|| defect("the continuation returned no second derivative", SM_ERR))?;
    let curvature = second.dot(base_normal) / derivative.length_squared();
    let offset = *inputs
        .offsets
        .get(rail)
        .ok_or_else(|| defect(SOLVER_OFFSETS, SM_ERR_NULL_POINTER))?;
    let speed = (1. - offset * curvature).abs();
    let slope = tangent.dot(normal);
    let d = (centre - opposite).dot(normal);
    Ok(Some((d, slope, speed * slope.abs())))
}

/// A short round can lose its triangular support entirely. Its side edge
/// ends at a four-edge grid. On the other side of that grid the adjacent
/// round changes support partway along its rail. The Join moves to the
/// continuation of the side edge. The original end section then belongs
/// to the adjacent round, not to this one.
///
/// Only propose the change when the original rail was wholly off, both
/// ends are joined and the new face carries a connected span through
/// the middle from the retained end. The new end must solve on the continuation.
/// As for every sampled proposal,
/// the complete trimmed rail is checked by `rolled_rails_on_their_faces`.
fn grid_rollover(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    inputs: &Inputs,
    sides: &Sides,
    ends: &[Vec<VertexId>],
    grids: &mut Vec<GridEnd>,
) -> Result<Option<([Option<Rollover>; 2], GridJoin)>> {
    let (Some(a), Some(b)) = edge::start_end_vertices(target, inputs.edge)? else {
        return Ok(None);
    };
    if a == b
        || [a, b]
            .iter()
            .any(|v| ends.iter().filter(|pair| pair.contains(v)).count() != 2)
    {
        return Ok(None);
    }
    for (rail, (&face, candidates)) in inputs.faces.iter().zip(&sides.candidates).enumerate() {
        if sides.wholly_off.get(rail) != Some(&true)
            || candidates.len() != 2
            || face_p4::edges(target, face, None, false, None)?.len() != 3
        {
            continue;
        }
        for r in candidates.iter().filter(|r| !r.onto_edge) {
            let Some(other) = candidates.iter().find(|c| !c.onto_edge && c.edge != r.edge) else {
                continue;
            };
            let (Some(u), Some(v)) = edge::start_end_vertices(target, r.edge)? else {
                continue;
            };
            let grid = if [a, b].contains(&u) {
                v
            } else if [a, b].contains(&v) {
                u
            } else {
                continue;
            };
            if [a, b].contains(&grid)
                || crate::topology::vertex::edges(target, grid, None)?.len() != 4
            {
                continue;
            }
            let Some(from) = edge::edgeuse_of_face(target, other.edge, Some(face))? else {
                continue;
            };
            let Some(beyond) = crate::blend::blend_corner::end::side_edgeuse_across_rolled_edge(
                k,
                target,
                from,
                grid,
                Some(r.face),
                inputs.tangency,
            )?
            else {
                continue;
            };
            let Some(to) = eu1::radial(target, beyond)? else {
                continue;
            };
            let Some(next) = eu1::edge(target, to)? else {
                continue;
            };
            let Some((distance, slope, speed)) = grid_contact(k, target, inputs, rail, grid, next)?
            else {
                continue;
            };
            if !distance.is_finite() || !slope.is_finite() {
                return Err(defect("non-finite offset at a tangent grid", SM_ERR));
            }
            // The outgoing corner has two seams. The incoming
            // seam r.edge is tangent to the second of them, but
            // can be straight where its continuation is curved.
            let Some(corner_face) = eu1::face(target, beyond)? else {
                continue;
            };
            let corner_edges = crate::topology::vertex::edges(target, grid, Some(corner_face))?;
            let [first, second] = corner_edges.as_slice() else {
                continue;
            };
            let exit = if *first == next {
                *second
            } else if *second == next {
                *first
            } else {
                continue;
            };
            let Some((_, across, across_speed)) =
                grid_contact(k, target, inputs, rail, grid, exit)?
            else {
                continue;
            };
            let near =
                distance.abs() <= solver.base().approx_tol_3d + edge::tolerance(target, r.edge)?;
            let (at, far) = if [u, v].contains(&a) { (b, a) } else { (a, b) };
            if !speed.is_finite() || !across_speed.is_finite() {
                return Err(defect("non-finite travel at a tangent grid", SM_ERR));
            }
            // Never share if the second contact is already beyond
            // the combined query zones of the grid and the seam at
            // part precision. The incoming vertex can still carry a
            // much wider fit from an earlier round.
            let shared = distance.abs() <= EFF_ZERO
                || (distance.abs() <= target.tolerance()
                    && distance.abs() <= 2. * target.tolerance() * speed.min(across_speed)
                    && distance.abs()
                        <= crate::topology::vertex::tolerance(target, grid)?
                            * slope.abs().min(across.abs()));
            let end = GridEnd {
                grid,
                at,
                far,
                near,
                shared,
            };
            if !shared {
                // On either side of the crossing the rail and seam can be
                // closer than their combined fit. Resolve the short section
                // at the part tolerance before tracing the joined rounds.
                if distance * slope >= 0. {
                    grids.push(end);
                    continue;
                }
            }
            let mut trial = [None, None];
            let Some(slot) = trial.get_mut(rail) else {
                continue;
            };
            *slot = Some(*r);
            // The moving Join can pass several of the old sections.
            let span = GridSpan {
                rail,
                face: r.face,
                join_at_start: ![u, v].contains(&a),
            };
            if carried(k, target, solver, inputs, sides, Some(span), trial)? {
                grids.push(end);
                return Ok(Some((
                    trial,
                    GridJoin {
                        grid,
                        shared,
                        from,
                        to,
                    },
                )));
            }
        }
    }
    Ok(None)
}

/// The sides of a round whose ball's contact lies off its face at every section, with each
/// side's candidate edges to roll over.
struct Sides {
    /// The filleted edge's curve.
    curve: Curve,
    /// The edge parameters of the sections.
    ts: Vec<f64>,
    /// Each side's edges of its face but the filleted one, tangent to the face beyond within
    /// the tangency tolerance, in the face's edge order.
    candidates: [Vec<Rollover>; 2],
    /// Whether each side's contact lies off its face at every section.
    wholly_off: [bool; 2],
    /// Whether only rolls onto an edge were looked for: a lone round the closed form leaves
    /// unrolled, with a sharp far edge ([`sharp_far_edge`]).
    onto_edge_only: bool,
    /// Whether each side may roll onto a sharp far edge, so its contact is read past its
    /// base's domain ([`is_ball_at`]).
    onto: [bool; 2],
}

/// Whether the non-tangent edge `e` is convex on its material side, so the round may roll onto it.
///
/// # Errors
/// Those of the concavity test.
fn convex_far_edge(k: &Kernel, target: &mut Brep, e: EdgeId) -> Result<bool> {
    Ok(edge_bounds_material(target, e)? && !is_concave_edge(k, target, e)?)
}

/// `copy`, made from `target` at its first use.
///
/// # Errors
/// Those of the geometry copies.
fn copy_of<'c>(copy: &'c mut Option<Brep>, target: &Brep) -> Result<&'c mut Brep> {
    match copy {
        Some(b) => Ok(b),
        slot @ None => Ok(slot.insert(target.clone_standing_for_self()?)),
    }
}

/// Whether the round's own edge is concave on its material side; only then may it roll onto an edge.
///
/// # Errors
/// Those of the concavity test.
fn own_edge_concave(k: &Kernel, target: &mut Brep, inputs: &Inputs) -> Result<bool> {
    Ok(edge_bounds_material(target, inputs.edge)? && is_concave_edge(k, target, inputs.edge)?)
}

/// Whether a face of `inputs` has a sharp convex far edge the round may roll onto: a
/// non-tangent edge with a face beyond, convex as seen from the round ([`convex_far_edge`]),
/// for a concave round only.
///
/// # Errors
/// Those of the topology queries and the tangency and convexity tests.
fn sharp_far_edge(k: &Kernel, target: &Brep, inputs: &Inputs) -> Result<bool> {
    // its tests build edge uses' UV trims, which a round that does not roll leaves as they were
    let mut copy = target.clone_standing_for_self()?;
    let target = &mut copy;
    if !own_edge_concave(k, target, inputs)? {
        return Ok(false);
    }
    for &face in &inputs.faces {
        for e in face_p4::edges(target, face, None, false, None)? {
            if e == inputs.edge {
                continue;
            }
            let Some((tangent, _)) = probe(test_manifold_tangent_rollover(
                k,
                target,
                e,
                inputs.tangency,
            ))?
            else {
                continue;
            };
            let has_beyond = edge::faces(target, e, None)?.iter().any(|&f| f != face);
            if !tangent && has_beyond && convex_far_edge(k, target, e)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// [`rails_wholly_past`]'s first probe: each side's candidates, and whether its contact lies
/// off its face at every section; `None` where no side with a candidate has it so (or the edge
/// has no curve, or a section is not found or is not the ball there, [`is_ball_at`]).
///
/// # Errors
/// Those of the section solves, the classifications and the topology queries.
fn sides_wholly_off(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    inputs: &Inputs,
    onto_edge_only: bool,
) -> Result<Option<Sides>> {
    let Some(curve) = edge::evaluation_curve(target, inputs.edge)? else {
        return Ok(None);
    };
    let ivl = edge::interval(target, inputs.edge)?;
    let ts: Vec<f64> = (0..=SAMPLES)
        .map(|i| ivl.evaluate(f64::from(i) / f64::from(SAMPLES)))
        .collect();
    // the concavity tests build edge uses' UV trims: asked on a copy, made at the first
    let mut copy: Option<Brep> = None;
    let mut concave: Option<bool> = None;
    let mut candidates: [Vec<Rollover>; 2] = [Vec::new(), Vec::new()];
    for (found, &face) in candidates.iter_mut().zip(&inputs.faces) {
        for e in face_p4::edges(target, face, None, false, None)? {
            if e == inputs.edge {
                continue;
            }
            let Some((tangent, opposite_normals)) = probe(test_manifold_tangent_rollover(
                k,
                target,
                e,
                inputs.tangency,
            ))?
            else {
                continue;
            };
            let Some(&beyond) = edge::faces(target, e, None)?.iter().find(|&&f| f != face) else {
                continue;
            };
            if !tangent {
                // a chamfer rolls over smooth edges only (`Inputs::chamfer`)
                if inputs.chamfer {
                    continue;
                }
                let copy = copy_of(&mut copy, target)?;
                let own = match concave {
                    Some(c) => c,
                    None => *concave.insert(own_edge_concave(k, copy, inputs)?),
                };
                if !own || !convex_far_edge(k, copy, e)? {
                    continue;
                }
                found.push(Rollover {
                    edge: e,
                    face: beyond,
                    opposite_normals: false,
                    prismatic_beyond: false,
                    onto_edge: true,
                });
                continue;
            }
            found.push(Rollover {
                edge: e,
                face: beyond,
                opposite_normals,
                prismatic_beyond: false,
                onto_edge: false,
            });
        }
    }
    // a face with a smooth far edge rolls over it; a sharp one is rolled onto only where it has none
    for found in &mut candidates {
        if onto_edge_only {
            found.retain(|r| r.onto_edge);
        } else if found.iter().any(|r| !r.onto_edge) {
            found.retain(|r| !r.onto_edge);
        }
    }
    if candidates.iter().all(Vec::is_empty) {
        return Ok(None);
    }
    let tolerance = target.tolerance();
    // a side rolling onto an edge is classified on the copy, and the sections too where no side
    // rolls over a smooth edge: the classifications build edge uses' UV trims
    let onto = candidates
        .each_ref()
        .map(|found| found.iter().any(|r| r.onto_edge));
    let over_smooth = candidates.iter().flatten().any(|r| !r.onto_edge);
    if onto_edge_only && k.fixes.fillet_trace_reaches_rails {
        let on: &mut Brep = if over_smooth {
            &mut *target
        } else {
            copy_of(&mut copy, target)?
        };
        super::trace_reach::extend_trace_to_its_rails(k, on, solver)?;
    }
    // the ball's own sections, solved one at a time while a side with candidates may still
    // have its contact off its face at every one
    let mut wholly_off = candidates.each_ref().map(|found| !found.is_empty());
    let mut previous: Option<TsectPnt> = None;
    for &t in &ts {
        k.check_cancelled(OP)?;
        let on: &mut Brep = if over_smooth {
            &mut *target
        } else {
            copy_of(&mut copy, target)?
        };
        // on the trace's domain, as in [`sections`]
        let Some(section) = ball_section_at(
            k,
            on,
            solver,
            &curve,
            t,
            previous.as_ref(),
            SeamDomain::Extended,
        )?
        else {
            return Ok(None);
        };
        if !is_ball_at(k, on, solver, &inputs.offsets, onto, &curve, t, &section)? {
            return Ok(None);
        }
        for (rail, (off_face, &face)) in wholly_off.iter_mut().zip(&inputs.faces).enumerate() {
            if *off_face {
                let on: &mut Brep = if onto.get(rail) == Some(&true) {
                    copy_of(&mut copy, target)?
                } else {
                    &mut *target
                };
                *off_face = off(classify(
                    k,
                    on,
                    face,
                    section.uv_pos(side_of(rail)),
                    tolerance,
                )?);
            }
        }
        if wholly_off.iter().all(|&w| !w) {
            return Ok(None);
        }
        previous = Some(section);
    }
    Ok(Some(Sides {
        curve,
        ts,
        candidates,
        wholly_off,
        onto_edge_only,
        onto,
    }))
}

/// Whether the faces beyond carry the ball rolled on them on the sides `rollovers` names, at
/// each retained section: solved with each such side's offset surface on its face
/// beyond's surface (its sign following the normals across the edge), each such side's contact
/// lies on that face, and that face's offset by the ball does not fold there ([`offset_folds`]).
/// A trial that fails is not carried ([`probe`]). The solver is as before after.
///
/// # Errors
/// [`SolidError::Unported`] and a cancellation from the trial; those of saving and restoring
/// the solver's offset surfaces.
fn carried(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    inputs: &Inputs,
    sides: &Sides,
    grid: Option<GridSpan>,
    rollovers: [Option<Rollover>; 2],
) -> Result<bool> {
    let saved = solver.base().offsets_data()?;
    let saved_rolled = solver.base().rolled_faces;
    let saved_edges = solver.base().rolled_edges;
    let trial = probe(carried_rolled(
        k, target, solver, inputs, sides, grid, rollovers,
    ));
    solver.base_mut().set_offsets_data(&saved)?;
    solver.base_mut().rolled_faces = saved_rolled;
    solver.base_mut().rolled_edges = saved_edges;
    Ok(trial?.unwrap_or(false))
}

/// The support a rail rolls onto an edge on, with the rollover it takes (its sign from the
/// support's offset), or `None` where the edge's pipe has none ([`edge_pipe_support`]).
///
/// # Errors
/// Those of [`edge_pipe_support`].
fn onto_edge_roll(
    k: &Kernel,
    target: &Brep,
    inputs: &Inputs,
    rail: usize,
    rollover: Rollover,
) -> Result<Option<(Surface, FanParameter, Rollover)>> {
    let Some(support) = edge_pipe_support(k, target, inputs, rail, rollover)? else {
        return Ok(None);
    };
    let Some(&offset) = inputs.offsets.get(rail) else {
        return Ok(None);
    };
    let opposite_normals = support.offset * offset < 0.0;
    Ok(Some((
        support.surface,
        support.fan,
        Rollover {
            opposite_normals,
            ..rollover
        },
    )))
}

/// The use of `face` whose side is a void region (the side its outward normal points to).
///
/// # Errors
/// Those of the topology queries.
fn void_faceuse(target: &Brep, face: FaceId) -> Result<Option<FaceuseId>> {
    let (first, mate) = crate::topology::face::p2::faceuses(target, face)?;
    for faceuse in [first, mate].into_iter().flatten() {
        let Some(shell) = target.faceuse(faceuse)?.shell else {
            continue;
        };
        let Some(region) = crate::topology::shell::shell_region(target, shell)? else {
            continue;
        };
        if target.region(region)?.is_void() != 0 {
            return Ok(Some(faceuse));
        }
    }
    Ok(None)
}

/// The pipe about `rollover.edge` as `rail`'s support: its fan runs from the faces' outward
/// normals at the edge's middle, the rolled-off face `inputs.faces[rail]` and `rollover.face`
/// (`None` where a face has no surface or the drop fails), with those normals.
fn edge_pipe_support(
    k: &Kernel,
    target: &Brep,
    inputs: &Inputs,
    rail: usize,
    rollover: Rollover,
) -> Result<Option<EdgeSupport>> {
    let Some(curve) = edge::evaluation_curve(target, rollover.edge)? else {
        return Ok(None);
    };
    let ivl = edge::interval(target, rollover.edge)?;
    let at = ivl.evaluate(0.5);
    let middle = curve.evaluate_point(k, at)?;
    let (Some(&offset), Some(&rolled_off)) = (inputs.offsets.get(rail), inputs.faces.get(rail))
    else {
        return Ok(None);
    };
    let mut normals = [Vec3::UNDEF; 2];
    for (normal, face) in normals.iter_mut().zip([rolled_off, rollover.face]) {
        let Some(surface) = crate::topology::face::p2::surface(target, face)? else {
            return Ok(None);
        };
        let domain = surface.natural_uv_domain_with_nurb(k)?;
        let dropped =
            surface.drop_point::<NoObject>(k, middle, &domain, &DropPointOptions::default())?;
        if !dropped.success {
            return Ok(None);
        }
        let Some(away) = void_faceuse(target, face)? else {
            return Ok(None);
        };
        *normal = face_normal_at_uv(k, target, face, dropped.result_uv, away)?.value;
    }
    let Some(support) = edge_support(k, &curve, ivl, normals, at, offset.abs())? else {
        return Ok(None);
    };
    Ok(Some(support))
}

/// Whether the direction `to` lies in the fan between the unit normals `n0` and `n1`, each
/// at least `tol` radians from it.
///
/// # Errors
/// Those of the unit direction of `to` (a zero vector).
fn in_fan(to: Vec3, n0: Vec3, n1: Vec3, tol: f64) -> Result<bool> {
    let d = to.unitize()?;
    let angle = |a: Vec3, b: Vec3| crate::math::det::acos(a.dot(b).clamp(-1.0, 1.0));
    let (a0, a1, a01) = (angle(d, n0), angle(d, n1), angle(n0, n1));
    Ok(a0 >= tol && a1 >= tol && (a0 + a1 - a01).abs() <= tol)
}

/// [`carried`]'s trial, which leaves the solver rolled on the faces beyond. A face beyond
/// without a surface carries nothing; one whose offset by the ball is not proved regular and
/// not inside out over the face ([`offset_proved_regular`]) neither.
///
/// # Errors
/// Those of the rolls, the section solves, the classifications, the evaluations and
/// [`offset_folds`].
fn carried_rolled(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    inputs: &Inputs,
    sides: &Sides,
    grid: Option<GridSpan>,
    rollovers: [Option<Rollover>; 2],
) -> Result<bool> {
    // each rolled side's fan surface and its v range, for an edge the ball rolls onto
    let mut fans: [Option<(Surface, FanParameter, f64, f64)>; 2] = [None, None];
    let mut rollovers = rollovers;
    for (rail, rollover) in rollovers.iter_mut().enumerate() {
        let Some(rollover) = rollover else {
            continue;
        };
        if rollover.onto_edge {
            let Some((surface, axis, rolled)) = onto_edge_roll(k, target, inputs, rail, *rollover)?
            else {
                return Ok(false);
            };
            *rollover = rolled;
            roll_solver_surface(k, solver.base_mut(), rail, &surface, *rollover, Some(axis))?;
            let domain = surface.natural_uv_domain_with_nurb(k)?;
            let (lo, hi) = match axis {
                FanParameter::U => (domain.min().x, domain.max().x),
                FanParameter::V => (domain.min().y, domain.max().y),
            };
            if let Some(slot) = fans.get_mut(rail) {
                *slot = Some((surface, axis, lo, hi));
            }
            continue;
        }
        let Some(surface) = crate::topology::face::p2::surface(target, rollover.face)? else {
            return Ok(false);
        };
        let surface = surface.clone_for_evaluation()?;
        roll_solver_surface(k, solver.base_mut(), rail, &surface, *rollover, None)?;
    }
    // a rolled side's contact is on the face beyond, past its domain only on an edge's pipe; an
    // unrolled side's as the probe read it
    let mut past_domain = sides.onto;
    for (past, rollover) in past_domain.iter_mut().zip(&rollovers) {
        if let Some(r) = rollover {
            *past = r.onto_edge;
        }
    }
    let Some(rolled) = sections(k, target, solver, &inputs.offsets, past_domain, sides, grid)?
    else {
        return Ok(false);
    };
    let tolerance = target.tolerance();
    // How far inside the fan the ball must lie (#24374). For a round the closed form leaves
    // unrolled, one side rolled onto a sharp edge and the other on its own face, that side's
    // contact lies off its face at every section: the ball rolls on the edge at any direction
    // of the fan. The tangency tolerance (10 degrees by default) as the margin only refused a
    // ball a few degrees past the face (the L wall's 6.4 degrees, the lobes' 1.0 at r 6.1),
    // which nothing else builds; there it is the kernel's angle tolerance (`SM_ANG_TOL_RAD`,
    // 0.5 degrees), as the solver's angle tests take. A ball rolled onto two edges at once keeps
    // the tangency tolerance, as before.
    let fan_margin = if sides.onto_edge_only && rollovers.iter().flatten().count() == 1 {
        inputs.tangency.min(ANG_TOL_RAD)
    } else {
        inputs.tangency
    };
    for section in &rolled {
        for (rail, rollover) in rollovers.iter().enumerate() {
            let Some(rollover) = rollover else {
                continue;
            };
            let uv = section.uv_pos(side_of(rail));
            if rollover.onto_edge {
                // the ball lies in the fan: its direction from the contact is between the
                // fan's end normals, each at least `fan_margin` from it
                let Some((fan_surface, axis, lo, hi)) = fans.get(rail).and_then(Option::as_ref)
                else {
                    return Ok(false);
                };
                // the fan's end directions: the support's normals at the ends of its fan
                // parameter, at this section's other parameter. Evaluate the underlying pipe
                // clamped to its domain so an infinitesimal solver overshoot past an end
                // (when setup_offset_extension extends along the spine) does not fall onto
                // OffsetSurface's zero-derivative fallback.
                let pipe = match fan_surface.kind() {
                    SurfaceKind::OffsetSurface(o) => o.base_surface(),
                    _ => fan_surface,
                };
                let pipe_dom = pipe.natural_uv_domain_with_nurb(k)?;
                let clamp_coord = |v: f64, lo_v: f64, hi_v: f64| {
                    if lo_v <= hi_v {
                        v.min(hi_v).max(lo_v)
                    } else {
                        v
                    }
                };
                let clamped = Point2::new(
                    clamp_coord(uv.x, pipe_dom.min.x, pipe_dom.max.x),
                    clamp_coord(uv.y, pipe_dom.min.y, pipe_dom.max.y),
                );
                let (mut at_lo, mut at_hi) = (clamped, clamped);
                match axis {
                    FanParameter::U => {
                        at_lo.x = *lo;
                        at_hi.x = *hi;
                    }
                    FanParameter::V => {
                        at_lo.y = *lo;
                        at_hi.y = *hi;
                    }
                }
                let n0 = pipe.evaluate_normal(k, at_lo, KnotSide::Left, KnotSide::Left)?;
                let n1 = pipe.evaluate_normal(k, at_hi, KnotSide::Left, KnotSide::Left)?;
                let Some(slot) = solver.base().surface(rail)? else {
                    return Ok(false);
                };
                let contact = slot.surface.surface.base_point_extending_for_call(k, uv)?;
                let centre =
                    crate::blend::fillet_solver::p2::eval_offset(k, solver.base_mut(), rail, uv)?;
                if !in_fan(centre - contact, n0, n1, fan_margin)? {
                    return Ok(false);
                }
                continue;
            }
            if off(classify(k, target, rollover.face, uv, tolerance)?) {
                return Ok(false);
            }
        }
    }
    // the face beyond's offset by the ball, proved not to fold over the whole face
    let Some(first) = rolled.first() else {
        return Ok(false);
    };
    for (rail, rollover) in rollovers.iter().enumerate() {
        let (Some(rollover), Some(&offset)) = (rollover, inputs.offsets.get(rail)) else {
            continue;
        };
        let offset_beyond = if rollover.opposite_normals {
            -offset
        } else {
            offset
        };
        if rollover.onto_edge {
            continue;
        }
        let uv = first.uv_pos(side_of(rail));
        if !offset_proved_regular(k, target, rollover.face, offset_beyond, uv)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The most boxes [`nurb_offset_unfolded`] encloses for one face.
const FOLD_BOXES: usize = 131_072;

/// The most times one of [`nurb_offset_unfolded`]'s boxes is halved.
const FOLD_DEPTH: u32 = 32;

/// Whether the offset of `face`'s surface by `offset` (along the surface's normal, as
/// [`crate::blend::fillet_tangent_rollover`]'s fold test takes it) is proved regular and not
/// inside out at every point of the face's parameter box ([`nurb_offset_unfolded`]). Only a
/// surface whose NURB is the surface (a B-spline, a plane, a cone, a sphere, a torus, a surface
/// of revolution or of extrusion; not a net standing in for a definition) is judged. The
/// offset is taken along the NURB's normal `Su x Sv`: the surface's normal is that or its
/// reverse over the whole surface, read at `at`, a point of the face, where the two must agree
/// to within 60 degrees. Anything else is not proved.
///
/// # Errors
/// Those of the evaluations, the NURB and the bound; a cancellation.
fn offset_proved_regular(
    k: &Kernel,
    target: &Brep,
    face: FaceId,
    offset: f64,
    at: Point2,
) -> Result<bool> {
    use crate::surface::surface::SurfaceKind;
    let Some(surface) = crate::topology::face::p2::surface(target, face)? else {
        return Ok(false);
    };
    let exact = matches!(
        surface.kind(),
        SurfaceKind::BSpline(_)
            | SurfaceKind::Plane(_)
            | SurfaceKind::Cone(_)
            | SurfaceKind::Sphere(_)
            | SurfaceKind::Torus(_)
            | SurfaceKind::SurfOfRevolution(_)
            | SurfaceKind::SurfOfExtrusion(_)
    );
    if !exact || !offset.is_finite() {
        return Ok(false);
    }
    let Some(with) = crate::topology::brep::p3::with_nurb(k, surface)? else {
        return Ok(false);
    };
    let Some(nurb) = with.gw_nurb() else {
        return Ok(false);
    };
    let [_, du, dv, _, _, _] = surface.evaluate_2nd_derivatives(k, at, true, true)?;
    let n = surface.evaluate_normal(
        k,
        at,
        crate::nurbs::knots::Side::Left,
        crate::nurbs::knots::Side::Left,
    )?;
    let cross = du.cross(dv);
    let (facing, length) = (cross.dot(n), cross.length());
    if facing.is_nan() || length.is_nan() || facing.abs() <= 0.5 * length {
        return Ok(false);
    }
    let d = if facing > 0.0 { offset } else { -offset };
    let domain = crate::topology::face::p2::uv_domain(target, face)?;
    let uv_box = [domain.min.x, domain.max.x, domain.min.y, domain.max.y];
    nurb_offset_unfolded(k, nurb, d, uv_box)
}

/// Whether the offset of the NURB surface `nurb` by `d` along its normal `Su x Sv` is proved
/// regular and not inside out at every point of the parameter box `uv_box` (`[u0, u1, v0,
/// v1]`, within the knots' range): both factors `1 - k_i d` positive, `k_i` the principal
/// curvatures along that normal. That holds at a point exactly where `I - d II` is positive
/// definite (`II v = k I v` gives `v.(I - d II) v = (1 - k d) v.I v`), and with `X = |Su x
/// Sv|` (`II` is the unnormalised form over `X`) where `A = X I - d II'` is: `A11 > 0` and
/// `det A > 0`. Both are proved on boxes by rounded interval arithmetic
/// ([`crate::blend::fillet_section::interval`]) over the partials' enclosures
/// ([`nurbs_partials_over_box_centred`]), each box within one polynomial piece (the box is first cut
/// at the knot lines inside it), at every point of the box: no point is sampled and no sign is
/// carried across a knot, where a C1 surface's curvature can jump. A box neither proved nor
/// refused is halved across `u` or `v`, whichever halving leaves it nearer to proved; a box
/// where `A11` or `det A` is proved negative refuses. At most [`FOLD_BOXES`] boxes are
/// enclosed, each halved at most [`FOLD_DEPTH`] times, on an explicit stack; past either, or
/// for a non-finite value anywhere in the net, its knots or `d`, nothing is proved.
///
/// # Errors
/// A cancellation.
fn nurb_offset_unfolded(
    k: &Kernel,
    nurb: &crate::nurbs::srf_basic::Surface,
    d: f64,
    uv_box: [f64; 4],
) -> Result<bool> {
    if !d.is_finite() {
        return Ok(false);
    }
    // the enclosures' min and max folds drop a NaN: none may reach them
    let finite_knots = nurb
        .u_knots()
        .iter()
        .chain(nurb.v_knots())
        .all(|x| x.is_finite());
    let finite_net = nurb
        .cpts()
        .iter()
        .flatten()
        .all(|c| c.x.is_finite() && c.y.is_finite() && c.z.is_finite() && c.w.is_finite());
    if !finite_knots || !finite_net {
        return Ok(false);
    }
    let [u0, u1, v0, v1] = uv_box;
    let (Some(&ku0), Some(&ku1), Some(&kv0), Some(&kv1)) = (
        nurb.u_knots().first(),
        nurb.u_knots().last(),
        nurb.v_knots().first(),
        nurb.v_knots().last(),
    ) else {
        return Ok(false);
    };
    let within = ku0 <= u0 && u0 < u1 && u1 <= ku1 && kv0 <= v0 && v0 < v1 && v1 <= kv1;
    if !within {
        return Ok(false);
    }
    let Ok(net) = crate::offset::construction::sheets::witness_net(nurb) else {
        return Ok(false);
    };
    // the box cut at the knot lines inside it: each cell on one polynomial piece
    let cuts = |knots: &[f64], lo: f64, hi: f64| {
        let mut at = vec![lo];
        for &x in knots {
            if x > lo && x < hi && at.last() != Some(&x) {
                at.push(x);
            }
        }
        at.push(hi);
        at
    };
    let (us, vs) = (cuts(nurb.u_knots(), u0, u1), cuts(nurb.v_knots(), v0, v1));
    let mut examined = 0usize;
    let mut stack: Vec<([f64; 4], u32, Open)> = Vec::new();
    for (&a, &b) in us.iter().zip(us.iter().skip(1)) {
        for (&c, &e) in vs.iter().zip(vs.iter().skip(1)) {
            k.check_cancelled(OP)?;
            examined += 1;
            if examined > FOLD_BOXES {
                return Ok(false);
            }
            let cell = [a, b, c, e];
            match unfolded_on(&net, d, cell) {
                Unfolded::Proved => {}
                Unfolded::Refused => return Ok(false),
                Unfolded::Open(open) => stack.push((cell, 0, open)),
            }
        }
    }
    // an open box is halved across `u` or across `v`, whichever leaves its halves the nearer
    // to proved (the larger of the two halvings' least lower bound; on a tie, across its larger
    // extent); a half refused anywhere refuses
    while let Some((cell, depth, open)) = stack.pop() {
        k.check_cancelled(OP)?;
        if depth >= FOLD_DEPTH {
            return Ok(false);
        }
        let [a, b, c, e] = cell;
        let (mu, mv) = (0.5 * (a + b), 0.5 * (c + e));
        let mut best: Option<((f64, f64), Halving)> = None;
        let across = [
            ([[a, mu, c, e], [mu, b, c, e]], open.u_extent),
            ([[a, b, c, mv], [a, b, mv, e]], open.v_extent),
        ];
        for (halves, extent) in across {
            examined += 2;
            if examined > FOLD_BOXES {
                return Ok(false);
            }
            let judged = halves.map(|half| (half, unfolded_on(&net, d, half)));
            let mut least = f64::INFINITY;
            for (_, verdict) in &judged {
                match verdict {
                    Unfolded::Proved => {}
                    Unfolded::Refused => return Ok(false),
                    Unfolded::Open(o) => least = least.min(o.score),
                }
            }
            let better = best.as_ref().is_none_or(|((score, longest), _)| {
                least > *score || (least == *score && extent > *longest)
            });
            if better {
                best = Some(((least, extent), judged));
            }
        }
        if let Some((_, judged)) = best {
            for (half, verdict) in judged {
                if let Unfolded::Open(o) = verdict {
                    stack.push((half, depth + 1, o));
                }
            }
        }
    }
    Ok(true)
}

/// A box halved, each half with [`unfolded_on`]'s answer.
type Halving = [([f64; 4], Unfolded); 2];

/// [`unfolded_on`]'s answer for one box.
enum Unfolded {
    /// Regular and not inside out at every point of the box.
    Proved,
    /// Proved to fold or turn inside out somewhere in the box, or not enclosed.
    Refused,
    /// Neither, with what chooses how to halve the box.
    Open(Open),
}

/// An open box of [`nurb_offset_unfolded`]: what chooses how to halve it.
#[derive(Debug, Clone, Copy)]
struct Open {
    /// The lesser of the two lower bounds (`A11`, `det A`; minus infinity where the normal is
    /// not proved non-zero).
    score: f64,
    /// Its extent across `u`: its side times the largest magnitude of `Su` over it.
    u_extent: f64,
    /// Its extent across `v`.
    v_extent: f64,
}

/// [`nurb_offset_unfolded`]'s test on the box `[ua, ub] x [va, vb]` of the net `net`.
fn unfolded_on(
    net: &crate::blend::fillet_section::station::Nurbs,
    d: f64,
    [ua, ub, va, vb]: [f64; 4],
) -> Unfolded {
    use crate::blend::fillet_section::interval::Ivl;
    use crate::blend::fillet_section::series::V3;
    let dot = |a: V3<Ivl>, b: V3<Ivl>| a.x * b.x + a.y * b.y + a.z * b.z;
    // Translation leaves every derivative used below unchanged, but
    // bounding a rational quotient relative to the world origin lets
    // its weight variation magnify the distance to the origin. Centre
    // the quotient on the piece to keep the enclosure local.
    let Ok(p) = crate::blend::fillet_section::certificate::nurbs_partials_over_box_centred(
        net, ua, ub, va, vb, 2, 0,
    ) else {
        return Unfolded::Refused;
    };
    let (su, sv) = (p.at(1, 0), p.at(0, 1));
    let size = |a: V3<Ivl>| a.x.mag().max(a.y.mag()).max(a.z.mag());
    let open = |score: f64| {
        Unfolded::Open(Open {
            score,
            u_extent: (ub - ua) * size(su),
            v_extent: (vb - va) * size(sv),
        })
    };
    let normal = V3 {
        x: su.y * sv.z - su.z * sv.y,
        y: su.z * sv.x - su.x * sv.z,
        z: su.x * sv.y - su.y * sv.x,
    };
    let x2 = dot(normal, normal);
    if !x2.is_positive() {
        return open(f64::NEG_INFINITY);
    }
    let x = x2.sqrt();
    let di = Ivl::from(d);
    let a11 = x * dot(su, su) - di * dot(p.at(2, 0), normal);
    let a12 = x * dot(su, sv) - di * dot(p.at(1, 1), normal);
    let a22 = x * dot(sv, sv) - di * dot(p.at(0, 2), normal);
    let det = a11 * a22 - a12 * a12;
    if a11.hi < 0.0 || det.hi < 0.0 {
        return Unfolded::Refused;
    }
    if a11.is_positive() && det.is_positive() {
        Unfolded::Proved
    } else if a11.lo.is_nan() || det.lo.is_nan() {
        open(f64::NEG_INFINITY)
    } else {
        open(a11.lo.min(det.lo))
    }
}

/// The most pieces one rolled rail is cut into for one face's bound ([`rail_clear_of`]).
const RAIL_PIECES: usize = 512;

/// The most times one rolled rail's piece is halved ([`rail_clear_of`]).
const RAIL_DEPTH: u32 = 24;

impl SessionObjects<'_> {
    /// Whether every rail of solver `id` rolled over a smooth far edge of its face before the
    /// trace ([`rails_wholly_past`]) lies on the face beyond, proved on the rail as traced and
    /// trimmed ([`rail_within_face`]): the acceptance of that rollover, which the sections
    /// [`rails_wholly_past`] solves only propose. `false` where a rail is not proved so, also
    /// where its proof fails ([`probe`]). A rollover decided in closed form
    /// ([`tangent_rollover_supports`], [`RolloverProof::ClosedForm`]) is not taken again here.
    ///
    /// # Errors
    /// [`SolidError::Unported`] and a cancellation from the proofs; those of the lookups.
    pub(super) fn rolled_rails_on_their_faces(
        &mut self,
        k: &Kernel,
        id: FilletSolverId,
    ) -> Result<bool> {
        let (rolled, rolled_edges, proof, geoms, fit, edgeuses, grid) = {
            let base = self.solver(id)?.base();
            (
                base.rolled_faces,
                base.rolled_edges,
                base.rollover_proof,
                base.fillet_geoms(),
                base.approx_tol_3d,
                base.edgeuses,
                base.grid_join,
            )
        };
        if proof == RolloverProof::ClosedForm || rolled.iter().all(Option::is_none) {
            return Ok(true);
        }
        for g in geoms {
            for (which, onto) in rolled.iter().enumerate() {
                let Some(onto) = *onto else {
                    continue;
                };
                let Some(rail) = self.pseudo.geom(g)?.rail(which) else {
                    return Ok(false);
                };
                let orig_face = match edgeuses.get(which).copied().flatten() {
                    Some(eu) => eu1::face(self.target, eu)?,
                    None => None,
                };
                let within = match rolled_edges.get(which).copied().flatten() {
                    Some(rolled) => {
                        rail_on_edge(k, &*self.target, &self.pseudo, rail, rolled.edge, fit)
                    }
                    None => rail_within_face(
                        k,
                        self.target,
                        &self.pseudo,
                        rail,
                        onto,
                        orig_face,
                        fit,
                        grid,
                    ),
                };
                if probe(within)? != Some(true) {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }
}

/// The curve of rail `rail` of the fillet B-rep `pseudo` and its trimmed span `[lo, hi]`, or `None`
/// where the span is empty or not finite.
///
/// # Errors
/// Those of the curve and interval lookups.
fn rail_span(pseudo: &FilletBrep, rail: EdgeId) -> Result<Option<(Curve, f64, f64)>> {
    let fillets = pseudo.brep();
    let Some(curve) = edge::curve(fillets, rail)?.cloned() else {
        return Ok(None);
    };
    // `trim_rail_and_uv_curves` trims `curve` in place without rewriting `edge::interval`:
    // intersect the edge interval with the curve's natural interval so we always inspect the
    // trimmed rail span.
    let nat = curve.natural_interval();
    let edge_ivl = edge::interval(fillets, rail)?;
    let (lo, hi) = if edge_ivl.min().is_finite()
        && edge_ivl.max().is_finite()
        && edge_ivl.min() < edge_ivl.max()
    {
        let ilo = edge_ivl.min().max(nat.min());
        let ihi = edge_ivl.max().min(nat.max());
        if ilo < ihi {
            (ilo, ihi)
        } else {
            (nat.min(), nat.max())
        }
    } else {
        (nat.min(), nat.max())
    };
    if !lo.is_finite() || !hi.is_finite() || lo >= hi {
        return Ok(None);
    }
    Ok(Some((curve, lo, hi)))
}

/// Whether rail `rail` of the fillet B-rep `pseudo` lies on the sharp edge `edge_id` it rolled
/// onto: its middle and its trimmed ends drop onto that edge's curve within its interval and
/// within the bound [`rail_within_face`] uses for a face (`fit` and the edge's zone). The fan is
/// proved at the carry's sections, not here.
///
/// # Errors
/// Those of the lookups, the drop and the evaluations.
fn rail_on_edge(
    k: &Kernel,
    target: &Brep,
    pseudo: &FilletBrep,
    rail: EdgeId,
    edge_id: EdgeId,
    fit: f64,
) -> Result<bool> {
    let Some((curve, lo, hi)) = rail_span(pseudo, rail)? else {
        return Ok(false);
    };
    let Some(edge_curve) = edge::curve(target, edge_id)?.cloned() else {
        return Ok(false);
    };
    let edge_ivl = edge::interval(target, edge_id)?;
    let tolerance = target.tolerance();
    let zone = tolerance.max(edge::tolerance(target, edge_id)?);
    if !fit.is_finite() || !zone.is_finite() {
        return Ok(false);
    }
    let surface_tol = fit.max(tolerance);
    // rounded up: the sum and the product, gamma_2
    let gap = (surface_tol + 2.0 * zone) * (1.0 + crate::nurbs::math::gamma(2));
    for t in [0.5 * (lo + hi), lo, hi] {
        let p = curve.evaluate_point(k, t)?;
        let on = edge_curve.drop_point(
            k,
            &edge_ivl,
            p,
            None,
            crate::math::BIG_DOUBLE,
            None,
            crate::geom::global_solver::SolverOperation::Minimize,
        )?;
        if !on.success || on.parameter < edge_ivl.min() || on.parameter > edge_ivl.max() {
            return Ok(false);
        }
        let q = edge_curve.evaluate_point(k, on.parameter)?;
        if (p - q).length() > gap {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether the rail edge `rail` of the fillet B-rep `pseudo` lies on face `face` of `target`:
/// a point of it (its middle, dropped on the face's surface) classifies on the face, its trimmed
/// ends lie on the face (or its boundary), and the rail is farther than `fit + 2 zone` from every
/// other face across an edge of the face ([`rail_clear_of`]). Where a trimmed end terminates on an
/// adjacent face `other` (other than `orig_face`, the narrow face the rail rolled off of), the
/// rail must leave `other` strictly into `face`'s interior within a small end inset and stay
/// farther than `fit + 2 zone` from `other` over the entire interior between insets
/// ([`rail_clear_with_end_touches`]).
///
/// `fit` is the solver's fit tolerance, how far the traced rail may lie from the face's surface;
/// `zone` the largest tolerance of the face's edges, how far an edge's curve may lie from either
/// face it bounds; each is at least `target`'s tolerance. A rail without a curve or whose curve
/// has no B-spline form this proof reads, a face without a surface or with an edge that has no
/// face across and is no seam, a point farther than the fit from the face's surface, or a rail
/// that leaves the face in its interior is not proved.
///
/// # Errors
/// Those of the lookups, the evaluations, the drop, the classification and the bounds.
#[allow(clippy::too_many_arguments)]
fn rail_within_face(
    k: &Kernel,
    target: &mut Brep,
    pseudo: &FilletBrep,
    rail: EdgeId,
    face: FaceId,
    orig_face: Option<FaceId>,
    fit: f64,
    grid: Option<GridJoin>,
) -> Result<bool> {
    let Some((curve, lo, hi)) = rail_span(pseudo, rail)? else {
        return Ok(false);
    };
    let tolerance = target.tolerance();
    if !fit.is_finite() {
        return Ok(false);
    }
    let surface_tol = fit.max(tolerance);
    let Some(surface) = crate::topology::face::p2::surface(target, face)? else {
        return Ok(false);
    };
    let surface = surface.clone_for_evaluation()?;
    let face_domain = crate::topology::face::p2::uv_domain(target, face)?;
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let middle = curve.evaluate_point(k, 0.5 * (lo + hi))?;
    if !point_on_face(
        k,
        target,
        face,
        &surface,
        &face_domain,
        &domain,
        middle,
        surface_tol,
        tolerance,
        true,
    )? {
        return Ok(false);
    }
    let Some(pieces) = rail_pieces_with_kernel(Some(k), &curve, lo, hi)? else {
        return Ok(false);
    };
    let mut others: Vec<FaceId> = Vec::new();
    let mut zone = tolerance;
    for e in face_p4::edges(target, face, None, false, None)? {
        let edge_zone = edge::tolerance(target, e)?;
        if !edge_zone.is_finite() {
            return Ok(false);
        }
        zone = zone.max(edge_zone);
        // an edge with no face across (a sheet's or a laminar edge) leaves nothing to measure
        // the crossing against; a seam (the face on both sides) bounds nothing
        let (mut across, mut uses_here) = (false, 0usize);
        for eu in edge::edgeuses(target, e, None, None)? {
            match eu1::face(target, eu)? {
                Some(f) if f == face => uses_here += 1,
                Some(f) => {
                    across = true;
                    if !others.contains(&f) {
                        others.push(f);
                    }
                }
                None => {}
            }
        }
        if !across && uses_here < 2 {
            return Ok(false);
        }
    }
    // rounded up: the sum and the product, gamma_2
    let gap = (surface_tol + 2.0 * zone) * (1.0 + crate::nurbs::math::gamma(2));
    let ctx = RailEndCheck {
        rail,
        face,
        orig_face,
        surface: &surface,
        face_domain: &face_domain,
        domain: &domain,
        curve: &curve,
        lo,
        hi,
        surface_tol,
        tolerance,
        gap,
    };
    for other in others {
        let bound_box = trimmed_box(k, target, other)?;
        if rail_clear_of_within(k, target, other, bound_box.as_ref(), &pieces, gap)? {
            continue;
        }
        if rail_clear_of_shared_edges(target, face, other, &curve, gap)? {
            continue;
        }
        if let Some(vertex) = grid.filter(|_| Some(other) == orig_face) {
            if grid_departure(target, &ctx, vertex, middle, &pieces)? {
                continue;
            }
        }
        if !rail_clear_with_end_touches(k, target, pseudo, &ctx, other)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// At the end of a grid Join the original face can come right up to
/// the contact. Its shared boundary must be one straight seam ending
/// at the grid. Separate the entire rail from that line on the side
/// containing its classified midpoint. All the other boundaries still
/// take the usual clearance checks.
fn grid_departure(
    target: &Brep,
    ctx: &RailEndCheck<'_>,
    join: GridJoin,
    middle: Point3,
    pieces: &[RailPiece],
) -> Result<bool> {
    let grid = join.grid;
    let Some(orig) = ctx.orig_face else {
        return Ok(false);
    };
    let mut shared = None;
    for e in face_p4::edges(target, ctx.face, None, false, None)? {
        if edge::faces(target, e, None)?.contains(&orig) && shared.replace(e).is_some() {
            return Ok(false);
        }
    }
    let Some(seam) = shared else { return Ok(false) };
    let (a, b) = edge::start_end_vertices(target, seam)?;
    if ![a, b].contains(&Some(grid)) {
        return Ok(false);
    }
    let Some(curve) = edge::curve(target, seam)? else {
        return Ok(false);
    };
    let crate::curve::curve::CurveKind::Line(line) = curve.kind() else {
        return Ok(false);
    };
    let point = crate::topology::vertex::point(target, grid)?;
    // Relative to the boundary curve itself the rail and boundary
    // contribute one fit error each. No projection onto the other
    // face is involved.
    let margin = ctx.surface_tol + edge::tolerance(target, seam)?;
    Ok(departs_line(
        pieces,
        line.line_point(),
        line.line_vector(),
        middle,
        point,
        margin,
        if join.shared {
            target.tolerance()
        } else {
            EFF_ZERO
        },
    ))
}

/// A rational Bezier piece with positive weights is in the convex
/// hull of its poles. Project the poles perpendicular to the seam.
/// The test direction comes from the middle, but only the signs of
/// the whole hull decide. A pole on the grid is allowed only at a
/// terminal point, never inside a span or between two pieces.
fn departs_line(
    pieces: &[RailPiece],
    origin: Point3,
    direction: Vec3,
    middle: Point3,
    grid: Point3,
    margin: f64,
    end_zone: f64,
) -> bool {
    use crate::geom::certified::unit;
    use crate::nurbs::math::gamma;
    let Some(axis) = unit(direction) else {
        return false;
    };
    let Some(side) = unit(axis.cross(middle - origin)) else {
        return false;
    };
    if pieces.is_empty() || !margin.is_finite() || margin < 0. {
        return false;
    }
    let mut touched = false;
    for (i, piece) in pieces.iter().enumerate() {
        let mut contact = None;
        let mut max_slope = 0.0_f64;
        if piece.h.len() < 2 || !piece.err.is_finite() || piece.err < 0. {
            return false;
        }
        for (j, &[x, y, z, w]) in piece.h.iter().enumerate() {
            if !w.is_finite() || w <= piece.err {
                return false;
            }
            let p = Vec3::new(x / w, y / w, z / w);
            let scale = 1. + p.length() + origin.length();
            // The component division's error as in RailPiece::ball;
            // two unit vectors, subtraction, cross and dot products
            // cost less than gamma(64) at the coordinates' scale.
            let error = 2. * piece.err * (1. + p.length()) / (w - piece.err) + gamma(64) * scale;
            let d = axis.cross(p - origin).dot(side);
            if !error.is_finite() || !d.is_finite() {
                return false;
            }
            let reach = p.distance(grid) + error;
            if d > margin + error {
                max_slope = max_slope.max(reach / (d - error));
                continue;
            }
            let end = (i == 0 && j == 0) || (i + 1 == pieces.len() && j + 1 == piece.h.len());
            // An isolated terminal pole is the solved contact, not a
            // further fit sample. Require strict separation including
            // arithmetic error, or a common end in the grid's zone.
            if !end || touched {
                return false;
            }
            touched = true;
            contact = Some((reach, d - error));
        }
        // Only this piece can cross the plane at this contact. By the
        // convex hull property, the other poles' weighted positive
        // distances at a crossing sum to at most the terminal deficit.
        // Bound their displacement using this piece's worst ratio.
        if let Some((reach, lower)) = contact {
            let inside = if lower > 0. {
                reach <= margin.max(end_zone)
            } else {
                reach + (-lower) * max_slope <= end_zone
            };
            if !inside {
                return false;
            }
        }
    }
    true
}

/// Parameters shared by [`rail_clear_with_end_touches`] and [`end_inset_clear_of`].
struct RailEndCheck<'a> {
    rail: EdgeId,
    face: FaceId,
    orig_face: Option<FaceId>,
    surface: &'a Surface,
    face_domain: &'a Extent2d,
    domain: &'a Extent2d,
    curve: &'a Curve,
    lo: f64,
    hi: f64,
    surface_tol: f64,
    tolerance: f64,
    gap: f64,
}

/// Whether `point` drops onto `surface` within `surface_tol` and classifies on `face` (strictly
/// interior when `interior_only`, else interior or boundary). Tries `face_domain` first so points
/// on a periodic seam land in the face's own period, falling back to `natural_domain`.
///
/// # Errors
/// Those of the drop, evaluation and classification.
#[allow(clippy::too_many_arguments)]
fn point_on_face(
    k: &Kernel,
    target: &mut Brep,
    face: FaceId,
    surface: &Surface,
    face_domain: &Extent2d,
    natural_domain: &Extent2d,
    point: Point3,
    surface_tol: f64,
    tolerance: f64,
    interior_only: bool,
) -> Result<bool> {
    for search in [face_domain, natural_domain] {
        let dropped =
            surface.drop_point::<NoObject>(k, point, search, &DropPointOptions::default())?;
        if !dropped.success {
            continue;
        }
        let foot = surface.evaluate_point(k, dropped.result_uv)?;
        let off_surface = (foot - point).length();
        if off_surface.is_nan() || off_surface > surface_tol {
            continue;
        }
        let class = classify(k, target, face, dropped.result_uv, tolerance)?;
        let on = if interior_only {
            class == PointClassType::Face
        } else {
            !off(class)
        };
        if on {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the fillet vertex `vertex` in `pseudo` classifies on a target entity incident to
/// `face` (an edge or edgeuse bounding `face`, a vertex of `face`, or `face` itself).
///
/// # Errors
/// Those of the topology lookups.
fn rail_end_touches_face(
    target: &Brep,
    pseudo: &FilletBrep,
    vertex: VertexId,
    face: FaceId,
) -> Result<bool> {
    let Some(entity) = pseudo.fillet_vertex(vertex)?.point_class_object() else {
        return Ok(false);
    };
    match entity {
        EntityRef::Face(f) => Ok(f == face),
        EntityRef::Edge(e) => Ok(edge::faces(target, e, None)?.contains(&face)),
        EntityRef::Edgeuse(eu) => match eu1::edge(target, eu)? {
            Some(e) => Ok(edge::faces(target, e, None)?.contains(&face)),
            None => Ok(false),
        },
        EntityRef::Vertex(v) => Ok(crate::topology::vertex::faces(target, v)?.contains(&face)),
        _ => Ok(false),
    }
}

/// Finds a small parameter inset from `ctx.lo` (`at_start`) or `ctx.hi` where `ctx.curve` has
/// moved strictly clear of `other` (certified lower bound `> 1.5 * ctx.gap`) while staying
/// strictly inside `ctx.face` along the departure stub. Returns `None` if no inset up to 5% of
/// the rail's parameter span clears `other` cleanly inside `ctx.face`.
///
/// # Errors
/// Those of the evaluations, distance bounds, drops and classifications.
fn end_inset_clear_of(
    k: &Kernel,
    target: &mut Brep,
    ctx: &RailEndCheck<'_>,
    other: FaceId,
    at_start: bool,
) -> Result<Option<f64>> {
    const FRACTIONS: [f64; 7] = [1e-5, 1e-4, 1e-3, 5e-3, 1e-2, 2.5e-2, 5e-2];
    const STUB_STEPS: [f64; 3] = [0.25, 0.5, 0.75];
    let span = ctx.hi - ctx.lo;
    if !span.is_finite() || span <= 0.0 {
        return Ok(None);
    }
    let clear_want = 1.5 * ctx.gap;
    let bound_want = 2.0 * ctx.gap;
    for frac in FRACTIONS {
        let delta = frac * span;
        let t_in = if at_start {
            ctx.lo + delta
        } else {
            ctx.hi - delta
        };
        let q = ctx.curve.evaluate_point(k, t_in)?;
        let lower = crate::query::distance_bound::face_distance_lower_bound(
            k, target, other, q, bound_want,
        )?;
        if lower.is_nan() || lower <= clear_want {
            continue;
        }
        if !point_on_face(
            k,
            target,
            ctx.face,
            ctx.surface,
            ctx.face_domain,
            ctx.domain,
            q,
            ctx.surface_tol,
            ctx.tolerance,
            true,
        )? {
            continue;
        }
        for step in STUB_STEPS {
            let t = if at_start {
                ctx.lo + step * delta
            } else {
                ctx.hi - step * delta
            };
            let pt = ctx.curve.evaluate_point(k, t)?;
            if !point_on_face(
                k,
                target,
                ctx.face,
                ctx.surface,
                ctx.face_domain,
                ctx.domain,
                pt,
                ctx.surface_tol,
                ctx.gap,
                false,
            )? {
                return Ok(None);
            }
        }
        return Ok(Some(t_in));
    }
    Ok(None)
}

/// Certifies that `ctx.rail` stays clear of `other` everywhere except at trimmed end(s) that
/// explicitly terminate on `other` (an End face, Join seam neighbour, or Turn side face — never
/// `ctx.orig_face`, the narrow face the rail rolled off of).
///
/// # Errors
/// Those of the topology lookups, evaluations, distance bounds and curve decomposition.
fn rail_clear_with_end_touches(
    k: &Kernel,
    target: &mut Brep,
    pseudo: &FilletBrep,
    ctx: &RailEndCheck<'_>,
    other: FaceId,
) -> Result<bool> {
    if ctx.orig_face == Some(other) {
        return Ok(false);
    }
    let p_lo = ctx.curve.evaluate_point(k, ctx.lo)?;
    let p_hi = ctx.curve.evaluate_point(k, ctx.hi)?;
    for pt in [p_lo, p_hi] {
        if !point_on_face(
            k,
            target,
            ctx.face,
            ctx.surface,
            ctx.face_domain,
            ctx.domain,
            pt,
            ctx.surface_tol,
            ctx.gap,
            false,
        )? {
            return Ok(false);
        }
    }
    let fillets = pseudo.brep();
    let v_start = edge::start_vertex(fillets, ctx.rail)?;
    let v_end = edge::end_vertex(fillets, ctx.rail)?;
    let (v_lo, v_hi) = match (v_start, v_end) {
        (Some(vs), Some(ve)) => {
            let ps = crate::topology::vertex::point(fillets, vs)?;
            if ps.distance(p_lo) <= ps.distance(p_hi) {
                (Some(vs), Some(ve))
            } else {
                (Some(ve), Some(vs))
            }
        }
        other_pair => other_pair,
    };
    let near_other = |target: &Brep, pt: Point3| -> Result<bool> {
        let lower = crate::query::distance_bound::face_distance_lower_bound(
            k,
            target,
            other,
            pt,
            2.0 * ctx.gap,
        )?;
        Ok(lower <= 2.0 * ctx.gap)
    };
    let touch_lo = match v_lo {
        Some(v) => rail_end_touches_face(target, pseudo, v, other)? && near_other(target, p_lo)?,
        None => false,
    };
    let touch_hi = match v_hi {
        Some(v) => rail_end_touches_face(target, pseudo, v, other)? && near_other(target, p_hi)?,
        None => false,
    };
    if !touch_lo && !touch_hi {
        return Ok(false);
    }
    let lo_in = if touch_lo {
        let Some(t) = end_inset_clear_of(k, target, ctx, other, true)? else {
            return Ok(false);
        };
        t
    } else {
        ctx.lo
    };
    let hi_in = if touch_hi {
        let Some(t) = end_inset_clear_of(k, target, ctx, other, false)? else {
            return Ok(false);
        };
        t
    } else {
        ctx.hi
    };
    if lo_in.is_nan() || hi_in.is_nan() || lo_in >= hi_in {
        return Ok(false);
    }
    let Some(interior) = rail_pieces_with_kernel(Some(k), ctx.curve, lo_in, hi_in)? else {
        return Ok(false);
    };
    rail_clear_of(k, target, other, &interior, ctx.gap)
}

/// A Bézier piece of a rail: its control points in homogeneous coordinates `(w x, w y, w z,
/// w)`, each coordinate within `err` of the exact curve's, and how often it was halved.
#[derive(Debug, Clone)]
struct RailPiece {
    /// The homogeneous control points.
    h: Vec<[f64; 4]>,
    /// The bound on every coordinate's error.
    err: f64,
    /// How often it was halved.
    depth: u32,
}

/// The Bézier pieces of `curve` between its parameters `lo` and `hi` without creating a NURB.
#[cfg(test)]
fn rail_pieces(curve: &Curve, lo: f64, hi: f64) -> Result<Option<Vec<RailPiece>>> {
    rail_pieces_with_kernel(None, curve, lo, hi)
}

/// The Bézier pieces of `curve` between its parameters `lo` and `hi`: a degree-1 segment for a
/// line, or the NURB's segment extracted and decomposed by knot insertion for a B-spline or
/// conic (whose parameter is its NURB's). Each NURB coefficient goes through at most `p`
/// insertions at each end of its piece, each `alpha P + (1 - alpha) Q` within `8 u M` of exact
/// for `|P|, |Q| <= M` (as [`crate::query::distance_bound`] counts them), so every coordinate is
/// within `gamma_16(p + 1)` of the NURB's largest. `None` for a curve of another kind, without
/// its NURB, in 2D, or over an interval outside its knots.
///
/// # Errors
/// Those of making the NURB, the extraction and the decomposition.
fn rail_pieces_with_kernel(
    k: Option<&Kernel>,
    curve: &Curve,
    lo: f64,
    hi: f64,
) -> Result<Option<Vec<RailPiece>>> {
    use crate::curve::curve::CurveKind;
    use std::borrow::Cow;
    if !lo.is_finite() || !hi.is_finite() || lo >= hi {
        return Ok(None);
    }
    if let CurveKind::Line(line) = curve.kind() {
        let p0 = line.evaluate_point(lo);
        let p1 = line.evaluate_point(hi);
        let anchor = line.line_point().length();
        let scale = anchor + p0.length().max(p1.length());
        let h0 = [p0.x, p0.y, p0.z, 1.0];
        let h1 = [p1.x, p1.y, p1.z, 1.0];
        if !scale.is_finite()
            || !h0.iter().all(|v| v.is_finite())
            || !h1.iter().all(|v| v.is_finite())
        {
            return Ok(None);
        }
        let err = 4.0 * crate::nurbs::math::gamma(16) * scale;
        return Ok(Some(vec![RailPiece {
            h: vec![h0, h1],
            err,
            depth: 0,
        }]));
    }
    let base: Cow<'_, crate::nurbs::b_spline_curve::BSplineCurve> = match curve.kind() {
        CurveKind::BSpline(c) => Cow::Borrowed(c),
        CurveKind::Ellipse(c) if c.base().nurb.is_none() => {
            let Some(k) = k else {
                return Ok(None);
            };
            let mut copy = c.clone();
            if probe(copy.make_nurb(k))?.is_none() {
                return Ok(None);
            }
            Cow::Owned(copy.base().clone())
        }
        CurveKind::Ellipse(c) => Cow::Borrowed(c.base()),
        CurveKind::Hyperbola(c) => Cow::Borrowed(&c.base),
        CurveKind::Parabola(c) => Cow::Borrowed(c.base()),
        _ => return Ok(None),
    };
    let Some(nurb) = base.nurb.as_ref() else {
        return Ok(None);
    };
    let (Some(&first), Some(&last)) = (nurb.knots().first(), nurb.knots().last()) else {
        return Ok(None);
    };
    if !(first <= lo && lo < hi && hi <= last) {
        return Ok(None);
    }
    let segment = if first < lo || hi < last {
        nurb.extract_seg(lo, hi)?
    } else {
        nurb.clone()
    };
    // a NaN would be dropped by the folds below (`f64::max`); the `NOZ` and `NOW` markers are
    // finite
    let finite = nurb
        .cpts()
        .iter()
        .all(|c| c.x.is_finite() && c.y.is_finite() && c.z.is_finite() && c.w.is_finite());
    if !finite {
        return Ok(None);
    }
    let largest = nurb
        .cpts()
        .iter()
        .flat_map(|c| {
            let w = if c.w == crate::nurbs::math::NOW {
                1.0
            } else {
                c.w
            };
            [c.x.abs(), c.y.abs(), c.z.abs(), w.abs()]
        })
        .fold(0.0_f64, f64::max);
    let err = crate::nurbs::math::gamma(16 * (nurb.degree() + 1)) * largest;
    let mut pieces = Vec::new();
    for bezier in segment.decompose_bez()? {
        let mut h = Vec::new();
        for c in bezier.cpts() {
            if c.z == crate::nurbs::math::NOZ {
                return Ok(None);
            }
            let w = if c.w == crate::nurbs::math::NOW {
                1.0
            } else {
                c.w
            };
            let point = [c.x, c.y, c.z, w];
            if !point.iter().all(|v| v.is_finite()) {
                return Ok(None);
            }
            h.push(point);
        }
        pieces.push(RailPiece { h, err, depth: 0 });
    }
    Ok(Some(pieces))
}

impl RailPiece {
    /// A ball holding the piece: a centre, and a radius at least the distance of every point of
    /// the piece from it. With positive weights the piece lies in the hull of its Euclidean
    /// control points; each computed point is within `widen` of the exact one in each
    /// coordinate (the quotient of coefficients within `err`, and its own rounding, as
    /// [`crate::query::distance_bound`] widens its boxes), so within `2 widen` in length. The
    /// centre is the middle of the points' box, the radius their farthest distance from it,
    /// rounded up, plus that. `None` where the weights are not proved positive or a value is
    /// not finite.
    fn ball(&self) -> Option<(Point3, f64)> {
        use crate::nurbs::math::gamma;
        // the folds below drop a NaN (`f64::min`, `f64::max`): none may reach them
        if !self.err.is_finite() || !self.h.iter().flatten().all(|v| v.is_finite()) {
            return None;
        }
        let w_min = self.h.iter().map(|c| c[3]).fold(f64::INFINITY, f64::min);
        if !crate::geom::certified::above(w_min - self.err, 0.0) {
            return None;
        }
        let points: Vec<[f64; 3]> = self
            .h
            .iter()
            .map(|c| [c[0] / c[3], c[1] / c[3], c[2] / c[3]])
            .collect();
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        let mut size = 0.0_f64;
        for e in &points {
            for (axis, &v) in e.iter().enumerate() {
                size = size.max(v.abs());
                if let (Some(l), Some(u)) = (lo.get_mut(axis), hi.get_mut(axis)) {
                    *l = l.min(v);
                    *u = u.max(v);
                }
            }
        }
        let centre = Point3::new(
            0.5 * (lo[0] + hi[0]),
            0.5 * (lo[1] + hi[1]),
            0.5 * (lo[2] + hi[2]),
        );
        let mut far = 0.0_f64;
        for e in &points {
            let d = [e[0] - centre.x, e[1] - centre.y, e[2] - centre.z];
            far = far.max((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt());
        }
        let widen = self.err * (1.0 + size) / (w_min - self.err) + gamma(2) * size;
        // the differences, squares, sum and root: within gamma_5 of the size, twice
        let radius = far * (1.0 + gamma(5)) + gamma(5) * 2.0 * size + 2.0 * widen;
        let finite = radius.is_finite() && centre.x.is_finite() && centre.y.is_finite();
        (finite && centre.z.is_finite()).then_some((centre, radius))
    }

    /// Its halves, by one de Casteljau level at the middle: each coordinate one more convex
    /// combination of its neighbours per level, within `gamma` of twice the degree plus two of
    /// the largest (as [`crate::query::distance_bound`] counts a subdivision).
    fn halves(&self) -> (Self, Self) {
        let degree = self.h.len().saturating_sub(1);
        let largest = self
            .h
            .iter()
            .flat_map(|c| c.iter().map(|v| v.abs()))
            .fold(0.0_f64, f64::max);
        let err = self.err + crate::nurbs::math::gamma(2 * degree + 2) * (largest + self.err);
        let mut work = self.h.clone();
        let mut left = Vec::new();
        let mut right = Vec::new();
        if let Some(&first) = work.first() {
            left.push(first);
        }
        if let Some(&last) = work.last() {
            right.push(last);
        }
        for level in 1..=degree {
            for i in 0..=(degree - level) {
                if let (Some(&a), Some(&b)) = (work.get(i), work.get(i + 1)) {
                    if let Some(slot) = work.get_mut(i) {
                        *slot = [
                            0.5 * (a[0] + b[0]),
                            0.5 * (a[1] + b[1]),
                            0.5 * (a[2] + b[2]),
                            0.5 * (a[3] + b[3]),
                        ];
                    }
                }
            }
            if let Some(&first) = work.first() {
                left.push(first);
            }
            if let Some(&last) = work.get(degree - level) {
                right.push(last);
            }
        }
        right.reverse();
        let depth = self.depth + 1;
        (
            Self {
                h: left,
                err,
                depth,
            },
            Self {
                h: right,
                err,
                depth,
            },
        )
    }
}

/// Whether every point of the rail's `pieces` is farther than `gap` from face `face` of
/// `target`: for a piece in the ball of centre `c` and radius `r` ([`RailPiece::ball`]), the
/// face's certified lower bound of its distance from `c`
/// ([`crate::query::distance_bound::face_distance_lower_bound`]) less `r`, rounded down, is
/// over `gap`, or the piece's halves are. At most [`RAIL_PIECES`] pieces are bounded and a
/// piece is halved at most [`RAIL_DEPTH`] times; past either the rail is not proved clear.
///
/// # Errors
/// Those of the bound; a cancellation.
fn rail_clear_of(
    k: &Kernel,
    target: &Brep,
    face: FaceId,
    pieces: &[RailPiece],
    gap: f64,
) -> Result<bool> {
    rail_clear_of_within(k, target, face, None, pieces, gap)
}

/// The UV box of `face`'s trims where the face lies on a plane or a circular cylinder: its
/// points lie inside that box there, as neither surface has a singular point a face could hold
/// inside its loops without an edge, and a face that wraps round a cylinder has its seam's
/// edge (or its two rims) span the whole period. `None` for any other surface, for trims whose
/// box is not inside the face's UV domain, or for trims that cannot be read: the face's UV
/// domain bounds it then. A face split from a larger one keeps that face's domain (each piece
/// of a cylinder split along a rim keeps the whole height, #3465), and a bound over that domain
/// is the distance to the whole surface there, the other piece's points included.
///
/// # Errors
/// Those of the face lookup; a cancellation.
fn trimmed_box(k: &Kernel, target: &mut Brep, face: FaceId) -> Result<Option<Extent2d>> {
    let record = target.face(face)?;
    let simple = match record.surface.as_ref().map(Surface::kind) {
        Some(SurfaceKind::Plane(_)) => true,
        Some(SurfaceKind::Cone(c)) => c.is_cylinder(),
        _ => false,
    };
    if !simple {
        return Ok(None);
    }
    let domain = record.uv_domain;
    let Some(found) = probe(face_p1::calculate_uv_domain_from_uv_trim_curves(
        k, target, face, false, false, false,
    ))?
    else {
        return Ok(None);
    };
    let (lo, hi) = (found.domain.min(), found.domain.max());
    let inside = lo.x <= hi.x
        && lo.y <= hi.y
        && lo.x >= domain.min().x
        && lo.y >= domain.min().y
        && hi.x <= domain.max().x
        && hi.y <= domain.max().y;
    Ok(inside.then_some(found.domain))
}

/// [`rail_clear_of`] with `face` bounded over `uv_box`, or over its own UV domain where `None`.
///
/// # Errors
/// Those of the bound; a cancellation.
fn rail_clear_of_within(
    k: &Kernel,
    target: &Brep,
    face: FaceId,
    uv_box: Option<&Extent2d>,
    pieces: &[RailPiece],
    gap: f64,
) -> Result<bool> {
    prove_clear(k, pieces, gap, |centre, want| match uv_box {
        Some(uv_box) => {
            let surface = crate::topology::face::p2::surface(target, face)?.ok_or_else(|| {
                Failure::new(OP, BlendFailure::FaceHasNoSurface)
                    .with_status(SM_ERR_NULL_POINTER)
                    .at(EntityRef::Face(face))
                    .into_error()
            })?;
            crate::query::distance_bound::surface_distance_lower_bound(
                k,
                surface,
                Some(uv_box),
                centre,
                want,
            )
        }
        None => {
            crate::query::distance_bound::face_distance_lower_bound(k, target, face, centre, want)
        }
    })
}

/// The fit zones can overlap even when the entire rail stays outside
/// the vertex ball. Bound the same pieces as for face clearance.
pub(super) fn clears_vertex(k: &Kernel, curve: &Curve, point: Point3, zone: f64) -> Result<bool> {
    let interval = curve.natural_interval();
    let Some(pieces) = rail_pieces_with_kernel(Some(k), curve, interval.min(), interval.max())?
    else {
        return Ok(false);
    };
    prove_clear(k, &pieces, zone, |centre, _| {
        Ok(centre.distance(point) * (1. - crate::nurbs::math::gamma(8)))
    })
}

fn prove_clear(
    k: &Kernel,
    pieces: &[RailPiece],
    gap: f64,
    lower_bound: impl Fn(Point3, f64) -> Result<f64>,
) -> Result<bool> {
    use crate::nurbs::math::gamma;
    let mut stack: Vec<RailPiece> = pieces.iter().rev().cloned().collect();
    let mut bounded = 0;
    while let Some(piece) = stack.pop() {
        k.check_cancelled(OP)?;
        bounded += 1;
        if bounded > RAIL_PIECES {
            return Ok(false);
        }
        let Some((centre, radius)) = piece.ball() else {
            return Ok(false);
        };
        let want = (radius + gap) * (1.0 + gamma(2));
        let lower = lower_bound(centre, want)?;
        let clear = (lower - radius) * (1.0 - gamma(1));
        if clear > gap {
            continue;
        }
        if piece.depth >= RAIL_DEPTH {
            return Ok(false);
        }
        let (left, right) = piece.halves();
        stack.push(right);
        stack.push(left);
    }
    Ok(true)
}

/// Whether `curve` is certified farther than `gap` from every boundary edge shared by `face` and
/// `other`: used when [`rail_clear_of_within`] cannot prove clearance from `other`'s untrimmed UV
/// box (for example an annular plane whose UV box covers its inner hole beneath a tangent torus,
/// or a full-circle rail whose 3D ball subdivision would exceed `RAIL_PIECES`). Since `curve` is
/// connected on `face` and starts strictly inside `face`, staying farther than `gap` from every
/// boundary edge between `face` and `other` proves it never crosses into `other`.
///
/// # Errors
/// Those of the topology lookups.
fn rail_clear_of_shared_edges(
    target: &Brep,
    face: FaceId,
    other: FaceId,
    curve: &Curve,
    gap: f64,
) -> Result<bool> {
    if !gap.is_finite() || gap < 0.0 {
        return Ok(false);
    }
    let mut found = false;
    for e in face_p4::edges(target, face, None, false, None)? {
        if !edge::faces(target, e, None)?.contains(&other) {
            continue;
        }
        found = true;
        let Some(edge_curve) = edge::curve(target, e)? else {
            return Ok(false);
        };
        let Some(lower) = coaxial_ellipse_distance_lower_bound(curve, edge_curve) else {
            return Ok(false);
        };
        if lower.is_nan() || lower <= gap {
            return Ok(false);
        }
    }
    Ok(found)
}

/// A 3D ellipse's certified geometric frame for [`coaxial_ellipse_distance_lower_bound`].
struct EllipseFrame {
    origin: Point3,
    axis: Vec3,
    mid_radius: f64,
    half_eccentricity: f64,
}

impl EllipseFrame {
    /// Extracts an orthonormal frame and radial band `[mid_radius - half_eccentricity,
    /// mid_radius + half_eccentricity]` for a 3D analytic [`CurveKind::Ellipse`].
    fn of(curve: &Curve) -> Option<Self> {
        use crate::curve::curve::CurveKind;
        use crate::nurbs::math::gamma;
        let CurveKind::Ellipse(ellipse) = curve.kind() else {
            return None;
        };
        if curve.dim() != 3 {
            return None;
        }
        let pos = ellipse.position();
        let (x, y) = (pos.x_axis(), pos.y_axis());
        if ![x.dot(x) - 1.0, y.dot(y) - 1.0, x.dot(y)]
            .iter()
            .all(|v| v.is_finite() && v.abs() <= gamma(4))
        {
            return None;
        }
        let axis = x.cross(y).unitize().ok()?;
        let (rx, ry) = (ellipse.x_radius().abs(), ellipse.y_radius().abs());
        let origin = pos.origin();
        if ![origin.x, origin.y, origin.z, axis.x, axis.y, axis.z, rx, ry]
            .iter()
            .all(|v| v.is_finite())
        {
            return None;
        }
        let (lo, hi) = (rx.min(ry), rx.max(ry));
        Some(Self {
            origin,
            axis,
            mid_radius: 0.5 * (lo + hi),
            half_eccentricity: 0.5 * (hi - lo),
        })
    }
}

/// A certified lower bound on `inf_{p in a, q in b} ||p - q||` for two 3D analytic ellipses (or
/// arcs thereof, since an arc is a subset of its full ellipse) whose axes are nearly coaxial.
///
/// Decomposing `b`'s centre relative to `a`'s axis as `dz * axis_a + d_perp` and tilting `b`'s
/// circle of radius `R_b` onto `axis_a` shifts every point by at most
/// `||d_perp|| + sqrt(2) * R_b * ||axis_a - s * axis_b||` (since for any unit vector `u` orthogonal
/// to `axis_b` with `c = |u . axis_a| <= tilt <= 1`, the distance to its unit projection orthogonal
/// to `axis_a` is `sqrt(2 (1 - sqrt(1 - c^2))) <= sqrt(2) c`). For the resulting coaxial circles,
/// Pythagoras and the reverse triangle inequality give `sqrt(dz^2 + (R_a - R_b)^2)`, minus both
/// eccentricity half-widths and conservative rounding (`gamma(32)` at the coordinates' scale).
fn coaxial_ellipse_distance_lower_bound(a: &Curve, b: &Curve) -> Option<f64> {
    use crate::nurbs::math::gamma;
    let fa = EllipseFrame::of(a)?;
    let fb = EllipseFrame::of(b)?;
    // Tilt the smaller circle onto the larger circle's axis for the tighter perturbation bound.
    let (primary, secondary) = if fa.mid_radius >= fb.mid_radius {
        (fa, fb)
    } else {
        (fb, fa)
    };
    let sign = if primary.axis.dot(secondary.axis) >= 0.0 {
        1.0
    } else {
        -1.0
    };
    let tilt = (primary.axis - secondary.axis * sign).length();
    if !tilt.is_finite() || tilt > 1.0 {
        return None;
    }
    let delta = secondary.origin - primary.origin;
    let dz = delta.dot(primary.axis);
    let d_perp = (delta - primary.axis * dz).length();
    let dr = (primary.mid_radius - secondary.mid_radius).abs();
    let ideal = crate::math::det::hypot(dz, dr);
    let scale = primary.origin.length()
        + secondary.origin.length()
        + primary.mid_radius
        + secondary.mid_radius;
    let rounding = gamma(32) * (1.0 + scale);
    let slack = primary.half_eccentricity
        + secondary.half_eccentricity
        + d_perp
        + std::f64::consts::SQRT_2 * secondary.mid_radius * tilt
        + rounding;
    let lower = ideal - slack;
    lower.is_finite().then_some(lower.max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::surface::surface::SurfaceKind;

    #[test]
    fn a_grid_join_can_move_past_sections_but_cannot_hide_a_hole() {
        // With the old Join at section 8, the support must include
        // sections 0 through 4. Reverse the parameterisation as well.
        for join_at_start in [false, true] {
            let span = GridSpan {
                rail: 0,
                face: FaceId::from_index(0),
                join_at_start,
            };
            let covers = |missing: &[usize]| {
                let mut kept = if join_at_start { 1..9 } else { 0..8 };
                kept.clone().all(|i| {
                    let j = if join_at_start { 8 - i } else { i };
                    span.trim(&mut kept, i, 4, missing.contains(&j))
                })
            };
            assert!(covers(&[]));
            assert!(covers(&[5, 6, 7]));
            assert!(!covers(&[4, 5, 6, 7]));
            assert!(!covers(&[5, 7]));
            assert!(!covers(&[0]));
        }
    }

    /// A cylinder's offset toward its axis folds past its radius, and away from it never: the
    /// bound proves the offset regular at 4.5 toward the axis of a radius 5 cylinder and away
    /// from it at 20, and not at 5.1 toward it.
    #[test]
    fn a_cylinder_s_offset_is_proved_regular_below_its_radius_only() {
        check_cylinder_offsets(Point3::new(0.0, 0.0, 0.0));
    }

    /// The offset proof used to run out of subdivisions far from the origin.
    #[test]
    fn translating_a_cylinder_preserves_the_offset_proof() {
        check_cylinder_offsets(Point3::new(350.0, -200.0, 110.0));
    }

    fn check_cylinder_offsets(origin: Point3) {
        let mut k = Kernel::default();
        let b =
            crate::primitive::api_primitives::create_cylinder(&mut k, origin, 5.0, 10.0).unwrap();
        let face = b
            .faces()
            .ids()
            .find(|&f| {
                matches!(
                    crate::topology::face::p2::surface(&b, f)
                        .unwrap()
                        .unwrap()
                        .kind(),
                    SurfaceKind::Cone(_)
                )
            })
            .unwrap();
        let domain = crate::topology::face::p2::uv_domain(&b, face).unwrap();
        let at = Point2::new(
            0.5 * (domain.min.x + domain.max.x),
            0.5 * (domain.min.y + domain.max.y),
        );
        let surface = crate::topology::face::p2::surface(&b, face)
            .unwrap()
            .unwrap();
        let p = surface.evaluate_point(&k, at).unwrap();
        let n = surface
            .evaluate_normal(
                &k,
                at,
                crate::nurbs::knots::Side::Left,
                crate::nurbs::knots::Side::Left,
            )
            .unwrap();
        // the offset along the normal that moves toward the axis
        let inward = if (p.x - origin.x) * n.x + (p.y - origin.y) * n.y > 0.0 {
            -1.0
        } else {
            1.0
        };
        assert!(offset_proved_regular(&k, &b, face, 4.5 * inward, at).unwrap());
        assert!(offset_proved_regular(&k, &b, face, -20.0 * inward, at).unwrap());
        assert!(!offset_proved_regular(&k, &b, face, 5.1 * inward, at).unwrap());
    }

    /// The NURB of the one face of a radius 5 sphere about the origin, a box of its parameters
    /// clear of its poles (the middle third of `v`, all of `u`), and the sign of the offset
    /// along the NURB's normal that moves toward the centre.
    fn sphere_net(k: &mut Kernel) -> (crate::nurbs::srf_basic::Surface, [f64; 4], f64) {
        let b = crate::primitive::api_primitives::create_sphere(k, Point3::new(0.0, 0.0, 0.0), 5.0)
            .unwrap();
        let face = b
            .faces()
            .ids()
            .find(|&f| crate::topology::face::p2::surface(&b, f).unwrap().is_some())
            .unwrap();
        let surface = crate::topology::face::p2::surface(&b, face)
            .unwrap()
            .unwrap();
        let with = crate::topology::brep::p3::with_nurb(k, surface)
            .unwrap()
            .unwrap();
        let nurb = with.gw_nurb().unwrap().clone();
        let (u0, u1) = (nurb.u_knots()[0], *nurb.u_knots().last().unwrap());
        let (v0, v1) = (nurb.v_knots()[0], *nurb.v_knots().last().unwrap());
        let third = (v1 - v0) / 3.0;
        let uv_box = [u0, u1, v0 + third, v1 - third];
        // the NURB's normal at the box's middle, against the way out of the sphere
        let at = Point2::new(0.5 * (u0 + u1), 0.5 * (v0 + v1));
        let [p, du, dv, _, _, _] = surface.evaluate_2nd_derivatives(k, at, true, true).unwrap();
        (nurb, uv_box, -p.dot(du.cross(dv)).signum())
    }

    /// A ball of radius 12 rolling inside a radius 5 sphere: both factors `1 - d / 5` are
    /// negative, so their product is positive (a product test alone passes it), and the offset
    /// is the sphere of radius 7 turned inside out. The bound refuses it, and proves 2 toward
    /// the centre and 12 away from it.
    #[test]
    fn a_sphere_s_offset_past_its_centre_is_refused() {
        let mut k = Kernel::default();
        let (nurb, uv_box, inward) = sphere_net(&mut k);
        assert!(nurb_offset_unfolded(&k, &nurb, 2.0 * inward, uv_box).unwrap());
        assert!(nurb_offset_unfolded(&k, &nurb, -12.0 * inward, uv_box).unwrap());
        assert!(!nurb_offset_unfolded(&k, &nurb, 12.0 * inward, uv_box).unwrap());
    }

    /// A non-finite offset, control point or knot is not proved (the enclosures' folds would
    /// drop a NaN).
    #[test]
    fn the_fold_bound_refuses_a_nan() {
        let mut k = Kernel::default();
        let (nurb, uv_box, inward) = sphere_net(&mut k);
        assert!(nurb_offset_unfolded(&k, &nurb, 2.0 * inward, uv_box).unwrap());
        assert!(!nurb_offset_unfolded(&k, &nurb, f64::NAN, uv_box).unwrap());
        let mut net = nurb.cpts();
        net[1][1].x = f64::NAN;
        let (p, q) = nurb.degrees();
        let broken = crate::nurbs::srf_basic::Surface::new(
            net,
            p,
            q,
            nurb.u_knots().to_vec(),
            nurb.v_knots().to_vec(),
        )
        .unwrap();
        assert!(!nurb_offset_unfolded(&k, &broken, 2.0 * inward, uv_box).unwrap());
    }

    #[test]
    fn both_ends_outside_the_vertex_do_not_prove_the_whole_rail_is_clear() {
        use crate::curve::line::Line;

        let k = Kernel::default();
        let grid = Point3::new(1., 2., 3.);
        let clear = |height| {
            let middle = grid + Vec3::Y * height;
            let line =
                Line::create_line_segment(3, middle - Vec3::X, middle + Vec3::X, None).unwrap();
            clears_vertex(&k, &Curve::from(line), grid, 0.125).unwrap()
        };
        assert!(!clear(0.));
        assert!(!clear(0.125));
        assert!(clear(0.15));
    }

    /// A seam with a right angle at a knot, from (0, 0, 0) through (1, 0, 0) to
    /// (1, 1, 0). At the knot the piece ahead is the one toward the end travelling up
    /// the parameter and the one back to the start travelling down it, whichever end
    /// of the seam the corner is at. Away from the knot both readings agree.
    #[test]
    fn a_kinked_curve_is_read_on_the_piece_ahead() {
        use crate::nurbs::crv_basic::Curve as NlCurve;
        use crate::nurbs::math::{CPoint, NOW};

        let k = Kernel::default();
        let pw = vec![
            CPoint::new(0.0, 0.0, 0.0, NOW),
            CPoint::new(1.0, 0.0, 0.0, NOW),
            CPoint::new(1.0, 1.0, 0.0, NOW),
        ];
        let nl = NlCurve::new(pw, 1, vec![0.0, 0.0, 0.5, 1.0, 1.0]).unwrap();
        let seam = Curve::from(crate::nurbs::b_spline_curve::BSplineCurve::from_nurb(
            nl, 3, false,
        ));
        let start = Point3::new(0.0, 0.0, 0.0);
        let kink = Point3::new(1.0, 0.0, 0.0);
        let end = Point3::new(1.0, 1.0, 0.0);
        for (sense, ahead) in [(1.0, end), (-1.0, start)] {
            let at = derivatives_ahead(&k, &seam, 0.5, 1, sense).unwrap();
            assert!(at[0].distance(kink) < 1e-12, "{sense}: {:?}", at[0]);
            let travel = at[1] * sense;
            let to = ahead - kink;
            assert!(travel.cross(to).length() < 1e-12, "{sense}: {travel:?}");
            assert!(travel.dot(to) > 0.5, "{sense}: {travel:?}");
        }
        for sense in [1.0, -1.0] {
            let at = derivatives_ahead(&k, &seam, 0.25, 1, sense).unwrap();
            let travel = at[1] * sense;
            assert!(
                travel.cross(Vec3::X).length() < 1e-12,
                "{sense}: {travel:?}"
            );
            assert!(travel.dot(Vec3::X) * sense > 0.5, "{sense}: {travel:?}");
        }
    }

    /// `grid_contact` reads the second derivative too. A quadratic with one interior
    /// knot is C1 there, and its second derivative is constant on each piece and jumps
    /// at the knot: at the knot it is the one of the piece ahead, the same as inside
    /// that piece, and the two pieces' differ.
    #[test]
    fn a_second_derivative_at_a_knot_is_the_piece_ahead_s() {
        use crate::nurbs::crv_basic::Curve as NlCurve;
        use crate::nurbs::math::{CPoint, NOW};

        let k = Kernel::default();
        let pw = vec![
            CPoint::new(0.0, 0.0, 0.0, NOW),
            CPoint::new(1.0, 0.0, 0.0, NOW),
            CPoint::new(2.0, 1.0, 0.0, NOW),
            CPoint::new(3.0, 3.0, 0.0, NOW),
        ];
        let nl = NlCurve::new(pw, 2, vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0]).unwrap();
        let seam = Curve::from(crate::nurbs::b_spline_curve::BSplineCurve::from_nurb(
            nl, 3, false,
        ));
        let second = |t: f64, sense: f64| derivatives_ahead(&k, &seam, t, 2, sense).unwrap()[2];
        let (below, above) = (second(0.25, 1.0), second(0.75, 1.0));
        assert!(below.distance(above) > 1.0, "{below:?} {above:?}");
        assert!(second(0.5, 1.0).distance(above) < 1e-9, "{above:?}");
        assert!(second(0.5, -1.0).distance(below) < 1e-9, "{below:?}");
        // the first derivative is the same on both pieces there
        let first = |sense: f64| derivatives_ahead(&k, &seam, 0.5, 1, sense).unwrap()[1];
        assert!(first(1.0).distance(first(-1.0)) < 1e-9);
    }

    #[test]
    fn a_disjoint_pick_does_not_change_the_grid_component() {
        let ends = [vec![2, 3], vec![7, 8], vec![1, 2], vec![3, 4]];
        assert_eq!(connected_rounds(&ends, 1), [0, 2, 3]);
        assert_eq!(connected_rounds(&ends, 4), [0, 2, 3]);
        assert_eq!(connected_rounds(&ends, 7), [1]);
    }

    #[test]
    fn grid_refinement_checks_the_far_end_before_changing_any_zone() {
        use crate::topology::vertex;
        let mut k = Kernel::default();
        for move_far in [false, true] {
            let mut b =
                crate::primitive::api_primitives::create_box(&mut k, Vec3::ZERO, 10., 10., 10.)
                    .unwrap();
            let e = b.edges().ids().next().unwrap();
            let (Some(grid), Some(far)) = edge::start_end_vertices(&b, e).unwrap() else {
                panic!("box edge without ends");
            };
            let tol = b.tolerance();
            edge::set_tolerance(&mut b, e, 2. * tol, false, false).unwrap();
            vertex::set_tolerance(&mut b, far, 2. * tol, false, false).unwrap();
            if move_far {
                // Both old zones cover this gap together. After a
                // reduction to part tolerance they would leave a gap.
                b.vertex_mut(far).unwrap().point += Vec3::X * (3.5 * tol);
            }
            let mut session = FilletSession::new(&mut k, &mut b).unwrap();
            session
                .grid_zones
                .refine(&k, session.objects.target, grid, false)
                .unwrap();
            assert_eq!(
                edge::tolerance(session.target(), e).unwrap(),
                if move_far { 2. * tol } else { tol }
            );
            drop(session);
            assert_eq!(edge::tolerance(&b, e).unwrap(), 2. * tol);
        }
    }

    #[test]
    fn an_uncertain_terminal_pole_may_lie_outside_the_grid_zone() {
        let piece = RailPiece {
            h: vec![[0., 0., 0., 1.], [0., 1., 0., 1.]],
            err: 1e-4,
            depth: 0,
        };
        assert!(!departs_line(
            &[piece],
            Vec3::ZERO,
            Vec3::Z,
            Vec3::Y,
            Vec3::ZERO,
            0.1,
            1e-5
        ));
    }

    #[test]
    fn a_rail_starting_inside_the_grid_zone_can_cross_the_seam_far_away() {
        let grid = Vec3::ZERO;
        let check = |y: f64, reverse: bool| {
            let mut h = vec![[0., y, 0., 1.], [0., 0.2, 10., 1.]];
            if reverse {
                h.reverse();
            }
            departs_line(
                &[RailPiece {
                    h,
                    err: 0.,
                    depth: 0,
                }],
                grid,
                Vec3::Z,
                Vec3::new(0., (y + 0.2) / 2., 5.),
                grid,
                0.1,
                0.1,
            )
        };
        for reverse in [false, true] {
            // At t = 1/5 the segment reaches y = 0 at z = 2,
            // twenty times the radius of the shared vertex zone.
            assert!(!check(-0.05, reverse));
            // Even a small deficit can put the crossing beyond z=0.1.
            assert!(!check(-0.0025, reverse));
            // A crossing proved inside the zone shares the vertex.
            assert!(check(-0.001, reverse));
            assert!(check(-f64::EPSILON, reverse));
            assert!(check(0., reverse));
            assert!(check(0.05, reverse));
        }
    }

    #[test]
    fn only_a_terminal_control_point_may_touch_the_grid() {
        let grid = Vec3::new(0., 0., 0.);
        let first = [0., 0., 0., 1.];
        let last = [0., 2., 0., 1.];
        let clear = [0., 1., 0., 2.];
        let check = |h| {
            departs_line(
                &[RailPiece {
                    h,
                    err: 0.,
                    depth: 0,
                }],
                grid,
                Vec3::new(0., 0., 1.),
                Vec3::new(0., 1., 0.),
                grid,
                0.1,
                EFF_ZERO,
            )
        };
        assert!(check(vec![first, clear, last]));
        assert!(check(vec![[0., 0.01, 0., 1.], clear, last]));
        assert!(!check(vec![[0., -0.01, 0., 1.], clear, last]));
        assert!(!check(vec![[0., 0.01, 1., 1.], clear, last]));
        assert!(check(vec![last, clear, first]));
        assert!(check(vec![clear, last]));
        assert!(!check(vec![first, clear, first]));
        assert!(!check(vec![last, first, clear]));
        assert!(!check(vec![[0., 0., 1., 1.], clear, last]));
        assert!(!check(vec![first, [0., -1., 0., 1.], last]));
        assert!(!check(vec![first, [0., 0.19, 0., 2.], last]));
        assert!(!check(vec![first, [0., 1., 0., -1.], last]));
        assert!(!check(vec![first, [0., f64::NAN, 0., 1.], last]));
    }

    /// A rail with a NaN control point gives no pieces, and a piece with one no ball: the
    /// control-point folds (`f64::min`, `f64::max`) would drop it and leave a finite ball.
    #[test]
    fn the_rail_certificate_refuses_a_nan() {
        use crate::nurbs::crv_basic::Curve as NlCurve;
        use crate::nurbs::math::{CPoint, NOW};
        let curve = |y: f64| {
            let pw = vec![
                CPoint::new(0.0, 0.0, 0.0, NOW),
                CPoint::new(1.0, y, 0.0, NOW),
                CPoint::new(2.0, 0.0, 0.0, NOW),
            ];
            let nl = NlCurve::new(pw, 2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).unwrap();
            Curve::from(crate::nurbs::b_spline_curve::BSplineCurve::from_nurb(
                nl, 3, false,
            ))
        };
        let pieces = rail_pieces(&curve(1.0), 0.0, 1.0).unwrap().unwrap();
        assert!(pieces.iter().all(|p| p.ball().is_some()));
        assert!(rail_pieces(&curve(f64::NAN), 0.0, 1.0).unwrap().is_none());
        let piece = RailPiece {
            h: vec![
                [0.0, 0.0, 0.0, 1.0],
                [f64::NAN, 1.0, 0.0, 1.0],
                [2.0, 0.0, 0.0, 1.0],
            ],
            err: 0.0,
            depth: 0,
        };
        assert!(piece.ball().is_none());
    }

    /// Certified lower bound between coaxial analytic circles: proves separation for the #26081
    /// rollover circle (r = 3.8948125, z = 9.77e-9) against the tangent seam circle (r = 3.895,
    /// z = 0) and refuses non-coaxial or tilted circles when their slack exceeds separation.
    #[test]
    fn coaxial_ellipse_distance_lower_bound_certifies_separation() {
        use crate::curve::ellipse::Ellipse;
        use crate::geom::axis2_placement::Axis2Placement;

        let k = Kernel::default();
        let circle = |origin: Point3, x_dir: Vec3, y_dir: Vec3, radius: f64| -> Curve {
            let frame = Axis2Placement::new(origin, x_dir, y_dir);
            Ellipse::create_canonical_circle(&k, &frame, radius, None, None)
                .unwrap()
                .into()
        };
        let seam = circle(Point3::new(0.0, 0.0, 0.0), Vec3::X, Vec3::Y, 3.895);
        let rail = circle(
            Point3::new(0.0, 0.0, 9.7656e-9),
            Vec3::X,
            Vec3::Y,
            3.8948125,
        );
        let lower = coaxial_ellipse_distance_lower_bound(&rail, &seam).unwrap();
        assert!(
            (lower - 0.0001875).abs() < 1e-10,
            "coaxial separation {lower}"
        );
        // Perpendicular circles are not coaxial: no bound returned.
        let perp = circle(Point3::new(0.0, 0.0, 0.0), Vec3::X, Vec3::Z, 3.8948125);
        assert!(coaxial_ellipse_distance_lower_bound(&perp, &seam).is_none());
        // A lateral centre shift larger than radial separation reduces the bound to 0.
        let shifted = circle(Point3::new(0.001, 0.0, 0.0), Vec3::X, Vec3::Y, 3.8948125);
        assert_eq!(
            coaxial_ellipse_distance_lower_bound(&shifted, &seam).unwrap(),
            0.0
        );
    }
}
