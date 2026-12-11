//! How each face of a body is treated by a draft away from a parting plane, on both sides
//! (SolidCraft's Parting Draft): which faces are walls to draft, which are left alone, which
//! have natural draft, and why a face that is none of those is refused. Read from the faces'
//! exact surfaces and the kernel's exact queries (closest points, normals, ray hits and proved
//! normal-angle intervals), never a mesh.
//!
//! The caller gives each face's surface as the record holds it ([`Surface`]), with the
//! parting plane ([`Parting`]). [`role`], [`faces_in`] and [`full_round_shape`] read the
//! surfaces alone; [`refused_on_side`] and [`done_on_side`] read the body too, for one side of
//! the plane, pulled away from it.
//!
//! Upstream: none (not in SMLib).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`role`], [`Role`], [`Surface`], [`Parting`] | (none) |
//! | [`refused_on_side`], [`Why`], [`Pull`], [`Face`] | (none) |
//! | [`done_on_side`], [`Done`] | (none) |
//! | [`faces_in`], [`full_round_shape`], [`same_side`] | (none) |
//!
//! Deviations: no upstream counterpart.

use std::collections::BTreeSet;

use core::f64::consts::FRAC_PI_2;

use crate::geom::tol::{brep_zone_tol_3d, xsect_tol_3d_from_zones, zone_tol3d, SmallTopoType};
use crate::math::det;
use crate::query::api_queries::{
    closest_to_members, face_normal_at_uv, face_parameters_at_point, Probe,
};
use crate::query::brep::{face_hits, Ray};
use crate::query::face_normal_angle::normal_angle_interval;
use crate::topology::face::p2::outer_faceuse;
use crate::topology::topology_traverser::face_edges;
use crate::{Brep, BrepId, FaceId, Kernel, Point3, Result, Vec3};

/// How close to square (as the sine of the angle) a surface must be to the pull to count as
/// along it or across it.
const SQUARE: f64 = 1e-6;

/// The smallest gap (radians) between a face's normals and the quarter turn that still counts
/// as the angle's draft: a face drafted by exactly the angle before keeps it.
const DRAFT_SLACK: f64 = 1e-9;

/// How far (radians) a face may lean back toward the parting plane before it counts as an
/// undercut: 0.01°. Below it the lean is a drawing artefact, not a shape (a sketch arc through a
/// rounded point, 24.495 for √600, meets its wall 0.0028° off tangent), well under any casting
/// tolerance (0.01° over 25 mm is 0.004 mm). The face is then judged as square to the pull.
const UNDERCUT_SLACK: f64 = 0.01 * core::f64::consts::PI / 180.0;

/// The least lean (radians) that counts as leaning away from the parting plane at all: for
/// telling a face drafted before at a smaller angle from one never drafted.
const LEANS_AWAY: f64 = 1e-6;

/// A face's surface as the record holds it. Directions are unit vectors; a plane's normal is
/// the face's outward one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Surface {
    /// A plane through `point` with outward normal `normal`.
    Plane {
        /// Its outward unit normal.
        normal: Vec3,
        /// A point on it.
        point: Point3,
    },
    /// A cylinder of radius `radius` round the axis through `origin` along `axis`.
    Cylinder {
        /// A point on its axis.
        origin: Point3,
        /// Its unit axis.
        axis: Vec3,
        /// Its radius.
        radius: f64,
    },
    /// A cone with its apex at `apex`, round `axis`.
    Cone {
        /// Its apex.
        apex: Point3,
        /// Its unit axis.
        axis: Vec3,
    },
    /// A sphere round `center`.
    Sphere {
        /// Its centre.
        center: Point3,
    },
    /// A torus round the axis through `center` along `axis`.
    Torus {
        /// Its centre.
        center: Point3,
        /// Its unit axis.
        axis: Vec3,
        /// The radius of its centre circle.
        major: f64,
        /// The radius of its tube.
        minor: f64,
    },
    /// Any other surface (a B-spline, a blend).
    Other,
}

