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
//! One side face of a round may be a cylinder that runs parallel to the edge: the section is the
//! same all along it, `b_i` is the cylinder's tangent there, and the rail's foot `f_i` is where
//! the ball touches it, off that ray. So `h_0 - h_1` is taken at the feet. The line it vanishes on
//! meets the cylinder's circle at `V` and at most once more. Where that lies between `V` and the
//! foot, the section ends on more than two pieces, and this rule stays out: `b_i` and `f_i` are
//! then on different sides of the line.
//!
//! Not upstream: there the cap of such an End is put on one of the two end faces. Every quantity
//! above is a closed form, for a round of one radius, and for a chamfer between planes.
//! No recursion.

use super::need;
use crate::blend::fill_past_rim::exact_implicit_of;
use crate::blend::fillet_executive::session::SolverObject;
use crate::blend::fillet_solver::p1::FilletSurfaceGenerator;
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, EFF_ZERO};
use crate::surface::implicit::Implicit;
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
}

/// The section of a blend between two side faces: the unit rays `b` they leave the edge along,
/// square to the unit direction `u`, and each end plane's height along `u`.
#[derive(Debug, Clone, Copy)]
struct Wedge {
    b: [Vec3; 2],
    u: Vec3,
    /// End plane `i` stands at `tilts[i] . w` over the section's point `w`.
    tilts: [Vec3; 2],
    /// From V square to the axis of a side face that is a cylinder parallel to `u`; `None` for a
    /// plane.
    axes: [Option<Vec3>; 2],
}

/// Where the blend meets its two side faces, in the section, from V.
#[derive(Debug, Clone, Copy)]
struct Contacts {
    feet: [Vec3; 2],
    /// The ball's centre, and the square of the tangent's length from V to the ball; `None` for
    /// a chamfer.
    ball: Option<(Vec3, f64)>,
}

/// The ball of radius `r` that touches a plane leaving V along the unit ray `flat`, and a cylinder
/// leaving it along `round` with its axis at `axis`, in the sector between the rays. The first
/// foot is on the plane. `None` where no ball touches both ahead of V.
///
/// With `m` the plane's normal into the sector the centre is `c = r m + t flat`. Its distance
/// from the axis is `R + r`, or `R - r` with the ball inside the cylinder, so
/// `t^2 - 2 (flat . axis) t + 2 r (s R - m . axis) = 0` with `s` = -1, or 1 inside. Rolled out
/// from V the ball first touches both at the smaller positive root.
fn beside_cylinder(flat: Vec3, round: Vec3, axis: Vec3, r: f64) -> Option<Contacts> {
    let inward = |ray: Vec3, other: Vec3| (other - ray * ray.dot(other)).unitize().ok();
    let (m, into) = (inward(flat, round)?, inward(round, flat)?);
    let radius = axis.length();
    let side = if into.dot(axis) > 0.0 { 1.0 } else { -1.0 };
    let apart = radius - side * r;
    if apart <= EFF_ZERO {
        return None;
    }
    let (along, rest) = (flat.dot(axis), 2.0 * r * (side * radius - m.dot(axis)));
    let under = along * along - rest;
    if under < 0.0 || (rest > 0.0 && along <= 0.0) {
        return None;
    }
    let root = under.sqrt();
    let t = if rest > 0.0 {
        rest / (along + root)
    } else if along > 0.0 {
        along + root
    } else {
        rest / (along - root)
    };
    let centre = m * r + flat * t;
    let foot = axis + (centre - axis) * (radius / apart);
    (t.is_finite() && foot.dot(round) > 0.0).then_some(Contacts {
        feet: [flat * t, foot],
        ball: Some((centre, t * t)),
    })
}

/// S and the two rails' ends, from V.
#[derive(Debug, Clone, Copy)]
struct Split {
    split: Vec3,
    rails: [Vec3; 2],
}

impl Wedge {
    /// The section between two planes; `None` unless both end planes cross the edge's direction
    /// and the two rays span a sector.
    fn new(b: [Vec3; 2], u: Vec3, normals: [Vec3; 2]) -> Option<Self> {
        let [b0, b1] = b;
        if b0.cross(b1).length() <= EFF_ZERO {
            return None;
        }
        let tilt = |n: Vec3| {
            let along = n.dot(u);
            (along.abs() > EFF_ZERO).then(|| n * (-1.0 / along))
        };
        let [n0, n1] = normals;
        Some(Self {
            b,
            u,
            tilts: [tilt(n0)?, tilt(n1)?],
            axes: [None, None],
        })
    }

    /// The same between side faces of which one may be a cylinder (`axes`).
    fn beside(self, axes: [Option<Vec3>; 2]) -> Self {
        Self { axes, ..self }
    }

