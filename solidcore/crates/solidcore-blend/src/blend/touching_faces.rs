//! (not upstream) The round between two plane faces that touch at one vertex of a blend's
//! chain, planned so that it is built before the chain's rounds.
//!
//! Upstream: none (SolidCraft #26813). A cone cut by an upright flat that just touches its top
//! rim: the flat `A` and the top `B` share no edge, only the vertex `V` where the flat's
//! outline on the cone touches the rim. Four edges meet at `V`: the two halves of the flat's
//! outline (between `A` and the cone) and the two pieces of the rim (between `B` and the
//! cone), all leaving `V` along one line, the line `A` and `B` cross in. Rounded together, the
//! ball rolling along the outline touches `B` before it reaches `V`, and the ball rolling
//! along the rim touches `A` before it reaches `V`: both stop where their spines cross, at the
//! ball that touches all three faces, one such ball either side of `V`. Between the two
//! balls the round is the ball rolling on `A` and `B` alone, a cylinder about the line at the
//! radius from both planes, although `A` and `B` have no edge for it to follow.
//!
//! Rounding a convex body's edges with one ball is its opening by that ball: the union of
//! the balls inside it ([docs/generic-blend.md](../../../../docs/generic-blend.md) §3.2). For
//! bodies `P` and `Q`, `(P ∩ Q)∘ = (P∘ ∩ Q)∘`, since a ball inside `P ∩ Q` is inside `P∘`, and
//! a ball inside `P∘ ∩ Q` is inside `P ∩ Q`. With `P` the wedge between `A` and `B`, `P∘` is
//! the wedge with its edge rounded: cutting the body by that cylinder first and rounding the
//! chain after builds the same body as rounding everything at once. After the cut the chain
//! runs on through the cylinder's two end edges, where the ball of the chain's round is the
//! ball that touches all three faces.
//!
//! | Rust           | What                                                              |
//! |----------------|-------------------------------------------------------------------|
//! | [`plan`]       | each vertex of the picked edges where two plane faces touch so, with the cylinder's section and length |
//! | [`round_face`] | on the body cut by a planned cylinder: its face and the face's two end edges |
//!
//! **What is planned.** A vertex of exactly four edges, all picked at one size and convex,
//! none closed; two of them bound a plane face `A` and run on into each other there, the
//! other two bound another plane face `B` likewise, and all four leave the vertex along the
//! line of `A` and `B` (within the caller's angle). The planes meet at an angle between
//! [`MIN_WEDGE`] and its supplement. Anything else is not planned and is blended as before.
//!
//! **The section.** In the plane square to the line at a point `C` of it: `C`, the tangent
//! points `C + w u_A` and `C + w u_B` (`u_A` in `A` square to the line into the face, `w = r
//! tan(phi / 2)`, `phi` the angle between the outward normals) and the arc between them about
//! `C - r (n_A + n_B) / (1 + cos phi)`. The sliver between the planes and the arc is what the
//! cut removes; it lies inside the wedge, so it touches nothing beyond the two planes.
//!
//! **The length.** The cylinder leaves the body where its rails meet the four edges. Each
//! rail must cross its face's two edges before their far ends (else the vertex is not
//! planned); the cut then spans the four edges' extent along the line, and a radius more
//! either way.
//!
//! Deviations: not a port.

use crate::blend::fillet_overflow::{outward_plane, plane_of};
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::query::api_queries::edge_bounding_box;
use crate::query::edge_turn::leaving;
use crate::topology::face::p2 as face2;
use crate::topology::face::p4 as face4;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

const OP: &str = "blend::touching_faces::plan";

/// The least angle (radians) between the two planes' outward normals, and between them and
/// their opposites, for a vertex to be planned: 5 degrees. Nearer than that the cylinder's
/// section is a sliver or its tangent points run off far along the faces.
pub const MIN_WEDGE: f64 = 0.087_266_462_599_716_47;

