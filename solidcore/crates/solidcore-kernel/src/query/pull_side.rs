//! Facts about each face of a body against a pull direction and the plane square to it that the
//! pull starts from (a parting plane): how the face's surface lies against the pull, the proved
//! range of its outward normals' angles to the pull, whether it hangs over material, whether
//! it is a hole across the pull or faces straight back at the plane, and the faces it is
//! tangent to. These are the questions a draft away from a parting plane (SolidCraft's Parting
//! Draft), a draft analysis and a mould tool ask; what to do with a face, and every threshold
//! of draft, is the caller's. Read from the faces' exact surfaces and the kernel's exact
//! queries (closest points, normals, ray hits and proved normal-angle intervals), never a mesh.
//!
//! The caller gives each face's analytic surface ([`Analytic`], `None` for any other) with
//! the plane and the pull ([`Pull`]). [`faces_on_side`] reads the body too; [`lie`],
//! [`faces_on_plane`] and [`full_round`] read the surfaces alone.
//!
//! Upstream: none (not in SMLib).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`faces_on_side`], [`FaceFacts`], [`Catch`], [`Tangent`], [`Pull`], [`Face`] | (none) |
//! | [`lie`], [`Lie`], [`Shape`], [`faces_on_plane`], [`full_round`] | (none) |
//!
//! Deviations: no upstream counterpart.

use crate::error::ErrorClass;
use crate::geom::extent3d::Extent3d;
use crate::geom::tol::{brep_zone_tol_3d, xsect_tol_3d_from_zones, zone_tol3d, SmallTopoType};
use crate::query::api_queries::{
    brep_bounding_box, closest_to_members, face_normal_at_uv, face_parameters_at_point, Probe,
};
use crate::query::brep::{face_hits, Ray};
use crate::query::face_normal_angle::normal_angle_interval;
use crate::query::same_surface::{same_surface, Analytic};
use crate::topology::face::p2::outer_faceuse;
use crate::topology::topology_traverser::face_edges;
use crate::{Brep, BrepId, FaceId, Kernel, Point3, Result, SolidError, Vec3};

/// The operation name of [`faces_on_side`]'s refusal.
const OP: &str = "query::pull_side";

/// How close to square (as the sine of the angle) a surface must be to the pull to count as
/// along it or across it.
const SQUARE: f64 = 1e-6;

/// The pull and the plane it starts from: the pull runs along the unit `direction`, from the
/// plane through `origin` square to it. A round's axis within `on_plane` (mm) of the plane lies
/// in it; `size` is the body's size (its box's diagonal), for distances just under a face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pull {
    /// A point on the plane.
    pub origin: Point3,
    /// The pull's unit direction, the plane's normal.
    pub direction: Vec3,
    /// How close (mm) a round's axis must come to the plane to lie in it.
    pub on_plane: f64,
    /// The body's size: its box's diagonal.
    pub size: f64,
}

impl Pull {
    /// This pull with its direction scaled to length 1; `None` for a direction with no length,
    /// or a number that is not finite.
    fn unit(&self) -> Option<Pull> {
        let direction = unit(self.direction)?;
        let finite = [
            self.origin.x,
            self.origin.y,
            self.origin.z,
            self.on_plane,
            self.size,
        ]
        .iter()
        .all(|v| v.is_finite());
        (finite && self.on_plane >= 0.0 && self.size >= 0.0).then_some(Pull { direction, ..*self })
    }

    /// How far `p` lies above the plane, along the pull.
    fn height(&self, p: Point3) -> f64 {
        (p - self.origin).dot(self.direction)
    }

    /// Whether `p` lies on the plane.
    fn on(&self, p: Point3) -> bool {
        self.height(p).abs() <= self.on_plane
    }
}

/// How a face's surface lies against the pull.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lie {
    /// A plane along the pull, or a cylinder or cone about an axis along it: a wall the pull
    /// runs along (a cone's section grows or shrinks with height; a plane's and a cylinder's
    /// stay the same).
    Along,
    /// A plane square to the pull.
    Across,
    /// A cylinder, cone or torus whose axis lies in the plane, or a sphere centred on it: the
    /// plane cuts it through its axis or centre, so its two halves pull apart freely.
    CutThroughAxis,
    /// A cylinder whose axis is square to the pull, off the plane.
    RoundAcross,
    /// Any other: a plane or a round at a slant, or a surface with no analytic form.
    Other,
}

