//! SolidCraft's mesher: each face of a schema 4 record ([`brep::Brep`]) triangulated in its own
//! parameters, with every edge sampled once so neighbouring faces share their boundary points
//! exactly, handed over as a [`TessPlan`] for the CPU or GPU evaluator. A boundary node's
//! parameters on each face come from that face's exact pcurve of the edge, at the node's curve
//! parameter: nothing is projected, and a seam's two sides are its two pcurves.
//!
//! Per face:
//! 1. a cheaper layout where the face suits one: planar faces whose boundary runs along their
//!    parameter box, and curved ones, take a structured grid zipped to the edge nodes; a
//!    four-cornered face whose sides are not parameter lines (mitred fillet strips, cross hole
//!    walls) a Coons blend of its four sides; a trimmed face the patches of its cuts or the
//!    iso-line grid cut along its motorcycle traces;
//! 2. otherwise, the general method for every face: constrained Delaunay in the face's (u, v),
//!    with interior seeds and Ruppert refinement, every node then evaluated on the exact
//!    surface (and refined where a triangle sags off it);
//! 3. a face even that refuses because its loops cross in (u, v) (a cusp, a sliver whose sides
//!    sag across each other) is still a defect upstream, in the record's pcurves or seams, and is
//!    named in the plan's stats ([`PlanStats::lenient`], with why it was refused) so it is
//!    reported and fixed there; it is filled leniently in (u, v) (the sides crossing one already
//!    kept are left out, see [`Lenient`]) so the display has no hole. A face that refuses even
//!    that (its loops do not close in (u, v), or wind round a seam or pole) is left out of the
//!    plan with no triangles and named in [`PlanStats::unmeshed`], and the rest of the body is
//!    meshed; there is no other mesher to fall back to. A face whose pcurves do not lie on its edges is an error naming the face and
//!    the edge, as is a body none of whose faces can be planned.

// SolidCraft's mesher, moved here as it is (RFC 0003, item 1.1) so it stays the same text as its
// history. Its slice indexing is checked access, and a panic in planning is not caught (planning
// returns its failures as errors); the rest of solidcore's lints come in the next step of the item.
#![allow(
    clippy::neg_cmp_op_on_partial_ord,
    clippy::type_complexity,
    clippy::single_match_else,
    clippy::items_after_statements,
    clippy::redundant_closure_for_method_calls,
    clippy::doc_markdown,
    clippy::needless_for_each,
    clippy::nonminimal_bool,
    clippy::semicolon_if_nothing_returned,
    clippy::explicit_iter_loop,
    clippy::if_not_else,
    clippy::needless_pass_by_value,
    clippy::cast_lossless,
    clippy::map_unwrap_or
)]
use solidcore::math::det;

mod ball_seeds;
pub(crate) mod cdt;
pub(crate) mod collar;
pub(crate) mod coons;
pub(crate) mod cutgrid;
pub(crate) mod division;
pub(crate) mod edges;
pub(crate) mod grid;
pub(crate) mod guided;
mod knots;
pub(crate) mod motorcycle;
pub(crate) mod pieces;
pub(crate) mod poles;
pub(crate) mod sag;
pub(crate) mod seam;
pub(crate) mod shape;
pub(crate) mod size;
pub(crate) mod surface;
pub(crate) mod tangle;
pub(crate) mod uv;

pub use crate::stats::PlanStats;
pub use crate::stats::RefusedFace;
pub use size::MAX_ANGLE_BOUNDARY;

use crate::vec::VecExt as _;
use std::collections::HashMap;

use solidcore_convert as kernel;

use crate::{FacePlan, TessPlan};
use solidcore::Vec3;
use solidcore::eval::plan::EvalSurface;
use solidcore_record::brep::{self, Curve, Loop, Shell};

use crate::tolerance::ToleranceRules;
use crate::{Result, TessError};

/// The three of a triangle's corners (or sides) read from number `k` on, wrapping round.
pub(crate) fn rot3<T>(mut a: [T; 3], k: usize) -> [T; 3] {
    a.rotate_left(k % 3);
    a
}

/// Component `d` of a parameter pair. `d` is 0 or 1 by construction everywhere it is passed; any
/// other direction reads as NaN, so no comparison on it holds and nothing is planned from it.
pub(crate) fn comp(p: &[f64; 2], d: usize) -> f64 {
    p.get(d).copied().unwrap_or(f64::NAN)
}

/// Whether [`plan_face`] may leave out of its constrained Delaunay the boundary sides that cross
/// a side already kept, and not hold the triangles to every side: the last resort for a face
/// that crosses itself in (u, v) (a cusp, a sliver whose sides sag across each other), so the
/// display has no hole. Its points stay in (u, v), so a curved face is still drawn on its
/// surface. Such a face is named in [`PlanStats::lenient`]: its pcurves or seams are wrong.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lenient {
    No,
    Yes,
}

/// Curved faces from which their sizes are worked out on the worker pool.
const PARALLEL_SIZES: usize = 8;
/// Curved faces from which faces are planned on the worker pool (measured on the oracle
/// parts: two curved faces plan faster serially, four break even, six run twice as fast).
const PARALLEL_FACES: usize = 4;
/// Intersection curves (a Newton solve per point), or edges of any kind, from which edges are
/// sampled on the worker pool.
const PARALLEL_CURVES: usize = 2;
const PARALLEL_EDGES: usize = 256;

/// Most lines a curved face's grid gets in one direction: a turn's worth for each of the many
/// turns a coil's or a thread's wall winds (the grid as a whole stays within
/// [`grid::MAX_FACE_GRID`]).
const MAX_LINES: usize = 8192;
/// The smallest angle the triangles of a flat face with no size keep, where its boundary
/// allows. Its boundary nodes alone make slivers (a disc's rim fanned to one node); at 15 degrees
/// the p99 aspect of such faces is below 2.6 for about a quarter more triangles (10 degrees
/// leaves it above 3, 20 adds a third), measured on the bake-off corpus.
const FLAT_MIN_ANGLE_DEG: f64 = 15.0;
/// Most points Ruppert refinement may add to one face, beyond its seeds.
const MAX_REFINE: usize = 20_000;
/// Most points the mesh path's refinement for sag, side length and shape may add to one face,
/// beyond its seeds ([`Purpose::Mesh`]; as many as its lattice may have): past it the face is
/// named in [`PlanStats::unshaped`] ([`crate::ShapeLimit::Points`]).
const MAX_MESH_REFINE: usize = 200_000;

/// What a plan is for: the display's planner ([`plan`]), which takes the cheapest layout that
/// suits each face, or the mesh path ([`crate::mesh()`]), which sends every face to constrained
/// Delaunay with lattice seeds, refinement and shaping, and fills nothing leniently.
#[derive(Clone, Copy)]
pub(crate) enum Purpose<'a> {
    Display,
    Mesh(Shape<'a>),
}

/// The mesh path's rules beside the chord tolerance ([`crate::MeshSpec`]).
#[derive(Clone, Copy)]
pub(crate) struct Shape<'a> {
    /// The smallest angle Ruppert refinement aims for (degrees, in (0, 30]).
    pub(crate) min_angle: f64,
    /// The longest side asked anywhere (mm); `None`: the rules' longest side
    /// ([`size::Rules::max_len`]).
    pub(crate) side: Option<f64>,
    /// The caller's size function, where it gives one.
    pub(crate) size_at: Option<size::SizeAt<'a>>,
    /// Whether the face's shaping may split its boundary sides.
    pub(crate) sides: Sides,
    /// How a face on a plane is meshed ([`crate::PlanarFaces`]).
    pub(crate) planar: Planar,
    /// How a curved face is meshed ([`crate::CurvedFaces`]).
    pub(crate) curved: crate::CurvedFaces,
    /// The points inside the face from the round before ([`Planned::Split`]), its seeds in place
    /// of the lattice's; empty in the first round.
    pub(crate) inside: &'a [[f64; 2]],
}

/// How the mesh path meshes a face that lies on a plane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Planar {
    /// As every face: seeds a side apart, refinement and shaping to the smallest angle.
    Shaped,
    /// As the display does (#24520): any triangulation of a flat face's boundary is exact, so it
    /// takes no size, no interior points and no shaping, and an edge between two flat faces no
    /// node past its ends. A curved neighbour still sets the nodes of the edges it shares.
    Compact,
}

/// Whether the mesh path's shaping of a face may split its boundary sides ([`cdt::mesh`]).
/// Ruppert refinement reaches its angle by splitting the sides a new point would encroach on;
/// a side is an edge's segment, which the faces either side share, so a split is not kept in
/// the face: it is put on the edge, as a node both faces take, and they are planned again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sides {
    /// It may: the sides it splits are returned ([`Planned::Split`]).
    Split,
    /// It may not: its shaping split only sides on no edge (a pole's collapsed side, the line a
    /// seamless face is cut along), which no node can be put on.
    Kept,
    /// It may not: the rounds of splitting ran out ([`MAX_SPLIT_ROUNDS`]); where that leaves
    /// it short, the face is named ([`crate::ShapeLimit::Rounds`]).
    Exhausted,
    /// Optional shaping stopped (recording the given [`crate::ShapeLimit`]), while obstructed
    /// pole-cap rings may still split their pole-adjacent sides to clear the face boundary
    /// ([`ring_off_boundary`], [`ring_on_boundary`]).
    ClearCaps(crate::ShapeLimit),
    /// An incident edge reached the node limit during optional shaping.
    EdgeNodes,
    /// It does not ask to: the face is meshed as its columns ([`Columns::Shared`]).
    Columns,
}

/// Whether the mesh path meshes a face as its columns ([`grid::columns`]): an extruded spline side
/// whose shaped triangles cut across it, as past a bump far narrower than the side is high, where
/// points added inside run out before they follow it (#38082). Columns need the same nodes on the
/// side's two spline edges, and the faces beyond each edge split it for their own shape, so from
/// then on each edge takes the other's nodes too ([`share_columns`]), as every face of it does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Columns {
    /// No: its triangles are its own, shaped.
    Own,
    /// Yes, its two spline edges sharing their nodes.
    Shared,
    /// Its edges could not be given the same nodes (one is at its limit): shaped after all.
    Apart,
}

/// Rounds of putting the boundary sides the mesh path's shaping splits on their edges and
/// planning the faces of those edges again.
const MAX_SPLIT_ROUNDS: usize = 16;

/// Extra rounds after [`MAX_SPLIT_ROUNDS`] reserved strictly for shrinking obstructed pole-cap
/// rings clear of the face boundary ([`ring_off_boundary`], [`ring_on_boundary`]): optional
/// shaping is off during these rounds, so only pole-adjacent edges can still be split.
const MAX_CAP_ROUNDS: usize = 8;

/// From this round on a face starts from the points its last one ended with. Most faces have all
/// their sides by then. One that has not started from its lattice anew each time, so its shaping
/// asked for other sides every round, its neighbours' with them.
const CARRY_FROM: usize = 4;

/// A face planned: its plan, or on the mesh path the boundary sides its shaping split.
pub(crate) enum Planned {
    Face(FacePlan),
    Split(Vec<SplitSide>, Vec<[f64; 2]>),
}

/// A boundary side the mesh path's shaping split: its two end points (the shared edge nodes, in
/// the face's loop order) and the fractions along it, in the triangulation's metric, where it
/// was split.
pub(crate) struct SplitSide {
    from: Vec3,
    to: Vec3,
    at: Vec<f64>,
}

/// Whether a face may ask for the boundary sides under its turned triangles to be halved
/// ([`turned_sides_of`]) instead of being planned, and whether it did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Halving {
    /// It is planned with the sides it has.
    No,
    /// It may ask.
    May,
    /// It asked: the sides are what it returned ([`Planned::Split`]).
    Asked,
}

/// How often a face of the mesh path may ask for its turned sides to be halved. Each halving
/// takes a chord's sag to about a quarter. An edge's chords lie within the tolerance of it, so a
/// facet that is still turned after three passes its side by about a 64th of the tolerance at most.
const MESH_HALVINGS: u8 = 3;

/// The rounds of splitting in which such a face may ask. The last quarter is left for the faces beside
/// it to shape round the new nodes. Half of the rounds was too few: the shaping of a thin rim can take
/// seven of them before the first ask, and the second halving it needs came too late. Pinned by
/// `a_rim_thinner_than_its_chords_sag_has_no_facet_turned_over_on_the_mesh_path`.
const HALVING_ROUNDS: usize = MAX_SPLIT_ROUNDS - MAX_SPLIT_ROUNDS / 4;

/// The height of a turned triangle the mesh path leaves as it is, as a share of the chord
/// tolerance: one this flat is turned by rounding, and a node for it would change a mesh nobody
/// can tell from the one without.
const TURNED_LEAST: f64 = 1e-3;

/// Most rounds of splitting the edge segments where a face's sampled boundary crosses itself:
/// each round inserts curve nodes at the crossing events, shared by every incident face.
const MAX_UNTANGLE: u32 = 16;

/// An error's own words, without its kind's prefix, for a message that names where it happened.
fn detail(e: &TessError) -> std::borrow::Cow<'_, str> {
    match e {
        TessError::Invalid(m) | TessError::Failed(m) | TessError::Internal(m) => {
            std::borrow::Cow::Borrowed(m)
        }
        TessError::TooManyVertices { .. } => std::borrow::Cow::Owned(e.to_string()),
    }
}

fn unsupported(what: impl std::fmt::Display) -> TessError {
    TessError::Failed(format!("not supported yet: tessellation: {what}"))
}

/// The surface kind of a face, for an error that names it.
fn kind(s: &brep::Surface) -> &'static str {
    match s {
        brep::Surface::Plane { .. } | brep::Surface::PlaneThrough { .. } => "plane",
        brep::Surface::Cylinder { .. } => "cylinder",
        brep::Surface::Cone { .. } => "cone",
        brep::Surface::Sphere { .. } => "sphere",
        brep::Surface::BallPatch { .. } => "ball patch",
        brep::Surface::Torus { .. } => "torus",
        brep::Surface::Spline { .. } => "spline",
        brep::Surface::RationalSpline { .. } => "rational spline",
        brep::Surface::PlacedRevolution { .. } => "revolution",
        brep::Surface::Blend { .. } => "blend",
        brep::Surface::Sweep { .. } => "sweep",
    }
}

/// Whether each face's normal is its surface's natural normal, as the shell that uses it says
/// (a face no shell lists keeps its surface's).
fn forward_faces(b: &brep::Brep) -> Vec<bool> {
    let mut forward = vec![true; b.faces.len()];
    for shell in &b.shells {
        if let Shell::Faces { faces, .. } = shell {
            for f in faces {
                if let Some(slot) = forward.get_mut(f.face as usize) {
                    *slot = f.forward;
                }
            }
        }
    }
    forward
}

/// The edges of each face's loops, in loop order.
fn face_edges(f: &brep::Face) -> impl Iterator<Item = &brep::OrientedEdge> {
    f.loops.iter().flat_map(|l| match l {
        Loop::Edges { edges } => edges.as_slice(),
        Loop::Vertex { .. } => &[],
    })
}

/// Plan the display tessellation of `b`, a body of size `size` (its box diagonal), at the
/// tolerance `t` ([`crate::MeshTolerance`]): faces and edges are the record's, in its order.
pub fn plan(b: &brep::Brep, t: &crate::MeshTolerance, size: f64) -> Result<(TessPlan, PlanStats)> {
    let (tol, turn) = t.rules(size);
    plan_at(b, tol, turn, Purpose::Display)
}

/// [`plan`] at the tolerance `finer` for what reaches into the box `within`, and at `t` for the
/// rest of the body: a view close up on a part of a long body needs the finer facets only there
/// (#7961). One plan, closed as [`plan`]'s: every edge is sampled once, for both its faces,
/// wherever the box cuts it.
///
/// Pinned by `a_plan_finer_in_a_box_is_closed_and_coarse_outside_it`.
///
/// # Errors
/// As [`plan`].
pub fn plan_finer_in(b: &brep::Brep, t: &crate::MeshTolerance, size: f64, finer: &crate::MeshTolerance, within: &cad_geom::Aabb3) -> Result<(TessPlan, PlanStats)> {
    let ((tol, turn), (fine, fine_turn)) = (t.rules(size), finer.rules(size));
    let focus = size::Focus { within: *within, tol, turn };
    plan_with_stations(b, fine.min(tol), fine_turn, Some(focus), Purpose::Display, &[])
}

/// What the planner reads of a body before it plans any face, in the record's order: each face's
/// surface (in the evaluator's parameters), target size and boundary loops in (u, v), every
/// edge's shared nodes, and why each face left out is. [`plan_at`] plans the faces from it.
pub(crate) struct Prepared {
    /// The rules every edge was sampled to.
    pub(crate) rules: size::Rules,
    /// Whether each face's normal is its surface's natural normal.
    pub(crate) forward: Vec<bool>,
    /// The faces each edge bounds.
    pub(crate) edge_faces: Vec<Vec<usize>>,
    /// Each face's surface (a plane in the place of a face left out).
    pub(crate) evals: Vec<poles::Face>,
    /// Each face's target side length and its surface's mean speed along u and v.
    pub(crate) sizes: Vec<(f64, [f64; 2])>,
    /// Every edge's shared nodes.
    pub(crate) nodes: Vec<edges::Nodes>,
    /// The edges that bound no face and could not be sampled.
    pub(crate) unsampled_edges: Vec<crate::RefusedEdge>,
    /// The edges kept to the strict rules though their faces are crowded.
    pub(crate) kept_strict: Vec<crate::RefusedEdge>,
    /// The narrow bands' edges whose finer sampling failed ([`keep_narrow_faces_open`]).
    pub(crate) kept_coarse: Vec<crate::RefusedEdge>,
    boundaries: Vec<Boundary>,
    /// How each face's pcurves map to its surface's parameters.
    params: Vec<surface::Params>,
    /// Why each face is left out, where it is.
    pub(crate) why: Vec<Option<TessError>>,
    /// The faces whose boundary still crosses itself, and why.
    pub(crate) tangled: Vec<(usize, String)>,
}

/// Plan the tessellation of `b` with chord tolerance `tol` and, when given, a facet angle no
/// facet may turn more than (where it sags above the angle's floor), for `purpose`. Faces and
/// edges are the record's, in its order.
pub(crate) fn plan_at(
    b: &brep::Brep,
    tol: f64,
    turn: Option<size::Turn>,
    purpose: Purpose<'_>,
) -> Result<(TessPlan, PlanStats)> {
    plan_with_stations(b, tol, turn, None, purpose, &[])
}

fn plan_with_stations(
    b: &brep::Brep,
    tol: f64,
    turn: Option<size::Turn>,
    focus: Option<size::Focus>,
    purpose: Purpose<'_>,
    stations: &[Vec<f64>],
) -> Result<(TessPlan, PlanStats)> {
    let faces = &b.faces;
    let Prepared {
        rules,
        forward,
        edge_faces,
        evals,
        sizes,
        mut nodes,
        unsampled_edges,
        kept_strict,
        kept_coarse,
        mut boundaries,
        params,
        why,
        tangled,
    } = prepare(b, tol, turn, focus, purpose, stations)?;
    let curved = evals
        .iter()
        .filter(|e| !matches!(***e, EvalSurface::Plane { .. }))
        .count();
    // One face for `purpose`: its plan, oriented, with its poles of higher order; or the boundary
    // sides the mesh path's shaping split.
    let plan_one = |fi: usize, purpose: Purpose<'_>, boundaries: &[Boundary], halving: &mut Halving| -> Result<(Planned, PlanStats)> {
        if let Some(Some(e)) = why.get(fi) {
            return Err(e.clone());
        }
        let (Some(face), Some(eval), Some(size), Some(fb)) = (
            faces.get(fi),
            evals.get(fi),
            sizes.get(fi),
            boundaries.get(fi),
        ) else {
            return Err(unsupported(format!("face {fi}: missing")));
        };
        let refused = tangled
            .iter()
            .find(|(f, _)| *f == fi)
            .map(|(_, why)| why.as_str());
        let rim = if chord_seam(purpose, b, face).is_some() {
            uv::domain(eval).period.iter().position(Option::is_some)
        } else {
            None
        };
        let result = plan_or_fill_split(
            fi,
            kind(face.parameters()),
            eval,
            &fb.loops,
            &fb.lines,
            &rules,
            *size,
            fb.reach,
            refused,
            purpose,
            halving,
            rim,
        );
        // A point whose poles the kernel could not tell refuses the face: nothing is taken for
        // its answer. Read before the plan's own error, which may be a later symptom of it.
        if let Some(why) = eval.refusal() {
            return Err(unsupported(format!(
                "face {fi} ({}): {why}",
                kind(&face.surface)
            )));
        }
        let (fp, stats) = match result? {
            (Planned::Face(fp), stats) => (fp, stats),
            split => return Ok(split),
        };
        let fwd = forward.get(fi).copied().unwrap_or(true);
        let mut fp = FacePlan {
            flip: !fwd,
            triangles: if fwd {
                fp.triangles
            } else {
                fp.triangles
                    .into_iter()
                    .map(|[a, b, c]| [a, c, b])
                    .collect()
            },
            ..fp
        };
        // Its poles with no one normal, on the oriented triangles, by the kernel's evaluator
        // ([`crate::pole`]): a node per triangle where the normal turns, then the poles of
        // higher order and the normals they get.
        crate::pole::split_turning(eval.kernel(), &mut fp, fb.reach);
        let (poles, averaged) = crate::pole::plan_poles(fi, eval.kernel(), &fp, fb.reach);
        let mut stats = stats;
        stats.averaged_poles = averaged;
        Ok((Planned::Face(FacePlan { poles, ..fp }), stats))
    };
    // Every face once; on the mesh path, the boundary sides a face's shaping splits are put on
    // their edges as nodes, and every face of those edges is planned again, until none splits
    // one (or the rounds run out, when the faces left keep their sides whole and are named).
    let shape = match purpose {
        Purpose::Mesh(shape) => Some(shape),
        Purpose::Display => None,
    };
    let mut slots: Vec<Option<Result<(FacePlan, PlanStats)>>> =
        faces.iter().map(|_| None).collect();
    // The faces whose shaping split only sides on no edge: planned with their sides whole.
    let mut kept = vec![false; faces.len()];
    let mut cap_kept = vec![false; faces.len()];
    let mut capped = vec![false; faces.len()];
    let mut columns = vec![Columns::Own; faces.len()];
    // How often each face of the mesh path had its turned sides halved.
    let mut halved = vec![0_u8; faces.len()];

    // The points inside each face when its shaping asked for a split, where its next round starts.
    let mut inside: Vec<Vec<[f64; 2]>> = vec![Vec::new(); faces.len()];
    let mut todo: Vec<usize> = (0..faces.len()).collect();
    // After `MAX_SPLIT_ROUNDS`, optional shaping stops, while up to `MAX_CAP_ROUNDS` further
    // rounds remain for clearing obstructed pole-cap rings; one round past that is for faces
    // found to want their columns.
    for round in 0..=MAX_SPLIT_ROUNDS + MAX_CAP_ROUNDS + 1 {
        let whole = round >= MAX_SPLIT_ROUNDS;
        let cap_done = round >= MAX_SPLIT_ROUNDS + MAX_CAP_ROUNDS;
        let last = round > MAX_SPLIT_ROUNDS + MAX_CAP_ROUNDS;
        let caps_only: Vec<bool> = (0..faces.len())
            .map(|fi| {
                whole
                    || capped.get(fi) == Some(&true)
                    || kept.get(fi).copied().unwrap_or(true)
            })
            .collect();
        let done = crate::par::map(
            "face tessellation",
            &todo,
            curved >= PARALLEL_FACES,
            |&fi| {
                let own = columns.get(fi) == Some(&Columns::Own);
                let purpose = match shape {
                    Some(shape) => {
                        let can_clear_cap = !cap_done && !cap_kept.get(fi).copied().unwrap_or(true);
                        let sides = if columns.get(fi) == Some(&Columns::Shared) {
                            Sides::Columns
                        } else if capped.get(fi) == Some(&true) {
                            if can_clear_cap {
                                Sides::ClearCaps(crate::ShapeLimit::EdgeNodes)
                            } else {
                                Sides::EdgeNodes
                            }
                        } else if whole {
                            if can_clear_cap {
                                Sides::ClearCaps(crate::ShapeLimit::Rounds)
                            } else {
                                Sides::Exhausted
                            }
                        } else if kept.get(fi).copied().unwrap_or(true) {
                            if can_clear_cap {
                                Sides::ClearCaps(crate::ShapeLimit::SidesOnNoEdge)
                            } else {
                                Sides::Kept
                            }
                        } else {
                            Sides::Split
                        };
                        Purpose::Mesh(Shape { sides, inside: inside.get(fi).filter(|_| round >= CARRY_FROM).map_or(&[], Vec::as_slice), ..shape })
                    }
                    None => Purpose::Display,
                };
                // A display face halves its turned sides in the first round only. One halving
                // takes the node the chord passed (#33085); a fold left after it is one that more
                // nodes on that side do not mend either, and each further round plans every face of
                // the edges again: on the reporter's ball screw, 17 faces asking round after round
                // took the display plan from 0.28 s to 9 s, against 0.46 s with one round.
                // The mesh path's rounds plan faces again anyway, for their shape. A face whose
                // shaping is done asks up to [`MESH_HALVINGS`] times, in the first [`HALVING_ROUNDS`].
                let may_halve = if shape.is_none() {
                    round == 0
                } else {
                    round < HALVING_ROUNDS
                        && capped.get(fi) == Some(&false)
                        && halved.get(fi).is_some_and(|n| *n < MESH_HALVINGS)
                };
                let mut halving = if may_halve { Halving::May } else { Halving::No };
                let planned = plan_one(fi, purpose, &boundaries, &mut halving)?;
                // Asked of finished triangles only: a side that still splits its edges may yet
                // follow its spline, and one that does keeps them.
                let across = match (&planned.0, evals.get(fi), boundaries.get(fi)) {
                    (Planned::Face(fp), Some(s), Some(fb)) if own && !last && shape.is_some() => {
                        wants_columns(s, fb, fp, rules.tol)
                    }
                    _ => false,
                };
                Ok((planned, across, halving == Halving::Asked))
            },
        );
        // The new nodes of each edge (curve parameters), in edge order.
        let mut split: std::collections::BTreeMap<usize, Vec<f64>> =
            std::collections::BTreeMap::new();
        let mut again: Vec<usize> = Vec::new();
        for (&fi, r) in todo.iter().zip(done) {
            let r = match r {
                Ok(((Planned::Face(fp), s), across, _)) => {
                    if across && let Some(c) = columns.get_mut(fi) {
                        *c = Columns::Shared;
                        if let Some(slot) = inside.get_mut(fi) {
                            slot.clear();
                        }
                        again.push(fi);
                    }
                    Ok((fp, s))
                }
                Ok(((Planned::Split(sides, points), _), _, asked)) => {
                    if let Some(slot) = inside.get_mut(fi) {
                        *slot = points;
                    }
                    let on = faces
                        .get(fi)
                        .map_or_else(Vec::new, |f| on_edges(f, &nodes, &sides));
                    if on.is_empty() {
                        // Asked again over the same boundary, the face would ask for the same sides:
                        // it is planned with them as they are. Turned sides do not end its shaping.
                        if asked {
                            if let Some(n) = halved.get_mut(fi) {
                                *n = MESH_HALVINGS;
                            }
                        } else if caps_only.get(fi).copied().unwrap_or(false) {
                            if let Some(k) = cap_kept.get_mut(fi) {
                                *k = true;
                            }
                        } else if let Some(k) = kept.get_mut(fi) {
                            *k = true;
                        }
                        again.push(fi);
                    } else if asked && let Some(n) = halved.get_mut(fi) {
                        *n += 1;
                    }
                    for (e, t) in on {
                        split.entry(e).or_default().push(t);
                    }
                    continue;
                }
                Err(e) => Err(e),
            };
            if let Some(slot) = slots.get_mut(fi) {
                *slot = Some(r);
            }
        }
        let (mut moved, mut lost): (Vec<usize>, Vec<usize>) = (Vec::new(), Vec::new());
        for (e, ts) in &split {
            let fs = edge_faces.get(*e).map_or(&[][..], Vec::as_slice);
            let before_len = nodes.get(*e).map_or(0, |n| n.points.len());
            let inserted = nodes
                .get_mut(*e)
                .map_or(Ok(true), |n| edges::insert_at(b, *e, n, ts));
            match inserted {
                Ok(true) => {
                    let grew = nodes.get(*e).is_some_and(|n| n.points.len() > before_len);
                    if grew {
                        moved.extend(fs);
                    } else {
                        for &fi in fs {
                            if caps_only.get(fi).copied().unwrap_or(false) {
                                if let Some(k) = cap_kept.get_mut(fi) {
                                    *k = true;
                                }
                            } else if let Some(k) = kept.get_mut(fi) {
                                *k = true;
                            }
                        }
                        again.extend(fs);
                    }
                }
                Ok(false) => {
                    // Shape refinement is optional. Replan both sides against the same,
                    // unchanged boundary, even if another incident edge moves this round.
                    for &fi in fs {
                        if caps_only.get(fi).copied().unwrap_or(false)
                            && let Some(k) = cap_kept.get_mut(fi)
                        {
                            *k = true;
                        }
                        if let Some(limit) = capped.get_mut(fi) {
                            *limit = true;
                        }
                    }
                    again.extend(fs);
                }
                // An edge that cannot take the nodes leaves out the faces it bounds, naming it.
                Err(why) => {
                    for &fi in fs {
                        if let (Some(slot), Some(f)) = (slots.get_mut(fi), faces.get(fi)) {
                            *slot = Some(Err(unsupported(format!(
                                "face {fi} ({}): {}",
                                kind(&f.surface),
                                detail(&why)
                            ))));
                        }
                    }
                    lost.extend(fs);
                }
            }
        }
        moved.sort_unstable();
        moved.dedup();
        // The faces of an edge that has new nodes read their boundary again, and may split once more.
        // Then the sides meshed as columns give each of their edges the other's nodes: one pass for
        // each such side, as a stack of them passes its nodes on from edge to edge.
        let passes = if last {
            0
        } else {
            columns.iter().filter(|c| **c == Columns::Shared).count()
        };
        let mut fresh = moved.clone();
        for pass in 0..=passes {
            for &fi in &fresh {
                if let Some(k) = kept.get_mut(fi) {
                    *k = false;
                }
                if let Some(k) = cap_kept.get_mut(fi) {
                    *k = false;
                }
                let rebuilt = match (faces.get(fi), evals.get(fi), params.get(fi)) {
                    (Some(face), Some(eval), Some(map)) => {
                        boundary(b, fi, face, eval, map, &nodes, &rules, purpose)
                    }
                    _ => Err(unsupported(format!("face {fi}: missing"))),
                };
                match rebuilt {
                    Ok(fb) => {
                        if let Some(slot) = boundaries.get_mut(fi) {
                            *slot = fb;
                        }
                        again.push(fi);
                    }
                    Err(e) => {
                        lost.push(fi);
                        if let Some(slot) = slots.get_mut(fi) {
                            *slot = Some(Err(e));
                        }
                    }
                }
            }
            if pass < passes {
                fresh = share_columns(b, &evals, &edge_faces, &columns, &boundaries, &mut nodes);
            }
            if pass == passes || fresh.is_empty() {
                break;
            }
            moved.extend(&fresh);
        }
        moved.sort_unstable();
        moved.dedup();
        for (fi, c) in columns.iter_mut().enumerate() {
            if passes > 0
                && *c == Columns::Shared
                && evals
                    .get(fi)
                    .zip(boundaries.get(fi))
                    .is_some_and(|(s, fb)| !unmatched_sides(s, fb).is_empty())
            {
                *c = Columns::Apart;
                again.push(fi);
            }
        }
        // The new nodes move chords: where two curves of a face run closer than their chords sag
        // (two arcs leaving a vertex tangentially), a chord from a node put in may cross a chord
        // of the other curve that crossed none before. The faces that moved are untangled as
        // every face was before planning ([`untangle`]), and every face of an edge that takes
        // nodes doing so is planned again; a face that still crosses itself is left out, named.
        if !moved.is_empty() {
            // Left out: faces left out before planning, and faces whose slot holds an error that
            // stands (not planned again this round: an edge that could not take its nodes, a
            // boundary that could not be read). A face planned again is untangled with the rest.
            let mut replanned = vec![false; faces.len()];
            for &fi in &again {
                if let Some(r) = replanned.get_mut(fi) {
                    *r = true;
                }
            }
            for &fi in &lost {
                if let Some(r) = replanned.get_mut(fi) {
                    *r = false;
                }
            }
            let mut left: Vec<Option<TessError>> = (0..faces.len())
                .map(|fi| match slots.get(fi) {
                    Some(Some(Err(e))) if !replanned.get(fi).copied().unwrap_or(false) => {
                        Some(e.clone())
                    }
                    _ => why.get(fi).cloned().flatten(),
                })
                .collect();
            let was: Vec<Option<TessError>> = left.clone();
            // Each edge's nodes before: an edge whose nodes untangling changes (more of them, or
            // one moved onto another edge's, see [`touching_nodes`]) has its faces planned again.
            let before: Vec<Vec<Vec3>> = nodes.iter().map(|n| n.points.clone()).collect();
            let face_boundary = |fi: usize, nodes: &[edges::Nodes]| match (
                faces.get(fi),
                evals.get(fi),
                params.get(fi),
            ) {
                (Some(face), Some(eval), Some(map)) => {
                    boundary(b, fi, face, eval, map, nodes, &rules, purpose)
                }
                _ => Err(unsupported(format!("face {fi}: missing"))),
            };
            let still = untangle(
                b,
                &evals,
                &edge_faces,
                &rules,
                &mut nodes,
                &mut boundaries,
                &face_boundary,
                &mut left,
                Some(&moved),
            )?;
            for (e, n) in nodes.iter().enumerate() {
                if before.get(e).map(Vec::as_slice) != Some(n.points.as_slice()) {
                    // A face left out stays out: its boundary was not built again.
                    for &fi in edge_faces
                        .get(e)
                        .map_or(&[][..], Vec::as_slice)
                        .iter()
                        .filter(|fi| left.get(**fi).is_some_and(Option::is_none))
                    {
                        if let Some(k) = kept.get_mut(fi) {
                            *k = false;
                        }
                        if let Some(k) = cap_kept.get_mut(fi) {
                            *k = false;
                        }
                        again.push(fi);
                    }
                }
            }
            for (fi, (now, before)) in left.into_iter().zip(was).enumerate() {
                if let (Some(e), None) = (now, before) {
                    if let Some(slot) = slots.get_mut(fi) {
                        *slot = Some(Err(e));
                    }
                    lost.push(fi);
                }
            }
            for (fi, reason) in still {
                if let Some(slot) = slots.get_mut(fi) {
                    *slot = Some(Err(unsupported(reason)));
                }
                lost.push(fi);
            }
        }
        // A face whose edge could not take its nodes stays left out.
        lost.sort_unstable();
        lost.dedup();
        again.retain(|fi| lost.binary_search(fi).is_err());
        again.sort_unstable();
        again.dedup();
        if again.is_empty() {
            break;
        }
        todo = again;
    }
    // Resolve any remaining sub-tolerance exterior inverted pinch cycles after the shaping split
    // loop ends, replanning only the incident faces with their boundary sides kept (`Sides::Kept`)
    // so snapping one pinch onto its opposing chord does not trigger new refinement rounds.
    let pinched: Vec<usize> = (0..faces.len())
        .filter(|&fi| {
            matches!(slots.get(fi), Some(Some(Ok(_))))
                && !tangled.iter().any(|(f, _)| *f == fi)
                && evals
                    .get(fi)
                    .zip(boundaries.get(fi))
                    .is_some_and(|(s, fb)| {
                        !inverted_exterior_pinch_cycles(s, fb, &rules).is_empty()
                    })
        })
        .collect();
    if !pinched.is_empty() {
        let mut left: Vec<Option<TessError>> = (0..faces.len())
            .map(|fi| match slots.get(fi) {
                Some(Some(Err(e))) => Some(e.clone()),
                _ if tangled.iter().any(|(f, _)| *f == fi) => {
                    Some(unsupported(format!("face {fi}: tangled")))
                }
                Some(Some(Ok(_))) => None,
                _ => Some(unsupported(format!("face {fi}: not planned"))),
            })
            .collect();
        let face_boundary = |fi: usize, nodes: &[edges::Nodes]| match (
            faces.get(fi),
            evals.get(fi),
            params.get(fi),
        ) {
            (Some(face), Some(eval), Some(map)) => {
                boundary(b, fi, face, eval, map, nodes, &rules, purpose)
            }
            _ => Err(unsupported(format!("face {fi}: missing"))),
        };
        let before: Vec<Vec<Vec3>> = nodes.iter().map(|n| n.points.clone()).collect();
        snap_inverted_pinches(
            &evals,
            &edge_faces,
            &rules,
            &mut nodes,
            &mut boundaries,
            &face_boundary,
            &pinched,
            &left,
        )?;
        let changed_incident = |nodes: &[edges::Nodes], left: &[Option<TessError>]| -> Vec<usize> {
            let mut out: Vec<usize> = Vec::new();
            for (e, n) in nodes.iter().enumerate() {
                if before.get(e).map(Vec::as_slice) != Some(n.points.as_slice()) {
                    out.extend(
                        edge_faces
                            .get(e)
                            .into_iter()
                            .flatten()
                            .copied()
                            .filter(|fi| left.get(*fi).is_some_and(Option::is_none)),
                    );
                }
            }
            out.sort_unstable();
            out.dedup();
            out
        };
        let changed_faces = changed_incident(&nodes, &left);
        let crossing_faces: Vec<usize> = changed_faces
            .iter()
            .copied()
            .filter(|&fi| {
                evals
                    .get(fi)
                    .zip(boundaries.get(fi))
                    .is_some_and(|(s, fb)| !tangle::crossing(s, fb.reach, &fb.loops).is_empty())
            })
            .collect();
        if !crossing_faces.is_empty() {
            let still = snap_touches(
                &evals,
                &edge_faces,
                &rules,
                &mut nodes,
                &mut boundaries,
                &face_boundary,
                &crossing_faces,
                &left,
            )?;
            for (fi, c) in still {
                let mut es: Vec<u32> = c.iter().map(|(e, _)| *e).collect();
                es.sort_unstable();
                es.dedup();
                let kind_name = b.faces.get(fi).map_or("?", |f| kind(&f.surface));
                let err = unsupported(format!(
                    "face {fi} ({kind_name}): boundary crosses itself: edges {es:?} run closer together than their chords can follow"
                ));
                if let Some(slot) = slots.get_mut(fi) {
                    *slot = Some(Err(err.clone()));
                }
                if let Some(slot) = left.get_mut(fi) {
                    *slot = Some(err);
                }
            }
        }
        let affected = changed_incident(&nodes, &left);
        if !affected.is_empty() {
            let redone = crate::par::map(
                "face tessellation",
                &affected,
                curved >= PARALLEL_FACES,
                |&fi| {
                    let purpose = match shape {
                        Some(shape) => Purpose::Mesh(Shape {
                            sides: if columns.get(fi) == Some(&Columns::Shared) {
                                Sides::Columns
                            } else if capped.get(fi) == Some(&true) {
                                Sides::EdgeNodes
                            } else {
                                Sides::Kept
                            },
                            ..shape
                        }),
                        None => Purpose::Display,
                    };
                    plan_one(fi, purpose, &boundaries, &mut Halving::No)
                },
            );
            for (&fi, r) in affected.iter().zip(redone) {
                let updated = match r {
                    Ok((Planned::Face(fp), s)) => Ok((fp, s)),
                    Ok((Planned::Split(..), _)) => {
                        Err(unsupported(format!("face {fi}: unexpected boundary split")))
                    }
                    Err(e) => Err(e),
                };
                if let Some(slot) = slots.get_mut(fi) {
                    *slot = Some(updated);
                }
            }
        }
    }
    let planned: Vec<Result<(FacePlan, PlanStats)>> = slots
        .into_iter()
        .enumerate()
        .map(|(fi, s)| s.unwrap_or_else(|| Err(unsupported(format!("face {fi}: not planned")))))
        .collect();
    let mut plan = TessPlan::default();
    let mut stats = PlanStats {
        unsampled_edges,
        kept_strict,
        kept_coarse,
        ..PlanStats::default()
    };
    // A face no method plans is left out, named in the stats, and the rest of the body is
    // meshed; a body none of whose faces plan is the first face's error.
    let mut first_error: Option<TessError> = None;
    for (fi, (r, eval)) in planned
        .into_iter()
        .zip(evals.into_iter().map(poles::Face::into_eval))
        .enumerate()
    {
        let surface =
            u32::try_from(plan.surfaces.len()).map_err(|_| unsupported("too many faces"))?;
        plan.surfaces.push(eval);
        let (fp, s) = match r {
            Ok(done) => done,
            Err(e) => {
                stats.unmeshed.push(RefusedFace {
                    face: fi,
                    reason: e.to_string(),
                });
                first_error.get_or_insert(e);
                (
                    FacePlan {
                        face: u32::try_from(fi).unwrap_or(u32::MAX),
                        ..FacePlan::default()
                    },
                    PlanStats::default(),
                )
            }
        };
        plan.faces.push(FacePlan {
            surface: Some(surface),
            ..fp
        });
        stats.planar += s.planar;
        stats.structured += s.structured;
        stats.delaunay += s.delaunay;
        stats.lenient.extend(s.lenient);
        stats.averaged_poles.extend(s.averaged_poles);
        stats.over_tolerance.extend(s.over_tolerance);
        stats.unshaped.extend(s.unshaped);
    }
    if let Some(e) = first_error
        && stats.unmeshed.len() == faces.len()
    {
        return Err(e);
    }
    // Edges a bound of their sampling stopped, named with how far their chords lie off them.
    stats.edges_capped.extend(nodes.iter().enumerate().filter_map(|(edge, n)| capped_edge(edge, n)));
    plan.edges = nodes
        .into_iter()
        .map(|n| n.points.into_iter().map(kernel::record_vec3).collect())
        .collect();
    plan.edge_faces = edge_faces
        .into_iter()
        .map(|fs| {
            fs.into_iter()
                .map(|f| u32::try_from(f).unwrap_or(u32::MAX))
                .collect()
        })
        .collect();
    Ok((plan, stats))
}

