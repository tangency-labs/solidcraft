//! A damaged triangle mesh (an STL or 3MF from elsewhere) made the closed boundary of a solid,
//! keeping its shape.
//!
//! Meshes from other programs often fail to bound a solid in small ways: corners that should be
//! one lie a hair apart, a facet is there twice or is missing, a face meets its neighbour part
//! way along an edge, some facets look inwards, a hole was never closed, or a few loose facets
//! float beside the part. [`repair`] puts these right, trying the smallest change first and
//! going on only while the mesh is still open:
//!
//! 1. Corners within a micrometre ([`SAME_CORNER`]) become one, and a facet given twice is
//!    there once; a facet given once each way (a fin of no thickness) goes. Open corners are
//!    not pulled together over larger gaps: on a fine mesh that zips the wrong corners together
//!    and makes edges of three or four facets. A crack is closed by step 4 instead, with facets
//!    over the corners it has. An open edge with an open corner of another face on it (to a
//!    micrometre, between its ends) is split there, so faces that meet part way along an edge
//!    share whole edges (a T-junction, common in exports from CAD).
//! 2. Each sheet is turned one way ([`difference::orient`]), so a hole's rim runs one way: a
//!    closed one out, another the way most of its facets were given.
//! 3. An edge that more than two facets share (a fin, a flap, a wall inside the part) keeps the
//!    two that best continue each other: one each way along it, held to the rest by the most
//!    ordinary edges, bending least. The others go, and the holes they leave are filled next
//!    (cutting and stitching, A. Guéziec, G. Taubin, F. Lazarus, B. Horn, "Cutting and
//!    Stitching: Converting Sets of Polygons to Manifold Surfaces", IEEE TVCG 2001). An edge
//!    along which solids only touch has nothing to take off: where they share it, it keeps all
//!    its facets, and the mesh is not closed ([`touching_edges`]). Where they lie a hair apart,
//!    step 1 would make them share it, so all but one of them are kept as they were given
//!    ([`made_to_touch`]). Round ones that share a line, nearly flat there, are parted or joined
//!    as at any other edge, and a speck on an edge of a solid is debris, where that cuts a
//!    hundredth of a solid or less off it ([`MOST_CUT`]).
//! 4. Each hole, a loop of edges that only one facet has, is filled with new facets over the
//!    rim's own corners. A loop of up to [`MOST_OPTIMAL`] edges gets the triangulation of least
//!    bending: the one whose largest angle against its neighbours (the facets round the hole,
//!    and its own) is least, and of those the one of least area (P. Liepa, "Filling Holes in
//!    Meshes", SGP 2003). A larger loop is filled ear by ear, the sharpest corner first.
//! 5. What is still open and small beside the rest (under [`DEBRIS_SHARE`] of the area) is
//!    loose debris and goes.
//! 6. Slivers, facets thinner than [`SLIVER`] (a tenth of a micrometre), go: a solid built
//!    over them fails its checks, as their plane is lost in rounding. A cap (a corner all but
//!    on the opposite edge) goes with the facet across its long edge, whose quadrilateral is
//!    split again at that corner; a needle (two corners within [`FOLD_MOVE`]) has its short
//!    edge collapsed where every edge keeps two facets. No change turns a facet over or leaves a
//!    new sliver. Where the surface folds back on itself in one plane (a facet facing against a
//!    flat neighbour), the flat patch round the fold is laid again over its rim; it is flat, so
//!    its shape stays.
//! 7. Each closed shell is turned by where it lies ([`by_nesting`]): a shell inside no other
//!    looks out of its material. A shell inside others that most of its given facets show
//!    looking out stays so, as a solid given inside another stays a solid. Any other shell (given
//!    looking in, or with no vote, or a tie) is a cavity where it lies in material (the shells
//!    round it, each looking out counted one and each looking in minus one, wind above 0) and
//!    a solid where it lies in space (outside all, or in a void), so a cavity's facets look out
//!    of the material round it into the void. One whose place cannot be told keeps the way it
//!    was given; [`by_nesting`] has the details. When the repaired mesh
//!    stays open, its shells cannot be told inside from outside, so the closed pieces held
//!    whole ([`keep_whole`]) are turned among themselves alone: a held piece is turned as if
//!    no shell of the open rest lay round it.
//!
//! Where the surface still folds over itself after steps 1 to 6, its corners crowd within a few
//! micrometres with facets overlapping (a common rounding fault of exports); those corners
//! within [`FOLD_MOVE`] of each other are made one, and steps 1 to 6 run again, up to
//! [`MOST_PASSES`] times in all.
//!
//! So no triangle uses a corner farther than [`FOLD_MOVE`] (ten micrometres, below what a
//! printer or a mill resolves) from its own, over the weld, collapses, merges and passes
//! together, and only where corners were crowded; nothing
//! is smoothed or remeshed,
//! and new facets lie only where the mesh had no surface. Facets that cross each other are not
//! separated.
//!
//! Deviations: no upstream counterpart. No recursion.

use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap};

use super::boundary::coincident_vertices;
use super::difference;
use super::mesh::{weld_mapped, Mesh, Refusal};
use super::winding;
use crate::math::{det, Vec3};
use crate::mesh_reduce::volume::solid_angle_terms;
use cad_geom::disjoint::root;

type V3 = [f64; 3];
type Tri = [u32; 3];

/// Most triangles a mesh to repair may have.
pub const MOST_TRIANGLES: usize = 1_000_000;
/// Most edges of a hole filled with the triangulation of least bending, whose work grows with
/// the cube of the count; a larger hole is filled ear by ear.
pub const MOST_OPTIMAL: usize = 300;
/// Most steps all the optimal fills of one repair may take together.
const MOST_FILL_WORK: u64 = 600_000_000;
/// Units of that work a facet made by splitting an edge at a corner costs, for its time and its
/// memory: about 2,000,000 such facets are the limit.
const SPLIT_PIECE_WORK: u64 = 300;
/// Units of that work each facet round a needle costs when the needle is weighed.
const NEEDLE_FACET_WORK: u64 = 8;
/// Units of that work each facet of a fold costs for each facet laid in its place, with which it
/// is recorded.
const FOLD_RECORD_WORK: u64 = 8;
/// Rounds every mesh may take to hold out closed pieces, see [`Effort`].
const MOST_HELD_ROUNDS: usize = 20;

/// How much work a repair may do.
#[derive(Clone, Copy, Debug)]
struct Effort {
    /// Work of [`MOST_FILL_WORK`] counted as done before it starts.
    spent: u64,
    /// Most facets its rounds may go through together past the first [`MOST_HELD_ROUNDS`], each
    /// round over all the facets but the closed pieces held out so far.
    round_facets: usize,
}

impl Effort {
    /// The repair itself.
    const WHOLE: Self = Self {
        spent: 0,
        round_facets: 20_000_000,
    };
    /// Asked only whether the repair would close a mesh ([`closes`]): a thirtieth.
    const ASKED: Self = Self {
        spent: MOST_FILL_WORK - MOST_FILL_WORK / 30,
        round_facets: 700_000,
    };
}

/// An edge-connected piece still open after the holes are filled is loose debris when its area
/// is less than this share of the whole mesh's.
pub const DEBRIS_SHARE: f64 = 0.01;
/// Corners nearer than this (mm) are one corner: a micrometre, far below what a printer or a
/// mill resolves, and above the rounding of single-precision coordinates (what STL holds) a
/// metre from the origin.
pub const SAME_CORNER: f64 = 1e-3;
/// Largest coordinate (mm) a mesh may have.
const FARTHEST: f64 = 1e9;

/// Why a mesh was not repaired.
#[derive(thiserror::Error, Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepairError {
    /// A corner that is not finite or is too far out, a triangle naming a corner the mesh
    /// does not have, or no triangles.
    #[error("the mesh has corners that are not finite, triangles that name missing corners, or no triangles")]
    Invalid,
    /// More triangles than [`MOST_TRIANGLES`]; more work than the repair's work limit in the
    /// stages that share it (splitting edges at corners, pairing the facets of crowded edges,
    /// filling holes, weighing needles, turning closed shells by the shells they lie inside);
    /// more rounds to hold out closed pieces too small for the repair than its [`Effort`]
    /// allows; more points than a
    /// facet's index holds; or memory a buffer could not reserve.
    #[error("the mesh is too large to repair")]
    Limit,
    /// The caller cancelled the repair.
    #[error("the repair was cancelled")]
    Cancelled,
}

/// What a repair did, and what it could not put right.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RepairReport {
    /// Triangles of the mesh given.
    pub triangles_before: usize,
    /// Triangles of the repaired mesh.
    pub triangles_after: usize,
    /// Facets given more than once taken out in step 1: of copies that look the same way one
    /// stays, and a copy looking each way (a fin of no thickness) both go.
    pub facets_doubled: usize,
    /// Open edges split in step 1 at a corner of another face that lies on them.
    pub edges_split: usize,
    /// Facets taken off edges of more than two facets in step 3.
    pub facets_unhooked: usize,
    /// Holes filled in step 4 (holes of one facet that step 1 closes are not counted).
    pub holes_filled: usize,
    /// Triangles those fills added.
    pub triangles_added: usize,
    /// Loose open pieces taken out.
    pub pieces_removed: usize,
    /// Triangles of the mesh taken out: doubled, unhooked, of loose pieces, slivers, and those a
    /// collapse, a merge or a fold laid flat leaves without area or room. Triangles split in two
    /// are not counted, nor fills undone before they were kept.
    pub triangles_removed: usize,
    /// Slivers (facets thinner than [`SLIVER`]) taken out in step 6.
    pub slivers_removed: usize,
    /// Places where the surface folded back on itself in one plane, laid flat in step 6.
    pub folds_laid_flat: usize,
    /// Corners within [`FOLD_MOVE`] of each other merged where the surface still folded over
    /// itself after a pass, before the next pass.
    pub corners_merged: usize,
    /// Edges that still have one triangle: 0 when the repaired mesh is closed.
    pub open_edges: usize,
    /// Edges that still have more than two triangles.
    pub crowded_edges: usize,
    /// Holes left open as the rim of a part flat to within the rounding of its coordinates,
    /// which filling would give a back of the same shape. Whether such a part encloses anything
    /// cannot be told from its coordinates, so it is kept, open (not taken out as debris), and
    /// the repair says so rather than closing it. A rim whose fill would only lay facets on the
    /// mesh's own is a sheet for certain: it is left open, and loose, it goes as debris.
    pub sheets_left_open: usize,
    /// The input can be separated into consistently wound, edge-closed shells that share edges.
    /// Only reported after an unsuccessful repair; no shell separation was attempted.
    pub shells_sharing_edges: bool,
    /// The input is one closed, consistently wound surface that touches itself along this many
    /// edges (each of four facets, two running either way), and not shells sharing them: the
    /// repair cannot close it, as no two facets of such an edge go together more than the others.
    /// Only reported after an unsuccessful repair.
    pub pinched_edges: usize,
    /// The ends of the first edge the surface touches itself along ([`Self::pinched_edges`]),
    /// the lower corner (by x, then y, then z) first, of the edge whose lower corner is lowest.
    pub first_pinched_edge: Option<[V3; 2]>,
}

impl RepairReport {
    /// Whether the repaired mesh is closed: every edge has two triangles.
    pub fn closed(&self) -> bool {
        self.open_edges == 0 && self.crowded_edges == 0
    }
}

/// A repaired mesh and what the repair did.
#[derive(Clone, Debug)]
pub struct Repaired {
    /// The mesh, closed and facing out when [`RepairReport::closed`].
    pub mesh: Mesh,
    /// What was done.
    pub report: RepairReport,
}

/// `triangles` over `positions` (mm) repaired as the module says. A mesh that cannot be closed
/// comes back as far as it got, with the edges still open or crowded counted in the report.
/// `cancelled` is asked between steps and between holes.
///
/// # Errors
/// [`RepairError::Invalid`] for malformed input, [`RepairError::Limit`] past the work limits,
/// [`RepairError::Cancelled`] when `cancelled` says so.
pub fn repair(
    positions: &[V3],
    triangles: &[Tri],
    cancelled: &dyn Fn() -> bool,
) -> Result<Repaired, RepairError> {
    repair_within(positions, triangles, Effort::WHOLE, cancelled)
}

/// Whether [`repair`] would close `triangles` over `positions`, asked with a thirtieth of its work
/// limit: `None` where that is not enough to tell.
///
/// # Errors
/// [`RepairError::Invalid`] and [`RepairError::Cancelled`], as [`repair`].
pub fn closes(
    positions: &[V3],
    triangles: &[Tri],
    cancelled: &dyn Fn() -> bool,
) -> Result<Option<bool>, RepairError> {
    match repair_within(positions, triangles, Effort::ASKED, cancelled) {
        Ok(repaired) => Ok(Some(repaired.report.closed())),
        Err(RepairError::Limit) => Ok(None),
        Err(other) => Err(other),
    }
}

/// [`repair`] with the work `effort` allows.
fn repair_within(
    positions: &[V3],
    triangles: &[Tri],
    effort: Effort,
    cancelled: &dyn Fn() -> bool,
) -> Result<Repaired, RepairError> {
    if triangles.len() > MOST_TRIANGLES {
        return Err(RepairError::Limit);
    }
    if triangles.is_empty()
        || !positions
            .iter()
            .flatten()
            .all(|c| c.is_finite() && c.abs() < FARTHEST)
    {
        return Err(RepairError::Invalid);
    }
    if triangles
        .iter()
        .flatten()
        .any(|i| *i as usize >= positions.len())
    {
        return Err(RepairError::Invalid);
    }
    // A closed piece that the repair would erase (a needle whose corners the weld or a merge
    // makes one, its facets then given twice and dropped), or join to another it only touches,
    // is kept as it was given, beside the rest repaired without it. Each round holds out at
    // least one more piece.
    let mut rest: Vec<usize> = (0..triangles.len()).collect();
    let mut held: Vec<usize> = Vec::new();
    let (mut rounds, mut gone_through) = (0usize, 0usize);
    let repaired = loop {
        rounds += 1;
        gone_through = gone_through.saturating_add(rest.len());
        if rounds > MOST_HELD_ROUNDS && gone_through > effort.round_facets {
            return Err(RepairError::Limit);
        }
        let given: Vec<Tri> = rest
            .iter()
            .filter_map(|i| triangles.get(*i).copied())
            .collect();
        if given.is_empty() {
            break None;
        }
        // Once a piece is held out, the rest is welded over its own points only: a point of a
        // held piece must not draw a corner of the rest onto it, or the two would share an edge
        // when the held piece is put back.
        let (points, given) = if held.is_empty() {
            (None, given)
        } else {
            let (points, given) = own_points(positions, &given)?;
            (Some(points), given)
        };
        let points = points.as_deref().unwrap_or(positions);
        match attempt(points, &given, effort.spent, cancelled)? {
            Attempt::Done(repaired, given) => break Some((*repaired, *given)),
            Attempt::Lost(lost) => {
                let mut out = vec![false; rest.len()];
                for i in lost {
                    if let Some(slot) = out.get_mut(i) {
                        *slot = true;
                    }
                }
                let mut kept = Vec::new();
                for (i, gone) in rest.into_iter().zip(out) {
                    if gone {
                        held.push(i);
                    } else {
                        kept.push(i);
                    }
                }
                rest = kept;
            }
        }
    };
    let Some((mut repaired, given)) = repaired else {
        // Every piece would be erased: the mesh is kept as given.
        return keep_whole(positions, triangles, &held, None, cancelled);
    };
    if !held.is_empty() {
        repaired.report.triangles_before = triangles.len();
        repaired = keep_whole(
            positions,
            triangles,
            &held,
            Some((repaired, given)),
            cancelled,
        )?;
    }
    if !repaired.report.closed()
        && (repaired.report.facets_unhooked > 0 || repaired.report.crowded_edges > 0)
    {
        repaired.report.shells_sharing_edges =
            shells_sharing_edges(positions, triangles, cancelled)?;
        if !repaired.report.shells_sharing_edges {
            if let Some((count, first)) = pinched_edges(positions, triangles, cancelled)? {
                repaired.report.pinched_edges = count;
                repaired.report.first_pinched_edge = Some(first);
            }
        }
    }
    Ok(repaired)
}

/// The closed pieces of `triangles` at `held` put back as they were given (points with the very
/// same coordinates made one) beside `repaired`, and the whole counted and turned out again.
fn keep_whole(
    positions: &[V3],
    triangles: &[Tri],
    held: &[usize],
    repaired: Option<(Repaired, Given)>,
    cancelled: &dyn Fn() -> bool,
) -> Result<Repaired, RepairError> {
    let same = same_points(positions)?;
    let (
        Repaired {
            mut mesh,
            mut report,
        },
        mut given,
    ) = repaired.unwrap_or_else(|| {
        (
            Repaired {
                mesh: Mesh {
                    positions: Vec::new(),
                    triangles: Vec::new(),
                },
                report: RepairReport {
                    triangles_before: triangles.len(),
                    ..RepairReport::default()
                },
            },
            Given {
                facets: Vec::new(),
                splits: Vec::new(),
            },
        )
    });
    // The held pieces over corners of their own, after the repaired mesh's.
    let mut at: HashMap<u32, u32> = HashMap::new();
    let mut held_points: Vec<V3> = Vec::new();
    let mut held_tris: Vec<Tri> = Vec::new();
    let base = mesh.positions.len();
    for t in held.iter().filter_map(|i| triangles.get(*i)) {
        let mut out = [0; 3];
        for (slot, corner) in out.iter_mut().zip(t) {
            let corner = same.get(*corner as usize).copied().unwrap_or(*corner);
            *slot = if let Some(id) = at.get(&corner) {
                *id
            } else {
                let id = u32::try_from(base + held_points.len()).map_err(|_| RepairError::Limit)?;
                let point = positions.get(corner as usize).ok_or(RepairError::Invalid)?;
                held_points.push(*point);
                at.insert(corner, id);
                id
            };
        }
        held_tris.push(out);
    }
    // The whole, the repaired mesh and the held pieces together, is turned once more by where
    // each shell lies ([`by_nesting`]), with the way each facet was given: a shell inside no
    // other looks out, one inside another given looking out stays so, and any other is a cavity
    // in material and a solid in space (a void included). So a held piece given as a cavity in
    // material stays one, beside the repaired mesh or inside another held piece; one given
    // inside out in a void is a solid; a shell of
    // the repaired mesh inside a held piece, not given looking out, is a cavity of it where
    // that is material (one given looking out stays a solid); and an outer shell
    // given inside out is turned whatever its cavities.
    // When the rest stays open, the held pieces (closed) are turned among themselves alone.
    let held_given = held_tris.clone();
    given.facets.extend(held_tris.iter().copied());
    let start = mesh.triangles.len();
    mesh.positions.extend(held_points);
    mesh.triangles.extend(held_tris);
    // Turning facets leaves each edge and how many facets use it as it was: the uses read here
    // are the report's too.
    let uses = edge_uses(&mesh.triangles);
    if uses.values().all(|n| *n == 2) {
        by_nesting(
            &mesh.positions,
            &mut mesh.triangles,
            &given.facets,
            &given.splits,
            cancelled,
        )?;
    } else if let Some(held) = mesh.triangles.get_mut(start..) {
        by_nesting(&mesh.positions, held, &held_given, &[], cancelled)?;
    }
    // The report of the mesh as it comes back.
    report.open_edges = uses.values().filter(|n| **n == 1).count();
    report.crowded_edges = uses.values().filter(|n| **n > 2).count();
    report.triangles_after = mesh.triangles.len();
    Ok(Repaired { mesh, report })
}

/// `triangles` over only the points of `positions` they name, in the order first named.
fn own_points(positions: &[V3], triangles: &[Tri]) -> Result<(Vec<V3>, Vec<Tri>), RepairError> {
    let mut at: HashMap<u32, u32> = HashMap::new();
    let mut points = Vec::new();
    let mut tris = Vec::new();
    for t in triangles {
        let mut out = [0; 3];
        for (slot, corner) in out.iter_mut().zip(t) {
            *slot = if let Some(id) = at.get(corner) {
                *id
            } else {
                let id = u32::try_from(points.len()).map_err(|_| RepairError::Limit)?;
                points.push(
                    *positions
                        .get(*corner as usize)
                        .ok_or(RepairError::Invalid)?,
                );
                at.insert(*corner, id);
                id
            };
        }
        tris.push(out);
    }
    Ok((points, tris))
}

/// Each point named by the first point with the very same coordinates (0 and -0 alike).
fn same_points(positions: &[V3]) -> Result<Vec<u32>, RepairError> {
    let mut first: HashMap<[u64; 3], u32> = HashMap::new();
    let mut out = Vec::new();
    out.try_reserve_exact(positions.len())
        .map_err(|_| RepairError::Limit)?;
    for (i, p) in positions.iter().enumerate() {
        let i = u32::try_from(i).map_err(|_| RepairError::Limit)?;
        out.push(*first.entry(p.map(|c| (c + 0.0).to_bits())).or_insert(i));
    }
    Ok(out)
}

/// Each facet the passes split, beside a piece it gave, both running the same way round.
type Splits = Vec<(Tri, Tri)>;

/// The facets as given, over the welded corners, with what the passes made of them: each facet
/// they split beside a piece it gave, and each facet a collapse or a merge moved beside the
/// facet it became, over the corners as they were then. [`by_nesting`] follows each given facet
/// through these to the facets of the repaired mesh, to count the way it ran.
struct Given {
    facets: Vec<Tri>,
    splits: Splits,
}

/// What one round of the repair comes to.
enum Attempt {
    /// The mesh repaired, and its facets as given with what the passes made of them.
    Done(Box<Repaired>, Box<Given>),
    /// The triangles (by index into those given) of closed pieces the repair would erase, or
    /// join to another they only touch.
    Lost(Vec<usize>),
}

/// One round of [`repair`] over `triangles`, already checked, `spent` of its work limit gone.
fn attempt(
    positions: &[V3],
    triangles: &[Tri],
    spent: u64,
    cancelled: &dyn Fn() -> bool,
) -> Result<Attempt, RepairError> {
    let stop = || {
        if cancelled() {
            Err(RepairError::Cancelled)
        } else {
            Ok(())
        }
    };
    let mut report = RepairReport {
        triangles_before: triangles.len(),
        ..RepairReport::default()
    };
    // The pieces closed as given, points with the very same coordinates made one: a file of
    // separate facets (an STL) is already closed this way where it bounds a solid.
    let same = same_points(positions)?;
    let exact: Vec<Tri> = triangles
        .iter()
        .map(|t| t.map(|c| same.get(c as usize).copied().unwrap_or(c)))
        .collect();
    let given = closed_pieces(positions, &exact);
    // The same facets each piece turned one way, for the volume it encloses: a facet given
    // the wrong way round would take away what it should add.
    let mut oriented = exact.clone();
    if difference::orient(positions, &mut oriented).is_err() {
        oriented.clone_from(&exact);
    }

    // 1. Corners a hair apart made one, and facets given twice put right; nothing else moves.
    stop()?;
    let ((points, mut tris), became) =
        weld_mapped(positions, triangles, SAME_CORNER).map_err(|why| weld_refused(&why))?;
    // A piece closed as given that the weld takes out whole (a needle shorter than
    // [`SAME_CORNER`]: the weld drops two of its facets and the other two are then the same
    // facet each way, both dropped) is held out and the rest repaired again.
    let to = |c: u32| became.get(c as usize).copied().unwrap_or(c);
    let mut lost = lost_to_map(positions, &points, &exact, &oriented, &given.members, &to);
    // So is one the weld makes touch along an edge.
    lost.extend(made_to_touch(
        positions,
        &points,
        &exact,
        &given.members,
        &edge_uses(&tris),
        &to,
    ));
    if !lost.is_empty() {
        let mut out: Vec<usize> = lost
            .iter()
            .filter_map(|p| given.members.get(*p))
            .flatten()
            .copied()
            .collect();
        out.sort_unstable();
        return Ok(Attempt::Lost(out));
    }
    // The facets as given, over the welded corners: step 7 keeps the way a nested shell was
    // given, whatever the passes split, merge or drop.
    let given_turn = tris.clone();
    // A facet two of whose corners the weld made one is gone.
    report.triangles_removed += triangles.len().saturating_sub(tris.len());
    // The work of all passes together, and how far each corner's triangles have been taken from
    // it, over all passes (see [`FOLD_MOVE`]).
    let mut work = spent;
    // The weld's own move counts too: each corner starts as far as the farthest point a facet
    // names that was welded to it (a point no facet names moves no facet).
    let mut reach = vec![0.0; points.len()];
    for given in triangles.iter().flatten().map(|c| *c as usize) {
        let (Some(at), Some(to)) = (positions.get(given), became.get(given)) else {
            continue;
        };
        if let (Some(p), Some(slot)) = (points.get(*to as usize), reach.get_mut(*to as usize)) {
            *slot = f64::max(*slot, dot(sub(*at, *p), sub(*at, *p)).sqrt());
        }
    }
    // Each facet the passes split and the pieces it gave (see [`split_at_corners`]), and each
    // facet a collapse or a merge moved and the facet it became: the facets as given are
    // followed through these to step 7.
    let mut pieces: Vec<(Tri, Tri)> = Vec::new();
    let mut left = one_pass(
        &points,
        &mut tris,
        &mut report,
        &mut work,
        &mut reach,
        &mut pieces,
        &stop,
    )?;
    // Where the surface still folds over itself in one plane, its corners crowd within a few
    // micrometres; those near each other are made one, and the mesh goes through a pass again,
    // which puts right what the merge leaves (facets given twice, edges of more than two).
    for _ in 1..MOST_PASSES {
        // A part left open as flat to within rounding, or solids left touching along an edge, are
        // kept as the pass left them (see `one_pass`): no later pass may take them out.
        if left != Left::Done {
            break;
        }
        let (tris_before, report_before, pieces_before) =
            (tris.clone(), report.clone(), pieces.len());
        let merged = merge_crowded_folds(
            &points,
            &mut tris,
            &mut reach,
            &mut report.triangles_removed,
        );
        if merged.is_empty() {
            break;
        }
        // A merge that takes out a piece that was closed (two corners of a needle made one,
        // leaving a facet twice, both copies dropped) erases a solid: it is undone. Each closed
        // piece is followed by its own facets, so no other piece can make up for it.
        let closed_before = closed_pieces(&points, &tris_before);
        let to = |c: u32| merged.get(&c).copied().unwrap_or(c);
        if !lost_to_map(
            &points,
            &points,
            &tris_before,
            &tris_before,
            &closed_before.members,
            &to,
        )
        .is_empty()
        {
            (tris, report) = (tris_before, report_before);
            break;
        }
        report.corners_merged += merged.len();
        // Each facet the merge moved, recorded as it became (as a collapse's are).
        for t in &tris_before {
            let moved = t.map(to);
            let [a, b, c] = moved;
            if moved != *t && a != b && b != c && c != a {
                pieces.push((*t, moved));
            }
        }
        match one_pass(
            &points,
            &mut tris,
            &mut report,
            &mut work,
            &mut reach,
            &mut pieces,
            &stop,
        ) {
            // The whole mesh was one fold (a solid of next to no thickness): merging its corners
            // leaves nothing, so the merge is undone and the mesh kept as the last pass left it.
            // So it is where the merge made parts touch along an edge that did not before.
            Ok(Left::Touching) | Err(RepairError::Invalid) => {
                (tris, report) = (tris_before, report_before);
                pieces.truncate(pieces_before);
                break;
            }
            Ok(after) => left = after,
            Err(other) => return Err(other),
        }
    }

    // 7. Every shell facing out.
    stop()?;
    let uses = edge_uses(&tris);
    report.open_edges = uses.values().filter(|n| **n == 1).count();
    report.crowded_edges = uses.values().filter(|n| **n > 2).count();
    // The facets as given are followed through the splits and moves as they were made (a facet
    // the passes folded away may have a piece left).
    let given = Given {
        facets: given_turn,
        splits: pieces,
    };
    if report.closed() {
        by_nesting(&points, &mut tris, &given.facets, &given.splits, cancelled)?;
    }
    let mesh = Mesh {
        positions: points,
        triangles: tris,
    };
    report.triangles_after = mesh.triangles.len();
    Ok(Attempt::Done(
        Box::new(Repaired { mesh, report }),
        Box::new(given),
    ))
}

