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
//! the plane and the pull ([`Pull`]). [`faces_on_side`] reads the body too, [`faces_on_plane`]
//! its box; [`lie`] and [`full_round`] read the surfaces alone. [`normals_past`] asks, face by
//! face, whether a face's normals truly turn past an angle from the pull somewhere on it, and
//! [`leans_back`] whether a round face, whose range of normals does not say, leans back.
//!
//! Upstream: none (not in SMLib).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`faces_on_side`], [`FaceFacts`], [`Catch`], [`Tangent`], [`Pull`], [`Face`] | (none) |
//! | [`lie`], [`Lie`], [`Shape`], [`faces_on_plane`], [`faces_in_plane`], [`InPlane`], [`full_round`] | (none) |
//! | [`normals_past`], [`leans_back`] | (none) |
//!
//! Deviations: no upstream counterpart.

use crate::error::ErrorClass;
use crate::geom::extent3d::Extent3d;
use crate::geom::tol::{brep_zone_tol_3d, xsect_tol_3d_from_zones, zone_tol3d, SmallTopoType};
use crate::math::det;
use crate::query::api_queries::{
    brep_bounding_box, closest_to_members, face_normal_at_uv, face_parameters_at_point, Probe,
};
use crate::query::brep::{face_hits, Ray};
use crate::query::face_normal_angle::{
    normal_angle_interval_on_arc, normal_angle_interval_on_rounds, normal_angle_past, NormalPast,
};
use crate::query::same_surface::{same_surface, Analytic};
use crate::topology::face::p2::outer_faceuse;
use crate::topology::face::p4::TrimmedFace;
use crate::topology::topology_traverser::face_edges;
use crate::topology::FaceuseId;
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
    /// A cylinder, cone or torus whose axis lies in the plane, a torus about an axis along the
    /// pull centred on the plane (cut along its tube's core circle) with its material inside its
    /// tube, or a sphere centred on it: the plane cuts it through its axis or centre, so its two
    /// halves pull apart freely. ([`lie`] reads the surface alone, so it gives this for such a
    /// torus whatever side its material is on; [`faces_on_side`] reads the material too.)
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
/// square to the pull, and a cylinder whose axis is square to it or at a slant to it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Catch {
    /// Nothing found.
    Free,
    /// A plane square to the pull that faces back at the plane with material between them:
    /// the top of a window through a wall. A ray from the face straight toward the plane meets
    /// a face that looks back up at it (a floor) under it and before the plane. A face open to
    /// the plane, like the ceiling of a pocket cut from the parting face, meets none. One ray,
    /// from the face's point nearest its plane's recorded point: a face only partly over
    /// material can be missed.
    Overhang,
    /// A cylinder whose axis is square to the pull or at a slant to it, with the material
    /// outside it: a hole or an inside round not square to the parting plane; or a cone, torus or
    /// sphere the plane cuts through its axis or centre with the material outside it (a torus
    /// about an axis in the plane: one about the pull with its material outside its tube is
    /// [`Lie::Other`] and caught by nothing, as [`faces_on_side`] reads it).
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
    /// normals and the pull ([`normal_angle_interval_on_arc`]); `None` where none is proved.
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
    /// A cylinder tangent to two parallel planes on opposite sides of it that it meets along
    /// edges, itself or with the other pieces of its surface (a round split at its seam): a
    /// full-round end, not a corner round between two faces at an angle.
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

/// `v` scaled to length 1, `None` with no length or a number not finite: scaled by its largest
/// coordinate first ([`Vec3::length_and_unit`]), so a direction as short as `(0, 0, 1e-200)` is
/// still a direction.
fn unit(v: Vec3) -> Option<Vec3> {
    v.length_and_unit().map(|(_, u)| u)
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
        // a torus about an axis along the pull, centred on the plane: the plane cuts its tube
        // along its core circle (a revolved bend parted through its middle), so each half's
        // normals turn from square to the pull at the cut to along it, as a cylinder's do cut
        // through its axis
        Some(&Analytic::Torus { centre, axis, .. }) if along(axis, n) && pull.on(centre) => {
            Lie::CutThroughAxis
        }
        Some(&Analytic::Sphere { centre, .. }) if pull.on(centre) => Lie::CutThroughAxis,
        _ => Lie::Other,
    }
}