/// The boundary sides of plan `fp` on `s` under a triangle turned over against the
/// surface: its facet faces away from the surface's normal at its middle, by its winding in
/// (u, v). Each side between two of its boundary nodes is asked to be halved ([`plan_at`] keeps
/// only those on an edge); a triangle with fewer than two boundary nodes asks for none.
#[cfg(test)]
fn turned_sides(s: &poles::Face, fp: &FacePlan) -> Vec<SplitSide> {
    let fixed: Vec<Vec3> = fp.fixed.iter().map(|&p| Vec3::from(p)).collect();
    turned_sides_of(s, &fixed, &fp.uv, &fp.triangles, 0.0)
}

/// [`turned_sides`] of a triangulation still being planned: boundary nodes `fixed` (they come
/// first among the nodes), every node's (u, v) in `uv`, and `triangles`, read in place. A triangle
/// no higher over its longest side than `least` (mm) asks for none.
fn turned_sides_of(s: &poles::Face, fixed: &[Vec3], uv: &[[f64; 2]], triangles: &[[u32; 3]], least: f64) -> Vec<SplitSide> {
    let nb = fixed.len();
    let at = |i: u32| {
        fixed.get(i as usize).copied().or_else(|| {
            let q = uv.get(i as usize)?;
            s.derivs(q[0], q[1]).map(crate::vec::k3).map(|d| d.0)
        })
    };
    let mut sides: Vec<SplitSide> = Vec::new();
    for t in triangles {
        if t.iter().filter(|&&i| (i as usize) < nb).count() < 2 {
            continue;
        }
        let (Some(a), Some(b), Some(c)) = (uv.get(t[0] as usize), uv.get(t[1] as usize), uv.get(t[2] as usize)) else {
            continue;
        };
        let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        let middle = [(a[0] + b[0] + c[0]) / 3.0, (a[1] + b[1] + c[1]) / 3.0];
        let (Some(pa), Some(pb), Some(pc)) = (at(t[0]), at(t[1]), at(t[2])) else {
            continue;
        };
        let Some((_, su, sv)) = s.derivs(middle[0], middle[1]).map(crate::vec::k3) else {
            continue;
        };
        let facet = (pb - pa).cross(pc - pa);
        if facet.dot(su.cross(sv)) * area >= 0.0 {
            continue;
        }
        let longest = (pb - pa).len().max((pc - pb).len()).max((pa - pc).len());
        if facet.len() <= least * longest {
            continue;
        }
        for (i, j) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            if let (Some(&from), Some(&to)) = (fixed.get(i as usize), fixed.get(j as usize)) {
                let seen = sides.iter().any(|x| (x.from == from && x.to == to) || (x.from == to && x.to == from));
                if from != to && !seen {
                    sides.push(SplitSide { from, to, at: vec![0.5] });
                }
            }
        }
    }
    sides
}

/// The curve parameters on face `f`'s edges where its shaping split boundary sides `sides`:
/// each side is found as a segment of one of its edges (its two end nodes, either way round),
/// each fraction along it taken to the same fraction of the segment's parameters. A side on no
/// edge (a pole's collapsed side, a seam cut's line) has none.
fn on_edges(f: &brep::Face, nodes: &[edges::Nodes], sides: &[SplitSide]) -> Vec<(usize, f64)> {
    let mut out = Vec::new();
    for side in sides.iter().filter(|s| s.from != s.to) {
        let found = face_edges(f).find_map(|oe| {
            let e = oe.edge as usize;
            let n = nodes.get(e)?;
            n.points
                .windows(2)
                .zip(n.params.windows(2))
                .find_map(|(p, t)| match (p, t) {
                    ([a, b], [ta, tb]) if *a == side.from && *b == side.to => {
                        Some((e, *ta, *tb, false))
                    }
                    ([a, b], [ta, tb]) if *a == side.to && *b == side.from => {
                        Some((e, *ta, *tb, true))
                    }
                    _ => None,
                })
        });
        if let Some((e, ta, tb, reversed)) = found {
            out.extend(
                side.at
                    .iter()
                    .map(|&f| (e, ta + (if reversed { 1.0 - f } else { f }) * (tb - ta))),
            );
        }
    }
    out
}

/// Whether plan `fp` of the face on `s` with boundary `fb` is an extruded spline side whose
/// triangles cut across it by more than `tol` (past it as far as the edges' own chords may,
/// [`edges::BETWEEN`]) and which has columns to take instead ([`Columns`]).
fn wants_columns(s: &poles::Face, fb: &Boundary, fp: &FacePlan, tol: f64) -> bool {
    let ([l], Some((spline, d))) = (fb.loops.as_slice(), knots::straight_side(s)) else {
        return false;
    };
    grid::quad(&l.uv).is_some()
        && knots::cuts_across(&spline, d, &fp.uv, &fp.triangles, edges::BETWEEN * tol)
}

/// Where the two spline edges of an extruded side lack each other's nodes ([`grid::unmatched`]),
/// as sides of its boundary to split.
fn unmatched_sides(s: &poles::Face, fb: &Boundary) -> Vec<SplitSide> {
    let ([l], Some((_, d))) = (fb.loops.as_slice(), knots::straight_side(s)) else {
        return Vec::new();
    };
    grid::unmatched(&l.uv, d)
        .into_iter()
        .filter_map(|(i, j, at)| {
            Some(SplitSide {
                from: *l.pts.get(i)?,
                to: *l.pts.get(j)?,
                at: vec![at],
            })
        })
        .collect()
}

/// Give the two spline edges of every side meshed as its columns ([`Columns::Shared`]) each
/// other's nodes, on the edges, so the faces beyond them take the nodes too and the mesh stays
/// closed. Returns the faces of the edges that took any. An edge that cannot take its nodes keeps
/// the ones it has.
fn share_columns(
    b: &brep::Brep,
    evals: &[poles::Face],
    edge_faces: &[Vec<usize>],
    columns: &[Columns],
    boundaries: &[Boundary],
    nodes: &mut [edges::Nodes],
) -> Vec<usize> {
    let mut put: std::collections::BTreeMap<usize, Vec<f64>> = std::collections::BTreeMap::new();
    for (fi, _) in columns.iter().enumerate().filter(|(_, c)| **c == Columns::Shared) {
        let (Some(f), Some(s), Some(fb)) = (b.faces.get(fi), evals.get(fi), boundaries.get(fi)) else {
            continue;
        };
        for (e, t) in on_edges(f, nodes, &unmatched_sides(s, fb)) {
            put.entry(e).or_default().push(t);
        }
    }
    let mut moved: Vec<usize> = Vec::new();
    for (e, ts) in put {
        let Some(n) = nodes.get_mut(e) else { continue };
        let before = n.points.len();
        if edges::insert_at(b, e, n, &ts).is_ok() && n.points.len() > before {
            moved.extend(edge_faces.get(e).into_iter().flatten());
        }
    }
    moved.sort_unstable();
    moved.dedup();
    moved
}

/// Without a requested side length the chord bounds the spacing around a cylinder,
/// but imposes no spacing along its straight generators.
/// Only a full wall bounded by circular rims and one straight seam qualifies.
/// A shared line, a hole or an oblique cut keeps ordinary edge sizing.
fn chord_seam(purpose: Purpose<'_>, b: &brep::Brep, face: &brep::Face) -> Option<usize> {
    let Purpose::Mesh(Shape { curved: crate::CurvedFaces::Chord, side: None, size_at: None, .. }) = purpose else {
        return None;
    };
    if !matches!(face.surface, brep::Surface::Cylinder { .. }) || face.loops.len() != 1 {
        return None;
    }
    let mut seam = None;
    for oe in face_edges(face) {
        let i = oe.edge as usize;
        let edge = b.edges.get(i)?;
        match edge.curve {
            Curve::Circle { .. } => {}
            Curve::Line { .. } if matches!(edge.uses.as_slice(), [a, b] if a.face == b.face) => {
                if seam.is_some_and(|other| other != i) {
                    return None;
                }
                seam = Some(i);
            }
            _ => return None,
        }
    }
    seam
}

/// Every face's surface, size and boundary and every edge's nodes, as [`plan_at`] reads them
/// ([`Prepared`]), with chord tolerance `tol` and the facet angle `turn`, for `purpose`: on the
/// mesh path every face, planar ones included, asks for the spec's side where its surface asks
/// for no less, and every edge follows the caller's size function too.
pub(crate) fn prepare(
    b: &brep::Brep,
    tol: f64,
    turn: Option<size::Turn>,
    focus: Option<size::Focus>,
    purpose: Purpose<'_>,
    stations: &[Vec<f64>],
) -> Result<Prepared> {
    let faces = &b.faces;
    let forward = forward_faces(b);
    // The faces each edge bounds, each once, in the order of the edge's uses.
    let edge_faces: Vec<Vec<usize>> = b
        .edges
        .iter()
        .map(|e| {
            let mut fs: Vec<usize> = Vec::with_capacity(e.uses.len());
            for u in &e.uses {
                if !fs.contains(&(u.face as usize)) {
                    fs.push(u.face as usize);
                }
            }
            fs
        })
        .collect();
    let rules = size::Rules { focus, ..size::Rules::new(tol, size::extent(b), turn) };
    // Each face's surface and target side length, then every edge once at the smaller size of
    // its faces; faces then read their nodes. A planar face costs microseconds and a curved
    // one about a hundred, so the pool is used only where curved faces (or intersection
    // curves) make up the work.
    // Why each face is left out of the plan, where one is: its surface does not evaluate, an
    // edge of it cannot be sampled, or its boundary cannot be read. The rest of the body is
    // meshed; each such face is named in the stats with why.
    let mut why: Vec<Option<TessError>> = vec![None; faces.len()];
    // A face left out keeps a plane in its place, so the plan's surfaces stay one per face.
    let stand_in = || {
        (
            EvalSurface::Plane {
                origin: Vec3::ZERO.into(),
                du: Vec3::X.into(),
                dv: Vec3::Y.into(),
            },
            surface::Params::Same,
        )
    };
    let evals: Vec<(EvalSurface, surface::Params)> = faces
        .iter()
        .enumerate()
        .map(
            |(fi, f)| match surface::eval_face(f) {
                Ok(e) => e,
                Err(e) => {
                    if let Some(slot) = why.get_mut(fi) {
                        *slot = Some(unsupported(format!(
                            "face {fi} ({}): {}",
                            kind(&f.surface),
                            detail(&e)
                        )));
                    }
                    stand_in()
                }
            },
        )
        .collect();
    let (evals, params): (Vec<EvalSurface>, Vec<surface::Params>) = evals.into_iter().unzip();
    // Each face's surface with the kernel's form of it, whose classifier decides its poles.
    // A face's tolerance: the largest of its edges' and their vertices', as the record carries
    // them (a STEP file's uncertainty, an edge's own); 0 where none is given.
    let face_tol = |f: &brep::Face| {
        face_edges(f)
            .filter_map(|oe| b.edges.get(oe.edge as usize))
            .flat_map(|e| {
                std::iter::once(e.tolerance).chain(
                    e.vertices
                        .iter()
                        .filter_map(|v| b.vertices.get(*v as usize))
                        .map(|v| v.tolerance),
                )
            })
            .filter(|t| t.is_finite())
            .fold(0.0f64, f64::max)
    };
    let evals: Vec<poles::Face> = evals
        .into_iter()
        .zip(faces)
        .map(|(e, f)| poles::Face::new(e, face_tol(f)))
        .collect();
    let curved = evals
        .iter()
        .filter(|e| !matches!(***e, EvalSurface::Plane { .. }))
        .count();
    let sizes: Vec<(f64, [f64; 2])> =
        crate::par::map("face sizes", &evals, curved >= PARALLEL_SIZES, |s| {
            Ok(size::face_size(s, &uv::domain(s), &rules.outside()))
        })
        .into_iter()
        .collect::<Result<_>>()?;
    let (sizes, size_at) = match purpose {
        Purpose::Display => (sizes, None),
        Purpose::Mesh(shape) => {
            let side = shape.side.unwrap_or(rules.max_len);
            // A flat face asks for no size (infinite): compact, a face on a plane keeps none, as
            // only a plane is meshed from its boundary alone. A flat spline face is shaped as
            // every curved face is, so it takes the side as they do.
            let flat_kept = |h: f64, s: &EvalSurface| {
                shape.planar == Planar::Compact
                    && h.is_infinite()
                    && matches!(s, EvalSurface::Plane { .. })
            };
            (
                sizes
                    .into_iter()
                    .zip(&evals)
                    .map(|((h, speed), s)| (if flat_kept(h, s) { h } else { h.min(side) }, speed))
                    .collect(),
                shape.size_at,
            )
        }
    };
    let face_h = |f: usize| sizes.get(f).map_or(rules.max_len, |(h, _)| *h);
    // A flat face asks for no size (infinite): an edge between flat faces is whole, one beside
    // a curved face takes the curved face's size, so both meet at the same nodes.
    let edge_h: Vec<f64> = edge_faces
        .iter()
        .enumerate()
        .map(|(ei, fs)| {
            // A line used twice by the same wall is its seam. It has no neighbour
            // asking for a shorter side and its endpoints represent it exactly.
            if let [fi] = fs.as_slice()
                && b.edges.get(ei).is_some_and(|e| matches!(e.curve, Curve::Line { .. }))
                && faces.get(*fi).and_then(|f| chord_seam(purpose, b, f)) == Some(ei)
            {
                return f64::INFINITY;
            }
            if fs.is_empty() {
                rules.max_len
            } else {
                fs.iter().map(|&f| face_h(f)).fold(f64::INFINITY, f64::min)
            }
        })
        .collect();
    let jobs: Vec<(usize, f64)> = edge_h.into_iter().enumerate().collect();
    let solved = b
        .edges
        .iter()
        .filter(|e| matches!(e.curve, Curve::SurfaceIntersection { .. }))
        .count();
    // An edge that cannot be sampled leaves out every face it bounds, each naming it, and has no
    // nodes in the plan; one that bounds no face is named in the stats on its own.
    let mut unsampled_edges: Vec<crate::RefusedEdge> = Vec::new();
    let mut nodes: Vec<edges::Nodes> = Vec::with_capacity(jobs.len());
    for (ei, r) in crate::par::map(
        "edge nodes",
        &jobs,
        solved >= PARALLEL_CURVES || jobs.len() >= PARALLEL_EDGES,
        |(e, h)| edges::sample_edge_sized(b, *e, &rules, *h, size_at, matches!(purpose, Purpose::Display)),
    )
    .into_iter()
    .enumerate()
    {
        nodes.push(match r {
            Ok(n) => n,
            Err(e) => {
                let fs = edge_faces.get(ei).map_or(&[][..], Vec::as_slice);
                if fs.is_empty() {
                    unsampled_edges.push(crate::RefusedEdge {
                        edge: ei,
                        reason: e.to_string(),
                    });
                }
                for &fi in fs {
                    if let (Some(slot @ None), Some(f)) = (why.get_mut(fi), faces.get(fi)) {
                        *slot = Some(unsupported(format!(
                            "face {fi} ({}): {}",
                            kind(&f.surface),
                            detail(&e)
                        )));
                    }
                }
                edges::Nodes::default()
            }
        });
    }
    // Narrow bands are kept open on the display's mesh only: the mesh path (an export) keeps its
    // edges' nodes and its crowded faces' relaxing as they were, with no gap to keep to.
    let (gaps, kept_coarse) = if matches!(purpose, Purpose::Display) {
        keep_narrow_faces_open(b, &jobs, &rules, size_at, &mut nodes)
    } else {
        (vec![f64::INFINITY; nodes.len()], Vec::new())
    };
    let kept_strict = relax_crowded_faces(b, &jobs, &rules, &gaps, &mut nodes);
    let thin = split_thin_loops(b, &mut nodes);
    let short_steps = split_half_period_steps(b, &evals, &params, &mut nodes);
    for (ei, e) in thin.into_iter().chain(short_steps) {
        for &fi in edge_faces.get(ei).map_or(&[][..], Vec::as_slice) {
            if let (Some(slot @ None), Some(f)) = (why.get_mut(fi), faces.get(fi)) {
                *slot = Some(unsupported(format!(
                    "face {fi} ({}): {}",
                    kind(&f.surface),
                    detail(&e)
                )));
            }
        }
    }
    for (edge, parameters) in stations.iter().enumerate() {
        if !parameters.is_empty() {
            edges::insert_parameters(
                b,
                edge,
                nodes
                    .get_mut(edge)
                    .ok_or_else(|| unsupported("missing guided edge"))?,
                parameters,
            )?;
        }
    }
    let indexed: Vec<usize> = (0..faces.len()).collect();
    let face_boundary = |fi: usize, nodes: &[edges::Nodes]| {
        let (Some(face), Some(eval), Some(map)) = (faces.get(fi), evals.get(fi), params.get(fi))
        else {
            return Err(unsupported(format!("face {fi}: missing")));
        };
        boundary(b, fi, face, eval, map, nodes, &rules, purpose)
    };
    let skip: Vec<bool> = why.iter().map(Option::is_some).collect();
    let mut boundaries: Vec<Boundary> = Vec::with_capacity(faces.len());
    for (fi, r) in crate::par::map(
        "face boundaries",
        &indexed,
        curved >= PARALLEL_FACES,
        |&fi| {
            if skip.get(fi).copied().unwrap_or(true) {
                return Ok(Boundary::default());
            }
            face_boundary(fi, &nodes)
        },
    )
    .into_iter()
    .enumerate()
    {
        boundaries.push(match r {
            Ok(fb) => fb,
            Err(e) => {
                if let Some(slot @ None) = why.get_mut(fi) {
                    *slot = Some(e);
                }
                Boundary::default()
            }
        });
    }
    let tangled = untangle(
        b,
        &evals,
        &edge_faces,
        &rules,
        &mut nodes,
        &mut boundaries,
        &face_boundary,
        &mut why,
        None,
    )?;
    if !stations.is_empty() && nodes.iter().any(|nodes| !nodes.snapped.is_empty()) {
        return Err(unsupported(
            "guided charts require original exact edge nodes, without tolerance-snapped contacts",
        ));
    }
    Ok(Prepared {
        rules,
        forward,
        edge_faces,
        evals,
        sizes,
        nodes,
        unsampled_edges,
        kept_strict,
        kept_coarse,
        boundaries,
        params,
        why,
        tangled,
    })
}

