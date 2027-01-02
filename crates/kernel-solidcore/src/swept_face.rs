//! A flat face moved along its normal through other faces of its body (#36367).
//!
//! The kernel's local operation moves the face and extends or trims the faces beside it to meet
//! it. It looks at no other face, so a pocket's floor moved out through the underside of a block
//! leaves a pocket that hangs below the block, and a floor moved past a bore leaves the bore
//! whole inside the pocket. The volume then counts all the space the face swept as material taken
//! away (or added), though part of it was none. A separate piece of the body the face moves partly
//! over, or along, can come out as a hollow too (#38490). [`trimmed`] finds that, and makes the
//! body with a boolean of the swept space instead, which every other face of the body trims.
//!
//! A piece the face comes nowhere near can be lost as well, where it touches the moved one: the
//! kernel can take it for lying inside that one, and the body comes out without it or with a
//! hollow in its place (#39274). [`loses_a_piece`] finds that.

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};

use cad_geom::affine::directions_parallel;
use cad_geom::axis_geom::is_square_to;
use solidcore_record::brep::{Curve, Loop, Shell};
use solidcore_record::{Plane, Vec2, Vec3};
use solidcraft_geom::Aabb3;
use solidcraft_geom::prelude::*;

use crate::body::Body;
use crate::history::{Change, EdgeOrigin, EdgeProv, FaceOrigin, FaceProv, History, Side, faces_of};
use crate::{BoolOp, KernelError, PointClass, Result};

/// How closely two volumes agree, as a share of the swept space's and of the body's.
const SWEPT_SHARE: f64 = 1e-7;
const BODY_SHARE: f64 = 1e-11;
/// The least share of a body's area that tells two faces lying on each other from rounding.
const AREA_SHARE: f64 = 1e-9;
/// The least cosine between the normals of two planes that lie on each other.
const SAME_WAY: f64 = 1.0 - 1e-12;
/// The most angle (radians) between a wall and the way a face beside it moves, for the wall to run
/// that way: as a sweep's sides are told (`solidcore::eval::sweep_along`).
const ALONG: f64 = 1e-6;

/// What the lines of [`overlaps`] and the normals of [`normals_at`] are asked for, in a failure's words.
const LINES: &str = "a moved face's check";

#[cfg(test)]
thread_local! {
    /// Test-only: the swept spaces [`trimmed`] made and the lines [`overlaps`] drew on this thread.
    pub(crate) static WORK: std::cell::Cell<[usize; 2]> = const { std::cell::Cell::new([0, 0]) };
}

/// Whether the caller's stop flag is set: an error of a step then is the stop, not an answer.
fn stopped() -> bool {
    solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped())
}

/// `None` for an error that is no stop: the caller keeps the kernel's own result.
pub(crate) fn unless_stopped<T>(r: Result<T>) -> Result<Option<T>> {
    match r {
        Ok(t) => Ok(Some(t)),
        Err(e) if stopped() => Err(e),
        Err(_) => Ok(None),
    }
}

/// The body that `moved` should be, `None` where `moved` is right as it is: [`trimmed`] for flat
/// faces that are not turned (`along`, how far they moved along their outward normals), and where
/// that cannot tell, or for a turned one, `moved` as long as no face of it runs through another and
/// it has every piece of `body`. Solids of `body` that touch stay the solids they are where `moved`
/// has them right.
///
/// # Errors
/// A face ran through another face of `body`, or a piece of `body` is lost in `moved`
/// ([`loses_a_piece`]), and the space the face swept cannot be trimmed, or a stop.
pub(crate) fn settled(op: &str, body: &Body, faces: &[usize], along: Option<f64>, moved: &Body) -> Result<Option<Body>> {
    let Some(flat) = faces.iter().map(|&f| Some((f, body.planar_face(f)?))).collect::<Option<Vec<(usize, Plane)>>>() else { return Ok(None) };
    // A move of a body of separate pieces or with a hollow can lose the face it moves (#38145): where
    // the faces beside it run along the move, the way it should have gone counts too.
    let several = body.shell_count() > 1;
    let ways =
        |face: usize, plane: &Plane| along.filter(|_| several && walls_run_along(body, face, plane.normal())).map(|along| plane.normal() * along);
    let (before, after) = (body.face_boxes(), moved.face_boxes());
    let swept: Vec<Option<Aabb3>> =
        flat.iter().map(|(f, plane)| swept_box(*f, before.as_deref()?, after.as_deref()?, moved, ways(*f, plane))).collect();
    let space = swept.iter().copied().collect::<Option<Vec<Aabb3>>>().map(|all| all.iter().fold(Aabb3::EMPTY, |space, one| space.union(one)));
    let lost = several && loses_a_piece(body, faces, space.as_ref(), moved)?;
    let mut met: Vec<BTreeSet<usize>> =
        faces.iter().zip(&swept).map(|(&f, swept)| met_by(body, f, faces, before.as_deref(), swept.as_ref())).collect();
    if !lost && met.iter().all(BTreeSet::is_empty) {
        return Ok(None);
    }
    // A face that comes to lie on the plane of one that faces the other way may close a gap to it.
    if along.is_some_and(|along| !flat.iter().any(|(f, plane)| lands_on_another(body, *f, &plane.offset(along)))) {
        for ((f, plane), met) in flat.iter().zip(&mut met).filter(|(_, met)| !met.is_empty()) {
            leave_out_touched(body, *f, moved, ways(*f, plane), met);
        }
    }
    if !lost && met.iter().all(BTreeSet::is_empty) {
        return Ok(None);
    }
    // What only a boolean of touching solids taken a few at a time could tell (#39345).
    let mut told = None;
    if let Some(along) = along {
        let apart = solidcore_ops::boolean::kept_so_far();
        // (a body that lost a piece says nothing of the move, however small the piece)
        match trimmed(op, body, &flat, along, (!lost).then_some(moved))? {
            Swept::Right => return Ok(None),
            Swept::Trimmed(made) if lost || solidcore_ops::boolean::kept_so_far() == apart => return Ok(Some(*made)),
            Swept::Trimmed(made) => told = Some(*made),
            Swept::Untold => {}
        }
    }
    if lost {
        return Err(KernelError::Invalid(format!("{op}: a separate piece of the body would be lost; try another distance or angle")));
    }
    // A hollow the face passed whole is left standing in the space it emptied as a loose lump.
    let mut through = moved.material_region_count() > body.material_region_count();
    for ((f, plane), swept_by_it) in flat.iter().zip(&swept) {
        if through {
            break;
        }
        // The faces it met, and those met by the moved faces its own way meets: what a face far
        // from both ran through, that face's own lines find.
        let beside = |other: &Option<Aabb3>| match (swept_by_it, other) {
            (Some(a), Some(b)) => !apart(a, b, body.tolerance()),
            _ => true,
        };
        let near: BTreeSet<usize> = swept.iter().zip(&met).filter(|(other, _)| beside(other)).flat_map(|(_, met)| met).copied().collect();
        through = ran_through(body, *f, plane, moved)? || overlaps(body, *f, plane, &near, swept_by_it.as_ref(), moved)?;
    }
    if let Some(made) = told {
        // It has the solids that touched before the move joined into one. Where the kernel's own
        // body holds as much and no face ran through another, that one stays, with their faces.
        let volume = |b: &Body| unless_stopped(b.measured_volume());
        let as_much = match (volume(body)?, volume(&made)?, volume(moved)?) {
            (Some(before), Some(made), Some(moved)) => (made - moved).abs() <= SWEPT_SHARE * (made - before).abs() + BODY_SHARE * before,
            _ => false,
        };
        return Ok((through || !as_much).then_some(made));
    }
    if through {
        return Err(KernelError::Invalid(format!("{op}: the face would pass through another face of the body; try a smaller distance or angle")));
    }
    Ok(None)
}

/// The body with its flat face `face` moved out by `along`, where the kernel refused the move:
/// [`trimmed`] without the kernel's result, for a face whose neighbours run along the move. The
/// kernel's own move can come to nothing where a corner or an edge of a piece it passes lies on the
/// walls it makes (#38507), and it is refused where the face passes the end of a wall beside it: a
/// blind hole's floor that rises above the hole's mouth stands on the block as a boss (#40942).
/// `None` for any other move.
///
/// # Errors
/// A stop.
pub(crate) fn instead(op: &str, body: &Body, faces: &[usize], along: f64) -> Result<Option<Body>> {
    let &[face] = faces else { return Ok(None) };
    let Some(plane) = body.planar_face(face).filter(|_| along > 0.0) else { return Ok(None) };
    Ok(match trimmed(op, body, &[(face, plane)], along, None)? {
        Swept::Trimmed(body) => Some(*body),
        Swept::Right | Swept::Untold => None,
    })
}

/// The body with its flat face moved by `along`, where the kernel refused the move because an edge
/// beside the face closes to nothing on the way (#41711): the face goes past the parallel face next
/// to it, and the wall between the two turns round. Where every face beside it runs along the move,
/// the body is the old one less (or with) the space the face sweeps. Taken only where that space
/// lies wholly in the body (or wholly out of it), which the volume tells. `None` for any other move.
///
/// # Errors
/// A stop, or the move cuts the body into more pieces than it had.
pub(crate) fn past_a_neighbour(body: &Body, faces: &[usize], along: f64) -> Result<Option<Body>> {
    let &[face] = faces else { return Ok(None) };
    let Some(plane) = body.planar_face(face) else { return Ok(None) };
    let way = plane.normal();
    if body.shell_count() > 1 || !walls_run_along(body, face, way) || a_wall_ends_askew(body, face, &plane, along)? {
        return Ok(None);
    }
    let Some(sheet) = unless_stopped(crate::surfaces::face_sheet(body, face))? else { return Ok(None) };
    let Some(swept) = unless_stopped(crate::offset_backend::thicken(&sheet, along, false))? else { return Ok(None) };
    let how = if along < 0.0 { BoolOp::Cut } else { BoolOp::Union };
    let Some(Some(step)) = unless_stopped(crate::boolean(body, &swept, how))? else { return Ok(None) };
    let Some(made) = crate::delete_face::on_neighbours(body, step, |g| source(body, face, &sheet, &swept, g))? else { return Ok(None) };
    let volume = |b: &Body| unless_stopped(b.measured_volume());
    let (Some(before), Some(space), Some(after)) = (volume(body)?, volume(&swept)?, volume(&made)?) else { return Ok(None) };
    let clean = (after - before - space.copysign(along)).abs() <= SWEPT_SHARE * space + BODY_SHARE * before;
    if !clean || made.shell_count() > 1 || pieces(&made, face).is_empty() {
        return Ok(None);
    }
    let history = made.history().cloned();
    Ok(Some(crate::offset_backend::moved_faces(made, history, body, faces)))
}

