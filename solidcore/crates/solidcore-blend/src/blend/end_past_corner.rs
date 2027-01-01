//! The end of a blend past a corner of the face it ends on.
//!
//! Not upstream (solidcore's). A blend ends on the face P across the end of its edge. Where P
//! stops at an edge N before the blend's rail on the face S beside it gets there, the corner
//! carries P on past N and closes the end with a patch on it (`FilletCorner::create_end_patch`,
//! [`super::fillet_corner::topology`]). That is the end where nothing else bounds the blend past N:
//! the wall of a square notch, say. Where the face Q across N turns towards the blend, the blend
//! leaves the part through Q: a chamfer on the rim of a recess that runs out over the corner of
//! two chamfers round a pocket. The patch then stands in the way, and between it, S, Q and the
//! blend a wedge is left on the part (missing from it beside a concave edge).
//!
//! [`carry_on_past_corners`] finds those patches and takes them off, by carrying the blend, Q and
//! S on to where they meet ([`close_tip`]). Whether the blend leaves through Q is read from
//! the rail, a line or a circle on the plane S: carried on past the patch, it crosses the edge M
//! between S and Q, a line or a circle on the same plane, in closed form ([`Path::meetings`]).
//!
//! Deviations: none. No recursion.

use crate::blend::fillet_cliff_overflow::continued_surface;
use crate::blend::fillet_removal::{close_tip, Tip};
use crate::blend::fillet_solver::p5::{edge_bounds_material, is_concave_edge};
use crate::curve::curve::Curve;
use crate::curve::line::Line;
use crate::error::blend::{BlendFailure, RemovalRefusal};
use crate::error::{Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::vector2d::Point2;
use crate::intersect::api_intersectors::intersect_surfaces_within;
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3, PI};
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::knots::Side;
use crate::surface::offset_surface::OffsetSurface;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

const OP: &str = "blend::end_past_corner";

/// How finely the crossing of two curved neighbours is traced, of the body's tolerance.
const TRACED: f64 = 0.1;

/// The room a surface is given past the ends of the new edge, of its own size.
const ROOM: f64 = 1e-3;

/// The sine of the angle up to which two planes through one corner are one plane.
const IN_ONE_PLANE: f64 = 1e-9;

/// The points an edge is compared with a line or a circle at.
const SAMPLES: u64 = 9;

/// A line or a circle a point goes along, from where it starts.
#[derive(Clone, Copy, Debug)]
enum Path {
    /// From the point, in the unit direction.
    Line(Point3, Vec3),
    /// Round the centre, from the first unit direction towards the second, square to it, at the
    /// radius.
    Circle(Point3, [Vec3; 2], f64),
}

/// The angle `a` as one turn from 0.
fn in_turn(a: f64) -> f64 {
    if a < 0.0 {
        a + 2.0 * PI
    } else {
        a
    }
}

impl Path {
    /// The path of edge `e` of `b` on from its vertex `v`: along the edge, or out past its end
    /// there (`out`). `None` for an edge that is no line or circle within `tol`.
    ///
    /// # Errors
    /// The kernel's errors reading the edge.
    fn of(
        k: &Kernel,
        b: &Brep,
        e: EdgeId,
        v: VertexId,
        out: bool,
        tol: f64,
    ) -> Result<Option<Self>> {
        let at = vertex::point(b, v)?;
        let starts = edge::start_vertex(b, e)? == Some(v);
        let along = vertex::edge_end_tangent(k, b, e, starts)?;
        let Ok(along) = (if starts == out { -along } else { along }).unitize() else {
            return Ok(None);
        };
        let Some(curve) = edge::curve(b, e)? else {
            return Ok(None);
        };
        if curve.is_line(k, SAMPLES, tol)?.is_some() {
            return Ok(Some(Self::Line(at, along)));
        }
        let Some((frame, radius, _, _)) = curve.is_arc(k, SAMPLES, tol)? else {
            return Ok(None);
        };
        let centre = frame.origin();
        let Ok(from) = (at - centre).unitize() else {
            return Ok(None);
        };
        Ok((along - from * along.dot(from))
            .unitize()
            .ok()
            .map(|to| Self::Circle(centre, [from, to], radius)))
    }