/// How far the node of `edge` at `t` may stand off the edge's curve for its vertices' own
/// tolerances. An end node is the vertex's point, which the record lets stand off the curve's end
/// by the vertex's tolerance (a repaired import whose curve stops short of its corner); a line's
/// nodes run straight between its two vertices, so both tolerances reach along it in proportion.
/// A curve's inner nodes lie on the curve: nothing is added.
fn vertex_reach(b: &brep::Brep, edge: &brep::Edge, t: f64) -> f64 {
    let tolerance = |end: usize| {
        edge.vertices
            .get(end)
            .and_then(|&v| b.vertices.get(v as usize))
            .map_or(0.0, |v| v.tolerance)
            .max(0.0)
    };
    let [t0, t1] = edge.interval;
    if matches!(edge.curve, Curve::Line { .. }) {
        // An empty interval is all start: its quotient is no number.
        let s = if t1 > t0 {
            ((t - t0) / (t1 - t0)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        tolerance(0) * (1.0 - s) + tolerance(1) * s
    } else if t <= t0 {
        tolerance(0)
    } else if t >= t1 {
        tolerance(1)
    } else {
        0.0
    }
}

/// Face `fi`'s boundary, loop by loop: the shared edge nodes (each edge's last node is the next
/// edge's first) and their parameters on the face's surface, from each edge use's exact pcurve
/// at the node's curve parameter. A seam edge's two uses on one face have their own pcurves, so
/// its two sides are told apart. A pcurve runs on continuously; where one edge meets the next, a
/// pcurve that starts a whole period along from where the previous one ended is moved back by
/// it, except in a direction the meeting point is a pole of (or lies on a patch side collapsed
/// to within its vertex's tolerance, see [`Boundary::reach`]): there the parameter is free, and
/// the two pcurves' own values are where the face's boundary runs along the pole from and to
/// (a meridian revolved half a turn meets the other at the pole half a period away; unwrapped,
/// its loop would wind round the surface). Each loop then starts at a node off every pole whose
/// predecessor is off them too, so the step from its last node to its first, which
/// [`seam::drift`] takes as the nearest copy, never crosses a pole. A vertex loop (a pole)
/// bounds no area and has no nodes of its own. Where the face's loops pass a vertex more than once
/// (two holes touching at a point, a loop through another's corner), the pcurves of the edges from
/// it give its parameters apart by their rounding, and two nodes 1e-14 apart put crossing
/// constraints into the triangulation: a pass whose parameters agree with the first pass's to
/// that rounding (1e-9 relative) takes the first's. Farther apart they are two places of the
/// surface (a seam's two sides, a closed spline's ends). A pcurve that does not cover its edge's
/// interval, or puts a node farther off the edge than the tolerances allow ([`vertex_reach`]
/// included), is an error naming the face and edge: the record is wrong there.
#[allow(clippy::too_many_arguments)] // a boundary's face, geometry and meshing purpose
fn boundary(
    b: &brep::Brep,
    fi: usize,
    face: &brep::Face,
    s: &poles::Face,
    map: &surface::Params,
    nodes: &[edges::Nodes],
    rules: &size::Rules,
    purpose: Purpose<'_>,
) -> Result<Boundary> {
    let dom = uv::domain(s);
    let fail = |e: u32, why: String| {
        unsupported(format!(
            "face {fi} ({}): edge {e}: {why}",
            kind(&face.surface)
        ))
    };
    // How near a pole a node is one: the tolerance of a vertex of the face that lies on a patch
    // side collapsed to within it, not to a point, as the record check takes a loop's pole; at
    // most the chord tolerance, finer than which the mesh resolves nothing (a vertex tolerance
    // as large as the surface's features would make a pole of every node near one).
    let mut reach: f64 = 0.0;
    // A positive-radius cylinder has no geometric poles. Its NURBS can be a very
    // short axial extrusion: the vertex tolerance may cover its entire width
    // without collapsing any of its generators. Keep the exact pole check on
    // its parameterization, but do not promote nearby points to poles.
    if !matches!(face.surface, brep::Surface::Cylinder { radius, .. } if radius.is_finite() && radius > 0.0)
    {
        for oe in face_edges(face) {
            let (Some(edge), Some([p0, p1])) =
                (b.edges.get(oe.edge as usize), oe.pcurve.interval())
            else {
                continue;
            };
            let tol = edge
                .vertices
                .get(usize::from(!oe.forward))
                .and_then(|v| b.vertices.get(*v as usize))
                .map_or(0.0, |v| {
                    let [x, y, z] = v.point;
                    v.tolerance.min(rules.at(Vec3::new(x, y, z), 0.0).tol)
                });
            let Some(q) = solidcore_convert::curve2(&oe.pcurve)
                .eval(if oe.forward { p0 } else { p1 })
                .map(|q| map.to_eval(q))
            else {
                continue;
            };
            if tol.is_finite() && tol > reach && (0..2).any(|d| s.pole(q, d, tol)) {
                reach = tol;
            }
        }
    }
    let pole_along = |q: [f64; 2], d: usize| s.pole(q, d, reach);
    let mut out = Boundary {
        loops: Vec::with_capacity(face.loops.len()),
        segments: Vec::with_capacity(face.loops.len()),
        lines: Vec::new(),
        reach,
    };
    // Each vertex's parameters, from the first edge use of the face to start there, then any
    // other place of the face a later use puts it (the other side of a seam through it).
    let mut at_vertex: HashMap<u32, Vec<[f64; 2]>> = HashMap::new();
    // The face's vertices placed so far, by cell of a grid as fine as the chord tolerance (its
    // coarsest, where it depends on the place): the nearness below is never farther than that, so
    // the vertex's own cell and its neighbours hold every candidate (a face of 100,000 vertices is
    // not searched once per vertex).
    let whole = rules.outside().tol;
    let cell = if whole.is_finite() && whole > 0.0 {
        whole
    } else {
        f64::INFINITY
    };
    let key = |p: Vec3| {
        [p.x, p.y, p.z].map(|x| {
            if cell.is_finite() {
                (x / cell).floor() as i64
            } else {
                0
            }
        })
    };
    let mut placed: HashMap<[i64; 3], Vec<u32>> = HashMap::new();
    // The vertex pairs an edge of the face joins.
    let joined: std::collections::HashSet<(u32, u32)> = face_edges(face)
        .filter_map(|oe| b.edges.get(oe.edge as usize))
        .map(|e| {
            (
                e.vertices[0].min(e.vertices[1]),
                e.vertices[0].max(e.vertices[1]),
            )
        })
        .collect();
    let vertex_point = |v: u32| {
        b.vertices.get(v as usize).map(|x| {
            (
                Vec3::new(x.point[0], x.point[1], x.point[2]),
                x.tolerance.max(0.0),
            )
        })
    };
    // Each loop's nodes that are another edge's node (see [`edges::snap`]).
    let mut snapped: Vec<Vec<bool>> = Vec::with_capacity(face.loops.len());
    let mut retraces = Vec::new();
    for l in &face.loops {
        let Loop::Edges { edges } = l else { continue };
        let (mut pts, mut uvs): (Vec<Vec3>, Vec<[f64; 2]>) = (Vec::new(), Vec::new());
        let mut segs: Vec<(u32, u32)> = Vec::new();
        let mut shared: Vec<bool> = Vec::new();
        // Where the previous edge ended, and the periods its pcurve was moved by.
        let (mut end, mut shift): (Option<[f64; 2]>, [f64; 2]) = (None, [0.0; 2]);
        if matches!(purpose, Purpose::Mesh(_)) && reach == 0.0 {
            retraces.extend(
                retraced_sides(b, fi, edges)
                    .into_iter()
                    .filter_map(|i| edges.get(i).map(|oe| oe.edge)),
            );
        }
        for oe in edges {
            let n = nodes
                .get(oe.edge as usize)
                .ok_or_else(|| fail(oe.edge, "no nodes".into()))?;
            let edge = b
                .edges
                .get(oe.edge as usize)
                .ok_or_else(|| fail(oe.edge, "no such edge".into()))?;
            let [t0, t1] = edge.interval;
            let [p0, p1] = oe
                .pcurve
                .interval()
                .ok_or_else(|| fail(oe.edge, "a malformed pcurve".into()))?;
            let slack = 1e-9 * (t1 - t0).abs().max(t0.abs()).max(t1.abs()).max(1.0);
            if (p0 - t0).abs() > slack || (p1 - t1).abs() > slack {
                return Err(fail(
                    oe.edge,
                    format!("its pcurve spans [{p0}, {p1}], the edge [{t0}, {t1}]"),
                ));
            }
            // The edge's own tolerance: how far its curve may stand off the face. A plan finer in a
            // box takes what the body's own plan does: a pcurve that far off draws a face, not a hole.
            let accept = (whole * 10.0).max(1e-6) + edge.tolerance.max(0.0);
            let mut ep: Vec<Vec3> = n.points.clone();
            // Looked up by hash: an edge may have thousands of nodes, many of them snapped
            // (#29441). Adding 0.0 makes -0.0 and 0.0 one key, as they are equal.
            let snapped_at: std::collections::HashSet<u64> =
                n.snapped.iter().map(|t| (t + 0.0).to_bits()).collect();
            let mut es: Vec<bool> = n
                .params
                .iter()
                .map(|t| snapped_at.contains(&(t + 0.0).to_bits()))
                .collect();
            let mut eq: Vec<[f64; 2]> = Vec::with_capacity(ep.len());
            let pcurve = solidcore_convert::curve2(&oe.pcurve).evaluator();
            for (k, (t, p)) in n.params.iter().zip(&n.points).enumerate() {
                let q = pcurve
                    .as_ref()
                    .and_then(|pc| pc.eval(t.clamp(p0, p1)))
                    .ok_or_else(|| fail(oe.edge, format!("its pcurve does not evaluate at t = {t}")))?;
                let q = map.to_eval(q);
                let on = s.derivs(q[0], q[1]).map(crate::vec::k3).map(|d| d.0).ok_or_else(|| {
                    fail(
                        oe.edge,
                        format!("node {k}: the surface does not evaluate at {q:?}"),
                    )
                })?;
                if !(on.dist(*p) <= accept + vertex_reach(b, edge, *t)) {
                    return Err(fail(
                        oe.edge,
                        format!(
                            "node {k}: its pcurve is {} mm off the edge at t = {t}",
                            on.dist(*p)
                        ),
                    ));
                }
                eq.push(q);
            }
            if !oe.forward {
                ep.reverse();
                eq.reverse();
                es.reverse();
            }
            if let (Some(e), Some(&start)) = (end, eq.first()) {
                for (d, per) in dom.period.into_iter().enumerate() {
                    let Some(per) = per else { continue };
                    if !(pole_along(e, d) || pole_along(start, d))
                        && let Some(sh) = shift.get_mut(d)
                    {
                        *sh = per * ((comp(&e, d) - comp(&start, d)) / per).round();
                    }
                }
            }
            for q in &mut eq {
                q[0] += shift[0];
                q[1] += shift[1];
            }
            if let (Some(&v), Some(q)) =
                (edge.vertices.get(usize::from(!oe.forward)), eq.first_mut())
            {
                match at_vertex.get_mut(&v) {
                    // Agreeing with any earlier pass, not only the first: a vertex on a seam is
                    // first met on one side of it, and two later passes on the other side
                    // (a hole's loop touching the seam there) are one point too.
                    Some(passes) => {
                        let agrees = |f: &[f64; 2]| {
                            f.iter()
                                .zip(q.iter())
                                .all(|(f, x)| (f - x).abs() <= 1e-9 * f.abs().max(x.abs()).max(1.0))
                        };
                        match passes.iter().find(|f| agrees(f)) {
                            Some(f) => *q = *f,
                            None => passes.push(*q),
                        }
                    }
                    None => {
                        // Another vertex of the face within the tolerance of both (and of the
                        // chord tolerance), and not joined to this one by an edge (which makes
                        // them two points however near: a step that small), is the same point:
                        // the record's corners a hair apart (a planar boolean's, where a cut-out's
                        // corner touches another loop's corner) are one point of the face, so its
                        // loops touch there instead of crossing.
                        let same = vertex_point(v).and_then(|(p, tv)| {
                            let [x, y, z] = key(p);
                            let near = (-1..=1).flat_map(|i| {
                                (-1..=1)
                                    .flat_map(move |j| (-1..=1).map(move |k| [x + i, y + j, z + k]))
                            });
                            near.filter_map(|c| placed.get(&c))
                                .flatten()
                                .filter(|w| **w != v && !joined.contains(&(v.min(**w), v.max(**w))))
                                .filter_map(|w| {
                                    let (pw, tw) = vertex_point(*w)?;
                                    let d = p.dist(pw);
                                    (d <= tv.max(tw).min(rules.at(p, 0.0).tol)).then_some((d, *w))
                                })
                                .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
                                .and_then(|(_, w)| at_vertex.get(&w).and_then(|passes| passes.first()).copied())
                        });
                        if let Some(mut w) =
                            same.filter(|w| !(0..2).any(|d| pole_along(*w, d) || pole_along(*q, d)))
                        {
                            for (d, per) in dom.period.into_iter().enumerate() {
                                if let Some(wd) = w.get_mut(d) {
                                    *wd = uv::unwrap(*wd, comp(q, d), per);
                                }
                            }
                            *q = w;
                        }
                        at_vertex.insert(v, vec![*q]);
                        if let Some((p, _)) = vertex_point(v) {
                            placed.entry(key(p)).or_default().push(v);
                        }
                    }
                }
            }
            // An edge whose pcurve is a straight line in the evaluator's (u, v): one span of
            // degree 1 on two points, under a map that keeps lines straight.
            let straight = !matches!(map, surface::Params::Meridian(_))
                && matches!(&*oe.pcurve, brep::Curve2::Spline { knots, points }
                    if knots.len() == 4 && points.len() == 2);
            if straight {
                let on = if let brep::Curve2::Spline { points, .. } = &*oe.pcurve
                    && let (Some(a), Some(c)) = (points.first(), points.get(1))
                {
                    (0..2).find(|&d| comp(a, d) == comp(c, d)).map(|d| (d, comp(a, d).to_bits()))
                } else {
                    None
                };
                out.lines.push(Line { nodes: ep.clone(), on });
            }
            end = eq.last().copied();
            ep.pop();
            eq.pop();
            es.pop();
            // The segment from each node on: the edge's own, counted from its start.
            let m = ep.len() as u32;
            segs.extend((0..m).map(|j| (oe.edge, if oe.forward { j } else { m - 1 - j })));
            pts.extend(ep);
            uvs.extend(eq);
            shared.extend(es);
        }
        let n = uvs.len();
        let pole = |q: &[f64; 2]| (0..2).any(|d| pole_along(*q, d));
        let off = |k: usize| uvs.get(k).is_some_and(|q| !pole(q));
        // A node off the poles whose predecessor is off them too; failing that (a whole sphere's
        // seam in two segments: pole, equator, pole), one whose predecessor is a pole on the same
        // edge, so the step into it is the edge's own and the step into that pole, from the
        // edge before, is in the loop where it is unwrapped like any other.
        let same_edge = |k: usize| {
            segs.get((k + n - 1) % n)
                .zip(segs.get(k))
                .is_some_and(|(a, b)| a.0 == b.0)
        };
        let start = (0..n)
            .find(|&k| off(k) && off((k + n - 1) % n))
            .or_else(|| (0..n).find(|&k| off(k) && same_edge(k)));
        if let Some(k) = start {
            uvs.rotate_left(k);
            pts.rotate_left(k);
            segs.rotate_left(k);
            shared.rotate_left(k);
        }
        if pts.len() >= 2 {
            out.loops.push(seam::Loop { uv: uvs, pts });
            out.segments.push(segs);
            snapped.push(shared);
        }
    }
    // A node snapped from another edge is that edge's node, the same point: where the face runs
    // that edge too, the node takes the other's parameters, so the face's boundary passes one
    // point of its (u, v) twice (a pinch) and does not cross itself there. Its own pcurve puts it
    // within the chord tolerance of that point, not on it.
    // The other nodes' parameters by their point, in loop order, gathered once: an edge may have
    // thousands of snapped nodes (#29441). Only snapped nodes are moved below.
    let point_key = |p: Vec3| [p.x, p.y, p.z].map(|x| (x + 0.0).to_bits());
    let mut unsnapped: HashMap<[u64; 3], Vec<[f64; 2]>> = HashMap::new();
    if snapped.iter().flatten().any(|f| *f) {
        for (lp, flags) in out.loops.iter().zip(&snapped) {
            for ((&p, &uv), _) in lp.pts.iter().zip(&lp.uv).zip(flags).filter(|(_, f)| !**f) {
                unsnapped.entry(point_key(p)).or_default().push(uv);
            }
        }
    }
    for (l, flags) in snapped.iter().enumerate() {
        for (k, _) in flags.iter().enumerate().filter(|(_, f)| **f) {
            let Some((&p, &q)) = out
                .loops
                .get(l)
                .and_then(|lp| lp.pts.get(k).zip(lp.uv.get(k)))
            else {
                continue;
            };
            let partner = unsnapped
                .get(&point_key(p))
                .into_iter()
                .flatten()
                .copied()
                .min_by(|a, b| det::hypot(a[0] - q[0], a[1] - q[1]).total_cmp(&det::hypot(b[0] - q[0], b[1] - q[1])));
            if let (Some(mut w), Some(slot)) = (partner, out.loops.get_mut(l).and_then(|lp| lp.uv.get_mut(k))) {
                for (d, per) in dom.period.into_iter().enumerate() {
                    if per.is_some()
                        && let Some(wd) = w.get_mut(d)
                    {
                        *wd = uv::unwrap(*wd, comp(&q, d), per);
                    }
                }
                *slot = w;
            }
        }
    }
    if !retraces.is_empty() {
        let local_chart = dom.period.into_iter().enumerate().all(|(d, period)| {
            period.is_none_or(|period| {
                // In one loop spanning less than half a period, the existing unwrapping
                // gives all trim chords and the retrace one common chart.
                out.loops.len() == 1 && {
                    let (lo, hi) = out
                        .loops
                        .iter()
                        .flat_map(|lp| &lp.uv)
                        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), uv| {
                            (lo.min(comp(uv, d)), hi.max(comp(uv, d)))
                        });
                    hi - lo < 0.5 * period
                }
            })
        });
        if local_chart
            && out
                .loops
                .iter()
                .flat_map(|lp| &lp.uv)
                .all(|&q| (0..2).all(|d| !pole_along(q, d)))
        {
            omit_exterior_retraces(b, s, rules.tol, &mut out, &retraces);
        }
    }
    Ok(out)
}

/// Classify the chords the mesher will actually constrain. A retrace through the face is
/// an interior slit and needs triangles on both sides. A retrace wholly outside the reduced
/// trim needs no triangles. Keep every chord of an edge if any of them cannot be classified.
fn omit_exterior_retraces(
    b: &brep::Brep,
    surface: &poles::Face,
    chord_tol: f64,
    boundary: &mut Boundary,
    retraces: &[u32],
) {
    let mut kept = Vec::new();
    let mut ranges = Vec::with_capacity(boundary.loops.len());
    let mut edges = Vec::new();
    let mut chords = Vec::new();
    for (lp, segments) in boundary.loops.iter().zip(&boundary.segments) {
        let start = kept.len();
        let n = segments.len();
        if n == 0 || lp.uv.len() != n || lp.pts.len() != n {
            return;
        }
        let mut anchors = HashMap::new();
        for (i, &(edge, _)) in segments.iter().enumerate() {
            let next = (i + 1) % n;
            if retraces.contains(&edge)
                && let (Some(&(following, _)), Some(&uv), Some(&point)) =
                    (segments.get(next), lp.uv.get(next), lp.pts.get(next))
                && following != edge
            {
                anchors.insert(edge, (uv, point));
            }
        }
        for (i, (&a, &(edge, _))) in lp.uv.iter().zip(segments).enumerate() {
            if !retraces.contains(&edge) {
                kept.push(a);
                continue;
            }
            let (Some(&end), Some(&(previous, _))) =
                (lp.uv.get((i + 1) % n), segments.get((i + n - 1) % n))
            else {
                return;
            };
            // Both uses are of the very same edge. At the node where they leave
            // and rejoin the trim, take the kept trim's UV. The pcurve's endpoint
            // can be rounded differently even at the same topological vertex.
            let a = if previous != edge {
                let Some(&(anchor, point)) = anchors.get(&edge) else {
                    return;
                };
                if lp.pts.get(i) != Some(&point)
                    || (a != anchor && !same_retrace_corner(b, surface, edge, point, [a, anchor], chord_tol))
                {
                    return;
                }
                anchor
            } else {
                a
            };
            edges.push(edge);
            chords.push([a, end]);
        }
        if kept.len() - start < 3 {
            return;
        }
        ranges.push(start..kept.len());
    }
    let Some(exterior) = cdt::exterior_chords(&kept, &ranges, &chords) else {
        return;
    };
    let mut omitted: std::collections::BTreeSet<u32> = edges.iter().copied().collect();
    for (edge, outer) in edges.into_iter().zip(exterior) {
        if !outer {
            omitted.remove(&edge);
        }
    }
    if omitted.is_empty() {
        return;
    }
    for (lp, segments) in boundary.loops.iter_mut().zip(&mut boundary.segments) {
        let keep = || segments.iter().map(|(edge, _)| !omitted.contains(edge));
        let retain_uv: Vec<_> = lp
            .uv
            .iter()
            .copied()
            .zip(keep())
            .filter_map(|(q, yes)| yes.then_some(q))
            .collect();
        let retain_pts: Vec<_> = lp
            .pts
            .iter()
            .copied()
            .zip(keep())
            .filter_map(|(p, yes)| yes.then_some(p))
            .collect();
        lp.uv = retain_uv;
        lp.pts = retain_pts;
        segments.retain(|(edge, _)| !omitted.contains(edge));
    }
}

/// A rounded UV endpoint can take the retained chart's value only within the tolerance
/// already stored on the shared vertex. The chord tolerance is an additional upper bound.
fn same_retrace_corner(
    b: &brep::Brep,
    surface: &poles::Face,
    edge: u32,
    point: Vec3,
    uv: [[f64; 2]; 2],
    chord_tol: f64,
) -> bool {
    let Some(edge) = b.edges.get(edge as usize) else {
        return false;
    };
    let Some(vertex) = edge
        .vertices
        .iter()
        .filter_map(|&id| b.vertices.get(id as usize))
        .find(|vertex| {
            let [x, y, z] = vertex.point;
            Vec3::new(x, y, z) == point
        })
    else {
        return false;
    };
    if !vertex.tolerance.is_finite() || !(vertex.tolerance >= 0.0) {
        return false;
    }
    let limit = vertex.tolerance.min(chord_tol);
    let at = |[u, v]: [f64; 2]| surface.derivs(u, v).map(crate::vec::k3).map(|d| d.0);
    uv.into_iter().all(|q| at(q).is_some_and(|p| p.dist(point) <= limit))
}

/// Finds consecutive, exactly reversed uses of an open edge owned only by this face.
/// Their identical pcurve has zero net contribution to the oriented trim. The mesh
/// still keeps an interior slit. A seam with different pcurves keeps both sides.
fn retraced_sides(b: &brep::Brep, fi: usize, edges: &[brep::OrientedEdge]) -> Vec<usize> {
    if edges.len() < 5 {
        return Vec::new();
    }
    let mut omitted = Vec::new();
    for (i, (a, c)) in edges.iter().zip(edges.iter().cycle().skip(1)).enumerate() {
        if a.edge != c.edge || a.forward == c.forward || a.pcurve != c.pcurve {
            continue;
        }
        let Some(edge) = b.edges.get(a.edge as usize) else {
            continue;
        };
        if edge.vertices[0] != edge.vertices[1]
            && a.pcurve.interval() == Some(edge.interval)
            && edge.uses.len() == 2
            && edge.uses.iter().all(|u| u.face as usize == fi)
        {
            omitted.push(i);
            omitted.push((i + 1) % edges.len());
        }
    }
    omitted.sort_unstable();
    omitted.dedup();
    if edges.len().saturating_sub(omitted.len()) < 3 {
        return Vec::new();
    }
    omitted
}

/// A face's boundary loops, and for each loop node the edge segment that starts there: the
/// edge, and the segment's place along it from its start vertex. `reach`: how near a pole a
/// point of the face is taken as one (see [`poles::Face::pole`]): the tolerance of a vertex
/// of it on a patch side collapsed to within that tolerance, else 0. `lines`: each edge use
/// whose pcurve is a straight line in (u, v) ([`ring_on_boundary`]).
#[derive(Default)]
struct Boundary {
    loops: Vec<seam::Loop>,
    segments: Vec<Vec<(u32, u32)>>,
    lines: Vec<Line>,
    reach: f64,
}

/// An edge use whose pcurve is a straight line in (u, v): its nodes in loop order, both ends
/// included, and the parameter line it lies on where it lies on one, as its pcurve's two points
/// give it (the direction whose parameter they share, bit for bit, and that parameter): a circle
/// of a sphere, a cone or a cylinder. Uses on one parameter line are one straight line by
/// construction, whatever the rounding of their nodes, where a vertex between them took
/// another edge's parameters.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Line {
    pub(crate) nodes: Vec<Vec3>,
    pub(crate) on: Option<(usize, u64)>,
}

#[cfg(test)]
impl Line {
    /// A straight edge use's nodes, on no parameter line known.
    pub(crate) fn new(nodes: Vec<Vec3>) -> Self {
        Line { nodes, on: None }
    }
}

/// Edges are sampled to the chord tolerance each on its own, so where two curves of one face
/// run closer than their chords sag (the two arcs of a thin lune, a sliver cap between two
/// cylinders), the chords may cross although the curves do not, and no triangulation follows
/// such a boundary. The edge segments whose chords cross another of the face (in its loop or
/// another, see [`tangle::crossing`]) are split at their crossing fractions, on the edge,
/// so every face of the edge gets the new nodes; the faces of every edge split are checked again,
/// until no chords cross. Where two curves touch a hair apart, their nodes there are made one
/// point first (see [`touching_nodes`]). Boundaries that still cross after [`MAX_UNTANGLE`]
/// rounds, or would put more than [`edges::MAX_EDGE_NODES`] on an edge, are an error naming the face and edges.
/// `only`: the faces looked at first (every face where `None`); every face of an edge split is
/// looked at again, whichever it is.
#[allow(clippy::too_many_arguments)]
fn untangle(
    b: &brep::Brep,
    evals: &[poles::Face],
    edge_faces: &[Vec<usize>],
    tol: impl size::ChordAt,
    nodes: &mut [edges::Nodes],
    boundaries: &mut [Boundary],
    face_boundary: &(dyn Fn(usize, &[edges::Nodes]) -> Result<Boundary> + Sync),
    why: &mut [Option<TessError>],
    only: Option<&[usize]>,
) -> Result<Vec<(usize, String)>> {
    // An edge that cannot be split further (it has all the nodes an edge may have) leaves out
    // the faces it bounds, each naming it; so does a face whose boundary cannot then be read.
    let refuse = |fi: usize, e: &TessError, why: &mut [Option<TessError>]| {
        if let (Some(slot @ None), Some(f)) = (why.get_mut(fi), b.faces.get(fi)) {
            *slot = Some(unsupported(format!(
                "face {fi} ({}): {}",
                kind(&f.surface),
                detail(e)
            )));
        }
    };
    let crossing = |fi: usize, fb: &Boundary| -> Vec<(u32, u32)> {
        let Some(s) = evals.get(fi) else {
            return Vec::new();
        };
        tangle::crossing(s, fb.reach, &fb.loops)
            .into_iter()
            .filter_map(|(l, k)| fb.segments.get(l)?.get(k).copied())
            .collect()
    };
    let indexed: Vec<usize> = (0..boundaries.len()).collect();
    let curved = evals
        .iter()
        .filter(|e| !matches!(***e, EvalSurface::Plane { .. }))
        .count();
    let mut left_out: Vec<bool> = why.iter().map(Option::is_some).collect();
    if let Some(only) = only {
        let mut looked = vec![false; left_out.len()];
        for &fi in only {
            if let Some(l) = looked.get_mut(fi) {
                *l = true;
            }
        }
        for (l, k) in left_out.iter_mut().zip(looked) {
            *l = *l || !k;
        }
    }
    let found: Vec<Vec<(u32, u32)>> = crate::par::map(
        "boundary crossings",
        &indexed,
        curved >= PARALLEL_FACES,
        |&fi| {
            if left_out.get(fi).copied().unwrap_or(false) {
                return Ok(Vec::new());
            }
            Ok(boundaries
                .get(fi)
                .map_or_else(Vec::new, |fb| crossing(fi, fb)))
        },
    )
    .into_iter()
    .collect::<Result<_>>()?;
    let mut tangled: Vec<(usize, Vec<(u32, u32)>)> = found
        .into_iter()
        .enumerate()
        .filter(|(_, c)| !c.is_empty())
        .collect();
    for round in 0..=MAX_UNTANGLE {
        if tangled.is_empty() {
            return Ok(Vec::new());
        }
        if round == MAX_UNTANGLE {
            // Refinement cannot part two curves that touch or cross: where they come within the chord
            // tolerance of each other, they share nodes.
            let faces: Vec<usize> = tangled.iter().map(|(fi, _)| *fi).collect();
            let tangled = snap_touches(
                evals,
                edge_faces,
                tol,
                nodes,
                boundaries,
                face_boundary,
                &faces,
                why,
            )?;
            // Each face still crossing, with why: planned leniently, and named (`plan_or_fill`).
            return Ok(tangled
                .iter()
                .map(|(fi, c)| {
                    let mut es: Vec<u32> = c.iter().map(|(e, _)| *e).collect();
                    es.sort_unstable();
                    es.dedup();
                    let kind = b.faces.get(*fi).map_or("?", |f| kind(&f.surface));
                    (*fi, format!("face {fi} ({kind}): boundary crosses itself: edges {es:?} run closer together than their chords can follow after {MAX_UNTANGLE} refinements"))
                })
                .collect());
        }
        // Keep the event's position. A crossing arbitrarily near an end can survive every
        // midpoint split; evaluating the curve at the event parts its chords directly. The
        // loop may traverse the edge backwards, while edge parameters always increase.
        let faces: Vec<usize> = tangled.iter().map(|(fi, _)| *fi).collect();
        let mut redo: Vec<usize> = Vec::new();
        // Two curves touching a hair apart become one point first; what still crosses is split
        // in the next round.
        let welds = touching_nodes(&faces, boundaries, evals, nodes, tol);
        let welded = !welds.is_empty();
        let split = if welds.is_empty() {
            crossing_parameters(&faces, boundaries, evals, nodes)
        } else {
            std::collections::BTreeMap::new()
        };
        for ((e, i), to) in welds {
            let Some(n) = nodes.get_mut(e as usize) else {
                continue;
            };
            if let (Some(slot), Some(&t)) = (n.points.get_mut(i), n.params.get(i)) {
                *slot = to;
                if !n.snapped.contains(&t) {
                    n.snapped.push(t);
                }
            }
            redo.extend(edge_faces.get(e as usize).into_iter().flatten().copied());
        }
        // A face whose crossings wait for this round's welds is looked at again in the next.
        if welded {
            redo.extend(faces.iter().copied());
        }
        for (e, ts) in split {
            let Some(slot) = nodes.get_mut(e as usize) else {
                continue;
            };
            if let Err(err) = edges::insert_crossings(b, e as usize, slot, &ts) {
                for &fi in edge_faces.get(e as usize).into_iter().flatten() {
                    refuse(fi, &err, why);
                }
                continue;
            }
            redo.extend(edge_faces.get(e as usize).into_iter().flatten().copied());
        }
        redo.sort_unstable();
        redo.dedup();
        tangled.clear();
        for fi in redo {
            if why.get(fi).is_some_and(Option::is_some) {
                continue;
            }
            let fb = match face_boundary(fi, nodes) {
                Ok(fb) => fb,
                Err(err) => {
                    if let Some(slot @ None) = why.get_mut(fi) {
                        *slot = Some(err);
                    }
                    continue;
                }
            };
            let c = crossing(fi, &fb);
            if let Some(slot) = boundaries.get_mut(fi) {
                *slot = fb;
            }
            if !c.is_empty() {
                tangled.push((fi, c));
            }
        }
    }
    Ok(Vec::new())
}

/// One parameter per physical event, independent of the number or traversal of its faces.
/// The first reporting face in index order supplies the event's metric. Its parameter is
/// computed once, under the directed pair of edge-segment identities, and reused by every
/// face. Touch events also identify which node of the other segment lies on this one.
fn crossing_parameters(
    faces: &[usize],
    boundaries: &[Boundary],
    evals: &[poles::Face],
    nodes: &[edges::Nodes],
) -> std::collections::BTreeMap<u32, Vec<f64>> {
    let mut faces = faces.to_vec();
    faces.sort_unstable();
    let mut events = std::collections::BTreeMap::new();
    for fi in faces {
        let (Some(fb), Some(s)) = (boundaries.get(fi), evals.get(fi)) else {
            continue;
        };
        for event in tangle::events(s, fb.reach, &fb.loops) {
            let segment = |(l, k): (usize, usize)| fb.segments.get(l)?.get(k).copied();
            let (Some(at @ (e, j)), Some(other @ (oe, oj))) =
                (segment(event.at), segment(event.other))
            else {
                continue;
            };
            let (Some(n), Some(on)) = (nodes.get(e as usize), nodes.get(oe as usize)) else {
                continue;
            };
            let (Some(&t), Some(&u)) = (n.params.get(j as usize), n.params.get(j as usize + 1))
            else {
                continue;
            };
            let Some(start) = fb
                .loops
                .get(event.at.0)
                .and_then(|lp| lp.pts.get(event.at.1))
            else {
                continue;
            };
            let forward = n.points.get(j as usize) == Some(start);
            let end = if let Some(end) = event.end {
                let Some(other_start) = fb
                    .loops
                    .get(event.other.0)
                    .and_then(|lp| lp.pts.get(event.other.1))
                else {
                    continue;
                };
                let other_forward = on.points.get(oj as usize) == Some(other_start);
                Some(
                    oj + if other_forward {
                        end as u32
                    } else {
                        1 - end as u32
                    },
                )
            } else {
                None
            };
            events.entry((at, other, end)).or_insert_with(|| {
                let f = if forward {
                    event.fraction
                } else {
                    1.0 - event.fraction
                };
                t + f * (u - t)
            });
        }
    }
    let mut split: std::collections::BTreeMap<u32, Vec<f64>> = std::collections::BTreeMap::new();
    for (((e, _), _, _), t) in events {
        split.entry(e).or_default().push(t);
    }
    split
}

/// The nodes of the faces `faces` where two of their curves touch a hair apart (tangent at one
/// point, a rounding or a few nanometres off it, as two round holes touching): a node of one edge
/// on a chord of another (see [`tangle::events`]), within `tol` of that chord's end node.
/// Splitting the chord there puts a node on the other edge a rounding from that node: one point
/// in space, two in the face's (u, v), and no triangulation follows both. The two nodes are one
/// point instead, as where the curves touch exactly: the node of the higher edge (or the one not
/// at a vertex) takes the other's point, and is marked snapped (see [`edges::snap`]), so the
/// face's boundary passes that point of its (u, v) twice, a pinch, as at a vertex two loops share.
/// A node another one takes the point of keeps its own. Each move: (edge, node) and the point.
fn touching_nodes(
    faces: &[usize],
    boundaries: &[Boundary],
    evals: &[poles::Face],
    nodes: &[edges::Nodes],
    tol: impl size::ChordAt,
) -> std::collections::BTreeMap<(u32, usize), Vec3> {
    let mut faces = faces.to_vec();
    faces.sort_unstable();
    let inner = |n: &edges::Nodes, k: usize| k > 0 && k + 1 < n.points.len();
    // Each move: the node moved, the node whose point it takes, and that point.
    let mut moves: Vec<((u32, usize), (u32, usize), Vec3)> = Vec::new();
    for fi in faces {
        let (Some(fb), Some(s)) = (boundaries.get(fi), evals.get(fi)) else {
            continue;
        };
        for event in tangle::events(s, fb.reach, &fb.loops) {
            let Some(end) = event.end else { continue };
            let segment = |(l, k): (usize, usize)| fb.segments.get(l)?.get(k).copied();
            let (Some((e, j)), Some((oe, oj))) = (segment(event.at), segment(event.other)) else {
                continue;
            };
            let (Some(n), Some(on)) = (nodes.get(e as usize), nodes.get(oe as usize)) else {
                continue;
            };
            let Some(other_start) = fb
                .loops
                .get(event.other.0)
                .and_then(|lp| lp.pts.get(event.other.1))
            else {
                continue;
            };
            let other_forward = on.points.get(oj as usize) == Some(other_start);
            let o = oj as usize + if other_forward { end } else { 1 - end };
            let Some(&q) = on.points.get(o) else { continue };
            let j = j as usize;
            let Some((i, p)) = [j, j + 1]
                .into_iter()
                .filter_map(|i| n.points.get(i).map(|p| (i, *p)))
                .min_by(|a, b| a.1.dist(q).total_cmp(&b.1.dist(q)))
            else {
                continue;
            };
            if e == oe || p == q || !(p.dist(q) <= tol.near(p, 0.0)) {
                continue;
            }
            match (inner(n, i), inner(on, o)) {
                (true, true) if e > oe => moves.push(((e, i), (oe, o), q)),
                (_, true) => moves.push(((oe, o), (e, i), p)),
                (true, false) => moves.push(((e, i), (oe, o), q)),
                (false, false) => {}
            }
        }
    }
    let from: std::collections::BTreeSet<(u32, usize)> = moves.iter().map(|m| m.0).collect();
    let mut out = std::collections::BTreeMap::new();
    for (node, to, point) in moves {
        if !from.contains(&to) {
            out.entry(node).or_insert(point);
        }
    }
    out
}