    /// The blend's feet for the offsets `r` of its centre from the two side faces. `None` for two
    /// cylinders, and for a chamfer beside one.
    fn contacts(&self, r: [f64; 2], section: Section) -> Option<Contacts> {
        let ([b0, b1], [r0, r1]) = (self.b, r);
        match (self.axes, section) {
            ([None, None], _) => {
                let (cos, sin) = (b0.dot(b1), b0.cross(b1).length());
                // the centre is `r_i` off ray `i`
                let (f0, f1) = ((r1 + r0 * cos) / sin, (r0 + r1 * cos) / sin);
                let ahead = f0 > 0.0 && f1 > 0.0;
                ahead.then(|| Contacts {
                    feet: [b0 * f0, b1 * f1],
                    ball: (section == Section::Arc)
                        .then(|| ((b0 + b1) * (f0 / (1.0 + cos)), f0 * f0)),
                })
            }
            ([None, Some(axis)], Section::Arc) => beside_cylinder(b0, b1, axis, r0),
            ([Some(axis), None], Section::Arc) => {
                let found = beside_cylinder(b1, b0, axis, r0)?;
                let [on_plane, on_cylinder] = found.feet;
                Some(Contacts {
                    feet: [on_cylinder, on_plane],
                    ..found
                })
            }
            _ => None,
        }
    }