/// What one pass leaves.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Left {
    /// Nothing that refuses the mesh: another pass may follow.
    Done,
    /// A part open as flat to within rounding, which refuses the mesh.
    Flat,
    /// Solids that touch along an edge, which refuse the mesh.
    Touching,
}

/// Steps 1 (after the weld) to 6 of the repair, once, on `tris` over `points`; the report adds
/// up what each pass does.
fn one_pass(
    points: &[V3],
    tris: &mut Vec<Tri>,
    report: &mut RepairReport,
    work: &mut u64,
    reach: &mut [f64],
    pieces: &mut Vec<(Tri, Tri)>,
    stop: &dyn Fn() -> Result<(), RepairError>,
) -> Result<Left, RepairError> {
    let doubled = drop_doubles(tris);
    report.facets_doubled += doubled;
    report.triangles_removed += doubled;
    if tris.is_empty() {
        return Err(RepairError::Invalid);
    }
    // A face that meets its neighbour part way along an edge: the edge is split at that corner,
    // so the two share whole edges.
    stop()?;
    report.edges_split += split_at_corners(points, tris, work, pieces, stop)?;

    // 2. Each sheet one way, so the rim of every hole runs one way round: the way most of its
    // facets were given, and a closed one out. The edges where solids only touch are read between
    // the two, as a hollow faces in.
    stop()?;
    winding::orient_like_source(tris, |_| {}).map_err(|_| RepairError::Invalid)?;
    stop()?;
    let touching = touching_edges(points, tris);
    stop()?;
    difference::orient(points, tris).map_err(|_| RepairError::Invalid)?;

    // 3. An edge of more than two facets keeps the pair that continue each other best; the
    // others (flaps, fins, walls inside) go, and the holes they leave are filled below. The
    // sheets are turned one way again over the edges that pairing made ordinary. An edge where
    // solids only touch keeps its facets.
    stop()?;
    let unhooked = untangle(points, tris, &touching, work, stop)?;
    report.facets_unhooked += unhooked;
    report.triangles_removed += unhooked;
    if unhooked > 0 {
        difference::orient(points, tris).map_err(|_| RepairError::Invalid)?;
    }

    // 4. The holes.
    stop()?;
    let kept = tris.len();
    let mut hole_of = Vec::new();
    let fills = fill_holes(points, tris, work, &stop)?;
    for (hole, fill) in fills.into_iter().enumerate() {
        hole_of.extend(std::iter::repeat_n(hole, fill.len()));
        tris.extend(fill);
    }
    // A fill that closes a piece round no material (a lone sheet given its back) closes nothing.
    stop()?;
    let flat = if tris.len() > kept {
        flat_pieces(points, tris)
    } else {
        Vec::new()
    };
    let mut index = 0;
    let mut removed_fill = Vec::new();
    tris.retain(|t| {
        let keep = index < kept || !flat.get(index).copied().unwrap_or(false);
        if !keep {
            removed_fill.push(*t);
        }
        index += 1;
        keep
    });
    let mut index = 0;
    let mut sheets = BTreeSet::new();
    hole_of.retain(|hole| {
        let keep = !flat.get(kept + index).copied().unwrap_or(false);
        if !keep {
            sheets.insert(*hole);
        }
        index += 1;
        keep
    });
    // The corners of the fills undone as flat, and of the edges where solids touch: the pieces
    // round them are kept below, however small, so that the mesh is refused with them rather than
    // closed without them.
    let mut uncertain: BTreeSet<u32> = removed_fill.iter().flatten().copied().collect();
    uncertain.extend(touching.keys().flat_map(|(a, b)| [*a, *b]));
    // What the last pass left: a later pass sees the same sheets again.
    report.sheets_left_open = sheets.len();
    report.triangles_added += hole_of.len();
    hole_of.dedup();
    report.holes_filled += hole_of.len();

    // 5. Loose debris.
    stop()?;
    let before = tris.len();
    report.pieces_removed += remove_debris(points, tris, &uncertain);
    report.triangles_removed += before - tris.len();
    // A part flat to within rounding was left open, or solids touching along an edge: the mesh is
    // refused with them, so nothing that could take their facets out (laying folds flat, a later
    // pass) runs.
    if !touching.is_empty() {
        return Ok(Left::Touching);
    }
    if !uncertain.is_empty() {
        return Ok(Left::Flat);
    }

    // 6. Slivers taken out and folds laid flat, so that the solid built on the mesh passes its
    // checks.
    stop()?;
    report.slivers_removed += remove_slivers(
        points,
        tris,
        reach,
        &mut report.triangles_removed,
        pieces,
        work,
        stop,
    )?;
    let laid = unfold(
        points,
        tris,
        &mut report.triangles_removed,
        pieces,
        work,
        stop,
    )?;
    report.folds_laid_flat += laid;
    if laid > 0 {
        report.slivers_removed += remove_slivers(
            points,
            tris,
            reach,
            &mut report.triangles_removed,
            pieces,
            work,
            stop,
        )?;
    }
    Ok(Left::Done)
}

/// Most passes the repair makes: the first, and the passes after merging crowded folds.
const MOST_PASSES: usize = 3;
/// Most corners [`merge_crowded_folds`] looks among in one pass.
const MOST_FOLD_CORNERS: usize = 4096;

/// The corners of facets that fold back on a neighbour in one plane (within [`SLIVER`], facing
/// the other way) and of the facets next to them, merged where they lie within [`FOLD_MOVE`]: a
/// corner becomes the first (by number) within that distance, so none moves farther. Such folds
/// are corners crowded within micrometres whose facets overlap (#25209); no corner elsewhere
/// moves. Returns the corners merged, each to the corner it became.
fn merge_crowded_folds(
    points: &[V3],
    tris: &mut Vec<Tri>,
    reach: &mut [f64],
    dropped: &mut usize,
) -> BTreeMap<u32, u32> {
    let mut along: HashMap<(u32, u32), usize> = HashMap::new();
    for (i, t) in tris.iter().enumerate() {
        for (a, b) in sides(*t) {
            along.insert((a, b), i);
        }
    }
    let at = |i: u32| points.get(i as usize).copied();
    let mut folded: BTreeSet<usize> = BTreeSet::new();
    for (i, t) in tris.iter().enumerate() {
        let (Some(n), Some(origin)) = (unit(area_vector(points, t[0], t[1], t[2])), at(t[0]))
        else {
            continue;
        };
        for (a, b) in sides(*t) {
            let Some(&j) = along.get(&(b, a)) else {
                continue;
            };
            let Some(u) = tris.get(j) else {
                continue;
            };
            let turned =
                unit(area_vector(points, u[0], u[1], u[2])).is_some_and(|m| dot(m, n) < 0.0);
            let flat = u
                .iter()
                .all(|c| at(*c).is_some_and(|p| dot(sub(p, origin), n).abs() <= SLIVER));
            if turned && flat {
                folded.insert(i);
                folded.insert(j);
            }
        }
    }
    if folded.is_empty() {
        return BTreeMap::new();
    }
    // The corners of the folded facets and of the facets that share a corner with them.
    let hot: BTreeSet<u32> = folded
        .iter()
        .filter_map(|f| tris.get(*f))
        .flatten()
        .copied()
        .collect();
    let corners: BTreeSet<u32> = tris
        .iter()
        .filter(|t| t.iter().any(|c| hot.contains(c)))
        .flatten()
        .copied()
        .collect();
    if corners.len() > MOST_FOLD_CORNERS {
        return BTreeMap::new();
    }
    let mut into: BTreeMap<u32, u32> = BTreeMap::new();
    for &c in &corners {
        if into.contains_key(&c) {
            continue;
        }
        let Some(p) = at(c) else {
            continue;
        };
        for &d in corners.range(c + 1..) {
            if into.contains_key(&d) {
                continue;
            }
            let Some(q) = at(d) else {
                continue;
            };
            let far =
                dot(sub(q, p), sub(q, p)).sqrt() + reach.get(d as usize).copied().unwrap_or(0.0);
            if far <= FOLD_MOVE {
                into.insert(d, c);
                if let Some(slot) = reach.get_mut(c as usize) {
                    *slot = slot.max(far);
                }
            }
        }
    }
    if into.is_empty() {
        return BTreeMap::new();
    }
    for t in tris.iter_mut() {
        for c in t.iter_mut() {
            if let Some(to) = into.get(c) {
                *c = *to;
            }
        }
    }
    let before = tris.len();
    tris.retain(|[a, b, c]| a != b && b != c && c != a);
    *dropped += before - tris.len();
    into
}

/// Most a corner moves (mm), over all the needles' short edges collapsed and the corners
/// [`merge_crowded_folds`] merges in every pass together: ten micrometres, below what a printer
/// or a mill resolves. A change that would take a corner farther is not made.
pub const FOLD_MOVE: f64 = 0.01;

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(u: V3, v: V3) -> V3 {
    [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ]
}

fn key(a: u32, b: u32) -> (u32, u32) {
    (a.min(b), a.max(b))
}

fn sides([a, b, c]: Tri) -> [(u32, u32); 3] {
    [(a, b), (b, c), (c, a)]
}

/// How many triangles use each edge.
fn edge_uses(triangles: &[Tri]) -> HashMap<(u32, u32), u32> {
    let mut uses = HashMap::new();
    for t in triangles {
        for (a, b) in sides(*t) {
            *uses.entry(key(a, b)).or_insert(0) += 1;
        }
    }
    uses
}

/// A triangle's doubled-area vector over corners `a`, `b`, `c` of `points`, zero when one is
/// missing.
fn area_vector(points: &[V3], a: u32, b: u32, c: u32) -> V3 {
    match (
        points.get(a as usize),
        points.get(b as usize),
        points.get(c as usize),
    ) {
        (Some(&a), Some(&b), Some(&c)) => cross(sub(b, a), sub(c, a)),
        _ => [0.0; 3],
    }
}

/// The unit normal of a doubled-area vector, `None` for a triangle of no area.
fn unit(n: V3) -> Option<V3> {
    let length = dot(n, n).sqrt();
    (length > 1e-300 && length.is_finite()).then(|| n.map(|x| x / length))
}

/// The angle (radians) between two facets' normals: 0 where they lie flat, π where one folds
/// back onto the other. A facet of no area bends against nothing.
fn bend(a: Option<V3>, b: Option<V3>) -> f64 {
    match (a, b) {
        (Some(a), Some(b)) => det::acos(dot(a, b).clamp(-1.0, 1.0)),
        _ => 0.0,
    }
}

/// The facets on the edge from `a` to `b`, each given with a number, in the order they come going
/// round it: their numbers, whether each runs from `a` to `b`, and their angles round the edge
/// (radians). Two that lie on one another and run opposite ways are left out: the wall where two
/// solids stand face to face, with nothing between, or a fin. `None` where two that run the same
/// way do, or a facet has no height over the edge. Facets lie on one another when their corners
/// are nearer than two corners that are one ([`SAME_CORNER`]).
fn round_edge(
    points: &[V3],
    (a, b): (u32, u32),
    facets: &[(usize, Tri)],
) -> Option<Vec<(usize, bool, f64)>> {
    let at = |c: u32| points.get(c as usize).copied();
    let from = at(a)?;
    let axis = unit(sub(at(b)?, from))?;
    let mut start: Option<V3> = None;
    // Each facet's angle from the first, its height over the edge, its number and its way.
    let mut round: Vec<(f64, f64, usize, bool)> = Vec::new();
    for (number, t) in facets {
        let apex = sub(at(t.iter().copied().find(|c| *c != a && *c != b)?)?, from);
        let along = dot(apex, axis);
        let out = sub(apex, axis.map(|x| x * along));
        let height = dot(out, out).sqrt();
        if height <= SAME_CORNER {
            return None;
        }
        let zero = *start.get_or_insert(out);
        let angle = det::atan2(dot(cross(axis, zero), out), dot(zero, out));
        round.push((angle, height, *number, sides(*t).contains(&(a, b))));
    }
    round.sort_by(|x, y| x.0.total_cmp(&y.0));
    let meet = |x: &(f64, f64, usize, bool), y: &(f64, f64, usize, bool), turn: f64| {
        (y.0 + turn - x.0) * x.1.min(y.1) <= SAME_CORNER
    };
    let mut clear: Vec<(f64, f64, usize, bool)> = Vec::new();
    for next in round {
        match clear.last() {
            Some(last) if meet(last, &next, 0.0) => {
                if last.3 == next.3 {
                    return None;
                }
                clear.pop();
            }
            _ => clear.push(next),
        }
    }
    // The last of the turn against the first.
    let mut left = clear.as_slice();
    while let [first, between @ .., last] = left {
        if !meet(last, first, std::f64::consts::TAU) {
            break;
        }
        if last.3 == first.3 {
            return None;
        }
        left = between;
    }
    let order = left.iter().map(|(angle, _, n, way)| (*n, *way, *angle));
    Some(order.collect())
}

/// Most that a round surface turns from one facet to the next (radians) for [`touch_in_a_line`]:
/// a circle has twelve sides or more.
const MOST_ROUND_TURN: f64 = 0.55;

/// Whether a surface runs on nearly flat from one facet of a round ([`round_edge`]) to the next.
fn runs_on(x: &(usize, bool, f64), y: &(usize, bool, f64)) -> bool {
    (y.2 - x.2).rem_euclid(std::f64::consts::TAU) >= std::f64::consts::PI - MOST_ROUND_TURN
}

/// Whether two surfaces that each run on nearly flat touch along the edge that has the facets
/// `round` ([`round_edge`]), as two cylinders side by side do, or two bores.
fn touch_in_a_line(round: &[(usize, bool, f64)]) -> bool {
    match round {
        [a, b, c, d] => (runs_on(a, b) && runs_on(c, d)) || (runs_on(b, c) && runs_on(d, a)),
        _ => false,
    }
}

/// Whether facets with the solid ahead of them and behind them take turns in a round
/// ([`round_edge`]), by the way each runs along the edge.
fn take_turns(round: &[(usize, bool, f64)], way: &dyn Fn(&(usize, bool, f64)) -> bool) -> bool {
    let next = round.iter().cycle().skip(1);
    !round.is_empty() && round.iter().zip(next).all(|(x, y)| way(x) != way(y))
}

/// The facets of a round ([`round_edge`]) but those of specks: of pieces or sheets whose area is
/// under [`DEBRIS_SHARE`] of the largest one's there.
fn but_specks(
    round: &[(usize, bool, f64)],
    area: &dyn Fn(usize) -> f64,
) -> Vec<(usize, bool, f64)> {
    let largest = round.iter().map(|(f, ..)| area(*f)).fold(0.0, f64::max);
    let solid = |(f, ..): &&(usize, bool, f64)| area(*f) >= DEBRIS_SHARE * largest;
    round.iter().filter(solid).copied().collect()
}

/// What is cut off a solid whose facets `s` and `t` are taken off their edge `(a, b)` and the hole
/// filled over their other two corners: the volume of the tetrahedron of the four.
fn cut_between(points: &[V3], (a, b): (u32, u32), s: Tri, t: Tri) -> Option<f64> {
    let other = |t: Tri| t.into_iter().find(|c| *c != a && *c != b);
    let at = |c: u32| points.get(c as usize).copied();
    let (c, d) = (other(s)?, at(other(t)?)?);
    Some(dot(area_vector(points, a, b, c), sub(d, at(a)?)).abs() / 6.0)
}

/// Two corners nearer than this share of a mesh's diagonal (taken as 1 mm or more) are one corner
/// to the conversion of the mesh into a solid (`weld` in `mesh_reconstruction`), at most.
const CONVERTED_AS_ONE: f64 = 1e-7;

/// The closed pieces of `members` (each by its facets, as indices into `tris`, whose corners are at
/// `positions`) to hold out of the weld, which makes each corner `c` the corner `to(c)`, at
/// `points`, so that it joins no two solids along an edge where they only touch ([`round_edge`]).
/// As given they lie a hair apart there, and each is the boundary of a solid; welded, the edge has
/// four facets or more, which no longer say whose they are. Of the pieces at such an edge, the one
/// of the most facets stays to be repaired with the rest; a piece that touches itself is held out.
/// Solids that come to lie face to face are left to the weld, which makes one of them, and so is a
/// speck that the repair takes off a solid and cuts no more than [`MOST_CUT`] off that.
///
/// Round solids that touch along a line can be repaired when they share it ([`touching_edges`]),
/// and not converted when they are held out and lie nearer than [`CONVERTED_AS_ONE`]: pieces that
/// do so along some line are left to the weld at every such line. `uses` counts the facets at each
/// edge of the welded mesh.
fn made_to_touch(
    positions: &[V3],
    points: &[V3],
    tris: &[Tri],
    members: &[Vec<usize>],
    uses: &HashMap<(u32, u32), u32>,
    to: &dyn Fn(u32) -> u32,
) -> BTreeSet<usize> {
    if uses.values().all(|n| *n < 4) {
        return BTreeSet::new();
    }
    let mut at_edge: BTreeMap<(u32, u32), Vec<(usize, Tri)>> = BTreeMap::new();
    // The piece of each facet, one past the last for what is in none.
    let mut piece_of = vec![members.len(); tris.len()];
    for (piece, facets) in members.iter().enumerate() {
        for facet in facets {
            if let Some(of) = piece_of.get_mut(*facet) {
                *of = piece;
            }
            let Some([a, b, c]) = tris.get(*facet).map(|t| t.map(to)) else {
                continue;
            };
            if a == b || b == c || c == a {
                continue;
            }
            for (x, y) in sides([a, b, c]) {
                if uses.get(&key(x, y)).is_some_and(|n| *n > 3) {
                    let on = at_edge.entry(key(x, y)).or_default();
                    on.push((*facet, [a, b, c]));
                }
            }
        }
    }
    let measured = measure(positions, tris, &piece_of);
    let of = |facet: usize| {
        let piece = piece_of.get(facet).and_then(|piece| measured.get(piece));
        piece.copied().unwrap_or_default()
    };
    let (mut low, mut high) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for p in positions {
        for ((low, high), x) in low.iter_mut().zip(&mut high).zip(p) {
            *low = low.min(*x);
            *high = high.max(*x);
        }
    }
    let across = sub(high, low);
    let one = CONVERTED_AS_ONE * dot(across, across).sqrt().max(1.0);
    // Whether the corners given to a round's facets at the end `end` of its edge, where each solid
    // has its own, all lie farther apart than that.
    let apart = |end: u32, round: &[(usize, bool, f64)]| {
        let corner = |facet: usize| tris.get(facet)?.iter().copied().find(|c| to(*c) == end);
        let given: BTreeSet<u32> = round.iter().filter_map(|(f, ..)| corner(*f)).collect();
        let given = given.iter().filter_map(|c| positions.get(*c as usize));
        let first = coincident_vertices(&given.copied().collect::<Vec<V3>>(), one);
        first.len() > 1 && first.iter().enumerate().all(|(n, first)| n == *first)
    };
    // The pieces at each edge where solids touch, and whether they are round and touch in a line;
    // and those that do so as good as on it.
    let mut touching: Vec<(BTreeSet<usize>, bool)> = Vec::new();
    let mut on_one_line: BTreeSet<usize> = BTreeSet::new();
    for (edge, facets) in at_edge {
        let Some(round) = round_edge(points, edge, &facets).filter(|round| round.len() > 3) else {
            continue;
        };
        let solids = but_specks(&round, &|facet| of(facet).area);
        if let [(s, ..), (t, ..)] = solids.as_slice() {
            let welded = |facet: &usize| facets.iter().find(|(f, _)| f == facet).map(|(_, t)| *t);
            let both = welded(s).zip(welded(t));
            let cut = both.and_then(|(s, t)| cut_between(points, edge, s, t));
            if cut.is_some_and(|cut| cut <= MOST_CUT * of(*s).volume.abs()) {
                continue;
            }
        }
        let here = facets.iter().filter_map(|(f, _)| piece_of.get(*f).copied());
        let here: BTreeSet<usize> = here.collect();
        let in_a_line = touch_in_a_line(&solids);
        if in_a_line && !apart(edge.0, &round) && !apart(edge.1, &round) {
            on_one_line.extend(here);
        } else {
            touching.push((here, in_a_line));
        }
    }
    let mut held: BTreeSet<usize> = BTreeSet::new();
    for (here, in_a_line) in touching {
        if in_a_line && !here.is_disjoint(&on_one_line) {
            continue;
        }
        let stays = if here.len() > 1 {
            here.iter()
                .filter(|piece| !held.contains(*piece))
                .max_by_key(|piece| {
                    let facets = members.get(**piece).map_or(0, Vec::len);
                    (facets, std::cmp::Reverse(**piece))
                })
                .copied()
        } else {
            None
        };
        held.extend(here.into_iter().filter(|piece| Some(*piece) != stays));
    }
    held
}

/// Most of a sheet's area that may be missing from it for [`touching_edges`] to take it for the
/// boundary of a solid with holes. A box without one of its sides lacks a fifth or less of what it
/// has, if that side is no larger than the others; two square sheets that stand square on each
/// other lack 0.7 of it, and a flat sheet all.
const MOST_HOLE: f64 = 0.25;

/// Most of a solid's volume that the repair may cut off it at the edges where it touches others,
/// all of them together. Two of its facets may go at such an edge, and the hole is filled over
/// their other two corners, so the tetrahedron of the four is lost: of a cylinder of twelve sides
/// 0.7 %, of a gable roof a third, and nothing where the two are in one plane.
const MOST_CUT: f64 = 0.01;

/// The facets on each edge of more than two (the key of its ends), by their indices into `tris`.
fn crowded_edges(
    tris: &[Tri],
    uses: &HashMap<(u32, u32), u32>,
) -> BTreeMap<(u32, u32), Vec<(usize, Tri)>> {
    let mut at_edge: BTreeMap<(u32, u32), Vec<(usize, Tri)>> = BTreeMap::new();
    for (i, t) in tris.iter().enumerate() {
        for (a, b) in sides(*t) {
            if uses.get(&key(a, b)).is_some_and(|n| *n > 2) {
                at_edge.entry(key(a, b)).or_default().push((i, *t));
            }
        }
    }
    at_edge
}

