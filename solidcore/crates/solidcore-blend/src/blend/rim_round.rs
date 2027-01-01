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

use std::collections::BTreeMap;

use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::query::api_queries::edge_closest_point;
use crate::query::brep::evaluate_surface_normal;
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::topology::face::p2::{outer_faceuse, surface};
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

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
    /// The picked piece of a boss's rim that reaches the place where the angle between the plane
    /// and the wall is widest. That place bounds the whole rim's chamfer ([`RimRound::room`]); one
    /// of pieces that stop short of it can be larger. `None` for a hole's rim, which has no bound.
    pub blunt: Option<EdgeId>,
    /// The ends of a short, unpicked arc on the same rim, in positive order about the axis.
    unpicked: Option<[Point3; 2]>,
}

/// How much of a boss's room a chamfer all round its rim takes ([`RimRound::room`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Room {
    /// Less than 0.95 of it. So does any chamfer of a hole's rim, whose wall bounds none.
    Clear,
    /// The last of it: the chamfer fits, but may take long to follow or not be followed at all.
    Last,
    /// More than there is: the chamfer folds over itself.
    Folds,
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

/// A box with its lower face on a section through the rim, reaching into the unpicked side.
pub struct RimEndCut {
    /// Dimensions measured from the corner of the box.
    pub size: [f64; 3],
    /// The box's frame, a row-vector matrix with axes across, along the cylinder axis, and into
    /// the cut, followed by its corner.
    pub frame: [[f64; 4]; 4],
}

/// The ends of an open rim run. A seam between pieces has incidence two in the run.
fn run_ends(k: &Kernel, b: &Brep, edges: &[EdgeId]) -> Result<Option<[VertexId; 2]>> {
    let mut neighbours = BTreeMap::<VertexId, Vec<VertexId>>::new();
    for &e in edges {
        k.check_cancelled("blend::rim_round::run_ends")?;
        let ends = edge::vertices(b, e, None)?;
        let [Some(a), Some(z)] = ends.as_slice() else {
            return Ok(None);
        };
        neighbours.entry(*a).or_default().push(*z);
        neighbours.entry(*z).or_default().push(*a);
    }
    if neighbours.values().any(|next| next.len() > 2) {
        return Ok(None);
    }
    let ends: Vec<_> = neighbours
        .iter()
        .filter_map(|(&v, next)| (next.len() == 1).then_some(v))
        .collect();
    let &[first, last] = ends.as_slice() else {
        return Ok(None);
    };
    // Two ends alone would also allow a disconnected closed run.
    let mut previous = None;
    let mut at = first;
    for _ in 1..neighbours.len() {
        k.check_cancelled("blend::rim_round::run_ends")?;
        let Some(next) = neighbours
            .get(&at)
            .and_then(|vertices| vertices.iter().copied().find(|&v| Some(v) != previous))
        else {
            return Ok(None);
        };
        previous = Some(at);
        at = next;
    }
    Ok((at == last).then_some([first, last]))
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
/// two, or where they go all round it. When two axial slices split a boss's rim, the short
/// unpicked arc can be reserved by two sections of the chamfer through its ends.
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
        blunt: None,
        unpicked: None,
    };
    let mut unpicked = Vec::new();
    for e in b.edge_list().to_vec() {
        let held = rim.holds(k, b, e)?;
        let selected = picked.contains(&e);
        if (selected && !held) || (held && is_concave_edge(k, b, e)?) {
            return Ok(None);
        }
        if held && !selected {
            unpicked.push(e);
        }
    }
    if !unpicked.is_empty() {
        let Some(ends) = rim.unpicked_run(k, b, picked, &unpicked)? else {
            return Ok(None);
        };
        rim.unpicked = Some(ends);
    }
    let Some(seam) = rim.bare(k, b, picked)? else {
        return Ok(None);
    };
    rim.seam = seam;
    if !hole {
        rim.blunt = rim.bluntest(k, b, picked)?;
    }
    Ok(Some(rim))
}

