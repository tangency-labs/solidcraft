//! Valence-3 corners of constant-radius rounds with one distinct third edge,
//! built in two passes:
//!
//! 1. **Mixed-convexity corners at or past their fold radius**: two edges share one convexity
//!    and the same radius `r` on a shared planar face `A`, and the third edge (`odd`, square to
//!    `A`) has the opposite convexity and radius `R >= R_fold = r * sin(theta) / (1 - sin(theta))`
//!    (a concave vertical corner meeting two convex top rounds, or a convex vertical boss corner
//!    meeting two concave floor rounds). Pass 2 rolls `r` around `odd`'s cylinder as the exact
//!    ring saddle torus of major radius `R + r` and minor radius `r`.
//! 2. **Same-convexity unequal-radius corners**: all three edges share one convexity (all convex
//!    or all concave), two edges share the same radius `r` on a shared planar face `A`, and the
//!    third edge (`odd`, square to `A`) has a different radius `R != r`. Building `odd` first
//!    replaces the sharp vertex on `A` with the circular arc edge of radius `R`, tangent to both
//!    edges of the pair; building the remaining edges together with that arc edge in pass 2
//!    produces the exact ring torus of major radius `R - r` and minor radius `r` when `R > r`,
//!    or the exact rational biquadratic [`crate::blend::blend_corner::tight_corner`] patch when
//!    `R < r` (across acute, right, and obtuse wedge angles alike). An equal-radius triple
//!    stays on the single-pass `Ball` unless it closes the other end of one convex upright
//!    between complete rims (`opposite_balls`) or overflows a short edge. Three distinct
//!    radii stay on `Setback`. With `R > r`, `odd` need not be square to `A` (the upright edge
//!    between two drafted walls of a pocket, tangency-labs/solidcraft#30937): its cylinder
//!    meets `A` in an arc of an ellipse tangent to both edges of the pair, and pass 2 rolls
//!    `r` round that foot, the round a ball of `r` makes on `A` and on `odd`'s round, in
//!    place of the torus. A leaning `odd` with `R < r` is kind 3.
//! 3. **A smaller round on a leaning edge between two flat walls** ([`leaning_rim_plan`],
//!    tangency-labs/solidcraft#36776): the same-convexity corner of kind 2 with `R < r` and
//!    `odd` not square to `A`. The pair goes first and meets in its mitre, which carries the
//!    wall edge on to where the pair's rails cross on `A`; pass 2 rolls the smaller ball along
//!    the wall edge and that mitre, as it does on a body whose rim is already rounded. The ball
//!    reaches every point it can, so the corner is the exact one. Where the walls lean by
//!    different angles the pair's rails cross the wall edge at two heights, and a short edge
//!    between one wall and the other wall's round joins the wall edge to the mitre, tangent to
//!    both. A selection with a corner of kind 1 or 2 anywhere keeps that plan.
//! 4. **A smaller round between cylindrical walls meeting a rounded planar rim**:
//!    the rim goes first. Its mitre continues the wall edge to the rails' crossing.
//!    Pass 2 rolls the smaller ball along the wall edge and that mitre together.
//!    [`mixed_saddle_plan`] never takes these: the single pass builds them with a setback
//!    corner, and [`curved_rim_plan`] is asked only where every route refuses the selection
//!    for a corner it does not build.
//!
//! Upstream: none. No recursion: the arc walk is an explicit breadth-first search bounded
//! by the body's edge count.

use crate::blend::blend_corner::mixed::leaving;
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::error::topology::TopologyFailure;
use crate::error::{EntityRef, Result, SolidError};
use crate::geom::attribute::{ids, Attribute, AttributeHandlers, Behavior};
use crate::kernel::Kernel;
use crate::math::{det, Vec3};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::trim_extend::is_straight;
use crate::topology::face::p2 as face2;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

const OP: &str = "blend::blend_corner::mixed_saddle";

/// How to build a constant-radius round selection containing two-pass corners.
pub enum MixedSaddlePlan {
    /// No qualifying corner: use the single-pass construction.
    NotApplicable,
    /// Two passes: odd-convexity vertical edges, or a whole planar rim, first; then the
    /// remaining edges plus the edges pass 1 made to join them (tangent arcs linking each
    /// pair, or the rim's mitres continuing each wall edge).
    Passes(MixedSaddlePasses),
}

/// One valence-3 corner where pass 2 rounds the arc left by `odd_pick` on `shared_face`.
#[derive(Debug, Clone, Copy)]
struct SaddleCorner {
    vertex: VertexId,
    odd_pick: usize,
    pair_picks: [usize; 2],
    pair_radius: f64,
    /// How far `odd`'s round reaches along each edge of `pair_picks` from the vertex.
    setback_odd: [f64; 2],
    shared_face: FaceId,
    /// Equal-radius convex corner whose rolling ball reaches or dips past the far cliff
    /// end of `odd_pick`, so pass 2 intentionally consumes pass 1's cylinder whole.
    overflows_odd: bool,
    /// The larger upright of an all-convex corner, square to the pair's plane.
    convex_torus: bool,
}

/// One corner of [`leaning_rim_plan`]: the edges of `pair_picks` share `shared_face` at one
/// radius, and `odd_pick` leans on it with the smaller radius `odd_radius`.
#[derive(Debug, Clone, Copy)]
struct RimCorner {
    vertex: VertexId,
    odd_pick: usize,
    odd_radius: f64,
    pair_picks: [usize; 2],
    shared_face: FaceId,
    /// How far the pair's rounds reach along `odd` from the vertex: the farther of their two
    /// contact lines' crossings with it.
    reach_odd: f64,
    /// How far along each edge of `pair_picks` the pair's contact lines on `shared_face` cross.
    reach_pair: [f64; 2],
}

/// Three picked straight edges between planes that are all of a vertex's edges.
struct PickedCorner {
    /// Each edge's place in the picks, and the edge.
    picks: [(usize, EdgeId); 3],
    radii: [f64; 3],
    faces: [[FaceId; 2]; 3],
    concave: [bool; 3],
}

/// The two-pass plan for qualifying mixed valence-3 corners.
pub struct MixedSaddlePasses {
    /// Original picks that run in pass 1, each with its edge and radius.
    first: Vec<(usize, EdgeId, f64)>,
    /// Original pick indices that run in pass 2 (all remaining picked edges).
    second: Vec<(usize, EdgeId, f64)>,
    /// Edges created by the first pass that the second pass must round.
    corners: Vec<Join>,
    /// Whether pass 1 is a blend of its own, built as one asked alone would be, rather than
    /// one plain pass ([`leaning_rim_plan`]).
    first_alone: bool,
}

struct Join {
    shared_face: FaceId,
    along: Along,
}

enum Along {
    Arc { pair: [usize; 2], radius: f64 },
    Mitre { wall: usize, radius: f64 },
}

/// Result of preparing pass 2 after pass 1 has modified `b`.
pub struct MixedSaddleSecondPass {
    /// Edges for pass 2 (surviving second-pass remnants followed by the new joining edges).
    pub edges: Vec<EdgeId>,
    /// Radius for each edge in `edges`.
    pub sizes: Vec<f64>,
    /// Original pick index for each edge in `edges`, or `None` for a new joining edge.
    pub origin_pick: Vec<Option<usize>>,
    /// Source pick index whose turn metadata each edge in `edges` inherits.
    pub turn_pick: Vec<usize>,
    /// For a rim mitre, the wall pick whose round runs on along it: that round is not
    /// whole where pass 2 drops the mitre. `None` for every other edge.
    pub continues_pick: Vec<Option<usize>>,
    /// Indices in the caller's original `picked` slice consumed whole by pass 1.
    pub dropped_picks: Vec<usize>,
}

// Temporary kernel attributes below `ids::USER_1` (`-1..=-4` are used by ops, separate_ends
// and crossing_ends).
const SECOND_EDGE_ID: u64 = ids::USER_1 - 5;
const SHARED_FACE_ID: u64 = ids::USER_1 - 6;

#[derive(Debug, Clone, PartialEq)]
struct SecondEdge(usize);

impl AttributeHandlers for SecondEdge {}

#[derive(Debug, Clone, PartialEq)]
struct SharedFace(Vec<usize>);

impl AttributeHandlers for SharedFace {}

fn reserve<T>(vec: &mut Vec<T>, count: usize) -> Result<()> {
    vec.try_reserve_exact(count)
        .map_err(|_| SolidError::topology(OP, TopologyFailure::AllocationFailed))
}

fn is_plane(b: &Brep, face: FaceId) -> Result<bool> {
    Ok(matches!(
        face2::surface(b, face)?.map(Surface::kind),
        Some(SurfaceKind::Plane(_))
    ))
}

/// Whether `e` is manifold and straight: a line, or a B-spline within the body's tolerance of
/// its chord (the edges between the flat walls of a tapered sweep are such splines).
fn is_straight_manifold(b: &Brep, e: EdgeId) -> Result<bool> {
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(false);
    };
    Ok(edge::is_manifold(b, e)? && is_straight(curve, b.tolerance())?)
}

fn edge_length(b: &Brep, e: EdgeId) -> Result<Option<f64>> {
    let (Some(s), Some(t)) = edge::start_end_vertices(b, e)? else {
        return Ok(None);
    };
    if s == t {
        return Ok(None);
    }
    let ps = b.vertex(s)?.point;
    let pt = b.vertex(t)?.point;
    let len = ps.distance(pt);
    if !len.is_finite() {
        return Err(SolidError::Degenerate {
            operation: OP,
            entity: Some(EntityRef::Edge(e)),
        });
    }
    Ok(Some(len))
}