    /// The point `s` along it.
    fn at(&self, s: f64) -> Point3 {
        match *self {
            Self::Line(p, d) => p + d * s,
            Self::Circle(c, [x, y], r) => c + (x * det::cos(s / r) + y * det::sin(s / r)) * r,
        }
    }

    /// How far along it `p`, a point of it, lies: a circle's within one turn.
    fn along(&self, p: Point3) -> f64 {
        match *self {
            Self::Line(q, d) => (p - q).dot(d),
            Self::Circle(c, [x, y], r) => in_turn(det::atan2((p - c).dot(y), (p - c).dot(x))) * r,
        }
    }

    /// How far along it, in order and each more than `tol`, it meets the whole line or circle of
    /// `other`, in one plane of normal `normal` with it.
    fn meetings(&self, other: &Self, normal: Vec3, tol: f64) -> Vec<f64> {
        let meets: [f64; 2] = match (*self, *other) {
            (Self::Line(p, d), Self::Line(q, e)) => {
                let across = normal.cross(e);
                let s = (q - p).dot(across) / d.dot(across);
                [s, s]
            }
            (Self::Line(p, d), Self::Circle(c, _, r)) => {
                let (half, gap) = (d.dot(p - c), (p - c).dot(p - c) - r * r);
                let root = det::sqrt(half * half - gap);
                [-half - root, -half + root]
            }
            (Self::Circle(c, [x, y], r), _) => {
                // the crossings at the angles t with a cos t + b sin t = m
                let (towards, m) = match *other {
                    Self::Line(q, e) => {
                        let across = normal.cross(e);
                        (across * r, (q - c).dot(across))
                    }
                    Self::Circle(o, _, q) => {
                        let apart = c - o;
                        (apart * (2.0 * r), q * q - r * r - apart.dot(apart))
                    }
                };
                let (a, b) = (towards.dot(x), towards.dot(y));
                let (middle, half) = (det::atan2(b, a), det::acos(m / det::sqrt(a * a + b * b)));
                [middle - half, middle + half].map(|t| in_turn(in_turn(t)) * r)
            }
        };
        let mut meets: Vec<f64> = meets
            .into_iter()
            .filter(|s| s.is_finite() && *s > tol)
            .collect();
        meets.sort_by(f64::total_cmp);
        meets
    }
}

/// An end patch the blend is to go on past.
struct Wedge {
    /// The patch.
    patch: FaceId,
    /// S.
    top: FaceId,
    /// Its edges with the blend and with Q, each with that face.
    sides: [(EdgeId, FaceId); 2],
    /// The blend's rail on S.
    rail: EdgeId,
    /// Its edge with S, and that edge's ends.
    cross: (EdgeId, [VertexId; 2]),
    /// The corner the blend, P and Q meet at.
    apex: VertexId,
    /// Where the blend's rail meets the edge between S and Q.
    point: Point3,
}

