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
//! | `solved_join`, `grid_departure`, `trims_within_live_zones`, `departure_zones`, `departs_line`, `SeamPlane`, `plane_support`, `trim_hull_points`, `plane_hull_reach`, `wall_meets_only_at_grid`, `enclosure_reach`, `enclosure_bound` (private) | none |
//!
//! The sections only propose such a rollover: it is accepted after the trace, once each rolled
//! rail, as trimmed, is proved on the face beyond (`rail_within_face`: a point of it on the
//! face, and the whole rail farther than the solver's fit tolerance and twice the face's
//! largest edge tolerance (each at least the body's tolerance) from every other face across an
//! edge of the face, by the certified distance bounds of [`crate::query::distance_bound`] on
//! the rail's Bézier pieces). At a tangent grid a separating plane through the straight
//! shared edge can instead prove departure from that edge, including a contact at the grid,
//! where the original face lies on the plane's other side: proved for a face on a plane by
//! the hull of its trims, never for a curved one, which can bow onto the rail's side; the
//! rail's points within the face's reach of that plane, or of the face's own plane turned
//! about the edge, lie within the grid's zone.
//! Without a proof the blend is refused. The proposal's "the face beyond's offset
//! by the ball does not fold" is a bound too (`nurb_offset_unfolded`: `I - d II` positive
//! definite at every point of the face's parameter box, by rounded interval arithmetic).
//!
//! Deviations: none of upstream's; there is no recursion (the rail's pieces wait on a stack, at
//! most `RAIL_PIECES` of them for each face, each halved at most `RAIL_DEPTH` times, and so do a
//! seam's arcs at a grid (`arc_within`), at most as many of them for each seam; the fold
//! bound's boxes likewise, at most `FOLD_BOXES`, each halved at most `FOLD_DEPTH` times).

use std::collections::BTreeMap;

use super::ball_regular::{ball_section_at, ball_section_from, set_ball_radius};
use super::{FilletBody, FilletObject, FilletSession, SessionObjects, SolverObject};
use crate::blend::edge_support::{
    edge_support, EdgeSupport, FanParameter, CURVE_TOL, LINE_SAMPLES,
};
use crate::blend::fillet_custom_solver::{OffsetSurface, SurfaceId};
use crate::blend::fillet_executive::p3::{FilletExecutive, VertexEntry};
use crate::blend::fillet_geom::p1::{FilletBrep, FilletSolverId, FilletVertexType};
use crate::blend::fillet_solver::p1::{
    test_manifold_tangent_rollover, FilletSolver, FilletSurfaceGenerator,
    FilletSurfaceGeneratorType, GridJoin, OffsetSurfaceSlot, RolledEdge, RolloverProof, SeamDomain,
};
use crate::blend::fillet_solver::p5::{edge_bounds_material, is_concave_edge};
use crate::blend::fillet_tangent_rollover::{tangent_rollover_supports, Rollover};
use crate::curve::curve::Curve;
use crate::error::blend::{BlendFailure, SolverFailure};
use crate::error::topology::TopologyFailure;
use crate::error::{EntityRef, Failure, Result, SolidError, SM_ERR, SM_ERR_NULL_POINTER};
use crate::geom::extent2d::Extent2d;
use crate::geom::tol::ANG_TOL_RAD;
use crate::intersect::point_class::{PointClassType, PointClassification};
use crate::intersect::surface_intersector::p1::{SrfIndex, TsectPnt};
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec3, EFF_ZERO};
use crate::nurbs::knots::Side as KnotSide;
use crate::query::api_queries::face_normal_at_uv;
use crate::query::face::p1::proved_uv_box;
use crate::surface::offset_surface::SS_UNKNOWN;
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::p4 as face_p4;
use crate::topology::{edge, Brep, EdgeId, FaceId, VertexId};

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
    /// The session builds the pieces of edges split where their ball's contact crosses a
    /// tangent seam (`FilletSession::set_seam_split`): only then does a piece's end on that
    /// seam roll over as such (the section walk, [`end_contact_beside`], [`end_on_far_edge`],
    /// the second hop and the other side's trial in [`rails_wholly_past`], and
    /// [`seam_section_end`]); every other round rolls over as before.
    pub(super) seam_split: bool,
}

/// The topology tested in `grid_sides`, independent of how far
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

/// Each vertex of the picks' edges with the picks (index and vertices)
/// that have it.
type PickIndex<'a, V, P> = BTreeMap<V, Vec<(usize, &'a P)>>;

/// The [`PickIndex`] of `ends`, each pick's vertices read once.
fn pick_index<V: Copy + Ord, P: AsRef<[V]>>(ends: &[P]) -> PickIndex<'_, V, P> {
    let mut picks: PickIndex<'_, V, P> = BTreeMap::new();
    for (i, pair) in ends.iter().enumerate() {
        for &v in pair.as_ref() {
            picks.entry(v).or_default().push((i, pair));
        }
    }
    picks
}

/// The picks of `index` connected to `at`, and their vertices (`at`
/// among them). Each member's vertices are read once.
fn connected_in<V: Copy + Ord, P: AsRef<[V]>>(
    index: &PickIndex<'_, V, P>,
    at: V,
) -> (
    std::collections::BTreeSet<usize>,
    std::collections::BTreeSet<V>,
) {
    let mut members = std::collections::BTreeSet::new();
    let mut reached = std::collections::BTreeSet::from([at]);
    let mut open = vec![at];
    while let Some(v) = open.pop() {
        for &(i, pair) in index.get(&v).into_iter().flatten() {
            if !members.insert(i) {
                continue;
            }
            for &w in pair.as_ref() {
                if reached.insert(w) {
                    open.push(w);
                }
            }
        }
    }
    (members, reached)
}

/// Each near component is reached once, even if several of its picks
/// share a grid. The members of a component stay in selection order.
fn near_components<V: Copy + Ord, P: AsRef<[V]>>(
    index: &PickIndex<'_, V, P>,
    seeds: impl IntoIterator<Item = V>,
) -> Vec<std::collections::BTreeSet<usize>> {
    let mut seen = std::collections::BTreeSet::new();
    let mut components = Vec::new();
    for at in seeds {
        if !seen.contains(&at) {
            let (members, reached) = connected_in(index, at);
            seen.extend(reached);
            components.push(members);
        }
    }
    components
}

/// Sort the values of each group of `slots` (`group` naming a slot's,
/// `None` leaving the slot as it is) by `key`, within the slots that
/// group held.
fn sort_within_groups<T: Copy, G: Ord, K: Ord>(
    slots: &mut [T],
    mut group: impl FnMut(&T) -> Option<G>,
    mut key: impl FnMut(&T) -> K,
) {
    let mut groups = BTreeMap::<G, Vec<&mut T>>::new();
    for slot in slots {
        if let Some(g) = group(&*slot) {
            groups.entry(g).or_default().push(slot);
        }
    }
    for held in groups.into_values() {
        let mut values: Vec<T> = held.iter().map(|slot| **slot).collect();
        values.sort_by_key(&mut key);
        for (slot, value) in held.into_iter().zip(values) {
            *slot = value;
        }
    }
}

/// A chain member's place in the trace order: its chain's two ends, its
/// depth from the nearer end (the deepest first) and its edge.
type ChainRank = (VertexId, VertexId, std::cmp::Reverse<usize>, EdgeId);

/// Rank the members of each uniform open round chain that passes a
/// tangent grid, from the chain's interior out. Every pick's edge counts
/// at its vertices (`ends`), whatever its section, and a closed edge
/// counts twice at its one vertex. So a pick that cannot join a chain
/// (no `inputs`, a chamfer, another radius) still ends any chain it
/// meets, as a branch, and a disjoint pick is a path of its own. A path
/// is ranked only when every member is a circular round of one radius
/// and a member, an end one included, borders a grid (`grid`).
///
/// # Errors
/// A walk that revisits an edge, and those of `grid`.
fn chain_ranks(
    ids: &[FilletSolverId],
    ends: &[Vec<VertexId>],
    inputs: &[Option<Inputs>],
    mut grid: impl FnMut(&Inputs) -> Result<bool>,
) -> Result<BTreeMap<FilletObject, ChainRank>> {
    let mut links = BTreeMap::<VertexId, Vec<_>>::new();
    for ((&id, pair), input) in ids.iter().zip(ends).zip(inputs) {
        let (a, b) = match *pair.as_slice() {
            [a, b] => (a, b),
            [a] => (a, a),
            _ => continue,
        };
        let (solver, input) = (FilletObject::Solver(id), input.as_ref());
        links.entry(a).or_default().push((b, solver, input));
        links.entry(b).or_default().push((a, solver, input));
    }
    let mut ranks = BTreeMap::new();
    // A chain ends at a free end or a branch. Follow only degree-two
    // vertices, so an unrelated rim meeting the chain is never traced
    // as part of it. Ignore closed loops and visit each path just once.
    for (&start, choices) in links.iter().filter(|(_, l)| l.len() != 2) {
        'paths: for &(mut at, solver, first) in choices {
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
            if start >= at || path.len() < 3 {
                continue;
            }
            // The sign of an offset follows the orientation of its
            // supporting face. Only its magnitude is the ball radius.
            let Some(radius) = first.map(|f| f.offsets.map(f64::abs)) else {
                continue;
            };
            let uniform = |i: &&Inputs| !i.chamfer && i.offsets.map(f64::abs) == radius;
            let mut members = Vec::new();
            for (solver, input) in path {
                let Some(input) = input.filter(uniform) else {
                    continue 'paths;
                };
                members.push((solver, input));
            }
            // Identify the grid by the support topology even when a
            // small round has yet to roll past the triangular face. A
            // round at an open end of the chain can border one too: its
            // Join moves only at the end it shares.
            let mut borders = false;
            for &(_, input) in &members {
                if grid(input)? {
                    borders = true;
                    break;
                }
            }
            if !borders {
                continue;
            }
            let indices = 0..members.len();
            for ((solver, input), (left, right)) in
                members.into_iter().zip(indices.clone().zip(indices.rev()))
            {
                // Depth is independent of which end we walked from.
                ranks.insert(
                    solver,
                    (start, at, std::cmp::Reverse(left.min(right)), input.edge),
                );
            }
        }
    }
    Ok(ranks)
}