/// Rounds of [`snap_touches`] before a face that still crosses itself is refused.
const MAX_SNAP: u32 = 8;

/// The faces `faces` whose boundaries cross themselves where two curves touch or cross (halving
/// their chords does not part them, see [`untangle`]), with every node that lies within the chord
/// tolerance `tol` of a crossing chord of another edge put onto that edge as well (see
/// [`edges::snap`]): the two edges share the point, the face's boundary passes it twice (a pinch,
/// as at a vertex two loops share), and the chords meet there instead of crossing. Where the
/// curves run within the tolerance of each other for a stretch (a sliver between two touches),
/// the nodes on either side are shared in turn, so the boundary runs out and back along one
/// polyline there: a slit, which bounds the face on neither side. A node is not snapped where the
/// pinch would turn part of its loop inside out by more than the tolerance (two curves crossing
/// at an angle: the boundary is wrong there, not within the tolerance). Every face of a changed
/// edge has its boundary built again, except one already left out (`why`). Returns the faces whose boundaries still cross, with the
/// crossing segments.
#[allow(clippy::too_many_arguments)]
fn snap_touches(
    evals: &[poles::Face],
    edge_faces: &[Vec<usize>],
    tol: impl size::ChordAt,
    nodes: &mut [edges::Nodes],
    boundaries: &mut [Boundary],
    face_boundary: &(dyn Fn(usize, &[edges::Nodes]) -> Result<Boundary> + Sync),
    faces: &[usize],
    why: &[Option<TessError>],
) -> Result<Vec<(usize, Vec<(u32, u32)>)>> {
    let crossing = |fi: usize, fb: &Boundary| -> Vec<(usize, usize)> {
        let Some(s) = evals.get(fi) else {
            return Vec::new();
        };
        tangle::crossing(s, fb.reach, &fb.loops)
    };
    let mut tangled: Vec<usize> = faces.to_vec();
    for _ in 0..MAX_SNAP {
        // In edge order, so the first edge that cannot take its nodes is the same every run.
        let mut add: std::collections::BTreeMap<u32, Vec<(f64, Vec3)>> =
            std::collections::BTreeMap::new();
        for &fi in &tangled {
            let Some(fb) = boundaries.get(fi) else {
                continue;
            };
            for (l, k) in crossing(fi, fb) {
                let Some(&(e, j)) = fb.segments.get(l).and_then(|s| s.get(k)) else {
                    continue;
                };
                if let Some((t, p)) = touch(fb, nodes, (l, k), (e, j), tol) {
                    add.entry(e).or_default().push((t, p));
                }
            }
        }
        if add.is_empty() {
            break;
        }
        let mut redo: Vec<usize> = Vec::new();
        for (e, points) in &add {
            let Some(slot) = nodes.get_mut(*e as usize) else {
                continue;
            };
            if !can_snap_within_cap(slot, points) {
                continue;
            }
            let before_len = slot.points.len();
            edges::snap(*e as usize, slot, points)?;
            if slot.points.len() > before_len {
                redo.extend(edge_faces.get(*e as usize).into_iter().flatten().copied());
            }
        }
        if redo.is_empty() {
            break;
        }
        redo.extend(tangled.iter().copied());
        redo.sort_unstable();
        redo.dedup();
        tangled.clear();
        for fi in redo {
            // A face already left out keeps its reason, as in [`untangle`]'s rounds.
            if why.get(fi).is_some_and(Option::is_some) {
                continue;
            }
            let fb = face_boundary(fi, nodes)?;
            let crosses = !crossing(fi, &fb).is_empty();
            if let Some(slot) = boundaries.get_mut(fi) {
                *slot = fb;
            }
            if crosses {
                tangled.push(fi);
            }
        }
        if tangled.is_empty() {
            return Ok(Vec::new());
        }
    }
    Ok(tangled
        .into_iter()
        .filter_map(|fi| {
            let fb = boundaries.get(fi)?;
            let c: Vec<(u32, u32)> = crossing(fi, fb)
                .into_iter()
                .filter_map(|(l, k)| fb.segments.get(l)?.get(k).copied())
                .collect();
            (!c.is_empty()).then_some((fi, c))
        })
        .collect())
}

/// The node of face boundary `fb` nearest the crossing chord `at` (loop, node) of its boundary,
/// segment `seg` (edge, segment from its start) of that edge, within `tol` of the chord strictly
/// between its ends, on another edge, and not yet on this one; with the parameter on the edge
/// where it projects onto the chord. `None` when there is none, or snapping it would turn part
/// of its loop inside out by more than the tolerance (see [`snap_touches`]).
fn touch(
    fb: &Boundary,
    nodes: &[edges::Nodes],
    at: (usize, usize),
    seg: (u32, u32),
    tol: impl size::ChordAt,
) -> Option<(f64, Vec3)> {
    let (e, j) = seg;
    let n = nodes.get(e as usize)?;
    let j = j as usize;
    let (a, c) = (*n.points.get(j)?, *n.points.get(j + 1)?);
    let (ta, tc) = (*n.params.get(j)?, *n.params.get(j + 1)?);
    let ac = c - a;
    let len2 = ac.dot(ac);
    if !(len2 > 0.0) {
        return None;
    }
    let tol = tol.near((a + c) * 0.5, 0.5 * a.dist(c));
    let mut best: Option<(f64, f64, Vec3)> = None;
    for (l, lp) in fb.loops.iter().enumerate() {
        let segs = fb.segments.get(l)?;
        let m = lp.pts.len();
        for (k, &p) in lp.pts.iter().enumerate() {
            // The node's edges: the segment starting at it and the one ending there.
            let edges_at = [
                segs.get(k).map(|s| s.0),
                segs.get((k + m - 1) % m).map(|s| s.0),
            ];
            if edges_at.contains(&Some(e)) {
                continue;
            }
            let f = (p - a).dot(ac) / len2;
            let d = p.dist_to_segment(a, c);
            let t = ta + f * (tc - ta);
            if !(f > 0.0 && f < 1.0 && t > ta && t < tc && p != a && p != c && d <= tol)
                || best.is_some_and(|(bd, _, _)| bd <= d)
            {
                continue;
            }
            // Asked last: it reads every node of the edge, and an edge split at its crossings
            // may have thousands, against every node of the face (#29441).
            if n.points.contains(&p) {
                continue;
            }
            if l == at.0 && inside_out(lp, at.1, k, tol) {
                continue;
            }
            best = Some((d, t, p));
        }
    }
    best.map(|(_, t, p)| (t, p))
}

/// Whether pinching loop `lp` at node `k` and a new node (the same point) on its chord from node
/// `at` would turn either part inside out by more than `tol`: a part whose winding in (u, v) is
/// against the loop's, and whose area is more than `tol` across (twice its area in 3D over its
/// length).
fn inside_out(lp: &seam::Loop, at: usize, k: usize, tol: f64) -> bool {
    let m = lp.uv.len();
    if m < 3 {
        return false;
    }
    // The two parts: from the node after the chord's start round to `k`, and from `k` round to the
    // chord's start.
    let part = |from: usize, to: usize| -> Vec<usize> {
        let mut out = Vec::new();
        let mut i = from % m;
        loop {
            out.push(i);
            if i == to % m || out.len() > m {
                break;
            }
            i = (i + 1) % m;
        }
        out
    };
    let whole = area2(&lp.uv);
    [part(at + 1, k), part(k, at)].iter().any(|ids| {
        let uv: Vec<[f64; 2]> = ids.iter().filter_map(|&i| lp.uv.get(i).copied()).collect();
        let pts: Vec<Vec3> = ids.iter().filter_map(|&i| lp.pts.get(i).copied()).collect();
        if uv.len() < 3 || area2(&uv) * whole >= 0.0 {
            return false;
        }
        // Newell's vector: twice the area of the polygon in 3D.
        let twice = pts
            .iter()
            .zip(pts.iter().cycle().skip(1))
            .fold(Vec3::ZERO, |acc, (p, q)| acc + p.cross(*q))
            .len();
        let length: f64 = pts
            .iter()
            .zip(pts.iter().cycle().skip(1))
            .map(|(p, q)| p.dist(*q))
            .sum();
        twice > tol * length
    })
}

/// Winding number of closed 2D polygon `poly` around point `pt`.
fn winding_number(poly: &[[f64; 2]], pt: [f64; 2]) -> i32 {
    let n = poly.len();
    let mut wn = 0i32;
    let is_left = |a: [f64; 2], b: [f64; 2], p: [f64; 2]| {
        (b[0] - a[0]) * (p[1] - a[1]) - (p[0] - a[0]) * (b[1] - a[1])
    };
    for k in 0..n {
        let (Some(&a), Some(&b)) = (poly.get(k), poly.get((k + 1) % n)) else {
            continue;
        };
        if a[1] <= pt[1] {
            if b[1] > pt[1] && is_left(a, b, pt) > 0.0 {
                wn += 1;
            }
        } else if b[1] <= pt[1] && is_left(a, b, pt) < 0.0 {
            wn -= 1;
        }
    }
    wn
}

/// Whether snapping `points` into edge `slot` keeps its node count within [`edges::MAX_EDGE_NODES`]
/// after filtering and parameter deduplication (matching [`edges::snap`]).
fn can_snap_within_cap(slot: &edges::Nodes, points: &[(f64, Vec3)]) -> bool {
    let mut params: Vec<f64> = points
        .iter()
        .filter(|(t, p)| t.is_finite() && p.is_finite())
        .map(|(t, _)| *t)
        .collect();
    params.sort_unstable_by(f64::total_cmp);
    params.dedup();
    slot.points.len().saturating_add(params.len()) <= edges::MAX_EDGE_NODES
}

/// Strictly interior point of simple polygon `poly` via horizontal scanline across vertex `y`-gaps.
fn interior_point(poly: &[[f64; 2]]) -> Option<[f64; 2]> {
    let n = poly.len();
    if n < 3 || poly.iter().any(|p| !p[0].is_finite() || !p[1].is_finite()) {
        return None;
    }
    if n == 3 {
        let (a, b, c) = (poly.first()?, poly.get(1)?, poly.get(2)?);
        let pt = [(a[0] + b[0] + c[0]) / 3.0, (a[1] + b[1] + c[1]) / 3.0];
        return (pt[0].is_finite() && pt[1].is_finite() && winding_number(poly, pt) != 0)
            .then_some(pt);
    }
    let mut ys: Vec<f64> = poly.iter().map(|p| p[1]).collect();
    ys.sort_unstable_by(f64::total_cmp);
    ys.dedup();
    let mut gaps: Vec<(f64, f64)> = ys
        .windows(2)
        .filter_map(|w| if let &[a, b] = w { Some((a, b)) } else { None })
        .collect();
    gaps.sort_by(|a, b| (b.1 - b.0).total_cmp(&(a.1 - a.0)));
    for (y_lo, y_hi) in gaps {
        let y = 0.5 * (y_lo + y_hi);
        if !(y_lo < y && y < y_hi && y.is_finite()) {
            continue;
        }
        let mut xs: Vec<f64> = Vec::new();
        for k in 0..n {
            let (Some(&a), Some(&b)) = (poly.get(k), poly.get((k + 1) % n)) else {
                continue;
            };
            let crosses = (a[1] <= y && b[1] > y) || (b[1] <= y && a[1] > y);
            if crosses {
                let x = a[0] + ((y - a[1]) / (b[1] - a[1])) * (b[0] - a[0]);
                if x.is_finite() {
                    xs.push(x);
                }
            }
        }
        xs.sort_unstable_by(f64::total_cmp);
        let mut spans: Vec<(f64, f64)> = xs
            .windows(2)
            .filter_map(|w| match w {
                &[x0, x1] if x1 > x0 => Some((x0, x1)),
                _ => None,
            })
            .collect();
        spans.sort_by(|a, b| (b.1 - b.0).total_cmp(&(a.1 - a.0)));
        for (x0, x1) in spans {
            let x = 0.5 * (x0 + x1);
            if x.is_finite() && winding_number(poly, [x, y]) != 0 {
                return Some([x, y]);
            }
        }
    }
    None
}

/// Non-crossing exterior sub-tolerance pinched sub-cycles of `fb` whose `(u, v)` winding opposes
/// their own loop's area. Excludes valid slit-connected holes (`winding_number != 0` relative to
/// sibling cycles) and cycles wider than `tol` across.
fn inverted_exterior_pinch_cycles(
    s: &poles::Face,
    fb: &Boundary,
    tol: impl size::ChordAt,
) -> Vec<(usize, Vec<usize>)> {
    let dom = uv::domain(s);
    let pole = |q: [f64; 2]| (0..2).any(|d| s.pole(q, d, fb.reach));
    let uv_key = |q: [f64; 2]| [(q[0] + 0.0).to_bits(), (q[1] + 0.0).to_bits()];
    let mut out: Vec<(usize, Vec<usize>)> = Vec::new();
    for (li, lp) in fb.loops.iter().enumerate() {
        let n = lp.uv.len();
        if n < 4 || lp.uv.iter().any(|q| !q[0].is_finite() || !q[1].is_finite()) {
            continue;
        }
        if dom
            .period
            .into_iter()
            .enumerate()
            .any(|(d, per)| per.is_some_and(|p| seam::drift(lp, d, p).abs() > 0.5 * p))
        {
            continue;
        }
        let whole = area2(&lp.uv);
        if !whole.is_finite() || whole == 0.0 {
            continue;
        }
        let mut stack: Vec<(usize, [u64; 2])> = Vec::with_capacity(n);
        let mut on_stack: HashMap<[u64; 2], usize> = HashMap::with_capacity(n);
        let mut cycles: Vec<Vec<usize>> = Vec::new();
        for k in 0..n {
            let Some(&q) = lp.uv.get(k) else { continue };
            let key = uv_key(q);
            if let Some(&pos) = on_stack.get(&key) {
                let popped: Vec<(usize, [u64; 2])> = stack.drain(pos..).collect();
                for &(_, pk) in &popped {
                    on_stack.remove(&pk);
                }
                if popped.len() >= 3 {
                    cycles.push(popped.into_iter().map(|(idx, _)| idx).collect());
                }
                on_stack.insert(key, stack.len());
                stack.push((k, key));
            } else {
                on_stack.insert(key, stack.len());
                stack.push((k, key));
            }
        }
        if stack.len() >= 3 {
            cycles.push(stack.into_iter().map(|(idx, _)| idx).collect());
        }
        if cycles.len() <= 1 {
            continue;
        }
        let cycle_uvs: Vec<Vec<[f64; 2]>> = cycles
            .iter()
            .map(|cyc| cyc.iter().filter_map(|&k| lp.uv.get(k).copied()).collect())
            .collect();
        for (ci, (cyc, sub_uv)) in cycles.iter().zip(&cycle_uvs).enumerate() {
            if sub_uv.len() < 3 || sub_uv.iter().any(|&q| pole(q)) {
                continue;
            }
            if !(area2(sub_uv) * whole < 0.0) {
                continue;
            }
            let Some(pt) = interior_point(sub_uv) else {
                continue;
            };
            let w_others: i32 = cycle_uvs
                .iter()
                .enumerate()
                .filter(|(oi, _)| *oi != ci)
                .map(|(_, u)| winding_number(u, pt))
                .sum();
            if w_others != 0 {
                continue;
            }
            let pts: Vec<Vec3> = cyc.iter().filter_map(|&k| lp.pts.get(k).copied()).collect();
            let twice = pts
                .iter()
                .zip(pts.iter().cycle().skip(1))
                .fold(Vec3::ZERO, |acc, (p, q)| acc + p.cross(*q))
                .len();
            let length: f64 = pts
                .iter()
                .zip(pts.iter().cycle().skip(1))
                .map(|(p, q)| p.dist(*q))
                .sum();
            // A closed line lies within half its length of any point of it.
            if pts.first().is_none_or(|p| twice > tol.near(*p, 0.5 * length) * length) {
                continue;
            }
            out.push((li, cyc.clone()));
        }
    }
    out
}

/// Snap any remaining sub-tolerance exterior inverted pinch cycles onto the opposing coarse
/// chord's edge via [`edges::snap`], never splitting curves or refusing faces.
#[allow(clippy::too_many_arguments)]
fn snap_inverted_pinches(
    evals: &[poles::Face],
    edge_faces: &[Vec<usize>],
    tol: impl size::ChordAt,
    nodes: &mut [edges::Nodes],
    boundaries: &mut [Boundary],
    face_boundary: &(dyn Fn(usize, &[edges::Nodes]) -> Result<Boundary> + Sync),
    initial_faces: &[usize],
    why: &[Option<TessError>],
) -> Result<()> {
    let mut active: Vec<usize> = initial_faces
        .iter()
        .copied()
        .filter(|&fi| !why.get(fi).is_some_and(Option::is_some))
        .collect();
    active.sort_unstable();
    active.dedup();
    for _ in 0..MAX_SNAP {
        let mut add: std::collections::BTreeMap<u32, Vec<(f64, Vec3)>> =
            std::collections::BTreeMap::new();
        for &fi in &active {
            let (Some(fb), Some(s)) = (boundaries.get(fi), evals.get(fi)) else {
                continue;
            };
            for (li, cyc) in inverted_exterior_pinch_cycles(s, fb, tol) {
                if let Some((e, snaps)) = touch_inverted_cycle(fb, nodes, li, &cyc, tol) {
                    add.entry(e).or_default().extend(snaps);
                }
            }
        }
        if add.is_empty() {
            break;
        }
        let mut redo: Vec<usize> = Vec::new();
        for (e, points) in &add {
            let Some(slot) = nodes.get_mut(*e as usize) else {
                continue;
            };
            if !can_snap_within_cap(slot, points) {
                continue;
            }
            let before_len = slot.points.len();
            edges::snap(*e as usize, slot, points)?;
            if slot.points.len() > before_len {
                redo.extend(edge_faces.get(*e as usize).into_iter().flatten().copied());
            }
        }
        if redo.is_empty() {
            break;
        }
        redo.extend(active.iter().copied());
        redo.sort_unstable();
        redo.dedup();
        active.clear();
        for fi in redo {
            if why.get(fi).is_some_and(Option::is_some) {
                continue;
            }
            let fb = face_boundary(fi, nodes)?;
            let still = evals
                .get(fi)
                .is_some_and(|s| !inverted_exterior_pinch_cycles(s, &fb, tol).is_empty());
            if let Some(slot) = boundaries.get_mut(fi) {
                *slot = fb;
            }
            if still {
                active.push(fi);
            }
        }
        if active.is_empty() {
            break;
        }
    }
    Ok(())
}

/// For [`snap_inverted_pinches`]: find the longest chord of an inverted pinch cycle whose
/// opposite nodes on another edge lie within `tol` strictly inside it, and return the snap
/// targets on that edge.
fn touch_inverted_cycle(
    fb: &Boundary,
    nodes: &[edges::Nodes],
    li: usize,
    cyc: &[usize],
    tol: impl size::ChordAt,
) -> Option<(u32, Vec<(f64, Vec3)>)> {
    let lp = fb.loops.get(li)?;
    let segs = fb.segments.get(li)?;
    let m = lp.pts.len();
    if m == 0 {
        return None;
    }
    let pt_key = |q: Vec3| [(q.x + 0.0).to_bits(), (q.y + 0.0).to_bits(), (q.z + 0.0).to_bits()];
    // Index each receiving edge's existing points once for O(log n) membership tests.
    let mut edge_pts: HashMap<u32, Vec<[u64; 3]>> = HashMap::new();
    for &k in cyc {
        if let Some(&(e, _)) = segs.get(k) {
            edge_pts.entry(e).or_insert_with(|| {
                let mut keys: Vec<[u64; 3]> = nodes
                    .get(e as usize)
                    .into_iter()
                    .flat_map(|n| n.points.iter().copied())
                    .map(pt_key)
                    .collect();
                keys.sort_unstable();
                keys.dedup();
                keys
            });
        }
    }
    // Sort finite cycle nodes by `x` so each chord checks only points within `tol` of its bounds.
    let mut cands: Vec<(Vec3, [Option<u32>; 2], [u64; 3], usize)> = Vec::with_capacity(cyc.len());
    for (pos, &o) in cyc.iter().enumerate() {
        let p = *lp.pts.get(o)?;
        if !p.is_finite() {
            continue;
        }
        let edges_at = [
            segs.get(o).map(|s| s.0),
            segs.get((o + m - 1) % m).map(|s| s.0),
        ];
        cands.push((p, edges_at, pt_key(p), pos));
    }
    cands.sort_unstable_by(|x, y| x.0.x.total_cmp(&y.0.x).then_with(|| x.3.cmp(&y.3)));

    let mut best: Option<(f64, u32, u32, Vec<(f64, Vec3)>)> = None;
    for &k in cyc {
        let &(e, j) = segs.get(k)?;
        let n = nodes.get(e as usize)?;
        let ju = j as usize;
        let (a, c) = (*n.points.get(ju)?, *n.points.get(ju + 1)?);
        let (ta, tc) = (*n.params.get(ju)?, *n.params.get(ju + 1)?);
        let ac = c - a;
        let len2 = ac.dot(ac);
        if !(len2 > 0.0) {
            continue;
        }
        let tol = tol.near((a + c) * 0.5, 0.5 * a.dist(c));
        let existing = edge_pts.get(&e);
        let slice = if tol.is_finite() && tol >= 0.0 {
            let pad = tol * (1.0 + 1e-12) + 1e-12 * a.x.abs().max(c.x.abs()).max(1.0);
            let min_x = a.x.min(c.x) - pad;
            let max_x = a.x.max(c.x) + pad;
            let lo = cands.partition_point(|cand| cand.0.x < min_x);
            let hi = cands.partition_point(|cand| cand.0.x <= max_x);
            cands.get(lo..hi).unwrap_or(&[])
        } else {
            cands.as_slice()
        };
        let min_y = a.y.min(c.y) - tol;
        let max_y = a.y.max(c.y) + tol;
        let min_z = a.z.min(c.z) - tol;
        let max_z = a.z.max(c.z) + tol;
        let mut hits: Vec<(usize, f64, Vec3)> = Vec::new();
        for &(p, edges_at, ref pkey, pos) in slice {
            if p.y < min_y || p.y > max_y || p.z < min_z || p.z > max_z {
                continue;
            }
            if edges_at.contains(&Some(e))
                || existing.is_some_and(|keys| keys.binary_search(pkey).is_ok())
            {
                continue;
            }
            let f = (p - a).dot(ac) / len2;
            let d = p.dist_to_segment(a, c);
            let t = ta + f * (tc - ta);
            if f > 0.0 && f < 1.0 && t > ta && t < tc && p != a && p != c && d <= tol {
                hits.push((pos, t, p));
            }
        }
        hits.sort_unstable_by_key(|h| h.0);
        let mut snaps: Vec<(f64, Vec3)> = Vec::with_capacity(hits.len());
        for (_, t, p) in hits {
            if !snaps.iter().any(|(_, q)| *q == p) {
                snaps.push((t, p));
            }
        }
        if !snaps.is_empty()
            && best
                .as_ref()
                .is_none_or(|&(bl2, be, bj, _)| len2.total_cmp(&bl2).then_with(|| (be, bj).cmp(&(e, j))).is_gt())
        {
            best = Some((len2, e, j, snaps));
        }
    }
    best.map(|(_, e, _, snaps)| (e, snaps))
}

/// Segments an edge loop needs to enclose an area in its face's (u, v).
const MIN_LOOP_SEGMENTS: usize = 3;

/// Every edge loop with fewer than [`MIN_LOOP_SEGMENTS`] segments has its edges' segments halved
/// until it has them: two short arcs (a lens), each within the chord tolerance and so one
/// segment, would otherwise be two chords on one line, a boundary of no area. The new nodes are
/// on the edges' curves and shared by every face that runs them, as all edge nodes are.
fn split_thin_loops(b: &brep::Brep, nodes: &mut [edges::Nodes]) -> Vec<(usize, TessError)> {
    let mut failed: Vec<(usize, TessError)> = Vec::new();
    for f in &b.faces {
        for l in &f.loops {
            let Loop::Edges { edges: uses } = l else {
                continue;
            };
            let mut es: Vec<usize> = uses.iter().map(|u| u.edge as usize).collect();
            es.sort_unstable();
            es.dedup();
            let count = |nodes: &[edges::Nodes]| -> usize {
                uses.iter()
                    .map(|u| {
                        nodes
                            .get(u.edge as usize)
                            .map_or(0, |n| n.points.len().saturating_sub(1))
                    })
                    .sum()
            };
            // Each round at least doubles every edge's segments: a few rounds always do.
            for _ in 0..MIN_LOOP_SEGMENTS {
                if count(nodes) >= MIN_LOOP_SEGMENTS {
                    break;
                }
                for &e in &es {
                    if failed.iter().any(|(f, _)| *f == e) {
                        continue;
                    }
                    let Some(slot) = nodes.get_mut(e) else {
                        continue;
                    };
                    let segs: Vec<u32> = (0..slot.points.len().saturating_sub(1))
                        .filter_map(|k| u32::try_from(k).ok())
                        .collect();
                    // An edge that cannot be split further leaves out the faces it bounds.
                    if let Err(why) = edges::split_segments(b, e, slot, &segs) {
                        failed.push((e, why));
                    }
                }
            }
        }
    }
    failed
}

/// Most rounds of halving the steps of [`split_half_period_steps`]: each round at least halves
/// every step it splits, in its curve's parameter, so a pcurve whose closed parameter changes by
/// at most a whole period over the edge needs one round per halving of that span, and 32 rounds
/// take a step to 2^-32 of it (an edge's node budget, [`edges::MAX_EDGE_NODES`], ends any longer
/// run first).
const MAX_STEP_HALVINGS: usize = 32;

/// Every edge whose nodes are a step of half a period or more apart in a closed parameter of a
/// face it bounds, as that face's pcurve of it gives them, has those segments halved on the
/// curve until none is (tangency-labs/solidcraft#43471). Whether a loop winds round a closed
/// direction ([`seam::drift`]) and where it is cut take each step between two nodes the short
/// way round, which is the way the pcurve runs exactly when the step is under half a period
/// (the condition for unwrapping a sampled phase, Itoh, Applied Optics 21 (1982) 2470). An edge
/// passing close by a pole is short in 3D and turns little, so its sag and length rules leave it
/// a single chord, while its pcurve sweeps half the way round the pole: a ball whose pole lies
/// 0.03 mm outside the cylinder it is joined to has such an edge, and its face was taken to wind
/// round the sphere and left out. The nodes are on the edges' curves and shared by every face
/// that runs them, as all edge nodes are. A step at a pole is the pcurve's own (the loop gives a
/// pole node its neighbours' parameter later): it is split like any other.
fn split_half_period_steps(
    b: &brep::Brep,
    evals: &[poles::Face],
    params: &[surface::Params],
    nodes: &mut [edges::Nodes],
) -> Vec<(usize, TessError)> {
    let mut failed: Vec<(usize, TessError)> = Vec::new();
    for ((f, s), map) in b.faces.iter().zip(evals).zip(params) {
        let periods: Vec<(usize, f64)> = uv::domain(s)
            .period
            .into_iter()
            .enumerate()
            .filter_map(|(d, per)| per.filter(|p| p.is_finite() && *p > 0.0).map(|p| (d, p)))
            .collect();
        if periods.is_empty() {
            continue;
        }
        for oe in face_edges(f) {
            let e = oe.edge as usize;
            if failed.iter().any(|(k, _)| *k == e) {
                continue;
            }
            let Some(pcurve) = solidcore_convert::curve2(&oe.pcurve).evaluator() else {
                continue;
            };
            let Some([p0, p1]) = oe.pcurve.interval() else {
                continue;
            };
            let at = |t: f64| pcurve.eval(t.clamp(p0, p1)).map(|q| map.to_eval(q));
            for _ in 0..MAX_STEP_HALVINGS {
                let Some(slot) = nodes.get_mut(e) else {
                    break;
                };
                // A pcurve that does not evaluate is the boundary's to refuse, with its reason.
                let Some(qs) = slot.params.iter().map(|&t| at(t)).collect::<Option<Vec<[f64; 2]>>>() else {
                    break;
                };
                let long: Vec<u32> = qs
                    .windows(2)
                    .enumerate()
                    .filter(|(_, w)| {
                        let (Some(a), Some(c)) = (w.first(), w.get(1)) else {
                            return false;
                        };
                        periods.iter().any(|&(d, per)| (comp(c, d) - comp(a, d)).abs() >= 0.5 * per)
                    })
                    .filter_map(|(k, _)| u32::try_from(k).ok())
                    .collect();
                if long.is_empty() {
                    break;
                }
                let before = slot.params.len();
                if let Err(why) = edges::split_segments(b, e, slot, &long) {
                    failed.push((e, why));
                    break;
                }
                // Segments too short to halve in floating point keep their nodes: no step is
                // shorter for another round.
                if slot.params.len() == before {
                    break;
                }
            }
        }
    }
    failed
}

/// Bounded work for the facet angle: a face whose boundary would get more than
/// [`size::MAX_ANGLE_BOUNDARY`] segments has the curved edges of its small loops sampled again at
/// twice the angle, as often as it takes, down to the tolerance alone (a plate with a thousand
/// small holes is not worth a hundred times the work to draw each hole round). An edge keeps one
/// set of nodes for both its faces, at the coarser of their levels, so every rim of a crowded face
/// gets the same share whatever the order of the faces.
///
/// Only a loop small next to its face (a hole, at most [`SMALL_LOOP`] of the face's extent) is
/// relaxed. A loop that spans its face is the face's own outline: coarser chords there cut across
/// a narrow face, whose triangles then stand on edge (#33085: the strips along an 800 mm ball
/// screw's thread, each one loop of 62 helix edges, got chords of about 47 degrees whose sag, 0.66
/// mm, was the strip's width; 9252 display triangles turned against the surface, against 3229
/// with the outline kept to the angle, nearly all of them slivers under 0.02 mm2).
fn relax_crowded_faces(
    b: &brep::Brep,
    jobs: &[(usize, f64)],
    rules: &size::Rules,
    gaps: &[f64],
    nodes: &mut [edges::Nodes],
) -> Vec<crate::RefusedEdge> {
    let mut kept = Vec::new();
    let Some(turn) = rules.turn else { return kept };
    let boundaries: Vec<Vec<usize>> = b
        .faces
        .iter()
        .map(|f| face_edges(f).map(|oe| oe.edge as usize).collect())
        .collect();
    let curved = |e: usize| {
        b.edges
            .get(e)
            .is_some_and(|e| !matches!(e.curve, Curve::Line { .. }))
    };
    let small = small_loop_edges(b, nodes);
    let mut level: Vec<u8> = vec![0; nodes.len()];
    for l in 1..=size::MAX_RELAX {
        let segments = |e: &usize| {
            nodes
                .get(*e)
                .map_or(0, |n| n.points.len().saturating_sub(1))
        };
        let mut crowded: Vec<usize> = boundaries
            .iter()
            .filter(|es| es.iter().map(segments).sum::<usize>() > MAX_ANGLE_BOUNDARY)
            .flatten()
            .filter(|e| {
                level.get(**e).copied().unwrap_or(0) < l
                    && curved(**e)
                    && small.get(**e).copied().unwrap_or(false)
            })
            .copied()
            .collect();
        crowded.sort_unstable();
        crowded.dedup();
        if crowded.is_empty() {
            break;
        }
        let relaxed = size::Rules {
            turn: turn.relaxed(l),
            focus: rules.focus.map(|f| size::Focus { turn: f.turn.and_then(|t| t.relaxed(l)), ..f }),
            ..*rules
        };
        for e in crowded {
            let Some(&(_, h)) = jobs.get(e) else { continue };
            // A coarser angle lets a chord sag up to the tolerance; on a band narrower than that
            // (a thread's flank) the chords of its two sides would cross and its triangles fold
            // onto each other. Each chord keeps to half the edge's gap to its faces' other edges.
            // `gaps` holds every edge's gap from the nodes before any relaxing.
            let gap = gaps.get(e).copied().unwrap_or_else(|| 2.0 * rules.outside().tol);
            let relaxed = size::Rules {
                tol: relaxed.tol.min((gap * NARROW_SHARE).max(rules.tol * NARROW_FLOOR)),
                focus: relaxed.focus.map(|f| size::Focus { tol: f.tol.min((gap * NARROW_SHARE).max(f.tol * NARROW_FLOOR)), ..f }),
                ..relaxed
            };
            // An edge whose coarser sampling fails, or stops at a bound (its chords there are not
            // split, so they may sag past the band's tolerance), keeps the nodes it has (valid,
            // only finer), named with why.
            if let Some(slot) = nodes.get_mut(e) {
                match edges::sample_edge(b, e, &relaxed, h) {
                    Ok(n) => match stopped(&n) {
                        Some(reason) => kept.push(crate::RefusedEdge { edge: e, reason }),
                        None => *slot = n,
                    },
                    Err(why) => kept.push(crate::RefusedEdge {
                        edge: e,
                        reason: why.to_string(),
                    }),
                }
            }
            if let Some(slot) = level.get_mut(e) {
                *slot = l;
            }
        }
    }
    kept
}