/// The parting plane: through `origin`, square to the unit `normal`. A round's axis that comes
/// within `on_plane` (mm) of it counts as lying in it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Parting {
    /// A point on the plane.
    pub origin: Point3,
    /// Its unit normal.
    pub normal: Vec3,
    /// How close (mm) a round's axis must come to the plane to have natural draft.
    pub on_plane: f64,
}

impl Parting {
    /// How far `p` lies above the plane, along its normal.
    fn height(&self, p: Point3) -> f64 {
        (p - self.origin).dot(self.normal)
    }
}

/// What the draft does with one face.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    /// Drafted.
    Wall,
    /// Left alone: a plane across the pull.
    Leave,
    /// Left alone: a round whose axis lies in the parting plane.
    NaturalDraft,
    /// Refused, unless it already has the draft (see [`refused_on_side`]).
    Refuse,
}

/// Why a face is refused, the worst first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Why {
    /// Part of it leans back toward the parting plane.
    Undercut,
    /// Kept undrafted, but tangent to a wall that is drafted: it can't stay as drawn.
    KeptTangent,
    /// A hole or inside round whose axis runs across the pull.
    HoleAcross,
    /// A plane or a cone about the pull that leans away, but by less than the angle (drafted
    /// before, or a gentle slope): drafting a face already tilted isn't supported.
    DraftedLess,
    /// A plane within the undercut threshold of square to the pull but not exactly: a draft
    /// takes only walls exactly along the pull.
    NearlySquare,
    /// It has less than the draft angle somewhere and can't follow the drafted walls.
    TooLittle,
    /// Its draft can't be proved (a surface the kernel can't bound).
    Unproved,
}

/// What the draft does with a face that is not refused, by precedence.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Done {
    /// Kept exactly as drawn (Keep undrafted).
    Kept,
    /// A wall tilted by the angle.
    Drafted,
    /// Already has the angle's draft: kept as it was.
    KeptTaper,
    /// A round cut through its axis by the plane: natural draft.
    NaturalDraft,
    /// A plane across the pull, left as it was.
    LeftAlone,
}

/// One side of the body being judged: pulled along `side` (+1 or −1) × the parting plane's
/// normal, drafted at `angle` (radians); `size` is the body's size (its box's diagonal), for
/// distances far off and just under a face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pull {
    /// +1 for the side the parting plane's normal points to, −1 for the other.
    pub side: f64,
    /// The draft angle (radians).
    pub angle: f64,
    /// The body's size: its box's diagonal.
    pub size: f64,
}

/// A face of the body: its kernel id and its surface as the record holds it. A slice of them,
/// in the record's face order, is what [`refused_on_side`] and [`done_on_side`] read; the index
/// of a face in it is the number they answer with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Face {
    /// The face.
    pub face: FaceId,
    /// Its surface.
    pub surface: Surface,
}

fn along(axis: Vec3, n: Vec3) -> bool {
    axis.cross(n).length() < SQUARE
}

fn across(axis: Vec3, n: Vec3) -> bool {
    axis.dot(n).abs() < SQUARE
}

/// Sorts a face by its surface against the parting plane: planes along the pull and
/// cylinders and cones round it are walls, planes across it are left alone, rounds whose axis
/// lies in the plane have natural draft, and every other face is refused.
#[must_use]
pub fn role(surface: &Surface, parting: &Parting) -> Role {
    let n = parting.normal;
    let on = |p: Point3| parting.height(p).abs() < parting.on_plane;
    match *surface {
        Surface::Plane { normal, .. } => {
            if across(normal, n) {
                Role::Wall
            } else if along(normal, n) {
                Role::Leave
            } else {
                Role::Refuse
            }
        }
        Surface::Cylinder { origin, axis, .. } => {
            if along(axis, n) {
                Role::Wall
            } else if across(axis, n) && on(origin) {
                Role::NaturalDraft
            } else {
                Role::Refuse
            }
        }
        Surface::Cone { axis, .. } if along(axis, n) => Role::Wall,
        // A cone or ring whose axis lies in the plane is cut through its axis, like a cylinder.
        Surface::Cone { apex, axis } if across(axis, n) && on(apex) => Role::NaturalDraft,
        Surface::Torus { center, axis, .. } if across(axis, n) && on(center) => Role::NaturalDraft,
        Surface::Sphere { center } if on(center) => Role::NaturalDraft,
        _ => Role::Refuse,
    }
}