    /// S for the offsets `r` of the blend's centre from the two side faces, or `None` where one
    /// end plane holds the end: within `tol` of both rails' ends on it, or on the same side of
    /// the other plane over both feet.
    fn split(&self, r: [f64; 2], section: Section, tol: f64) -> Option<Split> {
        let ([b0, b1], [tilt0, tilt1]) = (self.b, self.tilts);
        let Contacts {
            feet: [f0, f1],
            ball,
        } = self.contacts(r, section)?;
        let roomy = f0.length() > tol && f1.length() > tol;
        // how far the first end plane stands over the second at the two rails
        let over = tilt0 - tilt1;
        let (d0, d1) = (over.dot(f0), over.dot(f1));
        let ridge = d0 < -tol && d1 > tol;
        let valley = d0 > tol && d1 < -tol;
        // a curved wall that crosses the line the planes share before the blend meets it
        let crossed = over.dot(b0) * d0 <= 0.0 || over.dot(b1) * d1 <= 0.0;
        if !roomy || !(ridge || valley) || crossed {
            return None;
        }
        // the crossing's ray in the section
        let (a0, a1) = (over.dot(b1).abs(), over.dot(b0).abs());
        let ray = b0 * a0 + b1 * a1;
        let length = ray.length();
        let s = match ball {
            // |s w - c| = r with |c|^2 - r^2 the tangent's length squared, the nearer root
            Some((centre, tangent)) => {
                let along = ray.dot(centre) / length;
                let under = along * along - tangent;
                if under < 0.0 || along <= 0.0 {
                    return None;
                }
                tangent / (along + under.sqrt())
            }
            // s w = x b_0 + y b_1 with x / |f_0| + y / |f_1| = 1
            None => length / (a0 / f0.length() + a1 / f1.length()),
        };
        let crossing = ray * (s / length);
        let split = crossing + self.u * tilt0.dot(crossing);
        let rails = [f0 + self.u * tilt0.dot(f0), f1 + self.u * tilt1.dot(f1)];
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

/// From `at` square to the axis of face `f`'s surface where that is a cylinder through `at` whose
/// axis runs along the unit direction `u`: no further off than `tol` over its radius and the
/// blend's `r`. `None` otherwise.
fn cylinder_axis(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    (at, u): (Point3, Vec3),
    r: f64,
    tol: f64,
) -> Result<Option<Vec3>> {
    let Some(Implicit::Cone {
        origin,
        axis,
        radius,
        tan_angle,
    }) = exact_implicit_of(k, b, f)?
    else {
        return Ok(None);
    };
    let from = origin - at;
    let square = from - u * from.dot(u);
    let parallel = tan_angle.abs() <= EFF_ZERO && axis.cross(u).length() * (radius + r) <= tol;
    let through = (square.length() - radius).abs() <= tol;
    Ok((parallel && through).then_some(square))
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
/// solver's rails; `None` for a section that is neither a ball's arc nor a chamfer's segment.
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
    let mut walls = Vec::new();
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
        let Some(normal) = plane_normal(target, end)? else {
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
        walls.push(near);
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
    let u = -leaving.unitize()?;
    let at = target.vertex(vertex)?.point;
    let mut axes = [None, None];
    for (axis, &wall) in axes.iter_mut().zip(&walls) {
        if plane_normal(target, wall)?.is_none() {
            *axis = cylinder_axis(k, target, wall, (at, u), r0, tol)?;
            if axis.is_none() {
                return Ok(None);
            }
        }
    }
    let Some(wedge) = Wedge::new([b0, b1], u, [n0, n1]) else {
        return Ok(None);
    };
    let Some(found) = wedge.beside(axes).split([r0, r1], section, tol) else {
        return Ok(None);
    };
    let [first, _] = sides;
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
    use super::{Section, Wedge};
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

    /// Beside a cylinder, on either side of its wall and with the walls in either order: the feet
    /// are on the two walls, S is on the ball and on both planes, and the three points turn one way
    /// about the ball's centre.
    #[test]
    fn beside_a_cylinder_the_split_is_on_the_ball_and_on_both_planes() {
        let r = 0.6;
        for degrees in [70.0_f64, 110.0, 150.0] {
            let (sin, cos) = det::sin_cos(degrees.to_radians());
            let b1 = Vec3::new(cos, sin, 0.0);
            // square to b1, into the sector
            let into = Vec3::new(sin, -cos, 0.0);
            // the planes cross along the sector's bisector
            let (n0, n1) = (X - b1 + Z, b1 - X + Z);
            for (radius, side) in [(5.0, 1.0), (5.0, -1.0), (1.7, -1.0)] {
                let axis = into * (radius * side);
                let wedge = Wedge::new([X, b1], Z, [n0, n1]).unwrap();
                let wedge = wedge.beside([None, Some(axis)]);
                let case = format!("{degrees} degrees, {radius}, {side}");
                let found = wedge.contacts([r, r], Section::Arc).unwrap();
                let (centre, _) = found.ball.unwrap();
                let [f0, f1] = found.feet;
                assert!(f0.cross(X).length() < 1e-13 && f0.x > 0.0, "{case}");
                assert!(((f1 - axis).length() - radius).abs() < 1e-13, "{case}");
                for foot in [f0, f1] {
                    assert!(((foot - centre).length() - r).abs() < 1e-13, "{case}");
                }
                let split = wedge.split([r, r], Section::Arc, 1e-6).unwrap();
                let s = split.split;
                let flat = Vec3::new(s.x, s.y, 0.0);
                assert!(((flat - centre).length() - r).abs() < 1e-13, "{case}");
                assert!(s.dot(n0).abs() < 1e-13 && s.dot(n1).abs() < 1e-13, "{case}");
                let turn = |a: Vec3, b: Vec3| (a - centre).cross(b - centre).z;
                assert!(turn(f0, flat) < 0.0 && turn(flat, f1) < 0.0, "{case}");
                // the walls the other way round
                let back = Wedge::new([b1, X], Z, [n1, n0]).unwrap();
                let back = back.beside([Some(axis), None]);
                let back = back.split([r, r], Section::Arc, 1e-6).unwrap();
                assert!((back.split - s).length() < 1e-13, "{case}");
            }
        }
    }

    /// Inside a narrow cylinder the wall turns back over the line the end planes cross on before the
    /// ball touches it: both feet lie on one side of the line, and the end is not split. A ball
    /// that touches the wall before that is.
    #[test]
    fn a_wall_that_crosses_the_ridge_before_the_foot_is_not_split() {
        // the wall leaves along y and turns over to x about (2, 0); the planes cross along x = y / 8
        let (n0, n1) = (Z + X - Y * 0.125, Z - X + Y * 0.125);
        let wedge = Wedge::new([X, Y], Z, [n0, n1]).unwrap();
        let wedge = wedge.beside([None, Some(X * 2.0)]);
        let split = |r: f64| wedge.split([r, r], Section::Arc, 1e-6);
        let over = |r: f64| {
            let [_, foot] = wedge.contacts([r, r], Section::Arc).unwrap().feet;
            foot.x - foot.y * 0.125
        };
        assert!(over(0.02) < 0.0 && split(0.02).is_some());
        assert!(over(0.5) > 0.0 && split(0.5).is_none());
    }

    /// The other way: the line lies behind the wall where both leave V, and the wall turns away
    /// over it. The feet are on two sides of it then, and the end is not split either.
    #[test]
    fn a_wall_that_turns_away_over_the_ridge_is_not_split() {
        // the wall leaves along y about (-2, 0); the planes cross along x = -y / 8
        let (n0, n1) = (Z + X + Y * 0.125, Z - X - Y * 0.125);
        let wedge = Wedge::new([X, Y], Z, [n0, n1]).unwrap();
        let wedge = wedge.beside([None, Some(X * -2.0)]);
        for (r, crosses) in [(0.5, false), (2.0, true)] {
            let [_, foot] = wedge.contacts([r, r], Section::Arc).unwrap().feet;
            assert_eq!(foot.x + foot.y * 0.125 < 0.0, crosses, "{r}: {foot:?}");
            assert!(wedge.split([r, r], Section::Arc, 1e-6).is_none(), "{r}");
        }
    }

    /// Two cylinders, a chamfer beside one, and a ball too large for the cylinder it is in have no
    /// closed form here.
    #[test]
    fn what_has_no_section_here_is_not_split() {
        let wedge = square_ridge();
        let round = Some(X * 3.0);
        let arc = |w: Wedge, r: f64| w.contacts([r, r], Section::Arc).is_some();
        assert!(arc(wedge.beside([None, round]), 0.5));
        assert!(!arc(wedge.beside([Some(Y * 3.0), round]), 0.5));
        assert!(!arc(wedge.beside([None, round]), 3.5));
        let chamfer = wedge.beside([None, round]);
        assert!(chamfer.contacts([0.5, 0.5], Section::Segment).is_none());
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