/// The facets that are missing one by one: where all sides of a hole of three, or two of them
/// beside an edge of more than two facets with two that run one way in a row round it
/// ([`round_edge`]), are open edges of `tris`. And those edges of more than two facets.
fn missing_facets(
    points: &[V3],
    tris: &[Tri],
    uses: &HashMap<(u32, u32), u32>,
) -> (Vec<Tri>, BTreeSet<(u32, u32)>) {
    let all_sides = tris.iter().flat_map(|t| sides(*t));
    let open: Vec<(u32, u32)> = all_sides
        .filter(|(a, b)| uses.get(&key(*a, *b)) == Some(&1))
        .collect();
    let mut left: BTreeSet<(u32, u32)> = open.iter().copied().collect();
    // The corners that open sides run to from each corner, and those they come from.
    let mut after: HashMap<u32, Vec<u32>> = HashMap::new();
    let mut before: HashMap<u32, Vec<u32>> = HashMap::new();
    for (a, b) in &open {
        after.entry(*a).or_default().push(*b);
        before.entry(*b).or_default().push(*a);
    }
    // A corner `c` with open sides from `a` to `c` and from `c` to `b`.
    let between = |left: &BTreeSet<(u32, u32)>, a: u32, b: u32| -> Option<u32> {
        let (from_a, to_b) = (after.get(&a)?, before.get(&b)?);
        let fewer = if from_a.len() < to_b.len() {
            from_a
        } else {
            to_b
        };
        let both = |c: &u32| left.contains(&(a, *c)) && left.contains(&(*c, b));
        fewer.iter().copied().find(both)
    };
    let (mut missing, mut lacking) = (Vec::new(), BTreeSet::new());
    for (edge, facets) in crowded_edges(tris, uses) {
        let round = round_edge(points, edge, &facets).unwrap_or_default();
        let next = round.iter().cycle().skip(1);
        let Some((one, _)) = round.iter().zip(next).find(|(x, y)| x.1 == y.1) else {
            continue;
        };
        // It runs along this edge the other way than those two.
        let (a, b) = if one.1 { (edge.1, edge.0) } else { edge };
        if let Some(c) = between(&left, a, b) {
            left.remove(&(a, c));
            left.remove(&(c, b));
            missing.push([a, b, c]);
            lacking.insert(edge);
        }
    }
    for (b, a) in &open {
        if !left.contains(&(*b, *a)) {
            continue;
        }
        if let Some(c) = between(&left, *a, *b) {
            left.remove(&(*b, *a));
            left.remove(&(*a, c));
            left.remove(&(c, *b));
            missing.push([*a, *b, c]);
        }
    }
    (missing, lacking)
}

/// The edges along which solids only touch, each with its facets, the walls left out: more than
/// one solid, or one solid twice, with open space between. Going round such an edge, facets with
/// the solid ahead of them and behind them take turns ([`round_edge`]), four or more, each on a
/// sheet that bounds a solid: its facets, joined across edges of two (walls where solids stand
/// face to face left out), face all ways alike, but for holes that are small beside it
/// ([`MOST_HOLE`]). Facets that are missing one by one are put back to read all this
/// ([`missing_facets`]), and an edge that lacks one counts also where solids then stand in one
/// another, as the repair cannot tell which of them has the hole. The sheets of `tris` each face
/// one way, as most of their facets were given. A hollow faces in, and so does a solid given
/// inside out: where the facets do not take turns as they are, but do with the sheets that face
/// in turned, solids touch too.
///
/// Edges like these can also go all round a part of a solid's boundary, a sheet of its own then
/// that faces one way. It counts too, as no side of it is open.
///
/// A flap, a fin or a wall inside is no such sheet, and where solids run through each other, or
/// stand face to face, the facets do not take turns. Two kinds are left to the repair where that
/// cuts no more than [`MOST_CUT`] off a solid: round solids that touch along a line
/// ([`touch_in_a_line`]), none of them inside out, and specks on one solid ([`but_specks`]).
fn touching_edges(points: &[V3], tris: &[Tri]) -> BTreeMap<(u32, u32), Vec<usize>> {
    let given = tris.len();
    let mut uses = edge_uses(tris);
    if uses.values().all(|n| *n < 3) {
        return BTreeMap::new();
    }
    let mut tris = tris.to_vec();
    let (missing, lacking) = missing_facets(points, &tris, &uses);
    if !missing.is_empty() {
        tris.extend(missing);
        uses = edge_uses(&tris);
    }
    let rounds: Vec<_> = crowded_edges(&tris, &uses)
        .into_iter()
        .filter_map(|(edge, facets)| Some((edge, round_edge(points, edge, &facets)?)))
        .collect();
    let mut joined = pieces_joining(&tris, |side| uses.get(&side) == Some(&2));
    for (_, round) in &rounds {
        if let [(x, true, _), (y, false, _)] | [(x, false, _), (y, true, _)] = round.as_slice() {
            let (x, y) = (root(&mut joined, *x), root(&mut joined, *y));
            if let Some(slot) = joined.get_mut(x) {
                *slot = y;
            }
        }
    }
    let sheet: Vec<usize> = (0..tris.len()).map(|i| root(&mut joined, i)).collect();
    let sheet_of = |facet: usize| sheet.get(facet).copied().unwrap_or(facet);
    // Each sheet's area and volume, and its facets' directions by their doubled areas added up,
    // which over a closed surface come to nothing.
    let measured = measure(points, &tris, &sheet);
    let of = |facet: usize| measured.get(&sheet_of(facet)).copied().unwrap_or_default();
    let mut facing: HashMap<usize, V3> = HashMap::new();
    for (i, t) in tris.iter().enumerate() {
        let n = area_vector(points, t[0], t[1], t[2]);
        let sum = facing.entry(sheet_of(i)).or_default();
        *sum = [sum[0] + n[0], sum[1] + n[1], sum[2] + n[2]];
    }
    // The edges where the facets take turns, those with a round of two among them; and those
    // where they do once the sheets that face in are turned.
    let (mut in_turns, mut once_turned) = (BTreeSet::new(), BTreeSet::new());
    for (edge, round) in &rounds {
        if lacking.contains(edge) || take_turns(round, &|facet| facet.1) {
            in_turns.insert(*edge);
        } else if take_turns(round, &|(f, way, _)| *way == (of(*f).volume < 0.0)) {
            once_turned.insert(*edge);
        }
    }
    let turns = |edge: &(u32, u32)| in_turns.contains(edge) || once_turned.contains(edge);
    let is_open = |t: &Tri| {
        let mut all = sides(*t).into_iter().map(|(a, b)| key(a, b));
        all.any(|side| uses.get(&side) != Some(&2) && !turns(&side))
    };
    let facets = tris.iter().enumerate().filter(|(_, t)| is_open(t));
    let open: BTreeSet<usize> = facets.map(|(i, _)| sheet_of(i)).collect();
    let bounds_a_solid = |facet: usize| {
        let sum = facing.get(&sheet_of(facet)).copied().unwrap_or_default();
        !open.contains(&sheet_of(facet)) || dot(sum, sum).sqrt() <= 2.0 * MOST_HOLE * of(facet).area
    };
    // What the repair would cut off each sheet's solid at the edges that may be left to it.
    let area = |facet: usize| of(facet).area;
    let mut cut: HashMap<usize, f64> = HashMap::new();
    for (edge, round) in &rounds {
        let solids = but_specks(round, &area);
        let one_solid = solids.len() == 2 && round.len() > 2;
        if !turns(edge) || !(one_solid || touch_in_a_line(&solids)) {
            continue;
        }
        for (x, y) in solids.iter().zip(solids.iter().cycle().skip(1)) {
            let Some((s, t)) = tris.get(x.0).zip(tris.get(y.0)) else {
                continue;
            };
            let lost = cut_between(points, *edge, *s, *t).unwrap_or(0.0);
            // The two facets of one solid are two pairs, one each way round.
            let lost = match (one_solid, runs_on(x, y)) {
                (true, _) => lost / 2.0,
                (false, true) => lost,
                (false, false) => continue,
            };
            for sheet in BTreeSet::from([sheet_of(x.0), sheet_of(y.0)]) {
                *cut.entry(sheet).or_default() += lost;
            }
        }
    }
    let loses_little = |(facet, ..): &(usize, bool, f64)| {
        let lost = cut.get(&sheet_of(*facet)).copied().unwrap_or(0.0);
        lost <= MOST_CUT * of(*facet).volume.abs()
    };
    let only_touch = |edge: &(u32, u32), round: &[(usize, bool, f64)]| {
        let solids = but_specks(round, &area);
        let repairable = solids.len() < 3 || (touch_in_a_line(&solids) && in_turns.contains(edge));
        round.len() > 2
            && turns(edge)
            && round.iter().all(|(facet, ..)| bounds_a_solid(*facet))
            && !(repairable && solids.iter().all(loses_little))
    };
    let of_those_given = |round: Vec<(usize, bool, f64)>| {
        let facets = round.into_iter().map(|(f, ..)| f);
        facets.filter(|f| *f < given).collect()
    };
    rounds
        .into_iter()
        .filter(|(edge, round)| only_touch(edge, round))
        .map(|(edge, round)| (edge, of_those_given(round)))
        .collect()
}

/// Every edge of more than two facets but those in `touching` left with two: of the facets that
/// run along it one way and those that run the other, the pair held to the rest of the mesh by the
/// most edges of two facets, and of those the pair that bends least from one to the other. The
/// other facets on the edge go, but those given with an edge in `touching`. Returns how many went.
///
/// The most held pair is one of the most held facets each way, so only those are paired; each
/// facet's held edges and normal are worked out once, and the bend is compared by its cosine.
/// Every pair weighed is charged to `work`, against [`MOST_FILL_WORK`]: past it the repair stops
/// with [`RepairError::Limit`] rather than choose with less care.
fn untangle(
    points: &[V3],
    tris: &mut Vec<Tri>,
    touching: &BTreeMap<(u32, u32), Vec<usize>>,
    work: &mut u64,
    stop: &dyn Fn() -> Result<(), RepairError>,
) -> Result<usize, RepairError> {
    if edge_uses(tris).values().all(|n| *n <= 2) {
        return Ok(0);
    }
    let mut on: BTreeMap<(u32, u32), Vec<usize>> = BTreeMap::new();
    for (index, t) in tris.iter().enumerate() {
        for (a, b) in sides(*t) {
            on.entry(key(a, b)).or_default().push(index);
        }
    }
    let ordinary = |t: Tri| {
        sides(t)
            .iter()
            .filter(|(a, b)| on.get(&key(*a, *b)).is_some_and(|f| f.len() == 2))
            .count()
    };
    // Each facet's ordinary edges and normal, worked out once.
    let scored: HashMap<usize, (usize, Option<V3>)> = on
        .values()
        .filter(|facets| facets.len() > 2)
        .flatten()
        .filter_map(|f| {
            let t = *tris.get(*f)?;
            Some((
                *f,
                (ordinary(t), unit(area_vector(points, t[0], t[1], t[2]))),
            ))
        })
        .collect();
    let score = |f: usize| scored.get(&f).copied().unwrap_or((0, None));
    let stay: BTreeSet<usize> = touching.values().flatten().copied().collect();
    let mut gone: BTreeSet<usize> = BTreeSet::new();
    for (&(a, b), facets) in &on {
        if touching.contains_key(&(a, b)) {
            continue;
        }
        let live: Vec<usize> = facets
            .iter()
            .copied()
            .filter(|f| !gone.contains(f))
            .collect();
        if live.len() <= 2 {
            continue;
        }
        stop()?;
        let runs = |f: usize| tris.get(f).is_some_and(|t| sides(*t).contains(&(a, b)));
        let (forth, back): (Vec<usize>, Vec<usize>) = live.iter().partition(|f| runs(**f));
        // The most held facets one way: only they can be in the most held pair.
        let most_held = |list: &[usize]| -> Vec<usize> {
            let top = list.iter().map(|f| score(*f).0).max().unwrap_or(0);
            list.iter()
                .copied()
                .filter(|f| score(*f).0 == top)
                .collect()
        };
        let keep: [usize; 2] = if forth.is_empty() || back.is_empty() {
            // All run one way: none of them pair; the best held stays.
            let one = live
                .iter()
                .copied()
                .max_by_key(|f| (score(*f).0, std::cmp::Reverse(*f)))
                .unwrap_or(0);
            [one, one]
        } else {
            let (forth, back) = (most_held(&forth), most_held(&back));
            *work = work.saturating_add((forth.len() as u64).saturating_mul(back.len() as u64));
            if *work > MOST_FILL_WORK {
                return Err(RepairError::Limit);
            }
            // The pair that bends least: the greatest cosine between the normals (a facet of no
            // area bends against nothing). The first such pair wins a tie.
            let mut best: Option<(f64, usize, usize)> = None;
            let mut weighed = 0usize;
            for &f in &forth {
                for &g in &back {
                    // One edge can hold many pairs: Cancel is checked as they are weighed.
                    weighed += 1;
                    if weighed & (POLL_PAIRS - 1) == 0 {
                        stop()?;
                    }
                    let cosine = match (score(f).1, score(g).1) {
                        (Some(nf), Some(ng)) => dot(nf, ng).clamp(-1.0, 1.0),
                        _ => 1.0,
                    };
                    if best.is_none_or(|(c, _, _)| cosine > c) {
                        best = Some((cosine, f, g));
                    }
                }
            }
            match best {
                Some((_, f, g)) => [f, g],
                None => continue,
            }
        };
        let goes = |f: &usize| !keep.contains(f) && !stay.contains(f);
        gone.extend(live.into_iter().filter(goes));
    }
    if gone.is_empty() {
        return Ok(0);
    }
    let mut index = 0;
    tris.retain(|_| {
        let keep = !gone.contains(&index);
        index += 1;
        keep
    });
    Ok(gone.len())
}

/// Containment checks [`by_ears`] makes between two checks for Cancel (a power of two).
const POLL_CHECKS: u64 = 1 << 16;

/// Pairs [`untangle`] weighs between two checks for Cancel (a power of two).
const POLL_PAIRS: usize = 1 << 16;

/// Most grid cells one open edge is looked up in; a longer edge is checked against every open
/// corner.
const MOST_CELLS: i64 = 4096;
/// Most rounds of [`split_at_corners`]: a facet is split along one edge a round.
const MOST_SPLIT_ROUNDS: usize = 3;

/// Open edges split where open corners lie on them (within [`SAME_CORNER`], strictly between
/// their ends) and the stretches between those corners are open edges of another face (or no
/// edge, where a hole is beside them), never edges of two facets: the
/// facet along the edge becomes a fan from its third corner over the corners on it, in order, and
/// meets that face edge for edge. Nothing moves. Each piece is recorded in `pieces` beside the
/// facet it came from, both running the same way round (for [`by_nesting`]'s vote). Returns how
/// many edges were split. Each corner
/// tested against an edge is one unit of `work`: past the repair's limit it refuses, and Cancel
/// is checked every [`POLL_CHECKS`] tests. A facet made costs [`SPLIT_PIECE_WORK`], charged
/// before it is made.
fn split_at_corners(
    points: &[V3],
    tris: &mut Vec<Tri>,
    work: &mut u64,
    pieces: &mut Vec<(Tri, Tri)>,
    stop: &dyn Fn() -> Result<(), RepairError>,
) -> Result<usize, RepairError> {
    let mut split = 0;
    for _ in 0..MOST_SPLIT_ROUNDS {
        // The tests made this round, and why the search stopped, if it did: checked at each
        // test, so one edge's long scan is held to the limit and to Cancel too.
        let tests = std::cell::Cell::new(0u64);
        let halt: std::cell::Cell<Option<RepairError>> = std::cell::Cell::new(None);
        let spent = *work;
        // The facets made this round, in units of work.
        let paid = std::cell::Cell::new(0u64);
        let done = || spent.saturating_add(tests.get()).saturating_add(paid.get());
        let uses = edge_uses(tris);
        let mut open: BTreeSet<u32> = BTreeSet::new();
        let mut lengths = 0.0;
        let mut count = 0usize;
        for t in tris.iter() {
            for (a, b) in sides(*t) {
                if uses.get(&key(a, b)) == Some(&1) {
                    open.insert(a);
                    open.insert(b);
                    if let (Some(&p), Some(&q)) = (points.get(a as usize), points.get(b as usize)) {
                        let d = sub(q, p);
                        lengths += dot(d, d).sqrt();
                        count += 1;
                    }
                }
            }
        }
        if open.is_empty() {
            break;
        }
        // Open corners by the cell of a grid as fine as an open edge is long on average.
        let cell = (lengths / count.max(1) as f64).max(SAME_CORNER * 4.0);
        let at = |p: V3| p.map(|x| (x / cell).floor() as i64);
        let mut grid: BTreeMap<[i64; 3], Vec<u32>> = BTreeMap::new();
        for &c in &open {
            if let Some(&p) = points.get(c as usize) {
                grid.entry(at(p)).or_default().push(c);
            }
        }
        // The corners on an open edge from `a` to `b`, by how far along it they are.
        // The facet's own third corner (`apex`) is never one: its sides are no second face.
        let on_edge = |a: u32, b: u32, apex: u32| -> Vec<u32> {
            let (Some(&p), Some(&q)) = (points.get(a as usize), points.get(b as usize)) else {
                return Vec::new();
            };
            let d = sub(q, p);
            let length2 = dot(d, d);
            if length2 <= 0.0 {
                return Vec::new();
            }
            let test = |c: u32| -> Option<(f64, u32)> {
                let made = tests.get().saturating_add(1);
                tests.set(made);
                if halt.get().is_some() {
                    return None;
                }
                if done() > MOST_FILL_WORK {
                    halt.set(Some(RepairError::Limit));
                    return None;
                }
                if made & (POLL_CHECKS - 1) == 0 {
                    if let Err(why) = stop() {
                        halt.set(Some(why));
                        return None;
                    }
                }
                if c == a || c == b || c == apex {
                    return None;
                }
                let r = points.get(c as usize).copied()?;
                let t = dot(sub(r, p), d) / length2;
                let off = sub(sub(r, p), d.map(|x| x * t));
                let margin = SAME_CORNER / length2.sqrt();
                (t > margin && t < 1.0 - margin && dot(off, off) <= SAME_CORNER * SAME_CORNER)
                    .then_some((t, c))
            };
            let ([px, py, pz], [qx, qy, qz]) = (p, q);
            let [lx, ly, lz] = at([
                px.min(qx) - SAME_CORNER,
                py.min(qy) - SAME_CORNER,
                pz.min(qz) - SAME_CORNER,
            ]);
            let [hx, hy, hz] = at([
                px.max(qx) + SAME_CORNER,
                py.max(qy) + SAME_CORNER,
                pz.max(qz) + SAME_CORNER,
            ]);
            let cells = (hx - lx + 1)
                .saturating_mul(hy - ly + 1)
                .saturating_mul(hz - lz + 1);
            // Both scans end at once when the search is halted (the limit passed, or Cancel).
            let mut found: Vec<(f64, u32)> = Vec::new();
            if cells > MOST_CELLS {
                for c in &open {
                    if halt.get().is_some() {
                        break;
                    }
                    found.extend(test(*c));
                }
            } else {
                'cells: for x in lx..=hx {
                    for y in ly..=hy {
                        for z in lz..=hz {
                            for c in grid.get(&[x, y, z]).into_iter().flatten() {
                                if halt.get().is_some() {
                                    break 'cells;
                                }
                                found.extend(test(*c));
                            }
                        }
                    }
                }
            }
            found.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
            found.dedup_by_key(|f| f.1);
            found.into_iter().map(|(_, c)| c).collect()
        };
        let mut next = Vec::new();
        let mut any = false;
        for t in tris.iter() {
            let cut = sides(*t).into_iter().enumerate().find_map(|(i, (a, b))| {
                if halt.get().is_some() || uses.get(&key(a, b)) != Some(&1) {
                    return None;
                }
                let apex = t.iter().copied().find(|c| *c != a && *c != b).unwrap_or(a);
                let on = on_edge(a, b, apex);
                // A T-junction: another face runs along the edge over these corners. Each stretch
                // between them is an open edge of that face, or no edge where a hole is beside it;
                // a stretch two facets have already would get a third, so then the edge stays.
                let corners: Vec<u32> = std::iter::once(a)
                    .chain(on.iter().copied())
                    .chain(std::iter::once(b))
                    .collect();
                let stretches: Vec<u32> = corners
                    .windows(2)
                    .filter_map(|w| match w {
                        [x, y] => Some(uses.get(&key(*x, *y)).copied().unwrap_or(0)),
                        _ => None,
                    })
                    .collect();
                let meets = stretches.iter().all(|n| *n <= 1) && stretches.contains(&1);
                (!on.is_empty() && meets).then_some((i, a, b, on))
            });
            if let Some(why) = halt.get() {
                *work = done();
                return Err(why);
            }
            match cut {
                Some((i, a, b, on)) => {
                    let made = u64::try_from(on.len()).map_or(u64::MAX, |n| n.saturating_add(1));
                    paid.set(
                        paid.get()
                            .saturating_add(made.saturating_mul(SPLIT_PIECE_WORK)),
                    );
                    *work = done();
                    if *work > MOST_FILL_WORK {
                        return Err(RepairError::Limit);
                    }
                    // The corner across from the split edge.
                    let apex = t.get((i + 2) % 3).copied().unwrap_or(a);
                    let mut from = a;
                    for c in on.into_iter().chain(std::iter::once(b)) {
                        next.push([from, c, apex]);
                        pieces.push((*t, [from, c, apex]));
                        from = c;
                    }
                    split += 1;
                    any = true;
                }
                None => next.push(*t),
            }
        }
        *tris = next;
        *work = done();
        if !any {
            break;
        }
    }
    Ok(split)
}

/// Facets over the same three corners made one: those that look one way cancel those that look
/// the other, pair by pair (a fin of no thickness, or a face inside where two parts touch), and
/// of what is left one stays. Returns how many went.
/// A facet's corners sorted: the key its copies share, whichever way they run.
fn sorted_tri(mut t: Tri) -> Tri {
    t.sort_unstable();
    t
}

/// Whether a facet runs round its sorted corners the way they are sorted.
fn runs_forward(t: Tri) -> bool {
    let s = sorted_tri(t);
    sides(t).contains(&(s[0], s[1]))
}

fn drop_doubles(tris: &mut Vec<Tri>) -> usize {
    let (sorted, forward) = (sorted_tri, runs_forward);
    let mut count: BTreeMap<Tri, (usize, usize)> = BTreeMap::new();
    for t in tris.iter() {
        let entry = count.entry(sorted(*t)).or_default();
        if forward(*t) {
            entry.0 += 1;
        } else {
            entry.1 += 1;
        }
    }
    if count.values().all(|(f, b)| f + b == 1) {
        return 0;
    }
    let before = tris.len();
    // Which way the one kept looks, if any is.
    let mut keep: BTreeMap<Tri, Option<bool>> = count
        .into_iter()
        .map(|(t, (f, b))| (t, (f != b).then_some(f > b)))
        .collect();
    tris.retain(|t| match keep.get_mut(&sorted(*t)) {
        Some(slot) if *slot == Some(forward(*t)) => {
            *slot = None;
            true
        }
        _ => false,
    });
    before - tris.len()
}

/// The holes of a mesh whose sheets run one way, each filled. One list of new triangles per hole.
fn fill_holes(
    points: &[V3],
    tris: &[Tri],
    work: &mut u64,
    stop: &dyn Fn() -> Result<(), RepairError>,
) -> Result<Vec<Vec<Tri>>, RepairError> {
    let mut uses = edge_uses(tris);
    // Each open edge as the fill runs along it (against the facet there), with that facet's
    // normal, which the fill bends against.
    let mut onward: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    let mut rim: HashMap<(u32, u32), Option<V3>> = HashMap::new();
    for t in tris {
        for (a, b) in sides(*t) {
            if uses.get(&key(a, b)) == Some(&1) {
                onward.entry(b).or_default().push(a);
                rim.insert((b, a), unit(area_vector(points, t[0], t[1], t[2])));
            }
        }
    }
    // A fill that would lay a facet on one the mesh has closes nothing: it doubles a sheet.
    let sorted = |mut t: Tri| {
        t.sort_unstable();
        t
    };
    let existing: BTreeSet<Tri> = tris.iter().map(|t| sorted(*t)).collect();
    let mut filled = Vec::new();
    for hole in loops(onward).0 {
        stop()?;
        let fill = match hole.len() {
            0..=2 => continue,
            3 => hole
                .get(..3)
                .and_then(|h| <[u32; 3]>::try_from(h).ok())
                .into_iter()
                .collect(),
            n if n <= MOST_OPTIMAL => {
                let fill = least_bending(points, &hole, &rim, &uses, work, stop)?;
                // Over a rim that is all but flat, a facet that faces against the rim lies
                // outside it, over another facet of the fill: ear clipping, which keeps inside
                // the rim, is used then (and leaves the rim open if it cannot).
                if folds_over_flat_rim(points, &hole, &fill) {
                    by_ears(points, &hole, &uses, work, stop)?
                } else {
                    fill
                }
            }
            _ => by_ears(points, &hole, &uses, work, stop)?,
        };
        if fill.is_empty() {
            continue;
        }
        // The fill would only lay facets on the mesh's own: the rim bounds a lone sheet.
        if fill.iter().any(|t| existing.contains(&sorted(*t))) {
            continue;
        }
        // The fills of holes that share an edge must not give it more than two facets between
        // them: the counts take in each fill as it is kept, and a later fill that would put a
        // third facet on an edge is left out (its hole stays open).
        let mut added: HashMap<(u32, u32), u32> = HashMap::new();
        for t in &fill {
            for (a, b) in sides(*t) {
                let count = added.entry(key(a, b)).or_default();
                *count = count.saturating_add(1);
            }
        }
        if added
            .iter()
            .any(|(e, n)| uses.get(e).copied().unwrap_or(0).saturating_add(*n) > 2)
        {
            continue;
        }
        for (e, n) in added {
            let count = uses.entry(e).or_default();
            *count = count.saturating_add(n);
        }
        filled.push(fill);
    }
    Ok(filled)
}

