//! The plan of a chamfer that takes a ball's flat face to a point: the rim of a hemisphere or of
//! any ball segment, chamfered along its flat face by that face's radius, to its centre.
//!
//! Not upstream (solidcore's). The flat face shrinks to a point, its centre, and the chamfer is
//! a cone with its apex there: the line from the centre to the chamfer's foot on the ball,
//! turned about the axis. The blend executives build a chamfer between the offsets of its
//! faces, and here those offsets meet in that one point (the flat face's offset is 0 at its
//! centre, the ball's normal at the foot runs through it), so they have no spine to sweep
//! along and refuse the chamfer at its corner. This plan lays the cone's section out for an
//! application that cuts it, as [`crate::blend::rim_cone`] does for a threaded rim's.
//!
//! It applies to picked edges that are every edge of a planar face with one loop (a disk), each
//! between that face and a sphere convex towards the outside, one sphere for them all, whose
//! centre lies on the line through the disk's centre along the face's normal; the edges are
//! arcs of the disk's circle. The chamfer's size along the flat face is the disk's radius (within
//! the part's zone tolerance), and its other size is a distance down the ball, the straight line
//! from the rim to its foot (a chord of the ball's meridian, as every chamfer on a curved face
//! measures it, `chamfer_section`), or the angle between the chamfer and the flat face.
//!
//! The section, in the half plane of the axis `(ρ, h)` (`h` up the flat face's outward normal,
//! the disk's centre at the origin), is the region between the flat face, the ball's meridian
//! from the rim down to the foot and the line from the foot back to the centre, carried on into
//! the air: past the ball to 1.2 times its radius (a polygon outside the meridian, no side of
//! it nearer the ball's centre than 1.2 cos 22.5° = 1.11 radii) and above the flat face by an
//! eighth of the rim's radius. What the cut takes off the part is its material within that
//! section; [`ApexCone::takes_only_the_chamfer`] holds it to the chamfer's own volume
//! ([`ApexCone::chamfer_volume`], in closed form), so a part with any other material there (the
//! ball's face ending before the foot, another body over the flat face) gets no cut.
//!
//! Deviations: none. No recursion.

use crate::blend::chamfer_side::outward;
use crate::blend::fillet_executive::session::fit_size::{support_of, Support};
use crate::error::Result;
use crate::geom::tol::{brep_zone_tol_3d, SmallTopoType};
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3, PI};
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::surface::surface::SurfaceKind;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::p4 as face4;
use crate::topology::{edge, loopuse, Brep, EdgeId, FaceId};

/// The most two unit directions (the circles' axes, the flat face's normal) may differ by for
/// the plan to take them as one axis.
const SAME_AXIS: f64 = 1e-9;

/// How far the section reaches past the ball, as a share of its radius.
const PAST_BALL: f64 = 1.2;

/// How far the section reaches above the flat face, as a share of the rim's radius.
const ABOVE: f64 = 0.125;

/// The most the part's material within the section may differ from the chamfer's volume by, as
/// a share of it: the volume's own accuracy.
pub const VOLUME_SLACK: f64 = 1e-6;

/// The chamfer's other size: beside the one along the flat face, which is its radius.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DownTheBall {
    /// The straight distance from the rim to the chamfer's foot on the ball.
    Distance(f64),
    /// The angle (radians) between the chamfer and the flat face.
    Angle(f64),
}