/// The wedge behind the face `patch` of `b`, one of the faces `made` by a blend: `None` unless
/// `patch` is a flat face of three edges; one of them, the blend's, turns the other way than the
/// two others, with a flat face S and with a face Q (concave between convex ones, or convex between
/// concave ones); the blend's rail on S, carried on past the patch, meets the edge between S and Q
/// within that edge's length; and at the corner opposite S a face P lies in the patch's plane.
///
/// # Errors
/// The kernel's errors reading the faces and edges.
fn wedge_behind(k: &Kernel, b: &mut Brep, patch: FaceId, made: &[FaceId]) -> Result<Option<Wedge>> {
    let tol = b.tolerance();
    let flat = |b: &Brep, f: FaceId| -> Result<Option<Vec3>> {
        match b.face(f)?.surface.as_ref() {
            Some(s) => {
                let s = s.is_planar(k, tol)?;
                Ok(s.is_planar.then_some(s.normal))
            }
            None => Ok(None),
        }
    };
    let Some(plane) = flat(b, patch)? else {
        return Ok(None);
    };
    let edges = face_edges(b, patch)?;
    if edges.len() != 3 {
        return Ok(None);
    }
    let mut sides = Vec::with_capacity(3);
    for &e in &edges {
        let across = edge::faces(b, e, None)?;
        let &[f, g] = across.as_slice() else {
            return Ok(None);
        };
        sides.push((e, if f == patch { g } else { f }));
    }
    // the one edge that turns the other way than both others is the blend's
    let mut turns = Vec::with_capacity(3);
    for &(e, _) in &sides {
        // a sheet's edges turn neither way
        if !edge_bounds_material(b, e)? {
            return Ok(None);
        }
        turns.push(is_concave_edge(k, b, e)?);
    }
    let (&[a, b_side, c], &[turn_a, turn_b, turn_c]) = (sides.as_slice(), turns.as_slice()) else {
        return Ok(None);
    };
    let ((blend, blend_face), one, two) = if turn_b == turn_c && turn_a != turn_b {
        (a, b_side, c)
    } else if turn_a == turn_c && turn_a != turn_b {
        (b_side, a, c)
    } else if turn_a == turn_b && turn_a != turn_c {
        (c, a, b_side)
    } else {
        return Ok(None);
    };
    if !made.contains(&blend_face) {
        return Ok(None);
    }
    if one.1 == two.1 {
        return Ok(None);
    }
    // either of the two can be S
    for ((s_edge, s), (q_edge, q)) in [(one, two), (two, one)] {
        let Some(normal) = flat(b, s)? else {
            continue;
        };
        let ends = |b: &Brep, e: EdgeId| -> Result<[Option<VertexId>; 2]> {
            Ok([edge::start_vertex(b, e)?, edge::end_vertex(b, e)?])
        };
        let (at_s, at_q) = (ends(b, s_edge)?, ends(b, q_edge)?);
        // W, between S and Q, and R, between S and the blend
        let w = at_s
            .into_iter()
            .flatten()
            .find(|&v| at_q.contains(&Some(v)));
        let r = at_s
            .into_iter()
            .flatten()
            .find(|&v| !at_q.contains(&Some(v)));
        let (Some(w), Some(r)) = (w, r) else {
            continue;
        };
        let between = |b: &Brep, v: VertexId, pair: [FaceId; 2]| -> Result<Option<EdgeId>> {
            for e in vertex::edges(b, v, None)? {
                let faces = edge::faces(b, e, None)?;
                if faces.len() == 2 && pair.iter().all(|f| faces.contains(f)) {
                    return Ok(Some(e));
                }
            }
            Ok(None)
        };
        let (Some(rail_edge), Some(m)) = (between(b, r, [s, blend_face])?, between(b, w, [s, q])?)
        else {
            continue;
        };
        if edge::is_closed(b, rail_edge)? || edge::is_closed(b, m)? {
            continue;
        }
        let (Some(rail), Some(path), Some(end)) = (
            Path::of(k, b, rail_edge, r, true, tol)?,
            Path::of(k, b, m, w, false, tol)?,
            edge::other_vertex(b, m, Some(w))?,
        ) else {
            continue;
        };
        // the first crossing on the edge itself: its circle may be met before where the edge is cut
        // away
        let end = path.along(vertex::point(b, end)?);
        let on_edge = |&s: &f64| {
            let to = path.along(rail.at(s));
            to > tol && to < end - tol
        };
        if let Some(past) = rail
            .meetings(&path, normal, tol)
            .into_iter()
            .find(|s| on_edge(s))
        {
            let Some(apex) = at_q.into_iter().flatten().find(|&v| v != w) else {
                continue;
            };
            if !ends(b, blend)?.contains(&Some(apex)) {
                continue;
            }
            // the patch carries P on: P is there, across the corner
            let mut carries_on = false;
            for e in vertex::edges(b, apex, None)? {
                for f in edge::faces(b, e, None)? {
                    carries_on = carries_on
                        || (f != patch
                            && flat(b, f)?
                                .is_some_and(|n| n.cross(plane).length() <= IN_ONE_PLANE));
                }
            }
            if !carries_on {
                continue;
            }
            return Ok(Some(Wedge {
                patch,
                top: s,
                sides: [(blend, blend_face), (q_edge, q)],
                rail: rail_edge,
                cross: (s_edge, [r, w]),
                apex,
                point: rail.at(past),
            }));
        }
    }
    Ok(None)
}

