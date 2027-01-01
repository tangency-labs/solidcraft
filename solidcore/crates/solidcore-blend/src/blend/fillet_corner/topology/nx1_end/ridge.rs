//! An End on a ridge or in a valley: the blended edge stops at a vertex `V` of four edges, where
//! its two side edges lie on two different end faces and those faces meet along the fourth edge.
//!
//! In the plane square to the blended edge, with `V` the origin, the blend covers part of the
//! sector between the unit rays `b_0`, `b_1` its two side faces leave the edge along. With
//! `u` the blended edge's direction out of the part it runs along, the plane of end face `i`
//! stands over the point `w` of that section at the height `h_i(w) = -(n_i . w) / (n_i . u)`.
//! Side edge `i` is where end face `i` meets side face `i`, so the rail on side face `i` ends on
//! end face `i`. With `g_i = h_0(b_i) - h_1(b_i)`, neither end face alone ends both rails where
//!
//! ```text
//! g_0 < 0 < g_1   (a ridge: each rail ends on the lower plane there)
//! g_1 < 0 < g_0   (a valley: each rail ends on the higher one)
//! ```
//!
//! The end is then the lower of the two planes all over the section on a ridge, and the higher
//! one in a valley, on both of them. One face continued to the other rail ends past that rail's
//! side edge on a ridge, and short of it in a valley, where the blend closes all the same with a
//! slightly wrong volume. The planes cross along the fourth edge's line, which passes `V` into
//! the sector along `w* = |g_1| b_0 + |g_0| b_1` (`h_0 - h_1` is linear and vanishes on it). The
//! end rib passes from one end face to the other at `S`, where that line meets the blend's
//! section.
//!
//! The height is measured along the edge and the argument never says on which side the material
//! is, so it is the same for a blend that adds material and for one that takes it away.
//!
//! Not upstream: there the cap of such an End is put on one of the two end faces. Built between
//! planes, where every quantity above is a closed form but the place on a curvature-continuous
//! section, which is bisected, for a round of one radius, circular or curvature-continuous, and a
//! chamfer. No recursion.

use super::need;
use crate::blend::fillet_executive::session::SolverObject;
use crate::blend::fillet_section::section::GnSectionFsg;
use crate::blend::fillet_solver::p1::FilletSurfaceGenerator;
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, EFF_ZERO};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::edge;
use crate::topology::edgeuse::{p1 as eu1, p3 as eu3};
use crate::topology::{Brep, EdgeId, EdgeuseId, FaceId, VertexId};

/// Where the end rib and the cap of an End on a ridge or in a valley pass from one end face to the other.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct RidgeEnd {
    /// The end faces across the corner's first and second side edges.
    pub(super) faces: [FaceId; 2],
    /// The first side edge.
    pub(super) side_edge: EdgeId,
    /// V's point.
    pub(super) at: Point3,
    /// S: the line the end faces share, continued past V, on the blend.
    pub(super) split: Point3,
    /// The largest distance from V to S and to the two rails' ends: how far the end faces'
    /// surfaces are needed past V.
    pub(super) reach: f64,
}

/// The blend's curve in the section square to its edge.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Section {
    /// The arc of a ball touching both side faces.
    Arc,
    /// The segment between the two rails' feet.
    Segment,
    /// The section of contact `order` with both side faces and this thumbweight
    /// ([`crate::blend::fillet_section`]), on the feet of a ball touching them.
    Smooth { order: usize, thumbweight: f64 },
}

impl Section {
    /// The section between two side faces whose rays meet at the angle of cosine `cos`: a smooth
    /// one's thumbweight can depend on it.
    fn between(self, k: &Kernel, cos: f64) -> Result<Self> {
        let Self::Smooth { order, thumbweight } = self else {
            return Ok(self);
        };
        // the ball's radii to its contacts stand square to the rays
        let thumbweight = GnSectionFsg::new(order, thumbweight).thumbweight_at(k, -cos)?;
        Ok(Self::Smooth { order, thumbweight })
    }
}