/// The cone a chamfer to the flat face's centre is cut by, turned from a section in the half
/// plane of the axis and [`ApexCone::radial`]: `(ρ, h)` is the point `centre + radial ρ + axis h`.
#[derive(Debug, Clone, PartialEq)]
pub struct ApexCone {
    /// The flat face's centre: the cone's apex.
    pub centre: Point3,
    /// The axis: the flat face's outward unit normal.
    pub axis: Vec3,
    /// A unit direction square to the axis.
    pub radial: Vec3,
    /// The ball's radius.
    pub ball: f64,
    /// How far the ball's centre stands up the axis from the flat face's centre.
    pub lift: f64,
    /// The rim's radius: the flat face's.
    pub rim: f64,
    /// The chamfer's foot on the ball, `(ρ, h)`.
    pub foot: [f64; 2],
    /// The section `(ρ, h)`, a closed polygon from the apex; its last side runs back up the axis
    /// to the apex.
    pub section: Vec<[f64; 2]>,
    /// The part's zone tolerance: how far apart two places or radii may be for the plan to take
    /// them as one.
    pub zone: f64,
}

impl ApexCone {
    /// The point `(ρ, h)` of the section's half plane.
    #[must_use]
    pub fn at(&self, [rho, h]: [f64; 2]) -> Point3 {
        self.centre + self.radial * rho + self.axis * h
    }

    /// The volume the chamfer takes off: the region between the flat face, the ball's meridian
    /// from the rim to the foot and the line from the foot to the apex, turned about the axis.
    /// By Green's theorem, `V = |∮ π ρ² dh|` round it: nothing along the flat face (`dh = 0`),
    /// `π R³ [sin ψ - sin³ ψ / 3]` along the meridian (`ρ = R cos ψ`, `h = lift + R sin ψ`) from
    /// the rim's angle to the foot's, and `-π h_F ρ_F² / 3` along the line from the foot to the
    /// apex.
    #[must_use]
    pub fn chamfer_volume(&self) -> f64 {
        chamfer_volume(self.ball, self.lift, self.rim, self.foot)
    }

    /// Whether `taken`, the volume of the part's material within the section, is the chamfer's
    /// ([`Self::chamfer_volume`]) to within [`VOLUME_SLACK`] of it.
    #[must_use]
    pub fn takes_only_the_chamfer(&self, taken: f64) -> bool {
        let want = self.chamfer_volume();
        want > 0.0 && (taken - want).abs() <= VOLUME_SLACK * want
    }

    /// Whether face `f` of `b` lies on the chamfer's cone: a cone about the axis with its apex at
    /// the flat face's centre and the foot's radius at the foot's height.
    ///
    /// # Errors
    /// The kernel's errors reading the face.
    pub fn is_cone_face(&self, b: &Brep, f: FaceId) -> Result<bool> {
        let Some(surface) = crate::topology::face::p2::surface(b, f)? else {
            return Ok(false);
        };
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
        let at_apex = (self.centre - o).dot(z);
        let at_foot = (self.at(self.foot) - o).dot(z);
        Ok(c.radius(at_apex).abs() <= self.zone
            && (c.radius(at_foot).abs() - self.foot[0]).abs() <= self.zone)
    }

    /// Whether face `f` of `b` bounds the region the chamfer takes off: it lies on the flat
    /// face's plane, on the ball's sphere or on the chamfer's cone ([`Self::is_cone_face`]).
    /// The part's material within the cutter is the chamfer's alone only where every face of it
    /// is one of these: any other face (a second lump over the flat face, a floor the cone runs
    /// into) bounds other material.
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
            Some(Implicit::Plane { origin, normal }) => {
                normal.cross(self.axis).length() <= SAME_AXIS.max(self.zone)
                    && (origin - self.centre).dot(self.axis).abs() <= self.zone
            }
            Some(Implicit::Sphere { centre, radius }) => {
                (centre - (self.centre + self.axis * self.lift)).length() <= self.zone
                    && (radius - self.ball).abs() <= self.zone
            }
            _ => false,
        })
    }

    /// The faces of `b` on the chamfer's cone ([`Self::is_cone_face`]), by index in its face
    /// list: the face the cut made.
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