/// Whether `fill` folds over the rim `hole`: the rim is all but flat (no corner farther from its
/// mean plane than [`FLAT_RIM`] of its size), runs round without crossing itself, and a facet
/// of the fill faces against it, so lies outside it. The rim has at most [`MOST_OPTIMAL`]
/// corners, so checking its sides pairwise is cheap beside the fill. Worked in a frame at a rim corner, so far from the origin nothing is lost.
fn folds_over_flat_rim(points: &[V3], hole: &[u32], fill: &[Tri]) -> bool {
    let Some(at) = hole
        .iter()
        .map(|c| points.get(*c as usize).copied())
        .collect::<Option<Vec<V3>>>()
    else {
        return false;
    };
    let Some(&base) = at.first() else {
        return false;
    };
    let local: Vec<V3> = at.iter().map(|p| sub(*p, base)).collect();
    let mut total = [0.0; 3];
    for (i, p) in local.iter().enumerate() {
        let q = local
            .get(i + 1)
            .or_else(|| local.first())
            .copied()
            .unwrap_or(*p);
        let c = cross(*p, q);
        total = [total[0] + c[0], total[1] + c[1], total[2] + c[2]];
    }
    let Some(n) = unit(total) else {
        return false;
    };
    let size = local
        .iter()
        .fold(0.0, |m: f64, p| m.max(dot(*p, *p).sqrt()));
    if local.iter().any(|p| dot(*p, n).abs() > FLAT_RIM * size) {
        return false;
    }
    // Only a rim that, seen along its normal, runs round without crossing itself has an inside
    // a facet can lie out of: a rim that folds over itself (a bowtie) is filled as it is.
    let axis = if n[0].abs() < 0.6 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let Some(u) = unit(cross(axis, n)) else {
        return false;
    };
    let v = cross(n, u);
    let flat: Vec<[f64; 2]> = local.iter().map(|p| [dot(*p, u), dot(*p, v)]).collect();
    let turn = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
        (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
    };
    let side = |i: usize| {
        let a = flat.get(i).copied().unwrap_or([0.0; 2]);
        let b = flat
            .get(i + 1)
            .or_else(|| flat.first())
            .copied()
            .unwrap_or(a);
        (a, b)
    };
    let count = flat.len();
    for i in 0..count {
        for j in i + 2..count {
            if i == 0 && j + 1 == count {
                continue;
            }
            let ((a, b), (c, d)) = (side(i), side(j));
            let crosses =
                turn(a, b, c) * turn(a, b, d) < 0.0 && turn(c, d, a) * turn(c, d, b) < 0.0;
            if crosses {
                return false;
            }
        }
    }
    fill.iter()
        .any(|t| dot(area_vector(points, t[0], t[1], t[2]), n) <= 0.0)
}

/// How far from flat (as a part of its size) a rim may be for a fill over it to be checked for
/// facets that face against it: a thousandth.
const FLAT_RIM: f64 = 1e-3;

/// The simple loops the directed edges `onward` (from a corner to the corners after it) make
/// up, and the edges of paths that close no loop. Where a corner has more than one way on, the walk closes a loop whenever it comes back to
/// a corner it has been at, so each loop passes each corner once. Edges that lead nowhere are
/// left out of the loops.
fn loops(mut onward: BTreeMap<u32, Vec<u32>>) -> (Vec<Vec<u32>>, Vec<(u32, u32)>) {
    let starts: Vec<u32> = onward.keys().copied().collect();
    let mut out = Vec::new();
    let mut dead = Vec::new();
    for start in starts {
        // Each walk takes at least one edge from `start`, so this ends.
        while onward.get(&start).is_some_and(|ends| !ends.is_empty()) {
            let mut path = vec![start];
            let mut at: HashMap<u32, usize> = HashMap::from([(start, 0)]);
            while let Some(&here) = path.last() {
                // A corner with no way on ends a path that is no loop: its edges lead nowhere.
                let Some(next) = onward.get_mut(&here).and_then(Vec::pop) else {
                    dead.extend(path.windows(2).filter_map(|w| match w {
                        [a, b] => Some((*a, *b)),
                        _ => None,
                    }));
                    break;
                };
                if let Some(&from) = at.get(&next) {
                    // Back at a corner of the path: the path from there is a loop, and the walk
                    // goes on from that corner.
                    let cycle = path.get(from..).map(<[u32]>::to_vec).unwrap_or_default();
                    path.truncate(from);
                    for corner in cycle.iter().skip(1) {
                        at.remove(corner);
                    }
                    out.push(cycle);
                    path.push(next);
                    if path.len() == 1 && onward.get(&start).is_none_or(Vec::is_empty) {
                        break;
                    }
                } else {
                    at.insert(next, path.len());
                    path.push(next);
                }
            }
        }
    }
    (out, dead)
}

/// What a part of a fill weighs: its largest bend, then its area.
#[derive(Clone, Copy, Default)]
struct Weight {
    bend: f64,
    area: f64,
}

/// Two bends (radians) closer than this weigh the same.
const SAME_BEND: f64 = 1e-9;
/// The bend a chord along an edge the mesh has counts as: more than any facet can bend (π).
const CROSSING: f64 = 2.0 * std::f64::consts::PI;

impl Weight {
    fn less(self, other: Self) -> bool {
        if (self.bend - other.bend).abs() > SAME_BEND {
            self.bend < other.bend
        } else {
            self.area < other.area
        }
    }
}

/// A hole's loop of corners filled with the triangulation of least bending (Liepa 2003): the
/// fill of the corners `i..=k` closed by the chord `k`–`i` is the best over the corner `m`
/// between them of the fills of `i..=m` and `m..=k` and the triangle `i, m, k`; the triangle
/// bends against those two fills' facets on its chords (the rim's facet on an edge of the loop),
/// and the whole fill also against the rim's facet on the loop's last edge.
fn least_bending(
    points: &[V3],
    hole: &[u32],
    rim: &HashMap<(u32, u32), Option<V3>>,
    edges: &HashMap<(u32, u32), u32>,
    work: &mut u64,
    stop: &dyn Fn() -> Result<(), RepairError>,
) -> Result<Vec<Tri>, RepairError> {
    let n = hole.len();
    // The candidate facets weighed so far: Cancel is polled every `POLL_CHECKS` of them.
    let mut weighed = 0u64;
    let steps = (n as u64).pow(3) / 6;
    *work = work.saturating_add(steps);
    if *work > MOST_FILL_WORK {
        return Err(RepairError::Limit);
    }
    let corner = |i: usize| hole.get(i).copied().unwrap_or(0);
    // The facet next to the chord or edge `i`–`k` (`i < k`) that the fill of `i..=k` ends on.
    let rim_normal = |i: usize, k: usize| rim.get(&(corner(i), corner(k))).copied().flatten();
    let at = |i: usize, k: usize| i * n + k;
    let mut weight = vec![Weight::default(); n * n];
    let mut best = vec![usize::MAX; n * n];
    let mut normal: Vec<Option<V3>> = vec![None; n * n];
    for i in 0..n.saturating_sub(1) {
        if let Some(slot) = normal.get_mut(at(i, i + 1)) {
            *slot = rim_normal(i, i + 1);
        }
    }
    for span in 2..n {
        for i in 0..n - span {
            let k = i + span;
            let mut chosen: Option<(Weight, usize, Option<V3>)> = None;
            for m in i + 1..k {
                weighed = weighed.wrapping_add(1);
                if weighed & (POLL_CHECKS - 1) == 0 {
                    stop()?;
                }
                let (Some(&left), Some(&right)) = (weight.get(at(i, m)), weight.get(at(m, k)))
                else {
                    continue;
                };
                let doubled = area_vector(points, corner(i), corner(m), corner(k));
                let own = unit(doubled);
                let neighbours = [
                    normal.get(at(i, m)).copied().flatten(),
                    normal.get(at(m, k)).copied().flatten(),
                ];
                let mut bent = neighbours
                    .iter()
                    .map(|other| bend(own, *other))
                    .fold(0.0, f64::max);
                // A chord along an edge the mesh has would give that edge a third facet: the
                // fill crosses the mesh there, worse than any bend.
                let taken = |a: usize, b: usize| edges.contains_key(&key(corner(a), corner(b)));
                let crossing = (m > i + 1 && taken(i, m))
                    || (k > m + 1 && taken(m, k))
                    || (span < n - 1 && taken(i, k));
                if crossing {
                    bent = CROSSING;
                } else if own.is_none() {
                    // A facet of no area is the worst choice, taken only when nothing else fits.
                    bent = std::f64::consts::PI;
                }
                if span == n - 1 {
                    bent = bent.max(bend(own, rim_normal(k, i)));
                }
                let total = Weight {
                    bend: left.bend.max(right.bend).max(bent),
                    area: left.area + right.area + dot(doubled, doubled).sqrt() / 2.0,
                };
                if chosen.is_none_or(|(w, _, _)| total.less(w)) {
                    chosen = Some((total, m, own));
                }
            }
            if let Some((w, m, own)) = chosen {
                if let Some(slot) = weight.get_mut(at(i, k)) {
                    *slot = w;
                }
                if let Some(slot) = best.get_mut(at(i, k)) {
                    *slot = m;
                }
                if let Some(slot) = normal.get_mut(at(i, k)) {
                    *slot = own;
                }
            }
        }
    }
    // Every fill of this rim lays a chord on an edge the mesh has: it would cross the mesh there
    // and give that edge a third facet, so the hole stays open.
    if weight
        .get(at(0, n - 1))
        .is_none_or(|w| w.bend >= CROSSING - SAME_BEND)
    {
        return Ok(Vec::new());
    }
    let mut fill = Vec::new();
    let mut spans = vec![(0, n - 1)];
    while let Some((i, k)) = spans.pop() {
        if k < i + 2 {
            continue;
        }
        let Some(&m) = best.get(at(i, k)) else {
            continue;
        };
        if m == usize::MAX {
            continue;
        }
        fill.push([corner(i), corner(m), corner(k)]);
        spans.push((i, m));
        spans.push((m, k));
    }
    Ok(fill)
}

/// A large hole's loop of corners filled one ear at a time: of the corners where the rim turns
/// inward (seen along the hole's mean normal), with no other corner of the rim in their ear and
/// no edge of the mesh along its new side, the one where the rim turns most sharply is cut off
/// with the triangle over it and its two neighbours, until three are left. Only corners where the
/// rim turns back can lie in an ear, so only they are looked at. A rim that runs out of such ears
/// (it folds over itself, or every ear would cross the mesh) is left open. The checks are charged
/// to `work`, against [`MOST_FILL_WORK`].
fn by_ears(
    points: &[V3],
    hole: &[u32],
    edges: &HashMap<(u32, u32), u32>,
    work: &mut u64,
    stop: &dyn Fn() -> Result<(), RepairError>,
) -> Result<Vec<Tri>, RepairError> {
    let n = hole.len();
    let corner = |i: usize| hole.get(i).copied().unwrap_or(0);
    let Some(at) = hole
        .iter()
        .map(|c| points.get(*c as usize).copied())
        .collect::<Option<Vec<V3>>>()
    else {
        return Ok(Vec::new());
    };
    // Worked in a frame at the first rim corner, so a rim far from the origin keeps its area.
    let base = at.first().copied().unwrap_or([0.0; 3]);
    let at: Vec<V3> = at.iter().map(|p| sub(*p, base)).collect();
    let point = |i: usize| at.get(i).copied().unwrap_or([0.0; 3]);
    // The hole's mean normal (its vector area), and the rim seen along it.
    let mut total = [0.0; 3];
    for i in 0..n {
        let next = if i + 1 == n { 0 } else { i + 1 };
        let c = cross(point(i), point(next));
        total = [total[0] + c[0], total[1] + c[1], total[2] + c[2]];
    }
    let Some(normal) = unit(total) else {
        return Ok(Vec::new());
    };
    let axis = if normal[0].abs() < 0.6 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let Some(u) = unit(cross(axis, normal)) else {
        return Ok(Vec::new());
    };
    let v = cross(normal, u);
    let flat: Vec<[f64; 2]> = at.iter().map(|p| [dot(*p, u), dot(*p, v)]).collect();
    let q = |i: usize| flat.get(i).copied().unwrap_or([0.0; 2]);
    let twice = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
        (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
    };
    // Turns under this (twice an area, mm²) are straight: a corner there is no ear.
    let tiny = {
        let mut low = [f64::INFINITY; 2];
        let mut high = [f64::NEG_INFINITY; 2];
        for p in &flat {
            low = [low[0].min(p[0]), low[1].min(p[1])];
            high = [high[0].max(p[0]), high[1].max(p[1])];
        }
        let size = (high[0] - low[0]).max(high[1] - low[1]);
        (size * size * 1e-12).max(f64::MIN_POSITIVE)
    };
    let angle = |a: usize, b: usize, c: usize| {
        let (u, v) = (sub(point(a), point(b)), sub(point(c), point(b)));
        let lengths = (dot(u, u) * dot(v, v)).sqrt();
        if lengths <= 0.0 {
            std::f64::consts::PI
        } else {
            det::acos((dot(u, v) / lengths).clamp(-1.0, 1.0))
        }
    };
    // The ring as it shrinks: each corner's neighbours still on it.
    let mut before: Vec<usize> = (0..n)
        .map(|i| if i == 0 { n.saturating_sub(1) } else { i - 1 })
        .collect();
    let mut after: Vec<usize> = (0..n).map(|i| if i + 1 == n { 0 } else { i + 1 }).collect();
    let around = |i: usize, before: &[usize], after: &[usize]| {
        (
            before.get(i).copied().unwrap_or(i),
            after.get(i).copied().unwrap_or(i),
        )
    };
    // Corners where the rim does not turn inward: only they can lie in an ear.
    let mut back: BTreeSet<usize> = (0..n)
        .filter(|i| {
            let (b, a) = around(*i, &before, &after);
            twice(q(b), q(*i), q(a)) <= tiny
        })
        .collect();
    // The angle of corner `i` as an ear, if it is one. Each containment check is one unit of
    // `work`, charged before it is made: past the limit the fill refuses, and Cancel is
    // checked every `POLL_CHECKS` units, however the checks fall between corners.
    let ear = |i: usize,
               before: &[usize],
               after: &[usize],
               back: &BTreeSet<usize>,
               work: &mut u64|
     -> Result<Option<f64>, RepairError> {
        let (b, a) = around(i, before, after);
        let (pb, pi, pa) = (q(b), q(i), q(a));
        if twice(pb, pi, pa) <= tiny || edges.contains_key(&key(corner(b), corner(a))) {
            return Ok(None);
        }
        for m in back {
            *work = work.saturating_add(1);
            if *work > MOST_FILL_WORK {
                return Err(RepairError::Limit);
            }
            if *work & (POLL_CHECKS - 1) == 0 {
                stop()?;
            }
            if *m != b
                && *m != a
                && *m != i
                && twice(pb, pi, q(*m)) >= 0.0
                && twice(pi, pa, q(*m)) >= 0.0
                && twice(pa, pb, q(*m)) >= 0.0
            {
                return Ok(None);
            }
        }
        Ok(Some(angle(b, i, a)))
    };
    // Ears by angle (an angle in [0, π] orders as its bits do), then corner.
    let mut ears: BTreeSet<(u64, usize)> = BTreeSet::new();
    let mut ear_of: Vec<Option<u64>> = vec![None; n];
    stop()?;
    for i in 0..n {
        if let Some(angle) = ear(i, &before, &after, &back, work)? {
            ears.insert((angle.to_bits(), i));
            if let Some(slot) = ear_of.get_mut(i) {
                *slot = Some(angle.to_bits());
            }
        }
    }
    if *work > MOST_FILL_WORK {
        return Err(RepairError::Limit);
    }
    let mut left = n;
    // A corner still on the ring, where the last three are read from.
    let mut on_ring = 0;
    let mut fill = Vec::new();
    while left > 3 {
        if fill.len() % 1024 == 0 {
            stop()?;
        }
        let Some((_, tip)) = ears.pop_first() else {
            return Ok(Vec::new());
        };
        if let Some(slot) = ear_of.get_mut(tip) {
            *slot = None;
        }
        let (b, a) = around(tip, &before, &after);
        fill.push([corner(b), corner(tip), corner(a)]);
        left -= 1;
        on_ring = b;
        back.remove(&tip);
        if let Some(slot) = after.get_mut(b) {
            *slot = a;
        }
        if let Some(slot) = before.get_mut(a) {
            *slot = b;
        }
        // The tip's neighbours have a new corner next to them: whether they turn inward, and
        // are ears, is worked out again.
        for c in [b, a] {
            let (cb, ca) = around(c, &before, &after);
            if twice(q(cb), q(c), q(ca)) > tiny {
                back.remove(&c);
            } else {
                back.insert(c);
            }
            if let Some(old) = ear_of.get(c).copied().flatten() {
                ears.remove(&(old, c));
            }
            let now = ear(c, &before, &after, &back, work)?.map(f64::to_bits);
            if let Some(bits) = now {
                ears.insert((bits, c));
            }
            if let Some(slot) = ear_of.get_mut(c) {
                *slot = now;
            }
        }
        if *work > MOST_FILL_WORK {
            return Err(RepairError::Limit);
        }
    }
    let (x, z) = around(on_ring, &before, &after);
    if twice(q(x), q(on_ring), q(z)) <= tiny {
        return Ok(Vec::new());
    }
    fill.push([corner(x), corner(on_ring), corner(z)]);
    Ok(fill)
}

/// The edge-connected piece of each triangle, as the index of one triangle of it.
fn pieces(tris: &[Tri]) -> Vec<usize> {
    pieces_joining(tris, |_| true)
}

fn pieces_joining(tris: &[Tri], joins: impl Fn((u32, u32)) -> bool) -> Vec<usize> {
    let mut group: Vec<usize> = (0..tris.len()).collect();
    let mut first: HashMap<(u32, u32), usize> = HashMap::new();
    for (index, t) in tris.iter().enumerate() {
        for (a, b) in sides(*t) {
            let side = key(a, b);
            if !joins(side) {
                continue;
            }
            if let Some(&other) = first.get(&side) {
                let (x, y) = (root(&mut group, index), root(&mut group, other));
                if let Some(slot) = group.get_mut(x) {
                    *slot = y;
                }
            } else {
                first.insert(side, index);
            }
        }
    }
    (0..tris.len()).map(|i| root(&mut group, i)).collect()
}

/// A conservative diagnosis, not a repair: fuse only exactly coincident STL corners, then
/// follow facets across ordinary edges. Each resulting piece must close with opposite edge uses
/// even on the shared edges. Reject open meshes, odd edge counts and duplicate facets rather than
/// guessing which facets belong to a shell.
fn shells_sharing_edges(
    positions: &[V3],
    triangles: &[Tri],
    cancelled: &dyn Fn() -> bool,
) -> Result<bool, RepairError> {
    if cancelled() {
        return Err(RepairError::Cancelled);
    }
    let same = same_points(positions)?;
    let mut exact = Vec::new();
    exact
        .try_reserve_exact(triangles.len())
        .map_err(|_| RepairError::Limit)?;
    let mut uses = HashMap::<_, u8>::new();
    uses.try_reserve(triangles.len().saturating_mul(3))
        .map_err(|_| RepairError::Limit)?;
    for (i, t) in triangles.iter().enumerate() {
        if i % 1024 == 0 && cancelled() {
            return Err(RepairError::Cancelled);
        }
        let t = t.map(|c| same.get(c as usize).copied().unwrap_or(c));
        for (a, b) in sides(t) {
            let count = uses.entry(key(a, b)).or_default();
            if *count == 4 {
                return Ok(false);
            }
            *count += 1;
        }
        exact.push(t);
    }
    drop(same);
    if !uses.values().any(|&count| count == 4)
        || uses.values().any(|&count| !matches!(count, 2 | 4))
    {
        return Ok(false);
    }
    let mut groups = pieces_joining(&exact, |side| uses.get(&side) == Some(&2));

    // Removing a shared rim may also split a cap from the rest of its own shell. If two
    // of a shared edge's four facets already lie in one piece, only the other two may
    // be joined. Decide all these joins from the original groups before applying any.
    let mut contacts = HashMap::<_, Vec<usize>>::new();
    contacts
        .try_reserve(uses.values().filter(|&&count| count == 4).count())
        .map_err(|_| RepairError::Limit)?;
    for (&triangle, &group) in exact.iter().zip(&groups) {
        for (a, b) in sides(triangle) {
            let side = key(a, b);
            if uses.get(&side) == Some(&4) {
                contacts.entry(side).or_default().push(group);
            }
        }
    }
    drop(uses);
    for (i, mut groups_at_edge) in contacts.into_values().enumerate() {
        if i % 1024 == 0 && cancelled() {
            return Err(RepairError::Cancelled);
        }
        groups_at_edge.sort_unstable();
        let join = match groups_at_edge.as_slice() {
            [a, b, c, d] if a == b && b != c && c == d => continue,
            [a, b, c, d] if a == b && b != c && c != d => (c, d),
            [a, b, c, d] if a != b && b == c && c != d => (a, d),
            [a, b, c, d] if a != b && b != c && c == d => (a, b),
            _ => return Ok(false),
        };
        let a = root(&mut groups, *join.0);
        let b = root(&mut groups, *join.1);
        if let Some(parent) = groups.get_mut(a) {
            *parent = b;
        }
    }

    let mut facets = std::collections::HashSet::new();
    let mut pairs = HashMap::new();
    facets
        .try_reserve(exact.len())
        .map_err(|_| RepairError::Limit)?;
    pairs
        .try_reserve(exact.len().saturating_mul(2))
        .map_err(|_| RepairError::Limit)?;
    for (i, &triangle) in exact.iter().enumerate() {
        if i % 1024 == 0 && cancelled() {
            return Err(RepairError::Cancelled);
        }
        let group = root(&mut groups, i);
        let [a, b, c] = triangle;
        if area_vector(positions, a, b, c) == [0.0; 3] || !facets.insert(sorted_tri(triangle)) {
            return Ok(false);
        }
        for (a, b) in sides(triangle) {
            let pending = pairs.entry((key(a, b), group));
            let forward = a < b;
            match pending {
                std::collections::hash_map::Entry::Vacant(new) => {
                    new.insert(Some(forward));
                }
                std::collections::hash_map::Entry::Occupied(mut old) => {
                    if *old.get() != Some(!forward) {
                        return Ok(false);
                    }
                    old.insert(None);
                }
            }
        }
    }
    Ok(pairs.values().all(Option::is_none))
}

/// The edges along which `triangles` over `positions`, one closed surface, touches itself
/// (#33929): with only exactly coincident corners made one, every edge has two facets running
/// opposite ways, but these, which have four, two running each way. How many there are and the
/// ends of the first ([`RepairReport::first_pinched_edge`]); `None` for any other input (an open
/// edge, an edge of three or of more than four facets, facets wound against each other, a facet
/// of no area or one given twice).
fn pinched_edges(
    positions: &[V3],
    triangles: &[Tri],
    cancelled: &dyn Fn() -> bool,
) -> Result<Option<(usize, [V3; 2])>, RepairError> {
    if cancelled() {
        return Err(RepairError::Cancelled);
    }
    let same = same_points(positions)?;
    // Each edge's facets running from its lower-numbered corner and back.
    let mut uses = HashMap::<(u32, u32), [u8; 2]>::new();
    uses.try_reserve(triangles.len().saturating_mul(3))
        .map_err(|_| RepairError::Limit)?;
    let mut facets = std::collections::HashSet::new();
    facets
        .try_reserve(triangles.len())
        .map_err(|_| RepairError::Limit)?;
    let mut welded = Vec::new();
    welded
        .try_reserve(triangles.len())
        .map_err(|_| RepairError::Limit)?;
    for (i, t) in triangles.iter().enumerate() {
        if i % 1024 == 0 && cancelled() {
            return Err(RepairError::Cancelled);
        }
        let t = t.map(|c| same.get(c as usize).copied().unwrap_or(c));
        welded.push(t);
        let [a, b, c] = t;
        if area_vector(positions, a, b, c) == [0.0; 3] || !facets.insert(sorted_tri(t)) {
            return Ok(None);
        }
        for (a, b) in sides(t) {
            let count = uses.entry(key(a, b)).or_default();
            let way = usize::from(a > b);
            match count.get_mut(way) {
                Some(n) if *n < 2 => *n += 1,
                _ => return Ok(None),
            }
        }
    }
    let mut pinched = Vec::new();
    for (&(a, b), &[forth, back]) in &uses {
        match (forth, back) {
            (1, 1) => {}
            (2, 2) => pinched.push((a, b)),
            _ => return Ok(None),
        }
    }
    // One surface, not shells meeting along edges: its facets are all joined across edges of
    // two facets (union-find, by facet).
    let mut parent: Vec<usize> = (0..welded.len()).collect();
    let mut across = HashMap::<(u32, u32), usize>::new();
    across
        .try_reserve(welded.len().saturating_mul(2))
        .map_err(|_| RepairError::Limit)?;
    for (i, &t) in welded.iter().enumerate() {
        if i % 1024 == 0 && cancelled() {
            return Err(RepairError::Cancelled);
        }
        for (a, b) in sides(t) {
            let k = key(a, b);
            if uses.get(&k) != Some(&[1, 1]) {
                continue;
            }
            if let Some(j) = across.remove(&k) {
                let (ri, rj) = (root(&mut parent, i), root(&mut parent, j));
                if let Some(slot) = parent.get_mut(ri) {
                    *slot = rj;
                }
            } else {
                across.insert(k, i);
            }
        }
    }
    let one = root(&mut parent, 0);
    if (1..welded.len()).any(|i| root(&mut parent, i) != one) {
        return Ok(None);
    }
    let at = |c: u32| positions.get(c as usize).copied();
    let first = pinched
        .iter()
        .filter_map(|&(a, b)| {
            let (p, q) = (at(a)?, at(b)?);
            Some(if cmp_point(&p, &q).is_le() {
                [p, q]
            } else {
                [q, p]
            })
        })
        .min_by(|x, y| cmp_point(&x[0], &y[0]).then_with(|| cmp_point(&x[1], &y[1])));
    Ok(first.map(|first| (pinched.len(), first)))
}