impl RimRound {
    /// Two planar slices along a boss's axis, each meeting one end of both runs.
    /// The unpicked run is an open arc of less than a half turn in the axial projection.
    fn unpicked_run(
        &self,
        k: &Kernel,
        b: &Brep,
        picked: &[EdgeId],
        unpicked: &[EdgeId],
    ) -> Result<Option<[Point3; 2]>> {
        if self.hole || self.axis.cross(self.normal).length() <= SAME_DIRECTION {
            return Ok(None);
        }
        let (Some(a), Some(z)) = (run_ends(k, b, picked)?, run_ends(k, b, unpicked)?) else {
            return Ok(None);
        };
        let mut cuts = Vec::new();
        for v in a.into_iter().chain(z) {
            k.check_cancelled("blend::rim_round::unpicked_run")?;
            let mut cut = None;
            for f in vertex::faces(b, v)? {
                let Some(Side::Plane(_, normal)) = side(k, b, f)? else {
                    continue;
                };
                if normal.dot(self.axis).abs() <= SAME_DIRECTION && cut.replace(f).is_some() {
                    return Ok(None);
                }
            }
            let Some(cut) = cut else { return Ok(None) };
            cuts.push(cut);
        }
        let [fa, fb, fc, fd] = cuts.as_slice() else {
            return Ok(None);
        };
        if fa == fb || ![(*fc, *fd), (*fd, *fc)].contains(&(*fa, *fb)) {
            return Ok(None);
        }
        self.short_arc(k, b, unpicked, z)
    }

    /// Order the endpoints in the positive direction of the short arc on the circular
    /// projection. An interior point distinguishes it from the complementary long arc.
    fn short_arc(
        &self,
        k: &Kernel,
        b: &Brep,
        edges: &[EdgeId],
        [start, end]: [VertexId; 2],
    ) -> Result<Option<[Point3; 2]>> {
        let mut a = vertex::point(b, start)?;
        let mut z = vertex::point(b, end)?;
        let turn = |a: Point3, z: Point3| self.axis.dot((a - self.centre).cross(z - self.centre));
        if turn(a, z) < 0.0 {
            std::mem::swap(&mut a, &mut z);
        }
        let Some(&first) = edges.first() else {
            return Ok(None);
        };
        let Some(curve) = edge::evaluation_curve(b, first)? else {
            return Ok(None);
        };
        let inside = curve.evaluate_point(k, edge::interval(b, first)?.evaluate(0.5))?;
        let tolerance = self.radius * self.zone;
        Ok((turn(a, inside) > tolerance && turn(inside, z) > tolerance).then_some([a, z]))
    }

    /// Whether this continuation must leave an unpicked arc sharp.
    #[must_use]
    pub fn has_unpicked(&self) -> bool {
        self.unpicked.is_some()
    }

    /// The part of the uncut ring to reserve is between two sections. Each section contains
    /// the vertical through an unpicked end and the chord of the ball tangent to the wall and
    /// the slanted plane there. The direction of that chord is the difference of the normals.
    /// The boolean says whether the sections enclose a reflex sector about their common axis.
    #[must_use]
    pub fn unpicked_cuts(&self, distance: f64) -> Option<([RimEndCut; 2], bool)> {
        let [start, end] = self.unpicked?;
        let up = self.axis.dot(self.normal);
        let lean = self.normal - self.axis * up;
        let chord = |p: Point3| {
            let radial = p - self.centre;
            (radial - self.axis * radial.dot(self.axis)) / self.radius - lean
        };
        let a = chord(start).unitize().ok()?;
        let z = chord(end).unitize().ok()?;
        // All projected chords point towards centre + radius * lean, inside the circle. Their
        // directions turn once round in the same sense as the rim. A short arc about the cylinder
        // axis can still turn through more than half a turn about that inner point.
        let turn = self.axis.dot(a.cross(z));
        if turn.abs() <= SAME_DIRECTION {
            return None;
        }
        // A cylinder diameter bounds the horizontal reach. The slanted plane changes height by
        // at most diameter * tan(lean angle). The band adds at most distance / up below it.
        let diameter = 2.0 * self.radius;
        let span = diameter.max((diameter * lean.length() + distance) / up) + self.zone;
        let cut = |p: Point3, x: Vec3| {
            let y = self.axis * -1.0;
            let normal = x.cross(y);
            let origin = p - (x + y) * span;
            RimEndCut {
                size: [2.0 * span, 2.0 * span, span],
                frame: [
                    [x.x, x.y, x.z, 0.0],
                    [y.x, y.y, y.z, 0.0],
                    [normal.x, normal.y, normal.z, 0.0],
                    [origin.x, origin.y, origin.z, 1.0],
                ],
            }
        };
        Some(([cut(start, a), cut(end, z * -1.0)], turn < 0.0))
    }