/// Put the ranked members in their chains' trace order, in the slots
/// the ranked members of their connected selection held, so every other
/// pick, and every other selection, keeps its slots. At a corner of two
/// members the deeper goes first. The corners of a connected selection
/// made only of ranked members are visited in vertex order, within the
/// slots that selection's vertices held. A disjoint pick or chain
/// therefore keeps its corners where they were, and a selection that
/// meets an unranked pick (a branch) keeps its own corner order. The
/// selections are indexed once and each walked once.
fn order_executive<P: AsRef<[VertexId]>>(
    exec: &mut FilletExecutive<FilletObject>,
    ids: &[FilletSolverId],
    ends: &[P],
    ranks: &BTreeMap<FilletObject, ChainRank>,
) {
    use std::collections::{BTreeMap, BTreeSet};
    if ranks.is_empty() {
        return;
    }
    let ranked = |i: usize| {
        let solver = ids.get(i).copied().map(FilletObject::Solver);
        solver.filter(|s| ranks.contains_key(s))
    };
    // Each selection with a ranked member, named by its first such pick:
    // its ranked solvers, and its vertices when every member is ranked.
    let index = pick_index(ends);
    let mut solver_selection = BTreeMap::new();
    let mut corner_selection = BTreeMap::new();
    let mut seen = BTreeSet::new();
    for (i, pair) in ends.iter().enumerate() {
        if ranked(i).is_none() || seen.contains(&i) {
            continue;
        }
        let Some(&v) = pair.as_ref().first() else {
            continue;
        };
        let (members, vertices) = connected_in(&index, v);
        let whole = members.iter().all(|&j| ranked(j).is_some());
        solver_selection.extend(members.iter().filter_map(|&j| ranked(j)).map(|s| (s, i)));
        seen.extend(members);
        if whole {
            corner_selection.extend(vertices.into_iter().map(|w| (w, i)));
        }
    }
    sort_within_groups(
        &mut exec.solvers,
        |s| solver_selection.get(s).copied(),
        |s| ranks.get(s),
    );
    for entry in exec.vertex_corner_map.values_mut() {
        if let VertexEntry::SolverEdgeuses(pending) = entry {
            if pending.len() == 2 {
                pending
                    .sort_by_key(|eu| exec.edgeuse_solver_map.get(eu).and_then(|s| ranks.get(s)));
            }
        }
    }
    let selection = |v: &Option<FilletObject>| {
        let Some(FilletObject::Topology(FilletBody::Target, EntityRef::Vertex(x))) = v else {
            return None;
        };
        corner_selection.get(x).copied()
    };
    sort_within_groups(&mut exec.filleted_vertices, selection, |&v| v);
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
        let ranks = chain_ranks(ids, ends, inputs, |input| {
            borders_grid(k, self.objects.target, input)
        })?;
        order_executive(&mut self.executive, ids, ends, &ranks);
        Ok(())
    }
    /// Fit only the connected rounds that share a near grid. The
    /// part tolerance already used for small circular blends applies
    /// to the fit. Neither the vertex nor edge zones are changed.
    fn settle_grids(
        &mut self,
        ids: &[FilletSolverId],
        inputs: &[Option<Inputs>],
        plan: GridPlan,
    ) -> Result<()> {
        // the fit skips a solver the session does not hold, whose read-back
        // would fail only once the rounds beside it are fitted
        for &id in ids.iter().take(plan.ends.len()) {
            self.objects.solver(id)?;
        }
        let mut slots = std::collections::BTreeSet::new();
        for members in plan.near {
            if members.iter().all(|&i| {
                inputs
                    .get(i)
                    .and_then(Option::as_ref)
                    .is_some_and(|input| !input.chamfer)
            }) {
                slots.extend(
                    members
                        .iter()
                        .filter_map(|&i| ids.get(i).map(|id| id.0 as usize)),
                );
            }
        }
        if !slots.is_empty() {
            self.objects.fit_rounds(|i| slots.contains(&i));
        }
        for (&id, grid_end) in ids.iter().zip(plan.ends) {
            self.objects.solver_mut(id)?.base_mut().grid_end = grid_end;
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
        // a session that builds the pieces of an edge split at a tangent seam marks its
        // solvers so, for the corners where the pieces meet
        // (`FilletSolver::seam_split`)
        let seam_split = self.executive.seam_split;
        for &id in &ids {
            self.objects.solver_mut(id)?.base_mut().seam_split = seam_split;
        }
        let ends = self.rounds_ends(&ids)?;
        let mut grids = Vec::new();
        let mut unbuilt = Vec::new();
        let mut proposals = Vec::new();
        proposals
            .try_reserve_exact(ids.len())
            .map_err(|_| SolidError::topology(OP, TopologyFailure::AllocationFailed))?;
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
        // each edge's tangency, asked by every round's apart test of the faces beside it: worked
        // out once for all the rounds (the body does not change in this loop), not once a round
        // (a plate's face beside 408 rims has their 1632 edges: #6478)
        let mut tangency = Tangency::default();
        for (i, &id) in ids.iter().enumerate() {
            let mut proof = RolloverProof::AfterTrace;
            let Some(inputs) = all_inputs.get(i).and_then(Option::as_ref) else {
                proposals.push((id, proof, [None, None]));
                continue;
            };
            let apart = if lone {
                Apart::No
            } else {
                self.round_apart(k, i, ends.as_deref(), inputs, &decided, &mut tangency)?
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
                    proof = RolloverProof::ClosedForm;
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
                    if let Some(limit) = rolled_end_unbuilt(
                        k,
                        on,
                        solver,
                        inputs,
                        i,
                        ends.as_deref(),
                        &mut tangency,
                    )? {
                        unbuilt.push((id, limit));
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
                    &mut tangency,
                )?
            };
            proposals.push((id, proof, rollovers));
        }
        let plan = self.install_rollovers(k, ends.as_deref(), &grids, proposals)?;
        self.objects.rolled_ends_unbuilt = unbuilt;
        // Adjacent solvers share the contacts. A coarser fit on either
        // side would let insertion identify the two ends of the short rail.
        if let Some(ends) = ends {
            if ids.len() >= 3 {
                self.order_grid_chains(k, &ids, &ends, &all_inputs)?;
            }
            self.settle_grids(&ids, &all_inputs, plan)?;
        }
        Ok(())
    }

    /// Check every grid before replacing any support.
    fn install_rollovers(
        &mut self,
        k: &Kernel,
        ends: Option<&[Vec<VertexId>]>,
        grids: &[GridEnd],
        proposals: Vec<(FilletSolverId, RolloverProof, [Option<Rollover>; 2])>,
    ) -> Result<GridPlan> {
        let plan = grid_plan(ends.unwrap_or_default(), grids)?;
        for (id, proof, rollovers) in proposals {
            self.objects.solver_mut(id)?.base_mut().rollover_proof = proof;
            for (rail, rollover) in rollovers.into_iter().enumerate() {
                if let Some(rollover) = rollover {
                    self.roll_rail_over(k, id, rail, rollover)?;
                }
            }
        }
        Ok(plan)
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
    /// [`Apart::No`] where `ends` is `None`. `tangency` holds each edge's tangency test once
    /// made, for the other rounds' tests on the same body.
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
        tangency: &mut Tangency,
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
            // a tangency test that fails (an edge with no mate, as on a sheet) finds no
            // smooth edge, as in the sections' probe ([`sides_wholly_off`])
            for (e, _) in smooth_edges(k, target, face, inputs.tangency, tangency)? {
                if e == inputs.edge {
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
            seam_split: self.executive.seam_split,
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
            let (surface, fan, rolled, _) =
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
/// its base's domain where `past_domain` says). With `walk` (a piece of an edge split at a
/// tangent seam), each section is walked from the one before ([`section_walked`]).
#[allow(clippy::too_many_arguments)]
fn sections(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    offsets: &[f64; 2],
    past_domain: [bool; 2],
    sides: &Sides,
    grid: Option<GridSpan>,
    walk: bool,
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
    let mut previous_t: Option<f64> = None;
    for (i, &t) in sides.ts.iter().enumerate().take(kept.end).skip(kept.start) {
        k.check_cancelled(OP)?;
        // on the trace's domain, extended past a closed surface's seam, as on main: a proposal
        // that fires and is not accepted after the trace is refused (`RailLeavesFace`), not
        // left to the rollover recovery after the trace, and the acceptance
        // ([`rail_within_face`]) refuses a rolled rail that comes within the gap of a face
        // across its face's edges, as one does that ends on such a face; wrapped, the sections
        // would propose rails rolled across a seam onto the rest of their surface, which the
        // recovery builds on main. A piece of an edge split at a tangent seam walks from the
        // section before ([`section_walked`]); every other round takes the solve as main does
        let previous = previous_outside.as_ref().or_else(|| out.last());
        let solved = if walk {
            section_walked(
                k,
                target,
                solver,
                offsets,
                curve,
                t,
                previous_t.zip(previous),
            )?
        } else {
            ball_section_at(k, target, solver, curve, t, previous, SeamDomain::Extended)?
        };
        let Some(section) = solved else {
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
        previous_t = Some(t);
    }
    Ok(Some(out))
}

/// Halvings of the step from one section to the next where the ball's centre leaves the
/// previous one's neighbourhood ([`section_walked`]).
const WALK_HALVINGS: u32 = 4;

/// The ball's section of `solver` at `t` along `curve`, solved from `previous` (the section at
/// the parameter before, as its guess). Where its centre stands farther from the previous
/// centre than the edge moved plus the ball's diameter, the solve has left the ball the walk
/// follows for another (a ball of the same radius touching the faces' extensions elsewhere in
/// the same plane, reached from the edge's point dropped on a face): the section is solved
/// again from the previous one's contacts alone ([`ball_section_from`]), then the step walked
/// in halves so, up to [`WALK_HALVINGS`] times, and the section reached that way is taken
/// where it stays near.
/// `None` where no section is solved, or none stays near the previous one: the walk never
/// takes a ball from elsewhere.
///
/// # Errors
/// Those of the solves and evaluations.
fn section_walked(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    offsets: &[f64; 2],
    curve: &Curve,
    t: f64,
    previous: Option<(f64, &TsectPnt)>,
) -> Result<Option<TsectPnt>> {
    let first = ball_section_at(
        k,
        target,
        solver,
        curve,
        t,
        previous.map(|(_, s)| s),
        SeamDomain::Extended,
    )?;
    let Some((t0, start)) = previous else {
        return Ok(first);
    };
    let reach = 2.0 * offsets.iter().fold(0.0_f64, |m, o| m.max(o.abs()));
    let near = |k: &Kernel,
                solver: &mut SolverObject,
                from: &TsectPnt,
                from_t: f64,
                to: &TsectPnt,
                to_t: f64|
     -> Result<bool> {
        let a = crate::blend::fillet_solver::p2::eval_offset(
            k,
            solver.base_mut(),
            0,
            from.uv_pos(side_of(0)),
        )?;
        let b = crate::blend::fillet_solver::p2::eval_offset(
            k,
            solver.base_mut(),
            0,
            to.uv_pos(side_of(0)),
        )?;
        let moved = (curve.evaluate_point(k, to_t)? - curve.evaluate_point(k, from_t)?).length();
        let apart = (b - a).length();
        Ok(apart.is_finite() && apart <= moved + reach)
    };
    if let Some(section) = &first {
        if near(k, solver, start, t0, section, t)? {
            return Ok(first);
        }
    }
    // solved from the previous section's contacts alone: the solve from the edge's point
    // dropped on each face can converge on another ball in the same plane
    if let Some(section) =
        ball_section_from(k, target, solver, curve, t, start, SeamDomain::Extended)?
    {
        if near(k, solver, start, t0, &section, t)? {
            return Ok(Some(section));
        }
    }
    for halving in 1..=WALK_HALVINGS {
        let steps = 1_u32 << halving;
        let mut at = start.clone();
        let mut at_t = t0;
        let mut walked = true;
        for step in 1..=steps {
            let next_t = t0 + (t - t0) * f64::from(step) / f64::from(steps);
            let Some(next) =
                ball_section_from(k, target, solver, curve, next_t, &at, SeamDomain::Extended)?
            else {
                walked = false;
                break;
            };
            if !near(k, solver, &at, at_t, &next, next_t)? {
                walked = false;
                break;
            }
            at = next;
            at_t = next_t;
        }
        if walked {
            return Ok(Some(at));
        }
    }
    // no section near the one before: the ball the walk follows is not found there
    Ok(None)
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
/// it (#26014). A piece of an edge split at a tangent seam reads a plane's, cone's, sphere's or
/// torus's contact unclamped too ([`read_past`]).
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

/// Whether an end section's contact `uv` on rail `rail`, rolled onto `face`, lies off the face
/// only by the turn of a tangent edge: a point of the face, as trimmed, lies within the ball's
/// radius times the tangent of the roll-over's angle budget (`inputs.tangency`), and the body's
/// tolerance ([`face_within`]). At an end of its edge the round ends on the
/// end face, which trims the rolled rail there; a face beyond turned from the face the round
/// rolls off by up to that angle puts the end contact that far past its own end (a leg's
/// strip and the loft beside it, a quarter of a degree apart, meeting the floor). The rail as
/// trimmed is proved on the face after the trace ([`rail_within_face`]).
///
/// # Errors
/// Those of the evaluation and the distance bound.
#[allow(clippy::too_many_arguments)]
fn end_contact_beside(
    k: &Kernel,
    target: &mut Brep,
    solver: &SolverObject,
    inputs: &Inputs,
    rail: usize,
    face: FaceId,
    uv: Point2,
) -> Result<bool> {
    let (Some(slot), Some(&offset)) = (solver.base().surface(rail)?, inputs.offsets.get(rail))
    else {
        return Ok(false);
    };
    let contact = slot.surface.surface.base_point_extending_for_call(k, uv)?;
    let want = offset.abs() * crate::math::det::tan(inputs.tangency) + target.tolerance();
    if !want.is_finite() {
        return Ok(false);
    }
    face_within(k, target, face, contact, want)
}

/// Whether a point of `face` (of the face as trimmed, not only of its surface) lies within
/// `want` of `p`. The certified lower bound of the distance over the surface's box
/// ([`crate::query::distance_bound::face_distance_lower_bound`]) only rejects: a contact over
/// a hole in the face, or past its trims, can bound zero there. A point is near only with a
/// witness on the face itself: the surface's foot from `p` within `want` of it and classified
/// in the face or on its boundary ([`point_on_face`]), or the nearest point of one of the
/// face's edges within `want`.
///
/// # Errors
/// Those of the bound, the lookups, the drop, the classification and the edge solves.
fn face_within(k: &Kernel, target: &mut Brep, face: FaceId, p: Point3, want: f64) -> Result<bool> {
    let lower = crate::query::distance_bound::face_distance_lower_bound(k, target, face, p, want)?;
    if lower.is_nan() || lower > want {
        return Ok(false);
    }
    if let Some(surface) = crate::topology::face::p2::surface(target, face)? {
        let surface = surface.clone_for_evaluation()?;
        let face_domain = crate::topology::face::p2::uv_domain(target, face)?;
        let domain = surface.natural_uv_domain_with_nurb(k)?;
        let tolerance = target.tolerance();
        if point_on_face(
            k,
            target,
            face,
            &surface,
            &face_domain,
            &domain,
            p,
            want,
            tolerance,
            false,
        )? {
            return Ok(true);
        }
    }
    for e in crate::topology::face::p4::edges(target, face, None, false, None)? {
        if crate::query::edge::closest_point(k, target, e, p)?.is_some_and(|c| c.distance <= want) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether `surface` continues past its box as itself, exactly: a plane, cone, sphere or torus
/// (definitions-and-certificates.md §6.4).
fn extends_as_itself(surface: &Surface) -> bool {
    matches!(
        surface.kind(),
        SurfaceKind::Plane(_)
            | SurfaceKind::Cone(_)
            | SurfaceKind::Sphere(_)
            | SurfaceKind::Torus(_)
    )
}

/// Where each rail's contact is read past its base's domain ([`contact_at`]): `past`, and for
/// a piece of an edge split at a tangent seam (`inputs.seam_split`) also a rail whose base is a
/// plane, cone, sphere or torus. That extension is the same surface widened, exactly
/// ([`Surface::continued`]; definitions-and-certificates.md §6.4), so a contact past its box
/// is a point of the surface, and whether it lies on the face is the face's classification: a
/// wall a sliver wide, the piece's rail past it all along the piece, rolls over so.
///
/// # Errors
/// Those of the solver's surface lookups.
fn read_past(solver: &SolverObject, inputs: &Inputs, past: [bool; 2]) -> Result<[bool; 2]> {
    let mut out = past;
    if !inputs.seam_split {
        return Ok(out);
    }
    for (rail, slot) in out.iter_mut().enumerate() {
        if let Some(s) = solver.base().surface(rail)? {
            *slot = *slot || extends_as_itself(s.surface.base_surface());
        }
    }
    Ok(out)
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

/// Each edge's tangency test ([`test_manifold_tangent_rollover`], probed) at a tangency
/// tolerance (its bits), kept for one pass of [`FilletSession::roll_over_tangent_edges`]: the
/// body does not change in that pass, while every round's tests ask it again of each edge of
/// the faces beside it (408 rims in one face: each of the face's 1632 edges, once a round, in
/// two tests: #6478).
///
/// With them, each face's smooth edges at a tolerance ([`smooth_edges`]): a round beside a face of
/// many edges reads the few the rail may roll over, not all of them each round (#6478).
#[derive(Default)]
struct Tangency {
    tests: BTreeMap<(EdgeId, u64), Option<(bool, bool)>>,
    smooth: BTreeMap<(FaceId, u64), Vec<(EdgeId, bool)>>,
}

/// The edges of `face`, in its edge order, counted as listed ([`Kernel`]'s
/// `rollover_edge_visits`).
///
/// # Errors
/// Those of listing the face's edges.
fn listed(k: &Kernel, target: &Brep, face: FaceId) -> Result<Vec<EdgeId>> {
    let edges = face_p4::edges(target, face, None, false, None)?;
    k.work_counters
        .add_rollover_edge_visits(u64::try_from(edges.len()).unwrap_or(u64::MAX));
    Ok(edges)
}

/// The edges of `face`, in its edge order, whose probed tangency test at `tol` ([`tangency_of`])
/// finds the faces beside them meeting tangentially, each with the test's opposite-normals
/// answer: listed once in the pass, as the tests are kept for it.
///
/// # Errors
/// Those of listing the face's edges; [`SolidError::Unported`] and a cancellation from the tests.
fn smooth_edges(
    k: &Kernel,
    target: &mut Brep,
    face: FaceId,
    tol: f64,
    known: &mut Tangency,
) -> Result<Vec<(EdgeId, bool)>> {
    let key = (face, tol.to_bits());
    if let Some(made) = known.smooth.get(&key) {
        return Ok(made.clone());
    }
    let mut made = Vec::new();
    for e in listed(k, target, face)? {
        if let Some((true, opposite)) = tangency_of(k, target, e, tol, known)? {
            made.push((e, opposite));
        }
    }
    known.smooth.insert(key, made.clone());
    Ok(made)
}

/// The probed tangency test of `e` at `tol`, from `known` when it was made in this pass.
///
/// # Errors
/// [`SolidError::Unported`] and a cancellation from the test.
fn tangency_of(
    k: &Kernel,
    target: &mut Brep,
    e: EdgeId,
    tol: f64,
    known: &mut Tangency,
) -> Result<Option<(bool, bool)>> {
    let key = (e, tol.to_bits());
    if let Some(&made) = known.tests.get(&key) {
        return Ok(made);
    }
    let made = probe(test_manifold_tangent_rollover(k, target, e, tol))?;
    known.tests.insert(key, made);
    Ok(made)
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
    tangency: &mut Tangency,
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
        for (e, _) in smooth_edges(k, target, face, inputs.tangency, tangency)? {
            if e == inputs.edge {
                continue;
            }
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
    let off = probe(sides_wholly_off(k, target, solver, inputs, false, tangency));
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
            seam_split: inputs.seam_split,
        };
        let off = probe(sides_wholly_off(k, target, solver, &trial, false, tangency));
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
/// is as before after. A round at a tangent grid takes the construction the grid's geometry
/// names ([`grid_sides`], [`rollovers_of`]), never the grid's after a failed trial.
///
/// # Errors
/// [`SolidError::Unported`] and a cancellation from the probes; those of restoring the solver
/// after a trial; those of [`grid_sides`].
#[allow(clippy::too_many_arguments)] // the pass's borrowed grid and tangency stores
fn rails_wholly_past(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    inputs: &Inputs,
    onto_edge_only: bool,
    ends: Option<&[Vec<VertexId>]>,
    grids: &mut Vec<GridEnd>,
    tangency: &mut Tangency,
) -> Result<[Option<Rollover>; 2]> {
    let none = [None, None];
    // the section solves set the solver's trace state: it is put back after the probe
    solver.base_mut().grid_join = None;
    let saved = solver.base().clone();
    let probed = probe(sides_wholly_off(
        k,
        target,
        solver,
        inputs,
        onto_edge_only,
        tangency,
    ));
    *solver.base_mut() = saved;
    let Some(Some(sides)) = probed? else {
        return Ok(none);
    };
    let at_grid = match ends {
        Some(ends) if !inputs.chamfer && !onto_edge_only => {
            grid_sides(k, target, solver, inputs, &sides, ends)?
        }
        _ => Vec::new(),
    };
    rollovers_of(k, target, solver, inputs, &sides, &at_grid, grids)
}

/// The rollovers of a round whose sides lie wholly off its faces (`sides`), by the
/// construction its geometry names before any trial: the grid's ([`grid_rollover`])
/// where a side at a tangent grid (`at_grid`, [`grid_sides`]) has its Join moved onto the
/// continuation, with no ordinary trial; otherwise the ordinary trials
/// ([`ordinary_rollovers`]), after the grids whose Join stays are recorded. A trial that
/// fails rolls nothing; it never selects the other construction.
///
/// # Errors
/// Those of the constructions' trials.
fn rollovers_of(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    inputs: &Inputs,
    sides: &Sides,
    at_grid: &[GridSide],
    grids: &mut Vec<GridEnd>,
) -> Result<[Option<Rollover>; 2]> {
    if at_grid.iter().any(|g| g.moves) {
        return grid_rollover(k, target, solver, inputs, sides, at_grid, grids);
    }
    grids.extend(at_grid.iter().map(|g| g.end));
    ordinary_rollovers(k, target, solver, inputs, sides)
}

/// [`rails_wholly_past`]'s ordinary trials: on each side wholly off its face, the first
/// candidate whose face beyond carries the ball at every section ([`carried`]); where both
/// sides roll, the two together, or neither.
///
/// # Errors
/// Those of [`carried`] and of the copies.
fn ordinary_rollovers(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    inputs: &Inputs,
    sides: &Sides,
) -> Result<[Option<Rollover>; 2]> {
    let none = [None, None];
    // a trial rolling onto an edge runs on a copy: its classifications build edge uses' UV trims
    let mut copy: Option<Brep> = None;
    let mut out = none;
    // both sides carried in one trial already: the trial of the pair after is not run again
    let mut pair_carried = false;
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
            if carried(k, on, solver, inputs, sides, None, trial)? {
                *slot = Some(rollover);
                break;
            }
        }
    }
    // a side whose trial failed with the other side on its own face, tried again with the other
    // side rolled as its trial found: past a tangent seam the ball's contact on one side moves
    // with the face the other side rolls on, so a side rolls over only with the other
    // ([`crate::blend::contact_crossings`] splits the edge where both contacts are on their
    // faces beyond). Only for such a piece (`inputs.seam_split`)
    if inputs.seam_split && out.iter().filter(|r| r.is_some()).count() == 1 {
        for rail in 0..2 {
            if out.get(rail).is_some_and(Option::is_some)
                || sides.wholly_off.get(rail) != Some(&true)
            {
                continue;
            }
            let Some(found) = sides.candidates.get(rail) else {
                continue;
            };
            for &rollover in found {
                let mut trial = out;
                if let Some(side) = trial.get_mut(rail) {
                    *side = Some(rollover);
                }
                let on: &mut Brep = if trial.iter().flatten().any(|r| r.onto_edge) {
                    copy_of(&mut copy, target)?
                } else {
                    &mut *target
                };
                if carried(k, on, solver, inputs, sides, None, trial)? {
                    if let Some(slot) = out.get_mut(rail) {
                        *slot = Some(rollover);
                    }
                    pair_carried = trial.iter().all(Option::is_some);
                    break;
                }
            }
        }
    }
    if out.iter().all(Option::is_some) && !pair_carried {
        let on: &mut Brep = if out.iter().flatten().any(|r| r.onto_edge) {
            copy_of(&mut copy, target)?
        } else {
            &mut *target
        };
        if !carried(k, on, solver, inputs, sides, None, out)? {
            return Ok(none);
        }
    }
    Ok(out)
}

/// A round on the triangle and the adjoining round meet at `at`.
#[derive(Clone, Copy)]
struct GridEnd {
    grid: VertexId,
    at: VertexId,
    near: bool,
}

/// One grid per solver and the components to fit, validated before
/// the first support is replaced.
#[derive(Debug)]
struct GridPlan {
    ends: Vec<Option<VertexId>>,
    near: Vec<std::collections::BTreeSet<usize>>,
}

/// # Errors
/// A round between two distinct grids cannot keep both repairs.
fn grid_plan<P: AsRef<[VertexId]>>(ends: &[P], grids: &[GridEnd]) -> Result<GridPlan> {
    let mut assigned = vec![None; ends.len()];
    if grids.is_empty() {
        return Ok(GridPlan {
            ends: assigned,
            near: Vec::new(),
        });
    }
    let index = pick_index(ends);
    for g in grids {
        for &(i, _) in index.get(&g.at).into_iter().flatten() {
            let slot = assigned
                .get_mut(i)
                .ok_or_else(|| SolidError::invalid_input(OP, "grid pick out of range"))?;
            if slot.is_some_and(|kept| kept != g.grid) {
                return Err(SolidError::blend_solver(
                    OP,
                    SolverFailure::TangentRolloverUnhandled,
                ));
            }
            *slot = Some(g.grid);
        }
    }
    let near = near_components(&index, grids.iter().filter(|g| g.near).map(|g| g.at));
    Ok(GridPlan {
        ends: assigned,
        near,
    })
}

struct GridContact {
    distance: f64,
    slope: f64,
    speed: f64,
    tangent: Vec3,
}

impl GridContact {
    /// Where, to first order, the ball's contact meets this seam's smooth curve through the
    /// grid: `distance / speed` from it, ahead along `tangent` where the distance falls that
    /// way, else behind the grid on the edge the seam continues. Only for a positive `speed`.
    fn on_seam(&self) -> Vec3 {
        self.tangent * (-self.distance * self.slope.signum() / self.speed)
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
) -> Result<Option<GridContact>> {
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
    let point = crate::topology::vertex::point(target, grid)?;
    let Some((d, base_normal, normal)) = offset_gap(k, target, inputs, rail, point)? else {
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
    Ok(Some(GridContact {
        distance: d,
        slope,
        speed: speed * slope.abs(),
        tangent,
    }))
}

/// The ball placed on `rail`'s support at `point`: its centre's signed
/// distance from the other side's offset, with the support's normal there
/// and the other offset's. Zero where the ball touches both supports, so
/// along a seam its root is the contact.
fn offset_gap(
    k: &Kernel,
    target: &Brep,
    inputs: &Inputs,
    rail: usize,
    point: Point3,
) -> Result<Option<(f64, Vec3, Vec3)>> {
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
    let Some((centre, base_normal)) = project(rail, point)? else {
        return Ok(None);
    };
    let Some((opposite, normal)) = project(1 - rail, centre)? else {
        return Ok(None);
    };
    Ok(Some(((centre - opposite).dot(normal), base_normal, normal)))
}

/// Whether the contact on `seam`, an edge at `grid`, lies within `radius`
/// of the grid: the offset gap changes sign along the seam, from its own
/// end at the grid, within that distance of it ([`sign_change_within`]).
/// This brackets the actual contact on the actual seam, where
/// [`grid_contact`]'s travel holds to first order.
fn contact_within(
    k: &Kernel,
    target: &Brep,
    inputs: &Inputs,
    rail: usize,
    grid: VertexId,
    seam: EdgeId,
    radius: f64,
) -> Result<bool> {
    let Some(curve) = edge::evaluation_curve(target, seam)? else {
        return Ok(false);
    };
    let ivl = edge::interval(target, seam)?;
    let ends = match edge::start_end_vertices(target, seam)? {
        (Some(a), _) if a == grid => (ivl.min(), ivl.max()),
        (_, Some(b)) if b == grid => (ivl.max(), ivl.min()),
        _ => return Ok(false),
    };
    let corner = crate::topology::vertex::point(target, grid)?;
    let gap = |p: Point3| -> Result<Option<f64>> {
        Ok(offset_gap(k, target, inputs, rail, p)?.map(|(gap, ..)| gap))
    };
    sign_change_within(k, &curve, ends, corner, radius, gap)
}

/// Whether `gap` changes sign along `curve` from its parameter `from`, its end at `corner`,
/// toward `to` within `radius` of the corner. The step to the point `radius` away is
/// estimated from the parameter speed on the piece ahead ([`derivatives_ahead`]), then scaled
/// by the chord it gave; the gap is read at both ends of the arc toward that estimate proved
/// within `radius` of the corner ([`arc_within`]): at `from`, the curve's own end, which need
/// only lie within the corner's tolerance, and at the far end. So a sign change brackets a
/// contact on the curve inside the radius, whatever the parameterisation.
///
/// # Errors
/// Those of the evaluations, [`arc_within`] and `gap`; a non-finite gap.
fn sign_change_within(
    k: &Kernel,
    curve: &Curve,
    (from, to): (f64, f64),
    corner: Point3,
    radius: f64,
    mut gap: impl FnMut(Point3) -> Result<Option<f64>>,
) -> Result<bool> {
    let along = if from < to { 1. } else { -1. };
    let bounded = |t: f64| t.max(from.min(to)).min(from.max(to));
    let values = derivatives_ahead(k, curve, from, 1, along)?;
    let Some(rate) = values
        .get(1)
        .map(|d| d.length())
        .filter(|r| r.is_finite() && *r > 0.)
    else {
        return Ok(false);
    };
    let mut t = bounded(from + along * radius / rate);
    let chord = curve.evaluate_point(k, t)?.distance(corner);
    if chord.is_finite() && chord > 0. {
        t = bounded(from + (t - from) * radius / chord);
    }
    let Some(t) = arc_within(k, curve, (from, t), corner, radius)? else {
        return Ok(false);
    };
    // the first sign is the curve's own, at its end: a root between the corner and that end
    // is not on the curve
    let mut gap_at = |at: f64| -> Result<Option<f64>> {
        let value = gap(curve.evaluate_point(k, at)?)?;
        if value.is_some_and(|v| !v.is_finite()) {
            return Err(defect("non-finite offset at a tangent grid", SM_ERR));
        }
        Ok(value)
    };
    let (Some(near), Some(far)) = (gap_at(from)?, gap_at(t)?) else {
        return Ok(false);
    };
    Ok(near * far <= 0.)
}

/// The far end of the arc of `curve` from its parameter `from` toward `to` proved within
/// `radius` of `corner`, or `None` where none is. An interval is proved where every Bézier
/// piece of it ([`rail_pieces_with_kernel`]) has a ball ([`RailPiece::ball`]) whose centre's
/// certified distance from `corner`, plus its radius and that sum's rounding, is below
/// `radius`. Intervals are taken from `from` on; one not proved is halved, at most
/// [`RAIL_DEPTH`] times and over at most [`RAIL_PIECES`] intervals, and the arc ends at the
/// first one left unproved.
///
/// # Errors
/// Those of making the pieces; a cancellation.
fn arc_within(
    k: &Kernel,
    curve: &Curve,
    (from, to): (f64, f64),
    corner: Point3,
    radius: f64,
) -> Result<Option<f64>> {
    use crate::geom::certified::{distance, gamma, Bounded};
    let mut stack = vec![(from, to, 0)];
    let mut reached = None;
    let mut bounded = 0;
    while let Some((near, far, depth)) = stack.pop() {
        k.check_cancelled(OP)?;
        bounded += 1;
        if bounded > RAIL_PIECES {
            break;
        }
        let (lo, hi) = (near.min(far), near.max(far));
        let Some(pieces) = rail_pieces_with_kernel(Some(k), curve, lo, hi)? else {
            break;
        };
        let inside = |(centre, r): (Point3, f64)| {
            let d = distance(centre, corner);
            let value = d.value + r;
            let bound = d.bound + gamma(1) * value;
            Bounded { value, bound }.at_most(radius).is_yes()
        };
        let proved = !pieces.is_empty() && pieces.iter().all(|p| p.ball().is_some_and(inside));
        if proved {
            reached = Some(far);
        } else if depth < RAIL_DEPTH {
            let middle = 0.5 * (near + far);
            stack.push((middle, far, depth + 1));
            stack.push((near, middle, depth + 1));
        } else {
            break;
        }
    }
    Ok(reached)
}

/// The grid vertex's `zone` where a Join leaves it standing beside the rail (`behind` the
/// grid), its gap at the grid, `distance`, is within the `part` tolerance, and `seams` proves
/// each contact on its own seam within that zone (first trying twice `part`, given
/// that radius); else `None`. A gap within `EFF_ZERO` has no sign for `seams` to read: that
/// Join is shared without the proof, and like one cutting the vertex off carries no zone.
///
/// # Errors
/// Those of `seams`.
fn retained_zone(
    distance: f64,
    part: f64,
    behind: bool,
    zone: f64,
    seams: impl FnOnce(f64) -> Result<bool>,
) -> Result<Option<f64>> {
    let signed = distance.abs() > EFF_ZERO && distance.abs() <= part;
    if behind && signed {
        Ok(seams((2. * part).min(zone))?.then_some(zone))
    } else {
        Ok(None)
    }
}

/// A side of a short round at a four-edge tangent grid ([`grid_sides`]): rolled over
/// `rollover`, its grid's record and its Join on the continuation.
#[derive(Clone, Copy)]
struct GridSide {
    rail: usize,
    rollover: Rollover,
    end: GridEnd,
    join: GridJoin,
    /// Whether the section at the old Join is the last of the round's (else the first).
    old_join_last: bool,
    /// Whether the direction test at the grid ([`grid_contact`]) moves the Join onto the
    /// continuation.
    moves: bool,
}

/// A short round can lose its triangular support entirely. Its side edge
/// ends at a four-edge grid. On the other side of that grid the adjacent
/// round changes support partway along its rail. The Join moves to the
/// continuation of the side edge. The original end section then belongs
/// to the adjacent round, not to this one.
///
/// The sides of the round at such a grid, from the geometry alone: the
/// original rail wholly off, the end where the Join moves joined to that
/// adjacent round, and the direction test at the grid saying whether the
/// Join moves. The retained end keeps its own corner: a Join, or an open
/// end where the round meets its end face (a floor round can take a
/// pocket's whole wall). The Join carries the grid vertex's zone to the
/// rail's acceptance only where the vertex is proved retained beside the
/// rail ([`retained_zone`]). No section is solved here.
///
/// # Errors
/// Those of the topology queries, [`grid_contact`] and [`retained_zone`];
/// a non-finite offset or travel at the grid.
fn grid_sides(
    k: &Kernel,
    target: &mut Brep,
    solver: &SolverObject,
    inputs: &Inputs,
    sides: &Sides,
    ends: &[Vec<VertexId>],
) -> Result<Vec<GridSide>> {
    let mut out = Vec::new();
    let (Some(a), Some(b)) = edge::start_end_vertices(target, inputs.edge)? else {
        return Ok(out);
    };
    // the rounds whose edge ends at `v`, this one among them
    let rounds_at = |v: &VertexId| ends.iter().filter(|pair| pair.contains(v)).count();
    if a == b || [a, b].iter().any(|v| !matches!(rounds_at(v), 1 | 2)) {
        return Ok(out);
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
            // The Join moves at the end away from the rolled-over seam, where the adjacent
            // round takes over the original end section.
            let at = if [u, v].contains(&a) { b } else { a };
            if rounds_at(&at) != 2 {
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
            let Some(ahead) = grid_contact(k, target, inputs, rail, grid, next)? else {
                continue;
            };
            let (distance, slope) = (ahead.distance, ahead.slope);
            if !distance.is_finite() || !slope.is_finite() {
                return Err(defect("non-finite offset at a tangent grid", SM_ERR));
            }
            // Where the distance falls behind the grid both contacts lie on
            // the surviving triangle: on the incoming seam that `next`
            // continues, and on r.edge. Ahead of it the crossing lies on
            // the other seam of the new face, tangent to r.edge but with
            // its own curvature.
            let behind = distance * slope >= 0.;
            let crossing = if behind {
                None
            } else {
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
                let Some(crossing) = grid_contact(k, target, inputs, rail, grid, exit)? else {
                    continue;
                };
                if !ahead.speed.is_finite() || !crossing.speed.is_finite() {
                    return Err(defect("non-finite travel at a tangent grid", SM_ERR));
                }
                Some(crossing)
            };
            let near =
                distance.abs() <= solver.base().approx_tol_3d + edge::tolerance(target, r.edge)?;
            // The old vertex may carry a wider fit. Compare the contacts
            // with the zones of the grid and a seam at part precision.
            // As for the individual travel estimates, the subsequent rail
            // solve must prove the split.
            let reach = 2. * target.tolerance();
            let zone = crate::topology::vertex::tolerance(target, grid)?;
            // Behind the grid the vertex survives beside the rail, so
            // each contact is measured against it, on its own seam and
            // by where the gap changes sign. Only that proof carries the
            // zone on to the rail's acceptance (`grid_departure`).
            let body: &Brep = target;
            let on = |seam, radius| contact_within(k, body, inputs, rail, grid, seam, radius);
            let part = body.tolerance();
            let retained = retained_zone(distance, part, behind, zone, |radius| {
                if on(other.edge, radius)? && on(r.edge, radius)? {
                    return Ok(true);
                }
                // A short end can lift onto the continuation while the other
                // contact lies farther down the seam. Propose that only where
                // one leg lies within part and both fit the existing zones.
                // grid_departure checks the traced rail on the old side too.
                let common = zone
                    .min(edge::tolerance(body, r.edge)?)
                    .min(edge::tolerance(body, other.edge)?);
                Ok(common > radius
                    && on(other.edge, common)?
                    && on(r.edge, common)?
                    && (on(r.edge, part)? || on(other.edge, part)?))
            })?;
            let shared = distance.abs() <= EFF_ZERO
                || (distance.abs() <= target.tolerance()
                    && match &crossing {
                        None => retained.is_some(),
                        // Ahead of it the round cuts the vertex off. Even
                        // when both contacts are near it their own zones can
                        // be disjoint, so measure them against each other.
                        Some(crossing) => {
                            distance.abs() <= reach * ahead.speed.min(crossing.speed)
                                && distance.abs() <= zone * slope.abs().min(crossing.slope.abs())
                                && ahead.on_seam().distance(crossing.on_seam()) <= reach
                        }
                    });
            out.push(GridSide {
                rail,
                rollover: *r,
                end: GridEnd { grid, at, near },
                join: GridJoin {
                    grid,
                    shared,
                    retained,
                    from,
                    to,
                },
                old_join_last: [u, v].contains(&a),
                moves: shared || !behind,
            });
        }
    }
    Ok(out)
}

/// The grid's construction for a round [`grid_sides`] finds with a Join
/// that moves: proposed on the first such side whose new face carries a
/// connected span through the middle from the retained end ([`GridSpan`]).
/// The new end must solve on the continuation. As for every sampled
/// proposal, the complete trimmed rail is checked by
/// `rolled_rails_on_their_faces`.
/// Record all stationary sides first. Record a moving side only when it carries.
///
/// # Errors
/// Those of [`carried`].
fn grid_rollover(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    inputs: &Inputs,
    sides: &Sides,
    at_grid: &[GridSide],
    grids: &mut Vec<GridEnd>,
) -> Result<[Option<Rollover>; 2]> {
    let none = [None, None];
    // On either side of the crossing the rail and seam can be
    // closer than their combined fit. Resolve the short section
    // at the part tolerance before tracing the joined rounds.
    grids.extend(at_grid.iter().filter(|g| !g.moves).map(|g| g.end));
    for g in at_grid.iter().filter(|g| g.moves) {
        let mut trial = none;
        let Some(slot) = trial.get_mut(g.rail) else {
            continue;
        };
        *slot = Some(g.rollover);
        // The moving Join can pass several of the old sections.
        let span = GridSpan {
            rail: g.rail,
            face: g.rollover.face,
            join_at_start: !g.old_join_last,
        };
        if carried(k, target, solver, inputs, sides, Some(span), trial)? {
            grids.push(g.end);
            solver.base_mut().grid_join = Some(g.join);
            return Ok(trial);
        }
    }
    Ok(none)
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
    tangency: &mut Tangency,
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
        // (#6478) a chamfer rolls over smooth edges only (below), so it reads just those
        let edges: Vec<EdgeId> = if inputs.chamfer {
            smooth_edges(k, target, face, inputs.tangency, tangency)?
                .into_iter()
                .map(|(e, _)| e)
                .collect()
        } else {
            listed(k, target, face)?
        };
        for e in edges {
            if e == inputs.edge {
                continue;
            }
            let Some((tangent, opposite_normals)) =
                tangency_of(k, target, e, inputs.tangency, tangency)?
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
    // a face beyond a smooth far edge that is itself a sliver: the face across its own smooth
    // edges, after the faces next to the round's own. An edge split where its ball's contact
    // crosses a tangent seam ([`crate::blend::contact_crossings`]) has a piece whose contact
    // lies past both (a cone a sliver wide, then one piece of a loft held as two, the contact
    // on the other). Only such a piece (`inputs.seam_split`)
    if !onto_edge_only && inputs.seam_split {
        for (found, &face) in candidates.iter_mut().zip(&inputs.faces) {
            let first_hop: Vec<Rollover> = found.iter().copied().filter(|r| !r.onto_edge).collect();
            for hop in first_hop {
                for e in face_p4::edges(target, hop.face, None, false, None)? {
                    if e == hop.edge || e == inputs.edge {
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
                    if !tangent {
                        continue;
                    }
                    let Some(&beyond) = edge::faces(target, e, None)?
                        .iter()
                        .find(|&&f| f != hop.face)
                    else {
                        continue;
                    };
                    if beyond == face || found.iter().any(|r| r.face == beyond) {
                        continue;
                    }
                    found.push(Rollover {
                        edge: e,
                        face: beyond,
                        opposite_normals: hop.opposite_normals != opposite_normals,
                        prismatic_beyond: false,
                        onto_edge: false,
                    });
                }
            }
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
    let last = ts.len().saturating_sub(1);
    for (index, &t) in ts.iter().enumerate() {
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
        let past = read_past(solver, inputs, onto)?;
        if !is_ball_at(k, on, solver, &inputs.offsets, past, &curve, t, &section)? {
            return Ok(None);
        }
        for (rail, (off_face, &face)) in wholly_off.iter_mut().zip(&inputs.faces).enumerate() {
            if *off_face {
                let on: &mut Brep = if onto.get(rail) == Some(&true) {
                    copy_of(&mut copy, target)?
                } else {
                    &mut *target
                };
                let cl = classify(k, on, face, section.uv_pos(side_of(rail)), tolerance)?;
                // an end's contact on the face's edge onto a face beyond: the edge split where
                // the contact crosses a tangent seam ([`crate::blend::contact_crossings`])
                let at_end = index == 0 || index == last;
                let on_far_edge = inputs.seam_split
                    && !off(cl)
                    && at_end
                    && end_on_far_edge(
                        k,
                        on,
                        solver,
                        inputs,
                        rail,
                        candidates.get(rail).map_or(&[][..], Vec::as_slice),
                        section.uv_pos(side_of(rail)),
                    )?;
                *off_face = off(cl) || on_far_edge;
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

/// Whether an end section's contact `uv` on rail `rail`, classified on its face, lies by its
/// face's edge onto the face beyond of one of `candidates` that rolls over a smooth edge: a
/// certified lower bound of its distance from that face is at most the ball's radius times the
/// tangent of the roll-over's angle budget (`inputs.tangency`), and the body's tolerance. An
/// edge split where its ball's contact crosses a tangent seam
/// ([`crate::blend::contact_crossings`]) has its end's contact on that seam, which bounds both
/// faces; the piece's contact is off its face everywhere else, and it rolls over whole. The
/// probe's ball is solved on the other side's face before that side rolls over, so it stands
/// off the seam by up to that turn; the trial after ([`carried`]) solves the ball with both
/// sides rolled and holds each contact to its face.
///
/// # Errors
/// Those of the evaluation and the distance bound.
fn end_on_far_edge(
    k: &Kernel,
    target: &mut Brep,
    solver: &SolverObject,
    inputs: &Inputs,
    rail: usize,
    candidates: &[Rollover],
    uv: Point2,
) -> Result<bool> {
    let (Some(slot), Some(&offset)) = (solver.base().surface(rail)?, inputs.offsets.get(rail))
    else {
        return Ok(false);
    };
    let contact = slot.surface.surface.base_point_extending_for_call(k, uv)?;
    let want = offset.abs() * crate::math::det::tan(inputs.tangency) + target.tolerance();
    if !want.is_finite() {
        return Ok(false);
    }
    for r in candidates.iter().filter(|r| !r.onto_edge) {
        if face_within(k, target, r.face, contact, want)? {
            return Ok(true);
        }
    }
    Ok(false)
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
) -> Result<Option<(Surface, FanParameter, Rollover, bool)>> {
    let Some(support) = edge_pipe_support(k, target, inputs, rail, rollover)? else {
        return Ok(None);
    };
    let Some(&offset) = inputs.offsets.get(rail) else {
        return Ok(None);
    };
    let opposite_normals = support.offset * offset < 0.0;
    let swept = support.swept();
    Ok(Some((
        support.surface,
        support.fan,
        Rollover {
            opposite_normals,
            ..rollover
        },
        swept,
    )))
}

/// The outward unit normal of `face` at the point of its surface nearest `point`, on the side of
/// its void region; `None` where the face has no surface, the drop fails or no use of it faces
/// a void.
///
/// # Errors
/// Those of the drop, the topology queries and the normal's evaluation.
fn outward_normal_near(
    k: &Kernel,
    target: &Brep,
    face: FaceId,
    point: Point3,
) -> Result<Option<Vec3>> {
    let Some(surface) = crate::topology::face::p2::surface(target, face)? else {
        return Ok(None);
    };
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let dropped =
        surface.drop_point::<NoObject>(k, point, &domain, &DropPointOptions::default())?;
    if !dropped.success {
        return Ok(None);
    }
    let Some(away) = crate::blend::contact_crossings::void_faceuse(target, face)? else {
        return Ok(None);
    };
    Ok(Some(
        face_normal_at_uv(k, target, face, dropped.result_uv, away)?.value,
    ))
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
        let Some(n) = outward_normal_near(k, target, face, middle)? else {
            return Ok(None);
        };
        *normal = n;
    }
    // a pipe swept about a curve that is neither a line nor a circle is asked to lie within a
    // hundredth of the body's tolerance of the exact one ([`PIPE_FIT`])
    let fit = target.tolerance() * PIPE_FIT;
    let Some(support) = edge_support(k, &curve, ivl, normals, at, offset.abs(), fit)? else {
        return Ok(None);
    };
    // a swept pipe is not clipped where it folds, as a torus is: the tube of the ball's radius
    // over the faces' outward fan is proved regular all along the edge, or it is no support.
    // The proof runs on a standing copy, as the trial that first builds this support does, so
    // the trial and the roll it decides take the same answer.
    if support.swept() {
        let mut copy = target.clone_standing_for_self()?;
        let Some(eu) = crate::topology::edgeuse::p1::primary_edgeuse(&copy, rollover.edge)? else {
            return Ok(None);
        };
        let regular = probe(crate::query::tangent_edge::tube_regularity(
            k,
            &mut copy,
            eu,
            offset.abs(),
            true,
        ))?;
        if regular != Some(crate::query::tangent_edge::TubeRegularity::Regular) {
            return Ok(None);
        }
    }
    Ok(Some(support))
}

/// The share of the body's tolerance the sweep is asked to keep a pipe about a sharp edge's
/// curve within the exact pipe ([`edge_support`]): a hundredth, so the rail traced on it is
/// left nearly all of the bound [`rail_on_edge`] checks it on the edge by (the solver's fit and
/// twice the edge's zone, each at least the body's tolerance). It is the sweep's asked fit, not
/// a proved one: the rail is checked on the edge after the trace, and each section's ball in
/// the faces' own fan ([`carried_rolled`]).
const PIPE_FIT: f64 = 0.01;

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
    // each rolled side's fan, for an edge the ball rolls onto
    let mut fans: [Option<RolledFan>; 2] = [None, None];
    let mut rollovers = rollovers;
    for (rail, rollover) in rollovers.iter_mut().enumerate() {
        let Some(rollover) = rollover else {
            continue;
        };
        if rollover.onto_edge {
            let Some((surface, axis, rolled, swept)) =
                onto_edge_roll(k, target, inputs, rail, *rollover)?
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
                *slot = Some((surface, axis, lo, hi, swept));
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
    // unrolled side's as the probe read it. A piece of an edge split at a tangent seam
    // (`inputs.seam_split`) reads a rolled side's contact past the face beyond's box: an end's
    // contact may stand on that face's edge or just past it ([`end_contact_beside`]), where a
    // box ends on the edge
    let mut past_domain = sides.onto;
    for (past, rollover) in past_domain.iter_mut().zip(&rollovers) {
        if let Some(r) = rollover {
            *past = r.onto_edge || inputs.seam_split;
        }
    }
    let past_domain = read_past(solver, inputs, past_domain)?;
    let Some(rolled) = sections(
        k,
        target,
        solver,
        &inputs.offsets,
        past_domain,
        sides,
        grid,
        inputs.seam_split,
    )?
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
    let last = rolled.len().saturating_sub(1);
    for (index, section) in rolled.iter().enumerate() {
        for (rail, rollover) in rollovers.iter().enumerate() {
            let Some(rollover) = rollover else {
                continue;
            };
            let uv = section.uv_pos(side_of(rail));
            if rollover.onto_edge {
                // the ball lies in the fan: its direction from the contact is between the
                // fan's end normals, each at least `fan_margin` from it
                let Some((fan_surface, axis, lo, hi, swept)) =
                    fans.get(rail).and_then(Option::as_ref)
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
                let Some(slot) = solver.base().surface(rail)? else {
                    return Ok(false);
                };
                let contact = slot.surface.surface.base_point_extending_for_call(k, uv)?;
                // a swept pipe's fan is the faces' at the edge's middle carried along it, so
                // the ball is held to the faces' own normals at its contact instead; a torus's
                // or a cylinder's fan is the faces' all along
                let (n0, n1) = if *swept {
                    let n0 = match inputs.faces.get(rail) {
                        Some(&rolled_off) => outward_normal_near(k, target, rolled_off, contact)?,
                        None => None,
                    };
                    let n1 = outward_normal_near(k, target, rollover.face, contact)?;
                    let (Some(n0), Some(n1)) = (n0, n1) else {
                        return Ok(false);
                    };
                    (n0, n1)
                } else {
                    (
                        pipe.evaluate_normal(k, at_lo, KnotSide::Left, KnotSide::Left)?,
                        pipe.evaluate_normal(k, at_hi, KnotSide::Left, KnotSide::Left)?,
                    )
                };
                let centre =
                    crate::blend::fillet_solver::p2::eval_offset(k, solver.base_mut(), rail, uv)?;
                if !in_fan(centre - contact, n0, n1, fan_margin)? {
                    return Ok(false);
                }
                continue;
            }
            if off(classify(k, target, rollover.face, uv, tolerance)?)
                && !(inputs.seam_split && (index == 0 || index == last))
                    .then(|| end_contact_beside(k, target, solver, inputs, rail, rollover.face, uv))
                    .transpose()?
                    .unwrap_or(false)
            {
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

/// A side rolled onto an edge, as [`carried_rolled`] tests its balls: the edge's support, the
/// parameter that runs over its fan and that parameter's range, and whether the support is
/// swept about a curve that is neither a line nor a circle ([`EdgeSupport::swept`]).
type RolledFan = (Surface, FanParameter, f64, f64, bool);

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

/// The most pieces one rolled rail is cut into for one face's bound ([`rail_clear_of`]), and
/// one seam for its arc at a grid ([`arc_within`]).
const RAIL_PIECES: usize = 512;

/// The most times one rolled rail's piece, or a seam's arc at a grid, is halved
/// ([`rail_clear_of`], [`arc_within`]).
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
        let (rolled, rolled_edges, proof, geoms, fit, edgeuses, grid, seam_split) = {
            let base = self.solver(id)?.base();
            (
                base.rolled_faces,
                base.rolled_edges,
                base.rollover_proof,
                base.fillet_geoms(),
                base.approx_tol_3d,
                base.edgeuses,
                base.grid_join,
                base.seam_split,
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
                        seam_split,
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
/// other face across an edge of the face ([`rail_clear_of`]), each bounded over a UV box proved to
/// hold it ([`proved_uv_box`]), else over its UV domain. Where a trimmed end terminates on an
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
    seam_split: bool,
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
        seam_split,
    };
    // Make any missing trims on one scratch copy for this rail.
    let mut scratch: Option<Brep> = None;
    for other in others {
        // A split wall can keep the whole wall's UV domain. A trim ending on
        // its boundary can round just outside it. Use a certified enclosure
        // of the face so this rounding cannot discard the tighter bound.
        let bound_box = proved_uv_box(k, &*target, other, &mut scratch)?;
        if rail_clear_of_within(k, target, other, bound_box.as_ref(), &pieces, gap)? {
            continue;
        }
        if rail_clear_of_shared_edges(target, face, other, &curve, gap)? {
            continue;
        }
        if let Some(join) = grid.filter(|_| Some(other) == orig_face) {
            let join = solved_join(pseudo, rail, join)?;
            // F's trims where `proved_uv_box` made them: `target` keeps none it lacked, and
            // keeps the zones the proof reads
            let trims_on = scratch.as_ref().unwrap_or(&*target);
            if grid_departure(&*target, trims_on, &ctx, join, middle, &pieces)? {
                continue;
            }
        }
        if !rail_clear_with_end_touches(k, target, pseudo, &ctx, other)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `join` as its contacts were solved: shared only where the solve placed the Join's vertex
/// at an end of `rail` at the grid (`FilletVertex::placed_at_grid`). The prediction
/// ([`grid_sides`]) can be shared while the solved contacts lie outside the grid's zone.
///
/// # Errors
/// Those of the topology and fillet vertex lookups.
fn solved_join(pseudo: &FilletBrep, rail: EdgeId, join: GridJoin) -> Result<GridJoin> {
    let (start, end) = edge::start_end_vertices(pseudo.brep(), rail)?;
    let mut shared = false;
    for v in [start, end].into_iter().flatten() {
        shared |= pseudo.fillet_vertex(v)?.placed_at_grid;
    }
    Ok(GridJoin { shared, ..join })
}

/// At the end of a grid Join the original face can come right up to
/// the contact. Its shared boundary must be one straight seam ending
/// at the grid. Separate the entire rail from that line on the side
/// containing its classified midpoint ([`departs_line`]), and the
/// original face, as trimmed, from that side of the same plane
/// ([`plane_support`], [`wall_meets_only_at_grid`]): departure from the
/// line says nothing of a face that bows onto the rail's side. Only a
/// terminal piece may come within the margin of the plane, from its
/// terminal pole, which [`departs_line`] holds at the grid: the allowed
/// contact. Every other pole lies more than the margin on the middle's
/// side and the face within the seam's zone of the other, and the margin
/// is at least that zone (the fit is at least the body's tolerance), so
/// no piece without that contact reaches the face. The contact's own
/// approach can: a shallow one runs far down the seam within the zone,
/// where a face leaning toward the rail lies, so its points within the
/// face's reach must lie within the zone its crossing takes
/// ([`departure_zones`]) too. All the other boundaries still take the
/// usual clearance checks. The seam, the grid and every zone are read on
/// `target`, the live body; only the face's trims are read on
/// `trims_on`, where [`proved_uv_box`] made those missing (else
/// `target`), and only where making them raised no zone of the face's
/// edges above the live one ([`trims_within_live_zones`]).
fn grid_departure(
    target: &Brep,
    trims_on: &Brep,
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
    let seam_tol = edge::tolerance(target, seam)?;
    let margin = ctx.surface_tol + seam_tol;
    let zones = departure_zones(join, target.tolerance());
    let Some(plane) = SeamPlane::new(line.line_point(), line.line_vector(), middle) else {
        return Ok(false);
    };
    let Some((wall, hull)) = plane_support(trims_on, orig)? else {
        return Ok(false);
    };
    // the face's boundary along the seam lies within the seam's zone of
    // the line (its tolerance, at least the body's, as `rail_within_face`
    // takes an edge's zone), which the margin leaves room for
    let zone = ctx.tolerance.max(seam_tol);
    if !trims_within_live_zones(target, trims_on, orig)? {
        return Ok(false);
    }
    Ok(departs_line(
        pieces,
        line.line_point(),
        line.line_vector(),
        middle,
        point,
        margin,
        zones,
    ) && wall_meets_only_at_grid(wall, &hull, &plane, zone, pieces, point, zones))
}

/// Trims made on the scratch copy may use larger edge or vertex zones
/// than the live face grants. Neither can prove a departure on the live body.
///
/// # Errors
/// Those of the topology lookups.
fn trims_within_live_zones(live: &Brep, trims_on: &Brep, face: FaceId) -> Result<bool> {
    use crate::topology::vertex;
    let within = |made: f64, held: f64| made.is_finite() && made <= held;
    for e in face_p4::edges(trims_on, face, None, false, None)? {
        if !within(edge::tolerance(trims_on, e)?, edge::tolerance(live, e)?) {
            return Ok(false);
        }
        for v in edge::vertices(trims_on, e, None)?.into_iter().flatten() {
            if !within(vertex::tolerance(trims_on, v)?, vertex::tolerance(live, v)?) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// How far from the grid [`departs_line`] lets a Join's fitted rail end, `[end, crossing]`:
/// its terminal pole, and the rail where it may run across the seam. A Join not shared ends
/// clear of the grid; a shared one within the `part` tolerance, its crossing too. Only a
/// vertex [`grid_sides`] proved retained (`GridJoin::retained`) lets the crossing reach that
/// vertex's zone as read then, never less than `part`.
fn departure_zones(join: GridJoin, part: f64) -> [f64; 2] {
    match (join.shared, join.retained.filter(|zone| zone.is_finite())) {
        (false, _) => [EFF_ZERO; 2],
        (true, None) => [part; 2],
        (true, Some(zone)) => [part, zone.max(part)],
    }
}

/// The plane [`departs_line`] separates a rail by: through the seam's line (`origin`, unit
/// `axis`), square to the middle's offset from it. `side` is the unit normal of the plane
/// through the line and the middle, so `axis x (p - origin) . side` is a point's signed
/// distance from the separating plane, positive on the middle's side.
#[derive(Debug, Clone, Copy)]
struct SeamPlane {
    origin: Point3,
    axis: Vec3,
    side: Vec3,
}

impl SeamPlane {
    /// The separating plane of the line `origin + t direction` and `middle`; `None` where the
    /// direction, or the middle's offset from the line, is not proved non-zero.
    fn new(origin: Point3, direction: Vec3, middle: Point3) -> Option<Self> {
        let axis = crate::geom::certified::unit(direction)?;
        let side = crate::geom::certified::unit(axis.cross(middle - origin))?;
        Some(Self { origin, axis, side })
    }

    /// The signed distance of `p`, as computed (its rounding is the caller's to count).
    fn distance(&self, p: Point3) -> f64 {
        self.axis.cross(p - self.origin).dot(self.side)
    }

    /// The plane through the same line square to `normal` less its part along the line
    /// (a face's own plane turned about the seam), positive on this one's side (either way
    /// where the two are square); `None` where that part is not proved non-zero. Any plane
    /// through the line bounds a face as this one does ([`plane_hull_reach`]).
    fn turned_to(&self, normal: Vec3) -> Option<Self> {
        let side = crate::geom::certified::unit(self.axis.cross(normal))?;
        let side = if side.dot(self.side) < 0. {
            -side
        } else {
            side
        };
        Some(Self { side, ..*self })
    }
}

/// Points whose convex hull holds a face's parameters, each with the error bound of its
/// coordinates ([`trim_hull_points`]).
type Hull = Vec<(Point2, f64)>;

/// The plane of the original face `face` and points whose hull holds its parameters, as
/// trimmed: they lie in the hull of its loops (a region of a plane lies in the hull of its
/// boundary), each loop in the hull of its trims' points ([`trim_hull_points`]), and the
/// plane is affine in them. A curved face can bow onto the rail's side between its trims,
/// and its edges' hull does not hold it: `None` for it, and for a face without a surface or
/// with a trim missing or without certified points (one without a loop gives no point).
///
/// # Errors
/// Those of the topology lookups.
fn plane_support(
    target: &Brep,
    face: FaceId,
) -> Result<Option<(&crate::surface::plane::Plane, Hull)>> {
    let Some(surface) = crate::topology::face::p2::surface(target, face)? else {
        return Ok(None);
    };
    let SurfaceKind::Plane(plane) = surface.kind() else {
        return Ok(None);
    };
    let mut uv = Vec::new();
    for lu in face_p4::upward_loopuses(target, face, false, None)? {
        for eu in eu1::loopuse_edgeuses(target, lu)? {
            let Some(points) = eu1::uv_trim_curve(target, eu)?.0.and_then(trim_hull_points) else {
                return Ok(None);
            };
            uv.extend(points);
        }
    }
    Ok(Some((plane, uv)))
}

/// Whether the original face `face`, as trimmed, lies within `zone` of the far side of
/// `seam` ([`plane_support`], [`plane_hull_behind_seam`]), as [`grid_departure`] holds it.
///
/// # Errors
/// Those of the topology lookups.
#[cfg(test)]
fn support_behind_seam(target: &Brep, face: FaceId, seam: &SeamPlane, zone: f64) -> Result<bool> {
    Ok(plane_support(target, face)?
        .is_some_and(|(plane, uv)| plane_hull_behind_seam(plane, &uv, seam, zone)))
}

/// Whether the original face, the region of `wall` in the hull of `hull` ([`plane_support`]),
/// lies within `zone` of the far side of `seam` and meets the rail `pieces` only within
/// `crossing_zone` of `grid`, and, for a retained crossing with a wider zone, within
/// `end_zone` of the seam. The face lies within its reach of `seam` ([`plane_hull_reach`]) and
/// within its reach of its own plane turned about the seam ([`SeamPlane::turned_to`]), each
/// bounded the same way, so a point of the rail on it lies in both enclosures, and within the
/// nearer of their bounds of the grid ([`enclosure_reach`]). The turned plane is the tighter
/// where the face leans toward the rail, whose shallow approach the seam's enclosure then
/// holds far down the seam; the seam's is the tighter where the face leans away.
fn wall_meets_only_at_grid(
    wall: &crate::surface::plane::Plane,
    hull: &[(Point2, f64)],
    seam: &SeamPlane,
    zone: f64,
    pieces: &[RailPiece],
    grid: Point3,
    [end_zone, crossing_zone]: [f64; 2],
) -> bool {
    let Some(behind) = plane_hull_reach(wall, hull, seam) else {
        return false;
    };
    if !zone.is_finite() || zone < 0. || behind > zone {
        return false;
    }
    let position = wall.position();
    let own = seam
        .turned_to(position.x_axis().cross(position.y_axis()))
        .and_then(|own| plane_hull_reach(wall, hull, &own).map(|reach| (own, reach)));
    let Some(normal) = crate::geom::certified::unit(position.x_axis().cross(position.y_axis()))
    else {
        return false;
    };
    let origin = position.origin();
    let clip = behind.max(0.);
    // The part on the old side, including the wall's whole reach,
    // must stay beside the seam. Bound radial distance by charging
    // negative depth or the wall's reach, whichever is greater. On
    // this side that covers both signs. The pole of a departing rail
    // farther in front contributes only the reach in that direction.
    // Add the seam foot's gap from the old wall. Both terms are convex
    // and each can grow by at most the pole error.
    let width = |p: Point3, error: f64| {
        let v = p - seam.origin;
        let foot = seam.origin + seam.axis * v.dot(seam.axis);
        let radial = crate::math::det::hypot((-seam.distance(p)).max(clip), seam.side.dot(v));
        radial
            + normal.dot(foot - origin).abs()
            + 2. * error
            + crate::nurbs::math::gamma(64)
                * (1. + origin.length() + p.length() + seam.origin.length())
    };
    let retained = crossing_zone > end_zone;
    let clears = |piece: &RailPiece| {
        let tight = own.map_or(f64::INFINITY, |(own, reach)| {
            enclosure_reach(piece, &own, grid, reach)
        });
        enclosure_reach(piece, seam, grid, behind).min(tight) <= crossing_zone
            && (!retained || enclosure_bound(piece, seam, clip, width) <= end_zone)
    };
    pieces.iter().all(|piece| {
        if clears(piece) {
            return true;
        }
        if !retained {
            return false;
        }
        let (left, right) = piece.halves();
        clears(&left) && clears(&right)
    })
}

/// Points whose convex hull holds the UV trim `trim` over its natural interval (as
/// [`crate::topology::face::p1::certified_uv_trim_domain`] takes each trim), each with the
/// error bound of its coordinates: a line's ends
/// ([`crate::curve::line::Line::segment_over`]), or every control point of the NURB of a
/// B-spline or of the B-spline a conic evaluates, each weight positive (a rational point
/// divided by its weight, within `gamma_1` of its larger coordinate). `None` for any other
/// kind, a conic without its NURB, or a value not finite.
fn trim_hull_points(trim: &Curve) -> Option<Vec<(Point2, f64)>> {
    use crate::curve::curve::CurveKind;
    use crate::nurbs::math::{gamma, NOW};
    match trim.kind() {
        CurveKind::Line(line) => {
            let ends = line.segment_over(&trim.natural_interval())?;
            return Some(ends.map(|(p, e)| (Point2::new(p.x, p.y), e)).to_vec());
        }
        CurveKind::BSpline(_)
        | CurveKind::Ellipse(_)
        | CurveKind::Hyperbola(_)
        | CurveKind::Parabola(_) => {}
        _ => return None,
    }
    let nurb = trim.b_spline_base()?.nurb.as_ref()?;
    let mut out = Vec::new();
    for c in nurb.cpts() {
        let (x, y, e) = if c.w == NOW {
            (c.x, c.y, 0.0)
        } else if c.w.is_finite() && c.w > 0.0 {
            let (x, y) = (c.x / c.w, c.y / c.w);
            (x, y, gamma(1) * x.abs().max(y.abs()))
        } else {
            return None;
        };
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        out.push((Point2::new(x, y), e));
    }
    (!out.is_empty()).then_some(out)
}

/// Whether the image on `plane` of the hull of `uv` lies at a signed distance from `seam` at
/// most `zone` ([`plane_hull_reach`]).
#[cfg(test)]
fn plane_hull_behind_seam(
    plane: &crate::surface::plane::Plane,
    uv: &[(Point2, f64)],
    seam: &SeamPlane,
    zone: f64,
) -> bool {
    zone.is_finite()
        && zone >= 0.0
        && plane_hull_reach(plane, uv, seam).is_some_and(|reach| reach <= zone)
}

/// An upper bound on the signed distance from `seam` of the image on `plane` (`O + u su X +
/// v sv Y`, as it evaluates) of the hull of `uv` (each point with the error bound of its
/// coordinates). The distance is affine on the plane, so it is largest at an image of a hull
/// point. Each image's own rounding and the distance's cost less than `gamma_64` at the scale
/// of the terms (as [`departs_line`] counts the distance's), and a point's error moves its
/// image at most that error times the plane's speeds. Where the plane clamps its parameters to
/// its analytic domain, a point of the hull outside it is evaluated clamped: it moves at most
/// its distance outside along each parameter, times the speed along it, and that distance is
/// largest at a hull point. The sum is rounded up. `None` where a value is not finite or `uv`
/// is empty.
fn plane_hull_reach(
    plane: &crate::surface::plane::Plane,
    uv: &[(Point2, f64)],
    seam: &SeamPlane,
) -> Option<f64> {
    use crate::nurbs::math::gamma;
    if uv.is_empty() {
        return None;
    }
    let position = plane.position();
    let scale = plane.uv_scale();
    let (o, su, sv) = (
        position.origin(),
        position.x_axis() * scale.x,
        position.y_axis() * scale.y,
    );
    let (base, speed_u, speed_v) = (o.length(), su.length(), sv.length());
    let clamp = plane.evaluation_domain();
    if !base.is_finite() || !speed_u.is_finite() || !speed_v.is_finite() {
        return None;
    }
    if let Some(domain) = clamp.as_ref() {
        let (lo, hi) = (domain.min(), domain.max());
        // the folds below drop a NaN
        if [lo.x, lo.y, hi.x, hi.y].iter().any(|v| v.is_nan()) {
            return None;
        }
    }
    let (mut far, mut out_u, mut out_v) = (f64::NEG_INFINITY, 0.0_f64, 0.0_f64);
    for &(h, err) in uv {
        if !h.x.is_finite() || !h.y.is_finite() || !err.is_finite() || err < 0.0 {
            return None;
        }
        let p = o + su * h.x + sv * h.y;
        let terms = 1.0
            + p.length()
            + seam.origin.length()
            + base
            + speed_u * h.x.abs()
            + speed_v * h.y.abs();
        let bound =
            seam.distance(p) + gamma(64) * terms + err * (speed_u + speed_v) * (1.0 + gamma(64));
        if !bound.is_finite() {
            return None;
        }
        far = far.max(bound);
        if let Some(domain) = clamp.as_ref() {
            let (lo, hi) = (domain.min(), domain.max());
            out_u = out_u.max((h.x - hi.x).max(lo.x - h.x).max(0.0) + err);
            out_v = out_v.max((h.y - hi.y).max(lo.y - h.y).max(0.0) + err);
        }
    }
    let moved = (out_u * speed_u + out_v * speed_v) * (1.0 + gamma(64));
    let reach = crate::geom::certified::next_up(far + moved);
    reach.is_finite().then_some(reach)
}

/// A rational Bezier piece with positive weights is in the convex
/// hull of its poles. Project the poles perpendicular to the seam.
/// The test direction comes from the middle, but only the signs of
/// the whole hull decide. A pole on the grid is allowed only at a
/// terminal point, never inside a span or between two pieces.
/// The rail's points within the margin are then at most one arc, ending
/// at the contact: no other pole is within it, and a piece's distance
/// less the margin changes sign no more often than its poles' do (the
/// Bernstein basis diminishes variation). That arc is the contact's own
/// approach, about the margin over the sine of its angle to the seam
/// long, so no length bounds it. Behind the plane its terminal pole lies
/// within `end_zone` of the grid and its crossing of the plane within
/// `crossing_zone` ([`departure_zones`]); its points in front, within a
/// face's reach, are [`enclosure_reach`]'s. Only the terminal hull may be subdivided once, so the
/// proof costs no more than making the pieces, whatever their count, and
/// needs no budget.
fn departs_line(
    pieces: &[RailPiece],
    origin: Point3,
    direction: Vec3,
    middle: Point3,
    grid: Point3,
    margin: f64,
    [end_zone, crossing_zone]: [f64; 2],
) -> bool {
    use crate::nurbs::math::gamma;
    let Some(seam) = SeamPlane::new(origin, direction, middle) else {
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
            let d = seam.distance(p);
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
                reach <= end_zone
                    && (reach + (-lower) * max_slope <= crossing_zone
                        || crossing_zone > end_zone && {
                            // A long shallow terminal hull can overestimate the
                            // crossing. Subdivide only that hull, once. Keep the
                            // original pole and separation checks above.
                            let (left, right) = piece.halves();
                            [left, right]
                                .iter()
                                .all(|half| enclosure_reach(half, &seam, grid, 0.) <= crossing_zone)
                        })
            };
            if !inside {
                return false;
            }
        }
    }
    true
}

/// An upper bound on how far from `grid` the points of `piece` lie whose signed distance
/// from `plane` is at most `behind` (where a face within `behind` of the plane's far side
/// can meet it): `NEG_INFINITY` where every pole lies beyond, `INFINITY` where a value is
/// not finite. A piece with positive weights is a convex combination of its poles and the
/// distance is affine, so at such a point the poles beyond `behind` carry at most what the
/// others lack: it lies within the others' largest reach plus their largest deficit times
/// the beyond poles' largest reach per unit past `behind`. At `behind = 0` that is
/// [`departs_line`]'s bound on the crossing. Poles and their errors are read as
/// [`departs_line`] reads them; the reaches' own rounding and the bound's few operations
/// cost less than `gamma_16`, relative, and the bound is rounded up.
fn enclosure_reach(piece: &RailPiece, plane: &SeamPlane, grid: Point3, behind: f64) -> f64 {
    enclosure_bound(piece, plane, behind, |p, error| p.distance(grid) + error)
}

/// Bound a nonnegative convex distance on the clipped control hull.
/// `distance` includes the given error in the pole's position.
fn enclosure_bound(
    piece: &RailPiece,
    plane: &SeamPlane,
    behind: f64,
    distance: impl Fn(Point3, f64) -> f64,
) -> f64 {
    use crate::nurbs::math::gamma;
    if piece.h.is_empty() || !behind.is_finite() || !piece.err.is_finite() || piece.err < 0. {
        return f64::INFINITY;
    }
    let (mut inside, mut deficit, mut slope) = (None, 0.0_f64, 0.0_f64);
    for &[x, y, z, w] in &piece.h {
        if !w.is_finite() || w <= piece.err {
            return f64::INFINITY;
        }
        let p = Vec3::new(x / w, y / w, z / w);
        let scale = 1. + p.length() + plane.origin.length();
        let error = 2. * piece.err * (1. + p.length()) / (w - piece.err) + gamma(64) * scale;
        let (lower, reach) = (plane.distance(p) - error, distance(p, error));
        if !lower.is_finite() || !reach.is_finite() {
            return f64::INFINITY;
        }
        if lower > behind {
            slope = slope.max(reach / (lower - behind));
        } else {
            inside = Some(inside.map_or(reach, |r: f64| r.max(reach)));
            deficit = deficit.max(behind - lower);
        }
    }
    let Some(inside) = inside else {
        return f64::NEG_INFINITY;
    };
    let bound = (inside + deficit * slope) * (1. + gamma(16));
    if bound.is_nan() {
        f64::INFINITY
    } else {
        crate::geom::certified::next_up(bound)
    }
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
    /// The rail is a piece's of an edge split at a tangent seam (`FilletSolver::seam_split`):
    /// its end may touch a face across that seam ([`seam_section_end`]).
    seam_split: bool,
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

/// Whether the fillet vertex `vertex` in `pseudo` is an end of a Join's shared section
/// classified on a face other than `face` that shares an edge with it: the section where an
/// edge split at a tangent seam its ball's contact crosses ([`crate::blend::contact_crossings`])
/// passes from one round to the next, the seam between the face it is classified on and `face`.
///
/// # Errors
/// Those of the topology lookups.
fn seam_section_end(
    target: &Brep,
    pseudo: &FilletBrep,
    vertex: VertexId,
    face: FaceId,
) -> Result<bool> {
    let fv = pseudo.fillet_vertex(vertex)?;
    if !matches!(
        fv.fillet_vertex_type(),
        FilletVertexType::JoinSection | FilletVertexType::Mate
    ) {
        return Ok(false);
    }
    let Some(EntityRef::Face(f)) = fv.point_class_object() else {
        return Ok(false);
    };
    if f == face {
        return Ok(false);
    }
    rail_end_touches_face(target, pseudo, vertex, face, true)
}

/// Whether the fillet vertex `vertex` in `pseudo` classifies on a target entity incident to
/// `face` (an edge or edgeuse bounding `face`, a vertex of `face`, or `face` itself), or, with
/// `beside` (a piece of an edge split at a tangent seam), on a face that shares an edge with
/// `face`: a Join's section at a vertex where an edge was split
/// because its ball's contact crosses a tangent seam ([`crate::blend::contact_crossings`]) ends
/// on that seam, and is classified on the face on one side of it
/// (`fillet_corner::topology::join`). The caller holds the end within the gap of `face` too.
///
/// # Errors
/// Those of the topology lookups.
fn rail_end_touches_face(
    target: &Brep,
    pseudo: &FilletBrep,
    vertex: VertexId,
    face: FaceId,
    beside: bool,
) -> Result<bool> {
    let Some(entity) = pseudo.fillet_vertex(vertex)?.point_class_object() else {
        return Ok(false);
    };
    match entity {
        EntityRef::Face(f) => {
            if f == face {
                return Ok(true);
            }
            if !beside {
                return Ok(false);
            }
            for e in face_p4::edges(target, f, None, false, None)? {
                if edge::faces(target, e, None)?.contains(&face) {
                    return Ok(true);
                }
            }
            Ok(false)
        }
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
/// `ctx.orig_face`, the narrow face the rail rolled off of, except at an end where the round
/// meets the next round of its edge on a shared section across a tangent seam
/// ([`seam_section_end`]): the edge split where the ball's contact crosses back onto that face
/// ([`crate::blend::contact_crossings`]), the next piece running on it).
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
    let own = ctx.orig_face == Some(other);
    if own && !ctx.seam_split {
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
    let touches = |target: &Brep, v: VertexId, pt: Point3| -> Result<bool> {
        let at_end = if own {
            seam_section_end(target, pseudo, v, other)?
        } else {
            rail_end_touches_face(target, pseudo, v, other, ctx.seam_split)?
        };
        Ok(at_end && near_other(target, pt)?)
    };
    let touch_lo = match v_lo {
        Some(v) => touches(target, v, p_lo)?,
        None => false,
    };
    let touch_hi = match v_hi {
        Some(v) => touches(target, v, p_hi)?,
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
    let poll = || k.map_or(Ok(()), |kernel| kernel.check_cancelled(OP));
    for bezier in segment.decompose_bez_with_poll(poll)? {
        poll()?;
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
    use std::cmp::Reverse;
    use BTreeMap;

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
    fn a_late_grid_conflict_leaves_an_earlier_support_in_place() {
        let mut k = Kernel::default();
        let (mut b, e, grid, far, _) = loose_grid(&mut k, 0.);
        let face = edge::faces(&b, e, None).unwrap()[0];
        let (mut session, id) = round_on(&mut k, &mut b, e);
        let side = Rollover {
            edge: e,
            face,
            opposite_normals: false,
            prismatic_beyond: true,
            onto_edge: false,
        };
        let proposal = || vec![(id, RolloverProof::ClosedForm, [Some(side), None])];
        let ends = [vec![grid], vec![grid, far]];
        let grids = [near_grid(grid), near_grid(far)];
        let before = session
            .objects
            .solver(id)
            .unwrap()
            .base()
            .surface(0)
            .unwrap()
            .unwrap()
            .key;
        let err = session
            .install_rollovers(&k, Some(&ends), &grids, proposal())
            .unwrap_err();
        assert_eq!(
            err.blend_failure(),
            Some(&BlendFailure::Solver(
                SolverFailure::TangentRolloverUnhandled
            ))
        );
        let base = session.objects.solver(id).unwrap().base();
        assert_eq!(base.surface(0).unwrap().unwrap().key, before);
        assert!(base.rolled_faces[0].is_none());
        session
            .install_rollovers(&k, Some(&ends), &grids[..1], proposal())
            .unwrap();
        let base = session.objects.solver(id).unwrap().base();
        assert_ne!(base.surface(0).unwrap().unwrap().key, before);
        assert_eq!(base.rolled_faces[0], Some(face));
    }

    /// Rounds 0-1 and 2-3 lie on triangles with grids 10 and 11 and
    /// move their Joins at 1 and 2. The middle round 1-2 would need both
    /// grids. It is refused in either pick order, and the rounds on the
    /// triangles keep their own grid. One grid found from both seams of
    /// its triangle is still kept, as before.
    #[test]
    fn a_round_between_two_grids_is_refused_in_either_order() {
        let grid_end_of =
            |pair: &[VertexId], grids: &[GridEnd]| grid_plan(&[pair], grids).map(|p| p.ends[0]);
        let v = VertexId::from_index;
        let end = |grid, at| GridEnd {
            grid: v(grid),
            at: v(at),
            near: false,
        };
        let middle = [v(1), v(2)];
        let refused = Some(&BlendFailure::Solver(
            SolverFailure::TangentRolloverUnhandled,
        ));
        let mut grids = vec![end(10, 1), end(11, 2)];
        for _ in 0..2 {
            let err = grid_end_of(&middle, &grids).unwrap_err();
            assert_eq!(err.blend_failure(), refused);
            assert_eq!(grid_end_of(&[v(0), v(1)], &grids).unwrap(), Some(v(10)));
            assert_eq!(grid_end_of(&[v(2), v(3)], &grids).unwrap(), Some(v(11)));
            grids.reverse();
        }
        let one = [end(10, 1), end(10, 0)];
        assert_eq!(grid_end_of(&middle, &one).unwrap(), Some(v(10)));
        assert_eq!(grid_end_of(&[v(0), v(1)], &one).unwrap(), Some(v(10)));
        assert_eq!(grid_end_of(&[v(5), v(6)], &one).unwrap(), None);
    }

    fn connected_rounds<V: Copy + Ord, P: AsRef<[V]>>(ends: &[P], at: V) -> Vec<usize> {
        near_components(&pick_index(ends), [at])
            .into_iter()
            .flatten()
            .collect()
    }

    #[test]
    fn a_disjoint_pick_does_not_change_the_grid_component() {
        let ends = [vec![2, 3], vec![7, 8], vec![1, 2], vec![3, 4]];
        assert_eq!(connected_rounds(&ends, 1), [0, 2, 3]);
        assert_eq!(connected_rounds(&ends, 4), [0, 2, 3]);
        assert_eq!(connected_rounds(&ends, 7), [1]);
    }

    /// #46: a chain picked farthest first was rescanned once per member
    /// (about 1,001,000 pair reads for 1000 edges). Each pick is now read
    /// at most twice, and the members come back in selection order.
    #[test]
    fn connected_rounds_reads_each_pick_at_most_twice() {
        use std::cell::Cell;
        struct Counted<'a>([usize; 2], &'a Cell<usize>);
        impl AsRef<[usize]> for Counted<'_> {
            fn as_ref(&self) -> &[usize] {
                self.1.set(self.1.get() + 1);
                &self.0
            }
        }
        let n = 1000;
        let reads = Cell::new(0);
        let forward: Vec<_> = (0..n).map(|i| Counted([i, i + 1], &reads)).collect();
        let mut reverse: Vec<_> = (0..n).rev().map(|i| Counted([i, i + 1], &reads)).collect();
        reverse.push(Counted([2 * n, 2 * n + 1], &reads));
        let chain: Vec<usize> = (0..n).collect();
        for at in [0, n] {
            for picks in [&reverse, &forward] {
                reads.set(0);
                assert_eq!(connected_rounds(picks, at), chain);
                assert!(reads.get() <= 4 * picks.len(), "{} reads", reads.get());
            }
        }
        assert_eq!(connected_rounds(&reverse, 2 * n), [n]);
        reads.set(0);
        let groups = near_components(&pick_index(&reverse), [0, n, n / 2, 2 * n, 2 * n + 1]);
        assert_eq!(groups.len(), 2);
        assert!(groups[0].iter().copied().eq(0..n));
        assert!(groups[1].iter().copied().eq([n]));
        assert_eq!(reads.get(), 2 * reverse.len());
    }

    /// A synthetic pick: its solver and edge number, its section, and its
    /// edge's vertices.
    type Pick = (u32, Option<bool>, &'static [u32]);
    const ROUND: Option<bool> = Some(false);
    const CHAMFER: Option<bool> = Some(true);
    /// A variable round: it has no roll-over inputs.
    const VARIABLE: Option<bool> = None;

    /// The chain ranks of `picks` (rounds of radius 1), the edges in `grid`
    /// bordering a tangent grid.
    #[allow(clippy::type_complexity)]
    fn rank_picks(
        picks: &[Pick],
        grid: &[u32],
    ) -> (
        Vec<FilletSolverId>,
        Vec<Vec<VertexId>>,
        BTreeMap<FilletObject, ChainRank>,
    ) {
        let ids: Vec<_> = picks.iter().map(|&(id, ..)| FilletSolverId(id)).collect();
        let ends: Vec<Vec<_>> = picks
            .iter()
            .map(|&(.., at)| at.iter().map(|&v| VertexId::from_index(v)).collect())
            .collect();
        let inputs: Vec<_> = picks
            .iter()
            .map(|&(id, section, _)| {
                section.map(|chamfer| Inputs {
                    edge: EdgeId::from_index(id),
                    faces: [FaceId::from_index(0), FaceId::from_index(1)],
                    offsets: [1., -1.],
                    tangency: 1e-3,
                    chamfer,
                    seam_split: false,
                })
            })
            .collect();
        let borders = |i: &Inputs| Ok(grid.contains(&i.edge.index()));
        let ranks = chain_ranks(&ids, &ends, &inputs, borders).unwrap();
        (ids, ends, ranks)
    }

    /// `picks` loaded as `LoadFilletSolver` loads them (a vertex's corner
    /// where it is first met), then put in trace order: the solver slots,
    /// and each corner's vertex with the solvers of its pending edge uses.
    #[allow(clippy::type_complexity)]
    fn trace_order(
        picks: &[Pick],
        grid: &[u32],
    ) -> (
        Vec<FilletObject>,
        Vec<(Option<FilletObject>, Vec<FilletObject>)>,
    ) {
        let (ids, ends, ranks) = rank_picks(picks, grid);
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Vec3::ZERO, 1., 1., 1.).unwrap();
        let mut session = FilletSession::new(&mut k, &mut b).unwrap();
        let exec = &mut session.executive;
        let vertex = |v| {
            Some(FilletObject::Topology(
                FilletBody::Target,
                EntityRef::Vertex(v),
            ))
        };
        for (&id, pair) in ids.iter().zip(&ends) {
            let solver = FilletObject::Solver(id);
            exec.solvers.push(solver);
            for (rail, &v) in (0..).zip(pair) {
                let eu = crate::topology::EdgeuseId::from_index(2 * id.0 + rail);
                let eu = FilletObject::Topology(FilletBody::Target, EntityRef::Edgeuse(eu));
                exec.edgeuse_solver_map.insert(eu, solver);
                let corner = vertex(v);
                if !exec.filleted_vertices.contains(&corner) {
                    exec.filleted_vertices.push(corner);
                }
                let fresh = VertexEntry::SolverEdgeuses(Vec::new());
                if let VertexEntry::SolverEdgeuses(pending) =
                    exec.vertex_corner_map.entry(corner).or_insert(fresh)
                {
                    pending.push(eu);
                }
            }
        }
        order_executive(exec, &ids, &ends, &ranks);
        let owner = |eu: &FilletObject| exec.edgeuse_solver_map[eu];
        let mut corners = Vec::new();
        for &at in &exec.filleted_vertices {
            let Some(VertexEntry::SolverEdgeuses(pending)) = exec.vertex_corner_map.get(&at) else {
                panic!("no pending corner at {at:?}");
            };
            corners.push((at, pending.iter().map(owner).collect()));
        }
        (exec.solvers.clone(), corners)
    }

    /// #42: a disjoint chamfer in the selection leaves a grid chain in the
    /// trace order it has without the chamfer. The middle round goes first,
    /// the chain's corners keep their order and edge-use order, and the
    /// chamfer keeps its slot and its corners' slots. Control: a chamfer
    /// that meets the chain is a branch there, and nothing is ranked.
    #[test]
    fn a_disjoint_chamfer_leaves_a_grid_chain_in_trace_order() {
        let s = |i| FilletObject::Solver(FilletSolverId(i));
        let v = |i| {
            let at = EntityRef::Vertex(VertexId::from_index(i));
            Some(FilletObject::Topology(FilletBody::Target, at))
        };
        // A terminal round first; round 2 is the middle one.
        let chain: [Pick; 3] = [
            (0, ROUND, &[3, 4]),
            (1, ROUND, &[1, 2]),
            (2, ROUND, &[2, 3]),
        ];
        let [a, b, c] = chain;
        let disjoint: Pick = (9, CHAMFER, &[7, 8]);
        let meeting: Pick = (9, CHAMFER, &[2, 9]);
        let (alone, corners) = trace_order(&chain, &[2]);
        assert_eq!(alone, [s(2), s(0), s(1)]);
        let (with, with_corners) = trace_order(&[a, disjoint, b, c], &[2]);
        assert_eq!(with, [s(2), s(9), s(0), s(1)]);
        let order: Vec<_> = with_corners.iter().map(|&(at, _)| at).collect();
        assert_eq!(order, [v(1), v(2), v(7), v(8), v(3), v(4)]);
        let chain_corners: Vec<_> = with_corners
            .into_iter()
            .filter(|(_, pending)| !pending.contains(&s(9)))
            .collect();
        assert_eq!(chain_corners, corners);
        let (branched, _) = trace_order(&[a, meeting, b, c], &[2]);
        assert_eq!(branched, [s(0), s(9), s(1), s(2)]);
    }

    /// #43: a variable round (no inputs) meeting a chain's middle vertex
    /// is a branch there, as a constant round or a chamfer is, and so is a
    /// closed rim through that vertex: the walk stops at it and each side
    /// is ranked on its own. Control: the circular chain alone is one walk,
    /// ranked from its interior out.
    #[test]
    fn a_variable_rim_ends_a_grid_chain_walk() {
        let chain: [Pick; 6] = [
            (0, ROUND, &[1, 2]),
            (1, ROUND, &[2, 3]),
            (2, ROUND, &[3, 4]),
            (3, ROUND, &[4, 5]),
            (4, ROUND, &[5, 6]),
            (5, ROUND, &[6, 7]),
        ];
        let ranks = |rim: Option<Pick>| {
            let picks: Vec<_> = chain.iter().copied().chain(rim).collect();
            rank_picks(&picks, &[1, 4])
                .2
                .into_iter()
                .collect::<Vec<_>>()
        };
        let s = |i| FilletObject::Solver(FilletSolverId(i));
        let r = |from, to, depth, i| {
            let rank = (VertexId::from_index(from), VertexId::from_index(to));
            (
                s(i),
                (rank.0, rank.1, Reverse(depth), EdgeId::from_index(i)),
            )
        };
        let whole = [r(1, 7, 0, 0), r(1, 7, 1, 1), r(1, 7, 2, 2)];
        let whole = [whole, [r(1, 7, 2, 3), r(1, 7, 1, 4), r(1, 7, 0, 5)]].concat();
        assert_eq!(ranks(None), whole);
        let split = [r(1, 4, 0, 0), r(1, 4, 1, 1), r(1, 4, 0, 2)];
        let split = [split, [r(4, 7, 0, 3), r(4, 7, 1, 4), r(4, 7, 0, 5)]].concat();
        let rims: [Pick; 4] = [
            (6, VARIABLE, &[4, 9]),
            (6, ROUND, &[4, 9]),
            (6, CHAMFER, &[4, 9]),
            (6, VARIABLE, &[4]),
        ];
        for rim in rims {
            assert_eq!(ranks(Some(rim)), split, "{rim:?}");
        }
    }

    /// A round at an open end of a chain borders the grid alone (`grid_sides` moves its
    /// Join at the end it shares): the chain is ranked from its interior out, at either end,
    /// and its middle round is traced first. Control: with no round at a grid nothing is
    /// ranked and the solvers keep their slots.
    #[test]
    fn an_end_round_at_a_grid_ranks_its_chain() {
        let s = |i| FilletObject::Solver(FilletSolverId(i));
        let chain: [Pick; 3] = [
            (0, ROUND, &[1, 2]),
            (1, ROUND, &[2, 3]),
            (2, ROUND, &[3, 4]),
        ];
        for end in [0, 2] {
            let ranks = rank_picks(&chain, &[end]).2;
            let depths: Vec<_> = ranks.values().map(|r| r.2).collect();
            assert_eq!(depths, [Reverse(0), Reverse(1), Reverse(0)], "{end}");
            assert_eq!(trace_order(&chain, &[end]).0, [s(1), s(0), s(2)], "{end}");
        }
        assert!(rank_picks(&chain, &[]).2.is_empty());
        assert_eq!(trace_order(&chain, &[]).0, [s(0), s(1), s(2)]);
    }

    /// A grid chain of three rounds on vertices 11 to 14, its terminal
    /// round picked first.
    const HIGH: [Pick; 3] = [
        (0, ROUND, &[13, 14]),
        (1, ROUND, &[11, 12]),
        (2, ROUND, &[12, 13]),
    ];
    /// The same chain on vertices 1 to 4.
    const LOW: [Pick; 3] = [
        (3, ROUND, &[3, 4]),
        (4, ROUND, &[1, 2]),
        (5, ROUND, &[2, 3]),
    ];
    /// The middle rounds of [`HIGH`] and [`LOW`], each bordering a grid.
    const MIDDLES: [u32; 2] = [2, 5];

    /// The solvers and the corners (each with its pending edge uses'
    /// solvers) in trace order, as [`trace_order`] gives them.
    type Order = (
        Vec<FilletObject>,
        Vec<(Option<FilletObject>, Vec<FilletObject>)>,
    );

    /// The trace orders `parts`, one after the other.
    fn cat(parts: &[&Order]) -> Order {
        let solvers = parts.iter().flat_map(|p| p.0.iter().copied()).collect();
        let corners = parts.iter().flat_map(|p| p.1.iter().cloned()).collect();
        (solvers, corners)
    }

    /// #35020: two disjoint grid chains each keep their solvers and
    /// corners in the slots their own picks held, in either pick order,
    /// each in the trace order it has alone (its pending edge uses too),
    /// and a disjoint chamfer between them keeps its slot and its
    /// corners'. One sort over both moved the low chain into the high
    /// chain's slots when the high chain was picked first. Control: the
    /// low chain first, where that sort agreed.
    #[test]
    fn disjoint_grid_chains_keep_their_own_slots_in_either_pick_order() {
        let s = |i| FilletObject::Solver(FilletSolverId(i));
        let (high, low) = (trace_order(&HIGH, &MIDDLES), trace_order(&LOW, &MIDDLES));
        assert_eq!(high.0, [s(2), s(0), s(1)]);
        assert_eq!(low.0, [s(5), s(3), s(4)]);
        let chamfer: Pick = (9, CHAMFER, &[7, 8]);
        let lone = trace_order(&[chamfer], &[]);
        let orders = [[(HIGH, &high), (LOW, &low)], [(LOW, &low), (HIGH, &high)]];
        for [(a, at_a), (b, at_b)] in orders {
            assert_eq!(trace_order(&[a, b].concat(), &MIDDLES), cat(&[at_a, at_b]));
            let between = [&a[..], &[chamfer][..], &b[..]].concat();
            assert_eq!(trace_order(&between, &MIDDLES), cat(&[at_a, &lone, at_b]));
        }
    }

    /// #35020: a selection with an unranked branch (a variable rim at a
    /// chain's middle vertex) keeps its corners as loaded and sorts its
    /// ranked members within its own solver slots, as it does alone, on
    /// either side of a disjoint chain. One sort over both put the low
    /// chain in the branched selection's slots when that selection was
    /// picked first. Control: the low chain first.
    #[test]
    fn a_branched_selection_keeps_its_slots_beside_a_disjoint_chain() {
        let s = |i| FilletObject::Solver(FilletSolverId(i));
        let v = |i| {
            let at = EntityRef::Vertex(VertexId::from_index(i));
            Some(FilletObject::Topology(FilletBody::Target, at))
        };
        let branched: [Pick; 7] = [
            (16, VARIABLE, &[19, 14]),
            (10, ROUND, &[11, 12]),
            (11, ROUND, &[12, 13]),
            (12, ROUND, &[13, 14]),
            (13, ROUND, &[14, 15]),
            (14, ROUND, &[15, 16]),
            (15, ROUND, &[16, 17]),
        ];
        let grid = [11, 14, 5];
        let (alone, low) = (trace_order(&branched, &grid), trace_order(&LOW, &grid));
        assert_eq!(alone.0, [s(16), s(11), s(10), s(12), s(14), s(13), s(15)]);
        let at: Vec<_> = alone.1.iter().map(|&(at, _)| at).collect();
        assert_eq!(at, [19, 14, 11, 12, 13, 15, 16, 17].map(v));
        let picks = [
            [&branched[..], &LOW[..]].concat(),
            [&LOW[..], &branched[..]].concat(),
        ];
        let parts = [[&alone, &low], [&low, &alone]];
        for (picks, parts) in picks.iter().zip(parts) {
            assert_eq!(trace_order(picks, &grid), cat(&parts));
        }
    }

    /// #35020: the ordering indexes the selection once and walks each
    /// selection once, however many disjoint chains are ranked (each
    /// chain's walk rebuilt the index from every pick). Three chains, the
    /// highest picked first: each pick's vertices are read at most three
    /// times, and the order is [`trace_order`]'s.
    #[test]
    fn grid_chain_ordering_indexes_the_selection_once() {
        use std::cell::Cell;
        struct Counted<'a>(Vec<VertexId>, &'a Cell<usize>);
        impl AsRef<[VertexId]> for Counted<'_> {
            fn as_ref(&self) -> &[VertexId] {
                self.1.set(self.1.get() + 1);
                &self.0
            }
        }
        let top: [Pick; 3] = [
            (6, ROUND, &[23, 24]),
            (7, ROUND, &[21, 22]),
            (8, ROUND, &[22, 23]),
        ];
        let picks = [top, HIGH, LOW].concat();
        let grid = [2, 5, 8];
        let (ids, ends, ranks) = rank_picks(&picks, &grid);
        let (solvers, corners) = trace_order(&picks, &grid);
        let reads = Cell::new(0);
        let counted: Vec<_> = ends.iter().map(|e| Counted(e.clone(), &reads)).collect();
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Vec3::ZERO, 1., 1., 1.).unwrap();
        let mut session = FilletSession::new(&mut k, &mut b).unwrap();
        let exec = &mut session.executive;
        exec.solvers = ids.iter().map(|&id| FilletObject::Solver(id)).collect();
        let mut loaded = Vec::new();
        for &at in ends.iter().flatten() {
            let at = Some(FilletObject::Topology(
                FilletBody::Target,
                EntityRef::Vertex(at),
            ));
            if !loaded.contains(&at) {
                loaded.push(at);
            }
        }
        exec.filleted_vertices = loaded;
        order_executive(exec, &ids, &counted, &ranks);
        assert!(reads.get() <= 3 * picks.len(), "{} reads", reads.get());
        assert_eq!(exec.solvers, solvers);
        let order: Vec<_> = corners.into_iter().map(|(at, _)| at).collect();
        assert_eq!(exec.filleted_vertices, order);
    }

    /// The origin of the 10 mm box of [`settled`].
    const ORIGIN: [f64; 3] = [0.; 3];

    /// The edges `picks` of a 10 mm box (each by its end points, with its
    /// section) blended at 1 in one session, every solver fitted at ten
    /// times the part tolerance, and a near grid settled whose round is
    /// the first pick, which runs from the origin. The part tolerance, and
    /// each pick's fit, trace budget and grid mark.
    fn settled(
        picks: &[([f64; 3], [f64; 3], FilletSurfaceGeneratorType)],
    ) -> (f64, Vec<(f64, f64, bool)>) {
        let (tol, states, _) = settled_zone(picks);
        (tol, states)
    }

    /// [`settled`], the grid's zone raised to twice the part tolerance
    /// before the session, and that zone after the grid is settled.
    fn settled_zone(
        picks: &[([f64; 3], [f64; 3], FilletSurfaceGeneratorType)],
    ) -> (f64, Vec<(f64, f64, bool)>, f64) {
        settled_with(picks, |_, _| {})
    }

    /// [`settled_zone`], `edit` given the session's solvers and each
    /// pick's solver, in pick order, once every fit is ten times the
    /// part tolerance and before the grid is settled.
    fn settled_with(
        picks: &[([f64; 3], [f64; 3], FilletSurfaceGeneratorType)],
        edit: impl FnOnce(&mut SessionObjects<'_>, &[FilletSolverId]),
    ) -> (f64, Vec<(f64, f64, bool)>, f64) {
        let s = settle_in(picks, |objects, picked, _| edit(objects, picked));
        (s.tol, s.states, s.zone)
    }

    struct Settled {
        tol: f64,
        states: Vec<(f64, f64, bool)>,
        zone: f64,
    }

    /// [`settled_with`], `edit` given the grid too, and what the grid step
    /// leaves through the drop.
    fn settle_in(
        picks: &[([f64; 3], [f64; 3], FilletSurfaceGeneratorType)],
        edit: impl FnOnce(&mut SessionObjects<'_>, &[FilletSolverId], VertexId),
    ) -> Settled {
        use crate::topology::vertex;
        let mut k = Kernel::default();
        let mut b = crate::primitive::api_primitives::create_box(&mut k, Vec3::ZERO, 10., 10., 10.)
            .unwrap();
        let tol = b.tolerance();
        let at = |b: &Brep, p: [f64; 3]| {
            let p = Vec3::new(p[0], p[1], p[2]);
            for e in b.edges().ids() {
                for v in edge::vertices(b, e, None).unwrap().into_iter().flatten() {
                    if vertex::point(b, v).unwrap().distance(p) < 1e-9 {
                        return v;
                    }
                }
            }
            panic!("no vertex at {p:?}");
        };
        let edge_of = |b: &Brep, p: [f64; 3], q: [f64; 3]| {
            let ends = [Some(at(b, p)), Some(at(b, q))];
            let joins = |e: &EdgeId| {
                let on = edge::vertices(b, *e, None).unwrap();
                ends.iter().all(|v| on.contains(v))
            };
            b.edges().ids().find(joins).unwrap()
        };
        let edges: Vec<_> = picks.iter().map(|&(p, q, _)| edge_of(&b, p, q)).collect();
        let grid = at(&b, [10., 10., 0.]);
        vertex::set_tolerance(&mut b, grid, 2. * tol, false, false).unwrap();
        let near = GridEnd {
            grid,
            at: at(&b, ORIGIN),
            near: true,
        };
        let sections: Vec<_> = picks.iter().map(|p| p.2).collect();
        let sizes = vec![1.; picks.len()];
        let mut session = FilletSession::new(&mut k, &mut b).unwrap();
        session
            .prepare_per_edge_constant_radius(&mut k, &edges, &sizes, &sections, 1, 1.)
            .unwrap();
        let ids: Vec<_> = session
            .executive
            .solvers
            .iter()
            .map(|s| match *s {
                FilletObject::Solver(id) => id,
                _ => panic!("{s:?} is not a solver"),
            })
            .collect();
        let inputs: Vec<_> = ids
            .iter()
            .map(|&id| session.rollover_inputs(id).unwrap())
            .collect();
        let ends = session.rounds_ends(&ids).unwrap().unwrap();
        for &id in &ids {
            let base = session.objects.solver_mut(id).unwrap().base_mut();
            base.approx_tol_3d = 10. * tol;
        }
        let solver_of = |e: &EdgeId| {
            let on = |i: &Option<Inputs>| i.as_ref().is_some_and(|i| i.edge == *e);
            ids[inputs.iter().position(on).unwrap()]
        };
        let picked: Vec<_> = edges.iter().map(solver_of).collect();
        edit(&mut session.objects, &picked, grid);
        let before = zones(session.target());
        let result = session.settle_grids(&ids, &inputs, grid_plan(&ends, &[near]).unwrap());
        result.unwrap();
        let state = |e: &EdgeId| {
            let id = solver_of(e);
            let base = session.objects.solver(id).unwrap().base();
            (
                base.approx_tol_3d,
                base.approx_tol_3d,
                base.grid_end.is_some(),
            )
        };
        let states = edges.iter().map(state).collect();
        let zone = vertex::tolerance(session.target(), grid).unwrap();
        let settled = zones(session.target());
        drop(session);
        assert_eq!(before, settled);
        assert_eq!(before, zones(&b));
        Settled { tol, states, zone }
    }

    /// #44: a near grid fits at the part tolerance exactly the rounds that
    /// share its contacts, those connected to it. A disjoint chamfer does
    /// not stop that fit, and a disjoint round keeps its own fit. Control:
    /// without a disjoint pick the connected rounds settle the same way.
    #[test]
    fn a_near_grid_fits_only_the_rounds_sharing_its_contacts() {
        use FilletSurfaceGeneratorType::{Circular, Linear};
        // A and B meet at the origin; C and D meet neither them nor each other.
        let a = (ORIGIN, [10., 0., 0.], Circular);
        let b = (ORIGIN, [0., 10., 0.], Circular);
        let c = ([0., 0., 10.], [10., 0., 10.], Linear);
        let d = ([0., 10., 10.], [10., 10., 10.], Circular);
        let (tol, alone) = settled(&[a, b]);
        let fits = |states: &[(f64, f64, bool)]| states.iter().map(|s| s.0).collect::<Vec<_>>();
        assert_eq!(fits(&alone), [tol, tol]);
        for other in [c, d] {
            let (_, with) = settled(&[a, b, other]);
            assert_eq!(fits(&with), [tol, tol, 10. * tol], "{:?}", other.2);
            assert_eq!(with[..2], alone[..]);
        }
    }

    /// A connected chamfer keeps its original fit.
    #[test]
    fn an_unfitted_near_grid_leaves_its_neighbour_s_trace_budget() {
        use FilletSurfaceGeneratorType::{Circular, Linear};
        let a = (ORIGIN, [10., 0., 0.], Circular);
        let (tol, mixed) = settled(&[a, (ORIGIN, [0., 10., 0.], Linear)]);
        let coarse = 10. * tol;
        assert_eq!(mixed, [(coarse, coarse, true), (coarse, coarse, true)]);
        let (_, rounds) = settled(&[a, (ORIGIN, [0., 10., 0.], Circular)]);
        assert_eq!(rounds, [(tol, tol, true), (tol, tol, true)]);
    }

    /// A finer fit leaves the original topology tolerances intact.
    #[test]
    fn a_near_grid_keeps_its_zones_with_or_without_a_fit() {
        use FilletSurfaceGeneratorType::{Circular, Linear};
        let a = (ORIGIN, [10., 0., 0.], Circular);
        let b = (ORIGIN, [0., 10., 0.], Circular);
        let disjoint = ([0., 0., 10.], [10., 0., 10.], Linear);
        let (tol, rounds, zone) = settled_zone(&[a, b]);
        assert_eq!((rounds[0].0, rounds[1].0, zone), (tol, tol, 2. * tol));
        let (_, with, zone) = settled_zone(&[a, b, disjoint]);
        let fits = (with[0].0, with[1].0, with[2].0);
        assert_eq!((fits, zone), ((tol, tol, 10. * tol), 2. * tol));
        let (_, mixed, zone) = settled_zone(&[a, (ORIGIN, [0., 10., 0.], Linear)]);
        let coarse = 10. * tol;
        assert_eq!((mixed[0].0, mixed[1].0, zone), (coarse, coarse, 2. * tol));
    }

    /// A declined fit leaves the original topology tolerances intact.
    #[test]
    fn a_declined_near_grid_fit_keeps_its_zones_and_its_neighbour_s_budget() {
        use crate::surface::procedural_blend::chamfer::{ChamferDefinition, ChamferSize};
        use FilletSurfaceGeneratorType::{Circular, Linear};
        let a = (ORIGIN, [10., 0., 0.], Circular);
        let b = (ORIGIN, [0., 10., 0.], Circular);
        let disjoint = ([0., 0., 10.], [10., 0., 10.], Linear);
        let size = ChamferSize::Distances([1.; 2]);
        let chamfer = ChamferDefinition::new(size, std::f64::consts::FRAC_PI_2).unwrap();
        let (tol, declined, zone) = settled_with(&[a, b, disjoint], |objects, picked| {
            objects.solver_mut(picked[1]).unwrap().base_mut().chamfer = Some(chamfer);
        });
        let (coarse, apart) = ((10. * tol, 10. * tol, true), (10. * tol, 10. * tol, false));
        assert_eq!((declined, zone), (vec![coarse, coarse, apart], 2. * tol));
        let (_, unset, zone) = settled_with(&[a, b], |objects, picked| {
            objects
                .solver_mut(picked[1])
                .unwrap()
                .base_mut()
                .approx_tol_3d = f64::NAN;
        });
        assert_eq!(
            (unset[0], unset[1].2, zone),
            ((tol, tol, true), true, 2. * tol)
        );
        assert!(unset[1].0.is_nan() && unset[1].1.is_nan());
        let (_, fine, zone) = settled_with(&[a, b, disjoint], |objects, picked| {
            for &id in &picked[..2] {
                objects.solver_mut(id).unwrap().base_mut().approx_tol_3d = tol;
            }
        });
        let fitted = vec![(tol, tol, true), (tol, tol, true), apart];
        assert_eq!((fine, zone), (fitted, 2. * tol));
    }

    /// A grid step that fails changes no round's fit, grid mark or trace
    /// budget, and no zone: a round between two grids is refused
    /// ([`grid_end_of`]), and so is a neighbour of the near grid's round
    /// whose solver the session no longer holds, which the fit skips and
    /// whose read-back would fail only after the round beside it is
    /// fitted. Control: with that solver back, the grid fits and marks
    /// both rounds and refines its zone.
    #[test]
    fn a_failed_grid_step_changes_no_fit_mark_or_zone() {
        use crate::topology::vertex;
        let mut k = Kernel::default();
        let (mut b, e, grid, far, tol) = loose_grid(&mut k, 0.);
        let at_grid = vertex::edges(&b, grid, None).unwrap();
        let beside = at_grid.into_iter().find(|&x| x != e).unwrap();
        let mut session = FilletSession::new(&mut k, &mut b).unwrap();
        let circular = [FilletSurfaceGeneratorType::Circular; 2];
        session
            .prepare_per_edge_constant_radius(&mut k, &[e, beside], &[1.; 2], &circular, 1, 1.)
            .unwrap();
        let ids: Vec<_> = session
            .executive
            .solvers
            .iter()
            .map(|s| match *s {
                FilletObject::Solver(id) => id,
                _ => panic!("{s:?} is not a solver"),
            })
            .collect();
        let inputs: Vec<_> = ids
            .iter()
            .map(|&id| session.rollover_inputs(id).unwrap())
            .collect();
        let ends = session.rounds_ends(&ids).unwrap().unwrap();
        for &id in &ids {
            let base = session.objects.solver_mut(id).unwrap().base_mut();
            base.approx_tol_3d = 10. * tol;
        }
        let solver_of = |e: EdgeId| {
            let on = |i: &Option<Inputs>| i.as_ref().is_some_and(|i| i.edge == e);
            ids[inputs.iter().position(on).unwrap()]
        };
        let (round, lost) = (solver_of(e), solver_of(beside));
        let state = |s: &FilletSession<'_>, id: FilletSolverId| {
            let base = s.objects.solver(id).unwrap().base();
            (base.approx_tol_3d, base.grid_end)
        };
        let before = (state(&session, round), state(&session, lost));
        let zones_before = zones(session.target());
        let near = near_grid(grid);
        let other = GridEnd {
            grid: far,
            at: far,
            near: false,
        };
        let err = grid_plan(&ends, &[near, other]).unwrap_err();
        let refused = BlendFailure::Solver(SolverFailure::TangentRolloverUnhandled);
        assert_eq!(err.blend_failure(), Some(&refused));
        assert_eq!((state(&session, round), state(&session, lost)), before);
        assert_eq!(zones(session.target()), zones_before);
        let slot = session.objects.solvers[lost.0 as usize].take();
        let err = session
            .settle_grids(&ids, &inputs, grid_plan(&ends, &[near]).unwrap())
            .unwrap_err();
        let SolidError::InvalidInput { reason, .. } = &err else {
            panic!("{err:?}");
        };
        assert!(reason.contains("not live"), "{reason}");
        assert_eq!(state(&session, round), before.0);
        assert_eq!(zones(session.target()), zones_before);
        session.objects.solvers[lost.0 as usize] = slot;
        session
            .settle_grids(&ids, &inputs, grid_plan(&ends, &[near]).unwrap())
            .unwrap();
        let fitted = ((tol, Some(grid)), (tol, Some(grid)));
        assert_eq!((state(&session, round), state(&session, lost)), fitted);
        assert_eq!(vertex::tolerance(session.target(), grid).unwrap(), 2. * tol);
    }

    /// Every edge's zone, then every vertex's zone, of a body.
    type Zones = (Vec<(EdgeId, f64)>, Vec<(VertexId, f64)>);

    /// Every edge's and every vertex's zone of `b`.
    fn zones(b: &Brep) -> Zones {
        use crate::topology::vertex;
        (
            b.edges()
                .ids()
                .map(|e| (e, edge::tolerance(b, e).unwrap()))
                .collect(),
            b.vertices()
                .ids()
                .map(|v| (v, vertex::tolerance(b, v).unwrap()))
                .collect(),
        )
    }

    /// A 10 mm box, its first edge `e` from `grid` to `far`, with `e` and `grid` at
    /// twice the part tolerance `T` and `grid` moved `grid_gap` times `T` along x.
    fn loose_grid(k: &mut Kernel, grid_gap: f64) -> (Brep, EdgeId, VertexId, VertexId, f64) {
        use crate::primitive::api_primitives::create_box;
        use crate::topology::vertex;
        let mut b = create_box(k, Vec3::ZERO, 10., 10., 10.).unwrap();
        let e = b.edges().ids().next().unwrap();
        let (Some(grid), Some(far)) = edge::start_end_vertices(&b, e).unwrap() else {
            panic!("box edge without ends");
        };
        let tol = b.tolerance();
        edge::set_tolerance(&mut b, e, 2. * tol, false, false).unwrap();
        vertex::set_tolerance(&mut b, grid, 2. * tol, false, false).unwrap();
        b.vertex_mut(grid).unwrap().point += Vec3::X * (grid_gap * tol);
        (b, e, grid, far, tol)
    }

    /// The near grid at `grid` of a round starting there.
    fn near_grid(grid: VertexId) -> GridEnd {
        GridEnd {
            grid,
            at: grid,
            near: true,
        }
    }

    /// The edge of box `b` with no vertex on a face of `e`: a round there leaves `e`,
    /// its ends and the edges at them as they are.
    fn across(b: &Brep, e: EdgeId) -> EdgeId {
        let near: Vec<VertexId> = edge::faces(b, e, None)
            .unwrap()
            .into_iter()
            .flat_map(|f| face_vertices(b, f).unwrap())
            .collect();
        b.edges()
            .ids()
            .find(|&o| {
                edge::vertices(b, o, None)
                    .unwrap()
                    .into_iter()
                    .flatten()
                    .all(|v| !near.contains(&v))
            })
            .unwrap()
    }

    /// A session on `b` with a round of radius 1 prepared on `e`, and its solver.
    fn round_on<'b>(
        k: &mut Kernel,
        b: &'b mut Brep,
        e: EdgeId,
    ) -> (FilletSession<'b>, FilletSolverId) {
        let mut session = FilletSession::new(k, b).unwrap();
        session
            .prepare_constant_radius_edges(k, &[e], 1., 1, 1, 1.)
            .unwrap();
        let id = session
            .executive
            .solvers
            .iter()
            .find_map(|o| match o {
                FilletObject::Solver(id) => Some(*id),
                _ => None,
            })
            .unwrap();
        (session, id)
    }

    /// An edge of the round's first face other than its own, and the face across it.
    fn far_edge(target: &Brep, inputs: &Inputs) -> (EdgeId, FaceId) {
        let face = inputs.faces[0];
        let e = face_p4::edges(target, face, None, false, None)
            .unwrap()
            .into_iter()
            .find(|&e| e != inputs.edge)
            .unwrap();
        let beyond = edge::faces(target, e, None)
            .unwrap()
            .into_iter()
            .find(|&f| f != face)
            .unwrap();
        (e, beyond)
    }

    /// The round's first side wholly off its face at its edge's ends and middle, with
    /// `candidate` its one way to roll.
    fn first_side_off(target: &Brep, inputs: &Inputs, candidate: Rollover) -> Sides {
        let curve = edge::evaluation_curve(target, inputs.edge)
            .unwrap()
            .unwrap();
        let ivl = edge::interval(target, inputs.edge).unwrap();
        Sides {
            curve,
            ts: vec![ivl.min(), ivl.evaluate(0.5), ivl.max()],
            candidates: [vec![candidate], Vec::new()],
            wholly_off: [true, false],
            onto_edge_only: false,
            onto: [false, false],
        }
    }

    /// No side at a tangent grid, and the one ordinary trial errs (its face beyond is
    /// gone): nothing rolls, no grid is recorded and the solver gets no Join, so the
    /// round is left unrolled for the refusal after its trace. Control: with its face
    /// beyond there the trial is made (its sections poll the kernel), and still no grid.
    #[test]
    fn a_failed_ordinary_trial_does_not_select_the_grid_construction() {
        use crate::kernel::CancelToken;
        let mut k = Kernel::default();
        let mut b = crate::primitive::api_primitives::create_box(&mut k, Vec3::ZERO, 10., 10., 10.)
            .unwrap();
        let e = b.edges().ids().next().unwrap();
        let (mut session, id) = round_on(&mut k, &mut b, e);
        let inputs = session.rollover_inputs(id).unwrap().unwrap();
        let objects = &mut session.objects;
        let target = &mut *objects.target;
        let (far, beyond) = far_edge(target, &inputs);
        let solver = objects
            .solvers
            .get_mut(id.0 as usize)
            .and_then(Option::as_mut)
            .unwrap();
        let rolled_before = solver.base().rolled_faces;
        for (face, errs) in [(FaceId::from_index(u32::MAX), true), (beyond, false)] {
            let token = CancelToken::after_polls(u64::MAX);
            k.cancel = Some(token.clone());
            let candidate = Rollover {
                edge: far,
                face,
                opposite_normals: false,
                prismatic_beyond: false,
                onto_edge: false,
            };
            let sides = first_side_off(target, &inputs, candidate);
            let mut grids = Vec::new();
            let rolled = rollovers_of(&k, target, solver, &inputs, &sides, &[], &mut grids);
            if errs {
                assert_eq!(rolled.unwrap(), [None, None]);
            } else {
                assert!(
                    token.polls().unwrap() > 0,
                    "the ordinary trial was not made"
                );
                rolled.unwrap();
            }
            assert!(grids.is_empty());
            assert!(solver.base().grid_join.is_none());
            assert_eq!(solver.base().rolled_faces, rolled_before);
        }
    }

    /// A side at a tangent grid whose Join moves selects the grid's construction alone:
    /// the ordinary candidate, whose trial solves sections (the control above), is not
    /// tried (the kernel is never polled), the grid's trial (its face beyond gone)
    /// fails, and nothing is rolled, recorded or joined. Control: a grid whose Join
    /// stays is recorded and the ordinary trial is made.
    #[test]
    fn a_grid_whose_join_moves_selects_the_grid_construction_without_ordinary_trials() {
        use crate::kernel::CancelToken;
        use crate::topology::EdgeuseId;
        let mut k = Kernel::default();
        let mut b = crate::primitive::api_primitives::create_box(&mut k, Vec3::ZERO, 10., 10., 10.)
            .unwrap();
        let e = b.edges().ids().next().unwrap();
        let (mut session, id) = round_on(&mut k, &mut b, e);
        let inputs = session.rollover_inputs(id).unwrap().unwrap();
        let objects = &mut session.objects;
        let target = &mut *objects.target;
        let (far, beyond) = far_edge(target, &inputs);
        let (Some(at), Some(grid)) = edge::start_end_vertices(target, inputs.edge).unwrap() else {
            panic!("round edge without ends");
        };
        let solver = objects
            .solvers
            .get_mut(id.0 as usize)
            .and_then(Option::as_mut)
            .unwrap();
        let candidate = Rollover {
            edge: far,
            face: beyond,
            opposite_normals: false,
            prismatic_beyond: false,
            onto_edge: false,
        };
        let sides = first_side_off(target, &inputs, candidate);
        for moves in [true, false] {
            let token = CancelToken::after_polls(u64::MAX);
            k.cancel = Some(token.clone());
            let side = GridSide {
                rail: 0,
                rollover: Rollover {
                    face: FaceId::from_index(u32::MAX),
                    ..candidate
                },
                end: GridEnd {
                    grid,
                    at,
                    near: true,
                },
                join: GridJoin {
                    grid,
                    shared: false,
                    retained: None,
                    from: EdgeuseId::from_index(0),
                    to: EdgeuseId::from_index(1),
                },
                old_join_last: true,
                moves,
            };
            let mut grids = Vec::new();
            let rolled = rollovers_of(&k, target, solver, &inputs, &sides, &[side], &mut grids);
            assert!(solver.base().grid_join.is_none());
            if moves {
                assert_eq!(rolled.unwrap(), [None, None]);
                assert_eq!(token.polls(), Some(0), "an ordinary trial was made");
                assert!(grids.is_empty());
            } else {
                rolled.unwrap();
                assert!(
                    token.polls().unwrap() > 0,
                    "the ordinary trial was not made"
                );
                assert_eq!(grids.len(), 1);
            }
        }
    }

    /// A side whose Join stays is recorded beside a moving side whose trial carries,
    /// whichever comes first (a carried side first used to return before the staying
    /// one was seen, so its near grid kept its loose zones). Either order: the moving
    /// side alone rolls and takes the Join, the solver keeps its rolled faces, each side
    /// is recorded once, the staying one first, and the staying grid's zones are refined
    /// downstream, then given back on the drop. Control: the moving side alone carries,
    /// with its record and Join, and refines no zone.
    #[test]
    fn a_staying_grid_side_is_recorded_beside_a_carried_moving_one_in_either_order() {
        use crate::topology::{vertex, EdgeuseId};
        for (order, staying_first) in [
            ("alone", None),
            ("moving first", Some(false)),
            ("staying first", Some(true)),
        ] {
            let mut k = Kernel::default();
            let (mut b, e, grid, other, tol) = loose_grid(&mut k, 0.);
            let before = zones(&b);
            let round = across(&b, e);
            let (mut session, id) = round_on(&mut k, &mut b, round);
            let inputs = session.rollover_inputs(id).unwrap().unwrap();
            let objects = &mut session.objects;
            let target = &mut *objects.target;
            let solver = objects
                .solvers
                .get_mut(id.0 as usize)
                .and_then(Option::as_mut)
                .unwrap();
            let rolled_before = solver.base().rolled_faces;
            // the round's first rail onto its own face: its sections carry there
            let own = Rollover {
                edge: far_edge(target, &inputs).0,
                face: inputs.faces[0],
                opposite_normals: false,
                prismatic_beyond: false,
                onto_edge: false,
            };
            let sides = first_side_off(target, &inputs, own);
            let moving = GridSide {
                rail: 0,
                rollover: own,
                end: GridEnd {
                    near: false,
                    ..near_grid(other)
                },
                join: GridJoin {
                    grid: other,
                    shared: false,
                    retained: None,
                    from: EdgeuseId::from_index(0),
                    to: EdgeuseId::from_index(1),
                },
                old_join_last: true,
                moves: true,
            };
            // its face beyond is gone: a trial of it would not carry
            let staying = GridSide {
                rollover: Rollover {
                    face: FaceId::from_index(u32::MAX),
                    ..own
                },
                end: near_grid(grid),
                moves: false,
                ..moving
            };
            let at_grid = match staying_first {
                None => vec![moving],
                Some(false) => vec![moving, staying],
                Some(true) => vec![staying, moving],
            };
            let mut grids = Vec::new();
            let rolled = rollovers_of(&k, target, solver, &inputs, &sides, &at_grid, &mut grids);
            assert_eq!(rolled.unwrap(), [Some(own), None], "{order}");
            let join = |j: GridJoin| (j.grid, j.from, j.to);
            let joined = solver.base().grid_join.map(join);
            assert_eq!(joined, Some(join(moving.join)), "{order}");
            assert_eq!(solver.base().rolled_faces, rolled_before, "{order}");
            let record = |g: &GridEnd| (g.grid, g.at, g.near);
            let kept: Vec<_> = grids.iter().map(record).collect();
            let both = [record(&staying.end), record(&moving.end)];
            let paired = staying_first.is_some();
            let expected = if paired { &both[..] } else { &both[1..] };
            assert_eq!(kept, expected, "{order}");
            let zone = 2. * tol;
            let target = session.target();
            assert_eq!(edge::tolerance(target, e).unwrap(), zone, "{order}");
            assert_eq!(vertex::tolerance(target, grid).unwrap(), zone, "{order}");
            drop(session);
            assert_eq!(zones(&b), before, "{order}");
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
            [1e-5; 2]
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
                [0.1; 2],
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
                [EFF_ZERO; 2],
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

    fn grid_join(grid: VertexId, shared: bool, retained: Option<f64>) -> GridJoin {
        GridJoin {
            grid,
            shared,
            retained,
            from: crate::topology::EdgeuseId::from_index(0),
            to: crate::topology::EdgeuseId::from_index(1),
        }
    }

    /// `grid_sides`'s proof that the vertex survives beside the rail: behind the grid only,
    /// with a gap that has a sign and lies within the part tolerance, and both seams' sign
    /// change within the smaller of the vertex zone and two parts.
    #[test]
    fn only_a_proved_retained_vertex_carries_its_zone() {
        let part = 1e-6;
        let ask = |distance: f64, behind: bool, zone: f64, proved: bool| {
            let mut asked = None;
            let got = retained_zone(distance, part, behind, zone, |radius| {
                asked = Some(radius);
                Ok(proved)
            });
            (got.unwrap(), asked)
        };
        assert_eq!(ask(5e-7, true, 4e-6, true), (Some(4e-6), Some(2. * part)));
        assert_eq!(ask(-5e-7, true, 1.5e-6, true), (Some(1.5e-6), Some(1.5e-6)));
        // a seam without the sign change
        assert_eq!(ask(5e-7, true, 4e-6, false), (None, Some(2. * part)));
        // the vertex cut off ahead of the grid, a gap past the part, a gap with no sign
        for (distance, behind) in [
            (5e-7, false),
            (2e-6, true),
            (EFF_ZERO / 2., true),
            (0., true),
        ] {
            assert_eq!(ask(distance, behind, 4e-6, true), (None, None));
        }
        let failed = retained_zone(5e-7, part, true, 4e-6, |_| Err(defect("seam", SM_ERR)));
        assert!(failed.is_err());
    }

    /// A straight seam from its grid at its parameter `ends.0` with the offset gap
    /// `(|p - grid| - contact) / 10`: whether its contact is proved within `radius`
    /// ([`sign_change_within`], as `contact_within` asks), and the zone the grid's vertex then
    /// carries ([`retained_zone`] given half `radius` as the part, so it asks `radius`, and a
    /// zone of twice it), as `grid_sides`'s `seams` composes them.
    fn straight_contact(
        k: &Kernel,
        seam: &Curve,
        ends: (f64, f64),
        radius: f64,
        contact: f64,
    ) -> (bool, Option<f64>) {
        let grid = seam.evaluate_point(k, ends.0).unwrap();
        let distance = -0.1 * contact;
        let within = |radius: f64| {
            sign_change_within(k, seam, ends, grid, radius, |p: Point3| {
                Ok(Some(0.1 * (p.distance(grid) - contact)))
            })
        };
        let proved = within(radius).unwrap();
        let retained = retained_zone(distance, radius / 2., true, 2. * radius, within).unwrap();
        (proved, retained)
    }

    /// A quadratic over 0..3 with double knots at 1 and 2: its middle piece the uniform line
    /// from (0, 0, 0) to (2, 0, 0), its outer pieces standing still at those knots. Trimmed to
    /// 1..2, from either end the speed is read on the seam's own piece, so a contact a quarter
    /// from the grid is proved within a half and the vertex carries its zone; one three
    /// quarters away is not, and carries none.
    #[test]
    fn a_trimmed_seam_s_speed_is_read_on_its_own_side_of_a_knot() {
        use crate::nurbs::crv_basic::Curve as NlCurve;
        use crate::nurbs::math::{CPoint, NOW};

        let k = Kernel::default();
        let pw = [
            (0., -1., 0.),
            (0., 0., 0.),
            (0., 0., 0.),
            (1., 0., 0.),
            (2., 0., 0.),
            (2., 0., 0.),
            (2., 1., 0.),
        ]
        .map(|(x, y, z)| CPoint::new(x, y, z, NOW))
        .to_vec();
        let knots = vec![0., 0., 0., 1., 1., 2., 2., 3., 3., 3.];
        let nl = NlCurve::new(pw, 2, knots).unwrap();
        let seam = Curve::from(crate::nurbs::b_spline_curve::BSplineCurve::from_nurb(
            nl, 3, false,
        ));
        for (from, to) in [(1., 2.), (2., 1.)] {
            let along = if from < to { 1. } else { -1. };
            // the piece behind the grid stands still there; the seam's own runs at 2
            let behind = seam.evaluate(&k, from, 1, along < 0., false).unwrap()[1];
            let ahead = derivatives_ahead(&k, &seam, from, 1, along).unwrap()[1];
            assert!(behind.length() < 1e-12, "{from}: {behind:?}");
            assert!((ahead.length() - 2.).abs() < 1e-12, "{from}: {ahead:?}");
            let at = |contact| straight_contact(&k, &seam, (from, to), 0.5, contact);
            assert_eq!(at(0.25), (true, Some(1.)), "{from}");
            assert_eq!(at(0.75), (false, None), "{from}");
        }
    }

    /// On a straight, uniformly parameterised seam the step lands on the radius itself, which
    /// no rounded bound proves inside, so the gap is read just short of it: a contact half the
    /// radius from the grid is still proved from either end, and one past the radius is not.
    #[test]
    fn a_straight_seam_proves_a_contact_inside_the_radius_from_either_end() {
        use crate::curve::line::Line;

        let k = Kernel::default();
        let (start, end) = (Point3::new(1., 2., 3.), Point3::new(1., 6., 3.));
        let seam = Curve::from(Line::create_line_segment(3, start, end, None).unwrap());
        for ends in [(0., 1.), (1., 0.)] {
            let at = |contact| straight_contact(&k, &seam, ends, 1., contact);
            assert_eq!(at(0.5), (true, Some(2.)), "{ends:?}");
            assert_eq!(at(1.5), (false, None), "{ends:?}");
        }
    }

    /// A straight seam whose end at the grid lies half the radius off the grid's vertex, at
    /// x = 0.5, running away from it along x, with the gap `x - root`. A root at a quarter,
    /// between the vertex and the seam's end, is on no point of the seam: the gap at the
    /// vertex has the other sign, but the seam's own end has the far end's, so no contact is
    /// proved. A root at three quarters, on the seam inside the radius, is proved. From either
    /// end of the seam's parameter.
    #[test]
    fn an_off_vertex_seam_end_brackets_only_a_contact_on_the_seam() {
        use crate::curve::line::Line;

        let k = Kernel::default();
        let (near, far) = (Point3::new(0.5, 0., 0.), Point3::new(4., 0., 0.));
        for (ends, (start, end)) in [((0., 1.), (near, far)), ((1., 0.), (far, near))] {
            let seam = Curve::from(Line::create_line_segment(3, start, end, None).unwrap());
            let proved = |root: f64| {
                sign_change_within(&k, &seam, ends, Point3::ZERO, 1., |p: Point3| {
                    Ok(Some(p.x - root))
                })
                .unwrap()
            };
            assert!(!proved(0.25), "{ends:?}");
            assert!(proved(0.75), "{ends:?}");
        }
    }

    /// The seam `x(t) = 3 (t - 1.5 t^2 + t^3)` over 0..2, one cubic Bézier, and a contact
    /// radius of 3: the speed at the grid puts the radius at t = 1, where the seam is at 1.5,
    /// and the chord scales the step to t = 2, at 12. The gap is read where the arc is proved
    /// inside the radius, just short of it, so a gap changing sign at 4.5 proves nothing from
    /// either end and the vertex carries no zone; one changing sign at 2.25 is still proved.
    #[test]
    fn a_probe_past_the_contact_radius_proves_no_contact() {
        use crate::nurbs::crv_basic::Curve as NlCurve;
        use crate::nurbs::math::{CPoint, NOW};

        let k = Kernel::default();
        let radius = 3.;
        for reverse in [false, true] {
            let mut pw = [0., 2., -2., 12.]
                .map(|x| CPoint::new(x, 0., 0., NOW))
                .to_vec();
            if reverse {
                pw.reverse();
            }
            let ends = if reverse { (2., 0.) } else { (0., 2.) };
            let nl = NlCurve::new(pw, 3, vec![0., 0., 0., 0., 2., 2., 2., 2.]).unwrap();
            let seam = Curve::from(crate::nurbs::b_spline_curve::BSplineCurve::from_nurb(
                nl, 3, false,
            ));
            let grid = seam.evaluate_point(&k, ends.0).unwrap();
            // the chord-scaled step's end, four radii out
            let end = seam.evaluate_point(&k, ends.1).unwrap();
            assert!((end.distance(grid) - 12.).abs() < 1e-9, "{reverse}");
            let far = arc_within(&k, &seam, ends, grid, radius).unwrap().unwrap();
            let reach = seam.evaluate_point(&k, far).unwrap().distance(grid);
            assert!(
                reach < radius && reach > 0.99 * radius,
                "{reverse}: {reach}"
            );
            let at = |contact| straight_contact(&k, &seam, ends, radius, contact);
            assert_eq!(at(4.5), (false, None), "{reverse}");
            assert_eq!(at(2.25), (true, Some(6.)), "{reverse}");
        }
    }

    /// The seam is the z axis, the grid the origin, the rail's far pole (0, 0.1, 1): a slope
    /// of about 10.05. A terminal pole across the seam must be within the part of the grid,
    /// and the crossing it bounds within the zone a retained vertex carried, else the part.
    #[test]
    fn only_a_proved_retained_vertex_lets_the_rail_cross_inside_its_zone() {
        let (part, zone) = (1e-3, 1e-2);
        let departs = |end: [f64; 3], join: GridJoin, reverse: bool| {
            let mut h = vec![[end[0], end[1], end[2], 1.], [0., 0.1, 1., 1.]];
            if reverse {
                h.reverse();
            }
            departs_line(
                &[RailPiece {
                    h,
                    err: 0.,
                    depth: 0,
                }],
                Vec3::ZERO,
                Vec3::Z,
                Vec3::new(0., 0.05, 0.5),
                Vec3::ZERO,
                part,
                departure_zones(join, part),
            )
        };
        let on_grid = [0.; 3];
        // crossing 5.5e-4, within the part
        let control = [0., -5e-5, 0.];
        // crossing 5.5e-3, past the part and within the zone
        let in_zone = [0., -5e-4, 0.];
        // the pole 1.5e-3 from the grid, its crossing 2.5e-3
        let far_end = [0., -1e-4, 1.5e-3];
        // the pole within the part, its crossing 1.09e-2
        let far_crossing = [0., -9.9e-4, 0.];
        let at = VertexId::from_index(0);
        for reverse in [false, true] {
            let check = |join: GridJoin, expected: [bool; 5]| {
                let got = [on_grid, control, in_zone, far_end, far_crossing]
                    .map(|end| departs(end, join, reverse));
                assert_eq!(got, expected, "{join:?}, reversed {reverse}");
            };
            check(
                grid_join(at, true, Some(zone)),
                [true, true, true, false, false],
            );
            // a vertex cut off, or shared by a gap within EFF_ZERO, carries no zone
            check(grid_join(at, true, None), [true, true, false, false, false]);
            check(
                grid_join(at, false, None),
                [true, false, false, false, false],
            );
            check(
                grid_join(at, false, Some(zone)),
                [true, false, false, false, false],
            );
            // a zone below the part or not finite keeps the part
            for odd in [1e-4, f64::INFINITY, f64::NAN] {
                check(
                    grid_join(at, true, Some(odd)),
                    [true, true, false, false, false],
                );
            }
        }
    }

    /// A rail ends at a corner of a box's straight seam. Its crossing is bounded by the zone
    /// the Join carries from `grid_sides`, not by the vertex's tolerance on the body when
    /// the rail is checked, grown or cut back since.
    #[test]
    fn grid_departure_takes_the_zone_the_join_carries_not_the_body_s() {
        use crate::curve::curve::CurveKind;
        use crate::primitive::api_primitives::create_box;
        use crate::topology::vertex;
        let mut k = Kernel::default();
        let b = create_box(&mut k, Vec3::ZERO, 10., 10., 10.).unwrap();
        let part = b.tolerance();
        assert!(part > 0. && part < 1e-3, "{part}");
        let face = b.faces().ids().next().unwrap();
        let is_line = |e| {
            let curve = edge::curve(&b, e).unwrap();
            matches!(curve.map(Curve::kind), Some(CurveKind::Line(_)))
        };
        let seam = face_p4::edges(&b, face, None, false, None)
            .unwrap()
            .into_iter()
            .find(|&e| is_line(e))
            .unwrap();
        let orig = edge::faces(&b, seam, None)
            .unwrap()
            .into_iter()
            .find(|&f| f != face)
            .unwrap();
        // the original face's trims as the grid's proof behind the seam reads them
        let mut b = grid_trims(&k, b, orig);
        let (Some(grid), Some(far)) = edge::start_end_vertices(&b, seam).unwrap() else {
            panic!("box edge without ends");
        };
        let at = vertex::point(&b, grid).unwrap();
        let axis = (vertex::point(&b, far).unwrap() - at).unitize().unwrap();
        let surface = crate::topology::face::p2::surface(&b, face)
            .unwrap()
            .unwrap()
            .clone_for_evaluation()
            .unwrap();
        let domain = crate::topology::face::p2::uv_domain(&b, face).unwrap();
        // into the face from the seam: the original face, square to it, lies in the plane
        let centre = Point2::new(
            0.5 * (domain.min.x + domain.max.x),
            0.5 * (domain.min.y + domain.max.y),
        );
        let inward = surface.evaluate_point(&k, centre).unwrap() - at;
        let n = (inward - axis * inward.dot(axis)).unitize().unwrap();
        let curve = edge::curve(&b, seam).unwrap().unwrap().clone();
        let ctx = RailEndCheck {
            rail: seam,
            face,
            orig_face: Some(orig),
            surface: &surface,
            face_domain: &domain,
            domain: &domain,
            curve: &curve,
            lo: 0.,
            hi: 1.,
            surface_tol: part,
            tolerance: part,
            gap: 3. * part,
            seam_split: false,
        };
        let middle = at + n * 0.05 + axis * 0.5;
        let departs = |b: &Brep, across: f64, join: GridJoin| {
            let pole = |q: Point3| [q.x, q.y, q.z, 1.];
            let pieces = [RailPiece {
                h: vec![pole(at + n * across), pole(at + n * 0.1 + axis)],
                err: 0.,
                depth: 0,
            }];
            grid_departure(b, b, &ctx, join, middle, &pieces).unwrap()
        };
        // crossings of about 0.55 and 5.5 parts
        let (control, crossing) = (-0.05 * part, -0.5 * part);
        let carried = |zone: f64| grid_join(grid, true, Some(zone));
        vertex::set_tolerance(&mut b, grid, 10. * part, false, false).unwrap();
        assert!(departs(&b, control, grid_join(grid, true, None)));
        assert!(!departs(&b, crossing, grid_join(grid, true, None)));
        assert!(!departs(&b, crossing, grid_join(grid, false, None)));
        assert!(departs(&b, crossing, carried(10. * part)));
        assert!(!departs(&b, crossing, carried(2. * part)));
        vertex::set_tolerance(&mut b, grid, part, false, false).unwrap();
        assert!(departs(&b, crossing, carried(10. * part)));
        assert!(!departs(&b, crossing, grid_join(grid, true, None)));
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

    /// The plane z = 0, unit scales, over [-10, 10]^2.
    fn floor_plane() -> crate::surface::plane::Plane {
        crate::surface::plane::Plane::new(
            Point3::new(0., 0., 0.),
            Vec3::X,
            Vec3::Y,
            crate::math::Vec2::new(1., 1.),
            &Extent2d::from_bounds(-10., -10., 10., 10.),
        )
    }

    /// The exact straight rail piece from `a` to `b`.
    fn segment(a: Point3, b: Point3) -> RailPiece {
        RailPiece {
            h: vec![[a.x, a.y, a.z, 1.], [b.x, b.y, b.z, 1.]],
            err: 0.,
            depth: 0,
        }
    }

    /// The triangular wall (0, 0), (1, 0), (0, 1) on z = 0, its seam along x from the origin.
    /// A rail standing through the wall at (0.3, 0.6) departs the seam (0.6 across it), which
    /// alone was accepted, but the wall lies on the rail's side of the separating plane y = 0:
    /// refused. The control, a rail on the wall's continuation across the seam, has the wall
    /// behind the plane with only the seam on it: proved.
    #[test]
    fn a_rail_departing_the_seam_through_the_original_wall_is_refused() {
        let wall = floor_plane();
        let tri = [(0., 0.), (1., 0.), (0., 1.)].map(|(u, v)| (Point2::new(u, v), 0.));
        let origin = Point3::new(0., 0., 0.);
        let check = |a: Point3, b: Point3| {
            let middle = (a + b) * 0.5;
            let departs = departs_line(
                &[segment(a, b)],
                origin,
                Vec3::X,
                middle,
                origin,
                0.01,
                [EFF_ZERO; 2],
            );
            let seam = SeamPlane::new(origin, Vec3::X, middle).unwrap();
            (departs, plane_hull_behind_seam(&wall, &tri, &seam, 1e-6))
        };
        let through = check(Point3::new(0.3, 0.6, 0.05), Point3::new(0.3, 0.6, -0.05));
        assert_eq!(through, (true, false));
        let beyond = check(Point3::new(0.2, -0.5, 0.), Point3::new(0.8, -0.3, 0.));
        assert_eq!(beyond, (true, true));
    }

    /// The hull of the wall's trims bounds it, not their box: a triangle whose seam is its
    /// hypotenuse, diagonal in its parameters, is proved behind the seam, while its box's far
    /// corner lies a whole leg's height past it. A wall in the separating plane itself (the
    /// middle straight above the seam) lies on it: within a zone above the rounding, not
    /// within none. No point, a NaN or a zone not finite proves nothing.
    #[test]
    fn the_original_wall_is_bounded_by_the_hull_of_its_trims() {
        let wall = floor_plane();
        let at = |pts: &[(f64, f64)]| -> Vec<(Point2, f64)> {
            pts.iter().map(|&(u, v)| (Point2::new(u, v), 0.)).collect()
        };
        let (corner, along) = (Point3::new(2., 0., 0.), Vec3::new(-1., 1., 0.));
        let hypotenuse = SeamPlane::new(corner, along, Point3::new(2., 2., 0.)).unwrap();
        let tri = at(&[(2., 0.), (0., 2.), (0., 0.)]);
        assert!(plane_hull_behind_seam(&wall, &tri, &hypotenuse, 1e-6));
        let boxed = at(&[(0., 0.), (2., 0.), (2., 2.), (0., 2.)]);
        assert!(!plane_hull_behind_seam(&wall, &boxed, &hypotenuse, 1e-6));
        let (origin, up) = (Point3::new(0., 0., 0.), Point3::new(0.5, 0., 1.));
        let above = SeamPlane::new(origin, Vec3::X, up).unwrap();
        let tri = at(&[(0., 0.), (1., 0.), (0., 1.)]);
        assert!(plane_hull_behind_seam(&wall, &tri, &above, 1e-6));
        assert!(!plane_hull_behind_seam(&wall, &tri, &above, 0.));
        assert!(!plane_hull_behind_seam(&wall, &[], &above, 1e-6));
        let nan = at(&[(0., 0.), (f64::NAN, 0.)]);
        assert!(!plane_hull_behind_seam(&wall, &nan, &above, 1e-6));
        assert!(!plane_hull_behind_seam(&wall, &tri, &above, f64::NAN));
    }

    /// `b` as the grid's proof in [`rail_within_face`] reads it: the copy [`proved_uv_box`]
    /// makes `face`'s missing trims on, else `b` itself (its trims complete).
    fn grid_trims(k: &Kernel, b: Brep, face: FaceId) -> Brep {
        let mut scratch = None;
        proved_uv_box(k, &b, face, &mut scratch).unwrap();
        scratch.unwrap_or(b)
    }

    /// The face of `b` all of whose vertices have coordinate `axis` (0 x, 1 y, 2 z) at `value`.
    fn face_at(b: &Brep, axis: usize, value: f64) -> FaceId {
        b.faces()
            .ids()
            .find(|&f| {
                face_vertices(b, f).unwrap().iter().all(|&v| {
                    let p = crate::topology::vertex::point(b, v).unwrap();
                    ([p.x, p.y, p.z][axis] - value).abs() <= 1e-9
                })
            })
            .unwrap()
    }

    /// A box's top T as the face rolled onto and its front F as the original face, their edge
    /// the seam and the grid at its start, F's trims made as `rail_within_face` makes them
    /// before the grid's proof (`grid_trims`). A rail on T departs the seam with F in the
    /// separating plane (its middle on T), and one above T with F behind it: both proved. A
    /// rail standing through F halfway down departs the seam as well (`departs_line` alone
    /// accepted it), but F lies on its side: refused, so F takes the usual clearance checks
    /// in `rail_within_face`, which refuse the original face. A curved support, a cylinder's
    /// side bowing onto the rail's side of the plane through its seam line, is never proved.
    #[test]
    fn a_grid_departure_holds_the_original_face_behind_the_seam() {
        use crate::primitive::api_primitives::{create_box, create_cylinder};
        use crate::topology::face::p2 as fp2;
        let mut k = Kernel::default();
        let b = create_box(&mut k, Vec3::ZERO, 10., 10., 10.).unwrap();
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for f in b.faces().ids().collect::<Vec<_>>() {
            for v in face_vertices(&b, f).unwrap() {
                let p = crate::topology::vertex::point(&b, v).unwrap();
                for (i, c) in [p.x, p.y, p.z].into_iter().enumerate() {
                    lo[i] = lo[i].min(c);
                    hi[i] = hi[i].max(c);
                }
            }
        }
        let (top, front) = (face_at(&b, 2, hi[2]), face_at(&b, 1, lo[1]));
        let seam = face_p4::edges(&b, top, None, false, None)
            .unwrap()
            .into_iter()
            .find(|&e| edge::faces(&b, e, None).unwrap().contains(&front))
            .unwrap();
        let grid = edge::start_end_vertices(&b, seam).unwrap().0.unwrap();
        let uses = edge::edgeuses(&b, seam, None, None).unwrap();
        let b = grid_trims(&k, b, front);
        let tol = b.tolerance();
        let margin = tol + edge::tolerance(&b, seam).unwrap();
        let surface = fp2::surface(&b, top).unwrap().unwrap();
        let domain = fp2::uv_domain(&b, top).unwrap();
        let curve = edge::curve(&b, seam).unwrap().unwrap();
        let crate::curve::curve::CurveKind::Line(line) = curve.kind() else {
            panic!("a box's edge is a line");
        };
        let ctx = RailEndCheck {
            rail: seam,
            face: top,
            orig_face: Some(front),
            surface,
            face_domain: &domain,
            domain: &domain,
            curve,
            lo: 0.,
            hi: 1.,
            surface_tol: tol,
            tolerance: tol,
            gap: 3. * tol,
            seam_split: false,
        };
        let join = GridJoin {
            grid,
            shared: false,
            retained: None,
            from: uses[0],
            to: uses[1],
        };
        let corner = crate::topology::vertex::point(&b, grid).unwrap();
        let (x, y, z) = (lo[0], lo[1], hi[2]);
        let (w, d, h) = (hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]);
        // (whether `departs_line` alone accepts the rail, whether the grid's proof does)
        let proofs = |a: Point3, c: Point3| {
            let middle = (a + c) * 0.5;
            let pieces = [segment(a, c)];
            let alone = departs_line(
                &pieces,
                line.line_point(),
                line.line_vector(),
                middle,
                corner,
                margin,
                [EFF_ZERO; 2],
            );
            let proved = grid_departure(&b, &b, &ctx, join, middle, &pieces).unwrap();
            (alone, proved)
        };
        let on_top = proofs(
            Point3::new(x + 0.2 * w, y + 0.1 * d, z),
            Point3::new(x + 0.8 * w, y + 0.4 * d, z),
        );
        assert_eq!(on_top, (true, true));
        let above = proofs(
            Point3::new(x + 0.2 * w, y + 0.1 * d, z + 0.1 * h),
            Point3::new(x + 0.8 * w, y + 0.4 * d, z + 0.1 * h),
        );
        assert_eq!(above, (true, true));
        let through = proofs(
            Point3::new(x + 0.5 * w, y + 0.1 * d, z - 0.5 * h),
            Point3::new(x + 0.5 * w, y - 0.1 * d, z - 0.5 * h),
        );
        assert_eq!(through, (true, false));
        let cylinder = create_cylinder(&mut k, Point3::new(0., 0., 0.), 5., 10.).unwrap();
        let side = cylinder
            .faces()
            .ids()
            .find(|&f| {
                matches!(
                    fp2::surface(&cylinder, f).unwrap().unwrap().kind(),
                    SurfaceKind::Cone(_)
                )
            })
            .unwrap();
        let (on_seam, off_seam) = (Point3::new(5., 0., 0.), Point3::new(5., 1., 5.));
        let bowing = SeamPlane::new(on_seam, Vec3::Z, off_seam).unwrap();
        assert!(!support_behind_seam(&cylinder, side, &bowing, cylinder.tolerance()).unwrap());
    }

    /// The exact unit-weight rail through `points`, a segment between each two.
    fn polyline(points: &[Point3]) -> Vec<RailPiece> {
        points.windows(2).map(|p| segment(p[0], p[1])).collect()
    }

    /// The box of `a_grid_departure_holds_the_original_face_behind_the_seam`, F's trims made:
    /// its top T the face rolled onto, its front F the original face, their edge the seam with
    /// the grid at its start. `along` runs down the seam from the grid, `inward` into T square
    /// to it; `margin` is the fit (the part's tolerance) and the seam's tolerance.
    struct TopSeam {
        b: Brep,
        top: FaceId,
        front: FaceId,
        seam: EdgeId,
        grid: VertexId,
        corner: Point3,
        along: Vec3,
        inward: Vec3,
        margin: f64,
    }

    fn top_seam() -> TopSeam {
        use crate::primitive::api_primitives::create_box;
        use crate::topology::vertex;
        let mut k = Kernel::default();
        let b = create_box(&mut k, Vec3::ZERO, 10., 10., 10.).unwrap();
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for v in b.vertices().ids() {
            let p = vertex::point(&b, v).unwrap();
            for (i, c) in [p.x, p.y, p.z].into_iter().enumerate() {
                lo[i] = lo[i].min(c);
                hi[i] = hi[i].max(c);
            }
        }
        let (top, front) = (face_at(&b, 2, hi[2]), face_at(&b, 1, lo[1]));
        let seam = face_p4::edges(&b, top, None, false, None)
            .unwrap()
            .into_iter()
            .find(|&e| edge::faces(&b, e, None).unwrap().contains(&front))
            .unwrap();
        let (Some(grid), Some(far)) = edge::start_end_vertices(&b, seam).unwrap() else {
            panic!("a box's edge has two ends");
        };
        let b = grid_trims(&k, b, front);
        let corner = vertex::point(&b, grid).unwrap();
        let run = vertex::point(&b, far).unwrap() - corner;
        let margin = b.tolerance() + edge::tolerance(&b, seam).unwrap();
        TopSeam {
            b,
            top,
            front,
            seam,
            grid,
            corner,
            along: run * (1. / run.length()),
            inward: Vec3::Y,
            margin,
        }
    }

    /// (whether [`departs_line`] alone accepts the rail through `rail`, whether
    /// [`grid_departure`] does) on `s`, the plane through `middle`, the join `shared` or not.
    fn top_departs(s: &TopSeam, shared: bool, rail: &[Point3], middle: Point3) -> (bool, bool) {
        top_departs_pieces(s, shared, &polyline(rail), middle)
    }

    /// [`top_departs`] for the rail of `pieces`.
    fn top_departs_pieces(
        s: &TopSeam,
        shared: bool,
        pieces: &[RailPiece],
        middle: Point3,
    ) -> (bool, bool) {
        top_departs_on(s, &s.b, &s.b, shared, None, pieces, middle)
    }

    /// [`top_departs_pieces`] with [`grid_departure`] reading the seam and the zones on `live`
    /// and F's trims on `trims`, the join carrying the zone `retained` (`GridJoin::retained`).
    fn top_departs_on(
        s: &TopSeam,
        live: &Brep,
        trims: &Brep,
        shared: bool,
        retained: Option<f64>,
        pieces: &[RailPiece],
        middle: Point3,
    ) -> (bool, bool) {
        use crate::topology::face::p2 as fp2;
        let tol = s.b.tolerance();
        let surface = fp2::surface(&s.b, s.top).unwrap().unwrap();
        let domain = fp2::uv_domain(&s.b, s.top).unwrap();
        let curve = edge::curve(&s.b, s.seam).unwrap().unwrap();
        let crate::curve::curve::CurveKind::Line(line) = curve.kind() else {
            panic!("a box's edge is a line");
        };
        let ctx = RailEndCheck {
            rail: s.seam,
            face: s.top,
            orig_face: Some(s.front),
            surface,
            face_domain: &domain,
            domain: &domain,
            curve,
            lo: 0.,
            hi: 1.,
            surface_tol: tol,
            tolerance: tol,
            gap: 3. * tol,
            seam_split: false,
        };
        let uses = edge::edgeuses(&s.b, s.seam, None, None).unwrap();
        let join = GridJoin {
            grid: s.grid,
            shared,
            retained,
            from: uses[0],
            to: uses[1],
        };
        let zones = departure_zones(join, tol);
        let (origin, axis) = (line.line_point(), line.line_vector());
        let alone = departs_line(pieces, origin, axis, middle, s.corner, s.margin, zones);
        let proved = grid_departure(live, trims, &ctx, join, middle, pieces).unwrap();
        (alone, proved)
    }

    /// Review item 19, control (the near miss is not a defect): the only one the proof admits
    /// is the contact's own approach. A leg on T from the grid, 8 mm down the seam and out to
    /// four margins, is within the margin of the plane for its first 2 mm, as any contact
    /// approaching at that angle is. It departs, F in the plane, from a contact on the grid (a
    /// shared join) or half a margin inside T (either join), run either way. A bound on that
    /// arc, such as the margin and the zone, would refuse every sharper approach.
    #[test]
    fn a_sharp_contact_s_approach_within_the_margin_departs() {
        let s = top_seam();
        let at = |run: f64, off: f64| s.corner + s.along * run + s.inward * off;
        let far = at(8., 4. * s.margin);
        let check = |shared: bool, points: [Point3; 2]| {
            top_departs(&s, shared, &points, (points[0] + points[1]) * 0.5)
        };
        // 1 mm from the grid the leg is half a margin from the plane
        let plane = SeamPlane::new(s.corner, s.along, at(4., 2. * s.margin)).unwrap();
        let near = at(1., 0.5 * s.margin);
        assert!(plane.distance(near) < s.margin);
        assert!(near.distance(s.corner) > s.margin + s.b.tolerance());
        assert_eq!(check(true, [s.corner, far]), (true, true));
        assert_eq!(check(true, [far, s.corner]), (true, true));
        let inside = at(0., 0.5 * s.margin);
        for shared in [false, true] {
            assert_eq!(check(shared, [inside, far]), (true, true));
            assert_eq!(check(shared, [far, inside]), (true, true));
        }
    }

    /// Review item 19, failure side: a near miss that is not the contact's approach is
    /// refused, by the proof alone and through the caller, for either join: the rail back
    /// within the margin at its far end 8 mm down the seam (a second contact), a pole within
    /// it between two pieces 4 mm down, and a far end within it with no contact at the grid.
    /// The control leaves the same contact square to the seam. [`rail_within_face`] then takes
    /// F's usual clearance, which never passes the original face.
    #[test]
    fn a_near_miss_away_from_the_contact_s_approach_is_refused() {
        let s = top_seam();
        let at = |run: f64, off: f64| s.corner + s.along * run + s.inward * off;
        let (contact, middle, close) = (at(0., 0.5 * s.margin), at(4., 2.), 0.5 * s.margin);
        let check =
            |points: &[Point3]| [false, true].map(|shared| top_departs(&s, shared, points, middle));
        assert_eq!(check(&[contact, at(4., 2.), at(8., 2.)]), [(true, true); 2]);
        let refused = [(false, false); 2];
        assert_eq!(check(&[contact, at(4., 2.), at(8., close)]), refused);
        assert_eq!(check(&[contact, at(4., close), at(8., 2.)]), refused);
        assert_eq!(check(&[at(0., 2.), at(4., 2.), at(8., close)]), refused);
    }

    /// The grid's proof reads F's trims where [`rail_within_face`] has them made. `create_box`
    /// makes every face's trims, so F's are cleared (`clear_uv_trim_curves`, as faces made
    /// from trimming curves are left): the proof refuses there a rail on T it proves on the box
    /// as built and on the copy [`proved_uv_box`] makes them on (the controls); the body
    /// itself, the caller's target, is left without them.
    #[test]
    fn the_grid_proof_reads_the_trims_made_on_the_scratch_copy() {
        use crate::primitive::api_primitives::create_box;
        use crate::topology::trimming_tools::{clear_uv_trim_curves, face_uv_curves_present};
        let s = top_seam();
        let at = |run: f64, off: f64| s.corner + s.along * run + s.inward * off;
        let (rail, middle) = ([at(0., 0.5 * s.margin), at(4., 2.), at(8., 2.)], at(4., 2.));
        assert_eq!(top_departs(&s, false, &rail, middle), (true, true));
        let mut k = Kernel::default();
        let mut built = create_box(&mut k, Vec3::ZERO, 10., 10., 10.).unwrap();
        assert_eq!(face_at(&built, 1, s.corner.y), s.front);
        assert!(face_uv_curves_present(&built, s.front).unwrap());
        clear_uv_trim_curves(&mut built, s.front).unwrap();
        let target = TopSeam { b: built, ..s };
        assert!(!face_uv_curves_present(&target.b, target.front).unwrap());
        assert_eq!(top_departs(&target, false, &rail, middle), (true, false));
        let mut scratch = None;
        proved_uv_box(&k, &target.b, target.front, &mut scratch).unwrap();
        assert!(!face_uv_curves_present(&target.b, target.front).unwrap());
        let made = TopSeam {
            b: scratch.unwrap(),
            ..target
        };
        assert!(face_uv_curves_present(&made.b, made.front).unwrap());
        assert_eq!(top_departs(&made, false, &rail, middle), (true, true));
    }

    /// The grid's proof reads the seam and every zone on the live body, and only F's trims
    /// on the copy [`proved_uv_box`] makes them on. F's trims cleared, a contact half a
    /// margin into T is proved and one 4 margins down the seam refused (the control). A zone
    /// raised on the copy only, as making a trim can raise it, admits neither, whether the
    /// seam's or another of F's edges': read as the live body, that copy admitted both. The
    /// live seam raised, the copy made before admits the far contact: the live zone is the
    /// bound in use. The caller's body gains no trim and no zone.
    #[test]
    fn the_grid_proof_reads_its_zones_on_the_live_body_not_the_scratch_copy() {
        use crate::primitive::api_primitives::create_box;
        use crate::topology::trimming_tools::{clear_uv_trim_curves, face_uv_curves_present};
        let s = top_seam();
        let at = |run: f64, off: f64| s.corner + s.along * run + s.inward * off;
        let (m, middle) = (s.margin, at(4., 2.));
        let near = [at(0., 0.5 * m), middle, at(8., 2.)];
        let far = [at(4. * m, 0.5 * m), middle, at(8., 2.)];
        let proved = |live: &Brep, trims: &Brep, rail: &[Point3]| {
            top_departs_on(&s, live, trims, false, None, &polyline(rail), middle).1
        };
        let mut k = Kernel::default();
        let mut live = create_box(&mut k, Vec3::ZERO, 10., 10., 10.).unwrap();
        assert_eq!(face_at(&live, 1, s.corner.y), s.front);
        clear_uv_trim_curves(&mut live, s.front).unwrap();
        let before = zones(&live);
        let copy_of = |live: &Brep| {
            let mut scratch = None;
            proved_uv_box(&k, live, s.front, &mut scratch).unwrap();
            scratch.unwrap()
        };
        let raise = |mut b: Brep, e: EdgeId| {
            edge::set_tolerance(&mut b, e, 8. * m, false, false).unwrap();
            b
        };
        let other = face_p4::edges(&live, s.front, None, false, None)
            .unwrap()
            .into_iter()
            .find(|&e| e != s.seam)
            .unwrap();
        let copy = copy_of(&live);
        assert_eq!(zones(&copy), before);
        assert!(proved(&live, &copy, &near));
        assert!(!proved(&live, &copy, &far));
        let (seam, side) = (raise(copy_of(&live), s.seam), raise(copy_of(&live), other));
        assert!(proved(&seam, &seam, &far));
        assert!(proved(&side, &side, &near));
        for raised in [&seam, &side] {
            assert!(!proved(&live, raised, &near));
            assert!(!proved(&live, raised, &far));
        }
        assert!(!face_uv_curves_present(&live, s.front).unwrap());
        assert_eq!(zones(&live), before);
        edge::set_tolerance(&mut live, s.seam, 8. * m, false, false).unwrap();
        assert!(proved(&live, &copy, &far));
    }

    /// Departure must compare the scratch trims with the live body.
    /// A larger edge or vertex zone on the copy does not belong to it.
    #[test]
    fn scratch_trims_cannot_borrow_a_larger_zone_than_the_live_body() {
        use crate::primitive::api_primitives::create_box;
        use crate::topology::trimming_tools::{clear_uv_trim_curves, face_uv_curves_present};
        let s = top_seam();
        let at = |run: f64, off: f64| s.corner + s.along * run + s.inward * off;
        let (rail, middle) = ([at(0., 0.5 * s.margin), at(4., 2.), at(8., 2.)], at(4., 2.));
        let clear = [segment(at(1., 2.), at(8., 2.))];
        let gap = 3. * s.b.tolerance();
        let mut k = Kernel::default();
        let mut built = create_box(&mut k, Vec3::ZERO, 10., 10., 10.).unwrap();
        assert_eq!(face_at(&built, 1, s.corner.y), s.front);
        clear_uv_trim_curves(&mut built, s.front).unwrap();
        // (whether F's box is proved, whether the copy keeps F's trims, the grid's proofs on
        // the copy, whether the clearance over F's box, or F's domain, proves `clear`)
        let run = |raise_edge: bool, raise_vertex: bool| {
            let mut scratch = None;
            proved_uv_box(&k, &built, s.front, &mut scratch).unwrap();
            let mut copy = scratch.unwrap();
            if raise_edge {
                let far = face_p4::edges(&copy, s.front, None, false, None)
                    .unwrap()
                    .into_iter()
                    .find(|&e| e != s.seam)
                    .unwrap();
                let t = copy.edge(far).unwrap().tolerance;
                copy.edge_mut(far).unwrap().tolerance = 2. * t + 1e-6;
            }
            if raise_vertex {
                use crate::topology::vertex;
                let t = vertex::tolerance(&copy, s.grid).unwrap();
                vertex::set_tolerance(&mut copy, s.grid, 2. * t + 1e-6, true, false).unwrap();
            }
            let mut scratch = Some(copy);
            let bound = proved_uv_box(&k, &built, s.front, &mut scratch).unwrap();
            let trims = scratch.unwrap();
            let kept = face_uv_curves_present(&trims, s.front).unwrap();
            let grid = top_departs_on(&s, &built, &trims, false, None, &polyline(&rail), middle);
            let cleared =
                rail_clear_of_within(&k, &built, s.front, bound.as_ref(), &clear, gap).unwrap();
            (bound.is_some(), kept, grid, cleared)
        };
        assert_eq!(run(false, false), (true, true, (true, true), true));
        assert_eq!(run(true, false), (false, true, (true, false), true));
        assert_eq!(run(false, true), (false, true, (true, false), true));
    }

    /// Review item 19 against an original wall tilted toward the terminal leg: a sharp leg on
    /// the floor beyond the seam (along x), within the margin 0.01 of the plane for its first
    /// 0.2, departs. The wall upright over the seam lies in the plane and is held, and so is
    /// one leaning away; one leaning 1e-3 toward the leg is refused, wherever the leg runs.
    #[test]
    fn a_wall_tilted_toward_the_terminal_leg_is_refused() {
        let origin = Point3::new(0., 0., 0.);
        let (end, middle) = (Point3::new(0.8, 0.04, 0.), Point3::new(0.4, 0.02, 0.));
        let leg = [segment(origin, end)];
        let departs = departs_line(&leg, origin, Vec3::X, middle, origin, 0.01, [EFF_ZERO; 2]);
        assert!(departs);
        let seam = SeamPlane::new(origin, Vec3::X, middle).unwrap();
        let tri = [(0., 0.), (1., 0.), (0., 1.)].map(|(u, v)| (Point2::new(u, v), 0.));
        let held = |lean: f64| {
            let wall = crate::surface::plane::Plane::new(
                origin,
                Vec3::X,
                Vec3::new(0., crate::math::det::sin(lean), crate::math::det::cos(lean)),
                crate::math::Vec2::new(1., 1.),
                &Extent2d::from_bounds(-10., -10., 10., 10.),
            );
            plane_hull_behind_seam(&wall, &tri, &seam, 1e-6)
        };
        assert!(held(0.));
        assert!(held(-0.5));
        assert!(!held(1e-3));
    }

    /// Review item 21, control: [`departs_line`] reads each pole once, after the caller has
    /// made the pieces, so no budget bounds it, and one would refuse an exact proof by count
    /// alone. A rail of [`RAIL_PIECES`] + 1 unit pieces leaving the grid square to the seam
    /// departs; one more piece back within the margin is still read, and refused.
    #[test]
    fn the_departure_does_not_depend_on_the_piece_count() {
        let mut points = vec![Point3::new(0., 0., 0.)];
        let mut y = 0.;
        for _ in 0..=RAIL_PIECES {
            y += 1.;
            points.push(Point3::new(0., y, 0.));
        }
        let departs = |points: &[Point3]| {
            let (pieces, o, middle) = (polyline(points), Vec3::ZERO, Point3::new(0., 1., 0.));
            departs_line(&pieces, o, Vec3::Z, middle, o, 0.1, [EFF_ZERO; 2])
        };
        assert_eq!(points.len(), RAIL_PIECES + 2);
        assert!(departs(&points));
        points.push(Point3::new(0., 0.05, y));
        assert!(!departs(&points));
    }

    /// The exact rail piece with unit weights on `poles`.
    fn bezier(poles: &[Point3]) -> RailPiece {
        RailPiece {
            h: poles.iter().map(|p| [p.x, p.y, p.z, 1.]).collect(),
            err: 0.,
            depth: 0,
        }
    }

    /// The review's counterexample: T = 1e-6, the seam on x, the grid at the origin, the
    /// plane through the rail's middle (1, 2.5T, 0) is y = 0. The quadratic rail (0, 0, 0),
    /// (1, 3T, 8), (2, 4T, -16) departs (a shared contact, its other poles past the margin
    /// 2T), and the wall (0, 0, 0), (10, 0, 0), (0, 0.4T, 1) lies within the zone T in front
    /// of the plane: both old bounds hold. At t = 1/27 the rail is on the wall, 0.55 from the
    /// grid: refused. Controls, the same shallow rail: the wall leaning 0.4T away (held by the
    /// plane's enclosure) and leaning 0.1T toward it, the rail beyond the wall's own plane
    /// (held by that plane turned about the seam).
    #[test]
    fn a_shallow_approach_through_a_wall_leaning_into_the_zone_is_refused() {
        let t = 1e-6;
        let o = Point3::new(0., 0., 0.);
        let rail = [bezier(&[
            o,
            Point3::new(1., 3. * t, 8.),
            Point3::new(2., 4. * t, -16.),
        ])];
        let middle = Point3::new(1., 2.5 * t, 0.);
        assert!(departs_line(&rail, o, Vec3::X, middle, o, 2. * t, [t; 2]));
        let s = 1. / 27.;
        let (x, y, z) = (2. * s, t * (6. * s - 2. * s * s), 16. * s - 32. * s * s);
        assert!((y - 0.4 * t * z).abs() < 1e-18, "on the wall's plane");
        assert!(x / 10. + z < 1. && (x * x + z * z).sqrt() > 0.5);
        let seam = SeamPlane::new(o, Vec3::X, middle).unwrap();
        let tri = [(0., 0.), (10., 0.), (0., 1.)].map(|(u, v)| (Point2::new(u, v), 0.));
        // (whether the old bound holds the wall, whether the rail meets it only at the grid)
        let held = |lean: f64| {
            let wall = crate::surface::plane::Plane::new(
                o,
                Vec3::X,
                Vec3::new(0., lean * t, 1.),
                crate::math::Vec2::new(1., 1.),
                &Extent2d::from_bounds(-10., -10., 10., 10.),
            );
            let old = plane_hull_behind_seam(&wall, &tri, &seam, t);
            (
                old,
                wall_meets_only_at_grid(&wall, &tri, &seam, t, &rail, o, [t; 2]),
            )
        };
        assert_eq!(held(0.4), (true, false));
        assert_eq!(held(-0.4), (true, true));
        assert_eq!(held(0.1), (true, true));
    }

    /// The counterexample on the box, through the caller: a middle T/20 below T per unit
    /// inward (T the part's tolerance) turns the plane through the seam so that F leans T/2
    /// into its front, within the zone. A quadratic leg from the grid dips through F, mm down
    /// it, its other poles past the margin: [`departs_line`] alone accepts it at a shared join,
    /// [`grid_departure`] refuses it at either. Controls, which the turned plane's enclosure
    /// is too shallow to hold and F's own plane holds: a straight leg on T from the grid
    /// (shared), and from half a margin inside T (either join).
    #[test]
    fn a_leg_through_the_original_wall_in_the_zone_is_refused() {
        let s = top_seam();
        let (tol, m) = (s.b.tolerance(), s.margin);
        let (lean, down) = (tol / 20., Vec3::new(0., 0., -1.));
        let at =
            |run: f64, off: f64, deep: f64| s.corner + s.along * run + s.inward * off + down * deep;
        let middle = at(4., 1., lean);
        let (a, b, deep) = (0.1 * m, 5. * m, 3. * m / lean);
        let poles = [s.corner, at(1., -a, deep), at(2., b, -deep)];
        // 1/26 along, the leg is on F (y = 0, x and z in the box's [0, 10]), mm from the grid
        let u = 2. * a / (2. * a + b);
        let w = [(1. - u) * (1. - u), 2. * u * (1. - u), u * u];
        let on = poles[0] * w[0] + poles[1] * w[1] + poles[2] * w[2];
        assert!(on.y.abs() < 1e-3 * m && on.distance(s.corner) > 1.);
        assert!((0. ..=10.).contains(&on.x) && (0. ..=10.).contains(&on.z));
        let check = |pieces: &[RailPiece]| {
            [false, true].map(|shared| top_departs_pieces(&s, shared, pieces, middle))
        };
        assert_eq!(check(&[bezier(&poles)]), [(false, false), (true, false)]);
        let far = at(8., 4. * m, 0.);
        assert_eq!(check(&polyline(&[s.corner, far]))[1], (true, true));
        assert_eq!(
            check(&polyline(&[at(0., 0.5 * m, 0.), far])),
            [(true, true); 2]
        );
    }

    /// The retained exit beside the wall check: a Join at a vertex `grid_sides` proved retained
    /// lets the crossing, and with it the rail's points on F, reach that vertex's zone
    /// ([`departure_zones`], [`wall_meets_only_at_grid`]), and no farther. Failure: the leg of
    /// [`a_leg_through_the_original_wall_in_the_zone_is_refused`], on F over 1 mm from the
    /// grid, is still refused at a zone of ten parts, which [`departs_line`] alone accepts.
    /// Controls: the straight legs on T it proves, from the grid and half a margin inside T.
    #[test]
    fn a_retained_join_s_zone_does_not_admit_a_leg_through_the_original_wall() {
        let s = top_seam();
        let (tol, m) = (s.b.tolerance(), s.margin);
        let (lean, down) = (tol / 20., Vec3::new(0., 0., -1.));
        let at =
            |run: f64, off: f64, deep: f64| s.corner + s.along * run + s.inward * off + down * deep;
        let middle = at(4., 1., lean);
        let (a, b, deep) = (0.1 * m, 5. * m, 3. * m / lean);
        let retained = Some(10. * tol);
        let check =
            |pieces: &[RailPiece]| top_departs_on(&s, &s.b, &s.b, true, retained, pieces, middle);
        let dip = [bezier(&[s.corner, at(1., -a, deep), at(2., b, -deep)])];
        assert_eq!(check(&dip), (true, false));
        let far = at(8., 4. * m, 0.);
        assert_eq!(check(&polyline(&[s.corner, far])), (true, true));
        assert_eq!(check(&polyline(&[at(0., 0.5 * m, 0.), far])), (true, true));
    }

    /// The crossing is inside the vertex zone in both cases. The
    /// second rail goes more than a part away from the seam before
    /// reaching the plane. A shared vertex cannot cover that excursion.
    #[test]
    fn a_retained_crossing_must_stay_beside_the_seam() {
        let s = top_seam();
        let t = s.b.tolerance();
        let middle = s.corner + s.inward;
        let start = s.corner - s.inward * (0.25 * t);
        let check = |deep| {
            let end = s.corner + s.inward * (4. * t) - Vec3::Z * (deep * t);
            top_departs_on(
                &s,
                &s.b,
                &s.b,
                true,
                Some(4. * t),
                &[segment(start, end)],
                middle,
            )
        };
        assert_eq!(check(0.), (true, true));
        assert_eq!(check(20.), (true, false));
    }

    #[test]
    fn a_retained_rail_inside_the_walls_enclosure_must_stay_at_the_seam() {
        let s = top_seam();
        let t = s.b.tolerance();
        // The wall leans into the terminal leg. Its far trim puts
        // the near end inside the wall's reach but in front of the
        // separating plane.
        let middle = s.corner + s.inward - Vec3::Z * (t / 20.);
        let start = s.corner + s.inward * (0.1 * t) - Vec3::Z * (1.5 * t);
        let end = s.corner + s.inward * (4. * t);
        let check = top_departs_on(
            &s,
            &s.b,
            &s.b,
            true,
            Some(4. * t),
            &[segment(start, end)],
            middle,
        );
        assert_eq!(check, (true, false));
    }

    /// A pseudo rail edge from `a` to `b` whose end at `a` its Join's solve `placed` at the grid.
    fn pseudo_rail(k: &Kernel, a: Point3, b: Point3, placed: bool) -> (FilletBrep, EdgeId) {
        use crate::blend::fillet_geom::p1::FilletVertex;
        use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
        use crate::topology::{Edgeuse, Vertexuse, VertexuseOwner};
        let mut fb = FilletBrep::new();
        let ends = [(a, placed), (b, false)].map(|(p, at_grid)| {
            let v = fb.brep_mut().add_vertex(p).unwrap();
            let mut record = FilletVertex::new(k, None);
            record.placed_at_grid = at_grid;
            fb.insert_fillet_vertex(v, record);
            v
        });
        let e = fb.brep_mut().add_edge(ends[0], ends[1]).unwrap();
        let mut uses = Vec::new();
        for (at, orientation) in [(ends[0], OrientType::Same), (ends[1], OrientType::Opposite)] {
            let brep = fb.brep_mut();
            let vertexuse = Vertexuse {
                vertex: Some(at),
                ..Vertexuse::default()
            };
            let vu = brep.add_vertexuse_record(vertexuse).unwrap();
            brep.vertex_mut(at).unwrap().vertexuses.push(vu);
            let edgeuse = Edgeuse {
                edge: Some(e),
                vertexuse: Some(vu),
                orientation,
                ..Edgeuse::default()
            };
            let eu = brep.add_edgeuse_record(edgeuse).unwrap();
            brep.vertexuse_mut(vu).unwrap().owner = VertexuseOwner::Edgeuse(Some(eu));
            uses.push(eu);
        }
        fb.brep_mut().edge_mut(e).unwrap().edgeuses = uses;
        (fb, e)
    }

    /// The departure proof takes the Join as solved. A rail whose terminal pole lies a quarter
    /// of the part's tolerance behind the seam's plane at the grid, then departs. The Join is
    /// predicted shared in both cases. Failure: its solve did not place it at the grid
    /// (contacts outside the zone), so `rail_within_face`'s join is not shared and the proof
    /// refuses. The prediction alone accepted it. Control: placed at the grid, it is proved.
    #[test]
    fn the_grid_departure_takes_the_join_as_solved_not_as_predicted() {
        let s = top_seam();
        let tol = s.b.tolerance();
        let at = |run: f64, off: f64| s.corner + s.along * run + s.inward * off;
        let rail = [at(0., -0.25 * tol), at(1., 2.), at(8., 2.)];
        let uses = edge::edgeuses(&s.b, s.seam, None, None).unwrap();
        let predicted = GridJoin {
            grid: s.grid,
            shared: true,
            retained: None,
            from: uses[0],
            to: uses[1],
        };
        let k = Kernel::default();
        for placed in [false, true] {
            let (fb, e) = pseudo_rail(&k, rail[0], rail[2], placed);
            let join = solved_join(&fb, e, predicted).unwrap();
            assert_eq!(join.shared, placed);
            assert_eq!((join.grid, join.from, join.to), (s.grid, uses[0], uses[1]));
            let got = top_departs(&s, join.shared, &rail, at(4., 2.));
            assert_eq!(got, (placed, placed), "placed at the grid: {placed}");
        }
        assert_eq!(top_departs(&s, true, &rail, at(4., 2.)), (true, true));
    }
}
