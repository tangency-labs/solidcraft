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
//! | [`plan_curved`] | the same where the two faces are not both planes, with the solids of their whole surfaces |
//! | [`curved_round_ends`] | on the body cut by such a sliver: the two end edges of the round it left |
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
//! **Curved faces.** `(P ∩ Q)∘ = (P∘ ∩ Q)∘` holds for any `P` and `Q`, so the two faces that
//! touch need not be planes. [`plan_curved`] plans a vertex where the four edges lie on one
//! third face and two others that are planes, cylinders, cones, spheres or tori, not both
//! planes. There `P` is the material side of the two walls' surfaces and the caller builds the
//! sliver `P \ P∘` near the vertex from them; the third face is what `Q` adds. After the cut
//! the sliver's round stands between the walls, each side of it on a wall's surface
//! ([`curved_round_ends`]), and the chain runs on through its two end edges on the third face,
//! where the ball that touches all three faces stands still: the caller rounds those two after
//! the edges beside them.
//!
//! Deviations: not a port.

use crate::blend::fillet_overflow::{outward_plane, plane_of};
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::Result;
use crate::geom::extent3d::Extent3d;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::query::api_queries::edge_bounding_box;
use crate::query::api_queries::face_normal_at_point;
use crate::query::edge_turn::{leaving, leaving_derivative};
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::seam_turn::{seam_split, sphere_seam_split};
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
            return Ok(Some(([fa, fb], [a0, a1, b0, b1])));
        }
    }
    Ok(None)
}

/// The angle between unit vectors, radians.
fn angle(a: Vec3, b: Vec3) -> f64 {
    crate::math::det::atan2(a.cross(b).length(), a.dot(b))
}

/// The largest `measure` of an offset from `at` over the corners of the edges' bounding boxes;
/// `None` for one that is not finite.
fn reach(
    k: &Kernel,
    b: &Brep,
    edges: &[EdgeId],
    at: Point3,
    measure: impl Fn(Vec3) -> f64,
) -> Result<Option<f64>> {
    let mut reach = 0.0_f64;
    for &e in edges {
        let extent = edge_bounding_box(k, b, e, false)?;
        for x in [extent.min.x, extent.max.x] {
            for y in [extent.min.y, extent.max.y] {
                for z in [extent.min.z, extent.max.z] {
                    let far = measure(Vec3::new(x, y, z) - at);
                    if !far.is_finite() {
                        return Ok(None);
                    }
                    reach = reach.max(far);
                }
            }
        }
    }
    Ok(Some(reach))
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
    let Some(reach) = reach(k, b, &edges, at, |d| d.dot(axis).abs())? else {
        return Ok(None);
    };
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
    for (v, radius) in vertices(k, b, picked, sizes)? {
        k.check_cancelled(OP)?;
        let Some(round) = round_at(k, b, v, picked, radius, tangent)? else {
            continue;
        };
        if all_convex(k, b, &round.edges)? {
            rounds.push(round);
        }
    }
    Ok(rounds)
}

/// Whether `e` is the seam of one surface: an edge between two faces that are one sphere, cone
/// or cylinder cut along its parameterisation's seam, which the kernel reads as such
/// ([`sphere_seam_split`], [`seam_split`]). The faces are one wall; the edge is not a crease.
///
/// # Errors
/// A cancellation of reading the split.
fn is_seam_split(k: &Kernel, b: &mut Brep, e: EdgeId) -> Result<bool> {
    let faces = edge::faces(b, e, None)?;
    let [f, g] = faces[..] else {
        return Ok(false);
    };
    if f == g || !edge::is_manifold(b, e)? {
        return Ok(false);
    }
    let sphere = matches!(
        b.face(f)?.surface.as_ref().map(Surface::kind),
        Some(SurfaceKind::Sphere(_))
    );
    let read = if sphere {
        sphere_seam_split(k, b, e, &[])
    } else {
        seam_split(k, b, e, &[])
    };
    match read {
        Ok(split) => Ok(split.is_some()),
        Err(c) if c.is_cancelled() => Err(c),
        Err(_) => Ok(false),
    }
}

/// The edges at `v` less any surface's seam: a manifold edge with one face on both sides, or
/// between the two faces a surface's seam cuts one surface into ([`is_seam_split`]).
fn creases(k: &Kernel, b: &mut Brep, v: VertexId) -> Result<Vec<EdgeId>> {
    let mut creases = Vec::new();
    for e in vertex::edges(b, v, None)? {
        let faces = edge::faces(b, e, None)?;
        let one_face = faces.windows(2).all(|w| matches!(w, [f, g] if f == g));
        if !(is_seam_split(k, b, e)? || one_face && edge::is_manifold(b, e)?) {
            creases.push(e);
        }
    }
    Ok(creases)
}