/// `body` without the flat walls beside its flat face `face` that the face takes in whole when it
/// moves by `along`, where the kernel refused the move (#41723): a wall between the face and where it
/// goes is gone after the move, and what the kernel makes of its leftovers can be no solid. The
/// faces round such a wall are carried on to meet without it, and new corners are allowed on the
/// face's own plane only, so that nothing changes outside the space the face sweeps. `None` where
/// there is no such wall or it cannot be taken out so, and where that moved the face on a wall's
/// other side ([`moves_with`]).
///
/// # Errors
/// A stop.
pub(crate) fn without_walls_taken_in(body: &Body, face: usize, along: f64) -> Result<Option<Body>> {
    let Some(plane) = body.planar_face(face) else { return Ok(None) };
    let (way, tol) = (plane.normal() * along.signum(), body.tolerance());
    let record = body.record();
    let edges: Vec<Vec<usize>> = record.edges.iter().map(faces_of).collect();
    let height = |p: Vec3| plane.height(p) * along.signum();
    let mut taken = BTreeSet::new();
    for &wall in edges.iter().filter(|f| f.contains(&face)).flatten().filter(|&&f| f != face).collect::<BTreeSet<_>>() {
        if body.planar_face(wall).is_none() {
            continue;
        }
        // (every edge of it: a wall may be cut by a round face, whose edge is highest at neither end)
        let mut highest = 0.0f64;
        let mut inside = true;
        for (e, _) in edges.iter().enumerate().filter(|(_, sides)| sides.contains(&wall)) {
            let Some(points) = body.edge_curve(e).and_then(|c| c.extremes(way)) else {
                inside = false;
                break;
            };
            for h in points.into_iter().map(height) {
                inside &= h >= -tol && h <= along.abs() + tol;
                highest = highest.max(h);
            }
        }
        // (one that lies level with the face is no wall)
        if inside && highest > tol {
            taken.insert(wall);
        }
    }
    if taken.is_empty() {
        return Ok(None);
    }
    let taken: Vec<usize> = taken.into_iter().collect();
    let Some(healed) = unless_stopped(crate::delete_faces(body, &taken))? else { return Ok(None) };
    let bits = |p: [f64; 3]| p.map(f64::to_bits);
    let before: BTreeSet<[u64; 3]> = record.vertices.iter().map(|v| bits(v.point)).collect();
    let kept = |p: [f64; 3]| {
        height(Vec3::from(p)).abs() <= tol
            || before.contains(&bits(p))
            || record.vertices.iter().any(|v| (Vec3::from(v.point) - Vec3::from(p)).length() <= tol)
    };
    let same = healed.shell_count() == body.shell_count()
        && healed.record().vertices.iter().all(|v| kept(v.point))
        && !moves_with(body, (face, &plane), along, &taken, &healed);
    Ok(same.then_some(healed))
}

/// Whether a flat face that looks the same way as `face` (on `plane`) from the other side of one of
/// the `walls`, or `face` itself, lies elsewhere in `healed`, `body` with those walls taken out. A
/// wall between two such faces goes by levelling them, so the other one then moves along with `face`:
/// a rib on the side of a block came down to the block's underside, and was gone when that went up
/// to the rib's top. Right only where `face` moves by `along` to where the other one was.
fn moves_with(body: &Body, (face, plane): (usize, &Plane), along: f64, walls: &[usize], healed: &Body) -> bool {
    let tol = 10.0 * body.tolerance().max(healed.tolerance());
    let stays = |f: usize, was: &Plane| {
        let now = pieces(healed, f);
        let there = |g: usize| healed.planar_face(g).is_some_and(|p| was.matches_oriented_face(p.origin, p.normal(), SAME_WAY, tol));
        !now.is_empty() && now.into_iter().all(there)
    };
    let beside: BTreeSet<usize> = body.record().edges.iter().map(faces_of).filter(|f| f.iter().any(|f| walls.contains(f))).flatten().collect();
    let moved = beside.into_iter().filter(|f| *f != face && !walls.contains(f)).any(|f| {
        // (at any height)
        let same_way = |p: &Plane| plane.matches_oriented_face(p.origin, p.normal(), SAME_WAY, f64::INFINITY);
        let Some(other) = body.planar_face(f).filter(same_way) else { return false };
        (plane.height(other.origin) - along).abs() > tol && !stays(f, &other)
    });
    moved || !stays(face, plane)
}

/// Whether each new corner of the flat face `face` lies on the faces it may lie on (#42523). `healed`
/// is the body [`without_walls_taken_in`] left, `face` its number in the body before that, and
/// `moved` is `healed` with it moved by `along`. Where more than three faces meet, the kernel can
/// carry one on past the crease where it ended (#42393), and a corner then stands off the body the
/// move means. Asked the way back too, from `moved` to the old corners in `healed`: that tells of the
/// faces the move makes longer. Nor may there be a face that comes from none of `healed` and lies on
/// the plane of none: the kernel can close the step between two faces that part with a sliver.
/// `false` where the bodies do not tell.
///
/// # Errors
/// A stop.
pub(crate) fn corners_stay_on_faces(healed: &Body, face: usize, along: f64, moved: &Body) -> Result<bool> {
    let (own, Some(history)) = (pieces(healed, face), moved.history()) else { return Ok(false) };
    let now: Vec<usize> = own.iter().flat_map(|&f| pieces(moved, f)).collect();
    let tol = healed.tolerance().max(moved.tolerance());
    // (the kernel can cut a face in two and name only one of the pieces)
    let on_its_plane = |g: usize| -> Vec<usize> {
        let Some(plane) = moved.planar_face(g) else { return Vec::new() };
        let same = |p: Plane| plane.matches_oriented_face(p.origin, p.normal(), SAME_WAY, tol);
        (0..healed.face_count()).filter(|&f| healed.planar_face(f).is_some_and(same)).collect()
    };
    let was: Vec<Vec<usize>> = (0..moved.face_count())
        .map(|g| {
            let named: Vec<usize> = history.faces.get(g).into_iter().flat_map(|f| faces_from(&f.origins)).collect();
            if named.is_empty() { on_its_plane(g) } else { named }
        })
        .collect();
    if was.iter().any(Vec::is_empty) {
        return Ok(false);
    }
    let was = |g: usize| was.get(g).cloned().unwrap_or_default();
    Ok(corners_on(healed, &own, along, moved, &now, was)? && corners_on(moved, &now, -along, healed, &own, |f| pieces(moved, f))?)
}