/// [`ApexCone::chamfer_volume`] of a ball of radius `ball` whose centre stands `lift` up the axis
/// from the flat face's centre, a rim of radius `rim` and the foot `foot`.
#[must_use]
pub fn chamfer_volume(ball: f64, lift: f64, rim: f64, foot: [f64; 2]) -> f64 {
    let along = |psi: f64| {
        let s = det::sin(psi);
        s - s * s * s / 3.0
    };
    let rim_angle = det::atan2(-lift, rim);
    let foot_angle = det::atan2(foot[1] - lift, foot[0]);
    let meridian = PI * ball * ball * ball * (along(foot_angle) - along(rim_angle));
    let line = -PI * foot[1] * foot[0] * foot[0] / 3.0;
    (meridian + line).abs()
}

/// Where the ray from the apex along the unit `(cos a, -sin a)` (at `a` below the flat face)
/// first leaves the circle of radius `r` about `(0, lift)`, the apex inside it: `None` where the
/// apex is not inside.
fn ray_out(r: f64, lift: f64, a: f64) -> Option<[f64; 2]> {
    let (s, c) = det::sin_cos(a);
    // |t d - (0, lift)|^2 = r^2: t^2 + 2 t lift sin a + lift^2 - r^2 = 0
    let b = lift * s;
    let disc = b * b - (lift * lift - r * r);
    if !(disc > 0.0 && lift.abs() < r) {
        return None;
    }
    let t = -b + disc.sqrt();
    (t > 0.0 && t.is_finite()).then_some([t * c, -t * s])
}