/// Why the repair refuses when the weld does: a limit stays a limit (the weld could not reserve
/// its buffers, or ran out of corner numbers), and only invalid input is invalid.
fn weld_refused(why: &Refusal) -> RepairError {
    match why {
        Refusal::Limit => RepairError::Limit,
        Refusal::Invalid => RepairError::Invalid,
    }
}

/// The closed pieces of some triangles (every edge of a piece has two of them), but for a
/// sheet doubled onto its own back (a fin of no thickness, flat or bent: each facet given
/// again over the same three corners the other way), which the repair takes out on purpose.
/// No measure of size decides: a needle however thin, wherever it lies, is followed.
struct Closed {
    /// The triangles of each piece, by index.
    members: Vec<Vec<usize>>,
}

fn closed_pieces(points: &[V3], tris: &[Tri]) -> Closed {
    let piece = pieces(tris);
    let measured = measure(points, tris, &piece);
    let sorted = |mut t: Tri| {
        t.sort_unstable();
        t
    };
    // How many facets over each three corners look each way, by the way they run round them
    // sorted.
    let mut ways: HashMap<Tri, (usize, usize)> = HashMap::new();
    for t in tris {
        let s = sorted(*t);
        let entry = ways.entry(s).or_default();
        if sides(*t).contains(&(s[0], s[1])) {
            entry.0 += 1;
        } else {
            entry.1 += 1;
        }
    }
    let mut doubled: BTreeMap<usize, bool> = BTreeMap::new();
    for (t, of) in tris.iter().zip(&piece) {
        let paired = ways.get(&sorted(*t)).is_some_and(|(f, b)| f == b);
        let slot = doubled.entry(*of).or_insert(true);
        *slot = *slot && paired;
    }
    let mut found: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (index, of) in piece.iter().enumerate() {
        let closed = measured.get(of).is_some_and(|p| !p.open);
        if closed && doubled.get(of) == Some(&false) {
            found.entry(*of).or_default().push(index);
        }
    }
    Closed {
        members: found.into_values().collect(),
    }
}

/// The pieces (each by its facets, as indices into `tris`) that would have fewer than four
/// facets of their own left when every corner `c` of `tris` becomes `to(c)` (a weld or a merge) and the facets
/// then given twice are put right as [`drop_doubles`] does: two of a facet's corners made one
/// take it out, and copies over the same three corners cancel one each way, one of those left
/// staying. A piece keeps a facet of its own only where one of its facets stays: its corners
/// still apart, and it is the copy [`drop_doubles`] keeps (the first that looks the way the
/// copies over its corners come to). Each facet is followed from the piece it was given in, so
/// no other piece's facet, however its corners are moved or wherever it comes in the facets,
/// can stand in for a piece that is gone. A piece needs four facets of its own left, and at
/// least half the volume it enclosed over `before`, now over `after`, the same way round. The
/// volume is taken over `oriented`: the same facets, each piece turned one way.
///
/// One pass over the facets and one over the pieces' facets: the work grows with the facets.
fn lost_to_map(
    before: &[V3],
    after: &[V3],
    tris: &[Tri],
    oriented: &[Tri],
    members: &[Vec<usize>],
    to: &dyn Fn(u32) -> u32,
) -> Vec<usize> {
    if members.is_empty() {
        return Vec::new();
    }
    let sorted = |mut t: Tri| {
        t.sort_unstable();
        t
    };
    // Whether a facet runs round its sorted corners the way they are sorted.
    let forward = |t: Tri| {
        let s = sorted(t);
        sides(t).contains(&(s[0], s[1]))
    };
    let moved = |t: &Tri| {
        let m = t.map(to);
        (m[0] != m[1] && m[1] != m[2] && m[2] != m[0]).then_some(m)
    };
    // How many copies over each three corners look each way, once moved.
    let mut count: HashMap<Tri, (usize, usize)> = HashMap::new();
    for m in tris.iter().filter_map(moved) {
        let entry = count.entry(sorted(m)).or_default();
        if forward(m) {
            entry.0 += 1;
        } else {
            entry.1 += 1;
        }
    }
    // Which way the one copy kept looks, if any is; as in `drop_doubles`, the first copy that
    // looks that way, in the facets' order (the weld and a merge keep it), is the one kept.
    let mut keep: HashMap<Tri, Option<bool>> = count
        .into_iter()
        .map(|(t, (f, b))| (t, (f != b).then_some(f > b)))
        .collect();
    let mut kept = vec![false; tris.len()];
    for (slot, t) in kept.iter_mut().zip(tris) {
        let Some(m) = moved(t) else {
            continue;
        };
        if let Some(way) = keep.get_mut(&sorted(m)) {
            if *way == Some(forward(m)) {
                *way = None;
                *slot = true;
            }
        }
    }
    // The volume a piece's facets enclose about `origin`, over `points`, each corner `c` taken
    // as `name(c)`. A closed piece stays a closed chain of facets when its corners move (a
    // facet two of whose corners become one encloses nothing), so this is the volume it holds
    // after the map, whatever other pieces it comes to touch.
    let enclosed = |facets: &[usize], points: &[V3], name: &dyn Fn(u32) -> u32, origin: V3| {
        facets
            .iter()
            .filter_map(|i| oriented.get(*i))
            .map(|t| {
                let [Some(a), Some(b), Some(c)] = t.map(|x| points.get(name(x) as usize)) else {
                    return 0.0;
                };
                dot(sub(*a, origin), cross(sub(*b, origin), sub(*c, origin))) / 6.0
            })
            .sum::<f64>()
    };
    members
        .iter()
        .enumerate()
        .filter(|(_, facets)| {
            // Fewer than four facets enclose nothing: a piece left with fewer is gone too (what
            // is left of it is an open scrap, which the pass takes out as debris).
            let own = facets
                .iter()
                .filter(|i| kept.get(**i).copied().unwrap_or(false))
                .count();
            // A piece flattened (its far corners moved onto near ones, its facets left in
            // pairs over the same plane) keeps its facets and loses what they enclose. The
            // map moves no corner farther than [`FOLD_MOVE`], so a piece that was a solid keeps
            // most of its volume; one left with less than half of it, or turned inside out,
            // was not a solid at this scale and is held as given.
            let origin = facets
                .first()
                .and_then(|i| tris.get(*i))
                .and_then(|t| before.get(t[0] as usize))
                .copied()
                .unwrap_or([0.0; 3]);
            let was = enclosed(facets, before, &|c| c, origin);
            let is = enclosed(facets, after, to, origin);
            own < 4 || !(is * was > 0.0 && is.abs() >= was.abs() / 2.0)
        })
        .map(|(p, _)| p)
        .collect()
}

/// What each piece holds: its area, its signed volume (about its first corner), and whether it
/// has an edge without two triangles.
#[derive(Clone, Copy, Default)]
struct Piece {
    area: f64,
    volume: f64,
    open: bool,
    origin: Option<V3>,
}

fn measure(points: &[V3], tris: &[Tri], piece: &[usize]) -> BTreeMap<usize, Piece> {
    let uses = edge_uses(tris);
    let mut out: BTreeMap<usize, Piece> = BTreeMap::new();
    for (t, of) in tris.iter().zip(piece) {
        let entry = out.entry(*of).or_default();
        let [Some(&a), Some(&b), Some(&c)] = t.map(|i| points.get(i as usize)) else {
            continue;
        };
        let o = *entry.origin.get_or_insert(a);
        let n = cross(sub(b, a), sub(c, a));
        entry.area += dot(n, n).sqrt() / 2.0;
        entry.volume += dot(sub(a, o), cross(sub(b, o), sub(c, o))) / 6.0;
        entry.open |= sides(*t)
            .iter()
            .any(|(x, y)| uses.get(&key(*x, *y)) != Some(&2));
    }
    out
}

/// Which triangles are in a piece that encloses nothing: a sheet doubled onto its own back.
/// Such a piece is flat: its fill's corners are the sheet's own, so every corner lies in the
/// plane of its largest facet up to the rounding of the coordinates themselves ([`ROUNDING`]
/// units in the last place of the largest coordinate in play). A solid, however thin and wide,
/// that a double can tell from flat keeps its fill: there is no thickness, and no ratio of
/// thickness to width, below which a solid is taken for a sheet.
fn flat_pieces(points: &[V3], tris: &[Tri]) -> Vec<bool> {
    let piece = pieces(tris);
    // Each piece's largest facet: its plane (a corner and the unit normal) and its area.
    let mut plane: BTreeMap<usize, (f64, V3, V3)> = BTreeMap::new();
    for (t, of) in tris.iter().zip(&piece) {
        let doubled = area_vector(points, t[0], t[1], t[2]);
        let area = dot(doubled, doubled);
        let (Some(n), Some(&origin)) = (unit(doubled), points.get(t[0] as usize)) else {
            continue;
        };
        if plane.get(of).is_none_or(|(a, _, _)| area > *a) {
            plane.insert(*of, (area, origin, n));
        }
    }
    let mut off: BTreeSet<usize> = BTreeSet::new();
    for (t, of) in tris.iter().zip(&piece) {
        let Some(&(_, origin, n)) = plane.get(of) else {
            continue;
        };
        if t.iter().any(|c| {
            points.get(*c as usize).is_none_or(|p| {
                let d = sub(*p, origin);
                let size = p
                    .iter()
                    .chain(&origin)
                    .fold(dot(d, d).sqrt(), |m, x| m.max(x.abs()));
                dot(d, n).abs() > ROUNDING * f64::EPSILON * size
            })
        }) {
            off.insert(*of);
        }
    }
    piece
        .iter()
        .map(|of| plane.contains_key(of) && !off.contains(of))
        .collect()
}

/// How far a corner of a flat piece may lie off its plane, in units of a double's rounding
/// (`f64::EPSILON`) times the largest coordinate in play: what rounding the corners, the
/// plane's normal and the distance to it can add up to. The conversion resolves about as
/// much: 10⁸ mm from the origin (a rounding unit of 0.022 nm, so a bound of 0.18 nm) it builds
/// a tetrahedron 10,000 mm wide and 0.2 nm high as four faces, and one 0.1 nm high as three.
const ROUNDING: f64 = 8.0;

/// Facets thinner than this (mm: their least height) are slivers: no printer or mill makes them,
/// and a solid built over them fails its checks, as their plane is lost in rounding (#25209).
pub const SLIVER: f64 = 1e-4;
/// Most rounds of [`remove_slivers`]: a facet takes part in one change a round.
const MOST_SLIVER_ROUNDS: usize = 8;

/// What is wrong with a sliver, and what puts it right.
enum Sliver {
    /// Two corners (nearer than [`FOLD_MOVE`]) where one should be: `from` is merged into `to`.
    Needle { from: u32, to: u32 },
    /// Corner `c` lies on the long edge from `a` to `b`, all but: the facet goes, and the one
    /// across that edge is split at `c`.
    Cap { a: u32, b: u32, c: u32 },
}

/// Whether facet `t` is a sliver, and of which kind.
fn sliver(points: &[V3], t: Tri) -> Option<Sliver> {
    let at = |i: u32| points.get(i as usize).copied();
    let sides = sides(t);
    let mut longest: Option<(f64, usize)> = None;
    let mut shortest: Option<(f64, usize)> = None;
    for (k, (a, b)) in sides.iter().enumerate() {
        let d = sub(at(*b)?, at(*a)?);
        let length = dot(d, d).sqrt();
        if longest.is_none_or(|(l, _)| length > l) {
            longest = Some((length, k));
        }
        if shortest.is_none_or(|(l, _)| length < l) {
            shortest = Some((length, k));
        }
    }
    let ((long, k), (short, j)) = (longest?, shortest?);
    let (a, b) = *sides.get(k)?;
    let c = *t.get((k + 2) % 3)?;
    let normal = cross(sub(at(b)?, at(a)?), sub(at(c)?, at(a)?));
    if long <= 0.0 || dot(normal, normal).sqrt() / long >= SLIVER {
        return None;
    }
    if short < FOLD_MOVE {
        let (x, y) = *sides.get(j)?;
        return Some(Sliver::Needle {
            from: x.max(y),
            to: x.min(y),
        });
    }
    Some(Sliver::Cap { a, b, c })
}

/// Whether facet `after`, made from `before`, faces the same way and is no sliver: a change that
/// fails this would turn a facet over or leave a sliver for the next round to undo.
fn stays_clean(points: &[V3], before: Tri, after: Tri) -> bool {
    let (old, new) = (
        area_vector(points, before[0], before[1], before[2]),
        area_vector(points, after[0], after[1], after[2]),
    );
    let longest = sides(after)
        .iter()
        .filter_map(|(a, b)| {
            let (p, q) = (points.get(*a as usize)?, points.get(*b as usize)?);
            Some(dot(sub(*q, *p), sub(*q, *p)).sqrt())
        })
        .fold(0.0, f64::max);
    dot(old, new) > 0.0 && longest > 0.0 && dot(new, new).sqrt() / longest >= SLIVER
}

/// Slivers (facets thinner than [`SLIVER`]) taken out of the mesh without moving its surface by
/// more than the sliver is thin, or, where two corners are nearer than [`FOLD_MOVE`], than they
/// are apart: a cap (a corner all but on the opposite edge) goes with the facet across its
/// long edge, whose quadrilateral is split again at that corner; a needle (two corners all but
/// one) has its short edge collapsed, where that keeps every edge to two facets (the link
/// condition: the corners next to both ends of the edge are the two across it). Each facet split
/// at a cap's corner is recorded in `splits` with its two pieces, as [`split_at_corners`] records
/// its splits, and each facet a collapse moves with the facet it became, so [`by_nesting`] still
/// counts it; the cap itself goes, and is not recorded.
/// Returns how many slivers went. `stop` is asked before each sliver: where thousands of facets
/// meet at one corner, weighing one sliver there goes through them all, which is charged to
/// `work` ([`NEEDLE_FACET_WORK`]).
fn remove_slivers(
    points: &[V3],
    tris: &mut Vec<Tri>,
    reach: &mut [f64],
    dropped: &mut usize,
    splits: &mut Vec<(Tri, Tri)>,
    work: &mut u64,
    stop: &dyn Fn() -> Result<(), RepairError>,
) -> Result<usize, RepairError> {
    let mut removed = 0;
    for _ in 0..MOST_SLIVER_ROUNDS {
        let found: Vec<(usize, Sliver)> = tris
            .iter()
            .enumerate()
            .filter_map(|(i, t)| sliver(points, *t).map(|s| (i, s)))
            .collect();
        if found.is_empty() {
            break;
        }
        let uses = edge_uses(tris);
        let mut along: HashMap<(u32, u32), usize> = HashMap::new();
        let mut around: HashMap<u32, Vec<usize>> = HashMap::new();
        for (i, t) in tris.iter().enumerate() {
            for (a, b) in sides(*t) {
                along.insert((a, b), i);
            }
            for c in t {
                around.entry(*c).or_default().push(i);
            }
        }
        let neighbours = |v: u32| -> BTreeSet<u32> {
            around
                .get(&v)
                .into_iter()
                .flatten()
                .filter_map(|f| tris.get(*f))
                .flatten()
                .copied()
                .filter(|c| *c != v)
                .collect()
        };
        let mut touched = vec![false; tris.len()];
        let mut gone = vec![false; tris.len()];
        let mut added: Vec<Tri> = Vec::new();
        let mut renamed: HashMap<u32, u32> = HashMap::new();
        // The diagonals caps took this round: `uses` is from its start, so a second cap on the
        // same diagonal would not be seen there and would give it four facets.
        let mut diagonals: BTreeSet<(u32, u32)> = BTreeSet::new();
        let mut changed = 0;
        for (i, shape) in found {
            stop()?;
            if touched.get(i).copied().unwrap_or(true) {
                continue;
            }
            match shape {
                Sliver::Needle { from, to } => {
                    let faces: Vec<usize> = around
                        .get(&from)
                        .into_iter()
                        .chain(around.get(&to))
                        .flatten()
                        .copied()
                        .collect();
                    if faces
                        .iter()
                        .any(|f| touched.get(*f).copied().unwrap_or(true))
                    {
                        continue;
                    }
                    let round = u64::try_from(faces.len()).unwrap_or(u64::MAX);
                    *work = work.saturating_add(round.saturating_mul(NEEDLE_FACET_WORK));
                    if *work > MOST_FILL_WORK {
                        return Err(RepairError::Limit);
                    }
                    // The corners across the edge, one per facet on it.
                    let across: BTreeSet<u32> = faces
                        .iter()
                        .filter_map(|f| tris.get(*f))
                        .filter(|t| t.contains(&from) && t.contains(&to))
                        .flatten()
                        .copied()
                        .filter(|c| *c != from && *c != to)
                        .collect();
                    let common: BTreeSet<u32> = neighbours(from)
                        .intersection(&neighbours(to))
                        .copied()
                        .collect();
                    if uses.get(&key(from, to)) != Some(&2) || across.len() != 2 || common != across
                    {
                        continue;
                    }
                    // The link condition on edges too: an edge across from both ends (a facet
                    // over it at each end) would leave two copies of one facet, looking apart.
                    let link = |v: u32, other: u32| -> BTreeSet<(u32, u32)> {
                        around
                            .get(&v)
                            .into_iter()
                            .flatten()
                            .filter_map(|f| tris.get(*f))
                            .filter(|t| !t.contains(&other))
                            .filter_map(|t| {
                                let rest: Vec<u32> =
                                    t.iter().copied().filter(|c| *c != v).collect();
                                match rest[..] {
                                    [x, y] => Some(key(x, y)),
                                    _ => None,
                                }
                            })
                            .collect()
                    };
                    if !link(from, to).is_disjoint(&link(to, from)) {
                        continue;
                    }
                    // Every facet that stays keeps facing its way and is no sliver after.
                    let clean = around
                        .get(&from)
                        .into_iter()
                        .flatten()
                        .filter_map(|f| tris.get(*f))
                        .filter(|t| !t.contains(&to))
                        .all(|t| {
                            let moved = t.map(|c| if c == from { to } else { c });
                            stays_clean(points, *t, moved)
                        });
                    if !clean {
                        continue;
                    }
                    // The facets at `from` go to `to`: no corner given may end farther than
                    // FOLD_MOVE from where it was, over all collapses and merges together.
                    let (Some(&pf), Some(&pt)) =
                        (points.get(from as usize), points.get(to as usize))
                    else {
                        continue;
                    };
                    let far = dot(sub(pf, pt), sub(pf, pt)).sqrt()
                        + reach.get(from as usize).copied().unwrap_or(0.0);
                    if far > FOLD_MOVE {
                        continue;
                    }
                    if let Some(slot) = reach.get_mut(to as usize) {
                        *slot = slot.max(far);
                    }
                    for f in faces {
                        if let Some(slot) = touched.get_mut(f) {
                            *slot = true;
                        }
                    }
                    renamed.insert(from, to);
                    changed += 1;
                }
                Sliver::Cap { a, b, c } => {
                    let Some(&n) = along.get(&(b, a)) else {
                        continue;
                    };
                    let Some(&other) = tris.get(n) else {
                        continue;
                    };
                    let Some(&d) = other.iter().find(|x| **x != a && **x != b) else {
                        continue;
                    };
                    if n == i
                        || touched.get(n).copied().unwrap_or(true)
                        || uses.get(&key(a, b)) != Some(&2)
                        || d == c
                        || uses.contains_key(&key(c, d))
                        || diagonals.contains(&key(c, d))
                        || !stays_clean(points, other, [b, c, d])
                        || !stays_clean(points, other, [c, a, d])
                    {
                        continue;
                    }
                    for f in [i, n] {
                        if let Some(slot) = touched.get_mut(f) {
                            *slot = true;
                        }
                        if let Some(slot) = gone.get_mut(f) {
                            *slot = true;
                        }
                    }
                    added.push([b, c, d]);
                    added.push([c, a, d]);
                    // `other` runs b to a, so both pieces run round its way.
                    splits.push((other, [b, c, d]));
                    splits.push((other, [c, a, d]));
                    diagonals.insert(key(c, d));
                    // The sliver goes; its neighbour is split, not taken out.
                    *dropped += 1;
                    changed += 1;
                }
            }
        }
        if changed == 0 {
            break;
        }
        removed += changed;
        let mut index = 0;
        tris.retain(|_| {
            let keep = !gone.get(index).copied().unwrap_or(false);
            index += 1;
            keep
        });
        for t in tris.iter_mut() {
            let before = *t;
            for c in t.iter_mut() {
                if let Some(to) = renamed.get(c) {
                    *c = *to;
                }
            }
            // A facet a collapse moved is recorded as it became, so step 7 follows it over the
            // corners as they were at each split; one left with a corner twice goes.
            let [a, b, c] = *t;
            if *t != before && a != b && b != c && c != a {
                splits.push((before, *t));
            }
        }
        // The two facets on a collapsed edge are left with a corner twice.
        let before = tris.len();
        tris.retain(|[a, b, c]| a != b && b != c && c != a);
        *dropped += before - tris.len();
        tris.extend(added);
    }
    Ok(removed)
}

/// Most rings of facets round a fold [`unfold`] takes into the flat patch it lays again.
const MOST_FOLD_RINGS: usize = 6;
/// Most facets in one such patch.
const MOST_PATCH: usize = 256;

/// Facets that lie in one plane (within [`SLIVER`]) with a neighbour across an edge but look the
/// other way: the surface folds back on itself in that plane, overlapping itself (#25209). The
/// flat patch round each fold (the facets in that plane, ring by ring, until the patch's rim is
/// one simple loop) is laid again ear by ear over its rim's corners, all facing the way most of
/// the patch faces. The patch is flat, so its shape does not change; corners inside it, which
/// only the folded facets used, are left out. Each facet taken out is recorded in `splits` with
/// each facet laid in its place, turned to run the way it ran (#26940), so [`by_nesting`] still
/// counts its vote on the way its shell was given: once, as the way it looked against the way
/// the new facets look. Returns how many folds were laid flat. `stop` is asked before each.
fn unfold(
    points: &[V3],
    tris: &mut Vec<Tri>,
    dropped: &mut usize,
    splits: &mut Vec<(Tri, Tri)>,
    work: &mut u64,
    stop: &dyn Fn() -> Result<(), RepairError>,
) -> Result<usize, RepairError> {
    let mut unfolded = 0;
    for _ in 0..MOST_SLIVER_ROUNDS {
        let mut along: HashMap<(u32, u32), usize> = HashMap::new();
        for (i, t) in tris.iter().enumerate() {
            for (a, b) in sides(*t) {
                along.insert((a, b), i);
            }
        }
        let at = |i: u32| points.get(i as usize).copied();
        let normal_of = |t: Tri| -> Option<V3> {
            let [a, b, c] = t;
            Some(area_vector(points, a, b, c)).filter(|n| dot(*n, *n) > 0.0)
        };
        // Whether every corner of `t` is within SLIVER of the plane through `origin` along `n`.
        let flat = |t: Tri, origin: V3, n: V3| {
            t.iter()
                .all(|c| at(*c).is_some_and(|p| dot(sub(p, origin), n).abs() <= SLIVER))
        };
        let mut seeds: Vec<(usize, (u32, u32))> = Vec::new();
        for (i, t) in tris.iter().enumerate() {
            let (Some(n), Some(origin)) = (normal_of(*t).and_then(unit), at(t[0])) else {
                continue;
            };
            for (a, b) in sides(*t) {
                let Some(&j) = along.get(&(b, a)) else {
                    continue;
                };
                let Some(&u) = tris.get(j) else {
                    continue;
                };
                let turned = normal_of(u).and_then(unit).is_some_and(|m| dot(m, n) < 0.0);
                if j > i && turned && flat(u, origin, n) {
                    seeds.push((i, key(a, b)));
                }
            }
        }
        if seeds.is_empty() {
            break;
        }
        // Only now, as folds are rare, the maps the patches need.
        let uses = edge_uses(tris);
        let mut around: HashMap<u32, Vec<usize>> = HashMap::new();
        for (i, t) in tris.iter().enumerate() {
            for c in t {
                around.entry(*c).or_default().push(i);
            }
        }
        let seeds: Vec<usize> = seeds
            .into_iter()
            .filter(|(_, edge)| uses.get(edge) == Some(&2))
            .map(|(i, _)| i)
            .collect();
        let mut taken = vec![false; tris.len()];
        let mut gone = vec![false; tris.len()];
        let mut added: Vec<Tri> = Vec::new();
        let mut changed = 0;
        for seed in seeds {
            stop()?;
            if taken.get(seed).copied().unwrap_or(true) {
                continue;
            }
            let Some(&t) = tris.get(seed) else {
                continue;
            };
            let (Some(n), Some(origin)) = (normal_of(t).and_then(unit), at(t[0])) else {
                continue;
            };
            // The patch grows a ring at a time until its rim is one simple loop.
            let mut patch: BTreeSet<usize> = BTreeSet::from([seed]);
            let mut laid = None;
            for _ in 0..MOST_FOLD_RINGS {
                let ring: Vec<usize> = patch
                    .iter()
                    .filter_map(|f| tris.get(*f))
                    .flat_map(|t| sides(*t))
                    .filter_map(|(a, b)| along.get(&(b, a)).copied())
                    .filter(|f| !patch.contains(f))
                    .filter(|f| {
                        !taken.get(*f).copied().unwrap_or(true)
                            && tris.get(*f).is_some_and(|u| flat(*u, origin, n))
                    })
                    .collect();
                if ring.is_empty() || patch.len() + ring.len() > MOST_PATCH {
                    break;
                }
                patch.extend(ring);
                laid = lay_flat(points, tris, &patch, &uses, &around);
                if laid.is_some() {
                    break;
                }
            }
            let Some(fill) = laid else {
                continue;
            };
            for f in &patch {
                if let Some(slot) = taken.get_mut(*f) {
                    *slot = true;
                }
                if let Some(slot) = gone.get_mut(*f) {
                    *slot = true;
                }
            }
            // Each facet taken out is recorded with each new one, below.
            let recorded = (patch.len() as u64).saturating_mul(fill.len() as u64);
            *work = work.saturating_add(recorded.saturating_mul(FOLD_RECORD_WORK));
            if *work > MOST_FILL_WORK {
                return Err(RepairError::Limit);
            }
            // Each facet taken out becomes the facets laid in its place, which all face one
            // way: it is recorded with each of them, turned to run its way (as it looked with
            // them or against them), so its vote follows them through the later passes. One
            // with no area looked neither way and has no vote, as before. A new facet over the
            // same corners as one taken out is not recorded against it: that one votes through
            // the new facet itself, which is where the vote looks first.
            let mut facing = [0.0; 3];
            for [a, b, c] in &fill {
                let n = area_vector(points, *a, *b, *c);
                facing = [facing[0] + n[0], facing[1] + n[1], facing[2] + n[2]];
            }
            for t in patch.iter().filter_map(|f| tris.get(*f)) {
                let [a, b, c] = *t;
                let looks = dot(area_vector(points, a, b, c), facing);
                if looks == 0.0 || !looks.is_finite() {
                    continue;
                }
                for new in &fill {
                    if sorted_tri(*new) == sorted_tri(*t) {
                        continue;
                    }
                    let [p, q, r] = *new;
                    splits.push((*t, if looks > 0.0 { *new } else { [p, r, q] }));
                }
            }
            // The patch laid again has fewer facets where corners inside it are left out.
            *dropped += patch.len().saturating_sub(fill.len());
            added.extend(fill);
            changed += 1;
        }
        if changed == 0 {
            break;
        }
        unfolded += changed;
        let mut index = 0;
        tris.retain(|_| {
            let keep = !gone.get(index).copied().unwrap_or(false);
            index += 1;
            keep
        });
        tris.extend(added);
    }
    Ok(unfolded)
}

