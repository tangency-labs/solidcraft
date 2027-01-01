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

use std::collections::BTreeSet;

use crate::blend::feature_executive::{defeature_and_rebuild, RebuildBrepType};
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::offset::offset_executive::consumed::{beyond_shoulder, plane, within_width, Plane};
use crate::offset::thin_features::{remove_cap_rims, slab_directions, TANGENT_DEG};
use crate::surface::surface::SurfaceKind;
use crate::topology::brep::p2::is_manifold_solid;
use crate::topology::edgeuse::{p1 as eu1, p2 as eu2};
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge, loopuse, vertex, Brep, EdgeId, FaceId};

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

/// The planar faces the hole `faces` opens through, each with its plane, and the edges of its
/// mouths. `None` where a mouth is no hole in a planar face, or where none of those faces is one
/// of `moved`.
fn mouths(
    b: &Brep,
    faces: &[FaceId],
    moved: &[FaceId],
) -> Result<Option<(Vec<Plane>, Vec<EdgeId>)>> {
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
    let grows = through.iter().any(|g| moved.contains(g));
    Ok(grows.then_some((planes, edges)))
}

/// How far apart the unit normals of two mouths' planes may turn and still count as parallel:
/// the rounding of a unit vector's components, nothing more.
const PARALLEL: f64 = 1e-12;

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
    let Some((planes, edges)) = mouths(b, faces, moved)? else {
        return Ok(false);
    };
    let Some(first) = planes.first().copied() else {
        return Ok(false);
    };
    for &p in &planes {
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