/// How far along its first ray, in parts of the rail's foot there, the section of contact `order`
/// and thumbweight `w` lies at its parameter `t`, and by its symmetry along the second at `1 - t`:
/// `f(t) (1 - p1(t))` of [`crate::blend::fillet_section`]. Between planes a side face's foot moves
/// along its ray as far as the ball's radius grows, so the faces' expansions are their first terms
/// `T_i(u) = u e_i`, and with `q = 1 - t`
///
/// ```text
/// f(t) (1 - p1(t)) = q^(n+1) / (q^(n+1) + t^(n+1)) * q (1 - w) / (1 - w q).
/// ```
///
/// It falls from 1 at `t = 0` to 0 at `t = 1`.
fn smooth_part(order: usize, w: f64, t: f64) -> f64 {
    let q = 1.0 - t;
    let power = |x: f64| (0..order).fold(x, |p, _| p * x);
    let (near, far) = (power(q), power(t));
    near / (near + far) * q * (1.0 - w) / (1.0 - w * q)
}

/// The place along the rays, in parts of the feet, where the section of contact `order` and
/// thumbweight `w` meets the ray `a_0 b_0 + a_1 b_1` of parts `a0` and `a1`, both over 0.
fn smooth_crossing(order: usize, w: f64, a0: f64, a1: f64) -> [f64; 2] {
    let parts = |t: f64| [smooth_part(order, w, t), smooth_part(order, w, 1.0 - t)];
    // the first part falls and the second rises along the section
    let (mut low, mut high) = (0.0, 1.0);
    loop {
        let t = 0.5 * (low + high);
        let [x, y] = parts(t);
        if t <= low || t >= high {
            return [x, y];
        }
        if x * a1 > y * a0 {
            low = t;
        } else {
            high = t;
        }
    }
}

/// The section of a blend between two planes: the unit rays `b` its side faces leave the edge
/// along, square to the unit direction `u`, and each end plane's height along `u` over the two
/// rays.
#[derive(Debug, Clone, Copy)]
struct Wedge {
    b: [Vec3; 2],
    u: Vec3,
    /// `heights[i][j]`: end plane `i` over ray `j`.
    heights: [[f64; 2]; 2],
}

/// S and the two rails' ends, from V.
#[derive(Debug, Clone, Copy)]
struct Split {
    split: Vec3,
    rails: [Vec3; 2],
}

impl Wedge {
    /// `None` unless both end planes cross the edge's direction and the two rays span a sector.
    fn new(b: [Vec3; 2], u: Vec3, normals: [Vec3; 2]) -> Option<Self> {
        let [b0, b1] = b;
        if b0.cross(b1).length() <= EFF_ZERO {
            return None;
        }
        let height = |n: Vec3| {
            let along = n.dot(u);
            (along.abs() > EFF_ZERO).then(|| [-n.dot(b0) / along, -n.dot(b1) / along])
        };
        let [n0, n1] = normals;
        Some(Self {
            b,
            u,
            heights: [height(n0)?, height(n1)?],
        })
    }

    /// S for the offsets `r` of the blend's centre from the two side planes, or `None` where one
    /// end plane holds the end: within `tol` of both rails' ends on it, or on the same side of
    /// the other plane over both rays.
    fn split(&self, r: [f64; 2], section: Section, tol: f64) -> Option<Split> {
        let ([b0, b1], [r0, r1]) = (self.b, r);
        let [[h00, h01], [h10, h11]] = self.heights;
        let (cos, sin) = (b0.dot(b1), b0.cross(b1).length());
        // the rails' feet along the rays: the centre is `r_i` off ray `i`
        let feet = [(r1 + r0 * cos) / sin, (r0 + r1 * cos) / sin];
        let [f0, f1] = feet;
        let roomy = f0 > tol && f1 > tol;
        // how far the first end plane stands over the second at the two rails
        let (g0, g1) = (h00 - h10, h01 - h11);
        let (d0, d1) = (g0 * f0, g1 * f1);
        let ridge = d0 < -tol && d1 > tol;
        let valley = d0 > tol && d1 < -tol;
        if !roomy || !(ridge || valley) {
            return None;
        }
        // the crossing's ray in the section
        let (a0, a1) = (g1.abs(), g0.abs());
        let ray = b0 * a0 + b1 * a1;
        let length = ray.length();
        let s = match section {
            Section::Arc => {
                // |s w - c| = r with |c|^2 - r^2 = f^2 (the tangent's length), the nearer root
                let centre = (b0 + b1) * (f0 / (1.0 + cos));
                let along = ray.dot(centre) / length;
                let under = along * along - f0 * f0;
                if under < 0.0 {
                    return None;
                }
                f0 * f0 / (along + under.sqrt())
            }
            // s w = x b_0 + y b_1 with x / f_0 + y / f_1 = 1
            Section::Segment => length / (a0 / f0 + a1 / f1),
            Section::Smooth { order, thumbweight } => {
                let [x, y] = smooth_crossing(order, thumbweight, a0 / f0, a1 / f1);
                length * (x * f0 + y * f1) / (a0 + a1)
            }
        };
        let (x, y) = (a0 * s / length, a1 * s / length);
        let split = b0 * x + b1 * y + self.u * (h00 * x + h01 * y);
        let rails = [(b0 + self.u * h00) * f0, (b1 + self.u * h11) * f1];
        let clear = split.length().is_finite() && rails.iter().all(|&e| (split - e).length() > tol);
        clear.then_some(Split { split, rails })
    }
}

