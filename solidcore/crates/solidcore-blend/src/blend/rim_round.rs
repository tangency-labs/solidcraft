//! The plan of a chamfer that goes on round a rim past both its ends: a slanted flat face's rim
//! round a hole (or round a boss) that a third face cuts short, where the chamfer's line on the
//! wall passes the short arc that face leaves of the wall's end instead of ending on it. A hole
//! upright through a chamfered block, say, whose rim on the slanted face rises only a little
//! above the block's top: the chamfer goes on past the rim's two ends, and the two meet under the
//! arc (tangency-labs/solidcraft#38749).
//!
//! Not upstream (solidcore's). The blend executives trim a chamfer on the edges at its ends, and
//! here its line reaches neither, so a chamfer held at its size is refused there as larger than
//! its faces allow.
//!
//! The chamfer of the *whole* rim, as the flat face and the wall would have it if nothing cut
//! them short, has no ends. This plan lays out the ring to build it on (the wall's cylinder and
//! the flat face's plane, just larger than the chamfer) for an application that takes off the
//! part what the chamfer takes off that ring. Past the rim's ends the part has material only
//! below the third face, so what is taken there ends on it.
//!
//! Deviations: none. No recursion.

use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::query::brep::evaluate_surface_normal;
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::topology::face::p2::{outer_faceuse, surface};
use crate::topology::{edge, Brep, EdgeId, FaceId};

/// The most two unit directions may differ by to be taken as one.
const SAME_DIRECTION: f64 = 1e-9;

/// A flat face's rim on a cylinder, chamfered all round: the plane, the cylinder and the sides
/// their faces have.
#[derive(Clone, Copy, Debug)]
pub struct RimRound {
    /// Where the cylinder's axis meets the plane.
    pub centre: Point3,
    /// The axis, out of the material past the plane.
    pub axis: Vec3,
    /// The plane's normal, out of the material.
    pub normal: Vec3,
    /// The cylinder's radius.
    pub radius: f64,
    /// Whether the wall is a hole's (the material outside the cylinder) or a boss's.
    pub hole: bool,
    /// The direction out from the axis, square to it, where the ring's seam goes: opposite the
    /// middle of the picked pieces of the rim, so it is not on the part.
    pub seam: Vec3,
    /// How far apart two surfaces may lie and be one: the part's own tolerance.
    pub zone: f64,
}

/// Which of a [`RimRound`]'s surfaces a face lies on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum On {
    /// The flat face's plane.
    Plane,
    /// The wall's cylinder.
    Wall,
}

/// The ring a whole rim is chamfered on ([`RimRound::ring`]).
#[derive(Clone, Copy, Debug)]
pub struct Ring {
    /// The corners of the section turned about the axis, in order round it.
    pub section: [Point3; 4],
    /// The size of the box that takes off all above the plane, from its frame's origin.
    pub above: [f64; 3],
    /// The box's frame, a row-vector matrix: x, y, the plane's normal, the box's corner.
    pub frame: [[f64; 4]; 4],
}

/// A flat or cylindrical face, with its outward side.
enum Side {
    /// A point of the plane, and its normal out of the material.
    Plane(Point3, Vec3),
    /// A point of the axis, the axis, the radius, and whether the material is outside.
    Wall(Point3, Vec3, f64, bool),
}

/// Face `f` as a [`Side`]; `None` for a face of any other kind.
///
/// # Errors
/// The kernel's errors reading and evaluating the face.
fn side(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<Side>> {
    let Some(s) = surface(b, f)? else {
        return Ok(None);
    };
    let Some(support) = AnalyticSupport::of(s).map(|a| a.implicit()) else {
        return Ok(None);
    };
    let Some(used) = outer_faceuse(b, f)? else {
        return Ok(None);
    };
    let out = if b.faceuse(used)?.orientation == OrientType::Same {
        1.0
    } else {
        -1.0
    };
    let uv = s.natural_uv_domain_with_nurb(k)?.evaluate(0.5, 0.5);
    let normal = evaluate_surface_normal(k, Some(s), uv)? * out;
    Ok(match support {
        Implicit::Plane { origin, .. } => Some(Side::Plane(origin, normal)),
        Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        } if tan_angle.abs() <= 0.0 => {
            let p = s.evaluate_point(k, uv)? - origin;
            let across = p - axis * p.dot(axis);
            Some(Side::Wall(
                origin,
                axis,
                radius.abs(),
                normal.dot(across) < 0.0,
            ))
        }
        _ => None,
    })
}