fn planar_face_pair(b: &Brep, e: EdgeId) -> Result<Option<[FaceId; 2]>> {
    let faces = edge::faces(b, e, None)?;
    let &[a, z] = faces.as_slice() else {
        return Ok(None);
    };
    if a == z || !is_plane(b, a)? || !is_plane(b, z)? {
        return Ok(None);
    }
    Ok(Some([a, z]))
}

fn shared_face_of(f1: [FaceId; 2], f2: [FaceId; 2]) -> Option<(FaceId, FaceId, FaceId)> {
    let [a0, a1] = f1;
    let [b0, b1] = f2;
    if a0 == b0 && a1 != b1 {
        Some((a0, a1, b1))
    } else if a0 == b1 && a1 != b0 {
        Some((a0, a1, b0))
    } else if a1 == b0 && a0 != b1 {
        Some((a1, a0, b1))
    } else if a1 == b1 && a0 != b0 {
        Some((a1, a0, b0))
    } else {
        None
    }
}

// Avoid `f64::clamp`, which `scripts/ci/check_panic_sites.py` tracks as a panic site.
#[allow(clippy::manual_clamp)]
fn clamp_unit(x: f64) -> f64 {
    if x < -1.0 {
        -1.0
    } else if x > 1.0 {
        1.0
    } else {
        x
    }
}

/// On a plane square to two cylindrical walls, the rim rounds are tori. At the wall
/// their intersection leaves along the walls' common ruling. At the plane their
/// normals agree, so a smaller ball rolling along the intersection closes up there.
/// This builds the corner without needing a setback beyond the rail crossing, which
/// a neighbouring mitre can cut off. The tight corner between planes uses its
/// biquadratic patch instead: its flanks must be cylinders.
///
/// The single pass builds these selections with a setback corner wherever the
/// setback has room, so the caller asks this plan only after the single pass and
/// every other route refused a corner: a selection that built keeps its result.
///
/// # Errors
/// Cancellation, allocation or topology/geometry query errors on `b`.
pub fn curved_rim_plan(
    k: &Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    sizes: &[f64],
) -> Result<MixedSaddlePlan> {
    if picked.len() != sizes.len() || picked.len() < 3 {
        return Ok(MixedSaddlePlan::NotApplicable);
    }
    let r = sizes.iter().copied().fold(0.0, f64::max);
    if !sizes.iter().any(|&s| s < r) || !sizes.iter().all(|&s| s.is_finite() && s > 0.0) {
        return Ok(MixedSaddlePlan::NotApplicable);
    }
    let (first, second): (Vec<_>, Vec<_>) = picked
        .iter()
        .zip(sizes)
        .enumerate()
        .map(|(i, (&e, &s))| (i, e, s))
        .partition(|&(_, _, s)| s == r);
    let [(_, e, _), _, ..] = first.as_slice() else {
        return Ok(MixedSaddlePlan::NotApplicable);
    };
    // Take the whole rim together: an unpicked wall still ends at a turn of
    // the rim, and that turn determines where the adjacent rails stop.
    let mut plane = None;
    for f in edge::faces(b, *e, None)? {
        if let Some(SurfaceKind::Plane(p)) = face2::surface(b, f)?.map(Surface::kind) {
            let rim = crate::topology::face::p4::edges(b, f, None, false, None)?;
            k.check_cancelled(OP)?;
            if rim.len() == first.len() && first.iter().all(|&(_, e, _)| rim.contains(&e)) {
                plane = Some((f, p.is_planar().1));
                break;
            }
        }
    }
    let Some((shared_face, normal)) = plane else {
        return Ok(MixedSaddlePlan::NotApplicable);
    };
    let mut corners = Vec::new();
    for &(wall, edge, radius) in &second {
        k.check_cancelled(OP)?;
        let (Some(a), Some(z)) = edge::start_end_vertices(b, edge)? else {
            return Ok(MixedSaddlePlan::NotApplicable);
        };
        for v in [a, z] {
            let pair = vertex::edges(b, v, Some(shared_face))?;
            if pair.is_empty() {
                continue;
            }
            let &[left, right] = pair.as_slice() else {
                return Ok(MixedSaddlePlan::NotApplicable);
            };
            let Some(length) = edge_length(b, edge)? else {
                return Ok(MixedSaddlePlan::NotApplicable);
            };
            let room = length > r + b.tolerance();
            if left == right || vertex::edges(b, v, None)?.len() != 3 || !room {
                return Ok(MixedSaddlePlan::NotApplicable);
            }
            let walls = edge::faces(b, edge, None)?;
            if !matches!(walls.as_slice(), [f, g] if f != g) {
                return Ok(MixedSaddlePlan::NotApplicable);
            }
            for f in walls {
                let Some(SurfaceKind::Cone(c)) = face2::surface(b, f)?.map(Surface::kind) else {
                    return Ok(MixedSaddlePlan::NotApplicable);
                };
                // As square as the mitre's own section construction needs.
                if !(c.is_cylinder()
                    && c.semi_angle_deg() == 0.0
                    && c.rev().position().z_axis().cross(normal).length()
                        <= super::section_mitre::AGREE * normal.length())
                {
                    return Ok(MixedSaddlePlan::NotApplicable);
                }
            }
            let concave = is_concave_edge(k, b, edge)?;
            if is_concave_edge(k, b, left)? != concave || is_concave_edge(k, b, right)? != concave {
                return Ok(MixedSaddlePlan::NotApplicable);
            }
            corners.push(Join {
                shared_face,
                along: Along::Mitre { wall, radius },
            });
        }
    }
    if corners.is_empty() {
        return Ok(MixedSaddlePlan::NotApplicable);
    }
    Ok(MixedSaddlePlan::Passes(MixedSaddlePasses {
        first,
        second,
        corners,
        first_alone: false,
    }))
}

/// For an equal-radius convex valence-3 corner between planes, finds the unique edge whose
/// length does not exceed the rolling-ball reach `radius` (so the ball's contacts on the
/// adjacent walls reach or dip past that edge's far end), provided that edge is square to
/// the opposite shared face and its far vertex meets only non-concave (cliff) edges.
fn overflowing_equal_odd_slot(
    k: &Kernel,
    b: &mut Brep,
    v: VertexId,
    edges: [EdgeId; 3],
    radius: f64,
    tol: f64,
) -> Result<Option<usize>> {
    let [e0, e1, e2] = edges;
    let dirs = [
        leaving(k, b, e0, v, OP)?,
        leaving(k, b, e1, v, OP)?,
        leaving(k, b, e2, v, OP)?,
    ];
    let mut found: Option<usize> = None;
    for (slot, (&edge_id, &dir_odd)) in edges.iter().zip(&dirs).enumerate() {
        let Some(len) = edge_length(b, edge_id)? else {
            continue;
        };
        if !(len.is_finite() && len <= radius + 10.0 * tol) {
            continue;
        }
        let [p0, p1] = match slot {
            0 => [1usize, 2],
            1 => [0, 2],
            _ => [0, 1],
        };
        let (Some(&dir_a), Some(&dir_b)) = (dirs.get(p0), dirs.get(p1)) else {
            continue;
        };
        if dir_odd.dot(dir_a).abs() > 1e-6 || dir_odd.dot(dir_b).abs() > 1e-6 {
            continue;
        }
        let (Some(v0), Some(v1)) = edge::start_end_vertices(b, edge_id)? else {
            continue;
        };
        let v_far = if v0 == v { v1 } else { v0 };
        let far_inc = vertex::edges(b, v_far, None)?;
        let mut far_has_other = false;
        let mut far_has_concave = false;
        for other in far_inc {
            if other == edge_id {
                continue;
            }
            if is_concave_edge(k, b, other)? {
                far_has_concave = true;
                break;
            }
            far_has_other = true;
        }
        if !far_has_other || far_has_concave {
            continue;
        }
        if found.is_some() {
            return Ok(None);
        }
        found = Some(slot);
    }
    Ok(found)
}

/// Whether two radii are one.
fn eq_r(a: f64, z: f64) -> bool {
    (a - z).abs() <= 1e-12 * a.max(z).max(1.0)
}

/// The distinct end vertices of the picked edges, in the picks' order.
fn ends_of_picks(k: &Kernel, b: &Brep, picked: &[EdgeId]) -> Result<Vec<VertexId>> {
    let mut vertices = Vec::new();
    for &e in picked {
        k.check_cancelled(OP)?;
        let (Some(s), Some(t)) = edge::start_end_vertices(b, e)? else {
            continue;
        };
        if !vertices.contains(&s) {
            vertices.push(s);
        }
        if !vertices.contains(&t) {
            vertices.push(t);
        }
    }
    Ok(vertices)
}