/// The round between two plane faces that touch at a vertex of the chain: the section of the
/// sliver the cut removes, and how far it is swept.
#[derive(Debug, Clone, PartialEq)]
pub struct TouchingRound {
    /// The vertex the faces touch at.
    pub vertex: VertexId,
    /// The vertex's point: the middle of the sweep, on the line the planes cross in.
    pub at: Point3,
    /// The two plane faces.
    pub faces: [FaceId; 2],
    /// The picked edges at the vertex, the first two on the first face.
    pub edges: [EdgeId; 4],
    /// The round's radius.
    pub radius: f64,
    /// The section's corner, on the line the planes cross in, at the start of the sweep.
    pub corner: Point3,
    /// The section's tangent points on the two faces, at the start of the sweep.
    pub tangent_points: [Point3; 2],
    /// The arc's centre, at the start of the sweep.
    pub centre: Point3,
    /// The unit direction of the line, the arc counter-clockwise about it from the first
    /// tangent point to the second; the sweep runs along it.
    pub axis: Vec3,
    /// The unit direction from the centre to the first tangent point.
    pub reference: Vec3,
    /// The arc's angle, radians.
    pub sweep: f64,
    /// The sweep's length.
    pub length: f64,
}

fn is_plane(k: &Kernel, b: &Brep, face: FaceId) -> Result<bool> {
    match face2::surface(b, face)? {
        Some(surface) => Ok(plane_of(k, surface)?.is_some()),
        None => Ok(false),
    }
}

/// The vertex's four edges as the plan reads them: the two on each of two plane faces that
/// only those two bound there. `None` for any other vertex.
fn four_edges(
    k: &Kernel,
    b: &Brep,
    v: VertexId,
    picked: &[EdgeId],
) -> Result<Option<([FaceId; 2], [EdgeId; 4])>> {
    let edges = vertex::edges(b, v, None)?;
    let [e0, e1, e2, e3] = edges[..] else {
        return Ok(None);
    };
    // each edge's two faces
    let mut sides: Vec<(EdgeId, [FaceId; 2])> = Vec::new();
    for e in [e0, e1, e2, e3] {
        if !picked.contains(&e) || !edge::is_manifold(b, e)? {
            return Ok(None);
        }
        let (start, end) = edge::start_end_vertices(b, e)?;
        if start == end {
            return Ok(None);
        }
        let faces = edge::faces(b, e, None)?;
        let [f, g] = faces[..] else {
            return Ok(None);
        };
        if f == g {
            return Ok(None);
        }
        sides.push((e, [f, g]));
    }
    // a plane face two of the four edges bound, and no third
    let on = |face: FaceId| -> Vec<EdgeId> {
        sides
            .iter()
            .filter(|(_, faces)| faces.contains(&face))
            .map(|&(e, _)| e)
            .collect()
    };
    let mut pairs: Vec<(FaceId, [EdgeId; 2])> = Vec::new();
    for (_, faces) in &sides {
        for &face in faces {
            if pairs.iter().any(|&(f, _)| f == face) {
                continue;
            }
            if let [a, z] = on(face)[..] {
                if is_plane(k, b, face)? {
                    pairs.push((face, [a, z]));
                }
            }
        }
    }
    // the two faces whose pairs take the four edges between them
    for (i, &(fa, [a0, a1])) in pairs.iter().enumerate() {
        for &(fb, [b0, b1]) in pairs.iter().skip(i + 1) {
            if [b0, b1].contains(&a0) || [b0, b1].contains(&a1) {
                continue;
            }
            // (#44267) Two circular rims touching on a convex sphere are NOT rolled together with
            // a cylinder between the two planes: each rim gets its own round instead.
            let mut common_sphere = None;
            let mut all_on_one_sphere = true;
            for &(e, [f, g]) in &sides {
                let other = if [a0, a1].contains(&e) {
                    if f == fa {
                        g
                    } else {
                        f
                    }
                } else if f == fb {
                    g
                } else {
                    f
                };
                if let Some(sp) = crate::blend::touching_sphere_rims::convex_sphere(k, b, other)? {
                    let tol = b.tolerance().max(sp.radius * 1e-9) * 10.0;
                    match common_sphere {
                        None => common_sphere = Some(sp),
                        Some(prev) => {
                            if !crate::blend::touching_sphere_rims::same_sphere(prev, sp, tol) {
                                all_on_one_sphere = false;
                                break;
                            }
                        }
                    }
                } else {
                    all_on_one_sphere = false;
                    break;
                }
            }
            if all_on_one_sphere && common_sphere.is_some() {
                return Ok(None);
            }
            return Ok(Some(([fa, fb], [a0, a1, b0, b1])));
        }
    }
    Ok(None)
}