/// The flat patch `patch` of `tris` laid again over its rim, if that rim is one simple loop whose
/// corners lie in the plane the patch faces most, the patch folds (some facet in it looks against
/// that plane), every corner inside the patch is used by the patch alone, and ear clipping lays
/// it with every new facet facing that plane and no new edge already in the mesh.
fn lay_flat(
    points: &[V3],
    tris: &[Tri],
    patch: &BTreeSet<usize>,
    uses: &HashMap<(u32, u32), u32>,
    around: &HashMap<u32, Vec<usize>>,
) -> Option<Vec<Tri>> {
    let members: Vec<Tri> = patch.iter().filter_map(|f| tris.get(*f)).copied().collect();
    let mut total = [0.0; 3];
    for [a, b, c] in &members {
        let n = area_vector(points, *a, *b, *c);
        total = [total[0] + n[0], total[1] + n[1], total[2] + n[2]];
    }
    let n = unit(total)?;
    let folds = members
        .iter()
        .any(|[a, b, c]| dot(area_vector(points, *a, *b, *c), n) <= 0.0);
    if !folds {
        return None;
    }
    // The rim: directed edges of the patch whose reverse is not in it.
    let inside: BTreeSet<(u32, u32)> = members.iter().flat_map(|t| sides(*t)).collect();
    let mut next: BTreeMap<u32, u32> = BTreeMap::new();
    for (a, b) in members.iter().flat_map(|t| sides(*t)) {
        if !inside.contains(&(b, a)) && next.insert(a, b).is_some() {
            return None;
        }
    }
    let start = *next.keys().next()?;
    let mut rim = vec![start];
    let mut at = *next.get(&start)?;
    while at != start {
        if rim.len() >= next.len() {
            return None;
        }
        rim.push(at);
        at = *next.get(&at)?;
    }
    if rim.len() != next.len() || rim.len() < 3 {
        return None;
    }
    // Corners inside the patch must be used by nothing else.
    let on_rim: BTreeSet<u32> = rim.iter().copied().collect();
    for c in members.iter().flatten().filter(|c| !on_rim.contains(c)) {
        if around
            .get(c)
            .into_iter()
            .flatten()
            .any(|f| !patch.contains(f))
        {
            return None;
        }
    }
    // The rim in the plane: u, v across it, n out of it.
    let axis = if n[0].abs() < 0.6 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let u = unit(cross(n, axis))?;
    let v = cross(n, u);
    let flat: Vec<[f64; 2]> = rim
        .iter()
        .map(|c| points.get(*c as usize).map(|p| [dot(*p, u), dot(*p, v)]))
        .collect::<Option<_>>()?;
    // A side between corners of the rim that are not neighbours on it must be new to the mesh.
    let count = rim.len();
    let forbidden = |i: usize, j: usize| {
        let (Some(&a), Some(&b)) = (rim.get(i), rim.get(j)) else {
            return true;
        };
        (i + 1).checked_rem(count) != Some(j)
            && (j + 1).checked_rem(count) != Some(i)
            && uses.contains_key(&key(a, b))
    };
    let fill = ears_in_plane(&flat, &forbidden)?;
    let mut out = Vec::new();
    for [i, j, k] in fill {
        let (a, b, c) = (*rim.get(i)?, *rim.get(j)?, *rim.get(k)?);
        // A new edge that is not on the rim must not be in the mesh already.
        for (x, y) in [(a, b), (b, c), (c, a)] {
            if next.get(&x).is_none_or(|z| *z != y) && uses.contains_key(&key(x, y)) {
                return None;
            }
        }
        out.push([a, b, c]);
    }
    Some(out)
}

/// A simple polygon (anticlockwise, in the plane) cut into triangles ear by ear: each time the
/// ear of best shape (the greatest height over its longest side) whose new side `forbidden`
/// does not refuse and that holds no other corner. `None` when it does not cut cleanly (it
/// crosses itself or turns clockwise).
fn ears_in_plane(
    polygon: &[[f64; 2]],
    forbidden: &dyn Fn(usize, usize) -> bool,
) -> Option<Vec<[usize; 3]>> {
    let twice = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
        (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
    };
    let length = |a: [f64; 2], b: [f64; 2]| {
        let (x, y) = (b[0] - a[0], b[1] - a[1]);
        (x * x + y * y).sqrt()
    };
    // The height of a triangle over its longest side; 0 for one that turns clockwise.
    let height = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
        let long = length(a, b).max(length(b, c)).max(length(c, a));
        let area = twice(a, b, c);
        if long > 0.0 && area > 0.0 {
            area / long
        } else {
            0.0
        }
    };
    let mut open: Vec<usize> = (0..polygon.len()).collect();
    let mut out = Vec::new();
    while open.len() > 3 {
        let count = open.len();
        let mut best: Option<(f64, usize, [usize; 3])> = None;
        for k in 0..count {
            let (Some(&i), Some(&j), Some(&l)) = (
                open.get((k + count - 1).checked_rem(count)?),
                open.get(k),
                open.get((k + 1).checked_rem(count)?),
            ) else {
                return None;
            };
            let (a, b, c) = (*polygon.get(i)?, *polygon.get(j)?, *polygon.get(l)?);
            let h = height(a, b, c);
            if h <= 0.0 || forbidden(i, l) || best.is_some_and(|(g, _, _)| g >= h) {
                continue;
            }
            // No other corner of the polygon in or on the ear.
            let blocked = open.iter().any(|m| {
                *m != i
                    && *m != j
                    && *m != l
                    && polygon.get(*m).is_some_and(|p| {
                        twice(a, b, *p) >= 0.0 && twice(b, c, *p) >= 0.0 && twice(c, a, *p) >= 0.0
                    })
            });
            if !blocked {
                best = Some((h, k, [i, j, l]));
            }
        }
        let (_, k, ear) = best?;
        out.push(ear);
        open = open
            .iter()
            .enumerate()
            .filter(|(m, _)| *m != k)
            .map(|(_, c)| *c)
            .collect();
    }
    let (Some(&i), Some(&j), Some(&l)) = (open.first(), open.get(1), open.get(2)) else {
        return None;
    };
    if height(*polygon.get(i)?, *polygon.get(j)?, *polygon.get(l)?) <= 0.0 {
        return None;
    }
    out.push([i, j, l]);
    Some(out)
}

/// The edge-connected pieces that are still open and small beside the whole taken out. Returns
/// how many were. When every piece is such (many small sheets, none filled), none is: the mesh
/// is left as it is, open, rather than taken out whole. Pieces with a corner in `keep` (round a
/// fill undone as flat, which may yet be a very thin solid) stay.
fn remove_debris(points: &[V3], tris: &mut Vec<Tri>, keep: &BTreeSet<u32>) -> usize {
    if edge_uses(tris).values().all(|n| *n == 2) {
        return 0;
    }
    let piece = pieces(tris);
    let measured = measure(points, tris, &piece);
    let total: f64 = measured.values().map(|p| p.area).sum();
    let kept: BTreeSet<usize> = tris
        .iter()
        .zip(&piece)
        .filter(|(t, _)| t.iter().any(|c| keep.contains(c)))
        .map(|(_, of)| *of)
        .collect();
    let debris: BTreeSet<usize> = measured
        .iter()
        .filter(|(of, p)| p.open && p.area < DEBRIS_SHARE * total && !kept.contains(*of))
        .map(|(of, _)| *of)
        .collect();
    if debris.is_empty() || piece.iter().all(|of| debris.contains(of)) {
        return 0;
    }
    let mut index = 0;
    tris.retain(|_| {
        let keep = piece.get(index).is_none_or(|of| !debris.contains(of));
        index += 1;
        keep
    });
    debris.len()
}

/// Each closed edge-connected shell of `tris` turned by where it lies and how it was given
/// (`given`: the facets as given, over the same corners): a shell inside no other looks out of
/// its material; a shell inside others given looking out stays so, as a solid given inside
/// another (material over material) stays a solid; any other is a cavity in material and a
/// solid in space (below). The way a
/// shell was given is the way most of its given facets run: each counts once, against the
/// shell's facet over the same corners, or, where the passes split it, against its pieces
/// (`splits`: each split as made, the facet and a piece of it, as [`split_at_corners`] and
/// [`remove_slivers`] record them), so a facet split at T-junctions, on any of its sides, still counts, and copies given
/// both ways cancel. A nested shell given looking in, with no given facet left to count, or with
/// a tie, is turned by where it lies: the winding of the shells round it (each looking out
/// counts one, each looking in minus one; each placed before it, by the shell right round it
/// or, where two round it have one size, by all of them) above 0 is material, where it looks
/// in; 0 or less is space (a void included), where it looks out. Where its place cannot be
/// told (a probe that decides nothing, or shells round each other on one surface), it keeps
/// the way it was given.
/// Whether one shell lies inside another
/// is its [`winding`] number at a point of the first.
///
/// A shell can lie inside another only within its bounds, so the shells that could hold one are
/// found in a tree of bounds over all ([`ShellTree`]), by the shell's own bounds; only those
/// are weighed. Every candidate weighed and every facet a winding number reads is charged to
/// the work, polled for `cancelled`, and held to [`MOST_FILL_WORK`]: past it the
/// repair refuses ([`RepairError::Limit`]) rather than return shells it did not turn. Gives the
/// work it charged.
fn by_nesting(
    points: &[V3],
    tris: &mut [Tri],
    given: &[Tri],
    splits: &[(Tri, Tri)],
    cancelled: &dyn Fn() -> bool,
) -> Result<u64, RepairError> {
    difference::orient(points, tris).map_err(|_| RepairError::Invalid)?;
    let piece = pieces(tris);
    let mut shells: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (i, of) in piece.iter().enumerate() {
        shells.entry(*of).or_default().push(i);
    }
    // Turning and grouping the facets is not charged: a cancel asked for meanwhile is seen here,
    // before a mesh of one shell returns as done.
    if cancelled() {
        return Err(RepairError::Cancelled);
    }
    if shells.len() < 2 {
        return Ok(0);
    }
    let shell_tris: Vec<(usize, Vec<Tri>)> = shells
        .iter()
        .map(|(k, m)| (*k, m.iter().filter_map(|i| tris.get(*i).copied()).collect()))
        .collect();
    let mut work = 0u64;
    // Each shell's bounds; every facet read is charged to the work, and so polled.
    let mut bounds: Vec<(V3, V3)> = Vec::new();
    for (_, mine) in &shell_tris {
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for t in mine {
            charge(&mut work, 1, cancelled)?;
            for p in t.iter().filter_map(|i| points.get(*i as usize)) {
                for ((l, h), v) in lo.iter_mut().zip(hi.iter_mut()).zip(p) {
                    *l = l.min(*v);
                    *h = h.max(*v);
                }
            }
        }
        bounds.push((lo, hi));
    }
    // Each shell's vote on the way it was given: every given facet counts once, + where it
    // runs as the shell runs now (outward after `orient`) over it, - where it runs against it.
    // What lies over a given facet is the facet itself or, where the passes split it, its
    // pieces: `splits` holds each split as it was made, the facet split and a piece it gave,
    // both running the same way round, so a piece is known by the facet it came from, not by
    // where it lies (a facet of the shell that only lies over it, or touches its edge, is none
    // of its pieces). A facet's pieces, and theirs where they were split again, vote together
    // and only when they agree; a facet with nothing left has no vote.
    let mut present: HashMap<Tri, (usize, bool)> = HashMap::new();
    for (me, (_, mine)) in shell_tris.iter().enumerate() {
        for t in mine {
            charge(&mut work, 1, cancelled)?;
            present.insert(sorted_tri(*t), (me, runs_forward(*t)));
        }
    }
    let mut split_into: HashMap<Tri, Vec<(Tri, Tri)>> = HashMap::new();
    for (whole, piece) in splits {
        charge(&mut work, 1, cancelled)?;
        split_into
            .entry(sorted_tri(*whole))
            .or_default()
            .push((*whole, *piece));
    }
    // Copies of one facet given (the same corners) are followed once: each counts +1 where it
    // runs as the first of them, -1 where it runs against it, and the sum weighs the vote the
    // first one gets (so copies given opposite ways cancel, and a majority counts as many).
    let mut copies: HashMap<Tri, (Tri, i64)> = HashMap::new();
    for g in given {
        charge(&mut work, 1, cancelled)?;
        let (first, count) = copies.entry(sorted_tri(*g)).or_insert((*g, 0));
        *count += if runs_forward(*first) == runs_forward(*g) {
            1
        } else {
            -1
        };
    }
    let mut given_votes = vec![0i64; shell_tris.len()];
    for (g, count) in copies.values() {
        if *count == 0 {
            continue;
        }
        // The facet, then its pieces, each turned to run round the way `g` runs.
        let mut ways: Vec<(usize, bool)> = Vec::new();
        let mut todo = vec![*g];
        // Each facet met, and the way round it was met: one met both ways (two pieces moved
        // onto it opposite ways round) is followed, and counted, both ways, so they disagree.
        let mut seen: BTreeSet<(Tri, bool)> = BTreeSet::new();
        while let Some(t) = todo.pop() {
            charge(&mut work, 1, cancelled)?;
            let key = sorted_tri(t);
            if !seen.insert((key, runs_forward(t))) {
                continue;
            }
            // A facet the passes split or moved is gone: a facet over its corners now is a new
            // one (a hole's fill may lay one, either way round), and does not take its vote
            // (a review case on #26759); the facet votes through its pieces alone.
            if !split_into.contains_key(&key) {
                if let Some((me, forward)) = present.get(&key) {
                    ways.push((*me, *forward == runs_forward(t)));
                }
                continue;
            }
            for (whole, piece) in split_into.get(&key).into_iter().flatten() {
                charge(&mut work, 1, cancelled)?;
                let [p, q, r] = *piece;
                todo.push(if runs_forward(*whole) == runs_forward(t) {
                    *piece
                } else {
                    [p, r, q]
                });
            }
        }
        let Some(first) = ways.first().copied() else {
            continue;
        };
        if ways.iter().all(|w| *w == first) {
            if let Some(slot) = given_votes.get_mut(first.0) {
                *slot = slot.saturating_add(if first.1 {
                    *count
                } else {
                    count.saturating_neg()
                });
            }
        }
    }
    // Every shell given looking out, as `orient` has turned it: none is turned, wherever it
    // lies, so there is nothing to search for (as before this pass, which only searched for
    // the owners of shells given inside out).
    if given_votes.iter().all(|v| *v > 0) {
        // A cancel asked for while the votes were counted (too little work to poll) is seen
        // before the mesh returns.
        if cancelled() {
            return Err(RepairError::Cancelled);
        }
        return Ok(work);
    }
    // Each shell's facets in the order its probes take them (#26939): by their corners' places,
    // each facet's corners sorted, so neither the order the facets come in nor where each
    // facet starts changes which probe decides. For shells that do not cross, any probe that
    // decides gives the same answer, so this changes no result; for crossing shells (a
    // self-intersecting mesh) it makes the answer the same whatever the facet order. Made for a
    // shell the first time it is probed, and kept: most shells (given looking out) never are.
    // Each facet keyed, and each one sorted, is charged to the work, and so polled.
    let probe_order: std::cell::RefCell<HashMap<usize, Vec<Tri>>> =
        std::cell::RefCell::new(HashMap::new());
    let probes_of = |me: usize, work: &mut u64| -> Result<(), RepairError> {
        if probe_order.borrow().contains_key(&me) {
            return Ok(());
        }
        let Some((_, mine)) = shell_tris.get(me) else {
            return Ok(());
        };
        let mut keyed: Vec<([V3; 3], Tri)> = Vec::new();
        for t in mine {
            charge(work, 1, cancelled)?;
            keyed.push((corners_in_order(points, *t), *t));
        }
        keyed.sort_by(|(a, _), (b, _)| cmp_corners(a, b));
        charge(work, keyed.len() as u64, cancelled)?;
        probe_order
            .borrow_mut()
            .insert(me, keyed.into_iter().map(|(_, t)| t).collect());
        Ok(())
    };
    let tree = ShellTree::new(&bounds, &mut work, cancelled)?;
    let mut flip: BTreeSet<usize> = BTreeSet::new();
    // Grids of each shell's facets seen along the axes, made the first time a point is read
    // against the shell ([`Views`]). A point is read over the corners as given, every side
    // decided exactly.
    let mut grids = Views::default();
    let read_at = |shell: usize,
                   facets: &[Tri],
                   at: V3,
                   grids: &mut Views,
                   work: &mut u64|
     -> Result<Reading, RepairError> {
        reading_over(points, facets, at, shell, grids, work, cancelled)
    };
    // Whether shell `me` lies inside shell `other` (which holds its bounds): as a probe of it
    // reads, or `None` where no probe could tell.
    let lies_inside = |me: usize,
                       other: usize,
                       grids: &mut Views,
                       work: &mut u64|
     -> Result<Option<bool>, RepairError> {
        // `mine` in the probes' order picks the probes; every reading of a shell takes its
        // facets as `shell_tris` holds them, since the grids kept for it index those
        probes_of(me, work)?;
        let order = probe_order.borrow();
        let (Some(mine), Some((_, my_own)), Some(my_bounds), Some((_, theirs))) = (
            order.get(&me),
            shell_tris.get(me),
            bounds.get(me),
            shell_tris.get(other),
        ) else {
            return Ok(None);
        };
        // A facet centre of this shell, weighed where it is: a point of a shell that lies
        // apart from the other is inside it or not, however thin the gap. Where the shells
        // touch or share a plane (a bore's caps in the outer caps' planes), a centre may lie
        // on a facet of the other, where the solid angle reads 0, not a half, and the number
        // comes out near a half: that facet says nothing, and the next is tried. A centre is
        // used only where it lies on its own facet exactly: one that rounding put a hair off
        // it (off its plane, or in it but beside it) might lie a hair past a facet of the
        // other, and read the wrong side of it. Next, this shell's corners are read, exactly where they are: a
        // corner that lies on the other shell (where two shells touch) says nothing. Only
        // when every centre and corner is such is one centre nudged a hair into this
        // shell's own material (it faces
        // out after `orient`), a millionth of the facet's size but no more than a
        // thousandth of the shell's thinnest extent, and it is used only where this shell's
        // own winding number says it did land in that material (a concave shell may be
        // thinner there than its bounds): a point of its material lies on the same side of
        // the other shell as all of it, as the two do not cross. Where a probe lies is read
        // by a ray up from it ([`ray_reading_over`], over a grid of the other shell's facets made
        // once), and by the solid angle of every facet ([`winding`]) only where the ray
        // grazes an edge. A side is decided over the corners as given wherever exact
        // arithmetic reaches, so at any gap. A probe goes unread where it lies on the other
        // shell, or where a side cannot be decided exactly (coordinates nearer 0 than about
        // 1e-97 mm); a shell all of whose probes do (two shells on one surface) cannot be
        // placed, and keeps the way it was given (below).
        let mut inside = None;
        'probe: for stage in 0..3u8 {
            if stage == 1 {
                let mut seen: BTreeSet<u32> = BTreeSet::new();
                // each facet's corners in their sorted order, as the facets are (above)
                let in_order = mine.iter().flat_map(|t| {
                    let mut c = *t;
                    c.sort_by(|i, j| {
                        cmp_point(
                            &points.get(*i as usize).copied().unwrap_or_default(),
                            &points.get(*j as usize).copied().unwrap_or_default(),
                        )
                    });
                    c
                });
                for corner in in_order {
                    charge(work, 1, cancelled)?;
                    if !seen.insert(corner) {
                        continue;
                    }
                    let Some(at) = points.get(corner as usize).copied() else {
                        continue;
                    };
                    let reading = read_at(other, theirs, at, grids, work)?;
                    if let Reading::Number(w) = reading {
                        if (w - 0.5).abs() > 0.25 {
                            inside = Some(w > 0.5);
                            #[cfg(test)]
                            tests::DECIDED_BY.with(|d| d.borrow_mut().push(stage));
                            break 'probe;
                        }
                    }
                }
                continue;
            }
            let nudge = if stage == 0 { 0.0 } else { 1e-6 };
            for t in mine {
                let [Some(a), Some(b), Some(c)] = t.map(|i| points.get(i as usize)) else {
                    continue;
                };
                let n = cross(sub(*b, *a), sub(*c, *a));
                let area2 = dot(n, n).sqrt();
                let Some(n) = unit(n) else {
                    continue;
                };
                // A hair: a millionth of the facet's size, and no more than a thousandth
                // of this shell's thinnest extent, so the point stays in its material.
                let thinnest = (0..3)
                    .map(|i| {
                        my_bounds.1.get(i).copied().unwrap_or(0.0)
                            - my_bounds.0.get(i).copied().unwrap_or(0.0)
                    })
                    .fold(f64::INFINITY, f64::min);
                let step = (nudge * area2.sqrt()).min(1e-3 * thinnest);
                // the centre summed over the corners in their sorted order, so it is the same
                // point wherever the facet starts
                let [p, q, r] = corners_in_order(points, *t);
                let at = [
                    (p[0] + q[0] + r[0]) / 3.0 - step * n[0],
                    (p[1] + q[1] + r[1]) / 3.0 - step * n[1],
                    (p[2] + q[2] + r[2]) / 3.0 - step * n[2],
                ];
                if nudge == 0.0 {
                    charge(work, 1, cancelled)?;
                    // In the corners as given, as the reading below weighs it first, and on the
                    // facet itself: rounding may put a centre of a long, thin facet beside it in
                    // its plane, where it may lie past a facet of the other shell.
                    if side_of_plane(points, *t, at) != Some(0)
                        || in_facet(points, *t, at) != Some(true)
                    {
                        continue;
                    }
                }
                if nudge > 0.0 {
                    match read_at(me, my_own, at, grids, work)? {
                        Reading::Number(own) if own > 0.75 => {}
                        _ => continue,
                    }
                }
                if let Reading::Number(w) = read_at(other, theirs, at, grids, work)? {
                    if (w - 0.5).abs() > 0.25 {
                        inside = Some(w > 0.5);
                        #[cfg(test)]
                        tests::DECIDED_BY.with(|d| d.borrow_mut().push(stage));
                        break 'probe;
                    }
                }
            }
        }
        Ok(inside)
    };
    // How large a shell's bounds are (their three extents summed): a shell inside another has
    // bounds within the other's, so no larger.
    let size = |i: usize| {
        bounds.get(i).map_or(0.0, |(l, h)| {
            l.iter().zip(h).map(|(l, h)| h - l).sum::<f64>()
        })
    };
    // The shells that hold the bounds of shell `me`, smallest first ([`Round`]), each one
    // charged.
    let round = |me: usize| Round {
        holding: Holding::new(bounds.get(me).copied().unwrap_or(([0.0; 3], [0.0; 3]))),
        given: 0,
        last: None,
        listed: None,
        dense: false,
    };
    // The shells a ray from a corner of shell `me` meets, whose bounds hold its, after
    // `last`, smallest first; `None` where more than [`Views::FEW`] facets lie by the ray
    // along every axis. A shell `me` lies inside holds that corner, so the ray leaves it
    // through a facet over the corner: one whose shadow's bounds hold the corner's, with a
    // corner no lower. So a shell
    // with no such facet holds no corner of `me`, and is passed over, however its bounds lie
    // (a ring round `me`, its hole holding `me`, holds `me`'s bounds and not `me`).
    let crossed = |me: usize,
                   last: Option<(u64, usize)>,
                   grids: &mut Views,
                   work: &mut u64|
     -> Result<Option<Vec<usize>>, RepairError> {
        let (Some(corner), Some((lo, hi))) = (
            shell_tris
                .get(me)
                .and_then(|(_, mine)| mine.first())
                .and_then(|t| points.get(t[0] as usize))
                .copied(),
            bounds.get(me).copied(),
        ) else {
            return Ok(None);
        };
        if grids.all.is_none() {
            let mut facets = Vec::new();
            let mut owners = Vec::new();
            for (shell, (_, mine)) in shell_tris.iter().enumerate() {
                for t in mine {
                    charge(work, 1, cancelled)?;
                    facets.push(*t);
                    owners.push(shell);
                }
            }
            grids.all = Some((facets, owners));
        }
        // The ray runs up the first axis (z, then x, then y) along which at most
        // [`Views::FEW`] facets lie by it, as [`reading_over`] chooses for one shell: shells
        // laid across z (rings round x) put the shadows of many over a ray up z, and few over
        // one along their own axis (#26934). Each axis's grid is made the first time it is
        // asked. Turning the axes keeps every facet's shadow and which side of it a point lies
        // on, so a shell round the corner has a facet over it along every axis.
        let mut chosen: Option<(Vec<usize>, usize)> = None;
        for axis in 0..3usize {
            grids.turn_for(points, axis, work, cancelled)?;
            let corners = Views::along(&grids.turned, points, axis);
            let Some(slot) = grids.all_grids.get_mut(axis) else {
                continue;
            };
            if slot.is_none() {
                let Some((facets, _)) = grids.all.as_ref() else {
                    return Ok(None);
                };
                *slot = Some(FacetGrid::new(corners, facets, work, cancelled)?);
            }
            let Some(grid) = slot.as_ref() else {
                continue;
            };
            let at = Views::turn(corner, axis);
            if let Some(near) = grid.near([at[0], at[1]], Views::FEW, work, cancelled)? {
                chosen = Some((near, axis));
                break;
            }
        }
        let Some((near, axis)) = chosen else {
            return Ok(None);
        };
        let corners = Views::along(&grids.turned, points, axis);
        let up = Views::turn(corner, axis)[2];
        let Some((facets, owners)) = grids.all.as_ref() else {
            return Ok(None);
        };
        let mut found: BTreeSet<(u64, usize)> = BTreeSet::new();
        for i in near {
            charge(work, 1, cancelled)?;
            let (Some(t), Some(shell)) = (facets.get(i), owners.get(i)) else {
                continue;
            };
            let over = t
                .iter()
                .filter_map(|c| corners.get(*c as usize))
                .any(|q| q[2] >= up);
            let holds = bounds.get(*shell).is_some_and(|(l, h)| {
                l.iter().zip(&lo).all(|(a, b)| a <= b) && h.iter().zip(&hi).all(|(a, b)| b <= a)
            });
            let key = (Holding::key(size(*shell)), *shell);
            if *shell != me && over && holds && last.is_none_or(|l| key > l) {
                found.insert(key);
            }
        }
        Ok(Some(found.into_iter().map(|(_, shell)| shell).collect()))
    };
    // The next shell round `me` in the search `r`.
    let next_round = |me: usize,
                      r: &mut Round,
                      grids: &mut Views,
                      work: &mut u64|
     -> Result<Option<usize>, RepairError> {
        if r.listed.is_none() && !r.dense && r.given >= Round::MANY {
            match crossed(me, r.last, grids, work)? {
                Some(listed) => r.listed = Some(listed.into_iter()),
                None => r.dense = true,
            }
        }
        if let Some(listed) = r.listed.as_mut() {
            return Ok(listed.next());
        }
        let next = r.holding.next(&tree, work, cancelled)?;
        if let Some(shell) = next {
            r.given = r.given.saturating_add(1);
            r.last = Some((Holding::key(size(shell)), shell));
        }
        Ok(next)
    };
    // How many shells `me` lies inside, each shell round it read; with `first`, it stops at
    // the first it lies inside. `None` where one could not be told.
    let count_round =
        |me: usize, grids: &mut Views, work: &mut u64| -> Result<Option<Vec<usize>>, RepairError> {
            let mut holders = Vec::new();
            let mut holding = round(me);
            while let Some(other) = next_round(me, &mut holding, grids, work)? {
                charge(work, 1, cancelled)?;
                if other == me {
                    continue;
                }
                match lies_inside(me, other, grids, work)? {
                    Some(true) => holders.push(other),
                    Some(false) => {}
                    None => return Ok(None),
                }
            }
            Ok(Some(holders))
        };
    // The shell `me` lies right inside, if it is told: the smallest shell round it that it lies
    // inside, larger than it, with no other as large round it (two shells of one size, one
    // inside the other, are not told apart by size). Every shell round that one is round `me`
    // too, and every shell round `me` but that one is round that one too (shells that do not
    // cross are nested; one inside that one, round `me`, would be smaller, and read first), so
    // `me` lies inside one shell more than it. Otherwise the shells it lies inside, each read.
    let parent = |me: usize,
                  grids: &mut Views,
                  work: &mut u64|
     -> Result<Result<usize, Option<Vec<usize>>>, RepairError> {
        let mut found: Option<usize> = None;
        let mut holding = round(me);
        while let Some(other) = next_round(me, &mut holding, grids, work)? {
            charge(work, 1, cancelled)?;
            if other == me {
                continue;
            }
            if let Some(p) = found {
                if size(other) <= size(p) {
                    return Ok(Err(count_round(me, grids, work)?));
                }
                return Ok(Ok(p));
            }
            match lies_inside(me, other, grids, work)? {
                Some(true) if size(other) > size(me) => found = Some(other),
                Some(true) => return Ok(Err(count_round(me, grids, work)?)),
                Some(false) => {}
                None => return Ok(Err(None)),
            }
        }
        Ok(match found {
            Some(p) => Ok(p),
            None => Err(Some(Vec::new())),
        })
    };
    // Where each shell looked at lies, and its way: the winding number of the shells round it
    // (each looking out counts one, each looking in minus one; `None` where it could not be
    // told), and whether it looks out.
    let mut placed: HashMap<usize, (Option<i64>, bool)> = HashMap::new();
    // What [`parent`] gave for each shell asked: the shell right round it, or the shells round
    // it, each read.
    let mut links: HashMap<usize, Result<usize, Option<Vec<usize>>>> = HashMap::new();
    // The way of shell `at` lying where the shells round it wind `wind`. Given looking out
    // (most of its facets): out wherever it lies, as a solid may lie inside another. Else, in
    // material (a winding above 0) it is a cavity, and in space (0 or less: outside all, or in
    // a void) a solid, whichever way most of its facets were given; where that could not be
    // told, the way it was given (looking in, or tied, out).
    let looks_out = |at: usize, wind: Option<i64>| {
        let votes = given_votes.get(at).copied().unwrap_or(0).signum();
        if votes > 0 {
            return true;
        }
        wind.map_or(votes != -1, |w| w <= 0)
    };
    for (me, (k, _)) in shell_tris.iter().enumerate() {
        // Given looking out: it stays so wherever it lies, so where it lies is not looked for
        // (it is still in the tree, as a shell that may hold others).
        if given_votes.get(me).is_some_and(|v| *v > 0) {
            continue;
        }
        // A shell is placed from the shells round it: the one it lies right inside, placed
        // first (each a shell larger than the last), adds its own way to the winding there;
        // where no single shell lies right round it (two of one size), every shell round it is
        // placed first and their ways summed. So every shell round one is placed before it,
        // whatever order the shells come in (reviews on #26759: a needle given looking in in
        // a box's void lies in space, one inside two solids, one in the other, in material,
        // and the ways of shells of one size were taken before they were placed, so the
        // facets' order changed the answer). The shells still to place are kept on a stack, not
        // by recursion. A shell met again while it waits (shells round each other: on one
        // surface) cannot be placed: where it lies is not told, and it keeps the way it was
        // given.
        let mut pending = vec![me];
        let mut waiting: BTreeSet<usize> = BTreeSet::from([me]);
        while let Some(&at) = pending.last() {
            if placed.contains_key(&at) {
                pending.pop();
                waiting.remove(&at);
                continue;
            }
            if let std::collections::hash_map::Entry::Vacant(slot) = links.entry(at) {
                slot.insert(parent(at, &mut grids, &mut work)?);
            }
            let mut next = None;
            let wind = match links.get(&at) {
                Some(Ok(p)) => match placed.get(p) {
                    Some((wind, out)) => wind.map(|w| w.saturating_add(if *out { 1 } else { -1 })),
                    None if waiting.contains(p) => None,
                    None => {
                        next = Some(*p);
                        None
                    }
                },
                Some(Err(Some(holders))) => {
                    let mut sum = Some(0i64);
                    for h in holders {
                        // given looking out, it looks out wherever it lies: its way is known
                        if given_votes.get(*h).is_some_and(|v| *v > 0) {
                            sum = sum.map(|w| w.saturating_add(1));
                            continue;
                        }
                        match placed.get(h) {
                            // a holder whose place could not be told (a shell round it met
                            // again, or a probe that decided nothing) keeps the way it was
                            // given, which says nothing of where this one lies (a review case
                            // on #26759: two shells on one surface, each round the other)
                            Some((None, _)) => sum = None,
                            Some((_, out)) => {
                                sum = sum.map(|w| w.saturating_add(if *out { 1 } else { -1 }));
                            }
                            None if waiting.contains(h) => sum = None,
                            None => {
                                next = Some(*h);
                                break;
                            }
                        }
                    }
                    sum
                }
                Some(Err(None)) | None => None,
            };
            if let Some(h) = next {
                pending.push(h);
                waiting.insert(h);
                continue;
            }
            placed.insert(at, (wind, looks_out(at, wind)));
            pending.pop();
            waiting.remove(&at);
        }
        let out = placed.get(&me).is_none_or(|(_, out)| *out);
        let inward = !out;
        if inward {
            flip.insert(*k);
        }
    }
    for (t, of) in tris.iter_mut().zip(&piece) {
        charge(&mut work, 1, cancelled)?;
        if flip.contains(of) {
            let [a, b, c] = *t;
            *t = [a, c, b];
        }
    }
    // A cancel asked for after the last poll is seen before the turned mesh is returned.
    if cancelled() {
        return Err(RepairError::Cancelled);
    }
    Ok(work)
}