/// A face's kind of surface.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shape {
    /// A plane.
    Plane,
    /// A cylinder.
    Cylinder,
    /// A cone.
    Cone,
    /// A sphere.
    Sphere,
    /// A torus.
    Torus,
    /// Any other surface (a B-spline, a blend).
    Other,
}

/// What keeps a face from pulling free along the pull, where [`faces_on_side`] looks: a plane
/// square to the pull, and a cylinder whose axis is square to it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Catch {
    /// Nothing found.
    Free,
    /// A plane square to the pull that faces back at the plane with material between them:
    /// the top of a window through a wall. A ray from just under the face straight toward the
    /// plane meets a face that looks back up at it (a floor) before the plane. A face open to
    /// the plane, like the ceiling of a pocket cut from the parting face, meets none. One ray,
    /// from the face's point nearest its plane's recorded point: a face only partly over
    /// material can be missed.
    Overhang,
    /// A cylinder whose axis is square to the pull, with the material outside it: a hole or an
    /// inside round across the pull.
    Hole,
    /// An outside cylinder whose axis is square to the pull (a boss, a lug) with part of it
    /// facing straight back at the plane: the point of its surface whose normal is against the
    /// pull, at the station of a point on the face, lies on the face.
    FacesBack,
}

/// A face that another face is tangent to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Tangent {
    /// The face, by its index among the faces given.
    pub face: usize,
    /// Whether the two share an edge (else they are tangent elsewhere on the body, or only as
    /// surfaces).
    pub shares_edge: bool,
}

/// What [`faces_on_side`] finds about one face.
#[derive(Clone, Debug, PartialEq)]
pub struct FaceFacts {
    /// How its surface lies against the pull.
    pub lie: Lie,
    /// Its kind of surface.
    pub shape: Shape,
    /// The proved range `[lo, hi]` (radians, within `0..=pi`) of the angle between its outward
    /// normals and the pull ([`normal_angle_interval`]); `None` where none is proved.
    pub normals: Option<[f64; 2]>,
    /// What keeps it from pulling free along the pull, for a plane square to the pull or a
    /// cylinder across it ([`Catch`]).
    pub catch: Catch,
    /// The faces it is tangent to: a cylinder and a plane along its side, a torus and the
    /// cylinder or the plane it rounds into.
    pub tangent: Vec<Tangent>,
    /// For a plane, the index of the first face on the same plane (its own when none comes
    /// before it), so faces on one plane, such as the pieces of a plane a cut split, share it;
    /// `None` for any other surface, and when the kernel gives no box for the body.
    pub plane: Option<usize>,
    /// A cylinder tangent to two parallel planes on opposite sides of it: a full-round end,
    /// not a corner round between two faces at an angle.
    pub full_round: bool,
}

/// A face of the body: its kernel id and its analytic surface, `None` for any other. A slice
/// of them, in the record's face order, is what [`faces_on_side`] reads; the index of a face in
/// it is the number it answers with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Face {
    /// The face.
    pub face: FaceId,
    /// Its analytic surface.
    pub surface: Option<Analytic>,
}

/// `v` scaled to length 1, `None` with no length.
fn unit(v: Vec3) -> Option<Vec3> {
    let len = v.length();
    (len.is_finite() && len > 0.0).then(|| v / len)
}

fn along(axis: Vec3, n: Vec3) -> bool {
    unit(axis).is_some_and(|a| a.cross(n).length() < SQUARE)
}

fn across(axis: Vec3, n: Vec3) -> bool {
    unit(axis).is_some_and(|a| a.dot(n).abs() < SQUARE)
}

/// The kind of `surface`.
fn shape(surface: Option<&Analytic>) -> Shape {
    match surface {
        Some(Analytic::Plane { .. }) => Shape::Plane,
        Some(Analytic::Cylinder { .. }) => Shape::Cylinder,
        Some(Analytic::Cone { .. }) => Shape::Cone,
        Some(Analytic::Sphere { .. }) => Shape::Sphere,
        Some(Analytic::Torus { .. }) => Shape::Torus,
        _ => Shape::Other,
    }
}

