//! The plan of a chamfer on the rim where a cylindrical bore meets a ball: either running down
//! the bore's whole length (brep-bench `chamfer/bored-ball-rim-chamfered-through-its-bore`), or
//! stopping partway along the bore where no offsets from the two faces hold the requested
//! chamfer (`solidcraft#42464`).
//!
//! Not upstream (solidcore's). The blend executives build a chamfer between its faces' offsets
//! and need room on each face past the chamfer's line. When the chamfer takes the bore whole,
//! the bore leaves no room past its far rim; when a partial-bore chamfer passes through the
//! region around the ball's equator where the two faces' normals meet past the ball's centre,
//! become parallel, or put a straight-section setback behind the edge, no offsets hold it
//! either. This plan lays the cone's section out for an application that cuts it, as
//! [`crate::blend::rim_cone`] does for a threaded rim's.
//!
//! It applies to picked edges that are one whole loop of a cylindrical face with two loops (a
//! bore: the material outside it), each edge between that cylinder and one sphere centred on
//! the cylinder's axis; both loops are circles about the axis. The chamfer's size along the
//! cylinder is either the axial distance between the two loops (within the part's zone
//! tolerance, taking the bore whole) or strictly shorter (leaving the rest of the bore below
//! the chamfer's foot), and its size on the ball is the straight line from the rim to its foot,
//! a chord of the ball's meridian (as every chamfer on a curved face measures it,
//! `chamfer_section`), away from the bore.
//!
//! The section, in the half plane of the axis `(ρ, h)` (`h` along the axis from the ball's
//! centre, the picked rim at the larger `h`), is the region inside the line from the bore's
//! chamfer foot through the ball's foot: from the axis at the bore foot's height out to that
//! foot (strictly inside the empty bore), along the line past the ball to 1.2 times its radius,
//! round the ball at that distance to the axis. What the cut takes off the part is its material
//! within that section; [`BoreCone::takes_only_the_chamfer`] holds it to the chamfer's own
//! volume ([`BoreCone::chamfer_volume`], in closed form) and [`BoreCone::bounds_the_chamfer`]
//! every face of it to the bore, the ball or the chamfer face, so a part with any other
//! material there gets no cut.
//!
//! Deviations: none. No recursion.

use crate::blend::chamfer_section;
use crate::blend::chamfer_side::outward;
use crate::error::Result;
use crate::geom::tol::{brep_zone_tol_3d, SmallTopoType};
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3, PI};
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::surface::procedural_blend::chamfer::ChamferSize;
use crate::surface::surface::SurfaceKind;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::p4 as face4;
use crate::topology::{edge, loopuse, Brep, EdgeId, FaceId};

/// The most two unit directions (the axes) may differ by for the plan to take them as one.
const SAME_AXIS: f64 = 1e-9;

/// How far the section reaches past the ball, as a share of its radius.
const PAST_BALL: f64 = 1.2;

/// The most the part's material within the section may differ from the chamfer's volume by, as
/// a share of it: the volume's own accuracy.
pub const VOLUME_SLACK: f64 = 1e-6;

/// Which size of the chamfer goes on which face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BoreSizes {
    /// One distance on both faces.
    Equal(f64),
    /// The first distance along the face `first`, the second on the other.
    Sides {
        /// The face the first distance is along.
        first: FaceId,
        /// The first distance.
        distance: f64,
        /// The second distance.
        second: f64,
    },
    /// The distance along the face `first`, the chamfer's line at `angle` (radians) to that
    /// face's tangent at its foot.
    Angle {
        /// The face the distance is along.
        first: FaceId,
        /// The distance along `first`.
        distance: f64,
        /// The angle from `first`'s tangent at its foot, in radians.
        angle: f64,
    },
}