/// The corner at `v` where its edges are three, all picked at finite positive radii, each
/// straight between two planes.
fn picked_corner(
    k: &Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    sizes: &[f64],
    v: VertexId,
) -> Result<Option<PickedCorner>> {
    let incident = vertex::edges(b, v, None)?;
    let &[e0, e1, e2] = incident.as_slice() else {
        return Ok(None);
    };
    if e0 == e1 || e1 == e2 || e0 == e2 {
        return Ok(None);
    }
    let (Some(i0), Some(i1), Some(i2)) = (
        picked.iter().position(|&e| e == e0),
        picked.iter().position(|&e| e == e1),
        picked.iter().position(|&e| e == e2),
    ) else {
        return Ok(None);
    };
    let picks = [(i0, e0), (i1, e1), (i2, e2)];
    let mut radii = [0.0_f64; 3];
    let mut faces = [[FaceId::from_index(0); 2]; 3];
    for ((&(idx, e), r_dst), f_dst) in picks.iter().zip(&mut radii).zip(&mut faces) {
        let Some(&rad) = sizes.get(idx) else {
            return Ok(None);
        };
        if !(rad.is_finite() && rad > 0.0 && is_straight_manifold(b, e)?) {
            return Ok(None);
        }
        let Some(fp) = planar_face_pair(b, e)? else {
            return Ok(None);
        };
        *r_dst = rad;
        *f_dst = fp;
    }
    let concave = [
        is_concave_edge(k, b, e0)?,
        is_concave_edge(k, b, e1)?,
        is_concave_edge(k, b, e2)?,
    ];
    Ok(Some(PickedCorner {
        picks,
        radii,
        faces,
        concave,
    }))
}

impl PickedCorner {
    /// Check the walls, angle and remaining length of both rim edges for this choice of
    /// first-pass edge. The same checks apply when the opposite end chose that edge.
    fn saddle(
        &self,
        k: &Kernel,
        b: &Brep,
        v: VertexId,
        odd_slot: usize,
        overflows_odd: bool,
    ) -> Result<Option<SaddleCorner>> {
        let (triple, radii, face_pairs) = (&self.picks, &self.radii, &self.faces);
        let [c0, c1, c2] = self.concave;
        let is_mixed = c0 != c1 || c0 != c2;
        let tol = b.tolerance().max(1e-7);
        let [p0, p1] = match odd_slot {
            0 => [1usize, 2],
            1 => [0, 2],
            _ => [0, 1],
        };
        let (
            Some(&(odd_pick, odd_edge)),
            Some(&(pa_pick, pa_edge)),
            Some(&(pb_pick, pb_edge)),
            Some(&r_odd),
            Some(&r_a),
            Some(&r_b),
            Some(&f_odd),
            Some(&f_a),
            Some(&f_b),
        ) = (
            triple.get(odd_slot),
            triple.get(p0),
            triple.get(p1),
            radii.get(odd_slot),
            radii.get(p0),
            radii.get(p1),
            face_pairs.get(odd_slot),
            face_pairs.get(p0),
            face_pairs.get(p1),
        )
        else {
            return Ok(None);
        };

        // The two pair rounds must share one constant radius so pass 2 rolls a single constant
        // radius along the pass-1 arc.
        if !eq_r(r_a, r_b) {
            return Ok(None);
        }
        let Some((shared_face, wall_a, wall_b)) = shared_face_of(f_a, f_b) else {
            return Ok(None);
        };
        if !((f_odd == [wall_a, wall_b]) || (f_odd == [wall_b, wall_a])) {
            return Ok(None);
        }

        let dir_odd = leaving(k, b, odd_edge, v, OP)?;
        let dir_a = leaving(k, b, pa_edge, v, OP)?;
        let dir_b = leaving(k, b, pb_edge, v, OP)?;
        // `odd` square to `shared_face`: pass 1's cylinder meets `shared_face` in an exact
        // circular arc perpendicular to `odd`, which the exact torus, saddle and TightCorner
        // of pass 2 are built on. A same-convexity `odd` of the larger radius may lean (the
        // upright edge between two drafted walls): its cylinder meets `shared_face` in an arc
        // of an ellipse, still tangent to both edges of the pair, and pass 2 rolls `r` round
        // that foot as along any other edge. One of the smaller radius is [`leaning_rim_plan`]'s.
        let (lean_a, lean_b) = (dir_odd.dot(dir_a), dir_odd.dot(dir_b));
        let square = lean_a.abs() <= 1e-6 && lean_b.abs() <= 1e-6;
        if !square && (is_mixed || r_odd <= r_a) {
            return Ok(None);
        }

        let cos_2theta = clamp_unit(dir_a.dot(dir_b));
        let half_angle = 0.5 * det::acos(cos_2theta);
        let sin_theta = det::sin(half_angle);
        let cos_theta = det::cos(half_angle);
        if sin_theta <= 1e-4 || cos_theta <= 1e-4 {
            return Ok(None);
        }
        // For mixed-convexity corners, below the fold the single pass already builds the exact
        // torus inside `A`: leave it alone. Same-convexity unequal-radius corners always build
        // the exact torus (R > r) or exact rational TightCorner (R < r) in two passes.
        if is_mixed {
            let r_fold = r_a * sin_theta / (1.0 - sin_theta);
            if r_odd < r_fold * (1.0 - 1e-6) {
                return Ok(None);
            }
        }
        // Where `odd`'s round leaves each edge of the pair, measured from the vertex: its
        // rail on a wall runs along `odd`, `r_odd cot(alpha / 2)` from it (`alpha` the angle
        // between the walls, measured square to `odd`), and crosses the pair's edge on that
        // wall, which stands at the sine of its angle with `odd` to it. Square to `odd` that
        // is `r_odd cot(theta)` on both.
        let setback_odd = if square {
            [r_odd * (cos_theta / sin_theta); 2]
        } else {
            let (sin_a, sin_b) = (
                det::sqrt(1.0 - lean_a * lean_a),
                det::sqrt(1.0 - lean_b * lean_b),
            );
            if sin_a <= 1e-4 || sin_b <= 1e-4 {
                return Ok(None);
            }
            let half_alpha =
                0.5 * det::acos(clamp_unit((cos_2theta - lean_a * lean_b) / (sin_a * sin_b)));
            let (sin_half, cos_half) = (det::sin(half_alpha), det::cos(half_alpha));
            if sin_half <= 1e-4 || cos_half <= 1e-4 {
                return Ok(None);
            }
            let rail = r_odd * (cos_half / sin_half);
            [rail / sin_a, rail / sin_b]
        };
        let (Some(len_a), Some(len_b)) = (edge_length(b, pa_edge)?, edge_length(b, pb_edge)?)
        else {
            return Ok(None);
        };
        // Require both pair edges to retain positive length past `odd`'s setback so pass 1
        // leaves remnants joining the new arc edge on `shared_face`.
        let [setback_a, setback_b] = setback_odd;
        if setback_a + 10.0 * tol >= len_a || setback_b + 10.0 * tol >= len_b {
            return Ok(None);
        }

        Ok(Some(SaddleCorner {
            vertex: v,
            odd_pick,
            pair_picks: [pa_pick, pb_pick],
            pair_radius: r_a,
            setback_odd,
            shared_face,
            overflows_odd,
            convex_torus: square && self.concave == [false; 3] && r_odd > r_a && !eq_r(r_odd, r_a),
        }))
    }
}

/// The other ends of the uprights of `tori`, where their radius is the rim's: on that cap the
/// cylinder's offset by its own radius collapses to its axis, and both neighbouring rounds close
/// the arc at the same ball. Take these pairs of ends only for uprights and whole constant-radius
/// rims, every picked edge one of them, with every wall square to its cap, including the walls
/// away from the uprights. A rim is the outline of its cap that the uprights stand on: a hole in
/// the cap has an outline of its own. Every one of `balls` is such an end, or none is taken.
fn opposite_balls(
    k: &Kernel,
    b: &Brep,
    picked: &[EdgeId],
    sizes: &[f64],
    tori: &[SaddleCorner],
    balls: &[(VertexId, PickedCorner)],
) -> Result<Option<Vec<SaddleCorner>>> {
    let mut remaining: std::collections::BTreeMap<_, _> =
        picked.iter().copied().zip(sizes.iter().copied()).collect();
    let all_convex = tori.iter().all(|t| t.convex_torus);
    if balls.is_empty() || !all_convex || remaining.len() != picked.len() {
        return Ok(None);
    }
    let mut ends = Vec::new();
    for (v, ball) in balls {
        k.check_cancelled(OP)?;
        let [radius, ..] = ball.radii;
        // the one upright of this corner that has a torus at its other end
        let mut slots = (0..3).filter(|&slot| {
            ball.picks
                .get(slot)
                .is_some_and(|&(pick, _)| tori.iter().any(|t| t.odd_pick == pick && t.vertex != *v))
        });
        let (Some(slot), None) = (slots.next(), slots.next()) else {
            return Ok(None);
        };
        if ball.radii != [radius; 3] {
            return Ok(None);
        }
        let Some(end) = ball.saddle(k, b, *v, slot, false)? else {
            return Ok(None);
        };
        ends.push(end);
    }
    let corners = || tori.iter().chain(&ends);
    for corner in corners() {
        if let (Some(&upright), Some(&radius)) =
            (picked.get(corner.odd_pick), sizes.get(corner.odd_pick))
        {
            // both ends of an upright name it
            if remaining.remove(&upright).is_some_and(|r| r != radius) {
                return Ok(None);
            }
        }
    }
    let mut rims = Vec::new();
    for corner in corners() {
        k.check_cancelled(OP)?;
        let cap = corner.shared_face;
        let (Some(&upright), Some(&beside)) = (
            picked.get(corner.odd_pick),
            corner.pair_picks.first().and_then(|&p| picked.get(p)),
        ) else {
            return Ok(None);
        };
        let Some(SurfaceKind::Plane(plane)) = face2::surface(b, cap)?.map(Surface::kind) else {
            return Ok(None);
        };
        // Both cuts must be circles, not the ellipses of a leaning wall. Use the
        // square-plane test of the rim's section mitres, as in `curved_rim_plan`.
        let axis = leaving(k, b, upright, corner.vertex, OP)?;
        let normal = plane.is_planar().1;
        if axis.cross(normal).length() > super::section_mitre::AGREE * normal.length() {
            return Ok(None);
        }
        let mut outline = None;
        for l in face2::loops(b, cap, false, None)? {
            let edges = crate::topology::face::p4::edges(b, cap, None, true, Some(&[l]))?;
            if edges.contains(&beside) {
                outline = Some((l, edges));
                break;
            }
        }
        let Some((l, edges)) = outline else {
            return Ok(None);
        };
        if rims.contains(&(cap, l)) {
            continue;
        }
        rims.push((cap, l));
        for e in edges {
            k.check_cancelled(OP)?;
            if remaining.remove(&e) != Some(corner.pair_radius) || !is_straight_manifold(b, e)? {
                return Ok(None);
            }
            let wall = match *edge::faces(b, e, None)?.as_slice() {
                [a, z] if a == cap && z != cap => z,
                [a, z] if z == cap && a != cap => a,
                _ => return Ok(None),
            };
            let Some(SurfaceKind::Plane(side)) = face2::surface(b, wall)?.map(Surface::kind) else {
                return Ok(None);
            };
            if !normal
                .direction_cosine(side.is_planar().1, 0.0)
                .is_some_and(|cos| cos.abs() <= super::section_mitre::AGREE)
            {
                return Ok(None);
            }
        }
    }
    Ok(remaining.is_empty().then_some(ends))
}