/// How `surface` lies against `pull`, from the surface alone; [`Lie::Other`] for a pull with
/// no direction.
#[must_use]
pub fn lie(surface: Option<&Analytic>, pull: &Pull) -> Lie {
    let Some(pull) = pull.unit() else {
        return Lie::Other;
    };
    let pull = &pull;
    let n = pull.direction;
    match surface {
        Some(&Analytic::Plane { normal, .. }) if across(normal, n) => Lie::Along,
        Some(&Analytic::Plane { normal, .. }) if along(normal, n) => Lie::Across,
        Some(&Analytic::Cylinder { axis, .. }) if along(axis, n) => Lie::Along,
        Some(&Analytic::Cylinder { origin, axis, .. }) if across(axis, n) => {
            if pull.on(origin) {
                Lie::CutThroughAxis
            } else {
                Lie::RoundAcross
            }
        }
        Some(&Analytic::Cone { axis, .. }) if along(axis, n) => Lie::Along,
        Some(&Analytic::Cone { apex, axis, .. }) if across(axis, n) && pull.on(apex) => {
            Lie::CutThroughAxis
        }
        Some(&Analytic::Torus { centre, axis, .. }) if across(axis, n) && pull.on(centre) => {
            Lie::CutThroughAxis
        }
        Some(&Analytic::Sphere { centre, .. }) if pull.on(centre) => Lie::CutThroughAxis,
        _ => Lie::Other,
    }
}

/// How many of `surfaces` are planes lying in the plane `pull` starts from; `None` for a pull
/// with no direction or a number that is not finite, as [`faces_on_side`] refuses it.
#[must_use]
pub fn faces_on_plane(surfaces: &[Option<Analytic>], pull: &Pull) -> Option<usize> {
    let pull = pull.unit()?;
    let count = surfaces
        .iter()
        .filter(|s| match s {
            Some(Analytic::Plane { normal, point }) => {
                along(*normal, pull.direction) && pull.on(*point)
            }
            _ => false,
        })
        .count();
    Some(count)
}

/// Whether two lengths agree within the record's tolerance for tangency.
fn near(d: f64, r: f64) -> bool {
    (d - r).abs() < 1e-7 * r.abs().max(1.0)
}

/// Whether the cylinder (`origin`, `axis`, `radius`) is tangent to the plane (`normal`,
/// `point`): the plane runs along the axis at the radius from it.
fn cylinder_touches_plane(
    origin: Point3,
    axis: Vec3,
    radius: f64,
    normal: Vec3,
    point: Point3,
) -> bool {
    let (Some(a), Some(n)) = (unit(axis), unit(normal)) else {
        return false;
    };
    n.dot(a).abs() < SQUARE && near((origin - point).dot(n).abs(), radius)
}

/// Whether surfaces `a` and `b` are tangent: a cylinder and a plane along its side, a torus and
/// the coaxial cylinder its tube rounds into, a torus and a plane square to its axis touching
/// its tube.
fn tangent(a: &Analytic, b: &Analytic) -> bool {
    match (*a, *b) {
        (
            Analytic::Cylinder {
                origin,
                axis,
                radius,
            },
            Analytic::Plane { normal, point },
        )
        | (
            Analytic::Plane { normal, point },
            Analytic::Cylinder {
                origin,
                axis,
                radius,
            },
        ) => cylinder_touches_plane(origin, axis, radius, normal, point),
        (
            Analytic::Torus {
                centre,
                axis,
                major,
                minor,
            },
            Analytic::Cylinder {
                origin,
                axis: ca,
                radius,
            },
        )
        | (
            Analytic::Cylinder {
                origin,
                axis: ca,
                radius,
            },
            Analytic::Torus {
                centre,
                axis,
                major,
                minor,
            },
        ) => {
            let (Some(axis), Some(ca)) = (unit(axis), unit(ca)) else {
                return false;
            };
            let off = origin - centre;
            ca.cross(axis).length() < SQUARE
                && (off - axis * off.dot(axis)).length() < 1e-7 * major.max(1.0)
                && near((major - radius).abs(), minor)
        }
        (
            Analytic::Torus {
                centre,
                axis,
                minor,
                ..
            },
            Analytic::Plane { normal, point },
        )
        | (
            Analytic::Plane { normal, point },
            Analytic::Torus {
                centre,
                axis,
                minor,
                ..
            },
        ) => {
            let (Some(axis), Some(n)) = (unit(axis), unit(normal)) else {
                return false;
            };
            n.cross(axis).length() < SQUARE && near((point - centre).dot(axis).abs(), minor)
        }
        _ => false,
    }
}

