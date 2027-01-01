//! Not upstream: faces moved out by at least half the width of a hole or pocket among them.
//!
//! Grown walls fill such a hole: every point of it lies within the move of the hole's own sides.
//! The local operation keeps every face, so it was refused there: a bore's offset by its radius
//! or more has no surface, and a pocket's sides pass through each other. The move of the body
//! with the hole filled is the same solid, and has none of those faces.
//!
//! A hole is a set of faces reached from a face across edges that are not convex, and it is
//! filled only by an exact certificate ([`filled_by`]): it opens through holes in planar faces
//! alone, all square to one line; it lies on the body's side of each; and it is round about that
//! line and nowhere wider than the move from it ([`round_within`]), or lies between two planes
//! square to those faces, at most twice the move apart. From a point of the hole, the segment
//! away from the line, or to the nearer plane, is no longer than the move and meets none of the
//! mouths, so it leaves the hole through one of its sides. Over a mouth the face it opens through
//! runs on, moved or not.
//!
//! All its faces move, and so does a face it opens through: a hole whose sides alone are moved
//! together is left to the refusal.
//!
//! **An inward shell** is refused the same way for a round hole in a part of the body that stays
//! solid: the bore through a counterbore's floor or up into a boss, where the floor or the boss
//! is no thicker than the wall leaves solid (solidcraft#44084, solidcraft#43985). The faces beside
//! the hole have no inset there, and with the hole in them they are no feature that comes off
//! ([`crate::offset::thin_features`]). The hole grown by the wall lies clear of the hollow, so the
//! hollow is that of the body with the hole filled. [`shell_filling_holes`] shells that body and
//! cuts the hole out again. Which holes to fill is only guessed ([`beside_a_hollow`]); the shell
//! made is given only where no point tested of its hollow lies in a hole grown by the wall
//! ([`reaches_into`]) or nearer than the wall to the body's outside ([`wall_kept`]).

use std::collections::BTreeSet;

use crate::blend::feature_executive::{defeature_and_rebuild, RebuildBrepType};
use crate::boolean::api_brep::boolean_difference;
use crate::error::{EntityRef, Result};
use crate::geom::axis2_placement::Axis2Placement;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::offset::offset_executive::consumed::{beyond_shoulder, plane, within_width, Plane};
use crate::offset::offset_executive::p2::ShellOptions;
use crate::offset::offset_executive::patch_solid::inherit;
use crate::offset::thin_features::{
    at_tolerance, oriented_cylinder, remove_cap_rims, shell_brep_noted, slab_directions,
    ShellNotes, TANGENT_DEG,
};
use crate::offset::wall_room::{edge_points, wall_kept};
use crate::primitive::api_primitives::create_cylinder_on;
use crate::query::api_queries::face_closest_point;
use crate::query::brep::{BrepQuery, LiveBrepObjects};
use crate::query::distance_bound::face_distance_lower_bound;
use crate::surface::surface::SurfaceKind;
use crate::topology::brep::p2::is_manifold_solid;
use crate::topology::edgeuse::{p1 as eu1, p2 as eu2};
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge, loopuse, vertex, Brep, BrepId, EdgeId, FaceId};

/// The body of a closest-point query on one body.
const ONE: BrepId = BrepId::from_index(0);

/// The faces reached from `seed` across edges that are not convex: a hole's sides and its floor.
/// `None` where they are every face of `b`.
fn hole_from(k: &Kernel, b: &mut Brep, seed: FaceId) -> Result<Option<Vec<FaceId>>> {
    let all = b.faces().ids().count();
    let mut found: BTreeSet<FaceId> = BTreeSet::from([seed]);
    let mut todo = vec![seed];
    while let Some(f) = todo.pop() {
        let outer = crate::topology::face::p2::outer_faceuse(b, f)?;
        for e in face_edges(b, f)? {
            let faces = edge::faces(b, e, None)?;
            let [x, y] = faces.as_slice() else {
                continue;
            };
            let next = if *x == f { *y } else { *x };
            if found.contains(&next) {
                continue;
            }
            // the use of the edge on `f`'s face use that faces out of the material
            let mut on_f = None;
            for u in edge::edgeuses(b, e, None, None)? {
                if eu1::face(b, u)? == Some(f) && eu1::faceuse(b, u)? == outer {
                    on_f = Some(u);
                }
            }
            let Some(eu) = on_f else {
                continue;
            };
            if eu2::is_tangent_sector(k, b, eu, TANGENT_DEG, false, true)?
                || !eu2::is_convex_radial_sector(k, b, eu, 5, false, TANGENT_DEG)?
            {
                found.insert(next);
                todo.push(next);
            }
        }
        if found.len() >= all {
            return Ok(None);
        }
    }
    Ok(Some(found.into_iter().collect()))
}