/// `n` more units of work for [`by_nesting`]: past [`MOST_FILL_WORK`] the repair refuses, and
/// every [`WINDING_POLL`] units it asks `cancelled` whether to stop.
fn charge(work: &mut u64, n: u64, cancelled: &dyn Fn() -> bool) -> Result<(), RepairError> {
    let before = *work;
    *work = work.saturating_add(n);
    if *work > MOST_FILL_WORK {
        return Err(RepairError::Limit);
    }
    if before.checked_div(WINDING_POLL) != work.checked_div(WINDING_POLL) && cancelled() {
        return Err(RepairError::Cancelled);
    }
    Ok(())
}

/// A tree of bounds over a mesh's shells, for [`by_nesting`]: the shells are halved, again
/// and again, along the longest spread of their centres, and each node keeps the bounds of all
/// the shells under it, down to leaves of a few shells. The shells whose bounds hold given
/// bounds are found by going down only into the nodes whose bounds hold them, so shells that
/// cannot hold them, of any shape, size or place, are passed over a node at a time.
struct ShellTree {
    nodes: Vec<ShellNode>,
    bounds: Vec<(V3, V3)>,
}

/// A node of a [`ShellTree`] still to make: its shells, and the slot of its parent to fill.
type TreeTask = (Vec<usize>, Option<(usize, bool)>);

/// One node of a [`ShellTree`]: the bounds of the shells under it, and either those shells (a
/// leaf) or its two halves (indices into the nodes).
struct ShellNode {
    lo: V3,
    hi: V3,
    /// The size of the smallest shell under it (its bounds' three extents summed).
    least: f64,
    leaf: Vec<usize>,
    halves: Option<(usize, usize)>,
}

impl ShellTree {
    /// Most shells in a leaf.
    const LEAF: usize = 8;