/// Whether planes `a` and `b` are one plane within `tol` (mm) everywhere inside `region` (the
/// body's box), either normal's sense: [`same_surface`]'s plane test, which measures every corner
/// of the box against both planes and counts its rounding, so two planes a little tilted are two
/// over a large body however close they are at one point. Each plane's point is first moved to
/// its point nearest the box's middle ([`at_box`]): the test's rounding grows with the distance
/// from a plane's point to the box, and a plane may come given by a point far from the body
/// (the foot of the world origin). A plane [`same_surface`] refuses (a zero normal, a number
/// not finite) is one plane with no other.
fn same_plane(a: &Analytic, b: &Analytic, tol: f64, region: &Extent3d) -> bool {
    matches!(
        same_surface(&at_box(a, region), &at_box(b, region), tol, region),
        Ok(true)
    )
}

/// Plane `a` given by its point nearest the middle of `region`; any other surface, and a plane
/// with no direction, as it is.
fn at_box(a: &Analytic, region: &Extent3d) -> Analytic {
    match *a {
        Analytic::Plane { point, normal } => match unit(normal) {
            Some(n) => {
                let mid = region.mid();
                Analytic::Plane {
                    point: mid - n * (mid - point).dot(n),
                    normal,
                }
            }
            None => *a,
        },
        _ => *a,
    }
}

/// Whether surface `k` of `surfaces` is a full-round end: a cylinder tangent to two parallel
/// planes on opposite sides of its axis.
#[must_use]
pub fn full_round(surfaces: &[Option<Analytic>], k: usize) -> bool {
    let Some(Some(cylinder @ Analytic::Cylinder { origin, .. })) = surfaces.get(k) else {
        return false;
    };
    // each tangent plane as its unit normal and the side of the axis it lies on along it
    let planes: Vec<(Vec3, f64)> = surfaces
        .iter()
        .enumerate()
        .filter(|(j, _)| *j != k)
        .filter_map(|(_, s)| match s {
            Some(plane @ Analytic::Plane { normal, point }) if tangent(cylinder, plane) => {
                unit(*normal).map(|n| (n, (*point - *origin).dot(n)))
            }
            _ => None,
        })
        .collect();
    planes.iter().enumerate().any(|(i, &(a, side))| {
        planes.iter().skip(i + 1).any(|&(b, other)| {
            // b's offset along a: the planes are parallel, so the sign says which side
            let other = if a.dot(b) < 0.0 { -other } else { other };
            a.cross(b).length() < SQUARE && side * other < 0.0
        })
    })
}