/// The section of [`ApexCone::section`] for a ball of radius `ball` whose centre stands `lift`
/// up the axis, a rim of radius `rim` and the chamfer's foot `foot` on the ball: from the apex
/// out along the chamfer's line to 1.2 radii from the ball's centre, round the ball at that
/// distance in steps of at most 45° up to the flat face's plane, up an eighth of the rim's radius
/// and back to the axis.
fn section_of(ball: f64, lift: f64, rim: f64, foot: [f64; 2]) -> Option<Vec<[f64; 2]>> {
    let far = PAST_BALL * ball;
    let below = det::atan2(-foot[1], foot[0]);
    let start = ray_out(far, lift, below)?;
    let out = (far * far - lift * lift).sqrt();
    let angle = |p: [f64; 2]| det::atan2(p[1] - lift, p[0]);
    let (from, to) = (angle(start), angle([out, 0.0]));
    if !(to > from && to.is_finite()) {
        return None;
    }
    let steps = ((to - from) / (0.25 * PI)).ceil().max(1.0);
    let mut section = vec![[0.0, 0.0], start];
    let n = steps as usize;
    for i in 1..n {
        let a = from + (to - from) * (i as f64) / steps;
        let (s, c) = det::sin_cos(a);
        section.push([far * c, lift + far * s]);
    }
    let up = ABOVE * rim;
    section.extend([[out, 0.0], [out, up], [0.0, up]]);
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

/// The edges of planar face `plane`'s loops: `Some` only where it has one loop, each of whose
/// edges is a real one.
fn one_loop(b: &Brep, plane: FaceId) -> Result<Option<Vec<EdgeId>>> {
    let loops = face4::upward_loopuses(b, plane, false, None)?;
    let [lu] = loops.as_slice() else {
        return Ok(None);
    };
    let mut edges = Vec::new();
    for e in loopuse::edges(b, *lu, None)? {
        match e {
            Some(e) => edges.push(e),
            None => return Ok(None),
        }
    }
    Ok(Some(edges))
}

/// The planar face with one loop that holds every edge of `edges`, among the faces of the first
/// of them, with that loop's edges: the flat face a chamfer of `edges` could take to a point. Its
/// rim is one smooth circle where the plan applies, so a pick of any of its edges is the whole
/// rim's (as a tangent chain is). A read of the topology and the faces' kinds alone, so a caller
/// can ask it of every chamfer. `None` for no edges.
///
/// # Errors
/// The kernel's errors from the topology walks.
pub fn flat_face(b: &Brep, edges: &[EdgeId]) -> Result<Option<(FaceId, Vec<EdgeId>)>> {
    let Some(&first) = edges.first() else {
        return Ok(None);
    };
    for f in faces_of(b, first)? {
        if !matches!(support_of(b, f)?, Some(Support::Plane(..))) {
            continue;
        }
        if let Some(rim) = one_loop(b, f)? {
            if edges.iter().all(|e| rim.contains(e)) {
                return Ok(Some((f, rim)));
            }
        }
    }
    Ok(None)
}

/// The cone of the chamfer of `edges` whose size along the flat face is `on_flat` and whose
/// other size is `down` ([`DownTheBall`]), or `None` where the construction does not apply (the
/// module's note): the edges are not on one planar face with one loop, every edge of it between
/// it and one convex sphere centred on the face's axis and an arc of its rim; `on_flat` is not the
/// rim's radius; the foot is not on the ball's meridian between the rim and the axis.
///
/// # Errors
/// The kernel's errors from the topology walks, the evaluations and the zone tolerance.
pub fn plan(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    on_flat: f64,
    down: DownTheBall,
) -> Result<Option<ApexCone>> {
    if !(on_flat > 0.0 && on_flat.is_finite()) {
        return Ok(None);
    }
    let zone = brep_zone_tol_3d(k, b, SmallTopoType::default());
    if !(zone > 0.0 && zone.is_finite()) {
        return Ok(None);
    }
    let Some((flat, rim_edges)) = flat_face(b, edges)? else {
        return Ok(None);
    };
    let edges = rim_edges.as_slice();
    // one sphere across every edge, convex, the flat face square to its axis
    let mut ball: Option<(Point3, f64)> = None;
    let mut up: Option<Vec3> = None;
    for &e in edges {
        let Some(u0) = edge::blend_edgeuse(k, b, e)? else {
            return Ok(None);
        };
        let Some(u1) = eu1::radial(b, u0)? else {
            return Ok(None);
        };
        if u1 == u0 {
            return Ok(None);
        }
        let t = b.edge(e)?.interval.evaluate(0.5);
        let (f0, n0) = outward(k, b, u0, t)?;
        let (f1, n1) = outward(k, b, u1, t)?;
        let (other, normal, out) = if f0 == flat {
            (f1, n0, n1)
        } else if f1 == flat {
            (f0, n1, n0)
        } else {
            return Ok(None);
        };
        let Some(surface) = crate::topology::face::p2::surface(b, other)? else {
            return Ok(None);
        };
        let Some(Implicit::Sphere { centre, radius }) =
            AnalyticSupport::of(surface).map(|a| a.implicit())
        else {
            return Ok(None);
        };
        if !(radius > zone && radius.is_finite()) {
            return Ok(None);
        }
        match ball {
            Some((c, r)) if (c - centre).length() > zone || (r - radius).abs() > zone => {
                return Ok(None);
            }
            Some(_) => {}
            None => ball = Some((centre, radius)),
        }
        match up {
            Some(n) if n.cross(normal).length() > SAME_AXIS || n.dot(normal) < 0.0 => {
                return Ok(None);
            }
            Some(_) => {}
            None => up = Some(normal),
        }
        // the ball convex: its outward normal at the rim points away from its centre
        let Some(curve) = edge::evaluation_curve(b, e)? else {
            return Ok(None);
        };
        let middle = curve.evaluate_point(k, t)?;
        if out.dot(middle - centre) <= 0.0 {
            return Ok(None);
        }
    }
    let (Some((sphere, ball)), Some(axis)) = (ball, up) else {
        return Ok(None);
    };
    let Ok(axis) = axis.unitize() else {
        return Ok(None);
    };
    // the flat face's centre: the ball's centre's foot on its plane
    let Some(Support::Plane(on_plane, _)) = support_of(b, flat)? else {
        return Ok(None);
    };
    let lift = (sphere - on_plane).dot(axis);
    let centre = sphere - axis * lift;
    let rim_sq = ball * ball - lift * lift;
    if rim_sq.is_nan() || rim_sq <= zone * zone {
        return Ok(None);
    }
    let rim = rim_sq.sqrt();
    // every edge on the rim's circle: its ends and points between on the plane, the rim's
    // radius from the axis
    let mut radial = None;
    for &e in edges {
        let Some(curve) = edge::evaluation_curve(b, e)? else {
            return Ok(None);
        };
        let interval = b.edge(e)?.interval;
        for i in 0..=4 {
            let p = curve.evaluate_point(k, interval.evaluate(f64::from(i) / 4.0))?;
            let v = p - centre;
            let height = v.dot(axis);
            let across = v - axis * height;
            if height.abs() > zone || (across.length() - rim).abs() > zone {
                return Ok(None);
            }
            if radial.is_none() {
                radial = across.unitize().ok();
            }
        }
    }
    let Some(radial) = radial else {
        return Ok(None);
    };
    // the chamfer reaches the flat face's centre
    if (on_flat - rim).abs() > zone {
        return Ok(None);
    }
    let rim_angle = det::atan2(-lift, rim);
    let foot = match down {
        DownTheBall::Distance(d) => {
            if !(d > zone && d < 2.0 * ball) {
                return Ok(None);
            }
            let a = rim_angle - 2.0 * det::asin(0.5 * d / ball);
            let (s, c) = det::sin_cos(a);
            [ball * c, lift + ball * s]
        }
        DownTheBall::Angle(a) => {
            if !(a > 0.0 && a < PI) {
                return Ok(None);
            }
            let Some(f) = ray_out(ball, lift, a) else {
                return Ok(None);
            };
            f
        }
    };
    // on the meridian between the rim and the axis, below the flat face
    let foot_angle = det::atan2(foot[1] - lift, foot[0]);
    if !(foot[0] > zone && foot[1] < -zone && foot_angle < rim_angle && foot_angle > -0.5 * PI) {
        return Ok(None);
    }
    let Some(section) = section_of(ball, lift, rim, foot) else {
        return Ok(None);
    };
    Ok(Some(ApexCone {
        centre,
        axis,
        radial,
        ball,
        lift,
        rim,
        foot,
        section,
        zone,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A hemisphere's chamfer to its centre is the spherical sector between the flat face and
    /// the cone: `2 π R³ sin θ / 3`, `θ` the foot's angle below the flat face.
    #[test]
    fn a_hemisphere_s_chamfer_volume_is_its_sector() {
        let r = 5.0;
        for theta in [0.2_f64, 1.0, 1.4] {
            let (s, c) = det::sin_cos(theta);
            let foot = [r * c, -r * s];
            let want = 2.0 * PI * r * r * r * s / 3.0;
            let got = chamfer_volume(r, 0.0, r, foot);
            assert!(
                (got - want).abs() <= 1e-12 * want,
                "{theta}: {got} vs {want}"
            );
        }
    }

    /// The section's sides past the ball stay outside it: every vertex but the apex and the
    /// two on the flat face's plane and above it lies 1.2 radii from the ball's centre, at most
    /// 45° apart.
    #[test]
    fn the_section_stays_off_the_ball() {
        let (r, lift): (f64, f64) = (5.0, -3.0);
        let rim = (r * r - lift * lift).sqrt();
        let foot = ray_out(r, lift, 0.3).unwrap();
        let s = section_of(r, lift, rim, foot).unwrap();
        assert_eq!(s.first(), Some(&[0.0, 0.0]));
        let ring = &s[1..s.len() - 2];
        for w in ring.windows(2) {
            let (a, b) = (w[0], w[1]);
            let mid = [0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1])];
            let up = mid[1] - lift;
            let gap = (mid[0] * mid[0] + up * up).sqrt();
            assert!(gap > r * 1.1, "{a:?} {b:?}: {gap}");
        }
    }
}