/// `b` with each blend that ends on a patch among the faces `made`, past a corner of the face it
/// ends on, carried on to the face across that corner (the module's words). The faces left of
/// `made` are returned. A patch the kernel does not take off, or whose neighbours it cannot read,
/// stays: the blend ends on it, and is whole so.
///
/// # Errors
/// A cancellation.
pub fn carry_on_past_corners(k: &mut Kernel, b: &mut Brep, made: &[FaceId]) -> Result<Vec<FaceId>> {
    let mut left = made.to_vec();
    for &patch in made {
        let taken = match wedge_behind(k, b, patch, &left) {
            Ok(Some(wedge)) => take_off(k, b, &wedge),
            Ok(None) => Ok(false),
            Err(e) => Err(e),
        };
        match taken {
            Ok(true) => left.retain(|&f| f != patch),
            Err(e) if e.is_cancelled() => return Err(e),
            Ok(false) | Err(_) => {}
        }
    }
    Ok(left)
}

/// Takes `wedge`'s patch off `b`, the blend and Q carried on to where they meet. Whether it did:
/// not where one of the two does not continue as itself, where their crossing does not run from
/// corner to corner beside the wedge, or where a corner of the body lies in it.
///
/// # Errors
/// A stop asked for; the kernel's errors reading the faces and those of the edit ([`close_tip`]).
fn take_off(k: &mut Kernel, b: &mut Brep, wedge: &Wedge) -> Result<bool> {
    let ends = [vertex::point(b, wedge.apex)?, wedge.point];
    let mut longer = Vec::new();
    for (_, f) in wedge.sides {
        let Some(surface) = continued(k, b, f, ends)? else {
            return Ok(false);
        };
        longer.push((f, surface));
    }
    let [(_, one), (_, two)] = longer.as_slice() else {
        return Ok(false);
    };
    let bounds = Bounds::of(k, b, wedge, [one, two])?;
    if bounds.hold_a_corner(k, b, wedge)? {
        return Ok(false);
    }
    let Some(sharp) = crossing(k, [one, two], ends, b.tolerance())? else {
        return Ok(false);
    };
    // of a closed crossing, the piece kept can be the one round the other way
    let middle = sharp.natural_interval().evaluate(0.5);
    let middle = sharp.evaluate_point(k, middle)?;
    if !bounds.between_flats(k, middle)? {
        return Ok(false);
    }
    // the edit itself carries on a plane, and a surface that reaches far enough stays as it is
    let mut grown = Vec::new();
    for (f, surface) in longer {
        let Some(old) = b.face(f)?.surface.as_ref() else {
            continue;
        };
        if !matches!(surface.kind(), SurfaceKind::Plane(_))
            && old.natural_uv_domain_with_nurb(k)? != surface.natural_uv_domain_with_nurb(k)?
        {
            grown.push((f, surface));
        }
    }
    close_tip(
        k,
        b,
        Tip {
            face: wedge.patch,
            rails: wedge.sides.map(|(e, _)| e),
            onward: (wedge.rail, wedge.sides[0].1),
            cross: wedge.cross,
            apex: wedge.apex,
            point: wedge.point,
            sharp,
            longer: grown,
        },
    )?;
    Ok(true)
}