/// `r`'s value, `None` where the kernel found no answer about the geometry ([`no_answer`]: no
/// closest point, a point off the face, a pole), and the error itself otherwise: a cancel, the
/// kernel's own fault and a call it doesn't support stop the query, never read as "no answer".
fn answer<T>(r: Result<T>) -> Result<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(e) if no_answer(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Whether `e` says the kernel found no answer about the geometry it was asked of (no closest
/// point, a point off the face, a zero normal at a pole, a region it can't classify), as a fact
/// of the face, rather than: a stop (a cancel or a spent budget); the kernel's own fault or a
/// part of the port not there yet ([`ErrorClass::Defect`], [`ErrorClass::PortFailure`]); a call
/// it doesn't support ([`SolidError::Unsupported`], such as a face use of unknown
/// orientation); or a dangling id ([`SolidError::NotFound`]).
fn no_answer(e: &SolidError) -> bool {
    !(e.is_cancelled()
        || matches!(e.class(), ErrorClass::Defect | ErrorClass::PortFailure)
        || matches!(
            e,
            SolidError::Unsupported { .. } | SolidError::NotFound { .. }
        ))
}

/// The outward unit normal of face `f` of `b` at `p`, a point of it (within the body's zone
/// tolerance and the face's own): exact, from the face's surface. `None` for a point off the
/// face, and where the kernel gives none (a pole, a face with material on both sides).
fn normal_at(k: &Kernel, b: &mut Brep, f: FaceId, p: Point3) -> Result<Option<Vec3>> {
    let tol = brep_zone_tol_3d(k, b, SmallTopoType::NormalSize);
    let Ok(face) = b.face(f) else { return Ok(None) };
    let face_tol = zone_tol3d(k, face.tolerance);
    let joined = xsect_tol_3d_from_zones(k, tol, face_tol);
    let within = if joined.is_finite() && joined >= tol {
        joined
    } else {
        tol
    };
    let Some(uv) = answer(face_parameters_at_point(k, b, f, p, within))?.flatten() else {
        return Ok(None);
    };
    let Some(fu) = answer(outer_faceuse(b, f))?.flatten() else {
        return Ok(None);
    };
    Ok(answer(face_normal_at_uv(k, b, f, uv, fu))?.map(|n| n.value))
}

/// A point of face `f` of `b` and the outward normal there, both exact: the face's point
/// nearest `near`, by the kernel's minimum-distance solve. `None` where the kernel can't say.
fn normal_near(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    near: Point3,
) -> Result<Option<(Point3, Vec3)>> {
    let Some(found) = answer(closest_to_members(
        k,
        b,
        BrepId::from_index(0),
        &[f],
        &[],
        Probe::Point(near),
    ))?
    else {
        return Ok(None);
    };
    let at = found.on_members;
    Ok(normal_at(k, b, f, at)?.map(|normal| (at, normal)))
}

/// The kernel's proved interval of the angle between `p` and face `f`'s outward normals.
fn interval(k: &Kernel, b: &mut Brep, f: FaceId, p: Vec3) -> Result<Option<[f64; 2]>> {
    let Some(fu) = answer(outer_faceuse(b, f))?.flatten() else {
        return Ok(None);
    };
    normal_angle_interval(k, b, f, fu, p)
}

/// Whether faces `f` and `g` of `b` share an edge.
fn share_an_edge(b: &Brep, f: FaceId, g: FaceId) -> Result<bool> {
    let mine = face_edges(b, f)?;
    Ok(face_edges(b, g)?.iter().any(|e| mine.contains(e)))
}

/// Whether face `f`, on the plane through `point`, faces back at the plane `pull` starts from
/// with material between them ([`Catch::Overhang`]).
fn overhangs(k: &mut Kernel, b: &mut Brep, f: FaceId, point: Point3, pull: &Pull) -> Result<bool> {
    let p = pull.direction;
    let Some((at, outward)) = normal_near(k, b, f, point)? else {
        return Ok(false);
    };
    if outward.dot(p) > -1.0 + SQUARE {
        return Ok(false);
    }
    // the face must lie on the pull's side of the plane, off it
    if pull.height(at) <= pull.on_plane {
        return Ok(false);
    }
    let eps = (pull.size * 1e-6).max(1e-6);
    let Ok(ray) = Ray::new(at - p * eps, -p) else {
        return Ok(false);
    };
    let Some(hits) = answer(face_hits(k, b, ray))? else {
        return Ok(false);
    };
    // A floor counts wherever the ray meets it between the face and the plane: judged by its
    // height above the plane, not by its distance from the ray's start (which lies `eps` under
    // the face, so a floor just under the face is close to it, and one just behind the plane
    // is still short of the face's own height).
    for h in hits {
        if h.distance > 0.0
            && pull.height(h.point) > pull.on_plane
            && normal_at(k, b, h.face, h.point)?.is_some_and(|n| n.dot(p) > 1e-6)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// For face `f` on the cylinder (`origin`, `axis`, `radius`) whose axis is square to the pull:
/// a hole or an inside round (the material lies outside it), or an outside cylinder with part
/// of it facing straight back at the plane ([`Catch`]).
fn across_the_pull(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    (origin, axis, radius): (Point3, Vec3, f64),
    p: Vec3,
) -> Result<Catch> {
    let Some(axis) = unit(axis) else {
        return Ok(Catch::Free);
    };
    let Some((at, normal)) = normal_near(k, b, f, origin)? else {
        return Ok(Catch::Free);
    };
    let off = at - origin;
    let out = off - axis * off.dot(axis);
    let facing = normal.dot(out);
    if facing < 0.0 {
        return Ok(Catch::Hole);
    }
    let cross = p - axis * p.dot(axis);
    let len = cross.length();
    if !(facing > 0.0 && len > 0.0) {
        return Ok(Catch::Free);
    }
    let back = origin + axis * off.dot(axis) - cross * (radius / len);
    let Some((on, n)) = normal_near(k, b, f, back)? else {
        return Ok(Catch::Free);
    };
    Ok(
        if (on - back).length() < 1e-7 * radius.max(1.0) && n.dot(p) < 0.0 {
            Catch::FacesBack
        } else {
            Catch::Free
        },
    )
}

/// The facts about each face of `faces` (the body's faces in the record's order) against
/// `pull`, in that order ([`FaceFacts`]).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a pull with no direction, a number that is not finite, or
/// a negative size or distance from the plane; a cancelled call, and those of the kernel's
/// proved normal-angle interval ([`normal_angle_interval`]), of the body's box
/// ([`brep_bounding_box`]) and of the faces' edges, other than where the kernel finds no
/// answer about the geometry (then the fact reads as none: for the box, no face has a plane
/// id).
pub fn faces_on_side(
    k: &mut Kernel,
    b: &mut Brep,
    faces: &[Face],
    pull: &Pull,
) -> Result<Vec<FaceFacts>> {
    let Some(pull) = pull.unit() else {
        return Err(SolidError::invalid_input(
            OP,
            "a pull with no direction or a number not finite",
        ));
    };
    let pull = &pull;
    let p = pull.direction;
    // how far apart two faces may be and still lie on one plane: the record's tangency scale,
    // from the body's size rather than its place
    let plane_tol = 1e-7 * pull.size.max(1.0);
    // the box the faces' planes are compared over; with none, no face shares a plane id
    let region = answer(brep_bounding_box(k, b, false))?;
    let surfaces: Vec<Option<Analytic>> = faces.iter().map(|f| f.surface).collect();
    let mut out = Vec::new();
    for (i, face) in faces.iter().enumerate() {
        let surface = face.surface.as_ref();
        let lie = lie(surface, pull);
        let normals = interval(k, b, face.face, p)?;
        let catch = match surface {
            Some(&Analytic::Plane { point, .. })
                if lie == Lie::Across && overhangs(k, b, face.face, point, pull)? =>
            {
                Catch::Overhang
            }
            Some(&Analytic::Cylinder {
                origin,
                axis,
                radius,
            }) if across(axis, p) => across_the_pull(k, b, face.face, (origin, axis, radius), p)?,
            _ => Catch::Free,
        };
        let mut tangents = Vec::new();
        if let Some(a) = surface {
            for (j, other) in faces.iter().enumerate() {
                if j == i || !other.surface.as_ref().is_some_and(|s| tangent(a, s)) {
                    continue;
                }
                tangents.push(Tangent {
                    face: j,
                    shares_edge: share_an_edge(b, face.face, other.face)?,
                });
            }
        }
        let plane = match (surface, region.as_ref()) {
            (Some(a @ Analytic::Plane { .. }), Some(region)) => faces.iter().position(|g| {
                matches!(&g.surface, Some(other @ Analytic::Plane { .. }) if same_plane(a, other, plane_tol, region))
            }),
            _ => None,
        };
        out.push(FaceFacts {
            lie,
            shape: shape(surface),
            normals,
            catch,
            tangent: tangents,
            plane,
            full_round: full_round(&surfaces, i),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn xy() -> Pull {
        Pull {
            origin: Vec3::new(0.0, 0.0, 0.0),
            direction: Vec3::new(0.0, 0.0, 1.0),
            on_plane: 1e-9,
            size: 10.0,
        }
    }

    fn plane(normal: [f64; 3], point: [f64; 3]) -> Analytic {
        Analytic::Plane {
            normal: Vec3::from_array(normal),
            point: Vec3::from_array(point),
        }
    }

    fn cylinder(origin: [f64; 3], axis: [f64; 3], radius: f64) -> Analytic {
        Analytic::Cylinder {
            origin: Vec3::from_array(origin),
            axis: Vec3::from_array(axis),
            radius,
        }
    }

    /// Planes along the pull, across it and at a slant, either normal's sense.
    #[test]
    fn planes_lie_along_across_or_at_a_slant() {
        let pull = xy();
        let lie = |s: Option<Analytic>| lie(s.as_ref(), &pull);
        assert_eq!(
            lie(Some(plane([1.0, 0.0, 0.0], [5.0, 0.0, 0.0]))),
            Lie::Along
        );
        assert_eq!(
            lie(Some(plane([0.0, 0.0, 1.0], [0.0, 0.0, 5.0]))),
            Lie::Across
        );
        assert_eq!(
            lie(Some(plane([0.0, 0.0, -1.0], [0.0, 0.0, 5.0]))),
            Lie::Across
        );
        assert_eq!(
            lie(Some(plane([0.6, 0.0, 0.8], [0.0, 0.0, 0.0]))),
            Lie::Other
        );
    }

    /// Rounds about the pull lie along it, rounds cut through their axis or centre by the plane
    /// are cut through it, a cylinder across the pull off the plane lies across, and a surface
    /// with no analytic form is other.
    #[test]
    fn rounds_lie_along_the_pull_cut_through_their_axis_or_across() {
        let pull = xy();
        let lie = |s: Option<Analytic>| lie(s.as_ref(), &pull);
        assert_eq!(
            lie(Some(cylinder([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 3.0))),
            Lie::Along
        );
        assert_eq!(
            lie(Some(cylinder([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], 3.0))),
            Lie::CutThroughAxis
        );
        assert_eq!(
            lie(Some(cylinder([0.0, 0.0, 5.0], [1.0, 0.0, 0.0], 3.0))),
            Lie::RoundAcross
        );
        let ball = Some(Analytic::Sphere {
            centre: Vec3::new(0.0, 0.0, 0.0),
            radius: 2.0,
        });
        assert_eq!(lie(ball), Lie::CutThroughAxis);
        assert_eq!(lie(None), Lie::Other);
    }

    /// A cylinder tangent to two parallel planes on opposite sides of its axis is a full-round
    /// end, whichever way their normals are stored; one between two planes at an angle is a
    /// corner round.
    #[test]
    fn a_cylinder_between_two_opposite_planes_is_a_full_round_end() {
        let end = Some(cylinder([0.0, 0.0, 0.0], [0.0, 1.0, 0.0], 2.0));
        let below = Some(plane([0.0, 0.0, -1.0], [0.0, 0.0, -2.0]));
        let above = Some(plane([0.0, 0.0, 1.0], [0.0, 0.0, 2.0]));
        let above_flipped = Some(plane([0.0, 0.0, -1.0], [0.0, 0.0, 2.0]));
        let beside = Some(plane([1.0, 0.0, 0.0], [2.0, 0.0, 0.0]));
        assert!(full_round(&[end, below, above], 0));
        assert!(full_round(&[end, below, above_flipped], 0));
        assert!(!full_round(&[end, below, beside], 0), "a corner round");
    }

    /// Planes in the plane the pull starts from are counted, either normal's sense.
    #[test]
    fn faces_on_plane_counts_planes_lying_in_it() {
        let on = Some(plane([0.0, 0.0, -1.0], [3.0, 1.0, 0.0]));
        let off = Some(plane([0.0, 0.0, 1.0], [0.0, 0.0, 4.0]));
        assert_eq!(faces_on_plane(&[on, off], &xy()), Some(1));
        let none = Pull {
            direction: Vec3::new(0.0, 0.0, 0.0),
            ..xy()
        };
        assert_eq!(faces_on_plane(&[on, off], &none), None, "no direction");
        // with no tolerance, a face exactly on the plane still lies in it, and an axis exactly
        // in it still has the plane cut through it
        let exact = Pull {
            on_plane: 0.0,
            ..xy()
        };
        assert_eq!(faces_on_plane(&[on, off], &exact), Some(1));
        let lying = Some(cylinder([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], 3.0));
        assert_eq!(lie(lying.as_ref(), &exact), Lie::CutThroughAxis);
    }

    /// Tangency: a cylinder and a plane along its side, a torus and the coaxial cylinder its
    /// tube meets, and a torus and a plane touching its tube; and two pieces of one plane are
    /// one plane.
    #[test]
    fn tangent_surfaces_and_one_plane_in_pieces() {
        let side = cylinder([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 3.0);
        let flat = plane([1.0, 0.0, 0.0], [3.0, 7.0, 0.0]);
        let torus = Analytic::Torus {
            centre: Vec3::new(0.0, 0.0, 5.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            major: 2.0,
            minor: 1.0,
        };
        let top = plane([0.0, 0.0, 1.0], [0.0, 0.0, 6.0]);
        assert!(tangent(&side, &flat) && tangent(&flat, &side));
        assert!(tangent(&torus, &side) && tangent(&side, &torus));
        assert!(tangent(&torus, &top) && tangent(&top, &torus));
        assert!(!tangent(&flat, &top));
        let tol = 1e-6;
        let around = |centre: [f64; 3], half: f64| {
            let c = Vec3::new(centre[0], centre[1], centre[2]);
            let h = Vec3::new(half, half, half);
            Extent3d::from_points(c - h, c + h)
        };
        let small = around([0.0, 0.0, 6.0], 10.0);
        assert!(same_plane(
            &plane([0.0, 0.0, 1.0], [0.0, 0.0, 6.0]),
            &plane([0.0, 0.0, -1.0], [4.0, 2.0, 6.0]),
            tol,
            &small
        ));
        assert!(!same_plane(
            &plane([0.0, 0.0, 1.0], [0.0, 0.0, 6.0]),
            &plane([0.0, 0.0, 1.0], [0.0, 0.0, 5.0]),
            tol,
            &small
        ));
        // the same two pairs far from the origin: one plane stays one, 1 mm apart stays two, and
        // 0.05 mm apart is two planes too
        let far = 1e8;
        let distant = around([0.0, 0.0, far], 10.0);
        assert!(same_plane(
            &plane([0.0, 0.0, 1.0], [0.0, 0.0, far]),
            &plane([0.0, 0.0, 1.0], [3.0, 1.0, far]),
            tol,
            &distant
        ));
        assert!(!same_plane(
            &plane([0.0, 0.0, 1.0], [0.0, 0.0, far]),
            &plane([0.0, 0.0, 1.0], [0.0, 0.0, far + 1.0]),
            tol,
            &distant
        ));
        assert!(!same_plane(
            &plane([0.0, 0.0, 1.0], [0.0, 0.0, 1e6]),
            &plane([0.0, 0.0, 1.0], [0.0, 0.0, 1e6 + 0.05]),
            tol,
            &around([0.0, 0.0, 1e6], 10.0)
        ));
        // two planes through one point, 5e-7 rad apart: 5e-4 mm apart at the corners of a box
        // 2 m across, so one plane at a tolerance just above that and two just below it; over a
        // box 20 mm across they are 5e-6 mm apart
        let tilted = plane([5e-7, 0.0, 1.0], [0.0, 0.0, 6.0]);
        let level = plane([0.0, 0.0, 1.0], [0.0, 0.0, 6.0]);
        let wide = around([0.0, 0.0, 6.0], 1000.0);
        assert!(same_plane(&level, &tilted, 5.1e-4, &wide));
        assert!(!same_plane(&level, &tilted, 4.9e-4, &wide));
        assert!(same_plane(&level, &tilted, 5.1e-6, &small));
        assert!(!same_plane(&level, &tilted, 4.9e-6, &small));
        // one plane given by two points a billion millimetres from a box 20 mm across, as the
        // foot of the world origin can be: still one plane at a tolerance of 1e-6 mm, which the
        // rounding of those far points alone (about 6e-6 mm) would spend; 2e-6 mm apart is two
        let foot = plane([0.0, 0.0, 1.0], [-1e9, 0.0, 6.0]);
        let other = plane([0.0, 0.0, 1.0], [0.0, 1e9, 6.0]);
        assert!(same_plane(&foot, &other, 1e-6, &small));
        assert!(!same_plane(
            &foot,
            &plane([0.0, 0.0, 1.0], [0.0, 1e9, 6.000_002]),
            1e-6,
            &small
        ));
    }

    /// A missing answer about the geometry reads as none; a cancel, a call the kernel doesn't
    /// support (an unknown face-use orientation) and a dangling id are passed on as errors.
    #[test]
    fn only_a_missing_answer_reads_as_none() {
        let off_face: Result<()> = Err(SolidError::invalid_input("test", "a point off the face"));
        assert!(matches!(answer(off_face), Ok(None)));
        let fine: Result<u8> = Ok(3);
        assert!(matches!(answer(fine), Ok(Some(3))));
        for e in [
            SolidError::cancelled("test"),
            SolidError::Unsupported {
                operation: "test",
                reason: "an unknown face-use orientation",
            },
        ] {
            let r: Result<()> = Err(e);
            assert!(answer(r).is_err());
        }
    }
}