    /// Check that the only rim left is the same open, unpicked arc with the two original ends.
    ///
    /// # Errors
    /// The kernel's errors reading the remaining rim and its ends.
    pub fn kept_unpicked(&self, k: &Kernel, b: &Brep) -> Result<bool> {
        let Some([start, end]) = self.unpicked else {
            return Ok(true);
        };
        let mut left = Vec::new();
        for &edge in b.edge_list() {
            k.check_cancelled("blend::rim_round::kept_unpicked")?;
            if self.holds(k, b, edge)? {
                left.push(edge);
            }
        }
        let Some(ends) = run_ends(k, b, &left)? else {
            return Ok(false);
        };
        let Some([a, z]) = self.short_arc(k, b, &left, ends)? else {
            return Ok(false);
        };
        Ok(a.distance(start) <= self.zone && z.distance(end) <= self.zone)
    }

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

    /// Which of the edges `picked`, pieces of a boss's rim, comes to its point where the angle
    /// between the plane and the wall is widest: the one the plane's normal leans towards from
    /// the axis. The first does where the plane is square to the axis, one angle all round.
    ///
    /// # Errors
    /// The kernel's errors reading the edges and dropping the point on them, and a cancel.
    fn bluntest(&self, k: &Kernel, b: &Brep, picked: &[EdgeId]) -> Result<Option<EdgeId>> {
        let up = self.axis.dot(self.normal);
        let lean = self.normal - self.axis * up;
        let slope = lean.length();
        if slope <= SAME_DIRECTION {
            return Ok(picked.first().copied());
        }
        let bluntest = self.centre + (lean.unitize()? - self.axis * (slope / up)) * self.radius;
        for &e in picked {
            k.check_cancelled("blend::rim_round::bluntest")?;
            let near = edge::tolerance(b, e)?.max(self.zone);
            if edge_closest_point(k, b, e, bluntest)?.closest.distance <= near {
                return Ok(Some(e));
            }
        }
        Ok(None)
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

    /// The share of a boss's room ([`RimRound::room`]) that the largest chamfer a refusal names, or
    /// a search for the largest tries, takes. Next under all of it the chamfer's line on the plane
    /// turns ever tighter and takes ever longer to follow. A chamfer asked for there is made all
    /// the same; none is offered.
    const ROOM: f64 = 0.95;

    /// The room the wall has for the distances `on_plane` along the plane and `on_wall` along it
    /// all round the rim. The point the chamfer is measured from, square to the plane above one
    /// of its lines and to the wall above the other, lies `(p - w cos t) / sin t` from the wall for
    /// the distances p and w and the angle t between the faces. In a boss it may not come to the
    /// axis. That is deepest where t is widest, a right angle and the plane's slope. Round a hole
    /// it lies outside the wall, which bounds nothing.
    #[must_use]
    pub fn room(&self, [on_plane, on_wall]: [f64; 2]) -> Room {
        let up = self.axis.dot(self.normal);
        // (the sine itself: one less the cosine squared loses a slight lean)
        let sharpest = self.axis.cross(self.normal).length();
        let (takes, all) = (on_plane + on_wall * sharpest, self.radius * up);
        if self.hole || takes < Self::ROOM * all {
            Room::Clear
        } else if takes < all {
            Room::Last
        } else {
            Room::Folds
        }
    }

    /// The share of a boss's room in which a chamfer that ends on the rim's ends may still be
    /// built, where one that goes round is not ([`RimRound::ROOM`]).
    const ENDED_ROOM: f64 = 0.995;

    /// What the distances `on_plane` and `on_wall` are both multiplied by for the largest chamfer
    /// in a boss's room ([`RimRound::room`]): of one that ends on the rim's ends, and of one
    /// that goes round. `None` for a hole's rim.
    #[must_use]
    pub fn widest_scales(&self, [on_plane, on_wall]: [f64; 2]) -> Option<[f64; 2]> {
        let up = self.axis.dot(self.normal);
        let sharpest = det::sqrt((1.0 - up * up).max(0.0));
        let all = self.radius * up / (on_plane + on_wall * sharpest);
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