/// The share of a narrow band's width (see [`keep_narrow_faces_open`]) its edges' chords may sag:
/// half, so the chords of its two sides, each sagging toward the other, can't cross.
const NARROW_SHARE: f64 = 1.0 / 2.0;

/// Puts a narrow band's finer sampling `finer` of an edge in place of its first nodes `first`,
/// when it is whole: a pass a bound stopped left part of the edge at its top-level spans, coarser
/// there than the first sampling, though it may hold more nodes in all; and a pass with fewer nodes
/// would take some away from the faces. Either way the edge keeps its first nodes. Returns why,
/// when a bound stopped the pass: the band's finer target is then not met, and is reported as such
/// (a pass with fewer nodes needs no report: the first nodes already sample the edge finer).
fn take_finer(first: &mut edges::Nodes, finer: edges::Nodes) -> Option<String> {
    if let Some(reason) = stopped(&finer) {
        return Some(reason);
    }
    if finer.points.len() >= first.points.len() {
        *first = finer;
    }
    None
}

/// Why a resampling of an edge is not used, when a bound stopped it: which bound, and the sag it
/// left against the tolerance it was asked for.
fn stopped(n: &edges::Nodes) -> Option<String> {
    let (cap, sag, _) = n.capped?;
    Some(format!("its resampling stopped at the {cap:?} bound with a sag of {sag:.3e} against {:.3e}; the edge keeps its earlier nodes", n.tol))
}

/// Edge `edge` named with the bound that stopped its sampling, if one did: its sag is judged
/// against the tolerance the edge was sampled to, a narrow band's finer one included (#33085),
/// never the plan's, which would call a chord within the plan's tolerance but past the edge's
/// own within.
fn capped_edge(edge: usize, n: &edges::Nodes) -> Option<crate::CappedEdge> {
    let (cap, sag, excess) = n.capped?;
    Some(crate::CappedEdge { edge, cap, sag, excess, tol: n.tol, within: n.held || sag <= n.tol })
}

/// The finest chord tolerance a narrow edge is sampled at, as a share of the tolerance (see
/// [`keep_narrow_faces_open`]). A chord's sag on a small arc grows with the square of its length,
/// so a sixteenth of the tolerance asks about four times the segments, and the sampler's halving
/// can round that up to eight (a 45° arc that is one segment at the tolerance takes eight): an
/// estimate of the work a narrow band may add, not a proved bound (it also bounds a crowded
/// face's relaxed tolerance in [`relax_crowded_faces`]). A gap narrower than twice this (a pinch,
/// or a sliver where a chamfer meets a floor as deep as itself) cannot be kept open by any sampling this fine: the
/// edge keeps its first nodes, which mesh that sliver as the faces around it always did.
const NARROW_FLOOR: f64 = 1.0 / 16.0;

/// The chord a narrow band's edge, `gap` from the face's next one, keeps to where the tolerance is
/// `tol`: [`NARROW_SHARE`] of the gap. `None` where the band is too wide to fold at that tolerance, or
/// too narrow for the finest sampling to keep open (see [`NARROW_FLOOR`]).
fn narrow_chord(gap: f64, tol: f64) -> Option<f64> {
    let own = gap * NARROW_SHARE;
    (own < tol && own >= tol * NARROW_FLOOR).then_some(own)
}

/// Every curved edge closer than twice the chord tolerance to another edge of one of its faces
/// (a band narrower than that: a thread's flank, a sliver between two holes) is sampled again
/// with its chords within half that gap, so the chords of the band's two sides can't cross and
/// its triangles can't fold onto each other. Edges with room keep their nodes, so a face wider
/// than twice the tolerance meshes exactly as before. The resample keeps the caller's local size
/// limit (`size_at`), as the first sampling did, and is taken only when it has at least the
/// first sampling's nodes: a finer tolerance never takes a node away from a face (a thread's
/// three-sided run-out face left with three nodes has no triangulation that follows it). Returns
/// every edge's gap, all measured on the first nodes (before this or any relaxing replaces one),
/// so neither the order of the edges nor a later relaxed rim changes what an edge is held to.
fn keep_narrow_faces_open(
    b: &brep::Brep,
    jobs: &[(usize, f64)],
    rules: &size::Rules,
    size_at: Option<size::SizeAt<'_>>,
    nodes: &mut [edges::Nodes],
) -> (Vec<f64>, Vec<crate::RefusedEdge>) {
    let whole = rules.outside().tol;
    let reach = 2.0 * whole;
    let gaps = edge_gaps(b, nodes, reach);
    let thin = thin_loop_edges(b, nodes);
    let mut narrow: Vec<(usize, f64, size::Rules)> = Vec::new();
    for (e, &gap) in gaps.iter().enumerate() {
        // A loop of fewer than three segments (a lens of two arcs) is split evenly on all its
        // edges by [`split_thin_loops`]; a node added to one of them here would make it a
        // triangle with one straight side, which can cross the bent one.
        if thin.get(e).copied().unwrap_or(false) {
            continue;
        }
        // Too wide to fold, or too narrow to keep open, at the edge's tolerance (at both, where a
        // plan is finer in a box): the first nodes stay.
        let (own, outside) = (narrow_chord(gap, rules.tol), narrow_chord(gap, whole));
        if own.is_none() && outside.is_none() {
            continue;
        }
        let Some(&(_, h)) = jobs.get(e) else { continue };
        let tight = size::Rules {
            tol: own.unwrap_or(rules.tol),
            focus: rules.focus.map(|f| size::Focus { tol: outside.unwrap_or(f.tol), ..f }),
            ..*rules
        };
        narrow.push((e, h, tight));
    }
    let solved = narrow.iter().filter(|(e, ..)| b.edges.get(*e).is_some_and(|e| matches!(e.curve, Curve::SurfaceIntersection { .. }))).count();
    let dense = narrow.iter().filter_map(|(e, ..)| nodes.get(*e)).map(|n| n.points.len()).sum::<usize>() >= crate::par::SHARED;
    let finer = crate::par::map("narrow edges", &narrow, dense || solved >= PARALLEL_CURVES || narrow.len() >= PARALLEL_EDGES, |(e, h, tight)| {
        edges::sample_edge_sized(b, *e, tight, *h, size_at, true)
    });
    let mut kept = Vec::new();
    for ((e, ..), finer) in narrow.into_iter().zip(finer) {
        // An edge whose finer sampling fails keeps the nodes it has (valid, only coarser than
        // the band asks), named with why.
        if let Some(slot) = nodes.get_mut(e) {
            match finer {
                Ok(n) => {
                    if let Some(reason) = take_finer(slot, n) {
                        kept.push(crate::RefusedEdge { edge: e, reason });
                    }
                }
                Err(why) => kept.push(crate::RefusedEdge {
                    edge: e,
                    reason: why.to_string(),
                }),
            }
        }
    }
    (gaps, kept)
}

/// Which edges run in a loop with fewer than [`MIN_LOOP_SEGMENTS`] segments on `nodes` (indexed
/// by edge): the loops [`split_thin_loops`] splits.
fn thin_loop_edges(b: &brep::Brep, nodes: &[edges::Nodes]) -> Vec<bool> {
    let mut thin = vec![false; nodes.len()];
    for f in &b.faces {
        for l in &f.loops {
            let Loop::Edges { edges: uses } = l else {
                continue;
            };
            let segments: usize = uses
                .iter()
                .map(|u| nodes.get(u.edge as usize).map_or(0, |n| n.points.len().saturating_sub(1)))
                .sum();
            if segments < MIN_LOOP_SEGMENTS {
                for u in uses {
                    if let Some(slot) = thin.get_mut(u.edge as usize) {
                        *slot = true;
                    }
                }
            }
        }
    }
    thin
}

/// Each face's edges, and each edge's faces (indexed by edge, `edges` long), built once.
fn edge_faces_map(b: &brep::Brep, edges: usize) -> (Vec<Vec<usize>>, Vec<Vec<usize>>) {
    let boundaries: Vec<Vec<usize>> = b.faces.iter().map(|f| face_edges(f).map(|oe| oe.edge as usize).collect()).collect();
    let mut faces_of: Vec<Vec<usize>> = vec![Vec::new(); edges];
    for (fi, es) in boundaries.iter().enumerate() {
        for &e in es {
            if let Some(fs) = faces_of.get_mut(e).filter(|fs| !fs.contains(&fi)) {
                fs.push(fi);
            }
        }
    }
    (boundaries, faces_of)
}

/// Every curved edge's gap: the least distance, up to `reach`, from one of its nodes to a chord of
/// another edge of a face it bounds, leaving out the edges that share a vertex with it (they
/// meet it there); `reach` for a line and for an edge with nothing nearer. Most edges have nothing
/// near: only an edge whose box comes within `reach` of another's ([`near_edges`]) is measured.
/// A face with such edges indexes their chords once ([`ChordIndex`]), so the work grows with the
/// face's chords, not with their square (a plate with thousands of round holes).
fn edge_gaps(b: &brep::Brep, nodes: &[edges::Nodes], reach: f64) -> Vec<f64> {
    let mut gaps = vec![reach; nodes.len()];
    if reach.is_nan() || reach <= 0.0 {
        return gaps;
    }
    let curved = |e: usize| b.edges.get(e).is_some_and(|x| !matches!(x.curve, Curve::Line { .. }));
    let ends = |k: usize| b.edges.get(k).map_or(&[][..], |x| &x.vertices[..]);
    let meet = |e: usize, k: usize| ends(k).iter().any(|v| ends(e).contains(v));
    let boxes: Vec<EdgeBox> = nodes.iter().map(|n| EdgeBox::new(&n.points, reach)).collect();
    let (boundaries, _) = edge_faces_map(b, nodes.len());
    // The gaps found on one face. No face needs another's, and a node's nearest chord no other
    // node's, so a body with many nodes has them looked for on the worker pool: a long thread's
    // flanks alone have tens of thousands.
    let on_face = |es: &Vec<usize>| {
        let mut es = es.clone();
        es.sort_unstable();
        es.dedup();
        if !es.iter().any(|&e| curved(e)) {
            return Vec::new();
        }
        // Each edge to measure, and every edge near one: the only chords that can be the nearest.
        let mut near = std::collections::BTreeSet::new();
        near_edges(&es, &boxes, curved, |e, k| {
            if !(near.contains(&e) && near.contains(&k)) && !meet(e, k) {
                near.extend([e, k]);
            }
        });
        let near: Vec<usize> = near.into_iter().collect();
        let asking: Vec<usize> = near.iter().copied().filter(|&e| curved(e)).collect();
        if asking.is_empty() {
            return Vec::new();
        }
        let index = ChordIndex::new(&near, nodes, reach);
        let gap = |e: usize| {
            let points = nodes.get(e).map_or(&[][..], |n| &n.points[..]);
            crate::par::runs("edge gaps", points.len(), |run| index.nearest(points.get(run).unwrap_or_default(), reach, |k| k != e && !meet(e, k)))
                .into_iter()
                .fold(reach, f64::min)
        };
        asking.into_iter().map(|e| (e, gap(e))).collect()
    };
    let many = nodes.iter().map(|n| n.points.len()).sum::<usize>() >= crate::par::SHARED;
    let found = crate::par::map("face gaps", &boundaries, many, |es| Ok(on_face(es)));
    for (es, found) in boundaries.iter().zip(found) {
        for (e, gap) in found.unwrap_or_else(|_| on_face(es)) {
            if let Some(slot) = gaps.get_mut(e) {
                *slot = slot.min(gap);
            }
        }
    }
    gaps
}

/// The box of an edge's nodes, grown on every side by a little over half the search reach: the
/// chords of two edges can come within the reach of each other only where their boxes meet.
#[derive(Clone, Copy, Debug)]
struct EdgeBox {
    lo: [f64; 3],
    hi: [f64; 3],
}

impl EdgeBox {
    fn new(points: &[Vec3], reach: f64) -> EdgeBox {
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for p in points {
            for ((l, h), x) in lo.iter_mut().zip(hi.iter_mut()).zip([p.x, p.y, p.z]) {
                *l = l.min(x);
                *h = h.max(x);
            }
        }
        // The share past half covers the rounding of a distance measured at these coordinates.
        let size = lo.iter().chain(&hi).fold(0.0f64, |m, x| if x.is_finite() { m.max(x.abs()) } else { m });
        let grow = 0.5 * reach * (1.0 + 1e-6) + 1e-12 * size;
        EdgeBox { lo: lo.map(|x| x - grow), hi: hi.map(|x| x + grow) }
    }

    fn meets(&self, o: &EdgeBox) -> bool {
        self.lo.iter().zip(&o.hi).all(|(l, h)| l <= h) && o.lo.iter().zip(&self.hi).all(|(l, h)| l <= h)
    }
}

/// Gives `pair` each pair of `edges`, at least one of them `curved`, whose boxes (indexed by
/// edge) meet, once: the boxes in order along the axis they spread over most, each against those
/// that start before it ends. Two straight edges are not even compared, and no pair is kept: a
/// face may have thousands of short straight edges all within the reach of each other.
fn near_edges(edges: &[usize], boxes: &[EdgeBox], curved: impl Fn(usize) -> bool, mut pair: impl FnMut(usize, usize)) {
    let mut order: Vec<(usize, EdgeBox)> = edges.iter().filter_map(|&e| boxes.get(e).map(|x| (e, *x))).collect();
    let along = |axis: usize, x: &EdgeBox| x.lo.get(axis).copied().unwrap_or(0.0);
    let spread = |axis: usize| {
        let (lo, hi) = order.iter().map(|(_, x)| along(axis, x)).filter(|v| v.is_finite()).fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), v| (l.min(v), h.max(v)));
        hi - lo
    };
    let axis = (0..3).max_by(|&i, &j| spread(i).total_cmp(&spread(j))).unwrap_or(0);
    order.sort_by(|(_, p), (_, q)| along(axis, p).total_cmp(&along(axis, q)));
    let bent: Vec<(usize, EdgeBox)> = order.iter().copied().filter(|&(e, _)| curved(e)).collect();
    // How many of `bent` come up to and with the edge at hand: a straight edge meets only the rest.
    let mut passed = 0;
    for (i, (e, p)) in order.iter().enumerate() {
        let after = if curved(*e) {
            passed += 1;
            order.get(i + 1..)
        } else {
            bent.get(passed..)
        };
        let end = p.hi.get(axis).copied().unwrap_or(f64::INFINITY);
        for (k, _) in after.unwrap_or_default().iter().take_while(|(_, q)| along(axis, q) <= end).filter(|(_, q)| p.meets(q)) {
            pair(*e, *k);
        }
    }
}

/// Most cells one chord is filed under in a [`ChordIndex`]: a chord is filed every half cell
/// along it, and cells are at least the face's mean chord, so only a chord far longer than the
/// rest comes near it; past it the chord is filed at this many points, spread evenly.
const MAX_CHORD_CELLS: f64 = 4096.0;

/// A face's boundary chords, each filed under every cell of a grid it passes through (sampled
/// every half cell along it). Cells are no smaller than the search reach and than the face's
/// mean chord, so one long chord does not coarsen the cells of the short ones, and a point within
/// `reach` of a chord lies within `reach` and a quarter cell of one of its filings.
struct ChordIndex {
    cell: f64,
    chords: Vec<(Vec3, Vec3, usize)>,
    grid: crate::hash::BitsMap<[i64; 3], Vec<usize>>,
    /// Chords too long to file in every cell they cross (over [`MAX_CHORD_CELLS`] half cells):
    /// every query measures them, so no point near one is missed. A face has few of them.
    long: Vec<usize>,
}

impl ChordIndex {
    /// The chords of `edges`' nodes, each with its edge.
    fn new(edges: &[usize], nodes: &[edges::Nodes], reach: f64) -> ChordIndex {
        let chords: Vec<(Vec3, Vec3, usize)> = edges
            .iter()
            .flat_map(|&k| {
                nodes.get(k).map_or(&[][..], |n| &n.points[..]).windows(2).filter_map(move |w| match w {
                    [a, b] => Some((*a, *b, k)),
                    _ => None,
                })
            })
            .collect();
        let total = chords.iter().map(|(a, b, _)| (*b - *a).length()).sum::<f64>();
        let mean = if chords.is_empty() { 0.0 } else { total / chords.len() as f64 };
        let cell = reach.max(mean);
        let mut grid: crate::hash::BitsMap<[i64; 3], Vec<usize>> = crate::hash::BitsMap::default();
        let mut long = Vec::new();
        for (i, &(a, b, _)) in chords.iter().enumerate() {
            let wanted = ((b - a).length() / (0.5 * cell)).ceil();
            // Not a number (a node not finite) is measured by every query too, as a long chord.
            if !(wanted <= MAX_CHORD_CELLS) {
                long.push(i);
                continue;
            }
            let steps = if wanted >= 1.0 { wanted } else { 1.0 };
            let mut last = None;
            let mut s = 0.0;
            while s <= steps {
                let key = Self::key(cell, a + (b - a) * (s / steps));
                if last != Some(key) {
                    let filed = grid.entry(key).or_default();
                    if filed.last() != Some(&i) {
                        filed.push(i);
                    }
                    last = Some(key);
                }
                s += 1.0;
            }
        }
        ChordIndex { cell, chords, grid, long }
    }

    fn key(cell: f64, p: Vec3) -> [i64; 3] {
        [p.x, p.y, p.z].map(|x| (x / cell).floor() as i64)
    }

    /// The first and last cell along each axis that can hold a filing of a chord within `reach`
    /// of `p`. A chord is filed every half cell, so its nearest point to `p` lies within a quarter
    /// cell of a filing. Worked out in cells, of which the reach is at most one: a length could
    /// overflow at a huge reach, and the range then be every cell there is.
    fn cells_near(&self, p: Vec3, reach: f64) -> [(i64, i64); 3] {
        let r = reach / self.cell + 0.2501;
        [p.x, p.y, p.z].map(|x| ((x / self.cell - r).floor() as i64, (x / self.cell + r).floor() as i64))
    }

    /// The least distance, up to `reach`, from one of `points` to a chord whose edge `keep` takes.
    fn nearest(&self, points: &[Vec3], reach: f64, keep: impl Fn(usize) -> bool) -> f64 {
        let to_chord = |p: Vec3, a: Vec3, b: Vec3| {
            let d = b - a;
            let along = (p - a).dot(d);
            if along <= 0.0 {
                (p - a).length()
            } else if along >= d.dot(d) {
                (p - b).length()
            } else {
                (a + d * (along / d.dot(d)) - p).length()
            }
        };
        let mut gap = reach;
        for &p in points {
            for &(a, b, _) in self.long.iter().filter_map(|&c| self.chords.get(c)).filter(|ch| keep(ch.2)) {
                gap = gap.min(to_chord(p, a, b));
            }
            // Only a chord nearer than the nearest so far can change the answer, so only its cells
            // are searched: along a narrow band the first nodes find it, and the rest look round
            // themselves alone.
            let [x, y, z] = self.cells_near(p, gap);
            for i in x.0..=x.1 {
                for j in y.0..=y.1 {
                    for k in z.0..=z.1 {
                        for &c in self.grid.get(&[i, j, k]).map_or(&[][..], |v| &v[..]) {
                            if let Some(&(a, b, _)) = self.chords.get(c).filter(|ch| keep(ch.2)) {
                                gap = gap.min(to_chord(p, a, b));
                            }
                        }
                    }
                }
            }
        }
        gap
    }
}

/// The largest share of its face's extent a loop may have and still count as small: a hole,
/// whose edges [`relax_crowded_faces`] may sample coarser.
const SMALL_LOOP: f64 = 0.25;

/// Whether each edge lies on a loop at most [`SMALL_LOOP`] of its face's extent, in any face it
/// bounds: the edges [`relax_crowded_faces`] may relax. Extents are the diagonals of the boxes of
/// the edges' nodes, taken once, before any edge is relaxed.
fn small_loop_edges(b: &brep::Brep, nodes: &[edges::Nodes]) -> Vec<bool> {
    let mut small = vec![false; nodes.len()];
    for f in &b.faces {
        let face = extent(nodes, face_edges(f).map(|oe| oe.edge as usize));
        for l in &f.loops {
            let Loop::Edges { edges: uses } = l else {
                continue;
            };
            if extent(nodes, uses.iter().map(|u| u.edge as usize)) <= SMALL_LOOP * face {
                for u in uses {
                    if let Some(s) = small.get_mut(u.edge as usize) {
                        *s = true;
                    }
                }
            }
        }
    }
    small
}

/// The diagonal of the box of the given edges' nodes (0 for none).
fn extent(nodes: &[edges::Nodes], es: impl Iterator<Item = usize>) -> f64 {
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for p in es.filter_map(|e| nodes.get(e)).flat_map(|n| n.points.iter()) {
        for ((l, h), x) in lo.iter_mut().zip(hi.iter_mut()).zip([p.x, p.y, p.z]) {
            *l = l.min(x);
            *h = h.max(x);
        }
    }
    let squared: f64 = lo.iter().zip(&hi).map(|(l, h)| (h - l) * (h - l)).sum();
    if squared.is_finite() { squared.sqrt() } else { 0.0 }
}

/// Twice the signed area of a parameter polygon.
fn area2(uv: &[[f64; 2]]) -> f64 {
    let n = uv.len();
    (0..n)
        .map(|k| {
            uv.get(k)
                .zip(uv.get((k + 1) % n))
                .map_or(0.0, |(a, b)| a[0] * b[1] - b[0] * a[1])
        })
        .sum()
}

/// A loop through both poles that turns straight back at one of them (it runs along a seam
/// and back: a whole sphere bounded by its meridian, or a sphere face whose split meridian it
/// uses both ways) retraces that seam once projected, since the periodic parameter carries on
/// unchanged across the pole. Across a pole it may jump by any amount, so the run from the
/// second pole back to the first is moved one period along, whichever way keeps the loop
/// within one period with a positive area: the seam's two uses then lie a period apart.
fn open_pole_to_pole(s: &poles::Face, dom: &uv::Domain, reach: f64, l: &mut seam::Loop) {
    let n = l.uv.len();
    let poles: Vec<usize> = (0..n)
        .filter(|&k| {
            l.uv.get(k)
                .is_some_and(|q| (0..2).any(|d| s.pole(*q, d, reach)))
        })
        .collect();
    let [p0, p1] = poles.as_slice() else { return };
    for (d, per) in dom.period.into_iter().enumerate() {
        let Some(per) = per else { continue };
        let near = |a: Option<&[f64; 2]>, b: Option<&[f64; 2]>| {
            a.zip(b)
                .is_some_and(|(a, b)| (a[0] - b[0]).abs().max((a[1] - b[1]).abs()) <= 1e-9 * per)
        };
        let turns_back = [*p0, *p1]
            .iter()
            .any(|&p| near(l.uv.get((p + n - 1) % n), l.uv.get((p + 1) % n)));
        if !turns_back {
            continue;
        }
        // Along the seam the periodic parameter is constant between the poles.
        let second: Vec<usize> = (0..n)
            .filter(|k| (k > p1 || k < p0) && *k != *p0 && *k != *p1)
            .collect();
        if second.is_empty() {
            continue;
        }
        for sign in [1.0, -1.0] {
            let mut moved = l.uv.clone();
            for &k in &second {
                if let Some(x) = moved.get_mut(k).and_then(|q| q.get_mut(d)) {
                    *x += sign * per;
                }
            }
            // The poles as the planner splits them: one copy at each neighbour's parameter.
            let mut ring = Vec::with_capacity(n + 2);
            for k in 0..n {
                let (Some(q), Some(a), Some(b)) = (
                    moved.get(k),
                    moved.get((k + n - 1) % n),
                    moved.get((k + 1) % n),
                ) else {
                    continue;
                };
                if k == *p0 || k == *p1 {
                    let (mut qa, mut qb) = (*q, *q);
                    if let Some(x) = qa.get_mut(d) {
                        *x = comp(a, d);
                    }
                    if let Some(x) = qb.get_mut(d) {
                        *x = comp(b, d);
                    }
                    ring.extend([qa, qb]);
                } else {
                    ring.push(*q);
                }
            }
            let (lo, hi) = ring
                .iter()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), q| {
                    (a.min(comp(q, d)), b.max(comp(q, d)))
                });
            if hi - lo <= per * (1.0 + 1e-9) && area2(&ring) > 0.0 {
                l.uv = moved;
                return;
            }
        }
    }
}

/// The poles of a loop where it turns straight back along a seam: the nodes either side have
/// the same parameters.
fn turning_poles(s: &poles::Face, reach: f64, per: f64, uv: &[[f64; 2]]) -> Vec<usize> {
    let n = uv.len();
    let near = |a: Option<&[f64; 2]>, b: Option<&[f64; 2]>| {
        a.zip(b)
            .is_some_and(|(a, b)| (a[0] - b[0]).abs().max((a[1] - b[1]).abs()) <= 1e-9 * per)
    };
    (0..n)
        .filter(|&k| {
            uv.get(k)
                .is_some_and(|q| (0..2).any(|d| s.pole(*q, d, reach)))
        })
        .filter(|&k| near(uv.get((k + n - 1) % n), uv.get((k + 1) % n)))
        .collect()
}

/// A loop that starts at a pole, started instead at the first node past the pole
/// (tangency-labs/solidcraft#31117). A node at a pole carries the free parameter of the edge
/// that leaves it, so where the loop goes from one side of a seam to the other across the
/// pole, the parameter jumps on the step into the pole. Whether a loop winds round a closed
/// direction ([`seam::drift`]) counts each step as it is but the closing one, which it takes
/// to the nearest copy: a loop that started at such a pole lost the jump into it, and a
/// whole sphere bounded by its seam, split where it touched another face, was refused as
/// winding round. The step out of a pole runs along one edge, so it closes the loop with no
/// jump to lose. A loop with every node at a pole, or on a surface closed in neither direction
/// (which no loop winds round), is kept as it is.
fn start_after_pole(s: &poles::Face, dom: &uv::Domain, reach: f64, l: &mut seam::Loop) {
    let n = l.uv.len();
    if n < 2 || l.pts.len() != n || dom.period.iter().all(Option::is_none) {
        return;
    }
    let at_pole = |k: usize| l.uv.get(k).is_some_and(|q| (0..2).any(|d| s.pole(*q, d, reach)));
    if !at_pole(0) {
        return;
    }
    let Some(start) = (1..n).find(|&k| !at_pole(k)) else {
        return;
    };
    l.uv.rotate_left(start);
    l.pts.rotate_left(start);
}

/// A loop with one pole, where it turns straight back along a seam, that winds once around the
/// periodic direction as projected: a half sphere's rim, then its seam down to the pole and up
/// again. Unwrapped along the loop, both runs of the seam lie on one parameter line, and the
/// period the loop is short of is closed by the rim's jump back. The face lies between the
/// seam's two uses a period apart, so the loop is unwrapped from the node after the pole round
/// to the pole, and starts at the node before it: the seam's uses then bound the face's parameter box on either side, and share
/// their nodes as every other edge does. Kept as it was unless the opened loop spans at most a
/// period with a positive area.
fn open_at_pole(s: &poles::Face, dom: &uv::Domain, reach: f64, l: &mut seam::Loop) {
    let n = l.uv.len();
    if n < 4 || l.pts.len() != n {
        return;
    }
    for (d, per) in dom.period.into_iter().enumerate() {
        let Some(per) = per else { continue };
        if (seam::drift(l, d, per).abs() - per).abs() > per * 1e-6 {
            continue;
        }
        let [pole] = turning_poles(s, reach, per, &l.uv)[..] else {
            continue;
        };
        // From the node after the pole round to the pole, unwrapped along the way.
        let order: Vec<usize> = (1..=n).map(|i| (pole + i) % n).collect();
        let mut uv: Vec<[f64; 2]> = Vec::with_capacity(n);
        for &k in &order {
            let Some(mut q) = l.uv.get(k).copied() else {
                return;
            };
            if let Some(pr) = uv.last() {
                for ((qe, pe), per) in q.iter_mut().zip(pr).zip(dom.period) {
                    *qe = uv::unwrap(*qe, *pe, per);
                }
            }
            uv.push(q);
        }
        // The pole's free parameter: its predecessor's (the poles are split from it later).
        if let (Some(prev), Some(x)) = (
            uv.len().checked_sub(2).and_then(|i| uv.get(i)).copied(),
            uv.last_mut().and_then(|q| q.get_mut(d)),
        ) {
            *x = comp(&prev, d);
        }
        let (lo, hi) = uv
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), q| {
                (a.min(comp(q, d)), b.max(comp(q, d)))
            });
        // Started at the node before the pole, so the loop closes without a jump.
        let mut opened = seam::Loop {
            uv,
            pts: order
                .iter()
                .filter_map(|&k| l.pts.get(k).copied())
                .collect(),
        };
        opened.uv.rotate_right(2);
        opened.pts.rotate_right(2);
        if opened.pts.len() == n
            && hi - lo <= per * (1.0 + 1e-9)
            && area2(&opened.uv) > 0.0
            && !seam::winds(std::slice::from_ref(&opened), d, per)
        {
            *l = opened;
            return;
        }
    }
}

/// Each loop is projected on its own, so along a closed direction a hole can come out a whole
/// period away from the outer loop: a dome's outer loop opened at its pole spans v in [-1, 0]
/// while the hole projects into [0, 1], outside it (tangency-labs/solidcore#433). Every other
/// loop is moved by whole periods to the copy whose middle is nearest the outer loop's (the
/// loop of largest area); a face that does not wind lies within one period, so that is the
/// copy inside it.
fn holes_beside_outer(dom: &uv::Domain, loops: &mut [seam::Loop]) {
    let Some(outer) = loops
        .iter()
        .map(|l| area2(&l.uv).abs())
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
    else {
        return;
    };
    let middle = |l: &seam::Loop, d: usize| {
        let (lo, hi) =
            l.uv.iter()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), q| {
                    (a.min(comp(q, d)), b.max(comp(q, d)))
                });
        0.5 * (lo + hi)
    };
    for (d, per) in dom.period.into_iter().enumerate() {
        let Some(per) = per else { continue };
        let Some(centre) = loops.get(outer).map(|l| middle(l, d)) else {
            continue;
        };
        for (i, l) in loops.iter_mut().enumerate() {
            let k = ((middle(l, d) - centre) / per).round();
            if i == outer || !k.is_finite() || k == 0.0 {
                continue;
            }
            for x in l.uv.iter_mut().filter_map(|q| q.get_mut(d)) {
                *x -= k * per;
            }
        }
    }
}