/// Plan two passes for a constant-radius round selection containing qualifying valence-3
/// corners between planes (kinds 1 and 2 above).
///
/// # Errors
/// Cancellation, allocation or topology/geometry query errors on `b`.
pub fn mixed_saddle_plan(
    k: &Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    sizes: &[f64],
) -> Result<MixedSaddlePlan> {
    if picked.len() != sizes.len() || picked.len() < 3 {
        return Ok(MixedSaddlePlan::NotApplicable);
    }

    let vertices = ends_of_picks(k, b, picked)?;

    let mut candidates = Vec::new();
    let mut balls = Vec::new();
    for v in vertices {
        k.check_cancelled(OP)?;
        let Some(corner) = picked_corner(k, b, picked, sizes, v)? else {
            continue;
        };
        let concave = corner.concave;
        let concave_count = concave.iter().filter(|&&c| c).count();
        let is_mixed = concave_count == 1 || concave_count == 2;
        let tol = b.tolerance().max(1e-7);
        let (odd_slot, overflows_odd) = if is_mixed {
            let odd_is_concave = concave_count == 1;
            let Some(slot) = concave.iter().position(|&c| c == odd_is_concave) else {
                continue;
            };
            (slot, false)
        } else {
            // Same-convexity valence-3 corner (all convex or all concave): require a unique
            // edge whose radius differs from an equal-radius pair, or an all-convex equal-radius
            // corner whose rolling ball reaches or dips past the cliff end of one short square
            // edge (building that short edge first lets pass 2 clip the sphere at the cliff).
            let [r0, r1, r2] = corner.radii;
            if eq_r(r0, r1) && !eq_r(r2, r0) {
                (2, false)
            } else if eq_r(r0, r2) && !eq_r(r1, r0) {
                (1, false)
            } else if eq_r(r1, r2) && !eq_r(r0, r1) {
                (0, false)
            } else if concave_count == 0 && eq_r(r0, r1) && eq_r(r0, r2) {
                let edges = corner.picks.map(|(_, e)| e);
                let Some(slot) = overflowing_equal_odd_slot(k, b, v, edges, r0, tol)? else {
                    // No distinguished edge here. Only the opposite end can supply one.
                    balls.push((v, corner));
                    continue;
                };
                (slot, true)
            } else {
                continue;
            }
        };
        if let Some(c) = corner.saddle(k, b, v, odd_slot, overflows_odd)? {
            candidates.push(c);
        }
    }

    if let Some(ends) = opposite_balls(k, b, picked, sizes, &candidates, &balls)? {
        candidates.extend(ends);
    }

    if candidates.is_empty() {
        return Ok(MixedSaddlePlan::NotApplicable);
    }

    // Filter candidate `odd` edges: every endpoint of an `odd` edge must either be a
    // qualifying `SaddleCorner` for that `odd` edge or carry no other picked edges, and no
    // `odd` edge may also appear in another corner's `pair_picks`.
    let mut active_odd = vec![false; picked.len()];
    for c in &candidates {
        if let Some(slot) = active_odd.get_mut(c.odd_pick) {
            *slot = true;
        }
    }
    for (idx, &e) in picked.iter().enumerate() {
        if !active_odd.get(idx).copied().unwrap_or(false) {
            continue;
        }
        let (Some(v0), Some(v1)) = edge::start_end_vertices(b, e)? else {
            if let Some(slot) = active_odd.get_mut(idx) {
                *slot = false;
            }
            continue;
        };
        let mut ok = true;
        for v_end in [v0, v1] {
            let is_saddle_end = candidates
                .iter()
                .any(|c| c.odd_pick == idx && c.vertex == v_end);
            if is_saddle_end {
                continue;
            }
            // Non-saddle end must not share the vertex with any other picked edge.
            let inc = vertex::edges(b, v_end, None)?;
            if inc
                .iter()
                .any(|&other| other != e && picked.contains(&other))
            {
                ok = false;
                break;
            }
        }
        if !ok {
            if let Some(slot) = active_odd.get_mut(idx) {
                *slot = false;
            }
        }
    }
    // Keep only corners whose odd edge survived and whose pair edges are not themselves
    // scheduled for pass 1.
    let mut corners: Vec<SaddleCorner> = candidates
        .into_iter()
        .filter(|c| {
            let [p0, p1] = c.pair_picks;
            active_odd.get(c.odd_pick).copied().unwrap_or(false)
                && !active_odd.get(p0).copied().unwrap_or(false)
                && !active_odd.get(p1).copied().unwrap_or(false)
        })
        .collect();
    if corners.is_empty() {
        return Ok(MixedSaddlePlan::NotApplicable);
    }

    // Ensure every pair edge retains positive length past pass-1 setbacks, and every odd edge
    // retains positive length past pass-2 pair radii (so pass 2 does not consume the pass-1
    // cylinder whole, e.g. a full-round plate where `r_top + r_bot >= H`).
    let tol = b.tolerance().max(1e-7);
    let mut used_setback = vec![0.0_f64; picked.len()];
    let mut used_odd_reach = vec![0.0_f64; picked.len()];
    let mut corners_on_odd = vec![0usize; picked.len()];
    for c in &corners {
        for (p, setback) in c.pair_picks.into_iter().zip(c.setback_odd) {
            if let Some(sum) = used_setback.get_mut(p) {
                *sum += setback;
            }
        }
        if let Some(sum) = used_odd_reach.get_mut(c.odd_pick) {
            *sum += c.pair_radius;
        }
        if let Some(count) = corners_on_odd.get_mut(c.odd_pick) {
            *count += 1;
        }
    }
    let mut crowded = vec![false; picked.len()];
    let mut odd_consumed = vec![false; picked.len()];
    for (idx, (&e, (&sum, &reach))) in picked
        .iter()
        .zip(used_setback.iter().zip(&used_odd_reach))
        .enumerate()
    {
        if sum > 0.0 {
            let fits = edge_length(b, e)?.is_some_and(|len| sum + 10.0 * tol < len);
            if !fits {
                if let Some(flag) = crowded.get_mut(idx) {
                    *flag = true;
                }
            }
        }
        if reach > 0.0 {
            let len = edge_length(b, e)?;
            let single_overflow = corners_on_odd.get(idx).copied().unwrap_or(0) == 1
                && corners.iter().any(|c| c.odd_pick == idx && c.overflows_odd);
            if !single_overflow {
                let fits = len.is_some_and(|l| l.is_finite() && reach + 10.0 * tol < l);
                if !fits {
                    if let Some(flag) = odd_consumed.get_mut(idx) {
                        *flag = true;
                    }
                }
            }
        }
    }
    if crowded.iter().any(|&c| c) || odd_consumed.iter().any(|&c| c) {
        let mut drop_odd = odd_consumed;
        for c in &corners {
            let [p0, p1] = c.pair_picks;
            if crowded.get(p0).copied().unwrap_or(false)
                || crowded.get(p1).copied().unwrap_or(false)
            {
                if let Some(flag) = drop_odd.get_mut(c.odd_pick) {
                    *flag = true;
                }
            }
        }
        corners.retain(|c| !drop_odd.get(c.odd_pick).copied().unwrap_or(false));
    }
    if corners.is_empty() {
        return Ok(MixedSaddlePlan::NotApplicable);
    }

    let mut in_first = vec![false; picked.len()];
    for c in &corners {
        if let Some(slot) = in_first.get_mut(c.odd_pick) {
            *slot = true;
        }
    }
    let mut first = Vec::new();
    let mut second = Vec::new();
    reserve(&mut first, picked.len())?;
    reserve(&mut second, picked.len())?;
    for (i, (&e, &s)) in picked.iter().zip(sizes).enumerate() {
        if in_first.get(i).copied().unwrap_or(false) {
            first.push((i, e, s));
        } else {
            second.push((i, e, s));
        }
    }
    if first.is_empty() || second.is_empty() {
        return Ok(MixedSaddlePlan::NotApplicable);
    }

    Ok(MixedSaddlePlan::Passes(MixedSaddlePasses {
        first,
        second,
        corners: corners
            .into_iter()
            .map(|c| Join {
                shared_face: c.shared_face,
                along: Along::Arc {
                    pair: c.pair_picks,
                    radius: c.pair_radius,
                },
            })
            .collect(),
        first_alone: false,
    }))
}