/// How many faces lie in the parting plane: planes square to its normal, on it.
#[must_use]
pub fn faces_in(surfaces: &[Surface], parting: &Parting) -> usize {
    surfaces
        .iter()
        .filter(|s| match **s {
            Surface::Plane { normal, point } => {
                along(normal, parting.normal) && parting.height(point).abs() < parting.on_plane
            }
            _ => false,
        })
        .count()
}

/// Whether two directions point to the same side: their angle is at most a quarter turn.
#[must_use]
pub fn same_side(a: Vec3, b: Vec3) -> bool {
    a.dot(b) >= 0.0
}

/// Whether two radii agree within the record's tolerance for tangency.
fn near(d: f64, r: f64) -> bool {
    (d - r).abs() < 1e-7 * r.max(1.0)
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
    normal.dot(axis).abs() < SQUARE && near((origin - point).dot(normal).abs(), radius)
}

/// Whether surface `k` of `surfaces` is shaped as a full-round end: a cylinder tangent to two
/// planes on opposite sides of it, not a corner round between two faces at an angle.
#[must_use]
pub fn full_round_shape(surfaces: &[Surface], k: usize) -> bool {
    let Some(&Surface::Cylinder {
        origin,
        axis,
        radius,
    }) = surfaces.get(k)
    else {
        return false;
    };
    let normals: Vec<Vec3> = surfaces
        .iter()
        .enumerate()
        .filter(|(j, _)| *j != k)
        .filter_map(|(_, s)| match *s {
            Surface::Plane { normal, point }
                if cylinder_touches_plane(origin, axis, radius, normal, point) =>
            {
                Some(normal)
            }
            _ => None,
        })
        .collect();
    normals.iter().enumerate().any(|(i, a)| {
        normals
            .iter()
            .skip(i + 1)
            .any(|b| a.dot(*b) < -1.0 + SQUARE)
    })
}

/// The faces of `faces` with role `want`, by their index there.
fn with_role(faces: &[Face], parting: &Parting, want: Role) -> Vec<usize> {
    faces
        .iter()
        .enumerate()
        .filter(|(_, f)| role(&f.surface, parting) == want)
        .map(|(i, _)| i)
        .collect()
}

/// `r`'s value, `None` where the kernel gave no answer for its own reasons (no closest point,
/// a point off the face, a pole), and the error itself when the call was cancelled: a cancel
/// stops the query, never reads as "no answer".
fn answer<T>(r: Result<T>) -> Result<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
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

/// The angle (radians) between `p` and a unit normal `n`.
fn angle_to(n: Vec3, p: Vec3) -> f64 {
    det::acos(n.dot(p).clamp(-1.0, 1.0))
}

/// Whether faces `f` and `g` of `b` share an edge.
fn share_an_edge(b: &Brep, f: FaceId, g: FaceId) -> Result<bool> {
    let mine = face_edges(b, f)?;
    Ok(face_edges(b, g)?.iter().any(|e| mine.contains(e)))
}

/// The body and the side being judged: its faces, the parting plane, the pull and the body's
/// size.
struct Side<'a> {
    faces: &'a [Face],
    parting: &'a Parting,
    /// The pull: the parting plane's normal on the side's own side.
    p: Vec3,
    /// The body's size (its box's diagonal), for distances far off and just under a face.
    size: f64,
}