/// The angle between unit vectors, radians.
fn angle(a: Vec3, b: Vec3) -> f64 {
    crate::math::det::atan2(a.cross(b).length(), a.dot(b))
}

/// The round between the two faces at `v`, or `None` where the vertex is not one the module
/// plans (module docs, "What is planned").
fn round_at(
    k: &Kernel,
    b: &Brep,
    v: VertexId,
    picked: &[EdgeId],
    radius: f64,
    tangent: f64,
) -> Result<Option<TouchingRound>> {
    let Some(([fa, fb], edges)) = four_edges(k, b, v, picked)? else {
        return Ok(None);
    };
    let (_, na) = outward_plane(k, b, fa)?;
    let (_, nb) = outward_plane(k, b, fb)?;
    let phi = angle(na, nb);
    if !(phi.is_finite() && phi > MIN_WEDGE && phi < std::f64::consts::PI - MIN_WEDGE) {
        return Ok(None);
    }
    let Ok(axis) = na.cross(nb).unitize() else {
        return Ok(None);
    };
    // every edge leaves the vertex along the line, each face's two in opposite senses
    let mut leaves = [Vec3::new(0.0, 0.0, 0.0); 4];
    for (slot, &e) in leaves.iter_mut().zip(&edges) {
        let Some(d) = leaving(k, b, e, v)? else {
            return Ok(None);
        };
        let off = angle(d, axis);
        if !(off < tangent || off > std::f64::consts::PI - tangent) {
            return Ok(None);
        }
        *slot = d;
    }
    let [a0, a1, b0, b1] = leaves;
    if a0.dot(a1) >= 0.0 || b0.dot(b1) >= 0.0 {
        return Ok(None);
    }
    let at = vertex::point(b, v)?;
    let (cos, sin) = (crate::math::det::cos(phi), crate::math::det::sin(phi));
    // in each plane square to the line, into its face: away from the other plane's outside
    let ua = (nb - na * cos) * (-1.0 / sin);
    let ub = (na - nb * cos) * (-1.0 / sin);
    let width = radius * crate::math::det::tan(phi / 2.0);
    let centre_off = (na + nb) * (-radius / (1.0 + cos));
    // each rail crosses its face's two edges before their far ends: there the far end is
    // further into the face than the rail
    for (&e, u) in edges.iter().zip([ua, ua, ub, ub]) {
        let (start, end) = edge::start_end_vertices(b, e)?;
        let far = if start == Some(v) { end } else { start };
        let Some(far) = far else {
            return Ok(None);
        };
        let depth = (vertex::point(b, far)? - at).dot(u);
        if !(depth.is_finite() && depth > width + b.tolerance()) {
            return Ok(None);
        }
    }
    // the four edges' extent along the line, and a radius more either way
    let mut reach = 0.0_f64;
    for &e in &edges {
        let extent = edge_bounding_box(k, b, e, false)?;
        for x in [extent.min.x, extent.max.x] {
            for y in [extent.min.y, extent.max.y] {
                for z in [extent.min.z, extent.max.z] {
                    let along = (Vec3::new(x, y, z) - at).dot(axis).abs();
                    if !along.is_finite() {
                        return Ok(None);
                    }
                    reach = reach.max(along);
                }
            }
        }
    }
    let half = reach + radius;
    let corner = at - axis * half;
    Ok(Some(TouchingRound {
        vertex: v,
        at,
        faces: [fa, fb],
        edges,
        radius,
        corner,
        tangent_points: [corner + ua * width, corner + ub * width],
        centre: corner + centre_off,
        axis,
        reference: na,
        sweep: phi,
        length: 2.0 * half,
    }))
}