/// The cotangent of half the angle between the directions `x` and `y` seen along `edge`, all
/// three unit vectors leaving one corner: how far from `edge`, for a radius of 1, a round of it
/// touches the faces `x` and `y` lie in. `None` where they lie along it or in one plane.
fn contact_of_unit_round(edge: Vec3, x: Vec3, y: Vec3) -> Option<f64> {
    let (cos_x, cos_y) = (edge.dot(x), edge.dot(y));
    let (sin_x, sin_y) = (
        det::sqrt((1.0 - cos_x * cos_x).max(0.0)),
        det::sqrt((1.0 - cos_y * cos_y).max(0.0)),
    );
    if sin_x <= 1e-4 || sin_y <= 1e-4 {
        return None;
    }
    let half = 0.5 * det::acos(clamp_unit((x.dot(y) - cos_x * cos_y) / (sin_x * sin_y)));
    let (sin_half, cos_half) = (det::sin(half), det::cos(half));
    (sin_half > 1e-4 && cos_half > 1e-4).then(|| cos_half / sin_half)
}

/// The corner of [`leaning_rim_plan`] at `v`, where there is one: three picked edges of one
/// convexity between planes, two of one radius on a shared face and the third leaning on that
/// face with a smaller one.
fn rim_corner(
    k: &Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    sizes: &[f64],
    v: VertexId,
) -> Result<Option<RimCorner>> {
    let Some(corner) = picked_corner(k, b, picked, sizes, v)? else {
        return Ok(None);
    };
    let [c0, c1, c2] = corner.concave;
    if c0 != c1 || c0 != c2 {
        return Ok(None);
    }
    let ([p0, p1, p2], [r0, r1, r2], [f0, f1, f2]) = (corner.picks, corner.radii, corner.faces);
    let (odd, pair, r_odd, r_pair, f_odd, f_pair) = if eq_r(r0, r1) && !eq_r(r2, r0) {
        (p2, [p0, p1], r2, r0, f2, [f0, f1])
    } else if eq_r(r0, r2) && !eq_r(r1, r0) {
        (p1, [p0, p2], r1, r0, f1, [f0, f2])
    } else if eq_r(r1, r2) && !eq_r(r0, r1) {
        (p0, [p1, p2], r0, r1, f0, [f1, f2])
    } else {
        return Ok(None);
    };
    if r_odd >= r_pair {
        return Ok(None);
    }
    let ([(pick_a, edge_a), (pick_b, edge_b)], [f_a, f_b]) = (pair, f_pair);
    let Some((shared_face, wall_a, wall_b)) = shared_face_of(f_a, f_b) else {
        return Ok(None);
    };
    if f_odd != [wall_a, wall_b] && f_odd != [wall_b, wall_a] {
        return Ok(None);
    }
    let dir_odd = leaving(k, b, odd.1, v, OP)?;
    let dir_a = leaving(k, b, edge_a, v, OP)?;
    let dir_b = leaving(k, b, edge_b, v, OP)?;
    let (lean_a, lean_b) = (dir_odd.dot(dir_a), dir_odd.dot(dir_b));
    // square to the shared face: a corner of `mixed_saddle_plan`, on its exact patch
    if lean_a.abs() <= 1e-6 && lean_b.abs() <= 1e-6 {
        return Ok(None);
    }
    let (Some(cot_a), Some(cot_b)) = (
        contact_of_unit_round(dir_a, dir_b, dir_odd),
        contact_of_unit_round(dir_b, dir_a, dir_odd),
    ) else {
        return Ok(None);
    };
    // the pair's contact lines, this far from its edges on the shared face and on the walls
    let (off_a, off_b) = (r_pair * cot_a, r_pair * cot_b);
    let cos = dir_a.dot(dir_b);
    let sin = det::sqrt((1.0 - cos * cos).max(0.0));
    let (sin_a, sin_b) = (
        det::sqrt((1.0 - lean_a * lean_a).max(0.0)),
        det::sqrt((1.0 - lean_b * lean_b).max(0.0)),
    );
    if sin <= 1e-4 || sin_a <= 1e-4 || sin_b <= 1e-4 {
        return Ok(None);
    }
    Ok(Some(RimCorner {
        vertex: v,
        odd_pick: odd.0,
        odd_radius: r_odd,
        pair_picks: [pick_a, pick_b],
        shared_face,
        reach_odd: (off_a / sin_a).max(off_b / sin_b),
        reach_pair: [
            ((off_b + off_a * cos) / sin).max(0.0),
            ((off_a + off_b * cos) / sin).max(0.0),
        ],
    }))
}

/// Which picks go with the pairs of `corners`: the pairs, and every pick joined to them at a
/// vertex that is not one of `corners`' own. The walk visits each pick once.
fn picks_joined_to_pairs(
    k: &Kernel,
    b: &Brep,
    picked: &[EdgeId],
    corners: &[RimCorner],
) -> Result<Vec<bool>> {
    let mut joined = vec![false; picked.len()];
    let mut next: Vec<usize> = corners.iter().flat_map(|c| c.pair_picks).collect();
    while let Some(pick) = next.pop() {
        k.check_cancelled(OP)?;
        let (Some(slot), Some(&e)) = (joined.get_mut(pick), picked.get(pick)) else {
            continue;
        };
        if std::mem::replace(slot, true) {
            continue;
        }
        let (Some(s), Some(t)) = edge::start_end_vertices(b, e)? else {
            continue;
        };
        for v in [s, t] {
            if corners.iter().any(|c| c.vertex == v) {
                continue;
            }
            for other in vertex::edges(b, v, None)? {
                next.extend(picked.iter().position(|&p| p == other));
            }
        }
    }
    Ok(joined)
}

/// Plan two passes for a selection with corners of kind 3 (module docs): two rounds of one
/// radius on a flat face and a smaller one on the edge that leans on it between the two walls,
/// all of one convexity. The pairs, and what the selection joins to them elsewhere, go first;
/// the leaning edges follow with every other pick, each along the mitre its corner's pair left.
///
/// The caller asks [`mixed_saddle_plan`] first. A corner stays with its three edges in one pass
/// (a setback corner) where the pair's rounds would use up the leaning edge or one of the
/// pair's, or where the selection joins the leaning edge to the pair by another way too, so
/// that no order of the two exists.
///
/// # Errors
/// Cancellation, allocation or topology/geometry query errors on `b`.
pub fn leaning_rim_plan(
    k: &Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    sizes: &[f64],
) -> Result<MixedSaddlePlan> {
    if picked.len() != sizes.len() || picked.len() < 3 {
        return Ok(MixedSaddlePlan::NotApplicable);
    }
    let mut corners = Vec::new();
    for v in ends_of_picks(k, b, picked)? {
        k.check_cancelled(OP)?;
        corners.extend(rim_corner(k, b, picked, sizes, v)?);
    }
    let tol = b.tolerance().max(1e-7);
    // Each round drops a corner or is the last.
    let first_picks = loop {
        if corners.is_empty() {
            return Ok(MixedSaddlePlan::NotApplicable);
        }
        let mut used = vec![0.0_f64; picked.len()];
        for c in &corners {
            let [reach_a, reach_b] = c.reach_pair;
            let [pick_a, pick_b] = c.pair_picks;
            for (pick, reach) in [
                (c.odd_pick, c.reach_odd),
                (pick_a, reach_a),
                (pick_b, reach_b),
            ] {
                if let Some(sum) = used.get_mut(pick) {
                    *sum += reach;
                }
            }
        }
        let mut whole = Vec::new();
        reserve(&mut whole, picked.len())?;
        for (&e, &sum) in picked.iter().zip(&used) {
            whole.push(sum > 0.0 && edge_length(b, e)?.is_none_or(|len| sum + 10.0 * tol >= len));
        }
        let joined = picks_joined_to_pairs(k, b, picked, &corners)?;
        let is = |flags: &[bool], pick: usize| flags.get(pick).copied().unwrap_or(false);
        let before = corners.len();
        corners.retain(|c| {
            let [pick_a, pick_b] = c.pair_picks;
            !is(&joined, c.odd_pick) && ![c.odd_pick, pick_a, pick_b].iter().any(|&p| is(&whole, p))
        });
        if corners.len() == before {
            break joined;
        }
    };
    let mut first = Vec::new();
    let mut second = Vec::new();
    reserve(&mut first, picked.len())?;
    reserve(&mut second, picked.len())?;
    for (i, ((&e, &s), &goes_first)) in picked.iter().zip(sizes).zip(&first_picks).enumerate() {
        if goes_first {
            first.push((i, e, s));
        } else {
            second.push((i, e, s));
        }
    }
    Ok(MixedSaddlePlan::Passes(MixedSaddlePasses {
        first,
        second,
        corners: corners
            .into_iter()
            .map(|c| Join {
                shared_face: c.shared_face,
                along: Along::Mitre {
                    wall: c.odd_pick,
                    radius: c.odd_radius,
                },
            })
            .collect(),
        first_alone: true,
    }))
}