/// The signed distance of `p` from `surface` along the surface's normal at its nearest point.
///
/// # Errors
/// The kernel's errors finding that point; [`BlendFailure::RemovalRefused`] where it finds none.
fn above(k: &Kernel, surface: &Surface, p: Point3) -> Result<f64> {
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let at = surface.drop_point::<NoObject>(k, p, &domain, &DropPointOptions::default())?;
    if !at.success {
        return Err(SolidError::blend(
            OP,
            BlendFailure::RemovalRefused(RemovalRefusal::FaceGrowsPastDomain),
        ));
    }
    let foot = surface.evaluate_point(k, at.result_uv)?;
    let normal = surface.evaluate_normal(k, at.result_uv, Side::Left, Side::Left)?;
    Ok((p - foot).dot(normal.unitize()?))
}

/// The four surfaces round a wedge, each with a corner of the wedge off it: S, the patch, the
/// blend and Q.
struct Bounds {
    surfaces: [(Surface, Point3); 4],
    /// The box of the wedge's corners.
    around: Extent3d,
    /// The body's tolerance.
    tol: f64,
}

impl Bounds {
    /// Those of `wedge` in `b`, with the blend's and Q's surfaces as they are continued.
    ///
    /// # Errors
    /// The kernel's errors reading the faces.
    fn of(k: &Kernel, b: &Brep, wedge: &Wedge, [blend, q]: [&Surface; 2]) -> Result<Self> {
        let [r, w] = wedge.cross.1;
        let (r, w) = (vertex::point(b, r)?, vertex::point(b, w)?);
        let apex = vertex::point(b, wedge.apex)?;
        let of = |f: FaceId| -> Result<Surface> {
            match b.face(f)?.surface.as_ref() {
                Some(s) => s.copy(k),
                None => Err(SolidError::invalid_input(OP, "a face without a surface")),
            }
        };
        let mut around = Extent3d::new();
        for p in [r, w, apex, wedge.point] {
            around.add_point(p);
        }
        Ok(Self {
            surfaces: [
                (of(wedge.top)?, apex),
                (of(wedge.patch)?, wedge.point),
                (blend.copy(k)?, w),
                (q.copy(k)?, r),
            ],
            around,
            tol: b.tolerance(),
        })
    }

    /// Whether `p` lies on the wedge's side of `surface`, off it by more than the tolerance.
    fn inside(&self, k: &Kernel, (surface, corner): &(Surface, Point3), p: Point3) -> Result<bool> {
        let (at, wedge) = (above(k, surface, p)?, above(k, surface, *corner)?);
        Ok(at * wedge.signum() > self.tol)
    }

    /// Whether `p` lies between S and the patch, on the wedge's side of both.
    fn between_flats(&self, k: &Kernel, p: Point3) -> Result<bool> {
        let [top, patch, ..] = &self.surfaces;
        Ok(self.inside(k, top, p)? && self.inside(k, patch, p)?)
    }

    /// Whether another corner of the body than `wedge`'s own lies in it: that of a hollow there,
    /// say, whose shell would be left outside the body.
    ///
    /// # Errors
    /// The kernel's errors reading the vertices and measuring them from the surfaces.
    fn hold_a_corner(&self, k: &Kernel, b: &Brep, wedge: &Wedge) -> Result<bool> {
        let own = [wedge.cross.1[0], wedge.cross.1[1], wedge.apex];
        // a curved side bulges out of the corners' box by less than the box's own size
        let mut around = self.around;
        around.expand_absolute(around.size().length());
        'corners: for &v in b.vertex_list() {
            let p = vertex::point(b, v)?;
            if own.contains(&v) || !around.contains_point(p, 0.0) {
                continue;
            }
            for bound in &self.surfaces {
                if !self.inside(k, bound, p)? {
                    continue 'corners;
                }
            }
            return Ok(true);
        }
        Ok(false)
    }
}