/// Whether each corner of the flat face in `to`, its pieces `now` there, lies on the flat faces of
/// `from` it touches, where the face is `own` in `from` and moves by `along` to `to`. Only a face
/// beside it that ends at it, on the side it comes from, is carried on to meet it: every other one
/// at a corner is there as it was. `was` gives the faces of `from` that a face of `to` is made of.
fn corners_on(from: &Body, own: &[usize], along: f64, to: &Body, now: &[usize], was: impl Fn(usize) -> Vec<usize>) -> Result<bool> {
    let Some(plane) = own.first().and_then(|&f| from.planar_face(f)).filter(|_| !now.is_empty()) else { return Ok(false) };
    let way = plane.normal() * along.signum();
    let tol = 10.0 * from.tolerance().max(to.tolerance());
    let step = (100.0 * tol).max(1e-3 * along.abs());
    let distance = |f: usize, p: Vec3| -> Result<Option<f64>> {
        Ok(unless_stopped(from.closest_to_point(&[f], &[], [p.x, p.y, p.z]))?.flatten().map(|c| c.distance))
    };
    // The faces carried on: those that do not reach the way it goes from the middle of an edge
    // they share with it.
    let mut carried_on: BTreeSet<usize> = own.iter().copied().collect();
    for (e, sides) in from.record().edges.iter().map(faces_of).enumerate().filter(|(_, sides)| sides.iter().any(|f| own.contains(f))) {
        for f in sides.into_iter().filter(|f| !own.contains(f)) {
            let Some(up) = from.planar_face(f).and_then(|p| cad_geom::lean_geom::shadow_dir(way, p.normal())) else { continue };
            let Some(Some(middle)) = unless_stopped(crate::curvature_comb::edge_middle(from, e))? else { return Ok(false) };
            let Some(off) = distance(f, middle + up * step)? else { return Ok(false) };
            if off > tol {
                carried_on.insert(f);
            }
        }
    }
    let record = to.record();
    let around: Vec<Vec<usize>> = record.edges.iter().map(faces_of).collect();
    let corners: BTreeSet<u32> =
        record.edges.iter().zip(&around).filter(|(_, sides)| sides.iter().any(|f| now.contains(f))).flat_map(|(e, _)| e.vertices).collect();
    for v in corners {
        let Some(p) = record.vertices.get(v as usize).map(|v| Vec3::from(v.point)) else { return Ok(false) };
        let there: BTreeSet<usize> =
            record.edges.iter().zip(&around).filter(|(e, _)| e.vertices.contains(&v)).flat_map(|(_, sides)| sides).copied().collect();
        for was in there.into_iter().map(&was) {
            if was.is_empty() || was.iter().any(|&f| carried_on.contains(&f) || from.planar_face(f).is_none()) {
                continue;
            }
            // (one made of several faces that lay on one plane is on any of them)
            let mut on = false;
            for f in was {
                on = on || distance(f, p)?.is_some_and(|off| off <= tol);
            }
            if !on {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// The faces of the body before among `origins`.
fn faces_from(origins: &[FaceOrigin]) -> impl Iterator<Item = usize> + '_ {
    origins.iter().filter_map(|o| if let FaceOrigin::Face { operand: 0, face } = o { Some(*face) } else { None })
}

/// Refuses `made`, `body` with its one picked face moved, where a second face lies on the picked one
/// at the picked point (#39345): two solids that touch, in one body. The point does not tell which
/// of the two is meant. `along` is how far each would move along its outward normal, the picked one
/// first. What the one changes is never what the other does, so the two come to the same body only
/// where neither changes it: each goes into the solid beside it. A click in the window lands where a
/// face can be seen, and only one lies there.
///
/// # Errors
/// The two give different bodies, or the other's is not known, or a stop.
pub(crate) fn one_meant(op: &str, body: &Body, faces: &[usize], at: &[Vec3], along: [f64; 2], made: &Body) -> Result<()> {
    let (&[face], &[at]) = (faces, at) else { return Ok(()) };
    if body.material_region_count() < 2 {
        return Ok(());
    }
    let Some(plane) = body.planar_face(face) else { return Ok(()) };
    let (facing, tol) = (plane.flipped(false), body.tolerance());
    let there = unless_stopped(body.faces_within(at, tol))?.unwrap_or_default();
    let mut others = there.into_iter().filter(|&(g, _)| g != face).filter_map(|(g, _)| Some((g, body.planar_face(g)?)));
    let Some(other) = others.find(|(_, p)| facing.matches_oriented_face(p.origin, p.normal(), SAME_WAY, tol)) else { return Ok(()) };
    let unchanged = |to: &Body| -> Result<bool> {
        let (Some(before), Some(after)) = (unless_stopped(body.measured_volume())?, unless_stopped(to.measured_volume())?) else {
            return Ok(false);
        };
        let swept = unless_stopped(body.face_area(face))?.flatten().unwrap_or(0.0) * along[0].abs();
        Ok((after - before).abs() <= SWEPT_SHARE * swept + BODY_SHARE * before)
    };
    if unchanged(made)?
        && let Some(Swept::Trimmed(others)) = unless_stopped(trimmed(op, body, &[other], along[1], None))?
        && unchanged(&others)?
    {
        return Ok(());
    }
    Err(KernelError::Invalid(format!("{op}: two faces of the body lie on each other at the picked point; pick the face where no other lies on it")))
}

/// What [`trimmed`] finds.
enum Swept {
    /// The kernel's result is the body the move means.
    Right,
    /// It is not: this is.
    Trimmed(Box<Body>),
    /// The space the face swept is not the face's own shape carried along, a step failed, or the
    /// boolean lost a piece of the body.
    Untold,
}

/// The body that `moved` should be, where `moved` is `body` with its flat faces `flat` moved by
/// `along` their outward normals and one ran through, or onto, faces of `body` it is not
/// beside. Untold where a face's neighbours do not run square to it (a drafted or a slanted
/// pocket) or end on the way at a face that leans ([`a_wall_ends_askew`]), or two of the faces
/// sweep one space. `moved` tells that by its volume and where its
/// face lies, or, of separate pieces or with a hollow, `body` by its faces ([`walls_run_along`]):
/// `moved` can have one of its pieces inside out. Where the kernel made none it is `None`, and
/// `body` tells it by its faces, in one piece or in several.
///
/// # Errors
/// The move cuts the body into more pieces than it had, or a stop.
fn trimmed(op: &str, body: &Body, flat: &[(usize, Plane)], along: f64, moved: Option<&Body>) -> Result<Swept> {
    let mut spaces = Vec::with_capacity(flat.len());
    let mut space = 0.0;
    // a body in one piece whose move the kernel refused: nothing it built before changes
    let by_its_edges = moved.is_none() && body.shell_count() < 2;
    // only the volume tells whether two faces sweep one space, or where the walls lean
    let carried = || -> Result<bool> {
        let [(face, plane)] = flat else { return Ok(false) };
        Ok(walls_run_along(body, *face, plane.normal()) && !a_wall_ends_askew(body, *face, plane, along)?)
    };
    if moved.is_none() && !carried()? {
        return Ok(Swept::Untold);
    }
    for (face, plane) in flat {
        #[cfg(test)]
        WORK.with(|w| w.set([w.get()[0] + 1, w.get()[1]]));
        let space_of_it = if by_its_edges { carried_edges(body, *face, plane, along) } else { thickened(body, *face, along) };
        let Some(Some((swept, sources))) = unless_stopped(space_of_it)? else { return Ok(Swept::Untold) };
        let Some(volume) = unless_stopped(swept.measured_volume())? else { return Ok(Swept::Untold) };
        space += volume;
        spaces.push((swept, sources));
    }
    let Some(before) = unless_stopped(body.measured_volume())? else { return Ok(Swept::Untold) };
    let moved = match moved {
        None => None,
        Some(moved) => match unless_stopped(moved.measured_volume())? {
            Some(after) => Some((moved, after)),
            None => return Ok(Swept::Untold),
        },
    };
    let same = |a: f64, b: f64| (a - b).abs() <= SWEPT_SHARE * space + BODY_SHARE * before;
    if let Some((moved, _)) = moved.filter(|&(_, after)| same(after, before + space.copysign(along))) {
        for (face, plane) in flat {
            if !carried_straight(body, *face, plane.normal() * along, moved)? {
                return Ok(Swept::Untold);
            }
        }
    } else if moved.is_some() && (body.shell_count() < 2 || !carried()?) {
        // the kernel's result for a body in one piece stands
        return Ok(Swept::Untold);
    }
    let how = if along < 0.0 { BoolOp::Cut } else { BoolOp::Union };
    // the body the last space was joined to, where more than one was
    let (mut made, mut onto): (Option<Body>, Option<Body>) = (None, None);
    for (swept, sources) in &spaces {
        let from = made.as_ref().unwrap_or(body);
        let Some(Some(step)) = unless_stopped(crate::boolean(from, swept, how))? else { return Ok(Swept::Untold) };
        // A face of `body` as it is numbered in `from`.
        let now = |f: usize| match &made {
            None => Some(f),
            Some(made) => made.history()?.faces.iter().position(|p| p.origins.contains(&FaceOrigin::Face { operand: 0, face: f })),
        };
        let named =
            crate::delete_face::on_neighbours(from, step, |g| sources.get(g).into_iter().flatten().copied().filter_map(now).collect::<Vec<_>>())?;
        let Some(named) = named else { return Ok(Swept::Untold) };
        let next = match &made {
            None => named,
            Some(prev) => crate::record::after(named, prev, &crate::record::counts(&[body])),
        };
        onto = made.replace(next);
    }
    let Some(made) = made else { return Ok(Swept::Untold) };
    let Some(volume) = unless_stopped(made.measured_volume())? else { return Ok(Swept::Untold) };
    if let Some((moved, _)) = moved.filter(|&(_, after)| same(volume, after)) {
        let lands = flat.iter().any(|(face, plane)| lands_on_another(body, *face, &plane.offset(along)));
        if !lands && (!less_area(&made, moved)? || along > 0.0 && spoilt_by_pieces_that_touched(body, &made, onto.as_ref(), &spaces)?) {
            return Ok(Swept::Right);
        }
    }
    if made.material_region_count() > body.material_region_count() {
        return Err(KernelError::Invalid(format!("{op}: the face would cut the body into separate pieces; try a smaller distance")));
    }
    let faces: Vec<usize> = flat.iter().map(|(face, _)| *face).collect();
    if body.shell_count() > 1 {
        let boxes: Option<Vec<Vec<Aabb3>>> = spaces.iter().map(|(swept, _)| swept.face_boxes()).collect();
        let space = boxes.map(|all| all.iter().flatten().fold(Aabb3::EMPTY, |space, one| space.union(one)));
        if loses_a_piece(body, &faces, space.as_ref(), &made)? {
            return Ok(Swept::Untold);
        }
    }
    let history = made.history().cloned();
    Ok(Swept::Trimmed(Box::new(crate::offset_backend::moved_faces(made, history, body, &faces))))
}

/// Whether a piece of `body` (a region of material, with the hollows in it) is lost in `result`,
/// `body` with its faces `faces` moved through `space`, the box round what they swept (`None` where
/// it has none): no face of a piece that holds no moved face is left, though the piece reaches out
/// of `space` and so was not moved over whole, or the faces left of a piece are inside out, which
/// makes it a hollow. The moved faces themselves are not asked. A piece that cannot be told, and a
/// `result` without a history, counts as kept.
///
/// # Errors
/// A stop.
pub(crate) fn loses_a_piece(body: &Body, faces: &[usize], space: Option<&Aabb3>, result: &Body) -> Result<bool> {
    let Some(history) = result.history() else { return Ok(false) };
    // for each face of `body` left in `result`, one that is a piece of it
    let mut now: BTreeMap<usize, usize> = BTreeMap::new();
    for (g, face) in history.faces.iter().enumerate() {
        for origin in &face.origins {
            if let FaceOrigin::Face { operand: 0, face } = origin {
                now.entry(*face).or_insert(g);
            }
        }
    }
    let record = body.record();
    let boxes = OnceCell::new();
    // for each piece, its faces that are left and did not move, each with what is left of it
    let mut left = Vec::new();
    for region in record.material_regions() {
        // a region's first shell is its outer one
        let outer = record.regions.get(region).and_then(|r| r.shells.first()).and_then(|&s| record.shells.get(s as usize));
        let Some(Shell::Faces { faces: skin, .. }) = outer else { continue };
        let skin: Vec<usize> = skin.iter().map(|f| f.face as usize).collect();
        if !skin.iter().any(|f| now.contains_key(f)) {
            let boxes = || boxes.get_or_init(|| body.face_boxes()).as_deref();
            if !skin.iter().any(|f| faces.contains(f)) && reaches_out_of(boxes(), &skin, space, body.tolerance()) {
                return Ok(true);
            }
            continue;
        }
        let kept: Vec<(usize, usize)> = skin.iter().filter(|f| !faces.contains(f)).filter_map(|&f| Some((f, *now.get(&f)?))).collect();
        left.push(kept.into_iter());
    }
    any_inside_out(body, result, left)
}

/// Whether a face of `skin` reaches out of `space` by more than `tol`, from the body's face `boxes`.
/// Not where either has no box.
fn reaches_out_of(boxes: Option<&[Aabb3]>, skin: &[usize], space: Option<&Aabb3>, tol: f64) -> bool {
    let (Some(space), Some(boxes)) = (space, boxes) else { return false };
    let space = space.inflated(tol);
    skin.iter().filter_map(|&f| boxes.get(f)).any(|b| !(space.contains(b.min) && space.contains(b.max)))
}

/// Whether one of `pieces` of `body` is inside out in `result`: each is faces of `body` with a piece
/// of each in `result`, and the first that tells ([`turned_over`]) decides. One face of every piece
/// is asked at a time, all in one session: the kernel gives the points inside a body's faces all at
/// once, and a session of its own for each piece would copy every face of the body again.
///
/// # Errors
/// A stop.
fn any_inside_out(body: &Body, result: &Body, mut pieces: Vec<std::vec::IntoIter<(usize, usize)>>) -> Result<bool> {
    if pieces.is_empty() {
        return Ok(false);
    }
    let Some(points) = unless_stopped(crate::surface_untrim::face_points(body))? else { return Ok(false) };
    loop {
        let (mut was, mut now) = (Vec::new(), Vec::new());
        pieces.retain_mut(|faces| {
            let next = faces.find_map(|(f, g)| Some((f, g, *points.get(f)?)));
            if let Some((f, g, p)) = next {
                was.push((f, p));
                now.push((g, p));
            }
            next.is_some()
        });
        if pieces.is_empty() {
            return Ok(false);
        }
        let (Some(before), Some(after)) = (unless_stopped(normals_at(body, &was))?, unless_stopped(normals_at(result, &now))?) else {
            return Ok(false);
        };
        let told: Vec<Option<bool>> =
            was.iter().zip(before).zip(after).map(|((&(_, p), before), after)| turned_over(p, before?, after?, body.tolerance())).collect();
        if told.contains(&Some(true)) {
            return Ok(true);
        }
        let mut told = told.into_iter();
        pieces.retain(|_| told.next().flatten().is_none());
    }
}

/// The normal out of the material of each face at the point given with it, as
/// [`Body::face_normal_at`] has it, all in one session; `None` for a point off its face, or where the
/// face has none.
///
/// # Errors
/// The kernel's failure, or a stop.
fn normals_at(body: &Body, at: &[(usize, Vec3)]) -> Result<Vec<Option<Vec3>>> {
    let form = body.ops_body_result(LINES, || KernelError::Failed("a mesh has no faces to check".into()))?;
    let (ops, order) = &*form;
    let at: Vec<(usize, [f64; 3])> = at.iter().map(|&(f, p)| (f, [p.x, p.y, p.z])).collect();
    let normals = ops.face_normals_at_points(order, &at).map_err(|e| crate::body::ops_failure(LINES, e))?;
    Ok(normals.into_iter().map(|n| n.map(|n| Vec3::from(n.value))).collect())
}

/// Whether a face with the normal `was` at `p` faces the other way with the normal `now`. `None`
/// where `was` has no direction.
fn turned_over(p: Vec3, was: Vec3, now: Vec3, tol: f64) -> Option<bool> {
    Some(Plane::from_normal(p, was)?.flipped(false).matches_oriented_face(p, now, 0.0, tol))
}

/// Whether `made` has less surface than `moved`, a body of its volume: `moved` has two faces lying on
/// each other with material on both sides, where the moved face or a wall beside it came to touch
/// another piece (#38145), and `made` has them joined.
fn less_area(made: &Body, moved: &Body) -> Result<bool> {
    let area = |b: &Body| -> Result<Option<f64>> {
        let mut sum = 0.0;
        for f in 0..b.face_count() {
            let Some(Some(face)) = unless_stopped(b.face_area(f))? else { return Ok(None) };
            sum += face;
        }
        Ok(Some(sum))
    };
    let (Some(joined), Some(apart)) = (area(made)?, area(moved)?) else { return Ok(false) };
    Ok(joined < apart * (1.0 - AREA_SHARE))
}

/// Whether `made`, `body` joined with the swept `spaces` (the last of them onto `onto`, where there
/// was more than one), fails the check a feature's result has to pass and pieces of `body` lie on
/// each other already: the boolean joins those too, which nobody asked of the move, and can leave a face
/// in it that runs along itself (#41357). The kernel's own result is then the move, its pieces apart as
/// they were. Pieces that only the move brings together are to be joined (#38490), so a joint that
/// fails there is refused.
///
/// # Errors
/// A stop.
fn spoilt_by_pieces_that_touched(body: &Body, made: &Body, onto: Option<&Body>, spaces: &[Space]) -> Result<bool> {
    let operands: Vec<&Body> = std::iter::once(onto.unwrap_or(body)).chain(spaces.last().map(|(swept, _)| swept)).collect();
    let stands = unless_stopped(crate::validation::would_keep("SMLib boolean", made, &operands))?;
    Ok(stands == Some(false) && pieces_touch(body)?)
}

/// Whether pieces of `body` lie on each other: joined, they have less surface ([`less_area`]). Not
/// where they cannot be joined.
///
/// # Errors
/// A stop.
fn pieces_touch(body: &Body) -> Result<bool> {
    let Some(pieces) = unless_stopped(body.lumps())?.filter(|pieces| pieces.len() > 1) else { return Ok(false) };
    let Some(joined) = unless_stopped(crate::ops::union_all(&pieces.iter().collect::<Vec<_>>()))? else { return Ok(false) };
    less_area(&joined, body)
}

/// Whether face `f` runs along `way`: a plane, or a cylinder about an axis that way.
fn runs_along(body: &Body, f: usize, way: Vec3) -> bool {
    match body.planar_face(f) {
        Some(plane) => is_square_to(plane.normal(), way, ALONG),
        None => {
            let axis = |s| if let crate::FaceSurface::Cylinder { axis, .. } = s { Some(axis.vec()) } else { None };
            crate::face_surface(body, f).and_then(axis).is_some_and(|axis| directions_parallel(axis.into(), way.into(), ALONG))
        }
    }
}

/// Whether every face beside `face` runs along `way` ([`runs_along`]). The space `face` sweeps that
/// way is then its own shape carried along.
fn walls_run_along(body: &Body, face: usize, way: Vec3) -> bool {
    body.record().edges.iter().map(faces_of).filter(|f| f.contains(&face)).all(|sides| {
        let mut others = sides.into_iter().filter(|&f| f != face).peekable();
        others.peek().is_some() && others.all(|f| runs_along(body, f, way))
    })
}

/// Whether a wall beside `face` ends, where `face` passes on its way out by `along`, at a face that
/// neither runs along the way nor lies square to it: a chamfer or a round that opens a cavity just
/// above its floor (#39890). The moved face ends on that face from there on, as the kernel makes
/// it, and the space it sweeps carried straight on would stand out past it.
///
/// # Errors
/// A stop.
fn a_wall_ends_askew(body: &Body, face: usize, plane: &Plane, along: f64) -> Result<bool> {
    let (way, tol) = (plane.normal(), body.tolerance());
    let edges: Vec<Vec<usize>> = body.record().edges.iter().map(faces_of).collect();
    let walls: BTreeSet<usize> = edges.iter().filter(|f| f.contains(&face)).flatten().copied().collect();
    let askew = |f: usize| {
        let square = body.planar_face(f).is_some_and(|p| directions_parallel(p.normal().into(), way.into(), ALONG));
        !walls.contains(&f) && !square && !runs_along(body, f, way)
    };
    let swept = body.face_boxes().and_then(|boxes| boxes.get(face).copied()).map(|mut swept| {
        let (min, max) = (swept.min + way * along, swept.max + way * along);
        swept.add(min);
        swept.add(max);
        swept
    });
    for (e, sides) in edges.iter().enumerate() {
        if !sides.iter().any(|f| walls.contains(f)) || !sides.iter().any(|&f| askew(f)) {
            continue;
        }
        // The whole edge counts: on a round wall beside a corner of two chamfers it is lowest at
        // neither end.
        let Some(points) = body.edge_curve(e).and_then(|c| c.extremes(way)) else { return Ok(true) };
        let Some(&first) = points.first() else { return Ok(true) };
        // how far on its way the face is at each point
        let on = |p: &Vec3| plane.height(*p) * along.signum();
        let passed = points.iter().any(|p| on(p) > tol) && points.iter().any(|p| on(p) < along.abs() - tol);
        let mut reach = Aabb3 { min: first, max: first };
        points.iter().for_each(|&p| reach.add(p));
        if passed && swept.as_ref().is_none_or(|swept| !apart(swept, &reach, tol)) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether `face` came to lie in `moved` where `by` carries it: each corner and each edge's middle
/// of it, carried back, on an edge of the face it was. Between two walls that lean the same way
/// it keeps its size, so the volume agrees, but it slides sideways on its way.
fn carried_straight(body: &Body, face: usize, by: Vec3, moved: &Body) -> Result<bool> {
    let tol = 10.0 * body.tolerance().max(moved.tolerance());
    let around = |b: &Body, f: usize| -> Vec<usize> {
        b.record().edges.iter().enumerate().filter(|(_, e)| faces_of(e).contains(&f)).map(|(i, _)| i).collect()
    };
    let edges = around(body, face);
    let record = moved.record();
    let mut points = Vec::new();
    for e in pieces(moved, face).into_iter().flat_map(|f| around(moved, f)) {
        let Some(Some(middle)) = unless_stopped(crate::curvature_comb::edge_middle(moved, e))? else { return Ok(false) };
        points.push(middle);
        let ends = record.edges.get(e).map(|e| e.vertices.iter()).into_iter().flatten();
        points.extend(ends.filter_map(|&v| record.vertices.get(v as usize)).map(|v| Vec3::from(v.point)));
    }
    for p in points {
        let p = p - by;
        let closest = unless_stopped(body.closest_to_point(&[], &edges, [p.x, p.y, p.z]))?.flatten();
        if closest.is_none_or(|c| c.distance > tol) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The faces of `moved` that the history says are pieces of `face`.
fn pieces(moved: &Body, face: usize) -> Vec<usize> {
    let Some(history) = moved.history() else { return Vec::new() };
    let is_face = |o: &FaceOrigin| matches!(o, FaceOrigin::Face { operand: 0, face: f } if *f == face);
    history.faces.iter().enumerate().filter(|(_, f)| f.origins.iter().any(is_face)).map(|(i, _)| i).collect()
}

/// The box from `face` to where it moved, and to where `by` carries it, from the faces' boxes in the
/// body and in `moved`. `None` for a face with no box.
fn swept_box(face: usize, before: &[Aabb3], after: &[Aabb3], moved: &Body, by: Option<Vec3>) -> Option<Aabb3> {
    let mut swept = *before.get(face)?;
    if let Some(by) = by {
        let (min, max) = (swept.min + by, swept.max + by);
        swept.add(min);
        swept.add(max);
    }
    for to in pieces(moved, face).into_iter().filter_map(|f| after.get(f)) {
        swept.add(to.min);
        swept.add(to.max);
    }
    Some(swept)
}

/// Whether two boxes are further than `tol` apart along an axis.
fn apart(a: &Aabb3, b: &Aabb3, tol: f64) -> bool {
    [(a.min.x, a.max.x, b.min.x, b.max.x), (a.min.y, a.max.y, b.min.y, b.max.y), (a.min.z, a.max.z, b.min.z, b.max.z)]
        .iter()
        .any(|&(lo, hi, from, to)| lo > to + tol || from > hi + tol)
}

/// The faces of `body`, other than the moved ones and those beside `face`, whose boxes meet
/// `swept`, the box from `face` to where it moved; all of them where the faces have no boxes.
fn met_by(body: &Body, face: usize, faces: &[usize], boxes: Option<&[Aabb3]>, swept: Option<&Aabb3>) -> BTreeSet<usize> {
    let beside: BTreeSet<usize> = body.record().edges.iter().map(faces_of).filter(|f| f.contains(&face)).flatten().collect();
    let others = (0..body.face_count()).filter(|f| !faces.contains(f) && !beside.contains(f));
    let (Some(boxes), Some(swept)) = (boxes, swept) else { return others.collect() };
    let tol = body.tolerance();
    others.filter(|&f| boxes.get(f).is_none_or(|b| !apart(b, swept, tol))).collect()
}

/// Takes out of `met` the flat faces that `face` can only touch at a corner on its way
/// ([`cad_geom::plane_geom::swept_through`]): a chamfer's corner slides along the upright edge
/// between two walls, and the box round the chamfer meets both, though it stays on one side of
/// each. Only where every face at a corner of the moved one is flat: then all that changed lies
/// between the outline it had and the one it has (and the one `by` carries it to).
fn leave_out_touched(body: &Body, face: usize, moved: &Body, by: Option<Vec3>, met: &mut BTreeSet<usize>) {
    let Some(from) = outline_among_flat_faces(body, face) else { return };
    let pieces: Option<Vec<Vec<Vec3>>> = pieces(moved, face).into_iter().map(|f| outline_among_flat_faces(moved, f)).collect();
    let Some(mut to) = pieces.map(|p| p.concat()) else { return };
    to.extend(by.into_iter().flat_map(|by| from.iter().map(move |&p| p + by)));
    let tol = body.tolerance().max(moved.tolerance());
    met.retain(|&g| body.planar_face(g).is_none_or(|plane| cad_geom::plane_geom::swept_through(&plane, &from, &to, tol)));
}

/// Points whose hull holds the flat face `face`: the ends of its straight edges and the control
/// points of its splines. `None` where it has another edge, or a face at one of its corners is
/// not flat.
fn outline_among_flat_faces(body: &Body, face: usize) -> Option<Vec<Vec3>> {
    let record = body.record();
    let mut points = Vec::new();
    let mut corners = BTreeSet::new();
    for edge in record.edges.iter().filter(|e| faces_of(e).contains(&face)) {
        corners.extend(edge.vertices);
        match edge.parameters() {
            Curve::Line { .. } => {
                for &v in &edge.vertices {
                    points.push(Vec3::from(record.vertices.get(v as usize)?.point));
                }
            }
            curve => {
                for h in crate::body::edge_spline(curve)?.1 {
                    points.push(h.project().filter(|_| h.w > 0.0)?);
                }
            }
        }
    }
    let around: BTreeSet<usize> = record.edges.iter().filter(|e| e.vertices.iter().any(|v| corners.contains(v))).flat_map(faces_of).collect();
    around.into_iter().all(|f| body.planar_face(f).is_some()).then_some(points)
}

/// Directions near the moved face's normal, leaning in its plane, that lines are drawn along: off
/// the walls of the part, which mostly run along the normal.
const LEANS: [(f64, f64); 2] = [(0.0131, 0.0173), (-0.0191, 0.0117)];

/// How far from a place on a passed face towards the middle of that face more lines are drawn: a
/// face that reaches past the moved one on every side comes closest to it at its own edge, and
/// a line through an edge does not tell.
const INWARD: [f64; 2] = [0.03, 0.3];

/// Whether faces of `moved` run through each other where `face` moved: on a line past the moved
/// face, or past one of the faces `near` where it comes closest to the moved one or to the middle
/// of its way (or a little further in on that face, [`INWARD`]), the part takes a place away twice or fills it twice
/// ([`solidcore_ops::probe::Probe::layers_along`]). Both leaning lines there must say so, and
/// `body` itself must not, or it is no fault of the move.
fn overlaps(body: &Body, face: usize, plane: &Plane, near: &BTreeSet<usize>, swept: Option<&Aabb3>, moved: &Body) -> Result<bool> {
    let mut from = Vec::new();
    for f in pieces(moved, face) {
        from.extend(unless_stopped(moved.point_inside_face(f))?);
        for (i, _) in moved.record().edges.iter().enumerate().filter(|(_, e)| faces_of(e).contains(&f)) {
            from.extend(unless_stopped(crate::curvature_comb::edge_middle(moved, i))?.flatten());
        }
    }
    from.extend(swept.map(|b| (b.min + b.max) * 0.5));
    let mut places = from.clone();
    for &g in near {
        let on = |p: Vec3| -> Result<Option<Vec3>> {
            Ok(unless_stopped(body.closest_to_point(&[g], &[], [p.x, p.y, p.z]))?.flatten().map(|c| Vec3::from(c.to)))
        };
        let middle = unless_stopped(body.point_inside_face(g))?;
        for p in &from {
            let Some(closest) = on(*p)? else { continue };
            places.push(closest);
            for part in INWARD {
                if let Some(middle) = middle {
                    places.extend(on(closest + (middle - closest) * part)?);
                }
            }
        }
    }
    let reach = 2.0 * (body.size() + moved.size());
    let along = LEANS.map(|(x, y)| plane.normal() + plane.dir_to_world(Vec2::new(x, y)));
    // The places where every leaning line says `want`, all asked in one session: a session of its
    // own for each line would box every face of the body again.
    let all_say = |b: &Body, places: &[Vec3], want: bool| -> Result<Vec<Vec3>> {
        let form = b.ops_body_result(LINES, || KernelError::Failed("a mesh has no faces to check".into()))?;
        let (ops, order) = &*form;
        let said = ops
            .probe(order, LINES, |probe| {
                let mut says = |p: Vec3, along: Vec3| {
                    #[cfg(test)]
                    WORK.with(|w| w.set([w.get()[0], w.get()[1] + 1]));
                    let layers = probe.layers_along([p.x, p.y, p.z], [along.x, along.y, along.z], reach);
                    layers.map(|[least, most]| least < 0 || most > 1) == Some(want)
                };
                places.iter().copied().filter(|&p| along.iter().all(|&along| says(p, along))).collect()
            })
            .map_err(|e| crate::body::ops_failure(LINES, e))?;
        // A line cut short by a stop has no answer, which is not a "no".
        if stopped() {
            return Err(crate::body::ops_failure(LINES, solidcore_ops::Error::Cancelled));
        }
        Ok(said)
    };
    let twice = unless_stopped(all_say(moved, &places, true))?.unwrap_or_default();
    if twice.is_empty() {
        return Ok(false);
    }
    Ok(unless_stopped(all_say(body, &twice, false))?.is_some_and(|p| !p.is_empty()))
}

/// Whether the moved face came to lie where it cannot. Where it moved into the body it takes
/// material away, so all of it lies in the body it was cut from; where it moved out it adds
/// material, so none of it lies inside. Asked at each corner, each edge's middle and a point
/// inside the face; a point within reach of the body's own faces counts as on them.
fn ran_through(body: &Body, face: usize, plane: &Plane, moved: &Body) -> Result<bool> {
    let reach = 10.0 * body.tolerance().max(moved.tolerance());
    let record = moved.record();
    let mut points = Vec::new();
    for f in pieces(moved, face) {
        points.extend(unless_stopped(moved.point_inside_face(f))?);
        for (i, edge) in record.edges.iter().enumerate().filter(|(_, e)| faces_of(e).contains(&f)) {
            points.extend(unless_stopped(crate::curvature_comb::edge_middle(moved, i))?.flatten());
            points.extend(edge.vertices.iter().filter_map(|&v| record.vertices.get(v as usize)).map(|v| Vec3::from(v.point)));
        }
    }
    for p in points {
        let out = plane.height(p);
        let wrong = if out > reach {
            PointClass::Inside
        } else if out < -reach {
            PointClass::Outside
        } else {
            continue;
        };
        if unless_stopped(body.classify_point(p))? == Some(wrong) && unless_stopped(body.face_within(p, reach))? == Some(None) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether a flat face of `body` that faces the other way lies on the plane `face` moved to: a
/// pocket's floor that comes to lie on the underside leaves no material between the two.
fn lands_on_another(body: &Body, face: usize, moved_to: &Plane) -> bool {
    let facing = moved_to.flipped(false);
    let tol = body.tolerance();
    (0..body.face_count())
        .filter(|&f| f != face)
        .filter_map(|f| body.planar_face(f))
        .any(|p| facing.matches_oriented_face(p.origin, p.normal(), SAME_WAY, tol))
}

/// The space a face sweeps, and the faces of the body that each face of it is a piece of: two or
/// more where a wall of one cylinder is several faces of the body.
type Space = (Body, Vec<Vec<usize>>);

/// The space `face` sweeps as the sheet of it grown by `along`.
fn thickened(body: &Body, face: usize, along: f64) -> Result<Option<Space>> {
    let sheet = crate::surfaces::face_sheet(body, face)?;
    let swept = crate::offset_backend::thicken(&sheet, along, false)?;
    let sources = (0..swept.face_count()).map(|g| source(body, face, &sheet, &swept, g).into_iter().collect()).collect();
    Ok(Some((swept, sources)))
}

/// The space `face` sweeps as its own edges carried out by `along` along its normal, so that a wall
/// over part of a circle is the cylinder the wall beside `face` runs on and the two join as one
/// face. [`thickened`] makes a spline of it. `None` where a side is no plane or cylinder, or is
/// over no edge of `face`.
fn carried_edges(body: &Body, face: usize, plane: &Plane, along: f64) -> Result<Option<Space>> {
    let record = body.record();
    let Some(of) = record.faces.get(face) else { return Ok(None) };
    let (mut loops, mut edges) = (Vec::new(), Vec::new());
    for wire in &of.loops {
        let Loop::Edges { edges: uses } = wire else { return Ok(None) };
        loops.extend(crate::matchsurf::loop_curves(record, uses, "the moved face's outline")?);
        edges.extend(uses.iter().map(|u| u.edge as usize));
    }
    let way = plane.normal();
    let swept = crate::smlib_sweeps::extrude_loops(&loops, way, along)?;
    let cap = |g: usize| swept.planar_face(g).is_some_and(|p| directions_parallel(p.normal().into(), way.into(), ALONG));
    let mut sources: Vec<Vec<usize>> = (0..swept.face_count()).map(|g| cap(g).then_some(face).into_iter().collect()).collect();
    if (0..swept.face_count()).any(|g| !cap(g) && !runs_along(&swept, g, way)) {
        return Ok(None);
    }
    for e in edges {
        let Some(middle) = crate::curvature_comb::edge_middle(body, e)? else { return Ok(None) };
        let side = swept.face_within(middle + way * (0.5 * along), swept.tolerance())?;
        let beside = record.edges.get(e).map(faces_of).into_iter().flatten().find(|&f| f != face);
        if let (Some(source), Some(beside)) = (side.and_then(|g| sources.get_mut(g)), beside)
            && !source.contains(&beside)
        {
            source.push(beside);
        }
    }
    Ok(sources.iter().all(|s| !s.is_empty()).then_some((swept, sources)))
}

/// The face of `body` that face `g` of the swept space is a piece of: the moved face itself, or
/// the face beside it that the space's side runs on.
fn source(body: &Body, face: usize, sheet: &Body, swept: &Body, g: usize) -> Option<usize> {
    let origins = &swept.history()?.faces.get(g)?.origins;
    if origins.iter().any(|o| matches!(o, FaceOrigin::Offset { .. } | FaceOrigin::Face { .. })) {
        return Some(face);
    }
    let edge = origins.iter().find_map(|o| if let FaceOrigin::Edge { edge, .. } = o { Some(*edge) } else { None })?;
    let from =
        sheet.history()?.edges.get(edge)?.origins.iter().find_map(|o| if let EdgeOrigin::Edge { edge, .. } = o { Some(*edge) } else { None })?;
    faces_of(body.record().edges.get(from)?).into_iter().find(|&f| f != face)
}


fn vec_finite(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

fn box_finite(b: &Aabb3) -> bool {
    vec_finite(b.min) && vec_finite(b.max) && b.min.x <= b.max.x && b.min.y <= b.max.y && b.min.z <= b.max.z
}

/// Exact projection `(min, max)` of a finite axis-aligned box onto an axis-aligned unit vector `n`.
fn aabb_proj(b: &Aabb3, n: Vec3) -> Option<(f64, f64)> {
    if !box_finite(b) || !vec_finite(n) {
        return None;
    }
    let (lo, hi) = (b.min, b.max);
    let (mut min_p, mut max_p) = (f64::INFINITY, f64::NEG_INFINITY);
    for x in [lo.x, hi.x] {
        for y in [lo.y, hi.y] {
            for z in [lo.z, hi.z] {
                let p = x * n.x + y * n.y + z * n.z;
                if !p.is_finite() {
                    return None;
                }
                min_p = min_p.min(p);
                max_p = max_p.max(p);
            }
        }
    }
    (min_p.is_finite() && max_p.is_finite()).then_some((min_p, max_p))
}

/// Union bounding box of all faces of `body`, rejecting empty or non-finite boxes.
fn body_box(body: &Body) -> Option<Aabb3> {
    let boxes = body.face_boxes()?;
    if boxes.len() != body.face_count() || boxes.is_empty() || !boxes.iter().all(box_finite) {
        return None;
    }
    let merged = boxes.iter().fold(Aabb3::EMPTY, |acc, b| acc.union(b));
    box_finite(&merged).then_some(merged)
}

/// Returns `true` when cylindrical face `f` is strictly convex (outward normal at an interior
/// point on the surface points away from its cylinder axis).
fn cylinder_is_convex(body: &Body, points: &[Vec3], f: usize, origin: Vec3, axis_dir: Vec3, tol: f64) -> Result<bool> {
    let Some(&pt) = points.get(f) else { return Ok(false) };
    if !vec_finite(pt) {
        return Ok(false);
    }
    let Some(normal) = unless_stopped(body.face_normal_at(f, pt))?.flatten() else { return Ok(false) };
    if !vec_finite(normal) {
        return Ok(false);
    }
    let rel = pt - origin;
    let radial = rel - axis_dir * rel.dot(axis_dir);
    let r_len = radial.length();
    Ok(r_len.is_finite() && r_len > tol && normal.dot(radial) > 0.5 * r_len)
}

/// Faces sharing at least one edge with `target` in `body`.
fn face_neighbours(body: &Body, target: usize) -> BTreeSet<usize> {
    let mut out = BTreeSet::new();
    for edge in &body.record().edges {
        let on = faces_of(edge);
        if on.contains(&target) {
            for f in on {
                if f != target {
                    out.insert(f);
                }
            }
        }
    }
    out
}

/// Shared edges between two faces `a` and `b` in `body`.
fn shared_edges(body: &Body, a: usize, b: usize) -> Vec<usize> {
    body.record()
        .edges
        .iter()
        .enumerate()
        .filter_map(|(ei, edge)| {
            let on = faces_of(edge);
            (on.contains(&a) && on.contains(&b)).then_some(ei)
        })
        .collect()
}

/// Whether `o` belongs to operand `0` (the original input body).
fn is_operand_zero(o: FaceOrigin) -> bool {
    matches!(o, FaceOrigin::Face { operand: 0, .. } | FaceOrigin::Edge { operand: 0, .. } | FaceOrigin::Offset { operand: 0, .. })
}

/// Project a multi-operand history (such as `split_by_plane`'s `[body, half_box]` intersection)
/// down to a valid 1-operand history over operand `0` alone, stripping all auxiliary-tool origins.
fn project_operand_zero(h: &History) -> History {
    let mut faces: Vec<FaceProv> = h
        .faces
        .iter()
        .map(|f| {
            let mut origins: Vec<FaceOrigin> = f.origins.iter().copied().filter(|&o| is_operand_zero(o)).collect();
            origins.sort_unstable();
            origins.dedup();
            let change = if f.change == Change::Generated || !origins.iter().any(|o| matches!(o, FaceOrigin::Face { .. })) {
                Change::Generated
            } else if origins.len() > 1 {
                Change::Merged
            } else if f.change == Change::Merged {
                Change::Modified
            } else {
                f.change
            };
            FaceProv { origins, change }
        })
        .collect();
    crate::record::mark_shared_split(&mut faces);

    let edges: Vec<EdgeProv> = h
        .edges
        .iter()
        .map(|e| {
            let mut origins: Vec<EdgeOrigin> = e
                .origins
                .iter()
                .filter_map(|o| match o {
                    EdgeOrigin::Edge { operand: 0, .. } => Some(o.clone()),
                    EdgeOrigin::Edge { .. } => None,
                    EdgeOrigin::Meet { a, b } => {
                        let sa = Side::new(a.origins().iter().copied().filter(|&x| is_operand_zero(x)))?;
                        let sb = Side::new(b.origins().iter().copied().filter(|&x| is_operand_zero(x)))?;
                        let disjoint = sa.origins().iter().all(|x| !sb.origins().contains(x));
                        disjoint.then(|| EdgeOrigin::meet(sa, sb))
                    }
                })
                .collect();
            origins.sort_unstable();
            origins.dedup();
            if origins.is_empty() {
                origins = crate::record::meeting(&e.faces, &faces);
            }
            EdgeProv { faces: e.faces.clone(), origins }
        })
        .collect();

    History { operands: 1, faces, edges }
}

/// Compose the 2-operand boolean history of `union` (over `[a, b]`) into a 1-operand history over
/// `[body]`, given `a`'s 1-operand history over `[body]` and closures mapping each face/edge of
/// operand `1` (`b`) to `(origins, kept)` in `[body]`.
fn compose_union_over_body(
    a_hist: &History,
    b_face_origins: impl Fn(usize) -> (Vec<FaceOrigin>, bool),
    b_edge_origins: impl Fn(usize) -> Vec<EdgeOrigin>,
    union: &Body,
) -> Option<History> {
    if a_hist.operands != 1 {
        return None;
    }
    let u_hist = union.history()?;
    let map_face = |o: FaceOrigin| -> (Vec<FaceOrigin>, bool) {
        match o {
            FaceOrigin::Face { operand: 0, face } => match a_hist.faces.get(face) {
                Some(p) => (p.origins.clone(), p.change == Change::Kept),
                None => (Vec::new(), false),
            },
            FaceOrigin::Face { operand: 1, face } => b_face_origins(face),
            // `BoolOp::Union` only emits `FaceOrigin::Face`; never alias operand-0 indices to `body`.
            _ => (Vec::new(), false),
        }
    };
    let mut faces: Vec<FaceProv> = u_hist
        .faces
        .iter()
        .map(|f| {
            let mut origins: Vec<FaceOrigin> = Vec::new();
            let mut kept_all = f.change == Change::Kept && !f.origins.is_empty();
            for &o in &f.origins {
                let (mapped, kept) = map_face(o);
                if !kept {
                    kept_all = false;
                }
                origins.extend(mapped);
            }
            origins.sort_unstable();
            origins.dedup();
            let change = if f.change == Change::Generated || !origins.iter().any(|o| matches!(o, FaceOrigin::Face { .. })) {
                Change::Generated
            } else if origins.len() > 1 {
                Change::Merged
            } else if kept_all {
                Change::Kept
            } else {
                Change::Modified
            };
            FaceProv { origins, change }
        })
        .collect();
    crate::record::mark_shared_split(&mut faces);

    let edges: Vec<EdgeProv> = u_hist
        .edges
        .iter()
        .map(|e| {
            let mut origins: Vec<EdgeOrigin> = e
                .origins
                .iter()
                .flat_map(|o| match o {
                    EdgeOrigin::Edge { operand: 0, edge } => a_hist.edges.get(*edge).map(|p| p.origins.clone()).unwrap_or_default(),
                    EdgeOrigin::Edge { operand: 1, edge } => b_edge_origins(*edge),
                    EdgeOrigin::Edge { .. } => Vec::new(),
                    EdgeOrigin::Meet { a: sa, b: sb } => {
                        let a_side = Side::new(sa.origins().iter().copied().flat_map(|x| map_face(x).0));
                        let b_side = Side::new(sb.origins().iter().copied().flat_map(|x| map_face(x).0));
                        match (a_side, b_side) {
                            (Some(a_side), Some(b_side)) if a_side.origins().iter().all(|x| !b_side.origins().contains(x)) => {
                                vec![EdgeOrigin::meet(a_side, b_side)]
                            }
                            _ => Vec::new(),
                        }
                    }
                })
                .collect();
            origins.sort_unstable();
            origins.dedup();
            if origins.is_empty() {
                origins = crate::record::meeting(&e.faces, &faces);
            }
            EdgeProv { faces: e.faces.clone(), origins }
        })
        .collect();

    Some(History { operands: 1, faces, edges })
}

/// Outward pull of a planar face whose adjacent corner rounds have merged into 180° full-round
/// cylinders (leaving no flat bridge strip for `OffsetFacesExecutive` to roll along): split the
/// solid cleanly at the merged round's apex plane (perpendicular to the pull normal), bridge the
/// exact cross-section across `distance`, translate the moving half by `distance`, and union.
///
/// Guarded fail-closed: only triggers for axis-aligned outward pulls (`distance > 0`) on closed
/// single-shell solids where at least one **convex** merged 180° cylinder tangent to `face` shares
/// a unique apex plane strictly inside the body, and every face reaching or touching the apex
/// plane (`max >= apex_d - tol`) is `face`, a merged round half, or runs strictly along `n` (so
/// bosses, blind pockets on the apex plane, concave cutouts, slanted walls, and holes are never
/// distorted).
pub(crate) fn split_merged_round_and_pull(body: &Body, face: usize, distance: f64) -> Result<Option<Body>> {
    if !(distance.is_finite() && distance > 0.0) || body.shell_count() != 1 {
        return Ok(None);
    }
    let Some(0) = unless_stopped(body.open_edge_count())? else { return Ok(None) };
    let Some(plane) = body.planar_face(face) else { return Ok(None) };
    let n = plane.normal();
    if !(vec_finite(n) && vec_finite(plane.origin)) {
        return Ok(None);
    }
    // Restrict to axis-aligned pull normals so AABB projections along `n` are exact (never
    // anti-conservative overestimates on rotated bodies).
    if !(n.x.abs().max(n.y.abs()).max(n.z.abs()) >= SAME_WAY) {
        return Ok(None);
    }
    let d_face = plane.origin.dot(n);
    let tol = body.tolerance().max(1e-4);
    if !(d_face.is_finite() && tol.is_finite() && tol > 0.0) {
        return Ok(None);
    }
    let Some(boxes) = body.face_boxes() else { return Ok(None) };
    if boxes.len() != body.face_count() || boxes.is_empty() || !boxes.iter().all(box_finite) {
        return Ok(None);
    }
    // Find convex cylindrical faces tangent to `face` whose geometry continues past their 90°
    // apex (either as a single 180° cylinder or paired with a coaxial 90° cylinder across the apex).
    let mut apex_d: Option<f64> = None;
    let mut round_faces: BTreeSet<usize> = BTreeSet::new();
    let mut round_apex_edge: BTreeMap<usize, usize> = BTreeMap::new();
    let neighbours = face_neighbours(body, face);
    if neighbours.is_empty() {
        return Ok(None);
    }
    let mut face_pts: Option<Vec<Vec3>> = None;
    for adj in neighbours {
        let Some(crate::FaceSurface::Cylinder { origin, axis, radius }) = crate::face_surface(body, adj) else {
            continue;
        };
        let axis_dir = axis.vec();
        if !(vec_finite(origin) && vec_finite(axis_dir) && radius.is_finite() && radius > tol) {
            continue;
        }
        if !is_square_to(axis_dir, n, 1e-4) {
            continue;
        }
        let d_axis = origin.dot(n);
        if !(d_axis.is_finite() && ((d_face - d_axis) - radius).abs() <= tol) {
            continue;
        }
        let pts = match face_pts.as_deref() {
            Some(p) => p,
            None => {
                let Some(p) = unless_stopped(crate::surface_untrim::face_points(body))? else { return Ok(None) };
                face_pts.insert(p).as_slice()
            }
        };
        if !cylinder_is_convex(body, pts, adj, origin, axis_dir, tol)? {
            continue;
        }
        let Some(adj_box) = boxes.get(adj) else { continue };
        let Some((adj_min, _)) = aabb_proj(adj_box, n) else { continue };
        let far_thresh = d_axis - 0.1 * radius;

        // Case A: single 180° cylinder face wrapping past the apex.
        let mut is_merged = adj_min < far_thresh;
        let mut partner: Option<usize> = None;

        // Case B: two coaxial convex 90° cylinder faces meeting at the apex edge (no flat strip).
        if !is_merged {
            for other in face_neighbours(body, adj) {
                if other == face || other == adj {
                    continue;
                }
                let Some(crate::FaceSurface::Cylinder { origin: o2, axis: a2, radius: r2 }) = crate::face_surface(body, other) else {
                    continue;
                };
                let a2_dir = a2.vec();
                if !(vec_finite(o2) && vec_finite(a2_dir) && r2.is_finite() && r2 > tol) {
                    continue;
                }
                if !((r2 - radius).abs() <= tol) {
                    continue;
                }
                if !directions_parallel(axis_dir.into(), a2_dir.into(), 1e-4) {
                    continue;
                }
                let axis_dist = (o2 - origin).cross(axis_dir).length();
                if !(axis_dist.is_finite() && axis_dist <= tol) {
                    continue;
                }
                let Some(o_box) = boxes.get(other) else { continue };
                let Some((o_min, _)) = aabb_proj(o_box, n) else { continue };
                if o_min < far_thresh && cylinder_is_convex(body, pts, other, o2, a2_dir, tol)? {
                    is_merged = true;
                    partner = Some(other);
                    break;
                }
            }
        }

        if is_merged {
            if let Some(prev) = apex_d {
                if !((prev - d_axis).abs() <= tol) {
                    return Ok(None);
                }
            } else {
                apex_d = Some(d_axis);
            }
            round_faces.insert(adj);
            if let Some(p) = partner {
                round_faces.insert(p);
                let shared = shared_edges(body, adj, p);
                if let [apex_edge] = shared.as_slice() {
                    round_apex_edge.insert(adj, *apex_edge);
                    round_apex_edge.insert(p, *apex_edge);
                }
            }
        }
    }

    let Some(apex_d) = apex_d else { return Ok(None) };
    let overall = boxes.iter().fold(Aabb3::EMPTY, |acc, b| acc.union(b));
    let Some((body_min, body_max)) = aabb_proj(&overall, n) else { return Ok(None) };
    if !(body_min < apex_d - tol && apex_d + tol < d_face && (body_max - d_face).abs() <= tol) {
        return Ok(None);
    }

    // Fail-closed safety guard: every face touching or crossing the apex plane (`max >= apex_d - tol`)
    // must be `face`, one of the merged round faces, or run straight along `n`. This rejects any
    // boss/step or blind pocket terminating on `apex_plane`, slanted walls, and cross-holes.
    for (g, bx) in boxes.iter().enumerate() {
        let Some((_, g_max)) = aabb_proj(bx, n) else { return Ok(None) };
        if g_max < apex_d - tol {
            continue;
        }
        if g == face || round_faces.contains(&g) || runs_along(body, g, n) {
            continue;
        }
        return Ok(None);
    }

    let Some(apex_plane) = Plane::from_normal(plane.origin + n * (apex_d - d_face), n) else {
        return Ok(None);
    };
    let Some(parts) = unless_stopped(crate::ops::split_by_plane(body, &apex_plane))? else {
        return Ok(None);
    };
    if parts.len() != 2 {
        return Ok(None);
    }
    let mut stay: Option<Body> = None;
    let mut moving: Option<Body> = None;
    for part in parts {
        let Some(pb) = body_box(&part) else { return Ok(None) };
        let Some((p_min, p_max)) = aabb_proj(&pb, n) else { return Ok(None) };
        if p_max <= apex_d + tol && p_min < apex_d - tol && stay.is_none() {
            stay = Some(part);
        } else if p_min >= apex_d - tol && p_max > apex_d + tol && moving.is_none() {
            moving = Some(part);
        } else {
            return Ok(None);
        }
    }
    let (Some(stay), Some(moving)) = (stay, moving) else { return Ok(None) };

    // Collect cut faces on `stay` (+n) and `moving` (-n) lying on `apex_plane` and verify they
    // match in count and total cross-sectional area.
    let mut cut_faces: Vec<(usize, Plane)> = Vec::new();
    let mut stay_cut_area = 0.0;
    for cf in 0..stay.face_count() {
        if let Some(cp) = stay.planar_face(cf)
            && cp.normal().dot(n) >= SAME_WAY
            && (cp.origin.dot(n) - apex_d).abs() <= tol
        {
            let Some(area) = unless_stopped(stay.face_area(cf))?.flatten() else { return Ok(None) };
            if !(area.is_finite() && area > 0.0) {
                return Ok(None);
            }
            stay_cut_area += area;
            cut_faces.push((cf, cp));
        }
    }
    let mut moving_cut_count = 0usize;
    let mut moving_cut_area = 0.0;
    for mf in 0..moving.face_count() {
        if let Some(mp) = moving.planar_face(mf)
            && mp.normal().dot(-n) >= SAME_WAY
            && (mp.origin.dot(n) - apex_d).abs() <= tol
        {
            let Some(area) = unless_stopped(moving.face_area(mf))?.flatten() else { return Ok(None) };
            if !(area.is_finite() && area > 0.0) {
                return Ok(None);
            }
            moving_cut_area += area;
            moving_cut_count += 1;
        }
    }
    if cut_faces.is_empty()
        || cut_faces.len() != moving_cut_count
        || !((stay_cut_area - moving_cut_area).abs() <= 1e-3 * stay_cut_area)
    {
        return Ok(None);
    }

    let Some(before_vol) = unless_stopped(body.measured_volume())? else { return Ok(None) };
    if !(before_vol.is_finite() && before_vol > 0.0) {
        return Ok(None);
    }
    let cut_face_ids: BTreeSet<usize> = cut_faces.iter().map(|&(cf, _)| cf).collect();
    let mut bridges: Vec<(Body, Vec<Vec<usize>>)> = Vec::with_capacity(cut_faces.len());
    let mut bridge_vol = 0.0;
    for (cf, cp) in cut_faces {
        let (bridge, sources) = match unless_stopped(carried_edges(&stay, cf, &cp, distance))?.flatten() {
            Some(space) => space,
            None => match unless_stopped(thickened(&stay, cf, distance))?.flatten() {
                Some(space) => space,
                None => return Ok(None),
            },
        };
        let Some(v) = unless_stopped(bridge.measured_volume())? else { return Ok(None) };
        if !(v.is_finite() && v > 0.0) {
            return Ok(None);
        }
        bridge_vol += v;
        bridges.push((bridge, sources));
    }

    let counts = crate::record::counts(&[body]);
    let stay_hist = stay.history().map(project_operand_zero);
    let stay = stay.with_checked_history(stay_hist.clone(), &counts);
    let moving_hist = moving.history().map(project_operand_zero);
    let moving = moving.with_checked_history(moving_hist, &counts);

    let Some(right_raw) = unless_stopped(crate::ops::transform(&moving, n * distance, Vec3::ZERO, Vec3::Z, 0.0))? else {
        return Ok(None);
    };
    let right_moved = crate::record::after(right_raw, &moving, &counts);

    let mut acc = stay;
    for (bridge, sources) in bridges {
        let Some(Some(next)) = unless_stopped(crate::boolean(&acc, &bridge, BoolOp::Union))? else {
            return Ok(None);
        };
        let next_hist = acc.history().zip(stay_hist.as_ref()).and_then(|(ah, sh)| {
            compose_union_over_body(
                ah,
                |g| {
                    let mut out = Vec::new();
                    for &stay_f in sources.get(g).into_iter().flatten() {
                        if cut_face_ids.contains(&stay_f) {
                            continue;
                        }
                        if let Some(prov) = sh.faces.get(stay_f) {
                            for &o in &prov.origins {
                                if let FaceOrigin::Face { operand: 0, face: orig_f } = o {
                                    if round_faces.contains(&orig_f) {
                                        // Newly opened flat tangent strip replacing the merged round's apex edge.
                                        if let Some(&apex_e) = round_apex_edge.get(&orig_f) {
                                            out.push(FaceOrigin::Edge { operand: 0, edge: apex_e });
                                        }
                                    } else {
                                        out.push(o);
                                    }
                                }
                            }
                        }
                    }
                    (out, false)
                },
                |_| Vec::new(),
                &next,
            )
        });
        acc = next.with_checked_history(next_hist, &counts);
    }
    let Some(Some(joined_raw)) = unless_stopped(crate::boolean(&acc, &right_moved, BoolOp::Union))? else {
        return Ok(None);
    };
    let joined_hist = acc.history().zip(right_moved.history()).and_then(|(ah, rh)| {
        compose_union_over_body(
            ah,
            |g| match rh.faces.get(g) {
                Some(p) => (p.origins.clone(), p.change == Change::Kept),
                None => (Vec::new(), false),
            },
            |e| rh.edges.get(e).map(|p| p.origins.clone()).unwrap_or_default(),
            &joined_raw,
        )
    });
    let joined = joined_raw.with_checked_history(joined_hist, &counts);

    if joined.shell_count() != 1 {
        return Ok(None);
    }
    let Some(0) = unless_stopped(joined.open_edge_count())? else { return Ok(None) };
    let Some(after_vol) = unless_stopped(joined.measured_volume())? else { return Ok(None) };
    let expected_vol = before_vol + bridge_vol;
    let vol_tol = SWEPT_SHARE * bridge_vol + BODY_SHARE * before_vol;
    if !(after_vol.is_finite() && expected_vol.is_finite() && (after_vol - expected_vol).abs() <= vol_tol) {
        return Ok(None);
    }
    let history = joined.history().cloned();
    Ok(Some(crate::offset_backend::moved_faces(joined, history, body, &[face])))
}

#[cfg(test)]
mod split_round_tests {
    use super::*;
    use solidcore_record::{Loop2, Region2, Vec2};

    fn box_body(w: f64, h: f64, d: f64) -> Body {
        let rect = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(w, 0.0), Vec2::new(w, h), Vec2::new(0.0, h)]),
            holes: vec![],
        };
        crate::extrude(&Plane::XY, &[rect], 0.0, d).unwrap().pop().unwrap()
    }

    fn rounded_bar(w: f64, h: f64, d: f64, r: f64) -> Body {
        let bar = box_body(w, h, d);
        let corners = [
            Vec3::new(w, h, d * 0.5),
            Vec3::new(w, 0.0, d * 0.5),
            Vec3::new(0.0, h, d * 0.5),
            Vec3::new(0.0, 0.0, d * 0.5),
        ];
        crate::blend::fillet(&bar, &corners, r).unwrap()
    }

    fn assert_valid_split_history(body: &Body) {
        let hist = body.history().expect("split-pull must preserve 1-operand face history");
        assert_eq!(hist.operands, 1);
        assert_eq!(hist.faces.len(), body.face_count());
        assert_eq!(hist.edges.len(), body.edge_count());
        assert!(hist.faces.iter().all(|f| !f.origins.is_empty()), "every face should have exact provenance: {:?}", hist.faces);
        for f in &hist.faces {
            if f.change == Change::Merged {
                assert!(f.origins.len() >= 2, "Change::Merged requires >= 2 origins: {f:?}");
            }
            if f.origins.iter().all(|o| matches!(o, FaceOrigin::Edge { .. })) {
                assert_eq!(f.change, Change::Generated, "Edge-only face must be Change::Generated: {f:?}");
            }
        }
        assert!(hist.faces.iter().any(|f| f.change == Change::Modified), "pulled/extended faces must be Modified: {:?}", hist.faces);
        assert!(
            hist.faces.iter().any(|f| f.change == Change::Generated && f.origins.iter().all(|o| matches!(o, FaceOrigin::Edge { .. }))),
            "opened apex strips must carry Edge origins with Change::Generated: {:?}",
            hist.faces
        );
    }

    fn face_at_x(body: &Body, x: f64) -> usize {
        let boxes = body.face_boxes().unwrap();
        (0..body.face_count())
            .find(|&f| {
                body.planar_face(f).is_some()
                    && (boxes[f].min.x - x).abs() < 1e-4
                    && (boxes[f].max.x - x).abs() < 1e-4
            })
            .expect("planar face at x")
    }

    /// Push a rounded-corner bar inward until its two 90° corner fillets merge into a 180° full
    /// round, then pull outward: `split_merged_round_and_pull` splits the 180° arc at its apex,
    /// inserts the flat tangent strip, and subsequent pulls/pushes work normally again.
    #[test]
    fn merged_180_degree_round_splits_at_apex_on_outward_pull() {
        let bar = rounded_bar(39.0, 50.0, 6.0, 15.0);
        let vol_39 = bar.measured_volume().unwrap();

        // Push right end (X=39) inward by -9 mm -> width 30 mm, both ends are 180° full rounds.
        let (merged, _) = crate::offset_backend::offset_faces(&bar, &[Vec3::new(39.0, 25.0, 3.0)], -9.0).unwrap();
        assert_eq!(merged.open_edge_count().unwrap(), 0);
        assert_eq!(merged.shell_count(), 1);

        // Pull right end (now at X=30) outward by +9 mm -> splits at apex X=15 back to 39 mm!
        let (pulled, _) = crate::offset_backend::offset_faces(&merged, &[Vec3::new(30.0, 25.0, 3.0)], 9.0).unwrap();
        assert_eq!(pulled.open_edge_count().unwrap(), 0);
        assert_eq!(pulled.shell_count(), 1);
        assert_valid_split_history(&pulled);
        let vol_after = pulled.measured_volume().unwrap();
        assert!((vol_after - vol_39).abs() < 1e-3, "restored volume {vol_after} vs {vol_39}");

        // Follow-up outward pull (+5 mm) and inward push (-4 mm) both succeed on the restored bar.
        let (longer, _) = crate::offset_backend::offset_faces(&pulled, &[Vec3::new(39.0, 25.0, 3.0)], 5.0).unwrap();
        let (shorter, _) = crate::offset_backend::offset_faces(&longer, &[Vec3::new(44.0, 25.0, 3.0)], -4.0).unwrap();
        let right = face_at_x(&shorter, 40.0);
        assert!(shorter.planar_face(right).is_some());
    }

    /// Outward pull on the opposite (-X) side of a merged 180° bar also splits cleanly at apex.
    #[test]
    fn merged_180_degree_round_splits_on_negative_normal_pull() {
        let bar = rounded_bar(39.0, 50.0, 6.0, 15.0);
        let vol_39 = bar.measured_volume().unwrap();

        let (merged, _) = crate::offset_backend::offset_faces(&bar, &[Vec3::new(39.0, 25.0, 3.0)], -9.0).unwrap();
        let (pulled_left, _) = crate::offset_backend::offset_faces(&merged, &[Vec3::new(0.0, 25.0, 3.0)], 9.0).unwrap();
        assert_eq!(pulled_left.open_edge_count().unwrap(), 0);
        assert_eq!(pulled_left.shell_count(), 1);
        assert_valid_split_history(&pulled_left);
        let vol_after = pulled_left.measured_volume().unwrap();
        assert!((vol_after - vol_39).abs() < 1e-3, "restored volume {vol_after} vs {vol_39}");
    }

    /// Guard: a through-hole straddling the apex plane must NOT be stretched into a slot, and the
    /// outward refusal message must NOT falsely say "move in too far".
    #[test]
    fn merged_round_with_hole_on_apex_refuses_split_stretch() {
        let bar = rounded_bar(39.0, 50.0, 6.0, 15.0);
        let (merged, _) = crate::offset_backend::offset_faces(&bar, &[Vec3::new(39.0, 25.0, 3.0)], -9.0).unwrap();
        let hole = crate::build::cylinder(Vec3::new(15.0, 25.0, -1.0), Vec3::Z, 4.0, 8.0).unwrap();
        let with_hole = crate::boolean(&merged, &hole, BoolOp::Cut).unwrap().unwrap();
        let right = face_at_x(&with_hole, 30.0);
        assert!(split_merged_round_and_pull(&with_hole, right, 8.0).unwrap().is_none());

        let err = crate::offset_backend::offset_faces(&with_hole, &[Vec3::new(30.0, 25.0, 3.0)], 8.0)
            .expect_err("outward pull blocked by apex hole should fail");
        let msg = err.to_string();
        assert!(!msg.contains("move in too far"), "misleading outward error: {msg}");
    }

    /// Guard: a boss terminating right on the apex plane (`X = 15`) must NOT be extruded by the
    /// split-stretch fallback.
    #[test]
    fn merged_round_with_boss_ending_on_apex_refuses_split_stretch() {
        let bar = rounded_bar(39.0, 50.0, 6.0, 15.0);
        let (merged, _) = crate::offset_backend::offset_faces(&bar, &[Vec3::new(39.0, 25.0, 3.0)], -9.0).unwrap();
        // Boss on top (Z=6..10) spanning X=5..15 -> vertical face sits right on apex plane X=15.
        let boss_rect = Region2 {
            outer: Loop2::polygon(&[Vec2::new(5.0, 18.0), Vec2::new(15.0, 18.0), Vec2::new(15.0, 32.0), Vec2::new(5.0, 32.0)]),
            holes: vec![],
        };
        let boss = crate::extrude(&Plane::XY, &[boss_rect], 6.0, 10.0).unwrap().pop().unwrap();
        let with_boss = crate::boolean(&merged, &boss, BoolOp::Union).unwrap().unwrap();
        assert!(with_boss.measured_volume().unwrap() > merged.measured_volume().unwrap() + 500.0);
        let right = face_at_x(&with_boss, 30.0);
        assert!(split_merged_round_and_pull(&with_boss, right, 8.0).unwrap().is_none());
    }

    /// Guard: a concave semicircular notch cut into the right face (axis at X=20, R=10, tangent to
    /// X=30) must be rejected as concave and never stretched.
    #[test]
    fn concave_tangent_groove_refuses_split_stretch() {
        let block = box_body(30.0, 50.0, 6.0);
        let cutter = crate::build::cylinder(Vec3::new(20.0, 25.0, -1.0), Vec3::Z, 10.0, 8.0).unwrap();
        let notched = crate::boolean(&block, &cutter, BoolOp::Cut).unwrap().unwrap();
        let right = face_at_x(&notched, 30.0);
        assert!(split_merged_round_and_pull(&notched, right, 8.0).unwrap().is_none());
    }
}