    /// The tree over `bounds`; each shell is charged to `work` at each depth it is sorted at.
    fn new(
        bounds: &[(V3, V3)],
        work: &mut u64,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self, RepairError> {
        let centre = |i: usize, axis: usize| {
            bounds.get(i).map_or(0.0, |(l, h)| {
                (l.get(axis).copied().unwrap_or(0.0) + h.get(axis).copied().unwrap_or(0.0)) * 0.5
            })
        };
        let mut nodes = Vec::new();
        // Nodes still to make: their shells, and the slot in their parent to fill.
        let mut todo: Vec<TreeTask> = vec![((0..bounds.len()).collect(), None)];
        while let Some((mut shells, parent)) = todo.pop() {
            let mut lo = [f64::INFINITY; 3];
            let mut hi = [f64::NEG_INFINITY; 3];
            let mut c_lo = [f64::INFINITY; 3];
            let mut c_hi = [f64::NEG_INFINITY; 3];
            let mut least = f64::INFINITY;
            for i in &shells {
                charge(work, 1, cancelled)?;
                let Some((l, h)) = bounds.get(*i) else {
                    continue;
                };
                least = least.min(l.iter().zip(h).map(|(l, h)| h - l).sum::<f64>());
                for axis in 0..3 {
                    let c = centre(*i, axis);
                    if let (Some(a), Some(b), Some(x), Some(y), Some(p), Some(q)) = (
                        lo.get_mut(axis),
                        hi.get_mut(axis),
                        l.get(axis),
                        h.get(axis),
                        c_lo.get_mut(axis),
                        c_hi.get_mut(axis),
                    ) {
                        *a = a.min(*x);
                        *b = b.max(*y);
                        *p = p.min(c);
                        *q = q.max(c);
                    }
                }
            }
            let me = nodes.len();
            if let Some((up, first)) = parent {
                if let Some(ShellNode {
                    halves: Some(pair), ..
                }) = nodes.get_mut(up)
                {
                    if first {
                        pair.0 = me;
                    } else {
                        pair.1 = me;
                    }
                }
            }
            // The longest spread of the centres; shells all at one centre (nested round it) are
            // halved by size instead, so the small ones' half does not hold a larger one, and
            // shells of one size at one centre stay one leaf.
            let spread = [0, 1, 2].map(|axis| {
                c_hi.get(axis).copied().unwrap_or(0.0) - c_lo.get(axis).copied().unwrap_or(0.0)
            });
            let axis = (0..3usize).fold(0, |best, a| {
                if spread.get(a) > spread.get(best) {
                    a
                } else {
                    best
                }
            });
            let size = |i: usize| {
                bounds.get(i).map_or(0.0, |(l, h)| {
                    (0..3)
                        .map(|k| {
                            h.get(k).copied().unwrap_or(0.0) - l.get(k).copied().unwrap_or(0.0)
                        })
                        .sum::<f64>()
                })
            };
            let by_centre = spread.get(axis).is_some_and(|s| *s > 0.0);
            let sizes_differ = shells
                .first()
                .is_some_and(|f| shells.iter().any(|i| size(*i) != size(*f)));
            if shells.len() <= Self::LEAF || !(by_centre || sizes_differ) {
                nodes.push(ShellNode {
                    lo,
                    hi,
                    least,
                    leaf: shells,
                    halves: None,
                });
                continue;
            }
            if by_centre {
                shells.sort_by(|a, b| centre(*a, axis).total_cmp(&centre(*b, axis)));
            } else {
                shells.sort_by(|a, b| size(*a).total_cmp(&size(*b)));
            }
            let half = shells.len() >> 1;
            let second: Vec<usize> = shells.iter().skip(half).copied().collect();
            shells.truncate(half);
            nodes.push(ShellNode {
                lo,
                hi,
                least,
                leaf: Vec::new(),
                halves: Some((me, me)),
            });
            todo.push((second, Some((me, false))));
            todo.push((shells, Some((me, true))));
        }
        Ok(Self {
            nodes,
            bounds: bounds.to_vec(),
        })
    }

    /// The shells whose bounds hold the bounds `inner` (a point is bounds of no size); each node
    /// and shell looked at is charged to `work`.
    #[cfg(test)]
    fn holding(
        &self,
        inner: (V3, V3),
        work: &mut u64,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Vec<usize>, RepairError> {
        let mut found = Vec::new();
        let mut each = Holding::new(inner);
        while let Some(i) = each.next(self, work, cancelled)? {
            found.push(i);
        }
        Ok(found)
    }
}

/// Two points in a fixed total order: by x, then y, then z ([`f64::total_cmp`]).
fn cmp_point(a: &V3, b: &V3) -> std::cmp::Ordering {
    a.iter()
        .zip(b)
        .map(|(x, y)| x.total_cmp(y))
        .find(|o| o.is_ne())
        .unwrap_or(std::cmp::Ordering::Equal)
}

/// A facet's corners, sorted by [`cmp_point`]: the same whichever corner the facet starts at.
/// A corner missing from `points` reads as the origin.
fn corners_in_order(points: &[V3], t: Tri) -> [V3; 3] {
    let mut c = t.map(|i| points.get(i as usize).copied().unwrap_or_default());
    c.sort_by(cmp_point);
    c
}

/// Two facets' sorted corners ([`corners_in_order`]) in a fixed total order.
fn cmp_corners(a: &[V3; 3], b: &[V3; 3]) -> std::cmp::Ordering {
    a.iter()
        .zip(b)
        .map(|(p, q)| cmp_point(p, q))
        .find(|o| o.is_ne())
        .unwrap_or(std::cmp::Ordering::Equal)
}

/// A search of a [`ShellTree`] for the shells whose bounds hold `inner`, under way, smallest
/// first: the nodes and shells still to look at, each by the size of the smallest shell it can
/// give (its bounds' three extents summed), the smallest taken next.
struct Holding {
    inner: (V3, V3),
    todo: BinaryHeap<std::cmp::Reverse<(u64, bool, usize)>>,
}

impl Holding {
    /// A search for the shells whose bounds hold `inner`, found one at a time, smallest first
    /// ([`Holding::next`]), so one that has what it needs stops there.
    fn new(inner: (V3, V3)) -> Self {
        Self {
            inner,
            todo: BinaryHeap::from([std::cmp::Reverse((0, false, 0))]),
        }
    }

    /// A size as a key that sorts as the size does (sizes are at least 0).
    fn key(size: f64) -> u64 {
        size.max(0.0).to_bits()
    }

    /// The next shell of `tree` whose bounds hold the search's: none smaller is left. Each node
    /// and shell looked at is charged to `work`.
    fn next(
        &mut self,
        tree: &ShellTree,
        work: &mut u64,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Option<usize>, RepairError> {
        let inner = self.inner;
        let holds = |lo: &V3, hi: &V3| {
            lo.iter().zip(&inner.0).all(|(l, x)| l <= x)
                && hi.iter().zip(&inner.1).all(|(h, x)| x <= h)
        };
        while let Some(std::cmp::Reverse((_, shell, k))) = self.todo.pop() {
            charge(work, 1, cancelled)?;
            if shell {
                return Ok(Some(k));
            }
            let Some(node) = tree.nodes.get(k) else {
                continue;
            };
            if !holds(&node.lo, &node.hi) {
                continue;
            }
            match node.halves {
                Some((a, b)) => {
                    for half in [a, b] {
                        if let Some(n) = tree.nodes.get(half) {
                            self.todo
                                .push(std::cmp::Reverse((Self::key(n.least), false, half)));
                        }
                    }
                }
                None => {
                    for i in &node.leaf {
                        charge(work, 1, cancelled)?;
                        if let Some((lo, hi)) = tree.bounds.get(*i) {
                            if holds(lo, hi) {
                                let size = lo.iter().zip(hi).map(|(l, h)| h - l).sum::<f64>();
                                self.todo
                                    .push(std::cmp::Reverse((Self::key(size), true, *i)));
                            }
                        }
                    }
                }
            }
        }
        Ok(None)
    }
}

/// A search for the shells round a shell, for [`by_nesting`], smallest first: by their bounds
/// ([`Holding`]) while that gives few, then, past [`Round::MANY`], only the shells a ray up from
/// one of its corners meets (shells whose bounds hold its but that lie apart from it, as rings
/// round it do, are passed over without being read).
struct Round {
    holding: Holding,
    /// How many shells the search by bounds has given.
    given: usize,
    /// The last shell given, by its size's key and its index.
    last: Option<(u64, usize)>,
    /// The shells the ray meets, still to give.
    listed: Option<std::vec::IntoIter<usize>>,
    /// Whether the ray was asked and found too many facets by it (`crossed` gave `None`):
    /// the search by bounds goes on, and the ray is not asked again, since it would find
    /// the same facets before each shell still to give.
    dense: bool,
}

impl Round {
    /// How many shells the search by bounds gives before the ray is asked.
    const MANY: usize = 32;
}

/// How many units of [`by_nesting`]'s work pass between asking whether to stop.
const WINDING_POLL: u64 = 4096;

/// How many times the closed, outward `triangles` over `points` wind round `at`: 1 inside the
/// material, 0 outside or in a cavity (the solid angle each facet spans from `at`, summed over
/// a full turn; the formula, [`solid_angle_terms`], is A. van Oosterom, J. Strackee, "The
/// Solid Angle of a Plane Triangle", IEEE TBME 1983). A point in the plane of a facet but off it gets nothing from it; a point on a
/// facet (or its edge) has no number, as it lies on the shell: [`Reading::On`]. Which side of a
/// facet's plane the point lies on is decided exactly ([`side_of_plane`]) where the rounded
/// volume is too small to tell, so a point a hair off a large facet is off it, on the side it
/// is; where even that cannot be told (corners too small for exact products), the number is
/// [`Reading::Unknown`], never taken for a point on the facet. Each facet read is charged to
/// `work` ([`charge`]), so a cancel is seen while one large shell is read.
fn winding(
    points: &[V3],
    triangles: &[Tri],
    at: V3,
    work: &mut u64,
    cancelled: &dyn Fn() -> bool,
) -> Result<Reading, RepairError> {
    let mut sum = 0.0;
    for t in triangles {
        charge(work, 1, cancelled)?;
        let [Some(a), Some(b), Some(c)] = t.map(|i| points.get(i as usize)) else {
            continue;
        };
        let [a, b, c] = [*a, *b, *c].map(|p| Vec3::from(sub(p, at)));
        let (mut over, under) = solid_angle_terms([a, b, c]);
        let (la, lb, lc) = (a.length(), b.length(), c.length());
        // The rounded volume's sign holds where it is well past its rounding error (a few
        // units in the last place of the corners' product); below that the side is decided
        // exactly, and the volume keeps its size but takes that side.
        if over.abs() <= 1e-12 * la * lb * lc {
            let Some(side) = side_of_plane(points, *t, at) else {
                return Ok(Reading::Unknown);
            };
            if side == 0 {
                // In its plane exactly: on the facet (its edges too) or beside it, decided
                // exactly in the plane it is seen flattest in; beside it, or where the facet
                // has no area (it then sees no solid angle), it adds nothing.
                match in_facet(points, *t, at) {
                    Some(true) => return Ok(Reading::On),
                    Some(false) => continue,
                    None => return Ok(Reading::Unknown),
                }
            }
            over = f64::from(side) * over.abs().max(f64::MIN_POSITIVE);
        }
        sum += 2.0 * det::atan2(over, under);
    }
    Ok(Reading::Number(sum / (4.0 * std::f64::consts::PI)))
}

/// Each shell's facets as a ray along each axis reads them, made the first time they are
/// needed ([`reading_over`]).
#[derive(Default)]
struct Views {
    /// The corners with their coordinates turned round once and twice, `(y, z, x)` and
    /// `(z, x, y)`: a ray up z over them runs along x, or along y, over the corners as given (a
    /// turn of the axes keeps each facet's way round, and the side each point lies on).
    turned: [Vec<V3>; 2],
    /// A grid of each shell's facets seen along each axis, by shell and axis (0 along z, 1
    /// along x, 2 along y).
    grids: HashMap<(usize, usize), FacetGrid>,
    /// Every shell's facets, with the shell of each, gathered the first time a search for the
    /// shells round one gives many ([`Round`]).
    all: Option<(Vec<Tri>, Vec<usize>)>,
    /// A grid of those facets seen along each axis (0 along z, 1 along x, 2 along y), made the
    /// first time a ray along that axis is asked (#26934).
    all_grids: [Option<FacetGrid>; 3],
}

impl Views {
    /// The most facets a ray along z is left to look at before the rays along x and y are
    /// weighed too.
    const FEW: usize = 256;

    /// `p` with its coordinates turned round as for `axis`.
    fn turn(p: V3, axis: usize) -> V3 {
        match axis {
            1 => [p[1], p[2], p[0]],
            2 => [p[2], p[0], p[1]],
            _ => p,
        }
    }

    /// Makes the corners turned round for `axis` the first time they are needed, each
    /// charged.
    fn turn_for(
        &mut self,
        points: &[V3],
        axis: usize,
        work: &mut u64,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), RepairError> {
        if let Some(turned) = axis.checked_sub(1).and_then(|k| self.turned.get_mut(k)) {
            if turned.is_empty() {
                for p in points {
                    charge(work, 1, cancelled)?;
                    turned.push(Views::turn(*p, axis));
                }
            }
        }
        Ok(())
    }

    /// The corners as a ray along `axis` sees them: `points` along z, else as turned round
    /// ([`Views::turn_for`] made them).
    fn along<'a>(turned: &'a [Vec<V3>; 2], points: &'a [V3], axis: usize) -> &'a [V3] {
        match axis.checked_sub(1) {
            Some(k) => turned.get(k).map_or(points, Vec::as_slice),
            None => points,
        }
    }
}

/// Where `at` lies against the closed, outward `facets` of shell `shell`: by a ray from it over
/// a grid of them (made the first time, kept in `views`), and by the solid angle of every facet
/// where the ray cannot decide ([`ray_reading_over`], [`winding`]). The ray runs up z, unless more
/// than [`Views::FEW`] facets lie by it there (as for a ray up the axis of a fan, through its
/// centre, every facet of which is beside it): then along whichever axis leaves the fewest.
fn reading_over(
    points: &[V3],
    facets: &[Tri],
    at: V3,
    shell: usize,
    views: &mut Views,
    work: &mut u64,
    cancelled: &dyn Fn() -> bool,
) -> Result<Reading, RepairError> {
    // The facets a ray along an axis looks at: along the first axis (z, then x, then y) where
    // they are at most [`Views::FEW`], the search for more stopped there; where every axis has
    // more, along the one with the fewest.
    let mut best: Option<(Vec<usize>, usize)> = None;
    for most in [Views::FEW, usize::MAX] {
        for axis in 0..3usize {
            views.turn_for(points, axis, work, cancelled)?;
            let corners = Views::along(&views.turned, points, axis);
            if let std::collections::hash_map::Entry::Vacant(slot) =
                views.grids.entry((shell, axis))
            {
                slot.insert(FacetGrid::new(corners, facets, work, cancelled)?);
            }
            let p = Views::turn(at, axis);
            let Some(grid) = views.grids.get(&(shell, axis)) else {
                continue;
            };
            let Some(listed) = grid.near([p[0], p[1]], most, work, cancelled)? else {
                continue;
            };
            if best
                .as_ref()
                .is_none_or(|(fewest, _)| listed.len() < fewest.len())
            {
                best = Some((listed, axis));
            }
            if most == Views::FEW {
                break;
            }
        }
        if best.is_some() {
            break;
        }
    }
    let reading = match best {
        Some((listed, axis)) => {
            let corners = Views::along(&views.turned, points, axis);
            let at = Views::turn(at, axis);
            ray_reading_over(corners, facets, &listed, at, work, cancelled)?
        }
        None => Reading::Unknown,
    };
    match reading {
        Reading::Unknown => winding(points, facets, at, work, cancelled),
        known => Ok(known),
    }
}

/// What reading a closed, outward shell at a point gives ([`winding`], [`ray_reading_over`]).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Reading {
    /// How many times the shell winds round the point: 1 inside its material, 0 outside.
    Number(f64),
    /// The point lies on a facet of the shell.
    On,
    /// Not told: the ray grazes an edge or a corner, or a side could not be decided exactly.
    Unknown,
}

/// A shell's facets seen from above (along z), for [`ray_reading_over`]: a tree of the bounds of
/// their shadows on the plane, halved again and again at the middle of their centres along the
/// longer spread, down to leaves of a few, each node keeping the bounds of all the shadows under
/// it. The facets whose shadows' bounds hold a point are found by going down only into the
/// nodes whose bounds hold it, so facets away from the point, of any size or shape (long strips
/// as well as small ones), are passed over a node at a time, and a point looks at about as many
/// facets as lie by it. A shadow much smaller than its bounds (a sliver across them, as the
/// facets of a fan are) is cut across its longer side into slabs, up to
/// [`FacetGrid::MOST_SLABS`], each with the bounds of the shadow's part in it (a hair wider, so
/// rounding never leaves out a point of it): so a point beside a sliver, within its bounds but
/// off it, is passed over.
struct FacetGrid {
    nodes: Vec<ShadowNode>,
    /// The bounds of each slab of each facet's shadow, and the facet's index in the facets.
    shadows: Vec<(usize, [f64; 2], [f64; 2])>,
}

/// One node of a [`FacetGrid`]: the bounds of the shadows under it, and either those facets (a
/// leaf) or its two halves (indices into the nodes).
struct ShadowNode {
    lo: [f64; 2],
    hi: [f64; 2],
    leaf: Vec<usize>,
    halves: Option<(usize, usize)>,
}

/// A node of a [`FacetGrid`] still to make: its facets, and the slot of its parent to fill.
type ShadowTask = (Vec<usize>, Option<(usize, bool)>);

impl FacetGrid {
    /// Most facets in a leaf.
    const LEAF: usize = 8;
    /// Most slabs a shadow is cut into.
    const MOST_SLABS: u32 = 8;

    /// The slabs of the shadow `a`, `b`, `c` ([`FacetGrid`]): where its bounds are long (at least
    /// `long` along their longer side) and at least four times the shadow, they are cut across
    /// that side into as many slabs as they are larger than twice the shadow (at most
    /// [`FacetGrid::MOST_SLABS`]), each with the bounds of the shadow's part in it: the corners
    /// in it and where the edges cross its walls, widened by a hair over their rounding.
    fn slabs(a: [f64; 2], b: [f64; 2], c: [f64; 2], long: f64) -> Vec<([f64; 2], [f64; 2])> {
        let lo = [a[0].min(b[0]).min(c[0]), a[1].min(b[1]).min(c[1])];
        let hi = [a[0].max(b[0]).max(c[0]), a[1].max(b[1]).max(c[1])];
        // Coordinates along the longer side and across it, and back.
        let wide = hi[0] - lo[0] >= hi[1] - lo[1];
        let along = |p: [f64; 2]| if wide { p[0] } else { p[1] };
        let across = |p: [f64; 2]| if wide { p[1] } else { p[0] };
        let point = |u: f64, v: f64| if wide { [u, v] } else { [v, u] };
        let area = ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])).abs() * 0.5;
        let bounds = (hi[0] - lo[0]) * (hi[1] - lo[1]);
        // As many slabs as the bounds are larger than twice the shadow; a shadow with no area
        // (seen edge on) is a segment, cut as finely as allowed.
        let ratio = if area > 0.0 {
            bounds / (2.0 * area)
        } else {
            f64::INFINITY
        };
        let most = f64::from(Self::MOST_SLABS);
        let count = if ratio.is_nan() || ratio < 2.0 {
            1
        } else if ratio >= most {
            Self::MOST_SLABS
        } else {
            ratio as u32
        };
        if count <= 1 || bounds.is_nan() || bounds <= 0.0 || along(hi) - along(lo) < long {
            return vec![(lo, hi)];
        }
        let size = |p: [f64; 2]| p[0].abs().max(p[1].abs());
        // A hair over the rounding of a crossing: a share of the bounds and of the coordinates.
        // A crossing is `y = across(p) + d (r / l)` with `d = across(q) - across(p)`,
        // `r = x - along(p)` and `l = along(q) - along(p)`, at a wall `x` as computed (the
        // slab's own bound, so its rounding does not count). Each difference of two stored
        // numbers rounds once, to within `u` of itself, however small it is, so `r / l` is
        // within `γ_3` of itself, and `|r / l| <= 1` as `x` lies between the two ends: an
        // edge nearly parallel to the walls (`l` small) brings no larger error. With the
        // product and the sum, `y` is within `γ_6 (|across(p)| + 2 |d|)` of the exact
        // crossing, below `1e-14` of the coordinates plus `1e-9` of the bounds across (`|d|`
        // is at most those bounds). Where `r / l` underflows, the error is a subnormal times
        // `|d|`, far below the same hair.
        let hair = (across(hi) - across(lo)) * 1e-9 + size(a).max(size(b)).max(size(c)) * 1e-14;
        let wall = |k: u32| {
            if k == 0 {
                along(lo)
            } else if k >= count {
                along(hi)
            } else {
                along(lo) + (along(hi) - along(lo)) * (f64::from(k) / f64::from(count))
            }
        };
        let mut out = Vec::new();
        for k in 0..count {
            let (from, to) = (wall(k), wall(k + 1));
            let mut low = f64::INFINITY;
            let mut high = f64::NEG_INFINITY;
            for p in [a, b, c] {
                if from <= along(p) && along(p) <= to {
                    low = low.min(across(p));
                    high = high.max(across(p));
                }
            }
            for (p, q) in [(a, b), (b, c), (c, a)] {
                for x in [from, to] {
                    let (s, t) = (along(p) - x, along(q) - x);
                    if s * t <= 0.0 && along(p) != along(q) {
                        let y = across(p)
                            + (across(q) - across(p)) * ((x - along(p)) / (along(q) - along(p)));
                        low = low.min(y);
                        high = high.max(y);
                    }
                }
            }
            if low > high {
                continue;
            }
            let (low, high) = ((low - hair).max(across(lo)), (high + hair).min(across(hi)));
            out.push((point(from, low), point(to, high)));
        }
        out
    }

    /// The tree over `facets`; each facet is charged to `work` at each depth it is sorted at.
    fn new(
        points: &[V3],
        facets: &[Tri],
        work: &mut u64,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self, RepairError> {
        // Long: a sixty-fourth of the longer side of the shell's shadow.
        let mut lo = [f64::INFINITY; 2];
        let mut hi = [f64::NEG_INFINITY; 2];
        for t in facets {
            charge(work, 1, cancelled)?;
            for p in t.iter().filter_map(|i| points.get(*i as usize)) {
                lo = [lo[0].min(p[0]), lo[1].min(p[1])];
                hi = [hi[0].max(p[0]), hi[1].max(p[1])];
            }
        }
        let long = (hi[0] - lo[0]).max(hi[1] - lo[1]) / 64.0;
        let mut shadows = Vec::new();
        for (i, t) in facets.iter().enumerate() {
            charge(work, 1, cancelled)?;
            // A facet naming a corner the mesh lacks has no shadow.
            if let [Some(a), Some(b), Some(c)] = t.map(|i| points.get(i as usize)) {
                let slabs = Self::slabs([a[0], a[1]], [b[0], b[1]], [c[0], c[1]], long);
                charge(work, slabs.len() as u64, cancelled)?;
                shadows.extend(slabs.into_iter().map(|(lo, hi)| (i, lo, hi)));
            }
        }
        let centre = |i: usize, axis: usize| {
            shadows.get(i).map_or(0.0, |(_, l, h)| {
                (l.get(axis).copied().unwrap_or(0.0) + h.get(axis).copied().unwrap_or(0.0)) * 0.5
            })
        };
        let mut nodes = Vec::new();
        let mut todo: Vec<ShadowTask> = vec![((0..shadows.len()).collect(), None)];
        while let Some((mut mine, parent)) = todo.pop() {
            let mut lo = [f64::INFINITY; 2];
            let mut hi = [f64::NEG_INFINITY; 2];
            let mut c_lo = [f64::INFINITY; 2];
            let mut c_hi = [f64::NEG_INFINITY; 2];
            for i in &mine {
                charge(work, 1, cancelled)?;
                let Some((_, l, h)) = shadows.get(*i) else {
                    continue;
                };
                for axis in 0..2 {
                    let c = centre(*i, axis);
                    if let (Some(a), Some(b), Some(x), Some(y), Some(p), Some(q)) = (
                        lo.get_mut(axis),
                        hi.get_mut(axis),
                        l.get(axis),
                        h.get(axis),
                        c_lo.get_mut(axis),
                        c_hi.get_mut(axis),
                    ) {
                        *a = a.min(*x);
                        *b = b.max(*y);
                        if c.is_finite() {
                            *p = p.min(c);
                            *q = q.max(c);
                        }
                    }
                }
            }
            let me = nodes.len();
            if let Some((up, first)) = parent {
                if let Some(ShadowNode {
                    halves: Some(pair), ..
                }) = nodes.get_mut(up)
                {
                    if first {
                        pair.0 = me;
                    } else {
                        pair.1 = me;
                    }
                }
            }
            // The longer spread of the centres; shadows all at one centre stay one leaf.
            let spread = [0, 1].map(|axis| {
                c_hi.get(axis).copied().unwrap_or(0.0) - c_lo.get(axis).copied().unwrap_or(0.0)
            });
            let axis = usize::from(spread.get(1) > spread.first());
            if mine.len() <= Self::LEAF || !spread.get(axis).is_some_and(|s| *s > 0.0) {
                nodes.push(ShadowNode {
                    lo,
                    hi,
                    leaf: mine,
                    halves: None,
                });
                continue;
            }
            mine.sort_by(|a, b| centre(*a, axis).total_cmp(&centre(*b, axis)));
            let half = mine.len() >> 1;
            let second: Vec<usize> = mine.iter().skip(half).copied().collect();
            mine.truncate(half);
            nodes.push(ShadowNode {
                lo,
                hi,
                leaf: Vec::new(),
                halves: Some((me, me)),
            });
            todo.push((second, Some((me, false))));
            todo.push((mine, Some((me, true))));
        }
        Ok(Self { nodes, shadows })
    }

    /// The facets whose shadows' bounds hold the point `p`, or `None` once more than `most` are
    /// found (the search stops there); each node and facet looked at is charged to `work`.
    fn near(
        &self,
        p: [f64; 2],
        most: usize,
        work: &mut u64,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Option<Vec<usize>>, RepairError> {
        let holds = |lo: &[f64; 2], hi: &[f64; 2]| {
            lo.iter().zip(&p).all(|(l, x)| l <= x) && hi.iter().zip(&p).all(|(h, x)| x <= h)
        };
        let mut found = Vec::new();
        let mut todo = vec![0usize];
        while let Some(k) = todo.pop() {
            charge(work, 1, cancelled)?;
            let Some(node) = self.nodes.get(k) else {
                continue;
            };
            if !holds(&node.lo, &node.hi) {
                continue;
            }
            match node.halves {
                Some((a, b)) => todo.extend([a, b]),
                None => {
                    for i in &node.leaf {
                        charge(work, 1, cancelled)?;
                        if let Some((facet, lo, hi)) = self.shadows.get(*i) {
                            if holds(lo, hi) {
                                if found.len() > most {
                                    return Ok(None);
                                }
                                found.push(*facet);
                            }
                        }
                    }
                }
            }
        }
        // A point on the wall between two slabs of one shadow is in both.
        found.sort_unstable();
        found.dedup();
        if found.len() > most {
            return Ok(None);
        }
        Ok(Some(found))
    }
}

/// [`ray_reading_over`] over the facets whose shadows' bounds hold `at`'s ([`FacetGrid::near`]).
#[cfg(test)]
fn ray_reading(
    points: &[V3],
    facets: &[Tri],
    grid: &FacetGrid,
    at: V3,
    work: &mut u64,
    cancelled: &dyn Fn() -> bool,
) -> Result<Reading, RepairError> {
    let listed = grid
        .near([at[0], at[1]], usize::MAX, work, cancelled)?
        .unwrap_or_default();
    ray_reading_over(points, facets, &listed, at, work, cancelled)
}

/// How many times the closed, outward `facets` wind round `at`, read along a ray straight up
/// from it: each facet the ray passes through counts +1 where it faces up (the ray leaves the
/// material) and -1 where it faces down. Only the facets `listed` (those whose shadows' bounds hold
/// `at`'s, [`FacetGrid::near`]) are looked at, each charged to `work`. Where `at` lies in a facet's shadow, and on which side of
/// its plane, is decided exactly where rounding could tell it wrong ([`orient_xy`],
/// [`side_of_plane`]). A ray through an edge or a corner of the shadows is taken as moved an
/// infinitesimal step along x (and a smaller one along y) ([`turn_of_move`], Edelsbrunner and
/// Mücke's simulation of simplicity), so it passes through exactly one of the facets round
/// that edge or corner on each side, and each crossing counts once. A point on a facet reads
/// [`Reading::On`], whether the moved ray passes through that facet or not (a point on the rim
/// of its shadow, as at a silhouette's corner, is looked for in its plane); a corner the mesh
/// lacks reads [`Reading::Unknown`] (and the caller weighs every facet's solid angle instead).
fn ray_reading_over(
    points: &[V3],
    facets: &[Tri],
    listed: &[usize],
    at: V3,
    work: &mut u64,
    cancelled: &dyn Fn() -> bool,
) -> Result<Reading, RepairError> {
    let p = [at[0], at[1]];
    let mut number = 0i64;
    for i in listed {
        charge(work, 1, cancelled)?;
        let Some(t) = facets.get(*i) else {
            continue;
        };
        let [Some(a), Some(b), Some(c)] = t.map(|k| points.get(k as usize)) else {
            continue;
        };
        let (a2, b2, c2) = ([a[0], a[1]], [b[0], b[1]], [c[0], c[1]]);
        // Not under the facet's shadow at all: passed over without exact arithmetic.
        if p[0] < a2[0].min(b2[0]).min(c2[0])
            || p[0] > a2[0].max(b2[0]).max(c2[0])
            || p[1] < a2[1].min(b2[1]).min(c2[1])
            || p[1] > a2[1].max(b2[1]).max(c2[1])
        {
            continue;
        }
        let Some(up) = orient_xy(a2, b2, c2) else {
            return Ok(Reading::Unknown);
        };
        if up == 0 {
            // A facet seen edge on: the moved ray misses it; the point may lie on it.
            match side_of_plane(points, *t, at) {
                None => return Ok(Reading::Unknown),
                Some(0) => match in_facet(points, *t, at) {
                    None => return Ok(Reading::Unknown),
                    Some(true) => return Ok(Reading::On),
                    Some(false) => {}
                },
                Some(_) => {}
            }
            continue;
        }
        let (Some(e1), Some(e2), Some(e3)) =
            (turn_at(a2, b2, p), turn_at(b2, c2, p), turn_at(c2, a2, p))
        else {
            return Ok(Reading::Unknown);
        };
        let moved = [(e1, a2, b2), (e2, b2, c2), (e3, c2, a2)].map(|(e, x, y)| {
            if e == 0 {
                turn_of_move(x, y)
            } else {
                e
            }
        });
        if moved.iter().any(|s| *s != up) {
            // The moved ray misses the facet; the point itself may still lie on its rim (a
            // corner or an edge of the shadow the move leaves, as at a silhouette's corner).
            let on_rim = [e1, e2, e3].contains(&0) && ![e1, e2, e3].contains(&-up);
            if on_rim {
                // Seen from above at one of the facet's corners, the only point of it there is
                // that corner (it is not seen edge on).
                if [a2, b2, c2].contains(&p) {
                    if [a, b, c].iter().any(|corner| **corner == at) {
                        return Ok(Reading::On);
                    }
                    continue;
                }
                match side_of_plane(points, *t, at) {
                    None => return Ok(Reading::Unknown),
                    Some(0) => return Ok(Reading::On),
                    Some(_) => {}
                }
            }
            continue;
        }
        // Under the facet's shadow: through it if the facet lies above the point (behind it
        // where it faces up, in front where it faces down). In its plane, the point lies in
        // the facet's closed shadow, so on it.
        let Some(side) = side_of_plane(points, *t, at) else {
            return Ok(Reading::Unknown);
        };
        if side == 0 {
            return Ok(Reading::On);
        }
        if side == up {
            number += i64::from(up);
        }
    }
    Ok(Reading::Number(number as f64))
}

/// Whether `at`, in the plane of facet `t` (as [`side_of_plane`] has found), lies on it, its
/// edges and corners included: seen along the axis the facet's normal is nearest, the turns
/// from each edge to `at` ([`orient_xy`]) are none against the facet's own (the next axis where
/// the facet is seen edge on there, exactly). A facet with no area (its corners in a line)
/// holds no point: its neighbours along its line hold those. `None` only where a corner is
/// missing or not finite.
fn in_facet(points: &[V3], t: Tri, at: V3) -> Option<bool> {
    let [Some(a), Some(b), Some(c)] = t.map(|i| points.get(i as usize).copied()) else {
        return None;
    };
    let n = cross(sub(b, a), sub(c, a));
    let size = |i: usize| n.get(i).map_or(0.0, |v| v.abs());
    let mut axes = [2usize, 0, 1];
    axes.sort_by(|i, j| size(*j).total_cmp(&size(*i)));
    let flat = |p: V3, along: usize| match along {
        0 => [p[1], p[2]],
        1 => [p[2], p[0]],
        _ => [p[0], p[1]],
    };
    // The rounded normal only orders the projections: the first whose exact turn is not 0 is
    // used, and a facet with none such has no area.
    for along in axes {
        let (a, b, c, p) = (
            flat(a, along),
            flat(b, along),
            flat(c, along),
            flat(at, along),
        );
        let turn = orient_xy(a, b, c)?;
        if turn == 0 {
            continue;
        }
        for (x, y) in [(a, b), (b, c), (c, a)] {
            if orient_xy(x, y, p)? == -turn {
                return Some(false);
            }
        }
        return Some(true);
    }
    Some(false)
}

/// The turn from `a` to `b` to `p` ([`orient_xy`]); at `a` or `b` itself (a ray up a fan's
/// centre) 0 without exact arithmetic.
fn turn_at(a: [f64; 2], b: [f64; 2], p: [f64; 2]) -> Option<i32> {
    if p == a || p == b {
        return Some(0);
    }
    orient_xy(a, b, p)
}

/// The turn from `a` to `b` to a point on their line once it is moved an infinitesimal step `e`
/// along x and `e²` along y: the sign of `a.y - b.y`, or where that is 0 of `b.x - a.x` (0 only
/// where `a` and `b` are one point).
fn turn_of_move(a: [f64; 2], b: [f64; 2]) -> i32 {
    let sign = |d: f64| i32::from(d > 0.0) - i32::from(d < 0.0);
    if a[1] != b[1] {
        return sign(a[1] - b[1]);
    }
    sign(b[0] - a[0])
}

/// The turn from `a` to `b` to `c` in the plane, exactly: `1` counter-clockwise, `-1`
/// clockwise, `0` in a line. The rounded value decides where it is well past its rounding error
/// (Shewchuk's bound); below that, the sum `ax by - ay bx + bx cy - by cx + cx ay - cy ax` of
/// exact products; where a product cannot be made so (a coordinate too small), in whole numbers
/// ([`exact::turn`]). `None` only where a coordinate is not finite.
fn orient_xy(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> Option<i32> {
    let left = (a[0] - c[0]) * (b[1] - c[1]);
    let right = (a[1] - c[1]) * (b[0] - c[0]);
    let det = left - right;
    let size = left.abs() + right.abs();
    let bound = 3.330_669_073_875_47e-16 * size;
    // The bound is relative: below about 1e-280 the products may underflow, and their errors
    // are no longer a share of them, so the turn is made exactly.
    if size < 1e-280 {
        return exact_turn(a, b, c);
    }
    if det > bound {
        return Some(1);
    }
    if -det > bound {
        return Some(-1);
    }
    exact_turn(a, b, c)
}

/// [`orient_xy`] without the rounded filter: by exact products, or in whole numbers where a
/// product cannot be made exactly ([`exact::turn`]).
fn exact_turn(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> Option<i32> {
    use crate::geom::expansion;
    let mut total = vec![0.0];
    for (x, y, sign) in [
        (a[0], b[1], 1.0),
        (a[1], b[0], -1.0),
        (b[0], c[1], 1.0),
        (b[1], c[0], -1.0),
        (c[0], a[1], 1.0),
        (c[1], a[0], -1.0),
    ] {
        let Some(term) = expansion::product(x * sign, y) else {
            return exact::turn(a, b, c);
        };
        total = expansion::add(&total, &term);
    }
    Some(expansion::sign(&total))
}

/// The side of the plane of facet `t` the point `at` lies on, exactly: `1` behind it (its normal,
/// by the right-hand rule, points away from `at`), `-1` in front of it, `0` in the plane; the
/// sign of the volume `winding` reads. The volume `det(a - at, b - at, c - at)` is
/// `det(a, b, c) - det(at, b, c) - det(a, at, c) - det(a, b, at)` (a determinant is linear in
/// each row, and one with `at` twice is 0), each term an exact expansion of the corners as
/// given; where an expansion cannot be made so (a product past the range of exact floating-
/// point arithmetic, as with a subnormal coordinate), in whole numbers ([`exact::volume`]), so
/// the side is decided at any gap. `None` only where a corner is missing or not finite.
fn side_of_plane(points: &[V3], t: Tri, at: V3) -> Option<i32> {
    use crate::geom::expansion;
    use crate::math::Vec3;
    let [Some(a), Some(b), Some(c)] = t.map(|i| points.get(i as usize).copied()) else {
        return None;
    };
    let in_whole_numbers = move || exact::volume(a, b, c, at);
    let (a, b, c, d) = (Vec3::from(a), Vec3::from(b), Vec3::from(c), Vec3::from(at));
    let terms = (
        expansion::det3(a, b, c),
        expansion::det3(d, b, c),
        expansion::det3(a, d, c),
        expansion::det3(a, b, d),
    );
    let (Some(abc), Some(dbc), Some(adc), Some(abd)) = terms else {
        return in_whole_numbers();
    };
    let total = expansion::sub(&expansion::sub(&expansion::sub(&abc, &dbc), &adc), &abd);
    Some(expansion::sign(&total))
}

#[path = "repair_exact.rs"]
mod exact;

#[cfg(test)]
#[path = "repair_tests.rs"]
mod tests;