/// The cone of a chamfer on a bore's rim in a ball, in the half plane of the bore's axis.
#[derive(Clone, Debug)]
pub struct BoreCone {
    /// The ball's centre.
    pub centre: Point3,
    /// The axis: from the far rim towards the picked one.
    pub axis: Vec3,
    /// A unit direction square to the axis.
    pub radial: Vec3,
    /// The ball's radius.
    pub ball: f64,
    /// The bore's radius.
    pub bore: f64,
    /// The picked rim's height up the axis from the ball's centre.
    pub top: f64,
    /// The chamfer's foot height along the bore (`top - on_bore`; the far rim when
    /// [`Self::whole_bore`] holds).
    pub bottom: f64,
    /// The chamfer's foot on the ball, `(ρ, h)`.
    pub foot: [f64; 2],
    /// The section `(ρ, h)`, a closed polygon from the axis at the bore foot's height.
    pub section: Vec<[f64; 2]>,
    /// The part's zone tolerance.
    pub zone: f64,
    /// Whether the chamfer's exact meridian section has offsets from the two faces that hold it.
    pub held: bool,
    /// Whether the chamfer runs down the bore's entire length to its far rim.
    pub whole_bore: bool,
}

impl BoreCone {
    /// The point `(ρ, h)` of the section's half plane.
    #[must_use]
    pub fn at(&self, [rho, h]: [f64; 2]) -> Point3 {
        self.centre + self.radial * rho + self.axis * h
    }

    /// The volume the chamfer takes off: the region between the bore from its far rim up to the
    /// picked one, the ball's meridian from there down to the foot and the line from the foot
    /// back to the far rim, turned about the axis. By Green's theorem, `V = |∮ π ρ² dh|` round it:
    /// `π r² (top - bottom)` up the bore, `π R³ [S(ψ)]` along the meridian from the rim's angle to
    /// the foot's (`S(ψ) = sin ψ - sin³ ψ / 3`, `ρ = R cos ψ`, `h = R sin ψ`), and
    /// `π (bottom - h_F) (ρ_F² + ρ_F r + r²) / 3` along the line from the foot to the far rim.
    #[must_use]
    pub fn chamfer_volume(&self) -> f64 {
        chamfer_volume(self.ball, self.bore, self.top, self.bottom, self.foot)
    }

    /// Whether `taken`, the part's material within the section, is the chamfer's volume to
    /// [`VOLUME_SLACK`].
    #[must_use]
    pub fn takes_only_the_chamfer(&self, taken: f64) -> bool {
        let want = self.chamfer_volume();
        want > 0.0 && (taken - want).abs() <= VOLUME_SLACK * want
    }

    /// Whether face `f` of `b` bounds the region the chamfer takes off: it lies on the bore's
    /// cylinder, the ball's sphere or the chamfer's cone ([`Self::is_cone_face`]).
    ///
    /// # Errors
    /// The kernel's errors reading the face.
    pub fn bounds_the_chamfer(&self, b: &Brep, f: FaceId) -> Result<bool> {
        if self.is_cone_face(b, f)? {
            return Ok(true);
        }
        let Some(surface) = crate::topology::face::p2::surface(b, f)? else {
            return Ok(false);
        };
        Ok(match AnalyticSupport::of(surface).map(|a| a.implicit()) {
            Some(Implicit::Sphere { centre, radius }) => {
                (centre - self.centre).length() <= self.zone
                    && (radius - self.ball).abs() <= self.zone
            }
            Some(Implicit::Cone {
                origin,
                axis,
                radius,
                tan_angle,
            }) => {
                tan_angle == 0.0
                    && axis.cross(self.axis).length() <= SAME_AXIS
                    && (origin - self.centre).cross(self.axis).length() <= self.zone
                    && (radius.abs() - self.bore).abs() <= self.zone
            }
            _ => false,
        })
    }

    /// Whether face `f` of `b` lies on the chamfer's face: a cone about the axis with the
    /// bore's radius at the bore foot's height and the ball foot's at the ball foot's, or a
    /// plane square to the axis at that height when the two feet lie at the same height.
    ///
    /// # Errors
    /// The kernel's errors reading the face.
    pub fn is_cone_face(&self, b: &Brep, f: FaceId) -> Result<bool> {
        let Some(surface) = crate::topology::face::p2::surface(b, f)? else {
            return Ok(false);
        };
        if (self.foot[1] - self.bottom).abs() <= self.zone {
            if let Some(Implicit::Plane { origin, normal }) =
                AnalyticSupport::of(surface).map(|a| a.implicit())
            {
                return Ok(normal.cross(self.axis).length() <= SAME_AXIS
                    && ((origin - self.centre).dot(self.axis) - self.bottom).abs() <= self.zone);
            }
        }
        let SurfaceKind::Cone(c) = surface.kind() else {
            return Ok(false);
        };
        if c.is_cylinder() {
            return Ok(false);
        }
        let canonical = c.canonical();
        let (o, z) = (canonical.origin.origin(), canonical.origin.z_axis());
        if z.cross(self.axis).length() > SAME_AXIS
            || (o - self.centre).cross(self.axis).length() > self.zone
        {
            return Ok(false);
        }
        let at_rim = (self.at([self.bore, self.bottom]) - o).dot(z);
        let at_foot = (self.at(self.foot) - o).dot(z);
        Ok((c.radius(at_rim).abs() - self.bore).abs() <= self.zone
            && (c.radius(at_foot).abs() - self.foot[0]).abs() <= self.zone)
    }