/// [`plan_or_fill_split`] for a face that does not ask to split its sides (the tests' entry).
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn plan_or_fill(
    fi: usize,
    kind: &str,
    s: &poles::Face,
    loops: &[seam::Loop],
    lines: &[Line],
    rules: &size::Rules,
    size: (f64, [f64; 2]),
    reach: f64,
    refused: Option<&str>,
    purpose: Purpose<'_>,
) -> Result<(Planned, PlanStats)> {
    plan_or_fill_split(fi, kind, s, loops, lines, rules, size, reach, refused, purpose, &mut Halving::No, None)
}

/// One face, planned by [`plan_face`]; a face it refuses because its loops cross in (u, v) is
/// planned once more leniently (see [`Lenient`]) and named in the stats with the first refusal,
/// so the defect upstream is still reported. When the lenient fill refuses too, the first
/// refusal is the error (and [`plan`] leaves the face out, named). `refused`: a face whose
/// boundary still crosses itself after [`untangle`] (two edges meeting tangentially at a cusp,
/// whose chords cross however often they are halved), filled leniently straight away with that
/// reason. On the mesh path ([`Purpose::Mesh`]) nothing is filled leniently: the first refusal
/// is the error. `halving`: as [`plan_face_split`] takes it.
#[allow(clippy::too_many_arguments)]
fn plan_or_fill_split(
    fi: usize,
    kind: &str,
    s: &poles::Face,
    loops: &[seam::Loop],
    lines: &[Line],
    rules: &size::Rules,
    size: (f64, [f64; 2]),
    reach: f64,
    refused: Option<&str>,
    purpose: Purpose<'_>,
    halving: &mut Halving,
    rim: Option<usize>,
) -> Result<(Planned, PlanStats)> {
    let mut stats = PlanStats::default();
    let strict = match refused {
        Some(why) => Err(unsupported(why.to_string())),
        None => plan_face_split(
            fi,
            kind,
            s,
            loops,
            lines,
            rules,
            size,
            reach,
            &mut stats,
            Lenient::No,
            purpose,
            halving,
            rim,
        ),
    };
    if let Purpose::Mesh(_) = purpose {
        return strict.map(|planned| (planned, stats));
    }
    match strict {
        Ok(fp) => Ok((fp, stats)),
        Err(first) => {
            let mut stats = PlanStats::default();
            match plan_face_split(
                fi,
                kind,
                s,
                loops,
                lines,
                rules,
                size,
                reach,
                &mut stats,
                Lenient::Yes,
                purpose,
                halving,
                rim,
            ) {
                Ok(fp) => {
                    stats.lenient.push(RefusedFace {
                        face: fi,
                        reason: first.to_string(),
                    });
                    Ok((fp, stats))
                }
                Err(_) => Err(first),
            }
        }
    }
}

/// The triangles of a fan over the loop `range` of `uvs` from its first node, leaving out each
/// one with two corners on one node (`same`) or no area in (u, v), each counter-clockwise.
fn fan(
    range: std::ops::Range<usize>,
    uvs: &[[f64; 2]],
    same: &dyn Fn(u32, u32) -> bool,
) -> Vec<[u32; 3]> {
    let (Ok(start), Ok(end)) = (u32::try_from(range.start), u32::try_from(range.end)) else {
        return Vec::new();
    };
    let at = |i: u32| uvs.get(i as usize).copied();
    (start + 1..end.saturating_sub(1))
        .filter_map(|i| {
            let t = [start, i, i + 1];
            let (a, b, c) = (at(t[0])?, at(t[1])?, at(t[2])?);
            let area = (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]);
            if same(t[0], t[1])
                || same(t[1], t[2])
                || same(t[2], t[0])
                || area == 0.0
                || !area.is_finite()
            {
                return None;
            }
            Some(if area > 0.0 { t } else { [t[0], t[2], t[1]] })
        })
        .collect()
}

/// A face's boundary loops as closed polygons in its surface's (u, v), as the planner
/// triangulates them: every node in order, the
/// 3D point each stands for, and each loop's range.
pub(crate) struct Polygons {
    /// Each node's (u, v).
    pub(crate) uvs: Vec<[f64; 2]>,
    /// Each node's 3D point (the shared edge node it stands for).
    pub(crate) fixed: Vec<Vec3>,
    /// Each loop's nodes.
    pub(crate) ranges: Vec<std::ops::Range<usize>>,
    /// Whether the face was cut along a seam into one period.
    pub(crate) seamed: bool,
}

/// Face loops `loops` on `s` made closed polygons in (u, v): a loop
/// up a seam to a pole and back down it opened at the pole; a face whose boundary winds round a
/// closed direction cut along a parameter line into one period ([`seam::cut`], at side `h`); a
/// loop from pole to pole and back along one seam opened, and holes moved by whole periods
/// beside the outer loop; and at a pole (within `reach`, [`Boundary::reach`]) the free parameter
/// split into the previous node's value and the next one's, so the polygon runs along the
/// collapsed side. A node only within the reach of a pole, next to a node exactly at it, keeps
/// its own value on that side: the exact pole's value is free and is no place of the boundary.
/// Why not, where the boundary winds round the surface and cannot be cut.
pub(crate) fn polygons(
    s: &poles::Face,
    loops: &[seam::Loop],
    rules: &size::Rules,
    h: f64,
    reach: f64,
) -> std::result::Result<Polygons, &'static str> {
    let dom = uv::domain(s);
    let mut projected: Vec<seam::Loop> = loops.to_vec();
    // A loop that winds around a periodic direction does not close in (u, v): the face is cut
    // along a parameter line into one period (a seamless cylinder face, a helical trim).
    // A loop that runs up a seam from a pole and straight back down it (a half sphere bounded
    // by its rim and its seam used both ways) winds once as projected: it is opened at the pole.
    for l in projected.iter_mut() {
        start_after_pole(s, &dom, reach, l);
        open_at_pole(s, &dom, reach, l);
    }
    let wound: Vec<usize> = (0..2)
        .filter(|&d| {
            dom.period
                .get(d)
                .copied()
                .flatten()
                .is_some_and(|per| seam::winds(&projected, d, per))
        })
        .collect();
    // A face cut along a seam is a long winding strip whose sides are the cut lines and the
    // boundary in turn: Delaunay with sag refinement meshes it (the patch layouts below assume
    // boundary all round, and leave fans across the strip's corners off the surface).
    let seamed = !wound.is_empty();
    match wound.as_slice() {
        [] => {}
        [d] => {
            let per = dom
                .period
                .get(*d)
                .copied()
                .flatten()
                .unwrap_or(std::f64::consts::TAU);
            projected = seam::cut(s, &projected, *d, per, rules, h)
                .ok_or("boundary winds around the surface")?;
        }
        _ => return Err("boundary winds around the surface both ways"),
    }
    // A loop from pole to pole and back along one seam (a whole sphere as one face, as another
    // kernel writes it) projects onto one parameter line: its second run is a period along.
    if !seamed {
        for l in projected.iter_mut() {
            open_pole_to_pole(s, &dom, reach, l);
        }
        holes_beside_outer(&dom, &mut projected);
    }
    // Split poles.
    let mut fixed: Vec<Vec3> = Vec::new();
    let mut uvs: Vec<[f64; 2]> = Vec::new();
    let mut ranges: Vec<std::ops::Range<usize>> = Vec::new();
    for seam::Loop { uv: luv, pts } in &projected {
        let start = uvs.len();
        let n = luv.len();
        // A loop with every node within the reach of a collapsed line, though not one point (a
        // face narrower than the reach all along, a sliver) has no node to split: it is meshed
        // by its nodes as they are. A loop that is one point is not a sliver: its nodes are
        // split as at any pole, and [`pole_caps`] refuses it.
        let whole = seam::Loop {
            uv: luv.clone(),
            pts: pts.clone(),
        };
        let sliver = all_at_pole(s, &whole, reach) && !collapsed_at_pole(s, &whole, reach);
        for (k, (q, p)) in luv.iter().zip(pts).enumerate() {
            if sliver {
                uvs.push(*q);
                fixed.push(*p);
                continue;
            }
            // At a pole the parameter along the degenerate direction is free: one copy with
            // the previous node's value, one with the next node's. A node that is a pole only
            // within the reach (where the face narrows toward a collapsed side) lies on its own
            // edge and has a parameter of its own: it takes a neighbour's value, but not that of
            // a neighbour exactly at the pole, whose value there is free and says nothing of
            // where the boundary runs. Beside the pole it keeps its own, so the polygon runs
            // along its edge to the pole and does not cross the face to the pole's free value.
            let (prev, next) = (
                luv.get((k + n - 1) % n).copied(),
                luv.get((k + 1) % n).copied(),
            );
            let pole = (0..2).find(|&d| s.pole(*q, d, reach));
            match (pole, prev, next) {
                (Some(d), Some(a), Some(b)) => {
                    let mut qa = *q;
                    let mut qb = *q;
                    let exact = s.pole(*q, d, 0.0);
                    let other = 1 - d;
                    let same_pole_side = |n: &[f64; 2]| {
                        let cq = comp(q, other);
                        let cn = comp(n, other);
                        if !(cq.is_finite() && cn.is_finite()) {
                            return false;
                        }
                        let period = dom
                            .period
                            .get(other)
                            .copied()
                            .flatten()
                            .filter(|p| p.is_finite() && *p > 0.0);
                        let diff = match period {
                            Some(per) => {
                                let delta = (cq.rem_euclid(per) - cn.rem_euclid(per)).abs();
                                delta.min(per - delta)
                            }
                            None => (cq - cn).abs(),
                        };
                        let span = dom
                            .range
                            .get(other)
                            .copied()
                            .flatten()
                            .map(|(lo, hi)| (hi - lo).abs())
                            .filter(|w| w.is_finite() && *w > 0.0);
                        let limit = match (span, period) {
                            (Some(w), Some(per)) => 0.25 * w.min(per),
                            (Some(w), None) => 0.25 * w,
                            (None, Some(per)) => 0.25 * per,
                            (None, None) => return diff == 0.0,
                        };
                        diff.is_finite() && diff < limit
                    };
                    let free = |n: &[f64; 2]| {
                        (!exact && s.pole(*n, d, 0.0))
                            || (!exact && s.pole(*n, d, reach) && same_pole_side(n))
                            || (exact && s.pole(*n, d, 0.0) && same_pole_side(n))
                    };
                    if let Some(x) = qa.get_mut(d).filter(|_| !free(&a)) {
                        *x = comp(&a, d);
                    }
                    if let Some(x) = qb.get_mut(d).filter(|_| !free(&b)) {
                        *x = comp(&b, d);
                    }
                    uvs.push(qa);
                    fixed.push(*p);
                    if (comp(&qa, d) - comp(&qb, d)).abs() > 1e-12 {
                        uvs.push(qb);
                        fixed.push(*p);
                    }
                }
                _ => {
                    uvs.push(*q);
                    fixed.push(*p);
                }
            }
        }
        ranges.push(start..uvs.len());
    }
    Ok(Polygons {
        uvs,
        fixed,
        ranges,
        seamed,
    })
}

/// Whether every node of `l` is at a pole of the surface (within `reach`).
fn all_at_pole(s: &poles::Face, l: &seam::Loop, reach: f64) -> bool {
    !l.uv.is_empty() && l.uv.iter().all(|q| (0..2).any(|d| s.pole(*q, d, reach)))
}

/// Whether every node of `l` is at a pole of the surface (within `reach`) and all of them lie
/// within `reach` of the first node's point in 3D: the loop is one point.
fn collapsed_at_pole(s: &poles::Face, l: &seam::Loop, reach: f64) -> bool {
    let Some(first) = l.pts.first() else {
        return false;
    };
    l.uv.len() == l.pts.len()
        && all_at_pole(s, l, reach)
        && l.pts.iter().all(|p| p.dist(*first) <= reach)
}

/// Whether the face lies on the surface's side of `l`, a loop that is one point at a pole: the
/// loop runs once round a closed direction of the surface along the parameter line of the pole,
/// and the face lies left of it ([`seam::cut`]), so it has the surface's whole patch on its left
/// when the parameter range goes on that way past the line, and nothing when the line is the
/// range's end. A loop that does not run round (one node repeated) bounds no area.
fn point_loop_has_area(s: &poles::Face, l: &seam::Loop) -> bool {
    let dom = uv::domain(s);
    // A loop that spans both parameters bounds a patch of the surface (a tiny one on an open
    // surface, which has no period to run round): zero area is not established, so it is kept.
    // Only a loop along one parameter line, the pole's, can be a line with no patch beside it.
    let spans = |d: usize| {
        let (lo, hi) =
            l.uv.iter()
                .map(|q| comp(q, d))
                .fold((f64::MAX, f64::MIN), |(lo, hi), x| (lo.min(x), hi.max(x)));
        let scale = dom
            .range
            .get(d)
            .copied()
            .flatten()
            .map_or(1.0, |(a, b)| (b - a).abs().max(f64::MIN_POSITIVE));
        // Absent only to rounding of the coordinate itself (a pole line's nodes differ by an ulp or
        // two): a span that is real, however small, bounds a patch.
        hi - lo > 64.0 * f64::EPSILON * scale.max(lo.abs()).max(hi.abs())
    };
    if spans(0) && spans(1) {
        return true;
    }
    (0..2).any(|d| {
        let Some(per) = dom.period.get(d).copied().flatten() else {
            return false;
        };
        let drift = seam::drift(l, d, per);
        if !drift.is_finite() || drift.abs() <= per * 0.5 {
            return false;
        }
        let other = 1 - d;
        let Some((lo, hi)) = dom.range.get(other).copied().flatten() else {
            return true;
        };
        let at = l.uv.iter().map(|q| comp(q, other)).sum::<f64>() / l.uv.len().max(1) as f64;
        let room = (hi - lo).abs() * 1e-9;
        // The face is left of the loop: above the line (larger `other`) when a loop along u
        // runs towards larger u, and below it when a loop along v does.
        let above = (drift > 0.0) == (d == 0);
        if above {
            at < hi - room
        } else {
            at > lo + room
        }
    })
}

/// A pole of the surface on a face's boundary, which the mesh path fans on its own
/// ([`pole_caps`]).
struct PoleCap {
    /// The loop it is on (index into the face's loops).
    lp: usize,
    /// Its boundary nodes, in loop order: one, or its copies where the planner split the free
    /// parameter there ([`polygons`]), and every node next to them that is a pole too: where a
    /// face narrows to less than the reach, a stretch of its boundary is within the reach of one
    /// collapsed side ([`pole_caps`]).
    copies: Vec<usize>,
    /// The boundary nodes before and after them in the loop.
    before: usize,
    after: usize,
}

/// The poles of the surface `s` on a face's boundary loops (`uvs` in `ranges`), as the display
/// finds them ([`poles::Face::pole`], within `reach`): each run of
/// boundary nodes at one pole, with the nodes either side. The parameters collapse there, so a
/// triangulation in (u, v) meets the pole along a side that is one point in 3D, and its
/// triangles crowd and fold toward it. The mesh path fans each pole's cap from the pole instead
/// ([`cap_ring`], [`cap_fan`]). A run is every pole node in a row: the copies of one point, and
/// where the face is narrower than the reach along a stretch of its boundary (a sliver tapering
/// to a collapsed side), the nodes of that stretch, each within the reach of a collapsed line
/// of the surface, whatever its point. No ring could lie between two of them, so they are one
/// cap, fanned from the run.
fn pole_caps(
    s: &poles::Face,
    uvs: &[[f64; 2]],
    fixed: &[Vec3],
    ranges: &[std::ops::Range<usize>],
    reach: f64,
) -> std::result::Result<Vec<PoleCap>, String> {
    let is_pole = |k: usize| {
        uvs.get(k)
            .is_some_and(|q| (0..2).any(|d| s.pole(*q, d, reach)))
    };
    let mut caps = Vec::new();
    for (lp, r) in ranges.iter().enumerate() {
        let n = r.len();
        if n == 0 {
            continue;
        }
        let at = |k: usize| r.start + k % n;
        let pole: Vec<bool> = (0..n).map(|k| is_pole(at(k))).collect();
        let pole_at = |k: usize| pole.get(k % n).copied().unwrap_or(false);
        if pole.iter().all(|p| *p) {
            // A loop that is one point in 3D bounds no area to fan or mesh: refused. A face
            // narrower than the reach all along (a sliver, [`polygons`]) has its nodes at a
            // pole too, but they are not one point: it has no cap to fan, and is meshed by its
            // boundary nodes.
            let one_point = fixed.get(r.clone()).is_some_and(|ps| {
                ps.first()
                    .is_some_and(|f| ps.iter().all(|p| p.dist(*f) <= reach))
            });
            if one_point {
                return Err(format!("a loop of {n} nodes all at one pole"));
            }
            continue;
        }
        for k in 0..n {
            // A run starts at a pole node whose predecessor is not a pole.
            if !pole_at(k) || pole_at(k + n - 1) {
                continue;
            }
            let mut copies = vec![at(k)];
            while copies.len() < n && pole_at(k + copies.len()) {
                copies.push(at(k + copies.len()));
            }
            if copies.len() + 2 > n {
                return Err(format!("a loop of {n} nodes all at one pole"));
            }
            let (before, after) = (at(k + n - 1), at(k + copies.len()));
            caps.push(PoleCap {
                lp,
                copies,
                before,
                after,
            });
        }
    }
    Ok(caps)
}

/// How much wider than the spec's angle a fan's angle at the pole is planned in the tangent
/// plane: on a curved surface the ring's nodes lean away from it, so the angle in 3D is a little
/// less ([`cap_ring`] checks it in 3D).
const RING_MARGIN: f64 = 0.02;

/// How near the farthest a ring may lie ([`ring_reach`]) the planner puts the nodes it asks for:
/// a node put on an edge at a fraction of a chord lies about there, so the ring's chords keep the
/// tolerance with room.
const RING_ROOM: f64 = 0.9;

/// How far the ring line of `cap` (straight in (u, v) from the boundary node before the pole to
/// the one after it) turns round the pole in 3D, sampled, with the pole's point and the line's
/// (u, v) ends.
fn ring_turn(
    s: &EvalSurface,
    cap: &PoleCap,
    uvs: &[[f64; 2]],
    fixed: &[Vec3],
) -> std::result::Result<(f64, Vec3, [f64; 2], [f64; 2]), String> {
    const SAMPLES: usize = 64;
    let (Some(&a), Some(&b), Some(&pole)) = (
        uvs.get(cap.before),
        uvs.get(cap.after),
        cap.copies.first().and_then(|&c| fixed.get(c)),
    ) else {
        return Err("a pole's cap off its loop".into());
    };
    let point = |t: f64| {
        let q = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
        s.derivs(q[0], q[1]).map(crate::vec::k3)
            .map(|d| d.0)
            .ok_or_else(|| format!("the surface does not evaluate on a pole's ring at {q:?}"))
    };
    let mut turn = 0.0;
    let mut last = point(0.0)?;
    for i in 1..=SAMPLES {
        let p = point(i as f64 / SAMPLES as f64)?;
        turn += edges::turn(last - pole, p - pole);
        last = p;
    }
    Ok((turn, pole, a, b))
}

/// The segments of a ring turning `turn` round its pole: as many as keep the fan's angle at the
/// pole at least `min_angle` (with [`RING_MARGIN`]), and at least one per quarter turn, so the
/// fan's triangles keep the angle at the pole by construction and are never obtuse there. A full
/// turn at 25 degrees: 14 segments.
fn ring_segments(turn: f64, min_angle: f64) -> usize {
    let most = (turn / (min_angle * (1.0 + RING_MARGIN))).floor();
    let least = (turn / std::f64::consts::FRAC_PI_2).ceil();
    most.max(least).clamp(1.0, edges::MAX_EDGE_NODES as f64) as usize
}

/// The farthest from its pole a ring of `n` segments turning `turn` may lie (mm): each chord turns
/// `turn / n` round the pole and sags `r (1 - cos(turn / 2n))` from a ring of radius `r`, which
/// keeps the tolerance `tol` no farther than `tol / (1 - cos(turn / 2n))`; nor farther than the
/// side asked `side`.
fn ring_reach(tol: f64, side: f64, turn: f64, n: usize) -> f64 {
    let half = 0.5 * turn / n.max(1) as f64;
    (tol / (1.0 - det::cos(half))).min(side)
}

/// Where the boundary nodes either side of `cap`'s pole lie farther from it than its ring may
/// (`reach`): the sides from them to the pole, each to be split on its edge at [`RING_ROOM`] of
/// the reach, so the next plan's ring passes there. Empty where the ring may pass through them.
fn ring_too_far(cap: &PoleCap, fixed: &[Vec3], reach: f64) -> Vec<SplitSide> {
    // The sides into and out of the run: from the node before it to its first node, and from its
    // last node to the one after it (one point where the run is a pole's copies).
    let (Some(&c0), Some(&cm)) = (cap.copies.first(), cap.copies.last()) else {
        return Vec::new();
    };
    let (Some(&first), Some(&last), Some(&before), Some(&after)) = (
        fixed.get(c0),
        fixed.get(cm),
        fixed.get(cap.before),
        fixed.get(cap.after),
    ) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let (db, da) = (first.dist(before), last.dist(after));
    let at = RING_ROOM * reach;
    if db > reach {
        out.push(SplitSide {
            from: before,
            to: first,
            at: vec![1.0 - at / db],
        });
    }
    if da > reach {
        out.push(SplitSide {
            from: last,
            to: after,
            at: vec![at / da],
        });
    }
    out
}

/// Where the ring of `cap` (straight in (u, v) from the node before the pole to the one after it)
/// would not lie inside the face: a node of any of the face's loops (`ranges`), across the ring's
/// span, on the ring or on the pole's side of it, a side of a loop crossing the ring inside its
/// span, or a node of the run itself on the other side
/// (a pole's face of three sides whose third side, straight in (u, v), has nodes between the two
/// it ends at: the ring runs along that side, and the rest of the face has no area). The pole's
/// side is that of the run's node farthest from the ring line. The sides from those two nodes to
/// the pole, each to be split at its middle on its edge, so the next plan's ring passes inside.
/// Empty where the ring lies inside, and where the pole's side is not known (the run on the ring
/// line, or a coordinate not finite): the face then goes on to the fan's own checks.
fn ring_off_boundary(
    cap: &PoleCap,
    uvs: &[[f64; 2]],
    fixed: &[Vec3],
    ranges: &[std::ops::Range<usize>],
) -> Vec<SplitSide> {
    if cap.copies.is_empty() {
        return Vec::new();
    }
    let (Some(&a), Some(&b)) = (uvs.get(cap.before), uvs.get(cap.after)) else {
        return Vec::new();
    };
    let ab = [b[0] - a[0], b[1] - a[1]];
    let across = |q: [f64; 2]| ab[0] * (q[1] - a[1]) - ab[1] * (q[0] - a[0]);
    let along = |q: [f64; 2]| ab[0] * (q[0] - a[0]) + ab[1] * (q[1] - a[1]);
    let run: Vec<f64> = cap
        .copies
        .iter()
        .filter_map(|&k| uvs.get(k).map(|&q| across(q)))
        .collect();
    let pole_side = run.iter().copied().fold(
        0.0,
        |best: f64, x| if x.abs() > best.abs() { x } else { best },
    );
    let span = along(b);
    if !(pole_side.is_finite() && pole_side != 0.0 && span.is_finite() && span > 0.0)
        || run.iter().any(|x| !x.is_finite())
    {
        return Vec::new();
    }
    let crossed = run.iter().any(|&x| x * pole_side < 0.0);
    let ours = |k: usize| k == cap.before || k == cap.after || cap.copies.contains(&k);
    let inside = |t: f64| t > 0.0 && t < span;
    let mut cuts = crossed;
    // Deepest penetration `s = across(q) / pole_side` in `[0, 1)` of any offending boundary point
    // toward the pole (`0` on the ring line, `1` at the pole): placing the new ring at
    // `0.5 * (1 - deepest)` clears a close boundary in one round instead of halving repeatedly.
    let mut deepest = 0.0_f64;
    let mut past_pole = false;
    let mut record = |s: f64| {
        cuts = true;
        if !(s.is_finite() && s < 1.0) {
            past_pole = true;
        } else if s > deepest {
            deepest = s;
        }
    };
    for q in ranges
        .iter()
        .flat_map(|r| r.clone())
        .filter(|k| !ours(*k))
        .filter_map(|k| uvs.get(k).copied())
    {
        let t = along(q);
        let x = across(q);
        if !(x * pole_side < 0.0) && (inside(t) || (x * pole_side > 0.0 && t >= 0.0 && t <= span))
        {
            record(x / pole_side);
        }
    }
    // A side of a loop that crosses the ring inside its span, though both its ends lie past the
    // ring's ends or across it (a hole reaching over the ring between its nodes). Sides with an
    // end at the ring's ends or on the run are the cap's own.
    for r in ranges {
        let n = r.len();
        for k in 0..n {
            let (i, j) = (r.start + k, r.start + (k + 1) % n);
            let (Some(&p), Some(&q)) = (uvs.get(i), uvs.get(j)) else {
                continue;
            };
            let (x, y) = (across(p), across(q));
            if ours(i) || ours(j) || !(x * y < 0.0) {
                continue;
            }
            let f = x / (x - y);
            if !inside(along([p[0] + (q[0] - p[0]) * f, p[1] + (q[1] - p[1]) * f])) {
                continue;
            }
            // Clip the segment to `0 <= along <= span` to measure its deepest excursion toward the
            // pole inside the ring's span.
            let (tp, tq) = (along(p), along(q));
            let (mut u0, mut u1) = (0.0_f64, 1.0_f64);
            if tq > tp {
                u0 = u0.max(-tp / (tq - tp));
                u1 = u1.min((span - tp) / (tq - tp));
            } else if tq < tp {
                u0 = u0.max((span - tp) / (tq - tp));
                u1 = u1.min(-tp / (tq - tp));
            }
            let s_at = |u: f64| (x + u * (y - x)) / pole_side;
            record(s_at(u0).max(s_at(u1)).max(0.0));
        }
    }
    if !cuts {
        return Vec::new();
    }
    let keep = if !past_pole && deepest.is_finite() && deepest < 1.0 {
        (0.5 * (1.0 - deepest)).clamp(1e-5, 0.5)
    } else {
        0.5
    };
    into_pole_at(cap, fixed, keep)
}

/// The sides of `cap` from the nodes either side of its pole to the pole, each to be split at its
/// middle on its edge, so the next plan's ring passes inside the face.
fn into_pole(cap: &PoleCap, fixed: &[Vec3]) -> Vec<SplitSide> {
    into_pole_at(cap, fixed, 0.5)
}

/// The sides of `cap` from the nodes either side of its pole to the pole, each split at fraction
/// `keep` of its length from the pole (`0 < keep <= 0.5`).
fn into_pole_at(cap: &PoleCap, fixed: &[Vec3], keep: f64) -> Vec<SplitSide> {
    let (Some(&c0), Some(&cm)) = (cap.copies.first(), cap.copies.last()) else {
        return Vec::new();
    };
    let (Some(&first), Some(&last), Some(&before), Some(&after)) = (
        fixed.get(c0),
        fixed.get(cm),
        fixed.get(cap.before),
        fixed.get(cap.after),
    ) else {
        return Vec::new();
    };
    vec![
        SplitSide {
            from: before,
            to: first,
            at: vec![1.0 - keep],
        },
        SplitSide {
            from: last,
            to: after,
            at: vec![keep],
        },
    ]
}

/// Whether the ring of `cap` (straight in (u, v) from the node before the pole to the one after
/// it) runs along the face's boundary by construction: the boundary from the node after the pole
/// round to the one before it (the way that does not pass the pole) is one straight side of the
/// polygon, that very line, and the ring has an inner node (`ring_has_inner`: without one the
/// fan's one triangle is the whole face); or it is one edge whose pcurve is a straight line in
/// (u, v), those two nodes its ends: its nodes, both ends included, are one of `lines`
/// ([`Boundary::lines`]). The rest of the face then has no area. Its nodes are the edge's own
/// points, so this asks no nearness: the edge's nodes may lie a rounding either side of the ring
/// line (two pcurves meeting at a vertex), which [`ring_off_boundary`]'s sign test cannot read.
fn ring_on_boundary(
    cap: &PoleCap,
    fixed: &[Vec3],
    ranges: &[std::ops::Range<usize>],
    lines: &[Line],
    ring_has_inner: impl FnOnce() -> bool,
) -> bool {
    let Some(r) = ranges.get(cap.lp) else {
        return false;
    };
    let n = r.len();
    if !(r.contains(&cap.after) && r.contains(&cap.before)) {
        return false;
    }
    // The nodes from the one after the pole on to the one before it, in loop order.
    let mut chain: Vec<Vec3> = Vec::new();
    let mut k = cap.after;
    for _ in 0..n {
        let Some(&p) = fixed.get(k) else {
            return false;
        };
        chain.push(p);
        if k == cap.before {
            break;
        }
        k = if k + 1 >= r.end { r.start } else { k + 1 };
    }
    if k != cap.before {
        return false;
    }
    if chain.len() == 2 {
        return ring_has_inner();
    }
    // One straight edge use, or several end to end on one parameter line (a circle the face's
    // other faces split at a vertex): the chain from its first node, a use at a time.
    let mut k = 0;
    let mut on: Option<Option<(usize, u64)>> = None;
    let mut uses = 0;
    while k + 1 < chain.len() {
        let Some(line) = lines.iter().find(|l| l.nodes.len() >= 2 && chain.get(k..k + l.nodes.len()) == Some(l.nodes.as_slice())) else {
            return false;
        };
        if on.is_some_and(|o| o != line.on || o.is_none()) {
            return false;
        }
        on = Some(line.on);
        uses += 1;
        k += line.nodes.len() - 1;
    }
    uses == 1 || on.flatten().is_some()
}

