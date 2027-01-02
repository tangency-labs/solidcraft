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
//! cuts the hole out again. Which holes to fill is only guessed ([`beside_a_hollow`]). The shell
//! made is checked: a hole that the hollow comes too near to ([`reaches_into`]) is left as it is and
//! the shell made again, and a hollow nearer than the wall to another wall ([`wall_kept`]) is
//! refused. Both checks are sampled, not a certificate.

use std::collections::BTreeSet;

use crate::blend::feature_executive::{defeature_and_rebuild, RebuildBrepType};
use crate::boolean::api_brep::boolean_difference;
use crate::error::{EntityRef, Result};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::object::NotifyOperation;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::offset::offset_executive::consumed::{beyond_shoulder, plane, within_width, Plane};
use crate::offset::offset_executive::patch_solid::inherit;
use crate::offset::thin_features::{
    at_tolerance, oriented_cylinder, remove_cap_rims, slab_directions, TANGENT_DEG,
};
use crate::offset::wall_room::{close_points, edge_points, hollow_faces, wall_kept, CLOSE};
use crate::primitive::api_primitives::create_cylinder_on;
use crate::query::api_queries::face_closest_point;
use crate::query::brep::{BrepQuery, LiveBrepObjects};
use crate::query::distance_bound::face_distance_lower_bound;
use crate::surface::surface::SurfaceKind;
use crate::topology::brep::p2::{brep_ref, is_manifold_solid, notify, NotifyArg};
use crate::topology::brep::p3::edit_brep;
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
    /// How many times over the holes that lay in its mouths were filled before it.
    round: usize,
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
        round: 0,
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

    /// The hole as a solid, its faces and rims carrying what the hole's carry in `b`.
    fn solid(&self, k: &mut Kernel, b: &Brep) -> Result<Brep> {
        let mut made = create_cylinder_on(k, &self.frame, self.radius, self.depth)?;
        at_tolerance(&mut made, b.tolerance())?;
        let (origin, into) = (self.frame.origin(), self.frame.z_axis());
        let (mut side, mut cap) = (None, None);
        for f in made.faces().ids().collect::<Vec<_>>() {
            let like = match plane(&made, f)? {
                None => {
                    side = Some(f);
                    self.sides.first().copied()
                }
                Some(p) if self.floor.is_some() && p.normal.dot(into) > 0.0 => self.floor,
                Some(_) => {
                    cap = Some(f);
                    None
                }
            };
            if let Some(like) = like {
                inherit(b, EntityRef::Face(like), &mut made, EntityRef::Face(f))?;
            }
        }
        // a side in several faces (two halves, as SolidCraft stores a round hole) is one face now:
        // it carries what each of them does, joined as where faces merge. Each is lent to an end
        // that goes in the cut
        if let (Some(side), Some(cap)) = (side.map(EntityRef::Face), cap.map(EntityRef::Face)) {
            for &other in self.sides.iter().skip(1) {
                inherit(b, EntityRef::Face(other), &mut made, cap)?;
                edit_brep(k, &mut made, |_, made, scope| {
                    let body = NotifyArg::Object(brep_ref(made));
                    let [side, cap] = [side, cap].map(|f| Some(NotifyArg::Entity(f)));
                    let merge = NotifyOperation::MergeInBrep;
                    notify(made, scope.env, None, merge, [side, cap, Some(body)])
                })?;
                made.clear_attributes(cap)?;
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

/// How many heights, and how many places round the hole, [`beside_a_hollow`] looks at.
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
    let mut heights: Vec<f64> = (0..HEIGHTS)
        .map(|i| of.depth * f64::from(i) / f64::from(HEIGHTS - 1))
        .collect();
    if of.floor.is_some() {
        heights.push(of.depth + of.deeper(wall));
    }
    for height in heights {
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

/// The most places on a hole's axis, and round one of its ends, [`reaches_into`] looks at; a hole
/// that needs more is not measured, and not filled.
const MOST_PLACES: u32 = 4096;

/// Whether face `f` of `b` is on a cylinder whose axis runs along `along`.
fn cylinder_along(k: &Kernel, b: &Brep, f: FaceId, along: Vec3) -> Result<bool> {
    Ok(oriented_cylinder(k, b, f)?
        .is_some_and(|(_, axis, ..)| axis.cross(along).length() <= PARALLEL))
}

/// Whether the hollow of `made`, its faces `hollow`, comes nearer than `wall` to the hole `of`, as
/// far as places about [`CLOSE`] of the wall apart show. Tested of each face of the hollow are:
///
/// - places along its edges, for lying in the hole grown by the wall;
/// - its nearest points to the hole's axis, for the same. The axis is walked: from a place the
///   face is `d` away from, no place within `d` less the grown radius `g` can show anything. Past
///   the smallest step `s`, what is missed reaches into the grown hole by at most `s² / (8 g)`, less
///   than a 2000th of the wall;
/// - its distance to places round both ends of the hole, where the nearest point to the axis can
///   lie beyond the end;
/// - where the hole has a floor: that a curved face, but for a cylinder along the hole, stays
///   farther from the floor than the wall. A flat one comes nearest over the floor's rim, its own
///   edges or, square to the hole, on the axis.
///
/// `true` too where a face cannot be measured.
fn reaches_into(
    k: &mut Kernel,
    made: &Brep,
    hollow: &[FaceId],
    of: &Plug,
    wall: f64,
) -> Result<bool> {
    let on = 10.0 * made.tolerance();
    let least = CLOSE * wall;
    let grown = of.radius + wall;
    let (origin, into) = (of.frame.origin(), of.frame.z_axis());
    let end = of.depth + of.deeper(wall);
    let inside = |p: Point3| {
        let height = into.dot(p - origin);
        let away = (p - origin).cross(into).length();
        away < grown - on && height > on && height < end - on
    };
    let round = (std::f64::consts::TAU * of.radius / least).ceil();
    if !(round <= f64::from(MOST_PLACES) && end / least <= f64::from(MOST_PLACES)) {
        return Ok(true);
    }
    let places = (8..MOST_PLACES)
        .find(|&n| f64::from(n) >= round)
        .unwrap_or(MOST_PLACES);
    let mut read = made.clone_standing_for_self_keeping_definitions()?;
    let query = BrepQuery::of_brep(&read);
    let identity = query.effective_identity();
    let objects = LiveBrepObjects::new(&mut read, &identity, None)?;
    // (a bound that cannot be had is none)
    let bound = |k: &Kernel, f: FaceId, at: Point3, want: f64| match face_distance_lower_bound(
        k, made, f, at, want,
    ) {
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(0.0),
        Ok(bound) => Ok(bound.max(0.0)),
    };
    for &f in hollow {
        let mut points = edge_points(k, made, f)?;
        points.extend(close_points(k, made, f, least)?);
        if points.into_iter().any(inside) {
            return Ok(true);
        }
        if of.floor.is_some() && plane(made, f)?.is_none() && !cylinder_along(k, made, f, into)? {
            let far = of.radius + wall;
            if bound(k, f, origin + into * of.depth, far)? < far {
                return Ok(true);
            }
        }
        let mut height = 0.0;
        loop {
            k.check_cancelled("offset::filled_holes::reaches_into")?;
            let at = origin + into * height;
            let away = bound(k, f, at, grown + least.max(end - height))?;
            if away < grown + least {
                let nearest = face_closest_point(k, &(ONE, made), &objects, (ONE, f), at)?;
                if inside(nearest.point) {
                    return Ok(true);
                }
            }
            if height >= end {
                break;
            }
            height = (height + least.max(away - grown)).min(end);
        }
        for height in [0.0, of.depth] {
            for i in 0..places {
                k.check_cancelled("offset::filled_holes::reaches_into")?;
                let turn = std::f64::consts::TAU * f64::from(i) / f64::from(places);
                let (sin, cos) = crate::math::det::sin_cos(turn);
                let out = of.frame.x_axis() * cos + of.frame.y_axis() * sin;
                let at = origin + into * height + out * of.radius;
                if bound(k, f, at, wall)? >= wall - on {
                    continue;
                }
                let nearest = face_closest_point(k, &(ONE, made), &objects, (ONE, f), at)?;
                if nearest.distance < wall - on {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// The most holes [`shell_filling_holes`] fills, and the most shells it makes.
const MOST_HOLES: usize = 64;
const MOST_TRIES: usize = 8;

/// Whether `b` has a face that may be the side of a round hole: a cylinder with the material
/// outside. Only then can [`shell_filling_holes`] make a shell.
///
/// # Errors
///
/// Those of reading the faces.
pub fn has_round_hole(k: &Kernel, b: &Brep) -> Result<bool> {
    for f in b.faces().ids() {
        if matches!(oriented_cylinder(k, b, f)?, Some((.., false))) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// What one try of [`shell_filling_holes`] comes to.
enum Filling<N> {
    /// The shell, with what `shell` said of it.
    Made(Box<Brep>, N),
    /// The hollow comes too near to the holes with these faces: they are not to be filled.
    Leave(Vec<FaceId>),
    /// There is no hole to fill, or a wall elsewhere is too thin.
    Nothing,
}

/// The shell inward by `wall` of the solid `b`, its faces `open` left open, that was refused for
/// faces with no inset beside a round hole: `shell`'s of `b` with such holes filled, and the holes
/// cut out again (module docs). `shell` makes that of a body whose faces are `b`'s but the filled
/// holes', by the same ids. `None` where there is no such hole, a step does not build, or the
/// hollow is nearer to a wall than asked.
///
/// # Errors
///
/// A cancellation, or an unported step, of any call made.
pub fn shell_filling_holes<N>(
    k: &mut Kernel,
    b: &Brep,
    wall: f64,
    open: &[FaceId],
    mut shell: impl FnMut(&mut Kernel, &Brep) -> Result<(Brep, N)>,
) -> Result<Option<(Brep, N)>> {
    let mut leave = BTreeSet::new();
    if !(wall.is_finite() && wall > 0.0) {
        return Ok(None);
    }
    for _ in 0..MOST_TRIES {
        match shelling_filled(k, b, wall, (open, &leave), &mut shell) {
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) | Ok(Filling::Nothing) => return Ok(None),
            Ok(Filling::Made(made, said)) => return Ok(Some((*made, said))),
            Ok(Filling::Leave(faces)) => leave.extend(faces),
        }
    }
    Ok(None)
}

/// The holes of `b` with no hollow sure to be beside them, but those with a face in `leave`, and
/// `b` with them filled. `None` for more than [`MOST_HOLES`].
fn without_holes(
    k: &mut Kernel,
    b: &Brep,
    wall: f64,
    (open, leave): (&[FaceId], &BTreeSet<FaceId>),
) -> Result<Option<(Brep, Vec<Plug>)>> {
    let mut filled = b.clone_standing_for_self_keeping_definitions()?;
    let mut plugs: Vec<Plug> = Vec::new();
    // (a hole round the mouth of another is whole only once that one is filled)
    for round in 0.. {
        let found = plugs.len();
        // the holes are read before any of this round is filled, off a private copy: the walk
        // steps off the edges on the faces
        let before = filled.clone_standing_for_self_keeping_definitions()?;
        let mut probe = filled.clone_standing_for_self()?;
        let mut seen: BTreeSet<FaceId> = BTreeSet::new();
        for f in before.faces().ids() {
            k.check_cancelled("offset::filled_holes")?;
            if seen.contains(&f) || !matches!(oriented_cylinder(k, &before, f)?, Some((.., false)))
            {
                continue;
            }
            let Some(faces) = hole_from(k, &mut probe, f)? else {
                continue;
            };
            seen.extend(faces.iter().copied());
            if faces.iter().any(|f| open.contains(f) || leave.contains(f)) {
                continue;
            }
            let Some(mut hole) = plug(k, &before, &faces)? else {
                continue;
            };
            if beside_a_hollow(k, &filled, open, &faces, &hole, wall)? {
                continue;
            }
            if let Some(without) = fill(k, &filled, &faces)? {
                if plugs.len() == MOST_HOLES {
                    return Ok(None);
                }
                filled = without;
                hole.round = round;
                plugs.push(hole);
            }
        }
        if plugs.len() == found {
            break;
        }
    }
    Ok(Some((filled, plugs)))
}

/// One try of [`shell_filling_holes`], the holes with a face in `leave` left as they are; any
/// failure of a step its own.
fn shelling_filled<N>(
    k: &mut Kernel,
    b: &Brep,
    wall: f64,
    (open, leave): (&[FaceId], &BTreeSet<FaceId>),
    shell: &mut impl FnMut(&mut Kernel, &Brep) -> Result<(Brep, N)>,
) -> Result<Filling<N>> {
    if !is_manifold_solid(b)? {
        return Ok(Filling::Nothing);
    }
    let (filled, plugs) = match without_holes(k, b, wall, (open, leave))? {
        Some((filled, plugs)) if !plugs.is_empty() => (filled, plugs),
        _ => return Ok(Filling::Nothing),
    };
    let (mut made, said) = shell(k, &filled)?;
    // the holes the hollow runs into: all of them where it does, but only those filled last. One
    // in the mouth of another can be too near only for the other's sake
    let leaving = |wrong: &[&Plug]| {
        let last = wrong.iter().map(|hole| hole.round).max();
        let of_last = wrong.iter().filter(|hole| Some(hole.round) == last);
        Filling::Leave(
            of_last
                .flat_map(|hole| hole.sides.iter().copied())
                .collect(),
        )
    };
    let mut wrong: Vec<&Plug> = Vec::new();
    // (the last one filled first, so that each opens through its mouths)
    for hole in plugs.iter().rev() {
        let had = made.faces().ids().count();
        let solid = hole.solid(k, b)?;
        made = match boolean_difference(k, made, solid) {
            Ok(cut) => cut,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Ok(leaving(&[hole])),
        };
        // its side, and its floor: it opens through nothing but its mouths
        if made.faces().ids().count() != had + 1 + usize::from(hole.floor.is_some()) {
            wrong.push(hole);
        }
    }
    if !wrong.is_empty() {
        return Ok(leaving(&wrong));
    }
    made.refresh_cached_topology();
    let Some(hollow) = hollow_faces(k, b, &made)? else {
        return Ok(Filling::Nothing);
    };
    for hole in &plugs {
        if reaches_into(k, &made, &hollow, hole, wall)? {
            wrong.push(hole);
        }
    }
    if !wrong.is_empty() {
        return Ok(leaving(&wrong));
    }
    let whole = is_manifold_solid(&made)? && wall_kept(k, b, &made, open, wall)?;
    Ok(if whole {
        Filling::Made(Box::new(made), said)
    } else {
        Filling::Nothing
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boolean::api_brep::boolean_union;
    use crate::kernel::UpstreamFixes;
    use crate::primitive::api_primitives::{create_box, create_cylinder};

    /// A lug 5 wide and 40 tall on a pipe of radius 8 that lies across it, with a hole of radius 1
    /// up the lug, 8.5 from the pipe's axis. A hollow of radius 5 in the pipe leaves 8.5 - 1 - 5 =
    /// 2.5 between them, less than a wall of 3; one of 4.49 leaves 3.01. It bulges to the hole at
    /// one height only, where five heights along the hole's axis do not find it.
    #[test]
    fn a_hollow_that_crosses_a_long_hole_is_too_near_at_one_height() {
        let mut k = Kernel {
            fixes: UpstreamFixes::all(),
            ..Kernel::default()
        };
        let (x, z) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
        for height in [15.0, 15.07, 24.9] {
            // (x cross z runs down y: each cylinder starts at its upper end)
            let across = |from: f64| Axis2Placement::new(Point3::new(0.0, from, height), x, z);
            let pipe = create_cylinder_on(&mut k, &across(20.0), 8.0, 40.0).unwrap();
            let lug = create_box(&mut k, Point3::new(0.0, -2.5, 0.0), 11.0, 5.0, 40.0).unwrap();
            let body = boolean_union(&mut k, pipe, lug).unwrap();
            let at = Point3::new(8.5, 0.0, 0.0);
            let hole = create_cylinder(&mut k, at, 1.0, 40.0).unwrap();
            let b = boolean_difference(&mut k, body, hole).unwrap();
            let side = b
                .faces()
                .ids()
                .find(|&f| {
                    let found = oriented_cylinder(&k, &b, f).unwrap();
                    found.is_some_and(|(.., r, outward)| r < 2.0 && !outward)
                })
                .unwrap();
            let of = plug(&k, &b, &[side]).unwrap().unwrap();
            assert!((of.depth - 40.0).abs() < 1e-9 && of.floor.is_none());
            for (radius, near) in [(5.0, true), (4.52, true), (4.49, false)] {
                let void = create_cylinder_on(&mut k, &across(17.0), radius, 34.0).unwrap();
                let whole = b.clone_standing_for_self_keeping_definitions().unwrap();
                let made = boolean_difference(&mut k, whole, void).unwrap();
                let hollow = hollow_faces(&mut k, &b, &made).unwrap().unwrap();
                assert_eq!(hollow.len(), 3);
                let reaches = reaches_into(&mut k, &made, &hollow, &of, 3.0).unwrap();
                assert_eq!(reaches, near, "height {height}, radius {radius}");
            }
        }
    }
}