impl Side<'_> {
    fn surface(&self, i: usize) -> Surface {
        self.faces.get(i).map_or(Surface::Other, |f| f.surface)
    }

    fn id(&self, i: usize) -> Option<FaceId> {
        self.faces.get(i).map(|f| f.face)
    }

    /// For a cone whose axis runs along the pull, the angle (radians) between its outward
    /// normals and the pull. Every normal of a cone makes the same angle with its axis, so one
    /// exact normal gives it for the whole face; the kernel's proved range is taken over a ball
    /// round the whole face and reaches past that one value. `None` for any other face.
    fn cone_lean(&self, k: &mut Kernel, b: &mut Brep, i: usize) -> Result<Option<f64>> {
        let Surface::Cone { apex, axis } = self.surface(i) else {
            return Ok(None);
        };
        let Some(f) = self.id(i) else { return Ok(None) };
        if axis.cross(self.p).length() >= SQUARE {
            return Ok(None);
        }
        Ok(normal_near(k, b, f, apex)?.map(|(_, normal)| angle_to(normal, self.p)))
    }

    /// Whether face `i` leans away from the parting plane by at least `angle` everywhere: every
    /// outward normal within a quarter turn less `angle` of the pull, from the kernel's proved
    /// interval.
    fn has_draft(&self, k: &mut Kernel, b: &mut Brep, i: usize, angle: f64) -> Result<bool> {
        if let Some(lean) = self.cone_lean(k, b, i)? {
            return Ok(lean <= FRAC_PI_2 - angle + DRAFT_SLACK);
        }
        let Some(f) = self.id(i) else {
            return Ok(false);
        };
        Ok(
            matches!(interval(k, b, f, self.p)?, Some([_, hi]) if hi <= FRAC_PI_2 - angle + DRAFT_SLACK),
        )
    }

    /// The range of angles between the pull and the normals of face `i`, when it is a cylinder
    /// whose axis runs across the pull: the kernel's bound for a cylinder is taken over a ball
    /// round the whole face and reaches past an arc's own normals. On such a cylinder the point
    /// nearest a far point straight out along the pull (or against it), at the station of a
    /// point on the face, is where the face's normal comes nearest that direction, so those two
    /// normals bound the face's. Other faces: the kernel's bound.
    fn normal_range(&self, k: &mut Kernel, b: &mut Brep, i: usize) -> Result<Option<[f64; 2]>> {
        let Some(f) = self.id(i) else { return Ok(None) };
        let p = self.p;
        if let Surface::Cylinder {
            origin,
            axis,
            radius,
        } = self.surface(i)
        {
            let cross = p - axis * p.dot(axis);
            let len = cross.length();
            if axis.dot(p).abs() < SQUARE && len > 0.0 {
                if let Some((at, _)) = normal_near(k, b, f, origin)? {
                    let station = origin + axis * (at - origin).dot(axis);
                    let far = (radius + self.size) * 1e3 / len;
                    let toward =
                        normal_near(k, b, f, station + cross * far)?.map(|(_, n)| angle_to(n, p));
                    let against =
                        normal_near(k, b, f, station - cross * far)?.map(|(_, n)| angle_to(n, p));
                    if let (Some(x), Some(y)) = (toward, against) {
                        return Ok(Some([x.min(y), x.max(y)]));
                    }
                }
            }
        }
        interval(k, b, f, p)
    }

    /// Whether face `i` is a plane within the undercut threshold of square to the pull, but not
    /// square: drawn a hair off.
    fn nearly_square(&self, i: usize) -> bool {
        matches!(self.surface(i), Surface::Plane { normal, .. }
            if (SQUARE..det::sin(UNDERCUT_SLACK)).contains(&normal.dot(self.p).abs()))
    }

    /// Whether face `i` is a plane square to the pull that faces back toward the parting plane
    /// with material between them: the top of a window through a wall. A ray from just under
    /// the face straight toward the plane meets a face that looks back up at it (a floor)
    /// before the plane. A face open to the plane, like the ceiling of a pocket cut from the
    /// parting face, meets none: the walls the ray runs along look across it, not up. One ray,
    /// from the face's point nearest its plane's recorded point: a face only partly over
    /// material can be missed.
    fn overhang(&self, k: &mut Kernel, b: &mut Brep, i: usize) -> Result<bool> {
        let p = self.p;
        let on_plane = self.parting.on_plane;
        let Surface::Plane { normal, point } = self.surface(i) else {
            return Ok(false);
        };
        if normal.dot(p) > -1.0 + SQUARE {
            return Ok(false);
        }
        let Some(f) = self.id(i) else {
            return Ok(false);
        };
        let Some((at, _)) = normal_near(k, b, f, point)? else {
            return Ok(false);
        };
        let reach = self.parting.height(at).abs();
        if reach <= on_plane {
            return Ok(false);
        }
        let eps = (self.size * 1e-6).max(1e-6);
        let from = at - p * eps;
        let Ok(ray) = Ray::new(from, -p) else {
            return Ok(false);
        };
        let Some(hits) = answer(face_hits(k, b, ray))? else {
            return Ok(false);
        };
        for h in hits {
            if h.distance > eps
                && h.distance < reach - on_plane
                && normal_at(k, b, h.face, h.point)?.is_some_and(|n| n.dot(p) > 1e-6)
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether face `i` is a hole or an inside round whose axis runs across the pull: a cylinder
    /// across the pull whose outward normal, at an exact point of the face, points toward its
    /// axis (the material is outside it).
    fn hole_across(&self, k: &mut Kernel, b: &mut Brep, i: usize) -> Result<bool> {
        let Surface::Cylinder { origin, axis, .. } = self.surface(i) else {
            return Ok(false);
        };
        if axis.dot(self.p).abs() >= SQUARE {
            return Ok(false);
        }
        let Some(f) = self.id(i) else {
            return Ok(false);
        };
        let Some((at, normal)) = normal_near(k, b, f, origin)? else {
            return Ok(false);
        };
        let off = at - origin;
        let out = off - axis * off.dot(axis);
        Ok(normal.dot(out) < 0.0)
    }

    /// Whether face `i` is an outside cylinder across the pull (a boss, a lug) with part of it
    /// facing straight back toward the parting plane: the point of its surface whose normal is
    /// against the pull, at the station of a point on the face, lies on the face. That part has
    /// sand between it and the parting plane, an undercut.
    fn faces_back(&self, k: &mut Kernel, b: &mut Brep, i: usize) -> Result<bool> {
        let p = self.p;
        let Surface::Cylinder {
            origin,
            axis,
            radius,
        } = self.surface(i)
        else {
            return Ok(false);
        };
        if axis.dot(p).abs() >= SQUARE {
            return Ok(false);
        }
        let Some(f) = self.id(i) else {
            return Ok(false);
        };
        let Some((at, normal)) = normal_near(k, b, f, origin)? else {
            return Ok(false);
        };
        let off = at - origin;
        let out = off - axis * off.dot(axis);
        if normal.dot(out) <= 0.0 {
            return Ok(false);
        }
        let cross = p - axis * p.dot(axis);
        let len = cross.length();
        if len <= 0.0 {
            return Ok(false);
        }
        let back = origin + axis * off.dot(axis) - cross * (radius / len);
        let Some((on, n)) = normal_near(k, b, f, back)? else {
            return Ok(false);
        };
        Ok((on - back).length() < 1e-7 * radius.max(1.0) && n.dot(p) < 0.0)
    }

    /// Whether face `i` is a round across the pull whose normals run only between those of
    /// planes that already have the draft `angle`: a cylinder whose axis is square to the pull,
    /// tangent to at least two distinct planes that have it (two pieces of one split plane are
    /// one plane). `hi` is the kernel's proved bound on its normals' angle to the pull, `None`
    /// when it has none (a round held as a blend). Its normals sweep the arc between the planes'
    /// normals at its tangent lines, both within a quarter turn less the angle of the pull, so
    /// the round has the draft when its bound shows no normal past a quarter turn, or, for a
    /// blend, whose section never turns a half turn, always.
    fn rides_drafted_planes(
        &self,
        k: &mut Kernel,
        b: &mut Brep,
        i: usize,
        angle: f64,
        hi: Option<f64>,
    ) -> Result<bool> {
        if hi.is_some_and(|hi| hi > FRAC_PI_2 + UNDERCUT_SLACK) {
            return Ok(false);
        }
        let Surface::Cylinder {
            origin,
            axis,
            radius,
        } = self.surface(i)
        else {
            return Ok(false);
        };
        if axis.dot(self.p).abs() >= SQUARE {
            return Ok(false);
        }
        // the distinct planes it touches that have the draft, each as its normal and offset
        let mut drafted: Vec<(Vec3, f64)> = Vec::new();
        for j in (0..self.faces.len()).filter(|&j| j != i) {
            let Surface::Plane { normal, point } = self.surface(j) else {
                continue;
            };
            if !cylinder_touches_plane(origin, axis, radius, normal, point) {
                continue;
            }
            let offset = point.dot(normal);
            let seen = drafted
                .iter()
                .any(|&(n, o)| n.dot(normal) > 1.0 - SQUARE && near(o, offset));
            if !seen && self.has_draft(k, b, j, angle)? {
                drafted.push((normal, offset));
            }
        }
        Ok(drafted.len() >= 2)
    }

    /// Whether kept face `i` is tangent to a wall that is drafted (a wall not in `kept`) and
    /// shares an edge with it: a kept round beside a drafted plane, a kept plane beside a
    /// drafted round, a kept ring beside a drafted boss side or the plane on its top. A wall on
    /// the same plane or cylinder elsewhere on the body doesn't count.
    fn tangent_to_a_drafted_wall(
        &self,
        b: &Brep,
        i: usize,
        kept: &BTreeSet<usize>,
    ) -> Result<bool> {
        let Some(f) = self.id(i) else {
            return Ok(false);
        };
        let surface = self.surface(i);
        for j in with_role(self.faces, self.parting, Role::Wall)
            .into_iter()
            .filter(|j| *j != i && !kept.contains(j))
        {
            let tangent = match (surface, self.surface(j)) {
                (
                    Surface::Cylinder {
                        origin,
                        axis,
                        radius,
                    },
                    Surface::Plane { normal, point },
                )
                | (
                    Surface::Plane { normal, point },
                    Surface::Cylinder {
                        origin,
                        axis,
                        radius,
                    },
                ) => cylinder_touches_plane(origin, axis, radius, normal, point),
                (
                    Surface::Torus {
                        center,
                        axis,
                        major,
                        minor,
                    },
                    Surface::Cylinder {
                        origin,
                        axis: ca,
                        radius,
                    },
                ) => {
                    let off = origin - center;
                    ca.cross(axis).length() < SQUARE
                        && (off - axis * off.dot(axis)).length() < 1e-7 * major.max(1.0)
                        && near((major - radius).abs(), minor)
                }
                (
                    Surface::Torus {
                        center,
                        axis,
                        minor,
                        ..
                    },
                    Surface::Plane { normal, point },
                ) => {
                    normal.cross(axis).length() < SQUARE
                        && near((point - center).dot(axis).abs(), minor)
                }
                _ => false,
            };
            if let (true, Some(g)) = (tangent, self.id(j)) {
                if share_an_edge(b, f, g)? {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
}

/// The faces of one side of the body (`faces`, its faces in the record's order, pulled and
/// drafted as `pull` says) that can't be drafted, with why, by their index in `faces`: those
/// whose surface is neither drafted nor left alone, unless they already have the angle's draft
/// everywhere (a tapered plane, a cone, a dome); a wall cone drafted before that leans back or
/// leans away by less; a ring left alone beside a plane that is drafted; a plane across the pull
/// that faces back at the plane over material; and a face kept as drawn (`kept`) but tangent to
/// a drafted wall it meets.
///
/// # Errors
///
/// A cancelled call, and those of the kernel's proved normal-angle interval
/// ([`normal_angle_interval`]).
pub fn refused_on_side(
    k: &mut Kernel,
    b: &mut Brep,
    faces: &[Face],
    parting: &Parting,
    pull: &Pull,
    kept: &BTreeSet<usize>,
) -> Result<Vec<(usize, Why)>> {
    let angle = pull.angle;
    let s = Side {
        faces,
        parting,
        p: parting.normal * pull.side,
        size: pull.size,
    };
    let mut out = Vec::new();
    // A kept face tangent to a wall that is drafted can't stay as drawn (the draft rebuilds or
    // loses the tangent edge). Kept faces are otherwise left out.
    for &i in kept {
        if s.tangent_to_a_drafted_wall(b, i, kept)? {
            out.push((i, Why::KeptTangent));
        }
    }
    // The walls the draft tilts: kept ones stay as drawn.
    let walls: Vec<usize> = with_role(faces, parting, Role::Wall)
        .into_iter()
        .filter(|i| !kept.contains(i))
        .collect();
    // A wall cone about the pull drafted before: kept when it has the angle, refused when it
    // leans back or leans away by less.
    for &i in &walls {
        match s.cone_lean(k, b, i)? {
            Some(lean) if lean > FRAC_PI_2 + UNDERCUT_SLACK => out.push((i, Why::Undercut)),
            Some(lean) if lean > FRAC_PI_2 - angle + DRAFT_SLACK => out.push((i, Why::DraftedLess)),
            _ => {}
        }
    }
    // A ring left alone (natural draft) that a drafted plane is tangent to can't stay put while
    // that plane tilts, and can't follow it: a boss's top round parted through its axis.
    for i in with_role(faces, parting, Role::NaturalDraft)
        .into_iter()
        .filter(|i| !kept.contains(i))
    {
        let Surface::Torus {
            center,
            axis,
            minor,
            ..
        } = s.surface(i)
        else {
            continue;
        };
        let beside_a_wall = walls.iter().any(|&j| match s.surface(j) {
            Surface::Plane { normal, point } => {
                normal.cross(axis).length() < SQUARE
                    && near((point - center).dot(axis).abs(), minor)
            }
            _ => false,
        });
        if beside_a_wall {
            out.push((i, Why::TooLittle));
        }
    }
    // A face square to the pull that faces back at the plane over material: an undercut.
    for i in with_role(faces, parting, Role::Leave)
        .into_iter()
        .filter(|i| !kept.contains(i))
    {
        if s.overhang(k, b, i)? {
            out.push((i, Why::Undercut));
        }
    }
    for i in with_role(faces, parting, Role::Refuse)
        .into_iter()
        .filter(|i| !kept.contains(i))
    {
        let hi = s.normal_range(k, b, i)?.map(|[_, hi]| hi);
        let why = if hi.is_some_and(|hi| hi <= FRAC_PI_2 - angle + DRAFT_SLACK)
            || s.rides_drafted_planes(k, b, i, angle, hi)?
        {
            continue;
        } else if s.rides_drafted_planes(k, b, i, LEANS_AWAY, hi)? {
            // A round riding planes that lean away, but by less than the angle: already
            // tilted, not a round to add after.
            Why::DraftedLess
        } else if s.nearly_square(i) {
            Why::NearlySquare
        } else if s.hole_across(k, b, i)? {
            Why::HoleAcross
        } else if s.faces_back(k, b, i)? || hi.is_some_and(|hi| hi > FRAC_PI_2 + UNDERCUT_SLACK) {
            Why::Undercut
        } else if hi.is_some() {
            if matches!(s.surface(i), Surface::Plane { .. }) {
                Why::DraftedLess
            } else {
                Why::TooLittle
            }
        } else if matches!(
            s.surface(i),
            Surface::Cylinder { .. } | Surface::Torus { .. }
        ) {
            // A round held as a blend has no bounded normals, but it meets its wall
            // tangentially: no draft there.
            Why::TooLittle
        } else {
            Why::Unproved
        };
        out.push((i, why));
    }
    Ok(out)
}

/// What the draft does with each face of one side that has passed [`refused_on_side`] (same
/// arguments), in the order of `faces`: walls are drafted unless they already have the draft,
/// and every face left over already has it (kept with its taper).
///
/// # Errors
///
/// A cancelled call, and those of the kernel's proved normal-angle interval.
pub fn done_on_side(
    k: &mut Kernel,
    b: &mut Brep,
    faces: &[Face],
    parting: &Parting,
    pull: &Pull,
    kept: &BTreeSet<usize>,
) -> Result<Vec<Done>> {
    let angle = pull.angle;
    let s = Side {
        faces,
        parting,
        p: parting.normal * pull.side,
        size: pull.size,
    };
    let mut out = Vec::new();
    for i in 0..faces.len() {
        out.push(match role(&s.surface(i), parting) {
            _ if kept.contains(&i) => Done::Kept,
            Role::Wall if s.has_draft(k, b, i, angle)? => Done::KeptTaper,
            Role::Wall => Done::Drafted,
            Role::NaturalDraft => Done::NaturalDraft,
            Role::Leave => Done::LeftAlone,
            // past the refusals: it already has the angle's draft (a tapered plane, a dome, a
            // round riding drafted planes)
            Role::Refuse => Done::KeptTaper,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn xy() -> Parting {
        Parting {
            origin: Vec3::new(0.0, 0.0, 0.0),
            normal: Vec3::new(0.0, 0.0, 1.0),
            on_plane: 1e-9,
        }
    }

    #[test]
    fn planes_along_the_pull_are_walls_and_planes_across_it_are_left_alone() {
        let side = Surface::Plane {
            normal: Vec3::new(1.0, 0.0, 0.0),
            point: Vec3::new(5.0, 0.0, 0.0),
        };
        let top = Surface::Plane {
            normal: Vec3::new(0.0, 0.0, 1.0),
            point: Vec3::new(0.0, 0.0, 5.0),
        };
        let slope = Surface::Plane {
            normal: Vec3::new(0.6, 0.0, 0.8),
            point: Vec3::new(0.0, 0.0, 0.0),
        };
        assert_eq!(role(&side, &xy()), Role::Wall);
        assert_eq!(role(&top, &xy()), Role::Leave);
        assert_eq!(role(&slope, &xy()), Role::Refuse);
    }

    #[test]
    fn rounds_along_the_pull_are_walls_and_rounds_cut_through_their_axis_have_natural_draft() {
        let boss = Surface::Cylinder {
            origin: Vec3::new(0.0, 0.0, 0.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            radius: 3.0,
        };
        let lying = Surface::Cylinder {
            origin: Vec3::new(0.0, 0.0, 0.0),
            axis: Vec3::new(1.0, 0.0, 0.0),
            radius: 3.0,
        };
        let raised = Surface::Cylinder {
            origin: Vec3::new(0.0, 0.0, 5.0),
            axis: Vec3::new(1.0, 0.0, 0.0),
            radius: 3.0,
        };
        let ball = Surface::Sphere {
            center: Vec3::new(0.0, 0.0, 0.0),
        };
        assert_eq!(role(&boss, &xy()), Role::Wall);
        assert_eq!(role(&lying, &xy()), Role::NaturalDraft);
        assert_eq!(role(&raised, &xy()), Role::Refuse);
        assert_eq!(role(&ball, &xy()), Role::NaturalDraft);
        assert_eq!(role(&Surface::Other, &xy()), Role::Refuse);
    }

    #[test]
    fn a_cylinder_between_two_opposite_planes_is_a_full_round_end() {
        let end = Surface::Cylinder {
            origin: Vec3::new(0.0, 0.0, 0.0),
            axis: Vec3::new(0.0, 1.0, 0.0),
            radius: 2.0,
        };
        let below = Surface::Plane {
            normal: Vec3::new(0.0, 0.0, -1.0),
            point: Vec3::new(0.0, 0.0, -2.0),
        };
        let above = Surface::Plane {
            normal: Vec3::new(0.0, 0.0, 1.0),
            point: Vec3::new(0.0, 0.0, 2.0),
        };
        let beside = Surface::Plane {
            normal: Vec3::new(1.0, 0.0, 0.0),
            point: Vec3::new(2.0, 0.0, 0.0),
        };
        assert!(full_round_shape(&[end, below, above], 0));
        assert!(
            !full_round_shape(&[end, below, beside], 0),
            "a corner round"
        );
    }

    #[test]
    fn faces_in_counts_planes_lying_in_the_parting_plane() {
        let on = Surface::Plane {
            normal: Vec3::new(0.0, 0.0, -1.0),
            point: Vec3::new(3.0, 1.0, 0.0),
        };
        let off = Surface::Plane {
            normal: Vec3::new(0.0, 0.0, 1.0),
            point: Vec3::new(0.0, 0.0, 4.0),
        };
        assert_eq!(faces_in(&[on, off], &xy()), 1);
        assert!(same_side(
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(0.1, 0.0, 0.9)
        ));
        assert!(!same_side(
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(0.0, 0.0, -1.0)
        ));
    }
}
