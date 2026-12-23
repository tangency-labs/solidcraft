//! (not upstream) The round between two faces that touch at one vertex of a blend's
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
//! For a plane and a perpendicular bore the wedge instead turns about the
//! bore axis. The centre of a ball of radius r rolling on both supports is
//! r below the plane at distance R+r from the bore axis. The intervening
//! face is the inner quarter of a torus, ending on the two three-face balls.
//! The same opening identity applies: the ball centres in the material
//! outside the bore stay at least R+r from the axis.
//!
//! | Rust           | What                                                              |
//! |----------------|-------------------------------------------------------------------|
//! | [`plan`]       | each vertex of the picked edges where two faces touch so, with the section and its sweep |
//! | [`round_face`] | on the body cut by the sweep: its round face and the face's two end edges |
//!
//! **What is planned.** A vertex of exactly four edges, all picked at one size and convex,
//! none closed; two of them bound a plane face `A` and run on into each other there, the
//! other two bound a plane or perpendicular bore `B` likewise, and all four leave the vertex along the
//! common tangent of `A` and `B` (within the caller's angle). The planes meet at an angle between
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

use crate::blend::fillet_overflow::{outward_plane, plane_of, ContinuedWall};
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, EFF_ZERO};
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

/// Motion of the cross-section of the cut.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Travel {
    /// Along the planes' common line.
    Straight {
        /// Distance between the two caps.
        length: f64,
    },
    /// Around the bore, starting a quarter turn before the touch.
    Circular {
        /// Intersection of the bore axis with the plane.
        origin: Point3,
    },
}

/// The round between two faces that touch at a vertex of the chain: the section of the
/// sliver the cut removes, and how far it is swept.
#[derive(Debug, Clone, PartialEq)]
pub struct TouchingRound {
    /// The vertex the faces touch at.
    pub vertex: VertexId,
    /// The vertex's point: the middle of the sweep, where the two faces touch.
    pub at: Point3,
    /// The two supports, plane first.
    pub faces: [FaceId; 2],
    /// The picked edges at the vertex, the first two on the first face.
    pub edges: [EdgeId; 4],
    /// The round's radius.
    pub radius: f64,
    /// The section's corner, at the start of the sweep.
    pub corner: Point3,
    /// The section's tangent points on the two faces, at the start of the sweep.
    pub tangent_points: [Point3; 2],
    /// The arc's centre, at the start of the sweep.
    pub centre: Point3,
    /// The unit direction of the line, the arc counter-clockwise about it from the first
    /// tangent point to the second; a straight sweep runs along it.
    pub axis: Vec3,
    /// The unit direction from the centre to the first tangent point.
    pub reference: Vec3,
    /// The arc's angle, radians.
    pub sweep: f64,
    /// How to sweep the section.
    pub travel: Travel,
}

fn is_plane(k: &Kernel, b: &Brep, face: FaceId) -> Result<bool> {
    match face2::surface(b, face)? {
        Some(surface) => Ok(plane_of(k, surface)?.is_some()),
        None => Ok(false),
    }
}