/// Where a hole opens ([`mouths`]).
struct Mouths {
    /// The planar faces it opens through, and each one's plane.
    through: Vec<FaceId>,
    planes: Vec<Plane>,
    /// The edges round its mouths.
    edges: Vec<EdgeId>,
}

/// Where the hole `faces` opens. `None` where a mouth is no hole in a planar face.
fn mouths(b: &Brep, faces: &[FaceId]) -> Result<Option<Mouths>> {
    let mut through: Vec<FaceId> = Vec::new();
    let mut planes = Vec::new();
    let mut edges = Vec::new();
    for &f in faces {
        for e in face_edges(b, f)? {
            for u in edge::edgeuses(b, e, None, None)? {
                let Some(g) = eu1::face(b, u)? else {
                    continue;
                };
                if faces.contains(&g) {
                    continue;
                }
                let l = match eu1::loopuse(b, u)? {
                    Some(lu) => loopuse::loop_(b, lu)?,
                    None => None,
                };
                let Some(l) = l else {
                    return Ok(None);
                };
                if loopuse::is_outer_loop(b, l)? {
                    return Ok(None);
                }
                if !through.contains(&g) {
                    let Some(p) = plane(b, g)? else {
                        return Ok(None);
                    };
                    through.push(g);
                    planes.push(p);
                }
                if !edges.contains(&e) {
                    edges.push(e);
                }
            }
        }
    }
    Ok(Some(Mouths {
        through,
        planes,
        edges,
    }))
}

/// How far apart the unit normals of two mouths' planes may turn and still count as parallel:
/// the rounding of a unit vector's components, nothing more.
const PARALLEL: f64 = 1e-12;