/// The inner nodes of the ring of `cap`: the line in (u, v) from the boundary node before the
/// pole to the one after it (both ends count among its segments: a seam's two nodes are its
/// ends, one point), divided evenly by the turn round the pole in 3D, not by its parameter (a
/// rational spline's runs unevenly round its arcs), into [`ring_segments`] for the spec's angle
/// `min_angle`, then fewer while
/// the fan's angle at the pole between two neighbours falls short of it in 3D (down to one per
/// quarter turn), so the fan keeps the angle. Where the ring lies farther out than its chords can
/// keep the tolerance `tol` (the planner could not put nodes nearer the pole), it is divided more
/// finely instead, so its chords keep the tolerance, and the face is named short of the angle.
/// Each node's (u, v) and point; an error where the surface does not evaluate on the ring.
fn cap_ring(
    s: &EvalSurface,
    cap: &PoleCap,
    uvs: &[[f64; 2]],
    fixed: &[Vec3],
    tol: f64,
    min_angle: f64,
) -> std::result::Result<Vec<([f64; 2], Vec3)>, String> {
    /// Rounds of dividing the ring more finely where a chord still sags past the tolerance.
    const MAX_FINER: usize = 16;
    let (turn, pole, a, b) = ring_turn(s, cap, uvs, fixed)?;
    let at = |t: f64| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
    let point = |t: f64| {
        let q = at(t);
        s.derivs(q[0], q[1]).map(crate::vec::k3)
            .map(|d| d.0)
            .ok_or_else(|| format!("the surface does not evaluate on a pole's ring at {q:?}"))
    };
    // The turn round the pole from the ring's start, sampled along it: each node is placed by
    // its share of the whole turn, then bisected between the samples either side of it.
    const SAMPLES: usize = 256;
    const BISECTIONS: usize = 48;
    let mut table: Vec<(f64, Vec3, f64)> = Vec::new();
    let mut so_far = 0.0;
    for i in 0..=SAMPLES {
        let t = i as f64 / SAMPLES as f64;
        let p = point(t)?;
        if let Some(&(_, last, _)) = table.last() {
            so_far += edges::turn(last - pole, p - pole);
        }
        table.push((t, p, so_far));
    }
    let whole = so_far;
    let place = |share: f64| -> std::result::Result<f64, String> {
        let goal = whole * share;
        let Some(k) = table
            .windows(2)
            .position(|w| matches!(w, [_, (_, _, b)] if *b >= goal))
        else {
            return Ok(1.0);
        };
        let (Some(&(t0, p0, c0)), Some(&(t1, _, _))) = (table.get(k), table.get(k + 1)) else {
            return Ok(1.0);
        };
        let (mut lo, mut hi) = (t0, t1);
        for _ in 0..BISECTIONS {
            let mid = 0.5 * (lo + hi);
            if c0 + edges::turn(p0 - pole, point(mid)? - pole) < goal {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        Ok(0.5 * (lo + hi))
    };
    let nodes = |n: usize| -> std::result::Result<Vec<(f64, [f64; 2], Vec3)>, String> {
        (0..=n)
            .map(|i| {
                let t = if i == 0 {
                    0.0
                } else if i == n {
                    1.0
                } else {
                    place(i as f64 / n as f64)?
                };
                Ok((t, at(t), point(t)?))
            })
            .collect()
    };
    // A run of poles at more than one point is fanned from each of its points in turn, each to
    // its share of the ring ([`cap_fan`]): the ring has an inner node, so no triangle of it has
    // two boundary nodes in a row and the ring's end, which lie on one boundary curve.
    let points = cap
        .copies
        .windows(2)
        .filter(|w| matches!(w, [a, b] if fixed.get(*a) != fixed.get(*b)))
        .count()
        + 1;
    let fewest = if points > 1 { 2 } else { 1 };
    let least = ring_segments(turn, std::f64::consts::FRAC_PI_2).max(fewest);
    let mut n = ring_segments(turn, min_angle).max(fewest);
    let mut ring = nodes(n)?;
    // Fewer while a neighbour pair's angle at the pole in 3D falls short of the spec's.
    while n > least
        && ring
            .windows(2)
            .any(|w| matches!(w, [x, y] if edges::turn(x.2 - pole, y.2 - pole) < min_angle))
    {
        n -= 1;
        ring = nodes(n)?;
    }
    // More finely where a chord sags past the tolerance.
    for _ in 0..MAX_FINER {
        let sags = ring.windows(2).any(|w| {
            let [x, y] = w else { return false };
            [0.25, 0.5, 0.75].iter().any(|f| {
                point(x.0 + f * (y.0 - x.0)).is_ok_and(|p| p.dist_to_segment(x.2, y.2) > tol)
            })
        });
        if !sags || n >= edges::MAX_EDGE_NODES {
            break;
        }
        n = (n + n.div_ceil(4)).min(edges::MAX_EDGE_NODES);
        ring = nodes(n)?;
    }
    // The inner nodes: the ends are the boundary's.
    Ok(ring
        .into_iter()
        .skip(1)
        .take(n.saturating_sub(1))
        .map(|(_, q, p)| (q, p))
        .collect())
}

/// The fan of a pole's cap: the triangles from the pole's `copies` (boundary nodes, in loop
/// order, at the points `pos`) to the ring `ring` (from the node before the pole to the one after
/// it), in the numbering of `uv`, counter-clockwise in (u, v). The copies at one point: the first
/// copy to every ring segment but the last, the copies to the ring's last inner node (triangles
/// with two corners at the pole, which the planner leaves out, so the fan covers the cap in
/// (u, v)), and the last copy to the last segment. A run at several points (a stretch of the
/// boundary within the reach of a collapsed side) is fanned the same way from each point in
/// turn, each to an even share of the ring's inner nodes, the step from one point to the next
/// a triangle on the inner node where they meet. `None` where a triangle other than a step between two
/// copies of one point has no area in (u, v) or turns against the cap's polygon (the fan would
/// overlap itself), or a run at several points has a ring with no inner node. A step between two
/// copies of one point (a node within the reach of the pole has two, a step apart in (u, v)) has
/// no area in 3D and is left out of the plan: its turn in (u, v) is not asked.
fn cap_fan(
    copies: &[usize],
    ring: &[usize],
    uv: &[[f64; 2]],
    pos: &[Vec3],
) -> Option<Vec<[u32; 3]>> {
    let id = |k: usize| u32::try_from(k).ok();
    let groups: Vec<&[usize]> = copies.chunk_by(|a, b| pos.get(*a) == pos.get(*b)).collect();
    let cm = *copies.last()?;
    let m = ring.len().checked_sub(1)?;
    let inner_last = m.checked_sub(1)?;
    let p = groups.len();
    if p > 1 && inner_last < 1 {
        return None;
    }
    // The ring node where each point's fan ends and the next one's starts: the `inner_last`
    // segments up to the last inner node shared evenly among the points, each ending on an inner
    // node (never before the first), the last point's on the last inner node.
    let end = |g: usize| {
        if g + 1 >= p {
            inner_last
        } else {
            ((g + 1) * inner_last / p).max(1)
        }
    };
    // Each triangle, and whether it is the step between two copies of one point (no area in 3D).
    let mut tris: Vec<([usize; 3], bool)> = Vec::new();
    let mut from = 0;
    for (g, run) in groups.iter().enumerate() {
        let (&first, &last_copy) = (run.first()?, run.last()?);
        let to = end(g);
        for k in from..to {
            tris.push(([first, *ring.get(k)?, *ring.get(k + 1)?], false));
        }
        let at = *ring.get(to)?;
        for w in run.windows(2) {
            let (&a, &b) = (w.first()?, w.get(1)?);
            tris.push(([b, a, at], true));
        }
        if let Some(next) = groups.get(g + 1) {
            tris.push(([*next.first()?, last_copy, at], false));
        }
        from = to;
    }
    let last = *ring.get(inner_last)?;
    tris.push(([cm, last, *ring.get(m)?], false));
    // Every triangle above runs the way the cap's polygon does (the ring from its start to its
    // end, then the run back), but the steps between two copies of one point. The cap's polygon
    // is simple, so triangles that all turn its way and share their sides as a fan does cover it
    // exactly once: a triangle turning the other way (a run bending toward the ring past what its
    // share of the ring can see) means an overlap, and the cap is not fanned. A step between two
    // copies has no area in 3D and is left out of the plan, so where one turns the other way the
    // overlap is limited to that step, within the reach of the pole.
    let polygon: Vec<usize> = ring
        .iter()
        .copied()
        .chain(copies.iter().rev().copied())
        .collect();
    let mut whole = 0.0;
    for (k, &i) in polygon.iter().enumerate() {
        let (p, q) = (
            *uv.get(i)?,
            *uv.get(*polygon.get((k + 1) % polygon.len())?)?,
        );
        whole += p[0] * q[1] - q[0] * p[1];
    }
    if !(whole.abs() > 0.0) {
        return None;
    }
    tris.into_iter()
        .map(|([a, b, c], step)| {
            let (qa, qb, qc) = (*uv.get(a)?, *uv.get(b)?, *uv.get(c)?);
            let area = (qb[0] - qa[0]) * (qc[1] - qa[1]) - (qb[1] - qa[1]) * (qc[0] - qa[0]);
            // The step between two copies of one point has no area in 3D and is left out of the
            // plan ([`plan_face`] drops a triangle on two boundary nodes at one point): which way
            // it turns in (u, v) says nothing of the cap (the two copies of a node within the
            // reach of the pole are a step apart along the collapsed direction, and may lie
            // against the ring's side).
            if !step && !(area * whole > 0.0) {
                return None;
            }
            Some(if area > 0.0 {
                [id(a)?, id(b)?, id(c)?]
            } else {
                [id(a)?, id(c)?, id(b)?]
            })
        })
        .collect()
}

/// The fastest the surface `s` runs along u and along v (mm per parameter unit) over the box
/// `bbox`, sampled on a 9 x 9 grid, and at least `mean`: a lattice of side `h / fast` in each
/// parameter is no wider than `h` in 3D anywhere the samples see.
fn fastest(s: &EvalSurface, bbox: [(f64, f64); 2], mean: [f64; 2]) -> [f64; 2] {
    const SAMPLES: usize = 9;
    let mut fast = mean;
    let [(u0, u1), (v0, v1)] = bbox;
    for i in 0..SAMPLES {
        for j in 0..SAMPLES {
            let u = u0 + (u1 - u0) * (i as f64 + 0.5) / SAMPLES as f64;
            let v = v0 + (v1 - v0) * (j as f64 + 0.5) / SAMPLES as f64;
            if let Some((_, su, sv)) = s.derivs(u, v).map(crate::vec::k3) {
                fast = [fast[0].max(su.len()), fast[1].max(sv.len())];
            }
        }
    }
    fast.map(|x| if x.is_finite() && x > 0.0 { x } else { 1.0 })
}

/// How near in 3D, as a fraction of the side asked there, a seed may lie to another seed or a
/// boundary node ([`mesh_seeds`]).
const SEED_GAP: f64 = 0.8;

/// The mesh path's seeds of a face: the equilateral lattice of side `h / fast` over `bbox`
/// inside the loops `polys` (no wider than `h` in 3D, see [`fastest`]), taken in its order
/// where its point lies at least [`SEED_GAP`] of the side asked there (`h`, or less where
/// `size_at` asks) from the boundary nodes `fixed` and the seeds taken before it, in 3D: where
/// the surface runs slower than its fastest (towards a sphere's pole, round a torus's inside)
/// the lattice crowds in 3D, and the seeds are thinned to the side. Whether the lattice was
/// looked through ([`cdt::lattice_scanned`]).
fn mesh_seeds(
    s: &EvalSurface,
    bbox: [(f64, f64); 2],
    h: f64,
    polys: &[&[[f64; 2]]],
    fast: [f64; 2],
    fixed: &[Vec3],
    size_at: Option<size::SizeAt<'_>>,
) -> (Vec<[f64; 2]>, bool) {
    let (lattice, whole) = cdt::lattice_scanned(bbox, [h / fast[0], h / fast[1]], polys, fast);
    if !(h.is_finite() && h > 0.0) {
        return (lattice, whole);
    }
    // The points taken so far, by cell of a grid a side wide: every point nearer than the gap
    // is in the cell of the seed or a neighbour.
    let cell = |p: Vec3| [p.x, p.y, p.z].map(|x| (x / h).floor() as i64);
    let mut taken: crate::hash::BitsMap<[i64; 3], Vec<Vec3>> = crate::hash::BitsMap::default();
    for p in fixed {
        taken.entry(cell(*p)).or_default().push(*p);
    }
    let mut seeds = Vec::new();
    for q in lattice {
        let Some((p, _, _)) = s.derivs(q[0], q[1]).map(crate::vec::k3) else {
            continue;
        };
        let gap = SEED_GAP * size::local(h, size_at, p);
        let [x, y, z] = cell(p);
        let crowded = (-1..=1).any(|i| {
            (-1..=1).any(|j| {
                (-1..=1).any(|k| {
                    taken
                        .get(&[x + i, y + j, z + k])
                        .is_some_and(|ps| ps.iter().any(|o| o.dist(p) < gap))
                })
            })
        });
        if !crowded {
            taken.entry([x, y, z]).or_default().push(p);
            seeds.push(q);
        }
    }
    (seeds, whole)
}

/// Whether a triangle of `tris` on the points `pos` faces against the surface at its corners, or
/// stands square to it over a turn of more than 90 degrees. Square alone says nothing: a sliver's
/// normal is its corners' rounding.
fn turned_over(tris: &[[u32; 3]], pos: &[Vec3], normal: impl Fn(usize) -> Option<Vec3>) -> bool {
    let nodes: Vec<Option<(Vec3, Vec3)>> = pos.iter().enumerate().map(|(i, p)| Some((*p, normal(i)?))).collect();
    let node = |i: u32| nodes.get(i as usize).copied().flatten();
    tris.iter().any(|t| {
        let (Some((a, na)), Some((b, nb)), Some((c, nc))) = (node(t[0]), node(t[1]), node(t[2])) else { return false };
        let Some(facet) = (b - a).cross(c - a).normalized() else { return false };
        let facing = facet.dot(na + nb + nc);
        facing < -0.3 || (facing < 0.3 && (na.dot(nb) < 0.0 || nb.dot(nc) < 0.0 || nc.dot(na) < 0.0))
    })
}

/// The points `inside` a face that lie in no boundary side's diametral ball, as every point its
/// shaping adds ([`shape`]): a side that was split, or moved with its edge, may have taken one in.
/// The loops are `ranges` of `map`, whose nodes are at `pos`.
fn clear_of_sides(inside: &[[f64; 2]], ranges: &[std::ops::Range<usize>], map: &[usize], pos: &[Vec3], point: impl Fn([f64; 2]) -> Option<Vec3>) -> Vec<[f64; 2]> {
    let node = |k: usize| map.get(k).and_then(|&i| pos.get(i)).copied();
    let sides: Vec<(Vec3, f64)> = ranges
        .iter()
        .flat_map(|r| (0..r.len()).map(move |k| (r.start + k, r.start + (k + 1) % r.len())))
        .filter_map(|(i, j)| node(i).zip(node(j)))
        .map(|(a, b)| ((a + b) * 0.5, 0.5 * a.dist(b)))
        .filter(|(_, reach)| *reach > 0.0)
        .collect();
    // The sides by their middles, those of one size (within a factor of two) together, in cells as
    // wide as the widest of their balls reaches: a ball a point lies in is in the point's cell or
    // a neighbour.
    let cell = |p: Vec3, wide: f64| [p.x, p.y, p.z].map(|x| (x / wide).floor() as i64);
    let mut by_size: std::collections::BTreeMap<i32, crate::hash::BitsMap<[i64; 3], Vec<(Vec3, f64)>>> = std::collections::BTreeMap::new();
    let wide = |size: i32| det::powi(2.0, size);
    for (middle, reach) in sides {
        let size = det::log2(reach).ceil() as i32;
        by_size.entry(size).or_default().entry(cell(middle, wide(size))).or_default().push((middle, reach));
    }
    let clear = |p: Vec3| {
        by_size.iter().all(|(size, cells)| {
            let [x, y, z] = cell(p, wide(*size));
            let near = |i, j, k| cells.get(&[x + i, y + j, z + k]).into_iter().flatten().any(|(m, reach)| m.dist(p) < *reach);
            !(-1..=1).any(|i| (-1..=1).any(|j| (-1..=1).any(|k| near(i, j, k))))
        })
    };
    inside.iter().copied().filter(|q| point(*q).is_some_and(clear)).collect()
}

/// [`plan_face_split`] for a face that does not ask to split its sides (the tests' entry).
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn plan_face(
    fi: usize,
    kind: &str,
    s: &poles::Face,
    loops: &[seam::Loop],
    lines: &[Line],
    rules: &size::Rules,
    size: (f64, [f64; 2]),
    reach: f64,
    stats: &mut PlanStats,
    lenient: Lenient,
    purpose: Purpose<'_>,
) -> Result<Planned> {
    plan_face_split(fi, kind, s, loops, lines, rules, size, reach, stats, lenient, purpose, &mut Halving::No, None)
}

/// One face: boundary loops in 3D (shared edge nodes) to parameters and triangles.
/// `size`: the face's target side length (mm) and the surface's mean speed along u and v.
/// `reach`: how near a pole a point is taken as one ([`Boundary::reach`]). `lines`: the nodes of
/// its edges straight in (u, v) ([`Boundary::lines`]). `lenient`: the last resort
/// for a face no method could plan (see [`Lenient`]). `purpose`: on the mesh path every face goes
/// to constrained Delaunay ([`cdt::mesh`]), however it suits a cheaper layout. `halving`: a face
/// that may have its turned boundary sides halved asks for that before its sag refinement.
#[allow(clippy::too_many_arguments)]
fn plan_face_split(
    fi: usize,
    kind: &str,
    s: &poles::Face,
    loops: &[seam::Loop],
    lines: &[Line],
    rules: &size::Rules,
    size: (f64, [f64; 2]),
    reach: f64,
    stats: &mut PlanStats,
    lenient: Lenient,
    purpose: Purpose<'_>,
    halving: &mut Halving,
    rim: Option<usize>,
) -> Result<Planned> {
    let tol = rules.tol;
    let least = match purpose {
        Purpose::Display => 0.0,
        Purpose::Mesh(_) => TURNED_LEAST * tol,
    };
    let (h, speed) = size;
    // The memory bounds that limit this face, if any ([`crate::Cap`]).
    let mut caps: Vec<crate::Cap> = Vec::new();
    let fail = |why: &str| unsupported(format!("face {fi} ({kind}): {why}"));
    // On the mesh path a loop whose every node is at a pole, all within the reach of one point
    // in 3D, is that point, not a boundary to mesh. Where the face lies on the side of it that
    // is outside the surface's parameter range, it bounds no area and the loop is left out; a
    // face with no other loop has no triangles. Where the face is the surface's patch on the
    // other side, it has area: the loop is kept and the face is refused as before ("a loop of N
    // nodes all at one pole", [`pole_caps`]), never left empty or meshed from a boundary that is
    // one point.
    let drops = |l: &seam::Loop| {
        matches!(purpose, Purpose::Mesh(_))
            && collapsed_at_pole(s, l, reach)
            && !point_loop_has_area(s, l)
    };
    let kept: Vec<seam::Loop>;
    let loops = if loops.iter().any(&drops) {
        kept = loops.iter().filter(|l| !drops(l)).cloned().collect();
        if kept.is_empty() {
            return Ok(Planned::Face(FacePlan {
                face: u32::try_from(fi).unwrap_or(u32::MAX),
                ..FacePlan::default()
            }));
        }
        kept.as_slice()
    } else {
        loops
    };
    let Polygons {
        uvs,
        fixed,
        ranges,
        seamed,
    } = polygons(s, loops, rules, h, reach).map_err(fail)?;
    if uvs.len() < 3 {
        return Err(fail("degenerate boundary"));
    }
    let mut bbox = [(f64::MAX, f64::MIN); 2];
    for p in &uvs {
        for (bb, x) in bbox.iter_mut().zip(p) {
            *bb = (bb.0.min(*x), bb.1.max(*x));
        }
    }
    // Constrained Delaunay in (u, v) scaled to millimetres: equilateral seeds of side `h`,
    // refined where triangles leave the surface, are too long or bend too much, then shaped by
    // Ruppert refinement.
    let planar = matches!(**s, EvalSurface::Plane { .. });
    let bare = planar && h.is_infinite();
    // A compact face is its boundary's constrained Delaunay alone: no seeds, no refinement and
    // no shaping, the flat fill's included.
    let compact = matches!(purpose, Purpose::Mesh(shape) if planar && shape.planar == Planar::Compact);
    let polys: Vec<&[[f64; 2]]> = ranges.iter().filter_map(|r| uvs.get(r.clone())).collect();
    let step = [h / speed[0], h / speed[1]];
    let delaunay = || {
        // A flat face with no size asked of it: the boundary nodes alone, no interior seeds.
        let seeds = if bare {
            Vec::new()
        } else {
            cdt::lattice(bbox, step, &polys, speed)
        };
        let eval = |u: f64, v: f64| {
            s.derivs(u, v).map(crate::vec::k3)
                .map(|(p, su, sv)| (p, su.cross(sv).normalized()))
        };
        let sag = cdt::Sag {
            eval: &eval,
            tol,
            h,
            turn: rules.turn,
            scale: speed,
            strays: None,
            focus: rules.focus,
        };
        let fill = cdt::Fill {
            seeds: &seeds,
            refine: if bare { None } else { Some((sag, MAX_REFINE)) },
            shape: !matches!(**s, EvalSurface::Plane { .. }),
            lenient: lenient == Lenient::Yes,
            flat: (bare && !compact && lenient == Lenient::No).then(|| cdt::Flat {
                min_angle: FLAT_MIN_ANGLE_DEG,
                max_points: uvs.len(),
                min_area: cdt::smallest_area(tol),
            }),
        };
        cdt::triangulate(&uvs, &ranges, fill).ok_or_else(|| fail("boundary crosses itself"))
    };
    // Planar and curved faces alike: a structured grid where the boundary runs along the
    // parameter box (a rectangle, a cylinder half), a Coons grid on four corners, else Delaunay.
    // The lenient fill is the constrained Delaunay alone: the caller names the face in the stats.
    // What limited the mesh path's shaping of the face, where it was shaped.
    let mut unshaped: Option<Vec<crate::ShapeLimit>> = None;
    // On a cylinder with matching rims the chord error of each column is
    // exactly that of its rim segment. Other trims keep normal refinement.
    let columns = match (purpose, rim) {
        (_, Some(d)) if ranges.len() == 1 && !seamed => grid::columns(&uvs, &fixed, d),
        (Purpose::Mesh(shape), None) if shape.sides == Sides::Columns && ranges.len() == 1 && !seamed => {
            knots::straight_side(s).and_then(|(_, d)| grid::columns(&uvs, &fixed, d))
        }
        _ => None,
    };
    let (extra, triangles) = if let Some(columns) = columns {
        stats.structured += 1;
        columns
    } else if let Purpose::Mesh(shape) = purpose
        && !compact
    {
        // The mesh path: every face, planar ones too, by constrained Delaunay with seeds a side
        // apart in 3D, refined for sag and side length, then shaped by its triangles in 3D.
        if planar {
            stats.planar += 1;
        } else {
            stats.delaunay += 1;
        }
        let fast = fastest(s, bbox, speed);
        // Each pole of the surface on the boundary is fanned on its own, from the pole to a
        // ring through the boundary nodes either side of it; the rest of the face is bounded
        // by the rings instead. Nodes are numbered: the boundary's, the rings', then the ones
        // refinement adds.
        let nb = uvs.len();
        let caps = pole_caps(s, &uvs, &fixed, &ranges, reach).map_err(|why| fail(&why))?;
        // A ring through boundary nodes farther from the pole than a ring may lie would have
        // chords off the surface by more than the tolerance at the fan's angle: the edges take
        // nodes at the ring's reach first, and the face is planned again ([`plan_at`]).
        // A pole's ring takes its segments from the angle asked; a curved face meshed to the
        // chord alone (#25950) asks for none, so its ring takes the fewest segments a ring
        // has (a quarter turn each), its reach still bounded by the chord and the side asked.
        let ring_angle = if shape.curved == crate::CurvedFaces::Chord {
            std::f64::consts::FRAC_PI_2
        } else {
            shape.min_angle.to_radians()
        };
        if matches!(shape.sides, Sides::Split | Sides::ClearCaps(_)) {
            let allow_reach = shape.sides == Sides::Split;
            let far: Vec<SplitSide> = caps
                .iter()
                .map(|cap| {
                    if allow_reach {
                        let (turn, pole, _, _) = ring_turn(s, cap, &uvs, &fixed)?;
                        let reach = ring_reach(
                            tol,
                            size::local(h, shape.size_at, pole),
                            turn,
                            ring_segments(turn, ring_angle),
                        );
                        let far = ring_too_far(cap, &fixed, reach);
                        if !far.is_empty() {
                            return Ok(far);
                        }
                    }
                    let off = ring_off_boundary(cap, &uvs, &fixed, &ranges);
                    // A ring on the boundary by construction, whatever the rounding of the
                    // nodes there says: moved inward as one the boundary meets.
                    Ok(
                        if off.is_empty()
                            && ring_on_boundary(cap, &fixed, &ranges, lines, || {
                                cap_ring(s, cap, &uvs, &fixed, tol, ring_angle)
                                    .is_ok_and(|ring| !ring.is_empty())
                            })
                        {
                            into_pole(cap, &fixed)
                        } else {
                            off
                        },
                    )
                })
                .collect::<std::result::Result<Vec<Vec<SplitSide>>, String>>()
                .map_err(|why| fail(&why))?
                .into_iter()
                .flatten()
                .collect();
            if !far.is_empty() {
                return Ok(Planned::Split(far, Vec::new()));
            }
        }
        let (mut nodes, mut pos): (Vec<[f64; 2]>, Vec<Vec3>) = (uvs.clone(), fixed.clone());
        let mut fan: Vec<[u32; 3]> = Vec::new();
        // The rings' sides, in the face's numbering.
        let mut ring_sides: Vec<(u32, u32)> = Vec::new();
        // The poles' copies, the fans' corners at the poles.
        let pole_ids: std::collections::BTreeSet<u32> = caps
            .iter()
            .flat_map(|c| c.copies.iter().filter_map(|&k| u32::try_from(k).ok()))
            .collect();
        // Each loop as the rest of the face runs it: its nodes, a cap's copies of its pole
        // replaced by the cap's ring.
        let mut runs: Vec<Vec<usize>> = ranges.iter().map(|r| r.clone().collect()).collect();
        for cap in &caps {
            let ring = cap_ring(s, cap, &uvs, &fixed, tol, ring_angle)
                .map_err(|why| fail(&why))?;
            let first = nodes.len();
            for (q, p) in &ring {
                nodes.push(*q);
                pos.push(*p);
            }
            // The ring from the node before the pole to the one after it.
            let ring_ids: Vec<usize> = std::iter::once(cap.before)
                .chain(first..nodes.len())
                .chain(std::iter::once(cap.after))
                .collect();
            fan.extend(
                cap_fan(&cap.copies, &ring_ids, &nodes, &pos)
                    .ok_or_else(|| fail("a pole's cap cannot be fanned in (u, v)"))?,
            );
            ring_sides.extend(ring_ids.windows(2).filter_map(|w| {
                Some((
                    u32::try_from(*w.first()?).ok()?,
                    u32::try_from(*w.get(1)?).ok()?,
                ))
            }));
            if let Some(run) = runs.get_mut(cap.lp) {
                // Started at the node after the pole, the loop ends with the node before it and
                // the copies; the copies leave it, and the ring's inner nodes take their place.
                let from = run
                    .iter()
                    .position(|&k| k == cap.after)
                    .ok_or_else(|| fail("a pole's cap off its loop"))?;
                run.rotate_left(from);
                let at = run
                    .iter()
                    .position(|&k| Some(&k) == cap.copies.first())
                    .ok_or_else(|| fail("a pole's cap off its loop"))?;
                if run.get(at..) != Some(cap.copies.as_slice()) {
                    return Err(fail("a pole's copies apart on its loop"));
                }
                run.truncate(at);
                run.extend(first..nodes.len());
            }
        }
        // The rest of the face in its own numbering: its loops' nodes in order.
        let mut map: Vec<usize> = Vec::new();
        let mut mranges: Vec<std::ops::Range<usize>> = Vec::new();
        for run in &runs {
            let start = map.len();
            map.extend(run.iter().copied());
            mranges.push(start..map.len());
        }
        let muv: Vec<[f64; 2]> = map.iter().filter_map(|&k| nodes.get(k).copied()).collect();
        if muv.len() != map.len() {
            return Err(fail("a loop's node is missing"));
        }
        let mpolys: Vec<&[[f64; 2]]> = mranges.iter().filter_map(|r| muv.get(r.clone())).collect();
        // A ball asked for no size function or facet angle is seeded at the side its chord asks for, so there is
        // next to nothing left to refine; any other surface by the lattice.
        let rings: Vec<(Vec3, f64, f64)> = caps
            .iter()
            .filter_map(|c| {
                let pole = *fixed.get(*c.copies.first()?)?;
                let ends = [*fixed.get(c.before)?, *fixed.get(c.after)?];
                let radius = ends.iter().map(|p| p.dist(pole)).fold(0.0, f64::max);
                let side = ring_sides.iter().filter_map(|&(i, j)| {
                    let (a, b) = (*pos.get(i as usize)?, *pos.get(j as usize)?);
                    (a.dist(pole) <= 1.5 * radius).then(|| a.dist(b))
                });
                Some((pole, radius, side.fold(0.0, f64::max)))
            })
            .collect();
        let round = match (shape.size_at, rules.turn) {
            (None, None) => ball_seeds::ball(s, bbox, tol).and_then(|ball| {
                ball_seeds::seeds(s, &ball, bbox, h, tol, &mpolys, &pos, &rings).map(|seeds| (ball, seeds))
            }),
            _ => None,
        };
        let ball = round.as_ref().map(|(ball, _)| *ball);
        // Its triangles are flipped to the ball's before any is judged ([`shape`]): in (u, v), where
        // the ball runs slower toward its poles, they are long there and sag for their shape alone.
        let refine = ball.is_none().then_some(MAX_MESH_REFINE);
        let (seeds, whole) = match round {
            Some((_, seeds)) => (seeds, true),
            None => mesh_seeds(s, bbox, h, &mpolys, fast, &pos, shape.size_at),
        };
        let eval = |u: f64, v: f64| {
            s.derivs(u, v).map(crate::vec::k3)
                .map(|(p, su, sv)| (p, su.cross(sv).normalized()))
        };
        // A ball has nothing between its points that their middle does not show.
        let knot_lines = ball.is_none().then(|| knots::KnotLines::of(s));
        let strays = |side: [[f64; 2]; 2], ends: [Vec3; 2]| {
            let at = |q: [f64; 2]| s.derivs(q[0], q[1]).map(crate::vec::k3).map(|d| d.0);
            knot_lines.as_ref()?.strays(at, side, ends, tol)
        };
        let sag = cdt::Sag {
            eval: &eval,
            tol,
            h,
            turn: rules.turn,
            scale: fast,
            strays: Some(&strays),
            focus: None,
        };
        // The points carried over were refined already. The face starts from its lattice again where
        // one of them lands on a side of the boundary as it is now, which it would split.
        let carried = (!shape.inside.is_empty())
            .then(|| {
                let kept = clear_of_sides(shape.inside, &mranges, &map, &pos, |q| s.derivs(q[0], q[1]).map(crate::vec::k3).map(|d| d.0));
                cdt::mesh(&muv, &mranges, &kept, &sag, shape.size_at, None)
            })
            .flatten();
        let meshed = carried
            .or_else(|| cdt::mesh(&muv, &mranges, &seeds, &sag, shape.size_at, refine))
            .ok_or_else(|| fail("boundary crosses itself"))?;
        let mut limits: Vec<crate::ShapeLimit> = Vec::new();
        if !whole {
            limits.push(crate::ShapeLimit::Seeds);
        }
        if meshed.capped {
            limits.push(crate::ShapeLimit::Points);
        }
        // Its triangles in the face's numbering, with the caps' fans.
        let base = nodes.len();
        let global = |i: u32| -> Option<u32> {
            let i = i as usize;
            let g = if i < map.len() {
                *map.get(i)?
            } else {
                base + (i - map.len())
            };
            u32::try_from(g).ok()
        };
        // Each boundary node as the triangles name it ([`cdt::Meshed::merged`]): where a loop
        // passes one point twice (a slit's two runs, the vertex where the slit leaves the rest of
        // its loop), the triangles name its first node, so the shaping keys the boundary's sides
        // by the same nodes and keeps every one of them.
        let mut named: Vec<u32> = (0..nb).filter_map(|k| u32::try_from(k).ok()).collect();
        for (k, m) in meshed.merged.iter().enumerate() {
            if let (Some(&own), Some(g)) = (map.get(k), global(*m))
                && let Some(slot) = named.get_mut(own)
            {
                *slot = g;
            }
        }
        let mut tris: Vec<[u32; 3]> = Vec::new();
        for t in &meshed.triangles {
            let (Some(a), Some(b), Some(c)) = (global(t[0]), global(t[1]), global(t[2])) else {
                return Err(fail("a triangle's node is missing"));
            };
            tris.push([a, b, c]);
        }
        let fans = tris.len()..tris.len() + fan.len();
        tris.extend(fan);
        for q in &meshed.extra {
            nodes.push(*q);
            pos.push(
                s.derivs(q[0], q[1]).map(crate::vec::k3)
                    .map(|d| d.0)
                    .ok_or_else(|| fail(&format!("the surface does not evaluate at {q:?}")))?,
            );
        }
        let point = |q: [f64; 2]| s.derivs(q[0], q[1]).map(crate::vec::k3).map(|d| d.0);
        // A 3D point's parameters on the surface, by the kernel's closest point, unwrapped to
        // the parameters it is looked for from.
        let dom = uv::domain(s);
        let project = |p: Vec3, from: [f64; 2], accept: f64| -> Option<[f64; 2]> {
            let q = solidcore::eval::plan::uv::project(s, &dom, p.into(), Some(from), accept)?;
            Some([
                uv::unwrap(q[0], from[0], dom.period[0]),
                uv::unwrap(q[1], from[1], dom.period[1]),
            ])
        };
        let whole_sides = match shape.sides {
            Sides::Split => None,
            Sides::Kept => Some(crate::ShapeLimit::SidesOnNoEdge),
            Sides::Exhausted => Some(crate::ShapeLimit::Rounds),
            Sides::ClearCaps(limit) => Some(limit),
            Sides::EdgeNodes | Sides::Columns => Some(crate::ShapeLimit::EdgeNodes),
        };
        // How far a flat point lies off the surface: from the point of its parameters, or off a ball
        // itself, where those of a side's middle lie beside it near a pole, not under it.
        let off = |q: [f64; 2], x: Vec3| match ball {
            Some(ball) => ball.off(x),
            None => point(q).map_or(0.0, |s| s.dist(x)),
        };
        let middle_off = |q: [f64; 2], [a, b, c]: [Vec3; 3]| match ball {
            Some(ball) => ball.depth(a, b, c),
            None => off(q, (a + b + c) * (1.0 / 3.0)),
        };
        // A curved face refined to the chord alone (#25950): no angle to reach, so no triangle
        // is split for being sharp and no side for being encroached on.
        let chord_only = !planar && shape.curved == crate::CurvedFaces::Chord;
        let shaping = shape::Rules {
            min_angle: if chord_only { 0.0 } else { shape.min_angle.to_radians() },
            tol,
            h,
            size_at: shape.size_at,
            budget: MAX_MESH_REFINE.saturating_sub(meshed.extra.len()),
            whole: whole_sides,
            project: &project,
            off: &off,
            middle_off: &middle_off,
            strays: &strays,
        };
        // Shaped whole: the fans kept as they are, the rings split in the face where they must,
        // the face's own boundary sides on their edges.
        match shape::shape(
            &mut nodes,
            &mut pos,
            &mut tris,
            (&ranges, &named),
            (ring_sides.as_slice(), fans, &pole_ids),
            &point,
            &shaping,
        ) {
            // The sides its shaping would split go on their edges first ([`plan_at`]).
            shape::Shaped::Split(split) => {
                let sides = split
                    .into_iter()
                    .filter_map(|(i, j, at)| {
                        Some(SplitSide {
                            from: *fixed.get(i)?,
                            to: *fixed.get(j)?,
                            at,
                        })
                    })
                    .collect();
                // A pole's cap is made anew, its ring with it: such a face starts from its lattice.
                let inside = if caps.is_empty() {
                    nodes.split_off(nb)
                } else {
                    Vec::new()
                };
                return Ok(Planned::Split(sides, inside));
            }
            shape::Shaped::Done(more) => {
                // Points carried over need not suit a strip narrower than the side asked: a triangle
                // can reach round a rod, from one end of its seam to the other. The lattice's mesh is
                // taken then, where it is finished on the same boundary; round a bend tighter than
                // the chord every mesh has such triangles.
                if !shape.inside.is_empty() && turned_over(&tris, &pos, |i| nodes.get(i).and_then(|q| eval(q[0], q[1])?.1)) {
                    let anew = Purpose::Mesh(Shape { inside: &[], ..shape });
                    let mut named = stats.clone();
                    // It asks for its turned sides to be halved as the face itself may: taken with
                    // them, a strip thinner than its chords' sag stays turned over (#33085). Pinned
                    // by `a_rim_thinner_than_its_chords_sag_has_no_facet_turned_over_on_the_mesh_path`.
                    let mut asks = *halving;
                    match plan_face_split(fi, kind, s, loops, lines, rules, size, reach, &mut named, lenient, anew, &mut asks, rim) {
                        Ok(face @ Planned::Face(_)) => {
                            *stats = named;
                            return Ok(face);
                        }
                        Ok(split) if asks == Halving::Asked => {
                            *halving = asks;
                            return Ok(split);
                        }
                        _ => {}
                    }
                }
                for l in more {
                    if !limits.contains(&l) {
                        limits.push(l);
                    }
                }
            }
        }
        unshaped = Some(limits);
        (nodes.split_off(nb), tris)
    } else if lenient == Lenient::Yes {
        delaunay()?
    } else {
        // The face's grid lines, divided only as far as a layout reads them. The bound that thins
        // them is named whether one does or not; a plane's boundary alone has none to name.
        let quad = if ranges.len() == 1 && !seamed && !bare {
            grid::quad(&uvs)
        } else {
            None
        };
        let mut division = division::Division::new(s, bbox, rules, h);
        let grid_cap = if quad.is_some() {
            grid::MAX_STRUCTURED_GRID
        } else {
            grid::MAX_FACE_GRID
        };
        if !bare && let Some(cap) = division.thin_to(&uvs, grid_cap) {
            caps.push(cap);
        }
        let structured = match quad {
            Some(q) => {
                // Interior lines: the boundary's own where opposite sides agree (refined where the
                // surface turns more between them inside the face), else the division.
                let lines = |d: usize| {
                    let (Some(&(b0, b1)), Some(&across)) = (bbox.get(d), bbox.get(1 - d)) else {
                        return Vec::new();
                    };
                    let inner = |l: Vec<f64>| {
                        l.into_iter()
                            .filter(|x| *x > b0 && *x < b1)
                            .collect::<Vec<f64>>()
                    };
                    match grid::aligned_lines(&uvs, &q, d) {
                        Some(aligned) => {
                            let ends: Vec<f64> = std::iter::once(b0)
                                .chain(aligned)
                                .chain(std::iter::once(b1))
                                .collect();
                            inner(uv::refine(s, d, &ends, across, rules, h, MAX_LINES))
                        }
                        None => inner(division.lines(d).to_vec()),
                    }
                };
                let (lu, lv) = (lines(0), lines(1));
                let strip = match (lu.is_empty(), lv.is_empty()) {
                    (false, true) => grid::strip(&uvs, &q, 0),
                    (true, false) => grid::strip(&uvs, &q, 1),
                    _ => None,
                };
                strip.map(|t| (Vec::new(), t)).or_else(|| {
                    grid::structured(
                        &uvs,
                        &fixed,
                        &q,
                        &grid::interior(lu, bbox[0]),
                        &grid::interior(lv, bbox[1]),
                    )
                    .or_else(|| {
                        grid::structured(
                            &uvs,
                            &fixed,
                            &q,
                            &grid::interior(division.lines(0).to_vec(), bbox[0]),
                            &grid::interior(division.lines(1).to_vec(), bbox[1]),
                        )
                    })
                })
            }
            None => None,
        };
        let structured = match structured {
            // A flat face with no size asked of it is its boundary alone (the Delaunay below).
            None if ranges.len() == 1 && !seamed && !bare => {
                // Its lines run the whole way across the face, so in a plan finer in a box they are
                // put in as in the body's own plan, beside those its sides bring: the triangles that
                // reach into the box are divided below ([`sag::refine`]).
                let whole = rules.outside();
                let fine = |a: [f64; 2], b: [f64; 2]| uv::fine_between(s, &whole, h, a, b);
                coons::coons(&uvs, &fixed, speed, grid::MAX_FACE_GRID, h, Some(&fine))
            }
            other => other,
        };
        match structured {
            Some(r) => {
                if planar {
                    stats.planar += 1;
                } else {
                    stats.structured += 1;
                }
                r
            }
            None => {
                // A curved face neither box nor four-cornered: cut into four-sided patches, else
                // the iso-line grid cut along its motorcycle traces and trimmed by its boundary,
                // else Delaunay. A plane: the butterfly of a round face, else Delaunay (a plane
                // is shaded the same by any triangles, and its Delaunay needs no refinement).
                // A curved strip, straight and within a side across one parameter (its division
                // there has no line inside) and with no room for a point of its own (a thread's
                // root band, which runs out obliquely so it has no four corners), is its boundary
                // nodes alone, refined where the surface leaves them: patches and grid lines
                // across it would only crowd it (the butterfly's cuts run lengthwise through a
                // long strip, seeded the whole way). A strip curved across (a fillet narrower
                // than a side) keeps the layouts that follow its curvature, but not the
                // patches: with no room for a point of its own a face is narrower than a side
                // everywhere, and the butterfly's square and wings cut lengthwise through it,
                // seeded at the spacing across (a thread's crest 0.7 mm wide and 600 mm long,
                // over two turns: two wings of 106 000 nodes each, their Coons grids folded); it
                // takes the trimmed grid, else Delaunay.
                let face = Region {
                    s,
                    uvs: &uvs,
                    fixed: &fixed,
                    ranges: &ranges,
                    rules,
                    h,
                    speed,
                    division: &division,
                };
                let room = cdt::has_room(bbox, step, &polys, speed);
                let strip = !seamed
                    && !planar
                    && !room
                    && (division.lines(0).len() <= 2 || division.lines(1).len() <= 2);
                let trimmed = if seamed || strip {
                    None
                } else if planar {
                    if ranges.len() == 1 && h.is_finite() {
                        plan_pieces(&face)
                    } else {
                        None
                    }
                } else {
                    room.then(|| plan_pieces(&face)).flatten().or_else(|| {
                        let traces = motorcycle::traces(&uvs, &ranges, speed, 0.25 * h);
                        let (us, vs) = (division.lines(0), division.lines(1));
                        cutgrid::cut_grid(&uvs, &ranges, us, vs, &traces, speed)
                    })
                };
                match trimmed {
                    Some(r) => {
                        stats.structured += 1;
                        r
                    }
                    None => {
                        if planar {
                            stats.planar += 1;
                        } else {
                            stats.delaunay += 1;
                        }
                        delaunay()?
                    }
                }
            }
        }
    };
    // A lenient fill leaves out the sides that cross: the boundary is followed everywhere else.
    // Asked of the whole triangulation: the triangles left out next, with two corners on one
    // point, have no area and two sides that are one segment run both ways, so the rest closes
    // up without them. A strip between two straight edges that join the same two vertices (an
    // imported sliver, its short sides within the vertices' tolerance) is made of them alone:
    // both edges have the same nodes, and the faces either side of it meet there.
    if lenient == Lenient::No && !closed_boundary(&ranges, &fixed, &uvs, &triangles) {
        return Err(fail("triangulation does not follow the boundary"));
    }
    // At a pole the boundary has two copies of one node: a triangle on both copies has two
    // corners at one point and no area (its other two sides are one segment both ways).
    let pole_pair = |i: u32, j: u32| {
        i != j
            && fixed
                .get(i as usize)
                .zip(fixed.get(j as usize))
                .is_some_and(|(p, q)| p == q)
    };
    let mut triangles = triangles;
    triangles
        .retain(|t| !(pole_pair(t[0], t[1]) || pole_pair(t[1], t[2]) || pole_pair(t[2], t[0])));
    // A display fill left with nothing (a sliver below the tolerance whose boundary nodes are
    // few points in space, each twice, its pcurves apart in (u, v) where its edges meet: every
    // Delaunay triangle had two corners on one point): the outer loop fanned from its first node, the
    // triangles with no two corners on one node, counter-clockwise in (u, v). The face is drawn
    // between its own edges' nodes. The mesh path leaves it empty: the fan's triangles have no
    // area, and their sides are no neighbour's.
    if matches!(purpose, Purpose::Display) && triangles.is_empty() {
        triangles = fan(ranges.first().cloned().unwrap_or(0..0), &uvs, &pole_pair);
    }
    let mut all = uvs;
    all.extend(extra);
    // Whatever the layout, refine the curvature of the support while keeping the shared boundary fixed.
    if !planar {
        // Which nodes are poles, asked once per node over both passes.
        let poles = sag::Poles::new(s, reach);
        let limits = sag::RefineLimits {
            points: MAX_REFINE,
            seam_periods: match purpose {
                Purpose::Display => [None; 2],
                Purpose::Mesh(_) => uv::domain(s).period,
            },
        };
        // A face that may have its turned sides halved asks for that before its sag
        // refinement: the refinement keeps the boundary and so cannot mend a turned side, and
        // the plan is thrown away when the face asks (it is planned again with the side's new
        // node). On the reporter's ball screw (#33085) this skipped a refinement of about
        // 160 ms on face 340, and the sides asked for, and so the plan, are the same.
        if *halving == Halving::May {
            let sides = turned_sides_of(s, &fixed, &all, &triangles, least);
            if !sides.is_empty() {
                *halving = Halving::Asked;
                return Ok(Planned::Split(sides, Vec::new()));
            }
        }
        let mut refinement = sag::refine(s, rules, &poles, &fixed, &mut all, &mut triangles, limits);
        if refinement.capped {
            caps.push(crate::Cap::Refine);
        }
        // The mesh path's triangles are the surface's Delaunay ones, shaped in 3D: flips toward
        // the surface's normals, for shading, would undo their shape.
        if matches!(purpose, Purpose::Display) {
            refinement.flip(s, rules, &poles, &all, &mut triangles);
        }
        // Measure finished triangles with their held positions when a bound or a remaining
        // departure involving the shared boundary can leave them outside the tolerance.
        if !caps.is_empty()
            || refinement.boundary_has_residual(s, rules, &poles, &fixed, &all, &triangles)
        {
            let (sag, unmeasured) = sag::worst(s, &poles, &fixed, &all, &triangles);
            stats.over_tolerance.push(crate::OverTolerance {
                face: fi,
                sag,
                unmeasured,
                tol,
                // Of a plan finer in a box, each triangle against the tolerance of its own place.
                within: unmeasured == 0 && (sag <= tol || (rules.focus.is_some() && !sag::any_past(s, rules, &poles, &fixed, &all, &triangles))),
                caps: std::mem::take(&mut caps),
            });
        }
    }
    // A face the mesh path left short of its shape is named with its smallest angle in 3D.
    if let (Some(limits), Purpose::Mesh(shape)) = (unshaped, purpose) {
        let at = |i: u32| {
            fixed.get(i as usize).copied().or_else(|| {
                all.get(i as usize)
                    .and_then(|q| s.derivs(q[0], q[1]).map(crate::vec::k3))
                    .map(|d| d.0)
            })
        };
        let smallest = triangles
            .iter()
            .filter_map(|t| Some(shape::smallest([at(t[0])?, at(t[1])?, at(t[2])?])))
            .fold(f64::INFINITY, f64::min)
            .to_degrees();
        // A curved face meshed to the chord alone asks for no angle (#25950): only a limit it
        // met is reported for it.
        let wanted = if !planar && shape.curved == crate::CurvedFaces::Chord { 0.0 } else { shape.min_angle };
        if !limits.is_empty() || smallest < wanted {
            stats.unshaped.push(crate::Unshaped {
                face: fi,
                smallest_angle: smallest,
                limits,
            });
        }
    }
    // A triangle turned over on a boundary side: the side's chord passes beyond a node
    // inside the face (a strip narrower than the chord's sag, #33085), which no flip mends,
    // since a boundary side has one triangle. The side is halved on its edge, so both faces
    // take the node, as Ruppert refinement splits a side a point encroaches on. Read in the
    // chart the triangles were built in, before the wrap below: a triangle across a closed
    // surface's seam would read turned in wrapped parameters (#34285 review). A flat face of the
    // mesh path has none to mend: its triangles lie in its plane.
    if *halving == Halving::May && !(planar && matches!(purpose, Purpose::Mesh(_))) {
        let sides = turned_sides_of(s, &fixed, &all, &triangles, least);
        if !sides.is_empty() {
            *halving = Halving::Asked;
            return Ok(Planned::Split(sides, Vec::new()));
        }
    }
    // Both evaluators take a closed spline's parameters inside its active interval.
    for q in &mut all {
        *q = s.wrap(*q);
    }
    Ok(Planned::Face(FacePlan {
        face: u32::try_from(fi).unwrap_or(u32::MAX),
        surface: None,
        uv: all,
        fixed: fixed.into_iter().map(kernel::record_vec3).collect(),
        normals: Vec::new(),
        flip: false,
        triangles,
        poles: Vec::new(),
    }))
}

/// A face's (u, v) region and what meshing it needs.
struct Region<'a> {
    s: &'a EvalSurface,
    uvs: &'a [[f64; 2]],
    fixed: &'a [Vec3],
    ranges: &'a [std::ops::Range<usize>],
    rules: &'a size::Rules,
    h: f64,
    speed: [f64; 2],
    division: &'a division::Division<'a>,
}

/// A trimmed face cut into patches (squares round its holes or a butterfly in a round face,
/// joined to the outer loop by motorcycle traces), each meshed on its own (a Coons blend on its
/// best four corners; else the trimmed grid; else Delaunay), all sharing the cuts' nodes. The
/// cut nodes and patch interiors follow the boundary nodes. `None` when the cuts do not make
/// patches.
fn plan_pieces(f: &Region) -> Option<(Vec<[f64; 2]>, Vec<[u32; 3]>)> {
    // The face's global seed: one spacing in every direction, the finest its size rules ask for
    // along either parameter (the median gap between the grid lines they give, in mm). On a
    // cylinder that is the spacing round it, which the cuts along its axis then get too.
    let median_gap = |lines: &[f64], speed: f64| -> f64 {
        let mut gaps: Vec<f64> = lines
            .windows(2)
            .filter_map(|w| Some((w.get(1)? - w.first()?) * speed))
            .filter(|g| *g > 0.0)
            .collect();
        gaps.sort_by(f64::total_cmp);
        gaps.get(gaps.len() / 2).copied().unwrap_or(f64::INFINITY)
    };
    let seed = median_gap(f.division.lines(0), f.speed[0])
        .min(median_gap(f.division.lines(1), f.speed[1]))
        .min(f.h);
    let segments = collar::segments(
        f.uvs,
        f.ranges,
        f.speed,
        seed,
        matches!(f.s, EvalSurface::Plane { .. }),
    )?;
    let s = f.s;
    let fine = |a: [f64; 2], b: [f64; 2]| uv::fine_between(s, f.rules, f.h, a, b);
    // A cut's seeds: spaced from the boundary's own spacing at each end, growing geometrically
    // between them, never wider than the global seed, and split further wherever the surface
    // between two seeds fails the size rules.
    let seeds = |a: [f64; 2], b: [f64; 2], sa: f64, sb: f64| -> Vec<f64> {
        graded(a, b, sa, sb, seed, f.speed, &fine)
    };
    let (cut_uv, pieces) = pieces::cut(f.uvs, f.ranges, &segments, f.speed, &seeds)?;
    let n = f.uvs.len();
    let mut uv_all: Vec<[f64; 2]> = f.uvs.to_vec();
    uv_all.extend_from_slice(&cut_uv);
    let mut pos: Vec<Vec3> = f.fixed.to_vec();
    for q in &cut_uv {
        pos.push(s.derivs(q[0], q[1]).map(crate::vec::k3)?.0);
    }
    let mut extra: Vec<[f64; 2]> = cut_uv;
    let mut tris: Vec<[u32; 3]> = Vec::new();
    for pc in &pieces {
        // The patch's own loops, numbered from zero.
        let mut ids: Vec<u32> = pc.ring.to_vec();
        let mut ranges = vec![std::ops::Range {
            start: 0,
            end: pc.ring.len(),
        }];
        for hole in &pc.holes {
            ranges.push(ids.len()..ids.len() + hole.len());
            ids.extend_from_slice(hole);
        }
        let luv: Vec<[f64; 2]> = ids
            .iter()
            .map(|&k| uv_all.get(k as usize).copied())
            .collect::<Option<_>>()?;
        let lpos: Vec<Vec3> = ids
            .iter()
            .map(|&k| pos.get(k as usize).copied())
            .collect::<Option<_>>()?;
        let mut bbox = [(f64::MAX, f64::MIN); 2];
        for p in &luv {
            for (bb, x) in bbox.iter_mut().zip(p) {
                *bb = (bb.0.min(*x), bb.1.max(*x));
            }
        }
        let clip = |lines: &[f64], (a, b): (f64, f64)| -> Vec<f64> {
            std::iter::once(a)
                .chain(lines.iter().copied().filter(|x| *x > a && *x < b))
                .chain(std::iter::once(b))
                .collect()
        };
        // A patch whose outline changes between boundary and cut at exactly four nodes (a
        // quarter of a ring, a butterfly wing round a hole) takes those as its corners, so each
        // side is all boundary or all cut; any other patch takes the best four of its corners.
        let is_cut = |a: u32, b: u32| -> bool {
            let (a, b) = (a as usize, b as usize);
            a >= n
                || b >= n
                || !f.ranges.iter().any(|r| {
                    r.contains(&a)
                        && r.contains(&b)
                        && (a.abs_diff(b) == 1 || a.abs_diff(b) == r.len() - 1)
                })
        };
        let ring = &pc.ring;
        let switches: Vec<usize> = ring
            .corners()
            .enumerate()
            .filter(|&(_, (&p, &c, &x))| is_cut(p, c) != is_cut(c, x))
            .map(|(k, _)| k)
            .collect();
        // The patch is a rectangle in (u, v) with corners cut by free boundary (Lyon et al. §4;
        // completed virtually in §4.2): its bounding box. A grid needs four real sides, so each
        // corner is the node furthest out towards the box's corner (in the box's own
        // proportions): an uncut corner is the corner itself, and on an arc cutting a corner it
        // is the arc's 45° point, so the arc becomes a rounded corner shared by two sides.
        let completed = || -> Option<[usize; 4]> {
            let m = ring.len();
            let at = |k: usize| luv.get(k).map(|q| [q[0] * f.speed[0], q[1] * f.speed[1]]);
            let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
            for k in 0..m {
                let q = at(k)?;
                for ((lo_d, hi_d), qd) in lo.iter_mut().zip(hi.iter_mut()).zip(q) {
                    *lo_d = lo_d.min(qd);
                    *hi_d = hi_d.max(qd);
                }
            }
            let (w, h) = (hi[0] - lo[0], hi[1] - lo[1]);
            if !(w > 0.0 && h > 0.0) {
                return None;
            }
            let mut pick = [0usize; 4];
            for (slot, dir) in
                pick.iter_mut()
                    .zip([[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]])
            {
                *slot = (0..m).max_by(|&x, &y| {
                    let reach = |k: usize| {
                        at(k).map_or(f64::MIN, |q| {
                            dir[0] * (q[0] - lo[0]) / w + dir[1] * (q[1] - lo[1]) / h
                        })
                    };
                    reach(x).total_cmp(&reach(y))
                })?;
            }
            // Four distinct corners in the loop's (counter-clockwise) order.
            let start = pick[0];
            let rel = pick.map(|k| (k + m - start) % m);
            (rel[0] < rel[1] && rel[1] < rel[2] && rel[2] < rel[3]).then_some(pick)
        };
        let quad = if pc.holes.is_empty() {
            // Every patch is four-sided by construction: its corners are where its outline turns.
            coons::coons(&luv, &lpos, f.speed, grid::MAX_FACE_GRID, f.h, None).or_else(|| {
                match switches[..] {
                    [a, b, c, d] => {
                        coons::coons_at(&luv, &lpos, [a, b, c, d], grid::MAX_FACE_GRID, f.h, None)
                    }
                    _ => None,
                }
                .or_else(|| {
                    completed().and_then(|c| {
                        coons::coons_at(&luv, &lpos, c, grid::MAX_FACE_GRID, f.h, None)
                    })
                })
            })
        } else {
            None
        };
        let local = quad
            .or_else(|| {
                if pc.holes.is_empty() {
                    coons::coons_best(&luv, &lpos, f.speed, grid::MAX_FACE_GRID, f.h)
                } else {
                    None
                }
            })
            .or_else(|| {
                cutgrid::cut_grid(
                    &luv,
                    &ranges,
                    &clip(f.division.lines(0), bbox[0]),
                    &clip(f.division.lines(1), bbox[1]),
                    &[],
                    f.speed,
                )
            })
            .or_else(|| {
                let polys: Vec<&[[f64; 2]]> =
                    ranges.iter().filter_map(|r| luv.get(r.clone())).collect();
                let seeds =
                    cdt::lattice(bbox, [f.h / f.speed[0], f.h / f.speed[1]], &polys, f.speed);
                let eval = |u: f64, v: f64| {
                    s.derivs(u, v).map(crate::vec::k3)
                        .map(|(p, su, sv)| (p, su.cross(sv).normalized()))
                };
                let sag = cdt::Sag {
                    eval: &eval,
                    tol: f.rules.tol,
                    h: f.h,
                    turn: f.rules.turn,
                    scale: f.speed,
                    strays: None,
                    focus: f.rules.focus,
                };
                cdt::triangulate(
                    &luv,
                    &ranges,
                    cdt::Fill {
                        seeds: &seeds,
                        refine: Some((sag, MAX_REFINE)),
                        shape: true,
                        lenient: false,
                        flat: None,
                    },
                )
            })?;
        let (lextra, ltris) = local;
        let base = u32::try_from(n + extra.len()).ok()?;
        let m = ids.len();
        for t in ltris {
            let map = |i: u32| -> Option<u32> {
                let i = i as usize;
                if i < m {
                    ids.get(i).copied()
                } else {
                    base.checked_add(u32::try_from(i - m).ok()?)
                }
            };
            tris.push([map(t[0])?, map(t[1])?, map(t[2])?]);
        }
        extra.extend(lextra);
    }
    Some((extra, tris))
}

/// Seeds on the segment `a`–`b` in (u, v) (fractions strictly between 0 and 1): node spacing
/// `sa` at `a` and `sb` at `b` (in the metric `speed`, each at most `h`), growing geometrically
/// between them (sizes `sa · q^k` summing to the length), then each interval split in half while
/// `fine` fails between its ends.
fn graded(a: [f64; 2], b: [f64; 2], sa: f64, sb: f64, h: f64, speed: [f64; 2], fine: &dyn Fn([f64; 2], [f64; 2]) -> bool) -> Vec<f64> {
    let len = det::hypot((b[0] - a[0]) * speed[0], (b[1] - a[1]) * speed[1]);
    let cap = |x: f64| {
        if x.is_finite() && x > 0.0 {
            x.min(if h > 0.0 { h } else { f64::INFINITY })
        } else if h > 0.0 {
            h
        } else {
            len
        }
    };
    let (sa, sb) = (cap(sa), cap(sb));
    let mut cuts: Vec<f64> = Vec::new();
    if len.is_finite() && len > sa.max(sb) && sa > 0.0 && sb > 0.0 {
        let q = (len - sa) / (len - sb);
        let sizes: Vec<f64> = if (q - 1.0).abs() < 1e-3 || !(q > 0.0) || !q.is_finite() {
            // Even spacing at the mean of the two.
            let k = (len / (0.5 * (sa + sb))).round().clamp(1.0, 4096.0) as usize;
            vec![len / k as f64; k]
        } else {
            let k = (1.0 + det::ln(sb / sa) / det::ln(q)).round().clamp(1.0, 4096.0) as usize;
            let raw: Vec<f64> = (0..k).map(|j| sa * det::powi(q, j as i32)).collect();
            let total: f64 = raw.iter().sum();
            raw.into_iter().map(|x| x * len / total).collect()
        };
        let mut at = 0.0;
        for s in sizes.iter().take(sizes.len().saturating_sub(1)) {
            at += s;
            cuts.push(at / len);
        }
    }
    // The size rules between seeds (sag, facet angle).
    let point = |t: f64| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
    let mut all: Vec<f64> = std::iter::once(0.0)
        .chain(cuts)
        .chain(std::iter::once(1.0))
        .collect();
    for _ in 0..12 {
        let mut next = Vec::with_capacity(all.len() * 2);
        let mut split = false;
        for w in all.windows(2) {
            let (Some(&x), Some(&y)) = (w.first(), w.get(1)) else {
                continue;
            };
            next.push(x);
            if !fine(point(x), point(y)) {
                next.push(0.5 * (x + y));
                split = true;
            }
        }
        next.push(1.0);
        all = next;
        if !split || all.len() > 4096 {
            break;
        }
    }
    all.into_iter().filter(|t| *t > 0.0 && *t < 1.0).collect()
}

/// Every boundary segment (consecutive nodes of a loop) is the side of one triangle — two for
/// an interior slit where the face lies on both sides, or none where an exterior slit or seam
/// runs outside the face — and every interior triangle side is shared by two triangles: the face
/// covers its boundary with nothing missing or doubled, so it meets its neighbours exactly. Some
/// boundary nodes are one vertex, a side ending on any of them the same side: pole copies of one
/// node (consecutive in a loop, at one point, the segment between them of no length), and nodes at
/// the very same (u, v), which the triangulation takes as one point: two loops touching at a vertex
/// they share (a ring standing on a perforated plate, tangent to the holes beside it). A seam's two
/// uses are at one point in space but a period apart in (u, v), and stay two.
fn closed_boundary(
    ranges: &[std::ops::Range<usize>],
    fixed: &[Vec3],
    uvs: &[[f64; 2]],
    triangles: &[[u32; 3]],
) -> bool {
    let mut one: Vec<u32> = (0..fixed.len() as u32).collect();
    let root = |one: &[u32], mut i: u32| {
        while let Some(&j) = one.get(i as usize).filter(|j| **j != i) {
            i = j;
        }
        i
    };
    let segment = |r: &std::ops::Range<usize>, k: usize| {
        ((r.start + k) as u32, (r.start + (k + 1) % r.len()) as u32)
    };
    let join = |one: &mut [u32], a: u32, b: u32| {
        let (ra, rb) = (root(one, a), root(one, b));
        if let Some(x) = one.get_mut(rb.max(ra) as usize) {
            *x = ra.min(rb);
        }
    };
    for r in ranges {
        for k in 0..r.len() {
            let (a, b) = segment(r, k);
            if fixed
                .get(a as usize)
                .zip(fixed.get(b as usize))
                .is_some_and(|(p, q)| p == q)
            {
                join(&mut one, a, b);
            }
        }
    }
    // By value: −0.0 and 0.0 are one point.
    let key = |q: &[f64; 2]| [(q[0] + 0.0).to_bits(), (q[1] + 0.0).to_bits()];
    let mut first: crate::hash::BitsMap<[u64; 2], u32> = crate::hash::BitsMap::default();
    for (i, q) in uvs.iter().enumerate().take(fixed.len()) {
        let i = i as u32;
        let f = *first.entry(key(q)).or_insert(i);
        if f != i {
            join(&mut one, f, i);
        }
    }
    let side = |a: u32, b: u32| {
        let (ra, rb) = (root(&one, a), root(&one, b));
        (ra != rb).then_some((ra < rb, (ra.min(rb), ra.max(rb))))
    };
    let mut sides: crate::hash::BitsMap<(u32, u32), u32> = crate::hash::BitsMap::with_capacity_and_hasher(triangles.len() * 2, std::hash::BuildHasherDefault::default());
    for t in triangles {
        // On two copies of one vertex, its other two sides are one side both ways: it bounds nothing.
        if (0..3).map(|e| rot3(*t, e)).any(|[a, b, _]| side(a, b).is_none()) {
            continue;
        }
        for [a, b, _] in (0..3).map(|e| rot3(*t, e)) {
            if let Some((_, k)) = side(a, b) {
                *sides.entry(k).or_default() += 1;
            }
        }
    }
    // Count traversals in each direction along every canonical boundary side along with the nodes
    // of the first run: a single run needs one triangle, while a balanced opposing pair needs
    // either two triangles (an interior slit inside the face) or zero when its midpoint lies
    // outside the face loops. Every non-boundary triangle side must be shared by two triangles.
    let mut runs: HashMap<(u32, u32), (u32, u32, (u32, u32))> = HashMap::new();
    for r in ranges {
        for k in 0..r.len() {
            let (a, b) = segment(r, k);
            if let Some((forward, k)) = side(a, b) {
                let entry = runs.entry(k).or_insert((0, 0, (a, b)));
                if forward {
                    entry.0 += 1;
                } else {
                    entry.1 += 1;
                }
            }
        }
    }
    // Whether the middle of side `key`, from node `a` to `b`, is outside the loops (even-odd over
    // the other sides).
    let outside = |key: (u32, u32), (a, b): (u32, u32)| {
        let (Some(a), Some(b)) = (uvs.get(a as usize), uvs.get(b as usize)) else {
            return false;
        };
        let (x, y) = (0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1]));
        if !(x.is_finite() && y.is_finite()) {
            return false;
        }
        let crossed = ranges
            .iter()
            .flat_map(|r| (0..r.len()).map(|k| segment(r, k)))
            .filter(|&(a, b)| side(a, b).map(|(_, k)| k) != Some(key))
            .filter_map(|(a, b)| Some((uvs.get(a as usize)?, uvs.get(b as usize)?)))
            .filter(|(a, b)| {
                (a[1] > y) != (b[1] > y) && x < a[0] + (y - a[1]) * (b[0] - a[0]) / (b[1] - a[1])
            })
            .count();
        crossed % 2 == 0
    };
    runs.iter().all(|(k, &(fwd, bwd, ends))| match sides.get(k) {
        Some(&t) => {
            if fwd + bwd == 1 {
                t == 1
            } else {
                fwd == bwd && t == fwd + bwd
            }
        }
        None => fwd == bwd && outside(*k, ends),
    }) && sides
        .iter()
        .all(|(k, &m)| runs.contains_key(k) || m == 2)
}

#[cfg(test)]
mod mesh_tests;
#[cfg(test)]
mod tests;