/// The vertex's four edges as the plan reads them: the two on each of two faces that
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
    // a support face two of the four edges bound, and no third
    let on = |face: FaceId| -> Vec<EdgeId> {
        sides
            .iter()
            .filter(|(_, faces)| faces.contains(&face))
            .map(|&(e, _)| e)
            .collect()
    };
    let mut planes = Vec::new();
    let mut bores = Vec::new();
    for (_, faces) in &sides {
        for &face in faces {
            let [a, z] = on(face)[..] else {
                continue;
            };
            let pair = (face, [a, z]);
            if planes.contains(&pair) || bores.contains(&pair) {
                continue;
            }
            // The bevel on either side of the touch may also supply a pair,
            // but both its edges leave in the same direction. Discard these
            // before choosing supports, independently of face order.
            let (Some(da), Some(dz)) = (leaving(k, b, a, v)?, leaving(k, b, z, v)?) else {
                return Ok(None);
            };
            if da.dot(dz) >= 0.0 {
                continue;
            }
            if is_plane(k, b, face)? {
                planes.push(pair);
            } else if matches!(
                ContinuedWall::of(k, b, face)?,
                Some(ContinuedWall::Cone {
                    tan_angle: 0.0,
                    material_inside: false,
                    ..
                })
            ) {
                bores.push(pair);
            }
        }
    }
    // Preserve the choice of two planes wherever they cover all four edges.
    for supports in [&planes, &bores] {
        for &(fa, [a0, a1]) in &planes {
            for &(fb, [b0, b1]) in supports {
                if ![b0, b1].contains(&a0) && ![b0, b1].contains(&a1) {
                    return Ok(Some(([fa, fb], [a0, a1, b0, b1])));
                }
            }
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
    let at = vertex::point(b, v)?;
    let Some(wall) = ContinuedWall::of(k, b, fb)? else {
        return Ok(None);
    };
    let Some(nb) = wall.outward_normal(at) else {
        return Ok(None);
    };
    let turn = match wall {
        ContinuedWall::Plane { .. } => None,
        ContinuedWall::Cone {
            origin,
            axis,
            tan_angle: 0.0,
            material_inside: false,
            ..
        } if axis.cross(na).length() <= EFF_ZERO => Some(origin + axis * (at - origin).dot(axis)),
        ContinuedWall::Cone { .. } => return Ok(None),
    };
    let phi = angle(na, nb);
    if !(phi.is_finite() && phi > MIN_WEDGE && phi < std::f64::consts::PI - MIN_WEDGE) {
        return Ok(None);
    }
    let Ok(axis) = na.cross(nb).unitize() else {
        return Ok(None);
    };
    // every edge leaves the vertex along the line, each face's two in opposite senses
    for &e in &edges {
        let Some(d) = leaving(k, b, e, v)? else {
            return Ok(None);
        };
        let off = angle(d, axis);
        if !(off < tangent || off > std::f64::consts::PI - tangent) {
            return Ok(None);
        }
    }
    let (cos, sin) = (crate::math::det::cos(phi), crate::math::det::sin(phi));
    // in each plane square to the line, into its face: away from the other plane's outside
    let ua = (nb - na * cos) * (-1.0 / sin);
    let ub = (na - nb * cos) * (-1.0 / sin);
    let width = radius * crate::math::det::tan(phi / 2.0);
    let centre_off = (na + nb) * (-radius / (1.0 + cos));
    // each rail crosses its face's two edges before their far ends: there the far end is
    // further into the face than the rail
    // For a bore, measure radially on the plane and axially on the wall.
    for (i, (&e, u)) in edges.iter().zip([ua, ua, ub, ub]).enumerate() {
        let (start, end) = edge::start_end_vertices(b, e)?;
        let far = if start == Some(v) { end } else { start };
        let Some(far) = far else {
            return Ok(None);
        };
        let end = vertex::point(b, far)?;
        let depth = match turn {
            Some(origin) if i < 2 => off_line(end, origin, na) - (at - origin).length(),
            _ => (end - at).dot(u),
        };
        if !(depth.is_finite() && depth > width + b.tolerance()) {
            return Ok(None);
        }
    }
    // The rolling centre between a plane and a perpendicular bore follows a
    // circle of radius R+r, one radius below the plane. Sweep a quadrant of
    // the section through half a turn centred on the contact. The two end
    // caps must stay clear of material, checked by the cut's face history.
    if let Some(origin) = turn {
        let radial = axis;
        let corner = origin + radial * (at - origin).length();
        let centre = corner + (radial - na) * radius;
        return Ok(Some(TouchingRound {
            vertex: v,
            at,
            faces: [fa, fb],
            edges,
            radius,
            corner,
            tangent_points: [corner + radial * radius, corner - na * radius],
            centre,
            axis: radial.cross(na),
            reference: na,
            sweep: std::f64::consts::FRAC_PI_2,
            travel: Travel::Circular { origin },
        }));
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
        travel: Travel::Straight { length: 2.0 * half },
    }))
}

/// The rounds between faces that touch at a vertex of the edges `picked`, blended at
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

/// One end of a circular rail, measured from the centre of its circle.
fn on_half_circle(
    d: Vec3,
    toward_contact: Vec3,
    normal: Vec3,
    radius: f64,
    tol: f64,
) -> Result<bool> {
    if ![d.x, d.y, d.z].into_iter().all(f64::is_finite) {
        return Err(crate::error::SolidError::invalid_input(
            "blend::touching_faces::round_face",
            "non-finite circular rail endpoint",
        ));
    }
    Ok(d.dot(toward_contact) >= -tol
        && d.dot(normal).abs() <= tol
        && (d.length() - radius).abs() <= tol)
}