/// The whole rim's chamfer for the edges `picked` of `b`: the rim between a flat face and a
/// cylinder that every one of them is a convex piece of. `None` where they lie on no such rim or on
/// two, where they go all round it, or where another edge of `b` lies on it, which stays sharp.
///
/// # Errors
/// The kernel's errors reading the edges and their faces.
pub fn plan(k: &Kernel, b: &mut Brep, picked: &[EdgeId]) -> Result<Option<RimRound>> {
    let Some(&first) = picked.first() else {
        return Ok(None);
    };
    let faces = edge::faces(b, first, None)?;
    let &[f0, f1] = faces.as_slice() else {
        return Ok(None);
    };
    let (Some(s0), Some(s1)) = (side(k, b, f0)?, side(k, b, f1)?) else {
        return Ok(None);
    };
    let ((Side::Plane(on, normal), Side::Wall(origin, axis, radius, hole))
    | (Side::Wall(origin, axis, radius, hole), Side::Plane(on, normal))) = (s0, s1)
    else {
        return Ok(None);
    };
    let up = axis.dot(normal);
    // a plane along the axis cuts the cylinder in lines, which close no rim
    if !(up.abs() > SAME_DIRECTION && radius > 0.0) {
        return Ok(None);
    }
    let mut rim = RimRound {
        centre: origin + axis * ((on - origin).dot(normal) / up),
        axis: axis * up.signum(),
        normal,
        radius,
        hole,
        seam: Vec3::ZERO,
        zone: b.tolerance(),
    };
    for e in b.edge_list().to_vec() {
        let held = rim.holds(k, b, e)?;
        if held != picked.contains(&e) || (held && is_concave_edge(k, b, e)?) {
            return Ok(None);
        }
    }
    let Some(seam) = rim.bare(k, b, picked)? else {
        return Ok(None);
    };
    rim.seam = seam;
    Ok(Some(rim))
}

/// What the distances `on_plane` along a plane and `on_wall` along a boss's wall of `radius` are
/// both multiplied by for the point the chamfer is measured from to come to the boss's axis where
/// the wedge between the two faces is widest ([`RimRound::has_room`]); `up` the cosine between the
/// boss's axis and the plane's normal.
fn room_scale(radius: f64, up: f64, [on_plane, on_wall]: [f64; 2]) -> f64 {
    let sharpest = det::sqrt((1.0 - up * up).max(0.0));
    radius * up / (on_plane + on_wall * sharpest)
}

/// How large an equal chamfer of one edge can be ([`equal_chamfer_room`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EqualRoom {
    /// The distance along both faces at which the chamfer's ball is as wide as the wall.
    pub distance: f64,
    /// The wall's radius, the ball's there.
    pub radius: f64,
}

/// The room of an equal chamfer held along the convex edge `e`, where a slanted plane cuts a boss
/// or a round (tangency-labs/solidcraft#40839). A chamfer of `d` along both faces has the ball of
/// radius `d tan(w / 2)` for the wedge `w` between them, which is widest where the wall's outward
/// normal leans with the plane's: there the ball touches the wall along a ruling, `d` from the
/// edge, and is as wide as the wall at the distance given. Past it no ball fits the wall there and
/// the chamfer's line on the wall turns back. `None` where the edge does not reach that place, for
/// a hole's wall, and for a plane square to the axis or along it, whose wedge is one all along.
///
/// # Errors
/// The kernel's errors reading the edge and its faces.
pub fn equal_chamfer_room(k: &Kernel, b: &mut Brep, e: EdgeId) -> Result<Option<EqualRoom>> {
    let faces = edge::faces(b, e, None)?;
    let &[f0, f1] = faces.as_slice() else {
        return Ok(None);
    };
    let (Some(s0), Some(s1)) = (side(k, b, f0)?, side(k, b, f1)?) else {
        return Ok(None);
    };
    let ((Side::Plane(_, normal), Side::Wall(origin, axis, radius, false))
    | (Side::Wall(origin, axis, radius, false), Side::Plane(_, normal))) = (s0, s1)
    else {
        return Ok(None);
    };
    let up = axis.dot(normal);
    let lean = normal - axis * up;
    if !(up.abs() > SAME_DIRECTION && lean.length() > SAME_DIRECTION && radius > 0.0) {
        return Ok(None);
    }
    let widest = Ruling {
        origin,
        axis,
        towards: lean.unitize()? * radius,
    };
    if !widest.reached(k, b, e)? || is_concave_edge(k, b, e)? {
        return Ok(None);
    }
    Ok(Some(EqualRoom {
        distance: room_scale(radius, up.abs(), [1.0, 1.0]),
        radius,
    }))
}

/// A ruling of a cylinder: the axis, and the way out from it to the ruling.
struct Ruling {
    origin: Point3,
    axis: Vec3,
    towards: Vec3,
}