/// The unit normal of face `f`'s surface where it is a plane; `None` otherwise.
fn plane_normal(b: &Brep, f: FaceId) -> Result<Option<Vec3>> {
    Ok(match b.face(f)?.surface.as_ref().map(Surface::kind) {
        Some(SurfaceKind::Plane(p)) => p.is_planar().1.unitize().ok(),
        _ => None,
    })
}

/// The unit direction in the face of `eu`, square to its edge, into the face, at `vertex`.
fn into_face(k: &Kernel, target: &mut Brep, eu: EdgeuseId, vertex: VertexId) -> Result<Vec3> {
    let e = need(eu1::edge(target, eu)?, "blended edge use without edge")?;
    let interval = edge::interval(target, e)?;
    let t = if edge::start_vertex(target, e)? == Some(vertex) {
        interval.min()
    } else {
        interval.max()
    };
    let options = eu3::BinormalOptions::default();
    eu3::evaluate_binormal(k, target, eu, t, true, &options)?
        .binormal
        .unitize()
}

/// The blend's section and its centre's offsets from the two side planes, in the order of the
/// solver's rails; `None` for a section that is none of [`Section`]'s.
fn section_of(solver: &SolverObject) -> Result<Option<(Section, [f64; 2])>> {
    let SolverObject::ConstantRadius(cr) = solver else {
        return Ok(None);
    };
    let r = [cr.fillet_radius(0)?, cr.fillet_radius(1)?];
    let [r0, r1] = r;
    Ok(match solver.base().fillet_surface_generator() {
        Some(FilletSurfaceGenerator::Circular(_)) if r0.to_bits() == r1.to_bits() => {
            Some((Section::Arc, r))
        }
        Some(FilletSurfaceGenerator::Linear) => Some((Section::Segment, r)),
        Some(FilletSurfaceGenerator::GnSection(g)) if r0.to_bits() == r1.to_bits() => {
            let (order, thumbweight) = (g.order, g.thumbweight);
            Some((Section::Smooth { order, thumbweight }, r))
        }
        _ => None,
    })
}