    /// The faces of `b` on the chamfer's cone, by index in its face list: the face the cut made.
    ///
    /// # Errors
    /// The kernel's errors reading the faces.
    pub fn cone_faces(&self, b: &Brep) -> Result<Vec<usize>> {
        let mut made = Vec::new();
        for (i, &f) in b.face_list().iter().enumerate() {
            if self.is_cone_face(b, f)? {
                made.push(i);
            }
        }
        Ok(made)
    }
}

/// [`BoreCone::chamfer_volume`] of a ball of radius `ball` about the origin, a bore of radius
/// `bore` from height `bottom` up to `top` and the foot `foot`.
fn chamfer_volume(ball: f64, bore: f64, top: f64, bottom: f64, foot: [f64; 2]) -> f64 {
    let s = |psi: f64| {
        let x = det::sin(psi);
        x - x * x * x / 3.0
    };
    let rim = det::atan2(top, bore);
    let at_foot = det::atan2(foot[1], foot[0]);
    let up_the_bore = bore * bore * (top - bottom);
    let meridian = ball * ball * ball * (s(at_foot) - s(rim));
    let line = (bottom - foot[1]) * (foot[0] * foot[0] + foot[0] * bore + bore * bore) / 3.0;
    (PI * (up_the_bore + meridian + line)).abs()
}

/// The point at distance `r` from the origin along the ray from `from` through `to`, past `to`.
fn ray_out(r: f64, from: [f64; 2], to: [f64; 2]) -> Option<[f64; 2]> {
    let d = [to[0] - from[0], to[1] - from[1]];
    // |from + t d|^2 = r^2
    let a = d[0] * d[0] + d[1] * d[1];
    let b = from[0] * d[0] + from[1] * d[1];
    let c = from[0] * from[0] + from[1] * from[1] - r * r;
    let disc = b * b - a * c;
    if !(a > 0.0 && disc > 0.0) {
        return None;
    }
    let t = (-b + det::sqrt(disc)) / a;
    (t > 1.0 && t.is_finite()).then_some([from[0] + t * d[0], from[1] + t * d[1]])
}

/// The section of [`BoreCone::section`]: from the axis at the far rim's height out to the far
/// rim, along the chamfer's line to 1.2 radii from the ball's centre, round the ball at that
/// distance in steps of at most 45° to the axis.
fn section_of(ball: f64, bore: f64, bottom: f64, foot: [f64; 2]) -> Option<Vec<[f64; 2]>> {
    let far = PAST_BALL * ball;
    let start = ray_out(far, [bore, bottom], foot)?;
    let from = det::atan2(start[1], start[0]);
    let to = 0.5 * PI;
    if !(to > from && from.is_finite()) {
        return None;
    }
    let steps = ((to - from) / (0.25 * PI)).ceil().max(1.0);
    let n = steps as usize;
    let mut section = if (foot[1] - bottom).abs() <= 1e-12 * ball {
        vec![[0.0, bottom], start]
    } else {
        vec![[0.0, bottom], [bore, bottom], start]
    };
    for i in 1..n {
        let (s, c) = det::sin_cos(from + (to - from) * (i as f64) / steps);
        section.push([far * c, far * s]);
    }
    section.push([0.0, far]);
    Some(section)
}

/// The faces of edge `e`'s edge uses.
fn faces_of(b: &Brep, e: EdgeId) -> Result<Vec<FaceId>> {
    let mut faces = Vec::new();
    for u in b.edge(e)?.edgeuses.clone() {
        let face = match eu1::faceuse(b, u)? {
            Some(fu) => b.faceuse(fu)?.face,
            None => None,
        };
        if let Some(f) = face {
            if !faces.contains(&f) {
                faces.push(f);
            }
        }
    }
    Ok(faces)
}