/// How many of `surfaces` are planes lying in the plane `pull` starts from, within the pull's
/// distance from the plane everywhere inside `region` (the body's box), as [`same_plane`]
/// compares two planes: a plane at a slant to it is not in it however close one of its points
/// is. A plane is surely in it only within its rounding, which grows with the distance from its
/// given point (and the pull's origin) to the box: at more than some 1e5 times the body's size
/// from the box, at the parting plane's tolerance of 1e-9 times the size, no face is counted.
/// `None` for a pull with no direction or a number that is not finite, as [`faces_on_side`]
/// refuses it.
#[must_use]
pub fn faces_on_plane(
    surfaces: &[Option<Analytic>],
    pull: &Pull,
    region: &Extent3d,
) -> Option<usize> {
    let pull = pull.unit()?;
    let parting = Analytic::Plane {
        point: pull.origin,
        normal: pull.direction,
    };
    let count = surfaces
        .iter()
        .filter(|s| match s {
            Some(plane @ Analytic::Plane { .. }) => {
                same_plane(plane, &parting, pull.on_plane, region)
            }
            _ => false,
        })
        .count();
    Some(count)
}

/// The faces of a body in the plane a pull starts from ([`faces_in_plane`]), by the way each
/// faces: its outward normal along the pull (a face of the side behind the plane, looking across
/// it), against it (a face of the side the pull leaves from), or not read (no normal found where
/// it was asked).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InPlane {
    /// Faces whose outward normal looks along the pull.
    pub along: usize,
    /// Faces whose outward normal looks against it.
    pub against: usize,
    /// Faces in the plane whose outward normal the kernel gave no answer for.
    pub unread: usize,
}

impl InPlane {
    /// Every face in the plane.
    #[must_use]
    pub const fn count(&self) -> usize {
        self.along + self.against + self.unread
    }
}

/// Whether each face of `faces` has an outward normal that turns more than `angle` (radians,
/// within `0..=pi`) from `direction` anywhere on it, with a point where it does, in order
/// ([`normal_angle_past`]): for telling a face that truly leans back past a threshold (a point
/// of it does, proved) from one whose proved interval only reaches past it. `None` for a face
/// where neither is proved or whose outer use is unknown. A cancel stops it between faces.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a direction with no length, an angle outside `0..=pi` or
/// a number that is not finite; a cancel, and those of [`normal_angle_past`].
pub fn normals_past(
    k: &mut Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    direction: Vec3,
    angle: f64,
) -> Result<Vec<Option<NormalPast>>> {
    // any length, however small: only its sense counts ([`normal_angle_past`] scales it)
    let finite = direction.x.is_finite() && direction.y.is_finite() && direction.z.is_finite();
    let some = direction.x != 0.0 || direction.y != 0.0 || direction.z != 0.0;
    if !(finite && some && angle.is_finite() && (0.0..=core::f64::consts::PI).contains(&angle)) {
        return Err(SolidError::invalid_input(
            OP,
            "a direction with no length, an angle outside a half turn, or a number not finite",
        ));
    }
    let mut out = Vec::new();
    for &f in faces {
        k.check_cancelled(OP)?;
        let Some(fu) = answer(outer_faceuse(b, f))?.flatten() else {
            out.push(None);
            continue;
        };
        out.push(normal_angle_past(k, b, f, fu, direction, angle)?);
    }
    Ok(out)
}

/// Whether `face` leans back against a move along `direction` by more than `slack` (radians past
/// square, below a quarter turn) anywhere on it, for a face whose range of normals does not say:
/// the rounds and corners of a filleted part, a ball. `true` is proved by a point of the face,
/// `false` by its range of normals or, on a ball, by its ends along the move. `None` where
/// neither is proved or its outer use is unknown.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a direction with no length or not finite, or a slack that is
/// not in `0..pi/2`; a cancel, and the kernel's own faults ([`no_answer`] says which).
pub fn leans_back(
    k: &mut Kernel,
    b: &mut Brep,
    face: &Face,
    direction: Vec3,
    slack: f64,
) -> Result<Option<bool>> {
    let quarter = core::f64::consts::FRAC_PI_2;
    let Some(away) = unit(direction).filter(|_| (0.0..quarter).contains(&slack)) else {
        return Err(SolidError::invalid_input(
            OP,
            "a direction with no length, or a slack outside a quarter turn",
        ));
    };
    k.check_cancelled(OP)?;
    let f = face.face;
    let Some(fu) = answer(outer_faceuse(b, f))?.flatten() else {
        return Ok(None);
    };
    if let Some([least, most]) =
        answer(normal_angle_interval_on_rounds(k, b, f, fu, away))?.flatten()
    {
        if most <= quarter + slack {
            return Ok(Some(false));
        }
        if least > quarter + slack {
            return Ok(Some(true));
        }
    }
    // Points of the face itself, with the normals of its exact surface: one that leans back is
    // proof. Four on each of eight lines leave no gap of a quarter turn on a ball.
    let limit = -det::sin(slack);
    let Some(samples) = answer(lined_samples(k, b, f, fu))? else {
        return Ok(None);
    };
    if samples.iter().any(|(_, normal)| normal.dot(away) < limit) {
        return Ok(Some(true));
    }
    // On a ball the lean goes with the height over its centre. Its least is on the face's edges,
    // or at the ball's own end, and a face that holds the end holds the half ball round it,
    // which the points above would have found.
    let (Some(Analytic::Sphere { centre, radius }), Some((point, normal))) =
        (face.surface, samples.first())
    else {
        return Ok(None);
    };
    let outward = normal.dot(*point - centre).signum();
    let edges = face_edges(b, f)?;
    if edges.is_empty() {
        return Ok(None);
    }
    for e in edges {
        k.check_cancelled(OP)?;
        let edge = b.edge(e)?;
        let Some(curve) = edge.curve.as_ref() else {
            return Ok(None);
        };
        let Some(ends) = answer(curve.directional_ends(k, &edge.interval, away))? else {
            return Ok(None);
        };
        if ends
            .iter()
            .any(|end| outward * (*end - centre).dot(away) < limit * radius)
        {
            return Ok(Some(true));
        }
    }
    Ok(Some(false))
}