/// Whether the corner at `vertex`, of four edges, is an End on a ridge or in a valley (module
/// docs), and where it passes from one end face to the other. `sides` are the side edges' uses on the two end
/// faces, `filleted` the blended edge's use. `None` for every other corner, whose End stays as
/// it was.
///
/// # Errors
/// Those of the topology lookups and curve evaluations.
pub(super) fn ridge_end(
    k: &Kernel,
    target: &mut Brep,
    solver: &SolverObject,
    filleted: EdgeuseId,
    sides: [EdgeuseId; 2],
    vertex: VertexId,
    tol: f64,
) -> Result<Option<RidgeEnd>> {
    let Some((section, offsets)) = section_of(solver)? else {
        return Ok(None);
    };
    let blended = need(
        eu1::edge(target, filleted)?,
        "filleted edge use without edge",
    )?;
    if edge::is_closed(target, blended)? {
        return Ok(None);
    }
    let blend_uses = [filleted, super::super::radial(target, filleted)?];
    let mut faces = Vec::new();
    let mut normals = Vec::new();
    let mut rays = Vec::new();
    let mut radii = Vec::new();
    for side in sides {
        let across = super::super::radial(target, side)?;
        let (Some(end), Some(near)) = (eu1::face(target, side)?, eu1::face(target, across)?) else {
            return Ok(None);
        };
        // the blended edge's use on the side face this side edge bounds
        let mut near_use = None;
        for eu in blend_uses {
            if eu1::face(target, eu)? == Some(near) {
                near_use = Some(eu);
            }
        }
        let Some(near_use) = near_use else {
            return Ok(None);
        };
        let (Some(normal), Some(_)) = (plane_normal(target, end)?, plane_normal(target, near)?)
        else {
            return Ok(None);
        };
        // the offset from that face is that of the solver's rail on it
        let [on_first, on_second] = offsets;
        let offset = if solver.base().edgeuse(0)? == Some(near_use) {
            on_first
        } else {
            on_second
        };
        faces.push(end);
        normals.push(normal);
        rays.push(into_face(k, target, near_use, vertex)?);
        radii.push(offset);
    }
    let (&[f0, f1], &[n0, n1], &[b0, b1], &[r0, r1]) = (
        faces.as_slice(),
        normals.as_slice(),
        rays.as_slice(),
        radii.as_slice(),
    ) else {
        return Ok(None);
    };
    if f0 == f1 {
        return Ok(None);
    }
    let Some(leaving) = super::tangent_leaving(k, target, blended, vertex)? else {
        return Ok(None);
    };
    let Some(wedge) = Wedge::new([b0, b1], -leaving.unitize()?, [n0, n1]) else {
        return Ok(None);
    };
    let section = section.between(k, b0.dot(b1))?;
    let Some(found) = wedge.split([r0, r1], section, tol) else {
        return Ok(None);
    };
    let [first, _] = sides;
    let at = target.vertex(vertex)?.point;
    let reach = found
        .rails
        .iter()
        .fold(found.split.length(), |d, e| d.max(e.length()));
    Ok(Some(RidgeEnd {
        faces: [f0, f1],
        side_edge: need(eu1::edge(target, first)?, "side edge use without edge")?,
        at,
        split: at + found.split,
        reach,
    }))
}

#[cfg(test)]
mod tests {
    use super::{smooth_crossing, smooth_part, Section, Wedge};
    use crate::math::{det, Vec3};

    const X: Vec3 = Vec3::new(1.0, 0.0, 0.0);
    const Y: Vec3 = Vec3::new(0.0, 1.0, 0.0);
    const Z: Vec3 = Vec3::new(0.0, 0.0, 1.0);

    /// Two planes at 45 degrees to a square corner's edge, `z = -x` over the ray `x` and
    /// `z = -y` over the ray `y`: the end is `-max(x, y)`, so the ridge runs along `x = y`.
    fn square_ridge() -> Wedge {
        Wedge::new([X, Y], Z, [X + Z, Y + Z]).unwrap()
    }

    #[test]
    fn a_round_meets_the_ridge_on_the_bisector() {
        // the ball's centre is (r, r): on x = y its near point is r (1 - 1 / sqrt 2)
        let r = 0.5;
        let found = square_ridge().split([r, r], Section::Arc, 1e-6).unwrap();
        let x = r * (1.0 - 0.5_f64.sqrt());
        assert!((found.split - Vec3::new(x, x, -x)).length() < 1e-14);
        assert!((found.rails[0] - Vec3::new(r, 0.0, -r)).length() < 1e-14);
        assert!((found.rails[1] - Vec3::new(0.0, r, -r)).length() < 1e-14);
    }

    #[test]
    fn a_chamfer_meets_the_ridge_on_its_chord() {
        // x / 2 + y = 1 and x = y: x = 2 / 3
        let found = square_ridge()
            .split([1.0, 2.0], Section::Segment, 1e-6)
            .unwrap();
        let x = 2.0 / 3.0;
        assert!(
            (found.split - Vec3::new(x, x, -x)).length() < 1e-14,
            "{found:?}"
        );
    }