/// The edges of each loop of face `f`; `None` where a loop holds an edge use with no edge.
fn loops_of(b: &Brep, f: FaceId) -> Result<Option<Vec<Vec<EdgeId>>>> {
    let mut loops = Vec::new();
    for lu in face4::upward_loopuses(b, f, false, None)? {
        let mut edges = Vec::new();
        for e in loopuse::edges(b, lu, None)? {
            match e {
                Some(e) => edges.push(e),
                None => return Ok(None),
            }
        }
        loops.push(edges);
    }
    Ok(Some(loops))
}

/// The heights up `axis` from `centre` and the distances from the axis of points along each of
/// `edges`: `Some((h, ρ))` where every one is the same to `zone`.
fn circle_of(
    k: &Kernel,
    b: &Brep,
    edges: &[EdgeId],
    centre: Point3,
    axis: Vec3,
    zone: f64,
) -> Result<Option<(f64, f64, Vec3)>> {
    let mut seen: Option<(f64, f64)> = None;
    let mut radial = None;
    for &e in edges {
        let Some(curve) = edge::evaluation_curve(b, e)? else {
            return Ok(None);
        };
        let interval = b.edge(e)?.interval;
        for i in 0..=4 {
            let p = curve.evaluate_point(k, interval.evaluate(f64::from(i) / 4.0))?;
            let v = p - centre;
            let h = v.dot(axis);
            let across = v - axis * h;
            let rho = across.length();
            match seen {
                Some((h0, r0)) if (h - h0).abs() > zone || (rho - r0).abs() > zone => {
                    return Ok(None);
                }
                Some(_) => {}
                None => seen = Some((h, rho)),
            }
            if radial.is_none() {
                radial = across.unitize().ok();
            }
        }
    }
    Ok(match (seen, radial) {
        (Some((h, rho)), Some(r)) => Some((h, rho, r)),
        _ => None,
    })
}

/// Whether the first of `edges` lies between a cylinder and a sphere: a read of the faces'
/// kinds alone, so a caller can ask it of every chamfer before [`plan`].
///
/// # Errors
/// The kernel's errors from the topology walk.
pub fn between_a_bore_and_a_ball(b: &Brep, edges: &[EdgeId]) -> Result<bool> {
    let Some(&first) = edges.first() else {
        return Ok(false);
    };
    let faces = faces_of(b, first)?;
    let [f0, f1] = faces.as_slice() else {
        return Ok(false);
    };
    let kind = |f: FaceId| -> Result<(bool, bool)> {
        Ok(
            match crate::topology::face::p2::surface(b, f)?
                .and_then(AnalyticSupport::of)
                .map(|a| a.implicit())
            {
                Some(Implicit::Cone { tan_angle, .. }) => (tan_angle == 0.0, false),
                Some(Implicit::Sphere { .. }) => (false, true),
                _ => (false, false),
            },
        )
    };
    let ((c0, s0), (c1, s1)) = (kind(*f0)?, kind(*f1)?);
    Ok((c0 && s1) || (s0 && c1))
}

/// About where the largest equal chamfer lies of a rim between a ball of radius `ball` and a bore
/// of radius `bore` whose axis runs `off` from the ball's centre (solidcraft#38239); `None` where the
/// bore is not wholly inside the ball's outline, and so has no rim round it.
///
/// Where the bore runs nearest to the outline, `off + bore` from the centre, the rim is sharpest: with
/// `q = (off + bore) / ball`, its faces meet there at the angle `w` whose cosine is `q`. A chamfer of
/// `d` along both faces from it has the ball of radius `r = d tan(w / 2)` touching them at its feet,
/// whose centre lies `r` inside the ball's face and `r` outside the bore's. The two offsets part where
/// `off + bore + r = ball - r`, and with `tan(w / 2) = sqrt((1 - q) / (1 + q))` that is
/// `d = ball sqrt(1 - q^2) / 2`: a quarter of the wall left between the bore's two rims there.
///
/// An estimate, for where a search for the largest size starts
/// ([`crate::blend::fit_search::largest_that_fits_near`]): the chamfer's section turns along the rim,
/// so sizes a few thousandths under it may not build. It refuses nothing.
#[must_use]
pub fn rim_chamfer_estimate(ball: f64, bore: f64, off: f64) -> Option<f64> {
    let reach = off + bore;
    let inside = bore > 0.0 && off >= 0.0 && reach < ball && ball.is_finite();
    inside.then(|| 0.5 * det::sqrt((ball - reach) * (ball + reach)))
}