/// On `b`, the body cut by the sweep: its round face and its two end edges, the
/// edges the chain runs on through. The face is the one between the two rails (the
/// edges along the section's tangent points); `None` unless there is exactly one such face,
/// with a rail on each side and two other edges, as the cut of a sliver that touches
/// nothing but the two supports and the faces between them leaves it. A rail is one edge,
/// or, for a bore's round, one per face where its support is split into faces on its own
/// surface (a top split across the rail): each piece is shown to lie beside its support, and
/// the round and its end edges are the same either way. A straight rail is known by its two
/// ends alone, which a piece beside another face along the line passes too: it stays one edge.
///
/// For a bore, both ends of each piece must lie in the half turn centred on the
/// contact, as swept by the operations layer. The same supports can meet again
/// on the opposite side of the bore.
///
/// # Errors
/// Failures reading the B-rep or a non-finite circular rail endpoint.
pub fn round_face(
    k: &Kernel,
    b: &Brep,
    round: &TouchingRound,
) -> Result<Option<(FaceId, [EdgeId; 2])>> {
    let tol = b.tolerance().max(round.radius * 1e-9) * 10.0;
    let [ta, tb] = round.tangent_points;
    let rail = |face, e, point: Point3, plane: bool| -> Result<bool> {
        let Travel::Circular { origin } = round.travel else {
            return on_rail(b, e, point, round.axis, tol);
        };
        // A circular trim on the torus can be a rational spline after the cut.
        // Identify the neighbouring support as well as both ends. Two end
        // points by themselves cannot distinguish a chord from an arc.
        let centre = origin + round.reference * (point - origin).dot(round.reference);
        let radius = (point - centre).length();
        let (Some(start), Some(end)) = edge::start_end_vertices(b, e)? else {
            return Ok(false);
        };
        // A second round can share the same plane and bore. Our half
        // turn lies on the contact's side of the diameter through its caps.
        let toward_contact = (round.at - origin).unitize()?;
        for v in [start, end] {
            let d = vertex::point(b, v)? - centre;
            if !on_half_circle(d, toward_contact, round.reference, radius, tol)? {
                return Ok(false);
            }
        }
        let Some(other) = edge::faces(b, e, None)?.into_iter().find(|&f| f != face) else {
            return Ok(false);
        };
        let support = if plane {
            ContinuedWall::Plane {
                origin,
                outward: round.reference,
            }
        } else {
            ContinuedWall::Cone {
                origin,
                axis: round.reference,
                radius: (round.at - origin).length(),
                tan_angle: 0.0,
                material_inside: false,
            }
        };
        if !ContinuedWall::of(k, b, other)?.is_some_and(|s| support.same_as(&s, tol)) {
            return Ok(false);
        }
        Ok(true)
    };
    let mut found = None;
    for &face in b.face_list() {
        let edges = face4::edges(b, face, None, false, None)?;
        let (mut rail_a, mut rail_b, mut ends) = (Vec::new(), Vec::new(), Vec::new());
        for &e in &edges {
            if rail(face, e, ta, true)? {
                rail_a.push(e);
            } else if rail(face, e, tb, false)? {
                rail_b.push(e);
            } else {
                ends.push(e);
            }
        }
        if rail_a.is_empty() || rail_b.is_empty() {
            continue;
        }
        // only a bore's rail pieces are shown to lie beside their support
        let split = rail_a.len() > 1 || rail_b.len() > 1;
        if split && matches!(round.travel, Travel::Straight { .. }) {
            return Ok(None);
        }
        // a support split into faces on its own surface splits its rail into one edge per
        // face the rail crosses; anything else the cut met leaves the face a third other edge.
        // The two rails share no vertex, so between two other edges each runs end to end.
        let [first, second] = ends[..] else {
            return Ok(None);
        };
        if found.is_some() || first == second {
            return Ok(None);
        }
        found = Some((face, [first, second]));
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn circular_rail_end_requires_finite_coordinates() {
        let tol = 1. / 1024.;
        let on = |d| on_half_circle(d, Vec3::Y, Vec3::Z, 1., tol);
        assert!(on(Vec3::Y * (1. + tol)).unwrap());
        assert!(!on(-Vec3::Y).unwrap());
        for x in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(matches!(
                on(Vec3::new(x, 1., 0.)),
                Err(crate::error::SolidError::InvalidInput { .. })
            ));
        }
    }
}