/// Whether the planes `planes` that the hole `faces` opens through are parallel, and the hole lies
/// on the body's side of each.
fn square_mouths(k: &Kernel, b: &Brep, faces: &[FaceId], planes: &[Plane]) -> Result<bool> {
    let Some(first) = planes.first() else {
        return Ok(false);
    };
    for p in planes {
        if first.normal.cross(p.normal).length() > PARALLEL {
            return Ok(false);
        }
        // the body's side of the face the hole opens through
        let within = Plane {
            origin: p.origin,
            normal: -p.normal,
        };
        if !beyond_shoulder(k, b, faces, within)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether the hole `faces` is round about one line along `n` and nowhere wider than `wall` from
/// it: every face a cylinder or a cone about that line or a plane square to it, and every vertex
/// at most `wall` away, within the body's tolerance (a cylinder's or a cone's faces are widest at
/// their ends). Read off the definitions: a slab's hulls stand off a bore, so they never prove one
/// of exactly twice the wall. From a point of the hole the segment square to the line and away
/// from it is no longer than the wall and leaves through a side.
fn round_within(b: &Brep, faces: &[FaceId], n: Vec3, wall: f64) -> Result<bool> {
    let tolerance = b.tolerance();
    let mut line: Option<Point3> = None;
    for &f in faces {
        if let Some(p) = plane(b, f)? {
            if p.normal.cross(n).length() > PARALLEL {
                return Ok(false);
            }
            continue;
        }
        let Some(surface) = b.face(f)?.surface.as_ref() else {
            return Ok(false);
        };
        let SurfaceKind::Cone(c) = surface.kind() else {
            return Ok(false);
        };
        let position = c.rev().position();
        let (at, axis) = (position.origin(), position.z_axis().unitize()?);
        let apart = |q: Point3| (q - at).cross(n).length();
        if axis.cross(n).length() > PARALLEL || line.is_some_and(|q| apart(q) > tolerance) {
            return Ok(false);
        }
        line = Some(at);
    }
    let Some(line) = line else {
        return Ok(false);
    };
    for &f in faces {
        for e in face_edges(b, f)? {
            let (from, to) = edge::start_end_vertices(b, e)?;
            for v in [from, to].into_iter().flatten() {
                let away = (vertex::point(b, v)? - line).cross(n).length();
                if away.is_nan() || away > wall + tolerance {
                    return Ok(false);
                }
            }
        }
    }
    Ok(true)
}

/// Whether `moved`, moved out by `wall`, provably fill the hole `faces` (the module's certificate).
fn filled_by(k: &Kernel, b: &Brep, faces: &[FaceId], moved: &[FaceId], wall: f64) -> Result<bool> {
    if !faces.iter().all(|f| moved.contains(f)) {
        return Ok(false);
    }
    let Some(Mouths {
        through,
        planes,
        edges,
    }) = mouths(b, faces)?
    else {
        return Ok(false);
    };
    let Some(first) = planes.first().copied() else {
        return Ok(false);
    };
    // (a face it opens through moves too)
    if !through.iter().any(|g| moved.contains(g)) || !square_mouths(k, b, faces, &planes)? {
        return Ok(false);
    }
    if round_within(b, faces, first.normal, wall)? {
        return Ok(true);
    }
    let directions = slab_directions(b, first.normal, &edges)?;
    within_width(k, b, faces, &directions, 2.0 * wall)
}

/// `b` with the hole `faces` filled; `None` where the hole does not come off.
fn fill(k: &mut Kernel, b: &Brep, faces: &[FaceId]) -> Result<Option<Brep>> {
    let mut filled = b.clone_standing_for_self_keeping_definitions()?;
    match defeature_and_rebuild(
        k,
        &mut filled,
        faces,
        RebuildBrepType::ExtendSurface,
        RebuildBrepType::None,
    ) {
        Ok(Some(_)) => {}
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        _ => return Ok(None),
    }
    filled.refresh_cached_topology();
    remove_cap_rims(k, b, &mut filled, faces)?;
    let whole = filled
        .faces()
        .ids()
        .all(|f| b.face(f).is_ok() && !faces.contains(&f));
    Ok((whole && is_manifold_solid(&filled)?).then_some(filled))
}

/// The solid `b` with every hole filled that its faces `moved`, moved out by `distance`, provably
/// fill (the module's certificate), and the faces of `moved` that are left: moved, they give the
/// move of `b`. `None` where they fill none.
///
/// # Errors
///
/// A cancellation, or an unported step, of any call made; any other failure is `None`.
pub fn fill_narrow_holes(
    k: &mut Kernel,
    b: &Brep,
    moved: &[FaceId],
    distance: f64,
) -> Result<Option<(Brep, Vec<FaceId>)>> {
    match filling_holes(k, b, moved, distance) {
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(None),
        ok => ok,
    }
}

/// [`fill_narrow_holes`], any failure of a step its own.
fn filling_holes(
    k: &mut Kernel,
    b: &Brep,
    moved: &[FaceId],
    distance: f64,
) -> Result<Option<(Brep, Vec<FaceId>)>> {
    if !(distance.is_finite() && distance > 0.0) {
        return Ok(None);
    }
    let mut current = b.clone_standing_for_self_keeping_definitions()?;
    // the walk steps off the edges on the faces, so it reads a private copy
    let mut probe = current.clone_standing_for_self()?;
    let mut left = moved.to_vec();
    // a counterbore's floor is whole only once the bore in it is filled, so the hole round it is
    // one in a planar face only then: round again until none is left
    loop {
        let before = left.len();
        let mut seen: BTreeSet<FaceId> = BTreeSet::new();
        for f in left.clone() {
            k.check_cancelled("offset::filled_holes")?;
            if seen.contains(&f) {
                continue;
            }
            let Some(faces) = hole_from(k, &mut probe, f)? else {
                continue;
            };
            seen.extend(faces.iter().copied());
            if !filled_by(k, &current, &faces, &left, distance)? {
                continue;
            }
            if let Some(filled) = fill(k, &current, &faces)? {
                current = filled;
                probe = current.clone_standing_for_self()?;
                left.retain(|f| !faces.contains(f));
            }
        }
        if left.len() == before {
            break;
        }
    }
    Ok((left.len() < moved.len()).then_some((current, left)))
}

/// A round hole of one radius with a flat end or none, as the cylinder that fills it.
struct Plug {
    /// The cylinder's frame: its origin on the axis in the plane of a mouth, its z axis into the
    /// body.
    frame: Axis2Placement,
    radius: f64,
    /// From that mouth to the other one, or to the floor.
    depth: f64,
    /// The hole's faces on the cylinder, and its floor where it has one.
    sides: Vec<FaceId>,
    floor: Option<FaceId>,
    /// An edge round each end of it.
    rims: [Option<EdgeId>; 2],
}

/// The hole `faces` of `b` as a [`Plug`]; `None` for any other kind of hole.
fn plug(k: &Kernel, b: &Brep, faces: &[FaceId]) -> Result<Option<Plug>> {
    let tolerance = b.tolerance();
    let Some(Mouths { planes, .. }) = mouths(b, faces)? else {
        return Ok(None);
    };
    let Some(first) = planes.first().copied() else {
        return Ok(None);
    };
    if !square_mouths(k, b, faces, &planes)?
        || !round_within(b, faces, first.normal, f64::INFINITY)?
    {
        return Ok(None);
    }
    let into = -first.normal;
    let (mut round, mut sides, mut floor) = (None, Vec::new(), None);
    let mut ends: Vec<Point3> = planes.iter().skip(1).map(|p| p.origin).collect();
    for &f in faces {
        if let Some(p) = plane(b, f)? {
            floor = Some(f);
            ends.push(p.origin);
            continue;
        }
        let Some((at, axis, radius, false)) = oriented_cylinder(k, b, f)? else {
            return Ok(None);
        };
        if round.is_some_and(|(_, _, r): (Point3, Vec3, f64)| (r - radius).abs() > tolerance) {
            return Ok(None);
        }
        round = round.or(Some((at, axis, radius)));
        sides.push(f);
    }
    // one mouth and a floor, or two mouths
    let (Some((at, axis, radius)), &[end], Some(&side)) = (round, ends.as_slice(), sides.first())
    else {
        return Ok(None);
    };
    let depth = into.dot(end - first.origin);
    let Some(surface) = b.face(side)?.surface.as_ref() else {
        return Ok(None);
    };
    let SurfaceKind::Cone(c) = surface.kind() else {
        return Ok(None);
    };
    if depth.is_nan() || depth <= tolerance {
        return Ok(None);
    }
    let origin = at + axis * axis.dot(first.origin - at);
    let seam = c.rev().position().x_axis().unitize()?;
    let mut rims = [None; 2];
    for &f in &sides {
        for e in face_edges(b, f)? {
            let (Some(v), Some(w)) = edge::start_end_vertices(b, e)? else {
                continue;
            };
            let up = |v| Ok::<_, crate::error::SolidError>(into.dot(vertex::point(b, v)? - origin));
            let (from, to) = (up(v)?, up(w)?);
            for (rim, height) in rims.iter_mut().zip([0.0, depth]) {
                if (from - height).abs() <= tolerance && (to - height).abs() <= tolerance {
                    *rim = rim.or(Some(e));
                }
            }
        }
    }
    Ok(Some(Plug {
        frame: Axis2Placement::new(origin, seam, into.cross(seam)),
        radius,
        depth,
        sides,
        floor,
        rims,
    }))
}

impl Plug {
    /// How much deeper than the hole its copy grown by `wall` is: a floor grows, a mouth does not.
    fn deeper(&self, wall: f64) -> f64 {
        if self.floor.is_some() {
            wall
        } else {
            0.0
        }
    }

    /// The heights looked at: [`HEIGHTS`] over the hole's depth, and the floor of its copy grown by
    /// `wall`.
    fn heights(&self, wall: f64) -> Vec<f64> {
        let mut heights: Vec<f64> = (0..HEIGHTS)
            .map(|i| self.depth * f64::from(i) / f64::from(HEIGHTS - 1))
            .collect();
        if self.floor.is_some() {
            heights.push(self.depth + self.deeper(wall));
        }
        heights
    }

    /// The hole as a solid, its faces and rims carrying what the hole's carry in `b`.
    fn solid(&self, k: &mut Kernel, b: &Brep) -> Result<Brep> {
        let mut made = create_cylinder_on(k, &self.frame, self.radius, self.depth)?;
        at_tolerance(&mut made, b.tolerance())?;
        let (origin, into) = (self.frame.origin(), self.frame.z_axis());
        for f in made.faces().ids().collect::<Vec<_>>() {
            let like = match plane(&made, f)? {
                None => self.sides.first().copied(),
                Some(p) if p.normal.dot(into) > 0.0 => self.floor,
                Some(_) => None,
            };
            if let Some(like) = like {
                inherit(b, EntityRef::Face(like), &mut made, EntityRef::Face(f))?;
            }
        }
        for e in made.edges().ids().collect::<Vec<_>>() {
            let (Some(v), Some(w)) = edge::start_end_vertices(&made, e)? else {
                continue;
            };
            let low = |v| {
                Ok::<_, crate::error::SolidError>(
                    into.dot(vertex::point(&made, v)? - origin) < 0.5 * self.depth,
                )
            };
            let (from, to) = (low(v)?, low(w)?);
            // (the seam runs from one end to the other)
            if from != to {
                continue;
            }
            let [mouth, end] = self.rims;
            if let Some(rim) = if from { mouth } else { end } {
                inherit(b, EntityRef::Edge(rim), &mut made, EntityRef::Edge(e))?;
            }
        }
        Ok(made)
    }
}

/// How far from every wall, in walls, [`beside_a_hollow`] asks a point to be. Outside a right
/// angle between two walls the inset's sharp corner is 1.42 walls from both.
const PAST_CORNERS: f64 = 1.5;

/// How many heights of a hole are looked at ([`Plug::heights`]), and how many places round it
/// ([`beside_a_hollow`]).
const HEIGHTS: u32 = 5;
const PLACES: u32 = 8;

/// Whether the hollow of `b` under a wall of `wall`, the faces `open` open, is sure to come up to
/// the grown hole `of` (its faces `faces`): a point of that hole's side, or of the ring round its
/// floor, lies farther than [`PAST_CORNERS`] walls from every other wall. It lies inside `b`: the
/// way to it from the hole starts in the material and is one wall long. `false` decides nothing:
/// the hole is then filled and the shell judged.
fn beside_a_hollow(
    k: &Kernel,
    b: &Brep,
    open: &[FaceId],
    faces: &[FaceId],
    of: &Plug,
    wall: f64,
) -> Result<bool> {
    let walls: Vec<FaceId> = b
        .faces()
        .ids()
        .filter(|f| !open.contains(f) && !faces.contains(f))
        .collect();
    let want = PAST_CORNERS * wall;
    let (origin, into) = (of.frame.origin(), of.frame.z_axis());
    for height in of.heights(wall) {
        for i in 0..PLACES {
            k.check_cancelled("offset::filled_holes::beside_a_hollow")?;
            let (sin, cos) =
                crate::math::det::sin_cos(std::f64::consts::TAU * f64::from(i) / f64::from(PLACES));
            let out = of.frame.x_axis() * cos + of.frame.y_axis() * sin;
            let at = origin + into * height + out * (of.radius + wall);
            let mut clear = true;
            for &f in &walls {
                clear = match face_distance_lower_bound(k, b, f, at, want) {
                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                    Err(_) => false,
                    Ok(away) => away >= want,
                };
                if !clear {
                    break;
                }
            }
            if clear {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether the hollow of `made`, a shell of `b`, reaches into the hole `of` grown by `wall`: a point
/// tested of a face of `made` lies in it and is not on `b`. Tested are the ends, the middle and the
/// quarters of the face's edges, and its nearest point to places on the hole's axis: of a plane or
/// a cylinder along the axis, or a plane square to it, none is nearer.
fn reaches_into(k: &mut Kernel, b: &Brep, made: &Brep, of: &Plug, wall: f64) -> Result<bool> {
    let on = 10.0 * made.tolerance().max(b.tolerance());
    let (origin, into) = (of.frame.origin(), of.frame.z_axis());
    let mut read = made.clone_standing_for_self_keeping_definitions()?;
    let query = BrepQuery::of_brep(&read);
    let identity = query.effective_identity();
    let objects = LiveBrepObjects::new(&mut read, &identity, None)?;
    for f in made.faces().ids() {
        k.check_cancelled("offset::filled_holes::reaches_into")?;
        let mut points = edge_points(k, made, f)?;
        for height in of.heights(wall) {
            let at = origin + into * height;
            let far = match face_distance_lower_bound(k, made, f, at, of.radius + wall) {
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(_) => false,
                Ok(bound) => bound >= of.radius + wall,
            };
            if !far {
                points.push(face_closest_point(k, &(ONE, made), &objects, (ONE, f), at)?.point);
            }
        }
        for p in points {
            let height = into.dot(p - origin);
            let away = (p - origin).cross(into).length();
            if away >= of.radius + wall - on
                || height <= on
                || height >= of.depth + of.deeper(wall) - on
            {
                continue;
            }
            let mut on_b = false;
            for g in b.faces().ids() {
                // (a bound that cannot be had does not clear the point of the face)
                on_b = match face_distance_lower_bound(k, b, g, p, on) {
                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                    Err(_) => true,
                    Ok(bound) => bound < on,
                };
                if on_b {
                    break;
                }
            }
            if !on_b {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The inward shell of the solid `b` (`options`), its faces `open` left open, that was refused for
/// faces with no inset beside a round hole: the shell of `b` with such holes filled, and the holes
/// cut out again (module docs). `None` where there is no such hole, a step does not build, or the
/// hollow is nearer to a hole, or to another wall, than asked: the caller's refusal stands. The
/// body shelled has fewer faces than `b`, so a shell of it that comes here in turn ends.
///
/// # Errors
///
/// A cancellation, or an unported step, of any call made.
pub(super) fn shell_filling_holes(
    k: &mut Kernel,
    b: &Brep,
    options: ShellOptions,
    open: &[FaceId],
) -> Result<Option<(Brep, ShellNotes)>> {
    match shelling_filled(k, b, options, open) {
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(None),
        ok => ok,
    }
}

/// [`shell_filling_holes`], any failure of a step its own.
fn shelling_filled(
    k: &mut Kernel,
    b: &Brep,
    options: ShellOptions,
    open: &[FaceId],
) -> Result<Option<(Brep, ShellNotes)>> {
    let wall = -options.offset.distance;
    let usable = wall.is_finite() && wall > 0.0 && options.create_offset_solid;
    if !usable || !is_manifold_solid(b)? {
        return Ok(None);
    }
    let mut filled = b.clone_standing_for_self_keeping_definitions()?;
    // the walk steps off the edges on the faces, so it reads a private copy
    let mut probe = filled.clone_standing_for_self()?;
    let mut plugs: Vec<Plug> = Vec::new();
    // (a hole round the mouth of another is whole only once that one is filled)
    loop {
        let before = plugs.len();
        let mut seen: BTreeSet<FaceId> = BTreeSet::new();
        for f in filled.faces().ids().collect::<Vec<_>>() {
            k.check_cancelled("offset::filled_holes")?;
            if seen.contains(&f) || !matches!(oriented_cylinder(k, b, f)?, Some((.., false))) {
                continue;
            }
            let Some(faces) = hole_from(k, &mut probe, f)? else {
                continue;
            };
            seen.extend(faces.iter().copied());
            if faces.iter().any(|f| open.contains(f)) {
                continue;
            }
            let Some(hole) = plug(k, &filled, &faces)? else {
                continue;
            };
            if beside_a_hollow(k, &filled, open, &faces, &hole, wall)? {
                continue;
            }
            if let Some(without) = fill(k, &filled, &faces)? {
                filled = without;
                probe = filled.clone_standing_for_self()?;
                plugs.push(hole);
            }
        }
        if plugs.len() == before {
            break;
        }
    }
    if plugs.is_empty() {
        return Ok(None);
    }
    let (mut made, notes) = shell_brep_noted(k, &filled, options, open)?;
    // (the last one filled first, so that each opens through its mouths)
    for hole in plugs.iter().rev() {
        let had = made.faces().ids().count();
        let solid = hole.solid(k, b)?;
        made = boolean_difference(k, made, solid)?;
        // its side, and its floor: it opens through nothing but its mouths
        if made.faces().ids().count() != had + 1 + usize::from(hole.floor.is_some()) {
            return Ok(None);
        }
    }
    made.refresh_cached_topology();
    for hole in &plugs {
        if reaches_into(k, b, &made, hole, wall)? {
            return Ok(None);
        }
    }
    let whole = is_manifold_solid(&made)? && wall_kept(k, b, &made, open, wall)?;
    Ok(whole.then_some((made, notes)))
}