/// [`rim_chamfer_estimate`] of `edges`, the least of theirs; `None` where one of them is not between a
/// cylinder and a sphere it runs through. A read of the faces' surfaces alone. (A cylinder standing on
/// a ball, the material inside it, is not told from a bore: the estimate then says nothing.)
///
/// # Errors
/// The kernel's errors from the topology walk.
pub fn rim_chamfer_estimate_of(b: &Brep, edges: &[EdgeId]) -> Result<Option<f64>> {
    let mut least: Option<f64> = None;
    for &e in edges {
        let (mut ball, mut bore) = (None, None);
        for f in faces_of(b, e)? {
            match crate::topology::face::p2::surface(b, f)?
                .and_then(AnalyticSupport::of)
                .map(|a| a.implicit())
            {
                Some(Implicit::Sphere { centre, radius }) => ball = Some((centre, radius.abs())),
                Some(Implicit::Cone {
                    origin,
                    axis,
                    radius,
                    tan_angle: 0.0,
                }) => bore = Some((origin, axis, radius.abs())),
                _ => {}
            }
        }
        let (Some((centre, ball)), Some((origin, axis, bore))) = (ball, bore) else {
            return Ok(None);
        };
        let Ok(axis) = axis.unitize() else {
            return Ok(None);
        };
        let off = (centre - origin).cross(axis).length();
        let Some(here) = rim_chamfer_estimate(ball, bore, off) else {
            return Ok(None);
        };
        least = Some(least.map_or(here, |l| l.min(here)));
    }
    Ok(least)
}