/// The surface of `f` continued as itself over `points` and the room their distance leaves
/// around them; `None` for a surface that does not continue so.
///
/// # Errors
/// The kernel's errors continuing it.
fn continued(k: &Kernel, b: &Brep, f: FaceId, points: [Point3; 2]) -> Result<Option<Surface>> {
    let tol = b.tolerance();
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(None);
    };
    if let SurfaceKind::Plane(plane) = surface.kind() {
        let room = points[0].distance(points[1]);
        let mut domain = Extent2d::new();
        for p in points {
            let at = plane.project_point_to_uv_domain(p);
            domain.add_point(Point2::new(at.x - room, at.y - room));
            domain.add_point(Point2::new(at.x + room, at.y + room));
        }
        let mut surface = surface.copy(k)?;
        if let SurfaceKind::Plane(plane) = surface.kind_mut() {
            plane.update_analytical_domain(&domain);
        }
        return Ok(Some(surface));
    }
    let continued = continued_surface(k, b, f, &points, tol)?;
    if !continued.exact || continued.gap > tol {
        return Ok(None);
    }
    let surface = continued.surface;
    if !OffsetSurface::continues_as_itself(&surface) {
        return Ok(Some(surface));
    }
    // a trim that ends on the very side of the surface is not proved to lie on it
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let (room_u, room_v) = (domain.size().x * ROOM, domain.size().y * ROOM);
    let (mut lo, mut hi) = (domain.min(), domain.max());
    for p in points {
        let at = surface.drop_point::<NoObject>(k, p, &domain, &DropPointOptions::default())?;
        if at.success {
            lo.x = lo.x.min(at.result_uv.x - room_u);
            lo.y = lo.y.min(at.result_uv.y - room_v);
            hi.x = hi.x.max(at.result_uv.x + room_u);
            hi.y = hi.y.max(at.result_uv.y + room_v);
        }
    }
    OffsetSurface::continue_as_itself(k, &surface, lo, hi).map(Some)
}

/// Where the surfaces `one` and `two` meet, from the first of `ends` to the second: a segment for
/// two planes, else the piece between them of the surfaces' crossing. `None` where no one curve of
/// the crossing runs through both ends within `tol`.
///
/// # Errors
/// The kernel's errors crossing them.
fn crossing(
    k: &Kernel,
    [one, two]: [&Surface; 2],
    ends: [Point3; 2],
    tol: f64,
) -> Result<Option<Curve>> {
    if matches!(
        (one.kind(), two.kind()),
        (SurfaceKind::Plane(_), SurfaceKind::Plane(_))
    ) {
        let [from, to] = ends;
        return Ok(Some(Curve::from(Line::create_line_segment(
            3, from, to, None,
        )?)));
    }
    let (curves, status) = intersect_surfaces_within(k, one, two, Some(TRACED * tol));
    status?;
    for mut curve in curves {
        let span = curve.natural_interval();
        let mut at = [0.0; 2];
        let mut through = true;
        for (at, p) in at.iter_mut().zip(ends) {
            let foot = curve.drop_point(k, &span, p, None, tol, None, SolverOperation::Minimize)?;
            through &= foot.success && foot.distance <= tol;
            *at = foot.parameter;
        }
        let [from, to] = at;
        if !through || from == to {
            continue;
        }
        let mut piece = Extent1d::from_raw(from.min(to), from.max(to));
        curve.trim(k, &mut piece, TrimMode::Notify)?;
        if from > to {
            let span = curve.natural_interval();
            curve.reverse_parameterization(k, &span)?;
        }
        return Ok(Some(curve));
    }
    Ok(None)
}