impl Ruling {
    /// Whether edge `e` of `b`, on the cylinder, meets the ruling: ends on it to within the
    /// edge's tolerance, or crosses it.
    ///
    /// # Errors
    /// The kernel's errors evaluating the edge.
    fn reached(&self, k: &Kernel, b: &Brep, e: EdgeId) -> Result<bool> {
        let Some(curve) = edge::evaluation_curve(b, e)? else {
            return Ok(false);
        };
        let interval = b.edge(e)?.interval;
        let near = edge::tolerance(b, e)?.max(b.tolerance());
        let mut before: Option<f64> = None;
        for i in 0..=16 {
            let from =
                curve.evaluate_point(k, interval.evaluate(f64::from(i) / 16.0))? - self.origin;
            let across = from - self.axis * from.dot(self.axis);
            if across.distance(self.towards) <= near {
                return Ok(true);
            }
            // which side of the ruling, on its half of the cylinder
            let turned = self.towards.cross(across).dot(self.axis);
            let here = (across.dot(self.towards) > 0.0).then_some(turned);
            if before.zip(here).is_some_and(|(a, b)| a * b < 0.0) {
                return Ok(true);
            }
            before = here;
        }
        Ok(false)
    }
}

impl RimRound {
    /// Which of the rim's surfaces face `f` of `b` lies on, and whether its material is on the
    /// rim's side of it.
    ///
    /// # Errors
    /// The kernel's errors reading the face.
    pub fn on(&self, k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<(On, bool)>> {
        Ok(match side(k, b, f)? {
            Some(Side::Plane(on, normal))
                if normal.cross(self.normal).length() <= SAME_DIRECTION
                    && (on - self.centre).dot(self.normal).abs() <= self.zone =>
            {
                Some((On::Plane, normal.dot(self.normal) > 0.0))
            }
            Some(Side::Wall(origin, axis, radius, hole))
                if axis.cross(self.axis).length() <= SAME_DIRECTION
                    && (origin - self.centre).cross(self.axis).length() <= self.zone
                    && (radius - self.radius).abs() <= self.zone =>
            {
                Some((On::Wall, hole == self.hole))
            }
            _ => None,
        })
    }

    /// Whether edge `e` of `b` is a piece of the rim: between a face on its plane and one on its
    /// wall, the material of both on its side.
    ///
    /// # Errors
    /// The kernel's errors reading the edge's faces.
    pub fn holds(&self, k: &Kernel, b: &Brep, e: EdgeId) -> Result<bool> {
        let faces = edge::faces(b, e, None)?;
        let &[f0, f1] = faces.as_slice() else {
            return Ok(false);
        };
        Ok(matches!(
            (self.on(k, b, f0)?, self.on(k, b, f1)?),
            (Some((On::Plane, true)), Some((On::Wall, true)))
                | (Some((On::Wall, true)), Some((On::Plane, true)))
        ))
    }

    /// The rim's edges on `b`, a ring of it: each by its index in the edge list, with its flat
    /// face's index in the face list.
    ///
    /// # Errors
    /// The kernel's errors reading the edges' faces.
    pub fn edges_on(&self, k: &Kernel, b: &Brep) -> Result<Vec<(usize, usize)>> {
        let mut rim = Vec::new();
        for (i, &e) in b.edge_list().iter().enumerate() {
            if !self.holds(k, b, e)? {
                continue;
            }
            for f in edge::faces(b, e, None)? {
                if matches!(self.on(k, b, f)?, Some((On::Plane, _))) {
                    let at = b.face_list().iter().position(|&g| g == f);
                    rim.extend(at.map(|at| (i, at)));
                }
            }
        }
        Ok(rim)
    }

    /// How many faces of `b` lie on the rim's plane or wall with the material on the other side:
    /// a cut that runs in under material that stands past the rim's end leaves one more.
    ///
    /// # Errors
    /// The kernel's errors reading the faces.
    pub fn turned_over(&self, k: &Kernel, b: &Brep) -> Result<usize> {
        let mut n = 0;
        for &f in b.face_list() {
            n += usize::from(matches!(self.on(k, b, f)?, Some((_, false))));
        }
        Ok(n)
    }

    /// The direction out from the axis opposite the middle of the edges `picked`; `None` for a
    /// rim picked all round.
    ///
    /// # Errors
    /// The kernel's errors evaluating the edges.
    fn bare(&self, k: &Kernel, b: &Brep, picked: &[EdgeId]) -> Result<Option<Vec3>> {
        let mut sum = Vec3::ZERO;
        for &e in picked {
            let Some(curve) = edge::evaluation_curve(b, e)? else {
                return Ok(None);
            };
            let interval = b.edge(e)?.interval;
            // each step weighed by its length, so a rim in uneven pieces has the same middle
            let mut last: Option<Vec3> = None;
            for i in 0..=16 {
                let p = curve.evaluate_point(k, interval.evaluate(f64::from(i) / 16.0))?;
                let from = p - self.centre;
                let across = from - self.axis * from.dot(self.axis);
                if let Some(q) = last {
                    sum += (across + q) * across.distance(q);
                }
                last = Some(across);
            }
        }
        let away = sum * -1.0;
        // (against the size the sum of a half rim has, the radius squared)
        if away.length() > 1e-6 * self.radius * self.radius {
            Ok(away.unitize().ok())
        } else {
            Ok(None)
        }
    }

    /// Whether the kernel holds the distances `on_plane` along the plane and `on_wall` along the
    /// wall all round the rim. Two that differ have no ball touching both their feet where the
    /// cosine of the angle between the faces reaches the smaller over the larger (#31223), and
    /// the chamfer is then made with one offset, right at one place only. Round the rim that
    /// cosine goes as far as the sine of the angle between the wall's axis and the plane's normal.
    #[must_use]
    pub fn held_all_round(&self, [on_plane, on_wall]: [f64; 2]) -> bool {
        let up = self.axis.dot(self.normal);
        let sharpest = det::sqrt((1.0 - up * up).max(0.0));
        on_plane == on_wall || on_plane.min(on_wall) > sharpest * on_plane.max(on_wall)
    }

    /// The share of a boss's room ([`RimRound::has_room`]) a chamfer is made in. Next under all of
    /// it the chamfer's line on the wall turns ever tighter and takes ever longer to follow, from
    /// 2 to 4 seconds at 0.95 to over a minute at 0.998, for a chamfer that is then refused.
    const ROOM: f64 = 0.95;

    /// Whether the wall has room for the distances `on_plane` along the plane and `on_wall` along
    /// it all round the rim. The point the chamfer is measured from, square to the plane above one
    /// of its lines and to the wall above the other, lies `(p - w cos t) / sin t` from the wall for
    /// the distances p and w and the angle t between the faces. In a boss it may not come to the
    /// axis. That is deepest where t is widest, a right angle and the plane's slope. Round a hole
    /// it lies outside the wall, which bounds nothing.
    #[must_use]
    pub fn has_room(&self, [on_plane, on_wall]: [f64; 2]) -> bool {
        let up = self.axis.dot(self.normal);
        let sharpest = det::sqrt((1.0 - up * up).max(0.0));
        self.hole || on_plane + on_wall * sharpest < Self::ROOM * self.radius * up
    }

    /// The share of a boss's room in which a chamfer that ends on the rim's ends may still be
    /// built, where one that goes round is not ([`RimRound::ROOM`]).
    const ENDED_ROOM: f64 = 0.995;

    /// What the distances `on_plane` and `on_wall` are both multiplied by for the largest chamfer
    /// in a boss's room ([`RimRound::has_room`]): of one that ends on the rim's ends, and of one
    /// that goes round. `None` for a hole's rim.
    #[must_use]
    pub fn widest_scales(&self, [on_plane, on_wall]: [f64; 2]) -> Option<[f64; 2]> {
        let all = room_scale(self.radius, self.axis.dot(self.normal), [on_plane, on_wall]);
        (!self.hole).then_some([Self::ENDED_ROOM * all, Self::ROOM * all])
    }

    /// The ring to chamfer the whole rim on by `on_plane` along the plane and `on_wall` along the
    /// wall: the material beside the rim, with room for the chamfer and as much again, so the
    /// ring's own ends are clear of it. `None` where the seam's direction is the plane's normal.
    #[must_use]
    pub fn ring(&self, [on_plane, on_wall]: [f64; 2]) -> Option<Ring> {
        let reach = 2.0 * on_plane.max(on_wall);
        let up = self.axis.dot(self.normal);
        let slope = det::sqrt((1.0 - up * up).max(0.0)) / up;
        let out = self.radius + reach;
        let (inner, outer) = if self.hole {
            (self.radius, out)
        } else {
            (0.0, self.radius)
        };
        let half = out * slope + 2.0 * reach;
        let at = |rho: f64, h: f64| self.centre + self.seam * rho + self.axis * h;
        let z = self.normal;
        let x = (self.seam - z * self.seam.dot(z)).unitize().ok()?;
        let y = z.cross(x);
        let far = 2.0 * (out + half);
        let o = self.centre - (x + y) * far;
        Some(Ring {
            section: [
                at(inner, -half),
                at(outer, -half),
                at(outer, half),
                at(inner, half),
            ],
            above: [2.0 * far, 2.0 * far, far],
            frame: [
                [x.x, x.y, x.z, 0.0],
                [y.x, y.y, y.z, 0.0],
                [z.x, z.y, z.z, 0.0],
                [o.x, o.y, o.z, 1.0],
            ],
        })
    }
}