/// Each end vertex of the edges `picked` where four edges meet, all picked at one size, finite
/// and positive, with that size.
fn vertices(
    k: &Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    sizes: &[f64],
) -> Result<Vec<(VertexId, f64)>> {
    let size_of = |e: EdgeId| -> Option<f64> {
        let i = picked.iter().position(|&p| p == e)?;
        sizes.get(i).or_else(|| sizes.first()).copied()
    };
    let mut seen: Vec<VertexId> = Vec::new();
    let mut found = Vec::new();
    for &e in picked {
        let (start, end) = edge::start_end_vertices(b, e)?;
        for v in [start, end].into_iter().flatten() {
            if seen.contains(&v) {
                continue;
            }
            seen.push(v);
            let at = creases(k, b, v)?;
            let mut radius = None;
            let mut ends = 0_usize;
            let mut one = true;
            for &f in &at {
                let (first, last) = edge::start_end_vertices(b, f)?;
                ends = ends.saturating_add(if first == last { 2 } else { 1 });
                match (size_of(f), radius) {
                    (Some(s), None) if s.is_finite() && s > 0.0 => radius = Some(s),
                    (Some(s), Some(r)) if s == r => {}
                    _ => one = false,
                }
            }
            if let (Some(radius), true) = (radius, one && ends == 4) {
                found.push((v, radius));
            }
        }
    }
    Ok(found)
}

/// Whether every one of `edges` is convex.
fn all_convex(k: &Kernel, b: &mut Brep, edges: &[EdgeId]) -> Result<bool> {
    // convexity may give the edges their UV trims: on a copy
    b.with_rollback_untouched(
        |copy| {
            for &e in edges {
                if is_concave_edge(k, copy, e)? {
                    return Ok(false);
                }
            }
            Ok(true)
        },
        |_| false,
    )
}

/// One of the two faces that touch at a [`CurvedTouch`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CurvedWall {
    /// The face.
    pub face: FaceId,
    /// Its whole surface.
    pub surface: Implicit,
    /// Its unit normal at the vertex, away from the material.
    pub outward: Vec3,
}

/// A vertex where two faces, not both planes, only touch, with a third face between them.
#[derive(Debug, Clone, PartialEq)]
pub struct CurvedTouch {
    /// The vertex's point.
    pub at: Point3,
    /// The two faces that touch.
    pub walls: [CurvedWall; 2],
    /// The face all four edges bound.
    pub third: FaceId,
    /// The picked edges at the vertex: four, or two and a closed one.
    pub edges: Vec<EdgeId>,
    /// The round's radius.
    pub radius: f64,
    /// The unit direction all four edges leave the vertex along, either way.
    pub axis: Vec3,
    /// The farthest the four edges reach from the vertex, and a radius more.
    pub reach: f64,
}

/// A straight or circular piece of a [`WallSolid`]'s profile.
#[derive(Debug, Clone, Copy)]
pub enum Piece {
    /// The segment between two points.
    Line {
        /// Its start.
        start: [f64; 3],
        /// Its end.
        end: [f64; 3],
    },
    /// The arc about `center` turning about `axis`, from `reference`.
    Arc {
        /// Its centre.
        center: [f64; 3],
        /// The normal of its plane.
        axis: [f64; 3],
        /// The direction of its parameter 0.
        reference: [f64; 3],
        /// Its radius.
        radius: f64,
        /// Its first angle.
        start: f64,
        /// Its last angle.
        end: f64,
    },
}

/// A solid that stands for one wall's whole surface, or for the block the walls are cut from.
#[derive(Debug, Clone)]
pub enum WallSolid {
    /// The planar `profile` swept `length` along `direction`.
    Prism {
        /// Its closed profile.
        profile: Vec<Piece>,
        /// The unit direction of the sweep.
        direction: [f64; 3],
        /// Its length.
        length: f64,
    },
    /// The `profile` turned a whole turn about the line through `origin` along `axis`.
    Revolved {
        /// Its profile.
        profile: Vec<Piece>,
        /// A point of the axis.
        origin: [f64; 3],
        /// The unit axis.
        axis: [f64; 3],
    },
}