/// The rounds between plane faces that touch at a vertex of the edges `picked`, blended at
/// `sizes` (one for all, or one per edge), `tangent` the angle (radians) within which an edge
/// leaves a vertex along a line: one per such vertex (module docs). Empty where there is none.
/// The body is read only (convexity is classified on a copy).
///
/// # Errors
/// Cancellation, and failures reading the B-rep or classifying an edge's convexity.
pub fn plan(
    k: &Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    sizes: &[f64],
    tangent: f64,
) -> Result<Vec<TouchingRound>> {
    k.check_cancelled(OP)?;
    let mut rounds = Vec::new();
    if picked.len() < 4
        || (sizes.len() != 1 && sizes.len() != picked.len())
        || !(tangent > 0.0 && tangent < std::f64::consts::FRAC_PI_2)
    {
        return Ok(rounds);
    }
    let size_of = |e: EdgeId| -> Option<f64> {
        let i = picked.iter().position(|&p| p == e)?;
        sizes.get(i).or_else(|| sizes.first()).copied()
    };
    let mut seen: Vec<VertexId> = Vec::new();
    for &e in picked {
        k.check_cancelled(OP)?;
        let (start, end) = edge::start_end_vertices(b, e)?;
        for v in [start, end].into_iter().flatten() {
            if seen.contains(&v) {
                continue;
            }
            seen.push(v);
            let at = vertex::edges(b, v, None)?;
            // one size, finite and positive, on every edge at the vertex
            let mut radius = None;
            let mut one = at.len() == 4;
            for &f in &at {
                match (size_of(f), radius) {
                    (Some(s), None) if s.is_finite() && s > 0.0 => radius = Some(s),
                    (Some(s), Some(r)) if s == r => {}
                    _ => one = false,
                }
            }
            let (Some(radius), true) = (radius, one) else {
                continue;
            };
            let Some(round) = round_at(k, b, v, picked, radius, tangent)? else {
                continue;
            };
            // convexity may give the edges their UV trims: on a copy
            let edges = round.edges;
            let convex = b.with_rollback_untouched(
                |copy| {
                    for e in edges {
                        if is_concave_edge(k, copy, e)? {
                            return Ok(false);
                        }
                    }
                    Ok(true)
                },
                |_| false,
            )?;
            if convex {
                rounds.push(round);
            }
        }
    }
    Ok(rounds)
}

/// The distance from `p` to the line through `at` along the unit `axis`.
fn off_line(p: Point3, at: Point3, axis: Vec3) -> f64 {
    let d = p - at;
    (d - axis * d.dot(axis)).length()
}

/// Whether `e` is a straight edge with both ends on the line through `at` along `axis`,
/// within `tol`.
fn on_rail(b: &Brep, e: EdgeId, at: Point3, axis: Vec3, tol: f64) -> Result<bool> {
    if !matches!(
        edge::curve(b, e)?.map(Curve::kind),
        Some(CurveKind::Line(_))
    ) {
        return Ok(false);
    }
    let (Some(start), Some(end)) = edge::start_end_vertices(b, e)? else {
        return Ok(false);
    };
    Ok(off_line(vertex::point(b, start)?, at, axis) <= tol
        && off_line(vertex::point(b, end)?, at, axis) <= tol)
}

/// On `b`, the body cut by `round`'s cylinder: the cylinder's face and its two end edges, the
/// edges the chain runs on through. The face is the one between the two rails (the straight
/// edges along the section's tangent points); `None` unless there is exactly one such face,
/// with one rail on each side and two other edges, as the cut of a sliver that touches
/// nothing but the two planes and the faces between them leaves it.
///
/// # Errors
/// Failures reading the B-rep.
pub fn round_face(b: &Brep, round: &TouchingRound) -> Result<Option<(FaceId, [EdgeId; 2])>> {
    let tol = b.tolerance().max(round.radius * 1e-9) * 10.0;
    let [ta, tb] = round.tangent_points;
    let mut found = None;
    for &face in b.face_list() {
        let edges = face4::edges(b, face, None, false, None)?;
        let (mut rail_a, mut rail_b, mut ends) = (0usize, 0usize, Vec::new());
        for &e in &edges {
            if on_rail(b, e, ta, round.axis, tol)? {
                rail_a += 1;
            } else if on_rail(b, e, tb, round.axis, tol)? {
                rail_b += 1;
            } else {
                ends.push(e);
            }
        }
        if rail_a == 0 || rail_b == 0 {
            continue;
        }
        let ([first, second], 1, 1) = (ends.as_slice(), rail_a, rail_b) else {
            return Ok(None);
        };
        if found.is_some() || first == second {
            return Ok(None);
        }
        found = Some((face, [*first, *second]));
    }
    Ok(found)
}