    /// The section without a thumbweight is its own mirror image: on the bisector at its middle,
    /// where `f = 1/2` and each part is 1/4. Off it, S is on the section and on the ray.
    #[test]
    fn a_smooth_section_meets_the_ridge_where_it_crosses_its_ray() {
        let r = 0.5;
        let section = Section::Smooth {
            order: 2,
            thumbweight: 0.0,
        };
        let found = square_ridge().split([r, r], section, 1e-6).unwrap();
        let x = r / 4.0;
        assert!(
            (found.split - Vec3::new(x, x, -x)).length() < 1e-14,
            "{found:?}"
        );
        assert!((found.rails[0] - Vec3::new(r, 0.0, -r)).length() < 1e-14);
        for (w, a0, a1) in [(0.0, 1.0, 3.0), (0.2, 5.0, 1.0), (-1.5, 1.0, 40.0)] {
            let [x, y] = smooth_crossing(2, w, a0, a1);
            assert!((x * a1 - y * a0).abs() < 1e-14 * (a0 + a1), "{x}, {y}");
            // the parameter that gives x gives y on the other side
            let (mut low, mut high) = (0.0, 1.0);
            for _ in 0..60 {
                let t = 0.5 * (low + high);
                if smooth_part(2, w, t) > x {
                    low = t;
                } else {
                    high = t;
                }
            }
            assert!((smooth_part(2, w, 1.0 - low) - y).abs() < 1e-12);
        }
    }

    /// At any angle between the side faces, S is on the ball, on both planes, and between the
    /// two rails.
    #[test]
    fn the_split_is_on_the_ball_and_on_both_planes() {
        for degrees in [30.0_f64, 75.0, 120.0, 165.0] {
            let (sin, cos) = det::sin_cos(degrees.to_radians());
            let b1 = Vec3::new(cos, sin, 0.0);
            // planes falling along their own ray, at different slopes
            let (n0, n1) = (X * 0.7 + Z, b1 * 1.9 + Z);
            let found =
                Wedge::new([X, b1], Z, [n0, n1])
                    .unwrap()
                    .split([0.8, 0.8], Section::Arc, 1e-6);
            // a plane falling along one ray falls along the other too below 90 degrees: at 30
            // the second is the lower over both
            let both = 0.7 > 1.9 * cos && 1.9 > 0.7 * cos;
            assert_eq!(found.is_some(), both, "{degrees}");
            let Some(found) = found else { continue };
            let s = found.split;
            let centre = Vec3::new(0.8 * (1.0 + cos) / sin, 0.8, 0.0);
            let flat = Vec3::new(s.x, s.y, 0.0);
            assert!(((flat - centre).length() - 0.8).abs() < 1e-13, "{degrees}");
            assert!(s.dot(n0).abs() < 1e-13 && s.dot(n1).abs() < 1e-13);
            assert!(X.cross(flat).z > 0.0 && flat.cross(b1).z > 0.0);
        }
    }

    /// The other way up: the planes rise, `z = x` and `z = y`, and the end is `max(x, y)`. It
    /// passes the same point of the section, as far over V as the ridge's lies under it.
    #[test]
    fn a_valley_is_split_where_its_planes_cross() {
        let r = 0.5;
        let valley = Wedge::new([X, Y], Z, [Z - X, Z - Y]).unwrap();
        for (section, x) in [
            (Section::Arc, r * (1.0 - 0.5_f64.sqrt())),
            (Section::Segment, r / 2.0),
        ] {
            let found = valley.split([r, r], section, 1e-6).unwrap();
            assert!((found.split - Vec3::new(x, x, x)).length() < 1e-14);
            assert!((found.rails[0] - Vec3::new(r, 0.0, r)).length() < 1e-14);
            assert!((found.rails[1] - Vec3::new(0.0, r, r)).length() < 1e-14);
        }
    }

    /// One end plane over both rays is neither, nor are two that agree within the tolerance.
    #[test]
    fn ends_one_face_can_hold_are_not_split() {
        let none = |n: [Vec3; 2]| {
            Wedge::new([X, Y], Z, n)
                .unwrap()
                .split([0.5, 0.5], Section::Arc, 1e-6)
                .is_none()
        };
        assert!(none([Z, Z]));
        assert!(none([X + Y + Z, Z]));
        assert!(none([X * 1e-7 + Z, Y * 1e-7 + Z]));
        assert!(none([Z - X * 1e-7, Z - Y * 1e-7]));
        // an end plane along the edge never crosses it
        assert!(Wedge::new([X, Y], Z, [X, Y + Z]).is_none());
    }
}