/// Find the chain of edges in `b` connecting any vertex in `starts` to any vertex in `targets`,
/// stepping only along edges not in `blocked` that lie between one face in `made_faces` and
/// one face in `shared_faces`.
fn find_arc_chain(
    k: &Kernel,
    b: &Brep,
    starts: &[VertexId],
    targets: &[VertexId],
    made_faces: &[FaceId],
    shared_faces: &[FaceId],
    blocked: &[EdgeId],
) -> Result<Vec<EdgeId>> {
    // Gather all candidate arc edges between `made_faces` and `shared_faces`.
    let mut arc_edges = Vec::new();
    for &e in b.edge_list() {
        k.check_cancelled(OP)?;
        if blocked.contains(&e) {
            continue;
        }
        let faces = edge::faces(b, e, None)?;
        let &[f0, f1] = faces.as_slice() else {
            continue;
        };
        let on_boundary = (made_faces.contains(&f0) && shared_faces.contains(&f1))
            || (made_faces.contains(&f1) && shared_faces.contains(&f0));
        if !on_boundary {
            continue;
        }
        let (Some(u), Some(v)) = edge::start_end_vertices(b, e)? else {
            continue;
        };
        if u != v {
            arc_edges.push((e, u, v));
        }
    }

    // Direct single-edge arc (the standard case).
    for &(e, u, v) in &arc_edges {
        if (starts.contains(&u) && targets.contains(&v))
            || (starts.contains(&v) && targets.contains(&u))
        {
            return Ok(vec![e]);
        }
    }

    // Multi-segment arc (e.g., split by a cylinder seam): BFS over `arc_edges`.
    let mut visited: Vec<VertexId> = Vec::new();
    let mut parent: Vec<Option<(usize, EdgeId)>> = Vec::new();
    for &s in starts {
        if !visited.contains(&s) {
            visited.push(s);
            parent.push(None);
        }
    }
    let mut head = 0usize;
    let mut goal_node = None;
    let limit = arc_edges
        .len()
        .saturating_add(visited.len())
        .saturating_add(1);
    while head < visited.len() && head < limit {
        k.check_cancelled(OP)?;
        let Some(&cur) = visited.get(head) else {
            break;
        };
        if targets.contains(&cur) && parent.get(head).copied().flatten().is_some() {
            goal_node = Some(head);
            break;
        }
        for &(e, u, v) in &arc_edges {
            let next = if u == cur {
                v
            } else if v == cur {
                u
            } else {
                continue;
            };
            if !visited.contains(&next) {
                visited.push(next);
                parent.push(Some((head, e)));
            }
        }
        head += 1;
    }

    let Some(mut node) = goal_node else {
        return Ok(Vec::new());
    };
    let mut path = Vec::new();
    let mut steps = 0usize;
    while let Some((prev, e)) = parent.get(node).copied().flatten() {
        path.push(e);
        node = prev;
        steps += 1;
        if steps > limit {
            return Ok(Vec::new());
        }
    }
    path.reverse();
    Ok(path)
}

/// The edges at `v` between two rounds of the rim that end at the rails' crossing on the
/// shared plane.
fn mitres_at(b: &Brep, v: VertexId, made: &[FaceId], planes: &[FaceId]) -> Result<Vec<EdgeId>> {
    let mut seams = Vec::new();
    for e in vertex::edges(b, v, None)? {
        let faces = edge::faces(b, e, None)?;
        if !matches!(faces.as_slice(), [f, g] if f != g && made.contains(f) && made.contains(g)) {
            continue;
        }
        let Some(tip) = other_end(b, e, v)? else {
            continue;
        };
        if vertex::faces(b, tip)?.iter().any(|f| planes.contains(f)) {
            seams.push(e);
        }
    }
    Ok(seams)
}

/// The end of `e` that is not `v`.
fn other_end(b: &Brep, e: EdgeId, v: VertexId) -> Result<Option<VertexId>> {
    let (Some(a), Some(z)) = edge::start_end_vertices(b, e)? else {
        return Ok(None);
    };
    Ok(Some(if a == v { z } else { a }))
}

/// The edges that carry a picked wall edge on to the rails' crossing on the shared plane, from
/// a surviving end of it (`wall` its pieces, `ends` their vertices): the mitre of the two
/// rounds that meet there, and before it, where one of them reaches farther along the wall
/// edge than the other, the edge where it cuts the other's wall. That round is tangent to its
/// own wall along its rail, and the other round to the wall cut, so the three run on into each
/// other without a corner. Other mitres of the same rim stay sharp. Empty where there is no
/// such mitre, or more than one.
fn wall_mitre(
    k: &Kernel,
    b: &Brep,
    wall: &[EdgeId],
    ends: &[VertexId],
    made: &[FaceId],
    planes: &[FaceId],
) -> Result<Vec<EdgeId>> {
    let mut seams = Vec::new();
    for &v in ends {
        seams.extend(mitres_at(b, v, made, planes)?);
    }
    if !seams.is_empty() {
        return Ok(if seams.len() == 1 { seams } else { Vec::new() });
    }
    let mut chains = Vec::new();
    for &v in ends {
        let at_v = vertex::edges(b, v, None)?;
        let Some(&own) = at_v.iter().find(|e| wall.contains(e)) else {
            continue;
        };
        let back = leaving(k, b, own, v, OP)?;
        // of the edges the farther round makes with the two walls here, its rail turns off
        // along the plane and the cut runs straight on
        let mut on: Option<(f64, EdgeId)> = None;
        for &e in &at_v {
            let faces = edge::faces(b, e, None)?;
            let &[f, g] = faces.as_slice() else {
                continue;
            };
            if e == own || made.contains(&f) == made.contains(&g) {
                continue;
            }
            let along = leaving(k, b, e, v, OP)?.dot(back);
            if on.is_none_or(|(least, _)| along < least) {
                on = Some((along, e));
            }
        }
        let Some((_, cut)) = on else {
            continue;
        };
        let Some(u) = other_end(b, cut, v)? else {
            continue;
        };
        if let &[seam] = mitres_at(b, u, made, planes)?.as_slice() {
            chains.push(vec![cut, seam]);
        }
    }
    let mut chains = chains.into_iter();
    Ok(match (chains.next(), chains.next()) {
        (Some(chain), None) => chain,
        _ => Vec::new(),
    })
}

impl MixedSaddlePasses {
    /// Whether pass 2 runs on along mitres pass 1 leaves (the rim plan). Those mitres
    /// exist only where pass 1 mitres the rim at each picked wall; a swept turn there
    /// leaves a corner face instead.
    #[must_use]
    pub fn continues_mitres(&self) -> bool {
        self.corners
            .iter()
            .any(|c| matches!(c.along, Along::Mitre { .. }))
    }

    /// Whether pass 1 is built as a blend asked alone would be, with every route that has.
    #[must_use]
    pub fn first_alone(&self) -> bool {
        self.first_alone
    }

    /// The picks of pass 1, by their places in the caller's picks, as [`Self::first_pass`]
    /// lists their edges.
    #[must_use]
    pub fn first_picks(&self) -> Vec<usize> {
        self.first.iter().map(|&(pick, _, _)| pick).collect()
    }

    /// Pass 1 edges and their radii.
    #[must_use]
    pub fn first_pass(&self) -> (Vec<EdgeId>, Vec<f64>) {
        let mut edges = Vec::new();
        let mut sizes = Vec::new();
        for &(_, e, s) in &self.first {
            edges.push(e);
            sizes.push(s);
        }
        (edges, sizes)
    }

    /// Tag second-pass edges and shared faces on `b` before running pass 1.
    ///
    /// # Errors
    /// Cancellation or attribute attachment errors on `b`.
    pub fn tag_before_first(&self, k: &Kernel, b: &mut Brep) -> Result<()> {
        for &(pick_idx, e, _) in &self.second {
            k.check_cancelled(OP)?;
            b.add_attribute(
                EntityRef::Edge(e),
                Attribute::application(SECOND_EDGE_ID, Behavior::Copy, SecondEdge(pick_idx)),
            )?;
        }
        let mut face_groups: Vec<(FaceId, Vec<usize>)> = Vec::new();
        for (ci, c) in self.corners.iter().enumerate() {
            k.check_cancelled(OP)?;
            if let Some((_, corners_on_face)) =
                face_groups.iter_mut().find(|(f, _)| *f == c.shared_face)
            {
                corners_on_face.push(ci);
            } else {
                face_groups.push((c.shared_face, vec![ci]));
            }
        }
        for (face, corner_indices) in face_groups {
            k.check_cancelled(OP)?;
            b.add_attribute(
                EntityRef::Face(face),
                Attribute::application(SHARED_FACE_ID, Behavior::Copy, SharedFace(corner_indices)),
            )?;
        }
        Ok(())
    }