/// Points of face `f` with its outward unit normals there: four on each span of eight lines
/// across it. A line or a point the kernel gives no answer for is left out.
fn lined_samples(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    fu: FaceuseId,
) -> Result<Vec<(Point3, Vec3)>> {
    let mut face = TrimmedFace::new(k, b, f, fu)?;
    let [[u0, u1], _] = face.uv_bounds();
    let mut samples = Vec::new();
    for i in 0..8 {
        let u = u0 + (u1 - u0) * (f64::from(i) + 0.5) / 8.0;
        for [v0, v1] in answer(face.v_spans(u))?.unwrap_or_default() {
            for j in 0..4 {
                let v = v0 + (v1 - v0) * (f64::from(j) + 0.5) / 4.0;
                if let Some(at) = answer(face.sample([u, v]))? {
                    samples.push((at.point, at.normal));
                }
            }
        }
    }
    Ok(samples)
}

/// The faces of `faces` (a body's, with their surfaces) in the plane `pull` starts from, as
/// [`faces_on_plane`] finds them over the body's box, by the way each faces ([`InPlane`]): its
/// outward normal at its point nearest its plane's given point, exactly from its surface. `None`
/// for a pull with no direction or a number that is not finite. A cancel stops it between
/// faces.
///
/// # Errors
///
/// Those of the body's box ([`brep_bounding_box`]), of the closest point and normal on a face
/// (where the kernel finds no answer about the geometry, the face is [`InPlane::unread`]), and a
/// cancel.
pub fn faces_in_plane(
    k: &mut Kernel,
    b: &mut Brep,
    faces: &[Face],
    pull: &Pull,
) -> Result<Option<InPlane>> {
    let Some(pull) = pull.unit() else {
        return Ok(None);
    };
    let region = brep_bounding_box(k, b, false)?;
    let parting = Analytic::Plane {
        point: pull.origin,
        normal: pull.direction,
    };
    let mut out = InPlane::default();
    for face in faces {
        k.check_cancelled(OP)?;
        let Some(plane @ Analytic::Plane { point, .. }) = face.surface.as_ref() else {
            continue;
        };
        if !same_plane(plane, &parting, pull.on_plane, &region) {
            continue;
        }
        let along = normal_near(k, b, face.face, *point)?.map(|(_, n)| n.dot(pull.direction));
        match along {
            Some(d) if d > 0.0 => out.along += 1,
            Some(d) if d < 0.0 => out.against += 1,
            _ => out.unread += 1,
        }
    }
    Ok(Some(out))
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
/// over a large body however close they are at one point. That rounding grows with the
/// distance from each plane's given point to the box: a plane given by a point far from the
/// body (the foot of the world origin) is known there only to that, so two such planes are one
/// only when they surely are, and are otherwise two (a body some 1e7 times its size from the
/// origin). A plane [`same_surface`] refuses (a zero normal, a number not finite) is one plane
/// with no other.
fn same_plane(a: &Analytic, b: &Analytic, tol: f64, region: &Extent3d) -> bool {
    matches!(same_surface(a, b, tol, region), Ok(true))
}

/// Each of `surfaces`' group of faces on one plane, by the group's first face; `None` for a
/// surface that is not a plane. A face joins the first group whose first face's plane it lies on
/// within `tol` over `region` ([`same_plane`]), and starts a group of its own otherwise, so every
/// face of a group lies on its first face's plane, whatever the order of the faces: two faces
/// of one group are at most twice `tol` apart, never a chain of near matches drifting further.
/// A cancel stops it between faces.
fn plane_groups(
    k: &Kernel,
    surfaces: &[Option<Analytic>],
    tol: f64,
    region: &Extent3d,
) -> Result<Vec<Option<usize>>> {
    let mut firsts: Vec<usize> = Vec::new();
    let mut out = Vec::new();
    for (i, s) in surfaces.iter().enumerate() {
        k.check_cancelled(OP)?;
        let Some(a @ Analytic::Plane { .. }) = s else {
            out.push(None);
            continue;
        };
        let group = firsts.iter().copied().find(
            |&g| matches!(surfaces.get(g), Some(Some(first)) if same_plane(a, first, tol, region)),
        );
        out.push(Some(group.unwrap_or_else(|| {
            firsts.push(i);
            i
        })));
    }
    Ok(out)
}

/// `surfaces` with only face `i` and the faces it meets along an edge among `tangents` (the
/// rest `None`): what [`full_round`] reads for face `i`, so a plane tangent to its surface
/// elsewhere on the body is no end of it.
fn met(surfaces: &[Option<Analytic>], i: usize, tangents: &[Tangent]) -> Vec<Option<Analytic>> {
    surfaces
        .iter()
        .enumerate()
        .map(|(j, s)| {
            let meets = j == i || tangents.iter().any(|t| t.face == j && t.shares_edge);
            if meets {
                *s
            } else {
                None
            }
        })
        .collect()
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
pub fn normal_at(k: &Kernel, b: &mut Brep, f: FaceId, p: Point3) -> Result<Option<Vec3>> {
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
    normal_angle_interval_on_arc(k, b, f, fu, p)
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
    // The ray starts on the face itself, so a floor however close under it is ahead of it. The
    // face's own surface faces back at the plane, so the floor test below (a normal facing up)
    // never takes it. Where the start lies on the face's edge, the faces meeting there are hits
    // at the same point and distance as the face's own ([`face_hits`]), however exactly it was
    // solved: a hit counts only past the face's own, by `touch` (the body's scale for a point on
    // two faces at once), so they never read as a floor under it.
    let touch = (pull.size * 1e-9).max(1e-9);
    let Ok(ray) = Ray::new(at, -p) else {
        return Ok(false);
    };
    let Some(hits) = answer(face_hits(k, b, ray))? else {
        return Ok(false);
    };
    // the face's own hit, where the ray starts (a plane is met once)
    let own = hits
        .iter()
        .filter(|h| h.face == f)
        .map(|h| h.distance)
        .fold(0.0_f64, f64::max);
    // A floor counts wherever the ray meets it between the face and the plane: judged by its
    // height above the plane, so one just behind the plane is not a floor.
    for h in hits {
        if h.distance > own + touch
            && h.face != f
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

/// For face `f` on the cylinder (`origin`, `axis`) whose axis runs at a slant to the pull (neither
/// along nor square to it): a hole or an inside round ([`Catch::Hole`], the material outside it),
/// else nothing found. Also read for a cone about its apex whose axis the parting plane holds: the
/// outward normal at a point of the face pointing toward the axis.
fn slanted_hole(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    (origin, axis): (Point3, Vec3),
) -> Result<Catch> {
    let Some(axis) = unit(axis) else {
        return Ok(Catch::Free);
    };
    let Some((at, normal)) = normal_near(k, b, f, origin)? else {
        return Ok(Catch::Free);
    };
    let off = at - origin;
    let out = off - axis * off.dot(axis);
    Ok(if normal.dot(out) < 0.0 {
        Catch::Hole
    } else {
        Catch::Free
    })
}

/// For face `f` on the torus (`centre`, `axis` along the pull, `major` its ring's radius): an inside round
/// ([`Catch::Hole`], the material outside its tube: a groove, a round on an inside edge), from the
/// outward normal at a point of it against the direction from the tube's core circle to it; else
/// nothing found.
fn inside_torus(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    (centre, axis, major): (Point3, Vec3, f64),
) -> Result<Catch> {
    let Some(axis) = unit(axis) else {
        return Ok(Catch::Free);
    };
    let Some((at, normal)) = normal_near(k, b, f, centre)? else {
        return Ok(Catch::Free);
    };
    let off = at - centre;
    let Some(round) = unit(off - axis * off.dot(axis)) else {
        return Ok(Catch::Free);
    };
    let core = centre + round * major;
    Ok(if normal.dot(at - core) < 0.0 {
        Catch::Hole
    } else {
        Catch::Free
    })
}

/// For face `f` on the torus (`centre`, `axis` in the parting plane, `major` and `minor` its
/// radii): a hole ([`Catch::Hole`]) where its outward normal turns toward the axis, more than
/// square to it by [`SQUARE`], at the face's point nearest the axis or at its point farthest from
/// it (toward the first); else nothing found. Each half draws where the normal points away from
/// the axis, as a cylinder's does, whatever side of the tube the material is on (a groove on a
/// shaft draws; a round inside a bore doesn't). Two points, as a round's tangent edge, where the
/// normal is square to the axis, can be either one: a round on a shaft's end edge is nearest the
/// axis there and farthest from it on the shaft's side.
fn torus_about_an_axis_in_the_plane(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    (centre, axis, major, minor): (Point3, Vec3, f64, f64),
) -> Result<Catch> {
    let Some(axis) = unit(axis) else {
        return Ok(Catch::Free);
    };
    // the direction out from the axis at `at`, and whether `normal` there leans toward the axis
    let out = |at: Point3| {
        let off = at - centre;
        unit(off - axis * off.dot(axis))
    };
    let leans_in = |at: Point3, normal: Vec3| out(at).is_some_and(|o| normal.dot(o) < -SQUARE);
    let Some((at, normal)) = normal_near(k, b, f, centre)? else {
        return Ok(Catch::Free);
    };
    if leans_in(at, normal) {
        return Ok(Catch::Hole);
    }
    let Some(way) = out(at) else {
        return Ok(Catch::Free);
    };
    // well outside the ring, along the axis where `at` is and out the way it lies
    let reach = 4.0 * (major.abs() + minor.abs());
    if !reach.is_finite() {
        return Ok(Catch::Free);
    }
    let far = centre + axis * (at - centre).dot(axis) + way * reach;
    let Some((at, normal)) = normal_near(k, b, f, far)? else {
        return Ok(Catch::Free);
    };
    Ok(if leans_in(at, normal) {
        Catch::Hole
    } else {
        Catch::Free
    })
}

/// For face `f` on the sphere about `centre`: a hollow ([`Catch::Hole`], the material outside
/// it), from the outward normal at a point of it against the direction from the centre to it;
/// else nothing found.
fn inside_sphere(k: &mut Kernel, b: &mut Brep, f: FaceId, centre: Point3) -> Result<Catch> {
    let Some((at, normal)) = normal_near(k, b, f, centre)? else {
        return Ok(Catch::Free);
    };
    Ok(if normal.dot(at - centre) < 0.0 {
        Catch::Hole
    } else {
        Catch::Free
    })
}

/// The facts about each face of `faces` (the body's faces in the record's order) against
/// `pull`, in that order ([`FaceFacts`]).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a pull with no direction, a number that is not finite, or
/// a negative size or distance from the plane; a cancelled call, and those of the kernel's
/// proved normal-angle interval ([`normal_angle_interval_on_arc`]), of the body's box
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
    let planes = match region.as_ref() {
        Some(region) => plane_groups(k, &surfaces, plane_tol, region)?,
        None => vec![None; surfaces.len()],
    };
    let mut out = Vec::new();
    for (i, face) in faces.iter().enumerate() {
        // the pair scans below are over every face: a cancel stops them between faces
        k.check_cancelled(OP)?;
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
            Some(&Analytic::Cylinder { origin, axis, .. }) if !along(axis, p) => {
                slanted_hole(k, b, face.face, (origin, axis))?
            }
            // a cone, torus or sphere the plane cuts through its axis or centre: a hole or an
            // inside round (the material outside it) leans back at the plane on each side, so it
            // has no natural draft (#35612 QA)
            Some(&Analytic::Cone { apex, axis, .. }) if lie == Lie::CutThroughAxis => {
                slanted_hole(k, b, face.face, (apex, axis))?
            }
            // A torus about an axis along the pull (a ring lying in the plane) leans back where
            // its material is outside its tube; one about an axis in the plane (a groove on a
            // shaft parted through its axis, a shoulder's round) leans back where its normal
            // points toward that axis, as a cylinder's does, whatever side of its tube the
            // material is on: a groove on a shaft draws, a round inside a bore doesn't.
            Some(&Analytic::Torus {
                centre,
                axis,
                major,
                minor,
            }) if lie == Lie::CutThroughAxis => {
                if along(axis, p) {
                    inside_torus(k, b, face.face, (centre, axis, major))?
                } else {
                    torus_about_an_axis_in_the_plane(k, b, face.face, (centre, axis, major, minor))?
                }
            }
            Some(&Analytic::Sphere { centre, .. }) if lie == Lie::CutThroughAxis => {
                inside_sphere(k, b, face.face, centre)?
            }
            _ => Catch::Free,
        };
        // A torus about an axis along the pull, centred on the plane, with its material outside
        // its tube (a groove round a post, the inside of a ring), leans back at the plane on each
        // side, and no core along an axis frees it: its halves don't pull apart, so it isn't cut
        // through its axis in that sense. It is read as it was before a ring lying in the plane
        // (material inside its tube) was cut through its axis: [`Lie::Other`], with nothing
        // found to catch it, so Parting Draft refuses it as the releases do (a round that can't
        // follow the drafted walls).
        let (lie, catch) = match surface {
            Some(&Analytic::Torus { axis, .. })
                if lie == Lie::CutThroughAxis && catch == Catch::Hole && along(axis, p) =>
            {
                (Lie::Other, Catch::Free)
            }
            _ => (lie, catch),
        };
        let mut tangents = Vec::new();
        if let Some(a) = surface {
            for (j, other) in faces.iter().enumerate() {
                // two planes are never tangent: skipped before the test
                let both_planes = matches!(
                    (a, &other.surface),
                    (Analytic::Plane { .. }, Some(Analytic::Plane { .. }))
                );
                if j == i || both_planes || !other.surface.as_ref().is_some_and(|s| tangent(a, s)) {
                    continue;
                }
                tangents.push(Tangent {
                    face: j,
                    shares_edge: share_an_edge(b, face.face, other.face)?,
                });
            }
        }
        let plane = planes.get(i).copied().flatten();
        let full_round = full_round(&met(&surfaces, i, &tangents), i);
        out.push(FaceFacts {
            lie,
            shape: shape(surface),
            normals,
            catch,
            tangent: tangents,
            plane,
            full_round,
        });
    }
    // A round the kernel keeps in pieces (a cylinder split at its seam) meets each of its ends
    // with another piece: whether it is a full round is read over all of them.
    if let Some(region) = region.as_ref() {
        let tangents: Vec<Vec<Tangent>> = out.iter().map(|f| f.tangent.clone()).collect();
        for (i, facts) in out.iter_mut().enumerate() {
            k.check_cancelled(OP)?;
            let Some(Some(a @ Analytic::Cylinder { .. })) = surfaces.get(i) else {
                continue;
            };
            if facts.full_round {
                continue;
            }
            // the other faces on its cylinder that it meets along an edge (its seam); a
            // surface `same_surface` refuses (a number not finite, a zero axis) is no piece of it
            let mut pieces = Vec::new();
            for (j, other) in surfaces.iter().enumerate() {
                let same = j != i
                    && matches!(other, Some(b @ Analytic::Cylinder { .. }) if matches!(same_surface(a, b, plane_tol, region), Ok(true)));
                if let (true, Some(fi), Some(fj)) = (same, faces.get(i), faces.get(j)) {
                    if share_an_edge(b, fi.face, fj.face)? {
                        pieces.push(j);
                    }
                }
            }
            if !pieces.is_empty() {
                facts.full_round = full_round_in_pieces(&surfaces, i, &pieces, &tangents);
            }
        }
    }
    Ok(out)
}

/// Whether face `k` of `surfaces` is a full-round end ([`full_round`]) with its round taken
/// whole: over the planes face `k` or another piece of its surface (`pieces`, the other faces
/// on the same cylinder, as the kernel keeps a round split at its seam) meets along an edge,
/// each face's tangents read from `tangents`.
fn full_round_in_pieces(
    surfaces: &[Option<Analytic>],
    k: usize,
    pieces: &[usize],
    tangents: &[Vec<Tangent>],
) -> bool {
    let mut kept: Vec<Option<Analytic>> = vec![None; surfaces.len()];
    for &p in pieces.iter().chain(std::iter::once(&k)) {
        let Some(t) = tangents.get(p) else {
            continue;
        };
        for (slot, met) in kept.iter_mut().zip(met(surfaces, p, t)) {
            if met.is_some() {
                *slot = met;
            }
        }
    }
    if let (Some(slot), Some(own)) = (kept.get_mut(k), surfaces.get(k)) {
        *slot = *own;
    }
    full_round(&kept, k)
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

    /// #35612 (QA, 12-21): a torus about an axis along the pull, centred on the plane (a bend
    /// revolved about z, parted on XY through its middle), is cut along its tube's core circle,
    /// so it lies cut through its axis; centred off the plane, or about an axis at a slant, it
    /// is another face.
    #[test]
    fn a_torus_about_the_pull_centred_on_the_plane_is_cut_through_its_axis() {
        let pull = xy();
        let torus = |centre: [f64; 3], axis: [f64; 3]| Analytic::Torus {
            centre: Vec3::new(centre[0], centre[1], centre[2]),
            axis: Vec3::new(axis[0], axis[1], axis[2]),
            major: 40.0,
            minor: 12.0,
        };
        let lie = |s: Analytic| lie(Some(&s), &pull);
        assert_eq!(
            lie(torus([0.0, 0.0, 0.0], [0.0, 0.0, 1.0])),
            Lie::CutThroughAxis
        );
        assert_eq!(
            lie(torus([0.0, 0.0, 0.0], [0.0, 0.0, -1.0])),
            Lie::CutThroughAxis
        );
        assert_eq!(lie(torus([0.0, 0.0, 5.0], [0.0, 0.0, 1.0])), Lie::Other);
        assert_eq!(lie(torus([0.0, 0.0, 0.0], [0.0, 1.0, 1.0])), Lie::Other);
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
        let region = Extent3d::from_points(Vec3::new(-5.0, -5.0, -5.0), Vec3::new(5.0, 5.0, 5.0));
        let close = Pull {
            on_plane: 1e-6,
            ..xy()
        };
        let on = Some(plane([0.0, 0.0, -1.0], [3.0, 1.0, 0.0]));
        let off = Some(plane([0.0, 0.0, 1.0], [0.0, 0.0, 4.0]));
        assert_eq!(faces_on_plane(&[on, off], &close, &region), Some(1));
        let none = Pull {
            direction: Vec3::new(0.0, 0.0, 0.0),
            ..close
        };
        assert_eq!(
            faces_on_plane(&[on, off], &none, &region),
            None,
            "no direction"
        );
        // A plane at 5e-8 rad to XY through the origin: within 2.5e-7 mm of it over a box 10 mm
        // across about the origin, but 5e-4 mm above it at x = 10,000 mm; in the plane only over
        // a body near the origin, however close its given point is.
        let slant = Some(plane([-5e-8, 0.0, 1.0], [0.0, 0.0, 0.0]));
        assert_eq!(faces_on_plane(&[slant], &close, &region), Some(1));
        let far =
            Extent3d::from_points(Vec3::new(9995.0, -5.0, -5.0), Vec3::new(10005.0, 5.0, 5.0));
        assert_eq!(faces_on_plane(&[slant], &close, &far), Some(0));
        assert_eq!(faces_on_plane(&[on], &close, &far), Some(1));
        // with no tolerance, only the plane given by the pull's own numbers is surely in it (any
        // other is known only to its rounding), and an axis exactly in it still has the plane cut
        // through it
        let exact = Pull {
            on_plane: 0.0,
            ..xy()
        };
        let itself = Some(plane([0.0, 0.0, 1.0], [0.0, 0.0, 0.0]));
        assert_eq!(faces_on_plane(&[itself, off], &exact, &region), Some(1));
        let lying = Some(cylinder([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], 3.0));
        assert_eq!(lie(lying.as_ref(), &exact), Lie::CutThroughAxis);
        // at the parting plane's own tolerance, 1e-9 times the body's size: a face exactly in the
        // plane counts over a body at the origin, and one 1.1e-8 mm off it doesn't
        let fine = Pull {
            on_plane: 1e-8,
            ..xy()
        };
        let just_off = Some(plane([0.0, 0.0, 1.0], [0.0, 0.0, 1.1e-8]));
        assert_eq!(faces_on_plane(&[on, just_off], &fine, &region), Some(1));
        // a direction so short its square underflows is still a direction
        let tiny = Pull {
            direction: Vec3::new(0.0, 0.0, 1e-200),
            ..close
        };
        assert_eq!(faces_on_plane(&[on, off], &tiny, &region), Some(1));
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
        // One plane given by two points a billion millimetres from a box 20 mm across, as the
        // foot of the world origin can be: their rounding alone is some 6e-6 mm there, so they
        // are surely one plane at 1e-4 mm, but not at 1e-6 mm, finer than they are known to.
        let foot = plane([0.0, 0.0, 1.0], [-1e9, 0.0, 6.0]);
        let other = plane([0.0, 0.0, 1.0], [0.0, 1e9, 6.0]);
        assert!(same_plane(&foot, &other, 1e-4, &small));
        assert!(!same_plane(&foot, &other, 1e-6, &small));
        // Oblique planes given by points far from the box, about 1.08e-5 mm and 4.1e-7 mm apart
        // there: two planes, not one, at tolerances below that, however their points round.
        let cube = around([0.0, 0.0, 0.0], 10.0);
        assert!(!same_plane(
            &plane([1.0, 1.0, 0.0], [0.0, 0.0, 0.0]),
            &plane([1.0, 1.0, 0.0], [1e11, -99_999_999_999.999_98, 0.0]),
            3.46e-6,
            &cube
        ));
        let unit_cube = around([0.0, 0.0, 0.0], 1.0);
        assert!(!same_plane(
            &plane([1.0, 1.0, 1.0], [1e10, -1.25e9, -8.75e9]),
            &plane([1.0, 1.0, 1.0], [1e10, -1_249_999_999.999_999_3, -8.75e9]),
            12f64.sqrt() * 1e-7,
            &unit_cube
        ));
        assert!(!same_plane(
            &plane([0.6, 0.8, 0.0], [4e15, -3e15, 0.0]),
            &plane([0.6, 0.8, 0.0], [0.0, 0.0, 0.0]),
            1e-6,
            &small
        ));
    }

    /// Faces on one plane share the first face of their group, and every face of a group lies on
    /// that face's plane, whatever their order: three parallel faces 0, 0.75 and 1.5 tolerances
    /// apart make two groups in that order, and one when the middle one comes first (both others
    /// lie within a tolerance of it); a face never points at another that is itself in a group.
    #[test]
    fn plane_groups_name_a_face_every_face_of_the_group_lies_on() {
        let k = Kernel::new(&crate::KernelOptions::default());
        let tol = 1e-3;
        let region = Extent3d::from_points(Vec3::new(-5.0, -5.0, -5.0), Vec3::new(5.0, 5.0, 5.0));
        let at = |z: f64| Some(plane([0.0, 0.0, 1.0], [0.0, 0.0, z]));
        let groups =
            plane_groups(&k, &[at(0.0), at(0.75 * tol), at(1.5 * tol)], tol, &region).unwrap();
        assert_eq!(groups, vec![Some(0), Some(0), Some(2)]);
        let groups =
            plane_groups(&k, &[at(0.75 * tol), at(0.0), at(1.5 * tol)], tol, &region).unwrap();
        assert_eq!(groups, vec![Some(0), Some(0), Some(0)]);
        for (i, g) in groups.iter().enumerate() {
            let g = g.unwrap();
            assert_eq!(
                groups[g],
                Some(g),
                "face {i}'s group starts at a face of its own group"
            );
        }
        let groups = plane_groups(
            &k,
            &[
                None,
                at(0.0),
                Some(cylinder([0.0; 3], [1.0, 0.0, 0.0], 1.0)),
            ],
            tol,
            &region,
        )
        .unwrap();
        assert_eq!(groups, vec![None, Some(1), None]);
    }

    /// A round kept in two pieces (split at its seam), each meeting one of two opposite planes:
    /// neither piece alone is a full round, both are with the other piece's plane.
    #[test]
    fn a_round_in_two_pieces_is_a_full_round_over_both() {
        let surfaces = vec![
            Some(cylinder([0.0, 0.0, 10.0], [0.0, 1.0, 0.0], 20.0)),
            Some(cylinder([0.0, 0.0, 10.0], [0.0, 1.0, 0.0], 20.0)),
            Some(plane([1.0, 0.0, 0.0], [20.0, 0.0, 0.0])),
            Some(plane([-1.0, 0.0, 0.0], [-20.0, 0.0, 0.0])),
        ];
        let meets = |face| {
            vec![Tangent {
                face,
                shares_edge: true,
            }]
        };
        let tangents = vec![meets(2), meets(3), Vec::new(), Vec::new()];
        assert!(!full_round(&met(&surfaces, 0, &tangents[0]), 0));
        assert!(!full_round(&met(&surfaces, 1, &tangents[1]), 1));
        assert!(full_round_in_pieces(&surfaces, 0, &[1], &tangents));
        assert!(full_round_in_pieces(&surfaces, 1, &[0], &tangents));
        // a piece meeting no plane adds none
        let lone = vec![meets(2), Vec::new(), Vec::new(), Vec::new()];
        assert!(!full_round_in_pieces(&surfaces, 0, &[1], &lone));
    }

    /// A full-round end only between planes it meets along an edge: a quarter round between
    /// z = -2 and x = 2 is no end because some other face lies in z = 2.
    #[test]
    fn a_full_round_end_meets_both_planes() {
        let surfaces = [
            Some(cylinder([0.0, 0.0, 0.0], [0.0, 1.0, 0.0], 2.0)),
            Some(plane([0.0, 0.0, -1.0], [0.0, 0.0, -2.0])),
            Some(plane([1.0, 0.0, 0.0], [2.0, 0.0, 0.0])),
            Some(plane([0.0, 0.0, 1.0], [0.0, 0.0, 2.0])),
        ];
        assert!(
            full_round(&surfaces, 0),
            "as surfaces alone, the far plane makes it an end"
        );
        let meets = |face, shares_edge| Tangent { face, shares_edge };
        let quarter = [meets(1, true), meets(2, true), meets(3, false)];
        assert!(!full_round(&met(&surfaces, 0, &quarter), 0));
        let end = [meets(1, true), meets(2, true), meets(3, true)];
        assert!(full_round(&met(&surfaces, 0, &end), 0));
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