/// The cone of the chamfer of `edges` of `sizes`, or `None` where the construction does not
/// apply (the module's note).
///
/// # Errors
/// The kernel's errors from the topology walks, the evaluations and the zone tolerance.
pub fn plan(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    sizes: BoreSizes,
) -> Result<Option<BoreCone>> {
    let zone = brep_zone_tol_3d(k, b, SmallTopoType::default());
    if !(zone > 0.0 && zone.is_finite()) {
        return Ok(None);
    }
    let Some(&first_edge) = edges.first() else {
        return Ok(None);
    };
    // the edge's two faces: a cylinder and a sphere
    let faces = faces_of(b, first_edge)?;
    let [f0, f1] = faces.as_slice() else {
        return Ok(None);
    };
    let implicit = |f: FaceId| -> Result<Option<Implicit>> {
        Ok(crate::topology::face::p2::surface(b, f)?
            .and_then(AnalyticSupport::of)
            .map(|a| a.implicit()))
    };
    let (i0, i1) = (implicit(*f0)?, implicit(*f1)?);
    let ((cyl, origin, axis, bore, tan_angle), (sph, centre, ball)) = match (i0, i1) {
        (
            Some(Implicit::Cone {
                origin,
                axis,
                radius,
                tan_angle,
            }),
            Some(Implicit::Sphere { centre, radius: r }),
        ) => (
            (*f0, origin, axis, radius.abs(), tan_angle),
            (*f1, centre, r),
        ),
        (
            Some(Implicit::Sphere { centre, radius: r }),
            Some(Implicit::Cone {
                origin,
                axis,
                radius,
                tan_angle,
            }),
        ) => (
            (*f1, origin, axis, radius.abs(), tan_angle),
            (*f0, centre, r),
        ),
        _ => return Ok(None),
    };
    if tan_angle != 0.0 || !(ball > zone && bore > zone && bore < ball - zone) {
        return Ok(None);
    }
    let Ok(axis) = axis.unitize() else {
        return Ok(None);
    };
    if (centre - origin).cross(axis).length() > zone {
        return Ok(None);
    }
    // the cylinder's edges, but its seam (both uses on the cylinder): the picked rim (every pick
    // on it, every edge of it between the cylinder and the ball) and the far one, two circles
    // about the axis
    let Some(loops) = loops_of(b, cyl)? else {
        return Ok(None);
    };
    // the bore's face may be split along its generators (a seam, or the cut of a bore into
    // halves): an edge between faces all on the bore's cylinder is no rim
    let on_bore = |f: FaceId| -> Result<bool> {
        Ok(
            match crate::topology::face::p2::surface(b, f)?
                .and_then(AnalyticSupport::of)
                .map(|a| a.implicit())
            {
                Some(Implicit::Cone {
                    origin: o,
                    axis: a,
                    radius,
                    tan_angle,
                }) => {
                    tan_angle == 0.0
                        && a.cross(axis).length() <= SAME_AXIS
                        && (o - origin).cross(axis).length() <= zone
                        && (radius.abs() - bore).abs() <= zone
                }
                _ => false,
            },
        )
    };
    let mut bounding = Vec::new();
    for e in loops.into_iter().flatten() {
        let on = faces_of(b, e)?;
        let mut all_bore = true;
        for &f in &on {
            all_bore &= on_bore(f)?;
        }
        if all_bore {
            continue;
        }
        if !bounding.contains(&e) {
            bounding.push(e);
        }
    }
    let Some((h_rim, rho_rim, radial)) = circle_of(k, b, &[first_edge], centre, axis, zone)? else {
        return Ok(None);
    };
    let mut rim = Vec::new();
    let mut far = Vec::new();
    for &e in &bounding {
        let Some((h, _, _)) = circle_of(k, b, &[e], centre, axis, zone)? else {
            return Ok(None);
        };
        if (h - h_rim).abs() <= zone {
            rim.push(e);
        } else {
            far.push(e);
        }
    }
    if !edges.iter().all(|e| rim.contains(e))
        || !rim.iter().all(|e| edges.contains(e))
        || far.is_empty()
    {
        return Ok(None);
    }
    for &e in &rim {
        let on = faces_of(b, e)?;
        if !(on.len() == 2 && on.contains(&cyl) && on.contains(&sph)) {
            return Ok(None);
        }
    }
    if circle_of(k, b, &rim, centre, axis, zone)?.is_none() {
        return Ok(None);
    }
    let Some((h_far, rho_far, _)) = circle_of(k, b, &far, centre, axis, zone)? else {
        return Ok(None);
    };
    if (rho_rim - bore).abs() > zone || (rho_far - bore).abs() > zone {
        return Ok(None);
    }
    // the axis up from the far rim to the picked one
    let (axis, top, bottom) = if h_rim > h_far {
        (axis, h_rim, h_far)
    } else {
        (-axis, -h_rim, -h_far)
    };
    // a bore: the cylinder's outward normal at the rim points to the axis
    let Some(u0) = edge::blend_edgeuse(k, b, first_edge)? else {
        return Ok(None);
    };
    let Some(u1) = eu1::radial(b, u0)? else {
        return Ok(None);
    };
    let t = b.edge(first_edge)?.interval.evaluate(0.5);
    let (g0, n0) = outward(k, b, u0, t)?;
    let (g1, n1) = outward(k, b, u1, t)?;
    let n_cyl = if g0 == cyl {
        n0
    } else if g1 == cyl {
        n1
    } else {
        return Ok(None);
    };
    // (at the same point of the rim: the edge's middle)
    let Some(curve) = edge::evaluation_curve(b, first_edge)? else {
        return Ok(None);
    };
    let middle = curve.evaluate_point(k, t)? - centre;
    if n_cyl.dot(middle - axis * middle.dot(axis)) >= 0.0 {
        return Ok(None);
    }
    if top <= zone || !top.is_finite() {
        return Ok(None);
    }
    let wedge = det::atan2(top, bore);
    // the sizes: along the bore (whole length or partial) and on the ball
    let (on_bore, foot, held) = match sizes {
        BoreSizes::Equal(d) => {
            if !(d > zone && d < 2.0 * ball) {
                return Ok(None);
            }
            let foot_angle = wedge - 2.0 * det::asin(0.5 * d / ball);
            if !(foot_angle > -0.5 * PI && foot_angle < 0.5 * PI) {
                return Ok(None);
            }
            let (s, c) = det::sin_cos(foot_angle);
            let held = matches!(
                chamfer_section::offsets(wedge, [0.0, 1.0 / ball], ChamferSize::Distances([d, d]))?,
                chamfer_section::Section::Fits(_)
            );
            (d, [ball * c, ball * s], held)
        }
        BoreSizes::Sides {
            first,
            distance,
            second,
        } => {
            let (on_bore, on_ball) = if first == cyl {
                (distance, second)
            } else if first == sph {
                (second, distance)
            } else {
                return Ok(None);
            };
            if !(on_bore.is_finite() && on_ball > zone && on_ball < 2.0 * ball) {
                return Ok(None);
            }
            let foot_angle = wedge - 2.0 * det::asin(0.5 * on_ball / ball);
            if !(foot_angle > -0.5 * PI && foot_angle < 0.5 * PI) {
                return Ok(None);
            }
            let (s, c) = det::sin_cos(foot_angle);
            let held = matches!(
                chamfer_section::offsets(
                    wedge,
                    [0.0, 1.0 / ball],
                    ChamferSize::Distances([on_bore, on_ball]),
                )?,
                chamfer_section::Section::Fits(_)
            );
            (on_bore, [ball * c, ball * s], held)
        }
        BoreSizes::Angle {
            first,
            distance,
            angle,
        } => {
            if !(distance > zone
                && distance.is_finite()
                && angle > 0.0
                && angle < PI
                && angle.is_finite())
            {
                return Ok(None);
            }
            let size = ChamferSize::DistanceAngle { distance, angle };
            let (on_bore, foot, held) = if first == cyl {
                let kappa = [0.0, 1.0 / ball];
                let Some([p, q]) = chamfer_section::ends(wedge, kappa, size) else {
                    return Ok(None);
                };
                let held = matches!(
                    chamfer_section::offsets(wedge, kappa, size)?,
                    chamfer_section::Section::Fits(_)
                );
                (p[0], [bore + q[1], top - q[0]], held)
            } else if first == sph {
                let kappa = [1.0 / ball, 0.0];
                let Some([p, q]) = chamfer_section::ends(wedge, kappa, size) else {
                    return Ok(None);
                };
                let held = matches!(
                    chamfer_section::offsets(wedge, kappa, size)?,
                    chamfer_section::Section::Fits(_)
                );
                let (u_rho, u_h) = (bore / ball, top / ball);
                let (v_rho, v_h) = (u_h, -u_rho);
                let foot = [
                    (ball - p[1]) * u_rho + p[0] * v_rho,
                    (ball - p[1]) * u_h + p[0] * v_h,
                ];
                (det::sqrt(q[0] * q[0] + q[1] * q[1]), foot, held)
            } else {
                return Ok(None);
            };
            let foot_angle = det::atan2(foot[1], foot[0]);
            if !(foot_angle > -0.5 * PI && foot_angle < 0.5 * PI && foot[1] < top - zone) {
                return Ok(None);
            }
            (on_bore, foot, held)
        }
    };
    let whole_bore = (on_bore - (top - bottom)).abs() <= zone;
    let partial_bore = on_bore > zone && on_bore < top - bottom - zone;
    if !(whole_bore || partial_bore) {
        return Ok(None);
    }
    let bore_foot = if whole_bore { bottom } else { top - on_bore };
    if !(foot[0] > bore + zone && foot[1] > bottom + zone) {
        return Ok(None);
    }
    let Some(section) = section_of(ball, bore, bore_foot, foot) else {
        return Ok(None);
    };
    Ok(Some(BoreCone {
        centre,
        axis,
        radial,
        ball,
        bore,
        top,
        bottom: bore_foot,
        foot,
        section,
        zone,
        held,
        whole_bore,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// solidcraft#38239's ball of radius 25 with a bore of radius 15, its axis 8 or 9 from the centre:
    /// the bore's rims are `2 sqrt(625 - 23^2) = 2 sqrt 96` and `2 sqrt(625 - 24^2) = 14` apart where
    /// they are nearest, so the estimates are `sqrt 96 / 2` and 3.5. A bore that reaches the outline
    /// has none.
    #[test]
    fn the_rim_chamfer_s_estimate_is_a_quarter_of_the_wall_between_the_rims() {
        let at = |off: f64| rim_chamfer_estimate(25.0, 15.0, off);
        assert!((at(8.0).unwrap() - 0.5 * det::sqrt(96.0)).abs() < 1e-12);
        assert!((at(9.0).unwrap() - 3.5).abs() < 1e-12);
        assert_eq!(at(10.0), None);
        assert_eq!(at(12.0), None);
        assert_eq!(at(f64::NAN), None);
    }

    /// brep-bench `chamfer/bored-ball-rim-chamfered-through-its-bore`: a ball of radius 5 bored
    /// 2 through, its upper rim chamfered `2 sqrt 21` down the bore and 1 on the ball. The
    /// chamfer's region is what the bored ball between `z = -sqrt 21` and the foot's height `z₁`
    /// loses to the cone from the lower rim to the foot `(ρ₁, z₁)`:
    /// `ρ₁ = 49/25 + 3 sqrt 231 / 50`, `z₁ = 49 sqrt 21 / 50 - 3 sqrt 11 / 25`. The solid left is
    /// `345.34065321131214` (the case's closed form): the bored ball less this region.
    #[test]
    fn the_bored_ball_s_chamfer_through_its_bore_takes_the_case_s_volume() {
        let (r, bore) = (5.0_f64, 2.0_f64);
        let h = det::sqrt(21.0);
        let rho1 = 49.0 / 25.0 + 3.0 * det::sqrt(231.0) / 50.0;
        let z1 = 49.0 * h / 50.0 - 3.0 * det::sqrt(11.0) / 25.0;
        // the foot of a chord of 1 from the rim
        let rim = det::atan2(h, bore);
        let (s, c) = det::sin_cos(rim - 2.0 * det::asin(0.1));
        assert!((r * c - rho1).abs() < 1e-12 && (r * s - z1).abs() < 1e-12);
        // the bored ball: the ball less the bore's cylinder and the two caps inside it
        let cap = |a: f64| PI * a * a * (3.0 * r - a) / 3.0;
        let bored = 4.0 * PI * r * r * r / 3.0 - PI * bore * bore * 2.0 * h - 2.0 * cap(r - h);
        let taken = chamfer_volume(r, bore, h, -h, [rho1, z1]);
        let want = 345.340_653_211_312_14;
        assert!(
            (bored - taken - want).abs() < 1e-9 * want,
            "{} vs {want}",
            bored - taken
        );
    }

    /// The section's sides past the ball stay outside it.
    #[test]
    fn the_section_stays_off_the_ball() {
        let r = 5.0_f64;
        let h = det::sqrt(21.0);
        let s = section_of(r, 2.0, -h, [3.0, 4.0]).unwrap();
        for w in s[2..].windows(2) {
            let (a, b) = (w[0], w[1]);
            let mid = [0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1])];
            assert!(
                det::sqrt(mid[0] * mid[0] + mid[1] * mid[1]) > r * 1.1,
                "{a:?} {b:?}"
            );
        }
    }

    /// Partial-bore chamfer volume and exact horizontal-section deduplication (#42464).
    #[test]
    fn partial_bore_volume_and_horizontal_section_match_closed_form() {
        // R = 10, bore = 6, top = 8, equal d = 9: P = (6, -1), Q = (q, h)
        let turn = 2.0 * det::asin(9.0 / 20.0);
        let (s, c) = det::sin_cos(turn);
        let foot = [6.0 * c + 8.0 * s, 8.0 * c - 6.0 * s];
        let taken = chamfer_volume(10.0, 6.0, 8.0, -1.0, foot);
        // Full bored ball cut at z = -6 has volume 1960 pi / 3; subtracting the remaining solid
        // gives the chamfer volume independently.
        let remaining = PI
            * (100.0 * (foot[1] + 6.0)
                - (foot[1] * foot[1] * foot[1] + 216.0) / 3.0
                - 36.0 * (-1.0 + 6.0)
                - (foot[1] - (-1.0)) * (36.0 + 6.0 * foot[0] + foot[0] * foot[0]) / 3.0);
        let want = PI * 1960.0 / 3.0 - remaining;
        assert!((taken - want).abs() < 1e-11 * want, "{taken} vs {want}");
        // When foot[1] == bottom (horizontal chamfer), the collinear bore-foot vertex is omitted.
        let horiz = section_of(10.0, 6.0, foot[1], foot).unwrap();
        assert_eq!(horiz[0], [0.0, foot[1]]);
        assert!(
            horiz[1][0] > 10.0,
            "second point reaches PAST_BALL directly: {:?}",
            horiz[1]
        );
    }
}