    /// Strip temporary tags after pass 1 and assemble pass 2's edges, radii, provenance
    /// mapping, and newly created corner arcs or mitres. Returns `Ok(None)` if a
    /// corner's joining edges could not be located.
    ///
    /// # Errors
    /// Cancellation, allocation, attribute removal, or topology query errors on `b`.
    pub fn prepare_second_pass(
        &self,
        k: &Kernel,
        b: &mut Brep,
        first_made_faces: &[FaceId],
    ) -> Result<Option<MixedSaddleSecondPass>> {
        let mut tagged_edges = Vec::new();
        for &e in b.edge_list() {
            k.check_cancelled(OP)?;
            for (handle, attr) in b.entity_attributes(EntityRef::Edge(e)) {
                if attr.attribute_id() != SECOND_EDGE_ID {
                    continue;
                }
                if let Some(SecondEdge(pick_idx)) = attr.application_value::<SecondEdge>() {
                    tagged_edges.push((e, handle, *pick_idx));
                }
            }
        }
        let mut tagged_faces = Vec::new();
        for &f in b.face_list() {
            k.check_cancelled(OP)?;
            for (handle, attr) in b.entity_attributes(EntityRef::Face(f)) {
                if attr.attribute_id() != SHARED_FACE_ID {
                    continue;
                }
                if let Some(SharedFace(corner_indices)) = attr.application_value::<SharedFace>() {
                    tagged_faces.push((f, handle, corner_indices.clone()));
                }
            }
        }

        let mut shared_faces_for: Vec<Vec<FaceId>> = vec![Vec::new(); self.corners.len()];
        for (f, handle, corner_indices) in tagged_faces {
            b.remove_attribute(EntityRef::Face(f), handle)?;
            for ci in corner_indices {
                if let Some(slot) = shared_faces_for.get_mut(ci) {
                    if !slot.contains(&f) {
                        slot.push(f);
                    }
                }
            }
        }

        // Remove edge tags and group surviving remnants by their position in `self.second`.
        let mut remnants: Vec<Vec<EdgeId>> = vec![Vec::new(); self.second.len()];
        for (e, handle, pick_idx) in tagged_edges {
            b.remove_attribute(EntityRef::Edge(e), handle)?;
            if let Some(pos) = self.second.iter().position(|&(p, _, _)| p == pick_idx) {
                if let Some(slot) = remnants.get_mut(pos) {
                    if !slot.contains(&e) {
                        slot.push(e);
                    }
                }
            }
        }

        let mut edges = Vec::new();
        let mut sizes = Vec::new();
        let mut origin_pick = Vec::new();
        let mut turn_pick = Vec::new();
        let mut continues_pick = Vec::new();
        let mut dropped_picks = Vec::new();
        for (pos, &(pick_idx, _, size)) in self.second.iter().enumerate() {
            let list = remnants.get(pos).map(Vec::as_slice).unwrap_or_default();
            if list.is_empty() {
                dropped_picks.push(pick_idx);
                continue;
            }
            for &e in list {
                if !edges.contains(&e) {
                    edges.push(e);
                    sizes.push(size);
                    origin_pick.push(Some(pick_idx));
                    turn_pick.push(pick_idx);
                    continues_pick.push(None);
                }
            }
        }

        // Locate each join using the ends of the picks that survived pass 1.
        let vertices_of_pick = |b: &Brep, pick_idx: usize| -> Result<Vec<VertexId>> {
            let mut vs = Vec::new();
            let Some(pos) = self.second.iter().position(|&(p, _, _)| p == pick_idx) else {
                return Ok(vs);
            };
            let list = remnants.get(pos).map(Vec::as_slice).unwrap_or_default();
            for &e in list {
                let (Some(s), Some(t)) = edge::start_end_vertices(b, e)? else {
                    continue;
                };
                if !vs.contains(&s) {
                    vs.push(s);
                }
                if !vs.contains(&t) {
                    vs.push(t);
                }
            }
            Ok(vs)
        };

        for (ci, c) in self.corners.iter().enumerate() {
            k.check_cancelled(OP)?;
            let shared_faces = shared_faces_for
                .get(ci)
                .map(Vec::as_slice)
                .unwrap_or_default();
            let (join, radius, source, continues) = match c.along {
                Along::Arc {
                    pair: [p0, p1],
                    radius,
                } => {
                    let va = vertices_of_pick(b, p0)?;
                    let vb = vertices_of_pick(b, p1)?;
                    (
                        find_arc_chain(k, b, &va, &vb, first_made_faces, shared_faces, &edges)?,
                        radius,
                        p0,
                        None,
                    )
                }
                Along::Mitre { wall, radius } => {
                    let ends = vertices_of_pick(b, wall)?;
                    let pieces = self
                        .second
                        .iter()
                        .position(|&(p, _, _)| p == wall)
                        .and_then(|pos| remnants.get(pos))
                        .map(Vec::as_slice)
                        .unwrap_or_default();
                    let seams = wall_mitre(k, b, pieces, &ends, first_made_faces, shared_faces)?;
                    (seams, radius, wall, Some(wall))
                }
            };
            if join.is_empty() {
                return Ok(None);
            }
            for e in join {
                if !edges.contains(&e) {
                    edges.push(e);
                    sizes.push(radius);
                    origin_pick.push(None);
                    turn_pick.push(source);
                    continues_pick.push(continues);
                }
            }
        }

        Ok(Some(MixedSaddleSecondPass {
            edges,
            sizes,
            origin_pick,
            turn_pick,
            continues_pick,
            dropped_picks,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::{mixed_saddle_plan, MixedSaddlePlan};
    use crate::kernel::{Kernel, KernelOptions};
    use crate::math::Point3;
    use crate::primitive::api_primitives::create_box;
    use crate::topology::edge;

    #[test]
    fn all_convex_equal_radii_box_corner_is_not_applicable() {
        let mut k = Kernel::new(&KernelOptions::default());
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
        let v0 = b.vertex_list()[0];
        let inc = crate::topology::vertex::edges(&b, v0, None).unwrap();
        assert_eq!(inc.len(), 3);
        let plan = mixed_saddle_plan(&k, &mut b, &inc, &[2.0, 2.0, 2.0]).unwrap();
        assert!(matches!(plan, MixedSaddlePlan::NotApplicable));
    }

    #[test]
    fn all_convex_three_distinct_radii_stays_not_applicable() {
        let mut k = Kernel::new(&KernelOptions::default());
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 20.0, 20.0, 20.0).unwrap();
        let v0 = b.vertex_list()[0];
        let inc = crate::topology::vertex::edges(&b, v0, None).unwrap();
        assert_eq!(inc.len(), 3);
        let plan = mixed_saddle_plan(&k, &mut b, &inc, &[2.0, 3.0, 4.0]).unwrap();
        assert!(matches!(plan, MixedSaddlePlan::NotApplicable));
    }

    #[test]
    fn all_convex_equal_pair_with_distinct_third_plans_two_passes() {
        let mut k = Kernel::new(&KernelOptions::default());
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 20.0, 20.0, 20.0).unwrap();
        let v0 = b.vertex_list()[0];
        let inc = crate::topology::vertex::edges(&b, v0, None).unwrap();
        assert_eq!(inc.len(), 3);
        for sizes in [[2.0, 2.0, 3.0], [2.0, 2.0, 1.0]] {
            let plan = mixed_saddle_plan(&k, &mut b, &inc, &sizes).unwrap();
            let MixedSaddlePlan::Passes(passes) = plan else {
                panic!("expected two passes for {sizes:?}");
            };
            let (first, first_sizes) = passes.first_pass();
            assert_eq!(first, vec![inc[2]]);
            assert_eq!(first_sizes, vec![sizes[2]]);
        }
    }

    #[test]
    fn one_upright_between_two_rims_needs_both_joins_and_room_for_both() {
        let mut k = Kernel::new(&KernelOptions::default());
        for (width, height) in [(30.0, 12.0), (30.0, 7.5), (30.0, 7.0), (5.0, 12.0)] {
            let mut b =
                create_box(&mut k, Point3::new(0.0, 0.0, 0.0), width, 20.0, height).unwrap();
            let mut rims = Vec::new();
            let mut uprights = Vec::new();
            for &e in b.edge_list() {
                let (Some(s), Some(t)) = edge::start_end_vertices(&b, e).unwrap() else {
                    panic!("box edge missing endpoints");
                };
                let (p, q) = (b.vertex(s).unwrap().point, b.vertex(t).unwrap().point);
                if p.z == q.z {
                    rims.push((e, if p.z == 0.0 { 2.5 } else { 5.0 }));
                } else {
                    uprights.push((e, 5.0));
                }
            }
            // Visit the torus first, then the ball first, regardless of the box's edge order.
            rims.sort_by_key(|&(_, radius)| radius == 5.0);
            let upright = uprights[0];
            let (a, z) = edge::start_end_vertices(&b, upright.0).unwrap();
            let remote = rims
                .iter()
                .position(|&(e, _)| {
                    let (s, t) = edge::start_end_vertices(&b, e).unwrap();
                    s != a && s != z && t != a && t != z
                })
                .unwrap();
            let mut picks = rims;
            picks.push(upright);
            let mut plan = |picks: &[(crate::topology::EdgeId, f64)]| {
                let (edges, sizes): (Vec<_>, Vec<_>) = picks.iter().copied().unzip();
                mixed_saddle_plan(&k, &mut b, &edges, &sizes).unwrap()
            };
            if height <= 7.5 || width <= 5.0 {
                assert!(matches!(plan(&picks), MixedSaddlePlan::NotApplicable));
                continue;
            }
            for _ in 0..2 {
                let MixedSaddlePlan::Passes(passes) = plan(&picks) else {
                    panic!("the upright should go first");
                };
                assert_eq!(passes.first_pass(), (vec![upright.0], vec![5.0]));
                assert_eq!(passes.first_picks(), [8]);
                assert_eq!(passes.second.len(), 8);
                for &(i, e, r) in &passes.second {
                    assert_eq!(picks[i], (e, r));
                }
                assert_eq!(passes.corners.len(), 2);
                assert_ne!(passes.corners[0].shared_face, passes.corners[1].shared_face);
                for join in &passes.corners {
                    let super::Along::Arc { pair, radius } = join.along else {
                        panic!("each rim needs its own joining arc");
                    };
                    assert_eq!(pair.map(|i| picks[i].1), [radius; 2]);
                }
                picks[..8].reverse();
            }
            // A missing edge anywhere breaks the complete rims, even away from the upright.
            for i in 0..8 {
                let mut partial = picks.clone();
                partial.remove(i);
                assert!(matches!(plan(&partial), MixedSaddlePlan::NotApplicable));
            }
            let all_equal = picks.iter().map(|&(e, _)| (e, 5.0)).collect::<Vec<_>>();
            assert!(matches!(plan(&all_equal), MixedSaddlePlan::NotApplicable));
            let mut smaller = picks.clone();
            smaller[8].1 = 2.5;
            assert!(matches!(plan(&smaller), MixedSaddlePlan::NotApplicable));
            let mut duplicate = picks.clone();
            duplicate.push(upright);
            assert!(matches!(plan(&duplicate), MixedSaddlePlan::NotApplicable));
            // Changing an edge away from the corner must not make its whole rim take
            // the corner's radius.
            let mut nonuniform = picks.clone();
            nonuniform[remote].1 = 1.0;
            assert!(matches!(plan(&nonuniform), MixedSaddlePlan::NotApplicable));
            // A second upright of the same radius has the same two ends: both go first (#43664).
            picks.push(uprights[1]);
            let MixedSaddlePlan::Passes(passes) = plan(&picks) else {
                panic!("both uprights should go first");
            };
            assert_eq!(passes.first_picks(), [8, 9]);
            assert_eq!(passes.second.len(), 8);
            assert_eq!(passes.corners.len(), 4);
        }
    }

    #[test]
    fn two_complete_rims_exclude_a_remote_drafted_wall_or_a_leaning_cap() {
        use crate::primitive::api_primitives::create_wedge;

        let mut k = Kernel::new(&KernelOptions::default());
        // Only the high Z plane slopes, falling by 40 * slope along Y. With Y as
        // the upright it is a remote wall. With Z as the upright it is the ball's
        // cap, leaning less than the saddle's 1e-6 but more than the mitre allows.
        for (along_y, slope) in [(true, 0.05), (false, 5e-7)] {
            let mut b = create_wedge(
                &mut k,
                Point3::ZERO,
                [30.0, 40.0, 20.0],
                [0.0, 30.0],
                [0.0, 20.0 - 40.0 * slope],
            )
            .unwrap();
            let tol = b.tolerance();
            let high = |p: Point3| if along_y { p.y > tol } else { p.z > tol };
            let mut low_rim = Vec::new();
            let mut high_rim = Vec::new();
            let mut upright = None;
            for &e in b.edge_list() {
                let (Some(s), Some(t)) = edge::start_end_vertices(&b, e).unwrap() else {
                    panic!("wedge edge missing endpoints");
                };
                let (p, q) = (b.vertex(s).unwrap().point, b.vertex(t).unwrap().point);
                match (high(p), high(q)) {
                    (false, false) => low_rim.push(e),
                    (true, true) => high_rim.push(e),
                    _ if p.length() <= tol || q.length() <= tol => upright = Some(e),
                    _ => {}
                }
            }
            assert_eq!((low_rim.len(), high_rim.len()), (4, 4));
            // The same upright with just the small rim remains eligible.
            let mut edges = low_rim;
            edges.push(upright.unwrap());
            let mut sizes = [5.0; 9];
            sizes[..4].fill(2.5);
            assert!(matches!(
                mixed_saddle_plan(&k, &mut b, &edges, &sizes[..5]).unwrap(),
                MixedSaddlePlan::Passes(_)
            ));
            edges.extend(high_rim);
            assert!(
                matches!(
                    mixed_saddle_plan(&k, &mut b, &edges, &sizes).unwrap(),
                    MixedSaddlePlan::NotApplicable
                ),
                "along_y={along_y} slope={slope}"
            );
        }
    }

    #[test]
    fn full_round_plate_consuming_odd_edge_is_not_applicable() {
        let mut k = Kernel::new(&KernelOptions::default());
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 30.0, 6.0).unwrap();
        let edges = b.edge_list().to_vec();
        assert_eq!(edges.len(), 12);
        let mut sizes = Vec::with_capacity(12);
        for &e in &edges {
            let (Some(s), Some(t)) = edge::start_end_vertices(&b, e).unwrap() else {
                panic!("box edge missing endpoints");
            };
            let ps = b.vertex(s).unwrap().point;
            let pt = b.vertex(t).unwrap().point;
            let is_vertical = (ps.z - pt.z).abs() > 1.0;
            sizes.push(if is_vertical { 2.0 } else { 3.0 });
        }
        let plan = mixed_saddle_plan(&k, &mut b, &edges, &sizes).unwrap();
        assert!(matches!(plan, MixedSaddlePlan::NotApplicable));
    }

    #[test]
    fn fewer_than_three_edges_or_mismatched_sizes_is_not_applicable() {
        let mut k = Kernel::new(&KernelOptions::default());
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
        let edges = b.edge_list().to_vec();
        let two = [edges[0], edges[1]];
        assert!(matches!(
            mixed_saddle_plan(&k, &mut b, &two, &[1.0, 1.0]).unwrap(),
            MixedSaddlePlan::NotApplicable
        ));
        let three = [edges[0], edges[1], edges[2]];
        assert!(matches!(
            mixed_saddle_plan(&k, &mut b, &three, &[1.0, 1.0]).unwrap(),
            MixedSaddlePlan::NotApplicable
        ));
        assert!(edge::start_end_vertices(&b, edges[0]).unwrap().0.is_some());
    }

    #[test]
    fn equal_radius_convex_corner_overflowing_short_upright_plans_two_passes() {
        let mut k = Kernel::new(&KernelOptions::default());
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 3.0).unwrap();
        let top_corner = b
            .vertex_list()
            .iter()
            .copied()
            .find(|&v| {
                let p = b.vertex(v).unwrap().point;
                p.x.abs() < 1e-9 && p.y.abs() < 1e-9 && (p.z - 3.0).abs() < 1e-9
            })
            .unwrap();
        let inc = crate::topology::vertex::edges(&b, top_corner, None).unwrap();
        assert_eq!(inc.len(), 3);
        let upright = inc
            .iter()
            .copied()
            .find(|&e| {
                let (Some(s), Some(t)) = edge::start_end_vertices(&b, e).unwrap() else {
                    return false;
                };
                (b.vertex(s).unwrap().point.z - b.vertex(t).unwrap().point.z).abs() > 1.0
            })
            .unwrap();

        // Below thickness (r = 2.9 < 3.0): stays on single-pass Ball.
        let below = mixed_saddle_plan(&k, &mut b, &inc, &[2.9, 2.9, 2.9]).unwrap();
        assert!(matches!(below, MixedSaddlePlan::NotApplicable));

        // At and past thickness (r = 3.0, 3.5, 5.0): upright runs in pass 1, top pair in pass 2.
        for r in [3.0, 3.5, 5.0] {
            let plan = mixed_saddle_plan(&k, &mut b, &inc, &[r, r, r]).unwrap();
            let MixedSaddlePlan::Passes(passes) = plan else {
                panic!("expected two passes for r={r}");
            };
            let (first, first_sizes) = passes.first_pass();
            assert_eq!(first, vec![upright]);
            assert_eq!(first_sizes, vec![r]);
        }

        // Top and bottom corners sharing the same upright edge at r = 3.5 must stay NotApplicable.
        let bot_corner = b
            .vertex_list()
            .iter()
            .copied()
            .find(|&v| {
                let p = b.vertex(v).unwrap().point;
                p.x.abs() < 1e-9 && p.y.abs() < 1e-9 && p.z.abs() < 1e-9
            })
            .unwrap();
        let mut both_ends = inc.clone();
        for e in crate::topology::vertex::edges(&b, bot_corner, None).unwrap() {
            if !both_ends.contains(&e) {
                both_ends.push(e);
            }
        }
        let both_sizes = vec![3.5; both_ends.len()];
        let both = mixed_saddle_plan(&k, &mut b, &both_ends, &both_sizes).unwrap();
        assert!(matches!(both, MixedSaddlePlan::NotApplicable));

        // A non-finite endpoint on the upright edge must return a typed refusal naming that edge.
        b.vertex_mut(bot_corner).unwrap().point.z = f64::NAN;
        let err = mixed_saddle_plan(&k, &mut b, &inc, &[3.5, 3.5, 3.5])
            .err()
            .expect("non-finite edge length must be refused");
        assert_eq!(err.entity(), Some(crate::error::EntityRef::Edge(upright)));
    }
}