fn xyz(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

fn line(a: Vec3, b: Vec3) -> Piece {
    Piece::Line {
        start: xyz(a),
        end: xyz(b),
    }
}

fn unit(v: Vec3) -> Result<Vec3> {
    v.unitize()
}

/// The prism of the square of half side `half` about `at`, square to the unit `direction`.
fn prism(at: Vec3, direction: Vec3, length: f64, half: f64) -> Result<WallSolid> {
    let any = if direction.x.abs() < 0.9 {
        Vec3::new(1.0, 0.0, 0.0)
    } else {
        Vec3::new(0.0, 1.0, 0.0)
    };
    let u = unit(direction.cross(any))?;
    let v = direction.cross(u);
    let corner = |a: f64, z: f64| at + u * (a * half) + v * (z * half);
    let [a, b, c, d] = [
        corner(-1.0, -1.0),
        corner(1.0, -1.0),
        corner(1.0, 1.0),
        corner(-1.0, 1.0),
    ];
    Ok(WallSolid::Prism {
        profile: vec![line(a, b), line(b, c), line(c, d), line(d, a)],
        direction: xyz(direction),
        length,
    })
}

impl CurvedTouch {
    /// The block about the vertex that the walls are cut from: [`Self::reach`] either way along
    /// the axis and beside it, so it holds the four edges.
    ///
    /// # Errors
    /// A direction without length.
    pub fn block(&self) -> Result<WallSolid> {
        prism(
            self.at - self.axis * self.reach,
            self.axis,
            2.0 * self.reach,
            self.reach,
        )
    }

    /// The solid of `wall`'s whole surface, large against the block, and whether the wall's
    /// material is inside it (the block is then intersected with it) or outside (cut away).
    ///
    /// # Errors
    /// A wall whose surface's axis or centre lies at the vertex.
    pub fn wall_solid(&self, wall: &CurvedWall) -> Result<(WallSolid, bool)> {
        let at = self.at;
        let far = self.reach * 4.0;
        let turned = |profile: Vec<Piece>, origin: Vec3, axis: Vec3| WallSolid::Revolved {
            profile,
            origin: xyz(origin),
            axis: xyz(axis),
        };
        // the whole surface's solid, and its own outward direction at the vertex
        let (solid, natural) = match wall.surface {
            Implicit::Plane { .. } => {
                return Ok((prism(at, -wall.outward, far, far)?, true));
            }
            Implicit::Sphere { centre, radius } => {
                // poles along the line, the seam on the far side from the vertex
                let side = unit(centre - at)?;
                let pole = unit(self.axis - side * self.axis.dot(side))?;
                let half = Piece::Arc {
                    center: xyz(centre),
                    axis: xyz(pole.cross(side)),
                    reference: xyz(pole),
                    radius,
                    start: 0.0,
                    end: std::f64::consts::PI,
                };
                let profile = vec![half, line(centre - pole * radius, centre + pole * radius)];
                (turned(profile, centre, pole), at - centre)
            }
            Implicit::Cone {
                origin,
                axis,
                radius,
                tan_angle,
            } => {
                let height = (at - origin).dot(axis);
                let radial = unit(at - origin - axis * height)?;
                let (mut low, mut high) = (height - far, height + far);
                // no further than the apex
                if tan_angle > 0.0 {
                    low = low.max(-radius / tan_angle);
                } else if tan_angle < 0.0 {
                    high = high.min(-radius / tan_angle);
                }
                let on = |h: f64, r: f64| origin + axis * h - radial * r;
                let (rl, rh) = (
                    (radius + tan_angle * low).max(0.0),
                    (radius + tan_angle * high).max(0.0),
                );
                let mut profile = vec![line(on(high, 0.0), on(low, 0.0))];
                if rl > 0.0 {
                    profile.push(line(on(low, 0.0), on(low, rl)));
                }
                profile.push(line(on(low, rl), on(high, rh)));
                if rh > 0.0 {
                    profile.push(line(on(high, rh), on(high, 0.0)));
                }
                (turned(profile, origin, axis), radial - axis * tan_angle)
            }
            Implicit::Torus {
                centre,
                axis,
                major,
                minor,
            } => {
                let radial = unit(at - centre - axis * (at - centre).dot(axis))?;
                let tube = centre - radial * major;
                let circle = Piece::Arc {
                    center: xyz(tube),
                    axis: xyz(unit(axis.cross(radial))?),
                    reference: xyz(-radial),
                    radius: minor,
                    start: 0.0,
                    end: std::f64::consts::TAU,
                };
                (
                    turned(vec![circle], centre, axis),
                    at - (centre + radial * major),
                )
            }
        };
        Ok((solid, wall.outward.dot(natural) > 0.0))
    }
}

/// The third face, the two walls, and the edges of a touch, each with its wall's place.
type Walls = (FaceId, [FaceId; 2], Vec<(EdgeId, usize)>);

/// The face every edge at `v` bounds, the two others that each bound two of the four ends there
/// (a closed edge is two ends), and the edges.
fn walls_of(k: &Kernel, b: &mut Brep, v: VertexId) -> Result<Option<Walls>> {
    let edges = creases(k, b, v)?;
    // the two faces of a seam at `v` are one wall: the second is read as the first
    let mut joined: Vec<(FaceId, FaceId)> = Vec::new();
    for e in vertex::edges(b, v, None)? {
        if edges.contains(&e) {
            continue;
        }
        if is_seam_split(k, b, e)? {
            if let [f, g] = edge::faces(b, e, None)?[..] {
                joined.push((g, f));
            }
        }
    }
    let mut sides = Vec::new();
    for &e in &edges {
        let (start, end) = edge::start_end_vertices(b, e)?;
        if !edge::is_manifold(b, e)? {
            return Ok(None);
        }
        let [f, g] = edge::faces(b, e, None)?[..] else {
            return Ok(None);
        };
        if f == g {
            return Ok(None);
        }
        let wall = |face: FaceId| {
            joined
                .iter()
                .find(|&&(g, _)| g == face)
                .map_or(face, |&(_, f)| f)
        };
        let (f, g) = (wall(f), wall(g));
        sides.push((e, [f, g]));
        if start == end {
            sides.push((e, [f, g]));
        }
    }
    if sides.len() != 4 {
        return Ok(None);
    }
    let Some(&(_, [f, g])) = sides.first() else {
        return Ok(None);
    };
    // the face all four ends lie on, and the other face of each
    for third in [f, g] {
        if !sides.iter().all(|(_, s)| s.contains(&third)) {
            continue;
        }
        let others: Vec<FaceId> = sides
            .iter()
            .filter_map(|(_, s)| s.iter().copied().find(|&face| face != third))
            .collect();
        let Some(&first) = others.first() else {
            return Ok(None);
        };
        let Some(&second) = others.iter().find(|&&face| face != first) else {
            return Ok(None);
        };
        let twice = |face| others.iter().filter(|&&o| o == face).count() == 2;
        if !(twice(first) && twice(second)) {
            return Ok(None);
        }
        let mut on: Vec<(EdgeId, usize)> = Vec::new();
        for ((e, _), face) in sides.iter().zip(&others) {
            if !on.iter().any(|(seen, _)| seen == e) {
                on.push((*e, usize::from(*face == second)));
            }
        }
        return Ok(Some((third, [first, second], on)));
    }
    Ok(None)
}

/// The face's whole surface and outward normal at `at`; `None` for a surface with no such form.
fn curved_wall(k: &Kernel, b: &mut Brep, face: FaceId, at: Point3) -> Result<Option<CurvedWall>> {
    let Some(surface) = face2::surface(b, face)? else {
        return Ok(None);
    };
    let implicit = match plane_of(k, surface)? {
        Some((origin, normal)) => Implicit::Plane { origin, normal },
        None => match AnalyticSupport::of(surface) {
            Some(support) => support.implicit(),
            None => return Ok(None),
        },
    };
    let Some(outer) = face2::outer_faceuse(b, face)? else {
        return Ok(None);
    };
    let tolerance = b.tolerance();
    let Some(outward) = face_normal_at_point(k, b, face, at, tolerance, outer)? else {
        return Ok(None);
    };
    Ok(Some(CurvedWall {
        face,
        surface: implicit,
        outward: outward.value,
    }))
}

/// The touch at `v`, or `None` where the vertex is not one [`plan_curved`] plans.
fn touch_at(
    k: &Kernel,
    b: &mut Brep,
    v: VertexId,
    radius: f64,
    tangent: f64,
) -> Result<Option<CurvedTouch>> {
    let Some((third, [fa, fb], edges)) = walls_of(k, b, v)? else {
        return Ok(None);
    };
    let at = vertex::point(b, v)?;
    let (Some(a), Some(z)) = (curved_wall(k, b, fa, at)?, curved_wall(k, b, fb, at)?) else {
        return Ok(None);
    };
    if matches!(a.surface, Implicit::Plane { .. }) && matches!(z.surface, Implicit::Plane { .. }) {
        return Ok(None);
    }
    let phi = angle(a.outward, z.outward);
    if !(phi.is_finite() && phi > MIN_WEDGE && phi < std::f64::consts::PI - MIN_WEDGE) {
        return Ok(None);
    }
    let Ok(axis) = a.outward.cross(z.outward).unitize() else {
        return Ok(None);
    };
    // every end leaves the vertex along the line, each wall's two in opposite senses: the walls
    // pass each other there
    let mut ways = [[0usize; 2]; 2];
    for &(e, wall) in &edges {
        let (start, end) = edge::start_end_vertices(b, e)?;
        let leaves = if start == end {
            [true, false]
                .into_iter()
                .map(|at_start| {
                    let d = leaving_derivative(k, b, e, at_start)?;
                    Ok(d.and_then(|d| d.unitize().ok()))
                })
                .collect::<Result<Vec<_>>>()?
        } else {
            vec![leaving(k, b, e, v)?]
        };
        for d in leaves {
            let Some(d) = d else {
                return Ok(None);
            };
            let off = angle(d, axis);
            let way = if off < tangent {
                0
            } else if off > std::f64::consts::PI - tangent {
                1
            } else {
                return Ok(None);
            };
            if let Some(n) = ways.get_mut(wall).and_then(|w| w.get_mut(way)) {
                *n += 1;
            }
        }
    }
    if ways != [[1, 1], [1, 1]] {
        return Ok(None);
    }
    let edges: Vec<EdgeId> = edges.iter().map(|&(e, _)| e).collect();
    let Some(far) = reach(k, b, &edges, at, Vec3::length)? else {
        return Ok(None);
    };
    Ok(Some(CurvedTouch {
        at,
        walls: [a, z],
        third,
        edges,
        radius,
        axis,
        reach: far + radius,
    }))
}

/// As [`plan`], the vertices where the two faces that touch are not both planes (module docs,
/// "Curved faces").
///
/// # Errors
/// As [`plan`].
pub fn plan_curved(
    k: &Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    sizes: &[f64],
    tangent: f64,
) -> Result<Vec<CurvedTouch>> {
    k.check_cancelled(OP)?;
    let mut touches = Vec::new();
    // two edges and a closed one have four ends
    if picked.len() < 3
        || (sizes.len() != 1 && sizes.len() != picked.len())
        || !(tangent > 0.0 && tangent < std::f64::consts::FRAC_PI_2)
    {
        return Ok(touches);
    }
    for (v, radius) in vertices(k, b, picked, sizes)? {
        k.check_cancelled(OP)?;
        let Some(touch) = touch_at(k, b, v, radius, tangent)? else {
            continue;
        };
        if all_convex(k, b, &touch.edges)? {
            touches.push(touch);
        }
    }
    Ok(touches)
}

/// The end edges on the third face of `face`, the round the cut of `touch`'s sliver left on
/// `b`: `None` unless `is_third` holds the other face of exactly two of its edges, and every
/// other edge lies between it and a surface of `walls` (the two walls of the body before the
/// cut), as the cut leaves it where the body fills the space between the walls' surfaces as
/// far as the round runs.
///
/// # Errors
/// Failures reading the B-rep.
pub fn curved_round_ends(
    b: &Brep,
    face: FaceId,
    touch: &CurvedTouch,
    walls: &[Surface],
    is_third: impl Fn(&Brep, FaceId) -> bool,
) -> Result<Option<[EdgeId; 2]>> {
    let half = Vec3::new(touch.reach, touch.reach, touch.reach);
    let region = Extent3d::from_points(touch.at - half, touch.at + half);
    let tol = b.tolerance();
    let mut ends = Vec::new();
    for e in face4::edges(b, face, None, false, None)? {
        let [f, g] = edge::faces(b, e, None)?[..] else {
            return Ok(None);
        };
        let beside = if f == face { g } else { f };
        if is_third(b, beside) {
            ends.push(e);
            continue;
        }
        let Some(surface) = face2::surface(b, beside)? else {
            return Ok(None);
        };
        let mut on_a_wall = false;
        for wall in walls {
            on_a_wall |= match (surface.kind(), wall.kind()) {
                (SurfaceKind::Plane(p), SurfaceKind::Plane(q)) => {
                    let n = q.position().x_axis().cross(q.position().y_axis());
                    let off = (p.position().origin() - q.position().origin()).dot(n);
                    let m = p.position().x_axis().cross(p.position().y_axis());
                    m.cross(n).length() * touch.reach <= tol && off.abs() <= tol
                }
                _ => surface.same_analytic_surface(wall, tol, &region) == Some(true),
            };
        }
        if !on_a_wall {
            return Ok(None);
        }
    }
    Ok(<[EdgeId; 2]>::try_from(ends).ok())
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
